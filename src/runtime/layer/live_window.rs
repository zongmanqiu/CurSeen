//! 直播捕获窗：把虚拟键盘画在**一扇任何直播软件都认的普通小窗**上。
//!
//! ## 为什么是"屏内小窗"而不是"屏外大窗"
//!
//! 曾经的做法是 1920×1080、贴右缘只露 2px、还置顶；用户在直播姬里选中那扇窗，抓到的
//! 却是**主面板**。参照项目给出的原因很清楚：
//!
//! - **没有任何项目把要被抓的窗藏到屏幕外**：NohBoard 的窗就是键盘的紧致包围盒
//! （整键盘 1024×328、FPS 局 431×237），默认摆 (25,25)、可拖、记位置、从不屏外
//! （`MainForm.cs:163`、`GlobalSettings.cs:209-215`）；YAKC 要藏的时候是 `window.hide()`
//! 并注释写明 OBS 那边照样出画面（`src-tauri/src/overlay.rs:41-50`）。
//! - 捕获侧剔的是"**看不见**"，不是"被压住"：OBS `window-helpers.c:292-312` 过滤
//! 不可见 / 最小化 / cloaked / `WS_EX_TOOLWINDOW` / `WS_CHILD` / 客户区 0×0，
//! `window-capture.c:644` 注释直说"HWND 不可见时 WGC 根本初始化不了"。
//! **被别的窗口压住照样能抓**——所以"桌面上不想看见它"的正解是不置顶，不是推出屏幕。
//!
//! 于是本窗现在的形状：尺寸 = 键盘包围盒 + 描边余量；位置 = 键盘本来在桌面上的那一块；
//! **不置顶**；可交互（能拖、能关，见下文「交互纪律」）。★ 也**不带**
//! `WS_EX_TOOLWINDOW`：那个位会被 OBS 直接过滤掉，代价是它会占一个任务栏项（NohBoard 同样如此）。
//!
//! ## 直角，不是圆角
//!
//! Win11 的 DWM 会给带框顶层窗切圆角，四个角的像素直接消失。这块表面的尺寸＝键盘的紧致
//! 包围盒，圆角因此啃到键帽的直角上，色键一步把缺角当背景抠穿（用户实测）。
//! 所以样式挂载时显式 `DWMWCP_DONOTROUND`（windui 只对 `.frameless(true)` 的窗做这件事，
//! 带标题栏的窗得自己说）。
//!
//! ## 底色 = 色键，用户在设置页自选
//!
//! 出厂黑 `[0,0,0,255]`（用户拍板：默认给最常见的键色，剩下用颜色选择器自己改）。
//! ★ 黑有代价：键帽自己也可能带近黑像素，色键一刀下去会连键盘一起抠穿（实测）。
//! 撞了就换一色——这是色键的正常操作，不是 bug。底色是**建窗参数**，改它 = 重建这扇窗
//! （这块表面没有用户状态，重建最便宜）。
//!
//! ## 架构定位
//!
//! 覆盖层是**帧引擎**（`frame()/render()` 更新 `live_draw_list`），本窗只是**第二块呈现
//! 表面**：`Widget::paint` 里把 `live_draw_list` 经 `render::translate_offset` 画到 windui
//! Canvas——与桌面覆盖层同一条渲染路径，像素语义一致。窗口坐标 = 世界物理坐标减去
//! [`Runtime::live_view`] 那个原点、再除以 dpi。
//!
//! ## 交互纪律
//!
//! 可交互表面（用户拍板）：**带系统标题栏、能拖、能关**，形状由 [`sync`]
//! 对账。★ 曾经给它挂过点击穿透（`WS_EX_TRANSPARENT`）——那是"窗只是块画布、不该拦鼠标"
//! 的思路，后果是**标题栏成了摆设**：拖不动、关不掉（用户实测）。两件事不能同时要：
//! 要能拖要能关，就得让它是普通窗，代价是它会挡住自己那一块的鼠标（NohBoard 同样如此），
//! 所以位置可拖走、且拖走的位置记进配置。
//!
//! 关窗 = 取消设置里那行勾选（两边同步，落盘），**不是**半秒后自作主张重开——
//! 上一版把"关掉"当成误操作，用户明确否掉了。
//!
//! **最小化就是最小化**（照 NohBoard）：标题栏三颗按钮各做各的
//! 事，最小化不碰开关、也不自动弹回来。代价照实说：最小化的窗按平台规则捕获软件拿不到
//! （OBS 排 `IsIconic`），直播端那时是空的——这是用户自己的选择，不是我们要替他纠正的误操作。

use crate::platform::gpu_sprite::GpuOffscreenRenderer;
use crate::runtime::layer::LiveTarget;
use crate::runtime::Runtime;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use windui::core::{EventCtx, Widget};
use windui::geometry::Rect;
use windui::prelude::*;
use windui::render::image::{Fit, Image as WImage};
use windui::render::Canvas;
use windui::text::TextEngine;

/// 窗口标题（e2e 按标题找窗 / 关窗对账都用它）。
///
/// ★ 叫**这个东西**的名字，不叫"Live"（用户口径）：以后还会有别的
/// 可捕获表面，`Live` 当后缀会撞名；直播软件窗口列表里显示的也是这串字。
pub const LIVE_TITLE: &str = "CurSeen 虚拟键盘";
/// 键盘桌宠的直播小窗标题。与键盘那扇分开，直播软件窗口列表里可直接区分。
pub const PET_LIVE_TITLE: &str = "CurSeen 键盘桌宠 - Tee";

/// 对账节拍（也是呈现上限：约 30fps）。
///
/// 不能取 33：Win32 定时器粒度为 15.6ms 时，33 常落到 47ms（约 21fps）；
/// 30ms 落在 windui 的 `HIRES_MAX_MS=32` 以内，可由 1ms 高精度定时器保到 30fps。
pub(crate) const LIVE_POLL_MS: u64 = 30;

/// 一扇直播捕获窗的全部**建窗参数**。`x/y` 是"窗现在应该在哪"，其余任何一项变了都要重建窗。
///
/// ★ 位置**不参与**重建判定（`same_look`）：拖一下松手、键盘挪个位置，只该把窗挪过去，
/// 不该销毁重建——重建一次就是一个新 HWND，肉眼闪一下，直播端那边捕获源还会丢一帧
/// （每次松手都重建的话，日志里"位置记为"紧跟着"开 @"，24ms 后整扇窗重开）。
#[derive(Clone, Copy, PartialEq)]
pub(crate) struct Shape {
    /// 摆放坐标（物理像素——`Window::position` 吃物理像素）。
    pub(crate) x: i32,
    pub(crate) y: i32,
    /// 客户区尺寸（逻辑 dp——`Window::new` 吃逻辑像素。两者单位不同，见 AGENTS.md。
    pub(crate) w: i32,
    pub(crate) h: i32,
    /// 色键底色 RGB（alpha 恒 255：旧 CPU 窗口用；透明 GPU 路径忽略）。
    bg: [u8; 3],
    /// 画布原点（世界物理像素）：键帽左上角，含余量后的外沿。
    pub(crate) vx: i32,
    pub(crate) vy: i32,
}

impl Shape {
    /// 除位置以外的所有建窗参数是否一致——一致就只挪窗，不重建。
    fn same_look(&self, other: &Shape) -> bool {
        self.w == other.w
            && self.h == other.h
            && self.bg == other.bg
            && self.vx == other.vx
            && self.vy == other.vy
    }
}

/// 让这扇窗「从显示器捕获/屏幕录制里消失」（`WDA_EXCLUDEFROMCAPTURE`）——**已真机判废**。
///
/// 设想是窗仍在物理屏幕上、仍能被按句柄的窗口捕获抓到，只是不再被「整块屏幕」那种采集
/// 包含，于是「显示器捕获 + 窗口捕获」不会把同一次渲染拿两遍。
/// ★ 用户在直播姬真机定案：**窗口捕获也跟着变空**（连显示都没有）——这个 API
/// 两半一起挡，不是只挡屏幕录制。形态回到「窗口看得见才抓得到」。
/// 常量留着而不是删掉：它是这条死路的证据锚点。谁再提「用 display affinity 藏窗」，这里
/// 写着真机结论；要翻回 true 只改这一个字符。
const EXCLUDE_FROM_SCREEN_CAPTURE: bool = false;

/// 按当前配置算这扇窗该长什么样。键盘没启用 / 方案解析不出键帽 → `None`（不建窗）。
///
/// ★ 尺寸来源是**真实键帽矩形的并集**（`vk::layout_world_bounds`），不是"布局总宽 × 行数"
/// 另算一遍：两套几何迟早漂移，漂移的表象是"直播里键盘缺一条边"。
fn shape_of(rt: &Runtime, target: LiveTarget) -> Option<Shape> {
    let (bx, by, w, h) = target.content_bounds(rt)?;
    let live = target.settings(rt);
    let map = crate::runtime::layer::WorldMap::new(rt.screen);
    let dpi = map.dpi().max(0.25);
    // ★ 这扇窗就是键盘的**实际大小**（用户拍板删掉「窗口缩放」）：
    // 放大键盘只有「键帽大小 / 缩放」这一处——它一样是重新矢量渲染，而且
    // 三个呈现面（桌面 / 独立窗口 / 浏览器源）同吃，不会出现"两个放大"互相打架。
    // 窗口捕获抓的是窗的实际像素，想要更大更清楚就把键盘本身调大。
    // 摆位：拖过就回拖过的位置，没拖过（`[-1,-1]`）才按键盘包围盒摆。
    // ★ 画布原点（`vx/vy`）**永远**是键盘包围盒的外沿，与窗口摆在哪儿无关——
    // 两者混用会让键帽在窗里整体偏移。
    let pos = live.pos;
    let (x, y) = if pos == [-1, -1] {
        (bx.round() as i32, by.round() as i32)
    } else {
        (pos[0], pos[1])
    };
    Some(Shape {
        x,
        y,
        w: (w / dpi).round().max(16.0) as i32,
        h: (h / dpi).round().max(16.0) as i32,
        bg: [live.bg[0], live.bg[1], live.bg[2]],
        vx: bx.round() as i32,
        vy: by.round() as i32,
    })
}

/// 开 / 关 / 改形状对账（挂在覆盖层的 30ms 轮询上，`gif_bar` 的 sync 同族）。
///
/// 本函数**不再**驱动重绘：出不出帧由覆盖层那一侧的帧门决定（生产侧脏标记见
/// `frame.rs::render()`），这里只负责窗的存在性与它的样式挂载。
pub(crate) fn sync(
    ctx: &mut EventCtx,
    rt: &Rc<RefCell<Runtime>>,
    target: LiveTarget,
    open: &Cell<bool>,
    styled: &Cell<bool>,
    shape: &Cell<Option<Shape>>,
    beat: &Cell<u8>,
    seen_pos: &Cell<(i32, i32)>,
) {
    let title = target.title();
    // 模块没启用（或方案解析不出来）时 `shape_of` 给 None ⇒ 与"直播捕获关着"同一条路。
    let want = {
        let r = rt.borrow();
        if target.settings(&r).window_active() {
            shape_of(&r, target)
        } else {
            None
        }
    };
    let Some(sh) = want else {
        super::transparent_live::close();
        if open.get() {
            crate::platform::win_util::post_close_by_title(title);
            open.set(false);
            styled.set(false);
            shape.set(None);
            // 补一帧覆盖层：关掉直播捕获窗之后桌面侧一定要求画键盘（`draws_on_desktop`），
            // 不踢这一帧，键盘会一直不出现直到用户动一下鼠标。
            ctx.mark_dirty_all();
            log::info!("直播捕获窗：已关闭");
        }
        return;
    };
    // 优先透明 GPU 直呈；失败/无 D3D11 返回 Unavailable 后，下面原路径立即接管为普通 CPU 窗。
    match super::transparent_live::try_present(rt, target, &sh) {
        super::transparent_live::Outcome::Presented => return,
        super::transparent_live::Outcome::CloseRequested => {
            super::transparent_live::close();
            log::info!("透明直播窗：用户关闭 ⇒ 同步取消直播小窗并回桌面");
            open.set(false);
            styled.set(false);
            shape.set(None);
            seen_pos.set((-1, -1));
            disable_and_sync_panel(rt, target);
            ctx.mark_dirty_all();
            return;
        }
        super::transparent_live::Outcome::Unavailable => {}
    }
    if !open.get() {
        // 先写画布原点再开窗：新窗的第一帧 paint 就要用对齐后的坐标，晚一步会先黑一帧。
        rt.borrow().live_view_for(target).set((sh.vx as f32, sh.vy as f32));
        open_live_window(ctx, rt, target, &sh);
        open.set(true);
        styled.set(false);
        shape.set(Some(sh));
        // 覆盖层必须出一帧，`live_draw_list` 才有内容（它是帧引擎，本窗只呈现）。
        ctx.mark_dirty_all();
        return;
    }
    if let Some(last) = shape.get() {
        if !sh.same_look(&last) {
            // 键帽大小 / 方案 / 底色 / 画布原点变了：关掉，下一拍按新参数重开。这块表面
            // 没有任何用户状态，重建比"想办法改样式"便宜且不会漏改。位置变化**不**走这里。
            crate::platform::win_util::post_close_by_title(title);
            open.set(false);
            return;
        }
        if (sh.x, sh.y) != (last.x, last.y) {
            // 只换了位置（键盘挪了 / 配置改了 / 刚拖完落了盘）：挪过去就行。
            // 用**想要的位置**跟缓存比、不跟窗口实际位置比——拖拽途中窗口位置一直在变，
            // 拿实际位置做判据就会把用户正在拖的窗拽回去。
            if crate::platform::win_util::move_window_silently_by_title(title, sh.x, sh.y) {
                shape.set(Some(sh));
            }
        }
    }
    // ★ 样式挂载要重试：`ctx.open_window` 是异步排队的，紧跟开窗调用去改样式必然
    // 「找不到窗口」（时序坑：置顶落空也是同一件事）。
    if !styled.get() {
        // 圆角是 DWM 对带框顶层窗的默认装饰，会啃掉键帽的直角（用户实测：抠图在角上
        // 出错）。要直角必须显式说，而"还没找到窗"不等于"改失败"——前者下一拍再试。
        let Some(rounded_off) = crate::platform::win_util::square_corners_by_title(title)
        else {
            // 尚未 styled 时下面的周期存在性检查会被提前 return 跳过。若窗口在这一
            // 阶段被关闭/建窗失败，必须在这里发现并复位，否则 open=true 永久卡住。
            if beat.get().wrapping_add(1) >= 15 {
                beat.set(0);
                if !crate::platform::win_util::window_exists_by_title(title) {
                    log::info!("直播捕获窗：建窗/样式阶段消失，同步取消勾选");
                    open.set(false);
                    styled.set(false);
                    shape.set(None);
                    seen_pos.set((-1, -1));
                    disable_and_sync_panel(rt, target);
                    ctx.mark_dirty_all();
                }
            } else {
                beat.set(beat.get().wrapping_add(1));
            }
            return;
        };
        log::info!("直播捕获窗：圆角已关={}", rounded_off);
        // 屏摄排除失败**不**卡在这里：那是观感问题，不是功能不可用（组策略也能整体禁掉它）。
        if EXCLUDE_FROM_SCREEN_CAPTURE {
            let aff = crate::platform::win_util::set_exclude_from_capture_by_title(title);
            log::info!("直播捕获窗：屏摄排除={}", aff);
        }
        styled.set(true);
        return;
    }
    // ★ 每 ~15 拍（约 0.5s）核对一次真实状态。每拍都查 = 每拍一次全窗口枚举，那是白付的
    // 代价（这类无条件心跳已拆掉，不能转头又装回来）。
    // 只核对一件事：这扇窗还在不在。用户按标题栏的 × 关掉它 = 不想用了（见下）。
    // 最小化不在这里纠正：那是用户的正常操作（用户拍板，照 NohBoard），
    // 代价只是最小化期间直播端拿不到画面——写在《配置说明》里，不替他改回去。
    let n = beat.get().wrapping_add(1);
    if n < 15 {
        beat.set(n);
        return;
    }
    beat.set(0);
    if !crate::platform::win_util::window_exists_by_title(title) {
        // ★ 用户按了标题栏的 ×：这就是"我不想用它"，与设置里取消勾选**同一件事**。
        // 取消勾选 + 落盘 + 回灌面板那行信号，而不是把窗再开回来。
        log::info!("直播捕获窗：被关掉 ⇒ 同步取消「直播捕获窗」勾选");
        open.set(false);
        styled.set(false);
        shape.set(None);
        seen_pos.set((-1, -1));
        disable_and_sync_panel(rt, target);
        ctx.mark_dirty_all();
        return;
    }
    // 拖动对账：连续两拍（≈1s）位置没再变，才认为用户松手了，写进配置。
    // ★ 不做这层节流，一次拖动就是几十次整份 config 落盘。
    // ★ `[-1,-1]` 且窗就在出厂摆位上 ⇒ **不写**：那还是"跟着键盘走"，把包围盒坐标钉下来
    // 会让以后键盘换位置时直播窗留在原地（那是两件不同的事）。
    if let Some((x, y)) = crate::platform::win_util::window_pos_by_title(title) {
        let mut r = rt.borrow_mut();
        let cur = target.settings(&r);
        let untouched = cur.pos == [-1, -1] && (x, y) == (sh.x, sh.y);
        if seen_pos.get() == (x, y) && cur.pos != [x, y] && !untouched {
            target.settings_mut(&mut r).pos = [x, y];
            if let Err(e) = r.config.save() {
                log::warn!("直播捕获窗位置落盘失败：{}", e);
            } else {
                log::info!("直播捕获窗：位置记为 ({},{})", x, y);
            }
            // 缓存里的"应摆位置"跟着更新：否则下一拍会认为配置的新坐标 ≠ 缓存的旧坐标，
            // 白挪一次（同坐标 SetWindowPos，无观感影响，但账要多记一笔没必要的动作）。
            shape.set(Some(Shape { x, y, ..sh }));
        } else {
            seen_pos.set((x, y));
        }
    }
}

/// 关窗后把呈现方式收回「桌面」、落盘，并**回灌面板那行选择**。
///
/// ★ 面板的分段控件是 `PanelModel` 里的信号（`from_config` 时造好，之后不会自己回读），
/// 所以只改 `rt.config` 的话，面板上还亮着「独立窗口」——用户看到的就又是"两边不同步"。
fn disable_and_sync_panel(rt: &Rc<RefCell<Runtime>>, target: LiveTarget) {
    let mut r = rt.borrow_mut();
    let is_window = target.settings(&r).mode == crate::core::config::LiveMode::Window;
    if is_window {
        target.settings_mut(&mut r).mode = crate::core::config::LiveMode::Desktop;
        if let Err(e) = r.config.save() {
            log::warn!("直播捕获窗：取消选择落盘失败：{}", e);
        }
    }
    r.panel_uncheck_live_window(target);
}

fn open_live_window(ctx: &mut EventCtx, rt: &Rc<RefCell<Runtime>>, target: LiveTarget, sh: &Shape) {
    let dpi = {
        let r = rt.borrow();
        crate::runtime::layer::WorldMap::new(r.screen).dpi()
    };
    let canvas = LiveCanvas::new(rt.clone(), dpi, target);
    log::info!(
        "直播捕获窗：开 @ ({},{}) {}×{}（逻辑），底色 #{:02x}{:02x}{:02x}，不置顶、带标题栏可拖",
        sh.x,
        sh.y,
        sh.w,
        sh.h,
        sh.bg[0],
        sh.bg[1],
        sh.bg[2]
    );

    ctx.open_window(
        Window::new(target.title(), sh.w, sh.h)
            .single(target.single_id())
            // ★ 带系统标题栏（用户拍板，照 NohBoard 的形状）：这扇窗是
            // "一块可以拎走的画板"——能拖到任何位置（含副屏）、能从 × 关掉（= 取消勾选）。
            // 代价两条，都写进《配置说明》：① 捕获软件若没勾「仅客户区」，标题栏会一起
            // 进画面；② 它会挡住自己那一块的鼠标（想拦得少一点就把它拖到不碍事处）。
            .resizable(false)
            .position(sh.x, sh.y)
            // ★ CurSeen 补丁 106：直播窗不走 App::channel，且由 live_beat_once 按需失效；
            // 退出通道唤醒广播，免得每条后台消息都把它整窗重画一次。
            .wake_on_channel(false)
            .bg(windui::geometry::Color::rgba(
                sh.bg[0], sh.bg[1], sh.bg[2], 255,
            ))
            .content(move || Element::leaf().widget(canvas).fill()),
    );
}

/// 窗口源 GPU 失败只提示一次（跨窗也限频）；错误细节足够定位，重复刷日志没有新信息。
static WINDOW_GPU_WARNED: AtomicBool = AtomicBool::new(false);

/// 与 windui `geometry::round_half_up` 同口径：`f32::round` 对负半数向 −∞ 偏，需校正。
fn round_half_up(v: f32) -> f32 {
    let r = v.round();
    if r - v == -0.5 {
        r + 1.0
    } else {
        r
    }
}

/// 窗口源 GPU 离屏目标的物理像素尺寸：四边取整方式与 windui `Rect::scaled` 一致，
/// 使目标尺寸 == `draw_image(bounds, Fit::Physical)` 的物理 dst 尺寸（差 1px 就退出
/// 1:1 纯 blit 快路）。空 bounds / 非有限 dpi 返回 `None`，由调用方直接走 CPU。
fn gpu_target_size(bounds: Rect, display_dpi: f32) -> Option<(u32, u32)> {
    if !display_dpi.is_finite() || display_dpi <= 0.0 {
        return None;
    }
    if bounds.w <= 0 || bounds.h <= 0 {
        return None;
    }
    let x0 = round_half_up(bounds.x as f32 * display_dpi);
    let y0 = round_half_up(bounds.y as f32 * display_dpi);
    let x1 = round_half_up(bounds.right() as f32 * display_dpi);
    let y1 = round_half_up(bounds.bottom() as f32 * display_dpi);
    let w = x1 - x0;
    let h = y1 - y0;
    // f32 在 2^32 附近已无法精确表示 u32 上界；越过即拒绝，交给 CPU 分支。
    const U32_LIMIT: f32 = 4_294_967_296.0;
    if w < 1.0 || h < 1.0 || w >= U32_LIMIT || h >= U32_LIMIT {
        return None;
    }
    Some((w as u32, h as u32))
}

/// 直播画布：把 `live_draw_list` 经与桌面覆盖层同一条渲染路径画出来。
struct LiveCanvas {
    runtime: Rc<RefCell<Runtime>>,
    dpi: f32,
    target: LiveTarget,
    /// GPU 回读缓冲跨帧复用；`WImage::from_rgba` 每帧仍要再复制+预乘一遍
    /// （windui 公开 API 没有"预乘像素直接建 Image"的入口，这是过渡实现的代价）。
    gpu_rgba: RefCell<Vec<u8>>,
}

impl LiveCanvas {
    fn new(runtime: Rc<RefCell<Runtime>>, dpi: f32, target: LiveTarget) -> Self {
        Self {
            runtime,
            dpi: if dpi.is_finite() && dpi > 0.0 {
                dpi
            } else {
                1.0
            },
            target,
            gpu_rgba: RefCell::new(Vec::new()),
        }
    }

    /// 窗口源 GPU 仅 dev opt-in：`CURSEEN_LIVE_WINDOW_GPU=1`；默认仍是 CPU。
    ///
    /// ★ W6：开关（`live_window_gpu_opt_in`）与失败标记（`live_window_gpu_failed`）都
    /// 归窗口源自己，存在 `Runtime` 上；浏览器源默认启用 GPU、用 `CURSEEN_BROWSER_GPU=0`
    /// 关闭，它的开关和 `web_gpu_failed` 与窗口源无关。两个都启用时唯一共享的是
    /// `Runtime.web_gpu` 渲染器槽；本窗失败只置自己的标记并清掉失效槽，不阻断浏览器源（反之亦然）。
    fn wants_gpu(&self, rt: &Runtime) -> bool {
        Runtime::source_gpu_enabled(rt.live_window_gpu_requested(), || {
            rt.live_window_gpu_failed.get()
        })
    }

    /// GPU 路径：离屏渲染 → 回读 RGBA → `WImage::from_rgba` → `Canvas::draw_image(Fit::Physical)`。
    ///
    /// 这是**过渡呈现**：GPU 只接管 DrawList 光栅化；回读之后仍要走一次整帧 CPU 复制/
    /// 预乘与 windui 软光栅 blit（公开 Canvas API 不能直接提交预乘 Pixmap）。
    /// 不透明色键底清屏（α=1）使 GPU 输出 α 恒为 1（SourceOver/Plus 的 α 混合都是
    /// ONE/INV_SRC_ALPHA，目标 α=1 保持 1），所以 `from_rgba` 的预乘在这里是恒等变换，
    /// 不会二次预乘/边缘发暗；若将来改成透明底清屏，必须先换预乘直入的呈现路径。
    fn paint_via_gpu(
        &self,
        rt: &Runtime,
        canvas: &mut dyn Canvas,
        bounds: Rect,
        bg: [u8; 4],
        display_dpi: f32,
        target_size: (u32, u32),
    ) -> Result<(), String> {
        let (target_w, target_h) = target_size;
        let world_dpi = self.dpi;
        // 世界 → 本窗逻辑：与 CPU 分支 `translate_offset(draw, canvas, 1/self.dpi,
        // -vx/self.dpi, -vy/self.dpi)` 同一换算；再由 render_with_view 按 display_dpi
        // 换算到物理像素（与 windui Canvas 把逻辑 bounds 物理化同源）。
        let scale = 1.0 / world_dpi;
        let (vx, vy) = rt.live_view_for(self.target).get();
        let draw_list = rt.live_draw_list_for(self.target);
        let clear = [
            bg[0] as f32 / 255.0,
            bg[1] as f32 / 255.0,
            bg[2] as f32 / 255.0,
            1.0,
        ];
        let image = {
            let mut slot = rt.web_gpu.borrow_mut();
            if slot.is_none() {
                let renderer = GpuOffscreenRenderer::new()
                    .map_err(|e| format!("初始化 GpuOffscreenRenderer 失败：{e}"))?;
                *slot = Some(renderer);
                log::info!(
                    "直播捕获窗：窗口源 GPU 离屏已启用（物理目标 {}×{}，display_dpi={:.2}，world_dpi={:.2}）",
                    target_w,
                    target_h,
                    display_dpi,
                    world_dpi
                );
            }
            let renderer = slot
                .as_mut()
                .ok_or_else(|| "Runtime.web_gpu 槽为空".to_string())?;
            let mut rgba = self.gpu_rgba.borrow_mut();
            renderer
                .render_with_view(
                    draw_list,
                    &mut rgba,
                    (target_w, target_h),
                    display_dpi,
                    scale,
                    (vx, vy),
                    clear,
                )
                .map_err(|e| format!("GPU 离屏渲染失败：{e}"))?;
            WImage::from_rgba(target_w, target_h, &rgba)
                .map_err(|e| format!("GPU 回读转 WImage 失败：{e}"))?
        };
        // Fit::Physical：1 图片像素 = 1 物理像素、整数落点纯 blit；目标物理尺寸与
        // bounds.scaled(display_dpi) 一致，不经过缩放重采样。
        canvas.draw_image(&image, bounds, Fit::Physical, 0.0, 1.0);
        Ok(())
    }
}

impl Widget for LiveCanvas {
    fn measure(&self, avail: Size, _style: &Style, _text: &mut dyn TextEngine) -> Size {
        avail
    }

    fn paint(
        &self,
        bounds: Rect,
        _content: Rect,
        _focused: bool,
        _enabled: bool,
        canvas: &mut dyn Canvas,
        _style: &Style,
    ) {
        #[cfg(feature = "probe-metrics")]
        crate::runtime::probe_metrics::count_live_window_paint();
        let bg = {
            let rt = self.runtime.borrow();
            self.target.settings(&rt).bg
        };
        // ★ 窗口源 GPU（T2，dev opt-in）：只有 `CURSEEN_LIVE_WINDOW_GPU=1` 且窗口源尚未
        // 失败时才尝试，默认保持原 CPU 路径。GPU 自己完成不透明色键清屏与 DrawList
        // 光栅化，成功时不再走下面的 clear + 底色填充（避免 CPU 再整窗填一遍，视觉相同）。
        // 开关/失败只看窗口源自己的状态；未启用时不读失败标记、不碰共享槽。
        let display_dpi = canvas.dpi_scale();
        if let Some(target_size) = gpu_target_size(bounds, display_dpi) {
            let rt = self.runtime.borrow();
            if self.wants_gpu(&rt) {
                match self.paint_via_gpu(&rt, canvas, bounds, bg, display_dpi, target_size) {
                    Ok(()) => return,
                    Err(err) => {
                        // 只标记窗口源自身失败并清掉可能已失效的共享槽（若槽里是浏览器源
                        // 刚建好的 renderer 而窗口侧渲染失败，清槽让浏览器源下次按自己的
                        // 开关重建）；不改 `web_gpu_failed`，浏览器源不受阻断。
                        rt.live_window_gpu_failed.set(true);
                        *rt.web_gpu.borrow_mut() = None;
                        drop(rt);
                        if !WINDOW_GPU_WARNED.swap(true, Ordering::Relaxed) {
                            log::warn!(
                                "直播捕获窗：GPU 路径失败，已回退 CPU（本会话窗口源不再重试 GPU）：{err}"
                            );
                        }
                    }
                }
            }
        }
        canvas.clear_rect(0.0, 0.0, bounds.w as f32, bounds.h as f32);
        // ★ 抠图色底（用户实测）：clear 是**透明**，而独立窗口是非分层窗、
        // alpha 通道被直接压成黑——窗口捕获抓到的底永远是黑，「抠图色」于是只对
        // 浏览器源生效。先用抠图色填满客户区再画键帽：透明区露出的就是抠图色，
        // 窗口捕获一样可以直接色键（`Window::bg` 的窗底色在 D2D 全覆盖下不可见，
        // 保留它只是句柄层面的兜底）。透明度也尊重配置（默认不透明）。
        canvas.fill_rect(
            0.0,
            0.0,
            bounds.w as f32,
            bounds.h as f32,
            &windui::render::Paint::fill(windui::geometry::Color::rgba(bg[0], bg[1], bg[2], bg[3])),
        );
        let rt = self.runtime.borrow();
        // 世界（虚拟桌面物理坐标）→ 本窗本地逻辑：scale = 1/dpi，平移 = 负原点/dpi。
        // 原点不再是虚拟桌面左上角，而是键盘包围盒的外沿（`Shape::vx/vy`）——这就是
        // "整块桌面的 1:1 大窗"与"只包住键盘的小窗"之间唯一的差别。
        let (vx, vy) = rt.live_view_for(self.target).get();
        // 局部 = (世界 − 原点) / dpi：世界是物理像素，窗口客户区是逻辑 dp。
        // 键帽在屏幕上是多大，抓到的窗口里就是多大（放大请调「键帽大小 / 整体缩放」）。
        let s = 1.0 / self.dpi;
        let draw_list = match self.target {
            LiveTarget::VirtualKeyboard => &rt.live_draw_list,
            LiveTarget::KeyboardPet => &rt.pet_live_draw_list,
        };
        crate::runtime::render::translate_offset(draw_list, canvas, s, -vx * s, -vy * s);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::config::{Config, LiveMode};

    /// ★ 换方案/改键帽尺寸时，这扇窗的尺寸与画布原点必须跟着变（用户需求）。
    /// 窗口尺寸不是常量：它来自 `layout_world_bounds` 的并集；这条用例把两个几何
    /// 完全不同的方案摆在一起比，写死尺寸的那一天就会红。
    #[test]
    fn shape_follows_the_keyboard_layout() {
        let mut rt = Runtime::new(Config::default());
        rt.config.virtual_keyboard.enabled = true;
        rt.config.live.mode = LiveMode::Window;
        let a = shape_of(&rt, LiveTarget::VirtualKeyboard).expect("ansi_104 应算得出窗口");
        rt.config.virtual_keyboard.layout = "ansi_60".into();
        let b = shape_of(&rt, LiveTarget::VirtualKeyboard).expect("ansi_60 应算得出窗口");
        assert!(
            !a.same_look(&b),
            "换方案后窗口外观必须变（重建路径靠这条判据）：{}×{} vs {}×{}",
            a.w,
            a.h,
            b.w,
            b.h
        );
        assert_ne!((a.w, a.h), (b.w, b.h), "窗口宽高必须按实际键盘走");
    }

    /// GPU 离屏目标必须与 windui `Rect::scaled` 的物理 dst 同尺寸（1:1 纯 blit 的前提）。
    #[test]
    fn window_gpu_target_size_follows_canvas_dpi_and_rounding() {
        let bounds = Rect::new(0, 0, 104, 41);
        assert_eq!(gpu_target_size(bounds, 1.0), Some((104, 41)));
        assert_eq!(gpu_target_size(bounds, 1.5), Some((156, 62)), "61.5 → 62");
        assert_eq!(gpu_target_size(bounds, 2.0), Some((208, 82)));
        // 非零起点按四边取整（与 Rect::scaled 的 x1 - x0 同口径）。
        let shifted = Rect::new(1, 1, 3, 3);
        assert_eq!(gpu_target_size(shifted, 1.5), Some((4, 4)));
        // 非法/空尺寸不进入 GPU 路径（保持 CPU 回退且不污染失败标记）。
        assert_eq!(gpu_target_size(bounds, 0.0), None);
        assert_eq!(gpu_target_size(bounds, f32::NAN), None);
        assert_eq!(gpu_target_size(Rect::new(0, 0, 0, 41), 1.5), None);
        assert_eq!(gpu_target_size(Rect::new(0, 0, 104, 0), 2.0), None);
    }
}
