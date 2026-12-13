//! GIF 录制通路：预热期收集直方图 → 一次定调色板 → 逐帧量化与帧间差量写入。

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crate::core::gif_enc::{self, GifWriter, Palette, Quantizer};

// 兄弟子模块同属 recorder 命名空间，glob 互引（未用不告警）。
use super::util::*;
use super::*;

// ─────────────────────────── GIF 通路 ───────────────────────────

/// 定调色板前要**先看多少帧**。
///
/// # ★★ 为什么不能只看首帧（用户报告「颜色都不太对 + 纯色飘带多了边框」）
///
/// GIF 的全局色表写在**文件头**，落笔之后整段录制都无法更改。所以"用哪一帧选色"
/// 就等于"这段录制的颜色上限"。而取首帧恰恰是最糟的选择：
///
/// · 录 GIF 前的倒计时里鼠标基本不动，等录制真正开始，拖尾（`fade_duration` 默认
/// 3 秒）**刚好褪干净** —— 首帧里没有拖尾；
/// · 用户一动鼠标飘带才出现，此时色表早已定稿。飘带是**半透明**的，它压在不同
/// 背景上会合成出一整族颜色；这族颜色在色表里**一个都没有**，于是只能落到最近的
/// 保色底上 → 色相偏了（"颜色都不太对"）；
/// · 更难看的是**抗锯齿边缘**：飘带轮廓那 1px 是它与背景的过渡色，同样不在色表里，
/// 被量化到某个"亮度相近但色相不同"的槽上 → 一条纯色飘带**凭空多出一圈边框**。
///
/// 攒够一段再定表，这些"开始之后才出现"的颜色就是**精确色**。
pub(super) const PALETTE_WARMUP_FRAMES: usize = 12;

/// 预热期缓存 RGB 的字节上限（按帧数封顶之外再按内存封顶）。
///
/// 预热期要留住原始 RGB（还没有色表，没法先量化），按 `宽 × 高 × 3` 字节/帧计。
/// 1280×720 十二帧约 33MB；大选区（1600×900）会提前停在第 8 帧。写完即释放，
/// 且只发生在录制头一秒，与"录制中 +100MB 是编码器会话固定成本"是两笔账。
pub(super) const PALETTE_WARMUP_MAX_BYTES: usize = 36 * 1024 * 1024;

/// 把预热窗口攒下的帧**一次性**定表 + 补写，返回可继续追加的写入器与量化器。
///
/// 补写用的是**当时**量到的帧间隔（`warm` 里存着），不是重算 —— 否则整段录制的
/// 时间轴会整体前移一个预热窗口。
pub(super) fn flush_warmup(
    path: &std::path::Path,
    out_w: u32,
    out_h: u32,
    fps: u32,
    hist: &gif_enc::Hist,
    accents: &[[u8; 3]],
    warm: &mut Vec<(Vec<u8>, u16)>,
) -> std::result::Result<(GifWriter, Quantizer), String> {
    let first = warm.first().map(|f| f.0.as_slice());
    let pal = Palette::from_hist(first, hist, gif_enc::MAX_COLORS, accents)
        .ok_or_else(|| "GIF 调色板建立失败（预热窗口里没有取到任何颜色）".to_string())?;
    log::info!(
        "GIF 录制 {}×{} @{}fps：预热 {} 帧（{} 色，含 {} 色保色底）后定表",
        out_w,
        out_h,
        fps,
        warm.len(),
        pal.len(),
        accents.len()
    );
    // ★ 无限循环**恒开**（用户口径）：不再是可选项。
    // GIF 的用途（演示操作、表情包）默认就该循环播放，"播一遍就停在最后一帧"
    // 几乎没人想要。`RecOptions::gif_loop` 只为旧配置兼容保留，不再被读取。
    let mut w = GifWriter::create(path, out_w, out_h, &pal, true)
        .map_err(|e| format!("创建 GIF 失败: {e}"))?;
    let mut q = Quantizer::new(pal);
    let mut idx: Vec<u8> = Vec::new();
    for (rgb, dt) in warm.drain(..) {
        idx.clear();
        q.map_into(&rgb, &mut idx);
        // ★ 走**帧间差量**那条路（见 `GifWriter::write_frame_delta`）：画面没动的帧不写，
        // 变化只写包围盒。屏幕录制里绝大多数时间是"某一小块在动"，这一步同时省了
        // 字节和 LZW 的工作量；静止画面直接零成本。
        w.write_frame_delta(&idx, dt)
            .map_err(|e| format!("写 GIF 帧失败: {e}"))?;
    }
    Ok((w, q))
}

/// GIF 录制主循环：采集 → 读回 → 降采样 → 量化 → GIF。
///
/// 与 MP4 共享 [`Session`]（同一套采集/缩放/光标语义），只是把"进 GPU 编码器"换成
/// "回 CPU 做调色板量化"。
pub(super) unsafe fn run_gif(
    opts: &RecOptions,
    stop: &AtomicBool,
    stats: &RecShared,
) -> std::result::Result<(), String> {
    let mut sess = Session::open(opts)?;
    let (out_w, out_h) = sess.out_size();
    // ★ GIF 边框（用户口径，与截图共用「边框线」档位）：在**降采样后**逐帧
    // 垫边，全部下游（调色板直方图 / 预热缓存 / 量化器 / GifWriter 尺寸 / 横幅输出
    // 尺寸）吃的都是加框后的帧与尺寸——产物 = 选区 + ring 层 1px。ring>0 时每帧多
    // 一次行级拷贝；边框像素恒定不动，`write_frame_delta` 的帧间差量会让它的字节成本
    // 在首帧后归零。`gif_border_ring` 手改成 >2 也按 2 处理（档位表只有 0/1/2）。
    let ring = opts.gif_border_ring.min(2);
    let (frame_w, frame_h) = (out_w + ring * 2, out_h + ring * 2);
    stats.set_out_size(frame_w, frame_h);
    // 读回用的中转纹理（CPU 可映射）。
    let staging = create_staging_texture(&sess.device, sess.src_w, sess.src_h)?;

    // 档位由配置层（`GIF_FPS_LABELS`）定，这里只挡住"手改配置改出来的非法值"。
    // ★ 上限是 50 不是 30：GIF 延时的单位是 10ms，50 帧正好是 20ms 一帧，
    // 再高就会落进"浏览器把 <20ms 当 100ms 播"的坑（见 `core::gif_enc` 模块头）。
    let fps = opts.fps.clamp(1, 50);
    let frame_dur = Duration::from_nanos(1_000_000_000 / fps as u64);
    let mut reserve_ms = 12.0f32;

    let start = Instant::now();
    stats.mark_started(start);

    // ★ GIF 通路的"出错也要收尾"守卫，与 MP4 侧的
    // 与 MP4 侧 `SinkFinisher` 同形：任何早退路径的 Drop 都会补跑 finish，
    // 避免留下播放器打不开的半截 GIF。
    let mut finisher: Option<GifFinisher> = None;
    let mut quant: Option<Quantizer> = None;
    let mut indices: Vec<u8> = Vec::new();
    let mut prev_cs: i64 = 0;
    let mut tick = 0i64;
    // 保色底（`gif_enc::accent_colors`）是常量表，整段录制算一次就够。
    let accents = gif_enc::accent_colors();
    // 预热窗口：色表写进文件头之后就再也改不了，所以先攒够画面再定表。
    // 用户报告的"飘带偏色 + 纯色飘带多出一圈边框"就出在这里，见 `PALETTE_WARMUP_FRAMES`。
    let mut warm: Vec<(Vec<u8>, u16)> = Vec::new();
    let mut warm_bytes = 0usize;
    let mut hist = gif_enc::Hist::new();

    while !stop.load(Ordering::Relaxed) {
        let deadline = frame_deadline(start, frame_dur, tick);
        let remaining = deadline.saturating_duration_since(Instant::now());
        let reserve = Duration::from_secs_f32((reserve_ms / 1000.0).max(0.0));
        let timeout = remaining.saturating_sub(reserve).as_millis().min(500) as u32;
        sess.pump(timeout)?;

        let processed = Instant::now();
        let bgra = readback_bgra(
            &sess.context,
            &staging,
            sess.read_tex(),
            sess.src_w,
            sess.src_h,
        )?;
        let rgb = gif_enc::downscale_bgra_to_rgb(&bgra, sess.src_w, sess.src_h, out_w, out_h);
        let rgb = if ring > 0 {
            gif_enc::pad_rgb(
                &rgb,
                out_w,
                out_h,
                ring,
                opts.gif_border_inner,
                opts.gif_border_outer,
            )
        } else {
            rgb
        };

        // 延时按**真实间隔**给（GIF 的延时单位是 10ms，只能取整；用差分让累积误差不漂）。
        let now_cs = (Instant::now() - start).as_millis() as i64 / 10;
        let delay_cs = (now_cs - prev_cs).clamp(0, u16::MAX as i64) as u16;
        prev_cs = now_cs;

        if quant.is_none() {
            // ── 预热期：本帧先攒起来，一帧都不写 ─────────────────────────
            // ★ 直方图收的是**全像素**（见 `gif_enc::Hist`）：抽点统计会让色表看不见
            // 某些列上的颜色，于是"颜色对不对"取决于画面落在屏幕哪一侧。
            hist.add_rgb(&rgb);
            warm_bytes += rgb.len();
            warm.push((rgb, delay_cs));
            let enough =
                warm.len() >= PALETTE_WARMUP_FRAMES || warm_bytes >= PALETTE_WARMUP_MAX_BYTES;
            if enough {
                let (w, q) = flush_warmup(
                    &opts.path, frame_w, frame_h, fps, &hist, &accents, &mut warm,
                )?;
                warm_bytes = 0;
                // 直方图用完即弃：之后每帧直接量化，留着它只是白占 512KB。
                hist = gif_enc::Hist::new();
                quant = Some(q);
                finisher = Some(GifFinisher(Some(w)));
            }
        } else {
            let q = match quant.as_mut() {
                Some(q) => q,
                None => return Err("GIF 量化器缺失".to_string()),
            };
            indices.clear();
            q.map_into(&rgb, &mut indices);
            if let Some(f) = finisher.as_mut() {
                let w =
                    f.0.as_mut()
                        .ok_or_else(|| "GIF 写入器已被收尾".to_string())?;
                // ★ 走**帧间差量**那条路（见 `GifWriter::write_frame_delta`）：画面没动的帧不写，
                // 变化只写包围盒。屏幕录制里绝大多数时间是"某一小块在动"，这一步同时省了
                // 字节和 LZW 的工作量；静止画面直接零成本。
                w.write_frame_delta(&indices, delay_cs)
                    .map_err(|e| format!("写 GIF 帧失败: {e}"))?;
            }
        }

        tick += 1;
        stats.set_frames(tick as u64);
        reserve_ms = reserve_ms * 0.8 + (processed.elapsed().as_secs_f32() * 1000.0) * 0.2 + 1.0;
        sleep_until(frame_deadline(start, frame_dur, tick));
    }

    // 预热期还没攒满就被停掉（按得太快）：攒下的那些帧一样要定表写出去，不能白录。
    if quant.is_none() && !warm.is_empty() {
        let (w, _) = flush_warmup(
            &opts.path, frame_w, frame_h, fps, &hist, &accents, &mut warm,
        )?;
        finisher = Some(GifFinisher(Some(w)));
    }

    match finisher {
        Some(mut f) => {
            let Some(w) = f.0.take() else {
                return Ok(()); // 守卫已收尾过（早退路径），无可再收
            };
            let written = w.frames();
            w.finish().map_err(|e| format!("GIF 收尾失败: {e}"))?;
            // ★ 采集帧数与写入帧数**分开报**：走差量之后两者不再相等（静止帧不进文件），
            // 差值本身就是"这段录屏有多静"的量化指标 —— 排查"产物太大"时，
            // 这一行是第一手判据（差得少 = 画面一直在动，省不下来）。
            log::info!("GIF 录制完成，采集 {tick} 帧 → 写入 {written} 帧");
            Ok(())
        }
        // 一帧都没录到（手就被停）：写一个 1×1 的空 GIF，免得留下 0 字节文件让
        // `finish` 报"空文件"这种误导性的原因。
        None => {
            let pal = Palette::from_colors([[0u8, 0, 0]].iter())
                .ok_or_else(|| "GIF 兜底调色板失败".to_string())?;
            let mut w = GifWriter::create(&opts.path, 2, 2, &pal, true)
                .map_err(|e| format!("创建 GIF 失败: {e}"))?;
            let _ = w.write_frame(&[0u8; 4], 100);
            w.finish().map_err(|e| format!("GIF 收尾失败: {e}"))?;
            Ok(())
        }
    }
}

/// `GifWriter` 的收尾守卫（与 MP4 侧 [`super::mp4::SinkFinisher`] 同形）。
///
/// 持有写入器；**Drop 时若 `finish()` 还没被显式跑过，就补跑一次** —— 把录制中途
/// 异常早退时已写入的部分收成"可播放"的 GIF（写终结符），而不是留下播放器打不开
/// 的半截文件。显式收尾路径把内部的 `Option` 取走（`take()`），Drop 便不再重复。
struct GifFinisher(Option<GifWriter>);

impl Drop for GifFinisher {
    fn drop(&mut self) {
        if let Some(w) = self.0.take() {
            if let Err(e) = w.finish() {
                log::warn!("GIF 收尾失败（已录部分可能不可播放）: {e}");
            }
        }
    }
}
