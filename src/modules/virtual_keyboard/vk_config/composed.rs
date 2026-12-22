//! `VkConfig`：布局 + 风格合成后的**运行时配置**——控件取值、视觉解析与缓存。
//!
//! 资产解析在 `asset` / `registry`；本文件只负责"把一次 catalog 快照变成每帧可用的几何与外观"。

use std::collections::HashMap;
use std::rc::Rc;

use crate::core::color::Argb;
use crate::core::config::{ParamValue, VirtualKeyboardSettings};
use crate::core::geometry::Rect;

use crate::modules::virtual_keyboard::asset::StyleBody;
use crate::modules::virtual_keyboard::composition::{self, VkComposition};
use crate::modules::virtual_keyboard::layout::{self, KeyDef, Layout};
use crate::modules::virtual_keyboard::registry::{load_catalog_cached, AssetSource, VkCatalog};
use crate::modules::virtual_keyboard::skin;
pub use crate::modules::virtual_keyboard::style::StyleState;
use crate::modules::virtual_keyboard::style::{StyleOverrides, StyleResolver};

pub use crate::modules::virtual_keyboard::layout::SchemeEntry;

// 兄弟子模块同属本模块命名空间，glob 互引（未用不告警）。
use super::control::*;
use super::migrate::*;

// ─── 组合后的配置 ───

#[derive(Debug, Clone, Copy)]
pub(crate) struct VkBase {
    key_size: u32,
    opacity: f32,
    highlight: bool,
    scale: f32,
    press_sink: f32,
    /// 键帽描边粗细（逻辑像素）：`settings.border_width`，params `defaults.borderWidth`
    /// 覆盖（values 命中优先）。vk 渲染与桌宠解析链同吃这一个值。
    border_width: f32,
    hue_shift: f32,
}

#[derive(Debug, Clone)]
pub struct VkConfig {
    composition: Rc<VkComposition>,
    resolver: StyleResolver,
    values: HashMap<Bind, ParamValue>,
    base: VkBase,
    controls: Vec<ControlDef>,
}

impl VkConfig {
    pub fn load(settings: &VirtualKeyboardSettings) -> Self {
        let root = crate::core::paths::keyboard_asset_dir();
        let catalog = load_catalog_cached(&root);
        Self::load_with_catalog(settings, &catalog)
    }

    pub fn load_with_catalog(settings: &VirtualKeyboardSettings, catalog: &VkCatalog) -> Self {
        let composition = composition::compose(catalog, settings);
        // 风格/布局重建 = 解析缓存失效：补了皮肤图后切一次风格即可生效。
        skin::clear_resolve_cache();
        let base = VkBase {
            key_size: settings.key_size,
            opacity: settings.opacity,
            highlight: settings.highlight,
            scale: settings.scale,
            press_sink: settings.press_sink,
            border_width: settings.border_width,
            hue_shift: settings.hue_shift,
        };
        let values = saved_values(settings, &composition);
        let mut overrides = StyleOverrides::new();
        if let Some(saved) = settings.style_overrides.get(&composition.style_id) {
            for (path, value) in saved {
                overrides.insert(path.clone(), value.clone());
            }
        }
        for (bind, value) in &values {
            if let Some(path) = bind.style_path() {
                overrides.insert(path, value.clone());
            }
        }
        let resolver = composition.resolver(&overrides);
        let defaults = composition.resolver(&StyleOverrides::new());
        // 地图图**当前是否生效**（含用户覆盖）：地图图接管键帽底面时，角色级皮肤图
        // / 键帽色 / 描边色都是死控件（渲染层 map 优先），面板要让它们退场；
        // 反之用户把地图图关成「无（键帽纯色）」，这些控件要照常回来。
        let map_on = resolver.map_image().is_some();
        let controls = controls_of(catalog, &composition, &defaults, &base, map_on);
        Self {
            composition: Rc::new(composition),
            resolver,
            values,
            base,
            controls,
        }
    }

    pub fn layout(&self) -> &Layout {
        &self.composition.layout
    }

    /// 风格解析器（用户覆盖 + 已保存参数并合并后的**最终查表**）。
    /// 键盘桌宠的键帽配色解析（`keyboard_pet::style`）复用它——与 vk 渲染同一条链，
    /// vk 页调什么（风格 / 覆盖 / 键帽大小滑条）桌宠就看到什么。
    pub fn resolver(&self) -> &StyleResolver {
        &self.resolver
    }

    pub fn composition(&self) -> &VkComposition {
        &self.composition
    }

    pub fn scheme_name(&self) -> &str {
        &self.composition.layout.label
    }

    pub fn scheme_id(&self) -> &str {
        &self.composition.layout_id
    }

    pub fn controls(&self) -> &[ControlDef] {
        &self.controls
    }

    pub fn value_of(&self, c: &ControlDef) -> ParamValue {
        if let Some(v) = self.values.get(&c.bind) {
            return v.clone();
        }
        match c.kind {
            ControlKind::Color => ParamValue::Color(self.color(&c.bind).to_hex_rgba()),
            ControlKind::Bool => c.default.clone(),
            ControlKind::Range { .. } => ParamValue::Float(self.num(&c.bind)),
            ControlKind::Choice { .. } => c.default.clone(),
        }
    }

    pub fn num(&self, b: &Bind) -> f32 {
        if let Some(v) = self.values.get(b).and_then(|v| v.as_f32()) {
            return v;
        }
        match b {
            Bind::KeySize => self.resolver.unit().unwrap_or(self.base.key_size as f32),
            Bind::Gap => self.resolver.gap(),
            Bind::Opacity => self.base.opacity,
            Bind::FontSize => self.resolver.font_size(),
            Bind::CornerRadius => self.resolver.resolve("key", StyleState::Idle).radius,
            // 缩放：全局设置（settings.scale），不再读风格 tokens.scale——
            // 那是按风格存的，会让"切风格缩放跟着变"。面板控件值经 params
            // 的 `defaults.scale` 进 values，命中即返回；没写过用 settings 兜底。
            Bind::Scale => self.base.scale,
            // 整体色相：全局视觉变换，params["defaults.hueShift"] 命中优先。
            Bind::HueShift => self.base.hue_shift,
            // 按下色相偏移：风格 token（tokens.press_hue，含覆盖），未声明 = 0。
            Bind::PressHue => self.resolver.press_hue(),
            // 按下下沉：同样是全局设置（settings.press_sink），跟随真实按压、
            // 与「按键高亮」开关解耦。面板值经 `defaults.pressSink` 进 values，命中即返回。
            Bind::PressSink => self.base.press_sink,
            Bind::BorderWidth => self.base.border_width,
            Bind::StyleRadius(role) => self.resolver.resolve(role, StyleState::Idle).radius,
            Bind::StyleDepth(role) => self.resolver.resolve(role, StyleState::Idle).depth,
            Bind::BaseDepth => self.resolver.resolve("key", StyleState::Idle).depth,
            Bind::KeyRadius(_) => self.resolver.resolve("key", StyleState::Idle).radius,
            // 切片百分比：当前值取 resolver 结果（含覆盖 + style 声明）；未声明 = 0。
            Bind::StyleSliceLeft(role) => self
                .resolver
                .resolve(role, StyleState::Idle)
                .image_slice
                .map(|s| s[0])
                .unwrap_or(0.0),
            Bind::StyleSliceTop(role) => self
                .resolver
                .resolve(role, StyleState::Idle)
                .image_slice
                .map(|s| s[1])
                .unwrap_or(0.0),
            Bind::StyleSliceRight(role) => self
                .resolver
                .resolve(role, StyleState::Idle)
                .image_slice
                .map(|s| s[2])
                .unwrap_or(0.0),
            Bind::StyleSliceBottom(role) => self
                .resolver
                .resolve(role, StyleState::Idle)
                .image_slice
                .map(|s| s[3])
                .unwrap_or(0.0),

            _ => 0.0,
        }
    }

    pub fn color(&self, b: &Bind) -> Argb {
        if let Some(c) = self.values.get(b).and_then(|v| v.as_argb()) {
            return c;
        }
        match b {
            Bind::BaseFill => self.resolver.resolve("key", StyleState::Idle).fill,
            Bind::BaseText => self.resolver.resolve("key", StyleState::Idle).text,
            Bind::BaseBorder => self.resolver.resolve("key", StyleState::Idle).border,
            Bind::BasePress | Bind::PressFill => {
                self.resolver.resolve("key", StyleState::Pressed).fill
            }
            Bind::PressText => self.resolver.resolve("key", StyleState::Pressed).text,
            Bind::StyleFill(role) => self.resolver.resolve(role, StyleState::Idle).fill,
            Bind::StyleText(role) => self.resolver.resolve(role, StyleState::Idle).text,
            Bind::StyleOutline(role) => self
                .resolver
                .resolve(role, StyleState::Idle)
                .text_outline
                .unwrap_or(Argb::TRANSPARENT),
            Bind::StyleBorder(role) => self.resolver.resolve(role, StyleState::Idle).border,
            Bind::StylePress(role) => self.resolver.resolve(role, StyleState::Pressed).fill,
            Bind::StyleSide(role) => self.resolver.resolve(role, StyleState::Idle).side,
            Bind::BaseSide => self.resolver.resolve("key", StyleState::Idle).side,
            _ => Argb::TRANSPARENT,
        }
    }

    pub fn unit(&self) -> f32 {
        self.num(&Bind::KeySize).max(8.0) * self.scale()
    }

    pub fn scale(&self) -> f32 {
        self.num(&Bind::Scale).clamp(0.1, 4.0)
    }

    /// 全局色相偏移（角度，0 = 不改色）。与几何缩放分开，皮肤位图也用它。
    pub(crate) fn hue_shift(&self) -> f32 {
        self.num(&Bind::HueShift).clamp(-180.0, 180.0)
    }

    /// 把整体色相应用到解析后的矢量样式色（显示层变换，不回写配置/覆盖表）。
    fn tinted(
        &self,
        mut st: crate::modules::virtual_keyboard::style::ResolvedStyle,
    ) -> crate::modules::virtual_keyboard::style::ResolvedStyle {
        let h = self.hue_shift();
        if h != 0.0 {
            st.fill = st.fill.rotate_hue(h);
            st.fill_pressed = st.fill_pressed.rotate_hue(h);
            st.text = st.text.rotate_hue(h);
            st.text_outline = st.text_outline.map(|c| c.rotate_hue(h));
            st.border = st.border.rotate_hue(h);
            st.side = st.side.rotate_hue(h);
        }
        st
    }

    pub fn gap(&self) -> f32 {
        (self.resolver.gap() * self.scale()).max(0.0)
    }

    pub fn opacity(&self) -> f32 {
        // 面板的「不透明度」落在 `defaults.opacity`（窗口级参数），
        // 不是配置字段本身；只读 `base` 会让滑条永远无效。
        self.num(&Bind::Opacity).clamp(0.05, 1.0)
    }

    /// 按键高亮开关：面板值（`defaults.highlight`）优先，未写过用配置字段。
    pub fn highlight(&self) -> bool {
        self.values
            .get(&Bind::Highlight)
            .and_then(|v| v.as_bool())
            .unwrap_or(self.base.highlight)
    }

    pub fn font_size(&self) -> f32 {
        (self.resolver.font_size() * self.scale()).max(6.0)
    }

    pub fn corner_radius(&self) -> f32 {
        self.num(&Bind::CornerRadius).max(0.0) * self.scale()
    }

    pub fn wants_wheel(&self) -> bool {
        self.layout().rows.iter().any(|row| {
            row.keys.iter().any(|k| {
                matches!(
                    k.code,
                    crate::core::events::KeyCode::WheelUp | crate::core::events::KeyCode::WheelDown
                )
            })
        })
    }

    pub fn wants_mouse(&self) -> bool {
        self.layout().rows.iter().any(|row| {
            row.keys.iter().any(|k| {
                matches!(
                    k.code,
                    crate::core::events::KeyCode::MouseLeft
                        | crate::core::events::KeyCode::MouseRight
                        | crate::core::events::KeyCode::MouseMiddle
                        | crate::core::events::KeyCode::MouseX1
                        | crate::core::events::KeyCode::MouseX2
                )
            })
        })
    }

    pub fn resolve_style(
        &self,
        kd: &KeyDef,
        state: StyleState,
    ) -> crate::modules::virtual_keyboard::style::ResolvedStyle {
        let mut st = self.resolver.resolve(&kd.role, state);
        if let Some(r) = self
            .values
            .get(&Bind::KeyRadius(kd.id.clone()))
            .and_then(|v| v.as_f32())
        {
            st.radius = r.max(0.0);
        } else if let Some(r) = kd.radius {
            st.radius = r.max(0.0);
        }
        // 整体缩放是**全几何**倍率：键帽/空隙/字号之外，角色圆角与侧壁厚度也一起缩。
        let scale = self.scale();
        st.radius *= scale;
        st.depth *= scale;
        self.tinted(st)
    }

    /// 按角色解析样式（不需要具体键）。装饰底盘这类无键码元素用它取色与圆角。
    ///
    /// 与 [`Self::resolve_style`] 的唯一差别：不吃 `KeyRadius` 覆盖与单键 `radius`
    /// —— 底盘不是一颗键，没有按 id 覆盖的语义。整体缩放照常作用。
    pub fn resolve_role(
        &self,
        role: &str,
        state: StyleState,
    ) -> crate::modules::virtual_keyboard::style::ResolvedStyle {
        let mut st = self.resolver.resolve(role, state);
        let scale = self.scale();
        st.radius *= scale;
        st.depth *= scale;
        self.tinted(st)
    }

    /// 按下下沉幅度（逻辑像素，已含整体缩放）。**全局唯一真值**：
    /// `settings.press_sink`（经 params 覆盖）× 整体缩放，0 = 关闭。
    ///
    /// 起下沉与高亮拆成两个独立反馈：
    /// - 本函数只回答"沉多深"，**何时沉**由调用方按真实按住状态（`KeyOverlay::held`/
    ///   脉冲窗口）判定 —— 按住即沉、松开即弹，不受「按键高亮」开关影响。
    /// - 高亮（按下色/发光/按下图切换）走 `glow`：按住亮、松开灭。
    /// - 鼠标 poly 零件恒 0：异形轮廓不吃皮肤/不写 side depth，只靠变色反馈。
    pub fn press_sink_for(&self, role: &str) -> f32 {
        if role.starts_with("mouse") {
            return 0.0;
        }
        (self.num(&Bind::PressSink) * self.scale()).max(0.0)
    }

    /// 键帽皮肤绘制计划：style 角色 `.idle/.pressed.image` 显式声明且实际文件存在时返回。
    /// 缺声明 / 纯内置回退（无 style 目录）/ 缺图 → None，调用方回退矢量绘制。
    /// **只对矩形键帽调用**：鼠标 poly 零件形状各异，位图拉伸必然走样（用户口径）。
    ///
    /// `shift` 由调用方按真实按住状态算出并传入（与高亮余晖解耦）：按下时整图下压，
    /// 松开即弹；换按下图属于视觉反馈、仍由 `state` 决定用哪张图，两者互不影响。
    pub(crate) fn skin_paint(
        &self,
        role: &str,
        state: StyleState,
        rect: Rect,
        shift: f32,
    ) -> Option<skin::SkinDraw> {
        let pressed_own = style_field_declared(&self.composition.style, role, "pressed", "image");
        let pressed_no_own = state == StyleState::Pressed && !pressed_own;
        let st = self.resolver.resolve(
            role,
            if pressed_no_own {
                StyleState::Idle
            } else {
                state
            },
        );
        let decl = st
            .image
            .filter(|s| !s.trim().is_empty())
            .map(|s| s.trim().to_string())?;
        let slice = st.image_slice;
        let dir = self.composition.style_dir.as_ref()?;
        let path = skin::resolve_skin_path(dir, &self.composition.style_id, &decl)?;
        // ★ 按下反馈 = 按下色相偏移（用户拍板）：普通按下色叠层会遮蔽
        // 图案（P_Panda 实测），改按住时把图案 hue 旋转 tokens.press_hue 度——
        // 图案全貌保留、颜色明显变化；0 = 不偏（只剩几何下压）。与全局「整体色相」
        // 独立：按下 hue = 全局 hue + press_hue（超 ±180 折回一圈内）。普通按下色
        // 叠层路径整体废弃（SkinDraw.tint 已删）。换按下图仍按图表达按下态。
        let hue = self.hue_shift()
            + if state == StyleState::Pressed {
                self.resolver.press_hue()
            } else {
                0.0
            };
        let hue = ((hue + 180.0).rem_euclid(360.0) - 180.0).clamp(-180.0, 180.0);
        skin::paint(&path, slice, rect, shift, hue)
    }

    /// **地图图**绘制计划：style 声明 `tokens.map_image` 时，
    /// 每颗键按自己在**最终屏幕几何**里的位置，从那张整图上切一块当键帽底面。
    ///
    /// 与 [`Self::skin_paint`] 的分工：
    /// - role 级 `image` → 每颗键各有一张图（整图铺满 / 九宫格）；
    /// - `map_image` → **一张图被所有键分割**，各取各的一块。
    ///
    /// 键帽与键帽**之间不画图**（留空、透明），只有键帽本身显示从图上切下来的那块。
    ///
    /// ★ `canvas` 是键帽在屏幕上的**最终**包围盒（含 gap 带来的实际位移），`key_rect`
    /// 是本键的**最终**矩形：整张图按 cover 映射到这个最终画布上，间隔/键帽大小
    /// 一变，图就跟着重新分配（用户第 3 条：不要固定在旧位置）。
    /// ★ `state` 参与色相：按下时叠加 `tokens.press_hue`（按下色相偏移），与
    /// role 级皮肤图同口径（用户第 2 条：地图图此前完全没有按压反馈）。
    /// ★ `radius` 是圆角半径（物理像素）：切出来的位图裁成圆角矩形。
    /// ★ `poly` 是异形轮廓：鼠标剪影件按自己的形状裁（用户要求「按键和鼠标都要有」
    /// 图片——鼠标件也吃地图图）。
    pub(crate) fn map_paint(
        &self,
        key_rect: Rect,
        canvas: skin::MapCanvas,
        shift: f32,
        state: StyleState,
        radius: f32,
        poly: Option<&[(f32, f32)]>,
    ) -> Option<skin::SkinDraw> {
        let decl = self.resolver.map_image()?;
        let dir = self.composition.style_dir.as_ref()?;
        let path = skin::resolve_skin_path(dir, &self.composition.style_id, decl)?;
        let asset = skin::load_asset_for_map(&path)?;
        let src = skin::map_src_for_key(
            canvas, key_rect.x, key_rect.y, key_rect.w, key_rect.h, asset.w, asset.h,
        );
        // ★ 按压反馈 = 按下色相偏移（与 role 级皮肤图同款）：叠色会遮蔽地图纹理，
        // 色相旋转保留图案全貌；0 = 不偏（只剩几何下压）。
        let hue = self.hue_shift()
            + if state == StyleState::Pressed {
                self.resolver.press_hue()
            } else {
                0.0
            };
        let hue = ((hue + 180.0).rem_euclid(360.0) - 180.0).clamp(-180.0, 180.0);
        skin::paint_map(&path, src, key_rect, shift, hue, radius, poly)
    }

    pub fn resolve_label(&self, kd: &KeyDef, shift: bool, caps: bool) -> String {
        let label = layout::legend(kd, shift, caps);
        // 纯空白（如历史版本导出的 text:" "）不算有效图例：回退到按 code 派生的默认字母，
        // 否则键帽会整体空白—— 用户实测旧导出方案不显示字母的根因。
        if !label.trim().is_empty() {
            return label.to_string();
        }
        // ★ **鼠标件默认不给文字**（用户要求：「鼠标的组件不要有
        // 文字，至少我们官方提供的不要有文字，以后用户可以自己添加」）：
        // 鼠标角色没写有效文字时**不回退**到 `default_label`（那会给出
        // "LMB / 滚轮上 / 侧键1" 这类字样），直接空着——用户在自己的布局里写
        // `text` 就显示，不写就没有。
        if kd.role.starts_with("mouse") {
            return String::new();
        }
        crate::modules::virtual_keyboard::defaults::default_label(kd.code).to_string()
    }
}

pub(crate) fn saved_values(
    settings: &VirtualKeyboardSettings,
    composition: &VkComposition,
) -> HashMap<Bind, ParamValue> {
    let mut out = HashMap::new();
    if let Some(saved) = settings.style_overrides.get(&composition.style_id) {
        for (path, value) in saved {
            let Some(bind) = Bind::parse(path) else {
                continue;
            };
            if accepts(&bind, value) {
                out.insert(bind, value.clone());
            }
        }
    }
    let Some(saved) = settings.params.get(&composition.layout_id) else {
        return out;
    };
    for (id, value) in saved {
        let Some(bind) = Bind::parse(id) else {
            continue;
        };
        if accepts(&bind, value) {
            out.insert(bind, value.clone());
        } else {
            log::warn!("虚拟键盘控件 {id} 的值 {value:?} 类型/量程不符，已忽略");
        }
    }
    out
}

pub(crate) fn accepts(bind: &Bind, value: &ParamValue) -> bool {
    if bind.is_color() {
        return matches!(value, ParamValue::Color(c) if Argb::parse_hex(c).is_some());
    }
    if bind.is_switch() {
        return matches!(value, ParamValue::Bool(_));
    }
    if matches!(bind, Bind::StyleSkinImage(_) | Bind::MapImage) {
        return matches!(value, ParamValue::Str(_));
    }
    let (min, max, ..) = bind.preset_range();
    matches!(value, ParamValue::Float(v) if v.is_finite() && *v >= min - 1e-3 && *v <= max + 1e-3)
}

/// 风格是否为某角色/状态**显式声明**了某字段（含父角色前缀继承）。
///
/// 面板只列声明过的字段：用户配置里遗留的 `roles.key.idle.radius` 之类
/// 不该凭空造出一个控件，更不该压住「整体」的同名设置。
pub(crate) fn style_field_declared(body: &StyleBody, role: &str, state: &str, field: &str) -> bool {
    let mut cur = String::new();
    for seg in role.split('.').filter(|s| !s.is_empty()) {
        if !cur.is_empty() {
            cur.push('.');
        }
        cur.push_str(seg);
        let Some(rd) = body.roles.get(&cur) else {
            continue;
        };
        let paint = match state {
            "pressed" => rd.pressed.as_ref(),
            "locked" => rd.locked.as_ref(),
            _ => rd.idle.as_ref(),
        };
        let Some(p) = paint else { continue };
        let hit = match field {
            "fill" => p.fill.is_some(),
            "text" => p.text.is_some(),
            "text_outline" => p.text_outline.is_some(),
            "border" => p.border.is_some(),
            "side" => p.side.is_some(),
            "depth" => p.depth.is_some(),
            "radius" => p.radius.is_some(),
            "image" => p.image.is_some(),
            // 九宫格切片：面板写入的覆盖键是 slice_left/top/right/bottom 四个独立
            // 字段（Bind::StyleSlice*，见 style_path），风格 JSON 里则是数组 image_slice。
            // ★ 这里必须认覆盖键的四个名字（审查 BUG-1）：白名单漏它们会让
            // 孤儿清理把用户调过的切边覆盖当"风格未声明的失效字段"删掉，重启即丢。
            "image_slice" | "slice_left" | "slice_top" | "slice_right" | "slice_bottom" => {
                p.image_slice.is_some()
            }

            _ => false,
        };
        if hit {
            return true;
        }
    }
    false
}

/// 角色级**皮肤图**相关字段（皮肤图 + 四行九宫格切边）。
///
/// 这几个字段只在「皮肤图」控件存在时才有意义；地图图生效时它们是死设置
/// （渲染层 map 优先于 skin），面板与孤儿清理都按"地图图开着 → 这几个字段作废"处理。
pub(crate) fn is_skin_picker_field(field: &str) -> bool {
    matches!(
        field,
        "image" | "slice_left" | "slice_top" | "slice_right" | "slice_bottom"
    )
}

/// 孤儿清理判定"这条角色覆盖还算不算有效字段"。
///
/// 皮肤图 / 九宫格切边是特例（`controls_of` 的控件生成条件）：面板只要在该风格
/// 目录里发现 PNG/SVG 就会生成「皮肤图 + 四行切边」控件，即使风格 JSON 没有
/// 声明 `image`。若这里只认 JSON 声明，用户选的图 / 调过的切边会在下次启动被
/// 当"失效覆盖"删掉（审查 BUG-1 衍生项）。故对这四个字段，声明为
/// 假时再查一次该风格目录是否真有皮肤图——与控件生成条件对齐。
pub(crate) fn style_field_is_live(
    catalog: &VkCatalog,
    body: &StyleBody,
    style_id: &str,
    role: &str,
    state: &str,
    field: &str,
) -> bool {
    if style_field_declared(body, role, state, field) {
        return true;
    }
    let is_skin = is_skin_picker_field(field);
    if !is_skin || state != "idle" {
        return false;
    }
    // 从风格条目来源推导 style_dir（与 composition.rs 同款：JSON 文件的父目录），
    // 再列同名子文件夹 + styles 根的皮肤图。内置风格无磁盘目录 → 无图 → 不保留。
    let style_dir = catalog.style(style_id).and_then(|e| match &e.source {
        AssetSource::Disk(p) | AssetSource::Legacy(p) => p.parent().map(|p| p.to_path_buf()),
        AssetSource::Builtin => None,
    });
    style_dir
        .map(|dir| !list_skin_pngs(&dir, style_id).is_empty())
        .unwrap_or(false)
}

/// 风格**声明**的九宫格切片（沿 role 前缀继承链取第一个，无声明 = 全 0）。
///
/// ★ 控件 default 必须用这个静态声明值，不能用 `defaults.resolve()`（含用户覆盖）：
/// 面板对账只写"与 default 不同"的项，若 default 随覆盖一起变（拖到 20 → default
/// 也变 20），下一帧 `cur==default` 就把覆盖当"回到默认"删除 → 重启后归 0
/// （用户实测切边丢失的真凶）。颜色控件没这问题是因为它们的 default
/// 取自 `body.tokens` 静态声明，与此处同口径。
pub(crate) fn declared_slice(
    body: &crate::modules::virtual_keyboard::asset::StyleBody,
    role: &str,
) -> [f32; 4] {
    let mut cur = String::new();
    for seg in role.split('.').filter(|s| !s.is_empty()) {
        if !cur.is_empty() {
            cur.push('.');
        }
        cur.push_str(seg);
        if let Some(rd) = body.roles.get(&cur) {
            if let Some(s) = rd.idle.as_ref().and_then(|p| p.image_slice.as_ref()) {
                if s.len() == 4 {
                    return [s[0], s[1], s[2], s[3]];
                }
            }
        }
    }
    [0.0; 4]
}

pub(crate) fn controls_of(
    catalog: &VkCatalog,
    composition: &VkComposition,
    defaults: &StyleResolver,
    base: &VkBase,
    map_on: bool,
) -> Vec<ControlDef> {
    let mut out = Vec::new();

    // ★ style 与 layout 分离：面板只由风格决定。当前布局缺某类零件不是隐藏
    // 调整入口的理由——换一套布局就能用到的参数，应该在任何布局下都可改。

    // 全局卡「风格/位置/窗口」：风格选择由面板固定行负责；这里放所有与布局、风格无关的
    // 全局行为项 —— 按键高亮、按下下沉、不透明度、缩放（用户拍板：高亮是开关、
    // 下沉是深度，两个独立反馈共用这一个全局卡；行序也按用户口径）。缩放/下沉不依赖风格
    // `overall` 声明，任何风格都恒定可见（见 overall_bind）。
    for bind in [
        Bind::Highlight,
        Bind::PressSink,
        Bind::Opacity,
        Bind::Scale,
        Bind::HueShift,
    ] {
        let default = match bind {
            Bind::Opacity => ParamValue::Float(base.opacity),
            Bind::Highlight => ParamValue::Bool(base.highlight),
            _ => control_default(&bind, &composition.style, defaults, base),
        };
        out.push(ControlDef::new(bind, String::new(), default));
    }

    // 「整体」组：条目**由风格文件声明**（`overall` 数组，顺序即面板顺序）。
    // 没写 `overall` 的旧风格按旧行为推导，避免旧资产突然少一半控件。
    let roles = composition::roles_of(catalog, composition);
    let overall_fields = composition
        .style
        .overall
        .clone()
        .unwrap_or_else(|| legacy_overall_fields(&composition.style, roles.is_empty()));
    // ★ 整体项只在**没有被角色级同名设置盖住**时才列。否则用户在整体调了没反应，
    // 正是"参数无效"的来源。角色声明过的颜色/圆角/侧壁/按下，整体那一项一律不出现在面板。
    let role_declares = |field: &str, state: &str| -> bool {
        roles.iter().any(|r| {
            composition
                .style
                .roles
                .get(r)
                .and_then(|doc| match state {
                    "pressed" => doc.pressed.as_ref(),
                    _ => doc.idle.as_ref(),
                })
                .is_some_and(|p| match field {
                    "fill" => p.fill.is_some(),
                    "text" => p.text.is_some(),
                    "border" => p.border.is_some(),
                    "side" => p.side.is_some(),
                    "depth" => p.depth.is_some(),
                    "radius" => p.radius.is_some(),
                    _ => false,
                })
        })
    };
    for field in &overall_fields {
        let shadowed = match field.as_str() {
            "fill" | "text" | "border" | "side" | "depth" | "radius" => {
                role_declares(field, "idle")
            }
            "press_fill" | "press_text" => role_declares("fill", "pressed"),
            _ => false,
        };
        // 侧壁厚度只有在真有侧壁色时才画得出来（渲染层 side.a()==0 直接跳过）。
        // 出厂/双色这类平面风格没有 side，列"侧壁厚度"就是纯摆设。
        let no_side = field == "depth" && defaults.resolve("key", StyleState::Idle).side.a() == 0;
        if shadowed || no_side {
            continue;
        }
        let Some(bind) = overall_bind(field) else {
            continue;
        };
        let default = control_default(&bind, &composition.style, defaults, base);
        out.push(ControlDef::new(bind, String::new(), default));
    }
    // ★ 键帽描边粗细（2026-12-15 用户拍板全局化）：无条件出现在「整体」组卡
    // （owner 推断兜底 Overall），不随风格 overall 声明增减——它是 vk 矢量键帽与
    // 键盘桌宠同吃的一个全局值，不是风格 tokens 的一部分。
    out.push(ControlDef::new(
        Bind::BorderWidth,
        String::new(),
        ParamValue::Float(base.border_width),
    ));

    // ★ 图片：style 级 `tokens.map_image` —— 一张整图当虚拟画布，
    // 每颗键按自己在**最终几何**里的位置从图上切一块当底面（键与键之间留空、透明）。
    // 出在「整体」卡里（不分角色）：整张图是**所有键共用**的一张，天然是全局项。
    // ★ 只在**声明了地图图的风格**里出（用户实测修）：否则「图片」和
    // 「皮肤图」两个下拉会列出同一批文件（用户选了「皮肤图」那张图却毫无变化——
    // 地图风格里 map 优先于 skin，角色皮肤图根本不吃），摆两个指向同一批文件的
    // 下拉就是骗人。地图风格里角色皮肤图退场（见下），只留这一个入口。
    // ★ 行名改「图片」（用户第 1 条）：面板上「地图图」太绕，
    // 而它就是"这张图片"——行名直说，不带实现术语。
    {
        let declared = composition
            .style
            .tokens
            .map_image
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .is_some();
        if declared {
            let pngs = composition
                .style_dir
                .as_ref()
                .map(|d| list_skin_pngs(d, &composition.style_id))
                .unwrap_or_default();
            let mut options = vec!["无（键帽纯色）".to_string()];
            options.extend(pngs);
            let current = defaults.map_image().unwrap_or_default().to_string();
            // 风格声明的图不在盘上也留着选项，别让它悄悄消失。
            if !current.is_empty() && !options.contains(&current) {
                options.push(current.clone());
            }
            out.push(ControlDef::with_choices(
                Bind::MapImage,
                "图片".to_string(),
                ParamValue::Str(current),
                options,
            ));
        }
    }

    // 角色组：只列风格**显式声明**、且渲染上真会用到的字段。
    // ★ 用户配置里遗留的字段覆盖不算声明：否则「整体 · 圆角」会被
    // `roles.key.idle.radius` 压住，用户调整体却看不到任何变化。
    // ★ 鼠标是 poly 异形轮廓、没有图例：文字色/侧壁色/侧壁厚度/圆角即使声明也不画，
    // 列出来只会让人以为"调了没反应"。
    for role in roles {
        let is_mouse = role.starts_with("mouse");
        let declared = |state: &str, field: &str| {
            style_field_declared(&composition.style, &role, state, field)
        };
        let mut colors: Vec<(Bind, &str)> = Vec::new();
        // ★ 三类外观来源的**接管关系**（用户第 4/5 条 + 补充）：
        // · role 级皮肤图（每键各一张、整图拉伸）：接管键帽底面 → 键帽色/按下色/描边色
        // 全退场（皮肤就是外观；颜色只在缺图回退时由 style 文件兜底，不进面板）。
        // · 地图图（一张整图被所有键分割）：接管**键帽底面**（矩形键与鼠标组件都算）
        // → 键帽色/按下色退场（底面归图；按下反馈走色相偏移），但**描边色保留**
        // ——描边画在图之上，是真描边（用户第 4 条：地图方案也要有按键描边与圆角）。
        // ★ 鼠标的键帽色仍保留：地图图只接管鼠标的**按键组件**，机身（backdrop）
        // 仍是矢量绘制，机身的底色由这个控件调——鼠标卡因此不是空卡。
        // · 鼠标造型件（poly）：**吃地图图**（用户：「按键和鼠标都要有」），
        // 按自己的轮廓裁形；但机身不吃图。
        //
        // `map_on` 由调用方按**当前有效值**算好（含用户覆盖）：风格声明了地图图
        // 不代表此刻开着——用户在「整体 · 图片」选了「无（键帽纯色）」就是关掉了。
        let bitmap_on = declared("idle", "image");
        // 地图图接管底面：矩形键帽（键帽色被盖住）；鼠标组件（键帽色留给机身）。
        let map_covers_cap = map_on && !is_mouse;
        // 文字描边色：吃位图的按键卡才有（图不是纯色，单色文字会被吞）。
        let skin_on = bitmap_on || map_on;
        if declared("idle", "fill") && !bitmap_on && !map_covers_cap {
            colors.push((Bind::StyleFill(role.clone()), "键帽色"));
        }
        if declared("pressed", "fill") && !bitmap_on && !map_on {
            colors.push((Bind::StylePress(role.clone()), "按下色"));
        }
        if declared("idle", "border") && !bitmap_on {
            colors.push((Bind::StyleBorder(role.clone()), "描边色"));
        }
        if !is_mouse && declared("idle", "text") {
            colors.push((Bind::StyleText(role.clone()), "文字色"));
        }
        // 描边色只在吃皮肤的按键卡上出现（矢量键帽没有可分离的背景图案）；与「文字色」
        // 同卡、紧跟其后，按用户要求每个按键子组各一行。默认黑色（见 style.rs resolve）；
        // 全透明 = 关闭，宽度固定 1px 不进面板。
        if !is_mouse && skin_on && (declared("idle", "text") || declared("idle", "text_outline")) {
            colors.push((Bind::StyleOutline(role.clone()), "文字描边色"));
        }
        for (bind, suffix) in colors {
            let default = color_of(defaults, &bind).to_hex_rgba();
            out.push(ControlDef::new(
                bind,
                suffix.to_string(),
                ParamValue::Color(default),
            ));
        }
        // ★ skin image picker (): only on the 「按键」card; options =
        // PNGs in styles/<style_id>/ + 无（矢量绘制）. Hidden entirely when the
        // folder has no images and the style declares none (no dead controls).
        // Mouse stays vector-only: poly silhouettes cannot take a stretched image.
        // ★ 地图图生效时**整个不出现**（用户实测修）：地图图优先级高于角色
        // 皮肤图，这个下拉在地图风格里选了也没用——摆出来就是骗人的控件。用户想换整图
        // 请用「整体 · 图片」；这里只保留「图片关掉」时的角色级皮肤图。
        if role == "key" && !map_on {
            let pngs = composition
                .style_dir
                .as_ref()
                .map(|d| list_skin_pngs(d, &composition.style_id))
                .unwrap_or_default();
            if !pngs.is_empty() || declared("idle", "image") {
                let mut options = vec!["无（矢量绘制）".to_string()];
                options.extend(pngs);
                let current = defaults
                    .resolve(&role, StyleState::Idle)
                    .image
                    .unwrap_or_default()
                    .trim()
                    .to_string();
                // a style-declared image missing on disk stays selectable
                if !current.is_empty() && !options.contains(&current) {
                    options.push(current.clone());
                }
                out.push(ControlDef::with_choices(
                    Bind::StyleSkinImage(role.clone()),
                    "皮肤图".to_string(),
                    ParamValue::Str(current),
                    options,
                ));
                // 九宫格切片四行（A 方案）：跟皮肤图同条件生成，default = **风格声明值**
                // （未声明 = 0 = 整图拉伸），绝不用 resolve() 的含覆盖值（否则覆盖
                // 一生效 default 就追平、对账把覆盖删掉，重启归 0 —— 见 declared_slice）。
                let cur_slice = declared_slice(&composition.style, &role);
                for (bind, label, v) in [
                    (Bind::StyleSliceLeft(role.clone()), "左切边", cur_slice[0]),
                    (Bind::StyleSliceTop(role.clone()), "上切边", cur_slice[1]),
                    (Bind::StyleSliceRight(role.clone()), "右切边", cur_slice[2]),
                    (Bind::StyleSliceBottom(role.clone()), "下切边", cur_slice[3]),
                ] {
                    out.push(ControlDef::new(
                        bind,
                        label.to_string(),
                        ParamValue::Float(v),
                    ));
                }
            }
        }
        if !is_mouse {
            // 侧壁色/厚度：风格声明了且解析出的 side 不透明才画得出来。
            let resolved = defaults.resolve(&role, StyleState::Idle);
            if declared("idle", "side") && resolved.side.a() > 0 {
                out.push(ControlDef::new(
                    Bind::StyleSide(role.clone()),
                    "侧壁色".to_string(),
                    ParamValue::Color(resolved.side.to_hex_rgba()),
                ));
                out.push(ControlDef::new(
                    Bind::StyleDepth(role.clone()),
                    "侧壁厚度".to_string(),
                    ParamValue::Float(resolved.depth),
                ));
            }
            if declared("idle", "radius") {
                out.push(ControlDef::new(
                    Bind::StyleRadius(role.clone()),
                    "圆角".to_string(),
                    ParamValue::Float(resolved.radius),
                ));
            }
        }
    }

    for c in &mut out {
        if c.label.is_empty() {
            c.label = c.bind.default_label();
        }
    }
    out
}

pub(crate) fn overall_bind(field: &str) -> Option<Bind> {
    Some(match field {
        "unit" => Bind::KeySize,
        // "scale" 不在这里：缩放是全几何全局项，由全局卡无条件生成（见 controls_of）。
        "depth" => Bind::BaseDepth,
        // "press_sink" 不在这里：按下下沉是全局项，由全局卡无条件生成（见 controls_of）。
        "radius" => Bind::CornerRadius,
        "gap" => Bind::Gap,
        "press_hue" => Bind::PressHue,
        "font_size" => Bind::FontSize,
        "fill" => Bind::BaseFill,
        "text" => Bind::BaseText,
        "border" => Bind::BaseBorder,
        "side" => Bind::BaseSide,
        "press_fill" => Bind::PressFill,
        "press_text" => Bind::PressText,
        _ => return None,
    })
}

/// 没有 `overall` 声明的旧风格：沿用改造前的推导规则。
pub(crate) fn legacy_overall_fields(style: &StyleBody, no_roles: bool) -> Vec<String> {
    let t = &style.tokens;
    // scale 不在此列：全局项，由全局卡无条件生成。
    let mut out = vec!["unit".to_string()];
    for (present, field) in [
        (t.depth.is_some(), "depth"),
        (t.radius.is_some(), "radius"),
        (t.gap.is_some(), "gap"),
        (t.font_size.is_some(), "font_size"),
    ] {
        if present {
            out.push(field.to_string());
        }
    }
    if no_roles {
        for (present, field) in [
            (t.fill.is_some(), "fill"),
            (t.text.is_some(), "text"),
            (t.border.is_some(), "border"),
        ] {
            if present {
                out.push(field.to_string());
            }
        }
        if let Some(pressed) = style.states.get("pressed") {
            for (present, field) in [
                (pressed.fill.is_some(), "press_fill"),
                (pressed.text.is_some(), "press_text"),
            ] {
                if present {
                    out.push(field.to_string());
                }
            }
        }
    }
    out
}

pub(crate) fn control_default(
    bind: &Bind,
    body: &StyleBody,
    resolver: &StyleResolver,
    base: &VkBase,
) -> ParamValue {
    // 「整体」控件显示 tokens/states 的原始值，不能被某个角色的同名覆盖带偏。
    // 否则用户看到的是角色值，拖动写的却是 tokens，自然"调了没反应"。
    let parsed = |s: Option<&String>| s.and_then(|x| Argb::parse_hex(x));
    match bind {
        Bind::KeySize => ParamValue::Float(resolver.unit().unwrap_or(base.key_size as f32)),
        Bind::Highlight => ParamValue::Bool(base.highlight),
        Bind::Scale => ParamValue::Float(base.scale),
        Bind::HueShift => ParamValue::Float(base.hue_shift),
        Bind::Gap => ParamValue::Float(resolver.gap()),
        Bind::FontSize => ParamValue::Float(resolver.font_size()),
        Bind::BaseDepth => ParamValue::Float(
            body.tokens
                .depth
                .unwrap_or_else(|| resolver.resolve("key", StyleState::Idle).depth),
        ),
        Bind::PressSink => ParamValue::Float(base.press_sink),
        Bind::BorderWidth => ParamValue::Float(base.border_width),
        // 按下色相偏移：整体卡显示 tokens 原始声明值（不被角色覆盖带偏）。
        Bind::PressHue => ParamValue::Float(body.tokens.press_hue.unwrap_or(0.0)),
        Bind::CornerRadius => ParamValue::Float(
            body.tokens
                .radius
                .unwrap_or_else(|| resolver.resolve("key", StyleState::Idle).radius),
        ),
        Bind::BaseFill => ParamValue::Color(
            parsed(body.tokens.fill.as_ref())
                .unwrap_or_else(|| resolver.resolve("key", StyleState::Idle).fill)
                .to_hex_rgba(),
        ),
        Bind::BaseText => ParamValue::Color(
            parsed(body.tokens.text.as_ref())
                .unwrap_or_else(|| resolver.resolve("key", StyleState::Idle).text)
                .to_hex_rgba(),
        ),
        Bind::BaseBorder => ParamValue::Color(
            parsed(body.tokens.border.as_ref())
                .unwrap_or_else(|| resolver.resolve("key", StyleState::Idle).border)
                .to_hex_rgba(),
        ),
        Bind::BaseSide => ParamValue::Color(
            parsed(body.tokens.side.as_ref())
                .unwrap_or_else(|| resolver.resolve("key", StyleState::Idle).side)
                .to_hex_rgba(),
        ),
        Bind::BasePress | Bind::PressFill => ParamValue::Color(
            parsed(body.states.get("pressed").and_then(|p| p.fill.as_ref()))
                .unwrap_or_else(|| resolver.resolve("key", StyleState::Pressed).fill)
                .to_hex_rgba(),
        ),
        Bind::PressText => ParamValue::Color(
            parsed(body.states.get("pressed").and_then(|p| p.text.as_ref()))
                .unwrap_or_else(|| resolver.resolve("key", StyleState::Pressed).text)
                .to_hex_rgba(),
        ),
        bind if bind.is_color() => ParamValue::Color(color_of(resolver, bind).to_hex_rgba()),
        _ => ParamValue::Float(0.0),
    }
}

pub(crate) fn color_of(resolver: &StyleResolver, bind: &Bind) -> Argb {
    match bind {
        Bind::BaseFill => resolver.resolve("key", StyleState::Idle).fill,
        Bind::BaseText => resolver.resolve("key", StyleState::Idle).text,
        Bind::BaseBorder => resolver.resolve("key", StyleState::Idle).border,
        Bind::BaseSide => resolver.resolve("key", StyleState::Idle).side,
        Bind::BasePress | Bind::PressFill => resolver.resolve("key", StyleState::Pressed).fill,
        Bind::PressText => resolver.resolve("key", StyleState::Pressed).text,
        Bind::StyleFill(role) => resolver.resolve(role, StyleState::Idle).fill,
        Bind::StyleText(role) => resolver.resolve(role, StyleState::Idle).text,
        // 没声明描边 → 全透明（面板显示"无色"，选它即关闭描边）。
        Bind::StyleOutline(role) => resolver
            .resolve(role, StyleState::Idle)
            .text_outline
            .unwrap_or(Argb::TRANSPARENT),
        Bind::StyleBorder(role) => resolver.resolve(role, StyleState::Idle).border,
        Bind::StylePress(role) => resolver.resolve(role, StyleState::Pressed).fill,
        Bind::StyleSide(role) => resolver.resolve(role, StyleState::Idle).side,
        _ => Argb::TRANSPARENT,
    }
}

/// 当前目录下所有可用布局（下拉数据源）。
///
/// ★ 纯鼠标布局（`mouse_*`）不进下拉：没有用户会单独展示一只鼠标，鼠标造型由布局器
/// 零件库「＋ 整只鼠标」拼进键盘布局，磁盘只留 `mouse_1` 作渲染夹具。过滤只作用于
/// 下拉列表；`VkConfig::load` 仍按 id 直取 catalog，旧配置里的 `mouse_1` 照常可用。
/// 2026-12-14 起键盘桌宠的布局下拉**同源本函数**（布局池合一，桌宠不再有自己的
/// layouts 目录）。
pub fn scheme_list() -> Vec<SchemeEntry> {
    let root = crate::core::paths::keyboard_asset_dir();
    let v: Vec<SchemeEntry> = load_catalog_cached(&root)
        .layouts
        .into_iter()
        .filter(|e| !e.id.starts_with("mouse_"))
        .map(|e| SchemeEntry {
            id: e.id,
            label: e.name,
        })
        .collect();
    disambiguate(v)
}

/// 当前目录下所有可用风格（下拉数据源）。
pub fn style_list() -> Vec<SchemeEntry> {
    let root = crate::core::paths::keyboard_asset_dir();
    let v: Vec<SchemeEntry> = load_catalog_cached(&root)
        .styles
        .into_iter()
        .map(|e| SchemeEntry {
            id: e.id,
            label: e.name,
        })
        .collect();
    disambiguate(v)
}

/// 同名资源在 UI 里补 ` · id`；id 是机器身份，name 只负责好看。
pub(crate) fn disambiguate(mut v: Vec<SchemeEntry>) -> Vec<SchemeEntry> {
    let mut count: HashMap<String, usize> = HashMap::new();
    for e in &v {
        *count.entry(e.label.clone()).or_default() += 1;
    }
    for e in &mut v {
        if count.get(&e.label).copied().unwrap_or(0) > 1 {
            e.label = format!("{} · {}", e.label, e.id);
        }
    }
    v
}

#[cfg(test)]
mod skin_tint_tests {
    use crate::core::tick::Tick;
    use crate::modules::Module as VkModuleTrait;

    use super::*;

    fn cfg() -> crate::core::config::Config {
        let mut c = crate::core::config::Config::default();
        c.virtual_keyboard.enabled = true;
        c.virtual_keyboard.click_through = false;
        // 色相/位图集合用例按纯键盘比较；桌布位图不参与（关闭）。
        c.keyboard_pet.deskmat_enabled = false;
        c
    }

    /// key() 同款（mod.rs 测试私有不外借）：裸 KeyDown 事件。
    fn key_down(c: char) -> crate::core::events::InputEvent {
        crate::core::events::InputEvent::KeyDown {
            key: crate::core::events::KeyCode::Char(c),
            mods: Default::default(),
            repeated: false,
            time_ms: 0,
        }
    }

    /// ★ 回归（用户拍板「皮肤按下反馈=色相偏移」）：skin-ddnet 声明的
    /// tokens.press_hue 必须让按下计划的 hue = 全局色相 + 偏移——位图与 idle
    /// 分缓存（hue 进合成缓存键）、像素必然不同（图案全貌保留，无叠色遮蔽）。
    #[test]
    fn skin_paint_applies_press_hue_when_pressed() {
        let mut c = cfg();
        c.virtual_keyboard.style = "skin-ddnet".into();
        let vk = super::VkConfig::load(&c.virtual_keyboard);
        let rect = Rect::new(0.0, 0.0, 32.0, 32.0);
        let idle = vk
            .skin_paint("key", super::StyleState::Idle, rect, 0.0)
            .expect("idle 应有皮肤");
        let pressed = vk
            .skin_paint("key", super::StyleState::Pressed, rect, 3.0)
            .expect("pressed 应有皮肤");
        assert!(
            !std::rc::Rc::ptr_eq(&idle.parts[0].0, &pressed.parts[0].0),
            "按下色相偏移必须绕开 idle 缓存条目"
        );
        assert_ne!(
            idle.parts[0].0.rgba, pressed.parts[0].0.rgba,
            "默认皮肤图是彩色图案，120° 色相旋转必须改变像素"
        );
    }

    /// ★ 回归（用户实测「皮肤按下色无反应」）：整条 draw 链下，按下帧
    /// 的位图集合必须出现 idle 帧没有的新条目（被按键的色相偏移位图）。
    #[test]
    fn skin_press_hue_reaches_draw_list() {
        let mut base = cfg();
        base.virtual_keyboard.style = "skin-ddnet".into();
        let draw = |press: bool| -> crate::core::draw::DrawList {
            let c = base.clone();
            let mut m = crate::modules::virtual_keyboard::VirtualKeyboardModule::new(&c);
            // ★ key() 第二参是 shift 不是 held：无键事件 = 纯 idle 帧。
            let input = if press { Some(key_down('a')) } else { None };
            m.tick(
                &Tick {
                    raw_ms: 16.0,
                    smooth_ms: 16.0,
                    dt_ms: 16.0,
                    elapsed_ms: 1.0,
                },
                &c,
                &input,
            );
            let mut list = crate::core::draw::DrawList::new();
            m.draw(&mut list, &c);
            list
        };
        let idle = draw(false);
        let pressed = draw(true);
        let ptrs = |l: &crate::core::draw::DrawList| {
            let mut set = std::collections::HashSet::new();
            for c in l.cmds() {
                if let crate::core::draw::DrawCmd::Image { idx, .. } = c {
                    set.insert(std::rc::Rc::as_ptr(&l.images()[*idx]) as usize);
                }
            }
            set
        };
        let (a, b) = (ptrs(&idle), ptrs(&pressed));
        assert!(!a.is_empty(), "应有皮肤位图");
        let fresh: Vec<_> = b.difference(&a).collect();
        assert!(
            !fresh.is_empty(),
            "按下帧必须出现 idle 没有的位图（被按键的色相偏移缓存）"
        );
    }

    /// tick(KeyDown) 后 layout_boxes 的 glow/down 点亮（皮肤叠色依赖这条链）。
    /// ★ 回归：**地图图**走完整 draw 链时，每颗键必须切到**不同**的
    /// 图块——若都切同一块（缓存键漏了源矩形 / 切图位置算错），整张键盘会显示同一块
    /// 地图，肉眼一眼看出。这里断言位图**份数**等于键数（每键一份独立小图）。
    #[test]
    fn map_image_gives_each_key_its_own_slice() {
        let mut c = cfg();
        c.virtual_keyboard.style = "map-ddnet".into();
        let mut m = crate::modules::virtual_keyboard::VirtualKeyboardModule::new(&c);
        m.tick(
            &Tick {
                raw_ms: 16.0,
                smooth_ms: 16.0,
                dt_ms: 16.0,
                elapsed_ms: 1.0,
            },
            &c,
            &None,
        );
        let mut list = crate::core::draw::DrawList::new();
        m.draw(&mut list, &c);
        let mut ptrs = std::collections::HashSet::new();
        for cmd in list.cmds() {
            if let crate::core::draw::DrawCmd::Image { idx, .. } = cmd {
                ptrs.insert(std::rc::Rc::as_ptr(&list.images()[*idx]) as usize);
            }
        }
        let key_count = m.layout_boxes(&c.virtual_keyboard).len();
        assert!(key_count > 10, "测试前提：布局有足够多的键：{key_count}");
        assert!(
            ptrs.len() >= key_count,
            "每颗键都该有一份独立的切图小图：位图 {} 份 vs 键 {} 颗",
            ptrs.len(),
            key_count
        );
    }

    /// ★ 回归（用户第 2 条）：**地图图**的按压反馈此前完全没有——
    /// map_paint 只传了全局色相，没带 `tokens.press_hue`，按下时地图纹丝不动。
    /// 现在按下要叠加按下色相偏移（与 role 级皮肤图同口径）：位图与 idle 分缓存
    /// （hue 进合成缓存键）、像素必然不同（图案全貌保留、无叠色遮蔽）。
    #[test]
    fn map_paint_applies_press_hue_when_pressed() {
        let mut c = cfg();
        c.virtual_keyboard.style = "map-ddnet".into();
        let vk = super::VkConfig::load(&c.virtual_keyboard);
        let canvas = crate::modules::virtual_keyboard::skin::MapCanvas {
            x: 0.0,
            y: 0.0,
            w: 320.0,
            h: 120.0,
        };
        let rect = Rect::new(0.0, 0.0, 32.0, 32.0);
        let idle = vk
            .map_paint(rect, canvas, 0.0, super::StyleState::Idle, 0.0, None)
            .expect("idle 应切到图");
        let pressed = vk
            .map_paint(rect, canvas, 0.0, super::StyleState::Pressed, 0.0, None)
            .expect("pressed 应切到图");
        assert!(
            !std::rc::Rc::ptr_eq(&idle.parts[0].0, &pressed.parts[0].0),
            "按下色相偏移必须绕开 idle 缓存条目"
        );
        assert_ne!(
            idle.parts[0].0.rgba, pressed.parts[0].0.rgba,
            "地图图按下必须发生色相偏移（此前完全没有按压反馈）"
        );
    }

    /// ★ 回归（用户第 4 条）：圆角半径要进切图结果——
    /// 半径 0 与半径 8 的切图必须不同（圆角外的像素被裁成透明）。
    #[test]
    fn map_paint_applies_round_radius() {
        let mut c = cfg();
        c.virtual_keyboard.style = "map-ddnet".into();
        let vk = super::VkConfig::load(&c.virtual_keyboard);
        let canvas = crate::modules::virtual_keyboard::skin::MapCanvas {
            x: 0.0,
            y: 0.0,
            w: 320.0,
            h: 120.0,
        };
        let rect = Rect::new(0.0, 0.0, 32.0, 32.0);
        let sharp = vk
            .map_paint(rect, canvas, 0.0, super::StyleState::Idle, 0.0, None)
            .expect("应切到图");
        let round = vk
            .map_paint(rect, canvas, 0.0, super::StyleState::Idle, 8.0, None)
            .expect("应切到图");
        assert!(
            !std::rc::Rc::ptr_eq(&sharp.parts[0].0, &round.parts[0].0),
            "不同圆角必须是不同成品（圆角半径进缓存键）"
        );
        // 直角版四角不透明；圆角版左上角被裁掉。
        assert!(sharp.parts[0].0.rgba[3] > 0, "直角版左上角应不透明");
        assert_eq!(round.parts[0].0.rgba[3], 0, "圆角版左上角应被裁成透明");
    }

    /// ★ 回归**鼠标组件也吃地图图**——用户明确要求
    /// 「按键和鼠标都要有图片」。断言：鼠标布局在地图风格下，每只鼠标件都有一份
    /// 独立的地图切片（位图份数 ≥ 鼠标件数）；此前鼠标件不吃图（只吃矢量）。
    #[test]
    fn map_image_covers_mouse_parts() {
        let mut c = cfg();
        c.virtual_keyboard.style = "map-ddnet".into();
        c.virtual_keyboard.layout = "mouse_1".into();
        let mut m = crate::modules::virtual_keyboard::VirtualKeyboardModule::new(&c);
        m.tick(
            &Tick {
                raw_ms: 16.0,
                smooth_ms: 16.0,
                dt_ms: 16.0,
                elapsed_ms: 1.0,
            },
            &c,
            &None,
        );
        let mut list = crate::core::draw::DrawList::new();
        m.draw(&mut list, &c);
        let mut ptrs = std::collections::HashSet::new();
        for cmd in list.cmds() {
            if let crate::core::draw::DrawCmd::Image { idx, .. } = cmd {
                ptrs.insert(std::rc::Rc::as_ptr(&list.images()[*idx]) as usize);
            }
        }
        let mouse_count = m.layout_boxes(&c.virtual_keyboard).len();
        assert!(
            mouse_count >= 6,
            "测试前提：鼠标布局有足够多的件：{mouse_count}"
        );
        assert!(
            ptrs.len() >= mouse_count,
            "每只鼠标件都该有一份独立的地图切片：位图 {} 份 vs 鼠标件 {} 只",
            ptrs.len(),
            mouse_count
        );
    }

    /// ★ 回归地图风格下**鼠标机身（backdrop）也要有图**。
    /// 此前只有左右键/滚轮/侧键切图，机身画纯色——用户指出不合理。断言：mouse_1
    /// 布局在 map-ddnet 下，Image 位图份数 > 鼠标键件数（多出来的一份即机身切片）。
    #[test]
    fn map_image_covers_mouse_backdrop() {
        let mut c = cfg();
        c.virtual_keyboard.style = "map-ddnet".into();
        c.virtual_keyboard.layout = "mouse_1".into();
        let mut m = crate::modules::virtual_keyboard::VirtualKeyboardModule::new(&c);
        m.tick(
            &Tick {
                raw_ms: 16.0,
                smooth_ms: 16.0,
                dt_ms: 16.0,
                elapsed_ms: 1.0,
            },
            &c,
            &None,
        );
        let mut list = crate::core::draw::DrawList::new();
        m.draw(&mut list, &c);
        let mut ptrs = std::collections::HashSet::new();
        for cmd in list.cmds() {
            if let crate::core::draw::DrawCmd::Image { idx, .. } = cmd {
                ptrs.insert(std::rc::Rc::as_ptr(&list.images()[*idx]) as usize);
            }
        }
        let mouse_count = m.layout_boxes(&c.virtual_keyboard).len();
        assert!(
            ptrs.len() > mouse_count,
            "鼠标机身也该有一份独立地图切片：位图 {} 份 vs 鼠标键件 {} 只",
            ptrs.len(),
            mouse_count
        );
    }

    #[test]
    fn glow_lights_up_after_keydown_tick() {
        let c = cfg();
        let mut m = crate::modules::virtual_keyboard::VirtualKeyboardModule::new(&c);
        m.tick(
            &Tick {
                raw_ms: 16.0,
                smooth_ms: 16.0,
                dt_ms: 16.0,
                elapsed_ms: 1.0,
            },
            &c,
            &Some(key_down('a')),
        );
        let boxes = m.layout_boxes(&c.virtual_keyboard);
        let a = boxes
            .iter()
            .find(|b| b.key.code == crate::core::events::KeyCode::Char('a'))
            .expect("应有 A 键盒");
        assert!(a.glow > 0.9, "A 应全亮，实际 {}", a.glow);
        assert!(a.down, "A 应处于物理按住");
    }
    /// ★ 回归（用户实测「松开了色相也还在」；松开即灭）：
    /// 按下→松开，**松开那一帧**的位图集合必须与纯 idle 完全一致（色相回退走事件，
    /// 不再有"松开后还亮 50ms"的定时帧—— 证明它会在宿主机负载下饿成 ~0.9s 残留）。
    #[test]
    fn hue_reverts_on_release_frame() {
        let base = cfg();
        let mut base = base;
        base.virtual_keyboard.style = "skin-ddnet".into();
        let draw_at = |events: &[Option<crate::core::events::InputEvent>], elapsed_ms: f64| {
            let c = base.clone();
            let mut m = crate::modules::virtual_keyboard::VirtualKeyboardModule::new(&c);
            for ev in events {
                m.tick(
                    &crate::core::tick::Tick {
                        raw_ms: elapsed_ms as f32,
                        smooth_ms: elapsed_ms as f32,
                        dt_ms: 16.0,
                        elapsed_ms,
                    },
                    &c,
                    ev,
                );
            }
            let mut list = crate::core::draw::DrawList::new();
            m.draw(&mut list, &c);
            list
        };
        let down = Some(key_down('a'));
        let up = Some(crate::core::events::InputEvent::KeyUp {
            key: crate::core::events::KeyCode::Char('a'),
            mods: Default::default(),
            time_ms: 0,
        });
        let pure_idle = draw_at(&[], 16.0);
        // 按下 → 松开；松开与绘制在**同一次调用**里——松开那一帧就该归 Idle。
        let release_frame = draw_at(&[down, up], 16.0);
        let ptrs = |l: &crate::core::draw::DrawList| {
            let mut set = std::collections::HashSet::new();
            for c in l.cmds() {
                if let crate::core::draw::DrawCmd::Image { idx, .. } = c {
                    set.insert(std::rc::Rc::as_ptr(&l.images()[*idx]) as usize);
                }
            }
            set
        };
        let a = ptrs(&pure_idle);
        let b = ptrs(&release_frame);
        assert_eq!(
            a, b,
            "松开那一帧的位图集合必须与纯 idle 完全一致（色相无残留）"
        );
    }
}
