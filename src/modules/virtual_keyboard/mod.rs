//! 虚拟键盘模块：把按下的物理键映射到键盘布局上并高亮显示。
//!
//! # 与「击键回显」的分工
//!
//! | | 击键回显 | 虚拟键盘 |
//! |---|---|---|
//! | 回答的问题 | 刚才**打出了什么**（`Ctrl+C`） | 刚才**按的是哪个键位**（左 Ctrl 那颗 + C 那颗） |
//! | 形态 | 一串文本弹窗 | 一块常驻的键盘图 |
//! | 状态 | 历史列表 + 淡出 | 每个键位一个高亮计时 |
//!
//! 两者共用同一条输入通路（`Runtime::feed` → `tick`），互不干扰，可同时开。
//!
//! # 高亮：按住亮、松开灭
//!
//! 高亮是**开关**（`vk_cfg.highlight()`：面板 `defaults.highlight` 覆盖优先，未写过用配置字段），不暴露持续时长：按住期间常亮，松开**当帧**熄灭（松开即灭，恢复走事件不走定时帧——定时恢复会在宿主机负载下被饿帧放大成残留）。
//! 唯一的定时例外是滚轮（脉冲事件，没有"抬起"）：靠 [`MIN_VISIBLE_SEC`] 亮一下、`sweep` 收走（用户不可感知）。修饰键按着就一直亮。

pub mod asset;
pub mod composition;
pub mod defaults;
pub mod layout;
pub mod legacy;
pub(crate) mod plate;
pub(crate) mod plate_3d;
pub(crate) mod projection;
pub(crate) mod plate_geometry;
pub mod registry;
pub mod skin;
pub mod style;
pub mod vk_config;
pub mod widget;

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, OnceLock};

use self::layout::KeyDef;
use crate::core::color::Argb;
use crate::core::config::{Config, VirtualKeyboardSettings};
use crate::core::draw::DrawList;
use crate::core::events::{InputEvent, KeyCode};
use crate::core::geometry::{deskmat_extent, edge_inset, Point, Rect};
use crate::core::tick::Tick;
use crate::modules::Module;
use crate::platform::display::ScreenRect;

/// 滚轮脉冲至少可见这么久（秒）——内部兜底，不是用户参数。
///
/// 之后键盘/鼠标按键的松开**即灭**（恢复走事件，见 `KeyUp` 分支），本窗口只剩
/// 一个用户：滚轮是脉冲事件（没有"抬起"），只记一个时刻，需要窗口才能看见；
/// `sweep` 到点收走。
pub const MIN_VISIBLE_SEC: f64 = 0.05;

/// 鼠标停下多久（秒）后方向指示器回正。
///
/// 这段代码在 `tick`（清 `move_dir`）与 `next_change_ms`（约一帧把圆点画回正中）
/// 两处共用——分开写两个字面量迟早漂移：门报的唤醒点晚于清空点就会出现"回正那一帧
/// 没画出来，圆点卡在一边"的静默故障。
const MOVE_IDLE_SEC: f64 = 0.35;

/// 多边形键帽/底盘的描边笔宽（逻辑像素）。KeyOverlay 风格是粗白描边，
/// 比常规 1px 键帽更醒目；单独成常量便于对照调参。
/// ★ 矩形键帽描边已全局化（`defaults.borderWidth`，见渲染入口），本常量只剩
/// poly 轮廓件的独立语义（2026-12-15）。
pub const POLY_BORDER_W: f32 = 2.0;

/// 虚拟键盘画布适配器：坐标已是屏幕物理像素，直接落 DrawList。
struct VkPlateCanvas<'a> {
    list: &'a mut DrawList,
    dpi: f32,
}

impl plate::PlateCanvas for VkPlateCanvas<'_> {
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
        if color.a() > 0 && pts.len() >= 3 {
            self.list.fill_polygon(pts, color);
        }
    }
    fn stroke_poly(&mut self, pts: &[Point], width: f32, color: Argb) {
        if color.a() > 0 && pts.len() >= 2 {
            let mut ring = Vec::with_capacity(pts.len() + 1);
            ring.extend_from_slice(pts);
            ring.push(pts[0]);
            self.list.draw_polyline_ref(&ring, width, color);
        }
    }
    fn fill_round_rect(&mut self, rect: Rect, radius: f32, color: Argb) {
        if color.a() > 0 {
            self.list.fill_round_rect(rect, radius, color);
        }
    }
    fn stroke_round_rect(&mut self, rect: Rect, radius: f32, width: f32, color: Argb) {
        if color.a() > 0 {
            self.list.stroke_round_rect(rect, radius, width, color);
        }
    }
    fn image(&mut self, bmp: std::rc::Rc<crate::core::image::RgbaBitmap>, rect: Rect, alpha: f32) {
        self.list.image(bmp, rect, alpha);
    }
    fn text_in_box(&mut self, rect: Rect, text: &str, font: f32, color: Argb, italic: bool) {
        self.list
            .text_in_box_italic(rect, text, font, color, None, italic);
    }
    fn fill_circle(&mut self, center: Point, radius: f32, color: Argb) {
        self.list.fill_circle(center, radius, color);
    }
    fn stroke_ring(&mut self, center: Point, radius: f32, width: f32, color: Argb) {
        self.list.stroke_ellipse(
            Rect::new(center.x - radius, center.y - radius, radius * 2.0, radius * 2.0),
            width,
            color,
        );
    }
}

/// 把归一化 0..1 顶点 + 外接矩形 → 世界坐标点串（顺时针闭合由调用方负责）。
fn poly_points(poly: &[(f32, f32)], rect: Rect) -> Vec<Point> {
    poly.iter()
        .map(|(nx, ny)| Point::new(rect.x + nx * rect.w, rect.y + ny * rect.h))
        .collect()
}

/// 当前配置的三维视角。
fn view_of(s: &VirtualKeyboardSettings) -> projection::View {
    projection::View {
        rot_x: s.view_rot_x,
        rot_y: s.view_rot_y,
        rot_z: s.view_rot_z,
    }
}

/// 3D 路径的场景投影：**绘制与命中区发布共用这一份**。
///
/// 两处各算一次迟早漂移，漂移的症状正是「看得见的键帽点不中」。
fn projection_of(view: projection::View, g: &Geom) -> projection::Projection {
    let (ext_w, ext_h) = g.plate.shifted_extent();
    let scene_w = g.w.max(ext_w).max(1.0);
    let scene_h = g.h.max(ext_h).max(1.0);
    let dest = Rect::new(g.x0, g.y0, scene_w, scene_h);
    projection::Projection::fit(view, (scene_w, scene_h), dest)
}

/// 投影后的键帽轮廓 → 命中区条目（外接矩形 + 归一化多边形）。
///
/// `HitKey` 的多边形是相对自身外接矩形归一化的，所以投影四边形（乃至凹多边形）
/// 都能被精确表达，不必退化成轴对齐外接矩形。
///
/// 退化（非有限坐标、零面积）返回 `None`：这种键帽投影后没有可点面积，
/// 发布一个零尺寸矩形只会白占一次线性扫描。
fn projected_hit_key(
    code: KeyCode,
    pts: &[Point],
) -> Option<crate::platform::input::hit::HitKey> {
    if pts.len() < 3 {
        return None;
    }
    let mut x0 = f32::MAX;
    let mut y0 = f32::MAX;
    let mut x1 = f32::MIN;
    let mut y1 = f32::MIN;
    for p in pts {
        if !p.x.is_finite() || !p.y.is_finite() {
            return None;
        }
        x0 = x0.min(p.x);
        y0 = y0.min(p.y);
        x1 = x1.max(p.x);
        y1 = y1.max(p.y);
    }
    let (w, h) = (x1 - x0, y1 - y0);
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let poly = pts
        .iter()
        .map(|p| ((p.x - x0) / w, (p.y - y0) / h))
        .collect();
    Some(crate::platform::input::hit::HitKey {
        code,
        rect: Rect::new(x0, y0, w, h),
        poly: Some(poly),
    })
}

/// 键位在屏幕上的落点（物理像素）。
#[derive(Clone, Debug, PartialEq)]
pub struct KeyBox {
    pub rect: Rect,
    /// 当前高亮强度 0..=1（0 = 未按）。**只驱动视觉**：按下色/发光/按下图切换（开关式：按住亮、松开当帧灭，没有淡出斜坡）。
    pub glow: f32,
    /// 当前是否**物理按住**（`held` 或滚轮脉冲窗口）。**只驱动几何下沉**：
    /// 按住即沉、松开即弹，与高亮 `glow` 互不影响（拆开；历史上的 `hold` 字段已删）。
    pub down: bool,
    /// 要显示的图例。
    pub label: String,
    /// 布局里的键定义：键码、样式名、单键圆角都从它来。
    pub key: KeyDef,
}

impl KeyBox {
    /// 物理键码。
    pub fn code(&self) -> KeyCode {
        self.key.code
    }
}

/// 桌布柔光位图缓存（与键盘桌宠共用 `deskmat_glow_bitmap`，按尺寸/圆角/颜色记账）。
struct VkDeskmatCache {
    key: (u32, u32, u32, u32, u32),
    bmp: std::rc::Rc<crate::core::image::RgbaBitmap>,
}

/// 虚拟键盘模块。
pub struct VirtualKeyboardModule {
    /// 虚拟桌面矩形（物理像素）。由 Runtime 每帧注入。
    screen: ScreenRect,
    /// 挂钟起点。高亮计时基于真实时间，不能用帧时钟（停帧期间它不走）。
    clock_start: std::time::Instant,
    /// 最近一次按下/松开的时刻（挂钟秒）。按住期间随按下事件写入、松开事件即刻移除
    /// 独立存活于窗口的只有滚轮脉冲（`sweep` 清过期项）。
    press_at: HashMap<KeyCode, f64>,
    /// 当前物理按住的键。
    held: HashSet<KeyCode>,
    /// Shift 是否处于按下态（决定图例取 `shift` 还是 `base`）。
    shift: bool,
    /// 最近一次 tick 看到的「按键高亮开关」。`next_change_ms` 拿不到 config，
    /// 只能由 tick 顺手存下来（改动来自面板时下一帧就生效）。
    highlight: bool,
    /// 当前方案是否含滚轮键帽（见 [`Self::wants_wheel`]）。
    wants_wheel: bool,
    /// 当前方案是否含鼠标按键键帽（见 [`Self::wants_mouse`]）。
    wants_mouse: bool,
    /// 当前方案是否带方向指示器（`indicator != none`）。
    ///
    /// 由 `tick` 每帧顺手刷新，供 `Runtime::sync_input_gate` 决定要不要为虚拟键盘
    /// 放行 MouseMove —— 圆点/箭头要跟随移动，而这条事件在穿透态会被通用鼠标门
    /// 丢弃（详见 `runtime::VK_MOUSE_MOVE_ARMED`）。
    wants_move_indicator: bool,
    /// 最近一次鼠标移动方向（屏幕坐标单位向量，静止归零）。供机身中央的方向指示器用。
    move_dir: (f32, f32),
    /// 上一次 MouseMove 的坐标，用于求位移方向。
    last_mouse: Option<(i32, i32)>,
    /// 最近一次 MouseMove 的挂钟时刻（秒）。静止超过阈值后方向指示器回正。
    move_at: f64,
    /// 性能：缓存 `VkConfig::load` 的结果。持续按键时每帧重建它
    /// （两次 `resolver` + `controls_of`）纯属浪费——绘制不用面板控件，
    /// 配置不变时复用即可。key 是 settings 本身（PartialEq），变则重建。
    ///
    /// ★ 缓存里存 **`Rc<VkConfig>`**，不存裸 `VkConfig`（修）。旧注释写
    /// "`VkConfig` 内部多为 `Rc`，clone 只增引用计数"——只对了 `composition` 一项：
    /// `resolver.body` 是 `BTreeMap<String, RoleStyleDoc>` + `tokens`，`values` 是
    /// `HashMap<Bind, ParamValue>`，`controls` 是 `Vec<ControlDef>`（每项两个 `String`），
    /// 三者都是**深拷贝**。而 `vk_cfg_cached` 每帧至少被 tick / draw / 命中区发布
    /// 各调一次——三次深拷贝/帧，换来的只是只读查询。改成 `Rc` 后命中路径零分配。
    cfg_cache: RefCell<Option<(VirtualKeyboardSettings, std::rc::Rc<vk_config::VkConfig>)>>,
    /// 桌布柔光位图缓存（配置/几何不变时复用）。
    deskmat_cache: RefCell<Option<VkDeskmatCache>>,
    /// 当前桌布开关与颜色（来自 `keyboard_pet.deskmat_*`，`new`/`tick` 同步）：
    /// 供 `draw` 与 `layout_world_bounds_with` 共用同一份，直播包围盒才不会裁掉柔光边。
    deskmat_on: bool,
    deskmat_fill: Argb,
    /// 3D 投影下的键帽文字位图缓存。
    text_cache: plate_3d::TextCache,
    /// 浏览器源静态键盘烘焙的失效代数。资产热重载 / 配置重建时递增：
    /// 仅靠 `Rc::as_ptr` 做身份会被分配器复用骗成假命中（同 web_out 的 FrameReuse 教训）。
    bake_epoch: Cell<u64>,
}

/// 坏桌布颜色串是否该打日志：同值只告警一次。
///
/// `deskmat_from_config` 每帧 `tick` 都会重新解析同一份配置，不去重的话一个坏
/// 十六进制串会按帧刷 WARN，把日志冲成一片。返回 true 表示该值第一次出现。
fn should_warn_bad_deskmat(last: &mut Option<String>, raw: &str) -> bool {
    if last.as_deref() == Some(raw) {
        return false;
    }
    *last = Some(raw.to_string());
    true
}

fn deskmat_from_config(config: &Config) -> (bool, Argb) {
    static LAST_WARNED: OnceLock<Mutex<Option<String>>> = OnceLock::new();
    // 空串 = 显式关闭（与桌宠侧同语义）：直接透明，不解析、不打日志。
    // 出厂就是空串，若在这里回落出厂色，每帧 tick 都会刷一条“解析失败”WARN。
    let raw = config.keyboard_pet.deskmat_fill.trim();
    if raw.is_empty() {
        return (false, Argb::TRANSPARENT);
    }
    let on = config.keyboard_pet.deskmat_enabled;
    let fill = Argb::parse_hex(raw)
        .or_else(|| {
            let slot = LAST_WARNED.get_or_init(|| Mutex::new(None));
            let mut last = match slot.lock() {
                Ok(guard) => guard,
                Err(poisoned) => poisoned.into_inner(),
            };
            if should_warn_bad_deskmat(&mut last, raw) {
                log::warn!("桌布颜色 {raw} 解析失败，回落内建桌布色");
            }
            Argb::parse_hex(crate::core::config::KEYBOARD_PET_DESKMAT_FILL_DEFAULT)
        })
        .unwrap_or(Argb::TRANSPARENT);
    (on, fill)
}

impl VirtualKeyboardModule {
    pub fn new(config: &Config) -> Self {
        let (deskmat_on, deskmat_fill) = deskmat_from_config(config);
        Self {
            screen: ScreenRect::FALLBACK,
            clock_start: std::time::Instant::now(),
            press_at: HashMap::new(),
            held: HashSet::new(),
            shift: false,
            // 与 `default_vk_highlight()` 一致：模块创建到第一次 tick 之间若用别的值，
            // 首帧判定会与用户设定不一致。
            highlight: true,
            wants_wheel: false,
            wants_mouse: false,
            wants_move_indicator: false,
            move_dir: (0.0, 0.0),
            last_mouse: None,
            move_at: 0.0,
            cfg_cache: RefCell::new(None),
            deskmat_cache: RefCell::new(None),
            deskmat_on,
            deskmat_fill,
            text_cache: RefCell::new(HashMap::new()),
            bake_epoch: Cell::new(0),
        }
    }

    /// 当前方案里有没有滚轮键帽（`WheelUp`/`WheelDown`）。
    ///
    /// 由 `tick` 每帧顺手刷新（tick 本来就要构建 `VkConfig`），供
    /// `Runtime::sync_input_gate` 决定是否武装滚轮门 —— 方案里没有滚轮键帽就不
    /// 转发滚轮，省掉"每滚一格唤醒一帧"的开销。
    pub fn wants_wheel(&self) -> bool {
        self.wants_wheel
    }

    /// 当前方案里有没有鼠标按键键帽（左/右/中/侧键）。
    ///
    /// 同样由 `tick` 每帧刷新，供 `Runtime::sync_input_gate` 决定要不要为虚拟键盘
    /// 打开**鼠标按下/抬起**的门。
    ///
    /// ★★ 这条门**不受「鼠标穿透」影响**（修）：穿透只决定"点键帽要不要
    /// 注入真实按键"，而"点亮键帽"是另一回事，它只依赖"有没有收到这条鼠标事件"。
    /// 焊在一起的下场是：勾着穿透的方案（WASD 游戏板出厂即勾）鼠标键帽永远不亮。
    pub fn wants_mouse(&self) -> bool {
        self.wants_mouse
    }

    /// 当前方案是否带方向指示器（圆点/箭头）—— 供输入门决定要不要放行 MouseMove。
    ///
    /// 与 `wants_mouse` 分开：带鼠标键帽但没指示器的方案仍不该为了圆点收高频移动事件。
    pub fn wants_move_indicator(&self) -> bool {
        self.wants_move_indicator
    }

    /// 注入当前虚拟桌面矩形。
    pub fn set_screen(&mut self, screen: ScreenRect) {
        self.screen = screen;
    }

    /// 当前挂钟时间（秒）。
    pub fn now_s(&self) -> f64 {
        self.clock_start.elapsed().as_secs_f64()
    }

    /// 直接记一次按下 / 抬起（**不经过输入事件**）。
    ///
    /// 给「点键帽」那条路用：那里已经用 `hit::claim` 判过命中、并且**主动吃掉了**
    /// 这条鼠标事件（不给拖尾留一笔），事件就不会再经 `tick` 进来 —— 不在这里记一笔，
    /// 点的那颗键帽自己反而不亮（修：鼠标键帽正是如此，点了完全没反应）。
    ///
    /// `down = false` 只是松开：高亮立即熄灭（松开即灭，与 KeyUp 同语义）。
    pub fn note_press(&mut self, code: KeyCode, down: bool) {
        let now = self.now_s();
        if down {
            self.held.insert(code);
            self.press_at.insert(code, now);
        } else {
            self.held.remove(&code);
            self.press_at.remove(&code);
        }
    }

    /// 是否还有任何键在亮（帧门用）。高亮关掉后不必再为它出帧。
    pub fn has_glow(&self) -> bool {
        self.highlight && (!self.held.is_empty() || !self.press_at.is_empty())
    }

    /// 浏览器源静态键盘烘焙用：此刻整块键盘是否处于"完全静止"态。
    ///
    /// `glow_of` / `is_physically_down` 都是二值（无淡出斜坡，见下方注释），
    /// 故 `press_at`/`held` 为空且 `move_dir` 归零时，绘制结果与挂钟无关，
    /// 可以安全地把整板烘焙成一张位图跨帧复用。新增动态画法默认不进这里 →
    /// 回退原全量路径（与 `render_reuse_hash` 的保守哲学一致）。
    pub(crate) fn is_static_idle(&self) -> bool {
        self.press_at.is_empty() && self.held.is_empty() && self.move_dir == (0.0, 0.0)
    }

    /// 烘焙身份的运行态部分：`shift` 决定图例取 base/shift，
    /// `bake_epoch` 在资产热重载 / 配置重建时递增，避免地址复用假命中。
    ///
    pub(crate) fn bake_state(&self) -> (bool, u64) {
        (self.shift, self.bake_epoch.get())
    }

    /// 下次画面会变的时刻距现在多少毫秒；`None` = 已经静止。
    ///
    /// 高亮是"按住亮、松开当帧灭"，没有淡出斜坡。唯一需要定时的只剩滚轮脉冲的
    /// [`MIN_VISIBLE_SEC`] 窗口（`sweep` 只在 tick 里跑，没输入就不会被唤醒）；
    /// 键盘/鼠标的松开恢复走事件，不在这里定时。
    pub fn next_change_ms(&self) -> Option<u32> {
        // ★ 方向指示器也要"约一帧"：鼠标停下 0.35s 后 tick 会把 move_dir 清零，
        // 若这里不报那一帧，圆点就永久卡在最后的偏移处（分层窗帧间不清缓冲）。
        let move_left_ms = if self.move_dir != (0.0, 0.0) {
            Some(
                ((self.move_at + MOVE_IDLE_SEC - self.now_s()) * 1000.0)
                    .ceil()
                    .max(0.0) as u32,
            )
        } else {
            None
        };
        if self.press_at.is_empty() {
            return move_left_ms;
        }
        // 高亮关闭时仍可能有滚轮脉冲的**几何下沉**到期需要 sweep；不能提前返回，
        // 否则没有其它输入时按键会一直停在下沉位置。
        if !self.held.is_empty() {
            // 按住期间画面不变，但滚轮脉冲、超时收尾仍需要帧——没有定时点可报，
            // 只能让调用方按低频轮询（0 = 现在就再出一帧，会把 CPU 钉满）。
            // ★ 间隔取 `MIN_VISIBLE_SEC`（50ms）而不是 100ms——滚轮脉冲的
            // 可见窗口就是 50ms，100ms 会让脉冲多拖亮最多 50ms。 后松开
            // 恢复走事件，不依赖这里的轮询。
            let floor_ms = (MIN_VISIBLE_SEC * 1000.0) as u32;
            return Some(move_left_ms.map_or(floor_ms, |ms| ms.min(floor_ms)));
        }
        let now = self.now_s();
        let soonest = self
            .press_at
            .values()
            .map(|at| at + MIN_VISIBLE_SEC - now)
            .filter(|left| *left > 0.0)
            .fold(f64::MAX, f64::min);
        let glow_ms = if soonest == f64::MAX {
            None
        } else {
            Some((soonest * 1000.0).ceil().max(1.0) as u32)
        };
        match (glow_ms, move_left_ms) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        }
    }

    /// 处理一条输入事件。
    fn on_event(&mut self, ev: &InputEvent) {
        let now = self.now_s();
        match *ev {
            InputEvent::KeyDown { key, mods, .. } => {
                // ★ 归一到布局表里的形态再记：捕获层给的 `Char` 已按 Shift 修正
                // （Shift+1 → `'!'`），而表里存的是 `'1'`。不归一就永远匹配不上。
                let code = normalize(key);
                self.shift = mods.shift || self.shift;
                self.held.insert(code);
                self.press_at.insert(code, now);
            }
            InputEvent::KeyUp { key, mods, .. } => {
                let code = normalize(key);
                self.shift = mods.shift;
                self.held.remove(&code);
                // ★ 松开即灭（见模块头）：恢复走**事件**（本帧直接画 Idle），不靠
                // [`MIN_VISIBLE_SEC`] 定时帧——定时唤醒会被宿主机饿帧推迟成 ~0.9s 残留。
                self.press_at.remove(&code);
            }
            // 鼠标按键：左/右/中/侧键（方案里写对应键码的键帽都会亮）。滚轮在
            // 下面单独处理（脉冲事件）。
            InputEvent::MouseDown { button, .. } => {
                let Some(code) = mouse_code(button) else {
                    return;
                };
                self.held.insert(code);
                self.press_at.insert(code, now);
            }
            InputEvent::MouseUp { button, .. } => {
                let Some(code) = mouse_code(button) else {
                    return;
                };
                // ★ 松开即灭，同 KeyUp（见上）。
                self.held.remove(&code);
                self.press_at.remove(&code);
            }
            // 滚轮是**脉冲**事件（没有对应的"抬起"）：只记一次按下时刻，靠
            // [`MIN_VISIBLE_SEC`] 窗口亮一下（sweep 会收走）。横向倾斜不高亮 —— 键帽里没有它。
            InputEvent::MouseWheel {
                delta, horizontal, ..
            } if !horizontal => {
                if let Some(code) = wheel_code(delta) {
                    self.press_at.insert(code, now);
                }
            }
            // ★ 方向指示器：用相邻两次 MouseMove 的位移求移动方向（单位向量）。
            // 位移过小（抖动/静止）视为无方向。这里只记方向，不参与高亮时间线。
            InputEvent::MouseMove { x, y, .. } => {
                if let Some((px, py)) = self.last_mouse {
                    let dx = x - px;
                    let dy = y - py;
                    let len = (dx as f32).hypot(dy as f32);
                    if len > 1.5 {
                        self.move_dir = (dx as f32 / len, dy as f32 / len);
                    }
                }
                self.last_mouse = Some((x, y));
                self.move_at = now;
            }
            _ => {}
        }
        if self.held.contains(&KeyCode::LShift) || self.held.contains(&KeyCode::RShift) {
            self.shift = true;
        }
    }

    /// 当前是否**物理按住**（几何下沉的唯一驱动源，与高亮 `glow` 解耦）。
    ///
    /// - 普通键/鼠标键：`held` 集合里有就是按住 —— 按住即沉、抬起即弹，
    ///   所以快速敲击也只在真实按住的那几帧下沉。
    /// - 滚轮是脉冲（无 keydown/keyup）：用 [`MIN_VISIBLE_SEC`] 短窗口兜底，
    ///   保证"至少看得见一次下沉"。
    fn is_physically_down(&self, code: KeyCode, now: f64) -> bool {
        if self.held.contains(&code) {
            return true;
        }
        if matches!(code, KeyCode::WheelUp | KeyCode::WheelDown) {
            return self
                .press_at
                .get(&code)
                .is_some_and(|at| now - *at <= MIN_VISIBLE_SEC);
        }
        false
    }

    /// 一个键当前的高亮强度（0 或 1，没有淡出）。
    fn glow_of(&self, code: KeyCode, now: f64, highlight: bool) -> f32 {
        if !highlight {
            return 0.0;
        }
        if self.held.contains(&code) {
            return 1.0;
        }
        // 松开后只保留最小可见窗口；边界与 sweep/next_change_ms 统一为 `delta >= MIN` 即灭。
        self.press_at.get(&code).map_or(0.0, |at| {
            if now - *at < MIN_VISIBLE_SEC {
                1.0
            } else {
                0.0
            }
        })
    }

    /// 清掉已经过了最小可见窗口的键。每帧调一次，否则 `press_at` 会无限增长。
    fn sweep(&mut self, now: f64) {
        let dead: Vec<KeyCode> = self
            .press_at
            .iter()
            .filter(|(k, at)| !self.held.contains(k) && now - *at >= MIN_VISIBLE_SEC)
            .map(|(k, _)| *k)
            .collect();
        for k in dead {
            self.press_at.remove(&k);
        }
    }

    /// 用注入的"是否物理按住"判据清掉 `held` 里丢失 `WM_KEYUP` 造成的滞留键——残留的
    /// 真因（keyup 丢了 → `glow_of` 恒 1.0）。判据由 `runtime` 注入 `GetAsyncKeyState`，
    /// 模块不碰 OS（否则合成事件单测随真机键态翻红）；测试传桩闭包即可。
    pub(crate) fn reconcile_held(&mut self, physically_down: impl Fn(KeyCode) -> bool) {
        self.held.retain(|code| physically_down(*code));
        // ★ 纠偏 shift：`shift` 是独立字段，只在 on_event 的 KeyDown/KeyUp 里改写。
        // 若 Shift 的 WM_KEYUP 丢了（UAC/提权窗口常见），held 已被上面剔除、高亮正确熄灭，
        // 但 self.shift 仍停在 true —— 所有可上档键会永久显示上档字符（'!' 而非 '1'）。
        // 以 held 为准重算，让 OS 实时键态成为 shift 的唯一真相源（判据同 on_event 末尾）。
        self.shift = self.held.contains(&KeyCode::LShift) || self.held.contains(&KeyCode::RShift);
    }
}

impl Module for VirtualKeyboardModule {
    fn enabled(&self, config: &Config) -> bool {
        config.virtual_keyboard.enabled
    }

    fn tick(&mut self, _tick: &Tick, config: &Config, input: &Option<InputEvent>) {
        let (deskmat_on, deskmat_fill) = deskmat_from_config(config);
        if self.deskmat_on != deskmat_on || self.deskmat_fill != deskmat_fill {
            self.bake_epoch.set(self.bake_epoch.get() + 1);
        }
        self.deskmat_on = deskmat_on;
        self.deskmat_fill = deskmat_fill;
        // 关着的期间也要把事件吞掉、状态清干净：否则重新打开时会看到一堆
        // 几分钟前按过的键还亮着。
        if !config.virtual_keyboard.enabled {
            if !self.press_at.is_empty() || !self.held.is_empty() {
                self.press_at.clear();
                self.held.clear();
                self.shift = false;
            }
            return;
        }
        // 高亮开关是方案控件（`defaults.highlight`）的目标 —— 走 VkConfig 才认方案里写的值。
        // ★ 改走缓存（与 draw 的 `vk_cfg_cached` 统一）：此前这里每帧 +
        // 每条输入事件都 `VkConfig::load`（compose + 两次 resolver + controls_of），
        // 还在 `load_with_catalog` 里**无条件清掉皮肤路径解析缓存**——同帧随后 draw
        // 重新逐键解析（每帧 208 次 String 分配 + 104 次 PathBuf 克隆；增补审查报告
        // ）。缓存按 settings 相等复用：settings 变化时重建仍会清缓存，
        // "补了皮肤图后切一次风格即可生效"的语义不变；资产热替换走另一条路
        // （`refresh_assets_if_changed` → `invalidate_asset_cache` → `clear_all_caches`），
        // 与本缓存互不干扰。
        let vk_cfg = self.vk_cfg_cached(&config.virtual_keyboard);
        self.highlight = vk_cfg.highlight();
        // 顺手刷新两道门的标记（tick 本来就构建了 VkConfig，不额外解析）。
        self.wants_wheel = vk_cfg.wants_wheel();
        self.wants_mouse = vk_cfg.wants_mouse();
        self.wants_move_indicator = vk_cfg
            .layout()
            .indicator
            .as_ref()
            .is_some_and(|ind| ind.style != "none");
        let now = self.now_s();
        if let Some(ev) = input {
            self.on_event(ev);
        }
        self.sweep(now);
        // 鼠标停下 MOVE_IDLE_SEC 后方向指示器回正（圆点居中 / 四箭等亮）。
        // 只在该布局真的有指示器时关心，避免无谓计时。
        if self.move_dir != (0.0, 0.0) && now - self.move_at > MOVE_IDLE_SEC {
            self.move_dir = (0.0, 0.0);
        }
    }

    fn draw(&self, list: &mut DrawList, config: &Config) {
        let s: &VirtualKeyboardSettings = &config.virtual_keyboard;
        if !s.enabled || config.keyboard_pet.enabled {
            return;
        }
        let vk_cfg = self.vk_cfg_cached(s);
        let boxes = self.layout_boxes_with(s, &vk_cfg);
        if boxes.is_empty() {
            return;
        }
        let dpi = crate::platform::display::dpi_scale();
        let caps = crate::platform::win_util::caps_lock_on();
        let g = self.geom(s, &vk_cfg);
        let view = view_of(s).clamped();
        let shift = self.shift;

        if view.is_identity() {
            // ── 平面快路径：物理像素吸附 + DrawList 原生圆角/文字 ──
            if self.deskmat_on && self.deskmat_fill.a() > 0 && g.w > 1.0 && g.h > 1.0 {
                let color = self.deskmat_fill;
                let extra = deskmat_extent(g.w, g.h);
                let mat = Rect::new(
                    g.x0 - extra,
                    g.y0 - extra,
                    g.w + extra * 2.0,
                    g.h + extra * 2.0,
                );
                let band = (extra * 0.9).max(4.0);
                let bmp = self.deskmat_bitmap(mat, g.h * 0.14, color, band);
                if !bmp.is_empty() {
                    // ★ 桌布**跟随不透明度**（用户口径）：不透明度管"这块板有多透"，
                    // 桌布是板的最底一层；不跟随会出现"键帽透了、底下更大的深色垫子
                    // 还实着"，正好挡住用户想看穿的东西。两路键盘四条路径同一口径。
                    list.push_alpha(vk_cfg.opacity());
                    list.image(bmp, mat, 1.0);
                    list.pop_alpha();
                }
            }
            let labels: Vec<String> = g
                .plate
                .keys
                .iter()
                .map(|kg| vk_cfg.resolve_label(&kg.def, shift, caps))
                .collect();
            let now = self.now_s();
            let keys: Vec<plate::PlateKey> = g
                .plate
                .keys
                .iter()
                .zip(labels.iter())
                .map(|(kg, label)| plate::PlateKey {
                    rect: g.place_rect(kg.rect),
                    def: &kg.def,
                    label: label.as_str(),
                    glow: self.glow_of(kg.def.code, now, vk_cfg.highlight()),
                    down: self.is_physically_down(kg.def.code, now),
                    poly: kg.def.poly.as_deref(),
                })
                .collect();
            let backdrop = g.plate.backdrop.as_ref().map(|b| plate::PlateBackdrop {
                rect: g.place_rect(b.rect),
                poly: b.poly.as_deref(),
                role: b.role.as_str(),
                radius: (b.raw_radius * vk_cfg.scale() * dpi).max(0.0),
            });
            let indicator = g.plate.indicator.as_ref().map(|i| plate::PlateIndicator {
                center: g.place_point(i.center.0, i.center.1),
                diameter: i.diameter,
                style: i.style.as_str(),
                role: i.role.as_str(),
            });
            let spec = plate::PlateDraw {
                keys: &keys,
                backdrop,
                indicator,
                move_dir: self.move_dir,
                caps,
                compact: false,
                show_legends: true,
            };
            let mut canvas = VkPlateCanvas { list, dpi };
            plate::draw_plate(&mut canvas, &*vk_cfg, &spec);
            return;
        }

        // ── 3D 投影路径：与桌宠共用 Projection；整块键盘装进平面时的同一块目标盒 ──
        let proj = projection_of(view, &g);
        let (ext_w, ext_h) = g.plate.shifted_extent();
        let scene_w = g.w.max(ext_w).max(1.0);
        let scene_h = g.h.max(ext_h).max(1.0);
        let mut canvas = plate_3d::ProjectedVkCanvas::new(list, &proj, dpi, &self.text_cache);
        if self.deskmat_on && self.deskmat_fill.a() > 0 && scene_w > 1.0 && scene_h > 1.0 {
            let color = self.deskmat_fill;
            let extra = deskmat_extent(scene_w, scene_h);
            let mat = Rect::new(
                -extra,
                -extra,
                scene_w + extra * 2.0,
                scene_h + extra * 2.0,
            );
            let band = (extra * 0.9).max(4.0);
            let bmp = self.deskmat_bitmap(mat, scene_h * 0.14, color, band);
            if !bmp.is_empty() {
                // 与平面路径同口径：桌布吃键盘不透明度。
                plate::PlateCanvas::push_alpha(&mut canvas, vk_cfg.opacity());
                plate::PlateCanvas::image(&mut canvas, bmp, mat, 1.0);
                plate::PlateCanvas::pop_alpha(&mut canvas);
            }
        }
        let labels: Vec<String> = g
            .plate
            .keys
            .iter()
            .map(|kg| vk_cfg.resolve_label(&kg.def, shift, caps))
            .collect();
        let now = self.now_s();
        let keys: Vec<plate::PlateKey> = g
            .plate
            .keys
            .iter()
            .zip(labels.iter())
            .map(|(kg, label)| plate::PlateKey {
                rect: kg.rect,
                def: &kg.def,
                label: label.as_str(),
                glow: self.glow_of(kg.def.code, now, vk_cfg.highlight()),
                down: self.is_physically_down(kg.def.code, now),
                poly: kg.def.poly.as_deref(),
            })
            .collect();
        let backdrop = g.plate.backdrop.as_ref().map(|b| plate::PlateBackdrop {
            rect: b.rect,
            poly: b.poly.as_deref(),
            role: b.role.as_str(),
            radius: (b.raw_radius * vk_cfg.scale() * dpi).max(0.0),
        });
        let indicator = g.plate.indicator.as_ref().map(|i| plate::PlateIndicator {
            center: i.center,
            diameter: i.diameter,
            style: i.style.as_str(),
            role: i.role.as_str(),
        });
        let spec = plate::PlateDraw {
            keys: &keys,
            backdrop,
            indicator,
            move_dir: self.move_dir,
            caps,
            compact: false,
            show_legends: true,
        };
        plate::draw_plate(&mut canvas, &*vk_cfg, &spec);
    }
}

impl VirtualKeyboardModule {
    /// 性能开关：翻 `false` 回到"每帧重建 VkConfig"的旧行为（回退锚点）。
    pub(crate) const VK_CFG_CACHE: bool = true;

    /// 取当前 settings 对应的 VkConfig，配置不变则复用缓存。
    ///
    /// 旧实现每帧 `VkConfig::load(s)`：内部做 `compose`、构建两次 `composition.resolver`，
    /// 还生成 `controls_of`（面板控件定义，绘制根本不用）。持续按键时每帧都付这笔钱。
    /// settings 是 `PartialEq`，相等即复用。
    ///
    /// ★ 返回 `Rc<VkConfig>`：命中路径只增一次引用计数。旧版在这里 `clone()` 整份
    /// `VkConfig`——`resolver.body`（BTreeMap）、`values`（HashMap）、`controls`（Vec）
    /// 全是深拷贝，而 tick / draw / 命中区发布每帧各要一次（见 `cfg_cache` 的字段注释）。
    pub(crate) fn vk_cfg_cached(
        &self,
        s: &VirtualKeyboardSettings,
    ) -> std::rc::Rc<vk_config::VkConfig> {
        if !Self::VK_CFG_CACHE {
            return std::rc::Rc::new(vk_config::VkConfig::load(s));
        }
        // 不在 if-let scrutinee 里持有 borrow（门禁 `no_refcell_borrow_in_a_let_chain` 禁止）：
        // 先借出来判断，命中就 clone 句柄后立刻释放 borrow 再返回。
        let hit = {
            let cache = self.cfg_cache.borrow();
            match cache.as_ref() {
                Some((cached_s, cached_cfg)) if cached_s == s => Some(cached_cfg.clone()),
                _ => None,
            }
        };
        if let Some(cfg) = hit {
            return cfg;
        }
        self.bake_epoch.set(self.bake_epoch.get() + 1);
        let cfg = std::rc::Rc::new(vk_config::VkConfig::load(s));
        *self.cfg_cache.borrow_mut() = Some((s.clone(), cfg.clone()));
        cfg
    }

    /// 资产目录变化（热重载）：丢弃配置缓存与全部皮肤缓存，逼下一帧重新解码。
    ///
    /// 同名皮肤图被替换时 settings 不变，`vk_cfg_cached` 会一直复用旧 VkConfig
    /// （内含旧位图），mtime 检测根本没机会跑（用户实测）。上层
    /// `Runtime::refresh_assets_if_changed` 在资产变化时调这里强制刷新。
    pub(crate) fn invalidate_asset_cache(&self) {
        // ★ 先作废 catalog 缓存，再丢 VkConfig——顺序反了的话，下一帧
        // 重建 VkConfig 时 `load_catalog_cached` 仍命中变更前 ≤500ms 的旧目录，
        // 旧外观又被回填进 cfg_cache 长期驻留。
        registry::clear_catalog_cache();
        *self.cfg_cache.borrow_mut() = None;
        self.deskmat_cache.borrow_mut().take();
        self.text_cache.borrow_mut().clear();
        self.bake_epoch.set(self.bake_epoch.get() + 1);
        skin::clear_all_caches();
    }

    /// 发布点击命中区给鼠标钩子线程（见 `platform/input/hit`）。
    ///
    /// 判据只有两条：**键盘开着** 且 **没勾「鼠标穿透」**。其余情况发布非活跃标记，
    /// 钩子那边一律放行（点击照常落到下面的窗口）。
    ///
    /// ★ **不再看控制面板开没开**（二次修订）。面板占着时把命中区整体关掉，
    /// 是当初为"HEX 框点不进去"打的补丁；但那个补丁是**全局**的——只要面板还开着，键盘
    /// 就永远点不动，而且**与「鼠标穿透」勾不勾无关**（`panel_open` 在判据最前面短路）。
    /// 用户实测报的正是"无论是否勾选，永远具有鼠标穿透效果"。
    ///
    /// 正解是**按落点**让路：点在面板 / 取色器弹窗 / 贴图窗这些**我们自己的窗口**上时，
    /// 钩子本来就不该吞（见 `platform/input/hit::claim` 里的 `over_our_window`）。
    /// 面板与键帽重叠 → 这次点击归面板；不重叠 → 键帽照常可点。两条都要成立，
    /// 而只有"看落点"能同时满足。
    ///
    /// 每帧调用：`hit::publish` 内部对"内容没变"做了短路，键盘静止时只花一次比较。
    ///
    /// ★ 本函数**必须走 `vk_cfg_cached`，不许裸 `VkConfig::load`**（修）。
    /// 裸 `load` 有两笔按帧付的钱：
    /// ① 它内部做 `compose` + 两次 `resolver` + `controls_of`（命中区一个都不用）；
    /// ② 它**无条件** `skin::clear_resolve_cache()`——而本函数排在
    /// `Runtime::frame()` 的开头、`vk.draw()` 之前，于是 draw 那一帧里 165 颗键
    /// 要重新解析 `(style_id, decl)` 键（每次两个 `String` + 一个 `PathBuf`），
    /// 等于把 `vk.tick` 改走缓存（见 `vk_cfg_cached` 的注释）省下的钱又原样付回去。
    ///
    /// 走缓存后语义仍然成立：settings 变了 → 缓存失效 → 重建时照旧清一次解析缓存
    /// （"补了皮肤图、切一次风格即生效"这条不变）；同名皮肤图被替换时 settings 不变，
    /// 由 `invalidate_asset_cache()` 显式清 `cfg_cache` + `skin::clear_all_caches()`
    /// 覆盖——两条路径互不干扰。
    pub fn publish_hit_region(&self, s: &VirtualKeyboardSettings) {
        if !s.enabled || s.click_through {
            // `debug` 而非 `info`：这是**每帧**都会走到的分支（穿通常态 / 功能关闭），
            // 用 `info` 会把日志冲成一片（实测一次会话 9000+ 行，真信号全被淹了）。
            log::debug!(
                "publish_hit_region: active=false (enabled={}, click_through={})",
                s.enabled,
                s.click_through
            );
            crate::platform::input::hit::publish(Vec::new(), false);
            return;
        }
        let vk_cfg = self.vk_cfg_cached(s);
        // 非零视角下键帽是投影后的四边形：命中区必须走与绘制同一份投影，
        // 不能再以"非平面则空命中"代替（那样没勾穿透也点不动）。
        let hits = if view_of(s).is_identity() {
            self.layout_hits_with(s, &vk_cfg)
        } else {
            self.projected_hits_with(s, &vk_cfg)
        };
        log::debug!("publish_hit_region: active=true, {} keycaps", hits.len());
        crate::platform::input::hit::publish(hits, true);
    }

    /// 键盘在当前配置下占的**世界物理**矩形：所有键帽矩形的并集 + 一圈余量。
    ///
    /// 直播捕获窗的尺寸与摆位都从它来。★ 必须从**真实键帽矩形**取，而不是再拿
    /// 布局总宽×行高算一遍：两套几何迟早漂移，漂移的后果是窗比画面小——键帽被切边，
    /// 而用户只会看到"直播里键盘缺一条"。余量给键帽描边粗细留位置。
    /// 键盘没启用、或方案解析不出任何键帽时返回 `None`（= 没有该摆的窗）。
    ///
    /// ★ 走 `vk_cfg_cached`（理由同 `publish_hit_region` 的注释）：直播窗与浏览器源
    /// 按 33ms 轮询它，裸 `load` 等于 30 次/秒重建整份 VkConfig 并清掉皮肤路径缓存。
    pub fn layout_world_bounds(&self, s: &VirtualKeyboardSettings) -> Option<(f32, f32, f32, f32)> {
        if !s.enabled {
            return None;
        }
        let vk_cfg = self.vk_cfg_cached(s);
        self.layout_world_bounds_with(s, &vk_cfg)
    }

    /// 使用已有的 `VkConfig` 计算包围盒（测试与同一帧复用）。
    pub fn layout_world_bounds_with(
        &self,
        s: &VirtualKeyboardSettings,
        vk_cfg: &vk_config::VkConfig,
    ) -> Option<(f32, f32, f32, f32)> {
        if !s.enabled {
            return None;
        }
        let rects = self.layout_rects_with(s, vk_cfg);
        let mut x0 = f32::MAX;
        let mut y0 = f32::MAX;
        let mut x1 = f32::MIN;
        let mut y1 = f32::MIN;
        for (_code, r) in &rects {
            x0 = x0.min(r.x);
            y0 = y0.min(r.y);
            x1 = x1.max(r.x + r.w);
            y1 = y1.max(r.y + r.h);
        }
        // ★ 装饰底盘也要算进包围盒：鼠标机身通常比键位大，漏了它窗口/直播表面会把
        // 机身裁掉一圈。
        {
            let g = self.geom(s, vk_cfg);
            if let Some(bd) = g.plate.backdrop.as_ref() {
                let r = g.place_rect(bd.rect);
                x0 = x0.min(r.x);
                y0 = y0.min(r.y);
                x1 = x1.max(r.x + r.w);
                y1 = y1.max(r.y + r.h);
            }
            // ★ 方向指示器同理：自定义布局可以把它摆到键帽/底盘并集之外，
            // 漏算时直播窗与浏览器源会正好裁掉它。
            if let Some(ind) = g.plate.indicator.as_ref() {
                let half = ind.diameter / 2.0;
                let r = g.place_rect(Rect::new(
                    ind.center.0 - half,
                    ind.center.1 - half,
                    ind.diameter,
                    ind.diameter,
                ));
                x0 = x0.min(r.x);
                y0 = y0.min(r.y);
                x1 = x1.max(r.x + r.w);
                y1 = y1.max(r.y + r.h);
            }
        }
        if !(x1 > x0 && y1 > y0) {
            return None;
        }
        // ★ 桌布推广到虚拟键盘后，直播包围盒也要把柔光外沿包进来，否则直播窗/
        // 浏览器源会把桌布边缘裁掉一圈（与 `draw` 的外扩公式同源）。
        if self.deskmat_on && self.deskmat_fill.a() > 0 {
            let g = self.geom(s, vk_cfg);
            let extra = deskmat_extent(g.w, g.h);
            x0 = x0.min(g.x0 - extra);
            y0 = y0.min(g.y0 - extra);
            x1 = x1.max(g.x0 + g.w + extra);
            y1 = y1.max(g.y0 + g.h + extra);
        }
        // ★ 余量给**键帽描边粗细**（defaults.borderWidth，物理像素口径，几何内缩与
        // 笔宽同源，见 `cap_rects`）留位置；再 +2px 的抗锯齿兜底。
        let pad = vk_cfg.num(&vk_config::Bind::BorderWidth).max(0.5) + 2.0;
        Some((x0 - pad, y0 - pad, x1 - x0 + 2.0 * pad, y1 - y0 + 2.0 * pad))
    }

    /// 只算「键码 + 矩形」，不算图例、不查高亮。
    ///
    /// 命中区发布（[`publish_hit_region`](Self::publish_hit_region)）**每帧**都要一份
    /// 键位落点，而它只需要这两样东西。走 [`layout_boxes_with`](Self::layout_boxes_with)
    /// 会顺带每颗键克隆一次 `KeyDef`（两个 `String`）、每帧查一次 `GetKeyState`——
    /// 165 颗键 × 每次出帧，纯属白费。所以把几何部分单独摘出来。
    pub fn layout_rects_with(
        &self,
        s: &VirtualKeyboardSettings,
        vk_cfg: &vk_config::VkConfig,
    ) -> Vec<(KeyCode, Rect)> {
        let g = self.geom(s, vk_cfg);
        let mut out = Vec::with_capacity(g.plate.keys.len());
        for k in &g.plate.keys {
            out.push((k.def.code, g.place_rect(k.rect)));
        }
        out
    }

    /// 命中区专用：矩形 + 异形键的归一化多边形（与 `layout_rects_with` 同源几何）。
    ///
    /// 普通键 `poly=None`，不产生额外分配；只有鼠标左右键/滚轮这类造型件带顶点。
    pub fn layout_hits_with(
        &self,
        s: &VirtualKeyboardSettings,
        vk_cfg: &vk_config::VkConfig,
    ) -> Vec<crate::platform::input::hit::HitKey> {
        let g = self.geom(s, vk_cfg);
        let mut out = Vec::with_capacity(g.plate.keys.len());
        for k in &g.plate.keys {
            out.push(crate::platform::input::hit::HitKey {
                code: k.def.code,
                rect: g.place_rect(k.rect),
                poly: k.def.poly.clone(),
            });
        }
        out
    }

    /// 命中区专用（3D 视角）：把与绘制同一份投影套到每颗键帽的轮廓上。
    ///
    /// 顺序与绘制一致（布局行/键序，后者覆盖前者）；轮廓取异形键自己的
    /// `poly`，普通键取矩形四角。投影后按外接矩形归一化，交给 `hit` 精确判定。
    fn projected_hits_with(
        &self,
        s: &VirtualKeyboardSettings,
        vk_cfg: &vk_config::VkConfig,
    ) -> Vec<crate::platform::input::hit::HitKey> {
        let g = self.geom(s, vk_cfg);
        let proj = projection_of(view_of(s), &g);
        let mut out = Vec::with_capacity(g.plate.keys.len());
        for k in &g.plate.keys {
            let outline = match k.def.poly.as_deref() {
                Some(poly) => poly_points(poly, k.rect),
                None => vec![
                    Point::new(k.rect.x, k.rect.y),
                    Point::new(k.rect.x + k.rect.w, k.rect.y),
                    Point::new(k.rect.x + k.rect.w, k.rect.y + k.rect.h),
                    Point::new(k.rect.x, k.rect.y + k.rect.h),
                ],
            };
            let raw: Vec<(f32, f32)> = outline.iter().map(|p| (p.x, p.y)).collect();
            let projected = proj.project_poly(&raw);
            if let Some(hit) = projected_hit_key(k.def.code, &projected) {
                out.push(hit);
            }
        }
        out
    }

    /// 键位几何的公共骨架：单位尺寸、空隙、整个键盘的左上角。
    ///
    /// `layout_boxes`（要画）与 `layout_rects`（只要命中区）都从这里出发 —— 两条路
    /// 各算一遍几何迟早会漂移，而漂移的后果是「看得见的键帽」与「点得中的键帽」错位。
    fn geom(&self, s: &VirtualKeyboardSettings, vk_cfg: &vk_config::VkConfig) -> Geom {
        let lay = vk_cfg.layout();
        let dpi = crate::platform::display::dpi_scale();
        let unit = vk_cfg.unit() * dpi;
        let gap = vk_cfg.gap() * dpi;
        let plate = plate_geometry::PlateGeometry::build(lay, unit, gap)
            .unwrap_or_else(|| plate_geometry::PlateGeometry::empty(unit, gap));
        let total_w = plate.width;
        let total_h = plate.height;
        // ★ 桌布是键盘板最底一层，四边统一外扩 min(宽, 高) * 5%。
        // 贴边补偿必须按 placement 的对应边同口径：旧实现只扣底边，top/left/right
        // 在偏移很小时桌布外沿出屏被截。只在内容外沿会越出该屏幕边时让出空间，
        // 偏移已盖住外扩就不平移（不改变桌面/中心附近的摆放）。
        // 这里只改整块键盘的落点，不改可点击的键帽几何（layout_boxes_with 仍按 plate 原矩形）。
        let mat = if self.deskmat_on && self.deskmat_fill.a() > 0 {
            deskmat_extent(total_w, total_h)
        } else {
            0.0
        };
        // 键帽描边余量（`layout_world_bounds` 末尾的 pad）也要算进贴边补偿，
        // 否则偏移 0 时包络仍比屏幕高几像素、描边被裁。
        let stroke_pad = vk_cfg.num(&vk_config::Bind::BorderWidth).max(0.5) + 2.0;
        let pad = mat + stroke_pad;
        let scr = self.screen;
        let (is_left, is_top) = split_placement(&s.placement);
        let left_off = scr.w as f32 * pct(s.left_offset);
        let right_off = scr.w as f32 * pct(s.right_offset);
        let top_off = scr.h as f32 * pct(s.top_offset);
        let bottom_off = scr.h as f32 * pct(s.bottom_offset);
        let x0 = if is_left {
            scr.x as f32 + left_off + edge_inset(pad, left_off)
        } else {
            scr.x as f32 + scr.w as f32 - total_w - right_off - edge_inset(pad, right_off)
        };
        let y0 = if is_top {
            scr.y as f32 + top_off + edge_inset(pad, top_off)
        } else {
            scr.y as f32 + scr.h as f32 - total_h - bottom_off - edge_inset(pad, bottom_off)
        };
        Geom {
            x0,
            y0,
            w: total_w,
            h: total_h,
            plate,
        }
    }

    fn deskmat_bitmap(
        &self,
        rect: Rect,
        radius: f32,
        color: Argb,
        band: f32,
    ) -> std::rc::Rc<crate::core::image::RgbaBitmap> {
        let key = (
            rect.w.to_bits(),
            rect.h.to_bits(),
            radius.to_bits(),
            color.0,
            band.to_bits(),
        );
        let hit = self
            .deskmat_cache
            .borrow()
            .as_ref()
            .filter(|c| c.key == key)
            .map(|c| std::rc::Rc::clone(&c.bmp));
        if let Some(bmp) = hit {
            return bmp;
        }
        let bmp = std::rc::Rc::new(super::keyboard_pet::deskmat_glow_bitmap(
            rect.w, rect.h, radius, color, band,
        ));
        *self.deskmat_cache.borrow_mut() = Some(VkDeskmatCache {
            key,
            bmp: std::rc::Rc::clone(&bmp),
        });
        bmp
    }

    /// 按当前配置算出所有键位的屏幕矩形与高亮强度。
    ///
    /// 纯计算、不改状态，方便单测直接断言几何。
    pub fn layout_boxes(&self, s: &VirtualKeyboardSettings) -> Vec<KeyBox> {
        let vk_cfg = vk_config::VkConfig::load(s);
        self.layout_boxes_with(s, &vk_cfg)
    }

    /// 使用已有的 VkConfig 计算键位布局（draw 时复用，避免重复加载 JSON）。
    pub fn layout_boxes_with(
        &self,
        s: &VirtualKeyboardSettings,
        vk_cfg: &vk_config::VkConfig,
    ) -> Vec<KeyBox> {
        // 几何来自**当前方案**（`assets/Keyboard/layouts/` 的布局与风格组合，
        // 见 `vk_config`），不再是编译期的静态表。
        let g = self.geom(s, vk_cfg);
        let now = self.now_s();
        let highlight = vk_cfg.highlight();
        let caps = crate::platform::win_util::caps_lock_on();
        let shift = self.shift;
        let mut out = Vec::with_capacity(g.plate.keys.len());
        for k in &g.plate.keys {
            let label = vk_cfg.resolve_label(&k.def, shift, caps);
            out.push(KeyBox {
                rect: g.place_rect(k.rect),
                glow: self.glow_of(k.def.code, now, highlight),
                down: self.is_physically_down(k.def.code, now),
                label,
                key: k.def.clone(),
            });
        }
        out
    }
}

/// 百分比 → 比例（`0.5` → `0.005`）。
///
/// ★ 参数是 `f32`：偏移出厂值带小数（水平 0.5%），整数存不下。
fn pct(v: f32) -> f32 {
    v.clamp(0.0, 100.0) / 100.0
}

/// 一份键位几何的公共骨架（见 [`VirtualKeyboardModule::geom`]）。
#[derive(Clone, Debug)]
struct Geom {
    x0: f32,
    y0: f32,
    w: f32,
    h: f32,
    plate: plate_geometry::PlateGeometry,
}

impl Geom {
    fn place_rect(&self, r: Rect) -> Rect {
        let x = self.x0 + r.x;
        let y = self.y0 + r.y;
        let sx = x.round();
        let sy = y.round();
        Rect::new(sx, sy, (x + r.w).round() - sx, (y + r.h).round() - sy)
    }

    fn place_point(&self, x: f32, y: f32) -> (f32, f32) {
        (self.x0 + x, self.y0 + y)
    }
}

#[cfg(test)]
fn cap_radius_px(radius: f32, scale: f32, dpi: f32) -> f32 {
    radius.max(0.0) * scale.max(0.0) * dpi.max(0.0)
}

/// 侧壁厚度（逻辑像素）→ 画布物理像素；与 [`cap_radius_px`] 同一口径。
#[cfg(test)]
fn cap_depth_px(depth: f32, scale: f32, dpi: f32) -> f32 {
    depth.max(0.0) * scale.max(0.0) * dpi.max(0.0)
}

/// 一颗键帽的**（描边墨迹框, 笔宽, 填色矩形）**。
fn cap_rects(rect: Rect, radius: f32, w: f32) -> (Rect, f32, Rect) {
    (rect, w, map_image_target_rect(rect, radius, w))
}

/// 内衬（底色）该用的圆角 = 键帽圆角 − 一整圈笔宽。
fn cap_fill_radius(radius: f32, w: f32) -> f32 {
    (radius - w).max(0.0)
}

/// 地图/皮肤位图在键帽里的绘制矩形 = `cap_rects` 的内衬矩形（内缩 1px）。
fn map_image_target_rect(rect: Rect, radius: f32, w: f32) -> Rect {
    let extra = if radius > 0.0 { w } else { 0.0 };
    Rect::new(
        rect.x + w,
        rect.y + w,
        (rect.w - w - extra).max(1.0),
        (rect.h - w - extra).max(1.0),
    )
}

/// 位置字符串 → (靠左, 靠上)。
fn split_placement(p: &str) -> (bool, bool) {
    let left = p.ends_with("_left");
    let top = p.starts_with("top_");
    (left, top)
}

/// `MouseButton` → 虚拟键盘关心的键码（左/右/中/侧键）。滚轮走 `MouseWheel` 单独归一。
fn mouse_code(b: crate::core::events::MouseButton) -> Option<KeyCode> {
    use crate::core::events::MouseButton as Mb;
    match b {
        Mb::Left => Some(KeyCode::MouseLeft),
        Mb::Right => Some(KeyCode::MouseRight),
        Mb::Middle => Some(KeyCode::MouseMiddle),
        Mb::X1 => Some(KeyCode::MouseX1),
        Mb::X2 => Some(KeyCode::MouseX2),
    }
}

/// 滚轮事件 → 键码（脉冲：上/下）。横向倾斜滚轮没有对应键帽，不归它管。
fn wheel_code(delta: i32) -> Option<KeyCode> {
    if delta > 0 {
        Some(KeyCode::WheelUp)
    } else {
        Some(KeyCode::WheelDown)
    }
}

/// 把 `KeyCode` 归一到布局表里用的形态。
///
/// 捕获层给的 `Char(c)` 已经按 Shift 修正过（按 Shift+1 给的是 `'!'`），而布局表
/// 里存的是**未修正**的键位（`Char('1')`）。不归一就永远匹配不上——这是本模块
/// 最容易踩的一处。
pub fn normalize(code: KeyCode) -> KeyCode {
    match code {
        KeyCode::Char(c) => {
            if c == ' ' {
                return KeyCode::Space;
            }
            if c.is_ascii_alphanumeric() {
                return KeyCode::Char(c.to_ascii_lowercase());
            }
            KeyCode::Char(unshift(c))
        }
        _ => code,
    }
}

/// 上档字符 → 下档字符。
fn unshift(c: char) -> char {
    match c {
        '~' => '`',
        '!' => '1',
        '@' => '2',
        '#' => '3',
        '$' => '4',
        '%' => '5',
        '^' => '6',
        '&' => '7',
        '*' => '8',
        '(' => '9',
        ')' => '0',
        '_' => '-',
        '+' => '=',
        '{' => '[',
        '}' => ']',
        '|' => '\\',
        ':' => ';',
        '"' => '\'',
        '<' => ',',
        '>' => '.',
        '?' => '/',
        other => other,
    }
}

/// 单测在同目录 `tests.rs`（拆出原因见该文件头）。
#[cfg(test)]
#[path = "tests.rs"]
mod tests;
