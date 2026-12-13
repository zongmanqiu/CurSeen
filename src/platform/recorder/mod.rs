//! 屏幕录制：DXGI Desktop Duplication 采集 + Media Foundation H264/AAC 编码（可走硬件）。
//!
//! # 为什么是这几个
//!
//! | 环节 | 选择 | 理由 |
//! |---|---|---|
//! | 采集 | **DXGI Desktop Duplication** | 只在屏幕真的变了才给帧（`WAIT_TIMEOUT`），静止时零负载；帧本身就是 D3D 纹理，可以直接进 GPU 流水线，不必每帧拷回内存 |
//! | 转码 | **VideoProcessorMFT**（系统自带） | BGRA → NV12 的活儿交给 GPU，CPU 只发两个指令；**缩放也在这里做**（见「分辨率档」） |
//! | 编码 | **IMFSinkWriter + H264 + AAC** | 系统自带编码器（Intel QSV / NVIDIA NVENC / AMD VCE 都会走 `MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS`），不需要打包 ffmpeg，二进制不涨 |
//! | 音频 | **WASAPI**（麦克风 + loopback） | 系统原生 API，采集麦克风和系统声音，互不干扰 |
//!
//! 三者叠加：录屏期间主线程完全不参与，采集与编码分处**两条后台线程**（采集线程
//! + 编码线程，解耦），两边只以系统内存字节过界、各配一台独立 D3D 设备
//! （共用上下文会在驱动里互等，实测第 1259s 必楔一次，详见 `mp4.rs` 的解耦说明）。
//!
//! # 一次录制 = 一个 [`Session`] + 一个封装器（MP4 用 SinkWriter，GIF 用 GifWriter）
//!
//! 采集部分独立成 [`Session`]（设备 / 复制会话 / 采集纹理 / 光标合成 /
//! 取帧节拍），**MP4 与 GIF 两条通路共用它**。这不是为省几行代码，而是因为
//! DXGI Desktop Duplication **对每个显示器有并发会话限制**：同一输出上后建的会话会把
//! 先前的挤掉。GIF 与录屏各建一份 duplication，就会出现"开一个另一个瞎掉"的偶发故障。
//! 共用 Session 之后，两件事天然互斥。
//!
//! # 分辨率档（720p / 1080p）
//!
//! 采集纹理**永远是原生分辨率**（光标要在原始像素上合成，缩完再画会糊），缩放交给
//! VideoProcessorMFT 的输出类型 —— 它本来就是个缩放器，改一个 `FRAME_SIZE` 就走 GPU，
//! CPU 零成本。于是"720p 档"在 4K 屏上也是免费降下来的。
//!
//! # GIF
//!
//! GIF 不走 Media Foundation（不需要编码器、不需要音频），而是采集 → 读回 → CPU 量化
//! → `gif` crate 编码（见 [`crate::core::gif_enc`] 模块头，那里解释了为什么复用
//! 已有的 `gif` crate 而不是自己写 LZW）。**与录屏共用同一个 [`Session`]**，所以
//! "帧率 / 分辨率 / 录制鼠标"这三个开关对两者语义一致。
//!
//! # 已知边界
//!
//! - **按显示器录制**，不是"虚拟桌面整块"：Desktop Duplication 是 per-output 的 API，
//! 要拼多屏得为每块屏各建一份 duplication 再合成，代价远超收益。
//! - **音频**：WASAPI loopback 采集系统声音，WASAPI eCapture 采集麦克风，
//! 两路混音后编码为 AAC。麦克风支持基于 RNNoise 的神经网络降噪（弱 / 中 / 强三档）。
//! - **GIF 无音频**：格式就不支持，界面上的音频项对它无效。

use std::sync::atomic::{AtomicBool, AtomicI8, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::POINT;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::*;

use crate::core::error::{CurSeenError, Result};

/// 录制区域。
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum RecordArea {
    /// 主显示器。
    Primary,
    /// 录制开始时鼠标所在的显示器。
    Cursor,
}

/// 产物类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum RecKind {
    /// H264 + AAC 的 mp4（走 Media Foundation）。
    Mp4,
    /// 无声 GIF 动图（走 [`crate::core::gif_enc`]）。
    Gif,
}

/// 硬件编码策略。
///
/// `Auto` = 打开 `MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS`，**并在建 sink 失败时自动退回
/// 软件编码器**；`Off` = 始终用系统软件编码器。
///
/// 为什么要留 `Off`：老显卡的硬件编码器画质往往不如系统软件编码器（wcap 的 README
/// 也建议老 GPU 显式关掉硬件编码），而"自动"在驱动坏了的情况下会让人以为录屏坏了。
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Hardware {
    Auto,
    Off,
}

/// 一次录制的参数。
#[derive(Debug, Clone)]
pub struct RecOptions {
    pub kind: RecKind,
    /// 输出文件（`.mp4` 或 `.gif`）。
    pub path: std::path::PathBuf,
    pub area: RecordArea,
    /// 只录这一块（**虚拟桌面物理像素**；副屏在主屏左侧时 x 可为负）。
    ///
    /// `None` = 整块显示器（旧行为，MP4 走这条）。
    /// `Some` = 桌面复制抓到的帧**先裁到这一块**再缩放/编码 —— 于是"录哪一块"由选框
    /// 说了算，而不是只能录整屏。GIF 的选框录制走这条。
    ///
    /// ★ 顺序必须是**先裁后缩**：先缩再裁的话，裁剪坐标要按缩放比反算，舍入误差让边缘
    /// 差一两个像素，而且框外的缩放算力全白费。
    ///
    /// ★ 裁剪在**采集纹理**上完成（见 `Session::open`），所以下游的缩放 / 光标合成 /
    /// 封装器一行都不用改 —— 它们看到的"原生尺寸"就是裁完的尺寸。
    pub crop: Option<crate::core::geometry::ScreenRect>,
    pub fps: u32,
    /// 目标码率（kbps）。仅 MP4 用。
    ///
    /// ★ `None` = **自动**：按 `core::config::auto_bitrate_kbps()` 用**最终输出尺寸** ×
    /// 帧率算。不能在调用方算 —— 自动档关心的是"编码器实际要写多少像素"，而那只在
    /// 桌面复制建好、拿到 `ModeDesc` 并做完缩放之后才知道（见 `Session::open`）。
    pub bitrate_kbps: Option<u32>,
    /// 输出**长边**上限（像素）。`0` = 原始分辨率（只保证偶数边）。MP4 与 GIF 共用。
    pub max_long_edge: u32,
    /// 硬件编码策略。仅 MP4 用。
    pub hardware: Hardware,
    pub show_cursor: bool,
    /// 是否采集麦克风声音。GIF 忽略。
    pub capture_mic: bool,
    /// 是否采集系统声音（扬声器 / 桌面音频）。GIF 忽略。
    pub capture_speaker: bool,
    /// 麦克风降噪档位（`off`/`weak`/`medium`/`strong`），透传给 WASAPI 采集线程。
    /// 噪声门已在删除，强度合并进本字段。
    pub mic_denoise: String,
    /// 指定麦克风设备（友好名，空串=系统默认）。
    pub mic_device: String,
    /// 指定系统声音设备（友好名，空串=系统默认）。
    pub speaker_device: String,
    /// GIF 是否无限循环。MP4 忽略。
    pub gif_loop: bool,
    /// GIF 每帧四周加 1px/层实色边框的层数：`0`=无（出厂）、`1`=单层、`2`=双层。
    /// MP4 忽略。 用户口径：与截图共用「边框线」配置（`screenshot.border_mode`），
    /// 不给 GIF 另设开关；起录那一刻读入，录制中改配置不影响进行中的一段（与帧率同语义）。
    pub gif_border_ring: u32,
    /// GIF 边框**第一层**（紧贴画面）RGB 颜色。`gif_border_ring ≥ 1` 时使用；
    /// 调色板预热窗口会把它收进色表，不引起偏色。
    pub gif_border_inner: [u8; 3],
    /// GIF 边框**第二层**（外围）RGB 颜色。`gif_border_ring == 2` 时使用。
    pub gif_border_outer: [u8; 3],
}

/// 录制线程与 UI 之间的共享状态。
///
/// ★★ 热字段**全部是原子量，UI 读取永不加锁**。
///
/// 旧写法是 `Arc<Mutex<RecStats>>`：UI 每帧轮询 `frames()` / `out_size()` /
/// `elapsed_ms()` 都要和录制线程抢同一把锁。录制线程在锁内只写几个字段、MF 调用都在锁外，
/// 所以"楔死时锁不会被带走"是靠**纪律**维持的——只要哪天有人在锁内加一句会阻塞的调用，
/// "软件被录屏拖死"就会以最隐蔽的方式复活（平时测不出，只在特定时机触发，
/// 和 0930 那次"看不出规律"的失败是同一种形态）。
///
/// 现在：除 `error` 外的读取路径完全无锁；`error` 用独立的小锁且 `try_lock` 回退
/// （拿不到就当"暂无"），因为它是"取一次就走"的冷路径。
/// 于是"UI 永不被录制侧阻塞"从纪律变成**结构**。
struct RecShared {
    /// 时间基准（`started_ms` / `elapsed_ms` 的零点）。`Instant` 是 `Copy`，无需加锁。
    base: Instant,
    /// 采集侧已经取到的帧数（**不管有没有写进文件**）。
    frames: AtomicU64,
    /// 编码侧真的写进文件的帧数（≤ `frames`，差就是被有界队列丢掉的）。
    written: AtomicU64,
    /// 因为编码队列满而丢掉的帧数。
    dropped: AtomicU64,
    /// 编码线程在收尾时限内没退出（楔住）。见 [`Self::wedged`] 的说明。
    wedge: AtomicBool,
    out_w: AtomicU32,
    out_h: AtomicU32,
    /// -1 = 还没走到建 sink；0 = 未启用硬件；1 = 已启用。
    hardware: AtomicI8,
    /// 正式开录的时刻（相对 `base` 的毫秒）。`u64::MAX` = 还没开始。
    started_ms: AtomicU64,
    /// 致命错误（置上后录制已结束）。冷路径，独占一把小锁。
    error: Mutex<Option<String>>,
}

impl RecShared {
    fn new() -> Self {
        Self {
            base: Instant::now(),
            frames: AtomicU64::new(0),
            written: AtomicU64::new(0),
            dropped: AtomicU64::new(0),
            wedge: AtomicBool::new(false),
            out_w: AtomicU32::new(0),
            out_h: AtomicU32::new(0),
            hardware: AtomicI8::new(-1),
            started_ms: AtomicU64::new(u64::MAX),
            error: Mutex::new(None),
        }
    }
    fn set_frames(&self, n: u64) {
        self.frames.store(n, Ordering::Relaxed);
    }
    fn frames(&self) -> u64 {
        self.frames.load(Ordering::Relaxed)
    }
    /// 编码侧写完一帧就 +1（采集/编码解耦后，`frames` 与它不再相等）。
    fn add_written(&self, n: u64) {
        self.written.fetch_add(n, Ordering::Relaxed);
    }
    fn written(&self) -> u64 {
        self.written.load(Ordering::Relaxed)
    }
    /// 队列满了、这一帧没送进编码器。
    fn add_dropped(&self, n: u64) {
        self.dropped.fetch_add(n, Ordering::Relaxed);
    }
    fn dropped(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }
    /// 编码线程在限时内没退出。
    ///
    /// ★ 为什么它不能只看"采集线程退没退"：解耦之后采集线程**自己不编码**，它把帧
    /// 交给编码线程就立刻返回；真正会楔在 `WriteSample`/`Finalize` 上的是**编码线程**。
    /// 若只看采集线程，楔住会被误报成"正常收尾"（产物此时根本没 `moov`）。
    fn set_wedged(&self) {
        self.wedge.store(true, Ordering::Relaxed);
    }
    fn wedged(&self) -> bool {
        self.wedge.load(Ordering::Relaxed)
    }
    fn set_out_size(&self, w: u32, h: u32) {
        self.out_w.store(w, Ordering::Relaxed);
        self.out_h.store(h, Ordering::Relaxed);
    }
    fn out_size(&self) -> (u32, u32) {
        (
            self.out_w.load(Ordering::Relaxed),
            self.out_h.load(Ordering::Relaxed),
        )
    }
    fn set_hardware(&self, used: bool) {
        self.hardware
            .store(if used { 1 } else { 0 }, Ordering::Relaxed);
    }
    /// MP4：本次是否允许了硬件编码（`None` = 还没走到建 sink）。
    fn hardware_allowed(&self) -> Option<bool> {
        match self.hardware.load(Ordering::Relaxed) {
            1 => Some(true),
            0 => Some(false),
            _ => None,
        }
    }
    fn mark_started(&self, at: Instant) {
        let ms = at.saturating_duration_since(self.base).as_millis() as u64;
        self.started_ms.store(ms, Ordering::Relaxed);
    }
    /// 已录制毫秒数（`0` = 还没正式开录）。
    fn elapsed_ms(&self) -> u64 {
        let s = self.started_ms.load(Ordering::Relaxed);
        if s == u64::MAX {
            return 0;
        }
        self.base.elapsed().as_millis() as u64 - s
    }
    fn set_error(&self, msg: String) {
        if let Ok(mut e) = self.error.lock() {
            *e = Some(msg);
        }
    }
    /// 取走一次错误（取过即无）。★ `try_lock`：拿不到就当"暂无"，绝不阻塞 UI。
    fn take_error(&self) -> Option<String> {
        self.error.try_lock().ok().and_then(|mut e| e.take())
    }
}

/// 一次录制的收尾结论。
///
/// ★★ 把"有没有产物"与"过程出没出错"**分开**。旧写法是一个 `Result<u64>`，两者只能二选一，
/// 实现里选了"文件非空就算成功"—— 于是 16:35 那次：录到第 8 秒崩
/// （`0x887A0005`），留下一个 3.5 MB、**没有 `moov` 盒**、任何播放器都打不开的 mp4，
/// 界面却照样弹"录制完成"。用户以为录到了，实际上什么都没录到。
///
/// 现在：产物可用就报 `bytes = Some(n)`，同时把 `error` 交出去，让界面能说清"这段是中断的"。
#[derive(Debug, Clone)]
pub struct FinishOutcome {
    /// 产物字节数；`None` = 没有产出（文件不存在或为空）。
    pub bytes: Option<u64>,
    /// 录制线程中途报的错；`None` = 全程无错。
    pub error: Option<String>,
    /// 录制线程在收尾时限内**没有退出**（楔住了）。
    ///
    /// ★ 它的后果不只是"这段没了"：楔住的线程仍占着桌面复制（**进程级单例**），
    /// 在它退出之前新的一段根本建不起来（`DuplicateOutput` 直接失败）。
    /// UI 必须据此如实告知"需重启软件才能继续录"，而不是让用户按下快捷键之后
    /// 得到一次莫名其妙的失败。（对应"软件绝不因录屏卡死"那条原则）。
    pub wedged: bool,
}

impl FinishOutcome {
    /// 完整录完：有产物且过程中一次错都没出。
    pub fn is_clean(&self) -> bool {
        self.bytes.is_some() && self.error.is_none() && !self.wedged
    }
}

/// 录制线程所处的阶段（看门狗停摆报告与用户提示用）。
///
/// 阶段名是**用户可见**的（停摆时提示「录制卡住（X）」），措辞要能让用户原样贴回来定位。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecStage {
    /// 还没进主循环（建会话 / 建 sink / 音频起播）。
    Startup,
    /// 桌面复制：等/取桌面帧 + 拷纹理 + `ReleaseFrame`。
    Acquire,
    /// 画面转换 BGRA→NV12。
    Convert,
    /// 写视频 `WriteSample`。
    Encode,
    /// 写音频。
    Audio,
    /// 收尾 `Finalize`。
    Finalize,
    /// 尾部路径 ①：停音频采集、等采集线程退出。
    AudioStop,
    /// 尾部路径 ②：补写音频尾部样本（之后进 Finalize）。
    Tail,
    /// 采集侧把当前画面**读回系统内存**（采集/编码解耦后过界的那一步）。
    Readback,
    /// 已结束（正常退出或出错返回后）。
    Done,
}

impl RecStage {
    /// 阶段 → 整数（阶段存在原子里程碑里，只能放整数）。
    pub(crate) fn to_u32(self) -> u32 {
        match self {
            Self::Startup => 0,
            Self::Acquire => 1,
            Self::Convert => 2,
            Self::Encode => 3,
            Self::Audio => 4,
            Self::Finalize => 5,
            Self::Done => 6,
            Self::AudioStop => 7,
            Self::Tail => 8,
            Self::Readback => 9,
        }
    }
    pub(crate) fn from_u32(v: u32) -> Self {
        match v {
            1 => Self::Acquire,
            2 => Self::Convert,
            3 => Self::Encode,
            4 => Self::Audio,
            5 => Self::Finalize,
            6 => Self::Done,
            7 => Self::AudioStop,
            8 => Self::Tail,
            9 => Self::Readback,
            _ => Self::Startup,
        }
    }
    /// 完整阶段名（日志用）。
    pub fn name(self) -> &'static str {
        match self {
            Self::Startup => "建会话/建 sink",
            Self::Acquire => "桌面采集 AcquireNextFrame",
            Self::Convert => "画面转换 BGRA→NV12",
            Self::Encode => "写视频 WriteSample",
            Self::Audio => "写音频",
            Self::Finalize => "收尾 Finalize",
            Self::AudioStop => "停音频采集",
            Self::Tail => "音频尾部写入",
            Self::Readback => "像素回读",
            Self::Done => "已结束",
        }
    }
    /// 短阶段名（浮字提示用，越短越好）。
    pub fn short(self) -> &'static str {
        match self {
            Self::Startup => "启动",
            Self::Acquire => "桌面采集",
            Self::Convert => "画面转换",
            Self::Encode => "写视频",
            Self::Audio => "写音频",
            Self::Finalize => "收尾",
            Self::AudioStop => "停采",
            Self::Tail => "音尾",
            Self::Readback => "回读",
            Self::Done => "已结束",
        }
    }
}

/// 录制心跳与阶段的原子里程碑（看门狗的数据源）。
///
/// `stamp_ms` = 「起点起第几毫秒」，录制线程**每帧**都会碰它；UI 侧用
/// `stall_ms()`（现在 − stamp）判断"多久没推进了"。
struct RecProgress {
    stage: std::sync::atomic::AtomicU32,
    stamp_ms: std::sync::atomic::AtomicU64,
    /// ★ **编码线程**的独立阶段（采集/编码解耦后必需）。
    ///
    /// 两条线程共用 `stage` 会互相覆盖：采集侧每 33ms 就 touch 一次，编码器楔在
    /// `WriteSample` 上时报出来的却是采集侧最后 touch 的那个阶段 —— 停摆提示会
    /// **指错地方**（实测 `encode` 楔住时报成「画面转换 BGRA→NV12」）。
    /// 编码侧单独记一份，谁卡了就读谁的。
    enc_stage: std::sync::atomic::AtomicU32,
    /// 线程起点：`stamp_ms` 与 `stall_ms` 的共同时间基准。
    base: Instant,
}

impl RecProgress {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            stage: std::sync::atomic::AtomicU32::new(RecStage::Startup.to_u32()),
            stamp_ms: std::sync::atomic::AtomicU64::new(0),
            enc_stage: std::sync::atomic::AtomicU32::new(RecStage::Startup.to_u32()),
            base: Instant::now(),
        })
    }
    /// 采集侧的里程碑。
    fn touch(&self, stage: RecStage) {
        self.stage
            .store(stage.to_u32(), std::sync::atomic::Ordering::Relaxed);
        self.stamp_ms.store(
            self.base.elapsed().as_millis() as u64,
            std::sync::atomic::Ordering::Relaxed,
        );
    }
    /// 编码侧的里程碑：**只写 `enc_stage`**，不碰采集侧那份（否则又互相覆盖）。
    fn touch_enc(&self, stage: RecStage) {
        self.enc_stage
            .store(stage.to_u32(), std::sync::atomic::Ordering::Relaxed);
    }
    fn read(&self) -> (RecStage, u64) {
        (
            RecStage::from_u32(self.stage.load(std::sync::atomic::Ordering::Relaxed)),
            self.stamp_ms.load(std::sync::atomic::Ordering::Relaxed),
        )
    }
    /// 编码侧当前阶段（停摆提示在"编码停摆"时读它，见 `runtime/frame.rs`）。
    fn read_enc(&self) -> RecStage {
        RecStage::from_u32(self.enc_stage.load(std::sync::atomic::Ordering::Relaxed))
    }
}

/// 单文件直写：产物路径就是录制时传入的路径。
pub fn product_path(final_path: &std::path::Path) -> std::path::PathBuf {
    final_path.to_path_buf()
}

/// 一个正在进行的录制。
///
/// 录制本体在进程内：MP4 为「采集线程 + 编码线程」，GIF 为单条采集线程。
/// 录制线程楔住后无法终止，桌面复制单例仍被占用 ⇒ 只能重启软件（`wedged` 如实上报）。
pub struct Recorder {
    stop: Arc<AtomicBool>,
    stats: Arc<RecShared>,
    progress: Arc<RecProgress>,
    join: Option<std::thread::JoinHandle<()>>,
    path: std::path::PathBuf,
    kind: RecKind,
}

impl Recorder {
    /// 起录制：一条进程内录制线程。
    pub fn start(opts: RecOptions) -> Result<Self> {
        let path = opts.path.clone();
        let kind = opts.kind;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let stop = Arc::new(AtomicBool::new(false));
        let stats = Arc::new(RecShared::new());
        let progress = RecProgress::new();
        let t_stop = stop.clone();
        let t_stats = stats.clone();
        let t_progress = progress.clone();
        let join = std::thread::Builder::new()
            .name("curseen-record".into())
            .spawn(move || record_thread(opts, t_stop, t_stats, t_progress))
            .map_err(|e| CurSeenError::Unsupported(leak(&format!("起录制线程失败: {e}"))))?;
        Ok(Self {
            stop,
            stats,
            progress,
            join: Some(join),
            path,
            kind,
        })
    }

    pub fn path(&self) -> &std::path::Path {
        &self.path
    }

    pub fn kind(&self) -> RecKind {
        self.kind
    }

    /// MP4：本次是否允许了硬件编码（`None` = 还没走到建 sink，或这是 GIF）。
    ///
    /// 「允许了」≠「每个变换都跑在 GPU 上」—— MF 的自动回退是"建 sink 失败就换软件编码器"，
    /// 建成功了 `true` 就意味着硬件变换被启用了。仅用于日志与事后核对。
    pub fn hardware_allowed(&self) -> Option<bool> {
        self.stats.hardware_allowed()
    }

    /// 采集侧已经取到的帧数（无锁）。
    pub fn frames(&self) -> u64 {
        self.stats.frames()
    }

    /// 编码侧真的写进文件的帧数（无锁）。
    ///
    /// ★ 采集/编码解耦之后它**不等于** [`Self::frames`]：差就是"取到了但没写进去"
    /// （被有界队列丢掉的，或者还在队列里）。判据要区分"采集卡了"和"编码卡了"
    /// 就必须看它 —— 见 `tests/probes/rec_wedge.rs`。
    pub fn written(&self) -> u64 {
        self.stats.written()
    }

    /// 因编码队列满而丢弃的帧数（无锁）。正常录制应为 0；它涨 = 编码跟不上采集。
    pub fn dropped(&self) -> u64 {
        self.stats.dropped()
    }

    /// **采集侧**当前阶段与已取帧数（看门狗停摆报告用）。
    pub fn progress(&self) -> (RecStage, u64) {
        let (stage, _) = self.progress.read();
        (stage, self.frames())
    }

    /// **编码侧**当前阶段（解耦后新增）。
    ///
    /// 两条线程共用一份阶段会互相覆盖 —— 采集侧每 33ms 就 touch 一次，于是编码器
    /// 楔在 `WriteSample` 上时报出来的却是采集侧那个阶段，停摆提示**指错地方**。
    /// 判据/提示在"编码停摆"时必须读这一份。
    pub fn enc_progress(&self) -> RecStage {
        self.progress.read_enc()
    }

    /// 距上次心跳推进了多少毫秒（录制线程每帧都会碰心跳，持续增长 = 楔住）。
    pub fn stall_ms(&self) -> u64 {
        let now = self.progress.base.elapsed().as_millis() as u64;
        let stamp = self
            .progress
            .stamp_ms
            .load(std::sync::atomic::Ordering::Relaxed);
        now.saturating_sub(stamp)
    }

    /// 已录制毫秒数（无锁）。
    pub fn elapsed_ms(&self) -> u64 {
        self.stats.elapsed_ms()
    }

    /// 实际输出尺寸（`0×0` = 还没建好，无锁）。
    pub fn out_size(&self) -> (u32, u32) {
        self.stats.out_size()
    }

    /// 取走一次错误信息（取过即无）。★ 不阻塞（`try_lock`）。
    pub fn take_error(&self) -> Option<String> {
        self.stats.take_error()
    }

    /// 请求停止。不阻塞（收尾由 [`Self::finish`] 等）。
    pub fn request_stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }

    /// 停止并等待线程收尾（写完 mp4 索引 / GIF 终结符）。
    pub fn finish(mut self) -> FinishOutcome {
        self.finalize_inner(15)
    }

    /// 后台收尾：UI 线程只发停止位，收尾在后台线程限时进行，
    /// `on_done` 在后台被调用一次（含超时弃子的结论）。
    ///
    /// # Why（为什么必须有它）
    /// 收尾可能被编码器（`WriteSample` / `Finalize`）卡住——即使有关流 + 限时 join
    /// 两道保险，"UI 线程同步等收尾"这件事本身就意味着最坏情况界面冻结 15 秒。
    /// `finish_detached` 把这 15 秒也挪到后台：快捷键立刻恢复，结论照常回 UI
    /// （`runtime::record` 的 `REC_FINISH_NOTICES` 槽位）。
    pub fn finish_detached(
        self,
        timeout: std::time::Duration,
        on_done: impl FnOnce(FinishOutcome) + Send + 'static,
    ) {
        let mut rec = self;
        rec.request_stop();
        // `join` 留在 rec 里：后台线程 finalize_inner 里限时等待；Drop 在收尾后发生
        // （彼时 join 已被取走，Drop 里的 join 成为纯停止位写入，绝不阻塞）。
        let spawned = std::thread::Builder::new()
            .name("curseen-rec-finish".into())
            .spawn(move || {
                let outcome = rec.finalize_inner((timeout.as_secs()).max(1));
                on_done(outcome);
            });
        if spawned.is_err() {
            // 起不出收尾线程（线程资源枯竭，极端情况）：self 已随被丢弃的闭包释放
            // （Drop 里的限时 join 在调用线程跑，最多 secs 秒）。录制线程本体在停止位
            // 之后**自己**完成尾部写入 + `Finalize`（都在 `record_thread` 内），
            // 产物不丢；只是没人等它、回调发不出去 —— 如实记日志。
            log::warn!("录制收尾线程起不来，产物将由录制线程自行落盘");
        }
    }

    /// 收尾本体：限时等录制结束 → 汇总产物与错误。
    ///
    /// ★ 限时等待：录制侧只要楔在 `WriteSample`/`Finalize`，无限期等待
    /// 就会把调用方一起拖死 —— 而"卡死"和"产物损坏"其实是同一条链（用户只能强杀，
    /// 强杀 = moov 没写 = 打不开）。所以到点必须放弃等待并**如实按中断上报**。
    ///
    /// ★★ 放弃等待后那条线程**还活着**（进程内线程杀不掉，桌面复制单例还被它占着）
    /// —— 这是进程内录制的已知代价（用户拍板接受），`wedged` 如实上报。
    fn finalize_inner(&mut self, secs: u64) -> FinishOutcome {
        self.request_stop();
        let exited = match self.join.take() {
            Some(j) => join_bounded(j, secs),
            None => true,
        };
        let wedged = if exited { self.stats.wedged() } else { true };
        let error = if !exited {
            // ★ 两条线程各报各的：收尾超时时**采集线程常常是在等编码线程**（它卡在
            // `EncHandle::finish` 的限时 join 上），只报采集阶段会指向"卡在采集"，
            // 而真正卡住的往往是编码器。
            let (stage, frames) = {
                let (s, _) = self.progress.read();
                (s, self.stats.frames())
            };
            let msg = format!(
                "收尾超时（>{secs}s 未退出，采集「{}」/ 编码「{}」，帧 {frames}）；产物可能缺索引",
                stage.name(),
                RecStage::from_u32(self.progress.read_enc().to_u32()).name()
            );
            log::warn!("录制{msg}");
            Some(msg)
        } else {
            // ★ 采集/编码解耦之后，"采集线程退出了"不再等于"收完了"：真正会楔在
            // `WriteSample`/`Finalize` 上的是**编码线程**（wedged 由 stats 报告）。
            self.stats.take_error()
        };
        let bytes = std::fs::metadata(&self.path)
            .ok()
            .map(|m| m.len())
            .filter(|n| *n > 0);
        if let (Some(msg), Some(_)) = (error.as_ref(), bytes) {
            // ★ "有产物 + 中途出错" = 断在中间。产物现在仍可播放（`SinkFinisher` 兜住了
            // `Finalize`），但**绝不能**再当"录完了"报给用户 —— 这条 warn 是事后核对的
            // 唯一线索，配合界面上的"录制中断"提示。
            log::warn!("录制中断（{msg}），已收尾产物：{}", self.path.display());
        }
        FinishOutcome {
            bytes,
            error,
            wedged,
        }
    }
}

/// 等一个线程退出，但**最多等 `secs` 秒**。
///
/// Rust 的 `JoinHandle` 没有带超时的 join：借一个看护线程代等，`recv_timeout`
/// 到点还没退出就放弃等待（看护线程留在后台继续收尸，录制线程的资源最终仍会被
/// 它释放；看护线程自身随录制线程退出而结束，不泄漏活线程）。
/// 返回 `true` = 正常退出；`false` = 超时放弃（已打 warn）。
fn join_bounded(join: std::thread::JoinHandle<()>, secs: u64) -> bool {
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    let watcher = std::thread::Builder::new()
        .name("rec-finish-watch".into())
        .spawn(move || {
            let _ = join.join();
            let _ = tx.send(());
        });
    match watcher {
        Ok(_) => match rx.recv_timeout(Duration::from_secs(secs)) {
            Ok(()) => true,
            Err(_) => {
                log::warn!("录制线程收尾超过 {secs}s，转后台继续（界面不再等待）");
                false
            }
        },
        // 看护线程建不出来不等于录制线程已退出。必须返回 false，避免上层把
        // 尚未 Finalize 的文件误报为 clean，或在编码器仍存活时开始下一段。
        Err(e) => {
            log::error!("无法创建录制收尾看护线程：{e}；按未完成处理");
            false
        }
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        self.request_stop();
        if let Some(j) = self.join.take() {
            // ★ 同 `finish`：Drop（常发生在应用退出路径）也不许被楔死的收尾拖死。
            join_bounded(j, 15);
        }
    }
}

/// 后台录制线程的全部内容。
///
/// MP4 才需要 Media Foundation；GIF 完全不需要，于是这里**不为 GIF 初始化 MF** ——
/// 少一个"MF 初始化失败就录不了 GIF"的无谓失败点。
fn record_thread(
    opts: RecOptions,
    stop: Arc<AtomicBool>,
    stats: Arc<RecShared>,
    progress: Arc<RecProgress>,
) {
    if opts.kind == RecKind::Gif {
        if let Err(e) = unsafe { run_gif(&opts, &stop, &stats) } {
            set_error(&stats, e);
        }
        return;
    }

    // ★ COM 仍在本线程初始化（DXGI/GDI 用得到）；★ MF 平台的 MFStartup/MFShutdown
    // 由编码线程的 `MfGuard` 持有：楔死路径上本线程限时收尾时，
    // 编码线程可能还在 MF 内部 —— 平台配对必须归**使用者**管。
    let mut com = false;
    unsafe {
        if CoInitializeEx(None, COINIT_MULTITHREADED).is_ok() {
            com = true;
        }
    }
    let outcome = unsafe { run_mp4(&opts, &stop, &stats, &progress) };
    if let Err(e) = outcome {
        set_error(&stats, e);
    }
    unsafe {
        if com {
            CoUninitialize();
        }
    }
}

fn set_error(stats: &RecShared, msg: String) {
    log::error!("录屏失败: {msg}");
    stats.set_error(msg);
}

/// 故障注入：走到指定阶段就**永久阻塞**（`CURSEEN_REC_WEDGE_AT`）。
///
/// ★ 与 `CURSEEN_REC_FAULT_AFTER`（注入"错误返回"）是一对：那条验证"出错也要能收尾成
/// 可播文件"，这条验证 **"楔住也不能拖死软件"** —— 定下的原则性要求
/// （软件绝不因录屏卡死）。判据在 `tests/probes/rec_wedge.rs`：
/// 收尾必须限时返回、结论必须带 `wedged`、UI 侧时间必须远小于"无限等待"。
///
/// `tick` 下限是 10：先正常录十来帧再楔，这样"楔之前是健康的"也有证据。
fn maybe_wedge(want: Option<&str>, stage: &str, tick: i64) {
    let Some(want) = want else { return };
    if tick < 10 || !want.eq_ignore_ascii_case(stage) {
        return;
    }
    log::warn!("故障注入：在「{stage}」阶段楔住（tick={tick}），不再退出");
    loop {
        std::thread::sleep(Duration::from_secs(3600));
    }
}

// ─── 拆分 ───
// capture 采集会话与编码队列、mp4 MF 通路、gif 通路、util 通用辅助（DXGI/光标/产物命名）。
// 对外 API（Recorder/product_path/…）留本文件；子模块项经 `pub(super)` + 下方重导出保持
// `recorder::xxx` 引用路径不变。测试留在本文件（`use super::*` 口径不变）。
// Session 结构体：mp4/gif 子模块直接访问字段，按可见性规矩定义在父模块。
/// 一次采集会话：D3D 设备 + 桌面复制 + 采集纹理 + 光标合成。
///
/// `pump` 之后 `acq` 里**永远是"当前画面"**：首帧由 GDI 兜底铺进去，之后每来一帧 DXGI
/// 的就盖上去，一直没变化就一直重复它 —— 这正是"只录变化"想要的效果。
struct Session {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    output1: IDXGIOutput1,
    dupl: IDXGIOutputDuplication,
    /// 采集纹理：**原生分辨率** BGRA，带 `GDI_COMPATIBLE`（光标要用 GDI 画上去）。
    acq: ID3D11Texture2D,
    /// 原生尺寸（采集纹理尺寸）。**裁了就是裁完的尺寸**（见 `RecOptions::crop`）。
    src_w: u32,
    src_h: u32,
    /// 裁剪偏移（相对这块显示器左上角的物理像素）。`None` = 整块显示器。
    crop: Option<(u32, u32)>,
    /// 输出尺寸（缩放后；等于原生尺寸时就是没缩）。
    out_w: u32,
    out_h: u32,
    /// 该输出在虚拟桌面里的左上角（画光标要减掉它）。
    origin: POINT,
    show_cursor: bool,
    /// **无光标底图**：fresh 帧时从 `acq` 拷来（桌面复制给的是不含光标的干净画面），
    /// 面板合成（同为 GDI 通道）也画在这张上。
    clean: ID3D11Texture2D,
    /// **合成目标**：每帧从 `clean` 拷来 + GDI 画光标，回读读它。
    ///
    /// ★ 实锤：以前 GDI 直接画在 `acq`（桌面复制的活跃纹理）上，
    /// 桌面持续更新时约 1/3 的帧光标凭空消失（产物 I-beam 闪烁 93/272 帧，
    /// 实屏正常）。根因就是 GDI 写入与复制纹理的 GPU 生命周期竞争——
    /// 解耦后 GDI 只碰我们自己的 `work`，与复制彻底无关。
    work: ID3D11Texture2D,
    /// 诊断：上一次 `pump` 里 `AcquireNextFrame` 的耗时（微秒）。
    t_acquire_us: u64,
    /// 诊断：上一次 `pump` 里 `CopyResource` 的耗时（微秒）。
    t_copy_us: u64,
    /// 诊断：上一次 `pump` 里 GDI 光标合成的耗时（微秒）。
    t_cursor_us: u64,
    // ★ 本会话**不碰 Media Foundation**（采集/编码解耦后）：桌面复制、
    // 光标合成、回读都在这台设备上，而 MF（转换器 / SinkWriter）在**另一台独立
    // D3D 设备**上的编码线程里跑（见 `run_mp4`）。两边只以系统内存字节过界 ——
    // 绝不共享 `ID3D11DeviceContext`（单线程语义，实测第 1259s 互等死锁）。
}

mod capture;
mod gif;
mod mp4;
mod util;

// 父模块（含留在本文件的单测）按 glob 看见子模块项；未用不告警。
#[cfg(test)]
use capture::*;
// util.rs 里这四个原 `pub` 函数经重导出维持 `recorder::xxx` 公开路径。
use gif::*;
use mp4::*;
use util::*;
pub use util::{default_file_name, gif_file_name, hardware_encoder_name, shot_file_name};
// ─────────────────────── 门禁 ───────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    /// 分辨率档 → 输出尺寸，是**纯函数**，可以在没有 GPU 的机器上钉住。
    #[test]
    fn resolution_tier_maps_to_expected_output_size() {
        // 0 = 原始（只取偶）
        assert_eq!(output_size(1920, 1080, 0), (1920, 1080));
        assert_eq!(output_size(1921, 1081, 0), (1920, 1080));
        // 1080p 档：4K 屏降一半
        assert_eq!(output_size(3840, 2160, 1920), (1920, 1080));
        // 720p 档
        assert_eq!(output_size(1920, 1080, 1280), (1280, 720));
        // 已经比档位小 → 不上采样
        assert_eq!(output_size(1280, 720, 1920), (1280, 720));
    }

    /// 重建退避的三段带映射：断言必须带量（25/100/500ms 与各段边界）。
    #[test]
    fn dup_retry_sleep_follows_three_bands() {
        let ms = |a: u32| dup_retry_sleep(a).as_millis() as u32;
        // 快试带：attempt 0..10 → 25ms
        assert_eq!(ms(0), 25);
        assert_eq!(ms(9), 25);
        // 过渡带：attempt 10..30 → 100ms
        assert_eq!(ms(10), 100);
        assert_eq!(ms(29), 100);
        // 慢等带：attempt 30..40 → 500ms
        assert_eq!(ms(30), 500);
        assert_eq!(ms(39), 500);
        // 越界（不会发生，但函数必须单调不炸）→ 收敛到最后一段
        assert_eq!(ms(40), 500);
        assert_eq!(ms(400), 500);
        // 总窗口 = 25×10 + 100×20 + 500×10 = 7250ms
        let total: u64 = (0..40u32)
            .map(|a| dup_retry_sleep(a).as_millis() as u64)
            .sum();
        assert_eq!(total, 7250);
    }

    /// 光标落笔原点 = 热点屏幕坐标 − 输出原点 − hotspot。
    /// `DrawIconEx` 收左上角而不是热点；这条钉住换算本身。
    #[test]
    fn cursor_draw_origin_subtracts_hotspot() {
        // 箭头（hotspot (0,0)）：落笔 = 热点位置本身。
        assert_eq!(
            super::util::cursor_draw_origin((500, 300), (100, 50), (0, 0)),
            (400, 250)
        );
        // I-beam（hotspot (4,8)）：左上角在热点左上方。
        assert_eq!(
            super::util::cursor_draw_origin((500, 300), (100, 50), (4, 8)),
            (396, 242)
        );
        // 副屏（origin 为负，如主屏左侧的 2560 宽屏 origin=-2560）：照样成立。
        assert_eq!(
            super::util::cursor_draw_origin((-2000, 100), (-2560, 0), (7, 1)),
            (553, 99)
        );
    }
}
