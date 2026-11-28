// 本文件由 从 pin.rs 纯移动拆出（零行为改动）；共享状态与对外 API 留在 `mod.rs`。
use crate::core::geometry::Rect as LRect;
use crate::platform::display::ScreenRect;
use crate::runtime::layer::WorldMap;
use crate::runtime::snap::PinContent;
use crate::runtime::Runtime;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use windui::core::EventCtx;
use windui::event::Key;
use windui::prelude::*;
use windui::render::image::Image as WImage;

// 兄弟子模块同属 pin 命名空间，glob 互引（未用不告警）。
use super::geom::*;
use super::*;

/// 贴着屏幕的**尺寸上限比例**（只对"没有原位"的剪贴板内容生效）。
pub(super) const CLIPBOARD_MAX_SCREEN_RATIO: f32 = 0.9;

/// 贴图窗的落点与尺寸（全部物理像素）：`(x, y, w, h)`。
///
/// 纯函数（不碰窗口、不碰 Runtime），所以"贴图到底贴在哪"这件事可以在单测里钉死——
/// 用户报过"贴图位置不对"，而位置只能量出来，不能靠看。
///
/// | `origin` | 落点 | 尺寸 |
/// |---|---|---|
/// | `Some(r)`（截图来的） | `screen.x + r.x`（含副屏负坐标） | `r.w × r.h`，**1:1 不缩放** |
/// | `None`（剪贴板 / 文字） | 虚拟桌面**居中** | 超屏才按 `0.9` 等比缩小 |
///
/// `origin` 一档刻意**不套 90% 上限**：整屏截图就该整屏贴回去（用户口径："位置要一样的"），
/// 缩放会让"位置一样"变成"位置差不多"。
pub(super) fn pin_placement(
    bmp_w: u32,
    bmp_h: u32,
    screen: ScreenRect,
    origin: Option<LRect>,
) -> (i32, i32, i32, i32) {
    match origin {
        Some(r) => {
            let w = (r.w.round() as i32).max(16);
            let h = (r.h.round() as i32).max(16);
            let (x, y) = crate::platform::win_util::clamp_pos(
                screen.x.saturating_add(r.x.round() as i32),
                screen.y.saturating_add(r.y.round() as i32),
                w,
                h,
                screen,
            );
            (x, y, w, h)
        }
        None => {
            let max_w = (screen.w as f32 * CLIPBOARD_MAX_SCREEN_RATIO).max(40.0);
            let max_h = (screen.h as f32 * CLIPBOARD_MAX_SCREEN_RATIO).max(40.0);
            let scale = (max_w / bmp_w as f32).min(max_h / bmp_h as f32).min(1.0);
            let w = ((bmp_w as f32 * scale).round() as i32).max(16);
            let h = ((bmp_h as f32 * scale).round() as i32).max(16);
            let x = screen.x + (screen.w.saturating_sub(w)) / 2;
            let y = screen.y + (screen.h.saturating_sub(h)) / 2;
            let (x, y) = crate::platform::win_util::clamp_pos(x, y, w, h, screen);
            (x, y, w, h)
        }
    }
}

/// 打开一个贴图窗。
///
/// `screen` 是虚拟桌面（物理像素）；窗口尺寸按 `WorldMap` 换算成逻辑 dp 交给
/// `Window::new`，位置用物理像素交给 `Window::position`——两个 API 的单位不同，
/// 混用就是"贴图窗比预期大 1.5 倍"的来源。
///
/// `origin` = 这张图的**原位**（冻结帧坐标系，物理像素），见
/// [`crate::runtime::snap::PinRequest::origin`]：
///
/// | 来源 | 落点 | 尺寸 |
/// |---|---|---|
/// | 截图并贴图（`Some`） | **截图时那一块**（原位，含副屏负坐标） | 1:1，**不缩放** |
/// | 剪贴板图 / 剪贴板文字（`None`） | 屏幕居中 | 超屏时缩到 90% 以内 |
///
/// 用户口径（2026-09-17）：*"pin 图时，位置应该是截图的位置，位置要一样的"*、
/// *"如果不是我们截图的，而是其它途径复制到剪贴板的，或者剪贴板文字，那么就显示在
/// 屏幕居中位置"*。原位一档刻意**不套 90% 上限**：整屏截图就该整屏贴回去，缩放会让
/// "位置一样"变成"位置差不多"。
///
/// 窗口比**图片**大 `2 × FRAME`（四周各 [`FRAME`] 物理像素），那两圈是描边（见模块头）；
/// 图片本身仍按上表落位，1:1 不缩。
pub fn open(
    ctx: &mut EventCtx,
    rt: &Rc<std::cell::RefCell<Runtime>>,
    content: &PinContent,
    seq: u32,
    screen: ScreenRect,
    origin: Option<LRect>,
) {
    let bmp = content.bitmap();
    let map = WorldMap::new(screen);
    // `pin_placement` 给的是**图片**矩形（截图原位 1:1，位置不动）；窗口再往外撑出描边宽度。
    let (px, py, phys_w, phys_h) = pin_placement(bmp.w, bmp.h, screen, origin);
    let (wx, wy, ww, wh) = frame_inflate((px, py, phys_w, phys_h));

    let (lw, lh) = (
        (map.len_to_window(ww as f32).round() as i32).max(16),
        (map.len_to_window(wh as f32).round() as i32).max(16),
    );

    let img = match WImage::from_rgba(bmp.w, bmp.h, &bmp.rgba) {
        Ok(i) => i,
        Err(_) => return,
    };

    let title = pin_title(seq);
    let widget = PinWidget(Rc::new(RefCell::new(PinCanvas {
        rt: rt.clone(),
        seq,
        // 出厂位图 = 内容位图（未变换）。右键菜单旋转/镜像后这里被替换。
        // `bmp` 是 `&Rc<RgbaBitmap>`（见 `PinContent::bitmap`），clone 即复制这份引用计数。
        bitmap: bmp.clone(),
        img,
        // ★ DPI 比例必须从 `WorldMap` 传进来，不能在 `paint`/`on_wheel` 里现调
        //   `display::dpi_scale()`：那会让单测依赖跑测试那台机器的缩放（见 `PinCanvas::dpi`）。
        dpi: map.dpi(),
        // 出厂 100%（图片原始像素），滚轮才改它。
        pct: Cell::new(100),
        // 滚轮累计量（攒够一个 `WHEEL_DELTA` 才动一档）。
        wheel: Cell::new(0),
        hwnd: Cell::new(0),
        drag: Cell::new(None),
        hover: Cell::new(false),
        // 出厂无命令尺寸（100% 即图片原始像素，由布局 `bounds` 决定窗口大小）。
        target_size: Cell::new(None),
        // 出厂完全不透明（100%），右键菜单 / Ctrl+滚轮才改它。
        alpha_pct: Cell::new(100),
        // 取色模式只由右键菜单「取色」进入，出厂恒关。
        pick: Cell::new(false),
        pick_at: Cell::new(None),
        pick_copied: Cell::new(false),
    })));
    // 登记画布：脚本回写按 `hwnd` 找、Ctrl+S 与「恢复原图」按 `seq` 找，都靠这张表。
    register_pin(seq, &widget.0);
    let key = format!("snap_pin_{seq}");
    // 关窗收尾：不管谁关的（自身双击/右键、Esc 经 `post_close_by_title`、超上限淘汰），
    // 都要把记账摘掉。以前只有控件自己的 `close()` 摘——Esc 走的是 `WM_CLOSE`，
    // `on_close_request` 才是那条路的唯一入口，漏了它会留下陈旧序号：贴图计数虚高、
    // 还没到上限就开始淘汰，且选中态可能指向一个已经不在的窗口。
    let rt_close = rt.clone();
    ctx.open_window(
        Window::new(&title, lw, lh)
            .single(&key)
            .owned(true)
            // ★ 无边框 + 不可缩放：外圈不再吞掉 LButtonDown，双击取消才生效。
            .frameless(true)
            // ★ 弹出式样式（windui 补丁 095）：**建窗即 `WS_POPUP`**。
            //
            // 为什么必须有这一行：固定大小 + frameless 的窗样式仍是 `WS_OVERLAPPEDWINDOW`
            // 一族，`CreateWindowExW` / `SetWindowPos` 会按 `WM_GETMINMAXINFO` 的跟踪尺寸
            // 收口——宽硬下限 `SM_CXMINTRACK`（本机实测 136，`ptMinTrackSize` 写 1 也压不到
            // 更低），高上限约一屏（本机实测 1100）。于是：
            //   ① 窄长条图（多行短文字栅格化出来的，如 60×720）窗口被顶到 136 宽，
            //      `fit_aspect` 把图居中，两侧各露出一圈黑边；
            //   ② 长图放大到窗高越过上限后**图片高度被钉死**，而窗口另一维还在按百分比长
            //      ——图片尺寸冻结、外框继续变大，正是用户报的"图片没放大、只是边框在放大"。
            // `WS_POPUP` 两项收口全部消失（`tests/probes/pin_zoom_clamp_probe.rs` 变体 3
            // 实测：2×80 / 3000×80 / 60×4000 原样授予），窗口尺寸才真正等于
            // "图片 × 缩放 + 2×FRAME"。
            //
            // 与 `.frameless(true)` 不重复：那个只抹非客户区（`WM_NCCALCSIZE`），样式族不变；
            // 这个换掉整个样式族。换了之后 frameless 的其余机制不受影响——`WM_NCCALCSIZE`
            // 读宿主状态、`WM_NCHITTEST` 的缩放热区判据是 `WS_THICKFRAME`（新旧样式都没有）。
            // **别删**：删了就是"极端宽高比贴图图片不缩放"复发。
            .popup(true)
            .resizable(false)
            .position(wx, wy)
            // ★ 吃掉本窗的 Escape（补丁 026）：贴图窗不抢焦点，但一旦它拿到键盘焦点，
            //   没被消费的 Escape 会落进 windui 的 `Key::Escape if resolve_close()` 兜底
            //   把它自己关掉——叠加 Runtime 派发的"关选中那张"，就是用户报的"一次 Esc
            //   关两张"。这里声明 Escape 归本窗，兜底就轮不到（语义仍只由 Runtime 处理）。
            //   别删：删了就是一次 Esc 关两张复发。
            .on_shortcut(|_ctx, ev| ev.key == Key::Escape)
            .on_close_request(move |_ctx| {
                // ★ 每一次关窗都留一条日志（含序号）。用户报过"按一次 Esc 两张图一起消失"，
                //   而 Esc 那条路只会关**一个**序号——所以这条日志是分辨"真的一次关俩"还是
                //   "两次点击 + 两次 Esc 各关一个"的唯一凭据。别删。
                log::info!("贴图窗 #{seq} 关闭（记账摘除）");
                rt_close.borrow_mut().note_pin_closed(seq);
                true
            })
            // 不设窗口底色：贴图铺满整个客户区（见 `paint`），底色永远不会露出来。
            // 旧实现设了深色底（18,22,26），而客户区比图片大一圈（windui 补丁 024 之前
            // 的尺寸反算把标题栏/边框也算进了外框），那圈底色就是用户看到的"黑边"。
            // `widget` 是 `PinWidget`（持 `Rc<RefCell<PinCanvas>>`）：`clone()` 只是加一次引用
            // 计数，闭包每次构建元素都能拿到一份——所有权始终安全。
            .content(move || Element::leaf().widget(widget.clone()).fill()),
    );
    // 贴图不抢焦点：不打断用户当前输入。
}
