//! 第五份报告剩余项的文字一致性门禁。
//!
//! 这些缺陷都是"文档 / 注释说的"与"代码实际做的"不一致：单看任何一处都通顺，
//! 只有把两边对照才现形。故每条判据都直接读源码或随包资产，钉住**现在的事实**，
//! 防止旧口径被再次写回去。

use std::path::PathBuf;

fn main_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn read(rel: &str) -> String {
    let p = main_dir().join(rel);
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("读 {p:?} 失败：{e}"))
}

/// M4：键盘资产说明里两处旧口径自相矛盾（"桌宠自有、与虚拟键盘解耦" / "各自独立"），
/// 而现行实现是两块键盘共用一个布局池。同时布局清单必须跟得上磁盘：
/// 漏列 `game_large` 就是这次报告指出的旧清单。
#[test]
fn keyboard_asset_readme_describes_one_shared_layout_pool() {
    let body = read("assets/Keyboard/README.md");
    for stale in ["与虚拟键盘解耦", "与虚拟键盘各自独立"] {
        assert!(
            !body.contains(stale),
            "assets/Keyboard/README.md 仍写着旧口径「{stale}」：两块键盘已共享布局池"
        );
    }
    for fact in ["共享布局池", "同一份布局文件"] {
        assert!(
            body.contains(fact),
            "assets/Keyboard/README.md 缺少共享口径「{fact}」"
        );
    }

    let layouts = main_dir().join("assets/Keyboard/layouts");
    let mut names: Vec<String> = std::fs::read_dir(&layouts)
        .unwrap_or_else(|e| panic!("读 {layouts:?} 失败：{e}"))
        .filter_map(Result::ok)
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            name.strip_suffix(".layout.json").map(str::to_string)
        })
        .collect();
    names.sort();
    assert!(!names.is_empty(), "随包布局目录为空：是不是路径变了？");
    for name in names {
        let listed = format!("`{name}`");
        assert!(
            body.contains(&listed),
            "assets/Keyboard/README.md 的布局清单漏了磁盘上存在的 {listed}"
        );
    }
}

/// L1（2026-12-22 整改后重写）：`main.rs` 只负责 CLI 分流与启动基础设施，键盘资产
/// 迁移已移入 `lib.rs::run()` 的单实例仲裁之后。旧注释却承诺"无头入口同样能看到
/// 合并后的目录"，而 `run_cli` 先分流退出，根本走不到迁移。
#[test]
fn main_keeps_the_cli_split_first_and_does_not_migrate() {
    let src = read("src/main.rs");
    assert!(
        !src.contains("无头入口同样要看到合并后的目录"),
        "src/main.rs 注释仍在承诺 --mcp 等无头入口会执行键盘资产迁移（实际 run_cli 先分流退出）"
    );
    assert!(
        !src.contains("migrate_keyboard_assets("),
        "src/main.rs 不得再调用迁移：它必须在单实例仲裁之后执行（见 lib.rs::run）"
    );

    let cli = src.find("run_cli").expect("main.rs 必须有 CLI 分流");
    let run = src
        .find("curseen_ui::run()")
        .expect("main.rs 必须启动 GUI");
    assert!(
        cli < run,
        "源码顺序变了：CLI 分流必须仍在 GUI 启动之前（现在 cli={cli} run={run}）"
    );
}

/// L7：2.4.0 README 的「设计要点」整节曾被删掉，其中「配置即面板」在全仓现行
/// 文档里再也搜不到。这四条要点必须留在现行 README。
#[test]
fn root_readme_keeps_the_design_highlights() {
    let body = read("README.md");
    for key in ["设计要点", "分层", "配置即面板", "目录即来源", "技术栈"] {
        assert!(body.contains(key), "README.md 缺少设计要点「{key}」");
    }
}
