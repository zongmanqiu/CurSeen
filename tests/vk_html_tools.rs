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
    let html = root.join("main/assets/Keyboard/虚拟键鼠布局器.html");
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

/// DDNet 资源页必须能脱离 CurSeen 单独打开：无宿主会话时零端口探测；有注入会话才带令牌走代理。
#[test]
fn ddnet_standalone_fixture_all_pass() {
    let Some(version) = node() else {
        println!("SKIPPED DDNet 独立运行判据：本机没有 node，未测试");
        return;
    };
    let root = repo_root();
    let fixture = root.join("main/tests/fixtures/vk_html/ddnet_standalone.js");
    let html = root.join("main/assets/Keyboard/DDNet.html");
    let out = Command::new("node")
        .arg(&fixture)
        .env("CURSEEN_DDNET_HTML", &html)
        .output()
        .unwrap_or_else(|e| panic!("{} 起不来：{e}", fixture.display()));
    let stdout = String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n");
    let oks = stdout.lines().filter(|l| l.starts_with("OK")).count();
    let failed: Vec<&str> = stdout.lines().filter(|l| l.starts_with("FAIL")).collect();
    assert!(
        out.status.success() && failed.is_empty() && stdout.contains("ALL PASS"),
        "DDNet 独立运行判据未通过（node {version}）：{failed:?}\n{stdout}"
    );
    assert!(oks >= 12, "DDNet 独立运行判据只跑了 {oks} 条，夹具可能没执行完");
    println!("PASS ddnet_standalone: {oks} 条断言");
}

/// 两把随包 HTML 都是自包含单文件：无外链脚本/样式/同目录资源，也不携带会话令牌。
#[test]
fn shipped_html_tools_are_self_contained_single_files() {
    let root = repo_root();
    for name in ["虚拟键鼠布局器.html", "DDNet.html"] {
        let p = root.join("main/assets/Keyboard").join(name);
        let html = std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("读 {} 失败：{e}", p.display()));
        for bad in ["<script src", "<link rel=\"stylesheet\"", "<link href", "src=\"assets/", "src=\"Keyboard/"] {
            assert!(!html.to_ascii_lowercase().contains(&bad.to_ascii_lowercase()), "{name} 仍依赖外部本地资源：{bad}");
        }
        assert!(html.contains("<script>"), "{name} 应内联脚本");
        assert!(html.contains("<style>"), "{name} 应内联样式");
        assert!(!html.contains("<script>window.__CURSEEN_PROXY__="), "{name} 随包原文不得内含代理会话注入");
    }
}

/// DDNet 工具页拼地图预览地址时必须整段编码文件名。
///
/// 只替换空格（旧写法）会让 `#` / `%` 原样进 URL：`#` 之后的内容是片段，根本不会
/// 发给上游；`%` 则可能被上游再解一次。`encodeURIComponent` 把两者分别编成
/// `%23` / `%25`，与本地代理白名单“只解一层、原样转发”的约定对齐。
#[test]
fn ddnet_map_url_encodes_the_whole_file_name() {
    let p = repo_root().join("main/assets/Keyboard/DDNet.html");
    let html = std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("读 {} 失败：{e}", p.display()));
    let line = html
        .lines()
        .find(|l| l.contains("function mapMapURL("))
        .expect("DDNet.html 应有 mapMapURL");
    assert!(
        line.contains("encodeURIComponent(name)"),
        "地图名必须整段编码：{line}"
    );
    assert!(!line.contains("replace(/ /g"), "不能只替换空格：{line}");
}
