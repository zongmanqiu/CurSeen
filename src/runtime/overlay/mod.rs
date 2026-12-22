//! 覆盖层窗口。透明、穿透鼠标、全屏覆盖。
//!
//! 主 `App` 的构造与消息循环在拆出的 `eventloop.rs`：控制面板是它的子窗
//! （`EventCtx::open_window`），托盘挂在它上面。不能像"先跑覆盖层、再跑面板"那样起
//! 两个 `App`——`App::run()` 是阻塞的消息循环，第二个 `App` 的语句永远执行不到，
//! 表现就是"双击 exe 什么窗口都不出"。

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use windui::anim::{request_repaint, request_repaint_in, request_repaint_in_after};
use windui::core::{EventCtx, Widget};
use windui::event::{Event, MouseButton, PointerKind};
use windui::geometry::{Color, Rect, Size};
use windui::prelude::*;
use windui::render::Canvas;
use windui::render::Paint as WPaint;
use windui::text::TextEngine;

use crate::core::events::InputEvent;
use crate::core::gif_zone::{hit_zone_at, HitZone, FRAME_LOGICAL, HANDLE_LOGICAL};
use crate::platform::display::ScreenRect;
use crate::runtime::render;
use crate::runtime::{FrameDemand, Runtime};

// ─── 拆分（纯移动）───
#[cfg(test)]
use crate::core::events::KeyCode;
#[cfg(test)]
use crate::core::geometry::Point;
use crate::runtime::layer::WorldMap;

mod eventloop;
mod sync;
#[cfg(test)]
use sync::*;
mod textpanel;
#[cfg(test)]
use textpanel::*;
mod toasts;
use crate::ui::panel;
use crate::ui::tokens::to_color;
pub use eventloop::run_overlay;
use eventloop::*;
pub use sync::sync_gif_bar_geometry;
#[cfg(test)]
use toasts::*;

/// 面板改动对账周期。平台在定时器到点时会 `InvalidateRect` 覆盖层，于是这条路径既能
/// 把面板改动同步进配置，也能在开关翻转时唤醒/休眠缓冲——两者都不依赖"覆盖层是否
/// 恰好在出帧"（三项功能全关时它本来就不出帧，而那正是用户去打开关的时刻）。
///
/// 覆盖层的 z 序守护（补丁 014）也挂在这个周期上：同样是"对账"性质，且 250ms 足够短，
/// 被置顶窗口盖住到重新插回顶部之间的间隙用肉眼看不出来。
const PANEL_POLL: Duration = Duration::from_millis(250);

/// 鼠标穿透态对账的**短期周期**。GIF 选框确认走的是 `app.channel` 消息（`set_click_through`
/// 的 window_op 在那条路径会被 windui 丢弃，见 `drain_channels`），所以穿透翻转不能依赖
/// 通道回调本身，必须由**事件路径的 interval** 落地。选框期间覆盖层持续出帧，这个 interval
/// 会高频触发；状态稳定时 `sync_mouse_mode` 幂等提前返回，零平台调用。
const MOUSE_POLL: Duration = Duration::from_millis(33);

/// 覆盖层的**鼠标穿透三态**。
///
/// 底层只有一位配置（`WS_EX_TRANSPARENT`），但"要不要交给 NCHITTEST 精判"分三档：
/// - [`Transparent`](MouseMode::Transparent)：置 `WS_EX_TRANSPARENT`，OS 命中直接跳过
/// 本窗，一切穿透（既有非叠层态）。
/// - [`Interactive`](MouseMode::Interactive)：清掉 `WS_EX_TRANSPARENT`，整窗可由
/// NCHITTEST 收鼠标（标注 / 截图区域选择）；`on_nchit` 对所有点返回 `Client`。
/// - [`GifRegion`](MouseMode::GifRegion)：清掉 `WS_EX_TRANSPARENT`，由 NCHITTEST **选点**
/// 命中：8 手柄与边框带返回 `Client`（可拖），选区内部/外部返回 `Transparent`
/// （录屏要在框内操作被录应用，必须穿透）。见 `eventloop.rs` 的 `on_nchit`。
/// ★ 门是 [`Runtime::drag_interaction_enabled`]（GIF 选框**或**长截图就绪态）——
/// 实测：只认 GIF 时长截图就绪态落到 `Transparent`，OS 直接跳窗，
/// NCHITTEST 根本不被问，"选框结束后无法调整"。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MouseMode {
    Transparent,
    Interactive,
    GifRegion,
}

/// 贴图「另存为」快捷键。
///
/// 不是可配置项（用户口径：*"选中某张被 pin 图片，Ctrl+S 可以弹出另存为的文件对话框"*）。
/// **只在有选中贴图时生效**——没选中就完全不看这个组合，绝不会拦下用户在别的程序里
/// 按的 Ctrl+S（这也是选中态必须在点到别处时解除的原因，见 `Runtime::note_pointer_down`）。
const PIN_SAVE_HOTKEY: &str = "Ctrl+S";

/// 注册 Segoe MDL2 Assets 作为私用区（PUA）回退字体——搜索框放大镜 `U+E71E` 用。
///
/// 注册失败（老系统缺 `segmdl2.ttf`）只让图标退化成方框，其余文本不受影响。
/// 路径不用盘符字面量：`WINDIR` 缺失时用 `SYSTEMDRIVE` 拼（与 RuPix 同一条 hygiene 口径）。
fn register_icon_font() {
    let windir = std::env::var("WINDIR").unwrap_or_else(|_| {
        format!(
            "{}\\Windows",
            std::env::var("SYSTEMDRIVE").unwrap_or_default()
        )
    });
    let path = format!("{windir}\\Fonts\\segmdl2.ttf");
    if let Err(e) = windui::text::register_private_use_font(&path, "Segoe MDL2 Assets") {
        log::warn!("注册图标字体失败（搜索图标会显示为方框）：{e}");
    }
}

fn draw_gif_frame(
    canvas: &mut dyn Canvas,
    sel: ScreenRect,
    map: &crate::runtime::layer::WorldMap,
    accent: FrameAccent,
    with_handles: bool,
) {
    let t = FRAME_LOGICAL;
    let (x, y) = map.to_window(sel.x as f32, sel.y as f32);
    let w = map.len_to_window(sel.w as f32);
    let h = map.len_to_window(sel.h as f32);
    // 往外撑一整条边的厚度：结果矩形的四条边都落在选框之外。
    let (x, y, w, h) = (x - t, y - t, w + 2.0 * t, h + 2.0 * t);
    let c = accent.rgb();
    let paint = WPaint::fill(Color::rgba(c.0, c.1, c.2, 255));
    for r in [
        (x, y, w, t),
        (x, y + h - t, w, t),
        (x, y, t, h),
        (x + w - t, y, t, h),
    ] {
        canvas.fill_rect(r.0, r.1, r.2, r.3, &paint);
    }
    // 8 个手柄：四角 + 四边中点，各自一个同色小方块。中心落在同一外框 `(x,y,w,h)`
    // 的四个角与四条边中点——与 `core::gif_zone::hit_gif_zone` 的锚点是同一套几何，
    // 保证"画了对点能点中"。
    // ★ **采集 / 录制态一律不画手柄**（`with_handles` 由各调用方按交互门给）：
    // 手柄方块中心压在外框线上，有 `hp/2 - t` 那半截伸进选区内部，会被拍进每一帧——
    // 长截图实测（BitBlt，页面滚动时画布上每隔约一帧高一串色块），
    // GIF / 选区 MP4 实测（DXGI，产物四周挂着一圈录中色的手柄块）。
    // 采集态区域固定、交互门关闭，手柄没有存在意义，整个省掉。
    if with_handles {
        let hp = HANDLE_LOGICAL;
        let (cx, cy) = (x + w / 2.0, y + h / 2.0);
        let hs = hp / 2.0;
        let handles = [
            (x - hs, y - hs),
            (x + w - hs, y - hs),
            (x - hs, y + h - hs),
            (x + w - hs, y + h - hs),
            (cx - hs, y - hs),
            (cx - hs, y + h - hs),
            (x - hs, cy - hs),
            (x + w - hs, cy - hs),
        ];
        for (hx, hy) in handles {
            canvas.fill_rect(hx, hy, hp, hp, &paint);
        }
    }
}

struct OverlayCanvas {
    runtime: Rc<RefCell<Runtime>>,
    /// 世界（**物理**像素）→ 窗口本地（**逻辑**像素）的缩放。
    ///
    /// ★★ 不再在启动时冻结（修复"特效不落在鼠标上"）。真正光栅的是
    /// `Canvas::dpi_scale()`（windui = `GetDpiForWindow`，`WM_DPICHANGED` 实时更新），
    /// 所以这里必须取**同一个数**：每帧在 [`Self::sync_view`] 里由 canvas 自己反推。
    /// 旧实现用 `GetDpiForSystem()`（本进程是 **PMv2**，MS 文档明确不适用）**且只读一次**：
    /// 运行期任何 DPI / 显示变化都让两套 DPI 分家，上屏位置 = 光标 × (窗口DPI / 系统DPI)，
    /// 表现为特效整体偏离光标；重启后两条重新读取又一致，正是用户反馈的"重启之后就好了"。
    scale: Cell<f32>,
    /// 世界 → 窗口的平移量（= 负的虚拟屏原点 × scale）。与 [`Self::scale`] 同源同步。
    dx: Cell<f32>,
    dy: Cell<f32>,
    /// 当前虚拟桌面矩形（物理像素，原点可为负）。插拔显示器 / 切分辨率都会改它，
    /// 每帧对账（4 次 `GetSystemMetrics`，微秒级，不进帧预算）。
    vs: Cell<ScreenRect>,
    /// 覆盖层窗口当前的**客户区**（物理像素，虚拟桌面坐标）。
    ///
    /// ★ 窗口可能被缩到桌宠那块（补丁 103：只有桌宠时覆盖层只占那一小块），
    /// 原点便不再是虚拟屏原点 —— 世界 ↔ 窗口的换算必须跟着**窗口**走，
    /// 故这里存窗口矩形而不是 `vs`。
    client: Cell<ScreenRect>,
    /// 已发布给 windui 的内容区域（`None` = 还没发布过）。
    ///
    /// 区域在**本帧画完之后**发布、**下一帧**才生效（换区域要重建后备缓冲，
    /// 不能在一帧画到一半时换画布）。这个字段用于判"要不要发布"与"要不要补一帧"。
    published: Cell<Option<windui::platform::OverlayContentRegion>>,
    /// 直播中鼠标特效缩窗的累积区域。`Some` 表示上一帧仍在按特效缩窗；
    /// 只增不减，直到特效熄火或画布几何变化，避免移动特效被裁掉。
    trail_region: Cell<Option<ScreenRect>>,
    /// 上一次见到的 DPI。只在真的变了时才把 UI 缩放推给模块（免去每帧写 Runtime）。
    dpi: Cell<f32>,
    /// 上次见到的 windui 后备缓冲代数（**补丁 032**）。代数变了 = 缓冲被重建/释放
    /// （休眠、resize），上一帧内容不复存在 → 聚光灯增量缓存作废，整窗重画。
    buf_gen: std::cell::Cell<u32>,
    /// GIF 选框拖拽进行态（`Option :: 选中了哪个区 + 上一次的**世界物理**鼠标点）。
    /// 用于跨帧累加位移（见 `Runtime::gif_resize_or_move` 对增量语义的要求）。
    gif_drag: std::cell::Cell<Option<GifDrag>>,
}

/// GIF 选区一次拖拽的快照：命中的交互区 + 上一帧鼠标的**世界物理**坐标。
#[derive(Clone, Copy)]
struct GifDrag {
    zone: HitZone,
    /// 按下那一刻命中的是**哪条流**的选框（见 [`zone_with_target_at`]）。
    ///
    /// ★ 双流共存后路由不能再按"哪条流挂着"猜——两条流的选框可以同时
    /// 挂着，按流存在性分派会把 GIF 框的拖拽套到长截图框头上。按下时记下归属，
    /// 移动全程跟着这一档走。`None` = 编辑态档（它的选区拖拽走全局钩子
    /// `Runtime::edit_drag`，窗口这条路径只抢捕获不动选区，与旧版行为一致）。
    target: Option<DragTarget>,
    last_x: i32,
    last_y: i32,
}

/// 窗口事件路径上，一次选框拖拽归属的流。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum DragTarget {
    /// 录制流（GIF / 选区 MP4，`gif_sel`）。
    Gif,
    /// 滚动流（长/宽截图就绪框，`scroll_ready`）。
    Scroll,
}

/// DPI 缩放下限保护：`GetDpiForWindow` 失败返 0，除零会让 `scale` 变 inf、整屏坐标
/// 算成 NaN，特效会彻底消失。兜到 1.0（= 100%），宁可错位也别消失。
fn safe_dpi(dpi: f32) -> f32 {
    if dpi.is_finite() && dpi > 0.01 {
        dpi
    } else {
        1.0
    }
}

impl OverlayCanvas {
    /// `inner` 是否完整落在 `outer` 内（屏幕物理坐标；用 i64 防边界相加溢出）。
    fn screen_contains(outer: ScreenRect, inner: ScreenRect) -> bool {
        let inner_right = i64::from(inner.x) + i64::from(inner.w);
        let inner_bottom = i64::from(inner.y) + i64::from(inner.h);
        let outer_right = i64::from(outer.x) + i64::from(outer.w);
        let outer_bottom = i64::from(outer.y) + i64::from(outer.h);
        i64::from(inner.x) >= i64::from(outer.x)
            && i64::from(inner.y) >= i64::from(outer.y)
            && inner_right <= outer_right
            && inner_bottom <= outer_bottom
    }

    fn new(runtime: Rc<RefCell<Runtime>>, vs: ScreenRect, dpi: f32) -> Self {
        let dpi = safe_dpi(dpi);
        let scale = 1.0 / dpi;
        Self {
            runtime,
            scale: Cell::new(scale),
            dx: Cell::new(-(vs.x as f32) * scale),
            dy: Cell::new(-(vs.y as f32) * scale),
            vs: Cell::new(vs),
            client: Cell::new(vs),
            published: Cell::new(windui::platform::overlay_content_region()),
            trail_region: Cell::new(None),
            dpi: Cell::new(dpi),
            buf_gen: std::cell::Cell::new(windui::platform::overlay_buffer_generation()),
            gif_drag: std::cell::Cell::new(None),
        }
    }

    /// ★★ 每帧把「世界 → 逻辑」的换算对齐到 **canvas 自己的 DPI**。
    ///
    /// 这是"特效落在鼠标上"的唯一保障：[`render::translate_offset`] 用的 `scale` 与
    /// canvas 光栅用的 `dpi_scale()` 必须是**同一个数**。canvas 的 DPI 由 windui 在
    /// `WM_DPICHANGED` 里更新（`GetDpiForWindow`），我们跟着它走，就再也不会出现
    /// "画布重缩放了、换算还停在旧值"的错配——**两者由构造保证恒等**，不依赖任何通知。
    ///
    /// 顺带对账虚拟屏几何：插拔显示器 / 切分辨率会改原点，副屏在主屏左侧时 x 为负，
    /// 不刷新 `dx/dy` 副屏上的特效会整体错位。
    fn sync_view(&self, canvas: &dyn Canvas) {
        let dpi = safe_dpi(canvas.dpi_scale());
        let scale = 1.0 / dpi;
        self.scale.set(scale);

        let vs = crate::platform::display::virtual_screen();
        if vs != self.vs.get() {
            self.vs.set(vs);
            self.trail_region.set(None);
            // 模块侧（拖尾边界、放大镜取样）用的是 Runtime 里那份，一并刷新。
            self.runtime.borrow_mut().set_screen(vs);
        }
        // ★ 补丁 103：平移量的原点必须是**窗口客户区**，不是虚拟屏原点 ——
        // 窗口可能被缩到桌宠那块（只有桌宠在画时），原点随之改变。
        let client = self.effective_client_rect();
        self.client.set(client);
        self.dx.set(-(client.x as f32) * scale);
        self.dy.set(-(client.y as f32) * scale);

        if (dpi - self.dpi.get()).abs() > f32::EPSILON {
            self.dpi.set(dpi);
            // 面板 / 标注按逻辑像素设计，DPI 变了要按新比例换算成世界单位。
            self.runtime.borrow_mut().drawing.set_ui_scale(dpi);
        }
    }

    /// 覆盖层窗口此刻的客户区（物理像素，虚拟桌面坐标）。
    ///
    /// 宿主声明了内容区域时以它为准（区域就是窗口该在的位置与大小）；没声明时
    /// 窗口铺满整块虚拟桌面。
    fn effective_client_rect(&self) -> ScreenRect {
        Self::client_rect_for(windui::platform::overlay_content_region(), self.vs.get())
    }

    /// [`Self::effective_client_rect`] 的纯函数版（单测用）。
    pub(crate) fn client_rect_for(
        region: Option<windui::platform::OverlayContentRegion>,
        vs: ScreenRect,
    ) -> ScreenRect {
        match region {
            Some(r) => ScreenRect {
                x: r.x,
                y: r.y,
                w: r.w,
                h: r.h,
            },
            None => vs,
        }
    }

    /// 覆盖层窗口对应的世界换算器（世界物理 ↔ 窗口本地逻辑）。
    ///
    /// ★ 原点用**窗口客户区**而不是虚拟屏原点：补丁 103 之后覆盖层窗口会被缩到
    /// 桌宠那块，原点不再是虚拟屏原点，换算必须跟着窗口走。
    fn window_map(&self) -> WorldMap {
        // DPI 口径与 `zone_with_target_at` 一致（系统 DPI），两处不能分家 ——
        // 命中判定与坐标换算用不同的 DPI 会让"画着的框"与"点得中的框"错位。
        WorldMap::with_dpi(
            self.client.get(),
            WorldMap::new(self.vs.get()).dpi(),
        )
    }

    /// 世界坐标矩形 → 覆盖层设备像素矩形（与 `render::View` 同一套映射），
    /// 并向四周扩 1px 吸收取整误差（抗锯齿的 2px 外扩已在 Runtime 侧做掉）。
    fn to_device(&self, r: crate::core::geometry::Rect) -> (i32, i32, i32, i32) {
        let (scale, dx, dy) = (self.scale.get(), self.dx.get(), self.dy.get());
        let x0 = (r.x * scale + dx).floor() as i32 - 1;
        let y0 = (r.y * scale + dy).floor() as i32 - 1;
        let x1 = ((r.x + r.w) * scale + dx).ceil() as i32 + 1;
        let y1 = ((r.y + r.h) * scale + dy).ceil() as i32 + 1;
        (x0, y0, x1 - x0, y1 - y0)
    }

    /// 命中 GIF 区划中的哪个交互带：把世界坐标点换算到[选区 + 手柄几何]的同一刻度，
    /// 交给纯函数 `hit_gif_zone`。若当前无交互选区返回 `None`。
    fn gif_zone_at(&self, wx: i32, wy: i32) -> HitZone {
        zone_at_rt(&self.runtime, wx, wy)
    }

    /// GIF 选区**调整**阶段的实时放大镜同步。**每帧由 `paint` 调一次**（见那里的长注释：
    /// 为什么不能用鼠标事件驱动）。
    ///
    /// - `Some((wx, wy))`：光标的世界物理位置（本帧 `live_cursor`）。落在**可调整带**
    /// （边框带 / 4 角 / 4 边中点）上就显示放大镜，否则收起。
    /// - `None`：交互前提已经没了（选区被清掉 / 开始录制 / 退出交互态）→ 无条件收起。
    ///
    /// ★ 判据直接复用 [`Self::gif_zone_at`]，因为它与"鼠标往哪走"是同一套几何：
    /// 它返回 `HitZone::None` 的两个场合（**选区内部**与**选区外部**）正是要**穿透**给
    /// 被录应用的位置，那里放一块取景器既没用也碍事；而 `Some(_)` 恰好就是用户正在
    /// 对位的地方 —— 这就是"精细调整需要放大镜"的全部范围。
    fn sync_gif_magnifier(&self, at: Option<(i32, i32)>) {
        let zone = at.map_or(HitZone::None, |(wx, wy)| self.gif_zone_at(wx, wy));
        let mut rt = self.runtime.borrow_mut();
        // 录制中 / 倒计时中 / 无选区 / 长截图采集中：`gif_zone_at` 已经给了 `None`，
        // 这里再挡一层合并交互门（GIF 交互或长截图就绪），保证"不可交互"与
        // "不显示放大镜"永远同进同退。
        if zone == HitZone::None || !rt.drag_interaction_enabled() {
            rt.region_magnifier.hide();
            return;
        }
        let screen = rt.screen;
        if let Some((wx, wy)) = at {
            rt.region_magnifier
                .update_live((wx as f32, wy as f32), screen);
        }
    }

    /// 截图**编辑态**的放大镜同步（每帧由 `paint` 调一次，与 [`Self::sync_gif_magnifier`]
    /// 同构；差别只在**源**）。
    ///
    /// ★ 源必须是**冻结帧**（`shot_edit_frame()`），不能用 `update_live` 现抓：编辑态下
    /// 屏上那块已经被我们自己的画布盖住了 —— 冻结帧在底下、笔迹在上面，实时抓屏抓到的是
    /// "我刚画的那一笔放大 4 倍"，越看越糊。区域选择阶段用冻结帧的理由（"看清边界压在哪个
    /// 源像素上"）在这里原样成立。
    ///
    /// ★ 显隐判据与 GIF 那条一字不差：光标落在**交互带**（边框带 / 4 角 / 4 边中点）上才
    /// 显示。编辑态整屏都是我们的窗（`on_nchit` 回 `Client`），所以"框内/框外"两点在本
    /// 函数据说 `HitZone::None` —— 那里是画笔的地盘，放一块取景器只会挡着落笔。
    fn sync_edit_magnifier(&self, at: Option<(i32, i32)>) {
        let zone = at.map_or(HitZone::None, |(wx, wy)| {
            self.runtime.borrow().shot_edit_zone_at(wx, wy)
        });
        let mut rt = self.runtime.borrow_mut();
        if zone == HitZone::None || !rt.shot_edit_active() {
            // 与调用点的 `is_shown()` 门同理：`hide()` 会真去 `ShowWindow(SW_HIDE)`，
            // 而编辑态下"光标在框内"是常态（用户大多时间在画画）→ 不加门就是每帧一次白付。
            if rt.region_magnifier.is_shown() {
                rt.region_magnifier.hide();
            }
            return;
        }
        let Some(frame) = rt.shot_edit_frame() else {
            rt.region_magnifier.hide();
            return;
        };
        let screen = rt.screen;
        if let Some((wx, wy)) = at {
            rt.region_magnifier
                .update(&frame, (wx as f32, wy as f32), screen);
        }
    }

    /// ★ 数位板直通：把一条**笔**指针事件换算成世界坐标喂进输入队列（与钩子同一
    /// 条路，绘制/拖尾/截图编辑等消费方无感知）。返回 true = 已消费。
    ///
    /// 坐标换算与 GIF 拖拽那条完全同源：`pe.pos` 是窗口本地，经 `WorldMap` 回世界
    /// 物理。`PEN_ACTIVE`/`PEN_LAST_MS` 在这里维护（`core::state`，下沉），
    /// 钩子线程据此丢弃翻译层补发的迟到鼠标消息（见 `core::state` 的说明）。
    fn pen_drive_drawing(&mut self, ctx: &mut EventCtx, pe: &windui::event::PointerEvent) -> bool {
        let (wx, wy, armed) = {
            let rt = self.runtime.borrow();
            let map = self.window_map();
            let (fx, fy) = map.to_world(pe.pos.x as f32, pe.pos.y as f32);
            // ★ 「标注开没开」用 `DrawMode` 判（`Off` 之外都算在用）。**不能**用
            // `is_drawing()`：后者在"笔画已在进行"时才为真，笔尖刚接触时必然是
            // false——拿它当门，笔就永远起不了笔（见调用点的注释）。
            let armed = !matches!(
                rt.drawing.controller().mode(),
                crate::modules::drawing::controller::DrawMode::Off
            );
            (fx.round() as i32, fy.round() as i32, armed)
        };
        if !armed {
            return false;
        }
        let now = crate::platform::win_util::tick_ms();
        let ord = std::sync::atomic::Ordering::Relaxed;
        // windui 的事件按钮类型与本项目 `core::events` 的不是同一个，按下/抬起只认
        // 笔尖（windui 补丁 093 把笔尖映成 Left）。
        let tip = pe.button == windui::event::MouseButton::Left;
        // ★ 投递走与鼠标钩子**同一个** mpsc 队列，绝不在事件回调里 `borrow_mut()`：
        // 本回调是在 `Runtime` 已被借用期间被调的，再借一次就是 `RefCell` 重入
        // panic；当时 release 档还是 `panic = "abort"`，重入 panic 直接把进程打挂——
        // 实测：一次笔点按 → "RefCell already mutably borrowed" → 程序毫无
        // 征兆地没了（abort 同日移除，但"回调只入队"的铁律不变）。
        let send = |ev: crate::core::events::InputEvent| {
            if let Some(tx) = crate::platform::input::hook::HOOK_TX.get() {
                let _ = tx.send(ev);
            }
        };
        match pe.kind {
            PointerKind::Down if tip => {
                crate::core::state::PEN_ACTIVE.store(true, ord);
                crate::core::state::PEN_LAST_MS.store(now, ord);
                // ★ 诊断：一条笔画一行。真机验证"起笔还有没有延迟"就看这行的时间戳
                // 比同一次点按的鼠标钩子日志早多少——早 = 直通生效；没有这行 =
                // `WM_POINTER` 根本没到本窗（那就要去查窗口穿透样式）。
                log::info!("笔直通: Down @ ({wx},{wy})");
                // 捕获：后续 Move/Up 即使笔尖滑出窗口也要继续送到本窗，否则一笔断线。
                ctx.capture();
                send(InputEvent::MouseDown {
                    button: crate::core::events::MouseButton::Left,
                    x: wx,
                    y: wy,
                    time_ms: now,
                });
            }
            // ★ 悬停（笔尖没接触）不走这条：`PEN_ACTIVE` 为 false 时钩子照常投递，
            // 两条路同时喂会把一笔画两遍。
            PointerKind::Move if crate::core::state::PEN_ACTIVE.load(ord) => {
                crate::core::state::PEN_LAST_MS.store(now, ord);
                send(InputEvent::MouseMove {
                    x: wx,
                    y: wy,
                    time_ms: now,
                });
            }
            PointerKind::Up if tip => {
                crate::core::state::PEN_LAST_MS.store(now, ord);
                send(InputEvent::MouseUp {
                    button: crate::core::events::MouseButton::Left,
                    x: wx,
                    y: wy,
                    time_ms: now,
                });
                crate::core::state::PEN_ACTIVE.store(false, ord);
                // 必须显式还捕获，否则覆盖层永久持有 OS 捕获并吞掉后续全局操作。
                ctx.release_capture();
            }
            _ => return false,
        }
        request_repaint();
        true
    }
}

/// 命中**当前可拖选区**的交互带（模块级，供覆盖层根画布与两个区域级钩子共用）。
///
/// 「当前可拖选区」有三档。**前两档可以同时挂着**（双流共存，用户口径
/// "长截图、宽截图、gif 录制、区域录屏……要允许多个同时存在"）：
/// - GIF 选框（`gif_selection()`）——注意这里**不**再叠 `gif_interaction_enabled()`：
/// 录制中边框仍归我们（框内穿透给被录应用，边框没必要跟着穿透），拖拽本身另有闸门
/// （`OverlayCanvas::on_event` 的交互门早退）。
/// - 长截图**就绪态**选框（`scroll_ready()`）——手柄/边框带可拖。**只认就绪**：采集中的
/// 边框不是交互物（覆盖层必须全穿透，用户要在框边附近操作目标页面），手柄也不画。
/// - 截图**编辑态**的选区（`shot_edit_selection()`）——这一档要的是"边框带能拖、框内给画笔"。
///
/// 三档共用 `core::gif_zone` 那一套几何与尺寸（`hit_zone_at`），所以"画出来的手柄"与
/// "拖得到的位置"在任何一档里都同源。`dpi` 取自 `WorldMap`（世界物理 ↔ 窗口逻辑的唯一
/// 换算器），逻辑 → 物理的换算在 `hit_zone_at` 内部做。
///
/// ★ 命中是**逐档查询**而非选一档：两框不重叠时各自拖得动；重叠处按 GIF → 长截图 →
/// 编辑态的次序取先命中者（与绘制次序一致，"先画的先接"）。编辑态是模态全屏，
/// 与前两档天然互斥，排最后只是兜底。
fn zone_at_rt(rt: &Rc<RefCell<Runtime>>, wx: i32, wy: i32) -> HitZone {
    zone_with_target_at(rt, wx, wy).0
}

/// [`zone_at_rt`] 的归属感知版：命中之外还答"这块交互带属于**哪条流**"。
///
/// 为什么需要归属：双流共存后，GIF 选框与长截图就绪框可以同时挂着，
/// 拖拽路由必须按**按下那一刻命中的那一档**走，而不能按"哪条流挂着"猜——后者在两流
/// 同挂时会把 GIF 框的拖拽套到长截图框头上。编辑态档返回 `None`（它的选区拖拽走全局
/// 钩子 `Runtime::edit_drag`，窗口这条路径不负责动它的选区）。
fn zone_with_target_at(
    rt: &Rc<RefCell<Runtime>>,
    wx: i32,
    wy: i32,
) -> (HitZone, Option<DragTarget>) {
    let dpi = {
        let rt = rt.borrow();
        crate::runtime::layer::WorldMap::new(rt.screen).dpi()
    };
    {
        let rt = rt.borrow();
        if let Some(s) = rt.gif_selection() {
            let z = hit_zone_at(s, wx, wy, dpi);
            if z != HitZone::None {
                return (z, Some(DragTarget::Gif));
            }
        }
        if let Some(s) = rt.scroll_ready() {
            let z = hit_zone_at(s, wx, wy, dpi);
            if z != HitZone::None {
                return (z, Some(DragTarget::Scroll));
            }
        }
        if let Some(s) = rt.shot_edit_selection() {
            let z = hit_zone_at(s, wx, wy, dpi);
            if z != HitZone::None {
                return (z, None);
            }
        }
    }
    (HitZone::None, None)
}

impl Widget for OverlayCanvas {
    fn measure(&self, avail: Size, _style: &Style, _text: &mut dyn TextEngine) -> Size {
        avail
    }

    // ★ 右键必须收（用户实测"右键无法退出选区"）：windui 对非左键按下有
    // 节点级过滤（`wants_right_click()` 默认 false 时事件不进 `on_event`）。GIF / 长
    // 截图就绪态的选框调整阶段（`GifRegion` 模式下边框与手柄带是仅有的可点区），
    // 右键 = 退出调整态。其它模式收到右键也不动作（见 on_event 的分支门），
    // 行为与从前一致——标注 / 编辑态的右键语义仍留给画笔。
    fn wants_right_click(&self) -> bool {
        true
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
        // ★★ DPI / 虚拟屏对账，**必须在建帧之前**：换算用的 scale 取 canvas 自己的
        // DPI，与它光栅时用的是同一个数（详见 `sync_view`）。放最前面，本帧的
        // DrawList 就按新比例生成，不会有一帧的错配残留。
        self.sync_view(canvas);

        // ★ 补丁 032 修订：这里**不能**无条件清屏——增量帧（聚光灯挪洞）依赖
        // "缓冲里保留着上一帧内容"，整屏清掉再只画脏区＝整屏透明，特效全消失。
        // 清屏移到下方 match 的非增量分支里，与"整窗重画"配对。

        // 帧推进。★ 补丁 032：先对账缓冲代数——windui 后备缓冲被重建/释放过
        // （休眠、resize）时上一帧内容不复存在，增量缓存必须作废。
        {
            let mut rt = self.runtime.borrow_mut();
            let gen = windui::platform::overlay_buffer_generation();
            if gen != self.buf_gen.get() {
                self.buf_gen.set(gen);
                self.trail_region.set(None);
                rt.invalidate_spotlight();
            }
            rt.frame();
            rt.render();
        }

        // ★ 补丁 103：覆盖层窗口**按内容区域缩放**——只有桌宠在画时，窗口缩到
        // 桌宠那块，后备缓冲随之从整屏（1080p 8.3 MB / 4K 33 MB）降到那一小块。
        //
        // 区域**下一帧生效**：换区域要重建后备缓冲（画布尺寸变了），不能在一帧
        // 画到一半时换。故本帧读到的仍是 windui 正在用的那块（`sync_view` 已按
        // 它对齐平移量），这里发布的是"下一帧要用的那块"。
        let mut wait_for_region = false;
        {
            let rt = self.runtime.borrow();
            let mut region = rt.overlay_content_region();
            if rt.overlay_live_effect_context() {
                match rt.overlay_live_effect_bounds() {
                    Ok(Some(current)) => {
                        // 特效在动：区域只能沿上一帧向外扩，不能追着粒子收缩——
                        // 窗口要下一帧才重建，这帧画的内容必须始终落在上一块缓冲里。
                        let merged = match self.trail_region.get() {
                            Some(prev) => {
                                let x0 = i64::from(prev.x).min(i64::from(current.x));
                                let y0 = i64::from(prev.y).min(i64::from(current.y));
                                let x1 = (i64::from(prev.x) + i64::from(prev.w))
                                    .max(i64::from(current.x) + i64::from(current.w));
                                let y1 = (i64::from(prev.y) + i64::from(prev.h))
                                    .max(i64::from(current.y) + i64::from(current.h));
                                ScreenRect::new(
                                    x0 as i32,
                                    y0 as i32,
                                    (x1 - x0) as i32,
                                    (y1 - y0) as i32,
                                )
                            }
                            None => current,
                        };
                        // 当前画布(上一帧的区域)装不下这一帧的内容时不能先裁掉：
                        // 区域下一帧才生效，本帧先空一拍，等新缓冲就位再画。
                        if !Self::screen_contains(self.client.get(), current) {
                            wait_for_region = true;
                        }
                        self.trail_region.set(Some(merged));
                        region = merged;
                    }
                    Ok(None) => {
                        // 特效还活着但这帧没有可测绘制内容：保留上一块区域，别让
                        // 刚淡出的上一帧残留被 1×1 缓冲瞬间裁掉。
                        if let Some(prev) = self.trail_region.get() {
                            region = prev;
                        }
                    }
                    Err(()) => {
                        // 出现无法安全估界的指令（描边/文字等），立刻回到整屏。
                        if !Self::screen_contains(self.client.get(), region) {
                            wait_for_region = true;
                        }
                        self.trail_region.set(None);
                    }
                }
            } else {
                self.trail_region.set(None);
            }
            let region = windui::platform::OverlayContentRegion {
                x: region.x,
                y: region.y,
                w: region.w,
                h: region.h,
            };
            if self.published.get() != Some(region) {
                windui::platform::set_overlay_content_region(Some(region));
                self.published.set(Some(region));
                // 区域变了就得保证下一帧真的出帧 —— 覆盖层空闲时本来不出帧，
                // 区域也就没人去应用（窗口会一直停在旧尺寸）。
                request_repaint();
            }
        }
        if wait_for_region {
            // 让选中的新区域下一帧生效；这一帧不往旧缓冲区里画（避免把特效裁掉）。
            request_repaint();
            return;
        }

        // 绘制 DrawList。增量帧（聚光灯挪洞）跳过整窗清屏、只画脏区，并请后端
        // 只呈现脏区；其余帧维持「清屏 + 整窗重画 + 整窗呈现」。
        let rt = self.runtime.borrow();
        // ★ 选框挂着（GIF 选框**或**截图编辑态**或**长截图边框）时一律整窗：边框/手柄是
        // paint 直接画上缓冲的（不在 `draw_list` 里），会把缓冲弄"脏"到增量恢复认不出来。
        let gif_up = rt.gif_selection().is_some();
        let scroll_up = rt.scroll_frame().is_some();
        let frame_up = gif_up || scroll_up || rt.shot_edit_selection().is_some();
        let partial = if frame_up {
            None
        } else {
            rt.partial_frame_dirty()
        };
        match partial {
            Some(world_rect) => {
                let (x, y, w, h) = self.to_device(world_rect);
                windui::platform::request_overlay_partial_present(x, y, w, h);
            }
            None => {
                // 清除上一帧残留
                canvas.clear_rect(0.0, 0.0, bounds.w as f32, bounds.h as f32);
            }
        }
        // ★ `self.scale/dx/dy` 已由本帧开头的 `sync_view` 对齐到 canvas 自己的 DPI，
        // 与 canvas 光栅用的是同一个数 → 世界物理坐标经这一来一回恒等还原，特效必然
        // 落在鼠标上（详见 `sync_view` 的说明）。
        render::translate_offset(
            &rt.draw_list,
            canvas,
            self.scale.get(),
            self.dx.get(),
            self.dy.get(),
        );

        // ★ 选框边框。共用同一个 `draw_gif_frame`（几何、手柄数、命中判定全同源），
        // 只有语义色不同：长截图就绪=蓝/采集中（紫）、GIF 选框（蓝 / 录中红）、截图编辑态
        // （琥珀）。画在**覆盖层主窗**上，所以它天然穿透——框内区域照常可点、可打字，
        // 不会像独立窗口那样挡住用户要录/要截的东西。
        // ★ 长截图的边框必须整体落在采集区**外**（`draw_gif_frame` 正是外扩一整条边）：
        // 采集走 GDI `BitBlt`（含 CAPTUREBLT，分层窗照抓），压在框内的哪怕 1px 都会被
        // 自己拍进拼接器——顶部那几行恒定色会被粘性头部检测误学成"页面头部"。
        // 手柄同理（实测：手柄半截伸进框内被拍进每一帧，画布上每隔一帧高
        // 一串色块）——长截图两态都**不画手柄**（就绪态也没有拖拽交互）。
        //
        // ★★ 三段是**并行绘制**而不是 else-if 互斥（用户口径："长截图、宽
        // 截图、gif 录制、区域录屏……要允许多个同时存在"）：录制流（GIF/选区 MP4 共
        // `gif_sel`）与滚动流（长/宽截图共 `scroll_ready`/`scroll`）的选框**可以同时
        // 挂着**——上一版写成 else-if，两条流同开时只有先判定的一档被画出来，另一条
        // 流"按钮条在、选框没了"（正是用户实测的毛病）。编辑态是模态全屏（冻结帧盖住
        // 一切），与前两档天然互斥，排最后无害。
        // ★ 几何换算器（`WorldMap`）三段共用一个（只挂在 `frame_up` 时才建——普通
        // 特效帧一档选框都没有，别白付一次 `dpi_scale()` Win32 调用）：双流同挂时
        // 一帧内两段都要画，各建各的就是每帧多付一次，没必要。
        if frame_up {
            let map = self.window_map();
            if let Some((sel, active)) = rt.scroll_frame() {
                // 两段式配色与手柄：就绪=蓝+手柄（可拖拽调整，交互带由 `zone_at_rt` 的
                // scroll_ready 档同源给出）；采集=紫+**无手柄**（覆盖层全穿透，且手柄伸进
                // 框内的半截会被 BitBlt 拍进帧里—— 实测的色块教训）。
                let accent = if active {
                    FrameAccent::Scroll
                } else {
                    FrameAccent::Select
                };
                draw_gif_frame(canvas, sel, &map, accent, !active);
            }
            if let Some(sel) = rt.gif_selection() {
                // ★ 录中红按**选框归属的格式**判（`gif_armed` 已按 `sel_kind` 对账）：录区 MP4
                // 时边框同样要变红 —— 两套录制共用一条选框，颜色语义必须一致。
                let accent = if rt.gif_armed() {
                    FrameAccent::Recording
                } else {
                    FrameAccent::Select
                };
                // ★ 手柄只跟**交互门**走（`gif_interaction_enabled`）：录制 / 倒计时中交互本来就
                // 关着，手柄没有存在意义；而它们有 `hp/2 − t` 那半截伸进选区内部——DXGI 抓的
                // 是整个合成桌面，选框内任何覆盖层像素都会被拍进每一帧（GIF 与选区 MP4 同中
                // 招）。这与长截图的教训是同一课：采集态不画手柄。绘制与命中同门，
                // 「画了的才点得中、点得中的都画着」两条不变式同时保住。
                draw_gif_frame(canvas, sel, &map, accent, rt.gif_interaction_enabled());
            }
            if let Some(sel) = rt.shot_edit_selection() {
                draw_gif_frame(canvas, sel, &map, FrameAccent::Editing, true);
            }
        }

        // 续帧
        let window = Rect::new(0, 0, bounds.w, bounds.h);
        match rt.overlay_frame_demand() {
            FrameDemand::Now => request_repaint_in(window),
            // 定时变化（按键弹窗/标注提示的淡出）：报出截止时刻，平台睡到那时再唤醒，
            // 中间一帧都不出。
            FrameDemand::After(ms) => request_repaint_in_after(window, ms as u64),
            FrameDemand::Idle => {}
        }
        // ★ GIF 选框 / 长截图**就绪态**挂着时补一次重绘：覆盖层可能正停在 park 态，不补的
        // 话"刚框好"那一帧要等到下一次任何唤醒才画出来（表现为边框迟迟不出现）。GIF 录制
        // 中也要持续出帧，否则边框不会从蓝变红（按钮文字是固定的，这是唯一的状态信号）。
        // 长截图就绪态同理需要**连续出帧**——放大镜是帧驱动的（见下），门没帧就永远不出。
        //
        // ★★ 截图**编辑态**刻意**不**跟这一条（我第一版写的是 `frame_up`，那是错的）：
        // 编辑态的屏面（冻结帧 + 压暗 + 工具栏 + 边框）**静止时一个像素都不变**，唯一的
        // 动态元素是光标放大镜，而它随鼠标移动走 —— 移动会经输入桥接送来 `UiMsg::Input`，
        // `input_needs_frame()`（含 `is_drawing()`）为真 → 自带一次重绘。这里再无脑续帧，
        // 就退化成"整屏 CPU 软渲染以刷新率空转"，正是 `Runtime::frame_demand` 那条
        // "标注模式空闲时必须报 Idle"的注释专门防的事（症状：进编辑态 CPU 一直满着）。
        // 进场那一帧由 `UiMsg::ShotEditChanged` 负责（它解 park + 重绘）。
        // ★ 长截图**就绪态**与 GIF 选框同类（短暂、可拖、带放大镜的交互态），走同一条
        // 续帧先例；**采集态**不跟（边框静止，250ms 对账足够）。
        if gif_up || rt.scroll_ready().is_some() {
            request_repaint_in(window);
        }
        drop(rt);
        // ★★ GIF 选区**调整**阶段的放大镜：**每帧按本帧真实光标对齐一次**。
        //
        // ★★★ 为什么必须帧驱动，不能用 `PointerKind::Move` 事件驱动（我第一版就是这么写的，
        // 是错的）：`MouseMode::GifRegion` 下 `on_nchit` 对**选区内部与选区外部**回
        // `HTTRANSPARENT` —— 那两处要穿透给被录应用。而 `HTTRANSPARENT` 意味着
        // **那些点上覆盖层根本收不到 `WM_MOUSEMOVE`**（windui 的 `PointerEvent` 来自它
        // 自己的窗口过程，`platform/win32` 的 `WM_MOUSEMOVE`），于是：
        //
        // 悬停在边框带 → 放大镜出现 → 移进框内（想点"开始"）→ **永远等不到收起事件**
        // → 放大镜赖在屏上一块（用户一点"开始录制"就会看到）。
        //
        // 拖拽之所以"看起来是事件驱动在工作"，只是因为 Down 时 `ctx.capture()` 了，
        // 捕获态下所有移动都会送进来 —— 悬停没有这层保护。
        //
        // 帧驱动与命中测试**完全无关**，而 GIF 选框挂着时覆盖层本来就在连续出帧
        // （上面那条 `request_repaint_in`），所以这条路是白拿的。
        //
        // ★ 也不额外调 Win32 取光标：`rt.frame()`（本函数开头）刚用 `display::cursor_pos()`
        // 刷过 `live_cursor`——**物理像素、虚拟桌面坐标系，正好就是本模块用的世界坐标**
        // （`WorldMap::to_world` 的 `origin + local*dpi`）。项目里"光标跟随"特效早就是这么
        // 驱动的，注释原话是"消除画在事件过期坐标上的滞后"，与本处同一考虑。
        let (live, gif_live, edit_live, region_open) = {
            let rt = self.runtime.borrow();
            (
                rt.live_cursor,
                // ★ 合并门（GIF 交互或长截图就绪）：两条可拖流共用同一套"边框带显示
                // 放大镜、内部/外部收起"的几何（`sync_gif_magnifier` 内部按 zone 选点）。
                rt.gif_interaction_enabled() || rt.scroll_interaction_enabled(),
                rt.shot_edit_active(),
                rt.region_session_open(),
            )
        };
        if region_open {
            // ★ 区域选择窗开着 → 放大镜归**它**（源是它那份冻结帧，见
            // `layer::region::SnapRegionCanvas::track`），这里一个字都不能碰。
            // 为什么必须显式挡：主覆盖层此刻**可能也在出帧**（用户只要开着拖尾/标注/
            // 击键回显任一项，`input_needs_frame()` 就为真、覆盖层就不 park），
            // 而下面的 `sync_gif_magnifier(None)` 会 `hide()` —— 一 hide 就把区域窗
            // 刚出画的那块面板打掉，表现为"框选时放大镜根本没出现过"。
            // （我自己第一版就漏了这道门；`region_session_open()` 的注释记了为什么
            // 不能靠"覆盖层大概在 park 吧"来分工。）
        } else if edit_live {
            // ★ 截图**编辑态**：与 GIF 那条同构（帧驱动、按本帧真实光标对流），只换**源**
            // —— 这里的"屏幕"已经被我们自己的编辑画布（冻结帧 + 笔迹）盖住了，实时抓屏
            // 只会抓到"我刚画的那一笔"。所以源取冻结帧，与区域选择阶段同路
            // （`RegionMagnifier::update`）。
            self.sync_edit_magnifier(Some((live.0.round() as i32, live.1.round() as i32)));
        } else if gif_live {
            self.sync_gif_magnifier(Some((live.0.round() as i32, live.1.round() as i32)));
        } else if self.runtime.borrow().region_magnifier.is_shown() {
            // ★ `is_shown()` 门不能省：`PipWindow::hide()` 一旦窗已创建就会真去
            // `ShowWindow(SW_HIDE)`，而放大镜窗是**懒创建且用完不销毁**的（做过一次截图
            // 它就一直在）→ 不加门则标注态下每帧白付一次 Win32 调用。
            // `is_shown()` 纯读字段，零成本。
            self.sync_gif_magnifier(None);
        }
        // 边框直接画进了缓冲（draw_list 之外），缓冲不再等于"暗罩 + 光圈"，
        // 聚光灯增量缓存作废——选框消失后的第一帧必须整窗重画。
        if frame_up {
            self.runtime.borrow_mut().invalidate_spotlight();
        }
    }

    fn on_event(&mut self, ctx: &mut EventCtx, ev: &Event) -> bool {
        let Event::Pointer(pe) = ev else {
            return false;
        };
        // ★ 数位板直通：书写中且这条指针事件来自**笔** ——
        // 直接喂进与钩子同一条输入队列。为什么：笔的 `WM_POINTER` 在笔尖接触的当帧
        // 就到（windui 补丁 093 直通），而系统"指针→鼠标"翻译层补发的那份要晚 ~0.5s
        // 才被 `WH_MOUSE_LL` 看到（Windows Ink 已知行为）——旧实现只吃钩子那份，
        // 起笔的前半秒就整段延迟。只喂直通这份，笔即所见。
        // 鼠标永远不走这条（`pointer_is_pen` 只对笔为真）；触摸走 `WM_TOUCH` 管线
        // 也不受影响。笔杆键（右键）不用于书写，交给默认处理。
        // ★ 门只能是"这条事件来自笔"（`pointer_is_pen`）。**不能**再叠 `is_drawing()`：
        // `is_drawing()` 只在"笔画正在进行"时为真，而笔尖**刚接触**时还没有笔画——
        // 拿它当门等于"笔永远起不了笔"，只能干等翻译层迟到 ~0.5s 的那份鼠标按下把
        // 笔画开起来，之后笔的 Move 才被接管。这就是用户三报"起笔延迟"的真根因。
        // "标注开没开"由 [`Self::pen_drive_drawing`] 自己判。
        // 鼠标永远不走这条（`pointer_is_pen` 只对笔为真）；触摸走 `WM_TOUCH` 管线
        // 也不受影响。笔杆键（右键）不用于书写，交给默认处理。
        if windui::platform::pointer_is_pen() && self.pen_drive_drawing(ctx, pe) {
            return true;
        }
        match pe.kind {
            PointerKind::Down if pe.button == MouseButton::Left => {
                // ★ 命中判定只认"当前可交互的选区内"。录制/倒计时中或退出交互态后
                // `gif_zone_at` 返回 None，单击就穿通给被录应用（框内穿透）。
                // 世界坐标 = 窗口本地逻辑 + 虚拟桌面前置：windui 给的 `pe.pos` 是逻辑，
                // 先经 `WorldMap` 换算回世界物理再交给纯函数命中。
                let (wx, wy) = {
                    let rt = self.runtime.borrow();
                    // ★ 门是合并判据（GIF 交互或长截图就绪）：散开写就会出现命中/光标/
                    // 放大镜三处不同步的错位态（见 `drag_interaction_enabled` 注释）。
                    if !rt.drag_interaction_enabled() {
                        return false;
                    }
                    let map = self.window_map();
                    let (fx, fy) = map.to_world(pe.pos.x as f32, pe.pos.y as f32);
                    (fx.round() as i32, fy.round() as i32)
                };
                // ★ 双流共存：命中判定连**归属**一起拿（哪条流的选框被点中），拖拽全程
                // 跟着这一档走 —— 移动/路由都按它分派（见 Move 分支），不能按"哪条流
                // 挂着"猜（两条流的选框可以同时挂着）。
                let (zone, target) = zone_with_target_at(&self.runtime, wx, wy);
                if zone == HitZone::None {
                    return false; // 框内/框外 → 穿透。
                }
                self.gif_drag.set(Some(GifDrag {
                    zone,
                    target,
                    last_x: wx,
                    last_y: wy,
                }));
                ctx.capture();
                request_repaint();
                true
            }
            PointerKind::Move => {
                // 没在拖 → 无事可做。
                // ★ GIF 调整阶段的放大镜**不在这里**：它由 `paint` 每帧按**真实光标**驱动
                // （原因见那里：`MouseMode::GifRegion` 下选区内部/外部是 `HTTRANSPARENT`，
                // 那些点上覆盖层收不到本事件）。这条早退顺便把"每事件一次 `WorldMap::new`"
                // （内含一次 `dpi_scale()` Win32 调用）挡在门外 —— 移动事件实测约 1000 条/秒。
                let Some(mut g) = self.gif_drag.get() else {
                    return false;
                };
                // 转换为世界物理坐标。
                let (wx, wy) = {
                    let map = self.window_map();
                    let (fx, fy) = map.to_world(pe.pos.x as f32, pe.pos.y as f32);
                    (fx.round() as i32, fy.round() as i32)
                };
                // ★ 增量语义：相对上一点累加。拖拽中若盖层先被禁用（例如恰好点中"开始"快捷键
                // 进入采集），立即停下——手柄不再响应，别让离手前的滑块继续动。
                if !self.runtime.borrow().drag_interaction_enabled() {
                    self.gif_drag.set(None);
                    ctx.release_capture();
                    return true;
                }
                // 按**按下时命中的那一条流**路由（`GifDrag::target`，见 Down 分支）。
                // ★ 不能按"哪条流挂着"分派：双流共存后两条选框可以同时挂着，按存在性
                // 分派会把 GIF 框的拖拽套到长截图框头上。`None` = 编辑态档（它的选区
                // 由全局钩子 `edit_drag` 管，这里 `gif_resize_or_move` 对空 `gif_sel`
                // 本身就是空转，与旧版行为一致）。
                {
                    let mut rtm = self.runtime.borrow_mut();
                    match g.target {
                        Some(DragTarget::Scroll) => {
                            rtm.scroll_resize_or_move(g.zone, wx - g.last_x, wy - g.last_y);
                        }
                        _ => {
                            rtm.gif_resize_or_move(g.zone, wx - g.last_x, wy - g.last_y);
                        }
                    }
                }
                g.last_x = wx;
                g.last_y = wy;
                self.gif_drag.set(Some(g));
                request_repaint();
                true
            }
            PointerKind::Up if pe.button == MouseButton::Left => {
                let Some(_) = self.gif_drag.replace(None) else {
                    return false;
                };
                // 必须显式还捕获，否则覆盖层会永久持有 OS 鼠标捕获并吞掉后续全局操作。
                ctx.release_capture();
                // 首帧边框已随 move 重绘过；抬手后再保证一帧收尾。
                request_repaint();
                true
            }
            // ★ 右键 = 退出选框调整态（用户口径："进入选区状态，鼠标右键
            // 无法退出"）。与区域选择窗的右键取消同一手势语义。只在**可拖交互态**
            // 生效：就绪态的长截图走 `cancel_scroll`（清就绪框），GIF/MP4 选框走
            // `close_gif_bar`（收边框 + 控件条；上膛/录制中的取消已由 ✕ 按钮管，
            // 此刻交互门本来就关着，进不来）。其余一切（标注/编辑态/常态穿透）不动作，
            // 右键照旧归底层窗口。
            // ★ 双流共存后两条选框可以同时挂着：右键是"脱身"手势而非位置相关操作，
            // 一次退一条（先退长截图，下一次右键再退 GIF）——两条都退反而越过用户
            // 对"只想退出其中一个"的表达。
            PointerKind::Down if pe.button == MouseButton::Right => {
                let mut rt = self.runtime.borrow_mut();
                if !rt.drag_interaction_enabled() {
                    return false;
                }
                if rt.scroll_ready().is_some() {
                    rt.cancel_scroll();
                } else {
                    rt.close_gif_bar();
                }
                true
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::events::Modifiers;
    use crate::runtime::tests_kit::{drawing_only, RecordingCanvas};

    fn screen(x: i32, y: i32, w: i32, h: i32) -> ScreenRect {
        ScreenRect { x, y, w, h }
    }

    /// ★ 世界 → 窗口本地的平移量必须按**窗口客户区原点**算（补丁 103）。
    ///
    /// 覆盖层窗口缩到桌宠那块之后，原点不再是虚拟屏原点——按老口径（虚拟屏原点）
    /// 平移，桌宠会被推到窗口外、整只看不见。判据：区域 (1262,415,658,665) 时，
    /// 桌宠目标矩形的左上角 (1358,696) 必须落在窗口本地 (96,281)，一个像素不差。
    #[test]
    fn window_local_origin_follows_the_content_region() {
        let region = windui::platform::OverlayContentRegion {
            x: 1262,
            y: 415,
            w: 658,
            h: 665,
        };
        let vs = screen(0, 0, 1920, 1080);
        let client = OverlayCanvas::client_rect_for(Some(region), vs);
        assert_eq!(
            client,
            screen(1262, 415, 658, 665),
            "声明了区域，客户区就是那块"
        );
        // 没声明区域 → 铺满整块虚拟桌面（老行为）。
        assert_eq!(OverlayCanvas::client_rect_for(None, vs), vs);
        // 桌宠目标矩形的左上角在窗口本地的位置。
        let (wx, wy) = (1358i32, 696i32);
        assert_eq!(wx - client.x, 96, "横向平移量必须减窗口原点");
        assert_eq!(wy - client.y, 281, "纵向平移量必须减窗口原点");
    }

    /// 图标字体必须在 `App::new` 之前注册：渲染引擎建窗时取一次 PUA 字体快照，
    /// 之后再注册只影响新窗。写了但写晚了，表现就是"搜索框里一个方框"。
    #[test]
    fn icon_font_is_registered_before_the_app_starts() {
        // run_overlay 搬进 eventloop.rs，`register_icon_font();` 调用点与 `App::new`
        // 都在 eventloop.rs 一侧（mod.rs 只留函数定义）。测试仍拼两个文件比对时序，
        // 别退回单文件视野。
        let src = format!(
            "{}
{}",
            include_str!("eventloop.rs"),
            include_str!("mod.rs")
        );
        let src = src.as_str();
        let call = src
            .find("register_icon_font();")
            .expect("缺少图标字体注册调用");
        let app = src.find("App::new(").expect("缺少 App::new");
        assert!(
            call < app,
            "图标字体注册必须在 App::new 之前（渲染引擎建窗时取快照）"
        );
        assert!(
            src.contains("register_private_use_font"),
            "要走 windui 的私用区字体注册，不能只放一个字形"
        );
    }

    /// ★ 控制面板必须是**可缩放**窗，且下限钉死出厂尺寸（用户要最大化按钮）。
    ///
    /// 为什么用源码形状断言而不是跑起来读样式位：`WS_THICKFRAME` / `WS_MAXIMIZEBOX`
    /// 只有真窗口才有（windui 的能力位是从样式位回读的，见它 `push_window_state` 的注释），
    /// 离屏拍不到标题栏。这里能机器核对的是**我们提交了什么请求**；
    /// "最大化按钮真的能按、按下去布局不破"留给用户实机那一条。
    ///
    /// 第二条断言是本轮"默认外观没变"的前提：内容列限宽必须**不低于**出厂可用宽，
    /// 否则 616 档就会被限宽改动，用户每天看的那一屏跟着变——而这条改动没人会去量。
    #[test]
    fn panel_window_is_resizable_with_a_floor_and_a_sane_content_cap() {
        let src = include_str!("eventloop.rs");
        let open = src
            .find("pub(crate) fn open_panel")
            .expect("open_panel 还在，只是改名了要一起改这里");
        let tail = &src[open..];
        let end = tail
            .find("\nfn ")
            .or(tail.find("\n/// "))
            .unwrap_or(tail.len());
        let body = strip_line_comments(&tail[..end]);
        assert!(
            body.contains(".resizable(true)"),
            "面板必须请求可缩放窗（windui 里这就是整副 WS_OVERLAPPEDWINDOW，含 WS_MAXIMIZEBOX）"
        );
        assert!(
            !body.contains(".resizable(false)"),
            "open_panel 里不许再出现 resizable(false)：那会把拉伸边框与最大化按钮一起摘掉"
        );
        assert!(
            body.contains(".min_size(panel::WIDTH, panel::HEIGHT)"),
            "可缩放窗必须有下限，否则拖小到极限时行会挤成一团（同 gif_trim/mp4_trim 的口径）"
        );
        assert!(
            body.contains("panel_size"),
            "尺寸记忆要真的读进来：只记位置不记尺寸的话，重开就退回小窗"
        );
        assert!(
            body.contains("clamp_panel_size_to_work_area"),
            "开窗必须把配置尺寸夹进工作区：最大化残值/手改的巨型尺寸会开出够不着的窗"
        );
        // ★ 关窗采集：这三件是修掉的两条真 bug 的落点——最大化态不采集、
        // 换算走窗口 DPI、尺寸夹"工作区 − 外框"。断言前先剥行注释，
        // 否则 `panel_size` 这类词被注释满足，门禁等于空跑（的旧写法就中这条）。
        let panel_src = strip_line_comments(include_str!("../panel.rs"));
        let close = panel_src
            .find("pub fn close_panel")
            .expect("close_panel 还在，只是改名了要一起改这里");
        let close_body = &panel_src[close..];
        assert!(
            close_body.contains("window_is_maximized_by_title"),
            "close_panel 必须判最大化：最大化客户区≈工作区，记下来下次开窗会越界"
        );
        assert!(
            close_body.contains("window_client_metrics_by_title"),
            "close_panel 必须按窗口 DPI 换算：系统 DPI 在混合 DPI 多屏下会让每次开关漂移"
        );
        assert!(
            close_body.contains("panel_size_fit_work_area"),
            "close_panel 必须把尺寸夹进「工作区 − 外框」"
        );
        // 限宽这条：数值前提本身是**编译期不变量**（`ui::panel::const _: () = assert!(…)`，
        // 两个操作数都是常量，放测试里只会让 clippy 报 assertion-on-constant），
        // 这里钉的是"上限真的被用在内容列上"与"那道编译期守卫还在"。
        let content = strip_line_comments(include_str!("../../ui/content.rs"));
        assert!(
            content.contains(".max_width(panel::CONTENT_MAX_W)"),
            "内容列必须按 CONTENT_MAX_W 限宽，否则拉宽只是把空灰带拉长"
        );
        assert!(
            content.contains(".cross(Align::Center)"),
            "内容列必须在剩余宽度里居中（去掉它 900/1400 档会贴左， 的读数就作废）"
        );
        assert!(
            strip_line_comments(include_str!("../../ui/panel.rs"))
                .contains("const _: () = assert!("),
            "CONTENT_MAX_W ≥ 出厂可用宽 这条前提得由编译期守着，不许退回注释里的口头约定"
        );
    }

    /// 去掉行注释后再做源码形状断言。
    ///
    /// 动机：`body.contains("panel_size")` 被 `open_panel` 体内的注释满足过——
    /// **「0 条」和「没检查」在文本上几乎一样**，这里先剥注释再断言。
    fn strip_line_comments(src: &str) -> String {
        src.lines()
            .map(|line| line.split("//").next().unwrap_or(""))
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// ★★ 修复回归锁：`sync_view` 必须把 `scale`
    /// 对齐到 **canvas 自己的 DPI**，而不是启动时冻结的那个。
    ///
    /// 场景：启动时拿到 1.5（`OverlayCanvas::new` 的参数），运行期窗口实际 DPI 被改成
    /// 1.0（切分辨率 / 插拔显示器 / 远程桌面触发）。旧实现就此永远停在 `1/1.5`，与
    /// canvas 光栅用的 1.0 分家 → 上屏位置 = 光标 × (1.0/1.5)，特效整体偏向左上，
    /// **只有重启才能恢复**（用户原话"电脑重启之后就好了"）。这条断言把"跟着 canvas 走"钉死。
    #[test]
    fn sync_view_aligns_scale_to_canvas_dpi_not_startup_value() {
        let rt = Rc::new(RefCell::new(drawing_only()));
        let oc = OverlayCanvas::new(rt, screen(0, 0, 1920, 1080), 1.5);
        assert!(
            (oc.scale.get() - 1.0 / 1.5).abs() < 1e-6,
            "构造时按给定 dpi 初始化，实得 {:.6}",
            oc.scale.get()
        );
        // 扮演"画布已重缩放"：canvas 自己的 DPI 变成 1.0。
        let canvas = RecordingCanvas::new(1.0);
        oc.sync_view(&canvas);
        assert!(
            (oc.scale.get() - 1.0).abs() < 1e-6,
            "sync_view 后 scale 应 = 1/窗口实际DPI（1.0），实得 {:.6}",
            oc.scale.get()
        );
        assert!(
            (oc.dpi.get() - 1.0).abs() < 1e-6,
            "dpi 应同步为窗口实际 DPI，实得 {:.6}",
            oc.dpi.get()
        );
    }

    /// 反向同样要跟上：窗口 DPI 升高（1.0 → 2.0）时 scale 必须变成 0.5。
    #[test]
    fn sync_view_follows_dpi_increase() {
        let rt = Rc::new(RefCell::new(drawing_only()));
        let oc = OverlayCanvas::new(rt, screen(0, 0, 1920, 1080), 1.0);
        let canvas = RecordingCanvas::new(2.0);
        oc.sync_view(&canvas);
        assert!(
            (oc.scale.get() - 0.5).abs() < 1e-6,
            "DPI 升到 2.0 后 scale 应 = 0.5，实得 {:.6}",
            oc.scale.get()
        );
    }

    /// `GetDpiForWindow` 失败返 0：不得让坐标变 inf/NaN（特效会整个消失），必须兜到 1.0。
    #[test]
    fn sync_view_survives_zero_dpi() {
        let rt = Rc::new(RefCell::new(drawing_only()));
        let oc = OverlayCanvas::new(rt, screen(0, 0, 1920, 1080), 1.5);
        let canvas = RecordingCanvas::new(0.0);
        oc.sync_view(&canvas);
        assert!(
            oc.scale.get().is_finite() && (oc.scale.get() - 1.0).abs() < 1e-6,
            "DPI=0 应兜到 100%，实得 {:.6}",
            oc.scale.get()
        );
        assert!(
            oc.dx.get().is_finite() && oc.dy.get().is_finite(),
            "dx/dy 必须有限，实得 dx={} dy={}",
            oc.dx.get(),
            oc.dy.get()
        );
    }

    /// 数位板起笔延迟的回归锁：屏幕标注一开，`drawing_owns_pointer()` 必须立刻为真
    /// ——覆盖层 `on_nchit` 靠它整屏回 `Client`，笔的 `WM_POINTER` 才落到本窗。
    /// 之前这里漏了屏幕标注，命中把笔送进桌面，补丁 092/093 成了死代码，
    /// 起笔只能等翻译层迟到 ~0.5s 的鼠标副本（四报根因）。
    #[test]
    fn drawing_owns_pointer_follows_draw_mode() {
        let rt = Rc::new(RefCell::new(Runtime::new(
            crate::core::config::Config::default(),
        )));
        assert!(
            !rt.borrow().drawing_owns_pointer(),
            "未开标注时指针不归标注管（穿透照旧）"
        );
        rt.borrow_mut()
            .drawing
            .controller_mut()
            .toggle(crate::modules::drawing::controller::DrawMode::Screen, 0.0);
        assert!(
            rt.borrow().drawing_owns_pointer(),
            "标注一开整屏命中必须归覆盖层，否则笔的 WM_POINTER 进不了窗"
        );
        rt.borrow_mut().drawing.controller_mut().stop();
        assert!(
            !rt.borrow().drawing_owns_pointer(),
            "退出标注后必须交还穿透，否则桌面点不动"
        );
    }

    /// ★ 回归锁：**每一条可拖流**都必须把鼠标模式
    /// 顶到 `GifRegion`。决策若落回 `Transparent`，窗口带着 `WS_EX_TRANSPARENT`，
    /// OS 直接跳窗——NCHITTEST 闭包根本不会被问，拖拽路由全成摆设。
    #[test]
    fn mouse_mode_covers_every_draggable_stream() {
        let rt = Rc::new(RefCell::new(Runtime::new(
            crate::core::config::Config::default(),
        )));
        // 空态：穿透。
        assert_eq!(mouse_mode_for(&rt.borrow()), MouseMode::Transparent);
        // 长截图就绪态：必须 GifRegion（本回归锁的主断言）。
        rt.borrow_mut().arm_scroll(
            crate::core::geometry::Rect {
                x: 10.0,
                y: 10.0,
                w: 120.0,
                h: 80.0,
            },
            false,
        );
        assert_eq!(
            mouse_mode_for(&rt.borrow()),
            MouseMode::GifRegion,
            "长截图就绪态必须清 WS_EX_TRANSPARENT，否则 NCHITTEST 收不到、拖不动"
        );
        rt.borrow_mut().cancel_scroll();
        assert_eq!(mouse_mode_for(&rt.borrow()), MouseMode::Transparent);
        // GIF 选框（既有行为，别被这次合并判据改坏）：就绪未上膛 = 可交互。
        rt.borrow_mut().ready_gif_for_test();
        assert_eq!(mouse_mode_for(&rt.borrow()), MouseMode::GifRegion);
        rt.borrow_mut().close_gif_bar();
    }

    /// ★★ 双流共存回归锁：GIF 选框与长截图就绪框
    /// **可以同时挂着**，且拖拽命中必须**各归各的流**。
    ///
    /// 能红两次：
    /// - 上一版 `paint` 写成 else-if，两流同挂时只画先判定的一档（状态层钉不住绘制，
    /// 但下面"两档同时 Some"的断言把共存语义钉死，回退任何一处互斥短路都过不了
    /// 命中归属的断言——旧版 `zone_at_rt` 对长截图框上的点会按 GIF 框判定返回 `None`）；
    /// - 旧版拖拽路由按"哪条流挂着"分派（`scroll_ready().is_some()`），两流同挂时
    /// GIF 框的拖拽会被套到长截图框头上 —— 本判据的归属断言专防这个。
    #[test]
    fn dual_stream_frames_coexist_and_drag_hits_route_to_own_stream() {
        let rt = Rc::new(RefCell::new(Runtime::new(
            crate::core::config::Config::default(),
        )));
        // 摆双流：GIF 框 (0,0,320,240)，长截图就绪框 (500,300,200,150)——两框不重叠。
        rt.borrow_mut().ready_gif_for_test();
        rt.borrow_mut().arm_scroll(
            crate::core::geometry::Rect {
                x: 500.0,
                y: 300.0,
                w: 200.0,
                h: 150.0,
            },
            false,
        );
        // 共存本身：两档同时 Some（任何一方把另一方清掉都算坏）。
        assert!(
            rt.borrow().gif_selection().is_some() && rt.borrow().scroll_ready().is_some(),
            "GIF 选框与长截图就绪框必须能同时挂着（双流共存）"
        );
        // GIF 框顶边框带（(100,0)，离中点 160 与两角都超出手柄半径）→ 归录制流。
        let (z, t) = zone_with_target_at(&rt, 100, 0);
        assert_eq!(z, HitZone::Body, "GIF 框边带上必须命中 Body");
        assert_eq!(t, Some(DragTarget::Gif), "GIF 框的命中必须归录制流");
        // 长截图框顶边框带（(570,300)，同上避开手柄）→ 归滚动流。
        let (z, t) = zone_with_target_at(&rt, 570, 300);
        assert_eq!(z, HitZone::Body, "长截图框边带上必须命中 Body");
        assert_eq!(
            t,
            Some(DragTarget::Scroll),
            "长截图框的命中必须归滚动流（按流存在性分派会错套到 GIF 头上）"
        );
        // 两框之间的空白 → 穿透（None, None）。
        let (z, t) = zone_with_target_at(&rt, 400, 270);
        assert_eq!(z, HitZone::None, "两框之外的点必须穿透");
        assert_eq!(t, None, "穿透点没有归属流");
    }

    /// 面板快捷键是 **toggle**，命中判定有两道闸门：① 留空（停用）不认；② 长按连发的
    /// `repeated=true` 不认——否则按住 Ctrl+Shift+D 会开合几十次。
    #[test]
    fn panel_hotkey_hit_ignores_empty_spec_and_auto_repeat() {
        let rt = Rc::new(RefCell::new(Runtime::new(
            crate::core::config::Config::default(),
        )));
        let down = |repeated: bool| InputEvent::KeyDown {
            key: KeyCode::Char('d'),
            mods: Modifiers {
                ctrl: true,
                shift: true,
                alt: false,
                win: false,
            },
            repeated,
            time_ms: 0,
        };
        let no_mods = Modifiers::default();
        rt.borrow_mut().config.global.panel_hotkey = "Ctrl+Shift+D".into();
        assert!(panel_hotkey_hit(&rt, &down(false)));
        assert!(
            !panel_hotkey_hit(&rt, &down(true)),
            "连发不该重复触发 toggle"
        );
        rt.borrow_mut().config.global.panel_hotkey = String::new();
        assert!(!panel_hotkey_hit(&rt, &down(false)), "留空 = 停用");
        assert!(!panel_hotkey_hit(
            &rt,
            &InputEvent::KeyUp {
                key: KeyCode::Char('d'),
                mods: no_mods,
                time_ms: 0,
            }
        ));
    }

    /// 落点在屏幕中间时，输入窗出现在落点的右下方（不压住刚点的地方）。
    #[test]
    fn text_box_sits_below_right_of_the_anchor() {
        let (x, y) = text_box_pos(
            Point { x: 400.0, y: 300.0 },
            screen(0, 0, 1920, 1080),
            400,
            128,
        );
        assert_eq!((x, y), (412, 312));
    }

    /// 右下越界就回退到"贴边"，绝不把窗口推出去——推出去用户就看不见输入框了。
    #[test]
    fn text_box_clamps_inside_the_virtual_desktop() {
        let (x, y) = text_box_pos(
            Point {
                x: 1900.0,
                y: 1070.0,
            },
            screen(0, 0, 1920, 1080),
            400,
            128,
        );
        assert_eq!(x, 1920 - 400, "右边界应贴住虚拟桌面右边");
        assert_eq!(y, 1080 - 128, "下边界应贴住虚拟桌面下边");
    }

    /// 副屏在主屏左侧（虚拟桌面原点为负）：钳位必须按**整块虚拟桌面**算，
    /// 否则在负坐标那一半上会把窗口钳到 x=0（主屏里）去。
    #[test]
    fn text_box_handles_a_negative_virtual_desktop_origin() {
        let scr = screen(-1920, 0, 3840, 1080);
        // 副屏上靠近左上角落笔：窗口应落在负坐标区
        let (x, y) = text_box_pos(
            Point {
                x: -1900.0,
                y: 100.0,
            },
            scr,
            400,
            128,
        );
        assert_eq!((x, y), (-1888, 112));

        // 副屏左下角：下边钳到虚拟桌面下沿，x 仍是负的
        let (x, y) = text_box_pos(
            Point {
                x: -1900.0,
                y: 1070.0,
            },
            scr,
            400,
            128,
        );
        assert_eq!(x, -1888);
        assert_eq!(y, 1080 - 128);
    }

    /// 屏幕比窗口还小的极端情况：钳位后仍在虚拟桌面内（不出现"右边界 < 左边界"）。
    #[test]
    fn text_box_never_escapes_a_tiny_screen() {
        let scr = screen(0, 0, 300, 100);
        let (x, y) = text_box_pos(Point { x: 290.0, y: 90.0 }, scr, 400, 128);
        assert_eq!((x, y), (0, 0), "放不下时退回原点，而不是把窗口丢到屏幕外");
    }

    // ─────────── 录屏完成提示窗：长路径靠截断、不靠降字号（定案） ───────────

    /// 提示窗固定 400×150、windui 文本**不换行**：长路径只能按像素预算截断。
    ///
    /// ★ 本测试同时钉死"降字号救不了"：下面那条长目录按 12px 排也超宽，
    /// 一样超出 372px 的可用宽——所以字号统一走 `FONT_MD`，长度交给 [`rec_toast_elide`]
    /// （[`crate::ui::card::ellipsize`]，保尾部；与下拉显示名同一套宽度模型）。
    #[test]
    fn rec_toast_elides_the_path_instead_of_shrinking_the_font() {
        let font = crate::ui::tokens::FONT_MD;
        let label_w = crate::ui::card::text_width(REC_TOAST_FOLDER_LABEL, font);
        let folder = r"C:\Users\somebody\Videos\CurSeen\2026-09-28_170533";
        let full = |f: f32| {
            crate::ui::card::text_width(folder, f)
                + crate::ui::card::text_width(REC_TOAST_FOLDER_LABEL, f)
        };
        // ① 样例必须真的超出预算，否则这条护栏没有意义。
        assert!(
            full(font) > REC_TOAST_TEXT_W,
            "样例目录不够长，换一条更长的：{:.1}px",
            full(font)
        );
        // ② 曾经的"降一档字号"方案在同一条路径下仍然溢出 → 降档无效。
        assert!(
            full(12.0) > REC_TOAST_TEXT_W,
            "12px 也放不下（{:.1}px）：降字号不是解法",
            full(12.0)
        );
        // ③ 截断后整行（含「保存位置：」前缀）必须落在可用宽内，且前缀没被切掉。
        let shown = format!(
            "{REC_TOAST_FOLDER_LABEL}{}",
            rec_toast_elide(folder, REC_TOAST_TEXT_W - label_w)
        );
        let w = crate::ui::card::text_width(&shown, font);
        assert!(
            w <= REC_TOAST_TEXT_W,
            "「{shown}」折 {w:.1}px，超出可用宽 {REC_TOAST_TEXT_W:.0}px"
        );
        assert!(
            shown.starts_with(REC_TOAST_FOLDER_LABEL),
            "前缀不能被截断掉：{shown}"
        );
        // ④ 短文本原样返回——不无故加省略号。
        assert_eq!(rec_toast_elide("a.mp4", REC_TOAST_TEXT_W), "a.mp4");
    }

    // ───────────────────── RefCell 重入禁令（崩溃的回归锁） ─────────────────────

    /// **不许**在 `if let` / `while let` / `match` 的 scrutinee 里借 `RefCell`。
    ///
    /// # 为什么
    ///
    /// Rust 2021 里这些位置的临时量活到**整个语句结束**（不是到条件求值完）——于是
    /// `if let Some(x) = rt.borrow_mut().take() { open(x) }` 里，`open()` 只要再借用同一个
    /// `RefCell` 就必然撞 `already borrowed`。这不是理论问题，是的线上崩溃：
    ///
    /// ```text
    /// [FATAL] panic: RefCell already borrowed at src\runtime\overlay.rs:332:24
    /// ```
    ///
    /// 真凶是 250ms 定时器兜底那条"取贴图请求 → 开贴图窗"。它只在**消息通路没先取走请求**
    /// 时才命中，所以表现为"反复按截图快捷键，某一次突然崩溃卡退"。同一个坑此前已经崩过
    /// 一次（那次消息是 `already mutably borrowed`，因为旧版 `open_pin` 里用的是 `borrow()`）。
    ///
    /// 正解一律是**先 take 到局部变量**，再进 if-let：
    /// ```ignore
    /// let req = rt.borrow_mut().take_pin_request();
    /// if let Some(req) = req { open_pin(ctx, &rt, req); }
    /// ```
    ///
    /// 这条 lint 扫**整棵 `src/`**（跳过 `#[cfg(test)]` 之后的测试代码），比逐个 review 可靠。
    #[test]
    fn no_refcell_borrow_in_a_let_chain_scrutinee() {
        fn walk(dir: &std::path::Path, offences: &mut Vec<String>, scanned: &mut usize) {
            let Ok(entries) = std::fs::read_dir(dir) else {
                return;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    walk(&path, offences, scanned);
                    continue;
                }
                if path.extension().and_then(|e| e.to_str()) != Some("rs") {
                    continue;
                }
                let Ok(src) = std::fs::read_to_string(&path) else {
                    continue;
                };
                // 只扫生产代码：测试自己会写这些字符串来讨论这条规则。
                let body = src.split("#[cfg(test)]").next().unwrap_or(&src);
                *scanned += 1;
                let lines: Vec<&str> = body.lines().collect();
                for (i, line) in lines.iter().enumerate() {
                    let t = line.trim_start();
                    let head = t.starts_with("if let ")
                        || t.starts_with("while let ")
                        || t == "match"
                        || t.starts_with("match ");
                    if !head {
                        continue;
                    }
                    // 语句可能跨行：从这一行往后找到第一个 '{'，其间出现的 borrow 都算。
                    let mut seg = String::new();
                    for l in lines.iter().skip(i).take(4) {
                        seg.push_str(l);
                        if l.contains('{') {
                            break;
                        }
                    }
                    if seg.contains(".borrow_mut()") || seg.contains(".borrow()") {
                        offences.push(format!("{}:{}  {}", path.display(), i + 1, t));
                    }
                }
            }
        }

        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut offences = Vec::new();
        let mut scanned = 0_usize;
        walk(&root, &mut offences, &mut scanned);

        assert!(scanned > 50, "只扫到 {scanned} 个文件，路径大概不对");
        assert!(
            offences.is_empty(),
            "以下位置在 if-let/match 的 scrutinee 里借了 RefCell —— 块内再借用必然 panic：\n{}",
            offences.join("\n")
        );
    }

    /// 把上面那条规则背后的 Rust 语义钉死：`if let` 的临时量确实活到语句尾。
    ///
    /// 这条测试的价值是**防止有人把 lint 当迷信删掉**——它演示了老写法为什么必崩、
    /// 新写法为什么安全。
    #[test]
    fn if_let_scrutinee_temporaries_outlive_the_block() {
        let cell = std::cell::RefCell::new(0_i32);

        // 老写法：`if let Some(_) = Some(guard 表达式) { ... }` 里再借用 → panic。
        let old_style = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            if let Some(0) = Some(*cell.borrow_mut()) {
                let _again = cell.borrow_mut();
            }
        }));
        assert!(
            old_style.is_err(),
            "if-let 的 scrutinee 临时量本应活到语句尾、块内再借用应 panic；\
             若这条不再 panic，说明 Rust 语义变了，lint 需要重新评估"
        );

        // 新写法：先 take 到局部变量，再进 if-let → 安全。
        let taken = *cell.borrow_mut();
        if let Some(0) = Some(taken) {
            let _again = cell.borrow_mut();
        }
    }

    // ─────────── 采集 / 录制态不画手柄（GIF/选区 MP4 用户实测） ───────────

    /// 手柄的内半截必须真的会伸进选区——这是「录制态不画手柄」这条规矩的**几何依据**，
    /// 钉在这里防几何常量将来漂移：`hp/2 − t` 若变成 ≤0，规矩就失去了存在理由。
    ///
    /// 离屏渲两遍 `draw_gif_frame`（同一选区、同一配色，只差 `with_handles`）：
    /// - 不带手柄：选区**内部**一个手柄色像素都不能有（边框整体在外侧，本就该干净）；
    /// 但边框本身要在（外侧一列），证明画面真的画了。
    /// - 带手柄：内部**必须**出现手柄色（角 + 边中点），即「带手柄就会污染产物」。
    #[test]
    fn handles_without_capture_contaminate_interior_so_capture_must_not_draw_them() {
        use windui::render::{DibTarget, RenderTarget};
        use windui::text::DWriteEngine;

        const PW: u32 = 280;
        const PH: u32 = 230;
        let sel = ScreenRect {
            x: 60,
            y: 50,
            w: 200,
            h: 150,
        };
        let map = WorldMap::with_dpi(
            ScreenRect {
                x: 0,
                y: 0,
                w: PW as i32,
                h: PH as i32,
            },
            1.0,
        );
        let (r, g, b) = FrameAccent::Select.rgb();

        let render = |with_handles: bool| -> Vec<u8> {
            let mut buf = vec![0_u8; (PW * PH * 4) as usize];
            let mut engine = DWriteEngine::new();
            {
                let mut target = DibTarget::new(&mut buf, PW, PH);
                let mut canvas = target.make_canvas(&mut engine, 1.0);
                draw_gif_frame(&mut *canvas, sel, &map, FrameAccent::Select, with_handles);
            }
            buf
        };
        let px = |buf: &[u8], x: u32, y: u32| -> (u8, u8, u8) {
            let i = ((y * PW + x) * 4) as usize;
            (buf[i], buf[i + 1], buf[i + 2])
        };
        let is_accent = |p: (u8, u8, u8)| p == (r, g, b);

        let clean = render(false);
        // 边框画了没有：外侧一列（x=59，sel 从 60 起）应是手柄色。
        assert!(
            is_accent(px(&clean, 59, 125)),
            "外侧边框列应有色（证明画面真的画了）"
        );
        // 选区内部整片扫描：一个手柄色像素都不许有。
        let mut hit = 0_u32;
        for y in 50..200 {
            for x in 60..260 {
                if is_accent(px(&clean, x, y)) {
                    hit += 1;
                }
            }
        }
        assert_eq!(hit, 0, "不带手柄时选区内部必须全干净——采集裁的就是这块");

        let dirty = render(true);
        // 角与边中点的手柄内半截（hp/2 − t = 3.5px）应伸进内部：
        // 外框顶线在 y=48（sel.y − t），手柄纵跨 [42.5, 53.5]，侵入内部的是 y=50..53。
        // 顶边中点取 (160,51)、左上角取 (61,51)。（y=53 是半覆盖的 AA 行，不取整值断言。）
        assert!(
            is_accent(px(&dirty, 160, 51)),
            "顶边中点手柄应伸进选区（这条若不成立，说明手柄几何变了，上面的「必须不画」要重估）"
        );
        assert!(is_accent(px(&dirty, 61, 51)), "角手柄同样伸进选区");
    }

    /// 手柄的显隐**只跟交互门走**：录制 / 倒计时中（`gif_armed`）交互本来就关着，
    /// 手柄没有存在意义——而它们的内半截会被 DXGI 拍进每一帧（GIF 与选区 MP4 同招）。
    /// 绘制端传的就是这个门（见渲染处 `rt.gif_interaction_enabled()`），本条把门的
    /// 状态语义钉死，防止 `gif_interaction_enabled` 将来被放宽。
    #[test]
    fn armed_selection_closes_the_interaction_gate_that_drives_handles() {
        let mut rt = Runtime::new(crate::core::config::Config::default());
        rt.ready_gif_for_test();
        assert!(
            rt.gif_interaction_enabled(),
            "就绪态：可交互 → 手柄应显示（拖 8 点 / 边框全靠它）"
        );
        rt.armed_gif_for_test();
        assert!(
            !rt.gif_interaction_enabled(),
            "录制/倒计时中：交互门必须关闭 → 手柄必须不画（内半截会被拍进每一帧）"
        );

        // 源码钉：GIF/MP4 分支的绘制调用必须**走交互门**，不许写回 `true`。
        // （截图编辑态 `FrameAccent::Editing, true` 是合法的——编辑态不录屏，没有采集污染。
        // 曾因无条件 `true` 把录制中红手柄的内半截拍进 GIF / 选区 MP4 每一帧。）
        // 绘制接线留在 mod.rs（OverlayCanvas 一线），源码钉跟着搬家。
        let src = include_str!("mod.rs");
        let body = src.split("#[cfg(test)]").next().unwrap_or(src);
        assert!(
            !body.contains("accent, true"),
            "GIF/MP4 选框的 draw_gif_frame 调用不许传 true——录制态手柄会被拍进每一帧，必须走交互门"
        );
    }
}
