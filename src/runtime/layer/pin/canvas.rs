use crate::core::exit_policy::ExitPolicy;
use crate::platform::display::cursor_pos;
use windui::core::{EventCtx, Widget};
use windui::event::{Event, Key, MouseButton, PointerKind};
use windui::geometry::{Point, Rect};
use windui::platform::native_window_handle;
use windui::prelude::*;
use windui::render::image::Fit;
use windui::render::Canvas;
use windui::render::Paint as WPaint;
use windui::spec::Align;
use windui::text::{TextEngine, TextStyle};

// 兄弟子模块同属 pin 命名空间，glob 互引（未用不告警）。
use super::geom::*;
use super::menu::*;
use super::*;

impl PinCanvas {
    /// 关窗（双击 / 菜单「关闭」）：先摘记账再请求关窗。
    ///
    /// 记账这里做一次、`on_close_request` 再做一次（幂等）——因为 Esc 与超上限淘汰走的是
    /// 外部 `WM_CLOSE`，那条路进不了 `on_event`，只能靠 `on_close_request`。
    pub(super) fn close(&self, ctx: &mut EventCtx) {
        self.rt.borrow_mut().note_pin_closed(self.seq);
        ctx.request_close();
    }

    /// 自身 HWND（首次事件时缓存，避免每次鼠标移动都按标题 `FindWindowW` 扫一遍）。
    ///
    /// 必须是**本窗口**的句柄：`native_window_handle()` 在 `wnd_proc` 入口按当前正在分发
    /// 消息的窗口写入，所以在这里读到的一定是收到这次事件的那个贴图窗，不会串到别的贴图。
    pub(super) fn own_hwnd(&self) -> isize {
        let mut h = self.hwnd.get();
        if h == 0 {
            h = native_window_handle().unwrap_or(0);
            self.hwnd.set(h);
        }
        h
    }

    /// 真实窗口客户区（逻辑 dp）：`GetWindowRect` 再除 dpi，与 windui 的
    /// `logical = 物理/scale` 同义。
    ///
    /// **为什么必须查真实窗口**：本窗是被 `on_wheel` 用 `SetWindowPos` **外部**缩放的，
    /// 而 windui 的 `WM_SIZE` 只重设后端缓冲、不请求重排（`needs_relayout` 不置位），于是
    /// 缩放后 windui 传入 `paint` 的 `bounds` 停留在 100% 旧尺寸——直接拿它作画，图片就按
    /// 旧尺寸画、窗口却已变大/变小，图片与描边之间露出一圈黑。所以这里**拿真实窗口尺寸
    /// 作画**，彻底绕开布局陈旧。
    ///
    /// ★ 用户报的"长图放大之后图片并没有放大，只是外部的边框在放大"有**两个**
    /// 各自独立的原因，都踩过：① 上面这条布局陈旧（早已修）；② 系统跟踪尺寸收口把窗口
    /// 顶宽 / 限高（windui 补丁 095，见 `open()` 的 `.popup(true)`）。别把两者混为一谈——
    /// `live_bounds` 治的是①，`.popup(true)` 治的是②。
    ///
    /// 优先级：① 真窗口查得到（`hwnd≠0`）→ 用查到的精确值；② 查不到（离屏单测 hwnd=0）
    /// 但 `on_wheel` 算好了命令尺寸 → 用命令尺寸（确定性回退）；③ 都没有 → 退回布局 `bounds`。
    pub(super) fn live_bounds(&self, fallback: Rect) -> Rect {
        let hwnd = self.own_hwnd();
        if hwnd != 0 {
            if let Some((_, _, w, h)) = crate::platform::win_util::window_rect_hwnd(hwnd) {
                let lw = ((w as f32 / self.dpi).round() as i32).max(1);
                let lh = ((h as f32 / self.dpi).round() as i32).max(1);
                return Rect::new(fallback.x, fallback.y, lw, lh);
            }
        }
        if let Some((w, h)) = self.target_size.get() {
            return Rect::new(fallback.x, fallback.y, w.max(1), h.max(1));
        }
        fallback
    }

    /// 本窗是不是"当前选中的那一张"（决定要不要画实边高亮）。
    ///
    /// 选中态存于 `Runtime`（跨窗口唯一真相）：`Esc` 关它、`Ctrl+S` 另存它。
    pub(super) fn selected(&self) -> bool {
        self.rt.borrow().pin_is_selected(self.seq)
    }

    /// 图片的**显示矩形**（逻辑坐标）：`paint` 画图与取色取样共用这一个来源——
    /// 两处各算各的就会"看到哪、取到哪"差一个缩放/居中偏移。
    pub(super) fn image_rect(&self, bounds: Rect) -> Rect {
        // `bounds` 是逻辑 dp，FRAME=2 是物理像素；必须先除以本窗 DPI，
        // 否则高缩放下图片被多扣边、描边也变成 dpi 个物理像素。
        let f = FRAME as f32 / self.dpi.max(1.0);
        let inner_w = ((bounds.w as f32 - 2.0 * f).round() as i32).max(1);
        let inner_h = ((bounds.h as f32 - 2.0 * f).round() as i32).max(1);
        let (iw, ih) = fit_aspect(
            self.img.width() as i32,
            self.img.height() as i32,
            inner_w,
            inner_h,
        );
        Rect {
            x: bounds.x + f.round() as i32 + (inner_w - iw) / 2,
            y: bounds.y + f.round() as i32 + (inner_h - ih) / 2,
            w: iw,
            h: ih,
        }
    }

    /// 退出吸管模式（再右键 / `Esc`）。光标不用恢复：WM_SETCURSOR 每条移动都会把
    /// 光标重置回窗口类光标，我们只是不再抢。
    pub(super) fn exit_pick(&self) {
        self.pick.set(false);
        self.pick_at.set(None);
        self.pick_copied.set(false);
    }

    /// 取色：给定窗口内逻辑坐标，取该点图片像素的 RGB。不在图片上时 `None`。
    pub(super) fn pick_sample(&self, pos: Point) -> Option<([u8; 3], Rect)> {
        let bounds = self.live_bounds(Rect::new(0, 0, 1, 1));
        let img = self.image_rect(bounds);
        image_pixel_at(
            self.img.width(),
            self.img.height(),
            img,
            (pos.x as f32, pos.y as f32),
        )
        .and_then(|p| sample_rgb(&self.bitmap, p))
        .map(|rgb| (rgb, img))
    }

    /// 滚轮 → 缩放（用户口径：一格 10%，下限 10%）。
    ///
    /// `delta` 是**原始**滚轮量（`WHEEL_DELTA = 120` 一格，见 `PointerKind::Wheel`）。
    /// 先攒够一格再动：精密触控板会连着一串小 delta，只看符号等于每个小 delta 都当一格。
    ///
    /// ★ 尺寸必须**延后**改（`ctx.defer_blocking`）：`SetWindowPos` 会同步派发 `WM_SIZE`，
    /// 那条路上要再借一次窗口状态去重绘，在事件回调栈里做就是 `&mut` 别名（windui 铁律 6，
    /// `EventCtx::open_window` 的注释里写着同一件事）。
    pub(super) fn on_wheel(&self, ctx: &mut EventCtx, delta: i32, cursor: Point) {
        let acc = self.wheel.get() + delta;
        let notches = acc / WHEEL_DELTA;
        self.wheel.set(acc - notches * WHEEL_DELTA);
        if notches == 0 {
            return;
        }
        let old = self.pct.get();
        let new = zoom_step(old, notches);
        if new == old {
            return;
        }
        self.pct.set(new);

        let hwnd = self.own_hwnd();
        if hwnd == 0 {
            return;
        }
        let Some((wx, wy, _ww, _wh)) = crate::platform::win_util::window_rect_hwnd(hwnd) else {
            return;
        };
        let (old_w, old_h) = zoomed_size(self.img.width(), self.img.height(), old);
        let (new_w, new_h) = zoomed_size(self.img.width(), self.img.height(), new);
        // 光标**屏幕**坐标 = 窗口左上角 + 物理客户区坐标。`pe.pos` 是逻辑客户区坐标
        // （宿主已 /scale，见 windui `UiHost::on_pointer`），乘回 dpi 才是物理。
        // 锚点算在**图片**左上角上（窗口左上角还要再让出 FRAME 圈描边）——两者缩放比不同，
        // 混着算会让光标下的内容每滚一格漂一点。
        let cx = wx + (cursor.x as f32 * self.dpi).round() as i32;
        let cy = wy + (cursor.y as f32 * self.dpi).round() as i32;
        let img_ox = zoom_anchor(wx + FRAME, old_w, new_w, cx);
        let img_oy = zoom_anchor(wy + FRAME, old_h, new_h, cy);
        let (nx, ny, nw, nh) = frame_inflate((img_ox, img_oy, new_w, new_h));
        // ★ 记下命令窗口的**逻辑**尺寸：缩放后 windui 不重排、`paint` 拿到的 `bounds` 会停在
        // 旧尺寸 → 图片不随窗口缩放、露黑边。`paint` 优先用 `GetWindowRect` 的真实尺寸，这一
        // 格是没真窗口时（离屏单测）的确定性回退，也让运行期在查窗口之前就有正确值可用。
        self.target_size.set(Some((
            ((nw as f32 / self.dpi).round() as i32).max(1),
            ((nh as f32 / self.dpi).round() as i32).max(1),
        )));
        ctx.defer_blocking(move || {
            crate::platform::win_util::set_window_rect_hwnd(hwnd, nx, ny, nw, nh);
        });
        // 尺寸恰好取整到同一像素时不会有 `WM_SIZE`，这一句保证百分比角标也会更新。
        ctx.mark_dirty_all();
    }

    /// Ctrl+滚轮 → 调整**整窗透明度**（用户口径："可以按住Ctrl+滚轮调整"，一格 10%，
    /// 钳在 [`ALPHA_MIN`]-[`ALPHA_MAX`]）。
    ///
    /// 与 [`on_wheel`] 共用同一个 `wheel` 累计器——两次手势靠 Ctrl 区分（一次滚轮只能对应
    /// 一种语义），互不干扰。透明度只调 OS 层属性、不改窗口尺寸，无需 `defer_blocking`
    /// （不触发 `WM_SIZE`，也就不存在 `&mut` 别名问题）。
    pub(super) fn on_wheel_alpha(&self, _ctx: &mut EventCtx, delta: i32) {
        let acc = self.wheel.get() + delta;
        let notches = acc / WHEEL_DELTA;
        self.wheel.set(acc - notches * WHEEL_DELTA);
        if notches == 0 {
            return;
        }
        let old = self.alpha_pct.get();
        let new = alpha_step(old, notches);
        if new == old {
            return;
        }
        self.alpha_pct.set(new);
        let hwnd = self.own_hwnd();
        if hwnd != 0 {
            crate::platform::win_util::set_window_alpha(hwnd, pct_to_alpha(new));
        }
    }
}

impl Widget for PinCanvas {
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
        // ★★ `bounds` 是 windui 按布局算出的逻辑客户区。但本窗是被 `on_wheel` 用 `SetWindowPos`
        // 外部缩放的，windui 的 `WM_SIZE` 不请求重排 → 缩放后 `bounds` 停在 100% 旧尺寸，
        // 图片按旧尺寸画、窗口却已变 → 图片与描边之间露出一圈黑。下面拿**真实窗口尺寸**
        // 作画，绕开布局陈旧。（用户报的同一现象还有第二个原因——系统跟踪尺寸
        // 收口，已由 windui 补丁 095 的 `.popup(true)` 修掉，见 `live_bounds` 的注释。）
        let layout = bounds;
        let bounds = self.live_bounds(layout);
        // ★ 让 DWM 把**窗口本身**切成圆角：贴图窗是非分层窗，位图里的透明
        // 四角经 `SetDIBitsToDevice` 会被画成黑色。DWM 圆角是窗口级裁剪——带抗锯齿、
        // 真正透出桌面，且**不要求**逐像素分层后端（stackshot 浮窗同款做法，见
        // `.ex/截图/调研结果/Loomy-18-stackshot-机制调研.md` ）。
        // 只在位图四角确实透明时开：任意区域 / 未圆角窗口的方形截图必须保持方角，
        // 否则会被切掉四个角。换图时 `set_canvas_bitmap` 把标记置回，下一帧重新判定。
        let hwnd = self.own_hwnd();
        if hwnd != 0 && !self.corner.replace(true) {
            crate::platform::win_util::set_window_corner_round(
                hwnd,
                corners_transparent(&self.bitmap),
            );
        }
        canvas.clear_rect(
            bounds.x as f32,
            bounds.y as f32,
            bounds.w as f32,
            bounds.h as f32,
        );
        // ★ 整块客户区 = 图片 + 2×FRAME 的描边。图片画在描边以内的 `inner` 区。
        //
        // ★★ 关键：图片矩形必须**严格保持原图宽高比**（见 `fit_aspect`）。不能直接拿
        // `bounds` 减描边当目标矩形交给 `draw_image(Fit::Fill)`——Fill 是按目标矩形
        // 非等比拉伸的，DPI 取整 / `WM_SIZE` 时序下 `bounds` 与目标尺寸差 1px 就会被
        // 放大成"缩小到 10% 图片变成横向长条"这种变形。按原图比例在 `inner` 内取最大
        // 矩形并居中，任何取整误差最多留 1px 留白、绝不拉伸。
        // 描边宽度（FRAME）与 fit 居中都收在 `image_rect` 里——与取色取样共用同一个
        // 矩形来源，保证"看到哪、取到哪"。
        let img = self.image_rect(bounds);
        canvas.draw_image(&self.img, img, Fit::Fill, 0.0, 1.0);
        // 两层描边（详见模块头）：外环深、内环浅 —— 任何背景色下至少有一层能和背景拉开。
        let selected = self.selected();
        let outer = if selected {
            RING_SELECTED
        } else if self.hover.get() {
            RING_HOVER
        } else {
            RING_OUTER
        };
        let ring = 1.0 / self.dpi.max(1.0);
        stroke_ring(canvas, bounds, 0.0, ring, outer);
        stroke_ring(canvas, bounds, ring, ring, RING_INNER);

        // ── 缩放百分比角标（图片左上角，用户口径："在图片左上角以百分比的样式显示缩放因子"）──
        //
        // ★ 只在**非 100%**（用户手动缩放过）时显示：100% 是出厂默认，没必要占地方；一旦
        // 滚轮动过才浮现，告诉用户"当前是几倍、这里支持滚轮缩放"。
        // ★ **直角**（无圆角）：用户要的是和截图尺寸标签一致的硬朗风格，不是胶囊。
        // ★ **贴合图片左上角的描边线**：徽标左上角对齐图片内缘左上角（覆盖图片角、不压描边）。
        // 它是画在图片之上的**纯叠加层**——只改画布上几个像素，绝不影响图片本身尺寸，
        // 也不影响窗口尺寸（窗口尺寸只由缩放百分比决定，见 `on_wheel`）。所以"比例和图片分离、
        // 不影响图片尺寸"天然成立。底色深色半透明，压在任何图片内容上都能读出来。
        let pct = self.pct.get();
        if pct != 100 {
            let label = format!("{pct}%");
            let ts = TextStyle::new(LABEL_FONT);
            let m = canvas.measure_text(&label, &ts);
            let bw = m.w.max(1) + 8;
            let bh = m.h.max(16) + 4;
            // 贴合图片左上角的描边内缘（徽标左上角 = 图片左上角）。
            let bx = img.x as f32;
            let by = img.y as f32;
            canvas.fill_rect(
                bx,
                by,
                bw as f32,
                bh as f32,
                &WPaint::fill(color(LABEL_BG, LABEL_ALPHA)),
            );
            // 内缩 2px：`draw_text` 盒子高度取自然行高（垂直居中退化为顶对齐），上下各留 2px
            // 才是真正的视觉居中。
            canvas.draw_text(
                &label,
                Rect::new(bx as i32, (by + 2.0) as i32, bw, m.h.max(16)),
                color(LABEL_FG, 255),
                Align::Center,
                &ts,
            );
        }
        // 真实尺寸与布局尺寸差一截（说明布局没跟上外部缩放）→ 请求下一帧重排，让 windui 的
        // `bounds` 收敛到真实窗口尺寸，后续局部重绘的脏区才不会停在旧尺寸上（否则仍可能
        // 在放大后的窗口里留一圈没被重画的黑）。阈值 2px 容忍 DPI 取整的 1px 噪声，只在
        // "真的缩放过"时才重排，避免每帧无谓重排。
        if (bounds.w - layout.w).abs() > 2 || (bounds.h - layout.h).abs() > 2 {
            windui::anim::request_relayout();
        }

        // ── 取色徽标（吸管模式）：跟随光标；最左色块一列，右侧三种颜色
        // 系统分行左对齐（用户口径："HEX: … / RGB: …"）──
        //
        // ★ 画在**本窗画布**上而不是另开小窗：贴图是分层窗、一窗一 alpha，再开窗就要
        // 走便签那套 owner 拆窗；而徽标只在吸管悬停时存在，画进画布零新窗口。
        // ★ 不放大（用户口径："用户可以自己对图片放大"——滚轮缩放照常可用，映射按
        // `image_rect` 现算，缩放中取色依然逐像素对准）。
        if self.pick.get() {
            if let Some((pos, rgb)) = self.pick_at.get() {
                let lines = pick_lines(rgb, self.pick_copied.get());
                let ts = TextStyle::new(LABEL_FONT);
                let ms: Vec<_> = lines.iter().map(|l| canvas.measure_text(l, &ts)).collect();
                let text_w = ms.iter().map(|m| m.w.max(1)).max().unwrap_or(1);
                let line_h = ms.iter().map(|m| m.h.max(16)).max().unwrap_or(16);
                let sw = 12i32; // 色块边长
                let bw = 2 + sw + 4 + text_w + 4;
                let bh = 2 + line_h * lines.len() as i32 + 2;
                // 挂在光标右下，越界就往回钳进窗口。
                let bx = (pos.x + 14).clamp(bounds.x, (bounds.x + bounds.w - bw).max(bounds.x));
                let by = (pos.y + 20).clamp(bounds.y, (bounds.y + bounds.h - bh).max(bounds.y));
                canvas.fill_rect(
                    bx as f32,
                    by as f32,
                    bw as f32,
                    bh as f32,
                    &WPaint::fill(color(LABEL_BG, LABEL_ALPHA)),
                );
                // 色块：当前色的实色样本（取色的"眼见为实"），独占最左一列、垂直居中。
                canvas.fill_rect(
                    (bx + 2) as f32,
                    (by + (bh - sw) / 2) as f32,
                    sw as f32,
                    sw as f32,
                    &WPaint::fill(color((rgb[0], rgb[1], rgb[2]), 255)),
                );
                // 文字：每行独立画在同一 x 上（`Align::Start` = 左对齐），行高统一。
                let tx = bx + 2 + sw + 4;
                for (i, m) in ms.iter().enumerate() {
                    canvas.draw_text(
                        &lines[i],
                        Rect::new(tx, by + 2 + line_h * i as i32, m.w.max(1) + 4, m.h.max(16)),
                        color(LABEL_FG, 255),
                        Align::Start,
                        &ts,
                    );
                }
            }
        }
    }

    fn on_event(&mut self, ctx: &mut EventCtx, ev: &Event) -> bool {
        match ev {
            Event::Pointer(pe) => match pe.kind {
                PointerKind::Down if pe.button == MouseButton::Left => {
                    // ★ 取色单击：复制当前色并**保持吸管**（继续点别的像素），
                    // 徽标显示「已复制」直到下一次移动（见 `pick_copied`）。不进入
                    // 拖动/置顶/选中——吸管期间窗口的手势语义全部让位给取色。
                    // ★ 一次复制**全部三种格式**（用户口径："复制全部颜色，
                    // 而不是只有 16 进制"）——三行文本（HEX/RGB/HSL）一起进剪贴板，
                    // 用的时候各取所需。
                    if self.pick.get() {
                        if let Some((rgb, _)) = self.pick_sample(pe.pos) {
                            self.pick_at.set(Some((pe.pos, rgb)));
                            let text = pick_lines(rgb, false).join(
                                "
",
                            );
                            crate::platform::clipboard_history::copy_text(&text);
                            self.pick_copied.set(true);
                            log::info!("贴图取色：复制全部格式");
                        }
                        ctx.mark_dirty_all();
                        return true;
                    }
                    // ★ 双击取消：前提是「窗口内任意点都能收到 LButtonDown」——无边框窗的
                    // 外圈 8px 曾被 windui 判成缩放热区（补丁 022-a 已修），否则靠近边缘
                    // 双击会被 WM_NCHITTEST 截走。
                    // 手势归 `ExitPolicy::PIN` 管（`core::exit_policy`）：这里不写死 `>= 2`，
                    // 免得以后"改画板顺手把贴图也改了"。
                    // ★ 锁定豁免：双击关闭被「锁定图片」拦下（锁了就只能右键解除 / 关闭）。
                    if ExitPolicy::PIN.double_click && pe.click_count >= 2 {
                        if !self.rt.borrow().pin_locked(self.seq) {
                            self.close(ctx);
                        }
                        return true;
                    }
                    let hwnd = self.own_hwnd();
                    // ★ 点击即置顶（用户要求："允许点击已 pin 的任意图片，被点击的图片上升到
                    // 最高层"）。必须在取捕获**之前**做：置顶会改 z 序，若先 `ctx.capture()`
                    // 则 SetWindowPos 有可能把捕获状态一并换掉。
                    //
                    // 贴图窗互为同级（同一个 owner 的 owned 子窗），`HWND_TOPMOST` 会把
                    // 被点的这一个提到最顶那一档——与 `move_window_hwnd` 拖动时用的档位一致，
                    // 不会出现"拖到一半又被别的贴图盖住"。
                    crate::platform::win_util::raise_window_hwnd(hwnd);
                    // ★ 点击即**选中**（用户口径）：`Esc` 只关选中的这一张、
                    // `Ctrl+S` 只另存这一张。选中态存在 `Runtime` 里（跨窗口唯一），
                    // 本窗因此要在置顶之后重绘一次，把"选中"实边画出来。
                    self.rt.borrow_mut().select_pin(self.seq);
                    ctx.mark_dirty_all();
                    // ★ 锁定 = 完全锁定（用户口径）：不进入拖动——点击仍置顶
                    // 与选中（选中是 Ctrl+S 另存的前提，锁定不减这个能力），但移动禁掉。
                    if !self.rt.borrow().pin_locked(self.seq) {
                        self.drag.set(Some(pe.pos));
                        ctx.capture();
                    }
                    true
                }
                PointerKind::Move => {
                    // ★ 取色移动：刷新徽标（不走拖动分支）。不换光标（口径）。
                    if self.pick.get() {
                        self.pick_at
                            .set(self.pick_sample(pe.pos).map(|(rgb, _)| (pe.pos, rgb)));
                        // 「已复制」反馈只在原地等——一动就是新的取样点，反馈过期。
                        self.pick_copied.set(false);
                        ctx.mark_dirty_all();
                        return true;
                    }
                    let Some(g) = self.drag.get() else {
                        return false;
                    };
                    let hwnd = self.own_hwnd();
                    if hwnd == 0 {
                        return false;
                    }
                    // 新原点 = 当前鼠标**屏幕坐标** − 抓取点（窗口本地坐标）。
                    // 不做增量累加：鼠标可能被别的窗口"吃掉"几条移动消息，累加会越拖越偏。
                    let (mx, my) = cursor_pos();
                    // `cursor_pos()` 与 `move_window_hwnd` 都是**物理像素**；抓取点 `g` 是
                    // windui 给的**逻辑**窗口本地坐标，须乘 DPI 转回物理再减，否则非 100% DPI
                    // 下拖动会整体偏移。
                    let gx = (g.x as f32 * self.dpi).round() as i32;
                    let gy = (g.y as f32 * self.dpi).round() as i32;
                    crate::platform::win_util::move_window_hwnd(hwnd, mx - gx, my - gy);
                    true
                }
                PointerKind::Up if pe.button == MouseButton::Left => {
                    self.drag.set(None);
                    // ★ 必须显式还捕获（用户报"只能移动其中一张贴图"的根因）。
                    //
                    // windui 的捕获是**控件自己申请、自己归还**：`dispatch_pointer` 只在
                    // `ctx.capture()/release_capture()` 时改捕获态，**Up 不会自动解除**。
                    // 漏掉这一句的后果不是"多抓一会儿"，而是那一个窗口**永久**持有 OS 鼠标
                    // 捕获——此后全屏的按下都被它收走（指针在别的贴图上也一样），于是只有
                    // 第一张被点过的贴图能拖动。窗口被关闭时才由系统兜底释放。
                    ctx.release_capture();
                    true
                }
                PointerKind::Down if pe.button == MouseButton::Right => {
                    // ★ 吸管期间右键 = 退出取色（不是再弹菜单）：给自己留一条
                    // "点错了随手退出"的路，菜单按钮太远。
                    if self.pick.get() {
                        self.exit_pick();
                        ctx.mark_dirty_all();
                        return true;
                    }
                    // ★ 右键不再直接关窗，交给 `PinWidget` 在**事件返回后**弹原生菜单
                    // （`TrackPopupMenu` 自带嵌套消息泵，直接在事件里同步弹会重入窗口过程 →
                    // `&mut` 别名 UB，见模块头"缩放：不能用 on_event 同步改尺寸"同一条纪律）。
                    // 此处返回 false：本画布不吞右键，`PinWidget` 层已经拦截处理过了。
                    false
                }
                PointerKind::Enter => {
                    self.hover.set(true);
                    ctx.mark_dirty_all();
                    true
                }
                PointerKind::Leave => {
                    self.hover.set(false);
                    // 吸管移出图片/窗口：徽标消失（回来再显）。
                    if self.pick.get() {
                        self.pick_at.set(None);
                    }
                    ctx.mark_dirty_all();
                    true
                }
                // ★ 滚轮缩放（用户口径：一格 10%，下限 10%）。`pe.pos` 是逻辑客户区坐标，
                // 乘回 dpi 才是物理屏幕坐标（见 `on_wheel`）。滚轮事件只在光标位于本窗
                // 上方时投递到这里——"点哪张动哪张"是 OS 自然给的，不用额外判定命中。
                // 按住 Ctrl 时退化为**调透明度**（用户口径："可以按住Ctrl+滚轮调整"）。
                // ★ 锁定 = 完全锁定（用户口径）：缩放与透明度一起禁——
                // "锁定"就是这张图连位置带状态全都定死，只有右键能解锁。
                PointerKind::Wheel(delta) => {
                    if self.rt.borrow().pin_locked(self.seq) {
                        return true;
                    }
                    if crate::platform::win_util::control_down() {
                        self.on_wheel_alpha(ctx, delta);
                    } else {
                        self.on_wheel(ctx, delta, pe.pos);
                    }
                    true
                }
                _ => false,
            },
            // ★ 吸管期间 `Esc` = 退出取色（吃掉按键，别让它走到关窗）。
            // （守卫并进 match 臂：满足 clippy collapsible-if，行为不变）
            Event::Key(ke) if ke.pressed && self.pick.get() && ke.key == Key::Escape => {
                self.exit_pick();
                ctx.mark_dirty_all();
                true
            }
            _ => false,
        }
    }
}

/// 右键菜单对 **`PinCanvas`** 的 `Rc<RefCell<_>>` 透明封装。
///
/// 为什么需要这一层：windui 的 `EventCtx::defer_blocking` 闭包由框架持有、**在事件分发
/// 完全返回之后**才跑，闭包要么 `'static`、要么不借调用方的栈——`show_context_menu` 里要
/// 同步 `SetWindowPos`（旋转/镜像换尺寸）出自这个**延后任务**。
/// 它不能借 `&mut self`（事件回调还挂在那），所以用 `Rc<RefCell<PinCanvas>>` 共享：
/// `PinWidget` 只持这份 `Rc`（`Clone` 只是加了个引用计数），`on_event` 里克隆一份塞进
/// 闭包，`RefCell` 让变换/弹菜单在任务里 `borrow_mut` 改写画布状态。
///
/// 同时也把**右键弹菜单**从 `PinCanvas::on_event` 里抽出来放在这里拦截：`TrackPopupMenu`
/// 自带嵌套消息泵，直接同步弹会重入窗口过程（`&mut` 别名 UB），必须 `defer_blocking`。
impl Widget for PinWidget {
    fn measure(&self, avail: Size, style: &Style, text: &mut dyn TextEngine) -> Size {
        self.0.borrow().measure(avail, style, text)
    }

    fn paint(
        &self,
        bounds: Rect,
        content: Rect,
        focused: bool,
        enabled: bool,
        canvas: &mut dyn Canvas,
        style: &Style,
    ) {
        self.0
            .borrow()
            .paint(bounds, content, focused, enabled, canvas, style)
    }

    // ★ 必须显式声明想收右键：windui 的事件分发对**非左键** Down/Up 默认不投递到控件，
    // 除非控件 override `wants_right_click()`（见 windui `core.rs` 的 `dispatch`）。
    // 少了它，右键 Down 根本到不了下面的 `on_event` —— 右键菜单永不会弹出。
    fn wants_right_click(&self) -> bool {
        true
    }

    fn on_event(&mut self, ctx: &mut EventCtx, ev: &Event) -> bool {
        // 右键按下：**延后**弹原生菜单（见 struct 文档）。`ctx.defer_blocking` 的闭包不能借
        // self，先克隆一份 `Rc` 进去；离屏单测没有真窗口（hwnd==0）时跳过，避免
        // `TrackPopupMenu` 在没有窗口的循环里挂死。左键触发的双击/拖动等仍走画布自身。
        if matches!(
            ev,
            Event::Pointer(pe)
                if pe.kind == PointerKind::Down && pe.button == MouseButton::Right
        ) {
            let (hwnd, x, y) = {
                let c = self.0.borrow();
                // 把被右键的那一张抬到最顶，保证菜单显示时它不被别的贴图盖住。
                crate::platform::win_util::raise_window_hwnd(c.own_hwnd());
                let (mx, my) = cursor_pos();
                (c.own_hwnd(), mx, my)
            };
            let rc = self.0.clone();
            if hwnd != 0 {
                ctx.defer_blocking(move || show_context_menu(&rc, x, y));
            }
            return true;
        }
        self.0.borrow_mut().on_event(ctx, ev)
    }
}

// ── 右键菜单：构建、弹出、命令分发 ─────────────────────────────────────────
//
// 全部挂在 `ctx.defer_blocking` 的延后任务里跑（`PinWidget::on_event` 只在真有窗口时才
// defer），菜单自带的嵌套消息泵、同步 `SetWindowPos` 都安全——此时事件分发
// 已经返回，没有任何活动的窗口 `&mut` 借用。
