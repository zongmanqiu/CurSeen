//! 虚拟键盘配置的旧值迁移：风格改名、`scale` 下沉、`hold` → `highlight`、`press_sink`
//! 全局化等。每个迁移都幂等，重复启动不会重复改写。

use std::collections::BTreeMap;

use crate::core::color::Argb;
use crate::core::config::{ParamValue, VirtualKeyboardSettings};

use crate::modules::virtual_keyboard::registry::VkCatalog;

// 兄弟子模块同属本模块命名空间，glob 互引（未用不告警）。
use super::composed::*;
use super::control::*;

// ─── 2.2 → 2.3 配置迁移 ───

/// 把旧 `params` 控件值里**归风格**的部分迁到 `style_overrides`（缩放除外：
/// 它是全局项，经 [`migrate_scale_to_settings`] 抬升）。返回是否改动了配置。
///
/// 只有目标布局/风格资产确实存在时才改选择，避免把 2.2 的用户切到一个不存在的
/// 风格上。旧 `params` 里的窗口项（键帽大小等）保留在新布局键下。
/// 风格 id 一次性改名：`ddnet` → `skin-ddnet`（面板名「皮肤-ddnet」，
/// 与后续「地图-ddnet」素材包对齐）。只动官方风格 id：`style` 选择与
/// `style_overrides` 的键一起搬；目标键已存在时以新键为准、旧键摘除。
/// 幂等：改名后旧键不复存在，再次调用零改动。
pub fn migrate_skin_style_rename(settings: &mut VirtualKeyboardSettings) -> bool {
    const OLD: &str = "ddnet";
    const NEW: &str = "skin-ddnet";
    /// 二次口径：皮肤-ddnet 只随包 5 件 CC0/CC BY SVG——tee.png（游戏自带
    /// 示例）与用户临时图 J_JuShiFu_XJ.png 退役；风格声明图改为 kitty_twintri.svg（见
    /// skin-ddnet.style.json），引用退役图的旧覆盖直接删除回落声明默认图。
    const RETIRED_IMAGES: [&str; 2] = ["tee.png", "J_JuShiFu_XJ.png"];
    let mut changed = false;
    if settings.style == OLD {
        settings.style = NEW.into();
        changed = true;
    }
    if let Some(ov) = settings.style_overrides.remove(OLD) {
        if !settings.style_overrides.contains_key(NEW) {
            settings.style_overrides.insert(NEW.into(), ov);
        }
        changed = true;
    }
    // 退役皮肤图：**直接删除覆盖**（面板对账判决：改指新默认 kitty_twintri.svg
    // 与风格声明同值，覆盖会被对账当"回到默认"删掉——不如迁移时就删，回落声明默认图；
    // 含 ddnet 旧键一步搬过来的情况；幂等：删过一次后旧图名不复存在，再次调用零改动）。
    if let Some(ov) = settings.style_overrides.get_mut(NEW) {
        let retired: Vec<String> = ov
            .iter()
            .filter(|(k, v)| {
                k.ends_with(".idle.image")
                    && matches!(v, ParamValue::Str(s) if RETIRED_IMAGES.contains(&s.as_str()))
            })
            .map(|(k, _)| k.clone())
            .collect();
        for k in retired {
            ov.remove(&k);
            changed = true;
        }
        // ★ 二次口径上线、 改判：旧实验留下的**全透明描边覆盖**
        // 一次性清掉，回落出厂默认（现为黑色，不再跟随文字色）；此后全透明仍是合法的显式关闭。
        let stale_outline: Vec<String> = ov
            .iter()
            .filter(|(k, v)| {
                k.ends_with(".idle.text_outline")
                    && matches!(v, ParamValue::Str(s) if Argb::parse_hex(s).is_none_or(|c| c.a() == 0))
            })
            .map(|(k, _)| k.clone())
            .collect();
        for k in stale_outline {
            ov.remove(&k);
            changed = true;
        }
    }
    if changed {
        log::info!("虚拟键盘：风格 ddnet 已改名 skin-ddnet（皮肤-ddnet），配置已同步");
    }
    changed
}

pub fn migrate_style(settings: &mut VirtualKeyboardSettings, catalog: &VkCatalog) -> bool {
    let old_layout = settings.layout.clone();
    let old_style = settings.style.clone();
    let target = official_target(&old_layout)
        .filter(|(l, s)| {
            (old_layout != *l || old_style == "curseen_default")
                && catalog
                    .layout(l)
                    .map(|e| e.embedded_style.is_none())
                    .unwrap_or(false)
                && catalog.style(s).is_some()
        })
        .map(|(l, s)| (l.to_string(), s.to_string()));
    let (new_layout, new_style, official) = match target {
        Some((l, s)) => (l, s, true),
        None => (
            old_layout.clone(),
            old_style.clone(),
            official_target(&old_layout).is_some(),
        ),
    };
    let fixed = catalog
        .layout(&new_layout)
        .map(|e| e.embedded_style.is_some())
        .unwrap_or(false);
    let style_key = if fixed {
        new_layout.clone()
    } else {
        new_style.clone()
    };

    let mut overrides: BTreeMap<String, ParamValue> = settings
        .style_overrides
        .get(&style_key)
        .cloned()
        .unwrap_or_default();
    let already_migrated = !overrides.is_empty();
    let mut kept_window = BTreeMap::new();
    let mut dropped = 0usize;

    if !already_migrated {
        if let Some(saved) = settings.params.get(&old_layout) {
            for (id, value) in saved {
                let Some(bind) = Bind::parse(id) else {
                    dropped += 1;
                    continue;
                };
                if let Some(path) = migrate_path(&bind, official) {
                    overrides.insert(path, value.clone());
                } else if is_window_bind(&bind) {
                    kept_window.insert(id.clone(), value.clone());
                } else {
                    dropped += 1;
                }
            }
        }
        // 旧顶层外观字段：只在风格没有显式写该 token 时补覆盖。
        let tokens = style_body_of(catalog, &new_layout, &style_key)
            .map(|b| b.tokens)
            .unwrap_or_default();
        let pressed = style_body_of(catalog, &new_layout, &style_key)
            .and_then(|b| b.states.get("pressed").cloned())
            .unwrap_or_default();
        let d = VirtualKeyboardSettings::default();
        if tokens.fill.is_none() && settings.key_color != d.key_color {
            overrides.insert(
                "tokens.fill".into(),
                ParamValue::Color(hex_of(settings.key_color)),
            );
        }
        if tokens.text.is_none() && settings.text_color != d.text_color {
            overrides.insert(
                "tokens.text".into(),
                ParamValue::Color(hex_of(settings.text_color)),
            );
        }
        if tokens.border.is_none() && settings.border_color != d.border_color {
            overrides.insert(
                "tokens.border".into(),
                ParamValue::Color(hex_of(settings.border_color)),
            );
        }
        if pressed.fill.is_none() && settings.press_color != d.press_color {
            overrides.insert(
                "states.pressed.fill".into(),
                ParamValue::Color(hex_of(settings.press_color)),
            );
        }
        if tokens.gap.is_none() && settings.gap != d.gap {
            overrides.insert("tokens.gap".into(), ParamValue::Float(settings.gap as f32));
        }
        if tokens.font_size.is_none() && settings.font_size != d.font_size {
            overrides.insert(
                "tokens.font_size".into(),
                ParamValue::Float(settings.font_size as f32),
            );
        }
        if tokens.radius.is_none() && settings.corner_radius != d.corner_radius {
            overrides.insert(
                "tokens.radius".into(),
                ParamValue::Float(settings.corner_radius as f32),
            );
        }
    }

    if dropped > 0 {
        log::warn!("虚拟键盘旧配置里有 {dropped} 个无法识别的控件路径，已忽略");
    }

    let mut changed = false;
    if settings.layout != new_layout {
        settings.layout = new_layout.clone();
        changed = true;
    }
    if settings.style != new_style {
        settings.style = new_style.clone();
        changed = true;
    }
    // 无论当前风格是否已迁移，都必须保留**其他布局**的参数桶。过去未迁移分支
    // 从空表重建，会在启动落盘时清掉用户为别的布局保存的全部设置。
    let mut new_params = settings.params.clone();
    if !already_migrated {
        new_params.remove(&old_layout);
        if !kept_window.is_empty() {
            // ★ 只补缺、不覆盖：新布局桶可能已有用户调过的值（面板写的是新布局 id），
            // 整桶替换会把它们悄悄换回旧布局的旧值。
            let bucket = new_params.entry(new_layout.clone()).or_default();
            for (id, value) in kept_window {
                bucket.entry(id).or_insert(value);
            }
        }
    }
    if settings.params != new_params {
        settings.params = new_params;
        changed = true;
    }
    if !overrides.is_empty() && settings.style_overrides.get(&style_key) != Some(&overrides) {
        settings.style_overrides.insert(style_key, overrides);
        changed = true;
    }

    // ★ 地图风格里把**角色级皮肤图覆盖搬进地图图**。
    //
    // 起因（用户实测）：在「地图-ddnet」里从「皮肤图」下拉选了张图，屏幕毫无变化——
    // 地图图接管键帽底面，角色级皮肤图渲染层根本不吃（mod.rs draw 里 map 优先）。
    // 同一文件夹的图同时出现在两个下拉里，用户选了老的那个 → 选了等于没选。
    //
    // 现在角色级皮肤图控件在地图风格里已退场（composed.rs），但**存量配置**里那条
    // 覆盖还在。它表达的意图很清楚：「这张图当键盘的图」——在地图风格里唯一对应
    // 的就是地图图（一张整图被所有键分割）。故：用户没显式选过地图图时，把角色级
    // image 覆盖搬进 `tokens.map_image`，让已选的那张图**立刻按地图图生效**。
    // 幂等：搬完角色级那条不复存在；显式选过地图图的以用户选择为准，不动。
    {
        let mut moved = 0usize;
        for (sid, map) in settings.style_overrides.iter_mut() {
            let Some(body) = catalog.style(sid).map(|e| e.body.clone()) else {
                continue;
            };
            let map_declared = body
                .tokens
                .map_image
                .as_deref()
                .map(str::trim)
                .is_some_and(|s| !s.is_empty());
            if !map_declared {
                continue; // 非地图风格：角色皮肤图照常
            }
            if map.contains_key("tokens.map_image") {
                continue; // 用户显式选过地图图 → 以用户选择为准
            }
            let picked: Option<String> = map
                .iter()
                .filter(|(k, _)| k.ends_with(".idle.image"))
                .filter_map(|(_, v)| v.as_str())
                .map(|s| s.trim().to_string())
                .find(|s| !s.is_empty());
            let Some(picked) = picked else { continue };
            map.insert(
                "tokens.map_image".to_string(),
                ParamValue::Str(picked.clone()),
            );
            let stale: Vec<String> = map
                .keys()
                .filter(|k| k.ends_with(".idle.image"))
                .cloned()
                .collect();
            for k in stale {
                map.remove(&k);
            }
            moved += 1;
            log::info!(
                "虚拟键盘：风格 {sid} 是地图风格，角色级皮肤图覆盖已搬进「地图图」（{picked}）"
            );
        }
        if moved > 0 {
            changed = true;
        }
    }

    // ★ 清理孤儿/未声明字段覆盖：面板只列风格**显式声明**的字段，
    // 所以配置里那些未声明的旧覆盖既没有控件可调，又会压住「整体」的同名值
    // （典型：roles.key.idle.radius 让「整体 · 圆角」拖了没反应）。
    // 按 (角色, 状态, 字段) 三元组逐条核对风格声明；tokens/states 保留。
    // ★ 必须放在上面 `overrides` 写回之后，否则旧副本会把清理结果盖回去。
    let mut orphan = 0usize;
    for (sid, map) in settings.style_overrides.iter_mut() {
        let Some(body) = catalog.style(sid).map(|e| e.body.clone()) else {
            continue; // 未知风格（用户自定义）不碰
        };
        if body.roles.is_empty() {
            continue;
        }
        // ★ 地图风格（声明了 `tokens.map_image`）里，**地图图接管键帽底面**，
        // 角色级皮肤图（每键各一张、整图拉伸）渲染层根本不吃（mod.rs draw 里 map 优先）。
        // 所以角色级 image/切边覆盖在地图图生效时是**死设置**：面板不列它们（composed.rs
        // 同款判定），这里也不该把它们当成"有效覆盖"留着。
        let map_on = match map.get("tokens.map_image").and_then(|v| v.as_str()) {
            // 用户显式选过：空串 = 关闭地图图 → 角色皮肤图照常生效。
            Some(s) => !s.trim().is_empty(),
            None => body
                .tokens
                .map_image
                .as_deref()
                .map(str::trim)
                .is_some_and(|s| !s.is_empty()),
        };
        map.retain(|path, _| {
            if !path.starts_with("roles.") {
                return true;
            }
            // 路径形如 roles.<role>.<state>.<field>。
            let rest = path.strip_prefix("roles.").unwrap_or("");
            let mut parts: Vec<&str> = rest.split('.').collect();
            // 原先两次 `parts.pop().unwrap()` 虽被 len 守卫挡住，但违反
            // 硬禁在别处；这里改为先取出两个末段再截断，零 unwrap 且语义不变。
            let (state, field) = if parts.len() >= 3 {
                let st = parts[parts.len() - 2];
                let f = parts[parts.len() - 1];
                if matches!(st, "idle" | "pressed" | "locked") {
                    parts.truncate(parts.len() - 2);
                    (st, f)
                } else {
                    ("", "")
                }
            } else {
                ("", "")
            };
            let name = parts.join(".");
            // 地图图生效 → 角色级皮肤图/切边一律作废（它们喂不进渲染）。
            if map_on && state == "idle" && is_skin_picker_field(field) {
                orphan += 1;
                return false;
            }
            // 角色必须恰好声明（旧叶子 key.input.alpha 已并入 key），字段也必须有
            // 效——皮肤图/切边按"控件是否真会生成"判定（见 style_field_is_live）。
            let keep = body.roles.contains_key(&name)
                && style_field_is_live(catalog, &body, sid, &name, state, field);
            if !keep {
                orphan += 1;
            }
            keep
        });
    }
    if orphan > 0 {
        log::warn!("虚拟键盘已清理 {orphan} 条失效的角色覆盖（风格未声明的字段/旧角色）");
        changed = true;
    }
    changed
}

/// 缩放全局化：`tokens.scale` 曾按风格存覆盖，切风格缩放跟着变，
/// 与"缩放是全局设置"矛盾。一次性把覆盖抬升进 `settings.scale`（当前风格优先），
/// 然后删掉所有风格的该条覆盖。用户已改过 `settings.scale` 的（非默认值）以它为准，
/// 抬升值只作兜底。返回是否改动了配置；幂等，重跑无覆盖即返回 false。
pub fn migrate_scale_to_settings(settings: &mut VirtualKeyboardSettings) -> bool {
    // 先取当前风格的覆盖值，再退而求其次取任意一条（多风格各存过值时只保一个）。
    let current = settings
        .style_overrides
        .get(&settings.style)
        .and_then(|m| m.get("tokens.scale"))
        .and_then(|v| v.as_f32());
    let mut lifted = current.map(|v| (settings.style.clone(), v));
    let mut removed = 0usize;
    for (sid, map) in settings.style_overrides.iter_mut() {
        if let Some(v) = map.remove("tokens.scale") {
            removed += 1;
            if lifted.is_none() {
                if let Some(f) = v.as_f32() {
                    lifted = Some((sid.clone(), f));
                }
            }
        }
    }
    // 清空了的风格覆盖表顺手摘掉，别留空壳。
    settings.style_overrides.retain(|_, m| !m.is_empty());
    if removed == 0 {
        return false;
    }
    let d = VirtualKeyboardSettings::default();
    match lifted {
        Some((sid, v)) if settings.scale == d.scale => {
            settings.scale = v;
            log::info!("虚拟键盘：风格 {sid} 的缩放覆盖 {v} 已抬升为全局缩放（切风格不再变化）");
        }
        Some((sid, v)) => log::info!(
            "虚拟键盘：风格 {sid} 的缩放覆盖 {v} 已删除；settings.scale={} 优先保留",
            settings.scale
        ),
        None => log::info!("虚拟键盘：清理了 {removed} 条无效缩放覆盖"),
    }
    true
}

/// 按键高亮由「时长」改「开关」：清掉 params 里遗留的 `defaults.hold`。
///
/// 旧值无论多少都按「开」处理——旧口径没有"关闭高亮"语义，`hold=0` 只是松开即灭。
/// 幂等：没有旧键返回 false。
pub fn migrate_hold_to_highlight(settings: &mut VirtualKeyboardSettings) -> bool {
    let mut changed = false;
    for map in settings.params.values_mut() {
        if map.remove("defaults.hold").is_some() {
            changed = true;
        }
    }
    changed
}

/// 按下下沉全局化：`tokens.press_sink` 曾按风格存覆盖，和"下沉是全局
/// 反馈"矛盾。一次性把覆盖抬升进 `settings.press_sink`（当前风格优先），再删掉所有
/// 风格的该条覆盖。用户已改过全局值的（非默认值）以它为准。幂等：无覆盖即返回 false。
pub fn migrate_press_sink_to_settings(settings: &mut VirtualKeyboardSettings) -> bool {
    let current = settings
        .style_overrides
        .get(&settings.style)
        .and_then(|m| m.get("tokens.press_sink"))
        .and_then(|v| v.as_f32());
    let mut lifted = current.map(|v| (settings.style.clone(), v));
    let mut removed = 0usize;
    for (_sid, map) in settings.style_overrides.iter_mut() {
        if let Some(v) = map.remove("tokens.press_sink") {
            removed += 1;
            if lifted.is_none() {
                if let Some(f) = v.as_f32() {
                    lifted = Some((_sid.clone(), f));
                }
            }
        }
    }
    settings.style_overrides.retain(|_, m| !m.is_empty());
    if removed == 0 {
        return false;
    }
    let d = VirtualKeyboardSettings::default();
    match lifted {
        Some((sid, v)) if settings.press_sink == d.press_sink => {
            settings.press_sink = v;
            log::info!("虚拟键盘：风格 {sid} 的下沉覆盖 {v} 已抬升为全局按下下沉");
        }
        Some((sid, v)) => log::info!(
            "虚拟键盘：风格 {sid} 的下沉覆盖 {v} 已删除；全局 press_sink={} 优先保留",
            settings.press_sink
        ),
        None => log::info!("虚拟键盘：清理了 {removed} 条无效下沉覆盖"),
    }
    true
}

pub(crate) fn official_target(id: &str) -> Option<(&'static str, &'static str)> {
    Some(match id {
        "ansi_104" => ("ansi_104", "curseen_default"),
        "ansi_104_dark" => ("ansi_104", "ansi_dual"),
        "ansi_104_kb_double" => ("ansi_104", "kb_double"),
        "ansi_104_kiosk_dark" => ("ansi_104", "kiosk_dark"),
        "ansi_104_vhand_dark" => ("ansi_104", "vhand_dark"),
        "ansi_104_zh_light" => ("ansi_104", "zh_light"),
        "ansi_60" => ("ansi_60", "curseen_default"),
        // ★ 曾写 `("wasd_gaming", …)` 自我映射——但该布局已被
        // `registry::retired_official_stem` 退休、不在 catalog，过滤条件永假，
        // 迁移对 2.2 出厂的 wasd_gaming 用户**永不生效**（compose 回退
        // layouts.first() 且 params 留在旧键下静默失效）。显式并入 ansi_104。
        "wasd_gaming" => ("ansi_104", "curseen_default"),
        _ => return None,
    })
}

pub(crate) fn style_body_of(
    catalog: &VkCatalog,
    layout_id: &str,
    style_id: &str,
) -> Option<crate::modules::virtual_keyboard::asset::StyleBody> {
    if let Some(e) = catalog.layout(layout_id) {
        if let Some(s) = &e.embedded_style {
            return Some(s.clone());
        }
    }
    catalog.style(style_id).map(|s| s.body.clone())
}

/// 列出 `styles/<style_id>/` 同名文件夹里的皮肤图文件名（PNG/SVG，升序；目录缺失 = 空）。
pub(crate) fn list_skin_pngs(style_dir: &std::path::Path, style_id: &str) -> Vec<String> {
    let mut out: Vec<String> = std::fs::read_dir(style_dir.join(style_id))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            let ext = p
                .extension()
                .and_then(|x| x.to_str())
                .map(|x| x.to_ascii_lowercase());
            if matches!(ext.as_deref(), Some("png") | Some("svg")) {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .map(|n| n.to_string())
            } else {
                None
            }
        })
        .collect();
    out.sort();
    out
}

pub(crate) fn is_window_bind(bind: &Bind) -> bool {
    // ★ 按下下沉是全局设置（面板写 params["defaults.pressSink"]，style_path=None），
    // 与透明度/高亮/缩放同通道。 审查 BUG-9：原漏了 PressSink →
    // 全新配置（style_overrides 空）只调下沉时，重启触发 !already_migrated 的
    // params 重建，pressSink 落 dropped 被丢弃、值回默认。补进来走 kept_window 保留。
    // 描边粗细同通道（`migrate_path` 对它返回 None）：只调全局描边、没有 style_overrides
    // 的用户，重启迁移会把 `defaults.borderWidth` 当旧键删掉，值回默认。
    matches!(
        bind,
        Bind::Opacity
            | Bind::Highlight
            | Bind::Scale
            | Bind::HueShift
            | Bind::PressSink
            | Bind::BorderWidth
            | Bind::KeyRadius(_)
    )
}

pub(crate) fn migrate_path(bind: &Bind, official: bool) -> Option<String> {
    let role = |name: &str| -> String {
        if official {
            match name {
                "input" => "key.input".into(),
                "func" => "key.function".into(),
                _ => format!("legacy.{name}"),
            }
        } else {
            format!("legacy.{name}")
        }
    };
    Some(match bind {
        Bind::KeySize => "tokens.unit".into(),
        Bind::Gap => "tokens.gap".into(),
        Bind::FontSize => "tokens.font_size".into(),
        Bind::CornerRadius => "tokens.radius".into(),
        Bind::BaseFill => "tokens.fill".into(),
        Bind::BaseText => "tokens.text".into(),
        Bind::BaseBorder => "tokens.border".into(),
        Bind::BaseSide => "tokens.side".into(),
        Bind::BaseDepth => "tokens.depth".into(),
        Bind::BasePress | Bind::PressFill => "states.pressed.fill".into(),
        Bind::PressText => "states.pressed.text".into(),
        Bind::StyleFill(n) => format!("roles.{}.idle.fill", role(n)),
        Bind::StyleText(n) => format!("roles.{}.idle.text", role(n)),
        Bind::PressHue => "tokens.press_hue".into(),
        Bind::StyleOutline(n) => format!("roles.{}.idle.text_outline", role(n)),
        Bind::StyleBorder(n) => format!("roles.{}.idle.border", role(n)),
        Bind::StylePress(n) => format!("roles.{}.pressed.fill", role(n)),
        Bind::StyleSide(n) => format!("roles.{}.idle.side", role(n)),
        Bind::StyleRadius(n) => format!("roles.{}.idle.radius", role(n)),
        Bind::StyleDepth(n) => format!("roles.{}.idle.depth", role(n)),
        Bind::StyleSkinImage(n) => format!("roles.{}.idle.image", role(n)),
        Bind::StyleSliceLeft(n) => format!("roles.{}.idle.slice_left", role(n)),
        Bind::StyleSliceTop(n) => format!("roles.{}.idle.slice_top", role(n)),
        Bind::StyleSliceRight(n) => format!("roles.{}.idle.slice_right", role(n)),
        Bind::StyleSliceBottom(n) => format!("roles.{}.idle.slice_bottom", role(n)),
        Bind::MapImage => "tokens.map_image".into(),

        Bind::Opacity
        | Bind::Highlight
        | Bind::Scale
        | Bind::BorderWidth
        | Bind::HueShift
        | Bind::PressSink
        | Bind::KeyRadius(_) => return None,
    })
}

pub(crate) fn hex_of(c: [u8; 4]) -> String {
    format!("#{:02X}{:02X}{:02X}{:02X}", c[0], c[1], c[2], c[3])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::config::ParamValue;
    use crate::modules::virtual_keyboard::registry::load_catalog;
    use std::fs;

    fn temp_dir(label: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "curseen-vk-migrate-{}-{label}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("临时目录");
        dir
    }

    /// ★ 旧布局的“窗口类”参数只能补新布局桶的缺口，不得覆盖用户已经存进新桶的值。
    /// 旧实现 `new_params.insert(new_layout, kept_window)` 整桶替换，
    /// 用户在目标布局上调的透明度/缩放会被旧布局的值悄悄盖掉。
    #[test]
    fn kept_window_params_fill_gaps_without_overwriting_the_new_bucket() {
        let dir = temp_dir("kept_window_merge");
        fs::write(
            dir.join("ansi_104.layout.json"),
            r##"{"schema":1,"kind":"layout","id":"ansi_104","name":"ANSI 104","rows":[{"keys":[{"code":"A","role":"key.input.alpha"}]}]}"##,
        )
        .expect("写布局");
        fs::write(
            dir.join("ansi_dual.style.json"),
            r##"{"schema":1,"kind":"style","id":"ansi_dual","name":"双色","tokens":{"fill":"#000000FF"}}"##,
        )
        .expect("写风格");
        let catalog = load_catalog(&dir);
        let mut s = VirtualKeyboardSettings {
            layout: "ansi_104_dark".into(),
            style: "ansi_dual".into(),
            ..Default::default()
        };
        s.params.insert(
            "ansi_104_dark".into(),
            [
                ("defaults.opacity".to_string(), ParamValue::Float(0.5)),
                ("defaults.highlight".to_string(), ParamValue::Bool(false)),
            ]
            .into_iter()
            .collect(),
        );
        s.params.insert(
            "ansi_104".into(),
            [
                ("defaults.opacity".to_string(), ParamValue::Float(0.9)),
                ("defaults.scale".to_string(), ParamValue::Float(1.5)),
            ]
            .into_iter()
            .collect(),
        );

        assert!(migrate_style(&mut s, &catalog));
        let bucket = s.params.get("ansi_104").expect("新布局桶应存在");
        assert_eq!(
            bucket.get("defaults.opacity"),
            Some(&ParamValue::Float(0.9)),
            "新桶已有值不得被旧布局覆盖"
        );
        assert_eq!(
            bucket.get("defaults.scale"),
            Some(&ParamValue::Float(1.5)),
            "新桶独有值必须保留"
        );
        assert_eq!(
            bucket.get("defaults.highlight"),
            Some(&ParamValue::Bool(false)),
            "新桶缺的窗口项应由旧布局补入"
        );
        assert!(
            !s.params.contains_key("ansi_104_dark"),
            "旧布局桶迁移后应移除"
        );
        let _ = fs::remove_dir_all(&dir);
    }
}
