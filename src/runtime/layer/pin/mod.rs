//! 贴图窗：把一张图**无边框**钉在桌面上。
//!
//! 这是"叠层"的第二个消费方（[`crate::runtime::layer::region`] 是第一个）。它不铺底图，
//! 只显示贴图内容本身——内容已经是位图（截图裁出来的，或剪贴板文本栅格化的）。
//!
//! # 交互（用户口径）
//!
//! | 手势 | 语义 |
//! |---|---|
//! | 左键按下 | **该贴图升到最上层 + 被选中**，并开始拖动（窗口内**任意点**都能拖，没有拖动条） |
//! | 左键双击 | **关闭** |
//! | 右键单击 | **弹出操作菜单**（另存/关闭/旋转/镜像/透明度，见「右键菜单」节） |
//! | 滚轮 | 放大 / 缩小，**一格 10%**，下限 10%（见下节） |
//! | Ctrl+滚轮 | **整窗透明度**，一格 10%，钳 10%~100%（用户口径） |
//! | Esc | 关闭**选中的那一张**（由 `Runtime` 统一派发，见 `LayerSession::escape_target`） |
//! | Ctrl+S | 把**选中的那一张**另存为 PNG（派发在 `overlay/eventloop.rs`，弹原生保存对话框） |
//!
//! 「选中」是跨窗口的唯一真相，存在 `Runtime`（`SnapMgr::selected_pin`）：点中某张贴图即
//! 选中它（并置顶、画出实边高亮），点到贴图以外的任何地方即取消选中。`Esc` / `Ctrl+S`
//! 都只作用于它。为什么点外面必须取消：`Ctrl+S` 是**全局**键（走低级键盘钩子），选中态
//! 若粘住不放，用户在别的程序里按 `Ctrl+S` 会被我们一直拦下来另存图片。
//!
//! ## ★ Esc 必须由本窗**自己吃掉**（否则一次按键关掉两张）
//!
//! 贴图窗是独立子窗，它有键盘焦点时照样收得到 `WM_KEYDOWN`。而 windui 对**没被消费的**
//! Escape 有一条关窗兜底（`app::UiHost::on_key`：`Key::Escape if resolve_close()`）；
//! 主窗能用 `App::on_shortcut` 拦住它，子窗此前不能（装配子窗时那个槽位恒填 `None`）。
//! 于是按下 Esc 会**同时**发生两件事：
//!
//! 1. 我们的低级键盘钩子 → `Runtime` 派发 → 关掉**选中的那一张**；
//! 2. 那个持有键盘焦点的贴图窗自己 → 兜底 → 把自己关掉。
//!
//! 两张图一起消失，其中"另一张"就是当时有焦点的那个（多半是最后 pin 的那张）——
//! 这正是用户报的"选中的消失了，最后一张被 pin 的也消失了"。修法是补丁 026 给子窗开的
//! 口子：`Window::on_shortcut(|_, ev| ev.key == Key::Escape)`，本窗声明 Escape 归自己，
//! 兜底就轮不到了（见 `open()`）。**别再把这行删掉**，删了就是"一次 Esc 关两张"复发。
//!
//! # 缩放：滚轮 10% 一档，光标下的那一点不动
//!
//! 用户口径：*"图片被 pin 后，我希望可以通过滚轮进行放大/缩小。并且在图片
//! 左上角以百分比的样式显示缩放因子。缩放，每次以10%为滚轮尺度。最低只能到10%。"*
//!
//! 三个约束定下了实现形状：
//!
//! - **窗口必须跟着缩放**。贴图窗是**非分层**窗口，"透明"区域实际是黑（见 `paint` 的
//! 注释），所以不能"窗口不变、图在窗口里缩小"——那会露出一圈黑边。
//! - **缩放锚在光标**：`zoom_anchor` 保持光标底下那个**图片像素**不动（图像查看器的标准
//! 手感）。锚点必须算在**图片**左上角上（不是窗口左上角），因为窗口还多出让给描边的
//! `FRAME` 圈，两者缩放比不同，混着算会每滚一格漂一点。
//! - **改尺寸不能在 `on_event` 里做**。`SetWindowPos` 会**同步**派发 `WM_SIZE`，而
//! `WM_SIZE` 的处理里要重新借一次窗口状态去 `paint`——那正是 windui 铁律 6 说的
//! `&mut` 别名。所以尺寸走 `ctx.defer_blocking`（框架给的延后通道，事件分发完全返回后
//! 才跑），与 `ctx.open_window` 同一个理由、同一条路。
//!
//! 还有**第四个**约束，是用户报"长图放大之后图片并没有放大，只是外部的边框
//! 在放大"之后补上的：
//!
//! - **窗口样式必须是 `WS_POPUP`**（windui 补丁 095，`open()` 里的 `.popup(true)`）。
//! 固定大小 + `frameless` 的窗样式仍是 `WS_OVERLAPPEDWINDOW` 一族，`CreateWindowExW` 与
//! `SetWindowPos` 都按 `WM_GETMINMAXINFO` 的跟踪尺寸收口：宽硬下限 `SM_CXMINTRACK`
//! （本机 136，`ptMinTrackSize` 写 1 也压不到更低），高上限约一屏（本机 1100）。
//! 于是窄长条图（多行短文字栅格化出来的，12:1 那种）窗口被顶宽、`fit_aspect` 把图居中
//! 露出两侧黑边；长图放大到窗高越过上限后**图片高度被钉死**，而窗口另一维还在按百分比
//! 长——图片尺寸冻结、外框继续变大，正是用户看到的现象。换成 `WS_POPUP` 后两项收口
//! 全部消失（`tests/probes/pin_zoom_clamp_probe.rs` 变体 3 实测 2×80 / 3000×80 /
//! 60×4000 原样授予），窗口尺寸才真正等于"图片 × 缩放 + 2×FRAME"。
//! **别删 `.popup(true)`**：删了就是"极端宽高比贴图图片不缩放"复发
//! （`pin_zoom_e2e_probe` 会红，已实测）。
//!
//! 每格 10% 的判定挂在**累计滚轮量**上（`WHEEL_DELTA = 120` 一格，见
//! `PointerKind::Wheel`）：精密触控板会连着发好几个小 delta，只看符号会把 10% 当一格发出去。
//!
//! 多张贴图各自是一个窗口（同一 owner 的 owned 子窗），所以"点哪张动哪张"要靠**三条**
//! 保证：
//! ① 捕获必须**谁申请谁归还**——`ctx.capture()` 之后漏掉 `ctx.release_capture()`，
//! 那个窗口就永久持有 OS 鼠标捕获，全屏的按下全归它（症状：只有一张贴图能被拖动）；
//! ② 点击时 `SetWindowPos(HWND_TOPMOST)` 把它提到同级最顶（不然 z 序只是创建顺序）；
//! ③ 点击时把"选中"写进 `Runtime`，并让上一张重绘掉高亮。
//! 三条都由 `tests.rs` 的回归测试钉住。
//!
//! 窗口**不抢焦点**（贴图不该打断用户正在打的字），所以 Esc / Ctrl+S 都不能靠窗口自己的
//! 按键——它们走全局钩子那条路。上一条"子窗要自己吃 Escape"说的是**别**让宿主的兜底把
//! 窗口关掉，不是让本窗去处理 Esc 语义：语义只有 `Runtime` 那一处。
//!
//! # 描边：2px 分层边框（不是发光）
//!
//! 用户口径：*"pin 图时，图片边缘还是要向外发光比较好……我主要是担心，我们
//! 当前只有 1px 的灰色边框，有时候不太好分辨。又或者图片本身灰色、边框灰色、并且我们屏幕
//! 背景也灰色，那就完全无法分辨了……又或者，我们增加 2 层边框线？外层灰色，外外层黑色。
//! 这样可能操作既简单又有层次？"*
//!
//! 采纳"两层"这个方向，理由：发光（向外朦胧）要求贴图子窗走**分层**（逐像素透明），而
//! `layered` 后端的 `PARKED` 是**进程级**原子（覆盖层休眠时省 8~33MB 用）——一旦给子窗开
//! 分层，覆盖层休眠会把贴图一起抹掉。而"分层边框"**不需要任何分层**：它只是多画一圈像素。
//!
//! 落地方式是**两层描边 + 一圈留白**（`FRAME = 2` 物理像素）：
//!
//! | 环 | 半径 | 颜色 | 作用 |
//! |---|---|---|---|
//! | 外环 | 最外 1px | 近黑 `(24,28,32)` | 压住**浅色**背景，也给内圈一个对比底 |
//! | 内环 | 第 2 个像素 | 近白 `(246,248,251)` | 压住**深色**背景；把图和桌面隔开一档 |
//! | 选中 | 外环换成主色蓝 `(76,139,245)` | | "我点的就是这张"（Esc / Ctrl+S 作用对象） |
//!
//! 两层一深一浅，**任何背景色下至少有一层能和背景拉开**——这正是"层次感"的本质（发光好看
//! 也只是因为它同时提供了明暗两极）。窗口因此比图片**大 2×FRAME**：图片仍然 1:1 落在截图
//! 原位（见 `pin_placement`），多出来的那两圈用于描边。
//!
//! # 右键菜单为什么用原生 `TrackPopupMenu`，而不是 `Element` 上下文菜单
//!
//! 贴图窗只有图片那么大，windui 的上下文菜单是**窗内浮层**（按窗边界钳位）塞不进去。
//! 所以右键菜单改走 **Win32 原生弹出菜单**（`platform::win_util::menu_*`）——它在屏幕任意
//! 位置弹出、天然支持子菜单（透明度那档）。原生菜单自带嵌套消息泵，会阻塞到用户松开为止，
//! 因此**必须在 `ctx.defer_blocking` 的延后任务里弹**，事件分发里同步弹会重入窗口过程
//! （`&mut` 别名 UB，见 `PinWidget`）。
//!
//! 菜单落地在 `show_context_menu` + `PinWidget`（`Rc<RefCell<PinCanvas>>`
//! 封装让延后任务能访问画布）。Ctrl+S 与右键「另存为」**都存当前（含变换后）的位图**：
//! Ctrl+S 作用于选中的那一张，右键作用于这一张。 之前 Ctrl+S 存的是出厂那一份，
//! 于是"我看到灰度的图、存出来是彩色的"——脚本能回写之后这会变成常态，故收敛成一条语义。
//! 出厂那份仍可从「恢复原图」拿回来（它存在 `OpenPin.content` 里，不受变换影响）。
//!
//! # 为什么不用 `Element::window_drag()`
//!
//! 那个返回 `HTCAPTION`，之后鼠标消息**进不了客户区**，`PointerEvent::click_count`
//! 拿不到 → 双击取消直接失效。自己缓存 HWND 调 `SetWindowPos` 才是正解。
//! 缓存 HWND 还顺带省掉了"每次鼠标移动都 `FindWindowW` 扫一遍顶层窗口"。

use crate::core::image::RgbaBitmap;
use crate::runtime::Runtime;
/// 贴图窗标题前缀。**天然唯一**（带序号），所以 `post_close_by_title` 可以直接按标题关。
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use windui::geometry::Point;
use windui::render::image::Image as WImage;

// ─── 拆分 ───
// 行为按域切文件：geom 几何/取色、canvas 绘制与控件、menu 右键菜单、
// save 存取操作、window 开窗与摆位、tests 单测。共享状态（PinCanvas/PinWidget
// 结构体、常量、PINS 登记表）留本文件——子模块作为 pin 的后代可见此处私有项；
// 跨子模块引用一律 `pub(super)`。对外 API 经下方重导出保持 `pin::xxx` 路径不变。
mod canvas;
mod geom;
mod menu;
mod save;
#[cfg(test)]
mod tests;
mod window;

pub(crate) use save::{apply_script_image, current_bitmap, current_hwnd, save_view_png};
pub(crate) use window::open;

pub const PIN_TITLE_PREFIX: &str = "CurSeen 贴图 #";

/// 贴图窗标题。
pub fn pin_title(seq: u32) -> String {
    format!("{PIN_TITLE_PREFIX}{seq}")
}

/// 图片四周预留的**描边宽度**（物理像素，每边）。
///
/// 窗口 = 图片 + `2 * FRAME`。为什么要有它：用户要"边缘有层次、任何背景下都能分辨"
/// （见模块头的表）。描边必须画在图片**外面**，否则灰色图片 + 灰色边照样分不出来；
/// 画在外面就需要窗口比图片大一点，否则会盖掉图片自己的边缘像素。
pub(super) const FRAME: i32 = 2;

/// 外环（最外层 1px）颜色：近黑。压浅色背景。
pub(super) const RING_OUTER: (u8, u8, u8) = (24, 28, 32);
/// 内环（第 2 个像素）颜色：近白。压深色背景，把图片和桌面隔开一档。
pub(super) const RING_INNER: (u8, u8, u8) = (246, 248, 251);
/// 选中时的外环颜色（主色，与"我点的就是这张"一一对应）。
pub(super) const RING_SELECTED: (u8, u8, u8) = (76, 139, 245);
/// 悬停（未选中）时的外环颜色：主色的淡版。
pub(super) const RING_HOVER: (u8, u8, u8) = (150, 180, 225);

// ── 右键菜单命令 ID 与透明度 ──────────────────────────────────────────────
//
// 右键菜单改用 **原生 `TrackPopupMenu`**（不用 windui 的 `show_context_menu`：那是
// 窗内浮层、贴图窗太小塞不下，所以换成 Win32 原生菜单，支持子菜单；理由详见模块头）。
// 命令 ID 从 [`CMD_BASE`] 起连续分配，`0` 留给 `TrackPopupMenu` 的"没选中"哨兵（不重叠）。

/// 右键菜单命令 ID 基底（< 它的保留给 0 哨兵）。
pub(super) const CMD_BASE: i32 = 0x2000;
/// 另存为 → 弹原生保存对话框。
pub(super) const CMD_SAVE: i32 = CMD_BASE;
/// 关闭 → 按标题投递 `WM_CLOSE`。
pub(super) const CMD_CLOSE: i32 = CMD_BASE + 1;
/// 顺时针 90°。
pub(super) const CMD_ROT_CW: i32 = CMD_BASE + 2;
/// 水平镜像。
pub(super) const CMD_MIRROR_H: i32 = CMD_BASE + 3;
/// 垂直镜像。
pub(super) const CMD_MIRROR_V: i32 = CMD_BASE + 4;
/// 取色：进入吸管模式（用户口径）。光标变十字，悬停显示光标下图片像素的
/// 颜色（`#RRGGBB`），单击复制并显示「已复制」，`Esc` / 再右键 / 点图片外退出。
pub(super) const CMD_PICK: i32 = CMD_BASE + 5;
/// 恢复原图：把这张贴图的像素换回**钉进来那一刻那张**。走的是与旋转/镜像/脚本回写
/// **同一条缝**（`set_canvas_bitmap`），所以尺寸重算、两段式借用一格都不省。
/// 占的是回收掉的 0x2006 空号（`取色`=+5 与 `锁定`=+7 之间那个洞，全仓无其它引用；
/// 命令号唯一性由 `menu_command_ids_are_unique_and_reserve_zero` 钉住，两个菜单项同号是最难查的一类串味）。
pub(super) const CMD_RESTORE: i32 = CMD_BASE + 6;
/// 锁定图片：**完全锁定**（用户口径）——Esc / 双击关不掉、拖不动、
/// 滚轮缩放与 Ctrl+滚轮透明度全部禁掉；只有右键菜单「锁定图片」解除或「关闭」才会变。
pub(super) const CMD_LOCK: i32 = CMD_BASE + 7;
/// 透明度子菜单项基底：`CMD_ALPHA_BASE + alpha/10`（10%→1 … 100%→10）。
pub(super) const CMD_ALPHA_BASE: i32 = CMD_BASE + 8;
/// 「脚本」子菜单项基底：`CMD_LUA_MENU_BASE + idx`（脚本在 `menu_items()` 里的稳定索引）。
pub(super) const CMD_LUA_MENU_BASE: i32 = CMD_BASE + 100;
/// 「脚本」子菜单**没有任何脚本**时的灰色占位项文本（用户口径："没有相关脚本就留空"）。
///
/// 子菜单恒挂载，但不允许"点了弹一片白"——留一条置灰说明，把"目录里没脚本"讲清楚。
/// ★ 改这个串要同步下面的宽度估算表（它是按字面宽度算右缘让位的）。
pub(super) const LUA_SUB_EMPTY_HINT: &str = "（暂无脚本）";
/// ★ 编译期钉死：脚本命令区间（`+100` 起）必须与透明度区间（`+1`…`+10`）错开。
///
/// 两段区间都是常量、结论编译期就已知，写成运行期 `assert!` 会被 clippy 判成
/// "断言结果恒定"（除了占地什么也没挡住）——所以塞进 const 断言。
const _: () = assert!(CMD_LUA_MENU_BASE > CMD_ALPHA_BASE + 10);

/// 透明度下限（用户口径：10%~100%）。
pub(super) const ALPHA_MIN: u8 = 10;
/// 透明度上限。
pub(super) const ALPHA_MAX: u8 = 100;
/// 透明度一档（子菜单项 / Ctrl+滚轮都是它）。
pub(super) const ALPHA_STEP: u8 = 10;

/// 贴图画布：一张图 + 两层描边，可拖动、可滚轮缩放。
struct PinCanvas {
    rt: Rc<std::cell::RefCell<Runtime>>,
    seq: u32,
    /// **当前位图**（可能已被右键菜单旋转/镜像过）。渲染时与 `img` 是一致的像素，但 `img`
    /// 是渲染后端建好的不可变字面（windui 的 `WImage`），变换后要重建 —— 所以这里额外存一份
    /// 纯数据位图，右键菜单的「另存为」从它取当前内容，不必反推渲染对象。
    bitmap: Rc<RgbaBitmap>,
    img: WImage,
    /// 本窗口的 DPI 比例（物理/逻辑）。**必须由 `open()` 从 `WorldMap` 传进来**，不能在
    /// `paint` 里现调 `display::dpi_scale()`：那会让单元测试依赖跑测试那台机器的缩放，
    /// 像素断言（`pin_draws_two_layers_of_border_around_the_image`）就会随机器变色。
    dpi: f32,
    /// 缩放百分比（[`ZOOM_MIN`]-[`ZOOM_MAX`]，一档 [`ZOOM_STEP`]）。100 = 图片原始像素。
    pct: Cell<u32>,
    /// 滚轮累计量（攒够一个 `WHEEL_DELTA` 才动一档，见模块头）。
    wheel: Cell<i32>,
    /// 自身 HWND（首次事件时缓存，避免每次移动都按标题找窗）。
    hwnd: Cell<isize>,
    /// DWM 圆角是否已按当前位图设置过（`paint` 只设一次；换图时在 `set_canvas_bitmap`
    /// 里置回 `false`，下一帧按新像素重新判定）。
    corner: Cell<bool>,
    /// 抓取点（**物理**客户区坐标）。`PointerEvent::pos` 是逻辑坐标，见 `on_event`。
    drag: Cell<Option<Point>>,
    /// 指针是否在窗内（悬停描边用）。
    hover: Cell<bool>,
    /// 命令窗口的**逻辑**尺寸（`on_wheel` 缩放时算好并写入）。`paint` 用真实窗口尺寸作画，
    /// 离屏单测没有真窗口（hwnd=0，`GetWindowRect` 查不到）——这一格作为确定性回退，
    /// 让"图片必须填满命令尺寸"可被单测钉死（见 `pin_image_fills_the_commanded_window_size`）。
    target_size: Cell<Option<(i32, i32)>>,
    /// 窗口整窗不透明度（百分比，[`ALPHA_MIN`]-[`ALPHA_MAX`]，默认 100 = 完全不透明）。
    /// 只读不改像素：经 `platform::win_util::set_window_alpha` 设到 OS 层（`WS_EX_LAYERED`）。
    alpha_pct: Cell<u8>,
    /// ★ 取色模式（右键菜单「取色」进入）：悬停显示光标下图片像素的颜色，
    /// 单击复制。只在本窗的图片上取样（吸管不吸图外——那有截图取色）。
    pick: Cell<bool>,
    /// 取色悬停点：窗口**逻辑**本地坐标 + 该点图片像素的 RGB。光标不在图片上时 `None`。
    pick_at: Cell<Option<(Point, [u8; 3])>>,
    /// 刚复制过（徽标显示「已复制 …」）；光标一移动就过期，不引入任何定时器。
    pick_copied: Cell<bool>,
}

#[derive(Clone)]
struct PinWidget(Rc<RefCell<PinCanvas>>);

// 贴图画布登记表：`seq → 那张窗的画布`。两个读者（脚本回写、 的 Ctrl+S）
// 都要"给我一个 seq/hwnd，我把活干在那扇窗上"，而画布平时只活在贴图窗自己的闭包里。
//
// ★ 为什么是 `thread_local` 而不是 `static Mutex`：`Weak<RefCell<PinCanvas>>` 不是 `Send`
// （`RefCell` 不是 `Sync`），写进 `static` 直接编不过；而登记（建窗时）与消费（覆盖层
// 消息回调、贴图自己的菜单任务）本来就都在 UI 线程。
//
// 存 `Weak`：贴图窗随时可能被用户关掉。握强引用会把关掉的窗吊住不销，那是比"这次没改成"
// 严重得多的泄漏；升级失败 ⇒ 如实报"那张贴图不在了"。死条目在下一次登记时顺手清掉。
thread_local! {
    static PINS: std::cell::RefCell<std::collections::HashMap<u32, std::rc::Weak<RefCell<PinCanvas>>>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
}

/// 建窗时登记（`seq` 在建窗之前就定了，而 `own_hwnd` 要到第一次事件才有值——所以登记
/// 挂在这里，不挂在"脚本触发时"：那会让 Ctrl+S / 回写只对"跑过脚本的贴图"生效）。
fn register_pin(seq: u32, rc: &Rc<RefCell<PinCanvas>>) {
    PINS.with(|m| {
        let mut m = m.borrow_mut();
        m.retain(|_, w| w.strong_count() > 0);
        m.insert(seq, Rc::downgrade(rc));
    });
}

/// 按 `seq` 取画布（Ctrl+S 用：它作用于"选中的那一张"）。
fn pin_by_seq(seq: u32) -> Option<Rc<RefCell<PinCanvas>>> {
    PINS.with(|m| m.borrow().get(&seq).and_then(|w| w.upgrade()))
}

/// 按 HWND 取画布（脚本回写用：脚本手里只有 `ctx.hwnd`）。
///
/// 扫值而不是再开一张 `hwnd → …` 的表：贴图数量是个位到几十的量，两把表只会有一天
/// 一把新一把旧（加图/关图各要记得改两处）。
fn pin_by_hwnd(hwnd: isize) -> Option<Rc<RefCell<PinCanvas>>> {
    if hwnd == 0 {
        return None;
    }
    PINS.with(|m| {
        let m = m.borrow();
        m.values()
            .filter_map(|w| w.upgrade())
            .find(|rc| rc.borrow().own_hwnd() == hwnd)
    })
}
