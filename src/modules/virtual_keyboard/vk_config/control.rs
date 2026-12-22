//! 虚拟键盘的控件模型：`Bind`（一个控件改哪个量）、`ControlKind` / `ControlGroup` /
//! `ControlOwner`（面板怎么分组、归谁）。

use crate::core::color::Argb;
use crate::core::config::ParamValue;

use crate::modules::virtual_keyboard::style::role_label;

// 兄弟子模块同属本模块命名空间，glob 互引（未用不告警）。

// ─── 控件（面板上的选项）───

/// 一个控件改的是哪个量。路径沿用旧配置的 `params` 键，迁移由 `migrate` 子模块负责。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Bind {
    KeySize,
    Gap,
    Opacity,
    /// 按键高亮开关（`defaults.highlight`，Bool）：开 = 按住亮、松开灭。
    Highlight,
    FontSize,
    CornerRadius,
    Scale,
    /// 全局色相偏移（角度 `defaults.hueShift`）：矢量色 + 皮肤位图统一叠加。
    HueShift,
    PressHue,
    BaseFill,
    BasePress,
    BaseBorder,
    BaseText,
    BaseSide,
    BaseDepth,
    /// 按下下沉幅度（逻辑像素，随整体缩放；0 = 关闭）。 起是
    /// **全局设置**：面板写在 `virtual_keyboard.press_sink`（或按布局的
    /// `params.defaults.pressSink`），所有风格共用；跟随真实按住状态、松开即弹，
    /// 与 [`Highlight`](Self::Highlight) 的按下高亮互不影响。
    PressSink,
    PressFill,
    PressText,
    /// 某个角色的常态填充（`styles.<role>.fill`）。
    StyleFill(String),
    StyleText(String),
    /// 皮肤图的图例描边色（`roles.<role>.idle.text_outline`）。全透明 = 关闭。
    StyleOutline(String),
    StyleBorder(String),
    /// 某个角色的按下填充（`styles.<role>.press`）。
    StylePress(String),
    StyleRadius(String),
    StyleSide(String),
    StyleDepth(String),
    /// skin image picker (): roles.<role>.idle.image, value = file name
    /// (empty string = none / vector fallback).
    StyleSkinImage(String),
    /// 九宫格切片四个百分比：各占源图宽/高，0..50。
    /// 拆成 4 个独立 Float 覆盖键是为了不动 `ParamValue`；`apply_paint_field`
    /// 收到任一个时读当前 `image_slice`、改对应位、写回。
    StyleSliceLeft(String),
    StyleSliceTop(String),
    StyleSliceRight(String),
    StyleSliceBottom(String),
    /// **地图图**：`tokens.map_image` —— 一张整图当虚拟画布，
    /// 每颗键按自己在布局里的位置从图上切一块当底面（style 级，不分角色）。
    /// 值 = 文件名（空串 = 关闭地图图）。
    MapImage,

    /// 键帽描边粗细（逻辑像素，随整体缩放）。纯全局项（无 style 路径）：
    /// `params.defaults.borderWidth` / `settings.border_width` 兜底，vk 矢量键帽
    /// 与键盘桌宠的描边同吃这一个值（2026-12-15 用户拍板全局化）。
    BorderWidth,

    KeyRadius(String),
}

impl Bind {
    pub fn parse(s: &str) -> Option<Self> {
        let norm = |x: &str| x.trim().to_ascii_lowercase().replace('_', "");
        let mut it = s.split('.');
        let head = norm(it.next().unwrap_or(""));
        let sec = it.next().unwrap_or("").trim();
        match head.as_str() {
            "defaults" | "default" => match norm(sec).as_str() {
                "keysize" => Some(Self::KeySize),
                "gap" => Some(Self::Gap),
                "opacity" => Some(Self::Opacity),
                "highlight" => Some(Self::Highlight),
                "presssink" => Some(Self::PressSink),
                "fontsize" => Some(Self::FontSize),
                "cornerradius" | "radius" => Some(Self::CornerRadius),
                "scale" => Some(Self::Scale),
                "hueshift" => Some(Self::HueShift),
                "borderwidth" | "border_width" | "strokewidth" => Some(Self::BorderWidth),
                _ => None,
            },
            "base" => match norm(sec).as_str() {
                "fill" | "key" | "keycolor" => Some(Self::BaseFill),
                "press" | "presscolor" => Some(Self::BasePress),
                "border" => Some(Self::BaseBorder),
                "text" => Some(Self::BaseText),
                "side" => Some(Self::BaseSide),
                "depth" => Some(Self::BaseDepth),
                _ => None,
            },
            "pressed" | "statestyles" | "state" => {
                let third = if norm(sec).as_str() == "pressed" {
                    it.next().unwrap_or("").trim()
                } else {
                    sec
                };
                match norm(third).as_str() {
                    "fill" => Some(Self::PressFill),
                    "text" => Some(Self::PressText),
                    _ => None,
                }
            }
            "styles" | "style" => {
                let field = norm(it.next().unwrap_or(""));
                if sec.is_empty() {
                    return None;
                }
                match field.as_str() {
                    "fill" => Some(Self::StyleFill(sec.to_string())),
                    "text" => Some(Self::StyleText(sec.to_string())),
                    "border" => Some(Self::StyleBorder(sec.to_string())),
                    "press" | "pressed" | "pressfill" => Some(Self::StylePress(sec.to_string())),
                    "radius" => Some(Self::StyleRadius(sec.to_string())),
                    "side" | "shadow" => Some(Self::StyleSide(sec.to_string())),
                    "depth" | "sidedepth" => Some(Self::StyleDepth(sec.to_string())),
                    _ => None,
                }
            }
            "keys" | "key" => {
                let field = norm(it.next().unwrap_or(""));
                if sec.is_empty() {
                    return None;
                }
                match field.as_str() {
                    "radius" => Some(Self::KeyRadius(sec.to_string())),
                    _ => None,
                }
            }
            "tokens" => match norm(sec).as_str() {
                "unit" | "keysize" => Some(Self::KeySize),
                "scale" => Some(Self::Scale),
                "fill" => Some(Self::BaseFill),
                "text" => Some(Self::BaseText),
                "border" => Some(Self::BaseBorder),
                "gap" => Some(Self::Gap),
                "font_size" | "fontsize" => Some(Self::FontSize),
                "radius" => Some(Self::CornerRadius),
                "press_hue" | "presshue" => Some(Self::PressHue),
                "map_image" | "mapimage" => Some(Self::MapImage),
                "side" => Some(Self::BaseSide),
                "depth" => Some(Self::BaseDepth),
                _ => None,
            },
            "states" => {
                let state = norm(sec);
                let field = norm(it.next().unwrap_or(""));
                if state != "pressed" {
                    return None;
                }
                match field.as_str() {
                    "fill" => Some(Self::PressFill),
                    "text" => Some(Self::PressText),
                    _ => None,
                }
            }
            "roles" => {
                let parts: Vec<&str> = s.split('.').collect();
                // 单层 role（如 roles.key.idle.image）只有 4 段；旧实现要求 <5 段即拒，
                // 导致 key 这类单层角色的路径无法往返（切片 UI 化时发现）。
                if parts.len() < 4 {
                    return None;
                }
                let field = norm(parts[parts.len() - 1]);
                let state = norm(parts[parts.len() - 2]);
                let role = parts[1..parts.len() - 2].join(".");
                if role.is_empty() {
                    return None;
                }
                if state == "idle" {
                    match field.as_str() {
                        "fill" => Some(Self::StyleFill(role)),
                        "text" => Some(Self::StyleText(role)),
                        "textoutline" => Some(Self::StyleOutline(role)),
                        "border" => Some(Self::StyleBorder(role)),
                        "side" => Some(Self::StyleSide(role)),
                        "radius" => Some(Self::StyleRadius(role)),
                        "depth" => Some(Self::StyleDepth(role)),
                        "image" => Some(Self::StyleSkinImage(role)),
                        // norm() 已去掉下划线：slice_left → sliceleft。
                        "sliceleft" => Some(Self::StyleSliceLeft(role)),
                        "slicetop" => Some(Self::StyleSliceTop(role)),
                        "sliceright" => Some(Self::StyleSliceRight(role)),
                        "slicebottom" => Some(Self::StyleSliceBottom(role)),

                        _ => None,
                    }
                } else if state == "pressed" && field == "fill" {
                    Some(Self::StylePress(role))
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    pub fn path(&self) -> String {
        match self {
            Self::KeySize => "defaults.keySize".into(),
            Self::Gap => "defaults.gap".into(),
            Self::Opacity => "defaults.opacity".into(),
            Self::Highlight => "defaults.highlight".into(),
            Self::PressSink => "defaults.pressSink".into(),
            Self::FontSize => "defaults.fontSize".into(),
            Self::CornerRadius => "defaults.cornerRadius".into(),
            Self::Scale => "defaults.scale".into(),
            Self::HueShift => "defaults.hueShift".into(),
            Self::BorderWidth => "defaults.borderWidth".into(),
            Self::PressHue => "tokens.pressHue".into(),
            Self::BaseFill => "base.fill".into(),
            Self::BasePress => "base.press".into(),
            Self::BaseBorder => "base.border".into(),
            Self::BaseText => "base.text".into(),
            Self::BaseSide => "base.side".into(),
            Self::BaseDepth => "base.depth".into(),
            Self::PressFill => "pressed.fill".into(),
            Self::PressText => "pressed.text".into(),
            Self::StyleFill(n) => format!("styles.{n}.fill"),
            Self::StyleText(n) => format!("styles.{n}.text"),
            Self::StyleOutline(n) => format!("styles.{n}.text_outline"),
            Self::StyleBorder(n) => format!("styles.{n}.border"),
            Self::StylePress(n) => format!("styles.{n}.press"),
            Self::StyleRadius(n) => format!("styles.{n}.radius"),
            Self::StyleSide(n) => format!("styles.{n}.side"),
            Self::StyleDepth(n) => format!("styles.{n}.depth"),
            Self::StyleSkinImage(n) => format!("styles.{n}.image"),
            Self::StyleSliceLeft(n) => format!("styles.{n}.slice_left"),
            Self::StyleSliceTop(n) => format!("styles.{n}.slice_top"),
            Self::StyleSliceRight(n) => format!("styles.{n}.slice_right"),
            Self::StyleSliceBottom(n) => format!("styles.{n}.slice_bottom"),
            Self::MapImage => "tokens.map_image".into(),

            Self::KeyRadius(n) => format!("keys.{n}.radius"),
        }
    }

    /// 开关类控件（Bool）——目前只有「按键高亮」。
    pub fn is_switch(&self) -> bool {
        matches!(self, Self::Highlight)
    }

    pub fn is_color(&self) -> bool {
        matches!(
            self,
            Self::BaseFill
                | Self::BasePress
                | Self::BaseBorder
                | Self::BaseText
                | Self::BaseSide
                | Self::PressFill
                | Self::PressText
                | Self::StyleFill(_)
                | Self::StyleText(_)
                | Self::StyleOutline(_)
                | Self::StyleBorder(_)
                | Self::StylePress(_)
                | Self::StyleSide(_)
        )
    }

    pub fn default_label(&self) -> String {
        match self {
            Self::KeySize => "键帽大小".into(),
            Self::Gap => "键间空隙".into(),
            Self::Opacity => "不透明度".into(),
            Self::Highlight => "按键高亮".into(),
            Self::FontSize => "字号".into(),
            Self::CornerRadius => "圆角".into(),
            Self::Scale => "缩放".into(),
            Self::BorderWidth => "键帽描边粗细".into(),
            Self::HueShift => "整体色相".into(),
            Self::PressHue => "按下色相偏移".into(),
            Self::BaseFill => "键帽色".into(),
            Self::BasePress => "按下色".into(),
            Self::BaseBorder => "描边色".into(),
            Self::BaseText => "文字色".into(),
            Self::BaseSide => "侧壁色".into(),
            Self::BaseDepth => "侧壁厚度".into(),
            Self::PressSink => "按下下沉".into(),
            Self::PressFill => "按下色".into(),
            Self::PressText => "按下文字色".into(),
            Self::StyleFill(n) => format!("{} · 键帽色", role_label(n)),
            Self::StyleText(n) => format!("{} · 文字色", role_label(n)),
            Self::StyleOutline(n) => format!("{} · 文字描边色", role_label(n)),
            Self::StyleBorder(n) => format!("{} · 描边色", role_label(n)),
            Self::StylePress(n) => format!("{} · 按下色", role_label(n)),
            Self::StyleSide(n) => format!("{} · 侧壁色", role_label(n)),
            Self::StyleDepth(n) => format!("{} · 侧壁厚度", role_label(n)),
            Self::StyleRadius(n) | Self::KeyRadius(n) => format!("{} · 圆角", role_label(n)),
            Self::StyleSkinImage(_) => "皮肤图".into(),
            Self::StyleSliceLeft(_) => "左切边".into(),
            Self::StyleSliceTop(_) => "上切边".into(),
            Self::StyleSliceRight(_) => "右切边".into(),
            Self::StyleSliceBottom(_) => "下切边".into(),
            Self::MapImage => "图片".into(),
        }
    }

    pub(crate) fn preset_range(&self) -> (f32, f32, f32, u8) {
        match self {
            Self::KeySize => (10.0, 80.0, 1.0, 0),
            Self::Gap => (0.0, 20.0, 1.0, 0),
            // 圆角上限 40px（原 20）：1u 键在 scale=1 时短边 32px、满圆半径 16px，
            // 20 就饱和导致 19/20 看不出差别；提到 40 才能覆盖大键/高缩放仍单调可辨。
            Self::CornerRadius | Self::StyleRadius(_) | Self::KeyRadius(_) => (0.0, 40.0, 1.0, 0),
            Self::StyleDepth(_) | Self::BaseDepth => (0.0, 12.0, 0.5, 1),
            // 按下下沉：与侧壁厚度同量纲同量级（逻辑像素），0 = 关闭下沉。
            Self::PressSink => (0.0, 12.0, 0.5, 1),
            Self::Opacity => (0.05, 1.0, 0.01, 2),
            Self::FontSize => (6.0, 28.0, 1.0, 0),
            Self::Scale => (0.5, 4.0, 0.05, 2),
            // 色相一圈：整数度即可肉眼分辨，0 = 出厂原色。
            Self::HueShift => (-180.0, 180.0, 1.0, 0),
            // 描边粗细：0.5 下限防消失（与桌宠渲染同款下限），4.0 上限到"粗黑描边"。
            Self::BorderWidth => (0.5, 4.0, 0.5, 1),
            // 按下色相偏移：同量纲（度）；0 = 按下不改色相。
            Self::PressHue => (-180.0, 180.0, 1.0, 0),
            Self::StyleSkinImage(_) => (0.0, 1.0, 0.1, 0),
            // 九宫格切片百分比：0..50，整数步长（与 asset.rs 校验一致）。
            Self::StyleSliceLeft(_)
            | Self::StyleSliceTop(_)
            | Self::StyleSliceRight(_)
            | Self::StyleSliceBottom(_) => (0.0, 50.0, 1.0, 0),

            _ => (0.0, 100.0, 1.0, 0),
        }
    }

    pub(crate) fn style_path(&self) -> Option<String> {
        match self {
            Self::KeySize => Some("tokens.unit".into()),
            // ★ 缩放/按下下沉不是风格项（用户口径：两个全局设置，切风格不变）：
            // 走 `defaults.*`（params，按布局存）+ `settings.*` 兜底。曾经的
            // `tokens.scale` / `tokens.press_sink` 覆盖由对应 migrate 一次性抬升后删除。
            Self::Gap => Some("tokens.gap".into()),
            Self::FontSize => Some("tokens.font_size".into()),
            Self::CornerRadius => Some("tokens.radius".into()),
            Self::BaseFill => Some("tokens.fill".into()),
            Self::BaseText => Some("tokens.text".into()),
            Self::PressHue => Some("tokens.press_hue".into()),
            Self::StyleOutline(n) => Some(format!("roles.{n}.idle.text_outline")),
            Self::BaseBorder => Some("tokens.border".into()),
            Self::BaseSide => Some("tokens.side".into()),
            Self::BaseDepth => Some("tokens.depth".into()),
            Self::BasePress | Self::PressFill => Some("states.pressed.fill".into()),
            Self::PressText => Some("states.pressed.text".into()),
            Self::StyleFill(n) => Some(format!("roles.{n}.idle.fill")),
            Self::StyleText(n) => Some(format!("roles.{n}.idle.text")),
            Self::StyleBorder(n) => Some(format!("roles.{n}.idle.border")),
            Self::StylePress(n) => Some(format!("roles.{n}.pressed.fill")),
            Self::StyleSide(n) => Some(format!("roles.{n}.idle.side")),
            Self::StyleRadius(n) => Some(format!("roles.{n}.idle.radius")),
            Self::StyleDepth(n) => Some(format!("roles.{n}.idle.depth")),
            Self::StyleSkinImage(n) => Some(format!("roles.{n}.idle.image")),
            Self::StyleSliceLeft(n) => Some(format!("roles.{n}.idle.slice_left")),
            Self::StyleSliceTop(n) => Some(format!("roles.{n}.idle.slice_top")),
            Self::StyleSliceRight(n) => Some(format!("roles.{n}.idle.slice_right")),
            Self::StyleSliceBottom(n) => Some(format!("roles.{n}.idle.slice_bottom")),
            Self::MapImage => Some("tokens.map_image".into()),

            Self::Opacity
            | Self::Highlight
            | Self::Scale
            | Self::BorderWidth
            | Self::HueShift
            | Self::PressSink
            | Self::KeyRadius(_) => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum ControlKind {
    Range {
        min: f32,
        max: f32,
        step: f32,
        decimals: u8,
    },
    Color,
    Bool,
    /// Dropdown choice (: skin image). Options are fixed at control
    /// build time (same-name folder scan); the value is stored as
    /// `ParamValue::Str` (file name, empty = none / fallback to style decl).
    Choice {
        options: Vec<String>,
    },
}

impl ControlKind {
    pub fn to_slider(&self, v: f32) -> f32 {
        match self {
            Self::Range { min, max, .. } => {
                if (max - min).abs() < f32::EPSILON {
                    0.0
                } else {
                    ((v - min) / (max - min)).clamp(0.0, 1.0)
                }
            }
            _ => v,
        }
    }

    pub fn from_slider(&self, s: f32) -> f32 {
        match self {
            Self::Range {
                min,
                max,
                step,
                decimals,
            } => {
                let v = *min + s.clamp(0.0, 1.0) * (*max - *min);
                let v = if *step > 0.0 {
                    (v / *step).round() * *step
                } else {
                    v
                };
                let p = 10f32.powi(*decimals as i32);
                ((v.clamp(*min, *max) * p).round() / p).clamp(*min, *max)
            }
            _ => s,
        }
    }

    pub fn accepts(&self, v: &ParamValue) -> bool {
        match (self, v) {
            (Self::Range { min, max, .. }, ParamValue::Float(x)) => {
                x.is_finite() && *x >= min - 1e-3 && *x <= max + 1e-3
            }
            (Self::Color, ParamValue::Color(c)) => Argb::parse_hex(c).is_some(),
            (Self::Bool, ParamValue::Bool(_)) => true,
            (Self::Choice { .. }, ParamValue::Str(_)) => true,
            _ => false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ControlGroup {
    Look,
    Color,
}

/// 控件归哪张卡：全局卡（风格/位置/窗口）/ 整体组 / 某个角色组。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ControlOwner {
    Basic,
    Overall,
    Role(String),
}

impl ControlOwner {
    /// 动态分组卡的稳定键（也是调试/日志里的身份）。
    pub fn key(&self) -> String {
        match self {
            Self::Basic => "basic".into(),
            Self::Overall => "overall".into(),
            Self::Role(role) => role.clone(),
        }
    }

    pub fn label(&self) -> String {
        match self {
            Self::Basic => "风格 / 位置 / 窗口".into(),
            Self::Overall => "整体".into(),
            Self::Role(role) => role_label(role),
        }
    }
}

#[derive(Debug, Clone)]
pub struct ControlDef {
    pub id: String,
    pub label: String,
    pub bind: Bind,
    pub kind: ControlKind,
    pub group: ControlGroup,
    pub owner: ControlOwner,
    pub default: ParamValue,
}

impl ControlDef {
    pub(crate) fn new(bind: Bind, label: String, default: ParamValue) -> Self {
        let kind = if bind.is_color() {
            ControlKind::Color
        } else if bind.is_switch() {
            ControlKind::Bool
        } else {
            let (min, max, step, decimals) = bind.preset_range();
            ControlKind::Range {
                min,
                max,
                step,
                decimals,
            }
        };
        let group = if bind.is_color() {
            ControlGroup::Color
        } else {
            ControlGroup::Look
        };
        let owner = match &bind {
            Bind::Opacity | Bind::Highlight | Bind::Scale | Bind::HueShift | Bind::PressSink => {
                ControlOwner::Basic
            }
            Bind::StyleFill(role)
            | Bind::StyleText(role)
            | Bind::StyleOutline(role)
            | Bind::StyleBorder(role)
            | Bind::StylePress(role)
            | Bind::StyleRadius(role)
            | Bind::StyleSide(role)
            | Bind::StyleDepth(role) => ControlOwner::Role(role.clone()),
            Bind::StyleSkinImage(role) => ControlOwner::Role(role.clone()),
            Bind::StyleSliceLeft(role)
            | Bind::StyleSliceTop(role)
            | Bind::StyleSliceRight(role)
            | Bind::StyleSliceBottom(role) => ControlOwner::Role(role.clone()),
            _ => ControlOwner::Overall,
        };
        Self {
            id: bind.style_path().unwrap_or_else(|| bind.path()),
            label,
            bind,
            kind,
            group,
            owner,
            default,
        }
    }

    /// Dropdown choice control (skin image): options and default come from the
    /// caller (folder scan + current style value).
    pub fn with_choices(
        bind: Bind,
        label: String,
        default: ParamValue,
        options: Vec<String>,
    ) -> Self {
        let mut c = Self::new(bind, label, default);
        c.kind = ControlKind::Choice { options };
        c
    }
}
