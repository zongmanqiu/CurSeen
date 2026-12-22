//! 测量专用的帧计数（仅 `probe-metrics` feature）。
//!
//! 计数只服务 `examples/live_mode_cost_probe.rs` 的「真实出帧率」诊断：没有它，
//! 进程 CPU 再高也无法判断是反复在画同一帧，还是单帧本身太贵。默认编译路径
//! 不会编译本模块，也不会有任何原子计数开销。

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::Instant;

/// 一组计数快照；差值的单位是「次」。
#[derive(Clone, Copy, Debug, Default)]
pub struct FrameCounters {
    /// `Runtime::frame()` 跑了多少帧（覆盖层帧引擎的推进次数）。
    pub frames: u64,
    /// 直播列表被重算并置 `live_frame_pending` 的次数。
    pub live_frames: u64,
    /// 独立直播窗实际执行 `LiveCanvas::paint` 的次数。
    pub live_window_paints: u64,
    /// 浏览器源实际发布帧的次数。
    pub browser_frames: u64,
    /// 浏览器源复用旧帧（republish）的次数。这类帧画面没有变化，
    /// GLM §20 明确要求不得计入"可见帧率"，单独计数仅供诊断。
    pub browser_republishes: u64,
}

/// 浏览器源发布间隔的统计（毫秒，最近一次 [`reset_browser_gap_stats`] 之后）。
#[derive(Clone, Copy, Debug, Default)]
pub struct BrowserGapStats {
    pub count: u64,
    pub p50_ms: f64,
    pub p95_ms: f64,
    pub max_ms: f64,
}

/// 各阶段 CPU 耗时累计（仅供开发测量）。所有 `*_ns` 与调用次数都是原子累加。
#[derive(Clone, Copy, Debug, Default)]
pub struct StageSnapshot {
    pub frame_ns: u64,
    pub frame_calls: u64,
    pub render_ns: u64,
    pub render_calls: u64,
    pub live_beat_ns: u64,
    pub live_beat_calls: u64,
    pub publish_ns: u64,
    pub publish_calls: u64,
    pub prep_ns: u64,
    pub prep_calls: u64,
    pub draw_ns: u64,
    pub draw_calls: u64,
    pub unpremul_ns: u64,
    pub unpremul_calls: u64,
    pub publish_io_ns: u64,
    pub publish_io_calls: u64,
}

pub(crate) static STAGE_FRAME_NS: AtomicU64 = AtomicU64::new(0);
pub(crate) static STAGE_FRAME_CALLS: AtomicU64 = AtomicU64::new(0);
pub(crate) static STAGE_RENDER_NS: AtomicU64 = AtomicU64::new(0);
pub(crate) static STAGE_RENDER_CALLS: AtomicU64 = AtomicU64::new(0);
pub(crate) static STAGE_LIVE_BEAT_NS: AtomicU64 = AtomicU64::new(0);
pub(crate) static STAGE_LIVE_BEAT_CALLS: AtomicU64 = AtomicU64::new(0);
pub(crate) static STAGE_PUBLISH_NS: AtomicU64 = AtomicU64::new(0);
pub(crate) static STAGE_PUBLISH_CALLS: AtomicU64 = AtomicU64::new(0);
pub(crate) static STAGE_PREP_NS: AtomicU64 = AtomicU64::new(0);
pub(crate) static STAGE_PREP_CALLS: AtomicU64 = AtomicU64::new(0);
pub(crate) static STAGE_DRAW_NS: AtomicU64 = AtomicU64::new(0);
pub(crate) static STAGE_DRAW_CALLS: AtomicU64 = AtomicU64::new(0);
pub(crate) static STAGE_UNPREMUL_NS: AtomicU64 = AtomicU64::new(0);
pub(crate) static STAGE_UNPREMUL_CALLS: AtomicU64 = AtomicU64::new(0);
pub(crate) static STAGE_PUBLISH_IO_NS: AtomicU64 = AtomicU64::new(0);
pub(crate) static STAGE_PUBLISH_IO_CALLS: AtomicU64 = AtomicU64::new(0);

/// 离开作用域时把纳秒数累加到指定桶。只用于 `probe-metrics` 构建。
pub struct StageGuard {
    start: Instant,
    ns: &'static AtomicU64,
    calls: &'static AtomicU64,
}

impl Drop for StageGuard {
    fn drop(&mut self) {
        self.ns
            .fetch_add(self.start.elapsed().as_nanos() as u64, Ordering::Relaxed);
        self.calls.fetch_add(1, Ordering::Relaxed);
    }
}

pub(crate) fn stage(ns: &'static AtomicU64, calls: &'static AtomicU64) -> StageGuard {
    StageGuard {
        start: Instant::now(),
        ns,
        calls,
    }
}

pub fn stage_snapshot() -> StageSnapshot {
    StageSnapshot {
        frame_ns: STAGE_FRAME_NS.load(Ordering::Relaxed),
        frame_calls: STAGE_FRAME_CALLS.load(Ordering::Relaxed),
        render_ns: STAGE_RENDER_NS.load(Ordering::Relaxed),
        render_calls: STAGE_RENDER_CALLS.load(Ordering::Relaxed),
        live_beat_ns: STAGE_LIVE_BEAT_NS.load(Ordering::Relaxed),
        live_beat_calls: STAGE_LIVE_BEAT_CALLS.load(Ordering::Relaxed),
        publish_ns: STAGE_PUBLISH_NS.load(Ordering::Relaxed),
        publish_calls: STAGE_PUBLISH_CALLS.load(Ordering::Relaxed),
        prep_ns: STAGE_PREP_NS.load(Ordering::Relaxed),
        prep_calls: STAGE_PREP_CALLS.load(Ordering::Relaxed),
        draw_ns: STAGE_DRAW_NS.load(Ordering::Relaxed),
        draw_calls: STAGE_DRAW_CALLS.load(Ordering::Relaxed),
        unpremul_ns: STAGE_UNPREMUL_NS.load(Ordering::Relaxed),
        unpremul_calls: STAGE_UNPREMUL_CALLS.load(Ordering::Relaxed),
        publish_io_ns: STAGE_PUBLISH_IO_NS.load(Ordering::Relaxed),
        publish_io_calls: STAGE_PUBLISH_IO_CALLS.load(Ordering::Relaxed),
    }
}

#[derive(Default)]
struct BrowserGaps {
    last: Option<Instant>,
    intervals_us: Vec<u64>,
}

static FRAMES: AtomicU64 = AtomicU64::new(0);
static LIVE_FRAMES: AtomicU64 = AtomicU64::new(0);
static LIVE_WINDOW_PAINTS: AtomicU64 = AtomicU64::new(0);
static BROWSER_FRAMES: AtomicU64 = AtomicU64::new(0);
static BROWSER_REPUBLISHES: AtomicU64 = AtomicU64::new(0);
static BROWSER_GAPS: Mutex<BrowserGaps> = Mutex::new(BrowserGaps {
    last: None,
    intervals_us: Vec::new(),
});

/// 读取累计计数；调用方自行做前后差值。
pub fn snapshot() -> FrameCounters {
    FrameCounters {
        frames: FRAMES.load(Ordering::Relaxed),
        live_frames: LIVE_FRAMES.load(Ordering::Relaxed),
        live_window_paints: LIVE_WINDOW_PAINTS.load(Ordering::Relaxed),
            browser_frames: BROWSER_FRAMES.load(Ordering::Relaxed),
            browser_republishes: BROWSER_REPUBLISHES.load(Ordering::Relaxed),
        }
}

/// 清空浏览器源帧间隔统计，并把“上一帧”设为当前时刻。
///
/// 探针在 warmup 后、开始测量时调用，避免把启动/预热空隙算进 p95。
pub fn reset_browser_gap_stats() {
    if let Ok(mut gaps) = BROWSER_GAPS.lock() {
        gaps.intervals_us.clear();
        gaps.last = Some(Instant::now());
    }
}

/// 读取浏览器源发布间隔的 p50/p95/max（毫秒，nearest-rank）。
pub fn browser_gap_stats() -> BrowserGapStats {
    let mut intervals = match BROWSER_GAPS.lock() {
        Ok(gaps) => gaps.intervals_us.clone(),
        Err(_) => return BrowserGapStats::default(),
    };
    if intervals.is_empty() {
        return BrowserGapStats::default();
    }
    intervals.sort_unstable();
    let len = intervals.len();
    BrowserGapStats {
        count: len as u64,
        p50_ms: nearest_rank(&intervals, 0.50) as f64 / 1000.0,
        p95_ms: nearest_rank(&intervals, 0.95) as f64 / 1000.0,
        max_ms: intervals.last().copied().unwrap_or(0) as f64 / 1000.0,
    }
}

/// nearest-rank 百分位的下标：`ceil(len * p) - 1`，下限 0。
///
/// 旧写法 `round((len-1) * p)` 在 p50/两个样本时落到**较大**的那个（round(0.5)=1），
/// 与"nearest-rank"的注释口径不符；`ceil` 版对 p50 取较小侧，p95 仍取到尾部。
fn nearest_rank_index(len: usize, percent: f64) -> usize {
    if len == 0 {
        return 0;
    }
    let rank = (len as f64 * percent).ceil() as usize;
    rank.saturating_sub(1).min(len - 1)
}

/// 已升序样本的 nearest-rank 取值；空样本返回 0（与 `max_ms` 的兜底一致）。
fn nearest_rank(sorted: &[u64], percent: f64) -> u64 {
    sorted
        .get(nearest_rank_index(sorted.len(), percent))
        .copied()
        .unwrap_or(0)
}

pub(crate) fn count_frame() {
    FRAMES.fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn count_live_frame() {
    LIVE_FRAMES.fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn count_live_window_paint() {
    LIVE_WINDOW_PAINTS.fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn count_browser_frame() {
    BROWSER_FRAMES.fetch_add(1, Ordering::Relaxed);
    if let Ok(mut gaps) = BROWSER_GAPS.lock() {
        let now = Instant::now();
        if let Some(last) = gaps.last {
            gaps.intervals_us
                .push(now.saturating_duration_since(last).as_micros() as u64);
        }
        gaps.last = Some(now);
    }
}

/// 复用旧帧（republish）：只记诊断计数，**不进** `BROWSER_FRAMES`，
/// 也不记帧间隔——画面没变，不得冒充可见帧率（GLM §20）。
pub(crate) fn count_browser_republish() {
    BROWSER_REPUBLISHES.fetch_add(1, Ordering::Relaxed);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// r7b（低-2）：nearest-rank 表驱动——1/2/3/100 个样本 × p50/p95。
    /// 关键是两个样本时 p50 取**较小**那个（旧 round 公式取大的）。
    #[test]
    fn r7b_nearest_rank_matches_the_nearest_rank_definition() {
        let hundred: Vec<u64> = (1..=100).collect();
        let cases: &[(&[u64], f64, u64)] = &[
            (&[], 0.50, 0),
            (&[42], 0.50, 42),
            (&[42], 0.95, 42),
            (&[10_000, 20_000], 0.50, 10_000),
            (&[10_000, 20_000], 0.95, 20_000),
            (&[7, 8, 9], 0.50, 8),
            (&[7, 8, 9], 0.95, 9),
            (&hundred, 0.50, 50),
            (&hundred, 0.95, 95),
            (&hundred, 0.0, 1),
            (&hundred, 1.0, 100),
        ];
        for &(samples, percent, expected) in cases {
            assert_eq!(
                nearest_rank(samples, percent),
                expected,
                "nearest_rank({samples:?}, {percent})"
            );
        }
    }
}
