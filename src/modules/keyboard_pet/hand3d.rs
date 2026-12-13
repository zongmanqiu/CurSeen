//! 手部位图预烘与规格（从 `mod.rs` 拆出，单文件 2500 行上限）。
//!
//! 静止手严格用皮肤规格的绝对坐标 x/y/s/angle/flip，按画布 scale_px 缩放（含四舍五入）；
//! 按键/鼠标态 = 同一张手图**上下镜像**（手尖朝下），落键帽/鼠标时用。

use std::rc::Rc;

use crate::core::image::RgbaBitmap;

/// 静止态脚（`feet` 规格的 x/y/s/angle/flip）。x/y 是相对身体中心的画布偏移，
/// baked 是按 angle/flip 预烘的脚图（原尺寸，缩放留到绘制）。
pub(super) struct FootRest {
    pub(super) bmp: Rc<RgbaBitmap>,
    pub(super) x: f32,
    pub(super) y: f32,
    pub(super) s: f32,
    pub(super) baked: Rc<RgbaBitmap>,
}

/// 水平镜像位图（保持宽高；不同于 rotate_bitmap_3d 会输出正方形）。
pub(super) fn flip_h(src: &RgbaBitmap) -> RgbaBitmap {
    let mut out = vec![0u8; src.rgba.len()];
    for y in 0..src.h {
        for x in 0..src.w {
            let si = ((y * src.w + x) * 4) as usize;
            let di = ((y * src.w + (src.w - 1 - x)) * 4) as usize;
            out[di..di + 4].copy_from_slice(&src.rgba[si..si + 4]);
        }
    }
    RgbaBitmap::new(src.w, src.h, out).unwrap_or_else(|| src.clone())
}

pub(super) fn bake_foot(bmp: &Rc<RgbaBitmap>, angle: f32, flip: bool) -> Rc<RgbaBitmap> {
    if angle.abs() < 0.01 {
        // 纯镜像：保持原图尺寸，避免 3D 旋转框架把脚拉成正方形。
        return if flip {
            Rc::new(flip_h(bmp))
        } else {
            Rc::clone(bmp)
        };
    }
    Rc::new(rotate_bitmap_3d(bmp, 0.0, 0.0, angle, 1.0, flip))
}

/// 静止态手（`hands` 规格的绝对坐标 + angle/flip 预烘位图 + s 倍率）。
pub(super) struct RestHand {
    /// 手的源图宽度（像素）。绘制端把 baked 图归一回 canonical 32 时要用它，
    /// 不能用固定 HAND_BAKE：tee-default 只有 32px/格，twintri 才是 160px 烘焙。
    pub(super) src_w: f32,
    /// 手中心在皮肤画布的坐标（json x/y）。
    pub(super) x: f32,
    pub(super) y: f32,
    /// 尺寸倍率（json s）。
    pub(super) scale: f32,
    /// 已按 angle/flip 预烘的手图（原尺寸，放大留到绘制时按 scale_px）。
    pub(super) baked: Rc<RgbaBitmap>,
}

/// 静止手预烘：只烘 angle/flip，尺寸留到绘制时按 scale_px×s 算。
/// 无旋转/镜像时直接复用原 Rc——省一次拷贝，也让"手位图=原 bmp"的旧测试保持指针身份。
pub(super) fn bake_rest(bmp: &Rc<RgbaBitmap>, angle: f32, flip: bool) -> Rc<RgbaBitmap> {
    if angle.abs() < 0.01 && !flip {
        return Rc::clone(bmp);
    }
    Rc::new(rotate_bitmap_3d(bmp, 0.0, 0.0, angle, 1.0, flip))
}

/// 手的全部预烘位图：静止左右 + 按键左右。按 skin_id 缓存，换皮肤重建。
pub(super) struct HandCache {
    pub(super) skin_id: String,
    pub(super) left_rest: RestHand,
    pub(super) right_rest: RestHand,
    /// 按键态手位图：静止手上下镜像（手尖朝下），打字态落键帽用。
    pub(super) left_press: Rc<RgbaBitmap>,
    pub(super) right_press: Rc<RgbaBitmap>,
}

/// 预烘手位图持有的像素字节（内存归因用，见 `runtime::mem_stats`）。
impl HandCache {
    pub(super) fn bytes(&self) -> usize {
        self.left_rest.baked.rgba.len()
            + self.right_rest.baked.rgba.len()
            + self.left_press.rgba.len()
            + self.right_press.rgba.len()
    }
}

/// 静止手规格（由皮肤的 `hands` 段解析）。
#[derive(Clone)]pub(super) struct RestSpec {
    pub(super) bmp: Rc<RgbaBitmap>,
    /// 手中心在皮肤画布的绝对坐标（json x/y）。
    pub(super) x: f32,
    pub(super) y: f32,
    pub(super) angle: f32,
    pub(super) scale: f32,
    pub(super) flip: bool,
}

/// 按键手绕 X 的预烘角（度）。`cos` 为负 = 上下镜像（阴影不换边），
/// `|cos| < 1` = 纵向压扁（按下去的手要扁一点）。140° ⇒ 约 23% 的压缩。
pub(super) const PRESS_FLATTEN_ROT_X: f32 = 140.0;

/// 按键态手：把**静止手**上下镜像后校正回"手尖朝下"，并压扁一点。
///
/// 不另存姿态参数：静止手本身已经按 `angle/flip` 摆好（用户认可的那只），按键手只做
/// 三件事——① 上下镜像（`rotX` 取 [`PRESS_FLATTEN_ROT_X`]，阴影留在同侧）；② 抵消
/// 静止手的 ±15° 外摆（`angle+90`），让镜像后的手尖**正好朝下**；③ 纵向压扁。
/// 两只手都走这一条。
impl HandCache {
    /// 从皮肤数据解析两手规格并构造/复用缓存。
    /// 静止规格缺失时（旧皮肤/测试 fixture）从 PartImage 现场构造（默认偏移）。
    pub(super) fn for_skin(
        slot: &mut Option<Rc<Self>>,
        skin_id: &str,
        rest: &std::collections::HashMap<String, RestSpec>,
        hands: &std::collections::HashMap<String, super::PartImage>,
    ) -> Option<Rc<Self>> {
        let from_hands = |side: &str| {
            hands.get(side).map(|p| RestSpec {
                bmp: Rc::clone(&p.bmp),
                x: p.x,
                y: p.y,
                angle: 0.0,
                scale: p.s,
                flip: false,
            })
        };
        let l = rest.get("left").cloned().or_else(|| from_hands("left"))?;
        let r = rest.get("right").cloned().or_else(|| from_hands("right"))?;
        Self::get_or_build(slot, skin_id, &l, &r)
    }

    /// 缓存查找 + 失效重建。
    fn get_or_build(
        slot: &mut Option<Rc<Self>>,
        skin_id: &str,
        lr: &RestSpec,
        rr: &RestSpec,
    ) -> Option<Rc<Self>> {
        if let Some(cur) = slot.as_ref() {
            if cur.skin_id == skin_id {
                return Some(Rc::clone(cur));
            }
        }
        let mk_rest = |s: &RestSpec| {
            // ★ 素材兼容：community 皮肤的手部切图在格子里的位置不规范
            //（P_Panda 偏上 7.45px、twintri 偏右下 (+7.88,+14.89)，标准素材 ≈(+1,+1)），
            // 而 REST_HAND_* 定位常量是按标准素材调的——偏心素材的手会整体偏移
            //（P_Panda 的爪贴上脸颊，观感"手不对"）。与 press 同款：**旋转烘焙之后**
            // 按 alpha 重心归中（必须在旋转后做，±105° 会把源的垂直偏心转到水平方向）。
            // 归一后任意皮肤的手都显示在 quad 正中，定位常量对所有皮肤成立。
            let baked = center_alpha_centroid(&bake_rest(&s.bmp, s.angle, s.flip));
            RestHand {
                src_w: s.bmp.w.max(1) as f32,
                x: s.x,
                y: s.y,
                scale: s.scale,
                baked: Rc::new(baked),
            }
        };
        let left_rest = mk_rest(lr);
        let right_rest = mk_rest(rr);
        // 按键手 = 静止手**上下镜像**（rotX=180，阴影留同侧）+ 抵消静止手外摆的校正，
        // 让手尖正好朝下。静止手是 `Rz(angle)·scaleX(flip)`，按键手要在这之上再
        // `Rz(twist)·Rx(180)`，而 `twist = -(angle+90)` ⇒ 合成后 `Rz(twist+angle)`
        // 恒等于 `Rz(-90)`（左 -105°、右 -75° 的外摆都被掰正）。所以一次变换就能从
        // **原图**直接烘出来，不必"先烘静止手再烘按键手"——两次双线性重采样只会发糊。
        //
        // ★ rotX 取 140 而不是 180：绕 X 转 180° 是**纯上下镜像**（y 取反、不缩短），
        // 观感还是"一只立着的手"；140° 的 `cos` 仍为负（照样上下镜像、阴影不换边），
        // 但纵向缩短约 23%（`|cos140°| ≈ 0.77`），手才像**按下去**的样子（用户口径）。
        // 压更狠（如 120° = 50%）会被认成"换了一只手"，所以收在 20% 出头。
        // 尺寸不在这里放大：绘制端按静止手的 s 再乘，两只手同尺度。
        let press = |spec: &RestSpec| {
            // ★ 旋转烘完按 alpha 重心归中：press 图的 -90° 旋转会把源图里的
            // 垂直偏心转成水平偏心（P_Panda_OneTwo 源图手偏上 7.45px → press 偏左
            // 7.46px，twintri 偏下 14.89px → press 偏右 14.89px）。quad 中心就是
            // 手中心，内容偏心会让整只手相对键帽锚点左右错位。归中在烘焙期一次做完，
            // 任意皮肤（含用户后续丢进来的）都不再需要单独调偏移。
            Rc::new(center_alpha_centroid(&rotate_bitmap_3d(
                &spec.bmp,
                PRESS_FLATTEN_ROT_X,
                0.0,
                -90.0,
                1.0,
                spec.flip,
            )))
        };
        let left_press = press(lr);
        let right_press = press(rr);
        let built = Rc::new(Self {
            skin_id: skin_id.to_string(),
            left_rest,
            right_rest,
            left_press,
            right_press,
        });
        *slot = Some(Rc::clone(&built));
        Some(built)
    }
}

/// 按 alpha 加权重心把位图内容平移到画布正中（画布尺寸不变，quad 大小由调用方按 bmp.w 算）。
///
/// 为什么需要：press 手是从源手图旋转 -90° 烘出来的，源图里手若偏上/偏下（素材作者
/// 把爪画在格子的非中心位置），旋转后就变成偏左/偏右——DDNet 摆手是把整张精灵 quad
/// 钉在锚点上、不按重心归位，所以游戏里同样有这个偏心；但我们的落点是"键帽中心"，
/// 手内容偏心就会让手看起来没落在键帽上。归中只动 press 图（静止手位置是美术指定的，
/// 保持原样），平移量取整像素、不缩放、不重采样（画质无损）。
pub(super) fn center_alpha_centroid(src: &RgbaBitmap) -> RgbaBitmap {
    if src.is_empty() {
        return src.clone();
    }
    let (w, h) = (src.w as usize, src.h as usize);
    let mut sa = 0.0f64;
    let mut sx = 0.0f64;
    let mut sy = 0.0f64;
    for y in 0..h {
        for x in 0..w {
            let a = src.rgba[(y * w + x) * 4 + 3] as f64;
            sa += a;
            sx += x as f64 * a;
            sy += y as f64 * a;
        }
    }
    if sa <= 0.0 {
        return src.clone();
    }
    // 目标中心用 (w-1)/2：与像素索引口径一致（奇数边长时中间那一格）。
    let dx = ((w - 1) as f64 / 2.0 - sx / sa).round() as i32;
    let dy = ((h - 1) as f64 / 2.0 - sy / sa).round() as i32;
    if dx == 0 && dy == 0 {
        return src.clone();
    }
    let mut out = vec![0u8; src.rgba.len()];
    for y in 0..h {
        for x in 0..w {
            // 目标 (x,y) 从源 (x-dx, y-dy) 取：dx>0 表示内容需要往右移 dx。
            let ox = x as i32 - dx;
            let oy = y as i32 - dy;
            if ox < 0 || oy < 0 || ox >= w as i32 || oy >= h as i32 {
                continue; // 平移出界的部分丢弃（图形仍在画布内，仅边缘留白）
            }
            let si = ((oy as usize * w + ox as usize) * 4) as usize;
            let di = ((y * w + x) * 4) as usize;
            out[di..di + 4].copy_from_slice(&src.rgba[si..si + 4]);
        }
    }
    RgbaBitmap::new(src.w, src.h, out).unwrap_or_else(|| src.clone())
}

/// 按键态手部三维变换：把源手图经 `rotateX·rotateY·rotateZ·scale·flip` 预烘成轴对齐位图。
///
/// 引擎 `DrawCmd::Image` 没有旋转字段，三维姿态只能在载入时烘进像素。
/// 变换与键盘桌宠 3D 调整工具（CSS transform）同口径：点 p=(x,y,0)（相对手中心）依次
/// `scaleX(flip)→scale(s)→rotateZ→rotateY→rotateX`，正交投影取 (x,y)。
/// 合成正向 2×2 矩阵后逐输出像素求逆、**双线性**采样源图（DDNet 官方观感 = GL_LINEAR；
/// RGB 按 alpha 加权混色，透明邻域不产生黑边）。输出取能容纳旋转后四角的最小正方形。
pub(super) fn rotate_bitmap_3d(
    src: &RgbaBitmap,
    rot_x: f32,
    rot_y: f32,
    rot_z: f32,
    scale: f32,
    flip: bool,
) -> RgbaBitmap {
    if src.is_empty() || !scale.is_finite() || scale.abs() < 1e-4 {
        return src.clone();
    }
    let d = |deg: f32| deg * std::f32::consts::PI / 180.0;
    let ax = d(rot_x);
    let ay = d(rot_y);
    let az = d(rot_z);
    let (cx, sx) = (ax.cos(), ax.sin());
    let (cy, sy) = (ay.cos(), ay.sin());
    let (cz, sz) = (az.cos(), az.sin());
    let sc = if flip { -scale } else { scale };
    let m00 = sc * cz * cy;
    let m01 = -scale * sz * cy;
    let m10 = sc * (cz * sy * sx + sz * cx);
    let m11 = scale * (-sz * sy * sx + cz * cx);
    let det = m00 * m11 - m01 * m10;
    if !det.is_finite() || det.abs() < 1e-6 {
        return src.clone();
    }
    let inv00 = m11 / det;
    let inv01 = -m01 / det;
    let inv10 = -m10 / det;
    let inv11 = m00 / det;
    let hw = src.w as f32 / 2.0;
    let hh = src.h as f32 / 2.0;
    let mut far = 0.0f32;
    for &(x, y) in &[(-hw, -hh), (hw, -hh), (-hw, hh), (hw, hh)] {
        far = far
            .max((m00 * x + m01 * y).abs())
            .max((m10 * x + m11 * y).abs());
    }
    let side = (far * 2.0).ceil().max(1.0) as u32;
    if side == 0 {
        return src.clone();
    }
    let half = side as f32 / 2.0;
    let mut out = vec![
        0u8;
        (side as usize)
            .saturating_mul(side as usize)
            .saturating_mul(4)
    ];
    // 双线性：逆映射到源坐标后按四邻 texel 加权。RGB 按 alpha 加权平均——
    // 半透明边与透明背景混合时不吃黑边；整对齐时权重退化为 1:0，与最近邻逐像素一致。
    let sample = |fx: f32, fy: f32, out_rgba: &mut [u8; 4]| {
        let xf = fx - 0.5;
        let yf = fy - 0.5;
        let x0 = xf.floor();
        let y0 = yf.floor();
        let (tx, ty) = (xf - x0, yf - y0);
        let (mut r, mut g, mut b, mut a) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
        for (dy, wy) in [(0.0, 1.0 - ty), (1.0, ty)] {
            for (dx, wx) in [(0.0, 1.0 - tx), (1.0, tx)] {
                let px = x0 + dx;
                let py = y0 + dy;
                if px < 0.0 || py < 0.0 || px >= src.w as f32 || py >= src.h as f32 {
                    continue;
                }
                let i = ((py as u32 * src.w + px as u32) * 4) as usize;
                let w = wx * wy;
                let wa = src.rgba[i + 3] as f32 / 255.0 * w;
                r += src.rgba[i] as f32 * wa;
                g += src.rgba[i + 1] as f32 * wa;
                b += src.rgba[i + 2] as f32 * wa;
                a += wa;
            }
        }
        if a > 1e-6 {
            *out_rgba = [
                (r / a).round().clamp(0.0, 255.0) as u8,
                (g / a).round().clamp(0.0, 255.0) as u8,
                (b / a).round().clamp(0.0, 255.0) as u8,
                (a * 255.0).round().clamp(0.0, 255.0) as u8,
            ];
        }
    };
    for y in 0..side {
        for x in 0..side {
            let dx = x as f32 + 0.5 - half;
            let dy = y as f32 + 0.5 - half;
            let fx = inv00 * dx + inv01 * dy + hw;
            let fy = inv10 * dx + inv11 * dy + hh;
            let di = ((y * side + x) * 4) as usize;
            if di + 4 <= out.len() {
                let mut px = [0u8; 4];
                sample(fx, fy, &mut px);
                out[di..di + 4].copy_from_slice(&px);
            }
        }
    }
    RgbaBitmap::new(side, side, out).unwrap_or_else(|| src.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn spec(w: u32) -> RestSpec {
        let bmp = Rc::new(RgbaBitmap::new(w, w, vec![255; (w * w * 4) as usize]).unwrap());
        RestSpec {
            bmp,
            x: 0.0,
            y: 0.0,
            angle: 0.0,
            scale: 1.0,
            flip: false,
        }
    }

    /// tee-default 32px/格与 twintri 160px 烘焙，归一后画面上的手必须等大。
    /// 回归：旧代码用固定 HAND_BAKE(160) 归一，32px 源被缩到 1/5。
    #[test]
    fn hand_quad_norm_is_per_skin_not_fixed_bake() {
        let mut slot = None;
        let mut rest = HashMap::new();
        rest.insert("left".to_string(), spec(32));
        rest.insert("right".to_string(), spec(160));
        let hands = HashMap::new();
        let cache = HandCache::for_skin(&mut slot, "norm-test", &rest, &hands).unwrap();
        let canon = super::super::modular::HAND_CANONICAL;
        let left_quad = cache.left_rest.baked.w as f32 * (canon / cache.left_rest.src_w);
        let right_quad = cache.right_rest.baked.w as f32 * (canon / cache.right_rest.src_w);
        assert_eq!(cache.left_rest.src_w, 32.0);
        assert_eq!(cache.right_rest.src_w, 160.0);
        assert!(
            (left_quad - right_quad).abs() < 0.01,
            "两种分辨率的手应等大：{left_quad} vs {right_quad}"
        );
    }

    /// 偏心源图归中后 alpha 重心必须落在画布正中——这是"换任意皮肤手都不偏"的契约。
    #[test]
    fn center_alpha_centroid_lands_in_middle() {
        // 8×8 画布，内容团偏在左侧（x=1..3），alpha 重心应被平移到中心 (3.5,3.5)
        let (w, h) = (8u32, 8u32);
        let mut rgba = vec![0u8; (w * h * 4) as usize];
        for y in 1..7u32 {
            for x in 1..3u32 {
                let i = ((y * w + x) * 4) as usize;
                rgba[i..i + 4].copy_from_slice(&[200, 100, 50, 255]);
            }
        }
        let out = center_alpha_centroid(&RgbaBitmap::new(w, h, rgba).unwrap());
        let mut sa = 0.0f64;
        let (mut sx, mut sy) = (0.0f64, 0.0f64);
        for y in 0..h as usize {
            for x in 0..w as usize {
                let a = out.rgba[(y * w as usize + x) * 4 + 3] as f64;
                sa += a;
                sx += x as f64 * a;
                sy += y as f64 * a;
            }
        }
        assert!((sx / sa - (w - 1) as f64 / 2.0).abs() <= 0.5, "x 重心应归中");
        assert!((sy / sa - (h - 1) as f64 / 2.0).abs() <= 0.5, "y 重心应归中");
    }

    /// 全透明图归中不应产生任何像素（避免除零/垃圾平移）。
    #[test]
    fn center_alpha_centroid_handles_empty() {
        let src = RgbaBitmap::new(4, 4, vec![0u8; 64]).unwrap();
        let out = center_alpha_centroid(&src);
        assert!(out.rgba.iter().all(|&b| b == 0));
    }

    /// 素材兼容契约：无论源手图在格子里怎么偏心，rest 手旋转烘焙后内容重心
    /// 必须落在画布正中——REST_HAND_* 定位常量对所有皮肤成立的前提。
    #[test]
    fn rest_hand_bake_centers_offgrid_source() {
        let (w, h) = (32u32, 32u32);
        // 内容团画在格子顶部（偏上，P_Panda 的实测情形 dy=-7.45）
        let mut rgba = vec![0u8; (w * h * 4) as usize];
        for y in 2..12u32 {
            for x in 8..24u32 {
                let i = ((y * w + x) * 4) as usize;
                rgba[i..i + 4].copy_from_slice(&[90, 60, 50, 255]);
            }
        }
        let src = Rc::new(RgbaBitmap::new(w, h, rgba).unwrap());
        // bake_rest(-105°, flip) 后内容会被转到别处；center_alpha_centroid 必须把它归中
        let baked = center_alpha_centroid(&bake_rest(&src, -105.0, true));
        // ★ 遍历用 baked 的实际尺寸：旋转输出的正方形边长由四角包围盒决定（40 > 32）
        let (bw, bh) = (baked.w as usize, baked.h as usize);
        let mut sa = 0.0f64;
        let (mut sx, mut sy) = (0.0f64, 0.0f64);
        for y in 0..bh {
            for x in 0..bw {
                let a = baked.rgba[(y * bw + x) * 4 + 3] as f64;
                sa += a;
                sx += x as f64 * a;
                sy += y as f64 * a;
            }
        }
        assert!(sa > 0.0, "烘焙不应丢失内容");
        assert!(
            (sx / sa - (bw - 1) as f64 / 2.0).abs() <= 0.5
                && (sy / sa - (bh - 1) as f64 / 2.0).abs() <= 0.5,
            "rest 手内容重心应归中：({}, {}) 期望 (~{}, ~{})",
            sx / sa,
            sy / sa,
            (bw - 1) as f64 / 2.0,
            (bh - 1) as f64 / 2.0
        );
    }
}
