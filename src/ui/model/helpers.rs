use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use serde_json::json;
use serde_json::Value;
use windui::geometry::Color;

use crate::core::color::Argb;
use crate::core::config::ParamValue;

// 兄弟子模块同属本模块命名空间，glob 互引（未用不告警）。
use super::*;

// ─── 下拉选项表（显示名 ↔ 配置字符串）───

/// 显示内容模式。
pub const DISPLAY_MODES: &[&str] = &["all", "no_mouse", "shortcuts_fun", "shortcuts"];
pub const DISPLAY_MODES_LABELS: &[&str] = &["全部", "排除鼠标", "组合键 + 功能键", "组合键"];

/// 弹窗位置。
pub const PLACEMENTS: &[&str] = &["top_left", "top_right", "bottom_left", "bottom_right"];
pub const PLACEMENTS_LABELS: &[&str] = &["左上", "右上", "左下", "右下"];

/// 笔迹线型。
pub const PEN_STYLES: &[&str] = &["solid", "dashed", "dotted", "dash_dot"];
pub const PEN_STYLES_LABELS: &[&str] = &["实线", "虚线", "点线", "点划线"];

// ─── 数值映射助手（slider 恒为 0..=1，配置里是真实量纲）───

#[inline]
pub(crate) fn s2v(s: f32, min: f32, max: f32) -> f32 {
    min + s * (max - min)
}

#[inline]
pub(crate) fn v2s(v: f32, min: f32, max: f32) -> f32 {
    if (max - min).abs() < f32::EPSILON {
        0.0
    } else {
        ((v - min) / (max - min)).clamp(0.0, 1.0)
    }
}

/// 显示小数位：由脚本 schema 的 `step` 推出。
///
/// 步长 0.2（秒类参数）→ 1 位：读数显示「1.2」「3.0」，不显示无意义的第二位。
/// 步长 ≥1 → 0 位；步长 0.01（不透明度）→ 2 位，与既有观感一致。
pub(crate) fn decimals_for_step(step: f32) -> u8 {
    if !step.is_finite() || step <= 0.0 {
        return 2;
    }
    if step >= 1.0 {
        0
    } else if step >= 0.1 {
        1
    } else if step >= 0.01 {
        2
    } else {
        3
    }
}

/// 把真实值吸附到「min + n×step」的网格上，并按显示位数抹掉浮点尾数。
///
/// ★ 为什么必须有这一步：windui 的滑块内部恒存 0..=1 的**连续**比例，脚本 schema 里
/// 的 `step` 此前只被解析、**没有任何消费者**——拖出来的值可以是 1.37 秒这种
/// 「既读不准也存不整」的数。秒类参数要求 0.2 秒一档，就得在这里收口。
///
/// 吸附后 `apply_to` 会把比例回写滑块（`sig.set`），让**读数与落盘值同源**——
/// 否则会出现"面板显示 1.37、实际按 1.4 生效"的错位。
pub(crate) fn quantize(v: f32, min: f32, max: f32, step: f32, decimals: u8) -> f32 {
    let span = max - min;
    let mut out = if step.is_finite() && step > 0.0 && span.abs() > f32::EPSILON {
        let n = ((v - min) / step).round();
        (min + n * step).clamp(min, max)
    } else {
        v.clamp(min, max)
    };
    let p = 10f32.powi(decimals as i32);
    out = (out * p).round() / p;
    out.clamp(min, max)
}

/// 把一个参数单元的当前值 diff 进它自己的参数表，返回"有没有改动"。
///
/// ★★ 语义：**配置与面板对账**——配置现值 ≠ 面板现值就写成面板值。唯一的例外是
/// 「配置里还没有这个键 && 用户没动过控件」：这时不落盘（脚本侧有同值默认），
/// 保住"打开面板什么都不动 ≠ 写配置"的既有承诺（`model_no_spurious_change` 钉着）。
///
/// ★★ **绝不能"回到 `initial()` 就把键摘掉"**（第二版修复踩的坑）：
/// `initial()` 可能来自**配置现值**而不是脚本 schema 默认。两者不等时摘键 =
/// 让脚本悄悄跳回默认值。实录：用户先取消细分刻度（config=false），再勾选（config
/// 变 true），再取消 → new==initial(false) → 摘键 → 脚本默认 **true** 接管
/// → 细分刻度继续画 → 用户看到的就是"取消勾选没反应"。写回初值本身才是对的。
/// `key` 是这条参数在**该张表**里的键：拖尾特效是 `{特效id}.{key}`（与其它特效共用一张
/// 表，必须带前缀），悬浮标 / Lua 扩展是各类型一张独立表，直接用 `cell.key()`。
pub(crate) fn apply_param_value(
    stored: &mut HashMap<String, Value>,
    cell: &EffectParamCell,
    new_val: Value,
    key: &str,
) -> bool {
    if stored.get(key) == Some(&new_val) {
        return false; // 配置已经是这个值，一个字节都不用动
    }
    if new_val == *cell.initial() && stored.get(key).is_none() {
        return false; // 配置无键且没动过（初值即脚本默认）：保持不落盘
    }
    stored.insert(key.to_string(), new_val);
    true
}

/// f32 → 按显示位数取整后的 `Value`（落盘用）。
///
/// ★ 不做这一步，1.4 会落成 `1.399999976158142`（f32 尾数放大到 f64）：配置难读不说，
/// 下次"变没变"的比对也拿它跟 1.4 比，平白多一次伪落盘。
pub(crate) fn json_decimal(v: f32, decimals: u8) -> Value {
    let p = 10f64.powi(decimals as i32);
    json!(((v as f64) * p).round() / p)
}

/// Float / Int 参数单元的落盘值：**滑条 + 输入框双入口三方对账**——输入框是脚本参数的
/// 第二入口，见 [`card::slider_row`] 与 `build_param_cell`。
///
/// 基准 = 配置现值 `stored[key]`，没有键时回退 `cell.initial()`（两者都正是信号
/// 初始化的来源）。谁与基准偏离谁赢：
/// · 滑条刚拖（滑条值 ≠ 基准）：值跟滑条（吸附 `step` 网格），文本回写成新值；
/// · 文本编辑成合法数字且 ≠ 滑条刻度（此时滑条值必 = 基准 ⇒ 滑条没动）：
/// 值跟文本（同样吸附），滑条信号跳过去，文本**不回写**——"03" 这类前导零
/// 中间态原样保留，不打断输入；
/// · 文本空串 / 非数字 / 溢出：打字中间态，忽略——值跟滑条，也**不**把文本
/// 回写成旧值（清空重输不被同步进程打架）。
///
/// 返回吸附后的 f32，调用方按类型落盘（Int 取整 `json!`、Float 走
/// [`json_decimal`]）。吸附幂等：下一帧值已在网格上，不再回写，不与拖拽打架。
/// `key` 用**落盘键**（拖尾是 `{特效id}.{key}` 前缀键，其余直接 `cell.key()`），
/// 与调用方随后 `apply_param_value` 用的是同一个键。
// 9 参豁免：参数两两成对（信号对 sig+text / 量程对 min+max / 网格对 step+decimals）
// 且量程对必须与调用方初始化信号的那一对常量**字面同源**——拆成结构体反而把
// "这两对必须一起抄"的约束藏起来，代价大于函数签名长度。
#[allow(clippy::too_many_arguments)]
pub(crate) fn float_param_sync(
    stored: &HashMap<String, Value>,
    key: &str,
    cell: &EffectParamCell,
    sig: &Signal<f32>,
    text: &Signal<String>,
    min: f32,
    max: f32,
    step: f32,
    decimals: u8,
) -> f32 {
    let referee = stored
        .get(key)
        .cloned()
        .unwrap_or_else(|| cell.initial().clone());
    let ref_f = referee.as_f64().map(|f| f as f32);
    let raw = s2v(sig.get(), min, max);
    let sv = quantize(raw, min, max, step, decimals);
    let tv = text
        .get()
        .trim()
        .parse::<f64>()
        .ok()
        .map(|t| quantize(t as f32, min, max, step, decimals));
    let close = |a: f32, b: f32| (a - b).abs() <= 1e-4;
    let text_caused = match (tv, ref_f) {
        (Some(t), Some(r)) => !close(t, sv) && close(sv, r),
        _ => false,
    };
    let slider_caused = matches!(ref_f, Some(r) if !close(sv, r));
    // text_caused ⟹ tv 必为 Some（见上方判据），match 写法守住生产禁 unwrap 红线。
    let q = match tv {
        Some(t) if text_caused => t,
        _ => sv,
    };
    // 滑条读数与生效值**同源**（旧 `float_cell_value` 的既有承诺）：滑条原始位置
    // 不在 q 上——拖到两档之间要吸附，文本赢要跳过去——就回写滑条。幂等：回写后
    // 下一帧 raw == q，不再写。
    if !close(raw, q) {
        sig.set(v2s(q, min, max));
    }
    // 文本回写**仅在滑条真动了**（sv ≠ 基准）时发生：空串/前导零等打字中间态
    // 不被回写打架（清空重输是合法操作路径）。
    if slider_caused {
        let want = format!("{:.*}", decimals as usize, q);
        if text.get().trim() != want {
            text.set(want);
        }
    }
    q
}

/// 面板**固定参数**滑条的三方对账（全软件滑条统一三件套时引入，
/// 与 [`float_param_sync`] 同一套判据——唯一差别是基准直接给配置现值 `cur`，
/// 不走 `stored[key]` 参数表）。
///
/// 消费者是 [`PanelModel::apply_to`] 里每根「滑条 + 数值输入框」：滑条信号 `sig`
/// 装比例、镜像文本 `text` 装输入框原样字符串。谁与基准（配置现值）偏离谁赢：
/// · 滑条刚拖（滑条读数 ≠ 基准）：值跟滑条（吸附 `step`），文本回写成新值；
/// · 文本编辑成合法数字且 ≠ 滑条刻度（此时滑条值必 = 基准 ⇒ 滑条没动）：
/// 值跟文本（同样吸附），滑条信号跳过去，文本**不回写**（前导零等打字
/// 中间态原样保留，不打断输入）；
/// · 文本空串 / 非数字 / 溢出：打字中间态，忽略——值跟滑条，也**不**回写文本。
///
/// 返回吸附后的 f32，调用方按字段类型落盘（整数取整、浮点按各自精度 diff）。
/// 幂等：对账后滑条与文本都与返回值一致，下一帧不再产生任何写入——
/// `model_no_spurious_change` 钉着这条。
pub(crate) fn slider_pair_sync(
    sig: &Signal<f32>,
    text: &Signal<String>,
    cur: f32,
    min: f32,
    max: f32,
    step: f32,
    decimals: u8,
) -> f32 {
    let close = |a: f32, b: f32| (a - b).abs() <= 1e-4;
    let raw = s2v(sig.get(), min, max);
    let sv = quantize(raw, min, max, step, decimals);
    let tv = text
        .get()
        .trim()
        .parse::<f64>()
        .ok()
        .map(|t| quantize(t as f32, min, max, step, decimals));
    let text_caused = match tv {
        Some(t) => !close(t, sv) && close(sv, cur),
        None => false,
    };
    let slider_caused = !close(sv, cur);
    // text_caused ⟹ tv 必为 Some（见上方判据），match 写法守住生产禁 unwrap 红线。
    let q = match tv {
        Some(t) if text_caused => t,
        _ => sv,
    };
    // 滑条原始位置不在 q 上（两档之间 / 文本赢）就回写，让读数与生效值同源。
    if !close(raw, q) {
        sig.set(v2s(q, min, max));
    }
    // 文本回写**仅在滑条真动了**时发生：打字中间态不被回写打架（清空重输合法）。
    if slider_caused {
        let want = format!("{:.*}", decimals as usize, q);
        if text.get().trim() != want {
            text.set(want);
        }
    }
    q
}

// ─── 颜色助手 ───

pub(crate) fn hex_to_color(s: &str) -> Color {
    Argb::parse_hex(s)
        .map(|c| Color::rgba(c.r(), c.g(), c.b(), c.a()))
        .unwrap_or_else(|| Color::rgba(0, 0, 0, 255))
}

/// 两个颜色字符串是否表示同一颜色（忽略大小写与 `#RRGGBB`/`#RRGGBBAA` 写法差异）。
pub(crate) fn same_color(a: &str, b: &str) -> bool {
    match (Argb::parse_hex(a), Argb::parse_hex(b)) {
        (Some(x), Some(y)) => x == y,
        _ => a == b,
    }
}

/// 把颜色格式化成与 `existing` 相同的位数：6 位（`#RRGGBB`）或 8 位（`#RRGGBBAA`）。
///
/// ★★ 8 位是 **R,G,B,A**（alpha 在末尾），与 windui `Color::to_hex_string`、
/// `config.json`、Lua 脚本同口径。早年这里是 `#AARRGGBB`，与取色器显示对不上，
/// 于是"打开面板什么都不动"也会被判成改过（统一）。
///
/// 沿用原串位数可避免把配置里的 `#FFFF00` 无谓改写成 `#FFFF00FF`（颜色等价但
/// 字符串不同 → 每帧误报"改了"，反复落盘）。
pub(crate) fn fmt_like(existing: &str, c: Color) -> String {
    if existing.trim_start_matches('#').len() == 6 {
        format!("#{:02X}{:02X}{:02X}", c.r, c.g, c.b)
    } else {
        format!("#{:02X}{:02X}{:02X}{:02X}", c.r, c.g, c.b, c.a)
    }
}

/// 特效参数里的颜色**恒为 6 位 `#RRGGBB`**：不带透明度。
///
/// 透明度由外面那条「不透明度」参数统一管，彩虹与单色共用同一份——彩虹模式根本拿不到
/// 「固定色」的 alpha，两套透明度并存只会互相打架。相应地取色器也关掉了透明度条
/// （见 `pages::trail::build_param_cell`）。老配置里若存着 8 位 `#RRGGBBAA`，一律截断成
/// 6 位：颜色照旧，alpha 由参数接管。
pub(crate) fn fmt_rgb6(c: Color) -> String {
    format!("#{:02X}{:02X}{:02X}", c.r, c.g, c.b)
}

/// 颜色 → 字符串：位数由脚本声明的 `alpha` 决定（见 [`crate::scripting::ParamDef::alpha`]）。
///
/// ★ 与 `hex_to_color` 必须严格互逆，否则"打开面板什么都不动"也会被判成改过：
/// 8 位分支写的是 `#RRGGBBAA`（与 `Argb::parse_hex`、windui 取色器同口径）。
pub(crate) fn fmt_color(c: Color, alpha: bool) -> String {
    if alpha {
        color_hex(c)
    } else {
        fmt_rgb6(c)
    }
}

pub(crate) fn array_to_color(a: [u8; 4]) -> Color {
    Color::rgba(a[0], a[1], a[2], a[3])
}

pub(crate) fn color_to_array(c: Color) -> [u8; 4] {
    [c.r, c.g, c.b, c.a]
}

/// `Color` → `"#RRGGBB"`（不透明）/ `"#RRGGBBAA"`（半透明）。
///
/// ★★ 与 windui `Color::to_hex_string` **逐字节同款**：alpha 在末尾，且 alpha 满
/// 值时写成 6 位。取色器显示什么、配置里就存什么——这是"打开面板不算改动"的前提。
/// 与 [`hex_to_color`] 严格互逆（都走 `Argb::parse_hex`）。
pub(crate) fn color_hex(c: Color) -> String {
    if c.a == 255 {
        format!("#{:02X}{:02X}{:02X}", c.r, c.g, c.b)
    } else {
        format!("#{:02X}{:02X}{:02X}{:02X}", c.r, c.g, c.b, c.a)
    }
}

/// 虚拟键盘控件信号的初值（用户改过的 → 面板全局配置 → 方案 → 出厂）。
pub(crate) fn control_signal(
    vc: &crate::modules::virtual_keyboard::vk_config::VkConfig,
    d: &ControlDef,
) -> VkControlSignal {
    let v = vc.value_of(d);
    match &d.kind {
        ControlKind::Color => VkControlSignal::Color(signal(param_to_color(&v, &d.default))),
        ControlKind::Bool => VkControlSignal::Bool(signal(v.as_bool().unwrap_or(false))),
        // ★ 皮肤图下拉：选项在控件生成期固定（同名文件夹扫描）；信号装下标，
        // 落盘时按下标取回文件名（0 号 =「无」标签，落盘写空串）。
        ControlKind::Choice { options } => {
            // ★ 当前值不在扫描出的选项里也要留住（用户实测）：
            // 用户手放的皮肤图 / 换名后的文件未必在下拉扫描结果里，直接落 0 会让
            // apply_to 首帧把现值改成「无」，面板打开期间每帧 bump config_version。
            let name = v.as_str().unwrap_or("");
            let mut choices = options.clone();
            let idx = if name.is_empty() {
                0
            } else {
                match choices.iter().position(|o| o == name) {
                    Some(i) => i,
                    None => {
                        choices.push(name.to_string());
                        choices.len() - 1
                    }
                }
            };
            VkControlSignal::Choice(signal(idx), choices)
        }
        // ★ 滑块里装的是 0..=1 的比例（`ControlKind::to_slider`），不是像素/秒。
        // 这里漏算一次的症状是：初值看起来对（滑到最右），一拖就变成 0.xx 存进配置。
        ControlKind::Range { min, decimals, .. } => {
            let real = v.as_f32().unwrap_or(*min);
            // 镜像文本与滑块同一初值（同一格式，apply_to 的回写判据才认得
            // "这就是没动过"的样子）。
            VkControlSignal::Range(
                signal(d.kind.to_slider(real)),
                signal(format!("{:.*}", *decimals as usize, real)),
            )
        }
    }
}

pub(crate) fn param_to_color(v: &ParamValue, fallback: &ParamValue) -> Color {
    let a = v
        .as_argb()
        .or_else(|| fallback.as_argb())
        .unwrap_or(Argb::new(255, 0, 0, 0));
    Color::rgba(a.r(), a.g(), a.b(), a.a())
}

/// "这个值算不算改过" —— 与方案默认值比较。
///
/// ★ 两种值都不能直接 `==`：
/// · 浮点：滑块回读带末位噪声，不该被当成"用户动过"；
/// · 颜色：面板回写的是取色器原样串（半透明 8 位 `#RRGGBBAA`），方案里常写
/// `#RRGGBB`（6 位）——比字符串会把"没动过"误判成"改过"，于是首帧就把默认值
/// 写进配置（`model_no_spurious_change` 这类测试会立刻红）。
pub(crate) fn param_eq(a: &ParamValue, b: &ParamValue) -> bool {
    match (a, b) {
        (ParamValue::Float(x), ParamValue::Float(y)) => (x - y).abs() < 1e-3,
        (ParamValue::Color(x), ParamValue::Color(y)) => {
            match (Argb::parse_hex(x), Argb::parse_hex(y)) {
                (Some(x), Some(y)) => x == y,
                _ => x == y,
            }
        }
        _ => a == b,
    }
}

pub(crate) fn idx_of(list: &[&str], s: &str) -> usize {
    list.iter().position(|x| *x == s).unwrap_or(0)
}

pub(crate) fn pick(list: &[&str], idx: usize) -> String {
    list.get(idx.min(list.len().saturating_sub(1)))
        .copied()
        .unwrap_or_default()
        .to_string()
}

/// 方案 id → 下拉下标（找不到 = 0，即出厂第一套）。
///
/// 用户把方案目录删了、或换了一台机器时，配置里存的 id 可能已经不存在了——
/// 这时的行为是"回落第一套方案"，而不是留一个空的下拉。
pub(crate) fn idx_of_schemes(list: &[SchemeEntry], id: &str) -> usize {
    list.iter().position(|e| e.id == id).unwrap_or(0)
}

/// 下拉下标 → 方案 id。列表为空（连出厂内嵌都没有，理论上不可能）时回落出厂 104。
pub(crate) fn pick_scheme(list: &[SchemeEntry], idx: usize) -> String {
    list.get(idx)
        .map(|e| e.id.clone())
        .unwrap_or_else(|| "ansi_104".to_string())
}

/// 一个特效参数的动态 UI 单元。页面用 `Element::host_signal` 把这些单元渲染成对应控件，
/// `apply_to` 再把控件值写回配置。每个单元都记得自己的参数 key 与取值所需的范围/候选项，
/// 这样选中特效变化时旧单元被整批回收、新单元按新 schema 重建，互不串味。
#[derive(Clone)]
pub enum EffectParamCell {
    Float {
        key: String,
        label: String,
        sig: Signal<f32>,
        /// 输入框镜像文本：滑条之外的第二入口，补"滑条点不精确"的
        /// 精度短板。与 `sig` 绑同一份参数值，写回侧在 [`float_param_sync`] 对账。
        text: Signal<String>,
        min: f32,
        max: f32,
        /// 吸附步长（脚本 schema 的 `step`）。秒类参数用 0.2 这种小数网格。
        step: f32,
        /// 显示小数位（由 `step` 推出，见 [`decimals_for_step`]）。
        decimals: u8,
        init: Value,
    },
    Int {
        key: String,
        label: String,
        sig: Signal<f32>,
        /// 输入框镜像文本：同 [`EffectParamCell::Float`] 的 `text`。
        text: Signal<String>,
        min: f32,
        max: f32,
        init: Value,
    },
    Bool {
        key: String,
        label: String,
        sig: Signal<bool>,
        init: Value,
    },
    /// 下拉。`choices` 是**落盘与喂给脚本**的值，`labels` 是界面显示名（空则用 `choices`）。
    Choice {
        key: String,
        label: String,
        sig: Signal<usize>,
        choices: Vec<String>,
        labels: Vec<String>,
        init: Value,
    },
    /// ★ 音效下拉（击键音效「分类音效」用）：与 `Choice` 同控件，但 `choices`
    /// 不是脚本写死的，而由宿主按「音效目录」扫描得出（见 `sfx::sound_choices`）。
    Sound {
        key: String,
        label: String,
        sig: Signal<usize>,
        choices: Vec<String>,
        labels: Vec<String>,
        init: Value,
    },
    /// ★ 文件夹（击键音效「音效目录」行）：值 = 目录绝对路径，空串 = 出厂目录。
    /// 改了它，同一脚本里的 `Sound` 单元整批重建（下拉内容换一批）。
    Folder {
        key: String,
        label: String,
        sig: Signal<String>,
        init: Value,
    },
    /// ★ 颜色。`alpha` = 脚本有没有声明 `alpha = true`（取色器带透明度条）。
    /// 决定落盘位数：true → 8 位 `#RRGGBBAA`，false → 6 位 `#RRGGBB`。
    Color {
        key: String,
        label: String,
        sig: Signal<Color>,
        alpha: bool,
        init: Value,
    },
    /// 图片文件接口（悬浮标复用同一套脚本执行机制，支持用户导入自定义图片）。
    /// png 悬浮标已接入：路径框写图片路径，加载/绘制走 `trail::hover_dot` 的图片通路。
    Image {
        key: String,
        label: String,
        sig: Signal<String>,
        init: Value,
    },
    /// ★ 自由文本（Lua 扩展脚本的参数：api_key / 模型名 / 目录等）。值 = 输入原样字符串。
    Str {
        key: String,
        label: String,
        sig: Signal<String>,
        init: Value,
    },
    /// ★ 音频文件浏览（二次改版）：值 = 路径（程序目录内记便携相对
    /// 路径，外部文件记绝对路径——浏览即引用，不复制、无中转目录）。
    File {
        key: String,
        label: String,
        sig: Signal<String>,
        init: Value,
    },
    /// ★ 快捷键捕获框：与屏幕标注快捷键同一套
    /// 视觉与交互（`card::hotkey_row` / `hotkey_row_script`）。捕获态走
    /// [`PanelModel::script_hotkey_cap`]（不占用固定字段的 `hotkey_capture`——
    /// 那套的回写目标信号是编译期固定的，脚本参数的 sig 是运行期动态的）。
    Hotkey {
        key: String,
        label: String,
        sig: Signal<String>,
        init: Value,
    },
}

impl EffectParamCell {
    /// 参数键（写入配置时的 `{特效id}.{key}` 里的 key）。
    pub fn key(&self) -> &str {
        match self {
            EffectParamCell::Float { key, .. }
            | EffectParamCell::Int { key, .. }
            | EffectParamCell::Bool { key, .. }
            | EffectParamCell::Choice { key, .. }
            | EffectParamCell::Sound { key, .. }
            | EffectParamCell::Folder { key, .. }
            | EffectParamCell::Color { key, .. }
            | EffectParamCell::Image { key, .. }
            | EffectParamCell::Str { key, .. }
            | EffectParamCell::File { key, .. }
            | EffectParamCell::Hotkey { key, .. } => key,
        }
    }

    /// 初始有效值（配置现值优先、schema 默认兜底）。
    ///
    /// ★ `apply_to` 用它判"控件没动过就别写配置"——不能用纯 schema 默认值比：
    /// 旧配置字段（如 spawn_interval_ms=100）与新 schema 默认（20）不同时，
    /// 按 schema 默认比会每帧误报改动、反复落盘。
    pub fn initial(&self) -> &Value {
        match self {
            EffectParamCell::Float { init, .. }
            | EffectParamCell::Int { init, .. }
            | EffectParamCell::Bool { init, .. }
            | EffectParamCell::Choice { init, .. }
            | EffectParamCell::Sound { init, .. }
            | EffectParamCell::Folder { init, .. }
            | EffectParamCell::Color { init, .. }
            | EffectParamCell::Image { init, .. }
            | EffectParamCell::Str { init, .. }
            | EffectParamCell::File { init, .. }
            | EffectParamCell::Hotkey { init, .. } => init,
        }
    }
}

/// 把脚本 `schema()` 里的单条参数声明，连同它在当前配置里的取值，打包成一个 UI 单元。
///
/// `pm` 是已按特效 id 过滤好的「该特效自己的参数表」（命名空间前缀已剥掉），单元据此初始化
/// 初值：优先用配置里的值，否则回退脚本声明的默认值。
/// 见 [`cell_from_param_in`]（`sounds` 为空：拖尾/悬浮标脚本不发音效参数）。
pub(crate) fn cell_from_param(p: &ParamDef, pm: &HashMap<String, Value>) -> EffectParamCell {
    cell_from_param_in(p, pm, &[])
}

/// `sounds` = 音效下拉的候选项（宿主按「音效目录」扫描；见 `sfx::sound_choices`）。
pub(crate) fn cell_from_param_in(
    p: &ParamDef,
    pm: &HashMap<String, Value>,
    sounds: &[(String, String)],
) -> EffectParamCell {
    let key = p.key.clone();
    let label = p.label.clone();
    let raw = pm.get(&key);
    match p.ptype {
        crate::scripting::ParamType::Bool => {
            let b = raw
                .and_then(|v| v.as_bool())
                .unwrap_or_else(|| p.default.as_bool().unwrap_or(false));
            EffectParamCell::Bool {
                key,
                label,
                sig: signal(b),
                init: json!(b),
            }
        }
        crate::scripting::ParamType::Choice => {
            let s = raw
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
                .or_else(|| p.default.as_str().map(|s| s.to_string()))
                .unwrap_or_else(|| p.choices.first().cloned().unwrap_or_default());
            let idx = p.choices.iter().position(|c| c == &s).unwrap_or(0);
            EffectParamCell::Choice {
                key,
                label,
                sig: signal(idx),
                choices: p.choices.clone(),
                labels: p.choice_labels.clone(),
                init: json!(s),
            }
        }
        // ★ 音效下拉：候选项由宿主按「音效目录」扫出来（脚本写不出目录列表）。
        // 值可能是短名（素材目录里的音）或绝对路径（外部音效包），两者都是字符串。
        crate::scripting::ParamType::Sound => {
            let s = raw
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
                .or_else(|| p.default.as_str().map(|s| s.to_string()))
                .unwrap_or_default();
            let choices: Vec<String> = sounds.iter().map(|(v, _)| v.clone()).collect();
            let labels: Vec<String> = sounds.iter().map(|(_, l)| l.clone()).collect();
            let idx = choices.iter().position(|c| c == &s).unwrap_or(0);
            // ★ 音源候选来自外部目录（宿主扫出来的），可能不含用户存的值（目录换了）
            // 或用户压根没配过（s 为空）。此时 sig 落回 0，渲染值会是 `choices[0]`
            // ——`init` 必须取**同一个渲染值**，否则"开面板未改动 → 落盘时误判成
            // changed"，从而把第一个候选当用户选择写进配置。
            let effective = choices.get(idx).cloned().unwrap_or_else(|| s.clone());
            EffectParamCell::Sound {
                key,
                label,
                sig: signal(idx),
                choices,
                labels,
                init: json!(effective),
            }
        }
        // ★ 音效目录：值就是目录路径字符串（空串 = 出厂目录）。
        crate::scripting::ParamType::Folder => {
            let s = raw
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
                .or_else(|| p.default.as_str().map(|s| s.to_string()))
                .unwrap_or_default();
            EffectParamCell::Folder {
                key,
                label,
                sig: signal(s.clone()),
                init: json!(s),
            }
        }
        crate::scripting::ParamType::Color
        | crate::scripting::ParamType::Image
        | crate::scripting::ParamType::Str
        | crate::scripting::ParamType::File => {
            let s = raw
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
                .or_else(|| p.default.as_str().map(|s| s.to_string()))
                .unwrap_or_else(|| {
                    if matches!(p.ptype, crate::scripting::ParamType::Color) {
                        "#FF0000".to_string()
                    } else {
                        String::new()
                    }
                });
            if matches!(p.ptype, crate::scripting::ParamType::Color) {
                let c = hex_to_color(&s);
                // ★ 初值归一到脚本声明的位数（不带 alpha → 6 位，带 → 8 位 `#RRGGBBAA`）。
                // 老配置里位数不一样时若原样留着，会与控件写回的串不等 → 首帧就误判
                // "改了"，把默认值写进配置（见 `fmt_color`）。
                let s = fmt_color(c, p.alpha);
                EffectParamCell::Color {
                    key,
                    label,
                    sig: signal(c),
                    alpha: p.alpha,
                    init: json!(s),
                }
            } else if matches!(p.ptype, crate::scripting::ParamType::Str) {
                EffectParamCell::Str {
                    key,
                    label,
                    sig: signal(s.clone()),
                    init: json!(s),
                }
            } else if matches!(p.ptype, crate::scripting::ParamType::File) {
                EffectParamCell::File {
                    key,
                    label,
                    sig: signal(s.clone()),
                    init: json!(s),
                }
            } else {
                EffectParamCell::Image {
                    key,
                    label,
                    sig: signal(s.clone()),
                    init: json!(s),
                }
            }
        }
        // ★ 快捷键捕获框：值 = 规范化按键串（`Ctrl+Alt+H`）或空串（停用）。
        // 与 Str 同是字符串管道，只是 UI 形态不同（捕获框 vs 文本框）；捕获写回由
        // `Runtime::try_capture_hotkey` 走 [`PanelModel::script_hotkey_cap`] 完成。
        crate::scripting::ParamType::Hotkey => {
            let s = raw
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
                .or_else(|| p.default.as_str().map(|s| s.to_string()))
                .unwrap_or_default();
            EffectParamCell::Hotkey {
                key,
                label,
                sig: signal(s.clone()),
                init: json!(s),
            }
        }
        crate::scripting::ParamType::Int => {
            let v = raw
                .and_then(|v| v.as_i64().or_else(|| v.as_f64().map(|f| f as i64)))
                .or_else(|| p.default.as_i64())
                .unwrap_or(p.min as i64) as f32;
            let whole = v.round().clamp(p.min, p.max) as i64;
            EffectParamCell::Int {
                key,
                label,
                sig: signal(v2s(v, p.min, p.max)),
                text: signal(whole.to_string()),
                min: p.min,
                max: p.max,
                init: json!(whole),
            }
        }
        _ => {
            // Float
            let v = raw
                .and_then(|v| v.as_f64())
                .or_else(|| p.default.as_f64())
                .unwrap_or(p.min as f64) as f32;
            // ★ step 从此有了消费者（此前只解析不使用）：初值就落在网格上，
            // `init` 与 `apply_to` 的写回值因此严格相等 → 开面板不改东西不落盘。
            let step = if p.step.is_finite() && p.step > 0.0 {
                p.step
            } else {
                0.01
            };
            let decimals = decimals_for_step(step);
            let q = quantize(v, p.min, p.max, step, decimals);
            EffectParamCell::Float {
                key,
                label,
                sig: signal(v2s(q, p.min, p.max)),
                // 镜像文本与滑块同一初值（同一格式，落盘侧 `float_param_sync` 的
                // 回写判据才认得"这就是没动过"的样子）。
                text: signal(format!("{:.*}", decimals as usize, q)),
                min: p.min,
                max: p.max,
                step,
                decimals,
                init: json_decimal(q, decimals),
            }
        }
    }
}

/// 五个鼠标按键的键名。点击效果与点击声音**共用同一组键、同一顺序**
/// （`config.trail.ripple_bindings` / `sound_bindings` 的键名就是它）。
///
/// 定义在 `core::config`（配置表的键在那里），这里只是转出去给 UI 用——
/// **别再写第二份字面量**，否则卡片 id 与绑定键会悄悄错位。
pub const BUTTON_KEYS: [&str; 5] = crate::core::config::BUTTON_KEYS;
/// 点击效果的键序（[`BUTTON_KEYS`] 的别名：波纹相关代码量已很大，改名收益低）。
pub const RIPPLE_KEYS: [&str; 5] = BUTTON_KEYS;

/// 每键波纹的信号组（键序见 RIPPLE_KEYS，参数各自独立）。
///
/// 效果列表**只有一个来源**：`assets/lua/ClickFx/*.lua`（见
/// [`PanelModel::clickfx_catalog`]）。每个效果就是一个脚本，所以这里只有一个
/// `effect_idx`，不再分"内置样式"和"自定义脚本"两个下拉——对面板来说只有"一个效果"，
/// 与拖尾 / 悬浮标完全同构。往目录里丢一个新 `.lua`，重开面板就会出现在下拉里。
///
/// 尺寸 / 时长 / 颜色不再是面板上的固定行：它们是**脚本自己**的参数（各脚本在自己的
/// `schema()` 里声明），由 `clickfx_params` 那套动态 UI 承载，因此不同效果可以有完全
/// 不同的参数集。
/// 一个虚拟键盘方案的**控件组**（面板按当前选中的方案切着显示）。
#[derive(Clone)]
pub struct VkSchemeControls {
    /// 方案 id（= `vk_schemes[i].id`，也是配置里 `params` 的键）。
    pub scheme_id: String,
    /// 它在 `vk_schemes` 里的下标（控件行的 `visible_when` 用它门控）。
    pub index: usize,
    /// 全局卡（风格/位置/窗口）的项（透明度 / 保持 / 缩放）。
    pub basic: Vec<VkControlItem>,
    /// 风格声明的动态分组卡（整体 + 每个角色组）。
    pub groups: Vec<VkGroupControls>,
}

/// 一张由风格生成的分组卡（整体 / 某个角色）。
#[derive(Clone)]
pub struct VkGroupControls {
    /// 稳定身份：`overall` 或角色路径。
    pub key: String,
    /// 卡标题（中文显示名）。
    pub label: String,
    /// 展开态；风格切换重建分组时回到收起。
    pub expanded: Signal<bool>,
    /// 该组允许调整的参数（只含风格显式声明的字段）。
    pub items: Vec<VkControlItem>,
}

/// 一个控件行：方案给的定义 + 面板上的信号。
#[derive(Clone)]
pub struct VkControlItem {
    /// 方案（或预设）给的定义：标签 / 类型 / 范围 / 默认值。
    pub def: ControlDef,
    /// 面板上的值。类型与 `def.kind` 一致。
    pub sig: VkControlSignal,
}

/// 控件信号的三种形态（与 [`ControlKind`] 一一对应）。
#[derive(Clone)]
pub enum VkControlSignal {
    /// 滑块（比例信号 + 镜像文本信号）。文本与滑块的写回对账在 `apply_to`
    /// 的 Range 分支："谁与方案默认偏离谁赢"——与脚本参数 `float_param_sync`
    /// 同一套判据（键盘页滑条升级三件套时引入）。
    Range(Signal<f32>, Signal<String>),
    /// 取色器。
    Color(Signal<Color>),
    /// 勾选框。
    Bool(Signal<bool>),
    /// 下拉选择（皮肤图）。选项在控件生成期固定；信号装下标，
    /// 落盘时按下标取回文件名（空串 = 无/矢量）。
    Choice(Signal<usize>, Vec<String>),
}

#[derive(Clone)]
pub struct RippleKeySignals {
    /// 「关闭 + 效果」组合下拉的下标（单卡化）：**0 = 关闭**（该键停用，
    /// 对应 `enabled=false`），1.. = `ripple_choices[i-1]` 对应的脚本。每键的启停
    /// 就住在下拉首项里（先例：录屏音频来源下拉 0=关闭），不再有独立开关。
    pub combo: Signal<usize>,
    /// 当前选中脚本的动态参数单元（schema 驱动；换脚本整批重建且**旧参数即弃**——
    /// 每键只记其当前效果的参数，见 `apply_to` 内的清空逻辑）。
    pub clickfx_params: Signal<Vec<EffectParamCell>>,
    /// 上一次选中的脚本 id（检测"换了脚本" → 重建参数单元）。
    pub(crate) last_clickfx: Rc<RefCell<String>>,
}

/// 把每键波纹信号 diff 回对应绑定项；返回是否有改动。
///
/// ★ 下拉 0 = 关闭：只关 `enabled`，**不丢** `script`（配置里保留"上次的效果"，
/// 用户重新打开下拉选回效果即可）。换效果时参数由 `apply_to` 清空重建（"只记录
/// 当前效果"的参数，旧调参即弃）。配置里的 `style` / `size` / `duration` / `color`
/// 是 1.0 时代的内置样式字段，现在**只读不写**——仅在脚本文件缺失时供 Rust `Ripple`
/// 兜底（见 `modules::trail::controller::on_click`）。
pub(crate) fn apply_ripple_key(
    ks: &RippleKeySignals,
    entry: &mut crate::core::config::ButtonRippleCfg,
    script_id: &str,
) -> bool {
    let mut ch = false;
    if entry.script != script_id {
        entry.script = script_id.to_string();
        ch = true;
    }
    let en = ks.combo.get() > 0;
    if entry.enabled != en {
        entry.enabled = en;
        ch = true;
    }
    ch
}

/// 每键声音的信号组（键序同 [`BUTTON_KEYS`]）。
///
/// ★ 单卡化后每键只剩**一个**信号：「关闭 + 声音文件」组合下拉的下标
/// （0 = 关闭 = 该键停用，1.. = `sound_choices[i-1]`）。音量五键共享（见
/// [`PanelModel::sound_volume`]），不再每键一份。
#[derive(Clone)]
pub struct SoundKeySignals {
    pub combo: Signal<usize>,
}

/// 老配置（只有内置样式字段、没有脚本 id）→ 新模型（脚本 id + 脚本参数）的一次性迁移。
///
/// 四个内置样式已改写成 `assets/lua/ClickFx/` 里的同名脚本（`ring` / `thin` / `disc` /
/// `double`），所以老配置里的 `style` 可以直接当脚本名用（再把旧 id 重映射到
/// 目录里的幸存脚本）。
/// 只负责重映射脚本 id。历史 `script_params` 的一次性清毒由
/// [`crate::core::config::Config::reset_ripple_script_params`] 按
/// `ripple_params_reset` 标记完成；本函数不再每次建模都清空，否则用户后来调出的
/// 非默认参数会在重开面板时被 schema 默认值覆盖。返回的参数表恒为空，调用方
/// 应改用绑定里现存的 `script_params`。
pub(crate) fn migrate_clickfx(
    entry: Option<&crate::core::config::ButtonRippleCfg>,
    catalog: &EffectCatalog,
) -> (String, HashMap<String, Value>) {
    let Some(e) = entry else {
        return (catalog.id_at(0), HashMap::new());
    };
    let raw_id = if !e.script.is_empty() {
        e.script.clone()
    } else if !e.style.is_empty() {
        e.style.clone()
    } else {
        String::new()
    };
    // 脚本目录收敛为 disc / multi_ring：旧 id（ring / thin / double）重映射到
    // 外观最接近的幸存脚本，避免老配置落空；仍不在目录的按首项兜底。
    let script_id = match raw_id.as_str() {
        "ring" | "thin" | "" => "disc".to_string(),
        "double" => "multi_ring".to_string(),
        other => other.to_string(),
    };
    let script_id = if catalog.index_of(&script_id) == 0 && catalog.id_at(0) != script_id {
        catalog.id_at(0)
    } else {
        script_id
    };
    // ★ 根治「颜色选择器影子」：迁移**只重映射脚本 id**，历史 `script_params`
    // 一次性重置。此前这里把 legacy `e.color`（1.0 默认 #FFFF00）/ duration / size
    // 播种进参数表——正是"UI 显示 #FFFF00 而脚本默认 #FF0000"反复复发的根子；
    // 且播种值会被 apply_to 落进 config.json，清了播种也清不掉已落盘的毒值。
    // 目录整体重写（disc/multi_ring，参数键与默认值全新），旧参数键/值语义
    // 已失效，重置是唯一干净的迁移。参数一律由脚本 schema 默认接管。
    let _ = e;
    (script_id, HashMap::new())
}

/// 把每键声音信号 diff 回对应绑定项；返回是否有改动。
///
/// ★ 下拉 0 = 关闭：只关 `enabled`，不丢 `file`（同波纹的 `script` 保留策略）。
/// 音量不在每键（共享，见 [`PanelModel::sound_volume`] 的写回块）。
pub(crate) fn apply_sound_key(
    ks: &SoundKeySignals,
    entry: &mut crate::core::config::ButtonSoundCfg,
    file: &str,
) -> bool {
    let mut ch = false;
    if entry.file != file {
        entry.file = file.to_string();
        ch = true;
    }
    let en = ks.combo.get() > 0;
    if entry.enabled != en {
        entry.enabled = en;
        ch = true;
    }
    ch
}

/// 键盘桌宠可切换的五类资产（动作切图/配色已固化或改 UI 卡片）。
/// 布局不走这里——2026-12-14 起桌宠布局池与虚拟键盘合一，
/// 由 `vk_config::scheme_list()` 提供。
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum KeyboardPetAssetKind {
    Skin,
    Behavior,
    /// 武器图集（game.png，32×16 格），与皮肤解耦。
    Weapon,
    /// 头顶表情图集（emoticons.png，4×4 格）。
    Emote,
    /// 粒子图集（particles.png，8×8 格）。
    Particle,
}

impl KeyboardPetAssetKind {
    fn spec(self) -> (&'static str, &'static str) {
        match self {
            Self::Skin => ("skins", "png"),
            Self::Behavior => ("behaviors", "json"),
            Self::Weapon => ("weapons", "png"),
            Self::Emote => ("emotes", "png"),
            Self::Particle => ("particles", "png"),
        }
    }

    /// 文件名里的复合后缀要整个去掉：`tee-default.layout.json` → `tee-default`。
    fn stem_of(self, file_name: &str) -> Option<String> {
        let (_, suffix) = self.spec();
        let full = format!(".{suffix}");
        file_name.strip_suffix(&full).map(str::to_string)
    }
}

/// 扫描某一类键盘桌宠资源的 id（按名字排序），直接读盘——用户丢一份 JSON/PNG 进来、
/// 重开面板就能在下拉里看到。空目录返回空表（由调用方决定是否补占位项）。
pub fn keyboard_pet_assets(kind: KeyboardPetAssetKind) -> Vec<String> {
    let dir = crate::core::paths::keyboard_asset_dir();
    let (sub, _) = kind.spec();
    let mut names: Vec<String> = Vec::new();
    if let Ok(rd) = std::fs::read_dir(dir.join(sub)) {
        for e in rd.flatten() {
            let Some(n) = e.file_name().into_string().ok() else {
                continue;
            };
            if let Some(stem) = kind.stem_of(&n) {
                // 跳过复合后缀配件名（含点的 stem，如历史 `foo.bar.png`）
                if !stem.is_empty() && !stem.contains('.') {
                    names.push(stem);
                }
            }
        }
    }
    // 皮肤额外兼容旧的"一目录一套"格式（未迁移的第三方皮肤）。
    if matches!(kind, KeyboardPetAssetKind::Skin) {
        for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            if !e.path().is_dir() {
                continue;
            }
            let Some(n) = e.file_name().into_string().ok() else {
                continue;
            };
            // 扁平化后这些是"一类资产一个文件夹"，不是旧格式的一目录一套皮肤。
            // ★ 排除名单必须从 `KeyboardPetAssetKind::spec()` 推导，不能手写白名单：
            // 2026-12-09 新增 weapons/emotes/particles 三个目录时手写名单没跟上，
            // 皮肤下拉凭空多出三个假选项（截图看当前值看不出，展开列表才露馅）。
            let is_asset_dir = [
                KeyboardPetAssetKind::Skin,
                KeyboardPetAssetKind::Behavior,
                KeyboardPetAssetKind::Weapon,
                KeyboardPetAssetKind::Emote,
                KeyboardPetAssetKind::Particle,
            ]
            .iter()
            .any(|k| k.spec().0 == n);
            if n.starts_with('_') || is_asset_dir || n == "cache" || n == "layouts" {
                continue;
            }
            if n.ends_with(".bak") {
                continue;
            }
            names.push(n);
        }
    }
    names.sort();
    names.dedup();
    names
}

/// 下拉选项 = 目录里实际存在的资产 id，按名字排序；**不插"默认"占位项**。
///
/// 用户口径："只有一个文件，下拉菜单也只有一个就行"。随包默认资产就叫 `default`，
/// 它和普通 id 一样是目录里的一张 PNG / 一个 JSON，不再另设"随包"首项。
/// 空目录补一个 `default` 占位，免得下拉框是空的、面板无从选择。
///
/// ★ `default` 固定排首位（不是"排序恰好把它排第一"）：2026-12-09 加进官方皮肤
/// `P_Panda_OneTwo` 后，大写的 `P` 按字节序排在小写 `d` 之前，`default` 就不是首项了。
/// 首项是"空 id / 找不到 id"的兜底目标，必须稳定，所以这里显式把它提到最前面。
pub fn keyboard_pet_choices(kind: KeyboardPetAssetKind) -> Vec<String> {
    let mut out = keyboard_pet_assets(kind);
    if out.is_empty() {
        out.push("default".to_string());
    } else if let Some(i) = out.iter().position(|n| n == "default") {
        let name = out.remove(i);
        out.insert(0, name);
    }
    out
}

/// 与 [`keyboard_pet_choices`] 同口径，但为配置已选、磁盘上暂时缺失的资产保留一个下拉项，
/// 避免下一次 `apply_to` 把用户选择永久冲成 `default`。
///
/// 空 id（老配置未迁移）仍走首项；皮肤 `_` 开头是共享目录而非皮肤，不当用户资产保留。
pub(crate) fn keyboard_pet_choices_with_missing(
    kind: KeyboardPetAssetKind,
    selected: &str,
) -> Vec<String> {
    let mut out = keyboard_pet_choices(kind);
    let keep = !selected.is_empty()
        && !out.iter().any(|n| n == selected)
        && !(kind == KeyboardPetAssetKind::Skin && selected.starts_with('_'));
    if keep {
        out.insert(1.min(out.len()), selected.to_string());
    }
    out
}

/// 在一组已扫出的 id 表里按 id 定位（空 id 或找不到落到首项）。
/// 与 [`keyboard_pet_choices_with_missing`] 配套：只扫一次盘，由同一份 ids 派生
/// labels 与下标，避免两次 `read_dir` 之间目录变化造成显示名与写回 id 错位。
pub(crate) fn keyboard_pet_index_in(ids: &[String], id: &str) -> usize {
    if id.is_empty() {
        return 0;
    }
    ids.iter().position(|n| n == id).unwrap_or(0)
}

/// 资产 id → 面板下拉显示名（只影响 UI；写回配置/加载文件仍用目录里的 id）。
///
/// 2026-12-20 用户口径：
/// - 行为方案不再是 DDNet 游戏资产：原本的 `default` 显示「日常」，`typing_only` 显示「仅打字」；
/// - 武器/表情/粒子三类随包 DDNet 图集 `default.png` 显示「DDNet原版」；
/// - 皮肤 `default.png` 是 DDNet 源码 `data/skins/default.png`（`CSkins::Refresh` 里
///   `LoadSkinDirect("default")`，官方简中把 `default` 译作「默认」），显示「默认Tee」。
/// 其余（用户自备文件、twintri 等原版具名皮肤）直接显示 id。
pub fn keyboard_pet_asset_label(kind: KeyboardPetAssetKind, id: &str) -> String {
    let label = match (kind, id) {
        (KeyboardPetAssetKind::Behavior, "default") => Some("日常"),
        (KeyboardPetAssetKind::Behavior, "typing_only") => Some("仅打字"),
        (
            KeyboardPetAssetKind::Weapon | KeyboardPetAssetKind::Emote | KeyboardPetAssetKind::Particle,
            "default",
        ) => Some("DDNet原版"),
        (KeyboardPetAssetKind::Skin, "default") => Some("默认Tee"),
        _ => None,
    };
    label.unwrap_or(id).to_string()
}

/// 与一组 id 同序的显示名表（供下拉信号；apply 仍按 id 表写回配置）。
pub fn keyboard_pet_choice_labels(kind: KeyboardPetAssetKind, ids: &[String]) -> Vec<String> {
    ids.iter()
        .map(|id| keyboard_pet_asset_label(kind, id))
        .collect()
}

/// 旧调用口径的兼容判据（仅测试保留）：实际面板一律走 [`keyboard_pet_choices_with_missing`]
/// 与 [`keyboard_pet_index_in`]，避免缺失资产被冲成首项。
#[cfg(test)]
pub fn keyboard_pet_asset_index(kind: KeyboardPetAssetKind, id: &str) -> usize {
    keyboard_pet_index_in(&keyboard_pet_choices(kind), id)
}
