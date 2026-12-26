//! 配置结构体：按面板卡片分节的 `XxxSettings` 定义，含字段级 `serde` 属性与语义说明。
//!
//! ★ 字段名与 Python 版保持一致（snake_case）；这里只写"是什么"，默认值在 `defaults.rs`。

use std::collections::{BTreeMap, HashMap};

use serde::{Deserialize, Serialize};
use serde_json::Value;

// 兄弟子模块同属本模块命名空间，glob 互引（未用不告警）。
use super::defaults::*;

// ─── 子配置节 ───

/// 每键波纹参数（左/右/中/侧1/侧2 各自独立）。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ButtonRippleCfg {
    // ── 以下四个是 1.0 时代的内置样式字段，**现在只读不写** ──
    /// 旧内置样式 id。迁移时统一映射到 `assets/lua/ClickFx/disc.lua`（见
    /// `seeded_ripple_bindings`），故 `from_config` 会把空 `script` 的旧配置按它播种；
    /// 此后不再更新。
    /// 仅当脚本文件缺失、退回 Rust `Ripple` 兜底时才会被读。
    pub style: String,
    /// 旧波纹尺寸（**直径**，10..500）。迁移时按 `max_size = size / 2` 播种给脚本。
    pub size: u32,
    /// 旧扩散时长（毫秒，100..3000）。迁移时按同名的 `duration` 参数播种给脚本。
    pub duration: u32,
    /// 旧波纹颜色（`#RRGGBB` 或 `#RRGGBBAA`）。迁移时按同名的 `color` 参数播种给脚本。
    pub color: String,

    // ── 当前模型 ──
    pub enabled: bool,
    /// 效果脚本 id = `assets/lua/ClickFx/<id>.lua` 的文件名 stem。**这是效果的唯一来源**：
    /// 四个内置样式也已改写成脚本，所以这里没有"内置样式"这个分支了。
    pub script: String,
    /// 脚本参数表（键 = 脚本 `schema()` 里的参数 key）。
    pub script_params: HashMap<String, Value>,
}

/// 每键点击音效（左/右/中/侧1/侧2 各自独立）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ButtonSoundCfg {
    pub enabled: bool,
    /// 声音名 = `assets/Sounds/<file>.wav` 的文件名 stem。
    pub file: String,
    /// 该键的音量 0..=100。
    pub volume: u32,
}

impl Default for ButtonSoundCfg {
    fn default() -> Self {
        Self {
            enabled: false,
            file: String::new(),
            // 与老版全局音量默认值一致，升级后手感不变。
            volume: default_sound_volume(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TrailSettings {
    #[serde(default)]
    pub cursor_mode: u32,
    #[serde(default = "default_cursor_outer")]
    pub cursor_outer: u32,
    #[serde(default = "default_cursor_arc")]
    pub cursor_arc: u32,
    #[serde(default = "default_cursor_color")]
    pub cursor_color: String,
    /// ★ 悬浮标卡片开关（唯一开关；旧 cursor_mode 字段仅作迁移源）。
    #[serde(default)]
    pub hover_enabled: bool,
    /// ★ 启用的悬浮标脚本 id 列表（多开改造）。
    ///
    /// 实例 id = 相对 `assets/lua` 的路径 stem（`HoverDot/solid`，见
    /// [`Self::hover_active_list`] 的播种与 [`prefixed_hover_id`]）；
    /// **多元素 = 多个悬浮标同时显示**（都跟随鼠标）。
    ///
    /// 语义用 [`Option`] 表达三态，避免"从默认值补齐"产生伪落盘（见 DESIGN 门禁）：
    /// - `None`（不落盘）：用户从没管过列表 —— 消费端按 [`Self::hover_type`] 播种
    ///   （老配置/新装机 = 单选语义，行为与旧版完全一致）；
    /// - `Some(vec)`：用户明确管过（勾了至少一个，或全清了）—— 播种永不复活。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hover_active: Option<Vec<String>>,
    /// ★ 悬浮标类型 id（**legacy 单选字段**，起只作 `hover_active` 的播种源，
    /// 新代码不再写它）。值是裸 stem（`solid`）——播种时由 [`Self::hover_active_list`]
    /// 补 `HoverDot/` 前缀成实例 id。
    #[serde(default = "default_hover_type")]
    pub hover_type: String,
    /// ★ 每类型的参数表：`hover_params[type][key] = value`（由脚本 schema 定义键与默认值）。
    #[serde(default)]
    pub hover_params: HashMap<String, HashMap<String, Value>>,
    #[serde(default = "default_hover_image")]
    pub hover_image: String,
    /// ★ 点击声音**共享音量**（0..=100，官复原职）：五键共用一格音量
    /// （面板一行滑条，`apply_to` 写五键 + 本字段保持同步），每键差异只剩
    /// 「响哪个文件」。1.0 本就是全局音量，每键音量是 2.0 中间版的过度细分。
    #[serde(default = "default_sound_volume")]
    pub sound_volume: u32,
    /// ★ 点击效果**总开关**（单卡化）：「点击效果」卡标题栏选框，AND 闸——
    /// 总开关关 = 五键全不响；每键的启停走各自下拉的首项「关闭」。
    /// 缺字段 = true = 老配置行为不变（每键 enabled 照旧生效），零迁移。
    #[serde(default = "default_true")]
    pub ripple_enabled: bool,
    /// ★ 点击声音**总开关**（同 [`Self::ripple_enabled`]）。
    #[serde(default = "default_true")]
    pub sound_enabled: bool,
    #[serde(default = "default_ripple_size")]
    pub ripple_size: u32,
    #[serde(default = "default_ripple_duration")]
    pub ripple_duration: u32,
    /// ★ 每键波纹绑定（左/右/中/侧1/侧2 各自独立；旧 ripple_* 字段为迁移源，仅读不写）。
    #[serde(default = "default_ripple_bindings")]
    pub ripple_bindings: HashMap<String, ButtonRippleCfg>,
    /// ★ 一次性重置标记：波纹 `script_params` 曾被
    /// `migrate_clickfx` 用 legacy 颜色（#FFFF00）播种并落盘，毒值无法与真实调参
    /// 区分。首次加载新版本时清空全部波纹脚本参数（schema 默认接管），随后置位
    /// 不再重置。`false` 不落盘（skip_serializing_if），避免默认配置产生伪差异。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ripple_params_reset: bool,
    #[serde(default = "default_trail_effect")]
    pub trail_effect: String,
    #[serde(default)]
    pub trail_enabled: bool,
    #[serde(default)]
    pub trail_settings: TrailDetail,
    #[serde(default)]
    pub ripple_left_enabled: bool,
    #[serde(default)]
    pub ripple_right_enabled: bool,
    /// ★ 每键点击音效绑定（左/右/中/侧1/侧2 各自独立）。
    #[serde(default = "default_sound_bindings")]
    pub sound_bindings: HashMap<String, ButtonSoundCfg>,
    /// 旧版「按键声音」只有左右两键，且共用一个音量。**只读**：以下是 1.0 的迁移源，
    /// 新模型一律读写 `sound_bindings`（见 `ui::model::from_config`）。
    #[serde(default)]
    pub sound_left_enabled: bool,
    #[serde(default)]
    pub sound_right_enabled: bool,
    #[serde(default = "default_sound_file")]
    pub sound_left_file: String,
    #[serde(default = "default_sound_file")]
    pub sound_right_file: String,
}

impl TrailSettings {
    /// 启用的悬浮标脚本 id 列表（消费端统一入口）。
    ///
    /// `hover_active` 是三态（见字段注释）：`None` = 用户没管过 → 按旧单选字段
    /// [`Self::hover_type`] 即时播种（裸 stem 补 `HoverDot/` 前缀，**只算不落盘**，
    /// 与"读取侧做兼容迁移"同一纪律）；`Some` = 用户明确管过，原样返回。
    pub fn hover_active_list(&self) -> Vec<String> {
        match &self.hover_active {
            Some(v) => v.clone(),
            None => {
                if self.hover_type.is_empty() {
                    Vec::new()
                } else {
                    vec![prefixed_hover_id(&self.hover_type)]
                }
            }
        }
    }

    /// 某悬浮标脚本的参数表（`hover_params[id][key]`）。
    ///
    /// ★ 读取侧兼容：老配置里 `HoverDot/` 内置脚本的参数键是**裸 stem**（如 `solid`），
    /// 实例 id 带目录前缀（`HoverDot/solid`）——仅对 `HoverDot/` 前缀退回裸 stem。
    /// 官方包内光标皮肤用完整路径 id（`scripts/<Pack>/<name>`），**不退裸 stem**：
    /// 否则两个包里同名 `blob` 的参数会串台（A22）。
    pub fn hover_params_for(&self, id: &str) -> HashMap<String, Value> {
        if let Some(m) = self.hover_params.get(id) {
            return m.clone();
        }
        if let Some(bare) = id.strip_prefix("HoverDot/") {
            return self.hover_params.get(bare).cloned().unwrap_or_default();
        }
        HashMap::new()
    }
}

/// 悬浮标脚本 id 的目录前缀补齐：裸 stem（UI 下拉口径）补 `HoverDot/` 前缀；
/// 已带前缀（含 `/`）的 id 原样返回。
///
/// ★ 实例引擎根 = `assets/lua`（`hover_dot::HoverDotInstance::load`），id 自带目录
/// 前缀才能拼出 `assets/lua/HoverDot/<stem>.lua`；老配置只有裸 stem 且全部内置脚本
/// 都在 `HoverDot/`，所以补前缀是安全的。
pub(crate) fn prefixed_hover_id(stem: &str) -> String {
    if stem.contains('/') {
        stem.to_string()
    } else {
        format!("HoverDot/{stem}")
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TrailDetail {
    #[serde(default = "default_fade_duration")]
    pub fade_duration: f32,
    #[serde(default = "default_density")]
    pub density: u32,
    #[serde(default = "default_trail_opacity")]
    pub opacity: f32,
    #[serde(default = "default_spawn_interval")]
    pub spawn_interval_ms: u32,
    #[serde(default = "default_particle_size")]
    pub particle_size: u32,
    #[serde(default = "default_color_mode")]
    pub color_mode: String,
    #[serde(default = "default_fixed_color")]
    pub fixed_color: String,
    /// 命名空间参数表：每个 Lua 脚本特效的参数以 `{脚本id}.{参数key}` 为键存于此，
    /// 与上面 7 个内置共享字段互不干扰。脚本声明的参数经主窗口动态 UI 写入这里，
    /// 控制器再按 `{id}.` 前缀过滤还原成「该特效自己的参数表」喂给 Lua。
    #[serde(default)]
    pub extra: HashMap<String, Value>,
}

impl Default for TrailDetail {
    /// ★ 必须与 Python `DEFAULT_CONFIG["trail"]["trail_settings"]` 逐字段一致。
    /// 早先这里用 `#[derive(Default)]`，得到全 0 / 空串——与 Python 不符，且会让
    /// 控制面板的滑条（值域非 0 起）在首帧把配置"修正"成越界的下限值。
    fn default() -> Self {
        Self {
            fade_duration: 1.0,
            density: 5,
            opacity: 0.5,
            spawn_interval_ms: 100,
            particle_size: 5,
            color_mode: "rainbow".into(),
            fixed_color: "#FFFF00".into(),
            extra: HashMap::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct KeyDisplaySettings {
    /// ★ 本功能卡片的开关（原「全局设置 → 功能总开关 → 击键回显」，已下沉到功能页）。
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_placement")]
    pub placement: String,
    #[serde(default)]
    pub top_offset: i32,
    #[serde(default = "default_bottom_offset")]
    pub bottom_offset: i32,
    #[serde(default)]
    pub left_offset: i32,
    #[serde(default)]
    pub right_offset: i32,
    #[serde(default = "default_popup_width")]
    pub popup_width: u32,
    #[serde(default = "default_opacity")]
    pub opacity: f32,
    #[serde(default = "default_fade_delay")]
    pub fade_delay: u32,
    #[serde(default = "default_font_size")]
    pub font_size: u32,
    #[serde(default = "default_font_color")]
    pub font_color: [u8; 4],
    #[serde(default = "default_fun_color")]
    pub fun_color: [u8; 4],
    #[serde(default = "default_symbol_color")]
    pub symbol_color: [u8; 4],
    #[serde(default = "default_bg_color")]
    pub bg_color: [u8; 4],
    #[serde(default = "default_merge_interval")]
    pub merge_interval: f32,
    #[serde(default = "default_display_mode")]
    pub display_mode: String,
    // 「显示鼠标按键」的独立开关已删（用户口径）：与模式
    // 下拉的「排除鼠标」重复。运行时由 `display_mode` 派生（只有「全部」回显鼠标），
    // 见 `key_display::settings::from_config`。旧配置里的 `show_mouse` 键被静默忽略
    // （本结构体未开 `deny_unknown_fields`）。
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DrawingSettings {
    /// ★ 本功能卡片的开关（原「全局设置 → 功能总开关 → 屏幕书写」，已下沉到功能页）。
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub hotkeys: DrawingHotkeys,
    #[serde(default = "default_pens")]
    pub pens: Vec<Pen>,
}

pub(crate) fn default_pens() -> Vec<Pen> {
    vec![
        Pen {
            color: "#000000FF".into(),
            width: 4,
            style: "solid".into(),
        },
        Pen {
            color: "#FF000040".into(),
            width: 30,
            style: "solid".into(),
        },
        Pen {
            color: "#00FF00FF".into(),
            width: 4,
            style: "dashed".into(),
        },
    ]
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DrawingHotkeys {
    #[serde(default = "default_hk_screen")]
    pub draw_hk_screen: String,
    #[serde(default = "default_hk_white")]
    pub draw_hk_white: String,
    #[serde(default = "default_hk_pen1")]
    pub draw_hk_pen1: String,
    #[serde(default = "default_hk_pen2")]
    pub draw_hk_pen2: String,
    #[serde(default = "default_hk_pen3")]
    pub draw_hk_pen3: String,
    // ── 以下各键的行序 = [`crate::core::hotkeys::DRAW_TOOL_ORDER`]（工具栏按钮序）──
    #[serde(default = "default_hk_line")]
    pub draw_hk_line: String,
    #[serde(default = "default_hk_arrow")]
    pub draw_hk_arrow: String,
    #[serde(default = "default_hk_rect")]
    pub draw_hk_rect: String,
    #[serde(default = "default_hk_ellipse")]
    pub draw_hk_ellipse: String,
    #[serde(default = "default_hk_text")]
    pub draw_hk_text: String,
    /// 序号贴纸（新增）：切到「序号」工具，点一下盖一个带编号的圈。
    ///
    /// 出厂**留空**（空串 = 停用）。工具栏里这个动作本来只有图标按钮，而它是教学标注里
    /// 用得最多的一把键（写步骤编号），配了键位才划得来；出厂给键位反而会和 `0`~`9`
    /// 那排数字键抢位置，也让"出厂就带键位"的标注页多一条用户没要求的绑定。
    #[serde(default = "default_hk_stamp")]
    pub draw_hk_stamp: String,
    /// 马赛克：拖一个矩形把那块画面打码。出厂 `0`。
    #[serde(default = "default_hk_mosaic")]
    pub draw_hk_mosaic: String,
    /// 橡皮擦。出厂 `4`。
    ///
    /// ★ 字段顺序与工具栏按钮序、界面行序同源（`core::hotkeys::DRAW_TOOL_ORDER`）：
    /// 橡皮擦排在马赛克**之后**——按 4 键切橡皮，与工具栏上第四格是同一个位置。
    #[serde(default = "default_hk_eraser")]
    pub draw_hk_eraser: String,
}

impl Default for DrawingHotkeys {
    /// ★ 必须与 Python `DEFAULT_CONFIG["drawing"]["hotkeys"]` 逐字段一致。
    /// serde 的 `default = "fn"` 只作用于**反序列化**；若这里手写的 `Default`
    /// 漏项，`Config::default()` 就会让对应工具键变成空串。新增键时两处必须同源。
    /// （Python 甚至专门在启动时 `hks.setdefault(...)` 把默认值写进配置文件，就是为了
    /// 绕开同类问题；我们一次写对即可。）
    fn default() -> Self {
        Self {
            draw_hk_screen: default_hk_screen(),
            draw_hk_white: default_hk_white(),
            draw_hk_pen1: default_hk_pen1(),
            draw_hk_pen2: default_hk_pen2(),
            draw_hk_pen3: default_hk_pen3(),
            draw_hk_line: default_hk_line(),
            draw_hk_arrow: default_hk_arrow(),
            draw_hk_rect: default_hk_rect(),
            draw_hk_ellipse: default_hk_ellipse(),
            draw_hk_text: default_hk_text(),
            draw_hk_stamp: default_hk_stamp(),
            draw_hk_mosaic: default_hk_mosaic(),
            draw_hk_eraser: default_hk_eraser(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Pen {
    #[serde(default = "default_pen_color")]
    pub color: String,
    #[serde(default = "default_pen_width")]
    pub width: u32,
    #[serde(default = "default_pen_style")]
    pub style: String,
}

/// 屏幕截图设置。
///
/// ★ 开关架构（两道闸）：卡标题栏的 `enabled` + 快捷键为空串——任一关上
/// 即不可触发。普通截图/贴图/长截图/宽截图都受这一总开关管辖。
/// ★ 普通截图两把快捷键出厂留空（用户口径，与放大镜快捷键同款）：
/// 功能开关本来就出厂关闭，出厂键位只是摆设；想用哪个自己在面板里配。
///
/// ★ 精简（用户口径）：截图**一定**进剪贴板、**一定**收进贴图环、贴图窗
/// **一定**描边、右键**一定**能另存为——这些都不再是开关。"上次选区截图""保存目录"
/// "保存后提示"三个功能整体删除：留档改由「贴图右键 → 另存为」按需触发，程序自身的
/// 临时产物统一落到 `temp/screenshot`（见 `core::paths::module_temp_dir`）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ScreenshotSettings {
    /// 功能开关（面板「截图与贴图」卡标题栏的选框）。关 = 本结构下的截图/贴图快捷键
    /// 全部不响应。出厂未勾选（所有功能默认全关）。
    #[serde(default)]
    pub enabled: bool,
    /// 截图键（**UI 行名**「截图」，去掉「快捷键」三字；区域选择 → 剪贴板 +
    /// 临时留档）。空串 = 停用。
    #[serde(default = "default_hk_screenshot")]
    pub hotkey: String,
    /// ★ 截图后贴图键（**UI 行名**「截图后贴图」；区域选择 → 剪贴板 + 钉到桌面）。空串 = 停用。
    #[serde(default = "default_hk_screenshot_pin")]
    pub hotkey_pin: String,
    /// ★ 贴图键（**UI 行名**「贴图」；按剪贴板历史顺序把图文钉到桌面——图片 1:1、
    /// 文本栅格化成位图；文件条目跳过。多次按 = 沿历史往前翻，翻到深度上限绕回最新）。
    ///
    /// ★ 换源：素材从"本次运行的贴图环"改成**剪贴板历史**
    /// （`platform::clipboard_history`）——环只在本次进程里攒内容，重启即空，
    /// 于是用户连续按贴图键只会在那一两条之间来回（"只是重复贴图同一段文字"）。
    /// 剪贴板模块关着时仍退回老路（读当前剪贴板 + 环）。空串 = 停用。
    #[serde(default = "default_hk_pin_clipboard")]
    pub hotkey_pin_clipboard: String,
    /// ★ 长截图快捷键（**开始 / 结束**一键开关，同录屏）：框一块区域 → 滚动页面 →
    /// 再按一次结束（或页面停止滚动后自动收工）。产物进剪贴板 + `temp/screenshot`
    /// 留档。空串 = 停用。受 `enabled` 管辖（关掉「截图与贴图」卡，这把键一并失效）。
    #[serde(default = "default_hk_scroll")]
    pub hotkey_scroll: String,
    /// ★ 宽截图快捷键：与长截图同一套交互/拼接，方向**向右**——用户横向
    /// 滚动页面（宽表格、横向时间线），每帧转置后喂同一个拼接器。空串 = 停用。
    /// 受 `enabled` 管辖。
    #[serde(default = "default_hk_scroll_wide")]
    pub hotkey_scroll_wide: String,
    /// ★ 贴图回溯深度（"最多支持 pin 最近的 N 个内容"）。默认 10。
    ///
    /// ★ 起它约束的是**剪贴板历史的回溯深度**（贴图素材换源，见
    /// `runtime::snap` 模块头）：连按贴图键只在前 N 条图文之间循环。剪贴板模块关着时
    /// 仍约束本地贴图环的容量（那一档同时还决定剪贴板轮询常驻的位图数）。
    #[serde(default = "default_pin_ring_cap")]
    pub pin_ring_cap: usize,
    /// ★ 截图自动加边框（用户口径）：档位 `"none"`（无，出厂）/ `"single"`
    /// （单层 1px）/ `"double"`（双层 1px+1px）。选了边框后每次截图完成，给裁剪产物四周
    /// 烘边框进**像素**（另存 / 复制 / 贴图三条输出路全部带着）——背景是白底截图贴白底
    /// 文档时边界消失；与贴图窗**显示层**的描边是两回事（那个只活在屏幕上，另存不带走）。
    /// 双层 = 一深一浅两圈，任何背景色下至少有一层能和背景拉开（与贴图窗两层描边同一
    /// 条设计结论）。宽度恒 1px/层不设开关（用户原话"宽度 1px"）。
    /// ★ 作用域（三次修订后）：普通截图（含 Ctrl 编辑态）+ 长截图 / 宽截图。
    /// GIF 录制的边框是 [`GifSettings::border_mode`] 那份**独立配置**（用户
    /// 口径："我们只是复用那些 UI 和函数，而不是让截图控制 gif"——档位表与出厂色共用，
    /// 值各存各的），每帧垫边；MP4 录制不做。
    #[serde(default = "default_shot_border_mode")]
    pub border_mode: String,
    /// 边框**第一层**（紧贴图片）颜色：`#RRGGBB` 或 `#RRGGBBAA`（α 在末尾，全项目同口径）。
    /// 出厂纯黑 `"#000000"`。解析失败时运行期兜底纯黑继续（与 Lua `hex_to_rgb` 同一条
    /// 纪律：配置毒值不该让截图失效），面板回写走取色器。
    #[serde(default = "default_shot_border_color")]
    pub border_color: String,
    /// 边框**第二层**（外围）颜色，出厂纯白 `"#FFFFFF"`。只在 [`Self::border_mode`] =
    /// `"double"` 时使用；兜底纪律同上。
    #[serde(default = "default_shot_border_color_outer")]
    pub border_color_outer: String,
}

/// 纯录音（M4A）设置—— 拍板的最小面。 用户口径修订：不再独立开卡、
/// 也不再设独立开关——「仅录音」作为一行快捷键放进「视频录制 > 快捷键」子卡；
/// ★★ **不受 `record.enabled` 管辖**（实测拍板：录音是独立功能，
/// 用户关掉视频录制卡后仅录音照常工作），热键留空即停用；音源/降噪沿用同卡
/// 「声音」子卡的 `record.record_mic / record_speaker / mic_denoise`（降噪就在眼前，
/// 不用两头找）。它不再是独立设置卡。
/// ★ 封装格式只有 m4a 一档：WAV 选项当日提出当日撤销（用户："特地多一个选项根本
/// 没必要"），字段不保留，旧配置里的 `format` 键被 serde 静默忽略。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct AudioRecordSettings {
    /// 仅录音快捷键（**开始 / 停止**一键开关，3 秒倒计时后开录）。空串 = 停用。
    #[serde(default)]
    pub hotkey: String,
}

/// 屏幕录制设置。
///
/// ★ 用户口径：录制快捷键改**一键开关** —— 按一下开始（3 秒倒计时后录），
/// 再按一下停止并落盘。原「停止快捷键」（`stop_hotkey`）字段**直接删除**：两把键要多占一个
/// 全局快捷键，"按 A 却停了 B"本身就是歧义源。本结构体没开 `deny_unknown_fields`，
/// 旧配置里那行会被静默忽略，所以不需要迁移代码（GIF 同理，见 [`GifSettings`]）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RecordSettings {
    /// 功能开关（面板「视频录制」卡标题栏的选框）。关 = 录屏快捷键不响应。
    /// 出厂改未勾选（所有功能默认全关）。
    #[serde(default)]
    pub enabled: bool,
    /// 录屏快捷键（**开始 / 停止**一键开关）。空串 = 停用。
    #[serde(default = "default_hk_record")]
    pub hotkey: String,
    /// 选区录屏快捷键：复用 GIF 选框，框好后直接进 3 秒倒计时录这块区域（MP4）。
    /// 空串 = 停用。与 `hotkey`（整屏录）并存，两把独立、互不影响。
    #[serde(default = "default_hk_record_region")]
    pub region_hotkey: String,
    /// MP4 时间裁剪快捷键：打开最近一次录像的裁剪窗（区间导出）。空串 = 停用。
    #[serde(default = "default_hk_record_trim")]
    pub trim_hotkey: String,
    /// 帧率。档位见 [`RECORD_FPS_LABELS`]（15 / 30 / 60），出厂 30。
    #[serde(default = "default_fps")]
    pub fps: u32,
    /// 分辨率档下标，指向 [`RECORD_RESOLUTION_LONG_EDGE`]：
    /// 0=原始 1=720p 2=1080p 3=1440p 4=2160p（清晰度升序，第一个仍是「原始」）。
    /// 老配置（旧顺序 `原始/1080p/720p/...`）的下标由 `Config::migrate_resolution_order`
    /// 一次性重映射，避免静默变义。
    #[serde(default)]
    pub resolution: u32,
    /// 硬件编码策略，指向 [`RECORD_HARDWARE_LABELS`]：0=自动 1=关闭。
    #[serde(default)]
    pub hardware: u32,
    /// **码率**档，取值见 [`RECORD_BITRATE_VALUES`]：`"auto"` 或 kbps 数字串
    /// （`"4000"` / `"8000"` / …）。用哪个由 [`Self::bitrate_kbps`] 收敛。
    ///
    /// 字段名原本是 `quality`（旧显示名「画质」，容易被读成"也管清晰度"）；`alias`
    /// 让存量配置原样读出，不需要迁移脚本。
    ///
    /// ★★ 类型从 `u32`（档位下标）改成 `String`（自描述取值）是有意的：档位表要加
    /// 高档位，而"下标"的语义一旦变化，老配置的 `bitrate: 1` 会从 8 Mbps **静默**
    /// 变成 4 Mbps —— 用户只会觉得"画质怎么突然糊了"，几乎不可能自己查出来。
    /// 取值写进字符串后，加档位不影响老配置；老的**数字下标**仍能读入，见 [`de_bitrate`]。
    #[serde(
        default = "default_bitrate",
        deserialize_with = "de_bitrate",
        alias = "quality"
    )]
    pub bitrate: String,
    /// 是否把鼠标光标画进画面（DXGI 桌面复制本身不含光标）。
    #[serde(default = "default_true")]
    pub show_cursor: bool,
    /// 录完弹桌面提示（右下角，含「打开文件夹」入口；用户手动关闭）。
    // ★ 此字段已废弃（用户口径：录制完总是需要提示），保留 serde 别名兼容旧配置。
    #[serde(default = "default_true", skip_serializing)]
    #[allow(dead_code)]
    pub notify: bool,
    /// 是否采集麦克风声音。★ 与 [`Self::mic_device`] 合起来表示**三态来源**
    /// （关闭 / 跟随默认 / 指定设备），读写请走 [`Self::mic_source`] / [`Self::set_mic_source`]。
    ///
    /// ★ 用户口径：出厂 **开**（配合空设备名 = 「跟随系统默认」），
    /// 不再是 `false`（关闭）。理由是"录屏带麦克风"是绝大多数录屏的默认预期，
    /// 出厂关闭会让第一次录出来的视频没有声音，而这类失败不可逆（录完了才发现）。
    #[serde(default = "default_true")]
    pub record_mic: bool,
    /// 是否采集系统声音（扬声器 / 桌面音频）。同一套三态，见 [`Self::speaker_source`]。
    ///
    /// ★ 与 [`Self::record_mic`] 同一晚改为出厂 **开**（= 「跟随系统默认」）。
    #[serde(default = "default_true")]
    pub record_speaker: bool,
    /// 麦克风降噪档位（`off` / `weak` / `medium` / `strong`）。
    ///
    /// 单一下拉：关闭 / 弱 / 中 / 强。底层是 **RNNoise 神经网络降噪**
    /// （Xiph RNNoise 算法的纯 Rust 移植，即 Cargo 依赖 `nnnoiseless`，零 C 依赖）；
    /// `weak`/`medium`/`strong` 对应不同的「干湿混合比」（50% / 80% / 100%，
    /// 见 `audio_capture::DenoiseStrength`）—— 同一份模型，只改降噪后信号混入多少。
    /// ★ 出厂改**中**（历史值 `off`），见 [`default_mic_denoise`]。
    ///
    /// ★ 遗留取值 `gate` / `spectral` / `rnnoise` 由 `Self::migrate_denoise` 规整为
    /// `medium` —— 不再有独立的「噪声门」档，RNNoise 已覆盖其场景。
    #[serde(default = "default_mic_denoise")]
    pub mic_denoise: String,
    /// 指定麦克风设备（友好名；空串 = 跟随系统默认）。来源列表由
    /// `audio_capture::list_mic_devices` 提供。**只在 `record_mic` 为真时有意义**。
    #[serde(default)]
    pub mic_device: String,
    /// 指定系统声音设备（友好名；空串 = 跟随系统默认）。loopback 采集的来源；
    /// 列表由 `audio_capture::list_speaker_devices` 提供。
    #[serde(default)]
    pub speaker_device: String,
    /// 纯录音（M4A；屏幕页第四卡，#3）：只收开关与一键开关快捷键，
    /// 音源/降噪沿用本结构体的 `record_mic / record_speaker / mic_denoise`。
    #[serde(default)]
    pub audio: AudioRecordSettings,
}

/// 音频来源的**三态**：`None` = 关闭；`Some("")` = 跟随系统默认；`Some(名)` = 指定设备。
///
/// ★ 为什么存储层仍是「开关 + 设备名」两个字段、而不是改成 `Option<String>`：
/// 两字段方案对**存量配置零迁移**（老 JSON 的 `record_mic: true` + `mic_device: "耳机"`
/// 天然就是"指定设备"），换成 `Option<String>` 得写自定义反序列化才能兼容旧键，
/// 而旧键一旦读错就是"录音突然没声"这种最难查的故障。
/// 三态只在这四个方法里收敛成一个概念 —— 面板与运行时都只跟 `Option<&str>` 打交道，
/// 不会再出现"开关说关、来源却指着一个设备"这种两处口径打架。
impl RecordSettings {
    /// 麦克风来源三态。
    pub fn mic_source(&self) -> Option<&str> {
        if self.record_mic {
            Some(self.mic_device.as_str())
        } else {
            None
        }
    }
    /// 写麦克风来源三态。`Some("")` = 跟随系统默认。
    pub fn set_mic_source(&mut self, src: Option<&str>) {
        match src {
            None => self.record_mic = false,
            Some(name) => {
                self.record_mic = true;
                self.mic_device = name.to_string();
            }
        }
    }
    /// 系统声音来源三态。
    pub fn speaker_source(&self) -> Option<&str> {
        if self.record_speaker {
            Some(self.speaker_device.as_str())
        } else {
            None
        }
    }
    /// 写系统声音来源三态。`Some("")` = 跟随系统默认。
    pub fn set_speaker_source(&mut self, src: Option<&str>) {
        match src {
            None => self.record_speaker = false,
            Some(name) => {
                self.record_speaker = true;
                self.speaker_device = name.to_string();
            }
        }
    }

    /// 本次录制的目标码率（kbps）；选「自动」返回 `None`。
    ///
    /// ★ 为什么"自动"不能在这里算成数字、要交给录屏器：自动档要按**最终输出尺寸**
    /// 定（原始分辨率在不同屏幕上差好几倍），而输出尺寸要等桌面复制会话建好、
    /// 拿到 `DXGI_OUTDUPL_DESC.ModeDesc` 之后才知道（见 `recorder::Session::open`）。
    /// 在这里算只能拿到"原始分辨率"这个未知量，等于瞎猜。
    ///
    /// 固定档的取值被手改成无法解析的内容时也返回 `None`（回落自动）—— 宁可给出一个
    /// 按分辨率算出来的合理数字，也不要回落成 0（那会让编码器按自己的默认值编，
    /// 用户看到的码率与面板显示的完全无关）。
    pub fn bitrate_kbps(&self) -> Option<u32> {
        match self.bitrate.as_str() {
            "auto" => None,
            other => other.parse().ok(),
        }
    }
}

/// 虚拟键盘设置。
///
/// 与击键回显并列：击键回显是"打出什么字"，虚拟键盘是"按的是哪个键位"。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct VirtualKeyboardSettings {
    /// 本功能卡片的开关（唯一开关，在「虚拟键盘」父卡标题行）。
    #[serde(default)]
    pub enabled: bool,
    /// 方案 id = `assets/Keyboard/layouts/<id>.layout.json` 的文件名（去 `.layout.json`），
    /// 也兼容旧平铺单文件方案与自包含 bundle。
    ///
    /// 内置兜底两套新格式布局（`ansi_104` / `ansi_60`，见 `registry::BUILTIN_LAYOUTS`）；
    /// 用户往方案目录里丢一个 JSON 文件就能在下拉里看到并使用，不需要改配置也不需要重编译。
    #[serde(default = "default_vk_layout")]
    pub layout: String,
    /// 风格 id = `assets/Keyboard/styles/<id>.style.json`。固定风格 bundle 忽略此项。
    #[serde(default = "default_vk_style")]
    pub style: String,
    #[serde(default = "default_placement")]
    pub placement: String,
    /// 四向偏移（屏幕宽/高的**百分比** 0–50）。
    ///
    /// ★ 起是 `f32`（原 `i32`）：用户把水平偏移定在 **0.5%**，整数存不下，
    /// 面板滑条步长同步改成 0.5、显示一位小数。老配置里写的是整数（`5`），
    /// serde 从 JSON 整数读 `f32` 是合法的，无需迁移。
    #[serde(default)]
    pub top_offset: f32,
    #[serde(default = "default_vk_bottom_offset")]
    pub bottom_offset: f32,
    #[serde(default)]
    pub left_offset: f32,
    #[serde(default = "default_vk_right_offset")]
    pub right_offset: f32,
    /// 旧桌宠 `margin` 的一次性迁移落点（屏幕像素，仅旧桌宠启用配置写入）。
    /// 当前面板不编辑它；新装/坏配置默认 0，避免旧版缺省 24px 误套到新配置。
    #[serde(default)]
    pub legacy_margin_px: i32,
    /// 一个标准键（1u）的边长（逻辑像素）。整块键盘由它等比放大缩小。
    #[serde(default = "default_vk_key_size")]
    pub key_size: u32,
    /// 键间空隙（逻辑像素）。由风格 `tokens.gap` 决定，旧字段只读迁移。
    #[serde(default = "default_vk_gap", skip_serializing)]
    pub gap: u32,
    /// 整块键盘的总不透明度（容器级乘子）。
    ///
    /// 与「键帽色/按下色/描边色/文字色」各自的 alpha 是**相乘**关系：
    /// `最终 alpha = 总不透明度 × 元素 alpha`（与击键回显同构；分析定案，
    /// 历史归档已随 `temp/` 一次性区清理）。
    #[serde(default = "default_opacity")]
    pub opacity: f32,
    /// **按键高亮开关**（出厂开）：开 = 按住期间显示按下色/发光/按下图，松开立即熄灭；
    /// 关 = 完全不显示按下视觉。只管视觉，不管几何下沉——下沉由
    /// [`press_sink`](Self::press_sink) 配合真实按住驱动（0 = 关闭下沉）。
    #[serde(default = "default_vk_highlight")]
    pub highlight: bool,
    /// 按下时键帽的**下沉幅度**（逻辑像素，随整体缩放；0 = 关闭），出厂 3。
    ///
    /// 全局设置：面板写在 `virtual_keyboard.press_sink`（或按布局的
    /// `params.defaults.pressSink`），所有风格共用；下沉跟随真实按住状态，
    /// 松开即弹，与「按键高亮」(`highlight`) 的余晖互不影响（拆分；
    /// 旧 `hold` 字段已删除，原 intra-doc 链接指向不存在的项）。
    #[serde(default = "default_vk_press_sink")]
    pub press_sink: f32,
    /// 键帽描边**粗细**（**物理像素**，不随 DPI/整体缩放——延续原 1px 恒定口径；
    /// 0.5~4.0），出厂 1.0。
    ///
    /// ★ 2026-12-15 用户拍板全局化（原桌宠 config 专属 `keyboard_pet.key_border_width`
    /// 退役）：面板写在 `virtual_keyboard.border_width`（或按布局的
    /// `params.defaults.borderWidth`），出现在「整体」组卡——vk 矢量键帽与键盘桌宠
    /// 的键帽描边同吃这一个值，两页同步。
    #[serde(default = "default_vk_border_width")]
    pub border_width: f32,
    /// 键帽图例字号（逻辑像素）。由风格 `tokens.font_size` 决定，旧字段只读迁移。
    #[serde(default = "default_vk_font_size", skip_serializing)]
    pub font_size: u32,
    /// 键帽底色。由风格 `tokens.fill` 决定，旧字段只读迁移。
    #[serde(default = "default_vk_key_color", skip_serializing)]
    pub key_color: [u8; 4],
    /// 按下时的键帽底色。由风格 `states.pressed.fill` 决定。
    #[serde(default = "default_vk_press_color", skip_serializing)]
    pub press_color: [u8; 4],
    /// 键帽描边色。由风格 `tokens.border` 决定。
    #[serde(default = "default_vk_border_color", skip_serializing)]
    pub border_color: [u8; 4],
    /// 图例文字色。由风格 `tokens.text` 决定。
    #[serde(default = "default_font_color", skip_serializing)]
    pub text_color: [u8; 4],
    // ── 2.x 新增字段 ──
    /// 键帽圆角半径（逻辑像素）。`0` = **直角**。
    /// 由风格 `tokens.radius` 决定，旧字段只读迁移。
    #[serde(default = "default_vk_corner_radius", skip_serializing)]
    pub corner_radius: u32,
    /// 鼠标穿透（`WS_EX_TRANSPARENT`）。勾选 = 纯展示：点击直接落到下面的窗口。
    ///
    /// 不勾 = 可点击：鼠标落在键帽范围内时**由我们吃掉**（下层窗口收不到、前台焦点不变），
    /// 命中哪颗键就注入哪颗键；落在键盘以外的地方照常穿透。
    ///
    /// ★ 出厂 **true**（用户要求三个窗口行为都默认开启）：104 键铺开要占
    /// 近千像素宽，默认把这么大一块的鼠标事件吃掉太具侵入性。要"点键盘输入"就把这一项
    /// 取消勾选 —— 那个能力本身一直在，只是默认不接管鼠标。
    #[serde(default = "default_true")]
    pub click_through: bool,
    /// 注入甄别：开启后，外部程序（宏/脚本/按键精灵）注入的按键不再点亮虚拟键盘。
    /// 真实物理击键、以及点击虚拟键盘自己注入的键，不受影响。出厂 false = 现行行为。
    /// 暂无面板控件，配置文件手改（`virtual_keyboard.reject_external_inject = true`）。
    #[serde(default)]
    pub reject_external_inject: bool,
    /// 全局缩放倍率：键帽、空隙、字号、圆角、侧壁厚度一起缩。
    ///
    /// 起是**全局设置**：面板写在 `virtual_keyboard.scale`（或按布局的
    /// `params.defaults.scale`），存进配置顶层，切风格不变；`tokens.scale` 已不参与
    /// 解析（旧风格的覆盖在启动时由 `migrate_scale_to_settings` 抬升到这里后删除）。
    #[serde(default = "default_vk_scale")]
    pub scale: f32,
    /// **整体色相偏移**（角度，-180..=180，出厂 0 = 不改色）。
    ///
    /// 全局视觉变换：作用在解析后的每个矢量颜色与皮肤位图像素上，不改风格 JSON、
    /// 也不改用户逐色覆盖；灰阶与 alpha 保持不变。「风格/位置/窗口」卡的滑条写
    /// `params[布局].defaults.hueShift`，此项是无覆盖时的兜底。
    #[serde(default)]
    pub hue_shift: f32,
    /// 三维视角（度）：X 俯仰 / Y 偏航 / Z 平面旋转，0/0/0 = 正对画面。
    /// 统一键盘视角：仅键盘与桌宠两种类型共用同一份（桌宠额外叠加 180° 翻转）。
    #[serde(default)]
    pub view_rot_x: f32,
    #[serde(default)]
    pub view_rot_y: f32,
    #[serde(default)]
    pub view_rot_z: f32,
    /// ★ **方案控件的用户取值**：`方案 id → 控件 id → 值`。
    ///
    /// 虚拟键盘「风格/位置/窗口」与各风格分组卡下的方案控件是**方案 JSON 声明出来的**
    /// （没声明就由代码补齐一套预设，见 `virtual_keyboard::vk_config::controls_of`），
    /// 所以用户调过的值按"当前方案 + 控件 id"记 —— 详见 `virtual_keyboard` 模块说明，
    /// 每个布局各存一桶、互不干涉（切换布局不重置别的布局的窗口项；风格覆盖另按风格 id
    /// 存在 `style_overrides`，只有切换风格才刷回默认）。
    /// 这表只存"用户改过的那部分"：没动的项不写（值与方案默认相同就删键），
    /// 于是配置文件里不会出现一整屏的默认值。
    #[serde(default)]
    pub params: BTreeMap<String, BTreeMap<String, ParamValue>>,
    /// 风格覆盖：`风格 id → 路径 → 值`。路径示例：`tokens.gap` /
    /// `roles.key.function.idle.fill`。固定风格 bundle 用其 id 作为键。
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub style_overrides: BTreeMap<String, BTreeMap<String, ParamValue>>,
}

/// 一个方案控件的值。
///
/// 只有三种形态，与控件类型一一对应（`range` → `Float`，`color` → `Color`，
/// `bool` → `Bool`）。落盘是裸 JSON 标量：`14.0` / `"#1F6FEB"` / `true`，
/// 不包一层 `{"t":..}`，配置文件保持可读。
///
/// ★ **不能用 `#[serde(untagged)]`**（踩坑）：untagged 按声明顺序试
/// 匹配，`Color(String)` 会吃掉**一切**字符串，排在后面的 `Str` 永远不可达——
/// 用户在面板选「无」存下的 `Str`，重启读回变成 `Color("无（矢量绘制）")`，
/// `accepts()` 按 Str 校验直接丢弃，用户的选择被静默回退。所以反序列化必须
/// **按内容分派**（见下方手写 impl）：能解析成色值的字符串落 `Color`，其余落 `Str`。
// Serialize 仍走 untagged（裸标量落盘）；Deserialize 是上方手写的按内容分派版。
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(untagged)]
pub enum ParamValue {
    Bool(bool),
    Float(f32),
    /// `#RRGGBB` 或 `#RRGGBBAA`。解析失败时该值被忽略（退回方案默认）。
    Color(String),
    /// 自由文本：虚拟键盘的皮肤图选择（文件名，空串 = 无/回退风格声明）。
    Str(String),
}

impl<'de> serde::Deserialize<'de> for ParamValue {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        struct ParamValueVisitor;
        impl<'de> serde::de::Visitor<'de> for ParamValueVisitor {
            type Value = ParamValue;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("bool, number, or string")
            }
            fn visit_bool<E>(self, v: bool) -> std::result::Result<Self::Value, E> {
                Ok(ParamValue::Bool(v))
            }
            fn visit_i64<E>(self, v: i64) -> std::result::Result<Self::Value, E> {
                Ok(ParamValue::Float(v as f32))
            }
            fn visit_u64<E>(self, v: u64) -> std::result::Result<Self::Value, E> {
                Ok(ParamValue::Float(v as f32))
            }
            fn visit_f64<E>(self, v: f64) -> std::result::Result<Self::Value, E> {
                Ok(ParamValue::Float(v as f32))
            }
            fn visit_str<E>(self, v: &str) -> std::result::Result<Self::Value, E> {
                // 按内容分派：可解析成色值的字符串 → Color；其余自由文本 → Str。
                // ★ 必须带前导 `#`——生产写侧（`ui::model::color_hex`）永远
                // 带 #，而 `Argb::parse_hex` 兼容裸十六进制；不收口的话自由文本
                // Str（如恰好 6/8 位 hex 的文件名 "abcdef12"）落盘再读回会被改判
                // Color，序列化不对称。
                if v.starts_with('#') && crate::core::color::Argb::parse_hex(v).is_some() {
                    Ok(ParamValue::Color(v.to_string()))
                } else {
                    Ok(ParamValue::Str(v.to_string()))
                }
            }
            // ★ 兜底：null / 数组 / 对象也各解出一个 ParamValue（回落空字符串），
            // 而不是走 serde 默认的 invalid_type 错误。理由同 de_bitrate——单个异常
            // 参数值不该让整份 Config 反序列化失败、进而被备份+重置（persist.rs 会
            // 备份原文件后写回出厂默认，用户的全部设置一起归零）。与 de_live_bg 的
            // "认不出回默认"口径一致。
            fn visit_unit<E>(self) -> std::result::Result<Self::Value, E> {
                Ok(ParamValue::Str(String::new()))
            }
            fn visit_seq<A>(self, mut seq: A) -> std::result::Result<Self::Value, A::Error>
            where
                A: serde::de::SeqAccess<'de>,
            {
                // 消费掉内容：保留对未知形状的容忍，值本身无意义，回落空串。
                while seq.next_element::<serde_json::Value>()?.is_some() {}
                Ok(ParamValue::Str(String::new()))
            }
            fn visit_map<A>(self, mut map: A) -> std::result::Result<Self::Value, A::Error>
            where
                A: serde::de::MapAccess<'de>,
            {
                while map
                    .next_entry::<serde_json::Value, serde_json::Value>()?
                    .is_some()
                {}
                Ok(ParamValue::Str(String::new()))
            }
        }
        deserializer.deserialize_any(ParamValueVisitor)
    }
}

impl ParamValue {
    /// 取浮点值；类型不符时 `None`（调用方退回默认）。
    pub fn as_f32(&self) -> Option<f32> {
        match self {
            ParamValue::Float(v) => Some(*v),
            _ => None,
        }
    }

    /// 取颜色；类型不符或色值写坏时 `None`。
    pub fn as_argb(&self) -> Option<crate::core::color::Argb> {
        match self {
            ParamValue::Color(s) => crate::core::color::Argb::parse_hex(s),
            _ => None,
        }
    }

    /// 取布尔值；类型不符时 `None`。
    pub fn as_bool(&self) -> Option<bool> {
        match self {
            ParamValue::Bool(v) => Some(*v),
            _ => None,
        }
    }

    /// 取文本值；类型不符时 `None`。
    pub fn as_str(&self) -> Option<&str> {
        match self {
            ParamValue::Str(v) => Some(v),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct GeneralSettings {
    /// 工作文件夹自动清理阈值（**天**；0 = 永不，出厂默认）。
    ///
    /// 每次程序启动执行一次：递归检查 `<exe>/temp`，**修改时间早于 N 天前**的文件
    /// 直接删除，随后自底向上清掉因此变空的子目录（根目录不删）。0/7/30/180 四档
    /// 由设置页「工作文件夹 → 自动清理」下拉选择（`ui::model::TEMP_CLEANUP_DAYS`）。
    #[serde(default)]
    pub temp_cleanup_days: u32,
    /// ★ 管理员权限启动（用户拍板 ）：勾选后**下一次启动**走 UAC 提权，
    /// 由设置页「系统」卡的勾选项控制（`main.rs` 启动分支读它）。
    ///
    /// 出厂**不勾** = 普通权限：启动链路单进程干净、无 UAC 弹窗；代价 = 提权窗口
    /// （任务管理器等）前台时低级钩子收不到输入，拖尾/击键回显等特效在其上冻结
    /// （1.0.0 启动即提权的原始动机，实测复现过）。勾选与否由用户自己权衡。
    /// 取消勾选后**无需任何中转**：用户手动退出再双击启动，经过 explorer 权限
    /// 自然回到普通（普通重启反而会继承管理员权限——这是绕开它的原因）。
    #[serde(default)]
    pub admin_launch: bool,
    /// ★ 录制倒计时桌面横幅（用户拍板“全部统一成『即将开始 N』+ 可关”）：
    /// 录屏 / GIF / 录音开录前的居中横幅。勾选（出厂）= 画「即将开始 3/2/1」；
    /// 不勾 = 照常 3 秒等待与可取消语义，只是不在桌面画横幅（有的用户不想要桌面大字）。
    /// 三个录制功能共用这一个开关 —— 提示函数也只有唯一一个入口（见 `draw_countdown_banner`）。
    #[serde(default = "default_true")]
    pub show_countdown: bool,
}

impl Default for GeneralSettings {
    /// ★ 必须与 serde 的字段默认值逐项一致（`show_countdown` 出厂开）。
    /// 只用 `#[derive(Default)]` 会让 `Config::default()`（首次启动、无 config.json）
    /// 得到 `false`，而读一份缺键的旧配置却得到 `true`——同一份出厂口径两副面孔。
    fn default() -> Self {
        Self {
            temp_cleanup_days: 0,
            admin_launch: false,
            show_countdown: true,
        }
    }
}

// 直播捕获窗的抠图底色：**出厂黑**（用户拍板：给颜色选择器，默认黑，
// 剩下让用户自己选；透明度那条路不提供——窗口捕获不吃 alpha，见 `live_window` 模块头）。
//
// ★ 实测代价要写在这里，别让用户自己踩：黑会撞键帽自身的近黑像素，色键一刀下去
// 连键盘一起抠穿（同日用户实测；NohBoard 的出厂底色是深蓝 `0,0,100`，
// `Keyboard\KeyboardStyle.cs:62`，就是为了避开这一撞）。所以《配置说明》里那句
// "键色与底色撞了就把底色换掉"是真话，不是免责条款。
/// 虚拟键盘画在哪个表面上（三选一）。
///
/// 用户口径：三个开关/互斥关系要收成**一个选择**——「键盘画在哪」同一时刻
/// 只有一个答案；「桌面 / 独立窗口 / 浏览器源」是它的三个取值。
///
/// ★ 枚举名与 JSON 值**别按旧字段名理解**：旧配置里的 `enabled`（开窗）与
/// `browser` 两个布尔已被本枚举取代，老配置在 `Config::load` 里一次性迁过来。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum LiveMode {
    /// 出厂：键盘画在桌面覆盖层上（与不直播时完全一致）。
    #[default]
    Desktop,
    /// 独立窗口：键盘搬进 `CurSeen 虚拟键盘` 那扇普通小窗，直播软件用「窗口捕获」抓它。
    Window,
    /// 浏览器源：本机 HTTP 服务，直播软件里加「浏览器源」→ 透明画面，桌面不出窗。
    Browser,
}

impl LiveMode {
    /// 面板下拉/分段控件用的下标顺序（也是迁入迁出的唯一映射）。
    pub const ALL: [LiveMode; 3] = [LiveMode::Desktop, LiveMode::Window, LiveMode::Browser];

    pub fn index(self) -> usize {
        match self {
            LiveMode::Desktop => 0,
            LiveMode::Window => 1,
            LiveMode::Browser => 2,
        }
    }

    /// 越界（手改配置/旧下标）回出厂「桌面」——那是最安全的一个：什么都不建、不监听。
    pub fn from_index(i: usize) -> Self {
        Self::ALL.get(i).copied().unwrap_or_default()
    }
}

/// 直播捕获设置。
///
/// 用户口径：**没有"桌面也画一份"**——同一份键盘画两遍没有意义：
/// **画面里只需要出现一次**。所以任一呈现面开着 = 键盘从覆盖层**搬进**那个表面；
/// 回到 [`LiveMode::Desktop`] = 搬回覆盖层（出厂形态）。
///
/// 已拆掉的字段（老配置里这些键一律被 serde 忽略，不需要迁移代码）：更早版本的
/// `mode` / `offset_*`（摆放三模式）、`route_trail` / `route_hover` / `route_key_display`
/// （多单元路由）、`bg_color`（拆掉后**又加回来了**——当初删它建立在"底色必然是黑"
/// 这个错前提上）、`route_virtual_keyboard`。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct LiveLayerSettings {
    /// 键盘画在哪：桌面 / 独立窗口 / 浏览器源（三选一，见 [`LiveMode`]）。
    #[serde(default, deserialize_with = "de_live_mode")]
    pub mode: LiveMode,
    /// 独立窗口**被用户拖到哪儿**（物理像素）。`[-1, -1]` = 没拖过，出厂按键盘包围盒摆。
    /// ★ 为什么要落盘：不记的话每次开窗都跳回键盘原位，用户刚拖好的位置白丢——
    /// 而这块画板会挡住它那一块的鼠标，"摆到不碍事的地方"是它的正常用法。
    #[serde(default = "default_live_pos")]
    pub pos: [i32; 2],
    /// 抠图底色（RGB + 固定不透明）。alpha 位保留只为与其它颜色字段同形（`[u8; 4]`），
    /// 面板上的选择器**不带透明度滑杆**，写回时一律钉 255。
    #[serde(default = "default_live_bg", deserialize_with = "de_live_bg")]
    pub bg: [u8; 4],
    /// 浏览器源**首选**端口（只绑 `127.0.0.1`，不对外）。首选被别的程序占用时服务会
    /// 自动顺延到后面的端口（见 `runtime::layer::web_out::PORT_FALLBACK_TRIES`），面板「复制地址」复制的是
    /// **实际**在用的地址。
    #[serde(default = "default_browser_port")]
    pub browser_port: u16,
}

impl Default for LiveLayerSettings {
    fn default() -> Self {
        Self {
            mode: LiveMode::Desktop,
            pos: default_live_pos(),
            bg: default_live_bg(),
            browser_port: default_browser_port(),
        }
    }
}

pub(crate) fn default_live_pos() -> [i32; 2] {
    [-1, -1]
}

/// 呈现方式反序列化：认不出的一律回「桌面」。
///
/// ★ 为什么不直接 derive：早期版本的 `live.mode` 存过 `"hidden"` 这类值，而外部标签
/// 枚举遇到未知字符串会让**整份配置**读失败（丢的不是一个字段，是用户全部设置）。
pub(crate) fn de_live_mode<'de, D>(d: D) -> std::result::Result<LiveMode, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::Deserialize;
    let v = serde_json::Value::deserialize(d)?;
    Ok(match v.as_str() {
        Some("window") => LiveMode::Window,
        Some("browser") => LiveMode::Browser,
        _ => LiveMode::Desktop,
    })
}

pub(crate) fn default_browser_port() -> u16 {
    8765
}

/// 键盘桌宠直播捕获用的默认端口。与虚拟键盘（8765）分开，避免两路浏览器源
/// 抢同一端口时其中一路被顶到不确定的顺延端口、直播软件里填的地址对不上。
pub(crate) fn default_pet_browser_port() -> u16 {
    8766
}

/// 键盘桌宠的直播捕获设置出厂值。除端口外与虚拟键盘一致：一律桌面模式
/// （= 不改现有行为，用户主动切到小窗/浏览器源才启用独立表面），位置跟随
/// 桌宠包围盒 `[-1,-1]`，底色同为出厂抠图黑。
pub fn default_pet_live() -> LiveLayerSettings {
    LiveLayerSettings {
        mode: LiveMode::Desktop,
        pos: default_live_pos(),
        bg: default_live_bg(),
        browser_port: default_pet_browser_port(),
    }
}

pub(crate) fn default_live_bg() -> [u8; 4] {
    [0, 0, 0, 255]
}

/// 底色反序列化：新格式是 `[r,g,b]` / `[r,g,b,a]` 数组；**老格式是字符串**
/// （更早版本存的是 "blue"/"green"/"magenta"）。
/// ★ 必须兼容：用户手上的 config.json 里就是 `"bg": "blue"`，直接按数组解会让**整份配置**
/// 读失败。认不出的值（含写歪的字符串）回默认黑，不报错。
pub(crate) fn de_live_bg<'de, D>(d: D) -> std::result::Result<[u8; 4], D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::Deserialize;
    let v = serde_json::Value::deserialize(d)?;
    let byte = |x: &serde_json::Value| x.as_u64().map(|n| n.min(255) as u8).unwrap_or(0);
    Ok(match v {
        serde_json::Value::Array(a) if a.len() >= 3 => [
            byte(&a[0]),
            byte(&a[1]),
            byte(&a[2]),
            if a.len() >= 4 { byte(&a[3]) } else { 255 },
        ],
        serde_json::Value::String(s) => match s.as_str() {
            // "blue" 是深蓝那一档（0,0,100），不是纯蓝——那是更早版本的实际取值。
            "green" => [0, 255, 0, 255],
            "magenta" => [255, 0, 255, 255],
            "blue" => [0, 0, 100, 255],
            _ => default_live_bg(),
        },
        _ => default_live_bg(),
    })
}

impl LiveLayerSettings {
    /// 独立窗口该不该存在。
    pub fn window_active(&self) -> bool {
        self.mode == LiveMode::Window
    }

    /// 浏览器源该不该在跑。
    pub fn browser_active(&self) -> bool {
        self.mode == LiveMode::Browser
    }

    /// 有没有任何一个直播呈现面开着（独立窗口 / 浏览器源）。
    pub fn any_surface(&self) -> bool {
        self.mode != LiveMode::Desktop
    }

    /// 虚拟键盘要不要画在桌面覆盖层上。★ 与 [`any_surface`](Self::any_surface) 严格互斥：
    /// 同一份键盘只出现在一个表面上（用户口径"画面里只需要出现一次"）。
    pub fn draws_on_desktop(&self) -> bool {
        self.mode == LiveMode::Desktop
    }

    /// 面板要展示、用户要复制的那条地址。**必须带 `http://` 前缀**：直播姬在地址没写
    /// 协议时会自动补 `https://`，而本服务只有 HTTP——补成 https 的那一刻页面直接
    /// 加载失败、画面全空（真机实测：`handshake failed net_error -100`）。
    pub fn browser_url(&self) -> String {
        format!("http://127.0.0.1:{}/", self.browser_port)
    }
}
/// 面板上**可折叠卡片**的 id 全集——展开态要落盘的就是这些（见 [`UiSettings::expanded`]）。
///
/// 命名规则：顶层卡用裸名（`trail`），子卡用 `<父卡>.<键>`（`key_display.pos`）。
/// ★ 点击效果改回**父卡 + 五键子卡**（子卡标题栏 = 键名 +「关闭/效果」
/// 下拉，参数在子卡正文——平铺行的参数段没有视觉分隔，用户拍板回子卡），5 个
/// `ripple.<键>` id 回归；声音卡没有每键参数，保持平铺单卡，`sound.<键>` 仍退役。
/// 老配置里残留的展开键（含 `sound.<键>`）被 serde 原样保留，`ripple.<键>` 直接复活。
pub const CARD_IDS: [&str; 49] = [
    // 鼠标页（拖尾 / 悬浮标 / 点击效果 / 点击声音；分类判据 = 操作对象是鼠标，
    // 见 `ui::nav` 头注释。★ 卡片搬家不换 id：id 只管展开态落盘，与所属页无关）
    "trail",
    "hover",
    // 点击效果：父卡 + 五键子卡（子卡 id 就是 BUTTON_KEYS 拼出来的 `ripple.<键>`，
    // 由 `card_ids_follow_the_naming_rule` 锁住）。父卡自己占一个 id 的理由 // 不变：缺 id 时 `m.expand("ripple")` 只能拿到兜底信号，展开态读不到也写不进。
    "ripple",
    "ripple.left",
    "ripple.right",
    "ripple.middle",
    "ripple.x1",
    "ripple.x2",
    // 点击声音：平铺单卡（每键只有一行下拉，没有子卡）。
    "sound",
    // 键盘页 · 统一「键盘」父卡：共享工具 / 键盘风格 / 直播捕获，下挂两个独立壳
    // （虚拟键盘 / 键盘桌宠）。两壳各自的实例参数与桌宠专属卡片仍各自落盘。
    "keyboard",
    "keyboard.tools",
    "keyboard.style",
    "keyboard.layout",
    "keyboard.place",
    "keyboard.view",
    "keyboard.live",
    // 桌宠类型专属子卡（切换类型时显隐，配置保留）
    "keyboard.tee",
    "keyboard_pet.parts",
    "keyboard_pet.appearance",
    "keyboard_pet.bubble",
    // 键盘页 · 击键回显（父卡 + 三张子卡）
    "key_display",
    "key_display.pos",
    "key_display.display",
    "key_display.color",
    // 屏幕页 · 屏幕标注（「画笔 / 快捷键」两张子卡挂在同一父卡下）
    "drawing.pen",
    "drawing.pensub",
    "drawing.hotkey",
    // 工具页 · 便签（原屏幕页；重排，id 不变）
    "sticky",
    "sticky.hotkey",
    // 工具页 · 剪贴板（独立原生模块）
    "clipboard",
    // 屏幕页 · 抓取录制三卡：截图与贴图 / GIF录制 / 视频录制（原「录制」页；`record.` 前缀保留，id 与页无关）
    "record.shot",
    "record.gif",
    "record.video",
    // 视频录制（父卡）下的三张子卡：快捷键 / 画面 / 声音
    "record.video.hotkey",
    "record.video.image",
    "record.video.audio",
    // 设置页（id 前缀 global. 为历史遗留；global.timer 计时器卡现挂工具页，id 保留）
    // ★ 「功能开关」卡（原「模块开关」+「脚本开关」两张卡合并，正文分两段）
    // 与「快捷键」卡（原「快捷键」+「脚本快捷键」合并）**各只留一个展开态**——
    // `global.script_switches` / `global.script_hotkeys` 随之作废（老配置里残留的键
    // 由 serde 原样保留，不影响读取；见 `global_page_cards_are_merged`）。
    "global.hotkey",
    "global.switches",
    // 设置页 · 「高级」卡：下载源 + 图层覆盖 + 工作文件夹 + 系统
    // 合并成一张杂项卡。原 `global.overlay` / `global.temp` / `global.system` 三个
    // 展开态 id 随合并作废（老配置残留键由 serde 原样保留）。
    "global.advanced",
    // 工具页 · 计时器卡（`global.` 前缀为历史遗留，卡片现挂工具页，id 保留）
    "global.timer",
    // 脚本页 · 官方资源下载卡（建卡，从设置页搬到脚本页**第一张**；卡片搬家
    // 不换 id，展开态键沿用 `global.store`）
    "global.store",
    // 设置页 · 帮助卡：随包文档（快捷键手册 / Lua 指南 / Lua API）的打开入口
    "global.help",
    // 屏幕页 · 放大镜（原「其它」页；`other.` 前缀保留，id 与页无关）
    "other.magnifier.pip",
    "other.magnifier.pip.hotkey",
    "other.magnifier.pip.pos",
    "other.magnifier.pip.display",
    "other.magnifier.full",
    // 键盘页（击键音效）
    "key_sound",
    // 脚本页（原 Lua 页）
    "lua_ext",
];

/// 卡片的**出厂展开态**：全部折叠（用户定案——无论父卡还是子卡，
/// 出厂一律收起，打开面板只看到一列标题，想要什么点开什么）。
///
/// 这张表是"展开态不落盘也能正常用"的依据——`UiSettings::expanded` 里没有的键
/// 一律取这里的值，所以用户没动过的卡不会被面板首帧当成"改动"写盘
/// （对照 `ui::model::model_no_spurious_change`）。
///
/// ★ 历史口径（每页第一张展开 / 键盘页两层展开等）整体作废；函数保留签名是因为
/// `CARD_IDS` 全集遍历与落盘判据都挂在它上面，折叠只是把"默认值"统一成 `false`。
#[inline]
pub fn default_card_expanded(_id: &str) -> bool {
    false
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct UiSettings {
    #[serde(default = "default_font_size")]
    pub font_size: u32,
    /// ★ 面板卡片的展开/折叠态（纯界面状态，但一样要落盘：下次开面板要还原现场）。
    ///
    /// 键 = [`CARD_IDS`]；**只记录与出厂默认不同的项**——回到默认就把键删掉。
    /// 于是"没动过任何卡片"时这个 map 是空的，配置文件不会被塞进一堆默认值，
    /// 也不会因为补默认值而在首帧误报改动（这正是早先 `script: ""` 踩过的坑）。
    ///
    /// 用 `BTreeMap` 而非 `HashMap`：序列化顺序稳定，配置文件可读、diff 不抖。
    #[serde(default)]
    pub expanded: BTreeMap<String, bool>,
    /// ★ 面板最后所在的导航页（下标，见 `ui::nav` 的索引常量）。
    ///
    /// 「打开主窗口要还原到最后一次的界面」的记忆项之一：面板每次打开都是一套全新
    /// 信号，页码必须落在配置里才能跨开关/跨进程存活（修复：重开面板总是回到「鼠标」页）。
    ///
    /// ★★ 起这个字段**降级为兼容层**：下标会随页序重排漂移（8 页 → 7 页时，
    /// 旧 3「录制」该落屏幕页、旧 7「Lua」该落脚本页），所以真正的稳定键是
    /// [`UiSettings::panel_page_id`]。读：id 优先、没有才按映射表翻旧下标；
    /// 写：两份都写，老逻辑/外部工具读到下标也不会越界。
    #[serde(default)]
    pub panel_page: usize,
    /// ★ 面板最后所在的导航页**id**（`ui::nav::NAV_IDS`，如 `"screen"`）。稳定键：
    /// 页加减、页序调整都不影响它的含义。`None` = 8 页时代的老配置（或手改缺失），
    /// 此时按 `ui::nav::legacy_page_index` 把 [`UiSettings::panel_page`] 翻成新下标。
    #[serde(default)]
    pub panel_page_id: Option<String>,
    /// ★ 面板窗口最后的位置（左上角，物理屏幕像素，含副屏负坐标）。`None` = 从未记录
    /// （首次打开走居中）。
    ///
    /// 在面板关闭时经 `platform::win_util::window_pos_by_title` 采集（`EventCtx` 没有
    /// 「读窗口屏幕坐标」的原语，Win32 `GetWindowRect` 是唯一通路）。
    #[serde(default)]
    pub panel_pos: Option<(i32, i32)>,
    /// ★ 面板窗口的**客户区**尺寸（逻辑 dp）。`None` = 从未记录 ⇒ 打开走出厂 616×450。
    ///
    /// 早期版本面板改为可缩放并带最大化按钮之后，"上次开多大"成了用户会期待的事：
    /// 只记位置不记尺寸的话，每次重开都退回小窗、刚拖大的那一屏白丢。
    ///
    /// ★ 为什么单独读**客户区**而不是复用 `panel_pos` 那块 `GetWindowRect`：
    /// `Window::new(w, h)` 收的是客户区逻辑尺寸，平台再反算外框；把外框矩形喂回去
    /// 会把标题栏与边框的厚度当成内容，每开一次窗就长一圈（经典自激放大）。
    /// 采集走 `platform::win_util::window_client_metrics_by_title`（`GetClientRect` +
    /// **窗口 DPI**）；最大化态不采集（最大化客户区≈工作区，记下来重开会越界）。
    #[serde(default)]
    pub panel_size: Option<(i32, i32)>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct GlobalSettings {
    /// 打开控制面板的全局快捷键。空串 = 停用（Python 语义）。
    #[serde(default = "default_panel_hotkey")]
    pub panel_hotkey: String,
    /// 计时器（正计时 / 倒计时）。标题栏开关 + 快捷键为空串两道闸。
    #[serde(default)]
    pub timer: TimerSettings,
}

impl Default for GlobalSettings {
    /// ★ `panel_hotkey` 出厂默认 `Ctrl+Shift+D`——**与 Python 不同**（Python 的
    /// `DEFAULT_CONFIG` 是空串，于是它的"面板快捷键"功能实际上从不生效）。
    /// m 系列规划（编号已退役）决定把这个死字段落成真功能，默认就给一个可用的组合。
    fn default() -> Self {
        Self {
            panel_hotkey: default_panel_hotkey(),
            timer: TimerSettings::default(),
        }
    }
}

/// 覆盖层全局置顶策略（对**所有**屏幕工具生效，勾选一次全体作用）。
///
/// ★ 这是「统一层级模型」的**轴 A·窗口置顶策略**：管的是"我们的画面窗口在系统 z 序里
/// 落在哪"，与另两条轴正交——「轴 B·同窗绘制层」（`ctx:layer` base/top，单窗内部）
/// 和「轴 C·窗间 rank」（我们自己窗口之间的先后）都不受这里影响。
///
/// 只有 **2 个选项**，彼此独立。用户口径：「总在最上」默认**开**、「全屏避让」
/// 默认**关**（这是屏幕行为工具，默认盖住全屏以显示特效；介意全屏被盖就勾上避让）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct OverlaySettings {
    /// 总在最上：被**其它置顶应用**压住时，夺回置顶带顶部（普通窗口之上仍由
    /// `WS_EX_TOPMOST` 保证）。关掉 = "普通置顶"（不与别的置顶窗争抢）。
    ///
    /// 出厂 true：有它才看得见特效——常驻置顶 helper / Quicker 面板 / 任务管理器置顶
    /// 刷新都会把覆盖层压住。
    #[serde(default = "default_true")]
    pub always_on_top: bool,
    /// 全屏避让：前台是**全屏应用/游戏**时覆盖层让位（不压全屏）。
    ///
    /// ★ 出厂**取消勾选**（用户口径）：本工具是屏幕行为，使命就是"在你看的任何
    /// 画面里呈现键鼠效果"，默认盖住全屏以显示特效；全屏游戏/视频介意时可勾上让位。
    /// ⚠️ 覆盖层承载鼠标拖尾 / 击键回显 / 虚拟键盘，压在全屏上时它们**一起**留上面。
    #[serde(default)]
    pub avoid_fullscreen: bool,
}

impl Default for OverlaySettings {
    fn default() -> Self {
        Self {
            // 与 `TopmostKeeper::new()` 的出厂值同源（两处都是"首帧之前的行为"）。
            always_on_top: true,
            // 出厂取消全屏避让（屏幕工具默认盖住全屏以显示特效）。
            avoid_fullscreen: false,
        }
    }
}

/// 计时器设置。核心只是一个状态机：快捷键按下即开始，再按一下即停。
///
/// ★ 开关架构（卡标题栏 `enabled` + 快捷键为空串，两道闸任一关上即停用。
/// （旧口径"没有总开关"已被推翻——用户要求五张无开关卡统一补上选框。）
/// 计时器「时长」滑条的量程（秒）。
pub const TIMER_DURATION_MIN: u64 = 1;
pub const TIMER_DURATION_MAX: u64 = 3600;
/// 计时器「字号」滑条的量程（pt）。横幅底框随文字量得，字号即整体大小。
pub const TIMER_FONT_MIN: u32 = 24;
pub const TIMER_FONT_MAX: u32 = 160;
/// 计时器「偏移」滑条的量程（屏幕宽/高的百分比）。与画中画 `offset_x/y` 同量纲同量程
/// （见 `MagnifierPipSettings`）：贴边锚点把横幅从边上往屏内挪，0–50 + 横幅自身宽度
/// 保证不越出屏幕。
pub const TIMER_OFFSET_MIN: u32 = 0;
pub const TIMER_OFFSET_MAX: u32 = 50;
//
// ★ 上面这两对常量是**面板滑条、钳制、换算三处的唯一来源**：滑块内部恒存 `0..=1`
// （见 `ui::model` 顶部的数值映射助手），真实秒数要经 `v2s/s2v` 换算。量程各写一份
// 时，改一处漏一处不会报错，只会让"拖滑条"与"实际生效值"悄悄错位。

/// 一层"勾了开关但快捷键是空的"死态 —— 用户勾上却按不动，正是这个功能最初的病。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TimerSettings {
    /// 功能开关（面板「计时器」卡标题栏的选框）。关 = 计时器快捷键不响应。
    /// 出厂改未勾选（所有功能默认全关）。
    #[serde(default)]
    pub enabled: bool,
    /// **快捷键**（开始 / 停止一键开关；空串 = 停用）。
    ///
    /// ★ 用户口径：行名从「启停快捷键」简化为「快捷键」，且**出厂留空**（沿用
    /// 「所有快捷键出厂留空」）—— 不占用户全局键位，空框就是"停用且看得见"。
    #[serde(default = "default_hk_timer")]
    pub hotkey: String,
    /// 模式：`countup` 正计时 / `countdown` 倒计时。
    ///
    /// ★ 番茄钟（`pomodoro` + `break_sec`）已于应用户要求整体删除——
    /// 老配置里的这两个残留键由 serde 静默忽略（本结构体未开 `deny_unknown_fields`，
    /// 同 `MagnifierPipSettings` 删缩放快捷键的先例）；`mode` 残留 `"pomodoro"` 的在
    /// 面板侧落回正计时档、运行时侧按未知模式不动作，打开面板选一次即写回。
    #[serde(default = "default_timer_mode")]
    pub mode: String,
    /// 倒计时时长（秒）。正计时没有终点，不消费此字段。
    #[serde(default = "default_timer_duration")]
    pub duration_sec: u64,
    /// 横幅锚点：0=中央 / 1=**顶部居中（默认）** / 2=底部居中 / 3=左上 / 4=右上 /
    /// 5=左下 / 6=右下。
    ///
    /// 与画中画 `MagnifierPipSettings::anchor` 同思路的**贴边枚举**（u32 下标，面板下拉
    /// 按同序出选项）。★ 用户口径：出厂默认 **1（顶部居中）**——读秒挂在
    /// 屏幕顶部既不挡视线也扫一眼就看见；`offset_x/y` 出厂都是 0，顶部居中时它们不
    /// 生效（贴边锚点才有"往上/下挪"的语义）。
    #[serde(default = "default_timer_anchor")]
    pub anchor: u32,
    /// 水平偏移（屏幕宽度的百分比 0–50）：贴左/右边的锚点把横幅从边上往屏内挪。
    /// 中央没有"贴边"可言，此偏移不生效（与画中画"鼠标跟随时偏移不生效"同一语义）。
    #[serde(default)]
    pub offset_x: u8,
    /// 垂直偏移（屏幕高度的百分比 0–50）：贴上/下边的锚点把横幅从边上往屏内挪——
    /// 贴下边抬高即可让开任务栏。中央不生效。
    #[serde(default)]
    pub offset_y: u8,
    /// 读秒字号（pt，24–160）。底框宽高由文字量得 + 内边距随字号走，**字号即整体大小**。
    #[serde(default = "default_timer_font")]
    pub font_pt: u32,
}

impl Default for TimerSettings {
    /// ★ 必须与各字段的 `#[serde(default = ...)]` **逐字一致**。
    ///
    /// 面板的"未操作不改配置"回归门禁（`ui::model::tests::*`）要求 `Config::default()`
    /// 是 `from_config → apply_to` 的**固定点**：派生 `Default` 会给出全 0 / 空串
    /// （`mode=""`、`duration_sec=0`），而控件把它们解析成档位 0 / 1 秒，回写时与默认
    /// 对不上 → "只是打开一次面板就把配置重写一遍"，且每开一次再写一次。这是 `TrailDetail`
    /// 踩过的同一个坑（见那里的注释）。
    fn default() -> Self {
        Self {
            enabled: false,
            hotkey: default_hk_timer(),
            mode: default_timer_mode(),
            duration_sec: default_timer_duration(),
            anchor: default_timer_anchor(),
            offset_x: 0,
            offset_y: 0,
            font_pt: default_timer_font(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct HotkeySettings {
    /// Python 遗留的顶层冗余键。Python 1.0.0 从不读它，我们已改用
    /// `global.panel_hotkey`；保留字段只为老配置 round-trip 不丢值。
    #[serde(default = "default_toggle_drawing")]
    pub toggle_drawing: String,
}

/// 便签字号量程（逻辑像素）：Ctrl+滚轮在此范围内缩放，也给面板滑条/钳制/换算单一来源。
pub const NOTE_FONT_MIN: f32 = 9.0;
pub const NOTE_FONT_MAX: f32 = 72.0;
/// 便签窗口透明度量程（百分比）：标题栏 Ctrl+滚轮在 10–100 之间调整。
pub const NOTE_ALPHA_MIN: u32 = 10;
pub const NOTE_ALPHA_MAX: u32 = 100;

/// 便签（`DOCS/DESIGN` 屏幕工具族；UI 卡片在「工具」页，重排）。
///
/// ★ 总开关 = [`NoteSettings::enabled`]（面板「便签」卡标题栏选框）：关 = 快捷键不响应；
/// 快捷键为空串同样停用（用户口径：卡片上这行标签就叫「快捷键」，不带"呼出"）。
/// 一条便签即一个**原生 Win32 顶层窗**（参考 WeNote 的"无边框窗 + 原生文本控件"），
/// 多便签并存；标题栏左侧 `+` 新增、右侧 `置顶/锁定/收起/关闭`。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct NoteSettings {
    /// 功能开关（面板「便签」卡标题栏的选框）。关 = 快捷键不响应。
    /// 出厂改未勾选（所有功能默认全关）。
    #[serde(default)]
    pub enabled: bool,
    /// 呼出便签的快捷键（空串 = 停用；面板这行标签就叫「快捷键」）。出厂**留空**
    /// （用户口径），`Alt+N`（`Note` = 便签）留给用户在面板里自配。
    #[serde(default = "default_hk_note")]
    pub hotkey: String,
    /// 背景颜色 `[R,G,B,A]`：**标题栏窗**那一层用它（含 1px 边环）。
    ///
    /// ★ `A` 是**这一层自己的**不透明度，与下面 [`Self::alpha`] **相乘**才是最终
    /// 不透明度（用户口径）。它以前形同虚设（`COLORREF` 只有 3 个字节，
    /// 第 4 个直接被丢），现在靠"标题栏与正文各是一张 layered 窗"真正生效。
    #[serde(default = "default_note_bg")]
    pub bg_color: [u8; 4],
    /// 文本颜色（正文 + 标题栏按钮/文字）：`A` = 文字自身的不透明度，按它**预混**到
    /// 下面的底色上（层内不透光，混完再乘整层 alpha，与真 alpha 合成等价）。
    #[serde(default = "default_note_text")]
    pub text_color: [u8; 4],
    /// 编辑区颜色（正文文本区背景，可与整体背景区分）：`A` = **正文窗**那一层的不透明度。
    #[serde(default = "default_note_edit")]
    pub edit_color: [u8; 4],
    /// 整张便签的**总**不透明度（百分比，10–100）。
    ///
    /// ★ 它是**新便签的出厂值**，也是配置变化时广播给现存便签的值；单张便签在标题栏
    /// ◐ 拖动条上调出来的值只活在那张便签里，**不会写回这里**（用户口径）。
    #[serde(default = "default_note_alpha")]
    pub alpha: u32,
    /// 字号（逻辑像素，9–72）。
    #[serde(default = "default_note_font")]
    pub font_size: f32,
}

impl Default for NoteSettings {
    /// ★ 与各字段 `#[serde(default = ...)]` 逐字一致（见 `TimerSettings` 的同款注释：
    /// 否则 `Config::default()` 不是 `from_config → apply_to` 的固定点，面板首帧误报改动）。
    fn default() -> Self {
        Self {
            enabled: false,
            hotkey: default_hk_note(),
            bg_color: default_note_bg(),
            text_color: default_note_text(),
            edit_color: default_note_edit(),
            alpha: default_note_alpha(),
            font_size: default_note_font(),
        }
    }
}

/// 画中画面板宽 / 高的量程：屏幕宽高的**比例**，10%–50%。
pub const PIP_PANEL_MIN: f32 = 0.1;
pub const PIP_PANEL_MAX: f32 = 0.5;
/// 画中画放大倍率的量程：1–5 倍整数（与全屏统一收敛到 5）。
pub const PIP_ZOOM_MIN: u32 = 1;
pub const PIP_ZOOM_MAX: u32 = 5;

/// 剪贴板面板窗口记忆（上次位置 + 置顶态）。
///
/// ★ 用户口径：窗口位置/大小这类记忆**并入总配置**，不再单独养一个
/// `panel.json`。写回链路：剪贴板线程变更 → 全局槽位 → 帧循环取走 → `Config::save()`
/// ——config.json 保持**单写者**（运行时线程），这是不直接让剪贴板线程写它的原因。
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
pub struct ClipPanelGeom {
    pub x: i32,
    pub y: i32,
    pub pinned: bool,
}

/// 剪贴板历史（`ClipboardSettings`：监控 + 面板 + 粘贴）。
///
/// 与便签同构：**没有第二处总开关以外的开关**——`enabled` 即功能总开关，`hotkey`
/// 为空串即停用呼出面板。一条独立原生 Win32 顶层窗承载「列表 + 搜索 + 分类页签 + 收藏
/// + 悬停预览」，复制即记录、点击条目即写回剪贴板并模拟 Ctrl+V（见 `platform::clipboard`
///   与 `modules::clipboard`）。
///
/// 明确不做（超出范围）：多设备同步 / 富文本保留 / 密码箱 / 分片 / 标签 / 云存储 / SQLite。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ClipSettings {
    /// 功能总开关。
    #[serde(default)]
    pub enabled: bool,
    /// 呼出面板的快捷键（空串 = 停用；面板这行标签叫「快捷键」）。出厂**留空**
    /// （用户口径），`Alt+V` 留给用户在面板里自配。
    #[serde(default = "default_hk_clipboard")]
    pub hotkey: String,
    /// 历史容量上限（条目数；超出淘汰**非收藏**最旧条目）。
    #[serde(default = "default_clip_max_entries")]
    pub max_entries: usize,
    /// 面板窗口记忆（上次位置 + 置顶态）；`None` = 无记忆（面板居中，口径）。
    #[serde(default)]
    pub panel: Option<ClipPanelGeom>,
}

impl Default for ClipSettings {
    /// ★ 与 `#[serde(default = ...]` 逐字一致（`Config::default()` 是 `from_config → apply_to`
    /// 的固定点，见 `TimerSettings::default` 的注释：否则面板首帧误报改动、反复落盘）。
    fn default() -> Self {
        Self {
            enabled: false,
            hotkey: default_hk_clipboard(),
            max_entries: default_clip_max_entries(),
            panel: None,
        }
    }
}

/// 历史容量档（下拉）：500 / 1000 / 2000 / 不限。
///
/// ★ 用户定案：去掉最小的 200，末端改「不限」。
pub const CLIP_ENTRIES_LABELS: [&str; 4] = ["500", "1000", "2000", "不限"];
/// 与 [`CLIP_ENTRIES_LABELS`] 同序的真实容量值。出厂「不限」（下标 3）。
///
/// 「不限」= `usize::MAX`：淘汰判据是 `len() > max`，恒不成立，等于不淘汰。
/// 序列化到 config.json 是 `18446744073709551615`，回读时按值反查下标仍命中，
/// 不需要额外的哨兵字段。
pub const CLIP_ENTRIES_VALUES: [usize; 4] = [500, 1000, 2000, usize::MAX];

/// 画中画放大（`magnifier::pip`）设置。
///
/// 与 [触发计划《magnifier-and-hover-locate.md》] 一致：独立原生模块，复用覆盖层
/// `image` 指令，抓鼠标附近方域放大画到屏幕一角。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MagnifierPipSettings {
    /// 总开关（面板勾选 = **载入模块**，用户口径）。
    ///
    /// ★ 与 `active` 的两段语义：勾上只是"允许开启"（武装），真正在屏显示由
    /// **启停快捷键**切换（`active`）。与录屏快捷键同款：没有快捷键/不激活，勾了也不上屏。
    #[serde(default)]
    pub enabled: bool,
    /// 运行中（快捷键激活的瞬时态）。
    ///
    /// ★ **刻意不落盘**（`skip`）：这是"当前在不在屏上"的会话态，重启后理应回到
    /// "载入但未激活"——把上次退出时的放大画面复活出来反而是惊吓。
    #[serde(skip, default)]
    pub active: bool,
    /// 放大面板宽：屏幕宽的**比例**（0.1–0.5）。
    #[serde(default = "default_pip_panel_w")]
    pub panel_width: f32,
    /// 放大面板高：屏幕高的**比例**（0.1–0.5）。
    #[serde(default = "default_pip_panel_h")]
    pub panel_height: f32,
    /// 放大倍率（1–5 倍整数）。
    #[serde(default = "default_pip_zoom")]
    pub zoom: u32,
    /// 面板位置：0=鼠标跟随 1=左上 2=右上 3=左下 4=右下。
    #[serde(default = "default_pip_anchor")]
    pub anchor: u32,
    /// 水平偏移（屏幕宽度的百分比 0–50）：贴左/右边时把面板从边上往屏内挪。
    /// 鼠标跟随没有"贴边"可言，此偏移不生效。
    #[serde(default)]
    pub offset_x: u8,
    /// 垂直偏移（屏幕高度的百分比 0–50）：贴下边抬高即可让开任务栏（用户报告）。
    #[serde(default)]
    pub offset_y: u8,
    // ★ 缩放快捷键（Ctrl+Win+滚轮）自夜起为**内置**，不设配置项、面板不
    // 暴露——完整说明见 `platform::input::mouse` 的 WM_MOUSEWHEEL 注释。历史上这里
    // 曾有 zoom_in_hotkey / zoom_out_hotkey / pip_wheel_zoom 三个字段（同日中间版），
    // 已删除；老配置里的残留键被 serde 静默忽略（本结构体未开 deny_unknown_fields），
    // 门禁 `legacy_zoom_hotkey_keys_are_ignored` 钉住这一行为。
    /// 面板边框颜色（`#RRGGBBAA` 或 `#RRGGBB`）。
    #[serde(default = "default_pip_border")]
    pub border_color: String,
    /// 启停快捷键（开关一键切换；留空则只能从面板开关）。
    ///
    /// ★ 用户口径：出厂**留空**——快捷键是"要用的人自己去配"的东西，
    /// 不预占任何组合键。配置后按一次激活、再按退出；与全屏放大互斥的规则
    /// 同 `runtime::zoom::toggle_fullscreen_zoom`（开这个关那个）。
    #[serde(default)]
    pub hotkey: String,
}

impl Default for MagnifierPipSettings {
    /// ★ 必须与各字段的 `#[serde(default = ...)]` **逐字一致**（`Config::default()`
    /// 是 `from_config → apply_to` 的固定点，见 `TimerSettings::default` 的注释）。
    /// 面板 = 屏幕宽高 × 比例；取样区 = 面板 ÷ 倍率。默认 20% 宽 × 20% 高 @ 2 倍。
    fn default() -> Self {
        Self {
            enabled: false,
            active: false,
            panel_width: default_pip_panel_w(),
            panel_height: default_pip_panel_h(),
            zoom: default_pip_zoom(),
            anchor: default_pip_anchor(), // ★ 1=左上（此前硬抄 0=鼠标跟随，与 serde 默认双源不一致）
            offset_x: 0,
            offset_y: 0,
            border_color: default_pip_border(),
            hotkey: String::new(),
        }
    }
}

/// 全屏放大倍率的量程：1–5 倍整数。
///
/// ★ 与画中画统一收敛到 1–5（此前是 1–8）：8 倍下取样区只剩屏幕的 1/8，
/// GDI 最近邻放大到整屏的颗粒感已经不可用，5 是"还能看清"的上限。两对常量仍分开
/// 保留——量纲虽同，量程各自独立演进，不共用一份。
pub const FULLSCREEN_ZOOM_MIN: u32 = 1;
pub const FULLSCREEN_ZOOM_MAX: u32 = 5;

/// 全屏放大（`magnifier::fullscreen`）设置。
///
/// # 与画中画的关系：同一个底层，两种形态
///
/// 全屏放大**不是**另一套实现——它复用的就是画中画那套链路（`platform::pip_window`
/// 那个自带 `WDA_EXCLUDEFROMCAPTURE` 的原生分层窗 + `screenshot::grab`），区别只有
/// 一个几何参数：**面板尺寸从"屏幕的一小块"改成"整个虚拟屏"**。
///
/// 面板一旦等于整屏，"面板位置"就没有意义了（`clamp` 到屏内后恒等于屏幕左上角），
/// 于是"跟随鼠标"自然地落到**取样区**上：取样区在屏幕内滑动、中心对准鼠标、到边
/// 缘被钳住。这正是 Windows 放大镜全屏模式的行为——**不需要把面板撑成 2 倍屏幕**。
///
/// 两个功能互斥（全屏会盖住画中画），归一规则见 `ui::model::apply_to`。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MagnifierFullscreenSettings {
    /// 总开关（面板勾选 = **载入模块**，语义同 `MagnifierPipSettings::enabled`）。
    #[serde(default)]
    pub enabled: bool,
    /// 运行中（快捷键激活的瞬时态；刻意不落盘，理由同画中画）。
    #[serde(skip, default)]
    pub active: bool,
    /// 放大倍率（1–5 倍整数）。
    #[serde(default = "default_fullscreen_zoom")]
    pub zoom: u32,
    /// 启停快捷键（开关一键切换；留空则只能从面板开关）。
    ///
    /// ★ 用户口径：出厂**留空**（此前是 `Alt+Z`）。全屏窗置顶盖住一切时
    /// 脱身的路仍是 **Esc**（`runtime::input` 的 Esc 分支不依赖这个字段）；快捷键是
    /// "要用的人自己去配"的东西，不预占任何组合键。
    #[serde(default)]
    pub hotkey: String,
}

impl Default for MagnifierFullscreenSettings {
    /// ★ 必须与各字段的 `#[serde(default = ...)]` **逐字一致**（`Config::default()`
    /// 是 `from_config → apply_to` 的固定点，见 `TimerSettings::default` 的注释）。
    fn default() -> Self {
        Self {
            enabled: false,
            active: false,
            zoom: default_fullscreen_zoom(),
            hotkey: default_hk_fullscreen_zoom(),
        }
    }
}

// ─── 键盘桌宠（PNG 图层式虚拟键盘，独立模块）───

/// ★ 出厂关闭（2026-12-12 用户拍板：所有模块默认关闭，开箱干净、按需开启；
/// 覆盖 2026-12-11 的"桌宠出厂开启"旧决定）。
fn default_keyboard_pet_enabled() -> bool {
    false
}
fn default_keyboard_pet_skin() -> String {
    // 出厂形象 = 随包的 twintri（用户 2026-12-09 拍板）。`default.png` 仍在
    // skins/ 里，是下拉里的另一个可选项，不是"默认"。
    "twintri".into()
}
fn default_keyboard_pet_behavior() -> String {
    "default".into()
}
fn default_keyboard_pet_sheet() -> String {
    "default".into()
}
/// 键帽圆角内建默认（相对键高）。2026-12-14 起圆角由 vk 风格的 `tokens.radius`
/// 驱动（见 `keyboard_pet::style::resolve`），本常量保留作 board 缺省语义的对照。
pub const KEYBOARD_PET_DEFAULT_KEY_RADIUS: f32 = 0.16;
/// `key_font_ratio` 的内建默认（相对键高）。2026-12-14 起由 vk 风格的
/// `tokens.font_size ÷ tokens.unit` 驱动；风格缺字号时的兜底仍是它——
/// 键帽印字（`board::PetBoard::draw`）与气泡列尺寸派生也用它作样式缺省。
/// 0.36 → 0.5：2026-12-11 用户拍板，出厂默认整体对齐其 config.json 现行设定。
pub const KEYBOARD_PET_KEY_FONT_RATIO_DEFAULT: f32 = 0.5;

/// Q弹速率量程（**唯一正本**）：0 = 关闭形变，上限 20。
/// 面板滑条、读盘夹取、写回同步三处都从这里取——此前三个地方各写一份 10.0，
/// 抬上限时漏掉一处就会"滑条画到 20 但输入被夹回 10"。
/// 上限钉 20 而不是 100：`duration_scale` 的钳位让 ≥15 之后不再有可见差别。
pub const KEYBOARD_PET_JELLY_SPEED_RANGE: (f32, f32) = (0.0, 20.0);
fn default_keyboard_pet_jelly_speed() -> f32 {
    5.0
}
pub fn default_keyboard_pet_width_pct() -> f32 {
    28.0
}
fn default_keyboard_pet_pet_scale() -> f32 {
    1.0
}
fn default_keyboard_pet_activity_width() -> f32 {
    3.0
}
fn default_keyboard_pet_wander_wait_sec() -> f32 {
    5.0
}
fn default_keyboard_pet_kb_gap_pct() -> f32 {
    -20.0
}
/// 气泡字号出厂哨兵：0 = 用内建 20px（截图里的"20"就是这个内建值）。
/// 保持 0 而非显式 20：apply 侧滑杆把 0 当"未设置"写回，写 20 会在首帧被清成 0
/// （面板零操作却报改动）。fromcfg 与渲染层都把 0 显示/画成 20px，效果一致。
fn default_keyboard_pet_bubble_font() -> f32 {
    0.0
}
/// 气泡整体倍率（0.6–2.0，出厂 1.0）：只缩放气泡几何，不联动字号。
fn default_keyboard_pet_bubble_scale() -> f32 {
    KeyboardPetSettings::BUBBLE_SCALE_DEFAULT
}
/// 气泡背景色（含 alpha），出厂固化 `curseen_default` 的 `key.idle.fill` 观感。
fn default_keyboard_pet_bubble_fill() -> String {
    KeyboardPetSettings::BUBBLE_FILL_DEFAULT.to_string()
}
/// 气泡文字色（含 alpha），出厂固化 `curseen_default` 的 `key.idle.text` 观感。
fn default_keyboard_pet_bubble_text() -> String {
    KeyboardPetSettings::BUBBLE_TEXT_DEFAULT.to_string()
}
/// 气泡边框色（含 alpha），出厂固化 `curseen_default` 的 `key.idle.border` 观感。
fn default_keyboard_pet_bubble_border() -> String {
    KeyboardPetSettings::BUBBLE_BORDER_DEFAULT.to_string()
}
/// 气泡边框粗细（px，0–4，出厂 1.0）。
fn default_keyboard_pet_bubble_border_width() -> f32 {
    KeyboardPetSettings::BUBBLE_BORDER_WIDTH_DEFAULT
}
/// 气泡圆角（px，0–20，出厂 7.0）。
fn default_keyboard_pet_bubble_radius() -> f32 {
    KeyboardPetSettings::BUBBLE_RADIUS_DEFAULT
}
/// 按键/推鼠标时手掌的**等比缩小**系数（0..1，默认 0.65）。平常坐着手撑开是固定
/// 自然尺寸；按住时手整体缩小（宽高同缩，不是压扁），让出键帽高亮、看清按哪。
/// ★ 2026-12-15 三次定稿收窄语义：只有**按键**（含按左/右鼠标键）缩小——推鼠标
/// （光标移动）手贴指示器中心、保持原大小。用户 2026-12-15 从 0.5/0.65/0.8 三档
/// 对比图选定 0.65。1.0=不缩。面板暂不暴露。
fn default_keyboard_pet_hand_press_flatten() -> f32 {
    0.65
}
/// 内建桌布色（坏色串回落用；**不是**配置出厂默认）。
///
/// 8 位 RRGGBBAA；边缘渐隐由渲染端 SDF 羽化。2026-12-22 起缺省配置为空串
/// （完全透明、不画桌布），此常量只在用户写了非空坏串时兜底，以及文档引用。
pub const KEYBOARD_PET_DESKMAT_FILL_DEFAULT: &str = "#20242CB0";
/// 上一版出厂值（历史字面量，仅供文档/测试引用；不再自动改写用户配置）。
pub const KEYBOARD_PET_DESKMAT_FILL_LEGACY: &str = "#20242C70";
/// 桌布出厂默认 = 空串：完全透明、不画桌布（2026-12-22 用户口径）。
fn default_keyboard_pet_deskmat_fill() -> String {
    String::new()
}
/// 桌布开关出厂关（与空串一致：缺省不画；显式配置颜色后可再打开）。
fn default_keyboard_pet_deskmat_enabled() -> bool {
    false
}
/// 气泡寿命（毫秒）：无顶替时存活时长。高级设置，只进 config 不进 UI。
fn default_keyboard_pet_bubble_life_ms() -> f64 {
    5_000.0
}
/// 按键气泡同时最多显示几颗：出厂 **5**，允许 1~10（面板「按键气泡」卡滑条）。
pub const KEYBOARD_PET_BUBBLE_MAX_DEFAULT: u32 = 5;
/// 气泡数量允许范围（含端点）：最少 1 颗、最多 10 颗。手改配置越界时运行时钳到端点。
pub const KEYBOARD_PET_BUBBLE_MAX_RANGE: (u32, u32) = (1, 10);
fn default_keyboard_pet_bubble_max() -> u32 {
    KEYBOARD_PET_BUBBLE_MAX_DEFAULT
}
fn default_keyboard_pet_placement() -> String {
    "bottom_right".into()
}
fn default_keyboard_pet_margin() -> i32 {
    24
}
fn default_keyboard_pet_emotes() -> bool {
    true
}
fn default_keyboard_pet_emote_scale() -> f32 {
    1.0
}
fn default_keyboard_pet_compact() -> bool {
    false
}
fn default_keyboard_pet_expression() -> String {
    "normal".into()
}
fn default_keyboard_pet_expression_mode() -> String {
    "fixed".into()
}
fn default_keyboard_pet_cycle_ms() -> u32 {
    6000
}

/// 键盘桌宠对鼠标的反应档位（三选一，2026-12-20 定稿：桌宠开着就是要玩的，
/// 不做“完全不理鼠标”的关闭档；只删关闭，保留 仅手部跟随 / 按键时注视 / 完整反应 三档）。
///
/// 只影响**鼠标**驱动的反应：键盘打字（手落键、眼看键帽、身体倾、情绪表情）三档都不变。
/// 鼠标按键在三档都是强互动（落手、叫回键盘、唤醒/续活动）——区别是：
/// - [`Self::HandOnly`]：纯移动只跟手；鼠标按键只落手 + 叫回/唤醒（不驱动眼神、倾身、连点情绪表情）；
/// - [`Self::GazeOnPress`]：纯移动只跟手（不追眼、不倾、不叫回/不唤醒）；鼠标按键走完整按键反应
///   （落手、眼看鼠标、身体朝它倾、计入频率表情、唤醒/叫回）；
/// - [`Self::Full`]：纯移动还加眼睛追鼠标 + 把桌宠叫回/保持在键盘前；鼠标按键全反应。
///
/// 序列化为字符串（`hand_only` / `gaze_on_press` / `full`）。反序列化兼容旧配置：
/// - `true` / `full` → [`Self::Full`]；
/// - `gaze_on_press` → [`Self::GazeOnPress`]；
/// - `false` / `off` / `hand_only` → [`Self::HandOnly`]
///   （旧布尔关与已撤掉的“关闭”档归入减频的仅手部跟随）；
/// - 缺省/认不出的值 → 出厂默认 [`Self::Full`]。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum MouseReactionMode {
    /// 仅手部跟随（最减频）：纯移动只手跟随（不看不倾不叫回、不唤醒、不续滞留）；
    /// 鼠标按键只落手，但按键是强互动——照常唤醒睡眠、刷新活动时钟、把活动的桌宠叫回
    /// 键盘前并落手。鼠标按键不驱动眼神注视、身体倾身，也不计入连点情绪强度表情。
    HandOnly,
    /// 按键时注视（中间档）：纯移动只手跟随（眼睛不追、不倾、不叫回、不唤醒、不刷新活动）；
    /// 鼠标按键走完整按键反应——落手、眼睛看鼠标、身体朝它倾、计入频率表情、唤醒/叫回。
    GazeOnPress,
    /// 完整反应（出厂默认）：纯移动就手跟 + 眼睛追鼠标，并把桌宠叫回/保持在键盘前
    /// （唤醒、刷新活动时钟、续打字滞留、显示键盘）；鼠标按键全反应（落手、注视、倾身、
    /// 计入频率表情）。
    #[default]
    Full,
}

impl MouseReactionMode {
    /// 下拉顺序 / 配置索引的唯一映射（0=仅手部跟随，1=按键时注视，2=完整反应）。
    pub const ALL: [MouseReactionMode; 3] = [
        MouseReactionMode::HandOnly,
        MouseReactionMode::GazeOnPress,
        MouseReactionMode::Full,
    ];

    pub fn index(self) -> usize {
        match self {
            MouseReactionMode::HandOnly => 0,
            MouseReactionMode::GazeOnPress => 1,
            MouseReactionMode::Full => 2,
        }
    }

    /// 越界（手改配置/旧下标）回出厂档「完整反应」。
    pub fn from_index(i: usize) -> Self {
        Self::ALL.get(i).copied().unwrap_or_default()
    }

    /// 是否完整反应档（纯移动也眼神追鼠标/叫回工作态；鼠标按键走完整按键反应）。
    pub fn is_full(self) -> bool {
        matches!(self, MouseReactionMode::Full)
    }

    /// 纯光标移动时，眼睛要不要看向鼠标（只有完整反应档追）。
    pub fn gaze_on_move(self) -> bool {
        self.is_full()
    }

    /// 纯光标移动算不算"正在用鼠标"的工作态信号（把自由行动的桌宠叫回键盘前、
    /// 保持打字坐姿、延长工作等待、唤醒、刷新活动时钟）：只有完整反应档。
    /// 仅手部跟随 / 按键时注视两档只在它本来就在键盘前时让手跟随，纯移动不打断走动/休息/睡眠。
    pub fn recall_on_move(self) -> bool {
        self.is_full()
    }

    /// 按鼠标键时，是否走完整按键反应里的"眼神看鼠标 + 身体倾 + 计入连点情绪表情"：
    /// 「按键时注视」「完整反应」两档为真；「仅手部跟随」档的鼠标按键只落手
    /// （外加叫回/唤醒/活动的强信号，不含眼神/倾身/连点表情）。
    pub fn full_button_react(self) -> bool {
        matches!(
            self,
            MouseReactionMode::GazeOnPress | MouseReactionMode::Full
        )
    }
}

impl<'de> Deserialize<'de> for MouseReactionMode {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        struct ModeVisitor;
        impl<'de> serde::de::Visitor<'de> for ModeVisitor {
            type Value = MouseReactionMode;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str(
                    "鼠标反应档位（hand_only / gaze_on_press / full，或旧版 true / false / off）",
                )
            }
            fn visit_bool<E>(self, v: bool) -> Result<Self::Value, E> {
                Ok(if v {
                    MouseReactionMode::Full
                } else {
                    MouseReactionMode::HandOnly
                })
            }
            // null / 数字不是合法档位：回落出厂默认而不是报错。反序列化失败会让
            // persist 把整份 config.json 备份成坏文件并重置出厂值，代价远大于一个键。
            fn visit_unit<E>(self) -> Result<Self::Value, E> {
                Ok(MouseReactionMode::default())
            }
            fn visit_u64<E>(self, _: u64) -> Result<Self::Value, E> {
                Ok(MouseReactionMode::default())
            }
            fn visit_i64<E>(self, _: i64) -> Result<Self::Value, E> {
                Ok(MouseReactionMode::default())
            }
            fn visit_f64<E>(self, _: f64) -> Result<Self::Value, E> {
                Ok(MouseReactionMode::default())
            }
            fn visit_str<E>(self, v: &str) -> Result<Self::Value, E> {
                Ok(match v {
                    "full" => MouseReactionMode::Full,
                    "gaze_on_press" => MouseReactionMode::GazeOnPress,
                    "hand_only" | "off" => MouseReactionMode::HandOnly,
                    _ => MouseReactionMode::Full,
                })
            }
        }
        deserializer.deserialize_any(ModeVisitor)
    }
}

/// 按键气泡的停靠位置（三选一，2026-12-20 定稿：只提供右/左/下三边；不放上方，避免遮挡人物）。
///
/// - [`Self::RightVertical`]（出厂默认）：桌宠/键盘右缘外侧一列，从下往上冒（现状）。
/// - [`Self::LeftVertical`]：左缘外侧一列，右竖排的镜像。
/// - [`Self::BottomHorizontal`]：桌布底沿之外的预留气泡带里横排一行（固定不动，
///   不翻到上方）。选这一档时整组内容会常驻上移一行气泡带的高度，见 `pet_util::bubble_row_height`。
///
/// 序列化为 `right_vertical` / `left_vertical` / `bottom_horizontal`；缺省或认不出的值
/// （含旧配置里没有此键）回落默认右竖排，不让一个坏值拖垮整份配置。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum BubblePlacement {
    /// 右侧竖排（出厂默认，现状）。
    #[default]
    RightVertical,
    /// 左侧竖排：右竖排的镜像。
    LeftVertical,
    /// 下方横排：桌布底沿之外的固定横排（预留气泡带、整组上移）。
    BottomHorizontal,
}

impl BubblePlacement {
    /// 下拉顺序 / 配置索引的唯一映射（0=右侧竖排，1=左侧竖排，2=下方横排）。
    pub const ALL: [BubblePlacement; 3] = [
        BubblePlacement::RightVertical,
        BubblePlacement::LeftVertical,
        BubblePlacement::BottomHorizontal,
    ];

    pub fn index(self) -> usize {
        match self {
            BubblePlacement::RightVertical => 0,
            BubblePlacement::LeftVertical => 1,
            BubblePlacement::BottomHorizontal => 2,
        }
    }

    /// 越界（手改配置/旧下标）回出厂默认「右侧竖排」。
    pub fn from_index(i: usize) -> Self {
        Self::ALL.get(i).copied().unwrap_or_default()
    }

    /// 是否为下方横排（需要预留底部气泡带）。
    pub fn is_bottom(self) -> bool {
        self == BubblePlacement::BottomHorizontal
    }
}

impl<'de> Deserialize<'de> for BubblePlacement {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        struct PlacementVisitor;
        impl<'de> serde::de::Visitor<'de> for PlacementVisitor {
            type Value = BubblePlacement;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("气泡位置（right_vertical / left_vertical / bottom_horizontal）")
            }
            // null / 数字不是合法位置：回落出厂默认而不是报错（一个坏值不能拖垮整份配置）。
            fn visit_unit<E>(self) -> Result<Self::Value, E> {
                Ok(BubblePlacement::default())
            }
            fn visit_u64<E>(self, _: u64) -> Result<Self::Value, E> {
                Ok(BubblePlacement::default())
            }
            fn visit_i64<E>(self, _: i64) -> Result<Self::Value, E> {
                Ok(BubblePlacement::default())
            }
            fn visit_f64<E>(self, _: f64) -> Result<Self::Value, E> {
                Ok(BubblePlacement::default())
            }
            fn visit_str<E>(self, v: &str) -> Result<Self::Value, E> {
                Ok(match v {
                    "left_vertical" => BubblePlacement::LeftVertical,
                    "bottom_horizontal" => BubblePlacement::BottomHorizontal,
                    _ => BubblePlacement::RightVertical,
                })
            }
        }
        deserializer.deserialize_any(PlacementVisitor)
    }
}

/// 键盘桌宠设置（独立于虚拟键盘；皮肤 / 布局 / 行为 / 三类图集各自按 id 替换）。
/// ★ 2026-12-11：全组出厂默认 = 用户 `build/config.json` 的现行桌宠设定（拍板）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct KeyboardPetSettings {
    /// 总开关（父卡标题行）。**出厂关闭**（2026-12-12 用户拍板：所有模块默认关闭，
    /// 开箱干净、按需开启；覆盖 2026-12-11 的 enabled=true 旧决定）。
    #[serde(default = "default_keyboard_pet_enabled")]
    pub enabled: bool,
    /// 皮肤 id（`skins/<id>.png`）。空 / `_` 前缀（共享目录）时回退随包出厂形象 `twintri`。
    #[serde(default = "default_keyboard_pet_skin")]
    pub skin: String,
    /// 行为方案 id（`behaviors/<id>.json`）。缺省 = 随包 `default`。
    #[serde(default = "default_keyboard_pet_behavior")]
    pub behavior: String,
    /// 武器图集 id（`weapons/<id>.png`），缺省 = 随包 `default`。
    /// 与皮肤/布局/行为一样可独立替换，换图不影响动作调度。
    #[serde(default = "default_keyboard_pet_sheet")]
    pub weapon_sheet: String,
    /// 头顶表情图集 id（`emotes/<id>.png`），缺省 = 随包 `default`。
    #[serde(default = "default_keyboard_pet_sheet")]
    pub emote_sheet: String,
    /// 粒子图集 id（`particles/<id>.png`），缺省 = 随包 `default`。
    #[serde(default = "default_keyboard_pet_sheet")]
    pub particle_sheet: String,
    /// ★ 键帽配色（fill/pressed/border/text/radius/font_ratio）2026-12-14 起**完全
    /// 跟随虚拟键盘的风格体系**（同一条 compose+resolver+覆盖链，见
    /// `keyboard_pet::style::resolve`），本节不再有这些字段——老配置里的对应键被
    /// serde 静默忽略，无需迁移。桌宠专属外观只剩下面这些。
    /// 形象整体色相旋转（度，-180~180；0 = 原色）。对切出的所有部件位图生效，
    /// 任意皮肤可用（不要求灰度源图）。
    #[serde(default)]
    pub hue_rotate: f32,
    /// 按键（含鼠标键）时手掌**等比缩小**系数（0..1，默认 0.65，1=不缩）：宽高同缩、不是压扁；推鼠标不缩。面板暂不暴露（手改 config.json）。见 default 函数。
    #[serde(default = "default_keyboard_pet_hand_press_flatten")]
    pub hand_press_flatten: f32,
    /// 桌布底色：键盘/鼠标区最底层的柔和垫子（空串 = 不画，出厂即空）。
    /// ★ 2026-12-15 三次定稿开放进面板（「键盘风格」父卡整体卡的桌布颜色行）。
    #[serde(default = "default_keyboard_pet_deskmat_fill")]
    pub deskmat_fill: String,
    /// 桌布开关（出厂关）：关闭后不画桌布，`deskmat_fill` 颜色仍保留。
    #[serde(default = "default_keyboard_pet_deskmat_enabled")]
    pub deskmat_enabled: bool,
    /// 气泡字号（屏幕 px；0 = 内建 20px）。
    ///
    /// ★ 气泡样式 2026-12-22 起是**全局独立**的一套（见下方 `bubble_scale` /
    /// `bubble_fill` / `bubble_text` / `bubble_border`）：不再取当前键盘风格
    /// `key.idle` 的三色，切键盘风格时气泡外观不变。本字段只控制字号与空格自绘字形。
    #[serde(default = "default_keyboard_pet_bubble_font")]
    pub bubble_font: f32,
    /// 气泡整体大小倍率（0.6–2.0，出厂 1.0）。
    ///
    /// ★ 为什么全局独立：气泡是浮在桌宠旁的可读性提示，不是键帽的一部分。跟着
    /// 键盘风格走会出现"浅色风格下黄字看不见"这类与用户所选风格无关的坏结果，
    /// 也没法单独调；独立成 `keyboard_pet.bubble_*` 后与风格 JSON / `style_overrides`
    /// 完全无关。
    ///
    /// ★ 为什么不与字号联动：用户口径"气泡大小是整体倍率，文字大小独立"——
    /// 想放大气泡留白又不把字撑爆时，两者必须能分开调。
    #[serde(default = "default_keyboard_pet_bubble_scale")]
    pub bubble_scale: f32,
    /// 气泡背景色（`#RRGGBB` / `#RRGGBBAA`，出厂 `#000000BF`）。
    ///
    /// ★ 全局独立，与键盘风格无关（理由见 [`Self::bubble_scale`]）；出厂值固化
    /// 当前出厂风格 `curseen_default.style.json` 的 `key.idle.fill` 观感。
    /// 坏色串由消费端回落内建默认，不改写用户原串。
    #[serde(default = "default_keyboard_pet_bubble_fill")]
    pub bubble_fill: String,
    /// 气泡文字色（含空格 ␣ 自绘字形），出厂 `#FFFF00FF`。全局独立，同
    /// [`Self::bubble_fill`]。
    #[serde(default = "default_keyboard_pet_bubble_text")]
    pub bubble_text: String,
    /// 气泡边框线颜色，出厂 `#00FFFFBF`。全局独立，同 [`Self::bubble_fill`]。
    #[serde(default = "default_keyboard_pet_bubble_border")]
    pub bubble_border: String,
    /// 气泡边框粗细（px，0–4，出厂 1.0）。运行期钳制；全局独立，同
    /// [`Self::bubble_fill`]。
    #[serde(default = "default_keyboard_pet_bubble_border_width")]
    pub bubble_border_width: f32,
    /// 气泡圆角（px，0–20，出厂 7.0）。绘制时再钳到气泡高的一半；全局独立，同
    /// [`Self::bubble_fill`]。
    #[serde(default = "default_keyboard_pet_bubble_radius")]
    pub bubble_radius: f32,
    /// ★ 气泡接管键帽文字（2026-12-15 用户拍板，二值开关）：开 = 键帽文字隐藏，
    /// 按键一律冒气泡（气泡就是文字的替身）；不勾 = 键帽文字**总是**显示、不冒
    /// 气泡——旧版"字号低于可读线整板隐藏"的自动判据已删，键帽显隐只由本开关
    /// 与紧凑样式决定（紧凑样式恒不印字，与本开关叠加）。
    #[serde(default)]
    pub bubble_takeover: bool,
    /// 气泡存活毫秒数（没有被新键顶替时的显示时长）。高级设置：只写 config，
    /// 面板 UI 不暴露。0/负数回落默认 5000。
    #[serde(default = "default_keyboard_pet_bubble_life_ms")]
    pub bubble_life_ms: f64,
    /// 按键气泡数量：同时最多显示几颗（1~10，出厂 5）。面板「按键气泡」卡滑条；
    /// 入队封顶、绘制上限与直播取景上沿高度都按 `pet_util::config_bubble_max` 钳制后的值算。
    #[serde(default = "default_keyboard_pet_bubble_max")]
    pub bubble_max: u32,
    /// 按键气泡停靠位置（右侧竖排[出厂默认] / 左侧竖排 / 下方横排）。下方横排固定在桌布
    /// 底沿之外的预留气泡带里，选它时整组内容常驻上移一条带的高度；详见 [`BubblePlacement`]。
    #[serde(default)]
    pub bubble_placement: BubblePlacement,
    /// Q 弹（jelly）速率倍率：0 = 关闭形变，1~10 = 越大回弹越快（出厂 5.0）。
    /// Q弹时间常数 ∝ 1/speed；0 时 tick 跳过弹簧并清零形变（面板「Tee 形象」）。
    #[serde(default = "default_keyboard_pet_jelly_speed")]
    pub jelly_speed: f32,
    /// 画面宽度占屏幕宽度的百分比（高度按皮肤画布等比）。
    ///
    /// ★ 2026-12-09 起不再由面板直接调：总「缩放」滑条已删除，改由下面两个
    /// 独立比例（人物 / 键盘）控制各自大小。本字段固定为出厂 28%，作为画布基准
    /// 保留——面板的总缩放换算已移除，老配置里非 28 的值读进来仍生效（兼容），
    /// 但保存后不会被面板改写。
    #[serde(default = "default_keyboard_pet_width_pct")]
    pub width_pct: f32,
    /// 人物比例（0.1~5.0，出厂 1.0）：只缩放 tee 人物（含手/脚/武器，同 base 缩放），
    /// 不改键盘板。放「Tee 形象」卡；脚底仍贴键盘顶（tee_y 按 base 反解）。
    #[serde(default = "default_keyboard_pet_pet_scale")]
    pub pet_scale: f32,
    /// 活动宽度（单位 = 人物可见宽度，出厂 3、最高 10）：人物离中央的**单侧**活动范围。
    /// 0/负数 = 沿用行为方案里的 `wander.range_px`（老配置兼容）。
    #[serde(default = "default_keyboard_pet_activity_width")]
    pub activity_width: f32,
    /// 最后一次键鼠活动后，多久才允许开始走动/游戏动作（秒，出厂 5、最低 5、最高 30）。
    /// 替代原来的 `TYPE_EXIT_LINGER_MS` 常量：手离开键盘后先坐/站够这段时间再起身。
    #[serde(default = "default_keyboard_pet_wander_wait_sec")]
    pub wander_wait_sec: f32,
    /// 人物与键盘的额外距离（**人物高度的百分比**，出厂 -20 = 键盘叠到脚上，
    /// 2026-12-11 用户拍板的出厂观感）。
    /// 正值把人物上移拉开间隔；负值让人物下压、键盘叠到脚上（"键盘放在坐姿脚上"）。
    /// 放「位置」卡。应用点：`tee_y -= gap_pct/100 × base`。
    #[serde(default = "default_keyboard_pet_kb_gap_pct")]
    pub kb_gap_pct: f32,
    /// **已废弃**：桌宠位置统一由 `virtual_keyboard.placement` + 四向偏移决定，无读取方。
    /// 保留只为旧配置可读：`persist` 的 JSON 迁移在反序列化前仍看得到原始键；新保存不再
    /// 写回（`skip_serializing`）。不要新增读取方。
    #[serde(default = "default_keyboard_pet_placement", skip_serializing)]
    pub placement: String,
    /// **已废弃**：见 `placement`；旧像素边距由 `persist` 迁移成 `legacy_margin_px`。
    #[serde(default = "default_keyboard_pet_margin", skip_serializing)]
    pub margin: i32,
    /// 水平/垂直**偏移**（占屏幕宽/高的百分比，-25~25，出厂 0）。
    /// 与虚拟键盘的四向偏移同口径：placement 定锚点，偏移再平移。
    #[serde(default)]
    pub offset_x_pct: f32,
    #[serde(default)]
    pub offset_y_pct: f32,
    /// 游戏官方表情（emoticons.png）：唤醒/连击/撞墙/睡眠时头顶浮起。
    /// 渲染口径与游戏一致（players.cpp:908-936），见 `keyboard_pet::emote`。
    #[serde(default = "default_keyboard_pet_emotes")]
    pub emotes: bool,
    /// 鼠标反应档位（`hand_only` 仅手部跟随 / `gaze_on_press` 按键时注视 / `full` 完整反应，
    /// 出厂 [`MouseReactionMode::Full`]）。字段名沿用旧名 `mouse_move_reaction` 以保配置兼容；
    /// 旧 `false`/`off` 读盘归入仅手部跟随，`true`/`full` 归入完整反应（详见 [`MouseReactionMode`]）。
    #[serde(default)]
    pub mouse_move_reaction: MouseReactionMode,
    /// 头顶表情符号的独立大小倍率（面板滑条 0.5~2.0，出厂 1.0 = 现行观感）。
    ///
    /// 2026-12-14 用户反馈"表情有点大"：此前表情与人物绑死比例（`EMOTE_SIZE × base`），
    /// 现在乘上本系数独立缩放；≤0 视为未设置回落 1.0（与 vk `border_width`
    /// 的"≤0 回落内建"同口径），见 `keyboard_pet::scene::emote_scale_of`。
    #[serde(default = "default_keyboard_pet_emote_scale")]
    pub emote_scale: f32,
    /// 键盘样式开关（见 [`default_keyboard_pet_compact`]）。
    #[serde(default = "default_keyboard_pet_compact")]
    pub compact_keyboard: bool,
    /// 表情（部件皮肤用）：`normal / angry / pain / happy / dead / surprise`。
    /// 图层式皮肤（base/keys/paw）没有表情概念，忽略此字段。
    #[serde(default = "default_keyboard_pet_expression")]
    pub expression: String,
    /// 表情模式：`fixed`（固定用 `expression`）/ `cycle`（按 `expression_cycle_ms`
    /// 定时轮换全部表情）/ `auto`（按按键频率自动切换：狂敲→angry、连击→happy、
    /// 空闲超 10s→dead）。仅部件皮肤生效。
    #[serde(default = "default_keyboard_pet_expression_mode")]
    pub expression_mode: String,
    /// `cycle` 模式的轮换间隔（毫秒，下限 1000）。
    #[serde(default = "default_keyboard_pet_cycle_ms")]
    pub expression_cycle_ms: u32,
    /// 键位映射：真实键（W3C code，如 `KeyW` / `ArrowUp` / `MouseLeft`）→ 皮肤
    /// **槽位名**。皮肤 `skin.json` 的 `anchors` 按槽位名给落点；这里决定"哪个真实
    /// 键触发哪个槽位的手势"。查表顺序：本表 → 皮肤自带 `keymap` → 同名直配。
    /// 留空 = 同名直配（旧皮肤 anchors 直接用键名，行为不变）。
    ///
    /// 例（方向键玩 WASD 皮肤）：`{"ArrowUp":"R1","ArrowLeft":"L1","ArrowDown":"L2","ArrowRight":"L3"}`
    #[serde(default)]
    pub keymap: std::collections::BTreeMap<String, String>,
}

impl KeyboardPetSettings {
    /// 气泡整体倍率范围（含端点）：面板滑条、写回钳制、渲染几何共用这一份。
    pub const BUBBLE_SCALE_RANGE: (f32, f32) = (0.6, 2.0);
    /// 气泡整体倍率出厂值。
    pub const BUBBLE_SCALE_DEFAULT: f32 = 1.0;
    /// 气泡边框粗细范围（px）。
    pub const BUBBLE_BORDER_WIDTH_RANGE: (f32, f32) = (0.0, 4.0);
    /// 气泡边框粗细出厂值。
    pub const BUBBLE_BORDER_WIDTH_DEFAULT: f32 = 1.0;
    /// 气泡圆角范围（px；参考虚拟键盘 `CornerRadius` 的 0–40px 口径，
    /// 与气泡整体倍率同比缩放后，绘制时再钳到气泡高的一半）。
    pub const BUBBLE_RADIUS_RANGE: (f32, f32) = (0.0, 40.0);
    /// 气泡圆角出厂值。
    pub const BUBBLE_RADIUS_DEFAULT: f32 = 7.0;
    /// 气泡背景色内建默认 = 出厂值（坏色串兜底与出厂默认同源）。
    pub const BUBBLE_FILL_DEFAULT: &'static str = "#000000BF";
    /// 气泡文字色内建默认 = 出厂值。
    pub const BUBBLE_TEXT_DEFAULT: &'static str = "#FFFF00FF";
    /// 气泡边框色内建默认 = 出厂值。
    pub const BUBBLE_BORDER_DEFAULT: &'static str = "#00FFFFBF";
}

impl Default for KeyboardPetSettings {
    fn default() -> Self {
        Self {
            enabled: default_keyboard_pet_enabled(),
            skin: default_keyboard_pet_skin(),
            behavior: default_keyboard_pet_behavior(),
            weapon_sheet: default_keyboard_pet_sheet(),
            emote_sheet: default_keyboard_pet_sheet(),
            particle_sheet: default_keyboard_pet_sheet(),
            hue_rotate: 0.0,
            hand_press_flatten: default_keyboard_pet_hand_press_flatten(),
            deskmat_fill: default_keyboard_pet_deskmat_fill(),
            deskmat_enabled: default_keyboard_pet_deskmat_enabled(),
            bubble_font: default_keyboard_pet_bubble_font(),
            bubble_scale: default_keyboard_pet_bubble_scale(),
            bubble_fill: default_keyboard_pet_bubble_fill(),
            bubble_text: default_keyboard_pet_bubble_text(),
            bubble_border: default_keyboard_pet_bubble_border(),
            bubble_border_width: default_keyboard_pet_bubble_border_width(),
            bubble_radius: default_keyboard_pet_bubble_radius(),
            bubble_takeover: false,
            bubble_life_ms: default_keyboard_pet_bubble_life_ms(),
            bubble_max: default_keyboard_pet_bubble_max(),
            bubble_placement: BubblePlacement::RightVertical,
            jelly_speed: default_keyboard_pet_jelly_speed(),
            width_pct: default_keyboard_pet_width_pct(),
            pet_scale: default_keyboard_pet_pet_scale(),
            activity_width: default_keyboard_pet_activity_width(),
            wander_wait_sec: default_keyboard_pet_wander_wait_sec(),
            kb_gap_pct: default_keyboard_pet_kb_gap_pct(),
            placement: default_keyboard_pet_placement(),
            margin: default_keyboard_pet_margin(),
            offset_x_pct: 0.0,
            offset_y_pct: 0.0,
            emotes: true,
            mouse_move_reaction: MouseReactionMode::Full,
            emote_scale: default_keyboard_pet_emote_scale(),
            compact_keyboard: default_keyboard_pet_compact(),
            expression: default_keyboard_pet_expression(),
            expression_mode: default_keyboard_pet_expression_mode(),
            expression_cycle_ms: default_keyboard_pet_cycle_ms(),
            keymap: Default::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pet(json: &str) -> KeyboardPetSettings {
        serde_json::from_str(json).unwrap_or_else(|e| panic!("{json} 应可读：{e}"))
    }

    /// 一个坏值只回落它自己的默认，不能让整份 keyboard_pet 反序列化失败——
    /// persist 对读不出的配置会备份成坏文件并重置出厂值，代价是整份用户配置。
    #[test]
    fn mouse_reaction_mode_bad_values_fall_back_to_default() {
        for bad in [r#"null"#, r#"0"#, r#"-1"#, r#"1.5"#, r#""bogus""#] {
            let json = format!(r#"{{"mouse_move_reaction": {bad}}}"#);
            assert_eq!(
                pet(&json).mouse_move_reaction,
                MouseReactionMode::Full,
                "{bad} 应回落出厂默认"
            );
        }
        for (raw, want) in [
            (r#""hand_only""#, MouseReactionMode::HandOnly),
            (r#""off""#, MouseReactionMode::HandOnly),
            (r#"false"#, MouseReactionMode::HandOnly),
            (r#""gaze_on_press""#, MouseReactionMode::GazeOnPress),
            (r#""full""#, MouseReactionMode::Full),
            (r#"true"#, MouseReactionMode::Full),
        ] {
            let json = format!(r#"{{"mouse_move_reaction": {raw}}}"#);
            assert_eq!(pet(&json).mouse_move_reaction, want, "{raw}");
        }
    }

    #[test]
    fn bubble_placement_bad_values_fall_back_to_default() {
        for bad in [r#"null"#, r#"0"#, r#"-1"#, r#"1.5"#, r#""bogus""#] {
            let json = format!(r#"{{"bubble_placement": {bad}}}"#);
            assert_eq!(
                pet(&json).bubble_placement,
                BubblePlacement::RightVertical,
                "{bad} 应回落出厂默认"
            );
        }
        for (raw, want) in [
            (r#""right_vertical""#, BubblePlacement::RightVertical),
            (r#""left_vertical""#, BubblePlacement::LeftVertical),
            (r#""bottom_horizontal""#, BubblePlacement::BottomHorizontal),
        ] {
            let json = format!(r#"{{"bubble_placement": {raw}}}"#);
            assert_eq!(pet(&json).bubble_placement, want, "{raw}");
        }
    }

    /// 气泡样式七项（全局独立）：出厂默认、显式字段 JSON 往返、坏色/越界原样保留。
    ///
    /// 范围钳制在消费端（面板 `apply_to` 与渲染 `pet_util`），**配置层不校验**：
    /// 一次坏值只该回落它自己的默认，不能让整份 keyboard_pet 反序列化失败
    /// （persist 会备份并重置整份用户配置），也不该把用户的原始值悄悄改写。
    #[test]
    fn bubble_style_defaults_and_json_roundtrip() {
        let d = KeyboardPetSettings::default();
        assert_eq!(d.bubble_scale, 1.0);
        assert_eq!(d.bubble_fill, "#000000BF");
        assert_eq!(d.bubble_text, "#FFFF00FF");
        assert_eq!(d.bubble_border, "#00FFFFBF");
        assert_eq!(d.bubble_border_width, 1.0);
        assert_eq!(d.bubble_radius, 7.0);
        assert_eq!(d.bubble_font, 0.0, "字号 0 = 内建 20 的哨兵");

        // 旧配置缺这些键：全部走内建默认，不报错。
        assert_eq!(pet("{}"), d);

        // 显式字段：读入 → 写出 → 读回完全一致。
        let cfg = pet(r##"{
                "bubble_scale": 1.5,
                "bubble_fill": "#11223344",
                "bubble_text": "#AABBCCDD",
                "bubble_border": "#01020304",
                "bubble_border_width": 2.5,
                "bubble_radius": 12.0,
                "bubble_font": 26.0
            }"##);
        assert_eq!(cfg.bubble_scale, 1.5);
        assert_eq!(cfg.bubble_fill, "#11223344");
        assert_eq!(cfg.bubble_text, "#AABBCCDD");
        assert_eq!(cfg.bubble_border, "#01020304");
        assert_eq!(cfg.bubble_border_width, 2.5);
        assert_eq!(cfg.bubble_radius, 12.0);
        assert_eq!(cfg.bubble_font, 26.0);
        let out = serde_json::to_value(&cfg).expect("可序列化");
        let back: KeyboardPetSettings = serde_json::from_value(out).expect("写出的配置可读回");
        assert_eq!(back, cfg);

        // 坏色串 / 越界数值：配置层原样保留，消费者各自兜底与钳制。
        let raw = pet(
            r#"{"bubble_scale":9.0,"bubble_fill":"not-a-color","bubble_border_width":-3.0,"bubble_radius":99.0}"#,
        );
        assert_eq!(raw.bubble_scale, 9.0);
        assert_eq!(raw.bubble_fill, "not-a-color");
        assert_eq!(raw.bubble_border_width, -3.0);
        assert_eq!(raw.bubble_radius, 99.0);
    }

    /// 废弃键：旧配置仍可读（persist 的 JSON 迁移在反序列化前看原始键），
    /// 但新保存不再写回死键。
    #[test]
    fn deprecated_placement_and_margin_read_but_do_not_serialize() {
        let cfg = pet(r#"{"placement":"top_left","margin":120}"#);
        assert_eq!(cfg.placement, "top_left");
        assert_eq!(cfg.margin, 120);

        let out = serde_json::to_value(&cfg).expect("可序列化");
        assert!(out.get("placement").is_none(), "废弃键不应再写回：{out}");
        assert!(out.get("margin").is_none(), "废弃键不应再写回：{out}");
        assert!(out.get("bubble_placement").is_some(), "其它字段照常写回");
        let back: KeyboardPetSettings = serde_json::from_value(out).expect("写出的配置可读回");
        assert_eq!(back, KeyboardPetSettings::default());
    }
}
