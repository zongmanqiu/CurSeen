//! 随包 HTML 工具的常驻门禁：布局器的四条行为判据从"一次性 temp 探针"升级成任何克隆者都能跑的测试。
//!
//! # 为什么要进门禁
//!
//! 布局器 / 皮肤裁切器 / 地图取图器是**随包发给用户的产品件**，但它们的逻辑判据一直只活在
//! 根 `temp/`（一次性区，随时会被清理）——改了 HTML 没有任何东西会替人验，
//! 文档里写"某某探针全过"就成了不可复现的断言。夹具因此搬进
//! `tests/fixtures/vk_html/`，本文件按相对路径自己定位布局器 HTML。
//!
//! # 判据形状（为什么不止看退出码）
//!
//! 每个夹具自己打印 `OK <条目>` / `FAIL <条目>` 与末行 `ALL PASS`。只断退出码会漏掉
//! "夹具根本没跑到断言"这种假绿（与 `踩坑记录-6` §17.29 同族），所以三条一起断：
//! 退出码 0、stdout 末尾是 `ALL PASS`、`OK` 行数 **不低于该夹具冻结的下限**。
//!
//! # 为什么允许跳过、但跳过必须出声
//!
//! 本机没有 Node 时这条测不了。三态化：`Skipped` 单独计数并打印，绝不记成 PASS
//! （`examples/vk_border_probe.rs` 定下的口径）。

use std::path::{Path, PathBuf};
use std::process::Command;

/// 夹具名 → `OK` 行下限。改夹具时同步这里；调低必须说明为什么。
const FIXTURES: &[(&str, usize)] = &[
    ("group_parts.js", 30),
    ("backdrop_text_and_save.js", 15),
    ("preset_game_and_outline.js", 18),
    ("outline_refresh_paths.js", 3),
    // 图层判据（2026-11-28）：侧键/滚轮/移动指示压住左右键与机身；当前 9 条断言。
    ("mouse_layer_order.js", 9),
];

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

fn node() -> Option<String> {
    let out = Command::new("node").arg("--version").output().ok()?;
    if out.status.success() {
        Some(String::from_utf8_lossy(&out.stdout).trim().to_string())
    } else {
        None
    }
}

#[test]
fn layouter_html_fixtures_all_pass() {
    let Some(version) = node() else {
        println!(
            "SKIPPED {} 条：本机没有 node —— 布局器 HTML 的行为判据**没测**，不是通过（装 Node 后重跑）",
            FIXTURES.len()
        );
        return;
    };
    let root = repo_root();
    let dir = root.join("main/tests/fixtures/vk_html");
    assert!(dir.is_dir(), "夹具目录不存在：{}", dir.display());
    let html = root.join("main/assets/VirtualKeyboards/虚拟键鼠布局器.html");
    assert!(html.is_file(), "随包布局器 HTML 不存在：{}", html.display());

    let mut ran = 0usize;
    for (name, floor) in FIXTURES {
        let p = dir.join(name);
        assert!(p.is_file(), "夹具缺失：{}", p.display());
        let out = Command::new("node")
            .arg(&p)
            .env("CURSEEN_VK_HTML", &html)
            .output()
            .unwrap_or_else(|e| panic!("{} 起不来：{e}", p.display()));
        let stdout = String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n");
        let oks = stdout.lines().filter(|l| l.starts_with("OK")).count();
        let failed: Vec<&str> = stdout.lines().filter(|l| l.starts_with("FAIL")).collect();
        assert!(
            out.status.success() && failed.is_empty() && stdout.contains("ALL PASS"),
            "{name} 未通过（node {version}）：FAIL 行 {failed:?}\n{}",
            stdout.lines().rev().take(12).collect::<Vec<_>>().join("\n")
        );
        assert!(
            oks >= *floor,
            "{name} 只跑出 {oks} 条断言，低于冻结下限 {floor} —— 判据等于没跑（夹具被删条目？还是没执行到？）"
        );
        println!("PASS {name}: {oks} 条断言（下限 {floor}）");
        ran += 1;
    }
    assert_eq!(ran, FIXTURES.len(), "夹具没跑全");
}
