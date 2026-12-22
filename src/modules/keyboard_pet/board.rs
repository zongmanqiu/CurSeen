//! 键盘桌宠的键盘板：直接用**虚拟键盘的布局池**（`assets/Keyboard/layouts/`，
//! 2026-12-14 用户拍板布局池合一），换算成桌宠画布里的键位，并按当前视角绘制。
//! 布局解析复用 `virtual_keyboard::registry` 的权威实现——共享发生在资产、解析与
//! 渲染数据三层，两个模块各画各的场景，规则不漂移。
//!
//! 坐标系：**画布像素**，原点在键盘板左上角（含 bezel）。绘制时由 [`Painter`] 映射到
//! 窗口；平面视角下键位按 180° 翻转（桌宠在键盘对面），3D 视角下由投影的预旋转完成。

use std::collections::HashMap;

use crate::core::color::Argb;
use crate::core::events::KeyCode;
use crate::core::geometry::{Point, Rect};

use crate::modules::virtual_keyboard::layout::KeyDef;
use crate::modules::virtual_keyboard::plate::{
    draw_plate, PlateBackdrop, PlateCanvas, PlateDraw, PlateIndicator, PlateKey,
};

use super::keyboard::KeyboardPetStyle;
use super::keys::key_code_name;
use super::paint::Painter;

/// 外框内衬（单位 u）：键帽贴到板边看起来像"溢出"。
///
/// ★ 0.5 而不是更小：鼠标件是**会动**的（跟着光标轻微平移），内衬就是它的活动空间。
/// 内衬越大，键帽/鼠标整体越小（`unit` 按内容总宽反解），移动时才不会顶到外框上。
pub(super) const BEZEL_U: f32 = 0.5;
/// 配置为空或 id 不存在时的随包布局：`game`（游戏键位 + 左右鼠标键）。
/// 2026-12-09 用户口径：桌宠的出厂方案就是这套"游戏"布局，它不是虚拟键盘那一份——
/// 桌宠只画能被按下的件（滚轮/侧键不画），所以这里是精简版（14 键 + 左右键）。
pub(super) const DEFAULT_LAYOUT_ID: &str = "game";
/// 紧凑样式默认布局：60% 密集键位 + 鼠标组（61 键 + 左右键/滚轮/机身）。
/// 桌宠布局目录现有四套：game（出厂）/ ansi_104 / ansi_60 / ansi_60_mouse（本项）。
/// 鼠标件不能砍——鼠标跟随光标、按下高亮、眼睛看向鼠标、左手落鼠标全依赖它。
pub(super) const COMPACT_DEFAULT_LAYOUT_ID: &str = "ansi_60_mouse";
/// 紧凑样式下键盘板相对画布宽的占比。用户口径：键盘要小到"只比人物宽一点点"，
/// 这样人物双手正好按得到整个键盘。参考图里人物/键盘宽度约 0.85；人物可见宽约
/// 120px，故板宽取 612×0.23≈141px（键盘约为人物的 1.18 倍）。
/// 板这么小意味着键帽本身看不清（unit 约 9px）——这正是"按键飘气泡"要补的位：
/// 键帽只留色块，按哪颗就从键盘上方飘出对应键名。
/// 手锚点读 `PetKey.rect`，会随键盘自动收窄，无需手动调手。
/// ★ 不要为了"人物/键盘比例"去放大人物（曾试 ×2.6，手没跟着调整导致错位）——
///   只缩键盘，手自然对齐。
pub(super) const COMPACT_BOARD_RATIO: f32 = 0.23;

/// ★ 统一配色（用户口径 2026-12-09："不需要那么精细的颜色选项，全部统一"）：
/// 按键与鼠标 idle 同色、pressed 同色、描边同色。config 颜色（「键盘风格」卡）为空时
/// 回落到这些常量。★ 2026-12-11 出厂默认整体对齐用户 config.json 现行设定：
/// 白键帽（半透明）/ 黄按下色（半透明）/ 黑描边（半透明）。
/// ★ 2026-12-15 起键帽色来自 vk 风格解析（style::resolve），这些常量只剩
/// `KeyboardPetStyle::builtin()`（测试注入）路径的兜底。
#[cfg(test)]
pub(super) const UNIFIED_IDLE: Argb = Argb(0xFFFFFFCB);
#[cfg(test)]
pub(super) const UNIFIED_PRESSED: Argb = Argb(0xFBFF00CA);
#[cfg(test)]
pub(super) const UNIFIED_BORDER: Argb = Argb(0x000000CA);

/// 一颗键（已换算到画布像素）。
pub(super) struct PetKey {
    /// 原始键定义（共享渲染器用它查角色/图例/斜体/单键圆角）。
    pub def: KeyDef,
    /// 物理码：高亮与"哪只手按"都按它判。
    pub code: KeyCode,
    /// 桌宠 `held` 的键名（W3C 风格）；鼠标滚轮这类没有抬起事件的为 `None`。
    pub held_name: Option<String>,
    pub base: String,
    pub shift: String,
    pub caps: bool,
    pub role: String,
    pub rect: Rect,
    /// 归一化轮廓（相对 `rect`）；`None` = 圆角矩形。
    pub poly: Option<Vec<(f32, f32)>>,
}

/// 装饰底盘（鼠标机身等）。不绑键码、不参与高亮。
pub(super) struct PetShape {
    pub rect: Rect,
    pub poly: Option<Vec<(f32, f32)>>,
    pub radius: f32,
    pub role: String,
}

/// 鼠标移动方向指示器。
pub(super) struct PetIndicator {
    pub at: (f32, f32),
    pub size: f32,
    pub style: String,
    pub role: String,
}

/// 一套键盘板：键位 + 鼠标件 + 外框尺寸（画布像素）。
pub(super) struct PetBoard {
    pub keys: Vec<PetKey>,
    pub backdrop: Option<PetShape>,
    pub indicator: Option<PetIndicator>,
    /// 含 bezel 的整板尺寸。
    pub width: f32,
    pub height: f32,
    /// 1u 的画布像素。
    pub unit: f32,
    pub style: KeyboardPetStyle,
    /// 鼠标整组（机身 + 鼠标键 + 指示器）的静止 bbox（画布 px）。
    /// 鼠标位移钳制的判据之一，见 [`Self::clamp_mouse_shift`]。
    pub mouse_home: Option<Rect>,
    /// 键帽（非鼠标件）的静止 bbox（画布 px）。与 `mouse_home` 的分离关系
    /// 决定鼠标位移的边界。
    pub keys_home: Option<Rect>,
}

impl PetBoard {
    /// 从虚拟键盘布局构建。`canvas_w` 是桌宠画布宽度（612），板宽按它铺满。
    pub(super) fn from_vk(
        layout: &crate::modules::virtual_keyboard::layout::Layout,
        canvas_w: f32,
        unit_want: f32,
        style: KeyboardPetStyle,
    ) -> Option<Self> {
        use crate::modules::virtual_keyboard::plate_geometry::PlateGeometry;
        let gap_u = style.gap_u().max(0.0);
        let content_u = PlateGeometry::build(layout, 1.0, gap_u)?;
        let (ext_w, ext_h) = content_u.shifted_extent();
        let unit = unit_want
            .min(canvas_w / (ext_w + BEZEL_U * 2.0))
            .min(canvas_w / (ext_h + BEZEL_U * 2.0))
            .max(0.01);
        let bezel = BEZEL_U * unit;
        let geom = PlateGeometry::build(layout, unit, gap_u * unit)?.translated(bezel, bezel);
        let width = ext_w * unit + bezel * 2.0;
        let height = ext_h * unit + bezel * 2.0;
        let keys: Vec<PetKey> = geom
            .keys
            .iter()
            .map(|kg| PetKey {
                code: kg.def.code,
                def: kg.def.clone(),
                held_name: key_code_name(&kg.def.code),
                base: kg.def.base.clone(),
                shift: kg.def.shift.clone(),
                caps: kg.def.caps,
                role: kg.def.role.clone(),
                rect: kg.rect,
                poly: kg.def.poly.clone(),
            })
            .collect();
        let backdrop = geom.backdrop.as_ref().map(|b| PetShape {
            rect: b.rect,
            poly: b.poly.clone(),
            radius: b.raw_radius * unit,
            role: b.role.clone(),
        });
        let indicator = geom.indicator.as_ref().map(|i| PetIndicator {
            at: i.center,
            size: i.diameter,
            style: i.style.clone(),
            role: i.role.clone(),
        });
        fn union(acc: Option<Rect>, r: Rect) -> Option<Rect> {
            Some(match acc {
                Some(a) => {
                    let x0 = a.x.min(r.x);
                    let y0 = a.y.min(r.y);
                    Rect::new(
                        x0,
                        y0,
                        (a.x + a.w).max(r.x + r.w) - x0,
                        (a.y + a.h).max(r.y + r.h) - y0,
                    )
                }
                None => r,
            })
        }
        let mut keys_home: Option<Rect> = None;
        let mut mouse_home: Option<Rect> = None;
        for k in &keys {
            if k.role.starts_with("mouse") {
                mouse_home = union(mouse_home, k.rect);
            } else {
                keys_home = union(keys_home, k.rect);
            }
        }
        if let Some(b) = &backdrop {
            mouse_home = union(mouse_home, b.rect);
        }
        if let Some(i) = &indicator {
            mouse_home = union(
                mouse_home,
                Rect::new(i.at.0 - i.size / 2.0, i.at.1 - i.size / 2.0, i.size, i.size),
            );
        }
        Some(Self {
            keys,
            backdrop,
            indicator,
            width,
            height,
            unit,
            style,
            mouse_home,
            keys_home,
        })
    }

    /// 从随包目录取当前布局。id 空/不存在 → [`DEFAULT_LAYOUT_ID`]（再不行取第一套）。
    /// 键帽大小由 `key_size`（画布 px）直控，详见下方实现注释。
    ///
    /// 紧凑样式取 [`COMPACT_BOARD_RATIO`] 倍键帽大小；键位、`unit`、板高、
    /// 手落点、人物高度全部沿用同一条链路派生，不另起一套紧凑几何。
    pub(super) fn load(
        id: &str,
        canvas_w: f32,
        style: KeyboardPetStyle,
        compact: bool,
        key_size: f32,
    ) -> Result<Self, String> {
        use crate::modules::virtual_keyboard::{composition, registry};
        // 布局池与虚拟键盘合一（2026-12-14 用户拍板）：桌宠读同一个
        // `assets/Keyboard/layouts/`，下拉与 vk 同源（`scheme_list`）。
        let root = crate::core::paths::keyboard_asset_dir();
        let catalog = registry::load_catalog_cached(&root);
        // 紧凑样式换一套密集默认布局；用户显式指定的 id 永远优先。
        let fallback = if compact {
            COMPACT_DEFAULT_LAYOUT_ID
        } else {
            DEFAULT_LAYOUT_ID
        };
        let layout_id = if id.is_empty() || catalog.layout(id).is_none() {
            if catalog.layout(fallback).is_some() {
                fallback.to_string()
            } else {
                catalog
                    .layouts
                    .first()
                    .map(|e| e.id.clone())
                    .ok_or_else(|| "虚拟键盘没有可用布局".to_string())?
            }
        } else {
            id.to_string()
        };
        let settings = crate::core::config::VirtualKeyboardSettings {
            layout: layout_id,
            ..Default::default()
        };
        let composed = composition::compose(&catalog, &settings);
        // 键盘比例（2026-12-09）：只缩放键盘板（含鼠标件），人物不受影响。
        // 紧凑样式的 0.23 基准先算，再乘用户比例。
        let ratio = if compact { COMPACT_BOARD_RATIO } else { 1.0 };
        // ★ 键帽大小直控（2026-12-11）：`key_size`（画布 px）直接定义每格尺寸——
        // 板宽=内容×unit，键帽字=unit×`key_font_ratio`、鼠标件同格派生，换布局键帽
        // 大小不变。旧「键盘比例」是间接量（可用宽÷内容宽反解），同比例下
        // game/ansi_104 键帽相差 2.4 倍，已废弃（字段保留兼容）。紧凑样式取 0.23 倍。
        let unit_want = key_size * ratio;
        Self::from_vk(&composed.layout, canvas_w, unit_want, style)
            .ok_or_else(|| format!("布局 {} 没有键位", composed.layout.id))
    }

    /// 图例：Shift 与 CapsLock 异或（与虚拟键盘 `resolve_label` 同一条规则）；
    /// 空文本回退 `default_label`，鼠标件例外（官方鼠标件不给文字）。
    fn legend(&self, k: &PetKey, shift: bool, caps: bool) -> String {
        let upper = if k.caps { caps ^ shift } else { shift };
        let text = if upper { &k.shift } else { &k.base };
        if !text.trim().is_empty() {
            return text.clone();
        }
        if k.role.starts_with("mouse") {
            return String::new();
        }
        crate::modules::virtual_keyboard::defaults::default_label(k.code).to_string()
    }

    /// 鼠标整组位移钳制（画布 px）：位移后鼠标 bbox 不得压到键帽 bbox（留 2px 缝）。
    ///
    /// 背景（2026-12-15 用户截图实测）：game 布局键区右缘 ≈6.5u、鼠标件左缘
    /// ≈6.65u，0.15u 的缝小于 ±16px 的鼠标位移幅度——不钳就会压在键帽上。
    /// 约束按两组静止 bbox（[`Self::mouse_home`] / [`Self::keys_home`]）的分离
    /// 关系做，换布局自适应：
    /// - 两 bbox 在哪根轴上分离，就只钳那根轴上**朝缝移动**的分量（远离自由）；
    /// - 两轴都分离时各自钳制（对角移动同样进不了键帽区）；
    /// - 两轴都重叠（布局本身异常）→ 位移归零，不放大错误。
    pub(super) fn clamp_mouse_shift(&self, dx: f32, dy: f32) -> (f32, f32) {
        /// 键帽与鼠标件之间保留的最小间隙（画布 px）。
        const PAD: f32 = 2.0;
        let (Some(m), Some(k)) = (&self.mouse_home, &self.keys_home) else {
            return (0.0, 0.0);
        };
        // 键帽 bbox 外扩 PAD 后判交：当前已压键（布局异常）就别动，越动越错。
        let (kx1, ky1) = (k.x + k.w + PAD, k.y + k.h + PAD);
        if m.x < kx1 && k.x - PAD < m.x + m.w && m.y < ky1 && k.y - PAD < m.y + m.h {
            return (0.0, 0.0);
        }
        let mut out = (dx, dy);
        if m.x >= kx1 {
            // 鼠标在键右：向左（负）最多贴到缝边，向右自由。
            out.0 = dx.max(kx1 - m.x);
        } else if k.x - PAD >= m.x + m.w {
            // 鼠标在键左：向右（正）最多贴到缝边，向左自由。
            out.0 = dx.min(k.x - PAD - (m.x + m.w));
        }
        if m.y >= ky1 {
            // 鼠标在键下：向上最多贴到缝边，向下自由。
            out.1 = dy.max(ky1 - m.y);
        } else if k.y - PAD >= m.y + m.h {
            // 鼠标在键上：向下最多贴到缝边，向上自由。
            out.1 = dy.min(k.y - PAD - (m.y + m.h));
        }
        out
    }

    /// 画到当前画布：与虚拟键盘共用 [`draw_plate`]，后端为桌宠场景 Painter。
    #[allow(clippy::too_many_arguments)]
    pub(super) fn draw(
        &self,
        p: &mut Painter,
        origin: Point,
        held: &HashMap<String, (KeyCode, u32)>,
        flip: bool,
        mouse_shift: (f32, f32),
        move_dir: (f32, f32),
        show_legends: bool,
        compact: bool,
    ) {
        let caps = crate::platform::win_util::caps_lock_on();
        let shift = held.contains_key("ShiftLeft") || held.contains_key("ShiftRight");
        let m_off = mouse_shift;
        let labels: Vec<String> = self
            .keys
            .iter()
            .map(|k| self.legend(k, shift, caps))
            .collect();
        let keys: Vec<PlateKey> = self
            .keys
            .iter()
            .zip(labels.iter())
            .map(|(k, label)| {
                let off = if k.role.starts_with("mouse") {
                    m_off
                } else {
                    (0.0, 0.0)
                };
                PlateKey {
                    rect: Rect::new(k.rect.x + off.0, k.rect.y + off.1, k.rect.w, k.rect.h),
                    def: &k.def,
                    label: label.as_str(),
                    glow: if k.held_name.as_ref().is_some_and(|n| held.contains_key(n)) {
                        1.0
                    } else {
                        0.0
                    },
                    down: k.held_name.as_ref().is_some_and(|n| held.contains_key(n)),
                    poly: k.poly.as_deref(),
                }
            })
            .collect();
        let backdrop = self.backdrop.as_ref().map(|bd| PlateBackdrop {
            rect: Rect::new(
                bd.rect.x + m_off.0,
                bd.rect.y + m_off.1,
                bd.rect.w,
                bd.rect.h,
            ),
            poly: bd.poly.as_deref(),
            role: bd.role.as_str(),
            radius: if bd.radius > 0.0 {
                bd.radius
            } else {
                self.unit * 0.14
            },
        });
        let indicator = self.indicator.as_ref().map(|ind| PlateIndicator {
            center: (ind.at.0 + m_off.0, ind.at.1 + m_off.1),
            diameter: ind.size,
            style: ind.style.as_str(),
            role: ind.role.as_str(),
        });
        let logical_scale = self
            .style
            .shared_unit()
            .map(|u| self.unit / u.max(0.001))
            .unwrap_or(1.0);
        let spec = PlateDraw {
            keys: &keys,
            backdrop,
            indicator,
            move_dir,
            caps,
            compact,
            show_legends,
        };
        let mut canvas = PetPlateCanvas {
            p,
            origin,
            flip,
            board_w: self.width,
            board_h: self.height,
            logical_scale,
        };
        draw_plate(&mut canvas, &self.style, &spec);
    }
}

/// 桌宠画布适配器：把键盘板局部坐标映射到场景（平面翻转 180° / 3D 走 Painter 投影）。
struct PetPlateCanvas<'a, 'b> {
    p: &'a mut Painter<'b>,
    origin: Point,
    flip: bool,
    board_w: f32,
    board_h: f32,
    logical_scale: f32,
}

impl PetPlateCanvas<'_, '_> {
    fn map_point(&self, x: f32, y: f32) -> (f32, f32) {
        if self.flip {
            (
                self.origin.x + self.board_w - x,
                self.origin.y + self.board_h - y,
            )
        } else {
            (self.origin.x + x, self.origin.y + y)
        }
    }
    fn map_rect(&self, r: Rect) -> Rect {
        if self.flip {
            Rect::new(
                self.origin.x + self.board_w - r.x - r.w,
                self.origin.y + self.board_h - r.y - r.h,
                r.w,
                r.h,
            )
        } else {
            Rect::new(self.origin.x + r.x, self.origin.y + r.y, r.w, r.h)
        }
    }
    fn map_pts(&self, pts: &[Point]) -> Vec<(f32, f32)> {
        pts.iter()
            .map(|pt| self.map_point(pt.x, pt.y))
            .collect()
    }
}

impl PlateCanvas for PetPlateCanvas<'_, '_> {
    fn push_alpha(&mut self, a: f32) {
        self.p.push_alpha(a);
    }
    fn pop_alpha(&mut self) {
        self.p.pop_alpha();
    }
    fn logical_len(&self, logical: f32) -> f32 {
        logical * self.logical_scale
    }
    fn physical_len(&self, px: f32) -> f32 {
        px / self.p.scale().max(0.0001)
    }
    fn fill_poly(&mut self, pts: &[Point], color: Argb) {
        let mapped = self.map_pts(pts);
        self.p.fill_poly(&mapped, color);
    }
    fn stroke_poly(&mut self, pts: &[Point], width: f32, color: Argb) {
        let mapped = self.map_pts(pts);
        self.p.stroke_poly(&mapped, width, color);
    }
    fn fill_round_rect(&mut self, rect: Rect, radius: f32, color: Argb) {
        let r = self.map_rect(rect);
        self.p.fill_round_rect(r, radius, color);
    }
    fn stroke_round_rect(&mut self, rect: Rect, radius: f32, width: f32, color: Argb) {
        let r = self.map_rect(rect);
        self.p.stroke_round_rect(r, radius, width, color);
    }
    fn image(&mut self, bmp: std::rc::Rc<crate::core::image::RgbaBitmap>, rect: Rect, alpha: f32) {
        let r = self.map_rect(rect);
        self.p.image_smooth(&bmp, r, alpha);
    }
    fn text_in_box(&mut self, rect: Rect, text: &str, font: f32, color: Argb, _italic: bool) {
        let r = self.map_rect(rect);
        self.p.text_in_box(r, text, font, color, self.flip);
    }
    fn fill_circle(&mut self, center: Point, radius: f32, color: Argb) {
        let c = self.map_point(center.x, center.y);
        self.p.fill_circle(c, radius, color);
    }
    fn stroke_ring(&mut self, center: Point, radius: f32, width: f32, color: Argb) {
        let c = self.map_point(center.x, center.y);
        let pts: Vec<(f32, f32)> = (0..24)
            .map(|i| {
                let a = i as f32 / 24.0 * std::f32::consts::TAU;
                (c.0 + radius * a.cos(), c.1 + radius * a.sin())
            })
            .collect();
        self.p.stroke_poly(&pts, width, color);
    }
}
