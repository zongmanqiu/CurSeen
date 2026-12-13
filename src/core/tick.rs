//! 帧时钟：负责 dt 计算与稳定化。
//!
//! ★ 纯逻辑：时间来源用 `std::time::Instant`，不依赖 `platform`（core 不得引用 platform）。
//! 只需相邻帧的相对间隔，不需要开机绝对时刻，故 `Instant` 足够且天然单调。

use std::time::Instant;

/// 帧时钟。
pub struct FrameClock {
    last: Instant,
    smoothed_ms: f32,
    elapsed_ms: f64,
}

/// 一帧的时间信息。
pub struct Tick {
    pub raw_ms: f32,
    pub smooth_ms: f32,
    pub dt_ms: f32,
    pub elapsed_ms: f64,
}

impl FrameClock {
    pub fn new() -> Self {
        Self {
            last: Instant::now(),
            smoothed_ms: 16.0,
            elapsed_ms: 0.0,
        }
    }

    /// 【仅测试】把上一帧时间倒拨 ms 毫秒，制造一次“park 长眠后唤醒”的巨大 raw_ms。
    #[cfg(test)]
    pub fn rewind_for_test(&mut self, ms: u64) {
        self.last = Instant::now() - std::time::Duration::from_millis(ms);
    }

    /// 推进一帧，返回 Tick。
    /// dt_ms = clamp(EMA(**clamp(raw)**), 0.5, 50.0)——**先夹后平滑**（修正）：
    /// 巨大 raw（park 长眠后唤醒）只污染当帧，不许拖着 EMA 衰减十几帧。
    pub fn tick(&mut self) -> Tick {
        let now = Instant::now();
        // `saturating_duration_since` 吃掉时钟回拨（极罕见），避免负数 dt。
        let raw = now.saturating_duration_since(self.last).as_secs_f32() * 1000.0;
        self.last = now;

        // ★ 先夹后平滑：巨大 raw 若先吃进 EMA，
        // smoothed 会被抬到几百毫秒，按 0.9 衰减要 ~18 帧才回落——这段时间 dt
        // 恒为夹顶值 50，动画以 3 倍速跑半秒（拖尾加速、桌宠步态变快、淡出提前）。
        // 先对**原始值**夹住再入 EMA，污染只发生在当帧。
        // `smooth_ms` 字段仍报未经夹顶的 EMA 原值（诊断用）。
        let raw_capped = raw.clamp(0.5, 50.0);
        self.smoothed_ms = self.smoothed_ms * 0.9 + raw_capped * 0.1;
        let capped = self.smoothed_ms.clamp(0.5, 50.0);
        self.elapsed_ms += capped as f64;

        Tick {
            raw_ms: raw,
            smooth_ms: self.smoothed_ms,
            dt_ms: capped,
            elapsed_ms: self.elapsed_ms,
        }
    }
}

impl Default for FrameClock {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// park 长眠后唤醒：巨大 raw 只许污染当帧，后续帧必须回到正常量级。
    /// （前是先 EMA 再夹：3000ms 停顿后 ~18 帧 dt=50ms，动画 3 倍速。
    /// 这条测试同时盘活了闲置多年的 [`FrameClock::rewind_for_test`] 钩子。）
    #[test]
    fn long_sleep_pollutes_at_most_one_frame() {
        let mut clock = FrameClock::new();
        clock.rewind_for_test(3000);
        let t1 = clock.tick();
        assert!(t1.dt_ms <= 50.0, "首帧必须夹住：{}", t1.dt_ms);
        for i in 0..3 {
            let t = clock.tick();
            assert!(
                t.dt_ms <= 20.0,
                "唤醒后第 {} 帧必须回到正常量级，实际 {}（旧实现会持续 50ms）",
                i + 2,
                t.dt_ms
            );
        }
    }
}
