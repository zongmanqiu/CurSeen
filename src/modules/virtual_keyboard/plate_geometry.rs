//! 统一键盘板几何：虚拟键盘与桌宠共用同一套「布局 × 单位/空隙」换算。
//!
//! 输出为内容局部坐标（左上角 0,0，单位由调用方给：虚拟键盘给物理像素，
//! 桌宠给场景像素）；摆放/吸附/缩放由各自壳完成，不再各写一套行内排布。

use crate::core::geometry::Rect;
use crate::modules::virtual_keyboard::layout::{Backdrop, DirectionIndicator, KeyDef, Layout};

/// 一颗键的几何 + 定义（顺序与布局行/键一致）。
#[derive(Clone, Debug)]
pub(crate) struct PlateKeyGeom {
    pub def: KeyDef,
    pub rect: Rect,
}

#[derive(Clone, Debug)]
pub(crate) struct PlateBackdropGeom {
    pub rect: Rect,
    pub raw_radius: f32,
    pub poly: Option<Vec<(f32, f32)>>,
    pub role: String,
}

#[derive(Clone, Debug)]
pub(crate) struct PlateIndicatorGeom {
    pub center: (f32, f32),
    pub diameter: f32,
    pub style: String,
    pub role: String,
}

/// 整块键盘板的未摆放几何（内容左上角 = (0,0)）。
#[derive(Clone, Debug)]
pub(crate) struct PlateGeometry {
    pub keys: Vec<PlateKeyGeom>,
    pub backdrop: Option<PlateBackdropGeom>,
    pub indicator: Option<PlateIndicatorGeom>,
    pub width: f32,
    pub height: f32,
    #[allow(dead_code)]
    pub mouse_shift: (f32, f32),
}

impl PlateGeometry {
    pub(crate) fn empty(_unit: f32, _gap: f32) -> Self {
        Self {
            keys: Vec::new(),
            backdrop: None,
            indicator: None,
            width: 0.0,
            height: 0.0,
            mouse_shift: (0.0, 0.0),
        }
    }

    /// 从布局 + 单位/空隙构建。`unit`/`gap` 用同一量纲（物理像素或场景像素）。
    pub(crate) fn build(layout: &Layout, unit: f32, gap: f32) -> Option<Self> {
        if layout.rows.is_empty() {
            return None;
        }
        let step = unit + gap;
        let mouse_anchor = layout
            .backdrop
            .as_ref()
            .map(|b: &Backdrop| (b.x, b.y))
            .or_else(|| {
                layout
                    .rows
                    .iter()
                    .flat_map(|row| row.keys.iter())
                    .find(|k| k.role.starts_with("mouse"))
                    .and_then(|k| k.at)
            })
            .unwrap_or((0.0, 0.0));
        let mouse_shift = (mouse_anchor.0 * gap, mouse_anchor.1 * gap);

        let mut total_w = 0.0f32;
        let mut total_h = 0.0f32;
        let mut keys = Vec::new();
        let snap = |x: f32, y: f32, w: f32, h: f32| Rect::new(x, y, w, h);
        for (r, row) in layout.rows.iter().enumerate() {
            let mut x_u = 0.0f32;
            for k in &row.keys {
                x_u += k.pad;
                let (ux, uy) = k.at.unwrap_or((x_u, r as f32));
                let (x, y, w, h) = if k.role.starts_with("mouse") {
                    (
                        ux * unit + mouse_shift.0,
                        uy * unit + mouse_shift.1,
                        k.w * unit,
                        k.h * unit,
                    )
                } else {
                    (
                        ux * step,
                        uy * step,
                        k.w * unit + (k.w - 1.0).max(0.0) * gap,
                        k.h * unit + (k.h - 1.0).max(0.0) * gap,
                    )
                };
                // 包围盒按未平移的锚定口径算（与虚拟键盘放置同源；shift 只决定鼠标件落点）。
                let (bx, by) = if k.role.starts_with("mouse") {
                    (ux * unit, uy * unit)
                } else {
                    (x, y)
                };
                let _ = (x, y);
                let rect = snap(x, y, w, h);
                total_w_max(&mut total_w, bx + w);
                total_h_max(&mut total_h, by + h);
                keys.push(PlateKeyGeom {
                    def: k.clone(),
                    rect,
                });
                x_u += k.w;
            }
        }
        let backdrop = layout.backdrop.as_ref().map(|b: &Backdrop| {
            let x = b.x * unit + mouse_shift.0;
            let y = b.y * unit + mouse_shift.1;
            let w = b.w * unit;
            let h = b.h * unit;
            total_w_max(&mut total_w, b.x * unit + w);
            total_h_max(&mut total_h, b.y * unit + h);
            PlateBackdropGeom {
                rect: Rect::new(x, y, w, h),
                raw_radius: b.radius,
                poly: b.poly.clone(),
                role: b.role.clone(),
            }
        });
        let indicator = layout.indicator.as_ref().map(|i: &DirectionIndicator| {
            let cx = i.at.0 * unit + mouse_shift.0;
            let cy = i.at.1 * unit + mouse_shift.1;
            let diameter = i.size * unit;
            total_w_max(&mut total_w, i.at.0 * unit + diameter / 2.0);
            total_h_max(&mut total_h, i.at.1 * unit + diameter / 2.0);
            PlateIndicatorGeom {
                center: (cx, cy),
                diameter,
                style: i.style.clone(),
                role: i.role.clone(),
            }
        });
        if total_w <= 0.0 || total_h <= 0.0 {
            return None;
        }
        Some(Self {
            keys,
            backdrop,
            indicator,
            width: total_w,
            height: total_h,
            mouse_shift,
        })
    }

    /// 含鼠标位移后的实际内容外沿（桌宠板铺满画布的自适应上限用）。
    pub(crate) fn shifted_extent(&self) -> (f32, f32) {
        let mut w = 0.0f32;
        let mut h = 0.0f32;
        for k in &self.keys {
            w = w.max(k.rect.x + k.rect.w);
            h = h.max(k.rect.y + k.rect.h);
        }
        if let Some(b) = &self.backdrop {
            w = w.max(b.rect.x + b.rect.w);
            h = h.max(b.rect.y + b.rect.h);
        }
        if let Some(i) = &self.indicator {
            w = w.max(i.center.0 + i.diameter / 2.0);
            h = h.max(i.center.1 + i.diameter / 2.0);
        }
        (w, h)
    }

    /// 整板平移 + 统一缩放（bezel 内衬也在这里并入：先按内容建，再缩放到最终单位）。
    pub(crate) fn translated(mut self, dx: f32, dy: f32) -> Self {
        for k in &mut self.keys {
            k.rect.x += dx;
            k.rect.y += dy;
        }
        if let Some(b) = &mut self.backdrop {
            b.rect.x += dx;
            b.rect.y += dy;
        }
        if let Some(i) = &mut self.indicator {
            i.center.0 += dx;
            i.center.1 += dy;
        }
        self
    }
}

fn total_w_max(total: &mut f32, v: f32) {
    if v > *total {
        *total = v;
    }
}

fn total_h_max(total: &mut f32, v: f32) {
    if v > *total {
        *total = v;
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::events::KeyCode;
    use crate::modules::virtual_keyboard::layout::{KeyDef, Layout, Row};

    fn sample_layout() -> Layout {
        let mut mouse = KeyDef::new(KeyCode::MouseLeft, "L", "L");
        mouse.w = 0.5;
        mouse.h = 0.8;
        mouse.role = "mouse.button.left".into();
        mouse.at = Some((2.0, 1.0));
        let mut key = KeyDef::new(KeyCode::Char('a'), "a", "A");
        key.w = 2.0;
        key.role = "key.input.alpha".into();
        Layout {
            id: "t".into(),
            label: "t".into(),
            rows: vec![Row {
                keys: vec![key, mouse],
            }],
            backdrop: None,
            indicator: None,
            outline: false,
        }
    }

    #[test]
    fn build_scales_gap_and_mouse_anchor_and_translate_shifts_everything() {
        let lay = sample_layout();
        let g = PlateGeometry::build(&lay, 10.0, 2.0).expect("geometry");
        assert_eq!(g.keys.len(), 2);
        // 键盘键按 step 排：2u 宽 = 2*10 + 1*2 = 22。
        assert!((g.keys[0].rect.w - 22.0).abs() < 1e-4);
        // 鼠标锚点 at=(2,1) 随 gap 平移 (2*2, 1*2)=(4,2)，尺寸只按 unit。
        assert!((g.keys[1].rect.x - (2.0 * 10.0 + 4.0)).abs() < 1e-4);
        assert!((g.keys[1].rect.y - (1.0 * 10.0 + 2.0)).abs() < 1e-4);
        assert!((g.keys[1].rect.w - 5.0).abs() < 1e-4);
        assert_eq!(g.mouse_shift, (4.0, 2.0));
        // 平移后所有键/外沿一起移动。
        let (w0, h0) = g.shifted_extent();
        let shifted = g.clone().translated(7.0, 9.0);
        assert!((shifted.keys[0].rect.x - (g.keys[0].rect.x + 7.0)).abs() < 1e-4);
        assert!((shifted.keys[1].rect.y - (g.keys[1].rect.y + 9.0)).abs() < 1e-4);
        let (w1, h1) = shifted.shifted_extent();
        assert!((w1 - (w0 + 7.0)).abs() < 1e-4);
        assert!((h1 - (h0 + 9.0)).abs() < 1e-4);
    }
}
