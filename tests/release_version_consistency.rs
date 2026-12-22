//! 发行脚本的版本互校：`pack_release.py` / `gen_update_json.py` 的 `--version`
//! 必须等于 `Cargo.toml [package].version`。
//!
//! 版本号会同时出现在 zip 文件名、update.json 与双源下载地址里；任何一处对不上，
//! 发出去的包就会自称另一个版本，而更新端只按版本号与文件名校验。这里让两个脚本
//! 都从 Cargo.toml 取唯一正本，并钉住"传错版本直接失败"。

use std::path::PathBuf;
use std::process::Command;

fn crate_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// 跑一段 python 或一个脚本，返回（是否成功，stdout，stderr）。
fn run_python(args: &[&str]) -> (bool, String, String) {
    let out = Command::new("python")
        .args(args)
        .current_dir(crate_root())
        .env("PYTHONIOENCODING", "utf-8")
        .output()
        .expect("跑 python 失败（需要 python 在 PATH 上）");
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

/// 两个脚本读到的 Cargo 版本必须一致、且就是 Cargo.toml 里的那一个；
/// 匹配时通过，不匹配时 `SystemExit`。
#[test]
fn both_scripts_read_the_same_cargo_version() {
    const SCRIPT: &str = r#"
import importlib.util, pathlib, re

def load(name, path):
    spec = importlib.util.spec_from_file_location(name, path)
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod

pack = load("pack_release", "tools/build/pack_release.py")
upd = load("gen_update_json", "tools/build/gen_update_json.py")
toml = pathlib.Path("Cargo.toml").read_text(encoding="utf-8-sig")
want = re.search(r'(?ms)^\[package\].*?^version\s*=\s*"([^"]+)"', toml).group(1)
assert pack.cargo_package_version() == want, (pack.cargo_package_version(), want)
assert upd.cargo_package_version() == want, (upd.cargo_package_version(), want)
# 正确版本必须通过互校（不退出）
pack.require_version_matches_cargo(want)
upd.require_version_matches_cargo(want)
for mod in (pack, upd):
    try:
        mod.require_version_matches_cargo("9.9.9")
    except SystemExit as e:
        assert e.code == 1, e.code
    else:
        raise AssertionError("版本不一致时应 SystemExit")
"#;
    let (ok, out, err) = run_python(&["-B", "-c", SCRIPT]);
    assert!(ok, "版本互校失败：\n{out}\n{err}");
}

/// CLI 层也要直接失败（不是只在函数里），且报错点明与 Cargo.toml 不一致。
#[test]
fn cli_rejects_a_version_that_differs_from_cargo() {
    for args in [
        vec!["-B", "tools/build/pack_release.py", "--version", "9.9.9"],
        vec![
            "-B",
            "tools/build/gen_update_json.py",
            "--version",
            "9.9.9",
            "--zip",
            "not-there.zip",
        ],
    ] {
        let (ok, out, err) = run_python(&args);
        assert!(!ok, "{args:?} 应在版本不一致时失败：\n{out}\n{err}");
        assert!(
            err.contains("Cargo.toml"),
            "{args:?} 的报错应点明 Cargo.toml：\n{err}"
        );
    }
}
