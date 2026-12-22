//! 键名归一与左右手判定：把物理按键统一成 W3C `KeyboardEvent.code` 风格的名字
//! （`KeyA` / `ShiftLeft` / `MouseLeft` …）。
//!
//! 单独成文件的原因：这套映射被三处共用——虚拟键盘布局的键码（`board.rs`）、
//! 钩子事件转键名（`mod.rs`）、以及"按字符猜左右手"的手部计数。
//! 放在 `mod.rs` 里它就成了 2500 行门禁的常驻负担。

use crate::core::events::KeyCode;

/// 键盘左右半区（决定画哪只爪子）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hand {
    Left,
    Right,
}

/// 一个键属于哪只手。`None` = 不影响爪子（鼠标事件等）。
///
/// 分界按标准 US 布局的物理位置：`12345 qwert asdfg zxcvb` 归左手，
/// 其余归右手。数字键 6-0 在右手区（与打字姿势一致）。
pub fn hand_of(key: &KeyCode) -> Option<Hand> {
    const LEFT_CHARS: &str = "`12345qwertasdfgzxcvb";
    match key {
        KeyCode::Char(c) => {
            // 只覆盖字母数字；符号键落到右手，可接受（Shift 后的符号不追溯物理键位）。
            if LEFT_CHARS.contains(c.to_ascii_lowercase()) {
                Some(Hand::Left)
            } else {
                Some(Hand::Right)
            }
        }
        KeyCode::Space | KeyCode::Tab | KeyCode::CapsLock | KeyCode::Esc => Some(Hand::Left),
        KeyCode::Backspace | KeyCode::Enter => Some(Hand::Right),
        KeyCode::F(n) => Some(if *n <= 4 { Hand::Left } else { Hand::Right }),
        _ => None,
    }
}




/// `KeyCode` → W3C `KeyboardEvent.code` 风格键名（键盘板 `held` 表与实际键位共用）。
///
/// 例：`Char('a') → "KeyA"`、`Char('7') → "Num7"`（小键盘）/ `"Digit7"`（主键盘），
/// `LShift → "ShiftLeft"`、`Enter → "Return"`。返回 `None` 表示该键不对应任何位图。
///
/// 注意：`Char` 已被键盘钩子按 Shift 修正成实际字符（大写 A 也会进来），
/// 所以这里统一 `to_ascii_lowercase` 再映射。
pub fn key_code_name(key: &KeyCode) -> Option<String> {
    let name = match key {
        KeyCode::Char(c) => {
            let c = c.to_ascii_lowercase();
            if c.is_ascii_alphabetic() {
                format!("Key{}", c.to_ascii_uppercase())
            } else if c.is_ascii_digit() {
                // ★ 主键盘数字必须叫 DigitN，不能与 Num(N) 的 NumN 撞名：
                // held 表按名字匹配，撞名会让按下主键盘 7 时小键盘 Num7 一起亮
                // （虚拟键盘用 code_to_name 的 Char7/Num7 分名，本来就没这问题）。
                format!("Digit{c}")
            } else {
                match c {
                    ' ' => "Space".into(),
                    '`' => "BackQuote".into(),
                    '-' => "Minus".into(),
                    '=' => "Equal".into(),
                    '[' => "BracketLeft".into(),
                    ']' => "BracketRight".into(),
                    '\\' => "Backslash".into(),
                    ';' => "Semicolon".into(),
                    '\'' => "Quote".into(),
                    ',' => "Comma".into(),
                    '.' => "Period".into(),
                    '/' => "Slash".into(),
                    _ => return None,
                }
            }
        }
        KeyCode::F(n) => format!("F{n}"),
        KeyCode::Esc => "Escape".into(),
        KeyCode::Tab => "Tab".into(),
        KeyCode::CapsLock => "CapsLock".into(),
        KeyCode::Backspace => "Backspace".into(),
        KeyCode::Enter => "Return".into(),
        KeyCode::Space => "Space".into(),
        KeyCode::LShift => "ShiftLeft".into(),
        KeyCode::RShift => "ShiftRight".into(),
        KeyCode::LCtrl => "ControlLeft".into(),
        KeyCode::RCtrl => "ControlRight".into(),
        KeyCode::LAlt => "AltLeft".into(),
        KeyCode::RAlt => "AltRight".into(),
        KeyCode::Insert => "Insert".into(),
        KeyCode::Delete => "Delete".into(),
        KeyCode::Home => "Home".into(),
        KeyCode::End => "End".into(),
        KeyCode::PageUp => "PageUp".into(),
        KeyCode::PageDown => "PageDown".into(),
        KeyCode::Left => "ArrowLeft".into(),
        KeyCode::Right => "ArrowRight".into(),
        KeyCode::Up => "ArrowUp".into(),
        KeyCode::Down => "ArrowDown".into(),
        // 名字必须与布局解析后的 KeyCode 反向映射一致（layout::code_to_name），
        // 否则 held 表与键帽的 held_name 永远对不上。
        KeyCode::Num(n) if *n <= 9 => format!("Num{n}"),
        KeyCode::NumDiv => "NumDiv".into(),
        KeyCode::NumMul => "NumMul".into(),
        KeyCode::NumSub => "NumSub".into(),
        KeyCode::NumAdd => "NumAdd".into(),
        KeyCode::NumDot => "NumDot".into(),
        KeyCode::NumEnter => "NumEnter".into(),
        KeyCode::NumLock => "NumLock".into(),
        KeyCode::LWin => "LWin".into(),
        KeyCode::RWin => "RWin".into(),
        KeyCode::Menu => "Menu".into(),
        KeyCode::ScrollLock => "ScrollLock".into(),
        KeyCode::Pause => "Pause".into(),
        KeyCode::PrtSc => "PrtSc".into(),
        KeyCode::MouseLeft => "MouseLeft".into(),
        KeyCode::MouseRight => "MouseRight".into(),
        KeyCode::MouseMiddle => "MouseMiddle".into(),
        KeyCode::MouseX1 => "MouseX1".into(),
        KeyCode::MouseX2 => "MouseX2".into(),
        KeyCode::WheelUp => "WheelUp".into(),
        KeyCode::WheelDown => "WheelDown".into(),
        _ => return None,
    };
    Some(name)
}
