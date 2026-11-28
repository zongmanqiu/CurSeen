//! 旧版单文件方案 → v2 自包含 bundle 的只读转换。
//!
//! 旧文件把几何、命名样式、逐键覆盖、控件声明装在一个 JSON 里。这里不再让旧格式
//! 进入运行时：转换成一个 `keyboard` bundle 后，和新资产走同一条渲染/风格路径。
//!
//! ★ 只转换**已经存在的语义**，不复活旧代码里被静默忽略的字段（驼峰 `stateStyles`
//!   仍按旧行为不读）。

use std::collections::BTreeMap;

use serde::Deserialize;

use super::asset::{
    AssetError, KeyDoc, KeyboardDoc, LayoutBody, RoleStyleDoc, RowDoc, StyleBody, StylePaintDoc,
    StyleTokensDoc,
};
use super::layout::{self, code_to_name};

/// 旧文件里一行的最小 DTO。
#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
struct LegacyRow {
    keys: Vec<LegacyKey>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
struct LegacyKey {
    code: String,
    text: Option<String>,
    #[serde(alias = "shiftText")]
    shift_text: Option<String>,
    w: Option<f32>,
    h: Option<f32>,
    pad: Option<f32>,
    caps: Option<bool>,
    style: Option<String>,
    radius: Option<f32>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
struct LegacyDefaults {
    font_size: Option<u32>,
    opacity: Option<f32>,
    corner_radius: Option<f32>,
    scale: Option<f32>,
    key_size: Option<u32>,
    gap: Option<u32>,
    hold: Option<f32>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
struct LegacyStyle {
    label: Option<String>,
    fill: Option<String>,
    text: Option<String>,
    border: Option<String>,
    press: Option<String>,
    radius: Option<f32>,
    side: Option<String>,
    depth: Option<f32>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
struct LegacyStateStyle {
    fill: Option<String>,
    text: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
struct LegacyKeyOverride {
    text: Option<String>,
    #[serde(alias = "shiftText")]
    shift_text: Option<String>,
    style: Option<String>,
    radius: Option<f32>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
struct LegacyJson {
    name: Option<String>,
    #[serde(alias = "baseLayout")]
    base_layout: Option<String>,
    rows: Vec<LegacyRow>,
    defaults: LegacyDefaults,
    styles: BTreeMap<String, LegacyStyle>,
    state_styles: BTreeMap<String, LegacyStateStyle>,
    keys: BTreeMap<String, LegacyKeyOverride>,
}

/// 把一份旧方案转成 bundle。
///
/// `base_layouts` 提供 `base_layout` 指向的几何；旧样式方案自身没有 `rows`。
/// 两遍转换的顺序由 registry 负责：先旧布局，再旧样式方案。
pub fn convert_legacy(
    text: &str,
    id_hint: &str,
    origin: &str,
    base_layouts: &BTreeMap<String, LayoutBody>,
) -> Result<KeyboardDoc, AssetError> {
    let old: LegacyJson = serde_json::from_str(text).map_err(|e| AssetError::Parse {
        origin: origin.to_string(),
        message: e.to_string(),
    })?;

    let body = if old.rows.is_empty() {
        let base_id = old.base_layout.as_deref().unwrap_or("");
        let base = base_layouts
            .get(base_id)
            .ok_or_else(|| AssetError::Invalid {
                origin: origin.to_string(),
                message: format!("旧样式方案没有 rows，也找不到 base_layout `{base_id}` 的几何"),
            })?;
        apply_overrides_to_body(base, &old)?
    } else {
        rows_to_body(&old, origin)?
    };

    let style = style_body(&old);
    Ok(KeyboardDoc {
        schema: 1,
        kind: super::asset::AssetKind::Keyboard,
        id: id_hint.to_string(),
        name: old.name.clone().unwrap_or_else(|| id_hint.to_string()),
        layout: body,
        style,
    })
}

fn rows_to_body(old: &LegacyJson, origin: &str) -> Result<LayoutBody, AssetError> {
    let mut rows = Vec::with_capacity(old.rows.len());
    for (ri, row) in old.rows.iter().enumerate() {
        let mut keys = Vec::with_capacity(row.keys.len());
        for (ki, key) in row.keys.iter().enumerate() {
            let code = layout::parse_code(&key.code).ok_or_else(|| AssetError::Invalid {
                origin: origin.to_string(),
                message: format!(
                    "第 {} 行第 {} 个键的 code `{}` 无法解析",
                    ri + 1,
                    ki + 1,
                    key.code
                ),
            })?;
            let key_name = code_to_name(code);
            let ov = old.keys.get(key_name);
            keys.push(KeyDoc {
                id: Some(key_name.to_string()),
                code: key.code.clone(),
                text: ov.and_then(|o| o.text.clone()).or_else(|| key.text.clone()),
                shift_text: ov
                    .and_then(|o| o.shift_text.clone())
                    .or_else(|| key.shift_text.clone()),
                caps: key.caps.unwrap_or(false),
                w: key.w.unwrap_or(1.0),
                h: key.h.unwrap_or(1.0),
                pad: key.pad.unwrap_or(0.0),
                role: ov
                    .and_then(|o| o.style.clone())
                    .or_else(|| key.style.clone())
                    .map(|s| role_name(&s)),
                radius: ov.and_then(|o| o.radius).or(key.radius),
                // 旧格式没有绝对定位：转换后一律按行流式排布。
                at: None,
                // 旧格式没有多边形轮廓 / 路径 / 斜体：一律走矩形 + 正体。
                poly: None,
                path: None,
                italic: None,
            });
        }
        rows.push(RowDoc { keys });
    }
    Ok(LayoutBody {
        rows,
        backdrop: None,
        widgets: Vec::new(),
        indicator: None,
        outline: false,
    })
}

fn apply_overrides_to_body(base: &LayoutBody, old: &LegacyJson) -> Result<LayoutBody, AssetError> {
    let mut body = base.clone();
    for row in &mut body.rows {
        for key in &mut row.keys {
            let key_name = key
                .id
                .clone()
                .unwrap_or_else(|| code_to_name_from_str(&key.code));
            if let Some(ov) = old.keys.get(&key_name) {
                if ov.text.is_some() {
                    key.text = ov.text.clone();
                }
                if ov.shift_text.is_some() {
                    key.shift_text = ov.shift_text.clone();
                }
                if let Some(style) = &ov.style {
                    key.role = Some(role_name(style));
                }
                if ov.radius.is_some() {
                    key.radius = ov.radius;
                }
            }
        }
    }
    Ok(body)
}

fn code_to_name_from_str(code: &str) -> String {
    layout::parse_code(code)
        .map(|c| code_to_name(c).to_string())
        .unwrap_or_else(|| code.to_string())
}

fn role_name(style: &str) -> String {
    // 旧样式名是作者内部命名；统一放进 legacy 命名空间，避免和新角色冲突。
    format!("legacy.{style}")
}

fn style_body(old: &LegacyJson) -> StyleBody {
    let mut roles = BTreeMap::new();
    for (name, style) in &old.styles {
        let idle = StylePaintDoc {
            fill: style.fill.clone(),
            text: style.text.clone(),
            border: style.border.clone(),
            side: style.side.clone(),
            radius: style.radius,
            depth: style.depth,
            image: None,
            image_slice: None,
            ..StylePaintDoc::default()
        };
        let pressed = style.press.as_ref().map(|fill| StylePaintDoc {
            fill: Some(fill.clone()),
            ..StylePaintDoc::default()
        });
        roles.insert(
            role_name(name),
            RoleStyleDoc {
                idle: Some(idle),
                pressed,
                locked: None,
            },
        );
    }

    let mut states = BTreeMap::new();
    for (state, st) in &old.state_styles {
        if state != "pressed" {
            log::warn!("旧虚拟键盘方案含未知状态 `{state}`，转换时忽略");
            continue;
        }
        states.insert(
            state.clone(),
            StylePaintDoc {
                fill: st.fill.clone(),
                text: st.text.clone(),
                ..StylePaintDoc::default()
            },
        );
    }
    // 旧方案没有 `state_styles.pressed` 时，按下色来自面板全局配置（出厂蓝）。
    // 转换后是自包含 bundle，不再有面板全局配置可回落，必须把出厂值写进风格。
    states
        .entry("pressed".to_string())
        .or_insert_with(|| StylePaintDoc {
            fill: Some("#0000FFBF".into()),
            ..StylePaintDoc::default()
        });

    if old.defaults.opacity.is_some() || old.defaults.scale.is_some() || old.defaults.hold.is_some()
    {
        // ★ `keySize` 不再随窗口参数丢弃——2.3.0 起键帽基准就是风格
        //   `tokens.unit`，旧方案的自定义键帽大小必须随 bundle 走，否则升级后
        //   回退全局出厂 32。`scale` 是真全局（migrate_scale_to_settings 会把风格
        //   里的 tokens.scale 抬升掉，写进 bundle 反而活不过下一次启动）；
        //   `opacity`/`hold` 也各有现行全局归属，均不入风格。
        log::warn!("旧虚拟键盘方案的窗口参数（opacity/scale/hold）不进入风格，已按全局口径处理");
    }

    StyleBody {
        tokens: StyleTokensDoc {
            unit: old.defaults.key_size.map(|v| v as f32),
            scale: None,
            fill: Some("#000000BF".into()),
            text: Some("#FFFF00FF".into()),
            border: Some("#00FFFFBF".into()),
            side: Some("#00000000".into()),
            radius: Some(old.defaults.corner_radius.unwrap_or(0.0)),
            gap: Some(old.defaults.gap.unwrap_or(0) as f32),
            font_size: Some(old.defaults.font_size.unwrap_or(14) as f32),
            depth: Some(0.0),
            press_sink: None,
            press_hue: None,
            map_image: None,
        },
        overall: None,
        roles,
        states,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::color::Argb;
    use crate::modules::virtual_keyboard::style::{StyleOverrides, StyleResolver, StyleState};

    const BASE: &str =
        include_str!("../../../tests/fixtures/virtual_keyboards_legacy/ansi_104.json");
    const DARK: &str =
        include_str!("../../../tests/fixtures/virtual_keyboards_legacy/ansi_104_dark.json");

    fn base_map() -> BTreeMap<String, LayoutBody> {
        let base = convert_legacy(BASE, "ansi_104", "fixture/ansi_104.json", &BTreeMap::new())
            .expect("旧 ANSI104 应能转换");
        let mut map = BTreeMap::new();
        map.insert("ansi_104".to_string(), base.layout);
        map
    }

    #[test]
    fn legacy_ansi_dual_becomes_fixed_bundle() {
        let base = base_map();
        let doc = convert_legacy(DARK, "ansi_104_dark", "fixture/ansi_104_dark.json", &base)
            .expect("旧双色方案应能转换");
        let count: usize = doc.layout.rows.iter().map(|r| r.keys.len()).sum();
        assert!(count >= 100, "104 布局键数应保留，实际 {count}");
        let esc = doc
            .layout
            .rows
            .iter()
            .flat_map(|r| &r.keys)
            .find(|k| k.code == "Esc")
            .expect("应有 Esc");
        assert_eq!(esc.role.as_deref(), Some("legacy.func"));
        let style = doc.style;
        assert!(style.roles.contains_key("legacy.input"));
        assert!(style.roles.contains_key("legacy.func"));
        let r = StyleResolver::from_body(&style, &StyleOverrides::new());
        assert_eq!(
            r.resolve("legacy.input", StyleState::Idle).fill,
            Argb::parse_hex("#000000BF").expect("色值")
        );
        assert_eq!(
            r.resolve("legacy.func", StyleState::Idle).fill,
            Argb::parse_hex("#004040BF").expect("色值")
        );
        assert_eq!(
            r.resolve("legacy.input", StyleState::Pressed).fill,
            Argb::parse_hex("#0000FFBF").expect("色值")
        );
    }

    #[test]
    fn legacy_custom_rows_and_keys_survive() {
        let text = r##"{
          "name": "Custom",
          "rows": [
            {"keys":[
              {"code":"MouseLeft","text":"LMB","w":1.5,"pad":0.5,"style":"m","radius":4.0}
            ]}
          ],
          "styles": {"m": {"fill":"#112233FF","press":"#445566FF"}},
          "keys": {"MouseLeft": {"text":"LMB2","radius":6.0}}
        }"##;
        let doc = convert_legacy(text, "custom", "fixture/custom.json", &BTreeMap::new())
            .expect("自定义旧方案应能转换");
        let key = &doc.layout.rows[0].keys[0];
        assert_eq!(key.code, "MouseLeft");
        assert_eq!(key.role.as_deref(), Some("legacy.m"));
        assert_eq!(key.text.as_deref(), Some("LMB2"));
        assert_eq!(key.radius, Some(6.0));
        assert_eq!(key.w, 1.5);
        assert_eq!(key.pad, 0.5);
    }

    #[test]
    fn legacy_style_only_without_base_fails_loudly() {
        let text = r##"{
          "name": "StyleOnly",
          "baseLayout": "missing",
          "styles": {"a": {"fill":"#FF0000"}},
          "keys": {"Esc": {"style":"a"}}
        }"##;
        let err = convert_legacy(
            text,
            "style_only",
            "fixture/style_only.json",
            &BTreeMap::new(),
        )
        .expect_err("没有 base 必须报错");
        assert!(err.to_string().contains("missing"), "{err}");
    }

    #[test]
    fn legacy_bad_json_reports_path() {
        let err = convert_legacy("{", "bad", "fixture/bad.json", &BTreeMap::new())
            .expect_err("坏 JSON 必须报错");
        assert!(err.to_string().contains("fixture/bad.json"), "{err}");
    }
}
