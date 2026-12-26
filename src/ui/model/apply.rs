use std::collections::{BTreeMap, HashMap};

use serde_json::json;
use serde_json::Value;

use crate::core::config::{
    BubblePlacement, Config, KeyboardPetSettings, MouseReactionMode, ParamValue,
    FULLSCREEN_ZOOM_MAX, FULLSCREEN_ZOOM_MIN, NOTE_ALPHA_MAX, NOTE_ALPHA_MIN, NOTE_FONT_MAX,
    NOTE_FONT_MIN, PIP_PANEL_MAX, PIP_PANEL_MIN, PIP_ZOOM_MAX, PIP_ZOOM_MIN, TIMER_DURATION_MAX,
    TIMER_DURATION_MIN, TIMER_FONT_MAX, TIMER_FONT_MIN, TIMER_OFFSET_MAX, TIMER_OFFSET_MIN,
};
use crate::modules::keyboard_pet::normalized_emote_scale;

// 兄弟子模块同属本模块命名空间，glob 互引（未用不告警）。
use super::helpers::*;
use super::*;

/// 气泡颜色落盘：沿用存量串的位数（6 / 8 位），但带 alpha 的颜色必须写 8 位。
///
/// 只用 `fmt_like` 会在存量 6 位时吞掉用户新选的半透明色；只用 `color_hex`
/// 又会把 `#FFFF00FF` 改写成 `#FFFF00`，让"打开面板不动"误报改动。
fn bubble_color_hex(existing: &str, c: Color) -> String {
    if existing.trim_start_matches('#').len() == 8 || c.a != 255 {
        format!("#{:02X}{:02X}{:02X}{:02X}", c.r, c.g, c.b, c.a)
    } else {
        format!("#{:02X}{:02X}{:02X}", c.r, c.g, c.b)
    }
}

/// 把信号 diff 回 `cfg`；返回是否有改动（有改动由调用方 bump 版本 + 落盘）。
impl PanelModel {
    pub fn apply_to(&self, cfg: &mut Config) -> bool {
        let mut changed = false;

        // ── 拖尾效果卡片开关 ──
        let on = self.trail_enabled.get();
        if cfg.trail.trail_enabled != on {
            cfg.trail.trail_enabled = on;
            changed = true;
        }
        let effect = self.catalog.id_at(self.trail_effect.get());
        if !effect.is_empty() && cfg.trail.trail_effect != effect {
            cfg.trail.trail_effect = effect;
            changed = true;
        }

        // ── 拖尾参数（动态，按选中特效 schema）──
        let effect_id = self.catalog.id_at(self.trail_effect.get());
        // 选中的特效变了 → 整批重建参数单元（host_signal 会随之重建页面段落）。
        // ★ 「只存当前方案」：切方案 = 旧方案的落盘参数**全部丢弃**，新方案从
        // 脚本 schema 默认起步（清空 extra 里所有命名空间键后重建，单元 initial
        // 即 schema 默认；随后写回循环发现 new==initial 不落键，配置保持干净）。
        // 同一方案的调参照常保留，与旧语义的分界只在"切换"这一下。
        if effect_id != *self.last_effect.borrow() {
            *self.last_effect.borrow_mut() = effect_id.clone();
            let before = cfg.trail.trail_settings.extra.len();
            cfg.trail
                .trail_settings
                .extra
                .retain(|k, _| !k.contains('.'));
            if cfg.trail.trail_settings.extra.len() != before {
                changed = true;
            }
            let module_ts = crate::modules::trail::settings::from_config(&cfg.trail);
            let pm = module_ts.effect_param_map(&effect_id);
            let cells = self
                .catalog
                .schema_for(&effect_id)
                .iter()
                .map(|p| cell_from_param(p, &pm))
                .collect::<Vec<_>>();
            self.effect_params.set(cells);
        }
        // ★ 同口径对账：extra 的命名空间键只留**当前特效**的——切换事件
        // 错过时（老配置残留、脚本被删）也兜得住。非命名空间键不属于任何脚本，保留。
        if !effect_id.is_empty() {
            let before = cfg.trail.trail_settings.extra.len();
            let prefix = format!("{effect_id}.");
            cfg.trail
                .trail_settings
                .extra
                .retain(|k, _| !k.contains('.') || k.starts_with(&prefix));
            if cfg.trail.trail_settings.extra.len() != before {
                changed = true;
            }
        }
        // 把当前参数单元的值写回配置（命名空间键 `{特效id}.{参数key}`，落在 TrailDetail.extra）。
        let extra = &mut cfg.trail.trail_settings.extra;
        let mut params_changed = false;
        for cell in self.effect_params.get() {
            let key = format!("{}.{}", effect_id, cell.key());
            let new_val: Value = match &cell {
                EffectParamCell::Float {
                    sig,
                    text,
                    min,
                    max,
                    step,
                    decimals,
                    ..
                } => {
                    let q = float_param_sync(
                        extra, &key, &cell, sig, text, *min, *max, *step, *decimals,
                    );
                    json_decimal(q, *decimals)
                }
                EffectParamCell::Int {
                    sig,
                    text,
                    min,
                    max,
                    ..
                } => {
                    let q = float_param_sync(extra, &key, &cell, sig, text, *min, *max, 0.0, 0);
                    json!(q.round() as i64)
                }
                EffectParamCell::Bool { sig, .. } => json!(sig.get()),
                EffectParamCell::Choice { sig, choices, .. } => {
                    json!(choices.get(sig.get()).cloned().unwrap_or_default())
                }
                // 颜色：位数由脚本声明的 `alpha` 决定（见 `fmt_color`）。
                EffectParamCell::Color { sig, alpha, .. } => json!(fmt_color(sig.get(), *alpha)),
                // 音效/目录是击键音效专用的两类参数（拖尾脚本不会声明），这里一并按
                // "当前候选项 / 当前串"落盘，保持 match 穷尽。
                EffectParamCell::Sound { sig, choices, .. } => {
                    json!(choices.get(sig.get()).cloned().unwrap_or_default())
                }
                EffectParamCell::Folder { sig, .. } => json!(sig.get()),
                EffectParamCell::Image { sig, .. }
                | EffectParamCell::Str { sig, .. }
                | EffectParamCell::File { sig, .. }
                | EffectParamCell::Hotkey { sig, .. } => json!(sig.get()),
            };
            if apply_param_value(extra, &cell, new_val, &key) {
                params_changed = true;
            }
        }
        if params_changed {
            changed = true;
        }

        // ── Lua 扩展脚本卡片：每帧 diff 每张卡的参数写回 `config.lua_ext.params[id]`，
        // 折叠态写回 `config.ui.expanded["lua.<id>"]`。包卡额外处理下拉选择与
        // `composite_active`：实际运行的是“当前子脚本 id”，不是包 id。
        for card in self.lua_ext_cards.get() {
            if card.id.is_empty() {
                continue;
            }
            let (param_id, on) = if let Some(sel) = &card.selector {
                let effect = {
                    let effects = sel.effects.borrow();
                    let idx = sel.selected.get().min(effects.len().saturating_sub(1));
                    let Some(effect) = effects.get(idx).cloned() else {
                        continue;
                    };
                    effect
                };
                let child_id = effect.id.clone();
                if *sel.current.borrow() != child_id {
                    *sel.current.borrow_mut() = child_id.clone();
                    // ★ 用户口径：包卡换子脚本 = 恢复该脚本的**出厂默认**，
                    // 只保留“当前脚本”的设定。与内置鼠标特效卡片「切换即刷新」一致：
                    // 先清掉本包所有子脚本的参数，再用空表重建 schema 默认。
                    let prefix = format!("{}/", card.id);
                    cfg.lua_ext.params.retain(|id, _| !id.starts_with(&prefix));
                    let cells = effect
                        .params
                        .iter()
                        .map(|p| cell_from_param(p, &HashMap::new()))
                        .collect::<Vec<_>>();
                    card.params.set(cells);
                    changed = true;
                }
                // ★ 出厂固定点：下拉停在第一项时**不落盘**（缺键 = 默认第一项）。
                // 否则任何 `Config::default()` 的 `from_config → apply_to` 都会因
                // 包卡首次出现而写出一条 `pack_selected`，把"没动过"判成改动。
                let stored_sel = cfg.lua_ext.pack_selected.get(&card.id).cloned();
                let is_default = child_id == sel.default_id;
                if stored_sel.as_deref() != Some(child_id.as_str()) {
                    if is_default && stored_sel.is_none() {
                        // 缺键就是出厂默认项，保持零冗余。
                    } else if is_default {
                        cfg.lua_ext.pack_selected.remove(&card.id);
                        changed = true;
                    } else {
                        cfg.lua_ext
                            .pack_selected
                            .insert(card.id.clone(), child_id.clone());
                        changed = true;
                    }
                }
                let on = card.toggle.get();
                let before = cfg.lua_ext.composite_active.clone();
                let effect_ids = sel
                    .effects
                    .borrow()
                    .iter()
                    .map(|e| e.id.clone())
                    .collect::<Vec<_>>();
                cfg.lua_ext
                    .composite_active
                    .retain(|x| !effect_ids.iter().any(|id| id == x));
                if on && !cfg.lua_ext.composite_active.iter().any(|x| x == &child_id) {
                    cfg.lua_ext.composite_active.push(child_id.clone());
                }
                if cfg.lua_ext.composite_active != before {
                    changed = true;
                }
                (child_id, on)
            } else {
                (card.id.clone(), card.toggle.get())
            };

            let mut stored = cfg
                .lua_ext
                .params
                .get(&param_id)
                .cloned()
                .unwrap_or_default();
            let mut card_changed = false;
            for cell in card.params.get() {
                let key = cell.key().to_string();
                let new_val: Value = match &cell {
                    EffectParamCell::Float {
                        sig,
                        text,
                        min,
                        max,
                        step,
                        decimals,
                        ..
                    } => {
                        let q = float_param_sync(
                            &stored, &key, &cell, sig, text, *min, *max, *step, *decimals,
                        );
                        json_decimal(q, *decimals)
                    }
                    EffectParamCell::Int {
                        sig,
                        text,
                        min,
                        max,
                        ..
                    } => {
                        let q =
                            float_param_sync(&stored, &key, &cell, sig, text, *min, *max, 0.0, 0);
                        json!(q.round() as i64)
                    }
                    EffectParamCell::Bool { sig, .. } => json!(sig.get()),
                    EffectParamCell::Choice { sig, choices, .. } => {
                        json!(choices.get(sig.get()).cloned().unwrap_or_default())
                    }
                    EffectParamCell::Color { sig, alpha, .. } => {
                        json!(fmt_color(sig.get(), *alpha))
                    }
                    EffectParamCell::Sound { sig, choices, .. } => {
                        json!(choices.get(sig.get()).cloned().unwrap_or_default())
                    }
                    EffectParamCell::Folder { sig, .. } => json!(sig.get()),
                    EffectParamCell::Image { sig, .. }
                    | EffectParamCell::Str { sig, .. }
                    | EffectParamCell::File { sig, .. }
                    | EffectParamCell::Hotkey { sig, .. } => json!(sig.get()),
                };
                if apply_param_value(&mut stored, &cell, new_val, &key) {
                    card_changed = true;
                }
            }
            if card_changed {
                cfg.lua_ext.params.insert(param_id.clone(), stored);
                changed = true;
            }
            // 折叠态：与出厂默认（折叠）不同才落盘；回到默认则移除键。
            let key_name = card.expanded_key();
            let v = card.expanded.get();
            let stored = cfg.ui.expanded.get(&key_name).copied();
            if stored.unwrap_or(false) != v {
                if v {
                    cfg.ui.expanded.insert(key_name, v);
                } else {
                    cfg.ui.expanded.remove(&key_name);
                }
                changed = true;
            }
            // 普通脚本：标题开关按 role 落到各自列表。包卡在上面的分支里已经
            // 按“当前子脚本 id”维护 `composite_active`，这里不能再按包 id 写一次。
            if card.selector.is_none() && cfg.lua_ext.role_is_active(&card.role, &card.id) != on {
                cfg.lua_ext.set_role_active(&card.role, &card.id, on);
                changed = true;
            }
        }

        changed |= self.apply_hover(cfg);

        changed |= self.apply_ripple(cfg);

        changed |= self.apply_sound(cfg);

        changed |= self.apply_key_display(cfg);
        // ── 屏幕标注 ──
        if cfg.drawing.enabled != self.enabled_draw.get() {
            cfg.drawing.enabled = self.enabled_draw.get();
            changed = true;
        }
        let d = &mut cfg.drawing;
        for (i, (color, width, width_text, style)) in [
            (
                self.pen1_color,
                self.pen1_width,
                self.pen1_width_text,
                self.pen1_style,
            ),
            (
                self.pen2_color,
                self.pen2_width,
                self.pen2_width_text,
                self.pen2_style,
            ),
            (
                self.pen3_color,
                self.pen3_width,
                self.pen3_width_text,
                self.pen3_style,
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let Some(pen) = d.pens.get_mut(i) else {
                continue;
            };
            let c = fmt_like(&pen.color, color.get());
            if !same_color(&pen.color, &c) {
                pen.color = c;
                changed = true;
            }
            let w = slider_pair_sync(&width, &width_text, pen.width as f32, 1.0, 500.0, 1.0, 0)
                .round() as u32;
            if pen.width != w {
                pen.width = w;
                changed = true;
            }
            let s = pick(PEN_STYLES, style.get());
            if pen.style != s {
                pen.style = s;
                changed = true;
            }
        }
        let hk = &mut d.hotkeys;
        for (field, sig) in [
            (&mut hk.draw_hk_screen, self.hk_screen),
            (&mut hk.draw_hk_white, self.hk_white),
            (&mut hk.draw_hk_pen1, self.hk_pen1),
            (&mut hk.draw_hk_pen2, self.hk_pen2),
            (&mut hk.draw_hk_pen3, self.hk_pen3),
            (&mut hk.draw_hk_line, self.hk_line),
            (&mut hk.draw_hk_arrow, self.hk_arrow),
            (&mut hk.draw_hk_rect, self.hk_rect),
            (&mut hk.draw_hk_ellipse, self.hk_ellipse),
            (&mut hk.draw_hk_text, self.hk_text),
            (&mut hk.draw_hk_stamp, self.hk_stamp),
            (&mut hk.draw_hk_mosaic, self.hk_mosaic),
            (&mut hk.draw_hk_eraser, self.hk_eraser),
        ] {
            let v = sig.get().trim().to_string();
            if *field != v {
                *field = v;
                changed = true;
            }
        }

        // ── 便签（工具页）：快捷键 + 两项颜色 + 透明度 + 字号 ──
        let n = &mut cfg.sticky_note;
        // 功能开关（面板卡标题栏选框）。
        if n.enabled != self.sticky_enabled.get() {
            n.enabled = self.sticky_enabled.get();
            changed = true;
        }
        // 快捷键空串 = 停用（与计时器同款；开关之外的第二道闸）。
        let n_hk = self.hk_sticky.get().trim().to_string();
        if n.hotkey != n_hk {
            n.hotkey = n_hk;
            changed = true;
        }
        if n.bg_color != color_to_array(self.note_bg_color.get()) {
            n.bg_color = color_to_array(self.note_bg_color.get());
            changed = true;
        }
        if n.text_color != color_to_array(self.note_text_color.get()) {
            n.text_color = color_to_array(self.note_text_color.get());
            changed = true;
        }
        if n.edit_color != color_to_array(self.note_edit_color.get()) {
            n.edit_color = color_to_array(self.note_edit_color.get());
            changed = true;
        }
        let n_alpha = slider_pair_sync(
            &self.note_alpha,
            &self.note_alpha_text,
            n.alpha as f32,
            NOTE_ALPHA_MIN as f32,
            NOTE_ALPHA_MAX as f32,
            1.0,
            0,
        )
        .round()
        .clamp(NOTE_ALPHA_MIN as f32, NOTE_ALPHA_MAX as f32) as u32;
        if n.alpha != n_alpha {
            n.alpha = n_alpha;
            changed = true;
        }
        let n_font = slider_pair_sync(
            &self.note_font_sz,
            &self.note_font_sz_text,
            n.font_size,
            NOTE_FONT_MIN,
            NOTE_FONT_MAX,
            1.0,
            0,
        )
        .clamp(NOTE_FONT_MIN, NOTE_FONT_MAX);
        if (n.font_size - n_font).abs() > f32::EPSILON {
            n.font_size = n_font;
            changed = true;
        }

        // ── 剪贴板历史（工具页）：开关 + 快捷键 + 容量档 ──
        let cb = &mut cfg.clipboard;
        let cb_hk = self.hk_clipboard.get().trim().to_string();
        if cb.hotkey != cb_hk {
            cb.hotkey = cb_hk;
            changed = true;
        }
        if cb.enabled != self.clip_enabled.get() {
            cb.enabled = self.clip_enabled.get();
            changed = true;
        }

        // 容量：档位下标 → 真实值（找不到回落出厂档 500）。
        let cb_max = crate::core::config::CLIP_ENTRIES_VALUES
            .get(self.clip_max_entries.get())
            .copied()
            .unwrap_or(crate::core::config::CLIP_ENTRIES_VALUES[0]);
        if cb.max_entries != cb_max {
            cb.max_entries = cb_max;
            changed = true;
        }

        // ── 屏幕页：截图与贴图 ──
        // 通用「有变化才写」助手（上面那段用的是绑死 `k` 的 `seti!`/`setkf!`，这里另起
        // 一组按表达式取字段的，供截图/录屏/虚拟键盘三段共用）。
        macro_rules! seti2 {
            ($field:expr, $v:expr) => {{
                let v = $v;
                if $field != v {
                    $field = v;
                    changed = true;
                }
            }};
        }
        let shot = &mut cfg.screenshot;
        // 功能开关（`setbool!` 宏定义在后面 rec 段里，这里手写同款 diff）。
        if shot.enabled != self.shot_enabled.get() {
            shot.enabled = self.shot_enabled.get();
            changed = true;
        }
        macro_rules! setstr {
            ($field:expr, $sig:expr) => {{
                let v = $sig.get().trim().to_string();
                if $field != v {
                    $field = v;
                    changed = true;
                }
            }};
        }
        setstr!(shot.hotkey, self.hk_shot);
        // ★ 截图并贴图 / 贴图快捷键（同一套捕获流，见 HotkeyField）。
        setstr!(shot.hotkey_pin, self.hk_shot_pin);
        setstr!(shot.hotkey_pin_clipboard, self.hk_pin_clipboard);
        setstr!(shot.hotkey_scroll, self.hk_shot_scroll);
        setstr!(shot.hotkey_scroll_wide, self.hk_shot_scroll_wide);
        // 容量：下标 → 实际值（与帧率/画质同款，越界回落到出厂值）。
        let pin_cap = crate::core::config::PIN_CAP_VALUES
            .get(self.pin_cap.get())
            .copied()
            .unwrap_or(crate::core::config::DEFAULT_PIN_RING_CAP);
        seti2!(shot.pin_ring_cap, pin_cap);
        // 截图边框：档位存下标 → 档位表值；颜色回写走 `color_hex`
        // （不透明 = 6 位、带透明 = 8 位）而不是 `fmt_like`——那个按**存量串的位数**
        // 回写，存量是 6 位时会把用户刚选的透明度悄悄吞掉；`color_hex` 与 `hex_to_color`
        // 严格互逆，来回一遍串不变，同样满足"打开面板什么都不动 = 不落盘"的既有纪律。
        let border_mode = crate::core::config::BORDER_MODE_VALUES
            .get(self.shot_border_mode.get())
            .copied()
            .unwrap_or(crate::core::config::BORDER_MODE_VALUES[0]);
        seti2!(shot.border_mode, border_mode.to_string());
        seti2!(shot.border_color, color_hex(self.shot_border_color.get()));
        seti2!(
            shot.border_color_outer,
            color_hex(self.shot_border_color_outer.get())
        );

        // ── 屏幕页：视频录制 ──
        macro_rules! setbool {
            ($field:expr, $sig:expr) => {{
                let v = $sig.get();
                if $field != v {
                    $field = v;
                    changed = true;
                }
            }};
        }
        let rec = &mut cfg.record;
        setbool!(rec.enabled, self.rec_enabled);
        setstr!(rec.hotkey, self.hk_record);
        setstr!(rec.region_hotkey, self.hk_record_region);
        setstr!(rec.trim_hotkey, self.hk_record_trim);
        // 纯录音（#3；用户口径：仅录音行进本卡，无独立开关）：
        // 音源/降噪沿用 rec.record_mic 等；enabled 已删，空串即停用。
        setstr!(rec.audio.hotkey, self.hk_record_audio);
        // 帧率存下标、取值走换算表（见 `RECORD_FPS_VALUES`）：以后想改档位只动表。
        let fps = crate::core::config::RECORD_FPS_VALUES
            .get(self.rec_fps.get())
            .copied()
            .unwrap_or(30);
        if rec.fps != fps {
            rec.fps = fps;
            changed = true;
        }
        seti2!(
            rec.bitrate,
            pick(
                &crate::core::config::RECORD_BITRATE_VALUES,
                self.rec_bitrate.get()
            )
        );
        seti2!(
            rec.resolution,
            (self.rec_resolution.get()).min(crate::core::config::RECORD_RESOLUTION_LABELS.len() - 1)
                as u32
        );
        seti2!(
            rec.hardware,
            (self.rec_hardware.get()).min(crate::core::config::RECORD_HARDWARE_LABELS.len() - 1)
                as u32
        );
        setbool!(rec.show_cursor, self.rec_cursor);
        // 音频来源：下拉下标 → 三态。**不要在保存路径上手写"开关 + 设备名"两行** ——
        // 那正是这次要收掉的重复口径（旧实现里"来源选着设备、开关却是关的"能存进配置）。
        let mic_src = source_from_index(self.rec_mic_source.get(), &self.rec_mic_devices)
            .map(|v| v.to_string());
        if rec.mic_source() != mic_src.as_deref() {
            rec.set_mic_source(mic_src.as_deref());
            changed = true;
        }
        let spk_src = source_from_index(self.rec_speaker_source.get(), &self.rec_speaker_devices)
            .map(|v| v.to_string());
        if rec.speaker_source() != spk_src.as_deref() {
            rec.set_speaker_source(spk_src.as_deref());
            changed = true;
        }
        // 麦克风降噪档位：下标 → 内部值（off/weak/medium/strong）。
        let denoise = crate::core::config::MIC_DENOISE_VALUES
            .get(self.rec_denoise.get())
            .copied()
            .unwrap_or("off");
        if rec.mic_denoise != denoise {
            rec.mic_denoise = denoise.to_string();
            changed = true;
        }

        // ── 屏幕页：GIF录制 ──
        // 录制与剪辑各一把键（见 `HotkeyField::Gif` / `HotkeyField::Trim`）。
        let gif = &mut cfg.gif;
        setbool!(gif.enabled, self.gif_enabled);
        setstr!(gif.hotkey, self.hk_gif);
        setstr!(gif.trim_hotkey, self.hk_gif_trim);
        let gfps = crate::core::config::GIF_FPS_VALUES
            .get(self.gif_fps.get())
            .copied()
            .unwrap_or(15);
        if gif.fps != gfps {
            gif.fps = gfps;
            changed = true;
        }
        seti2!(
            gif.size,
            (self.gif_size.get()).min(crate::core::config::GIF_SIZE_LABELS.len() - 1) as u32
        );
        setbool!(gif.show_cursor, self.gif_cursor);
        setbool!(gif.loop_forever, self.gif_loop);
        // GIF 边框线：独立配置（`gif.border_*`），与截图卡的边框互不联动。
        // 颜色回写用 `color_hex`（理由见截图边框那段）。
        let gif_border_mode = crate::core::config::BORDER_MODE_VALUES
            .get(self.gif_border_mode.get())
            .copied()
            .unwrap_or(crate::core::config::BORDER_MODE_VALUES[0]);
        seti2!(gif.border_mode, gif_border_mode.to_string());
        seti2!(gif.border_color, color_hex(self.gif_border_color.get()));
        seti2!(
            gif.border_color_outer,
            color_hex(self.gif_border_color_outer.get())
        );

        // ── 虚拟键盘 ──
        // 方案 id 从面板构建时那份快照里取（目录即来源，见 `PanelModel::vk_schemes`）。
        let vkl = pick_scheme(&self.vk_schemes, self.vk_layout.get());
        let selected_style = self
            .vk_styles
            .get(self.vk_style.get())
            .map(|e| e.id.clone())
            .unwrap_or_else(|| "curseen_default".into());
        // ★ `fixed`（固定风格布局）与 `style_key` 前移——清覆盖的目标键
        // 必须和落盘/读取用的是**同一个键**。此前 bundle 布局的覆盖存在 vkl 下、
        // 却被 `remove(&selected_style)` 清向风格下拉的 id：切进 bundle 清错键，
        // 既清不掉 bundle 自己的覆盖，还可能误伤同名基础风格。bundle 的风格下拉
        // 本就隐藏、"切换风格"不是用户动作，改为只在非 fixed 时清目标风格。
        let fixed = self
            .vk_fixed_layouts
            .get(self.vk_layout.get())
            .copied()
            .unwrap_or(false);
        let style_key = if fixed {
            vkl.clone()
        } else {
            selected_style.clone()
        };
        // ★ 切换风格 = 从该风格的原始声明重新开始：清掉它上次的覆盖。
        // 只清目标风格，其他风格的调色、布局 params、窗口参数都不动。
        let style_switched = cfg.virtual_keyboard.style != selected_style;
        if style_switched {
            {
                let vk = &mut cfg.virtual_keyboard;
                vk.style = selected_style.clone();
                if !fixed {
                    vk.style_overrides.remove(&style_key);
                }
            }
            changed = true;
        }
        // ★ 切布局 / 切风格都要重建控件表（用户口径）：每份 sc 的
        // signal 是建表那一刻的快照。不重建的话，切到新布局后那份"陈旧默认"
        // 会在下面的对账里被当成"用户改回默认"，把已保存的风格覆盖删掉。
        // ★ 清覆盖只发生在上面的 style_switched 分支——重建本身绝不清。
        let built_style_idx = self.vk_style.get();
        if self.vk_layout.get() != self.vk_layout_built.get()
            || built_style_idx != self.vk_style_built.get()
        {
            self.vk_controls.set(Self::vk_controls_for(
                &self.vk_schemes,
                &selected_style,
                cfg,
            ));
            self.vk_layout_built.set(self.vk_layout.get());
            self.vk_style_built.set(built_style_idx);
        }
        if self.vk_style_fixed.get() != fixed {
            self.vk_style_fixed.set(fixed);
        }
        let vk = &mut cfg.virtual_keyboard;
        setbool!(vk.enabled, self.vk_enabled);
        if vk.layout != vkl {
            vk.layout = vkl.clone();
            changed = true;
        }
        let vkp = pick(PLACEMENTS, self.vk_placement.get());
        if vk.placement != vkp {
            vk.placement = vkp;
            changed = true;
        }
        // ☆ 与击键回显同款收敛：两根信号按方位映射到四字段，对侧恒 0。
        // 三件套：基准取方位选中那根的配置现值，对账走 `slider_pair_sync`。
        let vk_left = vk.placement.ends_with("left");
        let vk_top = vk.placement.starts_with("top");
        let vk_h = slider_pair_sync(
            &self.vk_offset_left,
            &self.vk_offset_left_text,
            if vk_left {
                vk.left_offset
            } else {
                vk.right_offset
            },
            0.0,
            50.0,
            0.5,
            1,
        );
        let vk_v = slider_pair_sync(
            &self.vk_offset_bottom,
            &self.vk_offset_bottom_text,
            if vk_top {
                vk.top_offset
            } else {
                vk.bottom_offset
            },
            0.0,
            50.0,
            0.5,
            1,
        );
        seti2!(vk.top_offset, if vk_top { vk_v } else { 0.0 });
        seti2!(vk.bottom_offset, if vk_top { 0.0 } else { vk_v });
        seti2!(vk.left_offset, if vk_left { vk_h } else { 0.0 });
        seti2!(vk.right_offset, if vk_left { 0.0 } else { vk_h });
        // ★ 只保留**当前所选布局**的窗口控件值。风格覆盖口径（修正，旧注释
        // 写反过）：切入某风格即清掉它的覆盖（见上方 `style_switched`，行为由
        // `vk_switching_style_resets_target_overrides_to_defaults` 钉住）——
        // "切换 = 从该风格的原始声明重新开始"，**不会**保留各风格调过的调色。
        // ★ 每个布局的窗口项桶互不干涉（用户口径）：只重建当前布局那一桶，
        // 别把切走布局的已保存值一起清掉（切风格仍由上面的 style_switched 清风格覆盖）。
        let mut params: BTreeMap<String, BTreeMap<String, ParamValue>> = vk.params.clone();
        params.remove(&vkl);
        // 已有覆盖先原样保留：面板只生成风格声明过的组，没进面板的旧叶子覆盖
        // 不能因为一次对账就被删掉（它们仍参与运行时解析）。
        let mut style_map: BTreeMap<String, ParamValue> = vk
            .style_overrides
            .get(&style_key)
            .cloned()
            .unwrap_or_default();
        if let Some(sc) = self.vk_controls.get().iter().find(|sc| sc.scheme_id == vkl) {
            let mut m: BTreeMap<String, ParamValue> = BTreeMap::new();
            let items = sc
                .basic
                .iter()
                .chain(sc.groups.iter().flat_map(|g| g.items.iter()));
            for it in items {
                let is_style = it.def.bind.style_path().is_some();
                // ★ 切换风格这一帧 `vk_controls` 还是旧风格的：它的样式值绝不能
                // 写进新风格的覆盖表，否则新风格一上来就带着旧风格参数。
                if is_style && style_switched {
                    continue;
                }
                let cur = match &it.sig {
                    // ★ 滑块里是比例，落盘要还原成真实量纲（并按 step 吸附）；
                    // 文本框键入时"文本赢"（与脚本参数 float_param_sync 同判据：
                    // 文本可解析、与当前滑条值不同、且滑条值仍贴着基准 → 文本引起）。
                    VkControlSignal::Range(s, text) => {
                        let (min, max, step, decimals) = match it.def.kind {
                            crate::modules::virtual_keyboard::vk_config::ControlKind::Range {
                                min,
                                max,
                                step,
                                decimals,
                                ..
                            } => (min, max, step, decimals),
                            _ => (0.0, 1.0, 0.0, 0),
                        };
                        // ★ 基准 = **配置现值**（上次落盘的值；没写过则方案默认）。
                        // 用方案默认当基准会留下第二个 bug：拖过一次滑条后 `sv ≠ 默认`，
                        // 判据里的"滑条没动"恒为假 → 之后往输入框打字永远不生效。
                        let base = if is_style {
                            vk.style_overrides
                                .get(&style_key)
                                .and_then(|m| m.get(&it.def.id))
                                .and_then(|v| v.as_f32())
                        } else {
                            vk.params
                                .get(&vkl)
                                .and_then(|m| m.get(&it.def.id))
                                .and_then(|v| v.as_f32())
                        }
                        .or_else(|| it.def.default.as_f32())
                        .unwrap_or(min);
                        // ★ 与鼠标页逐字同款：走 `slider_pair_sync` 正本——它负责
                        // ① 滑条动了把镜像文本回写成新值（本卡此前缺的就是这一句，
                        // 症状"拖动有效果、输入框数字不变"）；② 按 step 吸附；
                        // ③ 文本赢时把滑条跳过去。此前这里手抄了一份判据，抄漏了 ①②。
                        ParamValue::Float(slider_pair_sync(s, text, base, min, max, step, decimals))
                    }
                    VkControlSignal::Bool(s) => ParamValue::Bool(s.get()),
                    VkControlSignal::Color(s) => ParamValue::Color(color_hex(s.get())),
                    VkControlSignal::Choice(s, options) => {
                        // ★ options[0] 是「无（矢量绘制）」显示标签，落盘必须是
                        // 空串（`style.rs` 靠空串清掉继承链上的图）；此前把标签本身
                        // 当值写进配置，配置里躺着一个不可能存在的文件名，且「选无」
                        // 永远压不掉风格声明的图。信号侧（`helpers.rs` 的 control_signal Choice 构造）同样
                        // 以「值不在选项里 → 下标 0」回空串，两边闭合。
                        ParamValue::Str(if s.get() == 0 {
                            String::new()
                        } else {
                            options.get(s.get()).cloned().unwrap_or_default()
                        })
                    }
                };
                // 只写**与方案默认不同**的项：没动过的项不落盘，方案作者改了默认值
                // 用户下一帧就看到新观感（"方案说了算"）。
                if !param_eq(&cur, &it.def.default) {
                    if is_style {
                        style_map.insert(it.def.id.clone(), cur);
                    } else {
                        m.insert(it.def.id.clone(), cur);
                    }
                } else if is_style {
                    // 受控项回到默认 → 删掉这条覆盖；不受控的旧键不在本次遍历里，保持原样。
                    style_map.remove(&it.def.id);
                }
            }
            if !m.is_empty() {
                params.insert(vkl.clone(), m);
            }
        }
        if vk.params != params {
            vk.params = params;
            changed = true;
        }
        let mut all_overrides = vk.style_overrides.clone();
        if style_map.is_empty() {
            all_overrides.remove(&style_key);
        } else {
            all_overrides.insert(style_key.clone(), style_map);
        }
        if vk.style_overrides != all_overrides {
            vk.style_overrides = all_overrides;
            changed = true;
        }
        setbool!(vk.click_through, self.vk_click_through);
        setbool!(cfg.overlay.always_on_top, self.vk_always_on_top);
        setbool!(cfg.overlay.avoid_fullscreen, self.vk_fullscreen_avoid);
        // ── 键盘桌宠 ──
        {
            let want_pet = self.keyboard_kind.get() == 1;
            if cfg.keyboard_pet.enabled != want_pet {
                cfg.keyboard_pet.enabled = want_pet;
                changed = true;
            }
        }
        let idx = self.keyboard_pet_skin.get();
        if let Some(name) = self.keyboard_pet_skin_names.get().get(idx) {
            if &cfg.keyboard_pet.skin != name {
                cfg.keyboard_pet.skin = name.clone();
                changed = true;
            }
        }
        // 三类可组合资源 + 行为：下拉项就是目录里的文件名（随包默认叫 `default`），
        // 选中哪个就把哪个 id 写回配置，没有"首项写空串"的特殊口径。
        // 桌宠布局与虚拟键盘共用同一布局池（2026-12-14 布局池合一）；id 从面板
        // 构建时的 `pet_schemes` 快照取，不在这里重新扫盘。
        let behavior_names = self.keyboard_pet_behavior_names.get();
        let weapon_names = self.keyboard_pet_weapon_sheet_names.get();
        let emote_names = self.keyboard_pet_emote_sheet_names.get();
        let particle_names = self.keyboard_pet_particle_sheet_names.get();
        let mut write_asset = |cfg_id: &mut String, kind: KeyboardPetAssetKind, index: usize| {
            // 名称表由目录监听在 250ms 对账里刷新（见 `reload_asset_lists`），
            // 这里只读当前快照，不在每帧 apply 里重新 read_dir/排序。
            let names = match kind {
                KeyboardPetAssetKind::Behavior => &behavior_names,
                KeyboardPetAssetKind::Weapon => &weapon_names,
                KeyboardPetAssetKind::Emote => &emote_names,
                KeyboardPetAssetKind::Particle => &particle_names,
                KeyboardPetAssetKind::Skin => return,
            };
            let id = names.get(index).cloned().unwrap_or_default();
            if *cfg_id != id {
                *cfg_id = id;
                changed = true;
            }
        };
        write_asset(
            &mut cfg.keyboard_pet.behavior,
            KeyboardPetAssetKind::Behavior,
            self.keyboard_pet_behavior.get(),
        );
        write_asset(
            &mut cfg.keyboard_pet.weapon_sheet,
            KeyboardPetAssetKind::Weapon,
            self.keyboard_pet_weapon_sheet.get(),
        );
        write_asset(
            &mut cfg.keyboard_pet.emote_sheet,
            KeyboardPetAssetKind::Emote,
            self.keyboard_pet_emote_sheet.get(),
        );
        write_asset(
            &mut cfg.keyboard_pet.particle_sheet,
            KeyboardPetAssetKind::Particle,
            self.keyboard_pet_particle_sheet.get(),
        );
        // 键帽配色 2026-12-14 起**完全跟随 vk 风格**（keyboard_pet::style::resolve，
        // 在 ensure_skin 里随 vk 的风格选择 + 用户覆盖解析），桌宠卡不再有款式下拉
        // 与键帽配色行——调色去虚拟键盘页的风格卡。桌宠专属只剩键帽大小与气泡。
        // 形象调参：信号是 0..1 比例，统一经 slider_pair_sync 还原真实量纲，
        // 并处理“拖滑条 / 输入框打字”谁是本次变化来源。
        setbool!(cfg.keyboard_pet.emotes, self.keyboard_pet_emotes);
        // 鼠标反应档位：下拉下标 → config 枚举（越界回落出厂默认「完整反应」）。
        let mouse_mode = MouseReactionMode::from_index(self.keyboard_pet_mouse_reaction.get());
        if cfg.keyboard_pet.mouse_move_reaction != mouse_mode {
            cfg.keyboard_pet.mouse_move_reaction = mouse_mode;
            changed = true;
        }
        // 常驻眼睛表情：下拉索引 → config 字符串（未命中回落 normal）。
        let expr = KBPET_EYE_STATES
            .get(self.keyboard_pet_expression.get())
            .copied()
            .unwrap_or("normal")
            .to_string();
        if cfg.keyboard_pet.expression != expr {
            cfg.keyboard_pet.expression = expr;
            changed = true;
        }
        let hue = slider_pair_sync(
            &self.keyboard_pet_hue,
            &self.keyboard_pet_hue_text,
            cfg.keyboard_pet.hue_rotate,
            -180.0,
            180.0,
            1.0,
            0,
        );
        if (cfg.keyboard_pet.hue_rotate - hue).abs() > 1e-4 {
            cfg.keyboard_pet.hue_rotate = hue;
            changed = true;
        }
        let mut set_rot = |sig: &Signal<f32>, txt: &Signal<String>, cur: &mut f32| {
            let v = slider_pair_sync(sig, txt, *cur, -180.0, 180.0, 1.0, 0);
            if (*cur - v).abs() > 1e-4 {
                *cur = v;
                changed = true;
            }
        };
        set_rot(
            &self.keyboard_pet_rot_x,
            &self.keyboard_pet_rot_x_text,
            &mut cfg.virtual_keyboard.view_rot_x,
        );
        set_rot(
            &self.keyboard_pet_rot_y,
            &self.keyboard_pet_rot_y_text,
            &mut cfg.virtual_keyboard.view_rot_y,
        );
        set_rot(
            &self.keyboard_pet_rot_z,
            &self.keyboard_pet_rot_z_text,
            &mut cfg.virtual_keyboard.view_rot_z,
        );
        // 气泡接管键帽文字（二值开关，见 scene 绘制端）：开 = 键帽文字隐藏、按键
        // 一律冒气泡；不勾 = 键帽文字总是显示。气泡配色直接承接键帽风格（键帽
        // idle 三色），没有颜色回写；三色信号与 set_color 闭包已随配色设置删除。
        setbool!(
            cfg.keyboard_pet.bubble_takeover,
            self.keyboard_pet_bubble_takeover
        );
        // 桌布颜色（「桌布」卡颜色行）：alpha=0 表示"未设置/关闭"，写回空串让渲染端
        // 跳过垫子——与 fromcfg 的"空串 → 全透明"严格互逆。独立开关见下一项
        // （关开关不改颜色）。
        setbool!(
            cfg.keyboard_pet.deskmat_enabled,
            self.keyboard_pet_deskmat_enabled
        );
        let deskmat = self.keyboard_pet_deskmat.get();
        seti2!(
            cfg.keyboard_pet.deskmat_fill,
            if deskmat.a == 0 {
                String::new()
            } else {
                color_hex(deskmat)
            }
        );
        // 气泡字号：20 = 内建默认（落 0），其它落实际值。
        let bubble_font_now = if cfg.keyboard_pet.bubble_font <= 0.0 {
            20.0
        } else {
            cfg.keyboard_pet.bubble_font
        };
        let bubble_font = slider_pair_sync(
            &self.keyboard_pet_bubble_font,
            &self.keyboard_pet_bubble_font_text,
            bubble_font_now,
            12.0,
            40.0,
            1.0,
            0,
        );
        let bubble_font_store = if (bubble_font - 20.0).abs() < 0.5 {
            0.0
        } else {
            bubble_font
        };
        if (cfg.keyboard_pet.bubble_font - bubble_font_store).abs() > 1e-4 {
            cfg.keyboard_pet.bubble_font = bubble_font_store;
            changed = true;
        }
        // 气泡样式（全局独立）：整体倍率 / 三色 / 边框粗细 / 圆角。
        // 与字号一样走 slider_pair_sync（滑条 0..1 ↔ 真实量纲），越界值钳到端点。
        let (scale_lo, scale_hi) = KeyboardPetSettings::BUBBLE_SCALE_RANGE;
        let scale_now = cfg.keyboard_pet.bubble_scale.clamp(scale_lo, scale_hi);
        let scale = slider_pair_sync(
            &self.keyboard_pet_bubble_scale,
            &self.keyboard_pet_bubble_scale_text,
            scale_now,
            scale_lo,
            scale_hi,
            0.05,
            2,
        );
        if (cfg.keyboard_pet.bubble_scale - scale).abs() > 1e-4 {
            cfg.keyboard_pet.bubble_scale = scale;
            changed = true;
        }
        let (bw_lo, bw_hi) = KeyboardPetSettings::BUBBLE_BORDER_WIDTH_RANGE;
        let bw_now = cfg.keyboard_pet.bubble_border_width.clamp(bw_lo, bw_hi);
        let bw = slider_pair_sync(
            &self.keyboard_pet_bubble_border_width,
            &self.keyboard_pet_bubble_border_width_text,
            bw_now,
            bw_lo,
            bw_hi,
            0.1,
            1,
        );
        if (cfg.keyboard_pet.bubble_border_width - bw).abs() > 1e-4 {
            cfg.keyboard_pet.bubble_border_width = bw;
            changed = true;
        }
        let (radius_lo, radius_hi) = KeyboardPetSettings::BUBBLE_RADIUS_RANGE;
        let radius_now = cfg.keyboard_pet.bubble_radius.clamp(radius_lo, radius_hi);
        let radius = slider_pair_sync(
            &self.keyboard_pet_bubble_radius,
            &self.keyboard_pet_bubble_radius_text,
            radius_now,
            radius_lo,
            radius_hi,
            1.0,
            0,
        );
        if (cfg.keyboard_pet.bubble_radius - radius).abs() > 1e-4 {
            cfg.keyboard_pet.bubble_radius = radius;
            changed = true;
        }
        // 三色：位数按存量串保留（见 `bubble_color_hex`），带 alpha 不丢。
        for (field, sig) in [
            (
                &mut cfg.keyboard_pet.bubble_fill,
                self.keyboard_pet_bubble_fill,
            ),
            (
                &mut cfg.keyboard_pet.bubble_text,
                self.keyboard_pet_bubble_text,
            ),
            (
                &mut cfg.keyboard_pet.bubble_border,
                self.keyboard_pet_bubble_border,
            ),
        ] {
            let want = bubble_color_hex(field, sig.get());
            if *field != want {
                *field = want;
                changed = true;
            }
        }
        // 气泡数量（同时最多几颗，1~10，出厂 5）：滑条给 f32，落盘取整并钳进范围。
        let (bubble_lo, bubble_hi) = crate::core::config::KEYBOARD_PET_BUBBLE_MAX_RANGE;
        let bubble_count_now = cfg.keyboard_pet.bubble_max.clamp(bubble_lo, bubble_hi) as f32;
        let bubble_count = slider_pair_sync(
            &self.keyboard_pet_bubble_count,
            &self.keyboard_pet_bubble_count_text,
            bubble_count_now,
            bubble_lo as f32,
            bubble_hi as f32,
            1.0,
            0,
        );
        let bubble_count_store =
            (bubble_count.round() as i64).clamp(bubble_lo as i64, bubble_hi as i64) as u32;
        if cfg.keyboard_pet.bubble_max != bubble_count_store {
            cfg.keyboard_pet.bubble_max = bubble_count_store;
            changed = true;
        }
        // 气泡位置（右侧竖排[默认] / 左侧竖排 / 下方横排）：下拉下标 → config 枚举。
        let bubble_placement =
            BubblePlacement::from_index(self.keyboard_pet_bubble_placement.get());
        if cfg.keyboard_pet.bubble_placement != bubble_placement {
            cfg.keyboard_pet.bubble_placement = bubble_placement;
            changed = true;
        }
        // Q 弹速率：量程取 `KEYBOARD_PET_JELLY_SPEED_RANGE`（0 = 关闭，5.0 出厂）。
        // 0 原样落盘，不回落默认。
        let jelly_speed = slider_pair_sync(
            &self.keyboard_pet_jelly_speed,
            &self.keyboard_pet_jelly_speed_text,
            cfg.keyboard_pet.jelly_speed,
            crate::core::config::KEYBOARD_PET_JELLY_SPEED_RANGE.0,
            crate::core::config::KEYBOARD_PET_JELLY_SPEED_RANGE.1,
            0.1,
            1,
        );
        if (cfg.keyboard_pet.jelly_speed - jelly_speed).abs() > 1e-4 {
            cfg.keyboard_pet.jelly_speed = jelly_speed;
            changed = true;
        }
        // 两个独立比例（2026-12-09 取代总缩放）：人物 / 键盘各自写回配置。
        // 画布基准 `width_pct` 不再由面板改动（保留出厂 28% 兼容老配置）。
        let pet_scale = slider_pair_sync(
            &self.keyboard_pet_pet_scale,
            &self.keyboard_pet_pet_scale_text,
            cfg.keyboard_pet.pet_scale,
            0.1,
            5.0,
            0.01,
            2,
        );
        if (cfg.keyboard_pet.pet_scale - pet_scale).abs() > 1e-4 {
            cfg.keyboard_pet.pet_scale = pet_scale;
            changed = true;
        }
        // 表情独立大小（2026-12-14 用户反馈"表情有点大"）：0.5~2.0 倍，出厂 1.0。
        // `cur` 必须先归一化：≤0 在滑条上是"未设置=1.0"，拿原始 0 当基准会被量化成 0.5。
        let emote_scale = slider_pair_sync(
            &self.keyboard_pet_emote_scale,
            &self.keyboard_pet_emote_scale_text,
            normalized_emote_scale(cfg.keyboard_pet.emote_scale),
            0.5,
            2.0,
            0.05,
            1,
        );
        if (cfg.keyboard_pet.emote_scale - emote_scale).abs() > 1e-4 {
            cfg.keyboard_pet.emote_scale = emote_scale;
            changed = true;
        }
        // 活动宽度 / 走动等待：都从面板滑条写回，范围与滑条一致。
        let activity = slider_pair_sync(
            &self.keyboard_pet_activity_width,
            &self.keyboard_pet_activity_width_text,
            cfg.keyboard_pet.activity_width,
            1.0,
            10.0,
            1.0,
            0,
        );
        if (cfg.keyboard_pet.activity_width - activity).abs() > 1e-4 {
            cfg.keyboard_pet.activity_width = activity;
            changed = true;
        }
        let wander_wait = slider_pair_sync(
            &self.keyboard_pet_wander_wait,
            &self.keyboard_pet_wander_wait_text,
            cfg.keyboard_pet.wander_wait_sec,
            5.0,
            30.0,
            1.0,
            0,
        );
        if (cfg.keyboard_pet.wander_wait_sec - wander_wait).abs() > 1e-4 {
            cfg.keyboard_pet.wander_wait_sec = wander_wait;
            changed = true;
        }
        // 键帽大小已跟随 vk 风格（tokens.unit，见 keyboard_pet::style::resolve）：
        // 桌宠侧不再有滑条，config 字段保留作风格未声明 unit 时的回落值。
        // 人物与键盘距离（人物高度 %，-50~100；负值 = 键盘叠到脚上）。
        let kb_gap = slider_pair_sync(
            &self.keyboard_pet_kb_gap,
            &self.keyboard_pet_kb_gap_text,
            cfg.keyboard_pet.kb_gap_pct,
            -200.0,
            200.0,
            1.0,
            0,
        );
        if (cfg.keyboard_pet.kb_gap_pct - kb_gap).abs() > 1e-4 {
            cfg.keyboard_pet.kb_gap_pct = kb_gap;
            changed = true;
        }
        // 偏移（占屏幕宽/高百分比，-25~25）。
        let ox = slider_pair_sync(
            &self.keyboard_pet_offset_x,
            &self.keyboard_pet_offset_x_text,
            cfg.keyboard_pet.offset_x_pct,
            -25.0,
            25.0,
            0.1,
            1,
        );
        if (cfg.keyboard_pet.offset_x_pct - ox).abs() > 1e-4 {
            cfg.keyboard_pet.offset_x_pct = ox;
            changed = true;
        }
        let oy = slider_pair_sync(
            &self.keyboard_pet_offset_y,
            &self.keyboard_pet_offset_y_text,
            cfg.keyboard_pet.offset_y_pct,
            -25.0,
            25.0,
            0.1,
            1,
        );
        if (cfg.keyboard_pet.offset_y_pct - oy).abs() > 1e-4 {
            cfg.keyboard_pet.offset_y_pct = oy;
            changed = true;
        }
        // ── 全局 ──
        let ph = self.panel_hotkey.get().trim().to_string();
        if cfg.global.panel_hotkey != ph {
            cfg.global.panel_hotkey = ph;
            changed = true;
        }

        // ── 计时器：状态机在 runtime，配置存"模式 + 时长 + 位置/大小"。──
        setbool!(cfg.global.timer.enabled, self.timer_enabled);
        let th = self.hk_timer.get().trim().to_string();
        if cfg.global.timer.hotkey != th {
            cfg.global.timer.hotkey = th;
            changed = true;
        }
        let mode = match self.timer_mode.get() {
            1 => "countdown",
            _ => "countup",
        };
        if cfg.global.timer.mode != mode {
            cfg.global.timer.mode = mode.to_string();
            changed = true;
        }
        // ── 计时器时长：滑条 + 数值输入框双入口──
        // 输入框补滑条的精度短板（1–3600 秒量程下 1px ≈ 18s，点不到精确秒）。
        // 两个控件绑两个信号（f32 滑条 / String 文本），这里对账：**谁与配置偏离
        // 谁赢**（一次同步只有一个入口在变），另一侧回写：
        // · 滑条刚拖动（滑条值 ≠ 配置）：配置跟滑条，文本回写成新值；
        // · 文本刚编辑成合法数字且 ≠ 滑条刻度（此时滑条值必 = 配置 ⇒ 滑条没动）：
        // 配置跟文本，滑条信号跳过去；文本**不回写**——"0300" 这类中间态原样
        // 保留，不打断输入；
        // · 文本是空串 / 非数字 / 超 u64（打字中间态）：忽略，配置与滑条不动，
        // 也**不**把文本回写成旧值（清空重输不被同步进程打架）。
        // ★ 对账走 `slider_pair_sync` 正本（与其余 39 处三件套同一套判据）——
        // 此前这里手抄了一份 u64 版，抄一份就多一份漂移风险（虚拟键盘那次漏抄
        // "滑条动 → 文本回写"就是这么来的）。u64 只在出口取整 + 钳制。
        let td = slider_pair_sync(
            &self.timer_duration,
            &self.timer_duration_text,
            cfg.global.timer.duration_sec as f32,
            TIMER_DURATION_MIN as f32,
            TIMER_DURATION_MAX as f32,
            1.0,
            0,
        )
        .round()
        .clamp(TIMER_DURATION_MIN as f32, TIMER_DURATION_MAX as f32) as u64;
        if cfg.global.timer.duration_sec != td {
            cfg.global.timer.duration_sec = td;
            changed = true;
        }
        // 锚点 / 偏移 / 字号：量纲与画中画同款（见 `timer_center` 的
        // 几何注释）。锚点是下标，`.min(6)` 兜底未知取值（画中画 `.min(4)` 同款）。
        let anchor = self.timer_anchor.get().min(6) as u32;
        if cfg.global.timer.anchor != anchor {
            cfg.global.timer.anchor = anchor;
            changed = true;
        }
        let tox = slider_pair_sync(
            &self.timer_offset_x,
            &self.timer_offset_x_text,
            cfg.global.timer.offset_x as f32,
            TIMER_OFFSET_MIN as f32,
            TIMER_OFFSET_MAX as f32,
            1.0,
            0,
        )
        .round()
        .clamp(TIMER_OFFSET_MIN as f32, TIMER_OFFSET_MAX as f32) as u8;
        if cfg.global.timer.offset_x != tox {
            cfg.global.timer.offset_x = tox;
            changed = true;
        }
        let toy = slider_pair_sync(
            &self.timer_offset_y,
            &self.timer_offset_y_text,
            cfg.global.timer.offset_y as f32,
            TIMER_OFFSET_MIN as f32,
            TIMER_OFFSET_MAX as f32,
            1.0,
            0,
        )
        .round()
        .clamp(TIMER_OFFSET_MIN as f32, TIMER_OFFSET_MAX as f32) as u8;
        if cfg.global.timer.offset_y != toy {
            cfg.global.timer.offset_y = toy;
            changed = true;
        }
        let font = slider_pair_sync(
            &self.timer_font,
            &self.timer_font_text,
            cfg.global.timer.font_pt as f32,
            TIMER_FONT_MIN as f32,
            TIMER_FONT_MAX as f32,
            1.0,
            0,
        )
        .round()
        .clamp(TIMER_FONT_MIN as f32, TIMER_FONT_MAX as f32) as u32;
        if cfg.global.timer.font_pt != font {
            cfg.global.timer.font_pt = font;
            changed = true;
        }

        // ── 画中画放大（屏幕页）──
        let p = &mut cfg.magnifier_pip;
        setbool!(p.enabled, self.pip_enabled);
        // 三件套：面板宽高是连续量（0.1 步长无意义），step=0 只做 2 位小数收尾；
        // diff 用 1e-3 容差，浮点往返尾数不产生伪落盘。
        let pw = slider_pair_sync(
            &self.pip_panel_w,
            &self.pip_panel_w_text,
            p.panel_width,
            PIP_PANEL_MIN,
            PIP_PANEL_MAX,
            0.0,
            2,
        );
        if (p.panel_width - pw).abs() > 1e-3 {
            p.panel_width = pw;
            changed = true;
        }
        let ph = slider_pair_sync(
            &self.pip_panel_h,
            &self.pip_panel_h_text,
            p.panel_height,
            PIP_PANEL_MIN,
            PIP_PANEL_MAX,
            0.0,
            2,
        );
        if (p.panel_height - ph).abs() > 1e-3 {
            p.panel_height = ph;
            changed = true;
        }
        let zoom = slider_pair_sync(
            &self.pip_zoom,
            &self.pip_zoom_text,
            p.zoom as f32,
            PIP_ZOOM_MIN as f32,
            PIP_ZOOM_MAX as f32,
            1.0,
            0,
        )
        .round()
        .clamp(PIP_ZOOM_MIN as f32, PIP_ZOOM_MAX as f32) as u32;
        if p.zoom != zoom {
            p.zoom = zoom;
            changed = true;
        }
        // 位置：0 鼠标跟随 / 1 左上 / 2 右上 / 3 左下 / 4 右下。
        let anchor = self.pip_anchor.get().min(4);
        if p.anchor != anchor as u32 {
            p.anchor = anchor as u32;
            changed = true;
        }
        // 偏移（屏幕百分比 0–50）：贴边时往屏内挪，贴下边抬高让开任务栏。
        let ox = slider_pair_sync(
            &self.pip_offset_x,
            &self.pip_offset_x_text,
            p.offset_x as f32,
            0.0,
            50.0,
            1.0,
            0,
        )
        .round()
        .clamp(0.0, 50.0) as u8;
        if p.offset_x != ox {
            p.offset_x = ox;
            changed = true;
        }
        let oy = slider_pair_sync(
            &self.pip_offset_y,
            &self.pip_offset_y_text,
            p.offset_y as f32,
            0.0,
            50.0,
            1.0,
            0,
        )
        .round()
        .clamp(0.0, 50.0) as u8;
        if p.offset_y != oy {
            p.offset_y = oy;
            changed = true;
        }
        // （指针准星选项已删除：用户拍板"完全不需要这个"。老配置里的
        // `show_crosshair` 字段由 serde 兼容语义忽略，无需迁移。）
        // 边框色走「保持原串位数」回写（6 位 `#RRGGBB` / 8 位 `#RRGGBBAA`），
        // 避免把 config 里已有的写法无谓改写成另一种（对照 `fmt_like` 用途）。
        if !same_color(
            &p.border_color,
            &fmt_like(&p.border_color, self.pip_border_color.get()),
        ) {
            p.border_color = fmt_like(&p.border_color, self.pip_border_color.get());
            changed = true;
        }
        // （缩放快捷键 Ctrl+Win+滚轮为内置，无配置项可同步——见
        // `platform::input::mouse` 的 WM_MOUSEWHEEL 注释。）

        // ── 全屏放大（屏幕页）──
        let f = &mut cfg.magnifier_fullscreen;
        // 快捷键留空 = 停用（与计时器同款：判空即停用，没有第二处总开关）。
        let fh = self.hk_fullscreen_zoom.get().trim().to_string();
        if f.hotkey != fh {
            f.hotkey = fh;
            changed = true;
        }
        setbool!(f.enabled, self.fs_enabled);
        // ── 画中画放大：启停快捷键（新增，与全屏同款写法）──
        let ph = self.hk_pip_toggle.get().trim().to_string();
        if p.hotkey != ph {
            p.hotkey = ph;
            changed = true;
        }
        let zoom = slider_pair_sync(
            &self.fs_zoom,
            &self.fs_zoom_text,
            f.zoom as f32,
            FULLSCREEN_ZOOM_MIN as f32,
            FULLSCREEN_ZOOM_MAX as f32,
            1.0,
            0,
        )
        .round()
        .clamp(FULLSCREEN_ZOOM_MIN as f32, FULLSCREEN_ZOOM_MAX as f32) as u32;
        if f.zoom != zoom {
            f.zoom = zoom;
            changed = true;
        }

        // ── 击键音效（键盘页）：开关 + 脚本 + 音量。脚本目录每次 diff 前重扫太贵，
        // 目录扫描只在面板构建时做一次（面板重开即重扫，用户丢新脚本即可选到）。
        let ksnd = &mut cfg.key_sound;
        setbool!(ksnd.enabled, self.ksound_enabled);
        // 下标 → 脚本 id（目录被删空时保持原值不动，等目录恢复）。
        let ks_id = self.ksound_catalog.id_at(self.ksound_script.get());
        let ks_id = if ks_id.trim().is_empty() {
            ksnd.script.clone()
        } else {
            ks_id
        };
        // ★ 换脚本 → 整批重建参数单元（新脚本的 schema + 它自己已存的参数）。
        // 这就是"选不同脚本看到不同选项"的落点：单元由脚本 schema 生成，互不串味。
        if ks_id != *self.last_ksound_script.borrow() {
            *self.last_ksound_script.borrow_mut() = ks_id.clone();
            let stored = ksnd.params.get(&ks_id).cloned().unwrap_or_default();
            self.ksound_params
                .set(ks_build_cells(&self.ksound_catalog, &ks_id, &stored));
        }
        if ksnd.script != ks_id {
            ksnd.script = ks_id.clone();
            changed = true;
        }
        // 参数回写：只把**相对初值有变化**的键写进 params[脚本id]（未动的键留给脚本
        // 默认值；机制与悬浮标 hover_params 一致，保证开面板不改东西不产生伪落盘）。
        let mut ks_params_changed = false;
        for cell in self.ksound_params.get() {
            let new_val: Value = match &cell {
                EffectParamCell::Float {
                    sig,
                    text,
                    min,
                    max,
                    step,
                    decimals,
                    ..
                } => {
                    // referee 现场读（`ksnd.params.entry` 在 match 之后才建）；该脚本
                    // 还没有任何落盘参数时用空表兜底 → helper 回退 initial。
                    let empty = HashMap::new();
                    let stored = ksnd.params.get(&ks_id).unwrap_or(&empty);
                    let q = float_param_sync(
                        stored,
                        cell.key(),
                        &cell,
                        sig,
                        text,
                        *min,
                        *max,
                        *step,
                        *decimals,
                    );
                    json_decimal(q, *decimals)
                }
                EffectParamCell::Int {
                    sig,
                    text,
                    min,
                    max,
                    ..
                } => {
                    let empty = HashMap::new();
                    let stored = ksnd.params.get(&ks_id).unwrap_or(&empty);
                    let q =
                        float_param_sync(stored, cell.key(), &cell, sig, text, *min, *max, 0.0, 0);
                    json!(q.round() as i64)
                }
                EffectParamCell::Bool { sig, .. } => json!(sig.get()),
                EffectParamCell::Choice { sig, choices, .. } => {
                    json!(choices.get(sig.get()).cloned().unwrap_or_default())
                }
                // 音效下拉与 Choice 同形：值取当前候选项里的那一项（短名或绝对路径）。
                EffectParamCell::Sound { sig, choices, .. } => {
                    json!(choices.get(sig.get()).cloned().unwrap_or_default())
                }
                EffectParamCell::Folder { sig, .. } => json!(sig.get()),
                EffectParamCell::Color { sig, alpha, .. } => json!(fmt_color(sig.get(), *alpha)),
                EffectParamCell::Image { sig, .. }
                | EffectParamCell::Str { sig, .. }
                | EffectParamCell::File { sig, .. }
                | EffectParamCell::Hotkey { sig, .. } => json!(sig.get()),
            };
            // 同 `apply_param_value` 的契约：配置无键且值等于初值才跳过；有键时必须
            // 写回初值（否则"改走再改回"会留下中间值）。
            let already_stored = ksnd
                .params
                .get(&ks_id)
                .is_some_and(|m| m.contains_key(cell.key()));
            if new_val == *cell.initial() && !already_stored {
                continue;
            }
            let ks_extra = ksnd.params.entry(ks_id.clone()).or_default();
            if ks_extra.get(cell.key()) != Some(&new_val) {
                ks_extra.insert(cell.key().to_string(), new_val);
                ks_params_changed = true;
            }
        }
        if ks_params_changed {
            changed = true;
        }
        let kv = slider_pair_sync(
            &self.ksound_volume,
            &self.ksound_volume_text,
            ksnd.volume as f32,
            0.0,
            100.0,
            1.0,
            0,
        )
        .round()
        .clamp(0.0, 100.0) as u8;
        if ksnd.volume != kv {
            ksnd.volume = kv;
            changed = true;
        }
        // （「音效文件 / 音效文件夹」两行已删：file 字段仅作出厂兜底不再由面板写；
        // 音效选择迁入脚本参数的 `file` 浏览按钮，走上面的 params 回写。）

        // ★★ 两段语义：勾选 = **载入模块**，两者可同时载入（互斥移到
        // 运行态：`runtime::zoom` 里激活一边退另一边，`Runtime::render` 兜底收窗）。
        // 面板在这里只做一件事：**取消勾选 = 顺带退出运行态**——模块都载出了，
        // 快捷键/窗口不许残留。
        if !cfg.magnifier_pip.enabled {
            cfg.magnifier_pip.active = false;
        }
        if !cfg.magnifier_fullscreen.enabled {
            cfg.magnifier_fullscreen.active = false;
        }

        // ── 面板页码（主窗口状态记忆，纯界面状态同样落盘）──
        // 点导航即变信号 → 这里每帧 diff → 防抖落盘：重开面板/重启进程都回到最后所在页。
        // ★ 页 id 与下标**一起**落，但只在下标真的变了时写：id 缺失（老配置 None）时若
        // 按 "id != Some(..)" 单独补写，零操作打开面板就会产生伪改动
        // （`model_no_spurious_change` 的承诺就破了）。没切页就继续靠读取侧的
        // `legacy_page_index` 迁移，每次打开面板都正确，效果等价。
        let page = self.page.get().min(crate::ui::nav::NAV_ABOUT);
        if cfg.ui.panel_page != page {
            cfg.ui.panel_page = page;
            cfg.ui.panel_page_id = Some(crate::ui::nav::page_id(page).to_string());
            changed = true;
        }

        // ── 面板卡片展开态（纯界面状态，同样落盘）──
        // 只记"与出厂默认不同"的项：相等就跳过，回到默认就把键删掉。这样
        // ① 没动过任何卡片时 `expanded` 保持为空 → 首帧不产生伪改动
        // （对照 `model_no_spurious_change`：这条一旦写错就会每帧误报"有改动"）；
        // ② 配置文件只留用户真正改过的卡，不会糊上一堆默认值。
        for (id, sig) in &self.card_expanded {
            let v = sig.get();
            let default = crate::core::config::default_card_expanded(id);
            let stored = cfg.ui.expanded.get(*id).copied();
            if stored.unwrap_or(default) == v {
                continue;
            }
            if v == default {
                cfg.ui.expanded.remove(*id);
            } else {
                cfg.ui.expanded.insert((*id).to_string(), v);
            }
            changed = true;
        }

        // ── 设置页 · 工作文件夹「自动清理」──
        // 下标 → 天数写回 `config.general.temp_cleanup_days`（0 = 永不）。
        let days = TEMP_CLEANUP_DAYS[self.temp_cleanup.get().min(TEMP_CLEANUP_DAYS.len() - 1)];
        if cfg.general.temp_cleanup_days != days {
            cfg.general.temp_cleanup_days = days;
            changed = true;
        }

        // ── 设置页 · 录制提示「桌面倒计时横幅」──
        // 勾选态写回 `config.general.show_countdown`（录屏/GIF/录音共用）。
        if cfg.general.show_countdown != self.show_countdown.get() {
            cfg.general.show_countdown = self.show_countdown.get();
            changed = true;
        }

        // ── 虚拟键盘 · 直播捕获──
        // 三选一：面板存下标（`LiveMode::index`），写回前换回枚举；越界回「桌面」。
        let mode = crate::core::config::LiveMode::from_index(self.live_mode.get());
        if cfg.live.mode != mode {
            cfg.live.mode = mode;
            changed = true;
        }
        // 选择器给的是 RGBA，写回时 alpha 钉死 255：这块表面的透明在窗口捕获里本来就
        // 无效（捕获端出黑底），留个能调的 alpha 只会让人以为它有用。
        let picked = color_to_array(self.live_bg.get());
        let bg = [picked[0], picked[1], picked[2], 255];
        if cfg.live.bg != bg {
            cfg.live.bg = bg;
            changed = true;
        }

        // ── 设置页 · 系统「管理员权限启动」──
        // 勾选态写回 `config.general.admin_launch`；**下次启动**才生效（main.rs 消费），
        // 当前进程的权限不变。
        if cfg.general.admin_launch != self.admin_launch.get() {
            cfg.general.admin_launch = self.admin_launch.get();
            changed = true;
        }

        changed
    }

    /// 悬浮标卡片：开关 / 类型下拉（换类型整批重建参数单元）/ 参数按变化写回 `hover_params`
    /// / PNG 图片标识。与拖尾同一套"只留当前脚本"的清理纪律。
    fn apply_hover(&self, cfg: &mut Config) -> bool {
        let mut changed = false;
        // ── 悬浮标 ──
        // 卡片开关 → hover_enabled；类型下拉 → hover_type（换类型时整批重建参数单元）；
        // 参数单元只把**相对初值有变化**的键写回 hover_params[type]（未动的键留给脚本默认值，
        // 也保证“开面板不改任何东西”不会产生伪落盘）。
        if cfg.trail.hover_enabled != self.hover_enabled.get() {
            cfg.trail.hover_enabled = self.hover_enabled.get();
            changed = true;
        }
        let hover_id = self.hover_catalog.id_at(self.hover_type.get());
        // ★ 换脚本即刷新（用户口径）：配置里只保留**当前选中脚本**的参数。
        // 其余条目——换掉的、老配置残留的带前缀键、脚本已被删除的——一律整条删除。
        // 于是"切回来"也拿不到旧调参：每次选中都从脚本 schema 默认起步。
        if !hover_id.is_empty() {
            let before = cfg.trail.hover_params.len();
            // 只有内置 HoverDot 脚本允许裸 stem 键；包内完整路径 id 精确匹配，
            // 防止两个包里的同名光标皮肤互相清掉 / 串用参数（A22）。
            let bare_target = hover_id.strip_prefix("HoverDot/").unwrap_or(&hover_id);
            let allow_bare = !hover_id.starts_with("scripts/");
            cfg.trail.hover_params.retain(|k, _| {
                k == &hover_id
                    || (allow_bare && k.rsplit('/').next().is_some_and(|b| b == bare_target))
            });
            if cfg.trail.hover_params.len() != before {
                changed = true;
            }
        }
        if hover_id != *self.last_hover_type.borrow() {
            *self.last_hover_type.borrow_mut() = hover_id.clone();
            // 上面刚 prune 过，新选中脚本在配置里必然无键；这里显式传空表重建，
            // 单元 initial 即 schema 默认——语义就是"切换 = 刷新"。
            let cells = self
                .hover_catalog
                .schema_for(&hover_id)
                .iter()
                .map(|p| cell_from_param(p, &HashMap::new()))
                .collect::<Vec<_>>();
            self.hover_params.set(cells);
        }
        if cfg.trail.hover_type != hover_id {
            cfg.trail.hover_type = hover_id.clone();
            changed = true;
        }
        let mut hover_params_changed = false;
        for cell in self.hover_params.get() {
            let new_val: Value = match &cell {
                EffectParamCell::Float {
                    sig,
                    text,
                    min,
                    max,
                    step,
                    decimals,
                    ..
                } => {
                    // referee 现场读（`hover_extra` 的 entry 在 match 之后才建，这里
                    // 不能提前持有可变借用）；没有键就回退 initial（见 helper 注释）。
                    let empty = HashMap::new();
                    let stored = cfg.trail.hover_params.get(&hover_id).unwrap_or(&empty);
                    let q = float_param_sync(
                        stored,
                        cell.key(),
                        &cell,
                        sig,
                        text,
                        *min,
                        *max,
                        *step,
                        *decimals,
                    );
                    json_decimal(q, *decimals)
                }
                EffectParamCell::Int {
                    sig,
                    text,
                    min,
                    max,
                    ..
                } => {
                    let empty = HashMap::new();
                    let stored = cfg.trail.hover_params.get(&hover_id).unwrap_or(&empty);
                    let q =
                        float_param_sync(stored, cell.key(), &cell, sig, text, *min, *max, 0.0, 0);
                    json!(q.round() as i64)
                }
                EffectParamCell::Bool { sig, .. } => json!(sig.get()),
                EffectParamCell::Choice { sig, choices, .. } => {
                    json!(choices.get(sig.get()).cloned().unwrap_or_default())
                }
                EffectParamCell::Color { sig, alpha, .. } => json!(fmt_color(sig.get(), *alpha)),
                // 同上：音效/目录是击键音效专用，保持 match 穷尽。
                EffectParamCell::Sound { sig, choices, .. } => {
                    json!(choices.get(sig.get()).cloned().unwrap_or_default())
                }
                EffectParamCell::Folder { sig, .. } => json!(sig.get()),
                EffectParamCell::Image { sig, .. }
                | EffectParamCell::Str { sig, .. }
                | EffectParamCell::File { sig, .. }
                | EffectParamCell::Hotkey { sig, .. } => json!(sig.get()),
            };
            // ★ 判据统一走 `apply_param_value`：与配置现值对账（见那里的注释）。
            let hover_extra = cfg.trail.hover_params.entry(hover_id.clone()).or_default();
            if apply_param_value(hover_extra, &cell, new_val, cell.key()) {
                hover_params_changed = true;
            }
        }
        // 一张参数都没剩下就把整张空表摘掉，别在 config.json 里留 `"ruler": {}`。
        if cfg
            .trail
            .hover_params
            .get(&hover_id)
            .is_some_and(|m| m.is_empty())
        {
            cfg.trail.hover_params.remove(&hover_id);
        }
        if hover_params_changed {
            changed = true;
        }
        // PNG 图片样式：写回图片标识（文件名或绝对路径）。
        let hi = self.hover_image.get().trim().to_string();
        if cfg.trail.hover_image != hi {
            cfg.trail.hover_image = hi;
            changed = true;
        }
        changed
    }

    /// 点击效果（单卡：总开关 + 五键「关闭/效果」下拉，各自参数）→ `config.trail.ripple_*`。
    fn apply_ripple(&self, cfg: &mut Config) -> bool {
        let mut changed = false;
        // ── 点击效果（单卡：总开关 + 五键「关闭/效果」下拉，参数各自独立）──
        // 总开关先落（AND 闸：运行期把 master 乘进每键 enabled，见
        // `modules::trail::settings::from_config`）。
        let master = self.ripple_master.get();
        if cfg.trail.ripple_enabled != master {
            cfg.trail.ripple_enabled = master;
            changed = true;
        }
        for (i, key) in RIPPLE_KEYS.iter().enumerate() {
            let ks = &self.ripple[i];
            // ★ 先克隆出来在本地改，确实有变化才写回：`entry().or_default()` 会在
            // 配置原本没有这条绑定时**无条件插入**一条默认记录，却不置 `changed`
            // （内存被改、版本不 bump、也不落盘）。改为"有变化才 insert"。
            let had_entry = cfg.trail.ripple_bindings.contains_key(*key);
            let mut entry = cfg
                .trail
                .ripple_bindings
                .get(*key)
                .cloned()
                .unwrap_or_default();
            // 组合下拉：0 = 关闭（只关 enabled）；1.. = 目录效果。
            // ★ 关闭态沿用 `last_clickfx`（面板侧解析出的"当前脚本"，老配置 style 已在
            // 建模时解析）而不是 entry.script——这样关闭不回写空串、参数单元不被
            // `schema_for("")` 清空，"上次的效果"也留在配置里，重选即回。
            let script_id = if ks.combo.get() == 0 {
                ks.last_clickfx.borrow().clone()
            } else {
                let n = self.clickfx_catalog.display_names().len();
                self.clickfx_catalog
                    .id_at((ks.combo.get() - 1).min(n.saturating_sub(1)))
            };
            let mut key_changed = apply_ripple_key(ks, &mut entry, &script_id);
            if key_changed {
                changed = true;
            }
            // 选中脚本变化 → 整批重建参数单元。
            // ★ 只记录当前方案（用户口径）：换效果先**清空** script_params
            // 再从 schema 默认值重建。裸参数名共键的 map 若不清，ring 调过的 color
            // 会种进 thin 的初值（跨效果泄漏），切回 ring 还会复活旧调参——等于
            // 偷偷给每个效果记一套状态。换效果即弃；未动过的新参数也不落盘（写回
            // 只落相对初值有变化的键）。关闭（combo=0）不算换效果：script 与参数
            // 都保留（"关闭不丢上次的效果"，见上）。
            if script_id != *self.ripple[i].last_clickfx.borrow() {
                *self.ripple[i].last_clickfx.borrow_mut() = script_id.clone();
                entry.script_params.clear();
                let cells = self
                    .clickfx_catalog
                    .schema_for(&script_id)
                    .iter()
                    .map(|p| cell_from_param(p, &entry.script_params))
                    .collect::<Vec<_>>();
                self.ripple[i].clickfx_params.set(cells);
            }
            // 写回脚本参数（只写相对初值有变化的键，未动的键留给脚本默认值）。
            let mut cf_changed = false;
            for cell in self.ripple[i].clickfx_params.get() {
                let new_val: Value = match &cell {
                    EffectParamCell::Float {
                        sig,
                        text,
                        min,
                        max,
                        step,
                        decimals,
                        ..
                    } => {
                        let q = float_param_sync(
                            &entry.script_params,
                            cell.key(),
                            &cell,
                            sig,
                            text,
                            *min,
                            *max,
                            *step,
                            *decimals,
                        );
                        json_decimal(q, *decimals)
                    }
                    EffectParamCell::Int {
                        sig,
                        text,
                        min,
                        max,
                        ..
                    } => {
                        let q = float_param_sync(
                            &entry.script_params,
                            cell.key(),
                            &cell,
                            sig,
                            text,
                            *min,
                            *max,
                            0.0,
                            0,
                        );
                        json!(q.round() as i64)
                    }
                    EffectParamCell::Bool { sig, .. } => json!(sig.get()),
                    EffectParamCell::Choice { sig, choices, .. } => {
                        json!(choices.get(sig.get()).cloned().unwrap_or_default())
                    }
                    EffectParamCell::Color { sig, alpha, .. } => {
                        json!(fmt_color(sig.get(), *alpha))
                    }
                    // 同上：音效/目录是击键音效专用，保持 match 穷尽。
                    EffectParamCell::Sound { sig, choices, .. } => {
                        json!(choices.get(sig.get()).cloned().unwrap_or_default())
                    }
                    EffectParamCell::Folder { sig, .. } => json!(sig.get()),
                    EffectParamCell::Image { sig, .. }
                    | EffectParamCell::Str { sig, .. }
                    | EffectParamCell::File { sig, .. }
                    | EffectParamCell::Hotkey { sig, .. } => json!(sig.get()),
                };
                // ★ 只有"配置里没有这个键 && 值等于初值"才跳过（与 `apply_param_value`
                // 同一契约）。写成"等于初值就跳过"会让用户改走再改回来时，配置永久
                // 停在中间值：界面显示初值、脚本仍读旧值。
                if new_val == *cell.initial() && !entry.script_params.contains_key(cell.key()) {
                    continue;
                }
                if entry.script_params.get(cell.key()) != Some(&new_val) {
                    entry.script_params.insert(cell.key().to_string(), new_val);
                    cf_changed = true;
                    key_changed = true;
                }
            }
            if cf_changed {
                changed = true;
            }
            // 原本存在的条目原样写回（无变化也不会产生伪改动）；原本不存在时只有
            // 真有变化才插入 —— 避免"打开面板就多出五条空绑定"。
            if had_entry || key_changed {
                cfg.trail.ripple_bindings.insert((*key).to_string(), entry);
            }
        }
        changed
    }

    /// 点击声音（单卡：总开关 + 共享音量 + 五键「关闭/文件」下拉）→ `config.trail.sound_*`。
    fn apply_sound(&self, cfg: &mut Config) -> bool {
        let mut changed = false;
        // ── 点击声音（单卡：总开关 + 共享音量 + 五键「关闭/文件」下拉）──
        let sound_len = self.sound_catalog.display_names().len();
        // 共享音量：
        // 写五键 + legacy 字段保持同步。
        let vol = slider_pair_sync(
            &self.sound_volume,
            &self.sound_volume_text,
            cfg.trail.sound_volume as f32,
            0.0,
            100.0,
            1.0,
            0,
        )
        .round()
        .clamp(0.0, 100.0) as u32;
        // ★ 共享音量的"基准"必须与 `fromcfg` 的初值来源一致（第一个启用键，否则
        // legacy 字段）。只有用户真的把滑条拖离基准时才向五键广播；否则打开面板
        // 什么都不做，也会把老配置里各键不同的音量静默抹平并落盘。
        let baseline = cfg
            .trail
            .sound_bindings
            .values()
            .find(|s| s.enabled)
            .map(|s| s.volume)
            .unwrap_or(cfg.trail.sound_volume);
        let propagate_volume = vol != baseline;
        for (i, key) in BUTTON_KEYS.iter().enumerate() {
            let ks = &self.sound[i];
            // 与波纹同一纪律：先克隆、有变化才写回，不在无变化时凭空插入默认绑定。
            let had_entry = cfg.trail.sound_bindings.contains_key(*key);
            let mut entry = cfg
                .trail
                .sound_bindings
                .get(*key)
                .cloned()
                .unwrap_or_default();
            // 组合下拉：0 = 关闭（只关 enabled，保留 entry.file——"上次的声音"）；
            // 1.. = 目录文件（目录空时写空串，该键静音，而不是硬写不存在的名字）。
            let file = if ks.combo.get() == 0 {
                entry.file.clone()
            } else if sound_len == 0 {
                String::new()
            } else {
                self.sound_catalog
                    .id_at((ks.combo.get() - 1).min(sound_len - 1))
            };
            let mut key_changed = apply_sound_key(ks, &mut entry, &file);
            if propagate_volume && entry.volume != vol {
                entry.volume = vol;
                key_changed = true;
            }
            if key_changed {
                changed = true;
            }
            if had_entry || key_changed {
                cfg.trail.sound_bindings.insert((*key).to_string(), entry);
            }
        }
        if cfg.trail.sound_volume != vol {
            cfg.trail.sound_volume = vol;
            changed = true;
        }
        let master = self.sound_master.get();
        if cfg.trail.sound_enabled != master {
            cfg.trail.sound_enabled = master;
            changed = true;
        }
        changed
    }

    /// 击键回显（显示模式 / 字号 / 三色 / 位置 / 透明度 / 合并间隔 / 各快捷键）→ `config.key_display`。
    fn apply_key_display(&self, cfg: &mut Config) -> bool {
        let mut changed = false;
        // ── 击键回显 ──
        if cfg.key_display.enabled != self.enabled_key.get() {
            cfg.key_display.enabled = self.enabled_key.get();
            changed = true;
        }
        let k = &mut cfg.key_display;
        let pl = pick(PLACEMENTS, self.placement.get());
        if k.placement != pl {
            k.placement = pl;
            changed = true;
        }
        macro_rules! seti {
            ($field:ident, $expr:expr) => {{
                let v = $expr;
                if k.$field != v {
                    k.$field = v;
                    changed = true;
                }
            }};
        }
        macro_rules! setkf {
            ($field:ident, $expr:expr, $eps:expr) => {{
                let v = $expr;
                if (k.$field - v).abs() > $eps {
                    k.$field = v;
                    changed = true;
                }
            }};
        }
        // ☆ 偏移收敛：面板只露「水平偏移 / 垂直偏移」两根（与画中画
        // 放大同型），在这里按方位映射到旧的四字段：水平写到方位选中的
        // 那根（left 或 right），垂直写到 top/bottom 中的那根；对侧恒 0。
        // 落盘结构不动（老配置升级不丢值，四根各自的历史值继续存在）。
        // 三件套：基准取方位选中那根的配置现值（与信号初始化同源），
        // 对账走 `slider_pair_sync`（文本赢时配置跟文本）。
        let kd_pl = pick(PLACEMENTS, self.placement.get());
        let kd_left = kd_pl.ends_with("left");
        let kd_top = kd_pl.starts_with("top");
        let kd_h = slider_pair_sync(
            &self.offset_left,
            &self.offset_left_text,
            (if kd_left {
                k.left_offset
            } else {
                k.right_offset
            }) as f32,
            0.0,
            50.0,
            1.0,
            0,
        )
        .round() as i32;
        let kd_v = slider_pair_sync(
            &self.offset_bottom,
            &self.offset_bottom_text,
            (if kd_top {
                k.top_offset
            } else {
                k.bottom_offset
            }) as f32,
            0.0,
            50.0,
            1.0,
            0,
        )
        .round() as i32;
        seti!(top_offset, if kd_top { kd_v } else { 0 });
        seti!(bottom_offset, if kd_top { 0 } else { kd_v });
        seti!(left_offset, if kd_left { kd_h } else { 0 });
        seti!(right_offset, if kd_left { 0 } else { kd_h });
        seti!(
            popup_width,
            slider_pair_sync(
                &self.popup_width,
                &self.popup_width_text,
                k.popup_width as f32,
                5.0,
                50.0,
                1.0,
                0,
            )
            .round() as u32
        );
        setkf!(
            opacity,
            slider_pair_sync(
                &self.key_opacity,
                &self.key_opacity_text,
                k.opacity,
                0.05,
                1.0,
                0.01,
                2,
            ),
            1e-3
        );
        seti!(
            fade_delay,
            slider_pair_sync(
                &self.fade_delay,
                &self.fade_delay_text,
                k.fade_delay as f32,
                1.0,
                30.0,
                1.0,
                0,
            )
            .round() as u32
        );
        setkf!(
            merge_interval,
            slider_pair_sync(
                &self.merge_interval,
                &self.merge_interval_text,
                k.merge_interval,
                0.5,
                10.0,
                0.1,
                1,
            ),
            1e-3
        );
        seti!(
            font_size,
            slider_pair_sync(
                &self.font_size,
                &self.font_size_text,
                k.font_size as f32,
                8.0,
                72.0,
                1.0,
                0,
            )
            .round() as u32
        );
        for (field, sig) in [
            (&mut k.font_color, self.color_font),
            (&mut k.fun_color, self.color_fun),
            (&mut k.symbol_color, self.color_symbol),
            (&mut k.bg_color, self.color_bg),
        ] {
            let v = color_to_array(sig.get());
            if *field != v {
                *field = v;
                changed = true;
            }
        }
        let dm = pick(DISPLAY_MODES, self.display_mode.get());
        if k.display_mode != dm {
            k.display_mode = dm;
            changed = true;
        }
        // （旧「鼠标按键」开关已删：运行时由 display_mode 派生 show_mouse，
        // 见 key_display::settings::from_config——面板不再有这个信号。）
        changed
    }
}
