//! 配置读写。文件位置：`<程序目录>/config.json`（便携化，见 `core::paths`）。
//!
//! 三个必须保持不变的性质（否则用户升级时会丢配置）：
//! 1. 字段名与 Python 版**完全一致**（snake_case）
//! 2. 缺失字段用 `#[serde(default)]` 补默认值 → 老配置文件能直接读
//! 3. 未知字段**忽略**（不报错）→ 不加 `#[serde(deny_unknown_fields)]`

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[cfg(test)]
use crate::core::error::CurSeenError;
#[cfg(test)]
use std::fs;

// ─── 拆分（纯移动）───
mod defaults;
mod persist;
mod sections;
mod store;
use defaults::*;
pub use defaults::{
    auto_bitrate_kbps, GifSettings, BORDER_MODE_LABELS, BORDER_MODE_VALUES, DEFAULT_BITRATE,
    DEFAULT_GIF_LONG_EDGE, DEFAULT_MIC_DENOISE, DEFAULT_PIN_RING_CAP, GIF_FPS_LABELS,
    GIF_FPS_VALUES, GIF_MAX_LONG_EDGE, GIF_SIZE_LABELS, GIF_SIZE_LONG_EDGE, MIC_DENOISE_LABELS,
    MIC_DENOISE_VALUES, PIN_CAP_LABELS, PIN_CAP_VALUES, RECORD_BITRATE_KBPS, RECORD_BITRATE_LABELS,
    RECORD_BITRATE_LEGACY_INDEX, RECORD_BITRATE_VALUES, RECORD_FPS_LABELS, RECORD_FPS_VALUES,
    RECORD_HARDWARE_LABELS, RECORD_RESOLUTION_LABELS, RECORD_RESOLUTION_LONG_EDGE,
};
pub use sections::{
    default_card_expanded, default_keyboard_pet_width_pct, default_pet_live, AudioRecordSettings, ButtonRippleCfg,
    ButtonSoundCfg, BubblePlacement, ClipPanelGeom, ClipSettings, DrawingHotkeys, DrawingSettings, GeneralSettings,
    GlobalSettings, HotkeySettings, KeyDisplaySettings, KeyboardPetSettings, LiveLayerSettings,
    LiveMode, MagnifierFullscreenSettings, MagnifierPipSettings, MouseReactionMode, NoteSettings,
    OverlaySettings,
    ParamValue, Pen, RecordSettings, ScreenshotSettings, TimerSettings, TrailDetail, TrailSettings,
    UiSettings, VirtualKeyboardSettings, CARD_IDS, CLIP_ENTRIES_LABELS, CLIP_ENTRIES_VALUES,
    FULLSCREEN_ZOOM_MAX, FULLSCREEN_ZOOM_MIN, KEYBOARD_PET_DEFAULT_KEY_RADIUS,
    KEYBOARD_PET_JELLY_SPEED_RANGE,
    KEYBOARD_PET_BUBBLE_MAX_DEFAULT, KEYBOARD_PET_BUBBLE_MAX_RANGE,
    KEYBOARD_PET_DESKMAT_FILL_DEFAULT, KEYBOARD_PET_DESKMAT_FILL_LEGACY,
    KEYBOARD_PET_KEY_FONT_RATIO_DEFAULT, NOTE_ALPHA_MAX,
    NOTE_ALPHA_MIN, NOTE_FONT_MAX, NOTE_FONT_MIN, PIP_PANEL_MAX, PIP_PANEL_MIN, PIP_ZOOM_MAX,
    PIP_ZOOM_MIN, TIMER_DURATION_MAX, TIMER_DURATION_MIN, TIMER_FONT_MAX, TIMER_FONT_MIN,
    TIMER_OFFSET_MAX, TIMER_OFFSET_MIN,
};
pub use store::{
    StoreSettings, UpdateSettings, DEFAULT_STORE_GITEE_URL, DEFAULT_STORE_GITHUB_URL,
    DEFAULT_UPDATE_GITEE_URL, DEFAULT_UPDATE_GITHUB_URL,
};

/// 父目录 fsync 的实现，由 `platform` 在启动时注册（见 [`Config::save`] 第 ④ 步）。
///
/// ★ 用注入而不是直接调 `platform::win_util::sync_dir`：依赖方向是
/// `core ← platform`，`core` 反向引用 `platform` 就是分层违规（AGENTS.md 第三节）。
/// 抓屏那条路（`core::backdrop::Backdrop::capture` 收一个抓屏函数）是同一个手法。
/// 未注册时（单测 / 平台未提供）跳过该步——见 `save` 里的说明。
static DIR_SYNC: OnceLock<fn(&Path) -> bool> = OnceLock::new();

/// 注册父目录 fsync 实现。幂等：重复注册保留**先注册**的那个（钩子只应有一个实现）。
pub fn set_dir_sync(f: fn(&Path) -> bool) {
    let _ = DIR_SYNC.set(f);
}

/// 配置只读标志：读取失败且重试耗尽后置位，进程存活期内所有 `save()` 跳过写盘。
///
/// ★ 为什么需要：`Config::load()` 的"读取失败"（文件被同步盘/杀软短暂独占、权限不足）
/// 返回 `Err`，而 `lib.rs` 入口可以对它 `unwrap_or_default()` 回落成出厂值。若照常
/// `save()`，这份**没有迁移标记**的出厂值会覆盖用户原配置且不留备份。置位本标志后，
/// 本次进程以"只读模式"运行：内存里用回落的默认配置，但绝不写盘，用户的原文件保持原样。
/// 与 [`DIR_SYNC`] 同为进程级、只增不减（一旦读失败，本次会话就不再信任写盘）。
static CONFIG_READ_ONLY: AtomicBool = AtomicBool::new(false);

/// 置位只读模式（读取失败耗尽重试时调用）。幂等。
pub fn set_config_read_only() {
    CONFIG_READ_ONLY.store(true, Ordering::Relaxed);
}

/// 当前是否处于配置只读模式。
pub fn config_read_only() -> bool {
    CONFIG_READ_ONLY.load(Ordering::Relaxed)
}

/// 测试用：钩子是否已注册（避免测试之间互相污染时无法判因）。
#[cfg(test)]
pub(crate) fn dir_sync_registered() -> bool {
    DIR_SYNC.get().is_some()
}

/// 五个鼠标按键的键名。`ripple_bindings` / `sound_bindings` 的键就是它，
/// 面板子卡的展开态 id（`ripple.<key>`）也由它派生（声音卡已平铺，无 `sound.<key>` 子卡）。
///
/// **单一定义点**：`ui::model::BUTTON_KEYS` 是从这里转出去的别名，别再写第二份字面量。
pub const BUTTON_KEYS: [&str; 5] = ["left", "right", "middle", "x1", "x2"];

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Config {
    #[serde(default)]
    pub trail: TrailSettings,
    #[serde(default)]
    pub key_display: KeyDisplaySettings,
    #[serde(default)]
    pub drawing: DrawingSettings,
    /// 截图与贴图（屏幕页顶层卡之一；原「录制」页，重排）。
    #[serde(default)]
    pub screenshot: ScreenshotSettings,
    /// 视频录制（屏幕页顶层卡之三；原「屏幕录制」）。
    #[serde(default)]
    pub record: RecordSettings,
    /// GIF录制（屏幕页顶层卡之二）。与录屏共用采集管线。
    #[serde(default)]
    pub gif: GifSettings,
    /// 直播图层窗：第二块画布，可屏外摆放给直播软件窗口捕获；
    /// 各效果按路由表决定画进桌面 / 直播 / 两者。
    #[serde(default)]
    pub live: LiveLayerSettings,
    /// 键盘桌宠的直播捕获设置（独立于虚拟键盘的 `live`）。
    /// 出厂 = 桌面模式（不改现有行为）；端口默认 8766，与键盘的 8765 分开，
    /// 两路浏览器源可同时开而互不抢端口。老配置缺此字段时由 serde 补默认。
    #[serde(default = "default_pet_live")]
    pub pet_live: LiveLayerSettings,
    /// 虚拟键盘（「键盘」页，与击键回显并列）。
    #[serde(default)]
    pub virtual_keyboard: VirtualKeyboardSettings,
    /// 键盘桌宠（PNG 图层式形象 + 小键盘，独立模块；与 `virtual_keyboard` 并列）。
    /// 旧键 `desk_pet` 由 `persist::migrate_keyboard_pet_namespace` 在 JSON 层搬过来，
    /// alias 只作二次兜底（例如测试直接反序列化老 JSON）。
    #[serde(default, alias = "desk_pet")]
    pub keyboard_pet: KeyboardPetSettings,
    /// 击键音效（「键盘」页）：按键时按 Lua 脚本选定的音效发声。
    #[serde(default)]
    pub key_sound: KeySoundSettings,
    #[serde(default)]
    pub general: GeneralSettings,
    /// 覆盖层全局置顶策略（轴 A·窗口置顶，对一切屏幕工具生效）。
    #[serde(default)]
    pub overlay: OverlaySettings,
    #[serde(default)]
    pub ui: UiSettings,
    #[serde(default)]
    pub global: GlobalSettings,
    /// 放大镜·画中画（独立原生模块，放屏幕页；原「其它」页，重排）。
    #[serde(default)]
    pub magnifier_pip: MagnifierPipSettings,
    /// 放大镜·全屏放大（同一底层的另一种形态，与画中画互斥；放屏幕页）。
    #[serde(default)]
    pub magnifier_fullscreen: MagnifierFullscreenSettings,
    #[serde(default)]
    pub hotkeys: HotkeySettings,
    /// Lua 扩展脚本框架（`assets/lua/` 下的扩展脚本 + 每脚本参数记忆）。见 `LuaExtSettings`。
    #[serde(default)]
    pub lua_ext: LuaExtSettings,
    /// 在线脚本库：两条清单地址 + 当前来源（设置页「官方资源下载」）。
    #[serde(default)]
    pub store: StoreSettings,
    /// 本体更新清单：两条 `update.json` 地址；选中源跟随 [`StoreSettings::source`]。
    #[serde(default)]
    pub update: UpdateSettings,
    /// 便签（「工具」页顶层卡，重排）。
    #[serde(default)]
    pub sticky_note: NoteSettings,
    /// 剪贴板历史（「工具」页顶层卡）。独立原生 Win32 面板窗 + 后台监听。
    #[serde(default)]
    pub clipboard: ClipSettings,
    /// ★ 一次性迁移标记：8 位颜色串已统一为 `#RRGGBBAA`。
    ///
    /// 此前写盘的是 `#AARRGGBB`，与取色器 / Lua 脚本 / `[R,G,B,A]` 数组三处对不上
    /// （`#FF000040` 被读成不透明深蓝、`#00FFCCBF` 被读成全透明）。升级时 [`Config::load`]
    /// 会在 **JSON 层**把老串轮转一次并立刻落盘；这个标记保证只做一次。
    /// 恒 false 时不写盘（避免"打开面板零操作也改配置"）。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub color_hex_v2: bool,
    /// 录屏分辨率档从旧顺序「原始 / 1080p / 720p / 1440p / 2160p」调整为新顺序
    /// 「原始 / 720p / 1080p / 1440p / 2160p」（清晰度升序）后，`record.resolution` 存的是
    /// 下标，老配置里的 `1`=1080p、`2`=720p 必须重映射成新下标 `2` / `1`。这个标记锁住
    /// "只映射一次"——否则已迁移的 `2`（1080p）下次启动又会被映射回 `1`（720p），越改越错。
    /// 恒 false 时不写盘（避免"打开面板零操作也改配置"）。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub resolution_order_v2: bool,
    /// ★ 一次性迁移标记：虚拟键盘 + 键盘桌宠已合并为**唯一键盘**——旧配置里
    /// 桌宠启用时的布局/视角/板级参数在 JSON 层搬进 `virtual_keyboard.*`，只做一次。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unified_keyboard_v1: bool,
    /// 二次迁移：桌宠是键盘的呈现类型，不再是独立开关——旧配置「桌宠开、虚拟键盘关」
    /// 自动抬成「键盘开 + 桌宠类型」，之后总开关由用户控制（不再反复改写）。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unified_keyboard_v2: bool,
}

impl Config {
    /// 画中画放大是否**在屏运行**：勾选（载入）× 快捷键激活，两者同时为真。
    ///
    /// ★ 用户口径：面板勾选只是"载入模块"，真正上屏只能靠启停快捷键。
    /// 所有帧门/渲染/滚轮武装的判据一律用本函数，**不要**直读 `enabled`——
    /// 那会把"勾了但还没按键"误当成"在屏"。
    pub fn pip_running(&self) -> bool {
        self.magnifier_pip.enabled && self.magnifier_pip.active
    }

    /// 全屏放大是否**在屏运行**（见 [`Self::pip_running`]）。
    pub fn fullscreen_running(&self) -> bool {
        self.magnifier_fullscreen.enabled && self.magnifier_fullscreen.active
    }
}

/// Lua 扩展脚本框架设置（`config.lua_ext`）。
///
/// 通用扩展脚本统一放在 `assets/lua/scripts/`（源码 `main/assets/lua/scripts`，部署同步到
/// `build/assets/lua/scripts`）；`MouseTrail/` 等模块特效脚本仍归各模块文件夹。
/// 每脚本一套参数（`params[id][key]`），值与键由脚本 `schema()` 声明，机制与
/// `key_sound.params` 完全一致：**没动过的参数不落盘**，缺键时脚本侧 `params.x or 默认` 兜底。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct LuaExtSettings {
    /// 每脚本参数表：`params[脚本id][参数key] = 值`。
    #[serde(default)]
    pub params: HashMap<String, HashMap<String, Value>>,
    /// ★ 脚本页**常驻运行列表**（不止 `composite`——`scripts/` 下任何
    /// 可运行脚本（含 `role="effect"`、未声明 role 的）开关打开都落这里）。
    ///
    /// 用户在 `scripts/` 放脚本（拖尾 + 点击声音 + …同时实现，或直接复制一份特效脚本），
    /// 宿主给脚本全开放 API（事件 + 绘制 + 声音）；列表里的每个 id 一个常驻实例**同时运行**。
    /// 空表不落盘（skip_serializing_if），出厂数据零冗余；参数仍存 `params[id]`。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub composite_active: Vec<String>,
    /// ★ image 脚本**启用列表**（用户口径：`scripts/` 下每个脚本都要有开关）。
    ///
    /// 这一族是贴图右键「脚本」里的**手动动作**：开关打开 = 菜单里出现这一条，
    /// 关掉 = 收起（不留空条目）。出厂为空（与"所有脚本出厂全关"同口径），所以首次
    /// 打开时「脚本」是空壳 + 灰色占位项——用户去脚本页勾开要用的脚本即可。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub image_active: Vec<String>,
    /// ★ 包卡下拉选择：`pack_id -> child_id`。
    ///
    /// 包卡在脚本页是**一张卡**，标题栏下拉决定当前运行哪个子脚本；`composite_active`
    /// 仍只记"实际在跑的脚本 id"，因此开关/运行列表的判据不需要第二套。
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub pack_selected: HashMap<String, String>,
}

impl LuaExtSettings {
    /// 有没有常驻实例在跑（帧门判据用）。★ 只看 `composite_active`——image 脚本点了才
    /// 跑一次、不常驻，不该让覆盖层因为"菜单开着"就一直不 park。
    pub fn composite_running(&self) -> bool {
        !self.composite_active.is_empty()
    }

    /// 这个脚本的开关是否**打开**（不看 role）。★ 脚本热键派发的**唯一**判据入口
    /// （卡片开关关着时热键还能跑脚本，是因为派发侧只看 `params[id].hotkey`、
    /// 从不查启用列表）。
    ///
    /// 为什么不走 [`Self::role_is_active`]：那要先知道 role，而 role 得扫 Lua 目录
    /// （热键在**每次按键**的热路径上，不能每次扫盘）。两张启用列表本身就是 role 唯一
    /// 的落点（见 [`Self::role_list`] 的落点映射），所以"任一列表里有它"与
    /// `∃role. role_is_active(role, id)` 同义——等价性由单测钉死。
    ///
    /// `keysound` 脚本无落点（由键盘页 `key_sound.script` 管理），因此这里恒为关：
    /// 它本来也不该注册全局热键。
    pub fn script_active(&self, id: &str) -> bool {
        self.composite_active.iter().any(|x| x == id) || self.image_active.iter().any(|x| x == id)
    }

    /// 某 role 下这个脚本的开关是否**打开**。★ 唯一判定入口：UI 初值、菜单过滤、
    /// 帧门判据一律走这里，不许再备第二套口径（双源必错——曾因"菜单缺键=开"与
    /// "脚本卡缺键=关"分叉，出厂态自己打自己）。
    ///
    /// ★ 未知 role 一律当关（新 role 忘了登记列表 = 出厂缺省，而不是"默认全开"）。
    pub fn role_is_active(&self, role: &str, id: &str) -> bool {
        self.role_list(role).iter().any(|x| x == id)
    }

    /// 该 role 的启用列表。★ 落点映射（放宽）：
    /// - `image` → `image_active`（菜单可见性，语义独立）；
    /// - `keysound` → **无落点**（击键音效由键盘页 `key_sound.script` 专属管理，不走开关列表）；
    /// - **其它一切 role（`composite`/`effect`/未来新 role）→ `composite_active`**
    /// （常驻运行列表）。这样"往 `scripts/` 复制任何特效脚本"都有开关可开——
    /// `scripts/fireflies`（`role="effect"`）与 `scripts/composite_demo` 同一落点。
    ///
    /// 列表本身就带语义，取长度/查成员都用它，避免调用方 `match role` 再抄一遍判据。
    pub fn role_list(&self, role: &str) -> &[String] {
        match role {
            "image" => &self.image_active,
            "keysound" => &[],
            _ => &self.composite_active,
        }
    }

    /// 打开 / 关掉某 role 下这个脚本的开关（幂等；列表空 ⟺ 全关，不落盘的保证
    /// 由字段级 `skip_serializing_if` 承担）。落点映射与 [`Self::role_list`] 一致；
    /// `keysound` 无落点：宁可什么都不写，也不要悄悄落到一个没人读的列表里。
    pub fn set_role_active(&mut self, role: &str, id: &str, active: bool) {
        let list = match role {
            "image" => &mut self.image_active,
            "keysound" => return,
            _ => &mut self.composite_active,
        };
        let has = list.iter().any(|x| x == id);
        if active && !has {
            list.push(id.to_string());
        } else if !active && has {
            list.retain(|x| x != id);
        }
    }
}

/// 击键音效设置。对应 `config.key_sound` 的 Rust 侧语义层。
///
/// # 脚本契约（assets/lua/ 下的预设脚本头注释是权威版本；统一 `run(ctx,params)`）
///
/// 每次按键（含长按自动重复）宿主经引擎缓存调脚本 `run(ctx, params)`，
/// `ctx` 按 `role="keysound"` 打包：
/// - `ctx.key`：与击键回显一致的键名（`KeyCode::display_name`）；
/// - `ctx.mods`：`{ ctrl=bool, alt=bool, shift=bool, win=bool }`；
/// - `ctx.repeated`：是否长按自动重复；`ctx.dt`：距上次 KeyDown 的毫秒数（首键为 0）；
/// - `ctx.sounds`：宿主扫「音效文件夹」得到的音频文件名列表（`{"a.wav",…}`）。
///
/// 返回值语义：`ctx.sounds` 里的**文件名**（或它的**索引**）→ 播放它；
/// `false` → **强制静音**（连默认音也不响）；`nil` → 落回「音效文件」行的默认音。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct KeySoundSettings {
    /// 总开关。
    #[serde(default)]
    pub enabled: bool,
    /// 脚本 id = `assets/lua/KeySound/` 下的文件名 stem（击键音效专属目录，
    /// 如 `KeySound/unified_sound`，解析用 `lua_ext_dir().join(id+".lua")`）。
    #[serde(default = "default_key_sound_script")]
    pub script: String,
    /// 音量百分比（0–100）。
    #[serde(default = "default_key_sound_volume")]
    pub volume: u8,
    /// 默认音（兜底）：脚本 `run` 返回 `nil` 时播这个。存**文件名**，解析顺序
    /// 便携相对 → `assets/Sounds/`（出厂 `click3` 就在鼠标点击音效目录里）。
    /// ★ 起面板不再有这一行（脚本参数里的 `file` 浏览按钮取代了它），
    /// 字段仅作出厂兜底保留。
    #[serde(default = "default_key_sound_file")]
    pub file: String,
    // 「音效文件夹」（sound_dir）已删（用户口径）：脚本参数的 `file`
    // 浏览按钮直接选文件并**记路径**（程序目录内记便携相对路径）。旧配置里的
    // `sound_dir` 键被静默忽略（本结构体未开 `deny_unknown_fields`）。
    /// ★ 每脚本参数表：`params[脚本id][参数key] = 值`（键与类型由脚本 `schema()`
    /// 声明，机制与拖尾 `hover_params` 完全一致：面板按 schema 动态生成选项，
    /// 换脚本换一套参数，各自分别记忆）。未出现的键用脚本默认值——所以面板
    /// "没动过的参数"不落盘。
    #[serde(default)]
    pub params: HashMap<String, HashMap<String, Value>>,
}

#[cfg(test)]
mod tests {

    /// 启动迁移不得删掉非当前布局的参数桶：
    /// `params` 承诺"每布局一桶、互不干涉"，切走再切回来设置还在。
    #[test]
    fn migrate_vk_layout_keeps_other_layout_params() {
        let mut cfg = Config::default();
        cfg.virtual_keyboard.layout = "ansi_104".to_string();
        cfg.virtual_keyboard.params.insert(
            "ansi_104".to_string(),
            [(
                "tokens.gap".to_string(),
                crate::core::config::ParamValue::Float(2.0),
            )]
            .into_iter()
            .collect(),
        );
        cfg.virtual_keyboard.params.insert(
            "ansi_60".to_string(),
            [(
                "tokens.gap".to_string(),
                crate::core::config::ParamValue::Float(9.0),
            )]
            .into_iter()
            .collect(),
        );
        cfg.migrate_vk_layout();
        assert!(cfg.virtual_keyboard.params.contains_key("ansi_104"));
        assert!(
            cfg.virtual_keyboard.params.contains_key("ansi_60"),
            "非当前布局的参数桶必须在迁移后保留"
        );
        cfg.migrate_vk_layout(); // 幂等：再跑一次也不丢
        assert!(cfg.virtual_keyboard.params.contains_key("ansi_60"));
    }

    /// ★ 改名迁移必须把旧桶的控件值**转移**到新桶，不能一删了之：
    /// `migrate_vk_layout` 把 layout `default`→`ansi_104_dark`，而下游 `migrate_style`
    /// 读的是 `params[layout]`（改名后的新 ID）。若这里只删旧桶，2.2 老用户改过的
    /// 配色就在迁移链中途丢失。
    #[test]
    fn migrate_vk_layout_rename_carries_params_to_new_id() {
        let mut cfg = Config::default();
        cfg.virtual_keyboard.layout = "default".to_string();
        cfg.virtual_keyboard.params.insert(
            "default".to_string(),
            [(
                "styles.input.fill".to_string(),
                ParamValue::Color("#FF0000FF".into()),
            )]
            .into_iter()
            .collect(),
        );
        cfg.migrate_vk_layout();
        assert_eq!(cfg.virtual_keyboard.layout, "ansi_104_dark");
        assert!(
            cfg.virtual_keyboard
                .params
                .get("ansi_104_dark")
                .and_then(|p| p.get("styles.input.fill"))
                .is_some(),
            "改名后配色必须落在新 ID 桶，供 migrate_style 读取"
        );
    }
    use super::*;

    /// ★ ParamValue 反序列化按内容分派：`Str` 必须可达。
    ///
    /// 原实现是 `#[serde(untagged)]`，`Color(String)` 排在 `Str` 前吃掉一切字符串，
    /// 皮肤图选择重启读回变 `Color` → `accepts()` 丢弃 → 用户选择被静默回退
    /// （`panel_converges_on_shipped_config` 首个撞上）。
    #[test]
    fn param_value_deserializes_str_color_float_bool_by_content() {
        let v: ParamValue = serde_json::from_str("\"无（矢量绘制）\"").expect("自由文本");
        assert!(
            matches!(v, ParamValue::Str(_)),
            "非色值字符串必须落 Str，得到 {v:?}"
        );
        let v: ParamValue = serde_json::from_str("\"#1F6FEB\"").expect("色值");
        assert!(
            matches!(v, ParamValue::Color(_)),
            "可解析色值必须落 Color，得到 {v:?}"
        );
        let v: ParamValue = serde_json::from_str("14.0").expect("数字");
        assert!(matches!(v, ParamValue::Float(_)));
        let v: ParamValue = serde_json::from_str("true").expect("布尔");
        assert!(matches!(v, ParamValue::Bool(_)));
        // 往返：Str 落盘再读回仍是 Str（untagged 时代这里变 Color）。
        let text = serde_json::to_string(&ParamValue::Str("无（矢量绘制）".into())).unwrap();
        let back: ParamValue = serde_json::from_str(&text).unwrap();
        assert_eq!(back, ParamValue::Str("无（矢量绘制）".into()));
        // ★ 无 `#` 前缀的裸十六进制串（6/8 位）不许改判 Color——
        // 生产色值一律带 #（`ui::model::color_hex`），文件名/纯数字串 round-trip
        // 必须保持 Str，否则"皮肤名恰好长得像色值"会在重启后类型漂移。
        for raw in ["\"abcdef12\"", "\"123456\"", "\"deadbe\""] {
            let v: ParamValue = serde_json::from_str(raw).expect("自由文本");
            assert!(
                matches!(v, ParamValue::Str(_)),
                "{raw} 不该被误判为 Color，得到 {v:?}"
            );
        }
    }

    /// ★ 回归（F07）：ParamValue 遇到 null / 数组 / 对象也必须解出一个值，
    /// 不能让整份 Config 反序列化失败（persist.rs 会备份原文件后写回出厂默认，
    /// 用户全部设置一起归零）。与上面 de_live_bg 的"认不出回默认"同款纪律。
    #[test]
    fn param_value_never_fails_on_null_seq_or_map() {
        for raw in ["null", "[1,2,3]", r#"{"a":1}"#, "[]", "{}"] {
            let v: ParamValue = serde_json::from_str(raw)
                .unwrap_or_else(|e| panic!("{raw} 不该让 ParamValue 反序列化失败: {e}"));
            assert!(
                matches!(v, ParamValue::Str(_)),
                "{raw} 应回落 Str，得到 {v:?}"
            );
        }
        // 真正的整份 Config 里放一个 null 参数值，也必须能读出来。
        let src = r#"{"virtual_keyboard":{"params":{"default":{"foo":null}}}}"#;
        let _: crate::core::config::Config = serde_json::from_str(src)
            .unwrap_or_else(|e| panic!("单个 null 参数值不该让整份 Config 失败: {e}"));
    }

    /// ★ 回归（F05）：码率字段出现负数/小数/null 等非常规值时，只回落该字段到
    /// 出厂自动档，不能让整份 Config 解析失败。正常整数下标 / kbps / 字符串行为不变。
    #[test]
    fn de_bitrate_tolerates_non_u64_values() {
        // 正常路径不变：整数下标（0/1/2 → 旧档位 4000/8000/14000）/ 大整数 kbps / 字符串取值。
        for (raw, want) in [
            (r#"{"bitrate":0}"#, "4000"),
            (r#"{"bitrate":2}"#, "14000"),
            (r#"{"bitrate":8000}"#, "8000"),
            (r#"{"bitrate":"auto"}"#, "auto"),
        ] {
            let r: crate::core::config::RecordSettings =
                serde_json::from_str(raw).unwrap_or_else(|e| panic!("{raw} 正常值不该失败: {e}"));
            assert_eq!(r.bitrate, want, "{raw}");
        }
        // 异常路径：负数 / 小数 / null / 数组 / 对象一律回落出厂自动档，且不报错。
        let auto = crate::core::config::defaults::DEFAULT_BITRATE;
        for raw in [
            r#"{"bitrate":-1}"#,
            r#"{"bitrate":8000.5}"#,
            r#"{"bitrate":null}"#,
            r#"{"bitrate":[1,2]}"#,
            r#"{"bitrate":{"a":1}}"#,
        ] {
            let r: crate::core::config::RecordSettings =
                serde_json::from_str(raw).unwrap_or_else(|e| panic!("{raw} 异常值不该失败: {e}"));
            assert_eq!(r.bitrate, auto, "{raw} 应回落自动档");
        }
    }

    /// ★ 8 位颜色串的口径迁移：`#AARRGGBB` → `#RRGGBBAA`。
    ///
    /// 全项目统一成"alpha 在末尾"（与 windui 取色器、Lua 脚本、
    /// `[R,G,B,A]` 数组一致）。旧串不迁的话颜色会静默变错，所以迁移本身要有锁。
    #[test]
    fn color_hex_rotation_moves_alpha_to_the_end() {
        // AARRGGBB 的"红 + alpha 0x40" → RRGGBBAA
        assert_eq!(
            Config::rotate_color_hex("#40FF0000"),
            Some("#FF000040".into())
        );
        // 不透明黑
        assert_eq!(
            Config::rotate_color_hex("#FF000000"),
            Some("#000000FF".into())
        );
        // 6 位不变（两种口径等价）
        assert_eq!(Config::rotate_color_hex("#FF0000"), None);
        // 非颜色串（下拉里 `color_mode` 之类）不动
        assert_eq!(Config::rotate_color_hex("rainbow"), None);
        // 长度不合法
        assert_eq!(Config::rotate_color_hex("#FF00000"), None);
    }

    /// ★ 迁移是**一次性**的：跑第二遍必须什么都不动（否则颜色越改越错）。
    ///
    /// 幂等靠文件里的 `color_hex_v2` 标记；这条锁住的是"标记生效"这件事。
    #[test]
    fn color_hex_migration_is_one_time() {
        let mut v: Value = serde_json::json!({
            "trail": { "cursor_color": "#80FF0000" },
            "drawing": { "pens": [
                { "color": "#FF000000" },
                // 脚本参数里的颜色同样要迁（键名由脚本声明，靠"含 color"判定）
                { "color": "#FF00FF00" }
            ]},
            "trail_params": { "script_params": { "color": "#40FF0000", "size": 12 } },
            // 非颜色键（数组/普通串）绝不能被动
            "key_display": { "bg_color": [0, 0, 0, 64] },
            "color_mode": "rainbow"
        });
        let mut n = 0;
        Config::migrate_color_hex_in_value(&mut v, &mut n);
        assert_eq!(n, 4, "四处 8 位颜色应被轮转（含脚本参数里那一个）");
        assert_eq!(v["trail"]["cursor_color"], "#FF000080");
        assert_eq!(v["drawing"]["pens"][0]["color"], "#000000FF");
        assert_eq!(v["drawing"]["pens"][1]["color"], "#00FF00FF");
        assert_eq!(v["trail_params"]["script_params"]["color"], "#FF000040");
        // 副作用检查：数组与非颜色键原样
        assert_eq!(
            v["key_display"]["bg_color"],
            serde_json::json!([0, 0, 0, 64])
        );
        assert_eq!(v["color_mode"], "rainbow");
        assert_eq!(v["trail_params"]["script_params"]["size"], 12);

        // 第二遍：标记已置位 → 上层不会再调；即便调了，新口径串不该被认成旧串再轮转。
        // （这里钉的是"未置标记时会再转一次"，所以标记是**必须**的，不能省。）
        let mut n2 = 0;
        Config::migrate_color_hex_in_value(&mut v, &mut n2);
        assert_eq!(
            n2, 4,
            "没有标记保护时确实会再转一次 —— 故 color_hex_v2 不可省"
        );
    }

    /// 计时器出厂定档（用户口径）：正/倒计时同默认 ——
    /// **顶部居中 + 双偏移 0 + 时长 300 秒 + 字号 48**，快捷键**留空**。
    ///
    /// 与 `note_factory_defaults_match_the_shipped_look` 同一手法：钉**成品**而不是
    /// 逐个字段比对，以后再调默认一眼就知道还要动哪儿（含 `build/config.json` 的
    /// `timer` 段——里面留旧值会把新默认整个挡住）。
    #[test]
    fn timer_factory_defaults_are_top_centered_48pt_300s() {
        let d = TimerSettings::default();
        // 顶部居中 = 下标 1（`timer_center` 的 match 里 1 即 `top`）；0 是中央。
        assert_eq!(d.anchor, 1, "默认位置 = 顶部居中");
        assert_eq!(d.offset_x, 0, "水平偏移出厂不动");
        assert_eq!(d.offset_y, 0, "垂直偏移出厂不动");
        assert_eq!(d.duration_sec, 300, "倒计时时长出厂 = 300 秒（= 05:00）");
        assert_eq!(d.font_pt, 48, "字号出厂 = 48pt");
        // 默认模式是正计时，正计时不消费时长；这里顺手钉死，免得有人把两者对调。
        assert_eq!(d.mode, "countup", "默认模式 = 正计时");
        assert!(d.hotkey.is_empty(), "快捷键出厂留空（= 停用）");
        // 默认值必须落在面板滑条量程内，否则"出厂就顶在量程边上"。
        assert!(
            (TIMER_FONT_MIN..=TIMER_FONT_MAX).contains(&d.font_pt),
            "字号越出滑条量程"
        );
        // `Default` 与 serde 默认必须同源：手删一行 config.json 后补出来的值也得一致。
        let json = serde_json::to_string(&TimerSettings::default()).unwrap();
        let back: TimerSettings = serde_json::from_str(&json).unwrap();
        assert_eq!(back, d, "Default 与 serde 默认不是同一个值");
    }

    #[test]
    fn clip_capacity_tiers_are_500_1000_2000_unlimited() {
        // ★ 用户定案：四档 = 500 / 1000 / 2000 / 不限（去掉最小的 200，
        // 末端改「不限」）。标签与真实值**必须同序**，否则下拉选到的是另一档。
        assert_eq!(CLIP_ENTRIES_LABELS, ["500", "1000", "2000", "不限"]);
        assert_eq!(CLIP_ENTRIES_VALUES, [500, 1000, 2000, usize::MAX]);
        assert_eq!(
            CLIP_ENTRIES_LABELS.len(),
            CLIP_ENTRIES_VALUES.len(),
            "标签与数值必须一一对应"
        );
        // 出厂档 = 「不限」（下标 3，用户定案）。
        assert_eq!(default_clip_max_entries(), CLIP_ENTRIES_VALUES[3]);
        assert_eq!(default_clip_max_entries(), usize::MAX);
        // 「不限」= usize::MAX：淘汰判据是 `len() > max`，恒不成立 → 一条都不淘汰。
        let unlimited = CLIP_ENTRIES_VALUES[3];
        assert_eq!(unlimited, usize::MAX);
        assert!(u64::MAX as usize <= unlimited, "任何条数都超不过「不限」");
    }

    #[test]
    fn note_factory_defaults_match_the_shipped_look() {
        // ★ 用户定档：淡青底 `#8AE6FF` + 黑字 `#000000` + 白编辑区
        // `#FFFFFF` + 总不透明度 80 + 字号 24。默认值散在五个 `default_note_*()`
        // 单源函数里，这里钉的是**成品**：以后换配色，一眼知道还得同步
        // `build/config.json` 的 `sticky_note` 段（里面留旧值会把新默认整个挡住）。
        let d = NoteSettings::default();
        assert_eq!(d.bg_color, [0x8A, 0xE6, 0xFF, 255], "背景颜色 = #8AE6FF");
        assert_eq!(d.text_color, [0x00, 0x00, 0x00, 255], "文字颜色 = #000000");
        assert_eq!(
            d.edit_color,
            [0xFF, 0xFF, 0xFF, 255],
            "编辑区颜色 = #FFFFFF"
        );
        assert_eq!(d.alpha, 80, "总不透明度 = 80");
        assert_eq!(d.font_size, 24.0, "字号 = 24");
        // 三色出厂全部不透明：半透明色再乘总不透明度，"这个滑条到底管哪一块"就变成试算。
        for (name, c) in [
            ("背景", d.bg_color),
            ("文字", d.text_color),
            ("编辑区", d.edit_color),
        ] {
            assert_eq!(c[3], 255, "{name}色的 alpha 出厂必须是 255");
        }
        // 总不透明度必须落在滑条量程内（面板滑条与标题栏 Ctrl+滚轮共用 NOTE_ALPHA_*）。
        assert!(
            (NOTE_ALPHA_MIN..=NOTE_ALPHA_MAX).contains(&d.alpha),
            "alpha 越出滑条量程"
        );
    }

    #[test]
    fn trail_module_active_tracks_each_feature_card() {
        // ★ 开关架构护栏：四张功能卡片任一开启 → 模块门必须打开；全关 → 关闭。
        let mut cfg = Config::default();
        assert!(!cfg.trail_module_active(), "出厂全关");

        cfg.trail.trail_enabled = true; // 拖尾效果卡
        assert!(cfg.trail_module_active());

        cfg = Config::default();
        cfg.trail.hover_enabled = true; // 悬浮标卡
        assert!(cfg.trail_module_active());

        cfg = Config::default();
        cfg.trail.ripple_enabled = true; // 出厂默认关闭，测试显式打开总开关
        cfg.trail.ripple_bindings.get_mut("right").unwrap().enabled = true; // 点击效果卡（仅右键）
        assert!(cfg.trail_module_active());

        // ★ 总开关（AND 闸）：总开关关着时，即使某键 enabled=true，
        // 模块门也不能被波纹/声音点亮（否则覆盖层被"永远叫不醒的功能"拖着不休眠）。
        cfg = Config::default();
        cfg.trail.ripple_enabled = false;
        cfg.trail.ripple_bindings.get_mut("right").unwrap().enabled = true;
        assert!(!cfg.trail_module_active(), "波纹总开关关 = 该键不点亮模块");

        cfg = Config::default();
        cfg.trail.sound_enabled = true; // 出厂默认关闭，测试显式打开总开关
        cfg.trail.sound_bindings.get_mut("x1").unwrap().enabled = true; // 按键声音卡（仅侧键1）
        assert!(cfg.trail_module_active());

        cfg = Config::default();
        cfg.trail.sound_enabled = false;
        cfg.trail.sound_bindings.get_mut("x1").unwrap().enabled = true;
        assert!(!cfg.trail_module_active(), "声音总开关关 = 该键不点亮模块");

        // 旧左右字段只参与迁移播种，不能绕过声音总开关长期点亮模块门。
        cfg = Config::default();
        cfg.trail.sound_enabled = false;
        cfg.trail.sound_left_enabled = true;
        cfg.trail.sound_right_enabled = true;
        cfg.trail.sound_bindings.clear();
        assert!(
            !cfg.trail_module_active(),
            "旧字段为 true 但总开关已关时，覆盖层不得被无效功能拖住"
        );
        cfg.trail.sound_enabled = true;
        assert!(
            cfg.trail_module_active(),
            "迁移尚未生成新表时，总开关开 + 旧字段开仍应工作"
        );
    }

    #[test]
    fn composite_scripts_light_up_module_gate() {
        // ★ 复合脚本宿主住在 TrailModule 里：运行列表非空必须点亮
        // 模块门，否则覆盖层 park + 桥接线程丢鼠标事件（"勾了没反应"的根因）。
        let mut cfg = Config::default();
        assert!(!cfg.trail_module_active(), "出厂无复合脚本在跑");
        cfg.lua_ext.composite_active = vec!["scripts/composite_demo".to_string()];
        assert!(cfg.trail_module_active());
        cfg.lua_ext.composite_active.clear();
        assert!(!cfg.trail_module_active(), "清空列表 = 门关上");
    }

    #[test]
    fn sound_bindings_default_to_five_keys_all_off() {
        let cfg = Config::default();
        for key in ["left", "right", "middle", "x1", "x2"] {
            let b = cfg
                .trail
                .sound_bindings
                .get(key)
                .unwrap_or_else(|| panic!("缺 {key}"));
            assert!(!b.enabled, "{key} 应默认关闭");
            assert_eq!(b.volume, 100, "{key} 的音量默认应与旧全局音量一致（100）");
        }
        // 五键都预置一个能听的声音（见 `seeded_sound_bindings`：留空串会被面板首帧改写）。
        for key in ["left", "right", "middle", "x1", "x2"] {
            assert_eq!(
                cfg.trail.sound_bindings[key].file, "mouseclick1",
                "{key} 的声音不该是空串"
            );
        }
    }

    /// 出厂默认必须是「面板解析后的样子」——否则第一次 `apply_to` 就会伪落盘。
    ///
    /// 这是实测踩过的坑：`script` 留空串（靠 `style` 兜底）时，`ui::model` 解析出
    /// `"ring"` 再写回 `script`，于是**没动任何控件**却报告"配置有改动"，
    /// 连带 `model_no_spurious_change` / `hover_param_edit_writes_only_changed_keys`
    /// 等 roundtrip 断言全红。声音侧同理：`file` 空串会被解析成目录里第一个 wav。
    #[test]
    fn seeded_bindings_are_already_resolved() {
        let cfg = Config::default();
        for (k, b) in &cfg.trail.ripple_bindings {
            assert!(
                !b.script.is_empty(),
                "{k} 的 script 是空串：面板首帧会把它改写成解析值（伪落盘）"
            );
            // 出厂 script=disc、style 仍是旧内置兜底 id "ring"（仅 Rust Ripple
            // 兜底外观用），两者有意不再相等——此断言随目录收敛退役。
            assert!(
                b.script == b.style || b.script == "disc",
                "{k} 的 script 应是出厂解析值 disc"
            );
        }
        for (k, s) in &cfg.trail.sound_bindings {
            assert!(
                !s.file.is_empty(),
                "{k} 的 file 是空串：面板首帧会把它改写成目录里第一个 wav（伪落盘）"
            );
        }
    }

    /// ★ 波纹脚本参数一次性重置：毒值（历史播种的 #FFFF00 系）清一次，
    /// 之后用户调参照常持久化（幂等靠标记）。
    #[test]
    fn ripple_params_reset_is_one_time() {
        let mut cfg = Config::default();
        let left = cfg
            .trail
            .ripple_bindings
            .entry("left".to_string())
            .or_default();
        left.script_params
            .insert("color".to_string(), serde_json::json!("#F1F10AFF"));

        let reset_first = cfg.reset_ripple_script_params();
        assert!(reset_first, "首次执行应置位标记并返回 true（需落盘）");
        assert!(cfg.trail.ripple_params_reset, "首次执行应置位标记");
        assert!(
            cfg.trail.ripple_bindings["left"].script_params.is_empty(),
            "毒值应被清空"
        );

        // 幂等：置位后再调，用户新调参不动，且返回 false（无需落盘——这是 F06 的关键：
        // 首次的 true 必须让 load() 触发 save 把标记写盘，否则每次启动都重跑重置）。
        cfg.trail
            .ripple_bindings
            .get_mut("left")
            .unwrap()
            .script_params
            .insert("color".to_string(), serde_json::json!("#0000FF"));
        let reset_second = cfg.reset_ripple_script_params();
        assert!(!reset_second, "标记已置位时再调应返回 false（不必落盘）");
        assert_eq!(
            cfg.trail.ripple_bindings["left"]
                .script_params
                .get("color")
                .and_then(|v| v.as_str()),
            Some("#0000FF"),
            "标记置位后不得再清"
        );
    }

    /// ★ 直播捕获：出厂默认、三选一判定、底色回落、serde 与老键忽略。
    #[test]
    fn live_layer_defaults_and_flags() {
        let c = Config::default();
        // 出厂：画在桌面覆盖层上（与从前完全一致），不建窗、不监听。
        assert_eq!(c.live.mode, LiveMode::Desktop, "出厂 = 桌面");
        assert!(c.live.draws_on_desktop(), "出厂键盘照旧画在覆盖层上");
        // 出厂底色 = 黑（用户拍板：给颜色选择器、默认黑、剩下他自己选）。
        // ★ 实测代价记在字段注释里：黑会撞键帽的近黑像素，色键连键盘一起抠穿。
        assert_eq!(c.live.bg, [0, 0, 0, 255]);
        assert!(!c.live.window_active());
        // 浏览器源：端口 8765；它同样把键盘从桌面拿走（任一呈现面开着都算）。
        assert!(!c.live.browser_active());
        assert_eq!(c.live.browser_port, 8765);
        assert_eq!(c.live.browser_url(), "http://127.0.0.1:8765/");
        assert!(!c.live.any_surface());
        let web = LiveLayerSettings {
            mode: LiveMode::Browser,
            ..Default::default()
        };
        assert!(web.browser_active() && !web.window_active());
        assert!(!web.draws_on_desktop(), "浏览器源开着 = 键盘不在桌面上画");

        // ★ 只有表面三选一，不存在"两边都画"：开窗 = 键盘从覆盖层搬进窗里。
        // 这条互锁是用户口径「画面里只需要出现一次」的落地，写歪一次就看得见两份。
        let only_live = LiveLayerSettings {
            mode: LiveMode::Window,
            ..Default::default()
        };
        assert!(only_live.window_active());
        assert!(
            !only_live.draws_on_desktop(),
            "开着直播窗时覆盖层不该再画一遍键盘"
        );
        assert_ne!(
            only_live.window_active(),
            only_live.draws_on_desktop(),
            "两个表面必须严格互斥：恰好一边画"
        );
        // 下标映射（面板分段控件 ↔ 配置）必须一一对应，越界回桌面。
        for (i, m) in LiveMode::ALL.iter().enumerate() {
            assert_eq!(m.index(), i, "index 必须与 ALL 同序");
            assert_eq!(LiveMode::from_index(i), *m);
        }
        assert_eq!(LiveMode::from_index(99), LiveMode::Desktop, "越界回桌面");
        // 底色兼容：老格式（更早版本存的 "blue"/"green"/"magenta" 字符串）与新格式
        // （数组）都要能读，且**整份配置不能因为这一个字段解不开而失败**——那会让用户
        // 所有设置一起丢，不是一个字段回默认值的小事。认不出的值回默认黑。
        for (src, want) in [
            (r#"{"bg":"blue"}"#, [0u8, 0, 100, 255]),
            (r#"{"bg":"green"}"#, [0, 255, 0, 255]),
            (r#"{"bg":"magenta"}"#, [255, 0, 255, 255]),
            (r#"{"bg":[255,128,0]}"#, [255, 128, 0, 255]),
            (r#"{"bg":[10,20,30,200]}"#, [10, 20, 30, 200]),
            (r#"{"bg":"chartreuse"}"#, [0, 0, 0, 255]),
            (r#"{"bg":12}"#, [0, 0, 0, 255]),
        ] {
            let parsed: LiveLayerSettings =
                serde_json::from_str(src).unwrap_or_else(|e| panic!("{src} 解不开: {e}"));
            assert_eq!(parsed.bg, want, "{src}");
        }

        // 模式值：三种写法都认，认不出的（含更早版本存的 "hidden"）回桌面而**不报错**。
        for (src, want) in [
            (r#"{"mode":"desktop"}"#, LiveMode::Desktop),
            (r#"{"mode":"window"}"#, LiveMode::Window),
            (r#"{"mode":"browser"}"#, LiveMode::Browser),
            (r#"{"mode":"hidden"}"#, LiveMode::Desktop),
            (r#"{"mode":7}"#, LiveMode::Desktop),
        ] {
            let parsed: LiveLayerSettings = serde_json::from_str(src).unwrap();
            assert_eq!(parsed.mode, want, "{src}");
        }

        // 位置：默认 [-1,-1] = 没拖过（按键盘包围盒摆）；老配置里缺这个键也必须解得出默认，
        // 不能整份读失败（丢的不是一个字段，是用户所有设置）。
        assert_eq!(c.live.pos, [-1, -1]);
        let no_pos: LiveLayerSettings = serde_json::from_str(r#"{"mode":"window"}"#).unwrap();
        assert_eq!(no_pos.pos, [-1, -1], "老配置缺 pos 键要回默认");
        let dragged: LiveLayerSettings =
            serde_json::from_str(r#"{"mode":"window","pos":[640,180]}"#).unwrap();
        assert_eq!(dragged.pos, [640, 180]);

        // serde 往返（含非默认值）。
        let s = serde_json::to_string(&only_live).unwrap();
        let back: LiveLayerSettings = serde_json::from_str(&s).unwrap();
        assert_eq!(back, only_live);

        // 已拆掉的历史键（三选路由、摆放模式与底色下拉）只能被静默忽略，
        // 不许在新旧之间偷偷改语义——老配置不该让键盘突然消失或多出一扇窗。
        let legacy = r#"{"route_virtual_keyboard":"live","bg_color":"black","offset_x":200}"#;
        let parsed: LiveLayerSettings = serde_json::from_str(legacy).unwrap();
        assert_eq!(parsed, LiveLayerSettings::default(), "老键一律忽略");
    }

    /// ★ 旧键迁移：旧的 `live.enabled` / `live.browser` 两个布尔 → `live.mode`。
    /// 幂等（有 `mode` 就不再动）、旧键删干净、两个都开时按浏览器源收口。
    #[test]
    fn live_mode_migrates_from_booleans() {
        let mut v: Value = serde_json::json!({"live": {"enabled": false, "browser": true}});
        assert!(Config::migrate_live_mode(&mut v), "该迁");
        let live = v.get("live").unwrap();
        assert_eq!(live["mode"], "browser");
        assert!(live.get("enabled").is_none() && live.get("browser").is_none());

        let mut v: Value = serde_json::json!({"live": {"enabled": true, "browser": false}});
        assert!(Config::migrate_live_mode(&mut v));
        assert_eq!(v["live"]["mode"], "window");

        let mut v: Value = serde_json::json!({"live": {"enabled": false, "browser": false}});
        assert!(Config::migrate_live_mode(&mut v), "没开任何表面也要落 mode");
        assert_eq!(v["live"]["mode"], "desktop");

        let mut v: Value = serde_json::json!({"live": {"enabled": true, "browser": true}});
        assert!(Config::migrate_live_mode(&mut v));
        assert_eq!(v["live"]["mode"], "browser", "两个都开时按更隐形的浏览器源");

        // 幂等：已有 mode 时不再改，也不重新插入旧键。
        let mut v: Value = serde_json::json!({"live": {"mode": "window", "enabled": true}});
        assert!(!Config::migrate_live_mode(&mut v), "有 mode 就不动");

        // 没有 live 段（全新/极老配置）不报错。
        let mut v: Value = serde_json::json!({});
        assert!(!Config::migrate_live_mode(&mut v));
    }

    /// ★ 命名空间迁移：老配置的 `desk_pet` 与两张展开卡 id 必须一起搬，
    /// 否则用户升级后折叠现场丢失、皮肤选择也"凭空归零"。幂等 + 不覆盖新键。
    #[test]
    fn keyboard_pet_namespace_migrates_from_desk_pet() {
        let mut v: Value = serde_json::json!({
            "desk_pet": { "enabled": true, "skin": "default" },
            "ui": { "expanded": { "desk_pet": true, "desk_pet.parts": false, "trail": true } }
        });
        assert!(Config::migrate_keyboard_pet_namespace(&mut v));
        assert!(v.get("desk_pet").is_none());
        assert_eq!(v["keyboard_pet"]["skin"], "default");

        // 五类随包资产旧 id（含空串）统一迁到 default；用户自建方案名不动。
        let mut old: Value = serde_json::json!({
            "keyboard_pet": {
                "skin": "tee-default",
                "behavior": "calm",
                "weapon_sheet": "ddnet",
                "emote_sheet": "",
                "particle_sheet": "my_custom_particles"
            }
        });
        assert!(Config::migrate_keyboard_pet_namespace(&mut old));
        let pet = &old["keyboard_pet"];
        assert_eq!(pet["skin"], "default");
        assert_eq!(pet["behavior"], "default");
        assert_eq!(pet["weapon_sheet"], "default");
        assert_eq!(pet["emote_sheet"], "default");
        assert_eq!(pet["particle_sheet"], "my_custom_particles", "用户自建方案不能被动");

        let expanded = &v["ui"]["expanded"];
        assert_eq!(expanded["keyboard_pet"], true);
        assert_eq!(expanded["keyboard_pet.parts"], false);
        assert_eq!(expanded["trail"], true, "无关的展开态不能被顺手改掉");

        // 幂等：第二遍什么都不动。
        assert!(!Config::migrate_keyboard_pet_namespace(&mut v));

        // 新旧键并存时以新键为准，旧键删掉。
        let mut v: Value = serde_json::json!({
            "desk_pet": { "skin": "old" },
            "keyboard_pet": { "skin": "new" }
        });
        assert!(Config::migrate_keyboard_pet_namespace(&mut v));
        assert_eq!(v["keyboard_pet"]["skin"], "new");
        assert!(v.get("desk_pet").is_none());
    }

    /// ★ 卡片 id 的命名规则：子卡必须叫 `<父卡>.<BUTTON_KEYS 里的键>`。
    /// 面板是用 `format!("ripple.{key}")` 拼 id 去取展开信号的，两边一旦写歪，
    /// 展开态就会静默读不到/写不进（不报错，只是永远还原不了现场）。
    #[test]
    fn card_ids_follow_the_naming_rule() {
        let ids: Vec<&str> = CARD_IDS.to_vec();
        // ★ 波纹回到父卡+五键子卡——`ripple.<键>` 5 个 id 必须**在**；
        // 声音卡保持平铺，`sound.<键>` 仍锁"不得回潮"。子卡回来而 id 没跟上
        // （或反之）都会在这里红。
        for k in BUTTON_KEYS {
            let want = format!("ripple.{k}");
            assert!(
                ids.contains(&want.as_str()),
                "波纹子卡 {want} 必须在 CARD_IDS（面板按 ripple.<键> 拼展开信号）"
            );
            let gone = format!("sound.{k}");
            assert!(
                !ids.contains(&gone.as_str()),
                "{gone} 随声音单卡化退役，不得回潮"
            );
        }
        for id in ["trail", "hover", "ripple", "sound"] {
            assert!(ids.contains(&id), "CARD_IDS 缺少 {id}");
        }
        // 无重复：重复会让两条卡片共用同一个键，展开态互相覆盖。
        let mut sorted = ids.clone();
        sorted.sort_unstable();
        let n = sorted.len();
        sorted.dedup();
        assert_eq!(sorted.len(), n, "CARD_IDS 有重复项");
    }

    /// ★ 鼠标特效页的两张父卡（「点击效果」「按键声音」）自起**可以折叠**
    /// （用户口径：只这两张要折叠，"其它的不需要，就单纯折叠"）。
    ///
    /// 折叠态要落盘，父卡就必须**自己占一个 id**：子卡叫 `ripple.left`，父卡叫 `ripple`
    /// —— 父卡缺 id 时面板 `m.expand("ripple")` 只能拿到兜底信号（一个共享的
    /// `signal(false)`），展开态读不到也写不进，表现为"折了下次开面板又是展开的"，
    /// 而且**不报任何错**。这条把 id 与出厂展开态一起钉住。
    ///
    /// 出厂仍是**展开**：与改之前"恒展开"的观感一致，用户手动折起来才写进 `ui.expanded`。
    #[test]
    fn mouse_page_parents_are_foldable_and_default_collapsed() {
        for id in ["ripple", "sound"] {
            assert!(CARD_IDS.contains(&id), "CARD_IDS 缺少父卡 {id}");
            assert!(
                !default_card_expanded(id),
                "{id} 父卡出厂应折叠（全部卡片默认收起）"
            );
        }
        // ★ 波纹五键子卡回归（子卡标题栏 = 键名 +「关闭/效果」下拉）。
        // id 必须在（折叠态要落盘），出厂**收起**——五键全展开是一堵参数墙，
        // 与声音卡平铺行形成对照：那里没有子卡，因为每键只有一行下拉。
        for k in BUTTON_KEYS {
            let id = format!("ripple.{k}");
            assert!(CARD_IDS.contains(&id.as_str()), "CARD_IDS 缺少子卡 {id}");
            assert!(!default_card_expanded(&id), "波纹子卡 {id} 出厂应收起");
        }
    }

    /// 键盘页结构（一）：**「击键回显」父卡 + 三张子卡「位置 / 显示 / 颜色」**。
    ///
    /// 父卡标题行只放开关（本功能没有"方案"那种功能级选择器），**方位下拉搬进了「位置」
    /// 子卡** —— 于是它与「虚拟键盘」的「位置」子卡严格同形（方位下拉 + 四向偏移），
    /// 学一次用两处。这条钉住的是重构前的旧结构：4 张**平卡**
    /// （位置设置 / 外观设置 / 颜色设置 / 显示内容）与一棵子树并存，缩进无从对齐。别再拆回去。
    ///
    /// 「显示」由旧「外观设置」+「显示内容」合并（后者只有一个下拉，单独成卡不值）；
    /// 旧名「外观设置」名不副实 —— 它装着淡出延迟 / 合并间隔（时间）与字号（尺寸）。
    #[test]
    fn key_display_cards_are_one_parent_plus_three() {
        for id in [
            "key_display",
            "key_display.pos",
            "key_display.display",
            "key_display.color",
        ] {
            assert!(CARD_IDS.contains(&id), "CARD_IDS 缺少 {id}");
        }
        for id in ["key_display.look", "key_display.content"] {
            assert!(!CARD_IDS.contains(&id), "{id} 已废弃，不该再出现");
        }
        assert!(
            !default_card_expanded("key_display"),
            "「击键回显」父卡出厂折叠（全部卡片默认收起）"
        );
        assert!(
            !default_card_expanded("key_display.pos"),
            "「位置」子卡出厂同样折叠"
        );
    }

    /// 桌布缺省 = 完全透明（2026-12-22 用户口径）：不画桌布，也不再塞一个出厂色。
    #[test]
    fn default_config_has_transparent_deskmat() {
        let cfg = Config::default();
        assert_eq!(cfg.keyboard_pet.deskmat_fill, "", "缺省桌布色应为空串（= 不画）");
        assert!(!cfg.keyboard_pet.deskmat_enabled, "缺省桌布开关应为关闭");
    }

    /// ★ 用户显式选过的旧出厂色 `#20242C70` 在 load 的 JSON 迁移后必须原样保留：
    /// 重启不许把一个用户自己挑的颜色悄悄改成 `#20242CB0`。
    #[test]
    fn explicit_legacy_deskmat_color_is_not_rewritten_on_load() {
        let mut v =
            serde_json::json!({"keyboard_pet": {"deskmat_fill": KEYBOARD_PET_DESKMAT_FILL_LEGACY}});
        // 直接跑 load 用的整条迁移链（纯 JSON 层，不读磁盘、不依赖 HOME）：
        // 手工重放单个迁移会漏掉后来加回链里的迁移（migrate_deskmat_alpha 就是这样回潮的）。
        Config::migrate_json(&mut v);
        let cfg: Config = serde_json::from_value(v).expect("迁移后的 JSON 应能读成 Config");
        assert_eq!(
            cfg.keyboard_pet.deskmat_fill, KEYBOARD_PET_DESKMAT_FILL_LEGACY,
            "用户显式配置的桌布色不得被 load 迁移改写"
        );
    }

    /// 键盘页结构：合并后的**统一「键盘」父卡**——共享工具 / 键盘风格 / 直播捕获，
    /// 下挂虚拟键盘与键盘桌宠两个独立壳（各有开关，可同时开）；桌宠专属卡片留在
    /// 桌宠壳内。旧的「虚拟键盘」「键盘桌宠」两张并列父卡及其旧 id 已退役。
    #[test]
    fn migrate_unified_keyboard_moves_pet_board_when_pet_enabled() {
        let mut v = serde_json::json!({
            "keyboard_pet": {
                "enabled": true,
                "layout": "game",
                "view_rot_x": 12.0,
                "view_rot_y": -8.0,
                "view_rot_z": 3.0,
                "margin": 120
            },
            "virtual_keyboard": {
                "layout": "ansi_104",
                "view_rot_x": 0.0,
                "view_rot_y": 0.0,
                "view_rot_z": 0.0
            }
        });
        assert!(Config::migrate_unified_keyboard(&mut v));
        assert_eq!(v["virtual_keyboard"]["layout"], "game");
        assert_eq!(v["virtual_keyboard"]["view_rot_x"], 12.0);
        assert_eq!(v["virtual_keyboard"]["view_rot_y"], -8.0);
        assert_eq!(v["virtual_keyboard"]["view_rot_z"], 3.0);
        assert_eq!(
            v["virtual_keyboard"]["legacy_margin_px"], 120,
            "旧桌宠 margin 必须落到独立字段，绘制端才能按屏幕边消费"
        );
        assert!(!Config::migrate_unified_keyboard(&mut v), "幂等：再迁一次无改动");
        // 桌宠未启用时不动统一键盘配置。
        let mut off = serde_json::json!({
            "keyboard_pet": { "enabled": false, "layout": "game" },
            "virtual_keyboard": { "layout": "ansi_104" }
        });
        assert!(!Config::migrate_unified_keyboard(&mut off));
        assert_eq!(off["virtual_keyboard"]["layout"], "ansi_104");
    }

    /// `plate_*` 是旧版桌宠从未落过盘的键名：迁移表不许把它们搬进统一键盘。
    /// 搬了就是凭空给 `virtual_keyboard` 写 opacity/highlight/press_sink/scale，
    /// 覆盖用户真正设置过的值。
    #[test]
    fn migrate_unified_keyboard_ignores_never_existing_plate_keys() {
        let mut v = serde_json::json!({
            "keyboard_pet": {
                "enabled": true,
                "plate_opacity": 0.5,
                "plate_highlight": true,
                "plate_press_sink": 2.0,
                "plate_scale": 1.5
            },
            "virtual_keyboard": { "opacity": 0.9, "scale": 1.1 }
        });
        assert!(
            !Config::migrate_unified_keyboard(&mut v),
            "只含从未存在的 plate_* 键时应无改动"
        );
        assert_eq!(v["virtual_keyboard"]["opacity"], 0.9);
        assert_eq!(v["virtual_keyboard"]["scale"], 1.1);
        assert!(v["virtual_keyboard"].get("highlight").is_none());
        assert!(v["virtual_keyboard"].get("press_sink").is_none());
    }

    /// ★ P1-1：2.4.0 里**只启用虚拟键盘**时，`layout:"game"` 是「大鼠标」；现在
    /// `game` 是「小鼠标」，旧值必须改写成 `game_large`，布局参数桶整桶跟随。
    /// 旧实现只在桌宠启用时迁字段，这条路径完全没动，参数还会按新 `game` 解释。
    #[test]
    fn migrate_unified_keyboard_vk_only_game_becomes_game_large() {
        let mut v = serde_json::json!({
            "keyboard_pet": { "enabled": false },
            "virtual_keyboard": {
                "layout": "game",
                "params": {
                    "game": { "defaults.keySize": 44 },
                    "ansi_104": { "defaults.keySize": 20 }
                }
            }
        });
        assert!(Config::migrate_unified_keyboard(&mut v));
        assert_eq!(v["virtual_keyboard"]["layout"], "game_large");
        assert_eq!(
            v["virtual_keyboard"]["params"]["game_large"]["defaults.keySize"], 44,
            "旧 game 参数桶必须整桶迁到 game_large"
        );
        assert!(
            v["virtual_keyboard"]["params"].get("game").is_none(),
            "迁走后的旧桶不该留在 game 名下"
        );
        assert_eq!(
            v["virtual_keyboard"]["params"]["ansi_104"]["defaults.keySize"], 20,
            "其它布局的桶不许被顺手改掉"
        );
        // 幂等：再迁一次无改动（真实加载另由 unified_keyboard_v1 标记锁住）。
        assert!(!Config::migrate_unified_keyboard(&mut v), "第二次迁移必须无改动");
        assert_eq!(v["virtual_keyboard"]["layout"], "game_large");
    }

    /// P1-1 的反向守卫：桌宠启用时旧 `game` 本来就是小鼠标，必须仍是 `game`，
    /// 不能套用 VK-only 的 `game → game_large` 规则。
    #[test]
    fn migrate_unified_keyboard_pet_game_stays_small_mouse() {
        let mut v = serde_json::json!({
            "keyboard_pet": { "enabled": true, "layout": "game" },
            "virtual_keyboard": {
                "layout": "ansi_104",
                "params": { "game": { "defaults.keySize": 44 } }
            }
        });
        assert!(Config::migrate_unified_keyboard(&mut v));
        assert_eq!(
            v["virtual_keyboard"]["layout"], "game",
            "桌宠路径的 game 是小鼠标，不得改写成 game_large"
        );
        assert_eq!(
            v["virtual_keyboard"]["params"]["game"]["defaults.keySize"], 44,
            "桌宠路径不迁参数桶"
        );
    }

    /// P1-1：目标桶已存在时不许覆盖（用户在新 `game_large` 上调过的值优先），
    /// 旧桶也不许放回活跃 `game`——那正是小鼠标会读到的大鼠标参数。
    #[test]
    fn migrate_unified_keyboard_does_not_overwrite_existing_game_large_params() {
        let mut v = serde_json::json!({
            "virtual_keyboard": {
                "layout": "game",
                "params": {
                    "game": { "defaults.keySize": 44 },
                    "game_large": { "defaults.keySize": 55 }
                }
            }
        });
        assert!(Config::migrate_unified_keyboard(&mut v), "布局本身仍要迁移");
        assert_eq!(v["virtual_keyboard"]["layout"], "game_large");
        assert_eq!(
            v["virtual_keyboard"]["params"]["game_large"]["defaults.keySize"], 55,
            "已有 game_large 桶必须原样保留，不许被旧桶覆盖"
        );
        assert!(
            v["virtual_keyboard"]["params"].get("game").is_none(),
            "冲突时旧桶不得放回活跃 game（会被新小鼠标误用）"
        );
        assert_eq!(
            v["virtual_keyboard"]["params"]["game.legacy"]["defaults.keySize"], 44,
            "旧桶必须隔离保留，供用户手工取回"
        );
    }

    /// ★ 审查项 7：桌宠启用且旧 VK 也是 `game`（2.4.0 = 大鼠标）时，统一后活跃
    /// `game` 是桌宠的小鼠标；旧 VK 的 `params["game"]` 是大鼠标参数，必须迁到
    /// `game_large`，否则会被新小鼠标整桶误用。
    #[test]
    fn migrate_unified_keyboard_pet_game_moves_legacy_vk_params_to_game_large() {
        let mut v = serde_json::json!({
            "keyboard_pet": { "enabled": true, "layout": "game" },
            "virtual_keyboard": {
                "layout": "game",
                "params": {
                    "game": { "defaults.keySize": 44 },
                    "ansi_104": { "defaults.keySize": 20 }
                }
            }
        });
        assert!(Config::migrate_unified_keyboard(&mut v));
        assert_eq!(
            v["virtual_keyboard"]["layout"], "game",
            "新 active 是桌宠的小鼠标 game"
        );
        assert_eq!(
            v["virtual_keyboard"]["params"]["game_large"]["defaults.keySize"], 44,
            "2.4.0 的 VK game 桶是大鼠标参数，必须迁到 game_large"
        );
        assert!(
            v["virtual_keyboard"]["params"].get("game").is_none(),
            "旧大鼠标桶不得留在活跃 game 名下（会被小鼠标误用）"
        );
        assert_eq!(
            v["virtual_keyboard"]["params"]["ansi_104"]["defaults.keySize"], 20,
            "其它布局的桶不许被顺手改掉"
        );
        assert!(!Config::migrate_unified_keyboard(&mut v), "幂等：第二次无改动");
    }

    /// ★ 审查项 7：桌宠路径下若 `game_large` 已有（用户在新布局上调过），保留新桶，
    /// 旧大鼠标桶隔离为 `game.legacy`，绝不覆盖、也绝不放回活跃 `game`。
    #[test]
    fn migrate_unified_keyboard_pet_game_isolates_conflicting_legacy_params() {
        let mut v = serde_json::json!({
            "keyboard_pet": { "enabled": true, "layout": "game" },
            "virtual_keyboard": {
                "layout": "game",
                "params": {
                    "game": { "defaults.keySize": 44 },
                    "game_large": { "defaults.keySize": 55 }
                }
            }
        });
        assert!(Config::migrate_unified_keyboard(&mut v));
        assert_eq!(
            v["virtual_keyboard"]["layout"], "game",
            "新 active 仍是桌宠的小鼠标 game"
        );
        assert_eq!(
            v["virtual_keyboard"]["params"]["game_large"]["defaults.keySize"], 55,
            "已有 game_large 桶必须原样保留"
        );
        assert!(
            v["virtual_keyboard"]["params"].get("game").is_none(),
            "冲突时旧桶不得放回活跃 game"
        );
        assert_eq!(
            v["virtual_keyboard"]["params"]["game.legacy"]["defaults.keySize"], 44,
            "旧桶必须隔离保留"
        );
        assert!(!Config::migrate_unified_keyboard(&mut v), "幂等：第二次无改动");
    }

    /// H5：旧桌宠的角落位置在统一键盘迁移后必须保住。旧版只有桌宠可见
    /// （`virtual_keyboard.enabled=false`），定位读的是 `keyboard_pet.placement`；
    /// 新版只读 `virtual_keyboard.placement`，不搬就变成只写不读的遗留键。
    #[test]
    fn task4a2_h5_legacy_pet_placement_migrates_to_unified_keyboard() {
        let mut v = serde_json::json!({
            "keyboard_pet": { "enabled": true, "placement": "top_left", "margin": 120 },
            "virtual_keyboard": { "enabled": false }
        });
        assert!(Config::migrate_unified_keyboard(&mut v));
        assert_eq!(
            v["virtual_keyboard"]["placement"], "top_left",
            "旧桌宠角落必须写进统一键盘的 placement"
        );
    }

    /// ★ 新装配置必须带齐一次性迁移标记：缺 `unified_keyboard_v1` 时第二次启动会把
    /// 用户刚选的 `game`（小鼠标）当 2.4.0 的旧语义迁成 `game_large`；缺 v2 时
    /// 「只选桌宠类型、没开键盘」会被误抬成键盘开。
    #[test]
    fn fresh_default_marks_all_one_shot_migrations_done() {
        let cfg = Config::fresh_default();
        assert!(cfg.color_hex_v2, "颜色串标记");
        assert!(cfg.resolution_order_v2, "分辨率档顺序标记");
        assert!(cfg.unified_keyboard_v1, "统一键盘字段迁移标记");
        assert!(cfg.unified_keyboard_v2, "统一键盘类型迁移标记");
    }

    /// 新装 → 用户在面板选 `game` 小鼠标 → 保存 → 下一次启动重走 JSON 迁移链，
    /// 布局必须仍是 `game`。同一份 JSON 去掉 v1 标记就是老配置，迁移必须生效
    /// （反证：证明这条测试真的盯着迁移，而不是永远成立）。
    #[test]
    fn fresh_install_game_layout_survives_reload() {
        let mut v = serde_json::to_value(Config::fresh_default()).expect("出厂配置可序列化");
        v["virtual_keyboard"]["layout"] = serde_json::json!("game");
        Config::migrate_json(&mut v);
        let cfg: Config = serde_json::from_value(v.clone()).expect("迁移后仍是合法配置");
        assert_eq!(
            cfg.virtual_keyboard.layout, "game",
            "新装选的 game 不得被当旧口径迁走"
        );

        let mut legacy = serde_json::to_value(Config::default()).expect("默认配置可序列化");
        legacy["virtual_keyboard"]["layout"] = serde_json::json!("game");
        Config::migrate_json(&mut legacy);
        assert_eq!(
            legacy["virtual_keyboard"]["layout"], "game_large",
            "反证：无标记的老配置仍须迁移（2.4.0 的 game 是大鼠标）"
        );
    }

    /// 新装（v2 标记已在）里用户只启用桌宠类型：键盘总开关必须保持用户选择。
    #[test]
    fn fresh_install_v2_migration_does_not_raise_keyboard() {
        let mut fresh = Config::fresh_default();
        fresh.keyboard_pet.enabled = true;
        fresh.virtual_keyboard.enabled = false;
        assert!(!Config::migrate_unified_keyboard_v2(&mut fresh));
        assert!(!fresh.virtual_keyboard.enabled, "新装不得被误抬键盘总开关");

        // 老配置（无标记）仍按原口径抬开：旧版桌宠是独立开关。
        let mut legacy = Config::default();
        legacy.keyboard_pet.enabled = true;
        legacy.virtual_keyboard.enabled = false;
        assert!(Config::migrate_unified_keyboard_v2(&mut legacy));
        assert!(legacy.virtual_keyboard.enabled);
        assert!(legacy.unified_keyboard_v2);
    }

    #[test]
    fn keyboard_page_unified_parent_with_shared_and_shells() {
        for id in [
            "keyboard",
            "keyboard.tools",
            "keyboard.style",
            "keyboard.layout",
            "keyboard.place",
            "keyboard.view",
            "keyboard.live",
            "keyboard.tee",
            "keyboard_pet.parts",
            "keyboard_pet.appearance",
            "keyboard_pet.bubble",
        ] {
            assert!(CARD_IDS.contains(&id), "CARD_IDS 缺少 {id}");
        }
        for id in [
            "virtual_keyboard",
            "virtual_keyboard.basic",
            "virtual_keyboard.style",
            "virtual_keyboard.layout_studio",
            "virtual_keyboard.live",
            "keyboard_pet",
            "keyboard_pet.style",
            "keyboard_pet.live",
            "keyboard_pet.asset_download",
            "keyboard.virtual_keyboard",
            "keyboard.keyboard_pet",
            "keyboard_pet.plate",
            "keyboard_pet.position",
        ] {
            assert!(!CARD_IDS.contains(&id), "{id} 已废弃，不该再出现");
        }
        assert!(
            !default_card_expanded("keyboard"),
            "「键盘」父卡出厂折叠（全部卡片默认收起）"
        );
    }

    /// 设置页卡片的合并史：**「模块开关 + 脚本开关」合为「功能开关」、「快捷键 + 脚本快捷键」
    /// 合为「快捷键」**，各只留一个展开态 id；**「图层覆盖 / 工作文件夹 / 系统」
    /// 三张薄卡合为「高级」**，商店与更新共用的下载源下拉也归这张卡。
    ///
    /// 合并前这几组各占多张卡；现在每段只是卡**正文里的一个分组**（横线 + 段名），不再有
    /// 独立展开态 —— 这是合并的本意（一次展开看全），代价是脚本段不能单独折叠。
    /// 作废的 id 按"已废弃"登记（老配置里残留的键 serde 原样保留，不丢值也不报错）。
    /// ★ `global.store` 只是**换页**（搬家不换 id），所以它必须仍在表里。
    #[test]
    fn global_page_cards_are_merged() {
        for id in [
            "global.switches",
            "global.hotkey",
            "global.advanced",
            "global.store",
        ] {
            assert!(CARD_IDS.contains(&id), "CARD_IDS 缺少 {id}");
        }
        for id in [
            "global.script_switches",
            "global.script_hotkeys",
            "global.overlay",
            "global.temp",
            "global.system",
        ] {
            assert!(!CARD_IDS.contains(&id), "{id} 已废弃，不该再出现");
        }
        // 老配置带着作废键读进来不该炸（serde 原样保留）。
        let json = r##"{ "ui": { "expanded": { "global.script_switches": true } } }"##;
        let cfg: Config = serde_json::from_str(json).unwrap();
        assert!(!cfg.ui.expanded.is_empty(), "作废键应被原样保留");
    }

    /// 键盘页的卡片集合：击键回显三子卡 + 统一「键盘」父卡及其共享卡/两壳/桌宠子卡。
    #[test]
    fn keyboard_page_has_unified_parent_and_expected_subcards() {
        let mut page: Vec<&str> = CARD_IDS
            .iter()
            .copied()
            .filter(|id| {
                id.starts_with("key_display")
                    || id.starts_with("keyboard.")
                    || id.starts_with("keyboard_pet.")
                    || *id == "keyboard"
            })
            .collect();
        page.sort_unstable();
        assert_eq!(
            page,
            [
                "key_display",
                "key_display.color",
                "key_display.display",
                "key_display.pos",
                "keyboard",
                "keyboard.layout",
                "keyboard.live",
                "keyboard.place",
                "keyboard.style",
                "keyboard.tee",
                "keyboard.tools",
                "keyboard.view",
                "keyboard_pet.appearance",
                "keyboard_pet.bubble",
                "keyboard_pet.parts",
            ],
            "键盘页卡片集合变了：应为击键回显父卡+3子卡，以及统一键盘父卡+共享卡/两壳/桌宠子卡"
        );
        let kids = page.iter().filter(|id| id.starts_with("keyboard.")).count();
        assert_eq!(
            kids, 7,
            "「虚拟键盘」父卡应有 7 张子卡（工具/直播/布局外观/位置窗口/3D视角/风格/Tee桌宠）"
        );
    }

    /// 屏幕页抓取录制三卡的卡片结构：**3 张顶层卡（截图与贴图 / GIF录制 / 视频录制）**，
    /// 其中只有「屏幕录制」是父卡，下挂**三张子卡（快捷键 / 画面 / 声音）**。
    ///
    /// 为什么只有录屏拆子卡、GIF 不拆 —— 判据是**长度**（与键盘页虚拟键盘卡同一条理由）：
    /// 录屏参数面 13 项，平铺一张卡翻不到底，且三张子卡各自回答一个用户能自答的问题；
    /// GIF 只有 6 项，拆开每张子卡剩两行，反而要多点两次折叠。
    ///
    /// 用**集合相等**而不是"该在的在"：漏一张卡、多插一张卡都要被抓到（单看子串断言
    /// 抓不住）。同时钉住 `record.gif` 没被子卡化 —— GIF 与录屏共用采集管线，但**不是**
    /// 录屏的子卡：它是并列的第三个功能（产物格式不同、参数面独立）。
    #[test]
    fn screen_capture_cards_keep_three_tops_and_video_with_three_subcards() {
        let mut page: Vec<&str> = CARD_IDS
            .iter()
            .copied()
            .filter(|id| id.starts_with("record."))
            .collect();
        page.sort_unstable();
        assert_eq!(
            page,
            [
                "record.gif",
                "record.shot",
                "record.video",
                "record.video.audio",
                "record.video.hotkey",
                "record.video.image",
            ],
            "抓取录制三卡集合变了：应为 3 张顶层卡，「视频录制」下 3 张子卡（仅录音是卡内一行，不是卡——用户口径）"
        );
        // 三张顶层卡：`record.<name>` 且不再带 `.` 的（子卡是 `record.video.<x>`）。
        let tops = page
            .iter()
            .filter(|id| id["record.".len()..].find('.').is_none())
            .count();
        assert_eq!(
            tops, 3,
            "抓取录制三卡应有 3 张顶层卡（截图与贴图 / GIF录制 / 视频录制）"
        );
        for id in [
            "record.gif.size",
            "record.gif.hotkey",
            "record.shot.pin",
            "record.video.scheme",
        ] {
            assert!(
                !CARD_IDS.contains(&id),
                "{id} 已废弃/不该存在，别把 GIF 拆成子卡"
            );
        }
        assert!(
            !default_card_expanded("record.shot"),
            "截图与贴图卡出厂折叠（全部卡片默认收起）"
        );
    }

    /// 录屏的**分辨率档与帧率档**：档位表本身与"存下标"的换算要一致。
    ///
    /// 这两张表是"用户看到的档"与"实际传给编码器的值"之间唯一的翻译层：
    /// 配置里存的是**下标**，一旦表长与下标范围对不上（少写一个、写重一个），
    /// 用户选「720p」可能落到「原始」或越界回落 —— 而面板不会报错。
    #[test]
    fn record_tier_tables_are_consistent() {
        assert_eq!(
            RECORD_RESOLUTION_LABELS.len(),
            RECORD_RESOLUTION_LONG_EDGE.len()
        );
        assert_eq!(RECORD_FPS_LABELS.len(), RECORD_FPS_VALUES.len());
        assert_eq!(RECORD_BITRATE_LABELS.len(), RECORD_BITRATE_KBPS.len());
        assert_eq!(RECORD_HARDWARE_LABELS.len(), 2, "0=自动 1=关闭");
        assert_eq!(GIF_FPS_LABELS.len(), GIF_FPS_VALUES.len());
        assert_eq!(GIF_SIZE_LABELS.len(), GIF_SIZE_LONG_EDGE.len());
        assert_eq!(
            MIC_DENOISE_LABELS.len(),
            MIC_DENOISE_VALUES.len(),
            "降噪档名与内部值必须一一对应"
        );
        // 「原始」档必须是 0，且长边上限就是 0（不缩放）——面板靠这个下标做默认值。
        assert_eq!(RECORD_RESOLUTION_LABELS[0], "原始");
        assert_eq!(RECORD_RESOLUTION_LONG_EDGE[0], 0);
        // ★ 清晰度升序：1=720p、2=1080p、3=1440p、4=2160p。名字钉死，谁插档谁挂测试。
        assert_eq!(RECORD_RESOLUTION_LABELS[1], "720p");
        assert_eq!(RECORD_RESOLUTION_LABELS[2], "1080p");
        assert_eq!(RECORD_RESOLUTION_LABELS[3], "1440p");
        assert_eq!(RECORD_RESOLUTION_LABELS[4], "2160p");
        assert_eq!(RECORD_RESOLUTION_LONG_EDGE[1], 1280);
        assert_eq!(RECORD_RESOLUTION_LONG_EDGE[2], 1920);
        assert_eq!(RECORD_RESOLUTION_LONG_EDGE[3], 2560);
        assert_eq!(RECORD_RESOLUTION_LONG_EDGE[4], 3840);
        // 升序：长边严格递增且都为正（720p<1080p<1440p<2160p）。
        let edges = RECORD_RESOLUTION_LONG_EDGE;
        assert!(
            edges[1] < edges[2] && edges[2] < edges[3] && edges[3] < edges[4] && edges[1] > 0,
            "分辨率档长边应严格升序: {edges:?}"
        );
        // 帧率档不含 0（0 帧是无限循环/卡死，不是"最低帧率"）。
        assert!(RECORD_FPS_VALUES.iter().all(|&f| f > 0));
        assert!(GIF_FPS_VALUES.iter().all(|&f| f > 0));
        // ★ GIF 帧率上限 50：帧延时单位 10ms，50fps = 20ms，再高会落进
        // "浏览器把 <20ms 当 100ms 播"的坑（见 `core::gif_enc`）。
        assert!(
            GIF_FPS_VALUES.iter().all(|&f| f <= 50),
            "GIF 帧率不该超过 50: {GIF_FPS_VALUES:?}"
        );
    }

    /// ★ 出厂档的下标必须落在各自档位表范围内，且默认值不越界、不静默跳到最激进档。
    #[test]
    fn default_denoise_level_points_inside_the_table() {
        let cfg = Config::default();
        assert!(
            (cfg.record.resolution as usize) < RECORD_RESOLUTION_LABELS.len(),
            "出厂分辨率档下标越界"
        );
        assert!(
            (cfg.record.hardware as usize) < RECORD_HARDWARE_LABELS.len(),
            "出厂硬件加速档下标越界"
        );
        assert!(
            (cfg.gif.size as usize) < GIF_SIZE_LABELS.len(),
            "出厂 GIF 尺寸档下标越界"
        );
        assert!(
            RECORD_FPS_VALUES.contains(&cfg.record.fps),
            "出厂录屏帧率必须落在档位表内: {}",
            cfg.record.fps
        );
        assert!(
            GIF_FPS_VALUES.contains(&cfg.gif.fps),
            "出厂 GIF 帧率必须落在档位表内: {}",
            cfg.gif.fps
        );
    }

    #[test]
    fn migrate_denoise_collapses_legacy_modes() {
        // 旧「模式 + 强度」两档 → 新单一下拉。
        let mut off = Config::default();
        off.record.mic_denoise = "off".into();
        off.migrate_denoise();
        assert_eq!(off.record.mic_denoise, "off", "off 原样保留");

        // 遗留 spectral / rnnoise / gate 全部并入 medium（RNNoise 中等强度）。
        for legacy in ["spectral", "rnnoise", "gate"] {
            let mut c = Config::default();
            c.record.mic_denoise = legacy.into();
            c.migrate_denoise();
            assert_eq!(c.record.mic_denoise, "medium", "{legacy} 应规整为 medium");
        }

        // 手滑写错 / 未知值 → 安全回落 off。
        let mut bad = Config::default();
        bad.record.mic_denoise = "garbage".into();
        bad.migrate_denoise();
        assert_eq!(bad.record.mic_denoise, "off", "未知取值回落 off");
    }

    /// ★ 录屏分辨率档顺序从「原始/1080p/720p/...」调整为「原始/720p/1080p/...」后，
    /// 老配置的下标必须重映射（只换中间两档），且越界值被夹回范围内。
    #[test]
    fn migrate_resolution_order_remaps_old_indices() {
        // 旧 `1`=1080p → 新 `2`（仍是 1080p）；旧 `2`=720p → 新 `1`（仍是 720p）。
        for (old, want) in [(0u32, 0u32), (1, 2), (2, 1), (3, 3), (4, 4)] {
            let mut c = Config::default();
            c.record.resolution = old;
            c.migrate_resolution_order();
            assert_eq!(
                c.record.resolution, want,
                "旧下标 {old} 应映射到新下标 {want}"
            );
        }
        // 越界下标夹回 < 档位数（5）。
        let mut oob = Config::default();
        oob.record.resolution = 99;
        oob.migrate_resolution_order();
        assert_eq!(
            oob.record.resolution,
            (RECORD_RESOLUTION_LABELS.len() - 1) as u32,
            "越界下标应夹到最高档"
        );
    }

    /// ★ 用户口径：截图与贴图的三把快捷键出厂**全留空**（空 = 停用）。
    ///
    /// 功能开关（`enabled`）本来就出厂关闭，预置键位只是摆设；与画中画 / 全屏放大快捷键
    /// 的"出厂留空"同一条线。用户配上键位后的语义（Ctrl 变体、撞弦拆解）由
    /// [`Self::missing_ctrl_variant_names_the_offending_keys`] /
    /// [`Self::migrate_snap_hotkey_shadowing_splits_the_clash`] / 撞弦集合测试守门。
    #[test]
    fn factory_snap_hotkeys_default_empty() {
        let cfg = Config::default();
        assert!(cfg.screenshot.hotkey.is_empty(), "截图快捷键出厂留空");
        assert!(cfg.screenshot.hotkey_pin.is_empty(), "截图后贴图键出厂留空");
        assert!(
            cfg.screenshot.hotkey_pin_clipboard.is_empty(),
            "贴图快捷键出厂留空"
        );
        assert!(
            cfg.snap_keys_missing_ctrl_variant().is_empty(),
            "出厂配置不该出现在 startup 日志里被点名的键"
        );
    }

    /// 撞弦配置被拆开：截图键清空停用（无出厂键位可还原），「截图并贴图」的两条路都回来。
    #[test]
    fn migrate_snap_hotkey_shadowing_splits_the_clash() {
        let mut cfg = Config::default();
        cfg.screenshot.hotkey = "Ctrl+F3".into();
        cfg.screenshot.hotkey_pin = "F3".into();
        // 前提：这确实是撞弦 —— 截图并贴图的 Ctrl 变体就是截图本体的规格。
        assert_eq!(
            crate::core::hotkeys::with_ctrl(&cfg.screenshot.hotkey_pin),
            "Ctrl+F3"
        );
        cfg.migrate_snap_hotkey_shadowing();
        assert_eq!(cfg.screenshot.hotkey, "", "撞弦的截图键应被清空停用");
        assert_eq!(cfg.screenshot.hotkey_pin, "F3", "截图并贴图键不动");
        assert!(
            cfg.snap_keys_missing_ctrl_variant().is_empty(),
            "拆开之后「截图并贴图」的 Ctrl 变体不再被抢"
        );
    }

    /// 健康的配置一个字段都不许动（迁移最常见的事故就是"顺手多改一处"）。
    #[test]
    fn migrate_snap_hotkey_shadowing_keeps_healthy_configs() {
        // 出厂配置：本来就没撞弦。
        let mut cfg = Config::default();
        let before = cfg.screenshot.clone();
        cfg.migrate_snap_hotkey_shadowing();
        assert_eq!(cfg.screenshot, before, "出厂配置不该被迁移碰到");

        // 用户自定义但没撞弦：`Ctrl+Alt+S` 是"截图 + Ctrl"，跟热点键本体不冲突。
        let mut custom = Config::default();
        custom.screenshot.hotkey = "Ctrl+Alt+S".into();
        custom.screenshot.hotkey_pin = "F3".into();
        let before = custom.screenshot.clone();
        custom.migrate_snap_hotkey_shadowing();
        assert_eq!(custom.screenshot, before, "不撞弦就不该被改");

        // 截图键为空（= 停用）时不迁移：没有键可还原。
        let mut off = Config::default();
        off.screenshot.hotkey = String::new();
        off.screenshot.hotkey_pin = "F3".into();
        off.migrate_snap_hotkey_shadowing();
        assert_eq!(off.screenshot.hotkey, "", "停用状态不该被塞回出厂值");
    }

    /// ★ 全局热键裸键清洗：全局语义字段里的裸键清空停用，标注工具键
    /// （`1`..`9`/`0`）与带修饰键的规格原样保留，且**幂等**。
    ///
    /// 分辨力集中在三处：①出厂默认（画笔裸数字）必须一个都不动——清洗若误伤工具键，
    /// 用户重启后键位全丢；②脚本热键参数走同一道清洗（`params[scripts/x]["hotkey"]`）；
    /// ③清空而不是替换——替用户挑一把键是不打招呼的改动。
    #[test]
    fn sanitize_global_hotkeys_clears_bare_keys_but_spares_annotation_tools() {
        let mut cfg = Config::default();
        // 出厂配置里只有工具键是裸键（1..9/0），全局键全空或带修饰 —— 一个都不许动。
        let drawing_before = cfg.drawing.hotkeys.clone();
        cfg.sanitize_global_hotkeys();
        assert_eq!(
            cfg.drawing.hotkeys, drawing_before,
            "出厂工具键（裸 1..9/0）是标注态语义，清洗不许碰"
        );

        // 全局字段配裸键 → 清空；带修饰键 / F 键区 → 保留。
        cfg.screenshot.hotkey = "A".into();
        cfg.screenshot.hotkey_pin = "Ctrl+1".into();
        cfg.record.hotkey = "F4".into();
        cfg.global.panel_hotkey = "Space".into();
        cfg.drawing.hotkeys.draw_hk_screen = "S".into();
        cfg.lua_ext.params.insert(
            "scripts/ai_chat".into(),
            HashMap::from([("hotkey".to_string(), Value::String("Q".into()))]),
        );
        cfg.sanitize_global_hotkeys();
        assert_eq!(
            cfg.screenshot.hotkey, "",
            "裸 A 全局生效 = 打字就截图，必须清空"
        );
        assert_eq!(cfg.screenshot.hotkey_pin, "Ctrl+1", "带修饰键保留");
        assert_eq!(cfg.record.hotkey, "F4", "F 键区在裸键白名单内，保留");
        assert_eq!(cfg.global.panel_hotkey, "", "裸 Space 全局生效，必须清空");
        assert_eq!(
            cfg.drawing.hotkeys.draw_hk_screen, "",
            "标注 toggle 标注没开也要生效，属全局语义，裸键清空"
        );
        assert_eq!(
            cfg.lua_ext.params["scripts/ai_chat"]["hotkey"],
            Value::String(String::new()),
            "脚本热键参数同清洗"
        );

        // 幂等：再跑一遍不该有新变化（此例中合法值原样、非法值已空）。
        let shot = cfg.screenshot.hotkey_pin.clone();
        cfg.sanitize_global_hotkeys();
        assert_eq!(cfg.screenshot.hotkey_pin, shot);
    }

    /// Lua 脚本 id 迁移：配置里按 id 记的三处（击键音效当前脚本、
    /// 两张每脚本参数表）的旧 id 全部改写成 `scripts/<英文文件名>`，且幂等。
    /// 当天先后迭代过四版形态，存量为裸中文名 / 中文功能文件夹 / script 双层 /
    /// 根目录平铺裸名时都要能迁到终态。
    #[test]
    fn migrate_lua_script_folders_rewrites_ids_idempotently() {
        // ① 最初的裸中文名存量。
        let mut cfg = Config::default();
        cfg.key_sound.script = "统一音效".into();
        cfg.key_sound.params.insert(
            "分类音效".into(),
            HashMap::from([("letter_sound".to_string(), Value::String("a.wav".into()))]),
        );
        cfg.lua_ext.params.insert("图片体检".into(), HashMap::new());
        cfg.migrate_lua_script_folders();
        assert_eq!(cfg.key_sound.script, "KeySound/unified_sound");
        assert!(
            cfg.key_sound.params.contains_key("KeySound/class_sound"),
            "旧裸名参数段应整段搬到新 id 下"
        );
        assert!(!cfg.key_sound.params.contains_key("分类音效"), "旧键不残留");
        assert!(cfg.lua_ext.params.contains_key("scripts/image_report"));
        // 幂等：再跑一遍零变化。
        let snapshot = cfg.key_sound.clone();
        cfg.migrate_lua_script_folders();
        assert_eq!(cfg.key_sound, snapshot, "迁移必须幂等");

        // ② 中文功能文件夹形态的存量要能接力迁移。
        let mut mid = Config::default();
        mid.key_sound.script = "击键音效/统一音效".into();
        mid.lua_ext
            .params
            .insert("脚本/平均颜色".into(), HashMap::new());
        mid.migrate_lua_script_folders();
        assert_eq!(
            mid.key_sound.script, "KeySound/unified_sound",
            "中文文件夹形态的存量应迁到 scripts/"
        );
        assert!(mid.lua_ext.params.contains_key("scripts/avg_color"));

        // ③ script/ 双层目录形态（当天中间版②）的存量同样接力。
        let mut nested = Config::default();
        nested.key_sound.script = "script/unified_sound/unified_sound".into();
        nested
            .lua_ext
            .params
            .insert("script/avg_color/avg_color".into(), HashMap::new());
        nested.migrate_lua_script_folders();
        assert_eq!(nested.key_sound.script, "KeySound/unified_sound");
        assert!(nested.lua_ext.params.contains_key("scripts/avg_color"));

        // ③' 根目录平铺裸名形态（当天中间版③）的存量也要接力。
        let mut flat = Config::default();
        flat.key_sound.script = "unified_sound".into();
        flat.lua_ext
            .params
            .insert("avg_color".into(), HashMap::new());
        flat.migrate_lua_script_folders();
        assert_eq!(flat.key_sound.script, "KeySound/unified_sound");
        assert!(flat.lua_ext.params.contains_key("scripts/avg_color"));

        // ③' 上一版终态（`scripts/...`）迁到键音专属目录。
        let mut previous = Config::default();
        previous.key_sound.script = "scripts/unified_sound".into();
        previous
            .key_sound
            .params
            .insert("scripts/class_sound".into(), HashMap::new());
        previous.migrate_lua_script_folders();
        assert_eq!(previous.key_sound.script, "KeySound/unified_sound");
        assert!(previous
            .key_sound
            .params
            .contains_key("KeySound/class_sound"));

        // ④ 终态 id（出厂默认）不被误改。
        let mut fresh = Config::default();
        fresh.migrate_lua_script_folders();
        assert_eq!(
            fresh.key_sound.script, "KeySound/unified_sound",
            "出厂默认已是新 id"
        );
    }

    /// 本体更新清单两条地址进配置；选中源不在 update 里重复存，直接跟随商店。
    #[test]
    fn update_urls_live_in_config_and_follow_store_source() {
        let cfg = Config::default();
        assert!(cfg.update.gitee_url.ends_with("/update.json"));
        assert!(cfg.update.github_url.ends_with("/update.json"));
        assert!(cfg
            .update
            .gitee_url
            .starts_with("https://raw.giteeusercontent.com/"));
        assert!(cfg
            .update
            .github_url
            .starts_with("https://raw.githubusercontent.com/"));
        let old: Config = serde_json::from_str("{}").expect("空对象也要能读");
        assert_eq!(old.update, UpdateSettings::default());
        let mut custom = cfg.clone();
        custom.update.gitee_url = "https://mirror.example/update.json".to_string();
        custom.update.github_url = String::new();
        let back: Config = serde_json::from_str(&serde_json::to_string(&custom).unwrap()).unwrap();
        assert_eq!(back.update, custom.update);
        assert_eq!(back.store.source_index(), 0, "更新源跟随商店来源");
    }

    /// 每脚本开关（按 role 分列表）：**列表里没有 = 关**；空对象反序列化
    /// 补齐默认；两个 role 的列表互不串台；旧配置里的 `composite_active` 仍能读回
    /// （字段没改名，只是判据改成 [`LuaExtSettings::role_is_active`]）。
    #[test]
    fn lua_ext_role_switches_default_to_off_and_roundtrip() {
        // ① 空对象反序列化 = 两个列表都空，且序列化回来两个字段都不出现（出厂零冗余，
        // 这也是 `model_no_spurious_change` 门禁的配置侧前提）。
        let partial: LuaExtSettings = serde_json::from_str("{}").expect("空对象应能反序列化");
        assert!(partial.composite_active.is_empty());
        assert!(partial.image_active.is_empty());
        assert!(!partial.role_is_active("composite", "scripts/composite_demo"));
        assert!(!partial.role_is_active("image", "scripts/image_report"));
        let s = serde_json::to_string(&partial).expect("序列化");
        assert!(!s.contains("composite_active"), "空列表不得落盘：{s}");
        assert!(!s.contains("image_active"), "空列表不得落盘：{s}");

        // ② 每个 role 的开关都幂等，且只写自己那一列。
        for role in ["composite", "image", "effect"] {
            let mut lx = LuaExtSettings::default();
            lx.set_role_active(role, "scripts/a", true);
            lx.set_role_active(role, "scripts/a", true);
            lx.set_role_active(role, "scripts/b", true);
            assert!(
                lx.role_is_active(role, "scripts/a") && lx.role_is_active(role, "scripts/b"),
                "{role} 入列幂等失败"
            );
            lx.set_role_active(role, "scripts/a", false);
            lx.set_role_active(role, "scripts/a", false);
            assert!(!lx.role_is_active(role, "scripts/a"), "{role} 移除幂等失败");
            assert!(
                lx.role_is_active(role, "scripts/b"),
                "{role} 误伤了别的条目"
            );
        }
        assert!(
            LuaExtSettings::default().composite_active.is_empty()
                && LuaExtSettings::default().image_active.is_empty(),
            "两个 role 的列表互不串台"
        );

        // ②' ★ `effect` 与 `composite` 落**同一列**（放宽）：往 `scripts/`
        // 复制任何特效脚本都有开关可开，companions 运行列表只消费 composite_active。
        let mut eff = LuaExtSettings::default();
        eff.set_role_active("effect", "scripts/fireflies", true);
        assert!(
            eff.role_is_active("effect", "scripts/fireflies")
                && eff
                    .composite_active
                    .contains(&"scripts/fireflies".to_string()),
            "effect 开关必须落到 composite_active（脚本页常驻运行列表）"
        );

        // ③ `keysound` 没有落点（键盘页 `key_sound.script` 专属管理）：宁可什么都不写，
        // 也不要悄悄落进没人读的列表。
        let mut unknown = LuaExtSettings::default();
        unknown.set_role_active("keysound", "scripts/a", true);
        assert!(unknown.role_list("keysound").is_empty());
        assert!(unknown.composite_active.is_empty() && unknown.image_active.is_empty());

        // ④ 落了盘的列表能原样读回（含老配置的 `composite_active` 键）。
        let mut lx2 = LuaExtSettings::default();
        lx2.set_role_active("composite", "scripts/a", true);
        lx2.set_role_active("composite", "scripts/b", true);
        lx2.set_role_active("image", "scripts/image_report", true);
        let json = serde_json::to_string(&lx2).expect("序列化");
        let back: LuaExtSettings = serde_json::from_str(&json).expect("读回");
        assert_eq!(back.composite_active, vec!["scripts/a", "scripts/b"]);
        assert_eq!(back.image_active, vec!["scripts/image_report"]);
    }

    /// ★ 回归（用户报告）：卡片开关**关着**时 `params[id].hotkey` 依然在，
    /// 于是热键照样能跑脚本。`script_active` 是派发侧唯一的判据入口，它与
    /// `role_is_active` 必须**逐 role 等价**——两套口径一旦分叉，就会出现"UI 显示关着、
    /// 热键却生效"。
    #[test]
    fn script_active_matches_the_role_lists_for_every_role() {
        for role in ["composite", "image", "effect"] {
            let mut lx = LuaExtSettings::default();
            let id = "scripts/x";
            assert!(!lx.script_active(id), "{role} 出厂必须关");
            lx.set_role_active(role, id, true);
            assert!(
                lx.script_active(id) && lx.role_is_active(role, id),
                "{role}：开之后两个判据都得为真"
            );
            lx.set_role_active(role, id, false);
            assert!(
                !lx.script_active(id) && !lx.role_is_active(role, id),
                "{role}：关之后两个判据都得为假"
            );
        }
        // image 与 composite 是两个不同的启用语义，任一为真即"这一个脚本开着"。
        let mut lx = LuaExtSettings::default();
        lx.set_role_active("image", "scripts/image_report", true);
        assert!(lx.script_active("scripts/image_report"));
        assert!(!lx.script_active("scripts/ai_chat"));
    }

    /// 含 Ctrl 的两把键会被 `snap_keys_missing_ctrl_variant` 点名（供启动日志用）。
    #[test]
    fn missing_ctrl_variant_names_the_offending_keys() {
        let mut cfg = Config::default();
        assert!(cfg.snap_keys_missing_ctrl_variant().is_empty());

        cfg.screenshot.hotkey = "Ctrl+F3".into();
        cfg.screenshot.hotkey_pin = "Ctrl+Alt+Q".into();
        assert_eq!(
            cfg.snap_keys_missing_ctrl_variant(),
            vec!["截图", "截图后贴图"]
        );

        // 贴图键没有编辑语义，含 Ctrl 不算问题（不该被点名）。
        cfg.screenshot.hotkey = String::new();
        cfg.screenshot.hotkey_pin = String::new();
        cfg.screenshot.hotkey_pin_clipboard = "Ctrl+Alt+P".into();
        assert!(cfg.snap_keys_missing_ctrl_variant().is_empty());
    }

    /// 录屏 / GIF 的开始快捷键不能撞在一起。
    ///
    /// 撞了的话 `handle_action_key` 里先匹配到的那把永远赢，另一把**完全按不动**，
    /// 而且没有任何报错 —— 用户只会觉得"GIF 快捷键坏了"。
    ///
    /// ★ 录制快捷键已改一键开关，原「停止快捷键」字段删除，故这里不再参与比对。
    /// ★ 新增**裁剪快捷键**，它也必须与前面每一把都不同 —— 撞了同样表现为
    /// "后匹配到的那把完全按不动"。
    #[test]
    fn record_and_gif_start_hotkeys_do_not_collide() {
        let cfg = Config::default();
        for (a, b) in [
            (&cfg.record.hotkey, &cfg.gif.hotkey),
            (&cfg.screenshot.hotkey, &cfg.record.hotkey),
            (&cfg.screenshot.hotkey, &cfg.gif.hotkey),
            (
                &cfg.screenshot.hotkey_pin,
                &cfg.screenshot.hotkey_pin_clipboard,
            ),
            (&cfg.gif.hotkey, &cfg.gif.trim_hotkey),
            (&cfg.record.hotkey, &cfg.gif.trim_hotkey),
            (&cfg.screenshot.hotkey, &cfg.gif.trim_hotkey),
            (&cfg.screenshot.hotkey_pin, &cfg.gif.trim_hotkey),
            (&cfg.screenshot.hotkey_pin_clipboard, &cfg.gif.trim_hotkey),
            (&cfg.global.panel_hotkey, &cfg.gif.trim_hotkey),
        ] {
            assert!(
                a.is_empty() || b.is_empty() || a != b,
                "出厂快捷键撞了：{a} 与 {b}"
            );
        }
    }

    /// ★ 用户口径：**GIF 两把快捷键出厂全留空**（录制 `Alt+Shift+G` → 空、
    /// 裁剪 `Alt+Shift+T` → 空）。空串在语义上等于"停用"，而"出厂不占用全局快捷键位"
    /// 是本版对截图 / 录屏 / 全屏放大等所有快捷键的统一规则：留一把预置键等于替用户
    /// 占住一个可能与其它软件相撞的组合，而空框在面板里是可见的，不会变成"按了没反应"。
    #[test]
    fn gif_hotkeys_default_to_empty() {
        let cfg = Config::default();
        assert!(cfg.gif.hotkey.is_empty(), "GIF 录制快捷键出厂留空");
        assert!(cfg.gif.trim_hotkey.is_empty(), "裁剪快捷键出厂留空");
        // ★ 新增两把视频快捷键同一条规则：选区录屏 / MP4 时间裁剪。
        assert!(
            cfg.record.region_hotkey.is_empty(),
            "选区录屏快捷键出厂留空"
        );
        assert!(cfg.record.trim_hotkey.is_empty(), "MP4 裁剪快捷键出厂留空");
        // 用户显式停用 ^= 默认值：一眼看不出"是不是反序列化把空串顶掉了"。
        let json = serde_json::json!({ "trim_hotkey": "" });
        let gif: GifSettings = serde_json::from_value(json).expect("读");
        assert_eq!(gif.trim_hotkey, "", "用户显式停用要保留");
    }

    /// 旧 `config.json`（没有 `trim_hotkey` / `region_hotkey` 这些项）必须能读进来并拿到
    /// 默认值，而不是报错 —— 否则老用户升上来会发现"快捷键没了"。
    #[test]
    fn legacy_record_config_without_new_hotkeys_reads_with_defaults() {
        let rec: RecordSettings = serde_json::from_value(serde_json::json!({
            "enabled": true, "hotkey": "", "fps": 30
        }))
        .expect("旧配置必须能读");
        assert!(rec.region_hotkey.is_empty());
        assert!(rec.trim_hotkey.is_empty());
    }

    /// 旧 `config.json`（没有 `trim_hotkey` 这一项）必须能读进来并拿到默认值，
    /// 而不是报错或变成空串 —— 否则老用户升上来会发现"裁剪快捷键没了"。
    /// 旧配置兼容（夜）：`zoom_in_hotkey` / `zoom_out_hotkey` /
    /// `pip_wheel_zoom` 三个字段已删除（缩放改为内置 Ctrl+Win+滚轮，不设配置、
    /// 不暴露界面）。老配置里残留这些键必须被**静默忽略**（结构体未开
    /// `deny_unknown_fields`），其余值原样读入。
    #[test]
    fn legacy_zoom_hotkey_keys_are_ignored() {
        let m: MagnifierPipSettings = serde_json::from_value(serde_json::json!({
            "enabled": true,
            "zoom": 3,
            "offset_x": 5,
            "zoom_in_hotkey": "Ctrl+Alt+=",
            "zoom_out_hotkey": "Ctrl+Alt+-",
            "pip_wheel_zoom": true
        }))
        .expect("旧配置必须能读");
        assert_eq!(m.zoom, 3, "其余值不受影响");
        assert_eq!(m.offset_x, 5);
    }

    /// ★ 出厂默认改版（用户口径）：位置=左上、两偏移=0、面板 20%×20%、
    /// 倍率 2×（用户报的 0.2 是滑条量纲：滑条 0..=1 映射 1..=5，0.2 ≈ 1.8 → 吸附到 2）。
    /// 两把启停快捷键出厂都留空；`Default` 必须与 serde 默认同源（anchor 双源不一致曾在此翻车）。
    #[test]
    fn magnifier_defaults_follow_the_2026_09_26_spec() {
        let p = MagnifierPipSettings::default();
        assert_eq!(p.anchor, 1, "位置默认左上");
        assert_eq!((p.offset_x, p.offset_y), (0, 0));
        assert_eq!(p.panel_width, 0.2);
        assert_eq!(p.panel_height, 0.2);
        assert_eq!(p.zoom, 2);
        assert!(p.hotkey.is_empty(), "画中画快捷键出厂留空");
        // `Config::default()` 是 from_config → apply_to 的固定点，必须同值。
        let c = Config::default();
        assert_eq!(c.magnifier_pip, p);
        assert!(
            c.magnifier_fullscreen.hotkey.is_empty(),
            "全屏快捷键出厂留空（此前 Alt+Z）"
        );
        assert_eq!(c.magnifier_fullscreen.zoom, 2);
    }

    #[test]
    fn legacy_config_without_trim_hotkey_gets_the_default() {
        let json = serde_json::json!({ "hotkey": "Alt+Shift+G", "fps": 15 });
        let gif: GifSettings = serde_json::from_value(json).expect("旧配置要能读");
        assert_eq!(gif.trim_hotkey, default_hk_gif_trim());
        // 显式写空串仍然尊重用户的选择（= 停用），不能被默认值覆盖回去。
        let json = serde_json::json!({ "trim_hotkey": "" });
        let gif: GifSettings = serde_json::from_value(json).expect("读");
        assert_eq!(gif.trim_hotkey, "", "用户显式停用要保留");
    }

    /// ★ 音频来源三态：`关闭 / 跟随默认 / 指定设备` 必须能双向转换，
    /// 且"关闭"不能把已选设备名弄丢（再打开时用户希望回到同一个设备）。
    #[test]
    fn audio_source_three_states_round_trip() {
        let mut r = RecordSettings::default();
        // ★ 出厂**跟随系统默认**（不再是「关闭」）——见 `record_mic` 字段注释。
        assert_eq!(r.mic_source(), Some(""), "出厂应为「跟随系统默认」");
        assert_eq!(r.speaker_source(), Some(""));
        r.set_mic_source(Some(""));
        assert_eq!(r.mic_source(), Some(""));
        assert!(r.record_mic, "选了「默认」就必须是开");
        r.set_mic_source(Some("耳机麦克风"));
        assert_eq!(r.mic_source(), Some("耳机麦克风"));
        r.set_mic_source(None);
        assert_eq!(r.mic_source(), None);
        assert_eq!(r.mic_device, "耳机麦克风", "关闭不该抹掉设备名");

        r.set_speaker_source(Some("扬声器 (Realtek)"));
        assert_eq!(r.speaker_source(), Some("扬声器 (Realtek)"));
        r.set_speaker_source(None);
        assert_eq!(r.speaker_source(), None);
    }

    /// ★ 出厂口径（用户定稿），四件事一次性钉住，**任何一件松动都会红**：
    /// 录屏快捷键留空 / 两路音频「跟随系统默认」/ 降噪「中」/ `Default` 与 serde 默认同源。
    ///
    /// 前三条是"出厂值"，第四条才是真正会咬人的那处：`#[serde(default = …)]` 与
    /// `impl Default` 是两个独立写的地方（anchor 式的双源曾在此翻过车），
    /// 用户删掉 `config.json` 里某一行后读到的值，必须与全新出厂一致。
    #[test]
    fn record_factory_defaults_follow_the_2026_09_26_spec() {
        let r = RecordSettings::default();
        assert!(r.hotkey.is_empty(), "录屏快捷键出厂留空");
        assert_eq!(r.mic_source(), Some(""), "麦克风出厂 = 跟随系统默认");
        assert_eq!(r.speaker_source(), Some(""), "系统声音出厂 = 跟随系统默认");
        assert_eq!(r.mic_denoise, "medium", "降噪出厂 = 中");
        assert_eq!(r.mic_denoise, MIC_DENOISE_VALUES[DEFAULT_MIC_DENOISE]);
        // 出厂档位必须能回读：面板下拉下标 = 该值在表里的位置。
        assert_eq!(MIC_DENOISE_LABELS[DEFAULT_MIC_DENOISE], "中");

        // ★ 双源一致性：`{}` 反序列化 == `Default`（用户手删某一行不该改变出厂值）。
        let empty: RecordSettings = serde_json::from_str("{}").expect("空对象要能读");
        assert_eq!(
            empty.hotkey, r.hotkey,
            "快捷键：serde 默认与 Default 必须同值"
        );
        assert_eq!(empty.record_mic, r.record_mic);
        assert_eq!(empty.record_speaker, r.record_speaker);
        assert_eq!(empty.mic_denoise, r.mic_denoise);
        assert_eq!(
            empty.mic_source(),
            r.mic_source(),
            "两路来源：serde 默认与 Default 必须同值"
        );
    }

    /// ★ 旧配置里的 `quality` 键必须仍被读进 `bitrate`（改名不能变成"用户档位丢了"）。
    #[test]
    fn legacy_quality_key_migrates_to_bitrate() {
        let json = r#"{ "hotkey": "Alt+R", "quality": 2 }"#;
        let r: RecordSettings = serde_json::from_str(json).expect("旧配置要能读出来");
        assert_eq!(
            r.bitrate, "14000",
            "旧 quality=2（旧语义 14 Mbps）应翻译成新取值 14000"
        );
        // 该 JSON 里没写 `record_mic` / `record_speaker`，按 serde 默认 = 开（「跟随系统默认」）。
        assert_eq!(r.mic_source(), Some(""));
        // 新写出去的 JSON 用新键名，且不再有不存在的 stop_hotkey。
        let out = serde_json::to_string(&r).expect("要能序列化");
        assert!(out.contains("\"bitrate\""), "新键应写 bitrate: {out}");
        assert!(!out.contains("quality"), "不该再写旧键: {out}");
        assert!(!out.contains("stop_hotkey"), "停止快捷键字段已删除: {out}");
    }

    /// ★ 出厂码率档必须落在档位表内，且**标签写的就是实际码率**。
    ///
    /// 这条挡的是改名时最容易漏的一处：显示名从「标准/高/极高」换成具体 Mbps 之后，
    /// 只要有人改了 `RECORD_BITRATE_KBPS` 而忘了同步标签，面板上就会出现"写着 8 Mbps、
    /// 实际按 14 Mbps 编"的静默错位 —— 用户只会发现文件突然变大。
    #[test]
    fn bitrate_labels_match_their_kbps_values() {
        let cfg = Config::default();
        assert_eq!(
            cfg.record.bitrate_kbps(),
            None,
            "出厂码率档应为「自动」（{DEFAULT_BITRATE}）"
        );
        assert_eq!(RECORD_BITRATE_LABELS.len(), RECORD_BITRATE_KBPS.len());
        assert_eq!(RECORD_BITRATE_LABELS.len(), RECORD_BITRATE_VALUES.len());
        // 下标 0 是唯一的非数字档。
        assert_eq!(RECORD_BITRATE_LABELS[0], "自动");
        assert_eq!(RECORD_BITRATE_VALUES[0], "auto");
        assert_eq!(RECORD_BITRATE_KBPS[0], 0);
        for i in 1..RECORD_BITRATE_LABELS.len() {
            assert_eq!(
                RECORD_BITRATE_LABELS[i],
                format!("{} Mbps", RECORD_BITRATE_KBPS[i] / 1000),
                "码率档标签与 kbps 表对不上（下标 {i}）"
            );
            assert_eq!(
                RECORD_BITRATE_VALUES[i],
                RECORD_BITRATE_KBPS[i].to_string(),
                "落盘取值与 kbps 表对不上（下标 {i}）"
            );
        }
        // 固定档必须真的能从落盘取值解析回来（面板选完要能生效）。
        for i in 1..RECORD_BITRATE_VALUES.len() {
            let r = RecordSettings {
                bitrate: RECORD_BITRATE_VALUES[i].to_string(),
                ..Default::default()
            };
            assert_eq!(r.bitrate_kbps(), Some(RECORD_BITRATE_KBPS[i]));
        }
    }

    /// ★ 自动档：标定点必须是 1080p30 → 8 Mbps；档位随像素数 × 帧率单调、夹在上下限内。
    #[test]
    fn auto_bitrate_is_anchored_and_bounded() {
        assert_eq!(
            auto_bitrate_kbps(1920, 1080, 30),
            8_000,
            "标定点：1080p30 = 8 Mbps（录代码也够清晰的经验下限）"
        );
        assert_eq!(auto_bitrate_kbps(1280, 720, 30), 3_500);
        assert_eq!(auto_bitrate_kbps(2560, 1440, 30), 14_500);
        assert_eq!(auto_bitrate_kbps(3840, 2160, 60), 60_000, "4K60 应顶到上限");
        // 单调：像素多、帧率高都不该反而更低。
        let mut prev = 0;
        for (w, h, f) in [
            (640, 360, 15),
            (1280, 720, 30),
            (1920, 1080, 30),
            (1920, 1080, 60),
        ] {
            let v = auto_bitrate_kbps(w, h, f);
            assert!(v >= prev, "{w}×{h}@{f} 码率应不低于更低档：{v} < {prev}");
            prev = v;
        }
        // 极端输入不 panic、不越界、不返回 0。
        for (w, h, f) in [(0, 0, 0), (u32::MAX, u32::MAX, u32::MAX), (1, 1, 1)] {
            let v = auto_bitrate_kbps(w, h, f);
            assert!(
                (AUTO_BITRATE_MIN_KBPS..=AUTO_BITRATE_MAX_KBPS).contains(&v),
                "{w}×{h}@{f} 越界：{v}"
            );
        }
    }

    /// ★ 老配置的数字下标必须按**旧语义**翻译，不能被新表解释成别的档位。
    #[test]
    fn legacy_numeric_bitrate_keeps_its_old_meaning() {
        for (idx, kbps) in RECORD_BITRATE_LEGACY_INDEX.iter().enumerate() {
            let json = format!(r#"{{ "bitrate": {idx} }}"#);
            let r: RecordSettings = serde_json::from_str(&json).expect("旧下标要能读出来");
            assert_eq!(&r.bitrate, kbps, "旧下标 {idx} 的语义变了");
            assert_eq!(r.bitrate_kbps(), Some(kbps.parse().unwrap()));
        }
        // 越界下标回落自动（而不是夹到某一档，那会悄悄改变用户的码率）。
        let r: RecordSettings = serde_json::from_str(r#"{ "bitrate": 99 }"#).unwrap();
        assert_eq!(r.bitrate, DEFAULT_BITRATE);
        // 新写法（字符串）原样读入；写出去也是字符串，老配置不会再被写回数字。
        let r: RecordSettings = serde_json::from_str(r#"{ "bitrate": "40000" }"#).unwrap();
        assert_eq!(r.bitrate_kbps(), Some(40_000));
        let out = serde_json::to_string(&r).unwrap();
        assert!(out.contains(r#""bitrate":"40000""#), "应写成字符串: {out}");
        // 取值被手改成垃圾 → 回落自动，而不是 0。
        let r: RecordSettings = serde_json::from_str(r#"{ "bitrate": "高清" }"#).unwrap();
        assert_eq!(r.bitrate_kbps(), None, "解析不了应回落自动");
        // ★ 手改 config.json 的人会直接写码率数字（`40000` 而不是 `"40000"`）：
        // 那既不是旧下标、也不是字符串，必须按 kbps 读入 —— 否则他会以为设置没生效。
        for n in [40000u32, 60000, 500, 8000] {
            let r: RecordSettings =
                serde_json::from_str(&format!(r#"{{ "bitrate": {n} }}"#)).unwrap();
            assert_eq!(r.bitrate_kbps(), Some(n), "数字 {n} 应按 kbps 读入");
        }
        // 既不是合法旧下标（0..=2）、也不像码率的数 → 回落自动。
        let r: RecordSettings = serde_json::from_str(r#"{ "bitrate": 7 }"#).unwrap();
        assert_eq!(r.bitrate, DEFAULT_BITRATE, "3..499 这种数应回落自动");
    }

    /// 老配置（升级上来的）没有 `ui.expanded` → 读出来是空表，一律走出厂默认，
    /// 不该报反序列化错误（`#[serde(default)]` 的意义）。
    #[test]
    fn old_config_without_expand_state_uses_defaults() {
        let json = r##"{ "trail": { "trail_enabled": true } }"##;
        let cfg: Config = serde_json::from_str(json).unwrap();
        assert!(cfg.ui.expanded.is_empty());
        // 出厂展开态整体改"全部折叠"，所有 id 一律 false。
        assert!(!default_card_expanded("trail"));
        assert!(!default_card_expanded("hover"));
        assert!(!default_card_expanded("key_display.pos"));
        assert!(!default_card_expanded("drawing.pen"));
        assert!(!default_card_expanded("drawing.pensub"));
        assert!(!default_card_expanded("drawing.hotkey"));
        assert!(!default_card_expanded("global.switches"));
        assert!(!default_card_expanded("global.hotkey"));
        assert!(!default_card_expanded("global.advanced"));
    }

    /// 展开态要能原样落盘再读回来（这就是"下次打开看到同样现场"的全部依据）。
    #[test]
    fn expand_state_survives_a_json_roundtrip() {
        let mut cfg = Config::default();
        cfg.ui.expanded.insert("ripple.right".into(), true);
        cfg.ui.expanded.insert("trail".into(), false); // 收起默认展开的卡
        let text = serde_json::to_string(&cfg).unwrap();
        let back: Config = serde_json::from_str(&text).unwrap();
        assert_eq!(back, cfg, "展开态 roundtrip 后应完全相等");
        assert_eq!(back.ui.expanded.get("ripple.right"), Some(&true));
        assert_eq!(back.ui.expanded.get("trail"), Some(&false));
    }

    #[test]
    fn legacy_sound_fields_migrate_into_bindings() {
        // 1.0 的老配置：左右键 + 全局音量 → sound_bindings（含用户选过的声音文件）。
        let json = r##"{
            "trail": {
                "sound_volume": 80,
                "sound_left_enabled": true,
                "sound_right_enabled": false,
                "sound_left_file": "click3",
                "sound_right_file": "switch13"
            }
        }"##;
        let mut cfg: Config = serde_json::from_str(json).unwrap();
        assert!(cfg.trail.sound_bindings.is_empty(), "缺字段 → 空表，等迁移");
        cfg.migrate_sound_bindings();
        assert_eq!(cfg.trail.sound_bindings.len(), 5, "五键齐全");
        let left = &cfg.trail.sound_bindings["left"];
        assert!(left.enabled);
        assert_eq!(left.file, "click3", "用户选过的声音要跟着搬过来");
        assert_eq!(left.volume, 80, "老全局音量作为每键初值");
        let right = &cfg.trail.sound_bindings["right"];
        assert!(!right.enabled);
        assert_eq!(right.file, "switch13");
        // 中键 / 侧键：老配置没有对应字段 → 出厂预置值（非空串，见 seeded_sound_bindings）。
        assert_eq!(cfg.trail.sound_bindings["x1"].file, "mouseclick1");
        assert!(!cfg.trail.sound_bindings["x1"].enabled, "预置不等于启用");
        // 幂等：再调一次不改变结果。
        let before = cfg.trail.sound_bindings.clone();
        cfg.migrate_sound_bindings();
        assert_eq!(cfg.trail.sound_bindings, before);
    }

    #[test]
    fn legacy_ripple_fields_migrate_into_bindings() {
        // 老配置迁移：左键效果开 + 尺寸/时长/颜色 → ripple_bindings["left"]。
        let json = r##"{
            "trail": {
                "ripple_left_enabled": true,
                "ripple_size": 120,
                "ripple_duration": 400,
                "ripple_left_color": "#00FF00FF"
            }
        }"##;
        let mut cfg: Config = serde_json::from_str(json).unwrap();
        assert!(cfg.trail.ripple_bindings.is_empty());
        cfg.migrate_ripple_bindings();
        let left = &cfg.trail.ripple_bindings["left"];
        assert!(left.enabled);
        assert_eq!(left.size, 120);
        assert_eq!(left.duration, 400);
        //  legacy ripple_*_color 不再继承（出厂统一 #FF0000，脚本 schema 接管）。
        assert_eq!(left.color, "#FF0000");
        // 右键未配置 → 默认关闭
        assert!(!cfg.trail.ripple_bindings["right"].enabled);
    }

    #[test]
    fn legacy_cursor_fields_migrate_into_hover_params() {
        // 老配置迁移：cursor_mode=2（圆环）、外径 400、弧宽 98、颜色半透明红
        // → hover_enabled=true、hover_type="ring"、hover_params[ring] 四参数齐全。
        let json = r##"{
            "trail": {
                "cursor_mode": 2,
                "cursor_outer": 400,
                "cursor_arc": 98,
                "cursor_color": "#FF000080"
            }
        }"##;
        let mut cfg: Config = serde_json::from_str(json).unwrap();
        assert!(cfg.trail.hover_params.is_empty(), "serde 不应自动填参数表");
        cfg.migrate_hover_settings();
        assert!(cfg.trail.hover_enabled);
        assert_eq!(cfg.trail.hover_type, "ring");
        let ring = &cfg.trail.hover_params["ring"];
        assert_eq!(ring["outer"], serde_json::json!(400));
        assert_eq!(ring["arc"], serde_json::json!(98));
        // 修正：透明度折在 8 位颜色里（alpha=0x80），独立的 opacity 键已废。
        assert_eq!(ring["color"], serde_json::json!("#FF000080"));
        assert!(ring.get("opacity").is_none());
        // cursor_mode=0（遗留"关"快照）不得覆盖新字段的开启态。
        let mut cfg2: Config =
            serde_json::from_str(r#"{ "trail": { "cursor_mode": 0, "hover_enabled": true } }"#)
                .unwrap();
        cfg2.migrate_hover_settings();
        assert!(
            cfg2.trail.hover_enabled,
            "cursor_mode=0 是遗留快照，不该关掉悬浮标"
        );
        // 迁移是幂等的：再跑一遍不覆盖
        cfg.migrate_hover_settings();
        assert_eq!(
            cfg.trail.hover_params["ring"]["outer"],
            serde_json::json!(400)
        );
    }

    #[test]
    fn default_roundtrip() {
        let cfg = Config::default();
        let json = serde_json::to_string(&cfg).unwrap();
        let back: Config = serde_json::from_str(&json).unwrap();
        assert_eq!(cfg, back);
    }

    /// 两条清单地址进配置，老配置缺 `store` 段时取默认（不因升级丢地址）。
    /// 选中来源也要能落盘/读回——"方便切换更新源"靠的就是这个。
    #[test]
    fn store_urls_live_in_config_and_old_configs_get_defaults() {
        let cfg = Config::default();
        assert!(
            cfg.store.gitee_url.ends_with("/main/scripts.json"),
            "{}",
            cfg.store.gitee_url
        );
        assert!(
            cfg.store.github_url.ends_with("/main/scripts.json"),
            "{}",
            cfg.store.github_url
        );
        assert_eq!(cfg.store.source, 0);

        // 老配置（没有任何 store 段）⇒ 两条默认地址 + Gitee。
        let old: Config = serde_json::from_str("{}").expect("空对象也要能读");
        assert_eq!(old.store, StoreSettings::default());

        // 用户改地址、切来源 ⇒ 逐字读回。
        let mut custom = cfg.clone();
        custom.store.gitee_url = "https://mirror.example/scripts.json".to_string();
        custom.store.github_url = String::new();
        custom.store.source = 1;
        let json = serde_json::to_string(&custom).unwrap();
        let back: Config = serde_json::from_str(&json).unwrap();
        assert_eq!(back.store, custom.store);
        assert_eq!(back.store.urls()[0], "https://mirror.example/scripts.json");
        assert_eq!(back.store.source_index(), 1);
        // 手写成 9 也不许把界面弄崩；`set_source` 夹范围并如实回答"改没改"。
        let mut wild = custom.clone();
        wild.store.source = 9;
        assert_eq!(wild.store.source_index(), 1);
        assert!(wild.store.set_source(9), "9 → 夹成 1，是真的改了");
        assert_eq!(wild.store.source, 1);
        assert!(!wild.store.set_source(9), "已经是 1 ⇒ 没改（不许平白写盘）");
        assert!(wild.store.set_source(0), "1 → 0 是改");
        assert_eq!(wild.store.source, 0);
        assert!(!wild.store.set_source(0), "同一个值 ⇒ 没改（不许平白写盘）");
    }

    #[test]
    fn trail_detail_defaults_match_python() {
        // 锁定与 Python DEFAULT_CONFIG["trail"]["trail_settings"] 的一致性。
        let d = TrailDetail::default();
        assert_eq!(d.fade_duration, 1.0);
        assert_eq!(d.density, 5);
        assert_eq!(d.opacity, 0.5);
        assert_eq!(d.spawn_interval_ms, 100);
        assert_eq!(d.particle_size, 5);
        assert_eq!(d.color_mode, "rainbow");
        assert_eq!(d.fixed_color, "#FFFF00");
    }

    #[test]
    fn panel_hotkey_default_is_enabled() {
        // 与 Python 故意不同（它默认空串=从不生效），见 GlobalSettings::default 的说明。
        assert_eq!(Config::default().global.panel_hotkey, "Ctrl+Shift+D");
        // 老配置里显式写空串仍应尊重——用户就是想要停用。
        let cfg: Config = serde_json::from_str(r#"{ "global": { "panel_hotkey": "" } }"#).unwrap();
        assert_eq!(cfg.global.panel_hotkey, "");
    }

    #[test]
    fn drawing_hotkey_defaults() {
        // 用户口径：进标注 / 进白板两把键出厂留空（功能走卡片总开关）。
        // 画笔等 9 把功能内部切换键仍是出厂单键。
        let h = DrawingHotkeys::default();
        assert_eq!(h.draw_hk_screen, "");
        assert_eq!(h.draw_hk_white, "");
        assert_eq!(h.draw_hk_pen1, "1");
        assert_eq!(h.draw_hk_eraser, "4");
        assert_eq!(h.draw_hk_text, "9");
        assert_eq!(h.draw_hk_mosaic, "0");
        // 反序列化缺字段也走同一套默认值（serde 的 default = "fn" 路径）
        let cfg: Config = serde_json::from_str(r#"{ "drawing": {} }"#).unwrap();
        assert_eq!(cfg.drawing.hotkeys.draw_hk_text, "9");
        assert_eq!(cfg.drawing.hotkeys.draw_hk_mosaic, "0");
        assert_eq!(cfg.drawing.hotkeys.draw_hk_screen, "");
    }

    /// 出厂留空的两把标注键，在**空值语义**下确实匹配不上任何按键（空 = 停用）。
    #[test]
    fn drawing_entry_hotkeys_empty_by_default_are_inert() {
        use crate::core::events::{KeyCode, Modifiers};
        let hks = Config::default().drawing.hotkeys;
        assert!(
            crate::core::hotkeys::match_drawing(KeyCode::Char('g'), Modifiers::default(), &hks)
                .is_none(),
            "出厂留空 = 停用，不该把 Alt+G 认成「进入标注」"
        );
    }

    #[test]
    fn missing_field_uses_default() {
        let json = r#"{ "general": {} }"#;
        let cfg: Config = serde_json::from_str(json).unwrap();
        assert_eq!(cfg.trail, TrailSettings::default());
    }

    /// 桌面倒计时横幅出厂开：`Config::default()`（首次启动 / 无配置文件）与
    /// 读一份缺该键的旧配置必须是同一个值。曾经 `derive(Default)` 给出 false，
    /// 只有 serde 的 `default_true` 给 true——两条路两个答案。
    #[test]
    fn legacy_missing_fields_use_the_same_defaults_as_default() {
        let cfg: Config = serde_json::from_str(r#"{"trail":{},"keyboard_pet":{}}"#).unwrap();
        assert_eq!(cfg.trail.cursor_arc, TrailSettings::default().cursor_arc);
        assert_eq!(cfg.trail.cursor_arc, 5);
        // 2026-12-14 键帽配色字段（key_radius 等）已随"跟随 vk 风格"移除；
        // 老配置里的同名键由 serde 静默忽略——留一条旧配置读取不报错的钉子。
        let legacy: Config = serde_json::from_str(
            r##"{"keyboard_pet":{"key_radius":0.3,"key_fill":"#FFFFFF","style":"midnight"}}"##,
        )
        .unwrap();
        assert_eq!(legacy.keyboard_pet, KeyboardPetSettings::default());
    }

    #[test]
    fn general_defaults_show_countdown() {
        assert!(GeneralSettings::default().show_countdown);
        let cfg: Config = serde_json::from_str(r#"{ "general": {} }"#).unwrap();
        assert!(cfg.general.show_countdown);
    }

    #[test]
    fn unknown_field_ignored() {
        let json = r#"{ "future_field": 123, "general": {} }"#;
        let cfg: Config = serde_json::from_str(json).unwrap();
        // serde 用 Default 造出 GeneralSettings，再把空 {} 盖上去：字段保持出厂值
        assert_eq!(cfg.general.temp_cleanup_days, 0);
    }

    /// 已删掉 `live.window_scale`（放大交给「键帽大小 / 缩放」）。旧配置里还留着它，
    /// 读入必须**静默忽略**——否则老用户升级后整份配置读不出来、全部回落到出厂值，
    /// 而且不会有任何提示（`Config` 没开 `deny_unknown_fields`，这条测试钉住这个前提）。
    #[test]
    fn removed_live_window_scale_is_ignored() {
        let json = r#"{"live":{"mode":"window","window_scale":2.5,"browser_port":9001}}"#;
        let cfg: Config = serde_json::from_str(json).unwrap();
        assert_eq!(cfg.live.mode, LiveMode::Window, "同一节里的 mode 必须照读");
        assert_eq!(cfg.live.browser_port, 9001, "同一节里的端口必须照读");
    }

    #[test]
    fn atomic_save() {
        let dir = std::env::temp_dir().join("curseen_test_atomic");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let cfg = Config::default();
        let path = dir.join("config.json");
        let tmp = path.with_extension("json.tmp");
        let json = serde_json::to_string_pretty(&cfg).unwrap();
        fs::write(&tmp, &json).unwrap();
        fs::rename(&tmp, &path).unwrap();

        assert!(path.exists());
        assert!(!tmp.exists());
        let read: Config = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(read, cfg);
        let _ = fs::remove_dir_all(&dir);
    }

    // ── 耐久原子写（`write_durable`，设计总纲）─────────────────────────────
    //
    // 钩子是进程级的一次性注册，所以用静态计数器 + 静态返回值来"遥控"假实现；
    // 测试按 `--test-threads=1` 跑（开发指南第四节），不存在交错。

    static HOOK_CALLS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    static HOOK_OK: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
    static HOOK_DIR: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
    /// 这两个用例共用同一组全局钩子；并行跑会把调用计数叠加成 "2 != 1"。
    static TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn fake_dir_sync(dir: &Path) -> bool {
        HOOK_CALLS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        if let Ok(mut g) = HOOK_DIR.lock() {
            *g = Some(dir.to_string_lossy().into_owned());
        }
        HOOK_OK.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// 四步都要真的发生：内容逐字节一致、临时文件不留残骸、父目录被同步过。
    #[test]
    fn durable_write_syncs_file_and_dir() {
        let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join("curseen_test_durable");
        let _ = fs::remove_dir_all(&dir);
        let path = dir.join("config.json");

        set_dir_sync(fake_dir_sync);
        assert!(
            dir_sync_registered(),
            "钩子注册后必须可见（幂等：只保留先注册的）"
        );
        HOOK_OK.store(true, std::sync::atomic::Ordering::SeqCst);
        let before = HOOK_CALLS.load(std::sync::atomic::Ordering::SeqCst);

        let bytes = b"{\"hello\":\"world\"}";
        Config::write_durable(&dir, &path, bytes).unwrap();

        assert_eq!(fs::read(&path).unwrap(), bytes, "落盘内容必须逐字节一致");
        assert!(
            !path.with_extension("json.tmp").exists(),
            "临时文件必须已被 rename 掉，不能留在目录里"
        );
        assert_eq!(
            HOOK_CALLS.load(std::sync::atomic::Ordering::SeqCst),
            before + 1,
            "父目录 fsync 必须被调用一次"
        );
        let seen = HOOK_DIR.lock().unwrap().clone().unwrap_or_default();
        assert_eq!(
            std::path::Path::new(&seen),
            dir,
            "同步的必须是配置所在目录，不是别的路径"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    /// 目录 fsync 失败**不得**让保存失败——它是锦上添花的一步。
    #[test]
    fn durable_write_survives_dir_sync_failure() {
        let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join("curseen_test_durable_fail");
        let _ = fs::remove_dir_all(&dir);
        let path = dir.join("config.json");

        set_dir_sync(fake_dir_sync);
        HOOK_OK.store(false, std::sync::atomic::Ordering::SeqCst);

        Config::write_durable(&dir, &path, b"{\"a\":1}").unwrap();
        assert!(path.exists(), "目录 fsync 失败也必须留下完整的新文件");
        assert_eq!(fs::read(&path).unwrap(), b"{\"a\":1}");
        HOOK_OK.store(true, std::sync::atomic::Ordering::SeqCst);
        let _ = fs::remove_dir_all(&dir);
    }

    /// 错误要带路径与操作名：日志里只有 `io error: ...` 是没法排查的（设计总纲）。
    #[test]
    fn io_error_carries_path_and_op() {
        let e = CurSeenError::io_at("/tmp/config.json", "rename", std::io::Error::other("x"));
        let msg = e.to_string();
        assert!(msg.contains("rename"), "操作名要在消息里：{msg}");
        assert!(msg.contains("config.json"), "路径要在消息里：{msg}");
    }

    #[test]
    fn python_v1_compat() {
        let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/config_v1.json");
        let s = fs::read_to_string(&path).unwrap();
        let cfg: Config = serde_json::from_str(&s).unwrap();

        // trail 字段与预期一致
        assert_eq!(cfg.trail.cursor_outer, 60);
        assert_eq!(cfg.trail.cursor_color, "#ff000080");
        assert_eq!(cfg.trail.trail_effect, "pixie_dust");

        // key_display
        assert_eq!(cfg.key_display.placement, "bottom_right");
        assert_eq!(cfg.key_display.fade_delay, 10);
        assert_eq!(cfg.key_display.font_size, 16);

        // drawing.hotkeys
        assert_eq!(cfg.drawing.hotkeys.draw_hk_screen, "Alt+G");

        // drawing.pens
        assert_eq!(cfg.drawing.pens.len(), 3);
        assert_eq!(cfg.drawing.pens[0].width, 4);

        // general / global
        // 旧 v1 配置没有功能卡开关字段 → 各功能段默认全关
        assert!(!cfg.key_display.enabled);
        assert!(!cfg.drawing.enabled);
        assert!(!cfg.trail_module_active());
    }

    /// 贴图环容量的默认值在两处各写了一份字面量（config 在 core 层、不依赖 runtime），
    /// 这条测试锁住它们一致——否则改一处会让"面板显示 10、实际环是 5"。
    #[test]
    fn pin_ring_cap_matches_runtime_default() {
        assert_eq!(default_pin_ring_cap(), crate::runtime::snap::PIN_RING_CAP);
        assert_eq!(
            default_pin_ring_cap(),
            ScreenshotSettings::default().pin_ring_cap
        );
    }

    /// 新增的截图键必须**有默认值**：老配置文件里没有这些键，反序列化要能补齐，
    /// 且补齐后的值与"出厂默认"逐字段相等（否则面板首帧会误报"配置有改动"）。
    ///
    /// ★ 这里还钉住"被删掉的键不会被当成必填"——老配置里带着
    /// `hotkey_shot_last` / `save_dir` / `notify` 等已删除字段时，serde 默认忽略未知键，
    /// 反序列化必须照常成功（用户升级后不能因为配置里有旧键就起不来）。
    #[test]
    fn screenshot_settings_backfill_matches_factory_default() {
        let partial: ScreenshotSettings = serde_json::from_str("{}").expect("空对象应能反序列化");
        assert_eq!(partial, ScreenshotSettings::default());
        // ★ 起三把快捷键出厂留空（用户口径），补默认也一样是空串。
        assert!(partial.hotkey.is_empty());
        assert!(partial.hotkey_pin.is_empty());
        assert!(partial.hotkey_pin_clipboard.is_empty());
        assert_eq!(partial.pin_ring_cap, 10);
    }

    /// 旧配置（含已删除的键）必须还能读：未知键被忽略，不报错、不影响其余字段。
    #[test]
    fn legacy_keys_of_removed_features_are_ignored_on_load() {
        let legacy = r#"{
            "hotkey": "Alt+S",
            "hotkey_shot_last": "Alt+Shift+S",
            "pin_hover_outline": true,
            "clipboard_poll": false,
            "save_dir": "D:/shots",
            "copy_to_clipboard": false,
            "notify": false,
            "pin_ring_cap": 5
        }"#;
        let s: ScreenshotSettings = serde_json::from_str(legacy).expect("旧配置应能读");
        assert_eq!(s.hotkey, "Alt+S");
        assert_eq!(s.pin_ring_cap, 5, "保留字段仍按配置值生效");
        // 已删除的键被忽略、其余缺项补出厂默认——整结构逐字段核对，避免"少了一个键
        // 就整段回落默认"这种静默降级。
        assert_eq!(
            s,
            ScreenshotSettings {
                enabled: false,
                hotkey: "Alt+S".into(),
                hotkey_pin: default_hk_screenshot_pin(),
                hotkey_pin_clipboard: default_hk_pin_clipboard(),
                hotkey_scroll: default_hk_scroll(),
                hotkey_scroll_wide: default_hk_scroll_wide(),
                pin_ring_cap: 5,
                border_mode: "none".into(),
                border_color: "#000000".into(),
                border_color_outer: "#FFFFFF".into(),
            }
        );
    }

    /// ★ 鼠标穿透默认开是有意的取舍：104 键铺开要占近千像素宽，默认把这么大一块的鼠标
    /// 事件吃掉太具侵入性；要"点键盘输入"就取消勾选（能力一直在，只是默认不接管鼠标）。
    ///
    /// 「窗口行为」里的总在最上 / 全屏避让已上移为**全局** `Config::overlay`（勾一次对
    /// 所有功能生效），不再属于虚拟键盘 —— 见 [`OverlaySettings::default`]。
    #[test]
    fn vk_window_behaviour_defaults() {
        let vk = VirtualKeyboardSettings::default();
        assert!(vk.click_through, "鼠标穿透默认开");
        let overlay = OverlaySettings::default();
        assert!(overlay.always_on_top, "总在最上默认开");
        assert!(
            !overlay.avoid_fullscreen,
            "全屏避让默认关（屏幕工具默认盖住全屏）"
        );
    }

    /// ★ 出厂的键帽大小要落在面板量程内 —— 否则滑块初值被 clamp 到边界，
    /// 面板显示的数与真正生效的数不一致（出厂 34 卡在量程之外就是这么来的）。
    /// 量程由用户定为 10~80（见 `vk_config::Bind::preset_range`）。
    #[test]
    fn vk_factory_key_size_is_a_usable_size() {
        let vk = VirtualKeyboardSettings::default();
        assert!(
            vk.key_size >= 10 && vk.key_size <= 80,
            "出厂键帽大小 {} 应在 10~80（1u 的逻辑像素）内",
            vk.key_size
        );
    }

    /// ★ 回归锁（用户定档）：虚拟键盘出厂那一整组值。
    ///
    /// 这一组是"打开就用、不用调"的观感，散在十来个 `default_vk_*` 函数里，
    /// 改一处就会悄悄偏离定档 —— 逐项钉住，谁改谁知道。
    ///
    /// ★ 圆角必须**同时**钉 `assets/Keyboard/styles/curseen_default.style.json`
    /// 的 `tokens.radius`（圆角归风格，见 `default_vk_corner_radius`），
    /// 只改一处等于没改。
    #[test]
    fn vk_factory_preset_is_the_user_approved_one() {
        let vk = VirtualKeyboardSettings::default();
        assert_eq!(vk.placement, "bottom_right", "位置：右下");
        assert_eq!(vk.right_offset, 0.5, "水平偏移 0.5%");
        assert_eq!(vk.bottom_offset, 5.0, "垂直偏移 5%");
        assert!(vk.click_through, "鼠标穿透：选择");
        assert_eq!(vk.key_size, 32, "键帽大小 32");
        assert_eq!(vk.gap, 0, "键间空隙 0");
        assert_eq!(vk.corner_radius, 0, "圆角 0（直角）");
        assert_eq!(vk.opacity, 1.0, "不透明度 1");
        assert!(vk.highlight, "按键高亮默认开启");
        assert_eq!(vk.font_size, 14, "字号 14");
        // 数组是 [R,G,B,A]，与十六进制串一一对应（口径见 `core::color`）。
        assert_eq!(vk.key_color, [0, 0, 0, 0xBF], "键帽色 #000000BF");
        assert_eq!(vk.press_color, [0, 0, 255, 0xBF], "按下色 #0000FFBF");
        assert_eq!(vk.border_color, [0, 255, 255, 0xBF], "描边色 #00FFFFBF");
        assert_eq!(vk.text_color, [255, 255, 0, 255], "文字色 #FFFF00");
    }
}
