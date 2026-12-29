//! 帧调度与帧需求。
//!
//! `Runtime` 的**出帧**这一半：一帧里推进什么（`frame`）、怎么变成像素（`render`）、
//! 以及「这一帧到底要不要出」（`frame_demand` / `input_needs_frame`）。
//!
//! 单独成文件的原因：这四条就是**性能**的全部所在——改错一处就是「空转 1000 帧/秒」
//! 或「该出帧时不出」。把它们并在一起，评审时才能一次看完「谁在排帧」。

use super::*;

/// 直播覆盖层按鼠标特效实际外接框缩窗时，四周留出的物理像素余量。
/// 抗锯齿边缘和鼠标抖动都会让像素略微伸出几何外接框；余量宁可略大，
/// 也不能因为裁掉一帧就让特效（尤其带拖尾的）在屏幕上突然缺角。
const OVERLAY_EFFECT_REGION_MARGIN_PX: f32 = 8.0;

/// 把特效内容的世界坐标外接框钳进屏幕物理区域，并留出抗锯齿/位移余量。
/// 完全在屏幕外时返回 `None`，调用方回退到整屏/原区域。
fn overlay_effect_region_from_bounds(
    bounds: Rect,
    screen: ScreenRect,
    margin: f32,
) -> Option<ScreenRect> {
    if !(bounds.x.is_finite() && bounds.y.is_finite() && bounds.w.is_finite() && bounds.h.is_finite())
        || !margin.is_finite()
    {
        return None;
    }
    let bx0 = bounds.x.min(bounds.x + bounds.w);
    let bx1 = bounds.x.max(bounds.x + bounds.w);
    let by0 = bounds.y.min(bounds.y + bounds.h);
    let by1 = bounds.y.max(bounds.y + bounds.h);
    let screen_right = i64::from(screen.x) + i64::from(screen.w);
    let screen_bottom = i64::from(screen.y) + i64::from(screen.h);
    let left = ((bx0 - margin).floor() as i64).max(i64::from(screen.x));
    let top = ((by0 - margin).floor() as i64).max(i64::from(screen.y));
    let right = ((bx1 + margin).ceil() as i64).min(screen_right);
    let bottom = ((by1 + margin).ceil() as i64).min(screen_bottom);
    if right <= left || bottom <= top {
        return None;
    }
    Some(ScreenRect::new(
        left as i32,
        top as i32,
        (right - left) as i32,
        (bottom - top) as i32,
    ))
}

impl Runtime {
    /// 全屏放大挡住覆盖层、跳过整屏软栅格时，直播呈现面仍需按拍收到空帧。
    fn mark_live_frame_pending_for_skip(&self) {
        if self.config.live.any_surface() {
            self.live_frame_pending.set(true);
            #[cfg(feature = "probe-metrics")]
            super::probe_metrics::count_live_frame();
        }
    }

    /// 帧推进：tick 时钟、更新模块状态。
    pub fn frame(&mut self) {
        #[cfg(feature = "probe-metrics")]
        let _stage = super::probe_metrics::stage(
            &super::probe_metrics::STAGE_FRAME_NS,
            &super::probe_metrics::STAGE_FRAME_CALLS,
        );
        #[cfg(feature = "probe-metrics")]
        super::probe_metrics::count_frame();
        let tick = self.clock.tick();

        // 虚拟桌面矩形（物理像素）注入各模块，替换硬编码 1920×1080。
        let vs = self.screen;
        self.trail.set_screen(vs);
        self.key.set_screen(vs);
        self.vk.set_screen(vs);
        self.keyboard_pet.set_screen(vs);
        self.drawing.set_screen(vs);

        // ★ 面板改的画笔同步进书写控制器（修复：改了粗细/颜色不生效）。
        // 放在输入队列消费之前：改完当帧落笔就是新参数。输入队列为空时本帧也要同步
        // （用户改完设置没动鼠标，下一次落笔前 controller 也必须已拿到新值）。
        // 加 config_version 闸（与 trail 同款）：旧实现在这里 + drawing.tick
        // 里各同步一次、每次都重建 15 个 String 再深比较，1000Hz 鼠标下一帧几十次。
        self.drawing
            .sync_settings(&self.config, self.config_version);

        // ★ 截图编辑态的选区：每帧推一次镜像给控制器（它据此画"选区外压暗"与摆工具栏）。
        //
        // 必须在**输入队列消费之前**：用户刚在 `feed` 里拖完选区，这一帧就要按新位置画出来，
        // 否则压暗与工具栏整整慢一帧 —— 拖动时看得出"工具条追不上框"。
        self.drawing
            .set_region(self.edit.as_ref().map(|e| sel_rect(e.sel)));

        // 控制面板 / 文字输入窗打开期间挂起标注输入：用户正在调设置或打字，不该顺手
        // 画出一笔、也不该让画笔快捷键把工具切走。两个来源分开传：Esc 豁免需要区分来源
        // （面板挂着时 Esc 仍可退出标注，文字窗挂着时 Esc 归输入窗）。
        self.drawing
            .set_suspension(self.panel.is_some(), self.text_window_open);

        // 面板 diff：必须在借用 config 之前跑——它会改 config / config_version。
        self.sync_ui();

        // ★ 内存回收：功能模块一旦由「开」变「关」，立刻把它的独占资源还回去。
        // 放在 `sync_ui` 之后：配置刚被面板更新过，这一帧看到的就是最新开关值。
        self.reclaim_disabled_modules();

        // ★ 跨线程输入门逐帧对账（修复"Ctrl+Win+滚轮失效"）：桥接线程的
        // 钩子只认这几个原子（MOUSE_INPUT_NEEDED / ZOOM_WHEEL_ARMED /
        // MOUSE_ECHO_ARMED / VK_MOUSE_ARMED / VK_MOUSE_MOVE_ARMED），而快捷键/面板
        // 随时会翻转它们的判据
        // （放大镜激活、虚拟键盘换方案……）。★ 此前它只在启动时同步一次——放大镜
        // 后来才激活，ZOOM_WHEEL_ARMED 永远停在 false，滚轮组合永远不转发。
        // 全是 bool 比较，逐帧跑毫无压力。
        self.sync_input_gate();

        // 隐藏系统指针：激光笔类特效启用时藏起真指针，退出即恢复。同样只在边沿调一次 API。
        self.sync_cursor_hide();

        // 计时器推进：基于墙钟，与帧率无关（空闲休眠期间也不丢时间）。
        if self.timer_running {
            self.advance_timer();
        }

        // 虚拟键盘点击命中区（鼠标钩子线程读那块共享区）：放在面板 diff 之后，
        // 发的就是最新开关态 —— 用户刚勾上「鼠标穿透」，下一帧键帽就不再吃点击。
        // ★ 只按 `enabled` / `click_through` 发布，**不看控制面板开没开**：给面板让路
        // 改成按**落点**让（`hit::claim` 里的 `over_our_window`）。用"面板开着就整体
        // 关掉命中区"的话，用户在面板开着时永远点不动键帽，且与勾不勾穿透无关。
        if self.config.pet_layer_active() {
            // 桌宠类型下可见键盘板是翻转后的场景板，隐藏平面键盘的命中区必须清空，
            // 否则点击不可见的旧位置仍会注入按键。
            crate::platform::input::hit::publish(Vec::new(), false);
        } else {
            self.vk.publish_hit_region(&self.config.virtual_keyboard);
        }

        // ★ 用本帧真实光标位置驱动"光标跟随"特效：消除"画在事件过期坐标上"的滞后。
        // `cursor_pos()` 是 `GetCursorPos` 的薄封装（物理像素、虚拟桌面坐标系）；每帧一次
        // 调用极廉价，且只在已经出帧时跑（Idle 休眠期不调用）。这条同时喂 `live_cursor`
        // （续帧门禁的"是否移动"判据）与悬浮标中心（激光笔 / 聚光灯跟着真光标走）。
        let (mx, my) = cursor_pos();
        self.live_cursor = (mx as f32, my as f32);
        self.trail.set_live_cursor(mx as f32, my as f32);
        self.keyboard_pet.set_cursor(mx as f32, my as f32);

        let cfg = &self.config;
        let v = self.config_version;

        // ★ 真实墙钟注入悬浮标脚本（`wall_ms` 全局）：静止检测 / 超时淡出只能用它。
        // `tick.elapsed_ms` 是逐帧 capped 累加，光标静止不出帧时**不推进**，拿它算
        // "静止了多久"恒等于 0（「晃动定位」的静止时长判定因此完全失效）。
        self.trail.set_wall_ms(tick_ms() as f64);

        // 拖尾：消费 feed() 压入的采样点。`cfg` 的借用到此为止（下面输入队列循环要先借
        // `&mut self` 做快捷键捕获，不能再持 `&self.config`，故循环内重新借）。
        self.trail.tick(&tick, cfg, v);

        // ★★ 击键回显：**每帧先推进一次**（`&None` = 只走时间，不消费事件）。
        //
        // 淡出是**时间驱动**的，而此前 `key.tick` 只在"有输入事件"的那条循环里被调用 ——
        // 用户一停手（尤其只开击键回显时，鼠标事件被 `MOUSE_INPUT_NEEDED` 整条挡在桥接
        // 线程外）就再也没有 tick，弹窗**定格在屏幕上**。`frame_demand` 按
        // `next_change_ms` 约好的那些唤醒帧只是把同一个不透明度重画一遍（分层窗帧间
        // 不清缓冲，最后一帧就是最终可见画面），于是"淡出延迟"看上去**完全无效**。
        // 这里补上每帧推进：静止期睡到 `fade_delay`，醒来后连帧推进淡出，到点移除。
        //
        // ★★ 虚拟键盘 / 屏幕书写是**同一个坑的另两处**（一并修）：它们的
        // `tick` 同样只写在下面那条输入队列循环里，症状同样是"没输入就永远不动"，
        // 而且比击键回显更难看 —— 不是"卡一下"而是**永久残留**：
        // · `vk`：过期高亮由 `sweep` 按**墙钟**清；没输入就永远不清，而
        // `next_change_ms` 报出的那个"到点"唤醒帧又不推进 → 收敛到 `Idle` 之后
        // 屏上键帽**一直亮着**（看起来像键盘卡住了）。
        // · `drawing`：提示浮字（「屏幕标注模式」/「已退出绘图」）按 `dt` 递减剩余
        // 时间；没输入就永不递减 → 那句话**永远不消失**，还每 2 秒空转一帧。
        // 注意 drawing 的设置同步已提到本函数开头（config_version 闸），tick 内不再重复。
        self.key.tick(&tick, &self.config, &None);
        self.vk.tick(&tick, &self.config, &None);
        self.keyboard_pet.tick(&tick, &self.config, &None);
        self.drawing.tick(&tick, &self.config, &None);
        self.sticky.tick(&tick, &self.config, &None);
        // ★ 剪贴板面板窗口记忆（config.json 单写者链路的最后一棒）：剪贴板线程在
        // 挪窗/切置顶后把新几何投进全局槽位，这里取走并入内存 Config 再落盘。
        // 必须在借 `&self.config` 给模块 tick 之前做（可变借用在前）。
        if let Some(g) = crate::platform::clipboard_history::take_pending_panel_state() {
            self.config.clipboard.panel = Some(g);
            if let Err(e) = self.config.save() {
                log::warn!("剪贴板: 面板窗口记忆落盘失败: {e}");
            }
        }
        self.clipboard.tick(&tick, &self.config, &None);

        // 上面的 `None` 已经推进过本帧时间；队列循环里的模块调用只负责消费事件。
        // 若把同一份 raw_ms/dt_ms 再传 N 次，绘图通知会按事件数倍速消失、桌宠位移和
        // 动画也会在输入风暴中加速。elapsed_ms 保留本帧绝对时钟，供事件时间戳使用。
        let event_tick = crate::core::tick::Tick {
            raw_ms: 0.0,
            smooth_ms: tick.smooth_ms,
            dt_ms: 0.0,
            elapsed_ms: tick.elapsed_ms,
        };

        // 击键回显 / 屏幕书写：逐条消费输入队列，避免一帧只吃最后一条事件。
        // ★ 背压③：单帧 MouseMove 处理设上限——模态挡几秒 + 鼠标在动时
        // 队列里积着数千条移动，逐条×6 模块 tick 会把恢复后的第一帧卡死半秒。
        // 移动类余量留给下一帧，把"一帧卡死"摊成"几帧微慢"；键态事件（按下/抬起）
        // 不限流——回显的连按不能停格，且丢键态才是真故障（幽灵键）。
        let mut queue = std::mem::take(&mut self.input_queue);
        const MOVE_BUDGET_PER_FRAME: usize = 256;
        let mut move_budget = MOVE_BUDGET_PER_FRAME;
        let mut leftover_from = usize::MAX;
        for (i, ev) in queue.iter().enumerate() {
            if matches!(ev, InputEvent::MouseMove { .. }) {
                if move_budget == 0 {
                    leftover_from = i;
                    break;
                }
                move_budget -= 1;
            }
            // 快捷键捕获：面板开着且处于捕获态时，按键被"捕获框"吃掉并写回对应信号，
            // 不传给标注 / 击键回显（避免捕获的键顺手切了工具或触发面板快捷键）。
            // `try_capture_hotkey` 借 `&mut self`，必须在借 `self.config` 之前。
            if self.try_capture_hotkey(ev) {
                continue;
            }
            self.key.tick(&event_tick, &self.config, &Some(*ev));
            self.vk.tick(&event_tick, &self.config, &Some(*ev));
            self.keyboard_pet
                .tick(&event_tick, &self.config, &Some(*ev));
            // 击键音效：只认"按下"（KeyUp / 移动与本模块无关）；脚本与音量先对账
            // （面板改完下一帧生效），再决定发不发声。修饰键单独按下由模块自己过滤。
            if let InputEvent::KeyDown {
                key,
                mods,
                repeated,
                time_ms,
            } = ev
            {
                // 复合脚本（role="composite"）的键盘事件入口：独立于击键音效开关
                // ——复合脚本自成一体，宿主只管把事件送到，听不听由脚本决定。
                self.trail.push_key(*key, *mods, *repeated);
                if self.config.key_sound.enabled {
                    self.key_sound.sync(&self.config.key_sound);
                    self.key_sound
                        .on_key_down_at(*key, *mods, *repeated, Some(*time_ms));
                }
            }
            self.drawing.tick(&event_tick, &self.config, &Some(*ev));
            self.sticky.tick(&event_tick, &self.config, &Some(*ev));
            self.clipboard.tick(&event_tick, &self.config, &Some(*ev));
            // 截图 / 录屏快捷键：全局语义，即便所有可视化功能都关着也要响应
            // （用户可能只装了「一键截图」，没开任何特效）。放在捕获/各模块之后，
            // 不影响它们的事件消费。
            self.handle_action_key(ev);
        }
        // 上限截断的余量原序放回队列，下一帧继续（不丢事件，只延后）。
        if leftover_from != usize::MAX {
            self.input_queue = queue.split_off(leftover_from);
        }

        // ★ 按住色相残留兜底（本轮）：钩子丢了某条 WM_KEYUP 时 `held` 会滞留幽灵键，
        // `glow_of` 恒亮、皮肤按下色相永不回退。每帧用 OS 实时键态纠偏一次，清掉
        // "事件说还按着、OS 说早松了"的那批。判据来自 platform::GetAsyncKeyState，
        // 注入而非模块自取——模块单测靠桩闭包，不随真机键态翻红。
        if self.config.virtual_keyboard.enabled {
            self.vk
                .reconcile_held(crate::platform::input::keyboard::physical_key_down);
        }

        // 桌宠键帽同款滞留兜底：丢 KeyUp 的 A/D 会永远卡在按下色（用户 // 实测），每帧用 OS 实时键态纠偏一次。判据注入，模块不碰 OS。
        if self.config.pet_layer_active() {
            self.keyboard_pet
                .reconcile_held(crate::platform::input::keyboard::physical_key_down);
        }

        // ★ 画笔那几个**跨模块动作**的统一执行点：截图编辑态的 `Esc`（取消）/ 工具栏
        // 「保存」「退出」，以及屏幕标注的「另存为」/ `Esc` 退出（退出即留档），
        // 全部汇到同一个 [`DrawRequest`]，在这里执行。
        //
        // 放在输入队列消费**之后**：`Esc` 正是这一帧的队列里被
        // `DrawingModule::handle_key` 翻译出来的。而工具栏那颗按钮产自 `begin_stroke`
        // （也在队列里），同样落在这儿。
        self.handle_draw_request();

        // 录屏线程中途的致命错误：在这里消费掉并复位状态，否则 `recorder` 永远挂着、
        // "在录"假死（`take_error` 只有 `finish()` 一个消费点的话，线程死了没人取）。
        let rec_err = self.recorder.as_ref().and_then(|r| r.take_error());
        if rec_err.is_some() {
            if let Some(rec) = self.recorder.take() {
                // take_error 只说明后台报过错，不代表 join/编码器 flush 已立即结束。
                // 与正常停止一样后台限时收尾，不能在 UI 线程同步 join 最长 15s。
                self.pending_crop = None;
                if self.audio_rec.is_none() {
                    crate::app::tray::set_tray_recording(false);
                }
                self.rec_finishing = true;
                let path = rec.path().to_path_buf();
                let kind = rec.kind();
                let hardware = rec.hardware_allowed();
                rec.finish_detached(std::time::Duration::from_secs(30), move |outcome| {
                    crate::runtime::record::push_rec_finish_notice(
                        crate::runtime::record::RecFinishNotice {
                            path,
                            kind,
                            hardware,
                            outcome,
                        },
                    );
                });
            }
            log::warn!("录制已中止");
            self.action_notify.show("录制失败，正在后台收尾");
        }

        // ★ 录制心跳停摆 → 主动结束。录制线程一旦楔住就不报错、不写帧，
        // 停止位也唤不醒，界面却一直挂着"在录"。这里按 [`REC_STALL_GIVEUP_MS`] 主动
        // 收尾：收尾仍走后台限时等待（`stop_recording_now`），结论照常回 UI。
        // 只认"MP4 且出过帧之后才停摆"：GIF 通路没接心跳（短录制、也无此类事故），
        // 起步那一两秒本来也没有帧 —— 两者都不能被误判。
        // ★★ 停摆有**两条**里程表（采集/编码解耦后）：
        // ① 采集心跳 —— 采集线程卡住（`stall_ms`）。
        // ② 写入帧数 —— **编码线程**卡住。解耦之后采集侧照常出帧（这正是解耦想要
        // 的效果），所以只看①的话"编码器楔住了"永远发现不了：界面一直挂着"在录"，
        // 文件却早就不再增长。
        let stalled_acquire = self
            .recorder
            .as_ref()
            .filter(|r| r.kind() == crate::platform::recorder::RecKind::Mp4 && r.frames() > 0)
            .map(|r| r.stall_ms())
            .unwrap_or(0);
        let stalled_encode = match self
            .recorder
            .as_ref()
            .filter(|r| r.kind() == crate::platform::recorder::RecKind::Mp4)
            .map(|r| r.written())
        {
            // 没在录 MP4：里程表复位，下一段从头算。
            None => {
                self.rec_written_seen = 0;
                self.rec_written_at = None;
                0
            }
            Some(w) => {
                if w != self.rec_written_seen {
                    self.rec_written_seen = w;
                    self.rec_written_at = Some(Instant::now());
                    0
                } else {
                    // 只在"出过帧之后才停摆"才算数：起步那一两秒本来也还没写帧。
                    self.rec_written_at
                        .map(|t| t.elapsed().as_millis() as u64)
                        .unwrap_or(0)
                }
            }
        };
        let stalled = stalled_acquire.max(stalled_encode);
        if stalled >= crate::runtime::record::REC_STALL_GIVEUP_MS {
            // ★ 哪条停摆就报哪条：共用一个阶段字段会指错地方（见
            // `Recorder::enc_progress` 的说明）。
            let (stage, tick) = if stalled_encode >= stalled_acquire {
                self.recorder
                    .as_ref()
                    .map(|r| (r.enc_progress(), r.written()))
                    .unwrap_or((crate::platform::recorder::RecStage::Startup, 0))
            } else {
                self.recorder
                    .as_ref()
                    .map(|r| r.progress())
                    .unwrap_or((crate::platform::recorder::RecStage::Startup, 0))
            };
            log::warn!(
                "录制心跳停摆 {:.0} 秒，主动结束：卡在「{}」（第 {tick} 帧）",
                stalled as f64 / 1000.0,
                stage.name()
            );
            // ★ 阶段名同时抛给用户：排查这类"卡死"唯一的现场证据就是"卡在哪一步"，
            // 而它只存在于录制线程的原子量里。用户不用翻日志就能把这句话发回来。
            self.action_notify
                .show(&format!("录制卡住（{}），正在结束", stage.short()));
            self.stop_recording_now();
        }

        // 录制收尾（后台线程）的结论到达：补 UI 反馈（完成/中断/失败 + 提示窗 + 裁剪）。
        // ★ 快路径：覆盖层在出帧时，结论到这里当帧就消费。收尾比「正在保存…」浮字慢、
        // 覆盖层已停帧时，由 250ms 对账兜底消费（见 `overlay`）；两条路取过即无，
        // 不会重复播报。放在错误消费之后，两条路不打架。
        let _ = self.consume_finished_recordings();

        // 录制倒计时：remain 由「上膛锚点 + 真实流逝」重算（用户报
        // "没有屏幕提示"的真正根因）：park 长眠后唤醒那帧的 raw_ms 是整段空闲，逐帧扣
        // raw_ms 会把 3000ms 倒计时一口气扣完 —— 横幅一帧都没画就开录。锚点语义下
        // 帧节奏/停帧天然免疫：倒计时按真实时间走，帧只负责展示与触发。
        if let Some(remain) = self.rec_countdown_ms.as_mut() {
            let elapsed = self.rec_countdown_anchor.elapsed().as_secs_f32() * 1000.0;
            *remain = (self.rec_countdown_total_ms - elapsed).max(0.0);
            if *remain <= 0.0 {
                self.rec_countdown_ms = None;
                // ★ 录音与视频共用倒计时钟（#3，用户口径：提示格式统一）：
                // 归零后按 pending 标记分流——录音开录音，视频走原路。
                if self.audio_pending {
                    self.audio_pending = false;
                    self.start_audio_recording_now();
                } else {
                    self.start_recording_now();
                }
            }
        }
        // 长截图 / 宽截图倒计时归零才起采集线程：「即将开始 N」横幅在抓屏前就退场，
        // 不会连同操作提示一起被 BitBlt 拍进长图画布（与录屏倒计时同一只钟）。
        let scroll_due = self
            .scroll_ready
            .and_then(|r| r.countdown_anchor)
            .is_some_and(|a| a.elapsed().as_secs_f32() * 1000.0 >= REC_COUNTDOWN_MS);
        if scroll_due {
            self.start_scroll_now();
        }

        // ★ 进入标注模式的边沿 → 请求收起控制面板（修复见 `take_panel_close_hint`）。
        // 放在输入队列消费之后：toggle 恰是在这一帧的队列里发生的。
        let drawing_active = self.drawing.controller().is_drawing();
        if drawing_active && !self.drawing_was_active {
            self.panel_close_hint = true;
        }
        self.drawing_was_active = drawing_active;

        // 截图 / 录屏反馈浮字推进：用**真实帧间隔** `raw_ms`，不是累计值、也不是 `dt_ms`。
        // ★ 曾误传 `tick.elapsed_ms`（进程启动至今的累计秒数）——程序跑过约 2 秒后
        // 一帧就能把 2 秒浮字/0.35 秒白闪一次扣到 0，用户看不到任何操作反馈。
        // ★ 又曾改传 `dt_ms`（clamp 到 [0.5,50]ms）：而浮字的淡出走
        // `FrameDemand::After(remain_ms)`，平台按截止时刻睡到 ~2s 后才唤醒下一帧，
        // 于是每醒一次只推进 50ms、又要再睡 ~1.95s，提示与白闪要几十秒才消失
        // （白闪滞留在屏上就是用户看到的"完成后多了一层灰色"）。
        // 与 `DrawingController::tick` 同源：定时唤醒的帧间隔必须是真实流逝时间。
        self.action_notify.tick(tick.raw_ms / 1000.0);
    }

    /// 渲染：清空 DrawList，让模块填充绘制指令。
    pub fn render(&mut self) {
        #[cfg(feature = "probe-metrics")]
        let _stage = super::probe_metrics::stage(
            &super::probe_metrics::STAGE_RENDER_NS,
            &super::probe_metrics::STAGE_RENDER_CALLS,
        );
        self.draw_list.clear();
        self.live_draw_list.clear();
        self.pet_live_draw_list.clear();
        self.sync_magnifier_lifecycle();

        // ★★ 全屏放大优先（它与画中画互斥：它是置顶全屏不透明的，画中画就算画了也
        // 被盖住）。互斥的**归一**自起移进运行态（`zoom.rs` 的 `set_*_active`，
        // 见 `ui/model/apply.rs` 同日期注记），面板那条路只落盘意图；这里兜住全部入口：
        // 老配置/手改 json 里两个都开着时也要只剩一个 —— 不兜就是两个窗叠在屏幕上。
        let fullscreen_on = self.config.fullscreen_running();
        // 全屏优先在这里落地为**卸载**：画中画模块整个 take 掉（窗随 Drop 销毁），
        // 全屏退出后下一帧由生命周期对账重建。
        //
        // ★★ 跳过整屏软栅格，但**只在没有东西要画的时候**（★ 用户报"画中画
        // 放大时有鼠标特效，全屏放大的时候没有"）。
        // 那个不对称有**两个**独立成因，缺一个都修不掉：
        // ① 本来这行 `return` 让 trail / key / vk / drawing 全都不画（几何原因）；
        // ② 即便画了，全屏放大窗是置顶、alpha=255 的**整屏不透明**窗，而 z 序守护
        // 豁免了同进程窗口 ⇒ 覆盖层永远抢不到它上面（z 序原因，见
        // `platform::topmost` 的 `is_fullscreen_zoom`）。
        // 两处都补上，两档放大才一致。
        //
        // 判据必须是"窗**已经**在屏上"——首帧还没显示，那一帧必须走完整路径去建窗、
        // 出第一帧，否则窗永远出不来。
        //
        // ★ 代价：全屏态下覆盖层要真出帧了，1080p 每帧几毫秒的软栅格。所以只在
        // **确实有东西要画**时继续（`overlay_has_content_under_fullscreen`）；
        // 什么都不开时仍走老路直接 return，代价与改动前完全一致。
        if fullscreen_on {
            if let Some(f) = &mut self.fullscreen_magnifier {
                if f.is_shown() {
                    f.draw(&self.config, self.live_cursor);
                    if !self.overlay_has_content_under_fullscreen() {
                        self.mark_live_frame_pending_for_skip();
                        return;
                    }
                }
            }
        }

        let cfg = &self.config;
        // 绘制顺序（先画在底）：trail → key → vk → drawing。反馈类（计时器/浮字/
        // 倒计时/白闪）在下面单独画，恒在最顶。
        // ★ 口径收窄（用户拍板）：直播路由只有虚拟键盘一路，
        // 鼠标特效与击键回显恒画桌面（trail 直绘老路，零行为差零开销）。
        self.trail.draw(&mut self.draw_list);
        self.key.draw(&mut self.draw_list, cfg);
        // ★ 直播捕获路由：虚拟键盘只画在**一个**表面上——开了直播窗
        // 或浏览器源就进直播列表，一个都没开就留在覆盖层（判据见
        // `LiveLayerSettings::draws_on_desktop`）。出厂（都没开）→ 与从前完全一致。
        // （vk 的 draw 是 &self 纯绘制，双调用不推进状态，可直接画两遍。）
        // 统一键盘呈现：总开关开时只有一块板——桌宠类型 = 同一块键盘翻转 180° +
        // 人物/手/气泡；虚拟键盘类型 = 普通朝向键盘板。直播捕获共用 config.live 一路。
        let pet_mode = cfg.pet_layer_active();
        if cfg.keyboard_active() {
            if cfg.live.draws_on_desktop() {
                if pet_mode {
                    self.keyboard_pet.draw(&mut self.draw_list, cfg);
                } else {
                    self.vk.draw(&mut self.draw_list, cfg);
                }
            }
        }
        // ★ 直播面（独立窗口 / 浏览器源）开着就要发布帧，与键盘总开关无关：键盘关着
        // 时发布的是空帧，但这一拍必须有，否则直播窗口停在最后一帧。桌面源的键盘
        // 绘制仍只在键盘可见时进行（上面那块）。
        if cfg.live.any_surface() {
            if cfg.keyboard_active() {
                if pet_mode {
                    self.keyboard_pet.draw(&mut self.live_draw_list, cfg);
                } else {
                    self.vk.draw(&mut self.live_draw_list, cfg);
                }
            }
            self.mark_live_frame_pending_for_skip();
        }
        self.drawing.draw(&mut self.draw_list, cfg);
        // 便签画在各自的原生窗上（`StickyNoteModule::draw` 空实现）。
        self.sticky.draw(&mut self.draw_list, cfg);
        // 画中画放大：**不再画在覆盖层上**，走自己的原生窗（理由见
        // `modules/magnifier::pip` 模块头的"面板为什么不再画在覆盖层上"）。
        // 位置仍在这条渲染链里：它与其它模块共用同一套帧门节流，放在这里每帧恰好
        // 推进一次；挪到 `frame()` 会因为"出一帧 ≠ 渲染一次"而多跑。
        //
        // ★ 全屏放大开着时**整个跳过**：否则这一行会把它刚被 shutdown 掉的窗又画回来。
        if !fullscreen_on {
            if let Some(p) = &mut self.pip_magnifier {
                p.draw(cfg, self.live_cursor);
            }
        }
        // 全屏放大（同一个底层，面板 = 整个虚拟屏；见 `magnifier::fullscreen`）。
        if let Some(f) = &mut self.fullscreen_magnifier {
            f.draw(cfg, self.live_cursor);
        }
        // 计时器读秒（盖在特效之上、反馈浮字之下）。
        self.draw_timer();
        // 取消 / 失败等短反馈浮字（中央）。成功交付不画任何全屏白幕与中央横幅。
        if self.action_notify.is_showing() {
            self.action_notify.draw(&mut self.draw_list, self.screen);
        }
        // 录制与长截图共用的 3-2-1 倒计时（屏幕中央「即将开始 N」——全功能唯一横幅）。
        // 开关 = `general.show_countdown`：不勾时照常 3 秒等待与可取消，只是不画横幅；
        // 倒计时归零横幅即消失，之后才起录制/采集，因此不会进入产物。
        if let Some(remain) = self.rec_countdown_ms {
            if self.config.general.show_countdown {
                draw_countdown_banner(&mut self.draw_list, self.screen, remain);
            }
        }
        if let Some(anchor) = self.scroll_ready.and_then(|r| r.countdown_anchor) {
            let remain = (REC_COUNTDOWN_MS - anchor.elapsed().as_secs_f32() * 1000.0).max(0.0);
            if self.config.general.show_countdown {
                draw_countdown_banner(&mut self.draw_list, self.screen, remain);
            }
        }

        // ★ 聚光灯增量帧检测（补丁 032）：指令表组装完之后判形态。命中且上一帧
        // 同色时，把指令表**替换**成「只画脏区」的增量版（见
        // [`Self::detect_spotlight_partial`]），overlay 据此跳过整窗清屏、后端据此
        // 只呈现脏区。任何其它内容（拖尾/击键/计时器/GIF 选框……）都会让指令表
        // 偏离两指令形态，自动落回整窗路径。
        self.detect_spotlight_partial();
        // ★ 本帧已经按最新配置画出来了，清掉"请补一帧"的请求（见 `overlay_repaint_hint`）。
        // 它只在"配置改了、但那一帧还没画出来"时才有意义；清在这里而不是 `frame()` 末尾，
        // 是因为**画出像素**才算数（`frame()` 只推进状态，全屏放大分支还会整帧跳过渲染）。
        self.overlay_repaint_hint = false;
    }

    /// 「鼠标特效模块是否在用」——帧门 / 输入门 / 续帧判据的**唯一**入口。
    ///
    /// 为什么不直接用 `config.trail_module_active()`：那条只按"`composite_active` 列表
    /// 非空"给结论，把只开自己原生窗的一次性脚本（AI 对话，只有 `schema` + `run`）
    /// 也算进去 —— 覆盖层为它整屏缓冲常驻（1080p 实测 +8.8 MB 私有工作集）并 60fps
    /// 整屏重绘，而那条链路上一个像素都没画（内存归因）。
    /// 复合脚本那一半改问运行期的实例（保守分支见 `CompanionHost::any_needs_frame`）。
    fn trail_gate(&self) -> bool {
        self.config.trail_visual_active() || self.composite_needs_frame()
    }

    /// 复合脚本是否真的需要覆盖层的帧（配置粗判据 ‖ 运行期精判据）。
    fn composite_needs_frame(&self) -> bool {
        self.config.lua_ext.composite_running() && self.trail.composite_needs_frame()
    }

    /// 全屏放大开着时，覆盖层上**有没有东西要画**。
    ///
    /// ★ 这条决定全屏态下还要不要付整屏软栅格的代价（1080p 每帧几毫秒），所以口径
    /// 与 [`Self::input_needs_frame`] 的视觉部分**保持一致**：拖尾 / 悬浮标 / 点击效果 /
    /// 按键回显 / 虚拟键盘 / 键盘桌宠 / 标注，任何一样开着才画。
    /// （键盘桌宠补入：判据漏项曾让"只勾桌宠 + 全屏放大"时桌宠被吞——
    /// 与 "画中画有特效、全屏没有"同族第三实例；底层逻辑审查报告 。）
    ///
    /// ★ 刻意**不**把 `action_notify`（反馈浮字）与录制倒计时算进来：那两条是"用完即走"
    /// 的短时反馈，全屏放大时压在放大画面上没人看得清（放大的是屏幕内容，浮字在它
    /// 上面反而碍事），而它们会让整屏重绘持续整整几秒 —— 收益近零、代价实打实。
    ///
    /// 用 [`Self::trail_gate`]（`trail_visual_active ‖ composite_needs_frame`）而不是
    /// `config.trail_module_active()`：后者把一次性脚本也算成要帧，理由见
    /// `core::config::trail_visual_active` 的注释（1080p 实测多占 8.8 MB）。
    fn overlay_has_content_under_fullscreen(&self) -> bool {
        self.trail_gate()
            || self.config.key_display.enabled
            || self.config.virtual_keyboard.enabled
            || self.config.drawing.enabled
            || self.drawing.controller().is_drawing()
    }

    /// 覆盖层上**除键盘之外**还有没有东西要画。
    ///
    /// ★ 这条判据是覆盖层缩窗的白名单依据（见 `runtime::overlay` 的「覆盖层按内容
    /// 区域缩放」）。**漏掉一项 = 那项内容被缩到窗口之外、直接看不见**——比"多占点
    /// 内存"严重得多。所以这里**只列确定不画的情况**，其余一律当"有内容"、窗口保持
    /// 整窗。虚拟键盘 / 键盘桌宠本身不在这里：它们画在哪取决于直播路由，由调用方判断。
    ///
    /// 覆盖层上会画东西的来源，逐项对应 [`Self::render`] 与 `overlay` 的 paint：
    /// 拖尾 / 复合脚本、按键回显、标注 / 白板、计时器横幅、截图录屏的反馈浮字与全屏
    /// 白闪、录制倒计时横幅、GIF 选框、长截图边框、截图编辑态、放大镜。
    fn overlay_has_non_keyboard_content(&self) -> bool {
        let cfg = &self.config;
        // 鼠标特效 / 复合脚本（拖尾、点击效果、悬浮标、聚光灯……）。
        // 直播（窗口/浏览器）时覆盖层只承载这一帧的直播画面生成；鼠标特效一旦淡完，
        // 桌面上已经没有要画的内容，覆盖层就该缩回 1×1 帧引擎窗。desktop 直播仍是
        // 整屏可见内容，保持配置判据；输入挂钩与 MOUSE_INPUT_NEEDED 也仍由
        // `trail_gate` 负责，不能因为画面休眠而让鼠标事件进不来。
        if cfg.live.any_surface() {
            if self.overlay_trail_has_content() {
                return true;
            }
        } else if self.trail_gate() {
            return true;
        }
        self.overlay_has_other_content()
    }

    /// 除鼠标特效/复合脚本和直播帧引擎外，覆盖层上还有没有内容。
    ///
    /// 与 [`Self::overlay_has_non_keyboard_content`] 分开一条，是为了让
    /// 特效缩窗只看「还有没有别的可见内容」，而不把拖尾自身算进去。
    fn overlay_has_other_content(&self) -> bool {
        let cfg = &self.config;
        // 按键回显（键盘板本身不算这里的内容，可以随键盘一起搬走 / 缩窗）。
        if cfg.key_display.enabled {
            return true;
        }
        // 标注 / 白板。
        if cfg.drawing.enabled || self.drawing.controller().is_drawing() {
            return true;
        }
        // 放大镜（画中画 / 全屏）：它们各有自己的原生窗，但全屏放大是**不透明整屏
        // 窗**，与缩窗后的覆盖层叠在一起行为微妙 —— 保守起见不缩。
        if cfg.pip_running() || cfg.fullscreen_running() {
            return true;
        }
        // 计时器横幅（锚点任意，可能落在屏幕中央）。
        if self.timer_running {
            return true;
        }
        // 截图 / 录屏的反馈浮字与全屏白闪。
        if self.action_notify.is_showing() {
            return true;
        }
        // 录制倒计时横幅（屏幕中央）。
        if self.rec_countdown_ms.is_some() {
            return true;
        }
        // GIF 选框 / 长截图边框 / 截图编辑态：都在覆盖层上画框线与手柄。
        if self.gif_selection().is_some()
            || self.scroll_frame().is_some()
            || self.shot_edit_selection().is_some()
        {
            return true;
        }
        false
    }

    /// 直播时覆盖层上是否真的还有鼠标特效/复合脚本内容可显示。
    ///
    /// 与 [`Self::trail_gate`] 的配置判据分开：前者决定输入挂钩要不要武装（必须保守），
    /// 这里只决定直播中的覆盖层窗口要不要为已淡完的特效继续占着整屏后备缓冲。
    fn overlay_trail_has_content(&self) -> bool {
        self.trail.is_dirty() || self.trail.is_animating() || self.composite_needs_frame()
    }

    /// 覆盖层上**只有键盘桌宠**要画吗（其余功能全都不画）。
    ///
    /// 桌宠必须开着，且**画在桌面覆盖层上**（直播路由开启时它画去直播表面，
    /// 覆盖层上根本没有它）。
    pub fn overlay_content_is_pet_only(&self) -> bool {
        let cfg = &self.config;
        cfg.pet_layer_active()
            && cfg.live.draws_on_desktop()
            && !self.overlay_has_non_keyboard_content()
    }

    /// Window / Browser 直播时，覆盖层是否只剩直播帧引擎（无任何可见内容）。
    ///
    /// 这两种模式下键盘由 `draws_on_desktop() == false` 画进直播表面，覆盖层上
    /// 只剩生成 `live_draw_list` 的职责。注意它仍必须存在：`frame()/render()` 挂在
    /// 覆盖层 paint 里，缩成 1×1 只是省掉整屏软栅格与后备缓冲，不改变帧路由。
    fn overlay_content_is_live_frames_only(&self) -> bool {
        self.config.live.any_surface() && !self.overlay_has_non_keyboard_content()
    }

    /// 覆盖层窗口应当覆盖的区域（**屏幕物理像素**，虚拟桌面坐标）。
    ///
    /// 只有桌宠在画时缩到桌宠那块；Window / Browser 直播时覆盖层无可见内容，缩成
    /// 1×1 的帧引擎窗口（windui 要求内容区域宽高 > 0）；其余情况是整块虚拟桌面。
    /// 判据见 [`Self::overlay_content_is_pet_only`]、[`Self::overlay_content_is_live_frames_only`]。
    pub fn overlay_content_region(&self) -> ScreenRect {
        if self.overlay_content_is_pet_only() {
            if let Some(r) = self.keyboard_pet.content_bounds(&self.config) {
                return r;
            }
        }
        if self.overlay_content_is_live_frames_only() {
            return ScreenRect::new(self.screen.x, self.screen.y, 1, 1);
        }
        self.screen
    }

    /// 直播覆盖层此刻是否只承载运行中的鼠标特效/复合脚本（无其他可见内容）。
    /// 这是缩窗的前提；桌面直播、特效熄火、按键回显/标注/放大镜等一律 false。
    pub fn overlay_live_effect_context(&self) -> bool {
        self.config.live.any_surface()
            && self.overlay_trail_has_content()
            && !self.overlay_has_other_content()
    }

    /// 直播中按鼠标特效的实际绘制内容给出的保守区域（物理像素）。
    ///
    /// `Ok(None)` = 当前帧没有可测内容（调用方保留旧区域）；`Err(())` = 当前
    /// draw list 里有描边/文字/清屏等本模块无法安全估算边界的指令，调用方必须
    /// 回退整屏。两种情况的区别很关键：不能把后者当成「没内容」继续用小窗。
    pub fn overlay_live_effect_bounds(&self) -> Result<Option<ScreenRect>, ()> {
        if !self.overlay_live_effect_context() {
            return Ok(None);
        }
        let bounds = self.draw_list.content_bounds_checked()?;
        let Some(bounds) = bounds else {
            return Ok(None);
        };
        Ok(overlay_effect_region_from_bounds(
            bounds,
            self.screen,
            OVERLAY_EFFECT_REGION_MARGIN_PX,
        ))
    }

    /// 首帧之前把桌宠皮肤载入（幂等）。
    ///
    /// ★ 覆盖层的内容区域取决于桌宠目标矩形的宽高比，宽高比来自皮肤的**场景
    /// 尺寸**——皮肤没载入就算不出区域，覆盖层第一帧会按整窗分配一份 7.9MB 的
    /// 整屏后备缓冲（1080p），第二帧缩窗时那份缓冲才被释放，进程里还留着残账。
    pub fn prepare_keyboard_pet_skin(&mut self) {
        if self.config.pet_layer_active() {
            self.keyboard_pet.load_skin(&self.config);
        }
    }

    /// 休眠态下补一次模块对账（配置版本变了才真干活）。
    ///
    /// ★ 打破"新勾上复合脚本却没人把它同步进来"的死锁：同步平时挂在 `tick()` 里，
    /// 而 `tick()` 只在 `paint()` 中被调用，覆盖层休眠时一次都不跑。调用点 = 250ms
    /// 对账与 UI 通道的 `Update`（都在读帧门**之前**）。
    pub fn sync_trail_if_stale(&mut self) {
        let v = self.config_version;
        self.trail.sync_if_stale(&self.config, v);
    }

    /// 输入事件是否需要唤醒一帧。
    ///
    /// 空闲时没有帧在跑，输入到来必须主动踢一帧才画得出来；但功能全关时输入没有任何
    /// 视觉后果，踢帧只会把持续的鼠标移动钉成几十 fps 的空转（整屏重绘）。所以判据读
    /// **配置**而不是模块状态：模块状态是滞后一帧的，刚打开开关的那一帧会漏踢。
    /// ★ 各功能只听自己卡片的开关（`trail_module_active` / `key_display.enabled` /
    /// `drawing.enabled`），没有功能总开关。
    pub fn input_needs_frame(&self) -> bool {
        // ★ 视觉模块那一半与 `overlay_has_content_under_fullscreen` **同源**（收敛）：原先两处各写一遍 trail/key_display/vk/pet/drawing/is_drawing 六项，
        // 全屏那份漏了 keyboard_pet 就直接导致"只勾桌宠 + 全屏放大 = 屏上空白"。
        // 现在只在这里查一次，新增视觉模块改一处即可；下面全是**运行态**
        // （浮字 / 录制 / 选框 / 计时…），不是模块能力，不进这张表。
        self.overlay_has_content_under_fullscreen()
            // 反馈浮字正在显示：这段时间里必须持续出帧把它淡出。
            || self.action_notify.is_showing()
            // ★ 直播呈现面开着时覆盖层是帧引擎（live_draw_list 在 frame/render 里更新），
            // 呈现侧只负责消费 —— 覆盖层睡了直播画面就冻结（浏览器源同理）。
            || self.config.live.any_surface()
            // ★ 录制倒计时中：中央「即将开始 N」每秒跳一次数字，必须持续出帧。
            || self.rec_countdown_ms.is_some()
            // ★ 画中画放大：跟随鼠标、逐帧抓屏重画。不把 `enabled` 算进"需要帧"，覆盖层会
            // 因只有它一个功能而休眠（park），而帧调度器在 `paint()` 里才跑——park 后
            // 再没有 paint，放大画面永不出现（用户报"勾选后没反应"）。
            || self.config.pip_running()
            // ★ 全屏放大：同画中画，跟着鼠标逐帧抓屏重画。漏了它就是"开了没反应"。
            || self.config.fullscreen_running()
            // ★ 录制进行中：停止快捷键在 `frame()` 的输入队列里派发（见
            // `handle_action_key`）。若覆盖层在录制期间休眠，`frame()` 不再跑、
            // 停止快捷键就失效——表现为「关掉录制鼠标后按不了停止键」（其它可视化功能
            // 也全关时，录制是唯一的常驻动作）。故录制中必须保持覆盖层常驻出帧。
            // 录制线程本身独立跑、不依赖覆盖层渲染，这里只保证快捷键能被处理。
            || self.recorder.is_some()
            // ★ 上一次录制还在收尾 / 有"换格式"待办要兑现：结论要靠
            // `consume_finished_recordings` 消费，而它挂在 `frame()` 里、只有出帧才跑。
            // 漏了它就是浮字淡出后覆盖层 park → 收尾结论无人取 → `rec_finishing` 永远
            // true → 快捷键从此只弹「正在结束上一次录制…」，直到任意输入把覆盖层唤醒。
            || self.rec_finishing
            || self.rec_after_finish.is_some()
            // ★ GIF 选框挂着：边框是**覆盖层**画的（`overlay::draw_gif_frame`），
            // 而选框是在区域窗里确认的 —— 覆盖层此刻多半正 park 着，不为任何输入出帧。
            // 不把选框算进"需要帧"，框完的那一瞬间就没有下一次重绘，边框永远不上屏
            // （用户报的"选择的区域没有边框"）。
            // 录制中也要留着：边框由蓝变红是"正在录"的唯一视觉信号。
            || self.gif_sel.is_some()
            // ★ 长截图采集进行中：边框画在覆盖层上，而 park 会把缓冲刷成全透明再释放
            // （见 overlay 的休眠注释）——不为它保持醒着，边框落一层 park 就没了。
            // 停止快捷键与 Esc 另有 action_hotkey_wakes 登记（park 空档也不丢），
            // 这里保证的是"边框持续可见"而不是"按键可达"。
            // frame_demand 无需跟：边框静止一个像素不变，会话期间覆盖层醒着但不重绘，
            // 分层窗帧间不清缓冲，画面自然保持。
            || self.scroll.is_some()
            || self.scroll_ready.is_some()
            || !self.scroll_finishing.is_empty()
            // 计时器运行中：按快捷键开始 / 停止那一刻也要踢一帧把读秒画出来 / 抹掉。
            || self.timer_running
    }

    /// 浏览器源的鼠标特效动画已经在续帧时，输入事件不必再立即唤醒宿主。
    ///
    /// 浏览器源在最近一次输入后的 500ms 内由 `overlay_frame_demand` 保底排 30ms
    /// 帧并消费排队输入；这段窗口内再用即时 `request_repaint()` 唤醒宿主，62.5Hz
    /// 鼠标流就会把帧引擎推回显示器刷新率，绕过 30ms 上限。不能只看 trail 是否
    /// 正在动画：粒子可能间歇、特效可能关闭，而输入仍持续（实测活动帧 46.5fps）。
    /// 超过空闲阈值后释放即时唤醒，下一段输入才能从休息态拉起帧循环。
    /// 窗口源/桌面源保持输入即时唤醒，不做这条门控。
    pub(crate) fn input_wake_covered_by_trail_animation(&self) -> bool {
        self.config.live.browser_active() && !self.input_is_idle_now()
    }

    /// 是否有模块消费**鼠标**输入（见 [`MOUSE_INPUT_NEEDED`]）。
    ///
    /// 比 [`Self::input_needs_frame`] 窄：只有拖尾与屏幕书写要整股鼠标流；回显的
    /// 按下/抬起、虚拟键盘的键帽各走独立门（`MOUSE_ECHO_ARMED` / `VK_MOUSE_*`）。放行
    /// 整股流的代价是把 1000 条/秒的鼠标移动变成 1000 次/秒的通道唤醒。
    pub fn mouse_input_needed(&self) -> bool {
        self.trail_gate()
            || self.config.drawing.enabled
            // 已进入标注模式（可能总开关关着靠快捷键叫起来的）：鼠标要交给画笔。
            || self.drawing.controller().is_drawing()
            // ★ 虚拟键盘「捕获点击」时（启用且未勾穿透）必须收鼠标：点键帽要注入真实按键。
            // 之前漏了这条 —— 只开键盘、关掉拖尾/绘制时，桥接线程在 `MOUSE_INPUT_NEEDED`
            // 为 false 下把鼠标事件整条丢掉，`feed` 收不到 `MouseDown`，点键盘一律不注入。
            // 只在"启用且未勾穿透"时收，避免穿透态（不捕获）无谓地唤醒 1000 次/秒通道。
            || (self.config.virtual_keyboard.enabled
                && !self.config.virtual_keyboard.click_through)
            // ★ GIF 选框交互中（选框挂着、未录制、无叠层）：边框要能拖 / 缩放就**必须**收
            // 鼠标。之前漏了这条 —— `gif_interaction_enabled()` 时覆盖层已进 GifRegion、
            // `WS_EX_TRANSPARENT` 已清，但桥接线程在 `MOUSE_INPUT_NEEDED=false` 下把
            // `MouseDown` 整条丢弃，`OverlayCanvas::on_event` 收不到按下 → 边框永远拖不动、
            // 8 点永远缩不动（实测：日志里选框存在期间反复"丢弃 MouseDown"）。
            || self.gif_interaction_enabled()
    }

    /// 放大镜模块的**生命周期对账**（每次渲染开头跑一次，开销两次 bool 比较）。
    ///
    /// ★ 用户口径："卡片没勾选就不为它付出内存"。勾选（`enabled`）只是
    /// 载入许可：勾了才在下一次渲染把模块构造出来；取消勾选 = 载出，`take()` 连同
    /// 抓屏缓冲与原生窗（`PipWindow` Drop → DestroyWindow）一起释放。运行态
    /// （`active`）只决定画不画，不决定模块在不在——真正上屏仍只能由快捷键触发。
    pub(crate) fn sync_magnifier_lifecycle(&mut self) {
        if self.config.fullscreen_running() {
            // 全屏在屏：画中画整个卸下（反正被盖住）。
            self.pip_magnifier = None;
        } else if self.config.magnifier_pip.enabled && self.pip_magnifier.is_none() {
            self.pip_magnifier = Some(PipMagnifier::new());
        } else if !self.config.magnifier_pip.enabled {
            self.pip_magnifier = None;
        }
        if self.config.magnifier_fullscreen.enabled {
            if self.fullscreen_magnifier.is_none() {
                self.fullscreen_magnifier = Some(FullscreenMagnifier::new());
            }
        } else {
            self.fullscreen_magnifier = None;
        }
    }

    /// 把鼠标输入门同步到跨线程原子（构造后与每帧对账调用）。
    pub(crate) fn sync_input_gate(&self) {
        let mouse_needed = self.mouse_input_needed();
        MOUSE_INPUT_NEEDED.store(mouse_needed, Ordering::Relaxed);
        // ★ 移动采样门（复核补）：只有拖尾与屏幕书写逐点消费坐标——
        // 桥接层对它们关闭"连续移动合并"，否则弧线/笔迹被削成折线。见
        // [`MOVE_SAMPLES_NEEDED`] 的注释。
        MOVE_SAMPLES_NEEDED.store(
            self.trail_gate()
                || self.config.drawing.enabled
                || self.drawing.controller().is_drawing(),
            Ordering::Relaxed,
        );
        // ★ 与 `input_wake_covered_by_trail_animation` 同一判据，给输入桥接线程用：
        // 真时六类输入静默入队，由 ≤30ms 的直播帧消费，不再每条输入额外唤醒。
        INPUT_WAKE_COVERED_BY_TRAIL.store(
            self.input_wake_covered_by_trail_animation(),
            Ordering::Relaxed,
        );
        PET_MOUSE_ARMED.store(self.config.pet_layer_active(), Ordering::Relaxed);
        // 滚轮门与钩子的吞事件开关同源：任一放大镜开着就启用。
        // 关掉放大镜的下一帧这里立即恢复 false，Ctrl+滚轮立刻还给下层应用。
        // 缩放滚轮的武装开关与钩子同源：任一放大镜在屏上即武装。放大镜关着时
        // Ctrl+Win+滚轮毫无干预（它在系统里本就没有默认行为）。
        let zoom_wheel = self.config.pip_running() || self.config.fullscreen_running();
        crate::platform::input::mouse::set_zoom_wheel_armed(zoom_wheel);
        // 脚本滚轮门：有脚本声明 `on_wheel` 时钩子才转发普通滚轮（Scroll 特效用）。
        // 与帧门一样按"当前运行实例"对账——没有滚轮脚本时每滚一格的开销完全为零。
        crate::platform::input::mouse::set_script_wheel_armed(self.trail.any_wheel_wanted());
        // 滚轮回显门：击键回显开着**且**处于「全部」模式时才让钩子转发普通滚轮
        // （show_mouse 由 display_mode 派生——独立开关已删，见
        // `key_display::settings::from_config`。关掉任意一项，下一帧就把
        // "每滚一格唤醒一帧"的开销还回去）。虚拟键盘当前方案里有滚轮键帽
        // （`WheelUp`/`WheelDown`）时同样武装 —— 否则滚轮键帽永远收不到事件；
        // 键盘桌宠的当前布局带滚轮键帽时也一样（与虚拟键盘同口径，不靠回显也生效）。
        // wants_wheel 由 vk / 桌宠的 tick 每帧刷新，最多滞后一帧。
        let mouse_echo = (self.config.key_display.enabled
            && self.config.key_display.display_mode == "all")
            || (self.config.virtual_keyboard.enabled && self.vk.wants_wheel())
            || (self.config.pet_layer_active() && self.keyboard_pet.wants_wheel());
        crate::platform::input::mouse::set_mouse_echo_armed(mouse_echo);
        // ★ 虚拟键盘的鼠标门：方案里含鼠标键帽就要收按下/抬起，**与鼠标穿透无关**
        // （穿透只管"点键帽注不注入按键"，高亮是另一回事）。
        // 与 `wants_wheel` 同款：由 vk 的 tick 每帧刷新，最多滞后一帧。
        let vk_mouse = self.config.virtual_keyboard.enabled && self.vk.wants_mouse();
        VK_MOUSE_ARMED.store(vk_mouse, Ordering::Relaxed);
        // ★ 方向指示器单独一道 MouseMove 门：它与"点击捕获"判据相反——穿透态
        // （直播纯展示）恰恰是圆点跟随最常见的使用场景，不能跟着 MOUSE_INPUT_NEEDED
        // 一起关掉。只在方案真的带指示器时才开，避免无谓的 1000 次/秒唤醒。
        let vk_move = self.config.virtual_keyboard.enabled && self.vk.wants_move_indicator();
        VK_MOUSE_MOVE_ARMED.store(vk_move, Ordering::Relaxed);
        // ★ 把注入甄别开关同步给钩子线程（钩子在独立 TIME_CRITICAL 线程，
        // 拿不到 config，照 `MOUSE_HOOK_WANTED` 的原子量模式每帧对账）。
        crate::platform::input::keyboard::set_reject_external_inject(
            self.config.virtual_keyboard.reject_external_inject,
        );
        // ★ 鼠标低级钩子按需装卸：上面四路里只要有一路真需要鼠标，才让
        // 系统把鼠标事件派发进本进程。全关时卸载 —— 否则每一次全系统鼠标移动都会
        // 调用我们的回调（即便桥接层随后把事件丢掉），正是用户说的"没开功能却在跑"。
        crate::platform::input::hook::set_mouse_hook_enabled(
            mouse_needed
                || zoom_wheel
                || mouse_echo
                || vk_mouse
                || vk_move
                // 键盘桌宠只认按下/抬起（低频），钩子装了但 MouseMove 仍被桥接层拦掉。
                || self.config.pet_layer_active(),
        );
    }

    /// 是否需要继续重绘。
    ///
    /// 判据是「画面**会变**」而不是「有东西」：悬浮标的指令每帧都一样，拿"有内容"
    /// 续帧就是永久空转。提示浮字的淡出是定时事件，用 `next_change_ms` 报出截止时刻，
    /// 平台可以一直睡到那时。
    ///
    /// ★ 标注模式**空闲时必须报 `Idle`**：标注是一件"用户动一下才有变化"的事，画完最后一笔
    /// 到用户下次按下之间，画面一个像素都不变。漏掉这一条的表现是"进入标注模式后 CPU 一直
    /// 满着"——因为覆盖层是整屏 CPU 软渲染，每一帧都是实打实的全屏绘制。所以按钮显示与
    /// 标注浮字这两路**各报各的截止时刻，取更早的那个**，而不是谁先命中就返回谁。
    ///
    /// ★ 空闲连续动画限速（E5）：最终合并完各模块需求后，距最近一次输入已满
    /// 500ms（或启动后尚无输入）时，把 `<32ms` 的 `After` 抬到 32ms；有输入后
    /// 500ms 内保持原需求。`Now` / `Idle` / 已 ≥32ms 的定时不变。
    ///
    /// 只作用在**最终合并结果**上：上方 follow 分支的早退（首帧 `Now`、放大镜
    /// 30ms 静止重抓、悬浮标脚本指定的淡出节拍）保持原语义——放大镜轮询不是
    /// "连续动画"，仍按 `LOOK_INTERVAL_MS`。纯直播帧的 30ms 下限见
    /// [`Self::overlay_frame_demand`]，它在直播帧引擎独占覆盖层时取未限速的
    /// 原始需求，不经这条 32ms 抬升。
    pub fn frame_demand(&self) -> FrameDemand {
        self.frame_demand_inner(true)
    }

    /// `frame_demand` 的实现体；`apply_idle_cap=false` 只取原始合并需求，供
    /// 纯直播帧路径套既有的 30ms 下限（不能先被空闲动画的 32ms 抬升改掉节拍）。
    fn frame_demand_inner(&self, apply_idle_cap: bool) -> FrameDemand {
        if self.trail.is_animating() {
            return FrameDemand::Now;
        }

        // 键盘桌宠的鼠标跟随（皮肤带 `mouse_pad` 时）。
        //
        // ★ 两个坑叠在一起，缺一条就是"完全不动"：
        // ① 帧门返回 Idle 时 `frame()` 不执行，而读光标写在 `frame()` 里 —— 会锁死；
        // 所以光标判断必须放在**帧门**这里。
        // ② 光靠 `MouseMove` 唤醒不了：桥接线程的 MouseMove 只认
        // `MOUSE_INPUT_NEEDED` / `VK_MOUSE_MOVE_ARMED`，键盘桌宠两者都不占，
        // 事件被整条丢弃 → 帧门根本没有被调用的机会。
        // 所以这里用**定时轮询**：光标动 → 立刻一帧；静止 → 50ms 后再看一次
        // （20fps 的轮询开销远小于放行 1000Hz 鼠标流）。
        let mut keyboard_pet_poll_ms: Option<u32> = None;
        if self.config.pet_layer_active() && self.keyboard_pet.wants_cursor_follow() {
            let (cx, cy) = cursor_pos();
            if self.keyboard_pet.cursor_moved(cx as f32, cy as f32) {
                return FrameDemand::Now;
            }
            keyboard_pet_poll_ms = Some(50);
        }

        // ★★ 录制倒计时续帧：倒计时是**定时事件**，必须保证"睡到下一次数字跳变"——
        // 屏幕静止时若直接 Idle，倒计时会冻结在上膛那一帧（唤醒帧扣 200ms 后再无帧来推）。
        //
        // ★ 但**不能在此早退**（F17）：旧实现 `return FrameDemand::After(...)` 会吞掉下面
        // follow 分支的「光标移动 → Now」与其它模块的续帧，让倒计时与它们互相打架。
        // 改为完全交给下方 soonest 的 min 合并（见 922-925），倒计时与其它定时事件
        // 取更早者、互不吞并；follow 分支"不早退、落到 soonest"的既有语义也得以保留。

        // ★ 光标跟随特效（悬浮标 / 拖尾）的续帧门禁 —— 这是"快速移动卡顿 + CPU 随速度涨"
        // 的修复核心。
        //
        // 旧逻辑：这类特效静止时也返回 `Idle`，于是 windui 走**事件驱动分支**——只在鼠标钩子
        // 每收到一次移动 `request_repaint` 触发的 `WM_PAINT` 里提交，**提交率被鼠标回报率绑架
        // （125–1000Hz）**，没有 vsync 上限。每次移动都来一次整屏 `UpdateLayeredWindow`，快速
        // 移动时提交远超额、且画在事件过期坐标上 → 卡顿感 + CPU 跳动到 8%。
        //
        // 新逻辑：特效激活且"光标相对上一呈现帧移动了"就返回 `Now`，windui 的**动画分支**会把
        // 提交限到原生刷新率（`due = frame_ms`）；光标静止立即 `Idle` → 0% CPU。移动判据在
        // 这里"消费"一次（`last_presented` 写回），所以下一帧若光标没动必然休眠。
        let follow = self.config.hover_running()
            || self.trail_gate()
            || self.config.pip_running()
            || self.config.fullscreen_running();
        if follow {
            let live = self.live_cursor;
            if live != self.last_presented.get() {
                self.last_presented.set(live);
                return FrameDemand::Now;
            }
            // 放大镜刚开启但还没抓出首帧：强制出一帧出画——否则光标恰停在上一呈现帧
            // 的位置（常见于刚打开时的静止状态）会被上面误判成 `Idle`，面板一直不出现。
            if self.config.pip_running()
                && self.pip_magnifier.as_ref().is_none_or(|m| !m.has_frame())
            {
                return FrameDemand::Now;
            }
            // 面板宽/高/倍率/位置滑条被改动、但鼠标没在桌面上动（停在设置窗上）：也要
            // 出帧重画，否则帧门休眠、改动反映不到面板上（用户报"滑条没反应"）。
            if self.config.pip_running()
                && self
                    .pip_magnifier
                    .as_ref()
                    .is_some_and(|m| m.needs_fresh(&self.config))
            {
                return FrameDemand::Now;
            }
            // 全屏放大：与上面画中画那两条一一对应（首帧 + 倍率改动）。
            if self.config.fullscreen_running()
                && self
                    .fullscreen_magnifier
                    .as_ref()
                    .is_none_or(|m| !m.has_frame() || m.needs_fresh(&self.config))
            {
                return FrameDemand::Now;
            }
            // ★★ 鼠标静止 ≠ 屏幕静止（用户报"点出菜单面板不刷新"）：放大镜
            // 在屏上时，覆盖层必须按"静止重抓节拍"持续醒着出帧——上一帧画过去超过
            // `LOOK_INTERVAL` 就安排一次定时唤醒，而不是返回 Idle 睡死。★ 必须排在
            // 两个放大镜的"首帧 / 参数改动强制出帧"之后：那两条是 Now，优先级更高。
            //
            // 为什么是**定时出帧轮询**而不是"等屏幕内容变化的事件"：菜单弹出这类内容
            // 变化没有直达本进程的事件通道（DXGI 的 dirty 区回调意味着要把采集从 GDI
            // 换成 DDA 常驻会话），而 30FPS 的小面积 BitBlt + GDI 合成本来就是放大镜
            // 的稳态成本——鼠标移动时它本来就一直在付。两个放大镜都没开时不进这条，
            // 静止零功耗的既有语义不变。
            if self.config.pip_running() || self.config.fullscreen_running() {
                return FrameDemand::After(crate::modules::magnifier::LOOK_INTERVAL_MS);
            }
            // ★ 悬浮标脚本自己要的续帧（`draw` 返回一个毫秒数 = "多久之后再来一帧"）。
            //
            // 「晃动定位」的定位环 3 秒淡出就靠这条：环出现后手就停了，而分层窗帧间
            // **不清缓冲**——没有续帧，屏上就永久定格在环刚出现那一帧（看起来像"环
            // 不消失"）。返回数字即排一次定时唤醒；脚本淡出结束后不再返回 → 自动收敛
            // 回 `Idle`，静止零功耗的既有语义不变。
            if self.config.hover_running() {
                if let Some(ms) = self.trail.hover_next_frame_ms() {
                    return FrameDemand::After(ms.max(1));
                }
            }
            // ★ 用户实测「松开了色相也还在」：follow 分支光标静止若直接
            // Idle 睡死，虚拟键盘按下反馈的**最小可见窗口到期帧**（色相回退 / 高亮
            // 熄灭）永远不会被调度——松开瞬间出的是「还亮着」的那一帧，屏幕从此
            // 定格。禁止在此早退：落到下方 soonest 计算，把 vk / 击键回显等定时
            // 事件纳入；没有定时事件时依然 Idle，静止零功耗语义不变。
        }

        // 标注提示浮字（进入/退出各 2 秒淡出）。
        let mut soonest = self.drawing.next_change_ms();
        // 按键弹窗的淡出。
        if self.config.key_display.enabled {
            if let Some(ms) = self.key.next_change_ms() {
                soonest = Some(soonest.map_or(ms, |cur| cur.min(ms)));
            }
        }
        // 虚拟键盘：按住修饰键期间画面不变但松开要重画（保守 100ms 轮询）；淡出同击键回显。
        if self.config.virtual_keyboard.enabled {
            if let Some(ms) = self.vk.next_change_ms() {
                soonest = Some(soonest.map_or(ms, |cur| cur.min(ms)));
            }
        }
        // 键盘桌宠：只开它、其它模块全关时，没有这条分支帧门会直接 Idle —— 覆盖层
        // 永远不出帧，皮肤加载成功了屏上却什么都没有（用户报"开了没反应"）。
        if self.config.pet_layer_active() {
            if let Some(ms) = self.keyboard_pet.next_change_ms() {
                soonest = Some(soonest.map_or(ms, |cur| cur.min(ms)));
            }
        }
        // 截图 / 录屏反馈浮字。
        if let Some(ms) = self.action_notify.remain_ms() {
            soonest = Some(soonest.map_or(ms, |cur| cur.min(ms)));
        }
        // 录制倒计时：数字每秒跳一次，睡到下一次跳变即可（1 fps 的代价换"看得见的
        // 3-2-1"，远低于录屏本身的开销）。
        if let Some(remain) = self.rec_countdown_ms {
            let ms = rec_countdown_next_change_ms(remain);
            soonest = Some(soonest.map_or(ms, |cur| cur.min(ms)));
        }
        // 长截图倒计时同款：睡到数字跳变 / 归零时刻再出帧。
        if let Some(anchor) = self.scroll_ready.and_then(|r| r.countdown_anchor) {
            let remain = (REC_COUNTDOWN_MS - anchor.elapsed().as_secs_f32() * 1000.0).max(0.0);
            let ms = rec_countdown_next_change_ms(remain);
            soonest = Some(soonest.map_or(ms, |cur| cur.min(ms)));
        }

        // 计时器：跑着就持续出帧。1fps 足够显示整秒跳变，但倒计时归零需在 ≤200ms 内
        // 被 `advance_timer` 捕获，故续帧上限压到 200ms（5fps）。
        if self.timer_running {
            soonest = Some(soonest.map_or(200, |cur| cur.min(200)));
        }

        // 键盘桌宠的鼠标轮询：只在"没有更早的事件"时生效，不抢占其它模块的续帧。
        if let Some(ms) = keyboard_pet_poll_ms {
            soonest = Some(soonest.map_or(ms, |cur| cur.min(ms)));
        }

        match soonest {
            None => FrameDemand::Idle,
            Some(0) => FrameDemand::Now,
            // 至少 1ms：0 已在上面归到 `Now`，0 会让平台立刻再出帧。
            Some(ms) => {
                let demand = FrameDemand::After(ms.max(1));
                if apply_idle_cap {
                    cap_idle_animation_demand(
                        demand,
                        input_is_idle(self.last_input_at.get(), std::time::Instant::now()),
                    )
                } else {
                    demand
                }
            }
        }
    }

    /// 最近一次输入是否已超过空闲阈值（`None` = 尚无输入，视为空闲）。
    ///
    /// 浏览器源独走时，直播发布在输入空闲后要降低节拍；窗口源仍保持 30fps，
    /// 不能由这个判据一起降频。
    pub(crate) fn input_is_idle_now(&self) -> bool {
        input_is_idle(self.last_input_at.get(), std::time::Instant::now())
    }

    /// 覆盖层本帧之后的续帧需求。
    ///
    /// Window / Browser 直播时覆盖层只剩帧引擎，直播呈现侧按 33ms 消费
    /// `live_frame_pending`，不必跟着键盘/桌宠的 60fps 动画节拍跑。缩到 1×1 后画空
    /// 覆盖层很便宜，但 `frame()/render()` 仍要每帧重新生成全量指令，还让 windui 的
    /// 高精度定时器一直醒着。
    ///
    /// Window / Desktop 只对「覆盖层无可见内容」的直播模式限速；鼠标特效、标注、回显、
    /// 放大镜等覆盖层视觉还在时原样返回 `frame_demand`（录屏要录到这些）。
    ///
    /// ★ 浏览器源的活动输入窗（`!input_is_idle_now()`）也套这条 30ms 下限，即使
    /// 覆盖层上还有鼠标拖尾等视觉。浏览器源的呈现面独立按 30ms 活动节拍发布，
    /// 输入在 `frame()` 里被消费；另外 `eventloop` 在拖尾动画续帧时不再为逐个输入
    /// 立即 `request_repaint()`。两条合起来避免 62.5Hz 输入唤醒把帧引擎推回 60fps。
    /// 窗口源仍维持输入即时与动画不被压帧；桌面源完全不变。
    ///
    /// 下限取 30ms 而不是 33ms：windui 的动画配速是 `due = max(frame_ms, ask)`，且
    /// `due <= 32ms` 才用 1ms 高精度定时器；33ms 会掉到系统粗 tick，实际会抖成 31/47ms。
    /// 30ms 保证 33ms 的直播对账每拍都能拿到新帧，同时把帧引擎压到约 30fps。
    pub fn overlay_frame_demand(&self) -> FrameDemand {
        let cap_for_active_browser =
            self.config.live.browser_active() && !self.input_is_idle_now();
        if cap_for_active_browser {
            // 最近输入窗内即使所有动画都暂时归零，也要排下一拍消费后续输入。
            // 输入桥接线程对六类输入静默入队，不能再靠输入本身立即唤醒。
            match self.frame_demand_inner(false) {
                FrameDemand::Idle => FrameDemand::After(OVERLAY_LIVE_FRAME_MIN_MS),
                // ★ 长定时（浮字约 2s / 倒计时 / 计时器）也压到下一拍：活动输入窗里
                // 输入是静默入队的，只靠 ≤30ms 的这一拍消费；保留原时刻等于让
                // 按键/点击/滚轮等两秒。1ms 下限沿用 `frame_demand_inner` 的约定。
                FrameDemand::After(ms) => {
                    FrameDemand::After(ms.min(OVERLAY_LIVE_FRAME_MIN_MS).max(1))
                }
                demand => cap_live_only_frame_demand(demand),
            }
        } else if self.overlay_content_is_live_frames_only() {
            // 纯直播帧引擎只吃既有的 30ms 下限：不能先过空闲动画的 32ms 抬升，
            // 否则桌宠 16ms 动画在空闲时会被抬成 32ms，直播对账的 30ms 节拍就变了。
            cap_live_only_frame_demand(self.frame_demand_inner(false))
        } else {
            self.frame_demand()
        }
    }

    // ─── 控制面板 ───
    //
    // 登记动作现在是 [`PanelHost::open_panel`] 的实现（`impl PanelHost for Runtime` 在
    // `mod.rs`）——面板不再直接调用本运行时的方法，而是经那个契约取用。
}

/// 直播帧引擎的续帧间隔下限（约 30fps）。
const OVERLAY_LIVE_FRAME_MIN_MS: u32 = 30;

/// 把「覆盖层只剩直播帧引擎」时的续帧需求压到约 30fps。
///
/// 只在 `overlay_content_is_live_frames_only()` 为真时由 `overlay_frame_demand`
/// 调用；`Idle` 保持静止，比下限更晚的定时事件保持原时刻。
fn cap_live_only_frame_demand(demand: FrameDemand) -> FrameDemand {
    match demand {
        FrameDemand::Now => FrameDemand::After(OVERLAY_LIVE_FRAME_MIN_MS),
        FrameDemand::After(ms) => FrameDemand::After(ms.max(OVERLAY_LIVE_FRAME_MIN_MS)),
        FrameDemand::Idle => FrameDemand::Idle,
    }
}

/// 距最近一次输入超过多久才算空闲（毫秒）。有输入后 500ms 内不降帧：动画刚被
/// 操作触发时要跟手；过一会儿没人动才收油。
pub(crate) const IDLE_INPUT_MS: u128 = 500;

/// 空闲连续动画的续帧间隔下限（约 30fps）。取 32ms 而不是 33ms：windui 的
/// `due <= 32ms` 才走高精度定时器（33ms 会掉到系统粗 tick，抖成 31/47ms）。
pub(crate) const IDLE_ANIMATION_CAP_MS: u32 = 32;

/// 最近一次输入是否已过去 [`IDLE_INPUT_MS`]（`None` = 启动后尚无输入，视为空闲）。
///
/// `now` 由调用方注入：帧门一次取时供判据用，单测可直接构造时间戳验证 500ms
/// 边界，不必真实 sleep。
fn input_is_idle(last_input_at: Option<std::time::Instant>, now: std::time::Instant) -> bool {
    last_input_at.is_none_or(|t| {
        now.saturating_duration_since(t) >= std::time::Duration::from_millis(IDLE_INPUT_MS as u64)
    })
}

/// 空闲时把 `<32ms` 的连续动画 `After` 抬到 [`IDLE_ANIMATION_CAP_MS`]。
///
/// 只抬短间隔：`After(50)` 等本身已低于 30fps 的定时、`Now`（首帧 / 边沿）与
/// `Idle` 保持原样；有输入时不降帧（原样返回调用方需求）。`After(0)` 同样
/// 按 `<32` 处理——不过 `frame_demand_inner` 在到达这里之前已把 0 归为 `Now`。
fn cap_idle_animation_demand(demand: FrameDemand, idle: bool) -> FrameDemand {
    if !idle {
        return demand;
    }
    match demand {
        FrameDemand::After(ms) if ms < IDLE_ANIMATION_CAP_MS => {
            FrameDemand::After(IDLE_ANIMATION_CAP_MS)
        }
        other => other,
    }
}

#[cfg(test)]
mod tests {

    /// ★ 回归（用户实测「松开了色相也还在」；后改钉滚轮脉冲）：
    /// 开着悬浮标（follow 分支）且虚拟键盘有**定时到期事件**时，帧门必须为到期帧
    /// 续帧（After），而不是 Idle 睡死——否则到期瞬间之后屏幕停在过期画面。
    /// 之后键盘/鼠标松开恢复走事件、不再有定时窗，剩下的定时路径是滚轮脉冲
    /// （没有抬起事件，靠 `MIN_VISIBLE_SEC` 窗口 + sweep 收走），用它做探针。
    #[test]
    fn follow_frames_still_wake_for_vk_pulse_window() {
        let mut cfg = Config::default();
        cfg.virtual_keyboard.enabled = true;
        cfg.virtual_keyboard.style = "skin-ddnet".into();
        cfg.trail.hover_enabled = true;
        cfg.trail.hover_active = Some(vec!["solid".into()]);
        let mut rt = Runtime::new(cfg.clone());
        let tick = crate::core::tick::Tick {
            raw_ms: 16.0,
            smooth_ms: 16.0,
            dt_ms: 16.0,
            elapsed_ms: 16.0,
        };
        // 一次 trail.tick：把 config 播进控制器（hover_active 非空 → follow 成立）。
        rt.trail.tick(&tick, &cfg, 1);
        assert!(rt.config.hover_running(), "悬浮标应处于运行（follow 分支）");
        rt.feed(crate::core::events::InputEvent::MouseWheel {
            delta: 120,
            horizontal: false,
            x: 0,
            y: 0,
            time_ms: 0,
        });
        rt.frame();
        assert!(
            matches!(rt.frame_demand(), FrameDemand::After(_) | FrameDemand::Now),
            "脉冲窗口到期帧必须续帧（follow 分支不得 Idle 睡死）"
        );
    }
    use super::*;
    use crate::modules::drawing::controller::DrawMode;
    use crate::runtime::tests_kit::*;

    /// ★ 回归（F01）：浮字推进必须用**本帧增量**，不能拿进程累计的 `elapsed_ms` 当 dt。
    ///
    /// 旧代码 `action_notify.tick(tick.elapsed_ms as f32 / 1000.0)`：进程跑过约 2 秒后，
    /// 任何一次 show() 都在同一帧被减成 ≤0，用户看不到「正在保存…」「截图失败」等任何反馈。
    /// 这里把帧时钟累计推过 2 秒，再 show()，走真实 `frame()` 一帧，断言浮字仍在——
    /// 旧实现会一次扣光。
    #[test]
    fn action_notify_is_not_drained_by_a_large_elapsed_clock() {
        let mut cfg = Config::default();
        cfg.keyboard_pet.enabled = false; // 显式关掉桌宠类型
        let mut rt = Runtime::new(cfg);
        // 用 test-only 钩子每次注入 50ms，让 clock.elapsed_ms 累计超过 2 秒（模拟已运行一会儿）。
        for _ in 0..60 {
            rt.clock.rewind_for_test(50);
            rt.clock.tick();
        }
        rt.action_notice("正在保存…");
        let before = rt.action_notify.remain_ms();
        assert_eq!(
            before,
            Some((crate::modules::drawing::notify::Notify::DURATION * 1000.0) as u32),
            "show 之后初始剩余应满 2 秒"
        );
        // 走真实链路：内部 clock.tick() 后把 dt 传给 action_notify。
        rt.frame();
        assert!(
            rt.action_notify.is_showing(),
            "时钟累计已超 2 秒，浮字不许被一帧扣光（F01 回归）"
        );
        let after = rt.action_notify.remain_ms().expect("仍在显示");
        assert!(
            after > 1800,
            "一帧只应扣掉约一个 dt（≤50ms），实际剩余仅 {after}ms —— 又被累计值扣了"
        );
    }

    /// ★ 回归：浮字靠 `FrameDemand::After(remain_ms)` 定时唤醒，帧间隔可达
    /// 2 秒；推进必须用 `raw_ms`。旧实现用被 clamp 到 50ms 的 `dt_ms`，每醒一次只
    /// 扣 50ms 又睡回 ~2s，长截图取消的提示几十秒不散。
    #[test]
    fn action_notify_expires_on_scheduled_frame_after_long_sleep() {
        use crate::modules::drawing::notify::Notify;
        let mut cfg = Config::default();
        cfg.keyboard_pet.enabled = false;
        let mut rt = Runtime::new(cfg);

        rt.action_notice("长截图已取消");
        assert!(rt.action_notify.is_showing());
        // 平台按截止时刻睡满 DURATION 后才唤醒这一帧。
        rt.clock
            .rewind_for_test((Notify::DURATION * 1000.0) as u64 + 50);
        rt.frame();
        assert!(
            !rt.action_notify.is_showing(),
            "睡到截止时刻的那一帧必须让浮字消失（旧实现每帧只扣 50ms）"
        );
    }

    /// ★ 回归（F17）：录制倒计时与其它定时事件（这里用计时器，需求 200ms）同时存在时，
    /// 帧门必须取**更早者**，不能被倒计时的"睡到下一次数字跳变"（可达 ~1000ms）吞掉。
    /// 旧实现在倒计时上膛处直接 `return After(倒计时)`，把计时器的 200ms / 光标跟随的 Now
    /// 一并盖掉，且让下方的 eventually-min 合并成为死代码。
    #[test]
    fn countdown_does_not_swallow_other_timers_in_frame_demand() {
        let mut cfg = Config::default();
        cfg.keyboard_pet.enabled = false;
        cfg.global.timer.enabled = true; // 计时器需先许可，toggle 才生效
        let mut rt = Runtime::new(cfg);
        // 计时器跑着（需求 ≤200ms）+ 录制倒计时上膛（需求 ≤~1000ms）。
        rt.toggle_timer();
        assert!(rt.timer_running, "计时器应在跑");
        rt.arm_countdown(3000.0);
        match rt.frame_demand() {
            FrameDemand::Now => {}
            FrameDemand::After(ms) => assert!(
                ms <= 200,
                "倒计时不得吞掉计时器的 ≤200ms 续帧需求，实际排了 {ms}ms"
            ),
            FrameDemand::Idle => panic!("两者都在跑，绝不能报 Idle"),
        }
    }

    /// 本文件**生产代码**文本（`#[cfg(test)]` 之前那一段）——结构性门禁用。
    /// 同款先例见 `platform::clipboard_history::tests::production_src`。
    fn production_src() -> &'static str {
        const SRC: &str = include_str!("frame.rs");
        // 必须钉到测试模块那一个 `#[cfg(test)]`：文件中间可能还有别的。
        let cut = SRC
            .find("mod tests {")
            .and_then(|i| SRC[..i].rfind("#[cfg(test)]"))
            .unwrap_or(SRC.len());
        &SRC[..cut]
    }

    /// ★★ 任务 5 的回归锁：全屏放大时**开着拖尾就必须继续画覆盖层**。
    ///
    /// 用户口径：*"画中画放大时，有鼠标特效。但是全屏放大的时候没有。"*
    ///
    /// 旧代码在 `render()` 里对全屏态无条件 `return`（省掉 1080p 每帧几毫秒的软栅格），
    /// 代价是 trail / key / vk / drawing 一个都不画。几何侧的修法是那个 `return` 改成
    /// "没东西要画才 return"，所以这里钉住两件事：
    /// ① 判据本身对（纯逻辑，见下一条）；
    /// ② `render()` 里那个 `return` **真的被判据挡住了**（结构性）—— 判据写得再对，
    /// 哪天有人"顺手清理"把它换成无条件 `return`，纯逻辑测试照样全绿。
    #[test]
    fn the_fullscreen_early_return_is_guarded_by_the_content_check() {
        let src = production_src();
        // 锚点取"全屏窗已上屏"那一段（`fullscreen_on` 分支），而不是文件里别处的
        // `fullscreen_running()`（帧门、生命周期各有几处）。
        let anchor = "if f.is_shown() {";
        let at = src
            .find(anchor)
            .unwrap_or_else(|| panic!("render 里应还有全屏窗已上屏的分支，锚点 {anchor:?} 不见了"));
        // 该分支往后 400 字符内必须出现判据调用。
        let window = &src[at..(at + 400).min(src.len())];
        assert!(
            window.contains("overlay_has_content_under_fullscreen()"),
            "全屏态那个提前 `return` 必须被 `overlay_has_content_under_fullscreen()` 挡住，\
             否则全屏放大时鼠标特效又没了（用户反馈）"
        );
    }

    /// 全屏态下"覆盖层有没有东西要画"的判据。
    ///
    /// 两头都要钉住，一头都不能松：
    /// - 开着任一视觉功能 → `true`（**这是本次修复本身**：不然特效又被全屏吞掉）；
    /// - 全关 → `false`（**这是性能底线**：全屏态下覆盖层要真出帧，1080p 每帧几毫秒，
    /// 无条件出帧等于把"全屏放大"变成持续满载 —— 那正是旧代码 `return` 想省的）。
    #[test]
    fn fullscreen_keeps_the_overlay_only_when_something_is_drawn_on_it() {
        // ① 全关（`drawing_only()` 把 key_display 关了，但 drawing 是开的）→ 先关掉。
        let mut rt = drawing_only();
        rt.config.drawing.enabled = false;
        assert!(
            !rt.overlay_has_content_under_fullscreen(),
            "什么都不开时不该继续画覆盖层（全屏态下每帧是整屏软栅格）"
        );

        // ② 拖尾一开就必须在画了（★ 本次修复：旧代码这时什么都不画）。
        rt.config.trail.trail_enabled = true;
        assert!(
            rt.overlay_has_content_under_fullscreen(),
            "全屏放大时开着拖尾就必须继续画覆盖层——用户反馈\"全屏放大没有鼠标特效\""
        );
        rt.config.trail.trail_enabled = false;

        // ③④ 其余视觉功能**逐个单独开启**都要有内容。逐个断言不许抽查——
        // 前这里漏了 keyboard_pet，全屏放大吞桌宠正是这个覆盖缺口。
        for name in ["按键回显", "虚拟键盘", "键盘桌宠", "标注"] {
            let mut r = drawing_only();
            r.config.drawing.enabled = name == "标注";
            r.config.key_display.enabled = name == "按键回显";
            r.config.virtual_keyboard.enabled = name == "虚拟键盘" || name == "键盘桌宠";
            r.config.keyboard_pet.enabled = name == "键盘桌宠";
            assert!(
                r.overlay_has_content_under_fullscreen(),
                "{name} 开着时覆盖层必须有内容"
            );
            // ★ 两处判据同源：全屏要画 ⇒ 帧门也必须醒着。将来谁再加视觉模块只改
            // `overlay_has_content_under_fullscreen` 一处，这条测试同时守住两边。
            assert!(
                r.input_needs_frame(),
                "{name} 开着时帧门也必须保持出帧（与全屏判据同源）"
            );
        }
    }

    /// 标注模式**空闲时必须报 `Idle`**——这是整个功能的性能底线。
    ///
    /// 覆盖层是整屏 CPU 软渲染，每一帧都是实打实的全屏重绘。这一条退化的表现不是"卡"，
    /// 而是"进过一次标注模式之后 CPU 再也没降下来，而屏幕上什么都没在动"，用户几乎
    /// 不可能把这两件事联系起来。
    #[test]
    fn annotation_idle_demands_no_frames() {
        let mut rt = drawing_only();
        rt.drawing.controller_mut().toggle(DrawMode::Screen, 0.0);

        // 刚进模式：「屏幕标注模式」开始 2 秒淡出 → 必须排帧，且排的是**截止时刻**
        // 而不是"立刻再来一帧"（后者会让淡出期间一直空转全屏绘制）。
        assert_eq!(
            rt.frame_demand(),
            FrameDemand::After(2000),
            "刚进标注应报出浮字淡出的截止时刻"
        );

        // 画一笔。画完之后画面就静止了，浮字也还在淡出。
        let mut c = Point { x: 100.0, y: 100.0 };
        rt.drawing.controller_mut().begin_stroke(c, 0.0);
        for _ in 0..20 {
            c.x += 20.0;
            c.y += 5.0;
            rt.drawing.controller_mut().extend_stroke(c);
        }
        rt.drawing.controller_mut().end_stroke();
        assert_eq!(rt.drawing.controller().history().stroke_count(), 1);

        // 让浮字淡完。之后必须一帧都不排。
        for _ in 0..50 {
            rt.drawing.controller_mut().tick(&dt_tick(50.0));
        }
        assert_eq!(
            rt.frame_demand(),
            FrameDemand::Idle,
            "标注中、浮字已消失、没有任何动画 → 必须 Idle（否则整屏空转）"
        );
    }

    /// 退出标注后那 2 秒「已退出绘图」还要画；淡完立刻停帧。
    ///
    /// 与上一条合起来是同一个闸门的两侧：**漏掉续帧则提示看不见，多续一帧则永久空转**。
    #[test]
    fn exit_toast_keeps_frames_until_it_fades() {
        let mut rt = drawing_only();
        rt.drawing.controller_mut().toggle(DrawMode::Screen, 0.0);
        // 退出走同一个 toggle，0.5s 去抖要跨过（1.0 - 0.0 = 1.0 > 0.5）。
        rt.drawing.controller_mut().toggle(DrawMode::Screen, 1.0);
        // ★ 起 `toggle` 只**报意图**（`DrawRequest::AnnotateExit`）—— 真正停、
        // 以及"先合成留档、再放掉那张冻结帧"的顺序都在 `Runtime` 这一侧。所以这里要把
        // 请求喂给消费点，跟 `frame()` 里跑的是同一条路（否则测的就不是线上那条链）。
        assert!(
            rt.drawing.controller().is_drawing(),
            "报意图不等于已经停：产物还没合成"
        );
        rt.handle_draw_request();
        assert!(!rt.drawing.controller().is_drawing());
        assert!(
            matches!(rt.frame_demand(), FrameDemand::After(_)),
            "「已退出绘图」还在淡出，不能报 Idle"
        );

        for _ in 0..50 {
            rt.drawing.controller_mut().tick(&dt_tick(50.0));
        }
        assert_eq!(rt.frame_demand(), FrameDemand::Idle);
    }

    /// ★ 光标跟随特效（悬浮标 / 拖尾）的续帧门禁：激活且**光标移动**才续帧（≤刷新率），
    /// 静止立即休眠（0% CPU）。这正是"快速移动卡顿 + CPU 随速度涨"的修复判据。
    #[test]
    fn cursor_follow_tracks_at_vsync_and_sleeps_when_still() {
        let mut rt = Runtime::new(Config::default());
        rt.config.trail.hover_enabled = true; // 悬浮标卡

        // 首帧：last_present 为 None → 必须续帧（启动即跟手）。
        rt.live_cursor = (100.0, 100.0);
        assert!(
            matches!(rt.frame_demand(), FrameDemand::Now),
            "悬浮标激活、首帧应续帧"
        );
        // 光标没动：应休眠（不提交，0% CPU）。
        assert!(
            matches!(rt.frame_demand(), FrameDemand::Idle),
            "光标静止应休眠"
        );
        // 光标移动：应续帧（≤刷新率，由 windui 动画分支的 due=frame_ms 限流）。
        rt.live_cursor = (640.0, 480.0);
        assert!(
            matches!(rt.frame_demand(), FrameDemand::Now),
            "光标移动应续帧"
        );
    }

    /// ★ 悬浮标脚本**自己**要的续帧（`draw` 返回的毫秒数）帧门必须照办。
    ///
    /// 「晃动定位」的定位环 3 秒淡出全靠它：环一出现手就停了，而分层窗帧间**不清缓冲**——
    /// 没有续帧，屏上就永久定格在环刚出现那一帧（用户看到的是"环不消失"）。淡出跑完
    /// 脚本不再返回 → 立刻收敛回 `Idle`，静止零功耗不被破坏。
    #[test]
    fn hover_script_frame_request_keeps_frames_coming() {
        let mut rt = Runtime::new(Config::default());
        rt.config.trail.hover_enabled = true;
        rt.trail.hover_mut().enabled = true;
        rt.trail
            .hover_mut()
            .sync_instances(&["HoverDot/solid".into()]); // 实例承载续帧请求
        rt.live_cursor = (100.0, 100.0);
        // 首帧消费掉"光标移动"这一次性判据，之后才是稳态判据。
        assert!(
            matches!(rt.frame_demand(), FrameDemand::Now),
            "悬浮标激活、首帧应续帧"
        );
        assert_eq!(
            rt.frame_demand(),
            FrameDemand::Idle,
            "光标静止 + 脚本没请求 → 必须休眠"
        );
        // 脚本要 32ms 后再来一帧（定位环的淡出节拍）。
        rt.trail.hover_mut().instances[0].set_next_frame_ms(Some(32));
        assert_eq!(
            rt.frame_demand(),
            FrameDemand::After(32),
            "脚本请求了续帧 → 帧门必须排上"
        );
        // 淡出结束（脚本不再返回）→ 立即收敛。
        rt.trail.hover_mut().instances[0].set_next_frame_ms(None);
        assert_eq!(rt.frame_demand(), FrameDemand::Idle);
    }

    /// ★ 配置被面板改过 → 必须请覆盖层补一帧（用户口径："细分刻度有时不起作用"）。
    ///
    /// 改完那一刻光标多半停在面板上没动，帧门判"光标没移动"返回 `Idle`，而分层窗帧间
    /// 不清缓冲 —— 屏上留着改动前那一帧，直到用户把鼠标移回桌面才突然变过来。
    #[test]
    fn config_change_asks_overlay_for_one_more_frame() {
        let mut rt = Runtime::new(Config::default());
        rt.config.trail.hover_enabled = true;
        rt.overlay_repaint_hint = true;
        assert!(rt.take_overlay_repaint_hint(), "改完配置应请求补一帧");
        assert!(
            !rt.take_overlay_repaint_hint(),
            "请求是边沿触发：取过即无（不会反复踢帧）"
        );
        // 那一帧画完（`frame()` + `render()`，与 `paint()` 里的顺序一致）后要自动作废：
        // 定时器不该为一个已经画过的改动再踢一帧。
        rt.overlay_repaint_hint = true;
        rt.frame();
        rt.render();
        assert!(
            !rt.take_overlay_repaint_hint(),
            "本帧已按新配置画过 → 请求作废"
        );
    }

    /// ★ 滚轮回显门（恢复）：只在「击键回显开着 **且** 处于『全部』模式」
    /// 时才武装。四种组合全测——只测"开→开"的话，把门写成单看 `enabled` 也绿。
    /// （独立「鼠标按键」开关已删，show_mouse 由 display_mode 派生。）
    #[test]
    fn mouse_echo_gate_needs_both_the_feature_and_the_mouse_switch() {
        // 与缩放滚轮门禁争同一批全局静态量，串行（见 `INPUT_GATE_LOCK` 的说明）。
        let _guard = INPUT_GATE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let armed = crate::platform::input::mouse::mouse_echo_armed;
        let mut rt = Runtime::new(Config::default());
        rt.sync_input_gate();
        assert!(!armed(), "出厂（功能关）不应武装");

        // ① 功能开 + 「排除鼠标」模式 → 不武装。
        rt.config.key_display.enabled = true;
        rt.config.key_display.display_mode = "no_mouse".into();
        rt.sync_input_gate();
        assert!(!armed(), "排除鼠标模式不应武装");
        // ② 功能开 + 「全部」模式 → 武装。
        rt.config.key_display.display_mode = "all".into();
        rt.sync_input_gate();
        assert!(armed(), "功能开 + 全部模式 = 武装");
        // ③ 功能关（模式仍为 all）→ 不武装。
        rt.config.key_display.enabled = false;
        rt.sync_input_gate();
        assert!(!armed(), "功能关了就应 disarm（哪怕模式仍是全部）");
        // ④ 模式也切到排除鼠标 → 不武装。
        rt.config.key_display.display_mode = "no_mouse".into();
        rt.sync_input_gate();
        assert!(!armed(), "都关时不应武装");
    }

    /// ★ 鼠标低级钩子按需装卸：
    /// 期望态 = 四路鼠标消费者的并集。只钉「全关 → 不装」会漏掉另一端（门写死 false
    /// 也全绿），所以四路各开一次、再逐路关回去。
    #[test]
    fn mouse_hook_is_wanted_only_while_a_mouse_consumer_is_on() {
        let _guard = INPUT_GATE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let wanted = crate::platform::input::hook::mouse_hook_wanted;
        let mut cfg = Config::default();
        cfg.keyboard_pet.enabled = false; // 显式关掉桌宠类型，钉"全关"语义
        let mut rt = Runtime::new(cfg);
        rt.sync_input_gate();
        assert!(!wanted(), "出厂全关：不该让系统把每一次鼠标移动都派发进来");

        // ① 击键回显「全部」= 回显鼠标按键/滚轮 → 要装。
        rt.config.key_display.enabled = true;
        rt.config.key_display.display_mode = "all".into();
        rt.sync_input_gate();
        assert!(wanted(), "回显「全部」要吃鼠标 → 要装");
        // ② 改成「排除鼠标」→ 立刻还回去。
        rt.config.key_display.display_mode = "no_mouse".into();
        rt.sync_input_gate();
        assert!(!wanted(), "排除鼠标模式不该留着钩子");
        rt.config.key_display.enabled = false;

        // ③ 放大镜在屏（只有它在屏时滚轮缩放才武装）→ 要装。
        rt.config.magnifier_pip.enabled = true;
        rt.config.magnifier_pip.active = true;
        rt.sync_input_gate();
        assert!(wanted(), "放大镜在屏 → 滚轮缩放要吃鼠标");
        rt.config.magnifier_pip.active = false;
        rt.config.magnifier_pip.enabled = false;
        rt.sync_input_gate();
        assert!(!wanted(), "放大镜关掉 → 还回去");

        // ④ 虚拟键盘方案含鼠标键帽 → 要装（与「鼠标穿透」无关）。
        rt.config.virtual_keyboard.enabled = true;
        rt.config.virtual_keyboard.layout = "mouse_1".to_string();
        rt.frame(); // 让 vk 解析方案、刷新 wants_mouse
        rt.sync_input_gate();
        assert!(wanted(), "鼠标板要鼠标键帽高亮 → 要装");
        rt.config.virtual_keyboard.enabled = false;
        rt.frame();
        rt.sync_input_gate();
        assert!(!wanted(), "虚拟键盘关掉 → 还回去");
    }

    /// ★★ 虚拟键盘的鼠标门：**只看方案里有没有鼠标键帽，不看「鼠标穿透」**
    /// （修，用户报"WASD 板的左键/右键点了没反应"）。
    ///
    /// 旧判据把两件事焊在一起：`mouse_input_needed()` 只在 `enabled && !click_through`
    /// 时为虚拟键盘开门，于是**勾着穿透的方案**（WASD 板出厂即勾）鼠标事件被桥接线程
    /// 整条丢弃，鼠标键帽永远收不到 `MouseDown`。而"穿透"只决定点键帽注不注入按键，
    /// 与"键帽要不要亮"毫无关系 —— 这里把这条界线钉死。
    #[test]
    fn vk_mouse_gate_ignores_the_passthrough_flag() {
        let _guard = INPUT_GATE_LOCK.lock().unwrap_or_else(|e| e.into_inner());

        // ① 含鼠标键帽的方案：**即便勾着穿透**也要开门（穿透态才正是要亮键帽的场景）。
        let mut cfg = Config::default();
        cfg.virtual_keyboard.enabled = true;
        cfg.virtual_keyboard.layout = "mouse_1".to_string();
        cfg.virtual_keyboard.click_through = true;
        let mut rt = Runtime::new(cfg);
        rt.frame(); // 让 vk 解析方案、刷新 wants_mouse
        rt.sync_input_gate();
        assert!(
            VK_MOUSE_ARMED.load(Ordering::Relaxed),
            "鼠标板含鼠标键帽 ⇒ 必须收鼠标事件（穿透也不例外）"
        );
        // 同一套配置关掉穿透也要开门（两条路都要亮）。
        rt.config.virtual_keyboard.click_through = false;
        rt.sync_input_gate();
        assert!(VK_MOUSE_ARMED.load(Ordering::Relaxed));

        // ② 纯键盘方案：一个鼠标事件都不用付代价。
        rt.config.virtual_keyboard.layout = "ansi_104".to_string();
        rt.frame();
        rt.sync_input_gate();
        assert!(
            !VK_MOUSE_ARMED.load(Ordering::Relaxed),
            "ANSI 104 没有鼠标键帽，不该为它开门"
        );

        // ③ 功能关掉 → 关门。
        rt.config.virtual_keyboard.layout = "mouse_1".to_string();
        rt.frame();
        rt.config.virtual_keyboard.enabled = false;
        rt.sync_input_gate();
        assert!(
            !VK_MOUSE_ARMED.load(Ordering::Relaxed),
            "功能关了就该 disarm"
        );
    }

    /// ★ 方向指示器的 MouseMove 门与「鼠标穿透」无关。
    ///
    /// 圆点跟随最常用于直播时的纯展示板——那正是勾着穿透的场景；若跟着
    /// `MOUSE_INPUT_NEEDED` 一起关，MouseMove 在桥接线程被整条丢弃，`move_dir`
    /// 恒为零，用户看到的就是"圆点很好，但是它不动"。只在方案真的带指示器时
    /// 开这道高频门，避免纯键盘/无指示器鼠标板白付唤醒代价。
    #[test]
    fn vk_move_indicator_gate_ignores_passthrough() {
        let _guard = INPUT_GATE_LOCK.lock().unwrap_or_else(|e| e.into_inner());

        let mut cfg = Config::default();
        cfg.virtual_keyboard.enabled = true;
        cfg.virtual_keyboard.layout = "mouse_1".to_string();
        cfg.virtual_keyboard.click_through = true;
        let mut rt = Runtime::new(cfg);
        rt.frame();
        rt.sync_input_gate();
        assert!(
            VK_MOUSE_MOVE_ARMED.load(Ordering::Relaxed),
            "带方向指示器的方案即便勾着穿透，也要收 MouseMove"
        );

        // 关掉穿透同样开门。
        rt.config.virtual_keyboard.click_through = false;
        rt.sync_input_gate();
        assert!(VK_MOUSE_MOVE_ARMED.load(Ordering::Relaxed));

        // 纯键盘方案：没有指示器，不付高频唤醒代价。
        rt.config.virtual_keyboard.layout = "ansi_104".to_string();
        rt.frame();
        rt.sync_input_gate();
        assert!(
            !VK_MOUSE_MOVE_ARMED.load(Ordering::Relaxed),
            "ANSI 104 无方向指示器，不该开 MouseMove 门"
        );

        // 功能关闭 → 关门。
        rt.config.virtual_keyboard.layout = "mouse_1".to_string();
        rt.frame();
        rt.config.virtual_keyboard.enabled = false;
        rt.sync_input_gate();
        assert!(
            !VK_MOUSE_MOVE_ARMED.load(Ordering::Relaxed),
            "功能关了就该 disarm"
        );
    }

    #[test]
    fn composite_scripts_keep_overlay_awake() {
        // ★ 只开复合脚本（其它功能全关）时覆盖层同样不能 park：park 后 frame() 不跑、
        // `trail.tick()` 不消费采样、`draw` 不执行 →「勾了没反应」（用户报）。
        // 另一半在 `mouse_input_needed()`：门为 false 时桥接线程把 MouseMove 整条丢弃，
        // SampleQueue 收不到点——两条门都要认复合脚本（经 `trail_module_active`）。
        let mut rt = Runtime::new(Config::default());
        rt.config.lua_ext.composite_active = vec!["scripts/composite_demo".to_string()];
        assert!(rt.input_needs_frame(), "复合脚本运行中覆盖层不该休眠");
        assert!(
            rt.mouse_input_needed(),
            "复合脚本要吃鼠标采样（拖尾/点击反应）"
        );
    }

    #[test]
    fn pip_magnifier_keeps_overlay_awake() {
        let mut rt = Runtime::new(Config::default());
        rt.config.magnifier_pip.enabled = true;
        rt.config.magnifier_pip.active = true; // 两段语义：载入之外还要"激活"才在屏
                                               // 帧门：只开放大镜时覆盖层也不能休眠（park），否则 paint 不再触发、画面永不上屏。
        assert!(rt.input_needs_frame(), "放大镜开启时覆盖层不该休眠");

        // 刚开启、光标停在上一次呈现帧的位置（默认 (0,0)）→ 也必须出帧，
        // 否则首帧被 "live==last_presented" 判成 Idle，面板永不出现。
        rt.live_cursor = (0.0, 0.0);
        assert!(
            matches!(rt.frame_demand(), FrameDemand::Now),
            "放大镜刚开启应强制出首帧"
        );
        // 真正出一帧（抓一次画面）→ has_frame 置位。此后光标没动也不再是 Idle：
        // ★ 屏幕内容自己会变（点击冒出的弹出菜单、进度条、视频），静止期必须按
        // `LOOK_INTERVAL_MS` 定时唤醒重抓，否则"点出菜单面板不刷新、动一动才刷新"
        // （用户报告）。放大镜开着时的"休眠"是 30ms 的节拍出帧，
        // 不是 Idle 睡死。
        rt.render();
        assert_eq!(
            rt.frame_demand(),
            FrameDemand::After(crate::modules::magnifier::LOOK_INTERVAL_MS),
            "已出过帧且光标静止应进入定时重抓节拍（不许 Idle 睡死）"
        );
        // 光标移动 → 续帧（跟随鼠标刷新放大画面）。
        rt.live_cursor = (300.0, 200.0);
        assert!(
            matches!(rt.frame_demand(), FrameDemand::Now),
            "放大镜跟随光标应续帧"
        );
    }

    /// ★ 直播表面的出帧由**生产侧脏标记**驱动，而且两个表面**互斥**。
    ///
    /// 判据四格，缺一格就是回归：① 窗没开时压根不重算直播列表 ⇒ 不许置脏，键盘画在覆盖层
    /// 上；② 开着窗 ⇒ 每重算一次置一次脏，而覆盖层**不再画**键盘（用户口径「画面里只需要
    /// 出现一次」）；③ 消费侧 `replace(false)` 排空后不许自己复活——复活的写法
    /// 等价于"无条件持续重绘"，那正是已拆掉的做法（零输入窗口实测：静态键盘开着路由中位
    /// 单核 26%，关掉路由 0%）；④ 关掉窗 ⇒ 键盘搬回覆盖层，且不残留在直播侧。
    #[test]
    fn live_frame_pending_is_produced_by_the_live_route_only() {
        let mut rt = Runtime::new(Config::default());
        rt.config.virtual_keyboard.enabled = true;
        rt.frame(); // 让 vk 解析方案（否则 draw 没东西可画，判据会假绿）

        rt.render();
        assert!(
            !rt.live_frame_pending.get(),
            "窗没开：直播列表没重算过，不许置脏"
        );
        assert_eq!(rt.live_draw_list.len_all(), 0, "窗没开：直播侧零指令");
        assert!(rt.draw_list.len_all() > 0, "出厂形态：键盘画在覆盖层上");

        rt.config.live.mode = crate::core::config::LiveMode::Window;
        rt.render();
        assert!(rt.live_frame_pending.get(), "开窗后：重算过就必须置脏");
        assert!(
            rt.live_draw_list.len_all() > 0,
            "开窗后：键盘指令要进直播列表"
        );
        assert_eq!(
            rt.draw_list.len_all(),
            0,
            "★ 两个表面互斥：开着直播窗时覆盖层不该再画一遍键盘"
        );
        assert!(
            rt.live_frame_pending.replace(false),
            "消费侧第一次排空应取到脏"
        );
        assert!(
            !rt.live_frame_pending.replace(false),
            "排空后不许自己复活：复活 = 又变成无条件 30fps 重绘"
        );

        // 关掉窗：键盘搬回覆盖层，直播侧归零、也不再置脏。
        rt.config.live.mode = crate::core::config::LiveMode::Desktop;
        rt.render();
        assert!(!rt.live_frame_pending.get(), "关掉直播窗后不再置脏");
        assert_eq!(rt.live_draw_list.len_all(), 0, "关掉直播窗后直播侧归零");
        assert!(rt.draw_list.len_all() > 0, "关掉直播窗后键盘回到覆盖层");

        // 浏览器源走同一条路由：键盘不进桌面列表，直播列表照样有内容且置脏。
        rt.config.live.mode = crate::core::config::LiveMode::Browser;
        rt.render();
        assert!(rt.live_frame_pending.get(), "浏览器源开着：重算过必须置脏");
        assert!(
            rt.live_draw_list.len_all() > 0,
            "浏览器源开着：键盘进直播列表"
        );
        assert_eq!(
            rt.draw_list.len_all(),
            0,
            "★ 浏览器源开着：覆盖层不许再画一遍键盘（画面里只出现一次）"
        );
    }

    /// ★ 审查项 6：直播面开着、但键盘总开关关着时，仍要发布（空）直播帧。
    ///
    /// 旧代码把整段直播列表的生产包在 `keyboard_active()` 里：键盘一关，独立窗口 /
    /// 浏览器源就再收不到新帧，窗口停在最后一帧。桌面源的键盘绘制仍只在键盘可见时进行。
    #[test]
    fn live_surface_publishes_an_empty_frame_when_the_keyboard_is_off() {
        for mode in [
            crate::core::config::LiveMode::Window,
            crate::core::config::LiveMode::Browser,
        ] {
            let mut rt = Runtime::new(Config::default());
            rt.config.virtual_keyboard.enabled = false;
            rt.config.live.mode = mode;
            rt.render();
            assert!(
                rt.live_frame_pending.get(),
                "{mode:?} 直播面开着：键盘关也必须置脏发布（空）帧"
            );
            assert_eq!(
                rt.live_draw_list.len_all(),
                0,
                "{mode:?} 键盘总开关关着：直播列表不得含键盘指令"
            );
            assert_eq!(
                rt.draw_list.len_all(),
                0,
                "{mode:?} 直播面开着：覆盖层也不画键盘"
            );
        }

        // 桌面源没有直播面：键盘关着就不该置脏。
        let mut rt = Runtime::new(Config::default());
        rt.config.virtual_keyboard.enabled = false;
        rt.render();
        assert!(!rt.live_frame_pending.get(), "桌面源：没有直播面就不置脏");
    }

    /// ★ 回归：**没有输入**时虚拟键盘的高亮也必须自己消失。
    ///
    /// `vk.tick` 此前只写在 `frame()` 的输入队列循环里，而 `sweep` 是按**墙钟**清过期
    /// 高亮的 —— 没输入就永远不清；`next_change_ms` 报出的那个"到点"唤醒帧同样不推进，
    /// 于是收敛到 `Idle` 之后屏上键帽**永久亮着**（看着像键盘卡死了）。
    /// 之后键盘/鼠标松开即灭（走事件），只剩滚轮脉冲仍依赖 sweep 到期——
    /// 本回归改用滚轮验"无输入也会自己熄灭"。
    #[test]
    fn vk_glow_clears_without_input() {
        let mut cfg = Config::default();
        cfg.virtual_keyboard.enabled = true;
        let mut rt = Runtime::new(cfg);

        // 滚轮是脉冲事件（没有"抬起"），只能靠 sweep 在无输入时收走。
        rt.feed(InputEvent::MouseWheel {
            delta: 120,
            horizontal: false,
            x: 0,
            y: 0,
            time_ms: 0,
        });
        rt.frame();
        assert!(rt.vk.has_glow(), "滚轮脉冲之后，键帽应还在可见窗口内亮着");

        // 之后**一帧输入都不喂**：只有 `frame()` 自己在推进。
        std::thread::sleep(std::time::Duration::from_millis(
            (crate::modules::virtual_keyboard::MIN_VISIBLE_SEC * 1000.0) as u64 + 20,
        ));
        rt.frame();
        assert!(
            !rt.vk.has_glow(),
            "没有输入时高亮也必须被 sweep 清掉（此前会永久残留）"
        );
    }

    /// ★ 回归：**没有输入**时提示浮字也必须继续淡出。
    ///
    /// 与上一条同源：`drawing.tick` 此前只在输入队列循环里被调用，浮字的剩余时间在
    /// 无输入时**永不递减** ——「屏幕标注模式」/「已退出绘图」会一直挂在屏幕上，
    /// 同时还每 2 秒空转一帧。判据取"剩余时间变短"而不是"等它消失"：后者要真睡 2 秒，
    /// 而"推进了没有"这件事一小段睡眠就够分辨（旧代码下它**一点都没减**）。
    #[test]
    fn drawing_toast_advances_without_input() {
        let mut rt = drawing_only();
        rt.drawing.controller_mut().toggle(DrawMode::Screen, 0.0);
        let before = rt.drawing.next_change_ms().expect("刚进标注应有浮字在淡出");

        // 不喂任何输入，只让时间流逝一小段再出一帧。
        std::thread::sleep(std::time::Duration::from_millis(80));
        rt.frame();

        let after = rt.drawing.next_change_ms().expect("浮字还在淡出");
        assert!(
            after < before,
            "空帧也应推进浮字（此前完全不推进）：{before} → {after}"
        );
    }

    /// 只开键盘桌宠（其它模块全关）时帧门不能 Idle：
    /// 否则覆盖层永远不出帧，皮肤加载成功但屏上什么都没有（实测黑屏）。
    #[test]
    fn keyboard_pet_only_demands_a_frame_when_dirty() {
        use crate::runtime::tests_kit::dt_tick;

        let mut cfg = Config::default();
        cfg.virtual_keyboard.enabled = true;
        cfg.keyboard_pet.enabled = true;
        let mut rt = Runtime::new(cfg);
        rt.set_screen(ScreenRect::new(0, 0, 1920, 1080));

        assert!(
            rt.input_needs_frame(),
            "只开键盘桌宠时覆盖层不能被 park —— 否则连 paint 都没有"
        );
        // 首帧：皮肤尚未加载 → 无续帧需求，Idle 属于正常（还没东西可画）。
        // 但一旦载入成功（dirty=true），必须立刻出一帧。
        rt.keyboard_pet.mark_dirty_for_test();
        assert_eq!(
            rt.frame_demand(),
            FrameDemand::Now,
            "键盘桌宠皮肤载入后必须补一帧，否则屏上不出现"
        );
        // 边沿消费后，静止态回到 Idle（保持既有零功耗语义）。
        assert_eq!(rt.frame_demand(), FrameDemand::Idle);

        // 按住键期间需要轮询，松开那一下才有帧重画。
        let t = dt_tick(16.0);
        rt.keyboard_pet.tick(
            &t,
            &rt.config,
            &Some(crate::core::events::InputEvent::KeyDown {
                key: crate::core::events::KeyCode::Char('a'),
                mods: Default::default(),
                repeated: false,
                time_ms: 0,
            }),
        );
        assert_eq!(rt.frame_demand(), FrameDemand::Now);
        // 按住期间必须持续出帧（松开那一下要重画）。具体是 Now 还是 After(N) 取决于
        // 这期间光标有没有动（鼠标跟随分支会抢先返回 Now），故只断言"不是 Idle"。
        let d4 = rt.frame_demand();
        assert!(
            !matches!(d4, FrameDemand::Idle),
            "爪子按下期间必须持续出帧，才能画出抬起那一帧：{d4:?}"
        );
    }

    /// ★ 背压②③：队列容量上限 4096 与单帧移动预算 256。
    /// UI 线程被长时间挡住（模态/长帧）时移动事件不许无界堆积；恢复后也不许把
    /// 一帧卡死——余量摊到后续帧。键态事件永不因溢出被挤掉（丢一条按下就是
    /// "永远按着"的幽灵键）。
    #[test]
    fn input_backpressure_caps_queue_and_spends_moves_per_frame() {
        let mut rt = Runtime::new(Config::default());
        // 5000 条移动喂进 4096 上限的队列：溢出以"丢最旧 move"的方式腾位。
        for i in 0..5000 {
            rt.feed(mouse_move(i, i));
        }
        assert_eq!(rt.input_queue.len(), 4096, "移动风暴下队列必须停在容量上限");
        // 满队后键态事件照常入队：宁可暂时超限，不丢键态。
        rt.feed(mouse_down(0, 0));
        assert_eq!(rt.input_queue.len(), 4097, "键态事件不得被溢出策略挤掉");

        // 单帧预算：一帧只消费 256 条移动（键态不占预算），余量留给下一帧。
        rt.frame();
        assert!(
            !rt.input_queue.is_empty(),
            "256 预算消费不完积压，应留余量给后续帧"
        );
        // 连续出帧最终清空：不丢事件，只延后。
        for _ in 0..20 {
            if rt.input_queue.is_empty() {
                break;
            }
            rt.frame();
        }
        assert!(
            rt.input_queue.is_empty(),
            "预算应能在十几帧内清完积压（不丢事件）"
        );
    }

    /// ★ 覆盖层窗口按内容区域缩放（补丁 103）：**只有桌宠**在画时才缩窗。
    ///
    /// 这条判据漏一项 = 那项内容被缩到窗口之外、**直接看不见**（比多占内存严重
    /// 得多）。故逐项钉住：桌宠之外任何一个功能开着，窗口都必须保持整窗。
    #[test]
    fn overlay_shrinks_to_the_pet_only_when_nothing_else_draws() {
        /// 只开桌宠、其余全关的运行时。
        fn pet_only() -> Runtime {
            let mut cfg = Config::default();
            cfg.virtual_keyboard.enabled = true;
            cfg.keyboard_pet.enabled = true;
            cfg.key_display.enabled = false;
            cfg.drawing.enabled = false;
            cfg.trail.trail_enabled = false;
            let mut rt = Runtime::new(cfg);
            rt.set_screen(ScreenRect::new(0, 0, 1920, 1080));
            rt
        }

        let rt = pet_only();
        assert!(
            rt.overlay_content_is_pet_only(),
            "只开桌宠时应当允许把覆盖层缩到桌宠那块"
        );

        // ★ 逐项：桌宠之外每多一个功能，窗口就必须回到整窗。
        let mut cfg = Config::default();
        cfg.virtual_keyboard.enabled = true;
        cfg.keyboard_pet.enabled = true;
        cfg.key_display.enabled = false;
        cfg.drawing.enabled = false;
        cfg.trail.trail_enabled = false;

        cfg.key_display.enabled = true;
        let mut rt = Runtime::new(cfg.clone());
        rt.set_screen(ScreenRect::new(0, 0, 1920, 1080));
        assert!(
            !rt.overlay_content_is_pet_only(),
            "按键回显开着时不能缩窗——回显在屏幕中央，缩了就看不见"
        );

        cfg.key_display.enabled = false;
        cfg.keyboard_pet.enabled = false;
        let mut rt = Runtime::new(cfg.clone());
        rt.set_screen(ScreenRect::new(0, 0, 1920, 1080));
        assert!(
            !rt.overlay_content_is_pet_only(),
            "虚拟键盘类型下（无桌宠层）不能缩成桌宠窗"
        );

        cfg.keyboard_pet.enabled = true;
        cfg.drawing.enabled = true;
        let mut rt = Runtime::new(cfg.clone());
        rt.set_screen(ScreenRect::new(0, 0, 1920, 1080));
        assert!(
            !rt.overlay_content_is_pet_only(),
            "标注开着时不能缩窗"
        );

        cfg.drawing.enabled = false;
        cfg.trail.trail_enabled = true;
        let mut rt = Runtime::new(cfg);
        rt.set_screen(ScreenRect::new(0, 0, 1920, 1080));
        assert!(
            !rt.overlay_content_is_pet_only(),
            "鼠标特效开着时不能缩窗（聚光灯/拖尾都是整屏的）"
        );
    }

    /// ★ 非桌宠态 → 区域就是整块虚拟桌面（覆盖层保持整窗，一行都不缩）。
    #[test]
    fn overlay_region_is_the_whole_screen_when_other_features_draw() {
        let mut cfg = Config::default();
        cfg.keyboard_pet.enabled = true;
        cfg.key_display.enabled = true;
        let mut rt = Runtime::new(cfg);
        rt.set_screen(ScreenRect::new(0, 0, 1920, 1080));
        assert_eq!(
            rt.overlay_content_region(),
            ScreenRect::new(0, 0, 1920, 1080),
            "有别的功能在画时，区域必须是整块虚拟桌面"
        );
    }

    /// ★ Window / Browser 直播时键盘画在直播表面，覆盖层无可见内容，只留 1×1 帧引擎。
    ///
    /// 覆盖层仍要跑 `frame()/render()` 生成 live_draw_list；区域不能给 0×0（windui 只
    /// 接受正宽高），所以用屏幕原点 1×1。键盘不能按"桌宠内容"缩到 pet 包围盒。
    #[test]
    fn overlay_shrinks_to_tiny_when_only_live_frames_draw() {
        for mode in [
            crate::core::config::LiveMode::Window,
            crate::core::config::LiveMode::Browser,
        ] {
            let mut cfg = Config::default();
            cfg.virtual_keyboard.enabled = true;
            cfg.keyboard_pet.enabled = true;
            cfg.live.mode = mode;
            let mut rt = Runtime::new(cfg);
            rt.set_screen(ScreenRect::new(0, 0, 1920, 1080));
            assert_eq!(
                rt.overlay_content_region(),
                ScreenRect::new(0, 0, 1, 1),
                "{mode:?} 直播时覆盖层不应保留整屏"
            );
            assert!(
                !rt.overlay_content_is_pet_only(),
                "{mode:?} 直播时键盘不在覆盖层，不能按桌宠内容缩窗"
            );
        }
    }

    /// ★ 直播时鼠标特效必须仍在覆盖层整屏绘制（录屏里的鼠标互动不能丢）。
    ///
    /// 直播只搬走键盘；trail / hover / 点击特效仍画覆盖层。缩窗判据必须保留这层白名单。
    #[test]
    fn overlay_keeps_the_whole_screen_for_live_mouse_effects() {
        let mut cfg = Config::default();
        cfg.virtual_keyboard.enabled = true;
        cfg.keyboard_pet.enabled = true;
        cfg.live.mode = crate::core::config::LiveMode::Window;
        cfg.trail.trail_enabled = true;
        cfg.trail.hover_enabled = true;
        cfg.trail.hover_active = Some(vec!["solid".into()]);
        let mut rt = Runtime::new(cfg.clone());
        rt.set_screen(ScreenRect::new(0, 0, 1920, 1080));
        let tick = crate::core::tick::Tick {
            raw_ms: 16.0,
            smooth_ms: 16.0,
            dt_ms: 16.0,
            elapsed_ms: 16.0,
        };
        rt.trail.tick(&tick, &cfg, 1);
        assert_eq!(
            rt.overlay_content_region(),
            ScreenRect::new(0, 0, 1920, 1080),
            "直播 + 鼠标特效时覆盖层必须保持整屏，否则录屏里的鼠标特效会消失"
        );
    }

    /// ★ 直播 + 鼠标特效配置，但特效已经淡完（没有悬浮标/动画）时，覆盖层不该继续
    /// 占整屏后备缓冲：窗口/浏览器直播的帧引擎仍可缩成 1×1，鼠标一进来由输入门重新
    /// 武装并触发扩窗。
    #[test]
    fn overlay_shrinks_when_live_mouse_effects_are_idle() {
        for mode in [
            crate::core::config::LiveMode::Window,
            crate::core::config::LiveMode::Browser,
        ] {
            let mut cfg = Config::default();
            cfg.virtual_keyboard.enabled = true;
            cfg.keyboard_pet.enabled = true;
            cfg.live.mode = mode;
            cfg.trail.trail_enabled = true;
            let mut rt = Runtime::new(cfg.clone());
            rt.set_screen(ScreenRect::new(0, 0, 1920, 1080));
            let tick = crate::core::tick::Tick {
                raw_ms: 16.0,
                smooth_ms: 16.0,
                dt_ms: 16.0,
                elapsed_ms: 16.0,
            };
            rt.trail.tick(&tick, &cfg, 1);
            assert_eq!(
                rt.overlay_content_region(),
                ScreenRect::new(0, 0, 1, 1),
                "{mode:?} 直播时空闲鼠标特效不应继续占整屏覆盖层"
            );
            rt.keyboard_pet.mark_dirty_for_test();
            assert_eq!(
                rt.overlay_frame_demand(),
                FrameDemand::After(OVERLAY_LIVE_FRAME_MIN_MS),
                "{mode:?} 空闲鼠标特效下纯直播帧仍应走 30ms 节拍"
            );
        }
    }

    /// ★ 限速只落在「覆盖层只剩直播帧引擎」时：Window / Browser 的直播呈现已经按
    /// 33ms 对账消费，帧引擎没必要跟着动画 60fps 跑。
    #[test]
    fn live_only_overlay_frame_demand_is_capped_to_about_30fps() {
        for mode in [
            crate::core::config::LiveMode::Window,
            crate::core::config::LiveMode::Browser,
        ] {
            let mut cfg = Config::default();
            cfg.virtual_keyboard.enabled = true;
            cfg.keyboard_pet.enabled = true;
            cfg.live.mode = mode;
            let mut rt = Runtime::new(cfg);
            rt.set_screen(ScreenRect::new(0, 0, 1920, 1080));

            // mark_dirty 让基础帧门给出 Now；限速后必须变成 30ms 定时帧。
            rt.keyboard_pet.mark_dirty_for_test();
            assert_eq!(
                rt.overlay_frame_demand(),
                FrameDemand::After(OVERLAY_LIVE_FRAME_MIN_MS),
                "{mode:?} 直播时帧引擎应被压到约 30fps"
            );

            // 静止态保持 Idle，不能为了限速而永远排帧。
            assert_eq!(rt.overlay_frame_demand(), FrameDemand::Idle);
        }
    }

    #[test]
    fn overlay_frame_demand_is_untouched_on_desktop_or_with_overlay_visuals() {
        // 桌面模式：覆盖层就是呈现面，不能限速。
        let mut cfg = Config::default();
        cfg.virtual_keyboard.enabled = true;
        cfg.keyboard_pet.enabled = true;
        let mut rt = Runtime::new(cfg);
        rt.keyboard_pet.mark_dirty_for_test();
        assert_eq!(rt.overlay_frame_demand(), FrameDemand::Now);

        // 直播 + 鼠标特效：覆盖层仍有可见内容（要录进录屏），不能限速。
        let mut cfg = Config::default();
        cfg.virtual_keyboard.enabled = true;
        cfg.keyboard_pet.enabled = true;
        cfg.live.mode = crate::core::config::LiveMode::Window;
        cfg.trail.trail_enabled = true;
        cfg.trail.hover_enabled = true;
        cfg.trail.hover_active = Some(vec!["solid".into()]);
        let mut rt = Runtime::new(cfg.clone());
        rt.set_screen(ScreenRect::new(0, 0, 1920, 1080));
        let tick = crate::core::tick::Tick {
            raw_ms: 16.0,
            smooth_ms: 16.0,
            dt_ms: 16.0,
            elapsed_ms: 16.0,
        };
        rt.trail.tick(&tick, &cfg, 1);
        rt.keyboard_pet.mark_dirty_for_test();
        assert_eq!(rt.overlay_frame_demand(), FrameDemand::Now);
    }

    /// 浏览器源 + 鼠标特效 + 刚有输入：即使覆盖层整屏可见，续帧也应压到 30ms。
    /// Window 的对应路径由上一个测试锁定（必须保持 Now）。
    #[test]
    fn browser_live_overlay_with_effects_is_capped_while_input_recent() {
        let mut cfg = Config::default();
        cfg.virtual_keyboard.enabled = true;
        cfg.keyboard_pet.enabled = true;
        cfg.live.mode = crate::core::config::LiveMode::Browser;
        cfg.trail.trail_enabled = true;
        cfg.trail.hover_enabled = true;
        cfg.trail.hover_active = Some(vec!["solid".into()]);
        let mut rt = Runtime::new(cfg.clone());
        rt.set_screen(ScreenRect::new(0, 0, 1920, 1080));
        let tick = crate::core::tick::Tick {
            raw_ms: 16.0,
            smooth_ms: 16.0,
            dt_ms: 16.0,
            elapsed_ms: 16.0,
        };
        rt.trail.tick(&tick, &cfg, 1);
        rt.feed(crate::core::events::InputEvent::MouseMove {
            x: 10,
            y: 10,
            time_ms: 0,
        });
        rt.keyboard_pet.mark_dirty_for_test();
        assert!(
            !rt.input_is_idle_now(),
            "刚喂入鼠标输入应让浏览器活动帧上限生效"
        );
        assert_eq!(
            rt.overlay_frame_demand(),
            FrameDemand::After(OVERLAY_LIVE_FRAME_MIN_MS),
            "浏览器源活动鼠标特效应压到约 30fps，不能被覆盖层 60fps 拖回去"
        );
    }

    /// 浏览器活动输入窗里即使动画暂时归零，也不能把帧需求变成 Idle：输入桥接
    /// 对 MouseMove 静默入队，没有下一拍就永远消费不到后续输入。
    #[test]
    fn browser_recent_input_keeps_a_frame_poll_without_animations() {
        let mut cfg = Config::default();
        cfg.live.mode = crate::core::config::LiveMode::Browser;
        let mut rt = Runtime::new(cfg);
        rt.set_screen(ScreenRect::new(0, 0, 1920, 1080));
        assert_eq!(rt.overlay_frame_demand(), FrameDemand::Idle);

        rt.feed(crate::core::events::InputEvent::MouseMove {
            x: 10,
            y: 10,
            time_ms: 0,
        });
        assert!(!rt.input_is_idle_now());
        assert!(rt.input_wake_covered_by_trail_animation());
        assert_eq!(
            rt.overlay_frame_demand(),
            FrameDemand::After(OVERLAY_LIVE_FRAME_MIN_MS),
            "活动输入窗必须保留 30ms 轮询，不能依赖鼠标特效正在动画"
        );

        rt.last_input_at.set(Some(
            std::time::Instant::now()
                - std::time::Duration::from_millis(IDLE_INPUT_MS as u64 + 100),
        ));
        assert!(rt.input_is_idle_now());
        assert!(!rt.input_wake_covered_by_trail_animation());
        assert_eq!(
            rt.overlay_frame_demand(),
            FrameDemand::Idle,
            "空闲后必须释放即时唤醒并允许帧引擎停下"
        );
    }

    /// ★ 审查项 5：浏览器源活动输入窗里，**长定时**（提示浮字约 2s、倒计时、计时器）
    /// 也必须压到 30ms 下一拍。输入桥接对按键/点击/滚轮静默入队，只靠 ≤30ms 的那一拍
    /// 消费；原样保留 `After(2000)` 等于让这些输入等两秒才被处理。空闲后仍保长定时，
    /// 省电语义不变（`cap_live_only_frame_demand` 的契约）。
    #[test]
    fn browser_recent_input_caps_long_timers_to_the_poll_interval() {
        let mut cfg = Config::default();
        cfg.live.mode = crate::core::config::LiveMode::Browser;
        cfg.virtual_keyboard.enabled = false;
        cfg.keyboard_pet.enabled = false;
        cfg.key_display.enabled = false;
        let mut rt = Runtime::new(cfg);
        rt.set_screen(ScreenRect::new(0, 0, 1920, 1080));

        rt.action_notice("cap probe");
        rt.feed(crate::core::events::InputEvent::MouseMove {
            x: 10,
            y: 10,
            time_ms: 0,
        });
        assert!(!rt.input_is_idle_now(), "刚喂入输入：浏览器活动窗生效");
        assert_eq!(
            rt.frame_demand_inner(false),
            FrameDemand::After(2000),
            "前提：浮字约 2s 的长定时正是本节要压的对象"
        );
        assert_eq!(
            rt.overlay_frame_demand(),
            FrameDemand::After(OVERLAY_LIVE_FRAME_MIN_MS),
            "活动输入窗里长定时必须压到 30ms，否则静默入队的输入要等两秒"
        );

        // 输入空闲后不再是活动窗：同一长定时保持原时刻，不被压短。
        rt.last_input_at.set(Some(
            std::time::Instant::now()
                - std::time::Duration::from_millis(IDLE_INPUT_MS as u64 + 100),
        ));
        assert!(rt.input_is_idle_now());
        assert_eq!(
            rt.overlay_frame_demand(),
            FrameDemand::After(2000),
            "空闲后长定时保持原时刻（不得被 30ms 下限改短）"
        );
    }

    #[test]
    fn cap_live_only_frame_demand_keeps_longer_timers_and_idle() {
        assert_eq!(
            cap_live_only_frame_demand(FrameDemand::Now),
            FrameDemand::After(OVERLAY_LIVE_FRAME_MIN_MS)
        );
        assert_eq!(
            cap_live_only_frame_demand(FrameDemand::After(16)),
            FrameDemand::After(OVERLAY_LIVE_FRAME_MIN_MS)
        );
        assert_eq!(
            cap_live_only_frame_demand(FrameDemand::After(500)),
            FrameDemand::After(500)
        );
        assert_eq!(
            cap_live_only_frame_demand(FrameDemand::Idle),
            FrameDemand::Idle
        );
    }

    /// 空闲限速的纯函数判据：只抬 `<32ms` 的 `After`；`Now` / `Idle` / ≥32ms 与
    /// 有输入（不空闲）时都原样返回。
    #[test]
    fn cap_idle_animation_demand_only_lifts_short_after_when_idle() {
        // 空闲：16ms 级连续补帧 → 32ms；边界 0/1/31 都按 `<32` 抬，32 与 50 不动。
        for ms in [0, 1, 16, 31] {
            assert_eq!(
                cap_idle_animation_demand(FrameDemand::After(ms), true),
                FrameDemand::After(IDLE_ANIMATION_CAP_MS),
                "空闲时 After({ms}) 必须抬到 32ms"
            );
        }
        assert_eq!(
            cap_idle_animation_demand(FrameDemand::After(32), true),
            FrameDemand::After(32)
        );
        assert_eq!(
            cap_idle_animation_demand(FrameDemand::After(50), true),
            FrameDemand::After(50),
            "After(50) 等已低于 30fps 的定时不得被改"
        );
        assert_eq!(
            cap_idle_animation_demand(FrameDemand::Now, true),
            FrameDemand::Now
        );
        assert_eq!(
            cap_idle_animation_demand(FrameDemand::Idle, true),
            FrameDemand::Idle
        );

        // 有输入（不空闲）：不降帧，原样保留（含 16ms 与边界 After(0)）。
        for demand in [
            FrameDemand::Now,
            FrameDemand::After(0),
            FrameDemand::After(16),
            FrameDemand::After(32),
            FrameDemand::After(50),
            FrameDemand::Idle,
        ] {
            assert_eq!(cap_idle_animation_demand(demand, false), demand);
        }
    }

    /// 500ms 空闲判据：满 500ms 即恢复限帧；`now` 注入，测试不 sleep。
    #[test]
    fn input_is_idle_uses_500ms_window_with_injected_clock() {
        let now = std::time::Instant::now();
        assert!(input_is_idle(None, now), "启动后尚无输入视为空闲");
        assert!(!input_is_idle(Some(now), now), "刚有输入不降帧");
        assert!(
            !input_is_idle(Some(now - std::time::Duration::from_millis(499)), now),
            "499ms 仍在 500ms 窗口内，不得降帧"
        );
        assert!(
            input_is_idle(Some(now - std::time::Duration::from_millis(500)), now),
            "满 500ms 即恢复空闲限帧"
        );
        assert!(input_is_idle(
            Some(now - std::time::Duration::from_millis(501)),
            now
        ));
    }

    /// 端到端：`feed` 记录输入时刻；最近 500ms 内有输入时保持原始短动画需求，
    /// 输入过去 ≥500ms 后同一需求被空闲限速抬到 32ms。用 action_notify 浮字推进到
    /// 只剩几毫秒制造确定的 `After(<32)`，不依赖桌宠皮肤资产、不用真实 sleep。
    #[test]
    fn frame_demand_caps_short_animation_only_after_input_goes_idle() {
        let mut cfg = Config::default();
        cfg.virtual_keyboard.enabled = false;
        cfg.keyboard_pet.enabled = false;
        cfg.key_display.enabled = false;
        let mut rt = Runtime::new(cfg);
        rt.action_notice("idle-cap probe");
        // 46 帧 × 真实帧间隔 43ms = 1978ms，把 2s 浮字耗到剩 ~22ms（<32ms）。
        for _ in 0..46 {
            rt.clock.rewind_for_test(43);
            rt.frame();
        }
        let remain = rt.action_notify.remain_ms().expect("浮字应仍有剩余");
        assert!(
            (1..IDLE_ANIMATION_CAP_MS).contains(&remain),
            "测试构造的短动画需求应落在 1..32ms，实际 {remain}ms"
        );
        // 未限速的原始合并结果确实是短动画需求；空闲限速在 `frame_demand` 里抬到 32ms。
        assert_eq!(rt.frame_demand_inner(false), FrameDemand::After(remain));
        assert_eq!(rt.last_input_at.get(), None, "启动后尚未收到输入");

        // 空闲（从未有输入）：16ms 级连续动画需求 → 抬到 32ms。
        assert_eq!(
            rt.frame_demand(),
            FrameDemand::After(IDLE_ANIMATION_CAP_MS),
            "空闲时 <32ms 的连续动画必须降到约 30fps"
        );

        // 任意输入都会解除限帧 500ms：feed 入口记录时间，短动画保持原需求。
        rt.feed(crate::core::events::InputEvent::KeyDown {
            key: crate::core::events::KeyCode::Char('x'),
            mods: Default::default(),
            repeated: false,
            time_ms: 0,
        });
        let fed_at = rt.last_input_at.get().expect("feed 必须记录输入时刻");
        assert!(fed_at <= std::time::Instant::now());
        assert_eq!(
            rt.frame_demand(),
            FrameDemand::After(remain),
            "刚有输入时不得降帧，保持原始短间隔需求"
        );
        // 用过去的时间戳模拟「输入已过去 >500ms」，不真实 sleep。
        rt.last_input_at.set(Some(
            std::time::Instant::now() - std::time::Duration::from_millis(600),
        ));
        assert_eq!(
            rt.frame_demand(),
            FrameDemand::After(IDLE_ANIMATION_CAP_MS),
            "输入超过 500ms 后同一需求恢复空闲限帧"
        );
    }

    /// 空闲限速只作用在最终合并结果上：放大镜静止重抓的
    /// `After(LOOK_INTERVAL_MS=30)` 是定时轮询而不是连续动画，空闲时不被抬成
    /// 32ms（既有 `LOOK_INTERVAL_MS` 契约不变）；有输入时也仍是同一节拍。
    #[test]
    fn idle_cap_does_not_touch_magnifier_poll_early_return() {
        let mut rt = Runtime::new(Config::default());
        rt.config.magnifier_pip.enabled = true;
        rt.config.magnifier_pip.active = true;
        rt.render();
        assert_eq!(rt.last_input_at.get(), None, "空闲（尚无输入）");
        assert_eq!(
            rt.frame_demand(),
            FrameDemand::After(crate::modules::magnifier::LOOK_INTERVAL_MS),
            "放大镜静止重抓的 30ms 轮询不在空闲限速范围"
        );
        rt.feed(crate::core::events::InputEvent::MouseMove {
            x: 1,
            y: 1,
            time_ms: 0,
        });
        assert_eq!(
            rt.frame_demand(),
            FrameDemand::After(crate::modules::magnifier::LOOK_INTERVAL_MS),
            "有输入时放大镜轮询节拍也不变"
        );
    }

    /// 纯直播帧的 30ms 下限不被空闲动画的 32ms 抬升改掉：
    /// Window / Browser 直播且覆盖层无可见内容时，覆盖层续帧取未限速的原始需求
    /// 再套既有 30ms 下限（After(16) → After(30)）；桌面路径才把 After(16) 抬到 32。
    #[test]
    fn overlay_frame_demand_keeps_live_only_30ms_floor_while_idle() {
        // 纯函数层：同一份 16ms 原始需求，两种出口分别是 30（直播）与 32（桌面空闲）。
        assert_eq!(
            cap_live_only_frame_demand(FrameDemand::After(16)),
            FrameDemand::After(OVERLAY_LIVE_FRAME_MIN_MS)
        );
        assert_eq!(
            cap_idle_animation_demand(FrameDemand::After(16), true),
            FrameDemand::After(IDLE_ANIMATION_CAP_MS)
        );

        for mode in [
            crate::core::config::LiveMode::Window,
            crate::core::config::LiveMode::Browser,
        ] {
            let mut cfg = Config::default();
            cfg.virtual_keyboard.enabled = true;
            cfg.keyboard_pet.enabled = true;
            cfg.live.mode = mode;
            let mut rt = Runtime::new(cfg);
            rt.set_screen(ScreenRect::new(0, 0, 1920, 1080));
            assert!(rt.overlay_content_is_live_frames_only());
            assert_eq!(rt.last_input_at.get(), None);

            // 实际入口：空闲态下直播帧引擎仍按 30ms 节拍（Now → 30ms，不经 32ms）。
            rt.keyboard_pet.mark_dirty_for_test();
            assert_eq!(
                rt.overlay_frame_demand(),
                FrameDemand::After(OVERLAY_LIVE_FRAME_MIN_MS),
                "{mode:?} 纯直播帧的 30ms 下限必须保持不变"
            );
        }
    }

    #[test]
    fn overlay_effect_region_clips_to_screen_and_margin() {
        let screen = ScreenRect::new(100, 200, 1920, 1080);
        assert_eq!(
            overlay_effect_region_from_bounds(Rect::new(100.0, 200.0, 50.0, 50.0), screen, 8.0),
            Some(ScreenRect::new(100, 200, 58, 58))
        );
        assert_eq!(
            overlay_effect_region_from_bounds(Rect::new(500.0, 600.0, 50.0, 60.0), screen, 8.0),
            Some(ScreenRect::new(492, 592, 66, 76))
        );
        assert_eq!(
            overlay_effect_region_from_bounds(Rect::new(-500.0, -500.0, 10.0, 10.0), screen, 8.0),
            None
        );
        assert_eq!(
            overlay_effect_region_from_bounds(Rect::new(500.0, 600.0, -50.0, 60.0), screen, 8.0),
            Some(ScreenRect::new(442, 592, 66, 76))
        );
    }

    /// 全屏放大已显示且覆盖层无可见内容时跳过软栅格，直播呈现面仍须发布空帧。
    #[test]
    fn fullscreen_soft_raster_skip_still_publishes_empty_live_frame() {
        for mode in [
            crate::core::config::LiveMode::Window,
            crate::core::config::LiveMode::Browser,
        ] {
            let mut cfg = Config::default();
            cfg.virtual_keyboard.enabled = false;
            cfg.keyboard_pet.enabled = false;
            cfg.key_display.enabled = false;
            cfg.drawing.enabled = false;
            cfg.trail.trail_enabled = false;
            cfg.magnifier_fullscreen.enabled = true;
            cfg.magnifier_fullscreen.active = true;
            cfg.live.mode = mode;
            let mut rt = Runtime::new(cfg);
            // is_shown() 依赖真实 Win32 窗；这里构造与 render() 提前返回分支等价的
            // 配置前提，直接验证该分支调用的直播置脏逻辑。
            assert!(rt.config.fullscreen_running());
            assert!(!rt.overlay_has_content_under_fullscreen());
            rt.render();
            // 模拟 render() 走全屏提前返回分支：下方正常置脏语句未执行。
            rt.live_frame_pending.set(false);
            assert_eq!(rt.live_draw_list.len_all(), 0, "直播列表应为空帧");
            rt.mark_live_frame_pending_for_skip();
            assert!(
                rt.live_frame_pending.get(),
                "{mode:?} 全屏跳过软栅格时仍须置直播帧脏标记"
            );
        }
        // 桌面源没有直播呈现面，不应置脏。
        let mut cfg = Config::default();
        cfg.virtual_keyboard.enabled = false;
        cfg.live.mode = crate::core::config::LiveMode::Desktop;
        let rt = Runtime::new(cfg);
        rt.mark_live_frame_pending_for_skip();
        assert!(!rt.live_frame_pending.get());
    }
}
