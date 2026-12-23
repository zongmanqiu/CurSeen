//! E4 组合探针：真实 DrawList 的 D3D11 + DirectComposition 渲染，由 windui 的
//! `App::run()` 消息循环驱动（同一个线程上的分层透明输入窗与 DComp 视觉窗）。
//!
//! 它是 `dcomp_sprite_probe` 的过渡版本：渲染路径（LivePet → DrawList → SpriteRenderer →
//! DComp swapchain）来自 E3.3，节拍从手写 `PeekMessage` 循环改到 windui 的 `on_interval`。
//! 只验证“实际 DrawList 能否在同线程 windui 循环中持续呈现”，不是产品，也不是性能结论；
//! 产品桌面覆盖层和窗口源仍默认 CPU；浏览器源自 2026-12-18 起默认 GPU（`CURSEEN_BROWSER_GPU=0`
//! 可强制 CPU 回退），窗口源 GPU 仍需 `CURSEEN_LIVE_WINDOW_GPU=1` 显式开启。
//! `run_legacy` 保留旧手写循环以对照和回退。
//!
//! 启动时请沿用 `--layered --click-through`，让 DComp 视觉窗成为可穿透窗口；
//! windui 输入窗是透明的 layered 输入面（`click_through` 打开）。本探针暂不实现
//! 产品 MouseMode 三态的真实命中 mask。
//!
//! 跑法（在 `main/` 下）：
//! `cargo run --release --example windui_dcomp_live_probe -- --scenario active --fx --layered --click-through --frames 300`
//! `cargo run --release --example windui_dcomp_live_probe -- --frames 0 --ready-file temp/live_ready.txt`
//!
//! 参数沿用旧探针：`--scenario/--frames/--interval-ms/--ready-file/--snapshot-dir/
//! --snapshot-frame/--fx/--click-through/--layered/--nchit-through`；结束打印
//! `E4_LIVE_DONE ...`，首帧打印 `E4_LIVE_FIRST ...`。`--demand-schedule` 用
//! `Runtime::overlay_frame_demand()` 替代固定节拍（只用于 E5 成本探针，宿主仍以
//! `on_interval` 轮询，所以这里测到的是保守值）。
//! `E4_LIVE_DEMAND_DEBUG=1` 时打印前 12 帧的需求值（排查 16ms 动画节拍用）。
//! `--anim-cap-ms N`（必须与 `--demand-schedule` 同用）把小于 N 毫秒的
//! `FrameDemand::After(ms)` 抬到 N 毫秒；`Now`/`Idle` 不变。它只用于测量
//! E5 的连续动画抽帧收益，不是产品实现；当心它也会延迟非动画的短 After 需求。
//! `--feature-level 10.1` 是 E4 老机兼容试验：把 D3D11 设备限制到 FL10_1 并改用
//! `vs_4_0/ps_4_0`（默认 FL11/5_0）。用于没有旧机时验证低端 D3D11 路径能否创建、
//! 编译并正常绘制；不代表产品已经支持这类硬件。

use std::collections::HashMap;
use std::cell::RefCell;
use std::error::Error;
use std::ffi::c_void;
use std::fs;
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::str::FromStr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use curseen_ui::core::color::Argb;
use curseen_ui::core::config::{Config, LiveMode};
use curseen_ui::core::draw::{
    Blend as DrawBlend, BlendMode as DrawBlendMode, DrawCmd, DrawList, Paint as DrawPaint,
    Shape,
};
use curseen_ui::core::events::{InputEvent, KeyCode, Modifiers, MouseButton};
use curseen_ui::core::geometry::{Rect as CoreRect, ScreenRect};
use curseen_ui::core::image::RgbaBitmap;
use curseen_ui::platform::display::{dpi_scale, virtual_screen};
use curseen_ui::runtime::{FrameDemand, Runtime};
use curseen_ui::runtime::render::translate_offset;
use windui::geometry::{Color, Rect};
use windui::render::{DibTarget, RenderTarget};
use windui::spec::Align;
use windui::text::{DWriteEngine, TextEngine, TextStyle};
use windui::prelude::*;
use windows::core::{IUnknown, Interface, PCSTR, PCWSTR};
use windows::Win32::Foundation::{HMODULE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL_10_1, D3D_FEATURE_LEVEL_11_0,
    D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST, ID3DBlob, ID3DInclude,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, D3D11_BIND_SHADER_RESOURCE, D3D11_BIND_VERTEX_BUFFER, D3D11_BLEND_DESC,
    D3D11_BLEND_INV_SRC_ALPHA, D3D11_BLEND_ONE, D3D11_BLEND_OP_ADD, D3D11_BUFFER_DESC,
    D3D11_COLOR_WRITE_ENABLE_ALL, D3D11_COMPARISON_ALWAYS, D3D11_CPU_ACCESS_READ,
    D3D11_CPU_ACCESS_WRITE,
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_FILL_SOLID, D3D11_FILTER, D3D11_FILTER_MIN_MAG_MIP_LINEAR,
    D3D11_FILTER_MIN_MAG_MIP_POINT, D3D11_INPUT_ELEMENT_DESC, D3D11_INPUT_PER_VERTEX_DATA,
    D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_READ, D3D11_MAP_WRITE_DISCARD, D3D11_RASTERIZER_DESC,
    D3D11_RENDER_TARGET_BLEND_DESC, D3D11_SAMPLER_DESC, D3D11_SDK_VERSION, D3D11_SUBRESOURCE_DATA,
    D3D11_TEXTURE2D_DESC, D3D11_TEXTURE_ADDRESS_CLAMP, D3D11_USAGE_DYNAMIC,
    D3D11_USAGE_IMMUTABLE, D3D11_USAGE_STAGING, D3D11_VIEWPORT, ID3D11BlendState, ID3D11Buffer,
    ID3D11DepthStencilView, ID3D11Device, ID3D11DeviceContext, ID3D11InputLayout,
    ID3D11PixelShader, ID3D11RasterizerState, ID3D11RenderTargetView, ID3D11Resource,
    ID3D11SamplerState, ID3D11ShaderResourceView, ID3D11Texture2D, ID3D11VertexShader,
};
use windows::Win32::Graphics::DirectComposition::{
    DCompositionCreateDevice, IDCompositionDevice, IDCompositionTarget, IDCompositionVisual,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R32G32B32A32_FLOAT,
    DXGI_FORMAT_R32G32_FLOAT, DXGI_SAMPLE_DESC,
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
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetSystemMetrics,
    GetWindowLongPtrW, PeekMessageW, RegisterClassExW, SetWindowLongPtrW, SetWindowPos, ShowWindow,
    TranslateMessage, GWL_EXSTYLE, MSG, PM_REMOVE, SM_CXSCREEN, SM_CYSCREEN, SWP_FRAMECHANGED,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SW_SHOWNOACTIVATE, WINDOW_EX_STYLE,
    WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

type ProbeResult<T> = Result<T, Box<dyn Error>>;

/// COM 初始化的 RAII 守卫：只有 `CoInitializeEx` 成功（`S_OK` / `S_FALSE`）才在
/// Drop 里配对 `CoUninitialize`，正常返回与 `?` 提前退出都会释放。
struct ComGuard(bool);

impl ComGuard {
    fn init() -> Self {
        // SAFETY: COM 在当前线程上初始化一次；返回值决定是否需要配对释放。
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

const MAX_SPRITE_VERTICES: usize = 65_536;
const TEXTURE_KEEP_FRAMES: u64 = 2;
const INPUT_INTERVAL_MS: u64 = 16;
const TEXT_FIT_PAD: f32 = 3.0;
const MIN_FIT_SCALE: f32 = 0.55;
const DIGIT_CAP_HEIGHT_EM: f32 = 0.72;
const LABEL_KEEP_FRAMES: u64 = 60;
const WM_NCHITTEST: u32 = 0x0084;
const WM_MOUSEACTIVATE: u32 = 0x0021;
const WM_NCACTIVATE: u32 = 0x0086;
const WM_LBUTTONDOWN: u32 = 0x0201;
const WM_LBUTTONUP: u32 = 0x0202;
const WM_MOUSEMOVE: u32 = 0x0200;
const WM_APP_TOGGLE_CLICK_THROUGH: u32 = 0x8001;
static NCHIT_THROUGH: AtomicBool = AtomicBool::new(false);

const SPRITE_VS_SRC: &str = "struct VSOut { float4 pos : SV_POSITION; float2 uv : TEXCOORD0; float4 color : COLOR0; };\n\
struct VSIn { float2 pos : POSITION; float2 uv : TEXCOORD0; float4 color : COLOR0; };\n\
VSOut main(VSIn i) {\n\
    VSOut o;\n\
    o.pos = float4(i.pos, 0.0, 1.0);\n\
    o.uv = i.uv;\n\
    o.color = i.color;\n\
    return o;\n\
}\n";

const SPRITE_PS_SRC: &str = "Texture2D Tex : register(t0);\n\
SamplerState Samp : register(s0);\n\
struct VSOut { float4 pos : SV_POSITION; float2 uv : TEXCOORD0; float4 color : COLOR0; };\n\
float4 main(VSOut i) : SV_Target { return Tex.Sample(Samp, i.uv) * i.color; }\n";

const SPRITE_CIRCLE_PS_SRC: &str = "struct VSOut { float4 pos : SV_POSITION; float2 uv : TEXCOORD0; float4 color : COLOR0; };\n\
float4 main(VSOut i) : SV_Target {\n\
    float2 p = i.uv * 2.0 - 1.0;\n\
    float d = length(p);\n\
    float w = max(fwidth(d), 1e-5);\n\
    float a = saturate((1.0 - d) / w + 0.5);\n\
    return i.color * a;\n\
}\n";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Scenario {
    Idle,
    Active,
}

impl Scenario {
    fn name(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Active => "active",
        }
    }
}

struct Args {
    scenario: Scenario,
    fx: bool,
    click_through: bool,
    layered: bool,
    nchit_through: bool,
    obs_capture: bool,
    demand_schedule: bool,
    anim_cap_ms: u32,
    feature_level_10_1: bool,
    frames: u32,
    seconds: Option<f64>,
    interval_ms: u64,
    ready_file: Option<PathBuf>,
    snapshot_dir: Option<PathBuf>,
    snapshot_frame: u32,
}

fn main() {
    if let Err(err) = run() {
        eprintln!("windui_dcomp_live_probe: {err}");
        std::process::exit(1);
    }
}

#[allow(dead_code)]
fn run_legacy() -> ProbeResult<()> {
    let args = parse_args()?;
    NCHIT_THROUGH.store(args.nchit_through, Ordering::Relaxed);
    if args.snapshot_dir.is_some() && args.frames > 0 && args.snapshot_frame >= args.frames {
        return Err(invalid_error(format!(
            "--snapshot-frame {} 必须小于 --frames {}，否则不会保存快照",
            args.snapshot_frame, args.frames
        )));
    }
    if let Some(dir) = &args.snapshot_dir {
        fs::create_dir_all(dir)?;
    }

    // COM 由守卫持有到函数结束（正常/错误路径都配对释放）；DPI 感知是进程级设置，
    // 在创建窗口/Runtime 前调用，失败时后续 Win32 调用会各自返回错误。
    let _com = ComGuard::init();
    // SAFETY: DPI 感知是进程级设置；必须在任何窗口创建前调用。
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }

    let mut pet = LivePet::new(args.scenario, args.fx)?;
    if let Some(path) = &args.ready_file {
        let _ = fs::remove_file(path);
    }

    let vs_bytes = compile_shader(
        SPRITE_VS_SRC,
        PCSTR(b"probe.hlsl\0".as_ptr()),
        PCSTR(b"main\0".as_ptr()),
        PCSTR(b"vs_5_0\0".as_ptr()),
    )?;
    let ps_bytes = compile_shader(
        SPRITE_PS_SRC,
        PCSTR(b"probe.hlsl\0".as_ptr()),
        PCSTR(b"main\0".as_ptr()),
        PCSTR(b"ps_5_0\0".as_ptr()),
    )?;
    let circle_ps_bytes = compile_shader(
        SPRITE_CIRCLE_PS_SRC,
        PCSTR(b"probe_circle.hlsl\0".as_ptr()),
        PCSTR(b"main\0".as_ptr()),
        PCSTR(b"ps_5_0\0".as_ptr()),
    )?;

    let class_name = wide("CurSeenE3DcompSpriteProbe");
    let title = wide("CurSeen E3.3 DComp Sprite Probe");

    // SAFETY: 下面所有 Win32/COM 调用都在本进程主线程执行；窗口、设备、交换链和资源都由
    // 本函数创建并在整个调用期间保持存活。传给 D3D11 的指针都指向调用期间有效的本地数据。
    unsafe {
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wnd_proc),
            lpszClassName: PCWSTR(class_name.as_ptr()),
            ..Default::default()
        };
        let _ = RegisterClassExW(&wc);

        let screen_w = GetSystemMetrics(SM_CXSCREEN);
        let screen_h = GetSystemMetrics(SM_CYSCREEN);
        let x = pet.region.x;
        let y = pet.region.y;
        let window_w = pet.width;
        let window_h = pet.height;
        // 只用来保证窗口区域在屏幕内；区域来自 Runtime，理论上总是在虚拟桌面里。
        let _ = (screen_w, screen_h, x, y, window_w, window_h);

        let mut ex_bits = if args.obs_capture {
            WS_EX_NOREDIRECTIONBITMAP.0
        } else {
            WS_EX_TOPMOST.0
                | WS_EX_TOOLWINDOW.0
                | WS_EX_NOACTIVATE.0
                | WS_EX_NOREDIRECTIONBITMAP.0
        };
        if args.click_through {
            ex_bits |= WS_EX_TRANSPARENT.0;
        }
        if args.layered {
            ex_bits |= WS_EX_LAYERED.0;
        }
        let ex_style = WINDOW_EX_STYLE(ex_bits);
        let hwnd = CreateWindowExW(
            ex_style,
            PCWSTR(class_name.as_ptr()),
            PCWSTR(title.as_ptr()),
            WS_POPUP,
            x,
            y,
            window_w as i32,
            window_h as i32,
            None,
            None,
            None,
            Some(std::ptr::null()),
        )?;

        let mut dev = None;
        let mut ctx = None;
        let levels = [D3D_FEATURE_LEVEL_11_0];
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
        )?;
        let device = dev.ok_or_else(|| other_error("D3D11CreateDevice 未返回设备"))?;
        let context = ctx.ok_or_else(|| other_error("D3D11CreateDevice 未返回上下文"))?;

        let mut sprite_renderer = SpriteRenderer::new(
            &device,
            &vs_bytes,
            &ps_bytes,
            &circle_ps_bytes,
            pet.view.dpi,
        )?;

        let dxgi_device: IDXGIDevice = device.cast()?;
        let adapter = dxgi_device.GetAdapter()?;
        let factory: IDXGIFactory2 = adapter.GetParent()?;
        let swap_chain_desc = DXGI_SWAP_CHAIN_DESC1 {
            Width: window_w,
            Height: window_h,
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
            factory.CreateSwapChainForComposition(&device, &swap_chain_desc, None)?;

        let dcomp: IDCompositionDevice = DCompositionCreateDevice(&dxgi_device)?;
        let target: IDCompositionTarget = dcomp.CreateTargetForHwnd(hwnd, true)?;
        let visual: IDCompositionVisual = dcomp.CreateVisual()?;
        let content: IUnknown = swapchain.cast()?;
        visual.SetContent(&content)?;
        target.SetRoot(&visual)?;
        dcomp.Commit()?;

        sprite_renderer.configure(&context, window_w, window_h);
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);

        println!(
            "E3_SPRITE_PROBE scenario={} window={}x{} at {},{} frames={} interval_ms={}",
            args.scenario.name(),
            window_w,
            window_h,
            x,
            y,
            args.frames,
            args.interval_ms
        );

        let mut msg = MSG::default();
        let start = Instant::now();
        let mut frame: u32 = 0;
        let interval = Duration::from_millis(args.interval_ms);
        let mut ready_written = false;
        while args.frames == 0 || frame < args.frames {
            let frame_start = Instant::now();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                let _ = DispatchMessageW(&msg);
            }

            let elapsed_ms = start.elapsed().as_millis() as u64;
            pet.feed_input(elapsed_ms);
            pet.ensure_region(frame)?;
            pet.runtime.frame();
            pet.runtime.render();
            pet.ensure_region(frame)?;

            let backbuffer: ID3D11Texture2D = swapchain.GetBuffer(0)?;
            let mut rtv: Option<ID3D11RenderTargetView> = None;
            device.CreateRenderTargetView(&backbuffer, None, Some(&mut rtv))?;
            let rtv = rtv.ok_or_else(|| other_error("CreateRenderTargetView 未返回视图"))?;

            context.ClearRenderTargetView(&rtv, &[0.0, 0.0, 0.0, 0.0]);
            context.OMSetRenderTargets(Some(&[Some(rtv.clone())]), None::<&ID3D11DepthStencilView>);
            let (batches, quads) = sprite_renderer.draw(
                &device,
                &context,
                &pet.runtime.draw_list,
                &pet.view,
                window_w,
                window_h,
            )?;
            context.OMSetRenderTargets(
                None::<&[Option<ID3D11RenderTargetView>]>,
                None::<&ID3D11DepthStencilView>,
            );
            if frame == args.snapshot_frame {
                if let Some(dir) = args.snapshot_dir.as_deref() {
                    let (cpu_path, gpu_path) = snapshot_pair(
                        &pet,
                        &device,
                        &context,
                        &backbuffer,
                        window_w,
                        window_h,
                        dir,
                        frame,
                    )?;
                    println!(
                        "E3_SNAPSHOT frame={} cpu={} gpu={}",
                        frame,
                        cpu_path.display(),
                        gpu_path.display()
                    );
                }
            }
            drop(rtv);
            drop(backbuffer);
            swapchain.Present(1, DXGI_PRESENT(0)).ok()?;

            if frame == 0 {
                println!("E3_SPRITE_FIRST batches={batches} quads={quads}");
            }
            frame += 1;
            if !ready_written {
                if let Some(path) = &args.ready_file {
                    fs::write(
                        path,
                        format!(
                            "x={} y={} w={} h={}\n",
                            x, y, window_w, window_h
                        ),
                    )?;
                }
                ready_written = true;
            }
            let elapsed = frame_start.elapsed();
            if elapsed < interval {
                std::thread::sleep(interval - elapsed);
            }
        }

        let elapsed = start.elapsed();
        let (images, quads, textures, text_textures, cache_bytes) = sprite_renderer.stats();
        println!(
            "E3_SPRITE_DONE frames={frame} elapsed_ms={} images={} quads={} textures={} text_textures={} cache_bytes={}",
            elapsed.as_millis(),
            images,
            quads,
            textures,
            text_textures,
            cache_bytes
        );
        let _ = DestroyWindow(hwnd);
    }

    Ok(())
}

struct LiveState {
    pet: LivePet,
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    swapchain: IDXGISwapChain1,
    sprite_renderer: SpriteRenderer,
    _dcomp: IDCompositionDevice,
    _target: IDCompositionTarget,
    _visual: IDCompositionVisual,
    hwnd: HWND,
    x: i32,
    y: i32,
    window_w: u32,
    window_h: u32,
    frame: u32,
    frames: u32,
    ready_file: Option<PathBuf>,
    ready_written: bool,
    snapshot_dir: Option<PathBuf>,
    snapshot_frame: u32,
    demand_schedule: bool,
    anim_cap_ms: u32,
    next_render_at: Option<Instant>,
    ticks: u64,
    start: Instant,
    stopped: bool,
    error: Option<String>,
}

impl LiveState {
    fn tick(&mut self) -> ProbeResult<()> {
        let now = Instant::now();
        let elapsed_ms = now.duration_since(self.start).as_millis() as u64;
        let input_events = self.pet.feed_input(elapsed_ms);
        self.ticks = self.ticks.saturating_add(1);

        if self.demand_schedule {
            if input_events || self.next_render_at.is_none() {
                let due = frame_deadline(now, self.pet.runtime.overlay_frame_demand());
                self.next_render_at = match (self.next_render_at, due) {
                    (Some(old), Some(new)) => Some(old.min(new)),
                    (Some(old), None) => Some(old),
                    (None, new) => new,
                };
            }
            match self.next_render_at {
                Some(due) if now >= due => {}
                _ => return Ok(()),
            }
        }

        self.pet.ensure_region(self.frame)?;
        self.pet.runtime.frame();
        self.pet.runtime.render();
        self.pet.ensure_region(self.frame)?;

        // SAFETY: swapchain 的 back buffer 由本线程的 D3D11 设备创建；RT 视图在
        // Present 前释放，CPU 快照只在同步读取回读副本中使用。
        unsafe {
            let backbuffer: ID3D11Texture2D = self.swapchain.GetBuffer(0)?;
            let mut rtv: Option<ID3D11RenderTargetView> = None;
            self.device
                .CreateRenderTargetView(&backbuffer, None, Some(&mut rtv))?;
            let rtv = rtv.ok_or_else(|| other_error("CreateRenderTargetView 未返回视图"))?;
            self.context
                .ClearRenderTargetView(&rtv, &[0.0, 0.0, 0.0, 0.0]);
            self.context.OMSetRenderTargets(
                Some(&[Some(rtv.clone())]),
                None::<&ID3D11DepthStencilView>,
            );
            let (batches, quads) = self.sprite_renderer.draw(
                &self.device,
                &self.context,
                &self.pet.runtime.draw_list,
                &self.pet.view,
                self.window_w,
                self.window_h,
            )?;
            self.context.OMSetRenderTargets(
                None::<&[Option<ID3D11RenderTargetView>]>,
                None::<&ID3D11DepthStencilView>,
            );
            if self.frame == self.snapshot_frame {
                if let Some(dir) = self.snapshot_dir.as_deref() {
                    let (cpu_path, gpu_path) = snapshot_pair(
                        &self.pet,
                        &self.device,
                        &self.context,
                        &backbuffer,
                        self.window_w,
                        self.window_h,
                        dir,
                        self.frame,
                    )?;
                    println!(
                        "E4_LIVE_SNAPSHOT frame={} cpu={} gpu={}",
                        self.frame,
                        cpu_path.display(),
                        gpu_path.display()
                    );
                }
            }
            drop(rtv);
            drop(backbuffer);
            self.swapchain.Present(1, DXGI_PRESENT(0)).ok()?;
            if self.frame == 0 {
                println!("E4_LIVE_FIRST batches={batches} quads={quads}");
            }
        }

        self.frame += 1;
        if !self.ready_written {
            if let Some(path) = &self.ready_file {
                fs::write(
                    path,
                    format!(
                        "x={} y={} w={} h={}\n",
                        self.x, self.y, self.window_w, self.window_h
                    ),
                )?;
            }
            self.ready_written = true;
        }
        if self.demand_schedule {
            let demand = self.pet.runtime.overlay_frame_demand();
            let scheduled = cap_animation_demand(demand, self.anim_cap_ms);
            if self.frame <= 12 && std::env::var_os("E4_LIVE_DEMAND_DEBUG").is_some() {
                eprintln!(
                    "E4_LIVE_DEMAND frame={} demand={demand:?} scheduled={scheduled:?}",
                    self.frame
                );
            }
            self.next_render_at = frame_deadline(Instant::now(), scheduled);
        }
        Ok(())
    }
}

fn frame_deadline(at: Instant, demand: FrameDemand) -> Option<Instant> {
    match demand {
        FrameDemand::Now => Some(at),
        FrameDemand::After(ms) => Some(at + Duration::from_millis(u64::from(ms))),
        FrameDemand::Idle => None,
    }
}

fn cap_animation_demand(demand: FrameDemand, cap_ms: u32) -> FrameDemand {
    if cap_ms == 0 {
        return demand;
    }
    match demand {
        FrameDemand::After(ms) if ms < cap_ms => FrameDemand::After(cap_ms),
        other => other,
    }
}

impl Drop for LiveState {
    fn drop(&mut self) {
        // SAFETY: hwnd 由本 state 的 run() 创建，Drop 时尚未销毁；DestroyWindow 会
        // 释放窗口并同步进入该线程。
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

fn run() -> ProbeResult<()> {
    let args = parse_args()?;
    NCHIT_THROUGH.store(args.nchit_through, Ordering::Relaxed);
    if args.snapshot_dir.is_some() && args.frames > 0 && args.snapshot_frame >= args.frames {
        return Err(invalid_error(format!(
            "--snapshot-frame {} 必须小于 --frames {}，否则不会保存快照",
            args.snapshot_frame, args.frames
        )));
    }
    if args.anim_cap_ms > 0 && !args.demand_schedule {
        return Err(invalid_error(
            "--anim-cap-ms 需要与 --demand-schedule 一起使用",
        ));
    }
    if let Some(dir) = &args.snapshot_dir {
        fs::create_dir_all(dir)?;
    }

    // COM 由守卫持有到函数结束（正常/错误路径都配对释放）；DPI 感知是进程级设置，
    // 在创建窗口/Runtime 前调用，失败时后续 Win32 调用会各自返回错误。
    let _com = ComGuard::init();
    // SAFETY: DPI 感知是进程级设置；必须在任何窗口创建前调用。
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }

    let pet = LivePet::new(args.scenario, args.fx)?;
    if let Some(path) = &args.ready_file {
        let _ = fs::remove_file(path);
    }

    let vs_bytes = compile_shader(
        SPRITE_VS_SRC,
        PCSTR(b"live_probe.hlsl\0".as_ptr()),
        PCSTR(b"main\0".as_ptr()),
        PCSTR(if args.feature_level_10_1 {
            b"vs_4_0\0".as_ptr()
        } else {
            b"vs_5_0\0".as_ptr()
        }),
    )?;
    let ps_bytes = compile_shader(
        SPRITE_PS_SRC,
        PCSTR(b"live_probe.hlsl\0".as_ptr()),
        PCSTR(b"main\0".as_ptr()),
        PCSTR(if args.feature_level_10_1 {
            b"ps_4_0\0".as_ptr()
        } else {
            b"ps_5_0\0".as_ptr()
        }),
    )?;
    let circle_ps_bytes = compile_shader(
        SPRITE_CIRCLE_PS_SRC,
        PCSTR(b"live_probe_circle.hlsl\0".as_ptr()),
        PCSTR(b"main\0".as_ptr()),
        PCSTR(if args.feature_level_10_1 {
            b"ps_4_0\0".as_ptr()
        } else {
            b"ps_5_0\0".as_ptr()
        }),
    )?;

    let class_name = wide("CurSeenE4DcompLiveProbe");
    let title = wide("CurSeen E4 Live DComp");
    let x = pet.region.x;
    let y = pet.region.y;
    let window_w = pet.width;
    let window_h = pet.height;
    let dpi = pet.view.dpi;

    // SAFETY: 窗口、设备、交换链只在当前 UI 线程创建与使用；DComp 目标持有到
    // LiveState 销毁为止，传给 D3D11/Win32 的指针都指向本次调用期间有效的本地数据。
    let state = Rc::new(RefCell::new(unsafe {
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wnd_proc),
            lpszClassName: PCWSTR(class_name.as_ptr()),
            ..Default::default()
        };
        let _ = RegisterClassExW(&wc);

        let mut ex_bits = if args.obs_capture {
            WS_EX_NOREDIRECTIONBITMAP.0
        } else {
            WS_EX_TOPMOST.0
                | WS_EX_TOOLWINDOW.0
                | WS_EX_NOACTIVATE.0
                | WS_EX_NOREDIRECTIONBITMAP.0
        };
        if args.click_through {
            ex_bits |= WS_EX_TRANSPARENT.0;
        }
        if args.layered {
            ex_bits |= WS_EX_LAYERED.0;
        }
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(ex_bits),
            PCWSTR(class_name.as_ptr()),
            PCWSTR(title.as_ptr()),
            WS_POPUP,
            x,
            y,
            window_w as i32,
            window_h as i32,
            None,
            None,
            None,
            Some(std::ptr::null()),
        )?;

        let mut dev = None;
        let mut ctx = None;
        let levels = [if args.feature_level_10_1 {
            D3D_FEATURE_LEVEL_10_1
        } else {
            D3D_FEATURE_LEVEL_11_0
        }];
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
        )?;
        let device = dev.ok_or_else(|| other_error("D3D11CreateDevice 未返回设备"))?;
        let context = ctx.ok_or_else(|| other_error("D3D11CreateDevice 未返回上下文"))?;
        let sprite_renderer =
            SpriteRenderer::new(&device, &vs_bytes, &ps_bytes, &circle_ps_bytes, dpi)?;

        let dxgi_device: IDXGIDevice = device.cast()?;
        let adapter = dxgi_device.GetAdapter()?;
        let factory: IDXGIFactory2 = adapter.GetParent()?;
        let desc = DXGI_SWAP_CHAIN_DESC1 {
            Width: window_w,
            Height: window_h,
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
        sprite_renderer.configure(&context, window_w, window_h);
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        LiveState {
            pet,
            device,
            context,
            swapchain,
            sprite_renderer,
            _dcomp: dcomp,
            _target: target,
            _visual: visual,
            hwnd,
            x,
            y,
            window_w,
            window_h,
            frame: 0,
            frames: args.frames,
            ready_file: args.ready_file.clone(),
            ready_written: false,
            snapshot_dir: args.snapshot_dir.clone(),
            snapshot_frame: args.snapshot_frame,
            demand_schedule: args.demand_schedule,
            anim_cap_ms: args.anim_cap_ms,
            next_render_at: Some(Instant::now()),
            ticks: 0,
            start: Instant::now(),
            stopped: false,
            error: None,
        }
    }));

    println!(
        "E4_LIVE_PROBE scenario={} window={}x{} at {},{} frames={} interval_ms={}",
        args.scenario.name(),
        window_w,
        window_h,
        x,
        y,
        args.frames,
        args.interval_ms
    );
    println!(
        "E4_LIVE_FEATURE level={} shader_model={}",
        if args.feature_level_10_1 { "10.1" } else { "11.0" },
        if args.feature_level_10_1 { "4_0" } else { "5_0" }
    );

    let input_w = ((window_w as f32) / dpi).round().max(1.0) as i32;
    let input_h = ((window_h as f32) / dpi).round().max(1.0) as i32;
    let interval = Duration::from_millis(args.interval_ms);
    let state_for_interval = Rc::clone(&state);
    let mut app = App::new("CurSeen E4 Live Input", input_w, input_h)
        .position(x, y)
        .layered()
        .click_through()
        .tool_window()
        .no_activate()
        .bg(Color::TRANSPARENT);
    app = app.on_interval(interval, move |ctx| {
        let stop = {
            let mut guard = match state_for_interval.try_borrow_mut() {
                Ok(guard) => guard,
                Err(_) => return,
            };
            if guard.stopped {
                false
            } else {
                match guard.tick() {
                    Ok(()) => {
                        if guard.frames > 0 && guard.frame >= guard.frames {
                            guard.stopped = true;
                            true
                        } else {
                            false
                        }
                    }
                    Err(err) => {
                        guard.error = Some(err.to_string());
                        guard.stopped = true;
                        true
                    }
                }
            }
        };
        if stop {
            ctx.request_close();
        }
    });
    app.content(Element::col().fill()).run();

    let (elapsed_ms, frames, ticks, stats, error) = {
        let guard = match state.try_borrow() {
            Ok(guard) => guard,
            Err(_) => return Err(other_error("LiveState 仍被借用，无法输出统计")),
        };
        (
            guard.start.elapsed().as_millis() as u64,
            guard.frame,
            guard.ticks,
            guard.sprite_renderer.stats(),
            guard.error.clone(),
        )
    };
    let (images, quads, textures, text_textures, cache_bytes) = stats;
    println!(
        "E4_LIVE_DONE frames={frames} elapsed_ms={elapsed_ms} images={images} quads={quads} textures={textures} text_textures={text_textures} cache_bytes={cache_bytes}"
    );
    let skipped = ticks.saturating_sub(u64::from(frames));
    println!(
        "E4_LIVE_SCHED mode={} ticks={ticks} frames={frames} skipped={skipped}",
        if args.demand_schedule { "demand" } else { "fixed" }
    );
    if let Some(err) = error {
        return Err(other_error(err));
    }
    Ok(())
}

fn snapshot_pair(
    pet: &LivePet,
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
    backbuffer: &ID3D11Texture2D,
    width: u32,
    height: u32,
    dir: &Path,
    frame: u32,
) -> ProbeResult<(PathBuf, PathBuf)> {
    let prefix = pet.scenario.name();
    let mut cpu_rgba = vec![0u8; width as usize * height as usize * 4];
    let mut engine = DWriteEngine::new();
    engine.set_scale(pet.view.dpi);
    {
        let mut target = DibTarget::new(&mut cpu_rgba, width, height);
        let mut canvas = target.make_canvas(&mut engine, pet.view.dpi);
        translate_offset(
            &pet.runtime.draw_list,
            &mut *canvas,
            pet.view.scale,
            pet.view.dx,
            pet.view.dy,
        );
    }
    let cpu_path = dir.join(format!("{prefix}_cpu_{frame:05}.png"));
    write_png(&cpu_path, width, height, &cpu_rgba)?;

    let gpu_rgba = read_backbuffer_rgba(device, context, backbuffer, width, height)?;
    let gpu_path = dir.join(format!("{prefix}_gpu_{frame:05}.png"));
    write_png(&gpu_path, width, height, &gpu_rgba)?;
    Ok((cpu_path, gpu_path))
}

fn read_backbuffer_rgba(
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
    backbuffer: &ID3D11Texture2D,
    width: u32,
    height: u32,
) -> ProbeResult<Vec<u8>> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: width,
        Height: height,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_STAGING,
        BindFlags: 0,
        CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
        MiscFlags: 0,
    };
    let mut staging = None;
    // SAFETY: staging 描述与当前 backbuffer 的 BGRA8 尺寸一致；仅用于 CPU 回读。
    unsafe {
        device.CreateTexture2D(&desc, None, Some(&mut staging))?;
    }
    let staging =
        staging.ok_or_else(|| other_error("CreateTexture2D 未返回回读 staging 纹理"))?;
    // SAFETY: staging 与 backbuffer 同为 BGRA8、同尺寸；当前 backbuffer 已完成绘制且
    // 已解除 RTV 绑定，CopyResource 只复制资源内容。
    unsafe {
        let dst: ID3D11Resource = staging.cast()?;
        let src: ID3D11Resource = backbuffer.cast()?;
        context.CopyResource(Some(&dst), Some(&src));
    }
    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    // SAFETY: staging 以 CPU 可读 Usage 创建；Map 成功后指针在 Unmap 前有效。
    unsafe {
        context.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
    }
    let result = (|| -> ProbeResult<Vec<u8>> {
        let row_bytes = (width as usize)
            .checked_mul(4)
            .ok_or_else(|| other_error("回读行字节数溢出"))?;
        let total_bytes = row_bytes
            .checked_mul(height as usize)
            .ok_or_else(|| other_error("回读总字节数溢出"))?;
        let row_pitch = mapped.RowPitch as usize;
        if mapped.pData.is_null() || row_pitch < row_bytes {
            return Err(other_error(format!(
                "staging 行距不足或映射为空：RowPitch={row_pitch}，需要 ≥{row_bytes}"
            )));
        }
        let mut bgra = vec![0u8; total_bytes];
        for row in 0..height as usize {
            // SAFETY: Map 返回的映射至少覆盖 height 行、每行 RowPitch 字节；
            // row_pitch ≥ row_bytes，源行与目标行互不重叠且目标容量恰好为 total_bytes。
            unsafe {
                std::ptr::copy_nonoverlapping(
                    mapped.pData.cast::<u8>().add(row * row_pitch),
                    bgra.as_mut_ptr().add(row * row_bytes),
                    row_bytes,
                );
            }
        }
        Ok(bgra)
    })();
    // SAFETY: 与上面的 Map 成功调用配对；无论回读结果如何都解除映射。
    unsafe {
        context.Unmap(&staging, 0);
    }
    let mut rgba = result?;
    swizzle_rb_inplace(&mut rgba);
    Ok(rgba)
}

fn write_png(path: &Path, width: u32, height: u32, rgba: &[u8]) -> std::io::Result<()> {
    let file = std::fs::File::create(path)?;
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.write_header()?.write_image_data(rgba)?;
    Ok(())
}

fn parse_args() -> ProbeResult<Args> {
    let mut args = Args {
        scenario: Scenario::Idle,
        fx: false,
        click_through: false,
        layered: false,
        nchit_through: false,
        obs_capture: false,
        demand_schedule: false,
        anim_cap_ms: 0,
        feature_level_10_1: false,
        frames: 300,
        seconds: None,
        interval_ms: 33,
        ready_file: None,
        snapshot_dir: None,
        snapshot_frame: 120,
    };
    let mut it = std::env::args().skip(1);
    while let Some(flag) = it.next() {
        if flag == "--help" || flag == "-h" {
            print_usage();
            std::process::exit(0);
        }
        if flag == "--fx" {
            args.fx = true;
            continue;
        }
        if flag == "--click-through" {
            args.click_through = true;
            continue;
        }
        if flag == "--layered" {
            args.layered = true;
            continue;
        }
        if flag == "--nchit-through" {
            args.nchit_through = true;
            continue;
        }
        if flag == "--obs-capture" {
            args.obs_capture = true;
            continue;
        }
        if flag == "--demand-schedule" {
            args.demand_schedule = true;
            continue;
        }
        let value = it
            .next()
            .ok_or_else(|| invalid_error(format!("{flag} 缺少参数")))?;
        match flag.as_str() {
            "--scenario" => {
                if value == "idle" {
                    args.scenario = Scenario::Idle;
                } else if value == "active" {
                    args.scenario = Scenario::Active;
                } else {
                    return Err(invalid_error(format!(
                        "--scenario 只接受 idle 或 active，收到 `{value}`"
                    )));
                }
            }
            "--frames" => args.frames = parse_number(&flag, &value)?,
            "--seconds" => args.seconds = Some(parse_number(&flag, &value)?),
            "--interval-ms" => args.interval_ms = parse_number(&flag, &value)?,
            "--anim-cap-ms" => args.anim_cap_ms = parse_number(&flag, &value)?,
            "--feature-level" => {
                args.feature_level_10_1 = match value.as_str() {
                    "11" | "11.0" | "11_0" => false,
                    "10.1" | "10_1" => true,
                    _ => {
                        return Err(invalid_error(format!(
                            "--feature-level 只接受 11 或 10.1，收到 `{value}`"
                        )))
                    }
                };
            }
            "--ready-file" => args.ready_file = Some(PathBuf::from(value)),
            "--snapshot-dir" => args.snapshot_dir = Some(PathBuf::from(value)),
            "--snapshot-frame" => args.snapshot_frame = parse_number(&flag, &value)?,
            _ => return Err(invalid_error(format!("未知参数: {flag}"))),
        }
    }
    if let Some(seconds) = args.seconds {
        if !seconds.is_finite() || seconds < 0.0 {
            return Err(invalid_error("--seconds 必须是非负有限数"));
        }
        args.frames = if seconds == 0.0 {
            0
        } else {
            ((seconds * 1000.0) / args.interval_ms.max(1) as f64)
                .ceil()
                .max(1.0) as u32
        };
    }
    Ok(args)
}

fn parse_number<T: FromStr>(flag: &str, value: &str) -> ProbeResult<T> {
    value
        .parse::<T>()
        .map_err(|_| invalid_error(format!("{flag} 不是有效数字: {value}")))
}

fn print_usage() {
    println!(
        "windui_dcomp_live_probe - E4 windui App::run 驱动真实 DrawList 的 DComp 探针\n\n\
         用法: windui_dcomp_live_probe [--scenario idle|active] [--fx] [--click-through]\n\
         \x20                    [--layered] [--nchit-through] [--demand-schedule]\n\
         \x20                    [--anim-cap-ms N] [--frames N] [--seconds N]\n\
         \x20                    [--feature-level 11|10.1] [--obs-capture]\n\
         \x20                    [--interval-ms N] [--ready-file <path>]\n\
         \x20                    [--snapshot-dir <dir>] [--snapshot-frame N]\n\n\
         默认: scenario=idle frames=300 interval-ms=33（frames=0 表示一直运行）\n\
         \x20      从 assets/Keyboard 加载桌宠，窗口取 Runtime 的桌宠内容区\n\
         \x20      同时创建同线程 windui 透明输入窗；建议加 --layered --click-through 让视觉窗可穿透\n\
         \x20      idle 用图像指令；active 额外支持纯色矩形/矩形描边、键帽 TextInBox 与\n\
         \x20      Circle/闭合 Polyline 的纯色 Fill；--fx 启用整屏鼠标特效\n\
         \x20      --click-through 给窗口加 WS_EX_TRANSPARENT（验证鼠标穿透；不影响探针内部输入）\n\
         \x20      --layered 给窗口加 WS_EX_LAYERED（验证分层窗口与 DComp 的交互）\n\
          \x20      --nchit-through 让 WM_NCHITTEST 返回 HTTRANSPARENT（与 --click-through 独立验证）\n\
          \x20      --obs-capture 去掉 DComp 视觉窗 WS_EX_TOOLWINDOW/TOPMOST/NOACTIVATE，便于 OBS 枚举\n\
          \x20      --seconds N 按 interval-ms 换算 --frames（0=无限；同时给出时以此为准）\n\
          \x20      --demand-schedule 用 overlay_frame_demand 决定下一次渲染（on_interval 仍轮询）\n\
          \x20      --anim-cap-ms N 把小于 Nms 的 After 需求抬到 Nms（仅 E5 抽帧实验，\n\
          \x20                        需要 --demand-schedule；Now/Idle 不受影响）\n\
          \x20      --feature-level 11|10.1\n\
          \x20                        老机兼容试验：10.1 用 FL10_1 + vs_4_0/ps_4_0，默认 11/5_0\n\
          \x20      E4_LIVE_DEMAND_DEBUG=1 时打印前 12 帧的 FrameDemand 值\n\
          \x20      --snapshot-dir 在 --snapshot-frame 帧保存同帧 CPU/GPU 透明 PNG"
    );
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn invalid_error(message: impl Into<String>) -> Box<dyn Error> {
    Box::new(io::Error::new(ErrorKind::InvalidInput, message.into()))
}

fn other_error(message: impl Into<String>) -> Box<dyn Error> {
    Box::new(io::Error::new(ErrorKind::Other, message.into()))
}

struct PetView {
    dpi: f32,
    scale: f32,
    dx: f32,
    dy: f32,
}

impl PetView {
    fn x(&self, wx: f32) -> f32 {
        wx * self.scale + self.dx
    }

    fn y(&self, wy: f32) -> f32 {
        wy * self.scale + self.dy
    }

    fn len(&self, w: f32) -> f32 {
        w * self.scale
    }
}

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

    fn feed_due(&mut self, runtime: &mut Runtime, elapsed_ms: u64) -> bool {
        let mut fed = false;
        while self.next_tick.saturating_mul(INPUT_INTERVAL_MS) <= elapsed_ms {
            fed = true;
            let i = self.next_tick;
            let time_ms = i.saturating_mul(INPUT_INTERVAL_MS);
            let phase = i as f64 * 0.06;
            let x = (self.cx + phase.cos() * self.rx_amp).round() as i32;
            let y = (self.cy + phase.sin() * self.ry_amp).round() as i32;
            runtime.feed(InputEvent::MouseMove { x, y, time_ms });
            if self.clicks {
                if i % 32 == 28 {
                    runtime.feed(InputEvent::MouseDown {
                        button: MouseButton::Left,
                        x,
                        y,
                        time_ms,
                    });
                } else if i % 32 == 30 {
                    runtime.feed(InputEvent::MouseUp {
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
                    runtime.feed(InputEvent::KeyDown {
                        key,
                        mods: Modifiers::default(),
                        repeated: false,
                        time_ms,
                    });
                } else {
                    runtime.feed(InputEvent::KeyUp {
                        key,
                        mods: Modifiers::default(),
                        time_ms,
                    });
                }
            }
            self.next_tick = self.next_tick.saturating_add(1);
        }
        fed
    }
}

struct LivePet {
    scenario: Scenario,
    fx: bool,
    runtime: Runtime,
    width: u32,
    height: u32,
    view: PetView,
    region: ScreenRect,
    input: InputSim,
}

impl LivePet {
    fn new(scenario: Scenario, fx: bool) -> ProbeResult<Self> {
        if !Path::new("assets/Keyboard").is_dir() {
            return Err(other_error(
                "找不到桌宠资产目录 assets/Keyboard；cwd 必须是 main/",
            ));
        }
        let screen = virtual_screen();
        let dpi = dpi_scale();
        if !dpi.is_finite() || dpi <= 0.0 {
            return Err(other_error(format!("DPI 非法：{dpi}")));
        }

        let mut config = Config::default();
        config.virtual_keyboard.enabled = true;
        config.keyboard_pet.enabled = true;
        config.live.mode = LiveMode::Desktop;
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
        let region = runtime.overlay_content_region();
        if fx {
            if !same_region(region, screen) {
                return Err(other_error(format!(
                    "--fx 期望整屏内容区 ({},{},{},{})，实际 ({},{},{},{})",
                    screen.x, screen.y, screen.w, screen.h,
                    region.x, region.y, region.w, region.h
                )));
            }
        } else {
            if !runtime.overlay_content_is_pet_only() {
                return Err(other_error(
                    "live 模式要求覆盖层只有键盘桌宠（overlay_content_is_pet_only=false）",
                ));
            }
            let pet_bounds = runtime
                .keyboard_pet
                .content_bounds(&runtime.config)
                .ok_or_else(|| other_error("桌宠没有内容（皮肤未载入或目标矩形退化）"))?;
            if !same_region(region, pet_bounds) {
                return Err(other_error(format!(
                    "内容区不是桌宠 content_bounds：区域 ({},{},{},{})，桌宠 ({},{},{},{})",
                    region.x, region.y, region.w, region.h, pet_bounds.x, pet_bounds.y,
                    pet_bounds.w, pet_bounds.h
                )));
            }
        }
        if region.w <= 0 || region.h <= 0 {
            return Err(other_error(format!(
                "桌宠内容区非法：{}x{}",
                region.w, region.h
            )));
        }
        let width =
            u32::try_from(region.w).map_err(|_| other_error("桌宠内容区宽度非法"))?;
        let height =
            u32::try_from(region.h).map_err(|_| other_error("桌宠内容区高度非法"))?;
        let scale = 1.0 / dpi;
        let view = PetView {
            dpi,
            scale,
            dx: -(region.x as f32) * scale,
            dy: -(region.y as f32) * scale,
        };
        Ok(Self {
            scenario,
            fx,
            runtime,
            width,
            height,
            view,
            region,
            input: InputSim::new(screen, fx),
        })
    }

    fn feed_input(&mut self, elapsed_ms: u64) -> bool {
        if self.scenario == Scenario::Active {
            self.input.feed_due(&mut self.runtime, elapsed_ms)
        } else {
            false
        }
    }

    fn ensure_region(&self, frame: u32) -> ProbeResult<()> {
        if !self.fx && !self.runtime.overlay_content_is_pet_only() {
            return Err(other_error(format!(
                "live 第 {frame} 帧：覆盖层不再只有桌宠"
            )));
        }
        let now = self.runtime.overlay_content_region();
        if !same_region(now, self.region) {
            return Err(other_error(format!(
                "live 第 {frame} 帧：桌宠内容区改变，期望 ({},{},{},{})，实际 ({},{},{},{})",
                self.region.x,
                self.region.y,
                self.region.w,
                self.region.h,
                now.x,
                now.y,
                now.w,
                now.h
            )));
        }
        Ok(())
    }
}

fn same_region(a: ScreenRect, b: ScreenRect) -> bool {
    a.x == b.x && a.y == b.y && a.w == b.w && a.h == b.h
}

#[repr(C)]
#[derive(Clone, Copy)]
struct SpriteVertex {
    pos: [f32; 2],
    uv: [f32; 2],
    color: [f32; 4],
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct TextureKey {
    ptr: usize,
    len: usize,
    w: u32,
    h: u32,
}

struct CachedTexture {
    _texture: ID3D11Texture2D,
    srv: ID3D11ShaderResourceView,
    _source: Rc<RgbaBitmap>,
    last_used: u64,
    bytes: usize,
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct LabelKey {
    text: String,
    size_bits: u32,
    rect_x_bits: u32,
    rect_y_bits: u32,
    rect_w_bits: u32,
    rect_h_bits: u32,
    color: u32,
    italic: bool,
    dpi_bits: u32,
    scale_bits: u32,
    dx_bits: u32,
    dy_bits: u32,
}

struct CachedLabel {
    _texture: ID3D11Texture2D,
    srv: ID3D11ShaderResourceView,
    dest_x: f32,
    dest_y: f32,
    width: u32,
    height: u32,
    last_used: u64,
    bytes: usize,
}

struct LabelRaster {
    width: u32,
    height: u32,
    pixels: Vec<u8>,
    dest_x: f32,
    dest_y: f32,
}

struct DrawBatch {
    start: u32,
    count: u32,
    srv: ID3D11ShaderResourceView,
    point: bool,
    plus: bool,
    circle: bool,
}

struct SpriteRenderer {
    vertex_shader: ID3D11VertexShader,
    pixel_shader: ID3D11PixelShader,
    circle_pixel_shader: ID3D11PixelShader,
    input_layout: ID3D11InputLayout,
    vertex_buffer: ID3D11Buffer,
    blend_state: ID3D11BlendState,
    plus_blend_state: ID3D11BlendState,
    point_sampler: ID3D11SamplerState,
    linear_sampler: ID3D11SamplerState,
    rasterizer: ID3D11RasterizerState,
    textures: HashMap<TextureKey, CachedTexture>,
    labels: HashMap<LabelKey, CachedLabel>,
    text_engine: DWriteEngine,
    _white_texture: ID3D11Texture2D,
    white_srv: ID3D11ShaderResourceView,
    frame_no: u64,
    total_images: u64,
    total_quads: u64,
}

impl SpriteRenderer {
    fn new(
        device: &ID3D11Device,
        vs_bytes: &[u8],
        ps_bytes: &[u8],
        circle_ps_bytes: &[u8],
        dpi: f32,
    ) -> ProbeResult<Self> {
        let mut vertex_shader = None;
        // SAFETY: device 存活，字节码在函数内有效；创建出的接口由返回结构体持有。
        unsafe {
            device.CreateVertexShader(vs_bytes, None, Some(&mut vertex_shader))?;
        }
        let vertex_shader =
            vertex_shader.ok_or_else(|| other_error("CreateVertexShader 未返回着色器"))?;
        let mut pixel_shader = None;
        // SAFETY: 同上。
        unsafe {
            device.CreatePixelShader(ps_bytes, None, Some(&mut pixel_shader))?;
        }
        let pixel_shader =
            pixel_shader.ok_or_else(|| other_error("CreatePixelShader 未返回着色器"))?;
        let mut circle_pixel_shader = None;
        // SAFETY: 同上；圆形的像素着色器也由返回结构体持有。
        unsafe {
            device.CreatePixelShader(circle_ps_bytes, None, Some(&mut circle_pixel_shader))?;
        }
        let circle_pixel_shader = circle_pixel_shader
            .ok_or_else(|| other_error("CreatePixelShader 未返回圆形着色器"))?;

        let input_elements = [
            D3D11_INPUT_ELEMENT_DESC {
                SemanticName: PCSTR(b"POSITION\0".as_ptr()),
                SemanticIndex: 0,
                Format: DXGI_FORMAT_R32G32_FLOAT,
                InputSlot: 0,
                AlignedByteOffset: 0,
                InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                InstanceDataStepRate: 0,
            },
            D3D11_INPUT_ELEMENT_DESC {
                SemanticName: PCSTR(b"TEXCOORD\0".as_ptr()),
                SemanticIndex: 0,
                Format: DXGI_FORMAT_R32G32_FLOAT,
                InputSlot: 0,
                AlignedByteOffset: 8,
                InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                InstanceDataStepRate: 0,
            },
            D3D11_INPUT_ELEMENT_DESC {
                SemanticName: PCSTR(b"COLOR\0".as_ptr()),
                SemanticIndex: 0,
                Format: DXGI_FORMAT_R32G32B32A32_FLOAT,
                InputSlot: 0,
                AlignedByteOffset: 16,
                InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                InstanceDataStepRate: 0,
            },
        ];
        let mut input_layout = None;
        // SAFETY: 元素数组与顶点着色器字节码在调用期间有效。
        unsafe {
            device.CreateInputLayout(
                &input_elements,
                vs_bytes,
                Some(&mut input_layout),
            )?;
        }
        let input_layout =
            input_layout.ok_or_else(|| other_error("CreateInputLayout 未返回布局"))?;

        let vertex_stride = std::mem::size_of::<SpriteVertex>() as u32;
        let buffer_desc = D3D11_BUFFER_DESC {
            ByteWidth: MAX_SPRITE_VERTICES as u32 * vertex_stride,
            Usage: D3D11_USAGE_DYNAMIC,
            BindFlags: D3D11_BIND_VERTEX_BUFFER.0 as u32,
            CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
            MiscFlags: 0,
            StructureByteStride: 0,
        };
        let mut vertex_buffer = None;
        // SAFETY: 动态顶点缓冲无需初始数据。
        unsafe {
            device.CreateBuffer(&buffer_desc, None, Some(&mut vertex_buffer))?;
        }
        let vertex_buffer =
            vertex_buffer.ok_or_else(|| other_error("CreateBuffer 未返回顶点缓冲"))?;

        let blend_target = D3D11_RENDER_TARGET_BLEND_DESC {
            BlendEnable: true.into(),
            SrcBlend: D3D11_BLEND_ONE,
            DestBlend: D3D11_BLEND_INV_SRC_ALPHA,
            BlendOp: D3D11_BLEND_OP_ADD,
            SrcBlendAlpha: D3D11_BLEND_ONE,
            DestBlendAlpha: D3D11_BLEND_INV_SRC_ALPHA,
            BlendOpAlpha: D3D11_BLEND_OP_ADD,
            RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
        };
        let blend_desc = D3D11_BLEND_DESC {
            AlphaToCoverageEnable: false.into(),
            IndependentBlendEnable: false.into(),
            RenderTarget: [blend_target; 8],
        };
        let mut blend_state = None;
        // SAFETY: 合成本身只读结构；接口由返回结构体持有。
        unsafe {
            device.CreateBlendState(&blend_desc, Some(&mut blend_state))?;
        }
        let blend_state =
            blend_state.ok_or_else(|| other_error("CreateBlendState 未返回混合状态"))?;

        let plus_target = D3D11_RENDER_TARGET_BLEND_DESC {
            BlendEnable: true.into(),
            SrcBlend: D3D11_BLEND_ONE,
            DestBlend: D3D11_BLEND_ONE,
            BlendOp: D3D11_BLEND_OP_ADD,
            SrcBlendAlpha: D3D11_BLEND_ONE,
            DestBlendAlpha: D3D11_BLEND_ONE,
            BlendOpAlpha: D3D11_BLEND_OP_ADD,
            RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
        };
        let plus_desc = D3D11_BLEND_DESC {
            AlphaToCoverageEnable: false.into(),
            IndependentBlendEnable: false.into(),
            RenderTarget: [plus_target; 8],
        };
        let mut plus_blend_state = None;
        // SAFETY: 合成本身只读结构；接口由返回结构体持有。
        unsafe {
            device.CreateBlendState(&plus_desc, Some(&mut plus_blend_state))?;
        }
        let plus_blend_state = plus_blend_state
            .ok_or_else(|| other_error("CreateBlendState 未返回加色混合状态"))?;

        let point_sampler =
            create_sampler(device, D3D11_FILTER_MIN_MAG_MIP_POINT)?;
        let linear_sampler =
            create_sampler(device, D3D11_FILTER_MIN_MAG_MIP_LINEAR)?;

        let rasterizer_desc = D3D11_RASTERIZER_DESC {
            FillMode: D3D11_FILL_SOLID,
            CullMode: windows::Win32::Graphics::Direct3D11::D3D11_CULL_NONE,
            FrontCounterClockwise: false.into(),
            DepthBias: 0,
            DepthBiasClamp: 0.0,
            SlopeScaledDepthBias: 0.0,
            DepthClipEnable: true.into(),
            ScissorEnable: false.into(),
            MultisampleEnable: false.into(),
            AntialiasedLineEnable: false.into(),
        };
        let mut rasterizer = None;
        // SAFETY: 光栅化状态只读结构；接口持有于结构体。
        unsafe {
            device.CreateRasterizerState(&rasterizer_desc, Some(&mut rasterizer))?;
        }
        let rasterizer =
            rasterizer.ok_or_else(|| other_error("CreateRasterizerState 未返回状态"))?;

        let mut text_engine = DWriteEngine::new();
        text_engine.set_scale(dpi);
        let (white_texture, white_srv) =
            create_texture_srv(device, 1, 1, &[255, 255, 255, 255])?;

        Ok(Self {
            vertex_shader,
            pixel_shader,
            circle_pixel_shader,
            input_layout,
            vertex_buffer,
            blend_state,
            plus_blend_state,
            point_sampler,
            linear_sampler,
            rasterizer,
            textures: HashMap::new(),
            labels: HashMap::new(),
            text_engine,
            _white_texture: white_texture,
            white_srv,
            frame_no: 0,
            total_images: 0,
            total_quads: 0,
        })
    }

    fn configure(&self, context: &ID3D11DeviceContext, width: u32, height: u32) {
        // SAFETY: 所有状态接口都由本结构体持有且存活；viewport 数组在调用期间有效。
        unsafe {
            context.VSSetShader(&self.vertex_shader, None);
            context.PSSetShader(&self.pixel_shader, None);
            context.IASetInputLayout(&self.input_layout);
            context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            context.OMSetBlendState(&self.blend_state, Some(&[0.0; 4]), u32::MAX);
            context.RSSetState(&self.rasterizer);
            let viewport = D3D11_VIEWPORT {
                TopLeftX: 0.0,
                TopLeftY: 0.0,
                Width: width as f32,
                Height: height as f32,
                MinDepth: 0.0,
                MaxDepth: 1.0,
            };
            context.RSSetViewports(Some(&[viewport]));
        }
    }

    fn texture_srv(
        &mut self,
        device: &ID3D11Device,
        bitmap: &Rc<RgbaBitmap>,
        frame_no: u64,
    ) -> ProbeResult<ID3D11ShaderResourceView> {
        let key = TextureKey {
            ptr: Rc::as_ptr(bitmap) as usize,
            len: bitmap.rgba.len(),
            w: bitmap.w,
            h: bitmap.h,
        };
        if let Some(entry) = self.textures.get_mut(&key) {
            entry.last_used = frame_no;
            return Ok(entry.srv.clone());
        }
        let expected = (bitmap.w as usize)
            .checked_mul(bitmap.h as usize)
            .and_then(|n| n.checked_mul(4))
            .ok_or_else(|| other_error("位图尺寸过大，无法创建 GPU 纹理"))?;
        if bitmap.rgba.len() < expected {
            return Err(other_error(format!(
                "位图缓冲过短：{} < {}",
                bitmap.rgba.len(),
                expected
            )));
        }
        let pixels = premultiply_bgra(bitmap);
        let (texture, srv) =
            create_texture_srv(device, bitmap.w, bitmap.h, &pixels)?;
        let entry = CachedTexture {
            _texture: texture,
            srv: srv.clone(),
            _source: Rc::clone(bitmap),
            last_used: frame_no,
            bytes: expected,
        };
        self.textures.insert(key, entry);
        Ok(srv)
    }

    #[allow(clippy::too_many_arguments)]
    fn label_srv(
        &mut self,
        device: &ID3D11Device,
        view: &PetView,
        rect: &CoreRect,
        text: &str,
        size: f32,
        color: Argb,
        italic: bool,
        frame_no: u64,
    ) -> ProbeResult<(ID3D11ShaderResourceView, f32, f32, u32, u32)> {
        let key = LabelKey {
            text: text.to_owned(),
            size_bits: size.to_bits(),
            rect_x_bits: rect.x.to_bits(),
            rect_y_bits: rect.y.to_bits(),
            rect_w_bits: rect.w.to_bits(),
            rect_h_bits: rect.h.to_bits(),
            color: color.0,
            italic,
            dpi_bits: view.dpi.to_bits(),
            scale_bits: view.scale.to_bits(),
            dx_bits: view.dx.to_bits(),
            dy_bits: view.dy.to_bits(),
        };
        if let Some(entry) = self.labels.get_mut(&key) {
            entry.last_used = frame_no;
            return Ok((
                entry.srv.clone(),
                entry.dest_x,
                entry.dest_y,
                entry.width,
                entry.height,
            ));
        }
        let raster =
            rasterize_label(&mut self.text_engine, view, rect, text, size, color, italic)?;
        let (texture, srv) =
            create_texture_srv(device, raster.width, raster.height, &raster.pixels)?;
        let bytes = raster.pixels.len();
        self.labels.insert(
            key,
            CachedLabel {
                _texture: texture,
                srv: srv.clone(),
                dest_x: raster.dest_x,
                dest_y: raster.dest_y,
                width: raster.width,
                height: raster.height,
                last_used: frame_no,
                bytes,
            },
        );
        Ok((srv, raster.dest_x, raster.dest_y, raster.width, raster.height))
    }

    fn evict_caches(&mut self, frame_no: u64) {
        self.textures
            .retain(|_, entry| frame_no.saturating_sub(entry.last_used) <= TEXTURE_KEEP_FRAMES);
        self.labels
            .retain(|_, entry| frame_no.saturating_sub(entry.last_used) <= LABEL_KEEP_FRAMES);
    }

    fn draw(
        &mut self,
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        draw_list: &DrawList,
        view: &PetView,
        window_w: u32,
        window_h: u32,
    ) -> ProbeResult<(u32, u32)> {
        let frame_no = self.frame_no;
        let mut vertices = Vec::<SpriteVertex>::new();
        let mut batches = Vec::<DrawBatch>::new();
        let mut alpha_stack = Vec::<f32>::new();
        let mut alpha_now = 1.0_f32;
        let mut image_count = 0_u64;
        let images = draw_list.images();
        let white_srv = self.white_srv.clone();
        let dpi = view.dpi;
        let window_w_f = window_w as f32;
        let window_h_f = window_h as f32;
        for cmd in draw_list.ordered() {
            match cmd {
                DrawCmd::PushAlpha(a) => {
                    alpha_now *= a.clamp(0.0, 1.0);
                    alpha_stack.push(alpha_now);
                }
                DrawCmd::PopAlpha => {
                    alpha_stack.pop();
                    alpha_now = alpha_stack.last().copied().unwrap_or(1.0);
                }
                DrawCmd::Clear(_) => {
                    // 本探针每帧在绘制前已整张清为透明；Clear 指令在 idle 中没有出现的需要。
                }
                DrawCmd::Image {
                    idx,
                    dest,
                    alpha,
                    nearest,
                    angle,
                } => {
                    let Some(bitmap) = images.get(*idx) else {
                        continue;
                    };
                    let x = view.x(dest.x).round() as i32;
                    let y = view.y(dest.y).round() as i32;
                    let w = view.len(dest.w).max(1.0).round() as i32;
                    let h = view.len(dest.h).max(1.0).round() as i32;
                    let x_px = x as f32 * view.dpi;
                    let y_px = y as f32 * view.dpi;
                    let w_px = w as f32 * view.dpi;
                    let h_px = h as f32 * view.dpi;
                    let srv = self.texture_srv(device, bitmap, frame_no)?;
                    ensure_quad_room(&vertices)?;
                    let start = u32::try_from(vertices.len())
                        .map_err(|_| other_error("顶点数量溢出"))?;
                    let a = (*alpha * alpha_now).clamp(0.0, 1.0);
                    push_sprite_quad(
                        &mut vertices,
                        x_px,
                        y_px,
                        w_px,
                        h_px,
                        *angle,
                        [a, a, a, a],
                        window_w_f,
                        window_h_f,
                    );
                    let point = *nearest && angle.abs() < 1e-6;
                    push_batch(&mut batches, start, 6, &srv, point, false, false);
                    image_count += 1;
                }
                DrawCmd::Fill {
                    shape,
                    paint,
                    alpha,
                    blend,
                } => {
                    let plus = blend_is_plus(*blend)?;
                    let color = solid_paint(paint)?;
                    let qcolor =
                        premultiply_color(color, (*alpha * alpha_now).clamp(0.0, 1.0));
                    match shape {
                        Shape::Rect { rect, radius } => {
                            if *radius > 0.0 {
                                return Err(other_error("探针暂不支持圆角矩形 Fill"));
                            }
                            emit_solid_quad(
                                &mut vertices,
                                &mut batches,
                                &white_srv,
                                view.x(rect.x),
                                view.y(rect.y),
                                view.len(rect.w),
                                view.len(rect.h),
                                qcolor,
                                plus,
                                dpi,
                                window_w_f,
                                window_h_f,
                            )?;
                        }
                        Shape::Circle { center, radius } => {
                            emit_fill_circle(
                                &mut vertices,
                                &mut batches,
                                &white_srv,
                                view.x(center.x),
                                view.y(center.y),
                                view.len(*radius),
                                qcolor,
                                plus,
                                dpi,
                                window_w_f,
                                window_h_f,
                            )?;
                        }
                        Shape::Polyline { points, closed } => {
                            if !*closed {
                                return Err(other_error(
                                    "探针只支持闭合 Polyline 的 Fill",
                                ));
                            }
                            let mapped: Vec<(f32, f32)> = draw_list
                                .range(*points)
                                .iter()
                                .map(|p| (view.x(p.x), view.y(p.y)))
                                .collect();
                            emit_fill_polygon(
                                &mut vertices,
                                &mut batches,
                                &white_srv,
                                &mapped,
                                qcolor,
                                plus,
                                dpi,
                                window_w_f,
                                window_h_f,
                            )?;
                        }
                        _ => {
                            return Err(other_error(
                                "探针暂不支持 Ellipse/Line 的 Fill",
                            ));
                        }
                    }
                }
                DrawCmd::Stroke {
                    shape,
                    paint,
                    alpha,
                    width,
                    blend,
                    ..
                } => {
                    let Shape::Rect { rect, radius } = shape else {
                        return Err(other_error(
                            "E3.3 探针暂不支持非矩形 Stroke",
                        ));
                    };
                    if *radius > 0.0 {
                        return Err(other_error("E3.3 探针暂不支持圆角矩形 Stroke"));
                    }
                    let plus = blend_is_plus(*blend)?;
                    let stroke_width = view.len(*width);
                    if stroke_width <= 0.0 {
                        continue;
                    }
                    let color = solid_paint(paint)?;
                    let qcolor =
                        premultiply_color(color, (*alpha * alpha_now).clamp(0.0, 1.0));
                    let x = view.x(rect.x);
                    let y = view.y(rect.y);
                    let w = view.len(rect.w);
                    let h = view.len(rect.h);
                    let hw = stroke_width * 0.5;
                    emit_solid_quad(
                        &mut vertices,
                        &mut batches,
                        &white_srv,
                        x - hw,
                        y - hw,
                        w + 2.0 * hw,
                        2.0 * hw,
                        qcolor,
                        plus,
                        dpi,
                        window_w_f,
                        window_h_f,
                    )?;
                    emit_solid_quad(
                        &mut vertices,
                        &mut batches,
                        &white_srv,
                        x - hw,
                        y + h - hw,
                        w + 2.0 * hw,
                        2.0 * hw,
                        qcolor,
                        plus,
                        dpi,
                        window_w_f,
                        window_h_f,
                    )?;
                    if h > 2.0 * hw {
                        emit_solid_quad(
                            &mut vertices,
                            &mut batches,
                            &white_srv,
                            x - hw,
                            y + hw,
                            2.0 * hw,
                            h - 2.0 * hw,
                            qcolor,
                            plus,
                            dpi,
                            window_w_f,
                            window_h_f,
                        )?;
                        emit_solid_quad(
                            &mut vertices,
                            &mut batches,
                            &white_srv,
                            x + w - hw,
                            y + hw,
                            2.0 * hw,
                            h - 2.0 * hw,
                            qcolor,
                            plus,
                            dpi,
                            window_w_f,
                            window_h_f,
                        )?;
                    }
                }
                DrawCmd::TextInBox {
                    rect,
                    text,
                    size,
                    color,
                    alpha,
                    italic,
                } => {
                    if text.is_empty() || *size <= 0.0 {
                        continue;
                    }
                    ensure_quad_room(&vertices)?;
                    let (srv, dest_x, dest_y, tex_w, tex_h) = self.label_srv(
                        device, view, rect, text, *size, *color, *italic, frame_no,
                    )?;
                    let a = ((*alpha).unwrap_or(1.0) * alpha_now).clamp(0.0, 1.0);
                    let start = u32::try_from(vertices.len())
                        .map_err(|_| other_error("顶点数量溢出"))?;
                    push_sprite_quad(
                        &mut vertices,
                        dest_x,
                        dest_y,
                        tex_w as f32,
                        tex_h as f32,
                        0.0,
                        [a, a, a, a],
                        window_w_f,
                        window_h_f,
                    );
                    push_batch(&mut batches, start, 6, &srv, true, false, false);
                }
                DrawCmd::Text { .. } | DrawCmd::TextCentered { .. } => {
                    return Err(other_error(format!(
                        "E3.3 探针暂不支持 DrawCmd::{}",
                        command_name(cmd)
                    )));
                }
            }
        }

        let batch_count = u32::try_from(batches.len()).map_err(|_| other_error("批次数溢出"))?;
        let quad_count =
            u32::try_from(vertices.len() / 6).map_err(|_| other_error("四边形数溢出"))?;
        if !batches.is_empty() {
            let byte_len = vertices
                .len()
                .checked_mul(std::mem::size_of::<SpriteVertex>())
                .ok_or_else(|| other_error("顶点字节数溢出"))?;
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            // SAFETY: vertex_buffer 由同一设备创建并存活；Map 成功后复制 vertices 的字节，
            // 每个返回路径都会 Unmap。
            unsafe {
                context.Map(
                    &self.vertex_buffer,
                    0,
                    D3D11_MAP_WRITE_DISCARD,
                    0,
                    Some(&mut mapped),
                )?;
                if mapped.pData.is_null() {
                    context.Unmap(&self.vertex_buffer, 0);
                    return Err(other_error("映射顶点缓冲失败：pData 为空"));
                }
                std::ptr::copy_nonoverlapping(
                    vertices.as_ptr().cast::<u8>(),
                    mapped.pData.cast::<u8>(),
                    byte_len,
                );
                context.Unmap(&self.vertex_buffer, 0);
            }

            let buffers = [Some(self.vertex_buffer.clone())];
            let strides = [std::mem::size_of::<SpriteVertex>() as u32];
            let offsets = [0u32];
            // SAFETY: 数组在调用期间有效；缓冲由本结构体持有且与设备匹配。
            unsafe {
                context.IASetVertexBuffers(
                    0,
                    1,
                    Some(buffers.as_ptr()),
                    Some(strides.as_ptr()),
                    Some(offsets.as_ptr()),
                );
                for batch in &batches {
                    let pixel_shader = if batch.circle {
                        &self.circle_pixel_shader
                    } else {
                        &self.pixel_shader
                    };
                    context.PSSetShader(pixel_shader, None);
                    let blend_state = if batch.plus {
                        &self.plus_blend_state
                    } else {
                        &self.blend_state
                    };
                    context.OMSetBlendState(blend_state, Some(&[0.0; 4]), u32::MAX);
                    let sampler = if batch.point {
                        &self.point_sampler
                    } else {
                        &self.linear_sampler
                    };
                    context.PSSetSamplers(0, Some(&[Some(sampler.clone())]));
                    context.PSSetShaderResources(0, Some(&[Some(batch.srv.clone())]));
                    context.Draw(batch.count, batch.start);
                }
                let null_views: [Option<ID3D11ShaderResourceView>; 1] = [None];
                context.PSSetShaderResources(0, Some(&null_views));
            }
        }

        self.total_images = self.total_images.saturating_add(image_count);
        self.total_quads = self.total_quads.saturating_add(quad_count as u64);
        self.frame_no = frame_no.saturating_add(1);
        self.evict_caches(frame_no);
        Ok((batch_count, quad_count))
    }

    fn stats(&self) -> (u64, u64, usize, usize, usize) {
        let texture_bytes: usize = self.textures.values().map(|entry| entry.bytes).sum();
        let label_bytes: usize = self.labels.values().map(|entry| entry.bytes).sum();
        (
            self.total_images,
            self.total_quads,
            self.textures.len(),
            self.labels.len(),
            texture_bytes + label_bytes,
        )
    }
}

fn create_sampler(
    device: &ID3D11Device,
    filter: D3D11_FILTER,
) -> ProbeResult<ID3D11SamplerState> {
    let sampler_desc = D3D11_SAMPLER_DESC {
        Filter: filter,
        AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
        AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
        AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
        MipLODBias: 0.0,
        MaxAnisotropy: 1,
        ComparisonFunc: D3D11_COMPARISON_ALWAYS,
        BorderColor: [0.0; 4],
        MinLOD: 0.0,
        MaxLOD: 0.0,
    };
    let mut sampler = None;
    // SAFETY: 采样器描述只读；接口由返回结构体持有。
    unsafe {
        device.CreateSamplerState(&sampler_desc, Some(&mut sampler))?;
    }
    sampler.ok_or_else(|| other_error("CreateSamplerState 未返回采样器"))
}

fn create_texture_srv(
    device: &ID3D11Device,
    width: u32,
    height: u32,
    pixels: &[u8],
) -> ProbeResult<(ID3D11Texture2D, ID3D11ShaderResourceView)> {
    let expected = (width as usize)
        .checked_mul(height as usize)
        .and_then(|n| n.checked_mul(4))
        .ok_or_else(|| other_error("纹理尺寸溢出"))?;
    if pixels.len() < expected {
        return Err(other_error(format!(
            "纹理像素不足：{} < {}",
            pixels.len(),
            expected
        )));
    }
    let desc = D3D11_TEXTURE2D_DESC {
        Width: width,
        Height: height,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_IMMUTABLE,
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let init = D3D11_SUBRESOURCE_DATA {
        pSysMem: pixels.as_ptr().cast::<c_void>(),
        SysMemPitch: width
            .checked_mul(4)
            .ok_or_else(|| other_error("纹理行跨度溢出"))?,
        SysMemSlicePitch: 0,
    };
    let mut texture = None;
    // SAFETY: 像素缓冲在调用期间有效；纹理由返回元组与调用方缓存持有。
    unsafe {
        device.CreateTexture2D(&desc, Some(&init), Some(&mut texture))?;
    }
    let texture = texture.ok_or_else(|| other_error("CreateTexture2D 未返回纹理"))?;
    let mut srv = None;
    // SAFETY: 纹理存活；SRV 由返回元组与调用方缓存持有。
    unsafe {
        device.CreateShaderResourceView(&texture, None, Some(&mut srv))?;
    }
    let srv = srv
        .ok_or_else(|| other_error("CreateShaderResourceView 未返回视图"))?;
    Ok((texture, srv))
}

fn swizzle_rb_inplace(pixels: &mut [u8]) {
    for px in pixels.chunks_exact_mut(4) {
        px.swap(0, 2);
    }
}

fn ensure_quad_room(vertices: &[SpriteVertex]) -> ProbeResult<()> {
    ensure_vertex_room(vertices, 6)
}

fn ensure_vertex_room(vertices: &[SpriteVertex], additional: usize) -> ProbeResult<()> {
    if vertices.len() + additional > MAX_SPRITE_VERTICES {
        return Err(other_error(format!(
            "单帧顶点数超过探针上限 {MAX_SPRITE_VERTICES}"
        )));
    }
    Ok(())
}

fn push_batch(
    batches: &mut Vec<DrawBatch>,
    start: u32,
    count: u32,
    srv: &ID3D11ShaderResourceView,
    point: bool,
    plus: bool,
    circle: bool,
) {
    if let Some(last) = batches.last_mut() {
        if last.start + last.count == start
            && last.point == point
            && last.plus == plus
            && last.circle == circle
            && last.srv.as_raw() == srv.as_raw()
        {
            last.count += count;
            return;
        }
    }
    batches.push(DrawBatch {
        start,
        count,
        srv: srv.clone(),
        point,
        plus,
        circle,
    });
}

fn premultiply_color(color: Argb, alpha_mul: f32) -> [f32; 4] {
    let a = (color.a() as f32 / 255.0 * alpha_mul).clamp(0.0, 1.0);
    [
        color.r() as f32 / 255.0 * a,
        color.g() as f32 / 255.0 * a,
        color.b() as f32 / 255.0 * a,
        a,
    ]
}

fn solid_paint(paint: &DrawPaint) -> ProbeResult<Argb> {
    match paint {
        DrawPaint::Solid(argb, DrawBlendMode::SourceOver) => Ok(*argb),
        _ => Err(other_error("E3.3 探针当前只支持 SourceOver 纯色 Paint")),
    }
}

fn blend_is_plus(blend: DrawBlend) -> ProbeResult<bool> {
    match blend {
        DrawBlend::SourceOver => Ok(false),
        DrawBlend::Plus => Ok(true),
        DrawBlend::Clear => Err(other_error(
            "探针暂不支持 Clear 混合（聚光灯等需后续实现或 CPU 回退）",
        )),
    }
}

/// 与 windui 的 `align_to_device` 同口径：矩形边缘吸到物理像素整数边界，`.5` 向正无穷。
/// CPU 光栅会把 `Shape::Rect` 的每个 `fill_rect` 这样对齐；GPU 若用未对齐的顶点坐标，
/// 1px 的键盘青色描边会整行错位（E3.4 同帧对照发现的首个真实差异）。
fn snap_phys(value: f32) -> f32 {
    let rounded = value.round();
    if rounded - value == -0.5 {
        rounded + 1.0
    } else {
        rounded
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_solid_quad(
    vertices: &mut Vec<SpriteVertex>,
    batches: &mut Vec<DrawBatch>,
    white_srv: &ID3D11ShaderResourceView,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    color: [f32; 4],
    plus: bool,
    dpi: f32,
    window_w: f32,
    window_h: f32,
) -> ProbeResult<()> {
    if w <= 0.0 || h <= 0.0 {
        return Ok(());
    }
    // CPU 的 `SkiaCanvas::fill_rect` 在逻辑坐标 → 物理像素时先按 `align_to_device`
    // 对齐；这里直接对齐到窗口物理像素。四个边分别取整，再还原宽高。
    let x0 = snap_phys(x * dpi);
    let y0 = snap_phys(y * dpi);
    let x1 = snap_phys((x + w) * dpi);
    let y1 = snap_phys((y + h) * dpi);
    let (pw, ph) = (x1 - x0, y1 - y0);
    if pw <= 0.0 || ph <= 0.0 {
        return Ok(());
    }
    ensure_quad_room(vertices)?;
    let start = u32::try_from(vertices.len()).map_err(|_| other_error("顶点数量溢出"))?;
    push_sprite_quad(
        vertices,
        x0,
        y0,
        pw,
        ph,
        0.0,
        color,
        window_w,
        window_h,
    );
    push_batch(batches, start, 6, white_srv, true, plus, false);
    Ok(())
}

/// 圆形的抗锯齿由像素着色器按 SDF 完成；这里只发覆盖圆外接框的 quad，
/// uv 取 0..1 供着色器还原 -1..1 的局部坐标。
#[allow(clippy::too_many_arguments)]
fn emit_fill_circle(
    vertices: &mut Vec<SpriteVertex>,
    batches: &mut Vec<DrawBatch>,
    white_srv: &ID3D11ShaderResourceView,
    cx: f32,
    cy: f32,
    radius: f32,
    color: [f32; 4],
    plus: bool,
    dpi: f32,
    window_w: f32,
    window_h: f32,
) -> ProbeResult<()> {
    if !(radius > 0.0) {
        return Ok(());
    }
    ensure_quad_room(vertices)?;
    let start = u32::try_from(vertices.len()).map_err(|_| other_error("顶点数量溢出"))?;
    let r = radius * dpi;
    push_sprite_quad(
        vertices,
        cx * dpi - r,
        cy * dpi - r,
        2.0 * r,
        2.0 * r,
        0.0,
        color,
        window_w,
        window_h,
    );
    push_batch(batches, start, 6, white_srv, true, plus, true);
    Ok(())
}

fn polygon_is_convex(points: &[(f32, f32)]) -> bool {
    let n = points.len();
    if n < 3 {
        return false;
    }
    let mut sign = 0.0_f32;
    for i in 0..n {
        let a = points[i];
        let b = points[(i + 1) % n];
        let c = points[(i + 2) % n];
        let cross = (b.0 - a.0) * (c.1 - b.1) - (b.1 - a.1) * (c.0 - b.0);
        if cross.abs() <= 1e-5 {
            continue;
        }
        if sign == 0.0 {
            sign = cross;
        } else if sign * cross < 0.0 {
            return false;
        }
    }
    true
}

/// 闭合凸多边形的 Fill：从首点做三角扇。CPU 的 `fill_polygon` 支持任意
/// 路径（含非凸），探针只接受凸多边形，非凸立即报错以免静默画错。
#[allow(clippy::too_many_arguments)]
fn emit_fill_polygon(
    vertices: &mut Vec<SpriteVertex>,
    batches: &mut Vec<DrawBatch>,
    white_srv: &ID3D11ShaderResourceView,
    points: &[(f32, f32)],
    color: [f32; 4],
    plus: bool,
    dpi: f32,
    window_w: f32,
    window_h: f32,
) -> ProbeResult<()> {
    if points.len() < 3 {
        return Ok(());
    }
    if !polygon_is_convex(points) {
        return Err(other_error("探针暂不支持非凸 Polyline Fill"));
    }
    let extra = (points.len() - 2)
        .checked_mul(3)
        .ok_or_else(|| other_error("多边形顶点数溢出"))?;
    ensure_vertex_room(vertices, extra)?;
    let start = u32::try_from(vertices.len()).map_err(|_| other_error("顶点数量溢出"))?;
    let mut push = |x: f32, y: f32| {
        let px = x * dpi;
        let py = y * dpi;
        vertices.push(SpriteVertex {
            pos: [
                px / window_w * 2.0 - 1.0,
                1.0 - py / window_h * 2.0,
            ],
            uv: [0.0, 0.0],
            color,
        });
    };
    let first = points[0];
    for i in 1..(points.len() - 1) {
        push(first.0, first.1);
        push(points[i].0, points[i].1);
        push(points[i + 1].0, points[i + 1].1);
    }
    push_batch(batches, start, extra as u32, white_srv, true, plus, false);
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn rasterize_label(
    engine: &mut DWriteEngine,
    view: &PetView,
    rect: &CoreRect,
    text: &str,
    size_world: f32,
    color: Argb,
    italic: bool,
) -> ProbeResult<LabelRaster> {
    let dpi = view.dpi;
    engine.set_scale(dpi);
    let initial_size = view.len(size_world);
    if !(initial_size > 0.0) {
        return Err(other_error("E3.3 标签字号必须为正"));
    }
    let avail = (view.len(rect.w) - TEXT_FIT_PAD * 2.0).max(1.0);
    let mut measure_pixels = vec![0u8; 4];
    let (fitted_size, measured_width, text_w, text_h, ascent) = {
        let mut target = DibTarget::new(&mut measure_pixels, 1, 1);
        let mut canvas = target.make_canvas(&mut *engine, dpi);
        let w0 = canvas
            .measure_text(
                text,
                &TextStyle::new(initial_size).with_italic(italic),
            )
            .w as f32;
        let fitted = if w0 > avail && w0 > 0.0 {
            (initial_size * avail / w0).max(initial_size * MIN_FIT_SCALE)
        } else {
            initial_size
        };
        let style = TextStyle::new(fitted).with_italic(italic);
        let measured = canvas.measure_text(text, &style);
        let line = canvas.text_line_metrics(text, &style);
        (
            fitted,
            measured.w as f32,
            measured.w.max(1),
            line.height().ceil().max(1.0) as i32,
            line.ascent,
        )
    };
    let px_w = (text_w as f32 * dpi).ceil().max(1.0) as u32;
    let px_h = (text_h as f32 * dpi).ceil().max(1.0) as u32;
    let byte_len = (px_w as usize)
        .checked_mul(px_h as usize)
        .and_then(|n| n.checked_mul(4))
        .ok_or_else(|| other_error("标签纹理尺寸溢出"))?;
    let mut pixels = vec![0u8; byte_len];
    {
        let mut target = DibTarget::new(&mut pixels, px_w, px_h);
        let mut canvas = target.make_canvas(&mut *engine, dpi);
        let style = TextStyle::new(fitted_size).with_italic(italic);
        canvas.draw_text(
            text,
            Rect::new(0, 0, text_w, text_h),
            Color::rgba(color.r(), color.g(), color.b(), color.a()),
            Align::Start,
            &style,
        );
    }
    swizzle_rb_inplace(&mut pixels);

    let center_x = view.x(rect.x + rect.w * 0.5);
    let center_y = view.y(rect.y + rect.h * 0.5);
    let baseline = center_y + DIGIT_CAP_HEIGHT_EM * 0.5 * fitted_size;
    let logical_x = (center_x - measured_width / 2.0).round() as i32;
    let logical_y = (baseline - ascent).round() as i32;
    Ok(LabelRaster {
        width: px_w,
        height: px_h,
        pixels,
        dest_x: logical_x as f32 * dpi,
        dest_y: logical_y as f32 * dpi,
    })
}

#[allow(clippy::too_many_arguments)]
fn push_sprite_quad(
    vertices: &mut Vec<SpriteVertex>,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    angle_turns: f32,
    color: [f32; 4],
    window_w: f32,
    window_h: f32,
) {
    let cx = x + w * 0.5;
    let cy = y + h * 0.5;
    let hw = w * 0.5;
    let hh = h * 0.5;
    let angle = angle_turns * std::f32::consts::TAU;
    let (sin, cos) = angle.sin_cos();
    let rotate = |dx: f32, dy: f32| -> [f32; 2] {
        [
            cx + dx * cos - dy * sin,
            cy + dx * sin + dy * cos,
        ]
    };
    let p0 = rotate(-hw, -hh);
    let p1 = rotate(hw, -hh);
    let p2 = rotate(hw, hh);
    let p3 = rotate(-hw, hh);
    let points = [p0, p1, p2, p3];
    let uvs = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
    let indices = [0usize, 1, 2, 0, 2, 3];
    for index in indices {
        let [px, py] = points[index];
        let nx = px / window_w * 2.0 - 1.0;
        let ny = 1.0 - py / window_h * 2.0;
        vertices.push(SpriteVertex {
            pos: [nx, ny],
            uv: uvs[index],
            color,
        });
    }
}

fn command_name(cmd: &DrawCmd) -> &'static str {
    match cmd {
        DrawCmd::Fill { .. } => "Fill",
        DrawCmd::Stroke { .. } => "Stroke",
        DrawCmd::PushAlpha(_) => "PushAlpha",
        DrawCmd::PopAlpha => "PopAlpha",
        DrawCmd::Clear(_) => "Clear",
        DrawCmd::Image { .. } => "Image",
        DrawCmd::Text { .. } => "Text",
        DrawCmd::TextCentered { .. } => "TextCentered",
        DrawCmd::TextInBox { .. } => "TextInBox",
    }
}

fn premultiply_bgra(image: &RgbaBitmap) -> Vec<u8> {
    let mut out = vec![0u8; image.rgba.len()];
    for (src, dst) in image.rgba.chunks_exact(4).zip(out.chunks_exact_mut(4)) {
        let alpha = src[3] as u32;
        let r = (src[0] as u32 * alpha + 127) / 255;
        let g = (src[1] as u32 * alpha + 127) / 255;
        let b = (src[2] as u32 * alpha + 127) / 255;
        dst[0] = b as u8;
        dst[1] = g as u8;
        dst[2] = r as u8;
        dst[3] = src[3];
    }
    out
}

fn compile_shader(
    source: &str,
    source_name: PCSTR,
    entry: PCSTR,
    target: PCSTR,
) -> ProbeResult<Vec<u8>> {
    let mut blob: Option<ID3DBlob> = None;
    let mut errors: Option<ID3DBlob> = None;
    // SAFETY: `source` 在本调用期间有效；D3DCompile 只读取它。
    let result = unsafe {
        D3DCompile(
            source.as_ptr().cast::<c_void>(),
            source.len(),
            source_name,
            None,
            None::<&ID3DInclude>,
            entry,
            target,
            0,
            0,
            &mut blob,
            Some(&mut errors),
        )
    };
    if let Err(err) = result {
        let detail = errors.as_ref().map(read_blob_text).unwrap_or_default();
        return Err(other_error(format!("D3DCompile 失败: {err}; {detail}")));
    }
    let blob = blob.ok_or_else(|| other_error("D3DCompile 未返回字节码"))?;
    // SAFETY: D3DCompile 返回的 blob 在本函数中保持存活；指针指向其内部只读缓冲。
    let bytes = unsafe {
        let size = blob.GetBufferSize();
        if size == 0 {
            &[]
        } else {
            std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), size)
        }
    };
    Ok(bytes.to_vec())
}

fn read_blob_text(blob: &ID3DBlob) -> String {
    // SAFETY: `blob` 在调用方作用域内存活，`GetBufferPointer` 指向其内部缓冲。
    unsafe {
        let size = blob.GetBufferSize();
        if size == 0 {
            return String::new();
        }
        let bytes = std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), size);
        String::from_utf8_lossy(bytes).into_owned()
    }
}

static WND_LOG: OnceLock<std::sync::Mutex<Option<std::fs::File>>> = OnceLock::new();

fn log_wnd_message(msg: u32, wparam: WPARAM, lparam: LPARAM, result: LRESULT) {
    let log = WND_LOG.get_or_init(|| {
        let file = std::env::var_os("E3_WND_LOG").and_then(|path| {
            std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
                .ok()
        });
        std::sync::Mutex::new(file)
    });
    if let Ok(mut guard) = log.lock() {
        if let Some(file) = guard.as_mut() {
            let _ = writeln!(
                file,
                "msg=0x{msg:04X} wparam=0x{:X} lparam=0x{:X} result=0x{:X}",
                wparam.0, lparam.0, result.0
            );
        }
    }
}

/// 只切换 `WS_EX_TRANSPARENT`，保留 `WS_EX_LAYERED` 和其余扩展样式。
///
/// 与 windui 的 `LayeredBackend::toggle_click_through` 同一条路径：改样式位后，
/// 必须用 `SetWindowPos(SWP_FRAMECHANGED)` 刷新非客户区；不能改分层属性，否则会离开
/// DComp/DXGI 控制的那套合成方式。这里仅作探针验证，不是正式控制协议。
fn toggle_click_through_style(hwnd: HWND) {
    // SAFETY: hwnd 是窗口过程传入的存活窗口；两个 Set/Get 的索引与样式位均为 Windows 常量。
    // SetWindowPos 只请求刷新非客户区，不移动/缩放/改变 Z 序，也不激活窗口。
    unsafe {
        let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let bit = WS_EX_TRANSPARENT.0 as isize;
        let toggled = if style & bit != 0 {
            style & !bit
        } else {
            style | bit
        };
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, toggled);
        let _ = SetWindowPos(
            hwnd,
            None,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        );
    }
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let result = match msg {
        WM_NCHITTEST if NCHIT_THROUGH.load(Ordering::Relaxed) => LRESULT(-1),
        WM_APP_TOGGLE_CLICK_THROUGH => {
            toggle_click_through_style(hwnd);
            LRESULT(0)
        }
        _ => {
            // SAFETY: 窗口过程只把系统消息原样转给 DefWindowProcW；各句柄与参数由系统传入。
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
    };
    if matches!(
        msg,
        WM_NCHITTEST
            | WM_MOUSEMOVE
            | WM_LBUTTONDOWN
            | WM_LBUTTONUP
            | WM_MOUSEACTIVATE
            | WM_NCACTIVATE
            | WM_APP_TOGGLE_CLICK_THROUGH
    ) {
        log_wnd_message(msg, wparam, lparam, result);
    }
    result
}
