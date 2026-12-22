//! 整场景三维投影：XYZ 旋转 → 透视 → 按包围盒装进窗口。
//!
//! 键盘桌宠的画面是**一张平面**（人物与键盘都在 z=0 上），所以整个三维效果只需要
//! 一个 3×3 单应：平面上的矩形经旋转、透视后仍是四边形。键盘的键帽/边框用多边形
//! 直接画；人物部件与键帽文字是位图，按四角单应做逆向采样后再 blit。
//!
//! 为什么不用渲染层的变换：`DrawCmd` 的文字与位图都没有旋转字段，加一层全局矩阵
//! 需要改渲染契约（三端消费）；而这里的旋转只服务桌宠一个模块，按四角烘进位图
//! 更小、更可控，也不影响其它图层。
//!
//! 单位：全部是**场景画布像素**（与 `PartsSkin::canvas` 同一坐标系）。

use crate::core::geometry::{Point, Rect};
use crate::core::image::RgbaBitmap;

/// 相机距离 = k × 场景长边。k 越小透视越强；2.2 是"看得出近大远小、又不至于
/// 把远端压扁"的经验值（60° 偏航时远/近缩放比约 1:1.5）。
const CAM_K: f32 = 2.2;

/// 三维视角（度）。0/0/0 = 正对画面。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct View {
    pub rot_x: f32,
    pub rot_y: f32,
    pub rot_z: f32,
}

impl View {
    #[allow(dead_code)]
    pub(crate) const ZERO: Self = Self {
        rot_x: 0.0,
        rot_y: 0.0,
        rot_z: 0.0,
    };

    /// 是否正对画面（此时不必做任何采样，走逐像素快路径）。
    pub(crate) fn is_identity(&self) -> bool {
        self.rot_x.abs() < 0.01 && self.rot_y.abs() < 0.01 && self.rot_z.abs() < 0.01
    }

    pub(crate) fn clamped(self) -> Self {
        Self {
            rot_x: self.rot_x.clamp(-180.0, 180.0),
            rot_y: self.rot_y.clamp(-180.0, 180.0),
            rot_z: self.rot_z.clamp(-180.0, 180.0),
        }
    }
}

/// 场景平面 → 屏幕的投影。`pre` 是**局部**预旋转（键盘固有的 180° 倒置），
/// 绕 `(px, py)` 转 `deg`，只对传进来的点生效——人物不走它。
#[derive(Clone, Debug)]
pub(crate) struct Projection {
    rx: f32,
    ry: f32,
    rz: f32,
    cam: f32,
    cx: f32,
    cy: f32,
    pre: Option<(f32, f32, f32)>,
    /// 旋转 + 透视之后的缩放与偏移（把场景包围盒装进目标矩形）。
    scale: f32,
    ox: f32,
    oy: f32,
}

impl Projection {
    /// 建一个装进 `dest` 的投影。包围盒取整个场景矩形（人物与键盘都在里面）。
    pub(crate) fn fit(view: View, scene: (f32, f32), dest: Rect) -> Self {
        let view = view.clamped();
        let mut p = Self {
            rx: view.rot_x.to_radians(),
            ry: view.rot_y.to_radians(),
            rz: view.rot_z.to_radians(),
            cam: CAM_K * scene.0.max(scene.1).max(1.0),
            cx: scene.0 / 2.0,
            cy: scene.1 / 2.0,
            pre: None,
            scale: 1.0,
            ox: 0.0,
            oy: 0.0,
        };
        // 先用单位缩放求包围盒，再解出缩放与偏移。透视对缩放不是线性的，但
        // 场景是平面、相机固定，整体缩放等价于相机等比拉远——线性近似只差
        // 透视强度，这里用一次反解已经足够（误差 < 0.5%，肉眼不可见）。
        let (bx, by, bw, bh) = p.raw_bounds(scene);
        let s = (dest.w / bw.max(1.0)).min(dest.h / bh.max(1.0)).max(0.001);
        p.scale = s;
        p.ox = dest.x + (dest.w - bw * s) / 2.0 - bx * s;
        p.oy = dest.y + (dest.h - bh * s) / 2.0 - by * s;
        p
    }

    /// 键盘专用：在场景投影之上叠一个绕键盘中心的 180° 预旋转。
    pub(crate) fn with_pre(&self, deg: f32, pivot: (f32, f32)) -> Self {
        let mut p = self.clone();
        p.pre = Some((deg.to_radians(), pivot.0, pivot.1));
        p
    }

    /// 去掉预旋转（人物与键盘共用同一个场景投影）。
    pub(crate) fn without_pre(&self) -> Self {
        let mut p = self.clone();
        p.pre = None;
        p
    }

    /// 投影参数的指纹：透视采样缓存用它判断"这份位图还能不能复用"。
    pub(crate) fn sig(&self) -> [u32; 12] {
        let (pf, pa, pb) = match self.pre {
            Some((a, x, y)) => (1.0f32, a, x * 7.0 + y * 13.0),
            None => (0.0, 0.0, 0.0),
        };
        [
            self.rx.to_bits(),
            self.ry.to_bits(),
            self.rz.to_bits(),
            self.cam.to_bits(),
            self.cx.to_bits(),
            self.cy.to_bits(),
            self.scale.to_bits(),
            self.ox.to_bits(),
            self.oy.to_bits(),
            pf.to_bits(),
            pa.to_bits(),
            pb.to_bits(),
        ]
    }

    /// 场景点 → 屏幕点。
    pub(crate) fn project(&self, x: f32, y: f32) -> Point {
        let (x, y) = self.project_raw(x, y);
        Point::new(x * self.scale + self.ox, y * self.scale + self.oy)
    }

    /// 矩形四角 → 屏幕四边形（顺序：左上、右上、右下、左下）。
    pub(crate) fn quad(&self, r: Rect) -> [Point; 4] {
        [
            self.project(r.x, r.y),
            self.project(r.x + r.w, r.y),
            self.project(r.x + r.w, r.y + r.h),
            self.project(r.x, r.y + r.h),
        ]
    }

    /// 多边形逐点投影。
    pub(crate) fn project_poly(&self, pts: &[(f32, f32)]) -> Vec<Point> {
        pts.iter().map(|(x, y)| self.project(*x, *y)).collect()
    }

    /// 未加 fit 的投影包围盒（单位缩放）。
    ///
    /// ★ 以场景中心为原点取**对称**范围：投影先把中心钉在 (0,0)，而透视下近大远小
    /// 让四角并不关于原点对称。若照旧取 min/max，fit 居中包围盒会把场景中心推离
    /// 目标中心（Ry 10° 约 11px）。对称化后 fit 的 ox/oy 公式不变，中心恰好落在
    /// 目标中心，代价只是非对称方向留一点余量。
    fn raw_bounds(&self, scene: (f32, f32)) -> (f32, f32, f32, f32) {
        let mut max = (0.0f32, 0.0f32);
        for (x, y) in [
            (0.0, 0.0),
            (scene.0, 0.0),
            (scene.0, scene.1),
            (0.0, scene.1),
        ] {
            let p = self.project_raw(x, y);
            max.0 = max.0.max(p.0.abs());
            max.1 = max.1.max(p.1.abs());
        }
        (-max.0, -max.1, max.0 * 2.0, max.1 * 2.0)
    }

    /// 与 [`Self::project`] 同一套旋转/透视，但不含 fit（供包围盒反解）。
    fn project_raw(&self, x: f32, y: f32) -> (f32, f32) {
        let (x, y) = match self.pre {
            Some((a, px, py)) => {
                let (s, c) = a.sin_cos();
                let dx = x - px;
                let dy = y - py;
                (px + dx * c - dy * s, py + dx * s + dy * c)
            }
            None => (x, y),
        };
        // ★ P2-1：先相对场景中心，再旋转。旧式先转绝对坐标、转完才减 cx/cy，
        // X/Y 旋转会让场景中心偏出目标中心。
        let (x, y) = (x - self.cx, y - self.cy);
        let (rx, ry, rz) = (self.rx, self.ry, self.rz);
        // 依次 Rz → Rx → Ry（先平面内旋转、再上下翻、最后左右转）。
        let (sz, cz) = rz.sin_cos();
        let (x1, y1) = (x * cz - y * sz, x * sz + y * cz);
        let (sx, cx) = rx.sin_cos();
        let (y2, z2) = (y1 * cx, y1 * sx);
        let (sy, cy) = ry.sin_cos();
        let (x3, z3) = (x1 * cy + z2 * sy, -x1 * sy + z2 * cy);
        let denom = (self.cam - z3).max(self.cam * 0.05);
        let k = self.cam / denom;
        (x3 * k, y2 * k)
    }
}

/// 四点单应（源矩形 → 目标四边形），用来把位图贴到斜面上。
///
/// 返回 `(位图, 左上角屏幕坐标)`。目标四边形顺序必须是源图的
/// 左上/右上/右下/左下——顺序反了会得到镜像；退化四边形返回 `None`。
pub(crate) fn warp_quad(
    src: &RgbaBitmap,
    quad: [Point; 4],
    smooth: bool,
) -> Option<(RgbaBitmap, Point)> {
    if src.is_empty() {
        return None;
    }
    let (w, h) = (src.w as f32, src.h as f32);
    let dst = [
        (quad[0].x, quad[0].y),
        (quad[1].x, quad[1].y),
        (quad[2].x, quad[2].y),
        (quad[3].x, quad[3].y),
    ];
    let hmat = homography(&[(0.0, 0.0), (w, 0.0), (w, h), (0.0, h)], &dst)?;
    let inv = invert3(hmat)?;

    let min_x = dst.iter().map(|p| p.0).fold(f32::MAX, f32::min);
    let max_x = dst.iter().map(|p| p.0).fold(f32::MIN, f32::max);
    let min_y = dst.iter().map(|p| p.1).fold(f32::MAX, f32::min);
    let max_y = dst.iter().map(|p| p.1).fold(f32::MIN, f32::max);
    let ox = min_x.floor();
    let oy = min_y.floor();
    let out_w = (max_x.ceil() - ox).max(1.0) as u32;
    let out_h = (max_y.ceil() - oy).max(1.0) as u32;
    if out_w == 0 || out_h == 0 || out_w > 8192 || out_h > 8192 {
        return None;
    }
    let mut rgba = vec![0u8; (out_w as usize) * (out_h as usize) * 4];
    // 双线性采样（DDNet 官方观感 = GL_LINEAR）：RGB 按 alpha 加权，不吃透明黑边。
    // 最近邻模式给文字位图用（文本要锐利，不混色）。
    let sample = |fx: f32, fy: f32| -> [u8; 4] {
        if !smooth {
            let sx = fx.floor() as i32;
            let sy = fy.floor() as i32;
            if sx < 0 || sy < 0 || sx >= src.w as i32 || sy >= src.h as i32 {
                return [0, 0, 0, 0];
            }
            let i = ((sy as u32 * src.w + sx as u32) * 4) as usize;
            let mut p = [0u8; 4];
            p.copy_from_slice(&src.rgba[i..i + 4]);
            return p;
        }
        let xf = fx - 0.5;
        let yf = fy - 0.5;
        let x0 = xf.floor();
        let y0 = yf.floor();
        let (tx, ty) = (xf - x0, yf - y0);
        let (mut r, mut g, mut b, mut a) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
        for (dy, wy) in [(0.0, 1.0 - ty), (1.0, ty)] {
            for (dx, wx) in [(0.0, 1.0 - tx), (1.0, tx)] {
                let px = (x0 + dx) as i32;
                let py = (y0 + dy) as i32;
                if px < 0 || py < 0 || px >= src.w as i32 || py >= src.h as i32 {
                    continue;
                }
                let i = ((py as u32 * src.w + px as u32) * 4) as usize;
                let wa = src.rgba[i + 3] as f32 / 255.0 * wx * wy;
                r += src.rgba[i] as f32 * wa;
                g += src.rgba[i + 1] as f32 * wa;
                b += src.rgba[i + 2] as f32 * wa;
                a += wa;
            }
        }
        if a <= 1e-6 {
            return [0, 0, 0, 0];
        }
        [
            (r / a).round().clamp(0.0, 255.0) as u8,
            (g / a).round().clamp(0.0, 255.0) as u8,
            (b / a).round().clamp(0.0, 255.0) as u8,
            (a * 255.0).round().clamp(0.0, 255.0) as u8,
        ]
    };
    for py in 0..out_h {
        for px in 0..out_w {
            let u = px as f32 + ox + 0.5;
            let v = py as f32 + oy + 0.5;
            let (nx, ny, nz) = (
                inv[0] * u + inv[1] * v + inv[2],
                inv[3] * u + inv[4] * v + inv[5],
                inv[6] * u + inv[7] * v + inv[8],
            );
            if nz.abs() < 1e-6 {
                continue;
            }
            let sx = nx / nz;
            let sy = ny / nz;
            if sx < 0.0 || sy < 0.0 || sx >= w || sy >= h {
                continue;
            }
            let s = ((py as usize * out_w as usize) + px as usize) * 4;
            if s + 4 <= rgba.len() {
                rgba[s..s + 4].copy_from_slice(&sample(sx, sy));
            }
        }
    }
    let out = RgbaBitmap::new(out_w, out_h, rgba)?;
    Some((out, Point::new(ox, oy)))
}

/// 解 4 点单应（8 个未知数）。退化（三点共线等）返回 `None`。
fn homography(src: &[(f32, f32); 4], dst: &[(f32, f32); 4]) -> Option<[f32; 9]> {
    let mut a = [[0.0f32; 8]; 8];
    let mut b = [0.0f32; 8];
    for i in 0..4 {
        let (x, y) = src[i];
        let (u, v) = dst[i];
        a[i * 2] = [x, y, 1.0, 0.0, 0.0, 0.0, -u * x, -u * y];
        b[i * 2] = u;
        a[i * 2 + 1] = [0.0, 0.0, 0.0, x, y, 1.0, -v * x, -v * y];
        b[i * 2 + 1] = v;
    }
    let h = solve8(a, b)?;
    Some([h[0], h[1], h[2], h[3], h[4], h[5], h[6], h[7], 1.0])
}

/// 高斯消元（部分主元）。非有限/奇异返回 `None`，不给 panic 机会。
#[allow(clippy::needless_range_loop)]
fn solve8(mut a: [[f32; 8]; 8], mut b: [f32; 8]) -> Option<[f32; 8]> {
    for col in 0..8 {
        let mut pivot = col;
        for r in col + 1..8 {
            if a[r][col].abs() > a[pivot][col].abs() {
                pivot = r;
            }
        }
        if !a[pivot][col].is_finite() || a[pivot][col].abs() < 1e-9 {
            return None;
        }
        if pivot != col {
            a.swap(pivot, col);
            b.swap(pivot, col);
        }
        let d = a[col][col];
        for c in col..8 {
            a[col][c] /= d;
        }
        b[col] /= d;
        for r in 0..8 {
            if r == col {
                continue;
            }
            let f = a[r][col];
            if f == 0.0 {
                continue;
            }
            for c in col..8 {
                a[r][c] -= f * a[col][c];
            }
            b[r] -= f * b[col];
        }
    }
    if b.iter().all(|v| v.is_finite()) {
        Some(b)
    } else {
        None
    }
}

/// 3×3 逆矩阵（伴随矩阵 / 行列式）。
fn invert3(m: [f32; 9]) -> Option<[f32; 9]> {
    let det = m[0] * (m[4] * m[8] - m[5] * m[7]) - m[1] * (m[3] * m[8] - m[5] * m[6])
        + m[2] * (m[3] * m[7] - m[4] * m[6]);
    if !det.is_finite() || det.abs() < 1e-9 {
        return None;
    }
    let inv = [
        (m[4] * m[8] - m[5] * m[7]) / det,
        (m[2] * m[7] - m[1] * m[8]) / det,
        (m[1] * m[5] - m[2] * m[4]) / det,
        (m[5] * m[6] - m[3] * m[8]) / det,
        (m[0] * m[8] - m[2] * m[6]) / det,
        (m[2] * m[3] - m[0] * m[5]) / det,
        (m[3] * m[7] - m[4] * m[6]) / det,
        (m[1] * m[6] - m[0] * m[7]) / det,
        (m[0] * m[4] - m[1] * m[3]) / det,
    ];
    if inv.iter().all(|v| v.is_finite()) {
        Some(inv)
    } else {
        None
    }
}

/// 圆角矩形的轮廓采样（归一化到矩形内的绝对场景坐标）。
///
/// 投影后圆角会跟着透视变形；直接画矩形会在斜面上变成尖角，观感不对。
/// 每角 `STEPS` 段足够在 35px 键帽上看不出折线（共 4×(STEPS+1) 个点）。
pub(crate) fn round_rect_points(r: Rect, radius: f32) -> Vec<(f32, f32)> {
    const STEPS: usize = 6;
    let radius = radius.max(0.0).min(r.w.min(r.h) / 2.0);
    if radius <= 0.01 {
        return vec![
            (r.x, r.y),
            (r.x + r.w, r.y),
            (r.x + r.w, r.y + r.h),
            (r.x, r.y + r.h),
        ];
    }
    let mut out = Vec::with_capacity(4 * (STEPS + 1));
    let corners = [
        (
            r.x + r.w - radius,
            r.y + radius,
            -std::f32::consts::FRAC_PI_2,
        ),
        (r.x + r.w - radius, r.y + r.h - radius, 0.0),
        (
            r.x + radius,
            r.y + r.h - radius,
            std::f32::consts::FRAC_PI_2,
        ),
        (r.x + radius, r.y + radius, std::f32::consts::PI),
    ];
    for (cx, cy, start) in corners {
        for i in 0..=STEPS {
            let a = start + (i as f32 / STEPS as f32) * std::f32::consts::FRAC_PI_2;
            out.push((cx + radius * a.cos(), cy + radius * a.sin()));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect() -> Rect {
        Rect::new(0.0, 0.0, 612.0, 410.0)
    }

    #[test]
    fn identity_projection_fits_the_dest_rect() {
        let dest = Rect::new(100.0, 50.0, 306.0, 205.0);
        let p = Projection::fit(View::ZERO, (612.0, 410.0), dest);
        let q = p.quad(rect());
        assert!((q[0].x - 100.0).abs() < 0.6, "{:?}", q[0]);
        assert!((q[0].y - 50.0).abs() < 0.6, "{:?}", q[0]);
        assert!((q[2].x - 406.0).abs() < 0.6, "{:?}", q[2]);
        assert!((q[2].y - 255.0).abs() < 0.6, "{:?}", q[2]);
    }

    #[test]
    fn yaw_squeezes_the_far_side_and_keeps_centers() {
        let dest = Rect::new(0.0, 0.0, 612.0, 410.0);
        let p = Projection::fit(
            View {
                rot_x: 0.0,
                rot_y: 45.0,
                rot_z: 0.0,
            },
            (612.0, 410.0),
            dest,
        );
        let left = p.project(0.0, 205.0);
        let right = p.project(612.0, 205.0);
        let center = p.project(306.0, 205.0);
        // 透视：两侧到中心的距离不相等（一侧更远、更小）。
        assert!(
            ((left.x - center.x).abs() - (right.x - center.x).abs()).abs() > 1.0,
            "45° 偏航必须有近大远小：{left:?} {right:?} {center:?}"
        );
    }

    #[test]
    fn pitch_compresses_height_and_roll_rotates_in_plane() {
        let dest = Rect::new(0.0, 0.0, 612.0, 410.0);
        let flat = Projection::fit(View::ZERO, (612.0, 410.0), dest);
        let pitch = Projection::fit(
            View {
                rot_x: 60.0,
                rot_y: 0.0,
                rot_z: 0.0,
            },
            (612.0, 410.0),
            dest,
        );
        let h0 = flat.quad(rect())[3].y - flat.quad(rect())[0].y;
        let h1 = pitch.quad(rect())[3].y - pitch.quad(rect())[0].y;
        assert!(h1 < h0 * 0.8, "俯仰 60° 应明显压扁：{h0} → {h1}");

        let roll = Projection::fit(
            View {
                rot_x: 0.0,
                rot_y: 0.0,
                rot_z: 90.0,
            },
            (612.0, 410.0),
            dest,
        );
        let q = roll.quad(Rect::new(200.0, 100.0, 100.0, 100.0));
        // 90° 平面旋转后，源矩形的"宽"边应落到屏幕的纵向（长度不变、方向转了）。
        let w_dx = (q[1].x - q[0].x).abs();
        let w_dy = (q[1].y - q[0].y).abs();
        assert!(w_dy > w_dx * 3.0, "90° 滚转后宽边应变成竖边：{q:?}");
    }

    /// ★ P2-1：旋转是绕场景中心的，X/Y 旋转下场景中心必须仍钉在目标中心。
    ///
    /// 旧实现先旋转绝对坐标、再减 `cx/cy`，中心被甩出去：612×350 → 同尺寸目标，
    /// Rx=10 漂约 3.9px、Ry=10 漂约 11px。目标同尺寸时中心应严格不动（<0.01px）。
    #[test]
    fn centered_projection_keeps_scene_center_fixed() {
        let scene = (612.0f32, 350.0f32);
        let dest = Rect::new(0.0, 0.0, scene.0, scene.1);
        for (rx, ry, rz) in [
            (10.0, 0.0, 0.0),
            (0.0, 10.0, 0.0),
            (10.0, 10.0, 0.0),
            (10.0, 10.0, 10.0),
            (25.0, -20.0, 15.0),
        ] {
            let p = Projection::fit(
                View {
                    rot_x: rx,
                    rot_y: ry,
                    rot_z: rz,
                },
                scene,
                dest,
            );
            let c = p.project(scene.0 / 2.0, scene.1 / 2.0);
            assert!(
                (c.x - dest.w / 2.0).abs() < 0.01 && (c.y - dest.h / 2.0).abs() < 0.01,
                "Rx={rx} Ry={ry} Rz={rz}：场景中心投到 ({:.4},{:.4})，应钉在目标中心 ({:.1},{:.1})",
                c.x,
                c.y,
                dest.w / 2.0,
                dest.h / 2.0
            );
        }
    }

    /// 退化（零尺寸场景/目标）与非有限输入：允许结果是 NaN/Inf，但绝不许 panic。
    #[test]
    fn centered_projection_survives_degenerate_and_non_finite_inputs() {
        let zero = Projection::fit(
            View {
                rot_x: 90.0,
                rot_y: 90.0,
                rot_z: 90.0,
            },
            (0.0, 0.0),
            Rect::new(0.0, 0.0, 0.0, 0.0),
        );
        let q = zero.quad(Rect::new(0.0, 0.0, 0.0, 0.0));
        assert!(
            q.iter().all(|p| p.x.is_finite() && p.y.is_finite()),
            "零尺寸场景/目标不该产生非有限坐标：{q:?}"
        );

        let wild = Projection::fit(
            View {
                rot_x: f32::NAN,
                rot_y: f32::INFINITY,
                rot_z: f32::NEG_INFINITY,
            },
            (612.0, 350.0),
            Rect::new(0.0, 0.0, 612.0, 350.0),
        );
        // 不 panic 即通过；结果允许非有限（输入本身就不是有限数）。
        let _ = wild.project(f32::NAN, f32::INFINITY);
        let _ = wild.project(f32::NEG_INFINITY, f32::NAN);
        let _ = wild.quad(Rect::new(f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 0.0));
        let _ = wild.project_poly(&[(f32::NAN, 0.0), (0.0, f32::INFINITY)]);
    }

    #[test]
    fn warp_identity_is_pixel_exact() {
        let src = RgbaBitmap::new(
            2,
            2,
            vec![
                255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 0, 255,
            ],
        )
        .unwrap();
        let quad = [
            Point::new(10.0, 20.0),
            Point::new(12.0, 20.0),
            Point::new(12.0, 22.0),
            Point::new(10.0, 22.0),
        ];
        let (out, at) = warp_quad(&src, quad, true).expect("warp");
        assert_eq!((out.w, out.h), (2, 2));
        assert_eq!((at.x, at.y), (10.0, 20.0));
        assert_eq!(out.rgba, src.rgba, "1:1 单应必须逐字节相同");
    }

    #[test]
    fn round_rect_points_stay_inside_the_rect() {
        let r = Rect::new(5.0, 7.0, 40.0, 30.0);
        for (x, y) in round_rect_points(r, 6.0) {
            assert!(x >= r.x - 0.01 && x <= r.x + r.w + 0.01, "{x}");
            assert!(y >= r.y - 0.01 && y <= r.y + r.h + 0.01, "{y}");
        }
    }
}
