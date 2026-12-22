//! 控制面板侧的联动：面板开关、配置回写、自动更新、通知浮字。
//!
//! `impl PanelHost for Runtime` 留在 `mod.rs`（它是 Runtime 对外的脸），这里放实现细节。

use super::*;

/// 窗口客户区**物理像素** → `Window::new` 收的逻辑 dp。
///
/// `dpi` 必须是**窗口 DPI**（`GetDpiForWindow`），不是系统 DPI：混合 DPI 多屏下
/// 两者可能不同，用系统 DPI 逆换算会让面板每开一次按比例漂移（的副作用）。
pub(crate) fn panel_size_logical(client_phys: (i32, i32), dpi: u32) -> (i32, i32) {
    let scale = dpi.max(24) as f32 / 96.0;
    (
        ((client_phys.0 as f32 / scale) as i32).max(crate::ui::panel::WIDTH),
        ((client_phys.1 as f32 / scale) as i32).max(crate::ui::panel::HEIGHT),
    )
}

/// 把客户区物理尺寸夹进「工作区 − 窗口外框」后的可用客户区，返回逻辑 dp。
///
/// 最大化客户区≈工作区，直接回灌会让外框溢出屏幕；扣掉 `frame_phys` 才是
/// "这扇窗在这台显示器上放得下"的客户区上限。
pub(crate) fn panel_size_fit_work_area(
    client_phys: (i32, i32),
    work_phys: (i32, i32),
    frame_phys: (i32, i32),
    dpi: u32,
) -> (i32, i32) {
    let logical = panel_size_logical(client_phys, dpi);
    let scale = dpi.max(24) as f32 / 96.0;
    // 工作区小于出厂下限时允许缩小；再守住 1px，不能用 max(WIDTH/HEIGHT)
    // 把“max”重新抬到工作区之外。
    let max_w = (((work_phys.0.saturating_sub(frame_phys.0)) as f32 / scale) as i32).max(1);
    let max_h = (((work_phys.1.saturating_sub(frame_phys.1)) as f32 / scale) as i32).max(1);
    (logical.0.clamp(1, max_w), logical.1.clamp(1, max_h))
}

/// 开窗前的安全网：把配置里的尺寸夹进工作区（不扣外框——建窗时平台自己反算）。
///
/// 配置可能被手改、或来自更大工作区的机器；不夹一次会开出够不着的窗。
pub(crate) fn clamp_panel_size_to_work_area(
    size: (i32, i32),
    work_phys: (i32, i32),
    dpi: u32,
) -> (i32, i32) {
    let scale = dpi.max(24) as f32 / 96.0;
    let max_w = ((work_phys.0 as f32 / scale) as i32).max(1);
    let max_h = ((work_phys.1 as f32 / scale) as i32).max(1);
    // 常规工作区仍保留出厂下限；只有下限本身超过可用空间时才继续下压。
    let min_w = crate::ui::panel::WIDTH.min(max_w);
    let min_h = crate::ui::panel::HEIGHT.min(max_h);
    (size.0.clamp(min_w, max_w), size.1.clamp(min_h, max_h))
}

impl Runtime {
    /// 进程退出前的统一收尾：停录制（等收尾）、抬起虚拟键盘按键、恢复系统指针。
    ///
    /// ★ 为什么必须是**一个**方法：过去有两条退出路径——正常退出在
    /// `overlay/eventloop.rs`（消息循环返回后调 `stop_recording_if_any` +
    /// `vk_release_all`），而更新安装 `launch_installer` 直接 `process::exit(0)`
    /// 什么都没做。后果：录制中点更新 → 无 moov 的坏文件；虚拟键盘按着键时更新 →
    /// 系统里留下卡住的 Ctrl/Shift（U3）。两条路径共用这一处，就不会再漏。
    /// 调用方仍需在之后自行 `log::logger().flush()` 与 `process::exit()`。
    pub fn prepare_for_exit(&mut self) {
        // 停视频与录音：音频臂后台收尾不等待；视频臂最多等 35s（限时挂死保护）。
        self.stop_recording_if_any();
        // 抬起虚拟键盘上仍按着的键（没有键按着时 `SendInput` 都不发）。
        self.vk_release_all();
        // 显式恢复系统指针，不依赖 `Runtime::drop`（`Rc` 会被回调闭环留住）。
        crate::platform::hide_cursor::ensure_shown();
    }

    /// 面板是否打开着。
    pub fn panel_open(&self) -> bool {
        self.panel.is_some()
    }

    /// 标注文字输入窗是否开着（由覆盖层在开窗/关窗时登记）。
    pub fn text_window_open(&self) -> bool {
        self.text_window_open
    }

    /// 登记文字输入窗的开/关。
    pub fn set_text_window_open(&mut self, open: bool) {
        self.text_window_open = open;
    }

    /// 取一次「进入标注模式，请收起控制面板」的请求（边沿触发，取过即无）。
    ///
    /// ★ 修复：面板开着时用快捷键进入标注，此前会落进死态——输入整体挂起
    /// （`input_suspended`）+ 覆盖层保持穿透（`sync_click_through` 对面板开着
    /// 的例外），标注“进得去、动不了、退不出”。用户按 Alt+G 的预期是
    /// 「现在开始写字」，面板挡在中间只会卡死交互，故进入边沿请求把它收起。
    /// 标注中随时可再按面板快捷键（`Ctrl+Shift+D`）把面板叫回来，那时的挂起
    /// 是刻意语义（调设置不落笔）。
    ///
    /// 由覆盖层在 UI 线程消费（通道回调 + 250ms 兜底）：面板是独立顶层窗口，
    /// 只有它能投递 `WM_CLOSE`。
    pub fn take_panel_close_hint(&mut self) -> bool {
        std::mem::take(&mut self.panel_close_hint)
    }

    /// 往屏幕中央的反馈浮字上挂一句话（`action_notify`）。
    ///
    /// 存在的理由：`action_notify` 是私有的，而独立窗口这类调用方（裁剪窗、控件条）
    /// 拿不到它。与其让每个窗口自己去 `Runtime` 里挖字段，不如在这里开一个窄口子。
    pub fn show_notify(&mut self, msg: &str) {
        self.action_notify.show(msg);
    }

    /// 面板窗口关闭时调用：把残留改动一次性写回 `Config` 并立即落盘。
    ///
    /// 必须在 UI 线程调用（来自 `Window::on_close_request`）。此时窗口还在（WM_CLOSE
    /// 先于销毁），正好把最后位置采集进配置——下次打开还原到同一处（主窗口状态记忆）。
    pub fn close_panel(&mut self) {
        if let Some(model) = self.panel.take() {
            // ★ 最大化时**不采集**位置与尺寸：最大化客户区≈工作区、位置是 (-8,-8) 这类
            // 最大化坐标，记下来下次打开会变成"非最大化但≈满屏、外框越界"的普通窗，
            // 而且每做一次"最大化→关→开"就复现一次（的副作用）。
            // 跳过采集 = 保住上一次正常关窗记下的那组几何。
            let maximized =
                crate::platform::win_util::window_is_maximized_by_title(crate::ui::panel::TITLE)
                    .unwrap_or(false);
            if !maximized {
                if let Some((wx, wy, ww, wh)) =
                    crate::platform::win_util::window_rect_by_title(crate::ui::panel::TITLE)
                {
                    // 位置（★ 主窗口状态记忆）：最小化中/找不到窗口时返回 None，保留旧记录。
                    // 存物理屏幕像素，与 `Window::position` 同一坐标系（含副屏负坐标）。
                    if self.config.ui.panel_pos != Some((wx, wy)) {
                        self.config.ui.panel_pos = Some((wx, wy));
                        self.config_version = self.config_version.wrapping_add(1);
                    }
                    // 尺寸（面板可缩放之后才有的自由变量）：存**客户区逻辑 dp**，
                    // 因为回灌点 `Window::new(title, w, h)` 收的就是这个单位。
                    // ★ 换算用**窗口 DPI**（随窗口返回），不是系统 DPI——混合 DPI 多屏下
                    // 后者会让面板每开一次按比例漂移。
                    // ★ 再夹进"工作区 − 外框"：既防最大化残值，也防跨屏/手改配置开出够不着的窗。
                    if let Some((cw, ch, dpi)) =
                        crate::platform::win_util::window_client_metrics_by_title(
                            crate::ui::panel::TITLE,
                        )
                    {
                        let work = crate::platform::display::work_area_at(wx, wy);
                        let size = panel_size_fit_work_area(
                            (cw, ch),
                            (work.w, work.h),
                            ((ww - cw).max(0), (wh - ch).max(0)),
                            dpi,
                        );
                        if self.config.ui.panel_size != Some(size) {
                            self.config.ui.panel_size = Some(size);
                            self.config_version = self.config_version.wrapping_add(1);
                        }
                    }
                }
            }
            let applied = model.apply_to(&mut self.config);
            // 关面板前补一次"更新源"对账：用户切完下拉立刻关窗，250ms 的定时器可能还没跑到。
            let source_changed = self.sync_store_source();
            if applied || source_changed {
                self.config_version = self.config_version.wrapping_add(1);
                // 与 `sync_panel` 同一条理由：关面板即落盘，那一帧也要画出来（例如刚关掉的
                // 面板上最后改的悬浮标参数）。
                self.overlay_repaint_hint = true;
            }
            if let Err(e) = self.config.save() {
                log::warn!("关闭面板时写配置失败: {e}");
            }
            // 面板状态（model + 信号树）刚随 take() 释放 → 2 秒后整理工作集
            // （`platform::working_set`）：释放掉的页交还系统，"关面板后内存回落"。
            crate::platform::working_set::request_trim_soon();
        }
        self.panel_dirty = false;
        self.write_host_state();
    }

    /// 取一次「配置刚被面板改过，请覆盖层补一帧」的请求（边沿触发，取过即无）。
    ///
    /// 与 [`Self::take_panel_close_hint`] 同一套写法：Runtime 不碰窗口，由覆盖层的 250ms
    /// 定时器（UI 线程）取走并 `ctx.mark_dirty_all()`（不能用 `request_repaint()`——见
    /// `overlay/eventloop.rs` 的踩坑注）。取走后 `frame()` 会在本帧末尾清掉它
    /// （那一帧已经把新配置画出来了），故不会反复踢帧。
    pub fn take_overlay_repaint_hint(&mut self) -> bool {
        std::mem::take(&mut self.overlay_repaint_hint)
    }

    /// 每帧（以及覆盖层的定时器里）把面板信号 diff 回配置，并按防抖落盘。
    ///
    /// **不能只挂在"出帧"路径上**：三项功能全关时覆盖层不出帧（帧门判据就是这三个开关），
    /// 而"打开某个功能"恰恰只能从面板做——把同步只放在 `frame()` 里，用户就会撞上
    /// "勾了开关没反应"的死循环。所以定时器那条路也必须调这里。
    pub fn sync_ui(&mut self) {
        self.sync_panel();
        // 鼠标输入门：配置可能刚从面板/托盘/预设改过，同步给桥接线程。
        // 挂在这里而不是 `frame()`：三项功能全关时覆盖层不出帧（帧门判据就是这几个开关），
        // 而"打开某个功能"只能从面板做——只挂在 `frame()` 上会撞上"打开了但桥接还在丢
        // 鼠标事件"的死循环。定时器那条 250ms 对账同样会走到这里。
        self.sync_input_gate();
        // 贴图环容量（面板可改；缩容时立即淘汰最旧的）。
        self.snap.set_cap(self.config.screenshot.pin_ring_cap);
        // 剪贴板轮询：把两次贴图按键之间的复制也收进环（见 `poll_clipboard`）。
        // 同样挂在这里：覆盖层休息时（全关/空闲）定时器那条路照样走到。
        self.poll_clipboard();
        // 麦克风试听：面板按钮 ↔ 真实监听链路的对账（见 `sync_mic_monitor`）。
        // 放在 `sync_panel` 之后：降噪档/强度刚被面板改过的这一帧就该听到新参数的效果。
        self.sync_mic_monitor();
    }

    /// 把面板上的「开始/停止试听」对账成真实的 WASAPI 直通链。
    ///
    /// 要管三件事，少一件都会留下"看着在听、其实没听"或"关不掉"的残局：
    ///
    /// 1. **面板关了要停。** 关掉面板就再没有"停止试听"这个按钮了 —— 不停就是个
    /// 用户无法关掉的声音。
    /// 2. **参数变了要重建。** 设备 / 降噪档 / 强度 / 门限都是 `Initialize` 时定死的，
    /// 改不了；不重建的话，"换了麦克风"听到的还是上一个设备。
    /// 3. **起不来要把按钮弹回去。** 否则按钮停在「停止试听」上，用户以为在听。
    /// （设备被独占、麦克风被拔掉都会走到这条。）
    ///
    /// ★ 已知代价：`MicMonitor::start` 会阻塞等链路建好的确认（最长 3 秒）。它只在
    /// **用户点下按钮后的那一帧**跑一次（之后 `same` 短路），所以正常路径只等几十毫秒；
    /// 最坏情况（设备不可用）会让覆盖层卡 3 秒。这个取舍是刻意的 —— 换来的好处是
    /// "链路没建起来"能当场报给用户并复位按钮，而不是让按钮亮着却不出声。
    pub(crate) fn sync_mic_monitor(&mut self) {
        use crate::platform::audio_capture::MicMonitor;

        // 先把要用的信息取出来，结束对 `self.panel` 的借用（下面要改信号、动 monitor）。
        //
        // ★ 判"参数变没变"只用**借用**比较，不建 String：本函数挂在
        // 每帧的 `sync_ui` 上，而面板开着的大部分时间参数都没变——旧写法每帧白付
        // 两个 `String`（`mic_source().to_string()` + `mic_denoise.clone()`）。
        // 真正要开听时才在下面建 key。
        let (want, same) = match self.panel.as_ref() {
            Some(m) => {
                let c = &self.config.record;
                // ★ 必须**同时**满足「按钮要求听」和「麦克风来源不是关闭」。
                // 起面板那一行不再随来源显隐（关闭时点按钮会先把来源切成
                // 「默认」），所以这里的守卫不再是"给消失的按钮兜底"，而是防御
                // **运行期把来源改成关闭**（面板上直接改下拉）却忘了停听的状态：
                // 来源一旦是关闭，试听立刻停，"停止试听"按钮也就跟着有意义了。
                let want = m.mic_monitor_on() && c.mic_source().is_some();
                // 三态收成一个值：`Some("")` = 跟随系统默认（`resolve_device` 认空名）。
                let same = self.mic_monitor.is_some()
                    && self.mic_monitor_key.as_ref().is_some_and(|k| {
                        k.0 == c.mic_source().unwrap_or_default() && k.1 == c.mic_denoise
                    });
                (want, same)
            }
            None => (false, false),
        };

        if !want {
            if self.mic_monitor.is_some() {
                log::info!("麦克风试听已停止");
            }
            self.mic_monitor = None;
            self.mic_monitor_key = None;
            return;
        }
        if same {
            return;
        }

        // 参数变了或首次开启：先停旧的（`Drop` 会 join 线程，不会留下两条同时在放）。
        // key 到这里才建：它要存进 `mic_monitor_key` 供下一帧比较。
        let key = (
            self.config
                .record
                .mic_source()
                .unwrap_or_default()
                .to_string(),
            self.config.record.mic_denoise.clone(),
        );
        self.mic_monitor = None;
        let (device, denoise) = key.clone();
        match MicMonitor::start(&device, &denoise) {
            Ok(m) => {
                self.mic_monitor = Some(m);
                self.mic_monitor_key = Some(key);
                log::info!("麦克风试听已开启（{denoise} 档）");
            }
            Err(e) => {
                log::warn!("麦克风试听开启失败: {e}");
                self.mic_monitor_key = None;
                if let Some(m) = self.panel.as_mut() {
                    m.rec_monitor.set(false);
                }
                self.action_notify.show("麦克风试听失败");
            }
        }
    }

    /// 面板上的"更新源"下拉 → 配置（持久化）。返回是否真的改了。
    ///
    /// 信号初值来自 `config.store.source`（`Runtime::new`），所以首帧不会误报改动。
    /// 切源后按已有清单重算行尾动作与「N 个可下载」：这两处都在建树时按来源定档，
    /// 不重算的话灰字来源会与按钮状态对不上（不联网，只重放本地已有清单）。
    fn sync_store_source(&mut self) -> bool {
        let changed = self.config.store.set_source(self.store.source.get());
        if changed {
            let rows = self.store.rows.get();
            let n = crate::ui::store_state::downloadable_count(&rows, self.store.source.get());
            // 动作态（检查中/下载中…）由后台事件接管，别被这里的计数覆盖。
            if !self.store.busy.get() {
                self.store.status.set(format!("{n} 个可下载"));
            }
            self.store.rows.set(rows);
        }
        changed
    }

    pub(crate) fn sync_panel(&mut self) {
        // 先把模型取出，避免 `apply_to(&mut self.config)` 与 `self.panel` 同时借用。
        let Some(model) = self.panel.take() else {
            return;
        };
        // ★ 50ms 节流：apply_to 每帧读 148 次 Signal、每次深克隆，面板
        // 开着时恒定消耗，与用户有没有在动无关。人手调设置远低于 60Hz，20Hz 足够；
        // 这里**不挑信号**——整函数仍逐次读全部信号，避免版本清单漏一项变成
        // "改了没反应"。sync_ui 同时挂在帧与 250ms 定时器上，
        // park 期间仍由定时器驱动；关面板 close_panel 无条件补一次 apply，改动不丢。
        let now = tick_ms();
        let applied = if now.saturating_sub(self.panel_apply_last_ms) >= PANEL_APPLY_INTERVAL_MS {
            self.panel_apply_last_ms = now;
            model.apply_to(&mut self.config)
        } else {
            false
        };
        // 在线脚本库的"更新源"下拉也落盘：用户切了来源，下次开面板/重启还在那一条。
        let source_changed = self.sync_store_source();
        if applied || source_changed {
            self.config_version = self.config_version.wrapping_add(1);
            self.panel_dirty = true;
            // ★ 请覆盖层补一帧：改完参数光标多半停在面板上不动，帧门判"光标没移动"返回
            // Idle，屏上会一直留着改动前那一帧（"改了没反应"）。见字段注释。
            self.overlay_repaint_hint = true;
        }
        self.panel = Some(model);

        if !self.panel_dirty {
            return;
        }
        if now.saturating_sub(self.panel_last_save_ms) <= PANEL_SAVE_DEBOUNCE_MS {
            return;
        }
        match self.config.save() {
            Ok(()) => {
                self.panel_dirty = false;
                self.panel_last_save_ms = now;
            }
            Err(e) => log::warn!("写配置失败: {e}"),
        }
    }

    // ─── 自更新 ───

    /// 把一条后台更新事件落到状态上。
    ///
    /// **只在 UI 线程调用**（信号不是 `Send`）。下载完成后这一步会直接起更新脚本并退出
    /// 进程——替换 exe 必须由进程外的脚本来做，本进程已经被加载进内存了。
    pub fn apply_update_event(&mut self, ev: UpdateEvent) -> Option<crate::update::UpdatePrompt> {
        let mut prompt = None;
        match ev {
            UpdateEvent::CheckStarted => {
                self.update.busy.set(true);
                self.update.downloading.set(false);
                self.update.progress.set(-1.0);
                self.update.status.set("正在检查更新…".to_string());
            }
            UpdateEvent::UpToDate { latest } => {
                log::info!("检查更新：已是最新 {latest}");
                self.update.busy.set(false);
                self.update.downloading.set(false);
                self.update.status.set(format!("已是最新版本 {latest}"));
            }
            UpdateEvent::Available {
                latest,
                urls,
                notes,
            } => {
                log::info!(
                    "检查更新：发现新版本 {latest} -> {}（备用 {}）",
                    urls[0],
                    urls[1]
                );
                self.update.busy.set(false);
                self.update.downloading.set(false);
                self.update
                    .status
                    .set(format!("发现新版本 {latest}，已打开更新说明"));
                prompt = Some(crate::update::UpdatePrompt {
                    latest,
                    notes,
                    urls,
                });
            }
            UpdateEvent::CheckFailed { error } => {
                self.update.busy.set(false);
                self.update.downloading.set(false);
                self.update.status.set(format!("检查失败：{error}"));
                log::warn!("检查更新失败: {error}");
            }
            UpdateEvent::DownloadStarted => {
                // 点下「更新」后的第一帧反馈：按钮立刻换成进度条，不必等网络。
                self.update.busy.set(true);
                self.update.downloading.set(true);
                self.update.progress.set(0.0);
                self.update.status.set("正在下载… 0%".to_string());
            }
            UpdateEvent::DownloadProgress { received, total } => {
                // `total == 0`：服务端没给长度，只报已下载的量，进度条走不确定态。
                if total == 0 {
                    self.update.progress.set(-1.0);
                    self.update
                        .status
                        .set(format!("正在下载… {:.1} MB", received as f64 / 1_048_576.0));
                } else {
                    let p = (received as f32 / total as f32).clamp(0.0, 1.0);
                    self.update.progress.set(p);
                    self.update
                        .status
                        .set(format!("正在下载… {}%", (p * 100.0).round() as i32));
                }
            }
            UpdateEvent::Downloaded { path } => {
                self.update.progress.set(1.0);
                self.update
                    .status
                    .set("下载完成，正在重启以完成更新…".to_string());
                // 之后不再接受点击：进程马上就没了。
                self.update.busy.set(true);
                self.launch_installer(&path);
            }
            UpdateEvent::DownloadFailed { error } => {
                self.update.busy.set(false);
                self.update.downloading.set(false);
                self.update.progress.set(-1.0);
                self.update.status.set(format!("下载失败：{error}"));
                log::warn!("下载更新失败: {error}");
            }
            UpdateEvent::Launching => {
                self.update
                    .status
                    .set("更新脚本已启动，程序即将退出…".to_string());
            }
        }
        prompt
    }

    /// 把一次后台的 `temp/` 占用统计落到面板信号上。
    ///
    /// **只在 UI 线程调用**（`Signal` 不是 `Send`）——与 [`Self::apply_update_event`] 同一条纪律。
    /// 文案分档见 `ui::temp_usage::describe`（"尚未产生文件" / "暂无文件" / `44.1 MB（30 个文件）`）。
    pub fn apply_temp_usage(&mut self, usage: crate::core::temp_usage::TempUsage) {
        log::debug!(
            "临时目录统计：exists={} files={} bytes={}",
            usage.exists,
            usage.usage.files,
            usage.usage.bytes
        );
        self.temp_usage.apply(&usage);
    }

    /// 起替换脚本并退出本进程。失败时把状态行改成错误信息、放开按钮让用户重试。
    pub(crate) fn launch_installer(&mut self, zip: &std::path::Path) {
        // 必须先完成录制/按键/指针收尾，再启动 updater。否则 bat 的 taskkill 会在
        // 等待 moov 的同时强杀本进程，音频与视频仍可能留下缺索引文件。
        self.close_panel();
        self.prepare_for_exit();
        match crate::update::installer::install(zip) {
            Ok(bat) => {
                log::info!("更新脚本已启动，本进程退出让位：{}", bat.display());
                log::logger().flush();
                std::process::exit(0);
            }
            Err(e) => {
                log::error!("启动更新脚本失败: {e}");
                // 整行复位回「可重试」：About 页靠 `downloading` 切回「检查更新」按钮、
                // 靠 `progress >= 0` 显示进度条。只清 `busy` 会让按钮永久消失、进度卡 100%。
                self.update.busy.set(false);
                self.update.downloading.set(false);
                self.update.progress.set(-1.0);
                self.update.status.set(format!("启动更新脚本失败：{e}"));
            }
        }
    }

    // ─── 计时器───
    //
    // **快捷键即开关**（同录屏）：没有"启用"闸门，快捷键为空串即停用。状态用墙钟 `Instant`
    // 驱动（而非逐帧累加 raw_ms），因为覆盖层空闲时会 park 掉、帧与帧之间可能隔很久——
    // 逐帧累加会把这段时间漏掉，计时必然偏慢。
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::drawing::controller::DrawMode;
    use crate::runtime::tests_kit::*;

    /// 进入标注的边沿必须请求收起面板；退出不是边沿；hint 只报一次。
    #[test]
    fn entering_drawing_requests_panel_close_once() {
        let mut rt = drawing_only();
        assert!(!rt.take_panel_close_hint());
        rt.drawing.controller_mut().toggle(DrawMode::Screen, 0.0);
        rt.frame();
        assert!(rt.take_panel_close_hint(), "进入标注应请求收起面板");
        assert!(!rt.take_panel_close_hint(), "hint 只报一次");
        // 退出（跨过 0.5s 去抖）不该再请求。
        rt.drawing.controller_mut().toggle(DrawMode::Screen, 1.0);
        rt.frame();
        assert!(!rt.take_panel_close_hint(), "退出标注不是进入边沿");
    }

    /// 两个倒计时都要报，取**更早**的那个。
    ///
    /// 守的是"谁先命中就返回谁"那种写法：标注浮字还剩 2 秒、按键弹窗只剩 1 秒时返回标注
    /// 那个，按键弹窗就得在屏上多停 1 秒才被擦掉（它的淡出帧没人排）。
    #[test]
    fn earlier_of_the_two_deadlines_wins() {
        // ★ 判据是「**取更早的那个**」，不是「浮字恒为 2000ms」：从 `toggle` / `feed`
        // 到 `frame()` 之间的**真实耗时**会被 `raw_ms` 算进浮字的剩余量里（实测
        // 160~280ms —— 取决于首次读配置、加载键盘方案与工具栏资源的快慢），
        // 写死 1900 会随机器与冷热启动翻红（实测过 1838 与 1722 两个值）。
        // 于是两边各钉一侧的量级：30s 那组**上界 2000**（报成弹窗那一侧就是 bug），
        // 1s 那组上界 1000（浮字恒 2s，报成 2s 那侧就是 bug）。
        // 下界一律给 1 = 不设下界（`FrameDemand::After` 本就保证 ≥1）。
        for (fade_s, low, high, why) in [
            (
                30_u32,
                1_u32,
                2000_u32,
                "弹窗静置 30s，不该顶掉标注浮字的 2s",
            ),
            (1, 1, 1000, "弹窗静置 1s，应比标注浮字更早"),
        ] {
            let mut cfg = Config::default();
            cfg.keyboard_pet.enabled = false; // 显式关掉桌宠类型，本测只钉弹窗/浮字两路
            cfg.drawing.enabled = true;
            cfg.key_display.enabled = true;
            cfg.key_display.fade_delay = fade_s;
            let mut rt = Runtime::new(cfg);
            rt.drawing.controller_mut().toggle(DrawMode::Screen, 0.0);
            rt.feed(InputEvent::KeyDown {
                key: KeyCode::Char('a'),
                mods: Modifiers::default(),
                repeated: false,
                time_ms: 0,
            });
            rt.frame(); // 事件被击键回显消费（画面因此有变化）

            match rt.frame_demand() {
                FrameDemand::After(ms) => assert!(
                    (low..=high).contains(&ms),
                    "{why}：期望 {low}..={high}ms，实际 {ms}ms"
                ),
                other => panic!("{why}：应报出截止时刻，实际 {other:?}"),
            }
        }
    }

    /// 目录锁：`Drop` 释放，断言失败展开时也不会把锁留给下一次。
    struct UnlockDir(std::path::PathBuf);

    impl Drop for UnlockDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir(&self.0);
        }
    }

    /// ★ 回归：起安装脚本失败后，更新行必须回到「可重试」。
    ///
    /// `DownloadStarted` 把 `downloading` 置真（About 页据此把「检查更新」按钮换成进度条），
    /// `Downloaded` 再把进度钉到 100%。失败分支若只清 `busy`，按钮永久消失、进度条卡在
    /// 100%，用户只能重启程序才能重试。
    #[test]
    fn install_launch_failure_restores_the_retryable_update_row() {
        let mut rt = Runtime::new(Config::default());
        // 让 `install()` 同步失败：在 bat 的落地路径上放一个同名目录，`fs::write` 必报错。
        // 这同时是安全前提而不只是手段——脚本一旦真的启动，第一步就是 taskkill 本进程
        // 再把它拉起来，测试里绝不能走到那里。（不存在的 zip 挡不住：`install` 不碰 zip。）
        let bat = crate::update::installer::bat_path().expect("bat 路径");
        // 同一 target 目录可能有并发的 cargo test：一方删掉注入目录而另一方恰在写 bat，
        // 脚本就会被真的启动。整段注入用目录锁互斥。
        let lock = bat.with_extension("bat.test-lock");
        let mut waited_ms = 0;
        while std::fs::create_dir(&lock).is_err() {
            std::thread::sleep(std::time::Duration::from_millis(20));
            waited_ms += 20;
            assert!(
                waited_ms < 10_000,
                "等锁超时：{} 可能是上次中断的残留，删掉再跑",
                lock.display()
            );
        }
        let _unlock = UnlockDir(lock);

        match std::fs::symlink_metadata(&bat) {
            Ok(meta) if meta.is_dir() => {}
            Ok(_) => panic!("{} 有残留文件，先清掉再跑", bat.display()),
            Err(_) => std::fs::create_dir_all(&bat).expect("建同名目录"),
        }

        let _ = rt.apply_update_event(UpdateEvent::DownloadStarted);
        assert!(rt.update.downloading.get(), "前提：下载态已开始");
        let _ = rt.apply_update_event(UpdateEvent::Downloaded {
            path: std::env::temp_dir().join("curseen-no-such-update.zip"),
        });
        std::fs::remove_dir(&bat).expect("清理同名目录");

        assert!(
            !rt.update.downloading.get(),
            "安装启动失败后必须清 downloading：About 页靠它切回「检查更新」按钮"
        );
        assert_eq!(
            rt.update.progress.get(),
            -1.0,
            "失败后进度要收起，不能卡在 100%"
        );
        assert!(!rt.update.busy.get(), "失败后按钮不能继续置灰");
        assert!(
            rt.update.status.get().contains("启动更新脚本失败"),
            "保留错误文案，实际：{}",
            rt.update.status.get()
        );
    }
}

#[cfg(test)]
mod panel_size_tests {
    use super::*;

    /// 客户区物理 px 按**窗口 DPI** 逆换算成逻辑 dp（144 dpi = 1.5 倍）。
    #[test]
    fn logical_size_uses_window_dpi() {
        assert_eq!(panel_size_logical((1920, 1080), 144), (1280, 720));
        assert_eq!(panel_size_logical((800, 600), 96), (800, 600));
    }

    /// 再小也不许低于出厂下限（否则下次打开是"打不开的窗"）。
    #[test]
    fn logical_size_keeps_the_factory_floor() {
        assert_eq!(
            panel_size_logical((300, 200), 96),
            (crate::ui::panel::WIDTH, crate::ui::panel::HEIGHT)
        );
    }

    /// 工作区上限要扣掉窗口外框，且按窗口 DPI 换算（96 与 144 两档应得同一个逻辑上限）。
    #[test]
    fn fit_work_area_subtracts_frame_and_respects_dpi() {
        let at_96 = panel_size_fit_work_area((4000, 3000), (1920, 1040), (16, 39), 96);
        assert_eq!(at_96, (1904, 1001));
        let at_144 = panel_size_fit_work_area((5000, 4000), (2880, 1560), (24, 58), 144);
        assert_eq!(at_144, (1904, 1001));
    }

    /// 开窗安全网只封顶、不动合法尺寸与下限。
    #[test]
    fn clamp_to_work_area_caps_only_the_top() {
        assert_eq!(
            clamp_panel_size_to_work_area((4000, 3000), (1920, 1040), 96),
            (1920, 1040)
        );
        assert_eq!(
            clamp_panel_size_to_work_area((640, 480), (1920, 1040), 96),
            (640, 480)
        );
        assert_eq!(
            clamp_panel_size_to_work_area((100, 100), (1920, 1040), 96),
            (crate::ui::panel::WIDTH, crate::ui::panel::HEIGHT)
        );
    }

    #[test]
    fn tiny_work_area_never_forces_panel_larger_than_the_screen() {
        assert_eq!(
            clamp_panel_size_to_work_area((900, 800), (320, 240), 96),
            (320, 240)
        );
        let (w, h) = panel_size_fit_work_area((900, 800), (320, 240), (16, 39), 96);
        assert!(w <= 304 && h <= 201, "实际上限 {w}×{h}");
    }

    /// ★ 面板 diff 的 50ms 节流：apply_to 每帧读 148 次 Signal、每次深克隆；
    /// 人手调设置远低于 60Hz，节流省 2/3 开销，**且不漏任何信号读取**（不是版本表清单）。
    /// 首帧立即、窗口内跳过、超时补上——三条全钉死。
    #[test]
    fn panel_diff_is_throttled_but_never_loses_a_change() {
        use crate::ui::model::PanelModel;
        let mut rt = Runtime::new(Config::default());
        rt.panel = Some(PanelModel::from_config(&rt.config));
        // 测试里不写真实配置盘：把落盘防抖窗口钉成"刚存过"。
        rt.panel_last_save_ms = tick_ms();
        let before = rt.config.trail.trail_enabled;

        // 首帧：panel_apply_last_ms=0 → 必须立即 diff。
        rt.panel.as_mut().unwrap().trail_enabled.set(!before);
        rt.sync_panel();
        assert_ne!(rt.config.trail.trail_enabled, before, "首帧必须立即 diff");
        let applied_at = rt.panel_apply_last_ms;

        // 50ms 窗口内：再改信号不 diff（时间戳也不推进）。
        rt.panel.as_mut().unwrap().trail_enabled.set(before);
        rt.sync_panel();
        assert_ne!(
            rt.config.trail.trail_enabled, before,
            "节流窗口内不该重复 apply_to（省 148 次深克隆）"
        );
        assert_eq!(rt.panel_apply_last_ms, applied_at, "节流命中不能推进时刻");

        // 超时：下一拍补上，配置追平信号。
        rt.panel_apply_last_ms = applied_at.saturating_sub(PANEL_APPLY_INTERVAL_MS + 1);
        rt.sync_panel();
        assert_eq!(rt.config.trail.trail_enabled, before, "超时必须补 diff");
    }
}
