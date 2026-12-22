//! 键盘桌宠的键帽配色：**完全跟随虚拟键盘的风格体系**（2026-12-14 用户拍板）。
//!
//! 桌宠不再有自己的风格资产 / schema / 预设——键帽配色与虚拟键盘同一条解析链：
//! 同一份 `assets/Keyboard/layouts|styles/` 资产池、同一个
//! [`composition::compose`]、同一个 [`StyleResolver`]，并把用户在虚拟键盘上做的
//! 每风格覆盖（`virtual_keyboard.style_overrides`）一并算进去。用户在虚拟键盘页
//! 选风格 / 调配色，桌宠键盘同步换装；桌宠卡不再有款式下拉与键帽配色行。
//!
//! 桌宠专属的外观（人物比例、桌布、气泡、描边粗细）仍是 `keyboard_pet.*` 配置；
//! **键间空隙与角色配色（鼠标组/功能键组）2026-12-15 起同样跟随 vk 风格**
//! （用户报"键间间隔、鼠标选项失效"后接入）。
//!
//! 布局同样共用：桌宠的 `layout` id 直接在 vk 布局池里取（见 `board::PetBoard::load`），
//! 2026-12-09 的"文件级解耦"被本决议推翻（当时只共用了解析器，文件仍两份）。

use std::rc::Rc;

use crate::core::config::VirtualKeyboardSettings;
use crate::modules::virtual_keyboard::vk_config::VkConfig;

use super::keyboard::KeyboardPetStyle;

/// 解析产物：共享的 VkConfig 样式引擎 + 统一键盘的键帽大小（含整体缩放）。
pub(super) struct ResolvedPetStyle {
    pub style: KeyboardPetStyle,
    pub unit: Option<f32>,
}

/// 测试辅助：按指定布局解析。
#[allow(dead_code)]
pub(super) fn resolve(layout_id: &str, vk: &VirtualKeyboardSettings) -> ResolvedPetStyle {
    let mut settings = vk.clone();
    settings.layout = layout_id.to_string();
    resolve_for_pet(&settings)
}

/// 桌宠层直接复用统一键盘的 `VkConfig`——布局、风格、每风格覆盖、参数、
/// 不透明度/高亮/下沉/缩放/色相/描边全部只有这一份真相源。
pub(super) fn resolve_for_pet(vk: &VirtualKeyboardSettings) -> ResolvedPetStyle {
    let cfg = Rc::new(VkConfig::load(vk));
    let unit = cfg.unit();
    ResolvedPetStyle {
        style: KeyboardPetStyle::shared(cfg),
        unit: Some(unit),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::color::Argb;
    use crate::modules::virtual_keyboard::{composition, registry};
    use crate::core::config::ParamValue;
    use std::collections::BTreeMap;

    fn vk_settings(style: &str) -> VirtualKeyboardSettings {
        VirtualKeyboardSettings {
            style: style.into(),
            ..Default::default()
        }
    }

    #[test]
    fn unified_keyboard_settings_drive_pet_style() {
        use crate::modules::virtual_keyboard::plate::PlateStyle;
        let mut vk = vk_settings("curseen_default");
        vk.layout = "game".into();
        vk.opacity = 0.5;
        vk.highlight = false;
        vk.press_sink = 6.0;
        vk.scale = 1.5;
        let r = resolve_for_pet(&vk);
        assert!((r.unit.unwrap() - 48.0).abs() < 1e-3, "unit=32×1.5");
        assert!((PlateStyle::opacity(&r.style) - 0.5).abs() < 1e-4);
        assert!(!PlateStyle::highlight(&r.style));
        assert!((PlateStyle::press_sink_for(&r.style, "key.input.alpha") - 9.0).abs() < 1e-3);
    }

    #[test]
    fn keycap_follows_vk_style_colors() {
        // 随包出厂风格 curseen_default（单色-黑金）：黑帽 / 黄字 / 青描边，
        // 按下青色半透明——直接钉在真实资产上（vk 同链解析）。
        // ★ Argb 字面量是 AARRGGBB（与 board::UNIFIED_* 同口径）。
        let s = resolve("game", &vk_settings("curseen_default")).style;
        assert_eq!(
            s.color("key", "idle", "fill", Argb(0xFFFFFFFF)),
            Argb(0xBF000000)
        );
        assert_eq!(
            s.color("key", "idle", "text", Argb(0xFFFFFFFF)),
            Argb(0xFFFFFF00)
        );
        assert_eq!(
            s.color("key", "idle", "border", Argb(0xFFFFFFFF)),
            Argb(0xBF00FFFF)
        );
        assert_eq!(
            s.color("key", "pressed", "fill", Argb(0xFFFFFFFF)),
            Argb(0x8000FFFF)
        );
        assert!((s.num("key", "idle", "font_ratio", 0.0) - 14.0 / 32.0).abs() < 1e-4);
    }

    #[test]
    fn keycap_size_follows_style_unit() {
        // 键帽大小跟随风格（2026-12-15 用户拍板）：curseen_default 声明 unit=32。
        let r = resolve("game", &vk_settings("curseen_default"));
        assert_eq!(r.unit, Some(32.0), "键帽大小 = 风格 tokens.unit");
    }

    #[test]
    fn keyboard_hue_follows_vk_hue_shift() {
        // 键盘整体色相跟随 vk（2026-12-15）：hue_shift=180 必须真的旋转键帽色。
        // ★ 断言用**文字色**（黄）：curseen_default 键帽底色是纯黑——无色相，
        // 旋转不变，不能拿它当判据。
        let mut vk = vk_settings("curseen_default");
        vk.hue_shift = 180.0;
        let s = resolve_for_pet(&vk).style;
        assert_ne!(
            s.color("key", "idle", "text", Argb(0xFFFFFFFF)),
            Argb(0xFFFFFF00),
            "整体色相必须改键帽文字色"
        );
        // 0 = 出厂原色（与 vk 显示层的"0 = 不改色"同口径）。
        let s0 = resolve_for_pet(&vk_settings("curseen_default")).style;
        assert_eq!(
            s0.color("key", "idle", "text", Argb(0xFFFFFFFF)),
            Argb(0xFFFFFF00)
        );
        // vk 风格卡滑条写 params[布局]["defaults.hueShift"]——params 覆盖与 base
        // 色相同效（同一旋钮的两条存路）。
        let mut vk2 = vk_settings("curseen_default");
        vk2.params.insert(
            vk2.layout.clone(),
            BTreeMap::from([("defaults.hueShift".into(), ParamValue::Float(180.0))]),
        );
        let s2 = resolve_for_pet(&vk2).style;
        assert_eq!(
            s2.color("key", "idle", "text", Argb(0xFFFFFFFF)),
            s.color("key", "idle", "text", Argb(0xFFFFFFFF)),
            "params 覆盖的色相必须与 base 色相同效"
        );
    }

    #[test]
    fn vk_user_overrides_apply_to_pet_keycaps() {
        let mut vk = vk_settings("curseen_default");
        vk.style_overrides.insert(
            "curseen_default".into(),
            BTreeMap::from([(
                "roles.key.idle.fill".into(),
                ParamValue::Color("#FF0000FF".into()),
            )]),
        );
        let s = resolve("game", &vk).style;
        assert_eq!(
            s.color("key", "idle", "fill", Argb(0xFFFFFFFF)),
            Argb(0xFFFF0000)
        );
    }

    #[test]
    fn missing_style_falls_back_like_vk_and_still_resolves() {
        // vk 对缺失风格回落 curseen_default（compose 行为）——桌宠同链，所以
        // 拿不存在的 id 也能解析出黑金配色，而不是回落桌宠内建默认。
        let s = resolve("game", &vk_settings("_no_such_style_")).style;
        assert_eq!(
            s.color("key", "idle", "fill", Argb(0xFFFFFFFF)),
            Argb(0xBF000000)
        );
        assert!(!s.is_builtin());
    }

    #[test]
    fn gap_follows_vk_style_tokens() {
        // 键间空隙跟随 vk（2026-12-15 用户报"键间间隔失效"）：
        // tokens.gap ÷ tokens.unit——map-ddnet 声明 gap=2 / unit=32。
        let s = resolve("game", &vk_settings("map-ddnet")).style;
        assert!((s.gap_u() - 2.0 / 32.0).abs() < 1e-4, "{}", s.gap_u());
        // 「键间空隙」控件（整体卡）写 tokens.gap 覆盖，桌宠同步。
        let mut vk = vk_settings("map-ddnet");
        vk.style_overrides.insert(
            "map-ddnet".into(),
            BTreeMap::from([("tokens.gap".into(), ParamValue::Float(6.0))]),
        );
        let s2 = resolve("game", &vk).style;
        assert!((s2.gap_u() - 6.0 / 32.0).abs() < 1e-4, "{}", s2.gap_u());
        // 几何真的随缝变化：同 unit 下缝更大 → 板更宽。
        let catalog =
            registry::load_catalog_cached(&crate::core::paths::keyboard_asset_dir());
        let settings = VirtualKeyboardSettings {
            layout: "game".into(),
            ..Default::default()
        };
        let composed = composition::compose(&catalog, &settings);
        let mk = |g: f32| KeyboardPetStyle::from_json(serde_json::json!({ "gap_u": g }));
        let flush = super::super::board::PetBoard::from_vk(&composed.layout, 612.0, 32.0, mk(0.0))
            .expect("game 布局");
        let spaced =
            super::super::board::PetBoard::from_vk(&composed.layout, 612.0, 32.0, mk(6.0 / 32.0))
                .expect("game 布局");
        assert!(
            spaced.width > flush.width + 1.0,
            "键间空隙必须撑宽键盘板：flush={} spaced={}",
            flush.width,
            spaced.width
        );
    }

    #[test]
    fn mouse_and_function_roles_follow_vk_style() {
        // 鼠标组跟随 vk（2026-12-15 用户报"鼠标选项失效"）：vk 鼠标卡写
        // roles.mouse.idle.fill 覆盖，桌宠鼠标件沿前缀链命中。
        let mut vk = vk_settings("curseen_default");
        vk.style_overrides.insert(
            "curseen_default".into(),
            BTreeMap::from([(
                "roles.mouse.idle.fill".into(),
                ParamValue::Color("#123456FF".into()),
            )]),
        );
        let s = resolve("game", &vk).style;
        assert_eq!(
            s.color("mouse.body", "idle", "fill", Argb(0xFFFFFFFF)),
            Argb(0xFF123456)
        );
        // 键帽不受鼠标组影响（curseen_default 键帽 idle = 黑）。
        assert_eq!(
            s.color("key.input.alpha", "idle", "fill", Argb(0xFFFFFFFF)),
            Argb(0xBF000000)
        );
        // 功能键组（ansi_dual 声明 key.function）：F 键角色沿前缀链命中组色。
        // ★ #RRGGBBAA → AARRGGBB：#004040BF = Argb(0xBF004040)。
        let s2 = resolve("game", &vk_settings("ansi_dual")).style;
        assert_eq!(
            s2.color("key.function.fkey", "idle", "fill", Argb(0xFFFFFFFF)),
            Argb(0xBF004040)
        );
        // 内建回落：无 mouse 组时鼠标件取键帽同色（键鼠统一兜底）。
        let b = KeyboardPetStyle::from_json(serde_json::Value::Null);
        assert_eq!(
            b.color("mouse.body", "idle", "fill", Argb(0xFFFFFFCB)),
            Argb(0xFFFFFFCB)
        );
    }
}
