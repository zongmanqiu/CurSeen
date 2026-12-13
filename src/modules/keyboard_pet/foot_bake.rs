//! 脚部旋转烘焙域（从 `mod.rs` 拆出，单文件 2500 行上限）。
//!
//! 把 DDNet 的旋转 blit 能力带进引擎：引擎 `DrawCmd::Image` 只有轴对齐矩形
//! （windui 的 `draw_image` 第 4 参数是圆角半径，不是旋转角），此前 foot.angle 被
//! 整段丢弃。武器/表情/钩锁的按需旋转走 [`rotate_bitmap`] / [`rotate_scaled_bitmap`]
//! 这两个内核。
//!
//! ★ 现行脚部架构（2026-12-12 更正头注释）：**正对视角（默认）不再预烘**——
//! `tee.rs::emit_foot` 走补丁 101 的 `image_rotated` 直转（官方 QuadsSetRotation
//! 同款思路，曾省下 17.28 MiB 常驻预烘）；**仅 3D 视角**才惰性构建
//! [`FootRotCache`] 预烘表，失败退回轴对齐兜底。本文件的 [`foot_angle_index`]/
//! 角度表只服务 3D 那条路径，默认用户不付预烘成本。

use std::rc::Rc;

use crate::core::image::RgbaBitmap;

/// 预烘角度表的下界（圈，含）；`FOOT_ANGLE_STEP` 的 0.0125 圈 = 4.5°，
/// `FOOT_ANGLE_COUNT = 49` 覆盖 [-0.30, +0.30] 圈。
pub(super) const FOOT_ANGLE_MIN: f32 = -0.30;
const FOOT_ANGLE_STEP: f32 = 0.0125;
pub(super) const FOOT_ANGLE_COUNT: usize = 49;
// 步速 / 步幅周期 / 往返范围已迁到行为方案（behaviors/<id>.json）；
// 缺省值与上述历史常量同值，老配置零变化。

/// 角度（圈）→ 预烘表下标；越界角度 clamp 到表两端（旧数据单位错时不 panic）。
pub(super) fn foot_angle_index(angle: f32) -> usize {
    let raw = (angle - FOOT_ANGLE_MIN) / FOOT_ANGLE_STEP;
    raw.round().clamp(0.0, (FOOT_ANGLE_COUNT - 1) as f32) as usize
}

/// 旋转烘焙内核：输出像素 → 反旋 → 源图归一化坐标，双线性采样（alpha 加权）。
///
/// `canvas_w/h` 是输出画布的像素尺寸，`draw_w/h` 是**源图完整贴进画布前**先缩放到的
/// 宽高（官方是 quad 宽高）。两者分开是关键：枪口/钩头先按官方 quad 尺寸缩放、
/// 再旋转 quad；若先转进正方画布再拉成非方 quad，内容会被二次拉伸。
/// 与官方 GL_LINEAR 同观感；整数对齐时权重退化为 1:0，与最近邻逐像素一致。
fn bake_rotated(
    src: &RgbaBitmap,
    angle_turns: f32,
    canvas_w: u32,
    canvas_h: u32,
    draw_w: f32,
    draw_h: f32,
) -> RgbaBitmap {
    if canvas_w == 0 || canvas_h == 0 || draw_w <= 0.0 || draw_h <= 0.0 {
        return src.clone();
    }
    let mut out = vec![0u8; (canvas_w as usize) * (canvas_h as usize) * 4];
    let theta = angle_turns * 2.0 * std::f32::consts::PI;
    let (cos, sin) = (theta.cos(), theta.sin());
    let sw = src.w as f32;
    let sh = src.h as f32;
    for y in 0..canvas_h {
        for x in 0..canvas_w {
            let dx = x as f32 + 0.5 - canvas_w as f32 / 2.0;
            let dy = y as f32 + 0.5 - canvas_h as f32 / 2.0;
            // 与 temp/ddnet::Canvas::blit 同口径：屏幕坐标顺时针为正。
            let lx = dx * cos + dy * sin;
            let ly = -dx * sin + dy * cos;
            let fx = lx / draw_w * sw + sw / 2.0;
            let fy = ly / draw_h * sh + sh / 2.0;
            let di = ((y * canvas_w + x) * 4) as usize;
            if fx < 0.0 || fy < 0.0 || fx >= sw || fy >= sh {
                continue;
            }
            // 双线性四邻采样；RGB 按 alpha 加权，避免半透明边混入透明黑。
            let xf = fx - 0.5;
            let yf = fy - 0.5;
            let x0 = xf.floor();
            let y0 = yf.floor();
            let (tx, ty) = (xf - x0, yf - y0);
            let (mut r, mut g, mut b, mut a) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
            for (oy, wy) in [(0.0, 1.0 - ty), (1.0, ty)] {
                for (ox, wx) in [(0.0, 1.0 - tx), (1.0, tx)] {
                    let px = (x0 + ox) as i32;
                    let py = (y0 + oy) as i32;
                    if px < 0 || py < 0 || px >= src.w as i32 || py >= src.h as i32 {
                        continue;
                    }
                    let si = ((py as u32 * src.w + px as u32) * 4) as usize;
                    let wa = src.rgba[si + 3] as f32 / 255.0 * wx * wy;
                    r += src.rgba[si] as f32 * wa;
                    g += src.rgba[si + 1] as f32 * wa;
                    b += src.rgba[si + 2] as f32 * wa;
                    a += wa;
                }
            }
            if a > 1e-6 {
                out[di] = (r / a).round().clamp(0.0, 255.0) as u8;
                out[di + 1] = (g / a).round().clamp(0.0, 255.0) as u8;
                out[di + 2] = (b / a).round().clamp(0.0, 255.0) as u8;
                out[di + 3] = (a * 255.0).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    RgbaBitmap::new(canvas_w, canvas_h, out).unwrap_or_else(|| src.clone())
}

/// 脚部旋转预烘：源图 1:1 放进外接正方画布（尺寸不变，只转）。
pub(super) fn rotate_bitmap(src: &RgbaBitmap, angle_turns: f32) -> RgbaBitmap {
    let side = ((src.w as f32).hypot(src.h as f32)).ceil() as u32;
    bake_rotated(src, angle_turns, side, side, src.w as f32, src.h as f32)
}

/// 官方次序：先把精灵缩放成 quad 宽高，再旋转 quad。返回烘好的位图与**逻辑旋转
/// 包围盒**（画的时候必须按它画，不能用烘焙画布的向上取整尺寸，否则会引入形变）。
pub(super) fn rotate_scaled_bitmap(
    src: &RgbaBitmap,
    angle_turns: f32,
    draw_w: f32,
    draw_h: f32,
) -> (RgbaBitmap, f32, f32) {
    let theta = angle_turns * 2.0 * std::f32::consts::PI;
    let (c, s) = (theta.cos().abs(), theta.sin().abs());
    let bw = (draw_w * c + draw_h * s).max(1.0);
    let bh = (draw_w * s + draw_h * c).max(1.0);
    let bmp = bake_rotated(
        src,
        angle_turns,
        bw.ceil() as u32,
        bh.ceil() as u32,
        draw_w,
        draw_h,
    );
    (bmp, bw, bh)
}

pub(super) struct FootRotCache {
    pub(super) skin_id: String,
    pub(super) back: Vec<Rc<RgbaBitmap>>,
    pub(super) front: Vec<Rc<RgbaBitmap>>,
    /// 烘焙源相对 canonical 脚图的倍率（HR 源 / canonical 旋转外接方）。
    /// 绘制尺寸 = 变体边长 / norm × (BaseSize / canonical 脚宽)。
    pub(super) norm: f32,
}

impl FootRotCache {
    /// `back_hr`/`front_hr` 是高分辨率烘焙源（None = 用 canonical 脚图直接烘，旧皮肤路径）。
    pub(super) fn new(
        skin_id: &str,
        back: &Rc<RgbaBitmap>,
        front: &Rc<RgbaBitmap>,
        back_hr: Option<&Rc<RgbaBitmap>>,
        front_hr: Option<&Rc<RgbaBitmap>>,
    ) -> Self {
        let build = |src: &Rc<RgbaBitmap>, hr: Option<&Rc<RgbaBitmap>>| match hr {
            Some(hr) => (0..FOOT_ANGLE_COUNT)
                .map(|i| {
                    Rc::new(rotate_bitmap(
                        hr,
                        FOOT_ANGLE_MIN + i as f32 * FOOT_ANGLE_STEP,
                    ))
                })
                .collect::<Vec<_>>(),
            None => (0..FOOT_ANGLE_COUNT)
                .map(|i| {
                    Rc::new(rotate_bitmap(
                        src,
                        FOOT_ANGLE_MIN + i as f32 * FOOT_ANGLE_STEP,
                    ))
                })
                .collect::<Vec<_>>(),
        };
        // norm = HR 旋转外接方 / canonical 旋转外接方（同一公式，两边都是常量）。
        let canon_side = (back.w as f32).hypot(back.h as f32).ceil();
        let hr_side = back_hr
            .map(|b| (b.w as f32).hypot(b.h as f32).ceil())
            .unwrap_or(canon_side);
        let norm = (hr_side / canon_side).max(1.0);
        Self {
            skin_id: skin_id.to_string(),
            back: build(back, back_hr),
            front: build(front, front_hr),
            norm,
        }
    }
}
