//! 键盘桌宠的键盘样式与图例翻转。
//!
//! 键位几何在 [`super::board`]（直接读虚拟键盘布局）；本文件只剩两件事：
//! - [`KeyboardPetStyle`]：键盘配色/圆角/字号，来自「键盘风格」UI 卡片（写 config）；
//! - [`flip_label`]：平面视角下键盘在人物对面（180°），图例用翻转字符集近似倒置。
//!   3D 视角不需要它——文字位图会随键帽四边形一起透视采样。

use std::rc::Rc;

#[cfg(test)]
use crate::core::color::Argb;
use crate::core::geometry::Rect;
use crate::modules::virtual_keyboard::plate::PlateStyle;
use crate::modules::virtual_keyboard::skin::{MapCanvas, SkinDraw};
use crate::modules::virtual_keyboard::style::{ResolvedStyle, StyleState};
use crate::modules::virtual_keyboard::vk_config::VkConfig;

#[cfg(test)]
use super::board::{UNIFIED_BORDER, UNIFIED_IDLE, UNIFIED_PRESSED};

/// 键间空隙的兜底值（相对 1u）：桌宠此前唯一的空间距（2026-12-09 调定的观感）。
/// 2026-12-15 起生产路径的 gap 来自 vk 风格 `tokens.gap ÷ tokens.unit`
/// （`style::resolve` 写进 JSON 的 `gap_u`，随「键间空隙」控件生效）；
/// 内建默认与旧 JSON 缺字段时回落本值。
#[cfg(test)]
pub(super) const GAP_U_FALLBACK: f32 = 0.06;

/// 键盘桌宠键盘样式。与虚拟键盘 `styles/*.style.json` 同 schema（tokens/roles/states），
/// 只读本模块用到的字段；字段缺失时逐项回落到硬编码默认（视觉与旧 `flat_dark` 一致）。
/// 顶层 `gap_u`（键间空隙，相对 1u）由 `style::resolve` 从 vk 风格换算写入。
#[derive(Clone, Debug)]
pub(super) enum KeyboardPetStyle {
    /// 测试注入的旧 JSON 样式（只读角色色/圆角/字号比）；生产不构造。
    #[cfg(test)]
    Legacy(serde_json::Value),
    /// 生产路径：与虚拟键盘共用同一份 VkConfig（完整风格引擎）。
    Shared(Rc<VkConfig>),
}

impl KeyboardPetStyle {
    /// 没有样式配置时的内建默认（UNIFIED_* 回落）。2026-12-15 起生产路径恒走
    /// `style::resolve`（vk 同链解析，永不空），本构造只剩测试注入用。
    #[cfg(test)]
    pub(super) fn builtin() -> Self {
        Self::Legacy(serde_json::Value::Null)
    }

    #[cfg(test)]
    pub(super) fn from_json(v: serde_json::Value) -> Self {
        Self::Legacy(v)
    }

    pub(super) fn shared(cfg: Rc<VkConfig>) -> Self {
        Self::Shared(cfg)
    }

    /// 是否没有样式配置（诊断 / 测试用）。
    #[cfg(test)]
    pub(super) fn is_builtin(&self) -> bool {
        matches!(self, Self::Legacy(v) if v.is_null())
    }

    pub(super) fn shared_unit(&self) -> Option<f32> {
        match self {
            Self::Shared(cfg) => Some(cfg.unit()),
            #[cfg(test)]
            Self::Legacy(_) => None,
        }
    }

    #[cfg(test)]
    fn legacy_raw(&self) -> Option<&serde_json::Value> {
        match self {
            Self::Legacy(v) => Some(v),
            Self::Shared(_) => None,
        }
    }

    fn style_state(state: &str) -> StyleState {
        match state {
            "pressed" => StyleState::Pressed,
            "locked" => StyleState::Locked,
            _ => StyleState::Idle,
        }
    }

    /// 键间空隙（相对 1u）。见 [`GAP_U_FALLBACK`]。
    pub(super) fn gap_u(&self) -> f32 {
        match self {
            Self::Shared(cfg) => {
                let unit = cfg.unit().max(0.001);
                (cfg.gap() / unit).max(0.0)
            }
            #[cfg(test)]
            Self::Legacy(raw) => raw
                .get("gap_u")
                .and_then(|v| v.as_f64())
                .unwrap_or(GAP_U_FALLBACK as f64) as f32,
        }
    }

    /// 键帽描边粗细（**物理像素**，2026-12-15 全局化：来自 vk `defaults.borderWidth`
    /// / `settings.border_width`，`style::resolve` 写进 JSON 的 `border_w`）。
    /// JSON 缺字段回落 1.0（= 全局化前的现行观感）。
    pub(super) fn border_w(&self) -> f32 {
        match self {
            Self::Shared(cfg) => {
                use crate::modules::virtual_keyboard::vk_config::Bind;
                cfg.num(&Bind::BorderWidth).max(0.5)
            }
            #[cfg(test)]
            Self::Legacy(raw) => raw
                .get("border_w")
                .and_then(|v| v.as_f64())
                .unwrap_or(1.0) as f32,
        }
    }

    /// 继承顺序与虚拟键盘 `StyleResolver::resolve_paint` 一致（2026-12-15 起镜像）：
    /// tokens → 各级 role.idle（根 → 全名逐级覆盖）→（非 idle 态）states.<state>
    /// → 各级 role.<state>。
    ///
    /// ★ 必须走**角色前缀链**：键的真实角色是全名（如 `key.function.fkey` /
    /// `mouse.body`），风格声明的却是组级角色（`key.function` / `mouse`）——
    /// 只查全名会全部落空，风格里的鼠标组/功能键组全部失效（用户实测）。
    /// ★ 三级回落必须是**逐字段**的：`roles.key` 存在、但 `pressed` 这一档没写
    /// 某个 token（甚至整档缺失）时，仍要继续沿链往上找——只定义了 idle 的样式
    /// 一按下去就丢色，退回硬编码默认色。
    #[cfg(test)]
    fn field(&self, role: &str, state: &str, key: &str) -> Option<&serde_json::Value> {
        let raw = self.legacy_raw()?;
        let prefixes = role_prefixes(role);
        let layer = |prefix: &str| raw.get("roles").and_then(|r| r.get(prefix));
        let pick = |prefix: &str, s: &str| {
            layer(prefix)
                .and_then(|v| v.get(s))
                .and_then(|v| v.get(key))
        };
        let mut found = raw.get("tokens").and_then(|t| t.get(key));
        for prefix in &prefixes {
            if let Some(v) = pick(prefix, "idle") {
                found = Some(v);
            }
        }
        if state != "idle" {
            if let Some(v) = raw
                .get("states")
                .and_then(|s| s.get(state))
                .and_then(|v| v.get(key))
            {
                found = Some(v);
            }
            for prefix in &prefixes {
                if let Some(v) = pick(prefix, state) {
                    found = Some(v);
                }
            }
        }
        found
    }

    #[cfg(test)]
    pub(super) fn color(&self, role: &str, state: &str, key: &str, default: Argb) -> Argb {
        match self {
            Self::Shared(cfg) => {
                let st = cfg.resolve_role(role, Self::style_state(state));
                match key {
                    "fill" => st.fill,
                    "text" => st.text,
                    "border" => st.border,
                    "side" => st.side,
                    _ => default,
                }
            }
            #[cfg(test)]
            Self::Legacy(_) => self
                .field(role, state, key)
                .and_then(|v| v.as_str())
                .and_then(Argb::parse_hex)
                .unwrap_or(default),
        }
    }

    pub(super) fn num(&self, role: &str, state: &str, key: &str, default: f32) -> f32 {
        match self {
            Self::Shared(cfg) => match key {
                "font_ratio" => cfg.font_size() / cfg.unit().max(0.001),
                "radius" => cfg.resolve_role(role, Self::style_state(state)).radius,
                _ => default,
            },
            #[cfg(test)]
            Self::Legacy(_) => self
                .field(role, state, key)
                .and_then(|v| v.as_f64())
                .unwrap_or(default as f64) as f32,
        }
    }

    #[cfg(test)]
    fn legacy_resolved(&self, role: &str, state: &str) -> ResolvedStyle {
        let down = state == "pressed";
        let fill = self.color(
            "key",
            state,
            "fill",
            if down { UNIFIED_PRESSED } else { UNIFIED_IDLE },
        );
        let fill = self.color(role, state, "fill", fill);
        let border = self.color(role, state, "border", UNIFIED_BORDER);
        let text = self.color(
            role,
            state,
            "text",
            if down {
                Argb(0xFFFFFFFF)
            } else {
                Argb(0xFFFF0000)
            },
        );
        let radius = self.num(role, state, "radius", 0.16);
        ResolvedStyle {
            fill,
            fill_pressed: fill,
            text,
            text_outline: None,
            border,
            radius,
            side: Argb::TRANSPARENT,
            depth: 0.0,
            image: None,
            image_slice: None,
        }
    }
}

impl PlateStyle for KeyboardPetStyle {
    fn opacity(&self) -> f32 {
        match self {
            Self::Shared(cfg) => cfg.opacity(),
            #[cfg(test)]
            Self::Legacy(_) => 1.0,
        }
    }
    fn border_w(&self) -> f32 {
        KeyboardPetStyle::border_w(self)
    }
    fn font_size(&self) -> f32 {
        match self {
            Self::Shared(cfg) => cfg.font_size(),
            #[cfg(test)]
            Self::Legacy(_) => 0.0,
        }
    }
    fn highlight(&self) -> bool {
        match self {
            Self::Shared(cfg) => cfg.highlight(),
            #[cfg(test)]
            Self::Legacy(_) => true,
        }
    }
    fn resolve_style(
        &self,
        kd: &crate::modules::virtual_keyboard::layout::KeyDef,
        state: StyleState,
    ) -> ResolvedStyle {
        match self {
            Self::Shared(cfg) => cfg.resolve_style(kd, state),
            #[cfg(test)]
            Self::Legacy(_) => {
                let sn = match state {
                    StyleState::Idle => "idle",
                    StyleState::Pressed => "pressed",
                    StyleState::Locked => "locked",
                };
                self.legacy_resolved(&kd.role, sn)
            }
        }
    }
    fn resolve_role(&self, role: &str, state: StyleState) -> ResolvedStyle {
        match self {
            Self::Shared(cfg) => cfg.resolve_role(role, state),
            #[cfg(test)]
            Self::Legacy(_) => {
                let sn = match state {
                    StyleState::Idle => "idle",
                    StyleState::Pressed => "pressed",
                    StyleState::Locked => "locked",
                };
                self.legacy_resolved(role, sn)
            }
        }
    }
    fn skin_paint(
        &self,
        role: &str,
        state: StyleState,
        rect: Rect,
        shift: f32,
    ) -> Option<SkinDraw> {
        match self {
            Self::Shared(cfg) => cfg.skin_paint(role, state, rect, shift),
            #[cfg(test)]
            Self::Legacy(_) => None,
        }
    }
    fn map_paint(
        &self,
        key_rect: Rect,
        canvas: MapCanvas,
        shift: f32,
        state: StyleState,
        radius: f32,
        poly: Option<&[(f32, f32)]>,
    ) -> Option<SkinDraw> {
        match self {
            Self::Shared(cfg) => cfg.map_paint(key_rect, canvas, shift, state, radius, poly),
            #[cfg(test)]
            Self::Legacy(_) => None,
        }
    }
    fn press_sink_for(&self, role: &str) -> f32 {
        match self {
            Self::Shared(cfg) => cfg.press_sink_for(role),
            #[cfg(test)]
            Self::Legacy(_) => 0.0,
        }
    }
    fn legacy(&self) -> bool {
        match self {
            Self::Shared(_) => false,
            #[cfg(test)]
            Self::Legacy(_) => true,
        }
    }
    fn legacy_num(&self, role: &str, state: &str, key: &str, default: f32) -> f32 {
        self.num(role, state, key, default)
    }
}

/// 角色链：`key.function.modifier` → `key`、`key.function`、`key.function.modifier`。
/// 与虚拟键盘 `style::role_prefixes` 同一条规则（镜像实现，注释见彼处）。
#[cfg(test)]
fn role_prefixes(role: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for segment in role.split('.').filter(|s| !s.is_empty()) {
        if !cur.is_empty() {
            cur.push('.');
        }
        cur.push_str(segment);
        out.push(cur.clone());
    }
    if out.is_empty() {
        out.push("key".to_string());
    }
    out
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

    /// ★ 角色前缀链（2026-12-15）：键的真实角色是全名（key.function.fkey /
    /// mouse.body），风格声明的是组级角色——查不到全名要沿前缀链往上命中，
    /// 否则风格里的鼠标组/功能键组全部失效（用户实测）。
    #[test]
    fn style_resolves_role_prefix_chain() {
        let v: serde_json::Value = serde_json::from_str(
            r##"{"roles":{"key":{"idle":{"fill":"#010203FF","border":"#020408FF"}},
                            "mouse":{"idle":{"fill":"#0A0B0CFF"}},
                            "key.function":{"idle":{"fill":"#FF0000FF"}}}}"##,
        )
        .unwrap();
        let s = KeyboardPetStyle::from_json(v);
        // 普通键沿链命中 key 组；功能键命中 key.function 组；鼠标件命中 mouse 组。
        assert_eq!(
            s.color("key.input.alpha", "idle", "fill", Argb(0xFFFFFFFF)),
            Argb(0xFF010203)
        );
        assert_eq!(
            s.color("key.function.fkey", "idle", "fill", Argb(0xFFFFFFFF)),
            Argb(0xFFFF0000)
        );
        assert_eq!(
            s.color("mouse.body", "idle", "fill", Argb(0xFFFFFFFF)),
            Argb(0xFF0A0B0C)
        );
        // 逐字段继承：function 组只声明 fill，border 沿链回落到 key 组的声明。
        assert_eq!(
            s.color("key.function.fkey", "idle", "border", Argb(0xFF00FF00)),
            Argb(0xFF020408)
        );
    }

    /// 键间空隙：JSON 缺 `gap_u` 回落旧硬编码（几何不漂移），显式值生效。
    #[test]
    fn gap_u_defaults_to_legacy_and_reads_json() {
        assert!(
            (KeyboardPetStyle::from_json(serde_json::Value::Null).gap_u() - GAP_U_FALLBACK).abs()
                < 1e-6,
            "缺字段应回落旧硬编码 0.06（几何不漂移）"
        );
        let s = KeyboardPetStyle::from_json(serde_json::json!({ "gap_u": 0.125 }));
        assert!((s.gap_u() - 0.125).abs() < 1e-6);
    }
}
