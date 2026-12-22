//! 共享键盘板渲染器：虚拟键盘与键盘桌宠共用同一套键帽/底盘/指示器绘制。
//!
//! 两侧只负责把世界几何换算到各自的绘制后端（虚拟键盘：屏幕物理像素 DrawList；
//! 桌宠：画布逻辑坐标 + 3D 投影 Painter），样式解析、按下下沉、皮肤/地图、
//! 描边内缩、侧壁、圆角、文字、指示器等全部在这里。

use std::rc::Rc;

use crate::core::color::Argb;
use crate::core::geometry::{Point, Rect};
use crate::core::image::RgbaBitmap;
use crate::core::config::KEYBOARD_PET_KEY_FONT_RATIO_DEFAULT;
use crate::modules::virtual_keyboard::layout::KeyDef;
use crate::modules::virtual_keyboard::skin::{MapCanvas, SkinDraw};
use crate::modules::virtual_keyboard::style::{ResolvedStyle, StyleState};

use super::{cap_fill_radius, cap_rects, map_image_target_rect, poly_points, POLY_BORDER_W};

/// 一颗待绘制的键帽（矩形/多边形已是后端坐标系）。
pub(crate) struct PlateKey<'a> {
    pub rect: Rect,
    pub def: &'a KeyDef,
    pub label: &'a str,
    pub glow: f32,
    pub down: bool,
    pub poly: Option<&'a [(f32, f32)]>,
}

/// 装饰底盘（鼠标机身等）。
pub(crate) struct PlateBackdrop<'a> {
    pub rect: Rect,
    pub poly: Option<&'a [(f32, f32)]>,
    pub role: &'a str,
    pub radius: f32,
}

/// 鼠标方向指示器（中心/直径已是后端坐标）。
pub(crate) struct PlateIndicator<'a> {
    pub center: (f32, f32),
    pub diameter: f32,
    pub style: &'a str,
    pub role: &'a str,
}

/// 一帧键盘板的绘制规格。
pub(crate) struct PlateDraw<'a> {
    pub keys: &'a [PlateKey<'a>],
    pub backdrop: Option<PlateBackdrop<'a>>,
    pub indicator: Option<PlateIndicator<'a>>,
    pub move_dir: (f32, f32),
    pub caps: bool,
    pub compact: bool,
    pub show_legends: bool,
}

/// 样式查询接口：虚拟键盘由 `VkConfig` 实现，桌宠由 `KeyboardPetStyle` 实现
/// （测试注入的旧 JSON 样式走 legacy 分支）。
pub(crate) trait PlateStyle {
    fn opacity(&self) -> f32;
    fn border_w(&self) -> f32;
    fn font_size(&self) -> f32;
    fn highlight(&self) -> bool;
    fn resolve_style(&self, kd: &KeyDef, state: StyleState) -> ResolvedStyle;
    fn resolve_role(&self, role: &str, state: StyleState) -> ResolvedStyle;
    fn skin_paint(
        &self,
        role: &str,
        state: StyleState,
        rect: Rect,
        shift: f32,
    ) -> Option<SkinDraw>;
    fn map_paint(
        &self,
        key_rect: Rect,
        canvas: MapCanvas,
        shift: f32,
        state: StyleState,
        radius: f32,
        poly: Option<&[(f32, f32)]>,
    ) -> Option<SkinDraw>;
    fn press_sink_for(&self, role: &str) -> f32;
    fn legacy(&self) -> bool {
        false
    }
    fn legacy_num(&self, _role: &str, _state: &str, _key: &str, default: f32) -> f32 {
        default
    }
}

/// 绘制后端：坐标已是该后端的最终单位（虚拟键盘=屏幕物理像素；桌宠=场景逻辑像素）。
pub(crate) trait PlateCanvas {
    fn push_alpha(&mut self, a: f32);
    fn pop_alpha(&mut self);
    /// 样式逻辑长度 → 后端长度。
    fn logical_len(&self, logical: f32) -> f32;
    /// 物理像素 → 后端长度（描边粗细等恒定物理口径）。
    fn physical_len(&self, px: f32) -> f32;
    fn fill_poly(&mut self, pts: &[Point], color: Argb);
    fn stroke_poly(&mut self, pts: &[Point], width: f32, color: Argb);
    fn fill_round_rect(&mut self, rect: Rect, radius: f32, color: Argb);
    fn stroke_round_rect(&mut self, rect: Rect, radius: f32, width: f32, color: Argb);
    fn image(&mut self, bmp: Rc<RgbaBitmap>, rect: Rect, alpha: f32);
    fn text_in_box(&mut self, rect: Rect, text: &str, font: f32, color: Argb, italic: bool);
    fn fill_circle(&mut self, center: Point, radius: f32, color: Argb);
    fn stroke_ring(&mut self, center: Point, radius: f32, width: f32, color: Argb);
}

impl PlateStyle for crate::modules::virtual_keyboard::vk_config::VkConfig {
    fn opacity(&self) -> f32 {
        self.opacity()
    }
    fn border_w(&self) -> f32 {
        use crate::modules::virtual_keyboard::vk_config::Bind;
        self.num(&Bind::BorderWidth).max(0.5)
    }
    fn font_size(&self) -> f32 {
        self.font_size()
    }
    fn highlight(&self) -> bool {
        self.highlight()
    }
    fn resolve_style(&self, kd: &KeyDef, state: StyleState) -> ResolvedStyle {
        self.resolve_style(kd, state)
    }
    fn resolve_role(&self, role: &str, state: StyleState) -> ResolvedStyle {
        self.resolve_role(role, state)
    }
    fn skin_paint(
        &self,
        role: &str,
        state: StyleState,
        rect: Rect,
        shift: f32,
    ) -> Option<SkinDraw> {
        self.skin_paint(role, state, rect, shift)
    }
    fn map_paint(
        &self,
        key_rect: Rect,
        canvas: MapCanvas,
        shift: f32,
        state: StyleState,
        radius: f32,
        poly: Option<&[(f32, f32)]>,
    ) -> Option<SkinDraw> {
        self.map_paint(key_rect, canvas, shift, state, radius, poly)
    }
    fn press_sink_for(&self, role: &str) -> f32 {
        self.press_sink_for(role)
    }
}

fn state_name(s: StyleState) -> &'static str {
    match s {
        StyleState::Idle => "idle",
        StyleState::Pressed => "pressed",
        StyleState::Locked => "locked",
    }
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

pub(crate) fn draw_plate<C: PlateCanvas + ?Sized, S: PlateStyle + ?Sized>(
    c: &mut C,
    style: &S,
    spec: &PlateDraw,
) {
    let legacy = style.legacy();
    let highlight = style.highlight();
    let border_w = style.border_w().max(0.5);
    let bw = c.physical_len(border_w);
    let map_canvas = MapCanvas::of_rects(
        spec.keys
            .iter()
            .map(|k| k.rect)
            .chain(spec.backdrop.as_ref().map(|b| b.rect)),
    );

    c.push_alpha(style.opacity());

    if let Some(bd) = &spec.backdrop {
        let st = style.resolve_role(bd.role, StyleState::Idle);
        let r = bd.radius.max(0.0);
        let body_map = map_canvas.and_then(|canvas| {
            style.map_paint(
                bd.rect,
                canvas,
                0.0,
                StyleState::Idle,
                cap_fill_radius(r, bw),
                bd.poly,
            )
        });
        if let Some(sd) = body_map {
            if st.fill.a() > 0 {
                if let Some(poly) = bd.poly {
                    c.fill_poly(&poly_points(poly, bd.rect), st.fill);
                } else {
                    c.fill_round_rect(bd.rect, r, st.fill);
                }
            }
            for (bmp, rr) in &sd.parts {
                c.image(bmp.clone(), *rr, 1.0);
            }
            if let Some(poly) = bd.poly {
                c.stroke_poly(
                    &poly_points(poly, bd.rect),
                    c.logical_len(POLY_BORDER_W),
                    st.border,
                );
            } else if st.border.a() > 0 {
                c.stroke_round_rect(bd.rect, r, bw, st.border);
            }
        } else if let Some(poly) = bd.poly {
            let pts = poly_points(poly, bd.rect);
            c.fill_poly(&pts, st.fill);
            c.stroke_poly(&pts, c.logical_len(POLY_BORDER_W), st.border);
        } else {
            c.fill_round_rect(bd.rect, r, st.fill);
            c.stroke_round_rect(bd.rect, r, bw, st.border);
        }
    }

    for k in spec.keys {
        let pressed = highlight && k.glow > 0.0;
        let state = if pressed {
            StyleState::Pressed
        } else if k.def.code == crate::core::events::KeyCode::CapsLock && spec.caps {
            StyleState::Locked
        } else {
            StyleState::Idle
        };
        let st = style.resolve_style(k.def, state);
        let sn = state_name(state);
        let is_mouse = k.def.role.starts_with("mouse");
        let radius = if legacy {
            style.legacy_num(&k.def.role, sn, "radius", 0.16) * k.rect.h
        } else {
            c.logical_len(st.radius)
        };
        let depth = if st.side.a() > 0 {
            c.logical_len(st.depth)
        } else {
            0.0
        };
        let shift = if k.down {
            c.logical_len(style.press_sink_for(&k.def.role))
        } else {
            0.0
        };

        let mut inner = k.rect;
        let map = if legacy {
            None
        } else {
            map_canvas.and_then(|canvas| {
                style.map_paint(
                    k.rect,
                    canvas,
                    shift,
                    state,
                    cap_fill_radius(radius, bw),
                    k.poly,
                )
            })
        };
        let skin = if !legacy && map.is_none() && k.poly.is_none() {
            style.skin_paint(&k.def.role, state, k.rect, shift)
        } else {
            None
        };
        let skin_on = skin.is_some() || map.is_some();

        if let Some(sd) = map {
            if let Some(poly) = k.poly {
                for (bmp, rr) in &sd.parts {
                    c.image(bmp.clone(), *rr, 1.0);
                }
                let pts = poly_points(
                    poly,
                    Rect::new(k.rect.x, k.rect.y + shift, k.rect.w, k.rect.h),
                );
                c.stroke_poly(&pts, c.logical_len(POLY_BORDER_W), st.border);
            } else {
                let (stroke_rect, stroke_w, inner_rect) = cap_rects(k.rect, radius, bw);
                if st.fill.a() > 0 {
                    c.fill_round_rect(
                        Rect::new(
                            inner_rect.x,
                            inner_rect.y + shift,
                            inner_rect.w,
                            inner_rect.h,
                        ),
                        cap_fill_radius(radius, bw),
                        st.fill,
                    );
                }
                for (bmp, _r) in &sd.parts {
                    let img_rect = map_image_target_rect(k.rect, radius, bw);
                    c.image(
                        bmp.clone(),
                        Rect::new(img_rect.x, img_rect.y + shift, img_rect.w, img_rect.h),
                        1.0,
                    );
                }
                if st.border.a() > 0 {
                    c.stroke_round_rect(
                        Rect::new(
                            stroke_rect.x,
                            stroke_rect.y + shift,
                            stroke_rect.w,
                            stroke_rect.h,
                        ),
                        radius,
                        stroke_w,
                        st.border,
                    );
                }
            }
            inner = Rect::new(k.rect.x, k.rect.y + sd.shift, k.rect.w, k.rect.h);
        } else if let Some(sd) = skin {
            for (bmp, rr) in &sd.parts {
                c.image(bmp.clone(), *rr, 1.0);
            }
            inner = Rect::new(k.rect.x, k.rect.y + sd.shift, k.rect.w, k.rect.h);
        } else if let Some(poly) = k.poly {
            let cap_rect = Rect::new(k.rect.x, k.rect.y + shift, k.rect.w, k.rect.h);
            if depth > 0.0 {
                let side_rect = Rect::new(k.rect.x, k.rect.y + depth, k.rect.w, k.rect.h);
                c.fill_poly(&poly_points(poly, side_rect), st.side);
            }
            let pts = poly_points(poly, cap_rect);
            c.fill_poly(&pts, st.fill);
            if st.border.a() > 0 {
                c.stroke_poly(&pts, c.logical_len(POLY_BORDER_W), st.border);
            }
            inner = Rect::new(inner.x, inner.y + shift, inner.w, inner.h);
        } else if spec.compact && !is_mouse {
            // 紧凑桌宠样式：上窄下宽的台体（桌宠专属显示形态）。
            let h = k.rect.h * 0.45;
            let inset = k.rect.w * 0.10;
            let body = k.rect;
            let top = Rect::new(
                k.rect.x + inset,
                k.rect.y,
                k.rect.w - inset * 2.0,
                k.rect.h - h,
            );
            let side = shade(st.fill, if pressed { 0.68 } else { 0.58 });
            c.fill_round_rect(body, radius, side);
            c.fill_round_rect(top, radius * 0.8, st.fill);
            c.stroke_round_rect(top, radius * 0.8, bw, st.border);
        } else {
            if depth > 0.0 {
                c.fill_round_rect(
                    Rect::new(k.rect.x, k.rect.y + depth, k.rect.w, k.rect.h),
                    radius,
                    st.side,
                );
            }
            let (stroke_rect, stroke_w, inner_rect) = cap_rects(k.rect, radius, bw);
            let stroke_rect = Rect::new(
                stroke_rect.x,
                stroke_rect.y + shift,
                stroke_rect.w,
                stroke_rect.h,
            );
            inner = Rect::new(
                inner_rect.x,
                inner_rect.y + shift,
                inner_rect.w,
                inner_rect.h,
            );
            if st.fill.a() > 0 {
                c.fill_round_rect(inner, cap_fill_radius(radius, bw), st.fill);
            }
            if st.border.a() > 0 {
                c.stroke_round_rect(stroke_rect, radius, stroke_w, st.border);
            }
        }

        if spec.show_legends && !k.label.is_empty() {
            let font = if legacy {
                k.rect.h
                    * style.legacy_num(
                        &k.def.role,
                        sn,
                        "font_ratio",
                        KEYBOARD_PET_KEY_FONT_RATIO_DEFAULT,
                    )
            } else {
                c.logical_len(style.font_size())
            };
            let text = if legacy && is_mouse {
                Argb::TRANSPARENT
            } else {
                st.text
            };
            if text.a() > 0 {
                if skin_on {
                    if let Some(outline) = st.text_outline.filter(|c| c.a() > 0) {
                        let d = c.physical_len(1.0);
                        for (dx, dy) in [
                            (-1.0, -1.0),
                            (0.0, -1.0),
                            (1.0, -1.0),
                            (-1.0, 0.0),
                            (1.0, 0.0),
                            (-1.0, 1.0),
                            (0.0, 1.0),
                            (1.0, 1.0),
                        ] {
                            c.text_in_box(
                                Rect::new(inner.x + dx * d, inner.y + dy * d, inner.w, inner.h),
                                k.label,
                                font,
                                outline,
                                k.def.italic,
                            );
                        }
                    }
                }
                c.text_in_box(inner, k.label, font, text, k.def.italic);
            }
        }
    }

    if let Some(ind) = &spec.indicator {
        let st = style.resolve_role(ind.role, StyleState::Idle);
        let color = if st.border.a() > 0 {
            st.border
        } else {
            st.fill
        };
        let center = Point::new(ind.center.0, ind.center.1);
        let r = ind.diameter * 0.5;
        let stroke_w = c.logical_len(POLY_BORDER_W);
        if legacy {
            if ind.style == "arrow" {
                for i in 0..4 {
                    let a = i as f32 * std::f32::consts::FRAC_PI_2;
                    let tip = Point::new(center.x + a.cos() * r, center.y + a.sin() * r);
                    let l = Point::new(
                        center.x + (a + 0.5).cos() * r * 0.45,
                        center.y + (a + 0.5).sin() * r * 0.45,
                    );
                    let rr = Point::new(
                        center.x + (a - 0.5).cos() * r * 0.45,
                        center.y + (a - 0.5).sin() * r * 0.45,
                    );
                    c.fill_poly(&[tip, l, rr], st.fill);
                }
                c.fill_circle(center, r * 0.28, color);
            } else {
                c.fill_circle(center, r, st.fill);
                c.fill_circle(center, r * 0.45, color);
            }
            c.pop_alpha();
            return;
        }
        let moving = spec.move_dir.0.abs() > 0.01 || spec.move_dir.1.abs() > 0.01;
        if ind.style == "arrow" {
            let arms = [(0.0f32, -1.0f32), (1.0, 0.0), (0.0, 1.0), (-1.0, 0.0)];
            for (ax, ay) in arms {
                let lit = moving && (spec.move_dir.0 * ax + spec.move_dir.1 * ay) > 0.35;
                let tip = Point::new(center.x + ax * r, center.y + ay * r);
                let base_c =
                    Point::new(center.x + ax * r * 0.34, center.y + ay * r * 0.34);
                let (px, py) = (-ay, ax);
                let half = ind.diameter * 0.11;
                let left = Point::new(base_c.x + px * half, base_c.y + py * half);
                let right = Point::new(base_c.x - px * half, base_c.y - py * half);
                let tri = [tip, left, right];
                if lit {
                    c.fill_poly(&tri, color);
                } else {
                    c.stroke_poly(&tri, stroke_w, color);
                }
            }
        } else {
            c.stroke_ring(center, r, stroke_w, color);
            let (dx, dy) = if moving {
                let len = (spec.move_dir.0 * spec.move_dir.0
                    + spec.move_dir.1 * spec.move_dir.1)
                    .sqrt()
                    .max(1e-6);
                (
                    spec.move_dir.0 / len * r * 0.45,
                    spec.move_dir.1 / len * r * 0.45,
                )
            } else {
                (0.0, 0.0)
            };
            let dot_r = r * 0.13;
            let dot = Point::new(center.x + dx, center.y + dy);
            c.stroke_ring(dot, dot_r, stroke_w, color);
            let dot_pts: Vec<Point> = (0..10)
                .map(|i| {
                    let a = std::f32::consts::TAU * i as f32 / 10.0;
                    Point::new(dot.x + dot_r * a.cos(), dot.y + dot_r * a.sin())
                })
                .collect();
            c.fill_poly(&dot_pts, color);
        }
    }
    c.pop_alpha();
}
