//! 键盘桌宠的**行为方案**：只描述「什么条件下执行什么动作」，动作库本身在程序里。
//!
//! 与 DDNet 的分工一致：`CAnimState` 的关键帧（坐/走/跑/跳）是引擎，方案只调
//! 抽签概率、速度、往返范围、眨眼/睡眠间隔。所有 px 以 canonical 画布（612×410）
//! 为单位，与 PNG 分辨率和窗口缩放无关（见 `modular.rs` 的 32px/格口径）。

use std::path::Path;

use super::actions;
use super::emote::Emote;

/// 缺省行为方案 id（配置空串时回退它，和皮肤/布局三级回落同口径）。
/// 随包方案文件已统一命名 `behaviors/default.json`。
pub(super) const DEFAULT_BEHAVIOR_ID: &str = "default";

/// 入睡时武器摆放模式（`sleep.weapon`）：`random` = 收起/背上/游戏持握三方案随机；
/// 固定值 = 每觉都用同一方案。连续睡觉（醒来后无输入又睡）延续上一觉方案。
/// 第三方案正式名 `hold`（游戏原版持握睡着）；旧名 `ground`/`lean` 兼容、仍指向它。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SleepWeaponMode {
    Random,
    Hide,
    Back,
    Hold,
}

/// 一档「情绪强度」：每秒操作次数落在 `[min_cps, max_cps)` 时命中，从 `emotes`
/// 里按权重抽一枚官方符号（名字见 `emote::Emote::ALL`）。
#[derive(Clone, Debug, PartialEq)]
pub(super) struct EmotionLevel {
    pub intensity: u32,
    pub min_cps: f64,
    /// `None` = 无上限（最高档）。
    pub max_cps: Option<f64>,
    /// 符号名 + 权重（同一档内的相对概率）。
    pub emotes: Vec<(String, u32)>,
}

/// 打字/点击频率 → 情绪强度 → 表情符号的配置（数据驱动，写进 `behaviors/<id>.json`
/// 的 `typing_emotion` 段）。
///
/// - `window_ms`：统计窗口（毫秒），窗口内操作数 ÷ 窗口秒数 = 每秒操作数 cps。
/// - `cooldown_ms`：两次触发的最小间隔（毫秒），防止连续打字刷屏。2026-12-20 默认
///   3000 → **10000**（用户反馈按键时表情太频繁）。
/// - `escalate_min_gap_ms`：强度升级时的最短提前量（毫秒，默认 **3000**）。旧逻辑只要
///   强度档上升就完全无视冷却、可在一次连击里连冒 4~5 个表情；现在升级最早也要距上次
///   表情这么久，超过完整 `cooldown_ms` 后才按普通冷却重新允许（同档不提前）。
/// - `neighbor_spill`：邻近强度档的概率（0..1）；命中时改从 intensity±1 的档抽符号，
///   让情绪表达更自然（如强度 5 偶尔冒出强度 4 的"吃力"脸）。
/// - `levels`：按 `min_cps` 升序的强度档；判定取**第一个**命中的档。
#[derive(Clone, Debug, PartialEq)]
pub(super) struct TypingEmotion {
    pub window_ms: f64,
    pub cooldown_ms: f64,
    pub escalate_min_gap_ms: f64,
    pub neighbor_spill: f64,
    pub levels: Vec<EmotionLevel>,
}

/// 随包默认强度表（JSON 缺 `typing_emotion` 段时回退它，老方案文件照常能跑）。
/// 阈值单位：每秒操作次数（键盘 + 鼠标左右键合计）。
impl Default for TypingEmotion {
    fn default() -> Self {
        let lv = |intensity, min_cps, max_cps, emotes: &[(&str, u32)]| EmotionLevel {
            intensity,
            min_cps,
            max_cps,
            emotes: emotes
                .iter()
                .map(|(n, w)| ((*n).to_string(), *w))
                .collect(),
        };
        Self {
            window_ms: 1_000.0,
            cooldown_ms: 10_000.0,
            escalate_min_gap_ms: 3_000.0,
            neighbor_spill: 0.25,
            levels: vec![
                lv(1, 0.0, Some(2.0), &[("zzz", 5), ("dotdot", 3), ("drop", 2)]),
                lv(2, 2.0, Some(3.5), &[("hearts", 5), ("music", 4), ("eyes", 3)]),
                lv(
                    3,
                    3.5,
                    Some(5.0),
                    &[("exclamation", 4), ("question", 3), ("ghost", 2), ("wtf", 2)],
                ),
                lv(4, 5.0, Some(6.0), &[("oop", 5), ("sorry", 4)]),
                lv(
                    5,
                    6.0,
                    None,
                    // ★ r2c0 sushi 这枚在素材里是「红色怒气」符号，用户眼里的愤怒代表；
                    // 给最高权重，让高强度时最常见到它（其余三枚是深灰恶魔/爆炸/骂人）。
                    &[("sushi", 8), ("deviltee", 3), ("splattee", 2), ("zomg", 2)],
                ),
            ],
        }
    }
}

impl EmotionLevel {
    /// cps 是否落在本档 `[min_cps, max_cps)`。
    fn matches(&self, cps: f64) -> bool {
        cps >= self.min_cps && self.max_cps.map_or(true, |hi| cps < hi)
    }

    /// 该档是否含合法符号（名字能对应官方 16 枚之一）。
    fn has_valid_emote(&self) -> bool {
        self.emotes
            .iter()
            .any(|(n, _)| Emote::from_name(n).is_some())
    }
}

impl TypingEmotion {
    /// 按 cps 找命中档的下标；没有有效档（全空/阈值错乱）返回 None。
    fn level_index(&self, cps: f64) -> Option<usize> {
        self.levels
            .iter()
            .enumerate()
            .find(|(_, l)| l.matches(cps) && l.has_valid_emote())
            .map(|(i, _)| i)
    }

    /// 按 cps 命中强度档并抽一枚符号，返回 `(符号, 强度)`。
    ///
    /// `rng` 是确定性随机源（u64）：低 32 位做档内加权抽签，高位判邻档溢出
    /// 与方向。邻档命中时从 `intensity±1` 的相邻档抽，边界不越界；概率由
    /// `neighbor_spill` 控制（0 = 永不溢出，1 = 必溢出）。
    pub(super) fn pick(&self, cps: f64, rng: u64) -> Option<(Emote, u32)> {
        let mut idx = self.level_index(cps)?;
        let spill = (rng >> 40) as f64 / (1u64 << 24) as f64;
        if spill < self.neighbor_spill && self.levels.len() > 1 {
            let dir = if (rng >> 39) & 1 == 0 { -1isize } else { 1 };
            let cand = idx as isize + dir;
            // 邻档溢出前校验候选档里真的有合法符号（2026-12-12 复核 P3-6）：
            // 跳进全空档会让 total==0 整轮返回 None——本档明明有符号却不出表情。
            if cand >= 0
                && (cand as usize) < self.levels.len()
                && self.levels[cand as usize].has_valid_emote()
            {
                idx = cand as usize;
            }
        }
        let level = &self.levels[idx];
        let total: u64 = level.emotes.iter().map(|(_, w)| *w as u64).sum();
        if total == 0 {
            return None;
        }
        let mut r = rng % total;
        for (name, w) in &level.emotes {
            if r < *w as u64 {
                return Emote::from_name(name).map(|e| (e, level.intensity));
            }
            r -= *w as u64;
        }
        None
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Behavior {
    pub wander_range: f64,
    pub walk_speed: f64,
    pub walk_period: f64,
    pub run_speed: f64,
    pub run_period: f64,
    pub decide_min_ms: f64,
    pub decide_span_ms: f64,
    /// 抽到 Idle（站着发呆）后的停留时长（毫秒）：走到某处停下、发呆这么久再继续抽签。
    /// 与普通决策间隔分开——普通 1.8~3.5s 太短，看着像"一直在走"；发呆要几秒才明显。
    pub idle_hold_min_ms: f64,
    pub idle_hold_span_ms: f64,
    /// 抽签四段概率（wander / run / idle / jump），不必和为 100——按累计阈值判定。
    pub wander_chance: u32,
    pub run_chance: u32,
    pub idle_chance: u32,
    /// 抽到 Idle 后**允许坐下**的概率（0..100，0=永不坐、100=每次 Idle 都坐）。
    /// 坐下不再由 idle_chance 间接绑死：走动间隙抽到 Idle 时按此概率掷一次，
    /// 没掷中则站着待机（`resting_sit` 为 false）。打字坐姿/睡眠/JSON 强制坐姿不受影响。
    pub sit_chance: u32,
    /// 武器攻击抽签概率（special 组；0 = 关闭）。只在站立（Idle）时生效。
    pub attack_chance: u32,
    /// 钩锁抽签概率（special 组；0 = 关闭）。只在站立（Idle）时生效。
    pub hook_chance: u32,
    /// 跳跃抽签概率（jump.chance；旧口径里是"剩余段全归跳"，现在显式入抽签）。
    pub jump_chance: u32,
    pub jump_duration_ms: f64,
    pub blink_min_gap_ms: f64,
    pub blink_span_ms: f64,
    pub blink_duration_ms: f64,
    /// 空闲多久入睡（毫秒）。★ 2026-12-12 起不再作为计时器入睡的阈值——入睡改为
    /// 活动抽签池里的概率事件（见 `sleep_chance`）；此字段仅保留兼容老配置读取。
    pub sleep_after_ms: f64,
    /// 睡中每多久冒一枚官方 zzz 表情（毫秒）。
    pub sleep_zzz_every_ms: f64,
    /// 睡中冒够几枚 zzz 就自动醒来活动（0 = 无限睡，老行为）。
    /// 防"一次睡到天荒地老"：冒够就醒来，起来活动一阵，之后想睡再睡。
    pub sleep_max_zzz: u32,
    /// 自动醒来后的清醒期（毫秒）：期间即便没输入也不立刻回睡，给"起来活动"留时间。
    pub sleep_wake_rest_ms: f64,
    /// 入睡时武器摆放：random（收起/背上/斜靠身侧随机）/ hide / back / lean（ground 为老别名）。
    pub sleep_weapon: SleepWeaponMode,
    /// 入睡概率权重（与 wander_chance 同池，每轮活动抽签里占的份数；0 = 永不主动入睡）。
    /// 2026-12-12：入睡改为活动事件，不再靠空闲计时器。
    pub sleep_chance: u32,
    /// 连续打盹上限：冒够 zzz 自动醒后无输入、又抽中入睡时最多再续几次（出厂 3）。
    /// 达到上限后本轮强制起来活动、不续睡；真实键鼠输入会清零连睡计数。
    pub sleep_streak_max: u32,
    /// 连睡窗口内的入睡权重倍率（百分比整数，200 = 醒后无输入时入睡权重翻倍，出厂 200）。
    pub sleep_streak_boost_pct: u32,
    /// 切枪动画时长（毫秒，0 = 关闭）：换枪瞬间武器旋转 `rotation_deg` 度随缓动归零、沿朝向弹出再收回。
    pub weapon_switch_ms: f64,
    /// 切枪动画旋转角（度，出厂 180；QmClient 默认 360，本作改温和）。
    pub weapon_switch_rotation_deg: f64,
    /// 切枪动画沿朝向弹出的距离（canonical px）。
    pub weapon_switch_distance: f64,
}

impl Behavior {
    /// 活动抽签池的总权重（走/跑/待机/攻击/钩锁/跳/睡；不含动作表）。
    /// 总权重为 0 且 `actions` 为空 = **纯数据定义的"仅打字/不活动"方案**：
    /// 只保留打字与活动等待，停手后回到原地休息，不再抽任何活动。旧版靠 JSON 的
    /// `typing_only:true` 让引擎恒交互——那会让 `wander_wait_sec` 失效，已废止。
    pub(super) fn activity_weight(&self) -> u64 {
        self.wander_chance as u64
            + self.run_chance as u64
            + self.idle_chance as u64
            + self.attack_chance as u64
            + self.hook_chance as u64
            + self.jump_chance as u64
            + self.sleep_chance as u64
    }
}

impl Default for Behavior {
    fn default() -> Self {
        Self {
            wander_range: 90.0,
            walk_speed: 55.0,
            walk_period: 37.0,
            run_speed: 110.0,
            run_period: 55.0,
            decide_min_ms: 1800.0,
            decide_span_ms: 1700.0,
            idle_hold_min_ms: 3000.0,
            idle_hold_span_ms: 2000.0,
            wander_chance: 45,
            run_chance: 10,
            idle_chance: 25,
            sit_chance: 20,
            attack_chance: 0,
            hook_chance: 0,
            jump_chance: 20,
            jump_duration_ms: 600.0,
            blink_min_gap_ms: 2500.0,
            blink_span_ms: 2500.0,
            blink_duration_ms: 150.0,
            sleep_after_ms: 30_000.0,
            sleep_zzz_every_ms: 5_000.0,
            sleep_max_zzz: 3,
            sleep_wake_rest_ms: 8_000.0,
            sleep_weapon: SleepWeaponMode::Random,
            sleep_chance: 12,
            sleep_streak_max: 3,
            sleep_streak_boost_pct: 200,
            weapon_switch_ms: 350.0,
            weapon_switch_rotation_deg: 180.0,
            weapon_switch_distance: 40.0,
        }
    }
}

/// 从 `behaviors/<id>.json` 读方案。字段缺失回退 [`Behavior::default()`]，
/// 文件不存在或损坏也回退（行为方案是"可调项"，不该让桌宠因坏配置黑屏）。
pub(super) fn load(root: &Path, id: &str) -> Behavior {
    let id = if id.is_empty() {
        DEFAULT_BEHAVIOR_ID
    } else {
        id
    };
    if !actions::readable_asset_id(id) {
        log::warn!("键盘桌宠行为方案名非法（按缺省回落）：{id}");
        return Behavior::default();
    }
    let path = root.join("behaviors").join(format!("{id}.json"));
    let Ok(text) = std::fs::read_to_string(path) else {
        return Behavior::default();
    };
    let Ok(parsed) = serde_json::from_str::<serde_json::Value>(&text) else {
        return Behavior::default();
    };
    // 极简配方只写权重；其它调度参数继承 based_on 指向的基础方案。
    let base = if actions::recipe_base(&parsed) == Some("default")
        || actions::recipe_base(&parsed).is_some()
    {
        actions::read_behavior_value(root, actions::recipe_base(&parsed).unwrap_or("default"))
    } else {
        None
    };
    let v = base.as_ref().unwrap_or(&parsed);
    let get_f = |group: &str, key: &str, default: f64| -> f64 {
        v.get(group)
            .and_then(|g| g.get(key))
            .and_then(|x| x.as_f64())
            .filter(|x| x.is_finite() && *x >= 0.0)
            .unwrap_or(default)
            // 异常超大值会进入决策加法/取模；夹到对动画无意义但安全的范围。
            .min(3_600_000.0)
    };
    let get_u = |group: &str, key: &str, default: u32| -> u32 {
        v.get(group)
            .and_then(|g| g.get(key))
            .and_then(|x| x.as_u64())
            .unwrap_or(default as u64)
            .min(10_000) as u32
    };
    let d = Behavior::default();
    Behavior {
        wander_range: get_f("wander", "range_px", d.wander_range),
        walk_speed: get_f("wander", "walk_speed", d.walk_speed),
        walk_period: get_f("wander", "walk_period_px", d.walk_period),
        run_speed: get_f("wander", "run_speed", d.run_speed),
        run_period: get_f("wander", "run_period_px", d.run_period),
        decide_min_ms: get_f("wander", "decide_min_ms", d.decide_min_ms),
        decide_span_ms: get_f("wander", "decide_span_ms", d.decide_span_ms),
        idle_hold_min_ms: get_f("wander", "idle_hold_min_ms", d.idle_hold_min_ms),
        idle_hold_span_ms: get_f("wander", "idle_hold_span_ms", d.idle_hold_span_ms),
        wander_chance: get_u("wander", "wander_chance", d.wander_chance),
        run_chance: get_u("wander", "run_chance", d.run_chance),
        idle_chance: get_u("wander", "idle_chance", d.idle_chance),
        sit_chance: get_u("wander", "sit_chance", d.sit_chance).min(100),
        attack_chance: get_u("special", "attack_chance", d.attack_chance),
        hook_chance: get_u("special", "hook_chance", d.hook_chance),
        jump_chance: get_u("jump", "chance", d.jump_chance),
        jump_duration_ms: get_f("jump", "duration_ms", d.jump_duration_ms),
        blink_min_gap_ms: get_f("blink", "min_gap_ms", d.blink_min_gap_ms),
        blink_span_ms: get_f("blink", "span_ms", d.blink_span_ms),
        blink_duration_ms: get_f("blink", "duration_ms", d.blink_duration_ms),
        // 新结构 sleep.after_ms 优先；老配置的顶层 sleep_after_ms 仍认（兼容）。
        sleep_after_ms: {
            let nested = v
                .get("sleep")
                .and_then(|g| g.get("after_ms"))
                .and_then(|x| x.as_f64());
            match nested {
                Some(x) if x.is_finite() && x >= 0.0 => x.min(3_600_000.0),
                _ => v
                    .get("sleep_after_ms")
                    .and_then(|x| x.as_f64())
                    .filter(|x| x.is_finite() && *x >= 0.0)
                    .unwrap_or(d.sleep_after_ms)
                    .min(3_600_000.0),
            }
        },
        sleep_zzz_every_ms: get_f("sleep", "zzz_every_ms", d.sleep_zzz_every_ms).max(500.0),
        sleep_max_zzz: get_u("sleep", "max_zzz", d.sleep_max_zzz),
        sleep_wake_rest_ms: get_f("sleep", "wake_rest_ms", d.sleep_wake_rest_ms),
        // sleep.weapon：random/hide/back/hold（ground、lean 老别名）；缺省或未知值回落 random。
        sleep_weapon: match v
            .get("sleep")
            .and_then(|g| g.get("weapon"))
            .and_then(|x| x.as_str())
        {
            Some("hide") => SleepWeaponMode::Hide,
            Some("back") => SleepWeaponMode::Back,
            Some("hold") | Some("lean") | Some("ground") => SleepWeaponMode::Hold,
            _ => SleepWeaponMode::Random,
        },
        sleep_chance: get_u("sleep", "chance", d.sleep_chance).min(100),
        sleep_streak_max: get_u("sleep", "streak_max", d.sleep_streak_max).min(10),
        sleep_streak_boost_pct: get_u("sleep", "streak_boost_pct", d.sleep_streak_boost_pct)
            .clamp(100, 1000),
        // weapon_switch：换枪动画（QmClient 同款）。ms=0 关闭；角度/距离给异常大值时夹住。
        weapon_switch_ms: get_f("weapon_switch", "ms", d.weapon_switch_ms).min(2_000.0),
        weapon_switch_rotation_deg: get_f(
            "weapon_switch",
            "rotation_deg",
            d.weapon_switch_rotation_deg,
        )
        .min(1_440.0),
        weapon_switch_distance: get_f("weapon_switch", "distance", d.weapon_switch_distance)
            .min(200.0),
    }
}

/// 从同一个 `behaviors/<id>.json` 读 `typing_emotion` 段。整段缺失/损坏回退
/// [`TypingEmotion::default()`]；单字段缺失或损坏只回退该字段，让方案文件可以
/// 只覆盖想改的档位。所有数值都做有限性 + 范围校验，异常值不进运行时。
pub(super) fn load_typing_emotion(root: &Path, id: &str) -> TypingEmotion {
    let id = if id.is_empty() {
        DEFAULT_BEHAVIOR_ID
    } else {
        id
    };
    let d = TypingEmotion::default();
    if !actions::readable_asset_id(id) {
        log::warn!("键盘桌宠行为方案名非法（按缺省回落 typing_emotion）：{id}");
        return d;
    }
    let path = root.join("behaviors").join(format!("{id}.json"));
    let Ok(text) = std::fs::read_to_string(path) else {
        return d;
    };
    let Ok(parsed) = serde_json::from_str::<serde_json::Value>(&text) else {
        return d;
    };
    let base = if actions::recipe_base(&parsed).is_some() {
        actions::read_behavior_value(root, actions::recipe_base(&parsed).unwrap_or("default"))
    } else {
        None
    };
    let v = base.as_ref().unwrap_or(&parsed);
    let Some(sec) = v.get("typing_emotion") else {
        return d;
    };
    let finite = |x: Option<f64>| x.filter(|n| n.is_finite());
    let window_ms = finite(sec.get("window_ms").and_then(|x| x.as_f64()))
        .filter(|n| *n >= 100.0)
        .unwrap_or(d.window_ms)
        .min(3_600_000.0);
    let cooldown_ms = finite(sec.get("cooldown_ms").and_then(|x| x.as_f64()))
        .filter(|n| *n >= 0.0)
        .unwrap_or(d.cooldown_ms)
        .min(3_600_000.0);
    let neighbor_spill = finite(sec.get("neighbor_spill").and_then(|x| x.as_f64()))
        .filter(|n| (0.0..=1.0).contains(n))
        .unwrap_or(d.neighbor_spill);
    let escalate_min_gap_ms = finite(sec.get("escalate_min_gap_ms").and_then(|x| x.as_f64()))
        .filter(|n| *n >= 0.0)
        .unwrap_or(d.escalate_min_gap_ms)
        .min(3_600_000.0);

    // 没有合法 levels 就回退默认表——不要让坏配置把情绪系统整个关掉。
    let Some(arr) = sec.get("levels").and_then(|x| x.as_array()) else {
        return TypingEmotion {
            window_ms,
            cooldown_ms,
            escalate_min_gap_ms,
            neighbor_spill,
            levels: d.levels,
        };
    };
    let levels: Vec<EmotionLevel> = arr
        .iter()
        .filter_map(|item| {
            let intensity = item
                .get("intensity")
                .and_then(|x| x.as_u64())
                .unwrap_or(0) as u32;
            let min_cps = finite(item.get("min_cps").and_then(|x| x.as_f64()))?;
            if min_cps < 0.0 {
                return None;
            }
            // max_cps 缺省或 null = 无上限；给了就必须 > min_cps。
            let raw_max = item.get("max_cps").and_then(|x| x.as_f64());
            let max_cps = match raw_max {
                None => None,
                Some(m) if m.is_finite() && m > min_cps => Some(m),
                _ => return None,
            };
            let emotes: Vec<(String, u32)> = item
                .get("emotes")
                .and_then(|x| x.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|e| {
                            let name = e.get("name")?.as_str()?;
                            if Emote::from_name(name).is_none() {
                                return None;
                            }
                            let weight = e
                                .get("weight")
                                .and_then(|x| x.as_u64())
                                .unwrap_or(1)
                                .min(10_000) as u32;
                            if weight == 0 {
                                return None;
                            }
                            Some((name.to_string(), weight))
                        })
                        .collect()
                })
                .unwrap_or_default();
            if emotes.is_empty() {
                return None;
            }
            Some(EmotionLevel {
                intensity,
                min_cps,
                max_cps,
                emotes,
            })
        })
        .collect();
    if levels.is_empty() {
        return TypingEmotion {
            window_ms,
            cooldown_ms,
            escalate_min_gap_ms,
            neighbor_spill,
            levels: d.levels,
        };
    }
    TypingEmotion {
        window_ms,
        cooldown_ms,
        escalate_min_gap_ms,
        neighbor_spill,
        levels,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 随包强度表必须是 5 档、阈值单调递增、覆盖全部 16 枚官方符号。
    #[test]
    fn shipped_typing_emotion_has_five_monotonic_levels() {
        let te = TypingEmotion::default();
        assert_eq!(te.levels.len(), 5, "5 档情绪强度");
        let mut prev = 0.0;
        let mut names = std::collections::BTreeSet::new();
        for l in &te.levels {
            assert!(l.min_cps >= prev, "阈值须单调递增");
            assert!(l.max_cps.map_or(true, |hi| hi > l.min_cps));
            prev = l.max_cps.unwrap_or(f64::INFINITY);
            for (n, w) in &l.emotes {
                assert!(*w > 0 && Emote::from_name(n).is_some());
                names.insert(n.as_str());
            }
        }
        assert_eq!(names.len(), 16, "5 档合起来覆盖 16 枚官方符号");
    }

    /// cps 命中档位正确；边界取左闭右开（1.5→档2, 3→档3, 7→档5）。
    #[test]
    fn typing_emotion_level_boundaries() {
        let te = TypingEmotion::default();
        // 直接测档位命中（pick 含邻档溢出，不适合钉边界）。
        let at = |cps| te.level_index(cps).map(|i| te.levels[i].intensity);
        assert_eq!(at(0.0), Some(1));
        assert_eq!(at(1.99), Some(1));
        assert_eq!(at(2.0), Some(2));
        assert_eq!(at(3.49), Some(2));
        assert_eq!(at(3.5), Some(3));
        assert_eq!(at(4.99), Some(3));
        assert_eq!(at(5.0), Some(4));
        assert_eq!(at(5.99), Some(4));
        assert_eq!(at(6.0), Some(5));
        assert_eq!(at(100.0), Some(5));
    }

    /// 关掉邻档溢出时，抽出的符号必属命中档，且能抽到用户要的红色怒气 sushi。
    #[test]
    fn typing_emotion_pick_stays_in_level_when_no_spill() {
        let mut te = TypingEmotion::default();
        te.neighbor_spill = 0.0;
        let mut saw_sushi = false;
        for rng in 0..256u64 {
            let (e, i) = te.pick(8.0, rng).unwrap();
            assert_eq!(i, 5, "无邻档溢出时只抽强度 5");
            if e == Emote::Sushi {
                saw_sushi = true;
            }
        }
        assert!(saw_sushi, "强度 5 必须能抽到红色怒气符号 sushi（用户明确要见到）");
    }

    /// 邻档溢出=1 时，从相邻档（强度 4）抽—— spiritual 上强度 5 偶尔冒"吃力"脸。
    #[test]
    fn typing_emotion_neighbor_spill_picks_adjacent_level() {
        let mut te = TypingEmotion::default();
        te.neighbor_spill = 1.0; // 必溢出
        let mut saw_intensity4 = false;
        for rng in 0..128u64 {
            if let Some((_, i)) = te.pick(8.0, rng) {
                if i == 4 {
                    saw_intensity4 = true;
                }
                assert!(i == 4, "最高档溢出只能往低邻档 4，不能越界到 6");
            }
        }
        assert!(saw_intensity4, "必溢出时至少抽到一次强度 4");
    }

    /// 随包 JSON 的 typing_emotion 段能解析出 5 档；缺段/坏值回退默认不 panic。
    #[test]
    fn shipped_typing_emotion_parses_and_bad_falls_back() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/Keyboard");
        let te = load_typing_emotion(&root, "");
        assert_eq!(te.levels.len(), 5);
        assert_eq!(te.window_ms, 1000.0);
        assert_eq!(te.cooldown_ms, 10_000.0);
        assert_eq!(te.escalate_min_gap_ms, 3_000.0);
        assert_eq!(te.neighbor_spill, 0.25, "随包溢出概率 25%");
        let missing = load_typing_emotion(&std::env::temp_dir().join("no-such-behavior-dir"), "x");
        assert_eq!(missing, TypingEmotion::default());
    }

    #[test]
    fn shipped_calm_behavior_loads() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/Keyboard");
        let b = load(&root, "");
        assert_eq!(b.wander_range, 90.0);
        assert_eq!(b.walk_speed, 55.0);
        assert_eq!(b.sleep_after_ms, 30_000.0);
        assert_eq!(b.sleep_chance, 12, "随包：入睡概率权重 12");
        assert_eq!(b.sleep_streak_max, 3, "随包：连睡上限 3 次");
        assert_eq!(b.sleep_streak_boost_pct, 200, "随包：续睡权重翻倍");
        assert_eq!(b.sleep_zzz_every_ms, 5_000.0, "随包 zzz 间隔");
        assert_eq!(b.sleep_max_zzz, 3, "随包：冒 3 枚 zzz 自动醒来");
        assert_eq!(b.sleep_wake_rest_ms, 8_000.0, "随包清醒期");
        assert_eq!(b.sit_chance, 20, "calm 方案把坐下概率从必坐降到 20%");
        assert_eq!(b.idle_hold_min_ms, 3000.0, "发呆停留下限");
        assert_eq!(b.idle_hold_span_ms, 2000.0, "发呆停留浮动");
        // ★ 活动抽签六档（2026-12-12 补锚点）：随包 JSON 是有意调过的手感值
        //（run 18/idle 22 与 Rust 默认 10/25 不同、attack/hook 出厂 14/8 而非 0/0）——
        // 改随包活动概率或改 default() 都必须红一条测试，不能静默漂移。
        assert_eq!(b.wander_chance, 45, "随包走动概率 45");
        assert_eq!(b.run_chance, 18, "随包跑步概率 18");
        assert_eq!(b.idle_chance, 22, "随包站立概率 22");
        assert_eq!(b.jump_chance, 20, "随包跳跃概率 20");
        assert_eq!(b.attack_chance, 14, "随包攻击概率 14（special 回退组）");
        assert_eq!(b.hook_chance, 8, "随包钩锁概率 8（special 回退组）");
        // Behavior::default() 直接钉死：self-referential 的"坏配置回退"测试拦不住默认值漂移。
        let d = Behavior::default();
        assert_eq!(
            (d.wander_chance, d.run_chance, d.idle_chance, d.jump_chance),
            (45, 10, 25, 20),
            "出厂默认活动概率（wander/run/idle/jump）"
        );
        assert_eq!(
            (d.attack_chance, d.hook_chance),
            (0, 0),
            "出厂默认 attack/hook 概率（默认关，随包 JSON 才开）"
        );
    }

    #[test]
    fn shipped_mood_pool_is_slowed_down() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/Keyboard");
        let clips = super::super::actions::load(&root, "");
        let moods: Vec<_> = clips
            .iter()
            .filter(|c| matches!(c.op, Some(super::super::actions::Op::Emote(_))))
            .collect();
        assert_eq!(moods.len(), 16, "16 种符号仍全覆盖");
        for c in moods {
            assert_eq!(c.trigger.every_ms, 5000.0, "表情池判定间隔应放慢到 5s");
            assert!(
                c.trigger.cooldown_ms >= 10_000.0,
                "符号冷却应 ≥10s，留出呼吸感"
            );
        }
    }

    /// ★ 方向3：随包 calm 的 attack 覆盖 6 把武器（随机挥锤/开枪/激光/手里剑），
    /// 不再只有默认锤子。每把武器一个 attack 条目、带 weapon 字段。
    #[test]
    fn shipped_attack_covers_all_six_weapons() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/Keyboard");
        let clips = super::super::actions::load(&root, "");
        let weapons: Vec<_> = clips
            .iter()
            .filter_map(|c| match &c.op {
                Some(super::super::actions::Op::Attack { weapon }) => *weapon,
                _ => None,
            })
            .collect();
        for w in [
            super::super::props::Weapon::Hammer,
            super::super::props::Weapon::Gun,
            super::super::props::Weapon::Shotgun,
            super::super::props::Weapon::Grenade,
            super::super::props::Weapon::Laser,
            super::super::props::Weapon::Ninja,
        ] {
            assert!(weapons.contains(&w), "attack 池缺武器 {w:?}");
        }
    }

    /// ★ 方向2：钩锁摆荡是**普通动作**（默认启用、权重低、可设 0 关），不是默认关。
    /// 带 tracks.char 摆荡关键帧（甩出→拉回→回弹）+ duration_ms（否则 pose 采样恒末帧不动）。
    #[test]
    fn shipped_hook_has_swing_tracks_and_low_weight() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/Keyboard");
        let clips = super::super::actions::load(&root, "");
        let hooks: Vec<_> = clips
            .iter()
            .filter(|c| matches!(c.op, Some(super::super::actions::Op::Hook)))
            .collect();
        assert!(!hooks.is_empty(), "随包应有钩锁动作（普通动作，非默认关）");
        for c in hooks {
            assert!(!c.tracks.char.is_empty(), "钩锁动作须带 char 摆荡关键帧");
            assert!(c.duration_ms > 0.0, "钩锁动作须写 duration_ms，否则摆荡不动");
            assert!(
                c.trigger.weight > 0 && c.trigger.weight <= 5,
                "钩锁权重应低（1~5，用户可设 0 关）：{}",
                c.trigger.weight
            );
        }
    }

    /// ★ 2026-12-20 加入挥挥手/伸伸懒腰；2026-12-21 升级为「正面坐着」的前置活动：
    /// 日常必须含 sit-front（idle 抽中→进入正面坐姿 12s），两个手势 trigger=sit_front，
    /// 只有前坐着才进抽签池；动作本身仍是真实关键帧（挥手圆弧不旋转、懒腰拉伸）。
    #[test]
    fn shipped_daily_includes_wave_and_stretch_gestures() {
        use super::super::actions::{Op, TriggerKind};
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/Keyboard");
        let clips = super::super::actions::load(&root, "");
        assert_eq!(clips.len(), 27, "日常应为 6 攻击 + 1 钩锁 + 1 切换武器 + 1 正面坐着 + 2 手势 + 16 定时表情");
        let sw = clips.iter().find(|c| c.id == "switch-weapon").expect("缺切换武器 switch-weapon");
        assert!(matches!(sw.op, Some(Op::SwitchWeapon { weapon: None })), "默认换到循环里的下一把");
        assert!(matches!(sw.trigger.kind, TriggerKind::Idle), "切换武器是普通站立空闲活动");
        assert_eq!((sw.trigger.weight, sw.trigger.cooldown_ms), (8, 8000.0));
        let sit = clips.iter().find(|c| c.id == "sit-front").expect("缺正面坐着 sit-front");
        assert!(matches!(sit.op, Some(Op::SitFront)), "sit-front 必须走 SitFront 前置状态");
        assert!(matches!(sit.trigger.kind, TriggerKind::Idle), "正面坐着是普通空闲活动");
        assert_eq!((sit.trigger.weight, sit.trigger.cooldown_ms, sit.duration_ms), (10, 12000.0, 12000.0));
        let tr = &sit.tracks;
        assert!(tr.char.is_empty() && tr.body.is_empty() && tr.eyes.is_empty() && tr.foot_back.is_empty() && tr.foot_front.is_empty() && tr.hand_left.is_empty() && tr.hand_right.is_empty(), "前置坐姿不靠关键帧假装，必须是真状态");
        let wave = clips.iter().find(|c| c.id == "wave").expect("缺挥挥手 wave");
        assert!(wave.op.is_none(), "挥挥手是纯关键帧小动作");
        assert!(matches!(wave.trigger.kind, TriggerKind::SitFront), "只有正面坐着时才抽挥挥手");
        assert_eq!((wave.trigger.weight, wave.trigger.cooldown_ms), (10, 6000.0));
        assert_eq!(wave.duration_ms, 1500.0);
        assert_eq!(wave.emote, super::super::emote::Emote::from_name("hearts"));
        let pts = &wave.tracks.hand_right;
        assert_eq!(pts.len(), 55, "圆弧挥手 3 周期 × 每周期 18 段 + 收尾点");
        assert!(pts.iter().all(|k| k.rot == 0.0), "手型朝向不变：全程 rot=0，不做旋转");
        // 端点：右端（作者静止手位右上方 +26,-28）→左端(-42,-28)；三个完整来回后回右端。
        for &i in &[0usize, 18, 36, 54] {
            assert!((pts[i].x - 26.0).abs() < 0.01 && (pts[i].y + 28.0).abs() < 0.01, "右端点 #{i}: {:?}", pts[i]);
        }
        for &i in &[9usize, 27, 45] {
            assert!((pts[i].x + 42.0).abs() < 0.01 && (pts[i].y + 28.0).abs() < 0.01, "左端点 #{i}: {:?}", pts[i]);
        }
        let ymin = pts.iter().map(|k| k.y).fold(f32::MAX, f32::min);
        assert!(ymin <= -49.0 && ymin >= -50.0, "向上拱起约 22px（最高约 -50），实得 {ymin}");
        assert!(ymin < -28.0 - 20.0, "弧顶必须高于两端点至少 20px");
        // 等半径圆弧：支点/圆心在弦中点下方，所有关键帧到圆心距离≈半径(≈37.27px)。
        let radius = 68.0f32 * 68.0 / (8.0 * 22.0) + 11.0;
        let cx = -8.0f32;
        let cy = -28.0 + (radius * radius - 34.0 * 34.0).sqrt();
        let max_dev = pts
            .iter()
            .map(|k| ((k.x - cx) * (k.x - cx) + (k.y - cy) * (k.y - cy)).sqrt() - radius)
            .fold(0.0f32, |a, b| a.max(b.abs()));
        assert!(max_dev < 0.12, "关键帧应落在同一圆弧上（半径 {radius:.2}，最大偏差 {max_dev:.3}）");

        let stretch = clips.iter().find(|c| c.id == "stretch").expect("缺伸伸懒腰 stretch");
        assert!(stretch.op.is_none(), "伸伸懒腰是纯关键帧小动作");
        assert!(matches!(stretch.trigger.kind, TriggerKind::SitFront), "只有正面坐着时才抽伸伸懒腰");
        assert_eq!((stretch.trigger.weight, stretch.trigger.cooldown_ms), (6, 9000.0));
        assert_eq!(stretch.duration_ms, 1600.0);
        assert_eq!(stretch.emote, super::super::emote::Emote::from_name("exclamation"));
        assert_eq!(stretch.tracks.body.len(), 4, "身体拉伸 4 帧");
        assert_eq!(stretch.tracks.hand_left.len(), 4, "左手抬起 4 帧");
        assert_eq!(stretch.tracks.hand_right.len(), 4, "右手抬起 4 帧");
        assert!(stretch.tracks.hand_left.iter().any(|k| k.y != 0.0), "双手要抬起来");
    }

    #[test]
    fn bad_or_missing_behavior_falls_back_to_default() {
        let root = std::env::temp_dir().join("curseen_behavior_missing");
        assert_eq!(
            load(&root, "no-such").wander_range,
            Behavior::default().wander_range
        );
    }
}

/// 供设置面板校验用户输入的极简配方；真正的解析与动作继承在 actions.rs。
pub fn validate_recipe(root: &Path, text: &str) -> Result<Vec<String>, String> {
    actions::validate_recipe(root, text)
}

/// 校验自定义方案文件名，避免写穿资产目录。
pub fn validate_recipe_name(name: &str) -> Result<(), String> {
    if !actions::valid_recipe_id(name) {
        return Err("方案名只能用英文字母、数字、下划线和连字符，且不超过 64 字".into());
    }
    Ok(())
}
