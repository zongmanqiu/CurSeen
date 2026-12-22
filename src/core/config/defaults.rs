//! 出厂默认值：字段的 `default_*()`、各 `Default` 实现，以及下拉档位表
//! （码率 / 帧率 / 分辨率 / 降噪 / GIF / 边框 / 贴图环容量）。
//!
//! ★ 这里只管"默认值与档位表"：字段定义在 `sections.rs`，读写与迁移在 `persist.rs`。

use std::collections::{BTreeMap, HashMap};

use serde::{Deserialize, Serialize};

// 兄弟子模块同属本模块命名空间，glob 互引（未用不告警）。
use super::sections::*;
use super::*;

// ─── 默认值函数 ───

pub(crate) fn default_cursor_outer() -> u32 {
    60
}
pub(crate) fn default_cursor_arc() -> u32 {
    5
}
pub(crate) fn default_fullscreen_zoom() -> u32 {
    2
}
pub(crate) fn default_pip_panel_w() -> f32 {
    0.2
}
pub(crate) fn default_pip_panel_h() -> f32 {
    0.2
}
pub(crate) fn default_pip_zoom() -> u32 {
    2
}
pub(crate) fn default_pip_anchor() -> u32 {
    1 // 默认左上角贴边
}
pub(crate) fn default_pip_border() -> String {
    "#00FF00C8".into()
}
pub(crate) fn default_cursor_color() -> String {
    "#FF000080".into()
}
pub(crate) fn default_hover_image() -> String {
    String::new()
}
pub(crate) fn default_hover_type() -> String {
    "solid".to_string()
}
pub(crate) fn default_sound_volume() -> u32 {
    100
}
pub(crate) fn default_ripple_size() -> u32 {
    100
}
pub(crate) fn default_ripple_duration() -> u32 {
    300
}
pub(crate) fn default_trail_effect() -> String {
    "pixie_dust".into()
}
pub(crate) fn default_timer_mode() -> String {
    "countup".into()
}
pub(crate) fn default_timer_duration() -> u64 {
    300
}
/// 计时器出厂默认（用户口径）：**顶部居中 + 双偏移 0 + 48pt 字号**。
///
/// 位置这块之所以给"顶部居中的整数下标"而不是"0 中央"：中央默认读秒会压在屏幕正中，
/// 挡视线也容易被其它浮窗盖住；顶部居中是"看得见又不碍事"的那一档。偏移量纲是屏幕
/// 宽/高的百分比，0 即不动。
pub(crate) fn default_timer_anchor() -> u32 {
    1
}
/// 计时器字号出厂 48pt（用户口径）。
pub(crate) fn default_timer_font() -> u32 {
    48
}
pub(crate) fn default_ripple_bindings() -> HashMap<String, ButtonRippleCfg> {
    HashMap::new()
}

/// 反序列化缺字段时的默认值：**空表**（与 `default_ripple_bindings` 一致）。
///
/// 不用"五键齐全"的版本：空表才能让 [`Config::migrate_sound_bindings`] 分辨出
/// "这是 1.0 的老配置，一条声音绑定都没有"，从而把老字段搬进来。
pub(crate) fn default_sound_bindings() -> HashMap<String, ButtonSoundCfg> {
    HashMap::new()
}

/// 出厂默认的五键声音绑定。
///
/// ★ 关键不变量：五键的 `file` 都必须**指向一个真实存在的声音**（这里统一用
/// `default_sound_file()`）。留空串会被下拉解析成"目录里第一个 wav"（`index_of("")` 回退 0），
/// 于是面板第一次 `apply_to` 就把 `""` 改写成 `"click1"` 之类的名字——同样属于"没动控件却
/// 落盘"。中键 / 侧键默认关着，预置一个声音并不会响；真要换，下拉就在标题栏上。
pub(crate) fn seeded_sound_bindings() -> HashMap<String, ButtonSoundCfg> {
    let preset = default_sound_file();
    BUTTON_KEYS
        .into_iter()
        .map(|k| {
            (
                k.to_string(),
                ButtonSoundCfg {
                    file: preset.clone(),
                    ..Default::default()
                },
            )
        })
        .collect()
}

/// 出厂默认的五键波纹绑定。
///
/// ★ 关键不变量：`script` 必须**已经**写着解析后的效果 id（"disc"）。
/// `ui::model::apply_to` 把选中效果写回 `script`，若出厂值留空串（靠 `style` 兜底），
/// 那么面板第一次 `apply_to` 就会把 `""` 改成 `"disc"` —— 表现为"没动任何控件却落盘"，
/// 会让 `model_no_spurious_change` 这类 roundtrip 断言失败，也会让配置文件每次开面板
/// 都被重写。
///
/// `style` / `size` / `duration` / `color` 是 1.0 的内置样式字段，现在**只读**：
/// 脚本缺失时 Rust `Ripple` 兜底用它决定外观（见 `modules::trail::controller::on_click`），
/// 同时也是老配置 → 脚本参数的迁移源（见 `ui::model::migrate_clickfx`）。
pub(crate) fn seeded_ripple_bindings() -> HashMap<String, ButtonRippleCfg> {
    let mk = |color: &str| ButtonRippleCfg {
        enabled: false,
        style: "ring".into(),
        size: 100,
        duration: 300,
        color: color.into(),
        script: "disc".into(),
        script_params: HashMap::new(),
    };
    // 颜色统一 #FF0000（脚本默认），不再沿用 1.0 的左黄/右蓝/中白。
    let colors = ["#FF0000", "#FF0000", "#FF0000", "#FF0000", "#FF0000"];
    BUTTON_KEYS
        .into_iter()
        .zip(colors)
        .map(|(k, c)| (k.to_string(), mk(c)))
        .collect()
}

pub(crate) fn default_sound_file() -> String {
    "mouseclick1".into()
}
pub(crate) fn default_fade_duration() -> f32 {
    1.0
}
pub(crate) fn default_density() -> u32 {
    5
}
pub(crate) fn default_trail_opacity() -> f32 {
    0.5
}
pub(crate) fn default_spawn_interval() -> u32 {
    100
}
pub(crate) fn default_particle_size() -> u32 {
    5
}
pub(crate) fn default_color_mode() -> String {
    "rainbow".into()
}
pub(crate) fn default_fixed_color() -> String {
    "#FFFF00".into()
}
pub(crate) fn default_placement() -> String {
    "bottom_right".into()
}
pub(crate) fn default_bottom_offset() -> i32 {
    // 垂直偏移出厂 5（原 10）。
    5
}
/// 虚拟键盘的「下偏移」出厂值：**5（=%）**。
///
/// ★ 为什么另立一个而不共用 [`default_bottom_offset`]（5）：两个功能各自演进，
/// "改一处动两家"是隐患——与 `default_vk_font_size` / `default_font_size` 同一条纪律。
/// （两者恰好同为 5，但这是巧合不是合并理由。）
pub(crate) fn default_vk_bottom_offset() -> f32 {
    5.0
}
/// 虚拟键盘的「右偏移」出厂值：**0.5（=%）**（用户定档）。
///
/// 出厂方位是 `bottom_right`，所以「水平偏移」这一根收敛到 `right_offset` 上
/// （见 `ui::model::apply_to` 的收敛段）。0.5% 让整块键盘离右边只留一条窄缝。
pub(crate) fn default_vk_right_offset() -> f32 {
    0.5
}
pub(crate) fn default_popup_width() -> u32 {
    15
}
pub(crate) fn default_opacity() -> f32 {
    1.0
}
pub(crate) fn default_fade_delay() -> u32 {
    10
}
pub(crate) fn default_font_size() -> u32 {
    16
}
pub(crate) fn default_font_color() -> [u8; 4] {
    [255, 255, 0, 255]
}
pub(crate) fn default_fun_color() -> [u8; 4] {
    [255, 0, 0, 255]
}
pub(crate) fn default_symbol_color() -> [u8; 4] {
    [255, 255, 255, 255]
}
pub(crate) fn default_bg_color() -> [u8; 4] {
    // 背景色出厂 #00000040（黑 + 25% alpha）。
    // ★ 顺序是 **[R, G, B, A]**（见 `modules::key_display::settings::rgba_to_argb`：
    // `Argb::new(rgba[3], rgba[0], …)`）——写成 [0x40,0,0,0] 会被读成 R=0x40 全透明红，
    // 面板显示 "#40000000"（夜实测）。
    [0, 0, 0, 0x40]
}
pub(crate) fn default_merge_interval() -> f32 {
    // 合并间隔出厂 1.0（原 1.5），量程同步改 0.5–10（见面板滑条）。
    1.0
}
pub(crate) fn default_display_mode() -> String {
    "all".into()
}
pub(crate) fn default_pen_color() -> String {
    "#000000FF".into()
}
pub(crate) fn default_pen_width() -> u32 {
    4
}
pub(crate) fn default_pen_style() -> String {
    "solid".into()
}
pub(crate) fn default_toggle_drawing() -> String {
    "Ctrl+Shift+D".into()
}
pub(crate) fn default_panel_hotkey() -> String {
    "Ctrl+Shift+D".into()
}
/// ★ 用户口径：这两把**出厂留空**（空 = 停用）。
///
/// 配套的还有两件事：`#[serde(default = "…")]` 与 `impl Default` 都走这里（同值，不会
/// "手删一行配置就换一套默认"）；`build/config.json` 里的旧值键（`"Alt+G"` / `"Alt+W"`）
/// 必须同步删掉，否则新默认被旧值挡住。
///
/// 这把键以前是「进标注 / 进白板」的唯一入口，`Alt+G` / `Alt+W` 出厂就占着用户的顺手
/// 键位。现在这两项归于「屏幕标注」卡的总开关 + 页内按钮，快捷键归用户自己挑；
/// **画笔 1..9 / 橡皮 / 直线…那 9 把仍是出厂单键**（`1`..`9`），它们是功能内部的切换
/// 键、不与系统冲突，用户也没要求动。
pub(crate) fn default_hk_screen() -> String {
    String::new()
}
pub(crate) fn default_hk_white() -> String {
    String::new()
}
pub(crate) fn default_hk_pen1() -> String {
    "1".into()
}
pub(crate) fn default_hk_pen2() -> String {
    "2".into()
}
pub(crate) fn default_hk_pen3() -> String {
    "3".into()
}
pub(crate) fn default_hk_eraser() -> String {
    "4".into()
}
pub(crate) fn default_hk_line() -> String {
    "5".into()
}
pub(crate) fn default_hk_arrow() -> String {
    "6".into()
}
pub(crate) fn default_hk_rect() -> String {
    "7".into()
}
pub(crate) fn default_hk_ellipse() -> String {
    "8".into()
}
pub(crate) fn default_hk_text() -> String {
    "9".into()
}
pub(crate) fn default_hk_mosaic() -> String {
    "0".into()
}
/// 「序号」贴纸的出厂键位：留空（停用）。
///
/// ★ 空串是**唯一**合法的出厂值（其它书写键出厂就占着 `1`~`9`/`0`），留空才有得让用户在
/// 面板里自己挑一把不打架的键；这也是"出厂默认只许一处字面量"的落点（仅此一处）。
pub(crate) fn default_hk_stamp() -> String {
    String::new()
}
pub(crate) fn default_true() -> bool {
    true
}
pub(crate) fn default_hk_screenshot() -> String {
    // ★ 用户口径：截图与贴图的三把快捷键出厂**全留空**（空 = 停用）。
    // 历史出厂值 `Alt+S` 随之作废；存量配置不迁移。
    String::new()
}
/// ★★ 出厂值**必须不含 Ctrl**（用户报错后改，当时出厂 `Alt+Q`）。
///
/// "按住 Ctrl 进截图编辑态"是靠 [`crate::core::hotkeys::with_ctrl`] 从本体拼出一个
/// Ctrl 变体实现的，而该函数对**本身已含 Ctrl** 的规格返回空串 —— 那意味着"再按住 Ctrl"
/// 物理上不存在另一种按法，这把键**永远进不了编辑态**。
///
/// 历史教训：旧默认值 `Ctrl+Alt+Q` 正好踩中——截图（当时的 `Alt+S`）按住 Ctrl 能进编辑态，
/// 截图并贴图按住 Ctrl 毫无反应。改 `Alt+Q` 后本体 = 纯截图并贴图（一键直达，不打折），
/// Ctrl 变体 `Ctrl+Alt+Q` = 编辑态 + 确认后钉到桌面。
///
/// ★ 出厂**留空**（用户口径：截图与贴图三把快捷键全不预置）。这条纪律仍然
/// 生效：用户自己配的值若含 Ctrl，[`Config::snap_keys_missing_ctrl_variant`] 会在启动
/// 日志里点名，[`Config::migrate_snap_hotkey_shadowing`] 负责拆撞弦。
///
/// 存量配置**不迁移**：他们配过的键保持原语义。
pub(crate) fn default_hk_screenshot_pin() -> String {
    String::new()
}
/// 贴图键没有编辑语义（`pin_next` 只是贴剪贴板内容），含不含 Ctrl 都无所谓。
/// ★ 出厂留空（历史值 `Ctrl+Alt+P`）。
pub(crate) fn default_hk_pin_clipboard() -> String {
    String::new()
}
/// 长截图快捷键同一条出厂留空规则（新增功能）：一键开关、全局语义，
/// 想用的用户在面板里自己设一把，不替用户占全局键位。
pub(crate) fn default_hk_scroll() -> String {
    String::new()
}
/// 宽截图快捷键：与长截图同一条出厂留空规则（新增功能）。
pub(crate) fn default_hk_scroll_wide() -> String {
    String::new()
}
/// 贴图历史环容量默认值。与 `runtime::snap::PIN_RING_CAP` 同源（用户要求 10）。
/// config 是 core 层、不依赖 runtime，故此处只能再写一个字面量——由
/// `pin_ring_cap_matches_runtime_default` 这条测试锁住两边一致。
pub(crate) fn default_pin_ring_cap() -> usize {
    DEFAULT_PIN_RING_CAP
}
/// 截图边框档位出厂**"无"**（用户口径：下拉 `无 / 单层 / 双层`）——所有功能
/// 默认全关的既定口径，边框会改变每一张截图的产物（+2 或 +4px），不该替用户做这个主。
/// 值 = `BORDER_MODE_VALUES`（`core::config`），面板下拉与运行期匹配共用。
pub(crate) fn default_shot_border_mode() -> String {
    "none".to_string()
}
/// 截图边框**第一层**（紧贴图片）颜色出厂**纯黑 `#000000`**（用户口径）。
///
/// 6 位串 = 100% 不透明度（全项目颜色口径：`#RRGGBB` / `#RRGGBBAA`，α 在末尾，
/// 见 `core::color::Rgba::parse_hex`）。存 6 位与取色器"不透明时写 6 位"的回写
/// 规则一致，避免"开一次面板就被改写成 8 位"的假改动。
pub(crate) fn default_shot_border_color() -> String {
    "#000000".to_string()
}
/// 截图边框**第二层**（外围）颜色出厂**纯白 `#FFFFFF`**（用户口径：
/// 一黑一白 = 任何背景色下至少有一层能和背景拉开，与贴图窗两层描边同一结论）。
/// 只在档位 = "double" 时使用。
pub(crate) fn default_shot_border_color_outer() -> String {
    "#FFFFFF".to_string()
}
pub(crate) fn default_hk_record() -> String {
    // ★ 用户口径：录屏快捷键出厂**留空**（历史值 `Alt+R`）。
    // 与截图三键、GIF 录制/裁剪同一条规则——**快捷键出厂全留空，键位交给用户**；
    // 留一把出厂预置的键等于替用户占了一个全局快捷键位（常与其它软件撞），
    // 而"没配键 = 功能未启用"是可见的（面板里空框），不会变成"按了没反应"。
    String::new()
}
pub(crate) fn default_hk_record_region() -> String {
    // ★ 选区录屏快捷键与录屏快捷键同一条出厂留空规则：复用 GIF 选框
    // 录区域是低频功能，想用的用户在面板里自己设一把，不替用户占全局键位。
    String::new()
}
pub(crate) fn default_hk_record_trim() -> String {
    // ★ MP4 时间裁剪快捷键同一条出厂留空规则。
    String::new()
}
pub(crate) fn default_fps() -> u32 {
    30
}
/// 码率出厂档：**自动**（见 [`DEFAULT_BITRATE`] 的理由）。
pub(crate) fn default_bitrate() -> String {
    DEFAULT_BITRATE.to_string()
}

/// 读码率：同时吃**旧数字下标**与**新字符串取值**。
///
/// 老配置里 `bitrate`（或更老的 `quality`）是个下标，`0/1/2` 分别代表 4/8/14 Mbps；
/// 新配置里是自描述取值（`"auto"` / `"8000"` / …）。两者靠 JSON 的类型天然分开
/// （数字 vs 字符串），所以用 `untagged` 一次分流，不需要额外标记字段。
///
/// ★ 数字一律按**旧语义**翻译：新表里同一个数字的含义已经变了，若按新语义解释，
/// 老用户的档位会静默平移一格。
///
/// ★★ 但数字不只有"旧下标"一种来源 —— 手改 `config.json` 的人很自然会写
/// `"bitrate": 40000`（他想要 40 Mbps）。若一律按旧下标处理，这种写法会**静默**
/// 回落到「自动」，用户只会觉得"我明明写了码率怎么没用"。所以按数量级分开：
/// `0..=2` 是旧下标（历史上只有这三个值），`>= 500` 视为 kbps 本身，
/// 其余（3~499 这种既不是合法下标、也不像码率的数）回落自动。
pub(crate) fn de_bitrate<'de, D>(d: D) -> std::result::Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    /// 数字 >= 这个值就当成 kbps 本身（< 500 kbps 的档位不存在，也没有这种手改理由）。
    const KBPS_THRESHOLD: u64 = 500;
    // ★ 用 `Value` 分流而非 `untagged`：untagged 的 Number(u64) 遇到负数/小数/null/
    // 数组/对象会整体匹配失败，`?` 把错误抛给上层 ⇒ 整份 config.json 解析失败被
    // 备份+重置（与项目「一个字段解不开不能让整份配置失败」的纪律相反）。
    // 这里保证：**任何** JSON 值都能解出一个 String，认不出的回落出厂自动档。
    let v = serde_json::Value::deserialize(d)?;
    Ok(match v {
        // 整数：沿用旧语义（0..=2 旧下标 / >=500 kbps / 其余回落）。
        serde_json::Value::Number(n) if n.as_u64().is_some() => {
            let n = n.as_u64().unwrap_or(0);
            if (n as usize) < RECORD_BITRATE_LEGACY_INDEX.len() {
                RECORD_BITRATE_LEGACY_INDEX[n as usize].to_string()
            } else if n >= KBPS_THRESHOLD {
                n.to_string()
            } else {
                DEFAULT_BITRATE.to_string()
            }
        }
        // 自描述取值。
        serde_json::Value::String(s) => s,
        // 负数 / 小数 / null / 数组 / 对象：认不出，回落自动档（不失败）。
        _ => DEFAULT_BITRATE.to_string(),
    })
}
pub(crate) fn default_mic_denoise() -> String {
    // ★ 用户口径：出厂**中**（`MIC_DENOISE_VALUES[2]`，历史值 `off`）。
    // 出厂默认麦克风已是"跟随系统默认"，不降噪的话笔记本内置麦的底噪（风扇/电流）
    // 会原样录进去，而"录完发现有底噪"是不可逆的。
    MIC_DENOISE_VALUES[DEFAULT_MIC_DENOISE].to_string()
}
pub(crate) fn default_hk_gif() -> String {
    // ★ 用户口径：GIF 录制快捷键**默认空**（停用）。GIF 是低频功能，
    // 想用的用户在面板里自己设一把；不再默认占 Alt+Shift+G。
    String::new()
}
pub(crate) fn default_hk_gif_trim() -> String {
    // ★ 用户口径：与录制快捷键一起**出厂留空**（历史值 `Alt+Shift+T`）。
    // 裁剪是独立编辑入口（不录也能裁磁盘 GIF），但它同样是"一把全局快捷键"，
    // 按同一规则交给用户自配。
    String::new()
}
pub(crate) fn default_hk_timer() -> String {
    // ★ 用户口径：计时器**快捷键出厂留空**——
    // 不占用户全局键位，空框就是"停用且看得见"。想用再自己配 `Alt+T`
    // （`Timer` = 计时，与录屏 `Alt+R`、截图 `Alt+S`、标注 `Alt+G` 同为单字母族，
    // 互不相撞）。★ 与计时器一样**不设总开关**：快捷键为空串即等于停用。
    String::new()
}
pub(crate) fn default_hk_note() -> String {
    // ★★ 用户口径：便签**快捷键出厂留空**（沿用「所有快捷键出厂留空」定稿，
    // 当时便签/剪贴板漏网了，这次补上）——不占用户全局键位，空框就是"停用且看得见"。
    // 想用再自己配：`Alt+N`（`Note` = 便签），与 R/S/G/T/Z 不相撞（同族单字母）。
    // ★ 与计时器一样「快捷键即最顺手的开关」，不设总开关：快捷键为空串即停用。
    String::new()
}
pub(crate) fn default_hk_clipboard() -> String {
    // ★★ 用户口径：剪贴板**快捷键出厂留空**（同上）。`Alt+V`
    // （`View` = 查看历史）这把留给用户在面板里自己配，与 R/S/G/T/Z/N 不相撞
    // （同族单字母）。「快捷键即最顺手的开关」，不设总开关：快捷键为空串即停用。
    String::new()
}
pub(crate) fn default_clip_max_entries() -> usize {
    // ★ 出厂 = 「不限」（下标 3，用户定案；早期出厂为 500）。
    // 淘汰判据 `len() > max` 对 usize::MAX 恒不成立 → 只进不出；收藏 / 清空 /
    // 手动删除仍可主动清理。
    CLIP_ENTRIES_VALUES[3]
}
pub(crate) fn default_note_bg() -> [u8; 4] {
    // 出厂便签底（[R,G,B,A]）= `#8AE6FF`：淡青底 + 黑字，一条便签贴上去像纸片。
    [0x8A, 0xE6, 0xFF, 255]
}
pub(crate) fn default_note_text() -> [u8; 4] {
    // 出厂文字色（[R,G,B,A]）= `#000000`：配 `#8AE6FF` 底的黑字，对比度拉满。
    [0x00, 0x00, 0x00, 255]
}
pub(crate) fn default_note_edit() -> [u8; 4] {
    // 出厂编辑区色（[R,G,B,A]）= `#FFFFFF`：编辑区留白比标题栏亮一档，正文区与标题栏可区分。
    [0xFF, 0xFF, 0xFF, 255]
}
pub(crate) fn default_note_alpha() -> u32 {
    // 总不透明度（%）：80 = 半透但看得清（用户定档，原 100）。
    80
}
pub(crate) fn default_note_font() -> f32 {
    // 便签字号（逻辑像素）：24（用户定档，原 16）。
    24.0
}
pub(crate) fn default_hk_fullscreen_zoom() -> String {
    // 用户口径：出厂**留空**（此前 Alt+Z）——快捷键留给用户自己配。
    // 脱身不依赖本字段：全屏窗盖住一切时 Esc 分支仍在（runtime::input）。
    String::new()
}
pub(crate) fn default_vk_layout() -> String {
    "ansi_104".into()
}
pub(crate) fn default_vk_style() -> String {
    "curseen_default".into()
}
/// 一个标准键（1u）的出厂边长（逻辑像素）。
///
/// ★ 单位：1u = 键盘里最普通那颗字母键的边长，其余键按 `w`/`h` 的 u 数等比放大
/// （Backspace 2u、空格 6.25u……）。整块 104 键约 15u 宽 → 64 ≈ 960px。
///
/// 出厂值 32（用户定档，原 64）。
///
/// 64 那版是因为 34 时键帽只有 34px、图例字号 14px，`Home` / `PgUp` 这类 4 字母图例
/// 横向顶到描边。用户实测后定在 32 —— 与「键间空隙 0 + 圆角 0」同批，整块键盘收成
/// 紧凑的实心块。量程见 `vk_config::Bind::preset_range`（10~80）。
pub(crate) fn default_vk_key_size() -> u32 {
    32
}
/// 键间空隙出厂 **0**（用户定档，原 3）：键帽连成一片，靠描边分界。
pub(crate) fn default_vk_gap() -> u32 {
    0
}
pub(crate) fn default_vk_highlight() -> bool {
    // 出厂开：高亮是虚拟键盘的核心反馈，默认必须看得见按键。
    true
}
/// 按下下沉幅度的出厂值（逻辑像素）。3 = 与 ddnet 皮肤示例的原声明一致，
/// 换全局设置后其他风格也拿到这一档，0 = 关闭下沉。量程 0~12（见 preset_range）。
pub(crate) fn default_vk_press_sink() -> f32 {
    3.0
}
/// 键帽描边粗细出厂值（**物理像素**，延续原 `BORDER_W = 1.0` 的恒定口径）。
/// 量程 0.5~4.0（见 preset_range）。
pub(crate) fn default_vk_border_width() -> f32 {
    1.0
}
/// 虚拟键盘自己的字号默认值。
///
/// ★ 不共用 [`default_font_size`]（那是**击键回显**的 16）：两个功能各自演进，
/// "改一处动两家"是隐患。
pub(crate) fn default_vk_font_size() -> u32 {
    14
}
/// 虚拟键盘键帽圆角出厂值（逻辑像素）：**0 = 直角**（用户定档，原 4）。
///
/// ★ 一个参数只回答一个问题，不留隐式分支（更不再是"用键高的 14% 自动算"）。
/// ★ 改这个值必须**同步** `assets/Keyboard/styles/curseen_default.style.json`
/// 的 `tokens.radius`（圆角归风格）：面板值与出厂值相等时走风格兜底，只改一处会让
/// "出厂 0"被风格的旧值顶掉。
pub(crate) fn default_vk_corner_radius() -> u32 {
    0
}
pub(crate) fn default_vk_scale() -> f32 {
    1.0
}
/// 键帽底色出厂 `#000000BF`（用户定档，原 `#282C34D2`）。
///
/// 数组是 `[R, G, B, A]`；对应的十六进制串由 `vk_config::hex_of` 生成
/// —— 全项目颜色串只有 `#RRGGBB` / `#RRGGBBAA` 两种（alpha 在**末尾**）。
pub(crate) fn default_vk_key_color() -> [u8; 4] {
    [0, 0, 0, 0xBF]
}
/// 按下色出厂 `#0000FFBF`（原 `#4C8BF5EB`）。
pub(crate) fn default_vk_press_color() -> [u8; 4] {
    [0, 0, 255, 0xBF]
}
/// 描边色出厂 `#00FFFFBF`（原 `#636E72A0`）。
pub(crate) fn default_vk_border_color() -> [u8; 4] {
    [0, 255, 255, 0xBF]
}

/// 录屏**码率**档：显示名 → 目标码率（kbps，直接进编码器的 `MF_MT_AVG_BITRATE`）。
///
/// 这一档**唯一**作用就是写目标码率（`runtime` 把表值原样送进 `bitrate_kbps`），
/// 与像素数无关；显示名直接用实际码率，用户看到的就是写进文件的值。
///
/// ★ 码率与分辨率是两件事：原始分辨率下 4 Mbps 要喂 368 万像素，每像素比特只有 720p 档的
/// 四分之一——"选了 720p 还是糊"时该调的是这里。「自动」档按像素数算（见 [`auto_bitrate_kbps`]）。
pub const RECORD_BITRATE_LABELS: [&str; 7] = [
    "自动", "4 Mbps", "8 Mbps", "14 Mbps", "24 Mbps", "40 Mbps", "60 Mbps",
];
/// 与 [`RECORD_BITRATE_LABELS`] 同序的**落盘取值**（自描述，见 [`RecordSettings::bitrate`]）。
pub const RECORD_BITRATE_VALUES: [&str; 7] =
    ["auto", "4000", "8000", "14000", "24000", "40000", "60000"];
/// 与 [`RECORD_BITRATE_LABELS`] 同序的目标码率（kbps）。`0` = 自动，见 [`auto_bitrate_kbps`]。
pub const RECORD_BITRATE_KBPS: [u32; 7] = [0, 4_000, 8_000, 14_000, 24_000, 40_000, 60_000];

/// 码率出厂档：**自动**。
///
/// ★ 用户口径：固定档位表无法覆盖所有屏幕 —— 「原始」档在 1440p/4K 屏上
/// 就是 14 Mbps 喂 370 万/830 万像素，会饿死；而在 720p 上 14 Mbps 又纯属浪费。
/// 自动档把"分辨率 × 帧率"的账算对，是唯一不会在别人的屏幕上出错的选择。
pub const DEFAULT_BITRATE: &str = "auto";

/// 旧版**数字下标** → 新取值（0/1/2 = 4/8/14 Mbps）。只给 [`de_bitrate`] 读老配置用。
pub const RECORD_BITRATE_LEGACY_INDEX: [&str; 3] = ["4000", "8000", "14000"];

/// [`auto_bitrate_kbps`] 的除数，见该函数里的标定点。
pub(crate) const AUTO_BITRATE_DIVISOR: u64 = 7_680;
/// 自动档下限（kbps）：再低连 720p30 的文字都糊。
pub(crate) const AUTO_BITRATE_MIN_KBPS: u32 = 2_000;
/// 自动档上限（kbps）：60 Mbps 已覆盖 4K60，再高只是给磁盘找麻烦。
pub(crate) const AUTO_BITRATE_MAX_KBPS: u32 = 60_000;

/// 自动码率：`像素数 × 帧率 ÷ 7680`，取整到 500 kbps，再夹进上下限。
///
/// 标定点是 **1920×1080 @30fps → 8 Mbps**（`2073600 × 30 ÷ 7680 = 8100`）。选它的理由：
/// 1080p30 是绝大多数人的默认场景，而 8 Mbps 是"录代码/文字也够清晰"的经验下限。
/// 其余档位由同一公式外推：720p30→3.5、1440p30→14.5、4K30→32.5、4K60→65 Mbps。
///
/// ★ 用**一个公式**而不是查表：查表只能覆盖写死的几种分辨率，「原始」档在 5K /
/// 带鱼屏 / 竖屏上会直接掉出表外 —— 而那正是最需要"别把码率配错"的场景。
pub fn auto_bitrate_kbps(out_w: u32, out_h: u32, fps: u32) -> u32 {
    let px = u64::from(out_w.max(1)) * u64::from(out_h.max(1));
    // ★ 用 `saturating_mul`：`px × fps` 在极端输入（如 u32::MAX² × u32::MAX）会溢出 u64。
    // dev 构建（开溢出检查）会 panic，release 构建（关检查）则静默回绕成垃圾值后落到
    // clamp 的怪异结果。饱和到 u64::MAX 后 `÷ 7680` 仍远超上限，会被 clamp 正确夹回，
    // 两种构建都稳定落在 `AUTO_BITRATE_MAX_KBPS`，而不是崩溃或回绕。
    let raw = px.saturating_mul(u64::from(fps.max(1))) / AUTO_BITRATE_DIVISOR;
    let clamped = raw.clamp(
        u64::from(AUTO_BITRATE_MIN_KBPS),
        u64::from(AUTO_BITRATE_MAX_KBPS),
    );
    (((clamped + 250) / 500) * 500) as u32
}

/// 录屏帧率档。
///
/// ★ 用户口径：给出 15 / 30 / 60 三档。
/// - **15**：体积优先（长时间录制，或只讲操作不追流畅度）。主循环每个 tick 都写帧，
///   成片帧率 = 设定值、时长分毫不差。
/// - **60**：游戏/滚动内容的流畅度，体积约为 30 档的两倍。
pub const RECORD_FPS_LABELS: [&str; 3] = ["15", "30", "60"];
pub const RECORD_FPS_VALUES: [u32; 3] = [15, 30, 60];

/// 录屏分辨率档的显示名（与 [`RECORD_RESOLUTION_LONG_EDGE`] 同序）。
///
/// 记的是**长边上限**而不是"宽×高"：竖屏显示器、超宽屏都能用同一档位表达，
/// 且缩放交给 GPU（VideoProcessorMFT 的输出类型），CPU 零成本。
///
/// ★ 档位顺序 = **清晰度升序**（第一个仍是「原始」）：`原始 / 720p / 1080p / 1440p / 2160p`。
/// `resolution` 存的是下标，老配置（旧顺序 `原始/1080p/720p/...`）里的 `1=1080p`、`2=720p`
/// 由 [`Config::migrate_resolution_order`] 重映射成新下标 `2` / `1`，见该函数注释。
pub const RECORD_RESOLUTION_LABELS: [&str; 5] = ["原始", "720p", "1080p", "1440p", "2160p"];
/// 与 [`RECORD_RESOLUTION_LABELS`] 对应的长边上限（像素）。`0` = 原始分辨率。
pub const RECORD_RESOLUTION_LONG_EDGE: [u32; 5] = [0, 1280, 1920, 2560, 3840];

/// 硬件加速策略显示名。
pub const RECORD_HARDWARE_LABELS: [&str; 2] = ["自动", "关闭"];

/// 麦克风降噪档位显示名（与 [`MIC_DENOISE_VALUES`] 同序）。单一下拉：关闭 / 弱 / 中 / 强。
pub const MIC_DENOISE_LABELS: [&str; 4] = ["关闭", "弱", "中", "强"];
/// 麦克风降噪档位内部值（传给 `audio_capture::parse_mic_denoise`）。
pub const MIC_DENOISE_VALUES: [&str; 4] = ["off", "weak", "medium", "strong"];
/// 降噪出厂档下标：中（`MIC_DENOISE_VALUES[2]`）。
pub const DEFAULT_MIC_DENOISE: usize = 2;

/// GIF 帧率档。
///
/// GIF 的帧延时单位是 10ms，且**浏览器把 <2cs 当 100ms 播**（见 `core::gif_enc`），
/// 所以实用上限就是 50fps；再往上只是涨体积。屏幕动图 10/15/20 三档够用。
pub const GIF_FPS_LABELS: [&str; 3] = ["10", "15", "20"];
pub const GIF_FPS_VALUES: [u32; 3] = [10, 15, 20];

/// GIF 输出尺寸档。
///
/// 标签带「长边」二字是刻意的：这一档管的是**长边上限**（缩放后的最长那条边），
/// 竖屏/超宽屏用同一档表达。只写「960」会让人以为是宽度，选完发现竖屏没变窄会以为坏了。
pub const GIF_SIZE_LABELS: [&str; 3] = ["长边 960", "长边 1280", "长边 1600"];
pub const GIF_SIZE_LONG_EDGE: [u32; 3] = [960, 1280, 1600];
/// GIF 出厂尺寸档：1280（长边）。动图大多贴在聊天/文档里，1280 已很清楚且体积可控。
pub const DEFAULT_GIF_LONG_EDGE: u32 = 1280;

/// GIF 输出长边的**安全上限**（像素）。
///
/// ★ 这一档**不再是用户选项**（用户口径）：选框上线之后，"输出尺寸"变成了
/// 双重控制——用户框多大就多大，再叠一个档位只会自相矛盾（框了 400px 宽的小区域，
/// 三档一个都不生效，纯属摆设）。所以面板上那一行已删，这里只留一个**不暴露的上限**，
/// 用途是挡住"框了整屏 → 体积爆掉"：超过才缩，不超过一律 1:1 输出。
///
/// 上面那两个常量仍保留：旧 `config.json` 里的 `gif.size` 要能被读进来（只是不再生效），
/// 而 `GIF_SIZE_LABELS.len()` 的对账测试也还指着它们。
pub const GIF_MAX_LONG_EDGE: u32 = 1600;

/// 贴图历史环容量档（「最多支持 pin 最近的 N 个内容」）。默认档是 [`DEFAULT_PIN_RING_CAP`]。
pub const PIN_CAP_LABELS: [&str; 4] = ["5", "10", "15", "20"];
pub const PIN_CAP_VALUES: [usize; 4] = [5, 10, 15, 20];
/// 出厂档：用户明确要求 10。
pub const DEFAULT_PIN_RING_CAP: usize = 10;

/// 截图边框档（用户口径）：下拉显示名与配置落盘值一一对应。
/// 运行期匹配走 `BORDER_MODE_VALUES`；`"none"` 之外的串不认档（视为无）。
pub const BORDER_MODE_LABELS: [&str; 3] = ["无", "单层", "双层"];
pub const BORDER_MODE_VALUES: [&str; 3] = ["none", "single", "double"];

pub(crate) fn default_key_sound_script() -> String {
    "KeySound/unified_sound".into()
}
pub(crate) fn default_key_sound_volume() -> u8 {
    // ★ 与点击音效 `default_sound_volume`（100）同值（统一）：两处音量出厂
    // 手感一致，不再一个 80 一个 100。模块侧 `KeySoundModule::new` 直接取
    // `KeySoundSettings::default().volume`，不另抄一份字面量。
    100
}
pub(crate) fn default_key_sound_file() -> String {
    // 出厂即鼠标点击音效目录里的 click3（用户指定）。
    "click3".into()
}

impl Default for KeySoundSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            script: default_key_sound_script(),
            volume: default_key_sound_volume(),
            file: default_key_sound_file(),
            params: HashMap::new(),
        }
    }
}

impl Default for TrailSettings {
    fn default() -> Self {
        Self {
            hover_active: None,
            cursor_mode: 0,
            cursor_outer: 60,
            cursor_arc: 5,
            cursor_color: "#FF000080".into(),
            hover_enabled: false,
            hover_type: "solid".into(),
            hover_params: HashMap::new(),
            hover_image: String::new(),
            // 重置标记：默认 false（serde skip，不落盘）。
            ripple_params_reset: false,
            // 点击声音音量出厂 100（原 50）。
            sound_volume: 100,
            // 所有功能出厂**全关**（一级父卡选框一律未勾选）。
            ripple_enabled: false,
            sound_enabled: false,
            ripple_size: 100,
            ripple_duration: 300,
            ripple_bindings: seeded_ripple_bindings(),
            trail_effect: "pixie_dust".into(),
            trail_enabled: false,
            trail_settings: TrailDetail::default(),
            ripple_left_enabled: false,
            ripple_right_enabled: false,
            sound_bindings: seeded_sound_bindings(),
            sound_left_enabled: false,
            sound_right_enabled: false,
            sound_left_file: "mouseclick1".into(),
            sound_right_file: "mouseclick1".into(),
        }
    }
}

impl Default for KeyDisplaySettings {
    fn default() -> Self {
        Self {
            enabled: false,
            placement: "bottom_right".into(),
            top_offset: 0,
            bottom_offset: 5,
            left_offset: 0,
            right_offset: 0,
            popup_width: 15,
            opacity: 1.0,
            fade_delay: 10,
            font_size: 16,
            font_color: [255, 255, 0, 255],
            fun_color: [255, 0, 0, 255],
            symbol_color: [255, 255, 255, 255],
            bg_color: [0, 0, 0, 0x40], // #00000040（[R,G,B,A]）
            merge_interval: 1.0,
            display_mode: "all".into(),
        }
    }
}

impl Default for DrawingSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            hotkeys: DrawingHotkeys::default(),
            pens: vec![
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
            ],
        }
    }
}

impl Default for ScreenshotSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            hotkey: default_hk_screenshot(),
            hotkey_pin: default_hk_screenshot_pin(),
            hotkey_pin_clipboard: default_hk_pin_clipboard(),
            hotkey_scroll: default_hk_scroll(),
            hotkey_scroll_wide: default_hk_scroll_wide(),
            pin_ring_cap: default_pin_ring_cap(),
            border_mode: default_shot_border_mode(),
            border_color: default_shot_border_color(),
            border_color_outer: default_shot_border_color_outer(),
        }
    }
}

impl Default for RecordSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            hotkey: default_hk_record(),
            region_hotkey: default_hk_record_region(),
            trim_hotkey: default_hk_record_trim(),
            fps: default_fps(),
            resolution: 0,
            hardware: 0,
            // 出厂码率档 = 自动（见 `DEFAULT_BITRATE` 的理由）。
            bitrate: default_bitrate(),
            show_cursor: true,
            notify: true,
            // ★ 两路音频出厂各走「跟随系统默认」（开关开 + 设备名空），
            // 出厂不再是「关闭」——详见 `RecordSettings::record_mic` 的理由。
            record_mic: true,
            record_speaker: true,
            mic_denoise: default_mic_denoise(),
            mic_device: String::new(),
            speaker_device: String::new(),
            // 纯录音：无独立开关字段，热键空串 = 停用（出厂留空即"关"）；且不受
            // record.enabled 管辖（实测拍板，见 AudioRecordSettings 注释）。
            audio: AudioRecordSettings::default(),
        }
    }
}

/// GIF 动图录制（屏幕页顶层卡之二；原「录制」页，重排）。
///
/// ★ 与录屏**共用一套采集**（`platform::recorder::Session`），只是换个 sink：录屏进
/// H264 编码器，GIF 进调色板量化 + LZW。所以"帧率 / 分辨率 / 录制鼠标"三项在两张卡里
/// 语义完全一致，只是量程不同（GIF 帧率上限低、尺寸档更小）。
///
/// ★ **GIF 快捷键本身也是一键开关**（与录屏一并统一）：按一下开始、再按一下停止。
/// 原来那把"两卡共用的停止快捷键"已删除，理由见 [`RecordSettings`] 的文档注释。
///
/// ★ **选框**：录制区域改由快捷键后的选框决定，**不是配置项**——所以本结构体
/// 里没有 `region` 字段（`size` 因此退役，见下）。选框矩形在交互期存于 `Runtime::gif_sel`，
/// 录制时作为 `RecOptions::crop` 传给采集层（见 `platform::recorder`）。
///
/// ★ **裁剪**：裁剪窗既能裁"刚录的那一段"，也能作为**独立编辑器**打开
/// （`trim_hotkey`）去裁磁盘上任意一个 GIF；保存走「另存为」，原片只读。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct GifSettings {
    /// 功能开关（面板「GIF录制」卡标题栏的选框）。关 = GIF / 裁剪两把快捷键都不响应。
    /// 出厂未勾选（所有功能默认全关）。
    #[serde(default)]
    pub enabled: bool,
    /// GIF 录制快捷键（**开始 / 停止**一键开关）。空串 = 停用。
    #[serde(default = "default_hk_gif")]
    pub hotkey: String,
    /// 裁剪窗快捷键：**独立打开裁剪器**（不依赖刚录过什么）。空串 = 停用。
    ///
    /// ★ 与录制快捷键分开是刻意的：录制快捷键是"按下就开始框选录制"，而裁剪是编辑动作 ——
    /// 把编辑入口挂在录制键上，用户在不录的时候就没法裁磁盘上已有的 GIF 了。
    /// 与 `hotkey` 同时按下也只是各自触发各自的动作（两者语义不重叠）。
    #[serde(default = "default_hk_gif_trim")]
    pub trim_hotkey: String,
    /// 帧率。档位见 [`GIF_FPS_LABELS`]，出厂 15。
    #[serde(default = "default_gif_fps")]
    pub fps: u32,
    /// 输出尺寸档下标，指向 [`GIF_SIZE_LONG_EDGE`]，出厂 1（1280）。
    ///
    /// ★ **不再生效**：选框上线后输出尺寸由选框决定，面板上那一行已删。
    /// 保留字段只为让旧 `config.json` 读得进来（写了也不报错），实际生效的上限是
    /// [`GIF_MAX_LONG_EDGE`]。
    #[serde(default = "default_gif_size")]
    pub size: u32,
    /// 是否把鼠标光标画进画面（与录屏同一个开关语义、各存各的值）。
    #[serde(default = "default_true")]
    pub show_cursor: bool,
    /// 是否无限循环播放。
    ///
    /// ★ **不再生效**：循环恒定开启（写 GIF 时 `loop_forever` 直接传
    /// `true`，见 `platform::recorder`）。保留字段只为旧配置兼容。
    #[serde(default = "default_true")]
    pub loop_forever: bool,
    /// ★ GIF 边框线档位（用户口径，**GIF 独立配置**）：`"none"`（无，出厂）/
    /// `"single"`（单层 1px）/ `"double"`（双层 1px+1px），档位表与截图共用
    /// （`BORDER_MODE_VALUES`），但**值各存各的**——模块自治：GIF 卡在面板里有自己的
    /// 「边框线」行，不跟「截图与贴图」卡联动的。
    #[serde(default = "default_shot_border_mode")]
    pub border_mode: String,
    /// GIF 边框**第一层**（紧贴画面）颜色，出厂纯黑 `"#000000"`。毒串运行期兜底出厂色，
    /// 与截图边框同一条纪律（见 [`ScreenshotSettings::border_color`]——注意配置里是
    /// **两份独立字段**，只共用档位表与解析函数，不共用值）。
    #[serde(default = "default_shot_border_color")]
    pub border_color: String,
    /// GIF 边框**第二层**（外围）颜色，出厂纯白 `"#FFFFFF"`。`border_mode = "double"`
    /// 时使用。
    #[serde(default = "default_shot_border_color_outer")]
    pub border_color_outer: String,
}

pub(crate) fn default_gif_fps() -> u32 {
    15
}
pub(crate) fn default_gif_size() -> u32 {
    // 指向 DEFAULT_GIF_LONG_EDGE = 1280 那一档的下标。
    GIF_SIZE_LONG_EDGE
        .iter()
        .position(|&v| v == DEFAULT_GIF_LONG_EDGE)
        .unwrap_or(1) as u32
}

impl Default for GifSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            hotkey: default_hk_gif(),
            trim_hotkey: default_hk_gif_trim(),
            fps: default_gif_fps(),
            size: default_gif_size(),
            show_cursor: true,
            loop_forever: true,
            border_mode: default_shot_border_mode(),
            border_color: default_shot_border_color(),
            border_color_outer: default_shot_border_color_outer(),
        }
    }
}

impl Default for VirtualKeyboardSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            layout: default_vk_layout(),
            style: default_vk_style(),
            placement: default_placement(),
            top_offset: 0.0,
            bottom_offset: default_vk_bottom_offset(),
            left_offset: 0.0,
            right_offset: default_vk_right_offset(),
            legacy_margin_px: 0,
            key_size: default_vk_key_size(),
            gap: default_vk_gap(),
            opacity: default_opacity(),
            highlight: default_vk_highlight(),
            press_sink: default_vk_press_sink(),
            border_width: default_vk_border_width(),
            font_size: default_vk_font_size(),
            key_color: default_vk_key_color(),
            press_color: default_vk_press_color(),
            border_color: default_vk_border_color(),
            text_color: default_font_color(),
            corner_radius: default_vk_corner_radius(),
            // 与字段上的 `#[serde(default = "default_true")]` 必须一致：两处都是"出厂值"。
            click_through: true,
            // 与字段上的 `#[serde(default)]` 一致：出厂关闭，现行行为零变化。
            reject_external_inject: false,
            scale: 1.0,
            hue_shift: 0.0,
            view_rot_x: 0.0,
            view_rot_y: 0.0,
            view_rot_z: 0.0,
            params: BTreeMap::new(),
            style_overrides: BTreeMap::new(),
        }
    }
}

impl Default for UiSettings {
    fn default() -> Self {
        Self {
            font_size: 16,
            // 空 = 全部卡片按 `default_card_expanded`（出厂一律收起）。
            // 不在这里播种 20 个默认值：那样只会让配置文件变脏。
            expanded: BTreeMap::new(),
            // 面板页码从「鼠标」起、位置未记录（首次打开居中）。
            panel_page: 0,
            panel_page_id: None,
            panel_pos: None,
            // 尺寸同理：未记录 ⇒ 打开走出厂 616×450（`ui::panel::WIDTH/HEIGHT`）。
            panel_size: None,
        }
    }
}
