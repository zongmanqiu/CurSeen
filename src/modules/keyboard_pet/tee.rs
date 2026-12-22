//! tee（DDNet 角色）渲染域：姿态轨道 / 人物绘制 / 双手与按键落点。
//!
//! 从 `mod.rs` 拆出（单文件 2500 行门禁）。`tee.rs` 是 `keyboard_pet` 的子模块，
//! 可直接访问模块私有字段；对父模块与 tests 只暴露 `pub(super)` 的这几个入口。
//! 姿态轨道（`AnimTrack`/`ANIM_*`）移植自 DDNet `datasrc/content.py`，语义见各条目。
//!
//! ★ DDNet 对照注释的仓库口径：注释里 `players.cpp:NNN` 等行号出自 **ddnet-master**
//! 上游（初版移植时的参照）；`.ex/ddnet/QmClient-master` 中同代码行号略有偏移
//!（如切枪/握手段在 players.cpp 的 808 附近而非 846-848）。数值与语义已按两个仓库
//! 双向核实一致——查证时以**符号/函数名**定位，别拿行号硬对。

use std::collections::HashMap;
use std::rc::Rc;

use crate::core::config::Config;
use crate::core::geometry::Rect;
use crate::core::image::RgbaBitmap;

use super::actions;
use super::board;
use super::hand3d;
use super::paint;
use super::props;
use super::{rotate_bitmap, FOREVER, KeyboardPetAction, KeyboardPetModule, PartImage, PartsSkin};

use super::foot_angle_index;

/// 空手收到攻击信号后的「邦邦两拳」总时长（ms）：右手150ms达到最大、紧接左手，收势回位。
const PUNCH_MS: f64 = 700.0;

// ── jelly 行走旋转位图缓存（默认关闭，env CURSEEN_JELLY_ROT_CACHE=1 开启）──
//
// 正对画面下身体/合并双眼的旋转原本交给 windui 的 `image_rotated`（每帧一次 Canvas
// 旋转 + 预缩放）。这里按**物理目标尺寸**预先烘焙成 1:1 位图，命中后直接落物理矩形，
// 把每帧的预滤波+旋转采样省掉。只在扁平视角启用；3D 必须走原来的逐像素 warp。
/// 角度量化步长（圈）：0.00025 圈 ≈ 0.09°。jelly 热点 ±0.008754 圈稳定落两个桶。
pub(super) const JELLY_ROT_QUANT: f32 = 0.00025;
/// LRU 条数上限（body 251²≈252KB/条，眼睛更小）。
const JELLY_ROT_MAX_ENTRIES: usize = 8;
/// 字节上限 2 MiB（8 条 body 约 2.0–2.1 MB，超限先淘汰最久未用）。
pub(super) const JELLY_ROT_MAX_BYTES: usize = 2 * 1024 * 1024;

fn jelly_quant_turns(angle: f32) -> f32 {
    (angle / JELLY_ROT_QUANT).round() * JELLY_ROT_QUANT
}

/// 缓存键：烘焙世代（皮肤 id|色相）+ 源位图身份 + 对象 kind + 物理宽高 + 量化角。
/// 任一分量变化都意味着旧位图 stale，必须重烘。
#[derive(Clone, PartialEq, Eq, Hash)]
pub(super) struct JellyRotKey {
    pub(super) bake_key: String,
    pub(super) src: usize,
    pub(super) kind: u8,
    pub(super) w: u32,
    pub(super) h: u32,
    pub(super) q: i32,
}

struct JellyRotEntry {
    bmp: Rc<RgbaBitmap>,
    last: u64,
}

pub(super) struct JellyRotCache {
    entries: HashMap<JellyRotKey, JellyRotEntry>,
    clock: u64,
    bytes: usize,
    hits: u64,
    bakes: u64,
}

impl Default for JellyRotCache {
    fn default() -> Self {
        Self {
            entries: HashMap::new(),
            clock: 0,
            bytes: 0,
            hits: 0,
            bakes: 0,
        }
    }
}

impl JellyRotCache {
    pub(super) fn get_or_bake(
        &mut self,
        key: JellyRotKey,
        src: &Rc<RgbaBitmap>,
        draw_w: f32,
        draw_h: f32,
        angle: f32,
    ) -> Rc<RgbaBitmap> {
        self.clock = self.clock.wrapping_add(1);
        if let Some(entry) = self.entries.get_mut(&key) {
            entry.last = self.clock;
            self.hits = self.hits.wrapping_add(1);
            return Rc::clone(&entry.bmp);
        }
        self.bakes = self.bakes.wrapping_add(1);
        let (bmp, _, _) = super::rotate_scaled_bitmap(src, angle, draw_w, draw_h);
        let bmp = Rc::new(bmp);
        let bytes = bmp.rgba.len();
        // 先淘汰到既满足条数上限又满足字节上限（最久未用先走），再插入新条目。
        while !self.entries.is_empty()
            && (self.entries.len() >= JELLY_ROT_MAX_ENTRIES
                || self.bytes.saturating_add(bytes) > JELLY_ROT_MAX_BYTES)
        {
            let victim = self
                .entries
                .iter()
                .min_by_key(|(_, e)| e.last)
                .map(|(k, _)| k.clone());
            match victim {
                Some(k) => {
                    if let Some(e) = self.entries.remove(&k) {
                        self.bytes = self.bytes.saturating_sub(e.bmp.rgba.len());
                    }
                }
                None => break,
            }
        }
        // 2 MiB 是常规多条目预算；单个结果就超限时上面的淘汰已把表清空，
        // 仍把它作为唯一项缓存，避免仅实验开启路径下每帧重烘同一张大图。
        self.bytes = self.bytes.saturating_add(bytes);
        self.entries.insert(
            key,
            JellyRotEntry {
                bmp: Rc::clone(&bmp),
                last: self.clock,
            },
        );
        bmp
    }

    pub(super) fn clear(&mut self) {
        self.entries.clear();
        self.bytes = 0;
        self.clock = 0;
    }

    pub(super) fn bytes(&self) -> usize {
        self.bytes
    }

    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.entries.len()
    }

    /// 测试观测用：(命中数, 重烘数)，全程累加，clear 不清计数。
    #[cfg(test)]
    pub(super) fn stats(&self) -> (u64, u64) {
        (self.hits, self.bakes)
    }
}

/// 钩锁悬挂段的程序化摆荡：**单向**从钩点一侧荡到另一侧，不在空中回摆。
///
/// 游戏里钩锁位移由地形与速度决定，桌宠没有地形；这里取两个视觉语义：
/// ① 起手挂在钩点一侧（`start_hook` 让钩点偏离身体 130px），
/// ② 悬挂段从这一侧荡过去、**越过钩点落到另一侧**（终点 = 起始距离 × 1.55 ≈ 200px），
///    荡到两侧时略微抬高（正弦弧）；收回段保持落点不动，钩子离手后由
///    `HOOK_LAND_MS` 的落地位移收回中位——所以不会"荡过去又荡回来"。
pub(super) fn hook_pendulum_offset(base_x: f32, target_x: f32, since_ms: f64) -> (f32, f32) {
    let d0 = (base_x - target_x).clamp(
        -props::HOOK_SWING_MAX_AMP,
        props::HOOK_SWING_MAX_AMP,
    );
    if d0.abs() < 1.0 {
        return (0.0, 0.0);
    }
    let end = -d0 * 1.55; // 越到另一侧，比钩点再远 55%
    let s = if since_ms < props::HOOK_FLY_MS {
        0.0
    } else if since_ms < props::HOOK_FLY_MS + props::HOOK_HANG_MS {
        // smoothstep：起步/收尾都缓，不会突然甩出去。
        let t = ((since_ms - props::HOOK_FLY_MS) / props::HOOK_HANG_MS) as f32;
        t * t * (3.0 - 2.0 * t)
    } else if since_ms < props::HOOK_TOTAL_MS {
        // 收回段：保持落在另一侧，不再回摆（钩子离手后交给落地位移）。
        1.0
    } else {
        0.0
    };
    if s <= 0.0 {
        return (0.0, 0.0);
    }
    let arc = (std::f32::consts::PI * s).sin();
    (end * s, -end.abs() * 0.28 * arc)
}

/// 临界阻尼弹簧单轴解析解：给定当前位置/速度、目标、角频率 ω、时间步 dt，
/// 返回 (新位置, 新速度)。闭式解对任意 dt 稳定、无过冲——手部跟随用它避免
/// 显式欧拉在大帧间隔下振荡发散（33ms 帧 + ω=40 就接近欧拉稳定边界）。
pub(super) fn crit_damped_spring_step(pos: f32, vel: f32, target: f32, omega: f32, dt: f32) -> (f32, f32) {
    let decay = (-omega * dt).exp();
    let y0 = pos - target;
    let c = vel + omega * y0;
    (target + (y0 + c * dt) * decay, (vel - omega * c * dt) * decay)
}

/// DDNet 动画轨道：关键帧 (time, x, y, angle)。
/// 移植自 `datasrc/content.py`（AnimKeyframe 四元组逐字对照）。
/// 睡觉时武器摆放三方案（`sleep.weapon`）：收起 / 侧靠后背 / 游戏原版持握睡着。
/// 第三方案旧名 ground（平放地面）因与"游戏里拿着"观感重合，2026-12-12 改为 hold：
/// 睡着时走 `draw_weapon` 的官方持握路径（人坐着手里拿着武器），老配置仍认。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SleepWeapon {
    Hide,
    Back,
    Hold,
}

/// 立着靠着（Back）方案：武器**可见内容底边**对齐到的基线相对 tee 脚底锚点的偏移
/// （单位 = anim_scale）。用户实测调这一个数即可（2026-12-12 定案 25.0）。
pub(super) const SLEEP_BACK_BASE_OFF: f32 = 25.0;

/// 量一张烘焙方图里"可见内容的底边"处在图高度的哪个比例（0=最顶，1=最底）。
///
/// 为什么从最终位图量、而不是从精灵格位尺寸推算：精灵在格位里有透明留白，不同武器
/// 留白不同；再经过 ±0.25 圈旋转塞进外接正方形后，可见内容的落点差得更远。只有量
/// 最终画出来的那张图，才能让"底边对齐"对每一把武器都成立——这正是长度各异却要
/// 贴同一条线的关键。alpha 阈值取 8 过滤旋转双线性采样产生的极淡边缘。
pub(super) fn content_bottom_frac(bmp: &RgbaBitmap) -> f32 {
    let mut bottom_row: Option<u32> = None;
    for y in 0..bmp.h {
        let row_start = (y as usize) * (bmp.w as usize) * 4;
        let mut visible = false;
        for x in 0..bmp.w {
            if bmp.rgba[row_start + (x as usize) * 4 + 3] > 8 {
                visible = true;
                break;
            }
        }
        if visible {
            bottom_row = Some(y);
        }
    }
    match bottom_row {
        // +1 取该行下沿；空图兜底到图心，避免除零/把武器顶飞。
        Some(y) if bmp.h > 0 => (y as f32 + 1.0) / bmp.h as f32,
        _ => 0.5,
    }
}

pub(super) struct AnimTrack {
    pub(super) frames: &'static [(f32, f32, f32, f32)],
}

impl AnimTrack {
    /// AnimSeqEval 移植：按时间线性插值，周期 = 末帧时间，回绕循环。
    /// 不安全：皮肤来自磁盘，关键帧表是静态常量，但空表仍按“零姿态”兜底，不给 panic 机会。
    pub(super) fn eval(&self, time: f32) -> (f32, f32, f32) {
        let fs = self.frames;
        let last = match fs.last() {
            Some(l) => *l,
            None => return (0.0, 0.0, 0.0),
        };
        let period = last.0.max(0.001);
        let t = time.rem_euclid(period);
        for w in fs.windows(2) {
            let (t0, x0, y0, a0) = w[0];
            let (t1, x1, y1, a1) = w[1];
            if t >= t0 && t <= t1 {
                let f = if t1 - t0 > 1e-4 {
                    (t - t0) / (t1 - t0)
                } else {
                    0.0
                };
                return (x0 + (x1 - x0) * f, y0 + (y1 - y0) * f, a0 + (a1 - a0) * f);
            }
        }
        (last.1, last.2, last.3)
    }
}

// ── 动画表：datasrc/content.py 逐字移植 ──
// base：所有姿态的公共底座（body 下沉 4，双脚在 y=10）
pub(super) const ANIM_BASE: AnimTrack = AnimTrack {
    frames: &[(0.0, 0.0, -4.0, 0.0)],
};
pub(super) const ANIM_BASE_FOOT: AnimTrack = AnimTrack {
    frames: &[(0.0, 0.0, 10.0, 0.0)],
};
// idle（站立）：身体不动，双脚分开站定。此前 idle 误用 walk 轨道，站着也不停倒脚。
pub(super) const ANIM_IDLE_FOOT_B: AnimTrack = AnimTrack {
    frames: &[(0.0, -7.0, 0.0, 0.0)],
};
pub(super) const ANIM_IDLE_FOOT_F: AnimTrack = AnimTrack {
    frames: &[(0.0, 7.0, 0.0, 0.0)],
};
// run_right / run_left（content.py:RUN_LEFT / RUN_RIGHT）：跑步不是走加速，
// 脚的轨迹与前倾角都是独立关键帧；左向跑是右向跑的时间反放 + x/角度取反。
pub(super) const ANIM_RUN_BODY: AnimTrack = AnimTrack {
    frames: &[
        (0.0, 0.0, -1.0, 0.0),
        (0.2, 0.0, 0.0, 0.0),
        (0.4, 0.0, 0.0, 0.0),
        (0.6, 0.0, -1.0, 0.0),
        (0.8, 0.0, 0.0, 0.0),
        (1.0, 0.0, -1.0, 0.0),
    ],
};
pub(super) const ANIM_RUN_FOOT_B: AnimTrack = AnimTrack {
    frames: &[
        (0.0, -18.0, -8.0, 0.27),
        (0.2, 0.0, -8.0, 0.2),
        (0.4, 13.0, -4.5, -0.05),
        (0.6, 7.0, 0.0, 0.0),
        (0.8, -6.0, 0.0, 0.0),
        (1.0, -18.0, -8.0, 0.27),
    ],
};
pub(super) const ANIM_RUN_FOOT_F: AnimTrack = AnimTrack {
    frames: &[
        (0.0, 11.0, -2.5, -0.05),
        (0.2, -3.0, 0.0, 0.0),
        (0.4, -18.0, -8.0, 0.27),
        (0.6, -11.0, -8.0, 0.3),
        (0.8, 14.0, -5.0, -0.1),
        (1.0, 11.0, -2.5, -0.05),
    ],
};
pub(super) const ANIM_RUN_LEFT_BODY: AnimTrack = AnimTrack {
    frames: &[
        (0.0, 0.0, -1.0, 0.0),
        (0.2, 0.0, 0.0, 0.0),
        (0.4, 0.0, -1.0, 0.0),
        (0.6, 0.0, 0.0, 0.0),
        (0.8, 0.0, 0.0, 0.0),
        (1.0, 0.0, -1.0, 0.0),
    ],
};
pub(super) const ANIM_RUN_LEFT_FOOT_B: AnimTrack = AnimTrack {
    frames: &[
        (0.0, 18.0, -8.0, -0.27),
        (0.2, 6.0, 0.0, 0.0),
        (0.4, -7.0, 0.0, 0.0),
        (0.6, -13.0, -4.5, 0.05),
        (0.8, 0.0, -8.0, -0.2),
        (1.0, 18.0, -8.0, -0.27),
    ],
};
pub(super) const ANIM_RUN_LEFT_FOOT_F: AnimTrack = AnimTrack {
    frames: &[
        (0.0, -11.0, -2.5, 0.05),
        (0.2, -14.0, -5.0, 0.1),
        (0.4, 11.0, -8.0, -0.3),
        (0.6, 18.0, -8.0, -0.27),
        (0.8, 3.0, 0.0, 0.0),
        (1.0, -11.0, -2.5, 0.05),
    ],
};
// inair（跳起：双脚收 0.1 角）
pub(super) const ANIM_INAIR_FOOT_B: AnimTrack = AnimTrack {
    frames: &[(0.0, -3.0, 0.0, -0.1)],
};
pub(super) const ANIM_INAIR_FOOT_F: AnimTrack = AnimTrack {
    frames: &[(0.0, 3.0, 0.0, -0.1)],
};
// walk（5 段身体起伏 + 双脚交替，1.0 周期）
pub(super) const ANIM_WALK_BODY: AnimTrack = AnimTrack {
    frames: &[
        (0.0, 0.0, 0.0, 0.0),
        (0.2, 0.0, -1.0, 0.0),
        (0.4, 0.0, 0.0, 0.0),
        (0.6, 0.0, 0.0, 0.0),
        (0.8, 0.0, -1.0, 0.0),
        (1.0, 0.0, 0.0, 0.0),
    ],
};
pub(super) const ANIM_WALK_FOOT_B: AnimTrack = AnimTrack {
    frames: &[
        (0.0, 8.0, 0.0, 0.0),
        (0.2, -8.0, 0.0, 0.0),
        (0.4, -10.0, -4.0, 0.2),
        (0.6, -8.0, -8.0, 0.3),
        (0.8, 4.0, -4.0, -0.2),
        (1.0, 8.0, 0.0, 0.0),
    ],
};
pub(super) const ANIM_WALK_FOOT_F: AnimTrack = AnimTrack {
    frames: &[
        (0.0, -10.0, -4.0, 0.2),
        (0.2, -8.0, -8.0, 0.3),
        (0.4, 4.0, -4.0, -0.2),
        (0.6, 8.0, 0.0, 0.0),
        (0.8, 8.0, 0.0, 0.0),
        (1.0, -10.0, -4.0, 0.2),
    ],
};
/// CAnimState 求值结果（body + 双脚，angle 为转数，渲染时 ×2π）。
pub(super) struct TeePose {
    pub(super) body: (f32, f32, f32),
    pub(super) foot_b: (f32, f32, f32),
    pub(super) foot_f: (f32, f32, f32),
}

/// 按动作求姿态：base 与动作轨道叠加（CAnimState::Set+Add 语义）。
/// `phase` 是步态相位 [0,1)，**带方向**：官方 WalkTime/RunTime 由 `fmod(Position.x, …)`
/// 得出——向左移动时相位递减、动画自然倒放（run_left 就是为此把关键帧串反着烘）。
/// 于是这里不做任何几何镜像：给错相位或再镜像一次，都会让左侧移动与游戏帧序不同。
pub(super) fn tee_pose(action: KeyboardPetAction, phase: f32, dir: f32) -> TeePose {
    let (b, fb, ff) = match action {
        KeyboardPetAction::Idle | KeyboardPetAction::Type => (
            (0.0, 0.0, 0.0),
            ANIM_IDLE_FOOT_B.eval(0.0),
            ANIM_IDLE_FOOT_F.eval(0.0),
        ),
        KeyboardPetAction::Wander => {
            // ★ walk 在官方只有一套轨道（content.py 没有 walk_left，players.cpp 的
            // `State.Add(ANIM_WALK, WalkTime, 1)` 不分朝向）。向左走动时官方靠
            // `WalkTime = fmod(Position.x, 100)` 随位置**递减**而倒放动画，
            // 从不几何镜像脚位。曾经的"flip + 恒递增相位"两头都不对：
            // 帧序列与游戏相反（镜像正放 ≠ 原图倒放）。相位口径见 tick_tee。
            (
                ANIM_WALK_BODY.eval(phase),
                ANIM_WALK_FOOT_B.eval(phase),
                ANIM_WALK_FOOT_F.eval(phase),
            )
        }
        KeyboardPetAction::Run => {
            if dir < 0.0 {
                (
                    ANIM_RUN_LEFT_BODY.eval(phase),
                    ANIM_RUN_LEFT_FOOT_B.eval(phase),
                    ANIM_RUN_LEFT_FOOT_F.eval(phase),
                )
            } else {
                (
                    ANIM_RUN_BODY.eval(phase),
                    ANIM_RUN_FOOT_B.eval(phase),
                    ANIM_RUN_FOOT_F.eval(phase),
                )
            }
        }
        KeyboardPetAction::Jump => (
            // ★ 官方 `ANIM_INAIR` 只有双脚关键帧（content.py:491-494），body 仍只有
            // `ANIM_BASE` 的 -4。下面统一 Add(base)，这里若再给一次 ANIM_BASE
            // 就成了 -8——跳起时身体比游戏高 4 单位。
            (0.0, 0.0, 0.0),
            ANIM_INAIR_FOOT_B.eval(0.0),
            ANIM_INAIR_FOOT_F.eval(0.0),
        ),
    };
    // Add(base, amount=1)：body 叠 base 偏移，脚叠 base feet(0,10)
    let base_b = ANIM_BASE.eval(0.0);
    let base_f = ANIM_BASE_FOOT.eval(0.0);
    TeePose {
        body: (b.0 + base_b.0, b.1 + base_b.1, b.2 + base_b.2),
        foot_b: (fb.0 + base_f.0, fb.1 + base_f.1, fb.2 + base_f.2),
        foot_f: (ff.0 + base_f.0, ff.1 + base_f.1, ff.2 + base_f.2),
    }
}

/// 官方"离地"姿态：`players.cpp` 主循环里 `InAir` 优先于站立/走动，
/// 只叠 `ANIM_INAIR`（content.py:491-494，**只有双脚关键帧**，body 仍是 `ANIM_BASE`）。
/// 钩锁把人吊离键盘时用这一套——用户口径："游戏里钩天花板离地以后，脚会伸起来。"
pub(super) fn tee_pose_in_air() -> TeePose {
    let base_b = ANIM_BASE.eval(0.0);
    let base_f = ANIM_BASE_FOOT.eval(0.0);
    let fb = ANIM_INAIR_FOOT_B.eval(0.0);
    let ff = ANIM_INAIR_FOOT_F.eval(0.0);
    TeePose {
        body: base_b,
        foot_b: (fb.0 + base_f.0, fb.1 + base_f.1, fb.2 + base_f.2),
        foot_f: (ff.0 + base_f.0, ff.1 + base_f.1, ff.2 + base_f.2),
    }
}

/// 第一大类"旁观坐姿"：完全照抄官方 `content.py:496-510` 的
/// `sit_left` / `sit_right` 两套动画，**不是** teeview 的展示参数。
///
/// ```text
/// sit_right: body (0, +3) back_foot (12, 0, -0.1) front_foot (8, 0, -0.1)
/// sit_left : body (0, +3) back_foot (-12, 0, +0.1) front_foot (-8, 0, +0.1)
/// ```
///
/// ★ `m_Angle` 的单位是**转数**（`AnimKeyframe` 的 angle，渲染时 ×2π），和项目里
/// 所有 `ANIM_*` 轨道、`FOOT_ANGLE_*` 预烘表一致。这里曾误写成 `-36.0`（度），
/// 被 `foot_angle_index` 当作 -36 圈 clamp 到 -0.30 圈，脚被钉在最偏角度——坐姿
/// 歪掉的根因就是单位错。
///
/// 与第二大类键盘桌宠的轴对称坐姿（`skin.feet_rest`，±x、双脚伸向观众）是两套，
/// 别混用：这边两只脚在**同一侧**且都转 -0.1 圈（侧放）。
/// 第一类（游戏风格）脚是否用水平镜像变体：朝左就镜像。
///
/// 本作脚图有脚尖方向性（不像 DDNet 官方对称脚），走/跑/跳/坐朝左时若不镜像，
/// 脚尖会一直朝右（用户报的 bug）。只切 `feet_back`（= flip_h(feet_front)）这套
/// 纯水平镜像预烘表，不做 3D 旋转（那会把 64×32 脚拉成正方形）。
/// 步态相位 `kf.2` 仍按官方带符号反放，与此正交。第二大类打字坐姿走 `feet_rest`，
/// 不经此函数。
pub(super) fn feet_flip_for_dir(dir: f32) -> bool {
    dir < 0.0
}

pub(super) fn sit_pose(dir: f32) -> TeePose {
    let s = if dir < 0.0 { -1.0 } else { 1.0 };
    let base_b = ANIM_BASE.eval(0.0);
    let base_f = ANIM_BASE_FOOT.eval(0.0);
    TeePose {
        body: (base_b.0, base_b.1 + 3.0, base_b.2),
        foot_b: (12.0 * s + base_f.0, base_f.1, -0.1 * s + base_f.2),
        foot_f: (8.0 * s + base_f.0, base_f.1, -0.1 * s + base_f.2),
    }
}

/// ★ 官方握手的取图（武器 `RenderHand` / 钩锁握手共用）：DDNet `RenderHand6`
/// 恒选**未镜像**的手纹理——脚有 sit+朝左的翻转专用 quad（render.cpp tee 容器
/// 9/10 格），手没有；镜像感全靠 `CalculateHandAngle` 的旋转承担。
/// `skin.hands` 里 modular 切图约定是 "left" = 图集 (6,0) 原图、"right" = 水平
/// 镜像变体（那是给 tee 双手本体用的），曾从 "right" 取 → 武器握把手整个左右
/// 反了。皮肤缺 "left" 时回落 "right"。
fn raw_hand(skin: &PartsSkin) -> Option<&PartImage> {
    skin.hands.get("left").or_else(|| skin.hands.get("right"))
}

/// 官方 RenderHand 的握手（20 单位四方形）：平面视角直接旋转稳定源图，
/// 3D 视角仍先烘焙成 hypot 方图再进逐像素透视。`image_rotated` 返回 false 即 3D。
fn draw_official_hand(
    p: &mut paint::Painter,
    hand: &PartImage,
    hx: f32,
    hy: f32,
    angle_rad: f32,
    anim_scale: f32,
) {
    let turns = angle_rad / (2.0 * std::f32::consts::PI);
    let width = 20.0 * anim_scale;
    let height = width * hand.bmp.h as f32 / hand.bmp.w.max(1) as f32;
    let content = Rect::new(
        (hx - width / 2.0).round(),
        (hy - height / 2.0).round(),
        width,
        height,
    );
    if !p.image_rotated(&hand.bmp, content, 1.0, turns) {
        let bmp = Rc::new(rotate_bitmap(&hand.bmp, turns));
        // 旋转画布是 hypot(w,h) 正方形：按“内容 = 20 单位”反算绘制边长。
        let quad = 20.0 * anim_scale * (bmp.w as f32 / hand.bmp.w.max(1) as f32);
        p.image_live(
            &bmp,
            Rect::new((hx - quad / 2.0).round(), (hy - quad / 2.0).round(), quad, quad),
            1.0,
        );
    }
}

/// 按鼠标左/右键时，手落点从按键帽中心向指示器中心偏移的比例（2026-12-16 用户口径：
/// 手稍微偏向指示器一点，否则鼠标小的时候容易被手整个盖住）。只做位置偏移，
/// 不改变按键手形态/缩小与实际命中的键帽。
pub(super) const MOUSE_PRESS_INDICATOR_BIAS: f32 = 0.35;

impl KeyboardPetModule {
    /// 某只手静止时的基准 x（场景画布坐标）：来自皮肤 `hands` 的静置坐标。
    /// 皮肤缺该手时退回场景中线两侧的占位（仍保证左右各一只）。
    fn hand_rest_x(&self, side: usize) -> Option<f32> {
        let skin = self.skin.as_ref()?;
        let scene_w = skin.scene.0 as f32;
        let canvas_w = skin.canvas.0.max(1) as f32;
        let cx = scene_w / 2.0;
        let scale = scene_w / canvas_w;
        let key = if side == 0 { "left" } else { "right" };
        skin.hands
            .get(key)
            .map(|h| cx + (h.x - canvas_w / 2.0) * scale)
            .or(Some(if side == 0 { cx - 40.0 } else { cx + 40.0 }))
    }

    /// 可见 x 离哪只手更近（0 = 屏幕左/左手，1 = 屏幕右/右手）。
    pub(super) fn nearer_hand_x(&self, visible_x: f32) -> usize {
        let Some(left) = self.hand_rest_x(0) else {
            return 1;
        };
        let right = self.hand_rest_x(1).unwrap_or(left + 80.0);
        if (visible_x - left).abs() <= (visible_x - right).abs() {
            0
        } else {
            1
        }
    }

    /// 该手是否"正按住别的键"（操作不过来）：近手忙时让远手接手。
    fn hand_busy_with(&self, side: usize, code: Option<&str>) -> bool {
        let keys = self.hand_key.borrow();
        let down = self.hand_key_down.get();
        down[side] && keys[side].as_deref().is_some_and(|k| Some(k) != code)
    }

    /// 触发元素可见 x → 实际接手的手：必须用离触发物近的那只手；近手正按着
    /// 别的键（忙）才换远手；两只手都腾不开时仍取近手（确定性）。
    pub(super) fn pick_hand_for_x(&self, visible_x: f32, code: Option<&str>) -> usize {
        let near = self.nearer_hand_x(visible_x);
        if self.hand_busy_with(near, code) {
            let far = 1 - near;
            if !self.hand_busy_with(far, code) {
                return far;
            }
        }
        near
    }

    /// 滚轮脉冲高亮到点收走（同虚拟键盘 `sweep`）：从 `held` 里移除轮键并标脏，
    /// 下一帧恢复 idle 色；有键按住时 `next_change_ms` 已会补帧，无需额外定时。
    pub(super) fn expire_wheel_pulses(&mut self, now: f64) {
        let mut until = self.wheel_pulse_until.get();
        let mut changed = false;
        for (i, name) in ["WheelUp", "WheelDown"].iter().enumerate() {
            if until[i] != f64::NEG_INFINITY && now >= until[i] {
                until[i] = f64::NEG_INFINITY;
                if self.held.remove(*name).is_some() {
                    changed = true;
                }
            }
        }
        self.wheel_pulse_until.set(until);
        if changed {
            self.dirty.set(true);
        }
    }

    // ── 鼠标反应档位的四条判据（2026-12-20；随 gaze/hover 一起住在 tee.rs）──
    //
    // `mouse_reaction` 由 tick 每帧从 config 同步；纯光标移动的时刻 `mouse_move_ms`
    // 在 set_cursor 里总记录，这里只看"这个档位要不要理它"。

    /// 纯光标移动是否还在 [`super::MOUSE_HAND_LINGER_MS`] 活跃窗内（只读时间戳，不看档位）。
    pub(super) fn mouse_move_recent(&self) -> bool {
        self.now_ms.get() - self.mouse_move_ms.get() < super::MOUSE_HAND_LINGER_MS
    }

    /// 手的推鼠标跟随（hover）：三档都跟——只要鼠标刚动过（纯移动的减频只减眼/身/叫回）。
    pub(super) fn mouse_hand_following(&self) -> bool {
        self.mouse_move_recent()
    }

    /// 纯光标移动是否算"正在用鼠标"的工作态信号（叫回键盘/保持坐姿/续等待）：
    /// 只有完整反应档为真且鼠标刚动过。
    pub(super) fn mouse_move_recalls(&self) -> bool {
        self.mouse_reaction.get().recall_on_move() && self.mouse_move_recent()
    }

    /// 是否"正在用鼠标"的工作态：按着鼠标键（三档都是强互动），或完整反应档下光标刚动过。
    pub(super) fn mouse_work_active(&self) -> bool {
        self.mouse_button_held() || self.mouse_move_recalls()
    }

    /// 正在按的键 → 对应侧手要落的键帽中心（场景画布坐标）。
    ///
    /// 优先 `last_key`（最近按下、还按着的），否则取任一按着的键（排序取首个，保证
    /// 同帧确定性）。落点是**翻转后的可见位置**：平面路径键位按 180° 坐标翻转，3D
    /// 路径键盘绕板中心预旋转 180°——两者数学等价（板中心即场景中线），所以同一个
    /// 公式服务两条路径，`Painter` 投影时不再叠预旋转。鼠标键再加 `mouse_shift`
    /// （整组随光标的位移），手才落在鼠标件**现在**的位置上。
    pub(super) fn pressed_key_anchor(
        &self,
        kb: &board::PetBoard,
        kb_x: f32,
        kb_y: f32,
        mouse_shift: (f32, f32),
    ) -> Option<(f32, f32)> {
        self.pressed_key_anchor_filtered(kb, kb_x, kb_y, mouse_shift, true)
    }

    /// 只看**键盘键**的按下锚点：忽略鼠标件上的按键。用于「仅手部跟随」档的注视与
    /// 倾身——按鼠标键时眼睛/身体不跟过去；同时按着键盘键时仍照常看键帽/倾过去。
    pub(super) fn pressed_keyboard_anchor(
        &self,
        kb: &board::PetBoard,
        kb_x: f32,
        kb_y: f32,
        mouse_shift: (f32, f32),
    ) -> Option<(f32, f32)> {
        self.pressed_key_anchor_filtered(kb, kb_x, kb_y, mouse_shift, false)
    }

    fn pressed_key_anchor_filtered(
        &self,
        kb: &board::PetBoard,
        kb_x: f32,
        kb_y: f32,
        mouse_shift: (f32, f32),
        include_mouse: bool,
    ) -> Option<(f32, f32)> {
        let accept = |k: &board::PetKey| include_mouse || !k.role.starts_with("mouse");
        let held = |name: &str| self.held.get(name).is_some_and(|(_, n)| *n > 0);
        let mut pick: Option<&board::PetKey> = None;
        if let Some(last) = self.last_key.as_deref() {
            pick = kb
                .keys
                .iter()
                .find(|k| accept(k) && k.held_name.as_deref() == Some(last) && held(last));
        }
        if pick.is_none() {
            // last_key 失效（多键同按后松开其中一个）：从仍按着的键里按名排序取首个。
            let mut names: Vec<&String> = self
                .held
                .iter()
                .filter(|(n, (_, c))| {
                    *c > 0
                        && kb
                            .keys
                            .iter()
                            .any(|k| accept(k) && k.held_name.as_deref() == Some(n.as_str()))
                })
                .map(|(n, _)| n)
                .collect();
            names.sort();
            pick = names.first().and_then(|n| {
                kb.keys
                    .iter()
                    .find(|k| accept(k) && k.held_name.as_deref() == Some(n.as_str()))
            });
        }
        let k = pick?;
        // 180° 翻转后的键帽中心。
        let mut anchor = (
            kb_x + kb.width - (k.rect.x + k.rect.w / 2.0),
            kb_y + kb.height - (k.rect.y + k.rect.h / 2.0),
        );
        // 鼠标整组随光标轻微平移（见 `PetBoard::draw`），落点必须跟着走，
        // 否则手会按在鼠标"原来的位置"。板/键位在屏幕上是镜像 180° 的，
        // 所以局部位移 `mouse_shift` 到可见坐标要取反。
        if k.role.starts_with("mouse") {
            anchor.0 -= mouse_shift.0;
            anchor.1 -= mouse_shift.1;
        }
        Some(anchor)
    }

    /// 手推鼠标时的贴点 = **位置指示器中心**（2026-12-15 用户口径）：手平常推着
    /// 指示器走、眼睛看手位——不再用左右键帽 rect 与指示器合成（鼠标样式一变
    /// 各处计算就漂）。同一套 180° 翻转 + mouse_shift。无指示器的布局返回 None
    /// （眼睛走停留窗、手回基准位）。
    pub(super) fn mouse_anchor(
        &self,
        kb: &board::PetBoard,
        kb_x: f32,
        kb_y: f32,
        mouse_shift: (f32, f32),
    ) -> Option<(f32, f32)> {
        let i = kb.indicator.as_ref()?;
        Some((
            kb_x + kb.width - i.at.0 - mouse_shift.0,
            kb_y + kb.height - i.at.1 - mouse_shift.1,
        ))
    }

    /// 推鼠标（光标移动、未按键）的跟随位：返回 (接手的手, 指示器中心)。
    /// 手的选择与按键同一规则——离触发物（指示器中心）近的手优先，近手正按着
    /// 别的键时换远手；无指示器的布局返回 None（眼睛走停留窗、手回基准位）。
    pub(super) fn mouse_hover(
        &self,
        kb: &board::PetBoard,
        kb_x: f32,
        kb_y: f32,
        mouse_shift: (f32, f32),
    ) -> Option<(usize, (f32, f32))> {
        let anchor = self.mouse_anchor(kb, kb_x, kb_y, mouse_shift)?;
        let side = self.pick_hand_for_x(anchor.0, None);
        Some((side, anchor))
    }

    /// ★ 打字态眼睛注视目标：鼠标活跃时看鼠标件（跟手一致），否则看最近按下的键帽。
    /// 两者都返回场景画布坐标，交给调用方归一化 + 指数平滑。
    pub(super) fn gaze_anchor(
        &self,
        kb: &board::PetBoard,
        kb_x: f32,
        kb_y: f32,
        mouse_shift: (f32, f32),
    ) -> Option<(f32, f32)> {
        // ★ 优先级（用户口径 2026-12-15）："最近按了什么，哪边有信号看哪边"。
        // 键盘键是比"鼠标刚移动过(linger 1.2s)"更强的信号——移动鼠标马上停下再敲键，
        // 不该还盯着鼠标件。故：先看最近按下的**键盘键**（pressed_key_anchor，只认 held
        // 里仍按着的键帽）；只有真按着鼠标键、或压根没有键盘键信号时，才看鼠标件。
        //
        // ★ 鼠标反应档位（2026-12-20 三档定稿：仅手部跟随 / 按键时注视 / 完整反应）：
        // - 纯移动看鼠标：只有「完整反应」档；另两档鼠标怎么动都不追。
        // - 按鼠标键看鼠标：完整按键反应（按键时注视 / 完整反应）才看；
        //   仅手部跟随档按键只落手（不看不倾），但按键仍是强互动——叫回/唤醒照常走 held 其它路径。
        // - 键盘键的注视在三档都不变。
        let mode = self.mouse_reaction.get();
        let key_anchor = if mode.full_button_react() {
            self.pressed_key_anchor(kb, kb_x, kb_y, mouse_shift)
        } else {
            self.pressed_keyboard_anchor(kb, kb_x, kb_y, mouse_shift)
        };
        let mouse_pressed = self
            .held
            .iter()
            .any(|(n, (_, c))| *c > 0 && (n.starts_with("Mouse") || n == "LMB" || n == "RMB"));
        let mouse_anchor = self.mouse_anchor(kb, kb_x, kb_y, mouse_shift);
        let direct = if mouse_pressed && mode.full_button_react() {
            mouse_anchor.or(key_anchor)
        } else if key_anchor.is_some() {
            key_anchor // 键盘键信号优先（用户 2026-12-15 口径）
        } else if mode.gaze_on_move() && self.mouse_move_recent() {
            mouse_anchor // 只有完整反应档：纯移动（linger 活跃）才看鼠标件
        } else {
            None // 都没信号 → 走下面的 gaze_last 停留窗，不硬看鼠标
        };
        // ★ 目标短暂消失时（慢节奏打字间隙、鼠标瞬时静默）沿用上次目标一小段，
        // 避免眼睛回正又立刻移回、看起来眼神飘忽。窗口与手的停留窗同口径。
        let now = self.now_ms.get();
        if let Some(a) = direct {
            self.gaze_last.set(Some((a, now)));
            Some(a)
        } else {
            match self.gaze_last.get() {
                Some((a, t)) if now - t < super::HAND_KEY_LINGER_MS => Some(a),
                _ => None,
            }
        }
    }

    /// ★ 键归属哪只手（KuroCat `catEngine3d.ts:6258-6260`）。`side` 由调用方算好
    /// （鼠标活跃→1 全给右手；否则按屏幕左右半区）。在 KeyDown 时锁定归属到持久状态。
    pub(super) fn assign_hand_key(&self, code: &str, now: f64, side: usize) {
        self.hand_key.borrow_mut()[side] = Some(code.to_string());
        self.hand_key_t0.set({
            let mut t = self.hand_key_t0.get();
            t[side] = now;
            t
        });
        self.hand_key_down.set({
            let mut d = self.hand_key_down.get();
            d[side] = true;
            d
        });
    }

    /// 松开键：若某手正按着这颗键，清它的 down（KuroCat onKeyUp 6288-6289）。
    /// keyId/t0 保留 → 手在键上停留 HAND_KEY_LINGER_MS 才回基准位。
    pub(super) fn release_hand_key(&self, code: &str) {
        let keys = self.hand_key.borrow();
        let mut down = self.hand_key_down.get();
        for side in 0..2 {
            if keys[side].as_deref() == Some(code) {
                down[side] = false;
            }
        }
        self.hand_key_down.set(down);
    }

    /// ★ 双手各自落点（读事件驱动写入的持久状态，KuroCat activeForKey 口径）。
    /// 返回 [左, 右]，None=回基准位。每只手记住最近键，松开后仍停留 [`HAND_KEY_LINGER_MS`]——
    /// 交替打字时 held 常只有一颗键，只读 held 就永远只有一只手动（病根）。
    ///
    /// 鼠标键与键盘键走同一条路：MouseDown 把归属锁到离它近的手（近手忙则远手），
    /// 这里按该手记住的键名找到鼠标键帽并给落点（翻转手型 + 缩小）；推鼠标（无按键）
    /// 时无落点，手贴指示器中心的跟随位由 [`Self::mouse_hover`] 提供，不进本返回值。
    pub(super) fn hand_targets(
        &self,
        kb: &board::PetBoard,
        kb_x: f32,
        kb_y: f32,
        mouse_shift: (f32, f32),
    ) -> [Option<(f32, f32)>; 2] {
        let anchor_of = |k: &board::PetKey| {
            let mut a = (
                kb_x + kb.width - (k.rect.x + k.rect.w / 2.0),
                kb_y + kb.height - (k.rect.y + k.rect.h / 2.0),
            );
            if k.role.starts_with("mouse") {
                a.0 -= mouse_shift.0;
                a.1 -= mouse_shift.1;
            }
            // ★ 鼠标左/右键按下时手位稍向指示器中心偏：小鼠件被手一盖就看不见了。
            let click_key = matches!(
                k.code,
                crate::core::events::KeyCode::MouseLeft
                    | crate::core::events::KeyCode::MouseRight
            );
            if click_key && k.role.starts_with("mouse") {
                if let Some(ind) = kb.indicator.as_ref() {
                    let ind_pos = (
                        kb_x + kb.width - ind.at.0 - mouse_shift.0,
                        kb_y + kb.height - ind.at.1 - mouse_shift.1,
                    );
                    a.0 += (ind_pos.0 - a.0) * MOUSE_PRESS_INDICATOR_BIAS;
                    a.1 += (ind_pos.1 - a.1) * MOUSE_PRESS_INDICATOR_BIAS;
                }
            }
            a
        };
        let find = |name: &str| {
            kb.keys
                .iter()
                .find(|k| k.held_name.as_deref() == Some(name))
        };
        let now = self.now_ms.get();
        let keys = self.hand_key.borrow();
        let down = self.hand_key_down.get();
        let t0 = self.hand_key_t0.get();
        // KuroCat: activeForKey = keyId && (down || now - t0 < 0.52s)
        let active = |side: usize| {
            keys[side]
                .as_deref()
                .is_some_and(|_n| down[side] || now - t0[side] < super::HAND_KEY_LINGER_MS)
        };
        let mut result: [Option<(f32, f32)>; 2] = [None, None];
        for side in 0..2 {
            if active(side) {
                if let Some(k) = keys[side].as_deref().and_then(find) {
                    result[side] = Some(anchor_of(k));
                }
            }
        }
        result
    }

    /// 双手：**只在站定（静止/打字/按键）时出现**——手是我们与游戏的差异点，
    /// 休息态（走动/跑路/跳跃/睡眠）不画手，表现与游戏完全一致。
    /// 钩锁渲染：链条逐节平铺 + 钩头 + 官方握手（players.cpp:515-562）。
    /// 链条起点 = tee `Position`（官方渲染原点），每 24 单位一节、旋转 = angle(Dir)+π、
    /// 从钩头向人铺；握手 = `RenderHand(Position, normalize(HookPos-Pos), -π/2, (20,0))`。
    /// **画在人物之前**（官方钩先于 tee）。返回钩向单位向量（供调用方收起常驻武器）。
    pub(super) fn draw_hook(
        &self,
        p: &mut paint::Painter,
        skin: &PartsSkin,
        tee: Rect,
    ) -> Option<(f32, f32)> {
        let state = self.hook_now()?;
        let sheet = self.game_sheet()?;
        let anim_scale = tee.h / 64.0;
        // ★ 官方锚点是 tee Position，不是桌宠调整后的手中心。
        let (grip_x, grip_y) = self.tee_pos(tee);
        let since = self.now_ms.get() - state.start;

        // 三段：发射（ease-out）→ 悬挂（左右轻摆）→ 收回（钩头缩回）。
        let (progress, sway) = if since < props::HOOK_FLY_MS {
            (props::ease_out((since / props::HOOK_FLY_MS) as f32), 0.0)
        } else if since < props::HOOK_FLY_MS + props::HOOK_HANG_MS {
            let t = (since - props::HOOK_FLY_MS) as f32;
            (
                1.0,
                (t * 0.011).sin() * 8.0, // 摆动：~2.9 rad/s，幅度 8 场景 px
            )
        } else {
            let t = ((since - props::HOOK_FLY_MS - props::HOOK_HANG_MS) / props::HOOK_RETRACT_MS)
                as f32;
            (1.0 - t.clamp(0.0, 1.0), 0.0)
        };

        let target = (state.target.0 + sway, state.target.1);
        let hx = grip_x + (target.0 - grip_x) * progress;
        let hy = grip_y + (target.1 - grip_y) * progress;
        let dist = (hx - grip_x).hypot(hy - grip_y);
        if dist < 8.0 {
            // 发射起步/收回末期：距离还不够铺链。返回当前**人物朝向**作钩向占位
            // ——语义只是"钩锁进行中，武器收起"，不能用 aim_dir（那是朝键盘的
            // 斜下向量，与钩向无关）。
            return Some((self.dir.get(), 0.0));
        }
        let dir = ((hx - grip_x) / dist, (hy - grip_y) / dist);
        // ★ 官方两处方向是**相反**的，别混：
        // - 链条/钩头（players.cpp:534-539）：`Dir = normalize(Pos - HookPos)`（钩点 → 人），
        // 旋转 = `angle(Dir) + π`；链条从**钩点**向人每 24 单位铺一节。
        // - 握手（players.cpp:562）：`normalize(HookPos - Pos)`（人 → 钩）。
        // 我们统一用 `dir` = 人 → 钩，于是 `angle(-dir) + π ≡ angle(dir)`——**不加 π**。
        let turns = dir.1.atan2(dir.0) / (2.0 * std::f32::consts::PI);

        // 链条：单向直线，整条共用一次旋转结果，从钩头向人物逐节盖章（官方同款起点）。
        // quad 是官方 `QuadContainerAddSprite(-12,-8,24,16)` 的 24×16，不是 64 正方。
        let (chain_bmp, cw, ch) = super::rotate_scaled_bitmap(
            sheet.chain(),
            turns,
            (props::CHAIN_W_U + props::CHAIN_OVERLAP_U) * anim_scale,
            props::CHAIN_H_U * anim_scale,
        );
        let chain = Rc::new(chain_bmp);
        let step = props::CHAIN_SPACING_U * anim_scale;
        // 退化矩形（dest.h≤0）会让步长归零、while 永不推进——返回钩向让调用方
        // 正常收起，别把 UI 线程卡死在一次 draw 里。
        if step <= 0.0 {
            return Some(dir);
        }
        let mut f = step;
        while f < dist {
            let cx = hx - dir.0 * f;
            let cy = hy - dir.1 * f;
            // 链节每帧重烘（旋转角随摆动变）→ 走 image_live，别用指针缓存。
            p.image_live(&chain, Rect::new(cx - cw / 2.0, cy - ch / 2.0, cw, ch), 1.0);
            f += step;
        }
        // 钩头同样按官方 24×16 quad 注册（players.cpp:1111-1114）；精灵像素 64×32
        // 只是源图尺寸，官方把它压进这个 quad，不能拿像素尺寸当 quad。
        let (head_bmp, hw, hh) = super::rotate_scaled_bitmap(
            sheet.head(),
            turns,
            props::HOOK_HEAD_W_U * anim_scale,
            props::HOOK_HEAD_H_U * anim_scale,
        );
        let head = Rc::new(head_bmp);
        p.image_live(&head, Rect::new(hx - hw / 2.0, hy - hh / 2.0, hw, hh), 1.0);

        // ★ 官方 RenderHand（players.cpp:562 + CalculateHandAngle :30-41，teeview Tee.ts:190-220）：
        // Dir = normalize(HookPos - Pos)（人→钩），AngleOffset = -π/2；朝左取
        // `Angle - Offset`、朝右取 `Angle + Offset`。quad 20×20 单位。
        // 早先直接贴静止手图（那张已预烘 -75°）：既不跟钩向旋转、角度也不是官方握手角。
        // 平面视角改为直接旋转稳定源图（E2.2），3D 仍由 `draw_official_hand` 预烘。
        let hand_at = props::HAND_REACH_U + 1.0; // 官方 Dir(1) + Dir*PostRotOffset.x(20)
        let hpx = grip_x + dir.0 * hand_at * anim_scale;
        let hpy = grip_y + dir.1 * hand_at * anim_scale;
        if let Some(hand) = raw_hand(skin) {
            let angle_rad = dir.1.atan2(dir.0);
            let hand_angle = if dir.0 < 0.0 {
                angle_rad + std::f32::consts::PI / 2.0
            } else {
                angle_rad - std::f32::consts::PI / 2.0
            };
            draw_official_hand(p, hand, hpx, hpy, hand_angle, anim_scale);
        }
        Some(dir)
    }

    /// 常驻持武器（非打字态）：完全按 DDNet 官方口径摆放——武器中心 = tee `Position`
    /// （脚底中心）+ 官方 `offsetx/offsety` ... + 官方 RenderHand 握手。无挥击/枪口。
    /// `switch` 是切枪动画参数（增量角转数 + 沿朝向偏移），None = 无动画。
    pub(super) fn draw_held_weapon(
        &self,
        p: &mut paint::Painter,
        skin: &PartsSkin,
        tee: Rect,
        weapon: props::Weapon,
        switch: Option<(f32, f32, f32)>,
    ) {
        self.draw_weapon(p, skin, tee, weapon, 0.0, None, switch);
    }

    /// ★ 睡觉时的武器摆放（2026-12-12 用户定案）：三方案收起 / 侧靠后背 / 游戏持握。
    /// 本函数只负责前两种需要"摆放到身后"的方案，画在人物**之前**（被身体挡住一部分）：
    /// - 收起（Hide）：不画。
    /// - 立着靠着（Back）：所有武器统一竖直立起、枪口朝上，放在**后背**（与眼睛左右
    ///   相反侧），贴身。左右镜像随朝向。
    /// - 持握（Hold）：**不在这里画**——由 `carrying` 路径走官方 `draw_weapon`（DDNet
    ///   游戏原版持握、人坐着手里拿着武器），见 mod.rs 的 carrying 判定。
    ///   位图缓存：(方案, 武器, 朝向) 相同即复用同一张烘焙位图；换武器图集时由
    ///   ensure_skin / reload_assets 连同 game_sheet 一起作废（key 不含图集 id）。
    ///   off 单位=anim_scale；具体数值见下方常量（用户给的参考值经贴身微调）。
    pub(super) fn draw_sleep_weapon(
        &self,
        p: &mut paint::Painter,
        tee: Rect,
        mode: SleepWeapon,
    ) {
        // Hide 不画；Hold 走官方持握路径（不在这里），只处理 Back。
        if mode != SleepWeapon::Back {
            return;
        }
        let Some(sheet) = self.game_sheet() else {
            return;
        };
        let weapon = self.held_weapon.get();
        let facing_left = self.dir.get() < 0.0;
        let anim_scale = tee.h / 64.0;
        // 离屏工具：若设了覆盖角，烘焙覆盖角位图（不进缓存，一次性的）。
        let ov = self.debug_weapon_override.get();
        let (bmp, bottom_frac) = if let Some((_, _, ov_angle)) = ov {
            let b = Rc::new(rotate_bitmap(sheet.body(weapon), ov_angle));
            let f = content_bottom_frac(&b);
            (b, f)
        } else {
            let key = (mode, weapon, facing_left);
            let cached = self
                .sleep_weapon_bake
                .borrow()
                .as_ref()
                .map(|(k, b, f)| (k == &key, Rc::clone(b), *f));
            match cached {
                Some((true, b, f)) => (b, f),
                _ => {
                    let (b, f) = self.bake_sleep_weapon(&sheet, weapon, mode, facing_left);
                    *self.sleep_weapon_bake.borrow_mut() = Some((key, Rc::clone(&b), f));
                    (b, f)
                }
            }
        };
        let (pos_x, pos_y) = self.tee_pos(tee);
        let quad = weapon.visual_size() * anim_scale;
        // 横向 off（单位=anim_scale）：立着靠后在后背侧，乘 side 随朝向镜像到
        // "相对眼睛"的正确一侧。ov 离屏覆盖不走底边对齐，直接定位。
        let (wx, wy) = if let Some((ox, oy, _)) = ov {
            (pos_x + ox * anim_scale, pos_y + oy * anim_scale)
        } else {
            let side = if facing_left { -1.0 } else { 1.0 };
            // 武器中心横向偏移（乘 side 随朝向镜像）；2026-12-12 用户实测定案 -22
            // （后背侧、武器完整露出；此前 4 会压在猫正后方被挡住）。
            let ox = -22.0;
            let wx = pos_x + ox * side * anim_scale;
            // 立着靠着：武器长度各异，按"可见内容底边贴基线"定位而非中心——
            // 这样长短武器底边落在同一条线（人物坐姿底部），不再随长度高低散开。
            // bottom_frac = 底边在方图高度的比例，quad 是方图边长，故底边屏幕 y =
            // (wy - quad/2) + bottom_frac*quad；令其等于基线解出中心 wy。
            let baseline_y = pos_y + SLEEP_BACK_BASE_OFF * anim_scale;
            let wy = baseline_y + quad / 2.0 - bottom_frac * quad;
            (wx, wy)
        };
        self.debug_sleep_anchor.set((wx, wy, quad));
        p.image_live(
            &bmp,
            Rect::new(wx - quad / 2.0, wy - quad / 2.0, quad, quad),
            1.0,
        );
    }

    /// 侧靠（Back）睡眠武器位图：统一竖直、枪口朝上（恒 -0.25 圈，不分左右）；
    /// 左右镜像完全交给 flip_v，角度不取反（取反会让朝左的武器倒立，实测确认）。
    /// 同键烘一次复用，换图集时随 game_sheet 一起作废。持握(Hold)不走这里（用官方 draw_weapon）。
    fn bake_sleep_weapon(
        &self,
        sheet: &props::GameSheet,
        weapon: props::Weapon,
        mode: SleepWeapon,
        facing_left: bool,
    ) -> (Rc<RgbaBitmap>, f32) {
        let body_src = sheet.body(weapon);
        let flipped;
        let body: &RgbaBitmap = if facing_left {
            flipped = body_src.flip_v();
            &flipped
        } else {
            body_src
        };
        // 竖立枪口朝上，恒 -0.25 圈、不分左右。朝左的左右镜像由上面的 flip_v
        // 负责（flip_v 作用在水平精灵上，枪口仍在右；若这里再取反成 +0.25
        // 等于把精灵顺时针再转 90°，枪口翻到朝下 = 倒立，2026-12-12 实测确认）。
        let _ = mode; // 调用方已保证 mode==Back；保留参数以复用缓存键语义。
        let angle = -0.25;
        let bmp = Rc::new(rotate_bitmap(body, angle));
        let bottom_frac = content_bottom_frac(&bmp);
        (bmp, bottom_frac)
    }

    pub(super) fn draw_attack(&self, p: &mut paint::Painter, skin: &PartsSkin, tee: Rect) {
        let Some(state) = self.attack_now() else {
            return;
        };
        self.draw_weapon(
            p,
            skin,
            tee,
            state.weapon,
            self.now_ms.get() - state.start,
            Some(state.muzzle_frame),
            None,
        );
    }

    /// 武器绘制（官方 players.cpp:700-850 移植）。
    ///
    /// **锚点是 tee 的 `Position`（脚底中心）**，不是桌宠调整后的手中心。武器中心 =
    /// `Position + Dir*offsetx - Dir*Recoil*10`，y 再加 `offsety`；锤子单独用 attach。
    /// 这套口径下，所有武器的比例与相对位置与原版一致，不存在二次拉伸。
    /// 桌宠专属的"手落键帽"只在打字态由 `draw_tee_hands` 负责，与本函数完全隔离。
    #[allow(clippy::too_many_arguments)] // 官方 draw_weapon 口径的入参面，打包反而晦涩
    fn draw_weapon(
        &self,
        p: &mut paint::Painter,
        skin: &PartsSkin,
        tee: Rect,
        weapon: props::Weapon,
        since: f64,
        firing_frame: Option<usize>,
        switch: Option<(f32, f32, f32)>,
    ) {
        let Some(sheet) = self.game_sheet() else {
            return;
        };
        let anim_scale = tee.h / 64.0;
        let (pos_x, pos_y) = self.tee_pos(tee); // 官方 Position = 渲染原点（身体在其上 4 单位、脚在其下 10 单位）
                                                // ★ 桌宠的 Dir = 人物朝向的**水平**向量（官方 Direction 是二维瞄准向量 =
        // 鼠标位置、可带 y，见 players.cpp 的 m_aMousePos；取水平是拍板的桌宠化）。
                                                // 不能用"朝键盘"的斜下方向：那会让枪从身体下方伸出来、像叼着枪。
        let aim_x = self.dir.get();
        let aim_y = 0.0f32;
        let aim_angle = if aim_x < 0.0 {
            std::f32::consts::PI
        } else {
            0.0
        };
        let (offx, offy) = weapon.offsets();

        // ★ 官方锤子挥击（content.py:579-585 + players.cpp:677-679）：
        // attach 走 `hammer_swing` 轨道、单位**转数**、200 ms 走完
        // （LastAttackTime × HammerAnimationTimeScale(5.0)）。
        // 常态 attach = -0.10 转，正是 -126°/-54° 的来源——不是 teeview 的专属值。
        let firing = firing_frame.is_some();
        // 锤与手里剑都走 attach 挥击轨道，只是静止角与时长不同（官方 ninja_swing 500 ms）。
        // ★ 挥击轨道是**一次性**的：官方 `std::clamp(LastAttackTime*scale, 0, 1)`
        // （players.cpp:677-681），到 1 就停在末帧。`AnimTrack::eval` 为步态做
        // `rem_euclid` 回绕，直接喂时间会在 200/500 ms 后重新挥一遍——一次攻击
        // 在 620 ms 的收尾里连挥两三次，手感与游戏完全不同。
        let swing_attach = if firing {
            match weapon {
                props::Weapon::Hammer => {
                    props::ANIM_HAMMER_SWING
                        .eval(((since / props::HAMMER_SWING_MS) as f32).min(1.0))
                        .2
                }
                props::Weapon::Ninja => {
                    props::ANIM_NINJA_SWING
                        .eval(((since / props::NINJA_SWING_MS) as f32).min(1.0))
                        .2
                }
                _ => 0.0,
            }
        } else {
            match weapon {
                props::Weapon::Ninja => -0.25,
                _ => -0.10,
            }
        };
        // ★ 官方枪械后坐（players.cpp:786-790）：Recoil = sin(a·π)、a = tick/5（100 ms），
        // 位移 = -Dir × Recoil × 10 单位。锤/手里剑没有这个分支（走 attach 挥击）。
        let recoil = if firing && weapon != props::Weapon::Hammer && weapon != props::Weapon::Ninja
        {
            let a = (since / props::RECOIL_MS) as f32;
            if a < 1.0 {
                (a * std::f32::consts::PI).sin() * props::RECOIL_U
            } else {
                0.0
            }
        } else {
            0.0
        };
        // ★ 攻击收尾**不做淡出**（曾按"收武器"润色在最后 120 ms 把武器 alpha 压到 0）：
        // 到点后同一帧就由常驻武器接管（同一把、同一姿态——挥击轨道末帧 = 常态角、
        // 后坐 100 ms 后早已归零、枪口 100 ms 后已消失），淡出到 0 的下一帧又满 alpha
        // 重画，观感就是"攻击收尾时闪一下"（用户实测：拿锤子时偶尔闪）。官方武器常驻
        // 不淡出，这里也不淡。

        // ★ 官方 WeaponPosition（players.cpp:795-798 / teeview `_getWeaponAttachment`）：
        // 锚点 = tee `Position`（脚底渲染原点，不是 body 中心；我们的 `tee_pos`）。
        // 锤子特殊：朝右时 x 不偏、朝左时 x -= 4；y 恒 -20 单位 —— 所以锤子挂在**身后**。
        // 其余武器沿 Dir 走 offsetx。
        let facing_left = self.dir.get() < 0.0;
        // 旁观坐姿 = 官方 inactive：武器位置 +3、锤子角度改用写死的 100/500 rad。
        let sits = self.resting_sit();
        let reach = offx - recoil;
        // 官方 Sit 时武器随手 `WeaponPosition.y += 3`（players.cpp:711/735）——
        // 身体下沉 3，武器不跟就会悬在半空。第二大类打字坐姿不走这里。
        let sit_drop = if sits { 3.0 * anim_scale } else { 0.0 };
        let (wx, wy) = if weapon == props::Weapon::Hammer {
            let dx = if facing_left { -offx * anim_scale } else { 0.0 };
            (pos_x + dx, pos_y + offy * anim_scale + sit_drop)
        } else {
            (
                pos_x + aim_x * reach * anim_scale,
                pos_y + aim_y * reach * anim_scale + offy * anim_scale + sit_drop,
            )
        };
        // ★ 切枪动画位移（QmClient WeaponSwitchOffset）：沿朝向弹出再收回，叠加在
        // 官方武器位置上。
        let (wx, wy) = match switch {
            Some((_, dx, dy)) => (wx + dx, wy + dy),
            None => (wx, wy),
        };

        // 武器 quad（官方 players.cpp:1096-1101）：对角线 = VisualSize，等比不拉伸。
        // 平面视角直接把原始 body 交给 Canvas 旋转（补丁 101）：绘制矩形取内容比
        // (w,h)/hypot × VisualSize，其对角线正好是 VisualSize，不再每帧先烘一张
        // hypot 正方形。3D 视角仍要先烘方图再进逐像素透视 warp，单位口径不变。
        let body_src = sheet.body(weapon);
        // 官方 dir<0 用**垂直翻转**的第二个精灵变体（players.cpp:1098 `QuadsSetSubset(0,1,1,0)`；
        // teeview `getWeapon(weapon, facingLeft)` → `Canvas.flipY`）。不是水平镜像。
        // 翻转体在 GameSheet 里懒缓存，避免左向时每帧重新 flip_v（新指针也会让预缩放缓存 miss）。
        let body = if facing_left {
            sheet.body_flipped(weapon)
        } else {
            body_src
        };
        // 旋转：全部换算成**转数**交给 `rotate_bitmap`。
        //
        // - 锤子常态（players.cpp:717-719）：`-π/2 ± attach·2π` → 转数 `-0.25 ± attach`。
        // attach 常态 -0.10（=hammer_swing 的静止帧）→ -0.35 / -0.15 转 = -126° / -54°。
        // 攻击时 attach 走 hammer_swing 轨道（200 ms 挥完）。
        // - 锤子 Sit（players.cpp:727）：官方 inactive 分支用写死的 `100/500 rad`，
        // 不是 attach 角。这不是"teeview 特例"，是官方 AFK 的真实分支。
        // - 枪类（players.cpp:797）：`attach·2π + Angle`；我们 attach=0，Angle=瞄准角。
        let angle_turns = if weapon == props::Weapon::Hammer {
            if sits {
                let rad = if facing_left { 100.0f32 } else { 500.0f32 };
                rad / (2.0 * std::f32::consts::PI)
            } else {
                let sign = if facing_left { -1.0 } else { 1.0 };
                -0.25 + sign * swing_attach
            }
        } else if weapon == props::Weapon::Ninja {
            // 官方 ninja 分支（players.cpp:733-741）：`-π/2 ± attach·2π`，
            // 与锤同形；只是轨道换成 ninja_swing，且没有 sit 写死角。
            let sign = if facing_left { -1.0 } else { 1.0 };
            -0.25 + sign * swing_attach
        } else {
            aim_angle / (2.0 * std::f32::consts::PI)
        };
        // ★ 切枪动画增量角（QmClient WeaponSwitchAngle）：随缓动归零，叠加在官方角度上。
        let angle_turns = angle_turns + switch.map(|(a, _, _)| a).unwrap_or(0.0);
        let quad = weapon.visual_size() * anim_scale;
        let side = (body.w as f32).hypot(body.h as f32);
        let content = Rect::new(
            wx - quad * body.w as f32 / side / 2.0,
            wy - quad * body.h as f32 / side / 2.0,
            quad * body.w as f32 / side,
            quad * body.h as f32 / side,
        );
        // 平面视角成功；3D 视角返回 false，走下面原有的逐帧预烘 + image_live。
        if !p.image_rotated(body, content, 1.0, angle_turns) {
            let weapon_bmp = Rc::new(rotate_bitmap(body, angle_turns));
            p.image_live(
                &weapon_bmp,
                Rect::new(wx - quad / 2.0, wy - quad / 2.0, quad, quad),
                1.0,
            );
        }

        // 枪口闪光（仅 gun/shotgun）：官方时长 `muzzleduration`（content.py:101 默认
        // 5 tick = 100 ms）；位置 = 武器中心 + Dir×muzzleoffsetx，垂直方向再上抬
        // muzzleoffsety（players.cpp:836-845），沿用武器旋转角。
        // ★ alpha 按官方满帧直显：`AlphaMuzzle = mix(2,0,t)` 在 players.cpp 里**只作
        // 显隐门槛**（`if(AlphaMuzzle > 0.0f)`，:827），绘制颜色仍是块首设下的
        // `(1,1,1,Alpha)`——满 alpha 显示 100ms 后直接消失，没有淡出。曾按文档
        // 字面把 mix 当绘制 alpha 做了淡出，枪口比游戏多出一段渐隐尾巴。
        // ★ 官方次序：quad 先按 71.00×35.50 缩放，再旋转；朝左时先用垂直翻转的
        // 子集变体（players.cpp:830 QuadOffset=…+1），不是只转 180°。
        if let (Some(muzzle0), Some(frame), Some((mox, moy))) = (
            sheet.muzzle(weapon, 0),
            firing_frame,
            weapon.muzzle_offsets(),
        ) {
            let frame_bmp = sheet.muzzle(weapon, frame).unwrap_or(muzzle0);
            let t0 = weapon.fire_at();
            // ninja hadoken 是独立分支（players.cpp:762-780）：位置 = Position
            // − HadokenDir×40、旋转 = HadokenAngle、无垂直翻转变体；显示窗口是
            // `AttackTime <= 1/6 s`，不是枪口 `muzzleduration`，且整段满 alpha。
            let ninja = weapon == props::Weapon::Ninja;
            let window = if ninja {
                props::NINJA_HADOKEN_MS
            } else {
                props::MUZZLE_MS
            };
            // ★ 窗口端点符号按特效分家，不能共用一个比较符：ninja hadoken 官方是
            // `AttackTime <= 1/6 s`（players.cpp:749）**闭区间**，端点帧要画；
            // 枪口是 `AlphaMuzzle > 0` ⟺ `AttackTicksPassed < muzzleduration`
            // （:811-827）**半开区间**，到点即灭。曾共用 `<`，手里剑端点帧被砍。
            let in_window = if ninja {
                since >= t0 && since <= t0 + window
            } else {
                since >= t0 && since < t0 + window
            };
            if in_window {
                let mx = if ninja {
                    pos_x - aim_x * mox * anim_scale
                } else {
                    wx + aim_x * mox * anim_scale
                };
                let my = if ninja { pos_y } else { wy - moy * anim_scale };
                let flipped_muzzle;
                let src: &crate::core::image::RgbaBitmap = if facing_left && !ninja {
                    flipped_muzzle = frame_bmp.flip_v();
                    &flipped_muzzle
                } else {
                    frame_bmp
                };
                let (mqw, mqh) = if ninja {
                    props::ninja_muzzle_quad_size()
                } else {
                    props::muzzle_quad_size(weapon.visual_size())
                };
                let rot = if ninja {
                    aim_angle / (2.0 * std::f32::consts::PI)
                } else {
                    angle_turns
                };
                let (bmp, bw, bh) =
                    super::rotate_scaled_bitmap(src, rot, mqw * anim_scale, mqh * anim_scale);
                // gun/shotgun 与 ninja hadoken 都是满 alpha 直显（见上方注释）。
                p.image_live(
                    &Rc::new(bmp),
                    Rect::new(mx - bw / 2.0, my - bh / 2.0, bw, bh),
                    1.0,
                );
            }
        }

        // ★ 轻量弹道 · 激光射线（2026-12-12 用户拍板）：DDNet `RenderLaser`
        // （items.cpp:380+）是"枪口→命中点"的外发光+内芯双色线段。桌宠没有碰撞世界，
        // 取"枪口沿朝向打到场景边"的一条短射线、随开火窗口淡出即可，不引入弹丸实体。
        // 只在 firing 起手（前 ~MUZZLE_MS）画，和枪口闪光同拍。
        if weapon == props::Weapon::Laser && firing && since < props::MUZZLE_MS {
            let fade = 1.0 - (since / props::MUZZLE_MS) as f32;
            let (offx, offy) = weapon.offsets();
            let sx = pos_x + aim_x * (offx + 40.0) * anim_scale;
            let sy = pos_y + offy * anim_scale;
            let len = 150.0 * anim_scale;
            let ex = sx + aim_x * len;
            let ey = sy;
            // 外发光（宽、半透明） + 内芯（细、亮）。
            let mut beam = |half_w: f32, color: crate::core::color::Argb| {
                let pts = [
                    (sx, sy - half_w),
                    (ex, ey - half_w * 0.35),
                    (ex, ey + half_w * 0.35),
                    (sx, sy + half_w),
                ];
                p.fill_poly(&pts, color);
            };
            let oa = (120.0 * fade) as u8;
            let ia = (235.0 * fade) as u8;
            beam(3.2 * anim_scale, crate::core::color::Argb::new(oa, 255, 90, 120));
            beam(1.0 * anim_scale, crate::core::color::Argb::new(ia, 255, 235, 240));
        }

        // ★ 官方 RenderHand（players.cpp:53-68 + 846-848）：
        // `Angle = angle(Dir) + AngleOffset`；`HandPos = WeaponPosition + Dir
        // + Dir*PostRotOffset.x + DirY*PostRotOffset.y`；quad 20×20 单位。
        // **手必须按 Angle 旋转**（握把姿态全靠这个）；平面视角直接旋转稳定源图
        // （E2.2），3D 由 `draw_official_hand` 预烘；hammer/laser 官方无握手（hand_pose = None）。
        if let Some((angle_off, (post_x, post_y))) = weapon.hand_pose() {
            if let Some(hand) = raw_hand(skin) {
                let dir_y_sign = if aim_x < 0.0 { -1.0 } else { 1.0 };
                let dir_y = (-aim_y * dir_y_sign, aim_x * dir_y_sign);
                let hx = wx + (aim_x + aim_x * post_x + dir_y.0 * post_y) * anim_scale;
                let hy = wy + (aim_y + aim_y * post_x + dir_y.1 * post_y) * anim_scale;
                // ★ 官方 CalculateHandAngle（players.cpp:30-41）：朝右 `Angle + Offset`，
                // 朝左 `Angle - Offset`；teeview Tee.ts:202 同款。早先无条件相加，
                // 导致朝左的 gun/shotgun/grenade 握手握把姿态整个镜像反了。
                let hand_angle = if aim_x < 0.0 {
                    aim_angle - angle_off
                } else {
                    aim_angle + angle_off
                };
                // 与武器同一口径：攻击收尾不淡出（见 `draw_weapon` 顶部注释），
                // 否则武器灭了、手还悬在握把位置。
                draw_official_hand(p, hand, hx, hy, hand_angle, anim_scale);
            }
        }
    }

    /// 键盘桌宠的**双手**：打字态时双手都在身前，各自独立跟随自己的目标；待机时只有
    /// 正在播放带 hand_left/hand_right 轨道的动作（挥挥手/伸伸懒腰）才由 scene 的
    /// gesture_hands 路径调用本函数，并用 `hand_alpha` 淡入淡出（平时不画自定义爪）。
    ///
    /// ★ 移植 KuroCat（`catEngine3d.ts`）的双手逻辑：每只手有独立落点，纯打字时
    /// 按屏幕左右半区分给两只手（**双手能同时按不同键**），鼠标活跃时左手被鼠标
    /// 占用、所有按键归右手。`press_left`/`press_right` 是该手当前的落点（键帽/鼠标
    /// 可见中心），`None` = 该手回自己的基准位（静止手，竖着）。
    ///
    /// 手在落点之间用**弹簧平滑**移动（KuroCat 的 per-paw Spring），不瞬移。
    /// 第一大类（游戏风格）不调用本函数——手由 `RenderHand` 官方口径表现。
    #[allow(clippy::too_many_arguments)] // 双手姿态输入面一一对应调用点，打包反而晦涩
    pub(super) fn draw_tee_hands(
        &self,
        p: &mut paint::Painter,
        skin: &PartsSkin,
        tee: Rect,
        press_left: Option<(f32, f32)>,
        press_right: Option<(f32, f32)>,
        // 推鼠标跟随位（按手分派：离指示器近的手优先、近手忙则远手）：
        // 用**翻转手型**（与按键手同源、上下镜像手尖朝下）跟随、**不缩小**——
        // 形态固定为翻转手，只有 press_target 才触发 hand_press_flatten 缩小。
        hover: [Option<(f32, f32)>; 2],
        show: bool,
        press_flatten: f32,
        // 待机手势用的整体透明度包络（打字态恒 1）：手势前后淡入淡出，避免双手突兀弹出/消失。
        hand_alpha: f32,
    ) {
        if !show {
            return;
        }
        let scale_px = tee.w / skin.canvas.0 as f32;
        // ★ 人物比例必须同样作用于手（2026-12-09 用户实测 bug）：tee 矩形的**宽**
        // 是场景宽（恒 612），比例缩的是高（tee.h = base）。上面 scale_px 因此恒为
        // 1，手的大小/位置都不跟人物缩放——调小人物比例后出现"大人手小身子"。
        // 用 tee.h 反算人物缩放系数，统一乘进静止手的位置偏移与绘制边长。
        let pet_k = tee.h / super::TEE_BASE_PX;
        let Some(cache) = self.hand_cache(skin) else {
            return;
        };
        // 当前 Pos（和 draw_tee 共用），以及工具基准 Pos（画布 612×410 下 = (306, 0.72×410)）。
        let (pos_x, pos_y) = self.tee_pos(tee);
        let base_cx = tee.x + tee.w / 2.0;
        let base_cy = tee.y + tee.h - 5.0 * (tee.h / 64.0); // wander=0 时的 Pos.y
        let dx = pos_x - base_cx; // 走动/跳跃位移
        let dy = pos_y - base_cy;
        // 手 json 绝对坐标 → 相对基准 Pos 的偏移（画布单位 × 人物比例），再按当前 Pos 摆放。
        let rest_center = |h: &hand3d::RestHand| {
            (
                base_cx + (h.x - skin.canvas.0 as f32 / 2.0) * scale_px * pet_k + dx,
                base_cy + (h.y - skin.canvas.1 as f32 * 0.72) * scale_px * pet_k + dy,
            )
        };
        // JSON 动作的手部轨道（left/right 是 json 的手名，不是屏幕左右）。
        let mut hand_fx = self.actions.pose(self.now_ms.get());
        if let Some(punch) = self.punch_fx() {
            hand_fx.hand_left = punch[0];
            hand_fx.hand_right = punch[1];
        }
        // 统一落手：动作的位移/缩放/旋转/透明度都作用在这张手上；默认中性 = 原样。
        let put = |p: &mut paint::Painter,
                   bmp: &Rc<RgbaBitmap>,
                   (cx, cy): (f32, f32),
                    quad: f32,
                    f: actions::PartFx,
                    press_scale: f32| {
            let cx = cx + f.x;
            let cy = cy + f.y;
            // 按键/推鼠标时手掌**等比缩小**（用户口径 2026-12-15：按住即小且不变大，
            // 让出键帽高亮、看清按哪）。宽高同缩，不是压扁。平常静止手 press_scale=1。
            let w = quad * f.scale * press_scale.clamp(0.3, 1.0);
            let h = w;
            if f.rot.abs() > 0.01 {
                let (rb, rw, rh) = super::rotate_scaled_bitmap(bmp, f.rot / 360.0, w, h);
                p.image_live(
                    &Rc::new(rb),
                    Rect::new(
                        (cx - rw / 2.0).round(),
                        (cy - rh / 2.0).round(),
                        rw.round(),
                        rh.round(),
                    ),
                    f.alpha.clamp(0.0, 1.0) * hand_alpha.clamp(0.0, 1.0),
                );
            } else {
                p.image(
                    bmp,
                    Rect::new(
                        (cx - w / 2.0).round(),
                        (cy - h / 2.0).round(),
                        w.round(),
                        h.round(),
                    ),
                    f.alpha.clamp(0.0, 1.0) * hand_alpha.clamp(0.0, 1.0),
                );
            }
        };
        // 每只手独立弹簧跟随自己的目标（KuroCat per-paw Spring）。dt 取 draw 间隔并
        // 封顶（同 eye_look 口径），防止长静置后首帧一步跳位；首次直接落位不从 (0,0) 飞过来。
        let now = self.now_ms.get();
        let dt = ((now - self.hand_pos_ms.get()).clamp(0.0, 50.0) / 1000.0) as f32;
        self.hand_pos_ms.set(now);
        let draw_one = |p: &mut paint::Painter,
                        side: usize,
                        press_target: Option<(f32, f32)>,
                        hover_target: Option<(f32, f32)>,
                        rest: &hand3d::RestHand,
                        press_img: &Rc<RgbaBitmap>,
                        fx: actions::PartFx| {
            let home = rest_center(rest);
            // 按键目标优先；无按键目标时用推鼠标跟随位（静止形态贴指示器）。
            let target = press_target.or(hover_target).unwrap_or(home);
            let mut pos = self.hand_pos.borrow()[side];
            let mut vel = self.hand_vel.borrow()[side];
            // ★ 显式首次标志，不用 pos==(0,0) 猜——目标恰在原点时后者会每帧误判。
            let first = !self.hand_init.get()[side];
            if first || dt <= 0.0 {
                pos = target; // 首次 / 无时间推进：直接落位，不弹簧
                vel = (0.0, 0.0);
                let mut init = self.hand_init.get();
                init[side] = true;
                self.hand_init.set(init);
            } else {
                // 临界阻尼弹簧解析解（ω=40，约 0.1s 到位，无过冲）。用 helper 而非
                // 内联欧拉：显式欧拉在 ω=40 + 33ms 帧已接近稳定边界（dt<2/ω=50ms），
                // dt 到 50ms 就振荡发散——手会来回抖/飞出去（用户报的 bug）。
                let omega = 40.0f32;
                for axis in 0..2 {
                    let (t, p0, v0) = match axis {
                        0 => (target.0, pos.0, vel.0),
                        _ => (target.1, pos.1, vel.1),
                    };
                    let (np, nv) = crit_damped_spring_step(p0, v0, t, omega, dt);
                    if axis == 0 {
                        pos.0 = np;
                        vel.0 = nv;
                    } else {
                        pos.1 = np;
                        vel.1 = nv;
                    }
                }
            }
            self.hand_pos.borrow_mut()[side] = pos;
            self.hand_vel.borrow_mut()[side] = vel;
            // 有落点 → 按键/鼠标手（静止手上下镜像、手尖朝下）；无落点 → 静止手（竖着在基准位）。
            // ★ 推鼠标跟随也走这张翻转手（2026-12-16 用户口径：移动鼠标时手要翻过来，
            // 用通用的上下镜像手型）；只缩不缩由 press_flatten 管——悬停不缩，按下才缩。
            // ★ quad 用 canonical 基准（32px/格）× **这张手源图自身**的分辨率归一比例：
            // 不能用固定 HAND_BAKE——twintri 源图烘到 160px，tee-default 只有 32px/格，
            // 固定按 160 归一会把它缩到 1/5（用户报的"tee-default 手特别小"）。
            let bake_norm = super::modular::HAND_CANONICAL / rest.src_w.max(1.0);
            // quad × pet_k：手随人物比例缩放（见函数头部的 pet_k 推导）。
            let flipped_pose = press_target.is_some() || hover_target.is_some();
            let (bmp, quad) = if flipped_pose {
                (
                    press_img,
                    press_img.w as f32 * bake_norm * scale_px * rest.scale * pet_k,
                )
            } else {
                (
                    &rest.baked,
                    rest.baked.w as f32 * bake_norm * scale_px * rest.scale * pet_k,
                )
            };
            let flatten = if press_target.is_some() { press_flatten } else { 1.0 };
            put(p, bmp, pos, quad, fx, flatten);
        };
        let rests = [&cache.left_rest, &cache.right_rest];
        let presses = [&cache.left_press, &cache.right_press];
        // Q 弹已移除（用户口径 2026-12-15：按住即等比缩小、不变大，不再有按下回弹）。
        // 按住的缩小由 put 的 press_scale 持续表达，松开回自然尺寸。
        let fx = [hand_fx.hand_left, hand_fx.hand_right];
        for side in 0..2 {
            let target = if side == 0 { press_left } else { press_right };
            // 推鼠标跟随位按手传入：按键目标优先，无按键目标时静止形态跟随指示器。
            let hover_target = hover[side];
            draw_one(
                p,
                side,
                target,
                hover_target,
                rests[side],
                presses[side],
                fx[side],
            );
        }
    }

    /// tee 的 `Pos`（脚底中心，游戏坐标系）：摆放区底部中心 + 闲逛位移 + 跳跃抬升。
    ///
    /// `draw_tee` 与 `draw_tee_hands` 共用同一个锚点——否则跳跃/闲逛时手会留在原地，
    /// 身体动了手没动。
    pub(super) fn tee_pos(&self, dest: Rect) -> (f32, f32) {
        let anim_scale = dest.h / 64.0;
        let pos_x = dest.x + dest.w / 2.0 + self.wander_x.get() * (dest.w / 612.0);
        let mut pos_y = dest.y + dest.h - 5.0 * anim_scale;
        if self.jump_start.get() > 0.0 {
            let t = ((self.now_ms.get() - self.jump_start.get())
                / self.behavior.get().jump_duration_ms.max(1.0))
            .min(1.0) as f32;
            pos_y -= (t * (1.0 - t) * 4.0 * 30.0 * anim_scale).max(0.0);
        }
        // JSON 动作的 `char` 轨道：整体位移。挂在 Pos 上，脚/身体/手/武器/钩锁一起走，
        // 与"只动某一个部件"的轨道互不干扰。
        let (mut ax, ay) = self.actions.pose(self.now_ms.get()).char;
        let hook = self.hook_now();
        if hook.is_some() {
            // ★ 钩锁摆荡改成程序化钟摆（2026-12-09）：json 的 char.x 只是一段单向位移，
            // 无论怎么镜像都只是"被拉过去"而不是"荡过去"。这里让 x 归零，摆荡交给
            // `hook_pendulum_offset`——左右由钩点方向决定，能看见从原地荡出去再回摆。
            ax = 0.0;
        }
        let now = self.now_ms.get();
        let mut out = (pos_x + ax, pos_y + ay);
        if let Some(h) = hook {
            // 钩子还挂着：摆荡位移，并把最后的位置记下来当"落点"。
            let (sx, sy) = hook_pendulum_offset(out.0, h.target.0, now - h.start);
            self.hook_land_x.set(sx);
            out.0 += sx;
            out.1 += sy;
        } else if self.hook_land_x.get() != 0.0 {
            // ★ 钩子离手后**不复位**（用户口径 2026-12-09）：把荡到的位置并进 `wander_x`，
            // 人就站在那边继续做动作；之后走动/抽签都从新位置出发。
            let land = self.hook_land_x.get();
            let r = self.activity_range.get();
            let old = self.wander_x.get();
            let target = old + land;
            let next = if r > 0.0 { target.clamp(-r, r) } else { target };
            self.wander_x.set(next);
            // 本次调用的 pos_x 还是按旧 wander_x 算的：补上这段差值，避免这一帧闪回原处。
            out.0 += next - old;
            self.hook_land_x.set(0.0);
        }
        out
    }

    /// 实验路径（`CURSEEN_JELLY_ROT_CACHE=1`）：扁平视角下把 jelly 行走的身体/合并双眼
    /// 旋转预烘成按**物理目标尺寸**的 1:1 位图，命中后直接落物理矩形，省掉每帧的
    /// `Canvas::draw_image_rotated` 预缩放 + 旋转采样。默认关闭，未处理返回 false，
    /// 调用方逐字节走原 `image_rotated` 路径。
    fn draw_jelly_rot_cached(
        &self,
        p: &mut paint::Painter,
        src: &Rc<RgbaBitmap>,
        r: Rect,
        alpha: f32,
        angle: f32,
        kind: u8,
    ) -> bool {
        if !self.jelly_rot_on.get() || !p.is_flat() || angle.abs() <= 0.001 {
            return false;
        }
        let mapped = p.map_rect(r);
        let q = jelly_quant_turns(angle);
        let key = JellyRotKey {
            bake_key: self.bake_key(),
            src: Rc::as_ptr(src) as usize,
            kind,
            w: mapped.w.round() as u32,
            h: mapped.h.round() as u32,
            q: (q / JELLY_ROT_QUANT).round() as i32,
        };
        let bmp = self
            .jelly_rot
            .borrow_mut()
            .get_or_bake(key, src, mapped.w, mapped.h, q);
        let (cx, cy) = (mapped.x + mapped.w / 2.0, mapped.y + mapped.h / 2.0);
        p.image_physical(
            &bmp,
            Rect::new(
                cx - bmp.w as f32 / 2.0,
                cy - bmp.h as f32 / 2.0,
                bmp.w as f32,
                bmp.h as f32,
            ),
            alpha,
        );
        true
    }

    /// 是否处于「正面坐着」活动状态（`sit_front` 前置姿态）；只看时钟，不改状态。
    pub(super) fn front_sitting_at(&self, now: f64) -> bool {
        let until = self.front_sit_until.get();
        until > 0.0 && now < until
    }

    pub(super) fn front_sitting(&self) -> bool {
        self.front_sitting_at(self.now_ms.get())
    }

    /// 结束一次“动作会话”：空手只能靠 `switch_weapon` 解除，若新方案里没有这条
    /// 动作就会永久卡在空手；出拳/切枪动画起点与自动轮换锁同属会话态，一并归零。
    /// 由换方案、配方内容变化（资产重载）和桌宠停用调用。
    pub(super) fn reset_action_session(&self) {
        self.unarmed.set(false);
        self.front_sit_until.set(0.0);
        self.punch_start.set(f64::NEG_INFINITY);
        self.weapon_switch_start.set(f64::NEG_INFINITY);
        self.weapon_rot_lock_until.set(0.0);
        self.dirty.set(true);
    }

    /// 空手连环拳是否正在播放（纯 tick 也能判过期，无需依赖 draw）。
    pub(super) fn punch_active(&self) -> bool {
        let age = self.now_ms.get() - self.punch_start.get();
        age.is_finite() && (0.0..PUNCH_MS).contains(&age)
    }

    /// 空手出拳时双手的程序化关键帧（非 JSON 轨道）：
    /// 右手先出拳、左手随即接力；出拳手向屏幕前放大到约2.2倍并向本侧前上方探出，
    /// 另一只手同步缩小到约0.85倍稍向内收，形成“近大远小”的邦邦两拳。
    pub(super) fn punch_fx(&self) -> Option<[actions::PartFx; 2]> {
        if !self.punch_active() {
            return None;
        }
        let age = self.now_ms.get() - self.punch_start.get();
        let pulse = |start: f64, dur: f64| -> f32 {
            let u = (age - start) / dur;
            if (0.0..1.0).contains(&u) { (std::f32::consts::PI * u as f32).sin() } else { 0.0 }
        };
        let qr = pulse(0.0, 300.0);
        let ql = pulse(300.0, 310.0);
        let mk = |q_near: f32, q_far: f32, side: f32| {
            let scale = if q_near > 0.0 { 1.0 + 1.2 * q_near } else { 1.0 - 0.15 * q_far };
            actions::PartFx {
                x: (-24.0 * q_near + 4.0 * q_far) * side,
                y: -10.0 * q_near + 2.0 * q_far,
                rot: 0.0,
                scale,
                alpha: 1.0,
            }
        };
        // 放大的一拳沿本侧向外探出（左拳向 -x、右拳向 +x），另一只缩小的手略向中心收。
        Some([mk(ql, qr, 1.0), mk(qr, ql, -1.0)])
    }

    /// 执行一条 JSON 动作的语义部分（关键帧部分已由 `actions` 激活）。
    /// 从 mod.rs 迁来（保持父文件 <3000 行），并承载 `SitFront` 前置坐姿与手势续时。
    pub(super) fn apply_fired(&self, now: f64, f: &actions::Fired) {
        match &f.op {
            // ★ 攻击/钩锁是"离开键盘去活动"的动作：从这一刻起键盘就收起
            // （钩锁会把人带到天花板、落地还留在那边，忍者突进会真跑出去——
            // 键盘这时候留在原地纯属穿帮）。见 `free_roam` / `keyboard_visible`。
            Some(actions::Op::Attack { weapon: _ }) => {
                // ★ 开火一律用当前手上武器（2026-12-12 用户口径）：动作表里 attack
                // 条目虽带 weapon 字段（老配置兼容），但忽略它——否则抽中"attack+laser"
                // 会让拿着刀的人物瞬间变激光开火，还跳过切枪旋转。当前是什么武器就
                // 开什么火（刀突进/榴弹爆炸/激光射线），start_attack(None) 取 held_weapon。
                self.front_sit_until.set(0.0);
                if self.unarmed.get() {
                    // 空手收到“使用武器”信号：不出武器、不突进，原地正对屏幕邦邦两拳。
                    self.punch_start.set(now);
                    self.free_roam.set(false);
                } else {
                    self.start_attack(None);
                    self.free_roam.set(true);
                }
            }
            Some(actions::Op::Hook) => {
                self.front_sit_until.set(0.0);
                self.start_hook();
                self.free_roam.set(true);
            }
            Some(actions::Op::SwitchWeapon { weapon }) => {
                // 手动切枪：指定目标或有循环意义地拿下一把；立即生效并起播既有 weapon_switch 动画。
                // 锁定自动轮换一整轮（15s），否则下一 tick auto_weapon 就会把手动选择覆盖回去。
                if self.attack.borrow().is_none() && self.hook.borrow().is_none() {
                    let target = (*weapon).unwrap_or_else(|| self.held_weapon.get().next());
                    self.unarmed.set(false);
                    self.punch_start.set(f64::NEG_INFINITY);
                    self.held_weapon.set(target);
                    if self.weapon_visible_now() && self.behavior.get().weapon_switch_ms > 0.0 {
                        self.weapon_switch_start.set(now);
                    }
                    self.weapon_rot_lock_until
                        .set(now + props::WEAPON_ROTATE_MS as f64);
                    self.front_sit_until.set(0.0);
                    self.dirty.set(true);
                }
            }
            Some(actions::Op::Unarmed) => {
                // 放下武器并保持空手：停掉切枪动画、抑制自动轮换；直到 switch_weapon 重新拿起武器。
                if self.attack.borrow().is_none() && self.hook.borrow().is_none() {
                    self.unarmed.set(true);
                    self.punch_start.set(f64::NEG_INFINITY);
                    self.weapon_switch_start.set(f64::NEG_INFINITY);
                    self.front_sit_until.set(0.0);
                    self.dirty.set(true);
                }
            }
            Some(actions::Op::Emote(e)) => self.play_emote(*e),
            Some(actions::Op::Eyes { state }) => {
                let until = if f.duration_ms > 0.0 {
                    now + f.duration_ms
                } else {
                    FOREVER
                };
                *self.eye_override.borrow_mut() = Some((state.clone(), until));
            }
            Some(actions::Op::Sit) => {
                let until = if f.duration_ms > 0.0 {
                    now + f.duration_ms
                } else {
                    FOREVER
                };
                self.front_sit_until.set(0.0);
                self.force_sit_until.set(until);
                self.recover_until.set(0.0);
                self.stood_for_decision.set(false);
                self.action.set(KeyboardPetAction::Idle);
            }
            Some(actions::Op::SitFront) => {
                // 正面坐着是挥挥手/伸懒腰的前置活动（像入睡后续睡的概率门槛一样）：
                // duration_ms>0 有明确坐多久，0=FOREVER 直到输入/别的动作打断。
                let until = if f.duration_ms > 0.0 {
                    now + f.duration_ms
                } else {
                    FOREVER
                };
                self.front_sit_until.set(until);
                self.force_sit_until.set(0.0);
                self.recover_until.set(0.0);
                self.stood_for_decision.set(false);
                self.approach.set(false);
                self.jump_start.set(0.0);
                self.free_roam.set(false);
                self.action.set(KeyboardPetAction::Idle);
            }
            Some(actions::Op::Sleep) => {
                let until = if f.duration_ms > 0.0 {
                    now + f.duration_ms
                } else {
                    FOREVER
                };
                self.front_sit_until.set(0.0);
                let beh = self.behavior.get();
                self.enter_sleep(now, beh);
                self.force_sleep_until.set(until);
            }
            None => {
                // 正面坐着时触发的纯关键帧手势：把手势完整播完，别坐到一半到点站起把动作截断。
                if f.duration_ms > 0.0 && self.front_sitting_at(now) {
                    let need = now + f.duration_ms + super::STAND_MS;
                    if self.front_sit_until.get() < need {
                        self.front_sit_until.set(need);
                    }
                }
            }
        }
        if let Some(e) = f.emote {
            self.play_emote(e);
        }
        self.dirty.set(true);
    }

    pub(super) fn draw_tee(
        &self,
        p: &mut paint::Painter,
        config: &Config,
        skin: &PartsSkin,
        dest: Rect,
    ) {
        let base = dest.h; // BaseSize（画布 px；由 Painter 负责缩放）
        let anim_scale = base / 64.0;
        let sleeping = self.sleeping.get();
        // ★ 纯关键帧待机手势（挥挥手 / 伸伸懒腰）的专用呈现（2026-12-21 用户口径）：
        // 必须像"坐着、正对前方、身上不带武器"时做的动作。不能借用官方 resting_sit
        // （那是朝一侧、脚并在一侧、闭眼打盹的 AFK 姿态，还背着常驻武器）或站姿——
        // 否则叠出来的爪子悬空、背后插着锤子，非常诡异。
        // 这里改用第二大类键盘坐姿的几何：身体居中、双脚用 skin.feet_rest 轴对称放在身前、
        // 不持武器（scene 的 carrying 同步让路）、眼神看正前方（eye_dir=0）、不因 resting_sit
        // 强制闭眼；动作轨道照常叠在身体/爪子上，手势结束立刻回到正常待机。
        let gesture_sit = !sleeping
            && self.hook_now().is_none()
            && self.attack_now().is_none()
            && (self.front_sitting()
                || self.actions.active_hand_tracks().iter().any(|&on| on));
        // 空手站立/连环拳：正对屏幕、目光回中、不眯眼，仍用正常站立 Idle 身体与官方脚（不是盘腿坐姿）。
        let unarmed_front = !sleeping
            && self.unarmed.get()
            && self.action.get() == KeyboardPetAction::Idle
            && self.hook_now().is_none()
            && self.attack_now().is_none();
        // ★ 休息（睡眠/挂机）与游戏完全一致：官方 Inactive 走 `ANIM_SIT_*坐下 +
        // `m_FeetFlipped` + `EMOTE_BLINK`（players.cpp 的 Stationary&&Inactive 分支，
        // 眼睛压扁 0.15×BaseSize，render.cpp:554）。坐姿由 `resting_sit()` 判定，
        // 不换 dead 眼；未触发坐下的静止仍是站立 idle。
        // ★ 只认状态机的 `action`，不要在这里按 `held` 强制 Type：
        // 现在按键会先"走回中央"，途中状态是 Wander/Run；若绘制端看到 held 就画 Type，
        // 人物会在很远的地方就摆出轴对称坐姿（双脚朝前）——正是用户报的那个 bug。
        // `Type` 只在 `tick_approach` 走到位后才由状态机设置。
        let action = if sleeping {
            KeyboardPetAction::Idle
        } else {
            self.action.get()
        };
        let dir = self.dir.get();
        // 钩锁把人吊离键盘 → 官方 `InAir` 姿态（双脚伸起），压过站立/坐姿/打字。
        // 旁观坐姿（第一大类）：无交互够久就坐下，脚都在同一侧（teeview PoseType.Sit）。
        let pose = if self.hook_now().is_some() {
            tee_pose_in_air()
        } else if gesture_sit {
            tee_pose(KeyboardPetAction::Type, 0.0, 1.0)
        } else if unarmed_front {
            tee_pose(KeyboardPetAction::Idle, 0.0, 1.0)
        } else if self.resting_sit() {
            sit_pose(dir)
        } else {
            tee_pose(action, self.gait_phase.get() as f32, dir)
        };
        let (pos_x, pos_y) = self.tee_pos(dest);
        // JSON 动作叠加量（没有动作在播时全是中性值，下面所有公式与原来逐像素一致）。
        let fx = self.actions.pose(self.now_ms.get());
        // 坐姿 = 游戏 AFK：官方用 `EMOTE_BLINK` 闭眼（players.cpp:1044 /
        // menus_browser.cpp:1349），闭眼是把**普通眼睛压扁到 15%**（render.cpp:554），
        // 不是换 happy 之类另一张表情图——表情仍走 `expression_now` 的配置/轮换。
        let blink = if gesture_sit || unarmed_front {
            self.sleeping.get() || self.now_ms.get() < self.blink_until.get()
        } else {
            self.eyes_closed()
        };
        // QQ 弹形变快照（tick_tee 推进）：身体 / 眼睛 / 脚共享同一次缩放与旋转，
        // 眼睛用合并图单 quad 与身体一起变换，从结构上杜绝"变形时两眼裂开"。
        let jelly = self.jelly_deform.get();
        let body_scale = jelly.body_scale;
        let body_angle_turns = jelly.body_angle / (2.0 * std::f32::consts::PI);
        let feet_scale = jelly.feet_scale;
        let feet_angle_turns = jelly.feet_angle / (2.0 * std::f32::consts::PI);

        // 后脚 → 身体 → 眼睛 → 前脚（游戏顺序）；脚 quad 中心 = Pos + KF*AnimScale。
        //
        // ★ 正对画面（默认视角）走 DDNet 本体的做法：一张原始脚纹理 + 按角度旋转的
        // quad（`render.cpp:466 QuadsSetRotation`），经补丁 101 的旋转贴图 API 落到
        // tiny-skia，不再为 49 角度预烘位图（曾常驻 17.28MB）。只有 3D 视角才需要
        // 逐像素透视 warp，那种情况下才**惰性**构造预烘表——默认用户永不付这笔钱。
        let flat = p.is_flat();
        let foot_cache = if flat {
            None
        } else {
            match (skin.feet_back.as_ref(), skin.feet_front.as_ref()) {
                (Some(b), Some(f)) => {
                    let hr = skin.feet_hr.as_ref().map(|(bk, fr)| (bk, fr));
                    Some(self.foot_rot_cache(&self.bake_key(), &b.bmp, &f.bmp, hr))
                }
                _ => None,
            }
        };
        // 绘制尺寸按 canonical 比例算，变体位图只是更高分辨率的同一帧：除回 norm。
        let foot_norm = foot_cache.as_ref().map(|c| c.norm).unwrap_or(1.0);
        // 用切片而不是 `&Vec`：这只读取，`clippy::ptr_arg` 对闭包形参同样生效。
        let emit_foot = |p: &mut paint::Painter,
                         part: &PartImage,
                         hr: Option<&Rc<RgbaBitmap>>,
                         variants: Option<&[Rc<RgbaBitmap>]>,
                         kf: (f32, f32, f32),
                         f: actions::PartFx| {
            // 脚部旋转与步态共用口径：动作的 rot 往官方角度上叠加（单位圈）。
            // QQ 弹：feet_angle 同款叠加；feet_scale 非等比缩放（x/y 分别乘）。
            let angle = kf.2 + f.rot / 360.0 + feet_angle_turns;
            let cx = pos_x + kf.0 * anim_scale + f.x;
            let cy = pos_y + kf.1 * anim_scale + f.y;
            if flat && angle.abs() >= 1e-6 {
                // 原始脚图（有 HR 源用 HR，否则 canonical）+ 旋转的 quad。
                // 脚 quad 尺寸：经典 Tee6 官方脚宽 = BaseSize(64)（脚图 2:1 → 高 32）；
                // `BaseSize/2.1` 是 **Tee7(sixup)** 口径（qm_chat_avatar.h:208 的
                // `Sixup ? 64/2.1 : 64`）。本作走 Tee6 的 base×base/2，与官方一致。
                let src = hr.unwrap_or(&part.bmp);
                let (w, h) = (
                    base * f.scale * feet_scale.0,
                    base / 2.0 * f.scale * feet_scale.1,
                );
                let rect = Rect::new(
                    (cx - w / 2.0).round(),
                    (cy - h / 2.0).round(),
                    w.round(),
                    h.round(),
                );
                // 正对态必然成功；返回 false 只能是设计漂移，退回预烘路径兜底。
                if !p.image_rotated(src, rect, f.alpha, angle) {
                    p.image(src, rect, f.alpha);
                }
                return;
            }
            let (bmp, w, h) = match variants {
                Some(list) => {
                    let bmp = Rc::clone(&list[foot_angle_index(angle)]);
                    // 预旋图是正方形，按原图宽度换算回 quad 缩放，保证脚大小不因旋转变化。
                    let side = bmp.w as f32 / foot_norm * (base / part.bmp.w as f32);
                    (bmp, side, side)
                }
                None => (Rc::clone(&part.bmp), base, base / 2.0),
            };
            let (w, h) = (w * f.scale * feet_scale.0, h * f.scale * feet_scale.1);
            p.image(
                &bmp,
                Rect::new(
                    (cx - w / 2.0).round(),
                    (cy - h / 2.0).round(),
                    w.round(),
                    h.round(),
                ),
                f.alpha,
            );
        };
        // ★ 脚尖朝向：本作脚图是**有方向性的**（脚尖朝一侧），不像 DDNet 官方 tee
        // 的对称脚。官方 `m_FeetFlipped` 只在坐下置位（players.cpp:662），是因为它脚图
        // 对称、走跑无需镜像；本作若照搬，向左走时脚尖仍朝右（用户报的 bug）。
        // 故这里按 `dir` 水平镜像：走/跑/跳/坐朝左都用镜像变体，脚尖跟着朝向走。
        // 只用 `feet_back`（= `flip_h(feet_front)`）这套**纯水平镜像**预烘表，
        // 不碰 3D 旋转框架（那会把 64×32 脚拉成正方形变形）。
        // 步态相位 `kf.2` 仍按官方带符号反放（走左时相位递减），与此正交、不重复镜像。
        // 第二大类打字坐姿走 `feet_rest`，本变量不影响它。
        let flip_feet = feet_flip_for_dir(dir);
        // `feet_back` 在这套皮肤模型里是**水平镜像变体**（不是"后脚专用图"），所以
        // flip 时两只脚同时换成它；非 flip 时两只脚都用原图变体（`feet_front`）。
        // `hr` 是与该变体配套的高分辨率源：正对态直接拿它旋转，3D 态由 foot_cache 烘表。
        let feet_hr = skin.feet_hr.as_ref();
        let (back_img, front_img, back_hr, front_hr, back_rot, front_rot) = if flip_feet {
            let hr = feet_hr.map(|(bk, _)| bk);
            (
                skin.feet_back.as_ref(),
                skin.feet_back.as_ref(),
                hr,
                hr,
                foot_cache.as_ref().map(|c| c.back.as_slice()),
                foot_cache.as_ref().map(|c| c.back.as_slice()),
            )
        } else {
            let hr = feet_hr.map(|(_, fr)| fr);
            (
                skin.feet_front.as_ref(),
                skin.feet_front.as_ref(),
                hr,
                hr,
                foot_cache.as_ref().map(|c| c.front.as_slice()),
                foot_cache.as_ref().map(|c| c.front.as_slice()),
            )
        };
        // ★ 两套姿态严格分离（用户定义，勿合并）：
        // 第一大类 = 游戏风格（DDNet / teeview）：Idle/Wander/Run/Jump/攻击/钩锁/表情，
        // 脚一律走官方 `ANIM_*` 脚帧（后脚 → 身体 → 前脚，非轴对称；游戏自己的"坐"
        // 也在这些帧里，例如 ANIM_IDLE_FOOT_* 就是官方 idle）。
        // 第二大类 = 键盘桌宠：**只有坐姿**，双脚轴对称在前（`skin.feet_rest`，±x/±角度），
        // 双手轴对称在前落键帽。只有打字/鼠标联动（Type）时才属于这一类。
        // 所以 `feet_rest` 只给 Type 用——Idle 用它是把游戏姿态错当成桌宠坐姿。
        let sitting = matches!(action, KeyboardPetAction::Type) || gesture_sit;
        // 游戏 z 序：后脚画在身体之前（会被身体压住一部分）；坐姿两只脚都在身体之后。
        if !sitting {
            if let Some(img) = back_img {
                emit_foot(p, img, back_hr, back_rot, pose.foot_b, fx.foot_back);
            }
        }
        // 身体：96px 烘焙贴图整幅画成 BaseSize×BaseSize，中心 = Pos + bodyKF*AnimScale。
        //
        // ★ 别凭"96px 格子就该画 96 单位"把它乘大：DDNet 的 BaseSize 是 64，身体与脚
        // 都用同一个 BaseSize 画（脚 64px 格、身体 96px 格），所以脚天然比身体宽——
        // `temp/ddnet` 的参考渲染就是这个比例：两只脚在底部连成一片"底座"，不是
        // "身体下面挂两个小球"。乘 1.5 会让脚缩进身体里，像一张嘴。
        // ★ 皮肤 alpha 边界（官方 `WidthNormalized`）**不参与渲染 quad**：官方在
        // render.cpp:521 用固定 64 单位 quad × BodyScale 画身体，Metrics 只喂给
        // `GetRenderTeeOffsetToRenderedTee`（相机/名字偏移，render.cpp:225）。
        // teeview `_renderBody` 也是整幅 96×96 × 2/3。按 alpha 边界改 quad 反而偏离官方。
        // JSON 动作的 body 轨道：位移叠在官方关键帧上，缩放/旋转绕身体中心。
        // 旋转：平面视角由补丁 101 的 Canvas 旋转直接转源图；仅 3D 回退逐帧预烘。
        let bf = fx.body;
        // 侧身跟随手（用户口径 2026-12-15）：打字时把手偏移映射成身体小角度侧倾 +
        // 轻微水平位移，身体中心随之前倾。旋转符号：场景 x 增大（视觉右）→ 身体右倾。
        let lean = if gesture_sit || unarmed_front { 0.0 } else { self.body_lean_deg.get() };
        let lean_turns = lean / 360.0;
        // 圆球 tee 旋转看不出侧身，主要靠整体水平位移表达"朝手的方向探"（用户口径）；
        // 旋转作为装裱叠加。位移系数 1.2：lean 22° → 约 26px，肉眼可见。
        // body_cx_base = 不含侧身位移的脸部基准（身体几何基准，不再直接用作眼位）；
        // body_cx = 加了侧身位移的身体中心；眼睛跟随头部侧身也用它（2026-12-21 口径）。
        let body_cx_base = pos_x + pose.body.0 * anim_scale + bf.x;
        let body_cx = body_cx_base + lean * 1.2;
        let body_cy = pos_y + pose.body.1 * anim_scale + bf.y;
        // QQ 弹：身体非等比缩放（x/y 各乘 body_scale），旋转叠加 body_angle + 侧身。
        let body_w = base * bf.scale * body_scale.0;
        let body_h = base * bf.scale * body_scale.1;
        let body_rot = bf.rot / 360.0 + body_angle_turns + lean_turns;
        let body_rect = Rect::new(
            (body_cx - body_w / 2.0).round(),
            (body_cy - body_h / 2.0).round(),
            body_w.round(),
            body_h.round(),
        );
        if body_rot.abs() > 0.001 {
            if !self.draw_jelly_rot_cached(p, &skin.body.bmp, body_rect, bf.alpha, body_rot, 0)
                && !p.image_rotated(&skin.body.bmp, body_rect, bf.alpha, body_rot)
            {
                let (rb, rw, rh) =
                    super::rotate_scaled_bitmap(&skin.body.bmp, body_rot, body_w, body_h);
                p.image_live(
                    &Rc::new(rb),
                    Rect::new(
                        (body_cx - rw / 2.0).round(),
                        (body_cy - rh / 2.0).round(),
                        rw.round(),
                        rh.round(),
                    ),
                    bf.alpha,
                );
            }
        } else {
            p.image(&skin.body.bmp, body_rect, bf.alpha);
        }
        // 眼睛（RenderTee6 pass1 逐行对照）：单眼格 32×32 → 0.40*BaseSize 见方 quad，
        // 中心 = BodyPos ± EyeSeparation + Offset；右眼镜像（_m 贴图）；眨眼高度压 0.15*BaseSize。
        // EyeSeparation = (0.075 - 0.010*|Dir.x|) * BaseSize
        // Offset = (Dir.x*0.125, -0.05 + Dir.y*0.10) * BaseSize
        // ★ 闭眼（EMOTE_BLINK）与表情图是**正交**的两件事：官方压扁的是"当前表情"
        // 的贴图，不是强制换成 normal。睡眠/旁观坐姿的闭眼统一交给 `eyes_closed()`
        // 计算 `blink`；这里仍按配置/轮换取图。曾在这里对 sleeping 硬编码 "normal"，
        // 结果用户选了 happy/angry 眼，睡着后图变了——与定稿矛盾。
        let eye_state: String = if self.hook_now().is_some() && skin.eyes.contains_key("surprise") {
            // 钩锁悬挂：惊喜眼（桌宠 flourish，官方钩住不换表情）。
            "surprise".to_string()
        } else {
            self.expression_now(config, skin)
        };
        // 眼睛朝向（官方 RenderTee6 口径）：Offset.x = Direction.x × 0.125 × BaseSize，
        // 眼距随 |Direction| 收拢。走路/站立跟随移动方向（官方瞬变）；**打字/鼠标联动时
        // 看向注视点**——鼠标活跃时看鼠标件（手按鼠标处，跟手一致），否则看最近按下的
        // 键帽；水平取注视点相对身体中心的归一化偏移（键盘半宽约 70px 满格），垂直走
        // 官方 Direction.y 通道（键帽在身体下方 → 往下看）。没有注视点时正视前方。
        //
        // ★ 注视是**指数平滑**趋近（`EYE_LOOK_TAU_MS`），不是瞬发——用户口径
        // "眼睛要移动过去"。状态存在模块里（`eye_look`），跨帧累积；dt 取 draw
        // 间隔并封顶（`EYE_LOOK_STEP_CAP_MS`），防止长静置后的首帧一步跳到位。
        let (eye_dir, eye_dir_y) = if gesture_sit || unarmed_front {
            // 坐姿手势/空手出拳看向正前方（不沿用走动的朝向偏移）。
            (0.0, 0.0)
        } else if matches!(action, KeyboardPetAction::Type) {
            let target = skin.kb_layout.as_ref().and_then(|kb| {
                let scene = (skin.scene.0 as f32, skin.scene.1 as f32);
                let kb_x = (scene.0 - kb.width) / 2.0;
                let kb_y = scene.1 - kb.height - super::KB_BOTTOM_PAD;
                self.gaze_anchor(kb, kb_x, kb_y, self.mouse_shift())
            });
            let target = target
                .map(|(ax, ay)| {
                    (
                        ((ax - body_cx) / 70.0).clamp(-1.0, 1.0),
                        ((ay - body_cy) / 160.0).clamp(-1.0, 1.0),
                    )
                })
                .unwrap_or((0.0, 0.0));
            let now = self.now_ms.get();
            let dt =
                (now - self.eye_look_ms.get()).clamp(0.0, super::EYE_LOOK_STEP_CAP_MS) as f32;
            let k = 1.0 - (-(dt as f64) / super::EYE_LOOK_TAU_MS).exp() as f32;
            let mut cur = self.eye_look.get();
            cur.0 += (target.0 - cur.0) * k;
            cur.1 += (target.1 - cur.1) * k;
            self.eye_look.set(cur);
            self.eye_look_ms.set(now);
            cur
        } else {
            // 站立/走路：官方的 dir 瞬变。`eye_look` 冻结不清——下次进打字态
            // 从旧值继续平滑，不会跳。
            (dir, 0.0)
        };
        // JSON 动作的眼睛轨道：位移/缩放/旋转/透明度；身体淡出时眼睛一起淡出
        // （否则会剩两只"浮空的眼睛"）。
        let ef = fx.eyes;
        let eye_alpha = bf.alpha * ef.alpha;
        let off_x = eye_dir * 0.125 * base;
        // 官方 `Offset.y = (-0.05 + Direction.y * 0.10) * BaseSize`。静止/走路时桌宠的
        // Dir 纯水平（Direction.y=0，第二项不参与）；打字注视时 eye_dir_y 才喂进第二项
        // ——键帽在身体下方，往下看时眼睛沿脸下移（最大 0.05×BaseSize，官方幅度）。
        let off_y = (-0.05 + eye_dir_y * 0.10) * base;
        // ★ 眼睛与头同步（2026-12-15 用户拍板，推翻"眼睛不跟 lean"旧口径）：lean 时
        // 头部倾斜，DDNet 官方渲染里眼睛本就随整只 tee 一起转——眼睛转同一角度、
        // 随身体侧移，gaze 偏移也旋转到头部局部坐标系（否则会出现"头歪眼正"）。
        let lean_rad = lean.to_radians();
        let (off_x, off_y) = (
            off_x * lean_rad.cos() - off_y * lean_rad.sin(),
            off_x * lean_rad.sin() + off_y * lean_rad.cos(),
        );

        // ★ QQ 弹优先路径：皮肤烘好了合并双眼图 → 画**一个** quad，与身体共享
        // body_scale / body_angle。两眼的相对间距与朝向被烘死在同一张图里，任何
        // 变形（非等比缩放 + 旋转）都作用在整体上，从结构上不可能裂开。
        if let Some(pair) = skin.eyes_pair.get(eye_state.as_str()).or_else(|| skin.eyes_pair.get("normal")) {
            let quad_w = base * 0.55 * ef.scale * body_scale.0;
            let quad_h = if blink {
                base * 0.15 * ef.scale
            } else {
                base * 0.40 * ef.scale
            } * body_scale.1;
            let cx = body_cx + off_x * body_scale.0 + ef.x;
            let cy = body_cy + off_y * body_scale.1 + ef.y;
            // 眼睛转 lean 同款角度（与 body_rot 的 lean_turns 分量对齐）：
            // 头歪眼也歪，不再出现"头已侧过去、眼睛还端平"的分裂。
            let rot = ef.rot / 360.0 + body_angle_turns + lean_turns;
            let pair_rect = Rect::new(
                (cx - quad_w / 2.0).round(),
                (cy - quad_h / 2.0).round(),
                quad_w.round(),
                quad_h.round(),
            );
            if rot.abs() > 0.001 {
                if !self.draw_jelly_rot_cached(p, &pair.bmp, pair_rect, eye_alpha, rot, 1)
                    && !p.image_rotated(&pair.bmp, pair_rect, eye_alpha, rot)
                {
                    let (rb, rw, rh) =
                        super::rotate_scaled_bitmap(&pair.bmp, rot, quad_w, quad_h);
                    p.image_live(
                        &Rc::new(rb),
                        Rect::new(
                            (cx - rw / 2.0).round(),
                            (cy - rh / 2.0).round(),
                            rw.round(),
                            rh.round(),
                        ),
                        eye_alpha,
                    );
                }
            } else {
                p.image(&pair.bmp, pair_rect, eye_alpha);
            }
        } else if let (Some(eye), Some(eye_m)) = (
            skin.eyes.get(eye_state.as_str()).or_else(|| skin.eyes.get("normal")),
            skin.eyes
                .get(&format!("{}_m", eye_state))
                .or_else(|| skin.eyes.get("normal_m"))
                .or_else(|| skin.eyes.get("normal")),
        ) {
            // 回退路径（测试夹具 / 无合并图皮肤）：两只独立眼 quad。
            // ★ 与合并眼路径同口径吃 QQ 弹的 body_scale：尺寸、眼距、注视偏移都按
            // 身体的非等比形变走，否则身体被压扁时眼睛浮在外面、眼距不跟着收放。
            let quad = base * 0.40 * ef.scale * body_scale.0;
            let eh_base = if blink {
                base * 0.15 * ef.scale
            } else {
                base * 0.40 * ef.scale
            };
            let eh = eh_base * body_scale.1;
            let sep = (0.075 - 0.010 * eye_dir.abs()) * base * body_scale.0;
            for (sgn, img) in [(-1.0f32, eye), (1.0f32, eye_m)] {
                let cx = body_cx + sgn * sep + off_x * body_scale.0 + ef.x;
                let cy = body_cy + off_y * body_scale.1 + ef.y;
                let rot = ef.rot / 360.0 + body_angle_turns + lean_turns;
                let eye_rect = Rect::new(
                    (cx - quad / 2.0).round(),
                    (cy - eh / 2.0).round(),
                    quad.round(),
                    eh.round(),
                );
                if rot.abs() > 0.001 {
                    if !p.image_rotated(&img.bmp, eye_rect, eye_alpha, rot) {
                        let (rb, rw, rh) =
                            super::rotate_scaled_bitmap(&img.bmp, rot, quad, eh);
                        p.image_live(
                            &Rc::new(rb),
                            Rect::new(
                                (cx - rw / 2.0).round(),
                                (cy - rh / 2.0).round(),
                                rw.round(),
                                rh.round(),
                            ),
                            eye_alpha,
                        );
                    }
                } else {
                    p.image(&img.bmp, eye_rect, eye_alpha);
                }
            }
        }
        if sitting {
            // 第二大类（键盘桌宠）坐姿：脚按 json feet（x 已带左右符号），相对身体中心轴对称；
            // 两只脚都在身体前（坐在键盘上，脚伸向观众）。
            for fr in skin.feet_rest.values() {
                let cx = body_cx + fr.x * anim_scale;
                let cy = body_cy + fr.y * anim_scale;
                let w = fr.baked.w as f32 * fr.s * (base / fr.bmp.w as f32);
                let h = fr.baked.h as f32 * fr.s * (base / fr.bmp.w as f32);
                p.image(
                    &fr.baked,
                    Rect::new(
                        (cx - w / 2.0).round(),
                        (cy - h / 2.0).round(),
                        w.round(),
                        h.round(),
                    ),
                    1.0,
                );
            }
        } else if let Some(img) = front_img {
            emit_foot(p, img, front_hr, front_rot, pose.foot_f, fx.foot_front);
        }
    }
}
