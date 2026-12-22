//! DrawList → windui Canvas 翻译器。
//!
//! 把 DrawList 绘制指令翻译为 windui Canvas 调用。

use std::cell::RefCell;
use std::rc::Rc;

use windui::geometry::Rect;
use windui::render::image::{Fit, Image as WImage};
use windui::render::{BlendMode as WBlend, Canvas, Gradient, Paint as WPaint};
use windui::spec::Align;
use windui::text::TextStyle;

use crate::core::color::Argb;
use crate::core::draw::{Blend, DrawCmd, DrawList, GradStop, Paint, Shape};
use crate::core::image::RgbaBitmap;

/// 小于该角度（单位：圈）的贴图旋转按 0 处理：避免微抖动走双线性旋转路径。
/// 0.0005 圈约 0.18°。曾试 0.012 圈（约 0.69°）把 idle 的 ±0.009~0.011 圈
/// 小倾角也吸附，active CPU 约 43.65→41.78%，但 idle 只从 38.43→37.50%，
/// 离 V1 目标仍远且未做过视觉回归，故保留保守值。
const IMAGE_ROTATION_EPS: f32 = 5.0e-4;

/// `DrawCmd::Image` 的位图资源缓存。
///
/// # 为什么必须有
///
/// `WImage::from_rgba` 不是零成本的：内部是 `rgba.to_vec()`（整屏拷贝）+ **逐像素
/// `premultiply()`**（1080p = 830 万次循环）+ 新建 `Pixmap`。而 `DrawCmd::Image` 每帧
/// 都会被翻译一次——叠层底图铺进 DrawList 之后（截图冻结帧 / 屏幕注释底图），这条路径
/// 会变成"每帧重建一张整屏位图"，1080p 实测 30–100 ms/帧，直接把笔迹拖垮。
///
/// 键是 `(数据指针, 长度, w, h)`；条目**同时持有 `Rc<RgbaBitmap>`**，防止指针被复用后
/// 误命中（位图一直被引用着，它的缓冲区就不会被释放、地址也就不会被别的分配复用）。
/// 命中即 `clone()`，而 `WImage` 内部是 `Rc<Pixmap>`，克隆只是引用计数 +1。
///
/// 条目淘汰：不再按固定容量（`cached_image` 每次进入时把"缓存外已无人持有"的死条目
/// 全部清除 —— 没人持有的位图再也不可能被画出来，留在缓存里就是泄漏，实测
/// 每轮标注泄漏 16 MB）。同时用到的位图份数有限：拖尾悬浮标 + 叠层底图 + 贴图窗。
/// 取（必要时构建）`bitmap` 对应的 windui 图像。

#[derive(PartialEq, Eq, Clone, Copy)]
struct ImgKey {
    ptr: usize,
    len: usize,
    w: u32,
    h: u32,
}

/// 缓存项：键 +（位图，windui 图像）。
///
/// 位图那份 `Rc` 必须**和键同寿**：它一直被引用着，缓冲区就不会被释放，`ptr` 也就不会
/// 被别的分配复用——这正是"用地址当键"能成立的前提（见上面的误命中说明）。
type ImgEntry = (ImgKey, (Rc<RgbaBitmap>, WImage));

/// 缓存条目上限。够覆盖"一帧内重画的几层图"，又封死"贴图环每张都躺在缓存里"
/// 的无界积累（1080p 一条 ≈ 8.3MB）。见 `cached_image` 内的注释。
const IMG_CACHE_CAP: usize = 4;

/// 缓存**字节**上限（条数上限的补充）。
///
/// 只按条数封顶有个洞：条数上限是为 1080p 量级的图定的（4 × 8.3MB ≈ 33MB），
/// 来一张 4K 截图（3840×2160×4 ≈ 33MB）单条就把预算打穿，四张 4K 就是 132MB。
/// 字节上限参照同类剪贴板工具的 LRU 上限取 32MiB——与"4 条 1080p"
/// 的既有预算一致，大图场景下自动降为 3 条甚至 1 条。**单条超限时允许独占缓存**
/// （总得画得出来），见 `cached_image` 的淘汰循环。
///
/// ★ 上限的口径是**真实占内存**，不是一个 `RgbaBitmap` 的字节数：每条同时握着
/// `RgbaBitmap` 与 `WImage::from_rgba` 内部那份 Pixmap（整图拷贝 + 预乘，见文件头），
/// 即同一张图两份像素。旧实现只数一份 → 名义 32MiB 实际占 ~64MiB，桌宠常驻时
/// 私有内存里那笔说不清的差额有它一份。淘汰循环统一走 [`img_entry_bytes`]。
///
/// ★ 从 32 MiB 收到 **8 MiB**（2026-12-11，桌宠内存优化实测）：这条上限同样
///   形同虚设——`IMG_CACHE` 与 `SCALE_CACHE` 共享同一批"一次性图"（表情精灵），
///   实测 60 秒内两张缓存合计从 2.20 MB 涨到 8.80 MB。8 MiB 仍够放
///   "4 条 1080p 的一半"，而桌宠这类小图场景本来就用不满 32 MiB。
const IMG_CACHE_BYTES_CAP: usize = 8 * 1024 * 1024;

/// 一个缓存条目**独占**的像素份数。
///
/// ★ 现在是 **1**（2026-12-11，桌宠内存优化实测）。此前记 2 份，理由是
///   "每条同时握着 `RgbaBitmap` 与 `WImage::from_rgba` 内部那份 Pixmap"——
///   但那份 `RgbaBitmap` 是**调用方持有的同一个位图**（`Rc` 克隆，共享像素），
///   不是缓存拷出来的；真正独占的只有 `WImage` 内部那份（`from_rgba` 整图拷贝）。
///   记账按 2 份算 → 同样的预算只装得下实际一半的内容 → 淘汰过早、常驻更少，
///   而实测数字又比真实占用意外地大（"没打满上限却差很远"的老毛病）。
///
///   配套改动：预滤波缓存**不再留结果位图**（它只用于算字节数，渲染走 `WImage`）
///   → 那条"独占的第二份"被真正去掉，而不只是记账上抹掉。
const WIMAGE_COPIES: usize = 1;

/// `IMG_CACHE` 一条的真实内存：源位图 + WImage 内部的 Pixmap 副本。
fn img_entry_bytes(len: usize) -> usize {
    len * WIMAGE_COPIES
}

thread_local! {
    static IMG_CACHE: RefCell<Vec<ImgEntry>> =
        const { RefCell::new(Vec::new()) };
}

/// 取（必要时构建）`bitmap` 对应的 windui 图像。
fn cached_image(bitmap: &Rc<RgbaBitmap>) -> Option<WImage> {
    let key = ImgKey {
        ptr: bitmap.rgba.as_ptr() as usize,
        len: bitmap.rgba.len(),
        w: bitmap.w,
        h: bitmap.h,
    };
    IMG_CACHE.with(|c| {
        let mut cache = c.borrow_mut();
        if let Some(pos) = cache.iter().position(|(k, _)| *k == key) {
            // ★ LRU 而非 FIFO（指认并修复）：命中项必须
            // 挪到队尾再返回。否则生死由"插入先后"决定——贴图历史环（cap 10）只给
            // 4 张缓存，在用的那张若插入得早，会稳定地被 `remove(0)` 逐出、每帧
            // 白付一次 `WImage::from_rgba`（1080p ≈ 8.3MB 上传）。
            let entry = cache.remove(pos);
            let img = entry.1 .1.clone();
            cache.push(entry);
            return Some(img);
        }
        let img = WImage::from_rgba(bitmap.w, bitmap.h, &bitmap.rgba).ok()?;
        // ★ 只留"还有别人在用"的条目（强引用 > 1 = 缓存之外还有持有者）。没人持有的
        // 位图再也不可能被画出来（画它就必须持有 Rc），留在缓存里纯属泄漏 ——
        // 实测：每轮标注的现抓底图 8.1MB + WImage 8.1MB = 每轮净涨 16MB，
        // 用户三次开关 20→70MB 就是它。
        cache.retain(|(_, (rc, _))| std::rc::Rc::strong_count(rc) > 1);
        // ★ 容量上限：贴图历史环（cap 10）会长期持有每张位图的 `Rc`，
        // 于是上面那条 retain 永远筛不掉它们 —— 环里每张 1080p 贴图在缓存里还躺着
        // 一份 8.3MB 的 `WImage`，十张就是 83MB，且没有任何事件边沿会去清它。
        // 缓存的价值只在"同一张位图连续几帧不重解码"，留最近几条足矣；满了就丢
        // 最久未用的（`remove(0)` 丢队首——命中项已被提升到队尾，见上面的 LRU 分支）。
        // 双判据：条数 **或** 字节（[`IMG_CACHE_BYTES_CAP`]）任一触顶就丢，
        // 防 4K 级大图按条数预算被单条打穿。单条本身就超字节上限时，允许它独占
        // 缓存（图必须画得出来），循环被 `!cache.is_empty()` 兜住不会死转。
        let new_bytes = img_entry_bytes(key.len);
        while !cache.is_empty()
            && (cache.len() + 1 > IMG_CACHE_CAP
                || cache
                    .iter()
                    .map(|(k, _)| img_entry_bytes(k.len))
                    .sum::<usize>()
                    + new_bytes
                    > IMG_CACHE_BYTES_CAP)
        {
            cache.remove(0);
        }
        cache.push((key, (bitmap.clone(), img.clone())));
        Some(img)
    })
}

/// 清空位图缓存（单测用；也便于将来在"叠层退出"时主动释放）。
pub fn clear_image_cache() {
    IMG_CACHE.with(|c| c.borrow_mut().clear());
    SCALE_CACHE.with(|c| c.borrow_mut().clear());
}

/// 两张位图缓存的**当前实际占用**（字节）：`(IMG_CACHE, SCALE_CACHE)`。
///
/// 上限（[`IMG_CACHE_BYTES_CAP`] / [`SCALE_CACHE_BYTES_CAP`]）是天花板，不是实占：
/// 桌宠这类"图小、动画多"的场景里可能远未填满，截图放大那种才可能打满。
/// 要回答"这十几 MB 花在哪"，只能看实占，不能看上限。
///
/// 按真实份数算（同一张图在缓存里存两份像素，见 [`WIMAGE_COPIES`]），口径与
/// 淘汰循环里的 [`img_entry_bytes`] / [`scale_entry_bytes`] 一致——不然实测会比
/// 淘汰判据小一截，看起来"没打满上限却差很远"，容易误判成有泄漏。
pub fn cache_bytes() -> (usize, usize) {
    let img = IMG_CACHE.with(|c| {
        c.borrow()
            .iter()
            .map(|(k, _)| img_entry_bytes(k.len))
            .sum::<usize>()
    });
    let scale = SCALE_CACHE.with(|c| {
        c.borrow()
            .iter()
            .map(|(_, (_, (w, h), _))| scale_entry_bytes((*w as usize) * (*h as usize) * 4))
            .sum::<usize>()
    });
    (img, scale)
}

/// 预滤波阈值：源图与目标尺寸相差超过这个比例才重采样。
///
/// 贴着 1:1 的情况交给最近邻：逐像素重采样是"每次换尺寸付一次"，为 2% 的差异白烧
/// 一遍不划算；而 2–8× 的缩放才是"糊"的来源（放大是 1px/2px 交替的阶梯，缩小是
/// 描边被打散成噪点）。
const PRESCALE_MIN_RATIO: f32 = 0.02;

/// 预滤波缓存的键：源位图 + **目标设备像素**尺寸。
type ScaleKey = (ImgKey, u32, u32);

/// 预滤波缓存项：源位图（把地址钉住，见 [`ImgEntry`]）+ 结果尺寸 + windui 图像。
///
/// ★ **不再留结果位图**（2026-12-11）：那份 `Rc<RgbaBitmap>` 只被用来算字节数，
///   没有任何渲染路径读它的像素（渲染用的是 `WImage`）——留着就是一份白占的
///   独占拷贝（400×400 的身体 = 640KB 一条）。尺寸用两个 `u32` 记，够算账。
type ScaleEntry = (ScaleKey, (Rc<RgbaBitmap>, (u32, u32), WImage));

/// 预滤波缓存条数上限：够放"一屏桌宠的全部部件"（身体 / 两只眼 / 两脚 / 两只手…），
/// 又不会把贴图环里每张图的不同显示尺寸都攒下来。
const SCALE_CACHE_CAP: usize = 24;
/// 预滤波字节上限（源 + 结果 + WImage 副本都算，见 [`scale_entry_bytes`]）。
///
/// ★ 从 16 MiB 收到 **4 MiB**（2026-12-11，桌宠内存优化实测）：
///   原上限形同虚设——缓存会**随运行时间爬升**。实测桌宠场景 60 秒里
///   位图缓存从 2.20 MB 涨到 8.80 MB（私有提交同步从 26.0 涨到 32.5 MB），
///   涨的全是**一次性图**：16 个表情精灵各留一条"缩放结果 + WImage 副本"
///   （128×128 源 → 显示约 122px，合计 ≈ 2.9 MB），而表情两秒后就再也不画了。
///   这些条目与"每帧都要重画"的常驻件（身体 1.63 MB / 眼 / 手 / 脚 ≈ 2.9 MB）
///   抢同一个预算，于是常驻件被挤掉 → 每帧重算缩放（CPU 代价）。
///
///   4 MiB 的口径：够放下**全部常驻件**（约 2.9 MB）+ 余量，一次性图则由 LRU
///   自然淘汰（表情播完就不再占位）。要再省就得动"缩放结果与 WImage 各存一份"
///   （补丁 103），那才是根子上的省法。
const SCALE_CACHE_BYTES_CAP: usize = 4 * 1024 * 1024;

/// `SCALE_CACHE` 一条**独占**的内存：结果位图的 `WImage` 一份。
///
/// 源位图是**共享**的（调用方持有的同一个 `Rc`），不算进缓存独占；结果位图本身
/// 也不再留在缓存里（见 [`ScaleEntry`]），所以一条就是一份像素。
fn scale_entry_bytes(out_len: usize) -> usize {
    out_len * WIMAGE_COPIES
}

thread_local! {
    static SCALE_CACHE: RefCell<Vec<ScaleEntry>> =
        const { RefCell::new(Vec::new()) };
}

/// 是否需要先做一次高质量重采样（见 [`scaled_image`]）。
fn needs_prescale(bitmap: &RgbaBitmap, w: i32, h: i32) -> bool {
    let rw = bitmap.w as f32 / w.max(1) as f32;
    let rh = bitmap.h as f32 / h.max(1) as f32;
    // ★ 放大且是**整数倍**（1/2、1/3…）→ 不要预滤波：最近邻就是像素级精确，
    // 再过一遍 Lanczos 只会把 1px 描边糊成灰边并带上光晕——像素画最忌讳这个
    // （见 `DrawList::pixel_image` 的口径）。直播 / 浏览器源的默认帧恰好就是
    // 「包围盒 ×2」，长期命中这条，用户实测"浏览器源不够清晰"（2026-12-13）。
    //
    // 缩小（比对 > 1）与"非整数倍放大"仍然走 Lanczos：缩小只采 2×2 纹素会把描边
    // 打散成噪点，非整数倍放大用最近邻会出现 1px/2px 交替的阶梯。
    if is_integer_upscale(rw) && is_integer_upscale(rh) {
        return false;
    }
    (rw - 1.0).abs() > PRESCALE_MIN_RATIO || (rh - 1.0).abs() > PRESCALE_MIN_RATIO
}

/// `ratio` = 源宽 / 目标宽。放大时 ratio < 1；整数倍放大 ⇔ `1/ratio` 是整数。
fn is_integer_upscale(ratio: f32) -> bool {
    if !(ratio > 0.0 && ratio < 1.0) {
        return false;
    }
    let n = 1.0 / ratio;
    (n - n.round()).abs() < 0.01 && n.round() >= 2.0
}

/// 把 `bitmap` 按**设备像素** `dw × dh` 做一次带抗锯齿的重采样，返回可直接 1:1 贴出的图像。
///
/// 为什么不在 `cached_image` 里顺带做：那是"位图 → windui 图像"的转换缓存（4 条），
/// 而这里要存"同一张源图的多种显示尺寸"，预算与淘汰节奏都不一样。
///
/// 条目里同时留一份**源位图**的 `Rc`：`ptr` 当键成立的前提是缓冲区不被释放后复用
/// （桌宠每帧新烘的武器/钩锁位图尺寸不变，地址极易复用，命中就会出现"动画定格"）。
fn scaled_image(bitmap: &Rc<RgbaBitmap>, dw: u32, dh: u32) -> Option<WImage> {
    let src = ImgKey {
        ptr: bitmap.rgba.as_ptr() as usize,
        len: bitmap.rgba.len(),
        w: bitmap.w,
        h: bitmap.h,
    };
    let key: ScaleKey = (src, dw, dh);
    SCALE_CACHE.with(|c| {
        let mut cache = c.borrow_mut();
        if let Some(pos) = cache.iter().position(|(k, _)| *k == key) {
            let entry = cache.remove(pos);
            let img = entry.1 .2.clone();
            cache.push(entry);
            return Some(img);
        }
        let out = crate::core::image::resample(bitmap, dw, dh)?;
        let img = WImage::from_rgba(out.w, out.h, &out.rgba).ok()?;
        // 只留"源位图还有别人在用"的条目：没人持有的源图不可能再被画到（画它必须
        // 持有 `Rc`），留着就是泄漏——与 `cached_image` 同一条护栏。
        cache.retain(|(_, (src_rc, _, _))| Rc::strong_count(src_rc) > 1);
        let bytes = scale_entry_bytes(out.rgba.len());
        while !cache.is_empty()
            && (cache.len() + 1 > SCALE_CACHE_CAP
                || cache
                    .iter()
                    .map(|(_, (_, (w, h), _))| scale_entry_bytes((*w as usize) * (*h as usize) * 4))
                    .sum::<usize>()
                    + bytes
                    > SCALE_CACHE_BYTES_CAP)
        {
            cache.remove(0);
        }
        // 结果位图**不留**（它只用于算字节数，渲染走 WImage）——只记尺寸。
        cache.push((key, (bitmap.clone(), (out.w, out.h), img.clone())));
        Some(img)
    })
}

/// 世界坐标（虚拟桌面物理像素）→ 窗口本地逻辑像素的映射。
///
/// 三个量总是一起传递（缩放 + 平移），打成一包既少一层参数，也避免"传对了 scale 忘了 dx"。
#[derive(Clone, Copy)]
struct View {
    dx: f32,
    dy: f32,
    scale: f32,
    /// 画布自身的设备缩放（浏览器源 `make_canvas(.., frame_scale)`）。
    ///
    /// 图片预缩放的缓存键与 `needs_prescale` 必须以**设备目标像素**为准；
    /// 只按 `scale`（世界→逻辑）算会得到逻辑尺寸的 WImage，随后 Canvas 再乘一次
    /// 设备倍率，`draw_image_with` 里的 `sx == 1` 快速路径永远不命中。
    /// 只有浏览器源的 1:1 帧需要它；其它调用方传 1.0 保持原语义。
    image_scale: f32,
    /// 平滑图像（`nearest == false`）的预缩放倍率。
    ///
    /// 浏览器源空闲时允许像素画继续用逻辑尺寸以省缓存，但大底图仍是平滑图；
    /// 让它单独按设备尺寸预缩放，空闲帧才能命中 1:1 fast blit，而不会为了
    /// 大量像素画把整份缩放缓存顶到 12MiB。
    smooth_image_scale: f32,
}

impl View {
    fn x(&self, wx: f32) -> f32 {
        wx * self.scale + self.dx
    }

    fn y(&self, wy: f32) -> f32 {
        wy * self.scale + self.dy
    }

    /// 长度/半径/线宽的换算（只有缩放，没有平移）。
    fn len(&self, w: f32) -> f32 {
        w * self.scale
    }
}

/// `windui::geometry::Rect::scaled` 的同口径取整；快速 blit 要求图像源尺寸与
/// `pdst` 逐像素相等，若这里用 `f32::round`，边缘负坐标会差 1 像素而再次退到慢路径。
fn image_round_half_up(v: f32) -> i32 {
    let r = v.round();
    if r - v == -0.5 {
        (r + 1.0) as i32
    } else {
        r as i32
    }
}

/// 一条绘制指令携带的透明度与混合属性。
///
/// 打包成一个结构体而不是继续加形参：`fill_shape` / `stroke_shape` 的入参已经贴着
/// clippy 的 7 个上限，再加就没法编译了；而这两项语义上也是"一起来的"——
/// 描述"这条指令怎么落到画布上"，跟 `View`（落到哪里）正好对应。
#[derive(Clone, Copy)]
struct CmdStyle {
    alpha: f32,
    blend: Blend,
}

/// Argb 转 windui Color。
fn to_color(c: Argb) -> windui::geometry::Color {
    windui::geometry::Color::rgba(c.r(), c.g(), c.b(), c.a())
}

/// 带额外 alpha 的 Argb 转 Color（`DrawList` 的淡出走这个乘子）。
fn to_color_alpha(c: Argb, alpha: Option<f32>) -> windui::geometry::Color {
    match alpha {
        Some(a) => windui::geometry::Color::rgba(
            c.r(),
            c.g(),
            c.b(),
            (c.a() as f32 * a.clamp(0.0, 1.0)) as u8,
        ),
        None => to_color(c),
    }
}

/// 图元在世界坐标下的绘制矩形 `(x, y, w, h)`。
///
/// 渐变必须按**图元自己的矩形**归一化：windui 的 `Gradient` 用的是相对绘制矩形的
/// 归一化坐标（0..1，见其 `Gradient` 文档），而 `DrawList` 的 `Paint::Linear/Radial`
/// 带的是绝对世界坐标。缺了这一步，渐变不但映射不到正确位置，还会因为下面是
/// 「非 Solid 一律回退白色」而整块画成白的。
fn shape_bounds(shape: &Shape, draw: &DrawList) -> (f32, f32, f32, f32) {
    match shape {
        Shape::Rect { rect, .. } => (rect.x, rect.y, rect.w, rect.h),
        Shape::Circle { center, radius } => (
            center.x - radius,
            center.y - radius,
            radius * 2.0,
            radius * 2.0,
        ),
        Shape::Ellipse {
            center,
            radius_x,
            radius_y,
        } => (
            center.x - radius_x,
            center.y - radius_y,
            radius_x * 2.0,
            radius_y * 2.0,
        ),
        Shape::Line { a, b } => (
            a.x.min(b.x),
            a.y.min(b.y),
            (a.x - b.x).abs(),
            (a.y - b.y).abs(),
        ),
        Shape::Polyline { points, .. } => {
            let pts = draw.range(*points);
            let Some(first) = pts.first() else {
                return (0.0, 0.0, 0.0, 0.0);
            };
            let (mut x0, mut y0) = (first.x, first.y);
            let (mut x1, mut y1) = (x0, y0);
            for p in pts {
                x0 = x0.min(p.x);
                y0 = y0.min(p.y);
                x1 = x1.max(p.x);
                y1 = y1.max(p.y);
            }
            (x0, y0, x1 - x0, y1 - y0)
        }
    }
}

/// 渐变颜色标 → windui 的颜色标（`alpha` 是整条指令的透明度乘子）。
fn gradient_stops(stops: &[GradStop], alpha: f32) -> Vec<(f32, windui::geometry::Color)> {
    stops
        .iter()
        .map(|s| (s.offset, to_color_alpha(s.color, Some(alpha))))
        .collect()
}

/// `Blend` → windui `BlendMode`。
///
/// ★ 这个映射必须存在：`pixie_dust` 的三层辉光全靠 `Blend::Plus` 叠出高光。
/// 忽略它等于把三层都按 `SourceOver` 平铺，粒子就从"闪光"退化成"实心色块"。
fn to_blend(b: Blend) -> WBlend {
    match b {
        Blend::SourceOver => WBlend::SourceOver,
        Blend::Plus => WBlend::Plus,
        Blend::Clear => WBlend::Clear,
    }
}

/// `Paint` 转 windui `Paint`，渐变按 `bounds`（世界坐标）归一化映射。
///
/// ★ 这里曾经把非 `Solid` 的 paint 一律回退成**不透明白色**，于是「辉光圆影」
/// （trail 内置 glow 效果用 `Paint::Radial` 做中心亮、边缘透明的辉光）在屏上画成一整块白圆，
/// 落在浅色/白色背景上完全看不见。windui 的 `render::Paint` 本就带
/// `gradient: Option<Gradient>`，只是这个翻译层没接上。
///
/// `alpha` 是 [`DrawCmd`] 携带的整条指令透明度，**乘**在颜色自身的 alpha 上。
/// 约定：便捷构造器（如 [`DrawList::fill_circle`]）一律传 `1.0`，alpha 由颜色自带；
/// 手工拼指令的特效才用 `alpha` 表达"这一层是核心的百分之几"
/// （如 `pixie_dust` 外层辉光传 `0.12`）。两处都写就会平方，务必只写一处。
fn to_wpaint(p: &Paint, bounds: (f32, f32, f32, f32), v: View, alpha: f32) -> WPaint {
    let (bx, by, bw, bh) = bounds;
    let sx = v.len(bw).max(1e-6);
    let sy = v.len(bh).max(1e-6);
    let nx = |x: f32| (v.x(x) - v.x(bx)) / sx;
    let ny = |y: f32| (v.y(y) - v.y(by)) / sy;

    match p {
        Paint::Solid(c, _) => WPaint::fill(to_color_alpha(*c, Some(alpha))),
        Paint::Linear { from, to, stops } => WPaint::gradient(Gradient::linear(
            (nx(from.x), ny(from.y)),
            (nx(to.x), ny(to.y)),
            gradient_stops(stops, alpha),
        )),
        Paint::Radial {
            center,
            radius,
            stops,
        } => WPaint::gradient(Gradient::radial(
            (nx(center.x), ny(center.y)),
            // 归一化半径 = 绝对半径 / **短边全长**，要与 windui 的
            // `sk_shader` 对齐：那里算的是 `radius * w.min(h)`，即 1.0 = 整个短边。
            //
            // ⚠️ windui 自己的 `Gradient::radial` 文档括注写的是「1.0≈半个短边」，
            // 与它自己的实现差一倍，别照那句写——照它写会让渐变只铺到图元半径的一半，
            // 圆形辉光的边缘停在半程色上，看起来就是一圈硬边。
            // 故这里用图元包围盒短边（圆 = 2r）作分母：圆半径 r → 0.5 → 着色半径正好 r。
            v.len(*radius) / sx.min(sy),
            gradient_stops(stops, alpha),
        )),
    }
}

/// 描边用的 paint：windui 的渐变只对 fill 类图元生效，stroke 退化为首个色标。
fn to_wpaint_solid(p: &Paint, alpha: f32) -> WPaint {
    match p {
        Paint::Solid(c, _) => WPaint::fill(to_color_alpha(*c, Some(alpha))),
        Paint::Linear { stops, .. } | Paint::Radial { stops, .. } => WPaint::fill(to_color_alpha(
            stops.first().map(|s| s.color).unwrap_or(Argb(0)),
            Some(alpha),
        )),
    }
}

/// 填充形状。
fn fill_shape(
    shape: &Shape,
    draw: &DrawList,
    canvas: &mut dyn Canvas,
    paint: &Paint,
    style: CmdStyle,
    v: View,
) {
    let wp = to_wpaint(paint, shape_bounds(shape, draw), v, style.alpha)
        .with_blend(to_blend(style.blend));
    match shape {
        Shape::Rect { rect, radius } => {
            let (x, y) = (v.x(rect.x), v.y(rect.y));
            let (w, h) = (v.len(rect.w), v.len(rect.h));
            if *radius > 0.0 {
                canvas.fill_round_rect(x, y, w, h, v.len(*radius), &wp);
            } else {
                canvas.fill_rect(x, y, w, h, &wp);
            }
        }
        Shape::Circle { center, radius } => {
            canvas.fill_circle(v.x(center.x), v.y(center.y), v.len(*radius), &wp);
        }
        Shape::Ellipse {
            center,
            radius_x,
            radius_y,
        } => {
            // `Canvas::fill_ellipse` 收的是**圆心 + 两个半径**。这里曾写成
            // `fill_ellipse(cx - rx, cy - ry, rx * 2.0, ry * 2.0)`——把圆心当成左上角、
            // 半径乘二，画出来是一个偏到图元左上、尺寸翻倍的椭圆。当前没有 Fill 类指令
            // 用 `Shape::Ellipse`（`DrawList` 只提供 `stroke_ellipse`），所以一直是潜伏的；
            // 但只要有第二个消费方，它就会立刻显形。
            canvas.fill_ellipse(
                v.x(center.x),
                v.y(center.y),
                v.len(*radius_x),
                v.len(*radius_y),
                &wp,
            );
        }
        Shape::Line { a, b } => {
            canvas.draw_line(v.x(a.x), v.y(a.y), v.x(b.x), v.y(b.y), 1.0, &wp);
        }
        Shape::Polyline { points, closed } => {
            let pts = draw.range(*points);
            if pts.is_empty() {
                return;
            }
            let windui_pts: Vec<(f32, f32)> = pts.iter().map(|p| (v.x(p.x), v.y(p.y))).collect();
            if *closed {
                canvas.fill_polygon(&[&windui_pts[..]], &wp);
            } else {
                canvas.draw_polyline(&windui_pts, 1.0, &wp);
            }
        }
    }
}

/// 描边圆环带填充时内径的最小有效值：低于它就视为实心圆。
const CIRCLE_ANNULUS_MIN_INNER: f32 = 0.5;

/// 环带多边形的自适应细分数：弦矢（圆弧与弦的最大距离）≤ `tol` 像素。
///
/// 弦矢公式：`sag = r * (1 - cos(π/n))`，反解 `n = π / acos(1 - tol/r)`。
/// 下限 24（小半径也不至于太粗糙），上限 512（成本封顶）。
fn circle_segments(r: f32) -> u32 {
    let tol = 0.2_f32.min(r.max(1e-3));
    let cos_half = (1.0 - tol / r).clamp(-1.0, 1.0);
    let n = (std::f32::consts::PI / cos_half.acos().max(1e-6)).ceil() as u32;
    n.clamp(24, 512)
}

/// 构造圆环（环带）的闭合多边形：外弧 `0→2π` 正向 + 内弧 `2π→0` 反向。
///
/// 首点与末点的角度都是 0，`fill_polygon` 自动闭合时接缝正好是一条径向边——
/// 数学上严格闭合，无端帽、无接头、无缺角。
fn circle_annulus_polygon(cx: f32, cy: f32, r_outer: f32, r_inner: f32) -> Vec<(f32, f32)> {
    ellipse_annulus_polygon(cx, cy, r_outer, r_outer, r_inner, r_inner)
}

/// 椭圆环带多边形。圆是它的特例（[`circle_annulus_polygon`]）。
///
/// 椭圆描边曾经直接调 `fill_ellipse`——那是**填实**，不是描边，见 `stroke_shape` 的说明。
/// 与圆一样展开成真正的环带区域，才能既空心又跟随线宽。
///
/// 细分数取四个半径里最大的那个（`circle_segments` 的弦矢容差是按半径单调的，取最大即
/// 最保守）。对 `rx=100 / ry=60` 这种扁椭圆，最"钝"的位置在短轴端（局部曲率半径
/// `rx²/ry ≈ 167`），取 100 算出的段数下弦矢约 0.33px，仍在亚像素以内。
fn ellipse_annulus_polygon(
    cx: f32,
    cy: f32,
    rx_outer: f32,
    ry_outer: f32,
    rx_inner: f32,
    ry_inner: f32,
) -> Vec<(f32, f32)> {
    let r_max = rx_outer.max(ry_outer).max(rx_inner).max(ry_inner);
    let seg = circle_segments(r_max.max(1e-3));
    let mut pts = Vec::with_capacity(2 * (seg as usize) + 2);
    for i in 0..=seg {
        let a = std::f32::consts::TAU * (i as f32) / (seg as f32);
        pts.push((cx + rx_outer * a.cos(), cy + ry_outer * a.sin()));
    }
    for i in (0..=seg).rev() {
        let a = std::f32::consts::TAU * (i as f32) / (seg as f32);
        pts.push((cx + rx_inner * a.cos(), cy + ry_inner * a.sin()));
    }
    pts
}

/// 描边形状。
fn stroke_shape(
    shape: &Shape,
    draw: &DrawList,
    canvas: &mut dyn Canvas,
    paint: &Paint,
    style: CmdStyle,
    width: f32,
    v: View,
) {
    let wp = to_wpaint_solid(paint, style.alpha).with_blend(to_blend(style.blend));
    let w = v.len(width);

    match shape {
        Shape::Rect { rect, radius, .. } => {
            // ★ 描边矩形必须是**空心**的（回归修复）。
            //
            // 这里原是 `fill_round_rect(.., radius.max(width * 0.5), ..)`——把整个矩形填实，
            // 只是顺带把圆角半径撑到半个笔宽。后果是「矩形」工具拖出来一个实心色块、
            // 工具栏的方框图标变成一个实心方块，而面板里的线型/颜色还会照常生效，所以
            // 看起来像"设计如此"而不是 bug。`main/` 线（`ui/paint.rs::stroke_shape`）本来
            // 就是真描边，是 2.0 重写时退化掉的。
            //
            // 四角用一条闭环折线而不是四次 `draw_line`：`draw_line` 是平头端面，拐角外侧
            // 那块楔形谁也没盖到，会留一个约等于笔宽的豁口（`Canvas::draw_polyline` 的
            // 文档里写了同一件事）。
            let x = v.x(rect.x);
            let y = v.y(rect.y);
            let (w, h) = (v.len(rect.w), v.len(rect.h));
            let r = v.len(*radius);
            if r > 0.0 {
                canvas.stroke_round_rect(x, y, w, h, r, v.len(width), &wp);
            } else {
                // ★ 四角完整封闭（用户报告：粗笔下方框有一个角是缺的）。
                //
                // 旧实现用闭环折线描边，拐角外侧靠 Join 补楔形：粗笔时 Join 补不到的
                // 缝隙会露底，且半透明笔在拐角两段叠折还会加深出脏斑。改为**四条边
                // 各填一个矩形**，墨迹中心线仍压在矩形边界上（与描边语义一致）：
                // 上下两条通长（含四角），左右两条只接在上下之间（零重叠）→
                // 任何笔宽都严格封闭，半透明色也均匀。
                let hw = v.len(width) * 0.5;
                let (x2, y2) = (x + w, y + h);
                canvas.fill_rect(x - hw, y - hw, w + 2.0 * hw, 2.0 * hw, &wp); // 上边（含两角）
                canvas.fill_rect(x - hw, y2 - hw, w + 2.0 * hw, 2.0 * hw, &wp); // 下边（含两角）
                if h > 2.0 * hw {
                    // h ≤ 笔宽时上下两条已覆盖全部，中段无需再补（也避免负高）。
                    canvas.fill_rect(x - hw, y + hw, 2.0 * hw, h - 2.0 * hw, &wp);
                    canvas.fill_rect(x2 - hw, y + hw, 2.0 * hw, h - 2.0 * hw, &wp);
                }
            }
        }
        Shape::Circle { center, radius } => {
            // ★ 圆环几何修复（用户报告：直径放大后圆环有缺角）：
            // 旧实现用 32 段折线近似圆心轨迹再描边——段数固定不随半径自适应，放大后
            // 弦线内切于圆，肉眼可见棱角与接缝。现改为把描边圆展开成**真正的环带区域**：
            // 外弧正向 + 内弧反向拼成一条闭合多边形（简单多边形，无自交），用 fill_polygon
            // 填充。闭合由构造保证（首尾角度都是 0），不存在端帽/接头，棱角随自适应细分
            // 被压到亚像素以下。
            let r = v.len(*radius);
            let half_w = v.len(width) * 0.5;
            let r_outer = r + half_w;
            let r_inner = (r - half_w).max(0.0);
            if r_outer <= 0.0 {
                return;
            }
            if r_inner <= CIRCLE_ANNULUS_MIN_INNER {
                // 内径退化：直接填实心圆。
                canvas.fill_circle(v.x(center.x), v.y(center.y), r_outer, &wp);
            } else {
                let pts = circle_annulus_polygon(v.x(center.x), v.y(center.y), r_outer, r_inner);
                canvas.fill_polygon(&[&pts[..]], &wp);
            }
        }
        Shape::Ellipse {
            center,
            radius_x,
            radius_y,
        } => {
            // 同 Rect：这里原是 `fill_ellipse`，把椭圆填实了。改成与圆同构的**环带多边形**，
            // 于是空心、跟随线宽、且没有 32 段折线的棱角问题。
            let (cx, cy) = (v.x(center.x), v.y(center.y));
            let (rx, ry) = (v.len(*radius_x), v.len(*radius_y));
            let half_w = v.len(width) * 0.5;
            let (rx_outer, ry_outer) = (rx + half_w, ry + half_w);
            let (rx_inner, ry_inner) = ((rx - half_w).max(0.0), (ry - half_w).max(0.0));
            if rx_outer <= 0.0 || ry_outer <= 0.0 {
                return;
            }
            if rx_inner <= CIRCLE_ANNULUS_MIN_INNER || ry_inner <= CIRCLE_ANNULUS_MIN_INNER {
                // 内径退化（线宽大于半个短轴）：退成实心椭圆，而不是画出一个自交的怪形状。
                canvas.fill_ellipse(cx, cy, rx_outer, ry_outer, &wp);
            } else {
                let pts = ellipse_annulus_polygon(cx, cy, rx_outer, ry_outer, rx_inner, ry_inner);
                canvas.fill_polygon(&[&pts[..]], &wp);
            }
        }
        Shape::Line { a, b } => {
            canvas.draw_line(v.x(a.x), v.y(a.y), v.x(b.x), v.y(b.y), w, &wp);
        }
        Shape::Polyline { points, closed } => {
            let pts = draw.range(*points);
            if pts.is_empty() {
                return;
            }
            let mut windui_pts: Vec<(f32, f32)> =
                pts.iter().map(|p| (v.x(p.x), v.y(p.y))).collect();
            if *closed && windui_pts.len() >= 3 {
                // 闭合描边 = 首尾相接的折线，不是实心多边形。只补首点，不做填充。
                if let Some(first) = windui_pts.first().copied() {
                    windui_pts.push(first);
                }
            }
            canvas.draw_polyline(&windui_pts, w, &wp);
        }
    }
}

/// 翻译 DrawList 到 Canvas（带坐标偏移和缩放）。
///
/// `dx/dy` 是把**虚拟桌面物理坐标**搬到窗口本地坐标的平移量（= 负的虚拟屏原点 × scale）。
/// 副屏放在主屏左侧时虚拟屏原点 x 为负，没有这个平移，副屏上的特效会整体错位。
pub fn translate_offset(draw: &DrawList, canvas: &mut dyn Canvas, scale: f32, dx: f32, dy: f32) {
    translate_offset_with_image_scales(draw, canvas, scale, dx, dy, 1.0, 1.0);
}

/// 与 [`translate_offset`] 相同，但允许调用方声明画布自身的设备缩放。
///
/// 浏览器源把世界坐标保持 1:1，同时让 `DibTarget::make_canvas(.., frame_scale)` 做
/// 物理放大；图片若仍按 View 的逻辑尺寸预缩放，就永远做不到源/目标 1:1，
/// fast_blit 的 `sx == 1` 条件不成立，整条 CPU 图片路径都在做重采样。
pub fn translate_offset_with_image_scale(
    draw: &DrawList,
    canvas: &mut dyn Canvas,
    scale: f32,
    dx: f32,
    dy: f32,
    image_scale: f32,
) {
    translate_offset_with_image_scales(draw, canvas, scale, dx, dy, image_scale, image_scale);
}

/// 与 [`translate_offset_with_image_scale`] 相同，但把最近邻与平滑图像的预缩放
/// 倍率分开传：浏览器源空闲时像素画可继续走逻辑缓存，大底图仍按设备像素预缩放。
pub fn translate_offset_with_image_scales(
    draw: &DrawList,
    canvas: &mut dyn Canvas,
    scale: f32,
    dx: f32,
    dy: f32,
    image_scale: f32,
    smooth_image_scale: f32,
) {
    let v = View {
        dx,
        dy,
        scale,
        image_scale,
        smooth_image_scale,
    };
    // ── alpha 栈：`PushAlpha` / `PopAlpha` 的语义 ──
    //
    // ★ 这两条指令长期是空实现（`PushAlpha(_) => {}`）。后果是"整块键盘的不透明度"
    // 这类**容器级乘子**完全没有效果，而颜色自带的 alpha 有效 —— 两条路各走各的，
    // 用户看到的就是"设置无效"。语义与 CSS 的 `opacity` 一致：进入作用域后，
    // 域内每条指令的透明度**再乘**上累计值，嵌套连乘。
    //
    // 实现要点：`Vec` 里存的是**每层的累计值**，弹出时按剩余栈重算（`last()`），
    // 而不是 `alpha_now /= a` —— 浮点除法的往返误差会在反复开关面板时累积成可见偏差。
    //
    // 注意 `DrawCmd::Clear` **不参与**：它的语义是"把这块矩形抹成透明"（清屏指令），
    // 不是叠加图元，乘 alpha 只会让它失效。
    let mut alpha_stack: Vec<f32> = Vec::new();
    let mut alpha_now: f32 = 1.0;
    for cmd in draw.ordered() {
        match cmd {
            DrawCmd::Fill {
                shape,
                paint,
                alpha,
                blend,
            } => {
                // 渐变要按图元自己的矩形归一化，`bounds` 只能在 `fill_shape` 里算（那里
                // 才拿得到 `DrawList` 去解析折线点），所以这里直接传 `Paint`，不预先转。
                fill_shape(
                    shape,
                    draw,
                    canvas,
                    paint,
                    CmdStyle {
                        alpha: *alpha * alpha_now,
                        blend: *blend,
                    },
                    v,
                );
            }
            DrawCmd::Stroke {
                shape,
                paint,
                alpha,
                width,
                cap: _,
                join: _,
                blend,
            } => {
                stroke_shape(
                    shape,
                    draw,
                    canvas,
                    paint,
                    CmdStyle {
                        alpha: *alpha * alpha_now,
                        blend: *blend,
                    },
                    *width,
                    v,
                );
            }
            DrawCmd::PushAlpha(a) => {
                alpha_now *= a.clamp(0.0, 1.0);
                alpha_stack.push(alpha_now);
            }
            DrawCmd::PopAlpha => {
                alpha_stack.pop();
                // 按剩余栈重算（不用除法还原因误差）。
                alpha_now = alpha_stack.last().copied().unwrap_or(1.0);
            }
            DrawCmd::Clear(rect) => {
                canvas.clear_rect(v.x(rect.x), v.y(rect.y), v.len(rect.w), v.len(rect.h));
            }
            DrawCmd::Image {
                idx,
                dest,
                alpha,
                nearest,
                angle,
            } => {
                // 位图像素在 DrawList::images[idx]（非预乘 RGBA8，与本模块货币一致）。
                // 先按 View 把目标矩形从世界坐标变换到画布本地逻辑像素，再 blit。
                //
                    // ★ 走 `cached_image` 而不是直接 `WImage::from_rgba`：叠层底图会让这条
                // 指令**每帧**出现，而 `from_rgba` 是"整屏拷贝 + 逐像素预乘"，
                // 不缓存就是每帧重建一张屏幕大小的位图。
                if let Some(bmp) = draw.images().get(*idx) {
                    let angle = if angle.abs() < IMAGE_ROTATION_EPS {
                        0.0
                    } else {
                        *angle
                    };
                    let x = v.x(dest.x).round() as i32;
                    let y = v.y(dest.y).round() as i32;
                    let w = v.len(dest.w).max(1.0).round() as i32;
                    let h = v.len(dest.h).max(1.0).round() as i32;
                    // 画布目标尺寸（`Rect::scaled` 口径）。先在设备像素空间定尺寸，
                    // 再交给 `scaled_image`，这样 Canvas 的 `pdst` 与 WImage 完全相等。
                    let image_scale = if *nearest {
                        v.image_scale
                    } else {
                        v.smooth_image_scale
                    };
                    let px0 = image_round_half_up(x as f32 * image_scale);
                    let px1 = image_round_half_up((x + w) as f32 * image_scale);
                    let py0 = image_round_half_up(y as f32 * image_scale);
                    let py1 = image_round_half_up((y + h) as f32 * image_scale);
                    let img_w = (px1 - px0).max(1) as u32;
                    let img_h = (py1 - py0).max(1) as u32;
                    // 像素画先按目标设备像素预滤波（Lanczos3）再 1:1 贴出：
                    // 非整数倍最近邻放大 = 1px/2px 交替的阶梯，最近邻/双线性缩小又都只采
                    // 2×2 纹素（UHD 皮肤 360px/格 压到显示尺寸会把描边打散成噪点）。
                    // 这一步是"换尺寸才付一次"的（结果进 `SCALE_CACHE`），静止时每帧只是 blit。
                    // 平滑图同样先预滤波再 1:1 贴：键盘大底图每帧做双线性缩放，
                    // 在 1920 宽直播帧里约 845×278，是 active 路径最大的单张图。
                    // 预缩放结果进 SCALE_CACHE（换尺寸才付一次）；旋转图沿用原
                    // 旋转路径，避免在旋转前先缩小而丢失边缘采样。
                    // 最近邻图（即使有小角度）仍先预缩放到目标尺寸；平滑/旋转图
                    // 只有直角时才预缩放，否则交给旋转路径按原图采样。
                    let prescaled = if (*nearest || angle == 0.0)
                        && needs_prescale(bmp, img_w as i32, img_h as i32)
                    {
                        scaled_image(bmp, img_w, img_h)
                    } else {
                        None
                    };
                    let using_prescaled = prescaled.is_some();
                    let img = prescaled.or_else(|| cached_image(bmp));
                    if let Some(img) = img {
                        let target = Rect::new(x, y, w, h);
                        if angle != 0.0 {
                            // 旋转贴图（补丁 101）：DDNet 脚部那种"一张纹理按角度转 quad"。
                            // 必须双线性：Nearest 旋转会让跑步脚描边锯齿（已按用户反馈修过）。
                            canvas.draw_image_rotated(
                                &img,
                                target,
                                Fit::Fill,
                                0.0,
                                *alpha * alpha_now,
                                angle,
                            );
                        } else if *nearest || using_prescaled {
                            // 预滤波后是 1:1；未预滤波（贴着 1:1）时最近邻正是想要的硬边
                            // （见 `DrawList::pixel_image`）。
                            canvas.draw_image_nearest(
                                &img,
                                target,
                                Fit::Fill,
                                0.0,
                                *alpha * alpha_now,
                            );
                        } else {
                            canvas.draw_image(
                                &img,
                                target,
                                Fit::Fill,
                                0.0,
                                *alpha * alpha_now,
                            );
                        }
                    }
                }
            }
            DrawCmd::Text {
                x,
                y,
                text,
                size,
                color,
                alpha,
            } => {
                // `DrawList` 的文字锚点是**排版盒左上角**（调用方用 `advance()` 自己排版、
                // 逐段累加 x），而 windui 的 `draw_text` 在矩形内水平按 `align`、垂直居中。
                // 故按字体实际测量的尺寸搭一个从锚点开始的矩形，文本才落在锚点上。
                let ts = TextStyle::new(v.len(*size));
                let m = canvas.measure_text(text, &ts);
                // ★ 逐字符真实推进宽回写 key_display 的字宽缓存（DirectWrite 同源）：
                // 下一次帧构建时，segment 边界的累计 x 与这里的实际渲染完全一致，
                // 键名墨迹压空格在结构上不可能发生（"LMBx 5" 根治）。
                // 只测缓存未命中的字符——DWrite 内部有测量缓存，稳态零额外开销。
                let scale = v.len(1.0);
                for ch in text.chars() {
                    if !crate::modules::key_display::layout::has_measured_advance(ch, *size) {
                        let cw = canvas.measure_text(&ch.to_string(), &ts).w as f32 / scale;
                        crate::modules::key_display::layout::set_measured_advance(ch, *size, cw);
                    }
                }
                let rect = Rect::new(
                    v.x(*x).round() as i32,
                    v.y(*y).round() as i32,
                    m.w.max(1),
                    m.h.max(1),
                );
                canvas.draw_text(
                    text,
                    rect,
                    // `alpha: None` 表示"颜色自带 alpha 就够了"，但容器级乘子仍要生效
                    // → 先补 1.0 再乘（`to_color_alpha` 对 `Some(1.0)` 是恒等变换）。
                    to_color_alpha(*color, Some(alpha.unwrap_or(1.0) * alpha_now)),
                    Align::Start,
                    &ts,
                );
            }
            DrawCmd::TextCentered {
                center,
                text,
                size,
                color,
                alpha,
            } => {
                draw_text_centered(
                    canvas,
                    text,
                    *size,
                    *center,
                    *color,
                    Some(alpha.unwrap_or(1.0) * alpha_now),
                    v,
                    None,
                    false,
                );
            }
            DrawCmd::TextInBox {
                rect,
                text,
                size,
                color,
                alpha,
                italic,
            } => {
                // 矩形 → 中心 + 宽度上限，剩下的交给同一个居中函数。
                let center =
                    crate::core::geometry::Point::new(rect.x + rect.w / 2.0, rect.y + rect.h / 2.0);
                draw_text_centered(
                    canvas,
                    text,
                    *size,
                    center,
                    *color,
                    Some(alpha.unwrap_or(1.0) * alpha_now),
                    v,
                    Some(rect.w),
                    *italic,
                );
            }
        }
    }
}

/// 等高数字（lining figures）的**墨迹高**相对字号的比例。
///
/// 数字在 Windows UI 字体里都是"等高数字"——墨迹高度 = 大写高，各家比值很接近：
/// Segoe UI `1434/2048 = 0.7002`、Arial 0.716、Tahoma 0.727、微软雅黑 ≈0.72。
/// 取 **0.72** 是这批值的中间值：最坏情况（Segoe UI）偏差 0.02 em，在 20px 字号上
/// 只有 0.4px，落在像素量化误差以内。
///
/// **为什么需要它**：windui 的 `LineMetrics` 只给 ascent/descent（**行盒**），不给大写高。
/// 直接用行盒居中会让数字偏低——行盒的升部还给重音字母留了空间，数字用不到
/// （同类实现踩过这个坑：数字"显得偏下"）。
/// 想做得分毫不差需要**墨迹盒**（拿到每个字的实际墨迹范围），而我们的
/// `Canvas` 只暴露排版盒度量，故取这条业界通行的比值折中。
const DIGIT_CAP_HEIGHT_EM: f32 = 0.72;

/// 自适应缩字号时的左右留白（世界单位换算后的像素）：不留白的话字会贴着键帽描边。
const TEXT_FIT_PAD: f32 = 3.0;

/// 自适应缩字号的**下限**（原字号的比例）。再往下缩就读不出来了，
/// 宁可让它略微溢出，也不要给一颗看不清的键帽。
const MIN_FIT_SCALE: f32 = 0.55;

/// 以 `center` 为**几何中心**画一行文字（序号徽标用）。
///
/// 见 [`DrawCmd::TextCentered`] 的说明：模块层没有字体、算不出排版盒高，所以这份
/// "居中的活"必须在渲染层干——这里才有 `measure_text`（真实排版宽度）与
/// `text_line_metrics`（真实 ascent/descent）。
///
/// 两轴各自的做法：
/// · **水平**——按实测排版宽度回退半个宽度。不再用 `0.55 em × 位数` 的估算：多位数
/// 时那个估算会累积偏差（"12" 与 "11" 的真实宽度也不同）。
/// · **垂直**——把基线放到 `center.y + 大写高/2`，让**墨迹**（不是行盒）居中。
///
/// `fit_width` = `Some(w)` 时多一步"放不下就缩"：按实测宽度把字号压到 `w` 以内，
/// 缩到 [`MIN_FIT_SCALE`] 就不再缩（再小读不出来，宁可让它略微溢出）。
// ★ clippy::too_many_arguments：文本居中渲染的参数全集（画布/文案/字号/中心点/颜色/
// 透明度/视图/限宽），一次传齐；拆 struct 会让每个调用点都多一道打包。
#[allow(clippy::too_many_arguments)]
fn draw_text_centered(
    canvas: &mut dyn Canvas,
    text: &str,
    size: f32,
    center: crate::core::geometry::Point,
    color: Argb,
    alpha: Option<f32>,
    v: View,
    fit_width: Option<f32>,
    italic: bool,
) {
    let size = v.len(size);
    if size <= 0.0 {
        return;
    }
    // 自适应缩字号：一段文字在给定盒宽里放不下时按比例压，压到 55% 为止。
    let avail = fit_width.map(|w| (v.len(w) - TEXT_FIT_PAD * 2.0).max(1.0));
    let size = match avail {
        Some(w) => {
            let w0 = canvas
                .measure_text(text, &TextStyle::new(size).with_italic(italic))
                .w as f32;
            if w0 > w && w0 > 0.0 {
                (size * w / w0).max(size * MIN_FIT_SCALE)
            } else {
                size
            }
        }
        None => size,
    };
    let ts = TextStyle::new(size).with_italic(italic);
    let m = canvas.measure_text(text, &ts);
    let lm = canvas.text_line_metrics(text, &ts);

    let baseline = v.y(center.y) + DIGIT_CAP_HEIGHT_EM * 0.5 * size;
    let rect = Rect::new(
        (v.x(center.x) - m.w as f32 / 2.0).round() as i32,
        (baseline - lm.ascent).round() as i32,
        m.w.max(1),
        // 盒高恰取自然行高 → `draw_text` 的"矩形内垂直居中"退化为顶对齐，
        // 基线严格落在 `盒顶 + ascent`（windui `text::LineMetrics` 的既定约定）。
        lm.height().ceil().max(1.0) as i32,
    );
    canvas.draw_text(text, rect, to_color_alpha(color, alpha), Align::Start, &ts);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::draw::BlendMode;
    use crate::core::geometry::{Point, Rect as CoreRect};
    use windui::render::RenderTarget;

    /// 缓存必须有界（[`IMG_CACHE_CAP`]）：贴图历史环长期持有每张位图的 `Rc`，"只留
    /// 还有别人的条目"这条 retain 永远筛不掉它们 —— 没有上限就会跟着环一起无界增长
    /// （1080p 一条 ≈ 8.3MB）。回归锁：用户报"开过功能再关，内存回不去"。
    #[test]
    fn image_cache_stays_bounded() {
        clear_image_cache();
        for i in 0..(IMG_CACHE_CAP as u32 + 3) {
            let bmp = Rc::new(RgbaBitmap {
                w: 2,
                h: 2,
                rgba: vec![i as u8; 16],
            });
            // 每个 `bmp` 都有一份外部持有者（模拟贴图环握着 `Rc`）。
            let _keep = bmp.clone();
            assert!(cached_image(&bmp).is_some(), "第 {i} 张应能建图");
        }
        let n = IMG_CACHE.with(|c| c.borrow().len());
        assert!(
            n <= IMG_CACHE_CAP,
            "缓存条目数 {n} 超过上限 {IMG_CACHE_CAP}"
        );
        clear_image_cache();
    }

    /// ★ LRU 而非 FIFO：命中项必须提升到队尾。回归锁（缘起 ）——旧实现
    /// 命中只 clone 返回，"在用但插入得早"的那张会被 `remove(0)` 稳定逐出、每帧重解码。
    /// 场景：A 先入缓存，B/C/D 随后挤进来；此后每帧都在用 A。A 命中提升后，
    /// 再灌一张 E 触发淘汰，被丢的必须是 B（最久未用）而不是 A。
    #[test]
    fn image_cache_promotes_hits_to_lru_tail() {
        clear_image_cache();
        let bmp = |v: u8| {
            Rc::new(RgbaBitmap {
                w: 2,
                h: 2,
                rgba: vec![v; 16],
            })
        };
        let a = bmp(1);
        let _ka = a.clone();
        assert!(cached_image(&a).is_some());
        let b = bmp(2);
        let _kb = b.clone();
        assert!(cached_image(&b).is_some());
        let c = bmp(3);
        let _kc = c.clone();
        assert!(cached_image(&c).is_some());
        let d = bmp(4);
        let _kd = d.clone();
        assert!(cached_image(&d).is_some());
        // A 被反复使用（命中 → 提升队尾）
        for _ in 0..3 {
            assert!(cached_image(&a).is_some(), "A 应命中缓存");
        }
        // 灌第五张触发淘汰。★ 此后**绝不再访问 A**——旧 FIFO 实现里 A 若被逐出，
        // 一次再访问就会重建入缓存、把证据抹掉（首版测试就是这么假绿的）。
        let e = bmp(5);
        let _ke = e.clone();
        assert!(cached_image(&e).is_some());
        // LRU：A 命中提升后是最新的，被丢的必须是最久未用的 B。
        // FIFO（旧实现）：remove(0) 丢的恰是刚用过的 A——用这条断言红掉它。
        let keys: Vec<usize> = IMG_CACHE.with(|c| c.borrow().iter().map(|(k, _)| k.ptr).collect());
        assert_eq!(keys.len(), IMG_CACHE_CAP, "缓存应恰好 {IMG_CACHE_CAP} 条");
        assert!(
            keys.contains(&(a.rgba.as_ptr() as usize)),
            "命中提升后 A 必须还在缓存里"
        );
        assert!(
            !keys.contains(&(b.rgba.as_ptr() as usize)),
            "最久未用的 B 必须已被逐出"
        );
        clear_image_cache();
    }

    /// 字节上限（[`IMG_CACHE_BYTES_CAP`]）：两张 2304×2304（各 ~20.3MiB）里
    /// 单条就超过上限 → 第二条进来必须把第一条逐出，哪怕条数远没到 4。防 4K 级
    /// 大图按条数预算被打穿（4 × 33MB = 132MB）。
    #[test]
    fn image_cache_evicts_by_bytes() {
        clear_image_cache();
        const BIG: usize = 2304;
        let big = |v: u8| {
            Rc::new(RgbaBitmap {
                w: BIG as u32,
                h: BIG as u32,
                rgba: vec![v; BIG * BIG * 4],
            })
        };
        let a = big(1);
        let _keep_a = a.clone();
        assert!(cached_image(&a).is_some(), "第一张大图应能建图");
        let b = big(2);
        let _keep_b = b.clone();
        assert!(cached_image(&b).is_some(), "第二张大图应能建图");
        let cache = IMG_CACHE.with(|c| c.borrow().clone());
        assert_eq!(
            cache.len(),
            1,
            "两张 20.3MiB 各自都超过 8MiB 上限，应只剩 1 条"
        );
        assert_eq!(cache[0].0.len, b.rgba.len(), "留下的应是最新那张");
        clear_image_cache();
    }

    /// ★ 字节上限必须按**独占**的那份算（回归锁）：`WImage::from_rgba` 整图拷贝 +
    ///   预乘，缓存独占的就是它；源位图是调用方持有的同一个 `Rc`（共享，不额外占）。
    ///   两张 2048×2048（各 16MiB 独占）单条就顶满 8MiB 上限 → 第二条进来必须逐出
    ///   第一条，永远只留 1 条。
    ///
    ///   ★ 旧账本按"位图 + WImage 副本 = 2 份"记，同样两张图会得同样的结论，
    ///   所以这条断言本身区分不出口径——**分家的是"实占 vs 记账"**，
    ///   那由 `cache_real_bytes_stay_under_caps` 盯。
    #[test]
    fn image_cache_byte_budget_counts_only_the_exclusive_copy() {
        clear_image_cache();
        const EDGE: usize = 2048;
        let big = |v: u8| {
            Rc::new(RgbaBitmap {
                w: EDGE as u32,
                h: EDGE as u32,
                rgba: vec![v; EDGE * EDGE * 4],
            })
        };
        let a = big(1);
        let _ka = a.clone();
        assert!(cached_image(&a).is_some());
        let b = big(2);
        let _kb = b.clone();
        assert!(cached_image(&b).is_some());
        let cache = IMG_CACHE.with(|c| c.borrow().clone());
        assert_eq!(
            cache.len(),
            1,
            "每条独占 16MiB（WImage 拷贝），两张应逐出到只剩 1 条"
        );
        assert_eq!(cache[0].0.len, b.rgba.len(), "留下最新那张");
        clear_image_cache();
    }

    /// 单条超过字节上限时**允许独占缓存**：图必须画得出来，淘汰循环到空即止，
    /// 不许死转、也不许拒绝建图。
    #[test]
    fn image_cache_allows_single_oversized_entry() {
        clear_image_cache();
        // 4K RGBA = 33.2MB > 8MiB。
        let huge = Rc::new(RgbaBitmap {
            w: 3840,
            h: 2160,
            rgba: vec![7; 3840 * 2160 * 4],
        });
        let _keep = huge.clone();
        assert!(cached_image(&huge).is_some(), "超限大图仍应能建图");
        let cache = IMG_CACHE.with(|c| c.borrow().clone());
        assert_eq!(cache.len(), 1, "独占缓存，且无死转");
        clear_image_cache();
    }

    /// ★ 记账与实占必须一致（回归锁）：上限的意义全在"实占不超过它"。
    ///
    ///   口径改过一次——旧账本把"位图 + WImage 副本"当两份，可那份位图其实是
    ///   调用方持有的同一个 `Rc`（共享，不额外占）。记账一旦与实占分家，
    ///   上限就形同虚设：那正是 2026-12-11 实测到的"缓存随运行时间从 2.2MB
    ///   爬到 8.8MB"（上限 16MiB 迟迟没触发，而内容早就不该留）。
    #[test]
    fn cache_real_bytes_stay_under_caps() {
        clear_image_cache();
        // 灌多张不同尺寸的图：预滤波走不同目标尺寸 → 多条缓存条目，逼出淘汰。
        for i in 0..12u32 {
            let side = 64 + i * 32;
            let bmp = Rc::new(RgbaBitmap {
                w: side,
                h: side,
                rgba: vec![i as u8; (side * side * 4) as usize],
            });
            let _keep = bmp.clone();
            assert!(scaled_image(&bmp, side, side).is_some(), "预滤波应成功");
            assert!(cached_image(&bmp).is_some(), "建图应成功");
        }
        let (img, scale) = cache_bytes();
        assert!(
            img <= IMG_CACHE_BYTES_CAP,
            "IMG 实占 {img} 超过上限 {IMG_CACHE_BYTES_CAP}"
        );
        assert!(
            scale <= SCALE_CACHE_BYTES_CAP,
            "SCALE 实占 {scale} 超过上限 {SCALE_CACHE_BYTES_CAP}"
        );
        clear_image_cache();
    }

    /// 把 DrawList **真的光栅化**到一块离屏 RGBA 缓冲，返回该缓冲（预乘 RGBA）。
    ///
    /// 走的是生产用的同一个 `DibTarget` + [`translate_offset`]，只是目标内存由测试提供。
    /// 这样像素级断言不必等窗口、不必提权、也不会被 UIPI 拦——`cargo test` 里就能跑。
    /// `NullTextEngine` 只影响文字（本组测试不画字）。
    fn rasterize(list: &DrawList, w: u32, h: u32) -> Vec<u8> {
        let mut buf = vec![0_u8; (w * h * 4) as usize];
        {
            let mut eng = windui::text::NullTextEngine;
            let mut target = windui::render::DibTarget::new(&mut buf, w, h);
            let mut canvas = target.make_canvas(&mut eng, 1.0);
            translate_offset(list, &mut *canvas, 1.0, 0.0, 0.0);
        }
        buf
    }

    /// 预乘 RGBA 的 alpha 通道。缓冲初始全透明，故 alpha > 0 即"这里有墨"。
    fn alpha_at(buf: &[u8], w: u32, x: u32, y: u32) -> u8 {
        buf[((y * w + x) * 4 + 3) as usize]
    }

    /// 补丁 101 的真实后端验证：旋转必须落到 Skia 光栅，不是被默认实现吞掉。
    /// 一张 40×8 的横条绕中心转 0.25 圈（90°）后应变成 8×40 的竖条；若旋转没生效，
    /// 墨迹包围盒仍是横的。走的是生产同款 `DibTarget` + `translate_offset`。
    #[test]
    fn rotated_image_actually_rotates_pixels() {
        let bmp = Rc::new(
            RgbaBitmap::new(40, 8, vec![255_u8; 40 * 8 * 4]).expect("40×8"),
        );
        let mut dl = DrawList::new();
        dl.image_rotated(
            bmp,
            CoreRect::new(20.0, 20.0, 40.0, 8.0),
            1.0,
            0.25,
        );
        let buf = rasterize(&dl, 80, 80);

        let (mut x0, mut y0, mut x1, mut y1) = (80u32, 80u32, 0u32, 0u32);
        for y in 0..80 {
            for x in 0..80 {
                if alpha_at(&buf, 80, x, y) > 0 {
                    x0 = x0.min(x);
                    y0 = y0.min(y);
                    x1 = x1.max(x);
                    y1 = y1.max(y);
                }
            }
        }
        let (bw, bh) = (x1 - x0 + 1, y1 - y0 + 1);
        assert!(
            bh > bw * 2,
            "90° 旋转后应竖起来：墨迹 {bw}×{bh}（若没转则是 40×8 横条）"
        );
    }

    /// 描边矩形必须是**空心**的。
    ///
    /// 锁的是一处真实回归：翻译层曾把 `Shape::Rect` 的描边走成
    /// `fill_round_rect(.., radius.max(width * 0.5), ..)`——把整个矩形填实。表现是
    /// 「矩形」工具拖出来一个实心色块、工具栏的方框图标变成实心方块；而颜色/线型照样
    /// 生效，所以看着像"设计如此"。`main/` 线本来就是真描边，是重写时退化掉的。
    #[test]
    fn stroked_rect_is_hollow() {
        let mut dl = DrawList::new();
        dl.stroke_rect(
            CoreRect::new(20.0, 20.0, 40.0, 40.0),
            4.0,
            Argb(0xFF00_0000),
        );
        let buf = rasterize(&dl, 80, 80);

        assert_eq!(alpha_at(&buf, 80, 40, 40), 0, "矩形内部必须是空的");
        assert_eq!(alpha_at(&buf, 80, 30, 30), 0, "内部四分之一处也必须是空的");
        for (x, y, what) in [
            (20, 40, "左边"),
            (60, 40, "右边"),
            (40, 20, "上边"),
            (40, 60, "下边"),
        ] {
            assert!(
                alpha_at(&buf, 80, x, y) > 200,
                "{what}中点 ({x},{y}) 应着墨，实得 alpha={}",
                alpha_at(&buf, 80, x, y)
            );
        }
    }

    /// 描边椭圆同样必须空心（同一处回归的另一半：原先直接 `fill_ellipse` 填实）。
    #[test]
    fn stroked_ellipse_is_hollow() {
        let mut dl = DrawList::new();
        // 扁椭圆：圆心 (40,40)，rx=30 / ry=10。
        dl.stroke_ellipse(
            CoreRect::new(10.0, 30.0, 60.0, 20.0),
            4.0,
            Argb(0xFF00_0000),
        );
        let buf = rasterize(&dl, 80, 80);

        assert_eq!(alpha_at(&buf, 80, 40, 40), 0, "椭圆内部必须是空的");
        assert_eq!(
            alpha_at(&buf, 80, 25, 40),
            0,
            "内部（离长轴端点还远）必须是空的"
        );
        assert!(alpha_at(&buf, 80, 10, 40) > 150, "长轴左端应着墨");
        assert!(alpha_at(&buf, 80, 70, 40) > 150, "长轴右端应着墨");
        assert!(alpha_at(&buf, 80, 40, 30) > 150, "短轴上端应着墨");
        assert!(alpha_at(&buf, 80, 40, 50) > 150, "短轴下端应着墨");
    }

    /// 描边圆空心（与上两条同源，防止"顺手把圆也改回填实"）。
    #[test]
    fn stroked_circle_is_hollow() {
        let mut dl = DrawList::new();
        dl.stroke_circle(Point::new(40.0, 40.0), 20.0, 4.0, Argb(0xFF00_0000));
        let buf = rasterize(&dl, 80, 80);

        assert_eq!(alpha_at(&buf, 80, 40, 40), 0, "圆的内部必须是空的");
        for (x, y) in [(20, 40), (60, 40), (40, 20), (40, 60)] {
            assert!(
                alpha_at(&buf, 80, x, y) > 150,
                "圆周 ({x},{y}) 应着墨，实得 alpha={}",
                alpha_at(&buf, 80, x, y)
            );
        }
    }

    /// 对照组：`fill_rect` 必须**填满**内部。
    ///
    /// 没有这一条，上面三条"内部是空的"断言在"什么都没画出来"时也会通过。
    #[test]
    fn fill_rect_covers_the_interior() {
        let mut dl = DrawList::new();
        dl.fill_rect(CoreRect::new(20.0, 20.0, 40.0, 40.0), Argb(0xFF00_0000));
        let buf = rasterize(&dl, 80, 80);
        assert_eq!(alpha_at(&buf, 80, 40, 40), 255, "填充矩形的内部必须满墨");
    }

    /// ★ 粗笔下方框四角完整封闭（用户报告：有一个角是缺的）。
    ///
    /// 旧实现用闭环折线描边，粗笔时拐角 Join 补不全就露底。现实现是四条边各填一个
    /// 矩形（上下通长、左右接在上下之间，零重叠），四角被上下横边完整盖住。
    /// 本测试在接近最粗档的宽度（16px）下把四角内外、四条接缝都扫一遍。
    #[test]
    fn stroked_rect_corners_fully_closed_thick_pen() {
        let mut dl = DrawList::new();
        dl.stroke_rect(
            CoreRect::new(30.0, 30.0, 100.0, 80.0),
            16.0,
            Argb(0xFF00_0000),
        );
        let buf = rasterize(&dl, 160, 140);
        // 四角及角内侧：旧实现缺角就在这些点露白。
        for (x, y, what) in [
            (31, 31, "左上角"),
            (128, 31, "右上角"),
            (31, 108, "左下角"),
            (128, 108, "右下角"),
            (34, 34, "左上角内侧"),
            (125, 34, "右上角内侧"),
            (34, 105, "左下角内侧"),
            (125, 105, "右下角内侧"),
        ] {
            assert!(
                alpha_at(&buf, 160, x, y) > 200,
                "{what} ({x},{y}) 应着墨，实得 alpha={}",
                alpha_at(&buf, 160, x, y)
            );
        }
        // 角外对角线：墨迹中心线压在边界上，向外 hw 距离内是斜置墨；超过 hw 后
        // 必须透明（封闭 ≠ 外扩）。取样点距角点 √(10²+10²) ≈ 14 > hw=8。
        for (x, y, what) in [
            (20, 20, "左上外角"),
            (140, 20, "右上外角"),
            (20, 120, "左下外角"),
            (140, 120, "右下外角"),
        ] {
            assert_eq!(alpha_at(&buf, 160, x, y), 0, "{what} ({x},{y}) 不应着墨");
        }
        // 左右条与上下条的接缝（y=48 在上条下缘之下、y=92 在下条上缘之上）：
        // 接缝处必须有墨，否则就是缺角。
        for (x, y, what) in [
            (32, 48, "左条上段"),
            (127, 48, "右条上段"),
            (32, 92, "左条下段"),
            (127, 92, "右条下段"),
        ] {
            assert!(
                alpha_at(&buf, 160, x, y) > 200,
                "{what} ({x},{y}) 应着墨，实得 alpha={}",
                alpha_at(&buf, 160, x, y)
            );
        }
    }

    /// 线型切段之后，落到屏上的是**多段**墨。
    ///
    /// 锁的是"面板里选了线型但画出来还是实线"那类回归：笔迹确实出现了，于是只验
    /// "有没有墨"发现不了，必须验"墨是不是断成了多段"。这里走完整链路
    /// （`dash::segments` → `DrawList` → 光栅化），而不是只测几何。
    #[test]
    fn dashed_stroke_lands_as_several_ink_runs() {
        use crate::modules::drawing::dash;
        use crate::modules::drawing::pens::PenStyle;

        let pts: Vec<Point> = (0..=120)
            .map(|i| Point::new(10.0 + i as f32, 40.0))
            .collect();

        // 同一批点，实线一条折线 vs 虚线切段。
        let mut solid = DrawList::new();
        solid.draw_polyline(pts.clone(), 4.0, Argb(0xFF00_0000));
        let mut dashed = DrawList::new();
        for seg in dash::segments(&pts, PenStyle::Dashed, 4.0) {
            dashed.draw_polyline(seg, 4.0, Argb(0xFF00_0000));
        }

        let runs = |dl: &DrawList| {
            let buf = rasterize(dl, 160, 80);
            let mut runs = 0;
            let mut in_run = false;
            for x in 0..160_u32 {
                let hit = (0..80_u32).any(|y| alpha_at(&buf, 160, x, y) > 128);
                if hit && !in_run {
                    runs += 1;
                }
                in_run = hit;
            }
            runs
        };

        assert_eq!(runs(&solid), 1, "实线横向铺过去只该有 1 段");
        let n = runs(&dashed);
        assert!(
            n >= 5,
            "4px 笔宽（16 划 / 8 空）在 120px 上应切出 5 段以上，实得 {n} 段"
        );
    }

    /// 环带多边形必须严格闭合且半径正确（用户报告的“放大缺角”回归锁）。
    #[test]
    fn annulus_polygon_is_closed_and_radii_hold_at_any_size() {
        for &(r_outer, r_inner) in &[
            (200.0_f32, 102.0_f32), // 旧配置：外径400/弧宽98 的中心线151→内外 200/102
            (400.0, 300.0),         // 极限放大
            (25.0, 12.0),           // 小尺寸
        ] {
            let pts = circle_annulus_polygon(0.0, 0.0, r_outer, r_inner);
            let seg = circle_segments(r_outer) as usize;
            // 外弧 n+1 点 + 内弧 n+1 点，首尾角度都是 0
            assert_eq!(pts.len(), 2 * seg + 2);
            // 外弧首点 = (r_outer, 0)，内弧末点 = (r_inner, 0)：接缝是同一条径向边
            assert!((pts[0].0 - r_outer).abs() < 1e-4 && pts[0].1.abs() < 1e-4);
            let last = *pts.last().unwrap();
            assert!((last.0 - r_inner).abs() < 1e-4 && last.1.abs() < 1e-4);
            // 所有点半径都在 [r_inner, r_outer] 内（多边形不越界）
            for &(x, y) in &pts {
                let rad = (x * x + y * y).sqrt();
                assert!(rad <= r_outer + 1e-3 && rad >= r_inner - 1e-3);
            }
        }
    }

    /// 细分数必须随半径自适应：大圆段数明显多于小圆（老实现恒 32 段的根因）。
    #[test]
    fn segments_scale_with_radius() {
        let small = circle_segments(50.0);
        let mid = circle_segments(200.0);
        let huge = circle_segments(1000.0);
        assert!(small >= 24 && small < mid && mid < huge && huge <= 512);
        // 200px 半径下段数应远超 32，弦矢 ≤ 0.2px
        assert!(mid > 48, "r=200 时段数应显著大于 32（实际 {mid}）");
    }

    fn v() -> View {
        View {
            dx: 0.0,
            dy: 0.0,
            scale: 1.0,
            image_scale: 1.0,
            smooth_image_scale: 1.0,
        }
    }

    fn solid(hex: u32) -> Paint {
        Paint::Solid(Argb(hex), BlendMode::SourceOver)
    }

    /// `alpha` 是**乘子**：0.5 必须把 255 的半透明色砍到 ~127。
    ///
    /// 守的是"整条指令透明度被静默忽略"那类退化——忽略后 `pixie_dust` 的三层辉光
    /// 全按 100% 画，粒子从闪光变成实心色块。
    #[test]
    fn alpha_multiplier_scales_solid_color() {
        let wp = to_wpaint(&solid(0xFF11_2233), (0.0, 0.0, 10.0, 10.0), v(), 0.5);
        assert_eq!(wp.color.a, 127, "0xFF * 0.5 应约为 127");
        assert_eq!((wp.color.r, wp.color.g, wp.color.b), (0x11, 0x22, 0x33));
    }

    /// 乘子为 1.0 时必须原样透传（便捷构造器与本项目绝大多数调用走这条）。
    #[test]
    fn alpha_multiplier_one_is_identity() {
        let wp = to_wpaint(&solid(0x80445566), (0.0, 0.0, 4.0, 4.0), v(), 1.0);
        assert_eq!(wp.color.a, 0x80);
    }

    /// `Blend::Plus` 必须落到 windui 的加色模式上；`Clear` 必须落到 windui 的擦除模式
    /// （聚光灯挖洞用）。
    #[test]
    fn blend_plus_maps_to_windui_plus() {
        assert_eq!(to_blend(Blend::Plus), WBlend::Plus);
        assert_eq!(to_blend(Blend::SourceOver), WBlend::SourceOver);
        assert_eq!(to_blend(Blend::Clear), WBlend::Clear);
    }

    /// 径向渐变不能被丢掉，且 `alpha` 要乘进每个色标。
    ///
    /// 这条正是「辉光圆影」白屏的回归测试：翻译层早年把非 `Solid` 一律回退成
    /// 不透明白色，白圆落在白底上等于看不见。
    #[test]
    fn radial_gradient_survives_and_scales_stops() {
        let center = Point::new(100.0, 100.0);
        let p = Paint::Radial {
            center,
            radius: 10.0,
            stops: vec![
                GradStop {
                    offset: 0.0,
                    color: Argb(0xFFFF0000),
                },
                GradStop {
                    offset: 1.0,
                    color: Argb(0x00FF0000),
                },
            ],
        };
        let shape = Shape::Circle {
            center,
            radius: 10.0,
        };
        let mut dl = DrawList::new();
        dl.clear();
        let wp = to_wpaint(&p, shape_bounds(&shape, &dl), v(), 0.5);

        let g = wp.gradient.expect("径向渐变不能在翻译时被丢弃");
        let Gradient::Radial {
            center: c,
            radius,
            stops,
        } = g
        else {
            panic!("应保持 Radial 变体");
        };
        // 圆心落在图元包围盒正中；半径是"绝对半径 / 短边全长"——
        // 圆半径 = 半个包围盒，故归一化后是 0.5，着色半径恰好等于圆半径。
        assert!((c.0 - 0.5).abs() < 1e-3 && (c.1 - 0.5).abs() < 1e-3);
        assert!(
            (radius - 0.5).abs() < 1e-3,
            "圆的外接方框短边=2r，故归一化半径应为 0.5（windui sk_shader 的 radius*short），实际 {radius}"
        );
        assert_eq!(stops.len(), 2);
        assert_eq!(stops[0].color.a, 127);
        assert_eq!(stops[1].color.a, 0);
    }

    /// 线性渐变的端点按**图元自己的矩形**归一化（不是全屏、也不是世界坐标绝对值）。
    #[test]
    fn linear_gradient_normalizes_against_shape_bounds() {
        let rect = CoreRect::new(200.0, 100.0, 400.0, 50.0);
        let p = Paint::Linear {
            from: Point::new(200.0, 100.0),
            to: Point::new(600.0, 100.0),
            stops: vec![
                GradStop {
                    offset: 0.0,
                    color: Argb(0xFF000000),
                },
                GradStop {
                    offset: 1.0,
                    color: Argb(0xFFFFFFFF),
                },
            ],
        };
        let shape = Shape::Rect { rect, radius: 0.0 };
        let dl = DrawList::new();
        let wp = to_wpaint(&p, shape_bounds(&shape, &dl), v(), 1.0);

        let Some(Gradient::Linear { start, end, .. }) = wp.gradient else {
            panic!("应保持 Linear 变体");
        };
        assert!((start.0 - 0.0).abs() < 1e-3, "左端应归一化到 0");
        assert!((end.0 - 1.0).abs() < 1e-3, "右端应归一化到 1");
    }

    /// ★ `PushAlpha` / `PopAlpha` 必须真的生效（容器级不透明度乘子）。
    ///
    /// 回归锚点：这两条指令曾是**空实现**（`DrawCmd::PushAlpha(_) => {}`），于是
    /// "整块键盘的总不透明度"完全无效，而颜色自带的 alpha 有效 —— 用户看到的现象
    /// 就是"设置无效"。这里用真实光栅化的像素 alpha 锁住"乘进域内每条指令"。
    #[test]
    fn push_alpha_scales_enclosed_draws() {
        let rect = CoreRect::new(10.0, 10.0, 20.0, 20.0);
        let one = |a: f32| {
            let mut dl = DrawList::new();
            dl.push_alpha(a);
            dl.fill_rect(rect, Argb(0xFF00_0000));
            dl.pop_alpha();
            rasterize(&dl, 40, 40)
        };

        let v = alpha_at(&one(1.0), 40, 20, 20);
        assert!(v >= 250, "alpha=1.0 应当完全不透明，实得 {v}");

        let v = alpha_at(&one(0.5), 40, 20, 20);
        assert!(
            (110..=145).contains(&v),
            "alpha=0.5 该落在半透明带（约 127），实得 {v}"
        );

        // 嵌套 = 连乘：0.5 × 0.5 ≈ 0.25 → 约 64。
        let mut dl = DrawList::new();
        dl.push_alpha(0.5);
        dl.push_alpha(0.5);
        dl.fill_rect(rect, Argb(0xFF00_0000));
        dl.pop_alpha();
        dl.pop_alpha();
        let v = alpha_at(&rasterize(&dl, 40, 40), 40, 20, 20);
        assert!((45..=85).contains(&v), "嵌套 0.5×0.5 该落在约 64，实得 {v}");
    }

    /// 容器级不透明度必须**乘**在颜色自带的 alpha 上，而不是替换它。
    /// 用户口径：`总透明度 × 具体颜色透明度 = 最终透明度`。
    #[test]
    fn push_alpha_multiplies_color_alpha() {
        let rect = CoreRect::new(10.0, 10.0, 20.0, 20.0);
        let mut dl = DrawList::new();
        dl.push_alpha(0.5);
        // 颜色自带 50% alpha（0x80）；再乘 50% → 约 25%（64/255）。
        dl.fill_rect(rect, Argb(0x8000_0000));
        dl.pop_alpha();
        let v = alpha_at(&rasterize(&dl, 40, 40), 40, 20, 20);
        assert!((45..=85).contains(&v), "0.5 × 0.5 该约为 64，实得 {v}");
    }

    /// 弹出后必须**完整还原**（按剩余栈重算，不留浮点残留）；
    /// 并且 `Clear` 不受 alpha 影响（它是清屏指令，不是图元）。
    #[test]
    fn pop_alpha_restores_and_clear_is_unaffected() {
        let rect = CoreRect::new(10.0, 10.0, 20.0, 20.0);

        let mut dl = DrawList::new();
        dl.push_alpha(0.25);
        dl.pop_alpha();
        dl.fill_rect(rect, Argb(0xFF00_0000));
        let v = alpha_at(&rasterize(&dl, 40, 40), 40, 20, 20);
        assert!(v >= 250, "弹出后必须完全还原为不透明，实得 {v}");

        // 域内先画一块不透明、再 clear：clear 之后该矩形必须变回全透明
        // （若 clear 被乘上 alpha，就会残留一块半透明底）。
        let mut dl = DrawList::new();
        dl.push_alpha(0.5);
        dl.fill_rect(rect, Argb(0xFF00_0000));
        dl.clear_rect(rect);
        dl.pop_alpha();
        let v = alpha_at(&rasterize(&dl, 40, 40), 40, 20, 20);
        assert_eq!(v, 0, "clear 必须真的抹透明，不受 push_alpha 影响，实得 {v}");
    }

    // ─── 按键弹窗：背景不透明度 + 文字垂直居中（真字体 · 像素判据）───
    //
    // 为什么放在翻译层的测试里：这两条**只有穿过翻译层之后**才量得到。模块层能证明的
    // 只是"我发了带 alpha 的 Fill / 锚点等于 text_top"（那两条在
    // `modules/key_display/render.rs` 的用例里），而用户看到的是**像素**。

    /// 带**真字体**的光栅化：要量墨迹，字就必须真的画出来（`NullTextEngine` 画不出）。
    fn rasterize_text(list: &DrawList, w: u32, h: u32) -> Vec<u8> {
        let mut buf = vec![0_u8; (w * h * 4) as usize];
        {
            let mut eng = windui::text::DWriteEngine::new();
            let mut target = windui::render::DibTarget::new(&mut buf, w, h);
            let mut canvas = target.make_canvas(&mut eng, 1.0);
            translate_offset(list, &mut *canvas, 1.0, 0.0, 0.0);
        }
        buf
    }

    /// 假度量器（与模块层 `FakeMetrics` 同款）：半角 0.5em、行高 1.2em。
    struct PopupMetrics;

    impl crate::modules::key_display::layout::TextMeasure for PopupMetrics {
        fn measure(
            &mut self,
            s: &str,
            size_pt: f32,
        ) -> crate::modules::key_display::layout::TextMetrics {
            let mut w = 0.0f32;
            for c in s.chars() {
                w += if c.is_ascii() { size_pt * 0.5 } else { size_pt };
            }
            crate::modules::key_display::layout::TextMetrics {
                width: w,
                ascent: size_pt * 0.8,
                height: size_pt * 1.2,
            }
        }
    }

    /// 走**真实链路**（`layout` → `render_key_popups`）产出一个弹窗的绘制指令，并回传盒矩形。
    ///
    /// 屏幕取 400×200、方位左上、偏移 5% → 盒落在 (20, 10)、宽 24 / 高 37.2，
    /// 缓冲 400×200 就够，采样点可以从盒矩形**算**出来而不必手写魔数。
    fn popup_draw(alpha: f32) -> (DrawList, CoreRect) {
        use crate::core::geometry::Size;
        use crate::modules::key_display::layout::layout;
        use crate::modules::key_display::merge::KeyItem;
        use crate::modules::key_display::render::render_key_popups;
        use crate::modules::key_display::settings::{KeyDisplaySettings, Placement};

        let settings = KeyDisplaySettings {
            font_size: 16.0,
            placement: Placement::TopLeft,
            top_offset: 5,
            left_offset: 5,
            popup_width: 20,
            opacity: alpha, // 盒不透明度 = opacity × item.opacity(=1)
            // 出厂背景是半透明 #00000040；本测试验证的是
            // 「盒不透明度缩放背景」，与出厂色无关，固定不透明黑以保判据稳定。
            bg_color: crate::core::color::Argb::new(255, 0, 0, 0),
            ..Default::default()
        };

        let items = vec![KeyItem::new("A", 1.0, true)];
        let mut metrics = PopupMetrics;
        let boxes = layout(&items, &settings, Size { w: 400.0, h: 200.0 }, &mut metrics);
        assert_eq!(boxes.len(), 1, "单条按键必须产出单个弹窗");
        let rect = boxes[0].rect;
        let mut dl = DrawList::new();
        render_key_popups(&boxes, &settings, &mut dl, settings.font_size);
        (dl, rect)
    }

    /// ★ 弹窗**背景**必须跟着不透明度变浅。
    ///
    /// 回归锚点（用户报「不透明度无法调整背景颜色」）：背景曾用 `fill_round_rect` 画，
    /// 而它内部的 `alpha` **恒为 1.0** —— "不透明度"于是只作用到文字与边框，底色始终
    /// 实心。代码上看不出"乘子没传下去"，但像素不会撒谎：α=0.5 的纯黑底在预乘缓冲里
    /// 就该是 α≈127。
    #[test]
    fn key_popup_background_scales_with_opacity() {
        let (full_dl, rect) = popup_draw(1.0);
        let (half_dl, _) = popup_draw(0.5);
        let (zero_dl, _) = popup_draw(0.0);

        // 盒内右下角：离右边 6px、离底边 8px —— 在 6px 圆角以内、碰不到左上角的文字
        // （1px 边框已删）。
        let px = (rect.x + rect.w - 6.0).round() as u32;
        let py = (rect.y + rect.h - 8.0).round() as u32;

        let full = alpha_at(&rasterize_text(&full_dl, 400, 200), 400, px, py);
        assert!(full >= 250, "不透明度 1.0 的底色应当实心，实得 α={full}");

        let half = alpha_at(&rasterize_text(&half_dl, 400, 200), 400, px, py);
        assert!(
            (110..=145).contains(&half),
            "不透明度 0.5 的底色应≈127，实得 α={half}"
        );

        // 对照组：α=0 时整盒都不该落笔 —— 没有它，"底色没画出来"也能让上面两条通过。
        let zero = rasterize_text(&zero_dl, 400, 200);
        assert!(zero.iter().all(|b| *b == 0), "不透明度 0 时不该有任何像素");
    }

    /// ★ 文本块必须在盒内**垂直居中**（用户报「文本偏下、没有垂直居中」）。
    ///
    /// 量**墨迹行**：盒内（避开 1px 边框与 6px 圆角）逐行扫 alpha，取最上/最下行，
    /// 比较上下留白。修复前锚点多加了一个 ascent（PyQt 的基线语义串到了"盒左上角"上），
    /// 字号 16 时上留白 ≈24px、下留白为**负**（字已经压出盒外）—— 差 30px 以上，
    /// 不是"看起来歪一点"。
    #[test]
    fn key_popup_text_is_vertically_centered() {
        let (dl, rect) = popup_draw(1.0);
        let buf = rasterize_text(&dl, 400, 200);

        let x0 = (rect.x + 10.0).round() as u32;
        let x1 = (rect.x + rect.w - 3.0).round() as u32;
        let y0 = (rect.y + 2.0).round() as u32;
        let y1 = (rect.y + rect.h - 2.0).round() as u32;

        let rows: Vec<u32> = (y0..y1)
            .filter(|&y| (x0..x1).any(|x| alpha_at(&buf, 400, x, y) > 40))
            .collect();
        assert!(!rows.is_empty(), "盒内必须真的画出文字，否则本条判据是空的");

        let ink_top = *rows.first().expect("已断言非空");
        let ink_bottom = *rows.last().expect("已断言非空");
        let gap_top = ink_top as f32 - (rect.y + 1.0);
        let gap_bottom = (rect.y + rect.h - 1.0) - ink_bottom as f32;

        // 实测基准：上 1.0px、下 2.2px，差 1.2px —— 这
        // 1.2px 是「A」**字形本身**的墨迹不对称（cap 高 < ascent，盒顶那截是内部行距），
        // 不是居中误差。修复前是上≈24 / 下≈-11.5（差 35px 量级），判据分辨力足够。
        assert!(
            (gap_top - gap_bottom).abs() <= 2.5,
            "上下留白应基本相等（偏下 = 上大下小）：上 {gap_top}、下 {gap_bottom}"
        );
        assert!(
            gap_top >= 1.0 && gap_bottom >= 1.0,
            "文字必须完整落在盒内：上 {gap_top}、下 {gap_bottom}"
        );
    }

    /// ★ 聚光灯（`assets/lua/HoverDot/spotlight.lua`）真的在暗罩里**挖出了洞**。
    ///
    /// 为什么必须验到像素：这个脚本靠一条「外圆正向 + 内圆反向」的环带多边形挖洞，而
    /// `fill_polygon` 走的是 `FillRule::Winding`（非零环绕）—— 两圈**同向**时内圈的环绕数
    /// 是 ±2，照样被填实，洞就没了。此前那版内置实现正是栽在这条上（用户报"鼠标周围并没有
    /// 高亮"，即整屏被压成一块黑）。几何断言看不出这件事，像素看得出来。
    ///
    /// 三条判据合起来把"洞"钉死：
    /// ① 光圈中心**一点墨都没有**（α = 0）；
    /// ② 屏幕四角都被压暗到 `dim`（证明外圆罩满了整屏）；
    /// ③ 透亮像素数 ≈ 光圈面积 πr²（同时证明洞是**圆的**、半径也是对的 —— 若是矩形洞
    /// 同"半径"下面积会大 27%，若外圆没盖满全屏这个数会更大）。
    ///
    /// 实测基准：透亮 11124 px，
    /// 理论 πr² = 11310 px，偏差 **-1.64%**（= 96 边形内接圆比真圆略小 + 抗锯齿边缘像素
    /// 不是严格的 0）。中心 α=0、四角 α=170。
    #[test]
    fn spotlight_lua_punches_a_real_hole_in_the_dim() {
        const W: u32 = 400;
        const H: u32 = 300;
        const CX: f32 = 120.0;
        const CY: f32 = 90.0;
        const R: f32 = 60.0;
        const DIM: u8 = 170;

        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/lua/HoverDot");
        let engine =
            crate::scripting::engine::ScriptingEngine::new(&dir).expect("脚本引擎应能建起来");
        engine
            .load_script("spotlight")
            .expect("assets/lua/HoverDot/spotlight.lua 应能加载");

        // 真实脚本 → 真实 DrawList（与运行时同一条通路，参数即面板 schema）。
        let mut list = DrawList::new();
        crate::scripting::api_draw::set_draw_target(&mut list);
        engine
            .update_env((CX, CY), (CX, CY), 0.0, (W as f32, H as f32), "trail")
            .expect("环境变量应能更新");
        engine
            .call_draw(&std::collections::HashMap::from([
                ("radius".to_string(), serde_json::json!(R)),
                ("dim".to_string(), serde_json::json!(DIM)),
            ]))
            .expect("draw 应能跑通");
        crate::scripting::api_draw::clear_draw_target();

        let buf = rasterize(&list, W, H);

        // ① 光圈中心：全透明。
        assert_eq!(
            alpha_at(&buf, W, CX as u32, CY as u32),
            0,
            "光圈中心必须完全透明（洞没挖出来 ⇒ 整屏被填成一块暗罩）"
        );
        // ② 四角：都被暗罩盖住。
        for (x, y) in [(2u32, 2u32), (W - 3, 2), (2, H - 3), (W - 3, H - 3)] {
            assert_eq!(
                alpha_at(&buf, W, x, y),
                DIM,
                "({x},{y}) 应被压暗到 dim —— 外圆没有罩满屏幕"
            );
        }
        // ③ 透亮区面积 ≈ πr²。容差 8%：环带多边形在两个圆的首点处有一条**重合的接缝边**
        // （角度 0 处），光栅化可能在那条线上的一个像素列留下亚像素误差。
        let clear = (0..(W * H) as usize)
            .filter(|i| buf[i * 4 + 3] == 0)
            .count() as f32;
        let want = std::f32::consts::PI * R * R;
        eprintln!(
            "聚光灯实测：透亮 {clear:.0} px / 理论 πr² {want:.0} px（偏差 {:.2}%），\
             中心 α=0、四角 α={DIM}",
            (clear - want).abs() / want * 100.0
        );
        assert!(
            (clear - want).abs() / want < 0.08,
            "透亮区面积应 ≈ πr²（{want:.0}），实为 {clear:.0}：洞的形状 / 半径不对"
        );
    }

    /// ★★ 像素级验收：**鼠标左/右键必须彼此平行、左在右左**（用户报
    /// "左键和右键应该平行"；原夹具 keymouse_fps 随键鼠混合布局下线，改用 mouse_1）。
    ///
    /// 为什么必须落到像素：几何单测锁的是方案 JSON 的 `at`/`w`，而用户看到的是
    /// **画出来的键帽**。两者之间隔着 `VirtualKeyboardModule::draw` 的整套摆放逻辑
    /// （屏幕矩形、缩放、偏移）——那一段没人替它担保。这里拿真实模块产出真实
    /// `DrawList`、经生产翻译层栅格化，再按 `layout_boxes` 的矩形去**数像素**，两段都验到。
    ///
    /// 判据取每颗键帽**包围盒的中心**，比"有没有墨"强得多：墨有没有是二值的，
    /// 中心坐标才能回答"平行 / 左右次序"。
    #[test]
    fn mouse_board_paints_left_and_right_keys_in_parallel() {
        let mut cfg = crate::core::config::Config::default();
        cfg.virtual_keyboard.enabled = true;
        cfg.virtual_keyboard.layout = "mouse_1".to_string();
        // 本用例按键帽矩形内 alpha>0 像素取形心；桌布会在矩形圆角/缝外也产生像素，
        // 先关掉桌布隔离键盘本体。
        cfg.keyboard_pet.deskmat_enabled = false;
        let mut m = crate::modules::virtual_keyboard::VirtualKeyboardModule::new(&cfg);
        use crate::modules::Module;
        let screen = crate::core::geometry::ScreenRect::FALLBACK;
        m.set_screen(screen);

        // ① 真实模块 → 真实 DrawList → 生产翻译层 → 像素。
        let mut list = DrawList::new();
        m.draw(&mut list, &cfg);
        assert!(!list.cmds().is_empty(), "鼠标板该画出键帽");
        let (w, h) = (screen.w as u32, screen.h as u32);
        let buf = rasterize(&list, w, h);

        // ② 每颗键帽的墨迹中心（在它自己的布局矩形里数"有墨的像素"取质心）。
        let boxes = m.layout_boxes(&cfg.virtual_keyboard);
        let center = |code: crate::core::events::KeyCode| -> (f32, f32) {
            let b = boxes
                .iter()
                .find(|b| b.key.code == code)
                .unwrap_or_else(|| panic!("鼠标板应含 {code:?}"));
            let r = b.rect;
            let (x0, y0) = (r.x.max(0.0) as u32, r.y.max(0.0) as u32);
            let (x1, y1) = (
                r.right().min(w as f32) as u32,
                r.bottom().min(h as f32) as u32,
            );
            let (mut sx, mut sy, mut n) = (0.0f32, 0.0f32, 0u32);
            for y in y0..y1 {
                for x in x0..x1 {
                    if alpha_at(&buf, w, x, y) > 0 {
                        sx += x as f32 + 0.5;
                        sy += y as f32 + 0.5;
                        n += 1;
                    }
                }
            }
            assert!(n > 0, "{code:?} 的矩形里一个像素都没画上");
            (sx / n as f32, sy / n as f32)
        };

        let lmb = center(crate::core::events::KeyCode::MouseLeft);
        let rmb = center(crate::core::events::KeyCode::MouseRight);

        // ③ 判据一：左键 / 右键的中心 y 落在同一条水平线上（彼此平行，容差 1px 取整噪声）。
        assert!(
            (lmb.1 - rmb.1).abs() <= 1.5,
            "左键与右键必须平行：{} vs {}",
            lmb.1,
            rmb.1
        );
        // ④ 判据二：左键在右键**左边**（与物理鼠标同向），且两者确实分开。
        assert!(
            lmb.0 < rmb.0 - 1.0,
            "左键应在右键左侧：左键 x={:.1} vs 右键 x={:.1}",
            lmb.0,
            rmb.0
        );
    }
}

/// ─────────────────────────────────────────────────────────────────────────
/// DPI 错配回归锁（用户反馈「鼠标特效没落在鼠标上，实心圆离鼠标一段距离」）。
///
/// 根因：覆盖层有两套未对齐的 DPI 源——
/// 1. `WorldMap` / 覆盖层 `scale` 用的是 `dpi_scale() = GetDpiForSystem()`（**系统 DPI**，
/// 进程启动时定一次，跨屏不变）；
/// 2. 真正上屏的 `SkiaCanvas` 用 `GetDpiForWindow` / `WM_DPICHANGED` 的**窗口实际 DPI**。
///
/// `translate_offset` 用「系统 DPI 的倒数」把物理光标坐标翻译成逻辑像素交给 canvas，
/// 而 canvas 又按「自己的实际 DPI」把逻辑像素放大回物理像素上屏。两者不等时：
///
/// 上屏物理位置 = 物理光标 × (实际DPI / 系统DPI)
///
/// 即特效整体朝虚拟桌面原点（左上）收缩（actual<system）或外扩（actual>system），
/// 与「应精确落在光标上」偏移。单屏时系统 DPI == 窗口 DPI，故本机无法复现——
/// 必须**人工注入 DPI 分歧**才能用单测锁住。本模块 `RecordingCanvas` 的
/// `dpi_scale()` 即模拟「窗口实际 DPI」，与传入 `translate_offset` 的 `scale=1/系统DPI`
/// 故意设成不同值。
#[cfg(test)]
mod dpi_offset_tests {
    use super::*;
    use crate::core::geometry::Point;
    use crate::runtime::tests_kit::RecordingCanvas;

    /// 模拟 `run_overlay` 的坐标链，返回特效**相对光标的物理偏移**（x, y 各一）。
    ///
    /// `system_dpi` → 覆盖层 `scale = 1/系统DPI`（即 `WorldMap` 那套）；
    /// `actual_dpi` → `RecordingCanvas::dpi_scale()`（即窗口实际 DPI 那套）。
    /// 单屏 `vs=(0,0)` 隔离出**纯 DPI 错配**（vs 平移项在「偏移比」里恒抵消，不影响定责）。
    fn painted_offset_px(
        world_x: f32,
        world_y: f32,
        system_dpi: f32,
        actual_dpi: f32,
    ) -> (f32, f32) {
        let scale = 1.0 / system_dpi;
        let (dx, dy) = (0.0_f32, 0.0_f32); // 单屏：虚拟屏原点在 (0,0)
        let mut dl = DrawList::new();
        // 物理光标坐标（GetCursorPos 返回的就是物理像素）。
        dl.fill_circle(
            Point::new(world_x, world_y),
            12.0,
            Argb::new(255, 255, 0, 0),
        );
        let mut canvas = RecordingCanvas::new(actual_dpi);
        translate_offset(&dl, &mut canvas, scale, dx, dy);
        let (cx, cy, _) = canvas.fill_circles[0];
        // canvas 实际按自身实际 DPI 把逻辑像素放大成物理像素上屏。
        let px = cx * canvas.dpi_scale();
        let py = cy * canvas.dpi_scale();
        (px - world_x, py - world_y)
    }

    /// 守门员（修复后的期望行为）：系统 DPI == 窗口 DPI 时偏移必须为零。
    #[test]
    fn cursor_effect_lands_on_cursor_when_dpi_matches() {
        for &dpi in &[1.0_f32, 1.25, 1.5, 2.0] {
            let (ox, oy) = painted_offset_px(900.0, 540.0, dpi, dpi);
            assert!(
                ox.abs() < 1e-3 && oy.abs() < 1e-3,
                "DPI 一致({dpi})时偏移应为 0，实得 ({ox:.4}, {oy:.4})"
            );
        }
    }

    /// 复现反馈：系统 DPI=1.5（主屏 150%）而窗口跑在 100% 副屏 → actual<system。
    /// 上屏位置 = 物理光标 × (1.0/1.5)，整体朝原点（左上）收缩，正是「实心圆离鼠标一段距离」。
    #[test]
    fn cursor_effect_offsets_when_system_and_window_dpi_differ() {
        let (ox, oy) = painted_offset_px(900.0, 540.0, 1.5, 1.0);
        let expected = 900.0 * (1.0 / 1.5 - 1.0); // ≈ -300px
        assert!(
            (ox - expected).abs() < 1e-2,
            "x 偏移应≈{expected:.1}，实得 {ox:.2}"
        );
        // y 受**同一个** (actual/system) 比例支配，不是"y 特殊"：偏移比与 x 完全一致。
        let expected_y = 540.0 * (1.0 / 1.5 - 1.0); // ≈ -180px
        assert!(
            (oy - expected_y).abs() < 1e-2,
            "y 偏移应≈{expected_y:.1}，实得 {oy:.2}"
        );
        assert!(ox.abs() > 50.0, "应复现明显偏移（>50px），实得 {ox:.2}");
        // 与「鼠标离屏原点越远偏移越大」的反馈一致：更远的点偏移更大。
        let (ox_far, _) = painted_offset_px(1800.0, 540.0, 1.5, 1.0);
        assert!(
            ox_far.abs() > ox.abs(),
            "离原点更远应偏移更大：{ox_far:.2} vs {ox:.2}"
        );
    }

    /// 反向情形：窗口在 200% 屏、系统 DPI=1.0 → actual>system，特效朝「远离原点」方向偏。
    #[test]
    fn cursor_effect_offsets_other_direction_when_window_dpi_higher() {
        let (ox, _) = painted_offset_px(900.0, 540.0, 1.0, 2.0);
        assert!(
            ox > 50.0,
            "actual>system 时应向右下偏（正偏移），实得 {ox:.2}"
        );
    }

}

/// `DrawCmd::Image.nearest` 的接线判据（补丁 100）。
///
/// 像素画（DDNet tee、程序化精灵）放大时必须走最近邻：双线性会把 1px 描边摊成
/// 灰渐变，用户看到的就是"稍微放大一点就特别糊"。这里只锁**接线**——命令里的
/// `nearest` 必须真的被翻译成 `Canvas::draw_image_nearest`，否则补丁静默失效，
/// 表现和"没改"一模一样（这条正是防那个）。
#[cfg(test)]
mod image_sampling_tests {
    use super::*;
    use crate::core::draw::DrawList;
    use crate::core::geometry::Rect;
    use crate::core::image::RgbaBitmap;
    use crate::runtime::tests_kit::RecordingCanvas;
    use std::rc::Rc;

    #[test]
    fn pixel_image_requests_nearest_sampling() {
        let bmp = Rc::new(RgbaBitmap::new(2, 2, vec![200_u8; 16]).expect("2×2"));
        let mut dl = DrawList::new();
        dl.image(Rc::clone(&bmp), Rect::new(0.0, 0.0, 8.0, 8.0), 1.0);
        dl.pixel_image(bmp, Rect::new(16.0, 0.0, 8.0, 8.0), 1.0);

        let mut canvas = RecordingCanvas::new(1.0);
        translate_offset(&dl, &mut canvas, 1.0, 0.0, 0.0);

        assert_eq!(canvas.images, 1, "普通 image 仍走平滑采样");
        assert_eq!(canvas.nearest_images, 1, "pixel_image 必须走最近邻");
    }

    /// 补丁 101：`DrawCmd::Image.angle != 0` 必须翻译成 `Canvas::draw_image_rotated`，
    /// 不是悄悄丢角度（那样脚会全部朝一个方向）。0 角的普通图仍走原两条路径。
    #[test]
    fn rotated_image_requests_rotated_canvas_api() {
        let bmp = Rc::new(RgbaBitmap::new(2, 2, vec![200_u8; 16]).expect("2x2"));
        let mut dl = DrawList::new();
        dl.image(Rc::clone(&bmp), Rect::new(0.0, 0.0, 8.0, 8.0), 1.0);
        dl.image_rotated(bmp, Rect::new(16.0, 0.0, 8.0, 8.0), 1.0, 0.125);

        let mut canvas = RecordingCanvas::new(1.0);
        translate_offset(&dl, &mut canvas, 1.0, 0.0, 0.0);

        assert_eq!(canvas.images, 1, "0 角普通图仍走平滑采样");
        assert_eq!(canvas.rotated_images, 1, "带角度的图必须走旋转贴图 API");
    }

    /// 整数倍放大不该再过 Lanczos：最近邻就是像素级精确，预滤波只会把 1px 描边糊成
    /// 灰边并带光晕。直播 / 浏览器源的默认帧恰好是「包围盒 ×2」，长期命中这条
    /// （2026-12-13 用户实测"浏览器源不够清晰"）。
    #[test]
    fn pixel_art_integer_upscale_bypasses_lanczos() {
        let bmp = RgbaBitmap::new(64, 64, vec![0u8; 64 * 64 * 4]).expect("64x64");
        assert!(!needs_prescale(&bmp, 128, 128), "2x 放大必须直接最近邻");
        assert!(!needs_prescale(&bmp, 192, 192), "3x 放大必须直接最近邻");
        assert!(needs_prescale(&bmp, 96, 96), "1.5x 放大仍需 Lanczos（否则出阶梯）");
        assert!(needs_prescale(&bmp, 90, 90), "1.4x 放大仍需 Lanczos");
        assert!(needs_prescale(&bmp, 32, 32), "缩小仍需 Lanczos（否则描边打散）");
        assert!(!needs_prescale(&bmp, 64, 64), "1:1 不重采样");
        assert!(needs_prescale(&bmp, 128, 96), "纵横倍率不一致时仍需预滤波");
    }

}
