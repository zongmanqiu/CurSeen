//! 虚拟键盘运行时配置：布局 + 风格组合、控件值与最终视觉解析。
//!
//! 资产扫描/旧格式转换在 `registry`；这里只消费一次 catalog 快照。渲染每帧调用
//! [`VkConfig::load`] 时命中 500ms 缓存，不重复扫目录。

pub use super::style::{ResolvedStyle, StyleState};

pub use super::layout::SchemeEntry;

// 测试区经 `use super::*` 取这些名字；生产构建不需要，cfg 门住防 fix 误删后语义漂移。
#[cfg(test)]
use crate::core::color::Argb;
#[cfg(test)]
use crate::core::config::{ParamValue, VirtualKeyboardSettings};
#[cfg(test)]
use crate::modules::virtual_keyboard::registry::load_catalog;

// ─── 拆分（纯移动）───
mod composed;
mod control;
mod migrate;
#[cfg(test)]
use composed::*;

pub use composed::{scheme_list, style_list, VkConfig};
pub use control::{Bind, ControlDef, ControlGroup, ControlKind, ControlOwner};
pub use migrate::{
    migrate_hold_to_highlight, migrate_press_sink_to_settings, migrate_scale_to_settings,
    migrate_skin_style_rename, migrate_style,
};

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;

    fn temp_dir(label: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("curseen-vk-cfg-{}-{label}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("临时目录");
        dir
    }

    fn write(dir: &std::path::Path, name: &str, text: &str) {
        fs::write(dir.join(name), text).expect("写文件");
    }

    #[test]
    fn style_gap_changes_world_bounds() {
        let dir = temp_dir("gap");
        write(
            &dir,
            "board.layout.json",
            r##"{"schema":1,"kind":"layout","id":"board","name":"B","rows":[{"keys":[{"code":"A"}]}]}"##,
        );
        let c = load_catalog(&dir);
        let mut s = VirtualKeyboardSettings {
            layout: "board".into(),
            ..Default::default()
        };
        let a = VkConfig::load_with_catalog(&s, &c);
        assert!((a.gap() - 0.0).abs() < 1e-6);
        s.params.insert(
            "board".into(),
            [("defaults.gap".to_string(), ParamValue::Float(6.0))]
                .into_iter()
                .collect(),
        );
        let b = VkConfig::load_with_catalog(&s, &c);
        assert!((b.gap() - 6.0).abs() < 1e-6);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn saved_window_controls_reach_runtime() {
        let dir = temp_dir("window-values");
        write(
            &dir,
            "board.layout.json",
            r##"{"schema":1,"kind":"layout","id":"board","name":"B","rows":[{"keys":[{"code":"A"}]}]}"##,
        );
        let c = load_catalog(&dir);
        let mut s = VirtualKeyboardSettings {
            layout: "board".into(),
            ..Default::default()
        };
        s.params.insert(
            "board".into(),
            [
                ("defaults.opacity".into(), ParamValue::Float(0.42)),
                ("defaults.highlight".into(), ParamValue::Bool(false)),
            ]
            .into_iter()
            .collect(),
        );
        let cfg = VkConfig::load_with_catalog(&s, &c);
        assert!((cfg.opacity() - 0.42).abs() < 1e-6, "{}", cfg.opacity());
        assert!(!cfg.highlight(), "面板关闭高亮应生效");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn controls_include_3d_side_and_depth() {
        let dir = temp_dir("3d-controls");
        write(
            &dir,
            "board.layout.json",
            r##"{"schema":1,"kind":"layout","id":"board","name":"B","rows":[{"keys":[{"code":"A"}]}]}"##,
        );
        write(
            &dir,
            "3d.style.json",
            r##"{
              "schema":1,"kind":"style","id":"3d","name":"3D",
              "roles":{"key.input":{"idle":{"side":"#404040FF","depth":5,"radius":8}}}
            }"##,
        );
        let c = load_catalog(&dir);
        let s = VirtualKeyboardSettings {
            layout: "board".into(),
            style: "3d".into(),
            ..Default::default()
        };
        let cfg = VkConfig::load_with_catalog(&s, &c);
        let has = |bind: Bind| cfg.controls().iter().any(|c| c.bind == bind);
        assert!(
            has(Bind::StyleSide("key.input".into())),
            "侧壁色必须可调，否则 3D 风格只能看不能改"
        );
        assert!(
            has(Bind::StyleDepth("key.input".into())),
            "侧壁厚度必须可调"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn controls_split_into_basic_overall_and_style_roles() {
        let dir = temp_dir("split");
        write(
            &dir,
            "board.layout.json",
            r##"{"schema":1,"kind":"layout","id":"board","name":"B","rows":[{"keys":[{"code":"A","text":"A"},{"code":"Esc","text":"Esc"}]}]}"##,
        );
        write(
            &dir,
            "split.style.json",
            r##"{
              "schema":1,"kind":"style","id":"split","name":"S",
              "tokens":{"fill":"#112233FF","gap":3},
              "roles":{"key.input.alpha":{"idle":{"fill":"#FF0000FF","text":"#00FF00FF"}}}
            }"##,
        );
        let c = load_catalog(&dir);
        let s = VirtualKeyboardSettings {
            layout: "board".into(),
            style: "split".into(),
            ..Default::default()
        };
        let cfg = VkConfig::load_with_catalog(&s, &c);
        let owner_has = |owner: &ControlOwner, bind: Bind| {
            cfg.controls()
                .iter()
                .any(|d| d.owner == *owner && d.bind == bind)
        };
        for bind in [Bind::Opacity, Bind::Highlight, Bind::Scale, Bind::PressSink] {
            assert!(
                owner_has(&ControlOwner::Basic, bind.clone()),
                "全局卡缺少 {bind:?}"
            );
        }
        assert!(
            !owner_has(&ControlOwner::Basic, Bind::KeySize),
            "键帽大小由风格定义，不该留在全局卡"
        );
        for bind in [Bind::KeySize, Bind::Gap] {
            assert!(
                owner_has(&ControlOwner::Overall, bind.clone()),
                "整体卡缺少 {bind:?}"
            );
        }
        assert!(
            !owner_has(&ControlOwner::Overall, Bind::Scale),
            "缩放是全局项，不该再出现在整体卡"
        );
        assert!(
            !owner_has(&ControlOwner::Overall, Bind::PressSink),
            "按下下沉是全局项，不该再出现在整体卡"
        );
        assert!(
            !owner_has(&ControlOwner::Overall, Bind::BaseFill),
            "有分组时整体不该再出颜色（调了也会被角色覆盖）"
        );
        assert!(owner_has(&ControlOwner::Overall, Bind::Gap));
        let alpha = ControlOwner::Role("key.input.alpha".into());
        assert!(owner_has(&alpha, Bind::StyleFill("key.input.alpha".into())));
        assert!(owner_has(&alpha, Bind::StyleText("key.input.alpha".into())));
        // 平面风格（side 透明）不列侧壁厚度——列了也画不出，属无效控件。
        assert!(
            !owner_has(&alpha, Bind::StyleDepth("key.input.alpha".into())),
            "无侧壁色的风格不该出现侧壁厚度控件"
        );
        // 风格没声明 pressed，就不该出现按下色控件（更不该靠用户覆盖凭空造一个）。
        assert!(
            !owner_has(&alpha, Bind::StylePress("key.input.alpha".into())),
            "未声明的 pressed 不该生成控件"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    /// ★ 皮肤图下拉只落在「按键」卡：同名文件夹里有 PNG 或风格声明了
    /// image 时出现（选项 = 无 + 文件名，默认 = 风格现值）；都没有则整行隐藏。
    #[test]
    fn skin_choice_control_lists_folder_pngs() {
        let dir = temp_dir("skin-choice");
        // ★ 镜像生产的分家布局：style 放 styles/ 子目录、皮肤图放同名文件夹。
        fs::create_dir_all(dir.join("styles").join("skin")).unwrap();
        write(
            &dir,
            "board.layout.json",
            r##"{"schema":1,"kind":"layout","id":"board","name":"B","rows":[{"keys":[{"code":"A","text":"A"}]}]}"##,
        );
        write(
            &dir.join("styles"),
            "skin.style.json",
            r##"{"schema":1,"kind":"style","id":"skin","name":"S","tokens":{"unit":32,"scale":1,"fill":"#111111FF","radius":4,"gap":1,"font_size":12},"overall":["unit","scale","radius","gap","font_size"],"roles":{"key":{"idle":{"fill":"#111111FF","image":"key.png","image_slice":[2,2,2,2]}}}}"##,
        );
        fs::write(dir.join("styles").join("skin").join("key.png"), b"png").unwrap();
        fs::write(dir.join("styles").join("skin").join("alt.png"), b"png").unwrap();
        let c = load_catalog(&dir);
        let s = VirtualKeyboardSettings {
            layout: "board".into(),
            style: "skin".into(),
            ..Default::default()
        };
        let cfg = VkConfig::load_with_catalog(&s, &c);
        let def = cfg
            .controls()
            .iter()
            .find(|d| matches!(d.bind, Bind::StyleSkinImage(ref r) if r == "key"))
            .expect("按键卡应有皮肤图下拉");
        let crate::modules::virtual_keyboard::vk_config::ControlKind::Choice { options } =
            &def.kind
        else {
            panic!("应为下拉控件，实际 {:?}", def.kind);
        };
        assert_eq!(options[0], "无（矢量绘制）");
        assert!(
            options.contains(&"key.png".to_string()),
            "options={options:?}"
        );
        assert!(
            options.contains(&"alt.png".to_string()),
            "options={options:?}"
        );
        assert_eq!(def.default, ParamValue::Str("key.png".into()));

        // 四行切片滑块：跟皮肤图同条件出现，默认 = 风格声明的 [2,2,2,2]。
        for (bind, expect) in [
            (Bind::StyleSliceLeft("key".into()), 2.0),
            (Bind::StyleSliceTop("key".into()), 2.0),
            (Bind::StyleSliceRight("key".into()), 2.0),
            (Bind::StyleSliceBottom("key".into()), 2.0),
        ] {
            let d = cfg
                .controls()
                .iter()
                .find(|d| d.bind == bind)
                .unwrap_or_else(|| panic!("缺少切片控件 {bind:?}"));
            assert_eq!(d.default, ParamValue::Float(expect));
            assert_eq!(d.owner, ControlOwner::Role("key".into()));
            let crate::modules::virtual_keyboard::vk_config::ControlKind::Range {
                min, max, ..
            } = d.kind
            else {
                panic!("切片应为 Range 控件");
            };
            assert_eq!((min, max), (0.0, 50.0));
        }
        // path ↔ parse 往返：覆盖写进去的键能还原成同一个 Bind。
        for b in [
            Bind::StyleSliceLeft("key".into()),
            Bind::StyleSliceTop("key".into()),
            Bind::StyleSliceRight("key".into()),
            Bind::StyleSliceBottom("key".into()),
        ] {
            let p = b.style_path().expect("切片有 style_path");
            assert_eq!(Bind::parse(&p), Some(b), "path 往返失败：{p}");
        }

        // 同名文件夹没有图、风格也没声明 image → 控件整行隐藏（不出现“调了没反应”）。
        write(
            &dir.join("styles"),
            "plain.style.json",
            r##"{"schema":1,"kind":"style","id":"plain","name":"P","tokens":{"fill":"#000000FF"}}"##,
        );
        let c2 = load_catalog(&dir);
        let s2 = VirtualKeyboardSettings {
            layout: "board".into(),
            style: "plain".into(),
            ..Default::default()
        };
        let cfg2 = VkConfig::load_with_catalog(&s2, &c2);
        assert!(
            !cfg2
                .controls()
                .iter()
                .any(|d| matches!(d.bind, Bind::StyleSkinImage(_))),
            "无皮肤素材的风格不该出现皮肤图控件"
        );
        assert!(
            !cfg2.controls().iter().any(|d| matches!(
                d.bind,
                Bind::StyleSliceLeft(_)
                    | Bind::StyleSliceTop(_)
                    | Bind::StyleSliceRight(_)
                    | Bind::StyleSliceBottom(_)
            )),
            "无皮肤素材的风格不该出现切片控件"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn overall_declaration_orders_controls_and_scales_geometry() {
        let dir = temp_dir("overall-declared");
        write(
            &dir,
            "board.layout.json",
            r##"{"schema":1,"kind":"layout","id":"board","name":"B","rows":[{"keys":[{"code":"A","text":"A"}]}]}"##,
        );
        write(
            &dir,
            "decl.style.json",
            r##"{
              "schema":1,"kind":"style","id":"decl","name":"D",
              "tokens":{"unit":20,"scale":9,"fill":"#112233FF","gap":3,"font_size":10,"radius":4,"depth":5},
              "overall":["scale","font_size","unit","gap"]
            }"##,
        );
        let c = load_catalog(&dir);
        let s = VirtualKeyboardSettings {
            layout: "board".into(),
            style: "decl".into(),
            // 缩放全局化：几何倍率只认 settings.scale；风格里的
            // tokens.scale=9 是故意写的干扰项，若被采纳 unit 会变成 180。
            scale: 2.0,
            ..Default::default()
        };
        let cfg = VkConfig::load_with_catalog(&s, &c);
        let overall: Vec<Bind> = cfg
            .controls()
            .iter()
            .filter(|d| d.owner == ControlOwner::Overall)
            .map(|d| d.bind.clone())
            .collect();
        assert_eq!(
            overall,
            // 键帽描边粗细（2026-12-15 全局化）无条件收尾；声明顺序仍生效。
            vec![Bind::FontSize, Bind::KeySize, Bind::Gap, Bind::BorderWidth],
            "整体组必须按风格声明的顺序生成（scale 已移入全局卡）"
        );
        assert!(
            !cfg.controls()
                .iter()
                .any(|d| d.owner == ControlOwner::Overall && d.bind == Bind::BaseFill),
            "没有声明颜色就不该凭空多出色块"
        );

        assert!((cfg.unit() - 40.0).abs() < 1e-6, "{}", cfg.unit());
        assert!((cfg.font_size() - 20.0).abs() < 1e-6, "{}", cfg.font_size());
        assert!((cfg.gap() - 6.0).abs() < 1e-6, "{}", cfg.gap());
        let key = &cfg.layout().rows[0].keys[0];
        let st = cfg.resolve_style(key, StyleState::Idle);
        assert!((st.radius - 8.0).abs() < 1e-6, "{}", st.radius);
        assert!((st.depth - 10.0).abs() < 1e-6, "{}", st.depth);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn fixed_style_is_not_replaced_by_global_controls() {
        let dir = temp_dir("fixed");
        write(
            &dir,
            "fixed.json",
            r##"{
              "schema":1,"kind":"keyboard","id":"fixed","name":"F",
              "layout":{"rows":[{"keys":[{"code":"A"}]}]},
              "style":{"tokens":{"fill":"#112233FF"}}
            }"##,
        );
        let c = load_catalog(&dir);
        let s = VirtualKeyboardSettings {
            layout: "fixed".into(),
            ..Default::default()
        };
        let cfg = VkConfig::load_with_catalog(&s, &c);
        let key = &cfg.layout().rows[0].keys[0];
        let st = cfg.resolve_style(key, StyleState::Idle);
        assert_eq!(st.fill, Argb::parse_hex("#112233FF").expect("色值"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn locked_state_is_reachable_for_capslock() {
        let dir = temp_dir("locked");
        write(
            &dir,
            "mods.layout.json",
            r##"{"schema":1,"kind":"layout","id":"mods","name":"M","rows":[{"keys":[{"code":"CapsLock"}]}]}"##,
        );
        write(
            &dir,
            "locked.style.json",
            r##"{
              "schema":1,"kind":"style","id":"locked","name":"L",
              "tokens":{"fill":"#000000FF"},
              "roles":{"key.function.modifier":{"locked":{"fill":"#FF0000FF"},"pressed":{"fill":"#00FF00FF"}}}
            }"##,
        );
        let c = load_catalog(&dir);
        let s = VirtualKeyboardSettings {
            layout: "mods".into(),
            style: "locked".into(),
            ..Default::default()
        };
        let cfg = VkConfig::load_with_catalog(&s, &c);
        let key = &cfg.layout().rows[0].keys[0];
        assert_eq!(
            cfg.resolve_style(key, StyleState::Locked).fill,
            Argb::parse_hex("#FF0000FF").expect("色值")
        );
        assert_eq!(
            cfg.resolve_style(key, StyleState::Pressed).fill,
            Argb::parse_hex("#00FF00FF").expect("色值")
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn role_specific_color_differs_from_parent() {
        let dir = temp_dir("roles");
        write(
            &dir,
            "board.layout.json",
            r##"{
              "schema":1,"kind":"layout","id":"board","name":"B",
              "rows":[{"keys":[
                {"code":"A","role":"key.input.alpha"},
                {"code":"Esc","role":"key.function.escape"}
              ]}]
            }"##,
        );
        write(
            &dir,
            "roles.style.json",
            r##"{
              "schema":1,"kind":"style","id":"roles","name":"R",
              "tokens":{"fill":"#000000FF"},
              "roles":{"key.function":{"idle":{"fill":"#FF0000FF"}}}
            }"##,
        );
        let c = load_catalog(&dir);
        let s = VirtualKeyboardSettings {
            layout: "board".into(),
            style: "roles".into(),
            ..Default::default()
        };
        let cfg = VkConfig::load_with_catalog(&s, &c);
        let alpha = cfg.resolve_style(&cfg.layout().rows[0].keys[0], StyleState::Idle);
        let esc = cfg.resolve_style(&cfg.layout().rows[0].keys[1], StyleState::Idle);
        assert_eq!(alpha.fill, Argb::parse_hex("#000000FF").expect("色值"));
        assert_eq!(esc.fill, Argb::parse_hex("#FF0000FF").expect("色值"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn old_ansi_dual_selection_migrates_to_layout_and_style() {
        let dir = temp_dir("migrate");
        write(
            &dir,
            "ansi_104.layout.json",
            r##"{"schema":1,"kind":"layout","id":"ansi_104","name":"ANSI 104","rows":[{"keys":[{"code":"A","role":"key.input.alpha"}]}]}"##,
        );
        write(
            &dir,
            "ansi_dual.style.json",
            r##"{"schema":1,"kind":"style","id":"ansi_dual","name":"双色","tokens":{"fill":"#000000FF"}}"##,
        );
        let c = load_catalog(&dir);
        let mut s = VirtualKeyboardSettings {
            layout: "ansi_104_dark".into(),
            ..Default::default()
        };
        s.params.insert(
            "ansi_104_dark".into(),
            [
                (
                    "styles.input.fill".into(),
                    ParamValue::Color("#FF0000FF".into()),
                ),
                ("defaults.keySize".into(), ParamValue::Float(40.0)),
                ("unknown.thing".into(), ParamValue::Float(1.0)),
            ]
            .into_iter()
            .collect(),
        );
        assert!(migrate_style(&mut s, &c));
        assert_eq!(s.layout, "ansi_104");
        assert_eq!(s.style, "ansi_dual");
        let ov = &s.style_overrides["ansi_dual"];
        assert_eq!(
            ov.get("roles.key.input.idle.fill"),
            Some(&ParamValue::Color("#FF0000FF".into()))
        );
        assert_eq!(
            ov.get("tokens.unit"),
            Some(&ParamValue::Float(40.0)),
            "键帽大小 2.3.0 起归风格，迁移要落进 tokens.unit"
        );
        assert!(
            s.params
                .get("ansi_104")
                .and_then(|p| p.get("defaults.keySize"))
                .is_none(),
            "归风格的项不许再留在窗口参数里"
        );
        assert!(!migrate_style(&mut s, &c), "迁移必须幂等");
        let _ = fs::remove_dir_all(&dir);
    }

    /// ★ 回归钉桩：2.2 出厂的 `wasd_gaming` 已被 registry 退休（不在
    /// catalog），旧映射自我指向 `wasd_gaming` 导致过滤永假、迁移对真实用户
    /// **永不生效**（compose 回退 layouts.first() 且窗口参数留在旧键下静默失效）。
    /// 现在必须显式迁到 ansi_104，并把窗口项重挂到新布局键下。
    #[test]
    fn migration_preserves_params_of_other_layouts() {
        use std::collections::BTreeMap;
        let dir = temp_dir("migrate_other_layout_params");
        write(
            &dir,
            "ansi_104.layout.json",
            r##"{"schema":1,"kind":"layout","id":"ansi_104","name":"ANSI 104","rows":[{"keys":[{"code":"A"}]}]}"##,
        );
        write(
            &dir,
            "ansi_dual.style.json",
            r##"{"schema":1,"kind":"style","id":"ansi_dual","name":"双色","tokens":{"fill":"#000000FF"}}"##,
        );
        let c = load_catalog(&dir);
        let other = [("defaults.opacity".to_string(), ParamValue::Float(0.42))]
            .into_iter()
            .collect::<BTreeMap<_, _>>();
        let mut s = VirtualKeyboardSettings {
            layout: "ansi_104_dark".into(),
            style: "ansi_dual".into(),
            ..Default::default()
        };
        s.params.insert("ansi_104_dark".into(), BTreeMap::new());
        s.params.insert("custom_layout".into(), other.clone());
        migrate_style(&mut s, &c);
        assert_eq!(
            s.params.get("custom_layout"),
            Some(&other),
            "迁移当前布局时不得清空其他布局的参数桶"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn retired_wasd_gaming_migrates_to_ansi_104_with_params_rekeyed() {
        let dir = temp_dir("wasd_migrate");
        write(
            &dir,
            "ansi_104.layout.json",
            r##"{"schema":1,"kind":"layout","id":"ansi_104","name":"ANSI 104","rows":[{"keys":[{"code":"A","role":"key.input.alpha"}]}]}"##,
        );
        write(
            &dir,
            "curseen_default.style.json",
            r##"{"schema":1,"kind":"style","id":"curseen_default","name":"单色","tokens":{"fill":"#000000FF"}}"##,
        );
        let c = load_catalog(&dir);
        assert!(
            c.layout("wasd_gaming").is_none(),
            "前提：wasd_gaming 必须不在 catalog"
        );
        let mut s = VirtualKeyboardSettings {
            layout: "wasd_gaming".into(),
            style: "curseen_default".into(),
            ..Default::default()
        };
        s.params.insert(
            "wasd_gaming".into(),
            [("defaults.opacity".into(), ParamValue::Float(0.7))]
                .into_iter()
                .collect(),
        );
        assert!(
            migrate_style(&mut s, &c),
            "wasd_gaming 用户必须被迁移，不能静默回退"
        );
        assert_eq!(s.layout, "ansi_104");
        assert_eq!(s.style, "curseen_default");
        assert!(
            s.params
                .get("ansi_104")
                .and_then(|p| p.get("defaults.opacity"))
                .is_some(),
            "窗口参数必须重挂到新布局键下（旧键整体丢弃）"
        );
        assert!(!s.params.contains_key("wasd_gaming"));
        assert!(!migrate_style(&mut s, &c), "迁移必须幂等");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn migration_does_not_write_old_window_fields_into_style() {
        let dir = temp_dir("migrate-window");
        write(
            &dir,
            "ansi_104.layout.json",
            r##"{"schema":1,"kind":"layout","id":"ansi_104","name":"ANSI 104","rows":[{"keys":[{"code":"A"}]}]}"##,
        );
        write(
            &dir,
            "ansi_dual.style.json",
            r##"{"schema":1,"kind":"style","id":"ansi_dual","name":"双色","tokens":{"fill":"#000000FF"}}"##,
        );
        let c = load_catalog(&dir);
        let mut s = VirtualKeyboardSettings {
            layout: "ansi_104_dark".into(),
            key_size: 48,
            opacity: 0.7,
            ..Default::default()
        };
        assert!(migrate_style(&mut s, &c));
        let ov = s
            .style_overrides
            .get("ansi_dual")
            .cloned()
            .unwrap_or_default();
        assert!(!ov.contains_key("defaults.keySize"));
        assert!(!ov.contains_key("defaults.opacity"));
        assert_eq!(s.key_size, 48);
        assert!((s.opacity - 0.7).abs() < 1e-6);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn scale_override_lifts_to_settings_and_is_idempotent() {
        let mut s = VirtualKeyboardSettings {
            style: "a".into(),
            ..Default::default()
        };
        s.style_overrides.insert(
            "a".into(),
            [("tokens.scale".into(), ParamValue::Float(1.4))]
                .into_iter()
                .collect(),
        );
        s.style_overrides.insert(
            "b".into(),
            [("tokens.scale".into(), ParamValue::Float(0.8))]
                .into_iter()
                .collect(),
        );
        assert!(migrate_scale_to_settings(&mut s));
        assert!(
            (s.scale - 1.4).abs() < 1e-6,
            "当前风格的覆盖值优先抬升，得到 {}",
            s.scale
        );
        assert!(
            !s.style_overrides.contains_key("a") && !s.style_overrides.contains_key("b"),
            "所有风格的 tokens.scale 覆盖都要删掉，空表也摘掉"
        );
        assert!(!migrate_scale_to_settings(&mut s), "迁移必须幂等");
    }

    #[test]
    fn scale_value_survives_style_switch() {
        let dir = temp_dir("scale-global");
        write(
            &dir,
            "ansi_104.layout.json",
            r##"{"schema":1,"kind":"layout","id":"ansi_104","name":"ANSI 104","rows":[{"keys":[{"code":"A"}]}]}"##,
        );
        write(
            &dir,
            "s1.style.json",
            r##"{"schema":1,"kind":"style","id":"s1","name":"甲","tokens":{"scale":1.0},"roles":{"key":{"idle":{"fill":"#111111FF"}}}}"##,
        );
        // s2 特意声明一个不同的 tokens.scale：旧逻辑切过来会跟着变成 0.7（bug）。
        write(
            &dir,
            "s2.style.json",
            r##"{"schema":1,"kind":"style","id":"s2","name":"乙","tokens":{"scale":0.7},"roles":{"key":{"idle":{"fill":"#222222FF"}}}}"##,
        );
        let c = load_catalog(&dir);
        let mut s = VirtualKeyboardSettings {
            scale: 1.3,
            ..Default::default()
        };
        let cfg1 = VkConfig::load_with_catalog(&s, &c);
        assert!((cfg1.num(&Bind::Scale) - 1.3).abs() < 1e-6);
        s.style = "s2".into();
        let cfg2 = VkConfig::load_with_catalog(&s, &c);
        assert!(
            (cfg2.num(&Bind::Scale) - 1.3).abs() < 1e-6,
            "切风格后缩放必须保持全局值 1.3，得到 {}（tokens.scale 不再参与）",
            cfg2.num(&Bind::Scale)
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn scale_control_range_is_half_to_four() {
        let (min, max, _, _) = Bind::Scale.preset_range();
        assert!((min - 0.5).abs() < 1e-6, "缩放下限 0.5，实得 {min}");
        assert!((max - 4.0).abs() < 1e-6, "缩放上限 4，实得 {max}");
        assert!(
            accepts(&Bind::Scale, &ParamValue::Float(4.0)),
            "4.0 应在量程内"
        );
        assert!(
            !accepts(&Bind::Scale, &ParamValue::Float(4.1)),
            "超上限应拒绝"
        );
        assert!(
            !accepts(&Bind::Scale, &ParamValue::Float(0.4)),
            "低于下限应拒绝"
        );
    }

    #[test]
    fn press_sink_is_global_and_mouse_stays_flat() {
        // 全局真值：settings.press_sink 是唯一来源，与风格声明/皮肤/换图/侧壁全部无关。
        let make = |sink: f32, scale: f32, style_id: &str| VirtualKeyboardSettings {
            layout: "ansi_104".into(),
            style: style_id.into(),
            press_sink: sink,
            scale,
            ..Default::default()
        };
        // 用最小目录让 load 能构造 VkConfig（风格缺省也能跑）。
        let dir = temp_dir("press-sink-global");
        write(
            &dir,
            "ansi_104.layout.json",
            r##"{"schema":1,"kind":"layout","id":"ansi_104","name":"A","rows":[{"keys":[{"code":"A"}]}]}"##,
        );
        write(
            &dir,
            "plain.style.json",
            r##"{"schema":1,"kind":"style","id":"plain","name":"P","tokens":{"fill":"#111111FF"},"roles":{"key":{"idle":{"fill":"#111111FF"}}}}"##,
        );
        let c = load_catalog(&dir);

        let base = VkConfig::load_with_catalog(&make(3.0, 1.0, "plain"), &c);
        assert!(
            (base.press_sink_for("key") - 3.0).abs() < 1e-6,
            "全局默认 3"
        );
        assert!(base.press_sink_for("mouse").abs() < 1e-6, "鼠标恒 0");
        assert!(base.press_sink_for("mouse.wheel").abs() < 1e-6, "滚轮恒 0");

        // 随整体缩放（scale=2 → 6）。
        let scaled = VkConfig::load_with_catalog(&make(3.0, 2.0, "plain"), &c);
        assert!((scaled.press_sink_for("key") - 6.0).abs() < 1e-6);

        // 面板通过 params.defaults.pressSink 覆盖 → 命中 values，仍全局。
        let mut s = make(3.0, 1.0, "plain");
        s.params.insert(
            "ansi_104".into(),
            [("defaults.pressSink".into(), ParamValue::Float(8.0))]
                .into_iter()
                .collect(),
        );
        let ov = VkConfig::load_with_catalog(&s, &c);
        assert!(
            (ov.press_sink_for("key") - 8.0).abs() < 1e-6,
            "面板覆盖 8 生效"
        );

        // 0 = 关闭下沉。
        assert!(
            VkConfig::load_with_catalog(&make(0.0, 1.0, "plain"), &c)
                .press_sink_for("key")
                .abs()
                < 1e-6
        );

        // 旧 tokens.press_sink 覆盖不再参与渲染（迁移已在 lib.rs 抬升）。
        let mut legacy = make(3.0, 1.0, "plain");
        legacy.style_overrides.insert(
            "plain".into(),
            [("tokens.press_sink".into(), ParamValue::Float(99.0))]
                .into_iter()
                .collect(),
        );
        assert!(
            (VkConfig::load_with_catalog(&legacy, &c).press_sink_for("key") - 3.0).abs() < 1e-6,
            "风格里的旧下沉覆盖不再影响渲染"
        );

        let _ = fs::remove_dir_all(&dir);
    }

    /// 退役皮肤图（tee.png / J_JuShiFu_XJ.png）的覆盖删除（回落风格声明的默认图 kitty_twintri.svg）：
    /// ddnet 旧键搬运与换图一步到位；已迁到 skin-ddnet 的存量键也补换（幂等）。
    #[test]
    fn migrate_skin_style_rename_remaps_retired_images() {
        let mut s = VirtualKeyboardSettings::default();
        s.style_overrides.insert(
            "skin-ddnet".into(),
            [(
                "roles.key.idle.image".into(),
                ParamValue::Str("J_JuShiFu_XJ.png".into()),
            )]
            .into_iter()
            .collect(),
        );
        assert!(super::migrate_skin_style_rename(&mut s));
        assert_eq!(
            s.style_overrides["skin-ddnet"].get("roles.key.idle.image"),
            None,
            "退役图覆盖应删除，回落风格声明的默认图 kitty_twintri.svg"
        );
        assert!(!super::migrate_skin_style_rename(&mut s), "幂等");

        let mut s = VirtualKeyboardSettings {
            style: "ddnet".into(),
            ..Default::default()
        };
        s.style_overrides.insert(
            "ddnet".into(),
            [(
                "roles.key.idle.image".into(),
                ParamValue::Str("tee.png".into()),
            )]
            .into_iter()
            .collect(),
        );
        assert!(super::migrate_skin_style_rename(&mut s));
        assert_eq!(
            s.style_overrides["skin-ddnet"].get("roles.key.idle.image"),
            None,
            "旧键搬运 + 退役图删除一步到位"
        );
    }

    #[test]
    fn migrate_skin_style_rename_moves_style_and_overrides_idempotently() {
        let mut s = VirtualKeyboardSettings {
            style: "ddnet".into(),
            ..Default::default()
        };
        s.style_overrides.insert(
            "ddnet".into(),
            [(
                "roles.key.idle.image".into(),
                ParamValue::Str("custom.png".into()),
            )]
            .into_iter()
            .collect(),
        );
        assert!(super::migrate_skin_style_rename(&mut s));
        assert_eq!(s.style, "skin-ddnet", "风格选择应跟着改名");
        assert!(!s.style_overrides.contains_key("ddnet"), "旧键应搬走");
        assert_eq!(
            s.style_overrides["skin-ddnet"].get("roles.key.idle.image"),
            Some(&ParamValue::Str("custom.png".into())),
            "覆盖内容原样保留（非退役图不动）"
        );
        // 幂等：再次调用零改动。
        assert!(!super::migrate_skin_style_rename(&mut s), "幂等");
        // 目标键已存在时：新键为准，旧键直接摘除（不合并、不覆盖用户已调的新键）。
        let mut s = VirtualKeyboardSettings::default();
        s.style_overrides.insert(
            "ddnet".into(),
            [(
                "roles.key.idle.image".into(),
                ParamValue::Str("old.png".into()),
            )]
            .into_iter()
            .collect(),
        );
        s.style_overrides.insert(
            "skin-ddnet".into(),
            [(
                "roles.key.idle.image".into(),
                ParamValue::Str("new.png".into()),
            )]
            .into_iter()
            .collect(),
        );
        assert!(super::migrate_skin_style_rename(&mut s));
        assert_eq!(
            s.style_overrides["skin-ddnet"].get("roles.key.idle.image"),
            Some(&ParamValue::Str("new.png".into())),
            "目标键已存在时以新键为准"
        );
    }

    #[test]
    fn press_sink_migrates_legacy_style_override_to_settings() {
        let mut s = VirtualKeyboardSettings {
            style: "skin-ddnet".into(),
            ..Default::default()
        };
        s.style_overrides.insert(
            "skin-ddnet".into(),
            [("tokens.press_sink".into(), ParamValue::Float(7.5))]
                .into_iter()
                .collect(),
        );
        assert!(super::migrate_press_sink_to_settings(&mut s));
        assert!(
            (s.press_sink - 7.5).abs() < 1e-6,
            "抬升到 settings.press_sink"
        );
        assert!(
            !s.style_overrides.contains_key("skin-ddnet"),
            "空壳覆盖表已摘除"
        );
        assert!(!super::migrate_press_sink_to_settings(&mut s), "幂等");
    }

    #[test]
    fn old_top_level_color_becomes_style_token_only_when_missing() {
        let dir = temp_dir("migrate-color");
        write(
            &dir,
            "ansi_104.layout.json",
            r##"{"schema":1,"kind":"layout","id":"ansi_104","name":"ANSI 104","rows":[{"keys":[{"code":"A"}]}]}"##,
        );
        write(
            &dir,
            "ansi_dual.style.json",
            r##"{"schema":1,"kind":"style","id":"ansi_dual","name":"双色","tokens":{"fill":"#112233FF"}}"##,
        );
        let c = load_catalog(&dir);
        let mut s = VirtualKeyboardSettings {
            layout: "ansi_104_dark".into(),
            key_color: [9, 8, 7, 0xFF],
            ..Default::default()
        };
        assert!(migrate_style(&mut s, &c));
        let ov = s
            .style_overrides
            .get("ansi_dual")
            .cloned()
            .unwrap_or_default();
        assert!(!ov.contains_key("tokens.fill"), "风格已有 fill 时不许覆盖");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn every_layout_resolves_against_every_style() {
        let dir = temp_dir("all");
        write(
            &dir,
            "board.layout.json",
            r##"{"schema":1,"kind":"layout","id":"board","name":"B","rows":[{"keys":[{"code":"A"},{"code":"CapsLock"}]}]}"##,
        );
        // ★ 测试名说的是「every_layout × every_style」，
        // 原来却只有一个 board 布局，只遍历了风格这一维，名不副实。补第二个
        // 结构不同的布局，形成真笛卡尔积。
        write(
            &dir,
            "board2.layout.json",
            r##"{"schema":1,"kind":"layout","id":"board2","name":"B2","rows":[{"keys":[{"code":"MouseLeft","role":"mouse.button.left"}]}]}"##,
        );
        write(
            &dir,
            "s1.style.json",
            r##"{"schema":1,"kind":"style","id":"s1","name":"S1","tokens":{"fill":"#112233FF","gap":2}}"##,
        );
        write(
            &dir,
            "s2.style.json",
            r##"{"schema":1,"kind":"style","id":"s2","name":"S2","tokens":{"fill":"#445566FF","gap":6}}"##,
        );
        let c = load_catalog(&dir);
        assert!(
            c.layouts.len() >= 2,
            "前提：笛卡尔积至少两个布局（磁盘 + 内置兜底）"
        );
        for layout in &c.layouts {
            for style in &c.styles {
                let s = VirtualKeyboardSettings {
                    layout: layout.id.clone(),
                    style: style.id.clone(),
                    ..Default::default()
                };
                let cfg = VkConfig::load_with_catalog(&s, &c);
                assert_eq!(cfg.composition().style_id, style.id);
                for row in &cfg.layout().rows {
                    for key in &row.keys {
                        let st = cfg.resolve_style(key, StyleState::Idle);
                        assert!(st.radius >= 0.0 && st.depth >= 0.0);
                    }
                }
            }
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn mouse_line_art_keeps_all_style_controls_and_body_border() {
        let dir = temp_dir("mouse-controls");
        write(
            &dir,
            "board.layout.json",
            r##"{"schema":1,"kind":"layout","id":"board","name":"B","outline":true,
              "rows":[{"keys":[{"code":"MouseLeft","text":" ","role":"mouse.button.left","at":[1,1],
              "w":2,"h":2,"poly":[[0,0],[1,0],[1,1],[0,1]]}]}],
              "backdrop":{"x":0,"y":0,"w":4,"h":4,"radius":0,"role":"mouse.body",
              "poly":[[0,0],[1,0],[1,1],[0,1]]},
              "indicator":{"at":[2,2],"size":2,"style":"dot","role":"mouse.body"}}"##,
        );
        write(
            &dir,
            "s.style.json",
            r##"{"schema":1,"kind":"style","id":"s","name":"S",
              "tokens":{"unit":32,"scale":1,"gap":0,"font_size":14,"radius":0,"depth":0,
              "fill":"#000000FF","text":"#FFFFFFFF","border":"#00FFFFFF"},
              "overall":["unit","scale","depth","radius","gap","font_size","fill","text","border"],
              "roles":{
                "mouse":{"idle":{"fill":"#000000FF","text":"#FFFFFFFF","border":"#00FFFFFF"},
                         "pressed":{"fill":"#FF0000FF"}},
                "mouse.body":{"idle":{"fill":"#000000FF","border":"#00FFFFFF"}}
              }}"##,
        );
        let c = load_catalog(&dir);
        let cfg = VkConfig::load_with_catalog(
            &VirtualKeyboardSettings {
                layout: "board".into(),
                style: "s".into(),
                ..Default::default()
            },
            &c,
        );
        let labels: Vec<&str> = cfg.controls().iter().map(|d| d.label.as_str()).collect();
        // 只列渲染上有效的控件：字号/空隙/圆角/键帽色/描边色/按下色都要有。
        for present in ["字号", "键间空隙", "圆角", "键帽色", "描边色"] {
            assert!(labels.contains(&present), "「{present}」应可调：{labels:?}");
        }
        assert!(labels.contains(&"按下色"), "按下高亮不能被过滤：{labels:?}");
        // 线稿鼠标是 poly 异形轮廓、无图例：侧壁厚度与文字色画不出来，不该出现。
        for gone in ["侧壁厚度", "文字色"] {
            assert!(
                !labels.contains(&gone),
                "「{gone}」对鼠标无效，不该出现：{labels:?}"
            );
        }
        let owners: Vec<String> = cfg.controls().iter().map(|d| d.owner.key()).collect();
        assert!(
            owners.iter().any(|o| o == "mouse.body"),
            "机身描边必须有自己的控件，否则改鼠标键描边只有按键变色：{owners:?}"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn orphan_role_overrides_are_cleaned_on_migration() {
        let dir = temp_dir("orphan-overrides");
        write(
            &dir,
            "board.layout.json",
            r##"{"schema":1,"kind":"layout","id":"board","name":"B","rows":[{"keys":[{"code":"A"}]}]}"##,
        );
        write(
            &dir,
            "s.style.json",
            r##"{"schema":1,"kind":"style","id":"s","name":"S","tokens":{"radius":7},"roles":{"key":{"idle":{"fill":"#000000FF"}},"mouse":{"idle":{"fill":"#111111FF"}}}}"##,
        );
        let c = load_catalog(&dir);
        let mut s = VirtualKeyboardSettings {
            layout: "board".into(),
            style: "s".into(),
            ..Default::default()
        };
        s.style_overrides.insert(
            "s".into(),
            [
                ("roles.key.idle.radius".to_string(), ParamValue::Float(9.0)),
                (
                    "roles.mouse.idle.fill".to_string(),
                    ParamValue::Color("#FF0000FF".into()),
                ),
                // 风格已收敛到 key/mouse，这三条叶子覆盖再也调不动，必须清掉
                (
                    "roles.key.input.alpha.idle.radius".to_string(),
                    ParamValue::Float(7.0),
                ),
                (
                    "roles.key.input.digit.idle.radius".to_string(),
                    ParamValue::Float(7.0),
                ),
                (
                    "roles.key.function.idle.radius".to_string(),
                    ParamValue::Float(18.0),
                ),
                ("tokens.radius".to_string(), ParamValue::Float(7.0)),
            ]
            .into_iter()
            .collect(),
        );
        assert!(super::migrate_style(&mut s, &c));
        let ov = &s.style_overrides["s"];
        assert!(
            !ov.contains_key("roles.key.idle.radius"),
            "风格没声明 radius，角色级覆盖应删除，否则压住整体圆角"
        );
        assert!(ov.contains_key("roles.mouse.idle.fill"));
        assert!(ov.contains_key("tokens.radius"));
        assert!(
            !ov.contains_key("roles.key.input.alpha.idle.radius"),
            "孤儿叶子覆盖应删除"
        );
        assert!(
            !ov.contains_key("roles.key.input.digit.idle.radius"),
            "孤儿叶子覆盖应删除"
        );
        assert!(
            !ov.contains_key("roles.key.function.idle.radius"),
            "未声明角色的覆盖应删除"
        );
        // 清理后「整体 · 圆角」用 tokens.radius 当当前值，且不再生成角色圆角控件。
        let cfg = VkConfig::load_with_catalog(&s, &c);
        let overall = cfg
            .controls()
            .iter()
            .find(|d| d.bind == Bind::CornerRadius)
            .expect("整体圆角应可调");
        assert_eq!(overall.default, ParamValue::Float(7.0));
        assert!(
            !cfg.controls()
                .iter()
                .any(|d| matches!(d.bind, Bind::StyleRadius(_))),
            "风格没声明角色圆角，不该生成角色圆角控件"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    /// 回归（审查 BUG-1）：面板写入的九宫格切边覆盖键是
    /// `roles.<role>.idle.slice_left/top/right/bottom`，不是风格 JSON 的
    /// `image_slice`。孤儿清理必须认这四个名字，否则用户拖过的切边每次
    /// 启动都被静默删除（当时实测 `ov={}`，覆盖全清）。
    #[test]
    fn panel_written_slice_overrides_survive_orphan_cleanup() {
        let dir = temp_dir("slice-overrides");
        write(
            &dir,
            "board.layout.json",
            r##"{"schema":1,"kind":"layout","id":"board","name":"B","rows":[{"keys":[{"code":"A"}]}]}"##,
        );
        // 风格声明 image + image_slice → 面板生成皮肤图 + 四行切边
        write(
            &dir,
            "s.style.json",
            r##"{"schema":1,"kind":"style","id":"s","name":"S","roles":{"key":{"idle":{"fill":"#000000FF","image":"key.png","image_slice":[10,10,10,10]}}}}"##,
        );
        let c = load_catalog(&dir);
        let mut s = VirtualKeyboardSettings {
            layout: "board".into(),
            style: "s".into(),
            ..Default::default()
        };
        // 面板「左/上/右/下切边」四个控件的真实写入产物
        s.style_overrides.insert(
            "s".into(),
            [
                (
                    "roles.key.idle.slice_left".to_string(),
                    ParamValue::Float(33.0),
                ),
                (
                    "roles.key.idle.slice_top".to_string(),
                    ParamValue::Float(11.0),
                ),
                (
                    "roles.key.idle.slice_right".to_string(),
                    ParamValue::Float(22.0),
                ),
                (
                    "roles.key.idle.slice_bottom".to_string(),
                    ParamValue::Float(44.0),
                ),
            ]
            .into_iter()
            .collect(),
        );
        super::migrate_style(&mut s, &c);
        let ov = &s.style_overrides["s"];
        for field in ["slice_left", "slice_top", "slice_right", "slice_bottom"] {
            let key = format!("roles.key.idle.{field}");
            assert!(
                ov.contains_key(&key),
                "用户调过的九宫格切边覆盖 {key} 不应被孤儿清理删除，实际 ov={ov:?}"
            );
        }
        // 覆盖值必须真正参与渲染决策：num() 经 resolver 读到用户值 33，
        // 而不是退回风格声明值 10（这才是"覆盖没被删"的端到端证据）。
        let cfg = VkConfig::load_with_catalog(&s, &c);
        assert!(
            (cfg.num(&Bind::StyleSliceLeft("key".into())) - 33.0).abs() < 1e-6,
            "切边覆盖应进入渲染决策，实际={}",
            cfg.num(&Bind::StyleSliceLeft("key".into()))
        );
        let _ = fs::remove_dir_all(&dir);
    }

    /// 回归（审查 BUG-1 衍生项）：风格目录有 PNG 但 JSON 未声明 image
    /// 时，面板仍生成皮肤图下拉（controls_of 条件 `!pngs.is_empty()`）。用户选图
    /// 写入 `roles.key.idle.image` 覆盖，孤儿清理不得因"JSON 没声明"而删除——
    /// 判定须与控件生成条件对齐（style_field_is_live）。
    #[test]
    fn skin_override_survives_when_style_has_png_but_no_image_decl() {
        let dir = temp_dir("skin-orphan");
        write(
            &dir,
            "board.layout.json",
            r##"{"schema":1,"kind":"layout","id":"board","name":"B","rows":[{"keys":[{"code":"A"}]}]}"##,
        );
        // 风格 JSON 只声明 fill，不声明 image / image_slice
        fs::create_dir_all(dir.join("styles").join("plain")).unwrap();
        write(
            &dir,
            "styles/plain.style.json",
            r##"{"schema":1,"kind":"style","id":"plain","name":"P","roles":{"key":{"idle":{"fill":"#000000FF"}}}}"##,
        );
        // 同名文件夹放一张皮肤图 → 面板会生成皮肤图 + 切边控件
        fs::write(dir.join("styles").join("plain").join("key.png"), b"png").unwrap();
        let c = load_catalog(&dir);
        let mut s = VirtualKeyboardSettings {
            layout: "board".into(),
            style: "plain".into(),
            ..Default::default()
        };
        s.style_overrides.insert(
            "plain".into(),
            [
                (
                    "roles.key.idle.image".to_string(),
                    ParamValue::Str("key.png".into()),
                ),
                (
                    "roles.key.idle.slice_left".to_string(),
                    ParamValue::Float(20.0),
                ),
            ]
            .into_iter()
            .collect(),
        );
        super::migrate_style(&mut s, &c);
        let ov = &s.style_overrides["plain"];
        assert_eq!(
            ov.get("roles.key.idle.image"),
            Some(&ParamValue::Str("key.png".into())),
            "目录有皮肤图时选图覆盖必须保留，实际 ov={ov:?}"
        );
        assert!(
            ov.contains_key("roles.key.idle.slice_left"),
            "目录有皮肤图时切边覆盖必须保留，实际 ov={ov:?}"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    /// 回归（审查 BUG-9）：全新配置（style_overrides 空）只调了
    /// 「按下下沉」（面板写 params["defaults.pressSink"]）时，重启的 migrate_style
    /// 因 !already_migrated 重建 params，pressSink 必须走 kept_window 保留，
    /// 不能被当旧键丢弃（原来 is_window_bind 漏了 PressSink）。
    #[test]
    fn panel_press_sink_param_survives_migrate() {
        let dir = temp_dir("sink-param");
        write(
            &dir,
            "board.layout.json",
            r##"{"schema":1,"kind":"layout","id":"board","name":"B","rows":[{"keys":[{"code":"A"}]}]}"##,
        );
        write(
            &dir,
            "s.style.json",
            r##"{"schema":1,"kind":"style","id":"s","name":"S","roles":{"key":{"idle":{"fill":"#000000FF"}}}}"##,
        );
        let c = load_catalog(&dir);
        let mut s = VirtualKeyboardSettings {
            layout: "board".into(),
            style: "s".into(),
            ..Default::default()
        };
        // 面板真实写入：全局设置走 params，style_overrides 保持为空
        s.params.insert(
            "board".into(),
            [("defaults.pressSink".into(), ParamValue::Float(9.0))]
                .into_iter()
                .collect(),
        );
        super::migrate_style(&mut s, &c);
        let saved = s.params.get("board").expect("布局 params 应保留");
        assert_eq!(
            saved.get("defaults.pressSink"),
            Some(&ParamValue::Float(9.0)),
            "按下下沉的面板写入值不能被迁移当旧键丢弃，实际 saved={saved:?}"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    /// 回归（同 BUG-9 通道）：全局「描边粗细」也是窗口项（`migrate_path` 返回 None），
    /// `is_window_bind` 漏了 BorderWidth 时，style_overrides 为空的配置在重启迁移里会把
    /// `params[布局]["defaults.borderWidth"]` 当旧键丢弃 → 用户只调了描边粗细，重启归默认。
    /// 连续迁移两次（每次启动都会跑）后仍必须能通过 `VkConfig::num` 读到面板写入值。
    #[test]
    fn panel_border_width_param_survives_migrate_twice() {
        let dir = temp_dir("border-width-param");
        write(
            &dir,
            "board.layout.json",
            r##"{"schema":1,"kind":"layout","id":"board","name":"B","rows":[{"keys":[{"code":"A"}]}]}"##,
        );
        write(
            &dir,
            "s.style.json",
            r##"{"schema":1,"kind":"style","id":"s","name":"S","roles":{"key":{"idle":{"fill":"#000000FF"}}}}"##,
        );
        let c = load_catalog(&dir);
        let mut s = VirtualKeyboardSettings {
            layout: "board".into(),
            style: "s".into(),
            ..Default::default()
        };
        // 面板真实写入：全局描边走 params，style_overrides 保持为空。
        s.params.insert(
            "board".into(),
            [("defaults.borderWidth".into(), ParamValue::Float(3.5))]
                .into_iter()
                .collect(),
        );
        super::migrate_style(&mut s, &c);
        super::migrate_style(&mut s, &c);
        let cfg = VkConfig::load_with_catalog(&s, &c);
        assert!(
            (cfg.num(&Bind::BorderWidth) - 3.5).abs() < 1e-6,
            "描边粗细的面板写入值不能被迁移当旧键丢弃，实际={}",
            cfg.num(&Bind::BorderWidth)
        );
        let _ = fs::remove_dir_all(&dir);
    }

    /// 回归（用户实测切边重启归零的真凶）：切边控件的 default 必须是
    /// **静态风格声明值**，不能随覆盖追平。否则面板对账只写"与 default 不同"的项，
    /// 覆盖一生效 default 就变成覆盖值 → 下一帧 cur==default → 覆盖被当"回到默认"
    /// 删除 → 重启归 0。此处钉死"插入覆盖后重建控件 default 仍是声明值 0"。
    #[test]
    fn slice_control_default_stays_static_after_override() {
        let dir = temp_dir("slice-default-static");
        write(
            &dir,
            "board.layout.json",
            r##"{"schema":1,"kind":"layout","id":"board","name":"B","rows":[{"keys":[{"code":"A"}]}]}"##,
        );
        // 风格声明 image 但不声明 image_slice（同 ddnet 出厂情况）
        write(
            &dir,
            "s.style.json",
            r##"{"schema":1,"kind":"style","id":"s","name":"S","roles":{"key":{"idle":{"fill":"#000000FF","image":"key.png"}}}}"##,
        );
        let c = load_catalog(&dir);
        let mut s = VirtualKeyboardSettings {
            layout: "board".into(),
            style: "s".into(),
            ..Default::default()
        };
        let def_of = |cfg: &VirtualKeyboardSettings| {
            let v = VkConfig::load_with_catalog(cfg, &c);
            v.controls()
                .iter()
                .find(|d| d.bind == Bind::StyleSliceLeft("key".into()))
                .map(|d| d.default.clone())
        };
        assert_eq!(
            def_of(&s),
            Some(ParamValue::Float(0.0)),
            "未声明切片时 default=0"
        );
        // 用户拖左切边到 20（面板写入的覆盖）
        s.style_overrides.insert(
            "s".into(),
            [(
                "roles.key.idle.slice_left".to_string(),
                ParamValue::Float(20.0),
            )]
            .into_iter()
            .collect(),
        );
        // ★ 覆盖生效后 current 值变成 20，但控件 default 必须仍是 0（静态声明）
        let cfg_with_override = VkConfig::load_with_catalog(&s, &c);
        assert!(
            (cfg_with_override.num(&Bind::StyleSliceLeft("key".into())) - 20.0).abs() < 1e-6,
            "覆盖值应生效（面板显示 20）"
        );
        assert_eq!(
            def_of(&s),
            Some(ParamValue::Float(0.0)),
            "default 必须保持静态声明值 0，不能追平覆盖值 20（否则对账删覆盖）"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    /// 地图风格（声明 `tokens.map_image`）的资产夹具：布局 + 地图风格 + 同名文件夹里
    /// 放一张图（面板两个下拉都列它）。角色含 `key` 与 `mouse`（与官方风格同款：
    /// 鼠标是独立一张卡）。
    fn map_style_fixture(label: &str) -> PathBuf {
        let dir = temp_dir(label);
        write(
            &dir,
            "board.layout.json",
            r##"{"schema":1,"kind":"layout","id":"board","name":"B","rows":[{"keys":[{"code":"A"}]}]}"##,
        );
        fs::create_dir_all(dir.join("styles")).expect("建 styles 目录");
        write(
            &dir,
            "styles/map.style.json",
            r##"{"schema":1,"kind":"style","id":"map","name":"M","tokens":{"map_image":"pic.png","radius":6.0,"press_hue":120.0},"roles":{"key":{"idle":{"fill":"#000000FF","border":"#FFFFFFFF"}},"mouse":{"idle":{"fill":"#000000FF","border":"#FFFFFFFF"},"pressed":{"fill":"#FF0000FF"}}}}"##,
        );
        fs::create_dir_all(dir.join("styles").join("map")).expect("建同名图片目录");
        fs::write(dir.join("styles").join("map").join("pic.png"), b"png").expect("写图片");
        dir
    }

    /// ★ 用户实测修：地图风格里角色级「皮肤图」是**死设置**——地图图接管
    /// 键帽底面，渲染层 map 优先于 skin。用户从「皮肤图」下拉选了张图却"无法正常显示"，
    /// 根因就在这里。存量配置里那条覆盖必须**搬进 `tokens.map_image`**（用户选图的意图
    /// 在地图风格里唯一对应地图图），这样已选的图立刻按地图图生效。
    #[test]
    fn map_style_moves_role_image_override_into_map_image() {
        let dir = map_style_fixture("map-move");
        let c = load_catalog(&dir);
        let mut s = VirtualKeyboardSettings {
            layout: "board".into(),
            style: "map".into(),
            ..Default::default()
        };
        s.style_overrides.insert(
            "map".into(),
            [(
                "roles.key.idle.image".to_string(),
                ParamValue::Str("pic.png".into()),
            )]
            .into_iter()
            .collect(),
        );
        super::migrate_style(&mut s, &c);
        let ov = &s.style_overrides["map"];
        assert_eq!(
            ov.get("tokens.map_image"),
            Some(&ParamValue::Str("pic.png".into())),
            "地图风格里的角色皮肤图覆盖应搬进地图图，实际 ov={ov:?}"
        );
        assert!(
            !ov.contains_key("roles.key.idle.image"),
            "搬完角色级那条应删掉（否则两处都指同一张图），实际 ov={ov:?}"
        );
        // 幂等：再跑一次不产生变化，也不重复搬。
        let before = s.style_overrides.clone();
        super::migrate_style(&mut s, &c);
        assert_eq!(s.style_overrides, before, "迁移应幂等");
        let _ = fs::remove_dir_all(&dir);
    }

    /// ★ 同上：用户**显式**选过地图图时，以用户选择为准，不搬角色皮肤图。
    #[test]
    fn map_style_keeps_explicit_map_image_over_role_image() {
        let dir = map_style_fixture("map-explicit");
        let c = load_catalog(&dir);
        let mut s = VirtualKeyboardSettings {
            layout: "board".into(),
            style: "map".into(),
            ..Default::default()
        };
        s.style_overrides.insert(
            "map".into(),
            [
                (
                    "roles.key.idle.image".to_string(),
                    ParamValue::Str("pic.png".into()),
                ),
                (
                    "tokens.map_image".to_string(),
                    ParamValue::Str("other.png".into()),
                ),
            ]
            .into_iter()
            .collect(),
        );
        super::migrate_style(&mut s, &c);
        let ov = &s.style_overrides["map"];
        assert_eq!(
            ov.get("tokens.map_image"),
            Some(&ParamValue::Str("other.png".into())),
            "用户显式选过的地图图不得被角色皮肤图覆盖，实际 ov={ov:?}"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    /// ★ 面板侧：地图图生效时**不出**角色级「皮肤图」控件（选了也没用），
    /// 地图图关掉（空串 = 无（键帽纯色））后它照常回来。
    #[test]
    fn map_style_hides_role_skin_picker_while_map_on() {
        let dir = map_style_fixture("map-picker");
        let c = load_catalog(&dir);
        let base = VirtualKeyboardSettings {
            layout: "board".into(),
            style: "map".into(),
            ..Default::default()
        };
        let has_picker = |s: &VirtualKeyboardSettings| {
            VkConfig::load_with_catalog(s, &c)
                .controls()
                .iter()
                .any(|d| d.bind == Bind::StyleSkinImage("key".into()))
        };
        assert!(
            !has_picker(&base),
            "地图图生效时不应出现角色级皮肤图下拉（那是死控件）"
        );
        let mut off = base.clone();
        off.style_overrides.insert(
            "map".into(),
            [(
                "tokens.map_image".to_string(),
                ParamValue::Str(String::new()),
            )]
            .into_iter()
            .collect(),
        );
        assert!(has_picker(&off), "地图图关掉后角色级皮肤图下拉应回来");
        let _ = fs::remove_dir_all(&dir);
    }

    /// ★ 用户第 1 条：面板行名改「图片」（原来叫「地图图」——
    /// 实现术语，用户要的是"换这张图"）。行名必须跟着改。
    #[test]
    fn map_style_picture_row_is_labelled_picture() {
        let dir = map_style_fixture("map-label");
        let c = load_catalog(&dir);
        let s = VirtualKeyboardSettings {
            layout: "board".into(),
            style: "map".into(),
            ..Default::default()
        };
        let cfg = VkConfig::load_with_catalog(&s, &c);
        let def = cfg
            .controls()
            .iter()
            .find(|d| d.bind == Bind::MapImage)
            .expect("整体卡应有图片下拉");
        assert_eq!(def.label, "图片", "行名应为「图片」");
        let _ = fs::remove_dir_all(&dir);
    }

    /// ★ 用户第 4/5 条：地图风格下
    /// · 「按键」卡要有**描边色**（画在图之上，是真描边），但**不出按下色**
    /// （按下反馈走色相偏移）；
    /// · 「鼠标」卡要有**键帽色/描边色/按下色**（鼠标不吃地图图，保持矢量），
    /// 与皮肤-ddnet 同款——不能是空卡。
    #[test]
    fn map_style_panel_keeps_border_and_mouse_card() {
        let dir = map_style_fixture("map-panel");
        let c = load_catalog(&dir);
        let s = VirtualKeyboardSettings {
            layout: "board".into(),
            style: "map".into(),
            ..Default::default()
        };
        let cfg = VkConfig::load_with_catalog(&s, &c);
        let labels = |owner: &str| -> Vec<String> {
            cfg.controls()
                .iter()
                .filter(|d| d.owner.key() == owner)
                .map(|d| d.label.clone())
                .collect()
        };
        let key = labels("key");
        assert!(
            key.contains(&"描边色".to_string()),
            "按键卡应有描边色：{key:?}"
        );
        assert!(
            !key.contains(&"按下色".to_string()),
            "地图图接管底面后按下色是死控件（按下走色相偏移）：{key:?}"
        );
        let mouse = labels("mouse");
        // 鼠标组件吃地图图（用户），但**机身**仍是矢量 → 键帽色有效；
        // 描边色画在地图切片之上 → 有效；按下色在位图接管时退场（按下走色相偏移）。
        for want in ["键帽色", "描边色"] {
            assert!(
                mouse.contains(&want.to_string()),
                "鼠标卡应有「{want}」：{mouse:?}"
            );
        }
        assert!(
            !mouse.contains(&"按下色".to_string()),
            "位图接管后按下色是死控件（按下走色相偏移）：{mouse:?}"
        );
        let _ = fs::remove_dir_all(&dir);
    }
}
