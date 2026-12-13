//! 场景组装绘制域（2026-12-13 自 mod.rs 拆出，单文件 3000 行门禁）。
//!
//! [`KeyboardPetModule::draw_parts`] 按 DDNet 官方层叠顺序组装一帧
//!（钩锁 → 武器与握手 → 人物 → 打字双手 → 头顶表情 → 键盘 → 粒子 → 气泡）；
//! [`KeyboardPetModule::draw_bubbles`] 是按键气泡的屏幕空间渲染。
//!
//! 子模块可访问 keyboard_pet 的私有字段/方法（同 tee.rs 先例）；
//! 方法改 `pub(super)` 供 mod.rs 的 `Module::draw` 入口调用。

use super::*;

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
        // 按键 → 双手各自落点（KuroCat 模式：双手能同时按不同键，左手会在鼠标活跃时
        // 改去按鼠标件、键盘键全归右手）。平面/3D 两条路径的翻转口径等价，共用此逻辑。
        let hand_targets = skin.kb_layout.as_ref().map(|kb| {
            let kb_x = (scene.0 - kb.width) / 2.0;
            self.hand_targets(kb, kb_x, kb_y, mouse_shift)
        }).unwrap_or([None, None]);
        // ★ 桌宠"调整后的手"（落键帽 / 垂身侧）**只在打字态**出现——这套手的缩放到位
        // 是为击键专属调整的。其余一切状态（静止/走动/跑路/跳跃/睡眠/钩锁）完全按原版
        // DDNet：手由 draw_weapon 的官方 RenderHand 表现（武器握把），不走这套调整。
        // ★ 只认状态机的 `Type`：按键后人物先走回中央，途中是 Wander/Run，此时不能摆
        // 出"双手落键帽"坐姿（用户实测：远处就摆好按键姿势很割裂）。`Type` 只在
        // tick_approach 到位后才设置。
        let show_hands = !self.sleeping.get()
            && self.jump_start.get() == 0.0
            && self.action.get() == KeyboardPetAction::Type;
        // 钩锁链条画在人物**之前**（官方顺序：钩先于 tee，链在身后）。
        let hook_reach = self.draw_hook(&mut p, skin, tee_rect);
        let attacking = self.attack_now().is_some();
        // ★ 非打字态（含"正走回键盘"的 Approach）持武器；只有真正到达 `Type`
        // 坐姿才收起武器、换成落键帽的双手。睡眠/钩锁照旧不持——唯一例外：本觉方案
        // 是「游戏持握(Hold)」时，睡着也要像游戏里那样手里拿着武器（走官方 draw_weapon）。
        let sleep_hold = self.sleeping.get() && self.sleep_weapon.get() == tee::SleepWeapon::Hold;
        let carrying = (sleep_hold || !self.sleeping.get())
            && self.action.get() != KeyboardPetAction::Type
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
                if p.is_flat() {
                    // 平面路径：键位按 180° 翻转（桌宠在键盘对面），图例用翻转字符集。
                    kb.draw(
                        &mut p,
                        origin,
                        &self.held,
                        true,
                        mouse_shift,
                        !compact,
                        compact,
                    );
                } else {
                    // 3D 路径：键盘绕自身中心先转 180°，再与人物一起做场景旋转；
                    // 文字位图随键帽四边形采样，方向由四边形决定。
                    p.set_pre_rotation(180.0, (scene.0 / 2.0, kb_y + kb.height / 2.0));
                    kb.draw(
                        &mut p,
                        origin,
                        &self.held,
                        false,
                        mouse_shift,
                        !compact,
                        compact,
                    );
                    p.clear_pre_rotation();
                }
            }
        }
        // 桌宠调整后的手**只服务打字态（第二大类坐姿）**：双手都在身前、各自跟随自己的
        // 键帽/鼠标落点（KuroCat 双手模式）；非打字态一律不画，手由官方 RenderHand 表现。
        self.draw_tee_hands(
            &mut p,
            skin,
            tee_rect,
            if show_hands { hand_targets[0] } else { None },
            if show_hands { hand_targets[1] } else { None },
            show_hands,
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
            // ★ 尺寸锚"圆球实际可见高度"而不是 64 单位（2026-12-08 用户反馈
            // "表情相对人物太大"）：官方渲染公式没变，是素材重制了——现行 game.png
            // 的 body 精灵区被圆球撑满（1.00），桌宠随包老版皮肤圆球只占 ~0.61，
            // 照抄 64 单位会让"表情/圆球"比例比官方大 ~60%。改成锚 `body_fill`
            // （皮肤载入时实测），表情可见高度 ≈ 官方观感（music 占 0.85 →
            // 表情/圆球 ≈ 0.85）；换肤自动适配。锚点/周期公式不变。
            let w = skin.body_fill * base;
            let hgt = w * h_pop;
            if hgt > 1.0 {
                let cy = pos_y - (lift_u + 32.0 * h_pop) * anim_scale;
                if wiggle_turns.abs() > 1e-4 {
                    // 官方次序：先把精灵缩放成 64×64h 再旋转，所以必须缩放后再烘；
                    // 每帧新位图，透视缓存不能用（指针会复用）→ image_live。
                    let (bmp, bw, bh) = rotate_scaled_bitmap(&sprite, wiggle_turns, w, hgt);
                    p.image_live(
                        &Rc::new(bmp),
                        Rect::new(pos_x - bw / 2.0, cy - bh / 2.0, bw, bh),
                        alpha,
                    );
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
        // 按键气泡兜底：键帽字看得见就不冒（印字已承担键名），看不见——紧凑样式
        // 或整板低于可读线——才从键盘上方冒键名胶囊。判据与生成端、印字开关共用
        // [`PetBoard::legends_visible`] 单一真源；Painter 投影路径让 3D 下气泡
        // 跟着键帽一起转，不脱节。
        let paint_scale = dest.w / scene.0.max(1.0);
        self.last_paint_scale.set(paint_scale);
        let legends_on = skin
            .kb_layout
            .as_ref()
            .is_some_and(|kb| kb.legends_visible(!compact, paint_scale));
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
            // `body_fill × 身宽`（见上方表情绘制段）。跳跃时它跟着人物一起抬。
            let emote_up = (super::emote::EMOTE_LIFT_U + 32.0) * anim
                + skin.body_fill * tee_rect.h * 0.5;
            top = top.min(feet_y - jump_up - emote_up);
        }
        // 气泡是**屏幕空间**、锚在键盘右缘往上冒；默认字号下整列落在目标矩形内，
        // 只有大字号（或键盘抬高）才真顶出去，所以这里按实际栈高算，不无脑留。
        let bubble_top = skin.kb_layout.as_ref().map_or(f32::INFINITY, |kb| {
            let kb_x = (scene.0 - kb.width) / 2.0;
            let br = p.scene_pt_to_screen(kb_x + kb.width, kb_y + kb.height);
            br.y - Self::bubble_stack_height(&config.keyboard_pet)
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
        let x0 = (dest.x.min(l.x) - pad).floor() as i32;
        let y0 = (dest.y.min(l.y).min(bubble_top) - pad).floor() as i32;
        let x1 = ((dest.x + dest.w).max(r.x) + pad).ceil() as i32;
        let y1 = ((dest.y + dest.h).max(b.y) + pad).ceil() as i32;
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

    /// 按键气泡：白色键帽胶囊在**键盘/人物右侧**纵向一列，从下往上冒。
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
        if bubbles.is_empty() {
            return;
        }

        // ★ 尺寸机制（2026-12-10 定稿）：气泡与键帽几何**完全解耦**——字号 = 配置的
        // 屏幕 px（10px 下限防手填糊字），胶囊高 = 字号×1.4 派生。“气泡多大众多大”
        // 只由一个数决定，换布局、缩键盘都不变。屏幕空间绘制后这些值就是最终值。
        let bubble_px = if cfg.bubble_font > 0.0 {
            cfg.bubble_font
        } else {
            20.0
        };
        let font = bubble_px.max(10.0);
        let cap_h = font * 1.4;
        let is_space = |s: &str| s == "␣";
        let cap_w = |s: &str| Self::bubble_cap_width(s, font);
        let slot_step = cap_h * 1.3;
        // 锚点：键盘右缘（场景坐标）→ 投影屏幕位置。上下两端各投一次，x 取大者
        // （3D 透视下右缘可能内倾）、y 取大者（底部），气泡列贴着键盘右侧从底部冒。
        let br = p.scene_pt_to_screen(kb_x + kb.width, kb_y + kb.height);
        let tr = p.scene_pt_to_screen(kb_x + kb.width, kb_y);
        let anchor_x = br.x.max(tr.x) + cap_h * 0.55;
        let base_y = br.y.max(tr.y) - cap_h * 0.5;
        let mut slot_y = base_y;

        // ★ 从**最新**往最旧排槽位：base_y 是键盘底部，槽位依次往上。
        // bubbles 是 push 顺序（尾=最新），必须逆序迭代才能让新键气泡落在最底部、
        // 旧气泡被顶到上面——"从下往上冒"。正序迭代会把新气泡排到最上面（旧bug）。
        // 槽位只由"比它新的气泡个数"决定，故新键到来时旧气泡整体上移一格、
        // 淡出最早那颗时其余槽位不动（不跳位）。
        for (label, born) in bubbles.iter().rev() {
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
                slot_y -= slot_step;
                continue;
            }

            let w = cap_w(label) * pop;
            let h = cap_h * pop;
            // 确定性微旋转（±2.25°）与横向错落：由**出生时刻**派生（不含槽位）——出生
            // 即定，被顶起后水平位置/旋转保持不变（用户拍板 2026-12-11）；每次弹出的
            // 水平落点在小范围内随机（黄金比混淆让相邻毫秒也产生可见差异）。
            let seed = (*born as u64).wrapping_mul(0x9E37_79B9);
            let rot = (((seed & 0xFFFF) as f32 / 65535.0) - 0.5) * 4.5;
            let stagger = ((((seed >> 16) & 0xFFFF) as f32 / 65535.0) - 0.5) * cap_h * 0.7;
            let up = t * cap_h * 0.9; // 随年龄继续上浮（纵向冒），幅度 < 槽间隔防追尾
            let cx = (anchor_x + w / 2.0 + stagger)
                .min(dest.x + dest.w - w / 2.0 - 4.0)
                .max(dest.x + w / 2.0 + 4.0);
            let cy = slot_y - up;
            slot_y -= slot_step;
            let r = Rect::new(cx - w / 2.0, cy - h / 2.0, w, h);

            // ★ 气泡：纯色 + 边框 + 文字三层，不要底部 3D 阴影（用户口径）。
            // 颜色取配置（空串→内建白底/黑字），淡出用 alpha。
            let to_argb = |hex: &str, default: Argb| -> Argb {
                if hex.is_empty() {
                    default
                } else {
                    Argb::parse_hex(hex).unwrap_or(default)
                }
            };
            // 气泡底色空 = 内建半透明白 #FFFFFFC6（2026-12-11 用户 config.json 固化为出厂）。
            let fill_col = to_argb(&cfg.bubble_fill, Argb(0xFFFFFFC6));
            let text_col = to_argb(&cfg.bubble_text, Argb(0xFF000000));
            // ★ 颜色自带 alpha × 动画淡出 alpha（2026-12-12 修复）：旧版直接用动画
            // alpha 覆盖，导致用户设的 #FFFFFF85（85=半透明）被丢、恒显全不透明。
            let col_a = |c: Argb| ((c.a() as f32 / 255.0) * alpha * 255.0).round() as u8;
            let face = fill_col.with_alpha(col_a(fill_col));
            // 描边色：空 = 内建半透明深灰（出厂观感）；用户给了颜色就用足透明度。
            let edge = if cfg.bubble_border.is_empty() {
                Argb(0x6B26282E).with_alpha((alpha * 120.0) as u8)
            } else {
                // 同上：用户给的颜色 alpha 参与合成（#00000090 不再变全不透明）。
                let ec = to_argb(&cfg.bubble_border, Argb(0x6B26282E));
                ec.with_alpha(((ec.a() as f32 / 255.0) * alpha * 255.0).round() as u8)
            };
            let radius = h * 0.24;
            let pts = paint::Painter::rotated_round_rect_points_screen(r, radius, rot);
            p.fill_poly_screen(&pts, face);
            p.stroke_poly_screen(&pts, 1.0, edge);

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
