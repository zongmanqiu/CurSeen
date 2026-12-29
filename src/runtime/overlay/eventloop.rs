//! 覆盖层的主事件循环：`run_overlay` 建 windui `App`（子窗开控制面板、挂托盘）、
//! 分发通道消息与输入事件、250ms 对账（录制收尾 / 资产重扫 / 面板同步）与退出边界。
//!
//! ★ 与 `overlay/mod.rs` 的分工：那边是「窗口是什么」，这里只有「消息循环怎么跑」。
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::sync::mpsc::Receiver;

use windui::anim::request_repaint;
use windui::core::EventCtx;
use windui::geometry::Color;
use windui::platform::{overlay_is_parked, set_overlay_parked};

use crate::app::tray::create_tray;
use crate::app::UiMsg;
use crate::core::events::{InputEvent, KeyCode};
use crate::core::exit_policy::ExitPolicy;
use crate::core::gif_zone::HitZone;
use crate::core::hotkeys::{match_drawing, DrawingAction};
use crate::runtime::layer::{self, EscapeTarget, WorldMap};
use crate::runtime::{
    INPUT_WAKE_COVERED_BY_TRAIL, Runtime, MOUSE_INPUT_NEEDED, VK_MOUSE_ARMED,
    VK_MOUSE_MOVE_ARMED,
};

// 兄弟子模块同属本模块命名空间，glob 互引（未用不告警）。
use super::sync::*;
use super::textpanel::*;
use super::toasts::*;
use super::*;

/// 覆盖层窗口客户区在虚拟桌面里的原点（物理像素）。
///
/// ★ 补丁 103：覆盖层窗口可能被缩到桌宠那块（只有桌宠在画时），客户区原点便
/// 不再是虚拟屏原点 —— 「客户区物理坐标 → 世界物理坐标」必须现取，不能拍死。
/// `fallback` = 窗口铺满整块虚拟桌面时的原点。
fn overlay_client_origin(fallback: (i32, i32)) -> (i32, i32) {
    match windui::platform::overlay_content_region() {
        Some(r) => (r.x, r.y),
        None => fallback,
    }
}

/// 启动覆盖层（阻塞，直到应用退出）。
///
/// `input_rx` 来自 `InputHook::start()` 的配对端，由桥接线程转投 UI 通道。
pub fn run_overlay(runtime: Rc<RefCell<Runtime>>, input_rx: Receiver<InputEvent>) {
    // ★ 图标字体必须在 `App::new` 之前注册：渲染引擎在窗口创建时取一次快照。
    // 搜索框的放大镜（U+E71E）是私用区码位，DirectWrite 的系统 fallback 匹配不到，
    // 必须把 Segoe MDL2 Assets 显式注册成 PUA 回退字体（RuPix 同款做法）。
    register_icon_font();
    // 虚拟桌面矩形（物理像素，原点可能为负）。
    let vs = runtime.borrow().screen;
    // 几何换算的唯一出处。世界坐标（物理像素）→ 窗口本地逻辑坐标。
    let map = WorldMap::new(vs);
    let dpi = map.dpi();
    let scale = 1.0 / dpi;
    // ★ `scale` / `dx` / `dy`（dx/dy = 负的虚拟屏原点 × scale）**不再是启动期常量**：
    // `OverlayCanvas` 每帧用 canvas 自己的 `dpi_scale()` 反推（见其 `sync_view`），
    // 与光栅用的是同一个数。这里只留 `scale` 给下面的启动日志用。
    // ★ `App::new(title, w, h)` 收的是**逻辑 dp**，不是物理像素。旧实现把虚拟桌面
    // 的物理尺寸直接传进去，非 100% 缩放下窗口会大出 dpi 倍、整屏缓冲多占 dpi² 倍
    // （150% → 2.25×，200% → 4×）。尺寸只在 `WorldMap::logical_size()` 里算。
    let (vw, vh) = map.logical_size();

    // 工具面板按逻辑像素设计，绘制前要乘 DPI 换算成世界单位（世界单位 = 物理像素）。
    runtime.borrow_mut().drawing.set_ui_scale(dpi);

    log::info!(
        "覆盖层虚拟屏 {}x{} @ ({},{}) dpi={:.2} scale={:.4} 逻辑窗 {}x{}",
        vs.w,
        vs.h,
        vs.x,
        vs.y,
        dpi,
        scale,
        vw,
        vh
    );

    // ★ 补丁 103：首帧之前就把覆盖层的**内容区域**定下来。
    //
    // 区域取决于桌宠目标矩形的宽高比 → 宽高比来自皮肤的**场景尺寸** → 皮肤得先
    // 载入。否则第一帧会按"整窗"分配一份 7.9MB 的整屏后备缓冲（1080p），第二帧
    // 缩窗时那份缓冲才被释放 —— 峰值上去了，进程里还留着它的残账。
    {
        let mut rt = runtime.borrow_mut();
        rt.prepare_keyboard_pet_skin();
        let region = rt.overlay_content_region();
        windui::platform::set_overlay_content_region(Some(
            windui::platform::OverlayContentRegion {
                x: region.x,
                y: region.y,
                w: region.w,
                h: region.h,
            },
        ));
        log::info!(
            "覆盖层初始内容区域 {}x{} @ ({},{})",
            region.w,
            region.h,
            region.x,
            region.y
        );
    }

    let mut app = App::new(crate::platform::topmost::OVERLAY_TITLE, vw, vh)
        .position(vs.x, vs.y)
        .layered()
        .click_through()
        .tool_window()
        .no_activate()
        .bg(Color::TRANSPARENT);

    // UI 通道：输入桥接线程、更新线程与托盘都用它发意图；回调在 UI 线程落到 Runtime。
    //
    // 覆盖层当前的穿透态。翻转要调 `SetWindowLongPtrW` + `SetWindowPos`，而鼠标事件实测
    // 约 1000 条/秒都会走到这里，所以只在真的翻转时调一次（见 `sync_mouse_mode`）。
    let mouse_mode = Rc::new(Cell::new(MouseMode::Transparent));

    // ★ GIF 控件条当前**是否开着**。控件条是独立窗口，Runtime 里没有它的句柄，两边只能
    // 靠"闸门"同步：这里记着上一次同步后窗口的真实状态，`sync_gif_bar` 拿它跟
    // `gif_selection()` 对账，只在**状态翻转**时开/关窗（幂等，两个调用点都安全）。
    let gif_bar_open = Rc::new(Cell::new(false));

    // ★ 长截图控件条的是否开着（双条共存）：与 GIF 条同一条对账纪律，
    // 但是**独立的窗口**（各自的标题 / 标签 / 生命周期），互不牵连。
    let scroll_bar_open = Rc::new(Cell::new(false));

    // ★ 控件条上那颗键画的是图形（未上膛绿三角 / 上膛红圆），而**状态可能由别的窗口改变**
    // （全局快捷键、3 秒倒计时归零）—— 控件条自己收不到任何事件。这里记着上一次喂给它的
    // 状态，变了就让那一小块重画（`win_util::invalidate_by_title`）。
    let gif_bar_armed = Rc::new(Cell::new(false));

    let chan_rt = runtime.clone();
    let chan_gifbar = gif_bar_open.clone();
    let chan_scrollbar = scroll_bar_open.clone();
    let ui_tx = app.channel(move |ctx: &mut EventCtx, msg: UiMsg| {
        match msg {
            UiMsg::OpenPanel => {
                log::info!("收到 OpenPanel 意图，开窗");
                open_panel(ctx, &chan_rt);
            }
            UiMsg::Input(ev) => {
                // 空闲时没有帧在跑，新来的输入必须由这里踢一帧才画得出来。
                // 但全关时输入没有任何视觉后果，踢帧只会把持续的鼠标移动钉成空转
                // （见 `Runtime::input_needs_frame`）。两种例外仍需踢帧：
                // ① 正在捕获快捷键：按键要进 `frame()` 被 `try_capture_hotkey` 吃掉；
                // ② 标注/白板的"开启"快捷键（Alt+G / Alt+W）：画笔勾选着、但其它
                // 功能全关时 `input_needs_frame()` 为假，这条键进不了 `frame()`；
                // 勾选着才认这两个键并踢帧（★ 开关门控：未勾选时按了也没反应，
                // 唤醒条件与 `DrawingModule::handle_key` 的门控严格同源）。
                    let (wake, urgent) = {
                        let rt = chan_rt.borrow();
                    // ★ 开关门控：画笔未勾选时 toggle 快捷键不唤醒（与 handle_key ①
                    // 同一条件）——否则未勾选时按键会踢帧进 handle_key，虽然那里也拦
                    // 得住，但每按键白醒一帧、空耗整屏重绘。
                    let toggle = rt.config.drawing.enabled
                        && matches!(
                            &ev,
                            InputEvent::KeyDown { key, mods, .. }
                                if matches!(
                                    match_drawing(*key, *mods, &rt.config.drawing.hotkeys),
                                    Some(DrawingAction::ToggleScreen | DrawingAction::ToggleWhiteboard)
                                )
                        );
                    // 截图 / 录屏快捷键：即便所有可视化功能都关着、覆盖层处于 park 态，这条键
                    // 也得把帧唤醒——否则按下截图键毫无反应（覆盖层休眠时不消耗任何输入事件）。
                    let action = rt.action_hotkey_wakes(&ev);
                    let urgent = rt.is_capturing_hotkey() || toggle || action;
                    (rt.input_needs_frame() || urgent, urgent)
                };
                // ★ 浏览器源的活动鼠标特效已由覆盖层帧（约 30ms）续帧，输入会在那帧
                // 被 `frame()` 消费；若仍按输入即时 `request_repaint()`，62.5Hz 的鼠标流
                // 会把宿主钉回显示器刷新率，绕过 `overlay_frame_demand` 的 30ms 上限。
                // 只在此条件成立时抑制立即唤醒；窗口源、桌面源、快捷键/标注等 urgent
                // 输入路径仍即时唤醒。
                let wake_covered_by_live_animation = {
                    let rt = chan_rt.borrow();
                    !urgent && rt.input_wake_covered_by_trail_animation()
                };
                if wake && !wake_covered_by_live_animation {
                    // ★ park 态立即解除（修复：截图快捷键反馈延迟 ~0.6–1.2s）。
                    // park 态下 paint() 只渲进 scratch 不上屏；原先只能等 250ms 对账
                    // 周期解锁，反馈曲线前段整段丢失（帧差实测 0–600ms 无画面变化）。
                    // wake 本身就意味着“接下来有东西要画”，直接解锁并重绘。
                    if overlay_is_parked() {
                        set_overlay_parked(false);
                        log::info!("park 已由快捷键唤醒立即解除");
                    }
                    request_repaint();
                }
                // 面板快捷键：自己的低级键盘钩子通路，不吞键（`RegisterHotKey` 会让前台程序
                // 再也收不到这个组合）。
                let hit =
                    matches!(ev, InputEvent::KeyDown { .. }) && panel_hotkey_hit(&chan_rt, &ev);
                // ★ Esc 关贴图窗：只在没有更高优先级的 Esc 消费者时（见优先级表：
                // 文字输入窗 > 区域选择 > 面板 > 标注 > **选中的那张贴图**）。
                // 贴图窗是独立子窗且不抢焦点，Esc 到不了它自己，只能在这里派发。
                // 手势归 `ExitPolicy::PIN` 管（`core::exit_policy`）——贴图窗自己的
                // `on_event` 只处理双击/右键，Esc 这条通路在这里。
                //
                // ★★ 只关**选中的那一张**（用户口径："我选择了哪张图，Esc 就
                // 只取消哪张图"）。一张都没选中时 `escape_target` 落到 `None`，Esc 归还用户。
                if matches!(ev, InputEvent::KeyDown { key: KeyCode::Esc, .. })
                    && ExitPolicy::PIN.escape
                    && chan_rt.borrow().escape_target() == EscapeTarget::Pins
                {
                    let (target, locked) = {
                        let mut rt = chan_rt.borrow_mut();
                        let seq = rt.close_selected_pin();
                        // 关不掉只可能是"选中的那张被锁住了"。那种情况必须**说一声**：
                        // 静默失败的表现是"按了 Esc 一点反应都没有"，用户会以为键盘坏了
                        // （用户报"贴图后要允许 Esc 关闭"时撞的就是这个）。
                        let locked = seq.is_none() && rt.selected_pin_is_locked();
                        (seq, locked)
                    };
                    if let Some(seq) = target {
                        log::info!("Esc 关闭选中的贴图窗 #{seq}");
                        crate::platform::win_util::post_close_by_title(&layer::pin::pin_title(seq));
                    } else if locked {
                        log::info!("Esc 未关闭贴图窗：选中的那张已锁定");
                        chan_rt
                            .borrow_mut()
                            .notify_pin_locked_cannot_close();
                    }
                }
                // ★ Ctrl+S：把选中的那张贴图另存为 PNG。
                //
                // 为什么放在这里（而不是 `Runtime::frame` / `handle_action_key`）：保存
                // 对话框只能在 UI 线程且必须经 `defer_blocking` 延后执行，而通道回调本身
                // 就是 UI 线程的事件分发点；放进 frame 的话还得等下一帧才发得出去。
                // 按键**照常透传**（与所有快捷键同一纪律，见 `core::hotkeys` 的说明）——
                // 我们只额外做一次另存为，不吞掉用户的 Ctrl+S。
                if let InputEvent::KeyDown {
                    key,
                    mods,
                    repeated: false,
                    ..
                } = ev
                {
                    let selected = chan_rt.borrow().selected_pin();
                    if let Some(seq) = selected {
                        if crate::core::hotkeys::matches(PIN_SAVE_HOTKEY, key, mods) {
                            log::info!("Ctrl+S：另存为贴图 #{seq}");
                            let rt_save = chan_rt.clone();
                            ctx.defer_blocking(move || save_pin_as(&rt_save, seq));
                        }
                    }
                }
                chan_rt.borrow_mut().feed(ev);
                if hit {
                    // ★ toggle 而非 open（用户报「能开不能关」）：此前这里只有
                    // `open_panel`，第二次按下等于再开一次同名窗（`open_window` 对已开的
                    // 同名窗是无效动作），面板就再也收不回去。关窗走 `WM_CLOSE`
                    // （`post_close_by_title`）而不是销毁：`on_close_request` →
                    // `Runtime::close_panel` 负责最后那次调参落盘 + 采集窗口位置。
                    toggle_panel(ctx, &chan_rt);
                }
            }
            UiMsg::UpdateCheck => {
                chan_rt.borrow_mut().start_update_check();
            }
            UiMsg::Update(ev) => {
                // 只改状态，不碰窗口：面板上的状态行/进度条绑在信号上，`Signal::set` 自己会
                // 把面板标脏重绘（见 windui `signal.rs` 的失效通道）。
                let update_prompt = chan_rt.borrow_mut().apply_update_event(ev);
                // ★ **先对账脚本，再同步输入门**：新选中的复合脚本要先进实例，
                // 滚轮武装（`script_wheel_armed`）与"要不要帧"才问得准。
                // 此前顺序反了：选中 Scroll 脚本后的第一拍仍按旧实例判门，
                // 滚轮被钩子漏转发——用户报"Stardust Stream 感觉不到"。
                chan_rt.borrow_mut().sync_trail_if_stale();
                // ★ 立即同步鼠标输入门：`apply_update_event` 可能改了 VK 开关/穿透态，
                // 桥接线程每条鼠标事件都读 `MOUSE_INPUT_NEEDED` 原子，晚同步一帧就
                // 丢一整批点击（用户刚勾上「启用键盘」，接下来 ~250ms 的键帽点击
                // 全被桥接线程扔掉）。
                chan_rt.borrow().sync_input_gate();
                // ★ 立即解除 park：配置变更可能首次启用了 VK（或关闭了穿透），覆盖层
                // 此前因「什么都没开」处于 park 态（`paint()` 不被调用 → `frame()` 不执行
                // → `publish_hit_region()` 不执行 → 命中区永远为空 → 点键帽无反应）。
                // 这里主动 unpark，平台会在下一次消息循环里调 `paint()` → `frame()` →
                // `publish_hit_region()`，键帽从此可点击。
                if chan_rt.borrow().input_needs_frame() && overlay_is_parked() {
                    set_overlay_parked(false);
                    log::info!("配置变更：覆盖层解除 park（VK/拖尾/绘制等需要帧）");
                }
                if let Some(prompt) = update_prompt {
                    // 与脚本说明窗同款：窗是我们主动要开的，不该等下一次输入才出帧。
                    if overlay_is_parked() {
                        set_overlay_parked(false);
                    }
                    request_repaint();
                    let sender = chan_rt.borrow().ui_tx.clone();
                    crate::ui::update_window::open(ctx, prompt, sender);
                }
            }
            UiMsg::TempUsage(u) => {
                // 与上面的 `Update` 同形：只写信号，不碰窗口（`Signal::set` 自己会把面板
                // 标脏重绘）。★ 这里**不需要**解 park——统计的是设置页里的一张卡，那种
                // 时刻覆盖层本来就醒着；它也不改任何覆盖层状态。
                chan_rt.borrow_mut().apply_temp_usage(u);
            }
            UiMsg::ScriptDialog(spec) => {
                // 脚本请宿主开的模态窗（`ext:result` / `ext:input`）。工作线程把窗交给这里
                // 之后就阻塞在回复通道上等用户，UI 线程零等待（与旧的原生框逐字同一语义）。
                //
                // ★ 先解 park 再开窗：窗是**我们自己**决定时刻的界面变化，不该等下一次用户
                // 输入才出帧（同 `GifSelChanged` 那条纪律）。不解的话，功能全关时脚本弹的
                // 结果框要等 250ms 对账或鼠标动一下才现身。
                if overlay_is_parked() {
                    set_overlay_parked(false);
                }
                request_repaint();
                crate::ui::script_dialog::open(ctx, spec);
            }
            UiMsg::ScriptImage(spec) => {
                // 脚本回写贴图（`ext:set_image`）。像素是工作线程备好递过来的，**换图本身**
                // 必须落在这条线程：画布不是线程安全的，而且换图要顺带重建渲染对象、
                // 改窗口尺寸（`SetWindowPos` 会同步重入本窗的 paint）。
                //
                // ★ 这里**不动 park 状态**（与上面 `ScriptDialog` 那支不同）：换图自带的
                // `SetWindowPos` + `request_relayout` 已经把那张贴图窗标脏重排了，
                // 覆盖层不需要为它醒一次。回写的成败原样交回脚本线程，由脚本决定怎么显示。
                let r = crate::runtime::layer::pin::apply_script_image(spec.hwnd, (*spec.bitmap).clone());
                spec.reply(r);
            }
            UiMsg::StoreAction(action) => {
                // 在线脚本库：动作本身在后台线程跑，进展经 `UiMsg::Store` 回来。
                // 面板还没建好时（`panel == None`）也能跑——状态挂在 Runtime 上。
                // ★ 先求值再接错：`if let Err(e) = rt.borrow_mut().…` 会让 RefMut 活满整块，
                // 块内再 `borrow_mut()` 就是运行时 panic（本文件末尾的门禁专用测试盯着它）。
                let started = chan_rt.borrow_mut().start_store_action(action);
                if let Err(e) = started {
                    chan_rt.borrow_mut().store_report_refusal(e);
                }
            }
            UiMsg::Store(ev) => {
                chan_rt.borrow_mut().store_apply_store_event(ev);
                request_repaint();
            }
            UiMsg::Notice(text) => {
                // 脚本的短反馈（「正在运行：X」/「X 还在跑，这次忽略」）。与 `ScriptDialog`
                // 同一条 park 纪律：这句话时刻由触发它的那次按键决定，不能等下一次输入。
                // ★ 不新起计时器、不改帧门：显示期间 `input_needs_frame()` 已含
                // `action_notify.is_showing()`，淡出由既有的 `remain_ms` 排帧。
                if overlay_is_parked() {
                    set_overlay_parked(false);
                }
                chan_rt.borrow_mut().action_notice(&text);
                request_repaint();
            }
            UiMsg::GifSelChanged => {
                // ★ GIF 选框是在**区域选择窗**里确认的（`layer::region` 的 `confirm`
                // 直接调 `Runtime::confirm_snap`），那一刻覆盖层多半正 park 着：
                // 功能全关时它不为任何输入出帧，paint 只渲进草稿、不上屏。
                // —— 这就是"框完屏幕毫无反馈、要再按一次快捷键才出按钮"的根因
                // （用户报）。状态一变就由这条消息立刻解 park 并重绘，
                // 不等下一次用户输入、也不等 250ms 对账。
                if overlay_is_parked() {
                    set_overlay_parked(false);
                    log::info!("GIF 选框状态变化：覆盖层解除 park");
                }
                request_repaint();
            }
            UiMsg::GifTrimRequested => {
                // 与 `GifSelChanged` 同理：按按钮的是**控件条窗口**，开新窗得回到 UI 线程，
                // 这里只负责把覆盖层叫醒并让下面那段统一的开窗逻辑跑起来。
                if overlay_is_parked() {
                    set_overlay_parked(false);
                }
                request_repaint();
            }
            UiMsg::ShotEditChanged => {
                // ★ 与 `GifSelChanged` 逐字同一条理由：进入编辑态是**区域选择窗**在调
                // `Runtime::confirm_snap`，覆盖层此刻多半正 park 着（用户可能没开任何
                // 需要出帧的功能）。不主动踢一脚的话，编辑界面（底图 + 选区外压暗 +
                // 跟随选区的工具栏）要等到下一次自然唤醒（250ms 对账）才出现 ——
                // 用户看到的是"框完停在原地，过一会儿才突然变成编辑界面"。
                if overlay_is_parked() {
                    set_overlay_parked(false);
                    log::info!("进入截图编辑态：覆盖层解除 park");
                }
                request_repaint();
            }
            UiMsg::ScrollChanged => {
                // ★ 与 `GifSelChanged` 同理：长截图的采集是在**区域选择窗**确认的那一拍
                // 开始的（`confirm_snap` 提前返回 → `arm_scroll`），覆盖层此刻多半正
                // park 着。不踢这一脚，紫色采集边框要等 250ms 对账才上屏，而 250ms 内
                // 用户已经开始滚动了——边框迟到的窗口里抓到的帧是"没有提示"的，倒
                // 无害，但"框完毫无反馈"的手感已经足够让人怀疑按没按上。
                if overlay_is_parked() {
                    set_overlay_parked(false);
                    log::info!("长截图开始：覆盖层解除 park");
                }
                request_repaint();
            }
            UiMsg::SaveAsReady => {
                // ★ 「另存为」的最后一棒：图已经由 `Runtime` 离屏合成好了，这里只负责在
                // **UI 线程且事件分发完全返回之后**把原生对话框弹出来（`defer_blocking`
                // 的闭包就是这么跑的，见 `file_dialog` 模块头）。
                //
                // 为什么不在 `Runtime::frame()` 里就地弹：那时 `&mut Runtime` 还被借着，
                // 而模态对话框会抽消息 → 覆盖层的窗口过程回来再借同一份状态（windui
                // 铁律 6 的 `&mut` 别名）。所以只能绕这一圈消息。
                let rt_save = chan_rt.clone();
                ctx.defer_blocking(move || save_shot_as(&rt_save));
            }
        }

        // 文字工具的落点定了 → 开输入窗。同样要放在消息之后：落点是 `MouseDown` 在上一帧
        // 被 `begin_stroke` 记下的，`feed()` 那一刻模块还没看见它。
        // 点击总会带来后面几条消息（mouseup / 移动），所以这里不会漏。
        open_text_input(ctx, &chan_rt);

        // ★ 截图 / 贴图：快捷键帧里的整虚拟桌面冻结帧已就位（或贴图请求已入队）→ 开窗。
        // 区域选择窗全屏置顶（冻结帧 + 框选 + 遮罩 + 放大镜）；贴图窗无边框不抢焦点。
        // 注意：先 take 再开窗——Rust 2021 的 if-let 条件临时借用会存活到块尾，
        // 块内再 borrow 会 panic（RefCell already mutably borrowed，实测踩坑）。
        let snap_open = chan_rt.borrow_mut().take_snap_request();
        let pin_req = chan_rt.borrow_mut().take_pin_request();
        if snap_open {
            layer::region::open(ctx, &chan_rt);
        }
        // ★ GIF 控件条：**状态驱动**，不是边沿触发。
        // 以前这里读的是一次性的 `gif_bar_req`，而它只在"有 UI 消息"时才会被读到 ——
        // 确认选框的那条路径（区域选择窗的 `confirm` 直接调 `Runtime::confirm_snap`）
        // 根本不产生 UI 消息，于是控件条有时不出现；反过来，`gif_sel` 被快捷键清掉后
        // 老窗口还留在屏幕上，按钮点了毫无反应（用户报的三个症状同源）。
        // 现在只看 `gif_selection()`：开着就开窗、收起就关窗，两个调用点都幂等。
        sync_gif_bar(ctx, &chan_rt, &chan_gifbar, &chan_scrollbar);
        // ★ GIF 裁剪窗：同样走"取走意图 → 开窗"，与 250ms 对账共用 `open_gif_trim`。
        // 先把意图取进局部变量再判：`if let` 会让条件里的 `RefMut` 临时量活到整个块结束
        // （Rust 2021 的规则，本项目在 `pin_req` / `take_rec_toast` 两处踩过），而
        // `open_gif_trim` 内部还要再借一次。
        let trim_req = chan_rt.borrow_mut().take_gif_trim_request();
        if let Some(what) = trim_req {
            open_gif_trim(ctx, &chan_rt, what);
        }
        if let Some(req) = pin_req {
            open_pin(ctx, &chan_rt, req);
        }

        // ★ 进入标注模式时自动收起控制面板（修复：面板开着 → 标注输入挂起 + 覆盖层
        // 保持穿透，标注「进得去、动不了、退不出」）。hint 由 Runtime 在进入边沿
        // 置位（`Runtime::frame`），这里消费：面板是独立顶层窗口，只有 UI 线程能
        // 投递 WM_CLOSE。走 WM_CLOSE 而不是 DestroyWindow：`on_close_request` 里的
        // 收尾（改动落盘）照常执行。面板没开着时 hint 就地作废（take 已取走）。
        let hint = chan_rt.borrow_mut().take_panel_close_hint();
        if hint && chan_rt.borrow().panel_open() {
            log::info!("进入标注模式，自动收起控制面板");
            crate::platform::win_util::post_close_by_title(crate::ui::panel::TITLE);
        }

        // ★ 录制成功 → 桌面右下角提示窗（含「打开文件夹」入口，用户手动关闭）。
        let toast = chan_rt.borrow_mut().take_rec_toast();
        if let Some(path) = toast {
            open_rec_toast(ctx, &chan_rt, path, vs, dpi);
        }
    });

    // 把通道交给 Runtime：更新线程要用它把结果送回 UI 线程。
    runtime.borrow_mut().set_ui_tx(ui_tx.clone());
    // 宿主状态文件：MCP `host_status` 靠它判断"宿主在不在、上次资产重扫是什么时候"。
    // 只在启动/资产变化/面板开关时写，不跑心跳。
    runtime.borrow().write_host_state();
    // ★ 同一份通道再交给**进程级总线**（`core::ui_bus`）：脚本层拿不到 `Runtime`
    // （分层是 `core ← platform ← scripting ← … ← runtime`），而 `ext:result` / `ext:input`
    // 必须能说"请 UI 线程替我开一扇窗"。总线里存的只是"怎么把一条 UiMsg 送出去"这个闭包
    // ——`core` 禁依赖 windui（`build/layering_scan.py` 第 2 条：可测性红线），所以 windui
    // 的 `Sender` 留在本层、只以闭包捕获的形式下去。拿不到总线时 `ui_bus::dialog` 返回
    // `Unavailable`，调用方退回原生框——覆盖层起来之前和单测里的裸 Runtime 就是这种环境。
    {
        let bus_tx = ui_tx.clone();
        crate::core::ui_bus::install(move |msg| bus_tx.send(msg).is_ok());
    }

    // ★ 脚本目录监听：`assets/` 一有变化（放入 / 删除 / 解压出来）就置一个脏标记，
    // 真正的重扫在 250 ms 对账里做（`refresh_assets_if_changed`）——不需要重启，
    // 也不需要"刷新"按钮。监听线程阻塞在内核里等事件，空闲零 CPU。
    {
        // 整个 `assets/`：拖尾/悬浮标/点击效果脚本、虚拟键盘方案、声音文件都在这棵树下。
        let dir = crate::core::paths::asset_dir("");
        crate::platform::dir_watch::watch_dir(&dir, "assets");
    }

    let tray = create_tray(ui_tx.clone());

    // 单实例：二次启动（用户又双击了一次 exe）不再起第二套覆盖层与钩子——否则会双重特效、
    // 双重音效。windui 用内核命名 Mutex 判定（进程退出自动释放，不会留残渣），并把二次
    // 实例的 argv 转发给首实例、让二次实例的 `run()` 立即返回；我们只需把"又启动了一次"
    // 翻译成"打开控制面板"。
    // app_id 必须与 [`crate::APP_ID`] 一致（理由见那里的注释）。
    let single_tx = ui_tx.clone();
    let app = app.single_instance(crate::APP_ID, move |_argv| {
        log::info!("检测到二次启动，转交首实例：拉起控制面板");
        let _ = single_tx.send(UiMsg::OpenPanel);
    });

    // 周期对账：面板 → 配置（含落盘）、缓冲休眠状态、覆盖层 z 序。见 `PANEL_POLL` 的说明。
    let poll_rt = runtime.clone();
    let poll_mode = mouse_mode.clone();
    let poll_gifbar = gif_bar_open.clone();
    let poll_scrollbar = scroll_bar_open.clone();
    let poll_bar_armed = gif_bar_armed.clone();
    // ★ 长截图控件条的图标对账（与上面 `poll_bar_armed` 同一纪律）：快捷键也能
    // 启停长截图，控件条自己收不到事件，状态跳变时要让它重画。
    let poll_bar_armed_scroll = Rc::new(Cell::new(false));
    // ★ 控件条几何对账的"上次目标矩形"：选框每移动/缩放一次，就把它跟新 `bar_rect`
    // 比对，变了才 `SetWindowPos` 追过去（见 `sync_gif_bar_geometry`）。初始值取一个
    // 不可能与真实 `bar_rect` 相等的哨兵，保证选框刚落定后的第一拍必然触发一次对齐。
    let poll_bar_last = Cell::new((i32::MAX, i32::MAX, i32::MAX, i32::MAX));
    // 长截图条自己的一份（两条流各自独立对账，见双条共存）。
    let poll_scroll_last = Cell::new((i32::MAX, i32::MAX, i32::MAX, i32::MAX));
    let mut keeper = crate::platform::topmost::TopmostKeeper::new();
    // ★ 我们自己的工具窗也要一起守（控件条）：`Window::new` 建的普通窗**不带**
    // `WS_EX_TOPMOST`，被任何抬到前面的窗口盖住就等于功能消失（用户报告）。
    // GIF 裁剪窗是普通编辑窗，不守（用户决定：与屏幕效果无关，不该置顶）。
    // 标题在这里喂进去而不是在 `topmost` 里 `use`：platform 不能反向依赖 runtime。
    //
    // ★ 画中画放大窗（`pip_window`）也在这个名单里：它虽然自带 `WS_EX_TOPMOST`，但
    // "在置顶带里"和"在置顶带最上面"是两件事——后来者会插到它上面（《踩坑记录》的控件条
    // 踩过同一条坑）。不守的表现就是"放大镜开着忽然看不见了"。
    keeper.guard_aux(vec![
        layer::gif_bar::BAR_TITLE,
        // ★ 长截图控件条（双条共存）：独立窗口，同样要守。
        layer::gif_bar::SCROLL_BAR_TITLE,
        // ★ 区域选择窗的鼠标放大镜：同样自带 `WS_EX_TOPMOST`，同样要守（理由同上）。
        // 它只在框选期间存在，`FindWindowW` 找不到时守护这条是空转，无害。
        layer::region_magnifier::REGION_MAG_TITLE,
        crate::platform::pip_window::PIP_WINDOW_TITLE,
        // ★ 全屏放大窗：与画中画同一个类、不同标题（同名会让 `FindWindowW` 只找到
        // 其中一个，见 `FULLSCREEN_WINDOW_TITLE` 上的注释）。
        crate::platform::pip_window::FULLSCREEN_WINDOW_TITLE,
        // ★ 脚本文本窗**不在**这份名单里：它的标题就是脚本给的名字（动态），
        // 而守护按标题找窗，动态标题守不住。不守也不会被压住——那扇窗 `.owned(true)`
        // 挂在覆盖层名下，Win32 里 owned 窗恒在其 owner 之上，覆盖层自己正被守护抬着。
    ]);
    let app = app.on_interval(PANEL_POLL, move |ctx| {
        poll_rt.borrow_mut().sync_ui();
        // ★ 长截图 250ms 兜底：工作线程自行收工（滚到底 / 画布满 / 抓屏失败）时在这里
        // 交付——用户停手后可能再没有输入消息，快捷键那条路不会跑。刚结束的这一拍
        // 补一次重绘，把紫色边框抹掉（浮字自己会续帧淡出）。
        let scroll_done = {
            let mut rt = poll_rt.borrow_mut();
            let a = rt.poll_scroll();
            let b = rt.poll_scroll_finish();
            a || b
        };
        if scroll_done {
            ctx.mark_dirty_all();
        }
        // ★ 配置刚被面板改动过：补一帧把新配置画出来。
        // 悬浮标这类"静态跟随"特效的续帧判据是"光标移动了没"——改完参数那一刻光标
        // 多半停在面板上没动，帧门返回 `Idle`，而分层窗帧间不清缓冲，屏上就一直留着
        // 改动前那一帧（用户报"细分刻度有时起作用有时不起作用"）。这里踢一脚，
        // 那一帧会按新参数重画；`frame()` 末尾会清掉这个请求，不会反复踢。
        // ★★ 必须用 `ctx.mark_dirty_all()`，不能用 `windui::anim::request_repaint()`：
        // 后者只是置一个"本帧有动画请求"的线程局部位，**由下一次 `paint()` 末尾收割**
        // ——在定时器回调里（不在绘制中）调它，没有任何东西被调度，`InvalidateRect`
        // 那条路要靠回调返回值 `repaint` 才走得通（win32 `apply_app_effects`：
        // `if repaint || dirty { 所有窗口 InvalidateRect }`）。也就是说**只有
        // `res.repaint = true` 才会真的排一次 WM_PAINT**，而置它的是 `EventCtx` 的
        // `mark_dirty*`。此前用错函数 → 改完悬浮标参数后覆盖层根本不出帧，屏上一直
        // 留着改动前那一帧（用户报"细分刻度有时起作用有时不起作用"——生效与否取决于
        // 改完有没有碰鼠标，鼠标一动才有通道 `WM_APP_WAKE` 顺手踢一帧）。
        if poll_rt.borrow_mut().take_overlay_repaint_hint() {
            ctx.mark_dirty_all();
        }
        // 穿透对账（兜底）：进/出标注模式的消息通路万一漏了一条（比如快捷键在覆盖层
        // 之外的窗口被吞掉），这里 250ms 内必定纠正回来。判据本身幂等，稳定时不调 API。
        sync_mouse_mode(ctx, &poll_rt, &poll_mode);
        // 全局置顶策略（`Config::overlay`，勾一次对**所有**功能生效）→ z 序守护。
        // «全屏避让»：前台全屏时覆盖层让位（出厂勾上）。取消勾选 = 直播/录屏演示时覆盖层
        //（含拖尾/击键回显/虚拟键盘）压在全屏画面上。只压**全屏**让位；系统弹窗/菜单仍留其上。
        let avoid_fullscreen = poll_rt.borrow().config.overlay.avoid_fullscreen;
        keeper.set_avoid_fullscreen(avoid_fullscreen);
        // ★ 「总在最上」→ z 序守护的**夺回**分支。
        // 之前这一位没有任何消费者：配置里有、面板上有勾选框、也能落盘，
        // 但守护恒把覆盖层插回置顶带顶部 —— 勾不勾都一样，是个死字段。这里接上：
        // 关掉 = "普通置顶"（不跟别的置顶窗抢），开 = 被压住就夺回来。
        let always_on_top = poll_rt.borrow().config.overlay.always_on_top;
        keeper.set_always_on_top(always_on_top);
        // ★ 有 GIF 选框时**不让位**（全屏避让临时失效）：边框画在覆盖层上，让位就等于
        // 用户看不见自己在录哪一块；而且录制期本来就该"特效与边框可见"（拖尾要被录进
        // 产物）。选框一收立刻回到常规让位语义。
        //
        // ★★ 截图**编辑态**同理，而且更硬：整个编辑界面（冻结帧 + 压暗 + 选框 + 工具栏）
        // 都画在覆盖层上，让位就是"用户看不见自己在改什么"——他会以为程序卡了。用户在
        // 编辑一张截图时，前台是什么全屏应用与他无关（那张被编辑的画面是**冻结帧**，
        // 不是活的屏幕）。
        let gif_sel = poll_rt.borrow().gif_selection().is_some();
        // ★ 「不让位」的判据比 `gif_sel` 宽：加上截图编辑态（理由见上）。
        let no_yield = gif_sel || poll_rt.borrow().shot_edit_active();
        keeper.set_suppress_yield(no_yield);
        // ★ 控件条那颗键的图形要跟着状态换（绿三角 ↔ 红圆）。状态可能由别的窗口改变
        // （全局快捷键 / 倒计时归零），控件条收不到事件 ⇒ 状态变化时让它重画一次。
        // 只在**跳变**时发：稳定时一次 API 都不调。
        let armed = poll_rt.borrow().gif_armed();
        if armed != poll_bar_armed.get() {
            poll_bar_armed.set(armed);
            if gif_sel {
                crate::platform::win_util::invalidate_by_title(layer::gif_bar::BAR_TITLE);
            }
        }
        // 长截图条同款（快捷键启停时条收不到事件）：绿三角 ↔ 红圆。
        let scroll_armed = poll_rt.borrow().scroll_active();
        if scroll_armed != poll_bar_armed_scroll.get() {
            poll_bar_armed_scroll.set(scroll_armed);
            if poll_rt.borrow().scroll_bar_selection().is_some() {
                crate::platform::win_util::invalidate_by_title(layer::gif_bar::SCROLL_BAR_TITLE);
            }
        }
        // ★ 控件条跟随选框（位置 + 宽度）：选框会被 8 点/边框拖动缩放，而控件条在
        // `open()` 时只定过一次位。当选区变化导致 `bar_rect` 的期望矩形变了，就把条
        // 追过去。幂等——没变时一次 API 都不调。
        sync_gif_bar_geometry(&poll_rt, &poll_bar_last, &poll_scroll_last);
        // z 序守护（补丁 014）：`WS_EX_TOPMOST` 只保证"在置顶带里"，不保证带内靠前——
        // 于我们创建/被抬起的置顶窗口会压在我们上面，拖尾就被盖住（实测墨迹归零，
        // 而 CPU 照旧，说明只是看不见）。这里每 250ms 对账一次，必要时把自己插回顶部；
        // 前台是全屏应用/游戏时主动让位。详见 `platform/topmost.rs` 的模块说明。
        // ★ 覆盖层休眠时只守工具窗、不碰覆盖层：屏上没有任何覆盖层像素，
        // 抬它没有收益，反而会和 Quicker 等置顶窗每 250ms 抢一次 z 序。
        keeper.reconcile(overlay_is_parked());
        // ★ 休眠态下补一次模块对账（配置版本变了才真干活）。放在读帧门**之前**：
        // 新勾上一个复合脚本时，"它到底要不要覆盖层的帧"只有同步进实例才知道，而
        // 同步平时挂在 `tick()` 里、休眠时根本不跑（详见 `Runtime::sync_trail_if_stale`）。
        poll_rt.borrow_mut().sync_trail_if_stale();
        // ★★ 同样要在这里补一次"开关关闭 → 停掉进行中任务"的对账，且**必须在读帧门
        // 之前**。理由与上面那条同源、后果更严重：`reclaim_disabled_modules` 平时挂在
        // `frame()` 里，而 `frame()` 只在 `paint()` 中被调 —— 覆盖层一旦 park，它一次
        // 都不跑。计时器正是这个形状：用户关掉开关时若覆盖层已经 park（屏幕上什么
        // 都不闪，恰恰是最可能 park 的场景），边沿就永远检测不到，计时器会一直跳到
        // 用户重启程序为止（用户报的就是这个）。
        poll_rt.borrow_mut().reclaim_disabled_modules();
        // 内存自省（`runtime::mem_stats`）：把"渲染两层位图缓存实际占多少"与"桌宠模块
        // 持有多少位图"发布出去，供探针（`examples/mem_probe.rs`）与外部脚本随时读。
        // 放在 250ms 对账里而不是每帧：统计要遍历模块持有的全部位图并去重，每帧做
        // 是白开销（而内存变化本来就是秒级以上的量）。
        {
            let (img, scale) = crate::runtime::render::cache_bytes();
            let pet = poll_rt.borrow().keyboard_pet.retained_bytes();
            crate::runtime::mem_stats::publish(img + scale, pet);
        }
        // 覆盖层缓冲休眠（补丁 007）：分层覆盖层是整屏的，DIB section（tiny-skia 直接
        // 画进 DIB 内存，只有这一份缓冲）按面积线性增长——1080p 约 8.3 MB、4K 约 33 MB。
        // 功能全关时一个像素都不用画，那份缓冲纯属浪费（曾占 CurSeen 空载私有内存的
        // 60%，旧双缓冲架构时代实测 24MB/4K≈100MB；更正为现行单 DIB 数字）。
        // 用对账而不是"开关回调里通知一次"：开关可能来自面板、托盘、全局快捷键，也可能来自
        // 用户手改配置文件——逐个埋点迟早漏一条。
        let want_park = !poll_rt.borrow().input_needs_frame();
        if overlay_is_parked() != want_park {
            set_overlay_parked(want_park);
            // 平台在定时器回调后会 InvalidateRect，这一帧就是过渡帧：休眠那次要把窗口
            // 刷成全透明再释放缓冲（否则最后呈现的一帧会永久留在屏上），唤醒那次要重建
            // 缓冲并画上内容。
            if want_park {
                // ★ 进入休眠的这一刻补一次延迟裁剪。**释放不等于回落**：缓冲刚被
                // `DeleteObject` / `drop` 掉，那些页仍挂在进程工作集里，任务管理器
                // 的"内存"数字不会自己变小 —— 实测休眠后私有工作集仍有 10.29 MB，
                // `EmptyWorkingSet` 之后落到 0.82 MB（`examples/mem_probe.rs` idle 档）。
                // 只在**进入**休眠这条边沿上裁：唤醒后马上要连续出帧，裁了等于制造
                // 一次缺页风暴。
                crate::platform::working_set::request_trim_soon();
            }
        }
        // ★ 空闲工作集回收：进入休眠的边沿只裁一次，可用户可能一连几小时
        // 什么都不做——期间页面会被系统/别的事件重新带回工作集，数字又慢慢爬回十几 MB。
        // 这里在"真闲着"时补一拍低频对账：休眠 + 控制面板关 + 剪贴板面板关 + 区域放大镜
        // 不在屏 + 已静置 15s + 体积超阈值，才请求整理（判据与节流全在 `working_set`）。
        let idle_eligible = overlay_is_parked()
            && !poll_rt.borrow().panel_open()
            && !crate::platform::clipboard_history::panel_visible()
            && !poll_rt.borrow().region_magnifier.is_shown();
        crate::platform::working_set::idle_tick(idle_eligible);
        // ★ GIF 控件条兜底（与通道回调同一逻辑，见 `sync_gif_bar`）：`GifSelChanged`
        // 消息通路万一没送达（覆盖层尚未起、`ui_tx` 还没装上），这里 250ms 内补上，
        // 保证"框好选框"与"控件条出现"之间不会无限期地差一拍。
        sync_gif_bar(ctx, &poll_rt, &poll_gifbar, &poll_scrollbar);
        // 裁剪窗的 250ms 兜底：与控件条同一理由（通道回调只在有 UI 消息时跑）。
        let trim_req = poll_rt.borrow_mut().take_gif_trim_request();
        if let Some(what) = trim_req {
            open_gif_trim(ctx, &poll_rt, what);
        }
        // 收面板的 250ms 兜底（与通道回调同一逻辑）：进入标注时面板还开着，而此后
        // 可能再没有输入消息（用户手不在鼠标上），没有这条兜底面板就不会收起。
        let hint = poll_rt.borrow_mut().take_panel_close_hint();
        if hint && poll_rt.borrow().panel_open() {
            log::info!("进入标注模式（定时器兜底），自动收起控制面板");
            crate::platform::win_util::post_close_by_title(crate::ui::panel::TITLE);
        }
        // ★ 贴图窗的 250ms 兜底：通道回调只在有 UI 消息时跑，而"截图并贴图"是在区域窗
        // 里确认的——拖拽松手可能是用户在这一轮交互里的最后一条消息。这一条保证贴图窗
        // 最迟 250ms 内出现（鼠标还在动时通常 <20ms）。
        //
        // ★★ 先 take 再 open（**不是** `if let Some(req) = poll_rt.borrow_mut()...`）。
        // `if let` 的 scrutinee 临时量活到**整个 if-let 语句结束**（Rust 2021 的经典坑），
        // 于是块内 `open_pin()` 再 `borrow_mut()` 就会撞上 RefCell 重入 → panic。
        // 实测崩溃现场（build/log/curseen-20260917.log:127）：
        // `[FATAL] panic: RefCell already borrowed at src\runtime\overlay.rs:332:24`
        // 调用栈在 `NtUserDispatchMessage → CallWindowProcW` 里 —— 定时器回调期间。
        // 触发条件是竞态：消息通路（下文 UiMsg::Input 分支）通常先取走请求，只有
        // "区域窗松手后不再有 UI 消息"时这一条才抢到，故表现为"多点几次才崩"。
        let pin_req = poll_rt.borrow_mut().take_pin_request();
        if let Some(req) = pin_req {
            open_pin(ctx, &poll_rt, req);
        }
        // ★ 脚本目录变化：监听线程只置标记，重扫在这里做（250ms 自然合流）。
        if poll_rt.borrow_mut().refresh_assets_if_changed() {
            request_repaint();
        }
        // ★★ 录制收尾结论的 250ms 兜底（用户报「录完很久才弹提示」）：
        // `consume_finished_recordings()` 挂在 `frame()` 里，而 `frame()` 只在 paint 中跑。
        // 按停止后「已停止录制，正在保存…」浮字只撑 2 秒，淡出即 `frame_demand() == Idle`
        // ⇒ 覆盖层不再出帧；`rec_finishing` 只是让 `input_needs_frame()` 为真（**不 park**），
        // 并不等于「继续出帧」。收尾只要比浮字慢，结论就卡在 `REC_FINISH_NOTICES` 槽位里，
        // 直到用户下一次动鼠标 / 按键踢出一帧才被消费 —— 延迟多长全看用户何时有输入。
        // 250ms 对账是这段空窗里唯一还在跑的通路：这里补一次消费，产物落盘后最迟
        // 250ms 出提示窗。`take_finished_recordings()` 取过即无，与 `frame()` 快路径并存
        // 不重复；`take_rec_toast()` 必须在它之后，同拍就能取到刚登记的提示窗请求。
        if poll_rt.borrow_mut().consume_finished_recordings() {
            // 失败 / 中断那一支会 show 反馈浮字，需要一帧把它画出来；成功支只登记 toast，
            // 紧接着下面同拍就开窗。只在真消费到结论时踢这一帧，空闲零额外开销。
            request_repaint();
        }
        // ★ 录制成功提示窗的 250ms 兜底：停止快捷键之后可能再没有输入消息
        // （用户手已离开键盘），通道回调那条路不会跑，这里保证提示窗最迟 250ms 内出现。
        let toast = poll_rt.borrow_mut().take_rec_toast();
        if let Some(path) = toast {
            open_rec_toast(ctx, &poll_rt, path, vs, dpi);
        }
    });

    // ★ 鼠标穿透态的**事件路径**对账（见 `MOUSE_POLL` 说明）：GIF 选框确认是经
    // `app.channel` 消息走到的，而通道回调里 `set_click_through` 的 window_op 会被
    // windui 丢弃——穿透翻转只能在 interval（事件路径）里落地。短周期保证选框确认后
    // 下一拍就把 `WS_EX_TRANSPARENT` 清掉，8 点/边框立即可拖。状态稳定时幂等提前返回，
    // 不产生平台调用。
    let mouse_rt = runtime.clone();
    let mouse_mode_cell = mouse_mode.clone();
    let app = app.on_interval(MOUSE_POLL, move |ctx| {
        sync_mouse_mode(ctx, &mouse_rt, &mouse_mode_cell);
    });

    // ★ 直播图层窗：30ms 轮询只做两件事 —— 开关/置顶对账，以及**排空**覆盖层
    // 留下的直播帧脏标记（生产侧 = `frame.rs::render()` 真的重算了一遍
    // `live_draw_list`）。它**不**再无条件 `mark_dirty_all()`：那样即便键盘一动不动，
    // 覆盖层与合成窗也按 30fps 各画一整块 1920×1080（零输入窗口实测中位：开着路由
    // 单核 26%，关掉路由 0%），把「静止零功耗」这条既有语义吃掉了。要不要出帧，
    // 交回帧门 `frame_demand()` —— 虚拟键盘的按住/淡出本来就在它的续帧名单里。
    let live_rt = runtime.clone();
    // ★ 每个模块各自一套窗口/服务状态与对账，互不共享。
    // 键盘那套保持原变量名语义（零回归）；桌宠那套独立。
    let live_open: Rc<Cell<bool>> = Rc::new(Cell::new(false));
    let live_styled: Rc<Cell<bool>> = Rc::new(Cell::new(false));
    let live_seen_pos: Rc<Cell<(i32, i32)>> = Rc::new(Cell::new((-1, -1)));
    let live_shape: Rc<Cell<Option<layer::live_window::Shape>>> = Rc::new(Cell::new(None));
    let live_beat: Rc<Cell<u8>> = Rc::new(Cell::new(0));
    let live_box: Rc<Cell<u64>> = Rc::new(Cell::new(0));

    // 一个模块的一拍对账：窗开关 + 浏览器源服务 + 脏帧发布 + 跨窗失效。
    fn live_beat_once(
        ctx: &mut EventCtx,
        rt: &Rc<RefCell<Runtime>>,
        target: layer::LiveTarget,
        open: &Cell<bool>,
        styled: &Cell<bool>,
        shape: &Cell<Option<layer::live_window::Shape>>,
        beat: &Cell<u8>,
        seen_pos: &Cell<(i32, i32)>,
        live_box: &Cell<u64>,
        last_publish: &Cell<Option<std::time::Instant>>,
        idle_tick: bool,
    ) {
        let idle_browser_only = {
            let r = rt.borrow();
            let s = target.settings(&r);
            use_idle_live_tick(
                s.browser_active(),
                s.window_active(),
                r.input_is_idle_now(),
            )
        };
        if idle_browser_only != idle_tick {
            return;
        }
        #[cfg(feature = "probe-metrics")]
        let _stage = crate::runtime::probe_metrics::stage(
            &crate::runtime::probe_metrics::STAGE_LIVE_BEAT_NS,
            &crate::runtime::probe_metrics::STAGE_LIVE_BEAT_CALLS,
        );
        layer::live_window::sync(ctx, rt, target, open, styled, shape, beat, seen_pos);
        layer::web_out::sync(rt, target);
        layer::web_out::release_unused_gpu_slot(rt);
        // 脏标记排空后再跨窗失效：标记不会因节流而丢，收尾那一帧一定落地。
        // 跨窗失效只在有新帧且这路确实在用直播窗时做；浏览器源没有窗口，不能
        // 再每拍按标题枚举一次窗口（原来的无条件调用把空闲窗口也按 30fps 标脏）。
        let now = std::time::Instant::now();
        let (pending, browser_active, window_active, input_idle) = {
            let r = rt.borrow();
            (
                r.live_frame_pending_for(target).get(),
                target.settings(&r).browser_active(),
                target.settings(&r).window_active(),
                r.input_is_idle_now(),
            )
        };
        let due = idle_publish_due(last_publish.get(), now, input_idle);
        // 浏览器独走且输入空闲时，未到 40ms 的帧先留在 pending 里，下一拍再发；
        // 不能每拍都 clear，否则 15ms 的 idle 节拍里会连续吞帧，反而跌到 <20fps。
        let hold_for_idle = browser_active
            && !window_active
            && input_idle
            && !due;
        let produced = pending && !hold_for_idle;
        if produced {
            rt.borrow().live_frame_pending_for(target).set(false);
        }
        if produced {
            let resized = {
                let r = rt.borrow();
                if browser_active {
                    let out = layer::web_out::publish_from(&r, target);
                    last_publish.set(Some(now));
                    out
                } else {
                    None
                }
            };
            if let Some((w, h)) = resized {
                rt.borrow_mut().panel_set_live_size(target, w, h);
            }
        }
        // 浏览器源刚打开、但此刻静止（没有新帧）⇒ 至少先发一帧，否则页面一直白屏。
        // 页面报来新视口（改来源宽高 / 首次连上）同样要重出：帧尺寸跟着视口走。
        {
            let resized = {
                let r = rt.borrow();
                let frames = r.web_frames_for(target);
                let epoch = frames.box_epoch();
                let box_changed = epoch != live_box.get();
                if box_changed {
                    live_box.set(epoch);
                }
                if target.settings(&r).browser_active()
                    && (!frames.has_frame() || box_changed)
                {
                    let out = layer::web_out::publish_from(&r, target);
                    last_publish.set(Some(std::time::Instant::now()));
                    out
                } else {
                    None
                }
            };
            if let Some((w, h)) = resized {
                rt.borrow_mut().panel_set_live_size(target, w, h);
            }
            // 浏览器源的「首帧 / 视口变化」由 publish_from 自己出帧；这里没有窗口要标脏。
        }
        // ★ 直播窗必须从外面标脏：App 级 interval 的 mark_dirty_all 只 InvalidateRect
        // 主窗，合成窗收不到 WM_PAINT（同 gif_bar 的做法，按标题跨窗失效）。只在
        // 有新帧且窗口源启用时触发，否则轮询本身会变成 30fps 的空转重绘。
        if live_window_needs_repaint(produced, window_active) {
            crate::platform::win_util::invalidate_by_title(target.title());
        }
    }

    let last_publish: Rc<Cell<Option<std::time::Instant>>> = Rc::new(Cell::new(None));
    let idle_live_rt = Rc::clone(&live_rt);
    let idle_open = Rc::clone(&live_open);
    let idle_styled = Rc::clone(&live_styled);
    let idle_shape = Rc::clone(&live_shape);
    let idle_beat = Rc::clone(&live_beat);
    let idle_seen_pos = Rc::clone(&live_seen_pos);
    let idle_box = Rc::clone(&live_box);
    let idle_last_publish = Rc::clone(&last_publish);

    let app = app.on_interval(
        std::time::Duration::from_millis(layer::live_window::LIVE_POLL_MS),
        move |ctx| {
            // 统一键盘只有一个直播目标：当前呈现（仅键盘 / 键盘+Tee）都经
            // `live_draw_list` 输出，旧版第二路桌宠直播目标已退役。
            live_beat_once(
                ctx, &live_rt, layer::LiveTarget::VirtualKeyboard,
                &live_open, &live_styled, &live_shape, &live_beat, &live_seen_pos, &live_box,
                &last_publish, false,
            );
        },
    );
    // 浏览器源独走且输入空闲时，另起 15ms 节拍并限到约 20fps（40ms 发布间隔）；
    // 窗口源始终走上面的 30ms 节拍。两个节拍在入口用同一个判据互斥，空闲时不会双跑。
    let app = app.on_interval(
        std::time::Duration::from_millis(LIVE_IDLE_POLL_MS),
        move |ctx| {
            live_beat_once(
                ctx, &idle_live_rt, layer::LiveTarget::VirtualKeyboard,
                &idle_open, &idle_styled, &idle_shape, &idle_beat, &idle_seen_pos, &idle_box,
                &idle_last_publish, true,
            );
        },
    );

    // ★ Esc 永不关闭覆盖层主窗口（修复：标注态按 Esc 退出整个软件）。
    // windui 对未被消费的 Escape 有「关窗」兜底（`app::on_key`：
    // `Key::Escape if resolve_close() => close = true`），而覆盖层是主 App 窗口——
    // 标注态下鼠标落在覆盖层上、窗口拿到键盘焦点，Esc 一按整个应用就退了。
    // 应用级 `on_shortcut` 排在该兜底**之前**（windui 文档明言这个顺序就是为了让
    // 应用能覆盖 Escape 关窗）：这里把 Escape 一律吃掉。标注的 Esc 语义（退出标注）
    // 由低级键盘钩子 → `DrawingModule::handle_key` 处理，与窗口消息无关；
    // 面板/文字窗是独立窗口，各自的 Esc 语义（关窗取消）不受影响。
    let app = app.on_shortcut(|_ctx, ev| ev.key == Key::Escape);

    // ★★ GIF 选区交互的两条区域级钩子（windui 补丁 083-c/d）：
    // 覆盖层默认整窗置 `WS_EX_TRANSPARENT`（穿透），得靠 NCHITTEST 对**选区边框/手柄**
    // 返回 HTCLIENT、对**框内/框外**返回 HTTRANSPARENT，才能做到"边框可拖 + 框内穿透"。
    // `on_cursor_at` 让手柄/边框悬停光标正确（角=对角、边=单向、边框=四向移动）。
    // 入参是**客户区物理坐标**（补丁 083-d 从 WM_NCHITTEST / WM_SETCURSOR 直接换算），
    // 世界物理坐标 = 客户区 + **窗口客户区原点**。
    //
    // ★ 补丁 103：窗口可能被缩到桌宠那块 → 原点不再是虚拟屏原点，故这个原点要
    // **现取**（`overlay_client_origin`），不能在建钩子时拍死。
    //
    // 关键前提：这两条只在 `GifRegion` 鼠标态（`gif_interaction_enabled()`）才收鼠标——
    // 那是 `sync_mouse_mode` 清了 `WS_EX_TRANSPARENT`、把命中阶段交回给本窗之后。
    // 一旦录制 / 选框收起，模式回 `Transparent`（重置 `WS_EX_TRANSPARENT`），NCHITTEST
    // 根本不会发到本窗，钩子自然失效，框内依旧穿透操作被录应用。这就是"录制中只显示
    // 不可拖"。
    let nchit_rt = runtime.clone();
    let origin = (vs.x, vs.y);
    let cursor_rt = runtime.clone();
    // ★ 文字工具的悬停提示（用户需求："可以拖动当前文本时，指针要有变化"）。
    // 命中判据 = `text_hover_at`（标注中 + 文字工具 + 点落在文字包围格外扩 6px 内）。
    // 两个钩子都要认：NCHITTEST 不回 Client 的话 WM_SETCURSOR 走不到客户区分支，
    // 光标钩子根本不会被问。
    fn text_hover_shape(rt: &Rc<RefCell<Runtime>>, wx: i32, wy: i32) -> bool {
        rt.borrow()
            .drawing
            .text_hover_at(crate::core::geometry::Point {
                x: wx as f32,
                y: wy as f32,
            })
    }
    let app = app
        .on_nchit(move |p| {
            let (ox, oy) = overlay_client_origin(origin);
            let (wx, wy) = (p.x + ox, p.y + oy);
            let edit = nchit_rt.borrow().shot_edit_active();
            // ★ 屏幕标注（透明幕布）也整屏归我们。此前漏了这一档：标注态 NCHITTEST
            // 对所有点回 Transparent，笔的 WM_POINTER / 手势查询被送进桌面，
            // 补丁 092/093 收不到任何消息，笔只能等翻译层迟到 ~0.5s 的鼠标副本
            // —— 数位板"起笔延迟"四报的最终根因。
            let annotate = nchit_rt.borrow().drawing_owns_pointer();
            let zone = zone_at_rt(&nchit_rt, wx, wy);
            // ★ 两档语义不同，别把它们合成一条判据：
            // · 截图**编辑态** ⇒ **整屏归我们**。此刻屏上是"冻结帧 + 选区外压暗 + 工具栏"，
            // 用户在做一次模态编辑；落点若穿通，他点在压暗区上会顺手触发下面那个程序的
            // 按钮，而他以为自己只是在空处点了一下准备落笔。
            // · GIF 选框 ⇒ 手柄/边框带归我们、其余穿通（框内要能操作被录应用）。
            // · 文字悬停带 ⇒ 归我们（拖动/双击都发生在这里），且要让 WM_SETCURSOR
            // 能进来把光标换成移动。
            let text_hover = text_hover_shape(&nchit_rt, wx, wy);
            Some(if edit || annotate || zone != HitZone::None || text_hover {
                windui::event::NcHit::Client
            } else {
                windui::event::NcHit::Transparent
            })
        })
        .on_cursor_at(move |p| {
            let (ox, oy) = overlay_client_origin(origin);
            let (wx, wy) = (p.x + ox, p.y + oy);
            // 文字悬停最优先：四向移动光标告诉用户"这里能拖"。
            if text_hover_shape(&cursor_rt, wx, wy) {
                return Some(windui::event::CursorShape::SizeAll);
            }
            let shape = match zone_at_rt(&cursor_rt, wx, wy) {
                HitZone::Body => windui::event::CursorShape::SizeAll,
                HitZone::CornerTL | HitZone::CornerBR => windui::event::CursorShape::SizeNWSE,
                HitZone::CornerTR | HitZone::CornerBL => windui::event::CursorShape::SizeNESW,
                HitZone::EdgeT | HitZone::EdgeB => windui::event::CursorShape::SizeNS,
                HitZone::EdgeL | HitZone::EdgeR => windui::event::CursorShape::SizeWE,
                HitZone::None => return None,
            };
            Some(shape)
        });

    let app = app
        .content(
            Element::leaf()
                .widget(OverlayCanvas::new(runtime.clone(), vs, dpi))
                .fill(),
        )
        .tray(tray);

    // 输入桥接线程（UI 通道断开时自行退出）。
    let _bridge = spawn_input_bridge(input_rx, ui_tx.clone());

    // 启动即打开控制面板：用户期望双击 exe 就看到可用窗口，而不是只剩一个看不见的
    // 透明覆盖层。`single("panel")` 保证重复请求只把已开的窗口拉到前台。
    let _ = ui_tx.send(UiMsg::OpenPanel);

    // 首帧之前先定好休眠态，避免"启动瞬间为了一帧空屏而分配整屏缓冲"。
    set_overlay_parked(!runtime.borrow().input_needs_frame());
    let parked_at_boot = overlay_is_parked();
    log::info!(
        "覆盖层缓冲初始状态：{}",
        if parked_at_boot {
            "休眠（功能全关，不分配整屏缓冲）"
        } else {
            "活跃"
        }
    );
    // ★ 启动即休眠时这里**没有 park 边沿**（初始态就是休眠，250ms 对账里
    // `overlay_is_parked() == want_park` 恒等，不会触发裁剪）。而启动过程本身
    // （配置读取、面板建窗、字体/图标加载）会在堆上留下一批用毕的页 —— 不裁一次，
    // 空载常驻就顶在 10~16 MB 下不来。裁一次即可，之后由休眠边沿接管。
    if parked_at_boot {
        crate::platform::working_set::request_trim_soon();
    }

    app.run();

    // ★★ 真实退出边界：消息循环返回后、进程收尾前，停录制（等 moov）、抬虚拟键、
    // 恢复系统指针。与更新安装 `launch_installer` 共用 `prepare_for_exit()`——
    // 两条退出路径若各写一份，更新那条就会漏收尾（U3）。细节见该方法文档。
    runtime.borrow_mut().prepare_for_exit();
}

/// 打开（或把已打开的控制面板激活到前台）。
///
/// `single("panel")` 让平台层去重：同键窗口已存在时丢弃本次请求并把它拉到前台。
pub(crate) fn open_panel(ctx: &mut EventCtx, rt: &Rc<RefCell<Runtime>>) {
    let rt = rt.clone();
    // 位置与尺寸还原（★ 主窗口状态记忆）：有记录就落回上次；从未记录（首启）才居中 + 出厂 616×450。
    // `panel_pos` / `panel_size` 都在面板关闭时采集（`Runtime::close_panel`）：
    // 位置是物理屏幕像素（含副屏负坐标，与 `Window::position` 同单位），
    // 尺寸是**客户区逻辑 dp**（与 `Window::new` 同单位）——两个字段各自贴着回灌点的单位，
    // 不是疏忽：把外框矩形喂给 `Window::new` 会让窗口每开一次长一圈边框。
    let (saved_pos, saved_size) = {
        let r = rt.borrow();
        (r.config.ui.panel_pos, r.config.ui.panel_size)
    };
    let (w, h) = saved_size.unwrap_or((panel::WIDTH, panel::HEIGHT));
    // 下限夹一次：配置可能被手改、或来自更小 `min_size` 的旧版本。
    // 上限也夹一次（工作区）：最大化残值/手改的巨型尺寸不许开出够不着的窗。
    // 这是**安全网**，正常路径的上限由 `close_panel` 按"工作区 − 外框"记录。
    let (w, h) = (w.max(panel::WIDTH), h.max(panel::HEIGHT));
    let (px, py) = saved_pos.unwrap_or((0, 0));
    let work = crate::platform::display::work_area_at(px, py);
    // 用**落点所在显示器**的 DPI，而不是系统 DPI：面板可能落在 150% 的副屏，
    // 而系统 DPI 仍是 100%，按后者把逻辑尺寸夹进物理工作区会算错（同类）。
    let dpi = (crate::platform::display::dpi_scale_at(px, py) * 96.0).round() as u32;
    let (w, h) =
        crate::runtime::panel::clamp_panel_size_to_work_area((w, h), (work.w, work.h), dpi.max(96));
    // `resizable(true)` 在 windui 里就是整副 `WS_OVERLAPPEDWINDOW`（含 `WS_MAXIMIZEBOX`），
    // 最大化按钮因此随缩放边框一起回来——不需要第二个开关（用户要的正是这个）。
    let mut win = Window::new(panel::TITLE, w, h)
        .single("panel")
        // 面板不消费 App 通道（通道由覆盖层主宿主排空）。默认的 `WM_APP_WAKE` 广播会让
        // 输入桥每条消息都整窗失效一次；面板的动态内容都由信号驱动（`Signal::set` 走
        // windui 的跨窗失效通道，平台在消息分发收尾统一 `broadcast_signal_dirty`），
        // 自身交互走 `EventCtx`，不需要跟着通道广播频频重画。
        .wake_on_channel(false)
        .resizable(true)
        .min_size(panel::WIDTH, panel::HEIGHT);
    win = match saved_pos {
        Some((x, y)) => win.position(x, y),
        None => win.centered(true),
    };
    ctx.open_window(
        win.bg(to_color(crate::ui::tokens::BG))
            .on_close_request({
                let rt = rt.clone();
                move |_ctx| {
                    // 窗口关闭即真正落盘，兜住最后一次微调（防抖窗口内未写入的部分）。
                    rt.borrow_mut().close_panel();
                    true
                }
            })
            // ★ 依赖倒置：面板经 `PanelHost` 向宿主取值，不再直接握 `Rc<RefCell<Runtime>>`
            // （`ui` 层因此不反向依赖 `runtime`，见 `ui::PanelHost` 的注释）。
            // 借用只在建树这一下：`content` 回调返回后借用即释放。
            .content(move || crate::ui::build_panel(&mut *rt.borrow_mut())),
    );

    // ★★ 开窗即抢前台：
    // windui 建的是**普通窗口**（非置顶），平台层 `show_window` 只做
    // `ShowWindow(SW_SHOW)`——**不激活**。而热键是在别的应用里按下的，此刻本进程
    // 没有前台权限，面板就悬在"已显示但未激活"：键盘焦点还在目标应用、z 序也不保证
    // 在最前（同进程/同 owner 的窗口才会让出位置）。用户的观感正是"被别的软件压着，
    // 那些软件明明没置顶"。
    // 窗口是**排队**创建的（`ctx.open_window` 只往队列里写，建窗发生在回调返回之后），
    // 所以只能稍后再找；按标题找窗口 + ALT 抬落破前台锁是 `win_util` 里既有的手法
    // （截图区域窗 / 贴图窗同款）。找不到就作罢——面板被点一下也会激活，不致命。
    // 线程必须是命名的（崩溃报告按线程名标注）。
    let _ = std::thread::Builder::new()
        .name("panel-activate".into())
        .spawn(|| {
            use std::time::{Duration, Instant};
            // ★ 首建面板窗要建整棵面板树（本机实测 369ms，复核）——旧实现只等
            // 240ms 就放弃，于是**每次**呼出面板都抢不到前台，日志还把成因误报成"没找到
            // 控制面板窗口"。改为：先等窗真正出现（最长 3s），出现后再置前；"没等到窗"
            // 与"窗在了但前台锁拒绝"分开记，读日志的人一眼分清。
            let deadline = Instant::now() + Duration::from_millis(3000);
            let mut seen = false;
            while Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(40));
                if !seen
                    && crate::platform::win_util::window_exists_by_title(crate::ui::panel::TITLE)
                {
                    seen = true;
                }
                if seen && crate::platform::win_util::focus_window_by_title(crate::ui::panel::TITLE)
                {
                    log::info!("面板快捷键：控制面板已带到前台");
                    return;
                }
            }
            if seen {
                log::warn!("面板快捷键：控制面板已在屏上，但前台锁拒绝置前（点一下即可激活）");
            } else {
                log::warn!("面板快捷键：3s 内没等到控制面板窗口创建，放弃置前");
            }
        });
}

/// 打开一个贴图窗，并做"同时存活上限"的淘汰（超出就关最早那个）。
///
/// 记在这里而不是控件里：上限是**全局**约束（跨所有贴图窗），控件只知道自己那一个。
pub(crate) fn open_pin(
    ctx: &mut EventCtx,
    rt: &Rc<RefCell<Runtime>>,
    req: crate::runtime::snap::PinRequest,
) {
    let screen = rt.borrow().screen;
    if !layer::pin::open(ctx, rt, &req.content, req.seq, screen, req.origin) {
        log::warn!("贴图 #{} 的位图无法交给渲染后端，未开窗", req.seq);
        return;
    }
    let old = rt
        .borrow_mut()
        .snap
        .note_pin_opened(req.seq, req.content.clone());
    if let Some(old) = old {
        log::info!("贴图窗超过上限，关闭最早的一个 #{old}");
        crate::platform::win_util::post_close_by_title(&layer::pin::pin_title(old));
    }
}

/// 把钩子线程的事件搬到 UI 通道。
///
/// 钩子线程只负责采集，不能直接碰 `Runtime`（不是 `Send`），所以这里只做转发，
/// 真正的状态变更发生在上面的通道回调里。
///
/// ★ 输入门（补丁 012）：**鼠标事件只在有模块消费它时才转发**。每次 `ui_tx.send` 都会
/// 唤醒 UI 线程一帧（`PostMessageW(WM_APP_WAKE)`），低频钩子实测鼠标移动约 1000 条/秒，
/// 照单全转就是 1000 帧/秒的唤醒——这台机器上"什么都没开"也照样吃满一个核的来源。
/// 1.0 线本来有这道门（`INPUT_NEEDS_FRAME`），2.0 重写时丢了。
///
/// 键事件不筛：面板快捷键（`Ctrl+Shift+D`）与击键回显都要它，且按键速率是人的手速，
/// 量级完全不同。
pub(crate) fn spawn_input_bridge(
    input_rx: Receiver<InputEvent>,
    ui_tx: Sender<UiMsg>,
) -> Option<std::thread::JoinHandle<()>> {
    // ★ 命名：崩溃报告按线程名标注出错线程（platform::crash），无名线程对不上号。
    let spawned = std::thread::Builder::new()
        .name("overlay-input".into())
        .spawn(move || {
            // ★ 背压①：连续 MouseMove **只在没有模块逐点消费
            // 坐标时**合并为一条。拖尾采样与屏幕书写要中间点——合并会把弧线/笔迹削成
            // 折线（`SampleQueue` 在 `feed` 下游，挡不住上游这里）。键态与滚轮从不合并，
            // 逐条保序；取到下一条非移动事件时暂存（pending），保证事件顺序不被打乱。
            let mut pending: Option<InputEvent> = None;
            loop {
                let ev = match pending.take() {
                    Some(e) => e,
                    None => match input_rx.recv() {
                        Ok(e) => e,
                        // UI 通道断开：线程退出（原 while-let 同语义）。
                        Err(_) => break,
                    },
                };
                let merge = coalesce_policy(
                    matches!(ev, InputEvent::MouseMove { .. }),
                    crate::runtime::MOVE_SAMPLES_NEEDED.load(std::sync::atomic::Ordering::Relaxed),
                );
                let (ev, held) = if merge {
                    coalesce_moves(ev, || input_rx.try_recv().ok())
                } else {
                    (ev, None)
                };
                if held.is_some() {
                    pending = held;
                }
                // 真实钩子事件在进入 UI 前校准修饰键；不能放到 Runtime::frame，
                // 否则单元测试/程序化注入事件显式构造的 mods 会被真机键态覆盖。
                let ev = calibrate_event_mods(ev);
                // ★ 滚轮走自己的门：放大镜开着时（`wheel_swallow` 与钩子的吞事件开关在
                // `sync_input_gate` 里同步维护）Ctrl+滚轮要送到 UI 线程做快捷调倍率，
                // 不受"是否需要鼠标"门管辖——否则只开放大镜时滚轮事件全被丢在这里。
                let gate = match ev {
                    // 与钩子同源：钩子只在「放大镜在屏 + Ctrl+Win+滚轮」时才转发滚轮，
                    // `zoom_wheel_armed` 就是这个判断；回显武装时普通/倾斜滚轮的镜像也放行
                    // （击键回显显示「滚轮上/下/左/右」）。其余滚轮不需要进 UI，照常丢弃。
                    InputEvent::MouseWheel { .. } => {
                        crate::platform::input::mouse::zoom_wheel_armed()
                            || crate::platform::input::mouse::mouse_echo_armed()
                            || crate::platform::input::mouse::script_wheel_armed()
                    }
                    // ★ 按下/抬起是**低频**事件（一次点击最多两条），"放行"的代价可以忽略，
                    // 所以这里比 `_` 分支多认两道门：
                    // · 鼠标回显武装时放行（补）：只开「击键回显」不开拖尾/绘制
                    // 等其它鼠标功能时 MOUSE_INPUT_NEEDED 是 false —— 不放行的话点击
                    // 永远进不了回显。
                    // · ★ 虚拟键盘的鼠标门（补）：方案里含鼠标键帽时也要放行，
                    // 且**不看「鼠标穿透」** —— 穿透只决定"点键帽注不注入按键"，
                    // 而"点亮键帽"唯一的输入就是这两条事件。WASD 游戏板出厂勾着穿透，
                    // 旧判据把它的鼠标事件整条丢了，表现是"鼠标键点了没反应"。
                    InputEvent::MouseDown { .. } | InputEvent::MouseUp { .. } => {
                        MOUSE_INPUT_NEEDED.load(Ordering::Relaxed)
                            || crate::platform::input::mouse::mouse_echo_armed()
                            || VK_MOUSE_ARMED.load(Ordering::Relaxed)
                            || crate::runtime::PET_MOUSE_ARMED.load(Ordering::Relaxed)
                    }
                    // ★ 方向指示器：圆点/箭头要跟随鼠标，而它最常用于勾着穿透的
                    // 直播展示板——那正是 MOUSE_INPUT_NEEDED 为 false 的场景。
                    // 只在方案真的带指示器时才放行这路高频事件。
                    InputEvent::MouseMove { .. } => {
                        MOUSE_INPUT_NEEDED.load(Ordering::Relaxed)
                            || VK_MOUSE_MOVE_ARMED.load(Ordering::Relaxed)
                    }
                    _ => MOUSE_INPUT_NEEDED.load(Ordering::Relaxed),
                };
                if is_mouse(&ev) && !gate {
                    if matches!(ev, InputEvent::MouseDown { .. }) {
                        // ★ `debug` 而不是 `info`：覆盖层常态下就不收鼠标（此时鼠标属于
                        // 下面的窗口），这条每点一次记一行，实测占全天日志的 1/3
                        // （930/2562 行）——它只在排查"点击没反应"时才有意义。
                        // 需要时用 `CURSEEN_LOG_LEVEL=debug` 打开（见 `core::logger`）。
                        log::debug!("桥接线程：丢弃 MouseDown（MOUSE_INPUT_NEEDED=false）");
                    }
                    continue;
                }
                // ★ 浏览器源的活动输入窗里，`overlay_frame_demand` 已强制排 30ms 下一拍；
                // 任何输入再经 `send()` 发 WM_APP_WAKE 都会把帧引擎推回刷新率。键态事件
                // 也走静默入队，由那拍统一消费；判据在空闲/窗口源/桌面源为假，行为不变。
                let quiet_input = !input_wake_needed(
                    &ev,
                    INPUT_WAKE_COVERED_BY_TRAIL.load(Ordering::Relaxed),
                );
                let result = if quiet_input {
                    ui_tx.send_without_wake(UiMsg::Input(ev))
                } else {
                    ui_tx.send(UiMsg::Input(ev))
                };
                if result.is_err() {
                    break;
                }
            }
        });
    // 与 working_set 等处同款：启动失败记日志不 panic（原 std::thread::spawn 失败会
    // panic，这里降级——桥接断了特效不刷新，但进程不至于整个崩掉）。
    if let Err(e) = spawned {
        log::warn!("overlay-input 桥接线程启动失败: {e}");
        return None;
    }
    spawned.ok()
}

/// 只校准键盘事件的修饰键；鼠标事件原样返回。抽成函数便于测试不会改事件类型。
fn calibrate_event_mods(ev: InputEvent) -> InputEvent {
    match ev {
        InputEvent::KeyDown {
            key,
            mods,
            repeated,
            time_ms,
        } => {
            let rt = crate::platform::input::keyboard::current_mods_realtime();
            InputEvent::KeyDown {
                key,
                mods: merge_calibrated_mods(mods, rt),
                repeated,
                time_ms,
            }
        }
        InputEvent::KeyUp {
            key,
            mods,
            time_ms,
        } => {
            let rt = crate::platform::input::keyboard::current_mods_realtime();
            InputEvent::KeyUp {
                key,
                mods: merge_calibrated_mods(mods, rt),
                time_ms,
            }
        }
        other => other,
    }
}

/// 修饰键校准：Ctrl / Alt / Shift 以 OS 实时键态为准（修 UAC 丢 KeyUp 的幽灵修饰键）；
/// Win 取「钩子事件自带 ∨ 实时键态」——系统热键（如 Win+V）在 LWIN 按下瞬间
/// `GetAsyncKeyState` 仍是 false，而实时键态也可能晚于钩子事件；任一来源为真就该认，
/// 否则 Win+V 会退化成裸键 V，既无法在捕获框里输入，也调不出剪贴板面板。
fn merge_calibrated_mods(
    hook: crate::core::events::Modifiers,
    realtime: crate::core::events::Modifiers,
) -> crate::core::events::Modifiers {
    crate::core::events::Modifiers {
        ctrl: realtime.ctrl,
        alt: realtime.alt,
        shift: realtime.shift,
        win: hook.win || realtime.win,
    }
}

/// 桥接层是否仍需要为这条输入唤醒 UI 线程。
///
/// `covered` 为真表示 `overlay_frame_demand` 已保证 30ms 内一定有下一拍消费队列；
/// 此时候选的全部输入类型都不必再发 WM_APP_WAKE。穷举变体是为了让新增输入类型
/// 时编译期提醒复核这条判据，而不是靠 `matches!` 的默认分支漏掉它。
fn input_wake_needed(ev: &InputEvent, covered: bool) -> bool {
    match *ev {
        InputEvent::KeyDown { .. }
        | InputEvent::KeyUp { .. }
        | InputEvent::MouseMove { .. }
        | InputEvent::MouseDown { .. }
        | InputEvent::MouseUp { .. }
        | InputEvent::MouseWheel { .. } => !covered,
    }
}

/// 该事件是否来自鼠标（见 [`spawn_input_bridge`] 的输入门）。
pub(crate) fn is_mouse(ev: &InputEvent) -> bool {
    matches!(
        ev,
        InputEvent::MouseMove { .. }
            | InputEvent::MouseDown { .. }
            | InputEvent::MouseUp { .. }
            | InputEvent::MouseWheel { .. }
    )
}

/// 覆盖层画布组件。
///
/// ★ GIF 选框边框的厚度与 8 个手柄的边长**不再是本地常量**：它们同时是命中几何的输入，
/// 已提到 [`crate::core::gif_zone`]（`FRAME_LOGICAL` / `HANDLE_LOGICAL`）。
/// 绘制端（本文件，逻辑 dp）与命中端（`hit_zone_at`，物理像素）各存一份字面量，
/// 改一处忘另一处就会变成"画了却点不到"或反之 —— 那是最贵的一类交互 bug。
/// GIF 选框边框：一圈画在**选框外侧**的描边。
///
/// ★ 为什么必须在外侧：采集链是"DXGI 抓整块显示器 → 裁到选框矩形"（见
/// `platform::recorder::RecOptions::crop`），压在框内的哪怕 1px 都会被自己录进每一帧
/// ——产物里就挂着一圈框。往外推则整条边都落在裁剪范围之外，天然不进画面。
///
/// ★ 为什么是四条边而不是 `stroke_rect`：Canvas 的描边以路径为中心线**压住内外各半**，
/// 外侧那半会落回框内（那就白算了）。四条整数像素的填充矩形位置完全可控，与
/// `pin::stroke_ring` 同一个道理，只是它往内缩、这里往外撑。
/// 选框边框/手柄的**语义色**（同一个边框函数，三种状态）。
///
/// ★ 为什么需要第三档：截图**编辑态**与 GIF 选框在几何上完全同源（都是"外扩一整条边的
/// 边框 + 8 个手柄"，共用 `core::gif_zone::hit_zone_at`），但语义是反的 —— GIF 选框是
/// "还在选，拖完就开录"，编辑态是"选区已定，拖只是微调，Enter 才出图"。给编辑态换个色，
/// 用户一眼能分清"我现在在微调截图"，不会误以为按下去就开始录了。
///
/// 录制流（GIF 选框）与滚动流（长/宽截图）的选框**可以同屏共存**（双流共存，
/// 各画各的、各用各的色，见 `paint` 的并行绘制段）；截图**编辑态**是模态全屏，与这两档
/// 仍然互斥。所以同一屏可能同时出现蓝框+红框（GIF 录制中 + 长截图就绪）这类组合——
/// 颜色按选框归属分流，互不串色。
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum FrameAccent {
    /// 截图 / GIF 的**选定态**：主色蓝。与压暗遮罩、放大镜边框同源，"这是截图界面的部件"。
    Select,
    /// GIF **录制中**：红。这是"正在录"的唯一视觉信号（控件条那颗按钮的文字是固定的）。
    Recording,
    /// 截图**编辑态**：琥珀。见上文枚举文档。
    Editing,
    /// 长截图**采集中**：紫。采集期间区域固定不可拖（没有手柄交互），这一圈是
    /// "正在捕获这块"的唯一视觉信号；快捷键 / Esc 的反馈走中央浮字，不走颜色。
    Scroll,
}

impl FrameAccent {
    pub(crate) fn rgb(self) -> (u8, u8, u8) {
        match self {
            Self::Select => (66, 133, 244),
            Self::Recording => (226, 68, 60),
            Self::Editing => (245, 158, 11),
            Self::Scroll => (138, 92, 246),
        }
    }
}

/// ★ 背压①的合并核心：`first` 与其后续流中
/// 连续的 MouseMove 合并成**最后一条**；首个非移动事件原样带回（由调用方
/// 下一轮处理）。键态事件（按下/抬起/滚轮）永不合并——回显与拖尾依赖它们的
/// 逐条顺序。
pub(crate) fn coalesce_moves<F: FnMut() -> Option<InputEvent>>(
    first: InputEvent,
    mut rest: F,
) -> (InputEvent, Option<InputEvent>) {
    if !matches!(first, InputEvent::MouseMove { .. }) {
        return (first, None);
    }
    let mut latest = first;
    while let Some(e) = rest() {
        match e {
            InputEvent::MouseMove { .. } => latest = e,
            other => return (latest, Some(other)),
        }
    }
    (latest, None)
}

/// 连续 `MouseMove` 是否允许在桥接层合并为一条（**纯函数**，可单测）。
///
/// 判据 = 没有任何模块**逐点**消费坐标。拖尾采样与屏幕书写要中间点：合并会把弧线 /
/// 手写笔迹削成折线（复核：合并点在 `feed` 上游，`SampleQueue` 挡不住）。
/// 键帽高亮 / 方向指示器 / GIF 选框只要最新坐标，允许合并（省 1000 次/秒唤醒）。
pub(crate) fn coalesce_policy(is_move: bool, samples_needed: bool) -> bool {
    !(is_move && samples_needed)
}

/// 空闲浏览器源专用的直播节拍（ms）。15ms 仍在 windui 高精度定时器阈值 32ms 内，
/// 配合 40ms 发布下限可稳定落在约 20fps；窗口源继续用 30ms 节拍。
const LIVE_IDLE_POLL_MS: u64 = 15;
const LIVE_IDLE_PUBLISH_MS: u64 = 40;

/// 只有“浏览器源独走且输入空闲”才启用空闲节拍；窗口源、双开、输入未空闲都走
/// 原来的 30ms 节拍，避免影响窗口直播的 30fps 与当前活跃画面。
fn use_idle_live_tick(browser_active: bool, window_active: bool, input_idle: bool) -> bool {
    browser_active && !window_active && input_idle
}

/// 空闲浏览器源的发布间隔门。非空闲永不拦；空闲时从上一帧发布起至少过 40ms。
fn idle_publish_due(
    last_publish: Option<std::time::Instant>,
    now: std::time::Instant,
    input_idle: bool,
) -> bool {
    if !input_idle {
        return true;
    }
    last_publish.is_none_or(|t| {
        now.saturating_duration_since(t)
            >= std::time::Duration::from_millis(LIVE_IDLE_PUBLISH_MS)
    })
}

/// 直播合成窗的跨窗标脏条件：有新帧，且这路正在用窗口源。
///
/// 浏览器源没有窗口；空闲时没有新帧也不该重绘。判断与实现分开，防止以后
/// 为了“保险”又把空转重绘加回来。
fn live_window_needs_repaint(produced: bool, window_active: bool) -> bool {
    produced && window_active
}

#[cfg(test)]
mod live_beat_tests {
    use super::*;

    #[test]
    fn idle_live_tick_only_applies_to_browser_only_idle() {
        assert!(use_idle_live_tick(true, false, true));
        assert!(!use_idle_live_tick(true, true, true), "窗口源必须保持 30ms");
        assert!(!use_idle_live_tick(true, false, false), "有输入时保持 30ms");
        assert!(!use_idle_live_tick(false, true, true), "窗口源走活跃节拍");
        assert!(!use_idle_live_tick(false, false, true), "没有浏览器源不启用");
    }

    #[test]
    fn idle_browser_publish_waits_for_cadence() {
        let t0 = std::time::Instant::now();
        assert!(idle_publish_due(None, t0, true), "首帧不能等");
        assert!(!idle_publish_due(
            Some(t0),
            t0 + std::time::Duration::from_millis(39),
            true
        ));
        assert!(idle_publish_due(
            Some(t0),
            t0 + std::time::Duration::from_millis(40),
            true
        ));
        assert!(idle_publish_due(
            Some(t0),
            t0,
            false
        ), "输入未空闲时不拦");
    }

    #[test]
    fn live_window_repaint_only_for_frames_in_window_mode() {
        assert!(live_window_needs_repaint(true, true));
        assert!(!live_window_needs_repaint(false, true), "空闲帧不重绘直播窗");
        assert!(!live_window_needs_repaint(true, false), "浏览器源没有窗口可标脏");
        assert!(!live_window_needs_repaint(false, false));
    }
}

#[cfg(test)]
mod bridge_merge_tests {
    use super::*;

    fn mv(x: i32) -> InputEvent {
        InputEvent::MouseMove {
            x,
            y: 0,
            time_ms: x as u64,
        }
    }

    fn down(x: i32) -> InputEvent {
        InputEvent::MouseDown {
            button: crate::core::events::MouseButton::Left,
            x,
            y: 0,
            time_ms: x as u64,
        }
    }

    fn x_of(ev: &InputEvent) -> i32 {
        match *ev {
            InputEvent::MouseMove { x, .. } => x,
            InputEvent::MouseDown { x, .. } => x,
            _ => panic!("unexpected variant"),
        }
    }

    fn key_down() -> InputEvent {
        InputEvent::KeyDown {
            key: KeyCode::Char('A'),
            mods: crate::core::events::Modifiers::default(),
            repeated: false,
            time_ms: 1,
        }
    }

    fn key_up() -> InputEvent {
        InputEvent::KeyUp {
            key: KeyCode::Char('A'),
            mods: crate::core::events::Modifiers::default(),
            time_ms: 2,
        }
    }

    fn up(x: i32) -> InputEvent {
        InputEvent::MouseUp {
            button: crate::core::events::MouseButton::Left,
            x,
            y: 0,
            time_ms: x as u64,
        }
    }

    fn wheel(delta: i32) -> InputEvent {
        InputEvent::MouseWheel {
            delta,
            horizontal: false,
            x: 0,
            y: 0,
            time_ms: 3,
        }
    }

    #[test]
    fn all_input_kinds_can_rely_on_the_browser_frame_poll() {
        // 静默入队后由 `overlay_frame_demand` 的 30ms 保底统一消费；覆盖期为真时
        // 六类输入（键按下/抬起、鼠标移动/按下/抬起/滚轮）都不能再发 WM_APP_WAKE，
        // 否则 host 帧率会回到刷新率。
        let all = [key_down(), key_up(), mv(1), down(2), up(3), wheel(1)];
        for ev in all {
            assert!(!input_wake_needed(&ev, true), "覆盖期内 {ev:?} 仍要求唤醒");
            assert!(input_wake_needed(&ev, false), "未被覆盖时 {ev:?} 必须唤醒");
        }
    }

    #[test]
    fn bridge_merges_consecutive_moves_and_keeps_key_events_ordered() {
        // 连续移动 → 只留最新；首个键态事件被带回（顺序保持）。
        let mut seq = [mv(2), mv(3), down(9)].into_iter();
        let (ev, held) = coalesce_moves(mv(1), || seq.next());
        assert_eq!(x_of(&ev), 3, "连续移动应合并成最后一条");
        let held = held.expect("键态事件应被带回");
        assert_eq!(x_of(&held), 9);

        // 键态打头：不做任何合并（键态永不吞）。
        let mut seq = [mv(2), mv(3)].into_iter();
        let (ev, held) = coalesce_moves(down(1), || seq.next());
        assert_eq!(x_of(&ev), 1);
        assert!(held.is_none(), "键态事件不应合并后续移动");

        // 尾部全是移动：合并完，无带回。
        let mut seq = [mv(2)].into_iter();
        let (ev, held) = coalesce_moves(mv(1), || seq.next());
        assert_eq!(x_of(&ev), 2);
        assert!(held.is_none());

        // 单条移动、流为空：原样返回。
        let (ev, held) = coalesce_moves(mv(7), || None);
        assert_eq!(x_of(&ev), 7);
        assert!(held.is_none());
    }

    /// ★ 合并策略（复核补）：有模块逐点消费坐标时**不许合并**。
    /// 旧实现无条件合并，拖尾弧线/书写笔迹的上游中间点被削成折线；`SampleQueue`
    /// 在 `feed` 下游，救不回来。
    #[test]
    fn coalesce_policy_never_merges_moves_that_a_module_samples() {
        assert!(
            !coalesce_policy(true, true),
            "拖尾/书写要中间点：移动必须逐条过桥"
        );
        assert!(coalesce_policy(true, false), "没有逐点消费者时才合并");
        assert!(coalesce_policy(false, true), "非移动事件不参与合并决策");
        assert!(coalesce_policy(false, false));
    }

    /// 模拟桥接循环：`MOVE_SAMPLES_NEEDED` 置真时，**每一个**中间坐标都要到达下游；
    /// 键态事件仍按原顺序穿插。这条钉的是"下放到下游去合并"之前的真实数据流。
    #[test]
    fn bridge_forwards_every_move_when_samples_are_needed() {
        let events = vec![mv(1), mv(2), mv(3), down(9), mv(4), mv(5)];
        let mut out: Vec<InputEvent> = Vec::new();
        let mut it = events.into_iter();
        let mut pending: Option<InputEvent> = None;
        loop {
            let ev = match pending.take() {
                Some(e) => e,
                None => match it.next() {
                    Some(e) => e,
                    None => break,
                },
            };
            let merge = coalesce_policy(matches!(ev, InputEvent::MouseMove { .. }), true);
            let (ev, held) = if merge {
                coalesce_moves(ev, || it.next())
            } else {
                (ev, None)
            };
            if held.is_some() {
                pending = held;
            }
            out.push(ev);
        }
        let xs: Vec<i32> = out
            .iter()
            .filter_map(|e| match e {
                InputEvent::MouseMove { x, .. } => Some(*x),
                _ => None,
            })
            .collect();
        assert_eq!(xs, vec![1, 2, 3, 4, 5], "中间点一个都不能少");
        let downs = out
            .iter()
            .filter(|e| matches!(e, InputEvent::MouseDown { .. }))
            .count();
        assert_eq!(downs, 1, "键态事件也要原样过桥");
    }

    /// Win+V 等系统热键下，钩子与 GetAsyncKeyState 到 V 按下那一刻可能各慢半拍；
    /// 任一侧见到 Win 都必须保住，否则快捷键退化成裸键 V。
    #[test]
    fn win_modifier_survives_realtime_lag() {
        use crate::core::events::Modifiers;
        let hook = Modifiers { win: true, ..Default::default() };
        let late_realtime = Modifiers::default();
        assert!(merge_calibrated_mods(hook, late_realtime).win);
        let early_realtime = Modifiers { win: true, ..Default::default() };
        assert!(merge_calibrated_mods(Modifiers::default(), early_realtime).win);
        assert!(!merge_calibrated_mods(Modifiers::default(), Modifiers::default()).win);
        // Ctrl / Alt / Shift 仍以实时为准（UAC 丢 KeyUp 的幽灵键纠偏不变）。
        let hook = Modifiers { ctrl: true, ..Default::default() };
        assert!(!merge_calibrated_mods(hook, Modifiers::default()).ctrl);
    }
}
