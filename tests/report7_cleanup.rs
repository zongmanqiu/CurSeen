//! 第七份报告两项清理的回归测试（源码扫描式）：
//! 1. `keyboard_pet_placement` 死信号链（只写不读）彻底删除；
//! 2. `PetBoard::draw` 未读取的 `_border_w` 形参及调用点末参删除。
//!
//! 扫描而不是行为测试：两项都是「代码里不该再存在的东西」，运行期行为不变，
//! 只有源码本身能证明它们没被重新加回来。

use std::fs;
use std::path::{Path, PathBuf};

fn crate_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn read(rel: &str) -> String {
    let path = crate_root().join(rel);
    fs::read_to_string(&path).unwrap_or_else(|e| panic!("读不到 {}: {e}", path.display()))
}

fn collect_rs(dir: &Path, out: &mut Vec<PathBuf>) {
    let entries = fs::read_dir(dir).unwrap_or_else(|e| panic!("列不出 {}: {e}", dir.display()));
    for entry in entries {
        let path = entry.expect("目录项可读").path();
        if path.is_dir() {
            collect_rs(&path, out);
        } else if path.extension().and_then(|e| e.to_str()) == Some("rs") {
            out.push(path);
        }
    }
}

/// 取 `needle`（须以 `(` 结尾）之后每个调用括号内的参数文本。
fn call_args<'a>(text: &'a str, needle: &str) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(pos) = text[from..].find(needle) {
        let open = from + pos + needle.len();
        let mut depth = 1usize;
        let mut i = open;
        for b in text.as_bytes()[open..].iter() {
            match *b {
                b'(' => depth += 1,
                b')' => depth -= 1,
                _ => {}
            }
            i += 1;
            if depth == 0 {
                break;
            }
        }
        assert_eq!(depth, 0, "`{needle}` 在偏移 {open} 处括号不配对");
        out.push(&text[open..i - 1]);
        from = i;
    }
    out
}

/// 参数个数 = 顶层逗号数 + 1（括号/方括号/花括号内的逗号不算）。
fn arg_count(args: &str) -> usize {
    if args.trim().is_empty() {
        return 0;
    }
    let mut depth = 0i32;
    let mut n = 1;
    for ch in args.chars() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            ',' if depth == 0 => n += 1,
            _ => {}
        }
    }
    // 尾随逗号不是又一个参数。
    if args.trim_end().ends_with(',') {
        n -= 1;
    }
    n
}

#[test]
fn keyboard_pet_placement_signal_is_gone() {
    let mut files = Vec::new();
    collect_rs(&crate_root().join("src/ui"), &mut files);
    assert!(!files.is_empty(), "src/ui 下应有源码");
    for f in files {
        let text = fs::read_to_string(&f).unwrap_or_else(|e| panic!("读不到 {}: {e}", f.display()));
        assert!(
            !text.contains("keyboard_pet_placement"),
            "{} 仍有 keyboard_pet_placement（死信号链应整条删除）",
            f.display()
        );
    }
}

#[test]
fn apply_does_not_write_keyboard_pet_placement() {
    let text = read("src/ui/model/apply.rs");
    assert!(
        !text.contains("cfg.keyboard_pet.placement"),
        "apply.rs 不应再写回 cfg.keyboard_pet.placement（渲染只读 virtual_keyboard.placement）"
    );
}

#[test]
fn board_draw_has_no_unused_border_width_param() {
    let text = read("src/modules/keyboard_pet/board.rs");
    assert!(
        !text.contains("_border_w"),
        "board.rs 的 draw 不应再有未读取的 _border_w 形参"
    );
}

#[test]
fn board_draw_call_sites_pass_only_used_args() {
    for (file, needle) in [
        ("src/modules/keyboard_pet/scene.rs", "kb.draw("),
        ("src/modules/keyboard_pet/tests_bubbles.rs", "board.draw("),
    ] {
        let text = read(file);
        let calls = call_args(&text, needle);
        assert!(!calls.is_empty(), "{file} 应有 {needle} 调用");
        for (i, args) in calls.iter().enumerate() {
            assert_eq!(
                arg_count(args),
                8,
                "{file} 第 {} 个 {needle} 调用参数个数不对（_border_w 末参应已删）：{args}",
                i + 1
            );
            assert!(
                !args.contains("border_w()"),
                "{file} 第 {} 个 {needle} 调用仍在传 border_w()：{args}",
                i + 1
            );
        }
    }
}
