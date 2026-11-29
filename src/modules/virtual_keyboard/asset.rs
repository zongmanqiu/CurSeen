//! 虚拟键盘 v2 资产：布局、风格、自包含 bundle。
//!
//! 这一层只负责**严格解析与静态校验**：不读目录、不碰配置、不建运行时几何。
//! 旧格式由 [`super::legacy`] 只读转换；新资产一律拒绝未知字段，避免再次出现
//! “写了但从未生效”的死配置。

use std::collections::BTreeMap;
use std::fmt;

use serde::Deserialize;

use crate::core::color::Argb;

/// 一份新资产的身份类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum AssetKind {
    Layout,
    Style,
    Keyboard,
}

/// 解析/校验失败。`origin` 一律带文件路径或调用方给的来源名。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AssetError {
    /// 没有 `kind`：这是 v1 单文件方案，交给旧格式转换器。
    LegacyFormat,
    Parse {
        origin: String,
        message: String,
    },
    Invalid {
        origin: String,
        message: String,
    },
}

impl fmt::Display for AssetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::LegacyFormat => write!(f, "旧格式资产（没有 kind）"),
            Self::Parse { origin, message } => write!(f, "{origin}: 解析失败：{message}"),
            Self::Invalid { origin, message } => write!(f, "{origin}: 校验失败：{message}"),
        }
    }
}

impl std::error::Error for AssetError {}

/// 一条键定义。新增字段必须显式实现/校验，不允许“先写进 JSON 再说”。
#[derive(Debug, Clone, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct KeyDoc {
    /// 编辑器/诊断用稳定身份。缺省用 `code`；同一布局内必须唯一。
    pub id: Option<String>,
    /// 物理键码，沿用 `layout::parse_code` 的写法。
    pub code: String,
    /// 常态图例。缺省由 `defaults::default_label` 派生。
    pub text: Option<String>,
    /// Shift 态图例。缺省等于 `text`。
    pub shift_text: Option<String>,
    /// 是否受 CapsLock 影响。
    #[serde(default)]
    pub caps: bool,
    /// 宽（u）。
    #[serde(default = "one")]
    pub w: f32,
    /// 高（u）。
    #[serde(default = "one")]
    pub h: f32,
    /// 本键之前的额外留白（u）。
    #[serde(default)]
    pub pad: f32,
    /// 语义角色。缺省按 `code` 自动派生。
    pub role: Option<String>,
    /// 局部圆角例外（逻辑像素）。官方新布局不使用；旧格式转换保留。
    pub radius: Option<f32>,
    /// 绝对定位（单位 u，相对布局原点 `[x, y]`）。写了就忽略行内流式排布——
    /// 用于画鼠标这类不按网格走的图形。缺省 = 老行为（按行累加）。
    pub at: Option<[f32; 2]>,
    /// 自定义多边形轮廓：归一化 0..1 的顶点 `[[x,y], ...]`，相对本键矩形。
    /// 写了就用多边形填充+描边替代圆角矩形——梯形键帽 / 鼠标剪影用它。
    /// 与 `path` 互斥：`path` 优先，采样后覆盖这里。
    pub poly: Option<Vec<[f32; 2]>>,
    /// 紧凑路径（M/L/Q/Z），加载时按 `steps` 采样成 `poly`。
    /// 只支持直线 L 与二次贝塞尔 Q——一个控制柄即可描述任意平滑弧线。
    pub path: Option<PathDoc>,
    /// 图例用斜体字形。缺省 false。
    pub italic: Option<bool>,
}

/// 纯装饰的底盘（不绑键码、不参与高亮与命中）。
///
/// 用途：鼠标图形的"机身"。它只负责撑出圆润的外形，按键（左/右/滚轮/侧键）
/// 用 [`KeyDoc::at`] 绝对定位叠在它上面。颜色取 `role` 的 idle 样式，
/// 因此底盘会跟随所选风格变色。
#[derive(Debug, Clone, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct BackdropDoc {
    /// 左上角（单位 u，相对布局原点）。
    pub x: f32,
    pub y: f32,
    /// 宽/高（单位 u）。
    pub w: f32,
    pub h: f32,
    /// 圆角（逻辑像素）。取大值即为圆润机身。
    #[serde(default)]
    pub radius: f32,
    /// 取哪条角色的配色；缺省 `key`（根角色）。
    pub role: Option<String>,
    /// 自定义多边形轮廓：归一化 0..1 的顶点 `[[x,y], ...]`，相对底盘矩形。
    /// 写了就用多边形填充+描边替代圆角矩形——鼠标掌托剪影用它。
    /// 与 `path` 互斥：`path` 优先。
    pub poly: Option<Vec<[f32; 2]>>,
    /// 紧凑路径（M/L/Q/Z），加载时采样成 `poly`。见 [`PathDoc`]。
    pub path: Option<PathDoc>,
}

/// 参数化组件（布局器可直接读写）。加载时展开成 `poly` 顶点，不必在 JSON 里塞顶点。
/// 当前支持 `kind:"mouse"`：一个组件生成机身 + 左右键 + 滚轮 + 侧键。
#[derive(Debug, Clone, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct WidgetDoc {
    /// 组件类型。目前只有 `"mouse"`。
    pub kind: String,
    /// 左上角（单位 u）。
    #[serde(default)]
    pub at: [f32; 2],
    /// 整体宽高（u）。
    #[serde(default = "one")]
    pub w: f32,
    #[serde(default = "one")]
    pub h: f32,
    /// 机身收腰 0..1（缺省 0.55）。
    pub taper: Option<f32>,
    /// 滚轮宽/机身宽（缺省 0.145）。
    pub wheel_w: Option<f32>,
    /// 滚轮高/机身高（缺省 0.22）。
    pub wheel_h: Option<f32>,
    /// 左右键圆角比例 0.05..0.45（缺省 0.22）；外上角再放大 1.45 倍形成大弧线。
    pub button_round: Option<f32>,
    /// 鼠标移动方向指示器的形态："dot"（圆+圆点，缺省）/ "arrow"（四向箭头）/ "none"。
    pub direction: Option<String>,
}

/// 鼠标移动方向指示器：画在机身中央的纯装饰。
///
/// 独立字段是为了让**纯 poly 布局**（不用 widgets）也能带方向提示——
/// 编辑器导出的图形走 `poly` 路线，没有 widget 可挂 `direction`，
/// 因此把指示器提升为布局级字段。widget 展开时也会生成指示器，
/// 两者并存时以这里的独立字段为准（见 composition::layout_of）。
#[derive(Debug, Clone, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct IndicatorDoc {
    /// 中心点（u）。
    pub at: [f32; 2],
    /// 直径（u）。
    pub size: f32,
    /// 形态：dot / arrow / none。
    pub style: String,
    /// 配色角色。缺省 `mouse.body`。
    pub role: Option<String>,
}

/// 紧凑路径：一串锚点与段命令，加载时采样成归一化 poly。
///
/// JSON 形态只有命令+坐标，不必写 305 个采样顶点：
/// `{"start":[x,y],"segments":[["L",x,y],["Q",cx,cy,x,y],["Z"]],"steps":12}`
///
/// 只支持 L（直线）与 Q（二次贝塞尔）——Q 一个控制柄就能表达平滑弧线，
/// 且贝塞尔在仿射变换下形式不变，采样精度由 `steps` 控制。
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PathDoc {
    /// 路径起点，归一化 0..1（相对本键/底盘矩形）。
    pub start: [f32; 2],
    /// 后续段。`Z` 可省略（渲染层总是闭合轮廓）。
    pub segments: Vec<PathSegDoc>,
    /// 每条 Q 段的采样分段数，1..64，缺省 12。
    #[serde(default)]
    pub steps: Option<u32>,
    /// 是否把采样结果归一化到外接框 0..1（缺省 true）。
    /// 滚轮上下半圆需要 false：它们共享同一矩形，坐标本来就固定在 0..0.5 / 0.5..1。
    #[serde(default = "default_true")]
    pub normalize: bool,
}

fn default_true() -> bool {
    true
}

/// 路径段：`["L",x,y]` 直线 / `["Q",cx,cy,x,y]` 二次贝塞尔 / `["Z"]` 闭合。
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PathSegDoc {
    Line([f32; 2]),
    Quad([f32; 2], [f32; 2]),
    Close,
}

impl<'de> Deserialize<'de> for PathSegDoc {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        use serde::de::Error as _;
        let value = serde_json::Value::deserialize(deserializer)?;
        let arr = value
            .as_array()
            .ok_or_else(|| D::Error::custom("path 段必须是数组"))?;
        let cmd = arr
            .first()
            .and_then(|v| v.as_str())
            .ok_or_else(|| D::Error::custom("path 段首元素必须是命令 L/Q/Z"))?;
        let mut nums = [0.0f32; 4];
        for (i, v) in arr.iter().skip(1).enumerate() {
            if i >= 4 {
                return Err(D::Error::custom("path 段参数超过 4 个"));
            }
            nums[i] = v
                .as_f64()
                .map(|x| x as f32)
                .ok_or_else(|| D::Error::custom("path 段坐标必须是数字"))?;
        }
        match (cmd, arr.len() - 1) {
            ("L", 2) => Ok(Self::Line([nums[0], nums[1]])),
            ("Q", 4) => Ok(Self::Quad([nums[0], nums[1]], [nums[2], nums[3]])),
            ("Z", 0) => Ok(Self::Close),
            _ => Err(D::Error::custom(format!(
                "path 段 `{cmd}` 参数数量不对：L 要 2 个、Q 要 4 个、Z 要 0 个"
            ))),
        }
    }
}

/// 把路径采样成归一化 0..1 顶点，交给既有 poly 渲染管线。
///
/// 采样在局部 0..1 坐标做：贝塞尔在仿射变换下形式不变，
/// 所以与"先乘 w/h 再采样"得到的顶点集合完全相同；`steps` 控制弧线精度。
/// 末尾做外接框归一化，与 widget.rs 的几何生成器一致。
pub fn sample_path(path: &PathDoc) -> Vec<(f32, f32)> {
    let steps = path.steps.unwrap_or(12).clamp(1, 64) as usize;
    let mut out: Vec<[f32; 2]> = vec![path.start];
    let mut cur = path.start;
    for seg in &path.segments {
        match *seg {
            PathSegDoc::Line(to) => {
                out.push(to);
                cur = to;
            }
            PathSegDoc::Quad(ctrl, to) => {
                for i in 1..steps {
                    let t = i as f32 / steps as f32;
                    let u = 1.0 - t;
                    out.push([
                        u * u * cur[0] + 2.0 * u * t * ctrl[0] + t * t * to[0],
                        u * u * cur[1] + 2.0 * u * t * ctrl[1] + t * t * to[1],
                    ]);
                }
                out.push(to);
                cur = to;
            }
            PathSegDoc::Close => {}
        }
    }
    if !path.normalize {
        return out.into_iter().map(|[x, y]| (x, y)).collect();
    }
    let mut minx = f32::INFINITY;
    let mut miny = f32::INFINITY;
    let mut maxx = f32::NEG_INFINITY;
    let mut maxy = f32::NEG_INFINITY;
    for [x, y] in &out {
        minx = minx.min(*x);
        miny = miny.min(*y);
        maxx = maxx.max(*x);
        maxy = maxy.max(*y);
    }
    let sx = if maxx > minx { maxx - minx } else { 1.0 };
    let sy = if maxy > miny { maxy - miny } else { 1.0 };
    for p in &mut out {
        p[0] = (p[0] - minx) / sx;
        p[1] = (p[1] - miny) / sy;
    }
    out.into_iter().map(|[x, y]| (x, y)).collect()
}

fn one() -> f32 {
    1.0
}

impl KeyDoc {
    /// 稳定身份：显式 `id` 优先，否则用 `code`。
    pub fn effective_id(&self) -> &str {
        self.id.as_deref().unwrap_or(&self.code)
    }
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct RowDoc {
    pub keys: Vec<KeyDoc>,
}

/// 布局正文（bundle 内嵌时没有 kind/id/name）。
#[derive(Debug, Clone, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct LayoutBody {
    pub rows: Vec<RowDoc>,
    /// 纯装饰底盘（可选）。见 [`BackdropDoc`]。
    #[serde(default)]
    pub backdrop: Option<BackdropDoc>,
    /// 参数化组件（可选）。加载时展开成键/底盘，便于布局器直接读写。
    #[serde(default)]
    pub widgets: Vec<WidgetDoc>,
    /// 移动方向指示器（可选）。独立于 widgets，供纯 poly 布局使用。
    #[serde(default)]
    pub indicator: Option<IndicatorDoc>,
    /// 已废弃字段：旧文件可能带 `outline:true`，现仅保留解析兼容，**渲染忽略**。
    /// 布局只决定位置/大小/形状/文字；是否填色完全由 style 的 fill 决定。
    #[serde(default)]
    pub outline: bool,
}

/// 独立布局文件。
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LayoutDoc {
    pub schema: u32,
    pub kind: AssetKind,
    pub id: String,
    pub name: String,
    pub rows: Vec<RowDoc>,
    #[serde(default)]
    pub backdrop: Option<BackdropDoc>,
    #[serde(default)]
    pub widgets: Vec<WidgetDoc>,
    #[serde(default)]
    pub indicator: Option<IndicatorDoc>,
    /// 已废弃字段，见 [`LayoutBody::outline`]；渲染忽略。
    #[serde(default)]
    pub outline: bool,
}

impl LayoutDoc {
    pub fn body(&self) -> LayoutBody {
        LayoutBody {
            rows: self.rows.clone(),
            backdrop: self.backdrop.clone(),
            widgets: self.widgets.clone(),
            indicator: self.indicator.clone(),
            outline: self.outline,
        }
    }
}

/// 风格基础参数。每个字段都是可选的；缺省走 Rust 内置默认。
#[derive(Debug, Clone, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct StyleTokensDoc {
    /// 基准键帽边长（逻辑像素）。面板通常不单列，只由整体缩放调整。
    pub unit: Option<f32>,
    /// 整体缩放：乘到键帽、空隙、字号、圆角、侧壁厚度。
    pub scale: Option<f32>,
    pub fill: Option<String>,
    pub text: Option<String>,
    pub border: Option<String>,
    pub side: Option<String>,
    pub radius: Option<f32>,
    pub gap: Option<f32>,
    pub font_size: Option<f32>,
    pub depth: Option<f32>,
    /// 已废弃字段（2026-11-24 全局化）：下沉幅度一律来自
    /// `virtual_keyboard.press_sink`（`VkConfig::press_sink_for`），风格里写了也**不被渲染消费**。
    /// 保留仅为解析兼容（tests/vk_assets.rs 钉住"风格不再声明 press_sink"）。
    pub press_sink: Option<f32>,
    /// 按下色相偏移（度，2026-11-25）：皮肤图案按住时的 hue 旋转增量——普通按下色
    /// 叠层会遮蔽图案（用户实测），色相旋转保留图案全貌；0 = 不偏。仅皮肤位图消费。
    pub press_hue: Option<f32>,
    /// **地图图**（2026-11-26，用户拍板）：一张整图当「虚拟画布」，每颗键按自己在
    /// 布局里的**位置比例**从这张图上切一块当键帽底面，键与键之间留空（透明）。
    ///
    /// 与 role 级 `image` 的区别：role 级是「一整张图铺满每颗键」（九宫格/整图拉伸），
    /// 这里是「一张图被键帽分割」——所有键共用一张图、各取各的一块，合起来看是
    /// 一张被键盘网格裁开的地图。
    ///
    /// 图片相对键盘包围盒按 **cover（等比铺满、居中裁切）** 映射：图与键盘比例不一致
    /// 时图不变形、键盘区域始终被图填满。切图基于布局的**原始 u 坐标**（不含 gap），
    /// 所以调「键间空隙」只改键帽间距、**不改每键切到哪一块**（拖间隔滑条不该把地图拉扯变形）。
    pub map_image: Option<String>,
}

/// 状态/角色覆盖的绘制参数。`gap` 与字号属于全局几何，不在这里覆盖。
#[derive(Debug, Clone, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct StylePaintDoc {
    pub fill: Option<String>,
    pub text: Option<String>,
    pub border: Option<String>,
    pub side: Option<String>,
    pub radius: Option<f32>,
    pub depth: Option<f32>,
    /// 皮肤位图（2026-11-24）：PNG/SVG 文件名，相对 **style 文件所在目录**解析；
    /// 纯文件名优先找同名文件夹 `<style_id>/<名>`。声明后该角色底面交给位图（详见 `skin.rs`），
    /// 且键帽色/按下色/描边色/圆角全部退场（仅作缺图时的矢量回退）。
    pub image: Option<String>,
    /// 图例文字的**描边色**（可选，默认关闭）。只在皮肤图生效时启用：皮肤不是纯色、
    /// 甚至透明，单靠 `text` 一色会被图案吞掉；描边先画、文字后画，两色保证可读。
    /// 空串/不写 = 不描边，矢量键帽与鼠标 poly 键一律不吃。
    pub text_outline: Option<String>,
    /// 九宫格切片 `[左, 上, 右, 下]`（2026-11-24）：每边 **0..50 的百分比**，占源图
    /// 宽（左/右）或高（上/下）的比例。声明后宽键（Space 6.25u 等）不再整图拉伸——
    /// 四角不变形、边单向拉伸、中心双向拉伸。用百分比而非像素：同一组值对不同分辨率
    /// 的皮肤图（128px / 512px / SVG viewBox）效果一致，换图不用重调。不声明 = 整图拉伸。
    pub image_slice: Option<Vec<f32>>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct RoleStyleDoc {
    pub idle: Option<StylePaintDoc>,
    pub pressed: Option<StylePaintDoc>,
    pub locked: Option<StylePaintDoc>,
}

/// 风格正文（bundle 内嵌时没有 kind/id/name）。
#[derive(Debug, Clone, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct StyleBody {
    #[serde(default)]
    pub tokens: StyleTokensDoc,
    /// 「整体」卡显式声明的字段（顺序即面板顺序）。缺省时按旧行为推导。
    pub overall: Option<Vec<String>>,
    #[serde(default)]
    pub roles: BTreeMap<String, RoleStyleDoc>,
    #[serde(default)]
    pub states: BTreeMap<String, StylePaintDoc>,
}

/// 独立风格文件。
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StyleDoc {
    pub schema: u32,
    pub kind: AssetKind,
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub tokens: StyleTokensDoc,
    pub overall: Option<Vec<String>>,
    #[serde(default)]
    pub roles: BTreeMap<String, RoleStyleDoc>,
    #[serde(default)]
    pub states: BTreeMap<String, StylePaintDoc>,
}

impl StyleDoc {
    pub fn body(&self) -> StyleBody {
        StyleBody {
            tokens: self.tokens.clone(),
            overall: self.overall.clone(),
            roles: self.roles.clone(),
            states: self.states.clone(),
        }
    }
}

/// 自包含方案：作者固定布局和风格。
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KeyboardDoc {
    pub schema: u32,
    pub kind: AssetKind,
    pub id: String,
    pub name: String,
    pub layout: LayoutBody,
    pub style: StyleBody,
}

#[derive(Debug, Clone)]
pub enum AssetDoc {
    Layout(LayoutDoc),
    Style(StyleDoc),
    /// Box：KeyboardDoc 内嵌 layout+style，体积远大于另两个 variant。
    Keyboard(Box<KeyboardDoc>),
}

impl AssetDoc {
    pub fn kind(&self) -> AssetKind {
        match self {
            Self::Layout(_) => AssetKind::Layout,
            Self::Style(_) => AssetKind::Style,
            Self::Keyboard(_) => AssetKind::Keyboard,
        }
    }

    pub fn id(&self) -> &str {
        match self {
            Self::Layout(d) => &d.id,
            Self::Style(d) => &d.id,
            Self::Keyboard(d) => &d.id,
        }
    }

    pub fn name(&self) -> &str {
        match self {
            Self::Layout(d) => &d.name,
            Self::Style(d) => &d.name,
            Self::Keyboard(d) => &d.name,
        }
    }
}

/// 只用于判定“这是不是 v2 资产”。它不拒绝未知字段，真正的严格解析在后一步。
#[derive(Debug, Deserialize)]
struct AssetProbe {
    kind: Option<String>,
}

/// 解析一份 v2 资产。没有 `kind` 时返回 [`AssetError::LegacyFormat`]。
pub fn parse_asset(text: &str, origin: &str) -> Result<AssetDoc, AssetError> {
    // ★ 剥 UTF-8 BOM（EF BB BF）。Windows 记事本 / PowerShell `Set-Content -Encoding UTF8`
    //   都默认写 BOM，而 serde_json 会在第 1 行第 1 列直接报 "expected value"——
    //   用户看到的是"文件明明有效，布局/风格却不出现"，且诊断只有一句看不懂的解析错误。
    //   解析层统一不认 BOM，别让保存工具的默认行为决定资产能不能加载。
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let probe: AssetProbe = serde_json::from_str(text).map_err(|e| AssetError::Parse {
        origin: origin.to_string(),
        message: e.to_string(),
    })?;
    let Some(kind) = probe.kind.as_deref() else {
        return Err(AssetError::LegacyFormat);
    };
    match kind {
        "layout" => serde_json::from_str::<LayoutDoc>(text)
            .map(AssetDoc::Layout)
            .map_err(|e| AssetError::Parse {
                origin: origin.to_string(),
                message: e.to_string(),
            }),
        "style" => serde_json::from_str::<StyleDoc>(text)
            .map(AssetDoc::Style)
            .map_err(|e| AssetError::Parse {
                origin: origin.to_string(),
                message: e.to_string(),
            }),
        "keyboard" => serde_json::from_str::<KeyboardDoc>(text)
            .map(|d| AssetDoc::Keyboard(Box::new(d)))
            .map_err(|e| AssetError::Parse {
                origin: origin.to_string(),
                message: e.to_string(),
            }),
        other => Err(AssetError::Invalid {
            origin: origin.to_string(),
            message: format!("未知 kind `{other}`，只认 layout / style / keyboard"),
        }),
    }
}

/// 静态校验。解析成功不代表可用；颜色、范围、ID 唯一性都在这里。
pub fn validate_asset(asset: &AssetDoc) -> Result<(), Vec<AssetError>> {
    let mut errors = Vec::new();
    match asset {
        AssetDoc::Layout(doc) => {
            check_schema(&doc.id, doc.schema, &mut errors);
            check_id(&doc.id, &doc.id, &mut errors);
            check_name(&doc.id, &doc.name, &mut errors);
            validate_layout_body(&doc.id, &doc.body(), &mut errors);
        }
        AssetDoc::Style(doc) => {
            check_schema(&doc.id, doc.schema, &mut errors);
            check_id(&doc.id, &doc.id, &mut errors);
            check_name(&doc.id, &doc.name, &mut errors);
            validate_style_body(&doc.id, &doc.body(), &mut errors);
        }
        AssetDoc::Keyboard(doc) => {
            check_schema(&doc.id, doc.schema, &mut errors);
            check_id(&doc.id, &doc.id, &mut errors);
            check_name(&doc.id, &doc.name, &mut errors);
            match doc.kind {
                AssetKind::Keyboard => {}
                other => errors.push(AssetError::Invalid {
                    origin: doc.id.clone(),
                    message: format!("bundle 的 kind 必须是 keyboard，读到 {other:?}"),
                }),
            }
            validate_layout_body(&doc.id, &doc.layout, &mut errors);
            validate_style_body(&doc.id, &doc.style, &mut errors);
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors)
    }
}

fn check_schema(origin: &str, schema: u32, errors: &mut Vec<AssetError>) {
    if schema != 1 {
        errors.push(AssetError::Invalid {
            origin: origin.to_string(),
            message: format!("schema 必须是 1，读到 {schema}"),
        });
    }
}

fn check_name(origin: &str, name: &str, errors: &mut Vec<AssetError>) {
    if name.trim().is_empty() {
        errors.push(AssetError::Invalid {
            origin: origin.to_string(),
            message: "name 不能为空".into(),
        });
    }
}

fn check_id(origin: &str, id: &str, errors: &mut Vec<AssetError>) {
    let mut chars = id.chars();
    let Some(first) = chars.next() else {
        errors.push(AssetError::Invalid {
            origin: origin.to_string(),
            message: "id 不能为空".into(),
        });
        return;
    };
    if !first.is_alphanumeric() {
        errors.push(AssetError::Invalid {
            origin: origin.to_string(),
            message: format!("id `{id}` 必须以字母或数字开头"),
        });
    }
    if !chars.all(|c| c.is_alphanumeric() || c == '_' || c == '-') {
        errors.push(AssetError::Invalid {
            origin: origin.to_string(),
            message: format!("id `{id}` 只能含字母、数字、`_`、`-`（字母不限大小写，可用中文）"),
        });
    }
}

fn validate_layout_body(origin: &str, body: &LayoutBody, errors: &mut Vec<AssetError>) {
    // 纯组件布局（如只有一只鼠标的 widget 板）可以没有 rows：widget 在组合期
    // 展开成实际的键，空 rows 是合法的。两者都没有才是真的空布局。
    if body.rows.is_empty() && body.widgets.is_empty() {
        errors.push(AssetError::Invalid {
            origin: origin.to_string(),
            message: "layout 至少要有一行或一个 widget".into(),
        });
        return;
    }
    let mut ids = std::collections::BTreeSet::new();
    for (ri, row) in body.rows.iter().enumerate() {
        if row.keys.is_empty() {
            errors.push(AssetError::Invalid {
                origin: origin.to_string(),
                message: format!("第 {} 行没有键", ri + 1),
            });
            continue;
        }
        for (ki, key) in row.keys.iter().enumerate() {
            let where_ = format!("第 {} 行第 {} 个键", ri + 1, ki + 1);
            if key.code.trim().is_empty() {
                errors.push(AssetError::Invalid {
                    origin: origin.to_string(),
                    message: format!("{where_} 的 code 为空"),
                });
            } else if super::layout::parse_code(&key.code).is_none() {
                errors.push(AssetError::Invalid {
                    origin: origin.to_string(),
                    message: format!("{where_} 的 code `{}` 无法解析", key.code),
                });
            }
            if key.w <= 0.0 || !key.w.is_finite() {
                errors.push(AssetError::Invalid {
                    origin: origin.to_string(),
                    message: format!("{where_} 的 w 必须大于 0"),
                });
            }
            if key.h <= 0.0 || !key.h.is_finite() {
                errors.push(AssetError::Invalid {
                    origin: origin.to_string(),
                    message: format!("{where_} 的 h 必须大于 0"),
                });
            }
            if key.pad < 0.0 || !key.pad.is_finite() {
                errors.push(AssetError::Invalid {
                    origin: origin.to_string(),
                    message: format!("{where_} 的 pad 不能为负"),
                });
            }
            if let Some(radius) = key.radius {
                if radius < 0.0 || !radius.is_finite() {
                    errors.push(AssetError::Invalid {
                        origin: origin.to_string(),
                        message: format!("{where_} 的 radius 不能为负"),
                    });
                }
            }
            if let Some(role) = &key.role {
                check_role(origin, role, &where_, errors);
            }
            check_poly(origin, key.poly.as_ref(), &where_, errors);
            check_path(origin, key.path.as_ref(), &where_, errors);
            if let Some([ax, ay]) = key.at {
                if !ax.is_finite() || !ay.is_finite() {
                    errors.push(AssetError::Invalid {
                        origin: origin.to_string(),
                        message: format!("{where_} 的 at 坐标必须是有限数"),
                    });
                }
            }
            let id = key.effective_id();
            if !ids.insert(id.to_string()) {
                errors.push(AssetError::Invalid {
                    origin: origin.to_string(),
                    message: format!("键 id `{id}` 重复；重复 code 时必须显式写 id"),
                });
            }
        }
    }
    if let Some(bd) = &body.backdrop {
        if bd.w <= 0.0 || !bd.w.is_finite() || bd.h <= 0.0 || !bd.h.is_finite() {
            errors.push(AssetError::Invalid {
                origin: origin.to_string(),
                message: "backdrop 的 w/h 必须大于 0".into(),
            });
        }
        if !bd.x.is_finite() || !bd.y.is_finite() || !bd.radius.is_finite() || bd.radius < 0.0 {
            errors.push(AssetError::Invalid {
                origin: origin.to_string(),
                message: "backdrop 的坐标/圆角必须有限且圆角非负".into(),
            });
        }
        if let Some(role) = &bd.role {
            check_role(origin, role, "backdrop", errors);
        }
        check_poly(origin, bd.poly.as_ref(), "backdrop", errors);
        check_path(origin, bd.path.as_ref(), "backdrop", errors);
    }
    for (i, w) in body.widgets.iter().enumerate() {
        let where_ = format!("第 {} 个 widget", i + 1);
        if w.kind != "mouse" {
            errors.push(AssetError::Invalid {
                origin: origin.to_string(),
                message: format!("{where_} 的 kind `{}` 未知；目前只支持 mouse", w.kind),
            });
        }
        if !w.at[0].is_finite() || !w.at[1].is_finite() {
            errors.push(AssetError::Invalid {
                origin: origin.to_string(),
                message: format!("{where_} 的 at 必须是有限数"),
            });
        }
        if w.w <= 0.0 || !w.w.is_finite() || w.h <= 0.0 || !w.h.is_finite() {
            errors.push(AssetError::Invalid {
                origin: origin.to_string(),
                message: format!("{where_} 的 w/h 必须大于 0"),
            });
        }
        if let Some(t) = w.taper {
            if !(0.0..=1.0).contains(&t) || !t.is_finite() {
                errors.push(AssetError::Invalid {
                    origin: origin.to_string(),
                    message: format!("{where_} 的 taper 必须在 0..1"),
                });
            }
        }
        for (name, v) in [("wheel_w", w.wheel_w), ("wheel_h", w.wheel_h)] {
            if let Some(v) = v {
                if !(0.01..=0.9).contains(&v) || !v.is_finite() {
                    errors.push(AssetError::Invalid {
                        origin: origin.to_string(),
                        message: format!("{where_} 的 {name} 必须在 0.01..0.9"),
                    });
                }
            }
        }
        if let Some(r) = w.button_round {
            if !(0.05..=0.45).contains(&r) || !r.is_finite() {
                errors.push(AssetError::Invalid {
                    origin: origin.to_string(),
                    message: format!("{where_} 的 button_round 必须在 0.05..0.45"),
                });
            }
        }
        if let Some(d) = &w.direction {
            if !matches!(d.as_str(), "dot" | "arrow" | "none") {
                errors.push(AssetError::Invalid {
                    origin: origin.to_string(),
                    message: format!("{where_} 的 direction 只能是 dot/arrow/none"),
                });
            }
        }
    }
    if let Some(ind) = &body.indicator {
        if !ind.at[0].is_finite() || !ind.at[1].is_finite() {
            errors.push(AssetError::Invalid {
                origin: origin.to_string(),
                message: "indicator 的 at 坐标必须是有限数".into(),
            });
        }
        if ind.size <= 0.0 || !ind.size.is_finite() {
            errors.push(AssetError::Invalid {
                origin: origin.to_string(),
                message: "indicator 的 size 必须大于 0".into(),
            });
        }
        if !matches!(ind.style.as_str(), "dot" | "arrow" | "none") {
            errors.push(AssetError::Invalid {
                origin: origin.to_string(),
                message: "indicator 的 style 只能是 dot/arrow/none".into(),
            });
        }
        if let Some(role) = &ind.role {
            check_role(origin, role, "indicator", errors);
        }
    }
}

fn validate_style_body(origin: &str, body: &StyleBody, errors: &mut Vec<AssetError>) {
    validate_tokens(origin, &body.tokens, errors);
    validate_overall(origin, body.overall.as_deref(), errors);
    for (role, layer) in &body.roles {
        check_role(origin, role, "roles 的 key", errors);
        for (state, paint) in [
            ("idle", &layer.idle),
            ("pressed", &layer.pressed),
            ("locked", &layer.locked),
        ] {
            if let Some(paint) = paint {
                validate_paint(origin, &format!("roles.{role}.{state}"), paint, errors);
            }
        }
    }
    for (state, paint) in &body.states {
        if state != "pressed" && state != "locked" {
            errors.push(AssetError::Invalid {
                origin: origin.to_string(),
                message: format!("未知状态 `{state}`；只认 pressed / locked"),
            });
        }
        validate_paint(origin, &format!("states.{state}"), paint, errors);
    }
}

fn validate_overall(origin: &str, fields: Option<&[String]>, errors: &mut Vec<AssetError>) {
    let Some(fields) = fields else {
        return;
    };
    let mut seen = std::collections::BTreeSet::new();
    for field in fields {
        if !is_overall_field(field) {
            errors.push(AssetError::Invalid {
                origin: origin.to_string(),
                message: format!("overall 含未知字段 `{field}`"),
            });
        }
        if !seen.insert(field.as_str()) {
            errors.push(AssetError::Invalid {
                origin: origin.to_string(),
                message: format!("overall 字段 `{field}` 重复"),
            });
        }
    }
}

fn is_overall_field(field: &str) -> bool {
    matches!(
        field,
        "unit"
            | "scale"
            | "depth"
            | "press_sink"
            | "press_hue"
            | "radius"
            | "gap"
            | "font_size"
            | "fill"
            | "text"
            | "border"
            | "side"
            | "press_fill"
            | "press_text"
    )
}

fn validate_tokens(origin: &str, tokens: &StyleTokensDoc, errors: &mut Vec<AssetError>) {
    if let Some(unit) = tokens.unit {
        if unit <= 0.0 || !unit.is_finite() {
            errors.push(AssetError::Invalid {
                origin: origin.to_string(),
                message: "tokens.unit 必须大于 0".into(),
            });
        }
    }
    if let Some(scale) = tokens.scale {
        if scale <= 0.0 || !scale.is_finite() {
            errors.push(AssetError::Invalid {
                origin: origin.to_string(),
                message: "tokens.scale 必须大于 0".into(),
            });
        }
    }
    check_color(origin, "tokens.fill", &tokens.fill, errors);
    check_color(origin, "tokens.text", &tokens.text, errors);
    check_color(origin, "tokens.border", &tokens.border, errors);
    check_color(origin, "tokens.side", &tokens.side, errors);
    check_nonneg(origin, "tokens.radius", tokens.radius, errors);
    check_nonneg(origin, "tokens.gap", tokens.gap, errors);
    check_nonneg(origin, "tokens.depth", tokens.depth, errors);
    check_nonneg(origin, "tokens.press_sink", tokens.press_sink, errors);
    if let Some(h) = tokens.press_hue {
        if !h.is_finite() || !(-180.0..=180.0).contains(&h) {
            errors.push(AssetError::Invalid {
                origin: origin.to_string(),
                message: "tokens.press_hue 必须在 -180..=180（度）".into(),
            });
        }
    }
    if let Some(font) = tokens.font_size {
        if font <= 0.0 || !font.is_finite() {
            errors.push(AssetError::Invalid {
                origin: origin.to_string(),
                message: "tokens.font_size 必须大于 0".into(),
            });
        }
    }
    // 地图图：空串 = 关闭（合法）；非空时必须是能当文件名的相对路径。
    if let Some(m) = &tokens.map_image {
        let m = m.trim();
        if !m.is_empty() {
            if m.contains('\\') || m.contains('/') {
                errors.push(AssetError::Invalid {
                    origin: origin.to_string(),
                    message: "tokens.map_image 写文件名即可，不要带路径分隔符".into(),
                });
            }
            if m.contains("..") {
                errors.push(AssetError::Invalid {
                    origin: origin.to_string(),
                    message: "tokens.map_image 不许含 `..`".into(),
                });
            }
        }
    }
}

fn validate_paint(origin: &str, where_: &str, paint: &StylePaintDoc, errors: &mut Vec<AssetError>) {
    check_color(origin, &format!("{where_}.fill"), &paint.fill, errors);
    check_color(origin, &format!("{where_}.text"), &paint.text, errors);
    check_color(origin, &format!("{where_}.border"), &paint.border, errors);
    check_color(origin, &format!("{where_}.side"), &paint.side, errors);
    check_color(
        origin,
        &format!("{where_}.text_outline"),
        &paint.text_outline,
        errors,
    );
    check_nonneg(origin, &format!("{where_}.radius"), paint.radius, errors);
    check_nonneg(origin, &format!("{where_}.depth"), paint.depth, errors);
    if let Some(img) = &paint.image {
        if img.trim().is_empty() {
            errors.push(AssetError::Invalid {
                origin: origin.to_string(),
                message: format!("{where_}.image 不能为空字符串"),
            });
        }
    }
    if let Some(slice) = &paint.image_slice {
        if slice.len() != 4
            || slice
                .iter()
                .any(|v| !v.is_finite() || *v < 0.0 || *v > 50.0)
        {
            errors.push(AssetError::Invalid {
                origin: origin.to_string(),
                message: format!(
                    "{where_}.image_slice 必须是 [左,上,右,下] 四个 0..50 的百分比（各边占源图宽/高的比例）"
                ),
            });
        }
    }
}

fn check_color(origin: &str, where_: &str, color: &Option<String>, errors: &mut Vec<AssetError>) {
    if let Some(c) = color {
        if Argb::parse_hex(c).is_none() {
            errors.push(AssetError::Invalid {
                origin: origin.to_string(),
                message: format!("{where_} 的颜色 `{c}` 不是 #RRGGBB / #RRGGBBAA"),
            });
        }
    }
}

fn check_nonneg(origin: &str, where_: &str, value: Option<f32>, errors: &mut Vec<AssetError>) {
    if let Some(v) = value {
        if v < 0.0 || !v.is_finite() {
            errors.push(AssetError::Invalid {
                origin: origin.to_string(),
                message: format!("{where_} 不能为负"),
            });
        }
    }
}

/// 校验多边形顶点：至少 3 点、坐标有限、落在 0..1。
fn check_poly(
    origin: &str,
    poly: Option<&Vec<[f32; 2]>>,
    where_: &str,
    errors: &mut Vec<AssetError>,
) {
    let Some(poly) = poly else {
        return;
    };
    if poly.len() < 3 {
        errors.push(AssetError::Invalid {
            origin: origin.to_string(),
            message: format!("{where_} 的 poly 至少要 3 个顶点"),
        });
        return;
    }
    for [x, y] in poly {
        if !x.is_finite() || !y.is_finite() || *x < 0.0 || *x > 1.0 || *y < 0.0 || *y > 1.0 {
            errors.push(AssetError::Invalid {
                origin: origin.to_string(),
                message: format!("{where_} 的 poly 顶点必须有限且落在 0..1"),
            });
            break;
        }
    }
}

/// path 校验：命令数量、坐标有限、steps 范围，采样后至少 3 点。
/// 坐标允许在 -2..3（控制柄可拖出外接框），采样末尾会归一化回 0..1。
fn check_path(origin: &str, path: Option<&PathDoc>, where_: &str, errors: &mut Vec<AssetError>) {
    let Some(path) = path else {
        return;
    };
    let finite = |p: [f32; 2]| {
        p[0].is_finite()
            && p[1].is_finite()
            && (-2.0..=3.0).contains(&p[0])
            && (-2.0..=3.0).contains(&p[1])
    };
    if !finite(path.start) {
        errors.push(AssetError::Invalid {
            origin: origin.to_string(),
            message: format!("{where_} 的 path.start 必须有限且落在 -2..3"),
        });
    }
    if path.segments.is_empty() {
        errors.push(AssetError::Invalid {
            origin: origin.to_string(),
            message: format!("{where_} 的 path.segments 至少要有一段"),
        });
    }
    if let Some(steps) = path.steps {
        if !(1..=64).contains(&steps) {
            errors.push(AssetError::Invalid {
                origin: origin.to_string(),
                message: format!("{where_} 的 path.steps 必须在 1..64"),
            });
        }
    }
    for seg in &path.segments {
        let pts: Vec<[f32; 2]> = match seg {
            PathSegDoc::Line(p) => vec![*p],
            PathSegDoc::Quad(c, p) => vec![*c, *p],
            PathSegDoc::Close => continue,
        };
        if pts.iter().any(|p| !finite(*p)) {
            errors.push(AssetError::Invalid {
                origin: origin.to_string(),
                message: format!("{where_} 的 path 段坐标必须有限且落在 -2..3"),
            });
            break;
        }
    }
    if sample_path(path).len() < 3 {
        errors.push(AssetError::Invalid {
            origin: origin.to_string(),
            message: format!("{where_} 的 path 采样后不足 3 个顶点"),
        });
    }
}

fn check_role(origin: &str, role: &str, where_: &str, errors: &mut Vec<AssetError>) {
    if role.is_empty()
        || role.split('.').any(|seg| {
            seg.is_empty()
                || !seg
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
        })
    {
        errors.push(AssetError::Invalid {
            origin: origin.to_string(),
            message: format!("{where_} 的角色 `{role}` 不合法"),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layout_json(extra: &str) -> String {
        format!(
            r##"{{
              "schema": 1,
              "kind": "layout",
              "id": "test_layout",
              "name": "Test",
              "rows": [{{"keys":[{{"code":"A","text":"A","role":"key.input.alpha"}}]}}]
              {extra}
            }}"##
        )
    }

    #[test]
    fn new_layout_rejects_unknown_field() {
        let text = layout_json(r#", "style": "dark""#);
        let err = parse_asset(&text, "test.layout.json").expect_err("未知字段必须被拒绝");
        let msg = err.to_string();
        assert!(
            msg.contains("unknown field") || msg.contains("未知字段"),
            "{msg}"
        );
    }

    /// ★ `backdrop`（装饰底盘）与 `at`（绝对定位）是新增能力，必须能解析且校验放行。
    #[test]
    fn backdrop_and_absolute_at_parse() {
        let text = r##"{
          "schema": 1, "kind": "layout", "id": "mouse_test", "name": "M",
          "backdrop": {"x": 0, "y": 0, "w": 3, "h": 4, "radius": 40, "role": "mouse.button.left"},
          "rows": [{"keys": [
            {"code": "MouseLeft", "text": "L", "role": "mouse.button.left",
             "at": [0.1, 0.1], "w": 1.2, "h": 1.4}
          ]}]
        }"##;
        let asset = parse_asset(text, "mouse_test.layout.json").expect("解析应成功");
        validate_asset(&asset).expect("校验应通过");
        let AssetDoc::Layout(l) = asset else {
            panic!("应是布局");
        };
        let bd = l.backdrop.expect("backdrop 应解析出来");
        assert_eq!(bd.radius, 40.0);
        assert_eq!(l.rows[0].keys[0].at, Some([0.1, 0.1]));
    }

    /// ★ `poly`（多边形轮廓）与 `italic`（斜体图例）必须能解析且校验放行。
    #[test]
    fn poly_and_italic_parse() {
        let text = r##"{
          "schema": 1, "kind": "layout", "id": "shape_test", "name": "S",
          "backdrop": {"x": 0, "y": 0, "w": 2, "h": 3, "radius": 0,
                       "role": "mouse.body", "poly": [[0,0],[1,0],[0.9,1],[0.1,1]]},
          "rows": [{"keys": [
            {"code": "q", "text": "Q", "role": "key.input.alpha", "italic": true,
             "poly": [[0.2,0],[1,0],[0.8,1],[0,1]]}
          ]}]
        }"##;
        let asset = parse_asset(text, "shape_test.layout.json").expect("解析应成功");
        validate_asset(&asset).expect("校验应通过");
        let AssetDoc::Layout(l) = asset else {
            panic!("应是布局");
        };
        assert_eq!(l.rows[0].keys[0].italic, Some(true));
        assert_eq!(l.rows[0].keys[0].poly.as_ref().unwrap().len(), 4);
        assert_eq!(l.backdrop.unwrap().poly.unwrap().len(), 4);
    }

    /// ★ 红证：poly 顶点数 < 3 或坐标越界必须被拒。
    #[test]
    fn poly_rejects_bad_vertices() {
        let text = r##"{
          "schema": 1, "kind": "layout", "id": "bad_poly", "name": "B",
          "rows": [{"keys": [
            {"code": "q", "poly": [[0,0],[1,1]]}
          ]}]
        }"##;
        let asset = parse_asset(text, "bad_poly.layout.json").expect("解析应成功");
        let errs = validate_asset(&asset).expect_err("2 顶点必须被拒");
        assert!(
            errs.iter().any(|e| e.to_string().contains("poly")),
            "{errs:?}"
        );

        let text2 = r##"{
          "schema": 1, "kind": "layout", "id": "bad_poly2", "name": "B",
          "rows": [{"keys": [
            {"code": "q", "poly": [[0,0],[1,0],[2,1]]}
          ]}]
        }"##;
        let asset2 = parse_asset(text2, "bad_poly2.layout.json").expect("解析应成功");
        let errs2 = validate_asset(&asset2).expect_err("越界顶点必须被拒");
        assert!(
            errs2.iter().any(|e| e.to_string().contains("poly")),
            "{errs2:?}"
        );
    }

    /// ★ 红证：backdrop 尺寸非法必须被拒（否则会画出一个零尺寸/负尺寸的机身）。
    #[test]
    fn backdrop_rejects_non_positive_size() {
        let text = r##"{
          "schema": 1, "kind": "layout", "id": "bad_mouse", "name": "B",
          "backdrop": {"x": 0, "y": 0, "w": 0, "h": 4, "radius": 10},
          "rows": [{"keys": [{"code": "A", "role": "key.input.alpha"}]}]
        }"##;
        let asset = parse_asset(text, "bad_mouse.layout.json").expect("解析应成功");
        let errs = validate_asset(&asset).expect_err("w=0 必须被拒");
        assert!(
            errs.iter().any(|e| e.to_string().contains("backdrop")),
            "{errs:?}"
        );
    }

    #[test]
    fn style_rejects_unknown_state() {
        let text = r##"{
          "schema": 1,
          "kind": "style",
          "id": "test_style",
          "name": "Test",
          "states": { "typo": { "fill": "#FF0000" } }
        }"##;
        let asset = parse_asset(text, "test.style.json").expect("解析应成功");
        let errs = validate_asset(&asset).expect_err("未知状态必须被拒绝");
        assert!(
            errs.iter().any(|e| e.to_string().contains("未知状态")),
            "{errs:?}"
        );
    }

    /// `image_slice` 是 0..50 的百分比（不是像素）：合法值放行，>50 / 负数 / NaN 拒绝。
    #[test]
    fn style_image_slice_must_be_percentage_0_to_50() {
        let mk = |slice: &str| {
            format!(
                r##"{{
                  "schema": 1, "kind": "style", "id": "skin_pct", "name": "P",
                  "roles": {{ "key": {{ "idle": {{ "fill": "#FF0000", "image": "key.png", "image_slice": {slice} }} }} }}
                }}"##
            )
        };
        let ok = parse_asset(&mk("[20,20,20,20]"), "pct.style.json").expect("百分比应可解析");
        validate_asset(&ok).expect("0..50 百分比应放行");
        let ok_edge = parse_asset(&mk("[0,50,0,50]"), "pct.style.json").expect("边界值应可解析");
        validate_asset(&ok_edge).expect("0 与 50 是合法边界");
        for bad in ["[51,20,20,20]", "[-1,20,20,20]", "[20,20,20]"] {
            let asset =
                parse_asset(&mk(bad), "pct.style.json").expect("解析应成功（校验阶段再拒）");
            let errs = validate_asset(&asset).expect_err("{bad} 越界必须被拒");
            assert!(
                errs.iter().any(|e| e.to_string().contains("image_slice")),
                "{bad}: {errs:?}"
            );
        }
    }

    #[test]
    fn keyboard_bundle_parses_layout_and_style() {
        let text = r##"{
          "schema": 1,
          "kind": "keyboard",
          "id": "fixed_board",
          "name": "Fixed",
          "layout": {
            "rows": [{"keys":[{"code":"A","text":"A","role":"key.input.alpha"}]}]
          },
          "style": {
            "tokens": {"fill":"#111111FF","font_size":14},
            "roles": {"key.input": {"idle": {"fill":"#222222FF"}}},
            "states": {"pressed": {"fill":"#333333FF"}}
          }
        }"##;
        let asset = parse_asset(text, "fixed.keyboard.json").expect("bundle 应能解析");
        validate_asset(&asset).expect("bundle 应通过校验");
        match asset {
            AssetDoc::Keyboard(doc) => {
                assert_eq!(doc.id, "fixed_board");
                assert_eq!(doc.layout.rows.len(), 1);
                assert!(doc.style.roles.contains_key("key.input"));
            }
            other => panic!("应是 bundle，实际 {:?}", other.kind()),
        }
    }

    #[test]
    fn duplicate_effective_key_id_is_rejected() {
        let text = r##"{
          "schema": 1,
          "kind": "layout",
          "id": "dup_keys",
          "name": "Dup",
          "rows": [
            {"keys":[{"code":"A","text":"A"}]},
            {"keys":[{"code":"A","text":"A"}]}
          ]
        }"##;
        let asset = parse_asset(text, "dup.layout.json").expect("解析应成功");
        let errs = validate_asset(&asset).expect_err("重复键 id 必须被拒绝");
        assert!(
            errs.iter()
                .any(|e| e.to_string().contains("键 id `A` 重复")),
            "{errs:?}"
        );
    }

    /// 参数化鼠标组件：合法参数通过、顶点不在 JSON 里。
    #[test]
    fn widget_mouse_accepts_params() {
        let asset = parse_asset(
            r#"{"schema":1,"kind":"layout","id":"b","name":"B","rows":[
              {"keys":[{"code":"A"}]}],
              "widgets":[{"kind":"mouse","at":[8,0],"w":3.6,"h":3.0,
                "taper":0.5,"wheel_w":0.14,"wheel_h":0.44,"button_round":0.3}]}"#,
            "b.layout.json",
        )
        .expect("解析应成功");
        assert!(validate_asset(&asset).is_ok(), "合法 widget 应通过");
        let AssetDoc::Layout(doc) = asset else {
            panic!("应是 layout")
        };
        let body = doc.body();
        assert_eq!(body.widgets.len(), 1);
        assert_eq!(body.widgets[0].kind, "mouse");
    }

    /// ★ 2026-11-22：独立 indicator 让纯 poly 布局（编辑器导出物）也能带方向提示。
    #[test]
    fn indicator_accepts_valid_and_rejects_bad() {
        let good = r#"{"schema":1,"kind":"layout","id":"b","name":"B",
          "rows":[{"keys":[{"code":"A","poly":[[0,0],[1,0],[1,1]]}]}],
          "indicator":{"at":[3,5],"size":2.5,"style":"dot"}}"#;
        let asset = parse_asset(good, "b.layout.json").expect("解析应成功");
        assert!(validate_asset(&asset).is_ok(), "合法 indicator 应通过");
        let AssetDoc::Layout(doc) = asset else {
            panic!("应是 layout")
        };
        let ind = doc.body().indicator.expect("应有独立指示器");
        assert_eq!(ind.at, [3.0, 5.0]);
        assert_eq!(ind.size, 2.5);
        assert_eq!(ind.style, "dot");

        for (label, ind) in [
            ("非法 style", r#"{"at":[0,0],"size":1,"style":"circle"}"#),
            ("零尺寸", r#"{"at":[0,0],"size":0,"style":"dot"}"#),
            ("未知字段", r#"{"at":[0,0],"size":1,"style":"dot","x":1}"#),
        ] {
            let text = format!(
                r#"{{"schema":1,"kind":"layout","id":"b","name":"B","rows":[{{"keys":[{{"code":"A"}}]}}],"indicator":{ind}}}"#
            );
            let rejected = match parse_asset(&text, "b.layout.json") {
                Ok(asset) => validate_asset(&asset).is_err(),
                Err(_) => true, // deny_unknown_fields 在解析期就拒绝，也算拒绝
            };
            assert!(rejected, "{label}：应被解析或校验拒绝");
        }
    }

    /// ★ 未知 kind / 越界参数必须被拒（避免布局器写出死配置）。
    #[test]
    fn widget_rejects_bad_params() {
        for (label, widget) in [
            ("未知 kind", r#"{"kind":"keyboard","at":[0,0],"w":3,"h":3}"#),
            ("负尺寸", r#"{"kind":"mouse","at":[0,0],"w":-1,"h":3}"#),
            (
                "taper 越界",
                r#"{"kind":"mouse","at":[0,0],"w":3,"h":3,"taper":2}"#,
            ),
            (
                "圆角越界",
                r#"{"kind":"mouse","at":[0,0],"w":3,"h":3,"button_round":0.9}"#,
            ),
        ] {
            let text = format!(
                r#"{{"schema":1,"kind":"layout","id":"b","name":"B","rows":[
                  {{"keys":[{{"code":"A"}}]}}],"widgets":[{widget}]}}"#
            );
            let asset = parse_asset(&text, "b.layout.json").expect("解析应成功");
            let errs = validate_asset(&asset).expect_err(&format!("{label} 应被拒"));
            assert!(!errs.is_empty(), "{label} 无一报错");
        }
    }

    /// ★ L/Q 路径：解析、二次贝塞尔中点、归一化。
    #[test]
    fn path_parses_and_samples_quad() {
        let text = r#"{"schema":1,"kind":"layout","id":"b","name":"B",
          "rows":[{"keys":[{"code":"A","path":{
            "start":[0,0],
            "segments":[["Q",0.5,1.0,1.0,0.0],["L",1.0,1.0],["Z"]],
            "steps":4
          }}]}]}"#;
        let asset = parse_asset(text, "b.layout.json").expect("解析应成功");
        validate_asset(&asset).expect("校验应通过");
        let AssetDoc::Layout(doc) = asset else {
            panic!("应是布局")
        };
        let path = doc.rows[0].keys[0].path.as_ref().unwrap();
        assert_eq!(path.segments.len(), 3);
        let pts = sample_path(path);
        // Q 起点 (0,0)、控制 (0.5,1)、终点 (1,0)：t=0.5 时 y=0.5
        let mid = pts[2];
        assert!((mid.1 - 0.5).abs() < 1e-5, "Q 中点 y 应为 0.5：{}", mid.1);
        assert!(
            (pts.last().unwrap().0 - 1.0).abs() < 1e-5,
            "终点 x 应归一化到 1"
        );
    }

    /// ★ 非法 path 必须被拒：C/A 段、参数数量错、steps 越界。
    #[test]
    fn path_rejects_bad_segments() {
        for (label, segs, steps) in [
            ("三次贝塞尔 C", r#"[["C",0.2,0.2,0.8,0.8,1,1]]"#, "4"),
            ("圆弧 A", r#"[["A",0.5,0.5,0,1,1,1]]"#, "4"),
            ("L 参数不足", r#"[["L",1]]"#, "4"),
            ("Q 参数过多", r#"[["Q",0.2,0.2,0.8,0.8,1,1]]"#, "4"),
            ("steps 越界", r#"[["L",1,1]]"#, "99"),
        ] {
            let text = format!(
                r#"{{"schema":1,"kind":"layout","id":"b","name":"B","rows":[{{"keys":[{{"code":"A","path":{{"start":[0,0],"segments":{segs},"steps":{steps}}}}}]}}]}}"#
            );
            let rejected = match parse_asset(&text, "b.layout.json") {
                Ok(a) => validate_asset(&a).is_err(),
                Err(_) => true,
            };
            assert!(rejected, "{label} 应被解析或校验拒绝");
        }
    }

    /// id = 文件名 + 配置键：允许大写与中文（2026-11-29 用户口径），
    /// 但仍不许路径分隔符、空白与 `_`/`-` 开头（这些会真的弄坏文件名/路径）。
    #[test]
    fn id_allows_uppercase_and_cjk_but_not_path_chars() {
        let ok = |id: &str| {
            let mut errs = Vec::new();
            check_id(id, id, &mut errs);
            errs.is_empty()
        };
        assert!(ok("WASD_游戏"));
        assert!(ok("wasd-2"));
        assert!(ok("A"));
        assert!(!ok("a/b"));
        assert!(!ok("a b"));
        assert!(!ok("_a"));
        assert!(!ok("-a"));
    }

    /// ★ 记事本 / PowerShell 默认写 UTF-8 BOM（EF BB BF）。serde 会在第 1 行第 1 列
    ///   直接报 "expected value"——用户看到的是"文件有效却不出现"。解析层必须剥掉。
    #[test]
    fn utf8_bom_is_stripped_before_parse() {
        let text = format!("\u{feff}{}", layout_json(""));
        let doc = parse_asset(&text, "bom.layout.json").expect("带 BOM 的布局必须能解析");
        assert_eq!(doc.id(), "test_layout");
    }
}
