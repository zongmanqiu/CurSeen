//! 键盘桌宠：**DDNet 改版**——人物、动作、武器、表情全部照 DDNet 游戏内渲染模型移植。
//!
//! # 为什么是独立模块，而不是塞进 `virtual_keyboard`
//!
//! `virtual_keyboard` 是"键帽资产 + 布局 + 九窗合成"那套网格体系（1.5 万行），
//! 它的模型是**逐键位置**；键盘桌宠的模型是**人物状态机 + 一块布局键盘**——两者除了
//! "都吃全局按键"之外没有共同结构。塞进去会把两套坐标系搅在一起。桌宠只是把虚拟键盘
//! 的**布局**当几何来源（`board.rs`）、把虚拟键盘的**风格体系**当配色来源
//! （`style.rs`，2026-12-14 用户拍板布局池与风格完全共用），渲染、动作、输入语义一概独立。
//!
//! # 皮肤格式（`assets/Keyboard/skins/<id>.png`）
//!
//! 只有一种形态：**一张 DDNet 图集 PNG**（8×4 格）。切图、配色、动作、缩放全部由
//! `modular.rs` 按固定百分比完成，用户丢一张图就能换皮肤，不需要任何建模工具或 JSON。
//!
//! 早期的 bongocat 图层式皮肤（`skin.json` + `bg/mid/left/right.png` + `paw/`）已整体
//! 移除：本项目基于 DDNet，人物只有 tee 一套渲染模型，图层叠画那一套不再有意义。
//!
//! # 输入语义
//!
//! 按键只用来驱动三件事：① 人物动作（打字态站定、手落键帽）；② 表情频率（auto 模式）；
//! ③ 键盘板高亮（`board.rs` 按 `held` 自绘）。左右手计数（`Hand`）保留给"哪只手按下"的
//! 统计，不再决定皮肤图层的取舍。

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
#[cfg(test)]
use std::path::Path;
use std::rc::Rc;

use hand3d::HandCache;

// # 键位从哪来
//
// 键位空间关系（键帽矩形、鼠标件、方向指示）全部来自**虚拟键盘布局**
// （`board.rs` → `virtual_keyboard::composition`），皮肤只管人物长什么样。
// 因此换布局就换键盘，人物侧一行都不用改。
//
// # 表情轮换
//
// `expression_mode = fixed / cycle / auto`（见 `KeyboardPetSettings`）；cycle 按固定
// 间隔轮换皮肤支持的表情，auto 按按键频率切换（≥8 次/2s→angry、≥4→happy、
// 空闲 >10s→dead 瞌睡）。周期性唤醒由 `next_change_ms` 报给帧门。

use crate::core::color::Argb;
use crate::core::config::{Config, MouseReactionMode, KEYBOARD_PET_JELLY_SPEED_RANGE};
use crate::core::draw::DrawList;
use crate::core::events::{InputEvent, KeyCode, MouseButton};
use crate::core::geometry::{Rect, ScreenRect};
use crate::core::image::RgbaBitmap;
use crate::core::tick::Tick;
use crate::modules::Module;

mod actions;
mod behavior;
mod board;
mod emote;
mod foot_bake;
mod hand3d;
mod jelly;
mod keyboard;
mod keyboard_pet_motion;
mod keys;
mod mod_helpers;
mod modular;
mod paint;
pub(crate) use paint::deskmat_glow_bitmap;
mod pet_util;
mod particles;
mod props;
mod scene;
pub mod style;
mod tee;
// 工具函数从本文件拆出（单文件 2500 行上限）；在本模块内再导出，子模块与测试继续走
// `super::rotate_bitmap` / `super::foot_angle_index` 这套路径。
// ★ 必须是**私有** `use`（不能写 `pub(super) use`）：被导入的条目在子模块里是
// `pub(super)`（可见范围就是这个模块），`pub(super) use` 会把它再导出到上一层，
// rustc 直接判 E0364「private, and cannot be re-exported」——整包编译不过。
// 另外只导出生产代码用到的名字：`FOOT_ANGLE_MIN/COUNT` 仅测试使用，测试走
// `foot_bake::` 路径，免得非测试构建报 unused import。
use foot_bake::{foot_angle_index, rotate_bitmap, rotate_scaled_bitmap, FootRotCache};
pub use actions::action_weight;
pub use behavior::{validate_recipe, validate_recipe_name};
pub use keys::*;
use pet_util::{
    alpha_bottom_row, bubble_cap_h, bubble_font_px, bubble_row_gap, bubble_row_height,
    bubble_stack_height, bubbles_enabled, config_bubble_life, config_bubble_max, load_file,
    mouse_button_code, wheel_button_code, BUBBLE_LIFE_MS_DEFAULT,
};
// `key_phys`（物理键位表）现在只服务回归测试：生产路径的落点直接来自虚拟键盘
// 布局里真实画出的键帽矩形（`board::PetKey::rect`），不再按字符猜坐标。
#[cfg(test)]
use pet_util::key_phys;

/// 部件式皮肤里的一个可摆位图层：图 + 画布坐标 + 缩放。
///
/// 坐标是**画布像素**（612×354），绘制时按 `dest.w / canvas.w` 整体换算到屏幕。
/// 旋转/透视在工坊里**烘焙进图**——引擎只做平移缩放，DrawList 不支持旋转。
#[derive(Clone)]
struct PartImage {
    bmp: Rc<RgbaBitmap>,
    x: f32,
    y: f32,
    s: f32,
}

/// 部件式皮肤：DDNet 图集切出的人物部件（body/eyes/hands/feet）。
///
/// 为 DDNet tee 这类"部位隔离"素材设计：身体/眼睛/手是独立小图，场景另给；
/// 按键姿态不是整幅换图，而是"同一只手摆到该键的锚点"。
/// 绘制顺序：身体 → 眼睛 → **前景**（桌面盖住身体下缘）→ 键帽高亮 → 双手 → 鼠标。
struct PartsSkin {
    canvas: (u32, u32),
    body: PartImage,
    /// 表情状态 → 眼睛图。状态名取自 DDNet：normal/angry/pain/happy/dead/surprise。
    /// 每只眼单图（左眼原图 + `{state}_m` 镜像右眼），独立 quad 绘制用（腿脚本等）。
    eyes: HashMap<String, PartImage>,
    /// ★ 合并双眼图（QQ 弹形变专用）：每个状态一张 `左眼 + 镜像右眼` 按官方眼距
    /// 预拼成的宽图，渲染时画**一个** quad，与身体共享同一次 jelly 缩放/旋转——
    /// 从结构上杜绝两眼各自变换导致的"变形时裂开有间隔"。加载时烘好，零运行期开销。
    /// key 同 `eyes`（不含 `_m` 后缀）；缺省时渲染端回退到两只独立眼 quad。
    eyes_pair: HashMap<String, PartImage>,
    /// 闲置双手（"left"/"right"），任何时刻都在桌上。
    hands: HashMap<String, PartImage>,
    /// 静止手规格（位置 x/y + 角度/缩放/镜像），json hands 原始参数。
    hands_rest: HashMap<String, hand3d::RestSpec>,
    /// 脚部（DDNet tee 部件）：后脚画在身体后、前脚画在身体前。
    /// DDNet 图集里前后脚共用 foot 贴图；`back` 是水平镜像变体，只在 sit+朝左时
    /// 两只脚同时用（players.cpp:662 + render.cpp:571）。缺省 = 不画脚。
    feet_back: Option<PartImage>,
    feet_front: Option<PartImage>,
    /// 脚旋转烘焙的高分辨率源（back, front）。None = 用 canonical 脚图直接烘。
    feet_hr: Option<(Rc<RgbaBitmap>, Rc<RgbaBitmap>)>,
    /// 静止态脚位（`feet` 规格的 x/y/s/angle/flip，相对身体中心）。走动/跳跃仍走动画。
    feet_rest: std::collections::HashMap<String, hand3d::FootRest>,
    /// 窗口画布尺寸：宽恒 612（部件坐标口径），高随键盘布局长高。
    /// `canvas` 只服务部件坐标（手位基准 0.72×410），两者不能合并。
    scene: (u32, u32),
    /// 虚拟键盘布局 → 桌宠键盘板。None = 布局加载失败（只画人物，不画键盘）。
    kb_layout: Option<board::PetBoard>,
}

/// 桌宠模块持有的位图内存分项（字节）——内存归因用，见 `runtime::mem_stats`。
///
/// 为什么要分项而不是给一个总数：归因要回答的是"这十几 MB 花在哪"，
/// 一个总数没法拆；分项之后才能看出"是皮肤大"还是"是缓存填满"。
#[derive(Clone, Copy, Debug, Default)]
pub struct RetainedBytes {
    /// 皮肤部件（身体 / 眼睛 / 手 / 脚 + 高分辨率源）。
    pub skin: usize,
    /// 三类图集（表情 / 武器 / 粒子）。
    pub sheets: usize,
    /// 脚部旋转预烘表（正对画面时不建，见 `foot_bake`）。
    pub foot_rot: usize,
    /// 手部 3D 预烘（静止 + 按键）。
    pub hand: usize,
    /// 绘制期缓存（文字位图 + 透视采样结果）。
    pub paints: usize,
}

impl RetainedBytes {
    /// 全零（可作 `const` 初值用）。
    pub const ZERO: Self = Self {
        skin: 0,
        sheets: 0,
        foot_rot: 0,
        hand: 0,
        paints: 0,
    };

    /// 合计（字节）。
    ///
    /// ★ 这是**上界**：分项之间可能有同一张位图被两处持有（典型是"皮肤里的手图"与
    /// "手部预烘缓存里的静止手"是同一个 `Rc`），重复量级 = 一张手图
    /// （twintri 160×160×4 ≈ 102KB），对归因结论无影响。
    pub fn total(&self) -> usize {
        self.skin + self.sheets + self.foot_rot + self.hand + self.paints
    }
}

/// 按位图指针去重地累加像素字节：同一张图被多处持有时只计一次。
///
/// 不去重会把"皮肤里的手图"与"预烘手图"数两遍，分项就失去意义。
fn add_unique(seen: &mut std::collections::HashSet<usize>, bmp: &Rc<RgbaBitmap>) -> usize {
    if seen.insert(bmp.rgba.as_ptr() as usize) {
        bmp.rgba.len()
    } else {
        0
    }
}

/// tee 行为状态（idle/wander/jump/sit/sleep），驱动动画选择与位移。
#[derive(PartialEq, Clone, Copy, Debug)]
enum KeyboardPetAction {
    Idle,
    Wander,
    Run,
    /// 正在打字：停止行走，站定伸手落键帽（**桌宠专属坐姿**，第一大类动作里没有它）。
    Type,
    Jump,
}

// 步速 / 步幅周期 / 往返范围已迁到行为方案（behaviors/<id>.json）；
// 缺省值与历史常量同值，老配置零变化。
/// 光标停手后右手在鼠标上多待的时间：1.2s 内无移动就回身体左侧。
///
/// 太短会在鼠标微动间隙里"手来回跳"，太长则松开鼠标后手赖在垫上不走。
const MOUSE_HAND_LINGER_MS: f64 = 1200.0;
/// 滚轮脉冲高亮时长（毫秒）：与虚拟键盘 `MIN_VISIBLE_SEC` 同口径（50ms）。
const WHEEL_PULSE_MS: f64 = 50.0;
/// 每只手松开键后仍停留在该键上的时间（毫秒）——KuroCat `t - paw.t0 < 0.52`。
/// ★ 这是"双手打字"的关键：交替单键时 held 里常只有一颗键，若手只在 held 有键时
/// 才显示，就永远只有一只手动。每只手独立记住最近键 + 停留窗，才能双手都停在键盘上。
/// ★ 2026-12-10 用户口径：键盘松开后手停滞太久（520ms），而鼠标松开立即回身观感更好，
///   收尾停留缩短到 220ms——快速打字（间隔 <220ms）时每次按键都刷新 t0，双手行为不变，
///   只有打字停止后的收尾回身明显加快。眼睛注视窗（同口径）跟着变。
const HAND_KEY_LINGER_MS: f64 = 220.0;
/// 桌宠内容矩形的四边余量（**屏幕 px**）：3D 投影溢出 + 抗锯齿边的兜底。
///
/// 见 [`KeyboardPetModule::content_bounds`]。
const CONTENT_MARGIN_PX: i32 = 96;
/// 眼睛看向按键的趋近时间常数（毫秒）：指数平滑，100ms 内走完大半——
/// 用户口径"眼睛要移动过去，不要瞬发切换"。放在打字注视上，站立/走路的
/// `dir` 眼仍保持官方的瞬变（那是官方行为，没人抱怨）。
const EYE_LOOK_TAU_MS: f64 = 100.0;
/// 单次推进的 dt 上限（毫秒，≈2 帧）：长时间静止后的第一次 draw 不许把平滑
/// 一步跳到位（dt 巨大 → k≈1 = 瞬变，正是要避免的）。
const EYE_LOOK_STEP_CAP_MS: f64 = 66.0;
/// 事件联动眼睛表情的闪现时长（毫秒）。惊讶/开心闪一下就回落到 `expression_mode`
/// 的模式结果——否则"空闲后首键惊讶"会把后续连敲的愤怒盖住，看不到情绪变化。
const REACTIVE_EYE_MS: f64 = 800.0;
/// 多久没按键算"空闲后首键"（触发惊讶眼+感叹号）。比坐下的 10s 短得多，让短暂停顿
/// 后的再次敲击也有反应；又不能太短，否则正常打字间隙会一路刷惊讶。
const SURPRISE_IDLE_MS: f64 = 1_500.0;

/// 距上次活动是否已够久（"空闲后首键"）。键盘与鼠标走同一判据。
fn now_surprised(now: f64, last_activity: f64) -> bool {
    now - last_activity >= SURPRISE_IDLE_MS
}

/// 表情大小倍率的唯一归一化：`≤0` 表示"未设置"，按 1.0 算（与 vk `border_width`
/// 的"≤0 回落内建"同口径，手改配置文件也安全）。
///
/// 绘制、面板滑条/输入框与 `apply_to` 对账必须同口径：面板若把 0 原样显示，
/// 首次对账会把它量化成量程下限 0.5 再写回配置，往返一次值就漂了。
pub(crate) fn normalized_emote_scale(v: f32) -> f32 {
    if v > 0.0 {
        v
    } else {
        1.0
    }
}

/// 紧凑样式默认俯视角（度）：让键帽台体的立体感在正对时也能看出来。
/// 只在用户从未调过任何视角时生效。
const COMPACT_DEFAULT_VIEW_X: f32 = 18.0;
/// 人物可见底与键盘上边框的间隙（屏幕像素）。0 会压住边框 stroke，过大又显得漂浮。
const TEE_KEYBOARD_GAP_PX: f32 = 2.0;
/// 键盘板底边到窗口底的距离（画布 px）。
const KB_BOTTOM_PAD: f32 = 6.0;
/// 人物区高度（画布 px）：部件坐标基准 612×410 的 72%。手位/脚位都按它定，
/// 不随键盘布局把场景拉高而变化。
const CHAR_ZONE_H: f32 = 0.72 * 410.0;
/// tee 的 `BaseSize`（画布 px）。DDNet 官方基准是 64 单位，桌宠按 200px 画。
/// 模块加载时用它算部件的烘焙分辨率（显示盒 ×2，见 `modular::BODY_BAKE`）。
pub(super) const TEE_BASE_PX: f32 = 200.0;
/// 无键鼠交互多久后坐下（第一大类"旁观坐姿"，teeview `PoseType.Sit`：
/// body 下沉 3 单位、两只脚都在同一侧）。回到交互即站起。
const SIT_AFTER_MS: f64 = 10_000.0;
/// 醒来后的站定恢复时间：先恢复状态，再走/打字/执行动作。
/// 用户口径：**不要从睡姿瞬切到奔跑或按键**，那一下割裂感太强。
const WAKE_MS: f64 = 400.0;
/// 从坐姿起身的恢复时间。
const STAND_MS: f64 = 300.0;
/// 打字回中：`|wander_x|` 小于它就算到位（画布 px）。
const APPROACH_EPS: f32 = 2.0;
/// 松手后仍保持**打字坐姿**的滞留时间（毫秒）。
///
/// 用户口径：从按键动作切回游戏动作不能"一松手就站起来走"，要先在键盘前坐一会儿；
/// 这段时间内没有任何"键盘内事件"（键盘板上真实存在的键 / 鼠标件 / 光标移动）才退出。
/// 退出也不是瞬切：先 [`STAND_MS`] 起立站定，再进入常规抽签。
/// 连续动画（表情浮起 / 气泡上浮 / 手与形变的弹簧未收敛 / 攻击钩锁）的补帧间隔。
///
/// ★ 必须 ≤ 32ms，不能写 33：windui 的消息循环只在 `due <= HIRES_MAX_MS(32)` 时
/// 把系统定时器分辨率提到 1ms（`platform/win32/mod.rs`）；33ms 会让等待被默认
/// ~15.6ms tick 向上取整成 31/47ms 来回抖（名义 30fps，实测 21–32fps）。
/// 16ms 在 60Hz 屏上 `due = max(16.67, 16) = 16.67` → 稳 60fps；120Hz 屏封顶在
/// 16ms（约 60fps）而不是满刷，避免高刷屏上空转——小而美，动画期才出帧，静止照旧休眠。
const ANIM_FRAME_MS: u32 = 16;
const TYPE_EXIT_LINGER_MS: f64 = 5_000.0;
/// "一直持续到输入 / 下次决策"的哨兵值（JSON `duration_ms: 0`）。
const FOREVER: f64 = f64::INFINITY;

/// 键盘桌宠模块。
pub struct KeyboardPetModule {
    screen: ScreenRect,
    skin: Option<PartsSkin>,
    /// 已加载的皮肤 id（给手/脚预烘缓存做 key，必须保持**纯皮肤名**）。
    skin_id: String,
    /// 已加载的四类资源组合 key（用于"任一 id 变了就重载"）；与 skin_id 分开，
    /// 免得组合串污染手/脚缓存的失效判断。
    asset_key: String,
    /// 上一次**失败**的组合 key（负缓存）：坏皮肤 / 缺文件时 `skin` 是 None，
    /// 不记住失败就会每帧重读磁盘 + 每帧一条 WARN（30 帧/秒的日志洪水）。
    /// 资产热更新（`reload_assets`）与任何 id 变化都会清掉它，重试一次。
    failed_key: String,
    /// 行为方案（behavior / typing_emotion / actions）的加载根覆盖：离屏探针把草稿
    /// 写在程序临时目录时，模块必须从同一根读，否则写了也没人读。`None` = 默认
    /// [`Self::skin_root`]；皮肤与图集不受它影响。
    behavior_root: Option<PathBuf>,
    left_held: u32,
    right_held: u32,
    mouse_held: u32,
    /// 滚轮上下脉冲高亮截止时刻（[上, 下]，毫秒；NEG_INFINITY = 无脉冲）。
    /// 与虚拟键盘同口径：滚轮没有抬起事件，按下只亮一短窗（50ms）后自动收走。
    wheel_pulse_until: Cell<[f64; 2]>,
    /// 当前按住的键（W3C code → 计数；多键同按时互不覆盖）。
    /// 键名 → (该键最近的 KeyCode, 计数)。KeyCode 用于每帧 `GetAsyncKeyState`
    /// 对账（[`Self::reconcile_held`]）：钩子丢了 KeyUp 时（游戏里长按 A/D 最容易
    /// 撞上），键帽会永远卡在按下色——对账以 OS 实时键态为准。
    held: HashMap<String, (KeyCode, u32)>,
    /// **最近按下**的键：手部姿态是单选的，由它决定"落键那只手"贴到哪个键帽
    /// （[`Self::pressed_key_anchor`]）。失效时按名排序取首个作回落，保证同一
    /// 状态永远画同一帧。
    last_key: Option<String>,
    /// ★ 每只手**独立**记住自己最近按的键（[左, 右]）——移植 KuroCat 的
    /// `paws.L/R.keyId` + `t0` + `down`。在 KeyDown 事件时锁定归属，松开后仍停留
    /// [`HAND_KEY_LINGER_MS`] 才回基准位，所以交替打字时两只手各自停在自己的键上。
    hand_key: RefCell<[Option<String>; 2]>,
    hand_key_t0: Cell<[f64; 2]>,
    hand_key_down: Cell<[bool; 2]>,
    /// 本帧身体侧身量（度，带符号）：打字时手离身体中心的水平偏移驱动，
    /// draw_parts 每帧算好、draw_tee 叠加到 body 旋转/位移，让身体"朝手的方向倾"。
    body_lean_deg: Cell<f32>,
    /// 每只手当前实际渲染位置（场景画布坐标）+ 弹簧速度，用于键/鼠标之间平滑移动
    /// （移植 KuroCat 的 per-paw Spring，避免瞬移）。
    hand_pos: RefCell<[(f32, f32); 2]>,
    hand_vel: RefCell<[(f32, f32); 2]>,
    /// 每只手是否已落过位（显式首次标志）。不用 `pos==(0,0)` 判首次——那是隐患：
    /// 若目标恰在画布原点，会每帧误判首次、跳过弹簧。
    hand_init: Cell<[bool; 2]>,
    /// 上次推进手部弹簧的时刻（draw 间隔的 dt 来源，封顶防长静置后一步跳位）。
    hand_pos_ms: Cell<f64>,
    /// 真实光标位置（物理像素，`frame()` 每帧注入，供 `draw` 用）。
    cursor: (f32, f32),
    /// 最近一次纯光标**移动**的时间（不论档位一律记下；"要不要理这次移动"由
    /// [`MouseReactionMode`] 的谓词决定，见 `mouse_hand_following / mouse_move_recalls`）。
    ///
    /// 初值故意取极小值——刚启动时手应该垂在身侧，而不是假装用户正在动鼠标。
    mouse_move_ms: Cell<f64>,
    /// 鼠标反应档位（config.keyboard_pet.mouse_move_reaction；三档：仅手部跟随 / 按键时注视 /
    /// 完整反应，见 [`MouseReactionMode`]，每帧 `tick` 从 config 同步）。纯移动时是否追眼/
    /// 把桌宠叫回键盘前只认完整反应档；鼠标键是否驱动眼神/倾身/连点表情在「按键时注视」
    /// 「完整反应」两档为真。三档的手跟随、鼠标键落手/高亮/叫回/唤醒都在闸门之外（要玩的互动）。
    mouse_reaction: Cell<MouseReactionMode>,
    /// 鼠标移动方向（单位向量，静止后归零）——与虚拟键盘同源，驱动桌宠键盘板上的
    /// 方向指示器（圆点偏移 / 四向箭头高亮）。
    move_dir: Cell<(f32, f32)>,
    move_at: Cell<f64>,
    /// 最近一次**键盘内事件**的时刻：键盘板上真实存在的键被按住 / 鼠标件按下 / 光标移动。
    ///
    /// 与 `last_activity`（任何键鼠都算，管唤醒与表情频率）不同：布局里没有的键
    /// （例如当前键盘没设 R 却按了 R）**不算**键盘内事件，既不能把人叫回键盘前，
    /// 也不能延长打字坐姿的滞留。
    kb_last_ms: Cell<f64>,
    /// 帧门用的光标快照：`frame_demand(&self)` 里比较它决定"要不要为跟随出一帧"。
    ///
    /// 为什么不能只靠 `cursor`：帧门返回 Idle 时 `frame()` 不执行，而读光标写在
    /// `frame()` 里 —— 就成了"要出帧才能读光标、读了光标才出帧"的死循环。
    demand_cursor: Cell<(f32, f32)>,
    /// 需要补一帧（皮肤刚载入 / 手的状态刚变化）。`Cell` 让 `next_change_ms(&self)` 能消费它。
    dirty: Cell<bool>,
    /// 当前时间（毫秒，`tick` 每帧注入；`draw` 是 `&self` 只读）。
    now_ms: Cell<f64>,
    /// 启动熵：进程启动时刻派生，让表情抽签/睡眠方案跨启动不同（单次运行内仍确定）。
    boot_seed: Cell<u64>,
    /// 表情触发序号：每次档内抽签 +1，同毫秒连抽不重复。
    emote_seq: Cell<u64>,
    /// 最近一次输入活动（键/鼠标按下）的时间。
    last_activity: Cell<f64>,
    /// 睡眠中（空闲 > sleep_after_ms 进入，任何输入唤醒）。zzz 动画相位用 now_ms。
    sleeping: Cell<bool>,
    /// 游戏表情图集（emoticons.png，懒加载一次）。外层 `None` = 还没试过，
    /// `Some(None)` = 试过但缺失（**负缓存**：不记失败的话，缺素材时每帧都会
    /// 重新 stat+read 磁盘，"加载一次"的注释就是空头支票；`reload_assets`
    /// 里 `take()` 把状态拨回未试，素材补齐后自动恢复）。
    emote_sheet: RefCell<Option<Option<Rc<emote::EmoteSheet>>>>,
    /// 正在播放的表情（种类 + 起始 ms）。None = 无。
    emote_play: RefCell<Option<(emote::Emote, f64)>>,
    /// 上一次撞墙 Oop 表情的节流时刻（毫秒，避免连刷）。
    emote_last_bounce: Cell<f64>,
    /// 打字/点击情绪表情的节流槽（与撞墙 Oop 分开）：上一次真正播出的时刻（毫秒）。
    /// 初值取负无穷——首次按键不受 `now - 0` 的假冷却影响。
    emote_last_angry: Cell<f64>,
    /// 上一次**真正播出**的打字/点击情绪强度。只有更高强度才能提前于完整冷却触发，
    /// 且最早也要隔 `escalate_min_gap_ms`（默认 3000ms）；同档/降档一律等完整冷却
    /// `cooldown_ms`（默认 10000ms）。旧版"升级即无视冷却"会在一次连击里连冒多个表情。
    emote_last_intensity: Cell<u32>,
    /// 睡眠中下一次 zzz 表情的 ms。
    emote_next_zzz: Cell<f64>,
    /// 本次睡眠已冒了几枚 zzz（冒够 behavior.sleep_max_zzz 就自动醒来）。
    sleep_zzz_count: Cell<u32>,
    /// 连续打盹计数：自动醒来后无输入又抽中入睡就 +1，达到 sleep_streak_max 强制
    /// 起来活动一次；真实键鼠输入（note_activity）清零。概率入睡的连睡上限就靠它。
    sleep_streak: Cell<u32>,
    /// 自动醒来后的清醒期截止时刻；此前即便空闲也不重新入睡（"起来活动一阵"）。
    sleep_rest_until: Cell<f64>,
    /// game.png 道具图集（武器/钩锁，懒加载一次；外层 Some(None) = 缺失负缓存，
    /// 见 [`Self::emote_sheet`] 同款理由）。
    game_sheet: RefCell<Option<Option<Rc<props::GameSheet>>>>,
    /// particles.png 粒子图集（按 id 独立替换；见 [`Self::emote_sheet`] 负缓存理由）。
    particle_sheet: RefCell<Option<Option<Rc<particles::ParticleSheet>>>>,
    /// 三类图集的当前 id（空 = 随包根目录），换 id 由 ensure_skin 清缓存。
    weapon_sheet_id: RefCell<String>,
    emote_sheet_id: RefCell<String>,
    particle_sheet_id: RefCell<String>,
    /// DDNet 粒子池：事件只发请求，draw 阶段按 tee 几何展开。
    particles: RefCell<particles::Particles>,
    /// 正在进行的一次武器攻击。None = 无。
    attack: RefCell<Option<props::AttackState>>,
    /// 正在进行的一次钩锁动画。None = 无。
    hook: RefCell<Option<props::HookState>>,
    /// 非打字时常驻手持的武器（攻击时更新，缺省锤）。
    held_weapon: Cell<props::Weapon>,
    /// 攻击后轮换锁：到点前禁止 auto_weapon 换枪，让开火/后坐/挥击收尾播完
    /// （=攻击 start + ATTACK_MS + WEAPON_ROT_LOCK_TAIL_MS）。0 = 未锁。
    /// 是否空手（不显示任何武器）。保持到手动切换武器才重新拿起；空手时攻击信号改为向前连环拳。
    unarmed: Cell<bool>,
    /// 空手连环拳的起播时刻；NEG_INFINITY/过期 = 没在出拳。
    punch_start: Cell<f64>,
    weapon_rot_lock_until: Cell<f64>,
    /// 切枪动画起点（换枪瞬间毫秒；NEG_INFINITY = 无动画）。
    weapon_switch_start: Cell<f64>,
    /// 本觉的武器摆放（睡眠时）：收起/背上/地面。
    sleep_weapon: Cell<tee::SleepWeapon>,
    /// 上一觉的武器摆放：连续睡觉（醒来后无输入又睡）延续它。
    last_sleep_weapon: Cell<Option<tee::SleepWeapon>>,
    /// 醒来后是否有过真实输入（键/鼠标按下）：区分"连续觉"与"新的一觉"。
    input_since_wake: Cell<bool>,
    /// 睡眠武器烘焙缓存：(方案, 武器, 朝向) 相同即复用。位图烘自 game_sheet，故换
    /// 武器图集/资产热更新时必须随 game_sheet 一起作废（见 ensure_skin / reload_assets /
    /// release_memory 里的 take）——key 不含图集 id，不清会让靠背睡的武器留在旧图。
    /// 第三个 f32 = 烘焙图可见内容底边占比（底边对齐用，见 tee::content_bottom_frac）。
    sleep_weapon_bake: RefCell<Option<((tee::SleepWeapon, props::Weapon, bool), Rc<RgbaBitmap>, f32)>>,
    /// 离屏工具标定：draw 时记下睡眠武器锚点 world 坐标 + anim_scale（见 debug_pet_frame）。
    #[doc(hidden)]
    debug_sleep_anchor: Cell<(f32, f32, f32)>,
    /// 离屏工具：临时覆盖睡眠武器 (off_x,off_y,angle)，渲染任意摆法导出素材。
    #[doc(hidden)]
    debug_weapon_override: Cell<Option<(f32, f32, f32)>>,
    /// 当前行为方案：只含"什么条件下执行什么动作"的调度参数，动作库在程序里。
    /// Cell 让 tick_tee(&self) 能读取；换方案由 ensure_skin 一并重载。
    behavior: Cell<behavior::Behavior>,
    /// 上次装载的行为方案 id 与动作表内容指纹：外观变化同样会重建皮肤并重读行为
    /// 文件，只有这两者真的变了才结束动作会话（见 ensure_skin）。
    loaded_behavior_id: RefCell<String>,
    action_signature: RefCell<String>,
    /// 打字/点击频率 → 情绪强度 → 表情符号的强度表（来自行为方案 JSON 的
    /// `typing_emotion` 段）。含 Vec 不能 Copy，故用 RefCell 包；换方案时一并重载。
    typing_emotion: RefCell<behavior::TypingEmotion>,
    /// JSON 动作表（`behaviors/<id>.json` 的 `actions`）：在现有动作之上叠加
    /// 关键帧位移/缩放/旋转/透明度，或触发官方语义动作（攻击/钩锁/表情/眼睛/坐/睡）。
    /// 默认空表 = 逐像素不变。
    actions: actions::Actions,
    /// 恢复期截止时间：睡眠醒来 / 坐姿起立时先站定，期间不抽签、不进入打字。
    recover_until: Cell<f64>,
    /// 正在走回中央准备打字（交互已发生但还没到位）。
    approach: Cell<bool>,
    /// 为"下一次决策"刚站起来：在决策落地前压制坐姿，避免"站起来又坐下"死循环。
    stood_for_decision: Cell<bool>,
    /// JSON `op:"sit"` 的强制坐姿截止（0 = 无；[`FOREVER`] = 直到输入）。
    force_sit_until: Cell<f64>,
    /// 「正面坐着」活动状态的截止时刻（`Op::SitFront` 起播时写 now+duration，0=未激活）。
    /// 生效期间 renderer 用专用正前坐姿（无武器/眼神回正/轴对称脚），并且只有
    /// trigger=="sit_front" 的动作能进抽签池；输入或到时即清。
    front_sit_until: Cell<f64>,
    /// JSON `op:"sleep"` 的强制睡眠截止（0 = 无；[`FOREVER`] = 直到输入）。
    force_sleep_until: Cell<f64>,
    /// JSON `op:"eyes"` 的眼睛覆盖：(状态名, 截止；0 = 一直有效到下次覆盖)。
    eye_override: RefCell<Option<(String, f64)>>,
    // ── tee 行为状态机（mode=ddnet）──
    /// 当前动作（决定动画轨道与位移）。
    action: Cell<KeyboardPetAction>,
    /// 步态相位 [0,1)：按走过距离推进（不是裸计时器），换向/变速不跳格。
    gait_phase: Cell<f64>,
    /// 脚部旋转预烘焙缓存：引擎的 DrawCmd::Image 只有轴对齐矩形，旋转靠
    /// 载入时一次性按角度预旋若干帧，绘制时取最近角度（见 `FootRotCache`）。
    foot_rot: RefCell<Option<Rc<FootRotCache>>>,
    /// 按键态手部三维预烘位图缓存（按 skin_id 失效）。
    hand: RefCell<Option<Rc<HandCache>>>,
    /// 当前加载批次烘进部件位图的色相（度）。手/脚预烘缓存的失效依据之一：
    /// 缓存 key 只看 skin_id 会把换色后的手/脚留在旧颜色（用户实测
    /// "色相旋转没有用"的真因——身体换色、手脚仍旧）。
    tint_hue: Cell<f32>,
    /// 下次决策时刻（idle/wander/jump 重新抽签）。
    decide_ms: Cell<f64>,
    /// 闲逛位移（画布px，相对锚点，±WANDER_RANGE 往返）。
    wander_x: Cell<f32>,
    /// 朝向（1 右 / -1 左）。
    dir: Cell<f32>,
    /// 跳跃起始时刻（0 = 不在跳）。
    jump_start: Cell<f64>,
    /// 钩锁收尾的"落地位移"：钩子离手时把悬挂段最后的位置并入 `wander_x`，
    /// 人物就留在荡到的位置（用户口径：不需要复位，站那儿继续做动作）。
    hook_land_x: Cell<f32>,
    /// 忍者突进起始时刻（0 = 不在突进）。突进期间按 Run 步态推进 `wander_x`。
    dash_start: Cell<f64>,
    /// 人物单侧活动范围（场景 px，由「活动宽度」× 人物宽度算出，每帧刷新）。
    activity_range: Cell<f32>,
    /// 直播（小窗 / 浏览器源）要包住的内容矩形（**屏幕 px**）。
    ///
    /// 由 `draw_parts` **按同一份绘制几何**每帧记下（跳跃/表情/走动/气泡都算进去，
    /// 取各项的最坏值），所以同一配置下逐帧一致、不会让窗子抖。
    ///
    /// 为什么不复用 [`Self::content_bounds`]：那是**桌面覆盖层缩窗**用的，四周留
    /// 96px 粗估环 + 顶部留满 5 颗气泡列（默认字号约 185px）。直播直接沿用它，
    /// 画面里人物头顶就多出一大片空白（2026-12-13 用户反馈：气泡是核心功能必须
    /// 保留，但多余的环必须去掉）。
    live_env: Cell<Option<ScreenRect>>,
    /// 活动等待（ms，由配置每帧刷新）：最后一次键鼠活动后多久才起身。
    wander_wait_ms: Cell<f64>,
    /// 是否已离开键盘进入"自由活动"（走动/跳/坐/钩锁/攻击）。
    ///
    /// ★ 键盘板的显示口径挂在它上面，而不是挂 `action`：用户实测"跳起来、落地坐下，
    /// 键盘又冒出来了"——`action` 只在 Wander/Run 时算走动，Jump 与坐下的 Idle 都被
    /// 当成"在键盘前"，于是键盘反复出现。这里改成一个**粘住**的状态：
    /// 抽到第一个非 Idle 的活动就置 true，一直保持到真实键鼠输入把人叫回键盘。
    free_roam: Cell<bool>,
    /// 本轮 Idle 是否允许坐下（行为方案 `sit_chance` 抽签结果）。默认 true 兼容
    /// 测试直接设 `action=Idle` 的路径；只有 tick_tee 抽签进入 Idle 时才按概率改写。
    sit_allowed: Cell<bool>,
    /// 下次眨眼时刻。
    blink_next: Cell<f64>,
    /// 眨眼结束时刻（now < blink_until = 正在眨）。
    blink_until: Cell<f64>,
    /// 最近按键时间环形记录（auto 表情按"2 秒窗口内次数"判频率）。
    key_times: RefCell<VecDeque<f64>>,
    /// 紧凑样式下的按键气泡（键名 + 起始 ms）。按下时入队，画完按寿命淘汰。
    /// `draw` 是 `&self`，故用 `RefCell`；上限 5 个，防止连打时叠满整屏。
    bubbles: RefCell<Vec<(String, f64)>>,
    /// 气泡寿命（毫秒）：tick 每帧从 config 同步，供无 config 参数的 next_change_ms 与
    /// 入队 retain 共用。缺省 = [`BUBBLE_LIFE_MS_DEFAULT`]。
    bubble_life_ms: Cell<f64>,
    /// 打字注视的平滑值（水平, 垂直），指数趋近目标（见 `EYE_LOOK_TAU_MS`）。
    /// `draw` 是 `&self`，与气泡同理用 Cell。
    eye_look: Cell<(f32, f32)>,
    /// 上次推进 `eye_look` 的时刻（draw 间隔的 dt 来源）。
    eye_look_ms: Cell<f64>,
    /// 上次有效的注视目标（场景画布坐标）+ 时刻。目标短暂消失（慢节奏打字间隙、
    /// 鼠标瞬时静默）时在窗口内沿用，避免眼睛回正又立刻移回、看起来眼神飘忽。
    /// 与手的落点停留窗（HAND_KEY_LINGER_MS）同口径。
    gaze_last: Cell<Option<((f32, f32), f64)>>,
    /// 事件联动的眼睛表情覆盖：`(状态名, 到期时刻)`。优先级低于 JSON 动作的
    /// `eye_override`，高于 `expression_mode` 的模式结果；到点自动回落（见 `expression_now`）。
    /// 用 `RefCell` 而非 `Cell<String>` 才能整只取走——与 `eye_override` 同口径。
    reactive_eye: RefCell<Option<(String, f64)>>,
    // 2026-12-20：悬停人物冒爱心彩蛋已按用户口径删除（浏览器源模式收不到鼠标悬停，
    // 且用户只要单纯的人物动作与敲键盘）——字段、边沿检测与 Hearts 触发一并移除。
    /// Q 弹形变状态（速度驱动的弹簧-阻尼）。`draw`/`next_change_ms` 是 `&self`，
    /// 故用 RefCell；`tick_tee` 每帧推进，`draw` 只读当前形变。
    jelly: RefCell<jelly::JellyState>,
    /// 当前形变快照（`tick_tee` 推进后写入，`draw`/帧门只读，避免 RefCell 借用冲突）。
    jelly_deform: Cell<jelly::JellyDeform>,
    /// Q 弹速率倍率（config.keyboard_pet.jelly_speed 的缓存，tick 时更新）。
    jelly_speed: Cell<f32>,
    /// 表情模式缓存（0=fixed 1=cycle 2=auto，`tick` 里从配置同步；帧门轮询
    /// `next_change_ms` 时没有 config 可用）。
    expr_mode: Cell<u8>,
    /// cycle 轮换间隔缓存（毫秒）。
    cycle_ms: Cell<u32>,
    /// 3D 视角的透视采样缓存（文字位图 + 人物部件）。按来源与四角记账，
    /// 视角不变时逐帧命中；换皮肤时整体清掉，避免旧位图指针复用导致的串图。
    paints: paint::PaintCaches,
    /// jelly 行走旋转位图缓存（按物理目标尺寸预烘，仅实验路径使用）。
    /// env `CURSEEN_JELLY_ROT_CACHE=1` 才启用，默认逐字节走原 `image_rotated` 路径。
    jelly_rot: RefCell<tee::JellyRotCache>,
    /// 实验开关：构造时读一次 env，测试可用 `set_jelly_rot_for_test` 覆盖。
    jelly_rot_on: Cell<bool>,
}

/// 表情/行为抽签的启动熵。
///
/// 基准探针（`--features probe-metrics`）可用 `CURSEEN_PROBE_SEED` 固定种子，
/// 避免同一份代码因进程启动时刻不同而抽到不同表情/睡眠方案，导致前后对比混入
/// 内容差异；普通发行构建不读取该环境变量。
fn initial_boot_seed() -> u64 {
    #[cfg(feature = "probe-metrics")]
    if let Some(seed) = std::env::var("CURSEEN_PROBE_SEED")
        .ok()
        .and_then(|raw| raw.trim().parse::<u64>().ok())
    {
        return seed;
    }
    // 进程启动时刻 → 均匀 u64：同一次运行内恒定（表情不闪烁），
    // 跨启动不同（修复"首次抽签几乎恒同一枚"）。
    let d = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    let t = d.as_secs().wrapping_mul(0x9E37_79B9_7F4A_7C15)
        ^ (d.subsec_nanos() as u64).wrapping_mul(0xBF58_47D3_6C53_A15F);
    t ^ (t >> 31)
}

impl KeyboardPetModule {
    pub fn new(config: &Config) -> Self {
        Self {
            screen: ScreenRect::default(),
            skin: None,
            skin_id: String::new(),
            asset_key: String::new(),
            failed_key: String::new(),
            behavior_root: None,
            left_held: 0,
            right_held: 0,
            mouse_held: 0,
            wheel_pulse_until: Cell::new([f64::NEG_INFINITY, f64::NEG_INFINITY]),
            cursor: (0.0, 0.0),
            mouse_move_ms: Cell::new(f64::NEG_INFINITY),
            mouse_reaction: Cell::new(config.keyboard_pet.mouse_move_reaction),
            move_dir: Cell::new((0.0, 0.0)),
            move_at: Cell::new(f64::NEG_INFINITY),
            kb_last_ms: Cell::new(f64::NEG_INFINITY),
            demand_cursor: Cell::new((-999.0, -999.0)),
            held: HashMap::new(),
            last_key: None,
            hand_key: RefCell::new([None, None]),
            hand_key_t0: Cell::new([0.0, 0.0]),
            hand_key_down: Cell::new([false, false]),
            body_lean_deg: Cell::new(0.0),
            hand_pos: RefCell::new([(0.0, 0.0), (0.0, 0.0)]),
            hand_vel: RefCell::new([(0.0, 0.0), (0.0, 0.0)]),
            hand_init: Cell::new([false, false]),
            hand_pos_ms: Cell::new(0.0),
            dirty: Cell::new(false),
            now_ms: Cell::new(0.0),
            boot_seed: Cell::new(initial_boot_seed()),
            emote_seq: Cell::new(0),
            last_activity: Cell::new(0.0),
            sleeping: Cell::new(false),
            emote_sheet: RefCell::new(None),
            emote_play: RefCell::new(None),
            emote_last_bounce: Cell::new(0.0),
            emote_last_angry: Cell::new(f64::NEG_INFINITY),
            emote_last_intensity: Cell::new(0),
            emote_next_zzz: Cell::new(0.0),
            sleep_zzz_count: Cell::new(0),
            sleep_streak: Cell::new(0),
            sleep_rest_until: Cell::new(0.0),
            game_sheet: RefCell::new(None),
            particle_sheet: RefCell::new(None),
            weapon_sheet_id: RefCell::new(String::new()),
            emote_sheet_id: RefCell::new(String::new()),
            particle_sheet_id: RefCell::new(String::new()),
            particles: RefCell::new(particles::Particles::new()),
            attack: RefCell::new(None),
            hook: RefCell::new(None),
            held_weapon: Cell::new(props::Weapon::Hammer),
            unarmed: Cell::new(false),
            punch_start: Cell::new(f64::NEG_INFINITY),
            weapon_rot_lock_until: Cell::new(0.0),
            weapon_switch_start: Cell::new(f64::NEG_INFINITY),
            sleep_weapon: Cell::new(tee::SleepWeapon::Hide),
            last_sleep_weapon: Cell::new(None),
            input_since_wake: Cell::new(false),
            sleep_weapon_bake: RefCell::new(None),
            debug_sleep_anchor: Cell::new((0.0, 0.0, 0.0)),
            debug_weapon_override: Cell::new(None),
            behavior: Cell::new(behavior::Behavior::default()),
            loaded_behavior_id: RefCell::new(String::new()),
            action_signature: RefCell::new(String::new()),
            typing_emotion: RefCell::new(behavior::TypingEmotion::default()),
            actions: actions::Actions::empty(),
            recover_until: Cell::new(0.0),
            approach: Cell::new(false),
            stood_for_decision: Cell::new(false),
            force_sit_until: Cell::new(0.0),
            front_sit_until: Cell::new(0.0),
            force_sleep_until: Cell::new(0.0),
            eye_override: RefCell::new(None),
            action: Cell::new(KeyboardPetAction::Idle),
            gait_phase: Cell::new(0.0),
            foot_rot: RefCell::new(None),
            hand: RefCell::new(None),
            tint_hue: Cell::new(0.0),
            decide_ms: Cell::new(2000.0),
            wander_x: Cell::new(0.0),
            dir: Cell::new(1.0),
            jump_start: Cell::new(0.0),
            hook_land_x: Cell::new(0.0),
            dash_start: Cell::new(0.0),
            activity_range: Cell::new(0.0),
            live_env: Cell::new(None),
            wander_wait_ms: Cell::new(TYPE_EXIT_LINGER_MS),
            free_roam: Cell::new(false),
            sit_allowed: Cell::new(true),
            blink_next: Cell::new(3000.0),
            blink_until: Cell::new(0.0),
            key_times: RefCell::new(VecDeque::new()),
            bubbles: RefCell::new(Vec::new()),
            bubble_life_ms: Cell::new(BUBBLE_LIFE_MS_DEFAULT),
            eye_look: Cell::new((0.0, 0.0)),
            eye_look_ms: Cell::new(0.0),
            gaze_last: Cell::new(None),
            reactive_eye: RefCell::new(None),
            jelly: RefCell::new(jelly::JellyState::new()),
            jelly_deform: Cell::new(jelly::JellyDeform::default()),
            jelly_speed: Cell::new(5.0),
            expr_mode: Cell::new(0),
            cycle_ms: Cell::new(6000),
            paints: paint::PaintCaches::default(),
            jelly_rot: RefCell::new(tee::JellyRotCache::default()),
            jelly_rot_on: Cell::new(
                std::env::var("CURSEEN_JELLY_ROT_CACHE").ok().as_deref() == Some("1"),
            ),
        }
    }

    /// 取（或首次构建）当前皮肤的脚部旋转帧。换皮肤时 skin_id 变化自动重建。
    fn foot_rot_cache(
        &self,
        skin_id: &str,
        back: &Rc<RgbaBitmap>,
        front: &Rc<RgbaBitmap>,
        hr: Option<(&Rc<RgbaBitmap>, &Rc<RgbaBitmap>)>,
    ) -> Rc<FootRotCache> {
        let mut cache = self.foot_rot.borrow_mut();
        if let Some(existing) = cache.as_ref() {
            if existing.skin_id == skin_id {
                return Rc::clone(existing);
            }
        }
        let built = Rc::new(FootRotCache::new(
            skin_id,
            back,
            front,
            hr.map(|t| t.0),
            hr.map(|t| t.1),
        ));
        *cache = Some(Rc::clone(&built));
        built
    }

    /// 预烘缓存的失效键：皮肤名 + 当前色相。换色也必须重烘手脚。
    fn bake_key(&self) -> String {
        format!("{}|{}", self.skin_id, self.tint_hue.get())
    }

    /// 取手部预烘缓存（静止 + 按键）；换 skin_id 或色相失效。
    fn hand_cache(&self, skin: &PartsSkin) -> Option<Rc<HandCache>> {
        HandCache::for_skin(
            &mut self.hand.borrow_mut(),
            &self.bake_key(),
            &skin.hands_rest,
            &skin.hands,
        )
    }

    pub fn set_screen(&mut self, screen: ScreenRect) {
        self.screen = screen;
    }

    /// 用 OS 实时键态清掉 `held` 里丢失 `WM_KEYUP` 的滞留键（A/D 键帽永远卡在
    /// 按下色的真因：游戏里长按 A/D 时钩子偶发丢 KeyUp）。判据由 frame 注入
    /// [`crate::platform::input::keyboard::physical_key_down`]，与虚拟键盘同款
    /// 机制——模块不碰 OS，单测靠桩闭包。鼠标码在该判据里恒真，不受影响。
    pub fn reconcile_held(&mut self, physically_down: impl Fn(KeyCode) -> bool) {
        let stale: Vec<String> = {
            let mut stale = Vec::new();
            self.held.retain(|name, (code, _)| {
                let keep = physically_down(*code);
                if !keep {
                    stale.push(name.clone());
                }
                keep
            });
            stale
        };
        if stale.is_empty() {
            return;
        }
        // ★ 只清 held 不够：left_held/right_held 是图层式皮肤"该不该画手"的唯一判据，
        // last_key 决定画哪一帧爪子。丢 KeyUp 时它们会和 held 一起滞留——手永远停在
        // 按下帧，next_change_ms 也会因为 left_held>0 永远返回 Some(50) 空转。
        // 计数按"每张按下图只画一只手"的语义从权威 held 重算（saturating 防溢出）。
        self.left_held = 0;
        self.right_held = 0;
        for &(code, n) in self.held.values() {
            if n == 0 {
                continue;
            }
            match hand_of(&code) {
                Some(Hand::Left) => {
                    self.left_held = self.left_held.saturating_add(n);
                }
                Some(Hand::Right) => {
                    self.right_held = self.right_held.saturating_add(n);
                }
                None => {}
            }
        }
        // ★ 手按着的键被对账删掉时，手也必须松开：hand_key_down 是按下帧的唯一判据
        // （scene/tee 都读它），不清就会永久停在按下帧。
        for code in &stale {
            self.release_hand_key(code);
        }
        // last_key 指向被对账删掉的键时，回落到仍按着的键（取最小保证同帧确定）。
        if self
            .last_key
            .as_deref()
            .is_some_and(|k| !self.held.contains_key(k))
        {
            self.last_key = self
                .held
                .iter()
                .filter(|(_, (_, n))| *n > 0)
                .map(|(k, _)| k.clone())
                .min();
        }
        self.dirty.set(true);
    }

    /// 注入真实光标位置（物理像素）。鼠标跟随时靠它把光标映射到鼠标垫矩形里。
    pub fn set_cursor(&mut self, x: f32, y: f32) {
        if (self.cursor.0 - x).abs() > 0.5 || (self.cursor.1 - y).abs() > 0.5 {
            let (dx, dy) = (x - self.cursor.0, y - self.cursor.1);
            let len = dx.hypot(dy);
            if len > 1.5 {
                self.move_dir.set((dx / len, dy / len));
                self.move_at.set(self.now_ms.get());
            }
            self.cursor = (x, y);
            // 光标位置与最近移动时刻始终记录（键盘上的小鼠标随动 / 手跟随都要用）。
            // "这次移动算不算数"由档位谓词决定（见 `MouseReactionMode`）：
            // - 手跟随：三档都跟（`mouse_hand_following` 读 `mouse_move_ms`）——只要它
            //   本来就在键盘前，纯移动时手就贴指示器；仅手部跟随/按键时注视两档到此为止；
            // - 眼睛追鼠标：`gaze_anchor` 读 `mouse_move_recent` 且只认完整反应档；
            // - 把桌宠叫回/钉在键盘前（`interacting`、续 `kb_last_ms`、唤醒 `note_activity`）：
            //   只有完整反应档。另两档纯移动不打断走动/休息/睡眠。
            // 鼠标按键是另一条强信号（走 held/事件），三档都会叫回、唤醒、续活动；是否进一步
            // 驱动眼神/倾身/连点表情由 `full_button_react()`（按键时注视/完整反应）决定。
            let mode = self.mouse_reaction.get();
            self.mouse_move_ms.set(self.now_ms.get());
            if mode.recall_on_move() {
                self.kb_last_ms.set(self.now_ms.get());
            }
            self.dirty.set(true);
            if mode.recall_on_move() {
                // 移动鼠标算"活动"（唤醒瞌睡），但**不算打字**——见 note_activity。
                self.note_activity();
            }
        }
    }

    /// 鼠标整组随光标要额外平移多少（画布 px，**物理光标方向**）。
    ///
    /// 参考 KuroCat 的 `onGlobalMouseMove`：鼠标件不真的跟着光标走位，只按光标在屏幕
    /// 里的归一化位置（-1..1）做一段整体位移——目的是"看起来活着"，不是还原一只鼠标。
    /// 幅度要够大才看得出来，同时又必须落在键盘板的内衬里（`BEZEL_U`），否则会顶到外框。
    /// ★ 方向是物理光标方向，**不是屏幕方向**：桌宠坐在键盘对面、整板转了 180°，
    /// 所以物理鼠标左移时，虚拟鼠标在屏幕上右移（与键位翻转同一条规则）。
    /// ★ 活动范围约束（2026-12-15 用户截图实测）：键区与鼠标件水平相邻的布局里
    /// （game：键右缘 ≈6.5u、鼠标左缘 ≈6.65u），±16px 足以越过缝隙压到键帽上。
    /// 钳制是**几何判据**（键帽/鼠标两组静止 bbox 的分离关系，见
    /// `PetBoard::clamp_mouse_shift`），不是魔法常数——换布局自适应。手落点与
    /// 眼睛注视吃同一份钳制后的位移（单一来源），不会出现"手落键帽上、鼠标在旁边"。
    fn mouse_shift(&self) -> (f32, f32) {
        /// 光标到屏幕边缘时的最大位移（画布 px）。键盘板内衬 0.5u ≈ 30 画布 px，
        /// 留一半余量给圆角与四舍五入。
        const MAX_PX: f32 = 16.0;
        let (sw, sh) = (self.screen.w as f32, self.screen.h as f32);
        if sw <= 0.0 || sh <= 0.0 {
            return (0.0, 0.0);
        }
        let nx = (self.cursor.0 - self.screen.x as f32) / sw * 2.0 - 1.0;
        let ny = (self.cursor.1 - self.screen.y as f32) / sh * 2.0 - 1.0;
        if !nx.is_finite() || !ny.is_finite() {
            return (0.0, 0.0);
        }
        let raw = (nx.clamp(-1.0, 1.0) * MAX_PX, ny.clamp(-1.0, 1.0) * MAX_PX);
        self.skin
            .as_ref()
            .and_then(|s| s.kb_layout.as_ref())
            .map(|kb| kb.clamp_mouse_shift(raw.0, raw.1))
            .unwrap_or((0.0, 0.0))
    }

    /// 皮肤根目录：`<exe 目录>/assets/Keyboard`（老安装回退 `assets/DeskPet`，
    /// 见 `paths::keyboard_pet_dir`）。
    pub fn skin_root() -> PathBuf {
        crate::core::paths::keyboard_asset_dir()
    }

    /// 配置来源的图集 id → 单段文件名路径；空串回落 `default`，非法名按缺失处理。
    /// 调用方用 `Some(None)` 负缓存，非法 id 也只 warn 一次、不逐帧重读。
    fn sheet_path(root: &std::path::Path, dir: &str, id: &str) -> Option<std::path::PathBuf> {
        let id = if id.is_empty() { "default" } else { id };
        if !actions::readable_asset_id(id) {
            log::warn!("键盘桌宠图集名非法（按缺失处理）：{id}");
            return None;
        }
        Some(root.join(dir).join(format!("{id}.png")))
    }

    /// 离屏探针用：把行为方案（behavior / typing_emotion / actions）的加载根改到
    /// 别处（例如 `core::paths::module_temp_dir(..)` 下的草稿目录），皮肤、武器、
    /// 表情与粒子图集仍走 [`Self::skin_root`]。`None` 恢复默认。
    ///
    /// `#[doc(hidden)]`：不属于公共 API，仅供 `examples/kbpet_scene_probe.rs`。
    #[doc(hidden)]
    pub fn set_behavior_root(&mut self, root: Option<PathBuf>) {
        self.behavior_root = root;
        // 组合 key 里含这个根，清掉旧 key 才会重载；skin_id 也清，否则
        // `test_injected`（皮肤已载入 + key 为空）会把重载挡回去。
        self.asset_key.clear();
        self.failed_key.clear();
        self.skin_id.clear();
    }

    /// 载入皮肤（幂等）。返回是否发生了重载。
    ///
    /// ★ 给"覆盖层内容区域"用：区域取决于桌宠目标矩形的**宽高比**，而宽高比来自
    /// 皮肤的**场景尺寸**——皮肤没载入就算不出区域，覆盖层第一帧会按整窗分配
    /// 一份 7.9MB 的整屏后备缓冲（1080p），第二帧缩窗时那份缓冲才被释放，
    /// 而进程里还留着它的残账。首帧之前先载入即可避开这一整块。
    pub fn load_skin(&mut self, cfg: &crate::core::config::Config) -> bool {
        self.ensure_skin(cfg)
    }

    /// 三类资源 id / 布局 / 行为 / **vk 风格与覆盖** 任一变了 / 首次使用 → 载入。
    /// 返回是否发生了重载。
    ///
    /// 各 id + vk 风格选择拼成 key 判断"要不要重载"：换其一都要重建 PartsSkin。
    /// 键帽配色 2026-12-14 起跟随 vk 风格（`style::resolve`），所以 vk 的风格选择
    /// 与该风格上的用户覆盖也在判据里；风格 JSON 本体被改走资产热更新
    /// （`reload_assets` 清缓存后这里重算）。
    fn ensure_skin(&mut self, cfg: &crate::core::config::Config) -> bool {
        let pet = &cfg.keyboard_pet;
        *self.weapon_sheet_id.borrow_mut() = pet.weapon_sheet.clone();
        *self.emote_sheet_id.borrow_mut() = pet.emote_sheet.clone();
        *self.particle_sheet_id.borrow_mut() = pet.particle_sheet.clone();
        let vk = &cfg.virtual_keyboard;
        let overrides = vk.style_overrides.get(&vk.style);
        let params_for_layout = vk.params.get(&vk.layout);
        // ★ 先算组合 key 并早退，再做 resolve/VkConfig::load：ensure_skin 在 tick 里
        // 每帧都跑，若先 resolve 会每帧做一次 compose + resolver 并清皮肤解析缓存。
        let key = format!(
            "{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{:?}|{}|{}|{}|{}|{}|{}|{}|{:?}|{:?}|{:?}",
            pet.skin,
            vk.layout,
            pet.behavior,
            pet.weapon_sheet,
            pet.emote_sheet,
            pet.particle_sheet,
            pet.hue_rotate,
            pet.compact_keyboard,
            vk.key_size,
            vk.style,
            overrides,
            vk.opacity,
            vk.highlight,
            vk.press_sink,
            vk.scale,
            vk.border_width,
            vk.hue_shift,
            params_for_layout.is_some(),
            params_for_layout,
            vk.style_overrides,
            self.behavior_root,
        );
        let test_injected = self.asset_key.is_empty()
            && !self.skin_id.is_empty()
            && self.skin_id == pet.skin;
        if self.skin.is_some() && (self.asset_key == key || test_injected) {
            return false;
        }
        if self.skin.is_none() && self.failed_key == key {
            return false;
        }
        let resolved = style::resolve_for_pet(vk);
        let ids = modular::SkinIds {
            skin: &pet.skin,
            layout: &vk.layout,
            hue: pet.hue_rotate,
            style: resolved.style,
            compact: pet.compact_keyboard,
            key_size: resolved.unit.unwrap_or(vk.key_size as f32),
        };
        let skin_id = if ids.skin.trim().is_empty() || ids.skin.starts_with('_') {
            // `_` 前缀是共享资源目录（`_shared`），不是皮肤——历史上配置里混进过
            // "_shared"，每帧重试刷屏 WARN 且键盘桌宠空白。直接回落随包出厂形象
            // （`sections::default_keyboard_pet_skin`，现为 twintri）。
            "twintri"
        } else if !actions::readable_asset_id(ids.skin) {
            log::warn!("键盘桌宠皮肤名非法（按出厂皮肤回落）：{}", ids.skin);
            "twintri"
        } else {
            ids.skin
        };
        let ids = modular::SkinIds {
            skin: skin_id,
            ..ids
        };
        // 只有一条加载路径：`skins/<id>.png` + 程序固化的切图/动作/配色。
        // 旧的 `skin.json`（bongocat 图层式）格式已随键盘猫内容移除——桌宠是 DDNet 改版，
        // 皮肤只有"一张 PNG"这一种形态。
        let pet_root = Self::skin_root();
        // 行为方案可被探针重定向到临时目录（见 `set_behavior_root`）；其余资产仍读
        // 真实资产根。默认 `None` 时两者是同一个根。
        let behavior_root = self
            .behavior_root
            .clone()
            .unwrap_or_else(|| pet_root.clone());
        let loaded: Result<PartsSkin, String> = match modular::load(&pet_root, &ids) {
            Ok(Some(s)) => Ok(s),
            Ok(None) => Err(format!("缺 skins/{}.png（皮肤不存在）", ids.skin)),
            Err(e) => Err(format!("模块化加载失败：{e}")),
        };
        match loaded {
            Ok(skin) => {
                log::info!(
                    "键盘桌宠皮肤已加载：{}（部件画布 {}x{}，场景 {}x{}；组合 {key}）",
                    ids.skin,
                    skin.canvas.0,
                    skin.canvas.1,
                    skin.scene.0,
                    skin.scene.1,
                );
                self.skin = Some(skin);
                self.skin_id = ids.skin.to_string();
                self.tint_hue.set(ids.hue);
                self.failed_key.clear();
                self.asset_key = key;
                // 换皮肤/换布局/换三类图集后旧位图的指针可能被复用，缓存整体作废。
                self.paints.clear();
                self.jelly_rot.borrow_mut().clear();
                self.game_sheet.borrow_mut().take();
                // 睡眠靠背武器位图烘自旧图集，key 又不含图集 id，必须一起作废。
                self.sleep_weapon_bake.borrow_mut().take();
                self.emote_sheet.borrow_mut().take();
                self.particle_sheet.borrow_mut().take();
                self.particles.borrow_mut().clear();
                self.reload_behavior(cfg, &behavior_root);
                self.dirty.set(true);
                true
            }
            Err(e) => {
                log::warn!("键盘桌宠皮肤 {} 加载失败：{e}", ids.skin);
                self.skin = None;
                self.skin_id.clear();
                self.asset_key.clear();
                self.failed_key = key;
                // 皮肤缺失/损坏不能吞掉行为热更新：行为文件同属全局资产对账。
                self.reload_behavior(cfg, &behavior_root);
                false
            }
        }
    }

    /// 行为方案/情绪强度表/动作表与皮肤解耦重载：坏文件回退默认，不让桌宠黑屏。
    /// 外观字段变化也会走到这里，因此只有行为/动作内容真的变了才结束动作会话。
    fn reload_behavior(&self, cfg: &Config, behavior_root: &std::path::Path) {
        let pet = &cfg.keyboard_pet;
        let behavior = behavior::load(behavior_root, &pet.behavior);
        let typing_emotion = behavior::load_typing_emotion(behavior_root, &pet.behavior);
        let loaded_actions = actions::load(behavior_root, &pet.behavior);
        let signature = format!("{behavior:?}|{loaded_actions:?}");
        let behavior_changed =
            self.loaded_behavior_id.borrow().as_str() != pet.behavior.as_str()
                || self.action_signature.borrow().as_str() != signature.as_str();
        self.loaded_behavior_id.replace(pet.behavior.clone());
        self.action_signature.replace(signature);
        self.behavior.set(behavior);
        self.typing_emotion.replace(typing_emotion);
        // `Actions::replace` 会连 active 与冷却一起清零；外观变化重载时不能走它。
        if behavior_changed {
            self.actions.replace(loaded_actions);
            self.reset_action_session();
        }
    }

    /// 【仅测试】模拟"皮肤已载入、需要补一帧"。
    #[cfg(test)]
    pub(crate) fn mark_dirty_for_test(&mut self) {
        self.dirty.set(true);
    }

    /// 【仅测试】打开/关闭 jelly 旋转缓存实验（不读进程 env，避免并行测试互相干扰）。
    #[cfg(test)]
    pub(crate) fn set_jelly_rot_for_test(&self, on: bool) {
        self.jelly_rot_on.set(on);
    }

    /// 外部（资产重扫）触发重载。
    pub fn reload_assets(&mut self) -> bool {
        self.skin = None;
        self.skin_id.clear();
        self.asset_key.clear();
        // 资产变了要允许重试上次失败的组合（用户补上缺失的 PNG 就应自动恢复）。
        self.failed_key.clear();
        // ★ 三类"从磁盘扫出来"的资产都要清缓存，否则改了 PNG 只有身体换色、
        // 手/脚/表情/武器仍是旧位图：
        // skin_key 只含 id+色相，同名文件替换时按 key 命中旧缓存，必须显式作废。
        self.emote_sheet.borrow_mut().take();
        self.game_sheet.borrow_mut().take();
        // 武器图集换了，靠背睡的烘焙位图也失效（key 不含图集 id，必须显式清）。
        self.sleep_weapon_bake.borrow_mut().take();
        self.particle_sheet.borrow_mut().take();
        self.particles.borrow_mut().clear();
        self.foot_rot.borrow_mut().take();
        self.hand.borrow_mut().take();
        self.paints.clear();
        self.jelly_rot.borrow_mut().clear();
        self.dirty.set(true);
        true
    }

    /// tee 行为推进：决策抽签（idle/wander/run/jump）、往返位移、跳跃抛物线、眨眼。
    /// 相位推进用**带符号**位移——判据与口径见 `tee_pose` 与 `advance_gait_phase`。
    fn tick_tee(&self, tick: &Tick) {
        let now = tick.elapsed_ms;
        let dt = tick.dt_ms.max(0.0) as f64 / 1000.0;
        // 粒子按真实帧间隔推进（官方 Update 的 0.05s 摩擦步长在模块内实现）。
        self.particles.borrow_mut().update(dt as f32);
        let beh = self.behavior.get();
        // 活动范围：面板「活动宽度」优先；0 = 老配置，沿用行为方案里的 `wander.range_px`。
        let range = if self.activity_range.get() > 0.0 {
            self.activity_range.get() as f64
        } else {
            beh.wander_range
        };
        // 常驻武器随时间轮换：6 种循环（锤→枪→散弹→榴弹→激光→手里剑），
        // 把官方全部武器都亮一遍。
        // 攻击期间保持攻击武器不被轮换打断；攻击结束后的后摇缓冲内也不换——
        // 等开火/后坐/挥击收尾完整播完，再让 auto_weapon 槽位接管（用户实测
        // "榴弹炮后摇没结束就切成激光枪"）。打字/睡眠/钩锁只是不显示，槽位照常走。
        if !self.unarmed.get()
            && self.attack.borrow().is_none()
            && self.now_ms.get() >= self.weapon_rot_lock_until.get()
        {
            let new_weapon = props::auto_weapon(self.now_ms.get());
            if new_weapon != self.held_weapon.get() {
                // ★ 换枪 = 切枪（QmClient 同款，2026-12-12 用户口径）：只在武器当前
                // 可见时起播动画。打字/睡眠/钩锁期槽位照常轮换但不画武器，此时不记录
                // 起点——否则动画在不可见期过期，显示出来时旋转已归零（用户报"切枪没
                // 旋转"）。JSON `weapon_switch.ms` = 0 关闭；启动首帧槽位未跨不触发。
                if self.weapon_visible_now() {
                    self.weapon_switch_start.set(self.now_ms.get());
                }
                self.held_weapon.set(new_weapon);
                self.dirty.set(true);
            }
        }
        // 强制状态到点先收场（坐/睡/眼睛覆盖），恢复期由下面统一处理。
        self.expire_forced(now);
        // 打字或用鼠标 → 放下手里的事，走回中央准备按键。
        // ★ 只有**键盘板上真实存在**的键才算（布局没设的键不进入打字，见 `on_board`）。
        let typing_held = self.typing_held();
        if typing_held {
            // 按住期间持续续上滞留时钟：丢 KeyUp / 对账清键时也不会"松手即走"。
            self.kb_last_ms.set(now);
        }
        // 纯光标移动只有完整反应档才算"要按键了/正在用鼠标"；其余档位不因此把桌宠
        // 叫回或钉在键盘前（按键仍走 typing_held 的强信号）。
        let interacting = typing_held || self.mouse_move_recalls();
        // 睡眠是最高优先级的休息态：只由真实键鼠输入（KeyUp/KeyDown 的 wake_up）
        // 或 JSON 强制 sleep 到期（expire_forced）唤醒。不再用 `actions.due` 唤醒——
        // 随机 emote 权重池 interval 恒 due，会把刚入睡的宠物立刻叫醒（永远睡不着）。
        // 恢复后下一轮抽签照常执行排队的动作，无需在这里抢跑。
        let recovering = now < self.recover_until.get();
        let mut ctx = self.action_ctx(now, interacting);
        ctx.idle_pose &= !recovering;
        ctx.front_sit &= !recovering;
        ctx.standing = ctx.idle_pose && !self.resting_sit();
        ctx.can_play = !self.sleeping.get()
            && !recovering
            && !self.approach.get()
            // 打字坐姿（含松手后的滞留）不接游戏动作：手在键盘上，别掏武器。
            && self.action.get() != KeyboardPetAction::Type
            && self.attack.borrow().is_none()
            && self.hook.borrow().is_none()
            && !self.punch_active();
        let step = self.actions.tick(now, &ctx);
        if step.ended {
            self.dirty.set(true);
        }
        if let Some(f) = step.fired {
            self.apply_fired(now, &f);
            self.dirty.set(true);
        }
        // 睡眠/坐姿不推进行为；眨眼照常
        if !self.sleeping.get() {
            if interacting {
                // 真实键鼠输入 = 要按键了：键盘重新成为工作区，画回来（人正走回来/已到位）。
                // 若正在正面坐着，输入立即叫停当前坐姿手势并起身，不让前坐姿态盖住走回/打字。
                if self.front_sitting() {
                    self.actions.stop();
                    self.dirty.set(true);
                }
                self.front_sit_until.set(0.0);
                self.free_roam.set(false);
                self.tick_approach(now, dt, beh, recovering);
            } else {
                self.approach.set(false);
                // 正面坐着活动到期：收起前置姿态，站定后再交回常规决策（规则同睡醒/起立）。
                let front_until = self.front_sit_until.get();
                if front_until > 0.0 && now >= front_until {
                    self.front_sit_until.set(0.0);
                    self.begin_recover(now, STAND_MS);
                    self.stood_for_decision.set(true);
                    self.decide_ms.set(now + STAND_MS);
                }
                let front_active = self.front_sitting();
                // 打字 → 游戏动作也要过渡：松手后保持坐姿「活动等待」秒
                // （面板可调，默认/最低 5s、最高 30s），到点先起立站定 `STAND_MS`，
                // 再交给常规抽签（用户口径：别一松手就走）。
                let linger_ms = self.wander_wait_ms.get();
                let typing = self.action.get() == KeyboardPetAction::Type;
                let lingering = typing && now - self.kb_last_ms.get() < linger_ms;
                // 零概率且无动作表 = 纯数据定义的「仅打字」：活动等待照常收尾，之后不抽任何活动，
                // 原地待机/旁观坐姿；不会周期性起立。活动等待仍由 Tee 形象的滑条决定。
                let inert = beh.activity_weight() == 0 && !self.actions.has_clips();
                if inert { self.stood_for_decision.set(false); self.sit_allowed.set(true); }
                if typing && !lingering {
                    self.begin_recover(now, STAND_MS);
                    if !inert {
                        self.stood_for_decision.set(true);
                        self.decide_ms.set(now + STAND_MS);
                    }
                }
                if !lingering
                    && self.jump_start.get() > 0.0
                    && now - self.jump_start.get() > beh.jump_duration_ms
                {
                    self.jump_start.set(0.0);
                    self.action.set(KeyboardPetAction::Idle);
                }
                if !lingering
                    && !inert
                    && !front_active
                    && now >= self.decide_ms.get()
                    && !recovering
                    && !self.actions.is_active(now)
                    && !self.punch_active()
                    // 强制坐姿有效期内不能被常规决策当成“空闲坐”打断；
                    // 到点由 expire_forced 先进入站起恢复。
                    && self.force_sit_until.get() <= now
                {
                    // 坐着时先站起来再抽签：不要从坐姿瞬切成奔跑（用户口径）。
                    if self.resting_sit() {
                        self.begin_recover(now, STAND_MS);
                        self.stood_for_decision.set(true);
                        self.decide_ms.set(now + STAND_MS);
                    } else {
                        self.stood_for_decision.set(false);
                        // 抽签：模数 = 概率总和（概率不必和为 100，按累计阈值判定）。
                        let wander_end = beh.wander_chance;
                        let run_end = wander_end + beh.run_chance;
                        let idle_end = run_end + beh.idle_chance;
                        let attack_end = idle_end + beh.attack_chance;
                        let hook_end = attack_end + beh.hook_chance;
                        let jump_end = hook_end + beh.jump_chance;
                        // ★ 入睡概率（2026-12-12）：与走/跑/钩锁同池的普通人物事件。
                        // 连睡窗口内权重按倍率提高，达上限则归零、强制起来活动一次。
                        let streak = self.sleep_streak.get();
                        let sleep_w = if self.now_ms.get() < self.sleep_rest_until.get() {
                            // 自动醒来后的清醒期：强制先活动一阵（"起来活动"），不接睡。
                            0
                        } else if streak >= beh.sleep_streak_max.max(1) {
                            0
                        } else if streak > 0 {
                            beh.sleep_chance * beh.sleep_streak_boost_pct / 100
                        } else {
                            beh.sleep_chance
                        };
                        let sleep_end = jump_end + sleep_w;
                        // ★ 抽签必须过哈希（roll_u64，与表情抽签/入睡武器同口径），不能裸
                        // `now % total`：抽签与决策间隔共享裸毫秒会构成确定性动力系统——
                        // 间隔映射 g(x)=(2x+100) mod 1700 有不动点 x=1600，落入后每觉恒
                        // 3400ms、抽签残差按固定步进循环（"复读机"行为）。哈希打散时间相关性。
                        let r = ((actions::roll_u64(now, 0) ^ self.boot_seed.get())
                            % sleep_end.max(1) as u64) as u32;
                        // 入睡命中：走概率路径、不靠空闲计时器。真输入才清连睡计数
                        // （在 note_activity），自动醒续睡则累加（见 zzz 冒够处）。
                        let sleep_picked = sleep_w > 0 && r >= jump_end;
                        if sleep_picked {
                            self.enter_sleep(now, beh);
                        }
                        let mut picked_idle = false;
                        if !sleep_picked {
                        // 武器/钩锁属于**非打字时的常规动作集**：只在站定时抽中。
                        // 有 actions 表时由 JSON 接管（单一调度器），旧 special 抽签只作缺省回退。
                        // ★ 不再瞬移到中央：用户口径是"先恢复状态再执行"，站定时人物
                        // 本来就在原地；走动/坐姿中抽中直接跳过这一轮。
                        let mut fx_fired = false;
                        let can_act = self.action.get() == KeyboardPetAction::Idle
                            && !self.resting_sit()
                            && !self.actions.has_clips();
                        if r >= idle_end && r < attack_end && can_act {
                            self.start_attack(None);
                            self.free_roam.set(true);
                            fx_fired = true;
                        } else if r >= attack_end && r < hook_end && can_act {
                            self.start_hook();
                            self.free_roam.set(true);
                            fx_fired = true;
                        }
                        // 换向：朝向与位移方向一致，撞边后还会自动反向
                        if !fx_fired && r < wander_end
                            || !fx_fired && r < run_end
                            || !fx_fired && (hook_end..jump_end).contains(&r)
                        {
                            // 离开键盘去走动/跳：从这个瞬间起键盘就不再是"当前工作区"，
                            // 直到真实键鼠输入把人叫回来（见 `free_roam` 的说明）。
                            self.free_roam.set(true);
                            if r < wander_end || r < run_end {
                                self.action.set(if r < wander_end {
                                    KeyboardPetAction::Wander
                                } else {
                                    KeyboardPetAction::Run
                                });
                                if self.wander_x.get().abs() as f64 > range * 0.67 {
                                    self.dir.set(-self.wander_x.get().signum());
                                } else if r.is_multiple_of(2) {
                                    self.dir.set(-self.dir.get());
                                }
                            } else {
                                self.action.set(KeyboardPetAction::Jump);
                                self.jump_start.set(now);
                                // 官方 AirJump 两颗（effects.cpp:26-46），与皮肤无关。
                                self.particles.borrow_mut().push_request(particles::Burst::Jump);
                            }
                        } else if !fx_fired && r < idle_end {
                            self.action.set(KeyboardPetAction::Idle);
                            picked_idle = true;
                            // 坐下倾向与动作抽签解耦：用独立整数 hash 掷 sit_chance，
                            // 没掷中则这次 Idle 只是站着待机，不触发旁观坐姿。
                            let roll = ((now as u64).wrapping_mul(0x9E37_79B9) % 100) as u32;
                            self.sit_allowed.set(roll < beh.sit_chance);
                        }
                        } // end if !sleep_picked
                        // 抽到 Idle 用专门的"发呆停留"（几秒），其它动作用普通决策间隔。
                        let (hold_min, hold_span) = if picked_idle {
                            (beh.idle_hold_min_ms, beh.idle_hold_span_ms)
                        } else {
                            (beh.decide_min_ms, beh.decide_span_ms)
                        };
                        // 间隔 jitter 同样过哈希：裸 `now % span` 与抽签共振出不动点循环。
                        self.decide_ms.set(
                            now + hold_min
                                + (actions::roll_u64(now, 1) % hold_span.max(1.0) as u64) as f64,
                        );
                    }
                }
                // 忍者突进（200ms）：按 Run 步态真位移，速度和步幅独立于常规走动，
                // 否则 `run_speed=110` 只有 22px，看不出"突进"。
                let dashing = now < self.dash_start.get() + props::NINJA_DASH_MS
                    && self.dash_start.get() > 0.0;
                if dashing {
                    self.action.set(KeyboardPetAction::Run);
                }
                // 步态相位由“走过的距离”推进：速度/步幅周期固定，换向只改方向不改节拍。
                // 37/55 是独立调出的画布节奏值：除以各自速度得周期秒数，与"官方 100/200
                // 游戏 px"之间没有统一换算系数（0.37 与 0.275 并不相等，别硬凑口径）。
                let (speed, period) = if dashing {
                    (props::NINJA_DASH_SPEED, props::NINJA_DASH_PERIOD)
                } else {
                    match self.action.get() {
                        KeyboardPetAction::Wander => (beh.walk_speed, beh.walk_period),
                        KeyboardPetAction::Run => (beh.run_speed, beh.run_period),
                        _ => (0.0, 1.0),
                    }
                };
                if speed > 0.0 {
                    // ★ 相位必须带**位移方向**：官方 WalkTime/RunTime = fmod(Position.x, 100/200)，
                    // 向左移动时数值递减、动画自然倒放（run_left 正是按"倒着播"烘的数据）。
                    // 曾恒用正速度 → 向左跑时整条腿的循环方向与游戏相反（肉眼像倒着跑）。
                    let phase = keyboard_pet_motion::advance_gait_phase(
                        self.gait_phase.get(),
                        self.dir.get() as f64 * speed,
                        period,
                        dt,
                    );
                    self.gait_phase.set(phase);
                    // 奔跑烟：官方 SkidTrail 用 part_smoke（effects.cpp:147-163），
                    // 节流 120ms，否则一帧一颗会糊满屏；走动不出烟。
                    if self.action.get() == KeyboardPetAction::Run {
                        self.particles.borrow_mut().run_smoke(now, 120.0);
                    }
                    let nx = self.wander_x.get() as f64 + self.dir.get() as f64 * speed * dt;
                    let (nx, hit_edge) = if nx > range {
                        (range, true)
                    } else if nx < -range {
                        (-range, true)
                    } else {
                        (nx, false)
                    };
                    if hit_edge {
                        self.dir.set(-self.dir.get());
                        // 撞墙 → 官方 oop（6 秒节流，避免来回撞连刷）；痛苦眼由
                        // play_emote(Oop) 按官方关联自动派生。
                        if now - self.emote_last_bounce.get() > 6_000.0 {
                            self.emote_last_bounce.set(now);
                            self.play_emote(emote::Emote::Oop);
                        }
                    }
                    self.wander_x.set(nx as f32);
                }
            }
        }
        // 眨眼：间隔与时长来自行为方案（jitter 过哈希，理由同主抽签）。
        if now >= self.blink_next.get() {
            self.blink_until.set(now + beh.blink_duration_ms);
            let span = beh.blink_span_ms.max(1.0) as u64;
            self.blink_next
                .set(now + beh.blink_min_gap_ms + (actions::roll_u64(now, 2) % span) as f64);
        }
        // QQ 弹：用运动速度驱动弹簧-阻尼。vx = 朝向×步速（画布 px/s，撞墙换向自带
        // 冲量）；vy 取跳跃抛物线 `4*30*anim_scale*t*(1-t)` 对时间的导数（屏幕 y 向下为正，
        // 落地帧 vy 突变到 0 → 压扁冲量）。`jelly.update` 内部 clamp dt，跳帧不影响速度口径。
        let (speed, _) = match self.action.get() {
            KeyboardPetAction::Wander => (beh.walk_speed, beh.walk_period),
            KeyboardPetAction::Run => (beh.run_speed, beh.run_period),
            _ => (0.0, 1.0),
        };
        let vx = if speed > 0.0 {
            self.dir.get() * speed as f32
        } else {
            0.0
        };
        let mut vy = 0.0f32;
        let jump = self.jump_start.get();
        if jump > 0.0 {
            let dur = beh.jump_duration_ms.max(1.0);
            let t = ((now - jump) / dur).clamp(0.0, 1.0) as f32;
            let anim_scale = TEE_BASE_PX / 64.0;
            // d(offset)/dt（offset = 4*30*anim_scale*t*(1-t)，向 Screen y 取负号）
            vy = -(4.0 * 30.0 * anim_scale * (1.0 - 2.0 * t)) * (1000.0 / dur as f32);
        }
        let want_other_dir = false; // 桌宠朝向恒等于位移方向（dir 就是速度符号）
        // ★ Q 弹速率：duration = 默认30 / jelly_speed（speed 越大 duration 越小→弹簧越快）。
        // 0 = 关闭（2026-12-09）：跳过弹簧积分并把形变清零，人物完全不变形；
        // 不是"回落默认速度"——面板滑条 0 端就是开关。
        let speed = self.jelly_speed.get();
        let d = if speed <= 0.0 {
            // 关闭时丢弃整个弹簧状态（重新 new 而不是就地 reset——后者是测试专用）。
            *self.jelly.borrow_mut() = jelly::JellyState::new();
            jelly::JellyDeform::default()
        } else {
            // 量程与面板共用 KEYBOARD_PET_JELLY_SPEED_RANGE（上限 20），不能更窄：
            // 旧 10.0 让 11~20 全成死区。
            let speed = speed.clamp(KEYBOARD_PET_JELLY_SPEED_RANGE.0, KEYBOARD_PET_JELLY_SPEED_RANGE.1);
            let duration_cfg = jelly::DEFAULT_DURATION_CFG / speed;
            self.jelly.borrow_mut().update(
                (vx, vy),
                self.dir.get(),
                jump > 0.0,
                want_other_dir,
                tick.dt_ms.max(0.0) as f64,
                duration_cfg,
                jelly::DEFAULT_STRENGTH_CFG,
            )
        };
        self.jelly_deform.set(d);
        if d.is_active() {
            self.dirty.set(true);
        }
    }

    /// 记一次"有活动"：唤醒瞌睡（播官方 exclamation）并刷新活动时钟。
    ///
    /// **不进打字频率窗口**：光标移动每秒可产生几十条，混进 `key_times` 会把"鼠标
    /// 划过"误判成狂敲——连击里程碑刷 `music` 表情、auto 表情也会跳 angry。
    fn note_activity(&self) {
        // 键鼠输入打断「正面坐着」：连同正在播的前坐手势一起停掉并标脏收尾，
        // 否则 renderer 仍会因 active hand tracks 把人物按在前坐姿态上直到动作自然结束。
        if self.front_sitting() && self.actions.stop() {
            self.dirty.set(true);
        }
        self.front_sit_until.set(0.0);
        if self.sleeping.get() {
            self.wake_up(self.now_ms.get());
        }
        // ★ 标记"醒来后有过真实输入"：下次入睡据此区分连续觉（延续武器方案）
        // 与新的一觉（重新随机）。自动醒来（冒够 zzz）不走这里。
        // ★ 真实键鼠输入 = 一段全新活动开始：连睡计数清零（下次入睡恢复基础概率、
        // 不再是"续睡"）。自动醒来（冒够 zzz）不走这里，故能累计连睡。
        self.sleep_streak.set(0);
        self.input_since_wake.set(true);
        self.last_activity.set(self.now_ms.get());
    }

    /// 从睡眠/坐姿恢复：先站定 [`WAKE_MS`] / [`STAND_MS`]，再允许走/打字/执行动作。
    /// 用户口径：不要瞬切复位；先恢复状态，需要位置的动作再走回中央。
    fn begin_recover(&self, now: f64, ms: f64) {
        self.front_sit_until.set(0.0);
        self.recover_until
            .set((now + ms).max(self.recover_until.get()));
        self.force_sit_until.set(0.0);
        self.action.set(KeyboardPetAction::Idle);
        self.gait_phase.set(0.0);
        self.jump_start.set(0.0);
        self.approach.set(false);
        self.dirty.set(true);
    }

    /// 入睡（概率抽签命中时调用）：定本觉武器方案、清零 zzz 计数、打断正在播的动作。
    /// 连睡计数 `sleep_streak` 不在这里动——由自动醒（zzz 冒够）时递增，真输入清零。
    fn enter_sleep(&self, now: f64, beh: behavior::Behavior) {
        if self.sleeping.get() {
            return;
        }
        self.sleeping.set(true);
        self.front_sit_until.set(0.0);
        // 连续觉（醒来后无输入又睡）延续上一觉武器方案；首次入睡随机。
        let picked = self.decide_sleep_weapon(&beh, now);
        self.sleep_weapon.set(picked);
        self.last_sleep_weapon.set(Some(picked));
        self.input_since_wake.set(false);
        self.sleep_zzz_count.set(0);
        self.emote_next_zzz.set(now);
        self.actions.stop();
        self.stood_for_decision.set(false);
        self.approach.set(false);
        self.dirty.set(true);
    }

    /// 醒来：清睡姿、进入站定恢复，并播官方 exclamation（被叫醒的反应）。
    fn wake_up(&self, now: f64) {
        if !self.sleeping.get() {
            return;
        }
        self.sleeping.set(false);
        self.force_sleep_until.set(0.0);
        self.recover_until.set(now + WAKE_MS);
        self.action.set(KeyboardPetAction::Idle);
        self.gait_phase.set(0.0);
        self.jump_start.set(0.0);
        self.stood_for_decision.set(false);
        self.dirty.set(true);
        // 官方感叹号 → surprise 眼由 play_emote 自动派生。
        self.play_emote(emote::Emote::Exclamation);
    }

    /// 状态类动作/眼睛覆盖到点收场；坐/睡到点会先进入恢复期，再由状态机接下一动作。
    fn expire_forced(&self, now: f64) {
        let sleep_until = self.force_sleep_until.get();
        if self.sleeping.get() && sleep_until > 0.0 && now >= sleep_until {
            self.wake_up(now);
        }
        let sit_until = self.force_sit_until.get();
        if sit_until > 0.0 && now >= sit_until {
            self.force_sit_until.set(0.0);
            self.begin_recover(now, STAND_MS);
        }
        let eye = self.eye_override.borrow().clone();
        if let Some((_, until)) = eye {
            if until > 0.0 && now >= until {
                *self.eye_override.borrow_mut() = None;
                self.dirty.set(true);
            }
        }
    }

    /// 触发判定用的上下文；`can_play` 由调用方按当前状态补齐。
    fn action_ctx(&self, now: f64, interacting: bool) -> actions::Ctx {
        let front = self.front_sitting() && !interacting;
        // 正面坐着是专门的静坐活动：此时不再接普通 Idle 抽签（攻击/钩锁要 standing 也过不了），
        // 只有 trigger=="sit_front" 的挥挥手/伸伸懒腰能借 front_sit 进池子。
        let idle_pose = !interacting && self.action.get() == KeyboardPetAction::Idle && !front;
        actions::Ctx {
            idle_ms: now - self.last_activity.get(),
            idle_pose,
            standing: idle_pose && !self.resting_sit(),
            front_sit: front,
            can_play: false,
        }
    }

    /// 交互中：先恢复（醒来/起立），再走回中央，最后才进入打字坐姿。
    ///
    /// 用户口径：**不要瞬移归中**。远距离用 Run、近距离用 Walk，到位后脚站定；
    /// 期间不显示键帽手（`Type` 才画手），所以看起来是"跑回键盘前再趴下"。
    fn tick_approach(&self, now: f64, dt: f64, beh: behavior::Behavior, recovering: bool) {
        self.stood_for_decision.set(false);
        if recovering {
            self.action.set(KeyboardPetAction::Idle);
            self.gait_phase.set(0.0);
            self.jump_start.set(0.0);
            return;
        }
        if self.resting_sit() {
            self.begin_recover(now, STAND_MS);
            return;
        }
        // 手势遇到打字：收场，避免 char/body 偏移把人物带离键盘。
        if self.actions.is_active(now) {
            self.actions.stop();
            self.dirty.set(true);
        }
        self.jump_start.set(0.0);
        let x = self.wander_x.get();
        if x.abs() <= APPROACH_EPS {
            self.wander_x.set(0.0);
            self.approach.set(false);
            self.action.set(KeyboardPetAction::Type);
            self.gait_phase.set(0.0);
            return;
        }
        self.approach.set(true);
        let run = x.abs() > 40.0;
        self.dir.set(-x.signum());
        self.action.set(if run {
            KeyboardPetAction::Run
        } else {
            KeyboardPetAction::Wander
        });
        let (speed, period) = if run {
            (beh.run_speed, beh.run_period)
        } else {
            (beh.walk_speed, beh.walk_period)
        };
        let phase = keyboard_pet_motion::advance_gait_phase(
            self.gait_phase.get(),
            self.dir.get() as f64 * speed,
            period,
            dt,
        );
        self.gait_phase.set(phase);
        let nx = x as f64 + self.dir.get() as f64 * speed * dt;
        let nx = if nx.abs() <= APPROACH_EPS as f64 {
            0.0
        } else {
            nx
        };
        self.wander_x.set(nx as f32);
        if nx == 0.0 {
            self.gait_phase.set(0.0);
            self.approach.set(false);
            self.action.set(KeyboardPetAction::Type);
        }
    }

    /// 记一次**键盘按键**：活动时钟 + 频率窗口 + 情绪强度表情。鼠标左右键走
    /// [`Self::record_click`]（同样计入频率窗口，窗口口径一致）。
    ///
    /// 频率 → 强度 → 符号全部由行为方案的 `typing_emotion` 强度表驱动：
    /// 窗口内操作数 ÷ 窗口秒数 = cps，命中哪一档就从该档按权重抽一枚官方符号；
    /// `neighbor_spill` 概率冒相邻强度档的符号。符号是唯一真源，眼睛表情由
    /// `play_emote` 按 DDNet 官方关联自动派生。频率优先于"空闲首键惊讶"。
    fn record_activity(&self) {
        // ★ surprised 必须在 note_activity() 之前判定：一旦它刷新了 last_activity，
        // "空闲多久"就永远等于 0，低强度兜底的惊讶永远不触发。
        let surprised = now_surprised(self.now_ms.get(), self.last_activity.get());
        self.record_hit(surprised);
    }

    /// 记一次**鼠标左/右键**：与键盘同口径计入频率窗口（用户拍板：左右键都算
    /// 操作频率）。滚轮/移动不算打字，仍只走 `note_activity`。
    fn record_click(&self) {
        // 鼠标按下前若已空闲够久，也该有"被唤醒"的惊讶兜底。
        let surprised = now_surprised(self.now_ms.get(), self.last_activity.get());
        self.record_hit(surprised);
    }

    /// 键鼠共用的频率记账 + 强度抽签。
    fn record_hit(&self, surprised: bool) {
        let now = self.now_ms.get();
        self.note_activity();
        let te = self.typing_emotion.borrow();
        let mut q = self.key_times.borrow_mut();
        q.push_back(now);
        while q.len() > 64 {
            q.pop_front();
        }
        // 最近 window_ms 内的操作数 → cps（每秒次数）。窗口按配置走，默认 2000ms。
        let window = te.window_ms.max(1.0);
        let burst = q
            .iter()
            .rev()
            .take_while(|&&t| now - t <= window)
            .count();
        drop(q);
        let cps = burst as f64 / (window / 1000.0);

        // 频率命中强度档 → 抽符号。独立节流槽（与撞墙 Oop 分开）。
        // ★ 表情间隔（2026-12-20 用户反馈"按键时表情太频繁"）：以"上一次真正播出"为基准，
        //   `gap = now - last`：
        //   - 普通触发（同档/降档）：必须 gap > cooldown_ms（默认 10s）；
        //   - 强度升级：旧版完全无视冷却，一次连击能连冒 4~5 个表情；现在只允许提前到
        //     gap >= escalate_min_gap_ms（默认 3s），不能早于这个最短升级间隔；
        //   - 空闲首键的惊讶特权同样受完整冷却约束（不再每停 1.5s 就来一次感叹号）。
        //   被闸门挡下时不更新 last_intensity/last：等下一次真正播出后再重新记账。
        // ★ 档内抽签熵：boot_seed（跨启动不同）+ 触发序号（同毫秒连抽不同）。
        let seq = self.emote_seq.get();
        self.emote_seq.set(seq.wrapping_add(1));
        let rng = actions::roll_u64(now, SURPRISE_IDLE_MS as usize)
            ^ actions::roll_u64(self.boot_seed.get() as f64, seq as usize);
        let gap = now - self.emote_last_angry.get();
        if let Some((emote, intensity)) = te.pick(cps, rng) {
            // ★ 空闲后首键的"惊讶"：命中困倦档（强度1）且距上次活动够久时用感叹号替代
            // 困倦符号。也必须等完整冷却结束（gap > cooldown_ms），否则安静打字时的短暂停顿
            // 会每隔一两秒就冒一次感叹号。
            if surprised && intensity <= 1 {
                if gap > te.cooldown_ms {
                    self.emote_last_angry.set(now);
                    self.emote_last_intensity.set(intensity);
                    self.play_emote(emote::Emote::Exclamation);
                }
                return;
            }
            let escalated = intensity > self.emote_last_intensity.get();
            let allowed = gap > te.cooldown_ms
                || (escalated && gap >= te.escalate_min_gap_ms);
            if allowed {
                self.emote_last_angry.set(now);
                self.emote_last_intensity.set(intensity);
                self.play_emote(emote);
            }
            return;
        }
        // 强度表没命中（表空/阈值错乱）时的兜底：空闲后首键惊讶（同样受完整冷却约束）。
        if surprised && gap > te.cooldown_ms {
            self.emote_last_angry.set(now);
            self.emote_last_intensity.set(1);
            self.play_emote(emote::Emote::Exclamation);
        }
    }

    /// 入睡时的武器摆放决策（2026-12-12 用户口径）：JSON 固定值直接用；`random`
    /// 模式下连续觉（醒来后无输入又睡）延续上一觉，否则用「入睡时刻 + 启动熵」
    /// 三选一（收起 / 侧靠后背 / 游戏原版持握）。纯查询不改状态：调用方负责写入
    /// `sleep_weapon` / `last_sleep_weapon` 并清 `input_since_wake`。
    fn decide_sleep_weapon(&self, beh: &behavior::Behavior, now: f64) -> tee::SleepWeapon {
        match beh.sleep_weapon {
            behavior::SleepWeaponMode::Hide => tee::SleepWeapon::Hide,
            behavior::SleepWeaponMode::Back => tee::SleepWeapon::Back,
            behavior::SleepWeaponMode::Hold => tee::SleepWeapon::Hold,
            behavior::SleepWeaponMode::Random => {
                match (self.input_since_wake.get(), self.last_sleep_weapon.get()) {
                    (false, Some(prev)) => prev,
                    _ => {
                        let r = actions::roll_u64(now, 0x511EF) ^ self.boot_seed.get();
                        match r % 3 {
                            0 => tee::SleepWeapon::Hide,
                            1 => tee::SleepWeapon::Back,
                            _ => tee::SleepWeapon::Hold,
                        }
                    }
                }
            }
        }
    }

    /// 播放一个表情（2 秒官方周期，覆盖上一个）。仅 tee 模式渲染；
    /// 图集缺失时意图照记（渲染处查不到精灵自然不画），不在此处早退。
    ///
    /// ★ 心情符号是**唯一真源**：眼睛表情由 [`emote::Emote::eye_state`] 按 DDNet 官方
    /// 关联自动派生（表情跟着符号走）。调用方不再各自硬编码 `set_reactive_eye`——
    /// 那套"两套并行、每次都一样"的写法已废弃。
    fn play_emote(&self, e: emote::Emote) {
        let now = self.now_ms.get();
        *self.emote_play.borrow_mut() = Some((e, now));
        match e.eye_state() {
            Some(state) => self.set_reactive_eye(state, now),
            // BLINK 组（dotdot/drop/zzz）：官方是压扁普通眼。清掉覆盖回 normal，
            // 并触发一次眨眼压扁（与 eyes_closed 同款），眼睛图案不变。
            None => {
                *self.reactive_eye.borrow_mut() = None;
                self.blink_until.set(now + emote::EMOTE_DURATION_MS);
            }
        }
        self.dirty.set(true);
    }

    /// 事件联动：临时把眼睛切到 `state`，[`REACTIVE_EYE_MS`] 后自动回落到模式表情。
    /// 皮肤缺该表情时静默跳过——不能让一张缺图把按键/悬停变成空转。
    fn set_reactive_eye(&self, state: &str, now: f64) {
        let has = self
            .skin
            .as_ref()
            .map_or(false, |s| s.eyes.contains_key(state));
        if has {
            *self.reactive_eye.borrow_mut() = Some((state.to_string(), now + REACTIVE_EYE_MS));
            self.dirty.set(true);
        }
    }

    /// 起手一次武器攻击。`weapon: None` = 用当前常驻武器（官方切武器口径）。
    ///
    /// 调用方必须保证人物站着（语义动作看 `Ctx::standing`，旧抽签看 `can_act`）：
    /// 这里不再瞬移到中央——用户口径是"先恢复状态，再在原地执行"。
    fn start_attack(&self, weapon: Option<props::Weapon>) {
        let weapon = weapon.unwrap_or_else(|| self.held_weapon.get());
        // ★ 粒子与动作解耦：这里只发官方效果请求（榴弹爆炸 / 锤击 / 枪口），
        // 具体位置在 draw 阶段按 tee 几何展开，动作表不关心选了哪张粒子图。
        {
            let mut ps = self.particles.borrow_mut();
            match weapon {
                props::Weapon::Grenade => ps.push_request(particles::Burst::Grenade),
                props::Weapon::Hammer => ps.push_request(particles::Burst::HammerHit),
                props::Weapon::Gun | props::Weapon::Shotgun => {
                    ps.push_request(particles::Burst::Muzzle);
                    ps.push_request(particles::Burst::Bullet);
                }
                _ => {}
            }
        }
        // 忍者起手带突进：官方 `HandleNinja` 在 MoveTime(200ms) 内按 ActivationDir
        // 给速度并真的 MoveBox。桌宠按人物尺度折成约 120px，落点写进 wander_x。
        if weapon == props::Weapon::Ninja {
            self.dash_start.set(self.now_ms.get());
        }
        *self.attack.borrow_mut() = Some(props::AttackState {
            weapon,
            start: self.now_ms.get(),
            muzzle_frame: ((self.now_ms.get() as u64) % 3) as usize,
        });
        // ★ 攻击期间 + 后摇缓冲内锁住武器、禁止 auto_weapon 轮换：开火用的武器
        // 要一直展示到后坐/挥击收尾播完，不要攻击一停就瞬间切成下一把（用户实测
        // "榴弹炮开炮后摇没结束就变激光枪"）。held_weapon 也同步成攻击武器，
        // 保证攻击结束后常驻绘制的是同一把、不会闪一下别的武器。
        self.held_weapon.set(weapon);
        self.weapon_rot_lock_until.set(
            self.now_ms.get() + props::ATTACK_MS + props::WEAPON_ROT_LOCK_TAIL_MS,
        );
        self.dirty.set(true);
    }

    /// 抽中钩锁：钩向窗口上缘（朝向侧偏移，落到场景顶部）。同样要求站定。
    fn start_hook(&self) {
        let (pos_x, _) = self.tee_pos(Rect::new(
            0.0,
            0.0,
            self.scene_w() as f32,
            self.scene_h() as f32,
        ));
        let dir_x = self.dir.get().signum();
        // `f32::clamp` 在 min > max 时会 panic；窄画布（皮肤 canvas 宽 < 80）必须先把
        // 上界抬到 40，否则「钩锁」一抽中就崩进程（编码纪律：模块里不留 panic）。
        let max_x = (self.scene_w() as f32 - 40.0).max(40.0);
        let target_x = (pos_x + dir_x * 130.0).clamp(40.0, max_x);
        *self.hook.borrow_mut() = Some(props::HookState {
            start: self.now_ms.get(),
            target: (target_x, 10.0),
        });
        // 新手钩起手：上一轮的落地位移立刻失效，不要叠加进来。
        self.hook_land_x.set(0.0);
        self.dirty.set(true);
    }

    fn scene_w(&self) -> u32 {
        self.skin.as_ref().map_or(612, |s| s.scene.0)
    }

    fn scene_h(&self) -> u32 {
        self.skin.as_ref().map_or(410, |s| s.scene.1)
    }

    /// game.png 道具图集懒加载（`weapons/<id>.png`，空 id = `weapons/default.png`；
    /// 缺失 = 道具静默关闭，见 [`Self::emote_sheet`] 的负缓存理由）。
    /// 切枪动画参数（QmClient 同款，2026-12-12 用户口径"更换武器就是切枪"）：
    /// 换枪瞬间武器旋转 `weapon_switch.rotation_deg` 度随缓动归零、沿朝向弹出
    /// `distance` 再收回。JSON `weapon_switch.ms` = 0 关闭。每帧临时烘一张旋转
    /// 位图（走 image_live 不进缓存），动画结束不再产生——无常驻内存增量。
    fn weapon_switch_anim(&self) -> Option<(f32, f32, f32)> {
        let beh = self.behavior.get();
        if beh.weapon_switch_ms <= 0.0 {
            return None;
        }
        let now = self.now_ms.get();
        let t = (now - self.weapon_switch_start.get()) / beh.weapon_switch_ms;
        if !(0.0..1.0).contains(&t) {
            return None;
        }
        // QmClient 默认 ease-out cubic；用户实测 360°/300ms 太急，2026-12-12 改
        // 180° + ease-out quad —— 起转没那么猛、收尾更柔和，看着更"平滑"。ms 随包
        // 值从 300 起先后调到 500、再提到 350（真源是 behavior 默认/随包 JSON，勿在此硬编码）。
        let ease = 1.0 - (1.0 - t as f32).powi(2);
        let rot = (beh.weapon_switch_rotation_deg / 360.0) as f32 * (1.0 - ease);
        let dist = beh.weapon_switch_distance as f32 * (1.0 - ease);
        Some((rot, self.dir.get() * dist, 0.0))
    }

    fn game_sheet(&self) -> Option<Rc<props::GameSheet>> {
        {
            let tried = self.game_sheet.borrow().clone();
            if let Some(loaded) = tried {
                return loaded;
            }
        }
        let root = Self::skin_root();
        let path = Self::sheet_path(&root, "weapons", &self.weapon_sheet_id.borrow());
        let loaded = path.and_then(|p| props::GameSheet::load(&p)).map(Rc::new);
        *self.game_sheet.borrow_mut() = Some(loaded.clone());
        loaded
    }

    /// particles.png 粒子图集懒加载（`particles/<id>.png`，空 id = `particles/default.png`）。
    fn particle_sheet(&self) -> Option<Rc<particles::ParticleSheet>> {
        {
            let tried = self.particle_sheet.borrow().clone();
            if let Some(loaded) = tried {
                return loaded;
            }
        }
        let root = Self::skin_root();
        let path = Self::sheet_path(&root, "particles", &self.particle_sheet_id.borrow());
        let loaded = path
            .and_then(|p| particles::ParticleSheet::load(&p))
            .map(Rc::new);
        *self.particle_sheet.borrow_mut() = Some(loaded.clone());
        loaded
    }

    /// 离线探针用：当前特效相位（0 无 / 1 武器攻击 / 2 钩锁）。
    /// `#[doc(hidden)]`：不属于公共 API，仅供 `examples/kbpet_scene_probe.rs` 定位验收帧。
    #[doc(hidden)]
    pub fn fx_phase(&self) -> u8 {
        if self.attack_now().is_some() {
            1
        } else if self.hook_now().is_some() {
            2
        } else {
            0
        }
    }

    /// 离线探针用：直接指定常驻武器（0=锤 1=枪 2=散弹 3=榴弹炮 4=激光 5=手里剑）。
    /// 正常运行时由 [`props::auto_weapon`] 按时间槽轮换，不经过这里。
    /// `#[doc(hidden)]`：仅供 `examples/kbpet_scene_probe.rs` 逐把武器验收。
    #[doc(hidden)]
    pub fn debug_hold_weapon(&self, idx: usize) {
        self.held_weapon.set(match idx {
            1 => props::Weapon::Gun,
            2 => props::Weapon::Shotgun,
            3 => props::Weapon::Grenade,
            4 => props::Weapon::Laser,
            5 => props::Weapon::Ninja,
            _ => props::Weapon::Hammer,
        });
    }

    /// 离线探针用：强制入睡并指定武器摆放方案（0=收起 1=背上 2=游戏持握），
    /// 绕过 tick 的空闲判定与随机抽签，验收 `sleep.weapon` 三方案观感。
    /// `#[doc(hidden)]`：仅供 `examples/kbpet_scene_probe.rs`。
    #[doc(hidden)]
    pub fn debug_force_sleep(&self, weapon_mode: usize) {
        self.sleeping.set(true);
        self.sleep_weapon.set(match weapon_mode {
            1 => tee::SleepWeapon::Back,
            2 => tee::SleepWeapon::Hold,
            _ => tee::SleepWeapon::Hide,
        });
        self.dirty.set(true);
    }

    /// 离线探针用：强制人物朝向（-1 朝左 / +1 朝右），验收睡眠武器左右镜像。
    #[doc(hidden)]
    pub fn debug_set_dir(&self, dir: f32) {
        self.dir.set(dir);
        self.dirty.set(true);
    }

    /// 离线探针用：导出睡眠武器摆放工具的坐标标定——返回 (tee_pos 像素 x,y, anim_scale)。
    /// 与 `draw_sleep_weapon` 同一套算法：武器中心 = tee_pos + off*anim_scale，quad = visual_size*anim_scale。
    /// `#[doc(hidden)]`：仅供 `examples/kbpet_scene_probe.rs` 导出可视化调参素材。
    #[doc(hidden)]
    pub fn debug_pet_frame(&self, _cfg: &crate::core::config::Config) -> (f32, f32, f32) {
        self.debug_sleep_anchor.get()
    }

    /// 离屏工具：覆盖睡眠武器摆放 (off_x, off_y, angle_turns)，传 None 恢复正常。
    /// `#[doc(hidden)]`：仅供 `examples/kbpet_scene_probe.rs` 导出调参素材。
    #[doc(hidden)]
    pub fn debug_weapon_pose(&self, pose: Option<(f32, f32, f32)>) {
        self.debug_weapon_override.set(pose);
    }

    /// 离屏工具：导出一把武器的「烘焙正方形图」（与程序 draw_sleep_weapon 同一套
    /// `rotate_bitmap(body, 0)`）：精灵 1:1 放进 hypot(w,h) 正方画布、不旋转。
    /// 工具把这张正方形图等比拉到 quad 即可，绝不会变形。
    /// `#[doc(hidden)]`：仅供导出 HTML 调参工具素材。
    #[doc(hidden)]
    pub fn debug_weapon_sprite(&self, idx: usize) -> Option<RgbaBitmap> {
        let sheet = self.game_sheet()?;
        let w = match idx {
            1 => props::Weapon::Gun,
            2 => props::Weapon::Shotgun,
            3 => props::Weapon::Grenade,
            4 => props::Weapon::Laser,
            5 => props::Weapon::Ninja,
            _ => props::Weapon::Hammer,
        };
        let bmp = rotate_bitmap(&sheet.body(w), 0.0);
        Some(bmp)
    }

    /// 离线探针用：模拟一次切枪，动画起点回拨 `age_ms` 毫秒（验收
    /// `weapon_switch` 动画中帧）。`#[doc(hidden)]`：仅供探针。
    #[doc(hidden)]
    pub fn debug_weapon_switch(&self, age_ms: f64) {
        self.weapon_switch_start
            .set(self.now_ms.get() - age_ms);
        self.dirty.set(true);
    }

    /// 离线探针用：直接请求一组粒子（0=榴弹爆炸 1=跳跃 2=跑烟 3=锤击 4=枪口）。
    /// `#[doc(hidden)]`：仅供离屏验收粒子图集与触发口径。
    #[doc(hidden)]
    pub fn debug_request_particles(&self, kind: u8) {
        let burst = match kind {
            0 => particles::Burst::Grenade,
            1 => particles::Burst::Jump,
            2 => particles::Burst::RunSmoke,
            3 => particles::Burst::HammerHit,
            _ => particles::Burst::Muzzle,
        };
        self.particles.borrow_mut().push_request(burst);
    }

    /// 离线探针用：把"最后活动时间"往前拨，直接进入旁观坐姿。
    /// `#[doc(hidden)]`：仅供 `examples/kbpet_scene_probe.rs` 验收坐姿。
    #[doc(hidden)]
    pub fn debug_backdate_activity(&self, ms: f64) {
        self.last_activity.set(self.now_ms.get() - ms);
    }

    /// 正在进行的武器攻击（过期时清场并标脏）。
    fn attack_now(&self) -> Option<props::AttackState> {
        let state = (*self.attack.borrow())?;
        if self.now_ms.get() - state.start > props::ATTACK_MS {
            *self.attack.borrow_mut() = None;
            self.dirty.set(true);
            return None;
        }
        Some(state)
    }

    /// 当前帧常驻武器是否真的画出来（与 draw 的 `carrying` 口径一致）。
    /// 切枪动画只在武器可见时起播——否则打字/睡眠期槽位照常轮换，动画在不可见期
    /// 白白过期，等显示出来已经没旋转（2026-12-12 用户报"切枪没旋转"的根因）。
    fn weapon_visible_now(&self) -> bool {
        let sleep_hold =
            self.sleeping.get() && self.sleep_weapon.get() == tee::SleepWeapon::Hold;
        (sleep_hold || !self.sleeping.get())
            && !self.unarmed.get()
            && self.action.get() != KeyboardPetAction::Type
            && self.hook_now().is_none()
    }

    /// 正在进行的钩锁动画（过期时清场并标脏）。
    fn hook_now(&self) -> Option<props::HookState> {
        let state = (*self.hook.borrow())?;
        if self.now_ms.get() - state.start > props::HOOK_TOTAL_MS {
            *self.hook.borrow_mut() = None;
            self.dirty.set(true);
            return None;
        }
        Some(state)
    }

    /// 表情图集懒加载（`emotes/<id>.png`，空 id = `emotes/default.png`；
    /// 缺失 = 永久关闭直到 `reload_assets`，失败进负缓存）。
    fn emote_sheet(&self) -> Option<Rc<emote::EmoteSheet>> {
        {
            let tried = self.emote_sheet.borrow().clone();
            if let Some(loaded) = tried {
                return loaded;
            }
        }
        let root = Self::skin_root();
        let path = Self::sheet_path(&root, "emotes", &self.emote_sheet_id.borrow());
        let loaded = path.and_then(|p| emote::EmoteSheet::load(&p)).map(Rc::new);
        *self.emote_sheet.borrow_mut() = Some(loaded.clone());
        loaded
    }

    /// 当前应渲染的表情与官方参数。
    /// 返回 (精灵, 头顶抬升[游戏单位], 弹出比 h, alpha, **摆动角[转数]**)。
    ///
    /// 返回**原始精灵**而不是预旋位图：官方是先把 quad 缩放成 `64 × 64h` 再旋转，
    /// 顺序不能反（h<1 时先转后压扁会把气泡拉成别的形状）。缩放需要 `anim_scale`，
    /// 只有绘制处知道，所以烘焙放在 `draw_parts` 里做。
    fn emote_now(
        &self,
        cfg: &crate::core::config::KeyboardPetSettings,
    ) -> Option<(Rc<RgbaBitmap>, f32, f32, f32, f32)> {
        if !cfg.emotes {
            return None;
        }
        // Option<(Emote, f64)> 实现 Copy：直接拷，避免 clippy redundant_clone。
        let played = *self.emote_play.borrow();
        let (kind, start) = played?;
        let since = self.now_ms.get() - start;
        if !(0.0..emote::EMOTE_DURATION_MS).contains(&since) {
            *self.emote_play.borrow_mut() = None;
            return None;
        }
        let sheet = self.emote_sheet()?;
        let h = (since / emote::EMOTE_POP_MS).min(1.0) as f32;
        let remain = emote::EMOTE_DURATION_MS - since;
        let alpha = if remain < emote::EMOTE_FADE_MS {
            (remain / emote::EMOTE_FADE_MS) as f32
        } else {
            1.0
        };
        // 摆动：pi/6 * sin(2pi * 进度)，窗口 0.2s（官方 tick/5）。
        let wiggle = if since < emote::EMOTE_WIGGLE_MS {
            let p = (since / emote::EMOTE_WIGGLE_MS) as f32;
            (std::f32::consts::PI / 6.0) * (2.0 * std::f32::consts::PI * p).sin()
        } else {
            0.0
        };
        Some((
            sheet.sprite(kind),
            emote::EMOTE_LIFT_U,
            h,
            alpha,
            wiggle / (2.0 * std::f32::consts::PI),
        ))
    }

    /// 皮肤是否要求鼠标跟随。
    ///
    /// ddnet 模式恒 true：鼠标活动用来决定"人物在打字"与表情 auto 频率。这里必须
    /// **恒** true——桥接线程会丢弃 `MouseMove`，只有帧门的 50ms 轮询能发现光标再次
    /// 移动；若在手回身侧后返回 false，"再动鼠标"就永远醒不过来了。
    pub fn wants_cursor_follow(&self) -> bool {
        self.skin.is_some()
    }

    /// 当前布局里有没有滚轮键帽（`WheelUp`/`WheelDown`）：供帧门的滚轮武装判据用，
    /// 与虚拟键盘 `wants_wheel` 同口径——没有滚轮键帽就不用转发滚轮事件。
    pub fn wants_wheel(&self) -> bool {
        self.skin
            .as_ref()
            .and_then(|s| s.kb_layout.as_ref())
            .is_some_and(|kb| {
                kb.keys
                    .iter()
                    .any(|k| matches!(k.code, crate::core::events::KeyCode::WheelUp | crate::core::events::KeyCode::WheelDown))
            })
    }

    /// 光标相对上次询问是否移动过（边沿触发，供帧门用）。
    pub fn cursor_moved(&self, x: f32, y: f32) -> bool {
        let last = self.demand_cursor.get();
        if (last.0 - x).abs() > 1.0 || (last.1 - y).abs() > 1.0 {
            self.demand_cursor.set((x, y));
            true
        } else {
            false
        }
    }

    /// 当前该用的表情名（部件皮肤）。模式与阈值见 `KeyboardPetSettings` 文档。
    fn expression_now(&self, config: &Config, skin: &PartsSkin) -> String {
        // JSON `op:"eyes"` 覆盖优先：显式动作压过模式与攻击默认表情。
        let now = self.now_ms.get();
        let ov = self.eye_override.borrow().clone();
        if let Some((state, until)) = ov {
            if until == 0.0 || now < until {
                if skin.eyes.contains_key(state.as_str()) {
                    return state;
                }
            } else {
                *self.eye_override.borrow_mut() = None;
            }
        }
        // 攻击是主动作，压过一切模式：较劲的表情。
        if self.attack.borrow().is_some() && skin.eyes.contains_key("angry") {
            return "angry".to_string();
        }
        // 事件联动覆盖（惊讶/愤怒/开心）：优先级低于 JSON 动作的 `eye_override`，
        // 但高于模式结果——否则默认的 fixed+normal 会把所有按键事件的表情都吃掉。
        let react = self.reactive_eye.borrow().clone();
        if let Some((state, until)) = react {
            if until == 0.0 || now < until {
                if skin.eyes.contains_key(state.as_str()) {
                    return state;
                }
            } else {
                *self.reactive_eye.borrow_mut() = None;
            }
        }
        match self.expr_mode.get() {
            1 => {
                // 轮换：按固定顺序在皮肤支持的表情里循环。
                const ORDER: [&str; 6] = ["normal", "happy", "surprise", "angry", "pain", "dead"];
                let avail: Vec<&str> = ORDER
                    .iter()
                    .filter(|s| skin.eyes.contains_key(**s))
                    .cloned()
                    .collect();
                if avail.is_empty() {
                    return config.keyboard_pet.expression.clone();
                }
                let cycle = (self.cycle_ms.get() as f64).max(1000.0);
                let idx = ((self.now_ms.get() / cycle).floor() as usize) % avail.len();
                avail[idx].to_string()
            }
            2 => {
                // 自动：按打字/点击频率命中强度表，取该档符号的官方眼睛映射
                // （与头顶符号同一真源：符号→眼睛按 DDNet 官方关联派生）。频率窗口
                // 和阈值都读 typing_emotion 配置；皮肤缺该眼图时回 normal。
                let now = self.now_ms.get();
                let te = self.typing_emotion.borrow();
                let window = te.window_ms.max(1.0);
                let recent = self
                    .key_times
                    .borrow()
                    .iter()
                    .rev()
                    .take_while(|&&t| now - t <= window)
                    .count();
                let cps = recent as f64 / (window / 1000.0);
                let rng = actions::roll_u64(now, SURPRISE_IDLE_MS as usize)
                    // 混启动熵（不加序号）：同一运行内稳定（表情不闪烁）、跨启动随机。
                    ^ self.boot_seed.get();
                te.pick(cps, rng)
                    .and_then(|(e, _)| e.eye_state())
                    .filter(|s| skin.eyes.contains_key(*s))
                    .unwrap_or("normal")
                    .to_string()
            }
            _ => {
                // 固定模式：只用配置值。
                // ★ **坐姿不换表情图**——官方 AFK 只做 `EMOTE_BLINK`（闭眼压扁），
                // 眼睛图案本身仍是当前表情（见 `eyes_closed`）。曾在这里返回 happy，
                // 等于自己发明了一个"坐下就笑"的规则，用户反馈 sit 表情不对。
                config.keyboard_pet.expression.clone()
            }
        }
    }

    /// 给帧门的续帧需求。
    ///
    /// - 刚载入皮肤 / 手的状态刚变 → `Some(0)`：立刻出一帧把新画面画上去（**边沿消费**）。
    /// - 爪子还按着 → `Some(50)`：松开那一下必须有一帧重画，否则屏上永久留着"按下去"那张。
    /// - 表情 cycle/auto 且是部件皮肤 → 周期性补帧（轮换到点 / 频率窗口衰减 /
    /// 瞌睡阈值），取与上述需求的较小者。
    /// - 其余 → `None`：静止零功耗——**只在没有皮肤可画时**成立。有皮肤就永远有
    /// 眨眼轮询拍（见下），否则 tick 都不再跑、眨眼/闲逛全冻结。
    pub fn next_change_ms(&self) -> Option<u32> {
        let mut wake = if self.dirty.replace(false) {
            Some(0)
        } else if !self.held.is_empty()
            || self.left_held > 0
            || self.right_held > 0
            || self.mouse_held > 0
        {
            Some(50)
        } else {
            None
        };
        // 表情浮起是 2 秒连续动画（0.1s 长出 / 0.2s 摆动 / 末 0.2s 淡出）：播放期间
        // 必须连续补帧。否则 Idle 下只有眨眼轮询（≈500ms），2 秒动画只会画 4 帧，
        // 摆动/淡出全被跳过——dirty 边沿只能保证第一帧被画出来。
        if let Some((_, start)) = *self.emote_play.borrow() {
            if (0.0..emote::EMOTE_DURATION_MS).contains(&(self.now_ms.get() - start)) {
                wake = Some(wake.map_or(ANIM_FRAME_MS, |w| w.min(ANIM_FRAME_MS)));
            }
        }
        // 紧凑按键气泡：上浮 + 淡出是连续动画，存活期间必须补帧（同表情的理由）。
        if self
            .bubbles
            .borrow()
            .iter()
            .any(|(_, t)| self.now_ms.get() - *t < self.bubble_life_ms.get())
        {
            wake = Some(wake.map_or(ANIM_FRAME_MS, |w| w.min(ANIM_FRAME_MS)));
        }
        // 睡眠中 zzz 上飘动画：250ms 一帧（直到被输入唤醒）。★ 不能无条件 250：
        // zzz 本身是 2 秒官方表情（浮起/摆动/淡出），emote 分支刚算出的 16ms
        // 连续帧需求会被这里覆盖——睡眠动画只剩几帧，摆动/淡出全被跳过。
        // 取两者较小值：无表情时仍是 250ms 低频，有表情时沿用 ANIM_FRAME_MS 连续补帧。
        if self.sleeping.get() {
            return Some(wake.map_or(250, |w| w.min(250)));
        }
        // tee 行为状态机：眨眼/闲逛/跳跃需要周期帧
        if self.skin.is_some() {
            let now = self.now_ms.get();
            // ★ 攻击/钩锁起手时 action 已被 freeze_at_center 置回 Idle，不能只看
            // action：否则挥击/后坐/muzzle/钩锁三段动画没有连续帧驱动，只剩眨眼
            // 轮询（最坏 2.5s 后才出一帧）——特效整段卡成幻灯片。attack_now/
            // hook_now 过期时会清场并标脏（dirty → 下一轮 Some(0) 立即收尾帧），
            // 动画结束自然回到低功耗轮询。
            if now < self.blink_until.get()
                || self.action.get() != KeyboardPetAction::Idle
                || self.attack_now().is_some()
                || self.hook_now().is_some()
                || self.actions.is_active(now)
                // QQ 弹：形变回弹是连续弹簧动画，活跃期必须连续补帧；否则静止后
                // 只剩 500ms 心跳，回弹会卡成几帧幻灯片（同 emote 浮起的理由）。
                || self.jelly_deform.get().is_active()
            {
                return Some(ANIM_FRAME_MS);
            }
            // 空闲静止也要为下一次眨眼醒来；clamp 的 500ms 上限是空闲续帧心跳——
            // 眨眼间隙里也要推进 2s 行为抽签（闲逛/攻击/钩锁都由它触发）。报 None
            // 会把帧门睡死：tick 都不再跑，眨眼/闲逛全冻结。
            // 另外把"恢复期结束 / 强制坐睡到点 / 眼睛覆盖到点"纳入下一次唤醒：
            // 否则 400ms 的醒来恢复最坏要等 500ms 心跳才被看见。
            let mut next = self.blink_next.get();
            let recover = self.recover_until.get();
            if recover > now {
                next = next.min(recover);
            }
            for t in [self.force_sit_until.get(), self.force_sleep_until.get()] {
                if t > now && t.is_finite() {
                    next = next.min(t);
                }
            }
            let eye = self.eye_override.borrow().clone();
            if let Some((_, until)) = eye {
                if until > now && until.is_finite() {
                    next = next.min(until);
                }
            }
            // 事件联动的眼睛覆盖到点要有一帧重画，否则闪现表情会多挂一拍才回落。
            let react = self.reactive_eye.borrow().clone();
            if let Some((_, until)) = react {
                if until > now && until.is_finite() {
                    next = next.min(until);
                }
            }
            let rem = (next - now).clamp(1.0, 500.0) as u32;
            wake = Some(wake.map_or(rem, |w| w.min(rem)));
        }
        if self.skin.is_some() {
            match self.expr_mode.get() {
                1 => {
                    let cycle = (self.cycle_ms.get() as f64).max(1000.0);
                    let now = self.now_ms.get();
                    let rem = (cycle - now % cycle).round().max(1.0) as u32;
                    wake = Some(wake.map_or(rem, |w| w.min(rem)));
                }
                2 => {
                    let now = self.now_ms.get();
                    let idle = now - self.last_activity.get();
                    // 活跃期每 500ms 重估频率窗口；一旦瞌睡（>10s 无活动）就不再报
                    // **表达重估拍**——但上面的眨眼轮询照旧（帧门不会真睡死），
                    // 下一次按键靠 dirty 边沿拉起。
                    if idle <= 10_000.0 {
                        let rem = (10_000.0 - idle).clamp(1.0, 500.0) as u32;
                        wake = Some(wake.map_or(rem, |w| w.min(rem)));
                    }
                }
                _ => {}
            }
        }
        wake
    }


    /// 气泡胶囊宽（屏幕 px）= 文案排版宽 + 固定左右留白。
    ///
    /// ★ 文案宽走逐字符 advance（与键名排版同一真源，DirectWrite 实测缓存优先），
    /// 不是 `char_count×0.62em`：后者把 i/f/t 这类窄字母也按 0.62em 算，"shift" 五字母
    /// 的估宽远超实际墨宽，左右留白比单字母 "a" 明显多（用户 2026-12-11 实测）。
    /// 空格 ␣ 是自绘图形无字体 advance，按一个字符宽计。
    /// ★ 留白跟 `cap_h`（整体倍率）走而不是字号：气泡放大时文字两侧留白同比变宽，
    /// 字号仍独立决定文案宽；最小宽 `cap_h×1.1` 保证极窄文案也有可读胶囊。
    fn bubble_cap_width(label: &str, font: f32, cap_h: f32) -> f32 {
        let text_w = if label == "␣" {
            font * 0.62
        } else {
            crate::modules::key_display::layout::text_advance(label, font)
        };
        (text_w + cap_h * 0.7).max(cap_h * 1.1)
    }

    /// 空格 ␣ 自绘几何：(宽, 高, 笔画厚)，全部按字号派生并随弹出缩放。
    ///
    /// ★ 不能按气泡 w/h 派生——w 含固定留白、h = 字号×1.4，会把 ␣ 画得比字母大一圈
    /// （用户实测空格字偏大）。这里宽 ≈ 字母 advance(0.62em)、高 0.5em、笔画 0.09em。
    fn space_glyph_size(font: f32, pop: f32) -> (f32, f32, f32) {
        (font * 0.62 * pop, font * 0.50 * pop, font * 0.09 * pop)
    }

    /// 「活动宽度」→ 人物**单侧**活动范围（场景 px）。单位 = 人物可见宽度的一半。
    /// 旧上限 `scene_w/2 - pet_w/2`（≈256）比出厂 3×pet_w(100)=300 还小 ⇒ 滑条过半全
    /// 被截成 256（用户报"不起作用"）。现取 `scene_w`：1..6 单调有效，7..10 在画布边缘
    /// 收口——再放宽会把人物送出屏幕。探出画布的部分由取景包络包住；tick 与信封
    /// 共用本函数，避免各写一遍漂移。
    fn activity_range_of(cfg: &crate::core::config::KeyboardPetSettings, scene_w: f32) -> f32 {
        let pet_w = TEE_BASE_PX * cfg.pet_scale.clamp(0.5, 5.0) * 0.5;
        let want = cfg.activity_width.clamp(1.0, 10.0) * pet_w;
        want.min(scene_w.max(pet_w))
    }

    /// 目标矩形：按配置的角与宽度占比贴边。
    /// 桌宠内容占用的**屏幕**矩形（物理像素，虚拟桌面坐标）。
    ///
    /// 覆盖层窗口缩到这块时（见 `runtime::overlay` 的「覆盖层按内容区域缩放」），
    /// 桌宠与按键气泡必须**完整**落在窗内，否则会被裁掉。余量按三部分给：
    ///
    /// - **气泡向上冒的那一列**（最多 `config_bubble_max(cfg)` 颗，逐槽抬高 + 一路上浮）；
    /// - **3D 视角下部件的投影溢出**（投影按场景包围盒 fit 进目标矩形，
    ///   但部件本身可能探出场景矩形一点点）；
    /// - 抗锯齿的一两像素。
    ///
    /// 返回 `None` = 桌宠没有内容（皮肤没载入 / 目标矩形退化）→ 调用方应保持整窗。
    pub fn content_bounds(&self, cfg: &Config) -> Option<ScreenRect> {
        let dest = self.dest_rect(cfg);
        let pet = &cfg.keyboard_pet;
        if dest.w <= 0.0 || dest.h <= 0.0 {
            return None;
        }
        let m = CONTENT_MARGIN_PX as f32;
        // 竖排（右/左）从上方冒整列 → 上沿留整列高度；下方横排不占上沿，气泡带在下沿之外。
        let bottom_bubbles = pet.bubble_placement.is_bottom();
        let top = if bottom_bubbles {
            m
        } else {
            bubble_stack_height(pet) + m
        };
        // ★ 横向余量必须覆盖人物的**全部活动范围**：`wander_x` 被 clamp 在
        // ±activity_range（场景单位），换算到屏幕是 `act × scale`；旧版这里只留固定
        // 96px，活动宽度一调大人物走到边界就被覆盖层裁掉（用户报"活动时图像被截断"）。
        let scale = dest.w / (self.scene_w() as f32).max(1.0);
        let act = Self::activity_range_of(pet, self.scene_w() as f32);
        let pet_half = TEE_BASE_PX * pet.pet_scale.clamp(0.5, 5.0) * 0.5 * scale;
        let side = (act * scale + pet_half + m).max(m);
        let x0 = (dest.x - side).floor() as i32;
        let y0 = (dest.y - top).floor() as i32;
        let x1 = (dest.x + dest.w + side).ceil() as i32;
        // 下方横排：整组已为气泡带常驻上移（见 dest_rect），覆盖层下沿把这行带一并包住。
        let bubble_band = if bottom_bubbles
            && bubbles_enabled(pet)
            && self.skin.as_ref().and_then(|s| s.kb_layout.as_ref()).is_some()
        {
            bubble_row_height(pet)
        } else {
            0.0
        };
        let y1 = (dest.y + dest.h + m + bubble_band).ceil() as i32;
        // 裁到虚拟桌面：窗外的内容本来就看不见，裁掉能少占后备缓冲。
        let sx1 = self.screen.x + self.screen.w;
        let sy1 = self.screen.y + self.screen.h;
        let x0 = x0.max(self.screen.x).min(sx1);
        let y0 = y0.max(self.screen.y).min(sy1);
        let x1 = x1.min(sx1).max(x0);
        let y1 = y1.min(sy1).max(y0);
        if x1 <= x0 || y1 <= y0 {
            return None;
        }
        Some(ScreenRect {
            x: x0,
            y: y0,
            w: x1 - x0,
            h: y1 - y0,
        })
    }

    /// 直播（小窗 / 浏览器源）要包住的内容矩形（屏幕 px）——[`Self::content_bounds`]
    /// 的**紧致版**。
    ///
    /// 两者服务的场景不同，别混用：
    /// - `content_bounds`：**桌面覆盖层缩窗**，宁可大也要稳（96px 粗估环 + 顶部留满
    ///   气泡列），窗口不可见，多占一点后备缓冲无所谓。
    /// - 本函数：**直播画面**，框就是观众看到的画幅，多余留白会直接变成"人物头顶
    ///   一大片空白"（2026-12-13 用户反馈）。
    ///
    /// 尺寸由 `draw_parts` 按同一份绘制几何记录（跳跃 / 表情 / 走动 / 气泡全算进去，
    /// 取最坏值 ⇒ 逐帧稳定）。还没画过第一帧时退回 `content_bounds`——宁可大一点，
    /// 也不要在首帧把人物裁掉。
    pub fn live_content_bounds(&self, cfg: &Config) -> Option<ScreenRect> {
        match self.live_env.get() {
            Some(r) => Some(r),
            None => self.content_bounds(cfg),
        }
    }

    /// 本模块当前**持有的位图像素字节**（内存归因用，见 `runtime::mem_stats`）。
    ///
    /// 只统计**像素**（`rgba.len()`），不含 Rust 结构体开销、分配器碎片与系统侧内存——
    /// 它回答"我们的位图占了多少"，不是"进程占了多少"（后者看 `platform::working_set`）。
    pub fn retained_bytes(&self) -> RetainedBytes {
        let mut out = RetainedBytes::default();

        // 皮肤部件：同一张图常被多处持有（眼睛的合并双眼图与两只独立眼共用源图），
        // 按指针去重。
        if let Some(skin) = self.skin.as_ref() {
            let mut seen = std::collections::HashSet::new();
            let mut acc = add_unique(&mut seen, &skin.body.bmp);
            for p in skin.eyes.values() {
                acc += add_unique(&mut seen, &p.bmp);
            }
            for p in skin.eyes_pair.values() {
                acc += add_unique(&mut seen, &p.bmp);
            }
            for p in skin.hands.values() {
                acc += add_unique(&mut seen, &p.bmp);
            }
            if let Some(p) = skin.feet_back.as_ref() {
                acc += add_unique(&mut seen, &p.bmp);
            }
            if let Some(p) = skin.feet_front.as_ref() {
                acc += add_unique(&mut seen, &p.bmp);
            }
            if let Some((back, front)) = skin.feet_hr.as_ref() {
                acc += add_unique(&mut seen, back);
                acc += add_unique(&mut seen, front);
            }
            out.skin = acc;
        }

        // 三类图集：各自独立切格，与皮肤不重叠。
        let emote = self.emote_sheet.borrow().clone();
        if let Some(Some(sheet)) = emote.as_ref() {
            out.sheets += sheet.bytes();
        }
        let game = self.game_sheet.borrow().clone();
        if let Some(Some(sheet)) = game.as_ref() {
            out.sheets += sheet.bytes();
        }
        let particle = self.particle_sheet.borrow().clone();
        if let Some(Some(sheet)) = particle.as_ref() {
            out.sheets += sheet.bytes();
        }

        // 脚部旋转预烘表：只在 3D 视角建，正对画面时是 0。
        let foot = self.foot_rot.borrow().clone();
        if let Some(cache) = foot.as_ref() {
            out.foot_rot = cache
                .back
                .iter()
                .chain(cache.front.iter())
                .map(|b| b.rgba.len())
                .sum();
        }

        // 手部 3D 预烘（静止 + 按键）。
        let hand = self.hand.borrow().clone();
        if let Some(cache) = hand.as_ref() {
            out.hand = cache.bytes();
        }

        out.paints = self.paints.bytes();
        // jelly 旋转缓存按物理尺寸预烘，与 paints 同属绘制期位图，一并计入内存归因。
        out.paints = out
            .paints
            .saturating_add(self.jelly_rot.borrow().bytes());
        out
    }
}

impl Module for KeyboardPetModule {
    fn enabled(&self, config: &Config) -> bool {
        config.pet_layer_active()
    }

    /// 关掉桌宠的那一刻释放独占的烘焙位图。与 [`Self::reload_assets`] 清同一批字段
    /// （皮肤部件、三类图集、脚/手旋转表、透视缓存），区别只在**不重置 morph/交互态**
    /// ——那些是几个 `Cell`，没有像素，重开时由 `tick` 的关闭分支自行收场。
    /// 不清这些的话，覆盖层 park 后不再有 `DrawCmd::Image`，`render` 那两层缓存的
    /// `strong_count > 1` 护栏也就永远不会触发，位图会一直冻在内存里（用户报
    /// "关了桌宠内存不回落"）。重开时 `ensure_skin` 见 `skin=None` 会重新加载。
    fn release_memory(&mut self) {
        self.skin = None;
        self.skin_id.clear();
        self.asset_key.clear();
        self.failed_key.clear();
        self.emote_sheet.borrow_mut().take();
        self.game_sheet.borrow_mut().take();
        self.sleep_weapon_bake.borrow_mut().take();
        self.particle_sheet.borrow_mut().take();
        self.particles.borrow_mut().clear();
        self.foot_rot.borrow_mut().take();
        self.hand.borrow_mut().take();
        self.paints.clear();
        self.jelly_rot.borrow_mut().clear();
    }

    fn tick(&mut self, _tick: &Tick, config: &Config, input: &Option<InputEvent>) {
        if !config.pet_layer_active() {
            // 与虚拟键盘同口径：关闭期间把交互状态清干净。否则"按着键时关掉、过几分钟
            // 再打开"会看到幽灵按键：held 残留 → 图层手停在按下帧、next_change_ms 空转、
            // sleeping 卡在睡眠态（唤醒只能等下一次真实输入）。
            // ★ 攻击/钩锁也必须一起清：它们的 `attack_now/hook_now` 只在 draw 时
            // 判过期。关闭期间没有 draw，再打开若恰好还在 620/1600ms 内，就会
            // 接着播一次"上辈子"的挥击/钩锁。
            if !self.held.is_empty()
                || self.left_held > 0
                || self.right_held > 0
                || self.mouse_held > 0
                || self.sleeping.get()
                || self.attack.borrow().is_some()
                || self.hook.borrow().is_some()
            {
                self.held.clear();
                self.left_held = 0;
                self.right_held = 0;
                self.mouse_held = 0;
                self.last_key = None;
                self.sleeping.set(false);
                self.key_times.borrow_mut().clear();
                self.bubbles.borrow_mut().clear();
                *self.emote_play.borrow_mut() = None;
                *self.attack.borrow_mut() = None;
                self.weapon_rot_lock_until.set(0.0);
                *self.hook.borrow_mut() = None;
                self.hook_land_x.set(0.0);
                self.recover_until.set(0.0);
                self.approach.set(false);
                self.stood_for_decision.set(false);
                self.force_sit_until.set(0.0);
                self.front_sit_until.set(0.0);
                self.force_sleep_until.set(0.0);
                *self.eye_override.borrow_mut() = None;
                self.wheel_pulse_until
                    .set([f64::NEG_INFINITY, f64::NEG_INFINITY]);
                self.move_dir.set((0.0, 0.0));
                self.dirty.set(true);
            }
            // 动作表也要收场：否则关闭期间留下 active，再打开会接着播"上辈子"的动作。
            self.actions.stop();
            self.reset_action_session();
            return;
        }
        // 时钟与表情模式缓存（`next_change_ms` 轮询时没有 config，只能读缓存）。
        self.now_ms.set(_tick.elapsed_ms);
        self.mouse_reaction
            .set(config.keyboard_pet.mouse_move_reaction);
        self.expire_wheel_pulses(self.now_ms.get());
        if self.move_dir.get() != (0.0, 0.0) && self.now_ms.get() - self.move_at.get() > 350.0 {
            self.move_dir.set((0.0, 0.0));
        }
        // 气泡寿命：高级设置，只从 config 读（面板不暴露）。0/负数/非有限回落默认。
        self.bubble_life_ms
            .set(config_bubble_life(&config.keyboard_pet));
        // Q 弹速率缓存（tick_tee 没有 config 参数，只能读缓存）。
        self.jelly_speed.set(config.keyboard_pet.jelly_speed);
        self.expr_mode
            .set(match config.keyboard_pet.expression_mode.as_str() {
                "cycle" => 1,
                "auto" => 2,
                _ => 0,
            });
        self.cycle_ms
            .set(config.keyboard_pet.expression_cycle_ms.max(1000));
        // 皮肤按名字懒加载：配置里换了皮肤/布局/风格、或首次启用时载入一次。
        // 失败只记日志，不影响其它模块（`draw` 里 skin 为 None 就什么都不画）。
        self.ensure_skin(config);
        let beh = self.behavior.get();
        // ★ 入睡改为活动抽签池里的概率事件（2026-12-12 用户口径）：不再由空闲计时器
        // 触发。抽签点在 tick_tee 的常规决策里（wander/run/idle/sleep 同池），满足
        // "活动等待门槛后、站定时才可能入睡"，杜绝"鼠标一停就秒睡"。
        // 唯一保留的自动路径：JSON 强制 sleep（debug/probe）由 apply_fired 处理。
        // 睡眠中周期性冒官方 zzz 表情（游戏 AFK 没有自动 zzz，这里按用户口径补齐睡眠语义）。
        // 冒够 behavior.sleep_max_zzz 枚就自动醒来活动（0 = 无限睡，老行为）：
        // 醒来后设清醒期，期间即便还空闲也不会立刻回睡。
        if self.sleeping.get() && _tick.elapsed_ms >= self.emote_next_zzz.get() {
            self.emote_next_zzz.set(_tick.elapsed_ms + beh.sleep_zzz_every_ms);
            self.play_emote(emote::Emote::Zzz);
            if beh.sleep_max_zzz > 0 {
                let n = self.sleep_zzz_count.get() + 1;
                self.sleep_zzz_count.set(n);
                if n >= beh.sleep_max_zzz {
                    // ★ 连睡计数（2026-12-12）：自动醒来 = 又一段睡完成。若醒来后没有
                    // 真实输入又抽中入睡，权重按 streak 提高；达 sleep_streak_max 则
                    // 强制先活动（抽签里 sleep_w 归零）。真输入在 note_activity 清零。
                    self.sleep_streak.set(self.sleep_streak.get() + 1);
                    self.sleep_rest_until
                        .set(_tick.elapsed_ms + beh.sleep_wake_rest_ms);
                    self.wake_up(_tick.elapsed_ms);
                }
            }
        }
        // tee 行为状态机：动画时钟 + 决策 + 闲逛位移 + 跳跃抛物线
        if self.skin.is_some() {
            // 活动范围：单位 = 人物可见宽度（tee 身高的一半，约一个身子宽）。
            // 「活动宽度」是**单侧**范围；再按场景留出人物自身宽度，别走到窗外。
            // 口径与直播信封共用 [`Self::activity_range_of`]——两处各写一遍必然漂移。
            self.activity_range
                .set(Self::activity_range_of(&config.keyboard_pet, self.scene_w() as f32));
            self.wander_wait_ms.set(
                (config.keyboard_pet.wander_wait_sec.clamp(5.0, 30.0) as f64) * 1000.0,
            );
            self.tick_tee(_tick);
        }
        let code = input.as_ref().and_then(|ev| match ev {
            InputEvent::KeyDown { key, .. } | InputEvent::KeyUp { key, .. } => key_code_name(key),
            _ => None,
        });
        match input {
            Some(InputEvent::KeyDown {
                key,
                repeated: false,
                ..
            }) => {
                if let Some(code) = &code {
                    self.held.entry(code.clone()).or_insert((*key, 0)).1 += 1;
                    self.last_key = Some(code.clone());
                    self.record_activity();
                    // ★ KuroCat 双手反应：按键事件锁定归属（鼠标活跃全给右手，否则按
                    // 屏幕左右半区），手记住 keyId + t0 + down，交替打字时双手各自停留。
                    // ★ 只对本键盘布局**真实存在的键**做手部反应（用户 2026-12-15 报的 bug：
                    // 按布局外的键手也落下/缩小——但板上没有那颗键可落，属误触发）。
                    // held/last_key 上面照常记（打字态/眼睛注视需要知道有输入），只是
                    // 不给手落点、不让手缩小。
                    if self.on_board(code) {
                        let side = self.hand_side_for(code);
                        self.assign_hand_key(code, self.now_ms.get(), side);
                    }
                    // 按键气泡触发（2026-12-15 二值化）：勾「气泡接管」= 键帽文字整板
                    // 隐藏、按键一律冒气泡（气泡是文字的替身）；不勾 = 键帽文字总是
                    // 显示、不冒气泡——旧"可读线以下整板藏字才冒"的自动判据已删，与
                    // 绘制端（scene.rs）共用同一组布尔，不会再各算一套。紧凑样式恒不
                    // 印字，气泡照旧兜底；没有键盘板（布局加载失败）时不冒。
                    // 文案权威是布局：布局内的键显示键帽文本；布局外的键不冒气泡。
                    let bubbles_wanted = (config.keyboard_pet.bubble_takeover
                        || config.keyboard_pet.compact_keyboard)
                        && self
                            .skin
                            .as_ref()
                            .and_then(|s| s.kb_layout.as_ref())
                            .is_some();
                    if bubbles_wanted {
                        // ★ 文案由**键盘布局**控制（2026-12-11 用户口径：像虚拟键盘那样，
                        // 布局是文案权威）：布局内的键按图例 + Shift⊕Caps 解析（与键帽
                        // 印字 `PetBoard::legend` 同一条规则），布局外的键**不冒气泡**
                        // （键盘上没画这颗键）。
                        let shift = self.held.contains_key("ShiftLeft")
                            || self.held.contains_key("ShiftRight");
                        let caps = crate::platform::win_util::caps_lock_on();
                        let label = self
                            .skin
                            .as_ref()
                            .and_then(|s| s.kb_layout.as_ref())
                            .and_then(|kb| {
                                kb.keys
                                    .iter()
                                    .find(|k| k.held_name.as_deref() == Some(code.as_str()))
                            })
                            .and_then(|k| {
                                let upper = if k.caps { caps ^ shift } else { shift };
                                let t = if upper { k.shift.as_str() } else { k.base.as_str() };
                                if !t.trim().is_empty() {
                                    Some(t.to_string())
                                } else {
                                    // 布局内无文本键（鼠标件/空格）的最小兜底。
                                    match key {
                                        KeyCode::Space => Some("␣".into()),
                                        KeyCode::MouseLeft => Some("L".into()),
                                        KeyCode::MouseRight => Some("R".into()),
                                        _ => None,
                                    }
                                }
                            });
                        // ★ 布局外的键**不冒气泡**（2026-12-11 用户口径：键盘上没画这颗
                        // 键，气泡无从谈起——game 布局没有 Backspace，按它就不冒）。
                        if let Some(label) = label {
                            let now = self.now_ms.get();
                            let cap = config_bubble_max(&config.keyboard_pet);
                            let mut b = self.bubbles.borrow_mut();
                            b.retain(|(_, t)| now - *t < self.bubble_life_ms.get());
                            b.push((label, now));
                            if b.len() > cap {
                                let overflow = b.len() - cap;
                                b.drain(0..overflow);
                            }
                            self.dirty.set(true);
                        }
                    }
                }
                // 数据驱动动作的按键触发：只认 `trigger: "key"`，睡眠中不播。
                let now = self.now_ms.get();
                let mut kctx = self.action_ctx(now, true);
                kctx.can_play = !self.sleeping.get()
                    && now >= self.recover_until.get()
                    && !self.approach.get()
                    && self.attack.borrow().is_none()
                    && self.hook.borrow().is_none();
                if let Some(f) = self.actions.on_key(now, &kctx) {
                    self.apply_fired(now, &f);
                    self.dirty.set(true);
                }
                match hand_of(key) {
                    Some(Hand::Left) => {
                        self.left_held = self.left_held.saturating_add(1);
                        self.dirty.set(true);
                    }
                    Some(Hand::Right) => {
                        self.right_held = self.right_held.saturating_add(1);
                        self.dirty.set(true);
                    }
                    None => {}
                }
            }
            Some(InputEvent::KeyUp { key, .. }) => {
                if let Some(code) = &code {
                    if let Some(n) = self.held.get_mut(code) {
                        n.1 = n.1.saturating_sub(1);
                        if n.1 == 0 {
                            self.held.remove(code);
                        }
                    }
                    // 最近按下的那只抬起后，姿态回落到仍按着的某个键；全松开就回闲置。
                    if self.last_key.as_deref() == Some(code.as_str()) {
                        self.last_key = self
                            .held
                            .iter()
                            .filter(|(_, (_, n))| *n > 0)
                            .map(|(k, _)| k.clone())
                            .min();
                    }
                    // ★ KuroCat onKeyUp：松开键 → 该手 down=false，但仍停留 HAND_KEY_LINGER_MS。
                    self.release_hand_key(code);
                }
                match hand_of(key) {
                    Some(Hand::Left) => {
                        self.left_held = self.left_held.saturating_sub(1);
                        self.dirty.set(true);
                    }
                    Some(Hand::Right) => {
                        self.right_held = self.right_held.saturating_sub(1);
                        self.dirty.set(true);
                    }
                    None => {}
                }
                // 松开也是活动：长按期间没有非重复 KeyDown，不能让睡眠/坐态
                // 一直保持到下一次按键。先更新 held，再唤醒，恢复期不会与打字态冲突。
                self.note_activity();
                if self.sleeping.get() {
                    self.wake_up(self.now_ms.get());
                }
                self.dirty.set(true);
            }
            Some(InputEvent::MouseDown { button, .. }) => {
                self.mouse_held = self.mouse_held.saturating_add(1);
                self.dirty.set(true);
                let mode = self.mouse_reaction.get();
                // 鼠标按键也进 held/last_key：键盘板要高亮鼠标件，落键手也要认它。
                if let Some(code) = mouse_button_code(button) {
                    if let Some(name) = key_code_name(&code) {
                        self.held.entry(name.clone()).or_insert((code, 0)).1 += 1;
                        self.last_key = Some(name.clone());
                        // ★ 鼠标左右键同样要有落键手反应：归属离它近的手
                        // （近手正按着别的键时换远手），绘制端据此移到对应键帽位并缩小。
                        // 三档都落手（仅手部跟随档只是不驱动眼神/倾身/连点表情）。
                        if self.on_board(&name) {
                            let side = self.hand_side_for(&name);
                            self.assign_hand_key(&name, self.now_ms.get(), side);
                        }
                    }
                }
                // ★ 鼠标按键在三档都是强互动：一定刷新活动时钟（并唤醒睡眠）、把活动中的
                // 桌宠叫回键盘前（held → typing_held → interacting）。
                // 「按键时注视」「完整反应」两档：左/右键与键盘同口径计入频率窗口（驱动情绪
                // 强度表情）；「仅手部跟随」档：只走 note_activity（唤醒/活动/叫回），不计入频率表情。
                match button {
                    MouseButton::Left | MouseButton::Right if mode.full_button_react() => {
                        self.record_click()
                    }
                    _ => self.note_activity(),
                }
            }
            Some(InputEvent::MouseUp { button, .. }) => {
                self.mouse_held = self.mouse_held.saturating_sub(1);
                self.dirty.set(true);
                if let Some(code) = mouse_button_code(button) {
                    if let Some(name) = key_code_name(&code) {
                        if let Some(n) = self.held.get_mut(&name) {
                            n.1 = n.1.saturating_sub(1);
                            if n.1 == 0 {
                                self.held.remove(&name);
                            }
                        }
                        // 落键手松开：同键盘 KeyUp 语义（down=false，停留窗内仍停在按键位）。
                        self.release_hand_key(&name);
                        // 最近按下的鼠标键抬起后回落到仍按着的键（与键盘同语义）。
                        if self.last_key.as_deref() == Some(name.as_str()) {
                            self.last_key = self
                                .held
                                .iter()
                                .filter(|(_, (_, n))| *n > 0)
                                .map(|(k, _)| k.clone())
                                .min();
                        }
                    }
                }
            }
            Some(InputEvent::MouseWheel {
                delta, horizontal, ..
            }) if !horizontal => {
                // 滚轮与虚拟键盘同口径：脉冲高亮（50ms 自动收走），无抬起事件；
                // 只亮键帽、不分配落键手（手不跟着滚轮动）。
                if let Some(code) = wheel_button_code(*delta) {
                    if let Some(name) = key_code_name(&code) {
                        let idx = usize::from(code == KeyCode::WheelDown);
                        let mut until = self.wheel_pulse_until.get();
                        until[idx] = self.now_ms.get() + WHEEL_PULSE_MS;
                        self.wheel_pulse_until.set(until);
                        self.held.entry(name).or_insert((code, 0)).1 = 1;
                        // 鼠标按键是强信号：三档都刷新活动时钟并唤醒睡眠（滚轮只脉冲高亮、
                        // 不分配落键手，也不驱动眼神/倾身——那是按键才有的）。
                        self.note_activity();
                        if self.sleeping.get() {
                            self.wake_up(self.now_ms.get());
                        }
                        self.dirty.set(true);
                    }
                }
            }
            _ => {}
        }
    }

    fn draw(&self, draw: &mut DrawList, config: &Config) {
        if !config.pet_layer_active() {
            return;
        }
        // `draw` 是 &self，皮肤载入放在 tick 里做；这里只读。皮肤没就绪就什么都不画。
        let Some(skin) = &self.skin else {
            return;
        };
        let dest = self.dest_rect(config);
        if dest.w <= 0.0 || dest.h <= 0.0 {
            return;
        }
        self.draw_parts(draw, config, skin, dest);
    }
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_mouse_reaction;
#[cfg(test)]
mod tests_typing_only;
#[cfg(test)]
mod tests_emotion_cadence;
#[cfg(test)]
mod tests_gestures;
#[cfg(test)]
mod tests_weapon_switch;
#[cfg(test)]
mod tests_jelly_speed;
