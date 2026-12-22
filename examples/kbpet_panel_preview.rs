//! 键盘桌宠设置卡的离屏预览（开发期工具，不进发布产物）。
//!
//! 走生产建树路径：`PanelModel::from_config` + `build_content` + `Tree::layout_root`
//! `SkiaCanvas`，把键盘页整页按出厂宽渲染成 PNG，用来验收「组合方案 / 形象调整 /
//! 键盘视角 / 键盘风格」四张子卡的排布与文案。
//!
//! 跑法（cwd = `main/`）：`cargo run --release --example kbpet_panel_preview`
//! 产物：`../temp/kbpet_panel_preview/keyboard_pet.png`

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

fn main() {
    let out = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("temp")
        .join("kbpet_panel_preview");
    std::fs::create_dir_all(&out).expect("建输出目录");

    let mut cfg = Config::default();
    // 卡片 id 以 `config::CARD_IDS` 为准（合并后：父卡 keyboard + 桌宠三张子卡）。
    for id in [
        "keyboard",
        "keyboard.tee",
        "keyboard.layout",
        "keyboard.place",
        "keyboard.view",
        "keyboard.style",
        "keyboard_pet.parts",
        "keyboard_pet.appearance",
        "keyboard_pet.bubble",
    ] {
        cfg.ui.expanded.insert(id.to_string(), true);
    }
    cfg.keyboard_pet.enabled = true;
    // ★ 2026-12-16 键盘合并：桌宠是「键盘 + Tee 桌宠」类型，键盘总开关不开整层不画。
    cfg.virtual_keyboard.enabled = true;
    cfg.virtual_keyboard.view_rot_x = 18.0;
    cfg.virtual_keyboard.view_rot_y = -12.0;
    cfg.virtual_keyboard.view_rot_z = 180.0;

    let w = 616;
    let h = 2100;
    let model = PanelModel::from_config(&cfg);
    let root = build_content(
        signal(1usize), // 键盘页
        signal(vec![1usize]), // 键盘页记成"访问过"（内容区按页惰性建树）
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
    tree.layout_root(Size::new(w, h), &mut engine);

    let mut pm = Pixmap::new(w as u32, h as u32).expect("建离屏缓冲");
    let bg = tokens::BG;
    pm.fill(Color::from_rgba8(bg[0], bg[1], bg[2], 255));
    {
        let mut canvas = SkiaCanvas::with_text(&mut pm, &mut engine, 1.0);
        tree.paint(&mut canvas);
    }
    let path = out.join("keyboard_pet.png");
    std::fs::write(&path, pm.encode_png().expect("PNG 编码")).expect("写 PNG");
    println!("{}", path.display());
}
