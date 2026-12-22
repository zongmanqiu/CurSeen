//! 纯桌面键盘桌宠的**单帧成本拆分**探针（E1，开发期工具，不进发布产物）。
//!
//! E0 只测到进程 CPU（覆盖层 + 真实窗口 + 呈现 + 其它线程）；这里要把覆盖层内部
//! 一帧拆开，回答"键盘底板/键帽/标签、桌宠部件/文字、阴影、清屏、R/B 换序各花多少"。
//! 走生产同一套代码：真实 `Runtime` → 真实 `DibTarget`/`DWriteEngine` → 真实
//! `translate_offset`，内容区取 `Runtime::overlay_content_region()`，坐标换算复制
//! 覆盖层的 `scale = 1/dpi`、`dx/dy = -客户区原点 * scale`。帧顺序也按生产：
//! `frame()` → `render()` → `clear_rect()` → `translate_offset()` → R/B 换序。
//!
//! 口径：
//! - `active` 用与直播探针同一套 16ms 鼠标 / 每 8 拍按键的合成输入，按真实时间
//!   节拍（33ms≈30fps）出帧，让桌宠进入打字态；`idle` 不给输入，预热 6s 后测。
//! - 计时不含 `sleep`；**不含** `UpdateLayeredWindow` 呈现、覆盖层区域发布、
//!   `OverlayCanvas::sync_view` 逐帧对账、进程其它线程。E0 与 E1 相减才是呈现等残差。
//! - 每个 Canvas 方法调用都包了一次 `Instant::now()`，分类合计因此比真实绘制略高；
//!   这个开销随调用次数增长，读取时以 `calls` 和 translate 对照。
//! - 图像准备（`cached_image` 的整图复制/预乘、`scaled_image` 的 Lanczos 重采样）发生在
//!   `translate_offset` 里、Canvas 调用之前，**不包含在 image 分类里**；用
//!   `--trace-images` 打印位图来源、目标尺寸、强引用数与是否命中预缩放路径。
//! - 截图是**最后一帧 DrawList** 在深色底上重画一遍，不是带 alpha 的原始换序缓冲；
//!   它只用于确认画面，不能当成本统计。
//!
//! 用法（cwd 必须是 `main/`，否则皮肤/资产相对路径找不到）：
//!   cargo run --release --example desktop_pet_cost_probe -- active
//!   cargo run --release --example desktop_pet_cost_probe -- idle
//! 可选：`--warmup <帧>`（默认 active 60 / idle 180）、`--frames <帧>`（默认 120）、
//! `--trace-images`、`--cmd-hist`（打印每帧命令直方图与最后一帧 RLE 序列）、
//! `--fx`（打开鼠标拖尾/悬停/点击波纹，并把测量区扩到整屏；用于统计鼠标特效的命令）。
//! 输出最后一行固定为 `E1_RESULT ...`；`E1_CATS` 是 Canvas 分类；`E1_SHOT` 是截图路径；
//! 截图写到 `temp/desktop_pet_cost_probe/<scenario>.png`。

use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

use curseen_ui::core::config::{Config, LiveMode};
use curseen_ui::core::draw::{Blend as DrawBlend, DrawCmd, DrawList, Paint as DrawPaint, Shape};
use curseen_ui::core::events::{InputEvent, KeyCode, Modifiers, MouseButton};
use curseen_ui::core::geometry::ScreenRect;
use curseen_ui::core::image::RgbaBitmap;
use curseen_ui::platform::display::{dpi_scale, virtual_screen};
use curseen_ui::runtime::render::{cache_bytes, translate_offset};
use curseen_ui::runtime::Runtime;
use tiny_skia::FillRule;
use windui::geometry::{Color, Corners, Rect, Size};
use windui::render::image;
use windui::render::{Canvas, DibTarget, Paint, RenderTarget};
use windui::spec::Align;
use windui::text::{DWriteEngine, LineMetrics, TextEngine, TextStyle};

/// 与 `temp/pet_metric/run_pet_measure.py` 的 E0 采样节奏保持一致：约 30fps。
const FRAME_INTERVAL_MS: u64 = 33;
const INPUT_INTERVAL_MS: u64 = 16;
const DEFAULT_ACTIVE_WARMUP_FRAMES: usize = 60;
const DEFAULT_IDLE_WARMUP_FRAMES: usize = 180;
const DEFAULT_MEASURE_FRAMES: usize = 120;
/// 截图底色（与 kbpet_scene_probe 一致）；不把它混进计时缓冲的透明清屏。
const SHOT_BG: [u8; 4] = [58, 62, 70, 255];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Scenario {
    Active,
    Idle,
}

impl Scenario {
    fn name(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Idle => "idle",
        }
    }
}

struct Options {
    scenario: Scenario,
    warmup: usize,
    frames: usize,
    trace_images: bool,
    cmd_hist: bool,
    fx: bool,
}

fn parse_options() -> Result<Options, String> {
    let mut scenario = Scenario::Active;
    let mut warmup: Option<usize> = None;
    let mut frames = DEFAULT_MEASURE_FRAMES;
    let mut trace_images = false;
    let mut cmd_hist = false;
    let mut fx = false;
    let mut args = env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "active" => scenario = Scenario::Active,
            "idle" => scenario = Scenario::Idle,
            "--warmup" => {
                let value = args.next().ok_or_else(|| "--warmup 缺少帧数".to_string())?;
                warmup = Some(
                    value
                        .parse::<usize>()
                        .map_err(|e| format!("--warmup 无效（{value}）：{e}"))?,
                );
            }
            "--frames" => {
                let value = args.next().ok_or_else(|| "--frames 缺少帧数".to_string())?;
                frames = value
                    .parse::<usize>()
                    .map_err(|e| format!("--frames 无效（{value}）：{e}"))?;
            }
            "--" => {}
            "--trace-images" => trace_images = true,
            "--cmd-hist" => cmd_hist = true,
            "--fx" => fx = true,
            other => {
                return Err(format!(
                    "未知参数 `{other}`；用法：desktop_pet_cost_probe [active|idle] [--warmup N] [--frames N] [--trace-images] [--cmd-hist] [--fx]"
                ));
            }
        }
    }
    if frames == 0 {
        return Err("--frames 必须大于 0".to_string());
    }
    let warmup = warmup.unwrap_or(match scenario {
        Scenario::Active => DEFAULT_ACTIVE_WARMUP_FRAMES,
        Scenario::Idle => DEFAULT_IDLE_WARMUP_FRAMES,
    });
    Ok(Options {
        scenario,
        warmup,
        frames,
        trace_images,
        cmd_hist,
        fx,
    })
}

/// 一帧里各段的毫秒数。`setup` 是每帧新建 `DibTarget`/`make_canvas` 的成本。
#[derive(Clone, Copy, Default)]
struct FrameTimes {
    setup: f64,
    frame: f64,
    render: f64,
    clear: f64,
    translate: f64,
    swizzle: f64,
    cmds: usize,
}

impl FrameTimes {
    fn total(&self) -> f64 {
        self.setup + self.frame + self.render + self.clear + self.translate + self.swizzle
    }
}

/// 复制自 `windui::platform::win32::layered` 的私有换序函数。改那边时这里必须同步，
/// 否则量出来的换序段与真实呈现链路不一致。
fn swizzle_rb_inplace(data: &mut [u8]) {
    for px in data.chunks_exact_mut(4) {
        px.swap(0, 2);
    }
}

fn elapsed_ms(start: Instant) -> f64 {
    start.elapsed().as_secs_f64() * 1000.0
}

#[derive(Clone, Copy)]
struct View {
    dpi: f32,
    scale: f32,
    dx: f32,
    dy: f32,
    /// 逻辑宽高（清除矩形用；物理缓冲由 `width`/`height` 给出）。
    w: f32,
    h: f32,
}

/// 画布调用分类。顺序与 `CAT_NAMES` 一致。
#[derive(Clone, Copy)]
#[repr(usize)]
enum Cat {
    Fill = 0,
    Stroke,
    Path,
    Shadow,
    Image,
    Text,
    Measure,
    Layer,
    Clip,
    State,
}

const CAT_COUNT: usize = 10;
const CAT_NAMES: [&str; CAT_COUNT] = [
    "fill", "stroke", "path", "shadow", "image", "text", "measure", "layer", "clip", "state",
];

#[derive(Default)]
struct CanvasTiming {
    ns: [u64; CAT_COUNT],
    calls: [u64; CAT_COUNT],
}

/// 透明转发层：每个方法都显式调内层后端，不能用 `Canvas` 的默认实现（那些要么降级，
/// 要么二次分发到本 wrapper，重复计时/改变行为）。只做计时和计数，不改任何参数。
struct TimingCanvas<'a> {
    inner: &'a mut dyn Canvas,
    timing: CanvasTiming,
}

impl<'a> TimingCanvas<'a> {
    fn new(inner: &'a mut dyn Canvas) -> Self {
        Self {
            inner,
            timing: CanvasTiming::default(),
        }
    }

    fn note(&mut self, cat: Cat, start: Instant) {
        let index = cat as usize;
        self.timing.ns[index] = self.timing.ns[index]
            .saturating_add(start.elapsed().as_nanos().min(u64::MAX as u128) as u64);
        self.timing.calls[index] = self.timing.calls[index].saturating_add(1);
    }

    fn finish(self) -> CanvasTiming {
        self.timing
    }
}

impl Canvas for TimingCanvas<'_> {
    fn dpi_scale(&self) -> f32 {
        self.inner.dpi_scale()
    }

    fn cull_rect(&self) -> Option<Rect> {
        self.inner.cull_rect()
    }

    fn fill_rect(&mut self, x: f32, y: f32, w: f32, h: f32, paint: &Paint) {
        let start = Instant::now();
        self.inner.fill_rect(x, y, w, h, paint);
        self.note(Cat::Fill, start);
    }

    fn fill_round_rect(&mut self, x: f32, y: f32, w: f32, h: f32, radius: f32, paint: &Paint) {
        let start = Instant::now();
        self.inner.fill_round_rect(x, y, w, h, radius, paint);
        self.note(Cat::Fill, start);
    }

    fn stroke_round_rect(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: f32,
        width: f32,
        paint: &Paint,
    ) {
        let start = Instant::now();
        self.inner
            .stroke_round_rect(x, y, w, h, radius, width, paint);
        self.note(Cat::Stroke, start);
    }

    fn draw_line(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, width: f32, paint: &Paint) {
        let start = Instant::now();
        self.inner.draw_line(x0, y0, x1, y1, width, paint);
        self.note(Cat::Stroke, start);
    }

    fn fill_round_rect_corners(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        corners: Corners,
        paint: &Paint,
    ) {
        let start = Instant::now();
        self.inner
            .fill_round_rect_corners(x, y, w, h, corners, paint);
        self.note(Cat::Fill, start);
    }

    fn stroke_round_rect_corners(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        corners: Corners,
        width: f32,
        paint: &Paint,
    ) {
        let start = Instant::now();
        self.inner
            .stroke_round_rect_corners(x, y, w, h, corners, width, paint);
        self.note(Cat::Stroke, start);
    }

    fn draw_polyline(&mut self, pts: &[(f32, f32)], width: f32, paint: &Paint) {
        let start = Instant::now();
        self.inner.draw_polyline(pts, width, paint);
        self.note(Cat::Stroke, start);
    }

    fn fill_circle(&mut self, cx: f32, cy: f32, r: f32, paint: &Paint) {
        let start = Instant::now();
        self.inner.fill_circle(cx, cy, r, paint);
        self.note(Cat::Fill, start);
    }

    fn fill_path(&mut self, path: &tiny_skia::Path, rule: FillRule, paint: &Paint) {
        let start = Instant::now();
        self.inner.fill_path(path, rule, paint);
        self.note(Cat::Path, start);
    }

    fn fill_ellipse(&mut self, cx: f32, cy: f32, rx: f32, ry: f32, paint: &Paint) {
        let start = Instant::now();
        self.inner.fill_ellipse(cx, cy, rx, ry, paint);
        self.note(Cat::Path, start);
    }

    fn clear_rect(&mut self, x: f32, y: f32, w: f32, h: f32) {
        let start = Instant::now();
        self.inner.clear_rect(x, y, w, h);
        self.note(Cat::Fill, start);
    }

    fn fill_polygon(&mut self, contours: &[&[(f32, f32)]], paint: &Paint) {
        let start = Instant::now();
        self.inner.fill_polygon(contours, paint);
        self.note(Cat::Path, start);
    }

    fn draw_shadow(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: f32,
        blur: f32,
        color: Color,
    ) {
        let start = Instant::now();
        self.inner.draw_shadow(x, y, w, h, radius, blur, color);
        self.note(Cat::Shadow, start);
    }

    fn draw_image(
        &mut self,
        img: &image::Image,
        dst: Rect,
        fit: image::Fit,
        radius: f32,
        opacity: f32,
    ) {
        let start = Instant::now();
        self.inner.draw_image(img, dst, fit, radius, opacity);
        self.note(Cat::Image, start);
    }

    fn draw_image_nearest(
        &mut self,
        img: &image::Image,
        dst: Rect,
        fit: image::Fit,
        radius: f32,
        opacity: f32,
    ) {
        let start = Instant::now();
        self.inner
            .draw_image_nearest(img, dst, fit, radius, opacity);
        self.note(Cat::Image, start);
    }

    fn draw_image_rotated(
        &mut self,
        img: &image::Image,
        dst: Rect,
        fit: image::Fit,
        radius: f32,
        opacity: f32,
        angle_turns: f32,
    ) {
        let start = Instant::now();
        self.inner
            .draw_image_rotated(img, dst, fit, radius, opacity, angle_turns);
        self.note(Cat::Image, start);
    }

    fn draw_text(&mut self, text: &str, rect: Rect, color: Color, align: Align, ts: &TextStyle) {
        let start = Instant::now();
        self.inner.draw_text(text, rect, color, align, ts);
        self.note(Cat::Text, start);
    }

    fn measure_text(&mut self, text: &str, ts: &TextStyle) -> Size {
        let start = Instant::now();
        let size = self.inner.measure_text(text, ts);
        self.note(Cat::Measure, start);
        size
    }

    fn measure_text_wrapped(&mut self, text: &str, ts: &TextStyle, max_width: f32) -> Size {
        let start = Instant::now();
        let size = self.inner.measure_text_wrapped(text, ts, max_width);
        self.note(Cat::Measure, start);
        size
    }

    fn text_advance(&mut self, text: &str, ts: &TextStyle) -> f32 {
        let start = Instant::now();
        let advance = self.inner.text_advance(text, ts);
        self.note(Cat::Measure, start);
        advance
    }

    fn text_line_metrics(&mut self, text: &str, ts: &TextStyle) -> LineMetrics {
        let start = Instant::now();
        let metrics = self.inner.text_line_metrics(text, ts);
        self.note(Cat::Measure, start);
        metrics
    }

    fn push_layer(&mut self, opacity: f32) {
        let start = Instant::now();
        self.inner.push_layer(opacity);
        self.note(Cat::Layer, start);
    }

    fn push_layer_in(&mut self, opacity: f32, bounds: Rect) {
        let start = Instant::now();
        self.inner.push_layer_in(opacity, bounds);
        self.note(Cat::Layer, start);
    }

    fn push_layer_scaled(&mut self, opacity: f32, bounds: Rect, scale: f32, pivot: (f32, f32)) {
        let start = Instant::now();
        self.inner.push_layer_scaled(opacity, bounds, scale, pivot);
        self.note(Cat::Layer, start);
    }

    fn pop_layer(&mut self) {
        let start = Instant::now();
        self.inner.pop_layer();
        self.note(Cat::Layer, start);
    }

    fn save(&mut self) {
        let start = Instant::now();
        self.inner.save();
        self.note(Cat::State, start);
    }

    fn restore(&mut self) {
        let start = Instant::now();
        self.inner.restore();
        self.note(Cat::State, start);
    }

    fn clip_rect(&mut self, r: Rect) {
        let start = Instant::now();
        self.inner.clip_rect(r);
        self.note(Cat::Clip, start);
    }

    fn clip_round_rect(&mut self, r: Rect, radii: Corners) {
        let start = Instant::now();
        self.inner.clip_round_rect(r, radii);
        self.note(Cat::Clip, start);
    }
}

/// 模拟直播探针的输入：每 16ms 一个 MouseMove，每 8 拍（128ms）一次按键按下/抬起；
/// `clicks` 时每 32 拍（512ms）一次左键按下/抬起，用来触发点击波纹特效。
/// 这里在主线程里按真实经过时间投递，输入本身不计入帧阶段；进入 Runtime 队列后的
/// 消费成本仍记在 `rt.frame()` 里。
struct InputSim {
    next_tick: u64,
    cx: f64,
    cy: f64,
    rx_amp: f64,
    ry_amp: f64,
    clicks: bool,
}

impl InputSim {
    fn new(screen: ScreenRect, clicks: bool) -> Self {
        Self {
            next_tick: 0,
            cx: screen.x as f64 + screen.w as f64 * 0.5,
            cy: screen.y as f64 + screen.h as f64 * 0.5,
            rx_amp: (screen.w as f64 * 0.35).abs(),
            ry_amp: (screen.h as f64 * 0.28).abs(),
            clicks,
        }
    }

    fn feed_due(&mut self, rt: &mut Runtime, elapsed_ms: u64) {
        while self.next_tick.saturating_mul(INPUT_INTERVAL_MS) <= elapsed_ms {
            let i = self.next_tick;
            let time_ms = i.saturating_mul(INPUT_INTERVAL_MS);
            let phase = i as f64 * 0.06;
            let x = (self.cx + phase.cos() * self.rx_amp).round() as i32;
            let y = (self.cy + phase.sin() * self.ry_amp).round() as i32;
            rt.feed(InputEvent::MouseMove { x, y, time_ms });

            if self.clicks {
                if i % 32 == 28 {
                    rt.feed(InputEvent::MouseDown {
                        button: MouseButton::Left,
                        x,
                        y,
                        time_ms,
                    });
                } else if i % 32 == 30 {
                    rt.feed(InputEvent::MouseUp {
                        button: MouseButton::Left,
                        x,
                        y,
                        time_ms,
                    });
                }
            }

            if i % 8 == 0 {
                let unit = i / 8;
                let key = match (unit / 2) % 4 {
                    0 => KeyCode::Char('a'),
                    1 => KeyCode::Char('s'),
                    2 => KeyCode::Char('d'),
                    _ => KeyCode::Char('w'),
                };
                if unit % 2 == 0 {
                    rt.feed(InputEvent::KeyDown {
                        key,
                        mods: Modifiers::default(),
                        repeated: false,
                        time_ms,
                    });
                } else {
                    rt.feed(InputEvent::KeyUp {
                        key,
                        mods: Modifiers::default(),
                        time_ms,
                    });
                }
            }
            self.next_tick = self.next_tick.saturating_add(1);
        }
    }
}

#[derive(Default)]
struct TimingAccumulator {
    frames: Vec<FrameTimes>,
    totals: Vec<f64>,
    cat_ns: [u64; CAT_COUNT],
    cat_calls: [u64; CAT_COUNT],
}

impl TimingAccumulator {
    fn push(&mut self, frame: FrameTimes, canvas: CanvasTiming) {
        self.frames.push(frame);
        self.totals.push(frame.total());
        for index in 0..CAT_COUNT {
            self.cat_ns[index] = self.cat_ns[index].saturating_add(canvas.ns[index]);
            self.cat_calls[index] = self.cat_calls[index].saturating_add(canvas.calls[index]);
        }
    }
}

/// 一张位图在一次绘制里对应的缓存键（与 `runtime/render.rs` 的键同构）：
/// 走预缩放时是“源位图 + 目标设备像素”，否则只看源位图。
#[derive(Clone, Copy, PartialEq, Eq)]
struct ImageTraceKey {
    ptr: usize,
    w: u32,
    h: u32,
    dst_w: u32,
    dst_h: u32,
}

/// 只描述“源位图是谁”，不含目标尺寸；用来区分缓存键变化是换了位图还是只改了目标大小。
#[derive(Clone, Copy, PartialEq, Eq)]
struct ImageSourceKey {
    ptr: usize,
    w: u32,
    h: u32,
}

#[derive(Clone, Copy)]
struct ImageTraceRow {
    idx: usize,
    key: ImageTraceKey,
    src_w: u32,
    src_h: u32,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    nearest: bool,
    angle: f32,
    prescale: bool,
    strong: usize,
    new_key: bool,
    src_new: bool,
}

/// 与 `runtime/render.rs::needs_prescale` 同步（那边改了这里也要改）。
fn trace_needs_prescale(bitmap: &RgbaBitmap, w: i32, h: i32) -> bool {
    let rw = bitmap.w as f32 / w.max(1) as f32;
    let rh = bitmap.h as f32 / h.max(1) as f32;
    if trace_is_integer_upscale(rw) && trace_is_integer_upscale(rh) {
        return false;
    }
    (rw - 1.0).abs() > 0.02 || (rh - 1.0).abs() > 0.02
}

fn trace_is_integer_upscale(ratio: f32) -> bool {
    if !(ratio > 0.0 && ratio < 1.0) {
        return false;
    }
    let n = 1.0 / ratio;
    (n - n.round()).abs() < 0.01 && n.round() >= 2.0
}

fn collect_image_trace(rt: &Runtime, view: View) -> Vec<ImageTraceRow> {
    let images = rt.draw_list.images();
    let mut rows = Vec::new();
    for cmd in rt.draw_list.cmds() {
        if let DrawCmd::Image {
            idx,
            dest,
            nearest,
            angle,
            ..
        } = cmd
        {
            let Some(bitmap) = images.get(*idx) else {
                continue;
            };
            let x = (dest.x * view.scale + view.dx).round() as i32;
            let y = (dest.y * view.scale + view.dy).round() as i32;
            let w = (dest.w * view.scale).max(1.0).round() as i32;
            let h = (dest.h * view.scale).max(1.0).round() as i32;
            let prescale = *nearest && trace_needs_prescale(bitmap, w, h);
            let dst_w = if prescale { w as u32 } else { 0 };
            let dst_h = if prescale { h as u32 } else { 0 };
            rows.push(ImageTraceRow {
                idx: *idx,
                key: ImageTraceKey {
                    ptr: bitmap.rgba.as_ptr() as usize,
                    w: bitmap.w,
                    h: bitmap.h,
                    dst_w,
                    dst_h,
                },
                src_w: bitmap.w,
                src_h: bitmap.h,
                x,
                y,
                w,
                h,
                nearest: *nearest,
                angle: *angle,
                prescale,
                strong: std::rc::Rc::strong_count(bitmap),
                new_key: false,
                src_new: false,
            });
        }
    }
    rows
}

#[derive(Default)]
struct ImageTrace {
    frames: usize,
    rows: u64,
    unique_keys: u64,
    new_keys: u64,
    new_sources: u64,
    prescale_keys: u64,
    transient_keys: u64,
    previous: Vec<ImageTraceKey>,
    previous_sources: Vec<ImageSourceKey>,
    last: Vec<ImageTraceRow>,
}

impl ImageTrace {
    /// 每帧都调用（保持 `previous` 连续），但只累计真的在计时的帧。
    fn record(&mut self, mut rows: Vec<ImageTraceRow>, counted: bool) {
        let mut seen = Vec::with_capacity(rows.len());
        let mut seen_sources = Vec::new();
        for row in &mut rows {
            row.new_key = !self.previous.contains(&row.key);
            let source = ImageSourceKey {
                ptr: row.key.ptr,
                w: row.src_w,
                h: row.src_h,
            };
            row.src_new = !self.previous_sources.contains(&source);
            if !seen_sources.contains(&source) {
                seen_sources.push(source);
                if counted && row.src_new {
                    self.new_sources += 1;
                }
            }
            if seen.contains(&row.key) {
                continue;
            }
            seen.push(row.key);
            if counted {
                if row.new_key {
                    self.new_keys += 1;
                }
                if row.prescale {
                    self.prescale_keys += 1;
                }
                if row.strong == 1 {
                    self.transient_keys += 1;
                }
            }
        }
        if counted {
            self.frames += 1;
            self.rows += rows.len() as u64;
            self.unique_keys += seen.len() as u64;
        }
        self.previous = seen;
        self.previous_sources = seen_sources;
        self.last = rows;
    }
}

/// `--cmd-hist` 的命令普查：把 active 场景每一类绘制指令数出来，供 E3.3 决定
/// GPU 管线要补哪些能力。只在显式打开时运行，不属于计时路径。
#[derive(Default)]
struct CmdHist {
    frames: usize,
    total: usize,
    counts: BTreeMap<&'static str, usize>,
}

fn hist_bump(counts: &mut BTreeMap<&'static str, usize>, key: &'static str) {
    *counts.entry(key).or_insert(0) += 1;
}

impl CmdHist {
    fn record(&mut self, dl: &DrawList, counted: bool) {
        if !counted {
            return;
        }
        self.frames += 1;
        for cmd in dl.ordered() {
            self.total += 1;
            match cmd {
                DrawCmd::Fill {
                    shape,
                    paint,
                    blend,
                    ..
                } => {
                    hist_bump(&mut self.counts, "fill");
                    match shape {
                        Shape::Rect { radius, .. } if *radius > 0.0 => {
                            hist_bump(&mut self.counts, "fill_round_rect");
                        }
                        Shape::Rect { .. } => hist_bump(&mut self.counts, "fill_rect"),
                        Shape::Circle { .. } => hist_bump(&mut self.counts, "fill_circle"),
                        Shape::Ellipse { .. } => hist_bump(&mut self.counts, "fill_ellipse"),
                        Shape::Line { .. } => hist_bump(&mut self.counts, "fill_line"),
                        Shape::Polyline { .. } => hist_bump(&mut self.counts, "fill_polyline"),
                    }
                    match paint {
                        DrawPaint::Solid(..) => hist_bump(&mut self.counts, "paint_solid"),
                        DrawPaint::Linear { .. } => hist_bump(&mut self.counts, "paint_linear"),
                        DrawPaint::Radial { .. } => hist_bump(&mut self.counts, "paint_radial"),
                    }
                    match blend {
                        DrawBlend::SourceOver => {
                            hist_bump(&mut self.counts, "blend_source_over");
                        }
                        DrawBlend::Plus => hist_bump(&mut self.counts, "blend_plus"),
                        DrawBlend::Clear => hist_bump(&mut self.counts, "blend_clear"),
                    }
                }
                DrawCmd::Stroke {
                    shape,
                    paint,
                    blend,
                    ..
                } => {
                    hist_bump(&mut self.counts, "stroke");
                    match shape {
                        Shape::Rect { radius, .. } if *radius > 0.0 => {
                            hist_bump(&mut self.counts, "stroke_round_rect");
                        }
                        Shape::Rect { .. } => hist_bump(&mut self.counts, "stroke_rect"),
                        Shape::Circle { .. } => hist_bump(&mut self.counts, "stroke_circle"),
                        Shape::Ellipse { .. } => hist_bump(&mut self.counts, "stroke_ellipse"),
                        Shape::Line { .. } => hist_bump(&mut self.counts, "stroke_line"),
                        Shape::Polyline { .. } => hist_bump(&mut self.counts, "stroke_polyline"),
                    }
                    match paint {
                        DrawPaint::Solid(..) => hist_bump(&mut self.counts, "stroke_paint_solid"),
                        DrawPaint::Linear { .. } => {
                            hist_bump(&mut self.counts, "stroke_paint_linear");
                        }
                        DrawPaint::Radial { .. } => {
                            hist_bump(&mut self.counts, "stroke_paint_radial");
                        }
                    }
                    match blend {
                        DrawBlend::SourceOver => {
                            hist_bump(&mut self.counts, "stroke_blend_source_over");
                        }
                        DrawBlend::Plus => hist_bump(&mut self.counts, "stroke_blend_plus"),
                        DrawBlend::Clear => hist_bump(&mut self.counts, "stroke_blend_clear"),
                    }
                }
                DrawCmd::PushAlpha(_) => hist_bump(&mut self.counts, "push_alpha"),
                DrawCmd::PopAlpha => hist_bump(&mut self.counts, "pop_alpha"),
                DrawCmd::Clear(_) => hist_bump(&mut self.counts, "clear"),
                DrawCmd::Image { .. } => hist_bump(&mut self.counts, "image"),
                DrawCmd::Text { .. } => hist_bump(&mut self.counts, "text"),
                DrawCmd::TextCentered { .. } => hist_bump(&mut self.counts, "text_centered"),
                DrawCmd::TextInBox { .. } => hist_bump(&mut self.counts, "text_in_box"),
            }
        }
    }

    fn print(&self, scenario: &str) {
        if self.frames == 0 {
            return;
        }
        let frames = self.frames as f64;
        let counts = self
            .counts
            .iter()
            .map(|(key, value)| format!("{key}={:.1}", *value as f64 / frames))
            .collect::<Vec<_>>()
            .join(" ");
        println!(
            "E1_CMDHIST scenario={scenario} frames={} total_mean={:.1} {counts}",
            self.frames,
            self.total as f64 / frames
        );
    }
}

fn command_tag(cmd: &DrawCmd) -> &'static str {
    match cmd {
        DrawCmd::Fill { shape, .. } => match shape {
            Shape::Rect { radius, .. } if *radius > 0.0 => "fr",
            Shape::Rect { .. } => "f",
            Shape::Circle { .. } => "fc",
            Shape::Ellipse { .. } => "fe",
            Shape::Line { .. } => "fl",
            Shape::Polyline { .. } => "fp",
        },
        DrawCmd::Stroke { shape, .. } => match shape {
            Shape::Rect { radius, .. } if *radius > 0.0 => "sr",
            Shape::Rect { .. } => "s",
            Shape::Circle { .. } => "sc",
            Shape::Ellipse { .. } => "se",
            Shape::Line { .. } => "sl",
            Shape::Polyline { .. } => "sp",
        },
        DrawCmd::PushAlpha(_) => "a+",
        DrawCmd::PopAlpha => "a-",
        DrawCmd::Clear(_) => "c",
        DrawCmd::Image { .. } => "i",
        DrawCmd::Text { .. } => "t",
        DrawCmd::TextCentered { .. } => "tc",
        DrawCmd::TextInBox { .. } => "tb",
    }
}

fn push_run(out: &mut Vec<String>, tag: &str, count: usize) {
    if count > 1 {
        out.push(format!("{tag}*{count}"));
    } else {
        out.push(tag.to_string());
    }
}

fn command_sequence(dl: &DrawList) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut last: Option<&'static str> = None;
    let mut count = 0usize;
    for cmd in dl.ordered() {
        let tag = command_tag(cmd);
        if last == Some(tag) {
            count += 1;
        } else {
            if let Some(previous) = last {
                push_run(&mut out, previous, count);
            }
            last = Some(tag);
            count = 1;
        }
    }
    if let Some(previous) = last {
        push_run(&mut out, previous, count);
    }
    out.join(" ")
}

/// 走一遍生产帧顺序并返回各段耗时；预热帧也走同一路径（只丢弃统计），保证字体/图片/
/// 目标缓冲缓存已在测量前建立。
fn measure_frame(
    rt: &mut Runtime,
    buf: &mut [u8],
    width: u32,
    height: u32,
    engine: &mut DWriteEngine,
    view: View,
) -> (FrameTimes, CanvasTiming) {
    let mut sample = FrameTimes::default();

    let start = Instant::now();
    let mut target = DibTarget::new(&mut *buf, width, height);
    let mut canvas = target.make_canvas(engine, view.dpi);
    sample.setup = elapsed_ms(start);

    let start = Instant::now();
    rt.frame();
    sample.frame = elapsed_ms(start);

    let start = Instant::now();
    rt.render();
    sample.render = elapsed_ms(start);

    let start = Instant::now();
    canvas.clear_rect(0.0, 0.0, view.w, view.h);
    sample.clear = elapsed_ms(start);

    let start = Instant::now();
    let canvas_timing = {
        let mut timed = TimingCanvas::new(&mut *canvas);
        translate_offset(&rt.draw_list, &mut timed, view.scale, view.dx, view.dy);
        timed.finish()
    };
    sample.translate = elapsed_ms(start);
    sample.cmds = rt.draw_list.cmds().len();

    drop(canvas);
    drop(target);

    let start = Instant::now();
    swizzle_rb_inplace(buf);
    sample.swizzle = elapsed_ms(start);

    (sample, canvas_timing)
}

fn same_region(a: ScreenRect, b: ScreenRect) -> bool {
    a.x == b.x && a.y == b.y && a.w == b.w && a.h == b.h
}

fn usage() -> &'static str {
    "用法：desktop_pet_cost_probe [active|idle] [--warmup <帧>] [--frames <帧>] [--trace-images] [--cmd-hist] [--fx]；请在 main/ 下运行。"
}

fn run() -> Result<(), String> {
    let options = parse_options()?;
    if !Path::new("assets/Keyboard").is_dir() {
        return Err(format!(
            "找不到桌宠资产目录 assets/Keyboard；cwd 必须是 main/（当前 {}）。{}",
            env::current_dir()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|_| "无法读取 cwd".to_string()),
            usage()
        ));
    }

    let screen = virtual_screen();
    let dpi = dpi_scale();
    if !dpi.is_finite() || dpi <= 0.0 {
        return Err(format!("DPI 非法：{dpi}"));
    }

    let mut cfg = Config::default();
    cfg.virtual_keyboard.enabled = true;
    cfg.keyboard_pet.enabled = true;
    cfg.live.mode = LiveMode::Desktop;
    cfg.live.pos = [-1, -1];
    cfg.trail.trail_enabled = options.fx;
    cfg.trail.hover_enabled = options.fx;
    cfg.trail.ripple_enabled = options.fx;
    if options.fx {
        for binding in cfg.trail.ripple_bindings.values_mut() {
            binding.enabled = true;
        }
    }
    cfg.key_display.enabled = false;
    cfg.drawing.enabled = false;

    let mut rt = Runtime::new(cfg);
    rt.set_screen(screen);
    rt.drawing.set_ui_scale(dpi);
    rt.prepare_keyboard_pet_skin();
    if !options.fx && !rt.overlay_content_is_pet_only() {
        return Err(
            "当前配置下覆盖层不只有键盘桌宠（overlay_content_is_pet_only=false）；本探针只量纯桌面桌宠"
                .to_string(),
        );
    }
    let pet_bounds = rt
        .keyboard_pet
        .content_bounds(&rt.config)
        .ok_or_else(|| "桌宠没有内容（皮肤未载入或目标矩形退化）".to_string())?;
    let region = rt.overlay_content_region();
    if options.fx {
        if !same_region(region, screen) {
            return Err(format!(
                "--fx 期望整屏内容区 ({},{},{},{})，实际 ({},{},{},{})",
                screen.x,
                screen.y,
                screen.w,
                screen.h,
                region.x,
                region.y,
                region.w,
                region.h
            ));
        }
    } else if !same_region(region, pet_bounds) {
        return Err(format!(
            "覆盖层内容区 ({},{},{},{}) 不是桌宠 content_bounds ({},{},{},{})",
            region.x,
            region.y,
            region.w,
            region.h,
            pet_bounds.x,
            pet_bounds.y,
            pet_bounds.w,
            pet_bounds.h
        ));
    }
    if region.w <= 0 || region.h <= 0 {
        return Err(format!("桌宠内容区非法：{}x{}", region.w, region.h));
    }
    let width = u32::try_from(region.w).map_err(|_| format!("桌宠内容区宽度非法：{}", region.w))?;
    let height =
        u32::try_from(region.h).map_err(|_| format!("桌宠内容区高度非法：{}", region.h))?;
    let buffer_len = (width as usize)
        .checked_mul(height as usize)
        .and_then(|n| n.checked_mul(4))
        .ok_or_else(|| "桌宠内容区过大，无法分配 DIB".to_string())?;
    let mut buf = vec![0_u8; buffer_len];

    let scale = 1.0 / dpi;
    let view = View {
        dpi,
        scale,
        dx: -(region.x as f32) * scale,
        dy: -(region.y as f32) * scale,
        w: region.w as f32 * scale,
        h: region.h as f32 * scale,
    };
    let mut engine = DWriteEngine::new();
    engine.set_scale(dpi);

    let out_dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("temp")
        .join("desktop_pet_cost_probe");
    fs::create_dir_all(&out_dir)
        .map_err(|e| format!("创建输出目录 {} 失败：{e}", out_dir.display()))?;

    println!(
        "E1 纯桌面成本探针（离屏）：scenario={} warmup={} frames={} 节拍={}ms 鼠标特效={}",
        options.scenario.name(),
        options.warmup,
        options.frames,
        FRAME_INTERVAL_MS,
        if options.fx { "on（trail+hover+click）" } else { "off" }
    );
    println!(
        "  屏幕 {}x{}+{}+{}；DPI {:.3}；内容区 {}x{}+{}+{}；DIB {} KiB",
        screen.w,
        screen.h,
        screen.x,
        screen.y,
        dpi,
        region.w,
        region.h,
        region.x,
        region.y,
        buffer_len as f64 / 1024.0
    );
    println!(
        "  口径：生产 Runtime+DibTarget+DWriteEngine+translate_offset；frame→render→clear→translate→换序；\
         不含 UpdateLayeredWindow/覆盖层发布；计时不含 sleep，Canvas 分类含每调用 Instant 开销。"
    );

    let mut input = InputSim::new(screen, options.fx);
    let session_start = Instant::now();
    let mut acc = TimingAccumulator::default();
    let mut image_trace = ImageTrace::default();
    let mut cmd_hist = CmdHist::default();
    let total_frames = options.warmup.saturating_add(options.frames);
    for frame_index in 0..total_frames {
        let target_ms = (frame_index as u64).saturating_mul(FRAME_INTERVAL_MS);
        let target_at = session_start + Duration::from_millis(target_ms);
        if let Some(wait) = target_at.checked_duration_since(Instant::now()) {
            if !wait.is_zero() {
                thread::sleep(wait);
            }
        }

        if options.scenario == Scenario::Active {
            let elapsed_ms = session_start.elapsed().as_millis() as u64;
            input.feed_due(&mut rt, elapsed_ms);
        }

        let timed = frame_index >= options.warmup;
        if timed {
            if !options.fx && !rt.overlay_content_is_pet_only() {
                return Err(format!(
                    "第 {frame_index} 帧：覆盖层不再只有桌宠（overlay_content_is_pet_only=false）"
                ));
            }
            let now_region = rt.overlay_content_region();
            if !same_region(region, now_region) {
                return Err(format!(
                    "第 {frame_index} 帧内容区改变：期望 ({},{},{},{})，实际 ({},{},{},{})",
                    region.x,
                    region.y,
                    region.w,
                    region.h,
                    now_region.x,
                    now_region.y,
                    now_region.w,
                    now_region.h
                ));
            }
        }

        let (sample, canvas_timing) =
            measure_frame(&mut rt, &mut buf, width, height, &mut engine, view);
        if options.trace_images {
            image_trace.record(collect_image_trace(&rt, view), timed);
        }
        if options.cmd_hist {
            cmd_hist.record(&rt.draw_list, timed);
        }
        if timed {
            acc.push(sample, canvas_timing);
        }

        if options.warmup > 0 && frame_index + 1 == options.warmup {
            if !options.fx && !rt.overlay_content_is_pet_only() {
                return Err("预热结束后覆盖层不再只有桌宠".to_string());
            }
            let after = rt.overlay_content_region();
            if !same_region(region, after) {
                return Err(format!(
                    "预热结束后内容区改变：期望 ({},{},{},{})，实际 ({},{},{},{})",
                    region.x, region.y, region.w, region.h, after.x, after.y, after.w, after.h
                ));
            }
        }
    }

    if acc.frames.len() != options.frames {
        return Err(format!(
            "计时帧数异常：期望 {}，实际 {}",
            options.frames,
            acc.frames.len()
        ));
    }

    let frames = acc.frames.len() as f64;
    let mean_setup = acc.frames.iter().map(|f| f.setup).sum::<f64>() / frames;
    let mean_frame = acc.frames.iter().map(|f| f.frame).sum::<f64>() / frames;
    let mean_render = acc.frames.iter().map(|f| f.render).sum::<f64>() / frames;
    let mean_clear = acc.frames.iter().map(|f| f.clear).sum::<f64>() / frames;
    let mean_translate = acc.frames.iter().map(|f| f.translate).sum::<f64>() / frames;
    let mean_swizzle = acc.frames.iter().map(|f| f.swizzle).sum::<f64>() / frames;
    let mean_total = acc.totals.iter().sum::<f64>() / frames;
    let mean_cmds = acc.frames.iter().map(|f| f.cmds as f64).sum::<f64>() / frames;

    let mut sorted_totals = acc.totals.clone();
    sorted_totals.sort_by(|a, b| a.total_cmp(b));
    let median_total = percentile(&sorted_totals, 0.50);
    let p95_total = percentile(&sorted_totals, 0.95);

    let mut cat_mean_ms = [0.0_f64; CAT_COUNT];
    let mut cat_calls_mean = [0.0_f64; CAT_COUNT];
    for index in 0..CAT_COUNT {
        cat_mean_ms[index] = acc.cat_ns[index] as f64 / frames / 1_000_000.0;
        cat_calls_mean[index] = acc.cat_calls[index] as f64 / frames;
    }
    let canvas_mean_ms = cat_mean_ms.iter().sum::<f64>();
    let core_pct_30fps = mean_total * 30.0 / 10.0;

    // 截图：在最后一帧 DrawList 的同一时刻，用不透明底色重画一张，避免带 alpha 的换序
    // 缓冲看起来像黑底/花屏；这里不参与任何计时。
    let shot_path = out_dir.join(format!("{}.png", options.scenario.name()));
    let mut shot_buf = vec![0_u8; buffer_len];
    for px in shot_buf.chunks_exact_mut(4) {
        px.copy_from_slice(&SHOT_BG);
    }
    {
        let mut target = DibTarget::new(&mut shot_buf, width, height);
        let mut canvas = target.make_canvas(&mut engine, dpi);
        translate_offset(&rt.draw_list, &mut *canvas, view.scale, view.dx, view.dy);
    }
    write_png(&shot_path, width, height, &shot_buf)?;

    println!(
        "  阶段均值（ms/帧）：画布创建 {:.3} | 帧推进 {:.3} | 绘制表 {:.3} | 清屏 {:.3} | \
         翻译光栅 {:.3} | R/B 换序 {:.3} | 合计 {:.3}",
        mean_setup, mean_frame, mean_render, mean_clear, mean_translate, mean_swizzle, mean_total
    );
    println!(
        "  合计中位 {:.3} ms，p95 {:.3} ms；按 30fps 折算 {:.1}% 单核（离屏，不含窗口呈现）",
        median_total, p95_total, core_pct_30fps
    );
    println!(
        "  Canvas 分类合计 {:.3} ms/帧（与翻译光栅差 {:.3} ms，含图像准备/缓存转换与遍历等 Canvas 外开销）；平均指令 {:.1} 条",
        canvas_mean_ms,
        mean_translate - canvas_mean_ms,
        mean_cmds
    );
    println!(
        "  E1_SHOT scenario={} path={}",
        options.scenario.name(),
        shot_path.display()
    );
    if options.trace_images {
        let trace_frames = image_trace.frames.max(1) as f64;
        println!(
            "E1_IMGTRACE scenario={} frames={} rows_mean={:.1} unique_mean={:.1} \
             new_keys_mean={:.1} new_sources_mean={:.1} prescale_keys_mean={:.1} \
             transient_keys_mean={:.1}",
            options.scenario.name(),
            image_trace.frames,
            image_trace.rows as f64 / trace_frames,
            image_trace.unique_keys as f64 / trace_frames,
            image_trace.new_keys as f64 / trace_frames,
            image_trace.new_sources as f64 / trace_frames,
            image_trace.prescale_keys as f64 / trace_frames,
            image_trace.transient_keys as f64 / trace_frames
        );
        let (img_bytes, scale_bytes) = cache_bytes();
        println!(
            "  图像缓存实占：IMG_CACHE={} bytes，SCALE_CACHE={} bytes（末帧位图明细如下）",
            img_bytes, scale_bytes
        );
        for row in &image_trace.last {
            println!(
                "E1_IMAGE idx={} src={}x{} dst={}x{}+{}+{} nearest={} angle={:.3} \
                 prescale={} strong={} new_key={} new_src={}",
                row.idx,
                row.src_w,
                row.src_h,
                row.w,
                row.h,
                row.x,
                row.y,
                row.nearest,
                row.angle,
                row.prescale,
                row.strong,
                row.new_key,
                row.src_new
            );
        }
    }

    let mut cat_parts = Vec::with_capacity(CAT_COUNT * 2);
    for (index, name) in CAT_NAMES.iter().enumerate() {
        cat_parts.push(format!("{name}_ms={:.3}", cat_mean_ms[index]));
        cat_parts.push(format!("{name}_calls={:.1}", cat_calls_mean[index]));
    }
    println!(
        "E1_CATS scenario={} {}",
        options.scenario.name(),
        cat_parts.join(" ")
    );
    println!(
        "E1_RESULT scenario={} region={}x{}+{}+{} dpi={:.3} warmup={} frames={} pacing_ms={} \
         setup_ms={:.3} frame_ms={:.3} render_ms={:.3} clear_ms={:.3} translate_ms={:.3} \
         swizzle_ms={:.3} canvas_ms={:.3} total_mean_ms={:.3} total_median_ms={:.3} \
         total_p95_ms={:.3} core30_pct={:.1} cmds_mean={:.1}",
        options.scenario.name(),
        region.w,
        region.h,
        region.x,
        region.y,
        dpi,
        options.warmup,
        options.frames,
        FRAME_INTERVAL_MS,
        mean_setup,
        mean_frame,
        mean_render,
        mean_clear,
        mean_translate,
        mean_swizzle,
        canvas_mean_ms,
        mean_total,
        median_total,
        p95_total,
        core_pct_30fps,
        mean_cmds
    );

    if options.cmd_hist {
        cmd_hist.print(options.scenario.name());
        println!(
            "E1_CMDSEQ scenario={} seq={}",
            options.scenario.name(),
            command_sequence(&rt.draw_list)
        );
    }

    Ok(())
}

fn percentile(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let rank = ((sorted.len() - 1) as f64 * p).round() as usize;
    sorted[rank.min(sorted.len() - 1)]
}

fn write_png(path: &Path, width: u32, height: u32, rgba: &[u8]) -> Result<(), String> {
    let file =
        fs::File::create(path).map_err(|e| format!("创建 PNG {} 失败：{e}", path.display()))?;
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder
        .write_header()
        .map_err(|e| format!("写 PNG 头 {} 失败：{e}", path.display()))?;
    writer
        .write_image_data(rgba)
        .map_err(|e| format!("写 PNG 数据 {} 失败：{e}", path.display()))?;
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("[E1] {error}");
        std::process::exit(1);
    }
}
