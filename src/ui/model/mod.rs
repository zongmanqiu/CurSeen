//! 控制面板的绑定模型：每个控件一个 windui `Signal`（Copy 句柄）。
//!
//! 面板打开时由 [`PanelModel::from_config`] 用当前 `Config` 初始化全部信号，并把模型交给
//! `Runtime`；此后覆盖层每帧调 [`PanelModel::apply_to`] 把信号 diff 回 `Config`（改了才写、
//! 才 bump `config_version` 让各模块重新同步），并按防抖落盘。
//!
//! 之所以走"每帧 diff"而不是逐个控件挂回调：`Element::slider / dropdown / color_picker`
//! 只更新绑定的 `Signal`，**不暴露 `on_change`**。diff 是唯一能覆盖全部控件形态的做法，
//! 也顺带让"改哪个写哪个"变得天然（没变的字段原样保留）。

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

#[cfg(test)]
use serde_json::json;
use serde_json::Value;
use windui::geometry::Color;
use windui::prelude::*;

use crate::core::config::Config;

// ─── 拆分（纯移动）───
mod apply;
mod fromcfg;
mod helpers;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_more;
use crate::modules::virtual_keyboard::layout::SchemeEntry;
use crate::modules::virtual_keyboard::vk_config::{ControlDef, ControlKind, ControlOwner};
use crate::platform::audio_capture::DefaultDevice;
use crate::scripting::ParamDef;
use crate::ui::effects::EffectCatalog;
use crate::ui::sfx::SoundCatalog;
pub(crate) use helpers::*;
pub use helpers::{
    EffectParamCell, RippleKeySignals, SoundKeySignals, VkControlItem, VkControlSignal,
    VkGroupControls, VkSchemeControls, BUTTON_KEYS, DISPLAY_MODES, DISPLAY_MODES_LABELS,
    PEN_STYLES, PEN_STYLES_LABELS, PLACEMENTS, PLACEMENTS_LABELS, RIPPLE_KEYS,
};

/// 击键音效脚本目录（`assets/lua` 里 `role="keysound"` 的脚本）。
///
/// 迁移到统一 Lua 框架后不再扫 `assets/KeySounds/`，而是复用统一注册表里
/// `role="keysound"` 的脚本：下拉显示名 = 脚本 `name`，id = 相对 `assets/lua/`
/// 的相对路径（含子目录），schema 仍由 `LuaExtRegistry` 解析。
#[derive(Clone)]
pub struct KeysoundCatalog {
    /// 与 `names` 同序的配置 id（脚本相对路径）。
    ids: Rc<RefCell<Vec<String>>>,
    /// 显示名（脚本 `name`），绑到下拉控件。
    pub names: Signal<Vec<String>>,
    /// 每个 id 的参数声明（供动态 UI）。
    schemas: Rc<RefCell<HashMap<String, Vec<ParamDef>>>>,
}

impl KeysoundCatalog {
    /// 扫 `assets/lua` 中 `role="keysound"` 的脚本。
    pub fn from_lua() -> Self {
        let mut reg =
            crate::scripting::registry_ext::LuaExtRegistry::new(&crate::core::paths::lua_ext_dir());
        reg.scan();
        let mut ids = Vec::new();
        let mut names = Vec::new();
        let mut schemas = HashMap::new();
        for s in reg.role_of("keysound") {
            ids.push(s.id.clone());
            names.push(s.name.clone());
            schemas.insert(s.id.clone(), s.params.clone());
        }
        Self {
            ids: Rc::new(RefCell::new(ids)),
            names: signal(names),
            schemas: Rc::new(RefCell::new(schemas)),
        }
    }

    /// 重扫 `assets/lua` 里 `role="keysound"` 的脚本，并把新名字推给信号。
    pub fn refresh(&self) {
        let mut reg =
            crate::scripting::registry_ext::LuaExtRegistry::new(&crate::core::paths::lua_ext_dir());
        reg.scan();
        let mut ids = Vec::new();
        let mut names = Vec::new();
        let mut schemas = HashMap::new();
        for s in reg.role_of("keysound") {
            ids.push(s.id.clone());
            names.push(s.name.clone());
            schemas.insert(s.id.clone(), s.params.clone());
        }
        *self.ids.borrow_mut() = ids;
        *self.schemas.borrow_mut() = schemas;
        self.names.set(names);
    }

    /// 显示名下标 → 配置 id。越界时回退到第一个（保证永远写得出合法 id）。
    pub fn id_at(&self, idx: usize) -> String {
        self.ids.borrow().get(idx).cloned().unwrap_or_default()
    }

    /// 配置 id → 显示名下标。未知 id 回退 0。
    pub fn index_of(&self, id: &str) -> usize {
        self.ids.borrow().iter().position(|x| x == id).unwrap_or(0)
    }

    /// 取某脚本的参数声明（按 id）。不存在返回空。
    pub fn schema_for(&self, id: &str) -> Vec<ParamDef> {
        self.schemas.borrow().get(id).cloned().unwrap_or_default()
    }
}

// ─── 模型 ───

/// 快捷键捕获框对应的目标字段。
///
/// 点击某个快捷键框进入捕获态时，`Runtime` 据它把按下的按键写回正确的信号。必须是 `Copy`：
/// 捕获态存在 `Signal<Option<HotkeyField>>` 里，而 `Signal::get` 要求 `T: Clone`。字段与
/// `hk_*` 信号（外加面板快捷键的 `panel_hotkey`）一一对应（见 [`PanelModel::hotkey_signal`]）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HotkeyField {
    Screen,
    White,
    Pen1,
    Pen2,
    Pen3,
    // ── 以下工具项的顺序 = [`crate::core::hotkeys::DRAW_TOOL_ORDER`]（工具栏按钮序）──
    Line,
    Arrow,
    Rect,
    Ellipse,
    Text,
    /// ★ 序号贴纸（新增，出厂**留空**）：切到「序号」工具，点一下盖一个
    /// 带编号的圈。留空 = 停用（与其余各键的"空串即停用"同口径）。
    Stamp,
    /// 马赛克（新增，出厂 `0`）。
    Mosaic,
    Eraser,
    /// 截图与贴图。
    Shot,
    /// ★ 截图并贴图。
    ShotPin,
    /// ★ 贴图（剪贴板内容钉到桌面）。
    PinClip,
    /// ★ 长截图快捷键（开始 / 结束一键开关；空串 = 停用）。受「截图与贴图」卡总开关管辖。
    ShotScroll,
    /// ★ 宽截图（向右滚）。
    ShotScrollWide,
    /// 视频录制（开始 / 停止一键开关）。
    Record,
    /// GIF 录制快捷键（开始 / 停止一键开关）。
    Gif,
    /// ★ GIF 裁剪快捷键（独立打开裁剪窗）。
    Trim,
    /// ★ 选区录屏快捷键（复用 GIF 选框，框好后直接倒计时录这块区域；空串 = 停用）。
    RecordRegion,
    /// ★ MP4 时间裁剪快捷键（打开最近一次录像的裁剪窗；空串 = 停用）。
    RecordTrim,
    /// ★ 纯录音快捷键（M4A，开始 / 停止一键开关，#3；空串 = 停用）。
    RecordAudio,
    /// 计时器开始 / 停止一键开关。
    Timer,
    /// 全屏放大开始 / 停止一键开关。
    FullscreenZoom,
    /// 画中画放大开始 / 停止一键开关（新增，出厂留空）。
    PipToggle,
    /// 呼出便签（空串 = 停用）。
    Sticky,
    /// 呼出剪贴板历史面板（空串 = 停用）。
    Clipboard,
    /// 显示/隐藏控制面板（空串 = 停用）。 起并入快捷键捕获体系：设置页的
    /// 「快捷键」集合要求所有快捷键同一形状（点击捕获框），面板快捷键不再用文本框特例——
    /// 捕获期间信号先被清空、经 `apply_to` 落到配置后，旧面板快捷键当帧起就不再触发，
    /// 不会出现"捕获时按旧键把面板藏了"的竞态。
    Panel,
}

impl HotkeyField {
    /// 本字段的快捷键是否允许是**裸键**（无修饰键）。
    ///
    /// 只有标注态内的**工具切换键**允许：它们在 `DrawingModule::handle_key` 里匹配、
    /// 且 `is_drawing()` 门控（标注没开根本不生效），打字时按不到，出厂默认就是
    /// `1`..`9`/`0`。其余字段全部是**全局语义**（标注 toggle、截图、录制、贴图、
    /// 便签、剪贴板、计时器、放大镜、面板），裸键会在用户打字时每一次按下都触发，
    /// 一律不允许——捕获时由 `Runtime::try_capture_hotkey` 依此拒绝（判据本体是
    /// `core::hotkeys::global_safe`：带修饰键放行，裸键须落在 F 键区等白名单）。
    pub fn allows_bare_key(self) -> bool {
        matches!(
            self,
            HotkeyField::Pen1
                | HotkeyField::Pen2
                | HotkeyField::Pen3
                | HotkeyField::Line
                | HotkeyField::Arrow
                | HotkeyField::Rect
                | HotkeyField::Ellipse
                | HotkeyField::Text
                | HotkeyField::Stamp
                | HotkeyField::Mosaic
                | HotkeyField::Eraser
        )
    }
}

/// 脚本热键的捕获目标（`type = "hotkey"` 参数）。
///
/// 与固定字段那套（[`HotkeyField`] + `hotkey_capture`）并行：固定字段的回写信号是
/// 编译期一一对应的 `hk_*`，而脚本参数的 sig 是运行期随单元重建的——捕获态里
/// 直接带上目标信号，`Runtime::try_capture_hotkey` 据此写回。
///
/// ★ 判等只带 sig 一个字段：windui `Signal` 自带 `PartialEq`（槽位 + 代次），同一
/// 参数单元的 sig 两份句柄必等——互斥清理据此跳过"正在写新值的自己"。
/// 参数单元整批重建（换脚本/重开面板）后旧 sig 槽位回收、代次递增，旧捕获态
/// 的句柄不会再与任何新单元相等，往里 set 是无害空操作；捕获态本身随面板模型
/// 生命周期走（面板关闭即整模型销毁），不会跨面板残留。
#[derive(Clone, PartialEq)]
pub struct ScriptHotkeyCap {
    /// 回写目标信号（捕获完成后写入规范化按键串）。
    pub sig: Signal<String>,
}

/// 音频「来源」下拉的三态下标契约：**0 = 关闭，1 = 跟随系统默认，2.. = 设备列表[i-2]**。
///
/// ★ 这三个常量 + 下面两个换算函数是初始化 / 保存两处**唯一**的解释处。偏移量一旦散在
/// 各处手算（旧实现是 `i - 1`），就会出现"面板显示 3 号设备、存进去的却是 2 号"——
/// 这种错位不报任何错，只会在录完之后才发现声音来自错误的设备。
/// 纯下标算术，不碰 UI 也不碰配置，故可直接单测（见 `tests_more::audio_source_index_roundtrips`）。
pub const AUDIO_SRC_OFF: usize = 0;
pub const AUDIO_SRC_DEFAULT: usize = 1;
pub const AUDIO_SRC_DEVICE_BASE: usize = 2;

/// 把配置里指定的设备补进下拉列表（枚举不到就追加到末尾）。
///
/// 不做这一步的话，"拔掉的麦克风"会在下拉里变成「关闭」，用户顺手保存就把设置弄丢了。
fn keep_configured_device(devices: &mut Vec<String>, configured: &str) {
    if !configured.is_empty() && !devices.iter().any(|d| d == configured) {
        devices.push(configured.to_string());
    }
}

/// 把"当前默认设备"从下拉列表里剔掉，列表只留**可显式钉死**的其它设备。
///
/// ★ 必须排在 [`keep_configured_device`] **之后**：配置里钉的若正好是当前默认，
/// 先剔再补会把刚补进去的那台又留下，等于白做。
///
/// 剔掉之后，[`source_index`] 对"配置里就是那台默认设备"会自然落回
/// [`AUDIO_SRC_DEFAULT`]（找不到 → `unwrap_or`）—— 这正是想要的：界面显示「默认 (…)」，
/// 也顺带把配置归一成"跟随默认"，将来换耳机时不会再把声音钉死在旧设备上。
fn drop_default_device(devices: &mut Vec<String>, default: Option<&DefaultDevice>) {
    if let Some(d) = default {
        devices.retain(|x| !x.eq_ignore_ascii_case(&d.full));
    }
}

/// 三态来源 → 下拉下标（`None`→关闭；`Some("")`→默认；`Some(名)`→该设备，找不到回落默认）。
fn source_index(src: Option<&str>, devices: &[String]) -> usize {
    match src {
        None => AUDIO_SRC_OFF,
        Some("") => AUDIO_SRC_DEFAULT,
        Some(name) => devices
            .iter()
            .position(|d| d == name)
            .map(|i| i + AUDIO_SRC_DEVICE_BASE)
            .unwrap_or(AUDIO_SRC_DEFAULT),
    }
}

/// 下拉下标 → 三态来源（写配置用）。越界按「默认」处理，绝不写出非法状态。
fn source_from_index(idx: usize, devices: &[String]) -> Option<&str> {
    match idx {
        AUDIO_SRC_OFF => None,
        AUDIO_SRC_DEFAULT => Some(""),
        _ => devices
            .get(idx.saturating_sub(AUDIO_SRC_DEVICE_BASE))
            .map(|s| s.as_str())
            .or(Some("")),
    }
}

/// 包卡里的一个可选子脚本。
///
/// 包卡（`scripts/<Pack>/`）把目录里的直接 `.lua` 聚合成一张卡；下拉项只带
/// 展示/参数/宿主所需的最小信息，真正的脚本仍由 `CompanionHost` 按 `id` 加载。
#[derive(Clone)]
pub struct LuaPackEffect {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub params: Vec<crate::scripting::ParamDef>,
}

/// 包卡标题栏下拉的状态。
///
/// `current` 是**上一次已重建参数**的子脚本 id；`apply_to` 每帧对比 `selected`，
/// 发现切换时重填 `card.params`。这样 UI 不必给下拉挂额外回调，沿用现有
/// `host_signal` 的参数重建机制。
#[derive(Clone)]
pub struct LuaExtSelector {
    pub names: Signal<Vec<String>>,
    pub selected: Signal<usize>,
    pub effects: Rc<RefCell<Vec<LuaPackEffect>>>,
    pub current: Rc<RefCell<String>>,
    /// 出厂默认子脚本 id；下拉停在它上面时 `pack_selected` 不落盘（保持零冗余）。
    pub default_id: String,
}

/// 脚本页（原 Lua 页）一张脚本卡片：标题 = `name`，正文 = description + schema 参数，独立折叠态。
///
/// 每脚本一张卡（不再有下拉/运行按钮）：`expanded` 持久化到 `config.ui.expanded["lua.<id>"]`，
/// 参数写回 `config.lua_ext.params[id]`。
///
/// ★ 标题开关起**所有 role 都有**（用户口径：`scripts/` 下每个脚本都要能
/// 开关）。语义随 role 走，但控件形状一致：
/// - `composite`：开关 = **运行**（常驻实例，写 `composite_active`）；
/// - `image`：开关 = **贴图右键「脚本」里这一条是否出现**（写 `image_active`）。
///
/// 两种都是"勾了就有可见/可运行的效果"，不是装饰——这是那句"没有副作用
/// 就不许画控件"的同一把尺子，只是结论翻了个面：给手动动作配一个只管入口的开关，
/// 正是用户要的开关。
///
/// `role` 供页面决定开关语义（`role_is_active` 的唯一入口）。挂载点由目录决定，
/// 不在卡片上带任何归属字段。
#[derive(Clone)]
pub struct LuaExtCard {
    pub id: String,
    pub name: String,
    pub description: String,
    pub role: String,
    /// 脚本顶层 `kind`（`cursor` 等）；包卡为 `pack`。
    pub kind: String,
    /// 脚本页分组（`mouse`/`picture`/`text`/`ai`/…）；空 = 老脚本不分类。
    pub category: String,
    pub expanded: Signal<bool>,
    /// 标题左侧的开关信号。初值 = [`crate::core::config::LuaExtSettings::role_is_active`]，
    /// 写回 `set_role_active`——**按 `role` 落到对应的列表**，调用方不必自己 match。
    pub toggle: Signal<bool>,
    pub params: Signal<Vec<EffectParamCell>>,
    /// `Some` = 包卡（一张卡聚合 `scripts/<Pack>/` 下多个子脚本）；`None` = 普通单脚本卡。
    pub selector: Option<LuaExtSelector>,
}

impl LuaExtCard {
    /// 该卡片在 `config.ui.expanded` 里的持久化键（id 是相对路径，不与 `CARD_IDS` 冲突）。
    pub fn expanded_key(&self) -> String {
        format!("lua.{}", self.id)
    }

    /// 这张卡是否属于「脚本开关」集合卡与脚本页的**共同收录范围**：
    /// 只收 `scripts/` 目录，排除 `keysound`（键盘页「击键音效」卡专属）与
    /// `kind="cursor"`（光标皮肤由鼠标页悬浮标下拉承接，走静止 0fps 的 HoverDot 通道）。
    /// MouseTrail/HoverDot/ClickFx 下的特效脚本由鼠标页三个专属下拉承接，同样不在内。
    ///
    /// ★ 唯一判定入口：脚本页（`ui::pages::lua`）出卡与设置页「功能开关」卡里的
    /// 「脚本开关」段 **必须**走它——两处各自手写谓词就会慢慢走偏（一边收录一边漏）。
    pub fn is_script_card(&self) -> bool {
        self.id.starts_with("scripts/")
            && self.role.as_str() != "keysound"
            && self.kind.as_str() != "cursor"
    }
}

/// `scripts/<Pack>/<effect>` → `Some("scripts/<Pack>")`；其余（顶层单脚本）→ `None`。
///
/// ★ 包内脚本按“前两段路径”聚合，不要求额外的 `pack.json`；目录本身就是卡。
fn pack_id_of(id: &str) -> Option<String> {
    let mut parts = id.split('/');
    let root = parts.next()?;
    let pack = parts.next()?;
    if root != "scripts" || pack.is_empty() {
        return None;
    }
    parts.next()?;
    Some(format!("scripts/{pack}"))
}

/// 包下拉里的类别中文名（只给重名项做消歧后缀）。
fn pack_kind_label(kind: &str) -> &'static str {
    match kind {
        "cursor" => "光标",
        "trail" => "拖尾",
        "click" => "点击",
        "hover" => "悬浮",
        "scroll" => "滚轮",
        "hold" => "长按",
        _ => "其他",
    }
}

/// 读包根的 `pack.json`（可选）。只做元数据/顺序/默认项，不参与权限或加载路径。
fn read_pack_meta(dir: &std::path::Path, pack_id: &str) -> Option<serde_json::Value> {
    let name = pack_id.strip_prefix("scripts/")?;
    if name.is_empty() || name.contains('/') {
        return None;
    }
    let path = dir.join("scripts").join(name).join("pack.json");
    let text = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&text).ok()
}

/// 普通单脚本卡（非包）。保持原有行为：一脚本一卡、无下拉。
fn single_lua_card(
    cfg: &crate::core::config::Config,
    s: &crate::scripting::ExtSchema,
) -> LuaExtCard {
    let stored = cfg.lua_ext.params.get(&s.id).cloned().unwrap_or_default();
    let cells = s
        .params
        .iter()
        .map(|p| cell_from_param(p, &stored))
        .collect();
    let expanded = cfg
        .ui
        .expanded
        .get(&format!("lua.{}", s.id))
        .copied()
        .unwrap_or(false);
    LuaExtCard {
        id: s.id.clone(),
        name: s.name.clone(),
        description: s.description.clone(),
        role: s.role.clone(),
        kind: s.kind.clone(),
        category: s.category.clone(),
        expanded: signal(expanded),
        toggle: signal(cfg.lua_ext.role_is_active(&s.role, &s.id)),
        params: signal(cells),
        selector: None,
    }
}

/// 工作文件夹「自动清理」的阈值表（**天**；0 = 永不）——单一来源，
/// 下拉显示名（[`TEMP_CLEANUP_LABELS`]，同序）、`from_config`（天数→下标）、
/// `apply_to`（下标→天数写回 `config.general.temp_cleanup_days`）三处共用。
pub const TEMP_CLEANUP_DAYS: [u32; 4] = [0, 7, 30, 180];
/// 「自动清理」下拉的显示名（与 [`TEMP_CLEANUP_DAYS`] 同序）。
pub const TEMP_CLEANUP_LABELS: [&str; 4] = ["永不", "7天之前", "30天之前", "180天之前"];

/// 键盘桌宠 6 种官方眼状态（DDNet 0.6 图集第 3 行第 2..7 列）。
/// UI 下拉显示名 / `config.keyboard_pet.expression` 字符串互转共用，与
/// `modules::keyboard_pet` 的 `ORDER` 同序。
pub const KBPET_EYE_STATES: [&str; 6] = ["normal", "happy", "surprise", "angry", "pain", "dead"];
pub const KBPET_EYE_LABELS: [&str; 6] = ["普通", "开心", "惊讶", "愤怒", "痛苦", "闭眼"];

/// 键盘桌宠「鼠标反应」三档下拉的显示名（与 `MouseReactionMode::ALL` 同序：
/// HandOnly / GazeOnPress / Full）。`from_config` 用 `index()`、`apply_to` 用
/// `from_index()`，两侧共用同一份枚举顺序。
pub const KBPET_MOUSE_REACTION_LABELS: [&str; 3] = ["仅手部跟随", "按键时注视", "完整反应"];
/// 键盘桌宠「气泡位置」三档下拉的显示名（与 `BubblePlacement::ALL` 同序：
/// 右侧竖排[默认] / 左侧竖排 / 下方横排[桌布外的预留横排]）。
pub const KBPET_BUBBLE_PLACEMENT_LABELS: [&str; 3] = ["右侧竖排", "左侧竖排", "下方横排"];

/// 面板全部控件的信号集合。
#[derive(Clone)]
pub struct PanelModel {
    // 效果目录（2.0 起只剩 Lua 目录，无内置注册表，见 `ui::effects` 头注）：下拉选项与 id 映射都从这里来。
    pub catalog: EffectCatalog,

    // ── 设置页 · 工作文件夹 ──
    /// 自动清理下拉下标（指向 [`TEMP_CLEANUP_DAYS`]；0 = 永不）。
    pub temp_cleanup: Signal<usize>,

    // ── 虚拟键盘 · 直播捕获（UI 挂在键盘页 vk 卡「直播捕获」子卡）──
    /// 键盘画在哪（写 `config.live.mode`）：0 桌面 / 1 独立窗口 / 2 浏览器源。
    /// ★ 三选一而不是三个开关：同一份键盘只出现在一个表面上，互斥关系由这一格承担。
    pub live_mode: Signal<usize>,
    /// 抠图底色（写 `config.live.bg`，alpha 一律钉 255——窗口捕获不吃透明）。
    pub live_bg: Signal<Color>,
    /// 浏览器源**实际**地址（「复制地址」按钮读它）。★ 必须是信号：首选端口被占时
    /// 服务会顺延（`web_out` 的端口回退），始值只是配置里的首选，服务起来后由
    /// 运行时回灌真实地址。**必须带 `http://`**——直播姬会自动补 https，补成 https
    /// 后页面直接加载失败（真机实测）。
    pub live_url: Signal<String>,
    /// 浏览器源帧尺寸（只读展示，如 `1484 × 396`）。**这一格的数字就是直播软件里
    /// 「浏览器源」该填的宽高**——填对了键盘正好铺满，不用自己量。随键盘方案/键帽尺寸
    /// 实时更新（帧尺寸一变，发布路径回灌这里）。
    pub live_out_size: Signal<String>,

    // ── 设置页 · 录制提示 ──
    /// ★ 录制倒计时桌面横幅（录屏/GIF/录音共用一个开关，用户拍板：
    /// 提示文案全功能统一「即将开始 N」+ 可关）。写 `config.general.show_countdown`。
    pub show_countdown: Signal<bool>,

    // ── 设置页 · 系统 ──
    /// 管理员权限启动勾选（写 `config.general.admin_launch`；**下次启动**生效，
    /// 由 `main.rs` 启动分支消费）。
    pub admin_launch: Signal<bool>,

    // ── 鼠标特效 · 拖尾 ──
    /// 拖尾总开关（写 `trail.trail_enabled`；`global.enabled_trail` 已随 2.0 开关合并删除，见 `core::config::persist` 历史注）。
    pub trail_enabled: Signal<bool>,
    /// 效果下标（指向 `catalog`）。
    pub trail_effect: Signal<usize>,
    /// 当前选中特效的参数 UI 单元。选中特效变化时由 `apply_to` 整批重建（经 `host_signal`）。
    pub effect_params: Signal<Vec<EffectParamCell>>,
    /// 上一帧生效的特效 id，用于检测"选中的特效变了"以触发参数单元重建。
    last_effect: Rc<RefCell<String>>,

    // ── 鼠标特效 · 悬浮标 ──
    pub hover_enabled: Signal<bool>,
    /// 悬浮标类型下拉下标（指向 `hover_catalog`）。
    pub hover_type: Signal<usize>,
    /// 当前选中悬浮标脚本的参数 UI 单元（换类型时由 `apply_to` 整批重建）。
    pub hover_params: Signal<Vec<EffectParamCell>>,
    /// 上一帧生效的悬浮标脚本 id（检测"选中变了"以触发参数单元重建）。
    pub last_hover_type: Rc<RefCell<String>>,
    pub hover_image: Signal<String>,
    /// 悬浮标脚本目录（`assets/lua/HoverDot/` 裸 stem + 官方包 `kind="cursor"` 完整路径 id）。
    pub hover_catalog: EffectCatalog,

    // ── 鼠标特效 · 点击效果（单卡：总开关 + 五键平铺「关闭/效果」+ 每键参数段）──
    pub ripple: Vec<RippleKeySignals>,
    /// 点击效果效果目录（`assets/lua/ClickFx`）扫描结果：**下拉 + schema 都只从这里来**。
    /// 每个效果就是一个 `.lua`，所以这就是"全部样式"（内置的四个也不例外）。
    pub clickfx_catalog: EffectCatalog,
    /// ★ 效果下拉的数据源：**首项「关闭」+** `clickfx_catalog.display_names()`。
    /// 下标契约见 [`RippleKeySignals::combo`]（0=关闭）。用信号：`assets/` 变化时
    /// 目录监听会重扫并换掉整张表，面板不重开也能选到新效果。
    pub ripple_choices: Signal<Vec<String>>,

    // ── 鼠标特效 · 点击声音（单卡：总开关 + 共享音量 + 每键「关闭/文件」）──
    pub sound: Vec<SoundKeySignals>,
    /// 声音目录（`assets/Sounds`）扫描结果：下拉只从这里来，用户丢个 `.wav` 就能选。
    pub sound_catalog: SoundCatalog,
    /// ★ 声音下拉的数据源：**首项「关闭」+** 目录文件名（带扩展名显示）。下标契约
    /// 同 [`SoundKeySignals::combo`]。同样是信号：`assets/Sounds` 变了就换表。
    pub sound_choices: Signal<Vec<String>>,
    /// ★ 五键**共享音量**（0..=100，滑条装比例、配置装真实量纲）。
    ///
    /// 单卡化：每键音量是过度细分（1.0 本就是全局音量），收成一行；
    /// `apply_to` 把它写进五键绑定 + `trail.sound_volume`（保持 legacy 字段同步，
    /// 不再 stale）。初值取「第一个启用键的音量」，全关时取 `trail.sound_volume`。
    pub sound_volume: Signal<f32>,
    pub sound_volume_text: Signal<String>,
    /// ★ 点击效果卡总开关（→ `trail.ripple_enabled`，AND 闸）。
    pub ripple_master: Signal<bool>,
    /// ★ 点击声音卡总开关（→ `trail.sound_enabled`，AND 闸）。
    pub sound_master: Signal<bool>,

    // ── Lua 扩展页签 ──
    /// Lua 每脚本一张卡（`assets/lua` 全部脚本，递归扫），顺序 = 注册表字典序。
    /// 脚本页的卡片表（单脚本卡 + 包卡）。**信号**而不是普通字段：刷新
    /// 入口是目录监听（`Runtime::refresh_assets_if_changed`），换整张表而面板不重建，
    /// `Element::host_signal` 订阅的就是它。
    /// 其它读者（`apply_to` 的参数 diff、设置页的镜像）一律 `.get()` 拿当前值。
    pub lua_ext_cards: Signal<Vec<LuaExtCard>>,

    // ── 面板卡片展开态（纯界面状态，但同样落盘）──
    /// 键 = [`crate::core::config::CARD_IDS`]，值 = 该卡的展开信号。
    ///
    /// ★ **每张卡一个独立信号**。这里绝不能写成 `[signal(v); N]`——数组重复语法
    /// 只求值一次，N 张卡会共用同一个句柄，表现就是"点一个全部展开"（真实事故）。
    /// 出厂默认见 `core::config::default_card_expanded`（一律收起）。
    pub card_expanded: BTreeMap<&'static str, Signal<bool>>,
    /// `card_expanded` 查不到时的兜底信号。正常路径不会走到（`CARD_IDS` 全量播种），
    /// 存一个真信号只是为了让 [`PanelModel::expand`] 不必返回 `Option`（本项目禁 panic）。
    no_expand: Signal<bool>,

    // ── 击键回显 ──
    pub placement: Signal<usize>,
    /// ☆ 收敛：四根偏移→两根（水平/垂直，与画中画放大同型）。
    /// 字段保留全部四个（落盘结构不动，老配置自然兼容）：
    /// 水平偏移驱动 left/right 中被方位选中的那根，垂直驱动 top/bottom 中的那根；
    /// 另一侧恒为 0。面板上只露两根。
    pub offset_top: Signal<f32>,
    pub offset_bottom: Signal<f32>,
    pub offset_left: Signal<f32>,
    pub offset_right: Signal<f32>,
    /// 镜像文本：与左边的滑条信号绑同一份配置，
    /// 在 `apply_to` 经 [`slider_pair_sync`] 对账。下方各滑条字段同款，不再重复注释。
    pub offset_left_text: Signal<String>,
    pub offset_bottom_text: Signal<String>,
    pub popup_width: Signal<f32>,
    pub popup_width_text: Signal<String>,
    pub key_opacity: Signal<f32>,
    pub key_opacity_text: Signal<String>,
    pub fade_delay: Signal<f32>,
    pub fade_delay_text: Signal<String>,
    pub merge_interval: Signal<f32>,
    pub merge_interval_text: Signal<String>,
    pub font_size: Signal<f32>,
    pub font_size_text: Signal<String>,
    pub color_font: Signal<Color>,
    pub color_fun: Signal<Color>,
    pub color_symbol: Signal<Color>,
    pub color_bg: Signal<Color>,
    pub display_mode: Signal<usize>,

    // ── 屏幕标注 ──
    pub pen1_color: Signal<Color>,
    pub pen1_width: Signal<f32>,
    pub pen1_width_text: Signal<String>,
    pub pen1_style: Signal<usize>,
    pub pen2_color: Signal<Color>,
    pub pen2_width: Signal<f32>,
    pub pen2_width_text: Signal<String>,
    pub pen2_style: Signal<usize>,
    pub pen3_color: Signal<Color>,
    pub pen3_width: Signal<f32>,
    pub pen3_width_text: Signal<String>,
    pub pen3_style: Signal<usize>,
    pub hk_screen: Signal<String>,
    pub hk_white: Signal<String>,
    pub hk_pen1: Signal<String>,
    pub hk_pen2: Signal<String>,
    pub hk_pen3: Signal<String>,
    pub hk_eraser: Signal<String>,
    pub hk_line: Signal<String>,
    pub hk_arrow: Signal<String>,
    pub hk_rect: Signal<String>,
    pub hk_ellipse: Signal<String>,
    pub hk_text: Signal<String>,
    pub hk_mosaic: Signal<String>,
    /// 序号贴纸键（= 屏幕页「快捷键」子卡那一行标签「序号」，空串 = 停用）。
    ///
    /// ★ 新增：序号工具此前只有工具栏图标一个入口。
    pub hk_stamp: Signal<String>,
    /// 截图键（= 屏幕页那一行标签「截图」，空串 = 停用）。
    pub hk_shot: Signal<String>,
    /// ★ 截图后贴图键（= 屏幕页那一行标签「截图后贴图」，空串 = 停用）。
    pub hk_shot_pin: Signal<String>,
    /// ★ 贴图键（= 屏幕页那一行标签「贴图」，空串 = 停用）。
    pub hk_pin_clipboard: Signal<String>,
    /// ★ 长截图键（= 屏幕页那一行标签「长截图」；**开始 / 结束**一键开关；空串 = 停用）。
    pub hk_shot_scroll: Signal<String>,
    /// ★ 宽截图键（= 屏幕页那一行标签「宽截图」，空串 = 停用）。
    pub hk_shot_scroll_wide: Signal<String>,
    /// 录屏快捷键（**开始 / 停止**一键开关；空串 = 停用）。
    pub hk_record: Signal<String>,
    /// GIF 录制快捷键（**开始 / 停止**一键开关；空串 = 停用）。
    pub hk_gif: Signal<String>,
    /// ★ GIF 裁剪快捷键（**独立打开裁剪窗**；空串 = 停用）。
    ///
    /// 与 `hk_gif` 分开：录制键是"框选并录"，裁剪键是"打开编辑器"。合成一把的话，
    /// 想裁磁盘上一个老 GIF 的用户就得先录点什么。
    pub hk_gif_trim: Signal<String>,
    /// 选区录屏快捷键（复用 GIF 选框；空串 = 停用）。与 `hk_record` 并存，两把独立。
    pub hk_record_region: Signal<String>,
    /// MP4 时间裁剪快捷键（打开最近一次录像的裁剪窗；空串 = 停用）。
    pub hk_record_trim: Signal<String>,
    /// 纯录音快捷键（M4A 一键开关；空串 = 停用，且这是唯一闸门——不受视频录制卡
    /// 总开关管辖，实测拍板）。
    pub hk_record_audio: Signal<String>,
    /// 计时器**快捷键**（**开始 / 停止**一键开关；空串 = 停用）。 起出厂留空。
    ///
    /// 与录屏快捷键同款语义：没有独立的总开关，**快捷键为空串即停用**。理由见
    /// `ui::pages::capture` 的模块文档（原 pages::record 已并入）——"勾了开关但快捷键是空的"是一种只能骗用户点的死态。
    pub hk_timer: Signal<String>,
    /// 全屏放大的启停快捷键（出厂留空，用户自配；Esc 脱身不依赖它）。
    pub hk_fullscreen_zoom: Signal<String>,
    /// 画中画放大的启停快捷键（新增，出厂留空）。
    pub hk_pip_toggle: Signal<String>,
    // （放大镜倍率的 Ctrl+Win+滚轮是内置快捷键，无信号、无配置——见
    // `platform::input::mouse` 的 WM_MOUSEWHEEL 注释。）

    // ── 屏幕页 · 截图与贴图 ──
    /// 贴图历史环容量（下标 → `PIN_CAP_VALUES`）。
    pub pin_cap: Signal<usize>,
    /// ★ 截图自动加边框档位（用户口径，下标 → `BORDER_MODE_VALUES`）：
    /// `无 / 单层 / 双层`。选了档位后每次截图完成，产物四周烘 1px/层实色边框进像素
    /// （另存 / 复制 / 贴图都带着）。背景：白底截图贴白底文档边界消失——这是可读性
    /// 功能，不是美化；双层一深一浅，任何背景色下至少有一层能和背景拉开（与贴图窗
    /// 两层描边同一结论）。撕边 / 阴影两案已评估为锦上添花，不做。
    pub shot_border_mode: Signal<usize>,
    /// 边框第一层（紧贴图片）颜色，出厂纯黑。取色器回写走 `color_hex`（不透明 6 位、
    /// 带透明 8 位；与 `hex_to_color` 严格互逆，"打开面板什么都不动"不能被判成改过）。
    pub shot_border_color: Signal<Color>,
    /// 边框第二层（外围）颜色，出厂纯白；仅"双层"档使用。
    pub shot_border_color_outer: Signal<Color>,

    // ── 屏幕页 · GIF录制 ──
    /// ★ GIF 边框线档位（用户口径，下标 → `BORDER_MODE_VALUES`）。
    /// **GIF 独立配置**（`gif.border_*`），不与「截图与贴图」卡的边框联动——模块自治：
    /// "我们只是复用那些 UI 和函数，而不是让截图控制 gif"。出厂"无"。
    pub gif_border_mode: Signal<usize>,
    /// GIF 边框第一层（紧贴画面）颜色，出厂纯黑。
    pub gif_border_color: Signal<Color>,
    /// GIF 边框第二层（外围）颜色，出厂纯白；仅"双层"档使用。
    pub gif_border_color_outer: Signal<Color>,

    // ── 屏幕页 · 视频录制 ──
    /// 帧率档下标（指向 `RECORD_FPS_LABELS`）。
    pub rec_fps: Signal<usize>,
    /// 分辨率档下标（指向 `RECORD_RESOLUTION_LABELS`）。
    pub rec_resolution: Signal<usize>,
    /// 硬件编码策略下标（指向 `RECORD_HARDWARE_LABELS`）。
    pub rec_hardware: Signal<usize>,
    /// 码率档下标（指向 `RECORD_BITRATE_LABELS` / `RECORD_BITRATE_VALUES`；
    /// 下标 0 = 自动，由录屏器按最终输出尺寸 × 帧率算）。
    pub rec_bitrate: Signal<usize>,
    /// 是否把鼠标光标画进画面。
    pub rec_cursor: Signal<bool>,
    /// 麦克风来源**三态**下标：0=关闭，1=跟随系统默认，2..= `rec_mic_devices[i - 2]`。
    ///
    /// 与系统声音的来源合成一个下拉（用户口径）：原来"开关 + 来源"两行说的是
    /// 同一件事，且"选着设备却把开关关了"是一种能存进配置的矛盾态。
    pub rec_mic_source: Signal<usize>,
    /// 系统声音来源三态下标，偏移同 [`Self::rec_mic_source`]。
    pub rec_speaker_source: Signal<usize>,
    /// 麦克风降噪档位下标（指向 `MIC_DENOISE_LABELS`：`off`/`weak`/`medium`/`strong`）。
    pub rec_denoise: Signal<usize>,
    /// ★ 麦克风试听开关（**纯界面状态，不落盘**）。
    ///
    /// 它不是一个配置项：试听只在面板开着、用户按住这个意图时才有意义，关面板/重启
    /// 都不该恢复"上次还在听"。所以它不进 `Config`，由 `Runtime` 每帧对账成真实的
    /// `MicMonitor` 生命周期（见 `runtime::Runtime::sync_mic_monitor`）。
    pub rec_monitor: Signal<bool>,
    /// 当前发现的麦克风设备友好名列表（不含"默认"项），供下拉解析。
    pub rec_mic_devices: Vec<String>,
    /// 当前发现的系统声音设备友好名列表（不含"默认"项），供下拉解析。
    pub rec_speaker_devices: Vec<String>,
    /// 当前系统默认麦克风设备。`None` = 没有默认端点 / 枚举失败。
    ///
    /// 两个用途：① 让面板把「默认」写成「默认 (Realtek…）」，用户不必去系统设置里翻
    /// 才知道跟随的是哪台；② [`drop_default_device`] 靠它把默认设备从列表里**剔除** ——
    /// 否则下拉里会同时出现「默认 (Realtek…）」与「扬声器 (Realtek…)」，两条指向同一端点
    /// 却语义不同（跟随 vs 钉死），用户没法选。
    pub rec_mic_default: Option<DefaultDevice>,
    /// 当前系统默认系统声音设备。语义见 [`Self::rec_mic_default`]。
    pub rec_speaker_default: Option<DefaultDevice>,

    // ── 录制 · GIF ──
    /// GIF 帧率档下标（指向 `GIF_FPS_LABELS`）。
    pub gif_fps: Signal<usize>,
    /// GIF 输出尺寸档下标（指向 `GIF_SIZE_LABELS`）。
    pub gif_size: Signal<usize>,
    /// 是否把鼠标光标画进 GIF。
    pub gif_cursor: Signal<bool>,
    /// 是否无限循环。
    pub gif_loop: Signal<bool>,

    // ── 虚拟键盘 ──
    pub vk_enabled: Signal<bool>,
    /// 当前可用方案快照（`assets/Keyboard/` 的扫描结果 + 出厂内嵌兜底）。
    ///
    /// `assets/` 目录监听重扫时整表换掉（见 [`PanelModel::reload_asset_lists`]），
    /// 下拉选项走 [`PanelModel::vk_scheme_names`] 信号、控件行走 `vk_controls` 信号。
    pub vk_schemes: Vec<SchemeEntry>,
    /// 方案下拉的显示名（与 [`PanelModel::vk_schemes`] 同序）。信号驱动：
    /// 往 `assets/Keyboard/` 丢一个新方案，面板不重开也能在表里看到。
    pub vk_scheme_names: Signal<Vec<String>>,
    /// 方案下标（指向 [`PanelModel::vk_schemes`]）。
    pub vk_layout: Signal<usize>,
    /// 当前可用风格快照（`assets/Keyboard/*.style.json` + 内置出厂）。
    pub vk_styles: Vec<SchemeEntry>,
    pub vk_style_names: Signal<Vec<String>>,
    /// 风格下标（指向 [`PanelModel::vk_styles`]）。
    pub vk_style: Signal<usize>,
    /// 与 [`PanelModel::vk_schemes`] 同序：该布局是否自带固定风格。
    pub vk_fixed_layouts: Vec<bool>,
    /// 当前布局是否固定风格（固定时页面隐藏风格下拉）。
    pub vk_style_fixed: Signal<bool>,
    /// 资产注册表的诊断条数（重复 id / 坏文件）；非空时卡正文顶部显示一行短红字。
    pub vk_asset_errors: Signal<String>,
    /// 上次为哪一套风格建过控件；风格切换时 `apply_to` 重建控件行。
    pub vk_style_built: std::cell::Cell<usize>,
    /// 上次为哪一套布局建过控件。每份 sc 的 signal 是建表那刻的快照，切布局也
    /// 必须重建，否则新布局那份"陈旧默认"会被当成用户改回默认、清掉风格覆盖。
    pub vk_layout_built: std::cell::Cell<usize>,
    pub vk_placement: Signal<usize>,
    pub vk_offset_top: Signal<f32>,
    pub vk_offset_bottom: Signal<f32>,
    pub vk_offset_left: Signal<f32>,
    pub vk_offset_right: Signal<f32>,
    pub vk_offset_left_text: Signal<String>,
    pub vk_offset_bottom_text: Signal<String>,
    /// ★ 虚拟键盘控件：**每个布局一份**，与 [`PanelModel::vk_schemes`] 同序。
    ///
    /// 每份控件分两块：`basic`（窗口级：键帽大小 / 缩放 / 总不透明度 / 高亮保持）与
    /// `groups`（所选风格 `roles` 生成的分组卡：整体 + 每个用得到的角色）。
    /// 切布局 / 切风格时页面按 `vk_layout` / `vk_style` 重建控件行；
    /// 位置与四向偏移不在这里：它们是全局配置，布局与风格都不能干预。
    pub vk_controls: Signal<Vec<VkSchemeControls>>,
    /// 鼠标穿透（勾选 = 纯展示；不勾 = 可点击，命中键帽即注入按键）。
    pub vk_click_through: Signal<bool>,
    /// 总在最上（全局 `Config::overlay`，对所有功能生效）。
    pub vk_always_on_top: Signal<bool>,
    /// 全屏避让（全局 `Config::overlay`；前台全屏应用时覆盖层让位，取消勾选则压上去）。
    pub vk_fullscreen_avoid: Signal<bool>,

    // ── 键盘桌宠（PNG 图层式形象，独立模块 `modules::keyboard_pet`）──
    /// 键盘类型（标题行下拉）：0 = 虚拟键盘，1 = 键盘桌宠 - Tee。写 `keyboard_pet.enabled`。
    pub keyboard_kind: Signal<usize>,
    /// 可选形象：扫描 `assets/Keyboard/skins/` 下的 PNG（换形象 = 换文件名）。
    /// 信号化以便目录监听重扫后原地替换（见 [`PanelModel::reload_asset_lists`]）。
    pub keyboard_pet_skin_names: Signal<Vec<String>>,
    /// 与 `keyboard_pet_skin_names` 同序的**显示名**（下拉用；写回配置仍读 names 里的 id）。
    pub keyboard_pet_skin_labels: Signal<Vec<String>>,
    /// 当前形象在 [`PanelModel::keyboard_pet_skin_names`] 里的下标。
    pub keyboard_pet_skin: Signal<usize>,
    /// 3D旋转：X 俯仰 / Y 偏航 / Z 平面旋转（度，-180~180；人物与键盘整场景一起转，
    /// 卡名因此是「3D旋转」而非「键盘视角」）。
    pub keyboard_pet_rot_x: Signal<f32>,
    pub keyboard_pet_rot_x_text: Signal<String>,
    pub keyboard_pet_rot_y: Signal<f32>,
    pub keyboard_pet_rot_y_text: Signal<String>,
    pub keyboard_pet_rot_z: Signal<f32>,
    pub keyboard_pet_rot_z_text: Signal<String>,
    /// 行为方案选项 + 当前下标（只调"什么条件下执行什么动作"）。
    /// names 存目录 id（写回配置用）；labels 存下拉显示名（如 default→「日常」、
    /// typing_only→「仅打字」）。随包只留这两个方案。
    pub keyboard_pet_behavior_names: Signal<Vec<String>>,
    pub keyboard_pet_behavior_labels: Signal<Vec<String>>,
    pub keyboard_pet_behavior: Signal<usize>,
    /// 三类可独立替换的 DDNet 图集（与皮肤/布局/行为同属「组合方案」）：
    /// 武器 game.png、头顶 emoticons.png、粒子 particles.png。
    /// 选项直接来自各自目录下的文件名，随包默认即 `<kind>/default.png`。
    pub keyboard_pet_weapon_sheet_names: Signal<Vec<String>>,
    pub keyboard_pet_weapon_sheet_labels: Signal<Vec<String>>,
    pub keyboard_pet_weapon_sheet: Signal<usize>,
    pub keyboard_pet_emote_sheet_names: Signal<Vec<String>>,
    pub keyboard_pet_emote_sheet_labels: Signal<Vec<String>>,
    pub keyboard_pet_emote_sheet: Signal<usize>,
    pub keyboard_pet_particle_sheet_names: Signal<Vec<String>>,
    pub keyboard_pet_particle_sheet_labels: Signal<Vec<String>>,
    pub keyboard_pet_particle_sheet: Signal<usize>,
    /// 形象整体色相旋转（-180~180 度），写 config、烘进位图。
    pub keyboard_pet_hue: Signal<f32>,
    /// 游戏官方表情开关（emoticons.png：唤醒/连击/撞墙/睡眠头顶浮起）。
    pub keyboard_pet_emotes: Signal<bool>,
    /// 鼠标反应档位下拉下标（0 仅手部跟随 / 1 按键时注视 / 2 完整反应；出厂默认 2=完整反应；
    /// 绑 config.keyboard_pet.mouse_move_reaction，旧 bool/旧档位字符串已由枚举反序列化迁移）。
    pub keyboard_pet_mouse_reaction: Signal<usize>,
    /// 头顶表情符号独立大小倍率（0.5~2.0，出厂 1.0）+ 文本框（slider_row 三件套）。
    /// 2026-12-14 用户反馈"表情有点大"：不再与人物比例绑死，可单独缩放。
    pub keyboard_pet_emote_scale: Signal<f32>,
    pub keyboard_pet_emote_scale_text: Signal<String>,
    /// 常驻眼睛表情下拉索引（6 种官方眼：normal/happy/surprise/angry/pain/dead），
    /// 绑 config.keyboard_pet.expression。事件联动的临时表情仍会压过它、到点回落。
    pub keyboard_pet_expression: Signal<usize>,
    pub keyboard_pet_hue_text: Signal<String>,
    /// 「按键气泡」卡：气泡样式是**全局独立**的一套（字号 / 整体倍率 / 三色 /
    /// 边框粗细 / 圆角），与当前键盘风格无关；「气泡接管键帽文字」勾选在
    /// 「组合方案」卡（键盘风格下拉之下）。
    pub keyboard_pet_bubble_font: Signal<f32>,
    pub keyboard_pet_bubble_font_text: Signal<String>,
    /// 气泡整体倍率（0.6–2.0，出厂 1.0）+ 文本框：只缩放气泡几何，不联动字号。
    pub keyboard_pet_bubble_scale: Signal<f32>,
    pub keyboard_pet_bubble_scale_text: Signal<String>,
    /// 气泡三色（均含 alpha）：全局独立，与键盘风格 / `style_overrides` 无关。
    pub keyboard_pet_bubble_fill: Signal<Color>,
    pub keyboard_pet_bubble_text: Signal<Color>,
    pub keyboard_pet_bubble_border: Signal<Color>,
    /// 气泡边框粗细（0–4px）+ 文本框。
    pub keyboard_pet_bubble_border_width: Signal<f32>,
    pub keyboard_pet_bubble_border_width_text: Signal<String>,
    /// 气泡圆角（0–20px）+ 文本框（绘制时再钳到气泡高的一半）。
    pub keyboard_pet_bubble_radius: Signal<f32>,
    pub keyboard_pet_bubble_radius_text: Signal<String>,
    /// 气泡数量上限（1~10，出厂 5）+ 文本框：同时最多显示几颗按键气泡。
    /// 绑 config.keyboard_pet.bubble_max；滑条是整数量，落盘取整并钳到范围。
    pub keyboard_pet_bubble_count: Signal<f32>,
    pub keyboard_pet_bubble_count_text: Signal<String>,
    /// 气泡停靠位置下拉下标（0 右侧竖排[出厂默认] / 1 左侧竖排 / 2 下方横排）。
    /// 绑 config.keyboard_pet.bubble_placement；下方横排会常驻预留底部气泡带（整组上移）。
    pub keyboard_pet_bubble_placement: Signal<usize>,
    /// 气泡接管键帽文字开关（2026-12-15 二值化）：开 = 键帽文字隐藏、按键一律
    /// 冒气泡；不勾 = 键帽文字总是显示、不冒气泡。
    pub keyboard_pet_bubble_takeover: Signal<bool>,
    /// 桌布颜色（垫在键区/鼠标/人物下面）。alpha=0 = 未设置，写回空串关闭桌布
    /// （「桌布」卡颜色行，2026-12-15 从 config-only 开放进面板）。
    pub keyboard_pet_deskmat: Signal<Color>,
    /// 桌布开关：开启才显示桌布（关闭不动颜色）。
    pub keyboard_pet_deskmat_enabled: Signal<bool>,
    /// Q 弹速率（0 = 关闭，1~10 速度倍率，5.0 出厂）+ 文本框（slider_row 三件套）。
    pub keyboard_pet_jelly_speed: Signal<f32>,
    pub keyboard_pet_jelly_speed_text: Signal<String>,
    /// 人物比例（0.5~5.0，1.0 出厂）：放「Tee 形象」，只缩放 tee（含手）不改键盘。
    pub keyboard_pet_pet_scale: Signal<f32>,
    pub keyboard_pet_pet_scale_text: Signal<String>,
    /// 活动宽度（人物宽度，1~10，出厂 3）：人物离中央的单侧活动范围。
    pub keyboard_pet_activity_width: Signal<f32>,
    pub keyboard_pet_activity_width_text: Signal<String>,
    /// 走动等待（秒，5~30，出厂 5）：最后一次键鼠活动后多久才起身走动。
    pub keyboard_pet_wander_wait: Signal<f32>,
    pub keyboard_pet_wander_wait_text: Signal<String>,
    // 键帽大小信号已删（2026-12-15）：跟随 vk 风格的 tokens.unit（见
    // keyboard_pet::style::resolve），config 字段保留作未声明时的回落值。
    /// 人物与键盘距离（人物高度 %，-50~100，0 = 出厂贴合；负值键盘叠到脚上）。
    pub keyboard_pet_kb_gap: Signal<f32>,
    pub keyboard_pet_kb_gap_text: Signal<String>,
    /// 水平/垂直偏移（占屏幕宽/高的百分比，-25~25）。
    pub keyboard_pet_offset_x: Signal<f32>,
    pub keyboard_pet_offset_x_text: Signal<String>,
    pub keyboard_pet_offset_y: Signal<f32>,
    pub keyboard_pet_offset_y_text: Signal<String>,

    // ── 快捷键捕获态（纯 UI 状态，不落盘）──
    /// 当前正在捕获的快捷键字段；`None` = 没有框在捕获。点击某个快捷键框把它设成 `Some(field)`
    /// （同时清空该框对应信号），`Runtime::frame()` 拦截到下一个按键就写回信号并清零。
    pub hotkey_capture: Signal<Option<HotkeyField>>,
    /// 脚本热键捕获态：`type = "hotkey"` 参数的捕获框点下后置 Some，
    /// `Runtime::try_capture_hotkey` 拦到按键写回 [`ScriptHotkeyCap::sig`] 并清零。
    /// 与 `hotkey_capture` 互斥使用（同一时刻至多一个捕获框在等键）。
    pub script_hotkey_cap: Signal<Option<ScriptHotkeyCap>>,

    // ── 全局 ──
    /// ★ 面板当前所在导航页（主窗口状态记忆 → `ui.panel_page`）。面板每次打开都是一套
    /// 新信号，页码必须活在配置里才能跨开关/跨进程存活；由 `panel::build` 用它做导航
    /// 与内容切换，`apply_to` 每帧 diff 回配置，随防抖落盘。
    pub page: Signal<usize>,
    /// ★ **已经访问过的页**（下标集合）：面板内容区按页惰性建树用——没访问过的页**一棵
    /// 节点都不建**（省下面板的大头内存），访问过的页**留在树上**（滚动位置、搜索词、
    /// 展开态都还在，来回切页不丢状态）。
    ///
    /// ★ 它是**纯界面状态**、不落盘：面板每次打开都是新的一套（与"滚动位置重置"同口径）。
    /// 初值 = 打开面板时所在的那一页（那一页必须当场就有内容）。
    pub visited_pages: Signal<Vec<usize>>,
    /// 击键回显卡片开关（唯一开关 → `key_display.enabled`）。
    pub enabled_key: Signal<bool>,
    /// 屏幕标注卡片开关（唯一开关 → `drawing.enabled`）。
    pub enabled_draw: Signal<bool>,
    // ── 便签（工具页；无总开关，快捷键空串即停用）──
    /// 呼出便签的快捷键（空串 = 停用，→ `note.hotkey`）。
    pub hk_sticky: Signal<String>,
    /// 背景颜色（→ `note.bg_color`）。
    pub note_bg_color: Signal<Color>,
    /// 文本颜色（→ `note.text_color`）。
    pub note_text_color: Signal<Color>,
    /// 编辑区颜色（→ `note.edit_color`）。
    pub note_edit_color: Signal<Color>,
    /// 窗口透明度（百分比，10–100，滑块装比例、配置装真实量纲）。
    pub note_alpha: Signal<f32>,
    pub note_alpha_text: Signal<String>,
    /// 字号（9–72，滑块装比例、配置装真实量纲）。
    pub note_font_sz: Signal<f32>,
    pub note_font_sz_text: Signal<String>,
    /// 打开控制面板的快捷键（空串 = 停用）。
    pub panel_hotkey: Signal<String>,
    // ── 计时器──
    /// 计时器模式下标：0 正计时 / 1 倒计时（→ `global.timer.mode`）。
    /// 起绑在卡片**标题栏**下拉（功能级选择器，与击键回显的模式同款先例）；
    /// 番茄钟同日整体删除（用户口径），老配置残留 `"pomodoro"` 在这里落回 0 正计时。
    pub timer_mode: Signal<usize>,
    /// 倒计时时长（秒，→ `global.timer.duration_sec`；只对倒计时生效，正计时没有终点）。
    pub timer_duration: Signal<f32>,
    /// 时长输入框的镜像文本：滑条之外的第二入口，补"1–3600 秒量程下
    /// 1px ≈ 18s 点不到精确秒"的精度短板。与 `timer_duration` 绑同一份配置，两边在
    /// [`Self::apply_to`] 对账（谁与配置偏离谁赢）——这里只存字符串原样，前导零等
    /// 打字中间态不被回写打架。
    pub timer_duration_text: Signal<String>,
    /// 横幅锚点下标：0 中央 / 1 顶部居中 / 2 底部居中 / 3 左上 / 4 右上 / 5 左下 / 6 右下
    /// （→ `global.timer.anchor`；语义见 `runtime::timer::timer_center`）。
    pub timer_anchor: Signal<usize>,
    /// 水平偏移（屏幕宽度百分比 0–50，→ `global.timer.offset_x`；中央锚点不生效）。
    pub timer_offset_x: Signal<f32>,
    pub timer_offset_x_text: Signal<String>,
    /// 垂直偏移（屏幕高度百分比 0–50，→ `global.timer.offset_y`；中央锚点不生效）。
    pub timer_offset_y: Signal<f32>,
    pub timer_offset_y_text: Signal<String>,
    /// 读秒字号（pt 24–160，→ `global.timer.font_pt`；横幅底框随文字量得，字号即整体大小）。
    pub timer_font: Signal<f32>,
    pub timer_font_text: Signal<String>,
    // ── 画中画放大（屏幕页）──
    /// 总开关。
    pub pip_enabled: Signal<bool>,
    /// 放大面板宽（物理像素）。
    pub pip_panel_w: Signal<f32>,
    pub pip_panel_w_text: Signal<String>,
    /// 放大面板高（物理像素）。
    pub pip_panel_h: Signal<f32>,
    pub pip_panel_h_text: Signal<String>,
    /// 放大倍率（百分比，100–400）。
    pub pip_zoom: Signal<f32>,
    pub pip_zoom_text: Signal<String>,
    /// 面板位置：0 鼠标跟随 / 1 左上 / 2 右上 / 3 左下 / 4 右下。
    pub pip_anchor: Signal<usize>,
    /// 水平偏移（屏幕宽度百分比 0–50）：贴边时把面板从边上往屏内挪。
    pub pip_offset_x: Signal<f32>,
    pub pip_offset_x_text: Signal<String>,
    /// 垂直偏移（屏幕高度百分比 0–50）：贴下边抬高可让开任务栏。
    pub pip_offset_y: Signal<f32>,
    pub pip_offset_y_text: Signal<String>,
    /// 面板边框颜色。
    pub pip_border_color: Signal<Color>,
    // ── 全屏放大（屏幕页）──
    /// 总开关。
    pub fs_enabled: Signal<bool>,
    /// 放大倍率（1–5，滑块装比例、配置装真实量纲）。
    pub fs_zoom: Signal<f32>,
    pub fs_zoom_text: Signal<String>,
    // ── 剪贴板历史（工具页）──
    /// 功能总开关（→ clipboard.enabled）。
    pub clip_enabled: Signal<bool>,
    /// 呼出面板的快捷键（空串 = 停用，→ clipboard.hotkey）。
    pub hk_clipboard: Signal<String>,
    /// 历史容量档下标（指向 `CLIP_ENTRIES_VALUES`：500/1000/2000/不限）。
    pub clip_max_entries: Signal<usize>,

    // ── 五卡启用开关（截图与贴图 / GIF录制 / 视频录制 / 便签 / 计时器）──
    /// 截图与贴图总开关（→ screenshot.enabled）。关 = 三把快捷键全部不响应。
    pub shot_enabled: Signal<bool>,
    /// GIF录制总开关（→ gif.enabled）。关 = GIF / 裁剪快捷键不响应。
    pub gif_enabled: Signal<bool>,
    /// 视频录制总开关（→ record.enabled）。关 = 录屏快捷键不响应。
    pub rec_enabled: Signal<bool>,
    /// 便签总开关（→ sticky_note.enabled）。关 = 呼出快捷键不响应。
    pub sticky_enabled: Signal<bool>,
    /// 计时器总开关（→ global.timer.enabled）。关 = 计时器快捷键不响应。
    pub timer_enabled: Signal<bool>,

    // ── 击键音效（键盘页）──
    /// 总开关。
    pub ksound_enabled: Signal<bool>,
    /// 脚本下标（指向 `ksound_names`；与拖尾效果的下拉同款——下拉恒存下标）。
    pub ksound_script: Signal<usize>,
    /// 音量（0–100，滑块装比例、配置装真实量纲）。
    pub ksound_volume: Signal<f32>,
    pub ksound_volume_text: Signal<String>,
    /// 击键音效脚本目录扫描结果（`assets/lua` 里 `role="keysound"`；下拉 + schema）。
    pub ksound_catalog: KeysoundCatalog,
    /// 当前脚本的参数单元（脚本 `schema()` 生成，换脚本整批重建；驱动 host_signal 段）。
    pub ksound_params: Signal<Vec<EffectParamCell>>,
    /// 上一次生效的脚本 id（检测"换了脚本"→ 重建参数单元）。
    last_ksound_script: Rc<RefCell<String>>,
    // （「音效文件夹 / 音效文件」两行与其信号已删—— 起统一为脚本参数里的
    // `file` 浏览按钮，浏览即引用：程序目录内记便携相对路径，外部记绝对路径。）
}

/// 击键音效的参数单元 = 脚本 schema × 该脚本已存的参数 × 素材目录扫描结果。
///
/// ★ 音效下拉（`Sound` 参数，老脚本兼容）的候选项**不在脚本里**（脚本没有 io），由宿主
/// 扫出厂素材目录 `assets/Sounds/` 得出。值 = 文件名字符串（`ctx.sounds` 里的元素）。
fn ks_build_cells(
    catalog: &KeysoundCatalog,
    id: &str,
    stored: &HashMap<String, Value>,
) -> Vec<EffectParamCell> {
    let sounds = ks_sound_choices();
    catalog
        .schema_for(id)
        .iter()
        .map(|p| cell_from_param_in(p, stored, &sounds))
        .collect()
}

/// 击键音效的参数候选：出厂素材目录（`assets/Sounds`）里的文件名列表（值 = 显示名 = 文件名）。
///
/// ★ 二次改版：浏览即引用、无中转目录，`ctx.sounds` 恒指出厂素材——
/// 所以这里不再吃参数，直接扫出厂目录。
fn ks_sound_choices() -> Vec<(String, String)> {
    crate::modules::key_sound::wav_filenames(&crate::core::paths::sounds_dir().to_string_lossy())
        .into_iter()
        .map(|f| (f.clone(), f))
        .collect()
}

/// 扫 `assets/lua` 构建脚本页的全部卡片（单脚本卡 + 包卡），按 id 排序。
///
/// ★ 从 [`PanelModel::from_config`] 里抽出来：**面板打开时**调一次，目录监听
/// 再调一次（见 [`PanelModel::reload_lua_cards`]；已删「刷新」按钮）——两处必须是同一份构建，
/// 否则"刷新出来的东西"和"重启后看到的"会悄悄不一样。
pub(crate) fn build_lua_cards(cfg: &Config, dir: &std::path::Path) -> Vec<LuaExtCard> {
    // ── Lua 扩展页签：扫描 `assets/lua`。
    // `scripts/<Pack>/` 下的直接 `.lua` 聚合成**一张包卡**；其余脚本仍一脚本一卡。
    let mut lua_ext_catalog = crate::scripting::registry_ext::LuaExtRegistry::new(dir);
    lua_ext_catalog.scan();
    let mut lua_cards: Vec<LuaExtCard> = Vec::new();
    let mut packs: std::collections::BTreeMap<String, Vec<crate::scripting::ExtSchema>> =
        std::collections::BTreeMap::new();
    for s in lua_ext_catalog.list() {
        match pack_id_of(&s.id) {
            Some(pack_id) => packs.entry(pack_id).or_default().push(s.clone()),
            None => lua_cards.push(single_lua_card(cfg, s)),
        }
    }
    for (pack_id, mut effects) in packs {
        effects.sort_by(|a, b| a.id.cmp(&b.id));
        let meta = read_pack_meta(dir, &pack_id);
        // `single: true` 的官方工具包（OCR/条码/图片体检）只有一个脚本：
        // 不摆成"一项的下拉"，直接出普通脚本卡。
        if meta
            .as_ref()
            .and_then(|m| m.get("single"))
            .and_then(|v| v.as_bool())
            == Some(true)
        {
            for s in effects {
                lua_cards.push(single_lua_card(cfg, &s));
            }
            continue;
        }
        // `pack.json.effects` 的顺序/白名单优先；缺清单时按 id 排序。
        if let Some(list) = meta
            .as_ref()
            .and_then(|m| m.get("effects"))
            .and_then(|v| v.as_array())
        {
            let mut ordered = Vec::new();
            for item in list {
                let Some(id) = item.get("id").and_then(|v| v.as_str()) else {
                    continue;
                };
                if let Some(pos) = effects
                    .iter()
                    .position(|e| e.id.rsplit('/').next() == Some(id))
                {
                    ordered.push(effects.remove(pos));
                }
            }
            ordered.extend(effects);
            effects = ordered;
        }
        let Some(first) = effects.first() else {
            continue;
        };
        let default_id = meta
            .as_ref()
            .and_then(|m| m.get("default"))
            .and_then(|v| v.as_str())
            .and_then(|id| {
                effects
                    .iter()
                    .find(|e| e.id.rsplit('/').next() == Some(id))
                    .map(|e| e.id.clone())
            })
            .unwrap_or_else(|| first.id.clone());
        let selected_id = cfg
            .lua_ext
            .pack_selected
            .get(&pack_id)
            .cloned()
            .unwrap_or_else(|| default_id.clone());
        let selected_idx = effects
            .iter()
            .position(|e| e.id == selected_id)
            .unwrap_or(0);
        let current_id = effects
            .get(selected_idx)
            .map(|e| e.id.clone())
            .unwrap_or_default();
        let stored = cfg
            .lua_ext
            .params
            .get(&current_id)
            .cloned()
            .unwrap_or_default();
        let cells = effects
            .get(selected_idx)
            .map(|e| {
                e.params
                    .iter()
                    .map(|p| cell_from_param(p, &stored))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        // 同一包里的 `bubbles` / `stars` 原始名确实重复（拖尾 + 点击各一份）。
        // 只对**重名项**追加类别后缀，唯一名保持原样——标题仍是原名。
        let names = effects
            .iter()
            .map(|e| {
                let dup = effects.iter().filter(|o| o.name == e.name).count() > 1;
                if dup {
                    format!("{} ({})", e.name, pack_kind_label(&e.kind))
                } else {
                    e.name.clone()
                }
            })
            .collect::<Vec<_>>();
        let metas = effects
            .iter()
            .map(|e| LuaPackEffect {
                id: e.id.clone(),
                name: e.name.clone(),
                kind: e.kind.clone(),
                params: e.params.clone(),
            })
            .collect::<Vec<_>>();
        let active = effects
            .iter()
            .any(|e| cfg.lua_ext.composite_active.iter().any(|x| x == &e.id));
        let expanded = cfg
            .ui
            .expanded
            .get(&format!("lua.{pack_id}"))
            .copied()
            .unwrap_or(false);
        let pack_name = meta
            .as_ref()
            .and_then(|m| m.get("name"))
            .and_then(|v| v.as_str())
            .map(str::to_string)
            .unwrap_or_else(|| pack_id.rsplit('/').next().unwrap_or(&pack_id).to_string());
        let description = meta
            .as_ref()
            .and_then(|m| m.get("description"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let category = meta
            .as_ref()
            .and_then(|m| m.get("category"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        lua_cards.push(LuaExtCard {
            id: pack_id.clone(),
            name: pack_name,
            description,
            role: "pack".to_string(),
            kind: "pack".to_string(),
            category,
            expanded: signal(expanded),
            toggle: signal(active),
            params: signal(cells),
            selector: Some(LuaExtSelector {
                names: signal(names),
                selected: signal(selected_idx),
                effects: Rc::new(RefCell::new(metas)),
                current: Rc::new(RefCell::new(current_id)),
                default_id,
            }),
        });
    }
    // 分类卡片先排（mouse → picture → text → ai），未知分类按分类名排，
    // **没有 category 的老脚本最后**、组内仍按原来的 id 顺序。
    fn rank(category: &str) -> u8 {
        match category {
            "mouse" => 0,
            "picture" => 1,
            "text" => 2,
            "ai" => 3,
            "" => 5,
            _ => 4,
        }
    }
    fn card_key(c: &LuaExtCard) -> (u8, &str, &str) {
        let r = rank(&c.category);
        (
            r,
            if r == 4 { c.category.as_str() } else { "" },
            c.id.as_str(),
        )
    }
    lua_cards.sort_by(|a, b| card_key(a).cmp(&card_key(b)));

    lua_cards
}

/// 两张卡能不能"沿用旧实例"（见 [`PanelModel::reload_lua_cards`]）：id 相同、且**外形**
/// 一致——名字/角色/说明、参数格的 key 序列、包卡的下拉候选。外形变了就得重建。
fn same_card_shape(old: &LuaExtCard, new: &LuaExtCard) -> bool {
    if old.id != new.id
        || old.name != new.name
        || old.role != new.role
        || old.description != new.description
        || old.category != new.category
    {
        return false;
    }
    let (old_cells, new_cells) = (old.params.get(), new.params.get());
    let old_keys: Vec<&str> = old_cells.iter().map(|c| c.key()).collect();
    let new_keys: Vec<&str> = new_cells.iter().map(|c| c.key()).collect();
    if old_keys != new_keys {
        return false;
    }
    match (&old.selector, &new.selector) {
        (None, None) => true,
        (Some(a), Some(b)) => a.names.get() == b.names.get(),
        _ => false,
    }
}
