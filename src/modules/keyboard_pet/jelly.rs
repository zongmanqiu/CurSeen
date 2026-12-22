//! QQ 弹弹（jelly）形变：速度驱动的弹簧-阻尼，输出身体/脚的缩放与倾角。
//!
//! 移植自 QmClient `src/game/client/components/qmclient/jelly_tee.cpp::CQmJelly::GetDeform`：
//! - `DeltaVel = Vel - PrevVel` 触发横向/纵向拉力，落地/急停/转向各有一路冲量；
//! - 两个**临界阻尼弹簧**（形变 + 压缩）积分出 `m_Deform` / `m_Compression`；
//! - 再把弹簧量映射成非等比 scale 与角度，最后 clamp 到官方区间。
//!
//! 纯逻辑（core 同款约束）：不依赖 windui/windows，输入只有速度等标量，便于单测。
//! 速度口径：桌宠用画布 px/s（walk=55 / run=110），已按 QmClient 的除数标定——
//! 它的 Vel 是 game unit/s（DDNet 玩家 ~300），除数是 5~24；桌宠速度量级更小，
//! 故速度先乘 [`SPEED_TO_GAME_UNITS`] 映射到游戏量级，再走同一套公式。

/// 桌宠画布 px/s → QmClient game unit/s 的映射系数。
/// 取 5.0：walk 55 → 275、run 110 → 550，落在公式除数（5.8/6/13/22/24）的有效区间。
const SPEED_TO_GAME_UNITS: f32 = 5.0;

/// `DurationScale()`：`pow(clamp(duration/100, 0.2, 5.0), 1.65)`。
/// 桌宠默认取 QmClient 的 `QmJellyTeeDuration=30` → 0.30^1.65 ≈ 0.137。
/// ★ duration 越小 → DurationScale 越小 → 弹簧刚度 k=6/duration 越大 → Q 弹越快。
pub(super) const DEFAULT_DURATION_CFG: f32 = 30.0;
/// `Strength = QmJellyTeeStrength / 100`。QmClient 默认 500 → 5.0。
pub(super) const DEFAULT_STRENGTH_CFG: f32 = 500.0;

const MIN_DELTA_TIME: f64 = 1.0 / 240.0;
const MAX_DELTA_TIME: f64 = 1.0 / 20.0;

fn duration_scale(duration_cfg: f32) -> f32 {
    // 下限从 QmClient 的 0.2 一路放宽到 0.012：速率上限抬到 20 时 duration_cfg=1.5 →
    // /100=0.015，原 0.02 会把 15~20 整段钳成同一档（滑条后 1/4 变死区）。0.012 让 1~20
    // 全程单调；再低就没意义了——20 档回落已约 2.5 帧，60fps 下第 3 帧起肉眼无差。
    let d = (duration_cfg / 100.0).clamp(0.012, 5.0);
    d.powf(1.65)
}

fn normalize_or(v: (f32, f32), fallback: (f32, f32)) -> (f32, f32) {
    let len = v.0.hypot(v.1);
    if len > 0.0001 {
        return (v.0 / len, v.1 / len);
    }
    let fl = fallback.0.hypot(fallback.1);
    if fl > 0.0001 {
        return (fallback.0 / fl, fallback.1 / fl);
    }
    (0.0, -1.0)
}

/// 一次形变输出；恒为单位值起步（未启用/未初始化时渲染端直接用，零开销）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct JellyDeform {
    pub body_scale: (f32, f32),
    pub feet_scale: (f32, f32),
    /// 弧度（渲染端转成圈数喂 `rotate_scaled_bitmap`）。
    pub body_angle: f32,
    pub feet_angle: f32,
}

impl Default for JellyDeform {
    fn default() -> Self {
        Self {
            body_scale: (1.0, 1.0),
            feet_scale: (1.0, 1.0),
            body_angle: 0.0,
            feet_angle: 0.0,
        }
    }
}

impl JellyDeform {
    /// 是否有可见形变（渲染端据此决定要不要逐帧预烘旋转图、帧门要不要续帧）。
    pub(super) fn is_active(&self) -> bool {
        (self.body_scale.0 - 1.0).abs() > 0.001
            || (self.body_scale.1 - 1.0).abs() > 0.001
            || self.body_angle.abs() > 0.001
    }
}

/// 单只 tee 的弹簧状态（桌宠只有一个人物，不需要 QmClient 的 per-client 数组）。
#[derive(Clone, Debug, Default)]
pub(super) struct JellyState {
    deform: (f32, f32),
    deform_velocity: (f32, f32),
    prev_input_vel: (f32, f32),
    compression: f32,
    compression_velocity: f32,
    initialized: bool,
}

impl JellyState {
    pub(super) fn new() -> Self {
        Self::default()
    }

    /// 仅供测试重置弹簧状态用（生产路径重新 new 即可，不需就地 reset）。
    #[cfg(test)]
    pub(super) fn reset(&mut self) {
        *self = Self::default();
    }

    /// 推进一帧并返回形变。`vel` 为画布 px/s 的水平/垂直速度，`look_dir` 为朝向
    /// (±1)，`in_air` 离地，`want_other_dir` 为"朝向与速度反向"（QmClient 同参）。
    pub(super) fn update(
        &mut self,
        vel: (f32, f32),
        look_dir: f32,
        in_air: bool,
        want_other_dir: bool,
        delta_ms: f64,
        duration_cfg: f32,
        strength_cfg: f32,
    ) -> JellyDeform {
        let mut deform = JellyDeform::default();
        let dt = (delta_ms / 1000.0).clamp(MIN_DELTA_TIME, MAX_DELTA_TIME) as f32;

        // 桌宠物料按画布 px/s 给出，先映射到游戏量级再进公式（见文件头）。
        let vel = (vel.0 * SPEED_TO_GAME_UNITS, vel.1 * SPEED_TO_GAME_UNITS);

        if !self.initialized {
            self.prev_input_vel = vel;
            self.initialized = true;
        }

        let strength = strength_cfg / 100.0;
        let duration = duration_scale(duration_cfg);

        let previous = self.prev_input_vel;
        let delta_vel = (vel.0 - previous.0, vel.1 - previous.1);
        let direction_flip_x = (vel.0 > 0.0 && previous.0 < 0.0)
            || (vel.0 < 0.0 && previous.0 > 0.0);
        let landing_impact = (if in_air {
            0.0
        } else {
            ((previous.1 - vel.1) / 13.0).clamp(0.0, 1.8)
        }) * strength;
        let stop_impulse =
            ((previous.0.hypot(previous.1) - vel.0.hypot(vel.1)) / 4.8).clamp(0.0, 1.3) * strength;
        let turn_impulse = (delta_vel.0.abs() / 5.8).clamp(0.0, if direction_flip_x { 1.2 } else { 0.8 }) * strength;
        let side_impulse = (delta_vel.0.abs() / 5.2).clamp(0.0, if direction_flip_x { 1.15 } else { 0.75 }) * strength;

        let motion_basis = normalize_or(vel, (look_dir, -0.25));
        let mut target = (
            (-delta_vel.0 / 6.0).clamp(-0.9, 0.9) * strength,
            (-delta_vel.1 / 10.0).clamp(-1.0, 1.0) * strength,
        );
        target.0 += (-delta_vel.0 / 5.0).clamp(-0.5, 0.5) * side_impulse;
        target.0 += (-vel.0 / 22.0).clamp(-0.28, 0.28) * stop_impulse;
        if direction_flip_x || want_other_dir {
            target.0 += (-vel.0 / 17.0).clamp(-0.28, 0.28) * strength;
        }

        // ★ 临界阻尼解析解（对齐手部弹簧同款）：原 QmClient 用显式欧拉，speed 拉到
        // 上限 10 时 spring*dt≈32 远超稳定边界 → 振荡发散（用户要求 0.5~10 范围）。
        // 解析解对任意 dt/omega 稳定、无过冲；omega 取 QmClient 的 √spring。
        let deform_omega = (6.0 / duration).sqrt();
        let (nd0, nv0) = super::tee::crit_damped_spring_step(self.deform.0, self.deform_velocity.0, target.0, deform_omega, dt);
        let (nd1, nv1) = super::tee::crit_damped_spring_step(self.deform.1, self.deform_velocity.1, target.1, deform_omega, dt);
        self.deform = (nd0, nd1);
        self.deform_velocity = (nv0, nv1);

        let target_compression = landing_impact * 1.25
            + stop_impulse * 0.55
            + turn_impulse * 0.30
            - (-vel.1 / 24.0).clamp(0.0, 0.25);
        let compression_omega = (4.2 / duration).sqrt();
        let (nc, ncv) = super::tee::crit_damped_spring_step(
            self.compression,
            self.compression_velocity,
            target_compression,
            compression_omega,
            dt,
        );
        self.compression = nc;
        self.compression_velocity = ncv;

        let deform_direction = normalize_or(self.deform, motion_basis);
        let deform_amount = self.deform.0.hypot(self.deform.1).clamp(0.0, 1.10);
        let horizontal_stretch = deform_direction.0.abs() * deform_amount;
        let vertical_stretch = deform_direction.1.abs() * deform_amount;
        let landing_squash = self.compression.clamp(0.0, 1.2);
        let air_stretch = (-self.compression).clamp(0.0, 0.5);

        deform.body_scale.0 += horizontal_stretch * 0.14 + landing_squash * 0.24 + vertical_stretch * 0.03;
        deform.body_scale.1 += vertical_stretch * 0.15 + air_stretch * 0.22 - horizontal_stretch * 0.05 - landing_squash * 0.34;
        deform.feet_scale.0 += landing_squash * 0.15 + horizontal_stretch * 0.03;
        deform.feet_scale.1 += air_stretch * 0.05 - landing_squash * 0.24 - horizontal_stretch * 0.01;

        let move_lean = (vel.0 / 11.0).clamp(-1.0, 1.0) * 0.055 * if in_air { 0.70 } else { 1.0 };
        deform.body_angle = (-self.deform.0 * 0.12
            - self.deform_velocity.0 * 0.008
            + deform_direction.0 * vertical_stretch * 0.02
            + move_lean)
            .clamp(-0.17, 0.17);
        deform.feet_angle = (-deform.body_angle * 0.30 + self.deform.0 * 0.025 + move_lean * 0.25)
            .clamp(-0.08, 0.08);

        // 官方 ClampDeform。
        deform.body_scale.0 = deform.body_scale.0.clamp(0.94, 1.22);
        deform.body_scale.1 = deform.body_scale.1.clamp(0.74, 1.22);
        deform.feet_scale.0 = deform.feet_scale.0.clamp(0.95, 1.15);
        deform.feet_scale.1 = deform.feet_scale.1.clamp(0.70, 1.10);

        self.prev_input_vel = vel;
        deform
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn advance(s: &mut JellyState, frames: usize, vel: (f32, f32), dt_ms: f64) -> JellyDeform {
        let mut d = JellyDeform::default();
        for _ in 0..frames {
            d = s.update(vel, 1.0, false, false, dt_ms, DEFAULT_DURATION_CFG, DEFAULT_STRENGTH_CFG);
        }
        d
    }

    /// ★ Q 弹速率参数：duration 越小（= jelly_speed 越大）弹簧响应越快、回落也越快。
    /// 钉死"速率可调"真的影响积分，而非只是改了个没用的配置值。
    #[test]
    fn duration_cfg_controls_spring_speed() {
        // duration_scale 单调：duration 小 → scale 小。
        assert!(
            duration_scale(10.0) < duration_scale(30.0) && duration_scale(30.0) < duration_scale(75.0),
            "duration 越小 DurationScale 越小"
        );
        // 同样初始形变下，快速档(duration=10)弹簧更硬、回落更快（10 帧后剩余形变更小）。
        let remaining_after_10 = |duration: f32| -> f32 {
            let mut s = JellyState::new();
            s.initialized = true;
            s.prev_input_vel = (0.0, 0.0);
            s.deform = (10.0, 0.0);
            s.deform_velocity = (0.0, 0.0);
            // 速度恒 0 → delta_vel=0、无新冲量，只剩弹簧把初始形变拉回 0。
            for _ in 0..10 {
                s.update((0.0, 0.0), 1.0, false, false, 16.67, duration, DEFAULT_STRENGTH_CFG);
            }
            s.deform.0.abs()
        };
        let fast = remaining_after_10(10.0);
        let slow = remaining_after_10(75.0);
        assert!(fast < slow, "快速档弹簧应更快回落：fast剩余={fast} slow剩余={slow}");
    }

    /// ★ 速率上限 20（duration=30/20=1.5 → /100=0.015，靠放宽后的 0.012 下限才没被钳掉）
    /// 时弹簧仍稳定收敛，且**严格快于 10 档**——后者是"钳位没把上限变成死区"的判据：
    /// 只钉"不产生 NaN"的话，15~20 全被钳成同一档也照样绿。
    #[test]
    fn fastest_speed_stays_stable() {
        let duration = 30.0 / 20.0; // jelly_speed=20（面板上限）
        let mut s = JellyState::new();
        s.initialized = true;
        s.prev_input_vel = (0.0, 0.0);
        s.deform = (10.0, 0.0);
        s.deform_velocity = (0.0, 0.0);
        for _ in 0..60 {
            let d = s.update((0.0, 0.0), 1.0, false, false, 16.67, duration, DEFAULT_STRENGTH_CFG);
            assert!(
                d.body_scale.0.is_finite() && d.body_scale.1.is_finite(),
                "最快档不能产生 NaN：{d:?}"
            );
            assert!(
                d.body_scale.0 >= 0.94 && d.body_scale.0 <= 1.22,
                "形变必须在官方 clamp 内：{:?}", d.body_scale
            );
        }
        // 最快档阻尼固定（1.9/max(duration,0.35)），衰减比低速档慢，60 帧内收敛到
        // 初值的 10% 以内即算稳定；断言重点是"有限 + clamp 内 + 单调衰减"，不是 Lima 快。
        assert!(
            s.deform.0.abs() < 1.0,
            "最快档 60 帧应明显衰减到初值 10% 内：{}",
            s.deform.0
        );

        // ★ 钳位放宽必须换来**真的**更快：上面那个 dt=16.67 的极端循环里 10/20 档都一帧
        // 归零，分不出差别（只钉"不发散"就放过了"上限是死区"这个缺陷）。这里按生产量级
        // 的 dt（1/60 秒）比 5 步后的剩余形变，20 档要明显更小。
        let settle = |duration_cfg: f32| -> f32 {
            let mut st = JellyState::new();
            st.initialized = true;
            st.prev_input_vel = (0.0, 0.0);
            st.deform = (10.0, 0.0);
            st.deform_velocity = (0.0, 0.0);
            for _ in 0..5 {
                st.update(
                    (0.0, 0.0),
                    1.0,
                    false,
                    false,
                    1.0 / 60.0,
                    duration_cfg,
                    DEFAULT_STRENGTH_CFG,
                );
            }
            st.deform.0.abs()
        };
        let (mid, fast, slow) = (settle(30.0 / 15.0), settle(30.0 / 20.0), settle(30.0 / 10.0));
        assert!(fast < slow, "20 档应快于 10 档：fast={fast} slow={slow}");
        // ★ 这条才是"钳位死区"的判据：旧 0.02 下限把 duration_cfg < 2（速率 > 15）全部
        // 压成同一档，15 与 20 会**完全相等**——只比 10/20 是抓不到的。
        assert!(
            mid > fast + 1e-4,
            "速率 15→20 必须仍在变快，否则钳位把滑条尾段吃成死区：15档={mid} 20档={fast}"
        );
    }

    #[test]
    fn idle_and_uninitialized_stay_neutral() {
        let mut s = JellyState::new();
        let d = advance(&mut s, 10, (0.0, 0.0), 16.67);
        assert!(!d.is_active(), "静止不该产生形变：{d:?}");
        assert_eq!(d.body_scale, (1.0, 1.0));
    }

    #[test]
    fn turn_drives_body_deformation_within_official_clamps() {
        let mut s = JellyState::new();
        // 先稳定向右，再突然向左（换向冲量最大）。
        advance(&mut s, 10, (55.0, 0.0), 16.67);
        let d = advance(&mut s, 3, (-55.0, 0.0), 16.67);
        assert!(d.is_active(), "换向应产生形变：{d:?}");
        assert!(d.body_scale.0 >= 0.94 && d.body_scale.0 <= 1.22);
        assert!(d.body_scale.1 >= 0.74 && d.body_scale.1 <= 1.22);
        assert!(d.feet_scale.0 >= 0.95 && d.feet_scale.0 <= 1.15);
        assert!(d.feet_scale.1 >= 0.70 && d.feet_scale.1 <= 1.10);
        assert!(d.body_angle.abs() <= 0.17 + 1e-6);
        assert!(d.feet_angle.abs() <= 0.08 + 1e-6);
    }

    #[test]
    fn deformation_relaxes_back_to_neutral_after_stop() {
        let mut s = JellyState::new();
        advance(&mut s, 6, (55.0, 0.0), 16.67);
        advance(&mut s, 3, (-55.0, 0.0), 16.67);
        // 松手静止后，弹簧应回落到中性（不必严格 1.0，只要无可见形变）。
        let d = advance(&mut s, 240, (0.0, 0.0), 16.67);
        assert!(!d.is_active(), "静止 4s 后应回弹到中性：{d:?}");
    }

    #[test]
    fn landing_compression_squashes_body_vertically() {
        let mut s = JellyState::new();
        advance(&mut s, 10, (0.0, 80.0), 16.67); // 下落中（DDNet y 轴向下为正）
        let d = s.update((0.0, 0.0), 1.0, false, false, 16.67, DEFAULT_DURATION_CFG, DEFAULT_STRENGTH_CFG); // 落地：vy 突变到 0
        assert!(
            d.body_scale.1 < d.body_scale.0,
            "落地应竖向压扁（y 缩放 < x 缩放）：{d:?}"
        );
    }

    #[test]
    fn reset_clears_state() {
        let mut s = JellyState::new();
        advance(&mut s, 6, (55.0, 0.0), 16.67);
        s.reset();
        let d = advance(&mut s, 2, (0.0, 0.0), 16.67);
        assert!(!d.is_active(), "reset 后状态清零：{d:?}");
    }
}
