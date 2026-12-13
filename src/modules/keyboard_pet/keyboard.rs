//! 键盘桌宠的键盘样式与图例翻转。
//!
//! 键位几何在 [`super::board`]（直接读虚拟键盘布局）；本文件只剩两件事：
//! - [`KeyboardPetStyle`]：键盘配色/圆角/字号，来自「键盘风格」UI 卡片（写 config）；
//! - [`flip_label`]：平面视角下键盘在人物对面（180°），图例用翻转字符集近似倒置。
//! 3D 视角不需要它——文字位图会随键帽四边形一起透视采样。

use crate::core::color::Argb;

/// 键盘桌宠键盘样式。与虚拟键盘 `styles/*.style.json` 同 schema（tokens/roles/states），
/// 只读本模块用到的字段；字段缺失时逐项回落到硬编码默认（视觉与旧 `flat_dark` 一致）。
#[derive(Clone, Debug)]
pub(super) struct KeyboardPetStyle {
    raw: serde_json::Value,
}

impl KeyboardPetStyle {
    /// 没有样式配置时的内建默认。
    pub(super) fn builtin() -> Self {
        Self {
            raw: serde_json::Value::Null,
        }
    }

    pub(super) fn from_json(v: serde_json::Value) -> Self {
        Self { raw: v }
    }

    /// 是否没有样式配置（诊断 / 测试用）。
    #[allow(dead_code)]
    pub(super) fn is_builtin(&self) -> bool {
        self.raw.is_null()
    }

    /// 继承顺序与虚拟键盘一致：role.state → role.idle → tokens。
    ///
    /// ★ 三级回落必须是**逐级**的：`roles.key` 存在、但 `pressed` 这一档没写某个 token
    /// （甚至整档缺失）时，仍要继续往 `idle` 和 `tokens` 找。写成
    /// `roles.get(role)?.get(state)?.get(key)` 会在 `?` 处直接返回 `None`——
    /// 只定义了 idle 的样式一按下去就丢色，退回硬编码默认色。
    fn field(&self, role: &str, state: &str, key: &str) -> Option<&serde_json::Value> {
        let states = self.raw.get("roles").and_then(|r| r.get(role));
        let pick = |s: &str| states.and_then(|v| v.get(s)).and_then(|v| v.get(key));
        pick(state)
            .or_else(|| pick("idle"))
            .or_else(|| self.raw.get("tokens").and_then(|t| t.get(key)))
    }

    pub(super) fn color(&self, role: &str, state: &str, key: &str, default: Argb) -> Argb {
        self.field(role, state, key)
            .and_then(|v| v.as_str())
            .and_then(Argb::parse_hex)
            .unwrap_or(default)
    }

    pub(super) fn num(&self, role: &str, state: &str, key: &str, default: f32) -> f32 {
        self.field(role, state, key)
            .and_then(|v| v.as_f64())
            .unwrap_or(default as f64) as f32
    }
}

/// ASCII 的"翻过来还能认"字形表：字符序反转 + 每个字形取倒置近似。
/// 渲染契约没有文字旋转（windui 的 draw_text 不带角度），平面视角用翻转字符集得到
/// 180° 的观感，不给每帧文字加离线光栅化成本；3D 视角走 `text_raster` 的位图采样。
fn flip_char(c: char) -> char {
    match c {
        'a' => 'ɐ',
        'b' => 'q',
        'c' => 'ɔ',
        'd' => 'p',
        'e' => 'ǝ',
        'f' => 'ɟ',
        'g' => 'ƃ',
        'h' => 'ɥ',
        'i' => 'ᴉ',
        'j' => 'ɾ',
        'k' => 'ʞ',
        'l' => 'l',
        'm' => 'ɯ',
        'n' => 'u',
        'o' => 'o',
        'p' => 'd',
        'q' => 'b',
        'r' => 'ɹ',
        's' => 's',
        't' => 'ʇ',
        'u' => 'n',
        'v' => 'ʌ',
        'w' => 'ʍ',
        'x' => 'x',
        'y' => 'ʎ',
        'z' => 'z',
        'A' => '∀',
        'B' => 'q',
        'C' => 'Ɔ',
        'D' => 'p',
        'E' => 'Ǝ',
        'F' => 'ɟ',
        'G' => 'ƃ',
        'H' => 'H',
        'I' => 'ᴉ',
        'J' => 'ɾ',
        'K' => 'ʞ',
        'L' => 'L',
        'M' => 'W',
        'N' => 'N',
        'O' => 'O',
        'P' => 'd',
        'Q' => 'b',
        'R' => 'ɹ',
        'S' => 'S',
        'T' => 'ʇ',
        'U' => '∩',
        'V' => 'ʌ',
        'W' => 'M',
        'X' => 'X',
        'Y' => 'λ',
        'Z' => 'Z',
        '0' => '0',
        '1' => 'Ɩ',
        '2' => 'ᄅ',
        '3' => 'Ɛ',
        '4' => 'ㄣ',
        '5' => 'ϛ',
        '6' => '9',
        '7' => 'ㄥ',
        '8' => '8',
        '9' => '6',
        '!' => '¡',
        '(' => ')',
        ')' => '(',
        ',' => '\'',
        '\'' => ',',
        '-' => '-',
        '.' => '.',
        '/' => '\\',
        '\\' => '/',
        ':' => ':',
        ';' => '؛',
        '<' => '>',
        '=' => '=',
        '>' => '<',
        '?' => '¿',
        '[' => ']',
        ']' => '[',
        '^' => 'v',
        '_' => '‾',
        '`' => ',',
        '{' => '}',
        '|' => '|',
        '}' => '{',
        '~' => '~',
        other => other,
    }
}

/// 倒置近似：字符序反转 + 逐字取翻转字形。
pub(super) fn flip_label(s: &str) -> String {
    s.chars().rev().map(flip_char).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn style_inherits_role_state_then_tokens() {
        let v: serde_json::Value = serde_json::from_str(
            r##"{"tokens":{"fill":"#010203FF","radius":0.5},
                "roles":{"key":{"idle":{"border":"#0A0B0CFF"},
                                "pressed":{"fill":"#FF0000FF"}}}}"##,
        )
        .unwrap();
        let s = KeyboardPetStyle::from_json(v);
        assert_eq!(
            s.color("key", "idle", "fill", Argb(0xFFFFFFFF)),
            Argb(0xFF010203)
        );
        assert_eq!(
            s.color("key", "idle", "border", Argb(0xFFFFFFFF)),
            Argb(0xFF0A0B0C)
        );
        assert_eq!(
            s.color("key", "pressed", "fill", Argb(0xFFFFFFFF)),
            Argb(0xFFFF0000)
        );
        assert!((s.num("key", "idle", "radius", 0.0) - 0.5).abs() < 1e-6);
        assert_eq!(
            s.color("key", "idle", "text", Argb(0xFF123456)),
            Argb(0xFF123456)
        );
        assert!(!s.is_builtin());
    }

    #[test]
    fn legend_is_upside_down() {
        assert_eq!(flip_label("A"), "∀");
        assert_eq!(flip_label("W"), "M");
        assert_eq!(flip_label("D"), "p");
    }
}
