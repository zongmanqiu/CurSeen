//! WGC（Windows.Graphics.Capture）**窗口本体**单次抓帧。
//!
//! # 为什么需要它（真机对拍结论）
//!
//! GDI `BitBlt` 抓的是 DWM **合成后**的屏幕像素：半透明边框被压进桌面色、alpha 写死 255。
//! 真机对拍（用户给的 `CurSeen_贴图_2.png` vs `Quicker_20261130_182434.png`，同为 618×482）：
//! 我们四边中点是桌面壁纸混色 `(103,78,67)`/`(87,84,82)`/`(47,47,47)`、四角实色；
//! Quicker 是边框本色 `(88,88,88)` + 四角逐像素 alpha 羽化。差距不是矩形偏大，是**像素来源**。
//!
//! WGC `CreateForWindow(hwnd)` 抓窗口**自身表面**：不吃 DWM 合成阴影、带真实逐像素 alpha、
//! 圆角天然正确。项目已在 `Cargo.toml` 开了全部 WinRT/D3D11 feature（零体积增量、零外部
//! dll），`tests/probes/wgc_proto.rs`（714 行）已验证 D3D11 + DispatcherQueue + 帧池全链路。
//!
//! # 一次性会话
//!
//! 截图是单次动作，不做持续会话：专属线程起 DispatcherQueue → `CreateForWindow` →
//! 帧池 → StartCapture → 等**首帧**（非阻塞轮询 + 500ms deadline）→ staging 读回 →
//! 交给调用方。全程失败都返回 `Err`，由调用方**回退 GDI 路径**，绝不让截图失败。
//!
//! # 系统支持
//!
//! `CreateForWindow` 自 Win10 1903 可用；项目最低已是 Win10 2004（见 README）。
//! `SetIsBorderRequired(false)` 也在 2004+ 可用。

use std::sync::mpsc;
use std::time::Duration;

use windows::core::Interface;
use windows::Graphics::Capture::{Direct3D11CaptureFramePool, GraphicsCaptureItem};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Win32::Foundation::{HMODULE, HWND};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Resource, ID3D11Texture2D,
    D3D11_CPU_ACCESS_READ, D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_READ, D3D11_SDK_VERSION,
    D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::System::WinRT::Direct3D11::{
    CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess,
};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::Win32::System::WinRT::{
    CreateDispatcherQueueController, DispatcherQueueOptions, DQTAT_COM_NONE, DQTYPE_THREAD_CURRENT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, PeekMessageW, TranslateMessage, MSG, PM_REMOVE,
};

use crate::core::image::RgbaBitmap;

/// 等首帧的墙钟上限。HN 风格：超时就回退，不让用户干等。
const FRAME_DEADLINE: Duration = Duration::from_millis(500);

/// 抓一帧窗口本体，返回非预乘 RGBA（WGC 给的是**预乘**，这里会反预乘）。
///
/// 失败一律 `Err`——调用方必须回退 GDI 路径。
pub fn capture_window(hwnd: HWND) -> Result<RgbaBitmap, String> {
    if !unsafe { windows::Win32::UI::WindowsAndMessaging::IsWindow(Some(hwnd)) }.as_bool() {
        return Err("窗口句柄已失效".into());
    }
    let (tx, rx) = mpsc::channel::<Result<RgbaBitmap, String>>();
    // ★ HWND 是裸指针包装、非 Send——传 isize 进线程再重建（探针同款纪律）。
    let hwnd_raw = hwnd.0 as usize;
    let join = std::thread::spawn(move || {
        let hwnd = HWND(hwnd_raw as *mut core::ffi::c_void);
        let outcome = (|| -> Result<RgbaBitmap, String> {
            // ① 本线程的 DispatcherQueue——少了它 FrameArrived 永不触发（探针踩过）。
            let opts = DispatcherQueueOptions {
                dwSize: std::mem::size_of::<DispatcherQueueOptions>() as u32,
                threadType: DQTYPE_THREAD_CURRENT,
                apartmentType: DQTAT_COM_NONE,
            };
            unsafe { CreateDispatcherQueueController(opts) }
                .map_err(|e| format!("建 DispatcherQueue 失败: {e}"))?;

            // ② 捕获项：窗口本体（不是显示器！）
            let interop =
                windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()
                    .map_err(|e| format!("取 interop 失败: {e}"))?;
            let item: GraphicsCaptureItem = unsafe { interop.CreateForWindow(hwnd) }
                .map_err(|e| format!("CreateForWindow 失败: {e}"))?;
            let mut size = item.Size().map_err(|e| format!("item.Size 失败: {e}"))?;

            // ③ D3D11 设备 → WinRT 包装（探针同款）
            let (dev, ctx) = unsafe { new_device() }?;
            let winrt_dev: IDirect3DDevice = (|| -> windows::core::Result<IDirect3DDevice> {
                unsafe {
                    let dxgi: windows::Win32::Graphics::Dxgi::IDXGIDevice = dev.cast()?;
                    let insp = CreateDirect3D11DeviceFromDXGIDevice(&dxgi)?;
                    insp.cast()
                }
            })()
            .map_err(|e| format!("包装 WinRT 设备失败: {e}"))?;

            // ④ 帧池 + 会话
            let pool = Direct3D11CaptureFramePool::Create(
                &winrt_dev,
                DirectXPixelFormat::B8G8R8A8UIntNormalized,
                2,
                size,
            )
            .map_err(|e| format!("建帧池失败: {e}"))?;
            let session = pool
                .CreateCaptureSession(&item)
                .map_err(|e| format!("CreateCaptureSession 失败: {e}"))?;
            let _ = session.SetIsBorderRequired(false);
            let _ = session.SetIsCursorCaptureEnabled(false);
            session
                .StartCapture()
                .map_err(|e| format!("StartCapture 失败: {e}"))?;

            // ⑤ 消息循环里等首帧（非阻塞轮询 + deadline）
            let mut msg = MSG::default();
            let deadline = std::time::Instant::now() + FRAME_DEADLINE;
            let mut result = None;
            while std::time::Instant::now() < deadline {
                // 抽消息（PeekMessage 不阻塞；WM_QUIT 时退出）
                while unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool() {
                    unsafe {
                        let _ = TranslateMessage(&msg);
                        let _ = DispatchMessageW(&msg);
                    }
                }
                if let Ok(frame) = pool.TryGetNextFrame() {
                    let fsize = frame
                        .ContentSize()
                        .map_err(|e| format!("ContentSize 失败: {e}"))?;
                    if fsize.Width <= 0 || fsize.Height <= 0 {
                        continue;
                    }
                    let Ok(w_usize) = usize::try_from(fsize.Width) else {
                        continue;
                    };
                    let Ok(h_usize) = usize::try_from(fsize.Height) else {
                        continue;
                    };
                    if w_usize.saturating_mul(h_usize).saturating_mul(4) > 256 << 20 {
                        return Err("WGC 帧尺寸超过 256MB 预算".to_string());
                    }
                    // 尺寸变化 → 重建 staging，丢本帧（探针教训：surface 还是旧尺寸）
                    if fsize.Width != size.Width || fsize.Height != size.Height {
                        size = fsize;
                        continue;
                    }
                    let surface = frame.Surface().map_err(|e| format!("Surface 失败: {e}"))?;
                    let access: IDirect3DDxgiInterfaceAccess = surface
                        .cast()
                        .map_err(|e| format!("IDirect3DDxgiInterfaceAccess 失败: {e}"))?;
                    let tex: ID3D11Texture2D = unsafe { access.GetInterface() }
                        .map_err(|e| format!("GetInterface 失败: {e}"))?;
                    let stg = unsafe { staging(&dev, size.Width, size.Height) }?;
                    let src: ID3D11Resource = tex.cast().map_err(|e| format!("src cast: {e}"))?;
                    let st_res: ID3D11Resource =
                        stg.cast().map_err(|e| format!("stg cast: {e}"))?;
                    unsafe { ctx.CopyResource(Some(&st_res), Some(&src)) };
                    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
                    unsafe {
                        ctx.Map(&stg, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                            .map_err(|e| format!("Map 失败: {e}"))?
                    };
                    let w = size.Width as u32;
                    let h = size.Height as u32;
                    let mut bgra = vec![0u8; (w as usize) * (h as usize) * 4];
                    for y in 0..h as usize {
                        // SAFETY: staging 已 Map 锁定（RowPitch ≥ w*4），源 y*RowPitch 起 w*4
                        // 字节仍在映射内；目的 bgra 第 y 行容量 h*(w*4)；GPU/CPU 两块不重叠。
                        unsafe {
                            std::ptr::copy_nonoverlapping(
                                mapped.pData.cast::<u8>().add(y * mapped.RowPitch as usize),
                                bgra.as_mut_ptr().add(y * (w as usize) * 4),
                                (w as usize) * 4,
                            );
                        }
                    }
                    unsafe { ctx.Unmap(&stg, 0) };
                    result = bgra_to_rgba_unpremultiply(&bgra, w, h);
                    break;
                }
                std::thread::sleep(Duration::from_millis(2));
            }
            let _ = session.Close();
            let _ = pool.Close();
            result.ok_or_else(|| "500ms 内没拿到帧".to_string())
        })();
        let _ = tx.send(outcome);
    });

    // 线程抓完即退出；上层只等 deadline + 余量。
    let bmp = rx
        .recv_timeout(FRAME_DEADLINE + Duration::from_millis(500))
        .map_err(|_| "WGC 启动超时".to_string())??;
    let _ = join.join();
    Ok(bmp)
}

/// BGRA → 非预乘 RGBA。
///
/// WGC 给的是 **预乘** alpha：`straight = round(c * 255 / a)`，a=0 时 RGB 归零。
/// 与调研里 alphashot `unpremultiply` 同口径（alpha.rs:150-156）。
fn bgra_to_rgba_unpremultiply(bgra: &[u8], w: u32, h: u32) -> Option<RgbaBitmap> {
    let mut rgba = vec![0u8; bgra.len()];
    for (dst, src) in rgba.chunks_exact_mut(4).zip(bgra.chunks_exact(4)) {
        let (b, g, r, a) = (src[0] as u16, src[1] as u16, src[2] as u16, src[3] as u16);
        // a=0 → RGB 归零；checked_div 同时满足 clippy manual_checked_ops。
        let out_r = (r * 255 + a / 2).checked_div(a).unwrap_or(0);
        let out_g = (g * 255 + a / 2).checked_div(a).unwrap_or(0);
        let out_b = (b * 255 + a / 2).checked_div(a).unwrap_or(0);
        dst[0] = out_r as u8;
        dst[1] = out_g as u8;
        dst[2] = out_b as u8;
        dst[3] = a as u8;
    }
    RgbaBitmap::new(w, h, rgba)
}

unsafe fn new_device() -> Result<(ID3D11Device, ID3D11DeviceContext), String> {
    let mut dev = None;
    let mut ctx = None;
    let levels = [windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_11_1];
    D3D11CreateDevice(
        None,
        D3D_DRIVER_TYPE_HARDWARE,
        HMODULE::default(),
        windows::Win32::Graphics::Direct3D11::D3D11_CREATE_DEVICE_BGRA_SUPPORT,
        Some(&levels),
        D3D11_SDK_VERSION,
        Some(&mut dev),
        None,
        Some(&mut ctx),
    )
    .map_err(|e| format!("D3D11CreateDevice 失败: {e}"))?;
    Ok((
        dev.ok_or("D3D11CreateDevice 无设备")?,
        ctx.ok_or("D3D11CreateDevice 无上下文")?,
    ))
}

unsafe fn staging(dev: &ID3D11Device, w: i32, h: i32) -> Result<ID3D11Texture2D, String> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: w as u32,
        Height: h as u32,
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
    let mut t = None;
    dev.CreateTexture2D(&desc, None, Some(&mut t))
        .map_err(|e| format!("建 staging 失败: {e}"))?;
    t.ok_or_else(|| "staging 无返回".to_string())
}

/// 圆角覆盖度：像素 `(x,y)` 在半径 `radius` 的圆角矩形里应保留多少 alpha。
///
/// 移植 alphashot `alpha.rs:304-313`（带单测）：1px 羽化、`cap` 而非 `multiply`
/// （`α = min(α, coverage)`，不给已有抗锯齿 alpha 二次相乘导致边缘发黑）。
///
/// `x.min(width-1-x)` 是像素中心到最近左右边的距离，`+0.5` 取像素中心；
/// `dx<=0 || dy<=0` 表示远离角（在直边区）→ 全覆盖。
fn corner_coverage(x: u32, y: u32, width: u32, height: u32, radius: f32) -> f32 {
    let radius = radius.min(width.min(height) as f32 / 2.0);
    if radius <= 0.0 {
        return 1.0;
    }
    let dx = radius - (x.min(width - 1 - x) as f32 + 0.5);
    let dy = radius - (y.min(height - 1 - y) as f32 + 0.5);
    if dx <= 0.0 || dy <= 0.0 {
        return 1.0;
    }
    (radius + 0.5 - dx.hypot(dy)).clamp(0.0, 1.0)
}

/// 对 WGC 产物做圆角 mask：四角外的 alpha 归零、`min` 保留已有 alpha（cap 型）。
///
/// 圆角外的像素 RGB 也归零（避免非预乘 RGBA 里"透明但带色"的脏数据）。
pub(crate) fn apply_corner_mask(bmp: &mut RgbaBitmap, radius: f32) {
    if radius <= 0.0 || bmp.is_empty() {
        return;
    }
    let (w, h) = (bmp.w, bmp.h);
    for y in 0..h {
        for x in 0..w {
            let cov = corner_coverage(x, y, w, h, radius);
            if cov >= 1.0 {
                continue;
            }
            let i = ((y * w + x) * 4) as usize;
            // ★ cap 不是 multiply：`α = min(α, coverage)`。乘 coverage 会给已有抗锯齿
            // alpha 二次相乘、边缘发黑（调研 H5 / alphashot alpha.rs:304-313 专门警告）。
            let cov_byte = (cov * 255.0).round() as u8;
            let a = bmp.rgba[i + 3].min(cov_byte);
            bmp.rgba[i + 3] = a;
            if a == 0 {
                bmp.rgba[i] = 0;
                bmp.rgba[i + 1] = 0;
                bmp.rgba[i + 2] = 0;
            }
        }
    }
}

/// 查窗口的圆角半径（**物理像素**）。
///
/// 半径表来自微软官方 + 3 项目交叉印证（调研 H4）：
/// - Win11（build ≥ 22000）标准窗 = 8 DIP，`ROUNDSMALL` = 4 DIP；
/// - `DONOTROUND` / 最大化 / 贴靠 / 远程桌面 = 0（不圆角）；
/// - 实际半径 = DIP × DPI / 96。
///
/// 取不到 preference 或 DPI 失败了**返回 0**（不做 mask）——勿猜半径产生新伪影。
pub(crate) fn window_corner_radius(hwnd: HWND) -> f32 {
    use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_WINDOW_CORNER_PREFERENCE};
    use windows::Win32::UI::WindowsAndMessaging::{
        GetSystemMetrics, GetWindowLongPtrW, IsWindowArranged, IsZoomed, GWL_EXSTYLE,
        SM_REMOTESESSION, WS_EX_LAYERED,
    };

    // 0 = square：最大化 / 贴靠 / 远程桌面都不圆角。
    let square = unsafe { IsZoomed(hwnd).as_bool() }
        || unsafe { IsWindowArranged(hwnd).as_bool() }
        || unsafe { GetSystemMetrics(SM_REMOTESESSION) != 0 };
    if square {
        return 0.0;
    }
    // ★ 分层窗（贴图 / 便签 / 画中画）：alpha 由我们逐像素自绘，DWM **不给它加圆角**。
    // 照 preference 取 8 DIP 去切，会把这些本来方角的窗削掉一圈边环——那是新伪影。
    // 这里的 0 不是"猜不到"，是事实。
    let ex = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } as u32;
    if ex & WS_EX_LAYERED.0 != 0 {
        return 0.0;
    }
    let mut pref = 0u32; // DWMWCP_DEFAULT
    if unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            std::ptr::from_mut(&mut pref).cast(),
            std::mem::size_of::<u32>() as u32,
        )
    }
    .is_err()
    {
        return 0.0;
    }
    // ★ Win10/11 双支持的天然分界：`DWMWA_WINDOW_CORNER_PREFERENCE` 是 Win11 新增的
    // attribute，Win10 上 DwmGetWindowAttribute 直接失败 → 上面已 return 0（方角）。
    // 不必开 Wdk feature 查 build 号（RtlGetVersion 在 Wdk，而 GetVersionEx 会撒谎）。
    let dips = match pref {
        0 | 1 => 8.0_f32, // DEFAULT | ROUND
        2 => 4.0,         // ROUNDSMALL
        3 => 0.0,         // DONOTROUND
        _ => return 0.0,
    };
    if dips == 0.0 {
        return 0.0;
    }
    let dpi = unsafe { windows::Win32::UI::HiDpi::GetDpiForWindow(hwnd) };
    if dpi == 0 {
        return 0.0;
    }
    dips * dpi as f32 / 96.0
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ★ 圆角 mask 的核心判据（移植 alphashot alpha.rs:304-313 的单测口径）：
    /// ① 角像素 alpha 归零且 RGB 清零；② 边中点保持全不透明；
    /// ③ 四角对称；④ 已有 alpha 被 `min` 保留（cap 而非 multiply——
    /// 半透明像素乘 coverage 会二次相乘发黑）。
    #[test]
    fn corner_mask_zeroes_corners_keeps_edges_and_caps_existing_alpha() {
        use super::{apply_corner_mask, corner_coverage};

        // 纯函数判据：16×16、半径 8
        assert_eq!(corner_coverage(0, 0, 16, 16, 8.0), 0.0, "角点全覆盖 = 0");
        // ★ 边中点不是精确 1.0（alphashot 公式在半径 8 / 尺寸 16 下给 0.983）——
        // 1px 羽化本来就会轻微碰到边中点，这是算法原样，不是 bug。
        assert!(
            corner_coverage(8, 0, 16, 16, 8.0) > 0.95,
            "上边中点几乎不透明"
        );
        assert!(
            corner_coverage(0, 8, 16, 16, 8.0) > 0.95,
            "左边中点几乎不透明"
        );
        assert_eq!(corner_coverage(15, 15, 16, 16, 8.0), 0.0, "对角也归零");
        assert_eq!(
            corner_coverage(2, 3, 16, 16, 8.0),
            corner_coverage(3, 2, 16, 16, 8.0),
            "mask 对称"
        );
        assert_eq!(corner_coverage(0, 0, 16, 16, 0.0), 1.0, "半径 0 = 不做");

        // 端到端：32×32 全不透明白图，半径 8 → 四角透明、边中点不透明。
        let mut bmp = RgbaBitmap::new(32, 32, vec![255u8; 32 * 32 * 4]).expect("位图");
        apply_corner_mask(&mut bmp, 8.0);
        let alpha = |x: usize, y: usize| bmp.rgba[(y * 32 + x) * 4 + 3];
        assert_eq!(alpha(0, 0), 0, "左上角必须全透明");
        assert_eq!(alpha(31, 0), 0, "右上角必须全透明");
        assert_eq!(alpha(0, 31), 0, "左下角必须全透明");
        assert_eq!(alpha(31, 31), 0, "右下角必须全透明");
        assert_eq!(alpha(16, 0), 255, "上边中点不透明");
        assert_eq!(alpha(0, 16), 255, "左边中点不透明");
        assert_eq!(alpha(16, 16), 255, "中心不透明");
        // 角透明像素的 RGB 也要清零（不留脏数据）
        assert_eq!(&bmp.rgba[0..4], &[0, 0, 0, 0]);

        // cap 语义：已有 alpha=64 的半透明像素，mask 只能 min、不能乘到更小。
        let mut bmp2 = RgbaBitmap::new(16, 16, vec![255u8; 16 * 16 * 4]).expect("位图");
        // (2,2) 离角最近，coverage 约 0.6；预置 alpha 64 后结果应仍是 64（min 保留）。
        let idx = ((2 * 16 + 2) * 4) + 3;
        bmp2.rgba[idx] = 64;
        apply_corner_mask(&mut bmp2, 8.0);
        assert_eq!(
            bmp2.rgba[idx], 64,
            "cap：已有 alpha 64 不该被 coverage 二次相乘压低"
        );
    }

    /// 反预乘的纯逻辑钉子：不透明色逐字节过；半透明按稳健取整；全透明 RGB 归零。
    #[test]
    fn unpremultiply_roundtrips_opaque_and_zeroes_transparent() {
        // 2×2：不透明红 / 半透明(128)白 / 全透明 / 不透明绿，BGRA 顺序
        let bgra = vec![
            0, 0, 255, 255, // 红
            255, 255, 255, 128, // 半透明白（预乘值应是 128）
            0, 0, 0, 0, // 全透明
            0, 255, 0, 255, // 绿
        ];
        let bmp = bgra_to_rgba_unpremultiply(&bgra, 2, 2).expect("测试缓冲尺寸一致");
        let px = |i: usize| -> [u8; 4] { bmp.rgba[i * 4..i * 4 + 4].try_into().expect("4 字节") };
        assert_eq!(px(0), [255, 0, 0, 255], "不透明红逐字节过");
        assert_eq!(px(2), [0, 0, 0, 0], "全透明 RGB 归零");
        assert_eq!(px(3), [0, 255, 0, 255], "不透明绿逐字节过");
        // 半透明白：预乘 128 → 非预乘应回到 ~255
        let mid = px(1);
        assert_eq!(mid[3], 128, "alpha 原样保留");
        assert!(
            mid[0] >= 250 && mid[1] >= 250 && mid[2] >= 250,
            "反预乘应还原白色"
        );
    }
}
