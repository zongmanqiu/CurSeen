//! 虚拟键盘的 3D 投影画布：把共享键盘板渲染器画到带透视的屏幕上。
//!
//! 平面（视角为 0）仍走 [`super::VkPlateCanvas`] 的物理像素快路径；非零视角时
//! 用与桌宠同一份 [`super::projection::Projection`] 投影矩形/多边形/位图/文字。

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use crate::core::color::Argb;
use crate::core::draw::DrawList;
use crate::core::geometry::{Point, Rect};
use crate::core::image::RgbaBitmap;

use super::plate::PlateCanvas;
use super::projection::{round_rect_points, warp_quad, Projection};

pub(crate) type TextCache = RefCell<HashMap<(String, i32, u32), Rc<RgbaBitmap>>>;

pub(crate) struct ProjectedVkCanvas<'a> {
    list: &'a mut DrawList,
    proj: &'a Projection,
    dpi: f32,
    text_cache: &'a TextCache,
}

impl<'a> ProjectedVkCanvas<'a> {
    pub(crate) fn new(
        list: &'a mut DrawList,
        proj: &'a Projection,
        dpi: f32,
        text_cache: &'a TextCache,
    ) -> Self {
        Self {
            list,
            proj,
            dpi,
            text_cache,
        }
    }

    fn project_pts(&self, pts: &[Point]) -> Vec<Point> {
        let raw: Vec<(f32, f32)> = pts.iter().map(|p| (p.x, p.y)).collect();
        self.proj.project_poly(&raw)
    }

    fn label(&self, text: &str, px: i32, rgb: u32) -> Option<Rc<RgbaBitmap>> {
        let key = (text.to_string(), px, rgb);
        let cached = self.text_cache.borrow().get(&key).cloned();
        if let Some(v) = cached {
            return Some(v);
        }
        let color = (
            ((rgb >> 16) & 0xFF) as u8,
            ((rgb >> 8) & 0xFF) as u8,
            (rgb & 0xFF) as u8,
        );
        let v = crate::platform::text_raster::render_label(text, px, color).map(Rc::new)?;
        let mut m = self.text_cache.borrow_mut();
        if m.len() > 512 {
            m.clear();
        }
        m.insert(key, v.clone());
        Some(v)
    }
}

impl PlateCanvas for ProjectedVkCanvas<'_> {
    fn push_alpha(&mut self, a: f32) {
        self.list.push_alpha(a);
    }
    fn pop_alpha(&mut self) {
        self.list.pop_alpha();
    }
    fn logical_len(&self, logical: f32) -> f32 {
        logical * self.dpi
    }
    fn physical_len(&self, px: f32) -> f32 {
        px
    }
    fn fill_poly(&mut self, pts: &[Point], color: Argb) {
        if color.a() == 0 || pts.len() < 3 {
            return;
        }
        let projected = self.project_pts(pts);
        self.list.fill_polygon(&projected, color);
    }
    fn stroke_poly(&mut self, pts: &[Point], width: f32, color: Argb) {
        if color.a() == 0 || pts.len() < 2 {
            return;
        }
        let mut ring = self.project_pts(pts);
        if let Some(first) = ring.first().copied() {
            ring.push(first);
        }
        let w = width.max(1.0);
        self.list.draw_polyline_ref(&ring, w, color);
    }
    fn fill_round_rect(&mut self, rect: Rect, radius: f32, color: Argb) {
        if color.a() == 0 {
            return;
        }
        let pts = round_rect_points(rect, radius);
        let projected = self.proj.project_poly(&pts);
        if projected.len() >= 3 {
            self.list.fill_polygon(&projected, color);
        }
    }
    fn stroke_round_rect(&mut self, rect: Rect, radius: f32, width: f32, color: Argb) {
        if color.a() == 0 {
            return;
        }
        let pts = round_rect_points(rect, radius);
        let mut ring = self.proj.project_poly(&pts);
        if let Some(first) = ring.first().copied() {
            ring.push(first);
        }
        let w = width.max(1.0);
        self.list.draw_polyline_ref(&ring, w, color);
    }
    fn image(&mut self, bmp: Rc<RgbaBitmap>, rect: Rect, alpha: f32) {
        let quad = self.proj.quad(rect);
        if let Some((out, at)) = warp_quad(&bmp, quad, true) {
            let r = Rect::new(at.x, at.y, out.w as f32, out.h as f32);
            self.list.pixel_image(Rc::new(out), r, alpha);
        }
    }
    fn text_in_box(&mut self, rect: Rect, text: &str, font: f32, color: Argb, italic: bool) {
        if text.is_empty() || color.a() == 0 {
            return;
        }
        let quad = self.proj.quad(rect);
        let x_axis = (
            (quad[1].x - quad[0].x + quad[2].x - quad[3].x) / 2.0,
            (quad[1].y - quad[0].y + quad[2].y - quad[3].y) / 2.0,
        );
        let y_axis = (
            (quad[3].x - quad[0].x + quad[2].x - quad[1].x) / 2.0,
            (quad[3].y - quad[0].y + quad[2].y - quad[1].y) / 2.0,
        );
        let x_len = x_axis.0.hypot(x_axis.1).max(0.001);
        let y_len = y_axis.0.hypot(y_axis.1).max(0.001);
        let target_h0 = y_len * font / rect.h.max(1.0);
        let px0 = target_h0.round().clamp(6.0, 96.0) as i32;
        let rgb = ((color.r() as u32) << 16) | ((color.g() as u32) << 8) | color.b() as u32;
        let Some(label0) = self.label(text, px0, rgb) else {
            return;
        };
        let aspect0 = label0.w as f32 / label0.h.max(1) as f32;
        // 长图例被键帽宽度截断时高度同比缩小；px 也随之重算，字才不会被压扁。
        let (target_w, target_h) = fit_legend(target_h0, aspect0, x_len * LEGEND_WIDTH_FILL);
        let px = target_h.round().clamp(6.0, 96.0) as i32;
        let Some(label) = self.label(text, px, rgb) else {
            return;
        };
        let (cx, cy) = (
            (quad[0].x + quad[1].x + quad[2].x + quad[3].x) / 4.0,
            (quad[0].y + quad[1].y + quad[2].y + quad[3].y) / 4.0,
        );
        let hx = (
            x_axis.0 / x_len * target_w / 2.0,
            x_axis.1 / x_len * target_w / 2.0,
        );
        let hy = (
            y_axis.0 / y_len * target_h / 2.0,
            y_axis.1 / y_len * target_h / 2.0,
        );
        let mut inset = [
            Point::new(cx - hx.0 - hy.0, cy - hx.1 - hy.1),
            Point::new(cx + hx.0 - hy.0, cy + hx.1 - hy.1),
            Point::new(cx + hx.0 + hy.0, cy + hx.1 + hy.1),
            Point::new(cx - hx.0 + hy.0, cy - hx.1 + hy.1),
        ];
        if italic {
            let slant = target_h * 0.22;
            let sx = x_axis.0 / x_len * slant;
            let sy = x_axis.1 / x_len * slant;
            inset[0] = Point::new(inset[0].x + sx, inset[0].y + sy);
            inset[1] = Point::new(inset[1].x + sx, inset[1].y + sy);
        }
        if let Some((out, at)) = warp_quad(&label, inset, false) {
            let r = Rect::new(at.x, at.y, out.w as f32, out.h as f32);
            self.list
                .pixel_image(Rc::new(out), r, color.a() as f32 / 255.0);
        }
    }
    fn fill_circle(&mut self, center: Point, radius: f32, color: Argb) {
        if color.a() == 0 {
            return;
        }
        let pts: Vec<(f32, f32)> = (0..20)
            .map(|i| {
                let a = i as f32 / 20.0 * std::f32::consts::TAU;
                (center.x + radius * a.cos(), center.y + radius * a.sin())
            })
            .collect();
        let projected = self.proj.project_poly(&pts);
        self.list.fill_polygon(&projected, color);
    }
    fn stroke_ring(&mut self, center: Point, radius: f32, width: f32, color: Argb) {
        if color.a() == 0 {
            return;
        }
        let pts: Vec<(f32, f32)> = (0..20)
            .map(|i| {
                let a = i as f32 / 20.0 * std::f32::consts::TAU;
                (center.x + radius * a.cos(), center.y + radius * a.sin())
            })
            .collect();
        let mut ring = self.proj.project_poly(&pts);
        if let Some(first) = ring.first().copied() {
            ring.push(first);
        }
        let w = width.max(1.0);
        self.list.draw_polyline_ref(&ring, w, color);
    }
}

/// 图例在键帽内的可用宽度占比（两侧各留 2%）。
const LEGEND_WIDTH_FILL: f32 = 0.96;

/// 图例目标尺寸：宽超过键帽可用宽度时，高度按**同一比例**缩小。
///
/// 只夹宽度不缩高度会把长图例横向压扁（宽高比失真）；返回 `(宽, 高)`。
fn fit_legend(target_h: f32, aspect: f32, max_w: f32) -> (f32, f32) {
    let w = target_h * aspect;
    if max_w > 0.0 && w > max_w {
        (max_w, target_h * (max_w / w))
    } else {
        (w, target_h)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legend_height_shrinks_with_width_when_truncated() {
        let (w, h) = fit_legend(10.0, 4.0, 20.0);
        assert!((w - 20.0).abs() < 1e-4, "宽度应夹到可用宽度，实得 {w}");
        assert!((h - 5.0).abs() < 1e-4, "截断时高度必须同比缩小，实得 {h}");
        assert!((w / h - 4.0).abs() < 1e-4, "宽高比必须保持，实得 {}", w / h);

        let (w2, h2) = fit_legend(10.0, 1.0, 20.0);
        assert!(
            (w2 - 10.0).abs() < 1e-4 && (h2 - 10.0).abs() < 1e-4,
            "未截断时应原样返回，实得 ({w2}, {h2})"
        );
    }
}
