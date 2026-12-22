//! 键帽描边四边等厚的**像素**门禁（2026-11-27 用户实测「描边只在右侧和下方，左侧与上方看不到」）。
//!
//! # 为什么住在 `tests/` 而不是 `src/modules/virtual_keyboard/tests.rs`
//!
//! 这条判据必须握渲染后端（`DibTarget` + `translate_offset`）才数得到像素，而分层门禁
//! `tools/build/layering_scan.py` 写着：**modules 层禁引外部 crate `windui`**。
//! 第一版就写在那里，被 layering 当场拦下（违规 1 处）。几何那半（`cap_rects` 三段矩形）
//! 留在 `src/modules/virtual_keyboard/tests.rs::cap_border_is_exactly_one_pixel_ring_on_all_four_sides`，
//! 这里只管像素。
//!
//! # 判据（两条，都断在具体分支上）
//!
//! ① 四条边各自最外一圈都得是描边色；
//! ② 圆角对角线上第一枚描边像素不许带背景红分量——内衬圆角若不跟着描边内缘收缩，
//!    直边全对、45° 处却透背景（第一版判据写成"轮廓内不许有纯背景"，被混色骗过、没红）。
//!
//! 人看图用 `cargo run --release --example vk_border_probe`（同一套链路，另出 PNG 与逐边颜色序列）。

use std::collections::BTreeMap;

use curseen_ui::core::color::Argb;
use curseen_ui::core::config::{Config, ParamValue, VirtualKeyboardSettings};
use curseen_ui::core::draw::DrawList;
use curseen_ui::modules::virtual_keyboard::vk_config::{StyleState, VkConfig};
use curseen_ui::modules::virtual_keyboard::VirtualKeyboardModule;
use curseen_ui::modules::Module;
use curseen_ui::platform::display::ScreenRect;
use curseen_ui::runtime::render::translate_offset;

use windui::render::{DibTarget, RenderTarget};
use windui::text::DWriteEngine;

const W: u32 = 700;
const H: u32 = 420;

/// 渲染结果：合成像素、键位矩形（图例 + 外接框）、描边色、填色。
type Rendered = (
    Vec<u8>,
    Vec<(String, (f32, f32, f32, f32))>,
    [u8; 3],
    [u8; 3],
);

/// 一颗像素归类：描边 / 填色 / 背景（=根本没画到） / 其它。
#[derive(PartialEq, Debug)]
enum Kind {
    Border,
    Fill,
    Background,
    Other,
}

/// 探针底色（洋红）：暗夜风格的描边 #5A6585、填色 #2A3040 的红分量都远低于它的 200，
/// 于是"背景漏进键帽"在读数上就是**红分量异常高**（判据 ② 靠这一点，不用阈值猜覆盖度）。
/// 底色也不能取黑：黑金风格的填色就是黑，那样"描边根本没画"与"描边被填色盖掉"读起来一模一样。
const CAP_BG: [u8; 3] = [200, 60, 200];

fn classify(p: [u8; 3], border: [u8; 3], fill: [u8; 3]) -> Kind {
    let d = |a: [u8; 3], b: [u8; 3]| -> i32 {
        (a[0] as i32 - b[0] as i32).pow(2)
            + (a[1] as i32 - b[1] as i32).pow(2)
            + (a[2] as i32 - b[2] as i32).pow(2)
    };
    let (db, df, dg) = (d(p, border), d(p, fill), d(p, CAP_BG));
    let best = db.min(df).min(dg);
    if best > 60 * 60 * 3 {
        return Kind::Other;
    }
    if db <= df && db <= dg {
        Kind::Border
    } else if df <= dg {
        Kind::Fill
    } else {
        Kind::Background
    }
}

#[test]
fn keycap_border_paints_on_all_four_sides() {
    // 圆角 6：正是用户截图那一档（圆角 0 那一档由下面那条判据管）。
    let (frame, boxes, border, fill) = render_cap_pixels("keymouse_dark", &[("radius", 6.0)]);
    // 判据 ② 的前提先自查：底色红分量必须明显高出描边与填色，否则"透背景"在读数上根本分不出来
    // （换风格/换底色时这条会先红，而不是让判据悄悄变成空跑）。
    assert!(
        border[0] as i32 + 100 <= CAP_BG[0] as i32 && fill[0] as i32 + 100 <= CAP_BG[0] as i32,
        "判据前提失效：底色红 {} 没比描边红 {}／填色红 {} 高出 100",
        CAP_BG[0],
        border[0],
        fill[0]
    );

    let mut tested = 0;
    for (label, (x, y, w, h)) in boxes {
        if w < 12.0 || h < 12.0 {
            continue;
        }
        let (x, y, w, h) = (
            x.round() as i32,
            y.round() as i32,
            w.round() as i32,
            h.round() as i32,
        );
        let px = |ix: i32, iy: i32| -> [u8; 3] {
            let i = ((iy * W as i32 + ix) * 4) as usize;
            [frame[i], frame[i + 1], frame[i + 2]]
        };
        // 中心必须是填色：不是就说明"键位矩形 ↔ 像素"映射没对上，判据要作废而不是假绿。
        if classify(px(x + w / 2, y + h / 2), border, fill) != Kind::Fill {
            continue;
        }
        // ① 四条边各自向内 1 像素（沿边的中点，避开圆角弧）都得是描边色。
        let edges = [
            ("左", px(x, y + h / 2)),
            ("上", px(x + w / 2, y)),
            ("右", px(x + w - 1, y + h / 2)),
            ("下", px(x + w / 2, y + h - 1)),
        ];
        for (name, p) in edges {
            assert_eq!(
                classify(p, border, fill),
                Kind::Border,
                "{label} 的 {name}侧最外一圈不是描边色：rgb {p:?}（描边 {border:?}／填色 {fill:?}）——\
                 四边等厚被破坏（2026-11-27 用户实测：左/上侧描边被填色盖掉）",
            );
        }
        // ② 圆角对角处不许透背景：第一枚描边像素的红分量若比描边本身高出 20 以上，
        //    它就是"背景 + 描边"的混色 ⇒ 描边内缘与填色外缘不是同一条曲线。
        let mut leak = None;
        for i in 0..12 {
            let p = px(x + i, y + i);
            if classify(p, border, fill) != Kind::Border {
                continue;
            }
            if p[0] as i32 - border[0] as i32 > 20 {
                leak = Some((i, p));
            }
            break;
        }
        assert!(
            leak.is_none(),
            "{label} 圆角对角处第一枚描边像素带背景红：偏移 {}/12、rgb {:?}\
             （描边红 {}，容差 20）——内衬圆角没跟着描边内缘收缩",
            leak.map_or(0, |l| l.0),
            leak.map_or([0, 0, 0], |l| l.1),
            border[0]
        );
        tested += 1;
        if tested >= 6 {
            break;
        }
    }
    assert!(
        tested >= 6,
        "只测到 {tested} 颗键（<6）：几何或坐标映射没对上，判据等于没跑"
    );
}

/// ★ 第二条像素判据（2026-11-27 用户实测「键帽颜色和边框线之间居然有很小的间隔」）。
///
/// 夹具就是用户当时的配置：`ansi_104` + 单色-终端绿，`tokens.radius=0 / gap=9 / unit=45`。
/// 截图横切面读数是 `16=描边 | 17..59=填色 | 60=纯背景 | 61=描边`——圆角 0 那条分支把描边
/// 压在键帽外接矩形的**边界上**，经 `.5` 向上吸附后右/下落到了框外一列，内衬若还四边内缩，
/// 中间就空出一列背景。
///
/// 判据断的是**内层关系**（贴着边的内侧几格里，出现背景之前必须先出现填色），
/// 不是"这一侧有没有描边"——后者在 那条判据里已经成立，却照样漏掉了这道缝。
#[test]
fn keycap_fill_touches_border_at_zero_radius() {
    let ov = [("radius", 0.0), ("gap", 9.0), ("unit", 45.0)];
    let (frame, boxes, border, fill) = render_cap_pixels("vhand_dark", &ov);

    // 夹具自查：覆盖表必须真落到键位几何上，否则判据绿的是没生效的夹具。
    // （上一版探针就只覆盖了 radius、gap 仍是风格默认 0，用户那一格根本没被跑到。）
    let dpi = curseen_ui::platform::display::dpi_scale();
    let mut step = f32::MAX;
    for a in &boxes {
        for b in &boxes {
            if a.1 .1 == b.1 .1 && b.1 .0 > a.1 .0 {
                step = step.min(b.1 .0 - a.1 .0);
            }
        }
    }
    assert!(
        (step - (45.0 + 9.0) * dpi).abs() < 1.5,
        "夹具没落地：同行相邻键步进 {step:.1} ≠ (unit45+gap9)×dpi={:.1}（dpi={dpi}）",
        (45.0 + 9.0) * dpi
    );
    let min_w = boxes.iter().map(|k| k.1 .2).fold(f32::MAX, f32::min);
    assert!(
        (min_w - 45.0 * dpi).abs() < 1.5,
        "夹具没落地：最窄键宽 {min_w:.1} ≠ unit45×dpi={:.1}",
        45.0 * dpi
    );

    let mut tested = 0;
    for (label, (x, y, w, h)) in boxes {
        let (x, y, w, h) = (
            x.round() as i32,
            y.round() as i32,
            w.round() as i32,
            h.round() as i32,
        );
        if w < 12 || h < 12 {
            continue;
        }
        let px = |ix: i32, iy: i32| -> [u8; 3] {
            let i = ((iy * W as i32 + ix) * 4) as usize;
            [frame[i], frame[i + 1], frame[i + 2]]
        };
        if classify(px(x + w / 2, y + h / 2), border, fill) != Kind::Fill {
            continue;
        }
        // 四条边：贴着边的内侧 4 格，从边界往里。
        let sides = [
            (
                "左",
                [
                    (x, y + h / 2),
                    (x + 1, y + h / 2),
                    (x + 2, y + h / 2),
                    (x + 3, y + h / 2),
                ],
            ),
            (
                "上",
                [
                    (x + w / 2, y),
                    (x + w / 2, y + 1),
                    (x + w / 2, y + 2),
                    (x + w / 2, y + 3),
                ],
            ),
            (
                "右",
                [
                    (x + w - 1, y + h / 2),
                    (x + w - 2, y + h / 2),
                    (x + w - 3, y + h / 2),
                    (x + w - 4, y + h / 2),
                ],
            ),
            (
                "下",
                [
                    (x + w / 2, y + h - 1),
                    (x + w / 2, y + h - 2),
                    (x + w / 2, y + h - 3),
                    (x + w / 2, y + h - 4),
                ],
            ),
        ];
        for (name, cells) in sides {
            let seq: Vec<&'static str> = cells
                .iter()
                .map(|(ix, iy)| {
                    let p = px(*ix, *iy);
                    match classify(p, border, fill) {
                        Kind::Border => "B",
                        Kind::Fill => "F",
                        Kind::Background => "G",
                        Kind::Other => ".",
                    }
                })
                .collect();
            let f = seq.iter().position(|c| *c == "F");
            let g = seq.iter().position(|c| *c == "G");
            match (f, g) {
                // 内侧 4 格连填色都没有 ⇒ 夹具/坐标映射失效，判据要作废而不是假绿。
                (None, _) => panic!(
                    "{label} 的 {name}侧内侧 4 格读不到填色：{}（判据夹具失效）",
                    seq.join("")
                ),
                // 先遇到背景才遇到填色 ⇒ 描边与填色之间空出一列背景。
                (Some(fi), Some(gi)) if gi < fi => panic!(
                    "{label} 的 {name}侧内侧先遇到背景再遇到填色：{}（G@{gi} F@{fi}）——\
                     描边与填色之间空出一列背景（2026-11-27 用户实测圆角 0 + gap>0）",
                    seq.join("")
                ),
                // 内侧没有背景格，或背景格出现在填色之后（圆角弧外的正常留白）⇒ 通过。
                _ => {}
            }
        }
        // ★ 框外一列：radius==0 的描边以边界为中轴，经 `.5` 向上吸附后右/下落在
        //   x+w / y+h 那一列。旧判据只问"内侧先填色后背景"，少画一边仍绿
        //   这里直接钉住框外那列描边存在。
        for (name, ix, iy) in [("右", x + w, y + h / 2), ("下", x + w / 2, y + h)] {
            if ix < 0 || iy < 0 || ix >= W as i32 || iy >= H as i32 {
                continue;
            }
            assert_eq!(
                classify(px(ix, iy), border, fill),
                Kind::Border,
                "{label} 的 {name}侧框外一列必须是描边色（radius=0 的「中轴」语义）：rgb {:?}",
                px(ix, iy)
            );
        }
        tested += 1;
        if tested >= 4 {
            break;
        }
    }
    assert!(
        tested >= 4,
        "只测到 {tested} 颗键（<4）：几何或坐标映射没对上，判据等于没跑"
    );
}

/// 按生产链路渲染一档风格：`Module::draw` 的真实 DrawList → `translate_offset` → `DibTarget`。
///
/// 描边色与填色**不自己解析 JSON**——走生产的 `VkConfig::resolve_role`，与渲染取到的是同一份数
/// （自己 parse 一遍就会造出第二个真源， 已为此红过一次）。
fn render_cap_pixels(style: &str, ov: &[(&str, f32)]) -> Rendered {
    let mut ovm = BTreeMap::new();
    for (k, v) in ov {
        ovm.insert(format!("tokens.{k}"), ParamValue::Float(*v));
    }
    render_with_style_overrides(style, ovm)
}

/// 与 [`render_cap_pixels`] 同一条生产链路，只是覆盖项可以是任意 path（角色级颜色等）。
fn render_with_style_overrides(style: &str, ovm: BTreeMap<String, ParamValue>) -> Rendered {
    let mut so = BTreeMap::new();
    if !ovm.is_empty() {
        so.insert(style.to_string(), ovm);
    }
    let s = VirtualKeyboardSettings {
        enabled: true,
        layout: "ansi_104".to_string(),
        style: style.to_string(),
        key_size: 40,
        scale: 1.0,
        opacity: 1.0,
        placement: "top_left".into(),
        top_offset: 1.0,
        left_offset: 1.0,
        style_overrides: so,
        ..Default::default()
    };
    let mut cfg = Config {
        virtual_keyboard: s.clone(),
        ..Default::default()
    };
    // 本用例按纯色背景合成像素（描边/填色分类）；桌布推广后需显式关掉，
    // 否则半透明填色会透出桌布底色，像素读数不再是 CAP_BG 口径。
    cfg.keyboard_pet.deskmat_enabled = false;

    let vk_cfg = VkConfig::load(&s);
    let st = vk_cfg.resolve_role("key", StyleState::Idle);
    // 参考色必须**先按自带 alpha 合成到探针底色上**：荧光与黑金的描边是 `#00FFFFBF`，
    // 拿原始 RGB 去比，合成后的像素永远差一截，半透明那两档会读成「其它」。
    let comp = |c: Argb| -> [u8; 3] {
        let a = c.a() as u32;
        [
            ((c.r() as u32 * a + CAP_BG[0] as u32 * (255 - a)) / 255) as u8,
            ((c.g() as u32 * a + CAP_BG[1] as u32 * (255 - a)) / 255) as u8,
            ((c.b() as u32 * a + CAP_BG[2] as u32 * (255 - a)) / 255) as u8,
        ]
    };
    let (border, fill) = (comp(st.border), comp(st.fill));

    let mut module = VirtualKeyboardModule::new(&cfg);
    module.set_screen(ScreenRect {
        x: 0,
        y: 0,
        w: W as i32,
        h: H as i32,
    });
    let boxes: Vec<(String, (f32, f32, f32, f32))> = module
        .layout_boxes(&s)
        .iter()
        .map(|k| (k.label.clone(), (k.rect.x, k.rect.y, k.rect.w, k.rect.h)))
        .collect();

    let mut list = DrawList::new();
    Module::draw(&module, &mut list, &cfg);

    let mut ann = vec![0_u8; (W * H * 4) as usize];
    let mut engine = DWriteEngine::new();
    {
        let mut target = DibTarget::new(&mut ann, W, H);
        let mut canvas = target.make_canvas(&mut engine, 1.0);
        translate_offset(&list, &mut *canvas, 1.0, 0.0, 0.0);
    }
    // 预乘源 over 探针底色（覆盖窗合成同一条算式）。
    let mut frame = vec![0_u8; (W * H * 4) as usize];
    for i in 0..(W * H) as usize {
        let a = ann[i * 4 + 3] as u32;
        for c in 0..3 {
            let prem = ann[i * 4 + c] as u32;
            frame[i * 4 + c] = (prem + CAP_BG[c] as u32 * (255 - a) / 255).min(255) as u8;
        }
        frame[i * 4 + 3] = 255;
    }
    (frame, boxes, border, fill)
}

/// 图例描边的像素判据（的老判据， 从 modules 层搬到集成层）。
///
/// 默认黑色描边须在浅色文字盒里产生深色像素；把它覆盖成全透明后应显著减少。
/// 搬家理由：数像素必须握 `DibTarget`，而 modules 层禁引 `windui`；旧版写在
/// `src/modules/virtual_keyboard/tests.rs` 里用全限定路径 `windui::render::…`，
/// 绕过了只认 `use windui::` 的分层扫描器（扫描器已认全限定路径）。
#[test]
fn skin_text_outline_draws_dark_halo() {
    let count = |r: Rendered| -> usize {
        let (frame, boxes, _, _) = r;
        let mut dark = 0usize;
        for (label, (x, y, w, h)) in &boxes {
            if label.trim().is_empty() {
                continue;
            }
            let x0 = (*x as i32).clamp(0, W as i32 - 1) as usize;
            let y0 = (*y as i32).clamp(0, H as i32 - 1) as usize;
            let x1 = ((*x + *w) as i32).clamp(0, W as i32) as usize;
            let y1 = ((*y + *h) as i32).clamp(0, H as i32) as usize;
            for yy in y0..y1 {
                for xx in x0..x1 {
                    let i = (yy * W as usize + xx) * 4;
                    // 近黑：只有黑色描边会落到这里（探针底色 200,60,200 / 文字都偏亮）。
                    if frame[i] < 60 && frame[i + 1] < 60 && frame[i + 2] < 60 {
                        dark += 1;
                    }
                }
            }
        }
        dark
    };

    let with_halo = count(render_with_style_overrides("skin-ddnet", BTreeMap::new()));
    assert!(
        with_halo >= 10,
        "默认黑色描边应在浅色文字盒里产生至少 10 个深色像素，实得 {with_halo}"
    );
    let mut off = BTreeMap::new();
    off.insert(
        "roles.key.idle.text_outline".to_string(),
        ParamValue::Color("#00000000".into()),
    );
    let without = count(render_with_style_overrides("skin-ddnet", off));
    // 阈值取 90% 而不是“略低于实测值”：不同机器字体栅格化会让深色像素数有几个
    // 百分点浮动，但“描边至少多出 10% 深色像素”是稳定的定性判据；再严就会变成
    // 对某台机器字体渲染的过拟合。
    assert!(
        without * 10 <= with_halo * 9,
        "关闭描边后深色像素应至多为开启时的 90%（开 {with_halo} / 关 {without}）"
    );
}
