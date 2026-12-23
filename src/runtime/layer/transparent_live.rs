//! 透明 GPU 直播小窗：D3D11 直接画到预乘 alpha 的 DComp 合成交换链。
//!
//! 这是 `LiveMode::Window` 的优先呈现路径，成功时不再创建旧的普通不透明 windui 捕获窗，
//! 也不需要色键。每个节拍只在 `live_frame_pending` 有新帧时 Present；空闲冻结时保留上一帧，
//! 不空转重绘。创建/呈现失败或 D3D11 不可用时返回 `Unavailable`，由 `live_window` 原路径
//! 打开普通 CPU 小窗；驱动暂时不可用不会让直播输出消失。
//!
//! 窗口保留普通顶层标题栏（可拖、可最小化、可点 ×），不用 `WS_EX_TOOLWINDOW`——该样式
//! 会被 OBS 窗口列表过滤。`WS_EX_NOREDIRECTIONBITMAP` 把客户区交给 DComp，不经过 GDI 重定向。

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use windows::core::{IUnknown, Interface, PCSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL_10_1, D3D_FEATURE_LEVEL_11_0,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION, ID3D11DepthStencilView,
    ID3D11Device, ID3D11DeviceContext, ID3D11RenderTargetView, ID3D11Texture2D,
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
use windows::Win32::UI::WindowsAndMessaging::{
    AdjustWindowRectEx, CreateWindowExW, DefWindowProcW, DestroyWindow, GetWindowRect,
    RegisterClassExW, SetWindowPos, ShowWindow, GWLP_USERDATA, SWP_NOACTIVATE, SWP_NOSIZE,
    SWP_NOZORDER, SW_SHOW, WINDOW_EX_STYLE, WINDOW_STYLE, WM_CLOSE, WM_DESTROY, WM_EXITSIZEMOVE,
    WM_NCDESTROY, WNDCLASSEXW, WS_CAPTION, WS_EX_NOREDIRECTIONBITMAP, WS_MINIMIZEBOX, WS_OVERLAPPED,
    WS_SYSMENU,
};

use crate::core::draw::DrawList;
use crate::platform::gpu_sprite::{GpuFrameView, SpriteRenderer};
use crate::runtime::Runtime;

use super::live_window::Shape;
use super::LiveTarget;

const CLASS_NAME: &str = "CurSeenTransparentLiveWindow";
const HWND_PTR_KEY: usize = 0x4373_5472;

thread_local! {
    static PRESENTER: RefCell<Option<Presenter>> = const { RefCell::new(None) };
    static FALLBACK_LOCKED: Cell<bool> = const { Cell::new(false) };
    static CLOSE_REQUESTED: Cell<bool> = const { Cell::new(false) };
    static MOVED_TO: Cell<Option<(i32, i32)>> = const { Cell::new(None) };
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Geometry {
    Pixels { width: u32, height: u32, vx: i32, vy: i32 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Outcome {
    Presented,
    CloseRequested,
    Unavailable,
}

/// 环境变量只认精确 `"0"` 为强制兼容 CPU 窗；未设置或其它值走透明 GPU 优先路径。
fn transparent_requested(value: Option<&str>) -> bool {
    !matches!(value, Some("0"))
}

fn enabled_by_env() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| transparent_requested(std::env::var("CURSEEN_LIVE_WINDOW_TRANSPARENT").ok().as_deref()))
}

/// 构造中途失败时销毁已创建但尚未交给 Presenter 的裸窗口，避免隐藏 HWND 泄漏。
struct WindowGuard(HWND);

impl Drop for WindowGuard {
    fn drop(&mut self) {
        // SAFETY: 仅析构尚未移交所有权的本模块窗口。
        unsafe {
            let _ = DestroyWindow(self.0);
        }
    }
}

struct Presenter {
    hwnd: HWND,
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    swapchain: IDXGISwapChain1,
    _dcomp: IDCompositionDevice,
    _target: IDCompositionTarget,
    _visual: IDCompositionVisual,
    sprite: SpriteRenderer,
    geometry: Geometry,
    x: i32,
    y: i32,
    dpi: f32,
    shown: bool,
}

fn err_text(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_CLOSE => {
            CLOSE_REQUESTED.with(|f| f.set(true));
            return LRESULT(0);
        }
        WM_DESTROY | WM_NCDESTROY => {
            CLOSE_REQUESTED.with(|f| f.set(true));
            // SAFETY: 仅清当前窗口的 USERDATA，不释放由 Presenter 持有的任何指针。
            unsafe {
                let _ = windows::Win32::UI::WindowsAndMessaging::SetWindowLongPtrW(
                    hwnd,
                    GWLP_USERDATA,
                    0,
                );
            }
            return LRESULT(0);
        }
        WM_EXITSIZEMOVE => {
            let mut rect = RECT::default();
            // SAFETY: rect 是本栈帧有效输出；hwnd 由系统消息保证有效。
            if unsafe { GetWindowRect(hwnd, &mut rect) }.is_ok() {
                MOVED_TO.with(|f| f.set(Some((rect.left, rect.top))));
            }
            return LRESULT(0);
        }
        _ => {}
    }
    // SAFETY: 其余消息交系统默认处理，参数均由窗口过程原样传入。
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

impl Presenter {
    fn new(title: &str, shape: &Shape) -> Result<Self, String> {
        let dpi = crate::platform::display::dpi_scale();
        if !dpi.is_finite() || dpi <= 0.0 {
            return Err(format!("DPI 无效：{dpi}"));
        }
        let width = ((shape.w.max(16) as f32) * dpi).round().max(16.0) as u32;
        let height = ((shape.h.max(16) as f32) * dpi).round().max(16.0) as u32;
        let geometry = Geometry::Pixels {
            width,
            height,
            vx: shape.vx,
            vy: shape.vy,
        };
        let class_w = wide(CLASS_NAME);
        let title_w = wide(title);
        // SAFETY: 此线程创建并销毁窗口；D3D/DComp 接口全部由返回值持有。
        unsafe {
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(wnd_proc),
                lpszClassName: windows::core::PCWSTR(class_w.as_ptr()),
                ..Default::default()
            };
            let _ = RegisterClassExW(&wc);

            let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
            let ex = WS_EX_NOREDIRECTIONBITMAP;
            let mut outer = RECT {
                left: 0,
                top: 0,
                right: width as i32,
                bottom: height as i32,
            };
            AdjustWindowRectEx(&mut outer, style, false, ex)
                .map_err(|e| format!("AdjustWindowRectEx 失败：{e}"))?;
            let outer_w = (outer.right - outer.left).max(1);
            let outer_h = (outer.bottom - outer.top).max(1);
            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE(ex.0),
                windows::core::PCWSTR(class_w.as_ptr()),
                windows::core::PCWSTR(title_w.as_ptr()),
                WINDOW_STYLE(style.0),
                shape.x,
                shape.y,
                outer_w,
                outer_h,
                None,
                None,
                None,
                Some(std::ptr::null()),
            )
            .map_err(|e| format!("创建透明直播窗失败：{e}"))?;
            let guard = WindowGuard(hwnd);

            let mut dev = None;
            let mut ctx = None;
            let levels = [D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_10_1];
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                windows::Win32::Foundation::HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                Some(&levels),
                D3D11_SDK_VERSION,
                Some(&mut dev),
                None,
                Some(&mut ctx),
            )
            .map_err(|e| format!("D3D11CreateDevice 失败：{e}"))?;
            let device = dev.ok_or_else(|| "D3D11 未返回设备".to_string())?;
            let context = ctx.ok_or_else(|| "D3D11 未返回上下文".to_string())?;
            let sprite = SpriteRenderer::create_for_device(
                &device,
                PCSTR(c"vs_5_0".as_ptr().cast()),
                PCSTR(c"ps_5_0".as_ptr().cast()),
                dpi,
            )
            .map_err(|e| format!("初始化 GPU 精灵渲染器失败：{e}"))?;
            let dxgi_device: IDXGIDevice = device.cast().map_err(err_text)?;
            let adapter = dxgi_device.GetAdapter().map_err(err_text)?;
            let factory: IDXGIFactory2 = adapter.GetParent().map_err(err_text)?;
            let desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: width,
                Height: height,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                Stereo: false.into(),
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                Scaling: DXGI_SCALING_STRETCH,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
                Flags: 0,
            };
            let swapchain: IDXGISwapChain1 = factory
                .CreateSwapChainForComposition(&device, &desc, None)
                .map_err(err_text)?;
            let dcomp: IDCompositionDevice = DCompositionCreateDevice(&dxgi_device).map_err(err_text)?;
            let target: IDCompositionTarget = dcomp.CreateTargetForHwnd(hwnd, true).map_err(err_text)?;
            let visual: IDCompositionVisual = dcomp.CreateVisual().map_err(err_text)?;
            let content: IUnknown = swapchain.cast().map_err(err_text)?;
            visual.SetContent(&content).map_err(err_text)?;
            target.SetRoot(&visual).map_err(err_text)?;
            dcomp.Commit().map_err(err_text)?;
            sprite.configure(&context, width, height);
            let _ = windows::Win32::UI::WindowsAndMessaging::SetWindowLongPtrW(
                hwnd,
                GWLP_USERDATA,
                HWND_PTR_KEY as isize,
            );
            std::mem::forget(guard);
            Ok(Self {
                hwnd,
                device,
                context,
                swapchain,
                _dcomp: dcomp,
                _target: target,
                _visual: visual,
                sprite,
                geometry,
                x: shape.x,
                y: shape.y,
                dpi,
                shown: false,
            })
        }
    }

    fn present(&mut self, list: &DrawList) -> Result<(), String> {
        let Geometry::Pixels { width, height, vx, vy } = self.geometry;
        let view = GpuFrameView::new(self.dpi, 1.0 / self.dpi, (vx as f32, vy as f32));
        // SAFETY: 交换链、设备与上下文同属当前 Presenter，且只在 UI 线程使用；Present 前
        // 解除 RTV 绑定并释放 backbuffer/RTV 引用，符合 flip-model 要求。
        unsafe {
            let backbuffer: ID3D11Texture2D = self.swapchain.GetBuffer(0).map_err(err_text)?;
            let mut rtv: Option<ID3D11RenderTargetView> = None;
            self.device
                .CreateRenderTargetView(&backbuffer, None, Some(&mut rtv))
                .map_err(err_text)?;
            let rtv = rtv.ok_or_else(|| "CreateRenderTargetView 未返回视图".to_string())?;
            self.context.ClearRenderTargetView(&rtv, &[0.0, 0.0, 0.0, 0.0]);
            self.context
                .OMSetRenderTargets(Some(&[Some(rtv.clone())]), None::<&ID3D11DepthStencilView>);
            self.sprite
                .draw(&self.device, &self.context, list, &view, width, height)
                .map_err(|e| format!("GPU 绘制失败：{e}"))?;
            self.context.OMSetRenderTargets(
                None::<&[Option<ID3D11RenderTargetView>]>,
                None::<&ID3D11DepthStencilView>,
            );
            drop(rtv);
            drop(backbuffer);
            self.swapchain.Present(1, DXGI_PRESENT(0)).ok().map_err(err_text)?;
        }
        if !self.shown {
            // 第一帧画成功后才显示，初始化/首帧失败不会闪出空白窗。
            let _ = unsafe { ShowWindow(self.hwnd, SW_SHOW) };
            self.shown = true;
        }
        Ok(())
    }

    fn move_to(&mut self, x: i32, y: i32) -> Result<(), String> {
        // SAFETY: hwnd 存活且在本线程使用；只移动不改尺寸/焦点/Z 序。
        unsafe {
            SetWindowPos(self.hwnd, None, x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE)
                .map_err(err_text)?;
        }
        self.x = x;
        self.y = y;
        Ok(())
    }
}

impl Drop for Presenter {
    fn drop(&mut self) {
        // SAFETY: hwnd 归本 Presenter 所有，销毁时处理仍指向本模块 wnd_proc。
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

fn reset_state() {
    PRESENTER.with(|slot| {
        let _ = slot.borrow_mut().take();
    });
    FALLBACK_LOCKED.with(|f| f.set(false));
    CLOSE_REQUESTED.with(|f| f.set(false));
    MOVED_TO.with(|f| f.set(None));
}

/// 直播窗不再需要（切回桌面/浏览器）时释放透明窗并解除失败锁，下一次切回可重试。
pub(crate) fn close() {
    reset_state();
}

/// 在每次直播节拍调用：要么透明 GPU 已呈现/无需重绘，要么返回由旧窗口接管的信号。
pub(crate) fn try_present(
    rt: &Rc<RefCell<Runtime>>,
    target: LiveTarget,
    shape: &Shape,
) -> Outcome {
    if !enabled_by_env() || FALLBACK_LOCKED.with(Cell::get) {
        return Outcome::Unavailable;
    }
    let title = target.title();
    let pending = rt.borrow().live_frame_pending_for(target).get();
    enum Step {
        Presented { moved: Option<(i32, i32)> },
        Close,
        Failed(String),
    }
    let step = PRESENTER.with(|slot| {
        let mut slot = slot.borrow_mut();
        if slot.as_ref().is_some_and(|_| CLOSE_REQUESTED.with(Cell::get)) {
            let _ = slot.take();
            return Step::Close;
        }
        let width = ((shape.w.max(16) as f32) * crate::platform::display::dpi_scale()).round().max(16.0) as u32;
        let height = ((shape.h.max(16) as f32) * crate::platform::display::dpi_scale()).round().max(16.0) as u32;
        let geometry = Geometry::Pixels { width, height, vx: shape.vx, vy: shape.vy };
        let mut fresh = false;
        if slot.as_ref().is_none_or(|p| p.geometry != geometry) {
            // 旧 HWND 的 Drop 会投递 WM_DESTROY/WM_NCDESTROY；新窗创建前清掉它的关闭标记。
            let _ = slot.take();
            CLOSE_REQUESTED.with(|f| f.set(false));
            MOVED_TO.with(|f| f.set(None));
            match Presenter::new(title, shape) {
                Ok(p) => {
                    *slot = Some(p);
                    fresh = true;
                }
                Err(e) => return Step::Failed(e),
            }
        }
        let Some(p) = slot.as_mut() else {
            return Step::Failed("透明直播窗状态丢失".to_string());
        };
        if (p.x, p.y) != (shape.x, shape.y) {
            if let Err(e) = p.move_to(shape.x, shape.y) {
                return Step::Failed(format!("移动透明直播窗失败：{e}"));
            }
        }
        if fresh || pending {
            let result = {
                let r = rt.borrow();
                p.present(&r.live_draw_list)
            };
            if let Err(e) = result {
                let _ = slot.take();
                return Step::Failed(e);
            }
        }
        let moved = MOVED_TO.with(|f| f.take());
        if let Some((mx, my)) = moved {
            p.x = mx;
            p.y = my;
        }
        Step::Presented { moved }
    });
    match step {
        Step::Presented { moved } => {
            if let Some((x, y)) = moved {
                let mut r = rt.borrow_mut();
                let cur = target.settings(&r);
                if cur.pos != [x, y] {
                    target.settings_mut(&mut r).pos = [x, y];
                    match r.config.save() {
                        Ok(()) => log::info!("透明直播窗：位置记为 ({x},{y})"),
                        Err(e) => log::warn!("透明直播窗位置落盘失败：{e}"),
                    }
                }
            }
            Outcome::Presented
        }
        Step::Close => Outcome::CloseRequested,
        Step::Failed(e) => {
            FALLBACK_LOCKED.with(|f| f.set(true));
            log::warn!("透明 GPU 直播窗不可用，回退普通 CPU 直播窗：{e}");
            Outcome::Unavailable
        }
    }
}

#[cfg(test)]
mod tests {
    use super::transparent_requested;

    #[test]
    fn only_exact_zero_disables_transparent_window() {
        assert!(transparent_requested(None));
        assert!(transparent_requested(Some("1")));
        assert!(transparent_requested(Some("true")));
        assert!(transparent_requested(Some("")));
        assert!(!transparent_requested(Some("0")));
    }
}
