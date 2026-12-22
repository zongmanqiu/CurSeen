//! 第八份报告 P3-4 的回归门禁：`lint_notes` 剥行内码时必须与
//! `src/ui/md_rich.rs` 同一套词法——n 枚连续反引号只由**恰好 n 枚**的下一段
//! 游程闭合。
//!
//! 旧实现 `re.sub(r"`[^`]*`", "", line)` 只认单反引号：``**粗体** [链接](x)``
//! 会被拆成两段空 span，里面的 `**` / 链接反而暴露出来被误报。
//!
//! 直接跑生成器里的纯函数（python 导入 `tools/build/gen_update_json.py`），不需要
//! 发行 zip，也不需要改 HISTORY。

use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

fn crate_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// 用 stdin 把 notes 送进 `lint_notes`，返回（是否通过，stderr）。
fn lint(notes: &str) -> (bool, String) {
    const SCRIPT: &str = r#"
import importlib.util, sys

spec = importlib.util.spec_from_file_location(
    "gen_update_json", "tools/build/gen_update_json.py"
)
mod = importlib.util.module_from_spec(spec)
spec.loader.exec_module(mod)
try:
    mod.lint_notes(sys.stdin.read())
except SystemExit:
    sys.exit(1)
sys.exit(0)
"#;
    let mut child = Command::new("python")
        .args(["-B", "-c", SCRIPT])
        .current_dir(crate_root())
        .env("PYTHONIOENCODING", "utf-8")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("跑 `python -B -c ...` 失败（需要 python 在 PATH 上）");
    child
        .stdin
        .take()
        .expect("子进程 stdin 应可写")
        .write_all(notes.as_bytes())
        .expect("把 notes 写进 python stdin 失败");
    let out = child.wait_with_output().expect("等待 python 失败");
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

/// 双反引号包住的内容是字面：里面的 `**粗体**` 与链接不该被当成子集外语法。
#[test]
fn double_backtick_code_is_not_linted_as_markup() {
    let (ok, err) = lint("- 支持 ``**粗体** [链接](x)`` 的字面写法\n");
    assert!(ok, "双反引号包住的内容是字面，不该被误报：\n{err}");
}

/// 等长游程配对：双反引号里的单反引号是字面，只有末尾的双反引号才闭合。
///
/// 旧的单反引号正则会把中间那枚和末段的第一枚配成一对，把 `*x*` 漏到码外
/// 误报斜体。
#[test]
fn single_tick_inside_double_tick_run_stays_literal() {
    let (ok, err) = lint("- ``*x* ` y``\n");
    assert!(ok, "单反引号不该闭合双反引号游程：\n{err}");
}

/// 对照面：同样语法不在行内码里时必须继续失败（别把检查改瞎了）。
#[test]
fn same_syntax_outside_code_still_fails() {
    let (ok, err) = lint("- 普通 **粗体** [链接](x)\n");
    assert!(!ok, "代码外的链接必须继续被判为子集外语法");
    assert!(err.contains("链接"), "失败原因应是链接：\n{err}");
}

/// 围栏代码始终在子集外：三反引号不能被行内码词法吃掉。
#[test]
fn triple_backtick_fence_still_fails() {
    let (ok, err) = lint("```\ncode\n```\n");
    assert!(!ok, "围栏代码在子集外，必须继续失败");
    assert!(err.contains("围栏"), "失败原因应是围栏代码：\n{err}");
}
