//! 官方光标皮肤源码安全门禁：把 A02 的静态判据固化进仓库测试。
//!
//! 为什么必须进仓库：光标皮肤跑在覆盖层里，一旦误用 `ctx:backdrop_circle`
//! （置 `WDA_EXCLUDEFROMCAPTURE`），光标会在录屏 / 直播里直接消失 —— 这是教学演示
//! 工具的生命线；而 `ctx:plus_circle` / `diamond_rot` / `glow` / `fill_polygon`
//! 走 `Blend::Plus` 加色，白底上主体会被冲淡发白。这类红线不能靠一次性检查，
//! 必须让任何后续改稿在 `cargo test` 当场被挡住。
//!
//! 判定口径与 `assets/docs/光标皮肤资产规范.md` 一致：剔除 Lua `--` 行注释后扫描；
//! 目录内不得混入可执行文件。

use std::fs;
use std::path::Path;

const HOVERDOT_DIR: &str = "assets/lua/HoverDot";
/// 官方纯矢量光标皮肤（目录即来源时唯一允许修改的本体文件）。
const CURSOR_SKIN: &str = "vector_cursor_skin.lua";

/// 禁用 token：抓屏镜片、加色混合、位图注入、沙箱逃逸。
const BANNED: [&str; 9] = [
    "backdrop_circle",
    "ctx:image",
    "plus_circle",
    "diamond_rot",
    "glow",
    "fill_polygon",
    "os.",
    "io.",
    "package.loadlib",
];

#[test]
fn official_cursor_skin_has_no_capture_plus_blend_or_escape() {
    let path = Path::new(HOVERDOT_DIR).join(CURSOR_SKIN);
    let src = fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("官方光标皮肤 {} 必须存在：{e}", path.display()));
    let code = src
        .lines()
        .filter(|line| !line.trim_start().starts_with("--"))
        .collect::<Vec<_>>()
        .join("\n");
    for token in BANNED {
        assert!(
            !code.contains(token),
            "{} 的代码区禁止出现 `{token}`（注释不算）：\n\
             · backdrop_circle 会让光标在录屏/直播中消失\n\
             · plus_circle / diamond_rot / glow / fill_polygon 是 Blend::Plus，白底发白\n\
             · ctx:image 会引入图片依赖与热点/DPI 泥潭\n\
             · os. / io. / package.loadlib 越出 Lua 沙箱",
            path.display()
        );
    }
}

#[test]
fn hoverdot_dir_contains_no_executables() {
    let dir = Path::new(HOVERDOT_DIR);
    let entries = fs::read_dir(dir).unwrap_or_else(|e| panic!("无法扫描 {}：{e}", dir.display()));
    for entry in entries {
        let entry = entry.expect("目录项可读");
        let ext = entry
            .path()
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        assert!(
            !matches!(ext.as_str(), "exe" | "dll" | "bat" | "ps1"),
            "官方 Lua 脚本目录不得混入可执行文件：{}",
            entry.path().display()
        );
    }
}
