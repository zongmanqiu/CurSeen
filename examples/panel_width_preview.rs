//! 面板**宽度**预览：同一棵生产内容树，在三档客户区宽度下拍 PNG，
//! 并量化"多出来的宽度到底有没有被用起来"。
//!
//! # 为什么要单独拍
//!
//! 用户问「主面板要不要给最大化按钮（现在是灰的）」。我的回答是：先别加按钮——
//! 各页是 `Element::col()` 一列卡片，控件行宽写死约 544px，**窗变宽只是右边多一片空白**。
//! 这句话必须用像素证明，否则就是我口头判断。判据取一个数：**最右有墨的列号**。
//!
//! - 用今天的 `col()`：1400 档的最右有墨列仍 ≈ 600 ⇒ 有 ~800px 空白 ⇒ "加了最大化也没用"成立。
//! - 换成 `flow()`（放不下自动折行）：1400 档的最右有墨列 ≈ 1380 ⇒ 宽度真的变成内容；
//!   而 616 档必须与今天**逐像素相同**（一行只放得下一张卡）。
//!
//! 走的是生产同一条路：`PanelModel::from_config(Config::default())` +
//! `ui::content::build_content(...)` + windui `Tree::layout_root(Size::new(W, H))` + `SkiaCanvas`。
//! 不自己复刻任何一行布局。
//!
//! 跑法（cwd = `main/`）：`cargo run --release --example panel_width_preview`
//! 产物：`temp/panel_width_preview/<页>_<宽>.png` + stdout 读数。

use std::path::PathBuf;

use curseen_ui::core::config::Config;
use curseen_ui::ui::content::build_content;
use curseen_ui::ui::model::PanelModel;
use curseen_ui::ui::store_state::StoreState;
use curseen_ui::ui::temp_usage::TempUsageState;
use curseen_ui::ui::tokens;
use curseen_ui::update::state::UpdateState;

use tiny_skia::{Color, Pixmap};
use windui::core::Tree;
use windui::prelude::*;
use windui::render::SkiaCanvas;
use windui::text::DWriteEngine;

/// 四档**内容区**宽：出厂 550（= 客户区 616 − 导航 66）、616、拖宽 900、最大化量级 1400。
///
/// ★ 这里喂给 `layout_root` 的是内容区宽（预览只拍内容树，没有导航列），
///   所以"出厂那一档"是 550 而不是 616。
const WIDTHS: [i32; 4] = [550, 616, 900, 1400];
/// 客户区高（出厂值，本轮只动宽）。
const H: i32 = 450;

fn main() {
    let out = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("temp")
        .join("panel_width_preview");
    std::fs::create_dir_all(&out).expect("建输出目录");

    // 与 nav 的常量对齐（页名只为文件名可读）。
    let pages: [(usize, &str); 7] = [
        (0, "trail"),
        (1, "key_display"),
        (2, "screen"),
        (3, "tool"),
        (4, "lua"),
        (5, "global"),
        (6, "about"),
    ];

    println!("页 / 宽 → 最右有墨列、墨迹列数、右侧空白宽");
    let mut baseline: Vec<(usize, i32, i32)> = Vec::new();
    for (idx, name) in pages {
        for w in WIDTHS {
            let pm = render_page(idx, w);
            let path = out.join(format!("{name}_{w}.png"));
            std::fs::write(&path, pm.encode_png().expect("PNG 编码")).expect("写 PNG");
            let (right, cols) = ink_stats(&pm);
            println!(
                "  {name:<11} w={w:<5} 最右有墨列={right:<5} 有墨列数={cols:<5} 右侧空白={}",
                w - right
            );
            baseline.push((idx, w, right));
        }
    }

    // 判据：616 档与 1400 档的"最右有墨列"若几乎相同，说明宽度没被用起来。
    let narrow = baseline
        .iter()
        .find(|(_, w, _)| *w == 616)
        .map(|(_, _, r)| *r);
    println!("\n（读数只描述事实：换列前后各跑一次，对比 1400 档的最右有墨列）");
    println!("616 档第一页最右有墨列 = {:?}", narrow);
}

/// 用生产建树路径渲染一页一宽。
fn render_page(page: usize, w: i32) -> Pixmap {
    let cfg = Config::default();
    let model = PanelModel::from_config(&cfg);
    let root = build_content(
        signal(page),
        // ★ 内容区按页惰性建树：要渲染哪页，就把哪页记成"访问过"。
        signal(vec![page]),
        &model,
        UpdateState::new(),
        StoreState::new(0),
        TempUsageState::new(),
        None,
    );
    let mut tree = Tree::new();
    let id = root.build(&mut tree);
    tree.root = Some(id);
    let mut engine = DWriteEngine::new();
    tree.layout_root(Size::new(w, H), &mut engine);

    let mut pm = Pixmap::new(w as u32, H as u32).expect("建离屏缓冲");
    let bg = tokens::BG;
    pm.fill(Color::from_rgba8(bg[0], bg[1], bg[2], 255));
    {
        let mut canvas = SkiaCanvas::with_text(&mut pm, &mut engine, 1.0);
        tree.paint(&mut canvas);
    }
    pm
}

/// 一列里有没有墨：与底色不同的像素 ≥ 3 个就算。
fn ink_stats(pm: &Pixmap) -> (i32, i32) {
    let bg = tokens::BG;
    let mut right = 0i32;
    let mut cols = 0i32;
    for x in 0..pm.width() {
        let mut ink = 0;
        for y in 0..pm.height() {
            let p = pm.pixels()[y as usize * pm.width() as usize + x as usize];
            let d = (p.blue() as i32 - bg[2] as i32).abs()
                + (p.green() as i32 - bg[1] as i32).abs()
                + (p.red() as i32 - bg[0] as i32).abs();
            if d > 24 {
                ink += 1;
            }
        }
        if ink >= 3 {
            right = x as i32 + 1;
            cols += 1;
        }
    }
    (right, cols)
}
