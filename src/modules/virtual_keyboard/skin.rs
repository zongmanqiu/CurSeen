//! 键帽皮肤：style 角色 `.idle/.pressed.image` 显式声明的 PNG 位图（2026-11-24）。
//!
//! ## 声明与放图
//!
//! 风格文件里给角色写图片（角色链继承同 fill：写在父角色 `key` 上全键盘生效）：
//!
//! ```json
//! "roles": { "key": { "idle": { "image": "key.png", "image_slice": [20, 20, 20, 20] } } }
//! ```
//! `image_slice` 四数是 **0..50 的百分比**（左/右占源图宽、上/下占源图高），换不同
//! 分辨率的图效果一致。
//!
//! **放图位置（与风格分家后的目录约定一致，"都在一个位置"）**：
//!
//! ```text
//! assets/VirtualKeyboards/
//!   styles/<id>.style.json      ← 风格声明
//!   styles/<id>/key.png         ← 该风格的皮肤图（同名文件夹，推荐）
//!   styles/key.png              ← 与 style 并排也认（回退）
//! ```
//!
//! 解析规则见 [`resolve_skin_path`]：纯文件名先找同名文件夹、再找 styles 目录；
//! 写了 `\` / `/` 的路径则相对 styles 目录直取。换图 = 改声明里的文件名（同名文件夹
//! 里放几张随意挑），idle/pressed 可用不同图。面板「按键」卡有「皮肤图」下拉。
//!
//! ## 渲染语义
//!
//! - **位图管线（PNG 原生，SVG 由 resvg 光栅化）**：PNG 走现成管线
//!   （`DrawCmd::Image` + `core::image::load_png`）；SVG 按 viewBox 原生尺寸渲染成
//!   非预乘 RGBA（2026-11-24 起，见 `render_svg`）。桌面覆盖层、独立直播窗、
//!   浏览器源三表面同吃（浏览器源的帧来自同一条 DrawList 渲染）。
//! - **合成整键位图，杜绝拼缝**：声明 `image_slice`（`[左,上,右,下]`，0..50 百分比）时，
//!   四边百分比乘源图宽/高得像素切片，九个源窗口按整数像素边界重采样合成一张 `W×H` 位图（`W/H` = 键帽目标像素）——
//!   九块在位图内部是连续像素，不存在独立 blit 的半像素拼缝（曾以"相邻块互叠 0.75px"
//!   修复，但总不透明度 < 1 时重叠区双混色又显形；合成方案对任意透明度都干净）。
//!   未声明切片 = 整图重采样铺满。合成按 `(文件, 切片, W, H)` 缓存，mtime 变化重合成。
//! - **切边百分比是"源图的哪一段"，不是"键帽的哪里"**：角块按 `k = min(W/sw, H/sh)`
//!   等比缩小（四角不变形），所以竖长键（1u×2u）上「上 50%」只占键高 25%——这是
//!   `k` 由**宽度**决定的必然结果，不是错位。想要"切口落在键高一半"就得让角块各向
//!   异性缩放，那会把头/脚拉长，与切边的目的相反。
//! - **两侧之和 = 100%（四边都填 50）是合法且常用的配置，中间带就是"中线拉满"**：
//!   这类对称图（脑袋在两端、肚子在中间）的用法正是"把左右/上下两半各钉在一端、
//!   中间由中线延伸"——宽键上耳朵留在两端、身体拉长，看起来才自然。
//!   ★ 2026-11-28 试过把它改成"整轴铺满"，结果宽键（Caps/Shift/Space）被横向拉成
//!   一条、耳朵糊成横纹（用户当场退回）：**"没有中间带"不等于"不要切边"**。
//!   这种配置只剩两个真问题，都已修：目标尺寸为奇数时两侧分块必须同宽（`slice_bounds`
//!   一律 floor，余数归中间带），以及退化带要在**已合成的邻居之间插值**而不是再采样
//!   源图（`fill_degenerate_gap`）——否则切口两侧半像素错位、描边一粗一细。
//! - **只作用于矩形键帽**：鼠标 poly 零件（机身/左右键/滚轮/侧键）形状千奇百怪，
//!   位图拉伸必然走样——鼠标不吃皮肤（调用方对 poly 键不请求皮肤）。
//! - 皮肤接管底面：不描边、不画侧壁、不填色；**图例文字照画**（文字色仍有效）。
//! - **按下 = 3D 下压，不变色**：下沉量由全局 `settings.press_sink` 决定
//!   （`VkConfig::press_sink_for`），由调用方按真实按住状态驱动、松开即弹；腾出的
//!   区域透明。pressed 显式声明自己的 `image` 则换按下图（视觉），与下沉互不干扰。
//! - 大小跟随「键帽大小」「整体缩放」；透明度跟随全局卡「总不透明度」（渲染层容器级
//!   alpha 对位图指令同样生效）——皮肤不另设这两个旋钮。
//! - 缺图回退矢量绘制，补图后切一次风格（或重启）生效。布局器 HTML 暂不预览皮肤。

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::SystemTime;

use crate::core::color::Rgba;
use crate::core::geometry::Rect;
use crate::core::image::RgbaBitmap;

/// 位图缓存字节上限（与 `runtime::render` 的图片缓存同口径）：几张 4K 皮肤不该把
/// 常驻内存打穿，超限从最旧开始逐出。
const SKIN_CACHE_CAP_BYTES: usize = 32 * 1024 * 1024;
/// 合成缓存字节上限。与解码缓存**同口径**（单一来源：同一常量），超限按最久未用逐出。
/// ★ COMPOSED 曾只有 HashMap 无上限：拖「整体缩放」滑条会不断产生新的 (W,H)
/// 组合，长期调参可无限累积位图（2026-11-25 发版前审查）。
const COMPOSED_CACHE_CAP_BYTES: usize = SKIN_CACHE_CAP_BYTES;

// ★ 原先此处有三个 `#[cfg(test)]` 游离项（历史按压兜底公式）。生产区
// 出现任何 `#[cfg(test)]` 都会让 hygiene_scan 的"测试桩豁免"从该行起跳过整个
// 文件剩余部分（含本文件的 unsafe 位图/光栅化代码），已搬进下方 `mod tests`。

/// 合成缓存键：（路径，九宫格切片，目标宽，目标高，色相角度）。
/// 色相进 key：滑动「整体色相」时每档生成一份着色图，旧档由 LRU 逐出。
type ComposeKey = (PathBuf, Option<[u32; 4]>, u32, u32, i32);

/// **地图切图**缓存键：（路径，源矩形左/上/右/下 ×100 取整，目标宽，目标高，色相，圆角半径 ×100）。
///
/// 源矩形进 key 是必须的：同一张图上每颗键切的是**不同的一块**，不把源矩形计入
/// key 就会所有键共用第一颗键的那块图（表现为「整张键盘都显示同一块地图」）。
///
/// 末尾是圆角半径与多边形指纹：切出来的位图会被裁成**圆角矩形**（矩形键）或
/// **异形轮廓**（鼠标剪影），形状不同 = 成品不同，必须进 key，否则换形状/换圆角
/// 后拿到的是旧形状的缓存。
type MapKey = (PathBuf, [u32; 4], u32, u32, i32, u32, u32);

thread_local! {
    /// 解码缓存（路径 → 整图），mtime 校验。
    static BITMAPS: RefCell<VecDeque<(PathBuf, SkinEntry)>> =
        const { RefCell::new(VecDeque::new()) };
    /// 合成缓存（路径+切片+目标尺寸 → 整键位图），mtime 校验 + LRU。
    static COMPOSED: RefCell<HashMap<ComposeKey, ComposeEntry>> =
        RefCell::new(HashMap::new());
    /// **地图切图**缓存（路径+源矩形+目标尺寸 → 该键的小图），mtime 校验 + LRU。
    static MAP: RefCell<HashMap<MapKey, ComposeEntry>> = RefCell::new(HashMap::new());
    /// MAP 的插入/命中顺序（队首最旧、队尾最新）。
    static MAP_ORDER: RefCell<VecDeque<MapKey>> = const { RefCell::new(VecDeque::new()) };
    /// MAP 当前占用字节数。
    static MAP_BYTES: Cell<usize> = const { Cell::new(0) };
    /// 合成缓存的插入/命中顺序：队首最旧、队尾最新。命中即挪到队尾。
    static COMPOSED_ORDER: RefCell<VecDeque<ComposeKey>> =
        const { RefCell::new(VecDeque::new()) };
    /// COMPOSED 当前占用字节数（缓存命中时也保持不变，只有增删才改）。
    static COMPOSED_BYTES: Cell<usize> = const { Cell::new(0) };
    /// 路径解析缓存（声明 → 实际文件）。随风格重建清空（`clear_resolve_cache`）。
    static RESOLVED: RefCell<HashMap<(String, String), Option<PathBuf>>> =
        RefCell::new(HashMap::new());
}

struct SkinEntry {
    mtime: Option<SystemTime>,
    /// None = 负缓存（当时缺图/解码失败），避免每帧反复撞盘。
    bmp: Option<(Rc<RgbaBitmap>, usize)>,
}

struct ComposeEntry {
    mtime: Option<SystemTime>,
    bmp: Option<Rc<RgbaBitmap>>,
}

/// 一次皮肤绘制的全部指令：调用方逐条 `DrawList::image` 即可（alpha 恒 1.0——
/// 键盘「总不透明度」由容器的 `PushAlpha` 在渲染层统一乘上，皮肤不另设旋钮）。
pub(crate) struct SkinDraw {
    pub parts: Vec<(Rc<RgbaBitmap>, Rect)>,
    /// 按下时整幅图下压的位移（**物理像素**——调用方已按 dpi 换算）；图例文字用同一值同步下压（3D 感）。
    pub shift: f32,
}

/// 清掉路径解析缓存：风格/布局重建（VkConfig 重建）时调用，让"补图后切风格生效"成立。
pub(crate) fn clear_resolve_cache() {
    RESOLVED.with(|c| c.borrow_mut().clear());
}

/// 资产目录变化（热重载）时清**全部**皮肤缓存。
///
/// ★ 同名 PNG 被替换后必须走这里（2026-11-24 用户实测皮肤不刷新）：解码缓存与合成
///   缓存虽有 mtime 校验，但渲染侧 `vk_cfg_cached` 在 settings 不变时复用整份 VkConfig
///   （含已算好的 SkinDraw 位图），`paint()` 根本不会被重调、mtime 检测没机会触发。
///   故资产变化时从上层把三层缓存一并清掉，逼下一帧重新解码合成。
pub(crate) fn clear_all_caches() {
    RESOLVED.with(|c| c.borrow_mut().clear());
    BITMAPS.with(|c| c.borrow_mut().clear());
    clear_composed();
    clear_map();
}

/// 清空合成缓存的三份状态（map / LRU 顺序 / 字节计数）。测试也用它钉住上限。
fn clear_composed() {
    COMPOSED.with(|c| c.borrow_mut().clear());
    COMPOSED_ORDER.with(|c| c.borrow_mut().clear());
    COMPOSED_BYTES.set(0);
}

/// 清空**地图切图**缓存的三份状态。地图图的键数 = 键帽数（上百），比 role 级皮肤图
/// 缓存条目多得多，换图/换布局后必须整体清掉，否则旧块一直占着内存。
fn clear_map() {
    MAP.with(|c| c.borrow_mut().clear());
    MAP_ORDER.with(|c| c.borrow_mut().clear());
    MAP_BYTES.set(0);
}

/// 一条合成条目的字节数（RgbaBitmap 恒 4 字节/像素）。
fn composed_entry_bytes(e: &ComposeEntry) -> usize {
    e.bmp
        .as_ref()
        .map(|b| b.w as usize * b.h as usize * 4)
        .unwrap_or(0)
}

/// 从 map / LRU 队列里摘掉一个 key 并同步扣减字节数。
fn composed_forget(
    key: &ComposeKey,
    map: &mut HashMap<ComposeKey, ComposeEntry>,
    order: &mut VecDeque<ComposeKey>,
) {
    if let Some(e) = map.remove(key) {
        COMPOSED_BYTES.set(
            COMPOSED_BYTES
                .get()
                .saturating_sub(composed_entry_bytes(&e)),
        );
    }
    if let Some(i) = order.iter().position(|k| k == key) {
        let _ = order.remove(i);
    }
}

/// 声明值 → 实际文件路径。规则：
/// ① 含 `\` / `/` 或绝对路径 → 相对 style 目录直取；
/// ② 纯文件名 → 先 `styles/<style_id>/<名>`（同名文件夹），不存在再 `styles/<名>`。
pub(crate) fn resolve_skin_path(style_dir: &Path, style_id: &str, decl: &str) -> Option<PathBuf> {
    let decl = decl.trim();
    if decl.is_empty() {
        return None;
    }
    RESOLVED.with(|c| {
        c.borrow_mut()
            .entry((style_id.to_string(), decl.to_string()))
            .or_insert_with(|| {
                let p = Path::new(decl);
                if decl.contains('\\') || decl.contains('/') || p.is_absolute() {
                    return Some(style_dir.join(p));
                }
                let named = style_dir.join(style_id).join(decl);
                if named.is_file() {
                    Some(named)
                } else {
                    Some(style_dir.join(decl))
                }
            })
            .clone()
    })
}

/// 皮肤绘制计划。`shift` 为按下下沉量（物理像素，`press_sink_for × dpi`），由调用方解析
/// （`VkConfig::press_sink_for`）；0 = 原位（idle 或换按下图）。`hue` 为合成期
/// 色相旋转（全局色相 + 按下色相偏移，2026-11-25 用户拍板：皮肤按下反馈走色相而非
/// 叠色——叠色遮蔽图案），进合成缓存键（见 [`compose_cached`]）。
pub(crate) fn paint(
    path: &Path,
    slice: Option<[f32; 4]>,
    rect: Rect,
    shift: f32,
    hue: f32,
) -> Option<SkinDraw> {
    let asset = load_asset(path)?;
    // 合成目标尺寸 = 键帽矩形的整数像素（Fit::Fill 再缩回浮点矩形，内部连续无拼缝）。
    let w = (rect.w.round() as i32).max(1) as u32;
    let h = (rect.h.round() as i32).max(1) as u32;
    let composed = compose_cached(path, &asset, slice, w, h, hue)?;
    Some(SkinDraw {
        parts: vec![(composed, Rect::new(rect.x, rect.y + shift, rect.w, rect.h))],
        shift,
    })
}

/// **地图切图**绘制计划：从一张整图（虚拟画布）上切出某一块，重采样成键帽大小的位图。
///
/// 与 [`paint`] 的区别：
/// - `paint` 是「一整张图铺满每颗键」（role 级皮肤图，九宫格/整图拉伸）；
/// - 本函数是「**一张图被键帽分割**」（style 级 `tokens.map_image`）：所有键共用一张图，
///   各按自己在布局里的位置取各的一块，合起来是一张被键盘网格裁开的地图。
///
/// `src` 是源图上的矩形（像素，左上角 + 尺寸），由调用方按**最终几何**算出。
/// `radius` 是圆角半径（物理像素）：切出来的矩形位图会被**裁成圆角矩形**
/// （圆角外透明），与矢量键帽的圆角同一口径。
/// `poly` 是异形轮廓（归一化 0..1，相对本键矩形）：给了就把切出来的矩形位图
/// **裁成该形状**（鼠标剪影用），`None` = 整块矩形。
/// `shift` 与 [`paint`] 同口径：按下时整幅图下压。
pub(crate) fn paint_map(
    path: &Path,
    src: MapSrc,
    rect: Rect,
    shift: f32,
    hue: f32,
    radius: f32,
    poly: Option<&[(f32, f32)]>,
) -> Option<SkinDraw> {
    let asset = load_asset(path)?;
    let w = (rect.w.round() as i32).max(1) as u32;
    let h = (rect.h.round() as i32).max(1) as u32;
    let cropped = map_cached(path, &asset, src, w, h, hue, radius, poly)?;
    Some(SkinDraw {
        parts: vec![(cropped, Rect::new(rect.x, rect.y + shift, rect.w, rect.h))],
        shift,
    })
}

/// 地图图的**画布**（物理像素矩形）：键帽在屏幕上的**最终**排布包围盒。
///
/// ★ 2026-11-26 用户第 3 条要求改口径：切图基准从「布局原始 u 坐标（不含 gap）」
///   换成「**最终按键**」——即键帽在屏幕上的实际矩形（含 gap 带来的位移与尺寸）。
///   此前按原始坐标切，拖「键间空隙」时键帽挪了、图块没挪，看起来就是「图在键里
///   被拉变形」；用户明确要求「无论键盘如何调整，以最终按键为准，自动缩放、居中、
///   适应、裁切，并变成按键背景」。现在整张图按 cover 映射到**最终画布**上，
///   每颗键取自己那块 —— 间隔一变，整张图跟着重新分配。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct MapCanvas {
    /// 包围盒左/上（物理像素）。
    pub x: f32,
    pub y: f32,
    /// 包围盒宽/高（物理像素）。
    pub w: f32,
    pub h: f32,
}

impl MapCanvas {
    /// 由若干键帽矩形（物理像素）求并集包围盒；一个都没有 → `None`（没有可切的画布）。
    pub(crate) fn of_rects(rects: impl IntoIterator<Item = Rect>) -> Option<Self> {
        let mut x0 = f32::MAX;
        let mut y0 = f32::MAX;
        let mut x1 = f32::MIN;
        let mut y1 = f32::MIN;
        for r in rects {
            if r.w <= 0.0 || r.h <= 0.0 {
                continue;
            }
            x0 = x0.min(r.x);
            y0 = y0.min(r.y);
            x1 = x1.max(r.x + r.w);
            y1 = y1.max(r.y + r.h);
        }
        if x0 > x1 {
            return None;
        }
        Some(Self {
            x: x0,
            y: y0,
            w: (x1 - x0).max(0.001),
            h: (y1 - y0).max(0.001),
        })
    }
}

/// 按 **cover**（等比铺满、居中裁切）把画布映射到源图上，算出某一块的源矩形。
///
/// - `canvas`：键帽的**最终**包围盒（物理像素）。
/// - `key`：目标键在屏幕上的**最终**矩形（物理像素，左上 + 尺寸）。
/// - `img_w/img_h`：源图像素尺寸。
///
/// 等比缩放：`scale = max(canvas.w/img_w, canvas.h/img_h)`（屏幕 px / 源像素），
/// 保证源图**盖满**画布；再居中，溢出的部分被裁掉。
/// 图与键盘比例不一致时图**不变形**（这是 cover 相对 stretch 的关键好处）。
pub(crate) fn map_src_for_key(
    canvas: MapCanvas,
    key_x: f32,
    key_y: f32,
    key_w: f32,
    key_h: f32,
    img_w: u32,
    img_h: u32,
) -> MapSrc {
    let (iw, ih) = (img_w.max(1) as f32, img_h.max(1) as f32);
    // 等比缩放因子：取两轴较大者 → 源图盖住画布（cover）。
    let scale = (canvas.w / iw).max(canvas.h / ih);
    // 居中偏移（物理像素）：源图比画布多的部分分摊到两侧。
    let off_x = canvas.x + (canvas.w - iw * scale) * 0.5;
    let off_y = canvas.y + (canvas.h - ih * scale) * 0.5;
    // 键在画布里的位置（物理像素）→ 源图像素。
    MapSrc {
        x: (key_x - off_x) / scale,
        y: (key_y - off_y) / scale,
        w: key_w / scale,
        h: key_h / scale,
    }
}

/// 地图切图缓存（源矩形 ×100 取整进 key，避免 12.41% 与 12.42% 各占一份位图）。
/// ★ clippy::too_many_arguments：这些参数就是"切一块图"的全部输入——源图/源矩形/
///   目标尺寸/色相/圆角/轮廓，八个都是独立维度，捆成结构体反而多一层跳转。
#[allow(clippy::too_many_arguments)]
fn map_cached(
    path: &Path,
    full: &Rc<RgbaBitmap>,
    src: MapSrc,
    w: u32,
    h: u32,
    hue: f32,
    radius: f32,
    poly: Option<&[(f32, f32)]>,
) -> Option<Rc<RgbaBitmap>> {
    let hue = hue.clamp(-180.0, 180.0).round();
    let src_key = [
        (src.x * 100.0).round() as i32,
        (src.y * 100.0).round() as i32,
        (src.w * 100.0).round() as i32,
        (src.h * 100.0).round() as i32,
    ];
    // 源矩形必须落在图内且非退化，否则切出来是空白 → 不给绘制计划（回退矢量）。
    if src_key[0] < 0
        || src_key[1] < 0
        || src_key[2] <= 0
        || src_key[3] <= 0
        || src.x + src.w > full.w as f32 + 0.5
        || src.y + src.h > full.h as f32 + 0.5
    {
        return None;
    }
    // 圆角半径与多边形指纹进 key：同一块源图裁成不同形状 = 不同成品。
    let radius_key = (radius.max(0.0) * 100.0).round() as u32;
    let poly_key = poly.map(poly_hash).unwrap_or(0);
    let mtime = std::fs::metadata(path).ok().and_then(|m| m.modified().ok());
    let key: MapKey = (
        path.to_path_buf(),
        [
            src_key[0] as u32,
            src_key[1] as u32,
            src_key[2] as u32,
            src_key[3] as u32,
        ],
        w,
        h,
        hue as i32,
        radius_key,
        poly_key,
    );
    MAP.with(|cell| {
        MAP_ORDER.with(|order_cell| {
            let mut map = cell.borrow_mut();
            let mut order = order_cell.borrow_mut();
            let hit = map.get(&key).and_then(|e| {
                if e.mtime == mtime {
                    e.bmp.clone()
                } else {
                    None
                }
            });
            if let Some(bmp) = hit {
                if let Some(i) = order.iter().position(|k| k == &key) {
                    if let Some(k) = order.remove(i) {
                        order.push_back(k);
                    }
                }
                return Some(bmp);
            }
            if map.contains_key(&key) {
                map_forget(&key, &mut map, &mut order);
            }
            // 从源图那一块重采样成键帽大小。缩小时走面积平均（地图纹理缩小不糊）。
            // ★ 两轴采样都**钳在源块内**：切图与「整图拉伸」的根本差别就在这里——
            //   每颗键只该显示自己那一块。双线性/面积平均在块边界会读到邻块像素，
            //   相邻键之间就出现一条"串色缝"（源块只有几像素宽时尤其明显）。
            let mut composed = if (src.w / w as f32).max(src.h / h as f32) > 2.0 {
                let mut out = RgbaBitmap {
                    w,
                    h,
                    rgba: vec![0u8; (w * h * 4) as usize],
                };
                for dy in 0..h {
                    for dx in 0..w {
                        let fx0 = dx as f32 / w as f32;
                        let fx1 = (dx + 1) as f32 / w as f32;
                        let fy0 = dy as f32 / h as f32;
                        let fy1 = (dy + 1) as f32 / h as f32;
                        let (u0, u1) = src.span_x(fx0, fx1);
                        let (v0, v1) = src.span_y(fy0, fy1);
                        let px = avg_sample(full, u0, u1, v0, v1);
                        let idx = ((dy * w + dx) * 4) as usize;
                        out.rgba[idx..idx + 4].copy_from_slice(&px);
                    }
                }
                out
            } else {
                resample_in(full, src, w, h)
            };
            // 异形轮廓（鼠标剪影）：把切出来的矩形裁成该形状——轮廓外的像素置透明。
            // 在**目标像素**上判定（不是源图坐标），边缘与位图像素对齐、不出锯齿边。
            if let Some(p) = poly {
                mask_by_poly(&mut composed, p);
            }
            // 圆角：把切出来的矩形裁成圆角矩形——圆角外的像素置透明，
            // 边缘 1px 抗锯齿（与矢量键帽的圆角矩形同一口径）。
            // 异形件按自己的轮廓走，不再叠圆角（轮廓已是形状）。
            if poly.is_none() && radius > 0.0 {
                mask_by_round_rect(&mut composed, radius);
            }
            if hue != 0.0 {
                for px in composed.rgba.chunks_exact_mut(4) {
                    if px[3] == 0 {
                        continue;
                    }
                    let c = Rgba::from_array([px[0], px[1], px[2], px[3]]).rotate_hue(hue);
                    let out = c.to_array();
                    px.copy_from_slice(&out);
                }
            }
            let composed_rc = Rc::new(composed);
            let incoming = composed_rc.w as usize * composed_rc.h as usize * 4;
            let mut total = MAP_BYTES.get();
            while !order.is_empty() && total.saturating_add(incoming) > COMPOSED_CACHE_CAP_BYTES {
                if let Some(old) = order.pop_front() {
                    if let Some(e) = map.remove(&old) {
                        total = total.saturating_sub(composed_entry_bytes(&e));
                    }
                }
            }
            map.insert(
                key.clone(),
                ComposeEntry {
                    mtime,
                    bmp: Some(composed_rc.clone()),
                },
            );
            order.push_back(key);
            MAP_BYTES.set(total.saturating_add(incoming));
            Some(composed_rc)
        })
    })
}

/// 多边形顶点的指纹（FNV-1a 32 位）：进缓存键，相同形状共用一份成品位图。
fn poly_hash(poly: &[(f32, f32)]) -> u32 {
    let mut h: u32 = 0x811c9dc5;
    for (nx, ny) in poly {
        let bx = (nx * 1000.0).round() as i32;
        let by = (ny * 1000.0).round() as i32;
        for b in bx.to_le_bytes().iter().chain(by.to_le_bytes().iter()) {
            h ^= *b as u32;
            h = h.wrapping_mul(0x01000193);
        }
    }
    h
}

/// 把位图裁成多边形形状：轮廓外的像素 alpha 置 0（轮廓内保留原像素）。
///
/// 判定用**奇偶规则**（ray casting）：从像素中心向 +x 方向发射线，数与多边形边的
/// 交点个数，奇数在内部。顶点坐标是归一化 0..1（相对位图），先乘 w/h 还原到像素空间。
fn mask_by_poly(bmp: &mut RgbaBitmap, poly: &[(f32, f32)]) {
    if poly.len() < 3 {
        return;
    }
    let pts: Vec<(f32, f32)> = poly
        .iter()
        .map(|(nx, ny)| (nx * bmp.w as f32, ny * bmp.h as f32))
        .collect();
    for y in 0..bmp.h {
        let py = y as f32 + 0.5;
        let mut xs: Vec<f32> = Vec::new();
        for i in 0..pts.len() {
            let (x1, y1) = pts[i];
            let (x2, y2) = pts[(i + 1) % pts.len()];
            // 半开区间 [y1, y2)：避免顶点被两条边各算一次。
            if (y1 <= py && py < y2) || (y2 <= py && py < y1) {
                let t = (py - y1) / (y2 - y1);
                xs.push(x1 + t * (x2 - x1));
            }
        }
        xs.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let row = (y * bmp.w) as usize;
        for x in 0..bmp.w {
            let px = x as f32 + 0.5;
            // 奇偶 = **左边**交点个数的奇偶（xs 已排序）。旧写法成对遍历、不匹配就 `i += 1`，
            // 配对被自己的 `i += 1` 打乱，于是第 2 段「外」区间被当成「内」翻转——一行只要有
            // 4 个交点（凹口、滚轮槽）就必然算错，槽里照样铺上图。
            // 2026-11-26 用户实测 mouse_2/3「连凹陷部分也有图片内容」，判据见
            // `mask_by_poly_keeps_concave_notch_outside`（官方 mouse_3 机身顶点）。
            if xs.partition_point(|cx| *cx < px) % 2 == 0 {
                bmp.rgba[(row + x as usize) * 4 + 3] = 0;
            }
        }
    }
}

/// 把位图裁成**圆角矩形**：圆角外的像素 alpha 归 0，边缘 1px 抗锯齿。
///
/// ★ 2026-11-26 用户第 4 条：地图图风格也要有圆角（此前位图接管键帽底面时圆角
///   一律退场，切出来的是死方块）。这里按**圆角矩形的有符号距离**算覆盖率：
///   圆角内 1.0、圆角外 0.0、边界上 0.5（半透明）——与矢量键帽的圆角同一口径。
///
/// 判定在**目标像素**上做（不是源图坐标）：位图尺寸 = 键帽矩形尺寸，圆角半径
/// 直接用物理像素，边缘与位图像素对齐、不出锯齿毛边。
fn mask_by_round_rect(bmp: &mut RgbaBitmap, radius: f32) {
    let hw = bmp.w as f32 * 0.5;
    let hh = bmp.h as f32 * 0.5;
    // 半径上限 = 短边一半（再大就退化成胶囊形）。
    let r = radius.min(hw).min(hh);
    if r <= 0.0 {
        return;
    }
    for y in 0..bmp.h {
        let py = y as f32 + 0.5 - hh;
        for x in 0..bmp.w {
            let px = x as f32 + 0.5 - hw;
            // 圆角矩形 SDF：q = |p| - (half - r)；d = length(max(q,0)) + min(max(q.x,q.y),0) - r
            let qx = px.abs() - (hw - r);
            let qy = py.abs() - (hh - r);
            let outside = (qx.max(0.0) * qx.max(0.0) + qy.max(0.0) * qy.max(0.0)).sqrt();
            let inside = qx.max(qy).min(0.0);
            let d = outside + inside - r;
            // 覆盖率：边界像素取半透明（1px 抗锯齿）。
            let cov = (0.5 - d).clamp(0.0, 1.0);
            if cov >= 1.0 {
                continue;
            }
            let i = ((y * bmp.w + x) * 4) as usize;
            let a = bmp.rgba[i + 3] as f32;
            bmp.rgba[i + 3] = (a * cov).round() as u8;
        }
    }
}

/// 从 MAP 缓存里移除一个条目（mtime 变化时先删旧条目，避免旧位图被永久钉住）。
fn map_forget(key: &MapKey, map: &mut HashMap<MapKey, ComposeEntry>, order: &mut VecDeque<MapKey>) {
    if let Some(e) = map.remove(key) {
        MAP_BYTES.set(MAP_BYTES.get().saturating_sub(composed_entry_bytes(&e)));
    }
    if let Some(i) = order.iter().position(|k| k == key) {
        order.remove(i);
    }
}

/// 取地图图的解码结果（供调用方读源图尺寸以算切图矩形）。
///
/// 只暴露**尺寸**与路径解析，不把像素交给外面：切图由 [`paint_map`] 内部完成，
/// 免得调用方各自实现一遍重采样。
pub(crate) fn load_asset_for_map(path: &Path) -> Option<Rc<RgbaBitmap>> {
    load_asset(path)
}

/// 解码整图（mtime 校验 + 负缓存）。按扩展名分派：`.svg` → resvg 按 viewBox 原生尺寸
/// 渲染；其余走 PNG 解码。解码后的源图尺寸是 `image_slice` 百分比的换算基准。
fn load_asset(path: &Path) -> Option<Rc<RgbaBitmap>> {
    let mtime = std::fs::metadata(path).ok().and_then(|m| m.modified().ok());
    BITMAPS.with(|cell| {
        let mut q = cell.borrow_mut();
        if let Some(i) = q.iter().position(|(k, _)| k == path) {
            let e = &q[i].1;
            if e.mtime == mtime {
                return e.bmp.as_ref().map(|(b, _)| b.clone());
            }
            q.remove(i); // mtime 变了：丢弃旧条目，走下面的重解码
        }
        let decoded = if path
            .extension()
            .and_then(|x| x.to_str())
            .map(|x| x.eq_ignore_ascii_case("svg"))
            .unwrap_or(false)
        {
            render_svg(path).map(|b| {
                let bytes = b.w as usize * b.h as usize * 4;
                (Rc::new(b), bytes)
            })
        } else {
            crate::core::image::load_png(path).map(|b| {
                let bytes = b.w as usize * b.h as usize * 4;
                (Rc::new(b), bytes)
            })
        };
        let incoming = decoded.as_ref().map(|(_, n)| *n).unwrap_or(0);
        let mut total: usize = q
            .iter()
            .map(|(_, e)| e.bmp.as_ref().map(|(_, n)| *n).unwrap_or(0))
            .sum();
        while !q.is_empty() && total + incoming > SKIN_CACHE_CAP_BYTES {
            if let Some((_, e)) = q.remove(0) {
                total -= e.bmp.as_ref().map(|(_, n)| *n).unwrap_or(0);
            }
        }
        q.push_back((
            path.to_path_buf(),
            SkinEntry {
                mtime,
                bmp: decoded.clone(),
            },
        ));
        decoded.map(|(b, _)| b)
    })
}

/// 百分比切片（0..50）→ 源图像素：左/右按源图宽、上/下按源图高。抽成纯函数便于单测。
fn slice_pct_to_px(pct: [f32; 4], sw: u32, sh: u32) -> [f32; 4] {
    [
        pct[0] / 100.0 * sw as f32,
        pct[1] / 100.0 * sh as f32,
        pct[2] / 100.0 * sw as f32,
        pct[3] / 100.0 * sh as f32,
    ]
}

/// 合成整键位图（按 (路径, 切片百分比×100, W, H, mtime) 缓存）。百分比非法 → None
/// （回退整图重采样）。切片入参是 **0..50 百分比**；换算成像素后才交给 [`compose_windows`]。
fn compose_cached(
    path: &Path,
    full: &Rc<RgbaBitmap>,
    slice: Option<[f32; 4]>,
    w: u32,
    h: u32,
    hue: f32,
) -> Option<Rc<RgbaBitmap>> {
    // 与面板滑条同口径：整数度、一圈内。0 = 原图，完全走旧路径。
    let hue = hue.clamp(-180.0, 180.0).round();
    // 百分比保留到 0.01%（×100 取整），既做缓存 key 也避免 12.4% / 12.5% 撞同一份合成图。
    let slice_key = slice.map(|s| {
        [
            (s[0] * 100.0).round() as u32,
            (s[1] * 100.0).round() as u32,
            (s[2] * 100.0).round() as u32,
            (s[3] * 100.0).round() as u32,
        ]
    });
    let mtime = std::fs::metadata(path).ok().and_then(|m| m.modified().ok());
    let key = (path.to_path_buf(), slice_key, w, h, hue as i32);
    COMPOSED.with(|cell| {
        COMPOSED_ORDER.with(|order_cell| {
            let mut map = cell.borrow_mut();
            let mut order = order_cell.borrow_mut();
            // 命中且 mtime 一致 → 提到 LRU 队尾再返回（不重新分配位图）。
            let hit = map.get(&key).and_then(|e| {
                if e.mtime == mtime {
                    e.bmp.clone()
                } else {
                    None
                }
            });
            if let Some(bmp) = hit {
                if let Some(i) = order.iter().position(|k| k == &key) {
                    if let Some(k) = order.remove(i) {
                        order.push_back(k);
                    }
                }
                return Some(bmp);
            }
            // ★ mtime 变了必须先删旧条目（2026-11-24 审查 BUG-2）：缓存 key 不含
            //   mtime，若直接 `entry(key).or_insert_with`，key 已存在 → 闭包不执行 →
            //   返回旧位图，刚合成的新图被丢弃，且旧 mtime 永不更新 → 此后每帧重复
            //   合成却仍显示旧皮肤。对照 load_asset 的同款处理（先 remove 再插）。
            if map.contains_key(&key) {
                composed_forget(&key, &mut map, &mut order);
            }
            let composed = slice
                .and_then(|s| {
                    let (sw, sh) = (full.w as f32, full.h as f32);
                    // 百分比 → 源图像素：左/右按宽、上/下按高。与图片分辨率无关。
                    let px = slice_pct_to_px(s, full.w, full.h);
                    let (l, t, r, b) = (px[0], px[1], px[2], px[3]);
                    if l + r > sw || t + b > sh || l < 0.0 || t < 0.0 {
                        return None; // 切片非法（百分比越界）→ 回退整图重采样
                    }
                    Some(compose_windows(full, px, w, h))
                })
                .unwrap_or_else(|| resample(full, 0.0, 0.0, full.w as f32, full.h as f32, w, h));
            // 整体色相：在合成后的整键位图上逐像素旋转，PNG/SVG 走同一条路径
            // （SVG 已由 render_svg 栅格化成 RGBA）。alpha 不变，透明像素跳过。
            let mut composed = composed;
            if hue != 0.0 {
                for px in composed.rgba.chunks_exact_mut(4) {
                    if px[3] == 0 {
                        continue;
                    }
                    let c = Rgba::from_array([px[0], px[1], px[2], px[3]]).rotate_hue(hue);
                    let out = c.to_array();
                    px.copy_from_slice(&out);
                }
            }
            let composed_rc = Rc::new(composed);
            let incoming = composed_rc.w as usize * composed_rc.h as usize * 4;
            // LRU 逐出：与 BITMAPS 同口径——超限从最旧开始踢，新条目即使自己超过
            // 上限也保留（否则反复重合成同一张超大图）。
            let mut total = COMPOSED_BYTES.get();
            while !order.is_empty() && total.saturating_add(incoming) > COMPOSED_CACHE_CAP_BYTES {
                if let Some(old) = order.pop_front() {
                    if let Some(e) = map.remove(&old) {
                        total = total.saturating_sub(composed_entry_bytes(&e));
                    }
                }
            }
            map.insert(
                key.clone(),
                ComposeEntry {
                    mtime,
                    bmp: Some(composed_rc.clone()),
                },
            );
            order.push_back(key);
            COMPOSED_BYTES.set(total.saturating_add(incoming));
            Some(composed_rc)
        })
    })
}

/// 切片 → 3×3 重采样合成（**内部函数：slice 是源图像素**，百分比由 [`compose_cached`]
/// 换算后传入）。2026-11-24 修正：**行优先**窗口顺序与行列映射严格一致——
/// 旧实现返回“角×4→边×4→中心”的顺序却被按行优先取位，每个窗口画到错误的位置，
/// 整键完全走样）。
///
/// 切片边界按 `k = min(W/sw, H/sh)` 取整到**整数像素**，相邻窗口共享整像素边界 →
/// 位图内部连续无拼缝；缩小超过 2× 的窗口用**面积平均**（照片/纹理缩略不糊），
/// 其余双线性。采样在整图上做（越窗自然读到邻居内容，源连续 → 边界两侧一致）。
fn compose_windows(full: &RgbaBitmap, slice: [f32; 4], w: u32, h: u32) -> RgbaBitmap {
    let (sw, sh) = (full.w as f32, full.h as f32);
    let (l, t, r, b) = (slice[0], slice[1], slice[2], slice[3]);
    let k = (w as f32 / sw).min(h as f32 / sh);
    // 边块宽度一律 **floor**，两侧严格同宽（奇数目标尺寸时多出来的那 1px 归中间带）。
    // ★ 旧实现是 `[0, round(l*k), w - round(r*k), w]`：139px 宽 + 四边 50% 时得到
    //   `[0, 70, 69, 139]`——中间窗口宽度为负被整块跳过，第 69 列先被左块写、再被右块
    //   覆盖，两块内容取自源图相距约 5px 的两处，屏幕上就是一条 1px 竖缝（用户 2026-11-28
    //   第二次报的"奇数/偶数不好分"）。取 floor 后 = 69 / 1 / 69，左右同宽同缩放。
    // 整数边界（列/行各 4 条，相邻共享）。几何规则见 `slice_bounds`——判据直接测它，
    // 生产也只用它，避免"测试测了一份几何、产品跑的是另一份"。
    let (xs, ys) = slice_bounds(slice, k, w, h);
    let ssx = [0.0f32, l, sw - r, sw];
    let ssy = [0.0f32, t, sh - b, sh];
    let mut out = RgbaBitmap {
        w,
        h,
        rgba: vec![0u8; (w * h * 4) as usize],
    };
    for row in 0..3 {
        for col in 0..3 {
            let dx0 = xs[col].max(0);
            let dx1 = xs[col + 1].min(w as i32);
            let dy0 = ys[row].max(0);
            let dy1 = ys[row + 1].min(h as i32);
            if dx1 <= dx0 || dy1 <= dy0 {
                continue;
            }
            let sx0 = ssx[col];
            let sx1 = ssx[col + 1];
            let sy0 = ssy[row];
            let sy1 = ssy[row + 1];
            let dsw = (dx1 - dx0) as f32;
            let dsh = (dy1 - dy0) as f32;
            // 水平/垂直各自的缩放比（源窗口尺寸 / 目标窗口尺寸）。二维窗口宽高比
            // 未必一致（切片四边不等、宽键的上下边块尤其明显），两轴必须各算各的。
            let shrink_x = (sx1 - sx0) / dsw;
            let shrink_y = (sy1 - sy0) / dsh;
            for dy in dy0..dy1 {
                for dx in dx0..dx1 {
                    let px = if shrink_x.max(shrink_y) > 2.0 {
                        // 面积平均：目标像素对应源小区间的均值（缩小不糊）。
                        // ★ 垂直区间必须用 shrink_y，不能复用 shrink_x —— 旧实现两轴都用
                        //   shrink_x，边块（水平拉伸、垂直缩小）垂直采样错位 → 边框出现断层。
                        let u0 = sx0 + (dx - dx0) as f32 * shrink_x;
                        let u1 = sx0 + (dx + 1 - dx0) as f32 * shrink_x;
                        let v0 = sy0 + (dy - dy0) as f32 * shrink_y;
                        let v1 = sy0 + (dy + 1 - dy0) as f32 * shrink_y;
                        avg_sample(full, u0, u1, v0, v1)
                    } else {
                        // 双线性：目标像素**中心**落到源块中心口径。源块覆盖的连续区间是
                        // `[sx0-0.5, sx1-0.5]`（像素 i 的中心在 i），目标像素 dx 的中心在
                        // `dx+0.5` ⇒ 源坐标 = `sx0-0.5 + (dx-dx0+0.5)*shrink`。
                        // ★ 旧实现取 `sx0 + (dx-dx0)*shrink`，那是块的**左边缘**，与上面
                        //   面积平均分支的口径差 `0.5*(shrink-1)` 源像素：相邻窗口 shrink
                        //   不同时（宽键的水平边块、1u×2u 竖键的上下边块），切口两侧各偏
                        //   半像素，放大后就是一条 1px 台阶（2026-11-28 修）。
                        //   四边都 50 时中间带 shrink_y = 0，这里正好取到切口两侧各半行，
                        //   与角块那一行（面积平均）更接近，切口也更平。
                        let u = sx0 - 0.5 + ((dx - dx0) as f32 + 0.5) * shrink_x;
                        let v = sy0 - 0.5 + ((dy - dy0) as f32 + 0.5) * shrink_y;
                        sample_bilinear(full, u, v)
                    };
                    let idx = ((dy as u32 * w + dx as u32) * 4) as usize;
                    out.rgba[idx..idx + 4].copy_from_slice(&px);
                }
            }
        }
    }
    // ★ 退化带（两侧之和吃满该轴 ⇒ 源窗口没有面积）不能"再采样"：源上没有宽度/高度，
    //   采到的永远是同一行（列）；而相邻块是按 4~5 行做面积平均的，切口处描边一粗一细、
    //   内容整体偏半个像素——正是用户两次报的"轻微错位"。改为在**已合成**的两个邻居
    //   之间线性插值，切口两侧严格连续（2026-11-28 第二次修）。
    fill_degenerate_gap(&mut out, xs, ssx, ys, ssy);
    out
}

/// 一边的整数宽度（源像素 × k，向下取整）。
///
/// ★ 一律 floor、不 round：目标尺寸是奇数时（139px 宽 + 50% 切边 → 69.5），
///   round 会让两侧变成 70 / 69，中间窗口宽度变负数被跳过，第 69 列被左右各写一次
///   → 屏幕上一条 1px 竖缝、两边还不对称。floor 让两侧严格同宽，余数 1px 归中间带。
fn edge_px(slice_px: f32, k: f32, limit: i32) -> i32 {
    let v = (slice_px * k).floor();
    if !v.is_finite() || v <= 0.0 {
        0
    } else {
        (v as i32).min(limit.max(0))
    }
}

/// 3×3 的整数边界（列 / 行各 4 条，相邻共享）。
///
/// **生产与判据共用这一份**：几何规则一旦回退成"两侧各自 round"，奇数尺寸就会
/// 出现中间窗口宽度为负（被跳过）+ 某一列被两块各写一次，屏幕上是 1px 竖缝。
fn slice_bounds(slice: [f32; 4], k: f32, w: u32, h: u32) -> ([i32; 4], [i32; 4]) {
    let dl = edge_px(slice[0], k, w as i32);
    let dr = edge_px(slice[2], k, w as i32 - dl);
    let dt = edge_px(slice[1], k, h as i32);
    let db = edge_px(slice[3], k, h as i32 - dt);
    (
        [0, dl, w as i32 - dr, w as i32],
        [0, dt, h as i32 - db, h as i32],
    )
}

/// 补退化带：某轴源窗口没有面积时，该轴上的目标带在源图上不存在对应像素。
///
/// 做法是拿**已经合成好**的两侧邻居做线性插值（先列后行：行插值会用到补好的中间列）。
/// 这样切口两侧的颜色、描边宽度、横向位置都与邻居逐像素连续，不会出现 1px 台阶；
/// 中间带变成两端颜色之间的缓坡，而不是把源图某一行原样拉满。
fn fill_degenerate_gap(
    out: &mut RgbaBitmap,
    xs: [i32; 4],
    ssx: [f32; 4],
    ys: [i32; 4],
    ssy: [f32; 4],
) {
    let (w, h) = (out.w as i32, out.h as i32);
    // 先列：中间列（源宽为 0）用左右两列插值，覆盖所有行。
    if ssx[2] - ssx[1] < 0.5 && xs[2] > xs[1] {
        blend_band(out, xs[1], xs[2], w, Axis::X);
    }
    // 再行：中间行用上下两行插值，覆盖所有列（含刚补好的中间列）。
    if ssy[2] - ssy[1] < 0.5 && ys[2] > ys[1] {
        blend_band(out, ys[1], ys[2], h, Axis::Y);
    }
}

#[derive(Clone, Copy)]
enum Axis {
    X,
    Y,
}

/// 用 `[from, to)` 带两侧的邻居像素线性插值填满这段带。邻居缺失（带贴着边）时
/// 退化成复制另一侧——仍然连续。
fn blend_band(out: &mut RgbaBitmap, from: i32, to: i32, limit: i32, axis: Axis) {
    let (w, h) = (out.w as i32, out.h as i32);
    let n = (to - from) as f32;
    if n <= 0.0 {
        return;
    }
    let lo = from - 1; // 左/上邻居
    let hi = to; // 右/下邻居
    let has_lo = lo >= 0;
    let has_hi = hi < limit;
    if !has_lo && !has_hi {
        return;
    }
    let px = |out: &RgbaBitmap, x: i32, y: i32| -> [f32; 4] {
        let i = ((y * w + x) * 4) as usize;
        [
            out.rgba[i] as f32,
            out.rgba[i + 1] as f32,
            out.rgba[i + 2] as f32,
            out.rgba[i + 3] as f32,
        ]
    };
    for i in from..to {
        // 0.5 的偏移：让首末两颗与各自邻居相差 1/(2n)，而不是直接等于邻居
        // （否则带的两端会各出现一行/一列"复制"痕迹）。
        let t = (i - from) as f32 + 0.5;
        for j in 0..(if matches!(axis, Axis::X) { h } else { w }) {
            let (x, y) = match axis {
                Axis::X => (i, j),
                Axis::Y => (j, i),
            };
            let (xl, yl) = match axis {
                Axis::X => (lo, j),
                Axis::Y => (j, lo),
            };
            let (xh, yh) = match axis {
                Axis::X => (hi, j),
                Axis::Y => (j, hi),
            };
            let c = match (has_lo, has_hi) {
                (true, true) => {
                    let a = px(out, xl, yl);
                    let b = px(out, xh, yh);
                    let f = t / n;
                    [
                        a[0] + (b[0] - a[0]) * f,
                        a[1] + (b[1] - a[1]) * f,
                        a[2] + (b[2] - a[2]) * f,
                        a[3] + (b[3] - a[3]) * f,
                    ]
                }
                (true, false) => px(out, xl, yl),
                (false, true) => px(out, xh, yh),
                (false, false) => continue,
            };
            let idx = ((y * w + x) * 4) as usize;
            for (ch, v) in c.iter().enumerate() {
                out.rgba[idx + ch] = v.clamp(0.0, 255.0) as u8;
            }
        }
    }
}

/// 源区间 `[u0,u1)×[v0,v1)` 的均值颜色（区间钳到图内；用于缩小抗闪）。
fn avg_sample(bmp: &RgbaBitmap, u0: f32, u1: f32, v0: f32, v1: f32) -> [u8; 4] {
    let (iw, ih) = (bmp.w as i32, bmp.h as i32);
    let x0 = (u0.floor().max(0.0) as i32).min(iw - 1);
    let x1 = (u1.ceil().max(1.0) as i32).min(iw);
    let y0 = (v0.floor().max(0.0) as i32).min(ih - 1);
    let y1 = (v1.ceil().max(1.0) as i32).min(ih);
    let (mut acc, mut n) = ([0f64; 4], 0u64);
    for py in y0..y1 {
        for px in x0..x1 {
            let idx = ((py.max(0) as u32 * bmp.w + px.max(0) as u32) * 4) as usize;
            for (ch, slot) in acc.iter_mut().enumerate() {
                *slot += bmp.rgba[idx + ch] as f64;
            }
            n += 1;
        }
    }
    if n == 0 {
        // 空区间：取区间**中心**而不是左下角。旧实现取 `(u0, v0)` = 块的边缘，
        // 与「目标像素中心 → 源块中心」的口径差半个块宽——退化带上就是那半像素偏移。
        return sample_bilinear(bmp, (u0 + u1) * 0.5, (v0 + v1) * 0.5);
    }
    let mut out = [0u8; 4];
    for ch in 0..4 {
        out[ch] = (acc[ch] / n as f64).round().clamp(0.0, 255.0) as u8;
    }
    out
}

/// 源图上一块矩形区域（像素）：左上角 + 尺寸（含采样钳制方法）。
///
/// 切图的所有采样都要**钳在这块里**——每颗键只显示自己那一块，
/// 不许渗进邻块（别的键）的像素。
///
/// ★ 坐标口径：与既有 `resample` 一致——**像素 i 的中心就在 i**（`sample_bilinear`
///   按 `floor(x)` 取像素、`fx = x - floor(x)` 插值，隐含的就是这个约定）。
///   块覆盖的像素索引是 `x_lo = floor(x)` … `x_hi = ceil(x + w) - 1`。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct MapSrc {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl MapSrc {
    /// 本块覆盖的像素索引范围（闭区间）：`x_lo..x_hi`。
    fn x_bounds(&self) -> (f32, f32) {
        (self.x.floor(), (self.x + self.w).ceil() - 1.0)
    }

    fn y_bounds(&self) -> (f32, f32) {
        (self.y.floor(), (self.y + self.h).ceil() - 1.0)
    }

    /// 目标像素（块内归一化位置 `fx` ∈ 0..1）对应的**源采样位置**，钳在块内。
    ///
    /// 钳制是「切图」与「整图拉伸」的根本差别：整图拉伸允许双线性跨过边界去读邻块
    /// （那正是想要的插值），切图不行——邻块是**别的键**的内容，渗进来就是串色缝。
    fn pos_x(&self, fx: f32) -> f32 {
        let (lo, hi) = self.x_bounds();
        (self.x + fx * self.w).clamp(lo, hi)
    }

    fn pos_y(&self, fy: f32) -> f32 {
        let (lo, hi) = self.y_bounds();
        (self.y + fy * self.h).clamp(lo, hi)
    }

    /// 目标像素（块内区间 `fx0..fx1`）对应的**源区间**（面积平均采样用），钳在块内。
    ///
    /// 上界放到 `hi + 1`：平均采样按 `floor(u0)..ceil(u1)` 取像素，
    /// 要只吃块内像素就得让 `ceil(u1) ≤ hi + 1`。
    fn span_x(&self, fx0: f32, fx1: f32) -> (f32, f32) {
        let (lo, hi) = self.x_bounds();
        (
            (self.x + fx0 * self.w).clamp(lo, hi),
            (self.x + fx1 * self.w).clamp(lo, hi + 1.0),
        )
    }

    fn span_y(&self, fy0: f32, fy1: f32) -> (f32, f32) {
        let (lo, hi) = self.y_bounds();
        (
            (self.y + fy0 * self.h).clamp(lo, hi),
            (self.y + fy1 * self.h).clamp(lo, hi + 1.0),
        )
    }
}

/// 整图上的双线性采样（越界钳制到图缘）。
fn sample_bilinear(bmp: &RgbaBitmap, x: f32, y: f32) -> [u8; 4] {
    let (iw, ih) = (bmp.w as i32, bmp.h as i32);
    let x0 = x.floor().max(0.0) as i32;
    let y0 = y.floor().max(0.0) as i32;
    let x1 = (x0 + 1).min(iw - 1);
    let y1 = (y0 + 1).min(ih - 1);
    let fx = (x - x0 as f32).clamp(0.0, 1.0);
    let fy = (y - y0 as f32).clamp(0.0, 1.0);
    let at = |px: i32, py: i32| -> [u8; 4] {
        let idx = ((py.max(0) as u32 * bmp.w + px.max(0) as u32) * 4) as usize;
        [
            bmp.rgba[idx],
            bmp.rgba[idx + 1],
            bmp.rgba[idx + 2],
            bmp.rgba[idx + 3],
        ]
    };
    let (p00, p10, p01, p11) = (at(x0, y0), at(x1, y0), at(x0, y1), at(x1, y1));
    let mut out = [0u8; 4];
    for ch in 0..4 {
        let top = p00[ch] as f32 * (1.0 - fx) + p10[ch] as f32 * fx;
        let bot = p01[ch] as f32 * (1.0 - fx) + p11[ch] as f32 * fx;
        out[ch] = (top * (1.0 - fy) + bot * fy).round().clamp(0.0, 255.0) as u8;
    }
    out
}

/// 简单重采样：整图 → `W×H`（无切片时的整图铺满路径）。
fn resample(full: &RgbaBitmap, sx: f32, sy: f32, sw: f32, sh: f32, w: u32, h: u32) -> RgbaBitmap {
    let mut out = RgbaBitmap {
        w,
        h,
        rgba: vec![0u8; (w * h * 4) as usize],
    };
    for dy in 0..h {
        for dx in 0..w {
            let px = sx + (dx as f32 + 0.5) * sw / w as f32 - 0.5;
            let py = sy + (dy as f32 + 0.5) * sh / h as f32 - 0.5;
            let v = sample_bilinear(full, px, py);
            let idx = ((dy * w + dx) * 4) as usize;
            out.rgba[idx..idx + 4].copy_from_slice(&v);
        }
    }
    out
}

/// 重采样一块源区域 → `W×H`，**采样坐标钳在源块内**（地图切图用）。
///
/// 与 [`resample`] 的唯一差别就是钳制：`resample` 允许双线性跨过源块边界去读邻块
/// （整图拉伸时无所谓，那正是想要的插值），地图切图则不行——邻块是**别的键**的内容，
/// 渗进来就是串色缝。钳到块内后，每键严格只显示自己那块。
fn resample_in(full: &RgbaBitmap, src: MapSrc, w: u32, h: u32) -> RgbaBitmap {
    let mut out = RgbaBitmap {
        w,
        h,
        rgba: vec![0u8; (w * h * 4) as usize],
    };
    for dy in 0..h {
        for dx in 0..w {
            // 目标像素中心在块内的归一化位置（与 `resample` 的「像素中心」口径同源）。
            let fx = (dx as f32 + 0.5) / w as f32;
            let fy = (dy as f32 + 0.5) / h as f32;
            let px = src.pos_x(fx);
            let py = src.pos_y(fy);
            let v = sample_bilinear(full, px, py);
            let idx = ((dy * w + dx) * 4) as usize;
            out.rgba[idx..idx + 4].copy_from_slice(&v);
        }
    }
    out
}

/// 用 resvg 把 SVG 光栅化为**非预乘** RGBA 位图（viewBox 原生尺寸；文字/内嵌位图
/// 在精简特性下不支持）。失败返回 None（负缓存，回退矢量绘制）。
fn render_svg(path: &Path) -> Option<RgbaBitmap> {
    let data = std::fs::read(path).ok()?;
    let tree = resvg::usvg::Tree::from_data(&data, &resvg::usvg::Options::default()).ok()?;
    let size = tree.size();
    let w = (size.width().round() as i32).max(1) as u32;
    let h = (size.height().round() as i32).max(1) as u32;
    let mut pixmap = resvg::tiny_skia::Pixmap::new(w, h)?;
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::identity(),
        &mut pixmap.as_mut(),
    );
    // resvg 产出预乘 alpha；皮肤管线货币是非预乘（与 runtime::render 一致）。
    pixmap.data_mut().chunks_exact_mut(4).for_each(|px| {
        let a = px[3] as u32;
        if a != 255 && a != 0 {
            for c in &mut px[..3] {
                *c = ((u32::from(*c) * 255 + a / 2) / a).min(255) as u8;
            }
        }
    });
    Some(RgbaBitmap {
        w,
        h,
        rgba: pixmap.data().to_vec(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ★ 历史兜底公式（键高 12%，钳 1.5–4px）：2026-11-24 下沉全局化后生产代码
    ///   不再用它——幅度一律来自全局 `settings.press_sink`。留在测试里只为钉住
    ///   「当年皮肤按压观感」的基准值，防止日后有人误把它当现行口径。
    const PRESS_SHIFT_MIN: f32 = 1.5;
    const PRESS_SHIFT_MAX: f32 = 4.0;
    fn default_press_shift(rect: Rect) -> f32 {
        (2.0 * rect.h * 0.06).clamp(PRESS_SHIFT_MIN, PRESS_SHIFT_MAX)
    }

    fn tmp(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "curseen-vk-skin-{label}-{}-{}",
            std::process::id(),
            std::time::Instant::now().elapsed().as_nanos()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("建临时目录");
        dir
    }

    /// 1×1 红色 RGBA PNG 的固定字节（pillow 生成后固化）；与 load_png 的解析口径无耦合，
    /// 只当"能解的图"用。
    fn write_png(path: &Path) {
        const PNG: &[u8] = &[
            0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48,
            0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00,
            0x00, 0x1F, 0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x44, 0x41, 0x54, 0x78,
            0x9C, 0x63, 0xF8, 0xCF, 0xC0, 0xF0, 0x1F, 0x00, 0x05, 0x00, 0x01, 0xFF, 0x89, 0x99,
            0x3D, 0x1D, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
        ];
        std::fs::write(path, PNG).expect("写 PNG");
    }

    /// 48×48 纯红方块的 SVG 夹具（resvg 精简特性可渲染：纯形状、无文本/内嵌位图）。
    fn write_svg(path: &Path) {
        const SVG: &[u8] = b"<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"48\" height=\"48\" viewBox=\"0 0 48 48\"><rect width=\"48\" height=\"48\" fill=\"#C82828\"/></svg>";
        std::fs::write(path, SVG).expect("写 SVG");
    }

    #[test]
    fn bare_name_prefers_named_folder_then_style_dir() {
        let dir = tmp("resolve");
        let style_dir = dir.join("styles");
        std::fs::create_dir_all(style_dir.join("my_style")).unwrap();
        write_png(&style_dir.join("my_style").join("key.png"));
        write_png(&style_dir.join("loose.png"));
        // 同名文件夹优先
        assert_eq!(
            resolve_skin_path(&style_dir, "my_style", "key.png"),
            Some(style_dir.join("my_style").join("key.png"))
        );
        // 同名文件夹没有 → styles 并排
        assert_eq!(
            resolve_skin_path(&style_dir, "my_style", "loose.png"),
            Some(style_dir.join("loose.png"))
        );
        // 带分隔符 → 相对 styles 目录直取（不查存在性）
        assert_eq!(
            resolve_skin_path(&style_dir, "my_style", "sub/a.png"),
            Some(style_dir.join("sub").join("a.png"))
        );
        // 空声明拒绝
        assert_eq!(resolve_skin_path(&style_dir, "my_style", "  "), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn load_caches_same_mtime_and_redecodes_when_stale() {
        let dir = tmp("mtime");
        let png = dir.join("key.png");
        write_png(&png);
        let first = load_asset(&png).expect("首次应解出图");
        let second = load_asset(&png).expect("缓存命中");
        assert!(Rc::ptr_eq(&first, &second), "同 mtime 应复用同一 Rc");
        // 伪造过期条目（缓存里的 mtime 与磁盘不符）→ 必须重解码出新 Rc
        BITMAPS.with(|c| {
            let mut q = c.borrow_mut();
            let i = q.iter().position(|(k, _)| k == &png).unwrap();
            q[i].1.mtime = None;
        });
        let third = load_asset(&png).expect("mtime 不符应重解");
        assert!(!Rc::ptr_eq(&first, &third), "mtime 变化必须重解码");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 回归（2026-11-24 审查 BUG-2）：compose_cached 在 mtime 变化时必须返回新
    /// 合成图。旧实现用 entry().or_insert_with，key 已存在时闭包不执行 → 永远
    /// 返回旧 bmp（实测断言失败：仍返回旧合成图）。
    #[test]
    fn compose_cache_refreshes_on_mtime_change() {
        let dir = tmp("compose-mtime");
        let png = dir.join("key.png");
        write_png(&png);
        let full = load_asset(&png).expect("解出图");
        let first = compose_cached(&png, &full, Some([10.0; 4]), 32, 32, 0.0).expect("首次合成");
        // 伪造 COMPOSED 缓存的 mtime 过期（等价于同名文件被新内容覆盖）
        COMPOSED.with(|c| {
            let mut m = c.borrow_mut();
            for e in m.values_mut() {
                e.mtime = None;
            }
        });
        let second =
            compose_cached(&png, &full, Some([10.0; 4]), 32, 32, 0.0).expect("mtime 变化应重合成");
        assert!(
            !Rc::ptr_eq(&first, &second),
            "mtime 变化后 compose_cached 必须返回新合成图，不能是旧图"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 全局色相必须真的改到位图像素（PNG/SVG 解码后同一条路径），且不同角度
    /// 落在不同缓存键上——否则拖滑条只会复用旧图，看起来"调了没反应"。
    #[test]
    fn compose_hue_rotates_pixels_and_separates_cache_entries() {
        clear_composed();
        let dir = tmp("compose-hue");
        let png = dir.join("key.png");
        write_png(&png);
        let full = load_asset(&png).expect("解出图");
        let plain = compose_cached(&png, &full, None, 16, 16, 0.0).expect("原色");
        let tinted = compose_cached(&png, &full, None, 16, 16, 180.0).expect("旋转 180°");
        assert!(!Rc::ptr_eq(&plain, &tinted), "不同色相必须是不同缓存条目");
        assert_eq!(plain.w, tinted.w);
        assert_eq!(plain.rgba.len(), tinted.rgba.len());
        let mut changed = 0;
        for (a, b) in plain.rgba.chunks_exact(4).zip(tinted.rgba.chunks_exact(4)) {
            assert_eq!(a[3], b[3], "色相旋转不得改 alpha");
            if a[..3] != b[..3] {
                changed += 1;
            }
        }
        assert!(changed > 0, "皮肤位图像素应随色相变化");
        clear_composed();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// ★ 收尾（2026-11-25）：COMPOSED 曾有上限缺口——拖动「整体缩放」会
    /// 不断产生新的 (W,H) 组合，无界累积位图。这里同时钉两件事：总字节不越上限，
    /// 且逐出按 LRU（命中过的旧条目不能被先踢）。
    #[test]
    fn composed_cache_evicts_least_recently_used_under_cap() {
        clear_composed();
        let dir = tmp("compose-lru");
        let png = dir.join("key.png");
        write_png(&png);
        let full = load_asset(&png).expect("解出图");
        // 1000..1007 每张约 4MB，合计约 32MB（首发尚未超上限）。
        for side in 1000u32..1008 {
            let _ = compose_cached(&png, &full, None, side, side, 0.0).expect("合成");
        }
        // 命中 1000 提到队尾：再插 1008 时应逐出 1001，而不是 1000。
        let _ = compose_cached(&png, &full, None, 1000, 1000, 0.0).expect("命中");
        let _ = compose_cached(&png, &full, None, 1008, 1008, 0.0).expect("触发逐出");
        let bytes = COMPOSED_BYTES.get();
        let len = COMPOSED.with(|c| c.borrow().len());
        assert!(
            bytes <= COMPOSED_CACHE_CAP_BYTES,
            "合成缓存不得越过上限: {bytes}"
        );
        assert_eq!(len, 8, "超限时必须逐出恰好一条");
        assert!(COMPOSED.with(|c| { c.borrow().contains_key(&(png.clone(), None, 1000, 1000, 0)) }));
        assert!(
            !COMPOSED.with(|c| { c.borrow().contains_key(&(png.clone(), None, 1001, 1001, 0)) })
        );
        clear_composed();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_file_is_a_negative_cache_that_heals() {
        let dir = tmp("missing");
        let png = dir.join("late.png");
        assert!(load_asset(&png).is_none(), "缺图应记负缓存");
        write_png(&png);
        assert!(load_asset(&png).is_some(), "补图后（mtime 从无到有）应解出");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 回归（2026-11-24 用户实测皮肤不刷新）：资产变化时必须能清掉三层缓存，
    /// 让下一帧重新解码。这里验证 `clear_all_caches` 后 `load_asset` 返回**新的**
    /// Rc（缓存确实被清空、重走解码），否则上层即便通知刷新也拿不到新图。
    #[test]
    fn clear_all_caches_forces_redecode() {
        let dir = tmp("clear-all");
        let png = dir.join("key.png");
        write_png(&png);
        let first = load_asset(&png).expect("首次解出");
        let cached = load_asset(&png).expect("缓存命中");
        assert!(Rc::ptr_eq(&first, &cached), "同 mtime 应复用同一 Rc");
        clear_all_caches();
        let after = load_asset(&png).expect("清缓存后重解");
        assert!(
            !Rc::ptr_eq(&first, &after),
            "clear_all_caches 后必须重新解码出新 Rc（缓存真的清了）"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// ★ SVG 皮肤（2026-11-24）：resvg 按 viewBox 原生尺寸渲染 → 非预乘 RGBA。
    #[test]
    fn svg_skins_render_at_intrinsic_size() {
        let dir = tmp("svg");
        let svg = dir.join("key.svg");
        write_svg(&svg);
        let bmp = load_asset(&svg).expect("SVG 应能渲染");
        assert_eq!((bmp.w, bmp.h), (48, 48), "应按 viewBox 尺寸出图");
        // 纯红方块内部（避开边缘 AA）应为 #C82828 不透明
        let idx = ((24 * bmp.w + 24) * 4) as usize;
        let px = &bmp.rgba[idx..idx + 4];
        for (got, want) in px.iter().zip([200u8, 40, 40, 255]) {
            assert!(
                (i32::from(*got) - i32::from(want)).abs() <= 2,
                "像素 {:?}",
                px
            );
        }
        // 皮肤绘制计划：SVG 与 PNG 同走合成管线（单条指令 + 按下位移）
        let plan =
            paint(&svg, None, Rect::new(0.0, 0.0, 32.0, 32.0), 0.0, 0.0).expect("SVG 应有计划");
        assert_eq!(plan.parts.len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 百分比切片按源图尺寸换算：同一组百分比，在不同分辨率的图上得到等比的像素切片
    /// （128px 图 25% = 32px；512px 图 25% = 128px）——换皮肤图不用重调切片值。
    #[test]
    fn slice_percent_scales_with_source_resolution() {
        let small = slice_pct_to_px([25.0, 25.0, 25.0, 25.0], 128, 128);
        assert!(small.iter().all(|v| (*v - 32.0).abs() < 0.01), "{small:?}");
        let large = slice_pct_to_px([25.0, 25.0, 25.0, 25.0], 512, 512);
        assert!(large.iter().all(|v| (*v - 128.0).abs() < 0.01), "{large:?}");
        // 非正方形图：左/右按宽、上/下按高，不能串用。
        let wide = slice_pct_to_px([10.0, 20.0, 30.0, 40.0], 200, 100);
        let want = [20.0, 20.0, 60.0, 40.0];
        assert!(
            wide.iter().zip(want).all(|(a, b)| (a - b).abs() < 0.01),
            "{wide:?}"
        );
    }

    /// 合成无拼缝：不透明源图经九窗重采样后，每个目标像素都必须是**不透明同色**——
    /// 曾经的独立 blit 拼缝在合成位图里表现为 alpha/颜色断线，这里逐像素钉死。
    #[test]
    fn compose_has_no_seams_even_with_slice() {
        let full = solid(128, 128, [200, 30, 40, 255]);
        let out = compose_windows(&full, [24.0; 4], 53, 29);
        assert_eq!(out.w, 53);
        assert_eq!(out.h, 29);
        for px in out.rgba.chunks_exact(4) {
            assert_eq!(
                [px[0], px[1], px[2], px[3]],
                [200, 30, 40, 255],
                "不透明源的合成结果必须逐像素同色（无拼缝/无透明洞）"
            );
        }
    }

    /// ★ 两轴独立缩放（2026-11-24 bug 修复）：水平/垂直缩放比不同时，面积平均的垂直
    /// 区间必须用 shrink_y，不能复用 shrink_x。旧实现两轴都用 shrink_x —— 上/下边块
    /// 垂直采样不足、漏掉源图边条底部 → 边框出现断层（小尺寸缩小时尤其明显）。
    #[test]
    fn compose_edge_block_uses_vertical_shrink_for_averaging() {
        // 源 100×100，切片 12% ⇒ 各 12px；目标 40×36 ⇒ k=0.36，边界 xs=[0,4,36,40]、ys=[0,4,32,36]。
        // 上边块：源宽 76→目标 32（shrink_x=2.375），源高 12→目标 4（shrink_y=3.0）。
        // 源图 y∈[10,12) 设为白：修复版最后一行(dy=3)用 shrink_y 采 y∈[9,12) 含白；
        // 旧 bug 用 shrink_x 只采 y∈[7.125,9.5) 全黑 —— 此断言精确区分两者。
        let mut full = solid(100, 100, [0, 0, 0, 255]);
        for y in 10..12 {
            for x in 0..100 {
                let i = ((y * 100 + x) * 4) as usize;
                full.rgba[i..i + 4].copy_from_slice(&[255, 255, 255, 255]);
            }
        }
        let out = compose_windows(&full, [12.0; 4], 40, 36);
        assert_eq!((out.w, out.h), (40, 36));
        let i = (3usize * 40 + 20) * 4;
        let px = [
            out.rgba[i],
            out.rgba[i + 1],
            out.rgba[i + 2],
            out.rgba[i + 3],
        ];
        assert!(
            px[0] > 60,
            "上边块垂直采样必须覆盖到源图边条底部（y∈[10,12) 白），实测 {px:?}"
        );
    }

    /// 四边都 50 时**不是**整图拉伸：两端的 50% 各按 `k` 钉在键的两头，中间由中线延伸。
    ///
    /// 2026-11-28 曾把这种配置改成"该方向整轴铺满"，宽键（Caps/Shift/Space）立刻被横向
    /// 拉成一条、耳朵糊成横纹，用户当场退回。这条判据钉住"切"与"不切"的界线，防止再改。
    #[test]
    fn full_slice_pins_halves_at_both_ends_instead_of_stretching() {
        // 源 100×100：左端 5px 红、中间 90px 绿、右端 5px 蓝。
        let mut full = solid(100, 100, [0, 200, 0, 255]);
        for y in 0..100u32 {
            for x in 0..100u32 {
                let i = ((y * 100 + x) * 4) as usize;
                let c = if x < 5 {
                    [220, 0, 0, 255]
                } else if x >= 95 {
                    [0, 0, 220, 255]
                } else {
                    [0, 200, 0, 255]
                };
                full.rgba[i..i + 4].copy_from_slice(&c);
            }
        }
        // 宽键 5:1（200×40），四边 50% ⇒ k = min(2.0, 0.4) = 0.4。
        let out = compose_windows(&full, [50.0; 4], 200, 40);
        let row = 20usize;
        let px = |x: usize| -> [u8; 4] {
            let i = (row * 200 + x) * 4;
            [
                out.rgba[i],
                out.rgba[i + 1],
                out.rgba[i + 2],
                out.rgba[i + 3],
            ]
        };
        let red = (0..200)
            .filter(|x| px(*x)[0] > 150 && px(*x)[1] < 80)
            .count();
        let blue = (0..200)
            .filter(|x| px(*x)[2] > 150 && px(*x)[0] < 80)
            .count();
        // 5px × k=0.4 = 2px；整图拉伸会变成 10px。上下留 1px 余量给取整/双线性。
        assert!(
            (1..=3).contains(&red) && (1..=3).contains(&blue),
            "左右端色条应是 2px（5px×k=0.4），实测 红={red} 蓝={blue}：
             这正说明四边 50 把两半按 k 钉在两端，不是整图拉伸"
        );
        // 中间那段必须是「源图中线那一列」的延伸（恒为绿），不能出现红蓝被拉进来的痕迹。
        assert!(
            (30..170).all(|x| px(x)[1] > 150),
            "中间带被端点内容污染了（说明窗口边界算错）"
        );
    }

    /// 双线性分支必须按**像素中心**取源坐标（与面积平均分支同口径）。
    ///
    /// 构造：源 100×100，x<50 黑、x≥50 白；目标 53×100，左右切 5% ⇒ 中间带宽 90px
    /// 缩到 47px（shrink 1.915，走双线性），源边界 x=50 落在中间带内。
    /// 判据：**跨边界那颗目标像素必须是灰的**。旧实现按块左边缘取样，整块偏移
    /// `0.5*(shrink-1)≈0.46` 源像素 → 那颗像素读到近黑（≈11），硬边被挪了半像素。
    #[test]
    fn bilinear_branch_samples_pixel_centers() {
        let mut full = solid(100, 100, [0, 0, 0, 255]);
        for y in 0..100u32 {
            for x in 50..100u32 {
                let i = ((y * 100 + x) * 4) as usize;
                full.rgba[i..i + 4].copy_from_slice(&[255, 255, 255, 255]);
            }
        }
        let out = compose_windows(&full, [5.0, 0.0, 5.0, 0.0], 53, 100);
        let row = 50usize;
        let px = |x: usize| out.rgba[(row * 53 + x) * 4];
        let first = (0..53)
            .find(|x| px(*x) > 8)
            .expect("必须能找到硬边的过渡像素");
        let v = px(first);
        assert!(
            (60..=200).contains(&v),
            "边界过渡像素 x={first} 读数为 {v}（应≈127 的灰）：双线性采样没对齐像素中心，\
             整块偏了半像素。全行读数={:?}",
            (0..53).map(px).collect::<Vec<_>>()
        );
    }

    /// 目标尺寸为**奇数**时，两端的边块必须同宽（余数 1px 归中间带）。
    ///
    /// 用户 2026-11-28 第二次报的"小键盘 Enter 又有轻微错位"就是这一条：139px 宽 + 四边 50%
    /// ⇒ `l*k = 69.5`。旧实现两侧分别 round 成 70 / 69，中间宽度 -1 直接被跳过，
    /// 第 69 列先被左块写、再被右块覆盖（两块内容取自源图相距约 5px 处）——
    /// 屏幕上是一条 1px 竖缝，而且左右两半的缩放比不同（70/336.5 与 69/336.5）。
    #[test]
    fn odd_target_gives_both_ends_the_same_width() {
        let sw = 673.0f32;
        // 用户那档：139px 宽、四边 50% ⇒ 每边 69、中间 1（旧实现 70 / -1 / 70，
        // 第 69 列被左右各写一次，且两半缩放比不同）。
        let k139 = 139.0 / sw;
        let (xs, ys) = slice_bounds([336.5, 336.0, 336.5, 336.0], k139, 139, 280);
        assert_eq!(xs, [0, 69, 70, 139], "左右各 69、中间 1px");
        assert!(
            xs[2] > xs[1],
            "中间窗口宽度必须为正——旧实现这里是 -1，整块被跳过"
        );
        assert!(ys[2] > ys[1], "上下同理：{}", ys[2] - ys[1]);

        // 一般化：两侧同百分比 ⇒ 同宽；且永远不越界（中间宽度 ≥ 0）。
        for (pct, w, h) in [
            (50.0f32, 139u32, 280u32),
            (50.0, 160, 322),
            (33.0, 97, 200),
            (25.0, 139, 139),
            (5.0, 53, 100),
        ] {
            let k = (w as f32 / sw).min(h as f32 / 672.0);
            let (xs, ys) = slice_bounds([pct, pct, pct, pct], k, w, h);
            let (dl, dr) = (xs[1] - xs[0], xs[3] - xs[2]);
            let (dt, db) = (ys[1] - ys[0], ys[3] - ys[2]);
            assert_eq!(
                dl, dr,
                "pct={pct} w={w}: 左右端点块必须同宽，实得 {dl}/{dr}"
            );
            assert_eq!(
                dt, db,
                "pct={pct} h={h}: 上下端点块必须同高，实得 {dt}/{db}"
            );
            assert!(xs[2] >= xs[1] && ys[2] >= ys[1], "中间窗口宽度不能为负");
        }
    }

    /// 退化带（上下都 50%，源图上没有中间带）必须与邻居**连续**，不能出现错位台阶。
    ///
    /// 构造：源 100×100 **纵向完全恒定**——一条竖直黑条纹（x∈[18,24)）+ 绿底，
    /// 目标 40×97、四边 50% ⇒ 上下块各 20 行、中间带 57 行。
    /// 源图上任意两行的内容完全相同，所以输出里**任何相邻两行的差异都只能来自采样口径**：
    /// 旧实现中间带按"块左边缘"取源坐标（横向偏半格 ≈2.3 源像素、还从面积平均退化成
    /// 双线性），切口两侧的条纹位置与锐度都对不上——这正是用户说的"轻微错位"。
    #[test]
    fn degenerate_band_lines_up_with_its_neighbours() {
        let mut full = solid(100, 100, [0, 200, 0, 255]);
        for y in 0..100u32 {
            for x in 18..24u32 {
                let i = ((y * 100 + x) * 4) as usize;
                full.rgba[i..i + 4].copy_from_slice(&[0, 0, 0, 255]);
            }
        }
        let out = compose_windows(&full, [50.0; 4], 40, 97);
        let px = |x: usize, y: usize| {
            let i = (y * 40 + x) * 4;
            [
                out.rgba[i] as i32,
                out.rgba[i + 1] as i32,
                out.rgba[i + 2] as i32,
            ]
        };
        let mut worst = (0i32, 0usize);
        for y in 1..97 {
            for x in 0..40 {
                let (a, b) = (px(x, y), px(x, y - 1));
                let d = (0..3).map(|k| (a[k] - b[k]).abs()).max().unwrap_or(0);
                if d > worst.0 {
                    worst = (d, y);
                }
            }
        }
        assert!(
            worst.0 <= 4,
            "第 {} 行出现 {} 级的行间跳变（源图纵向恒定，应为 0）：退化带与邻居错位了",
            worst.1,
            worst.0
        );
    }

    /// 无切片 = 整图重采样，同样无拼缝。
    #[test]
    fn resample_full_is_seam_free() {
        let full = solid(64, 32, [10, 200, 30, 255]);
        let out = resample(&full, 0.0, 0.0, 64.0, 32.0, 40, 40);
        for px in out.rgba.chunks_exact(4) {
            assert_eq!([px[0], px[1], px[2], px[3]], [10, 200, 30, 255]);
        }
    }

    /// paint：按下给出正 shift 且图随之下移；切片与无切片都只产出一条指令
    /// （合成整键位图，无九块独立 blit）。
    #[test]
    fn paint_single_part_with_press_shift() {
        let dir = tmp("paint");
        let png = dir.join("key.png");
        write_png(&png);
        let rect = Rect::new(10.0, 20.0, 32.0, 32.0);
        let idle = paint(&png, None, rect, 0.0, 0.0).expect("整图模式应有计划");
        assert_eq!(idle.parts.len(), 1);
        assert!((idle.shift - 0.0).abs() < 1e-6);
        assert!(
            (idle.parts[0].1.w - 32.0).abs() < 1e-4,
            "满铺时宽度 = 键帽宽"
        );
        let shift = default_press_shift(rect);
        let pressed = paint(&png, Some([26.0; 4]), rect, shift, 0.0).expect("按下也应有计划");
        assert_eq!(pressed.parts.len(), 1, "合成整键位图，单条指令");
        assert!(pressed.shift > 0.0, "按下应整体下压（3D，无压色）");
        assert!(pressed.parts[0].1.y > rect.y, "图随 shift 下压");
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn solid(w: u32, h: u32, c: [u8; 4]) -> RgbaBitmap {
        let mut rgba = Vec::with_capacity((w * h * 4) as usize);
        for _ in 0..(w * h) {
            rgba.extend_from_slice(&c);
        }
        RgbaBitmap { w, h, rgba }
    }

    // ── 地图切图（2026-11-26）────────────────────────────────────────────

    /// **cover 映射**（2026-11-26 用户第 3 条改口径）：基准是键帽在屏幕上的
    /// **最终**包围盒（物理像素，含 gap 带来的实际位移），不再用布局原始 u 坐标。
    ///
    /// 画布 150×50 px，图 100×100 px：scale = max(150/100, 50/100) = 1.5（px/px），
    /// 源图覆盖 150×150 px → 上下各裁 50 px。于是第一排键（y=0）落在源图
    /// y = (0+50)/1.5 = 33.3 px 处（图的 1/3 高度），左右方向不裁。
    #[test]
    fn map_cover_maps_final_canvas_onto_image() {
        let canvas = MapCanvas {
            x: 0.0,
            y: 0.0,
            w: 150.0,
            h: 50.0,
        };
        // 左上角的键：x 贴源图左边（左右不裁），y 在裁切后的上边缘。
        let tl = map_src_for_key(canvas, 0.0, 0.0, 10.0, 10.0, 100, 100);
        assert!(tl.x >= -0.01 && tl.x < 0.2, "左上键应贴着源图左边：{tl:?}");
        assert!(
            (tl.y - 50.0 / 1.5).abs() < 0.01,
            "左上键落在源图 1/3 高度（上下居中裁切）：{tl:?}"
        );
        // 宽 = 10px / 1.5 = 6.67px。
        assert!(
            (tl.w - 10.0 / 1.5).abs() < 0.01,
            "源块宽 = 键宽/scale：{tl:?}"
        );
        // 右下角的键：应贴到源图右边（cover 居中，左右不裁）。
        let br = map_src_for_key(canvas, 140.0, 40.0, 10.0, 10.0, 100, 100);
        assert!(
            (br.x + br.w - 100.0).abs() < 0.01,
            "右下键应贴到源图右边（左右方向不裁）：{br:?}"
        );
        assert!(
            (br.y - (40.0 + 50.0) / 1.5).abs() < 0.01,
            "最后一排落在源图 60% 高度：{br:?}"
        );
    }

    /// **不变形**：cover 取两轴较大缩放比 → 图的宽高比保持不变。
    ///
    /// 若误用 stretch（两轴各算各的），源块的宽高比会随画布比例走样。
    #[test]
    fn map_cover_preserves_image_aspect() {
        let canvas = MapCanvas {
            x: 0.0,
            y: 0.0,
            w: 100.0,
            h: 40.0,
        };
        // 图 200×100（2:1）。cover: scale = max(100/200, 40/100) = 0.5。
        let s = map_src_for_key(canvas, 0.0, 0.0, 10.0, 10.0, 200, 100);
        assert!(
            (s.w - 20.0).abs() < 0.01,
            "源块宽 = 10px / 0.5 = 20px：{s:?}"
        );
        assert!(
            (s.h - 20.0).abs() < 0.01,
            "源块高同为 20px（方形键切出方形块）：{s:?}"
        );
    }

    /// ★ 切图**跟随最终按键**（2026-11-26 用户第 3 条）。
    ///
    /// 旧口径按布局原始 u 坐标切：拖「键间空隙」时键帽挪了、图块没挪，用户看着
    /// 就是「图在键里被拉变形」。新口径按**最终排布**重算：画布变宽 → 整张图按
    /// cover 重新缩放居中 → 同一颗键切到的那块也跟着变。
    #[test]
    fn map_source_rect_follows_final_geometry() {
        // 同一排三颗 32px 键：间隔 0 与间隔 16 两种最终排布。
        let a = MapCanvas::of_rects([
            Rect::new(0.0, 0.0, 32.0, 32.0),
            Rect::new(32.0, 0.0, 32.0, 32.0),
            Rect::new(64.0, 0.0, 32.0, 32.0),
        ])
        .expect("画布 A");
        let b = MapCanvas::of_rects([
            Rect::new(0.0, 0.0, 32.0, 32.0),
            Rect::new(48.0, 0.0, 32.0, 32.0),
            Rect::new(96.0, 0.0, 32.0, 32.0),
        ])
        .expect("画布 B");
        // 图 96×32（与间隔 0 的画布同比例）。
        let key = (48.0, 0.0, 32.0, 32.0);
        let sa = map_src_for_key(a, key.0, key.1, key.2, key.3, 96, 32);
        let sb = map_src_for_key(b, key.0, key.1, key.2, key.3, 96, 32);
        assert!(
            (sa.x - 48.0).abs() < 0.01,
            "间隔 0 时中间键切图起点 = 48：{sa:?}"
        );
        assert!(
            (sb.x - 36.0).abs() < 0.01,
            "间隔 16 后同一键的切图起点随画布重算（48 / 1.333 = 36）：{sb:?}"
        );
        assert!(
            (sb.w - 24.0).abs() < 0.01,
            "画布变宽 → 图被放大 → 每键取到的图块随之变小：{sb:?}"
        );
        assert!(
            sa != sb,
            "间隔变了、切图就必须跟着变（旧口径下这里是相等的）"
        );
    }

    /// 画布 = 键帽最终矩形的并集；空集合没有画布。
    #[test]
    fn map_canvas_is_union_of_key_rects() {
        let c = MapCanvas::of_rects([
            Rect::new(10.0, 20.0, 30.0, 40.0),
            Rect::new(60.0, 5.0, 10.0, 10.0),
        ])
        .expect("画布");
        assert!((c.x - 10.0).abs() < 1e-4, "画布左边：{c:?}");
        assert!((c.y - 5.0).abs() < 1e-4, "画布上边：{c:?}");
        assert!((c.w - 60.0).abs() < 1e-4, "画布宽：{c:?}");
        assert!((c.h - 55.0).abs() < 1e-4, "画布高：{c:?}");
        assert!(MapCanvas::of_rects([]).is_none(), "没有键就没有画布");
    }

    /// ★ **缓存键必须含源矩形**：同一张图上不同键切的是不同的一块。
    ///
    /// 若源矩形不进 key，所有键会共用第一颗键的那块图（整张键盘显示同一块地图）。
    /// 源图用 4×1：左 2px 红、右 2px 蓝——**两块的源矩形都是 2px 宽**（真实场景
    /// 每键切到的是几十像素宽的一块），这样才能验证「钳在块内」确实生效。
    #[test]
    fn map_cache_key_includes_source_rect() {
        let dir = tmp("mapcache");
        // 4×1 图：左 2px 红、右 2px 蓝。
        let full = Rc::new({
            let mut b = solid(4, 1, [255, 0, 0, 255]);
            for i in 2..4 {
                b.rgba[i * 4..i * 4 + 4].copy_from_slice(&[0, 0, 255, 255]);
            }
            b
        });
        let path = dir.join("m.png");
        write_png(&path);
        let left = map_cached(
            &path,
            &full,
            MapSrc {
                x: 0.0,
                y: 0.0,
                w: 2.0,
                h: 1.0,
            },
            8,
            8,
            0.0,
            0.0,
            None,
        )
        .expect("左块");
        let right = map_cached(
            &path,
            &full,
            MapSrc {
                x: 2.0,
                y: 0.0,
                w: 2.0,
                h: 1.0,
            },
            8,
            8,
            0.0,
            0.0,
            None,
        )
        .expect("右块");
        let px = |b: &Rc<RgbaBitmap>| [b.rgba[0], b.rgba[1], b.rgba[2]];
        assert!(
            px(&left)[0] > 200 && px(&left)[2] < 60,
            "左块应偏红：{:?}",
            px(&left)
        );
        assert!(
            px(&right)[2] > 200 && px(&right)[0] < 60,
            "右块应偏蓝（且不串进左块的红）：{:?}",
            px(&right)
        );
        // 边界像素也不能串色：右块最左一列若采到 x=1（红）就会偏红。
        let edge = &right.rgba[0..3];
        assert!(
            edge[0] < 60 && edge[2] > 200,
            "右块左边缘不得渗进邻块的红：{:?}",
            edge
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// ★ **圆角遮罩**（2026-11-26 用户第 4 条）：地图图风格也要有圆角——
    /// 切出来的矩形位图要裁成圆角矩形（否则键帽是死方块）。
    #[test]
    fn map_round_mask_clips_corners() {
        let mut bmp = solid(10, 10, [10, 20, 30, 255]);
        mask_by_round_rect(&mut bmp, 3.0);
        // 四角在圆角外 → 透明。
        assert_eq!(bmp.rgba[3], 0, "左上角应被圆角裁掉");
        let br = (9 * 10 + 9) * 4 + 3;
        assert_eq!(bmp.rgba[br], 0, "右下角应被圆角裁掉");
        // 中心在圆角内 → 保留原像素。
        let c = (5 * 10 + 5) * 4;
        assert_eq!(
            &bmp.rgba[c..c + 4],
            &[10, 20, 30, 255],
            "圆角内像素内容不变"
        );
    }

    /// 圆角遮罩的**抗锯齿**：边界像素半透明（不是非 0 即 255 的硬边）。
    #[test]
    fn map_round_mask_antialiases_edge() {
        let mut bmp = solid(20, 20, [10, 20, 30, 255]);
        mask_by_round_rect(&mut bmp, 6.0);
        let mut semi = 0usize;
        for px in bmp.rgba.chunks_exact(4) {
            let a = px[3];
            if a > 0 && a < 255 {
                semi += 1;
            }
        }
        assert!(semi > 0, "圆角边缘应出现半透明像素（抗锯齿）");
    }

    /// 半径 0 = 不裁（直角键帽保持原样）。
    #[test]
    fn map_round_mask_zero_radius_keeps_pixels() {
        let mut bmp = solid(8, 8, [7, 8, 9, 255]);
        mask_by_round_rect(&mut bmp, 0.0);
        assert_eq!(bmp.rgba[3], 255, "半径 0 时像素应原样保留");
    }

    /// ★ 随包皮肤 SVG 加了 Dublin Core `<metadata>`（署名随文件走）之后，
    ///   **生产解码路径必须照样出图**——usvg 会跳过非绘制元素，但这条只能实测，
    ///   不能推理。判据取"尺寸 == 文件自己声明的 viewBox"，比固定数字稳。
    #[test]
    fn shipped_skin_svgs_still_render_after_metadata() {
        let styles = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("assets")
            .join("VirtualKeyboards")
            .join("styles");
        let mut checked = 0usize;
        for style in std::fs::read_dir(&styles).into_iter().flatten().flatten() {
            let dir = style.path();
            if !dir.is_dir() {
                continue;
            }
            for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
                let p = e.path();
                if p.extension().and_then(|x| x.to_str()) != Some("svg") {
                    continue;
                }
                let text = std::fs::read_to_string(&p).expect("读随包 SVG");
                let open = text.split('>').next().unwrap_or_default();
                let vb = open
                    .split("viewBox=\"")
                    .nth(1)
                    .and_then(|s| s.split('"').next())
                    .unwrap_or_else(|| panic!("{} 没有 viewBox", p.display()));
                let nums: Vec<f32> = vb.split_whitespace().map(|s| s.parse().unwrap()).collect();
                let bmp = render_svg(&p)
                    .unwrap_or_else(|| panic!("加了 metadata 后 usvg 解不动：{}", p.display()));
                assert_eq!(
                    (bmp.w as f32, bmp.h as f32),
                    (nums[2], nums[3]),
                    "{} 应按 viewBox 原生尺寸出图",
                    p.display()
                );
                // 画面不能是空的：至少有一处不透明像素（皮肤画不出等于皮肤丢了）。
                assert!(
                    bmp.rgba.chunks_exact(4).any(|px| px[3] > 0),
                    "{} 渲染结果全透明",
                    p.display()
                );
                checked += 1;
            }
        }
        assert!(checked >= 5, "随包 SVG 应至少 5 个，实得 {checked}");
    }

    /// ★ **凹形轮廓的奇偶判定**（2026-11-26 用户实测 mouse_2/3：「连凹陷部分也有图片内容」）。
    ///
    /// 夹具顶点就是官方 `mouse_3` 的机身 path（矩形顶边中间凹进去一块，即滚轮槽）。
    /// 槽那一行有 **4 个交点**：`{0, 38.57, 61.43, 100}`。旧实现成对遍历、不匹配就
    /// `i += 1`，于是第 2 段「外」区间（xs[1]..xs[2]，正是槽）被当成「内」翻转 →
    /// 槽里照样铺上图。判据必须落在这种**两实现分歧**的取值上：槽中心透明、
    /// 槽两侧实体。
    #[test]
    fn mask_by_poly_keeps_concave_notch_outside() {
        let notch = [
            (0.0, 0.0),
            (0.385_71, 0.0),
            (0.385_71, 0.180_72),
            (0.614_29, 0.180_72),
            (0.614_29, 0.0),
            (1.0, 0.0),
            (1.0, 1.0),
            (0.0, 1.0),
        ];
        let mut bmp = solid(100, 100, [10, 20, 30, 255]);
        mask_by_poly(&mut bmp, &notch);
        let a = |x: u32, y: u32| bmp.rgba[((y * 100 + x) * 4 + 3) as usize];
        assert_eq!(a(50, 9), 0, "滚轮槽正中必须透明（凹陷处不该有图）");
        assert_eq!(a(10, 9), 255, "槽左侧的机身必须留像素");
        assert_eq!(a(90, 9), 255, "槽右侧的机身必须留像素");
        assert_eq!(a(50, 19), 255, "槽底以下一行已是实体");
        assert_eq!(a(50, 50), 255, "机身中心必须留像素");
    }

    /// L 形鼠标键（官方 `mouse_3` 的 MouseLeft）：右上缺口那一行只有 2 个交点，
    /// 与凹槽（4 交点）是两种形状——两条都钉住，改判定才不会只顾一头。
    #[test]
    fn mask_by_poly_clips_l_shaped_mouse_key() {
        let lshape = [
            (0.0, 0.0),
            (1.0, 0.0),
            (1.0, 0.699_18),
            (0.818_18, 0.699_18),
            (0.818_18, 1.0),
            (0.0, 1.0),
        ];
        let mut bmp = solid(100, 100, [10, 20, 30, 255]);
        mask_by_poly(&mut bmp, &lshape);
        let a = |x: u32, y: u32| bmp.rgba[((y * 100 + x) * 4 + 3) as usize];
        assert_eq!(a(50, 85), 255, "缺口左侧仍是键帽");
        assert_eq!(a(90, 85), 0, "右上缺口必须透明");
        assert_eq!(a(90, 30), 255, "缺口上方那一行仍是整宽键帽");
    }
}
