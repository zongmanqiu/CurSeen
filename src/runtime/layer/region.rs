//! 截图**区域选择窗**：整张虚拟桌面的冻结帧 + 整屏压暗 + 选区尺寸。
//!
//! 这是"叠层"的第一个消费方。它与屏幕注释共用同一个冻结帧来源
//! （[`crate::core::backdrop::Backdrop::capture`] → `platform::screenshot::grab`），
//! 共用同一套几何换算（[`WorldMap`]）。
//!
//! # 单位纪律（三套坐标，别混）
//!
//! | 名字 | 类型 | 含义 |
//! |---|---|---|
//! | `Point` / `windui::Rect` | **i32** | windui 事件与 Canvas 的**逻辑**像素 |
//! | [`LRect`] | **f32** | 逻辑像素（浮点版：方向键微调 1 **物理**像素在 150% DPI 下是 0.667 逻辑像素，i32 存不下） |
//! | 冻结帧 | **i32 物理** | 世界坐标 − 虚拟桌面原点 |
//!
//! 三者之间**只允许**经 [`WorldMap`]，尤其是 `confirm` 那一步：旧实现把逻辑坐标直接
//! 当物理坐标传给 `confirm_snap`，非 100% 缩放下裁出来的区域是错的。
//!
//! # 外观（★ 用户口径）
//!
//! - **一进来就整屏压暗**："就好像是已经开始截图了一样"——用户靠这个知道自己进了截图态。
//! 框选之后改为"选区保持原亮度、选区外压暗"。
//! - **文字提示只留两处**（口径二修）：选区**右下角**的像素尺寸 `W × H`
//! （"图片大小展示在截图区域的右下角"），以及**屏幕左下角**的快捷键**清单面板**
//! （竖排，一行一条「按键 + 说明」，深色半透明底 + 亮字，仅普通截图档）。★ 口径演变：
//! 底部居中提示条曾经整体删除（原话"其它文字提示都不要…这些都非常多余"）；
//! 用户改主意要回提示，首版一行小字，随即拿参考图纠偏成竖排清单——
//! 清单**只列真实存在的键位**，别家工具的键位（W/A/S/D、Ctrl+A、N/M…）没有就不抄。
//! 见 `paint` 里的面板段与两条回归测试。
//! - **选区边界是主色蓝**（见 [`ACCENT`]）。历史上那一圈红橙边框（连同它带着的准星 +
//! 坐标小矩形）已整体删除；放大镜在以**新的形态**回归，见下。
//!
//! # ★ 智能窗口检测 + 鼠标放大镜（用户口径）
//!
//! 两条都是"把框选做得更准"的手段，一个管**整块**、一个管**边界**：
//!
//! - **智能窗口检测**：悬停时算出光标下那个程序窗口的外框，画成"推荐框"，**单击**即选中
//! 它（用户点名的"单击自动选择窗口边界"）。外框取 DWM 的可见外框且**贴边不内缩** ——
//! 这条是用户拿参照实现（flashot）点名要求的，那个实现又内缩了一圈边框厚度（理由见
//! [`crate::platform::window_probe`] 模块头）。拖动仍是"我自己框"，两者互不干扰：
//! 一动手拖，推荐框立刻撤掉。
//! - **鼠标放大镜**：光标旁一块 240×160、4 倍的小取景器，准星指出"光标这一个像素"。
//! 实现复用画中画那套独立分层窗（见
//! [`crate::runtime::layer::region_magnifier`] 的模块头：为什么不去画布上画）。
//!
//! # 交互
//!
//! | 手势 | 语义 |
//! |---|---|
//! | 左键拖拽 | 框选；松手即确认 |
//! | 左键单击（无位移） | 有推荐框 → 选中光标下那个窗口；否则取消 |
//! | 右键单击 | 取消 |
//! | Enter | 确认当前选区；无选区时 = 整屏 |
//! | Esc | 取消 |
//! | 方向键 | 微调选区（1 物理像素；Shift = 10） |
//!
//! （键盘那几条**照常生效**需要两半都就位：① 内容元素 `focusable(true)` +
//! `autofocus_take`，windui 只把按键投给持有控件焦点的节点；② OS 层前台焦点真落到
//! 区域窗上——`ctx.open_window` 只入队、平台在事件分发返回后才建窗，所以激活要由
//! 区域窗自己的 30ms `on_interval` 排一次 `defer_blocking`。此前两半缺一，用户先报"方向键、Enter
//! 根本没用"，后又报"Esc 退不出、右键却能退"：右键点一下顺带激活了窗口，Esc 则
//! 一直发给原来的前台程序。左下角的快捷键清单面板只在普通截图档出现，见上。
//! `Enter` 的"无选区 = 整屏"刻意保持不变：它是写在本文档里的既有契约，随手改成
//! "光标下的窗口"会让老用户莫名其妙。）
//!
//! 窗口是**无边框 + 不缩放**的：配合补丁 022-a，外圈那 8 逻辑像素不再被当成缩放热区，
//! 最边上也能起手框选。

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use windui::core::{EventCtx, Widget};
use windui::event::{Event, Key, MouseButton, PointerKind};
use windui::geometry::{Color, Point, Rect};
use windui::prelude::*;
use windui::render::image::{Fit, Image as WImage};
use windui::render::Canvas;
use windui::render::Paint as WPaint;
use windui::spec::Align;
use windui::text::{TextEngine, TextStyle};

use crate::core::backdrop::{DIM_ALPHA, DIM_COLOR};
use crate::core::exit_policy::ExitPolicy;
use crate::core::geometry::Rect as LRect;
use crate::core::image::RgbaBitmap;
use crate::runtime::layer::WorldMap;
use crate::runtime::Runtime;

/// 区域选择窗标题（`activate_window_by_title` / 日志按它找窗）。
pub const REGION_TITLE: &str = "CurSeen 截图区域";

/// 选区边界与压暗遮罩。
///
/// 选区边界用**主色蓝**（与产品 accent 同源）；旧值是红橙 `(224,92,58)`——用户
/// 说截图时"有一个带红色边框的小矩形…要删除"，红色在本产品里只出现在这里。
const ACCENT: (u8, u8, u8) = (76, 139, 245);

/// 推荐框的边框宽度（逻辑像素）。
/// ★ 起推荐框**只有边框、没有填充**（原 `HOVER_FILL_ALPHA=48` 已删）：
/// 用户要求框内保持原亮度（"大部分截图软件也都这么做"）。
const HOVER_BORDER_W: i32 = 2;

/// 「单击」与「拖拽」的分界（逻辑像素）：选区小于这个尺寸仍按单击算。
///
/// ★ **单一来源**：[`SnapRegionCanvas::has_selection`]（`Up` 时判断"这是单击还是
/// 拖拽"）与拖拽分支里"要不要撤掉推荐框"共用它。两处各写一个字面量 3.0，
/// 就会出现"单击判定"与"撤框判定"阈值不一致 —— 那种错只在边界上复现，
/// 现场几乎查不出来。
const CLICK_SLOP: f32 = 3.0;

/// 一个选区是否已经构成"真拖拽"（而不是按下时那点抖动）。
fn is_drag(r: LRect) -> bool {
    r.w >= CLICK_SLOP && r.h >= CLICK_SLOP
}

/// 智能窗口检测的**位移节流**（逻辑像素）：光标挪不够这么远就复用上一次的结果。
const PROBE_MIN_PX: f32 = 3.0;
/// 智能窗口检测的**时间节流**（毫秒）。
///
/// 一次探测要枚举全部顶层窗（几十次系统调用），而鼠标移动事件可以到几百 Hz —— 不节流
/// 的话"悬停"这一个动作就能把 CPU 吃满。推荐框晚 60ms 亮起来，人是察觉不到的。
const PROBE_MIN_MS: u64 = 60;

fn color(c: (u8, u8, u8), a: u8) -> Color {
    Color::rgba(c.0, c.1, c.2, a)
}

/// 浮点逻辑矩形 → windui 的 i32 矩形（只在绘制/命中时才需要）。
fn irect(r: LRect) -> Rect {
    Rect {
        x: r.x.round() as i32,
        y: r.y.round() as i32,
        w: r.w.round() as i32,
        h: r.h.round() as i32,
    }
}

/// 归一化拖拽起点/终点为矩形（允许反向拖拽），并钳到窗口内。
///
/// `square = true` 时把结果约束成**正方形**（用户口径：选区时按住 Shift 要
/// 正方形选区）：边长取两轴位移里**较长**的那一边，方向分别跟随光标相对锚点的正负号 ——
/// 于是"往左上拖"得到的是锚点左上方的正方形，与手的感觉一致，而不是硬把光标吸到某个方向。
///
/// ★ 次序：**先算该方向还剩多少地方，再让边长不超过它**。反过来（先夹矩形、再改成正方形）
/// 会让正方形被各边独立 clamp 削掉一角，出来的是矩形 —— 而"是正方形"正是这条的全部意义。
fn norm_rect(a: Point, b: Point, w: i32, h: i32, square: bool) -> LRect {
    let dx = b.x - a.x;
    let dy = b.y - a.y;
    // 方向：0 归正 —— 拖着拖着某一轴恰好不动时，仍要得到一个正方形而不是一条线。
    let sx = if dx < 0 { -1 } else { 1 };
    let sy = if dy < 0 { -1 } else { 1 };

    // 锚点朝这两个方向各还剩多少空间。
    let room_x = (if sx > 0 { w - a.x } else { a.x }).max(0);
    let room_y = (if sy > 0 { h - a.y } else { a.y }).max(0);

    let (mut sw, mut sh) = (dx.unsigned_abs() as i32, dy.unsigned_abs() as i32);
    if square {
        let side = sw.max(sh).min(room_x).min(room_y);
        sw = side;
        sh = side;
    } else {
        sw = sw.min(room_x);
        sh = sh.min(room_y);
    }

    LRect {
        x: (if sx > 0 { a.x } else { a.x - sw }) as f32,
        y: (if sy > 0 { a.y } else { a.y - sh }) as f32,
        w: sw as f32,
        h: sh as f32,
    }
}

/// 截图区域选择画布。
struct SnapRegionCanvas {
    rt: Rc<RefCell<Runtime>>,
    map: WorldMap,
    /// 冻结帧的 windui 图像（开窗时构建一次；整屏转换不便宜，不能每帧做）。
    ///
    /// 铺底图只需要这张 `WImage`；**取样**（放大镜）要的是 [`Self::frame`]。
    img: WImage,
    /// 冻结帧的**原始位图**：只服务放大镜（`WImage` 拿不回像素）。
    ///
    /// 曾因为"放大镜删除"而不持有它；放大镜以新形态回归，又拿回来。
    /// `Rc` 是从 `snap_frame_bitmap()` 直接接过来的，不额外拷一份整屏像素。
    frame: Rc<RgbaBitmap>,
    /// 拖拽锚点（逻辑坐标）。`Some` = 正在拖。
    anchor: Option<Point>,
    /// 当前选区（逻辑坐标，已归一化）。
    sel: Option<LRect>,
    /// 智能窗口检测：光标下推荐窗口的外框（逻辑坐标）。一动手拖就清掉。
    hover: Option<LRect>,
    /// 上次探测时的光标位置（逻辑坐标）—— 位移节流判据。
    probe_pos: Option<(f32, f32)>,
    /// 上次探测时刻 —— 时间节流判据。
    probe_at: Option<Instant>,
}

impl SnapRegionCanvas {
    fn new(rt: Rc<RefCell<Runtime>>, map: WorldMap, img: WImage, frame: Rc<RgbaBitmap>) -> Self {
        Self {
            rt,
            map,
            img,
            frame,
            anchor: None,
            // ★ 不再预填"上次选区"。整个「记住上次框选」的机制随
            // 「按上次选区截图」快捷键一起删除（用户口径：这个功能不要）——留一个
            // 隐式预填反而会让"每次打开都是干净状态"这件事变得不可预期。
            sel: None,
            hover: None,
            probe_pos: None,
            probe_at: None,
        }
    }

    /// 跟踪光标：刷新鼠标放大镜，并按节流重算"推荐框"。
    ///
    /// 返回**推荐框是否真的变了** —— 只有它变了才值得把整块画布标脏（整屏重绘不便宜，
    /// 而移动事件可以到几百 Hz）。放大镜不吃这个返回值：它走自己的独立窗，与画布无关。
    fn track(&mut self, pos: Point) -> bool {
        // 逻辑 → 物理：放大镜取样与窗口命中判定都要物理像素（虚拟桌面坐标）。
        let (wx, wy) = self.map.to_world(pos.x as f32, pos.y as f32);
        let screen = self.rt.borrow().screen;
        let frame = self.frame.clone();
        self.rt
            .borrow_mut()
            .region_magnifier
            .update(&frame, (wx, wy), screen);

        // ── 智能窗口检测（位移 + 时间双重节流）──
        let due = self
            .probe_at
            .is_none_or(|t| t.elapsed().as_millis() as u64 >= PROBE_MIN_MS);
        let moved = self
            .probe_pos
            .is_none_or(|(px, py)| (px - pos.x as f32).hypot(py - pos.y as f32) >= PROBE_MIN_PX);
        if !due && !moved {
            return false;
        }
        self.probe_pos = Some((pos.x as f32, pos.y as f32));
        self.probe_at = Some(Instant::now());
        let next = crate::platform::window_probe::detect_at(wx.round() as i32, wy.round() as i32)
            .map(|r| {
                self.map
                    .rect_to_window(LRect::new(r.x as f32, r.y as f32, r.w as f32, r.h as f32))
            });
        // 比"是否有"更细一档：窗口在屏幕上动（拖动被框的那个窗）时推荐框要跟着动。
        // 容差 0.5 逻辑像素——亚像素的抖动不值得重绘整屏。
        let changed = match (self.hover, next) {
            (None, None) => false,
            (Some(a), Some(b)) => {
                (a.x - b.x).abs() > 0.5
                    || (a.y - b.y).abs() > 0.5
                    || (a.w - b.w).abs() > 0.5
                    || (a.h - b.h).abs() > 0.5
            }
            _ => true,
        };
        self.hover = next;
        changed
    }

    /// 窗口的逻辑矩形（原点恒为 0,0）。
    fn window_rect(&self) -> LRect {
        self.map.logical_rect()
    }

    /// 选区是否够大（小于 [`CLICK_SLOP`] 逻辑像素当作"单击"）。
    fn has_selection(&self) -> bool {
        self.sel.is_some_and(is_drag)
    }

    /// 选区 → 冻结帧像素矩形（`confirm_snap` 要的坐标系）。
    fn sel_in_frame_px(&self) -> Option<LRect> {
        let r = self.sel?;
        if r.w < 1.0 || r.h < 1.0 {
            return None;
        }
        let d = self.map.dpi();
        Some(LRect {
            x: r.x * d,
            y: r.y * d,
            w: r.w * d,
            h: r.h * d,
        })
    }

    /// 平移选区（逻辑坐标增量），并保证整体留在窗口内。
    fn nudge(&mut self, dx: f32, dy: f32) {
        let win = self.window_rect();
        let Some(r) = self.sel else { return };
        let x = (r.x + dx).clamp(0.0, (win.w - r.w).max(0.0));
        let y = (r.y + dy).clamp(0.0, (win.h - r.h).max(0.0));
        self.sel = Some(LRect { x, y, ..r });
    }

    fn confirm(&mut self, ctx: &mut EventCtx) {
        match self.sel_in_frame_px() {
            Some(r) => {
                // ★ 唯一的坐标换算点：逻辑 → 物理只经 WorldMap。
                self.rt.borrow_mut().confirm_snap(r);
            }
            None => self.rt.borrow_mut().cancel_snap(),
        }
        ctx.request_close();
    }

    fn cancel(&mut self, ctx: &mut EventCtx) {
        self.rt.borrow_mut().cancel_snap();
        ctx.request_close();
    }
}

impl Widget for SnapRegionCanvas {
    fn measure(&self, avail: Size, _style: &Style, _text: &mut dyn TextEngine) -> Size {
        avail
    }

    // ★ 右键必须收（用户实测"右键无法退出选区"）：windui 对非左键的按下
    // 有**节点级过滤**——`wants_right_click()` 为 false（默认）时，右键事件根本不进
    // 本控件的 `on_event`。下面的右键取消分支写好了也是死代码。这是截图 / GIF / MP4
    // / 长截图四条框选共用的唯一取消手势（见模块头交互表），必须放行。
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
        canvas.clear_rect(
            bounds.x as f32,
            bounds.y as f32,
            bounds.w as f32,
            bounds.h as f32,
        );
        // 冻结帧铺满（窗口尺寸 = 虚拟桌面的逻辑尺寸，1:1）
        let (lw, lh) = self.map.logical_size();
        canvas.draw_image(
            &self.img,
            Rect::new(bounds.x, bounds.y, lw, lh),
            Fit::Fill,
            0.0,
            1.0,
        );

        // ── 压暗：整屏（无选区无推荐）/ 焦点区（选区或推荐框）之外 ──
        //
        // ★ 用户口径："进入截图状态时，我希望整个屏幕变暗。就好像是已经开始
        // 截图了一样。这样用户才知道我们进入状态了。" 旧实现只在**已经有选区**时压暗，
        // 刚进来那一瞬间画面与平时一模一样 → 用户不知道自己在截图态。
        let sel = self.sel.filter(|r| r.w > 0.0 && r.h > 0.0);
        // ★ 智能推荐框的内部同样保持原亮度（用户口径："智能选区里要正常，
        // 没有被我们的选区外颜色遮住，这样用户才能更容易识别出来说这里是被智能推荐
        // 选中的"）。旧实现整屏压暗、推荐框只叠半透明主色——框内内容照旧是暗的，
        // 与"已确认选区内部是亮的"观感割裂，用户认不出"这一块被推荐了"。
        // 有选区时不遮推荐框（推荐框本身也不画，见下），两者互斥。
        let hover = if sel.is_some() { None } else { self.hover };
        // ★ 色与 α 都取自 `core::backdrop`：截图**编辑画布**也要铺同一层压暗
        // （用户口径"就像在确定选区的时候一样"），常量只有一份才不会两处跑偏。
        let dim = color(DIM_COLOR, DIM_ALPHA);
        match sel.or(hover) {
            None => canvas.fill_rect(
                bounds.x as f32,
                bounds.y as f32,
                bounds.w as f32,
                bounds.h as f32,
                &WPaint::fill(dim),
            ),
            Some(sel) => {
                let r = irect(sel);
                let (x0, y0) = (bounds.x + r.x, bounds.y + r.y);
                let (x1, y1) = (x0 + r.w, y0 + r.h);
                // 焦点区外暗化遮罩（四条边各一块，零重叠）。焦点区 = 已确认选区，
                // 或（还没有选区时的）智能推荐框——两者内部都保持原亮度。
                for rr in [
                    Rect {
                        x: bounds.x,
                        y: bounds.y,
                        w: bounds.w,
                        h: r.y,
                    },
                    Rect {
                        x: bounds.x,
                        y: y1,
                        w: bounds.w,
                        h: bounds.h - r.y - r.h,
                    },
                    Rect {
                        x: bounds.x,
                        y: y0,
                        w: r.x,
                        h: r.h,
                    },
                    Rect {
                        x: x1,
                        y: y0,
                        w: bounds.w - r.x - r.w,
                        h: r.h,
                    },
                ] {
                    if rr.w > 0 && rr.h > 0 {
                        canvas.fill_rect(
                            rr.x as f32,
                            rr.y as f32,
                            rr.w as f32,
                            rr.h as f32,
                            &WPaint::fill(dim),
                        );
                    }
                }
                // 选区边界：1px（四条边矩形填充——与主渲染同款防缺角画法）。
                //
                // ★ 颜色从原来的红橙（224,92,58）换成主色蓝：用户说截图时
                // "有一个带红色边框的小矩形…要删除"。红色在本产品里只出现在这一处，
                // 换成主色后与整体配色一致；选区本身仍需要一条边界线（压暗对比之外再
                // 加一道明确的边，浅色底图上才看得出选到哪）。
                let border = color(ACCENT, 255);
                for rr in [
                    Rect {
                        x: x0,
                        y: y0,
                        w: r.w,
                        h: 1,
                    },
                    Rect {
                        x: x0,
                        y: y1 - 1,
                        w: r.w,
                        h: 1,
                    },
                    Rect {
                        x: x0,
                        y: y0,
                        w: 1,
                        h: r.h,
                    },
                    Rect {
                        x: x1 - 1,
                        y: y0,
                        w: 1,
                        h: r.h,
                    },
                ] {
                    canvas.fill_rect(
                        rr.x as f32,
                        rr.y as f32,
                        rr.w as f32,
                        rr.h as f32,
                        &WPaint::fill(border),
                    );
                }
                // ── 尺寸标签：选区**右下角**（用户口径："图片大小展示在截图区域的右下角"）
                //
                // 画在选区**内侧**贴边：选区贴着屏幕右下角时画到外面就出屏了；文字只覆盖
                // 屏幕显示，不进裁剪结果。整块提示条（"拖拽框选，松手完成 · Enter 确认…"）
                // 曾按用户要求整体删除（左下角另有快捷键清单
                // 面板，见 paint 末段），尺寸标签仍只留这一处。
                let (fw, fh) = (
                    (sel.w * self.map.dpi()).round() as i32,
                    (sel.h * self.map.dpi()).round() as i32,
                );
                let label = format!("{fw} × {fh}");
                let ts = TextStyle::new(13.0);
                let m = canvas.measure_text(&label, &ts);
                let bw = m.w.max(1) + 12;
                let bh = m.h.max(16) + 6;
                // ★ 直角（无圆角）：与贴图百分比角标一致的硬朗风格。
                // ★ 贴合选区右下角边框线：徽标底边/右边 = 选区底边/右边（去掉原来的 -2 内缩）。
                // 选区贴着屏幕右下角时画到外面就出屏了，故仍用 `.max` 把徽标钳在选区内。
                let bx = (x1 - bw).max(x0);
                let by = (y1 - bh).max(y0);
                canvas.fill_rect(
                    bx as f32,
                    by as f32,
                    bw as f32,
                    bh as f32,
                    &WPaint::fill(color((18, 22, 26), 208)),
                );
                // 内缩 3px 的好处：`draw_text` 盒子高度取自然行高（垂直居中退化为顶对齐），
                // 上下各留 3px 就是真正的视觉居中（见 `core::text_metrics` 的说明）。
                canvas.draw_text(
                    &label,
                    Rect::new(bx, by + 3, m.w.max(1), m.h.max(16)),
                    color((240, 243, 246), 255),
                    Align::Center,
                    &ts,
                );
            }
        }

        // ── 智能窗口检测的**推荐框** ──
        //
        // ★ 必须画在**压暗之后**：框外的部分是暗的，先画就一起被压暗了，等于没画。
        // 框内已在上面那一拍保持了原亮度（见 `hover` 的注释），只叠 2px 主色边框——
        // ★ 用户口径："捕获窗口的选区示意不要添加颜色，这样区域比较亮、
        // 看起来也好看，大部分截图软件也都这么做。"此前这里还有一层半透明主色填充
        // （`HOVER_FILL_ALPHA`），把窗口内容盖暗了；现在只留边框，框内保持原亮度。
        //
        // 观感与"已确认的选区"刻意区分开——那条是"选区外压暗 + 1px 边 + 右下角尺寸"，
        // 这条是"仅 2px 主色边 + 亮内容"。两者形状可能一模一样（单击选中的就是它），
        // 但一眼能看出哪个是"建议"、哪个是"已定"：有选区时这条根本不画（见下面的判据）。
        // ★ 判据取 `!has_selection()` 而不是 `sel.is_none()`：按下左键但还没拖够
        // `CLICK_SLOP` 时 `sel` 已是 `Some`（尺寸接近 0），可它语义上**还是单击** ——
        // 按 `sel.is_none()` 的话推荐框会在按下的那一瞬间视觉消失、状态却还在，
        // 看着像"按一下就坏了"。
        if !self.has_selection() {
            if let Some(h) = self.hover {
                let r = irect(h);
                let (x0, y0) = (bounds.x + r.x, bounds.y + r.y);
                let border = color(ACCENT, 255);
                for rr in [
                    Rect {
                        x: x0,
                        y: y0,
                        w: r.w,
                        h: HOVER_BORDER_W,
                    },
                    Rect {
                        x: x0,
                        y: y0 + r.h - HOVER_BORDER_W,
                        w: r.w,
                        h: HOVER_BORDER_W,
                    },
                    Rect {
                        x: x0,
                        y: y0,
                        w: HOVER_BORDER_W,
                        h: r.h,
                    },
                    Rect {
                        x: x0 + r.w - HOVER_BORDER_W,
                        y: y0,
                        w: HOVER_BORDER_W,
                        h: r.h,
                    },
                ] {
                    if rr.w > 0 && rr.h > 0 {
                        canvas.fill_rect(
                            rr.x as f32,
                            rr.y as f32,
                            rr.w as f32,
                            rr.h as f32,
                            &WPaint::fill(border),
                        );
                    }
                }
            }
        }

        // ── 屏幕左下角快捷键**清单面板**（用户口径，二修）──
        //
        // ★ 口径演变：底部居中提示条曾被整体删除（"其它文字提示都非常多
        // 余"）；用户改主意要回提示，首版做成一行小字；用户随即拿参考图
        // 纠偏——要的是**竖排清单面板**（一行一条「按键 + 说明」，深色半透明底 +
        // 亮字），不是一行小字。本段就是清单版。
        //
        // - **只列真实存在的键位**（`on_event` 的 Esc / Enter / 方向键 / 右键、Shift
        // 正方形、单击选中窗口、snap_flow 的"按住 Ctrl 拖框进编辑"）——参考图里
        // 别家工具的键位（W/A/S/D、Ctrl+A、N/M…）我们没有，一律不抄。★ 且每条
        // 必须**无条件为真**（二修教训："有假信息"）：单击只在有推荐框
        // 时才选中窗口（无则取消）、方向键没有选区时是空操作——条件不写清就是假信息。
        // - 底色深半透明 `(14,17,21,200)`（与右下角尺寸标签同族），字亮：键列近白、
        // 说明列稍暗但仍亮——两层对比都压得住暗遮罩。字号 15（首版 12.5 被用户
        // 判"太小"）。
        // - **选区或推荐框侵入面板区域 → 该帧不画**（原清单口径："若选区侵入到提示
        // 区域，则该区域进行隐藏"）：推荐框内部保持原亮度，面板压上去会糊。
        // - 模式从 `rt.snap.pending_mode()` 现查：画布不持有模式（构造点不用改），
        // RefCell 不可变借用于绘制期无冲突。
        let pending = self.rt.borrow().snap.pending_mode();
        if matches!(
            pending,
            Some(crate::runtime::snap::SnapMode::Shot)
                | Some(crate::runtime::snap::SnapMode::ShotPin)
        ) {
            const ROWS: [(&str, &str); 6] = [
                ("拖拽", "框选 · Shift = 正方形"),
                ("单击", "选中推荐框（无则取消）"),
                ("方向键", "微调选区 · Shift = 10px"),
                ("Ctrl", "按住拖框 = 编辑"),
                ("Enter", "确认 · 无选区 = 整屏"),
                ("Esc / 右键", "取消"),
            ];
            let ts = TextStyle::new(15.0);
            let mut key_w = 1;
            let mut desc_w = 1;
            let mut row_h = 18;
            for (k, d) in ROWS {
                key_w = key_w.max(canvas.measure_text(k, &ts).w);
                let dm = canvas.measure_text(d, &ts);
                desc_w = desc_w.max(dm.w);
                row_h = row_h.max(dm.h.max(16) + 4);
            }
            const MARGIN: i32 = 14;
            const PAD: i32 = 8;
            const GAP: i32 = 12;
            let pw = PAD * 2 + key_w + GAP + desc_w;
            let ph = PAD * 2 + row_h * ROWS.len() as i32;
            let px0 = bounds.x + MARGIN;
            let py0 = bounds.y + bounds.h - ph - MARGIN;
            let panel = LRect {
                x: px0 as f32,
                y: py0 as f32,
                w: pw as f32,
                h: ph as f32,
            };
            // 相交判定按"放宽 2px"算：贴着面板边缘擦过的选区也会让它让位，视觉上
            // 才有"藏干净了"的效果（贴边只判精确相交会留一像素的重叠，看着脏）。
            let hits = |r: LRect| {
                r.intersects(LRect {
                    x: panel.x - 2.0,
                    y: panel.y - 2.0,
                    w: panel.w + 4.0,
                    h: panel.h + 4.0,
                })
            };
            let occupied = sel.is_some_and(hits) || hover.is_some_and(hits);
            if !occupied {
                canvas.fill_rect(
                    px0 as f32,
                    py0 as f32,
                    pw as f32,
                    ph as f32,
                    &WPaint::fill(color((14, 17, 21), 200)),
                );
                for (i, (k, d)) in ROWS.iter().enumerate() {
                    let ty = py0 + PAD + i as i32 * row_h;
                    let th = row_h - 4;
                    canvas.draw_text(
                        k,
                        Rect::new(px0 + PAD, ty, key_w, th),
                        color((240, 243, 246), 255),
                        Align::Start,
                        &ts,
                    );
                    canvas.draw_text(
                        d,
                        Rect::new(px0 + PAD + key_w + GAP, ty, desc_w, th),
                        color((188, 195, 204), 255),
                        Align::Start,
                        &ts,
                    );
                }
            }
        }
    }

    fn on_event(&mut self, ctx: &mut EventCtx, ev: &Event) -> bool {
        let win = self.window_rect();
        match ev {
            Event::Pointer(pe) => match pe.kind {
                PointerKind::Down if pe.button == MouseButton::Left => {
                    self.anchor = Some(pe.pos);
                    self.sel = None;
                    // 按下也算一次光标位置更新：不动鼠标直接点，放大镜也要已经在正确位置。
                    self.track(pe.pos);
                    ctx.capture();
                    ctx.mark_dirty_all();
                    true
                }
                PointerKind::Move => {
                    let hover_changed = self.track(pe.pos);
                    match self.anchor {
                        // 正在拖：照旧框选。★ 一动手拖就撤掉推荐框 —— 用户已经用拖动
                        // 表达了自己的意图，再叠一个"建议框"只会让人分不清哪个才算数。
                        Some(a) => {
                            // ★ Shift = 正方形（用户口径："选区时按住 shift 键，
                            // 我希望能够创建正方形选区"）。修饰键**每帧从事件里重取**：
                            // 拖到一半按下或松开都立刻生效，不需要额外消费按键事件。
                            let r = norm_rect(a, pe.pos, win.w as i32, win.h as i32, pe.mods.shift);
                            self.sel = Some(r);
                            // ★ 只有**真拖拽**才撤掉推荐框。按下左键期间那点鼠标抖动
                            // （<`CLICK_SLOP` 逻辑像素）仍然是"单击"，不能把推荐框一起
                            // 带走 —— 否则 `Up` 时 `hover` 已是 `None`，单击会静默退化
                            // 成「取消」，"单击选中光标下那个窗口"这条几乎不可能成功。
                            // 真机证据见本文件顶部与 `temp/patch_click_select.py`。
                            if is_drag(r) && self.hover.take().is_some() {
                                log::info!(
                                    "[diag] 真拖拽（{}×{} ≥ {}）撤掉推荐框",
                                    r.w.round(),
                                    r.h.round(),
                                    CLICK_SLOP
                                );
                            }
                            ctx.mark_dirty_all();
                            true
                        }
                        // 没按下左键就没有锚点（`anchor` 只在 Down 里置位、确认/取消里清空）。
                        // 只有推荐框**真的变了**才重绘：移动事件可以到几百 Hz，而整屏重绘
                        // 不便宜 —— 每次都标脏等于让"悬停"这个动作一直烧 CPU。
                        None => {
                            if hover_changed {
                                ctx.mark_dirty_all();
                            }
                            false
                        }
                    }
                }
                PointerKind::Up if pe.button == MouseButton::Left => {
                    // 拖拽有位移 → 确认；纯单击 → 看有没有推荐框：
                    // 有就**直接选中光标下那个窗口**（"单击自动选择窗口边界"），没有才取消
                    // （截图软件通行语义）。两条路各归各的，互不干扰。
                    // 手势归 `ExitPolicy::REGION` 管（`core::exit_policy`）。
                    if ExitPolicy::REGION.confirm && self.has_selection() {
                        self.confirm(ctx);
                    } else if ExitPolicy::REGION.confirm && self.hover.is_some() {
                        self.sel = self.hover;
                        self.confirm(ctx);
                    } else {
                        self.cancel(ctx);
                    }
                    true
                }
                PointerKind::Down if pe.button == MouseButton::Right => {
                    if ExitPolicy::REGION.right_click {
                        self.cancel(ctx);
                    }
                    true
                }
                _ => false,
            },
            Event::Key(ke) if ke.pressed => match ke.key {
                Key::Escape => {
                    // 留一条日志：Esc "没反应"时据此区分「键没送到本窗（前台焦点）」
                    // 与「送到了但策略/逻辑没接」，不必再靠猜。
                    log::info!("区域选择窗收到 Esc，escape={}", ExitPolicy::REGION.escape);
                    if ExitPolicy::REGION.escape {
                        self.cancel(ctx);
                    }
                    true
                }
                Key::Enter => {
                    if !ExitPolicy::REGION.confirm {
                        return false;
                    }
                    // 无选区 = 全屏
                    if !self.has_selection() {
                        self.sel = Some(win);
                    }
                    self.confirm(ctx);
                    true
                }
                Key::Left | Key::Right | Key::Up | Key::Down => {
                    // 1 物理像素（Shift = 10）——乘/除 dpi 都在 WorldMap 里。
                    let step = if ke.shift { 10.0 } else { 1.0 };
                    let logical = self.map.len_to_window(step);
                    let (dx, dy) = match ke.key {
                        Key::Left => (-logical, 0.0),
                        Key::Right => (logical, 0.0),
                        Key::Up => (0.0, -logical),
                        _ => (0.0, logical),
                    };
                    self.nudge(dx, dy);
                    ctx.mark_dirty_all();
                    true
                }
                _ => false,
            },
            _ => false,
        }
    }
}

/// 打开区域选择窗（冻结帧已在 Runtime 中）。
pub fn open(ctx: &mut EventCtx, rt: &Rc<RefCell<Runtime>>) {
    let Some(frame) = rt.borrow().snap_frame_bitmap() else {
        return;
    };
    let vs = rt.borrow().screen;
    let map = WorldMap::new(vs);
    let (lw, lh) = map.logical_size();
    let img = match WImage::from_rgba(frame.w, frame.h, &frame.rgba) {
        Ok(i) => i,
        Err(_) => return,
    };
    // ★ 先把上一轮的放大镜收掉：它是一块独立置顶窗，不随本窗的生死走。上一轮万一漏了
    // 隐藏（比如进程被强杀之前那次框选），这一次不能继承一块挂在屏上的孤儿面板。
    rt.borrow_mut().region_magnifier.hide();
    let mut widget = SnapRegionCanvas::new(rt.clone(), map, img, frame);
    // ★ 不动鼠标也要立刻看到推荐框与放大镜：拿一次当前光标位置先跑一轮。否则"打开截图
    // → 什么都不动"时屏上一片空白，得先晃一下鼠标才知道有这两个东西。
    let (cx, cy) = crate::platform::display::cursor_pos();
    let (lx, ly) = map.to_window(cx as f32, cy as f32);
    widget.track(Point::new(lx as i32, ly as i32));
    let rt_close = rt.clone();
    // 区域窗自己的一次性前台激活门（见下方 `on_interval`）：只排一次，
    // 且必须等窗口真的建好、显示出来之后才触发。
    let activate_once = Rc::new(Cell::new(false));
    let activate_once_cb = activate_once.clone();
    ctx.open_window(
        Window::new(REGION_TITLE, lw, lh)
            .single("snap_region")
            .owned(true)
            // ★ OS 层前台焦点靠本窗自己的 30ms 周期回调排一次延后激活：
            // ① `ctx.open_window` 只入队，平台在事件分发返回后才建窗；通道回调里的
            //    `ctx.defer_blocking` 反而比 `push_callback_window` 先跑，照样扑空。
            // ② `WM_TIMER` 分发期间 `state_from(hwnd)` 正借着 `&mut WindowState`，
            //    不能在其中直接 `SetForegroundWindow`（会同步派发 `WM_ACTIVATE`
            //    重入窗口过程，见 windui 铁律 6）；排进 `defer_blocking` 后由
            //    `WM_PAINT` 末端的 `apply_frame_effects` 在借用外执行。
            .on_interval(Duration::from_millis(30), move |ctx| {
                if activate_once_cb.replace(true) {
                    return;
                }
                ctx.defer_blocking(|| {
                    let focused = crate::platform::win_util::activate_window_by_title(REGION_TITLE);
                    log::info!(
                        "区域选择窗前台激活：{}",
                        if focused {
                            "成功"
                        } else {
                            "失败（Esc / Enter / 方向键可能送不到）"
                        }
                    );
                });
            })
            // ★ 无边框 + 不可缩放：配合 windui 补丁 022-a，外圈 8 逻辑像素不再是缩放热区
            // （否则最边上那圈点不出选区起手）。
            .frameless(true)
            .resizable(false)
            // ★ 位置用**物理像素**（`Window::position` 的坐标系），尺寸用**逻辑 dp**
            // （`Window::new` 的坐标系）。旧实现没设位置 → CW_USEDEFAULT，多屏必错位。
            .position(vs.x, vs.y)
            .bg(color((16, 20, 24), 255))
            .on_close_request(move |_ctx| {
                // 关窗（X / Alt+F4）= 取消，与 Esc / 右键同一出口
                rt_close.borrow_mut().snap_cancel();
                true
            })
            // ★ `focusable(true)` + `autofocus_take`（用户真机报"方向键、Enter
            // 根本没用"，第一版只加了 autofocus_take 仍无效——二查 windui 源码才挖到
            // 全链路）：键盘事件 `dispatch_key` **只投给持有控件焦点的节点**，而焦点
            // 只会落在**焦点环**（`focusable_order`）里的节点上——普通画布控件默认
            // `focusable() == false`，不进环，`autofocus_take` 压根不被看见。两行都要：
            // `focusable(true)` 进环，`autofocus_take` 开窗即夺焦点。这样 `on_event`
            // 里那一整段键盘处理（Esc / Enter / 方向键微调）才在真机上是活的。
            // OS 层焦点由上面的 `on_interval` 一次性延后激活负责（ALT 解前台锁 + 前置 + 复核）。
            .content(move || {
                Element::leaf()
                    .widget(widget)
                    .fill()
                    .focusable(true)
                    .autofocus_take()
            }),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::display::ScreenRect;
    use windui::render::{DibTarget, RenderTarget};
    use windui::text::DWriteEngine;

    /// 探针画布尺寸（比真机屏幕小，判据与尺寸无关）。
    const PW: u32 = 400;
    const PH: u32 = 300;

    /// 探针用的选区（逻辑像素；dpi=1 时也就是帧像素）。
    const SEL: LRect = LRect {
        x: 60.0,
        y: 50.0,
        w: 200.0,
        h: 150.0,
    };

    /// 把区域窗**离屏渲成一张不透明画面**（纯白冻结帧 + 预乘标注层）。
    ///
    /// 为什么要这么测：这三条判据（整屏压暗 / 尺寸在右下角 / 没有红框与提示条）都只能
    /// 用像素说话——几何上"画了哪些矩形"看不出来，而**多画**一块（比如那条提示条）
    /// 恰恰是用户会立刻看到的东西。
    fn render(sel: Option<LRect>) -> Vec<u8> {
        render_with(sel, None)
    }

    /// 同上，但可以指定"智能窗口检测的推荐框"。
    fn render_with(sel: Option<LRect>, hover: Option<LRect>) -> Vec<u8> {
        render_in(sel, hover, None)
    }

    /// 同上，但挂起一个**普通截图**框选会话（`pending_mode = Shot`）——左下角快捷键
    /// 提示的判据全靠它（paint 从 `rt.snap.pending_mode()` 现查模式）。
    ///
    /// ★ 用**中灰**（128）冻结帧而不是纯白：提示隐藏时的判据要看"提示区还在不在亮字"，
    /// 白底帧的选区内部保持原亮度（=255），与亮字（~243）分不开；灰底帧选区内 128、
    /// 遮罩后 ~78，亮字一出现就 ≥210，三态（字 / 无字+选区 / 无字+遮罩）都分得清。
    fn render_shot(sel: Option<LRect>) -> Vec<u8> {
        render_in_on(sel, None, crate::runtime::snap::SnapMode::Shot, 128)
    }

    /// `render_shot` 的带推荐框变体。
    fn render_shot_with(sel: Option<LRect>, hover: Option<LRect>) -> Vec<u8> {
        render_in_on(sel, hover, crate::runtime::snap::SnapMode::Shot, 128)
    }

    fn render_in(
        sel: Option<LRect>,
        hover: Option<LRect>,
        mode: Option<crate::runtime::snap::SnapMode>,
    ) -> Vec<u8> {
        render_in_on_color(sel, hover, mode, 255)
    }

    fn render_in_on(
        sel: Option<LRect>,
        hover: Option<LRect>,
        mode: crate::runtime::snap::SnapMode,
        bg: u8,
    ) -> Vec<u8> {
        render_in_on_color(sel, hover, Some(mode), bg)
    }

    fn render_in_on_color(
        sel: Option<LRect>,
        hover: Option<LRect>,
        mode: Option<crate::runtime::snap::SnapMode>,
        bg: u8,
    ) -> Vec<u8> {
        let rt = Rc::new(RefCell::new(Runtime::new(
            crate::core::config::Config::default(),
        )));
        // 冻结帧：整张纯色（压暗与选区对比一眼可辨；纯白给老判据，中灰给提示判据）。
        // ★ alpha 必须是 255：`vec![bg; n*4]` 会把 α 一并填成 bg——半透明冻结帧在
        // 探针合成时透出白底，"选区内部保持原亮度"的判据全是错的（逮过一次：灰帧
        // α=128 → 选区内实测 191 而不是 128）。
        let mut white = vec![bg; (PW * PH * 4) as usize];
        for px in white.chunks_exact_mut(4) {
            px[3] = 255;
        }
        let img = WImage::from_rgba(PW, PH, &white).expect("纯色冻结帧");
        let frame = Rc::new(RgbaBitmap::new(PW, PH, white).expect("同一张纯色位图"));
        if let Some(mode) = mode {
            // 挂起框选会话：paint 里 `pending_mode()` 由此非空（begin 的帧就是上面
            // 这张，内容无所谓——提示不读像素）。
            rt.borrow_mut().snap.begin(mode, frame.clone());
        }
        let map = WorldMap::with_dpi(
            ScreenRect {
                x: 0,
                y: 0,
                w: PW as i32,
                h: PH as i32,
            },
            1.0,
        );
        let c = SnapRegionCanvas {
            rt,
            map,
            img,
            frame,
            anchor: None,
            sel,
            hover,
            probe_pos: None,
            probe_at: None,
        };

        let mut ann = vec![0_u8; (PW * PH * 4) as usize];
        let mut engine = DWriteEngine::new();
        {
            let mut target = DibTarget::new(&mut ann, PW, PH);
            let mut canvas = target.make_canvas(&mut engine, 1.0);
            Widget::paint(
                &c,
                Rect::new(0, 0, PW as i32, PH as i32),
                Rect::new(0, 0, PW as i32, PH as i32),
                false,
                true,
                &mut *canvas,
                &Style::default(),
            );
        }

        // 预乘 → 不透明白底（与 `UpdateLayeredWindow` 同义）。
        let mut frame = vec![255_u8; (PW * PH * 4) as usize];
        for (d, s) in frame.chunks_exact_mut(4).zip(ann.chunks_exact(4)) {
            let a = s[3] as f32 / 255.0;
            let inv = 1.0 - a;
            d[0] = (s[0] as f32 + d[0] as f32 * inv).round() as u8;
            d[1] = (s[1] as f32 + d[1] as f32 * inv).round() as u8;
            d[2] = (s[2] as f32 + d[2] as f32 * inv).round() as u8;
            d[3] = 255;
        }
        frame
    }

    fn px(buf: &[u8], x: u32, y: u32) -> (u8, u8, u8) {
        let i = ((y * PW + x) * 4) as usize;
        (buf[i], buf[i + 1], buf[i + 2])
    }

    fn lum(p: (u8, u8, u8)) -> u32 {
        (p.0 as u32 * 299 + p.1 as u32 * 587 + p.2 as u32 * 114) / 1000
    }

    /// 屏幕矩形里的最暗像素亮度。
    fn darkest_in(buf: &[u8], x0: i32, y0: i32, x1: i32, y1: i32) -> u32 {
        let mut m = 255;
        for y in y0.max(0)..y1.min(PH as i32) {
            for x in x0.max(0)..x1.min(PW as i32) {
                m = m.min(lum(px(buf, x as u32, y as u32)));
            }
        }
        m
    }

    /// ★ 用户口径 3：**一进来就整屏压暗**（旧实现只在有选区时压暗，刚进截图态与平时一样）。
    #[test]
    fn entering_the_region_state_dims_the_whole_screen() {
        let f = render(None);
        // 四个角 + 中心：全都该被压暗（纯白 255 → 压暗后约 155）。
        for (x, y) in [
            (2, 2),
            (PW - 3, 2),
            (2, PH - 3),
            (PW - 3, PH - 3),
            (PW / 2, PH / 2),
        ] {
            let l = lum(px(&f, x, y));
            assert!(
                (120..=190).contains(&l),
                "未框选时整屏应压暗：({x},{y}) 亮度 {l}（纯白=255，说明没压暗）"
            );
        }
    }

    /// ★ 用户口径 3 的另一半：框选之后**选区保持原亮度、选区外压暗**。
    #[test]
    fn selection_stays_bright_while_outside_is_dimmed() {
        let f = render(Some(SEL));
        let inside = lum(px(&f, 160, 120));
        let outside = lum(px(&f, 20, 20));
        assert_eq!(inside, 255, "选区内部必须保持原亮度（截图内容不能被压暗）");
        assert!(
            (120..=190).contains(&outside),
            "选区之外应压暗，实际亮度 {outside}"
        );
    }

    /// ★ 用户口径 6：截图界面上**不得再有红橙边框**（旧选区边界与放大镜都是 224,92,58）。
    #[test]
    fn no_red_orange_border_anywhere() {
        for sel in [None, Some(SEL)] {
            let f = render(sel);
            let (mut red, mut sample) = (0_u32, (0_u8, 0_u8, 0_u8));
            for y in 0..PH {
                for x in 0..PW {
                    let p = px(&f, x, y);
                    // 旧红橙 (224,92,58)：红通道高、绿蓝明显低。
                    if p.0 >= 180 && p.1 <= 140 && p.2 <= 120 {
                        red += 1;
                        sample = p;
                    }
                }
            }
            assert_eq!(
                red, 0,
                "不该再出现红橙色边框像素（sel={sel:?}），实测 {red} 个，例如 {sample:?}"
            );
        }
    }

    /// ★ 口径二修：左下角快捷键**清单面板**只在普通截图档出现，且"无框选 /
    /// 选区不侵入 → 面板可见；选区或推荐框侵入面板区 → 该帧不画"。
    ///
    /// 旧判据（"选区之外没有任何深色文字块"）钉的是被砍掉的居中提示条；本测试按新
    /// 口径钉五态。探针帧是中灰（128），压暗后 ~77：面板深底几乎不抬亮度，亮字
    /// （键列 ~243）必然拉出高亮度——判据取"面板区最亮像素 ≥ 210（有面板）/
    /// ≤ 190（无面板，只剩压暗灰底或选区内部原亮度 128）"。
    #[test]
    fn shot_hint_shows_only_in_shot_mode_and_hides_on_overlap() {
        let hint_probe = |f: &Vec<u8>| {
            // 左下角清单面板区（15px 字号、6 行面板 ≈ 170px 高、宽 ~260px：MARGIN=14 +
            // PAD=8 + 6×(字高20+4)，宽 = 16+键列+12+说明列）。★ 采样窗要罩住整块面板，
            // 同时避开"选区右下角尺寸标签"的落点（见 ③ 的选区怎么摆）。
            let mut max = 0_u32;
            for y in (PH - 185)..(PH - 4) {
                for x in 8..300 {
                    max = max.max(lum(px(f, x, y)));
                }
            }
            max
        };

        // ① 非 Shot 档（夹具 pending_mode = None，等价 GIF / 长截图的框选）：不画。
        let f = render(None);
        assert!(
            hint_probe(&f) <= 190,
            "非截图档不该有左下角面板，实测最亮 {}",
            hint_probe(&f)
        );

        // ② Shot 档、无选区：面板（亮字）可见。
        let f = render_shot(None);
        assert!(
            hint_probe(&f) >= 210,
            "截图档左下角应有快捷键清单面板，实测最亮 {}",
            hint_probe(&f)
        );

        // ③ Shot 档、选区侵入面板区：整块面板让位（不画）。
        // ★ 选区罩住整个采样窗（0,PH-200 起 400×200）：内部保持原亮度 128（<190 ✓）；
        // 它的右下角尺寸标签贴 (400, 300) 落在采样窗 x 范围（≤300）之外——标签也是
        // 白字，混进采样窗会误报"面板还在"。
        let overlap = LRect {
            x: 0.0,
            y: (PH - 200) as f32,
            w: 400.0,
            h: 200.0,
        };
        let f = render_shot(Some(overlap));
        assert!(
            hint_probe(&f) <= 190,
            "选区侵入面板区时面板应隐藏，实测最亮 {}",
            hint_probe(&f)
        );
        // ④ Shot 档、推荐框（悬停）侵入面板区：同样让位。
        let f = render_shot_with(None, Some(overlap));
        assert!(
            hint_probe(&f) <= 190,
            "推荐框侵入面板区时面板应隐藏，实测最亮 {}",
            hint_probe(&f)
        );

        // ⑤ Shot 档、选区在别处（右上角）：面板照常可见。
        // ★ 选区底边要贴面板顶（py0≈126）之上——面板比首版高，h=120 会擦到它触发让位。
        let away = LRect {
            x: (PW - 210) as f32,
            y: 20.0,
            w: 190.0,
            h: 80.0,
        };
        let f = render_shot(Some(away));
        assert!(
            hint_probe(&f) >= 210,
            "选区不侵入时面板应照常显示，实测最亮 {}",
            hint_probe(&f)
        );
    }

    /// 旧口径的残留钉子：**默认（无挂起模式）**渲染时，选区之外不得有深色文字块——
    /// GIF / 长截图 / 选区录屏的框选至今仍无任何提示（居中提示条被砍的判据保留在这
    /// 些档位上）。
    #[test]
    fn no_hint_bar_outside_the_selection_without_shot_mode() {
        let f = render(Some(SEL));
        let (x0, y0) = (SEL.x as i32, SEL.y as i32);
        let (x1, y1) = (x0 + SEL.w as i32, y0 + SEL.h as i32);
        // 上/下/左/右四条暗化带：最暗像素也只能是压暗亮度（~155），远亮于深色提示条（~60）。
        for (name, rect) in [
            ("上", (0, 0, PW as i32, y0)),
            ("下", (0, y1, PW as i32, PH as i32)),
            ("左", (0, y0, x0, y1)),
            ("右", (x1, y0, PW as i32, y1)),
        ] {
            let d = darkest_in(&f, rect.0, rect.1, rect.2, rect.3);
            assert!(
                d >= 120,
                "选区{name}侧不该有深色提示条/文字块，实测最暗亮度 {d}"
            );
        }
    }

    /// ★ 修复：按下左键期间的**鼠标抖动**不能被当成拖拽。
    ///
    /// 判据是纯数据的（不构造 `EventCtx`）：`up` 分支"这是单击还是拖拽"用的
    /// [`is_drag`]，与拖拽分支"要不要撤推荐框"用的是同一个函数。只要它把
    /// 抖动判成拖拽，单击选中窗口就会在真机上退化成"取消"。
    #[test]
    fn jitter_below_click_slop_is_not_a_drag() {
        // 0×0（完全没动）与 2×2（抖动）都还是单击
        for (w, h) in [(0.0, 0.0), (1.0, 1.0), (2.9, 2.9), (2.9, 100.0)] {
            assert!(
                !is_drag(LRect {
                    x: 0.0,
                    y: 0.0,
                    w,
                    h
                }),
                "{w}×{h} 不该算拖拽（阈值 {CLICK_SLOP}）"
            );
        }
        // 够到阈值就算真拖拽
        for (w, h) in [(3.0, 3.0), (40.0, 20.0)] {
            assert!(
                is_drag(LRect {
                    x: 0.0,
                    y: 0.0,
                    w,
                    h
                }),
                "{w}×{h} 应算拖拽"
            );
        }
    }

    /// `has_selection` 与 `is_drag` 必须**同源**：两者阈值一旦分叉，
    /// 就会出现"拖到 2.99 时既不算选区、又把推荐框撤了"这种两头落空的状态。
    #[test]
    fn has_selection_agrees_with_is_drag() {
        let mk = |sel: Option<LRect>| SnapRegionCanvas {
            rt: Rc::new(RefCell::new(Runtime::new(
                crate::core::config::Config::default(),
            ))),
            map: WorldMap::with_dpi(
                ScreenRect {
                    x: 0,
                    y: 0,
                    w: 100,
                    h: 100,
                },
                1.0,
            ),
            img: WImage::from_rgba(100, 100, &vec![255u8; 100 * 100 * 4]).expect("白底"),
            frame: Rc::new(
                RgbaBitmap::new(100, 100, vec![255u8; 100 * 100 * 4]).expect("白底位图"),
            ),
            anchor: None,
            sel,
            hover: None,
            probe_pos: None,
            probe_at: None,
        };
        for (w, h) in [(0.0, 0.0), (2.9, 2.9), (3.0, 3.0), (50.0, 10.0)] {
            let r = LRect {
                x: 0.0,
                y: 0.0,
                w,
                h,
            };
            assert_eq!(
                mk(Some(r)).has_selection(),
                is_drag(r),
                "{w}×{h} 两处判据分叉了"
            );
        }
        assert!(!mk(None).has_selection(), "没有选区时不算有选区");
    }

    /// ★ 需求 2：悬停在某个窗口上时，要在**压暗之上**画一圈"推荐框"。
    ///
    /// ★ 口径改写：推荐框**只有 2px 蓝边、框内不加任何颜色**。三条判据一起钉：
    /// ① 框内保持原亮度且**中性**（不偏蓝）——此前那层半透明主色填充已删；
    /// ② 框外仍是中性压暗；③ 边框那一圈是主色蓝。
    ///
    /// 判据取"颜色偏向 + 亮度"两条：蓝色只看 B−R，压暗/原色都是中性的（三通道接近），
    /// 所以偏蓝只可能来自边框。
    #[test]
    fn hovering_a_window_paints_only_a_blue_border_without_tinting_the_inside() {
        let f = render_with(None, Some(SEL));
        let inside = px(&f, 160, 120); // 推荐框内部（离 2px 边框足够远）
        let outside = px(&f, 20, 20); // 框外（仍是整屏压暗）
        let on_border = px(&f, 60, 60); // 推荐框左边框（SEL.x=60, y=50，取 x=60 处）
        assert!(
            (inside.2 as i32 - inside.0 as i32).abs() <= 6,
            "推荐框内不该有任何染色（用户口径），实测 {inside:?}"
        );
        assert!(
            (outside.2 as i32 - outside.0 as i32).abs() <= 6,
            "推荐框之外只该是中性的压暗，实测 {outside:?}"
        );
        assert!(
            lum(inside) > lum(outside) + 40,
            "推荐框内部要保持原亮度，不被压暗遮住：内 {inside:?} 外 {outside:?}"
        );
        assert!(
            on_border.2 as i32 - on_border.0 as i32 >= 40,
            "推荐框边框仍应是主色蓝，实测 {on_border:?}"
        );
    }

    /// 推荐框只在**还没有选区**时出现：已经框好了再叠一个"建议框"，只会让人分不清哪个算数。
    #[test]
    fn a_confirmed_selection_suppresses_the_recommendation() {
        // 选区在左上、推荐框在右下，两者互不重叠 —— 这样"推荐框没画"不会被选区的画法掩盖。
        let sel = LRect {
            x: 20.0,
            y: 20.0,
            w: 80.0,
            h: 60.0,
        };
        let hover = LRect {
            x: 220.0,
            y: 180.0,
            w: 120.0,
            h: 90.0,
        };
        let f = render_with(Some(sel), Some(hover));
        let probe = px(&f, 280, 220); // 推荐框正中，且在选区之外
        assert!(
            (probe.2 as i32 - probe.0 as i32).abs() <= 6,
            "已有选区时不该再画推荐框（该点只应是中性压暗），实测 {probe:?}"
        );
    }

    /// ★ 用户口径 4：尺寸标签在选区**右下角**（左上角必须干净）。
    #[test]
    fn size_badge_sits_at_the_bottom_right_of_the_selection() {
        let f = render(Some(SEL));
        let (x0, y0) = (SEL.x as i32, SEL.y as i32);
        let (x1, y1) = (x0 + SEL.w as i32, y0 + SEL.h as i32);
        let corner = darkest_in(&f, x1 - 90, y1 - 34, x1, y1);
        // 采样框避开左边/上边那 1px 边界线（边界是蓝色亮线，不是标签）。
        let top_left = darkest_in(&f, x0 + 3, y0 + 3, x0 + 90, y0 + 34);
        assert!(
            corner <= 90,
            "选区右下角应有深色尺寸标签（含白字），实测最暗亮度 {corner}"
        );
        assert_eq!(
            top_left, 255,
            "选区左上角不该有任何标签，实测最暗 {top_left}"
        );
    }

    /// 不按 Shift 时必须与旧实现**逐值一致**（含反向拖拽与出界钳制）—— 这是纯回归保护：
    /// 正方形约束是新加的一条路，不能顺手把老路改了。
    #[test]
    fn free_drag_is_not_constrained() {
        let a = Point::new(500, 500);
        let fwd = norm_rect(a, Point::new(700, 580), 1920, 1080, false);
        assert_eq!((fwd.x, fwd.y, fwd.w, fwd.h), (500.0, 500.0, 200.0, 80.0));

        // 反向拖拽（往左上）同样成立。
        let rev = norm_rect(a, Point::new(300, 420), 1920, 1080, false);
        assert_eq!((rev.x, rev.y, rev.w, rev.h), (300.0, 420.0, 200.0, 80.0));

        // 光标出界（拖到窗口外）时钳到窗口大小，与旧的"两端各 clamp 一次"等价。
        let clamped = norm_rect(
            Point::new(1900, 1000),
            Point::new(2000, 1200),
            1920,
            1080,
            false,
        );
        assert_eq!(
            (clamped.x, clamped.y, clamped.w, clamped.h),
            (1900.0, 1000.0, 20.0, 80.0)
        );
    }

    /// ★ Shift：正方形，边长取两轴里**较长**的一边，方向跟随光标相对锚点的正负号。
    #[test]
    fn shift_keeps_the_selection_square_in_the_drag_direction() {
        let a = Point::new(500, 500);

        // 往右下拖 200×80 → 取 200，框在锚点右下方。
        let r = norm_rect(a, Point::new(700, 580), 1920, 1080, true);
        assert_eq!((r.x, r.y, r.w, r.h), (500.0, 500.0, 200.0, 200.0));

        // 往左上拖 80×300 → 取 300，框在锚点**左上方**（方向跟随光标，不硬吸到某个象限）。
        let r = norm_rect(a, Point::new(420, 200), 1920, 1080, true);
        assert_eq!((r.x, r.y, r.w, r.h), (200.0, 200.0, 300.0, 300.0));

        // 混合方向：右 + 上。
        let r = norm_rect(a, Point::new(700, 200), 1920, 1080, true);
        assert_eq!((r.x, r.y, r.w, r.h), (500.0, 200.0, 300.0, 300.0));

        // 某一轴恰好不动（横向 0 位移）时仍要给正方形，而不是一条线。
        let r = norm_rect(a, Point::new(500, 700), 1920, 1080, true);
        assert_eq!(r.w, r.h, "单轴位移也必须出正方形，实测 {}×{}", r.w, r.h);
    }

    /// ★ 被窗口边界挡住时**仍是正方形** —— 这条钉的是"先夹再变方"那个经典错法：
    /// 各边独立 clamp 会把正方形削成矩形。
    #[test]
    fn shift_square_stays_square_when_clamped_by_the_window_edge() {
        // 贴着右下角，横向只剩 20、纵向还剩 80：边长必须取 20（两方向的较小者）。
        let r = norm_rect(
            Point::new(1900, 1000),
            Point::new(1919, 1079),
            1920,
            1080,
            true,
        );
        assert_eq!((r.x, r.y, r.w, r.h), (1900.0, 1000.0, 20.0, 20.0));
        assert_eq!(r.w, r.h, "被钳过之后仍必须是正方形");

        // 贴着左上角反向拖。
        let r = norm_rect(Point::new(10, 10), Point::new(0, 0), 1920, 1080, true);
        assert_eq!((r.x, r.y, r.w, r.h), (0.0, 0.0, 10.0, 10.0));
        assert_eq!(r.w, r.h);
    }

    /// 同一个锚点同一个光标：按不按 Shift 得到的框**共用同一个角**（边长那一侧才变）。
    ///
    /// 这是"拖到一半按下/松开 Shift 立刻生效"的几何前提 —— 若两条路各自换了原点，
    /// 中途切换会让框突然跳位。
    #[test]
    fn shift_and_free_share_the_same_anchor_corner() {
        let a = Point::new(500, 500);
        let b = Point::new(700, 580);
        let free = norm_rect(a, b, 1920, 1080, false);
        let sq = norm_rect(a, b, 1920, 1080, true);
        assert_eq!((free.x, free.y), (sq.x, sq.y), "两条路的锚点角必须相同");
        assert!(sq.h > free.h, "正方形应在短轴上补到与长轴等长");
        assert_eq!(sq.w, free.w, "长轴那一侧不变");
    }
}
