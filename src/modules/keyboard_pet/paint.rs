//! 场景画布 → 屏幕的绘制桥。
//!
//! 桌宠的所有绘制都先算在**场景画布坐标**里（`PartsSkin::canvas`），再由本模块映射到
//! 窗口矩形。视角为 0 时映射就是"等比缩放 + 平移"，走原来的圆角矩形/文字/位图快路径，
//! 逐像素不变；一旦有 XYZ 旋转，同一套图元改走多边形与四点透视采样。
//!
//! 这样人物与键盘共用同一份几何：不需要为了 3D 再把位置算一遍，也不会出现"键盘转了、
//! 人物还在原地"的分家。

use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::rc::Rc;

use crate::core::color::Argb;
use crate::core::draw::DrawList;
use crate::core::geometry::{Point, Rect};
use crate::core::image::RgbaBitmap;

use crate::modules::virtual_keyboard::projection::{round_rect_points, warp_quad, Projection, View};

/// 键帽图例的透视采样缓存**每条文案一条**（重构，照 parts 的原位替换范式）：
/// 旧实现按 (文案,字号,色,四边形,视角) 做键，拖视角时全部图例的四边形每帧都变，
/// 几帧就把 512 护栏撑爆 → 整表 clear → 全 miss → 连续 hitch。
/// 现在命中判据是“文案相同且四边形/视角没变”，变了就重算并**替换本条**——
/// 条目数恒 ≤ 可见图例数，静止时零重建语义不变。
struct LabelWarpEntry {
    quad: [i32; 8],
    view: u64,
    out: WarpedPart,
}

/// 人物部件只留**每个位图一条**：走动/跳跃时矩形每帧都变，按矩形做键会瞬间
/// 撑爆内存（身体一张 200×180 就 140KB）；这里矩形变了就原位替换——缓存命中
/// 是"静止时零重建"，不是"每个历史位置都留着"。
struct PartEntry {
    rect: [i32; 4],
    view: u64,
    out: WarpedPart,
}

/// 文字位图的渲染结果（GDI 失败时为 None，调用方直接跳过该图例）。
type LabelRaster = Option<Rc<RgbaBitmap>>;
/// 透视采样结果：位图 + 它在屏幕上的左上角。
type WarpedPart = Option<(Rc<RgbaBitmap>, Point)>;

/// 桌布柔光位图缓存（按矩形尺寸/圆角/颜色记账；换布局或改颜色时重建一次）。
struct DeskmatGlowCache {
    key: (u32, u32, u32, u32, u32),
    bmp: Rc<RgbaBitmap>,
}

/// 绘制期缓存：文字位图（GDI 渲染较贵）与透视采样结果（逐像素）。
#[derive(Default)]
pub(super) struct PaintCaches {
    labels: RefCell<HashMap<(String, i32, u32), LabelRaster>>,
    label_warps: RefCell<HashMap<(String, i32, u32), LabelWarpEntry>>,
    parts: RefCell<HashMap<usize, PartEntry>>,
    deskmat: RefCell<Option<DeskmatGlowCache>>,
}

/// 生成桌布柔光位图（纯函数，便于单测）：圆角矩形 SDF + 平滑衰减，
/// 连续梯度而不是多层同心矩形——横向/纵向都没有阶梯。
///
/// ★ `band`（衰减带宽度）由**调用点的留白**给出，不在这里按位图短边反推：留白比
/// 衰减带窄时，键盘板外围那一圈可见垫子全部落在衰减段里、永远拿不到满 alpha
/// （用户报"桌布变淡"的根因之一）。留白 ≥ 衰减带才有实心段。
pub(crate) fn deskmat_glow_bitmap(
    w: f32,
    h: f32,
    radius: f32,
    color: Argb,
    band: f32,
) -> RgbaBitmap {
    if w <= 1.0 || h <= 1.0 || color.a() == 0 {
        return RgbaBitmap {
            w: 0,
            h: 0,
            rgba: Vec::new(),
        };
    }
    const TEX_W: u32 = 256;
    let bh = ((TEX_W as f32 * h / w).round() as i32).clamp(32, 256) as u32;
    let mut rgba = vec![0u8; (TEX_W as usize) * (bh as usize) * 4];
    // 衰减带由调用点按留白给定（见函数文档）；小于 4px 会退化成硬边，兜一下。
    let band = band.max(4.0);
    let peak = (color.a() as f32 * 1.15).clamp(0.0, 255.0);
    let (hw, hh) = (w * 0.5, h * 0.5);
    let r = radius.clamp(0.0, hw.min(hh));
    for y in 0..bh {
        let py = (y as f32 + 0.5) / bh as f32 * h - hh;
        for x in 0..TEX_W {
            let px = (x as f32 + 0.5) / TEX_W as f32 * w - hw;
            let qx = px.abs() - (hw - r);
            let qy = py.abs() - (hh - r);
            let outside = qx.max(0.0).hypot(qy.max(0.0));
            let inside = qx.max(qy).min(0.0);
            let d = outside + inside - r; // 圆角矩形 SDF：<0 在内部
            let t = ((-d) / band).clamp(0.0, 1.0);
            let s = t * t * (3.0 - 2.0 * t); // smoothstep
            let a = (peak * s).round() as u8;
            if a > 0 {
                let i = ((y * TEX_W + x) * 4) as usize;
                rgba[i] = color.r();
                rgba[i + 1] = color.g();
                rgba[i + 2] = color.b();
                rgba[i + 3] = a;
            }
        }
    }
    RgbaBitmap::new(TEX_W, bh, rgba).unwrap_or(RgbaBitmap {
        w: 0,
        h: 0,
        rgba: Vec::new(),
    })
}

impl PaintCaches {
    /// 换皮肤/换布局时整体作废：位图指针可能复用，旧缓存会把 A 皮肤的手贴到 B 上。
    pub(super) fn clear(&self) {
        self.labels.borrow_mut().clear();
        self.label_warps.borrow_mut().clear();
        self.parts.borrow_mut().clear();
        self.deskmat.borrow_mut().take();
    }

    fn deskmat_glow(&self, w: f32, h: f32, radius: f32, color: Argb, band: f32) -> Rc<RgbaBitmap> {
        let key = (
            w.to_bits(),
            h.to_bits(),
            radius.to_bits(),
            color.0,
            band.to_bits(),
        );
        let hit = self
            .deskmat
            .borrow()
            .as_ref()
            .filter(|hit| hit.key == key)
            .map(|hit| Rc::clone(&hit.bmp));
        if let Some(bmp) = hit {
            return bmp;
        }
        let bmp = Rc::new(deskmat_glow_bitmap(w, h, radius, color, band));
        *self.deskmat.borrow_mut() = Some(DeskmatGlowCache {
            key,
            bmp: Rc::clone(&bmp),
        });
        bmp
    }

    /// 绘制期缓存持有的位图像素字节（内存归因用，见 `runtime::mem_stats`）。
    pub(super) fn bytes(&self) -> usize {
        // 三个不可变借用同时持有：`bytes` 不写缓存，与任何写路径不冲突。
        let labels = self.labels.borrow();
        let warps = self.label_warps.borrow();
        let parts = self.parts.borrow();
        let mut n = labels.values().flatten().map(|b| b.rgba.len()).sum::<usize>();
        n += warps
            .values()
            .filter_map(|e| e.out.as_ref())
            .map(|(b, _)| b.rgba.len())
            .sum::<usize>();
        n += parts
            .values()
            .filter_map(|e| e.out.as_ref())
            .map(|(b, _)| b.rgba.len())
            .sum::<usize>();
        let deskmat_bytes = self
            .deskmat
            .borrow()
            .as_ref()
            .map_or(0, |d| d.bmp.rgba.len());
        n += deskmat_bytes;
        n
    }

    fn label(&self, text: &str, px: i32, rgb: u32) -> Option<Rc<RgbaBitmap>> {
        let key = (text.to_string(), px, rgb);
        // ★ 先 clone 再判空：`if let Some(v) = cell.borrow().get()` 的临时借用会活到
        // 整个 if 块，块内再 borrow_mut 必 panic（门禁 `no_refcell_borrow_in_a_let_chain_scrutinee`）。
        let cached = self.labels.borrow().get(&key).cloned();
        if let Some(v) = cached {
            return v;
        }
        let color = (
            ((rgb >> 16) & 0xFF) as u8,
            ((rgb >> 8) & 0xFF) as u8,
            (rgb & 0xFF) as u8,
        );
        let v = crate::platform::text_raster::render_label(text, px, color).map(Rc::new);
        let mut m = self.labels.borrow_mut();
        if m.len() > 512 {
            m.clear();
        }
        m.insert(key, v.clone());
        v
    }

    /// （签名长是刻意的：文案/字号/色/四边形/视角各自独立比较才做得到原位替换；
    /// 与同文件 `warp_quad` 一样免 clippy 的参数数告警。）
    #[allow(clippy::too_many_arguments)]
    fn label_warped(
        &self,
        text: &str,
        px: i32,
        rgb: u32,
        quad: [i32; 8],
        view: u64,
        src: &Rc<RgbaBitmap>,
        inset: [Point; 4],
    ) -> Option<(Rc<RgbaBitmap>, Point)> {
        let ident = (text.to_string(), px, rgb);
        // ★ 先 clone 出判据再判：借用活到语句尾即止，后面 borrow_mut 不冲突
        // （同 `label` 的门禁注释）。
        let hit = self
            .label_warps
            .borrow()
            .get(&ident)
            .map(|e| (e.quad == quad, e.view == view, e.out.clone()));
        if let Some((true, true, out)) = hit {
            return out;
        }
        let v = warp_quad(src, inset, false).map(|(b, p)| (Rc::new(b), p));
        // 原位替换：条目数 = 可见图例数，不需要 512 护栏。
        self.label_warps.borrow_mut().insert(
            ident,
            LabelWarpEntry {
                quad,
                view,
                out: v.clone(),
            },
        );
        v
    }

    fn part(
        &self,
        ptr: usize,
        rect: [i32; 4],
        view: u64,
        src: &Rc<RgbaBitmap>,
        quad: [Point; 4],
    ) -> Option<(Rc<RgbaBitmap>, Point)> {
        let mut m = self.parts.borrow_mut();
        // ★ 武器/钩锁/3D 下的摆动表情每帧都是**新烘焙**的位图（新 Rc 地址）——parts 按
        // 指针记键，没有这条清理就会在整个运行期无限增长（每帧一条、永不移除，
        // 常驻桌宠按天算就是几 GB 级泄漏上界）。与 labels 同一道 512 护栏。
        if m.len() > 512 {
            m.clear();
        }
        if let Some(e) = m.get(&ptr) {
            if e.rect == rect && e.view == view {
                return e.out.clone();
            }
        }
        let out = warp_quad(src, quad, true).map(|(b, p)| (Rc::new(b), p));
        m.insert(
            ptr,
            PartEntry {
                rect,
                view,
                out: out.clone(),
            },
        );
        out
    }
}

/// 场景 → 屏幕。`proj` 为 `None` = 正对画面（等比缩放快路径）。
pub(super) struct Painter<'a> {
    draw: &'a mut DrawList,
    dest: Rect,
    scene: (f32, f32),
    proj: Option<Projection>,
    caches: &'a PaintCaches,
}

impl<'a> Painter<'a> {
    pub(super) fn new(
        draw: &'a mut DrawList,
        dest: Rect,
        scene: (f32, f32),
        view: View,
        caches: &'a PaintCaches,
    ) -> Self {
        let proj = if view.is_identity() {
            None
        } else {
            Some(Projection::fit(view, scene, dest))
        };
        Self {
            draw,
            dest,
            scene,
            proj,
            caches,
        }
    }

    /// 是否走逐像素快路径（无旋转）。
    pub(super) fn is_flat(&self) -> bool {
        self.proj.is_none()
    }

    /// 键盘的局部 180° 倒置：仅 3D 路径需要（平面路径由调用方翻转键位坐标）。
    pub(super) fn set_pre_rotation(&mut self, deg: f32, pivot: (f32, f32)) {
        if let Some(p) = self.proj.take() {
            self.proj = Some(p.with_pre(deg, pivot));
        }
    }

    pub(super) fn clear_pre_rotation(&mut self) {
        if let Some(p) = self.proj.take() {
            self.proj = Some(p.without_pre());
        }
    }

    pub(super) fn scale(&self) -> f32 {
        (self.dest.w / self.scene.0.max(1.0)).max(0.0001)
    }

    pub(super) fn push_alpha(&mut self, alpha: f32) {
        self.draw.push_alpha(alpha);
    }

    pub(super) fn pop_alpha(&mut self) {
        self.draw.pop_alpha();
    }

    /// 场景矩形 → 屏幕矩形（快路径的映射）。
    /// `pub(super)`：jelly 旋转缓存要按这里的**物理尺寸**烘焙位图，再按物理矩形 1:1 落回。
    pub(super) fn map_rect(&self, r: Rect) -> Rect {
        let s = self.scale();
        Rect::new(
            (self.dest.x + r.x * s).round(),
            (self.dest.y + r.y * s).round(),
            (r.w * s).round().max(1.0),
            (r.h * s).round().max(1.0),
        )
    }

    fn map_pt(&self, x: f32, y: f32) -> Point {
        let s = self.scale();
        Point::new(self.dest.x + x * s, self.dest.y + y * s)
    }

    fn project_poly(&self, pts: &[(f32, f32)]) -> Vec<Point> {
        match &self.proj {
            Some(p) => p.project_poly(pts),
            None => pts.iter().map(|(x, y)| self.map_pt(*x, *y)).collect(),
        }
    }

    /// 位图：**最近邻**缩放。桌宠经 Painter 的素材全是像素画（DDNet tee 部件 /
    /// 键帽图例位图 / 表情 / 武器），放大时双线性会把 1px 描边摊成 2–3px 灰渐变
    /// （用户反馈"稍微大一点就特别糊"）。与 3D 路径 warp 之后的 pixel_image
    /// 保持同一采样口径——`tee_parts_are_drawn_with_nearest_sampling` 逐张锁死。
    ///
    /// 缩放质量由渲染层统一兜底：源图与目标设备像素相差 >2% 时先做一次 Lanczos3
    /// 预滤波再 1:1 贴出（`core::image::resample`，调用点见 `runtime/render` 的
    /// `nearest` 分支）——这里只负责"请求像素画采样"，不关心倍率。
    pub(super) fn image(&mut self, bmp: &Rc<RgbaBitmap>, r: Rect, alpha: f32) {
        self.image_impl(bmp, r, alpha, true);
    }

    /// 双线性贴图（键帽皮肤/地图图用；与虚拟键盘 DrawList::image 同口径）。
    pub(super) fn image_smooth(&mut self, bmp: &Rc<RgbaBitmap>, r: Rect, alpha: f32) {
        if self.proj.is_none() {
            let mapped = self.map_rect(r);
            self.draw.image(Rc::clone(bmp), mapped, alpha);
            return;
        }
        self.image_impl(bmp, r, alpha, true);
    }

    /// 同 [`Self::image`]，但**不读也不写**透视缓存。
    ///
    /// 每帧新烘的位图（武器旋转 / 枪口 / 钩锁 / 3D 下的摆动表情）必须走这里：缓存按
    /// `Rc::as_ptr` 记键，上一帧的位图在本帧开头被释放，分配器常把同一地址还给本帧
    /// 的新位图——矩形与视角都没变时会命中旧条目，3D 视角下挥击/钩锁/摆动定格在
    /// 第一帧（平面路径不走缓存，所以只有三维视角能看出来）。
    pub(super) fn image_live(&mut self, bmp: &Rc<RgbaBitmap>, r: Rect, alpha: f32) {
        self.image_impl(bmp, r, alpha, false);
    }

    /// 已经按**物理像素**烘焙好的位图 1:1 落回 DrawList，不再二次 `map_rect`。
    ///
    /// jelly 旋转缓存把源图烘成目标物理尺寸的外接矩形，中心由调用方按物理坐标给出；
    /// 这里只提交像素，也不走透视/指针缓存（缓存位图每帧可能是新 Rc）。
    pub(super) fn image_physical(&mut self, bmp: &Rc<RgbaBitmap>, physical: Rect, alpha: f32) {
        self.draw.pixel_image(Rc::clone(bmp), physical, alpha);
    }

    /// 位图绕自身中心旋转 `angle` 圈（1.0 = 360°），走 windui 旋转贴图（补丁 101）。
    ///
    /// 仅**正对画面**（`proj == None`）可用：此时 `DrawCmd::Image.angle` 直接翻译成
    /// `Canvas::draw_image_rotated`，一张原始纹理按角度转，不再为每角度预烘位图。
    /// 3D 视角下图片要逐像素透视 warp，画布级旋转会与 warp 叠加错观感，调用方必须
    /// 自己传预烘的旋转帧（见 `emit_foot` 的 `flat` 分支）——返回 `false` 表示未处理。
    pub(super) fn image_rotated(
        &mut self,
        bmp: &Rc<RgbaBitmap>,
        r: Rect,
        alpha: f32,
        angle: f32,
    ) -> bool {
        if self.proj.is_some() {
            return false;
        }
        let mapped = self.map_rect(r);
        self.draw.image_rotated(Rc::clone(bmp), mapped, alpha, angle);
        true
    }

    fn image_impl(&mut self, bmp: &Rc<RgbaBitmap>, r: Rect, alpha: f32, cache: bool) {
        if self.proj.is_none() {
            let mapped = self.map_rect(r);
            self.draw.pixel_image(Rc::clone(bmp), mapped, alpha);
            return;
        }
        let Some(quad) = self.proj.as_ref().map(|p| p.quad(r)) else {
            return;
        };
        if cache {
            let ptr = Rc::as_ptr(bmp) as *const u8 as usize;
            let view = self.view_sig();
            if let Some((out, at)) = self.caches.part(ptr, rect_sig(r), view, bmp, quad) {
                let rect = Rect::new(at.x, at.y, out.w as f32, out.h as f32);
                self.draw.pixel_image(out, rect, alpha);
            }
        } else if let Some((out, at)) = warp_quad(bmp, quad, true) {
            let rect = Rect::new(at.x, at.y, out.w as f32, out.h as f32);
            self.draw.pixel_image(Rc::new(out), rect, alpha);
        }
    }

    /// 圆角矩形填充。
    pub(super) fn fill_round_rect(&mut self, r: Rect, radius: f32, color: Argb) {
        if color.a() == 0 {
            return;
        }
        if self.proj.is_none() {
            let s = self.scale();
            let mapped = self.map_rect(r);
            self.draw
                .fill_round_rect(mapped, (radius * s).max(0.0), color);
            return;
        }
        let pts = round_rect_points(r, radius);
        let poly = self.project_poly(&pts);
        self.draw.fill_polygon(&poly, color);
    }

    /// 桌布柔光：把连续梯度的 SDF 位图按目标矩形绘制（平面双线性缩放、3D 透视 warp），
    /// 取代旧的多层同心圆角矩形（会有可见阶梯且上下发光不足）。
    pub(super) fn deskmat_glow(&mut self, rect: Rect, radius: f32, color: Argb, band: f32) {
        if color.a() == 0 || rect.w <= 1.0 || rect.h <= 1.0 {
            return;
        }
        let bmp = self.caches.deskmat_glow(rect.w, rect.h, radius, color, band);
        if bmp.is_empty() {
            return;
        }
        if self.proj.is_none() {
            let mapped = self.map_rect(rect);
            self.draw.image(bmp, mapped, 1.0);
            return;
        }
        let Some(quad) = self.proj.as_ref().map(|p| p.quad(rect)) else {
            return;
        };
        if let Some((out, at)) = warp_quad(&bmp, quad, true) {
            let r = Rect::new(at.x, at.y, out.w as f32, out.h as f32);
            self.draw.pixel_image(Rc::new(out), r, 1.0);
        }
    }

    /// 圆角矩形描边。
    pub(super) fn stroke_round_rect(&mut self, r: Rect, radius: f32, width: f32, color: Argb) {
        if color.a() == 0 {
            return;
        }
        if self.proj.is_none() {
            let s = self.scale();
            let mapped = self.map_rect(r);
            self.draw
                .stroke_round_rect(mapped, (radius * s).max(0.0), (width * s).max(1.0), color);
            return;
        }
        let pts = round_rect_points(r, radius);
        let poly = self.project_poly(&pts);
        let w = (width * self.scale()).max(1.0);
        self.draw.stroke_polygon(poly, w, color);
    }




    // ── 屏幕空间原语（绕过场景投影）──
    //
    // 气泡这类"给用户看的 UI 提示"不该跟着 3D 视角透视变形——文字一变形就难认
    //（用户 2026-12-11 口径）。这一组方法接收**窗口本地像素**坐标直接落 DrawList，
    // 锚点的场景→屏幕换算由调用方用 [`Self::scene_pt_to_screen`] 完成。

    /// 场景点 → 屏幕（窗口本地）像素。3D 时走投影（气泡锚点贴住键盘的屏幕位置），
    /// 平面时就是 map_pt。
    pub(super) fn scene_pt_to_screen(&self, x: f32, y: f32) -> Point {
        match &self.proj {
            Some(p) => {
                let v = p.project_poly(&[(x, y)]);
                match v.into_iter().next() {
                    Some(pt) => pt,
                    None => self.map_pt(x, y),
                }
            }
            None => self.map_pt(x, y),
        }
    }

    /// 同 [`Self::scene_pt_to_screen`]，但叠一次性的局部预旋转（不改本 Painter 状态）。
    ///
    /// 键盘在 3D 路径下先绕自身中心 180° 再进场景投影（见 `draw_parts` 的键盘绘制段），
    /// 气泡锚点/停靠线必须用同一份几何，否则锚在未翻转的边上。平面路径没有预旋转
    ///（键盘是逐键翻转坐标画的），保持原映射。
    pub(super) fn scene_pt_to_screen_with_pre(
        &self,
        x: f32,
        y: f32,
        deg: f32,
        pivot: (f32, f32),
    ) -> Point {
        match &self.proj {
            Some(p) => p.with_pre(deg, pivot).project(x, y),
            None => self.map_pt(x, y),
        }
    }

    /// 屏幕空间填充多边形。
    pub(super) fn fill_poly_screen(&mut self, pts: &[Point], color: Argb) {
        if color.a() == 0 || pts.len() < 3 {
            return;
        }
        self.draw.fill_polygon(pts, color);
    }

    /// 屏幕空间描边多边形。
    pub(super) fn stroke_poly_screen(&mut self, pts: &[Point], width: f32, color: Argb) {
        if color.a() == 0 || pts.len() < 3 {
            return;
        }
        self.draw.stroke_polygon(pts.to_vec(), width.max(1.0), color);
    }

    /// 屏幕空间文字盒（字号即屏幕 px）。
    pub(super) fn text_in_box_screen(&mut self, r: Rect, text: &str, font_px: f32, color: Argb) {
        if text.is_empty() || color.a() == 0 {
            return;
        }
        self.draw.text_in_box(r, text, font_px, color, None);
    }

    /// 屏幕空间的微旋转圆角矩形点集（气泡胶囊）：与场景版
    /// [`Self::rotated_round_rect_points`] 同一几何，只是不再被投影二次变形。
    pub(super) fn rotated_round_rect_points_screen(
        r: Rect,
        radius: f32,
        deg: f32,
    ) -> Vec<Point> {
        let pts = round_rect_points(r, radius);
        if deg.abs() < 0.01 {
            return pts.into_iter().map(|(x, y)| Point::new(x, y)).collect();
        }
        let (cx, cy) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
        let a = deg.to_radians();
        let (sn, c) = (a.sin(), a.cos());
        pts.into_iter()
            .map(|(x, y)| {
                let (dx, dy) = (x - cx, y - cy);
                Point::new(cx + dx * c - dy * sn, cy + dx * sn + dy * c)
            })
            .collect()
    }

    pub(super) fn fill_poly(&mut self, pts: &[(f32, f32)], color: Argb) {
        if color.a() == 0 || pts.len() < 3 {
            return;
        }
        let poly = self.project_poly(pts);
        self.draw.fill_polygon(&poly, color);
    }

    pub(super) fn stroke_poly(&mut self, pts: &[(f32, f32)], width: f32, color: Argb) {
        if color.a() == 0 || pts.len() < 3 {
            return;
        }
        let poly = self.project_poly(pts);
        let w = (width * self.scale()).max(1.0);
        self.draw.stroke_polygon(poly, w, color);
    }

    pub(super) fn fill_circle(&mut self, center: (f32, f32), radius: f32, color: Argb) {
        if color.a() == 0 {
            return;
        }
        if self.proj.is_none() {
            let c = self.map_pt(center.0, center.1);
            self.draw.fill_circle(c, radius * self.scale(), color);
            return;
        }
        let pts: Vec<(f32, f32)> = (0..20)
            .map(|i| {
                let a = i as f32 / 20.0 * std::f32::consts::TAU;
                (center.0 + radius * a.cos(), center.1 + radius * a.sin())
            })
            .collect();
        let poly = self.project_poly(&pts);
        self.draw.fill_polygon(&poly, color);
    }

    /// 键帽图例。`flip` 只在平面路径生效：3D 路径里四边形本身已经转了 180°，
    /// 再翻字符会翻回去。
    ///
    /// ★ 字号一律"跟几何同比"，**不做单键可读性判断**：图例的显示/隐藏由调用方
    /// 传给 `PetBoard::draw` 的 `show_legends` 开关统一决定（2026-12-15 二值化，
    /// 见 mod.rs / scene.rs 的 `!compact && !bubble_takeover`）——所有键要么一起
    /// 有字、要么一起没字，不存在"2u 高的键（小键盘 Enter）字号大而独自留下"。
    pub(super) fn text_in_box(&mut self, r: Rect, text: &str, font: f32, color: Argb, flip: bool) {
        if text.is_empty() || color.a() == 0 {
            return;
        }
        if self.proj.is_none() {
            let s = self.scale();
            let mapped = self.map_rect(r);
            let label = if flip {
                super::keyboard::flip_label(text)
            } else {
                text.to_string()
            };
            self.draw.text_in_box(mapped, &label, font * s, color, None);
            return;
        }
        // 字号按投影后键高的平均值算；文字贴图按键帽的两条局部轴摆放（字号仍按键高比例）。
        let quad = match &self.proj {
            Some(p) => p.quad(r),
            None => return,
        };
        // 键帽的两条局部轴：文字要沿键面走，而不是被拉满整块键帽。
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
        // 投影后的字号（= 屏幕像素）。显隐由整板统一决定，这里只按几何比例算。
        let target_h0 = y_len * font / r.h.max(1.0);
        let px0 = target_h0.round().clamp(6.0, 96.0) as i32;
        let rgb = ((color.r() as u32) << 16) | ((color.g() as u32) << 8) | color.b() as u32;
        let Some(label0) = self.caches.label(text, px0, rgb) else {
            return;
        };
        let aspect0 = label0.w as f32 / label0.h.max(1) as f32;
        // 长图例被键帽宽度截断时高度同比缩小；px 也随之重算，字才不会被压扁。
        let (target_w, target_h) = fit_legend(target_h0, aspect0, x_len * LEGEND_WIDTH_FILL);
        let px = target_h.round().clamp(6.0, 96.0) as i32;
        let Some(label) = self.caches.label(text, px, rgb) else {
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
        let inset = [
            Point::new(cx - hx.0 - hy.0, cy - hx.1 - hy.1),
            Point::new(cx + hx.0 - hy.0, cy + hx.1 - hy.1),
            Point::new(cx + hx.0 + hy.0, cy + hx.1 + hy.1),
            Point::new(cx - hx.0 + hy.0, cy - hx.1 + hy.1),
        ];
        let qsig = quad_sig(inset);
        let vsig = self.view_sig();
        if let Some((out, at)) = self
            .caches
            .label_warped(text, px, rgb, qsig, vsig, &label, inset)
        {
            let rect = Rect::new(at.x, at.y, out.w as f32, out.h as f32);
            self.draw.pixel_image(out, rect, 1.0);
        }
    }

    fn view_sig(&self) -> u64 {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        match &self.proj {
            Some(p) => p.sig().hash(&mut h),
            None => 0u8.hash(&mut h),
        }
        h.finish()
    }
}

fn rect_sig(r: Rect) -> [i32; 4] {
    [
        (r.x * 2.0).round() as i32,
        (r.y * 2.0).round() as i32,
        (r.w * 2.0).round() as i32,
        (r.h * 2.0).round() as i32,
    ]
}

fn quad_sig(q: [Point; 4]) -> [i32; 8] {
    let mut out = [0i32; 8];
    for (i, p) in q.iter().enumerate() {
        out[i * 2] = (p.x * 2.0).round() as i32;
        out[i * 2 + 1] = (p.y * 2.0).round() as i32;
    }
    out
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
