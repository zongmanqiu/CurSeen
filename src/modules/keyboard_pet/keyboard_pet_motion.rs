//! tee 行为状态机的辅助（从 `mod.rs` 拆出，单文件 2500 行上限）。

/// 相位增量形式：位移 `speed_px * dt_s` 画布像素后，步态相位推进多少。
/// **speed_px 必须带符号**（= 方向 × 速度）：官方 `WalkTime/RunTime =
/// fmod(Position.x, 100/200)/period`，向左移动时相位递减、动画倒放；增量式与它
/// 同判据且换向/变速不跳相位。`period_px` 是键盘桌宠缩放后的步幅周期。
pub(super) fn advance_gait_phase(phase: f64, speed_px: f64, period_px: f64, dt_s: f64) -> f64 {
    if period_px <= 0.0 {
        return phase;
    }
    (phase + speed_px * dt_s / period_px).rem_euclid(1.0)
}
