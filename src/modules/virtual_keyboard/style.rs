//! 语义角色 → 风格解析。
//!
//! 风格只认角色，不认具体键名；布局里的 `role` 决定一个键属于哪一类。
//! 解析顺序：内置默认 → `tokens` → 角色 idle → 全局状态 → 角色状态。
//! 用户覆盖在构造时合并进文档，最后生效。

use std::collections::BTreeMap;

use crate::core::color::Argb;
use crate::core::config::ParamValue;
use crate::core::events::KeyCode;

use super::asset::{StyleBody, StyleDoc, StylePaintDoc, StyleTokensDoc};

/// 用户稀疏覆盖：路径 → 值。路径示例见 [`StylePath`]。
pub type StyleOverrides = BTreeMap<String, ParamValue>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StyleState {
    Idle,
    Pressed,
    Locked,
}

/// 渲染层需要的最终视觉参数。
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedStyle {
    pub fill: Argb,
    pub fill_pressed: Argb,
    pub text: Argb,
    /// 图例描边色。仅当该角色实际吃到皮肤图时才生效（见 `virtual_keyboard::draw`）。
    pub text_outline: Option<Argb>,
    pub border: Argb,
    pub radius: f32,
    pub side: Argb,
    pub depth: f32,
    /// 皮肤位图声明（style 角色 `.image`，文件名/相对路径）。None = 走矢量绘制；
    /// Some 时由 `vk_config::skin_paint` 解析到实际文件并解码（缺图也回退矢量）。
    pub image: Option<String>,
    /// 九宫格切片 `[左,上,右,下]`（每边 0..50 的百分比，左/右占源图宽、上/下占源图高）。
    /// 声明后宽键走九宫格，不整图拉伸；换不同分辨率的图效果一致。
    pub image_slice: Option<[f32; 4]>,
}

/// Rust 内置外观默认值。与 `core::config` 的 `default_vk_*` 保持同源语义；
/// 窗口字段（key_size/opacity/highlight/press_sink/scale）不在这里（`hold` 已删）。
#[derive(Debug, Clone, Copy)]
pub struct StyleDefaults {
    pub fill: Argb,
    pub text: Argb,
    pub border: Argb,
    pub side: Argb,
    pub radius: f32,
    pub gap: f32,
    pub font_size: f32,
    pub depth: f32,
}

impl Default for StyleDefaults {
    fn default() -> Self {
        Self {
            fill: Argb::new(0, 0, 0, 0xBF),
            text: Argb::new(255, 255, 0, 0xFF),
            border: Argb::new(0, 255, 255, 0xBF),
            side: Argb::TRANSPARENT,
            radius: 0.0,
            gap: 0.0,
            font_size: 14.0,
            depth: 0.0,
        }
    }
}

/// 解析后的风格。构造时合并用户覆盖，之后只做查表。
#[derive(Debug, Clone)]
pub struct StyleResolver {
    body: StyleBody,
    defaults: StyleDefaults,
    gap: f32,
    font_size: f32,
}

impl StyleResolver {
    pub fn new(style: &StyleDoc, overrides: &StyleOverrides) -> Self {
        Self::from_body(&style.body(), overrides)
    }

    pub fn from_body(body: &StyleBody, overrides: &StyleOverrides) -> Self {
        let mut body = body.clone();
        apply_overrides(&mut body, overrides);
        let defaults = StyleDefaults::default();
        let gap = body.tokens.gap.unwrap_or(defaults.gap).max(0.0);
        let font_size = body.tokens.font_size.unwrap_or(defaults.font_size).max(1.0);
        Self {
            body,
            defaults,
            gap,
            font_size,
        }
    }

    pub fn gap(&self) -> f32 {
        self.gap
    }

    pub fn font_size(&self) -> f32 {
        self.font_size
    }

    /// 风格自带的基准键帽大小；没写时由调用方回落到旧配置。
    pub fn unit(&self) -> Option<f32> {
        self.body.tokens.unit
    }

    /// 风格自带整体缩放；没写时由调用方回落到旧配置。
    pub fn scale(&self) -> Option<f32> {
        self.body.tokens.scale
    }

    /// 解析一个角色在某一状态下的最终外观。
    pub fn resolve(&self, role: &str, state: StyleState) -> ResolvedStyle {
        let mut active = self.resolve_paint(role, state);
        // ★ 2026-11-25 用户口径：按下色**全透明** = 按下不变色（皮肤高亮染色的关闭档），
        //   矢量回退路径同享——透明按下色不再把键帽按成"镂空"。非透明按下色语义不变。
        if state == StyleState::Pressed && active.fill.a() == 0 {
            active.fill = self.resolve_paint(role, StyleState::Idle).fill;
        }
        // ★ 2026-11-26 用户口径（推翻 2026-11-25「跟随文字色」）：文字描边色**默认黑色**——
        //   未显式声明/覆盖 `text_outline` 时描边取纯黑（皮肤图上的稳妥底色）；
        //   显式声明优先（含全透明 = 关闭）。只有皮肤渲染消费描边，矢量键帽无感。
        if active.text_outline.is_none() {
            active.text_outline = Some(Argb::BLACK);
        }
        let pressed = match state {
            StyleState::Pressed => active.clone(),
            StyleState::Idle | StyleState::Locked => self.resolve_paint(role, StyleState::Pressed),
        };
        ResolvedStyle {
            fill: active.fill,
            fill_pressed: pressed.fill,
            text: active.text,
            text_outline: active.text_outline,
            border: active.border,
            radius: active.radius.max(0.0),
            side: active.side,
            depth: active.depth.max(0.0),
            image: active.image.clone(),
            image_slice: active.image_slice,
        }
    }

    /// 按下色相偏移（度）：皮肤图案按住时的 hue 旋转增量。声明与覆盖统一走
    /// `tokens.press_hue`（apply_overrides 已并入 body）；未声明 = 0 = 不偏。
    pub fn press_hue(&self) -> f32 {
        self.body
            .tokens
            .press_hue
            .unwrap_or(0.0)
            .clamp(-180.0, 180.0)
    }

    /// **地图图**文件名（`tokens.map_image`）：一张整图当虚拟画布，每颗键按自己的
    /// 位置比例从图上切一块当底面。未声明 = 不启用（键帽走矢量 / role 级皮肤图）。
    pub fn map_image(&self) -> Option<&str> {
        self.body
            .tokens
            .map_image
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
    }

    fn resolve_paint(&self, role: &str, state: StyleState) -> Paint {
        let mut paint = self.base_paint();
        for prefix in role_prefixes(role) {
            if let Some(layer) = self.body.roles.get(&prefix) {
                if let Some(idle) = &layer.idle {
                    apply_paint(&mut paint, idle);
                }
            }
        }
        if state != StyleState::Idle {
            let key = match state {
                StyleState::Pressed => "pressed",
                StyleState::Locked => "locked",
                StyleState::Idle => return paint,
            };
            if let Some(global) = self.body.states.get(key) {
                apply_paint(&mut paint, global);
            }
            for prefix in role_prefixes(role) {
                let Some(layer) = self.body.roles.get(&prefix) else {
                    continue;
                };
                let specific = match state {
                    StyleState::Pressed => layer.pressed.as_ref(),
                    StyleState::Locked => layer.locked.as_ref(),
                    StyleState::Idle => None,
                };
                if let Some(specific) = specific {
                    apply_paint(&mut paint, specific);
                }
            }
        }
        paint
    }

    fn base_paint(&self) -> Paint {
        let t: &StyleTokensDoc = &self.body.tokens;
        Paint {
            fill: t
                .fill
                .as_deref()
                .and_then(Argb::parse_hex)
                .unwrap_or(self.defaults.fill),
            text: t
                .text
                .as_deref()
                .and_then(Argb::parse_hex)
                .unwrap_or(self.defaults.text),
            border: t
                .border
                .as_deref()
                .and_then(Argb::parse_hex)
                .unwrap_or(self.defaults.border),
            side: t
                .side
                .as_deref()
                .and_then(Argb::parse_hex)
                .unwrap_or(self.defaults.side),
            text_outline: None,
            radius: t.radius.unwrap_or(self.defaults.radius),
            depth: t.depth.unwrap_or(self.defaults.depth),
            image: None,
            image_slice: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
struct Paint {
    fill: Argb,
    text: Argb,
    text_outline: Option<Argb>,
    border: Argb,
    side: Argb,
    radius: f32,
    depth: f32,
    image: Option<String>,
    image_slice: Option<[f32; 4]>,
}

impl Default for Paint {
    fn default() -> Self {
        let d = StyleDefaults::default();
        Self {
            fill: d.fill,
            text: d.text,
            text_outline: None,
            border: d.border,
            side: d.side,
            radius: d.radius,
            depth: d.depth,
            image: None,
            image_slice: None,
        }
    }
}

fn apply_paint(target: &mut Paint, paint: &StylePaintDoc) {
    if let Some(c) = paint.fill.as_deref().and_then(Argb::parse_hex) {
        target.fill = c;
    }
    if let Some(c) = paint.text.as_deref().and_then(Argb::parse_hex) {
        target.text = c;
    }
    if let Some(c) = paint.text_outline.as_deref().and_then(Argb::parse_hex) {
        target.text_outline = Some(c);
    }
    if let Some(c) = paint.border.as_deref().and_then(Argb::parse_hex) {
        target.border = c;
    }
    if let Some(c) = paint.side.as_deref().and_then(Argb::parse_hex) {
        target.side = c;
    }
    if let Some(v) = paint.radius {
        target.radius = v;
    }
    if let Some(v) = paint.depth {
        target.depth = v;
    }
    if let Some(img) = &paint.image {
        target.image = Some(img.clone());
    }
    if let Some(s) = &paint.image_slice {
        target.image_slice = Some([s[0], s[1], s[2], s[3]]);
    }
}

/// 角色链：`key.function.modifier` → `key`、`key.function`、`key.function.modifier`。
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

/// 从物理码派生默认角色。官方布局可以显式覆盖；这里只是兜底。
pub fn default_role(code: KeyCode) -> &'static str {
    use KeyCode::*;
    match code {
        Char(c) if c.is_ascii_alphabetic() => "key.input.alpha",
        Char(c) if c.is_ascii_digit() => "key.input.digit",
        Char(_) => "key.input.punctuation",
        F(_) => "key.function.fkey",
        Esc => "key.function.escape",
        Tab | Backspace | Enter | Space | NumEnter => "key.function.whitespace",
        CapsLock | LShift | RShift | LCtrl | RCtrl | LAlt | RAlt | LWin | RWin | Menu | NumLock => {
            "key.function.modifier"
        }
        PrtSc | ScrollLock | Pause => "key.function.system",
        Insert | Delete | Home | End | PageUp | PageDown | Up | Down | Left | Right => {
            "key.function.navigation"
        }
        NumDiv | NumMul | NumSub | NumAdd | NumDot | Num(_) => "key.input.numpad",
        MouseLeft => "mouse.button.left",
        MouseRight => "mouse.button.right",
        MouseMiddle => "mouse.button.middle",
        MouseX1 => "mouse.button.back",
        MouseX2 => "mouse.button.forward",
        WheelUp => "mouse.wheel.up",
        WheelDown => "mouse.wheel.down",
        VolumeUp | VolumeDown | VolumeMute | MediaNext | MediaPrev | MediaStop | MediaPlay
        | BrowserBack | BrowserForward | BrowserRefresh | BrowserHome => "key.function.system",
        Oem(_) | Unknown(_) => "key",
    }
}

/// 角色在面板上的中文名。机器身份仍是 `key.input.alpha` 这类路径——
/// 只翻译显示层，不改配置键，否则 `style_overrides` 会跟着漂移。
/// 不认识的角色（作者自定义）原样返回：那是作者起的名字，不能替他猜。
pub fn role_label(role: &str) -> String {
    match role {
        "key" => "按键".into(),
        "key.input" => "输入键".into(),
        "key.input.alpha" => "字母键".into(),
        "key.input.digit" => "数字键".into(),
        "key.input.punctuation" => "标点键".into(),
        "key.input.numpad" => "小键盘".into(),
        "key.function" => "功能键".into(),
        "key.function.escape" => "Esc 键".into(),
        "key.function.fkey" => "F 键".into(),
        "key.function.modifier" => "修饰键".into(),
        "key.function.navigation" => "导航键".into(),
        "key.function.system" => "系统键".into(),
        "key.function.whitespace" => "空白键".into(),
        "mouse" => "鼠标".into(),
        "mouse.body" => "鼠标机身".into(),
        "mouse.button" => "鼠标键".into(),
        "mouse.button.left" => "鼠标左键".into(),
        "mouse.button.right" => "鼠标右键".into(),
        "mouse.button.middle" => "鼠标中键".into(),
        "mouse.button.back" => "鼠标后退键".into(),
        "mouse.button.forward" => "鼠标前进键".into(),
        "mouse.wheel" => "滚轮".into(),
        "mouse.wheel.up" => "滚轮向上".into(),
        "mouse.wheel.down" => "滚轮向下".into(),
        other => other.into(),
    }
}

#[derive(Debug, Clone, PartialEq)]
enum StylePath {
    Token(String),
    State {
        state: String,
        field: String,
    },
    Role {
        role: String,
        state: String,
        field: String,
    },
}

fn parse_path(path: &str) -> Option<StylePath> {
    let parts: Vec<&str> = path.split('.').collect();
    match parts.as_slice() {
        ["tokens", field] if is_token_field(field) => Some(StylePath::Token((*field).to_string())),
        ["states", state, field]
            if matches!(*state, "pressed" | "locked") && is_paint_field(field) =>
        {
            Some(StylePath::State {
                state: (*state).to_string(),
                field: (*field).to_string(),
            })
        }
        ["roles", rest @ .., state, field]
            if !rest.is_empty()
                && matches!(*state, "idle" | "pressed" | "locked")
                && is_paint_field(field) =>
        {
            Some(StylePath::Role {
                role: rest.join("."),
                state: (*state).to_string(),
                field: (*field).to_string(),
            })
        }
        _ => None,
    }
}

fn is_token_field(field: &str) -> bool {
    matches!(
        field,
        "unit"
            | "scale"
            | "fill"
            | "text"
            | "border"
            | "side"
            | "radius"
            | "gap"
            | "font_size"
            | "depth"
            | "press_sink"
            | "press_hue"
            | "map_image"
    )
}

fn is_paint_field(field: &str) -> bool {
    matches!(
        field,
        "fill"
            | "text"
            | "text_outline"
            | "border"
            | "side"
            | "radius"
            | "depth"
            | "image"
            | "slice_left"
            | "slice_top"
            | "slice_right"
            | "slice_bottom"
    )
}

fn apply_overrides(body: &mut StyleBody, overrides: &StyleOverrides) {
    for (path, value) in overrides {
        let Some(parsed) = parse_path(path) else {
            log::warn!("虚拟键盘风格覆盖路径非法，已忽略：{path}");
            continue;
        };
        match parsed {
            StylePath::Token(field) => apply_token(&mut body.tokens, &field, value, path),
            StylePath::State { state, field } => {
                let paint = body.states.entry(state).or_default();
                apply_paint_field(paint, &field, value, path);
            }
            StylePath::Role { role, state, field } => {
                let layer = body.roles.entry(role).or_default();
                let paint = match state.as_str() {
                    "idle" => layer.idle.get_or_insert_with(StylePaintDoc::default),
                    "pressed" => layer.pressed.get_or_insert_with(StylePaintDoc::default),
                    "locked" => layer.locked.get_or_insert_with(StylePaintDoc::default),
                    _ => continue,
                };
                apply_paint_field(paint, &field, value, path);
            }
        }
    }
}

fn apply_token(tokens: &mut StyleTokensDoc, field: &str, value: &ParamValue, path: &str) {
    match field {
        "fill" | "text" | "border" | "side" => {
            if let Some(v) = color_value(value) {
                set_token_color(tokens, field, v);
            } else {
                log::warn!("虚拟键盘风格覆盖 {path} 需要颜色值，已忽略");
            }
        }
        "radius" | "gap" | "font_size" | "depth" | "unit" | "scale" | "press_sink"
        | "press_hue" => {
            if let Some(v) = float_value(value) {
                set_token_float(tokens, field, v);
            } else {
                log::warn!("虚拟键盘风格覆盖 {path} 需要数值，已忽略");
            }
        }
        // 地图图：文件名（可换图）。空串 = 关闭地图图、回退矢量/role 级皮肤图。
        "map_image" => {
            if let Some(v) = string_value(value) {
                tokens.map_image = Some(v);
            } else {
                log::warn!("虚拟键盘风格覆盖 {path} 需要字符串，已忽略");
            }
        }
        _ => {}
    }
}

fn set_token_color(tokens: &mut StyleTokensDoc, field: &str, value: String) {
    match field {
        "fill" => tokens.fill = Some(value),
        "text" => tokens.text = Some(value),
        "border" => tokens.border = Some(value),
        "side" => tokens.side = Some(value),
        _ => {}
    }
}

fn set_token_float(tokens: &mut StyleTokensDoc, field: &str, value: f32) {
    match field {
        "radius" => tokens.radius = Some(value),
        "gap" => tokens.gap = Some(value),
        "font_size" => tokens.font_size = Some(value),
        "depth" => tokens.depth = Some(value),
        "press_sink" => tokens.press_sink = Some(value),
        "press_hue" => tokens.press_hue = Some(value),
        "unit" => tokens.unit = Some(value),
        "scale" => tokens.scale = Some(value),
        _ => {}
    }
}

fn apply_paint_field(paint: &mut StylePaintDoc, field: &str, value: &ParamValue, path: &str) {
    match field {
        "fill" | "text" | "text_outline" | "border" | "side" => {
            if let Some(v) = color_value(value) {
                match field {
                    "fill" => paint.fill = Some(v),
                    "text" => paint.text = Some(v),
                    "text_outline" => paint.text_outline = Some(v),
                    "border" => paint.border = Some(v),
                    "side" => paint.side = Some(v),
                    _ => {}
                }
            } else {
                log::warn!("虚拟键盘风格覆盖 {path} 需要颜色值，已忽略");
            }
        }
        "radius" | "depth" => {
            if let Some(v) = float_value(value) {
                match field {
                    "radius" => paint.radius = Some(v),
                    "depth" => paint.depth = Some(v),
                    _ => {}
                }
            } else {
                log::warn!("虚拟键盘风格覆盖 {path} 需要数值，已忽略");
            }
        }
        "image" => {
            // 皮肤图覆盖（2026-11-24）：面板「按键 · 皮肤图」下拉写入文件名；
            // 空串 = 选了「无（矢量绘制）」，清掉继承链上的图，回退矢量绘制。
            if let ParamValue::Str(s) = value {
                paint.image = Some(s.clone());
            } else {
                log::warn!("虚拟键盘风格覆盖 {path} 需要文本值，已忽略");
            }
        }
        "slice_left" | "slice_top" | "slice_right" | "slice_bottom" => {
            // 九宫格切片覆盖（A 方案）：四个独立键共用一个 [f32;4] 字段。
            // 逐位写回——只改用户动的那一位，其余保持 style 声明/继承值。
            if let Some(v) = float_value(value) {
                let mut s = paint.image_slice.clone().unwrap_or_else(|| vec![0.0; 4]);
                if s.len() != 4 {
                    s = vec![0.0; 4];
                }
                let i = match field {
                    "slice_left" => 0,
                    "slice_top" => 1,
                    "slice_right" => 2,
                    _ => 3, // slice_bottom
                };
                s[i] = v.clamp(0.0, 50.0);
                paint.image_slice = Some(s);
            } else {
                log::warn!("虚拟键盘风格覆盖 {path} 需要 0..50 的数值，已忽略");
            }
        }
        _ => {}
    }
}

fn color_value(value: &ParamValue) -> Option<String> {
    match value {
        ParamValue::Color(c) if Argb::parse_hex(c).is_some() => Some(c.clone()),
        _ => None,
    }
}

fn float_value(value: &ParamValue) -> Option<f32> {
    match value {
        ParamValue::Float(v) if v.is_finite() => Some(*v),
        _ => None,
    }
}

/// 字符串值（地图图文件名等）。空串合法——那正是「关闭地图图」的语义。
fn string_value(value: &ParamValue) -> Option<String> {
    match value {
        ParamValue::Str(s) => Some(s.clone()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ★ 描边默认黑色（2026-11-26 用户口径，推翻「跟随文字色」）：未显式声明
    /// `text_outline` 时描边取纯黑；显式声明（含全透明 = 关闭）优先。
    #[test]
    fn text_outline_defaults_to_black_unless_declared() {
        let mut body = StyleBody::default();
        body.roles.entry("key".into()).or_default().idle = Some(StylePaintDoc {
            image: Some("tee.png".into()),
            text: Some("#FF0000FF".into()),
            ..StylePaintDoc::default()
        });
        let r = StyleResolver::from_body(&body, &StyleOverrides::default());
        let skin = r.resolve("key", StyleState::Idle);
        assert_eq!(skin.image.as_deref(), Some("tee.png"));
        assert_eq!(
            skin.text_outline,
            Some(Argb::BLACK),
            "未声明描边时应取黑色默认（不再跟随文字色 #FF0000）"
        );
        // 显式声明优先于默认黑。
        body.roles
            .get_mut("key")
            .unwrap()
            .idle
            .as_mut()
            .unwrap()
            .text_outline = Some("#101010FF".into());
        let r = StyleResolver::from_body(&body, &StyleOverrides::default());
        assert_eq!(
            r.resolve("key", StyleState::Idle).text_outline,
            Some(Argb::parse_hex("#101010FF").expect("测试色")),
            "显式声明的描边色必须优先于跟随"
        );
    }

    fn body(json: &str) -> StyleBody {
        serde_json::from_str(json).expect("测试风格应能解析")
    }

    fn resolved(body: &StyleBody, role: &str, state: StyleState) -> ResolvedStyle {
        StyleResolver::from_body(body, &StyleOverrides::new()).resolve(role, state)
    }

    #[test]
    fn role_falls_back_to_parent() {
        let b = body(
            r##"{
              "tokens": {"fill":"#000000FF"},
              "roles": {"key.input": {"idle": {"fill":"#FF0000FF"}}}
            }"##,
        );
        let st = resolved(&b, "key.input.alpha", StyleState::Idle);
        assert_eq!(st.fill, Argb::parse_hex("#FF0000FF").expect("色值"));
    }

    /// 皮肤声明（2026-11-24）：子角色继承父角色的 image；pressed 显式声明时覆盖 idle。
    #[test]
    fn skin_image_inherits_role_chain_and_pressed_overrides() {
        let b = body(
            r##"{
              "tokens": {"fill":"#000000FF"},
              "roles": {
                "key": {"idle": {"image":"key.png"},
                         "pressed": {"fill":"#222222FF"}},
                "mouse": {"idle": {"image":"mouse.png"}}
              }
            }"##,
        );
        // 子角色继承父角色 key 的皮肤
        let idle = resolved(&b, "key.input.alpha", StyleState::Idle);
        assert_eq!(idle.image.as_deref(), Some("key.png"));
        // pressed 未声明 image → 继续用 idle 图（按下反馈靠压色）
        let pressed = resolved(&b, "key.input.alpha", StyleState::Pressed);
        assert_eq!(pressed.image.as_deref(), Some("key.png"));
        assert_eq!(pressed.fill, Argb::parse_hex("#222222FF").expect("色值"));
        // mouse 独立声明
        let mouse = resolved(&b, "mouse.button.left", StyleState::Idle);
        assert_eq!(mouse.image.as_deref(), Some("mouse.png"));
    }

    #[test]
    fn state_beats_idle_but_role_state_beats_global() {
        let b = body(
            r##"{
              "tokens": {"fill":"#000000FF"},
              "states": {"pressed": {"fill":"#00FF00FF"}},
              "roles": {
                "key.function": {
                  "idle": {"fill":"#FF0000FF"},
                  "pressed": {"fill":"#0000FFFF"}
                }
              }
            }"##,
        );
        assert_eq!(
            resolved(&b, "key.function.modifier", StyleState::Pressed).fill,
            Argb::parse_hex("#0000FFFF").expect("色值")
        );
        assert_eq!(
            resolved(&b, "key.input.alpha", StyleState::Pressed).fill,
            Argb::parse_hex("#00FF00FF").expect("全局 pressed 应覆盖 idle")
        );
    }

    #[test]
    fn custom_role_falls_back_to_key() {
        let b = body(
            r##"{
              "tokens": {"fill":"#000000FF"},
              "roles": {"key": {"idle": {"fill":"#ABCDEFFF"}}}
            }"##,
        );
        assert_eq!(
            resolved(&b, "key.movement", StyleState::Idle).fill,
            Argb::parse_hex("#ABCDEFFF").expect("色值")
        );
    }

    #[test]
    fn user_override_wins_at_token_and_role_paths() {
        let b = body(
            r##"{
              "tokens": {"fill":"#000000FF", "gap": 2},
              "roles": {"key.input": {"idle": {"fill":"#FF0000FF"}}}
            }"##,
        );
        let mut overrides = StyleOverrides::new();
        overrides.insert("tokens.gap".into(), ParamValue::Float(5.0));
        overrides.insert(
            "roles.key.input.idle.fill".into(),
            ParamValue::Color("#00FF00FF".into()),
        );
        let r = StyleResolver::from_body(&b, &overrides);
        assert!((r.gap() - 5.0).abs() < 1e-6);
        assert_eq!(
            r.resolve("key.input.alpha", StyleState::Idle).fill,
            Argb::parse_hex("#00FF00FF").expect("色值")
        );
    }

    #[test]
    fn slice_overrides_write_back_per_position() {
        // 风格声明 [10,20,30,40]，只覆盖左与下 → 上/右保持原值。
        let b = body(
            r##"{
              "tokens": {"fill":"#000000FF"},
              "roles": {"key": {"idle": {
                "fill":"#FF0000FF", "image":"k.png", "image_slice":[10,20,30,40]
              }}}
            }"##,
        );
        let mut ov = StyleOverrides::new();
        ov.insert("roles.key.idle.slice_left".into(), ParamValue::Float(33.0));
        ov.insert(
            "roles.key.idle.slice_bottom".into(),
            ParamValue::Float(44.0),
        );
        let r = StyleResolver::from_body(&b, &ov);
        assert_eq!(
            r.resolve("key", StyleState::Idle).image_slice,
            Some([33.0, 20.0, 30.0, 44.0])
        );

        // 未声明切片时只覆盖一个位置 → 其余三位从 0 起（整图拉伸基线）。
        let b2 = body(
            r##"{
              "tokens": {"fill":"#000000FF"},
              "roles": {"key": {"idle": {"fill":"#FF0000FF", "image":"k.png"}}}
            }"##,
        );
        let mut ov2 = StyleOverrides::new();
        ov2.insert("roles.key.idle.slice_top".into(), ParamValue::Float(25.0));
        let r2 = StyleResolver::from_body(&b2, &ov2);
        assert_eq!(
            r2.resolve("key", StyleState::Idle).image_slice,
            Some([0.0, 25.0, 0.0, 0.0])
        );

        // 越界值钳到 50（与 asset.rs 校验同一上界）。
        let mut ov3 = StyleOverrides::new();
        ov3.insert("roles.key.idle.slice_right".into(), ParamValue::Float(99.0));
        let r3 = StyleResolver::from_body(&b2, &ov3);
        assert_eq!(
            r3.resolve("key", StyleState::Idle).image_slice,
            Some([0.0, 0.0, 50.0, 0.0])
        );
    }

    #[test]
    fn locked_is_distinct_from_pressed() {
        let b = body(
            r##"{
              "tokens": {"fill":"#000000FF"},
              "states": {
                "pressed": {"fill":"#0000FFFF"},
                "locked": {"border":"#00FF00FF"}
              }
            }"##,
        );
        let st = resolved(&b, "key.function.modifier", StyleState::Locked);
        assert_eq!(st.border, Argb::parse_hex("#00FF00FF").expect("色值"));
        assert_eq!(st.fill_pressed, Argb::parse_hex("#0000FFFF").expect("色值"));
    }

    #[test]
    fn default_roles_cover_representative_codes() {
        assert_eq!(default_role(KeyCode::Char('a')), "key.input.alpha");
        assert_eq!(default_role(KeyCode::Char('1')), "key.input.digit");
        assert_eq!(default_role(KeyCode::Num(1)), "key.input.numpad");
        assert_eq!(default_role(KeyCode::Esc), "key.function.escape");
        assert_eq!(default_role(KeyCode::LShift), "key.function.modifier");
        assert_eq!(default_role(KeyCode::MouseLeft), "mouse.button.left");
        assert_eq!(default_role(KeyCode::WheelUp), "mouse.wheel.up");
    }

    #[test]
    fn role_labels_are_chinese_for_every_official_role() {
        for role in [
            "key",
            "key.input",
            "key.input.alpha",
            "key.input.digit",
            "key.input.punctuation",
            "key.input.numpad",
            "key.function",
            "key.function.escape",
            "key.function.fkey",
            "key.function.modifier",
            "key.function.navigation",
            "key.function.system",
            "key.function.whitespace",
            "mouse",
            "mouse.button",
            "mouse.button.left",
            "mouse.button.right",
            "mouse.button.middle",
            "mouse.button.back",
            "mouse.button.forward",
            "mouse.wheel",
            "mouse.wheel.up",
            "mouse.wheel.down",
        ] {
            let label = role_label(role);
            assert!(
                !label.is_ascii(),
                "官方角色 {role} 的显示名仍是英文：{label}"
            );
        }
        assert_eq!(role_label("custom.team_blue"), "custom.team_blue");
    }
    /// ★ 按下色全透明 = 按下不变色（2026-11-25 用户口径）：pressed.fill 显式透明时
    /// 解析结果回落 idle 键帽色——矢量回退不镂空，皮肤染色判定（pressed==idle → 不染）
    /// 同享这一语义。
    #[test]
    fn transparent_pressed_fill_falls_back_to_idle_fill() {
        let b = body(
            r##"{
              "tokens": {"fill":"#23252DFF"},
              "roles": {"key": {"idle": {"fill":"#23252DFF"},
                                 "pressed": {"fill":"#00000000"}}}
            }"##,
        );
        let st = resolved(&b, "key", StyleState::Pressed);
        assert_eq!(
            st.fill,
            Argb::parse_hex("#23252DFF").expect("色值"),
            "透明按下色应回落 idle 键帽色，而不是把键帽按成镂空"
        );
    }
}
