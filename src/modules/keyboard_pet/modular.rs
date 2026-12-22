//! 模块化键盘桌宠皮肤：从「原始 ddnet 皮肤 PNG + 1 份可选布局 JSON」构建 [`PartsSkin`]。
//!
//! 用户只需把一张 ddnet 皮肤 PNG 放进 `skins/`，切图/缩放/旋转全部由本程序完成：
//! - `skins/<id>.png` 原始 ddnet 图集（0.6 标清 256×128 / 0.7 UHD 2880×1440，都是 8×4 格）
//!
//! ★ 动作全固化：DDNet 图集 8×4 网格是硬契约，格位/静止姿态/按键手姿态/距离/旋转
//! 全部写死在本文件（[`cut_rect`] / [`REST_*`] / [`PRESS_HAND_*`]），换皮肤动作不变。
//!
//! 唯一可选的资产是 `layouts/<id>.layout.json`（键盘布局 + 键位空间关系），
//! 缺省回退随包 `default`；配色由 `keyboard.rs` 内建默认或 UI 卡片提供。
//!
//! 切图口径对齐 DDNet 0.6 `default.png`：body fill(0,0,3,3)/outline(3,0,3,3)、
//! hand fill(6,0,1,1)/outline(7,0,1,1)、feet fill(6,1,2,1)/outline(6,2,2,1)、
//! eyes 第 3 行第 2..7 列。描边在下、填充在上做 alpha 合成。

use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;

use crate::core::image::RgbaBitmap;

use super::hand3d::{self, FootRest, RestSpec};
use super::keyboard::KeyboardPetStyle;
use super::{PartImage, PartsSkin};

/// 0.6 标清图集的一格边长。DDNet 0.7 UHD 的格宽可能是 360，但**渲染口径不跟着变**：
/// 这里把任何规格的图集切出的部件统一缩到 32px/格，下游绘制代码只认这一套 canonical 尺寸
/// （body 96×96 / hand 32×32 / feet 64×32 / eyes 32×32），于是距离、角度、缩放都不用
/// 再按 PNG 分辨率重写——这正是 DDNet 自己用 BaseSize 而非贴图像素数做渲染的做法。
const REFERENCE_CELL: i32 = 32;

/// 手部 quad 的分辨率归一基准：绘制尺寸用 canonical 32 而非实际 bake 分辨率，
/// 这样提高 HAND_BAKE 只增细节、不改画面上手的大小。
pub(super) const HAND_CANONICAL: f32 = REFERENCE_CELL as f32;

/// 最近邻缩放（仅放大用：像素画语义，不混色）。缩小一律走 [`resize_box`]。
/// 生产路径改高分辨率切图后暂未调用，保留作 cut_rect 工具的配套（有单测覆盖）。
#[allow(dead_code)]
pub(super) fn resize_nearest(src: &RgbaBitmap, w: u32, h: u32) -> Option<RgbaBitmap> {
    if src.w == w && src.h == h {
        return Some(src.clone());
    }
    let mut rgba = vec![0u8; (w as usize) * (h as usize) * 4];
    for y in 0..h {
        let sy = ((y as f32 * src.h as f32 / h as f32) as u32).min(src.h - 1);
        for x in 0..w {
            let sx = ((x as f32 * src.w as f32 / w as f32) as u32).min(src.w - 1);
            let s = (sy as usize * src.w as usize + sx as usize) * 4;
            let d = (y as usize * w as usize + x as usize) * 4;
            rgba[d..d + 4].copy_from_slice(&src.rgba[s..s + 4]);
        }
    }
    RgbaBitmap::new(w, h, rgba)
}

/// 盒式滤波（面积加权平均）缩放——DDNet 官方观感的关键之一。
///
/// 最近邻缩小是"每 11 个像素挑 1 个"：UHD 皮肤（360px/格）压到 canonical 时，
/// 黑描边被打碎、抗锯齿过渡像素被随机撒在边缘上，就是"白色毛毛边 + 马赛克"的来源。
/// 官方根本不降采样（GPU 双线性直接采原生纹理）；离线管线里最接近它观感的离散等价物
/// 就是盒式滤波：每个目标像素 = 源区域所有像素的 alpha 加权平均，边缘连续、无碎点。
/// RGB 按 alpha 加权（避免透明黑污染半透明边），alpha 按覆盖率平均。
pub(super) fn resize_box(src: &RgbaBitmap, w: u32, h: u32) -> Option<RgbaBitmap> {
    if src.w == w && src.h == h {
        return Some(src.clone());
    }
    let sw = src.w as f32;
    let sh = src.h as f32;
    let mut rgba = vec![0u8; (w as usize) * (h as usize) * 4];
    for y in 0..h {
        let y0 = (y as f32 * sh / h as f32).floor() as u32;
        let y1 = (((y + 1) as f32 * sh / h as f32).ceil() as u32)
            .max(y0 + 1)
            .min(src.h);
        for x in 0..w {
            let x0 = (x as f32 * sw / w as f32).floor() as u32;
            let x1 = (((x + 1) as f32 * sw / w as f32).ceil() as u32)
                .max(x0 + 1)
                .min(src.w);
            let (mut r, mut g, mut b, mut a, mut n) = (0u32, 0u32, 0u32, 0u32, 0u32);
            for yy in y0..y1 {
                for xx in x0..x1 {
                    let i = ((yy * src.w + xx) * 4) as usize;
                    let wa = src.rgba[i + 3] as u32;
                    r += (src.rgba[i] as u32) * wa;
                    g += (src.rgba[i + 1] as u32) * wa;
                    b += (src.rgba[i + 2] as u32) * wa;
                    a += wa;
                    n += 255;
                }
            }
            let d = (y as usize * w as usize + x as usize) * 4;
            if a == 0 {
                continue;
            }
            rgba[d] = (r / a).min(255) as u8;
            rgba[d + 1] = (g / a).min(255) as u8;
            rgba[d + 2] = (b / a).min(255) as u8;
            rgba[d + 3] = (a * 255 / n).min(255) as u8;
        }
    }
    RgbaBitmap::new(w, h, rgba)
}

/// DDNet 图集网格归一：对齐原版 `graphics_threaded.cpp::CheckImageDivisibility(..., AllowResize=true)`
/// 与 `image_manipulation.cpp::HighestBit`。
///
/// 原版先用逻辑网格定义 UV（像素分辨率不改变精灵在游戏里的宽高比）；尺寸不整除网格时，
/// 先缩到“≤原尺寸的最大 2 的幂，且不小于网格数”的合法画布再取样。我们的武器/粒子/表情
/// 是离线切图，必须在切之前复现这一步，否则高分辨率或非方像素的自定义图会截错格子/被拉伸。
pub(super) fn normalize_atlas_grid(raw: Rc<RgbaBitmap>, cols: u32, rows: u32) -> Option<RgbaBitmap> {
    if cols == 0 || rows == 0 || raw.w == 0 || raw.h == 0 {
        return None;
    }
    let highest_bit = |v: u32| 1u32 << (31 - v.leading_zeros());
    if raw.w % cols == 0 && raw.h % rows == 0 {
        return Some(Rc::try_unwrap(raw).unwrap_or_else(|rc| (*rc).clone()));
    }
    let (new_w, new_h) = if raw.w % cols != 0 {
        let nw = highest_bit(raw.w).max(cols);
        (nw, (nw / cols) * rows)
    } else {
        let nh = highest_bit(raw.h).max(rows);
        ((nh / rows) * cols, nh)
    };
    resize_box(&raw, new_w, new_h)
}

/// 双线性放大（SD 皮肤的高分辨率烘焙源用；缩小一律走 [`resize_box`]）。
/// 与官方 GL_LINEAR 同口径：RGB 按 alpha 加权，不吃透明黑边。
fn resize_bilinear(src: &RgbaBitmap, w: u32, h: u32) -> Option<RgbaBitmap> {
    if src.w == w && src.h == h {
        return Some(src.clone());
    }
    let mut rgba = vec![0u8; (w as usize) * (h as usize) * 4];
    let sx_f = src.w as f32 / w as f32;
    let sy_f = src.h as f32 / h as f32;
    for y in 0..h {
        let yf = (y as f32 + 0.5) * sy_f - 0.5;
        let y0f = yf.floor();
        let y0 = y0f.max(0.0) as i32;
        let ty = yf - y0f;
        for x in 0..w {
            let xf = (x as f32 + 0.5) * sx_f - 0.5;
            let x0f = xf.floor();
            let x0 = x0f.max(0.0) as i32;
            let tx = xf - x0f;
            let (mut r, mut g, mut b, mut a) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
            for (oy, wy) in [(0i32, 1.0 - ty), (1, ty)] {
                for (ox, wx) in [(0i32, 1.0 - tx), (1, tx)] {
                    let px = (x0 + ox).clamp(0, src.w as i32 - 1) as u32;
                    let py = (y0 + oy).clamp(0, src.h as i32 - 1) as u32;
                    let i = ((py * src.w + px) * 4) as usize;
                    let wa = src.rgba[i + 3] as f32 / 255.0 * wx * wy;
                    r += src.rgba[i] as f32 * wa;
                    g += src.rgba[i + 1] as f32 * wa;
                    b += src.rgba[i + 2] as f32 * wa;
                    a += wa;
                }
            }
            let d = (y as usize * w as usize + x as usize) * 4;
            if a > 1e-6 {
                rgba[d] = (r / a).round().clamp(0.0, 255.0) as u8;
                rgba[d + 1] = (g / a).round().clamp(0.0, 255.0) as u8;
                rgba[d + 2] = (b / a).round().clamp(0.0, 255.0) as u8;
                rgba[d + 3] = (a * 255.0).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    RgbaBitmap::new(w, h, rgba)
}

/// DDNet 图集固定 8 列 × 4 行。所有切图格位都写成"第几格"，运行时按**实际 PNG 尺寸**
/// 折算成像素——0.6 标清 256×128（格宽 32）与 0.7 UHD 2880×1440（格宽 360）共用一套常量，
/// 不再依赖任何 atlas/cell 声明。
const ATLAS_COLS: i32 = 8;
const ATLAS_ROWS: i32 = 4;

/// 单个切图格位：`(列, 行, 宽格数, 高格数)` —— 百分比口径的离散写法（格数 / 8 或 / 4）。
pub(super) type CutRect = (i32, i32, i32, i32);

/// 身体/手/脚/眼在 DDNet 0.6 `default.png` 里的固定格位。描边在下、填充在上 alpha 合成。
const CUT_BODY_FILL: CutRect = (0, 0, 3, 3);
const CUT_BODY_OUTLINE: CutRect = (3, 0, 3, 3);
const CUT_HAND_FILL: CutRect = (6, 0, 1, 1);
const CUT_HAND_OUTLINE: CutRect = (7, 0, 1, 1);
const CUT_FEET_FILL: CutRect = (6, 1, 2, 1);
const CUT_FEET_OUTLINE: CutRect = (6, 2, 2, 1);
/// 眼睛在第 3 行、第 2..7 列，顺序 normal/angry/pain/happy/dead/surprise。
const CUT_EYE_ROW: i32 = 3;
const CUT_EYE_COLS: [i32; 6] = [2, 3, 4, 5, 6, 7];
const EYE_STATES: [&str; 6] = ["normal", "angry", "pain", "happy", "dead", "surprise"];

/// 画布尺寸（逻辑像素）：随包形象的历史口径，切出的部件按此坐标系摆放。
const CANVAS: (u32, u32) = (612, 410);

/// 静止姿态：`(x, y, s)` + 可选角度 / 镜像。全部是相对 32px/格 canonical 尺寸的固定值，
/// 不随 PNG 分辨率变化（UHD 图在 [`resize_nearest`] 里先归一到 32px/格）。
type Rest3 = (f32, f32, f32);
const REST_BODY: Rest3 = (250.0, 100.0, 1.5);
const REST_EYES: Rest3 = (287.0, 96.0, 1.25);
const REST_HAND_LEFT: (Rest3, f32, bool) = ((242.5, 288.5, 2.0), -105.0, true);
const REST_HAND_RIGHT: (Rest3, f32, bool) = ((369.5, 288.5, 2.0), -75.0, false);
const REST_FOOT_FRONT: (Rest3, f32, bool) = ((-11.0, 20.0, 0.7), -135.0, false);
const REST_FOOT_BACK: (Rest3, f32, bool) = ((11.0, 20.0, 0.7), 135.0, false);

/// 把格位按图集实际宽高折算成像素并裁出，再缩到 canonical 尺寸。
/// `raw_w/8`、`raw_h/4` 即"每格占图集宽/高的百分比"——标清与 UHD 走同一条路径。
/// 缩小走盒式滤波（官方观感，见 [`resize_box`]），放大保持最近邻。
/// 生产路径现在对手/脚/身体都用高分辨率切图（cut_rect_hi），此函数仅留作工具与单测。
#[allow(dead_code)]
pub(super) fn cut_rect(raw: &RgbaBitmap, rect: CutRect) -> Option<RgbaBitmap> {
    let (gx, gy, gw, gh) = rect;
    let cw = raw.w as i32 / ATLAS_COLS;
    let ch = raw.h as i32 / ATLAS_ROWS;
    let cropped = raw.crop(gx * cw, gy * ch, gw * cw, gh * ch)?;
    let (tw, th) = ((gw * REFERENCE_CELL) as u32, (gh * REFERENCE_CELL) as u32);
    if tw <= cropped.w && th <= cropped.h {
        resize_box(&cropped, tw, th)
    } else {
        resize_nearest(&cropped, tw, th)
    }
}

/// 部件烘焙上限（像素）：显示盒（画布 px）× 2。
///
/// UHD 图集（0.7，360px/格）的身体原生 1080px，全留是纯浪费内存；但压到 canonical
/// 96px 再放大就是"糊"的根因（1px 描边在 96px 上只剩 1px，放到 176px 必然摊开）。
/// 这里按**显示尺寸的两倍**保留细节：`width_pct` 到 ~56%（显示 352px）仍能 1:1 不放大，
/// 内存只有 body 400×400（640KB）+ 眼睛 160×160×12（1.2MB）。
pub(super) const BODY_BAKE: u32 = 400;
/// 眼睛的显示边长 = `TEE_BASE_PX * 0.40`（官方 EyeScale），翻倍即 160。
pub(super) const EYE_BAKE: u32 = 160;
/// 手的烘焙边长：原先用 `cut_rect`（降采样到 32px/格）——twintri 360px/格的高清源
/// 被压成 32px，预烘旋转再双线性采样 → 手特别糊（用户报的 bug，高清 PNG 也救不了）。
/// 与身体/眼睛同款改为高分辨率切图，绘制端按 canonical 32 基准保持显示尺寸不变。
pub(super) const HAND_BAKE: u32 = 160;

/// 切图 + 缩到**不超过** `target` 的尺寸：原生更大就盒式滤波缩到上限（细节保留），
/// 原生更小就原样返回（放大没有意义，还会白占内存）。
///
/// 与 [`cut_rect`] 的分工：canonical 尺寸仍是几何契约（手/脚/距离都按 32px/格算），
/// 只有**尺寸由绘制端显式给出**的部件（身体、眼睛的 quad 是 `BaseSize` 算出来的，
/// 与贴图像素无关）才走这条高分辨率路径。
pub(super) fn cut_rect_hi(
    raw: &RgbaBitmap,
    rect: CutRect,
    target: (u32, u32),
) -> Option<RgbaBitmap> {
    let (gx, gy, gw, gh) = rect;
    let cw = raw.w as i32 / ATLAS_COLS;
    let ch = raw.h as i32 / ATLAS_ROWS;
    let cropped = raw.crop(gx * cw, gy * ch, gw * cw, gh * ch)?;
    let tw = target.0.min(cropped.w).max(1);
    let th = target.1.min(cropped.h).max(1);
    if tw == cropped.w && th == cropped.h {
        return Some(cropped);
    }
    resize_box(&cropped, tw, th)
}

/// 把左眼原图与镜像右眼按官方眼距拼成**一张宽图**，供 QQ 弹变形时画单个 quad。
///
/// 几何口径逐条对齐 `render.cpp:765-775`：单眼 quad = `0.40*BaseSize`，半眼距
/// `EyeSeparation = (0.075 - 0.010*|Dir.x|)*BaseSize`。dir=0 时半眼距最大 0.075*BaseSize；
/// 眼烘焙边长 EYE_BAKE 对应 0.40*BaseSize，故 1.0*BaseSize = EYE_BAKE/0.40 像素，
/// 半眼距 = 0.075 * EYE_BAKE/0.40 = EYE_BAKE*0.1875。dir 变化带来的 ±0.010*BaseSize
/// 收拢量在合并图里固定舍去（≤画幅 1%），换来"两眼共用一个 quad、变形不裂"。
///
/// 输出宽 = EYE_BAKE + 2*半眼距 = EYE_BAKE*1.375，高 = EYE_BAKE；左眼贴左、镜像右眼贴右。
pub(super) fn join_eye_pair(left: &RgbaBitmap, mirrored: &RgbaBitmap) -> Option<RgbaBitmap> {
    if left.w != mirrored.w || left.h != mirrored.h {
        return None;
    }
    let half_sep = ((left.w as f32) * 0.1875).round() as u32;
    let w = left.w + 2 * half_sep;
    let h = left.h;
    let mut out = vec![0u8; (w as usize) * (h as usize) * 4];
    // ★ 必须 alpha 合成，不能 copy_from_slice：右眼图的透明边距（alpha=0）否则会
    // 直接覆盖左眼珠，导致"眼睛只剩一只/一半"。source-over 让透明像素不抹掉下方。
    let blit = |src: &RgbaBitmap, x0: u32, out: &mut [u8]| {
        for y in 0..src.h {
            for x in 0..src.w {
                let s = ((y * src.w + x) * 4) as usize;
                let d = ((y * w + x0 + x) * 4) as usize;
                let sa = src.rgba[s + 3] as f32 / 255.0;
                if sa <= 0.0 {
                    continue; // 完全透明：保留下方，什么都不画
                }
                let da = out[d + 3] as f32 / 255.0;
                if da <= 0.0 {
                    out[d..d + 4].copy_from_slice(&src.rgba[s..s + 4]);
                    continue;
                }
                let oa = sa + da * (1.0 - sa);
                for c in 0..3 {
                    let v = (src.rgba[s + c] as f32 * sa
                        + out[d + c] as f32 * da * (1.0 - sa))
                        / oa;
                    out[d + c] = v.round().clamp(0.0, 255.0) as u8;
                }
                out[d + 3] = (oa * 255.0).round().clamp(0.0, 255.0) as u8;
            }
        }
    };
    blit(left, 0, &mut out);
    blit(mirrored, 2 * half_sep, &mut out);
    RgbaBitmap::new(w, h, out)
}

/// 整体色相旋转（UI 形象调整卡片）：对切出的部件逐像素处理，
/// 复刻 `virtual_keyboard::skin` 的同款路径。0 度时原样返回（无浮点往返）。
/// ★ O5 后生产路径改走 `tint_inplace`；本函数仅作为等价性对拍基准保留（cfg(test)）。
#[cfg(test)]
pub(super) fn tint_bitmap(src: &RgbaBitmap, hue: f32) -> RgbaBitmap {
    use crate::core::color::Rgba;
    if hue == 0.0 {
        return src.clone();
    }
    let mut rgba = src.rgba.clone();
    for px in rgba.chunks_exact_mut(4) {
        if px[3] == 0 {
            continue;
        }
        let c = Rgba::from_array([px[0], px[1], px[2], px[3]]).rotate_hue(hue);
        px.copy_from_slice(&c.to_array());
    }
    RgbaBitmap::new(src.w, src.h, rgba).unwrap_or_else(|| src.clone())
}

/// [`tint_bitmap`] 的原地版：直接改写 `src`，不分配新缓冲（皮肤加载期峰值优化）。
/// 逐像素变换互不依赖，原地与拷贝版逐位等价；`hue == 0.0` 时 no-op
/// （拷贝版会克隆整张图，原地版连这笔也省掉）。等价性由
/// `inplace_variants_match_clone_versions_bitwise` 钉死。
pub(super) fn tint_inplace(src: &mut RgbaBitmap, hue: f32) {
    use crate::core::color::Rgba;
    if hue == 0.0 {
        return;
    }
    for px in src.rgba.chunks_exact_mut(4) {
        if px[3] == 0 {
            continue;
        }
        let c = Rgba::from_array([px[0], px[1], px[2], px[3]]).rotate_hue(hue);
        px.copy_from_slice(&c.to_array());
    }
}

/// 白边清除（精准版 defringe）：只处理「**近白 + 低 alpha**」的半透明像素。
///
/// twintri 等 community UHD 皮肤的透明区 RGB 填白：hand fill 半透明 5837 个里近白
/// 2663 个（高α仅 52）、outline 近白 2709（高α仅 8）、surprise 眼近白 3520（高α仅
/// 42）——半透明白像素叠在黑描边上就是"黑圈内的白线"、叠在眼白下缘就是白糊。
/// DDNet 官方从不做这道工序（靠素材本身干净），但 community 皮肤确实带垃圾，必须清。
/// ★ 门槛是 kirby 事故的解药：无差别 defringe 曾把 kirby 眼睛 173 个半透明像素改了
/// 128 个（作者有意画的彩色抗锯齿，近白数=0），毁掉整只眼。近白判定
/// `min(r,g,b)>=200 && max-min<=40` 只命中填充白，非白的彩色/黑色抗锯齿一概不碰；
/// α<160 门槛只碰"淡到必然是残留"的像素（实测 twintri 99% 的近白都 <160）。
/// 替换色取 4 邻域 α 最高者（收敛后=最近的高实度源色），alpha 本身不动。
/// ★ O5 后生产路径改走 `defringe_inplace`；本函数仅作为等价性对拍基准保留（cfg(test)）
/// （另一条独立基准是 `defringe_white_reference`，两条路径互为佐证）。
#[cfg(test)]
pub(super) fn defringe_white(src: &RgbaBitmap) -> RgbaBitmap {
    let is_white_edge = |p: [u8; 4]| {
        let (mn, mx) = p[..3].iter().fold((255u8, 0u8), |(a, b), &v| (a.min(v), b.max(v)));
        mn >= 200 && mx.saturating_sub(mn) <= 40
    };
    let (w, h) = (src.w as usize, src.h as usize);
    let mut out = src.clone();

    // ── 候选集（近白 + 低 α）──
    // ★ 为什么只扫候选就够：判定只看**自身**的 RGB/α，而自身 RGB 只在"它自己被改"
    //   时才会变——于是"当初不是候选"的像素永远不是候选，候选集只会缩小不会扩大。
    //   旧实现每轮全图重扫 + 每轮克隆整张图，这里省掉的正是这两样。
    let mut cand: Vec<usize> = Vec::new();
    for y in 0..h {
        for x in 0..w {
            let i = (y * w + x) * 4;
            let a = out.rgba[i + 3];
            if a == 0 || a == 255 || a >= 160 {
                continue; // 只处理低 α 半透明
            }
            if !is_white_edge([out.rgba[i], out.rgba[i + 1], out.rgba[i + 2], a]) {
                continue; // 只处理近白填充残留
            }
            cand.push(y * w + x);
        }
    }
    if cand.is_empty() {
        return out;
    }

    // ── 迭代 ──
    // ★ 语义与旧实现**逐位一致**：仍是"同步迭代"（本轮读本轮开始的值、写本轮的结果），
    //   轮数上限仍是 w+h，"有没有变化"的判据也相同。变的只是**读的粒度**：
    //   旧实现每轮克隆整张图并全图重扫；新实现每轮只备份候选像素的 RGB。
    //   非候选像素的 RGB 永不变，读它等于读当前值——所以不必备份它们。
    //   （逐位等价由 `defringe_matches_reference_iteration` 这条单测钉住。）
    let mut old_rgb: Vec<[u8; 3]> = Vec::with_capacity(cand.len());
    for _ in 0..(w + h) {
        old_rgb.clear();
        for &px in &cand {
            let i = px * 4;
            old_rgb.push([out.rgba[i], out.rgba[i + 1], out.rgba[i + 2]]);
        }
        let mut changed = false;
        for (ci, &px) in cand.iter().enumerate() {
            let i = px * 4;
            let a = out.rgba[i + 3]; // alpha 从不改动
            let me = old_rgb[ci];
            if !is_white_edge([me[0], me[1], me[2], a]) {
                continue; // 本轮已不是候选（自身颜色刚被改掉）
            }
            let x = px % w;
            let y = px / w;
            let mut best_a = 0u8;
            let mut best = [0u8; 3];
            for (dx, dy) in [(1isize, 0isize), (-1, 0), (0, 1), (0, -1)] {
                let nx = x as isize + dx;
                let ny = y as isize + dy;
                if nx < 0 || ny < 0 || nx >= w as isize || ny >= h as isize {
                    continue;
                }
                let npx = ny as usize * w + nx as usize;
                let j = npx * 4;
                let na = out.rgba[j + 3]; // alpha 恒定 → 选中哪个邻居每轮都一样
                if na > best_a {
                    best_a = na;
                    // 邻居的**本轮开始** RGB：候选邻居取备份，非候选邻居直接读当前值
                    // （非候选的 RGB 永不变，与备份等价）。
                    // `cand` 按像素下标递增，二分即得下标。
                    best = match cand.binary_search(&npx) {
                        Ok(nj) => old_rgb[nj],
                        Err(_) => [out.rgba[j], out.rgba[j + 1], out.rgba[j + 2]],
                    };
                }
            }
    if best_a > a {
                out.rgba[i] = best[0];
                out.rgba[i + 1] = best[1];
                out.rgba[i + 2] = best[2];
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    out
}

/// [`defringe_white`] 的原地版：直接改写 `src`，不分配输出缓冲与初始克隆
/// （皮肤加载期峰值优化）。算法与逐位语义与克隆版完全相同——所有读写都走同一
/// 份像素，"候选只看自身、候选集只缩小不扩大"的性质不依赖输入输出分离；
/// 等价性由 `inplace_variants_match_clone_versions_bitwise` 钉死。
pub(super) fn defringe_inplace(src: &mut RgbaBitmap) {
    let is_white_edge = |p: [u8; 4]| {
        let (mn, mx) = p[..3].iter().fold((255u8, 0u8), |(a, b), &v| (a.min(v), b.max(v)));
        mn >= 200 && mx.saturating_sub(mn) <= 40
    };
    let (w, h) = (src.w as usize, src.h as usize);

    // ── 候选集（近白 + 低 α）——与克隆版同一判定，工作区就是 src 自己。 ──
    let mut cand: Vec<usize> = Vec::new();
    for y in 0..h {
        for x in 0..w {
            let i = (y * w + x) * 4;
            let a = src.rgba[i + 3];
            if a == 0 || a == 255 || a >= 160 {
                continue;
            }
            if !is_white_edge([src.rgba[i], src.rgba[i + 1], src.rgba[i + 2], a]) {
                continue;
            }
            cand.push(y * w + x);
        }
    }
    if cand.is_empty() {
        return;
    }

    // ── 迭代：与克隆版同款同步迭代，只是读写都在 src 上。 ──
    let mut old_rgb: Vec<[u8; 3]> = Vec::with_capacity(cand.len());
    for _ in 0..(w + h) {
        old_rgb.clear();
        for &px in &cand {
            let i = px * 4;
            old_rgb.push([src.rgba[i], src.rgba[i + 1], src.rgba[i + 2]]);
        }
        let mut changed = false;
        for (ci, &px) in cand.iter().enumerate() {
            let i = px * 4;
            let a = src.rgba[i + 3];
            let me = old_rgb[ci];
            if !is_white_edge([me[0], me[1], me[2], a]) {
                continue;
            }
            let x = px % w;
            let y = px / w;
            let mut best_a = 0u8;
            let mut best = [0u8; 3];
            for (dx, dy) in [(1isize, 0isize), (-1, 0), (0, 1), (0, -1)] {
                let nx = x as isize + dx;
                let ny = y as isize + dy;
                if nx < 0 || ny < 0 || nx >= w as isize || ny >= h as isize {
                    continue;
                }
                let npx = ny as usize * w + nx as usize;
                let j = npx * 4;
                let na = src.rgba[j + 3];
                if na > best_a {
                    best_a = na;
                    best = match cand.binary_search(&npx) {
                        Ok(nj) => old_rgb[nj],
                        Err(_) => [src.rgba[j], src.rgba[j + 1], src.rgba[j + 2]],
                    };
                }
            }
            if best_a > a {
                src.rgba[i] = best[0];
                src.rgba[i + 1] = best[1];
                src.rgba[i + 2] = best[2];
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
}

/// alpha 合成：top 覆盖在 bottom 上（非预乘 RGBA），等价于 DDNet 的两遍 blend
/// （render.cpp::RenderTee6 的 Pass0 outline / Pass1 fill，SRC_ALPHA 混合）。
/// 合成只做纯 blend；白边清理在 [`defringe_white`] 里做（两者职责分离）。
/// ★ O5 后生产路径改走 `alpha_composite_into`；本函数仅作为等价性对拍基准保留（cfg(test)）。
#[cfg(test)]
pub(super) fn alpha_composite(bottom: &RgbaBitmap, top: &RgbaBitmap) -> Option<RgbaBitmap> {
    if bottom.w != top.w || bottom.h != top.h {
        return None;
    }
    let mut out = vec![0u8; bottom.rgba.len()];
    for i in 0..bottom.h as usize * bottom.w as usize {
        let p = i * 4;
        let ba = bottom.rgba[p + 3] as f32 / 255.0;
        let ta = top.rgba[p + 3] as f32 / 255.0;
        let oa = ta + ba * (1.0 - ta);
        if oa <= 0.0 {
            continue;
        }
        for c in 0..3 {
            let v =
                (top.rgba[p + c] as f32 * ta + bottom.rgba[p + c] as f32 * ba * (1.0 - ta)) / oa;
            out[p + c] = v.round().clamp(0.0, 255.0) as u8;
        }
        out[p + 3] = (oa * 255.0).round().clamp(0.0, 255.0) as u8;
    }
    RgbaBitmap::new(bottom.w, bottom.h, out)
}

/// [`alpha_composite`] 的原地版：合成结果直接写回 `bottom`，省掉一份输出缓冲
/// （皮肤加载期峰值优化）。同一像素位置先读齐两源再写、逐像素独立 → 原地安全；
/// 完全透明（α=0）像素与原版一致把 RGB 一并归零（原版输出缓冲初始全 0，原地版
/// 必须显式清零才逐位等价——透明区填充白不能残留）。等价性由
/// `inplace_variants_match_clone_versions_bitwise` 钉死。
pub(super) fn alpha_composite_into(bottom: &mut RgbaBitmap, top: &RgbaBitmap) -> Option<()> {
    if bottom.w != top.w || bottom.h != top.h {
        return None;
    }
    for i in 0..bottom.h as usize * bottom.w as usize {
        let p = i * 4;
        let (br, bg, bb) = (bottom.rgba[p], bottom.rgba[p + 1], bottom.rgba[p + 2]);
        let ba = bottom.rgba[p + 3] as f32 / 255.0;
        let ta = top.rgba[p + 3] as f32 / 255.0;
        let oa = ta + ba * (1.0 - ta);
        if oa <= 0.0 {
            bottom.rgba[p] = 0;
            bottom.rgba[p + 1] = 0;
            bottom.rgba[p + 2] = 0;
            bottom.rgba[p + 3] = 0;
            continue;
        }
        let bch = [br, bg, bb];
        for c in 0..3 {
            let v = (top.rgba[p + c] as f32 * ta + bch[c] as f32 * ba * (1.0 - ta)) / oa;
            bottom.rgba[p + c] = v.round().clamp(0.0, 255.0) as u8;
        }
        bottom.rgba[p + 3] = (oa * 255.0).round().clamp(0.0, 255.0) as u8;
    }
    Some(())
}

/// 可切换资源 id：皮肤 + 键盘布局（动作全固化，不再是资产）。
/// `hue` 是 UI 调参，随加载一并烘进切出的部件位图（0 = 原样）。
#[derive(Clone, Debug)]
pub(super) struct SkinIds<'a> {
    pub skin: &'a str,
    pub layout: &'a str,
    pub hue: f32,
    /// 键帽配色：**已从 vk 风格体系解析好**（见 [`super::style::resolve`]），
    /// 布局选 bundle 时随 bundle 内嵌风格。测试注入用 `KeyboardPetStyle::builtin()`。
    pub style: KeyboardPetStyle,
    /// 紧凑键盘样式：只影响几何缩放，不改变布局数据本身。
    pub compact: bool,
    /// 键帽大小（画布 px，6~72，出厂 24）：直接定义每格尺寸，见 `PetBoard::load`。
    pub key_size: f32,
}

/// 从扁平化资产目录加载；切割与动作全固化（见文件头）。
/// 皮肤 PNG 决定"是否算模块化皮肤"；键盘布局来自虚拟键盘目录，桌宠目录只放皮肤。
/// 返回 Ok(Some(skin)) = 新格式已加载；Ok(None) = 没有这张皮肤 PNG（回退旧 skin.json）；
/// Err = 模块文件存在但损坏（或连默认模块都没有）。
pub(super) fn load(root: &Path, ids: &SkinIds<'_>) -> Result<Option<PartsSkin>, String> {
    load_inner(root, ids, false)
}

/// 测试用：加载皮肤并**保留独立眼位图**。
///
/// 生产路径在合并图齐备时会释放独立眼（那是死数据，见 [`load_inner`] 里的说明），
/// 于是"切图对不对"这条断言在生产路径上没法验——它验的是 1×1 占位。
/// 这条入口让切图正确性仍然可测，而不必给 [`SkinIds`] 加一个只为测试存在的开关
/// （那要在十来个构造点上跟着改）。
#[cfg(test)]
pub(super) fn load_keep_standalone_eyes(
    root: &Path,
    ids: &SkinIds<'_>,
) -> Result<Option<PartsSkin>, String> {
    load_inner(root, ids, true)
}

fn load_inner(
    root: &Path,
    ids: &SkinIds<'_>,
    keep_standalone_eyes: bool,
) -> Result<Option<PartsSkin>, String> {
    let idstr = ids.skin;
    if !super::actions::readable_asset_id(idstr) {
        return Ok(None);
    }
    let skin_png = root.join("skins").join(format!("{idstr}.png"));
    if !skin_png.exists() {
        return Ok(None);
    }
    // 皮肤只认 PNG：布局来自虚拟键盘目录（`Keyboard/layouts/`），
    // 不再要求桌宠目录里有同名布局——"丢一张 PNG 就能用"因此才成立。
    let raw = super::load_file(&skin_png)?;

    // 身体/眼睛/手/脚：尺寸由绘制端按 BaseSize 给定（与贴图像素无关），吃高分辨率切图。
    let stacked_hi = |fill: CutRect, outline: CutRect, target: (u32, u32)| -> Option<RgbaBitmap> {
        // ★ 两层都要清白边：twintri 的 hand fill 半透明边近白 2663 个——fill 画在
        // outline 之上，白边像素落在黑描边上就是用户看到的"黑圈内的白线"。
        // ★ O5 缓冲复用：原地调色/清白边/合成写回，链路峰值从 3 份降到 2 份
        // （400×400 时省约 640KB/次）；逐位等价由三重锁钉死——随机位图逐函数对拍
        // （tests::inplace_variants_match_clone_versions_bitwise）、defringe 双实现
        // 对拍（defringe_matches_reference_iteration）、真实资产端到端
        // （inplace_chain_matches_clone_chain_on_real_skins）。
        let mut top = cut_rect_hi(&raw, fill, target)?;
        tint_inplace(&mut top, ids.hue);
        defringe_inplace(&mut top);
        let mut bottom = cut_rect_hi(&raw, outline, target)?;
        tint_inplace(&mut bottom, ids.hue);
        defringe_inplace(&mut bottom);
        alpha_composite_into(&mut bottom, &top)?;
        Some(bottom)
    };
    let canvas = CANVAS;

    // 身体：96×96（SD）/ 上限 400×400（UHD）
    let body_bmp = Rc::new(
        stacked_hi(CUT_BODY_FILL, CUT_BODY_OUTLINE, (BODY_BAKE, BODY_BAKE))
            .ok_or("固定切图缺 body")?,
    );
    let body = PartImage {
        bmp: Rc::clone(&body_bmp),
        x: REST_BODY.0,
        y: REST_BODY.1,
        s: REST_BODY.2,
    };

    // 眼睛：第 3 行第 2..7 列，6 个状态（原生上限 160×160）
    //
    // ★ 两阶段：先把每个状态的源图切出来并烘好，再决定**独立眼位图要不要留**。
    //
    // 独立眼（原图 + 右眼镜像，共 12 张）在"合并图齐备"时是**死数据**：渲染端
    // `draw_tee` 优先走合并图（`eyes_pair.get(state).or_else(|| eyes_pair.get("normal"))`），
    // 只要 `eyes_pair` 非空，两只独立眼 quad 的回退分支就永远不会执行——
    // twintri 下这 12 张 160×160 = **1.23 MB**，占皮肤部件的 42%。
    //
    // 于是这里在合并图齐备时**只保留键、不保留像素**（键是表情状态判定用的
    // `contains_key`，与像素无关）；合并图缺失的老素材走原路径，像素与行为都不变。
    let mut eye_src: Vec<(String, Rc<RgbaBitmap>, Rc<RgbaBitmap>, Option<Rc<RgbaBitmap>>)> =
        Vec::new();
    for (st, gx) in EYE_STATES.iter().zip(CUT_EYE_COLS) {
        let Some(mut bmp) = cut_rect_hi(&raw, (gx, CUT_EYE_ROW, 1, 1), (EYE_BAKE, EYE_BAKE)) else {
            continue;
        };
        // ★ twintri surprise 眼下缘的白糊：该眼图半透明 8296 个里近白 3520（低α 3478），
        // 是透明区填充残留而非作者画的颜色。精准 defringe_white 只碰近白低α，
        // kirby/default 的彩色半透明边（近白数=0）一概不碰。
        tint_inplace(&mut bmp, ids.hue);
        defringe_inplace(&mut bmp);
        let bmp = Rc::new(bmp);
        // ★ 官方右眼是水平镜像的 quad（render.cpp:560 负宽度 / teeview Tee.ts:354
        // `Canvas.flip`）。模块化皮肤此前只有 6 张原眼图，`draw_tee` 查 `{state}_m`
        // 落回未镜像的原图，右眼等于左眼。这里按同款补镜像图。
        let mirrored = hand3d::flip_h(&bmp);
        // QQ 弹变形用的一体双眼图：左眼原图 + 镜像右眼按官方眼距拼成一张宽图。
        let pair = join_eye_pair(&bmp, &mirrored).map(Rc::new);
        eye_src.push((st.to_ascii_lowercase(), bmp, Rc::new(mirrored), pair));
    }
    // 合并图齐备（至少有一张）→ 渲染端恒走合并图路径 → 独立眼是死数据。
    let pair_ready = eye_src.iter().any(|(_, _, _, p)| p.is_some());
    let mut eyes = HashMap::new();
    let mut eyes_pair = HashMap::new();
    let part = |bmp: Rc<RgbaBitmap>| PartImage {
        bmp,
        x: REST_EYES.0,
        y: REST_EYES.1,
        s: REST_EYES.2,
    };
    // 占位：1×1 透明。释放的是像素，**键必须留着**（表情状态判定按 `contains_key`）。
    let placeholder = Rc::new(
        RgbaBitmap::new(1, 1, vec![0u8; 4]).ok_or("独立眼占位图构造失败")?,
    );
    for (st, bmp, mirrored, pair) in eye_src {
        if pair_ready && !keep_standalone_eyes {
            eyes.insert(st.clone(), part(Rc::clone(&placeholder)));
            eyes.insert(format!("{st}_m"), part(Rc::clone(&placeholder)));
        } else {
            eyes.insert(st.clone(), part(Rc::clone(&bmp)));
            eyes.insert(format!("{st}_m"), part(mirrored));
        }
        if let Some(pair) = pair {
            eyes_pair.insert(st, part(pair));
        }
    }
    if eyes.is_empty() {
        return Err("固定切图缺 eyes".into());
    }

    // 手：一张 hand 图，右手水平镜像
    // ★ 手改用高分辨率切图（与身体/眼睛同款）：原生 360px/格不再降到 32px，
    // 预烘旋转从高清源采样，手才不糊。绘制端用 canonical 32 基准保持显示尺寸不变。
    let hand_bmp = Rc::new(
        stacked_hi(CUT_HAND_FILL, CUT_HAND_OUTLINE, (HAND_BAKE, HAND_BAKE))
            .ok_or("固定切图缺 hand")?,
    );
    let hand_mirror = Rc::new(hand3d::flip_h(&hand_bmp));
    let mut hands = HashMap::new();
    let mut hands_rest = HashMap::new();
    for (side, bmp, rest) in [
        ("left", Rc::clone(&hand_bmp), REST_HAND_LEFT),
        ("right", Rc::clone(&hand_mirror), REST_HAND_RIGHT),
    ] {
        let ((x, y, s), angle, flip) = rest;
        hands_rest.insert(
            side.to_string(),
            RestSpec {
                bmp: Rc::clone(&bmp),
                x,
                y,
                angle,
                scale: s,
                flip,
            },
        );
        hands.insert(side.to_string(), PartImage { bmp, x, y, s });
    }

    // ★ 脚旋转烘焙的高分辨率源：官方是 GPU 直接双线性旋转原生纹理；离线等价物 =
    // 尽量保留细节的源（UHD 盒式缩小到 192×96，SD 双线性放大到 192×96）+ 双线性旋转。
    // 从 32px/格 canonical 图直接烘的话，~73px 变体放大 3 倍必然马赛克（走动时可见）。
    let feet_hr = {
        let cut_native = |rect: CutRect| -> Option<RgbaBitmap> {
            let (gx, gy, gw, gh) = rect;
            let cw = raw.w as i32 / ATLAS_COLS;
            let chh = raw.h as i32 / ATLAS_ROWS;
            raw.crop(gx * cw, gy * chh, gw * cw, gh * chh)
        };
        let target = (192u32, 96u32);
        let build = |fill: CutRect, outline: CutRect| -> Option<RgbaBitmap> {
            // ★ O5 缓冲复用：与 stacked_hi 同款原地链路（feet crop 图更大，省得更多）。
            let mut f = cut_native(fill)?;
            tint_inplace(&mut f, ids.hue);
            defringe_inplace(&mut f);
            // ★ 同 stacked_hi：fill/outline 两层都清近白低α残留。
            let mut o = cut_native(outline)?;
            tint_inplace(&mut o, ids.hue);
            defringe_inplace(&mut o);
            alpha_composite_into(&mut o, &f)?;
            let comp = o;
            if target.0 <= comp.w {
                resize_box(&comp, target.0, target.1)
            } else {
                resize_bilinear(&comp, target.0, target.1)
            }
        };
        let front = build(CUT_FEET_FILL, CUT_FEET_OUTLINE).ok_or("固定切图缺 feet(HR)")?;
        let back = hand3d::flip_h(&front);
        (Rc::new(back), Rc::new(front))
    };
    // 静止脚：★ 改用高分辨率 feet_hr 源（与走动脚同款），不再用降采样到 32px 的
    // foot_bmp——否则静止坐姿的脚预烘旋转从低分辨率采样，看着特别糊（用户报的 bug）。
    let feet_hr_back = Rc::clone(&feet_hr.0);
    let feet_hr_front = Rc::clone(&feet_hr.1);
    let mut feet_rest = HashMap::new();
    let feet_back = {
        let ((x, y, s), angle, flip) = REST_FOOT_BACK;
        let bmp = Rc::clone(&feet_hr_back);
        feet_rest.insert(
            "back".into(),
            FootRest {
                bmp: Rc::clone(&bmp),
                x,
                y,
                s,
                baked: hand3d::bake_foot(&bmp, angle, flip),
            },
        );
        Some(PartImage {
            bmp,
            x: 0.0,
            y: 0.0,
            s: 1.0,
        })
    };
    let feet_front = {
        let ((x, y, s), angle, flip) = REST_FOOT_FRONT;
        let bmp = Rc::clone(&feet_hr_front);
        feet_rest.insert(
            "front".into(),
            FootRest {
                bmp: Rc::clone(&bmp),
                x,
                y,
                s,
                baked: hand3d::bake_foot(&bmp, angle, flip),
            },
        );
        Some(PartImage {
            bmp,
            x: 0.0,
            y: 0.0,
            s: 1.0,
        })
    };

    // 键帽配色已由 mod.rs 从 vk 风格体系解析好（`style::resolve`），这里直接用；
    // 布局选 bundle 时风格随 bundle 内嵌样式（与 vk 行为一致）。
    let style = ids.style.clone();
    // 键盘板：直接消费虚拟键盘的布局（`Keyboard/layouts/`）。布局失败时
    // 仍然保留人物（空布局 = 只有人物），不让一张坏 JSON 把整个桌宠拖没。
    let kb_layout = match super::board::PetBoard::load(
        ids.layout,
        canvas.0 as f32,
        style,
        ids.compact,
        ids.key_size,
    ) {
            Ok(b) => Some(b),
            Err(e) => {
                log::warn!("键盘桌宠布局加载失败：{e}");
                None
            }
        };
    // 场景高度 = 人物区（0.72×410）+ 键盘板高 + 底边距。人物坐标基准仍是 612×410，
    // 手位/脚位不随布局长高漂移。
    let scene_h = kb_layout.as_ref().map_or(canvas.1, |b| {
        (super::CHAR_ZONE_H + b.height + super::KB_BOTTOM_PAD)
            .ceil()
            .max(canvas.1 as f32) as u32
    });

    Ok(Some(PartsSkin {
        canvas,
        body,
        eyes,
        eyes_pair,
        hands,
        hands_rest,
        feet_back,
        feet_front,
        feet_hr: Some(feet_hr),
        feet_rest,
        scene: (canvas.0, scene_h),
        kb_layout,
    }))
}

/// 旧版 `defringe_white` 的逐字副本 —— **等价性基准**。
///
/// 生产实现已改成"候选集 + 稀疏同步迭代"（不再每轮克隆整张图、不再每轮全图重扫），
/// 这个副本是"结果必须逐位相同"的唯一硬证据：`defringe_matches_reference_iteration`
/// 拿它当基准。
///
/// ★ 改生产实现时若语义变了，那条单测会红——那时才决定要不要更新基准。更新基准
///   等于承认画质行为变了，必须写清理由并重跑真机对比（"内存省了但白边回来了"
///   是比"内存没省"更糟的结果）。
#[cfg(test)]
pub(super) fn defringe_white_reference(src: &RgbaBitmap) -> RgbaBitmap {
    let is_white_edge = |p: [u8; 4]| {
        let (mn, mx) = p[..3].iter().fold((255u8, 0u8), |(a, b), &v| (a.min(v), b.max(v)));
        mn >= 200 && mx.saturating_sub(mn) <= 40
    };
    let (w, h) = (src.w as usize, src.h as usize);
    let mut out = src.clone();
    for _ in 0..(w + h) {
        let mut changed = false;
        let snapshot = out.rgba.clone();
        for y in 0..h {
            for x in 0..w {
                let i = (y * w + x) * 4;
                let a = snapshot[i + 3];
                if a == 0 || a == 255 || a >= 160 {
                    continue; // 只处理低 α 半透明
                }
                if !is_white_edge([snapshot[i], snapshot[i + 1], snapshot[i + 2], a]) {
                    continue; // 只处理近白填充残留
                }
                let mut best_a = 0u8;
                let mut best = [0u8; 3];
                for (dx, dy) in [(1isize, 0isize), (-1, 0), (0, 1), (0, -1)] {
                    let nx = x as isize + dx;
                    let ny = y as isize + dy;
                    if nx < 0 || ny < 0 || nx >= w as isize || ny >= h as isize {
                        continue;
                    }
                    let j = (ny as usize * w + nx as usize) * 4;
                    if snapshot[j + 3] > best_a {
                        best_a = snapshot[j + 3];
                        best = [snapshot[j], snapshot[j + 1], snapshot[j + 2]];
                    }
                }
                if best_a > a {
                    out.rgba[i] = best[0];
                    out.rgba[i + 1] = best[1];
                    out.rgba[i + 2] = best[2];
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }
    out
}

#[cfg(test)]
mod defringe_tests {
    use super::{defringe_white, defringe_white_reference};
    use crate::core::image::RgbaBitmap;

    /// 确定性伪随机（固定种子的 LCG）：测试要能复现，不能靠系统随机。
    fn lcg(seed: &mut u64) -> u64 {
        *seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        *seed >> 33
    }

    /// 造一张"会触发传播"的图：
    /// - 底：α=255 的深色（邻居 α 最高 → 候选被染成它的颜色）
    /// - 中间：α=30 的近白块（候选）
    /// - 另有一块 α=200 的近白（α≥160 → 非候选，必须原样不动）
    /// - 另有一块 α=100 的彩色（非近白 → 非候选，必须原样不动）
    fn crafted() -> RgbaBitmap {
        let (w, h) = (24u32, 24u32);
        let mut rgba = vec![0u8; (w * h * 4) as usize];
        for i in 0..(w as usize * h as usize) {
            rgba[i * 4..i * 4 + 4].copy_from_slice(&[20, 30, 40, 255]);
        }
        let put = |rgba: &mut Vec<u8>, x: u32, y: u32, c: [u8; 4]| {
            let i = ((y * w + x) * 4) as usize;
            rgba[i..i + 4].copy_from_slice(&c);
        };
        for y in 4..9u32 {
            for x in 4..9u32 {
                put(&mut rgba, x, y, [255, 255, 255, 30]);
            }
        }
        for y in 12..15u32 {
            for x in 4..8u32 {
                put(&mut rgba, x, y, [255, 255, 255, 200]); // α≥160：非候选
            }
        }
        for y in 16..19u32 {
            for x in 4..8u32 {
                put(&mut rgba, x, y, [255, 0, 0, 100]); // 彩色：非候选
            }
        }
        RgbaBitmap::new(w, h, rgba).expect("crafted bitmap")
    }

    /// 随机图：α 与 RGB 都从离散集合里取，覆盖"半透明近白 / 半透明彩色 /
    /// 不透明近白 / 全透明"四种组合在网格上的各种交错。
    fn random(seed: u64) -> RgbaBitmap {
        let (w, h) = (31u32, 17u32);
        let mut s = seed;
        let mut rgba = vec![0u8; (w * h * 4) as usize];
        for i in 0..(w as usize * h as usize) {
            let a = match lcg(&mut s) % 6 {
                0 => 0u8,
                1 => 30,
                2 => 100,
                3 => 159,
                4 => 200,
                _ => 255,
            };
            let rgb = match lcg(&mut s) % 4 {
                0 => [255u8, 255, 255],
                1 => [210, 215, 220], // 近白但有一点点色偏
                2 => [200, 40, 60],   // 彩色
                _ => [0, 0, 0],
            };
            rgba[i * 4..i * 4 + 4].copy_from_slice(&[rgb[0], rgb[1], rgb[2], a]);
        }
        RgbaBitmap::new(w, h, rgba).expect("random bitmap")
    }

    /// ★ 逐位等价：候选集实现必须与旧的全图迭代实现**逐字节相同**。
    ///
    /// 这是"内存省了但画质没变"的硬证据。覆盖手工构造的传播案例 + 多个随机种子。
    #[test]
    fn defringe_matches_reference_iteration() {
        let mut cases = vec![crafted()];
        for seed in 1..=8u64 {
            cases.push(random(seed));
        }
        for (i, src) in cases.iter().enumerate() {
            let got = defringe_white(src);
            let want = defringe_white_reference(src);
            assert_eq!(
                got.rgba, want.rgba,
                "第 {i} 张图：新实现与旧实现结果不一致（逐字节）"
            );
        }
    }

    /// 手工案例必须**真的**改了东西（否则上面那条可能因为"两边都没改"而假通过）。
    #[test]
    fn crafted_case_actually_changes_pixels() {
        let src = crafted();
        let out = defringe_white(&src);
        assert_ne!(
            out.rgba, src.rgba,
            "构造的图应当触发白边清除，否则等价性测试是空跑"
        );
        // α 一律不动（alpha 本身不碰是这道工序的契约）。
        for i in 0..src.rgba.len() / 4 {
            assert_eq!(
                out.rgba[i * 4 + 3],
                src.rgba[i * 4 + 3],
                "第 {i} 个像素的 alpha 被改了——白边清除只换 RGB"
            );
        }
    }

    /// ★ O5 等价性锁（真实资产端到端）：原地链路（tint_inplace → defringe_inplace →
    /// alpha_composite_into）与克隆链路（tint_bitmap → defringe_white →
    /// alpha_composite）对真实皮肤 twintri/default 的每个部件——body/hand/feet
    /// 三组两层合成 + 6 眼单层——**逐字节一致**，hue=0（出厂）与非零两档都覆盖。
    /// 函数级等价另有 `defringe_matches_reference_iteration` 与
    /// `keyboard_pet::tests::inplace_variants_match_clone_versions_bitwise` 两道锁；
    /// 本测试钉的是"组合起来在真实素材上也没变"。
    #[test]
    fn inplace_chain_matches_clone_chain_on_real_skins() {
        use super::{
            alpha_composite, alpha_composite_into, cut_rect_hi, defringe_inplace,
            defringe_white, tint_bitmap, tint_inplace, BODY_BAKE, CUT_BODY_FILL,
            CUT_BODY_OUTLINE, CUT_EYE_COLS, CUT_EYE_ROW, CUT_FEET_FILL, CUT_FEET_OUTLINE,
            CUT_HAND_FILL, CUT_HAND_OUTLINE, EYE_BAKE, HAND_BAKE,
        };
        use std::path::Path;
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/Keyboard/skins");
        let pairs = [
            (CUT_BODY_FILL, CUT_BODY_OUTLINE, (BODY_BAKE, BODY_BAKE), "body"),
            (CUT_HAND_FILL, CUT_HAND_OUTLINE, (HAND_BAKE, HAND_BAKE), "hand"),
            (CUT_FEET_FILL, CUT_FEET_OUTLINE, (192, 96), "feet"),
        ];
        for (skin, hue) in [
            ("twintri", 0.0f32),
            ("twintri", 120.0),
            ("default", 0.0),
            ("default", 120.0),
        ] {
            let raw = crate::core::image::load_png(&root.join(format!("{skin}.png")))
                .unwrap_or_else(|| panic!("加载 {skin}.png 失败"));
            for (fill, outline, target, tag) in pairs {
                let top_c = defringe_white(&tint_bitmap(
                    &cut_rect_hi(&raw, fill, target).unwrap(),
                    hue,
                ));
                let bot_c = defringe_white(&tint_bitmap(
                    &cut_rect_hi(&raw, outline, target).unwrap(),
                    hue,
                ));
                let comp_c = alpha_composite(&bot_c, &top_c).unwrap();
                let mut top_i = cut_rect_hi(&raw, fill, target).unwrap();
                tint_inplace(&mut top_i, hue);
                defringe_inplace(&mut top_i);
                let mut bot_i = cut_rect_hi(&raw, outline, target).unwrap();
                tint_inplace(&mut bot_i, hue);
                defringe_inplace(&mut bot_i);
                // ★ bottom 层对比必须在合成**之前**：alpha_composite_into 会把 bot_i
                // 改写成合成结果（α=0 处按原版口径清零 RGB），拿它对 bottom 层会假红。
                let bot_i_defr = bot_i.clone();
                alpha_composite_into(&mut bot_i, &top_i).unwrap();
                assert_eq!(top_c.rgba, top_i.rgba, "{skin} hue={hue} {tag} top 层不一致");
                assert_eq!(
                    bot_c.rgba, bot_i_defr.rgba,
                    "{skin} hue={hue} {tag} bottom 层不一致"
                );
                assert_eq!(comp_c.rgba, bot_i.rgba, "{skin} hue={hue} {tag} 合成不一致");
            }
            for gx in CUT_EYE_COLS {
                let b_c = defringe_white(&tint_bitmap(
                    &cut_rect_hi(&raw, (gx, CUT_EYE_ROW, 1, 1), (EYE_BAKE, EYE_BAKE)).unwrap(),
                    hue,
                ));
                let mut b_i = cut_rect_hi(&raw, (gx, CUT_EYE_ROW, 1, 1), (EYE_BAKE, EYE_BAKE))
                    .unwrap();
                tint_inplace(&mut b_i, hue);
                defringe_inplace(&mut b_i);
                assert_eq!(b_c.rgba, b_i.rgba, "{skin} hue={hue} eye{gx} 不一致");
            }
        }
    }
}

#[cfg(test)]
mod atlas_grid_tests {
    use super::*;

    fn solid(w: u32, h: u32) -> Rc<RgbaBitmap> {
        Rc::new(RgbaBitmap::new(w, h, vec![180; (w as usize) * (h as usize) * 4]).expect("尺寸合法"))
    }

    /// 镜像 DDNet `CheckImageDivisibility(..., AllowResize=true)` + `HighestBit`：
    /// 宽坏按宽求最大 2 的幂导出高；宽整除但高坏则反向；已合法原样返回。
    #[test]
    fn atlas_grid_matches_ddnet_divisibility_resize() {
        let valid = normalize_atlas_grid(solid(2048, 1024), 32, 16).expect("合法网格");
        assert_eq!((valid.w, valid.h), (2048, 1024), "合法高清不重采样");
        let width_broken = normalize_atlas_grid(solid(1500, 750), 32, 16).expect("宽坏可归一");
        assert_eq!((width_broken.w, width_broken.h), (1024, 512), "按宽最高位 1024×512");
        let height_broken = normalize_atlas_grid(solid(1024, 500), 32, 16).expect("高坏可归一");
        assert_eq!((height_broken.w, height_broken.h), (512, 256), "按高最高位 256→512×256");
        let tiny = normalize_atlas_grid(solid(17, 9), 32, 16).expect("小于网格也补足下限");
        assert_eq!((tiny.w, tiny.h), (32, 16), "最小合法画布");
        assert!(normalize_atlas_grid(Rc::new(RgbaBitmap { w: 0, h: 0, rgba: Vec::new() }), 32, 16).is_none());
    }
}
