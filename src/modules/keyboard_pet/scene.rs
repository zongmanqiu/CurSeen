//! 场景组装绘制域（2026-12-13 自 mod.rs 拆出，单文件 3000 行门禁）。
//!
//! [`KeyboardPetModule::draw_parts`] 按 DDNet 官方层叠顺序组装一帧
//!（钩锁 → 武器与握手 → 人物 → 打字双手 → 头顶表情 → 键盘 → 粒子 → 气泡）；
//! [`KeyboardPetModule::draw_bubbles`] 是按键气泡的屏幕空间渲染。
//!
//! 子模块可访问 keyboard_pet 的私有字段/方法（同 tee.rs 先例）；
//! 方法改 `pub(super)` 供 mod.rs 的 `Module::draw` 入口调用。

use super::*;

use crate::core::geometry::{deskmat_extent, edge_inset, Point};
use std::sync::{Mutex, OnceLock};

/// 表情独立大小倍率（2026-12-14 用户反馈"表情有点大"）：`emote_scale` 乘在
/// `EMOTE_SIZE × base` 上，面板滑条 0.5~2.0；≤0 视为未设置回落 1.0
/// （归一化口径的唯一正本是 [`super::normalized_emote_scale`]，面板同口径）。
fn emote_scale_of(cfg: &crate::core::config::KeyboardPetSettings) -> f32 {
    super::normalized_emote_scale(cfg.emote_scale)
}

/// 气泡样式（全局独立的一套）：返回 `(底色, 文字色, 边框色, 边框粗细, 圆角)`。
///
/// ★ 纯函数、不读键盘风格、也不打日志：坏色串静默回落固定内建默认
/// （`KeyboardPetSettings::BUBBLE_*_DEFAULT`）——它每帧都跑，按帧刷 WARN 会把日志冲垮。
/// 边框粗细钳到 0–4px；圆角参考虚拟键盘风格口径（0–40px、随胶囊实际高度同比缩放），
/// 缩放后再钳到胶囊高的一半（即完整胶囊端）。
pub(super) fn bubble_style_of(
    cfg: &crate::core::config::KeyboardPetSettings,
) -> (Argb, Argb, Argb, f32, f32) {
    let parse = |raw: &str, fallback: &str| {
        Argb::parse_hex(raw)
            .or_else(|| Argb::parse_hex(fallback))
            .unwrap_or(Argb::TRANSPARENT)
    };
    let fill = parse(
        &cfg.bubble_fill,
        crate::core::config::KeyboardPetSettings::BUBBLE_FILL_DEFAULT,
    );
    let text = parse(
        &cfg.bubble_text,
        crate::core::config::KeyboardPetSettings::BUBBLE_TEXT_DEFAULT,
    );
    let border = parse(
        &cfg.bubble_border,
        crate::core::config::KeyboardPetSettings::BUBBLE_BORDER_DEFAULT,
    );
    let cap_h = super::bubble_cap_h(cfg);
    // 与键盘风格 `st.radius *= scale` 同口径：圆角按胶囊实际高度相对基准高的倍率缩放，
    // 这样字号把胶囊撑高时圆角也跟着放大，不会只剩四角圆角。
    let radius = cfg.bubble_radius.clamp(
        crate::core::config::KeyboardPetSettings::BUBBLE_RADIUS_RANGE.0,
        crate::core::config::KeyboardPetSettings::BUBBLE_RADIUS_RANGE.1,
    ) * (cap_h / super::pet_util::BUBBLE_BASE_CAP_H);
    (
        fill,
        text,
        border,
        cfg.bubble_border_width.clamp(0.0, 4.0),
        radius.clamp(0.0, cap_h * 0.5),
    )
}

/// 桌布「画不画、用什么颜色」的唯一判据：绘制（`draw_parts`）、取景（`record_live_env`）
/// 与贴底定位（`dest_rect`）共用同一份，免得定位按"有桌布"留了空间而绘制没画（或反过来）。
///
/// 关闭 / 空串 = 不画；非空但解析失败回落出厂色（一块本该存在的桌布不该因为一个坏字符串
/// 消失）；解析出 alpha=0 = 透明不画。
fn deskmat_color_of(cfg: &crate::core::config::KeyboardPetSettings) -> Option<Argb> {
    // 进程级去重状态：本函数每帧被绘制/取景/贴底多处调用，坏值不记住就会按帧刷 WARN。
    static WARNED: OnceLock<Mutex<Option<String>>> = OnceLock::new();
    let mut warned = match WARNED.get_or_init(|| Mutex::new(None)).lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    };
    let (mat, warn) = deskmat_color_decide(cfg, &mut warned);
    if warn {
        log::warn!("桌布颜色 {} 解析失败，回落出厂默认", cfg.deskmat_fill);
    }
    mat
}

/// [`deskmat_color_of`] 的纯决策部分：返回（颜色, 本次是否该告警）。
///
/// 拆出来是因为"同一个坏值只告警一次"的状态机必须能单测——日志本身在测试里
/// 不可断言，而每帧多处调用同一个坏值会按帧刷 WARN、把日志冲成一片。
pub(super) fn deskmat_color_decide(
    cfg: &crate::core::config::KeyboardPetSettings,
    warned: &mut Option<String>,
) -> (Option<Argb>, bool) {
    if !cfg.deskmat_enabled {
        return (None, false);
    }
    if cfg.deskmat_fill.trim().is_empty() {
        return (None, false);
    }
    match Argb::parse_hex(&cfg.deskmat_fill) {
        Some(mat) => ((mat.a() > 0).then_some(mat), false),
        None => {
            // 只有坏值变化时才再告警一次：同一个串在每帧多处调用里只留一条 WARN。
            let warn = warned.as_deref() != Some(cfg.deskmat_fill.as_str());
            if warn {
                *warned = Some(cfg.deskmat_fill.clone());
            }
            let mat = Argb::parse_hex(crate::core::config::KEYBOARD_PET_DESKMAT_FILL_DEFAULT)
                .unwrap_or(Argb::TRANSPARENT);
            ((mat.a() > 0).then_some(mat), warn)
        }
    }
}

impl KeyboardPetModule {
    /// 绘制一帧（DDNet tee 渲染模型）。
    ///
    /// 层叠照官方 `RenderHand → RenderTee`：钩锁链条 → 武器与握手（会被身体挡一部分）
    /// → 人物（后脚/身体/眼睛/前脚）→ 打字态双手 → 头顶表情。键盘板先画在人物下方。
    pub(super) fn draw_parts(&self, draw: &mut DrawList, config: &Config, skin: &PartsSkin, dest: Rect) {
        let scene = (skin.scene.0 as f32, skin.scene.1 as f32);
        let view = self.view(config);
        let mut p = paint::Painter::new(draw, dest, scene, view, &self.paints);
        // 工具同款几何：base=200 画布 px（人物尺寸只跟**宽度**走），脚底锚点
        // 0.72×410 是手位基准，不随键盘布局的长高变化。
        // ★ 人物比例（2026-12-09）：只缩放 base，脚底锚点用同一个 base 反解，
        // 因此人物变大/变小后仍贴键盘顶，不会悬空或陷进键盘。
        let base = TEE_BASE_PX * config.keyboard_pet.pet_scale.clamp(0.5, 5.0);
        let anim_scale = base / 64.0;
        // 人物**可见内容**最底部相对 tee 锚点 pos_y 的向下延伸（含 ANIM_BASE
        // 身体下沉 4 单位）。用 alpha 内容底边而不是贴图矩形底边：贴图自带透明
        // 留白，按矩形对齐会让可见人物悬空（tee-default 实测留白 ~16 动画单位）。
        let base_b_y = -4.0f32;
        let mut bottom_ext = 0.0f32;
        let kb_y = skin
            .kb_layout
            .as_ref()
            .map(|kb| scene.1 - kb.height - KB_BOTTOM_PAD)
            .unwrap_or(0.0);
        if skin.kb_layout.is_some() {
            let body_bottom = alpha_bottom_row(&skin.body.bmp) as f32;
            bottom_ext = (base_b_y
                + (body_bottom + 0.5 - skin.body.bmp.h as f32 / 2.0) * 64.0
                    / skin.body.bmp.h as f32)
                * anim_scale;
            for fr in skin.feet_rest.values() {
                let foot_bottom = alpha_bottom_row(&fr.baked) as f32;
                // ★ 分辨率归一：静止脚改用高分辨率源后 fr.baked.h / fr.bmp.w 都变大，
                // 这里必须乘 canonical 归一（脚 = 2 格 = 64px 宽），与绘制端 quad 的
                // `base/fr.bmp.w` 同口径——否则底边延伸随分辨率放大、人物整体上浮
                // （用户/测试实测 gap 从 1~3px 变 23px）。
                let norm = 64.0 / fr.bmp.w.max(1) as f32;
                let ext = base_b_y
                    + fr.y
                    + (foot_bottom + 0.5 - fr.baked.h as f32 / 2.0) * fr.s * norm;
                bottom_ext = bottom_ext.max(ext * anim_scale);
            }
        }
        let tee_rect = if skin.kb_layout.is_some() {
            // 可见内容底边与键盘边框线之间留一点缝：边框 stroke 是 1px 宽，
            // 贴死会让 tee 压住上边框、看起来像"陷进键盘"。
            // 「人物与键盘距离」（kb_gap_pct，人物高度 %）：正值拉开间隔，负值把
            // 键盘叠到脚上（人物下压）。乘 base 与人物/键盘比例天然同口径。
            let gap = config.keyboard_pet.kb_gap_pct.clamp(-200.0, 200.0) / 100.0 * base;
            let tee_y = kb_y - base - bottom_ext + 5.0 * anim_scale - TEE_KEYBOARD_GAP_PX - gap;
            Rect::new(0.0, tee_y, scene.0, base)
        } else {
            // 布局加载失败（没有键盘板）：沿用整块画布作为人物基座。
            Rect::new(0.0, 0.0, scene.0, scene.1)
        };
        // 鼠标整组随真实光标轻微平移（KuroCat 同款），键盘键不动；手落点也吃同一份
        // 位移，见下面的 `pressed_key_anchor`。
        let mouse_shift = self.mouse_shift();
        let compact = config.keyboard_pet.compact_keyboard;
        // 桌布（2026-12-15 用户口径）：键盘/鼠标区最底层的柔和垫子，让桌宠在透明
        // 覆盖层上不显悬浮。只画在最底层（人物/键盘/手/表情都在它之上，不受遮挡），
        // 且只在 keyboard_visible 时画——走动/睡眠收键盘时桌布一起收，不露空垫子。
        // ★ 尺寸与渐变（2026-12-22 用户口径）：四边统一外扩
        // min(布局宽, 布局高) * 5%（旧口径横 5% 宽、纵 min(5% 宽, 12% 高) 已废弃：
        // 宽键盘上下留白过大）；渲染用连续 SDF 渐变位图（paint::deskmat_glow_bitmap），
        // 四边都无阶梯。
        // 空串 = 用户显式关掉垫子（既定语义，见 `deskmat_default_is_transparent_and_toggleable`）；
        // 非空但解析失败才回落出厂色——一块本该存在的桌布不该因为一个坏字符串消失。
        if self.keyboard_visible() {
            if let (Some(kb), Some(mat)) = (
                skin.kb_layout.as_ref(),
                deskmat_color_of(&config.keyboard_pet),
            ) {
                let kb_x = (scene.0 - kb.width) / 2.0;
                let extra = deskmat_extent(kb.width, kb.height);
                // ★ 桌布四边都多探 extra，底沿落在场景底之外（KB_BOTTOM_PAD 只有 6）——
                // 这是设计尺寸，**不能**在这里裁短（`deskmat_switch_hides_it_and_extent_
                // scales_with_layout` 钉的四边统一外扩）。偏移为 0 时
                // 由 `dest_rect` 把整块内容上移 (bezel + extra) 来容纳它，完整桌布贴到屏幕底。
                let mat_rect = Rect::new(
                    kb_x - extra,
                    kb_y - extra,
                    kb.width + extra * 2.0,
                    kb.height + extra * 2.0,
                );
                let radius = kb.height * 0.14;
                // 衰减带收进留白内（0.9 留一点硬边余量），板外一圈才有实心段。
                let band = (extra * 0.9).max(4.0);
                // 与虚拟键盘同口径：桌布是板的最底一层，跟着「不透明度」一起透。
                p.push_alpha(crate::modules::virtual_keyboard::plate::PlateStyle::opacity(
                    &kb.style,
                ));
                p.deskmat_glow(mat_rect, radius, mat, band);
                p.pop_alpha();
            }
        }
        // 按键 → 双手各自落点（KuroCat 模式）。★ 鼠标键与键盘键同一套归属规则
        // （2026-12-15 用户口径）：离触发物近的手优先、近手正按别的键时换远手；
        // 左/右键落到对应键帽位（翻转手型 + 缩小），推鼠标（未按键）由下方
        // mouse_hover 分派给一手贴指示器中心（翻转手型、不缩小）。
        let mut hand_targets = skin
            .kb_layout
            .as_ref()
            .map(|kb| {
                let kb_x = (scene.0 - kb.width) / 2.0;
                self.hand_targets(kb, kb_x, kb_y, mouse_shift)
            })
            .unwrap_or([None, None]);
        // ★ 桌宠"调整后的手"（落键帽 / 垂身侧）在打字态出现——这套手的缩放到位
        // 是为击键专属调整的。其余状态按原版 DDNet：手由 draw_weapon 的官方 RenderHand
        // 表现（武器握把）；唯一例外是下方 gesture_hands：播放带 hand_left/hand_right
        // 轨道的纯关键帧待机手势时，把这对爪子临时请出来做动作。
        // ★ 只认状态机的 `Type`：按键后人物先走回中央，途中是 Wander/Run，此时不能摆
        // 出"双手落键帽"坐姿（用户实测：远处就摆好按键姿势很割裂）。`Type` 只在
        // tick_approach 到位后才设置。
        let show_hands = !self.sleeping.get()
            && self.jump_start.get() == 0.0
            && self.action.get() == KeyboardPetAction::Type;
        // ★ 待机手势（2026-12-20 修）：挥挥手 / 伸伸懒腰这类纯关键帧动作的 hand_left/right
        // 轨道过去只在 Type 才被 draw_tee_hands 消费——待机时手根本不画，于是只剩表情气泡、
        // 动作像没生效。这里在待机/旁观坐姿且当前动作带手部轨道时也把双手请出来做动作
        // （仍不参与打字落点；打字态走原 show_hands 路径）。
        let front_sitting = self.front_sitting();
        let unarmed_hands = self.unarmed.get()
            && !show_hands
            && !self.sleeping.get()
            && self.jump_start.get() == 0.0
            && self.action.get() != KeyboardPetAction::Type
            && self.actions.active_hand_tracks().iter().all(|&on| !on);
        let gesture_hands = !show_hands
            && !self.sleeping.get()
            && self.jump_start.get() == 0.0
            && self.actions.active_hand_tracks().iter().any(|&on| on);
        // 正面坐着一直要有双手：无手势时自然放在身侧；手势播放时继续用同一对真实手图做动作，不再凭空消失/淡出。
        let front_idle_hands = front_sitting
            && !show_hands
            && !self.sleeping.get()
            && self.jump_start.get() == 0.0
            && self.action.get() == KeyboardPetAction::Idle
            && self.actions.active_hand_tracks().iter().all(|&on| !on);
        let hand_alpha = if show_hands || unarmed_hands || front_idle_hands || (front_sitting && gesture_hands) {
            1.0
        } else {
            self.actions.gesture_hand_alpha(self.now_ms.get())
        };
        // ★ 身体侧身跟随"最近一次按键信号"（用户口径 2026-12-15 修正）：哪边有信号靠哪边。
        // 旧版取 hand_targets（手当前落点）是错的——鼠标一活跃，左手恒占鼠标件（键盘最右），
        // 身体就被长期拽向右侧，即使人在敲左边的键。改取 `pressed_key_anchor`——它与眼睛
        // 注视同一真源（last_key=最近按下且仍按着的键），只反映真实的"最近信号"：
        // 敲左键→偏左、敲右键→偏右、纯移鼠标不按键→无信号回正。
        const LEAN_MAX_DEG: f32 = 22.0;
        let tee_cx = scene.0 / 2.0;
        let lean_target = if show_hands {
            // 完整反应档：鼠标键走完整按键反应（含倾身）；仅手部跟随档：不倾、只落手。
            let lean_by_mouse = self.mouse_reaction.get().full_button_react();
            let anchor = skin.kb_layout.as_ref().and_then(|kb| {
                let kb_x = (scene.0 - kb.width) / 2.0;
                if lean_by_mouse {
                    self.pressed_key_anchor(kb, kb_x, kb_y, mouse_shift)
                } else {
                    self.pressed_keyboard_anchor(kb, kb_x, kb_y, mouse_shift)
                }
            });
            match anchor {
                Some((hx, _)) => body_lean_from_anchor(hx, tee_cx, scene.0, LEAN_MAX_DEG),
                None => 0.0, // 无按键信号：回正，不被鼠标位置拽偏
            }
        } else {
            0.0
        };
        let lean_prev = self.body_lean_deg.get();
        let lean_now = lean_prev + (lean_target - lean_prev) * 0.35;
        // 指数趋近永远到不了目标（idle 时差 0.01° 量级仍会每帧改 DrawList，破坏帧复用哈希）。
        // 0.01° 远小于 .round() 的 0.5° 像素量化阈值，吸附只省无用帧变化、不改落点。
        let lean_now = if (lean_target - lean_now).abs() < 0.01 {
            lean_target
        } else {
            lean_now
        };
        self.body_lean_deg.set(lean_now);
        // 钩锁链条画在人物**之前**（官方顺序：钩先于 tee，链在身后）。
        let hook_reach = self.draw_hook(&mut p, skin, tee_rect);
        let attacking = self.attack_now().is_some();
        // ★ 非打字态持武器；只有真正到达 `Type` 坐姿才收起武器、换成落键帽的双手。
        // 睡眠/钩锁照旧不持——唯一例外：本觉方案是「游戏持握(Hold)」时睡着也走官方持握。
        // 2026-12-21：纯关键帧待机手势（挥挥手/伸伸懒腰，gesture_hands）期间也收起武器，
        // 由 draw_tee 切成专用正面前坐姿，做完才恢复常驻武器。
        let sleep_hold = self.sleeping.get() && self.sleep_weapon.get() == tee::SleepWeapon::Hold;
        let carrying = (sleep_hold || !self.sleeping.get())
            && !self.unarmed.get()
            && self.action.get() != KeyboardPetAction::Type
            && !front_sitting
            && !gesture_hands
            && hook_reach.is_none();
        // ★ 官方层叠（players.cpp:846-866 `RenderHand` → `RenderTee`；teeview
        // `Canvas.merge` 顺序 weapon → hand → … → body）：**武器和握手画在人物之前**，
        // 被身体/脚挡住一部分——这就是游戏里"锤子挂在人物身后"的观感。
        if carrying {
            if attacking {
                self.draw_attack(&mut p, skin, tee_rect);
            } else {
                let switch = self.weapon_switch_anim();
                self.draw_held_weapon(&mut p, skin, tee_rect, self.held_weapon.get(), switch);
            }
        }
        // ★ 睡觉武器摆放（收起/侧靠/持握）：侧靠画在人物之前（身后），持握已由上方
        // carrying 路径走官方 draw_weapon（睡着手里也拿着），本觉方案入睡时已定
        //（随机或 JSON 固定，连续觉延续上一觉）。
        if self.sleeping.get() {
            let (ax, ay) = self.tee_pos(tee_rect);
            self.debug_sleep_anchor.set((ax, ay, tee_rect.h / 64.0));
            self.draw_sleep_weapon(&mut p, tee_rect, self.sleep_weapon.get());
        }
        self.draw_tee(&mut p, config, skin, tee_rect);
        // ★ 层级（2026-12-09 用户口径）：键盘在**脚和身体之上**（负距离把键盘叠到
        // 脚上时，键盘要盖住脚），但在**打字态双手之下**（手要看得见落在键帽上）。
        // 因此绘制顺序 = 身体/脚 → 键盘 → 双手。
        // ★ 走动/跑动时收起键盘（2026-12-09 用户口径）：这时候并不按键，键盘只是
        // 挡在人脚下；停下/打字再画回来。
        // ★ 同轮修正：只看 `action` 不够——跳起来（`Jump`）、跳完落地坐下（`Idle` 坐姿）
        // 都不在 Wander/Run 里，键盘就会在"明明在自由活动"的期间反复冒出来。判定改由
        // `free_roam` 这个粘住的标记承担，见 `keyboard_visible`。
        if self.keyboard_visible() {
            if let Some(kb) = skin.kb_layout.as_ref() {
                let kb_x = (scene.0 - kb.width) / 2.0;
                let origin = crate::core::geometry::Point::new(kb_x, kb_y);
                let show_legends = !compact && !config.keyboard_pet.bubble_takeover;
                if p.is_flat() {
                    // 平面路径：键位按 180° 翻转（桌宠在键盘对面），图例用翻转字符集。
                    kb.draw(
                        &mut p,
                        origin,
                        &self.held,
                        true,
                        mouse_shift,
                        self.move_dir.get(),
                        show_legends,
                        compact,
                    );
                } else {
                    // 3D 路径：键盘绕自身中心先转 180°，再与人物一起做场景旋转；
                    // 文字位图随键帽四边形采样，方向由四边形决定。
                    let pre = kb_pre_rotation(kb_x, kb_y, kb);
                    p.set_pre_rotation(pre.0, pre.1);
                    kb.draw(
                        &mut p,
                        origin,
                        &self.held,
                        false,
                        mouse_shift,
                        self.move_dir.get(),
                        show_legends,
                        compact,
                    );
                    p.clear_pre_rotation();
                }
            }
        }
        // 桌宠调整后的手**只服务打字态（第二大类坐姿）**：双手都在身前、各自跟随自己的
        // 键帽/鼠标落点（KuroCat 双手模式）；非打字态一律不画，手由官方 RenderHand 表现。
        // ★ 推鼠标跟随位（2026-12-16 翻转手型口径）：鼠标活跃**且未按任何鼠标键**时，
        // 离指示器近的手（忙则另一只）以翻转手型贴指示器中心（不缩小）；按鼠标键时
        // hand_targets 给对应键帽位（翻转手型 + 缩小），按键目标优先于跟随位。若某手
        // 只是松开后停留在旧键上（down=false），推鼠标立即把它带去指示器，不等停留窗。
        // 三档纯移动都让手跟随（仅手部跟随 / 按键时注视只跟手；完整反应另外还会把桌宠叫回/保持在键盘前）。
        let (mouse_hover_side, mouse_hover_pos) =
            if show_hands && self.mouse_hand_following() && !self.mouse_button_held() {
                skin.kb_layout
                    .as_ref()
                    .and_then(|kb| {
                        let kb_x = (scene.0 - kb.width) / 2.0;
                        self.mouse_hover(kb, kb_x, kb_y, mouse_shift)
                    })
                    .map_or((None, None), |(side, pos)| (Some(side), Some(pos)))
            } else {
                (None, None)
            };
        if let Some(side) = mouse_hover_side {
            if !self.hand_key_down.get()[side] {
                hand_targets[side] = None;
            }
        }
        let hover_targets = [
            if mouse_hover_side == Some(0) {
                mouse_hover_pos
            } else {
                None
            },
            if mouse_hover_side == Some(1) {
                mouse_hover_pos
            } else {
                None
            },
        ];
        self.draw_tee_hands(
            &mut p,
            skin,
            tee_rect,
            if show_hands { hand_targets[0] } else { None },
            if show_hands { hand_targets[1] } else { None },
            if show_hands {
                hover_targets
            } else {
                [None, None]
            },
            show_hands || gesture_hands || unarmed_hands || front_idle_hands,
            config.keyboard_pet.hand_press_flatten,
            hand_alpha,
        );
        // 官方表情（emoticons.png）：头顶浮起 + 摆动 + 淡出，盖在手之后。
        // 渲染口径 = players.cpp:908-936（2s 周期 / 0.1s 长出 / 末 0.2s 淡出 / 0.2s 摆动）。
        if let Some((sprite, lift_u, h_pop, alpha, wiggle_turns)) =
            self.emote_now(&config.keyboard_pet)
        {
            let (pos_x, pos_y) = self.tee_pos(tee_rect);
            // ★ 官方 `RenderQuadContainerAsSprite(…, 1.f, (64.f*h)/64.f)`：
            // quad 只按**高度**缩到 64·h，**宽度恒为 64**；中心 = `y − 23 − 32·h`
            // （底边钉在 y−23，从头顶往上长）。曾把宽度也乘 h（误读 `1.f` 这个
            // x 缩放参数，当成"同比缩成正方形"），长出期气泡比官方窄一半。
            // ★ 表情宽度固定 = EMOTE_SIZE × base，不随皮肤变（用户口径 2026-12-14）。
            // 旧版曾锚 `skin.body_fill`（换肤自动适配大小），但各皮肤圆球占格/切割不同，
            // 换肤就变大小很怪；改固定 0.62 = 老版默认皮肤观感，换任何皮肤都一样大。
            // ★ 同日追加独立倍率 emote_scale（面板「表情大小」滑条 0.5~2.0）：用户仍嫌
            // 大/小的可以自己调；≤0 回落 1.0。锚点/周期公式不变。
            let w = super::emote::EMOTE_SIZE * base * emote_scale_of(&config.keyboard_pet);
            let hgt = w * h_pop;
            if hgt > 1.0 {
                let cy = pos_y - (lift_u + 32.0 * h_pop) * anim_scale;
                if wiggle_turns.abs() > 1e-4 {
                    // 官方次序：先把精灵缩放成 64×64h 再旋转。平面视角交给 Canvas
                    // 旋转（image_rotated 内部只在 proj==None 时成功），3D 视角仍预烘后
                    // warp；两条路径都保持"先缩放、后旋转"。
                    let dest = Rect::new(pos_x - w / 2.0, cy - hgt / 2.0, w, hgt);
                    if !p.image_rotated(&sprite, dest, alpha, wiggle_turns) {
                        let (bmp, bw, bh) = rotate_scaled_bitmap(&sprite, wiggle_turns, w, hgt);
                        p.image_live(
                            &Rc::new(bmp),
                            Rect::new(pos_x - bw / 2.0, cy - bh / 2.0, bw, bh),
                            alpha,
                        );
                    }
                } else {
                    p.image(
                        &sprite,
                        Rect::new(pos_x - w / 2.0, cy - hgt / 2.0, w, hgt),
                        alpha,
                    );
                }
            }
        }
        // 粒子：官方效果画在人物/表情之上。请求在 tick 阶段入队，这里按 tee 几何展开。
        if let Some(sheet) = self.particle_sheet() {
            let (px, py) = self.tee_pos(tee_rect);
            let dir = self.dir.get();
            let mut ps = self.particles.borrow_mut();
            ps.flush(px, py, anim_scale, dir);
            ps.draw(&mut p, &sheet);
        }
        // 按键气泡触发（2026-12-15 二值化）：勾「气泡接管」= 文字整板隐藏、按键
        // 一律冒气泡；不勾 = 键帽文字总是显示、不冒气泡（旧"整板低于可读线才冒"
        // 的自动判据已删）。紧凑样式恒不印字，气泡照旧兜底。与生成端（mod.rs 按键
        // 入队）共用同一组布尔，不会再各算一套；绘制走 Painter 的屏幕空间原语，
        // 3D 视角下气泡永远正对用户。
        let legends_on = !compact && !config.keyboard_pet.bubble_takeover;
        if !legends_on {
            let kb_x = skin
                .kb_layout
                .as_ref()
                .map_or(0.0, |kb| (scene.0 - kb.width) / 2.0);
            self.draw_bubbles(&mut p, skin, kb_x, kb_y, dest, &config.keyboard_pet);
        }
        self.record_live_env(config, skin, &p, dest, tee_rect, scene, base, kb_y);
    }

    /// 记下直播（小窗 / 浏览器源）需要包住的矩形（屏幕 px），见 `live_env`。
    ///
    /// 全部取**最坏值**（不是本帧实测值），所以同一配置下逐帧一致 —— 窗子和浏览器源
    /// 不会因为人物正在跳、正在冒气泡而反复改变尺寸。
    ///
    /// 与 [`Self::content_bounds`] 的分工：那个是**桌面覆盖层缩窗**用的，四周 96px
    /// 粗估环 + 顶部留满整个气泡列；这里是**直播画面**用的，只留几何算得出来的真实
    /// 溢出。差出来的部分就是画面里肉眼可见的空白（2026-12-13 用户口径：气泡必须
    /// 保留，多余留白要去掉）。
    #[allow(clippy::too_many_arguments)] // 直播取景的输入面一一对应调用点，打包反而藏参数
    fn record_live_env(
        &self,
        config: &Config,
        skin: &PartsSkin,
        p: &paint::Painter<'_>,
        dest: Rect,
        tee_rect: Rect,
        scene: (f32, f32),
        base: f32,
        kb_y: f32,
    ) {
        // 与 `tee_pos` 同口径：动画单位 = 目标矩形高 / 64。
        let anim = tee_rect.h / 64.0;
        // 站立时的脚底（场景 y，不含跳跃）。
        let feet_y = tee_rect.y + tee_rect.h - 5.0 * anim;
        // 跳跃峰值：`tee_pos` 里 t(1-t)·4·30·anim 的极值 = 30·anim（整身一起抬）。
        let jump_up = 30.0 * anim;

        // ── 上沿：跳跃峰值 / 头顶表情 / 按键气泡列，三者取最低 ──
        let mut top = tee_rect.y - jump_up;
        if config.keyboard_pet.emotes {
            // 表情精灵底边钉在脚底上方 `lift + 32·h_pop`（h_pop ≤ 1），自身高
            // `EMOTE_SIZE × 身宽`（固定倍率 × emote_scale，见上方表情绘制段）。
            // 跳跃时它跟着人物一起抬。
            let es = emote_scale_of(&config.keyboard_pet);
            let emote_up = (super::emote::EMOTE_LIFT_U + 32.0) * anim
                + super::emote::EMOTE_SIZE * tee_rect.h * 0.5 * es;
            top = top.min(feet_y - jump_up - emote_up);
        }
        // 气泡上沿：右/左竖排从该侧键盘底沿向上冒整列，按最坏栈高预留；下方横排不占上沿
        // （它的气泡带在桌布底沿之下，单独计入下沿）。右/左竖排沿用现状，与档位无关。
        let bubble_top = skin.kb_layout.as_ref().map_or(f32::INFINITY, |kb| {
            let kb_x = (scene.0 - kb.width) / 2.0;
            match config.keyboard_pet.bubble_placement {
                crate::core::config::BubblePlacement::RightVertical => {
                    let br = p.scene_pt_to_screen(kb_x + kb.width, kb_y + kb.height);
                    br.y - super::bubble_stack_height(&config.keyboard_pet)
                }
                crate::core::config::BubblePlacement::LeftVertical => {
                    let bl = p.scene_pt_to_screen(kb_x, kb_y + kb.height);
                    bl.y - super::bubble_stack_height(&config.keyboard_pet)
                }
                crate::core::config::BubblePlacement::BottomHorizontal => f32::INFINITY,
            }
        });

        // ★ 桌布（与上面 `draw_parts` 里的 mat_rect 同一份几何）：四边统一外扩
        // min(布局宽, 布局高) * 5%，四边都探在键盘板之外。包的底沿若只取
        // scene.1（键盘板场景底），extra > KB_BOTTOM_PAD 时桌布下缘就被直播窗裁掉
        // （用户报"垂直偏移 0 时底部截断"）。这里把整块桌布的屏幕范围并进信封；
        // 超出虚拟桌面的部分由下面的屏幕钳制裁掉——`dest_rect` 的贴底留白已保证
        // 偏移为 0 时完整桌布仍在屏幕内，这里不得再把桌布裁短来迁就旧包络。
        let mat_extent = skin.kb_layout.as_ref().and_then(|kb| {
            // 与绘制门控同源：桌布只在键盘可见、且配置真的会画出颜色时才扩边。
            if !self.keyboard_visible() || deskmat_color_of(&config.keyboard_pet).is_none() {
                return None;
            }
            let extra = deskmat_extent(kb.width, kb.height);
            let kb_x = (scene.0 - kb.width) / 2.0;
            let mat = Rect::new(
                kb_x - extra,
                kb_y - extra,
                kb.width + extra * 2.0,
                kb.height + extra * 2.0,
            );
            // 四角全投：透视下左上/右下不是极值（偏航/俯仰时另两角会探出去），
            // 只投这两角会让直播画面裁掉桌布边缘。
            let (x0, y0, x1, y1) = quad_bounds(&projected_rect(p, mat, None));
            Some((x0, y0, x1, y1))
        });

        // ★ 下方横排气泡带（与 draw_bubbles / dest_rect 的 bubble_lift 同源）：整组已为它
        // 常驻上移，这里把桌布底沿之外那一行气泡的底边（含间距/安全余量）并进取景下沿。
        // 取最坏值（不论此刻有没有气泡），逐帧稳定、不裁气泡。
        let bubble_bottom = skin.kb_layout.as_ref().and_then(|kb| {
            if !config.keyboard_pet.bubble_placement.is_bottom()
                || !super::bubbles_enabled(&config.keyboard_pet)
            {
                return None;
            }
            let kb_x = (scene.0 - kb.width) / 2.0;
            let (_, dock_y) = Self::bubble_dock(p, kb, kb_x, kb_y, &config.keyboard_pet);
            Some(dock_y + super::bubble_row_height(&config.keyboard_pet))
        });

        // ── 横向：场景中心 ± (活动范围 + 半个身宽 + 武器/钩锁探出) ──
        // 活动范围走 `activity_range_of`（与 tick 同一份口径），**不能**读
        // `self.activity_range`——那个由 tick 写入，首帧还是 0，信封会先窄后宽地抖一下。
        // 探出取 0.3 身宽：实测 0.2 时右沿只剩 3px 余量（武器/动画帧的极限姿态比
        // 静止那帧更宽），太薄，下一个人物帧就可能切到手指/武器。
        let act = Self::activity_range_of(&config.keyboard_pet, scene.0);
        let half = act + base * 0.5 + base * 0.3;
        let cx = scene.0 / 2.0;

        let l = p.scene_pt_to_screen(cx - half, top);
        let r = p.scene_pt_to_screen(cx + half, top);
        let b = p.scene_pt_to_screen(cx, scene.1);

        // 抗锯齿 + 1px 描边。
        let pad = 6.0;
        let x0 = (dest.x.min(l.x).min(mat_extent.map_or(f32::INFINITY, |m| m.0)) - pad).floor() as i32;
        let y0 = (dest.y.min(l.y).min(bubble_top).min(mat_extent.map_or(f32::INFINITY, |m| m.1))
            - pad)
            .floor() as i32;
        let x1 = ((dest.x + dest.w).max(r.x).max(mat_extent.map_or(f32::NEG_INFINITY, |m| m.2))
            + pad)
            .ceil() as i32;
        let y1 = ((dest.y + dest.h)
            .max(b.y)
            .max(mat_extent.map_or(f32::NEG_INFINITY, |m| m.3))
            .max(bubble_bottom.unwrap_or(f32::NEG_INFINITY))
            + pad)
            .ceil() as i32;
        // 与 `content_bounds` 同一口径裁到虚拟桌面：窗外的内容本来也看不见。
        let sx1 = self.screen.x + self.screen.w;
        let sy1 = self.screen.y + self.screen.h;
        let x0 = x0.max(self.screen.x).min(sx1);
        let y0 = y0.max(self.screen.y).min(sy1);
        let x1 = x1.min(sx1).max(x0);
        let y1 = y1.min(sy1).max(y0);
        if x1 <= x0 || y1 <= y0 {
            self.live_env.set(None);
            return;
        }
        self.live_env.set(Some(ScreenRect {
            x: x0,
            y: y0,
            w: x1 - x0,
            h: y1 - y0,
        }));
    }

    /// 下方横排气泡的停靠锚：返回 `(横排中心屏幕 x, 桌布/键帽可见底沿屏幕 y)`。
    ///
    /// 停靠线取**桌布外沿底**（桌布启用时）；关闭桌布时退回键帽可见内容底（键盘板含 bezel，
    /// 内容底在板底之上一个 bezel）。3D 投影下取整个停靠矩形四角投影包围盒的底沿与横向中心，
    /// 与键盘绘制的 180° 预旋转同一份几何，保证整行在有投影时也不压桌布。
    /// 绘制（draw_bubbles）、取景（record_live_env）与贴底上移（dest_rect 的 bubble_lift）同源。
    pub(super) fn bubble_dock(
        p: &paint::Painter<'_>,
        kb: &board::PetBoard,
        kb_x: f32,
        kb_y: f32,
        cfg: &crate::core::config::KeyboardPetSettings,
    ) -> (f32, f32) {
        let extra = deskmat_extent(kb.width, kb.height);
        let dock = if deskmat_color_of(cfg).is_some() {
            Rect::new(
                kb_x - extra,
                kb_y - extra,
                kb.width + extra * 2.0,
                kb.height + extra * 2.0,
            )
        } else {
            let bezel = board::BEZEL_U * kb.unit;
            Rect::new(
                kb_x + bezel,
                kb_y + bezel,
                (kb.width - bezel * 2.0).max(1.0),
                (kb.height - bezel * 2.0).max(1.0),
            )
        };
        let (x0, _, x1, y1) =
            quad_bounds(&projected_rect(p, dock, Some(kb_pre_rotation(kb_x, kb_y, kb))));
        ((x0 + x1) / 2.0, y1)
    }

    /// 按键气泡：键帽胶囊在键盘/桌布外沿的停靠位置冒泡（右侧竖排[默认] / 左侧竖排 / 下方横排）。
    ///
    /// ★ 绘制在**屏幕空间**（2026-12-11 用户口径：气泡文字是给用户看的，不该跟着
    /// 3D 旋转变形）——锚点取键盘右缘的**投影屏幕位置**（贴住键盘），尺寸/槽位/
    /// 错落全部屏幕 px，绘制走 Painter 的 `*_screen` 原语绕过场景投影；3D 视角下
    /// 气泡永远正对用户、保持可读。其余口径不变：新气泡在键盘底部、旧的往上排
    /// （槽位按出生顺序固定，淡出时不跳位），横向错落由出生时刻派生（弹出小随机、
    /// 被顶起后水平位置/旋转不变），上浮 < 槽间隔防追尾；右缘钳回桌宠窗口内。
    pub(super) fn draw_bubbles(
        &self,
        p: &mut paint::Painter,
        skin: &PartsSkin,
        kb_x: f32,
        kb_y: f32,
        dest: Rect,
        cfg: &crate::core::config::KeyboardPetSettings,
    ) {
        let Some(kb) = skin.kb_layout.as_ref() else {
            return;
        };
        let now = self.now_ms.get();
        let mut bubbles = self.bubbles.borrow_mut();
        bubbles.retain(|(_, t)| now - *t < self.bubble_life_ms.get());
        // 档位可调的气泡数量：只画最新的 `bubble_max` 颗（1~10，出厂 5）。面板把数量调小后
        // 即使此刻没有新按键入队，下一帧也立即只保留最新几颗，不残留旧上限的数量。
        let cap = super::config_bubble_max(cfg);
        if bubbles.len() > cap {
            let overflow = bubbles.len() - cap;
            bubbles.drain(0..overflow);
        }
        if bubbles.is_empty() {
            return;
        }

        // ★ 尺寸机制（2026-12-10 定稿，2026-12-22 改口径）：气泡与键帽几何**完全解耦**。
        // 胶囊高由全局整体倍率决定（字号只做防裁字下限），胶囊宽 = 文案 advance + 留白；
        // “气泡多大”与“文字多大”是两个独立配置。屏幕空间绘制后这些值就是最终值。
        let font = super::bubble_font_px(cfg);
        let cap_h = super::bubble_cap_h(cfg);
        // 全局独立的样式来源：不读当前键盘风格，切风格时气泡外观不变。
        let (fill_col, text_col, border_col, border_w, radius) = bubble_style_of(cfg);
        let is_space = |s: &str| s == "␣";
        let cap_w = |s: &str| Self::bubble_cap_width(s, font, cap_h);
        let slot_step = cap_h * 1.3;
        let placement = cfg.bubble_placement;

        // ── 停靠位置（2026-12-20 三选一）──
        // 右/左竖排：锚在该侧键盘缘的投影屏幕位置，一列从下往上冒（右侧为现状默认）。
        // 下方横排：固定停在桌布底沿之外的预留带里，居中一行；见下方 `row_*`。
        let vertical = !placement.is_bottom();
        // 键盘在 3D 路径下带 180° 预旋转（桌宠坐在键盘对面）：锚点必须用同一份投影
        // 四角的包围盒，而不是未翻转的 kb_x / kb_x+宽 两条边——翻转后它们对应的是
        // 另一侧与上沿（竖排基线会偏高、右列尤甚）。
        let (kb_x0, _, kb_x1, kb_y1) = quad_bounds(&projected_rect(
            p,
            Rect::new(kb_x, kb_y, kb.width, kb.height),
            Some(kb_pre_rotation(kb_x, kb_y, kb)),
        ));
        let anchor_x = if vertical {
            if placement == crate::core::config::BubblePlacement::RightVertical {
                kb_x1 + cap_h * 0.55
            } else {
                kb_x0 - cap_h * 0.55
            }
        } else {
            0.0
        };
        let mut slot_y = if vertical { kb_y1 - cap_h * 0.5 } else { 0.0 };
        // 横排布局（仅下方横排使用）：旧→新从左到右、新键加在右端；每颗的槽位中心按
        // **名义宽度**（pop=1）预先算好、固定不动——弹出缩放只缩自己，不挤动别人。
        let mut row_cy = 0.0f32;
        let mut row_centers: Vec<f32> = Vec::new();
        if !vertical {
            let gap_x = cap_h * 0.3;
            let max_row_w = (dest.w - 12.0).max(1.0);
            // 数量上限之外再受一行可用宽度约束：总宽超界时从最旧一颗丢起，绝不换行/压字号。
            loop {
                if bubbles.len() <= 1 {
                    break;
                }
                let total: f32 = bubbles
                    .iter()
                    .enumerate()
                    .map(|(i, (label, _))| cap_w(label) + if i > 0 { gap_x } else { 0.0 })
                    .sum();
                if total <= max_row_w {
                    break;
                }
                bubbles.remove(0);
            }
            let widths: Vec<f32> = bubbles.iter().map(|(label, _)| cap_w(label)).collect();
            let total: f32 =
                widths.iter().sum::<f32>() + gap_x * widths.len().saturating_sub(1) as f32;
            let (dock_cx, dock_y) = Self::bubble_dock(p, kb, kb_x, kb_y, cfg);
            // 居中在键盘/桌布底边正下方；整行钳回目标矩形内（单颗超宽极端情况则居中）。
            let center_x = if total <= max_row_w {
                dock_cx.clamp(
                    dest.x + total / 2.0 + 4.0,
                    dest.x + dest.w - total / 2.0 - 4.0,
                )
            } else {
                dest.x + dest.w / 2.0
            };
            // 一行胶囊名义顶 = 桌布底沿 + gap；不随年龄纵向漂移（只弹出/淡出 + 微小错落）。
            row_cy = dock_y + super::bubble_row_gap(cfg) + cap_h * 0.5;
            let mut x = center_x - total / 2.0;
            row_centers.reserve(widths.len());
            for w0 in &widths {
                row_centers.push(x + *w0 / 2.0);
                x += *w0 + gap_x;
            }
        }
        // 竖排的水平钳制：整颗始终留在目标矩形内（单颗比目标矩形还宽的极端情况居中）。
        let clamp_cx = |cx: f32, w: f32| -> f32 {
            let min_cx = dest.x + w / 2.0 + 4.0;
            let max_cx = dest.x + dest.w - w / 2.0 - 4.0;
            if min_cx <= max_cx {
                cx.clamp(min_cx, max_cx)
            } else {
                dest.x + dest.w / 2.0
            }
        };

        // ★ 从**最新**往最旧排槽位：base_y 是键盘底部，槽位依次往上。
        // bubbles 是 push 顺序（尾=最新），必须逆序迭代才能让新键气泡落在最底部、
        // 旧气泡被顶到上面——"从下往上冒"。正序迭代会把新气泡排到最上面（旧bug）。
        // 槽位只由"比它新的气泡个数"决定，故新键到来时旧气泡整体上移一格、
        // 淡出最早那颗时其余槽位不动（不跳位）。
        for (i, (label, born)) in bubbles.iter().enumerate().rev() {
            let age = (now - *born) as f32;
            let t = (age / self.bubble_life_ms.get() as f32).clamp(0.0, 1.0);
            // 弹出缩放：前 11% 从 0.62 弹到 1（带一点过冲的观感），末 24% 轻微收缩。
            let pop = if t < 0.11 {
                0.62 + (t / 0.11) * 0.38
            } else if t > 0.76 {
                1.0 - ((t - 0.76) / 0.24) * 0.1
            } else {
                1.0
            };
            // 末 28% 淡出；前段全不透明，确保键名看清。
            let alpha = if t < 0.72 {
                1.0
            } else {
                (1.0 - (t - 0.72) / 0.28).clamp(0.0, 1.0)
            };
            if alpha <= 0.0 {
                if vertical {
                    slot_y -= slot_step;
                }
                continue;
            }

            let w = cap_w(label) * pop;
            let h = cap_h * pop;
            // 确定性微旋转（±2.25°）与随机错落：由**出生时刻**派生（不含槽位）——出生即定，
            // 被顶起后位置/旋转保持不变（用户拍板 2026-12-11）；每次弹出的落点在小范围内
            // 随机（黄金比混淆让相邻毫秒也产生可见差异）。竖排用作横向错落，横排用作小幅
            // 纵向错落（横排的横向槽位由名义宽度固定，不能被随机量挤乱）。
            let seed = (*born as u64).wrapping_mul(0x9E37_79B9);
            let rot = (((seed & 0xFFFF) as f32 / 65535.0) - 0.5) * 4.5;
            let jitter = ((((seed >> 16) & 0xFFFF) as f32 / 65535.0) - 0.5) * cap_h * 0.7;
            let (cx, cy) = if vertical {
                let up = t * cap_h * 0.9; // 随年龄继续上浮（纵向冒），幅度 < 槽间隔防追尾
                let raw_x = if placement == crate::core::config::BubblePlacement::RightVertical {
                    anchor_x + w / 2.0 + jitter
                } else {
                    anchor_x - w / 2.0 + jitter
                };
                let cy = slot_y - up;
                slot_y -= slot_step;
                (clamp_cx(raw_x, w), cy)
            } else {
                let cx = row_centers.get(i).copied().unwrap_or(dest.x + dest.w / 2.0);
                (clamp_cx(cx, w), row_cy + jitter * 0.35)
            };
            let r = Rect::new(cx - w / 2.0, cy - h / 2.0, w, h);

            // ★ 气泡：纯色 + 边框 + 文字三层，不要底部 3D 阴影（用户口径）。
            // ★ 样式来自全局独立的 `keyboard_pet.bubble_*`（2026-12-22 用户拍板），
            // 不再承接键帽风格：切键盘风格时气泡外观保持不变。
            // ★ 颜色自带 alpha × 动画淡出 alpha（2026-12-12 修复口径）：颜色 alpha
            // 参与合成，不被动画 alpha 覆盖成全不透明。
            let col_a = |c: Argb| ((c.a() as f32 / 255.0) * alpha * 255.0).round() as u8;
            let face = fill_col.with_alpha(col_a(fill_col));
            let edge = border_col.with_alpha(col_a(border_col));
            let pts = paint::Painter::rotated_round_rect_points_screen(r, radius, rot);
            p.fill_poly_screen(&pts, face);
            if border_w > 0.0 && edge.a() > 0 {
                p.stroke_poly_screen(&pts, border_w, edge);
            }

            if is_space(label) {
                // 空格画一个 ␣ 形（底横 + 两端短竖），比塞字符更清晰。字色走配置。
                // 几何按字号派生（见 space_glyph_size），不与胶囊 w/h 纠缠。
                let bar = text_col.with_alpha(col_a(text_col));
                let (gw, gh, sw) = Self::space_glyph_size(font, pop);
                let (l, r) = (cx - gw / 2.0, cx + gw / 2.0);
                let (top, bot) = (cy - gh / 2.0, cy + gh / 2.0);
                let pt = |x: f32, y: f32| crate::core::geometry::Point::new(x, y);
                // 底横
                p.fill_poly_screen(
                    &[pt(l, bot - sw), pt(r, bot - sw), pt(r, bot), pt(l, bot)],
                    bar,
                );
                // 两端短竖
                p.fill_poly_screen(&[pt(l, top), pt(l + sw, top), pt(l + sw, bot), pt(l, bot)], bar);
                p.fill_poly_screen(&[pt(r - sw, top), pt(r, top), pt(r, bot), pt(r - sw, bot)], bar);
            } else {
                let fg = text_col.with_alpha(col_a(text_col));
                p.text_in_box_screen(r, label, font * pop, fg);
            }
        }
    }
}

/// 身体侧身量：由"最近按键落点"的 x 相对 tee 中心的带符号偏移算角度。
/// 偏移按 scene 宽 1/4 归一化后钳到 ±1，再映射到 ±max_deg。
/// 符号 = 落点方向（负=视觉左，正=视觉右）。落点在中心→0。
pub(super) fn body_lean_from_anchor(anchor_x: f32, tee_cx: f32, scene_w: f32, max_deg: f32) -> f32 {
    let off = (anchor_x - tee_cx) / (scene_w / 4.0);
    off.clamp(-1.0, 1.0) * max_deg
}

/// 键盘 3D 路径的局部 180° 预旋转（桌宠坐在键盘对面）：绕键盘自身中心。
/// 绘制与气泡锚点/停靠线必须吃同一份，否则锚点落在未翻转的边上。
fn kb_pre_rotation(kb_x: f32, kb_y: f32, kb: &board::PetBoard) -> (f32, (f32, f32)) {
    (180.0, (kb_x + kb.width / 2.0, kb_y + kb.height / 2.0))
}

/// 场景矩形四角 → 屏幕点（顺序：左上、右上、右下、左下）。
/// `pre` 为 `Some` 时叠键盘的局部预旋转（只在 3D 投影下生效，平面路径忽略）。
fn projected_rect(
    p: &paint::Painter<'_>,
    r: Rect,
    pre: Option<(f32, (f32, f32))>,
) -> [Point; 4] {
    let at = |x: f32, y: f32| match pre {
        Some((deg, pivot)) => p.scene_pt_to_screen_with_pre(x, y, deg, pivot),
        None => p.scene_pt_to_screen(x, y),
    };
    [
        at(r.x, r.y),
        at(r.x + r.w, r.y),
        at(r.x + r.w, r.y + r.h),
        at(r.x, r.y + r.h),
    ]
}

/// 四点的屏幕包围盒 `(x0, y0, x1, y1)`。
fn quad_bounds(q: &[Point; 4]) -> (f32, f32, f32, f32) {
    q.iter().fold(
        (f32::MAX, f32::MAX, f32::MIN, f32::MIN),
        |(x0, y0, x1, y1), p| (x0.min(p.x), y0.min(p.y), x1.max(p.x), y1.max(p.y)),
    )
}

impl KeyboardPetModule {
    pub(super) fn dest_rect(&self, cfg: &Config) -> Rect {
        let Some(skin) = &self.skin else {
            return Rect::ZERO;
        };
        let (cw, ch) = skin.scene;
        if cw == 0 || ch == 0 {
            return Rect::ZERO;
        }
        let pet = &cfg.keyboard_pet;
        let vk = &cfg.virtual_keyboard;
        let sw = self.screen.w.max(1) as f32;
        let sh = self.screen.h.max(1) as f32;
        let left = vk.placement.ends_with("left");
        let top = vk.placement.starts_with("top");
        // 旧桌宠 margin 只在旧配置迁移里落到 legacy_margin_px；绘制端已知屏幕尺寸，
        // 按 placement 对应的边叠加像素边距。新配置为 0，不改变现行定位。
        let legacy_margin = vk.legacy_margin_px.clamp(0, 4096) as f32;
        let right_off = sw * vk.right_offset.clamp(0.0, 50.0) / 100.0
            + if left { 0.0 } else { legacy_margin };
        let left_off = sw * vk.left_offset.clamp(0.0, 50.0) / 100.0
            + if left { legacy_margin } else { 0.0 };
        let bottom_off = sh * vk.bottom_offset.clamp(0.0, 50.0) / 100.0
            + if top { 0.0 } else { legacy_margin };
        let top_off = sh * vk.top_offset.clamp(0.0, 50.0) / 100.0
            + if top { legacy_margin } else { 0.0 };
        // ★ 桌宠自己的偏移（面板「位置」子卡，占屏幕宽/高的 -25~25%）：
        // 出厂 0 时与旧版逐字节一致；非零时只平移桌宠场景的落点，不改键盘板几何。
        // 这一项此前在 config/UI 里读写，但绘制端从未消费——滑条调了完全没反应。
        let pet_ox = sw * pet.offset_x_pct.clamp(-25.0, 25.0) / 100.0;
        let pet_oy = sh * pet.offset_y_pct.clamp(-25.0, 25.0) / 100.0;
        // ★ 下方横排气泡带（2026-12-20）：整组内容为它**永久**上移一条带的高度，气泡永远
        // 落在桌布底沿之外、屏幕之内（哪怕垂直偏移=0，也不会出屏被截）。只有气泡真的会冒
        // （接管键帽文字或紧凑样式）且有键盘板时才预留；无气泡时带留空，键盘不忽上忽下。
        let bubble_lift = if pet.bubble_placement.is_bottom()
            && super::bubbles_enabled(pet)
            && skin.kb_layout.is_some()
        {
            super::bubble_row_height(pet)
        } else {
            0.0
        };
        // 统一键盘：键盘板在屏幕上的矩形由统一配置（布局/风格单位 × dpi + placement/offset）
        // 唯一决定，桌宠场景按「场景里的键盘板局部矩形 → 该屏幕矩形」反解，
        // 保证切换「仅键盘 / 键盘 + Tee」时键盘板位置与大小不跳变。
        if let (Some(kb), Some(cfg_unit)) = (skin.kb_layout.as_ref(), self.shared_kb_unit()) {
            let bezel = board::BEZEL_U * kb.unit;
            let content_w = (kb.width - bezel * 2.0).max(1.0);
            let content_h = (kb.height - bezel * 2.0).max(1.0);
            let ratio = kb.unit / cfg_unit.max(0.001);
            let dpi = crate::platform::display::dpi_scale();
            let target_w = content_w / ratio * dpi;
            let target_h = content_h / ratio * dpi;
            // ★ 贴边补偿（与 virtual_keyboard::geom 同口径）：桌布四边统一外扩，
            // 所以按 placement 的对应边都让出「外扩 + 描边余量」，而不是只扣底边。
            // 偏移已盖住外扩时不再平移（不改变桌面/中心附近的摆放）。
            //
            // 桌宠的键盘板 `kb` 含上下各一个 bezel：键帽内容边到桌布外沿的距离
            // = bezel + extra（场景单位），乘 scale 得屏幕像素。桌布不开时只有描边余量。
            let scale = target_w / content_w;
            let canvas_extra_y = deskmat_extent(kb.width, kb.height);
            let mat_overhang = if deskmat_color_of(pet).is_some() {
                (bezel + canvas_extra_y) * scale
            } else {
                0.0
            };
            let stroke_pad = kb.style.border_w().max(0.5) + 2.0;
            let pad = mat_overhang + stroke_pad;
            let tx = if left {
                self.screen.x as f32 + left_off + edge_inset(pad, left_off) + pet_ox
            } else {
                self.screen.x as f32 + sw - target_w - right_off - edge_inset(pad, right_off)
                    + pet_ox
            };
            let ty = if top {
                self.screen.y as f32 + top_off + edge_inset(pad, top_off) + pet_oy
            } else {
                self.screen.y as f32 + sh - target_h - bottom_off - edge_inset(pad, bottom_off)
                    + pet_oy
                    - bubble_lift
            };
            let scene_h = ch as f32;
            let lx = (cw as f32 - kb.width) / 2.0 + bezel;
            let ly = scene_h - kb.height - KB_BOTTOM_PAD + bezel;
            return Rect::new(
                tx - lx * scale,
                ty - ly * scale,
                cw as f32 * scale,
                scene_h * scale,
            );
        }
        // 测试注入的 legacy 样式（无共享 VkConfig 单位）：沿用按场景宽占比的旧定位。
        let pct = pet.width_pct.clamp(5.0, 100.0) / 100.0;
        let w = (sw * pct).round().max(16.0);
        let h = (w * ch as f32 / cw as f32).round().max(16.0);
        let scale = w / cw as f32;
        // 桌布外沿超出**场景矩形**的量（场景单位 → 屏幕 px）：键盘在场景里居中，
        // 上/左右各有留白，只有留白小于桌布外扩的那条边才需要补偿；底边是
        // `extra - KB_BOTTOM_PAD`（场景底只在板下留 6px）。与共享分支同一判据：
        // 偏移已盖住外扩就不平移。
        let (side_over, top_over, bottom_over) = skin
            .kb_layout
            .as_ref()
            .filter(|_| deskmat_color_of(pet).is_some())
            .map_or((0.0, 0.0, 0.0), |kb| {
                let extra = deskmat_extent(kb.width, kb.height);
                let side_margin = ((cw as f32 - kb.width) / 2.0).max(0.0);
                let top_margin = (ch as f32 - kb.height - KB_BOTTOM_PAD).max(0.0);
                (
                    (extra - side_margin).max(0.0) * scale,
                    (extra - top_margin).max(0.0) * scale,
                    (extra - KB_BOTTOM_PAD).max(0.0) * scale,
                )
            });
        let stroke_pad = skin
            .kb_layout
            .as_ref()
            .map_or(0.0, |kb| kb.style.border_w().max(0.5) + 2.0);
        let x = if left {
            self.screen.x as f32 + left_off + edge_inset(side_over + stroke_pad, left_off) + pet_ox
        } else {
            self.screen.x as f32 + sw
                - w
                - right_off
                - edge_inset(side_over + stroke_pad, right_off)
                + pet_ox
        };
        let y = if top {
            self.screen.y as f32 + top_off + edge_inset(top_over + stroke_pad, top_off) + pet_oy
        } else {
            self.screen.y as f32 + sh
                - h
                - bottom_off
                - edge_inset(bottom_over + stroke_pad, bottom_off)
                + pet_oy
                - bubble_lift
        };
        Rect::new(x.round(), y.round(), w, h)
    }

    pub(super) fn shared_kb_unit(&self) -> Option<f32> {
        self.skin
            .as_ref()
            .and_then(|s| s.kb_layout.as_ref())
            .and_then(|kb| kb.style.shared_unit())
    }

}
