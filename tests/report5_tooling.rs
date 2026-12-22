//! 第五份差异报告 L4/L5/L6/L8 的回归门禁。
//!
//! 四类都是「清单与实物不一致」：门禁分组没列全、补丁载体没标注、登记的字节数抄成
//! 字符数、example 没进 `Cargo.toml`。全部靠读文件 / 跑一次 `gate.py --list` 判定，
//! 不需要编译产品代码。

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;

fn crate_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn project_root() -> PathBuf {
    crate_root()
        .parent()
        .expect("main 目录应有上级项目根")
        .to_path_buf()
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path)
        .unwrap_or_else(|e| panic!("读 {} 失败：{e}", path.display()))
}

fn windui_src(name: &str) -> PathBuf {
    crate_root()
        .join("tools")
        .join("patches")
        .join("wind-ui-rust-0.35.0")
        .join("src")
        .join(name)
}

/// L4：`gate.py --list` 必须同时列出 `AREAS` 与 `SPECIAL`。
///
/// `SPECIAL` 里的组能被 `gate.py examples` / `gate.py md` 直接调用，却不显示在
/// `--list` 上，用户只看得到一半的组名。
#[test]
fn l4_gate_list_lists_special_groups_too() {
    let root = crate_root();
    let out = Command::new("python")
        .args(["-B", "tools/build/gate.py", "--list"])
        .current_dir(&root)
        .output()
        .expect("跑 `python -B tools/build/gate.py --list` 失败（需要 python 在 PATH 上）");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "`gate.py --list` 退出码 {:?}\nstdout:\n{stdout}\nstderr:\n{}",
        out.status.code(),
        String::from_utf8_lossy(&out.stderr)
    );
    let groups: BTreeSet<&str> = stdout
        .lines()
        .filter_map(|l| l.split_once('→').map(|(name, _)| name.trim()))
        .collect();
    for group in ["examples", "md", "behavior"] {
        assert!(
            groups.contains(group),
            "--list 没列出特殊组 {group}（SPECIAL）：用户从 --list 看不到这个可用组。\n\
             现有输出：\n{stdout}"
        );
    }
    assert!(
        groups.contains("paths"),
        "--list 不再列出普通组 paths：普通组列表被破坏了。\n现有输出：\n{stdout}"
    );
}

/// P3-5：特殊组必须真的跑各自对应的命令，而不是一律跑 examples 的编译检查。
///
/// 用 python 导入 `tools/build/gate.py` 并替换 `run` 记录调用参数：既不真编 cargo，
/// 又能断言「组名 → 命令」的映射（含 md/behavior 的定向测试过滤）。
#[test]
fn p35_gate_special_groups_dispatch_their_commands() {
    const SCRIPT: &str = r#"
import sys
sys.path.insert(0, "tools/build")
import gate

calls = []
def fake_run(args, label, require_test_results=False):
    calls.append((list(args), bool(require_test_results)))
    return True, 0.0
gate.run = fake_run

expected = {
    "examples": (["cargo", "check", "--release", "--examples", "--keep-going"], False),
    "md": (["cargo", "test", "--release", "--lib", "ui::md_rich"], True),
    "behavior": (["cargo", "test", "--release", "--test", "behavior_recipe"], True),
}
for group, want in expected.items():
    calls.clear()
    sys.argv = ["gate.py", group]
    rc = gate.main()
    assert rc == 0, (group, rc)
    assert calls == [want], (group, calls, want)

sys.argv = ["gate.py", "no_such_group"]
assert gate.main() == 2, "未知组必须仍被拒绝"
"#;
    let out = Command::new("python")
        .args(["-B", "-c", SCRIPT])
        .current_dir(crate_root())
        .output()
        .expect("跑 python 导入 gate.py 失败（需要 python 在 PATH 上）");
    assert!(
        out.status.success(),
        "gate.py 特殊组分派与预期不符：\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

/// L5：补丁 113 的载体 `sync.rs` 在 `send_without_wake` 附近必须有补丁号标注。
///
/// 归档副本与 `.3rdParty` 工作副本都要标：后者是真正参与编译的那份，前者是升级
/// 依赖时唯一的重放依据。`.3rdParty` 是下载来的、不在 git，缺席时只查归档副本。
#[test]
fn l5_patch_113_marker_sits_next_to_send_without_wake() {
    let mut targets = vec![windui_src("sync.rs")];
    let third_party = project_root()
        .join(".3rdParty")
        .join("wind-ui-rust-0.35.0")
        .join("src")
        .join("sync.rs");
    if third_party.exists() {
        targets.push(third_party);
    }

    let marker = "★ CurSeen 补丁 113";
    for path in targets {
        let text = read(&path);
        let lines: Vec<&str> = text.lines().collect();
        let at = lines
            .iter()
            .position(|l| l.contains("fn send_without_wake"))
            .unwrap_or_else(|| panic!("{} 里找不到 send_without_wake", path.display()));
        let lo = at.saturating_sub(8);
        let hi = (at + 8).min(lines.len());
        assert!(
            lines[lo..hi].iter().any(|l| l.contains(marker)),
            "{}:{} 附近没有 `{marker}` 标注（AGENTS.md §六.9：改过的第三方源码必须标补丁号）",
            path.display(),
            at + 1
        );
    }
}

/// 从「…（4,915 bytes）」这样的登记行里抠出数字（允许千位逗号）。
fn registered_bytes(line: &str) -> Option<u64> {
    let at = line.find("bytes")?;
    let mut digits = String::new();
    for c in line[..at].chars().rev() {
        if c.is_ascii_digit() {
            digits.push(c);
        } else if c == ',' || digits.is_empty() {
            continue;
        } else {
            break;
        }
    }
    digits.chars().rev().collect::<String>().parse().ok()
}

/// L6：`PATCHES.md` 登记的 `sync.rs` 大小必须等于文件实际字节数。
///
/// 旧值 4,915 是**字符数**（中文注释的 UTF-8 多字节让它远小于字节数），
/// 这类数字一旦靠手写就会再次漂移，所以每次都从文件重新量。
#[test]
fn l6_patches_md_sync_size_matches_real_bytes() {
    let record = crate_root()
        .join("tools")
        .join("patches")
        .join("wind-ui-rust-0.35.0")
        .join("PATCHES.md");
    let sync = windui_src("sync.rs");
    let text = read(&record);
    let lines: Vec<&str> = text.lines().collect();
    // 登记行本身只有哈希与长度，文件名在前一两行，故按「近邻提到 sync.rs」取行，
    // 而不是要求同一行同时出现两个词。
    let at = (0..lines.len())
        .find(|&i| {
            lines[i].contains("bytes")
                && lines[i.saturating_sub(3)..=i]
                    .iter()
                    .any(|l| l.contains("sync.rs"))
        })
        .expect("PATCHES.md 里找不到 sync.rs 的字节数登记行");
    let line = lines[at];
    let registered =
        registered_bytes(line).unwrap_or_else(|| panic!("登记行里解析不出字节数：{line}"));
    let actual = std::fs::metadata(&sync)
        .unwrap_or_else(|e| panic!("读 {} 元数据失败：{e}", sync.display()))
        .len();
    assert_eq!(
        registered,
        actual,
        "PATCHES.md 登记 sync.rs 为 {registered} bytes，实际 {actual} bytes（登记行：{line}）"
    );
}

/// L6 收尾：补上补丁标记后，登记哈希也必须跟着文件内容变化。
#[test]
fn l6_patches_md_sync_hash_matches_real_file() {
    let record = crate_root()
        .join("tools")
        .join("patches")
        .join("wind-ui-rust-0.35.0")
        .join("PATCHES.md");
    let sync = windui_src("sync.rs");
    let text = read(&record);
    let lines: Vec<&str> = text.lines().collect();
    fn hash_token(line: &str) -> Option<&str> {
        line.split(|c: char| !c.is_ascii_hexdigit())
            .find(|t| t.len() == 64 && t.bytes().all(|b| b.is_ascii_hexdigit()))
    }
    let at = (0..lines.len())
        .find(|&i| {
            lines[i].contains("bytes")
                && hash_token(lines[i]).is_some()
                && lines[i.saturating_sub(3)..=i]
                    .iter()
                    .any(|l| l.contains("sync.rs"))
        })
        .expect("PATCHES.md 里找不到 sync.rs 的 SHA256 登记行");
    let registered = hash_token(lines[at])
        .unwrap_or_else(|| panic!("登记行里解析不出哈希：{}", lines[at]))
        .to_ascii_uppercase();

    let out = Command::new("python")
        .args([
            "-B",
            "-c",
            "import hashlib,pathlib,sys;print(hashlib.sha256(pathlib.Path(sys.argv[1]).read_bytes()).hexdigest().upper())",
            sync.to_string_lossy().as_ref(),
        ])
        .output()
        .expect("运行 python 计算 SHA256 失败");
    assert!(
        out.status.success(),
        "python 哈希命令失败：{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let actual = String::from_utf8_lossy(&out.stdout).trim().to_ascii_uppercase();
    assert_eq!(
        registered, actual,
        "PATCHES.md 登记 sync.rs 为 {registered}，实际 {actual}（登记行：{}）",
        lines[at]
    );
}

/// L8：`examples/*.rs` 与 `Cargo.toml` 的 `[[example]] path` 必须一一对应。
///
/// cargo 会自动发现 examples，所以漏登记不会编译失败；但没有条目就没有用途注释，
/// 也声明不了 `required-features`。反向也查：登记了却删掉的文件是死条目。
#[test]
fn l8_every_example_is_registered_in_cargo_toml() {
    let root = crate_root();
    let cargo = read(&root.join("Cargo.toml"));
    let mut paths: Vec<String> = Vec::new();
    let mut in_example = false;
    for line in cargo.lines() {
        let t = line.trim();
        if t.starts_with('[') {
            in_example = t == "[[example]]";
            continue;
        }
        if !in_example {
            continue;
        }
        if let Some(rest) = t.strip_prefix("path") {
            let value = rest.trim_start().trim_start_matches('=').trim();
            if let Some(v) = value
                .strip_prefix('"')
                .and_then(|v| v.strip_suffix('"'))
            {
                paths.push(v.replace('\\', "/"));
            }
        }
    }

    let on_disk: BTreeSet<String> = std::fs::read_dir(root.join("examples"))
        .expect("读 examples/ 失败")
        .flatten()
        .filter(|e| {
            e.path()
                .extension()
                .is_some_and(|x| x == std::ffi::OsStr::new("rs"))
        })
        .map(|e| format!("examples/{}", e.file_name().to_string_lossy()))
        .collect();
    let registered: BTreeSet<String> = paths.iter().cloned().collect();

    let missing: Vec<&String> = on_disk.difference(&registered).collect();
    let dangling: Vec<&String> = registered.difference(&on_disk).collect();
    assert!(
        missing.is_empty() && dangling.is_empty(),
        "examples/*.rs 与 Cargo.toml 的 [[example]] path 必须一一对应：\n\
         未登记（磁盘有、Cargo.toml 没有）：{missing:?}\n\
         悬空（Cargo.toml 有、磁盘没有）：{dangling:?}"
    );
    assert_eq!(
        paths.len(),
        registered.len(),
        "Cargo.toml 有重复的 [[example]] path：{paths:?}"
    );
}
