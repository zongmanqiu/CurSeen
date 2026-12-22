//! E3 最小 GPU 合成探针：Direct3D11 + DXGI flip-model + DirectComposition。
//!
//! 目的：在**独立 exe** 里验证不经 windui、不改产品代码的最小透明覆盖层链路：
//! D3D11 设备 -> 带 alpha 的 BGRA8 纹理 -> 着色器绘制 -> `IDXGISwapChain1`
//! （`CreateSwapChainForComposition`）-> DirectComposition 视觉树 -> 顶层 `WS_POPUP` 窗。
//!
//! 这还不是键盘桌宠的正式渲染器：只验证透明窗口、翻转链、DirectComposition 合成与最小
//! GPU 管线是否能跑通，作为 E4 是否继续 GPU 路线的实测依据。E2 的 CPU 回退保持不变。
//!
//! 跑法（在 `main/` 下）：
//! `cargo run --release --example dcomp_gpu_probe -- --texture assets/Keyboard/skins/twintri.png`
//!
//! 参数：
//! - `--texture <png>`：源图（非预乘 RGBA；默认 `assets/Keyboard/skins/twintri.png`）
//! - `--live <active|idle>`：不用静态图，跑真实键盘桌宠的 CPU→BGRA 帧并交给 DComp 合成
//! - `--width` / `--height`：窗口物理尺寸（默认 960x480）
//! - `--x` / `--y`：窗口左上角（默认居中）
//! - `--frames`：帧数，`0` 表示一直跑（默认 300）
//! - `--interval-ms`：目标帧间隔（默认 33）
//! - `--ready-file <path>`：第一帧 `Present` 后写此文件，供外部截图脚本等待
//!
//! 注意：DirectComposition 自 Windows 8 起可用；Win7、远程会话等场景需要 CPU 回退，
//! 不在本探针范围内。窗口不激活、不进任务栏，只作为一次性视觉/成本探针。

use std::error::Error;
use std::ffi::c_void;
use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::time::{Duration, Instant};

use curseen_ui::core::image::{load_png, RgbaBitmap};
use curseen_ui::core::config::{Config, LiveMode};
use curseen_ui::core::events::{InputEvent, KeyCode, Modifiers};
use curseen_ui::core::geometry::ScreenRect;
use curseen_ui::platform::display::{dpi_scale, virtual_screen};
use curseen_ui::runtime::render::translate_offset;
use curseen_ui::runtime::Runtime;
use windui::render::{DibTarget, RenderTarget};
use windui::text::{DWriteEngine, TextEngine};
use windows::core::{IUnknown, Interface, PCSTR, PCWSTR};
use windows::Win32::Foundation::{HMODULE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL_11_0, D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP,
    ID3DBlob, ID3DInclude,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, D3D11_BIND_CONSTANT_BUFFER, D3D11_BIND_SHADER_RESOURCE,
    D3D11_BUFFER_DESC, D3D11_COMPARISON_ALWAYS, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
    D3D11_CULL_NONE, D3D11_FILL_SOLID, D3D11_FILTER_MIN_MAG_MIP_LINEAR, D3D11_RASTERIZER_DESC,
    D3D11_SAMPLER_DESC, D3D11_SDK_VERSION, D3D11_SUBRESOURCE_DATA, D3D11_TEXTURE2D_DESC,
    D3D11_TEXTURE_ADDRESS_CLAMP, D3D11_USAGE_IMMUTABLE, D3D11_VIEWPORT, D3D11_CPU_ACCESS_WRITE,
    D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_WRITE_DISCARD, D3D11_USAGE_DYNAMIC, ID3D11Buffer,
    ID3D11DepthStencilView, ID3D11DeviceContext, ID3D11PixelShader, ID3D11RasterizerState,
    ID3D11RenderTargetView, ID3D11SamplerState, ID3D11ShaderResourceView, ID3D11Texture2D,
    ID3D11VertexShader,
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
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetSystemMetrics,
    PeekMessageW, RegisterClassExW, ShowWindow, TranslateMessage, MSG, PM_REMOVE, SM_CXSCREEN,
    SM_CYSCREEN, SW_SHOWNOACTIVATE, WINDOW_EX_STYLE, WNDCLASSEXW, WS_EX_NOACTIVATE,
    WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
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

const INPUT_INTERVAL_MS: u64 = 16;

const VS_SRC: &str = "cbuffer Quad : register(b0) { float2 Scale; float2 Offset; };\n\
struct VSOut { float4 pos : SV_POSITION; float2 uv : TEXCOORD0; };\n\
VSOut main(uint vid : SV_VertexID) {\n\
    float2 p = float2((vid >= 2) ? 1.0 : 0.0, ((vid == 1) || (vid == 3)) ? 1.0 : 0.0);\n\
    VSOut o;\n\
    o.pos = float4((p * 2.0 - 1.0) * Scale + Offset, 0.0, 1.0);\n\
    o.uv = float2(p.x, 1.0 - p.y);\n\
    return o;\n\
}\n";

const PS_SRC: &str = "Texture2D Tex : register(t0);\n\
SamplerState Samp : register(s0);\n\
struct VSOut { float4 pos : SV_POSITION; float2 uv : TEXCOORD0; };\n\
float4 main(VSOut i) : SV_Target { return Tex.Sample(Samp, i.uv); }\n";

#[repr(C)]
struct QuadParams {
    scale: [f32; 2],
    offset: [f32; 2],
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LiveScenario {
    Active,
    Idle,
}

impl LiveScenario {
    fn name(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Idle => "idle",
        }
    }
}

struct Args {
    texture: PathBuf,
    live: Option<LiveScenario>,
    width: i32,
    height: i32,
    x: Option<i32>,
    y: Option<i32>,
    frames: u32,
    interval_ms: u64,
    ready_file: Option<PathBuf>,
}

fn main() {
    if let Err(err) = run() {
        eprintln!("dcomp_gpu_probe: {err}");
        std::process::exit(1);
    }
}

fn run() -> ProbeResult<()> {
    let mut args = parse_args()?;

    // COM 由守卫持有到函数结束（正常/错误路径都配对释放）；DPI 感知是进程级设置，
    // 在创建窗口/Runtime 前调用，失败时后续 Win32 调用会各自返回错误。
    let _com = ComGuard::init();
    // SAFETY: DPI 感知是进程级设置；必须在任何窗口创建前调用。
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }

    let mut live_pet = match args.live {
        Some(scenario) => Some(LivePet::new(scenario)?),
        None => None,
    };
    if let Some(pet) = &live_pet {
        args.width = pet.width as i32;
        args.height = pet.height as i32;
        args.x = Some(pet.region.x);
        args.y = Some(pet.region.y);
    }

    let (image, pixels) = if live_pet.is_some() {
        (None, Vec::new())
    } else {
        let image = load_png(&args.texture)
            .ok_or_else(|| other_error(format!("无法读取 PNG: {}", args.texture.display())))?;
        if image.w == 0 || image.h == 0 {
            return Err(other_error("PNG 尺寸为 0"));
        }
        let pixels = premultiply_bgra(&image);
        (Some(image), pixels)
    };
    if args.width <= 0 || args.height <= 0 {
        return Err(other_error("--width/--height 必须为正数"));
    }
    let (tex_w, tex_h) = if let Some(pet) = &live_pet {
        (pet.width, pet.height)
    } else {
        let image = image
            .as_ref()
            .ok_or_else(|| other_error("没有可用的纹理来源"))?;
        (image.w, image.h)
    };

    // 源纹理与窗口各自比例；宽/高不一致时给左右/上下留透明边，不拉伸变形。
    let win_aspect = args.width as f32 / args.height as f32;
    let tex_aspect = tex_w as f32 / tex_h as f32;
    let (scale_x, scale_y) = if tex_aspect > win_aspect {
        (1.0f32, win_aspect / tex_aspect)
    } else {
        (tex_aspect / win_aspect, 1.0f32)
    };

    let vs_bytes = compile_shader(
        VS_SRC,
        PCSTR(b"probe.hlsl\0".as_ptr()),
        PCSTR(b"main\0".as_ptr()),
        PCSTR(b"vs_5_0\0".as_ptr()),
    )?;
    let ps_bytes = compile_shader(
        PS_SRC,
        PCSTR(b"probe.hlsl\0".as_ptr()),
        PCSTR(b"main\0".as_ptr()),
        PCSTR(b"ps_5_0\0".as_ptr()),
    )?;

    if let Some(path) = &args.ready_file {
        let _ = fs::remove_file(path);
    }

    let class_name = wide("CurSeenE3DcompGpuProbe");
    let title = wide("CurSeen E3 DComp GPU Probe");

    // SAFETY: 下面所有 Win32/COM 调用都在本进程主线程执行；窗口、设备、交换链和各资源
    // 都由本函数创建并在整个调用期间保持存活，传给 D3D11 的指针都指向在调用期间有效的
    // 本地数据。未对调用方未提供的指针做解引用。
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
        let x = args.x.unwrap_or_else(|| (screen_w - args.width) / 2);
        let y = args.y.unwrap_or_else(|| (screen_h - args.height) / 2);

        let ex_style = WINDOW_EX_STYLE(
            WS_EX_TOPMOST.0
                | WS_EX_TOOLWINDOW.0
                | WS_EX_NOACTIVATE.0
                | WS_EX_NOREDIRECTIONBITMAP.0,
        );
        let hwnd = CreateWindowExW(
            ex_style,
            PCWSTR(class_name.as_ptr()),
            PCWSTR(title.as_ptr()),
            WS_POPUP,
            x,
            y,
            args.width,
            args.height,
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

        let mut texture: Option<ID3D11Texture2D> = None;
        if live_pet.is_some() {
            let tex_desc = D3D11_TEXTURE2D_DESC {
                Width: tex_w,
                Height: tex_h,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_DYNAMIC,
                BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
                CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
                MiscFlags: 0,
            };
            device.CreateTexture2D(&tex_desc, None, Some(&mut texture))?;
        } else {
            let tex_desc = D3D11_TEXTURE2D_DESC {
                Width: tex_w,
                Height: tex_h,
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
            let tex_init = D3D11_SUBRESOURCE_DATA {
                pSysMem: pixels.as_ptr().cast::<c_void>(),
                SysMemPitch: tex_w * 4,
                SysMemSlicePitch: 0,
            };
            device.CreateTexture2D(&tex_desc, Some(&tex_init), Some(&mut texture))?;
        }
        let texture = texture.ok_or_else(|| other_error("CreateTexture2D 未返回纹理"))?;

        let mut srv: Option<ID3D11ShaderResourceView> = None;
        device.CreateShaderResourceView(&texture, None, Some(&mut srv))?;
        let srv = srv.ok_or_else(|| other_error("CreateShaderResourceView 未返回 SRV"))?;

        let mut vs: Option<ID3D11VertexShader> = None;
        device.CreateVertexShader(&vs_bytes, None, Some(&mut vs))?;
        let vs = vs.ok_or_else(|| other_error("CreateVertexShader 未返回着色器"))?;
        let mut ps: Option<ID3D11PixelShader> = None;
        device.CreatePixelShader(&ps_bytes, None, Some(&mut ps))?;
        let ps = ps.ok_or_else(|| other_error("CreatePixelShader 未返回着色器"))?;

        let quad = QuadParams {
            scale: [scale_x, scale_y],
            offset: [0.0, 0.0],
        };
        let buffer_desc = D3D11_BUFFER_DESC {
            ByteWidth: std::mem::size_of::<QuadParams>() as u32,
            Usage: D3D11_USAGE_IMMUTABLE,
            BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
            StructureByteStride: 0,
        };
        let buffer_init = D3D11_SUBRESOURCE_DATA {
            pSysMem: (&quad as *const QuadParams).cast::<c_void>(),
            SysMemPitch: 0,
            SysMemSlicePitch: 0,
        };
        let mut constant_buffer: Option<ID3D11Buffer> = None;
        device.CreateBuffer(
            &buffer_desc,
            Some(&buffer_init),
            Some(&mut constant_buffer),
        )?;
        let constant_buffer =
            constant_buffer.ok_or_else(|| other_error("CreateBuffer 未返回常量缓冲"))?;

        let sampler_desc = D3D11_SAMPLER_DESC {
            Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR,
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
        let mut sampler: Option<ID3D11SamplerState> = None;
        device.CreateSamplerState(&sampler_desc, Some(&mut sampler))?;
        let sampler = sampler.ok_or_else(|| other_error("CreateSamplerState 未返回采样器"))?;

        let rasterizer_desc = D3D11_RASTERIZER_DESC {
            FillMode: D3D11_FILL_SOLID,
            CullMode: D3D11_CULL_NONE,
            FrontCounterClockwise: false.into(),
            DepthBias: 0,
            DepthBiasClamp: 0.0,
            SlopeScaledDepthBias: 0.0,
            DepthClipEnable: true.into(),
            ScissorEnable: false.into(),
            MultisampleEnable: false.into(),
            AntialiasedLineEnable: false.into(),
        };
        let mut rasterizer: Option<ID3D11RasterizerState> = None;
        device.CreateRasterizerState(&rasterizer_desc, Some(&mut rasterizer))?;
        let rasterizer =
            rasterizer.ok_or_else(|| other_error("CreateRasterizerState 未返回状态"))?;

        let dxgi_device: IDXGIDevice = device.cast()?;
        let adapter = dxgi_device.GetAdapter()?;
        let factory: IDXGIFactory2 = adapter.GetParent()?;
        let swap_chain_desc = DXGI_SWAP_CHAIN_DESC1 {
            Width: args.width as u32,
            Height: args.height as u32,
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

        context.VSSetShader(&vs, None);
        context.PSSetShader(&ps, None);
        context.PSSetConstantBuffers(0, Some(&[Some(constant_buffer.clone())]));
        context.VSSetConstantBuffers(0, Some(&[Some(constant_buffer.clone())]));
        context.PSSetShaderResources(0, Some(&[Some(srv.clone())]));
        context.PSSetSamplers(0, Some(&[Some(sampler.clone())]));
        context.RSSetState(&rasterizer);
        context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
        let viewport = D3D11_VIEWPORT {
            TopLeftX: 0.0,
            TopLeftY: 0.0,
            Width: args.width as f32,
            Height: args.height as f32,
            MinDepth: 0.0,
            MaxDepth: 1.0,
        };
        context.RSSetViewports(Some(&[viewport]));

        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);

        println!(
            "E3_DCOMP_PROBE live={} texture={}x{} window={}x{} at {},{} frames={} interval_ms={}",
            args.live.map(|s| s.name()).unwrap_or("off"),
            tex_w,
            tex_h,
            args.width,
            args.height,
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

            if let Some(pet) = live_pet.as_mut() {
                let elapsed_ms = start.elapsed().as_millis() as u64;
                if pet.scenario == LiveScenario::Active {
                    pet.input.feed_due(&mut pet.runtime, elapsed_ms);
                }
                pet.ensure_region(frame)?;
                pet.render_frame()?;
                pet.ensure_region(frame)?;
                upload_pet_texture(&context, &texture, &pet.buffer, pet.width, pet.height)?;
            }

            let backbuffer: ID3D11Texture2D = swapchain.GetBuffer(0)?;
            let mut rtv: Option<ID3D11RenderTargetView> = None;
            device.CreateRenderTargetView(&backbuffer, None, Some(&mut rtv))?;
            let rtv = rtv.ok_or_else(|| other_error("CreateRenderTargetView 未返回视图"))?;

            context.ClearRenderTargetView(&rtv, &[0.0, 0.0, 0.0, 0.0]);
            context.OMSetRenderTargets(Some(&[Some(rtv.clone())]), None::<&ID3D11DepthStencilView>);
            context.Draw(4, 0);
            // flip-model 交换链在 Present 前应释放对后缓冲的引用。
            context.OMSetRenderTargets(
                None::<&[Option<ID3D11RenderTargetView>]>,
                None::<&ID3D11DepthStencilView>,
            );
            drop(rtv);
            drop(backbuffer);
            swapchain.Present(1, DXGI_PRESENT(0)).ok()?;

            frame += 1;
            if !ready_written {
                if let Some(path) = &args.ready_file {
                    fs::write(
                        path,
                        format!(
                            "x={} y={} w={} h={}\n",
                            x, y, args.width, args.height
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
        println!("E3_DCOMP_DONE frames={frame} elapsed_ms={}", elapsed.as_millis());
        let _ = DestroyWindow(hwnd);
    }

    Ok(())
}

fn parse_args() -> ProbeResult<Args> {
    let mut args = Args {
        texture: PathBuf::from("assets/Keyboard/skins/twintri.png"),
        live: None,
        width: 960,
        height: 480,
        x: None,
        y: None,
        frames: 300,
        interval_ms: 33,
        ready_file: None,
    };

    let mut it = std::env::args().skip(1);
    while let Some(flag) = it.next() {
        if flag == "--help" || flag == "-h" {
            print_usage();
            std::process::exit(0);
        }
        let value = it
            .next()
            .ok_or_else(|| invalid_error(format!("{flag} 缺少参数")))?;
        match flag.as_str() {
            "--texture" => args.texture = PathBuf::from(value),
            "--live" => {
                args.live = Some(parse_live_scenario(&value)?);
            }
            "--width" => args.width = parse_number(&flag, &value)?,
            "--height" => args.height = parse_number(&flag, &value)?,
            "--x" => args.x = Some(parse_number(&flag, &value)?),
            "--y" => args.y = Some(parse_number(&flag, &value)?),
            "--frames" => args.frames = parse_number(&flag, &value)?,
            "--interval-ms" => args.interval_ms = parse_number(&flag, &value)?,
            "--ready-file" => args.ready_file = Some(PathBuf::from(value)),
            _ => return Err(invalid_error(format!("未知参数: {flag}"))),
        }
    }
    Ok(args)
}

fn parse_number<T: FromStr>(flag: &str, value: &str) -> ProbeResult<T> {
    value
        .parse::<T>()
        .map_err(|_| invalid_error(format!("{flag} 不是有效数字: {value}")))
}

fn parse_live_scenario(value: &str) -> ProbeResult<LiveScenario> {
    match value {
        "active" => Ok(LiveScenario::Active),
        "idle" => Ok(LiveScenario::Idle),
        _ => Err(invalid_error(format!(
            "--live 只接受 active 或 idle，收到 `{value}`"
        ))),
    }
}

fn print_usage() {
    println!(
        "dcomp_gpu_probe - E3 最小 D3D11 + DirectComposition 透明窗口探针\n\n\
         用法: dcomp_gpu_probe [--texture <png> | --live <active|idle>]\n\
         \x20                    [--width N] [--height N] [--x N] [--y N]\n\
         \x20                    [--frames N] [--interval-ms N] [--ready-file <path>]\n\n\
         默认: texture=assets/Keyboard/skins/twintri.png width=960 height=480\n\
         \x20      frames=300 interval-ms=33（frames=0 表示一直运行）\n\
         \x20      --live 使用真实 Runtime 的桌面桌宠（active 模拟输入 / idle 无输入），\n\
         \x20      并忽略 --texture/--width/--height/--x/--y（窗口取桌宠内容区）"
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

fn swizzle_rb_inplace(data: &mut [u8]) {
    for px in data.chunks_exact_mut(4) {
        px.swap(0, 2);
    }
}

struct PetView {
    dpi: f32,
    scale: f32,
    dx: f32,
    dy: f32,
    w: f32,
    h: f32,
}

struct InputSim {
    next_tick: u64,
    cx: f64,
    cy: f64,
    rx_amp: f64,
    ry_amp: f64,
}

impl InputSim {
    fn new(screen: ScreenRect) -> Self {
        Self {
            next_tick: 0,
            cx: screen.x as f64 + screen.w as f64 * 0.5,
            cy: screen.y as f64 + screen.h as f64 * 0.5,
            rx_amp: (screen.w as f64 * 0.35).abs(),
            ry_amp: (screen.h as f64 * 0.28).abs(),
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

struct LivePet {
    scenario: LiveScenario,
    runtime: Runtime,
    engine: DWriteEngine,
    buffer: Vec<u8>,
    width: u32,
    height: u32,
    view: PetView,
    region: ScreenRect,
    input: InputSim,
}

impl LivePet {
    fn new(scenario: LiveScenario) -> ProbeResult<Self> {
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
        config.trail.trail_enabled = false;
        config.trail.hover_enabled = false;
        config.key_display.enabled = false;
        config.drawing.enabled = false;

        let mut runtime = Runtime::new(config);
        runtime.set_screen(screen);
        runtime.drawing.set_ui_scale(dpi);
        runtime.prepare_keyboard_pet_skin();
        if !runtime.overlay_content_is_pet_only() {
            return Err(other_error(
                "live 模式要求覆盖层只有键盘桌宠（overlay_content_is_pet_only=false）",
            ));
        }
        let region = runtime.overlay_content_region();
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
        let buffer_len = usize::try_from(width)
            .ok()
            .and_then(|w| usize::try_from(height).ok().and_then(|h| w.checked_mul(h)))
            .and_then(|n| n.checked_mul(4))
            .ok_or_else(|| other_error("桌宠内容区过大，无法分配帧缓冲"))?;
        let scale = 1.0 / dpi;
        let view = PetView {
            dpi,
            scale,
            dx: -(region.x as f32) * scale,
            dy: -(region.y as f32) * scale,
            w: region.w as f32 * scale,
            h: region.h as f32 * scale,
        };
        let mut engine = DWriteEngine::new();
        engine.set_scale(dpi);
        Ok(Self {
            scenario,
            runtime,
            engine,
            buffer: vec![0_u8; buffer_len],
            width,
            height,
            view,
            region,
            input: InputSim::new(screen),
        })
    }

    fn render_frame(&mut self) -> ProbeResult<()> {
        let mut target = DibTarget::new(&mut self.buffer, self.width, self.height);
        let mut canvas = target.make_canvas(&mut self.engine, self.view.dpi);
        self.runtime.frame();
        self.runtime.render();
        canvas.clear_rect(0.0, 0.0, self.view.w, self.view.h);
        translate_offset(
            &self.runtime.draw_list,
            &mut *canvas,
            self.view.scale,
            self.view.dx,
            self.view.dy,
        );
        drop(canvas);
        drop(target);
        swizzle_rb_inplace(&mut self.buffer);
        Ok(())
    }

    fn ensure_region(&self, frame: u32) -> ProbeResult<()> {
        if !self.runtime.overlay_content_is_pet_only() {
            return Err(other_error(format!(
                "live {} 第 {frame} 帧：覆盖层不再只有桌宠",
                self.scenario.name()
            )));
        }
        let now = self.runtime.overlay_content_region();
        if !same_region(now, self.region) {
            return Err(other_error(format!(
                "live {} 第 {frame} 帧：桌宠内容区改变，期望 ({},{},{},{})，实际 ({},{},{},{})",
                self.scenario.name(),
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

fn upload_pet_texture(
    context: &ID3D11DeviceContext,
    texture: &ID3D11Texture2D,
    buffer: &[u8],
    width: u32,
    height: u32,
) -> ProbeResult<()> {
    let row_bytes = usize::try_from(width)
        .ok()
        .and_then(|w| w.checked_mul(4))
        .ok_or_else(|| other_error("桌宠帧宽非法"))?;
    let expected = row_bytes
        .checked_mul(usize::try_from(height).map_err(|_| other_error("桌宠帧高非法"))?)
        .ok_or_else(|| other_error("桌宠帧尺寸溢出"))?;
    if buffer.len() < expected {
        return Err(other_error(format!(
            "桌宠帧缓冲过短：{} < {}",
            buffer.len(),
            expected
        )));
    }
    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    // SAFETY: context/texture 由同一设备创建并在函数期间存活。Map 成功后按 D3D11 保证
    // 的 RowPitch 逐行写入 width*4 字节，所有返回路径都会 Unmap。
    unsafe {
        context.Map(
            texture,
            0,
            D3D11_MAP_WRITE_DISCARD,
            0,
            Some(&mut mapped),
        )?;
        if mapped.pData.is_null() || mapped.RowPitch < row_bytes as u32 {
            context.Unmap(texture, 0);
            return Err(other_error("映射桌宠纹理失败：pData 为空或 RowPitch 过小"));
        }
        let dst_base = mapped.pData.cast::<u8>();
        for y in 0..height as usize {
            let src = &buffer[y * row_bytes..(y + 1) * row_bytes];
            let dst = dst_base.add(y * mapped.RowPitch as usize);
            std::ptr::copy_nonoverlapping(src.as_ptr(), dst, row_bytes);
        }
        context.Unmap(texture, 0);
    }
    Ok(())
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
        let detail = errors
            .as_ref()
            .map(read_blob_text)
            .unwrap_or_default();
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

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}
