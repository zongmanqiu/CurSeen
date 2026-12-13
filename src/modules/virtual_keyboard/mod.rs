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
pub mod registry;
pub mod skin;
pub mod style;
pub mod vk_config;
pub mod widget;

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

use self::layout::KeyDef;
use crate::core::color::Argb;
use crate::core::config::{Config, VirtualKeyboardSettings};
use crate::core::draw::DrawList;
use crate::core::events::{InputEvent, KeyCode};
use crate::core::geometry::{Point, Rect};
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

/// 键帽描边的**笔宽**：恒为 **1 整物理像素**（刻意不 ×dpi——任何缩放下都只占一列设备像素）。
///
/// 单一来源——描边矩形的内缩量、笔宽、填色矩形的内缩量三处都取它，改一处就够。
///
/// # 为什么必须是整数
///
/// 曾经的 1.5px 是"一整行 + 半行"的组合，而那半行往哪边摊取决于矩形的**小数尾巴**：
/// 同一个键帽上右边被摊成 2 行、左边只有 1 行（用户报"右侧和上方看起来更厚"），
/// 换一颗键（小数尾巴不同）变厚的边又换成另一条 —— 看着像随机。
/// 配 [`Geom::rect_of`] 的整数吸附后，1px 的墨迹正好盖住最外一圈像素，四边等厚。
pub const BORDER_W: f32 = 1.0;

/// 多边形键帽/底盘的描边笔宽（逻辑像素）。KeyOverlay 风格是粗白描边，
/// 比常规 1px 键帽更醒目；单独成常量便于对照调参。
pub const POLY_BORDER_W: f32 = 2.0;

/// 把归一化 0..1 顶点 + 外接矩形 → 世界坐标点串（顺时针闭合由调用方负责）。
fn poly_points(poly: &[(f32, f32)], rect: Rect) -> Vec<Point> {
    poly.iter()
        .map(|(nx, ny)| Point::new(rect.x + nx * rect.w, rect.y + ny * rect.h))
        .collect()
}

/// 用多边形填充 + 闭合描边画一颗造型键/底盘（KeyOverlay 风格）。
/// 描边用闭合折线：点串末尾补回首点，round join 让拐角圆润。
fn fill_poly_cap(list: &mut DrawList, pts: &[Point], fill: Argb, border: Argb, stroke_w: f32) {
    if fill.a() > 0 {
        list.fill_polygon(pts, fill);
    }
    if border.a() > 0 && pts.len() >= 2 {
        let mut ring = Vec::with_capacity(pts.len() + 1);
        ring.extend_from_slice(pts);
        ring.push(pts[0]);
        list.draw_polyline_ref(&ring, stroke_w, border);
    }
}

/// 画鼠标移动方向指示器（纯装饰，机身中央）。
///
/// - `dot`：一个圆环 + 中心实心圆点（对标"圆+圆点"提示）；
/// - `arrow`：四向箭头，当前移动方向那一支填充高亮。
///
/// `dir` 是最近一次鼠标移动的单位向量（屏幕坐标 dx,dy）；静止时传 (0,0)，
/// 此时 dot 形态圆点居中、arrow 形态四支等亮（只描边不填充）。
/// 顶点全部由这里的几何公式生成，无外部素材。
fn draw_direction_indicator(
    list: &mut DrawList,
    ind: &self::layout::DirectionIndicator,
    center: Point,
    diameter: f32,
    dir: (f32, f32),
    color: Argb,
    stroke_w: f32,
) {
    let r = diameter * 0.5;
    let moving = dir.0.abs() > 0.01 || dir.1.abs() > 0.01;
    match ind.style.as_str() {
        "arrow" => {
            // 四向箭头：每支是"从中心附近的柄 → 尖端"的实心三角 + 三角尖。
            // 方向顺序：上(0,-1)、右(1,0)、下(0,1)、左(-1,0)。
            let arms = [(0.0f32, -1.0f32), (1.0, 0.0), (0.0, 1.0), (-1.0, 0.0)];
            for (ax, ay) in arms {
                let lit = moving && (dir.0 * ax + dir.1 * ay) > 0.35;
                let tip = Point::new(center.x + ax * r, center.y + ay * r);
                let base_c = Point::new(center.x + ax * r * 0.34, center.y + ay * r * 0.34);
                // 垂直于方向的半宽
                let (px, py) = (-ay, ax);
                let half = diameter * 0.11;
                let left = Point::new(base_c.x + px * half, base_c.y + py * half);
                let right = Point::new(base_c.x - px * half, base_c.y - py * half);
                let tri = vec![tip, left, right];
                if lit {
                    list.fill_polygon(&tri, color);
                } else {
                    let mut ring = tri.clone();
                    ring.push(tri[0]);
                    list.draw_polyline_ref(&ring, stroke_w, color);
                }
            }
        }
        _ => {
            // dot：外圆环 + 中心圆点。圆点随方向偏移到圆环内缘的 45% 处。
            let ring_rect = Rect::new(center.x - r, center.y - r, diameter, diameter);
            list.stroke_ellipse(ring_rect, stroke_w, color);
            let (dx, dy) = if moving {
                // 归一化方向，圆点偏移不超过环内缘的一半。
                let len = (dir.0 * dir.0 + dir.1 * dir.1).sqrt().max(1e-6);
                (dir.0 / len * r * 0.45, dir.1 / len * r * 0.45)
            } else {
                (0.0, 0.0)
            };
            // ★ 三次修订：用户反馈实心圆点过大，从外环半径的 22%
            // 缩到 13%（外环直径不变，圆心仍随方向偏移）。
            let dot_r = r * 0.13;
            let dot = Point::new(center.x + dx, center.y + dy);
            list.stroke_circle(dot, dot_r, stroke_w, color);
            list.fill_polygon(&circle_poly(dot, dot_r, 10), color);
        }
    }
}

/// 生成正多边形近似圆（自产顶点，用于指示器圆点填充）。
fn circle_poly(center: Point, r: f32, seg: u32) -> Vec<Point> {
    (0..seg)
        .map(|i| {
            let a = std::f32::consts::TAU * i as f32 / seg as f32;
            Point::new(center.x + r * a.cos(), center.y + r * a.sin())
        })
        .collect()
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
}

impl VirtualKeyboardModule {
    pub fn new(_config: &Config) -> Self {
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
    /// 所以快速敲击也只在真实按住的那几帧下沉。
    /// - 滚轮是脉冲（无 keydown/keyup）：用 [`MIN_VISIBLE_SEC`] 短窗口兜底，
    /// 保证"至少看得见一次下沉"。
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
        if !s.enabled {
            return;
        }
        let vk_cfg = self.vk_cfg_cached(s);
        let boxes = self.layout_boxes_with(s, &vk_cfg);
        if boxes.is_empty() {
            return;
        }
        // ★ 布局只决定位置/大小/形状/文字；填不填色完全由 style 决定。
        // 旧布局里的 `outline:true` 已废弃并忽略：它曾把 style 的 fill 强制透明，
        // 导致「键帽色」「鼠标键帽色」在某些布局上无声失效。
        let dpi = crate::platform::display::dpi_scale();
        let caps = crate::platform::win_util::caps_lock_on();

        // 总不透明度：容器级乘子，与各颜色自带的 alpha **相乘**
        // （`DrawCmd::PushAlpha` 由渲染层的 alpha 栈实现，见 `runtime::render`）。
        // 值来自方案控件（`defaults.opacity`），不是 config 字段本身。
        list.push_alpha(vk_cfg.opacity());
        let g = self.geom(s, &vk_cfg);
        // ★ 地图图的**画布**（用户第 3 条）：键帽在屏幕上的**最终**
        // 包围盒（含 gap 带来的实际位移）。整张图按 cover 映射到这个最终画布上，
        // 每颗键取自己那块 —— 拖「键间空隙」或改键帽大小时，图跟着重新分配，
        // 不会像旧口径那样「键挪了、图没挪」（看着就是图在键里被拉变形）。
        // 鼠标件（poly）也计入画布：用户要求「按键和鼠标都要有图片」，
        // 鼠标布局下画布就是那几只鼠标件自己。
        /* 画布含键帽 + 鼠标机身（backdrop）：机身也要吃地图图，其 rect 必须参与 cover
        映射，否则机身落在画布外 → map_paint 门禁退回 None → 只剩纯色。 */
        let map_canvas = skin::MapCanvas::of_rects(
            boxes.iter().map(|b| b.rect).chain(
                vk_cfg
                    .layout()
                    .backdrop
                    .as_ref()
                    .map(|bd| g.backdrop_rect(bd)),
            ),
        );
        // ★ 装饰底盘（鼠标机身等）：画在所有键位**之下**，不参与高亮/命中。
        // 无皮肤图时用矢量圆角块拼鼠标轮廓，颜色取角色 idle 样式 ⇒ 跟随所选风格。
        // ★ 用户：地图风格下**机身也要吃地图图**（此前只有左右键、
        // 滚轮、侧键有图，机身是纯色——用户指出不合理）。机身本来就已计入 map_canvas
        // 包围盒（见 `map_canvas`），只是绘制时漏了切图；这里补上：按机身自己的 poly 轮廓
        // 裁形（或圆角矩形），底图垫在下面（透明处透 style.fill），描边照画在上面。
        // Idle 固定：机身不参与高亮，按下不换帧。
        if let Some(bd) = vk_cfg.layout().backdrop.clone() {
            let rect = g.backdrop_rect(&bd);
            let st = vk_cfg.resolve_role(&bd.role, vk_config::StyleState::Idle);
            // 圆角同为逻辑像素口径，与键帽 unit/gap 同款换算成物理像素。
            let r = (bd.radius * vk_cfg.scale() * dpi).max(0.0);
            let body_map = map_canvas.and_then(|canvas| {
                vk_cfg.map_paint(
                    rect,
                    canvas,
                    0.0,
                    vk_config::StyleState::Idle,
                    r,
                    bd.poly.as_deref(),
                )
            });
            if let Some(sd) = body_map {
                // 底图垫在贴图下面：图片透明处透出风格填色，与键帽地图图同款三段式。
                if st.fill.a() > 0 {
                    if let Some(poly) = &bd.poly {
                        fill_poly_cap(
                            list,
                            &poly_points(poly, rect),
                            st.fill,
                            Argb::TRANSPARENT,
                            0.0,
                        );
                    } else {
                        list.fill_round_rect(rect, r, st.fill);
                    }
                }
                for (bmp, rr) in &sd.parts {
                    list.image(bmp.clone(), *rr, 1.0);
                }
                if let Some(poly) = &bd.poly {
                    let pts = poly_points(poly, rect);
                    fill_poly_cap(
                        list,
                        &pts,
                        Argb::TRANSPARENT,
                        st.border,
                        POLY_BORDER_W * dpi,
                    );
                } else if st.border.a() > 0 {
                    list.stroke_round_rect(rect, r, 1.0, st.border);
                }
            } else if let Some(poly) = &bd.poly {
                // KeyOverlay 风格：非矩形掌托剪影。
                let pts = poly_points(poly, rect);
                fill_poly_cap(list, &pts, st.fill, st.border, POLY_BORDER_W * dpi);
            } else {
                if st.fill.a() > 0 {
                    list.fill_round_rect(rect, r, st.fill);
                }
                if st.border.a() > 0 {
                    list.stroke_round_rect(rect, r, 1.0, st.border);
                }
            }
        }
        for b in &boxes {
            // 视觉状态（按下色/发光/按下图切换）走 `glow`（开关式高亮）；
            // 几何下沉走 `b.down`（真实按住）——两者已拆开，互不影响。
            let pressed = b.glow > 0.0;
            let state = if pressed {
                vk_config::StyleState::Pressed
            } else if b.key.code == crate::core::events::KeyCode::CapsLock && caps {
                vk_config::StyleState::Locked
            } else {
                vk_config::StyleState::Idle
            };
            let style = vk_cfg.resolve_style(&b.key, state);
            // 圆角：**0 就是直角**，不要去碰它。这里原本是 `.max(1.0)`，把"直角"这一档
            // 直接吃掉了 —— 面板拖到 0 也还是 1px 圆角，用户看到的"设置无效"。
            // 也不再按"键高的 14%"自动算：一个参数只回答一个问题，不留隐式分支。
            // ★ 风格里的 radius 是**逻辑像素**（文档口径 `radius ≤ 8 = unit/4`），
            // 与 unit/gap 同款乘全局缩放与 DPI；机身早就这么算（见上方 `bd.radius`），
            // 键帽此前漏了这一步，150% 屏上圆角只有标称的 2/3、与机身口径分叉。
            let radius = cap_radius_px(style.radius, vk_cfg.scale(), dpi);

            // ★ 侧壁（`styles.<n>.side` + `depth`）：键帽立体感的通用画法。
            // 先画"下移 depth 的侧壁键帽"，再画本体 —— 侧壁从底边露出一圈即厚度。
            // 按下时本体**整体下移 depth**：底边与侧壁底对齐，像被按进底座
            // （即"按下吃掉硬阴影"）；松开弹回。无侧壁（alpha=0 或
            // depth=0）两条路径与旧版逐字节一致，出厂方案零变化。
            let depth = if style.side.a() > 0 {
                // 侧壁厚度同为逻辑像素口径：与圆角、unit/gap 同款换算。
                cap_depth_px(style.depth, vk_cfg.scale(), dpi)
            } else {
                0.0
            };
            // ★ 按压下沉（拆分）：与高亮彻底解耦——只看 `b.down`（真实
            // 按住），按住即沉、松开即弹；幅度来自全局 `press_sink_for`，鼠标恒 0。
            // 皮肤图 / 矢量键帽 / poly 三条路径共用这一个 shift。
            // ★ `DrawList` 几何是世界物理像素（unit/gap/font 都乘了 dpi），
            // press_sink 文档口径是**逻辑像素**（虚拟键盘.md「0–12 逻辑像素」），
            // 漏乘 dpi 会让 150% 屏上下沉实际只有标称的 2/3。
            let shift = if b.down {
                vk_cfg.press_sink_for(&b.key.role) * dpi
            } else {
                0.0
            };

            // ★ 皮肤：style 角色 `.idle/.pressed.image` 显式声明时，键帽底面交给
            // 位图。**只对矩形键帽**——鼠标 poly 零件形状千奇百怪，位图拉伸必然走样，
            // 不吃皮肤（用户口径）。按下 = 整图统一下沉（真实按住驱动，不变色不压暗）。
            // 桌面/直播窗/浏览器源三表面同吃（同一 DrawList）。缺图回退下面的矢量绘制。
            let mut inner = b.rect;
            // ★ 地图图：style 级 `tokens.map_image` 声明时，
            // **一张整图被所有键分割**——每键按自己在**最终几何**里的位置从图上切一块
            // 当底面，键与键之间留空（透明）。优先级高于 role 级皮肤图（两者都是
            // 「键帽底面交给位图」，地图图是更外层的整键接管）。
            // ★ **按键与鼠标组件都吃地图图**（用户要求）：
            // 鼠标件切出来的是图上本来就在那儿的像素、按自己的轮廓裁形，不拉伸不变形。
            // 机身（backdrop）不吃图，仍是矢量——机身底色由「鼠标 · 键帽色」控制。
            // ★ 按压反馈走**按下色相偏移**（tokens.press_hue，与皮肤图同款）；
            // ★ 圆角/描边由风格给：位图裁成圆角矩形，描边画在图之上。
            let map = match map_canvas {
                Some(canvas) => {
                    // 遮罩半径跟**内衬**走（`cap_fill_radius`）：位图目标矩形已内缩
                    // `BORDER_W`，还按原半径裁圆角会让圆角处比填色多出约 0.4px，
                    // 底色透明时能透出背景（收口）。
                    let mask_radius = cap_fill_radius(radius);
                    vk_cfg.map_paint(
                        b.rect,
                        canvas,
                        shift,
                        state,
                        mask_radius,
                        b.key.poly.as_deref(),
                    )
                }
                None => None,
            };
            let skin = if map.is_none() && b.key.poly.is_none() {
                vk_cfg.skin_paint(&b.key.role, state, b.rect, shift)
            } else {
                None
            };
            // 图例描边只在真的吃到皮肤图时启用（图片不是纯色/可能透明，单色文字会被吞）。
            // 矢量键帽、鼠标 poly 零件、缺图回退一律不描边——默认零成本、零外观变化。
            let skin_on = skin.is_some() || map.is_some();
            if let Some(sd) = map {
                // ★ 地图图键帽 = 底色 → 贴图 → 描边（与矢量键帽同一套几何）：
                // 底色垫在图下面（图片带透明处透出底色），描边画在图之上（1px 真描边），
                // 圆角由位图自身的圆角遮罩承担（与矢量圆角同一半径）。
                if let Some(poly) = &b.key.poly {
                    // 鼠标剪影：贴图（已按轮廓裁形）+ 轮廓描边（描边色叠在图之上）。
                    for (bmp, r) in &sd.parts {
                        list.image(bmp.clone(), *r, 1.0);
                    }
                    let pts = poly_points(
                        poly,
                        Rect::new(b.rect.x, b.rect.y + shift, b.rect.w, b.rect.h),
                    );
                    fill_poly_cap(
                        list,
                        &pts,
                        Argb::TRANSPARENT,
                        style.border,
                        POLY_BORDER_W * dpi,
                    );
                } else {
                    let (stroke_rect, stroke_w, inner_rect) = cap_rects(b.rect, radius);
                    if style.fill.a() > 0 {
                        list.fill_round_rect(
                            Rect::new(
                                inner_rect.x,
                                inner_rect.y + shift,
                                inner_rect.w,
                                inner_rect.h,
                            ),
                            cap_fill_radius(radius),
                            style.fill,
                        );
                    }
                    // ★ 贴图必须画在 `inner_rect`（底色同一矩形），不能用 `b.rect`：
                    // 描边墨迹是键帽矩形的最外一圈 1px（`cap_rects`），底色与贴图走内缩
                    // 1px 的 `inner_rect`；位图若铺满 `b.rect` 就把描边盖掉并往外多出一圈，
                    // 左/上侧贴图溢到红框之外（用户实测）。缩到 inner_rect 后，
                    // 描边正好压住贴图边缘，与底色三段严格对齐。
                    for (bmp, _r) in &sd.parts {
                        let img_rect = map_image_target_rect(b.rect, radius);
                        list.image(
                            bmp.clone(),
                            Rect::new(img_rect.x, img_rect.y + shift, img_rect.w, img_rect.h),
                            1.0,
                        );
                    }
                    if style.border.a() > 0 {
                        list.stroke_round_rect(
                            Rect::new(
                                stroke_rect.x,
                                stroke_rect.y + shift,
                                stroke_rect.w,
                                stroke_rect.h,
                            ),
                            radius,
                            stroke_w,
                            style.border,
                        );
                    }
                }
                // 图例文字随图同步下压（3D 感；与阴影风格"文字随键帽下压"同款）。
                inner = Rect::new(b.rect.x, b.rect.y + sd.shift, b.rect.w, b.rect.h);
            } else if let Some(sd) = skin {
                for (bmp, r) in &sd.parts {
                    list.image(bmp.clone(), *r, 1.0);
                }
                // 图例文字随图同步下压（3D 感；与阴影风格"文字随键帽下压"同款）。
                inner = Rect::new(b.rect.x, b.rect.y + sd.shift, b.rect.w, b.rect.h);
            } else if let Some(poly) = &b.key.poly {
                // ★ KeyOverlay 风格：梯形键帽 / 鼠标剪影（非矩形轮廓）。
                // 形态走多边形填充+粗描边；文字仍压在外接矩形中心。
                let cap_rect = Rect::new(b.rect.x, b.rect.y + shift, b.rect.w, b.rect.h);
                if depth > 0.0 {
                    let side_rect = Rect::new(b.rect.x, b.rect.y + depth, b.rect.w, b.rect.h);
                    list.fill_polygon(&poly_points(poly, side_rect), style.side);
                }
                let pts = poly_points(poly, cap_rect);
                // 颜色全归 style：Idle 用 idle.fill，Pressed 用 pressed.fill（state 已在
                // resolve_style 里切换），布局不再能把填充强制抹成透明。
                fill_poly_cap(list, &pts, style.fill, style.border, POLY_BORDER_W * dpi);
                inner = Rect::new(inner.x, inner.y + shift, inner.w, inner.h);
            } else {
                if depth > 0.0 {
                    list.fill_round_rect(
                        Rect::new(b.rect.x, b.rect.y + depth, b.rect.w, b.rect.h),
                        radius,
                        style.side,
                    );
                }

                // 描边：**真描边（空心）** + 填色。
                //
                // 原实现是"先用边框色填满整颗键帽，再压一颗内缩 1.5px 的填色"——
                // 不透明时看不出问题，一旦键帽色/总不透明度带上 alpha，"内衬"那层会把
                // 边框色混进来，键帽主体 = 混色(border, fill) 而不是 fill。
                //
                // ★★ 笔宽 **1 整像素**（原 1.5）+ 描边墨迹框**就是键帽矩形**
                // （修，见 [`cap_rects`]）：windui 内部再内缩半个笔宽建中心线，
                // 墨迹正好是键帽最外一圈像素 —— 四边厚度**完全一样**。
                // 1.5px 是"一整行 + 半行"的组合：那半行往哪边摊都不一样厚，于是"右边厚、
                // 左边薄"；而预先内缩半个笔宽会让矩形四条边全落在半像素上，被 windui 的
                // 物理像素吸附（`.5` 向上）整体推走 1px，左/上两条描边随后被内衬填色盖没
                // （用户实测「描边只在右侧和下方」）。
                let (stroke_rect, stroke_w, inner_rect) = cap_rects(b.rect, radius);
                let stroke_rect = Rect::new(
                    stroke_rect.x,
                    stroke_rect.y + shift,
                    stroke_rect.w,
                    stroke_rect.h,
                );
                inner = Rect::new(
                    inner_rect.x,
                    inner_rect.y + shift,
                    inner_rect.w,
                    inner_rect.h,
                );
                // ★ 先填底、后压描边：整数倍率下两者正好相邻，顺序无关；
                // 非整数倍率（浏览器源 1.7×）下，半径 0 的 4 矩形描边会被像素吸附成
                // 压在框内的一行，后画的填色把下/右那条盖成一条暗线（用户实测「底部
                // 框线看不见」）。描边放最后，任何倍率下都不会被填色盖掉。
                // 填色仍走内衬：铺满整颗 rect 会让描边压在半透明填色上发暗（1× 时
                // 左/上、下/右还会一亮一暗），风格观感会变。
                if style.fill.a() > 0 {
                    list.fill_round_rect(inner, cap_fill_radius(radius), style.fill);
                }
                list.stroke_round_rect(stroke_rect, radius, stroke_w, style.border);
            }

            if !b.label.is_empty() {
                // ★ 居中与"放不下就缩"都交给渲染层（`DrawCmd::TextInBox`）。
                //
                // 这里曾经自己凑：`x = 键帽左边 + (键宽 - estimate_width)/2`、
                // `y = 键帽上边 + (键高 - 字号*1.25)/2`。两个式子都建立在"模块层能算出
                // 文字尺寸"这个不成立的假设上 —— 于是估宽偏大 → 整体左偏（用户报
                // "Ctrl 靠左"），凑的盒高 ≠ 真实行高 → 垂直也不居中。
                // 渲染层手上有 `measure_text` 与 `text_line_metrics`，两轴都按实测来。
                let font = vk_cfg.font_size() * dpi;
                // ★ 最轻量描边：不改 DrawCmd 契约——把同一个文字盒按 8 个方向各挪
                // 1 物理像素先画描边色，再在原位画文字色。TextInBox 以矩形中心
                // 定位，平移矩形即平移墨迹；windui 没有文字描边 API，这是等价实现。
                // 位图世界坐标本来就是物理像素，故 1px 不随 dpi 再缩放。
                if skin_on {
                    // 全透明 = 面板里选了「关闭」，不白画 8 遍。
                    if let Some(outline) = style.text_outline.filter(|c| c.a() > 0) {
                        for (dx, dy) in [
                            (-1.0, -1.0),
                            (0.0, -1.0),
                            (1.0, -1.0),
                            (-1.0, 0.0),
                            (1.0, 0.0),
                            (-1.0, 1.0),
                            (0.0, 1.0),
                            (1.0, 1.0),
                        ] {
                            list.text_in_box_italic(
                                Rect::new(inner.x + dx, inner.y + dy, inner.w, inner.h),
                                &b.label,
                                font,
                                outline,
                                None,
                                b.key.italic,
                            );
                        }
                    }
                }
                list.text_in_box_italic(inner, &b.label, font, style.text, None, b.key.italic);
            }
        }
        // ★ 鼠标移动方向指示器：**最后一个画**（用户口径：侧键 / 滚轮 /
        // 移动指示永远压在左右键与机身上面，不许被遮挡）。此前它画在键帽之前，
        // 按住左右键时指示器会被键帽盖住，方向就看不见了；编辑器里它是数组最后一件
        // （最上层），两边现在一致。
        if let Some(ind) = vk_cfg.layout().indicator.clone() {
            // 指示器挂在鼠标机身上：尺寸绝对定位，但整组随 gap 平移（同 mouse_shift）。
            let center = Point::new(
                g.x0 + ind.at.0 * g.unit + g.mouse_shift.0,
                g.y0 + ind.at.1 * g.unit + g.mouse_shift.1,
            );
            let diameter = ind.size * g.unit;
            let st = vk_cfg.resolve_role(&ind.role, vk_config::StyleState::Idle);
            let color = if st.border.a() > 0 {
                st.border
            } else {
                st.fill
            };
            draw_direction_indicator(
                list,
                &ind,
                center,
                diameter,
                self.move_dir,
                color,
                POLY_BORDER_W * dpi,
            );
        }
        list.pop_alpha();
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
        let hits = self.layout_hits_with(s, &vk_cfg);
        log::debug!("publish_hit_region: active=true, {} keycaps", hits.len());
        crate::platform::input::hit::publish(hits, true);
    }

    /// 键盘在当前配置下占的**世界物理**矩形：所有键帽矩形的并集 + 一圈余量。
    ///
    /// 直播捕获窗的尺寸与摆位都从它来。★ 必须从**真实键帽矩形**取，而不是再拿
    /// 布局总宽×行高算一遍：两套几何迟早漂移，漂移的后果是窗比画面小——键帽被切边，
    /// 而用户只会看到"直播里键盘缺一条"。余量给 [`BORDER_W`] 的描边留位置。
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
        if let Some(bd) = vk_cfg.layout().backdrop.as_ref() {
            let g = self.geom(s, vk_cfg);
            let r = g.backdrop_rect(bd);
            x0 = x0.min(r.x);
            y0 = y0.min(r.y);
            x1 = x1.max(r.x + r.w);
            y1 = y1.max(r.y + r.h);
        }
        if !(x1 > x0 && y1 > y0) {
            return None;
        }
        let pad = BORDER_W + 2.0;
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
        let lay = vk_cfg.layout();
        let mut out = Vec::with_capacity(165);
        for (r, row) in lay.rows.iter().enumerate() {
            let mut x_u = 0.0f32;
            for k in &row.keys {
                x_u += k.pad;
                out.push((k.code, g.rect_of(x_u, r as f32, k)));
                x_u += k.w;
            }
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
        let lay = vk_cfg.layout();
        let mut out = Vec::with_capacity(165);
        for (r, row) in lay.rows.iter().enumerate() {
            let mut x_u = 0.0f32;
            for k in &row.keys {
                x_u += k.pad;
                out.push(crate::platform::input::hit::HitKey {
                    code: k.code,
                    rect: g.rect_of(x_u, r as f32, k),
                    poly: k.poly.clone(),
                });
                x_u += k.w;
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
        // ★ 键帽边长与空隙**只从 VkConfig 取**：它们是方案控件（`defaults.keySize` /
        // `defaults.gap` + 缩放）的目标，直接读 config 字段会绕开方案与面板控件。
        let unit = vk_cfg.unit() * dpi;
        let gap = vk_cfg.gap() * dpi;
        let step = unit + gap;

        // ★ 混合布局（键盘+鼠标）两套坐标系的接缝（用户实测 gap=15 时
        // 鼠标被键盘淹没后修）。键盘键按网格步长 `at*step` 定位；鼠标是造型件，
        // 尺寸与组内相对缝必须只按 unit（否则宽<1u 的滚轮/侧键只平移不放大，
        // 上下/左右间距会各自漂移）。若鼠标整组死守 `at*unit`，gap>0 时键盘向右
        // 膨胀、鼠标原地不动 → 鼠标被右侧键盘盖住（gap=15 时错位约 363px）。
        // 修法：取鼠标组的**锚点**（机身 backdrop.at，无机身则取首只鼠标键的 at），
        // 锚点随键盘 step 平移 `anchor*gap`，组内其余件相对锚点仍按 unit。
        // gap=0 时 shift=0，与旧行为逐像素一致。
        let mouse_anchor = lay
            .backdrop
            .as_ref()
            .map(|bd| (bd.x, bd.y))
            .or_else(|| {
                lay.rows
                    .iter()
                    .flat_map(|row| row.keys.iter())
                    .find(|k| k.role.starts_with("mouse"))
                    .and_then(|k| k.at)
            })
            .unwrap_or((0.0, 0.0));
        let mouse_shift = (mouse_anchor.0 * gap, mouse_anchor.1 * gap);

        // 总尺寸按每颗键实际用的坐标系算，两种规则并存取并集（鼠标含上面的 shift）。
        let mut total_w = 0.0f32;
        let mut total_h = 0.0f32;
        for (r, row) in lay.rows.iter().enumerate() {
            let mut x_u = 0.0f32;
            for k in &row.keys {
                x_u += k.pad;
                let (ux, uy) = k.at.unwrap_or((x_u, r as f32));
                let (left, top, ww, hh) = if k.role.starts_with("mouse") {
                    // 包围盒按未平移的 unit 口径算：shift 只在最终落点生效，
                    // 若在这里也加，靠右布局的 x0 会反向左移、正好吃掉 shift。
                    (ux * unit, uy * unit, k.w * unit, k.h * unit)
                } else {
                    (
                        ux * step,
                        uy * step,
                        k.w * unit + (k.w - 1.0).max(0.0) * gap,
                        k.h * unit + (k.h - 1.0).max(0.0) * gap,
                    )
                };
                total_w = total_w.max(left + ww);
                total_h = total_h.max(top + hh);
                x_u += k.w;
            }
        }
        if let Some(bd) = &lay.backdrop {
            total_w = total_w.max((bd.x + bd.w) * unit);
            total_h = total_h.max((bd.y + bd.h) * unit);
        }
        if let Some(ind) = &lay.indicator {
            total_w = total_w.max((ind.at.0 + ind.size / 2.0) * unit);
            total_h = total_h.max((ind.at.1 + ind.size / 2.0) * unit);
        }

        let scr = self.screen;
        let (is_left, is_top) = split_placement(&s.placement);
        let x0 = if is_left {
            scr.x as f32 + scr.w as f32 * pct(s.left_offset)
        } else {
            scr.x as f32 + scr.w as f32 - total_w - scr.w as f32 * pct(s.right_offset)
        };
        let y0 = if is_top {
            scr.y as f32 + scr.h as f32 * pct(s.top_offset)
        } else {
            scr.y as f32 + scr.h as f32 - total_h - scr.h as f32 * pct(s.bottom_offset)
        };
        Geom {
            unit,
            gap,
            step,
            x0,
            y0,
            mouse_shift,
        }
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
        // 几何来自**当前方案**（`assets/VirtualKeyboards/layouts/` 的布局与风格组合，
        // 见 `vk_config`），不再是编译期的静态表。
        let g = self.geom(s, vk_cfg);
        let lay = vk_cfg.layout();

        let now = self.now_s();
        let highlight = vk_cfg.highlight();
        let caps = crate::platform::win_util::caps_lock_on();
        let shift = self.shift;

        let mut out = Vec::with_capacity(120);
        for (r, row) in lay.rows.iter().enumerate() {
            let mut x_u = 0.0f32;
            for k in &row.keys {
                x_u += k.pad;
                let rect = g.rect_of(x_u, r as f32, k);
                // 图例的唯一真相来源是几何表（`k` 自带 base/shift 两层 + caps 标志），
                // 上档文字随 Shift 恒生效（不再有"随 Shift 切换"开关）。
                let label = vk_cfg.resolve_label(k, shift, caps);
                out.push(KeyBox {
                    rect,
                    glow: self.glow_of(k.code, now, highlight),
                    down: self.is_physically_down(k.code, now),
                    label,
                    key: k.clone(),
                });
                x_u += k.w;
            }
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
#[derive(Clone, Copy, Debug, PartialEq)]
struct Geom {
    /// 标准键帽边长（物理像素）。
    unit: f32,
    /// 键间空隙（物理像素）。
    gap: f32,
    /// 相邻键的步长（= `unit + gap`）。
    step: f32,
    /// 整个键盘左上角（虚拟桌面物理像素）。
    x0: f32,
    y0: f32,
    /// 鼠标整组随键盘 gap 的平移量（= 锚点 at * gap）。组内件尺寸与相对缝仍按 unit。
    mouse_shift: (f32, f32),
}

impl Geom {
    /// 某颗键的落点。`x_u` = 该键左边缘在行内的 u 坐标，`r` = 行号。
    ///
    /// 宽跨 `n` 个 u 的键（Tab 1.5 / Space 6.25…）要补上中间那 `n-1` 道空隙，
    /// 否则它们会比"n 个标准键并排"窄 —— 这是本模块最容易被忽略的一处。
    fn rect_of(&self, x_u: f32, r: f32, k: &layout::KeyDef) -> Rect {
        // ★ `mouse.*` 是造型件（左右键/滚轮上下/侧键的相对缝写死在几何表里），
        // 尺寸与组内相对缝只按 unit，不混进 (w-1)*gap——否则宽<1u 的零件
        // 只平移不放大，上下与左右间距会各自漂移。但**整组**要随键盘 gap 平移
        // `mouse_shift`（锚点 at*gap），否则 gap>0 时鼠标被向右膨胀的键盘淹没。
        // 键盘键照常吃 gap，即便自定义布局把它写成绝对坐标 `at`。
        let (ux, uy) = k.at.unwrap_or((x_u, r));
        let (x, y, w, h) = if k.role.starts_with("mouse") {
            (
                self.x0 + ux * self.unit + self.mouse_shift.0,
                self.y0 + uy * self.unit + self.mouse_shift.1,
                k.w * self.unit,
                k.h * self.unit,
            )
        } else {
            (
                self.x0 + ux * self.step,
                self.y0 + uy * self.step,
                k.w * self.unit + (k.w - 1.0).max(0.0) * self.gap,
                k.h * self.unit + (k.h - 1.0).max(0.0) * self.gap,
            )
        };
        // ★★ 吸附到**整数物理像素**（用户报告"键帽描边一边厚一边薄，
        // 不同键帽变厚的边还不一样"）。
        //
        // 根因不是描边代码写错，而是矩形落在了半像素上：`x0` 由"屏幕宽的百分比偏移"
        // 算出来（出厂水平偏移 0.5% 时就带小数），于是每颗键的 `x` 都带着同一个小数尾巴。
        // 1px 的描边条带压在 `x.6` 上会被抗锯齿摊成三行（0.4 / 1.0 / 0.1），
        // 对面那条压在 `x+w-1` 上又是另一种分摊 —— 于是"右/上厚、左/下薄"，
        // 而每颗键的小数尾巴不同，看着就像"变厚的边随机"。
        //
        // 吸附用「右边界 = round(x+w) - round(x)」而不是各自取整，相邻键因此共享同一条
        // 边界像素：`gap = 0` 时严丝合缝、不会漏出一道背景色细缝。
        let sx = x.round();
        let sy = y.round();
        Rect::new(sx, sy, (x + w).round() - sx, (y + h).round() - sy)
    }

    /// 装饰底盘的落点。单位与 [`Self::rect_of`] 同源（u + 跨键补空隙），
    /// 只是不从行内累加、直接用 `bd.x/bd.y`。
    fn backdrop_rect(&self, bd: &layout::Backdrop) -> Rect {
        // 机身是绝对定位造型，尺寸不参与键盘 gap，但整组随 gap 平移
        // `mouse_shift`（与 `rect_of` 的 mouse 分支同口径）。
        let x = self.x0 + bd.x * self.unit + self.mouse_shift.0;
        let y = self.y0 + bd.y * self.unit + self.mouse_shift.1;
        let w = bd.w * self.unit;
        let h = bd.h * self.unit;
        let sx = x.round();
        let sy = y.round();
        Rect::new(sx, sy, (x + w).round() - sx, (y + h).round() - sy)
    }
}

/// 风格圆角（逻辑像素）→ 画布物理像素。
///
/// 口径：`tokens.radius ≤ 8 = unit/4`，与 `unit/gap` 同一坐标系——两者都乘全局缩放与 DPI
/// 才变成物理像素（`geom()` 里的 `unit * dpi`、`gap * dpi`，全局缩放已经在 `unit()` 内）。
/// 机身圆角早就这么算（`bd.radius * scale() * dpi`）；键帽此前漏乘，150% 屏上圆角只有
/// 标称的 2/3，与机身口径分叉（审计发现，收口）。
fn cap_radius_px(radius: f32, scale: f32, dpi: f32) -> f32 {
    radius.max(0.0) * scale.max(0.0) * dpi.max(0.0)
}

/// 侧壁厚度（逻辑像素）→ 画布物理像素；与 [`cap_radius_px`] 同一口径。
fn cap_depth_px(depth: f32, scale: f32, dpi: f32) -> f32 {
    depth.max(0.0) * scale.max(0.0) * dpi.max(0.0)
}

/// 一颗键帽的**（描边墨迹框, 笔宽, 填色矩形）**。
///
/// 抽成纯函数只为一件件事：**能单测**。"描边四边是否等厚、填色是否接得上描边"完全由这三个数
/// 决定 ——矩形落在半像素上、笔宽不是整数、或内衬在圆角 0 那一档多缩了一边，
/// 都会让描边与填色之间露出一列背景（现象与成因见 [`BORDER_W`] 与 [`map_image_target_rect`]）。
///
/// ★ **描边墨迹框就是键帽矩形本身，不许预先内缩**（用户实测「描边只在右侧
/// 和下方，左侧与上方看不到」）：windui 的 `stroke_round_rect` 把传入矩形当作**墨迹外框**
/// ——内部已经再内缩半个笔宽去建中心线（`.3rdParty/wind-ui-rust-0.35.0/src/render/skia.rs`
/// 那句「内缩后描边正好落在 (x,y,w,h) 框内」）。这里过去又内缩了一次半个笔宽，于是传进去的
/// 矩形四条边全落在**半像素**上；而 windui 绘制前会把矩形四边吸附到物理像素整数
/// （`align_to_device`，`.5` **向上**取整）：左/上边被推到下一列，右/下边留在原位 ⇒ 墨迹整体
/// 往右下挪 1px，随后画的内衬填色正好把左、上两条边**整个盖掉**。
///
/// `radius` 只影响第三个数（内衬怎么接描边），见 [`map_image_target_rect`]。
fn cap_rects(rect: Rect, radius: f32) -> (Rect, f32, Rect) {
    (rect, BORDER_W, map_image_target_rect(rect, radius))
}

/// 内衬（底色）该用的圆角 = 键帽圆角 − 一整圈笔宽。
///
/// 描边是"沿中心线向两侧各扩半个笔宽"，它的**内缘**是一条同心但半径小 `BORDER_W` 的弧；
/// 内衬矩形已经内缩了 `BORDER_W`，若还按原 `radius` 画圆角，两条弧在 45° 对角方向上会差
/// 出约 `BORDER_W × 0.41`（1px 时 0.41px）——读数就是圆角处那颗像素既不是描边也不是填色，
/// 而是透出背景（探针 `对角(读数) [. . B F F]` 里那个 `137,79,160`）。
/// 半径跟着内缩，描边内缘与填色外缘才是同一条曲线，圆角处不留缝。
fn cap_fill_radius(radius: f32) -> f32 {
    (radius - BORDER_W).max(0.0)
}

/// 地图/皮肤位图在键帽里的绘制矩形 = `cap_rects` 的内衬矩形（内缩 1px）。
///
/// ★ 抽成纯函数只为钉死一条契约（用户实测贴图溢出红框左/上侧）：
/// 位图必须画在这里，不能画在整颗 `rect` —— 描边墨迹就是键帽矩形的**最外一圈 1px**
/// （见 [`cap_rects`]），底色与贴图走内缩整 1px 的内衬；位图若铺满 `rect` 就把描边盖掉
/// 并往外多出一圈，左/上侧贴图溢到框外。纯函数可被单测直接断言，避免 draw 里改回 `b.rect`。
fn map_image_target_rect(rect: Rect, radius: f32) -> Rect {
    // **圆角 >0**：描边墨迹就是键帽矩形的最外一圈 ⇒ 内衬四边各内缩一整圈笔宽。
    // **圆角 =0**：渲染层走的是另一条分支——把描边**压在边界上**（那是屏幕标注「矩形」工具
    // 要的常规描边语义，见 `runtime::render.rs` 里四条边各填一个矩形的写法）。经物理像素
    // 吸附（`.5` 向上）之后：左/上那条落在框内、右/下那条落在框外一列。内衬若还四边内缩，
    // 右/下就会**空出一列背景**（用户实测 ansi_104 + 单色-终端绿，
    // `tokens.radius=0 / gap=9 / unit=45`：截图横切面 `16=描边 | 17..59=填色 | 60=纯背景 | 61=描边`）。
    // ⇒ 圆角 0 时右/下顶到框边才接得上描边。`gap=0` 时邻键的描边正好共用那一列，
    // 所以这一接法对两种 gap 都成立（不会把相邻键的分隔线加粗）。
    let extra = if radius > 0.0 { BORDER_W } else { 0.0 };
    Rect::new(
        rect.x + BORDER_W,
        rect.y + BORDER_W,
        (rect.w - BORDER_W - extra).max(1.0),
        (rect.h - BORDER_W - extra).max(1.0),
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
