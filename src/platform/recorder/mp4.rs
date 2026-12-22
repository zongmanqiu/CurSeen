//! MP4 录制通路：采集主循环 + 编码线程（MF SinkWriter / VideoProcessorMFT），
//! 两者之间只有一条有界帧队列，满了丢帧而不阻塞采集。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use windows::core::{IUnknown, Interface};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL_10_0, D3D_FEATURE_LEVEL_10_1,
    D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_11_1,
};
use windows::Win32::Graphics::Dxgi::Common::*;

// 兄弟子模块同属 recorder 命名空间，glob 互引（未用不告警）。
use super::util::*;
use super::*;

// ─────────────────────────── MP4 通路 ───────────────────────────

/// 采集线程交给编码线程的一批数据。
///
/// ★ 只装**系统内存字节**：编码线程用的是另一台 D3D 设备，GPU 纹理跨不过去（见
/// [`EncConfig`] 上的解耦说明）。这是"解耦"的唯一过界形式。
pub(super) enum EncMsg {
    /// 一帧 **BGRA**（原生尺寸，紧密排布；缩放留给编码侧的转换器）。
    Frame { ts: i64, dur: i64, bgra: Vec<u8> },
    /// 一批 PCM（48kHz 立体声 i16）。
    Audio { ts: i64, pcm: Vec<i16> },
}

/// 有界队列的容量（消息条数）。
///
/// ★ 它同时就是**允许积压的上限**：满了就丢帧（有界队列 + 丢帧的标准形状）。
/// 1080p 一帧 BGRA 约 8MB ⇒ 峰值约 48MB，与"录屏时内存别失控"相容；
/// 调大只是把"编码慢"从"丢帧"换成"延迟越来越高"，并不让编码变快。
///
/// ★ 视频帧与音频批共用这一条 FIFO：队列满时丢视频帧，音频在采集侧攒批重发，
/// 尾部音频自然排在最后。
pub(super) const ENC_QUEUE_CAP: usize = 6;

/// 采集侧最多等编码线程收尾多少秒（超过就如实报"楔住"，绝无限等待）。
pub(super) const ENC_FINISH_SECS: u64 = 12;

/// 编码线程轮询通道的间隔。
///
/// ★ 不能一直阻塞在 `recv()` 上：采集线程**卡死**（楔在 `AcquireNextFrame`）时它既
/// 不会关通道、也不会再送帧 —— 阻塞等的话编码线程会陪着一起等下去，而 `moov`
/// 只有 `Finalize` 才写 ⇒ 卡死 = 内容全丢。轮询让编码线程有机会**自己收尾**。
pub(super) const ENC_POLL: Duration = Duration::from_millis(500);

/// 停止位已置、且这么久没收到新帧 ⇒ 认定采集侧不动了，编码侧自行 `Finalize`。
///
/// ★ 太短会在"采集侧只是慢"的时候误收尾（那会丢掉后面的帧）；1.5s 相当于 45 帧
/// 的静默，正常录制绝无可能。
pub(super) const ENC_IDLE_GRACE: Duration = Duration::from_millis(1500);

/// 建编码侧（转换器 + SinkWriter）需要的参数：都是 `Copy`/自有数据，好整体搬进线程。
pub(super) struct EncConfig {
    path: std::path::PathBuf,
    fps: u32,
    bitrate_kbps: Option<u32>,
    /// 送入转换器的**原生**尺寸（采集侧回读的就是这个尺寸）。
    src_w: u32,
    src_h: u32,
    /// 编码器的输出尺寸（缩放后的结论）。
    out_w: u32,
    out_h: u32,
    has_audio: bool,
    hardware: Hardware,
    /// UI 侧的停止位：编码线程据此判断"采集侧是不是该停了 / 卡了"。
    stop: Arc<AtomicBool>,
    /// 故障注入（见 `maybe_wedge`）。
    wedge_at: Option<String>,
}

/// 编码线程的句柄。**任何退出路径（含 `?` 提前返回）都会限时收尾**。
///
/// # Why（为什么它必须是个类型）
/// 采集线程与编码线程分离之后，"录完了"不等于"文件写完了"：`moov` 是编码线程
/// `Finalize` 才写的。若采集线程出错直接返回、不等编码线程，进程可能在 `moov`
/// 落盘之前就退出，产物又变成"有几 MB、放不了"的幌子 —— 那次事故的
/// 同款形态。所以收尾挂在 `Drop` 上：出错路径也跑，且**限时**（见
/// [`join_bounded`]），楔住时置 `wedged` 而不是把调用方拖死。
pub(super) struct EncHandle {
    tx: Option<std::sync::mpsc::SyncSender<EncMsg>>,
    join: Option<std::thread::JoinHandle<()>>,
    /// 编码线程的结论（它自己写，采集侧读）。
    result: Arc<Mutex<Option<std::result::Result<(), String>>>>,
    stats: Arc<RecShared>,
    progress: Arc<RecProgress>,
}

impl EncHandle {
    /// 投一条消息。**队列满就退还**（`EncGone::Full` 里带着原消息），绝不阻塞采集节奏。
    pub(super) fn send(&self, msg: EncMsg) -> std::result::Result<(), EncGone> {
        let Some(tx) = self.tx.as_ref() else {
            return Err(EncGone::Closed);
        };
        tx.try_send(msg).map_err(|e| match e {
            std::sync::mpsc::TrySendError::Full(m) => EncGone::Full(m),
            std::sync::mpsc::TrySendError::Disconnected(_) => EncGone::Closed,
        })
    }
    /// 关通道并限时等编码线程收尾。返回编码侧的结论。
    pub(super) fn finish(mut self) -> std::result::Result<(), String> {
        // 先关通道：`rx` 上的 `for` 循环才会结束，编码线程才会 `Finalize`。
        self.tx = None;
        let Some(join) = self.join.take() else {
            return Ok(());
        };
        if !join_bounded(join, ENC_FINISH_SECS) {
            // ★ 读**编码侧**那份阶段：共用一份的话这里会报出采集侧最后 touch 的
            // 阶段（`Readback`），指不到真正卡住的 `WriteSample` / `Finalize`。
            let stage = self.progress.read_enc();
            self.stats.set_wedged();
            return Err(format!(
                "编码线程收尾超时（>{ENC_FINISH_SECS}s 未退出，停在「{}」，已写入 {} 帧），产物可能缺索引",
                stage.name(),
                self.stats.written()
            ));
        }
        match self.result.lock().ok().and_then(|mut g| g.take()) {
            Some(Ok(())) => Ok(()),
            Some(Err(e)) => Err(e),
            None => Err("编码线程提前退出，未给出结论（详见日志）".to_string()),
        }
    }
}

impl Drop for EncHandle {
    fn drop(&mut self) {
        // ★ `finish()` 走过之后 `join` 已是 `None`，这里什么也不做；
        // 只在**提前返回**的路径上兜底（照样限时，绝不无限等）。
        self.tx = None;
        if let Some(j) = self.join.take() {
            if !join_bounded(j, ENC_FINISH_SECS) {
                self.stats.set_wedged();
                log::warn!("编码线程收尾超过 {ENC_FINISH_SECS}s（提前返回路径），产物可能缺索引");
            }
        }
    }
}

/// 编码队列的两种"没送进去"。
pub(super) enum EncGone {
    /// 队列满：**原消息退还**（帧可以直接丢，音频必须攒着重发）。
    Full(EncMsg),
    /// 编码线程已经不在了（出错退出 / panic）：采集侧该收摊了。
    Closed,
}

/// 录制主循环（MP4）。任何一步失败都返回错误串，交给 `record_thread` 收尾。
///
/// # ★ 采集 / 编码解耦（A 方案）
/// 采集（DXGI 桌面复制 + 光标 + 回读）留在**本线程**；MF（BGRA→NV12 转换器 + SinkWriter）
/// 整体搬到**编码线程**、并配**另一台 D3D 设备**。两边只以系统内存字节过界。
/// · `ID3D11DeviceContext` 是单线程语义：采集与 MF 共用一台设备会在驱动里互等，
/// 实测第 1259s 必楔一次，楔住后桌面复制（进程级单例）被占死。
/// · 跨设备共享纹理走不通（共享句柄解决"跨设备拷贝"，不解决"MF 能读"）。
/// · 编码慢/楔住时，采集侧继续按节奏取帧、越界就丢 —— 卡顿降级为"掉几帧"，
/// 而不是"整条链一起停"。专业录播软件同款形状（有界环形缓冲 +
/// 拿不到槽立即丢 + 写盘独立线程）。
pub(super) unsafe fn run_mp4(
    opts: &RecOptions,
    stop: &Arc<AtomicBool>,
    stats: &Arc<RecShared>,
    progress: &Arc<RecProgress>,
) -> std::result::Result<(), String> {
    // ── 0. 帧率只 clamp **一次**──
    // 旧代码节拍用 `opts.fps.clamp(5,60)`，但 `EncConfig.fps` 存的是未夹的原始值，
    // 它一路喂给 SinkWriter 的 MF_MT_FRAME_RATE 与自动码率 —— 配置手改成 240 时
    // 产物声明 240fps 而实际只有 60fps 的内容，时长/码率全错。现在入口处夹好，
    // 之后**所有**消费方（节拍 / EncConfig / 码率）都吃同一个数。
    let fps = opts.fps.clamp(5, 60);
    let opts = RecOptions {
        fps,
        ..opts.clone()
    };
    let mut sess = Session::open(&opts)?;
    let (out_w, out_h) = sess.out_size();
    stats.set_out_size(out_w, out_h);

    // ── 采集侧只留一张中转纹理：把当前画面读回系统内存过界给编码线程 ──
    let staging = create_staging_texture(&sess.device, sess.src_w, sess.src_h)?;

    // `CURSEEN_REC_WEDGE_AT=<阶段>` → 走到该阶段就**永久阻塞**，模拟 MF/驱动把录制
    // 线程楔死（真实现场无法按需复现）。与"注入错误返回"互补：那条验证"出错也要能
    // 收尾成可播文件"，这条验证**"楔住也不能拖死软件"**—— 定的原则性要求。
    // 判据见 `tests/probes/rec_wedge.rs`。不设这个变量时只在循环里多一次字符串比较。
    // ★ 采集侧认 `acquire`，编码侧认 `encode` / `finalize`（见 `encode_worker`）。
    let wedge_at: Option<String> = std::env::var("CURSEEN_REC_WEDGE_AT").ok();

    // ── 起编码线程（MF 全在它上面，独立 D3D 设备）──
    // 单 FIFO：帧与音频同一条队列，尾部音频天然排在最后。
    let (tx, rx) = std::sync::mpsc::sync_channel::<EncMsg>(ENC_QUEUE_CAP);
    let enc_result = Arc::new(Mutex::new(None::<std::result::Result<(), String>>));
    let cfg = EncConfig {
        path: opts.path.clone(),
        fps: opts.fps,
        bitrate_kbps: opts.bitrate_kbps,
        src_w: sess.src_w,
        src_h: sess.src_h,
        out_w,
        out_h,
        has_audio: opts.capture_mic || opts.capture_speaker,
        hardware: opts.hardware,
        stop: stop.clone(),
        wedge_at: wedge_at.clone(),
    };
    // ★ 线程要 `move` 走 `cfg`，而下面还要读它的尺寸/音频开关：先留一份标量。
    let has_audio = cfg.has_audio;
    let t_stats = stats.clone();
    let t_progress = progress.clone();
    let t_result = enc_result.clone();
    let enc_join = std::thread::Builder::new()
        .name("curseen-rec-encode".into())
        .spawn(move || {
            let r = unsafe { encode_worker(&cfg, &rx, &t_stats, &t_progress) };
            // ★ 结论要**既**进槽（给采集侧汇总）**又**进日志：采集侧在"编码线程已
            // 退出"这条路上拿不到它的话，现场就只剩一句没有原因的"中止"。
            if let Err(ref e) = r {
                log::error!("编码线程失败: {e}");
            }
            if let Ok(mut g) = t_result.lock() {
                *g = Some(r);
            }
        })
        .map_err(|e| format!("起编码线程失败: {e}"))?;
    let enc = EncHandle {
        tx: Some(tx),
        join: Some(enc_join),
        result: enc_result,
        stats: stats.clone(),
        progress: progress.clone(),
    };

    // ── 音频采集（WASAPI）──
    // 仍在采集线程：drain 很便宜，样本同样以字节过界（音频**不丢**，见主循环）。
    let audio_capture = if has_audio {
        crate::platform::audio_capture::AudioCapture::start(
            opts.capture_mic,
            opts.capture_speaker,
            &opts.mic_denoise,
            &opts.mic_device,
            &opts.speaker_device,
        )
    } else {
        None
    };

    // ── 主循环 ──
    // fps 已在入口 clamp 过，全链路只用这一个数。
    let fps = opts.fps;
    let frame_dur = Duration::from_nanos(1_000_000_000 / fps as u64);
    // 一份 100ns 为单位的帧时长（MF 的时间基准）：只有**首帧**用它，之后一律按
    // 真实间隔算，见下面 `dur` 的注释。
    let dur_100ns = (10_000_000i64 / fps as i64).max(1);
    // 处理一帧要多久的估计（毫秒）。`AcquireNextFrame` 的超时必须**预留**出这段时间：
    // 屏幕静止时它会占满整个超时才返回，若超时就等于帧长，处理再花掉 7ms，
    // 一帧就成了 40ms —— 实测 3 秒只录到 75 帧而不是 90，视频时长被压成 2.5 秒。
    let mut reserve_ms = 8.0f32;

    // ── 仅测试用的故障注入 ──
    // `CURSEEN_REC_FAULT_AFTER=N` → 第 N 帧之后故意报一次错，模拟"录到一半硬件抽风"
    // （真实现场是 `0x887A0005`，无法按需复现）。用来验证 **中途失败也要把 mp4 收尾成
    // 可播放文件** 这条保证，见 `tests/record_smoke.rs`。
    // 不设这个变量时零影响：只在循环外读一次，循环里只多一次 `Option<u64>` 比较。
    let fault_after: Option<u64> = std::env::var("CURSEEN_REC_FAULT_AFTER")
        .ok()
        .and_then(|v| v.parse().ok());
    // 空音频流兜底：loopback 在系统没放声音时**一个包都不产**，麦克风
    // 又没开 ⇒ 音频流整段 0 样本 ⇒ `Finalize` 撞一个 ~10 秒的内部等待（实测
    // 9.9~10.5s，且**只在"当时恰好没声音"时出现**——"保存时卡一下"的不确定性来源）。
    // 按视频时间轴把缺量补成 0 样本：流永不为空，静音本来就是 0，语义无损。
    // `CURSEEN_REC_NO_SILENCE=1` 仅诊断二分用（关掉填充复现旧行为）。
    let silence_fill_off = std::env::var("CURSEEN_REC_NO_SILENCE").is_ok();
    // 音频流时间线：下一批样本的起始时刻（100ns，会话内，与视频 ts 同基准）。
    // ★ **内容驱动**——每批写完就推进"这批的时长"。曾经用视频帧 ts 给每批打戳，
    // 但批里内容是"自上次 drain 攒到的任意长度"，与帧长对不齐 ⇒ 时间线频繁
    // 缺口/重叠，解码出来就是沙沙的电流声（参考音实测：连续单文件
    // 录制里 5s 标记间隔两次缩成 4.86s = 140ms 内容被吞）。
    let mut audio_ts_next: i64 = 0;
    // 攒着没发出去的音频（队列满时留到下一批，**音频绝不丢**：丢了就是时间线缺口，
    // 解码出来正是修掉的那片电流声）。
    let mut pending_pcm: Vec<i16> = Vec::new();
    // 编码线程是否已经不在了（出错退出 / panic）。置上后采集侧立刻收摊。
    let mut enc_gone = false;

    let mut tick = 0i64;
    let mut last_ts: Option<i64> = None;
    // 各阶段耗时（微秒，累计）。★ **不挂在 `CURSEEN_REC_TRACE` 后面**：提权副本由
    // `ShellExecuteW(runas)` 拉起，不一定继承环境变量 —— 实测把 trace 打开也拿不到
    // 一行输出，偏偏排查"帧率只有 5fps"这类问题时最需要它。每帧几次 `Instant::now()`
    // 的开销可忽略，所以默认就记，只保留"每 30 帧一条日志"的节流。
    let mut acc_acq = 0u128;
    let mut acc_copy = 0u128;
    let mut acc_cursor = 0u128;
    // `acc_conv`：采集侧这一步现在是**回读**（像素过界），不再是 BGRA→NV12 转换
    // （转换随 MF 一起搬到编码线程了）。
    let mut acc_conv = 0u128;
    let mut acc_audio = 0u128;
    let start = Instant::now();
    stats.mark_started(start);

    while !stop.load(Ordering::Relaxed) {
        let deadline = frame_deadline(start, frame_dur, tick);
        let remaining = deadline.saturating_duration_since(Instant::now());
        let reserve = Duration::from_secs_f32((reserve_ms / 1000.0).max(0.0));
        let timeout = remaining.saturating_sub(reserve).as_millis().min(500) as u32;
        progress.touch(RecStage::Acquire);
        maybe_wedge(wedge_at.as_deref(), "acquire", tick);
        sess.pump(timeout)?;
        acc_acq += sess.t_acquire_us as u128;
        acc_copy += sess.t_copy_us as u128;
        acc_cursor += sess.t_cursor_us as u128;

        // ★ 每 tick 恒写一帧：`acq` 里永远是「上一帧」。这样成片帧率 = 设定值、
        // 时长分毫不差，不再因「静态期跳过写帧」而掉帧（10 设 → 约 6）。
        let processed = Instant::now();

        // 采集纹理 → 转换器 → NV12 纹理 → SinkWriter
        //
        // ★ 时间戳取**挂钟**而不是 `帧序号 × 帧长`：编码一帧的实际耗时会抖动（鼠标
        // 光标合成、GPU 忙…），按序号算的话少录的帧会把视频"压紧"——实测 3 秒只
        // 录到 73 帧，视频就只剩 2.43 秒，放出来快了 23%。挂钟时间戳下，掉帧只是
        // 掉帧，时长仍然分毫不差。
        let ts = (Instant::now() - start).as_nanos() as i64 / 100;
        // 本帧的"显示时长" = 到下一帧之间的真实间隔，不是固定的 1/fps。
        // 固定值会让总时长 = 帧数 × 1/fps：掉帧时视频就被压紧（实测 3 秒录出 2.5 秒）。
        let dur = match last_ts {
            Some(prev) => (ts - prev).max(1),
            None => dur_100ns,
        };
        progress.touch(RecStage::Readback);
        let t_conv = Instant::now();
        // 把当前画面读回系统内存 —— 这是采集侧与编码侧之间**唯一**的过界形式。
        let bgra = readback_bgra(
            &sess.context,
            &staging,
            sess.read_tex(),
            sess.src_w,
            sess.src_h,
        )?;
        acc_conv += t_conv.elapsed().as_micros();
        match enc.send(EncMsg::Frame { ts, dur, bgra }) {
            Ok(()) => last_ts = Some(ts),
            Err(EncGone::Full(_)) => {
                // ★ 编码跟不上就丢这一帧，采集侧继续按节奏跑。只有成功入队才推进
                // last_ts：下一成功帧的 dur 会覆盖整个空洞，让上一帧延续，而不是在
                // PTS 时间线里留下一段没有样本覆盖的区间。
                stats.add_dropped(1);
            }
            Err(EncGone::Closed) => {
                enc_gone = true;
                break;
            }
        }

        // ── 音频：drain 出 PCM 后过界给编码线程（**绝不丢**）──
        // 丢一帧画面只是掉帧；丢一段音频就是时间线上的空洞，解码出来正是
        // 修掉的那片电流声。所以发不出去就攒到下一批一起发。
        if let Some(ref ac) = audio_capture {
            progress.touch(RecStage::Audio);
            let t_aud = Instant::now();
            let new_pcm = take_audio_batch(ac, ts, &mut audio_ts_next, silence_fill_off);
            append_audio_pending(&mut pending_pcm, new_pcm, &mut audio_ts_next);
            if !pending_pcm.is_empty() {
                let n = pending_pcm.len();
                let ts = audio_ts_next;
                let pcm = std::mem::take(&mut pending_pcm);
                match enc.send(EncMsg::Audio { ts, pcm }) {
                    Ok(()) => audio_ts_next += n as i64 * 10_000_000 / 96_000,
                    Err(EncGone::Full(EncMsg::Audio { pcm: back, .. })) => {
                        // 攒着：下一批连同新样本一起发（`ts` 仍是这批的起点）。
                        pending_pcm = back;
                    }
                    _ => {
                        enc_gone = true;
                        break;
                    }
                }
            }
            acc_audio += t_aud.elapsed().as_micros();
        }

        tick += 1;
        // 故障注入：模拟"录到一半硬件抽风"，验证 `SinkFinisher` 的收尾保证。
        if fault_after == Some(tick as u64) {
            return Err("测试注入的中断（CURSEEN_REC_FAULT_AFTER）".to_string());
        }
        stats.set_frames(tick as u64);
        if tick % 30 == 0 {
            let n = tick as f64;
            let avg = |x: u128| x as f64 / n / 1000.0;
            // ★ 采集侧的"编码"耗时已经不存在了（MF 在编码线程）；换成**队列丢弃
            // 帧数** —— 这才是解耦之后"编码跟不跟得上"的唯一现场指标。
            log::info!(
                "rec trace: tick={tick} 实到 {:.1}fps | 每帧 ms：采集 {:.2} 拷贝 {:.2} 光标 {:.2} 回读 {:.2} 音频 {:.2} | 已写 {} 丢 {}",
                n / start.elapsed().as_secs_f64(),
                avg(acc_acq),
                avg(acc_copy),
                avg(acc_cursor),
                avg(acc_conv),
                avg(acc_audio),
                stats.written(),
                stats.dropped(),
            );
        }
        // 用本帧实际耗时更新"预留"估计（EMA + 1ms 余量），下一帧的超时据此缩短。
        reserve_ms = reserve_ms * 0.8 + (processed.elapsed().as_secs_f32() * 1000.0) * 0.2 + 1.0;

        // ★ 截止时刻由「起点 + 帧序号 × 帧长」算，不用累加：`AcquireNextFrame` 与
        // 编码本身都要花时间，累加会把这点开销一帧一帧攒成可见的掉帧（实测 3 秒
        // 只录到 76 帧而不是 90）。绝对时刻天然吸收抖动；落后太多时（系统卡过一下）
        // `sleep_until` 立即返回，不会去追补几百帧。
        sleep_until(frame_deadline(start, frame_dur, tick));
    }

    // 停止音频采集，等待线程退出；最后一批样本同样过界给编码线程。
    if let Some(mut ac) = audio_capture {
        progress.touch(RecStage::AudioStop);
        // ★ 有界等采集线程真退出（BUG-8）：固定 sleep 50ms 不可靠——线程
        // 最慢还要等一个 100ms 的 WASAPI 事件周期，sleep 不够就会漏掉末尾缓冲。
        // 但不能无限 join：设备驱动/COM 卡住时会把整段录制的 Finalize 一并拖死。
        if !ac.wait_stopped(Duration::from_secs(2)) {
            log::warn!("音频采集线程 2s 内未退出，分离并继续录制收尾（末尾音频可能不完整）");
        }
        progress.touch(RecStage::Tail);
        let ts = (Instant::now() - start).as_nanos() as i64 / 100;
        let new_pcm = take_audio_batch(&ac, ts, &mut audio_ts_next, silence_fill_off);
        append_audio_pending(&mut pending_pcm, new_pcm, &mut audio_ts_next);
    }
    // ★ 尾部音频要**重试**着发出去：此刻编码线程还在消化队列里的剩帧，一次
    // `try_send` 几乎必然撞 `Full`；只试一次的话最后几百毫秒的声音就没了。
    // 重试上限 20 × 20ms = 400ms，超过就放弃（收尾不能被它拖住）。
    if !enc_gone && !pending_pcm.is_empty() {
        for _ in 0..20 {
            let pcm = std::mem::take(&mut pending_pcm);
            match enc.send(EncMsg::Audio {
                ts: audio_ts_next,
                pcm,
            }) {
                Ok(()) => break,
                Err(EncGone::Full(EncMsg::Audio { pcm: back, .. })) => pending_pcm = back,
                _ => break,
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        if !pending_pcm.is_empty() {
            log::warn!(
                "最后 {} 个音频样本没送进编码队列（收尾超时放弃），末尾约 {:.0}ms 无声",
                pending_pcm.len(),
                pending_pcm.len() as f64 / 96.0
            );
        }
    }

    // 采集侧从这里起就是"等编码收尾"：阶段如实切到 `Finalize`，否则停摆提示会停在
    // 最后一次采集动作（`Readback`）上，看着像"卡在采集"，其实卡的是编码器。
    progress.touch(RecStage::Finalize);
    if enc_gone {
        // ★ 编码线程先没的：把**它**的原因带出去（"编码线程已退出"本身没信息量）。
        let why = enc
            .result
            .lock()
            .ok()
            .and_then(|mut g| g.take())
            .and_then(|r| r.err());
        return Err(
            why.unwrap_or_else(|| "编码线程已退出（未给出原因，可能被 panic 带走）".to_string())
        );
    }
    // ★ 从这里起"录完了"≠"文件写完了"：`moov` 是编码线程 `Finalize` 才写的。
    // `finish()` 关通道 → 限时等编码线程收尾 → 带回它的结论（楔住就如实标）。
    enc.finish()
}

/// 编码线程：BGRA→NV12 转换 + H264/AAC 写入 MP4 + `Finalize`。
///
/// ★ 跑在**自己的 D3D 设备**上（见 [`run_mp4`] 的解耦说明）：与采集侧**零共享**
/// `ID3D11DeviceContext`。于是所有会楔住的 MF 调用（`ProcessInput` /
/// `ProcessOutput` / `WriteSample` / `Finalize`）都只发生在这条线程上 ——
/// "编码器卡住"最多卡住这一条线程：采集侧照常按节奏取帧（队列满了就丢帧），
/// UI 侧由 [`join_bounded`] 限时兜住（见 [`EncHandle::finish`]）。
///
/// ★ 通道关闭（`rx` 无消息且发送端已 drop）即代表"该收摊了"：排空缓冲里的剩帧，
/// 然后 `Finalize` 写 `moov`。
pub(super) unsafe fn encode_worker(
    cfg: &EncConfig,
    rx: &std::sync::mpsc::Receiver<EncMsg>,
    stats: &Arc<RecShared>,
    progress: &Arc<RecProgress>,
) -> std::result::Result<(), String> {
    // COM 是**按线程**初始化的：编码线程要自己进 MTA（MF 与 CoCreateInstance 都要）。
    // ★ 守卫必须第一个声明（最后析构，见 ComGuard 注释）：所有 ? 早退与正常收尾
    // 都会自动配对 CoUninitialize，且在下面所有 COM 对象 Release 之后才卸载。
    let _com_guard = ComGuard(CoInitializeEx(None, COINIT_MULTITHREADED).is_ok());
    // ★ MF 平台配对也挂在本线程（析构顺序在 _com_guard 之前 → MFShutdown
    // 先于 CoUninitialize，且绝不在别的线程还用 MF 时被关掉）。
    let _mf_guard = MfGuard(MFStartup(MF_VERSION, MFSTARTUP_LITE).is_ok());

    // ── 本线程自己的 D3D 设备 + 设备管理器 ──
    let (device, context, mgr) =
        create_d3d_and_mgr().map_err(|e| format!("建编码侧 D3D 设备失败: {e}"))?;
    // ── 输入纹理（原生尺寸 BGRA）──
    // ★★ 采集侧过界来的是**字节**，而 XVP 配了 D3D 设备之后**只吃 DXGI 样本**
    // （实测：`Input Sample has no DXGI buffer (passing a software sample to an XVP
    // configured for hardware is unsupported) 0x80004002`）。所以字节要在**编码侧
    // 这台设备**上重新长成纹理，再包成 DXGI 样本送进去 —— 转换器的配置（输入
    // DXGI BGRA、输出 NV12）与改动前**完全一致**，只有纹理的归属设备换了。
    let in_tex = create_texture(
        &device,
        cfg.src_w,
        cfg.src_h,
        DXGI_FORMAT_B8G8R8A8_UNORM,
        (D3D11_BIND_SHADER_RESOURCE | D3D11_BIND_RENDER_TARGET).0 as u32,
        0,
    )?;
    // ── NV12 纹理（输出尺寸）：MFT 不自带输出样本时用它（见下面 `mft_provides_out`）──
    let nv12 = create_texture(
        &device,
        cfg.out_w,
        cfg.out_h,
        DXGI_FORMAT_NV12,
        (D3D11_BIND_SHADER_RESOURCE | D3D11_BIND_RENDER_TARGET).0 as u32,
        0,
    )?;

    // ── BGRA → NV12 转换器（系统自带的 Video Processor MFT，走 GPU，顺带缩放）──
    // 输入用**原生尺寸**、输出用**目标尺寸** → 缩放就在这一步免费完成。
    let converter: IMFTransform =
        CoCreateInstance(&CLSID_VideoProcessorMFT, None, CLSCTX_INPROC_SERVER)
            .map_err(|e| format!("创建 VideoProcessorMFT 失败: {e}"))?;
    set_video_type(
        &converter,
        true,
        MFVideoFormat_ARGB32,
        cfg.src_w,
        cfg.src_h,
        cfg.src_w * 4,
    )
    .map_err(|e| format!("设置转换器输入类型失败: {e}"))?;
    set_video_type(
        &converter,
        false,
        MFVideoFormat_NV12,
        cfg.out_w,
        cfg.out_h,
        cfg.out_w,
    )
    .map_err(|e| format!("设置转换器输出类型失败: {e}"))?;
    // ★★ 把**编码侧自己的** D3D 设备交给转换器（不交就会退回 CPU 转换 ~10ms/帧，
    // 并偶发 `0x887A0005` 中止录制）。位置：必须在媒体类型设好之后。
    converter
        .ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, mgr.as_raw() as usize)
        .map_err(|e| format!("给转换器设置 D3D 设备失败: {e}"))?;
    converter
        .ProcessMessage(MFT_MESSAGE_COMMAND_FLUSH, 0)
        .map_err(|e| format!("转换器 Flush 失败: {e}"))?;

    // ★★★ 设了设备管理器之后 `MFT_OUTPUT_STREAM_PROVIDES_SAMPLES` 会置上（实测 flags
    // 0x0 → 0x100），此时**输出样本必须由 MFT 自己分配**：继续自己塞一个样本会恒得
    // `Output Sample is Invalid (0x80070057)`。这里查一次，主循环按结论分支。
    // 矩阵对照见 `tests/probes/mft_probe.rs`。
    let mft_provides_out = converter
        .GetOutputStreamInfo(0)
        .map(|i| i.dwFlags & MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 as u32 != 0)
        .unwrap_or(false);

    // ── SinkWriter（H264 + AAC → MP4）──
    let bitrate_kbps = cfg
        .bitrate_kbps
        .unwrap_or_else(|| crate::core::config::auto_bitrate_kbps(cfg.out_w, cfg.out_h, cfg.fps));
    let (sink, used_hw, astream) = create_sink_writer(
        &cfg.path,
        cfg.fps,
        bitrate_kbps,
        cfg.out_w,
        cfg.out_h,
        cfg.has_audio,
        cfg.hardware,
        &mgr,
    )?;
    stats.set_hardware(used_hw);
    // ★★ 从这个点起，无论后面哪一步 `?` 提前返回，mp4 都会被补上 `moov` 盒。
    let mut finisher = SinkFinisher(Some(sink.clone()));
    log::info!(
        "MP4 编码器：{}（策略 {}，{}×{} @{}fps，码率 {}）",
        if used_hw {
            "已启用硬件编码"
        } else {
            "软件编码"
        },
        match cfg.hardware {
            Hardware::Auto => "自动",
            Hardware::Off => "关闭",
        },
        cfg.out_w,
        cfg.out_h,
        cfg.fps,
        match cfg.bitrate_kbps {
            Some(k) => format!("{k} kbps（固定）"),
            None => format!("{bitrate_kbps} kbps（自动）"),
        }
    );

    let mut written = 0i64;
    // 转换器"先吃后吐"造成的延迟帧数：送进转换器的帧数 − 写进文件的帧数。
    let mut conv_pending = 0i64;
    // ★ 排空循环可能吐出延迟帧；显式给输出样本打输入帧的时间戳
    // （不再依赖 MFT 是否传播——那是未真机验证的行为变化）。
    let mut last_ts_dur: Option<(i64, i64)> = None;
    let mut last_msg = Instant::now();
    loop {
        // ★ 见 `ENC_POLL`：轮询而不是阻塞 —— 采集侧卡死时这是唯一能保住 `moov` 的路。
        // ★ 单 FIFO：视频帧与音频批按到达顺序消费，尾部音频天然排在最后。
        let msg = match rx.recv_timeout(ENC_POLL) {
            Ok(m) => {
                last_msg = Instant::now();
                m
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                if cfg.stop.load(Ordering::Relaxed) && last_msg.elapsed() >= ENC_IDLE_GRACE {
                    // ★ 自救：停止位已置、又静默了这么久 ⇒ 采集侧卡住了（它既不关
                    // 通道也不送帧）。这里自己 `Finalize`，卡死之前录到的那一段
                    // 就还是个能播的文件 —— "录屏出错也不能丢内容"这条底线的
                    // 最后一道保险。
                    log::warn!(
                        "采集侧已停止且 {:.1}s 无新帧（可能卡住了），编码侧自行收尾（已写 {written} 帧）",
                        last_msg.elapsed().as_secs_f64()
                    );
                    break;
                }
                continue;
            }
            // 通道关闭 = 采集侧正常收摊，排空缓冲后收尾。
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        };
        match msg {
            EncMsg::Frame { ts, dur, bgra } => {
                progress.touch_enc(RecStage::Convert);
                // 采集侧回读的 BGRA 字节 → 编码侧纹理 → DXGI 样本（XVP 只吃后者）。
                upload_bgra(&context, &in_tex, &bgra, cfg.src_w, cfg.src_h)?;
                let in_sample = sample_from_texture(&in_tex)?;
                in_sample
                    .SetSampleTime(ts)
                    .map_err(|e| format!("SetSampleTime 失败: {e}"))?;
                in_sample
                    .SetSampleDuration(dur)
                    .map_err(|e| format!("SetSampleDuration 失败: {e}"))?;
                // ★ 出错即如实上报；不做 MF 重新协商。
                converter
                    .ProcessInput(0, &in_sample, 0)
                    .map_err(|e| format!("ProcessInput 失败: {e}"))?;
                last_ts_dur = Some((ts, dur));
                conv_pending += 1;
                // ★★ `ProcessOutput` 必须排空循环：一次输入可能吐出 0 个或多个样本；
                // 只调一次时，转换器延迟吐出的帧会在收尾前写不出去。
                drain_converter(
                    &converter,
                    &sink,
                    &nv12,
                    mft_provides_out,
                    cfg.wedge_at.as_deref(),
                    last_ts_dur,
                    &mut written,
                    &mut conv_pending,
                    stats,
                    progress,
                )?;
            }
            EncMsg::Audio { ts, pcm } => {
                progress.touch_enc(RecStage::Audio);
                write_audio_samples(&sink, &pcm, ts, astream)?;
            }
        }
    }
    // 显式通知 EOS + DRAIN：仅反复 ProcessOutput 不能保证所有硬件/异步 MFT
    // 都交出缓存的尾帧。失败不当作致命错误：某些转换器不支持该消息，后面的
    // 非排空 ProcessOutput 与 SinkWriter Finalize 仍是有效兜底。
    // SAFETY: 转换器在本线程创建并持续使用，消息在所有输入之后发送。
    let _ = converter.ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0);
    let _ = converter.ProcessMessage(MFT_MESSAGE_COMMAND_DRAIN, 0);
    // 收尾前最后排空一次：把压在转换器里的最后一帧写出去。
    drain_converter(
        &converter,
        &sink,
        &nv12,
        mft_provides_out,
        None, // 收尾排空不再触发 encode 故障注入（finalize 注入在下方独立一处）
        last_ts_dur,
        &mut written,
        &mut conv_pending,
        stats,
        progress,
    )?;
    if conv_pending.abs() > 1 {
        log::warn!("转换器滞留 {conv_pending} 帧（送入 − 写出），超出正常的一帧内部延迟");
    }

    progress.touch_enc(RecStage::Finalize);
    maybe_wedge(cfg.wedge_at.as_deref(), "finalize", i64::MAX);
    sink.Finalize().map_err(|e| format!("收尾 MP4 失败: {e}"))?;
    // ★ 已经收尾过了，告诉守卫别再收一次（重复 `Finalize` 会报错刷日志）。
    finisher.0 = None;
    log::info!(
        "编码线程收尾完成：写入 {written} 帧（采集侧因队列满丢弃 {} 帧）",
        stats.dropped()
    );
    // CoUninitialize 由 _com_guard 的 Drop 在所有 COM 对象析构后统一完成（BUG-4）。
    Ok(())
}

/// 排空转换器。
///
/// 循环 `ProcessOutput` 直到 `MF_E_TRANSFORM_NEED_MORE_INPUT`（MF 的标准形状）。
/// 出错即如实上报，不做流格式重协商。
///
/// 输出样本显式沿用输入帧的 ts/dur（`ts_dur`），不依赖 MFT 传播 PTS。
///
/// `conv_pending`：送入 − 写出的差值（正常在 ±1 内收敛 = MFT 的一帧内部延迟）。
#[allow(clippy::too_many_arguments)]
unsafe fn drain_converter(
    converter: &IMFTransform,
    sink: &IMFSinkWriter,
    nv12: &ID3D11Texture2D,
    mft_provides_out: bool,
    wedge_at: Option<&str>,
    ts_dur: Option<(i64, i64)>,
    written: &mut i64,
    conv_pending: &mut i64,
    stats: &Arc<RecShared>,
    progress: &RecProgress,
) -> std::result::Result<(), String> {
    loop {
        let mut buf = MFT_OUTPUT_DATA_BUFFER {
            dwStreamID: 0,
            pSample: if mft_provides_out {
                std::mem::ManuallyDrop::new(None)
            } else {
                std::mem::ManuallyDrop::new(Some(sample_from_texture(nv12)?))
            },
            dwStatus: 0,
            pEvents: std::mem::ManuallyDrop::new(None),
        };
        let mut status = 0u32;
        match converter.ProcessOutput(0, std::slice::from_mut(&mut buf), &mut status) {
            Ok(()) => {
                let sample = std::mem::ManuallyDrop::take(&mut buf.pSample);
                let _ = std::mem::ManuallyDrop::take(&mut buf.pEvents);
                if let Some(s) = sample {
                    progress.touch_enc(RecStage::Encode);
                    // ★ 显式时间戳：不依赖 MFT 是否传播 PTS。
                    if let Some((ts, dur)) = ts_dur {
                        let _ = s.SetSampleTime(ts);
                        let _ = s.SetSampleDuration(dur);
                    }
                    // ★ 故障注入的 encode 注入点：
                    // 原来在"转换器吐出样本、WriteSample 之前"这一处，rec_wedge
                    // 探针默认就是这个阶段（`REC_WEDGE_AT=encode`）。
                    maybe_wedge(wedge_at, "encode", *written);
                    sink.WriteSample(0, &s)
                        .map_err(|e| format!("WriteSample 失败: {e}"))?;
                    *written += 1;
                    *conv_pending -= 1;
                    stats.add_written(1);
                }
                // Ok 之后可能还有样本，继续排。
            }
            Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => {
                // 转换器要再吃一帧才吐：不算错，退出本轮。
                let _ = std::mem::ManuallyDrop::take(&mut buf.pSample);
                let _ = std::mem::ManuallyDrop::take(&mut buf.pEvents);
                break;
            }
            Err(e) => {
                let _ = std::mem::ManuallyDrop::take(&mut buf.pSample);
                let _ = std::mem::ManuallyDrop::take(&mut buf.pEvents);
                return Err(format!("ProcessOutput 失败: {e}"));
            }
        }
    }
    Ok(())
}

/// 建一台**独立**的 D3D11 设备 + 绑定它的 DXGI 设备管理器（编码侧专用）。
///
/// ★ 为什么编码器不能复用采集那台设备：`ID3D11DeviceContext` 是单线程语义，两条
/// 线程（采集 / MF）在同一台设备上并发会在驱动里互等 —— 实测第 1259s
/// 必楔一次，且楔住后桌面复制（进程级单例）被占死，后续录制全废。
pub(super) unsafe fn create_d3d_and_mgr(
) -> std::result::Result<(ID3D11Device, ID3D11DeviceContext, IMFDXGIDeviceManager), String> {
    let mut device: Option<ID3D11Device> = None;
    let mut context: Option<ID3D11DeviceContext> = None;
    let levels = [
        D3D_FEATURE_LEVEL_11_1,
        D3D_FEATURE_LEVEL_11_0,
        D3D_FEATURE_LEVEL_10_1,
        D3D_FEATURE_LEVEL_10_0,
    ];
    D3D11CreateDevice(
        None,
        D3D_DRIVER_TYPE_HARDWARE,
        windows::Win32::Foundation::HMODULE::default(),
        D3D11_CREATE_DEVICE_BGRA_SUPPORT,
        Some(&levels),
        D3D11_SDK_VERSION,
        Some(&mut device),
        None,
        Some(&mut context),
    )
    .map_err(|e| format!("创建 D3D11 设备失败: {e}"))?;
    let device = device.ok_or_else(|| "创建 D3D11 设备失败（无返回）".to_string())?;
    let context = context.ok_or_else(|| "创建 D3D11 上下文失败".to_string())?;
    let mut token = 0u32;
    let mut mgr: Option<IMFDXGIDeviceManager> = None;
    MFCreateDXGIDeviceManager(&mut token, &mut mgr)
        .map_err(|e| format!("创建 D3D 设备管理器失败: {e}"))?;
    let mgr = mgr.ok_or_else(|| "创建 D3D 设备管理器失败（无返回）".to_string())?;
    let unk: IUnknown = device
        .cast()
        .map_err(|e| format!("D3D 设备转 IUnknown 失败: {e}"))?;
    mgr.ResetDevice(&unk, token)
        .map_err(|e| format!("把 D3D 设备交给设备管理器失败: {e}"))?;
    Ok((device, context, mgr))
}

/// 把一段紧密排布的 BGRA 字节**上传**到一张纹理（`UpdateSubresource`）。
///
/// ★ 采集/编码解耦之后帧以字节过界，而 XVP 只吃 DXGI 样本，所以字节要在编码侧
/// 这台设备上重新长成纹理（见 `encode_worker` 里 `in_tex` 的说明）。
pub(super) unsafe fn upload_bgra(
    context: &ID3D11DeviceContext,
    tex: &ID3D11Texture2D,
    bgra: &[u8],
    w: u32,
    h: u32,
) -> std::result::Result<(), String> {
    let need = w as usize * h as usize * 4;
    if bgra.len() < need {
        return Err(format!(
            "上传帧数据不足：需要 {need} 字节，实际 {}",
            bgra.len()
        ));
    }
    let dst: ID3D11Resource = tex.cast().map_err(|e| format!("纹理转型失败: {e}"))?;
    context.UpdateSubresource(Some(&dst), 0, None, bgra.as_ptr().cast(), w * 4, 0);
    Ok(())
}

/// COM 初始化的 RAII 守卫（审查 BUG-4）。
///
/// ★ 必须在所有 COM 对象**之前**声明：Rust 局部变量按声明逆序析构，本守卫最后
/// 析构 → `CoUninitialize` 在所有 MF 对象 Release 之后才调用（COM 硬规则）。
/// 同时覆盖 `?` 早退路径：任一中间步骤失败返回时守卫同样析构，不会漏配对。
/// 手工在尾部写 `CoUninitialize` 的两宗罪：早退路径漏调；正常路径在 COM 对象
/// 析构前就卸载（同项目 record_thread/clipboard_history 都是正确顺序，唯独
/// encode_worker 曾写反）。
pub(super) struct ComGuard(bool);

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() };
        }
    }
}

/// Media Foundation 平台的 RAII 守卫。
///
/// ★★ MF 平台配对归**使用者**（编码线程）持有：楔死路径上采集线程限时收尾时，
/// 编码线程可能仍在 MF 内部，平台不能在它退出前被关掉。
pub(super) struct MfGuard(bool);

impl Drop for MfGuard {
    fn drop(&mut self) {
        if self.0 {
            unsafe {
                let _ = MFShutdown();
            }
        }
    }
}

/// `IMFSinkWriter` 的收尾守卫：**出错也要 `Finalize`**。
///
/// ★★ mp4 的索引（`moov`）是 `Finalize` 时才写的。中途失败若直接 `return Err`，产物就
/// 只有 `ftyp` + `mdat` —— 有几 MB、看着像录到了，实际任何播放器都打不开（实测
/// 16:35 那次：录到第 8 秒出 `0x887A0005`，留下 3,518,527 字节的无 `moov` 文件，
/// 而界面报了"录制完成"）。`Finalize` 会把已写入的采样索引补上，于是"崩之前录到的那几秒"
/// 是一段能播的短片。配合 [`FinishOutcome::error`] 如实告知用户"这段是中断的"。
pub(super) struct SinkFinisher(Option<IMFSinkWriter>);

impl Drop for SinkFinisher {
    fn drop(&mut self) {
        if let Some(s) = self.0.take() {
            if let Err(e) = unsafe { s.Finalize() } {
                log::warn!("收尾 MP4 失败（已录部分可能不可播放）: {e}");
            }
        }
    }
}

/// 断流多久才值得补静音（200ms，100ns 单位）。
///
/// ★ **小于它的缺口一律不补，等真实样本自然续上**。录制循环每帧 drain 一次，
/// 而采集线程是按自己的节奏往缓冲攒包的——短缺口只说明"这帧恰好没取到"，
/// 真实样本下一帧就到。这时补静音等于**把连续音频拦腰插进一段 0**，每个插点
/// 都是一次波形跳变（电流声）；时间线是内容驱动的，短缺口只会让音轨整体
/// 相对视频滞后几毫秒，听不出来。loopback 断流超过 200ms 只可能是真没声音
/// （loopback 有声音时每 ~10ms 一个包）。
pub(super) const SILENCE_FILL_MIN_HNS: i64 = 2_000_000;
/// 单次补静音的 i16 上限（**2s** 的量，48kHz × 2ch ⇒ 96000/秒）：异常情况下不至于
/// 一把造出天文数字。★ 1s 封顶实际由下面的 `deficit.min(10_000_000)` 保证，本常量
/// 只是第二道兜底，正常路径永不触发。
pub(super) const SILENCE_FILL_CAP_I16: usize = 96_000 * 2;

/// 取一批待写音频（重写，查"电流声"时定稿）。
///
/// 真实样本优先原样返回；取空且断流超过 [`SILENCE_FILL_MIN_HNS`] 时，把缺量补成
/// 静音（单次封顶 1s）。返回值可能为空——短缺口不补，见阈值常量的说明。
///
/// # Why（为什么值得这 40 行）
/// 音频流整段 0 样本时，MF 的 MP4 sink 在 `Finalize` 里会等一个 ~10 秒的内部
/// 超时（180 分钟压测实测 57 次收尾全部 9.9~10.5s；有声音流动时毫秒级）。
/// 这个等待落在**保存阶段**且只在"当时系统恰好没声音"时出现——这就是
/// "保存时卡一下"那个不确定性的来源。
/// 待发 PCM 的内存上限：约 4 秒立体声 48kHz。编码长期不消费时不能让 `pending_pcm`
/// 随采集时长无限增长；丢弃最旧的一半并同步推进时间线，避免后续音频整体前移。
const MAX_PENDING_PCM: usize = 48_000 * 2 * 4;

fn append_audio_pending(pending: &mut Vec<i16>, new_pcm: Vec<i16>, audio_ts_next: &mut i64) {
    pending.extend(new_pcm);
    if pending.len() <= MAX_PENDING_PCM {
        return;
    }
    let drop_from = pending.len() - MAX_PENDING_PCM / 2;
    pending.drain(..drop_from);
    let skipped_hns = drop_from as i64 * 10_000_000 / 96_000;
    *audio_ts_next = audio_ts_next.saturating_add(skipped_hns);
}

pub(super) fn take_audio_batch(
    ac: &crate::platform::audio_capture::AudioCapture,
    ts: i64,
    audio_ts_next: &mut i64,
    off: bool,
) -> Vec<i16> {
    // ★★ 先给截断丢弃量补时间。采集缓冲溢出时会丢掉最旧的样本
    // （`MAX_BUFFERED_SAMPLES`），而本函数维护的时间线是**内容驱动**的
    // （`audio_ts_next += 样本数 / 96000`）。丢掉样本若不在这里跳过，音频轨就会
    // 永久落后挂钟，错位量正好等于丢掉的总时长 —— 卡顿 3 秒丢 1.5 秒，全片
    // 声画差 1.5 秒，而且**永不恢复**（deficit 只在取不到样本时才补静音）。
    // 补偿上限压到 `ts`：时间线可以追平"现在"，但不能跑到它前面（那是反向错位），
    // 也绝不倒退（`ts` 理论上不会小于 `audio_ts_next`，但别让它有机会）。
    let dropped = ac.take_dropped_samples();
    if dropped > 0 {
        let skip_hns = dropped as i64 * 10_000_000 / 96_000;
        *audio_ts_next = (*audio_ts_next + skip_hns).min(ts.max(*audio_ts_next));
    }
    let taken = ac.take_samples();
    if !taken.is_empty() || off {
        return taken;
    }
    let deficit = ts - *audio_ts_next;
    if deficit <= SILENCE_FILL_MIN_HNS {
        return Vec::new();
    }
    // 100ns → i16 个数：deficit/1e7 × 96000 ⇒ deficit × 96 / 10_000。
    let n = ((deficit.min(10_000_000) as usize) * 96 / 10_000).min(SILENCE_FILL_CAP_I16);
    vec![0i16; n]
}

/// 把一段 16-bit 立体声 PCM 打包成 `IMFSample` 写进音频流（stream `stream`）。
pub(super) unsafe fn write_audio_samples(
    sink: &IMFSinkWriter,
    samples: &[i16],
    ts: i64,
    stream: u32,
) -> std::result::Result<(), String> {
    if samples.is_empty() {
        return Ok(());
    }
    let byte_count = samples
        .len()
        .checked_mul(2)
        .ok_or_else(|| "音频批次字节数溢出".to_string())?;
    let byte_count_u32 = u32::try_from(byte_count)
        .map_err(|_| "单批音频超过 MF 缓冲区上限，拒绝写入".to_string())?;
    let buf: IMFMediaBuffer =
        MFCreateMemoryBuffer(byte_count_u32).map_err(|e| format!("创建音频缓冲区失败: {e}"))?;
    {
        let mut data = std::ptr::null_mut();
        let mut max_len = 0u32;
        buf.Lock(&mut data, Some(&mut max_len), None)
            .map_err(|e| format!("锁定音频缓冲区失败: {e}"))?;
        if max_len < byte_count_u32 {
            let _ = buf.Unlock();
            return Err(format!("音频缓冲区容量不足：{max_len} < {byte_count_u32}"));
        }
        // SAFETY: Lock 成功且 max_len >= byte_count；samples 的 i16 内存无填充，
        // 按字节复制不会越过 MF 缓冲区，也不依赖对齐假设。
        std::ptr::copy_nonoverlapping(samples.as_ptr().cast::<u8>(), data, byte_count);
        buf.Unlock()
            .map_err(|e| format!("解锁音频缓冲区失败: {e}"))?;
        buf.SetCurrentLength(byte_count_u32).ok();
    }
    let audio_sample: IMFSample =
        MFCreateSample().map_err(|e| format!("创建音频 Sample 失败: {e}"))?;
    audio_sample
        .AddBuffer(&buf)
        .map_err(|e| format!("音频 AddBuffer 失败: {e}"))?;
    // 音频时间戳与视频对齐（同一挂钟起点）。
    let _ = audio_sample.SetSampleTime(ts);
    // 音频时长 = 采样数 / (采样率 × 声道数) × 10^7（100ns 单位）。
    let audio_dur = (samples.len() as i64 * 10_000_000) / (48000 * 2);
    let _ = audio_sample.SetSampleDuration(audio_dur.max(1));
    sink.WriteSample(stream, &audio_sample)
        .map_err(|e| format!("音频 WriteSample 失败: {e}"))?;
    Ok(())
}
