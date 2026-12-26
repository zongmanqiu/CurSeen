//! 录制：MP4 / GIF 的起停，以及录制倒计时横幅。
//!
//! 采集与编码在 `platform::recorder`；这里只管 Runtime 侧的开关与用户反馈。

use super::*;

use std::sync::Mutex;

/// 录制开始前的倒计时时长（毫秒）。用户口径：屏幕中央「即将开始 3/2/1」。
pub(crate) const REC_COUNTDOWN_MS: f32 = 3000.0;

/// 倒计时显示数字：还剩几个整秒（向上取整，3000..=2001 显示 3）。
pub(crate) fn rec_countdown_seconds(remain_ms: f32) -> u32 {
    ((remain_ms / 1000.0).ceil().max(1.0)) as u32
}

/// 心跳停摆多久就**主动结束**这次录制（毫秒）。
///
/// ★ 现场：录制线程楔在某个 OS 调用里，不报错、不写帧、连停止位都唤不醒，
/// 界面却一直显示"在录"，用户干等 13 分钟才察觉，最后产物还缺 `moov`。这里把
/// "永远在录、永远没结果"变成"一分钟内给出结论"。
///
/// 60 秒足够宽松：正常一帧 33ms，连掉 1800 帧只可能是真死。判定在
/// `Runtime::frame()`：采集心跳与编码线程写入帧数两条里程表取 max。
pub(crate) const REC_STALL_GIVEUP_MS: u64 = 60_000;

/// 距下一次倒计时数字跳变的毫秒数（1 表示已经该跳了，交给 `frame_demand` 归到 Now）。
pub(crate) fn rec_countdown_next_change_ms(remain_ms: f32) -> u32 {
    let secs = rec_countdown_seconds(remain_ms) as f32;
    let next = remain_ms - (secs - 1.0) * 1000.0;
    (next.ceil().max(1.0)) as u32
}

/// 一次**后台收尾**的结论（收尾线程 → UI 帧，经 [`REC_FINISH_NOTICES`] 槽位中转）。
pub(crate) struct RecFinishNotice {
    pub path: std::path::PathBuf,
    pub kind: RecKind,
    /// 建编码器时的硬件策略结论（`hardware_allowed` 的快照；GIF 恒 `None`）。
    pub hardware: Option<bool>,
    pub outcome: crate::platform::recorder::FinishOutcome,
}

/// 收尾结论槽位：收尾线程 push，UI 帧循环取走（与 `take_rec_toast` 同一套模式——
/// 后台线程碰不到 `Rc<RefCell<Runtime>>`，只能经全局槽位回传）。
static REC_FINISH_NOTICES: Mutex<Vec<RecFinishNotice>> = Mutex::new(Vec::new());

pub(crate) fn push_rec_finish_notice(n: RecFinishNotice) {
    if let Ok(mut v) = REC_FINISH_NOTICES.lock() {
        v.push(n);
    }
}

/// 取走全部已完成的录制收尾结论（取过即无）。
pub fn take_finished_recordings() -> Vec<RecFinishNotice> {
    REC_FINISH_NOTICES
        .lock()
        .map(|mut v| std::mem::take(&mut *v))
        .unwrap_or_default()
}

/// 纯录音的收尾结论槽位（#3）：与 [`REC_FINISH_NOTICES`] 同一套模式——
/// 收尾线程碰不到 `Rc<RefCell<Runtime>>`，只能经全局槽位回传，UI 帧循环取走。
static AUDIO_FINISH_NOTICES: Mutex<Vec<(std::path::PathBuf, Result<(), String>)>> =
    Mutex::new(Vec::new());

fn push_audio_finish_notice(path: std::path::PathBuf, res: Result<(), String>) {
    if let Ok(mut v) = AUDIO_FINISH_NOTICES.lock() {
        v.push((path, res));
    }
}

/// 取走全部已完成的录音收尾结论（取过即无）。
fn take_audio_finishes() -> Vec<(std::path::PathBuf, Result<(), String>)> {
    AUDIO_FINISH_NOTICES
        .lock()
        .map(|mut v| std::mem::take(&mut *v))
        .unwrap_or_default()
}

/// 录音产物路径：`temp/record/audio/CurSeen_<本地时间戳>.m4a`（封装只有 m4a 一档）。
/// `audio/` 子目录刻意与 mp4 分开：裁剪窗的"打开"默认目录互不污染（同 `paths` 模块口径）。
fn audio_output_path() -> std::path::PathBuf {
    crate::core::paths::module_temp_dir(crate::core::paths::MODULE_RECORD)
        .join("audio")
        .join(format!(
            "CurSeen_{}.m4a",
            crate::runtime::snap_flow::timestamp(),
        ))
}

/// 画录制倒计时横幅——**全功能唯一入口**（用户拍板）：录屏 / GIF / 录音、
/// 以后任何需要倒计时提示的新功能，一律调这一个函数、同一句文案「即将开始 N」。
/// 历史教训：文案里带功能名（「即将录制 GIF」/「即将录音」）让每加一个功能就多一种
/// 文案，用户报过“完全不同的录制提示”。统一后天然不可能再分叉；要区分“在录什么”
/// 是状态灯（托盘红点）与产物后缀的事，不是提示横幅的事。
///
/// ★ 开关：`general.show_countdown`（出厂开）——不勾时照常 3 秒等待与可取消，只是
/// 不在桌面画横幅（调用方在 `frame.rs` 拦，本函数不读配置）。
///
/// ★ 改走 [`DrawList::draw_centered_banner`] —— 与屏幕标注的提示浮字
/// （`modules::drawing::notify`）、计时器**同一个底层函数**，底框/内边距/圆角/垂直居中
/// 全库一致（用户口径："这些提示在底层上应该是使用相同的函数，这样才方便管理"）。
pub(crate) fn draw_countdown_banner(list: &mut DrawList, screen: ScreenRect, remain_ms: f32) {
    pub(crate) const FONT_PT: f32 = 40.0;
    let secs = rec_countdown_seconds(remain_ms);
    // 内边距沿用原值 32×20（字号 40 比提示浮字的 28 大，留白也相应更宽）；
    // 圆角按字号插值取 12（提示浮字 28pt→8、计时器 72pt→16）。
    list.draw_centered_banner(
        screen,
        &format!("即将开始 {secs}"),
        FONT_PT,
        32.0,
        20.0,
        Argb::new(180, 0x20, 0x20, 0x20),
        Argb::new(255, 0xFF, 0xFF, 0xFF),
        12.0,
    );
}

impl Runtime {
    /// 取一次「录制成功，请在桌面右下角展示提示窗」的请求（边沿触发，取过即无）。
    ///
    /// 覆盖层在 UI 线程消费（通道回调 + 250ms 兜底），打开一个带「打开文件夹」
    /// 按钮的提示窗；窗体由用户手动关闭，不自动消失。
    pub fn take_rec_toast(&mut self) -> Option<std::path::PathBuf> {
        self.rec_toast.take()
    }

    /// 登记一次录制产物：桌面提示窗 +（GIF 时）记住路径供裁剪。
    ///
    /// 两件事都只在**产物真的存在**时做（`finish()` 的两种成功结局都会调到这里：
    /// 干净收尾、以及"中途失败但前段仍可播放"）。所以「裁剪」不会指着一个 0 字节文件。
    pub(crate) fn note_recording_output(&mut self, path: std::path::PathBuf, kind: RecKind) {
        match kind {
            RecKind::Gif => self.last_gif = Some(path.clone()),
            RecKind::Mp4 => self.last_mp4 = Some(path.clone()),
        }
        self.rec_toast = Some(path);
    }

    /// 最近一次成功落盘的 GIF（裁剪入口的输入）。`None` = 还没录过。
    pub fn last_gif(&self) -> Option<std::path::PathBuf> {
        self.last_gif.clone()
    }

    /// 最近一次成功落盘的 MP4（时间裁剪入口的输入）。`None` = 还没录过。
    pub fn last_mp4(&self) -> Option<std::path::PathBuf> {
        self.last_mp4.clone()
    }

    /// 录音一键开关（#3；用户口径：提示与录屏统一——同一只倒计时钟、
    /// 同一张居中横幅「即将开始 N」（全功能唯一横幅），归零才开录；再按 = 取消倒计时 /
    /// 停止录音）。音源/降噪沿用 `record.record_mic / record_speaker / mic_denoise`。
    pub(crate) fn toggle_audio_recording(&mut self) {
        if let Some(rec) = self.audio_rec.take() {
            let path = self.audio_rec_path.take().unwrap_or_default();
            // 托盘红点随停止立刻回常态，但只表达"没有任何录制在跑"：视频与录音是两条
            // 独立状态机，可能同时在跑（红点只有一颗，归"任一在录"管）。
            if self.recorder.is_none() {
                crate::app::tray::set_tray_recording(false);
            }
            self.action_notify.show("已停止录音，正在保存…");
            rec.finish_detached(std::time::Duration::from_secs(20), move |res| {
                push_audio_finish_notice(path, res);
            });
            return;
        }
        if self.rec_countdown_ms.take().is_some() {
            if self.audio_pending {
                // 录音倒计时中再按 = 取消。
                self.rec_pending = None;
                self.pending_crop = None;
                self.audio_pending = false;
                log::info!("录音倒计时已取消");
                return;
            }
            // ★ 视频倒计时中按录音键 = **换过去**（与录屏"换格式"同语义
            // 揪出：旧实现一律取消并 return，注释却写"换过去"，两相矛盾）：取消视频
            // 倒计时后落到下方上膛录音，用户一次按键完成换道。
            self.rec_pending = None;
            self.pending_crop = None;
        }
        let opts = crate::platform::audio_record::AudioRecOptions {
            path: audio_output_path(),
            mic: self.config.record.mic_source().map(str::to_string),
            speaker: self.config.record.speaker_source().map(str::to_string),
            mic_denoise: self.config.record.mic_denoise.clone(),
        };
        self.audio_rec_opts = Some(opts);
        self.audio_pending = true;
        self.arm_countdown(REC_COUNTDOWN_MS);
        log::info!("录音倒计时开始（{} ms）", REC_COUNTDOWN_MS as u32);
    }

    /// 倒计时上膛唯一入口：记锚点与总时长，remain 由帧循环按真实
    /// 流逝时间重算 —— 见 `rec_countdown_anchor` 字段注释（park 唤醒帧不再吞倒计时）。
    pub(crate) fn arm_countdown(&mut self, total_ms: f32) {
        self.rec_countdown_ms = Some(total_ms);
        self.rec_countdown_anchor = std::time::Instant::now();
        self.rec_countdown_total_ms = total_ms;
    }

    /// 倒计时归零后真正开录音（frame 帧循环触发；`toggle_audio_recording` 只上膛）。
    pub(crate) fn start_audio_recording_now(&mut self) {
        let Some(opts) = self.audio_rec_opts.take() else {
            return;
        };
        let path = opts.path.clone();
        match crate::platform::audio_record::AudioRecorder::start(opts) {
            Ok(rec) => {
                self.audio_rec = Some(rec);
                self.audio_rec_path = Some(path);
                crate::app::tray::set_tray_recording(true);
                // ★ 与录屏开录同口径（清理）：不加浮字——托盘红点就是
                // "正在录"的常驻状态灯，屏幕上不再多冒一句与录屏不一样的提示。
                log::info!("开始录音");
            }
            Err(e) => {
                log::warn!("录音启动失败: {e}");
                self.action_notify.show(&format!("录音启动失败：{e}"));
            }
        }
    }

    /// 录制中按下**另一把键**时的动作：停掉当前这段，收尾完成后自动开新格式。
    ///
    /// 桌面复制同时只容一份（DXGI `DuplicateOutput` 的限制，见 `platform::recorder`），所以
    /// "两路同时录"做不到，只能串行切换。用户按一次键就完成"换格式"，不用按第二遍。
    pub(crate) fn switch_recording_to(
        &mut self,
        kind: RecKind,
        crop: Option<crate::core::geometry::ScreenRect>,
    ) {
        log::info!("录制中切换到 {kind:?}：先停当前这段，收尾后接着开");
        self.stop_recording_now();
        self.rec_after_finish = Some(kind);
        self.rec_after_finish_crop = crop;
    }

    /// 录制快捷键的**一键开关**：一次按下对应「开始 / 取消倒计时 / 停止 / 换格式」四态之一。
    ///
    /// ★ `kind` 只在"从空闲进入倒计时"时被记住（写进 `rec_pending` —— 它是"归零后录 MP4
    /// 还是 GIF"的唯一来源）。
    ///
    /// ★★ 录制中按下**另一把键 = 换格式**：停当前段，收尾后自动开新格式。
    /// 桌面复制每输出只容一份，不能并行录制；一段流已按 H.264 或 GIF 写下去，
    /// 也无法中途改封装器。
    pub(crate) fn toggle_recording(
        &mut self,
        kind: RecKind,
        crop: Option<crate::core::geometry::ScreenRect>,
    ) {
        // ★★ 上一段楔住了：录制线程还占着桌面复制（进程级单例），此时开新的一段
        // 必失败。与其让用户得到一次"建立桌面复制失败"的天书，不如当场说清楚。
        if self.rec_wedged {
            self.rec_pending = None;
            self.pending_crop = None;
            log::warn!("录制不可用：上一次录制的线程仍未退出（楔住），需重启软件");
            self.action_notify.show("录制暂不可用，请重启软件后重试");
            return;
        }
        if self.rec_countdown_ms.take().is_some() {
            // 倒计时中 = 取消（原「停止快捷键」在倒计时里的行为，随快捷键合并搬到这里）。
            // ★ 录音与视频共用这只钟（#3）：取消视频倒计时时把音频待录标记一并清掉。
            self.rec_pending = None;
            self.pending_crop = None;
            self.audio_pending = false;
            log::info!("录制倒计时已取消");
        } else if self.recorder.is_some() {
            // 正在录：同格式 = 停止，异格式 = 换过去。
            if self.recorder.as_ref().map(|r| r.kind()) == Some(kind) {
                self.stop_recording_now();
            } else {
                self.switch_recording_to(kind, crop);
            }
        } else if self.rec_finishing {
            // ★ 上一次录制还在收尾（线程可能楔住了，见字段注释）：这会儿直接开新的一段
            // 只会撞上"桌面复制建不起来"。**不拒绝**——登记成待办，收尾完成后接着开。
            if self.rec_after_finish.is_none() {
                self.rec_after_finish = Some(kind);
                self.rec_after_finish_crop = crop;
                log::info!("上一次录制仍在收尾，{kind:?} 已排队等它结束");
                self.action_notify.show("正在结束上一次录制，随后开始…");
            } else {
                log::warn!("上一次录制仍在收尾且已有待办，忽略本次开始请求");
            }
        } else {
            self.rec_pending = Some(kind);
            self.pending_crop = crop;
            self.arm_countdown(REC_COUNTDOWN_MS);
            log::info!(
                "{}录制倒计时开始（{} ms）",
                match kind {
                    RecKind::Mp4 => "",
                    RecKind::Gif => "GIF ",
                },
                REC_COUNTDOWN_MS as u32
            );
        }
    }

    /// 这条输入事件是否是截图（三键）/ 录制 / GIF / 裁剪快捷键（覆盖层据此决定是否在 park 态被唤醒）。
    ///
    /// ★★ 截图那两把键要按 **"键或它的 Ctrl 变体"** 判（见 [`hk_matches_or_ctrl`]）。
    /// 漏掉 Ctrl 变体的症状与下面几条历史 bug 一模一样，而且更隐蔽：覆盖层 park 期间
    /// （用户什么都没开、屏幕上空转）Ctrl+Alt+S 只会进输入队列，**没有人推进帧** ——
    /// `frame()` 不跑就没人去做快捷键匹配，表现为"按住 Ctrl 截图毫无反应，松开 Ctrl 再按就好"
    /// （普通 Alt+S 命中前一条、照常能唤醒，于是看起来像"Ctrl 那一支坏了"）。
    pub fn action_hotkey_wakes(&self, ev: &InputEvent) -> bool {
        let InputEvent::KeyDown { key, mods, .. } = *ev else {
            return false;
        };
        let s = &self.config.screenshot;
        hk_matches_or_ctrl(&s.hotkey, key, mods)
            || hk_matches_or_ctrl(&s.hotkey_pin, key, mods)
            || (!s.hotkey_pin_clipboard.is_empty()
                && hk_matches(&s.hotkey_pin_clipboard, key, mods))
            // ★ 长截图快捷键同理：一键开关，park 态下它是唯一入口，
            // 漏在这里 = "空闲时按长截图键毫无反应"。
            || (!self.config.screenshot.hotkey_scroll.is_empty()
                && hk_matches(&self.config.screenshot.hotkey_scroll, key, mods))
            // ★ 宽截图快捷键同理：与长截图同一套会话，park 态唯一入口。
            || (!self.config.screenshot.hotkey_scroll_wide.is_empty()
                && hk_matches(&self.config.screenshot.hotkey_scroll_wide, key, mods))
            // ★ 长截图进行中的 Esc = 取消：会话虽让覆盖层不 park（input_needs_frame 含
            // 会话），但"按键是否踢帧"的判定在通道回调里走的就是本函数——不登记的键
            // 在 park 判定与踢帧之间有一个 250ms 的空档会丢。登记后任何时刻的 Esc 都
            // 能到达 `handle_action_key` 的取消分支。
            || ((self.scroll.is_some() || self.scroll_ready.is_some())
                && key == KeyCode::Esc
                && !(mods.ctrl || mods.alt || mods.shift || mods.win))
            // ★ 录制两把键都是一键开关（开始与停止是同一个键，见 `toggle_recording`）。
            //
            // ★★ 从这里往下**一律写完整路径**（不取 `let r = &self.config.record` 别名）：
            // `every_action_hotkey_is_registered_as_a_waker` 这道结构门禁是拿
            // `self.config.<路径>` 这条**文本**去 `input.rs` 里对账的，别名会让两边
            // 的字符串对不上、门禁退化成假红。
            || (!self.config.record.hotkey.is_empty()
                && hk_matches(&self.config.record.hotkey, key, mods))
            // ★ 选区录屏快捷键同理：park 期间（没在录、屏幕上什么都没发生）它是唯一的入口，
            // 漏在这里 = "空闲时按选区录屏毫无反应"。
            || (!self.config.record.region_hotkey.is_empty()
                && hk_matches(&self.config.record.region_hotkey, key, mods))
            // ★ MP4 时间裁剪快捷键同理：park 期间它是唯一入口，漏了 = "空闲时按了没反应"。
            || (!self.config.record.trim_hotkey.is_empty()
                && hk_matches(&self.config.record.trim_hotkey, key, mods))
            // ★ 纯录音快捷键同理：park 期间它是唯一入口，漏了 = "空闲时按录音键毫无反应"。
            // ★★ 不受 `record.enabled` 管辖（用户实测拍板）：仅录音是独立
            // 功能——自己的 WASAPI 通道，不占桌面复制单例；用户关掉「视频录制」卡只
            // 该关录屏，不该把录音一起哑掉（生产实测：record.enabled=false + F4 配好，
            // 按键全无反应，连倒计时横幅都没有）。要停用就清空热键。
            || (!self.config.record.audio.hotkey.is_empty()
                && hk_matches(&self.config.record.audio.hotkey, key, mods))
            // ★ GIF 快捷键也走同一条倒计时通道，不在这里列上的话覆盖层 park 期间它按不动。
            || (!self.config.gif.hotkey.is_empty()
                && hk_matches(&self.config.gif.hotkey, key, mods))
            // ★ 裁剪快捷键同理：park 期间（没在录、屏幕上什么都没发生）它是唯一的入口，
            // 漏在这里 = "空闲时按裁剪键毫无反应"。
            || (!self.config.gif.trim_hotkey.is_empty()
                && hk_matches(&self.config.gif.trim_hotkey, key, mods))
            // ★ 剪贴板呼出快捷键同理（用户报"快捷键无法呼出"）：常驻工具，
            // `modules::clipboard` 的 tick 只在 frame() 里跑，park 期间不列上这里
            // 就是唯一的入口丢失——应用醒着时能呼出、空闲后按了没反应（时好时坏）。
            || (!self.config.clipboard.hotkey.is_empty()
                && hk_matches(&self.config.clipboard.hotkey, key, mods))
            // ★ 便签呼出快捷键同理（补）：`modules::sticky_note` 的 tick 同样
            // 只在 frame() 里跑，park 期间漏在这里就是"刚开机能叫出来、放一会儿按
            // 不动"。便签与剪贴板同属**常驻工具**，没有自己的功能开关可以撑住出帧。
            || (!self.config.sticky_note.hotkey.is_empty()
                && hk_matches(&self.config.sticky_note.hotkey, key, mods))
            // ★ 计时器快捷键同理（补）：它的起停走 `handle_action_key`
            // （`runtime/input.rs`），而那里只在 frame() 里被调。`input_needs_frame`
            // 只认"计时器**已经**在跑"（`timer_running`）——空闲时按下开始键这一下
            // 恰好落在空档里，表现为"第一次按没反应，多按几次/动一下鼠标才好"。
            || (!self.config.global.timer.hotkey.is_empty()
                && hk_matches(&self.config.global.timer.hotkey, key, mods))
            // ★ 全屏放大快捷键同理：关着的时候按下才是"打开"这一下（`input_needs_frame`
            // 只认 `enabled` 为真，即已经开着），漏了它就是"闲置一会儿按了没反应"。
            || (!self.config.magnifier_fullscreen.hotkey.is_empty()
                && hk_matches(&self.config.magnifier_fullscreen.hotkey, key, mods))
            // ★ 画中画放大快捷键同理（新增）：关着按下才是"打开"，空闲时
            // 它是唯一入口（面板开关得先醒着才点得到）。
            || (!self.config.magnifier_pip.hotkey.is_empty()
                && hk_matches(&self.config.magnifier_pip.hotkey, key, mods))
            // ★ 脚本热键：`scripts/` 下脚本卡里的 `hotkey` 参数派生出来的
            // 动态名单（`Runtime::script_hotkeys`）。同样是"空闲时唯一入口"的常驻键，
            // 不列上这里 = 应用睡下去之后 AI 对话快捷键按了没反应。
            || self
                .script_hotkeys()
                .iter()
                .any(|(spec, _)| hk_matches(spec, key, mods))
    }

    /// 当前是否正在录屏（托盘菜单 / 状态可查）。
    pub fn is_recording(&self) -> bool {
        self.recorder.is_some()
    }

    /// 停止并收尾所有进行中的录制（退出前兜底）。
    ///
    /// ★ 起经 [`Recorder::finish_detached`] + 通道**有限等待**（正常收尾
    /// 亚秒级；上限给足 35s）：等不到就放弃——宁可产物缺索引，也不让退出挂死。
    /// 正常退出与更新安装共用。音频臂同样通过完成通道有限等待（20s），
    /// 不能只 spawn 收尾线程就 `process::exit`——那样进程退出不跑 Drop，
    /// AAC 的 moov/tail 可能还没写完。
    pub fn stop_recording_if_any(&mut self) {
        // 纯录音退出前同样要收尾（AAC 编码器 flush 才有完整 moov）。
        if let Some(rec) = self.audio_rec.take() {
            crate::app::tray::set_tray_recording(false);
            let (tx, rx) = std::sync::mpsc::channel();
            rec.finish_detached(std::time::Duration::from_secs(20), move |r| {
                let _ = tx.send(r);
            });
            match rx.recv_timeout(std::time::Duration::from_secs(25)) {
                Ok(Err(e)) => log::warn!("退出前录音收尾失败：{e}"),
                Ok(Ok(())) => {}
                Err(_) => log::warn!("退出时录音收尾超时，不再等待（产物可能不完整）"),
            }
        }
        // 长截图同样可能正在后台 join；退出前有限等待，避免进程直接退出丢掉
        // 已拼接好的画布（与录制收尾同一纪律）。超时则不继续挂住退出。
        let pending = std::mem::take(&mut self.scroll_finishing);
        for p in pending {
            if !p.cancelled {
                match p.rx.recv_timeout(std::time::Duration::from_secs(20)) {
                    Ok((outcome, rect)) => self.deliver_scroll(outcome, rect),
                    Err(_) => log::warn!("退出时长截图收尾超时，不再等待"),
                }
            }
        }
        // 仍在采集的会话：请求停止并给一个短暂的后台收尾窗口。
        if let Some(s) = self.scroll.take() {
            s.cap.request_stop();
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::Builder::new()
                .name("curseen-scroll-exit".into())
                .spawn(move || {
                    let outcome = s.cap.finish();
                    let _ = tx.send((outcome, s.rect));
                })
                .ok();
            match rx.recv_timeout(std::time::Duration::from_secs(20)) {
                Ok((outcome, rect)) => self.deliver_scroll(outcome, rect),
                Err(_) => log::warn!("退出时长截图采集收尾超时，不再等待"),
            }
        }
        // 待录音的倒计时随退出取消。
        self.audio_pending = false;
        if let Some(rec) = self.recorder.take() {
            // 托盘图标不管收尾结局都切回常态——录制已经停了，红点就是谎报。
            crate::app::tray::set_tray_recording(false);
            let (tx, rx) = std::sync::mpsc::channel();
            rec.finish_detached(std::time::Duration::from_secs(30), move |o| {
                let _ = tx.send(o);
            });
            match rx.recv_timeout(std::time::Duration::from_secs(35)) {
                Ok(o) => {
                    if let Some(e) = o.error {
                        log::warn!("退出前收尾录制时报过错: {e}");
                    }
                }
                Err(_) => {
                    log::warn!("退出时录制收尾超时，不再等待（产物可能不完整）");
                }
            }
        }
    }

    /// 倒计时归零后真正开始录制（见 [`Self::handle_action_key`]）。
    ///
    /// ★ MP4 与 GIF **共用同一条采集管线**（`recorder::Session` 抓帧 + 缩放），差别只有
    /// 两处：封装器（MF SinkWriter ↔ `core::gif_enc`）与"有没有音轨"。所以这里只有
    /// 一份 `RecOptions`，靠 `kind` 分流——别再写第二套抓屏代码。
    ///
    /// 固定录主显示器（用户口径：多屏录制区域暂不需要）。
    pub(crate) fn start_recording_now(&mut self) {
        let kind = self.rec_pending.take().unwrap_or(RecKind::Mp4);
        let rec = self.config.record.clone();
        let gif = self.config.gif.clone();
        // ★ 两条产物目录**分开**（用户口径）：MP4 落 `temp/record`，GIF 落
        // `temp/gif`。目录按需创建，所以在各自的臂里各取一次——别在这个位置把两个都建
        // 出来（录一段 MP4 就顺手多一个空的 `gif/` 目录，用户会以为坏了）。
        //
        // GIF 单开一个目录还多一层用处：裁剪窗「打开…」的默认目录就指向它
        // （见 `layer::gif_trim::pick_file`）——"最近录的那些都在这儿"。

        let (path, fps, max_long_edge, hardware) = match kind {
            RecKind::Mp4 => {
                let res = (rec.resolution as usize).min(RECORD_RESOLUTION_LONG_EDGE.len() - 1);
                let hardware = if rec.hardware == 0 {
                    Hardware::Auto
                } else {
                    Hardware::Off
                };
                (
                    crate::core::paths::module_temp_dir(crate::core::paths::MODULE_RECORD)
                        .join(format!("CurSeen_{}.mp4", timestamp())),
                    rec.fps.max(1),
                    RECORD_RESOLUTION_LONG_EDGE[res],
                    hardware,
                )
            }
            RecKind::Gif => {
                // ★ 不再读「输出尺寸」档位：选框就是尺寸控制器，输出一律按选框 1:1，
                // 只有超过安全上限才缩（防"框了整屏 → 体积爆掉"，见 `GIF_MAX_LONG_EDGE`）。
                (
                    crate::core::paths::module_temp_dir(crate::core::paths::MODULE_GIF)
                        .join(format!("CurSeen_{}.gif", timestamp())),
                    // ★ GIF 帧延时单位是 10ms（见 `core::gif_enc`），fps 直接映射成延时，
                    // 所以只接受档位表里的值；配置里被手改成怪数就夹到合法区间。
                    gif.fps.clamp(1, 50),
                    crate::core::config::GIF_MAX_LONG_EDGE,
                    Hardware::Off,
                )
            }
        };

        // GIF 边框（用户口径）：**GIF 独立配置**（`gif.border_*`，GIF 卡里
        // 自己的「边框线」行）——模块自治："我们只是复用那些 UI 和函数，而不是让截图
        // 控制 gif"。档位表与出厂色和截图共用，值各存各的。起录那一刻读入——录制中改
        // 配置不影响进行中的一段（与帧率同语义）。颜色毒串兜底出厂色（第一层黑、第二
        // 层白）。★ 只 GIF 带边框（用户拍板：MP4 不做）；MP4 臂恒 0 层。
        let (gif_border_ring, gif_border_inner, gif_border_outer) = match kind {
            RecKind::Gif => {
                let ring = match gif.border_mode.as_str() {
                    "single" => 1,
                    "double" => 2,
                    _ => 0,
                };
                let rgb = |hex: &str, fb: [u8; 3]| -> [u8; 3] {
                    crate::core::color::Rgba::parse_hex(hex)
                        .map(|c| [c.r, c.g, c.b])
                        .unwrap_or(fb)
                };
                (
                    ring,
                    rgb(&gif.border_color, [0, 0, 0]),
                    rgb(&gif.border_color_outer, [255, 255, 255]),
                )
            }
            RecKind::Mp4 => (0, [0, 0, 0], [255, 255, 255]),
        };

        let opts = RecOptions {
            kind,
            path,
            area: RecordArea::Primary,
            // ★ 只有 GIF 带选框：选区录屏则走 `pending_crop`（确认那一刻填进来的矩形，
            // 开录即消费并清空，见下方 `pending_crop = None`）。普通 MP4 录整块显示器
            // （多屏录制区域暂不需要），`pending_crop` 为 `None`。
            //
            // ★ GIF 用**拷贝**而不是 `take()`：录完用户可能想"就这块再来一遍"，
            // 选框留着，控件条上的「开始 / 停止」还能再按第二次。
            crop: match kind {
                RecKind::Gif => self.gif_sel,
                RecKind::Mp4 => self.pending_crop,
            },
            fps,
            // `None` = 自动：输出尺寸要等桌面复制建好才知道，交给录屏器算
            // （见 `RecordSettings::bitrate_kbps` 的注释）。
            bitrate_kbps: rec.bitrate_kbps(),
            max_long_edge,
            hardware,
            show_cursor: match kind {
                RecKind::Mp4 => rec.show_cursor,
                RecKind::Gif => gif.show_cursor,
            },
            // 音频两路都按**三态来源**判"要不要采"：`Some(_)` 即开启（`Some("")` = 跟随默认）。
            capture_mic: rec.mic_source().is_some(),
            capture_speaker: rec.speaker_source().is_some(),
            mic_denoise: rec.mic_denoise.clone(),
            // 设备名：`unwrap_or_default()` 给出空串 = 系统默认（`resolve_device` 认空名）。
            mic_device: rec.mic_source().unwrap_or_default().to_string(),
            speaker_device: rec.speaker_source().unwrap_or_default().to_string(),
            gif_loop: gif.loop_forever,
            gif_border_ring,
            gif_border_inner,
            gif_border_outer,
        };
        // ★ MP4 选区矩形的消费点：开录即清空，避免这块矩形残留到"下次普通整屏录"
        // （普通录屏入口 `toggle_recording(RecKind::Mp4, None)` 也会把它清掉，这里
        // 双保险，且是"真的用过了"的那一刻清）。GIF 选框 `gif_sel` 则**保留** ——
        // 控件条上的「开始 / 停止」还能再按第二次（见 `arm_gif`）。
        self.pending_crop = None;
        match Recorder::start(opts) {
            Ok(r) => {
                self.recorder = Some(r);
                // 托盘圆点变红（用户口径）：录制是唯一"看不见但一直在干活"的
                // 状态，托盘是它唯一常驻可见的状态灯。倒计时不算——那 3 秒还能取消。
                crate::app::tray::set_tray_recording(true);
                log::info!(
                    "开始录制（{}）",
                    match kind {
                        RecKind::Mp4 => "MP4",
                        RecKind::Gif => "GIF",
                    }
                );
            }
            Err(e) => {
                log::warn!("无法开始录制: {e}");
                // ★ 起录失败也要把托盘红点按回去：失败前"在录"这件事从未成立，
                // 而托盘是录制状态唯一常驻可见的灯 —— 留着红点就是谎报。
                // ★ 但只表达"视频这一路不在录"：录音是独立状态机可能还在跑
                // （二轮补：与停止路径同口径，红点归"任一在录"管）。
                if self.audio_rec.is_none() {
                    crate::app::tray::set_tray_recording(false);
                }
                // ★★ 桌面复制建不起来 ≠ 要重启（改）。它是"上一段的复制对象
                // 还没释放"，等上一段收尾完就好（旧文案让用户重启程序，重启并没有用，
                // 而真正要做的是"等一下"）。措辞按成因分：仍在收尾 → 等；其它 → 重启。
                let msg = e.to_string();
                let text = if self.rec_finishing {
                    "上一次录制尚未结束，请稍候重试"
                } else if msg.contains("桌面复制") {
                    "无法开始录制，请稍候重试"
                } else {
                    "无法开始录制"
                };
                self.action_notify.show(text);
            }
        }
    }

    /// 停止录制并收尾；成功且开了「录完提示」时登记桌面右下角提示窗
    /// （overlay 经 [`Self::take_rec_toast`] 消费，用户手动关闭）。
    ///
    /// ★★ 起收尾**不占 UI 线程**：`finish` 要 join 录制线程（写 moov 索引、
    /// 等编码器吐完），长录制或编码器卡住时可能几十秒甚至永不返回——旧实现同步等，
    /// 表现就是"按停止没反应、面板打不开、任务管理器杀进程"，杀掉又让 mp4 缺
    /// `moov` 打不开。现在只发停止位 + 立即给"正在保存"反馈，收尾在后台跑，结论
    /// 经 [`REC_FINISH_NOTICES`] 回到 [`Self::consume_finished_recordings`]。
    pub(crate) fn stop_recording_now(&mut self) {
        let Some(rec) = self.recorder.take() else {
            return;
        };
        // 选区录制的那块裁剪矩形随录制终结一并作废。
        self.pending_crop = None;
        // 录制已停，托盘红点立刻切回常态——但不代表"没有任何录制"：录音是独立状态机
        // 可能还在跑，红点归"任一在录"管（补）。
        if self.audio_rec.is_none() {
            crate::app::tray::set_tray_recording(false);
        }
        // 收尾结论（路径/格式/硬件结论）先摘出来，随后台线程入槽。
        // ★ 置"收尾中"：录制线程这会儿可能还卡在某次 OS 调用里（见过卡在
        // `AcquireNextFrame`），`recorder` 已经没了但线程没死。没有这个标记的话，
        // 用户再按一次快捷键会被判成"没在录"而**又起一段**，新那段多半连桌面复制
        // 都建不起来（上一段的对象还占着），界面则一直挂着"在录"。见字段注释。
        self.rec_finishing = true;
        let path = rec.path().to_path_buf();
        let kind = rec.kind();
        let hardware = rec.hardware_allowed();
        rec.finish_detached(std::time::Duration::from_secs(30), move |outcome| {
            push_rec_finish_notice(RecFinishNotice {
                path,
                kind,
                hardware,
                outcome,
            });
        });
        // 录制缓冲要等收尾线程真正跑完才释放，裁剪时机在收到结论那一刻（见下）；
        // 这里的反馈只说"已受理"。
        self.action_notify.show("已停止录制，正在保存…");
    }

    /// 消费后台收尾结论：补日志、提示浮字 / 提示窗与工作集裁剪。
    /// 返回本次是否真的消费到结论（250ms 兜底路径据此踢一帧，见 `overlay`）。
    ///
    /// 两条调用路径：`frame()` 的快路径 + 250ms 对账的兜底路径。`take_finished_recordings()`
    /// 取过即无，两条并存不会重复播报。★ 兜底那条不能删：`frame()` 只在 paint 里跑，
    /// 「正在保存…」浮字淡出后 `frame_demand()` 报 Idle、覆盖层不再出帧，而
    /// `rec_finishing` 只保证「不 park」、不保证「继续出帧」——收尾比浮字慢时结论会卡在
    /// 槽位里，直到用户下一次输入才弹提示窗。
    ///
    /// 三种结局的口径与旧同步版逐字一致：干净收尾 →「录制完成」+ 桌面提示窗；
    /// 有产物但中途断过 →「录制中断，已保存前段」+ 仍登记提示窗；没有产物 →「录制失败」。
    pub fn consume_finished_recordings(&mut self) -> bool {
        // 录音收尾（#3）与录屏收尾同拍消费：成功 → 记产物 + 登记提示窗；
        // 失败 → 浮字说明。录音没有"中断保存前段"那种部分成功态。
        let mut audio_done = false;
        for (path, res) in take_audio_finishes() {
            audio_done = true;
            match res {
                Ok(()) => {
                    self.last_audio = Some(path.clone());
                    self.rec_toast = Some(path);
                }
                Err(e) => {
                    log::warn!("录音收尾失败: {e}");
                    self.action_notify.show(&format!("录音保存失败：{e}"));
                }
            }
        }
        let notices = take_finished_recordings();
        if notices.is_empty() {
            return audio_done;
        }
        // ★ 收尾结论回来了 —— 无论干净/中断/失败，"上一次录制"这件事到此结束，
        // 快捷键重新可用（`finish_detached` 保证回调一定被触发，含超时弃子那条路）。
        self.rec_finishing = false;
        // ★★★ 收尾结论回来 = 桌面复制已释放，此刻起新的一段才不会再撞 `0x80070057`。
        // 所以"换格式"的待办在这里兑现，用户按一次键就完成切换（见
        // `Runtime::switch_recording_to`）。放在 for 循环**之后**：先把上一段的结论
        // 播报完（浮字会被新浮字盖掉，但日志与提示窗都该拿到），再起新的。
        let queued = self.rec_after_finish.take();
        let queued_crop = self.rec_after_finish_crop.take();
        for n in notices {
            let RecFinishNotice {
                path,
                kind,
                hardware,
                outcome,
            } = n;
            // 单文件直写：产物路径就是录制时传入的路径。
            let actual = crate::platform::recorder::product_path(&path);
            match outcome {
                // ★★ 分三种结局，别把"中断"混进"完成"（见 `FinishOutcome` 的说明）。
                o if o.is_clean() => {
                    let size = o.bytes.unwrap_or(0);
                    // MP4 顺带把"这次用了硬件还是软件编码"记下来，与开录时那条日志首尾呼应。
                    let encoder = match hardware {
                        Some(true) => "，硬件编码",
                        Some(false) => "，软件编码",
                        None => "",
                    };
                    log::info!(
                        "录制完成（{:?}{encoder}），{size} 字节：{}",
                        kind,
                        actual.display()
                    );
                    self.note_recording_output(actual.clone(), kind);
                }
                // 有产物但中途断过：产物**仍可播放**（`SinkFinisher` 收尾过），但必须说清。
                o if o.bytes.is_some() => {
                    let size = o.bytes.unwrap_or(0);
                    log::warn!(
                        "录制中断（{}），已保存前段 {size} 字节：{}",
                        o.error.as_deref().unwrap_or("原因未知"),
                        actual.display()
                    );
                    if o.wedged {
                        // ★★ 楔住的线程还占着桌面复制（进程级单例）——**在它退出前新的一段
                        // 根本建不起来**。如实标记，快捷键会据此拒绝并说明原因，
                        // 而不是让用户按下之后得到一次"建立桌面复制失败"的天书。
                        self.rec_wedged = true;
                        self.action_notify.show("录制卡住，需重启软件才能继续录");
                    } else {
                        self.action_notify.show("录制中断，已保存前段");
                    }
                    self.note_recording_output(actual, kind);
                }
                o => {
                    log::warn!(
                        "录制收尾失败: {}",
                        o.error.as_deref().unwrap_or("没有产出文件")
                    );
                    if o.wedged {
                        self.rec_wedged = true;
                        self.action_notify.show("录制卡住，需重启软件才能继续录");
                    } else {
                        self.action_notify.show("录制失败");
                    }
                }
            }
        }
        // 录制缓冲（DXGI 帧纹理 + 编码器队列，全项目最大的常驻块）已随收尾释放
        // → 2 秒后整理工作集（`platform::working_set`）。忙判在延迟线程里：真正执行时
        // 若又开了新录制会自动跳过。
        crate::platform::working_set::request_trim_soon();
        // ★ 换格式的待办在这时候才兑现（此时桌面复制已释放）。GIF 不走倒计时直接进
        // 选区——它必须先框一块才录（见 `begin_gif_selection`），和"换格式"是两件事。
        if let Some(kind) = queued {
            log::info!("收尾完成，接着开 {kind:?}");
            self.begin_recording_after_switch(kind, queued_crop);
        }
        true
    }

    /// 换格式收尾完成后：把待办兑现成"新一段的开录流程"。
    ///
    /// MP4 走倒计时（给用户三秒后悔）；GIF **不能**进倒计时——GIF 得先框一块屏幕，
    /// 所以直接进区域选择。
    fn begin_recording_after_switch(
        &mut self,
        kind: RecKind,
        crop: Option<crate::core::geometry::ScreenRect>,
    ) {
        match kind {
            RecKind::Gif => {
                self.action_notify.show("已切换到 GIF，请框选区域");
                self.begin_snap(snap::SnapMode::Gif);
            }
            RecKind::Mp4 => {
                self.rec_pending = Some(RecKind::Mp4);
                self.pending_crop = crop;
                self.arm_countdown(REC_COUNTDOWN_MS);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ★ 录音产物路径契约（#3）：进 `record/audio/` 子目录（与 mp4 分开，裁剪窗
    /// "打开"默认目录互不污染），文件名 `CurSeen_<时间戳>.m4a`（封装只有 m4a 一档）。
    #[test]
    fn audio_output_path_goes_to_record_audio_with_m4a_name() {
        let p = audio_output_path();
        let s = p.to_string_lossy().replace('/', "\\");
        assert!(
            s.contains("\\record\\audio\\"),
            "应在 record/audio 子目录：{s}"
        );
        assert!(s.ends_with(".m4a"), "扩展名必须是 m4a：{s}");
        assert!(s.contains("CurSeen_"), "命名沿用 CurSeen_ 前缀：{s}");
    }

    /// ★ 两路音源都没开时启动必须当场报错（而不是开出一个 0 字节空壳让用户猜）。
    #[test]
    fn audio_recorder_rejects_silent_source_config() {
        let opts = crate::platform::audio_record::AudioRecOptions {
            path: std::env::temp_dir().join("curseen_audio_test.m4a"),
            mic: None,
            speaker: None,
            mic_denoise: "off".into(),
        };
        let err = match crate::platform::audio_record::AudioRecorder::start(opts) {
            Err(e) => e,
            Ok(_started) => panic!("双路关闭必须报错，却启动成功了"),
        };
        assert!(err.contains("至少开一路"), "报错要指路：{err}");
    }

    /// ★★ 仅录音快捷键不受 `record.enabled` 管辖（用户实测拍板）：
    /// 生产现场 `record.enabled=false` + F4 配好，按键全无反应、连倒计时横幅都没有——
    /// 仅录音是独立功能（自有 WASAPI 通道，不占桌面复制单例），关「视频录制」卡只
    /// 关录屏。这条钉 **park 唤醒**：热键非空就必须能唤醒覆盖层。
    #[test]
    fn the_audio_hotkey_wakes_even_when_video_recording_is_off() {
        let mut cfg = Config::default();
        cfg.record.enabled = false; // 关键前提：视频录制卡整个是关的
        cfg.record.audio.hotkey = "F4".into();
        let rt = Runtime::new(cfg.clone());
        let ev = || InputEvent::KeyDown {
            key: KeyCode::F(4),
            mods: Modifiers::default(),
            repeated: false,
            time_ms: 0,
        };
        assert!(
            crate::core::hotkeys::matches(
                &cfg.record.audio.hotkey,
                KeyCode::F(4),
                Modifiers::default()
            ),
            "测试事件与配置串必须对得上"
        );
        assert!(
            rt.action_hotkey_wakes(&ev()),
            "仅录音热键必须能唤醒覆盖层（与 record.enabled 无关）"
        );
        // 热键清空 = 停用（唯一闸门）。
        let mut off = cfg.clone();
        off.record.audio.hotkey = String::new();
        assert!(!Runtime::new(off).action_hotkey_wakes(&ev()));
    }

    /// 同口径钉 **派发**：record.enabled=false 时按录音键也要上膛倒计时
    /// （audio_pending + 共用钟）——旧代码在这里被 `record.enabled` 拦死，用户按 F4
    /// 毫无反应，正是本轮“没有屏幕提示”的根因。
    #[test]
    fn the_audio_hotkey_arms_countdown_even_when_video_recording_is_off() {
        let mut cfg = Config::default();
        cfg.record.enabled = false;
        cfg.record.audio.hotkey = "F4".into();
        let mut rt = Runtime::new(cfg);
        rt.handle_action_key(&InputEvent::KeyDown {
            key: KeyCode::F(4),
            mods: Modifiers::default(),
            repeated: false,
            time_ms: 0,
        });
        assert!(rt.audio_pending, "仅录音倒计时必须上膛");
        assert!(
            rt.rec_countdown_ms.is_some(),
            "与录屏/GIF 共用同一只倒计时钟"
        );
        assert!(rt.audio_rec_opts.is_some(), "录音参数随倒计时暂存");
    }

    /// ★★ 换过去语义（揪出后修复）：视频倒计时中按录音键 = 取消视频
    /// 倒计时并上膛录音，一次按键完成换道；仅录音倒计时中再按才是取消。旧实现
    /// 对任何在跑的倒计时一律取消并 return，与自己的注释矛盾。
    #[test]
    fn pressing_audio_during_video_countdown_switches_over() {
        let mut cfg = Config::default();
        cfg.record.audio.hotkey = "F4".into();
        let mut rt = Runtime::new(cfg);
        // 先上膛视频倒计时（等价于按过录屏键）。
        rt.toggle_recording(RecKind::Mp4, None);
        assert_eq!(rt.rec_pending, Some(RecKind::Mp4));
        assert!(rt.rec_countdown_ms.is_some() && !rt.audio_pending);
        // 视频倒计时中按录音键 → 换过去。
        rt.handle_action_key(&InputEvent::KeyDown {
            key: KeyCode::F(4),
            mods: Modifiers::default(),
            repeated: false,
            time_ms: 0,
        });
        assert!(rt.rec_pending.is_none(), "视频待录被清（不残留）");
        assert!(rt.audio_pending, "录音倒计时上膛");
        assert!(rt.audio_rec_opts.is_some(), "录音参数暂存");
        assert!(rt.rec_countdown_ms.is_some(), "共用钟重新计时");
        // 录音倒计时中再按 = 取消（回归另一半）。
        rt.handle_action_key(&InputEvent::KeyDown {
            key: KeyCode::F(4),
            mods: Modifiers::default(),
            repeated: false,
            time_ms: 0,
        });
        assert!(
            !rt.audio_pending && rt.rec_countdown_ms.is_none(),
            "录音倒计时被取消"
        );
    }

    /// ★★ 倒计时按**真实时间**走（锚点语义，"没有屏幕提示"的真正根因）：
    /// park 长眠后帧停跑，旧逐帧扣 raw_ms 的写法会把 3000ms 倒计时在唤醒帧一口气
    /// 扣完 —— 横幅一帧都没画就开录。锚点语义：remain = 总时长 - 锚点以来真实流逝，
    /// 帧节奏/停帧天然免疫；真实时间没到 3s 就绝不开录。
    #[test]
    fn the_countdown_runs_on_real_time_and_fires_on_deadline() {
        let mut cfg = Config::default();
        cfg.record.audio.hotkey = "F4".into();
        let mut rt = Runtime::new(cfg);
        rt.handle_action_key(&InputEvent::KeyDown {
            key: KeyCode::F(4),
            mods: Modifiers::default(),
            repeated: false,
            time_ms: 0,
        });
        assert_eq!(rt.rec_countdown_ms, Some(REC_COUNTDOWN_MS));
        // 真实时间只过了 1s 就来下一帧：倒计时必须还在（旧实现在这帧扣掉整段空闲）。
        rt.rec_countdown_anchor -= std::time::Duration::from_millis(1000);
        rt.frame();
        assert!(
            rt.rec_countdown_ms.is_some(),
            "真实时间未到 3s，倒计时必须还在"
        );
        assert!(rt.audio_rec.is_none(), "录音还没开");
        // 真实时间过完 3s → 归零开录（参数被消费；默认配置双音源关，start 会报错，
        // 但上膛参数照样被取走 —— 消费动作本身就是这条断言的靶心）。
        rt.rec_countdown_anchor -= std::time::Duration::from_millis(2500);
        rt.frame();
        assert!(rt.rec_countdown_ms.is_none(), "倒计时归零取走");
        assert!(rt.audio_rec_opts.is_none(), "上膛参数被消费");
    }

    /// ★ 后台收尾结论的槽位：push → take 取走即无、再取为空。
    /// 收尾线程与 UI 帧循环就靠这条通路衔接（`stop_recording_now` 不再同步等收尾）。
    #[test]
    fn finished_recordings_slot_roundtrips_and_drains() {
        let make = |name: &str| RecFinishNotice {
            path: std::path::PathBuf::from(format!("C:/tmp/{name}.mp4")),
            kind: RecKind::Mp4,
            hardware: Some(false),
            outcome: crate::platform::recorder::FinishOutcome {
                bytes: Some(1024),
                error: None,
                wedged: false,
            },
        };
        push_rec_finish_notice(make("a"));
        push_rec_finish_notice(make("b"));

        let taken = take_finished_recordings();
        assert_eq!(taken.len(), 2, "应一次取走两条结论");
        assert_eq!(taken[0].path, std::path::PathBuf::from("C:/tmp/a.mp4"));
        assert!(taken[1].outcome.is_clean(), "结论本体要原样带过来");

        assert!(
            take_finished_recordings().is_empty(),
            "取过即无——否则同一份结论会被 UI 重复消费"
        );
    }

    /// ★★★ 「换格式」待办的兑现时机（用户口径：录着 MP4 时按 GIF 键要能录 GIF）。
    ///
    /// 桌面复制同一时刻只容一份，所以"两路并行"做不到，只能串行切换；而上一段的复制对象
    /// 要等**收尾线程跑完**才释放，早一步开新的一段就撞 `0x80070057`。
    /// 于是"换格式"必须记成待办，在收尾结论回来的那一刻兑现。
    ///
    /// 判据取自源码（`consume_finished_recordings` 的结构），因为时序本身要真机才跑得出来。
    /// 钉两件事：① 待办的写入与取出成对，且**只在结论回来后才取**；
    /// ② 帧门里必须有 `rec_finishing` / `rec_after_finish` —— 漏了会 park 卡死
    /// （`consume_finished_recordings` 挂在 `frame()` 里，park 就不跑）。
    #[test]
    fn a_queued_format_switch_is_released_only_after_the_finish_notice() {
        let src = include_str!("record.rs");
        // ① 取待办必须发生在 `rec_finishing = false` **之后**：桌面复制正是那一刻释放的。
        let clear = src
            .find("self.rec_finishing = false;")
            .expect("应能找到收尾完成标志的清除点");
        let take = src
            .find("self.rec_after_finish.take()")
            .expect("应能找到待办的取出点");
        assert!(
            take > clear,
            "待办必须在 rec_finishing 置回 false 之后才取：早一刻开新的一段会撞上\
             '同一时刻只容一份桌面复制'（0x80070057）"
        );
        // ② 帧门两处都要有，否则浮字淡出后 park，收尾结论无人消费 → 快捷键永久失效。
        let frame = include_str!("frame.rs");
        for field in ["self.rec_finishing", "self.rec_after_finish.is_some()"] {
            let in_gate = frame
                .find("pub fn input_needs_frame(&self) -> bool")
                .map(|start| {
                    let tail = &frame[start..];
                    let end = tail.find("\n    }").unwrap_or(tail.len());
                    tail[..end].contains(field)
                })
                .unwrap_or(false);
            assert!(
                in_gate,
                "`input_needs_frame` 漏了 `{field}`：覆盖层 park 之后\
                 `consume_finished_recordings` 不再跑，待办永远等不到兑现"
            );
        }
    }

    /// ★★ 收尾结论不能只靠 `frame()` 消费（用户报「录完很久才弹提示」）。
    ///
    /// 停止录制后的「正在保存…」只撑 2 秒，淡出后 `frame_demand()` 报 Idle、覆盖层不再
    /// 出帧；`rec_finishing` 只让 `input_needs_frame()` 为真（不 park），**不等于继续出帧**。
    /// 收尾比浮字慢时结论卡在全局槽位，直到用户下一次动鼠标 / 按键踢出一帧才被消费 ——
    /// 延迟多长完全取决于用户何时有输入。250ms 对账是这段空窗里唯一还在跑的通路。
    #[test]
    fn finish_notice_is_also_drained_by_the_250ms_poll_path() {
        let src = include_str!("overlay/eventloop.rs");
        let body = src.split("#[cfg(test)]").next().unwrap_or(src);
        let consume = body
            .find("poll_rt.borrow_mut().consume_finished_recordings()")
            .expect("250ms 对账里必须消费收尾结论：frame() 停跑时它是唯一回程口");
        // rfind：通道回调里也有一处 take_rec_toast()，对账那处才是兜底路径。
        let toast = body
            .rfind("poll_rt.borrow_mut().take_rec_toast()")
            .expect("250ms 对账里必须取提示窗请求");
        assert!(
            consume < toast,
            "必须先消费结论（由它登记 rec_toast）再取提示窗请求，否则本拍取不到、还要再等一轮"
        );
        assert!(
            body[consume..toast].contains("request_repaint()"),
            "消费到结论后要踢一帧：失败 / 中断那一支的反馈浮字靠它上屏"
        );
        assert!(
            include_str!("frame.rs").contains("consume_finished_recordings();"),
            "frame() 的快路径不能被删：有输入时它比对账更早"
        );
    }

    /// ★ 录制倒计时走**共享横幅函数**（`DrawList::draw_centered_banner`）：断言它产出
    /// 「圆角底框 + 居中的 `TextCentered`」，而不是自己那套方角 `fill_rect` + 手算 padding。
    ///
    /// ★★ 用户拍板：全功能统一成唯一横幅 `draw_countdown_banner`（文案一律
    /// 「即将开始 N」）——旧的按 kind 分文案（「即将录制 GIF」/「即将录音」）已删，
    /// 不可能出现第二种倒计时提示；这条同时就是唯一性钉子。
    #[test]
    fn rec_countdown_draws_the_shared_centered_banner() {
        let screen = ScreenRect {
            x: 0,
            y: 0,
            w: 1920,
            h: 1080,
        };
        let center = Point::new(960.0, 540.0);
        {
            let mut list = DrawList::new();
            draw_countdown_banner(&mut list, screen, 2500.0);

            let mut box_ = None;
            let mut text = None;
            for cmd in list.cmds() {
                match cmd {
                    DrawCmd::Fill {
                        shape: Shape::Rect { rect, radius },
                        ..
                    } => box_ = Some((*rect, *radius)),
                    DrawCmd::TextCentered {
                        center: tc,
                        text: t,
                        ..
                    } => text = Some((*tc, t.clone())),
                    _ => {}
                }
            }
            let (rect, radius) = box_.expect("倒计时应画一个底框");
            assert!(
                radius > 0.0,
                "底框应是圆角（旧实现是方角 fill_rect，正是「对不齐」的根源之一）"
            );
            let rc = rect.center();
            assert!(
                (rc.x - center.x).abs() <= 0.5 && (rc.y - center.y).abs() <= 0.5,
                "底框应居中于屏幕中心，得到 {rc:?}"
            );
            let (tc, t) = text.expect("倒计时应画文字");
            assert_eq!(tc, center, "文字中心应与屏幕中心重合（垂直居中交给渲染端）");
            assert_eq!(t, "即将开始 3", "全功能统一文案：2500ms 向上取整显示 3");
        }
    }

    /// ★★ **常驻工具型快捷键必须全部能唤醒 park 中的覆盖层**。
    ///
    /// 为什么需要这条名单：`handle_action_key`（`runtime/input.rs`）与各模块的 `tick`
    /// **只在 `frame()` 里跑**，而空闲时覆盖层处于 park 态、不为任何输入出帧
    /// （见 `Runtime::input_needs_frame`）。落在 `action_hotkey_wakes` 名单外的快捷键，
    /// 症状一律是"应用刚醒着时按得动、放一会儿按不动"（剪贴板是用户报出来的那一条，
    /// 便签 / 计时器 / 全屏放大是同一批漏网的：`input_needs_frame` 只认它们**已经在跑**
    /// 的状态，恰好漏掉"按下开始这一下"）。
    ///
    /// 判据取"出厂串 ↔ 事件"两向都钉：只断言 `action_hotkey_wakes` 的话，串写错与事件
    /// 写错会互相抵消成假绿。
    #[test]
    fn resident_tool_hotkeys_wake_the_overlay() {
        let mut cfg = Config::default();
        // ★ 起两把放大镜快捷键**出厂留空**（用户自配）——空串判不了
        // "串 ↔ 事件"，这里显式配上有意义的值再测唤醒行为。
        cfg.magnifier_fullscreen.hotkey = "Alt+Z".into();
        cfg.magnifier_pip.hotkey = "Alt+P".into();
        // ★ 起**便签、剪贴板与计时器的快捷键也出厂留空**（用户自配；见
        // 「所有快捷键出厂留空」）。同一条理由：空串判不了"串 ↔ 事件"，这里显式配上
        // 有意义的值（`Alt+N` / `Alt+V` / `Alt+T`）再测唤醒行为。
        cfg.sticky_note.hotkey = "Alt+N".into();
        cfg.clipboard.hotkey = "Alt+V".into();
        cfg.global.timer.hotkey = "Alt+T".into();
        let alt = |c: char| InputEvent::KeyDown {
            key: KeyCode::Char(c),
            mods: Modifiers {
                alt: true,
                ..Default::default()
            },
            repeated: false,
            time_ms: 0,
        };
        let rt = Runtime::new(cfg.clone());
        for (name, spec, ev) in [
            ("剪贴板", cfg.clipboard.hotkey.as_str(), alt('v')),
            ("便签", cfg.sticky_note.hotkey.as_str(), alt('n')),
            ("计时器", cfg.global.timer.hotkey.as_str(), alt('t')),
            (
                "全屏放大",
                cfg.magnifier_fullscreen.hotkey.as_str(),
                alt('z'),
            ),
            ("画中画放大", cfg.magnifier_pip.hotkey.as_str(), alt('p')),
        ] {
            let InputEvent::KeyDown { key, mods, .. } = ev else {
                unreachable!()
            };
            assert!(
                hk_matches(spec, key, mods),
                "{name} 出厂串 {spec:?} 与测试事件对不上（判据自证失败）"
            );
            assert!(
                rt.action_hotkey_wakes(&ev),
                "{name} 快捷键必须能在 park 态唤醒覆盖层"
            );
        }
        // 停用（空串）后一律不再唤醒 —— 免得空串被 `hk_matches` 之外的分支放行。
        let mut off = cfg.clone();
        off.clipboard.hotkey.clear();
        off.sticky_note.hotkey.clear();
        off.global.timer.hotkey.clear();
        off.magnifier_fullscreen.hotkey.clear();
        let rt_off = Runtime::new(off);
        for c in ['v', 'n', 't', 'z'] {
            assert!(
                !rt_off.action_hotkey_wakes(&alt(c)),
                "'{c}' 停用后不该再唤醒"
            );
        }
    }

    /// ★★ 回归（用户报告）：**卡片开关关着的脚本，它的热键既不能派发、
    /// 也不能唤醒 park 中的覆盖层。**
    ///
    /// 症状原文："我没有开启这个功能（AI 写脚本），但我能够直接用快捷键调出窗口"。
    /// 根因：`params[id]["hotkey"]`（填参数写进去）与 `composite_active`（卡片开关写进去）
    /// 是两条互不相干的持久化链路，热键名单只读前者。
    ///
    /// 判据覆盖两处消费点：`script_hotkeys`（派发 + `handle_action_key` 命中判定）与
    /// `action_hotkey_wakes`（park 唤醒）——两边共用同一份名单，一处改完两处齐，
    /// 这里就把"两边必须一起变"钉死。
    #[test]
    fn script_hotkeys_require_the_card_switch_to_be_on() {
        let spec_hotkey = |spec: &str| {
            let mut m = std::collections::HashMap::new();
            m.insert(
                "hotkey".to_string(),
                serde_json::Value::String(spec.to_string()),
            );
            m
        };
        let mut cfg = Config::default();
        cfg.lua_ext
            .params
            .insert("scripts/ai_chat".to_string(), spec_hotkey("Alt+J"));
        let alt_j = InputEvent::KeyDown {
            key: KeyCode::Char('j'),
            mods: Modifiers {
                alt: true,
                ..Default::default()
            },
            repeated: false,
            time_ms: 0,
        };

        // ① 开关关着：名单空、不唤醒、不派发。
        let rt = Runtime::new(cfg.clone());
        assert!(
            rt.script_hotkeys().is_empty(),
            "开关关着时脚本热键不得进名单（正是这条漏出 bug）"
        );
        assert_eq!(
            rt.script_hotkeys_with_state().len(),
            1,
            "配了热键的脚本仍要出现在带状态的清单里（否则诊断日志无从下手）"
        );
        assert!(
            !rt.action_hotkey_wakes(&alt_j),
            "开关关着的脚本不该把 park 中的覆盖层叫醒"
        );

        // ② 勾开卡片开关后同一份配置立刻可用（含 park 唤醒）。
        let mut on = cfg;
        on.lua_ext
            .set_role_active("composite", "scripts/ai_chat", true);
        let rt_on = Runtime::new(on);
        assert_eq!(rt_on.script_hotkeys().len(), 1, "勾开后必须能派发");
        assert!(
            rt_on.action_hotkey_wakes(&alt_j),
            "勾开后必须能唤醒 park 中的覆盖层"
        );
    }

    /// ★ 脚本热键名单缓存：`config_version` 递增后必须重扫 params，
    /// 未递增时复用上一份。契约：改 `config.lua_ext.params` 一定伴随面板 apply
    /// （panel.rs 里 applied ⇒ config_version+1），所以“只改 config 不 bump”
    /// 在生产路径不存在——这条断言把契约钉死，谁破坏它谁负责补 bump。
    #[test]
    fn script_hotkeys_cache_refreshes_when_config_version_bumps() {
        let spec_hotkey = |spec: &str| {
            let mut m = std::collections::HashMap::new();
            m.insert(
                "hotkey".to_string(),
                serde_json::Value::String(spec.to_string()),
            );
            m
        };
        let mut cfg = Config::default();
        cfg.lua_ext
            .params
            .insert("scripts/ai_chat".to_string(), spec_hotkey("Alt+J"));
        let mut rt = Runtime::new(cfg);
        // 开关关着：先填一次缓存（派发名单空，with_state 含 1 条未启用项）。
        assert_eq!(
            rt.script_hotkeys_with_state().len(),
            1,
            "配了热键的脚本在带状态清单里（开关关着）"
        );
        assert!(rt.script_hotkeys().is_empty());

        // 勾开开关 + 递增 version（= 面板 apply 的动作对）：名单必须刷新。
        rt.config
            .lua_ext
            .set_role_active("composite", "scripts/ai_chat", true);
        rt.config_version = rt.config_version.wrapping_add(1);
        assert_eq!(
            rt.script_hotkeys_with_state().len(),
            1,
            "version 递增后必须重扫 params"
        );

        // 关掉开关但不递增 version：缓存生效，名单不动（契约见测试头注释）。
        rt.config
            .lua_ext
            .set_role_active("composite", "scripts/ai_chat", false);
        assert_eq!(
            rt.script_hotkeys_with_state().len(),
            1,
            "version 未变 → 复用缓存（生产路径上改 config 必伴随 apply 递增）"
        );
    }

    /// 结构性门禁：`handle_action_key` 里消费的每一把快捷键，都必须在
    /// `action_hotkey_wakes` 里登记过。
    ///
    /// 为什么需要它而上面那条断言不够：上面那条只钉住**今天**这四把。明天再加一把
    /// 常驻工具快捷键时，没人会想起这份名单（剪贴板、便签、计时器、全屏放大全是这么
    /// 漏的），而漏掉的症状（"放一会儿按不动"）在开发环境里几乎复现不出来 —— 开发时
    /// 总有某个特效开着，`input_needs_frame()` 恒真、park 从不发生。
    ///
    /// 判据取**源码文本**而不是运行时反射：`self.config.…hotkey` 这条路径串是两边唯一
    /// 的公共名，读文本才能把"新增字段"变成红灯。
    #[test]
    fn every_action_hotkey_is_registered_as_a_waker() {
        // ★ 切生产段的手法同 `platform::clipboard_history::tests::production_src`：
        // 先找 `mod tests {` 再往回找它的 `#[cfg(test)]`，按第一次出现切会漏掉大半文件。
        let cut_at_tests = |src: &'static str| -> &'static str {
            let cut = src
                .find("mod tests {")
                .and_then(|i| src[..i].rfind("#[cfg(test)]"))
                .unwrap_or(src.len());
            &src[..cut]
        };
        let input = cut_at_tests(include_str!("input.rs"));
        let record = cut_at_tests(include_str!("record.rs"));
        let wakes = {
            let start = record
                .find("pub fn action_hotkey_wakes")
                .expect("找不到 action_hotkey_wakes");
            let end = record[start..]
                .find("\n    }")
                .map(|d| start + d)
                .unwrap_or(record.len());
            &record[start..end]
        };
        // `handle_action_key` 里所有 `self.config.<路径以 hotkey 结尾>` 的引用。
        // （截图三把走 `resolve_snap_hotkey(&self.config.screenshot, …)`，路径里没有
        // hotkey 字样，扫不到 —— 它们由 `hk_matches_or_ctrl` 那两行保证，本门禁不覆盖。）
        let mut checked = 0usize;
        for (i, _) in input.match_indices("self.config.") {
            let tail = &input[i + "self.config.".len()..];
            // ★ 按**标识符段**切（`.clone()` 这类尾巴要丢掉）：否则抽出来的路径是
            // `record.hotkey.clone`，跟名单里的 `self.config.record.hotkey` 对不上，
            // 门禁恒扫不到东西 —— 表现为"至少应扫到五把"这条自证断言挂掉。
            // ★★ 两处都得严格：
            // ① 只取**紧贴其后**的那一段路径（ASCII 标识符 + `.`）。`char::is_alphanumeric()`
            // 把中文也算字母（`快捷键` 为真），放任它扫下去会把后面的注释粘成"路径"。
            // ② `.clone()` 这类尾巴要丢掉，否则抽出的是 `record.hotkey.clone`，
            // 跟名单里的 `self.config.record.hotkey` 对不上（恒扫不到 = 门禁假绿）。
            let path: String = tail
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '.')
                .collect();
            let mut segs: Vec<&str> = path.split('.').collect();
            while segs.last().is_some_and(|s| !s.contains("hotkey")) {
                segs.pop();
            }
            if segs.is_empty() {
                continue;
            }
            let full = format!("self.config.{}", segs.join("."));
            assert!(
                wakes.contains(&full),
                "快捷键 `{full}` 在 `handle_action_key` 里被消费，却没登记进 \
                 `action_hotkey_wakes` —— park 态下按了不会有反应"
            );
            checked += 1;
        }
        assert!(
            checked >= 5,
            "门禁自己要有量：至少应扫到 录屏/GIF/裁剪/计时器/全屏放大 五把，实际 {checked}"
        );
        // 两个**模块**常驻快捷键（剪贴板 / 便签）不在 input.rs 里，单独钉。
        for p in [
            "self.config.clipboard.hotkey",
            "self.config.sticky_note.hotkey",
        ] {
            assert!(
                wakes.contains(p),
                "`{p}` 由模块 tick 消费（同样只在 frame() 里跑），必须登记进唤醒名单"
            );
        }
    }

    /// 倒计时数字：向上取整到整秒，且永不出 0。
    #[test]
    fn rec_countdown_seconds_rounds_up() {
        assert_eq!(rec_countdown_seconds(3000.0), 3);
        assert_eq!(rec_countdown_seconds(2001.0), 3);
        assert_eq!(rec_countdown_seconds(2000.0), 2);
        assert_eq!(rec_countdown_seconds(1.0), 1);
    }

    /// 倒计时到下一次数字跳变的等待毫秒数：落在 [1, 1000]，整秒边界齐。
    #[test]
    fn rec_countdown_next_change_stays_in_bounds() {
        assert_eq!(rec_countdown_next_change_ms(3000.0), 1000);
        // 2001 → 数字仍是 3，但 1ms 后就跨到 2000（变 2）：等待只有 1ms。
        assert_eq!(rec_countdown_next_change_ms(2001.0), 1);
        assert_eq!(rec_countdown_next_change_ms(2500.0), 500);
        assert_eq!(rec_countdown_next_change_ms(2000.0), 1000);
        assert_eq!(rec_countdown_next_change_ms(1500.0), 500);
        assert_eq!(rec_countdown_next_change_ms(1.0), 1);
    }
}
