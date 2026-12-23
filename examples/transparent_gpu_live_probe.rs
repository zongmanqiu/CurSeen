//! 隔离透明 GPU 直播小窗探针：复用 `platform::gpu_sprite::SpriteRenderer` 把 `DrawList`
//! 直接画进 DComp 合成交换链的预乘 alpha 后缓冲并 `Present`，无每帧整帧 GPU→CPU 回读。
//!
//! 默认显示自包含透明测试卡（半透明渐变、透明孔、锐利描边/文字、运动色块），便于用
//! OBS/抓屏核验透明与合成；`build_test_card` 是替换为真实 DrawList 的唯一接缝。
//! 窗口为非 toolwindow 的普通 `WS_POPUP` 顶层窗，默认不加 topmost/noactivate/layered/
//! click-through，均可用 CLI 显式打开。
//!
//! 跑法（在 `main/` 下）：
//! `cargo run --release --example transparent_gpu_live_probe -- --seconds 10 --stats-file ../temp/gpu_live_stats.json --ready-file ../temp/gpu_live_ready.txt`
//! 真实桌宠对照：`--runtime [--active] [--fx]`，窗口/视口取 `Runtime::overlay_content_region()`，
//! 画 `runtime.draw_list`（与 `windui_dcomp_live_probe::LivePet` 同口径）。

use std::error::Error;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::str::FromStr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use curseen_ui::core::color::Argb;
use curseen_ui::core::config::{Config, LiveMode};
use curseen_ui::core::draw::DrawList;
use curseen_ui::core::events::{InputEvent, KeyCode, Modifiers};
use curseen_ui::core::geometry::{Point, Rect as CoreRect, ScreenRect};
use curseen_ui::core::image::RgbaBitmap;
use curseen_ui::platform::display::{dpi_scale, virtual_screen};
use curseen_ui::platform::gpu_sprite::{GpuFrameView, SpriteRenderer};
use curseen_ui::runtime::layer::LiveTarget;
use curseen_ui::runtime::Runtime;
use windows::core::{IUnknown, Interface, PCSTR, PCWSTR};
use windows::Win32::Foundation::{HMODULE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL_10_1, D3D_FEATURE_LEVEL_11_0,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION, ID3D11Device,
    ID3D11DeviceContext, ID3D11DepthStencilView, ID3D11RenderTargetView, ID3D11Texture2D,
};
use windows::Win32::Graphics::DirectComposition::{
    DCompositionCreateDevice, IDCompositionDevice, IDCompositionTarget, IDCompositionVisual,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    IDXGIDevice, IDXGIFactory2, IDXGISwapChain1, DXGI_PRESENT, DXGI_SCALING_STRETCH,
    DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL, DXGI_USAGE_RENDER_TARGET_OUTPUT,
};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, PeekMessageW,
    RegisterClassExW, ShowWindow, TranslateMessage, WINDOW_EX_STYLE, WNDCLASSEXW, MSG, PM_REMOVE,
    SW_SHOW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

type ProbeResult<T> = Result<T, Box<dyn Error>>;

const CLASS_NAME: &str = "CurSeenTransparentGpuLiveProbe";
const READBACK_COUNT: u64 = 0;
const WM_DESTROY: u32 = 0x0002;
const WM_CLOSE: u32 = 0x0010;

static CLOSED: AtomicBool = AtomicBool::new(false);

struct ComGuard(bool);

impl ComGuard {
    fn init() -> Self {
        // SAFETY: COM 在当前线程初始化一次；返回码决定是否需要在 Drop 配对释放。
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        Self(hr.is_ok())
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: 与 init 的 CoInitializeEx 在同一线程配对。
            unsafe { CoUninitialize() };
        }
    }
}

struct Args {
    runtime: bool,
    /// 真实产品直播目标：live DrawList + LiveTarget 的紧致包围盒，而不是整块桌面覆盖层。
    live: bool,
    active: bool,
    fx: bool,
    seconds: f64,
    width: u32,
    height: u32,
    x: i32,
    y: i32,
    interval_ms: u64,
    topmost: bool,
    no_activate: bool,
    layered: bool,
    click_through: bool,
    title: String,
    ready_file: Option<PathBuf>,
    stats_file: Option<PathBuf>,
}

impl Default for Args {
    fn default() -> Self {
        Self {
            runtime: false,
            live: false,
            active: false,
            fx: false,
            seconds: 10.0,
            width: 480,
            height: 320,
            x: 120,
            y: 120,
            interval_ms: 33,
            topmost: false,
            no_activate: false,
            layered: false,
            click_through: false,
            title: "CurSeen Transparent GPU Live Probe".to_string(),
            ready_file: None,
            stats_file: None,
        }
    }
}

struct Stats {
    mode: &'static str,
    frames: u64,
    elapsed_ms: u128,
    width: u32,
    height: u32,
    readback_count: u64,
    present_p50_ms: f64,
    present_p95_ms: f64,
    present_p99_ms: f64,
    present_max_ms: f64,
    total_batches: u64,
    total_quads: u64,
    error: Option<String>,
}

struct DcompWindow {
    hwnd: HWND,
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    swapchain: IDXGISwapChain1,
    _dcomp: IDCompositionDevice,
    _target: IDCompositionTarget,
    _visual: IDCompositionVisual,
    sprite: SpriteRenderer,
    width: u32,
    height: u32,
}

/// 真实桌宠 Runtime 源：配置与 `windui_dcomp_live_probe::LivePet` 对齐，
/// 同样画 `runtime.draw_list`，因此命令集合与 GPU SpriteRenderer 兼容。
struct LiveRuntime {
    runtime: Runtime,
    active: bool,
    screen: ScreenRect,
    next_tick: u64,
    view: GpuFrameView,
    live: bool,
    region: ScreenRect,
}

impl LiveRuntime {
    fn new(active: bool, fx: bool, live: bool) -> ProbeResult<Self> {
        if !Path::new("assets/Keyboard").is_dir() {
            return Err(boxed_error("找不到桌宠资产目录 assets/Keyboard；cwd 必须是 main/"));
        }
        let screen = virtual_screen();
        let dpi = dpi_scale();
        if !dpi.is_finite() || dpi <= 0.0 {
            return Err(boxed_error(format!("DPI 非法：{dpi}")));
        }
        let mut config = Config::default();
        config.virtual_keyboard.enabled = true;
        config.keyboard_pet.enabled = true;
        config.live.mode = if live {
            LiveMode::Window
        } else {
            LiveMode::Desktop
        };
        config.live.pos = [-1, -1];
        config.trail.trail_enabled = fx;
        config.trail.hover_enabled = fx;
        config.trail.ripple_enabled = fx;
        if fx {
            for binding in config.trail.ripple_bindings.values_mut() {
                binding.enabled = true;
            }
        }
        config.key_display.enabled = false;
        config.drawing.enabled = false;

        let mut runtime = Runtime::new(config);
        runtime.set_screen(screen);
        runtime.drawing.set_ui_scale(dpi);
        runtime.prepare_keyboard_pet_skin();
        let region = if live {
            runtime.frame();
            runtime.render();
            let (bx, by, bw, bh) = LiveTarget::VirtualKeyboard
                .content_bounds(&runtime)
                .ok_or_else(|| boxed_error("直播目标没有紧致包围盒"))?;
            ScreenRect {
                x: bx.round() as i32,
                y: by.round() as i32,
                w: bw.round() as i32,
                h: bh.round() as i32,
            }
        } else {
            let r = runtime.overlay_content_region();
            if !fx && !runtime.overlay_content_is_pet_only() {
                return Err(boxed_error("桌面模式要求覆盖层只有键盘桌宠"));
            }
            r
        };
        if region.w <= 0 || region.h <= 0 {
            return Err(boxed_error("桌宠内容区非法"));
        }
        let view = GpuFrameView::new(dpi, 1.0 / dpi, (region.x as f32, region.y as f32));
        Ok(Self {
            runtime,
            active,
            screen,
            next_tick: 0,
            view,
            live,
            region,
        })
    }

    fn step(&mut self, elapsed_ms: u64) {
        if self.active {
            while self.next_tick.saturating_mul(16) <= elapsed_ms {
                let i = self.next_tick;
                let time_ms = i.saturating_mul(16);
                let phase = i as f64 * 0.06;
                let x = (self.screen.x as f64
                    + self.screen.w as f64 * 0.5
                    + phase.cos() * self.screen.w as f64 * 0.35)
                    .round() as i32;
                let y = (self.screen.y as f64
                    + self.screen.h as f64 * 0.5
                    + phase.sin() * self.screen.h as f64 * 0.28)
                    .round() as i32;
                self.runtime.feed(InputEvent::MouseMove { x, y, time_ms });
                if i % 8 == 0 {
                    let key = match (i / 8) % 4 {
                        0 => KeyCode::Char('a'),
                        1 => KeyCode::Char('s'),
                        2 => KeyCode::Char('d'),
                        _ => KeyCode::Char('w'),
                    };
                    if (i / 8) % 2 == 0 {
                        self.runtime.feed(InputEvent::KeyDown {
                            key,
                            mods: Modifiers::default(),
                            repeated: false,
                            time_ms,
                        });
                    } else {
                        self.runtime.feed(InputEvent::KeyUp {
                            key,
                            mods: Modifiers::default(),
                            time_ms,
                        });
                    }
                }
                self.next_tick = self.next_tick.saturating_add(1);
            }
        }
        self.runtime.frame();
        self.runtime.render();
    }
}

enum FrameSource {
    TestCard {
        gradient: Rc<RgbaBitmap>,
        view: GpuFrameView,
    },
    Runtime(LiveRuntime),
}

impl FrameSource {
    fn view(&self) -> &GpuFrameView {
        match self {
            Self::TestCard { view, .. } => view,
            Self::Runtime(live) => &live.view,
        }
    }
}

impl Drop for DcompWindow {
    fn drop(&mut self) {
        // SAFETY: hwnd 由本结构创建且尚未销毁；DestroyWindow 同步投递销毁消息。
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

unsafe extern "system" fn wnd_proc(
    _hwnd: HWND,
    msg: u32,
    _wparam: WPARAM,
    _lparam: LPARAM,
) -> LRESULT {
    if msg == WM_CLOSE || msg == WM_DESTROY {
        CLOSED.store(true, Ordering::Relaxed);
        return LRESULT(0);
    }
    // SAFETY: 其余消息原样交给系统默认过程；参数均由系统传入。
    unsafe { DefWindowProcW(_hwnd, msg, _wparam, _lparam) }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn boxed_error(message: impl Into<String>) -> Box<dyn Error> {
    Box::new(io::Error::new(io::ErrorKind::Other, message.into()))
}

fn parse_args() -> ProbeResult<Args> {
    let mut args = Args::default();
    let mut it = std::env::args().skip(1);
    while let Some(flag) = it.next() {
        match flag.as_str() {
            "--runtime" => args.runtime = true,
            "--live" => args.live = true,
            "--active" => args.active = true,
            "--fx" => args.fx = true,
            "--topmost" => args.topmost = true,
            "--no-activate" => args.no_activate = true,
            "--layered" => args.layered = true,
            "--click-through" => args.click_through = true,
            "--help" | "-h" => {
                println!(
                    "transparent_gpu_live_probe: [--runtime] [--active] [--fx] [--seconds N]\n\
                     \x20 [--width N] [--height N] [--x N] [--y N] [--interval-ms N]\n\
                     \x20 [--title T] [--ready-file PATH] [--stats-file PATH]\n\
                     \x20 [--topmost] [--no-activate] [--layered] [--click-through]"
                );
                std::process::exit(0);
            }
            other => {
                let value = it
                    .next()
                    .ok_or_else(|| boxed_error(format!("{other} 缺少参数")))?;
                match other {
                    "--seconds" => args.seconds = parse_value(other, &value)?,
                    "--width" => args.width = parse_value(other, &value)?,
                    "--height" => args.height = parse_value(other, &value)?,
                    "--x" => args.x = parse_value(other, &value)?,
                    "--y" => args.y = parse_value(other, &value)?,
                    "--interval-ms" => args.interval_ms = parse_value(other, &value)?,
                    "--title" => args.title = value,
                    "--ready-file" => args.ready_file = Some(PathBuf::from(value)),
                    "--stats-file" => args.stats_file = Some(PathBuf::from(value)),
                    _ => return Err(boxed_error(format!("未知参数: {other}"))),
                }
            }
        }
    }
    if args.width == 0 || args.height == 0 {
        return Err(boxed_error("--width/--height 必须为正数"));
    }
    if !args.seconds.is_finite() || args.seconds < 0.0 {
        return Err(boxed_error("--seconds 必须是非负有限数"));
    }
    Ok(args)
}

fn parse_value<T: FromStr>(flag: &str, value: &str) -> ProbeResult<T> {
    value
        .parse::<T>()
        .map_err(|_| boxed_error(format!("{flag} 不是有效数值: {value}")))
}

fn gradient_with_hole(size: u32) -> ProbeResult<Rc<RgbaBitmap>> {
    let mut rgba = vec![0u8; (size as usize) * (size as usize) * 4];
    let half = size as f32 * 0.5;
    let hole_r = size as f32 * 0.18;
    for y in 0..size {
        for x in 0..size {
            let fx = x as f32 / size as f32;
            let fy = y as f32 / size as f32;
            let dist = (x as f32 + 0.5 - half).hypot(y as f32 + 0.5 - half);
            let outside_hole = ((dist - hole_r) / 2.0).clamp(0.0, 1.0);
            let alpha = ((50.0 + 155.0 * (0.6 * fx + 0.4 * fy)) * outside_hole).round() as u8;
            let i = ((y * size + x) * 4) as usize;
            rgba[i] = (40.0 + 190.0 * fx).round() as u8;
            rgba[i + 1] = (215.0 - 95.0 * fy).round() as u8;
            rgba[i + 2] = (255.0 - 150.0 * fx).round() as u8;
            rgba[i + 3] = alpha;
        }
    }
    RgbaBitmap::new(size, size, rgba)
        .map(Rc::new)
        .ok_or_else(|| boxed_error("渐变测试位图创建失败"))
}

/// 替换为真实 DrawList 的唯一接缝；输出坐标为窗口内物理像素（view 为 dpi=scale=1 单位映射）。
fn build_test_card(
    width: u32,
    height: u32,
    time_s: f32,
    gradient: &Rc<RgbaBitmap>,
) -> DrawList {
    let w = width as f32;
    let h = height as f32;
    let margin = 14.0_f32;
    let mut list = DrawList::new();

    list.image(
        Rc::clone(gradient),
        CoreRect::new(margin, margin, w - 2.0 * margin, h - 2.0 * margin),
        1.0,
    );
    // 锐利白色边框与刻度线：验证半透明背景上的硬边。
    list.stroke_rect(
        CoreRect::new(margin, margin, w - 2.0 * margin, h - 2.0 * margin),
        2.0,
        Argb::new(255, 255, 255, 255),
    );
    for i in 1..4 {
        let x = margin + (w - 2.0 * margin) * i as f32 / 4.0;
        list.fill_rect(CoreRect::new(x - 0.5, margin, 1.0, 8.0), Argb::new(255, 255, 255, 230));
    }
    // 静态文字只栅格化一次并被 SpriteRenderer 的标签缓存命中。
    list.text_in_box(
        CoreRect::new(margin + 8.0, margin + 6.0, w - 2.0 * margin - 16.0, 26.0),
        "GPU DCOMP ALPHA TEST",
        18.0,
        Argb::new(255, 255, 255, 255),
        None,
    );
    list.text_in_box(
        CoreRect::new(margin + 8.0, margin + 30.0, w - 2.0 * margin - 16.0, 18.0),
        "gradient / transparent hole / sharp text",
        11.0,
        Argb::new(255, 255, 255, 235),
        None,
    );
    // 运动色块与半透明圆、凸多边形：覆盖 Fill/alpha 栈/SDF/三角扇路径。
    let travel = (w - 2.0 * margin - 56.0).max(1.0);
    let bx = margin + 8.0 + (0.5 + 0.5 * (time_s * 0.9).sin()) * travel;
    let by = h - margin - 46.0;
    list.fill_rect(CoreRect::new(bx, by, 48.0, 36.0), Argb::new(255, 220, 40, 235));
    list.stroke_rect(CoreRect::new(bx, by, 48.0, 36.0), 2.0, Argb::new(20, 20, 20, 255));
    list.push_alpha(0.45);
    list.fill_circle(Point::new(w - margin - 34.0, h - margin - 34.0), 20.0, Argb::new(255, 60, 120, 255));
    list.pop_alpha();
    list.fill_polygon(
        &[
            Point::new(margin + 16.0, h - margin - 16.0),
            Point::new(margin + 44.0, h - margin - 16.0),
            Point::new(margin + 30.0, h - margin - 44.0),
        ],
        Argb::new(80, 255, 160, 220),
    );
    list
}

fn make_device_and_renderer() -> ProbeResult<(ID3D11Device, ID3D11DeviceContext, SpriteRenderer)> {
    let targets = [
        (D3D_FEATURE_LEVEL_11_0, c"vs_5_0", c"ps_5_0"),
        (D3D_FEATURE_LEVEL_10_1, c"vs_4_0", c"ps_4_0"),
    ];
    let mut first_error = String::new();
    for (level, vs, ps) in targets {
        let mut dev = None;
        let mut ctx = None;
        let levels = [level];
        // SAFETY: device/context 由返回的接口持有；levels 在调用期间有效。
        let created = unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                Some(&levels),
                D3D11_SDK_VERSION,
                Some(&mut dev),
                None,
                Some(&mut ctx),
            )
        };
        if let Err(err) = created {
            if first_error.is_empty() {
                first_error = format!("D3D11CreateDevice: {err}");
            }
            continue;
        }
        if let (Some(device), Some(context)) = (dev, ctx) {
            match SpriteRenderer::create_for_device(
                &device,
                PCSTR(vs.as_ptr().cast()),
                PCSTR(ps.as_ptr().cast()),
                1.0,
            ) {
                Ok(sprite) => return Ok((device, context, sprite)),
                Err(err) => {
                    if first_error.is_empty() {
                        first_error = format!("着色器编译: {err}");
                    }
                }
            }
        }
    }
    Err(boxed_error(format!("D3D11 初始化失败：{first_error}")))
}

fn create_window(args: &Args) -> ProbeResult<DcompWindow> {
    let class_w = wide(CLASS_NAME);
    let title_w = wide(&args.title);
    let mut ex_bits = 0u32;
    if args.topmost {
        ex_bits |= WS_EX_TOPMOST.0;
    }
    if args.no_activate {
        ex_bits |= WS_EX_NOACTIVATE.0;
    }
    if args.layered {
        ex_bits |= WS_EX_LAYERED.0;
    }
    if args.click_through {
        ex_bits |= WS_EX_TRANSPARENT.0;
    }

    // SAFETY: 窗口、设备、交换链与 DComp 视觉树均在当前线程创建并持有于返回的 DcompWindow。
    unsafe {
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wnd_proc),
            lpszClassName: PCWSTR(class_w.as_ptr()),
            ..Default::default()
        };
        let _ = RegisterClassExW(&wc);

        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(ex_bits),
            PCWSTR(class_w.as_ptr()),
            PCWSTR(title_w.as_ptr()),
            WS_POPUP,
            args.x,
            args.y,
            args.width as i32,
            args.height as i32,
            None,
            None,
            None,
            Some(std::ptr::null()),
        )?;

        let (device, context, sprite) = make_device_and_renderer()?;
        let dxgi_device: IDXGIDevice = device.cast()?;
        let adapter = dxgi_device.GetAdapter()?;
        let factory: IDXGIFactory2 = adapter.GetParent()?;
        let desc = DXGI_SWAP_CHAIN_DESC1 {
            Width: args.width,
            Height: args.height,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            Stereo: false.into(),
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 2,
            Scaling: DXGI_SCALING_STRETCH,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
            AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
            Flags: 0,
        };
        let swapchain: IDXGISwapChain1 =
            factory.CreateSwapChainForComposition(&device, &desc, None)?;
        let dcomp: IDCompositionDevice = DCompositionCreateDevice(&dxgi_device)?;
        let target: IDCompositionTarget = dcomp.CreateTargetForHwnd(hwnd, true)?;
        let visual: IDCompositionVisual = dcomp.CreateVisual()?;
        let content: IUnknown = swapchain.cast()?;
        visual.SetContent(&content)?;
        target.SetRoot(&visual)?;
        dcomp.Commit()?;
        sprite.configure(&context, args.width, args.height);
        let _ = ShowWindow(hwnd, SW_SHOW);

        Ok(DcompWindow {
            hwnd,
            device,
            context,
            swapchain,
            _dcomp: dcomp,
            _target: target,
            _visual: visual,
            sprite,
            width: args.width,
            height: args.height,
        })
    }
}

fn pump_messages() {
    let mut msg = MSG::default();
    while unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool() {
        unsafe {
            let _ = TranslateMessage(&msg);
            let _ = DispatchMessageW(&msg);
        }
    }
}

fn render_frame(
    win: &mut DcompWindow,
    list: &DrawList,
    view: &GpuFrameView,
) -> ProbeResult<(u32, u32, f64)> {
    // SAFETY: backbuffer/RTV 属于本窗口的 swapchain；Present 前解除绑定并释放引用。
    unsafe {
        let backbuffer: ID3D11Texture2D = win.swapchain.GetBuffer(0)?;
        let mut rtv: Option<ID3D11RenderTargetView> = None;
        win.device
            .CreateRenderTargetView(&backbuffer, None, Some(&mut rtv))?;
        let rtv = rtv.ok_or_else(|| boxed_error("CreateRenderTargetView 未返回视图"))?;
        win.context.ClearRenderTargetView(&rtv, &[0.0, 0.0, 0.0, 0.0]);
        win.context
            .OMSetRenderTargets(Some(&[Some(rtv.clone())]), None::<&ID3D11DepthStencilView>);
        let (batches, quads) = win.sprite.draw(
            &win.device,
            &win.context,
            list,
            view,
            win.width,
            win.height,
        )?;
        win.context
            .OMSetRenderTargets(None::<&[Option<ID3D11RenderTargetView>]>, None::<&ID3D11DepthStencilView>);
        drop(rtv);
        drop(backbuffer);
        let at = Instant::now();
        win.swapchain.Present(1, DXGI_PRESENT(0)).ok()?;
        Ok((batches, quads, at.elapsed().as_secs_f64() * 1000.0))
    }
}

fn percentile(sorted: &[f64], pct: usize) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let idx = ((sorted.len() - 1) * pct / 100).min(sorted.len() - 1);
    sorted[idx]
}

fn write_stats(path: &Path, stats: &Stats) -> ProbeResult<()> {
    let error = match &stats.error {
        Some(text) => format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\"")),
        None => "null".to_string(),
    };
    let json = format!(
        "{{\n  \"mode\": \"{}\",\n  \"frames\": {},\n  \"elapsed_ms\": {},\n  \"width\": {},\n  \"height\": {},\n  \"readback_count\": {},\n  \"present_p50_ms\": {:.3},\n  \"present_p95_ms\": {:.3},\n  \"present_p99_ms\": {:.3},\n  \"present_max_ms\": {:.3},\n  \"total_batches\": {},\n  \"total_quads\": {},\n  \"error\": {}\n}}\n",
        stats.mode,
        stats.frames,
        stats.elapsed_ms,
        stats.width,
        stats.height,
        stats.readback_count,
        stats.present_p50_ms,
        stats.present_p95_ms,
        stats.present_p99_ms,
        stats.present_max_ms,
        stats.total_batches,
        stats.total_quads,
        error
    );
    fs::write(path, json)?;
    Ok(())
}

fn run() -> ProbeResult<()> {
    let mut args = parse_args()?;
    if let Some(path) = &args.ready_file {
        let _ = fs::remove_file(path);
    }

    let _com = ComGuard::init();
    // SAFETY: DPI 感知是进程级设置，必须在任何窗口创建前调用。
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }

    let mut source = if args.runtime {
        let live = LiveRuntime::new(args.active, args.fx, args.live)?;
        let region = live.region;
        args.x = region.x;
        args.y = region.y;
        args.width = region.w.max(1) as u32;
        args.height = region.h.max(1) as u32;
        FrameSource::Runtime(live)
    } else {
        FrameSource::TestCard {
            gradient: gradient_with_hole(args.width.min(args.height).max(64))?,
            view: GpuFrameView::new(1.0, 1.0, (0.0, 0.0)),
        }
    };
    let mode = match &source {
        FrameSource::TestCard { .. } => "test_card",
        FrameSource::Runtime(live) => if live.live { "runtime_live" } else { "runtime" },
    };
    let view = *source.view();
    let mut win = create_window(&args)?;
    let interval = Duration::from_millis(args.interval_ms);
    let start = Instant::now();
    let mut present_ms = Vec::<f64>::new();
    let mut frames = 0_u64;
    let mut total_batches = 0_u64;
    let mut total_quads = 0_u64;
    let mut error: Option<String> = None;

    println!(
        "TRANSPARENT_GPU_START x={} y={} w={} h={} seconds={}",
        args.x, args.y, args.width, args.height, args.seconds
    );
    while !CLOSED.load(Ordering::Relaxed) {
        let frame_start = Instant::now();
        pump_messages();
        if CLOSED.load(Ordering::Relaxed) {
            break;
        }
        let owned: Option<DrawList>;
        let draw_list: &DrawList = match &mut source {
            FrameSource::TestCard { gradient, .. } => {
                owned = Some(build_test_card(
                    args.width,
                    args.height,
                    start.elapsed().as_secs_f32(),
                    gradient,
                ));
                owned.as_ref().ok_or_else(|| boxed_error("测试卡帧为空"))?
            }
            FrameSource::Runtime(live) => {
                live.step(start.elapsed().as_millis() as u64);
                if live.live {
                    &live.runtime.live_draw_list
                } else {
                    &live.runtime.draw_list
                }
            }
        };
        match render_frame(&mut win, draw_list, &view) {
            Ok((batches, quads, ms)) => {
                total_batches = total_batches.saturating_add(batches as u64);
                total_quads = total_quads.saturating_add(quads as u64);
                present_ms.push(ms);
                frames += 1;
                if frames == 1 {
                    if let Some(path) = &args.ready_file {
                        fs::write(
                            path,
                            format!("x={} y={} w={} h={}\n", args.x, args.y, args.width, args.height),
                        )?;
                    }
                }
            }
            Err(err) => {
                error = Some(err.to_string());
                break;
            }
        }
        if args.seconds > 0.0 && start.elapsed().as_secs_f64() >= args.seconds {
            break;
        }
        let elapsed = frame_start.elapsed();
        if elapsed < interval {
            std::thread::sleep(interval - elapsed);
        }
    }

    present_ms.sort_by(|a, b| a.total_cmp(b));
    let stats = Stats {
        mode,
        frames,
        elapsed_ms: start.elapsed().as_millis(),
        width: args.width,
        height: args.height,
        readback_count: READBACK_COUNT,
        present_p50_ms: percentile(&present_ms, 50),
        present_p95_ms: percentile(&present_ms, 95),
        present_p99_ms: percentile(&present_ms, 99),
        present_max_ms: present_ms.last().copied().unwrap_or(0.0),
        total_batches,
        total_quads,
        error: error.clone(),
    };
    println!(
        "TRANSPARENT_GPU_DONE frames={} elapsed_ms={} readback_count={}",
        stats.frames, stats.elapsed_ms, stats.readback_count
    );
    drop(win);
    if let Some(path) = &args.stats_file {
        write_stats(path, &stats)?;
    }
    if let Some(err) = error {
        return Err(boxed_error(err));
    }
    Ok(())
}

fn main() {
    if let Err(err) = run() {
        eprintln!("transparent_gpu_live_probe: {err}");
        std::process::exit(1);
    }
}
