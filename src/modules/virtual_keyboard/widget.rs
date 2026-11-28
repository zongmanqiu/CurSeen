//! 参数化组件：JSON 里只写少量参数，加载时展开成 `poly` 顶点。
//!
//! 目的：让"鼠标"这类复合形状能被布局器直接读写——用户想要鼠标，
//! 只要写 `{"kind":"mouse","at":[x,y],"w":w,"h":h}`，整只鼠标（机身 +
//! 左右键 + 滚轮 + 侧键）就生成好了，不必手摆十几个键、更不必塞一堆顶点。
//!
//! 所有顶点由本文件的几何公式生成，无外部 SVG/图片素材依赖。

use super::layout::{parse_code, Backdrop, DirectionIndicator, KeyDef, Layout, Row};
use std::f32::consts::PI;

/// 一个参数化组件。当前支持 `mouse`；未知 kind 在校验期拒绝。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct WidgetDef {
    /// 组件类型。目前只有 `"mouse"`。
    pub kind: String,
    /// 左上角（单位 u，相对布局原点）。
    pub at: (f32, f32),
    /// 整体宽高（u）。滚轮/侧键按比例自动排布。
    pub w: f32,
    pub h: f32,
    /// 机身收腰：0=不收，越大掌托越窄（0..1，缺省 0.55）。
    pub taper: Option<f32>,
    /// 滚轮宽度相对机身宽的比例（缺省 0.145）。
    pub wheel_w: Option<f32>,
    /// 滚轮高度相对机身高的比例（缺省 0.22）。
    pub wheel_h: Option<f32>,
    /// 左右键圆角比例（缺省 0.22）；外上角再放大 1.45 倍。
    pub button_round: Option<f32>,
    /// 移动方向指示器形态："dot"（缺省）/ "arrow" / "none"。
    pub direction: Option<String>,
}

// ── 几何原语（自产顶点，无外部素材） ──────────────────────────

fn normalize(pts: &[(f32, f32)]) -> Vec<[f32; 2]> {
    let mut x0 = f32::INFINITY;
    let mut y0 = f32::INFINITY;
    let mut x1 = f32::NEG_INFINITY;
    let mut y1 = f32::NEG_INFINITY;
    for &(x, y) in pts {
        x0 = x0.min(x);
        y0 = y0.min(y);
        x1 = x1.max(x);
        y1 = y1.max(y);
    }
    let sx = if x1 > x0 { x1 - x0 } else { 1.0 };
    let sy = if y1 > y0 { y1 - y0 } else { 1.0 };
    pts.iter()
        .map(|&(x, y)| {
            [
                ((x - x0) / sx).clamp(0.0, 1.0),
                ((y - y0) / sy).clamp(0.0, 1.0),
            ]
        })
        .collect()
}

/// 四角统一圆角。
fn chamfer_quad(quad: &[(f32, f32); 4], cut: f32, seg: u32) -> Vec<(f32, f32)> {
    chamfer_quad_cuts(quad, [cut; 4], seg)
}

/// 每角独立圆角：`cuts` 顺序与 `quad` 顶点顺序一致。左键的左上角、右键的
/// 右上角用更大的 cut，模拟真实鼠标键区外上角的大弧线。
fn chamfer_quad_cuts(quad: &[(f32, f32); 4], cuts: [f32; 4], seg: u32) -> Vec<(f32, f32)> {
    let lerp =
        |a: (f32, f32), b: (f32, f32), t: f32| (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
    let qbez = |a: (f32, f32), c: (f32, f32), b: (f32, f32), t: f32| {
        let u = 1.0 - t;
        (
            u * u * a.0 + 2.0 * u * t * c.0 + t * t * b.0,
            u * u * a.1 + 2.0 * u * t * c.1 + t * t * b.1,
        )
    };
    let mut out = Vec::new();
    for i in 0..4 {
        let cur = quad[i];
        let prev = quad[(i + 3) % 4];
        let nxt = quad[(i + 1) % 4];
        let cut = cuts[i];
        let a = lerp(cur, prev, cut);
        let b = lerp(cur, nxt, cut);
        for j in 0..=seg {
            out.push(qbez(a, cur, b, j as f32 / seg as f32));
        }
    }
    out
}

fn catmull_closed(ctrl: &[(f32, f32)], per_seg: u32) -> Vec<(f32, f32)> {
    let n = ctrl.len();
    let mut out = Vec::with_capacity(n * per_seg as usize);
    for i in 0..n {
        let p0 = ctrl[(i + n - 1) % n];
        let p1 = ctrl[i];
        let p2 = ctrl[(i + 1) % n];
        let p3 = ctrl[(i + 2) % n];
        for j in 0..per_seg {
            let t = j as f32 / per_seg as f32;
            let t2 = t * t;
            let t3 = t2 * t;
            let x = 0.5
                * (2.0 * p1.0
                    + (-p0.0 + p2.0) * t
                    + (2.0 * p0.0 - 5.0 * p1.0 + 4.0 * p2.0 - p3.0) * t2
                    + (-p0.0 + 3.0 * p1.0 - 3.0 * p2.0 + p3.0) * t3);
            let y = 0.5
                * (2.0 * p1.1
                    + (-p0.1 + p2.1) * t
                    + (2.0 * p0.1 - 5.0 * p1.1 + 4.0 * p2.1 - p3.1) * t2
                    + (-p0.1 + 3.0 * p1.1 - 3.0 * p2.1 + p3.1) * t3);
            out.push((x, y));
        }
    }
    out
}

/// 规整圆角矩形键帽（四角倒圆、不倾斜）。
///
/// 顶点落在 0..1 且四边中点贴边，外接框 == 键帽边界；引擎按外接框居中的图例
/// 正好落在键帽正中。旧版斜梯形 skew=0.24 外接框比可视区大，图例会顶到斜切角
/// 之外（"字母被遮挡"），故改为规整形。
pub fn keycap_poly() -> Vec<[f32; 2]> {
    normalize(&chamfer_quad(
        &[(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)],
        0.09,
        3,
    ))
}

/// 鼠标机身：左侧为侧键让出平滑凹位，右侧单调收窄的俯视轮廓。
fn shell_poly(taper: f32) -> Vec<[f32; 2]> {
    // 掌托底边半宽：taper 越大越窄（0=0.30，1=0.20，缺省 0.55→0.245）。
    let bw = 0.30 - 0.10 * taper.clamp(0.0, 1.0);
    // ★ 2026-11-22 四次修订：整体轮廓向椭圆靠拢——顶边与底边都改成微弧
    //   （不再是平直的横线），左右两侧是平滑的椭圆弧线。
    //   - 左缘在侧键区（y≈0.22..0.68）退到 x=0.18 形成凹位，顶部/掌托回到
    //     x≈0.10，凹位在左侧且没有矩形挖空的硬豁口；
    //   - 右缘从 y=0.22 起单调收窄，不再出现"右下角凹陷"。
    let ctrl = vec![
        (0.10, 0.06),
        (0.35, -0.01),
        (0.65, -0.01),
        (0.90, 0.06),
        (1.00, 0.22),
        (0.99, 0.42),
        (0.92, 0.62),
        (0.5 + bw + 0.05, 0.82),
        (0.5 + bw, 0.94),
        (0.5 + bw - 0.06, 1.00),
        (0.50, 1.02),
        (0.5 - bw + 0.06, 1.00),
        (0.5 - bw, 0.94),
        (0.5 - bw - 0.05, 0.82),
        (0.18, 0.68),
        (0.18, 0.24),
        (0.14, 0.13),
    ];
    normalize(&catmull_closed(&ctrl, 3))
}

/// 鼠标左右键：椭圆四分之一的弧面，而不是"方角磨圆"。
///
/// ★ 2026-11-22 修订：用户要"整体结构类似椭圆，左键左上角、右键右上角都更圆"。
///   上一版用 `chamfer_quad_cuts` 只把角点磨圆、顶边仍是直线，整体读起来还是方的。
///   现在顶边本身就是一条**微弧**（中间高、两端低），外上角是一段**大圆弧**
///   （外侧边向外圆顺地转下来）——两个键拼在一起，外轮廓就是椭圆的上半。
///   右键由左键镜像得到，保证两片严格对称；`button_round` 越大，外上角越圆。
fn mouse_btn_poly(left: bool, round: f32) -> Vec<[f32; 2]> {
    let r = round.clamp(0.05, 0.45);
    let k = (r - 0.22) / 0.22; // 相对缺省 0.22 的偏移：正数更圆
                               // 控制点顺序：内上 → 顶中 → 顶外 → 外上弧 → 外侧 → 外下 → 底外
                               // → 底内 → 内下 → 内侧 → 内上角，闭合。顶边微弧由 y=-0.02 的中点形成。
    let ctrl: Vec<(f32, f32)> = vec![
        (0.88, 0.04),
        (0.62, -0.02),
        (0.34 - 0.06 * k, 0.02),
        (0.14 - 0.05 * k, 0.12 + 0.05 * k),
        (0.02, 0.32 + 0.05 * k),
        (0.00, 0.62),
        (0.06, 0.92),
        (0.20, 1.00),
        (0.86, 1.00),
        (0.94, 0.86),
        (0.96, 0.45),
        (0.90, 0.15),
    ];
    let poly = catmull_closed(&ctrl, 6);
    if left {
        normalize(&poly)
    } else {
        // 镜像后绕序反转，rev 恢复，避免填充/描边方向不一致。
        normalize(
            &poly
                .iter()
                .rev()
                .map(|&(x, y)| (1.0 - x, y))
                .collect::<Vec<_>>(),
        )
    }
}

fn rounded_poly() -> Vec<[f32; 2]> {
    normalize(&chamfer_quad(
        &[(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)],
        0.22,
        3,
    ))
}

/// 侧键：竖长胶囊。旧版用 `rounded_poly`（cut 0.22）画成两个小圆角方块，
/// 用户反馈"形态不好、看起来特别丑"。cut 0.5 让四角深圆到接近半圆，
/// 与整只鼠标的椭圆轮廓一致。
fn side_key_poly() -> Vec<[f32; 2]> {
    normalize(&chamfer_quad(
        &[(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)],
        0.5,
        8,
    ))
}

/// 半根胶囊：滚轮的上半段（顶半圆 + 平底）或下半段（平顶 + 底半圆）。
///
/// ★ 2026-11-21 二次修订：上一版把上/下滚做成**完全重叠的同一根胶囊**，只能靠
///   点亮时的颜色隐含区分方向，用户要求"滚轮直接分上下，不要用颜色区分"。
///   现在拆成两根**同轮廓族**的半胶囊：上半段平底、下半段平顶，两颗画在同一外接
///   矩形上，中间的平边相接就是一道自然分界线 —— 上/下靠**位置**区分，不靠颜色。
///   两颗仍各绑 WheelUp/WheelDown，滚哪边只点亮对应半根。
fn wheel_half_poly(top: bool, seg: u32) -> Vec<[f32; 2]> {
    let r = 0.5;
    let mut pts = Vec::new();
    if top {
        // 顶半圆：左上(y=0.5) → 顶(y=0) → 右上(y=0.5)，平边留在 y=0.5。
        for i in 0..=seg {
            let a = PI - PI * i as f32 / seg as f32;
            pts.push((0.5 + r * a.cos(), r - r * a.sin()));
        }
    } else {
        // 底半圆：右上(y=0.5) → 底(y=1) → 左下(y=0.5)，平边留在 y=0.5。
        for i in 0..=seg {
            let a = -PI * i as f32 / seg as f32;
            pts.push((0.5 + r * a.cos(), (1.0 - r) - r * a.sin()));
        }
    }
    // ★ 不能 normalize：半段只占外接矩形的上半/下半（y∈0..0.5 / 0.5..1），
    //   normalize 会把 y 拉满 0..1，弧线变成又高又尖的"拱门"（渲染探针实测），
    //   且平边从 y=0.5 挪到 y=1/0 —— 两半就不再是同一根胶囊了。
    pts.into_iter().map(|(x, y)| [x, y]).collect()
}

#[allow(clippy::too_many_arguments)]
fn key(
    id: &str,
    code: &str,
    role: &str,
    text: &str,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    poly: Vec<[f32; 2]>,
) -> Option<KeyDef> {
    let code = parse_code(code)?;
    Some(KeyDef {
        id: id.to_string(),
        code,
        role: role.to_string(),
        w,
        h,
        pad: 0.0,
        base: text.to_string(),
        shift: text.to_string(),
        caps: false,
        radius: None,
        at: Some((x, y)),
        poly: Some(poly.into_iter().map(|[x, y]| (x, y)).collect()),
        italic: false,
    })
}

/// 把鼠标组件展开成：1 个机身 backdrop + 左右键 + 滚轮 + N 个侧键。
///
/// `w/h` 是**整只鼠标**的包围盒。机身轮廓占下半、按键叠在上半，比例固定，
/// 用户只要调 w/h 就能整体缩放鼠标。
pub fn expand_mouse(w: &WidgetDef, out: &mut Vec<Row>, backdrop: &mut Option<Backdrop>) {
    let (ox, oy) = w.at;
    let taper = w.taper.unwrap_or(0.55);
    let wheel_w = w.wheel_w.unwrap_or(0.145);
    let wheel_h = w.wheel_h.unwrap_or(0.22);
    let button_round = w.button_round.unwrap_or(0.22);

    // 机身（掌托）：占整体下方 57%，轮廓是完整俯视鼠标形。
    *backdrop = Some(Backdrop {
        x: ox,
        y: oy + w.h * 0.43,
        w: w.w,
        h: w.h * 0.57,
        radius: 0.0,
        role: "mouse.body".into(),
        poly: Some(shell_poly(taper).into_iter().map(|[x, y]| (x, y)).collect()),
    });

    // 左右键：占上方 41%，各宽 42%，中间留滚轮缝。
    let btn_w = w.w * 0.418;
    let btn_h = w.h * 0.41;
    let gap = w.w * 0.164;
    let mut keys = Vec::new();
    if let Some(k) = key(
        "mouse-left",
        "MouseLeft",
        "mouse.button.left",
        " ",
        ox + 0.01,
        oy,
        btn_w,
        btn_h,
        mouse_btn_poly(true, button_round),
    ) {
        keys.push(k);
    }
    if let Some(k) = key(
        "mouse-right",
        "MouseRight",
        "mouse.button.right",
        " ",
        ox + btn_w + gap,
        oy,
        btn_w,
        btn_h,
        mouse_btn_poly(false, button_round),
    ) {
        keys.push(k);
    }
    // 滚轮：夹在中缝，拆成**上下两根半胶囊**——上半平底 = WheelUp，下半平顶 =
    // WheelDown。两颗画在同一外接矩形上，平边相接成一道分界线；上下靠位置区分，
    // 不靠颜色（用户 2026-11-21："滚轮直接分上下，不要用颜色区分"）。
    // 两颗 role 统一为 `mouse.wheel`，风格表里只需配一条滚轮色，空闲态上下同色。
    // 中键 MouseMiddle 独立一颗，移到滚轮正下方。
    let ww = w.w * wheel_w;
    let wh = w.h * wheel_h;
    let wx = ox + (w.w - ww) / 2.0;
    let wy = oy + w.h * 0.10;
    let top_cap = wheel_half_poly(true, 10);
    let bot_cap = wheel_half_poly(false, 10);
    for (id, code, poly) in [
        ("mouse-wheel-up", "WheelUp", top_cap),
        ("mouse-wheel-down", "WheelDown", bot_cap),
    ] {
        if let Some(k) = key(id, code, "mouse.wheel", " ", wx, wy, ww, wh, poly) {
            keys.push(k);
        }
    }
    // 中键：滚轮下方，横向圆角小条。
    let mb_h = w.h * 0.055;
    let mb_w = ww * 1.15;
    let mb_x = ox + (w.w - mb_w) / 2.0;
    if let Some(k) = key(
        "mouse-wheel-mid",
        "MouseMiddle",
        "mouse.button.middle",
        " ",
        mb_x,
        wy + wh + w.h * 0.015,
        mb_w,
        mb_h,
        rounded_poly(),
    ) {
        keys.push(k);
    }
    // 侧键：固定两颗胶囊，整颗落在机身左缘凹位之外。
    // ★ 2026-11-22 修订：旧版是圆角小方块 + 只留 0.03W 缝，用户反馈"丑、
    //   总有重叠感"。现在改成竖长胶囊，宽度收到 0.11W、位置左移，
    //   右缘 ox+0.13W 与机身凹位壁 x=0.18W 留 0.05W 缝（视觉上彻底分开）。
    //   上=前进(X2)、下=后退(X1)。
    let sw = w.w * 0.11;
    let sh = w.h * 0.115;
    let sx = ox + w.w * 0.02;
    for i in 0..2 {
        let code = if i == 0 { "MouseX2" } else { "MouseX1" };
        let role = if i == 0 {
            "mouse.button.forward"
        } else {
            "mouse.button.back"
        };
        let id = if i == 0 {
            "mouse-side-front"
        } else {
            "mouse-side-back"
        };
        if let Some(k) = key(
            id,
            code,
            role,
            " ",
            sx,
            oy + w.h * (0.50 + 0.16 * i as f32),
            sw,
            sh,
            side_key_poly(),
        ) {
            keys.push(k);
        }
    }
    out.push(Row { keys });
}

/// 从组件列表展开出运行时布局的 rows/backdrop/方向指示器。
pub fn expand_into_layout(widgets: &[WidgetDef], layout: &mut Layout) {
    for w in widgets {
        if w.kind == "mouse" {
            expand_mouse(w, &mut layout.rows, &mut layout.backdrop);
            // ★ 方向指示器：机身中央的纯装饰，"dot"=圆+圆点 / "arrow"=四向箭头。
            //   默认 "dot"；"none" 不生成。位置取机身中心，直径约机身的 42%。
            let style = w.direction.as_deref().unwrap_or("dot");
            if style != "none" {
                let cx = w.at.0 + w.w * 0.5;
                // 机身从 y=0.43h 起，掌托视觉中心约在整体 y=0.72h。
                let cy = w.at.1 + w.h * 0.70;
                layout.indicator = Some(DirectionIndicator {
                    at: (cx, cy),
                    size: w.w * 0.42,
                    style: style.to_string(),
                    role: "mouse.body".to_string(),
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn empty_layout() -> Layout {
        Layout {
            id: "t".into(),
            label: "T".into(),
            rows: Vec::new(),
            backdrop: None,
            indicator: None,
            outline: false,
        }
    }

    /// ★ 核心：一个 widget 参数应展开出完整鼠标（机身 + 左右键 + 滚轮三段 + 2 侧键）。
    #[test]
    fn mouse_widget_expands_full_mouse() {
        let w = WidgetDef {
            kind: "mouse".into(),
            at: (8.0, 0.0),
            w: 3.6,
            h: 3.0,
            ..Default::default()
        };
        let mut layout = empty_layout();
        expand_into_layout(&[w], &mut layout);
        assert!(layout.backdrop.is_some(), "应有机身");
        let keys: Vec<_> = layout.rows.iter().flat_map(|r| r.keys.iter()).collect();
        assert_eq!(
            keys.len(),
            7,
            "应有左右键+滚轮三段+2侧键，实得 {}",
            keys.len()
        );
        let ids: Vec<_> = keys.iter().map(|k| k.id.as_str()).collect();
        for need in [
            "mouse-left",
            "mouse-right",
            "mouse-wheel-up",
            "mouse-wheel-mid",
            "mouse-wheel-down",
            "mouse-side-front",
            "mouse-side-back",
        ] {
            assert!(ids.contains(&need), "缺少 {need}");
        }
        // 展开出的每个键都必须带 poly（否则会画成矩形）
        assert!(keys.iter().all(|k| k.poly.is_some() && k.at.is_some()));
    }

    /// ★ 滚轮上下必须绑定 WheelUp/WheelDown：否则滚滚轮没有键帽会亮。
    #[test]
    fn wheel_segments_bind_scroll_codes() {
        use crate::core::events::KeyCode;
        let w = WidgetDef {
            kind: "mouse".into(),
            w: 3.6,
            h: 3.0,
            ..Default::default()
        };
        let mut layout = empty_layout();
        expand_into_layout(&[w], &mut layout);
        let codes: Vec<_> = layout
            .rows
            .iter()
            .flat_map(|r| r.keys.iter().map(|k| k.code))
            .collect();
        assert!(codes.contains(&KeyCode::WheelUp), "上段应绑 WheelUp");
        assert!(codes.contains(&KeyCode::WheelDown), "下段应绑 WheelDown");
        assert!(
            codes.contains(&KeyCode::MouseMiddle),
            "中段应绑 MouseMiddle"
        );
        // 上段在前、下段在后（纵向次序）
        let up = layout.rows[0]
            .keys
            .iter()
            .position(|k| k.id == "mouse-wheel-up")
            .unwrap();
        let down = layout.rows[0]
            .keys
            .iter()
            .position(|k| k.id == "mouse-wheel-down")
            .unwrap();
        assert!(up < down, "上段应排在下段之前");
    }

    /// ★ 侧键次序：上=前进(X2)、下=后退(X1)，与主流鼠标一致。
    #[test]
    fn side_keys_front_above_back() {
        use crate::core::events::KeyCode;
        let w = WidgetDef {
            kind: "mouse".into(),
            w: 3.6,
            h: 3.0,
            ..Default::default()
        };
        let mut layout = empty_layout();
        expand_into_layout(&[w], &mut layout);
        let front = layout.rows[0]
            .keys
            .iter()
            .find(|k| k.id == "mouse-side-front")
            .unwrap();
        let back = layout.rows[0]
            .keys
            .iter()
            .find(|k| k.id == "mouse-side-back")
            .unwrap();
        assert_eq!(front.code, KeyCode::MouseX2, "前进应是 X2");
        assert_eq!(back.code, KeyCode::MouseX1, "后退应是 X1");
        let fy = front.at.unwrap().1;
        let by = back.at.unwrap().1;
        assert!(fy < by, "前进键应在后退键上方");
    }

    /// ★ 2026-11-21 二次修订：滚轮上下拆成**两根半胶囊**——同外接矩形、同色角色，
    ///   但轮廓不同（上平底 / 下平顶），中间的平边相接成分界线。
    ///   用户："滚轮直接分上下，不要用颜色区分"。
    #[test]
    fn wheel_up_down_split_into_two_halves() {
        let w = WidgetDef {
            kind: "mouse".into(),
            w: 3.6,
            h: 4.0,
            ..Default::default()
        };
        let mut layout = empty_layout();
        expand_into_layout(&[w], &mut layout);
        let up = layout.rows[0]
            .keys
            .iter()
            .find(|k| k.id == "mouse-wheel-up")
            .unwrap();
        let down = layout.rows[0]
            .keys
            .iter()
            .find(|k| k.id == "mouse-wheel-down")
            .unwrap();
        assert_eq!(up.at, down.at, "上下半段应落在同一外接矩形");
        assert_eq!(up.w, down.w);
        assert_eq!(up.h, down.h);
        assert_ne!(up.poly, down.poly, "上下段轮廓应不同（上平底/下平顶）");
        assert_eq!(up.role, "mouse.wheel", "上滚应走统一滚轮色");
        assert_eq!(down.role, "mouse.wheel", "下滚应走统一滚轮色");
        // 上半段的平底与下半段的平顶都在 y=0.5：两半相接成一根胶囊。
        let up_bottom = up
            .poly
            .as_ref()
            .unwrap()
            .iter()
            .map(|p| p.1)
            .fold(0.0f32, f32::max);
        let down_top = down
            .poly
            .as_ref()
            .unwrap()
            .iter()
            .map(|p| p.1)
            .fold(1.0f32, f32::min);
        assert!(
            (up_bottom - 0.5).abs() < 1e-5,
            "上半段平底应在 y=0.5：{up_bottom}"
        );
        assert!(
            (down_top - 0.5).abs() < 1e-5,
            "下半段平顶应在 y=0.5：{down_top}"
        );
        let mid = layout.rows[0]
            .keys
            .iter()
            .find(|k| k.id == "mouse-wheel-mid")
            .unwrap();
        assert!(mid.at.unwrap().1 > up.at.unwrap().1, "中键应在滚轮下方");
    }

    /// ★ 2026-11-21：方向指示器随 widget 的 direction 参数生成，
    ///   dot/arrow 都生成、"none" 不生成、缺省 dot。
    #[test]
    fn direction_indicator_from_widget_param() {
        for (dir, want) in [
            (None, Some("dot")),
            (Some("dot"), Some("dot")),
            (Some("arrow"), Some("arrow")),
            (Some("none"), None),
        ] {
            let w = WidgetDef {
                kind: "mouse".into(),
                at: (0.0, 0.0),
                w: 6.0,
                h: 8.4,
                direction: dir.map(str::to_string),
                ..Default::default()
            };
            let mut layout = empty_layout();
            expand_into_layout(&[w], &mut layout);
            match want {
                Some(style) => {
                    let ind = layout.indicator.as_ref().expect("应生成方向指示器");
                    assert_eq!(ind.style, style);
                    // 中心应在机身水平中央
                    assert!((ind.at.0 - 3.0).abs() < 1e-3, "指示器应居中：{:?}", ind.at);
                }
                None => assert!(layout.indicator.is_none(), "none 不应生成指示器"),
            }
        }
    }

    /// ★ 2026-11-21 二次修订：机身不再挖凹口，而是整条左缘退到 x≈0.18；
    ///   侧键必须整颗落在这条左缘之外（不侵入机身填充）。
    #[test]
    fn side_keys_do_not_overlap_body() {
        let w = WidgetDef {
            kind: "mouse".into(),
            at: (8.0, 0.0),
            w: 3.6,
            h: 4.0,
            ..Default::default()
        };
        let body_left = w.at.0 + w.w * 0.18;
        let mut layout = empty_layout();
        expand_into_layout(&[w], &mut layout);
        let sides: Vec<_> = layout.rows[0]
            .keys
            .iter()
            .filter(|k| k.id.starts_with("mouse-side-"))
            .collect();
        assert_eq!(sides.len(), 2, "应有两颗侧键");
        for s in &sides {
            let (sx, _) = s.at.unwrap();
            assert!(
                sx + s.w <= body_left + 1e-3,
                "{} 右边缘 {:.3} 侵入机身左缘 {:.3}",
                s.id,
                sx + s.w,
                body_left
            );
        }
    }

    /// 参数确实影响几何：button_round 改变左键轮廓，taper 改变机顶点；侧键恒为两颗。
    #[test]
    fn widget_params_affect_geometry() {
        let base = WidgetDef {
            kind: "mouse".into(),
            w: 3.6,
            h: 3.0,
            ..Default::default()
        };
        let mut a = empty_layout();
        expand_into_layout(std::slice::from_ref(&base), &mut a);
        let mut b = empty_layout();
        expand_into_layout(
            &[WidgetDef {
                button_round: Some(0.4),
                taper: Some(0.9),
                ..base
            }],
            &mut b,
        );
        let ka = a.rows[0]
            .keys
            .iter()
            .find(|k| k.id == "mouse-left")
            .unwrap();
        let kb = b.rows[0]
            .keys
            .iter()
            .find(|k| k.id == "mouse-left")
            .unwrap();
        assert_ne!(ka.poly, kb.poly, "button_round 应改变左键轮廓");
        let pa = a.backdrop.as_ref().unwrap().poly.as_ref().unwrap();
        let pb = b.backdrop.as_ref().unwrap().poly.as_ref().unwrap();
        assert_ne!(pa, pb, "taper 应改变机轮廓");
        let sides = b.rows[0]
            .keys
            .iter()
            .filter(|k| k.id.starts_with("mouse-side-"))
            .count();
        assert_eq!(sides, 2, "侧键数量固定为两颗");
    }

    /// 左右键应是椭圆弧面：顶边中间高、外上角有大段圆弧，两键严格镜像。
    #[test]
    fn ellipse_like_button_shape() {
        for left in [true, false] {
            let poly = mouse_btn_poly(left, 0.28);
            // 顶边应是弧线：最高点在键的中段，而不是某一端。
            let min_y = poly.iter().map(|p| p[1]).fold(f32::INFINITY, f32::min);
            let top_xs: Vec<f32> = poly
                .iter()
                .filter(|p| p[1] <= min_y + 1e-4)
                .map(|p| p[0])
                .collect();
            let top_mid = top_xs.iter().sum::<f32>() / top_xs.len() as f32;
            assert!(
                (0.25..=0.75).contains(&top_mid),
                "顶边最高点应在中段而不是端点：{top_mid}"
            );
            // 外上角应是一段长圆弧：左上角（右键为右上角）附近有多个采样点。
            let outer_arc = poly
                .iter()
                .filter(|p| {
                    let x = if left { p[0] } else { 1.0 - p[0] };
                    x < 0.22 && p[1] < 0.35
                })
                .count();
            assert!(outer_arc >= 3, "外上角应有多段圆弧采样点：{outer_arc}");
        }
        assert_ne!(
            mouse_btn_poly(true, 0.1),
            mouse_btn_poly(true, 0.44),
            "button_round 应改变弧线"
        );
        // 两键严格镜像，拼起来的外轮廓才是完整椭圆的上半。
        let left_poly = mouse_btn_poly(true, 0.28);
        let right_poly = mouse_btn_poly(false, 0.28);
        for [x, y] in left_poly {
            assert!(
                right_poly
                    .iter()
                    .any(|p| (p[0] - (1.0 - x)).abs() < 1e-4 && (p[1] - y).abs() < 1e-4),
                "右键应严格镜像左键"
            );
        }
    }
}
