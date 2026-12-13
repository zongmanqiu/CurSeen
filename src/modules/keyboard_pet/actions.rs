//! 数据驱动的动作表：JSON 描述「什么条件下、以多大权重、执行哪个动作、持续多久」。
//!
//! # 三层分工
//!
//! 1. **动作库**在程序里（官方原语）：`attack` / `hook` / `emote` / `eyes` / `sit` /
//!    `sleep`，以及关键帧轨道。JSON 只按名字引用，默认表现天然是官方渲染。
//! 2. **调度表**是 `behaviors/<id>.json` 的 `actions` 数组：触发条件、权重、冷却、时长。
//! 3. **关键帧**（`tracks`）留给官方没有的自定义手势；与语义动作可以同时写。
//!
//! ```json
//! "actions": [
//!   {"id":"swing", "trigger":"idle", "weight":20, "cooldown_ms":8000,
//!    "op":"attack", "weapon":"hammer"},
//!   {"id":"love", "trigger":"interval", "every_ms":9000, "weight":10,
//!    "op":"emote", "name":"hearts"},
//!   {"id":"glare", "trigger":"idle", "weight":8, "duration_ms":2500,
//!    "op":"eyes", "state":"angry"},
//!   {"id":"rest", "trigger":"idle", "after_ms":10000, "weight":6,
//!    "duration_ms":0, "op":"sit"},
//!   {"id":"nod", "trigger":"idle", "weight":4, "duration_ms":900,
//!    "tracks":{"body":[{"t":0,"y":0},{"t":0.3,"y":6},{"t":1,"y":0}]}}
//! ]
//! ```
//!
//! # 执行口径
//!
//! - **加权轮盘**：所有"当前可执行"的条目按 `weight` 累加后抽一次；`weight: 0` 永不中。
//!   没抽中也要等一个 `every_ms` 再掷，避免 500ms 心跳把低频动作变成每半秒摇骰子。
//! - **互斥**：同一时刻只播一条关键帧动作；攻击/钩锁要求"站着"（`Ctx::standing`），
//!   睡眠/坐姿先恢复再执行（恢复逻辑在 `mod.rs`，本模块只负责说"现在该做"）。
//! - **时长**：`duration_ms` 对 `eyes`/`sit`/`sleep` 是状态持续；`0` = 直到输入或下次
//!   决策。对 `attack`/`hook`/`emote` 忽略（引擎动画自带时长）；对 `tracks` 必填。
//! - 默认没有 `actions` 时动作表为空，动作叠加全中性、不额外抽签（过渡/恢复逻辑
//!   在 `mod.rs`，与本模块无关）。

use std::cell::{Cell, RefCell};
use std::path::Path;

use serde_json::Value;

use super::behavior::DEFAULT_BEHAVIOR_ID;
use super::emote::Emote;
use super::props;

/// 头顶表情的全局判定节奏（行为 JSON 顶层 `emotion` 段）：16 个 emote 条目不再各自
/// 重复 `every_ms`/`cooldown_ms`，统一继承这里的值——高级用户改一处即调全部。
/// 条目标了值则覆盖全局（兼容老配置）。整段缺失回退随包值，老方案照常能跑。
#[derive(Clone, Copy, Debug)]
struct EmotionDefaults {
    every_ms: f64,
    cooldown_ms: f64,
}

impl Default for EmotionDefaults {
    fn default() -> Self {
        Self {
            every_ms: 5_000.0,
            cooldown_ms: 10_000.0,
        }
    }
}

/// 触发方式：只有这三种，未知值整条动作丢弃（宁可不播，也不要"猜错语义"）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum TriggerKind {
    /// 站着且空闲够 `after_ms` 才判定。
    Idle,
    /// 按 `every_ms` 周期判定，不看姿态。
    Interval,
    /// 每次按键边沿判定。
    Key,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Trigger {
    pub kind: TriggerKind,
    /// Idle：进入判定前的最短空闲时间。
    pub after_ms: f64,
    /// Idle/Interval：两次判定的最小间隔（没抽中也记账）。
    pub every_ms: f64,
    /// 加权轮盘的权重（0 = 永不中）。
    pub weight: u32,
    /// 本条动作两次起播之间的间隔（从起播时刻算）。
    pub cooldown_ms: f64,
}

/// 官方动作原语（动作库在代码里，JSON 只引用名字）。
#[derive(Clone, Debug)]
pub(super) enum Op {
    /// 挥武器；`weapon: None` = 用当前常驻武器（官方自动轮换）。
    Attack { weapon: Option<props::Weapon> },
    /// 钩锁。
    Hook,
    /// 头顶表情。
    Emote(Emote),
    /// 眼睛状态覆盖（normal/angry/pain/happy/dead/surprise）。
    Eyes { state: String },
    /// 强制坐姿，直到 `duration_ms` 结束或输入打断。
    Sit,
    /// 强制睡眠，直到 `duration_ms` 结束或输入打断。
    Sleep,
}

impl Op {
    /// 攻击/钩锁是"站起来做"的动作，抽签时要求 `Ctx::standing`。
    fn needs_standing(&self) -> bool {
        matches!(self, Op::Attack { .. } | Op::Hook)
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Key {
    /// 归一化时间 [0,1]。
    pub t: f32,
    pub x: f32,
    pub y: f32,
    /// 旋转角（度，顺时针）。
    pub rot: f32,
    pub scale: f32,
    pub alpha: f32,
}

/// 一条动作的全部轨道；空轨道 = 该部件不受这条动作影响。
#[derive(Clone, Debug, Default)]
pub(super) struct Tracks {
    pub char: Vec<Key>,
    pub body: Vec<Key>,
    pub eyes: Vec<Key>,
    pub foot_back: Vec<Key>,
    pub foot_front: Vec<Key>,
    pub hand_left: Vec<Key>,
    pub hand_right: Vec<Key>,
}

impl Tracks {
    fn is_empty(&self) -> bool {
        self.char.is_empty()
            && self.body.is_empty()
            && self.eyes.is_empty()
            && self.foot_back.is_empty()
            && self.foot_front.is_empty()
            && self.hand_left.is_empty()
            && self.hand_right.is_empty()
    }
}

#[derive(Clone, Debug)]
pub(super) struct Clip {
    pub id: String,
    pub trigger: Trigger,
    /// 关键帧时长；语义动作的状态持续也用它（0 = 一直持续到输入/下次决策）。
    pub duration_ms: f64,
    /// 起播时附带的表情（关键帧动作也能顺手冒个表情）。
    pub emote: Option<Emote>,
    /// 语义动作；与 `tracks` 可以同时存在（边做手势边挥武器）。
    pub op: Option<Op>,
    pub tracks: Tracks,
}

impl Clip {
    fn has_tracks(&self) -> bool {
        !self.tracks.is_empty()
    }
}

/// 一次起播的结果：`op` 交给模块执行，关键帧动作已在 [`Actions`] 内部激活。
#[derive(Clone, Debug)]
pub(super) struct Fired {
    pub op: Option<Op>,
    pub emote: Option<Emote>,
    pub duration_ms: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct PartFx {
    pub x: f32,
    pub y: f32,
    pub rot: f32,
    pub scale: f32,
    pub alpha: f32,
}

impl PartFx {
    pub(super) const NEUTRAL: Self = Self {
        x: 0.0,
        y: 0.0,
        rot: 0.0,
        scale: 1.0,
        alpha: 1.0,
    };

    fn from_key(k: &Key) -> Self {
        Self {
            x: k.x,
            y: k.y,
            rot: k.rot,
            scale: k.scale,
            alpha: k.alpha,
        }
    }
}

/// 一帧的动作叠加量；绘制端按部件取用，未写轨道的部件保持 [`PartFx::NEUTRAL`]。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Pose {
    /// 整体位移（画布 px）：只加到 tee 的 `Position` 上，武器/手/钩锁一起走。
    pub char: (f32, f32),
    pub body: PartFx,
    pub eyes: PartFx,
    pub foot_back: PartFx,
    pub foot_front: PartFx,
    pub hand_left: PartFx,
    pub hand_right: PartFx,
}

impl Pose {
    pub(super) const NEUTRAL: Self = Self {
        char: (0.0, 0.0),
        body: PartFx::NEUTRAL,
        eyes: PartFx::NEUTRAL,
        foot_back: PartFx::NEUTRAL,
        foot_front: PartFx::NEUTRAL,
        hand_left: PartFx::NEUTRAL,
        hand_right: PartFx::NEUTRAL,
    };
}

#[derive(Clone, Copy, Debug)]
struct Active {
    idx: usize,
    start: f64,
}

/// 触发判定的外部条件（由模块按当前状态填）。
#[derive(Clone, Copy, Debug)]
pub(super) struct Ctx {
    /// 距上次键鼠活动的毫秒数。
    pub idle_ms: f64,
    /// 当前是否"站着且没有在交互"（Idle 触发的必要条件）。
    pub idle_pose: bool,
    /// 当前是否"真正站着"（不含坐姿/恢复期）：攻击/钩锁的必要条件。
    pub standing: bool,
    /// 是否允许起播（睡眠 / 恢复期 / 攻击 / 钩锁 / 关闭时为 false）。
    pub can_play: bool,
}

/// 一帧的推进结果。
pub(super) struct TickResult {
    /// 上一条关键帧动作是否在本帧收场（调用方要标脏画收尾帧）。
    pub ended: bool,
    /// 本帧新起播的动作。
    pub fired: Option<Fired>,
}

/// 动作表 + 运行态。字段用 `Cell`/`RefCell`：`tick_tee` 与 `draw` 都是 `&self`。
pub(super) struct Actions {
    clips: RefCell<Vec<Clip>>,
    active: Cell<Option<Active>>,
    /// 每条动作下一次允许判定的时间（Idle/Interval）。
    next_try: RefCell<Vec<f64>>,
    /// 每条动作上一次起播的时间（冷却判据）。
    last_fire: RefCell<Vec<f64>>,
}

impl Actions {
    pub(super) fn empty() -> Self {
        Self {
            clips: RefCell::new(Vec::new()),
            active: Cell::new(None),
            next_try: RefCell::new(Vec::new()),
            last_fire: RefCell::new(Vec::new()),
        }
    }

    /// 是否有任何动作条目。有 = 数据驱动动作表接管 `special` 抽签（单一调度器）。
    pub(super) fn has_clips(&self) -> bool {
        !self.clips.borrow().is_empty()
    }

    /// 换行为方案：整体替换动作表并把运行态清零。
    pub(super) fn replace(&self, clips: Vec<Clip>) {
        let n = clips.len();
        *self.clips.borrow_mut() = clips;
        self.active.set(None);
        self.next_try.borrow_mut().clear();
        self.next_try.borrow_mut().resize(n, 0.0);
        // 初始冷却必须"早已结束"：0.0 会让 `now >= last_fire + cooldown` 在开头几秒恒假。
        self.last_fire.borrow_mut().clear();
        self.last_fire.borrow_mut().resize(n, f64::NEG_INFINITY);
    }

    fn duration(&self, idx: usize) -> f64 {
        self.clips.borrow().get(idx).map_or(0.0, |c| c.duration_ms)
    }

    /// 是否有**关键帧动作**正在播放（状态类动作不占帧门）。
    pub(super) fn is_active(&self, now: f64) -> bool {
        self.active
            .get()
            .is_some_and(|a| now - a.start < self.duration(a.idx))
    }

    /// 推进一帧：先收场到期动作，再按加权轮盘决定是否起播。
    pub(super) fn tick(&self, now: f64, ctx: &Ctx) -> TickResult {
        let mut ended = false;
        if let Some(a) = self.active.get() {
            if now - a.start >= self.duration(a.idx) {
                self.active.set(None);
                ended = true;
            }
        }
        if self.active.get().is_some() {
            return TickResult { ended, fired: None };
        }
        let Some(fired) = self.roll(now, ctx) else {
            return TickResult { ended, fired: None };
        };
        TickResult {
            ended,
            fired: Some(fired),
        }
    }

    /// 按键边沿：只考虑 `trigger: "key"` 的动作。每次按键都是独立机会，
    /// 冷却由 `cooldown_ms` 管，不受 `every_ms` 影响。
    pub(super) fn on_key(&self, now: f64, ctx: &Ctx) -> Option<Fired> {
        if !ctx.can_play || self.active.get().is_some() {
            return None;
        }
        let mut pool: Vec<(usize, u64)> = Vec::new();
        {
            let clips = self.clips.borrow();
            let last = self.last_fire.borrow();
            for (i, c) in clips.iter().enumerate() {
                if c.trigger.kind != TriggerKind::Key || c.trigger.weight == 0 {
                    continue;
                }
                if c.op.as_ref().is_some_and(Op::needs_standing) && !ctx.standing {
                    continue;
                }
                let since = last.get(i).copied().unwrap_or(f64::NEG_INFINITY);
                if now < since + c.trigger.cooldown_ms {
                    continue;
                }
                pool.push((i, c.trigger.weight as u64));
            }
        }
        let idx = roulette(now, &pool)?;
        self.start(idx, now)
    }

    /// "如果现在允许，是否有动作该起播"——纯查询，不推进状态。
    /// 仅供测试对拍"就绪性判定"；生产路径的睡眠唤醒已改为只认真实输入，
    /// 不再用它，故标 `#[cfg(test)]` 避免生产构建 dead_code。
    #[cfg(test)]
    pub(super) fn due(&self, now: f64, ctx: &Ctx) -> bool {
        if self.active.get().is_some() {
            return false;
        }
        let clips = self.clips.borrow();
        for (i, c) in clips.iter().enumerate() {
            let t = c.trigger;
            let time_gate = match t.kind {
                TriggerKind::Idle => ctx.idle_pose && ctx.idle_ms >= t.after_ms,
                TriggerKind::Interval => true,
                TriggerKind::Key => continue,
            };
            if !time_gate || t.weight == 0 {
                continue;
            }
            if c.op.as_ref().is_some_and(Op::needs_standing) && !ctx.standing {
                continue;
            }
            let not_before = self.next_try.borrow().get(i).copied().unwrap_or(0.0);
            let since = self
                .last_fire
                .borrow()
                .get(i)
                .copied()
                .unwrap_or(f64::NEG_INFINITY);
            if not_before > now || now < since + t.cooldown_ms {
                continue;
            }
            return true;
        }
        false
    }

    /// 加权轮盘：返回本条动作；没中/没有可执行项返回 None。
    fn roll(&self, now: f64, ctx: &Ctx) -> Option<Fired> {
        if !ctx.can_play {
            return None;
        }
        let mut pool: Vec<(usize, u64)> = Vec::new();
        {
            let clips = self.clips.borrow();
            let next = self.next_try.borrow();
            let last = self.last_fire.borrow();
            for (i, c) in clips.iter().enumerate() {
                let t = c.trigger;
                let time_gate = match t.kind {
                    TriggerKind::Idle => ctx.idle_pose && ctx.idle_ms >= t.after_ms,
                    TriggerKind::Interval => true,
                    TriggerKind::Key => continue,
                };
                if !time_gate || t.weight == 0 {
                    continue;
                }
                if c.op.as_ref().is_some_and(Op::needs_standing) && !ctx.standing {
                    continue;
                }
                let not_before = next.get(i).copied().unwrap_or(0.0);
                let since = last.get(i).copied().unwrap_or(f64::NEG_INFINITY);
                if not_before > now || now < since + t.cooldown_ms {
                    continue;
                }
                pool.push((i, t.weight as u64));
            }
        }
        if pool.is_empty() {
            return None;
        }
        // 到点即记账：没抽中也要等一个 every_ms，不能每帧重掷。
        {
            let every: Vec<f64> = self
                .clips
                .borrow()
                .iter()
                .map(|c| c.trigger.every_ms.max(1.0))
                .collect();
            let mut next = self.next_try.borrow_mut();
            for &(i, _) in pool.iter() {
                if let Some(slot) = next.get_mut(i) {
                    *slot = now + every[i];
                }
            }
        }
        let idx = roulette(now, &pool)?;
        self.start(idx, now)
    }

    fn start(&self, idx: usize, now: f64) -> Option<Fired> {
        let (op, emote, has_tracks, duration_ms, id) = {
            let clips = self.clips.borrow();
            let c = clips.get(idx)?;
            (
                c.op.clone(),
                c.emote,
                c.has_tracks(),
                c.duration_ms,
                c.id.clone(),
            )
        };
        if has_tracks {
            self.active.set(Some(Active { idx, start: now }));
        }
        {
            let mut last = self.last_fire.borrow_mut();
            if let Some(slot) = last.get_mut(idx) {
                *slot = now;
            }
        }
        log::debug!("键盘桌宠动作起播：{id}");
        Some(Fired {
            op,
            emote,
            duration_ms,
        })
    }

    /// 强制收场（睡眠 / 关闭模块 / 换方案 / 转打字）。返回是否真的停掉了一条。
    pub(super) fn stop(&self) -> bool {
        let was = self.active.get().is_some();
        self.active.set(None);
        was
    }

    /// 当前帧的叠加量。没有关键帧动作在播时返回 [`Pose::NEUTRAL`]（全零 / 倍率 1）。
    pub(super) fn pose(&self, now: f64) -> Pose {
        let Some(a) = self.active.get() else {
            return Pose::NEUTRAL;
        };
        let clips = self.clips.borrow();
        let Some(c) = clips.get(a.idx) else {
            return Pose::NEUTRAL;
        };
        let p = if c.duration_ms > 0.0 {
            (((now - a.start) / c.duration_ms) as f32).clamp(0.0, 1.0)
        } else {
            1.0
        };
        Pose {
            char: sample_xy(&c.tracks.char, p),
            body: sample(&c.tracks.body, p),
            eyes: sample(&c.tracks.eyes, p),
            foot_back: sample(&c.tracks.foot_back, p),
            foot_front: sample(&c.tracks.foot_front, p),
            hand_left: sample(&c.tracks.hand_left, p),
            hand_right: sample(&c.tracks.hand_right, p),
        }
    }
}

fn roulette(now: f64, pool: &[(usize, u64)]) -> Option<usize> {
    let total: u64 = pool.iter().map(|(_, w)| *w).sum();
    if total == 0 {
        return None;
    }
    // 不能用 `roll() % total`：roll 只有 0..99，总权重超过 100 时后面的候选
    // 永远抽不到。用同一哈希的完整 64 位值对总权重取模。
    let mut r = roll_u64(now, 0) % total;
    for &(i, w) in pool {
        if r < w {
            return Some(i);
        }
        r -= w;
    }
    None
}

/// 从 `behaviors/<id>.json` 的 `actions` 数组读动作表。文件缺失、坏 JSON、
/// 没有 `actions` 都返回空表（动作是可选增强，不该让桌宠黑屏）。
pub(super) fn load(root: &Path, id: &str) -> Vec<Clip> {
    let id = if id.is_empty() {
        DEFAULT_BEHAVIOR_ID
    } else {
        id
    };
    let path = root.join("behaviors").join(format!("{id}.json"));
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    parse(&text)
}

fn parse(text: &str) -> Vec<Clip> {
    let Ok(v) = serde_json::from_str::<Value>(text) else {
        return Vec::new();
    };
    let Some(list) = v.get("actions").and_then(Value::as_array) else {
        return Vec::new();
    };
    // 顶层 emotion 段：emote 条目的 every_ms/cooldown_ms 缺省时继承它。
    let d = EmotionDefaults::default();
    let finite = |key: &str, fallback: f64| -> f64 {
        v.get("emotion")
            .and_then(|e| e.get(key))
            .and_then(Value::as_f64)
            .filter(|n| n.is_finite() && *n > 0.0)
            .unwrap_or(fallback)
    };
    let defaults = EmotionDefaults {
        every_ms: finite("every_ms", d.every_ms),
        cooldown_ms: finite("cooldown_ms", d.cooldown_ms),
    };
    list.iter().filter_map(|c| parse_clip(c, &defaults)).collect()
}

fn parse_clip(v: &Value, defaults: &EmotionDefaults) -> Option<Clip> {
    let is_emote = v.get("op").and_then(Value::as_str) == Some("emote");
    let trigger = parse_trigger(v, if is_emote { Some(defaults) } else { None })?;
    // `op` 写错名字必须整条丢弃：静默忽略会变成"抽中了一个空动作"。
    let op = if v.get("op").is_some() {
        Some(parse_op(v)?)
    } else {
        None
    };
    let tracks = v.get("tracks").map(parse_tracks).unwrap_or_default();
    if op.is_none() && tracks.is_empty() {
        return None;
    }
    let duration_ms = v
        .get("duration_ms")
        .and_then(Value::as_f64)
        .unwrap_or(0.0)
        .max(0.0);
    // 关键帧动作没有时长就没有相位，播放窗口恒空。
    if !tracks.is_empty() && duration_ms <= 0.0 {
        return None;
    }
    Some(Clip {
        id: v
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or("clip")
            .to_string(),
        trigger,
        duration_ms,
        emote: v
            .get("emote")
            .and_then(Value::as_str)
            .and_then(Emote::from_name),
        op,
        tracks,
    })
}

fn parse_op(v: &Value) -> Option<Op> {
    match v.get("op")?.as_str()? {
        "attack" => Some(Op::Attack {
            weapon: v
                .get("weapon")
                .and_then(Value::as_str)
                .and_then(props::weapon_from_name),
        }),
        "hook" => Some(Op::Hook),
        "emote" => Some(Op::Emote(Emote::from_name(v.get("name")?.as_str()?)?)),
        "eyes" => Some(Op::Eyes {
            state: v.get("state")?.as_str()?.to_string(),
        }),
        "sit" => Some(Op::Sit),
        "sleep" => Some(Op::Sleep),
        _ => None,
    }
}

fn parse_trigger(action: &Value, emote_defaults: Option<&EmotionDefaults>) -> Option<Trigger> {
    let kind = match action.get("trigger")?.as_str()? {
        "idle" => TriggerKind::Idle,
        "interval" => TriggerKind::Interval,
        "key" => TriggerKind::Key,
        _ => return None,
    };
    let num = |key: &str, default: f64| -> f64 {
        action.get(key).and_then(Value::as_f64).unwrap_or(default)
    };
    let default_every = if kind == TriggerKind::Interval {
        5000.0
    } else {
        3000.0
    };
    // emote 条目缺省时继承顶层 emotion 段（老配置的显式值仍优先、照常生效）。
    let (every_fallback, cooldown_fallback) = match emote_defaults {
        Some(d) => (d.every_ms, d.cooldown_ms),
        None => (default_every, 0.0),
    };
    Some(Trigger {
        kind,
        after_ms: num("after_ms", 0.0).max(0.0),
        every_ms: num("every_ms", every_fallback).max(1.0),
        weight: action
            .get("weight")
            .and_then(Value::as_u64)
            .unwrap_or(100)
            .min(10_000) as u32,
        cooldown_ms: num("cooldown_ms", cooldown_fallback).max(0.0),
    })
}

fn parse_tracks(v: &Value) -> Tracks {
    let parse = |name: &str| -> Vec<Key> {
        let Some(arr) = v.get(name).and_then(Value::as_array) else {
            return Vec::new();
        };
        let mut keys: Vec<Key> = arr.iter().filter_map(parse_key).collect();
        // 关键帧按 t 排序：JSON 是人写的，手滑写反不能让它静默失效。
        keys.sort_by(|a, b| a.t.total_cmp(&b.t));
        keys
    };
    Tracks {
        char: parse("char"),
        body: parse("body"),
        eyes: parse("eyes"),
        foot_back: parse("foot_back"),
        foot_front: parse("foot_front"),
        hand_left: parse("hand_left"),
        hand_right: parse("hand_right"),
    }
}

fn parse_key(v: &Value) -> Option<Key> {
    let num = |key: &str, default: f32| -> f32 {
        v.get(key)
            .and_then(Value::as_f64)
            // 非有限值（手填 1e307 → as f32 = inf）必须过滤：inf 坐标会污染姿态
            // 与包围盒计算（2026-12-12 复核 P3-5）。
            .filter(|x| x.is_finite())
            .map_or(default, |x| x as f32)
    };
    Some(Key {
        t: v.get("t").and_then(Value::as_f64)? as f32,
        x: num("x", 0.0),
        y: num("y", 0.0),
        rot: num("rot", 0.0),
        // 旋转/缩放预烘会按目标尺寸分配位图；外部 JSON 的超大 scale 必须在这里
        // 夹住，否则一次异常配置就能触发巨额分配/OOM。
        scale: num("scale", 1.0).clamp(0.0, 8.0),
        alpha: num("alpha", 1.0).clamp(0.0, 1.0),
    })
}

fn sample(keys: &[Key], p: f32) -> PartFx {
    if keys.is_empty() {
        return PartFx::NEUTRAL;
    }
    let first = keys[0];
    if p <= first.t {
        return PartFx::from_key(&first);
    }
    for w in keys.windows(2) {
        let (a, b) = (w[0], w[1]);
        if p >= a.t && p <= b.t {
            let span = b.t - a.t;
            let f = if span > 1e-6 { (p - a.t) / span } else { 0.0 };
            return mix(a, b, f);
        }
    }
    PartFx::from_key(&keys[keys.len() - 1])
}

fn sample_xy(keys: &[Key], p: f32) -> (f32, f32) {
    let fx = sample(keys, p);
    (fx.x, fx.y)
}

fn mix(a: Key, b: Key, f: f32) -> PartFx {
    let lerp = |x: f32, y: f32| x + (y - x) * f;
    PartFx {
        x: lerp(a.x, b.x),
        y: lerp(a.y, b.y),
        rot: lerp(a.rot, b.rot),
        scale: lerp(a.scale, b.scale),
        alpha: lerp(a.alpha, b.alpha),
    }
}

/// 确定性伪随机：同一毫秒与 salt 恒得同一结果。不引入 `rand` 依赖。
/// `pub(super)` 供行为强度表的符号抽签复用（同模块的确定性随机源口径）。
pub(super) fn roll_u64(now: f64, salt: usize) -> u64 {
    let mut x =
        (now.max(0.0) as u64).wrapping_add((salt as u64 + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15));
    x ^= x >> 33;
    x = x.wrapping_mul(0xFF51_AFD7_ED55_8CCD);
    x ^= x >> 33;
    x
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"
    {
      "actions": [
        {
          "id": "nod",
          "trigger": "idle",
          "after_ms": 1000,
          "every_ms": 500,
          "weight": 100,
          "cooldown_ms": 2000,
          "duration_ms": 100,
          "emote": "hearts",
          "tracks": {"body": [{"t": 1.0, "y": 8}, {"t": 0.0, "y": 0}]}
        },
        {
          "id": "tap",
          "trigger": "key",
          "weight": 100,
          "duration_ms": 50,
          "tracks": {"hand_left": [{"t": 0, "x": -4}, {"t": 1, "x": 0}]}
        }
      ]
    }
    "#;

    fn ctx() -> Ctx {
        Ctx {
            idle_ms: 10_000.0,
            idle_pose: true,
            standing: true,
            can_play: true,
        }
    }

    #[test]
    fn shipped_behavior_has_mood_action_clips() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/KeyboardPet");
        let clips = load(&root, "");
        // calm 现在配了 emote 权重池（心情符号随机触发）+ 攻击/钩锁（单一调度器接管）。
        assert!(!clips.is_empty(), "随包 default.json 应带 actions 权重池");
        assert!(
            clips.iter().any(|c| matches!(c.op, Some(Op::Emote(_)))),
            "应含 emote 心情符号条目"
        );
        assert!(
            clips.iter().any(|c| matches!(c.op, Some(Op::Attack { .. })))
                && clips.iter().any(|c| matches!(c.op, Some(Op::Hook))),
            "攻击/钩锁应迁进 actions（单一调度器接管，替代 special 抽签）"
        );
        // 心情符号池覆盖全部 16 种官方符号（用户反馈"看一分钟就那几个"）。
        let emote_names: Vec<Emote> = clips
            .iter()
            .filter_map(|c| match c.op {
                Some(Op::Emote(e)) => Some(e),
                _ => None,
            })
            .collect();
        assert_eq!(
            emote_names.len(),
            Emote::ALL.len(),
            "emote 池应覆盖全部 16 种符号（含重复则数量不符）"
        );
        for (e, name, _, _) in Emote::ALL {
            assert!(
                emote_names.contains(&e),
                "符号 {name} 应在权重池里"
            );
        }
    }

    #[test]
    fn parses_clips_and_sorts_keyframes() {
        let clips = parse(SAMPLE);
        assert_eq!(clips.len(), 2);
        let nod = &clips[0];
        assert_eq!(nod.id, "nod");
        assert_eq!(nod.trigger.kind, TriggerKind::Idle);
        assert_eq!(nod.trigger.after_ms, 1000.0);
        assert_eq!(nod.trigger.weight, 100);
        assert_eq!(nod.duration_ms, 100.0);
        assert_eq!(nod.emote, Some(Emote::Hearts));
        assert_eq!(nod.tracks.body[0].t, 0.0);
        assert_eq!(nod.tracks.body[1].y, 8.0);
        assert_eq!(clips[1].trigger.kind, TriggerKind::Key);
    }

    #[test]
    fn parses_semantic_ops() {
        let clips = parse(
            r#"{"actions":[
                {"trigger":"idle","weight":5,"op":"attack","weapon":"gun"},
                {"trigger":"idle","weight":5,"op":"hook"},
                {"trigger":"interval","weight":5,"op":"emote","name":"hearts"},
                {"trigger":"idle","weight":5,"duration_ms":2500,"op":"eyes","state":"angry"},
                {"trigger":"idle","weight":5,"duration_ms":0,"op":"sit"},
                {"trigger":"idle","weight":5,"op":"sleep"}
            ]}"#,
        );
        assert_eq!(clips.len(), 6);
        assert!(matches!(
            clips[0].op,
            Some(Op::Attack {
                weapon: Some(props::Weapon::Gun)
            })
        ));
        assert!(matches!(clips[1].op, Some(Op::Hook)));
        assert!(matches!(clips[2].op, Some(Op::Emote(Emote::Hearts))));
        assert!(matches!(clips[3].op, Some(Op::Eyes { .. })));
        assert!(matches!(clips[4].op, Some(Op::Sit)));
        assert!(matches!(clips[5].op, Some(Op::Sleep)));
    }

    #[test]
    fn malformed_or_empty_actions_are_dropped() {
        let clips = parse(
            r#"{"actions":[
                {"trigger":"dance","duration_ms":100,"tracks":{"body":[{"t":0}]}},
                {"trigger":"idle","tracks":{"body":[{"t":0}]}},
                {"trigger":"idle","duration_ms":100},
                {"trigger":"idle","duration_ms":100,"tracks":{}},
                {"trigger":"idle","op":"nope","duration_ms":100},
                {"trigger":"idle","op":"emote","name":"nope"},
                {"trigger":"idle","tracks":{"body":[{"t":0}]}}
            ]}"#,
        );
        assert!(clips.is_empty());
        assert!(parse("not json").is_empty());
        assert!(parse(r#"{"schema":1}"#).is_empty());
    }

    #[test]
    fn keyframe_sampling_interpolates_and_clamps() {
        let keys = [
            Key {
                t: 0.0,
                x: 0.0,
                y: 0.0,
                rot: 0.0,
                scale: 1.0,
                alpha: 1.0,
            },
            Key {
                t: 1.0,
                x: 10.0,
                y: -10.0,
                rot: 90.0,
                scale: 2.0,
                alpha: 0.0,
            },
        ];
        let at = sample(&keys, 0.5);
        assert!((at.x - 5.0).abs() < 1e-4);
        assert!((at.y + 5.0).abs() < 1e-4);
        assert!((at.rot - 45.0).abs() < 1e-4);
        assert!((at.scale - 1.5).abs() < 1e-4);
        assert!((at.alpha - 0.5).abs() < 1e-4);
        assert_eq!(sample(&keys, -1.0).x, 0.0);
        assert_eq!(sample(&keys, 2.0).x, 10.0);
        assert_eq!(sample(&[], 0.5), PartFx::NEUTRAL);
    }

    #[test]
    fn idle_trigger_needs_idle_pose_and_after_ms() {
        let a = Actions::empty();
        a.replace(parse(SAMPLE));
        let mut c = ctx();
        c.idle_pose = false;
        assert!(a.tick(50_000.0, &c).fired.is_none(), "不在站立态不触发");
        c.idle_pose = true;
        c.idle_ms = 500.0;
        assert!(
            a.tick(50_000.0, &c).fired.is_none(),
            "空闲不足 after_ms 不触发"
        );
        c.idle_ms = 2000.0;
        let fired = a.tick(50_000.0, &c).fired.expect("满足条件应起播");
        assert!(fired.op.is_none(), "nod 是纯关键帧动作");
        assert_eq!(fired.emote, Some(Emote::Hearts));
        assert!(a.is_active(50_050.0));
        assert!(!a.is_active(50_150.0), "超过时长自动视为结束");
        assert!(!a.tick(50_060.0, &c).fired.is_some(), "播放中不叠加新动作");
    }

    #[test]
    fn cooldown_blocks_replay_until_it_elapses() {
        let a = Actions::empty();
        a.replace(parse(SAMPLE));
        let c = ctx();
        assert!(a.tick(0.0, &c).fired.is_some());
        assert!(a.tick(100.0, &c).ended, "到期收场");
        assert!(a.tick(200.0, &c).fired.is_none(), "冷却内不重复");
        assert!(a.tick(2100.0, &c).fired.is_some(), "冷却结束应再次起播");
    }

    /// ★ 表情全局间隔（2026-12-12）：emote 条目不写 every_ms/cooldown_ms 时继承顶层
    /// emotion 段；改一处即调全部；条目显式值优先（兼容老配置）；非 emote 条目不吃全局值。
    #[test]
    fn emote_clips_inherit_global_emotion_interval() {
        let json = r#"{"emotion":{"every_ms":10000,"cooldown_ms":12000},
            "actions":[
              {"id":"e1","trigger":"interval","weight":100,"op":"emote","name":"hearts"},
              {"id":"e2","trigger":"interval","every_ms":100,"cooldown_ms":200,"weight":100,"op":"emote","name":"music"}
            ]}"#;
        let clips = parse(json);
        assert_eq!(clips.len(), 2);
        // e1 没写 → 继承全局
        assert_eq!(clips[0].trigger.every_ms, 10000.0, "emote 缺省应继承全局 every_ms");
        assert_eq!(clips[0].trigger.cooldown_ms, 12000.0, "emote 缺省应继承全局 cooldown_ms");
        // e2 显式写 → 覆盖全局
        assert_eq!(clips[1].trigger.every_ms, 100.0, "条目显式 every_ms 应覆盖全局");
        assert_eq!(clips[1].trigger.cooldown_ms, 200.0, "条目显式 cooldown_ms 应覆盖全局");
    }

    #[test]
    fn non_emote_clips_ignore_global_emotion_interval() {
        let json = r#"{"emotion":{"every_ms":10000,"cooldown_ms":12000},
            "actions":[
              {"id":"atk","trigger":"idle","weight":100,"cooldown_ms":8000,"op":"attack"}
            ]}"#;
        let clips = parse(json);
        assert_eq!(clips.len(), 1);
        assert_eq!(clips[0].trigger.cooldown_ms, 8000.0, "非 emote 条目不吃全局 cooldown");
    }

    /// 随包 default.json 的 emote 条目已去掉间隔字段，须靠顶层 emotion 段拿到 5000/10000。
    #[test]
    fn shipped_emotes_get_interval_from_global_section() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/KeyboardPet");
        let clips = load(&root, "");
        let emotes: Vec<_> = clips.iter().filter(|c| matches!(c.op, Some(Op::Emote(_)))).collect();
        assert_eq!(emotes.len(), 16, "随包 16 个间隔表情");
        for c in emotes {
            assert_eq!(c.trigger.every_ms, 5000.0, "emote {} 应继承全局 5000", c.id);
        }
    }

    #[test]
    fn roulette_can_reach_later_items_when_total_weight_exceeds_100() {
        let pool = [(0usize, 100u64), (1usize, 100u64)];
        let mut seen = [false; 2];
        // 遍历多个时间哈希；旧实现的 r 恒 <100，因此永远只会返回 0。
        for i in 0..512 {
            if let Some(idx) = roulette(i as f64, &pool) {
                seen[idx] = true;
            }
        }
        assert!(seen[0], "第一个候选应可抽中");
        assert!(seen[1], "总权重 200 时第二个候选也必须可达");
    }

    #[test]
    fn extreme_keyframe_scale_is_bounded() {
        let clips = parse(
            r#"{"actions":[{"trigger":"idle","duration_ms":1000,
                "tracks":{"body":[{"t":0,"scale":1e30}]}}]}"#,
        );
        let scale = clips[0].tracks.body[0].scale;
        assert!(scale.is_finite());
        assert!(scale <= 8.0, "异常 scale 不得进入位图分配：{scale}");
    }

    #[test]
    fn weight_zero_never_fires() {
        let a = Actions::empty();
        a.replace(parse(
            r#"{"actions":[{"trigger":"interval","every_ms":1,"weight":0,
                "duration_ms":100,"tracks":{"body":[{"t":0,"y":1}]}}]}"#,
        ));
        let mut c = ctx();
        c.standing = false;
        for i in 0..100 {
            assert!(
                a.tick(i as f64 * 10.0, &c).fired.is_none(),
                "weight=0 永不触发"
            );
        }
    }

    #[test]
    fn attack_requires_standing() {
        let a = Actions::empty();
        a.replace(parse(
            r#"{"actions":[{"trigger":"interval","every_ms":1,"weight":100,
                "op":"attack","weapon":"hammer"}]}"#,
        ));
        let mut c = ctx();
        c.standing = false;
        assert!(a.tick(0.0, &c).fired.is_none(), "坐着/走着不抽攻击");
        c.standing = true;
        assert!(a.tick(0.0, &c).fired.is_some());
    }

    #[test]
    fn key_trigger_fires_only_on_key_edges() {
        let a = Actions::empty();
        a.replace(parse(
            r#"{"actions":[{"trigger":"key","weight":100,"duration_ms":50,
                "tracks":{"hand_left":[{"t":0,"x":-4},{"t":1,"x":0}]}}]}"#,
        ));
        let c = ctx();
        assert!(a.tick(9_999.0, &c).fired.is_none(), "普通帧不处理 key 触发");
        assert!(a.on_key(9_999.0, &c).is_some(), "按键边沿应触发");
        assert!(a.is_active(10_000.0));
        assert!(a.on_key(10_010.0, &c).is_none(), "播放中不再接受新触发");
    }

    #[test]
    fn pose_is_neutral_when_idle_and_follows_keyframes_when_playing() {
        let a = Actions::empty();
        assert_eq!(a.pose(0.0), Pose::NEUTRAL);
        a.replace(parse(SAMPLE));
        let c = ctx();
        assert!(a.tick(0.0, &c).fired.is_some());
        assert_eq!(a.pose(0.0).body.y, 0.0);
        assert!((a.pose(50.0).body.y - 4.0).abs() < 1e-4);
        assert!((a.pose(100.0).body.y - 8.0).abs() < 1e-4);
    }

    /// ★ 方向2 摆荡可动性：hook clip 带 char 关键帧 + duration_ms 时，pose() 在
    /// 中段应给出明显位移（人真的荡过去），起播为 0、结束回 0。若忘了 duration_ms，
    /// pose 恒采末帧 x=0，摆荡不会发生——此测试钉死。
    #[test]
    fn hook_swing_tracks_produce_real_displacement() {
        let a = Actions::empty();
        a.replace(parse(
            r#"{"actions":[
                {"id":"hk","trigger":"idle","weight":4,"duration_ms":1600,"op":"hook",
                 "tracks":{"char":[{"t":0,"x":0,"y":0},{"t":0.2,"x":0,"y":0},
                 {"t":0.55,"x":28,"y":-10},{"t":1,"x":0,"y":0}]}}
            ]}"#,
        ));
        assert!(a.tick(0.0, &ctx()).fired.is_some());
        assert!(
            a.pose(0.0).char.0.abs() < 1e-4,
            "起播应在原点（钩飞行中，人未动）"
        );
        let mid = a.pose(880.0); // 1600 * 0.55 = 摆荡峰值
        assert!(mid.char.0 > 20.0, "摆荡中段应向右荡出明显位移：{:?}", mid.char);
        assert!(mid.char.1 < -5.0, "被钩拉起时人应略上移：{:?}", mid.char);
        let end = a.pose(1600.0);
        assert!(end.char.0.abs() < 1e-4, "摆荡结束应回原位");
    }

    #[test]
    fn stop_clears_active_clip() {
        let a = Actions::empty();
        a.replace(parse(SAMPLE));
        assert!(a.tick(0.0, &ctx()).fired.is_some());
        assert!(a.stop());
        assert!(!a.is_active(1.0));
    }

    #[test]
    fn due_reports_eligible_action_without_starting_it() {
        let a = Actions::empty();
        a.replace(parse(SAMPLE));
        let c = ctx();
        assert!(a.due(0.0, &c));
        assert!(!a.is_active(0.0), "due 只查询不起播");
    }
}
