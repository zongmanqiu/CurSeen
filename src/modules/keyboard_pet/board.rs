//! 键盘桌宠的键盘板：把自己的布局（`assets/KeyboardPet/layouts/*.layout.json`）
//! 换算成桌宠画布里的键位，并按当前视角绘制。布局与虚拟键盘解耦（2026-12-09），
//! 但解析仍复用 `virtual_keyboard::registry` 的权威实现，避免两边规则漂移。
//!
//! 为什么直接读虚拟键盘的 `Layout` 而不是自己再解析一遍 JSON：行内流式排布、宽键补
//! 空隙、鼠标件绝对定位、`path` 采样这些规则在 `virtual_keyboard` 里已经有一份权威
//! 实现，桌宠只是换一个坐标系与配色重画。两边各解析一份必然漂移。
//!
//! 坐标系：**画布像素**，原点在键盘板左上角（含 bezel）。绘制时由 [`Painter`] 映射到
//! 窗口；平面视角下键位按 180° 翻转（桌宠在键盘对面），3D 视角下由投影的预旋转完成。

use std::collections::HashMap;

use crate::core::color::Argb;
use crate::core::events::KeyCode;
use crate::core::geometry::{Point, Rect};

use super::keyboard::KeyboardPetStyle;
use super::keys::key_code_name;
use super::paint::Painter;

/// 外框内衬（单位 u）：键帽贴到板边看起来像"溢出"。
///
/// ★ 0.5 而不是更小：鼠标件是**会动**的（跟着光标轻微平移），内衬就是它的活动空间。
/// 内衬越大，键帽/鼠标整体越小（`unit` 按内容总宽反解），移动时才不会顶到外框上。
pub(super) const BEZEL_U: f32 = 0.5;
/// 键间空隙（单位 u）。与虚拟键盘的默认 gap 同量级。
pub(super) const GAP_U: f32 = 0.06;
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
pub(super) const UNIFIED_IDLE: Argb = Argb(0xFFFFFFCB);
pub(super) const UNIFIED_PRESSED: Argb = Argb(0xFBFF00CA);
pub(super) const UNIFIED_BORDER: Argb = Argb(0x000000CA);

/// 一颗键（已换算到画布像素）。
pub(super) struct PetKey {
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
}

impl PetBoard {
    /// 从虚拟键盘布局构建。`canvas_w` 是桌宠画布宽度（612），板宽按它铺满。
    pub(super) fn from_vk(
        layout: &crate::modules::virtual_keyboard::layout::Layout,
        canvas_w: f32,
        unit_want: f32,
        style: KeyboardPetStyle,
    ) -> Option<Self> {
        use crate::modules::virtual_keyboard::layout::KeyDef;
        if layout.rows.is_empty() {
            return None;
        }
        let is_mouse = |k: &KeyDef| k.role.starts_with("mouse");
        // 桌宠只画**能给出反馈**的鼠标件：左/右键会高亮、会落手指。滚轮（`mouse.wheel.*`）
        // 和侧键（`mouse.button.back/forward`）只有 0.2u 大小——键帽描边都比它们宽，
        // 按下也看不出变化，手落上去还像错位；桌宠这边统一不画（虚拟键盘照旧全部绘制）。
        let ignored = |k: &KeyDef| {
            k.role.starts_with("mouse.wheel")
                || k.role.starts_with("mouse.button.back")
                || k.role.starts_with("mouse.button.forward")
        };
        // 鼠标整组的锚点：有机身取机身，否则取第一只鼠标件。整组随键盘 gap 平移，
        // 与虚拟键盘 `Geom::mouse_shift` 同口径（组内相对缝仍按 unit）。
        let anchor = layout
            .backdrop
            .as_ref()
            .map(|b| (b.x, b.y))
            .or_else(|| {
                layout
                    .rows
                    .iter()
                    .flat_map(|r| r.keys.iter())
                    .find(|k| is_mouse(k))
                    .and_then(|k| k.at)
            })
            .unwrap_or((0.0, 0.0));
        let shift = (anchor.0 * GAP_U, anchor.1 * GAP_U);

        // 一遍算总尺寸（单位 = u），同时把每颗键的落点记下来。
        let step = 1.0 + GAP_U;
        let mut total_w = 0.0f32;
        let mut total_h = 0.0f32;
        let mut raw: Vec<(KeyDef, Rect)> = Vec::new();
        for (r, row) in layout.rows.iter().enumerate() {
            let mut x = 0.0f32;
            for k in &row.keys {
                x += k.pad;
                let (ux, uy) = k.at.unwrap_or((x, r as f32));
                let (left, top, w, h) = if is_mouse(k) {
                    (ux + shift.0, uy + shift.1, k.w, k.h)
                } else {
                    (
                        ux * step,
                        uy * step,
                        k.w + (k.w - 1.0).max(0.0) * GAP_U,
                        k.h + (k.h - 1.0).max(0.0) * GAP_U,
                    )
                };
                total_w = total_w.max(left + w);
                total_h = total_h.max(top + h);
                if !ignored(k) {
                    raw.push((k.clone(), Rect::new(left, top, w, h)));
                }
                x += k.w;
            }
        }
        let backdrop = layout.backdrop.as_ref().map(|b| {
            total_w = total_w.max(b.x + shift.0 + b.w);
            total_h = total_h.max(b.y + shift.1 + b.h);
            PetShape {
                rect: Rect::new(b.x + shift.0, b.y + shift.1, b.w, b.h),
                poly: b.poly.clone(),
                radius: b.radius,
                role: b.role.clone(),
            }
        });
        let indicator = layout.indicator.as_ref().map(|i| {
            let at = (i.at.0 + shift.0, i.at.1 + shift.1);
            total_w = total_w.max(at.0 + i.size / 2.0);
            total_h = total_h.max(at.1 + i.size / 2.0);
            PetIndicator {
                at,
                size: i.size,
                style: i.style.clone(),
                role: i.role.clone(),
            }
        });
        if total_w <= 0.0 || total_h <= 0.0 {
            return None;
        }
        // ★ unit = 用户键帽大小，钳到「板恰好铺满画布」的布局自适应上限——
        // 板不出画布，继承旧键盘比例 1.5 上限的保护语义且按布局自适应
        // （game≈73、ansi_104≈31）；高度维同样收口（竖版布局不撑破窗口）。
        let unit = unit_want
            .min(canvas_w / (total_w + BEZEL_U * 2.0))
            .min(canvas_w / (total_h + BEZEL_U * 2.0))
            .max(0.01);
        let width = (total_w + BEZEL_U * 2.0) * unit;
        let height = (total_h + BEZEL_U * 2.0) * unit;

        let keys = raw
            .into_iter()
            .map(|(k, r)| PetKey {
                code: k.code,
                held_name: key_code_name(&k.code),
                base: k.base.clone(),
                shift: k.shift.clone(),
                caps: k.caps,
                role: k.role.clone(),
                rect: Rect::new(
                    (BEZEL_U + r.x) * unit,
                    (BEZEL_U + r.y) * unit,
                    r.w * unit,
                    r.h * unit,
                ),
                poly: k.poly.clone(),
            })
            .collect();

        Some(Self {
            keys,
            backdrop: backdrop.map(|mut b| {
                b.rect = Rect::new(
                    (BEZEL_U + b.rect.x) * unit,
                    (BEZEL_U + b.rect.y) * unit,
                    b.rect.w * unit,
                    b.rect.h * unit,
                );
                b.radius *= unit;
                b
            }),
            indicator: indicator.map(|mut i| {
                i.at = ((BEZEL_U + i.at.0) * unit, (BEZEL_U + i.at.1) * unit);
                i.size *= unit;
                i
            }),
            width,
            height,
            unit,
            style,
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
        // 桌宠布局读自己的文件夹（2026-12-09 与虚拟键盘解耦）：用户往
        // `assets/KeyboardPet/layouts/` 丢布局文件，下拉与运行时同批可见。
        let root = crate::core::paths::keyboard_pet_dir().join("layouts");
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

    /// 紧凑样式：键帽做成上窄下宽的台体——底座占满原键位矩形（暗色），
    /// 顶面内缩（亮色），四周露出的暗边就是侧壁。
    /// ★ 底座绝不越出原矩形：密集布局键距只有 0.06u，外扩会盖住邻键（实测）。
    /// 参数对齐 KuroCat 的台体比例（顶/底 = 0.8，高度约键高的 0.45）。
    fn cap_body_and_top(&self, r: Rect) -> (Rect, Rect) {
        let h = r.h * 0.45;
        let inset = r.w * 0.10;
        let body = r;
        let top = Rect::new(r.x + inset, r.y, r.w - inset * 2.0, r.h - h);
        (body, top)
    }

    fn shade(fill: Argb, k: f32) -> Argb {
        let rgba = fill.to_rgba();
        Argb::new(
            fill.a(),
            (rgba.r as f32 * k) as u8,
            (rgba.g as f32 * k) as u8,
            (rgba.b as f32 * k) as u8,
        )
    }

    /// 画到当前画布。`origin` 是板左上角在场景里的坐标；`flip` = 平面视角下
    /// 按 180° 翻转键位（3D 视角由投影的预旋转完成，传 false）。
    ///
    /// `mouse_shift` = 鼠标整组（机身/按键/指示器）额外平移的位移，单位是画布 px，
    /// 方向是**局部坐标方向**（= 物理光标方向）。桌宠在键盘对面、整板转了 180°，
    /// 所以屏幕上看到的是**反方向**（物理左移 → 虚拟右移），与键位翻转同一条规则。
    /// 图例整板可见性（**单一真源**）：`draw` 的印字开关与 mod.rs 的"按键气泡兜底"
    /// 共用这一个判据——避免两处各算一套，出现"字还在却冒气泡 / 字没了气泡不来"。
    ///
    /// 紧凑样式（`show_legends=false`）恒否；否则按 1u 键字号 × 屏幕倍率算整板
    /// 可读性，低于 [`MIN_LEGIBLE_PX`] 整板不画，键名交给按键气泡。
    pub(super) fn legends_visible(&self, show_legends: bool, p_scale: f32) -> bool {
        let legend_px = self.unit
            * self.style.num(
                "key",
                "idle",
                "font_ratio",
                crate::core::config::KEYBOARD_PET_KEY_FONT_RATIO_DEFAULT,
            )
            * p_scale;
        show_legends && legend_px >= crate::core::text_metrics::MIN_LEGIBLE_PX
    }

    pub(super) fn draw(
        &self,
        p: &mut Painter,
        origin: Point,
        held: &HashMap<String, (KeyCode, u32)>,
        flip: bool,
        mouse_shift: (f32, f32),
        show_legends: bool,
        compact: bool,
    ) {
        let caps = crate::platform::win_util::caps_lock_on();
        let shift = held.contains_key("ShiftLeft") || held.contains_key("ShiftRight");
        // ★ 图例"要么整块出现、要么整块消失"（2026-12-09 用户实测：别的字都消失了，
        // 只剩小键盘 Enter 还在）。原因：可读性原来按**单键**判，而它是 2u 高，
        // 字号是同板 1u 键的两倍，于是独自跨过了下限。判据收口在
        // [`Self::legends_visible`]（整板算一次；按键气泡兜底共用同一真源）。
        let show_legends = self.legends_visible(show_legends, p.scale());
        // 位移直接加在**局部坐标**上：两条绘制路径都会把局部坐标镜像 180°（平面是
        // `flip`，3D 是板中心的预旋转），所以屏幕上的实际方向天然与物理光标相反。
        let m_off = mouse_shift;
        let place = |r: Rect, off: (f32, f32)| -> Rect {
            let (x, y) = (r.x + off.0, r.y + off.1);
            if flip {
                Rect::new(
                    origin.x + (self.width - x - r.w),
                    origin.y + (self.height - y - r.h),
                    r.w,
                    r.h,
                )
            } else {
                Rect::new(origin.x + x, origin.y + y, r.w, r.h)
            }
        };
        let place_poly = |r: Rect, poly: &[(f32, f32)], off: (f32, f32)| -> Vec<(f32, f32)> {
            let pts: Vec<(f32, f32)> = poly
                .iter()
                .map(|(x, y)| (r.x + x * r.w + off.0, r.y + y * r.h + off.1))
                .collect();
            if flip {
                pts.into_iter()
                    .map(|(x, y)| {
                        (
                            origin.x + (self.width - (x - 0.0)),
                            origin.y + (self.height - (y - 0.0)),
                        )
                    })
                    .collect()
            } else {
                pts.into_iter()
                    .map(|(x, y)| (origin.x + x, origin.y + y))
                    .collect()
            }
        };

        // ★ 键盘板大背景已去掉（用户口径"不需要大的背景颜色"）：此前这里画一圈
        // 深色填充 `frame` + 描边，缩放很小后那块深色反而比键帽更抢眼。现在只剩
        // 键帽与鼠标件浮在透明背景上。`frame` 变量随外框一起移除，避免死代码。

        // 鼠标机身（键盘键下面）
        if let Some(bd) = &self.backdrop {
            let r = place(bd.rect, m_off);
            let radius = if bd.radius > 0.0 {
                bd.radius
            } else {
                self.unit * 0.14
            };
            let fill = self.mouse_color(&bd.role, false);
            // ★ 描边跟键帽走（style "key"/idle/"border"）：键帽描边调透明时鼠标机身
            // 也跟着透明（用户报"键帽描边全设置透明了，鼠标本体依然有描边"——此前
            // 这里硬编码灰色不读 config）。空色回落 UNIFIED_BORDER（键鼠统一）。
            let border = self.style.color("key", "idle", "border", UNIFIED_BORDER);
            if let Some(poly) = &bd.poly {
                let pts = place_poly(bd.rect, poly, m_off);
                p.fill_poly(&pts, fill);
                p.stroke_poly(&pts, 1.0, border);
            } else {
                p.fill_round_rect(r, radius, fill);
                p.stroke_round_rect(r, radius, 1.0, border);
            }
        }

        // 键帽
        for k in &self.keys {
            let down = k.held_name.as_ref().is_some_and(|n| held.contains_key(n));
            let state = if down { "pressed" } else { "idle" };
            let is_mouse = k.role.starts_with("mouse");
            let k_off = if is_mouse { m_off } else { (0.0, 0.0) };
            let r = place(k.rect, k_off);
            // ★ 按键色/按下色读 config（经 style 的 "key" role）；鼠标件也读同一个
            // "key" role——键鼠统一（用户口径），不再有单独的鼠标色。空色时 style.color
            // 回落到内建默认（UNIFIED_IDLE/PRESSED）。
            let fill = self.style.color(
                "key",
                state,
                "fill",
                if down { UNIFIED_PRESSED } else { UNIFIED_IDLE },
            );
            // ★ 键帽描边色读 config（经 style 的 "key"/state/"border"），空色回落内建。
            // 与 fill 同口径；鼠标件也读 "key" role——键鼠统一。
            let border = self.style.color("key", state, "border", UNIFIED_BORDER);
            let radius = self.style.num("key", state, "radius", 0.16) * r.h;
            // 紧凑样式：先画占满键位的暗色底座，再画内缩的亮色顶面，露出的边即侧壁。
            // 特殊形状（异形键）走原路径——它的多边形已是权威几何，不做台体变换。
            if compact && !is_mouse && k.poly.is_none() {
                let (body, top) = self.cap_body_and_top(r);
                let side = Self::shade(fill, if down { 0.68 } else { 0.58 });
                p.fill_round_rect(body, radius, side);
                p.fill_round_rect(top, radius * 0.8, fill);
                p.stroke_round_rect(top, radius * 0.8, 1.0, border);
            } else {
                let shape = k.poly.as_ref().map(|poly| place_poly(k.rect, poly, k_off));
                match &shape {
                    Some(pts) => {
                        p.fill_poly(pts, fill);
                        p.stroke_poly(pts, 1.0, border);
                    }
                    None => {
                        p.fill_round_rect(r, radius, fill);
                        p.stroke_round_rect(r, radius, 1.0, border);
                    }
                }
            }
            // 紧凑样式：键帽只留色块，键名交给按下时弹出的气泡——
            // 61 键铺开后每键很小，字会糊成一团；隐掉它反而更干净。
            if show_legends {
                let label = self.legend(k, shift, caps);
                // 字号**只按键高比例**走，不在场景坐标里夹下限：下限是"屏幕像素"
                // 的事，由 `Paint::text_in_box` 按最终缩放判定（读不出就不画）。
                let font = r.h
                    * self.style.num(
                        "key",
                        state,
                        "font_ratio",
                        crate::core::config::KEYBOARD_PET_KEY_FONT_RATIO_DEFAULT,
                    );
                let color = if is_mouse {
                    Argb(0x00000000)
                } else {
                    self.style.color(
                        "key",
                        state,
                        "text",
                        if down {
                            Argb(0xFFFFFFFF)
                        } else {
                            // 内建默认红 #FF0000（2026-12-11 用户 config.json 固化为出厂）。
                            Argb(0xFFFF0000)
                        },
                    )
                };
                if !label.is_empty() && color.a() > 0 {
                    p.text_in_box(r, &label, font, color, flip);
                }
            }
        }

        // 方向指示器：圆点（dot）/ 四向箭头（arrow）
        if let Some(ind) = &self.indicator {
            let at = (ind.at.0 + m_off.0, ind.at.1 + m_off.1);
            let (cx, cy) = if flip {
                (
                    origin.x + (self.width - at.0),
                    origin.y + (self.height - at.1),
                )
            } else {
                (origin.x + at.0, origin.y + at.1)
            };
            let r = ind.size / 2.0;
            let color = self.mouse_color(&ind.role, false);
            // ★ ring 同样跟键帽描边走（2026-12-12 用户口径，硬编码灰色已删）。
            let ring = self.style.color("key", "idle", "border", UNIFIED_BORDER);
            if ind.style == "arrow" {
                for i in 0..4 {
                    let a = i as f32 * std::f32::consts::FRAC_PI_2;
                    let tip = (cx + a.cos() * r, cy + a.sin() * r);
                    let l = (
                        cx + (a + 0.5).cos() * r * 0.45,
                        cy + (a + 0.5).sin() * r * 0.45,
                    );
                    let rr = (
                        cx + (a - 0.5).cos() * r * 0.45,
                        cy + (a - 0.5).sin() * r * 0.45,
                    );
                    p.fill_poly(&[tip, l, rr], color);
                }
                p.fill_circle((cx, cy), r * 0.28, ring);
            } else {
                p.fill_circle((cx, cy), r, color);
                p.fill_circle((cx, cy), r * 0.45, ring);
            }
        }
    }

    /// ★ 键鼠统一：鼠标机身/指示器也读 "key" role 的配色（与按键同色），空色回落内建。
    /// 保留 `role` 参数只为少改调用点，不再按鼠标子角色区分颜色。
    fn mouse_color(&self, _role: &str, down: bool) -> Argb {
        let state = if down { "pressed" } else { "idle" };
        self.style.color(
            "key",
            state,
            "fill",
            if down { UNIFIED_PRESSED } else { UNIFIED_IDLE },
        )
    }
}
