//! 启动顺序门禁：单实例仲裁 → 键盘资产迁移 → 配置 / 资产读取。
//!
//! 这三步的先后不是风格问题：二次启动的使命只是把 argv 交给首实例然后退出，
//! 它若先执行迁移，就会在 Handoff 之前搬文件、给旧目录留底；而迁移晚于配置或
//! 资产读取，读到的是还没合并的旧目录。故直接读源码钉住顺序。

use std::path::PathBuf;

fn main_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn read(rel: &str) -> String {
    let p = main_dir().join(rel);
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("读 {p:?} 失败：{e}"))
}

/// 迁移只能有一个入口：`lib.rs::run()` 里的那次。
/// `main.rs` 再调一次就会在 CLI 分流 / 单实例仲裁之前动文件。
#[test]
fn main_rs_does_not_migrate_keyboard_assets() {
    let src = read("src/main.rs");
    assert!(
        !src.contains("migrate_keyboard_assets("),
        "src/main.rs 不得调用 migrate_keyboard_assets：迁移必须在 run() 的单实例仲裁之后"
    );
}

/// 单实例仲裁必须早于迁移：Handoff 分支要在搬任何文件之前返回。
#[test]
fn instance_claim_precedes_keyboard_asset_migration() {
    let src = read("src/lib.rs");
    let claim = src
        .find("claim_instance(APP_ID)")
        .expect("src/lib.rs 必须在 run() 里仲裁单实例");
    let migrate = src
        .find("migrate_keyboard_assets(")
        .expect("src/lib.rs 必须在 run() 里执行键盘资产迁移");
    assert!(
        claim < migrate,
        "启动顺序反了：单实例仲裁（{claim}）必须先于资产迁移（{migrate}）"
    );
}

/// 迁移必须早于配置加载与任何资产读取：老目录合并完，后面的读取才看得到。
#[test]
fn keyboard_asset_migration_precedes_config_load() {
    let src = read("src/lib.rs");
    let migrate = src
        .find("migrate_keyboard_assets(")
        .expect("src/lib.rs 必须在 run() 里执行键盘资产迁移");
    let config = src
        .find("match Config::load()")
        .expect("src/lib.rs 必须在 run() 里加载配置");
    assert!(
        migrate < config,
        "启动顺序反了：资产迁移（{migrate}）必须先于 Config::load()（{config}）"
    );
}
