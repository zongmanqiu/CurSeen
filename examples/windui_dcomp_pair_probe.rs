//! E4 同线程集成探针：windui 分层输入窗 + 原生 DComp swapchain 视觉窗。
//!
//! 验证同一 UI 线程上能否同时运行：
//! - windui 的 layered 透明输入窗（由 windui `App::run()` 消息循环驱动）；
//! - 一个独立的顶层 DComp 交换链窗口（自带 16ms `WM_TIMER` 驱动 `Present`）。
//!
//! 只做最小集成验证：DComp 窗每帧清成半透明蓝色，输入窗画一个绿色小方块
//! 作为可见标记；不加载键盘桌宠资源、不接入产品。可选 `PAIR_INPUT_MASK=block`
//! 在输入窗局部 (228,171) 放一块 200×200、α=1 的局部命中底（不显示），
//! 或 `ring` 在 (150,120) 起 300×220 的区域放 4px 边框和 8 个 20×20 手柄，
//! 用来验证“视觉窗在上、输入窗在下”的候选分层布局和逐像素命中。
//!
//! 环境变量（都可省）：
//! - `PAIR_LOG=<file>`：记录 `dcomp-start`/`dcomp-frame`/`dcomp-error`；
//! - `PAIR_INPUT_X/Y/W/H`：输入窗位置（物理像素）与逻辑尺寸，默认 100,100,800,600；
//! - `PAIR_DCOMP_X/Y/W/H`：DComp 窗口位置与尺寸，默认 100,100,800,600。
//! - `PAIR_INPUT_MASK=block|block_off|ring`：可选局部命中底；`block` 放在 (228,171)，
//!   `block_off` 放在 (0,0) 作对照；`ring` 用边框和 8 个手柄模拟 GifRegion 的命中区。
//!   命中区点击写入 `PAIR_LOG` 的 `input-click`。
//!
//! 运行：`cargo build --release --example windui_dcomp_pair_probe`

use std::cell::RefCell;
use std::env;
use std::error::Error;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use windows::core::{IUnknown, Interface, PCWSTR};
use windows::Win32::Foundation::{HMODULE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL_11_0};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION, ID3D11Device,
    ID3D11DeviceContext, ID3D11RenderTargetView, ID3D11Texture2D,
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
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, RegisterClassExW, SetTimer, ShowWindow, SW_SHOWNOACTIVATE,
    WM_TIMER, WINDOW_EX_STYLE, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};
use windui::prelude::*;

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

const INPUT_TITLE: &str = "CurSeen E4 Pair Input";
const DCOMP_TITLE: &str = "CurSeen E4 Pair DComp";
const DCOMP_CLASS: &str = "CurSeenE4PairDcomp";
const DCOMP_TIMER_ID: usize = 0xE4A2;
const DCOMP_INTERVAL_MS: u32 = 16;
// 预乘 alpha 的蓝色；实际桌面合成后的观感取决于窗口下方内容。
const DCOMP_CLEAR: [f32; 4] = [0.10, 0.35, 0.80, 0.65];

thread_local! {
    static DCOMP_PRESENTER: RefCell<Option<DcompPresenter>> = const { RefCell::new(None) };
}

struct DcompPresenter {
    hwnd: HWND,
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    swapchain: IDXGISwapChain1,
    dcomp: IDCompositionDevice,
    _target: IDCompositionTarget,
    _visual: IDCompositionVisual,
    frames: u64,
    thread_id: u32,
    log: Option<PathBuf>,
}

impl DcompPresenter {
    fn present(&mut self) -> ProbeResult<()> {
        // SAFETY: 所有 COM/D3D 调用都在创建这些对象的 UI 线程上执行。swapchain 的缓冲区由
        // 交换链持有；在 Present 前显式释放 RTV/backbuffer 引用，避免 flip-model 报错。
        unsafe {
            let backbuffer: ID3D11Texture2D = self.swapchain.GetBuffer(0)?;
            let mut rtv: Option<ID3D11RenderTargetView> = None;
            self.device
                .CreateRenderTargetView(&backbuffer, None, Some(&mut rtv))?;
            let rtv = rtv.ok_or_else(|| boxed_error("CreateRenderTargetView 未返回视图"))?;
            self.context.ClearRenderTargetView(&rtv, &DCOMP_CLEAR);
            drop(rtv);
            drop(backbuffer);
            let _ = self.swapchain.Present(1, DXGI_PRESENT(0));
            self.dcomp.Commit()?;
        }
        self.frames = self.frames.saturating_add(1);
        if self.frames == 1 || self.frames % 30 == 0 {
            self.log_value(format!(
                "dcomp-frame frames={} thread={}\n",
                self.frames, self.thread_id
            ));
        }
        Ok(())
    }

    fn log_value(&self, text: String) {
        if let Some(path) = self.log.as_deref() {
            append_log(path, &text);
        }
    }

    fn log_error(&self, text: String) {
        self.log_value(text);
    }
}

fn boxed_error(text: impl Into<String>) -> Box<dyn Error> {
    Box::new(std::io::Error::new(
        std::io::ErrorKind::Other,
        text.into(),
    ))
}

fn env_i32(name: &str, default: i32) -> i32 {
    env::var(name)
        .ok()
        .and_then(|value| value.parse::<i32>().ok())
        .unwrap_or(default)
}

fn append_log(path: &Path, text: &str) {
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = file.write_all(text.as_bytes());
    }
}

fn mask_part(x: i32, y: i32, width: i32, height: i32, log: Option<PathBuf>) -> Element {
    Element::col()
        .place(x, y)
        .size(width, height)
        .bg(Color::rgba(0, 0, 0, 1))
        .clickable()
        .on_click(move |_ctx| {
            if let Some(path) = log.as_deref() {
                append_log(path, "input-click\n");
            }
        })
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

extern "system" fn dcomp_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if msg == WM_TIMER && wparam.0 == DCOMP_TIMER_ID {
        DCOMP_PRESENTER.with(|cell| {
            let mut cell = cell.borrow_mut();
            if let Some(presenter) = cell.as_mut() {
                if let Err(err) = presenter.present() {
                    presenter.log_error(format!("dcomp-error {err}\n"));
                }
            }
        });
        return LRESULT(0);
    }
    // SAFETY: 未处理的消息交给系统默认过程；hwnd 由系统持有，调用期间有效。
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

fn create_presenter(pair_log: Option<PathBuf>) -> ProbeResult<DcompPresenter> {
    let width = env_i32("PAIR_DCOMP_WIDTH", 800).max(1);
    let height = env_i32("PAIR_DCOMP_HEIGHT", 600).max(1);
    let x = env_i32("PAIR_DCOMP_X", 100);
    let y = env_i32("PAIR_DCOMP_Y", 100);

    // SAFETY: 下列 Win32/COM 调用都在本进程主线程执行；窗口、设备、交换链和视觉对象
    // 都保持到本函数返回（由 DcompPresenter 持有），传给系统 API 的指针都只在调用期间引用。
    unsafe {
        let class_name = wide(DCOMP_CLASS);
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(dcomp_proc),
            lpszClassName: PCWSTR(class_name.as_ptr()),
            ..Default::default()
        };
        let _ = RegisterClassExW(&wc);
        let title = wide(DCOMP_TITLE);
        let ex_style = WINDOW_EX_STYLE(
            WS_EX_TOPMOST.0
                | WS_EX_TOOLWINDOW.0
                | WS_EX_NOACTIVATE.0
                | WS_EX_NOREDIRECTIONBITMAP.0
                | WS_EX_LAYERED.0
                | WS_EX_TRANSPARENT.0,
        );
        let hwnd = CreateWindowExW(
            ex_style,
            PCWSTR(class_name.as_ptr()),
            PCWSTR(title.as_ptr()),
            WS_POPUP,
            x,
            y,
            width,
            height,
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
        let device = dev.ok_or_else(|| boxed_error("D3D11CreateDevice 未返回设备"))?;
        let context = ctx.ok_or_else(|| boxed_error("D3D11CreateDevice 未返回上下文"))?;

        let dxgi_device: IDXGIDevice = device.cast()?;
        let adapter = dxgi_device.GetAdapter()?;
        let factory: IDXGIFactory2 = adapter.GetParent()?;
        let swap_chain_desc = DXGI_SWAP_CHAIN_DESC1 {
            Width: width as u32,
            Height: height as u32,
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
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);

        let thread_id = GetCurrentThreadId();
        let presenter = DcompPresenter {
            hwnd,
            device,
            context,
            swapchain,
            dcomp,
            _target: target,
            _visual: visual,
            frames: 0,
            thread_id,
            log: pair_log,
        };
        presenter.log_value(format!(
            "dcomp-start thread={} hwnd=0x{:X} x={} y={} w={} h={}\n",
            thread_id, hwnd.0 as usize, x, y, width, height
        ));
        Ok(presenter)
    }
}

fn run() -> ProbeResult<()> {
    // COM 由守卫持有到函数结束：presenter 在返回前先被取走析构，随后才配对释放 COM。
    let _com = ComGuard::init();
    // SAFETY: DPI 感知是进程级设置；必须在任何窗口创建前调用。
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }

    let log_path = env::var("PAIR_LOG")
        .ok()
        .filter(|path| !path.is_empty())
        .map(PathBuf::from);
    if let Some(path) = log_path.as_deref() {
        let _ = fs::remove_file(path);
    }

    let presenter = create_presenter(log_path.clone())?;
    let dcomp_hwnd = presenter.hwnd;
    DCOMP_PRESENTER.with(|cell| *cell.borrow_mut() = Some(presenter));

    // SAFETY: 在本线程创建的顶层 DComp 窗口上设 16ms 定时器；消息由 windui 的
    // App::run() 循环泵到本线程的窗口过程。
    if unsafe { SetTimer(Some(dcomp_hwnd), DCOMP_TIMER_ID, DCOMP_INTERVAL_MS, None) } == 0 {
        return Err(boxed_error("SetTimer 失败"));
    }

    let input_width = env_i32("PAIR_INPUT_WIDTH", 800).max(1);
    let input_height = env_i32("PAIR_INPUT_HEIGHT", 600).max(1);
    let input_x = env_i32("PAIR_INPUT_X", 100);
    let input_y = env_i32("PAIR_INPUT_Y", 100);
    let input_mask = env::var("PAIR_INPUT_MASK").unwrap_or_default();

    let marker = Element::stack().fill().child(
        Element::col()
            .place(24, 24)
            .size(96, 48)
            .bg(Color::rgba(0, 255, 0, 255)),
    );
    let content = if input_mask == "block" || input_mask == "block_off" {
        let (block_x, block_y) = if input_mask == "block" {
            (228, 171)
        } else {
            (0, 0)
        };
        Element::stack()
            .fill()
            .child(marker)
            .child(mask_part(block_x, block_y, 200, 200, log_path.clone()))
    } else if input_mask == "ring" {
        // 模拟 GifRegion：只让边框与 8 个手柄命中，内部和外部保持透明。
        const X: i32 = 150;
        const Y: i32 = 120;
        const W: i32 = 300;
        const H: i32 = 220;
        const B: i32 = 4;
        const S: i32 = 20;

        let mut layer = Element::stack().fill().child(marker);
        for (x, y, width, height) in [
            (X, Y, W, B),
            (X, Y + H - B, W, B),
            (X, Y, B, H),
            (X + W - B, Y, B, H),
            (X, Y, S, S),
            (X + W - S, Y, S, S),
            (X, Y + H - S, S, S),
            (X + W - S, Y + H - S, S, S),
            (X + W / 2 - S / 2, Y, S, S),
            (X + W / 2 - S / 2, Y + H - S, S, S),
            (X, Y + H / 2 - S / 2, S, S),
            (X + W - S, Y + H / 2 - S / 2, S, S),
        ] {
            layer = layer.child(mask_part(x, y, width, height, log_path.clone()));
        }
        layer
    } else {
        marker
    };
    let app = App::new(INPUT_TITLE, input_width, input_height)
        .position(input_x, input_y)
        .layered()
        .tool_window()
        .no_activate()
        .bg(Color::TRANSPARENT);
    app.content(content).run();

    DCOMP_PRESENTER.with(|cell| {
        let _ = cell.borrow_mut().take();
    });
    Ok(())
}

fn main() {
    if let Err(err) = run() {
        eprintln!("windui_dcomp_pair_probe: {err}");
        std::process::exit(1);
    }
}
