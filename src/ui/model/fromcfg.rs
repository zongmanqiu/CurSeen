use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use crate::core::config::{
    Config, KeyboardPetSettings, FULLSCREEN_ZOOM_MAX, FULLSCREEN_ZOOM_MIN, NOTE_ALPHA_MAX,
    NOTE_ALPHA_MIN, NOTE_FONT_MAX, NOTE_FONT_MIN, PIP_PANEL_MAX, PIP_PANEL_MIN, PIP_ZOOM_MAX,
    PIP_ZOOM_MIN, TIMER_DURATION_MAX, TIMER_DURATION_MIN, TIMER_FONT_MAX, TIMER_FONT_MIN,
    TIMER_OFFSET_MAX, TIMER_OFFSET_MIN,
};
use crate::modules::keyboard_pet::normalized_emote_scale;

// 兄弟子模块同属本模块命名空间，glob 互引（未用不告警）。
use super::helpers::*;
use super::*;

/// 气泡颜色字符串 → `Color`：坏色串回落固定内建默认。
///
/// 不在每帧绘制时刷 WARN（坏值是用户手改配置的一次性输入），也不在这里改写
/// 配置：读侧兜底、写侧对账时才修（见 `apply_to` 的气泡颜色段）。
fn bubble_color_or_default(raw: &str, fallback: &str) -> Color {
    if crate::core::color::Argb::parse_hex(raw).is_some() {
        hex_to_color(raw)
    } else {
        hex_to_color(fallback)
    }
}

/// 桌布颜色字符串 → `Color`：坏色串回落渲染端同一出厂色。
///
/// 不能复用 `hex_to_color` 的纯黑兜底：打开面板后 `apply_to` 会把纯黑写回配置，
/// 让原本柔和半透明的桌布突然变成不透明黑块（见 `deskmat_color_of`）。
fn deskmat_color_or_default(raw: &str) -> Color {
    if crate::core::color::Argb::parse_hex(raw).is_some() {
        hex_to_color(raw)
    } else {
        hex_to_color(crate::core::config::KEYBOARD_PET_DESKMAT_FILL_DEFAULT)
    }
}

impl PanelModel {
    /// 重扫脚本目录并把卡片表换掉（的「刷新」按钮入口，由目录监听触发）。
    ///
    /// 与 [`build_lua_cards`] 是同一份构建 ⇒ "刷新出来的"与"重开面板看到的"必然一致。
    /// **只换列表**：配置与正在运行的实例一个都不碰；新脚本按 `cfg` 现值初始化卡片。
    /// 返回条目数（包卡也算）。
    pub fn reload_lua_cards(&self, cfg: &Config, dir: &std::path::Path) -> usize {
        let fresh = build_lua_cards(cfg, dir);
        let n = fresh.len();
        // ★ 同 id 且"形状没变"的卡片**复用旧实例**（审查修）：设置页那列脚本开关
        // 镜像行是**面板打开时**绑的旧卡片 `toggle` 信号。整表替换会让那些行绑在
        // **孤儿信号**上——拨了开关看着有反应，`apply_to` 却读不到它，配置没人写。
        // 复用之后旧句柄仍指向当前卡片，镜像行照常生效。
        // 形状变了（schema 加参数 / 改名 / 换角色 / 包的子项变了）就不复用：那类改动
        // 本来就要重建参数格，宁可视作"这张卡需要重开面板"。
        let old = self.lua_ext_cards.get();
        let merged: Vec<LuaExtCard> = fresh
            .into_iter()
            .map(|new| match old.iter().find(|o| same_card_shape(o, &new)) {
                Some(o) => o.clone(),
                None => new,
            })
            .collect();
        self.lua_ext_cards.set(merged);
        n
    }

    /// 目录监听用：重扫所有**从 `assets/` 扫出来**的列表，并尽量保住当前选中项。
    ///
    /// 覆盖：拖尾 / 悬浮标 / 点击效果 / 点击声音 / 键音脚本 / 虚拟键盘方案。
    /// 脚本卡由 [`Self::reload_lua_cards`] 单独换（它有自己的"形状没变就复用"规则）。
    ///
    /// ★ 选中项按 **id** 重新定位，不按下标：新增文件可能插到旧项前面，按下标会
    /// 悄悄把用户选中的效果换掉。被删掉的项：拖尾/悬浮标沿用 `index_of_or_keep`
    /// （下拉里标「脚本缺失」），点击效果/声音回「关闭」，键音回第一项。
    pub fn reload_asset_lists(&mut self, cfg: &Config) {
        let trail_id = self.catalog.id_at(self.trail_effect.get());
        self.catalog.refresh();
        self.trail_effect
            .set(self.catalog.index_of_or_keep(&trail_id));

        let hover_id = self.hover_catalog.id_at(self.hover_type.get());
        self.hover_catalog.refresh();
        self.hover_type
            .set(self.hover_catalog.index_of_or_keep(&hover_id));

        let ripple_ids: Vec<String> = self
            .ripple
            .iter()
            .map(|k| {
                let combo = k.combo.get();
                if combo == 0 {
                    String::new()
                } else {
                    self.clickfx_catalog.id_at(combo - 1)
                }
            })
            .collect();
        self.clickfx_catalog.refresh();
        let mut ripple_choices = vec!["关闭".to_string()];
        ripple_choices.extend(self.clickfx_catalog.display_names());
        self.ripple_choices.set(ripple_choices);
        for (k, id) in self.ripple.iter().zip(ripple_ids) {
            if id.is_empty() {
                k.combo.set(0);
                continue;
            }
            let idx = self.clickfx_catalog.index_of(&id);
            let kept = self.clickfx_catalog.id_at(idx) == id;
            k.combo.set(if kept { idx + 1 } else { 0 });
        }

        let sound_ids: Vec<String> = self
            .sound
            .iter()
            .map(|k| {
                let combo = k.combo.get();
                if combo == 0 {
                    String::new()
                } else {
                    self.sound_catalog.id_at(combo - 1)
                }
            })
            .collect();
        self.sound_catalog.refresh();
        let mut sound_choices = vec!["关闭".to_string()];
        sound_choices.extend(self.sound_catalog.display_names());
        self.sound_choices.set(sound_choices);
        for (k, id) in self.sound.iter().zip(sound_ids) {
            if id.is_empty() {
                k.combo.set(0);
                continue;
            }
            let idx = self.sound_catalog.index_of(&id);
            let kept = self.sound_catalog.id_at(idx) == id;
            k.combo.set(if kept { idx + 1 } else { 0 });
        }

        let ks_id = self.ksound_catalog.id_at(self.ksound_script.get());
        self.ksound_catalog.refresh();
        let ks_idx = self.ksound_catalog.index_of(&ks_id);
        self.ksound_script
            .set(if self.ksound_catalog.id_at(ks_idx) == ks_id {
                ks_idx
            } else {
                0
            });

        let old_vk = self
            .vk_schemes
            .get(self.vk_layout.get())
            .map(|e| e.id.clone());
        let schemes = crate::modules::virtual_keyboard::vk_config::scheme_list();
        let vk_idx = old_vk
            .and_then(|id| schemes.iter().position(|e| e.id == id))
            .unwrap_or(0);
        self.vk_schemes = schemes;
        self.vk_scheme_names
            .set(self.vk_schemes.iter().map(|e| e.label.clone()).collect());
        self.vk_layout.set(vk_idx);

        let old_style = self
            .vk_styles
            .get(self.vk_style.get())
            .map(|e| e.id.clone());
        let styles = crate::modules::virtual_keyboard::vk_config::style_list();
        let style_idx = old_style
            .and_then(|id| styles.iter().position(|e| e.id == id))
            .unwrap_or(0);
        self.vk_styles = styles;
        self.vk_style_names
            .set(self.vk_styles.iter().map(|e| e.label.clone()).collect());
        self.vk_style.set(style_idx);
        self.vk_fixed_layouts = Self::fixed_layouts_for(&self.vk_schemes);
        self.vk_style_fixed
            .set(self.vk_fixed_layouts.get(vk_idx).copied().unwrap_or(false));
        self.vk_asset_errors.set(Self::vk_asset_error_text());
        let style_id = self
            .vk_styles
            .get(style_idx)
            .map(|e| e.id.clone())
            .unwrap_or_else(|| "curseen_default".into());
        self.vk_controls
            .set(Self::vk_controls_for(&self.vk_schemes, &style_id, cfg));
        self.vk_style_built.set(style_idx);

        // 键盘桌宠五类资产（形象 / 行为 / 武器 / 表情 / 粒子）：选项就是各自目录里的
        // 文件名，目录监听触发重扫后按 **id** 重新定位选中项——新增文件插到旧项前面
        // 时按下标会悄悄换掉用户的选择。配置里的 id 以 `cfg` 为准（面板未提交时也能
        // 跟着磁盘走），空 id（老配置未迁移）落到第一项。
        let skin_ids = keyboard_pet_choices_with_missing(
            KeyboardPetAssetKind::Skin,
            &cfg.keyboard_pet.skin,
        );
        let skin_labels = keyboard_pet_choice_labels(KeyboardPetAssetKind::Skin, &skin_ids);
        let skin_idx = keyboard_pet_index_in(&skin_ids, &cfg.keyboard_pet.skin);
        let behavior_ids = keyboard_pet_choices_with_missing(
            KeyboardPetAssetKind::Behavior,
            &cfg.keyboard_pet.behavior,
        );
        let behavior_labels =
            keyboard_pet_choice_labels(KeyboardPetAssetKind::Behavior, &behavior_ids);
        let weapon_ids = keyboard_pet_choices_with_missing(
            KeyboardPetAssetKind::Weapon,
            &cfg.keyboard_pet.weapon_sheet,
        );
        let weapon_labels = keyboard_pet_choice_labels(KeyboardPetAssetKind::Weapon, &weapon_ids);
        let emote_ids = keyboard_pet_choices_with_missing(
            KeyboardPetAssetKind::Emote,
            &cfg.keyboard_pet.emote_sheet,
        );
        let emote_labels = keyboard_pet_choice_labels(KeyboardPetAssetKind::Emote, &emote_ids);
        let particle_ids = keyboard_pet_choices_with_missing(
            KeyboardPetAssetKind::Particle,
            &cfg.keyboard_pet.particle_sheet,
        );
        let particle_labels =
            keyboard_pet_choice_labels(KeyboardPetAssetKind::Particle, &particle_ids);
        self.keyboard_pet_skin_names.set(skin_ids);
        self.keyboard_pet_skin_labels.set(skin_labels);
        self.keyboard_pet_skin.set(skin_idx);

        for (ids, labels, names, lab, idx, id) in [
            (
                behavior_ids,
                behavior_labels,
                &self.keyboard_pet_behavior_names,
                &self.keyboard_pet_behavior_labels,
                &self.keyboard_pet_behavior,
                cfg.keyboard_pet.behavior.as_str(),
            ),
            (
                weapon_ids,
                weapon_labels,
                &self.keyboard_pet_weapon_sheet_names,
                &self.keyboard_pet_weapon_sheet_labels,
                &self.keyboard_pet_weapon_sheet,
                cfg.keyboard_pet.weapon_sheet.as_str(),
            ),
            (
                emote_ids,
                emote_labels,
                &self.keyboard_pet_emote_sheet_names,
                &self.keyboard_pet_emote_sheet_labels,
                &self.keyboard_pet_emote_sheet,
                cfg.keyboard_pet.emote_sheet.as_str(),
            ),
            (
                particle_ids,
                particle_labels,
                &self.keyboard_pet_particle_sheet_names,
                &self.keyboard_pet_particle_sheet_labels,
                &self.keyboard_pet_particle_sheet,
                cfg.keyboard_pet.particle_sheet.as_str(),
            ),
        ] {
            let choice_idx = keyboard_pet_index_in(&ids, id);
            names.set(ids);
            lab.set(labels);
            idx.set(choice_idx);
        }
    }

    /// 用当前配置初始化全部信号。
    pub fn from_config(cfg: &Config) -> Self {
        let t = &cfg.trail;
        let k = &cfg.key_display;
        let d = &cfg.drawing;
        let g = &cfg.global;
        let p = &cfg.magnifier_pip;
        let f = &cfg.magnifier_fullscreen;

        let catalog = EffectCatalog::new();
        // 悬浮标脚本目录扫描（与拖尾特效同一套机制；png 也是真脚本，绘制走 ctx:image）。
        let hover_catalog = EffectCatalog::with_dir(crate::core::paths::hoverdot_dir());
        // 击键音效脚本目录扫描（`assets/lua` 里 `role="keysound"`；面板每次打开重建
        // PanelModel → 自动重扫，往 assets/lua 丢新 keysound 脚本下次开面板即可选到）。
        let ksound_catalog = KeysoundCatalog::from_lua();
        // 当前脚本的参数单元：schema 声明 + 配置里该脚本已存的值（缺键用 schema 默认）。
        let ks_cells: Vec<EffectParamCell> = {
            let ks = &cfg.key_sound;
            let stored = ks.params.get(&ks.script).cloned().unwrap_or_default();
            ks_build_cells(&ksound_catalog, &ks.script, &stored)
        };
        // 点击效果效果目录扫描（与悬浮标同套机制，独立目录 assets/lua/ClickFx）。
        let clickfx_catalog = EffectCatalog::with_dir(crate::core::paths::clickfx_dir());
        // 点击声音目录扫描（assets/Sounds 下的 .wav；用户丢新文件即可扩展）。
        let sound_catalog = SoundCatalog::new();
        // 自动清理：天数 → 下标（不在表里的历史值一律回「永不」，不猜）。
        let temp_cleanup_idx = TEMP_CLEANUP_DAYS
            .iter()
            .position(|d| *d == cfg.general.temp_cleanup_days)
            .unwrap_or(0);
        // 打开面板时所在的那一页（主窗口状态记忆）。★ 页 id 优先：下标会随页序重排漂移
        // （从 8 页重排成 7 页），按名字读才稳；老配置没有 id，走 `legacy_page_index`
        // 把老下标翻成新下标。越界兜底到第一页，导航不失明。
        let initial_page = cfg
            .ui
            .panel_page_id
            .as_deref()
            .and_then(crate::ui::nav::page_index)
            .unwrap_or_else(|| crate::ui::nav::legacy_page_index(cfg.ui.panel_page));
        // 卡片展开态：`CARD_IDS` 全量播种，值 = 配置里记的（没有就取出厂默认）。
        // ★ 逐项调 `signal()` 造独立句柄——写成 `[signal(v); N]` 就成了同一个信号。
        let card_expanded: BTreeMap<&'static str, Signal<bool>> = crate::core::config::CARD_IDS
            .iter()
            .map(|id| {
                let v = cfg
                    .ui
                    .expanded
                    .get(*id)
                    .copied()
                    .unwrap_or_else(|| crate::core::config::default_card_expanded(id));
                (*id, signal(v))
            })
            .collect();
        let hover_type_idx = hover_catalog.index_of_or_keep(&t.hover_type);
        let hover_type_id = hover_catalog.id_at(hover_type_idx);
        let hover_stored = t
            .hover_params
            .get(&hover_type_id)
            .cloned()
            .unwrap_or_default();
        let hover_cells: Vec<EffectParamCell> = hover_catalog
            .schema_for(&hover_type_id)
            .iter()
            .map(|p| cell_from_param(p, &hover_stored))
            .collect();
        // `pens` 是用户可手改的 `Vec<Pen>`；少于 3 项时用出厂值补齐。
        // 面板构建直接 `pens[0..2]` 会在配置被手改短时索引越界 panic（每次启动都复现）。
        let fallback_pens = crate::core::config::DrawingSettings::default().pens;
        let pen_at = |i: usize| d.pens.get(i).unwrap_or(&fallback_pens[i]);

        // 选中特效的 id 与参数初始化：从目录 schema + 当前配置取值构造动态 UI 单元。
        let effect_idx = catalog.index_of_or_keep(&t.trail_effect);
        let effect_id = catalog.id_at(effect_idx);
        let module_ts = crate::modules::trail::settings::from_config(&cfg.trail);
        let pm = module_ts.effect_param_map(&effect_id);
        let effect_params: Vec<EffectParamCell> = catalog
            .schema_for(&effect_id)
            .iter()
            .map(|p| cell_from_param(p, &pm))
            .collect();

        // 录制音频设备列表（运行期枚举；用于"来源"三态下拉）。
        //
        // ★ 配置里指定的那台设备若枚举不到（拔了 / 改了名），要**补进列表末尾**：
        // 否则下拉会显示成「关闭」，用户随手一保存就把设置弄丢了。
        let mut mic_devices = crate::platform::audio_capture::list_mic_devices();
        let mut speaker_devices = crate::platform::audio_capture::list_speaker_devices();
        keep_configured_device(&mut mic_devices, &cfg.record.mic_device);
        keep_configured_device(&mut speaker_devices, &cfg.record.speaker_device);
        // 默认设备：单独记住（给「默认 (…)」当文案）+ 从列表里剔除（见 `drop_default_device`）。
        let mic_default = crate::platform::audio_capture::default_mic_device();
        let speaker_default = crate::platform::audio_capture::default_speaker_device();
        drop_default_device(&mut mic_devices, mic_default.as_ref());
        drop_default_device(&mut speaker_devices, speaker_default.as_ref());
        // 三态语义只有 `source_index` / `source_from_index` 两处解释，见 `mod.rs`。
        let mic_source_idx = source_index(cfg.record.mic_source(), &mic_devices);
        let speaker_source_idx = source_index(cfg.record.speaker_source(), &speaker_devices);

        // 虚拟键盘方案：扫 `assets/Keyboard/`（目录即来源）+ 出厂内嵌兜底。
        //
        // ★ 顺手把每个方案的控件组也建出来（外观 / 配色两卡的内容）：控件是方案声明的，
        // 只能在"知道有哪些方案"之后按方案逐个建。
        let vk_schemes = crate::modules::virtual_keyboard::vk_config::scheme_list();
        let vk_scheme_names = vk_schemes.iter().map(|e| e.label.clone()).collect();
        let vk_layout_idx = idx_of_schemes(&vk_schemes, &cfg.virtual_keyboard.layout);
        let vk_styles = crate::modules::virtual_keyboard::vk_config::style_list();
        let vk_style_names = vk_styles.iter().map(|e| e.label.clone()).collect();
        let vk_style_idx = idx_of_schemes(&vk_styles, &cfg.virtual_keyboard.style);
        let vk_fixed_layouts = Self::fixed_layouts_for(&vk_schemes);
        let vk_style_fixed = vk_fixed_layouts
            .get(vk_layout_idx)
            .copied()
            .unwrap_or(false);
        let vk_asset_errors = Self::vk_asset_error_text();
        let vk_style_id = vk_styles
            .get(vk_style_idx)
            .map(|e| e.id.clone())
            .unwrap_or_else(|| cfg.virtual_keyboard.style.clone());
        let vk_controls = Self::vk_controls_for(&vk_schemes, &vk_style_id, cfg);
        // 降噪单一下拉（`off`/`weak`/`medium`/`strong`）。`Config::load()` 里的
        // `migrate_denoise()` 已经把旧值（`gate`/`spectral`/`rnnoise`）归一到 `medium`，
        // `rnnoise` 是历史遗留取值，现已直接并入中等强度（它就是现在用的 RNNoise
        // 神经网络降噪，当时只是预留名称），这里直接用迁移后的取值即可。
        let denoise_init = cfg.record.mic_denoise.as_str();

        // ── Lua 扩展页签：扫描 `assets/lua`（构建逻辑在 `build_lua_cards`，刷新时复用同一份）。
        let lua_ext_cards = build_lua_cards(cfg, &crate::core::paths::lua_ext_dir());

        // 桌宠五类资产：每类只扫一次盘，由同一份 ids 派生 labels 与下标；
        // 配置已选但磁盘暂时缺失的非空 id 保留在下拉里，避免开面板就把选择冲成 default。
        let pet_skin_ids = keyboard_pet_choices_with_missing(
            KeyboardPetAssetKind::Skin,
            &cfg.keyboard_pet.skin,
        );
        let pet_skin_labels = keyboard_pet_choice_labels(KeyboardPetAssetKind::Skin, &pet_skin_ids);
        let pet_skin_idx = keyboard_pet_index_in(&pet_skin_ids, &cfg.keyboard_pet.skin);
        let pet_behavior_ids = keyboard_pet_choices_with_missing(
            KeyboardPetAssetKind::Behavior,
            &cfg.keyboard_pet.behavior,
        );
        let pet_behavior_labels =
            keyboard_pet_choice_labels(KeyboardPetAssetKind::Behavior, &pet_behavior_ids);
        let pet_behavior_idx = keyboard_pet_index_in(&pet_behavior_ids, &cfg.keyboard_pet.behavior);
        let pet_weapon_ids = keyboard_pet_choices_with_missing(
            KeyboardPetAssetKind::Weapon,
            &cfg.keyboard_pet.weapon_sheet,
        );
        let pet_weapon_labels =
            keyboard_pet_choice_labels(KeyboardPetAssetKind::Weapon, &pet_weapon_ids);
        let pet_weapon_idx =
            keyboard_pet_index_in(&pet_weapon_ids, &cfg.keyboard_pet.weapon_sheet);
        let pet_emote_ids = keyboard_pet_choices_with_missing(
            KeyboardPetAssetKind::Emote,
            &cfg.keyboard_pet.emote_sheet,
        );
        let pet_emote_labels =
            keyboard_pet_choice_labels(KeyboardPetAssetKind::Emote, &pet_emote_ids);
        let pet_emote_idx = keyboard_pet_index_in(&pet_emote_ids, &cfg.keyboard_pet.emote_sheet);
        let pet_particle_ids = keyboard_pet_choices_with_missing(
            KeyboardPetAssetKind::Particle,
            &cfg.keyboard_pet.particle_sheet,
        );
        let pet_particle_labels =
            keyboard_pet_choice_labels(KeyboardPetAssetKind::Particle, &pet_particle_ids);
        let pet_particle_idx =
            keyboard_pet_index_in(&pet_particle_ids, &cfg.keyboard_pet.particle_sheet);

        let m = Self {
            trail_enabled: signal(t.trail_enabled),
            trail_effect: signal(effect_idx),
            effect_params: signal(effect_params),
            last_effect: Rc::new(RefCell::new(effect_id)),

            hover_enabled: signal(t.hover_enabled),
            hover_type: signal(hover_type_idx),
            // 设置页 · 工作文件夹：自动清理下拉下标。
            temp_cleanup: signal(temp_cleanup_idx),
            show_countdown: signal(cfg.general.show_countdown),
            // 虚拟键盘 · 直播捕获：三选一 + 窗口缩放 + 底色 + 浏览器源地址。
            live_mode: signal(cfg.live.mode.index()),
            live_bg: signal(array_to_color(cfg.live.bg)),
            live_url: signal(cfg.live.browser_url()),
            // 初值由 `Runtime::open_panel` 按当前键盘包围盒填（面板模型自己拿不到 vk 模块）。
            live_out_size: signal(String::new()),
            admin_launch: signal(cfg.general.admin_launch),
            hover_image: signal(t.hover_image.clone()),
            hover_params: signal(hover_cells),
            last_hover_type: Rc::new(RefCell::new(hover_type_id)),
            hover_catalog,
            clickfx_catalog: clickfx_catalog.clone(),
            // 下拉首项「关闭」+ 目录效果名（下标契约：combo 0=关闭，1..=choices[i-1]）。
            ripple_choices: signal(
                std::iter::once("关闭".to_string())
                    .chain(clickfx_catalog.display_names())
                    .collect(),
            ),

            ripple: RIPPLE_KEYS
                .iter()
                .map(|key| {
                    let b = t.ripple_bindings.get(*key);
                    let (script_id, _) = migrate_clickfx(b, &clickfx_catalog);
                    // 历史毒值由 Config::reset_ripple_script_params 只清一次；此后
                    // 用户正常调出的非默认参数必须在重开面板时原样恢复，不能每次
                    // 建模都当“历史毒值”清空并在首帧写回 schema 默认。
                    let params = b.map(|r| r.script_params.clone()).unwrap_or_default();
                    let effect_idx = clickfx_catalog.index_of(&script_id);
                    let cells: Vec<EffectParamCell> = clickfx_catalog
                        .schema_for(&script_id)
                        .iter()
                        .map(|p| cell_from_param(p, &params))
                        .collect();
                    // 组合下标 = 启用 ? 效果下标+1 : 0（「关闭」）。
                    let combo = if b.is_some_and(|r| r.enabled) {
                        effect_idx + 1
                    } else {
                        0
                    };
                    RippleKeySignals {
                        combo: signal(combo),
                        clickfx_params: signal(cells),
                        last_clickfx: Rc::new(RefCell::new(script_id)),
                    }
                })
                .collect(),
            ripple_master: signal(t.ripple_enabled),

            sound: BUTTON_KEYS
                .iter()
                .map(|key| {
                    let b = t.sound_bindings.get(*key);
                    let file = b.map(|s| s.file.clone()).unwrap_or_default();
                    // 组合下标 = 启用 ? 声音下标+1 : 0（「关闭」）。文件已从目录消失时
                    // `index_of` 回退 0（第一个 wav）—— 与旧版"下拉解析"行为一致，
                    // 下一次 apply 会把 file 修正成真实存在的名字。
                    let combo = if b.is_some_and(|s| s.enabled) {
                        sound_catalog.index_of(&file) + 1
                    } else {
                        0
                    };
                    SoundKeySignals {
                        combo: signal(combo),
                    }
                })
                .collect(),
            // 共享音量初值：第一个启用键的音量（老配置各键可能调得不一样，取在用的那格）；
            // 全关时退回 legacy 全局音量字段。
            sound_volume: signal(v2s(
                t.sound_bindings
                    .values()
                    .find(|s| s.enabled)
                    .map(|s| s.volume)
                    .unwrap_or(t.sound_volume) as f32,
                0.0,
                100.0,
            )),
            sound_volume_text: signal(format!(
                "{:.0}",
                t.sound_bindings
                    .values()
                    .find(|s| s.enabled)
                    .map(|s| s.volume)
                    .unwrap_or(t.sound_volume)
            )),
            sound_master: signal(t.sound_enabled),
            // 下拉首项「关闭」+ 目录文件名（带扩展名显示）。
            sound_choices: signal(
                std::iter::once("关闭".to_string())
                    .chain(sound_catalog.display_names())
                    .collect(),
            ),
            sound_catalog,

            // ── Lua 扩展页签 ──
            lua_ext_cards: signal(lua_ext_cards),
            card_expanded,
            no_expand: signal(false),

            placement: signal(idx_of(PLACEMENTS, &k.placement)),
            // ☆ 收敛读端：水平/垂直两根信号分别取方位对应侧的字段。
            // 老配置升级不丢值：方位没变时显示的就是旧值；方位变了
            // 会读到另一侧（老配置里那侧本就是无效项，语义等价于 0）。
            offset_top: signal(v2s(0.0, 0.0, 50.0)),
            offset_bottom: signal(v2s(
                if k.placement.starts_with("top") {
                    k.top_offset
                } else {
                    k.bottom_offset
                } as f32,
                0.0,
                50.0,
            )),
            offset_left: signal(v2s(
                if k.placement.ends_with("left") {
                    k.left_offset
                } else {
                    k.right_offset
                } as f32,
                0.0,
                50.0,
            )),
            offset_right: signal(v2s(0.0, 0.0, 50.0)),
            // 镜像文本初值 = 滑条信号来源的那份配置值（from_config 是唯一初始化
            // 点，保证"开面板即所见即配置"；整数按 0 位、浮点按各自显示位数格式化）。
            offset_left_text: signal(format!(
                "{:.0}",
                if k.placement.ends_with("left") {
                    k.left_offset
                } else {
                    k.right_offset
                }
            )),
            offset_bottom_text: signal(format!(
                "{:.0}",
                if k.placement.starts_with("top") {
                    k.top_offset
                } else {
                    k.bottom_offset
                }
            )),
            popup_width: signal(v2s(k.popup_width as f32, 5.0, 50.0)),
            popup_width_text: signal(format!("{:.0}", k.popup_width)),
            key_opacity: signal(v2s(k.opacity, 0.05, 1.0)),
            key_opacity_text: signal(format!("{:.2}", k.opacity)),
            fade_delay: signal(v2s(k.fade_delay as f32, 1.0, 30.0)),
            fade_delay_text: signal(format!("{:.0}", k.fade_delay)),
            merge_interval: signal(v2s(k.merge_interval, 0.5, 10.0)),
            merge_interval_text: signal(format!("{:.1}", k.merge_interval)),
            font_size: signal(v2s(k.font_size as f32, 8.0, 72.0)),
            font_size_text: signal(format!("{:.0}", k.font_size)),
            color_font: signal(array_to_color(k.font_color)),
            color_fun: signal(array_to_color(k.fun_color)),
            color_symbol: signal(array_to_color(k.symbol_color)),
            color_bg: signal(array_to_color(k.bg_color)),
            display_mode: signal(idx_of(DISPLAY_MODES, &k.display_mode)),

            pen1_color: signal(hex_to_color(&pen_at(0).color)),
            pen1_width: signal(v2s(pen_at(0).width as f32, 1.0, 500.0)),
            pen1_width_text: signal(format!("{:.0}", pen_at(0).width)),
            pen1_style: signal(idx_of(PEN_STYLES, &pen_at(0).style)),
            pen2_color: signal(hex_to_color(&pen_at(1).color)),
            pen2_width: signal(v2s(pen_at(1).width as f32, 1.0, 500.0)),
            pen2_width_text: signal(format!("{:.0}", pen_at(1).width)),
            pen2_style: signal(idx_of(PEN_STYLES, &pen_at(1).style)),
            pen3_color: signal(hex_to_color(&pen_at(2).color)),
            pen3_width: signal(v2s(pen_at(2).width as f32, 1.0, 500.0)),
            pen3_width_text: signal(format!("{:.0}", pen_at(2).width)),
            pen3_style: signal(idx_of(PEN_STYLES, &pen_at(2).style)),
            hk_screen: signal(d.hotkeys.draw_hk_screen.clone()),
            hk_white: signal(d.hotkeys.draw_hk_white.clone()),
            hk_pen1: signal(d.hotkeys.draw_hk_pen1.clone()),
            hk_pen2: signal(d.hotkeys.draw_hk_pen2.clone()),
            hk_pen3: signal(d.hotkeys.draw_hk_pen3.clone()),
            hk_line: signal(d.hotkeys.draw_hk_line.clone()),
            hk_arrow: signal(d.hotkeys.draw_hk_arrow.clone()),
            hk_rect: signal(d.hotkeys.draw_hk_rect.clone()),
            hk_ellipse: signal(d.hotkeys.draw_hk_ellipse.clone()),
            hk_text: signal(d.hotkeys.draw_hk_text.clone()),
            hk_stamp: signal(d.hotkeys.draw_hk_stamp.clone()),
            hk_mosaic: signal(d.hotkeys.draw_hk_mosaic.clone()),
            hk_eraser: signal(d.hotkeys.draw_hk_eraser.clone()),

            hk_shot: signal(cfg.screenshot.hotkey.clone()),
            hk_shot_pin: signal(cfg.screenshot.hotkey_pin.clone()),
            hk_pin_clipboard: signal(cfg.screenshot.hotkey_pin_clipboard.clone()),
            hk_shot_scroll: signal(cfg.screenshot.hotkey_scroll.clone()),
            hk_shot_scroll_wide: signal(cfg.screenshot.hotkey_scroll_wide.clone()),
            hk_record: signal(cfg.record.hotkey.clone()),
            hk_gif: signal(cfg.gif.hotkey.clone()),
            hk_gif_trim: signal(cfg.gif.trim_hotkey.clone()),
            hk_record_region: signal(cfg.record.region_hotkey.clone()),
            hk_record_trim: signal(cfg.record.trim_hotkey.clone()),
            hk_record_audio: signal(cfg.record.audio.hotkey.clone()),
            hk_timer: signal(cfg.global.timer.hotkey.clone()),
            hk_fullscreen_zoom: signal(cfg.magnifier_fullscreen.hotkey.clone()),
            hk_pip_toggle: signal(cfg.magnifier_pip.hotkey.clone()),
            ksound_enabled: signal(cfg.key_sound.enabled),
            ksound_volume: signal(v2s(cfg.key_sound.volume as f32, 0.0, 100.0)),
            ksound_volume_text: signal(format!("{:.0}", cfg.key_sound.volume)),
            // 脚本目录扫描（面板每次打开重建 PanelModel 时重扫，用户丢新脚本即可选到）。
            // 下拉存下标：配置里的 stem 不在列表里（被删了）时落 0，不 panic。
            ksound_script: signal(ksound_catalog.index_of(&cfg.key_sound.script)),
            ksound_params: signal(ks_cells),
            last_ksound_script: Rc::new(RefCell::new(cfg.key_sound.script.clone())),
            ksound_catalog,
            // 容量存**下标**（与帧率/画质同款）：档位表以后调整不会让存量配置错位。
            pin_cap: signal(idx_of(
                &crate::core::config::PIN_CAP_LABELS,
                &cfg.screenshot.pin_ring_cap.to_string(),
            )),
            // 截图边框档位存**下标**（与帧率/画质同款）：配置值不在档位表里落 0（无）。
            // 颜色播种走 `hex_to_color`：毒串回退出厂色（与运行期 `hex_rgba_or` 的兜底
            // 同一条纪律，两条路看到的必须同色）。
            shot_border_mode: signal(idx_of(
                &crate::core::config::BORDER_MODE_VALUES,
                &cfg.screenshot.border_mode,
            )),
            shot_border_color: signal(hex_to_color(&cfg.screenshot.border_color)),
            shot_border_color_outer: signal(hex_to_color(&cfg.screenshot.border_color_outer)),
            // GIF 边框线：**GIF 独立配置**，与截图卡的边框不联动。
            gif_border_mode: signal(idx_of(
                &crate::core::config::BORDER_MODE_VALUES,
                &cfg.gif.border_mode,
            )),
            gif_border_color: signal(hex_to_color(&cfg.gif.border_color)),
            gif_border_color_outer: signal(hex_to_color(&cfg.gif.border_color_outer)),

            rec_fps: signal(idx_of(
                &crate::core::config::RECORD_FPS_LABELS,
                &cfg.record.fps.to_string(),
            )),
            rec_resolution: signal(
                (cfg.record.resolution as usize)
                    .min(crate::core::config::RECORD_RESOLUTION_LABELS.len() - 1),
            ),
            rec_hardware: signal(
                (cfg.record.hardware as usize)
                    .min(crate::core::config::RECORD_HARDWARE_LABELS.len() - 1),
            ),
            // 配置存的是自描述取值（"auto"/"8000"），面板用下标 —— 键表就是
            // `RECORD_BITRATE_VALUES`，两处不会各写一份偏移量。
            rec_bitrate: signal(idx_of(
                &crate::core::config::RECORD_BITRATE_VALUES,
                &cfg.record.bitrate,
            )),
            rec_cursor: signal(cfg.record.show_cursor),
            rec_mic_source: signal(mic_source_idx),
            rec_speaker_source: signal(speaker_source_idx),
            rec_denoise: signal(idx_of(
                &crate::core::config::MIC_DENOISE_VALUES,
                denoise_init,
            )),
            // 试听永远是关的初值：它不落盘，开面板时"上次还在听"不是用户此刻的意图。
            rec_monitor: signal(false),
            rec_mic_devices: mic_devices,
            rec_speaker_devices: speaker_devices,
            rec_mic_default: mic_default,
            rec_speaker_default: speaker_default,

            gif_fps: signal(idx_of(
                &crate::core::config::GIF_FPS_LABELS,
                &cfg.gif.fps.to_string(),
            )),
            gif_size: signal(
                (cfg.gif.size as usize).min(crate::core::config::GIF_SIZE_LABELS.len() - 1),
            ),
            gif_cursor: signal(cfg.gif.show_cursor),
            gif_loop: signal(cfg.gif.loop_forever),

            vk_enabled: signal(cfg.virtual_keyboard.enabled),
            // 方案目录扫描（目录即来源）：下拉里就是这里扫到的东西。
            vk_schemes,
            vk_scheme_names: signal(vk_scheme_names),
            vk_layout: signal(vk_layout_idx),
            vk_styles,
            vk_style_names: signal(vk_style_names),
            vk_style: signal(vk_style_idx),
            vk_fixed_layouts,
            vk_style_fixed: signal(vk_style_fixed),
            vk_asset_errors: signal(vk_asset_errors),
            vk_style_built: std::cell::Cell::new(vk_style_idx),
            vk_layout_built: std::cell::Cell::new(vk_layout_idx),
            vk_placement: signal(idx_of(PLACEMENTS, &cfg.virtual_keyboard.placement)),
            // ☆ 收敛读端（与击键回显同款）：取方位对应侧。
            vk_offset_top: signal(v2s(0.0, 0.0, 50.0)),
            vk_offset_bottom: signal(v2s(
                if cfg.virtual_keyboard.placement.starts_with("top") {
                    cfg.virtual_keyboard.top_offset
                } else {
                    cfg.virtual_keyboard.bottom_offset
                },
                0.0,
                50.0,
            )),
            vk_offset_left: signal(v2s(
                if cfg.virtual_keyboard.placement.ends_with("left") {
                    cfg.virtual_keyboard.left_offset
                } else {
                    cfg.virtual_keyboard.right_offset
                },
                0.0,
                50.0,
            )),
            vk_offset_right: signal(v2s(0.0, 0.0, 50.0)),
            // ★ 文本位数必须与 `apply_to` 里 `slider_pair_sync(.., decimals)` 一致：
            // 位数对不上时首帧不会回写（滑条没动），但用户一拖就会跳字（"5" → "5.0"）。
            vk_offset_left_text: signal(format!(
                "{:.1}",
                if cfg.virtual_keyboard.placement.ends_with("left") {
                    cfg.virtual_keyboard.left_offset
                } else {
                    cfg.virtual_keyboard.right_offset
                }
            )),
            vk_offset_bottom_text: signal(format!(
                "{:.1}",
                if cfg.virtual_keyboard.placement.starts_with("top") {
                    cfg.virtual_keyboard.top_offset
                } else {
                    cfg.virtual_keyboard.bottom_offset
                }
            )),
            vk_controls: signal(vk_controls),
            vk_click_through: signal(cfg.virtual_keyboard.click_through),
            vk_always_on_top: signal(cfg.overlay.always_on_top),
            vk_fullscreen_avoid: signal(cfg.overlay.avoid_fullscreen),

            keyboard_kind: signal(if cfg.keyboard_pet.enabled { 1 } else { 0 }),
            keyboard_pet_skin_names: signal(pet_skin_ids),
            keyboard_pet_skin_labels: signal(pet_skin_labels),
            keyboard_pet_skin: signal(pet_skin_idx),
            // windui 滑条信号恒为 0..1；真实角度/百分比必须先归一化，否则非零
            // 配置在面板里会被钳到一端，下一次 apply 又把配置拖回错误值。
            keyboard_pet_rot_x: signal(v2s(cfg.virtual_keyboard.view_rot_x, -180.0, 180.0)),
            keyboard_pet_rot_x_text: signal(format!("{:.0}", cfg.virtual_keyboard.view_rot_x)),
            keyboard_pet_rot_y: signal(v2s(cfg.virtual_keyboard.view_rot_y, -180.0, 180.0)),
            keyboard_pet_rot_y_text: signal(format!("{:.0}", cfg.virtual_keyboard.view_rot_y)),
            keyboard_pet_rot_z: signal(v2s(cfg.virtual_keyboard.view_rot_z, -180.0, 180.0)),
            keyboard_pet_rot_z_text: signal(format!("{:.0}", cfg.virtual_keyboard.view_rot_z)),
            keyboard_pet_behavior_names: signal(pet_behavior_ids),
            keyboard_pet_behavior_labels: signal(pet_behavior_labels),
            keyboard_pet_behavior: signal(pet_behavior_idx),
            keyboard_pet_weapon_sheet_names: signal(pet_weapon_ids),
            keyboard_pet_weapon_sheet_labels: signal(pet_weapon_labels),
            keyboard_pet_weapon_sheet: signal(pet_weapon_idx),
            keyboard_pet_emote_sheet_names: signal(pet_emote_ids),
            keyboard_pet_emote_sheet_labels: signal(pet_emote_labels),
            keyboard_pet_emote_sheet: signal(pet_emote_idx),
            keyboard_pet_particle_sheet_names: signal(pet_particle_ids),
            keyboard_pet_particle_sheet_labels: signal(pet_particle_labels),
            keyboard_pet_particle_sheet: signal(pet_particle_idx),
            keyboard_pet_hue: signal(v2s(cfg.keyboard_pet.hue_rotate, -180.0, 180.0)),
            keyboard_pet_emotes: signal(cfg.keyboard_pet.emotes),
            keyboard_pet_mouse_reaction: signal(cfg.keyboard_pet.mouse_move_reaction.index()),
            keyboard_pet_emote_scale: signal(v2s(
                normalized_emote_scale(cfg.keyboard_pet.emote_scale),
                0.5,
                2.0,
            )),
            keyboard_pet_emote_scale_text: signal(format!(
                "{:.1}",
                normalized_emote_scale(cfg.keyboard_pet.emote_scale)
            )),
            keyboard_pet_expression: signal(
                KBPET_EYE_STATES
                    .iter()
                    .position(|s| *s == cfg.keyboard_pet.expression)
                    .unwrap_or(0),
            ),
            keyboard_pet_hue_text: signal(format!("{:.0}", cfg.keyboard_pet.hue_rotate)),
            // 键帽配色跟随 vk 风格（keyboard_pet::style::resolve）；气泡样式则是
            // 全局独立的一套（2026-12-22）：不读风格 JSON，切风格气泡外观不变。
            keyboard_pet_bubble_font: signal(v2s(
                if cfg.keyboard_pet.bubble_font <= 0.0 {
                    20.0
                } else {
                    cfg.keyboard_pet.bubble_font
                },
                12.0,
                40.0,
            )),
            keyboard_pet_bubble_font_text: signal(format!(
                "{:.0}",
                if cfg.keyboard_pet.bubble_font <= 0.0 {
                    20.0
                } else {
                    cfg.keyboard_pet.bubble_font
                }
            )),
            keyboard_pet_bubble_scale: signal(v2s(
                cfg.keyboard_pet.bubble_scale.clamp(
                    KeyboardPetSettings::BUBBLE_SCALE_RANGE.0,
                    KeyboardPetSettings::BUBBLE_SCALE_RANGE.1,
                ),
                KeyboardPetSettings::BUBBLE_SCALE_RANGE.0,
                KeyboardPetSettings::BUBBLE_SCALE_RANGE.1,
            )),
            keyboard_pet_bubble_scale_text: signal(format!(
                "{:.2}",
                cfg.keyboard_pet.bubble_scale.clamp(
                    KeyboardPetSettings::BUBBLE_SCALE_RANGE.0,
                    KeyboardPetSettings::BUBBLE_SCALE_RANGE.1,
                )
            )),
            keyboard_pet_bubble_fill: signal(bubble_color_or_default(
                &cfg.keyboard_pet.bubble_fill,
                KeyboardPetSettings::BUBBLE_FILL_DEFAULT,
            )),
            keyboard_pet_bubble_text: signal(bubble_color_or_default(
                &cfg.keyboard_pet.bubble_text,
                KeyboardPetSettings::BUBBLE_TEXT_DEFAULT,
            )),
            keyboard_pet_bubble_border: signal(bubble_color_or_default(
                &cfg.keyboard_pet.bubble_border,
                KeyboardPetSettings::BUBBLE_BORDER_DEFAULT,
            )),
            keyboard_pet_bubble_border_width: signal(v2s(
                cfg.keyboard_pet.bubble_border_width.clamp(
                    KeyboardPetSettings::BUBBLE_BORDER_WIDTH_RANGE.0,
                    KeyboardPetSettings::BUBBLE_BORDER_WIDTH_RANGE.1,
                ),
                KeyboardPetSettings::BUBBLE_BORDER_WIDTH_RANGE.0,
                KeyboardPetSettings::BUBBLE_BORDER_WIDTH_RANGE.1,
            )),
            keyboard_pet_bubble_border_width_text: signal(format!(
                "{:.1}",
                cfg.keyboard_pet.bubble_border_width.clamp(
                    KeyboardPetSettings::BUBBLE_BORDER_WIDTH_RANGE.0,
                    KeyboardPetSettings::BUBBLE_BORDER_WIDTH_RANGE.1,
                )
            )),
            keyboard_pet_bubble_radius: signal(v2s(
                cfg.keyboard_pet.bubble_radius.clamp(
                    KeyboardPetSettings::BUBBLE_RADIUS_RANGE.0,
                    KeyboardPetSettings::BUBBLE_RADIUS_RANGE.1,
                ),
                KeyboardPetSettings::BUBBLE_RADIUS_RANGE.0,
                KeyboardPetSettings::BUBBLE_RADIUS_RANGE.1,
            )),
            keyboard_pet_bubble_radius_text: signal(format!(
                "{:.0}",
                cfg.keyboard_pet.bubble_radius.clamp(
                    KeyboardPetSettings::BUBBLE_RADIUS_RANGE.0,
                    KeyboardPetSettings::BUBBLE_RADIUS_RANGE.1,
                )
            )),
            keyboard_pet_bubble_count: signal(v2s(
                cfg.keyboard_pet.bubble_max.clamp(
                    crate::core::config::KEYBOARD_PET_BUBBLE_MAX_RANGE.0,
                    crate::core::config::KEYBOARD_PET_BUBBLE_MAX_RANGE.1,
                ) as f32,
                crate::core::config::KEYBOARD_PET_BUBBLE_MAX_RANGE.0 as f32,
                crate::core::config::KEYBOARD_PET_BUBBLE_MAX_RANGE.1 as f32,
            )),
            keyboard_pet_bubble_count_text: signal(format!(
                "{:.0}",
                cfg.keyboard_pet.bubble_max.clamp(
                    crate::core::config::KEYBOARD_PET_BUBBLE_MAX_RANGE.0,
                    crate::core::config::KEYBOARD_PET_BUBBLE_MAX_RANGE.1,
                )
            )),
            keyboard_pet_bubble_placement: signal(cfg.keyboard_pet.bubble_placement.index()),
            keyboard_pet_bubble_takeover: signal(cfg.keyboard_pet.bubble_takeover),
            // 桌布颜色：空串 = 关闭 → alpha 0（颜色行选全透明即关闭）。
            keyboard_pet_deskmat: signal(if cfg.keyboard_pet.deskmat_fill.is_empty() {
                windui::geometry::Color::rgba(0, 0, 0, 0)
            } else {
                deskmat_color_or_default(&cfg.keyboard_pet.deskmat_fill)
            }),
            keyboard_pet_deskmat_enabled: signal(cfg.keyboard_pet.deskmat_enabled),
            // Q 弹速率：量程取 KEYBOARD_PET_JELLY_SPEED_RANGE（0 = 关闭，5.0 出厂）。
            // ★ 不再把 0 回落成 5.0——0 是用户主动选的开关档，必须原样呈现。
            keyboard_pet_jelly_speed: signal(v2s(
                cfg.keyboard_pet.jelly_speed
                    .clamp(
                        crate::core::config::KEYBOARD_PET_JELLY_SPEED_RANGE.0,
                        crate::core::config::KEYBOARD_PET_JELLY_SPEED_RANGE.1,
                    ),
                crate::core::config::KEYBOARD_PET_JELLY_SPEED_RANGE.0,
                crate::core::config::KEYBOARD_PET_JELLY_SPEED_RANGE.1,
            )),
            keyboard_pet_jelly_speed_text: signal(format!(
                "{:.2}",
                cfg.keyboard_pet.jelly_speed
                    .clamp(
                        crate::core::config::KEYBOARD_PET_JELLY_SPEED_RANGE.0,
                        crate::core::config::KEYBOARD_PET_JELLY_SPEED_RANGE.1,
                    )
            )),
            // 两个独立比例（2026-12-09 取代原总缩放）：1.00x = 出厂。范围 0.5~5.0。
            keyboard_pet_pet_scale: signal(v2s(cfg.keyboard_pet.pet_scale, 0.1, 5.0)),
            keyboard_pet_pet_scale_text: signal(format!("{:.2}", cfg.keyboard_pet.pet_scale)),
            keyboard_pet_activity_width: signal(v2s(cfg.keyboard_pet.activity_width, 1.0, 10.0)),
            keyboard_pet_activity_width_text: signal(format!(
                "{:.0}",
                cfg.keyboard_pet.activity_width
            )),
            keyboard_pet_wander_wait: signal(v2s(cfg.keyboard_pet.wander_wait_sec, 5.0, 30.0)),
            keyboard_pet_wander_wait_text: signal(format!(
                "{:.0}",
                cfg.keyboard_pet.wander_wait_sec
            )),
            // 键帽大小信号已删：跟随 vk 风格 tokens.unit（keyboard_pet::style::resolve）。
            // 人物与键盘距离（人物高度 %，负值 = 键盘叠到脚上）。
            keyboard_pet_kb_gap: signal(v2s(cfg.keyboard_pet.kb_gap_pct, -200.0, 200.0)),
            keyboard_pet_kb_gap_text: signal(format!("{:.0}", cfg.keyboard_pet.kb_gap_pct)),
            keyboard_pet_offset_x: signal(v2s(cfg.keyboard_pet.offset_x_pct, -25.0, 25.0)),
            keyboard_pet_offset_x_text: signal(format!("{:.1}", cfg.keyboard_pet.offset_x_pct)),
            keyboard_pet_offset_y: signal(v2s(cfg.keyboard_pet.offset_y_pct, -25.0, 25.0)),
            keyboard_pet_offset_y_text: signal(format!("{:.1}", cfg.keyboard_pet.offset_y_pct)),

            hotkey_capture: signal(None),
            script_hotkey_cap: signal(None),

            // 面板页码还原（主窗口状态记忆）。★ 页 id 优先：下标会随页序重排漂移
            // （从 8 页重排成 7 页），按名字读才稳；老配置没有 id，
            // 走 `legacy_page_index` 把旧下标翻成新下标。越界兜底到第一页，导航不失明。
            page: signal(initial_page),
            // ★ 访问过的页 = 打开面板时所在的那一页（那一页必须当场就有内容）。
            // 其余页按需建树（见 `PanelModel::visited_pages`）。
            visited_pages: signal(vec![initial_page]),
            enabled_key: signal(k.enabled),
            enabled_draw: signal(d.enabled),
            hk_sticky: signal(cfg.sticky_note.hotkey.clone()),
            note_bg_color: signal(array_to_color(cfg.sticky_note.bg_color)),
            note_text_color: signal(array_to_color(cfg.sticky_note.text_color)),
            note_edit_color: signal(array_to_color(cfg.sticky_note.edit_color)),
            note_alpha: signal(v2s(
                cfg.sticky_note.alpha as f32,
                NOTE_ALPHA_MIN as f32,
                NOTE_ALPHA_MAX as f32,
            )),
            note_alpha_text: signal(format!("{:.0}", cfg.sticky_note.alpha)),
            note_font_sz: signal(v2s(cfg.sticky_note.font_size, NOTE_FONT_MIN, NOTE_FONT_MAX)),
            note_font_sz_text: signal(format!("{:.0}", cfg.sticky_note.font_size)),
            panel_hotkey: signal(g.panel_hotkey.clone()),
            timer_mode: signal(match g.timer.mode.as_str() {
                "countdown" => 1,
                _ => 0,
            }),
            // ★★ 这五个滑块**必须**走 `v2s`：滑块内部恒存 `0..=1`，配置里是真实量纲
            // （秒 / 比例 / 倍数）。直接把真实值塞进去的话，用户一拖，滑块按自己的
            // `0..=1` 刻度回写，`apply_to` 再把它当真实量纲读 —— 两端量程对不上：
            // · 倍率：`round()` 后只有 0/1，`clamp(1,4)` 恒为 **1** ⇒ 拖了等于没拖；
            // · 时长：`round().max(1)` 恒为 **1 秒**；
            // · 面板宽高：恰好落在 0.1–0.5 区间内，看着"能用"但映射是错的。
            // 这正是虚拟键盘那次事故的同一类错误第三次出现，往返用例见
            // `tests_more::every_real_valued_slider_roundtrips_through_the_panel`。
            timer_duration: signal(v2s(
                g.timer.duration_sec as f32,
                TIMER_DURATION_MIN as f32,
                TIMER_DURATION_MAX as f32,
            )),
            // 输入框文本 = 配置值的十进制字面量：from_config 是唯一初始化点，保证
            // "开面板即所见即配置"（对账规则见 `apply_to` 的时长块）。
            timer_duration_text: signal(g.timer.duration_sec.to_string()),
            // 计时器位置/大小：偏移与字号同样**必须**走 `v2s`（滑块恒存
            // 0..=1，见上方画中画偏移的同一类注释）；锚点是纯下标，直接 `as usize`。
            timer_anchor: signal(g.timer.anchor as usize),
            timer_offset_x: signal(v2s(
                g.timer.offset_x as f32,
                TIMER_OFFSET_MIN as f32,
                TIMER_OFFSET_MAX as f32,
            )),
            timer_offset_x_text: signal(format!("{:.0}", g.timer.offset_x)),
            timer_offset_y: signal(v2s(
                g.timer.offset_y as f32,
                TIMER_OFFSET_MIN as f32,
                TIMER_OFFSET_MAX as f32,
            )),
            timer_offset_y_text: signal(format!("{:.0}", g.timer.offset_y)),
            timer_font: signal(v2s(
                g.timer.font_pt as f32,
                TIMER_FONT_MIN as f32,
                TIMER_FONT_MAX as f32,
            )),
            timer_font_text: signal(format!("{:.0}", g.timer.font_pt)),
            pip_enabled: signal(p.enabled),
            pip_panel_w: signal(v2s(p.panel_width, PIP_PANEL_MIN, PIP_PANEL_MAX)),
            pip_panel_w_text: signal(format!("{:.2}", p.panel_width)),
            pip_panel_h: signal(v2s(p.panel_height, PIP_PANEL_MIN, PIP_PANEL_MAX)),
            pip_panel_h_text: signal(format!("{:.2}", p.panel_height)),
            pip_zoom: signal(v2s(p.zoom as f32, PIP_ZOOM_MIN as f32, PIP_ZOOM_MAX as f32)),
            pip_zoom_text: signal(format!("{:.0}", p.zoom)),
            pip_anchor: signal(p.anchor as usize),
            pip_offset_x: signal(v2s(p.offset_x as f32, 0.0, 50.0)),
            pip_offset_x_text: signal(format!("{:.0}", p.offset_x)),
            pip_offset_y: signal(v2s(p.offset_y as f32, 0.0, 50.0)),
            pip_offset_y_text: signal(format!("{:.0}", p.offset_y)),
            pip_border_color: signal(hex_to_color(&p.border_color)),

            // ── 全屏放大 ── 倍率同样走 `v2s`（滑块恒存 0..=1，见本文件上方"滑块量纲"段与 `helpers.rs` 顶部约定）。
            fs_enabled: signal(f.enabled),
            fs_zoom: signal(v2s(
                f.zoom as f32,
                FULLSCREEN_ZOOM_MIN as f32,
                FULLSCREEN_ZOOM_MAX as f32,
            )),
            fs_zoom_text: signal(format!("{:.0}", f.zoom)),

            // ── 剪贴板历史 ──
            clip_enabled: signal(cfg.clipboard.enabled),
            hk_clipboard: signal(cfg.clipboard.hotkey.clone()),
            clip_max_entries: signal({
                // 配置里的真实值 → 档位下标（找不到回落出厂档 500）。
                let v = cfg.clipboard.max_entries;
                crate::core::config::CLIP_ENTRIES_VALUES
                    .iter()
                    .position(|&x| x == v)
                    .unwrap_or(0)
            }),

            // ── 五卡启用开关（勾上 = 功能可用；都是快捷键触发型，运行时按键时读配置）──
            shot_enabled: signal(cfg.screenshot.enabled),
            gif_enabled: signal(cfg.gif.enabled),
            rec_enabled: signal(cfg.record.enabled),
            sticky_enabled: signal(cfg.sticky_note.enabled),
            timer_enabled: signal(cfg.global.timer.enabled),

            catalog,
        };
        // ★ 开关架构：每个功能卡片一个信号，直接映射各自配置段的开关字段；
        // 没有功能总开关，也没有第二处控件与它共享（不存在互相写回打架的问题）。
        m
    }

    /// 为每个方案各建一组控件信号。
    ///
    /// ★ 逐个方案问一次 `VkConfig`：控件清单（`controls_of`）与每个控件的当前值
    /// （用户改过的 → 面板全局配置 → 方案 → 出厂）都在这一份里，面板不需要自己拼。
    pub(crate) fn vk_controls_for(
        schemes: &[SchemeEntry],
        style_id: &str,
        cfg: &Config,
    ) -> Vec<VkSchemeControls> {
        schemes
            .iter()
            .enumerate()
            .map(|(index, e)| {
                let mut s = cfg.virtual_keyboard.clone();
                s.layout = e.id.clone();
                s.style = style_id.to_string();
                let vc = crate::modules::virtual_keyboard::vk_config::VkConfig::load(&s);
                let mut basic = Vec::new();
                let mut groups: Vec<VkGroupControls> = Vec::new();
                for d in vc.controls() {
                    let item = VkControlItem {
                        def: d.clone(),
                        sig: control_signal(&vc, d),
                    };
                    match &d.owner {
                        ControlOwner::Basic => basic.push(item),
                        owner => {
                            let key = owner.key();
                            if let Some(g) = groups.iter_mut().find(|g| g.key == key) {
                                g.items.push(item);
                            } else {
                                groups.push(VkGroupControls {
                                    key,
                                    label: owner.label(),
                                    expanded: signal(false),
                                    items: vec![item],
                                });
                            }
                        }
                    }
                }
                VkSchemeControls {
                    scheme_id: e.id.clone(),
                    index,
                    basic,
                    groups,
                }
            })
            .collect()
    }

    pub(crate) fn fixed_layouts_for(schemes: &[SchemeEntry]) -> Vec<bool> {
        let root = crate::core::paths::keyboard_asset_dir();
        let catalog = crate::modules::virtual_keyboard::registry::load_catalog_cached(&root);
        schemes
            .iter()
            .map(|e| {
                catalog
                    .layout(&e.id)
                    .map(|l| l.is_bundle())
                    .unwrap_or(false)
            })
            .collect()
    }

    pub(crate) fn vk_asset_error_text() -> String {
        let root = crate::core::paths::keyboard_asset_dir();
        let n = crate::modules::virtual_keyboard::registry::load_catalog_cached(&root)
            .diagnostics
            .len();
        if n == 0 {
            String::new()
        } else {
            format!("{n} 个资源未加载（ID 冲突或格式错误）")
        }
    }

    /// 取某张卡片的**展开信号**（id 见 [`crate::core::config::CARD_IDS`]）。
    ///
    /// 页面侧一律用它，别再自己 `signal(...)`：自己建的信号不落盘，切页/重开面板就复位
    /// （`ui::content` 是把七页同时挂上去的，就是因为重建子树会把这些状态抹掉）。
    #[inline]
    pub fn expand(&self, id: &str) -> Signal<bool> {
        self.card_expanded
            .get(id)
            .copied()
            .unwrap_or(self.no_expand)
    }

    /// 快捷键捕获落到的目标信号（见 [`HotkeyField`]）。
    ///
    /// 捕获态下 `Runtime::frame()` 拦截到按键，据 `HotkeyField` 找到这里对应的 `hk_*` 信号
    /// 写回按键串。`hk_*` 信号本就由 `apply_to` 实时 diff 回配置，所以捕获结果会自动落盘。
    #[inline]
    pub fn hotkey_signal(&self, field: HotkeyField) -> &Signal<String> {
        match field {
            HotkeyField::Screen => &self.hk_screen,
            HotkeyField::White => &self.hk_white,
            HotkeyField::Pen1 => &self.hk_pen1,
            HotkeyField::Pen2 => &self.hk_pen2,
            HotkeyField::Pen3 => &self.hk_pen3,
            HotkeyField::Eraser => &self.hk_eraser,
            HotkeyField::Line => &self.hk_line,
            HotkeyField::Arrow => &self.hk_arrow,
            HotkeyField::Rect => &self.hk_rect,
            HotkeyField::Ellipse => &self.hk_ellipse,
            HotkeyField::Text => &self.hk_text,
            HotkeyField::Mosaic => &self.hk_mosaic,
            HotkeyField::Stamp => &self.hk_stamp,
            HotkeyField::Shot => &self.hk_shot,
            HotkeyField::ShotPin => &self.hk_shot_pin,
            HotkeyField::PinClip => &self.hk_pin_clipboard,
            HotkeyField::ShotScroll => &self.hk_shot_scroll,
            HotkeyField::ShotScrollWide => &self.hk_shot_scroll_wide,
            HotkeyField::Record => &self.hk_record,
            HotkeyField::Gif => &self.hk_gif,
            HotkeyField::Trim => &self.hk_gif_trim,
            HotkeyField::RecordRegion => &self.hk_record_region,
            HotkeyField::RecordTrim => &self.hk_record_trim,
            HotkeyField::RecordAudio => &self.hk_record_audio,
            HotkeyField::Timer => &self.hk_timer,
            HotkeyField::FullscreenZoom => &self.hk_fullscreen_zoom,
            HotkeyField::PipToggle => &self.hk_pip_toggle,
            HotkeyField::Sticky => &self.hk_sticky,
            HotkeyField::Clipboard => &self.hk_clipboard,
            HotkeyField::Panel => &self.panel_hotkey,
        }
    }

    /// 写入一个快捷键，**并把所有冲突的旧占用者清空**（后配的赢）。
    ///
    /// # 为什么必须互斥
    ///
    /// 一把键同时挂在两个功能上时行为是**未定义**的：谁生效取决于 `match_drawing` 的
    /// 表顺序与 `handle_action_key` 的分支顺序——用户看到的是"配了却没反应"，而且排查
    /// 时无从下手（两个配置都是对的）。互斥把歧义消掉：**新配的生效、旧的自动留空**
    /// （留空即停用，框里显示「（空）」）。
    ///
    /// ★ 比较走 [`crate::core::hotkeys::normalize`]（忽略顺序 / 空白 / 大小写），与匹配
    /// 时同一套口径——`Ctrl+Shift+D` 与 `Shift+Ctrl+D` 必须判为冲突，否则用户换个写法
    /// 就能绕过互斥。
    ///
    /// 字段全集取自 [`crate::ui::pages::global::HOTKEY_ENTRIES`]（设置页的显示顺序表）：
    /// 新增一把快捷键必须先在那里登记，于是"设置页看得到的"与"参与互斥的"天然是
    /// 同一个集合，不需要再维护第二张表。
    ///
    /// 返回被清空的字段与其显示名（供日志与提示）。
    pub fn set_hotkey_exclusive(
        &self,
        field: HotkeyField,
        value: String,
    ) -> Vec<(HotkeyField, &'static str)> {
        let norm = crate::core::hotkeys::normalize(&value);
        let mut cleared = Vec::new();
        if !norm.is_empty() {
            for (label, other) in crate::ui::pages::global::HOTKEY_ENTRIES {
                if *other == field {
                    continue;
                }
                if crate::core::hotkeys::normalize(&self.hotkey_signal(*other).get()) == norm {
                    self.hotkey_signal(*other).set(String::new());
                    cleared.push((*other, *label));
                }
            }
            // 脚本热键也参与互斥：这把键若挂在某脚本的 `hotkey` 参数上，
            // 一并清空（后配的赢）——否则脚本热键与功能热键同抢一把键，谁生效看派发
            // 顺序，用户看到的是"配了没反应"。
            self.clear_conflicting_script_hotkeys(&norm, None);
        }
        self.hotkey_signal(field).set(value);
        cleared
    }

    /// 脚本热键捕获落盘：写回目标 sig，**并清空所有冲突占用者**。
    ///
    /// 互斥范围与 [`Self::set_hotkey_exclusive`] 同一套口径（比较走
    /// `normalize`，忽略顺序/空白/大小写）：固定字段 + 其它脚本卡的 hotkey 参数
    /// （目标自己除外——sig 判等）。返回被清空的固定字段显示名（供日志）。
    pub fn set_script_hotkey_exclusive(
        &self,
        target: &ScriptHotkeyCap,
        value: String,
    ) -> Vec<&'static str> {
        let norm = crate::core::hotkeys::normalize(&value);
        let mut cleared = Vec::new();
        if !norm.is_empty() {
            for (label, other) in crate::ui::pages::global::HOTKEY_ENTRIES {
                if crate::core::hotkeys::normalize(&self.hotkey_signal(*other).get()) == norm {
                    self.hotkey_signal(*other).set(String::new());
                    cleared.push(*label);
                }
            }
            // 其它脚本卡的同值热键也清（sig 相等 = 目标自己，跳过）。
            self.clear_conflicting_script_hotkeys(&norm, Some(&target.sig));
        }
        target.sig.set(value);
        cleared
    }

    /// 清空与 `norm` 冲突的**脚本热键参数**（`EffectParamCell::Hotkey`）。
    ///
    /// `keep = Some(&目标sig)` 时跳过该信号（正在给它写新值的场景）；
    /// `keep = None` 时全清（固定字段捕获的场景）。
    pub(crate) fn clear_conflicting_script_hotkeys(
        &self,
        norm: &str,
        keep: Option<&Signal<String>>,
    ) {
        for card in self.lua_ext_cards.get() {
            for cell in card.params.get() {
                if let EffectParamCell::Hotkey { sig, .. } = &cell {
                    if keep.is_some_and(|k| *k == *sig) {
                        continue;
                    }
                    if crate::core::hotkeys::normalize(&sig.get()) == norm {
                        sig.set(String::new());
                    }
                }
            }
        }
    }

    /// 麦克风试听是否开启（**只读**：这不是配置项，只用来驱动 `Runtime` 的监听线程）。
    #[inline]
    pub fn mic_monitor_on(&self) -> bool {
        self.rec_monitor.get()
    }
}
