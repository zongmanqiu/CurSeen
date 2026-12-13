use crate::core::geometry::Rect as LRect;
use crate::core::image::RgbaBitmap;
use crate::platform::display::ScreenRect;
use crate::runtime::Runtime;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use windui::core::Widget;
use windui::event::{Event, MouseButton, PointerKind};
use windui::geometry::{Point, Rect};
use windui::prelude::*;
use windui::render::image::Image as WImage;

// 兄弟子模块同属 pin 命名空间，glob 互引（未用不告警）。
use super::geom::*;
use super::menu::*;
use super::save::*;
use super::window::*;
use super::*;

use windui::event::PointerEvent;

/// 一张 2×2 的白图 + 出厂配置的运行期（贴图手势不读运行时状态，够用）。
///
/// 返回 `PinWidget`（对 `Rc<RefCell<PinCanvas>>` 的封装）：贴图窗现在以它为 widget，
/// 右键菜单拦截就发生在这层（`Rc` 让 `defer_blocking` 任务能访问画布）。事件测试都
/// 用 `PinWidget::on_event` 走真实路径。
fn canvas() -> PinWidget {
    let cfg = crate::core::config::Config::default();
    let rt = Rc::new(std::cell::RefCell::new(Runtime::new(cfg)));
    let bmp = RgbaBitmap::new(2, 2, vec![255_u8; 2 * 2 * 4]).expect("2×2 位图");
    let img = WImage::from_rgba(2, 2, &bmp.rgba).expect("2×2 位图");
    PinWidget(Rc::new(RefCell::new(PinCanvas {
        rt,
        seq: 1,
        bitmap: Rc::new(bmp),
        img,
        dpi: 1.0,
        pct: Cell::new(100),
        wheel: Cell::new(0),
        hwnd: Cell::new(0),
        corner: Cell::new(false),
        drag: Cell::new(None),
        hover: Cell::new(false),
        target_size: Cell::new(None),
        alpha_pct: Cell::new(100),
        pick: Cell::new(false),
        pick_at: Cell::new(None),
        pick_copied: Cell::new(false),
    })))
}

fn ev(kind: PointerKind, button: MouseButton) -> Event {
    Event::Pointer(PointerEvent::single(kind, Point::new(1, 1), button))
}

#[test]
fn image_rect_converts_physical_frame_to_logical_dp_at_high_dpi() {
    let w = canvas();
    w.0.borrow_mut().dpi = 2.0;
    let img = w.0.borrow().image_rect(Rect::new(0, 0, 8, 8));
    // 8dp 窗口 = 16 物理像素；四周各 2 物理像素描边 = 上下各 1dp，
    // 图片区应为 6×6dp，而不是错误地按 2dp 描边扣成 4×4。
    assert_eq!((img.x, img.y, img.w, img.h), (1, 1, 6, 6));
}

/// ★ 取色映射：窗口逻辑坐标 → 图片像素必须逐值正确（居中 fit 的偏移要吃掉）。
/// "看到哪、取到哪"全押在这条上。
#[test]
fn image_pixel_at_maps_through_the_fitted_rect() {
    // 4×4 位图显示成 8×8 矩形（放大 2 倍），矩形左上角在 (10, 20)。
    let img = Rect::new(10, 20, 8, 8);
    assert_eq!(image_pixel_at(4, 4, img, (10.0, 20.0)), Some((0, 0)));
    assert_eq!(image_pixel_at(4, 4, img, (11.9, 21.9)), Some((0, 0)));
    assert_eq!(image_pixel_at(4, 4, img, (12.0, 20.0)), Some((1, 0)));
    assert_eq!(image_pixel_at(4, 4, img, (17.9, 27.9)), Some((3, 3)));
    // 越界：左/上一侧、右/下侧、远端都不许返回像素。
    assert_eq!(image_pixel_at(4, 4, img, (9.9, 20.0)), None);
    assert_eq!(image_pixel_at(4, 4, img, (10.0, 19.9)), None);
    assert_eq!(image_pixel_at(4, 4, img, (18.0, 20.0)), None);
    assert_eq!(image_pixel_at(4, 4, img, (10.0, 28.0)), None);
    // 退化：空位图 / 空矩形恒 None。
    assert_eq!(image_pixel_at(0, 0, img, (10.0, 20.0)), None);
    assert_eq!(
        image_pixel_at(4, 4, Rect::new(0, 0, 0, 0), (0.0, 0.0)),
        None
    );
}

/// 取样：越界拒收；RGB 三通道逐值对上（BGRA 内存序别拿反）。
#[test]
fn sample_rgb_reads_the_right_channels_and_rejects_out_of_range() {
    // 2×2：像素 (x,y) 的 RGB = (x*10+y, 200+x, 100+y)，A=255。
    let mut rgba = Vec::new();
    for y in 0..2u8 {
        for x in 0..2u8 {
            rgba.extend_from_slice(&[x * 10 + y, 200 + x, 100 + y, 255]);
        }
    }
    let bmp = RgbaBitmap::new(2, 2, rgba).expect("2×2 位图");
    assert_eq!(sample_rgb(&bmp, (0, 0)), Some([0, 200, 100]));
    assert_eq!(sample_rgb(&bmp, (1, 0)), Some([10, 201, 100]));
    assert_eq!(sample_rgb(&bmp, (0, 1)), Some([1, 200, 101]));
    assert_eq!(sample_rgb(&bmp, (1, 1)), Some([11, 201, 101]));
    assert_eq!(sample_rgb(&bmp, (2, 0)), None, "越界必须拒收");
    assert_eq!(sample_rgb(&bmp, (0, 2)), None);
}

/// 徽标分行文本：HEX/RGB/HSL 三行、带名字（用户口径），复制过时首行加
/// 「已复制 · 」前缀。
#[test]
fn pick_lines_formats_the_three_named_color_systems() {
    assert_eq!(
        pick_lines([0x0A, 0x14, 0x1E], false),
        vec!["HEX: #0A141E", "RGB: 10,20,30", "HSL: 210°,50%,8%"]
    );
    assert_eq!(
        pick_lines([255, 255, 255], false),
        vec!["HEX: #FFFFFF", "RGB: 255,255,255", "HSL: 0°,0%,100%"]
    );
    assert_eq!(
        pick_lines([12, 34, 56], true),
        vec![
            "已复制 · HEX: #0C2238",
            "RGB: 12,34,56",
            "HSL: 210°,65%,13%"
        ]
    );
}

/// RGB → HSL 换算逐值钉死：黑/白/灰（S=0）、纯红（0°）、纯绿（120°）、纯蓝（240°）
/// ——色相偏移、明度颠倒这类错在真机上肉眼难查。
#[test]
fn rgb_to_hsl_matches_the_reference_values() {
    assert_eq!(rgb_to_hsl([0, 0, 0]), (0, 0, 0));
    assert_eq!(rgb_to_hsl([255, 255, 255]), (0, 0, 100));
    assert_eq!(rgb_to_hsl([128, 128, 128]), (0, 0, 50));
    assert_eq!(rgb_to_hsl([255, 0, 0]), (0, 100, 50));
    assert_eq!(rgb_to_hsl([0, 255, 0]), (120, 100, 50));
    assert_eq!(rgb_to_hsl([0, 0, 255]), (240, 100, 50));
    // 环绕：纯品红 300°，不得跑成负数。
    assert_eq!(rgb_to_hsl([255, 0, 255]), (300, 100, 50));
}

/// ★ 截图来的贴图必须**落在截图时那一块**，尺寸一模一样（1:1，不缩放）。
///
/// 用户口径："pin 图时，位置应该是截图的位置，位置要一样的。" 这条把落点算成数字来钉：
/// 冻结帧坐标 (410, 260) 300×180 在虚拟桌面原点 (100, 50) 下 → 屏幕 (510, 310)。
#[test]
fn screenshot_pin_lands_exactly_on_the_captured_rect() {
    let screen = ScreenRect {
        x: 100,
        y: 50,
        w: 1920,
        h: 1080,
    };
    let region = LRect {
        x: 410.0,
        y: 260.0,
        w: 300.0,
        h: 180.0,
    };
    let (x, y, w, h) = pin_placement(300, 180, screen, Some(region));
    assert_eq!((x, y), (510, 310), "落点 = 虚拟桌面原点 + 选区原点");
    assert_eq!((w, h), (300, 180), "尺寸 1:1，不许被缩放");
}

/// ★ 窗口比图片大 `2 × FRAME`：两层描边画在图片**外面**（灰色的图 + 灰色的桌面也能分辨），
/// 而图片本身仍然 1:1 落在截图原位——用户要的"位置要一样的"针对的是图，不是窗口。
#[test]
fn pin_window_reserves_a_ring_around_the_image() {
    let screen = ScreenRect {
        x: 100,
        y: 50,
        w: 1920,
        h: 1080,
    };
    let region = LRect {
        x: 410.0,
        y: 260.0,
        w: 300.0,
        h: 180.0,
    };
    let image = pin_placement(300, 180, screen, Some(region));
    assert_eq!(image, (510, 310, 300, 180), "图片仍在截图原位、1:1");
    let win = frame_inflate(image);
    assert_eq!(win, (508, 308, 304, 184), "窗口四周各多 FRAME 像素用于描边");
    assert_eq!(
        (win.2 - image.2, win.3 - image.3),
        (2 * FRAME, 2 * FRAME),
        "多出来的宽度必须是 2×FRAME（两层各 1px，正好对上 stroke_ring 的 inset 0/1）"
    );
}

/// 整屏截图也要整屏贴回去——**不能被 90% 上限缩掉**（剪贴板那一档才缩）。
#[test]
fn full_screen_screenshot_is_not_shrunk() {
    let screen = ScreenRect {
        x: 0,
        y: 0,
        w: 1920,
        h: 1080,
    };
    let whole = LRect {
        x: 0.0,
        y: 0.0,
        w: 1920.0,
        h: 1080.0,
    };
    assert_eq!(
        pin_placement(1920, 1080, screen, Some(whole)),
        (0, 0, 1920, 1080),
        "整屏截图必须原样贴回（若套了 0.9 上限会变成 1728×972）"
    );
}

/// 副屏在主屏左侧（虚拟桌面负原点）时，原位贴图也要落在正确的负坐标上。
#[test]
fn origin_pin_handles_a_negative_virtual_desktop() {
    let screen = ScreenRect {
        x: -1920,
        y: 0,
        w: 3840,
        h: 1080,
    };
    let region = LRect {
        x: 100.0,
        y: 200.0,
        w: 640.0,
        h: 480.0,
    };
    let (x, y, w, h) = pin_placement(640, 480, screen, Some(region));
    assert_eq!((x, y, w, h), (-1820, 200, 640, 480));
}

/// ★ 没有原位（剪贴板图 / 剪贴板文字）→ **屏幕居中**；超屏的等比缩到 90% 以内。
#[test]
fn clipboard_pin_is_centered_and_capped() {
    let screen = ScreenRect {
        x: 0,
        y: 0,
        w: 1000,
        h: 800,
    };
    // 小图：不缩，居中
    let (x, y, w, h) = pin_placement(200, 100, screen, None);
    assert_eq!((w, h), (200, 100));
    assert_eq!((x, y), (400, 350), "居中：(1000-200)/2, (800-100)/2");
    // 大图：等比缩到 0.9 屏以内（1000×0.9 = 900 是长边上限）
    let (x, y, w, h) = pin_placement(2000, 1000, screen, None);
    assert_eq!((w, h), (900, 450));
    assert_eq!((x, y), (50, 175));
}

/// ★ 回归：**松开左键必须显式归还指针捕获**。
///
/// 用户报的症状是"贴了多张，但只有其中一张能拖动"。根因在 `on_event`：按下时
/// `ctx.capture()` 申请了捕获，松开时没还——而 windui 的捕获**不会**在 Up 自动解除
/// （只有 `ctx.release_capture()` / `WM_CAPTURECHANGED` 才解），于是那一个窗口从此
/// **永久**持有 OS 鼠标捕获，全屏的按下都被它收走：鼠标点在别的贴图上，事件也归它，
/// 结果只有它能被拖动。这条测试直接盯住"Up 有没有上报释放"。
#[test]
fn left_button_up_releases_pointer_capture() {
    let mut c = canvas();
    let down = windui::testing::run_with_ctx(|ctx| {
        let _ = c.on_event(ctx, &ev(PointerKind::Down, MouseButton::Left));
    });
    assert!(
        matches!(down.capture, Some(Some(_))),
        "按下必须申请捕获：拖到窗外也要继续收到移动，否则贴图拖一半就断"
    );
    let up = windui::testing::run_with_ctx(|ctx| {
        let _ = c.on_event(ctx, &ev(PointerKind::Up, MouseButton::Left));
    });
    assert_eq!(
        up.capture,
        Some(None),
        "松开左键必须显式归还指针捕获（漏了它 = 这个窗口永久霸占鼠标）"
    );
}

/// ★ 左键按下即**选中本窗**（用户口径：Esc 只关选中的那张、Ctrl+S 只另存那张）。
///
/// 选中态存在 `Runtime` 里（跨窗口唯一），所以这条断言读的是运行时的选中项——
/// 一旦哪天"点击不再写选中态"，Esc / Ctrl+S 就会指向上一张，甚至指向空气。
#[test]
fn left_down_selects_this_pin() {
    let mut c = canvas();
    assert_eq!(
        c.0.borrow().rt.borrow().selected_pin(),
        None,
        "初始没有选中项"
    );
    let _ = windui::testing::run_with_ctx(|ctx| {
        let _ = c.on_event(ctx, &ev(PointerKind::Down, MouseButton::Left));
    });
    assert_eq!(
        c.0.borrow().rt.borrow().selected_pin(),
        Some(1),
        "点过的贴图即选中项"
    );
    assert!(c.0.borrow().rt.borrow().pin_is_selected(1));
    assert!(
        !c.0.borrow().rt.borrow().pin_is_selected(2),
        "别的贴图不该被连坐"
    );
}

/// ★ 右键不再关窗，改弹操作菜单：**不请求关窗**、也不申请捕获（右键菜单的弹出延后到
/// `defer_blocking`，离屏单测没有真窗口 hwnd=0，跳过 `TrackPopupMenu`，只验"不关窗"）。
#[test]
fn right_click_opens_menu_without_closing_or_capture() {
    let mut c = canvas();
    let res = windui::testing::run_with_ctx(|ctx| {
        let _ = c.on_event(ctx, &ev(PointerKind::Down, MouseButton::Right));
    });
    assert!(!res.close, "右键现在弹操作菜单，不应直接关窗");
    assert_eq!(res.capture, None, "右键那条路不该动捕获");
}

/// 左键**双击**直接关窗，且同样不申请捕获。
#[test]
fn double_click_closes_without_taking_capture() {
    let mut c = canvas();
    let res = windui::testing::run_with_ctx(|ctx| {
        let mut pe = PointerEvent::single(PointerKind::Down, Point::new(1, 1), MouseButton::Left);
        pe.click_count = 2;
        let _ = c.on_event(ctx, &Event::Pointer(pe));
    });
    assert!(res.close, "双击应请求关窗");
    assert_eq!(res.capture, None, "关窗那条路不该动捕获");
}

// ── 描边像素验收（用户口径 3）──
//
// 几何上"画了哪些矩形"看不出来，而描边**几层、什么颜色**恰恰只能靠像素说话。
// 用一张**纯中灰**的图（模拟"图灰、背景也灰"这种最难分辨的场合），离屏渲出来数像素。

const PW: u32 = 40;
const PH: u32 = 30;
/// 探针图片的灰（`128,128,128`）——刻意选"和什么背景都容易糊在一起"的值。
const IMG_GRAY: (u8, u8, u8) = (128, 128, 128);

/// 离屏渲染贴图画布 → 不透明画面（预乘到白底，与平台 `UpdateLayeredWindow` 同义）。
///
/// `win_w`/`win_h`：离屏缓冲（= 真实窗口客户区）像素尺寸。`stale_w`/`stale_h`：windui
/// 传入 `paint` 的布局 `bounds`（缩放后 windui 不重排 → 它会停在旧尺寸，用来复现 bug）。
/// `target`：本窗命令尺寸（`on_wheel` 算好的逻辑窗口尺寸，bug 修复后 `paint` 的回退源）。
/// `pct` 注入缩放百分比（验证左上角百分比角标）。
fn render_pin_window(
    win_w: u32,
    win_h: u32,
    stale_w: i32,
    stale_h: i32,
    target: Option<(i32, i32)>,
    selected: bool,
    pct: u32,
) -> Vec<u8> {
    let rt = Rc::new(std::cell::RefCell::new(Runtime::new(
        crate::core::config::Config::default(),
    )));
    if selected {
        rt.borrow_mut().select_pin(1);
    }
    let mut rgba = vec![0_u8; (PW * PH * 4) as usize];
    for c in rgba.chunks_exact_mut(4) {
        c[0] = IMG_GRAY.0;
        c[1] = IMG_GRAY.1;
        c[2] = IMG_GRAY.2;
        c[3] = 255;
    }
    let bmp = RgbaBitmap::new(PW, PH, rgba).expect("灰位图");
    let img = WImage::from_rgba(PW, PH, &bmp.rgba).expect("灰图");
    let widget = PinWidget(Rc::new(RefCell::new(PinCanvas {
        rt,
        seq: 1,
        bitmap: Rc::new(bmp),
        img,
        dpi: 1.0,
        pct: Cell::new(pct),
        wheel: Cell::new(0),
        hwnd: Cell::new(0),
        corner: Cell::new(false),
        drag: Cell::new(None),
        hover: Cell::new(false),
        target_size: Cell::new(target),
        alpha_pct: Cell::new(100),
        pick: Cell::new(false),
        pick_at: Cell::new(None),
        pick_copied: Cell::new(false),
    })));

    use windui::render::{DibTarget, RenderTarget};
    use windui::text::DWriteEngine;
    let mut ann = vec![0_u8; (win_w * win_h * 4) as usize];
    let mut engine = DWriteEngine::new();
    {
        let mut target = DibTarget::new(&mut ann, win_w, win_h);
        let mut canvas = target.make_canvas(&mut engine, 1.0);
        Widget::paint(
            &widget,
            Rect::new(0, 0, stale_w, stale_h),
            Rect::new(0, 0, stale_w, stale_h),
            false,
            true,
            &mut *canvas,
            &Style::default(),
        );
    }
    let mut frame = vec![255_u8; (win_w * win_h * 4) as usize];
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

/// 默认离屏渲染：窗口 = 图片(40×30)+描边，`bounds` 与窗口一致（无缩放），`target=None`。
fn render_pin(selected: bool, pct: u32) -> Vec<u8> {
    render_pin_window(PW, PH, PW as i32, PH as i32, None, selected, pct)
}

fn px(buf: &[u8], x: u32, y: u32) -> (u8, u8, u8) {
    let i = ((y * PW + x) * 4) as usize;
    (buf[i], buf[i + 1], buf[i + 2])
}

/// 同 `px` 但按实际缓冲宽度索引（回归测试用更宽的缓冲）。
fn pxw(buf: &[u8], w: u32, x: u32, y: u32) -> (u8, u8, u8) {
    let i = ((y * w + x) * 4) as usize;
    (buf[i], buf[i + 1], buf[i + 2])
}

/// ★ 贴图四周是**两层**描边：最外 1px 深色、第 2 个像素浅色，再往里才是图片。
///
/// 这是用户口径 3 正解（*"增加 2 层边框线……这样可能操作既简单又有层次"*）的像素证据。
/// 两层一深一浅 → 任何背景色下至少有一层能和背景拉开；只有 1px 灰边时，"灰图 + 灰边 +
/// 灰桌面"就完全分不出来（用户报的原话）。
#[test]
fn pin_draws_two_layers_of_border_around_the_image() {
    let buf = render_pin(false, 100);
    // 左上角：外环 → 内环 → 图片，三级递进
    assert_eq!(px(&buf, 0, 0), RING_OUTER, "最外 1px 应是深色环");
    assert_eq!(px(&buf, 1, 1), RING_INNER, "第 2 个像素应是浅色环");
    assert_eq!(px(&buf, 2, 2), IMG_GRAY, "再往里才是图片本身（描边不盖图）");
    // 四条边都要有（防"只画了左上两条边"）
    assert_eq!(px(&buf, 39, 0), RING_OUTER, "上边");
    assert_eq!(px(&buf, 0, 29), RING_OUTER, "左边");
    assert_eq!(px(&buf, 38, 1), RING_INNER, "右边内环");
    assert_eq!(px(&buf, 1, 28), RING_INNER, "下边内环");
    assert_eq!(px(&buf, 38, 28), RING_INNER, "右下角内环");
}

/// 选中时**外环**换成主色蓝（内环保持浅色，蓝色与图片之间仍有一道分隔）。
///
/// 为什么换外环而不是内环：外环紧贴桌面，蓝色在那里对比最强；内环留着浅色，
/// 免得深色选中框直接压在中灰图片上、边界反而糊掉。
#[test]
fn selected_pin_swaps_the_outer_ring_to_the_accent_colour() {
    let buf = render_pin(true, 100);
    assert_eq!(px(&buf, 0, 0), RING_SELECTED, "选中 → 外环主色蓝");
    assert_eq!(px(&buf, 1, 1), RING_INNER, "内环保持不变");
    assert_eq!(px(&buf, 2, 2), IMG_GRAY, "图片仍不被描边盖掉");
}

// ── 缩放纯函数验收（用户口径：一格 10%、下限 10%、上限 800%）──

/// 每格 10% 步进，且钳在 [`ZOOM_MIN`]–[`ZOOM_MAX`]。
#[test]
fn zoom_step_clamps_to_the_min_and_max() {
    assert_eq!(zoom_step(100, 1), 110, "一格 +10%");
    assert_eq!(zoom_step(100, -1), 90, "一格 -10%");
    assert_eq!(zoom_step(20, -5), ZOOM_MIN, "下限 10% 钳住");
    assert_eq!(zoom_step(10, -100), ZOOM_MIN, "已 10% 还往下滚保持 10%");
    assert_eq!(zoom_step(700, 20), ZOOM_MAX, "上限 800% 钳住");
    assert_eq!(zoom_step(800, 100), ZOOM_MAX, "已 800% 还往上滚保持 800%");
}

// ── 右键菜单：列宽估算与锚点留白钳位（子菜单防遮挡）──

#[test]
fn label_cols_counts_ascii_half_and_cjk_full() {
    assert_eq!(label_cols(""), 0);
    assert_eq!(label_cols("100%"), 4, "纯 ASCII 各半列");
    assert_eq!(
        label_cols("顺时针 90°"),
        6 + 1 + 2 + 2,
        "3 汉字 + 空格 + 90 + °（非 ASCII 整列）"
    );
    assert_eq!(label_cols("另存为…"), 6 + 2, "… 是 U+2026，整列");
}

#[test]
fn menu_width_estimate_scales_with_cols_and_dpi() {
    assert_eq!(est_menu_width(0, 1.0), 56, "纯 chrome 下限");
    assert_eq!(est_menu_width(13, 1.0), 13 * 9 + 56, "96dpi 逐列累加");
    assert_eq!(
        est_menu_width(13, 1.5),
        ((13.0 * 9.0 + 56.0) * 1.5) as i32,
        "150% 整体放大"
    );
    assert_eq!(
        est_menu_width(10, 0.0),
        est_menu_width(10, 1.0),
        "dpi 退化按 1.0 算"
    );
}

#[test]
fn menu_anchor_reserves_room_for_the_submenu() {
    // 1920 宽的屏：锚点 1800 太靠右，钳到 1920-170-160=1590，子菜单向右展开不翻转。
    assert_eq!(anchor_x_with_submenu_room(1800, 170, 160, 0, 1920), 1590);
    // 本来就有空间：原样保留。
    assert_eq!(anchor_x_with_submenu_room(100, 170, 160, 0, 1920), 100);
    // 落点比钳位线还靠左：不往右推（max 只兜"负出工作区"的底）。
    assert_eq!(anchor_x_with_submenu_room(50, 170, 160, 0, 1920), 50);
    // 屏幕窄到连基准都放不下：钳到工作区左缘。
    assert_eq!(anchor_x_with_submenu_room(500, 900, 800, 0, 1000), 0);
    // 副屏在主屏左侧（工作区 x=-1920）：负坐标同样成立。
    assert_eq!(
        anchor_x_with_submenu_room(-100, 170, 160, -1920, 1920),
        -330,
        "菜单+子菜单会越过本屏右缘（x=0），钳到 -330"
    );
    assert_eq!(
        anchor_x_with_submenu_room(-1700, 170, 160, -1920, 1920),
        -1700,
        "左侧空间充足时原样保留"
    );
}

/// 缩放后的图片物理尺寸 = 原尺寸 × 百分数（绝不退化成 0）。
#[test]
fn zoomed_size_scales_the_image_by_the_percentage() {
    assert_eq!(zoomed_size(100, 100, 100), (100, 100), "100% = 原尺寸");
    assert_eq!(zoomed_size(100, 100, 200), (200, 200), "200% 翻倍");
    assert_eq!(zoomed_size(10, 20, 50), (5, 10), "50% 减半");
    assert!(zoomed_size(100, 100, 10).0 >= 1, "下限 10% 也不退化成 0 宽");
}

/// ★ 极端宽高比下，窗口尺寸必须**精确**等于"图片 × 缩放 + 2×FRAME"。
///
/// 这条几何不变式是 windui 补丁 095（贴图窗建窗即 `WS_POPUP`）要守住的东西。算式本身
/// 一直是对的，但修前它**落不到窗口上**：固定大小 + frameless 的窗样式仍是
/// `WS_OVERLAPPEDWINDOW` 一族，`CreateWindowExW` / `SetWindowPos` 按 `WM_GETMINMAXINFO`
/// 的跟踪尺寸收口——窄图被顶到 `SM_CXMINTRACK`（本机 136）、长图被限到约一屏高
/// （本机 1100）。于是 60×720 的窄长条（多行短文字栅格化出来的）窗口变成 136×724，
/// `fit_aspect` 把图居中、两侧各 38px 黑边；放大到窗高越过 1100 后图片高度被钉死，
/// 另一维还在长——用户报的"图片没放大、只是边框在放大"正是这个。
///
/// 所以分工是：**本单测钉住算式**（谁改公式先红），**真机探针 `pin_zoom_e2e_probe`
/// 钉住"算式真的落到窗口上"**（撤掉 `.popup(true)` 就红，已实测）。
/// 期望值 64×724 / 82×940 就是那条探针量到的数。
#[test]
fn extreme_aspect_ratio_window_is_exactly_image_plus_frame() {
    // 窗口矩形 = frame_inflate(图片矩形)，图片矩形这里取原点 (0,0) 只看尺寸。
    let win = |w: i32, h: i32, pct: u32| {
        let (iw, ih) = zoomed_size(w as u32, h as u32, pct);
        let (_, _, ww, wh) = frame_inflate((0, 0, iw, ih));
        (ww, wh)
    };
    // 60×720（12:1，用户报的那一档）100%：图片 60×720 → 窗口 64×724。
    assert_eq!(win(60, 720, 100), (64, 724));
    // 130%（滚 3 格）：图片 78×936 → 窗口 82×940。
    assert_eq!(win(60, 720, 130), (82, 940));
    // 800% 上限：图片 480×5760 → 窗口 484×5764。**远超一屏高**也不许被谁钳掉——
    // 收口前这一格会被压到约 1100 高，图片高度当场冻结。
    assert_eq!(win(60, 720, 800), (484, 5764));
    // 反向：极宽极矮（3000×80）同样按算式给，不收口。
    assert_eq!(win(3000, 80, 100), (3004, 84));
}

/// ★ 缩放锚点：光标底下的那个图片像素在缩放前后保持不动（图像查看器标准手感）。
#[test]
fn zoom_anchor_keeps_the_pixel_under_the_cursor_fixed() {
    // 图片左缘在屏幕 0、长 100px、光标在 50（正中）。放大到 200% 后图片变成 [-50,150]，
    // 光标 50 仍落在原图片像素 50 处：(50-(-50))/200*100 = 50。
    assert_eq!(zoom_anchor(0, 100, 200, 50), -50);
    // 缩小到 50%：图片变成 [25,75]，光标 50 落 (50-25)/50*100 = 50。
    assert_eq!(zoom_anchor(0, 100, 50, 50), 25);
    // 光标就在图片左缘（0）→ 锚点不动，保持 0。
    assert_eq!(zoom_anchor(0, 100, 200, 0), 0);
}

/// ★ 缩放百分比角标（非 100% 时）确实画在图片**左上角、贴着描边线**：深色半透明直角底
/// 压在灰图上读得出。
///
/// 这是用户口径"在图片左上角以百分比的样式显示缩放因子"的像素证据。取角标**底色区**
/// （不含文字笔画）的像素，应当明显比图片灰（128）暗——证明角标画出来了；同时角标
/// 不覆盖图片主体（远右下仍是纯灰）。注意角标只在非 100% 出现，这里渲染 150%。
#[test]
fn zoom_label_draws_a_dark_badge_in_the_top_left_corner() {
    let buf = render_pin(false, 150);
    // (3,3) 落在角标盒子内、远离文字笔画（左下 padding），应是 LABEL_BG 半透明叠在灰图上的暗色。
    let (r, g, b) = px(&buf, 3, 3);
    let sum = r as u32 + g as u32 + b as u32;
    assert!(
        sum < 130,
        "角标底色区必须明显比图片灰(384)暗，实际 ({r},{g},{b}) sum={sum}"
    );
    // 角标应**贴左上角描边线**——图片左上角 (2,2) 就应是暗色（徽标左上角 = 图片左上角）。
    let (r0, g0, b0) = px(&buf, 2, 2);
    assert!(
        (r0 as u32 + g0 as u32 + b0 as u32) < 130,
        "角标必须贴合左上角描边线，图片左上角也应是暗色，实测 ({r0},{g0},{b0})"
    );
    // 远右下 (36,27) 不在角标覆盖范围（角标仅在左上角一小块），应仍是纯灰。
    let (r2, g2, b2) = px(&buf, 36, 27);
    assert_eq!((r2, g2, b2), IMG_GRAY, "角标不覆盖图片主体");
}

/// ★ 100% 是出厂默认，**不显示**角标：左上角应是纯图片灰，而非深色徽标。
///
/// 用户口径："默认大小是 100%，但是不需要显示。只有我们手动进行缩放时才需要显示。"
#[test]
fn zoom_badge_is_hidden_at_the_default_100_percent() {
    let buf = render_pin(false, 100);
    let (r, g, b) = px(&buf, 6, 6);
    let sum = r as u32 + g as u32 + b as u32;
    assert!(
        sum > 200,
        "100% 时左上角不应有深色角标（应是图片灰 384），实测 ({r},{g},{b}) sum={sum}"
    );
}

/// ★ `fit_aspect` 必须在可用区内保持原图宽高比——这是"缩小不变形"的几何保证。
#[test]
fn fit_aspect_preserves_the_source_aspect_ratio() {
    // 宽图 2:1 在 50×50 可用区：宽约束 → 50×25。
    assert_eq!(fit_aspect(200, 100, 50, 50), (50, 25));
    // 高图 1:2 在 50×50 可用区：高约束 → 25×50。
    assert_eq!(fit_aspect(100, 200, 50, 50), (25, 50));
    // 正方形在 30×40 可用区：取满短边 30×30，绝不超出可用区。
    let (w, h) = fit_aspect(100, 100, 30, 40);
    assert_eq!((w, h), (30, 30));
    assert!(w <= 30 && h <= 40, "结果绝不超出可用区");
    // 结果宽高比 ≈ 原图（1:1）。
    assert!((w as f32 / h as f32 - 1.0).abs() < 0.05, "比例保持");
    // 退化输入：负/零可用区被钳到 1×1，不 panic、不返回 0。
    assert!(fit_aspect(100, 100, -5, -5) == (1, 1));
}

/// ★★ 回归（用户报的缩放黑边）：窗口已被外部缩放到 84×64，但 windui 传入 `paint` 的布局
/// `bounds` 仍停在 100% 的 44×34（缩放后 windui 不重排）。修复前 `paint` 用旧 `bounds`
/// 作画 → 图片按 44×34 画在 84×64 窗口左上角、四周填黑。修复后 `paint` 用真实（命令）
/// 窗口尺寸作画 → 图片放大填满整个 84×64，描边贴真实窗口边缘。这条把"图片必须随窗口
/// 缩放、不露黑边"钉死。
#[test]
fn pin_image_fills_the_commanded_window_size() {
    // 真实窗口 84×64；命令尺寸 = (84,64)；传入的 stale `bounds` = 44×34（100% 旧尺寸）。
    let buf = render_pin_window(84, 64, 44, 34, Some((84, 64)), false, 100);
    // 中心 (42,32) 应在放大后的图片内 → 灰（修复前这里是黑/边框）。
    assert_eq!(
        pxw(&buf, 84, 42, 32),
        IMG_GRAY,
        "图片应放大填满窗口，中心不能是黑或边框"
    );
    // 越过旧 bounds(44×34) 但仍在新窗口内的点 (60,30) 也必须是图片灰（证明填充到了新尺寸）。
    assert_eq!(
        pxw(&buf, 84, 60, 30),
        IMG_GRAY,
        "旧 bounds 之外、新窗口之内必须被图片填充（无黑边）"
    );
    // 外环仍在**真实**窗口边缘 (0,0)，不是旧 bounds 边缘。
    assert_eq!(
        pxw(&buf, 84, 0, 0),
        RING_OUTER,
        "描边必须贴真实窗口边缘而非旧 bounds 边缘"
    );
}

/// ★ 用户口径：贴图右键「脚本」子菜单**恒挂载**，没有脚本就"留空"。
///
/// 这里是钉过一次的形状：此前菜单按脚本开关过滤（开关出厂全关 → 磁盘上明明有
/// `图片体检 / 平均颜色`，菜单里却一项没有），用户报"有脚本但没显示"。
#[test]
fn lua_submenu_rows_keep_the_entry_even_when_empty() {
    // 空表：不塌成 0 行（调用方恒挂载子菜单），而是留一条禁用说明项。
    let rows = lua_submenu_rows(&[]);
    assert_eq!(
        rows.len(),
        1,
        "没有脚本时子菜单应留一条占位项而不是彻底消失"
    );
    let (cmd, text, disabled) = &rows[0];
    assert!(
        *disabled,
        "占位项必须置灰（点了没反应，用户会以为是功能坏了）"
    );
    assert_eq!(*cmd, 0, "占位项命令号必须为 0：不可点，且不在脚本区间里");
    assert_eq!(text, LUA_SUB_EMPTY_HINT);

    // 有脚本：命令号必须与 `lua_ext_menu_items` 的下标严格对齐，否则点 A 跑 B。
    let items = vec![
        (
            String::from("scripts/1.image_report"),
            String::from("图片体检"),
        ),
        (
            String::from("scripts/2.avg_color"),
            String::from("平均颜色"),
        ),
    ];
    let rows = lua_submenu_rows(&items);
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0], (CMD_LUA_MENU_BASE, "图片体检".into(), false));
    assert_eq!(rows[1], (CMD_LUA_MENU_BASE + 1, "平均颜色".into(), false));
}
/// ★ 回写贴图的两档失败必须在**动任何画布之前**给人话原因。
///
/// `hwnd=0` 的成因是"这脚本不是从贴图上触发的"（脚本页里点运行、或热键触发时没选中窗）——
/// 那种情况不许猜"那就换最近那一张吧"，猜错就是改了用户没打算改的贴图。
/// 陌生句柄的成因是"那张窗已经关了，登记表里的 `Weak` 升级失败"；这条同时证明
/// **登记表只握弱引用**：窗没了不许留下还能写的壳。
#[test]
fn writeback_refuses_unknown_targets_before_touching_a_canvas() {
    let bmp = RgbaBitmap::new(2, 1, vec![7u8; 8]).expect("构造测试位图");
    let e0 = apply_script_image(0, bmp.clone()).expect_err("hwnd=0 必须被拒");
    assert!(e0.contains("右键"), "要说清该从哪儿触发：{e0}");
    let e1 = apply_script_image(-0x777, bmp).expect_err("没登记过的句柄必须被拒");
    assert!(e1.contains("找不到"), "要说清是那张贴图不在了：{e1}");
    // 登记动作本身也不许写脏表：0 句柄直接跳过。
    let n = PINS.with(|m| m.borrow().len());
    assert_eq!(
        n, 0,
        "不许有幽灵条目（0 句柄也登记，回写就会互相串到别的贴图）"
    );
}
/// ★ 换图后的窗口算式：**新图的宽高必须真的带动新尺寸**。
///
/// 旋转与脚本回写共用这一条（`set_canvas_bitmap` 里只留这一个算式）。
/// 三格分开量：100% 时精确"图 + 描边"、放大时描边**不跟着长**（它是窗体装饰不是图），
/// 宽高互换时两维一起换。任何一处写死旧尺寸都会在这里红——而那正是
/// "长图换过去只长了边框"的形状。
#[test]
fn a_new_bitmap_drives_the_new_window_size() {
    let f = 2 * FRAME;
    assert_eq!(
        window_size_for_bitmap(300, 40, 100),
        (300 + f, 40 + f),
        "100% 时窗口 = 图片 + 描边，一条像素都不许多"
    );
    assert_eq!(
        window_size_for_bitmap(300, 40, 250),
        (750 + f, 100 + f),
        "描边不随缩放长：只有图片部分 ×2.5"
    );
    // 宽高互换（= 右键旋转 90°，也= 脚本换一张横竖相反的图）。
    assert_eq!(
        window_size_for_bitmap(60, 720, 100),
        (60 + f, 720 + f),
        "竖长图：高该远大于宽"
    );
    assert_eq!(
        window_size_for_bitmap(720, 60, 100),
        (720 + f, 60 + f),
        "同一张图换个宽高，窗口两维必须一起换"
    );
    // 极小图不许算出 0（`SetWindowPos` 拿 0 尺寸的行为不做保证）。
    assert!(window_size_for_bitmap(1, 1, 1).0 > f);
    assert!(window_size_for_bitmap(1, 1, 1).1 > f);
}
/// ★ 菜单命令号必须互不相同（加了「恢复原图」= 回收 0x2006 那个洞）。
///
/// 两个菜单项同号是最难查的一类串味：点「恢复原图」去做「另存为」，功能全都还在，
/// 只是串了——用户只会说"菜单乱了"。`0` 要留给 `TrackPopupMenu` 的"没选中"哨兵。
/// 这条门禁读的是**常量本身**，加新命令却不登记就会被这里拦住。
#[test]
fn menu_command_ids_are_unique_and_reserve_zero() {
    let ids = [
        ("另存为", CMD_SAVE),
        ("关闭", CMD_CLOSE),
        ("顺时针 90°", CMD_ROT_CW),
        ("水平镜像", CMD_MIRROR_H),
        ("垂直镜像", CMD_MIRROR_V),
        ("恢复原图", CMD_RESTORE),
        ("取色", CMD_PICK),
        ("锁定图片", CMD_LOCK),
    ];
    for (name, id) in ids {
        assert!(id > 0, "{name} 的命令号不能是 0 哨兵");
        assert!(id < CMD_LUA_MENU_BASE, "{name} 越进了「脚本」子菜单的号段");
        for (other, oid) in ids {
            assert!(name == other || oid != id, "{name} 与 {other} 同号 {id:#x}");
        }
    }
    // 号段边界由**局部变量**读出（直接 `assert!(常量比较)` 会被 clippy 的
    // `assertions_on_constants` 判成"编译期就能算完的断言"——门禁要 0 警告）。
    let (alpha_end, lua_base, restore, lock, pick) = (
        CMD_ALPHA_BASE + 10,
        CMD_LUA_MENU_BASE,
        CMD_RESTORE,
        CMD_LOCK,
        CMD_PICK,
    );
    // 透明度子菜单占 [CMD_ALPHA_BASE, +10]，脚本子菜单从 +100 起：留出可见的空隙。
    assert!(alpha_end < lua_base, "透明度号段与脚本号段重叠");
    // 「恢复原图」占的是回收掉的那个空号（`取色`=+5 与 `锁定`=+7 之间的洞）。
    assert_eq!(CMD_BASE + 6, restore, "「恢复原图」用的是回收的那个空号");
    assert!(restore != lock && restore != pick, "恢复原图与邻号撞了");
}

/// ★★ 「脚本按**当前图片**处理」的地基（用户口径：镜像了，就按镜像后的图处理）。
///
/// 旋转 / 镜像 / 脚本回写全都走 `set_canvas_bitmap` 改**同一个** `canvas.bitmap`，
/// 而 `run_lua_ext`（贴图右键）与 `Runtime::run_script_hotkey`（热键）读的都是
/// `current_bitmap(seq)` ⇒ 这两条入口看到的必然是**变换之后**的像素。
/// 这一格把其中一半钉死：换过像素之后，`current_bitmap` 交出来的必须就是新的那张，
/// 而不是"钉进来那一刻"的出厂图（出厂图另有归属：「恢复原图」与贴图环）。
#[test]
fn current_bitmap_tracks_canvas_transforms() {
    let w = canvas();
    let rc = w.0.clone();
    rc.borrow_mut().seq = 93;
    register_pin(93, &rc);
    let before = current_bitmap(93).expect("登记后应有像素");
    assert!(before.rgba.iter().all(|v| *v == 255), "夹具出厂是 2×2 纯白");
    // 换成一张 4×2 全黑：既是"像素变了"，也是"尺寸变了"（与旋转同形）
    let black = RgbaBitmap::new(4, 2, [0u8, 0, 0, 255].repeat(8)).expect("位图");
    assert!(set_canvas_bitmap(&rc, black.clone()), "换像素必须成功");
    let after = current_bitmap(93).expect("换过之后仍取得到");
    assert_eq!(
        (after.w, after.h, after.rgba),
        (4, 2, black.rgba),
        "脚本拿到的必须是**换过之后**的像素"
    );
    // 出厂那份仍在（回写/旋转不动它）：这是「恢复原图」能工作的前提。
    assert!(
        rc.borrow().rt.borrow().pin_content(93).is_none(),
        "夹具没登记出厂内容，这条只是确认取的是画布而不是出厂记账"
    );
}

/// ★ 「恢复原图」的判据：**同尺寸但像素不同**也算变过。
///
/// 只比宽高是最自然的写法，也正好是错的——脚本把贴图换成一张同样大小的灰度图，
/// 宽高一模一样，菜单里就没有「恢复原图」了，用户等于丢了原图。
#[test]
fn the_restore_criterion_watches_pixels_not_just_size() {
    let a = RgbaBitmap::new(2, 1, vec![1, 2, 3, 255, 4, 5, 6, 255]).unwrap();
    let same = RgbaBitmap::new(2, 1, vec![1, 2, 3, 255, 4, 5, 6, 255]).unwrap();
    let gray = RgbaBitmap::new(2, 1, vec![9, 9, 9, 255, 9, 9, 9, 255]).unwrap();
    let other_size = RgbaBitmap::new(1, 2, vec![1, 2, 3, 255, 4, 5, 6, 255]).unwrap();
    assert!(!bitmap_differs(&a, &same), "一字不差就不该出现「恢复原图」");
    assert!(
        bitmap_differs(&a, &gray),
        "同尺寸换了像素也算变过（这条就是灰度图那一格）"
    );
    assert!(bitmap_differs(&a, &other_size), "尺寸不同当然更算");
}

/// ★ 登记表是三条入口共同的地基：脚本回写按 `hwnd`、Ctrl+S 按 `seq`、「恢复原图」按 `seq`。
///
/// 把登记从"跑过脚本那一刻"挪到**建窗那一刻**、键从 `hwnd` 换成 `seq`，当时一格测试都没有
/// ——写坏了不会有人红，症状只是"某张贴图的 Ctrl+S 存了出厂那一张"，而那要真窗才看得见。
/// 这条把三件事钉住：按两种身份都找得到同一张、`0` 句柄一律不认、窗口关掉就查不到（而不是
/// 被 `Weak` 的另一面——强引用——吊住不销）。
#[test]
fn the_canvas_registry_answers_seq_and_hwnd_and_dies_with_the_window() {
    let w = canvas();
    let rc = w.0.clone();
    rc.borrow_mut().seq = 91; // 换一个不会与别的测试撞的号
    rc.borrow_mut().hwnd.set(0x005A_0001); // 夹具没有真窗，句柄自己填
    register_pin(91, &rc);
    // 第二张：表里同时有两张活画布，"扫到哪个算哪个"这种写法必须在这条上红。
    let w2 = canvas();
    let rc2 = w2.0.clone();
    rc2.borrow_mut().seq = 92;
    rc2.borrow_mut().hwnd.set(0x005A_0002);
    register_pin(92, &rc2);

    let live = current_bitmap(91).expect("登记的画布应能按 seq 取到");
    assert_eq!(
        live.rgba,
        rc.borrow().bitmap.rgba,
        "按 seq 取到的就是画布此刻那一份"
    );
    assert!(
        Rc::ptr_eq(
            &pin_by_hwnd(0x005A_0001).expect("按 hwnd 也该找到同一张"),
            &rc
        ),
        "两种身份必须指向同一个画布，否则回写改的是另一扇窗"
    );
    assert!(
        Rc::ptr_eq(
            &pin_by_hwnd(0x005A_0002).expect("第二张也要按句柄认得出"),
            &rc2
        ),
        "两张都在表里时句柄要认得清是哪一张——认错了就是改了用户没点的那张贴图"
    );
    assert_eq!(
        pin_by_seq(92).expect("按 seq 也要认得第二张").borrow().seq,
        92,
        "两张都在表里时 seq 不许串"
    );
    assert!(
        pin_by_hwnd(0).is_none(),
        "0 句柄 = 没有贴图上下文，不许猜\"最近那一张\""
    );
    assert!(
        pin_by_seq(999_999).is_none(),
        "没登记过的号不能凭空造出画布"
    );
    // 「恢复原图」的兜底分支：记账里已经没有出厂内容 ⇒ 宁可让这一项出现。
    assert!(
        pin_was_transformed(&rc, 91),
        "查不到出厂内容时要让入口出现，不能悄悄不可用"
    );

    drop(rc);
    drop(w);
    assert!(
        pin_by_seq(91).is_none(),
        "窗关掉后必须查不到（存的是 Weak，不是吊着画布）"
    );
    assert!(
        current_bitmap(91).is_none(),
        "回写/Ctrl+S 那条路要如实落到\"那张贴图不在了\""
    );
    assert!(
        pin_by_hwnd(0x005A_0001).is_none(),
        "关掉的那张不能再被句柄找回（第二张还活着，扫到活的就红）"
    );
}
