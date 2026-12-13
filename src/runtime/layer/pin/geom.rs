use crate::core::image::RgbaBitmap;
use windui::geometry::{Color, Rect};
use windui::render::Canvas;
use windui::render::Paint as WPaint;

// 兄弟子模块同属 pin 命名空间，glob 互引（未用不告警）。
use super::*;

/// 透明度一步：`notches` 格（正=更不透明），钳在 [`ALPHA_MIN`]-[`ALPHA_MAX`]。纯函数。
pub(super) fn alpha_step(alpha: u8, notches: i32) -> u8 {
    let next = alpha as i32 + notches * ALPHA_STEP as i32;
    next.clamp(ALPHA_MIN as i32, ALPHA_MAX as i32) as u8
}

/// 百分比 → `SetLayeredWindowAttributes` 的整窗 alpha（0..=255）。
pub(super) fn pct_to_alpha(pct: u8) -> u8 {
    ((pct as f32 / 100.0) * 255.0).round().clamp(0.0, 255.0) as u8
}

// ── 取色（吸管）──
//
// 三个纯函数 + 一个共用矩形来源：`paint` 画图片、`on_event` 取样必须用**同一个**
// 显示矩形，否则"看到哪、取到哪"会差一个缩放。抽 `image_pixel_at` 为纯函数是为了
// 可测——映射错误（DPI 取整、fit 居中偏移）在真机上肉眼难查，单测逐值钉死。

/// 窗口内逻辑坐标 → 图片像素。`img` 是图片的显示矩形（显示尺寸 ↔ 位图尺寸线性对应，
/// 见 `PinCanvas::image_rect`）；光标不在图片上时 `None`。
pub(super) fn image_pixel_at(
    img_w: u32,
    img_h: u32,
    img: Rect,
    pos: (f32, f32),
) -> Option<(u32, u32)> {
    if img_w == 0 || img_h == 0 || img.w <= 0 || img.h <= 0 {
        return None;
    }
    let fx = pos.0 - img.x as f32;
    let fy = pos.1 - img.y as f32;
    if fx < 0.0 || fy < 0.0 {
        return None;
    }
    let px = (fx * img_w as f32 / img.w as f32).floor() as i32;
    let py = (fy * img_h as f32 / img.h as f32).floor() as i32;
    if px >= img_w as i32 || py >= img_h as i32 {
        None
    } else {
        Some((px as u32, py as u32))
    }
}

/// 取位图指定像素的 RGB。越界返 `None`：显示矩形与位图在旋转/缩放的瞬间可能短暂
/// 不同步，取色宁可空一手，绝不越界读。
pub(super) fn sample_rgb(bmp: &RgbaBitmap, px: (u32, u32)) -> Option<[u8; 3]> {
    if px.0 >= bmp.w || px.1 >= bmp.h {
        return None;
    }
    let i = (px.1 as usize * bmp.w as usize + px.0 as usize) * 4;
    Some([bmp.rgba[i], bmp.rgba[i + 1], bmp.rgba[i + 2]])
}

/// 取色徽标的**分行文本**（用户口径：不同颜色系统分行显示、带名字、左对齐）：
///
/// ```text
/// HEX: #0A141E
/// RGB: 10,20,30
/// HSL: 204°,50%,8%
/// ```
///
/// HEX/RGB/HSL 是取色器三件套（HEX 网页、RGB 编程、HSL 设计调色最常用）；刚复制过时
/// 首行前缀「已复制 · 」。纯函数。
pub(super) fn pick_lines(rgb: [u8; 3], copied: bool) -> Vec<String> {
    let head = if copied { "已复制 · " } else { "" };
    vec![
        format!("{head}HEX: {}", hex_value(rgb)),
        format!("RGB: {}", rgb_value(rgb)),
        format!("HSL: {}", hsl_value(rgb)),
    ]
}

/// `#RRGGBB`（大写，与截图取色同走 `core::color`，不手写格式串）。
pub(super) fn hex_value(rgb: [u8; 3]) -> String {
    crate::core::color::Rgba::from_array([rgb[0], rgb[1], rgb[2], 255]).to_hex_rgb()
}

/// `R,G,B` 十进制三元组（无空格，用户样例口径）。
pub(super) fn rgb_value(rgb: [u8; 3]) -> String {
    format!("{},{},{}", rgb[0], rgb[1], rgb[2])
}

/// `H°,S%,L%`（HSL，CSS/设计工具通用口径）。
pub(super) fn hsl_value(rgb: [u8; 3]) -> String {
    let (h, s, l) = rgb_to_hsl(rgb);
    format!("{h}°,{s}%,{l}%")
}

/// RGB → HSL（标准公式，`max==min` 时 S=0 免除除零）。角度钳回 0..360，S/L 取整到
/// 百分数。纯函数——换算错了（色相偏移、明度颠倒）在真机上肉眼难查，单测逐值钉死。
pub(super) fn rgb_to_hsl(rgb: [u8; 3]) -> (i32, u8, u8) {
    let r = rgb[0] as f32 / 255.0;
    let g = rgb[1] as f32 / 255.0;
    let b = rgb[2] as f32 / 255.0;
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) / 2.0;
    if max == min {
        return (0, 0, (l * 100.0).round() as u8);
    }
    let d = max - min;
    let s = if l > 0.5 {
        d / (2.0 - max - min)
    } else {
        d / (max + min)
    };
    let h = if max == r {
        (g - b) / d + if g < b { 6.0 } else { 0.0 }
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    let h = (h * 60.0).round() as i32;
    (
        h.rem_euclid(360),
        (s * 100.0).round() as u8,
        (l * 100.0).round() as u8,
    )
}

/// 滚轮缩放：**一格 10%**（用户口径）。
pub(super) const ZOOM_STEP: u32 = 10;
/// 缩放下限 10%（用户口径："最低只能到10%"）。
pub(super) const ZOOM_MIN: u32 = 10;
/// 缩放上限 800%。
///
/// 用户没要求上限，但**必须有**：窗口尺寸 = 图片 × 百分数，而窗口的像素缓冲是按尺寸
/// 实打实分配的——没有上限时，一张 800×600 的截图滚几十格就能要到几 GB。8 倍已经足够
/// 看清截图里的任何细节，代价却是可控的。
pub(super) const ZOOM_MAX: u32 = 800;
/// 一个滚轮刻度（`WHEEL_DELTA`；`PointerKind::Wheel` 带的是**原始 delta**，±120 一档）。
pub(super) const WHEEL_DELTA: i32 = 120;

/// 百分比角标的字号（逻辑 dp，与 `region.rs` 的尺寸角标同款）。
pub(super) const LABEL_FONT: f32 = 13.0;
/// 角标底色（深色半透明，压在任何图片内容上都读得出来）。
pub(super) const LABEL_BG: (u8, u8, u8) = (18, 22, 26);
/// 角标底色透明度（留一点图片透出来，免得像贴了块膏药）。
pub(super) const LABEL_ALPHA: u8 = 208;
/// 角标文字色。
pub(super) const LABEL_FG: (u8, u8, u8) = (240, 243, 246);

/// 缩放一步：`notches` 格（正=放大），每格 [`ZOOM_STEP`]%，钳在
/// [`ZOOM_MIN`]-[`ZOOM_MAX`]。纯函数，边界由单测钉住。
pub(super) fn zoom_step(pct: u32, notches: i32) -> u32 {
    let next = pct as i32 + notches.saturating_mul(ZOOM_STEP as i32);
    next.clamp(ZOOM_MIN as i32, ZOOM_MAX as i32) as u32
}

/// 某缩放百分比下的**图片**物理尺寸（至少 1×1——0 会让窗口尺寸退化成只剩描边）。
pub(super) fn zoomed_size(img_w: u32, img_h: u32, pct: u32) -> (i32, i32) {
    let k = pct as f32 / 100.0;
    (
        ((img_w as f32 * k).round() as i32).max(1),
        ((img_h as f32 * k).round() as i32).max(1),
    )
}

/// 在 `avail` 矩形内取**保持 `src` 宽高比**的最大矩形（纯函数）。
///
/// 贴图绘制用：windui 的 `draw_image(Fit::Fill)` 是**按目标矩形非等比拉伸**（见
/// `skia.rs` 的 `Fit::Fill => (pw/iw, ph/ih)`）——目标矩形一旦和原图差一丁点比例，图就被
/// 拉变形。窗口虽然按原图比例开窗，但 DPI 取整 / `WM_SIZE` 时序下 `paint` 拿到的 `bounds`
/// 会和目标尺寸差 1px，直接拿它减描边当目标矩形就会把这点误差放大成肉眼可见的"缩小到 10%
/// 变成横向长条"。所以这里**显式**按原图比例在可用区里取最大矩形并居中，彻底和任何取整
/// 误差解耦：无论 `bounds` 偏多少，画出来的图永远是原比例（最多 1px 留白，绝不拉伸）。
pub(super) fn fit_aspect(src_w: i32, src_h: i32, avail_w: i32, avail_h: i32) -> (i32, i32) {
    let (avail_w, avail_h) = (avail_w.max(1), avail_h.max(1));
    if src_w <= 0 || src_h <= 0 {
        return (avail_w, avail_h);
    }
    let r = src_w as f32 / src_h as f32;
    let mut w = avail_w;
    let mut h = (w as f32 / r).round() as i32;
    if h > avail_h {
        h = avail_h;
        w = (h as f32 * r).round() as i32;
    }
    (w.max(1), h.max(1))
}

/// 缩放锚点：`origin` 是图片在屏幕上的左上角（物理像素），`old_len`/`new_len` 是缩放前后
/// 的图片边长，`cursor` 是光标那一维的屏幕坐标。返回**新的左上角**，使得光标底下那个
/// 图片像素保持不动（`(cursor - origin) / len` 不变）。
///
/// 用 `f32` 算再取整：每格 10% 的比值不是整数（`110/100`），整数运算会把误差一点点攒成
/// 可见的漂移。
pub(super) fn zoom_anchor(origin: i32, old_len: i32, new_len: i32, cursor: i32) -> i32 {
    let ratio = new_len as f32 / old_len.max(1) as f32;
    let offset = (cursor - origin) as f32 * ratio;
    (cursor as f32 - offset).round() as i32
}

/// 图片矩形 → 窗口矩形（四周各放大 [`FRAME`]）。纯函数，便于单测钉住"预留了几像素"。
///
/// 图片位置/尺寸**不变**（截图原位 1:1 是硬口径），只把窗口往外撑——多出来的那两圈就是描边。
/// 贴屏幕边缘时窗口会往外溢出几个像素，无害（用户要的是"图的位置一样"）。
pub(super) fn frame_inflate(image: (i32, i32, i32, i32)) -> (i32, i32, i32, i32) {
    let (x, y, w, h) = image;
    (x - FRAME, y - FRAME, w + 2 * FRAME, h + 2 * FRAME)
}

pub(super) fn color(c: (u8, u8, u8), a: u8) -> Color {
    Color::rgba(c.0, c.1, c.2, a)
}

/// 在 `bounds` 内缩 `inset` 像素处画一圈 **1px** 边框（四条边各一个填充矩形）。
///
/// 为什么用"四条边"而不是 `stroke_rect`：Canvas 的描边会以路径为中心线压住内外各半像素，
/// 相邻两圈就会互相啃掉一半。这里四边都是整数像素填充，两圈 1px 恰好相邻、互不覆盖——
/// 这正是"两层描边"能对上像素的前提。
//
// ★ 参数是**逻辑单位**，调用方把物理像素除以 dpi 再传进来（`FRAME as f32 / dpi`）：
// 窗口按物理像素撑开、Canvas 却按逻辑坐标画，混用会让两圈描边在非 100% 缩放下各变成
// 1.5 物理像素，还会啃掉图片 1px 边缘。
pub(super) fn stroke_ring(
    canvas: &mut dyn Canvas,
    bounds: Rect,
    inset: f32,
    thickness: f32,
    c: (u8, u8, u8),
) {
    let x = bounds.x as f32 + inset;
    let y = bounds.y as f32 + inset;
    let w = (bounds.w as f32 - 2.0 * inset).max(thickness);
    let h = (bounds.h as f32 - 2.0 * inset).max(thickness);
    for r in [
        (x, y, w, thickness),
        (x, y + h - thickness, w, thickness),
        (x, y, thickness, h),
        (x + w - thickness, y, thickness, h),
    ] {
        canvas.fill_rect(r.0, r.1, r.2, r.3, &WPaint::fill(color(c, 255)));
    }
}

/// 位图四角是否**都**完全透明——"这是一张按窗口圆角裁过的贴图"的判据。
///
/// 只看角点四个像素：WGC 圆角 mask 把角点 coverage 定为 0（α=0），而任意区域 / 未圆角
/// 窗口的截图四角是不透明内容。贴图窗据此决定要不要让 DWM 把窗口切成圆角——方形内容
/// 一旦被切角就是新缺陷，所以判据必须保守（四个角全透明才算）。
pub(super) fn corners_transparent(bmp: &RgbaBitmap) -> bool {
    let (w, h) = (bmp.w, bmp.h);
    if w < 4 || h < 4 {
        return false;
    }
    let a = |x: u32, y: u32| bmp.rgba[((y * w + x) * 4 + 3) as usize];
    a(0, 0) == 0 && a(w - 1, 0) == 0 && a(0, h - 1) == 0 && a(w - 1, h - 1) == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bmp_with_corner_alpha(a: u8) -> RgbaBitmap {
        RgbaBitmap::new(8, 8, [255u8, 0, 0, a].repeat(64)).expect("bitmap")
    }

    /// 四角全透明才让 DWM 切圆角：方形截图（任意区域 / 未圆角窗口）必须保持方角。
    #[test]
    fn corners_transparent_requires_all_four_corners_zero() {
        assert!(
            !corners_transparent(&bmp_with_corner_alpha(255)),
            "不透明角 → 方角"
        );
        assert!(
            corners_transparent(&bmp_with_corner_alpha(0)),
            "四角全透明 → 圆角"
        );
        let mut b = bmp_with_corner_alpha(255);
        b.rgba[3] = 0; // 只把左上角刷透明
        assert!(!corners_transparent(&b), "只有一角透明不算圆角图");
    }
}
