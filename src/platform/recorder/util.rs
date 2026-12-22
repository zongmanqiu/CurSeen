//! 录屏公共件：D3D 设备 / 纹理、SinkWriter 创建与硬件回退、光标绘制、显示器挑选。

use std::time::{Duration, Instant};

use windows::core::{Interface, Result as WinResult};
use windows::Win32::Foundation::POINT;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Gdi::{
    StretchDIBits, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, SRCCOPY,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DrawIconEx, GetCursorInfo, GetCursorPos, CURSORINFO, CURSOR_SHOWING, DI_NORMAL, HICON,
};

use crate::platform::capture_share;

// 兄弟子模块同属 recorder 命名空间，glob 互引（未用不告警）。
use super::*;

// ─────────────────────────── 通用辅助 ───────────────────────────

/// 第 `tick` 帧应该送出的绝对时刻。
pub(super) fn frame_deadline(start: Instant, frame_dur: Duration, tick: i64) -> Instant {
    start + frame_dur * tick.max(0) as u32
}

/// 用 GDI 抓一张当前画面铺进采集纹理，作为"第一帧"。
///
/// 返回是否成功。失败不致命：顶多是"屏幕真的静止时没有首帧"，DXGI 的第一帧一到就补上了。
pub(super) unsafe fn prime_with_gdi(
    context: &ID3D11DeviceContext,
    tex: &ID3D11Texture2D,
    r: &windows::Win32::Foundation::RECT,
    out_w: u32,
    out_h: u32,
) -> bool {
    let rect = crate::platform::display::ScreenRect {
        x: r.left,
        y: r.top,
        w: r.right - r.left,
        h: r.bottom - r.top,
    };
    // 尺寸必须逐像素对上：DXGI 那边把奇数边长向下取了偶，GDI 抓的是原始尺寸。
    if rect.w != out_w as i32 || rect.h != out_h as i32 {
        return false;
    }
    let Ok(shot) = crate::platform::screenshot::grab(rect) else {
        return false;
    };
    let dst: ID3D11Resource = match tex.cast() {
        Ok(r) => r,
        Err(_) => return false,
    };
    context.UpdateSubresource(Some(&dst), 0, None, shot.bgra.as_ptr().cast(), out_w * 4, 0);
    true
}

/// 把采集纹理清成不透明黑底（首帧兜底失败时用，避免写进未初始化内容）。
pub(super) unsafe fn clear_acq_black(
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
    tex: &ID3D11Texture2D,
) {
    let mut rtv: Option<ID3D11RenderTargetView> = None;
    if device
        .CreateRenderTargetView(tex, None, Some(&mut rtv))
        .is_ok()
    {
        if let Some(v) = rtv {
            context.ClearRenderTargetView(&v, &[0.0_f32, 0.0, 0.0, 1.0]);
        }
    }
}

/// D3D11 staging Map 真正保证可读的字节数：`(height-1)*RowPitch + row_bytes`
/// （最后一行只保证有效像素，不保证行尾填充）；返回 `None` 表示长度溢出。
fn staging_span(row_pitch: usize, row_bytes: usize, height: usize) -> Option<usize> {
    if height == 0 {
        return Some(0);
    }
    if row_pitch < row_bytes {
        return None;
    }
    row_pitch.checked_mul(height - 1)?.checked_add(row_bytes)
}

/// 把一张纹理的像素读回内存（BGRA，紧密排布，行距已压掉）。
///
/// `staging` 必须是同尺寸的 `USAGE_STAGING` + `CPU_ACCESS_READ` 纹理，跨帧复用。
pub(super) unsafe fn readback_bgra(
    context: &ID3D11DeviceContext,
    staging: &ID3D11Texture2D,
    src: ID3D11Texture2D,
    w: u32,
    h: u32,
) -> std::result::Result<Vec<u8>, String> {
    let dst: ID3D11Resource = staging
        .cast()
        .map_err(|e| format!("staging 转型失败: {e}"))?;
    let from: ID3D11Resource = src.cast().map_err(|e| format!("源纹理转型失败: {e}"))?;
    context.CopyResource(Some(&dst), Some(&from));
    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    context
        .Map(&dst, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
        .map_err(|e| format!("Map 读回失败: {e}"))?;
    struct UnmapGuard<'a>(&'a ID3D11DeviceContext, &'a ID3D11Resource);
    impl Drop for UnmapGuard<'_> {
        fn drop(&mut self) {
            // SAFETY: 与上面的 Map 成功调用配对；任何返回路径（含提前 Err）都解除映射。
            unsafe {
                self.0.Unmap(self.1, 0);
            }
        }
    }
    let _unmap = UnmapGuard(context, &dst);
    let row = (w as usize)
        .checked_mul(4)
        .ok_or_else(|| "回读行字节数溢出".to_string())?;
    let pitch = mapped.RowPitch as usize;
    if mapped.pData.is_null() {
        return Err("GPU staging 映射为空".to_string());
    }
    if pitch < row {
        return Err(format!("GPU staging 行距不足：RowPitch={pitch}，需要 ≥{row}"));
    }
    let span = staging_span(pitch, row, h as usize)
        .ok_or_else(|| "GPU staging 有效字节数溢出".to_string())?;
    let total = row
        .checked_mul(h as usize)
        .ok_or_else(|| "回读总字节数溢出".to_string())?;
    let mut out = Vec::with_capacity(total);
    {
        // SAFETY: `mapped.pData` 是 D3D11 Map(READ) 返回的暂存纹理映射指针，前 `span`
        // 字节（(h-1)*RowPitch + w*4）有效可读；逐行只取前 `row` 字节，绝不读末行 padding。
        let all = std::slice::from_raw_parts(mapped.pData.cast::<u8>(), span);
        for y in 0..h as usize {
            let s = y * pitch;
            out.extend_from_slice(&all[s..s + row]);
        }
    }
    Ok(out)
}

/// 睡到 `t`。
///
/// ★ 不能用裸 `thread::sleep`：Windows 默认定时器粒度约 **15.6ms**，`sleep(5ms)` 实际会
/// 睡到下一个时钟滴答。实测每帧为此多花 7ms —— 30fps 的 33ms 预算变成 40ms，3 秒只
/// 录到 75 帧，而 MP4 的时长是按「帧数 ÷ 声明帧率」算的，于是 3 秒录出 2.5 秒、
/// 画面整体快了 20%。
///
/// 所以最后 2ms 改成忙等（`spin_loop`），把这 15ms 的量化误差压到微秒级。
/// 只在最后不到 2ms 里转空循环，CPU 代价可以忽略。
pub(super) fn sleep_until(t: Instant) {
    loop {
        let now = Instant::now();
        if now >= t {
            return;
        }
        let left = t - now;
        if left > Duration::from_millis(2) {
            std::thread::sleep(left - Duration::from_millis(2));
        } else {
            std::hint::spin_loop();
        }
    }
}

/// 重建退避三段带：前段密集快试（瞬时模式切换几十 ms 就过），后段放宽等系统过渡完。
/// 总窗口 ≈7.25s —— 覆盖慢速过渡（改分辨率/驱动重置 1~2s），又不至于楔在重建上太久。
/// （分级退避的通行形状：带内计数、逐段放宽；参数为适配我们
/// "重建失败就体面收尾"的语义收紧了总时长。）
pub(super) const DUP_RETRY_BANDS: [(&str, u32, u32); 3] =
    [("快试", 25, 10), ("过渡", 100, 20), ("慢等", 500, 10)];

/// 第 `attempt` 次重试前应睡多久（attempt 从 0 起；越界取最后一段值）。
pub(super) fn dup_retry_sleep(attempt: u32) -> Duration {
    let mut rest = attempt;
    for &(_, ms, count) in &DUP_RETRY_BANDS {
        if rest < count {
            return Duration::from_millis(ms as u64);
        }
        rest -= count;
    }
    Duration::from_millis(
        DUP_RETRY_BANDS
            .last()
            .map(|&(_, ms, _)| ms as u64)
            .unwrap_or(50),
    )
}

/// 建桌面复制（失败重试若干次：分辨率切换 / 全屏游戏切出时 D3D 需要一点时间）。
pub(super) unsafe fn duplicate_with_retry(
    output1: &IDXGIOutput1,
    device: &ID3D11Device,
    out: &mut Option<IDXGIOutputDuplication>,
) -> std::result::Result<(), String> {
    let total: u32 = DUP_RETRY_BANDS.iter().map(|&(_, _, c)| c).sum();
    let total_ms: u64 = (0..total)
        .map(|a| dup_retry_sleep(a).as_millis() as u64)
        .sum();
    let mut last = String::new();
    for attempt in 0..total {
        match output1.DuplicateOutput(device) {
            Ok(d) => {
                *out = Some(d);
                return Ok(());
            }
            Err(e) => {
                last = format!("{e}");
                std::thread::sleep(dup_retry_sleep(attempt));
            }
        }
    }
    Err(format!(
        "建立桌面复制失败（重试 {total} 次 / 退避窗口 {total_ms}ms）: {last}"
    ))
}

pub(super) unsafe fn create_texture(
    device: &ID3D11Device,
    w: u32,
    h: u32,
    format: DXGI_FORMAT,
    bind: u32,
    misc: u32,
) -> std::result::Result<ID3D11Texture2D, String> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: w,
        Height: h,
        MipLevels: 1,
        ArraySize: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: bind,
        CPUAccessFlags: 0,
        MiscFlags: misc,
    };
    let mut tex: Option<ID3D11Texture2D> = None;
    device
        .CreateTexture2D(&desc, None, Some(&mut tex))
        .map_err(|e| format!("创建纹理失败: {e}"))?;
    tex.ok_or_else(|| "创建纹理失败（无返回）".to_string())
}

/// 建一张可被 CPU 映射的中转纹理（MP4 / GIF 回读共用）。
pub(super) unsafe fn create_staging_texture(
    device: &ID3D11Device,
    w: u32,
    h: u32,
) -> std::result::Result<ID3D11Texture2D, String> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: w,
        Height: h,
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
    let mut tex: Option<ID3D11Texture2D> = None;
    device
        .CreateTexture2D(&desc, None, Some(&mut tex))
        .map_err(|e| format!("创建中转纹理失败: {e}"))?;
    tex.ok_or_else(|| "创建中转纹理失败（无返回）".to_string())
}

/// 给转换器设置输入 / 输出媒体类型。
pub(super) unsafe fn set_video_type(
    converter: &IMFTransform,
    input: bool,
    subtype: windows::core::GUID,
    w: u32,
    h: u32,
    stride: u32,
) -> WinResult<()> {
    let t: IMFMediaType = MFCreateMediaType()?;
    t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
    t.SetGUID(&MF_MT_SUBTYPE, &subtype)?;
    t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
    t.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, (1u64 << 32) | 1)?;
    t.SetUINT64(&MF_MT_FRAME_SIZE, ((w as u64) << 32) | (h as u64))?;
    t.SetUINT32(&MF_MT_DEFAULT_STRIDE, stride)?;
    if input {
        converter.SetInputType(0, &t, 0)
    } else {
        converter.SetOutputType(0, &t, 0)
    }
}

/// 枚举系统里的**硬件** H264 编码器，返回第一个的友好名。
///
/// 这是"自动识别 GPU"的实现：`MFT_ENUM_FLAG_HARDWARE` 只列硬件 MFT（Intel QSV /
/// NVIDIA NVENC / AMD VCE 注册的都是这一类），软件编码器（Microsoft H264 Encoder）
/// 不在其中。返回 `None` = 本机没有硬件编码器（或是驱动没注册），此时硬件加速选项
/// 必然退回 CPU。
///
/// 不需要 COM 初始化（`MFTEnumEx` 与 `CoTaskMemFree` 都是裸 API）。
///
/// `MFStartup`/`MFShutdown` 是**保险**：MSDN 没写枚举 MFT 必须先起平台，但官方示例都先起。
/// 这一对是引用计数式的（+1 / -1），与正在录制的那条链路各算各的、不会互相踢掉。
/// 本函数只在打开控制面板时跑一次，代价可以忽略。
pub fn hardware_encoder_name() -> Option<String> {
    unsafe {
        let started = MFStartup(MF_VERSION, MFSTARTUP_LITE).is_ok();
        let name = hardware_encoder_name_inner();
        if started {
            let _ = MFShutdown();
        }
        name
    }
}

pub(super) unsafe fn hardware_encoder_name_inner() -> Option<String> {
    let out_type = MFT_REGISTER_TYPE_INFO {
        guidMajorType: MFMediaType_Video,
        guidSubtype: MFVideoFormat_H264,
    };
    // ★ 类型是 `IMFActivate***` 里的"二级指针"那一级：`Option<IMFActivate>` 是裸指针
    // 宽度，所以 `*mut Option<IMFActivate>` ≡ `IMFActivate**`（数组首地址），
    // 传 `&mut arr` 正好对上包装里的 `*mut *mut Option<IMFActivate>`。
    // 上一版把 `arr` 写成三级指针又传 `arr` 本身，编译器拦下了——那是把 null 当出参，
    // `MFTEnumEx` 会往 null 写数组首地址。
    let mut arr: *mut Option<IMFActivate> = std::ptr::null_mut();
    let mut count = 0u32;
    MFTEnumEx(
        MFT_CATEGORY_VIDEO_ENCODER,
        MFT_ENUM_FLAG_HARDWARE,
        None,
        Some(&out_type),
        &mut arr,
        &mut count,
    )
    .ok()?;
    if arr.is_null() {
        return None;
    }
    let mut name = None;
    for i in 0..count as usize {
        let slot = arr.add(i);
        // ★ 用 `read` 而不是 `*slot`：`Option<IMFActivate>` 的 Copy 语义会多一次
        // AddRef，之后数组又被整块释放、没人 Release，引用计数就漏了。
        let act: Option<IMFActivate> = std::ptr::read(slot);
        if act.is_none() {
            continue;
        }
        if name.is_none() {
            if let Some(a) = act.as_ref() {
                // 缓冲式 `GetString`：容量 256 个 u16，够任何驱动名（超出会返回
                // `E_NOT_SUFFICIENT_BUFFER`，这里视作拿不到名字，不影响"有硬件编码器"的判断）。
                let mut buf = [0u16; 256];
                if a.GetString(&MFT_FRIENDLY_NAME_Attribute, &mut buf, None)
                    .is_ok()
                {
                    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
                    let s = String::from_utf16_lossy(&buf[..end]);
                    if !s.is_empty() {
                        name = Some(s);
                    }
                }
            }
        }
        drop(act);
    }
    CoTaskMemFree(Some(arr as *const core::ffi::c_void));
    name
}

/// 建 MP4 SinkWriter：输出 H264 + AAC，输入 NV12 + PCM。
///
/// 返回 `(sink, 是否真的用了硬件编码, 音频流号)`。
///
/// ★ 音频流号来自 `AddStream` 返回值并一路传到 `WriteSample`，不写死 stream 1。
///
/// `Hardware::Auto` 下的**自动回退**：先带 `MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS`
/// 建；建不出来（老显卡、驱动没装编码器、被虚拟化环境屏蔽）就原样再来一次但关掉它。
/// 这样"硬件加速=自动"永远不会比"关"更糟 —— 最坏也只是退成软件编码。
///
/// ★★ `ENABLE_HARDWARE_TRANSFORMS` 只是**允许** MF 用硬件 MFT，没注册硬件编码器时
/// MF 会**静默**选软件 MFT。开工前用 `MFTEnumEx`（`MFT_ENUM_FLAG_HARDWARE`）
/// 查注册表：没有就走软件路径，返回值 = 是否真启用了硬件编码。
// ★ clippy::too_many_arguments：Media Foundation 建编码器的参数全集（路径/帧率/码率/
// 宽高/有无音频/硬件档/设备管理器）；两个函数保持镜像签名，自动回退时逐参透传。
#[allow(clippy::too_many_arguments)]
pub(super) unsafe fn create_sink_writer(
    path: &std::path::Path,
    fps: u32,
    bitrate_kbps: u32,
    w: u32,
    h: u32,
    has_audio: bool,
    hardware: Hardware,
    mgr: &IMFDXGIDeviceManager,
) -> std::result::Result<(IMFSinkWriter, bool, u32), String> {
    let allow_hw = hardware == Hardware::Auto;
    let want_hw = allow_hw && hardware_encoder_name_inner().is_some();
    if allow_hw && !want_hw {
        log::info!("未发现硬件 H264 编码器，直接使用软件编码");
    }
    match create_sink_writer_inner(path, fps, bitrate_kbps, w, h, has_audio, want_hw, mgr) {
        Ok((s, astream)) => Ok((s, want_hw, astream)),
        Err(e) if want_hw => {
            log::warn!("硬件编码不可用，回退软件编码（原因：{e}）");
            let (s, astream) =
                create_sink_writer_inner(path, fps, bitrate_kbps, w, h, has_audio, false, mgr)?;
            Ok((s, false, astream))
        }
        Err(e) => Err(e),
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) unsafe fn create_sink_writer_inner(
    path: &std::path::Path,
    fps: u32,
    bitrate_kbps: u32,
    w: u32,
    h: u32,
    has_audio: bool,
    allow_hw: bool,
    mgr: &IMFDXGIDeviceManager,
) -> std::result::Result<(IMFSinkWriter, u32), String> {
    let mut attrs: Option<IMFAttributes> = None;
    MFCreateAttributes(&mut attrs, 0).map_err(|e| format!("MFCreateAttributes: {e}"))?;
    let attrs = attrs.ok_or_else(|| "MFCreateAttributes 无返回".to_string())?;
    if allow_hw {
        attrs
            .SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)
            .map_err(|e| format!("启用硬件编码失败: {e}"))?;
    }
    // ★★ 让它和转换器共用本会话的 D3D 设备。必须**在 `MFCreateSinkWriterFromURL` 之前**
    // 填进属性 —— 编码器 MFT 是随 SinkWriter 一起装配的，建完再设就没用了。
    // 不设的话编码器也自建设备，而我们要它吃的是转换器（在**我们**设备上）产出的
    // DXGI 样本：跨设备又是一次未定义行为，正是 `0x887A0005` 的另一半来源。
    attrs
        .SetUnknown(&MF_SINK_WRITER_D3D_MANAGER, mgr)
        .map_err(|e| format!("给编码器设置 D3D 设备失败: {e}"))?;

    // ★★ 关掉 SinkWriter 的默认**实时节流** + 开低延迟（修"不确定性
    // 录制失败"）。默认节流是为直播转码设计的：编码器 MFT 忙起来会**反压/拒收**
    // 样本——实测两种表现：产物样本被大量丢弃（打不开/时长缩水），或
    // `WriteSample` 把录制线程楔死（→ 停止时 UI 跟着卡死 → 强杀 → moov 没写
    // → 产物打不开）。录屏是"能丢帧也绝不能楔死"的场景，方向与直播相反。
    attrs
        .SetUINT32(&MF_SINK_WRITER_DISABLE_THROTTLING, 1)
        .map_err(|e| format!("关闭节流失败: {e}"))?;
    attrs
        .SetUINT32(&MF_LOW_LATENCY, 1)
        .map_err(|e| format!("设置低延迟失败: {e}"))?;

    // ── 视频流（stream 0）──
    let out_type: IMFMediaType =
        MFCreateMediaType().map_err(|e| format!("MFCreateMediaType: {e}"))?;
    out_type
        .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
        .map_err(|_| "设置 MAJOR_TYPE 失败".to_string())?;
    out_type
        .SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_H264)
        .map_err(|_| "设置输出 SUBTYPE 失败".to_string())?;
    out_type
        .SetUINT32(&MF_MT_AVG_BITRATE, bitrate_kbps * 1000)
        .map_err(|_| "设置码率失败".to_string())?;
    out_type
        .SetUINT64(&MF_MT_FRAME_RATE, ((fps as u64) << 32) | 1)
        .map_err(|_| "设置帧率失败".to_string())?;
    out_type
        .SetUINT64(&MF_MT_FRAME_SIZE, ((w as u64) << 32) | (h as u64))
        .map_err(|_| "设置尺寸失败".to_string())?;
    out_type
        .SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, (1u64 << 32) | 1)
        .map_err(|_| "设置宽高比失败".to_string())?;
    out_type
        .SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)
        .map_err(|_| "设置扫描模式失败".to_string())?;

    let hpath = windows::core::HSTRING::from(path.to_string_lossy().as_ref());
    let sink: IMFSinkWriter = MFCreateSinkWriterFromURL(&hpath, None, Some(&attrs))
        .map_err(|e| format!("创建 SinkWriter 失败: {e}"))?;
    let vstream = sink
        .AddStream(&out_type)
        .map_err(|e| format!("AddStream 失败: {e}"))?;

    let in_type: IMFMediaType =
        MFCreateMediaType().map_err(|e| format!("MFCreateMediaType: {e}"))?;
    in_type
        .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
        .map_err(|_| "设置输入 MAJOR_TYPE 失败".to_string())?;
    in_type
        .SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12)
        .map_err(|_| "设置输入 SUBTYPE 失败".to_string())?;
    in_type
        .SetUINT64(&MF_MT_FRAME_SIZE, ((w as u64) << 32) | (h as u64))
        .map_err(|_| "设置输入尺寸失败".to_string())?;
    in_type
        .SetUINT64(&MF_MT_FRAME_RATE, ((fps as u64) << 32) | 1)
        .map_err(|_| "设置输入帧率失败".to_string())?;
    in_type
        .SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, (1u64 << 32) | 1)
        .map_err(|_| "设置输入宽高比失败".to_string())?;
    in_type
        .SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)
        .map_err(|_| "设置输入扫描模式失败".to_string())?;
    in_type
        .SetUINT32(&MF_MT_DEFAULT_STRIDE, w)
        .map_err(|_| "设置输入 stride 失败".to_string())?;
    sink.SetInputMediaType(vstream, &in_type, None)
        .map_err(|e| format!("SetInputMediaType 失败: {e}"))?;

    // ── 音频流（可选）──
    // AAC 编码：128kbps / 48kHz / 立体声。流号由 `AddStream` 的返回值决定。
    let mut astream: u32 = u32::MAX;
    if has_audio {
        let audio_out: IMFMediaType =
            MFCreateMediaType().map_err(|e| format!("创建音频输出类型失败: {e}"))?;
        audio_out
            .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)
            .map_err(|_| "音频 MAJOR_TYPE 失败".to_string())?;
        audio_out
            .SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_AAC)
            .map_err(|_| "音频 SUBTYPE 失败".to_string())?;
        audio_out
            .SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, 16000)
            .map_err(|_| "音频码率失败".to_string())?;
        audio_out
            .SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, 48000)
            .map_err(|_| "音频采样率失败".to_string())?;
        audio_out
            .SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2)
            .map_err(|_| "音频声道数失败".to_string())?;
        audio_out
            .SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)
            .map_err(|_| "音频位深失败".to_string())?;
        let astream_ret = sink
            .AddStream(&audio_out)
            .map_err(|e| format!("音频 AddStream 失败: {e}"))?;
        astream = astream_ret;

        let audio_in: IMFMediaType =
            MFCreateMediaType().map_err(|e| format!("创建音频输入类型失败: {e}"))?;
        audio_in
            .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)
            .map_err(|_| "音频输入 MAJOR_TYPE 失败".to_string())?;
        audio_in
            .SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_PCM)
            .map_err(|_| "音频输入 SUBTYPE 失败".to_string())?;
        audio_in
            .SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, 48000)
            .map_err(|_| "音频输入采样率失败".to_string())?;
        audio_in
            .SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2)
            .map_err(|_| "音频输入声道数失败".to_string())?;
        audio_in
            .SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)
            .map_err(|_| "音频输入位深失败".to_string())?;
        audio_in
            .SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, 4)
            .map_err(|_| "音频输入对齐失败".to_string())?;
        audio_in
            .SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, 48000 * 4)
            .map_err(|_| "音频输入字节率失败".to_string())?;
        sink.SetInputMediaType(astream, &audio_in, None)
            .map_err(|e| format!("音频 SetInputMediaType 失败: {e}"))?;
    }

    sink.BeginWriting()
        .map_err(|e| format!("BeginWriting 失败: {e}"))?;
    Ok((sink, astream))
}

/// 用一张纹理包出一个 `IMFSample`（不拷像素，只是引用）。
pub(super) unsafe fn sample_from_texture(
    tex: &ID3D11Texture2D,
) -> std::result::Result<IMFSample, String> {
    let surface: IDXGISurface = tex
        .cast()
        .map_err(|e| format!("纹理转 IDXGISurface 失败: {e}"))?;
    let buf = MFCreateDXGISurfaceBuffer(&ID3D11Texture2D::IID, &surface, 0, false)
        .map_err(|e| format!("MFCreateDXGISurfaceBuffer 失败: {e}"))?;
    let sample: IMFSample = MFCreateSample().map_err(|e| format!("MFCreateSample 失败: {e}"))?;
    sample
        .AddBuffer(&buf)
        .map_err(|e| format!("AddBuffer 失败: {e}"))?;
    Ok(sample)
}

/// 把共享槽里的放大镜面板贴进采集纹理（GDI，与 [`draw_cursor`] 同一条 GetDC 通道）。
///
/// 槽空（没开放大镜 / 面板还没出过画 / 录制已收尾）时零开销。单帧失败不致命：
/// 少贴一帧，下一帧还会再来。
pub(super) unsafe fn composite_pip_frames(
    tex: &ID3D11Texture2D,
    origin: POINT,
    tex_w: u32,
    tex_h: u32,
) {
    for f in &capture_share::snapshot() {
        if let Err(e) = blit_pip_frame(tex, f, origin, tex_w, tex_h) {
            log::warn!("pip blit 失败: {e}");
        }
    }
}

/// 贴一帧放大镜面板：面板矩形（虚拟桌面）→ 本输出纹理坐标，1:1 直拷。
///
/// 失败不致命（`Err` 被调用方忽略）。
pub(super) unsafe fn blit_pip_frame(
    tex: &ID3D11Texture2D,
    f: &capture_share::PipFrame,
    origin: POINT,
    tex_w: u32,
    tex_h: u32,
) -> WinResult<()> {
    let Some(r) =
        capture_share::pip_blit_rect((f.x, f.y, f.w, f.h), (origin.x, origin.y), (tex_w, tex_h))
    else {
        return Ok(()); // 面板在别的屏上 / 完全落在裁剪区外
    };
    if f.bgra.len() < f.w as usize * f.h as usize * 4 {
        return Ok(()); // 防御：不完整帧不贴
    }
    let surface: IDXGISurface1 = tex.cast()?;
    let hdc = surface.GetDC(false)?;
    let bi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: f.w,
            // 负值 = top-down，与面板 DIB 的行序一致（`Panel::create` 同款约定）。
            biHeight: -f.h,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let rows = StretchDIBits(
        hdc,
        r.dst_x,
        r.dst_y,
        r.w,
        r.h,
        r.src_x,
        r.src_y,
        r.w,
        r.h,
        Some(f.bgra.as_ptr().cast()),
        &bi,
        DIB_RGB_COLORS,
        SRCCOPY,
    );
    let _ = surface.ReleaseDC(None);
    // ★ GDI 的失败大多是返回 0 行而不报错——这条 warn 是合成静默失效时的唯一线索
    // （排查"录屏里没有放大画面"时钉下的教训）。
    if rows == 0 {
        log::warn!(
            "pip blit StretchDIBits 画了 0 行（目标 {}x{} @ {},{}）",
            r.w,
            r.h,
            r.dst_x,
            r.dst_y
        );
    }
    Ok(())
}

/// 把鼠标指针画到纹理上（GDI）。
///
/// DXGI 桌面复制产出的是"没有光标的那张图"——光标是 DWM 合成时才叠上去的。要录进去
/// 只能自己画：纹理带 `GDI_COMPATIBLE` 就能取到 HDC，`DrawIconEx` 一步到位。
///
/// 失败不致命（`Err` 被忽略）：少个光标也比整段录不出来好。
/// `origin` 为该输出在虚拟桌面中的左上角（物理像素）。`DrawIconEx` 把光标画到"本输出纹理"
/// 上，而 `ci.ptScreenPos` 是**全虚拟桌面**的绝对坐标，故要减去 `origin` 偏移——否则非主屏
/// （位于主屏左/上方，其 `DesktopCoordinates.left/top` 为负）上光标会被画到纹理之外。
/// 光标的**落笔原点**：屏幕热点坐标 → 图标位图左上角。
///
/// ★ `DrawIconEx` 的 `(xLeft, yTop)` 是图标位图左上角，而 `GetCursorInfo` 的
/// `ptScreenPos` 是热点（箭头尖、I-beam 中心等）。必须用 `GetIconInfo` 取
/// hotspot 再减，否则光标会偏 4–12 px。
///
/// 纯函数（坐标换算部分）便于单测钉住；hotspot 的取得见 [`draw_cursor`]。
pub(super) fn cursor_draw_origin(
    screen_pos: (i32, i32),
    origin: (i32, i32),
    hotspot: (i32, i32),
) -> (i32, i32) {
    (
        screen_pos.0 - origin.0 - hotspot.0,
        screen_pos.1 - origin.1 - hotspot.1,
    )
}

/// 查一个光标句柄的 hotspot（物理像素）。查不到返回 (0,0)（箭头通常就是 (0,0)）。
///
/// ★ `GetIconInfo` 对**共享**图标句柄会失败（ScreenToGif 踩过同款坑），必须先
/// `CopyIcon` 复制一份私有句柄再查，用完 `DestroyIcon` 归还。
/// ★ 静态回查：同一 HICON 的 hotspot 恒定，而这个函数**每帧**被调用——
/// 60fps 下每秒 240 次 GDI 对象分配/释放。按句柄缓存最近一次结果，光标不变时
/// 零 GDI 调用（光标变化率极低；缓存只留 1 条，不积累）。
unsafe fn cursor_hotspot(hcursor: HICON) -> (i32, i32) {
    use std::cell::Cell;
    thread_local! {
        static LAST: Cell<Option<(isize, (i32, i32))>> = const { Cell::new(None) };
    }
    let key = hcursor.0 as isize;
    if let Some((k, hs)) = LAST.get() {
        if k == key {
            return hs;
        }
    }
    let hotspot = cursor_hotspot_uncached(hcursor);
    LAST.set(Some((key, hotspot)));
    hotspot
}

unsafe fn cursor_hotspot_uncached(hcursor: HICON) -> (i32, i32) {
    use windows::Win32::UI::WindowsAndMessaging::{CopyIcon, DestroyIcon, GetIconInfo, ICONINFO};
    let Ok(copied) = CopyIcon(hcursor) else {
        return (0, 0);
    };
    let mut info = ICONINFO::default();
    let got = GetIconInfo(copied, &mut info);
    let _ = DestroyIcon(copied);
    if got.is_err() {
        return (0, 0);
    }
    // ICONINFO 的位图句柄（hbmColor/hbmMask）即使光标是单色也由系统分配，
    // 查询方负责释放；不释放会漏 GDI 对象（MSDN 明载）。
    if !info.hbmColor.0.is_null() {
        let _ = windows::Win32::Graphics::Gdi::DeleteObject(info.hbmColor.into());
    }
    if !info.hbmMask.0.is_null() {
        let _ = windows::Win32::Graphics::Gdi::DeleteObject(info.hbmMask.into());
    }
    (info.xHotspot as i32, info.yHotspot as i32)
}

pub(super) unsafe fn draw_cursor(tex: &ID3D11Texture2D, origin: POINT) -> WinResult<()> {
    let mut ci = CURSORINFO {
        cbSize: std::mem::size_of::<CURSORINFO>() as u32,
        ..Default::default()
    };
    GetCursorInfo(&mut ci)?;
    // ★ 按位测而不是等值：Windows 10+ 还有 CURSOR_SUPPRESSDISPLAYCAPTURE（0x2）
    // 可能与 SHOWING（0x1）同置，等值比较会把光标整帧跳过（防御性修复）。
    if ci.flags.0 & CURSOR_SHOWING.0 == 0 || ci.hCursor.0.is_null() {
        return Ok(());
    }
    // ★ hotspot 补偿（见 `cursor_draw_origin`）。
    let hotspot = cursor_hotspot(ci.hCursor.into());
    let (x, y) = cursor_draw_origin(
        (ci.ptScreenPos.x, ci.ptScreenPos.y),
        (origin.x, origin.y),
        hotspot,
    );
    let surface: IDXGISurface1 = tex.cast()?;
    let hdc = surface.GetDC(false)?;
    let ok = DrawIconEx(hdc, x, y, HICON(ci.hCursor.0), 0, 0, 0, None, DI_NORMAL);
    let _ = surface.ReleaseDC(None);
    ok
}

/// 当前鼠标位置（物理像素）。取不到返回 (0,0)。
pub(super) fn current_cursor_pos() -> POINT {
    let mut p = POINT::default();
    unsafe {
        if GetCursorPos(std::ptr::addr_of_mut!(p)).is_err() {
            p = POINT { x: 0, y: 0 };
        }
    }
    p
}

/// 按区域策略挑一块显示器，**返回它的适配器**：目标屏可能挂在非默认卡上，
/// D3D 设备必须建在那张卡上，否则 `DuplicateOutput` 失败或录错屏。
///
/// `Primary` = 含 (0,0) 的输出（`EnumOutputs` 顺序不保证主屏优先）。
pub(super) unsafe fn pick_output(
    factory: &IDXGIFactory1,
    area: RecordArea,
    cursor: POINT,
    crop: Option<crate::core::geometry::ScreenRect>,
) -> std::result::Result<(IDXGIAdapter, IDXGIOutput), String> {
    // ★ 有选框就按**选框中心**挑显示器，不再看 `area`：框在哪块屏上就录哪块屏。
    let probe = crop.map(|c| POINT {
        x: c.x + c.w / 2,
        y: c.y + c.h / 2,
    });
    let mut first_any: Option<(IDXGIAdapter, IDXGIOutput)> = None;
    let mut primary: Option<(IDXGIAdapter, IDXGIOutput)> = None;
    let mut ai = 0u32;
    while let Ok(a) = factory.EnumAdapters1(ai) {
        ai += 1;
        if ai > 8 {
            break; // 防御：适配器数量不该到 8
        }
        let mut oi = 0u32;
        while let Ok(o) = a.EnumOutputs(oi) {
            oi += 1;
            if oi > 16 {
                break;
            }
            if first_any.is_none() {
                first_any = Some((a.clone().into(), o.clone()));
            }
            if primary.is_none() && output_contains(&o, POINT { x: 0, y: 0 }) {
                primary = Some((a.clone().into(), o.clone()));
            }
            if let Some(p) = probe {
                if output_contains(&o, p) {
                    return Ok((a.into(), o));
                }
            } else if area == RecordArea::Cursor && output_contains(&o, cursor) {
                return Ok((a.into(), o));
            }
        }
    }
    // Primary 策略（且没被 probe/cursor 提前命中）：含 (0,0) 的那块；找不到才退第一个。
    if probe.is_none() && area == RecordArea::Primary {
        if let Some(hit) = primary {
            return Ok(hit);
        }
    }
    first_any
        .map(|(a, o)| (a.into(), o))
        .ok_or_else(|| "没有找到任何显示器".to_string())
}

pub(super) unsafe fn output_contains(output: &IDXGIOutput, p: POINT) -> bool {
    let Ok(d) = output.GetDesc() else {
        return false;
    };
    let r = d.DesktopCoordinates;
    p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom
}

/// 生成默认文件名：`录制_20260916_021453.mp4`。
pub fn default_file_name() -> String {
    let now = chrono::Local::now();
    format!("录制_{}.mp4", now.format("%Y%m%d_%H%M%S"))
}

/// GIF 默认文件名：`动图_20260916_021453.gif`。
pub fn gif_file_name() -> String {
    let now = chrono::Local::now();
    format!("动图_{}.gif", now.format("%Y%m%d_%H%M%S"))
}

/// 截图默认文件名：`截图_20260916_021453.png`。
pub fn shot_file_name() -> String {
    let now = chrono::Local::now();
    format!("截图_{}.png", now.format("%Y%m%d_%H%M%S"))
}

/// 把动态错误串漏成 `&'static str`（`CurSeenError::Unsupported` 只吃静态串）。
pub(super) fn leak(s: &str) -> &'static str {
    Box::leak(s.to_string().into_boxed_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn staging_span_covers_only_valid_last_row() {
        assert_eq!(staging_span(12, 8, 2), Some(20));
        assert_eq!(staging_span(12, 8, 1), Some(8));
        assert_eq!(staging_span(8, 8, 2), Some(16));
        assert_eq!(staging_span(0, 0, 0), Some(0));
        assert_eq!(staging_span(usize::MAX, 4, 2), None);
    }
}
