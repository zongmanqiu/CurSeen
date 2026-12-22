//! 键帽描边「四边等厚」的像素探针（开发期工具，不进发布产物）。
//!
//! # 为什么需要它
//!
//! 2026-11-27 用户实测（截图）：单色-暗夜 的描边**只在右侧和下方看得到**，左侧与上方没有，
//! 「圆角设置为 0 时就没有这个问题」，并且怀疑这是普遍现象。
//!
//! 这条判据只能用像素说话：键帽几何、描边矩形、内衬矩形在数值上都"看起来对"，
//! 而症状是**某两条边的墨迹被后面的填色盖掉**——只有渲染完数每边的颜色序列才看得见。
//!
//! # 走的是生产链路
//!
//! `Config.virtual_keyboard` → `Module::draw` 产出**生产同一个 DrawList** →
//! 生产翻译层 `translate_offset` → `DibTarget`（与分层覆盖窗同一个软件光栅）→ 预乘合成 → 数像素。
//! 键位矩形直接取生产的 `layout_boxes`，不自己重算几何。
//!
//! 跑法（cwd 必须是 `main/`）：
//!   cargo run --release --example vk_border_probe
//! 输出：`temp/vk_border_probe/` 下若干 PNG + stdout 判据；判据不过退出码 1。

use std::path::{Path, PathBuf};

use curseen_ui::core::color::Argb;
use curseen_ui::core::config::{Config, ParamValue, VirtualKeyboardSettings};
use curseen_ui::core::draw::DrawList;
use curseen_ui::core::geometry::Rect;
use curseen_ui::core::paths;
use curseen_ui::modules::virtual_keyboard::VirtualKeyboardModule;
use curseen_ui::platform::display::ScreenRect;

use curseen_ui::runtime::render::translate_offset;
use windui::render::{DibTarget, RenderTarget};
use windui::text::DWriteEngine;

const W: u32 = 1400;
const H: u32 = 900;
/// 描边粗细：原 `virtual_keyboard::BORDER_W` 常量已升级为出厂配置
/// `virtual_keyboard.border_width`（同一口径的物理像素），探针取它的出厂值。
const BORDER_W: f32 = 1.0;
/// 背景色：必须与填色、描边都拉得开，否则「根本没画」与「被填色盖掉」读起来一模一样。
const BG: [u8; 3] = [200, 60, 200];
/// 渲染结果：合成像素、键位矩形（图例 + 外接框）、描边参考色、填色参考色。
type Rendered = (
    Vec<u8>,
    Vec<(String, (f32, f32, f32, f32))>,
    [u8; 3],
    [u8; 3],
);

/// 一档对照：(风格, token 覆盖表, 说明)。
type Case = (&'static str, &'static [(&'static str, f32)], &'static str);

/// 每条边向内扫几像素取颜色序列。
const SCAN: usize = 5;

/// 一条边的读数：向内 SCAN 像素的颜色类别序列 + 第一枚描边墨迹落在第几像素。
#[derive(Debug)]
struct Edge {
    seq: Vec<&'static str>,
    rgb: Vec<[u8; 3]>,
    first_border_at: Option<usize>,
    first_fill_at: Option<usize>,
    /// 边界**外侧**那一像素的类别（圆角 0 走"墨迹压边"分支时，右/下的描边在这里）。
    outside: &'static str,
}

impl Edge {
    /// 人读的一行：`左 [B F F F F] 描边@无 填色@0 rgb(90,101,133|42,48,64|…)`
    fn line(&self, name: &str) -> String {
        format!(
            "{name} [{}] 描边@{:?} 填色@{:?} 外侧={} rgb({})",
            self.seq.join(" "),
            self.first_border_at,
            self.first_fill_at,
            self.outside,
            self.rgb
                .iter()
                .map(|p| format!("{},{},{}", p[0], p[1], p[2]))
                .collect::<Vec<_>>()
                .join("|")
        )
    }
}

fn main() {
    let out_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("temp")
        .join("vk_border_probe");
    std::fs::create_dir_all(&out_dir).expect("建输出目录");

    let mut fails: Vec<String> = Vec::new();
    let mut checks = 0usize;
    let mut skips = 0usize;

    // (风格, token 覆盖, 说明)。★ 圆角 0 那一档必须带 gap>0 一起跑：
    // 只覆盖 radius 时 gap 仍是风格默认 0，邻键的描边会替它把那一列空白补上，症状复现不出来
    // （2026-11-27 用户实测的正是 radius=0 + gap=9 这一格，见 seam_report 的判据）。
    let cases: [Case; 6] = [
        (
            "keymouse_dark",
            &[("radius", 6.0)],
            "单色-暗夜 圆角6（ 用户截图那一档）",
        ),
        ("keymouse_dark", &[("radius", 0.0)], "单色-暗夜 圆角0"),
        (
            "zh_light",
            &[("radius", 6.0)],
            "双色-银白 圆角6（另一套有描边的）",
        ),
        (
            "ansi_dual",
            &[("radius", 6.0)],
            "双色-荧光 圆角6（描边带 alpha）",
        ),
        ("curseen_default", &[], "单色-黑金 风格自带圆角0（对照）"),
        (
            "vhand_dark",
            &[("radius", 0.0), ("gap", 9.0), ("unit", 45.0)],
            "单色-终端绿 radius0 + gap9 + unit45（2026-11-27 用户实测这一档露出一列背景）",
        ),
    ];

    for (style, ov, label) in cases {
        let radius = ov.iter().find(|(k, _)| *k == "radius").map(|(_, v)| *v);
        let (frame, boxes, border, fill) = render(style, ov, &out_dir, label);
        // 取中间那一行的几颗键：避开最外圈（可能被窗口边缘裁）与角落圆弧。
        let mut tested = 0;
        for (idx, bx) in boxes.iter().enumerate() {
            if tested >= 3 {
                break;
            }
            match seam_report(&frame, bx, border, fill, BG) {
                SeamOutcome::Fail(msg) => {
                    checks += 1;
                    fails.push(format!("{style} r={radius:?} 键#{idx} {}：{msg}", bx.0));
                    println!("    [FAIL] {msg}");
                }
                SeamOutcome::Pass => {
                    checks += 1;
                    println!("    [PASS] 四边描边与填色相接（无背景夹缝）");
                }
                SeamOutcome::Skipped => {
                    // ★ 跳过必须与通过分开记：旧版把"映射没对上"也打 PASS，
                    //   读数里"全绿"和"症状根本没跑到"不可分辨。
                    skips += 1;
                    println!("    [SKIP] 这颗键不适合测（太小或中心非填色，坐标映射没对上）");
                }
            }
            let Some(e) = edge_report(&frame, bx, border, fill, BG) else {
                continue;
            };
            let (l, t, r, b, d) = (&e.0, &e.1, &e.2, &e.3, &e.4);
            println!("\n[{style} r={radius:?}] 键 #{idx} {}", bx.0);
            for line in [
                l.line("左"),
                t.line("上"),
                r.line("右"),
                b.line("下"),
                d.line("对角(读数)"),
            ] {
                println!("    {line}");
            }
            // 判据：四条边都得有描边墨迹，且描边必须是**最外圈**（前面不许出现填色）。
            for (edge_name, e) in [("左", l), ("上", t), ("右", r), ("下", b)] {
                checks += 1;
                // 用户看的是"这条边有没有一条 1px 描边"。两种落点都算数：
                //   · 圆角 >0 —— windui 把传入矩形当**墨迹外框**，描边在键帽矩形**内侧**那一列；
                //   · 圆角 =0 —— 我们自己的翻译层把墨迹**压在边界上**，右/下经物理像素吸附后
                //     落到外接矩形**外侧**那一列（实测包围盒留 3px 余量，不会被窗口裁掉）。
                let inner_ok = match (e.first_border_at, e.first_fill_at) {
                    (Some(p), Some(fq)) => p < fq,
                    (Some(_), None) => true,
                    (None, _) => false,
                };
                // 邻键共用同一列（gap=0）时内外都可能是描边色，那正是"这条边看得见"，
                // 所以判据只问"有没有"，不问"只有一边有"。
                let ok = inner_ok || e.outside == "B";
                if !ok {
                    fails.push(format!(
                        "{style} r={radius:?} 键#{idx} {} {edge_name}侧：{}",
                        bx.0,
                        e.line(edge_name)
                    ));
                    println!("    [FAIL] {edge_name}侧看不见 1px 描边（内侧与外侧都没有）");
                } else {
                    println!("    [PASS] {edge_name}侧描边在最外圈");
                }
            }
            tested += 1;
        }
        if tested == 0 {
            fails.push(format!("{style}：一颗键都没测到（几何/坐标映射对不上）"));
        }
        println!("\n=== {label}：测了 {tested} 颗键 ===");
    }

    bbox_overflow_section();
    pure_stroke_section(&out_dir);
    println!(
        "\n判据 {checks} 条，失败 {} 条，跳过 {skips} 颗键（跳过不计入通过）",
        fails.len()
    );
    for f in &fails {
        println!("  FAIL {f}");
    }
    if !fails.is_empty() {
        std::process::exit(1);
    }
    println!("OK 四边描边等厚且都在最外圈");
}

/// 渲染一档配置，返回合成后的像素 + 键位矩形 + 该风格的描边/填色。
fn render(style: &str, ov: &[(&str, f32)], out_dir: &Path, label: &str) -> Rendered {
    let (border, fill) = style_colors(style);
    let mut cfg = Config::default();
    let mut overrides: std::collections::BTreeMap<String, ParamValue> =
        std::collections::BTreeMap::new();
    for (k, v) in ov {
        overrides.insert(format!("tokens.{k}"), ParamValue::Float(*v));
    }
    let mut style_overrides: std::collections::BTreeMap<
        String,
        std::collections::BTreeMap<String, ParamValue>,
    > = std::collections::BTreeMap::new();
    if !overrides.is_empty() {
        style_overrides.insert(style.to_string(), overrides);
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
        style_overrides,
        ..Default::default()
    };
    cfg.virtual_keyboard = s.clone();

    let screen = ScreenRect {
        x: 0,
        y: 0,
        w: W as i32,
        h: H as i32,
    };
    let mut module = VirtualKeyboardModule::new(&cfg);
    module.set_screen(screen);
    let boxes = module.layout_boxes(&s);

    let mut list = DrawList::new();
    curseen_ui::modules::Module::draw(&module, &mut list, &cfg);

    let mut ann = vec![0_u8; (W * H * 4) as usize];
    let mut engine = DWriteEngine::new();
    {
        let mut target = DibTarget::new(&mut ann, W, H);
        let mut canvas = target.make_canvas(&mut engine, 1.0);
        translate_offset(&list, &mut *canvas, 1.0, 0.0, 0.0);
    }
    let mut frame = vec![0_u8; (W * H * 4) as usize];
    for i in 0..(W * H) as usize {
        let a = ann[i * 4 + 3] as u32;
        // 预乘源 over 不透明底色（覆盖窗合成同一条算式，不必反预乘再乘回去）。
        for c in 0..3 {
            let prem = ann[i * 4 + c] as u32;
            let out = prem + (BG[c] as u32 * (255 - a)) / 255;
            frame[i * 4 + c] = out.min(255) as u8;
        }
        frame[i * 4 + 3] = 255;
    }
    let png = out_dir.join(format!("{}__{}.png", style, tag(ov)));
    if let Err(e) = write_png(&png, W, H, &frame) {
        eprintln!("写 PNG 失败 {}: {e}", png.display());
        std::process::exit(2);
    }
    println!("已写出 {} （{label}）", png.display());

    // 夹具自查（覆盖表同时给了 unit 与 gap 时）：步进必须等于 (unit+gap)×dpi、首键宽等于 unit×dpi。
    // 上一版夹具只覆盖了 radius、gap 仍是风格默认 0 ⇒ "用户那一格"根本没被跑到，判据绿的是没生效的夹具。
    let unit_ov = ov.iter().find(|(k, _)| *k == "unit").map(|(_, v)| *v);
    let gap_ov = ov.iter().find(|(k, _)| *k == "gap").map(|(_, v)| *v);
    if let (Some(du), Some(dg)) = (unit_ov, gap_ov) {
        let dpi = curseen_ui::platform::display::dpi_scale();
        // 步进取**同一行里相邻两键**的最小 x 差：`boxes` 按行序排，
        // 而 Esc 与 F1 之间本来就多隔一个 u，直接拿 boxes[1]-boxes[0] 会把夹具判成没落地。
        let mut step = f32::MAX;
        for a in &boxes {
            for b in &boxes {
                if a.rect.y == b.rect.y && b.rect.x > a.rect.x {
                    step = step.min(b.rect.x - a.rect.x);
                }
            }
        }
        let want = (du + dg) * dpi;
        assert!(
            (step - want).abs() < 1.5,
            "夹具没落地：{style} 同行相邻键步进 {step:.1} ≠ (unit{du}+gap{dg})×dpi={want:.1}（dpi={dpi}）"
        );
        let min_w = boxes.iter().map(|k| k.rect.w).fold(f32::MAX, f32::min);
        assert!(
            (min_w - du * dpi).abs() < 1.5,
            "夹具没落地：{style} 最窄键宽 {min_w:.1} ≠ unit{du}×dpi={:.1}",
            du * dpi
        );
        println!("    夹具自查 OK：步进 {step:.1}、最窄键宽 {min_w:.1}（dpi={dpi}）");
    }

    let rects = boxes
        .iter()
        .map(|k| (k.label.clone(), (k.rect.x, k.rect.y, k.rect.w, k.rect.h)))
        .collect();
    (frame, rects, border, fill)
}

/// 最小复现：**只**调一次 `stroke_round_rect`（不画填色），看墨迹到底落在哪几列。
///
/// 黑金（圆角 0）那档读到的是纯背景——描边根本没画到右/下，与"被填色盖掉"是两回事。
/// 这一段把我们的绘制顺序摘掉，只剩 windui 一个函数，谁漏画一目了然。
/// 圆角 0 那一档的读数：描边落在键帽外接矩形**外** 1px，而覆盖窗是按包围盒开的。
///
/// 这不是判据（判据看圆角 >0 的那几档），是把风险量出来：如果最右/最下一颗键的
/// 描边列超出包围盒，那 1px 就会被窗口裁掉——用户看到的是"整块键盘右/下没有边线"。
fn bbox_overflow_section() {
    println!("\n=== 圆角 0（黑金）：描边列 vs 布局包围盒 读数 ===");
    for style in ["curseen_default", "keymouse_dark"] {
        let mut cfg = Config::default();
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
            ..Default::default()
        };
        cfg.virtual_keyboard = s.clone();
        let mut module = VirtualKeyboardModule::new(&cfg);
        module.set_screen(ScreenRect {
            x: 0,
            y: 0,
            w: W as i32,
            h: H as i32,
        });
        let boxes = module.layout_boxes(&s);
        let (bx, by, bw, bh) = module.layout_world_bounds(&s).expect("布局应有包围盒");
        let max_x = boxes.iter().fold(0.0f32, |m, k| m.max(k.rect.x + k.rect.w));
        let max_y = boxes.iter().fold(0.0f32, |m, k| m.max(k.rect.y + k.rect.h));
        // 圆角 0 走的是"墨迹压在边界上"那条分支 ⇒ 右/下各多出一列。
        println!(
            "    {style}: 包围盒 x {bx:.0}..{:.0} y {by:.0}..{:.0}；最右键右缘 {max_x:.0}、最下键下缘 {max_y:.0}",
            bx + bw,
            by + bh
        );
        println!(
            "    {style}: 圆角 0 时描边要画到 {}/{}，包围盒右缘/下缘 = {}/{} ⇒ {}",
            max_x + 1.0,
            max_y + 1.0,
            bx + bw,
            by + bh,
            if max_x + 1.0 > bx + bw || max_y + 1.0 > by + bh {
                "超出包围盒（会被窗口裁掉）"
            } else {
                "仍在包围盒内"
            }
        );
    }
}

fn pure_stroke_section(out_dir: &Path) {
    const PW: u32 = 60;
    const PH: u32 = 60;
    let border = [0u8, 255, 255];
    println!("\n=== 纯描边最小复现（矩形 10,10,40,30，只 stroke 不 fill）===");
    for radius in [0.0f32, 6.0f32] {
        let mut list = DrawList::new();
        list.stroke_round_rect(
            Rect::new(10.0, 10.0, 40.0, 30.0),
            radius,
            BORDER_W,
            Argb::new(255, border[0], border[1], border[2]),
        );
        let mut ann = vec![0_u8; (PW * PH * 4) as usize];
        {
            let mut engine = DWriteEngine::new();
            let mut target = DibTarget::new(&mut ann, PW, PH);
            let mut canvas = target.make_canvas(&mut engine, 1.0);
            translate_offset(&list, &mut *canvas, 1.0, 0.0, 0.0);
        }
        let mut frame = vec![0_u8; (PW * PH * 4) as usize];
        for i in 0..(PW * PH) as usize {
            let a = ann[i * 4 + 3] as u32;
            for c in 0..3 {
                frame[i * 4 + c] =
                    (ann[i * 4 + c] as u32 + (BG[c] as u32 * (255 - a)) / 255).min(255) as u8;
            }
            frame[i * 4 + 3] = 255;
        }
        let is_border = |ix: i32, iy: i32| -> bool {
            let i = ((iy * PW as i32 + ix) * 4) as usize;
            kind(
                [frame[i], frame[i + 1], frame[i + 2]],
                border,
                [50, 15, 50],
                BG,
            ) == "B"
        };
        // 沿 y=25（水平边中段）与 x=30（垂直边中段）各数一遍墨迹列/行号。
        let cols: Vec<i32> = (0..PW as i32).filter(|x| is_border(*x, 25)).collect();
        let rows: Vec<i32> = (0..PH as i32).filter(|y| is_border(30, *y)).collect();
        println!("    r={radius:>4} 水平中线 y=25 墨迹列 = {cols:?}");
        println!("    r={radius:>4} 垂直中线 x=30 墨迹行 = {rows:?}");
        let png = out_dir.join(format!("pure_stroke_r{}.png", radius as i32));
        if let Err(e) = write_png(&png, PW, PH, &frame) {
            eprintln!("写 PNG 失败 {}: {e}", png.display());
        }
    }
}

fn tag(ov: &[(&str, f32)]) -> String {
    if ov.is_empty() {
        return "styleDefault".to_string();
    }
    ov.iter()
        .map(|(k, v)| format!("{k}{}", *v as i32))
        .collect::<Vec<_>>()
        .join("_")
}

/// 读风格 JSON 里的键帽 idle 描边色与填色（判据的分类器基准，不硬编码颜色）。
fn style_colors(style: &str) -> ([u8; 3], [u8; 3]) {
    let p = paths::keyboard_asset_dir()
        .join("styles")
        .join(format!("{style}.style.json"));
    let txt = std::fs::read_to_string(&p).expect("读风格 JSON");
    let v: serde_json::Value = serde_json::from_str(&txt).expect("风格 JSON 解析");
    let idle = &v["roles"]["key"]["idle"];
    // 参考色必须**先按自带 alpha 合成到探针底色上**：荧光与黑金的描边是 #00FFFFBF，
    // 拿原始 RGB 去比，合成后的像素永远差着一截，半透明那两档会读成「其它」。
    let get = |k: &str| -> [u8; 3] {
        let s = idle[k]
            .as_str()
            .or_else(|| v["tokens"][k].as_str())
            .unwrap_or("#000000FF")
            .to_string();
        let h = s.trim().trim_start_matches('#');
        let byte = |i: usize| -> u8 { u8::from_str_radix(&h[i * 2..i * 2 + 2], 16).unwrap_or(0) };
        let (r, g, bl) = (byte(0), byte(1), byte(2));
        let al = if h.len() >= 8 { byte(3) } else { 255 };
        let f = al as u32;
        [
            ((r as u32 * f + (BG[0] as u32) * (255 - f)) / 255) as u8,
            ((g as u32 * f + (BG[1] as u32) * (255 - f)) / 255) as u8,
            ((bl as u32 * f + (BG[2] as u32) * (255 - f)) / 255) as u8,
        ]
    };
    (get("border"), get("fill"))
}

/// 一颗键的四周颜色序列。返回 `Skipped` = 这颗键不适合测（太小、或中心不是填色），
/// `Pass` = 四边都接得上，`Fail` = 出现了用户看到的那种缝。
///
/// ★ 三种结果必须区分：旧版把"跳过"也打 PASS，读数里"全绿"和"症状根本没跑到"不可分辨
/// （自己踩过：夹具没覆盖 gap，60 条判据全绿而症状没复现）。
enum SeamOutcome {
    Skipped,
    Pass,
    Fail(String),
}

/// 跨四条边界的连续性读数：外侧 2 像素 → 内侧 4 像素，逐个归类。
///
/// 判据断的是**内层关系**（谁挨着谁），不是"这一侧有没有描边"：
/// 圆角 0 那条分支把描边压在键帽外接矩形外面一列，"有没有"照样成立，
/// 中间却夹着一列背景——用户看到的"键帽颜色和边框线之间有很小的间隔"就是这个。
fn seam_report(
    frame: &[u8],
    bx: &(String, (f32, f32, f32, f32)),
    border: [u8; 3],
    fill: [u8; 3],
    bg: [u8; 3],
) -> SeamOutcome {
    let (x, y, w, h) = bx.1;
    let (x, y, w, h) = (
        x.round() as i32,
        y.round() as i32,
        w.round() as i32,
        h.round() as i32,
    );
    if w < 12 || h < 12 {
        return SeamOutcome::Skipped;
    }
    let px = |ix: i32, iy: i32| -> &'static str {
        if ix < 0 || iy < 0 || ix >= W as i32 || iy >= H as i32 {
            return "?";
        }
        let i = ((iy * W as i32 + ix) * 4) as usize;
        kind([frame[i], frame[i + 1], frame[i + 2]], border, fill, bg)
    };
    // 中心必须是填色，否则坐标映射没对上，读数作废。
    if px(x + w / 2, y + h / 2) != "F" {
        return SeamOutcome::Skipped;
    }
    // 每条边：只扫**内侧**贴着边的 4 格。判据：出现背景格之前必须先出现填色格
    // （内侧贴着边本该是「描边…然后填色…」，中间夹一格背景就是用户看到的间隔）。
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
        let seq: Vec<&'static str> = cells.iter().map(|(ix, iy)| px(*ix, *iy)).collect();
        let f = seq.iter().position(|c| *c == "F");
        let g = seq.iter().position(|c| *c == "G");
        match (f, g) {
            (Some(_), None) => {}
            (Some(fi), Some(gi)) if gi > fi => {}
            (Some(fi), Some(gi)) => {
                return SeamOutcome::Fail(format!(
                    "{name}侧内侧先遇到背景再遇到填色：{}（G@{gi} F@{fi}）",
                    seq.join("")
                ));
            }
            (None, _) => {
                return SeamOutcome::Fail(format!("{name}侧内侧 4 格读不到填色：{}", seq.join("")));
            }
        }
    }
    SeamOutcome::Pass
}

fn edge_report(
    frame: &[u8],
    bx: &(String, (f32, f32, f32, f32)),
    border: [u8; 3],
    fill: [u8; 3],
    bg: [u8; 3],
) -> Option<(Edge, Edge, Edge, Edge, Edge)> {
    let (x, y, w, h) = bx.1;
    let (x, y, w, h) = (
        x.round() as i32,
        y.round() as i32,
        w.round() as i32,
        h.round() as i32,
    );
    if w < 12 || h < 12 {
        return None;
    }
    let px = |ix: i32, iy: i32| -> [u8; 3] {
        if ix < 0 || iy < 0 || ix >= W as i32 || iy >= H as i32 {
            return [255, 0, 255];
        }
        let i = ((iy * W as i32 + ix) * 4) as usize;
        [frame[i], frame[i + 1], frame[i + 2]]
    };
    // 中心必须是填色：不是就说明"键位矩形 ↔ 像素"映射没对上，判据当场作废而不是假绿。
    if kind(px(x + w / 2, y + h / 2), border, fill, bg) != "F" {
        println!("    [SKIP] 键 {} 中心不是填色，坐标映射没对上", bx.0);
        return None;
    }
    // 沿边的中点取样，避开圆角弧。
    let scan = |start: (i32, i32), step: (i32, i32)| -> Edge {
        let mut seq = Vec::new();
        let mut rgb = Vec::new();
        let mut first_border_at = None;
        let mut first_fill_at = None;
        for i in 0..SCAN {
            let p = px(start.0 + step.0 * i as i32, start.1 + step.1 * i as i32);
            rgb.push(p);
            let k = kind(p, border, fill, bg);
            seq.push(if k == "B" {
                "B"
            } else if k == "F" {
                "F"
            } else {
                "."
            });
            if k == "B" && first_border_at.is_none() {
                first_border_at = Some(i);
            }
            if k == "F" && first_fill_at.is_none() {
                first_fill_at = Some(i);
            }
        }
        let out = px(start.0 - step.0, start.1 - step.1);
        Edge {
            seq,
            rgb,
            first_border_at,
            first_fill_at,
            outside: kind(out, border, fill, bg),
        }
    };
    Some((
        scan((x, y + h / 2), (1, 0)),          // 左边：向右扫
        scan((x + w / 2, y), (0, 1)),          // 上边：向下扫
        scan((x + w - 1, y + h / 2), (-1, 0)), // 右边：向左扫
        scan((x + w / 2, y + h - 1), (0, -1)), // 下边：向上扫
        scan((x, y), (1, 1)),                  // 左上角对角线：只读数，不当判据
    ))
}

/// 把一颗像素按颜色距离归到描边 / 填色 / 背景 / 其它。
///
/// 三类都要分：`填色是纯黑` 与 `背景是纯黑` 在只有两类参考时读起来一模一样，
/// 于是"描边被填色盖掉"与"描边根本没画"分不开（2026-11-27 黑金那一档就卡在这）。
fn kind(p: [u8; 3], border: [u8; 3], fill: [u8; 3], bg: [u8; 3]) -> &'static str {
    let d = |a: [u8; 3], b: [u8; 3]| -> i32 {
        (a[0] as i32 - b[0] as i32).pow(2)
            + (a[1] as i32 - b[1] as i32).pow(2)
            + (a[2] as i32 - b[2] as i32).pow(2)
    };
    let (db, df, dg) = (d(p, border), d(p, fill), d(p, bg));
    let best = db.min(df).min(dg);
    if best > 90 * 90 * 3 {
        return ".";
    }
    if db <= df && db <= dg {
        "B"
    } else if df <= dg {
        "F"
    } else {
        "G"
    }
}

/// 最小 PNG 写出（无压缩 zlib + CRC），与既有探针同一份实现口径。
fn write_png(path: &std::path::Path, w: u32, h: u32, rgba: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    fn chunk(out: &mut Vec<u8>, ty: &[u8; 4], data: &[u8]) {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        out.extend_from_slice(ty);
        out.extend_from_slice(data);
        let mut crc_input = Vec::new();
        crc_input.extend_from_slice(ty);
        crc_input.extend_from_slice(data);
        out.extend_from_slice(&crc32(&crc_input).to_be_bytes());
    }
    fn crc32(bytes: &[u8]) -> u32 {
        let mut crc = !0u32;
        for &b in bytes {
            crc ^= b as u32;
            for _ in 0..8 {
                crc = (crc >> 1) ^ (0xEDB8_8320 & !(crc & 1));
            }
        }
        !crc
    }
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&w.to_be_bytes());
    ihdr.extend_from_slice(&h.to_be_bytes());
    ihdr.push(8); // bit depth
    ihdr.push(6); // RGBA
    ihdr.extend_from_slice(&[0, 0, 0]);
    let mut raw = Vec::new();
    for y in 0..h {
        raw.push(0u8); // filter none
        raw.extend_from_slice(
            &rgba[(y as usize * w as usize * 4)..((y as usize + 1) * w as usize * 4)],
        );
    }
    let mut idat = Vec::new();
    // zlib stored blocks（每块 ≤ 65535，不压缩）
    idat.extend_from_slice(&[0x78, 0x01]);
    let mut rest = raw.as_slice();
    loop {
        let n = rest.len().min(65535);
        let last = n == rest.len();
        idat.push(if last { 1 } else { 0 });
        idat.extend_from_slice(&(n as u16).to_be_bytes());
        idat.extend_from_slice(&(n as u16 ^ 0xFFFF).to_be_bytes());
        idat.extend_from_slice(&rest[..n]);
        rest = &rest[n..];
        if last {
            break;
        }
    }
    idat.extend_from_slice(&adler32(&raw).to_be_bytes());
    let mut png = Vec::new();
    png.extend_from_slice(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
    chunk(&mut png, b"IHDR", &ihdr);
    chunk(&mut png, b"IDAT", &idat);
    chunk(&mut png, b"IEND", b"");
    let mut f = std::fs::File::create(path)?;
    f.write_all(&png)?;
    Ok(())
}

fn adler32(bytes: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for &x in bytes {
        a = (a + x as u32) % 65521;
        b = (b + a) % 65521;
    }
    (b << 16) | a
}
