//! 剪贴板历史的对外 API：启动/配置同步、面板显隐与几何、置顶项、待办状态。
//!
//! `modules::clipboard` 与脚本只经这里发命令，不直接碰管理器内部。

use std::collections::hash_map::DefaultHasher;
use std::ffi::c_void;
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Mutex, Once, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use windows::core::{Interface, HSTRING, PCWSTR};

// 兄弟子模块同属本模块命名空间，glob 互引（未用不告警）。
use super::panel::*;
use super::*;

/// 计数用的数字压缩（纯函数）。
///
/// ★ 用户担心"以后有 123454 条，装得下吗"。计数区宽度是固定的（搜索框固定后剩下的
/// 那一条），所以数字本身也必须有长度上界：
/// * `< 1 万` 原样显示（日常就是这个量级，精确值更有用）；
/// * `<= 99.9 万` 用「万」取整（123454 → `"12万"`）；
/// * 再大一律收成 `"99万+"`（`usize::MAX` 那 20 位数字不可能显示，也不能让它撑破
/// 顶栏）。
pub(crate) fn compact_num(n: usize) -> String {
    if n < 10_000 {
        format!("{n}")
    } else if n <= COUNT_SAFE_MAX {
        format!("{}万", n / 10_000)
    } else {
        "99万+".to_string()
    }
}

/// 顶栏那条计数（纯函数，可单测）。
///
/// ★ 用户第 7 点的答案：不新增底部状态栏，把计数塞进顶栏右侧那条本来就空着的缝里。
/// 于是——**没筛选**时是「128 条」；**正在筛选**时变成「3 / 128」（命中 / 该页签总数），
/// 筛选中也一样看得到总数，UI 一行都没多。
pub(crate) fn count_text(total: usize, shown: usize) -> String {
    if shown == total {
        format!("{} 条", compact_num(total))
    } else {
        format!("{} / {}", compact_num(shown), compact_num(total))
    }
}

/// 存储告知条文案（临时占用顶栏那条计数空位，见 [`WARN_SHOW_MS`]）。
///
/// 只报量级，单位直接写作 GB——用户自己说的是"到 5G 的时候就提示"，那就按这句口头习惯
/// 走，不去争 1024 / 1000 那笔换算账。
///
/// ★ 字数是有硬约束的：这条 borrow 的是顶栏那条**计数**空位（宽 94px，见
/// [`count_fits_its_slot_even_when_the_number_gets_long`]），汉字比数字贵得多，所以
/// 只写"已占 N GB"而不是"图片原件已占用 N GB"——后者实测 102px，会直接画到三颗按钮上。
pub(crate) fn warn_bytes_text(b: u64) -> String {
    const GB: u64 = 1024 * 1024 * 1024;
    if b >= GB {
        format!("已占 {} GB", b / GB)
    } else {
        format!("已占 {} MB", b / (1024 * 1024))
    }
}

/// 顶栏告知条的两类内容（临时借用计数那条空位，见 [`WARN_SHOW_MS`]）。
pub(crate) enum TopNotice {
    /// 图片原件目录越过告知线，报量级。
    Storage(u64),
    /// 粘贴的文件条目其外部原文件已全部不在原处——这次粘贴**没有**执行。
    SrcMissing,
    /// 全文读取或剪贴板写回失败，已中止粘贴，避免把旧内容发进目标窗口。
    PasteFailed,
}

/// 源文件失效的告知文案。★ 硬约束同 [`warn_bytes_text`]：借用的计数槽位宽度有限，
/// 字数必须压在能实量放下的范围内（见单测 `notice_text_fits_the_count_slot`）。
pub(crate) const SRC_MISSING_NOTICE: &str = "源文件已不在";

/// 告知条文案分派。
pub(crate) fn notice_text(n: &TopNotice) -> String {
    match n {
        TopNotice::Storage(b) => warn_bytes_text(*b),
        TopNotice::SrcMissing => SRC_MISSING_NOTICE.to_string(),
        TopNotice::PasteFailed => "粘贴失败：未写入剪贴板".to_string(),
    }
}

/// 搜索框（原生 EDIT）的格式化矩形：把文本行摁到**垂直居中**的那一条（纯函数）。
///
/// ★★ 用户第 3 点："搜索输入框文本不是垂直居中（Windows 固有缺陷）"。
/// 根因：单行 EDIT 按"字体 ascent+descent 框"居中，而 Segoe UI 的 ascent 明显大于
/// descent，字形的**视觉重心**因此偏上。textus 给的是同一条经验（顶部微量 padding
/// 补偿 ascent>descent），只是它走 windui 自绘、能直接加 padding；这里是**原生 EDIT**，
/// 唯一认的通道是 `EM_SETRECT`——而 `EM_SETRECT` **只对多行 EDIT 生效**（单行控件直接
/// 忽略它）。所以搜索框改成多行 EDIT（不带 `ES_WANTRETURN`，回车照旧被子类吃掉），
/// 再用这条矩形把文本行摁到 `(SEARCH_BOX_H - line_h) / 2 + 1` 的位置。
pub(crate) const fn edit_format_rect(w: i32, line_h: i32) -> RECT {
    let top = (SEARCH_BOX_H - line_h) / 2 + EDIT_VCENTER_NUDGE;
    RECT {
        left: EDIT_PAD_X,
        top,
        right: w - EDIT_PAD_X,
        bottom: top + line_h,
    }
}

/// 顶栏的**可拖动矩形**（`WM_NCHITTEST` 的单一来源）：顶栏除交互控件外**整条都能
/// 按住拖窗**——含放大镜、左侧空白、右侧那条计数、以及顶栏上下那圈 `GAP`
/// （用户口径：只有搜索框与三颗按钮属于交互控件，其余都该能拖）。
///
/// 右边界取 [`count_rect`] 的 right（三颗按钮左沿），上边界取 0（顶栏上方那条 `GAP`）
/// ——"整条顶栏 + 外圈"都属于标题栏，比旧版（只有放大镜那 28px）才好拖得多。
pub(crate) const fn title_drag_rect() -> RECT {
    RECT {
        left: 0,
        top: 0,
        right: count_rect().right,
        bottom: TOP_B,
    }
}

/// 屏幕（客户区）坐标是否落在"可按住拖窗"的顶栏区域（纯函数，可单测）。
///
/// ★ 唯一的例外是 **搜索框**：它是**原生 EDIT 子窗**，抢了 `HTCAPTION` 就等于把点击
/// 从 EDIT 手里偷走——点进去不聚焦、也选不中文字（旧版只放大镜子那块区域，正因
/// 为如此才没出这个 bug）。三颗按钮由 [`top_btn_at`] 在 `WM_LBUTTONDOWN` 里处理，
/// 走默认的 `HTCLIENT` 即可。
pub(crate) const fn title_drag_at(x: i32, y: i32) -> bool {
    let r = title_drag_rect();
    if y < r.top || y >= r.bottom || x < r.left || x >= r.right {
        return false;
    }
    // 搜索框：只在它真正占的那条里让路（上下那条 GAP 仍可拖）。
    if y >= TOP_Y && y < TOP_Y + SEARCH_BOX_H && x >= edit_left() && x < edit_right() {
        return false;
    }
    true
}

/// 顶栏右侧三颗按钮里命中的是哪一颗（自右往左 `0`=关闭 `1`=收起 `2`=置顶）；
/// 不在按钮上返回 `None`。
///
/// 几何单一来源：绘制、悬停、点击三处都走它，免得"画在 A 处、点在 B 处"。
pub(crate) const fn top_btn_at(x: i32, y: i32) -> Option<i32> {
    if y < TOP_Y || y >= TOP_B {
        return None;
    }
    // 按钮是半开区间 [right-(i+1)*w, right-i*w)。左缘那 1px 不能用 d/w，
    // 否则 x 恰好落在边界时会被算进右边相邻的按钮。
    let d = PANEL_W - GAP - x;
    if d <= 0 || d > BTN_W * 3 {
        return None;
    }
    Some((d - 1) / BTN_W)
}

/// 滚动条轨道矩形（纯函数）。
pub(crate) const fn scroll_track() -> RECT {
    RECT {
        left: PANEL_W - GAP - SCROLL_W,
        top: LIST_TOP,
        right: PANEL_W - GAP,
        bottom: PANEL_H - GAP,
    }
}

// 虚拟键原始值（稳定，避免依赖枚举变体名称）。
pub(crate) const VK_SHIFT_R: u32 = 0x10;
pub(crate) const VK_MENU_R: u32 = 0x12;
pub(crate) const VK_UP_R: u32 = 0x26;
pub(crate) const VK_DOWN_R: u32 = 0x28;
pub(crate) const VK_RETURN_R: u32 = 0x0D;
pub(crate) const VK_ESCAPE_R: u32 = 0x1B;
pub(crate) const EN_CHANGE_R: u16 = 0x0300;

pub(crate) const MAX_TEXT_BYTES: usize = 100 * 1024;

/// 超限大文本的**预览**保留字节数（按字符边界安全截断）。
///
/// 用户口径：单条大文本不该整个塞进内存——全文落盘到
/// `texts/<内容哈希>.txt`，条目里只留这点预览供列表展示；粘贴/复制时从盘上读全文。
pub(crate) const TEXT_PREVIEW_BYTES: usize = 400;

/// 按**字符边界**安全截取前缀（`&s[..n]` 系 str 切片撞多字节字符会 panic，禁用）。
pub(crate) fn safe_prefix(s: &str, max: usize) -> &str {
    if s.len() <= max {
        return s;
    }
    let mut cut = max;
    while cut > 0 && !s.is_char_boundary(cut) {
        cut -= 1;
    }
    &s[..cut]
}
pub(crate) const THUMB_MAX_W: i32 = 720;

/// 给单个图片文件补列表缩略图时，**源文件超过这么大就不解了**。
///
/// 列表要的只是一张 720px 小图，为它去读一份几百 MB 的 PSD/TIFF 不值得（解码前的
/// IO 与解码器的准备工作都按原尺寸来）。这一刀只影响"有没有预览"，不影响粘贴——
/// 文件条目本来就是引用原路径，粘回去仍是原文件。
pub(crate) const FILE_THUMB_MAX_BYTES: u64 = 128 * 1024 * 1024;

/// 通用读图沿用的**同一个**文件体积上限：两处说清是同一个来源，别立第二把尺子。
pub(crate) const MAX_IMAGE_FILE_BYTES: u64 = FILE_THUMB_MAX_BYTES;

/// 全尺寸原件目录（`images/`）的**告知线**：达到就对用户提示一次。
///
/// 为什么不设硬上限（用户口径）：剪贴板历史是"我不想丢的东西"，为了省空间
/// 偷偷停止保存原件，会让同一张图第一次粘贴有分辨率、过些天就没有——不可预测比占空间更糟。
/// 所以这里只**告知**，不出手清理，删什么由用户自己点。
pub(crate) const IMG_DIR_WARN_BYTES: u64 = 5 * 1024 * 1024 * 1024;

/// 自上次数完目录以来，累计写够这么多字节才重新数一次。数目录是 O(文件数) 的系统调用，
/// 每次捕图都数没必要；而 32MB 对 5GB 的判定精度绰绰有余。
pub(crate) const IMG_DIR_RECOUNT_BYTES: u64 = 32 * 1024 * 1024;

/// `images/` 目录当前占用字节数（只合计顶层文件，不递归）。目录不存在记 0。
pub(crate) fn images_dir_bytes(dir: &std::path::Path) -> u64 {
    std::fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .filter_map(|p| p.metadata().ok())
                .map(|m| m.len())
                .sum()
        })
        .unwrap_or(0)
}

/// 原件目录占用账：为的是不必每次都把整个目录重数一遍。
///
/// `known` = 上一次实数出来的值；`pending` = 那之后新增的（每次写盘顺手加文件的字节数，
/// 一次 stat，几乎免费）。两者之和突破 [`IMG_DIR_RECOUNT_BYTES`] 才真的去重数一次。
pub(crate) struct ImgBudget {
    pub(crate) known: u64,
    pub(crate) pending: u64,
    pub(crate) warned: bool,
}

impl ImgBudget {
    pub(crate) fn new(dir: &std::path::Path) -> Self {
        let known = images_dir_bytes(dir);
        Self {
            warned: known >= IMG_DIR_WARN_BYTES,
            known,
            pending: 0,
        }
    }

    /// 计入本次写入的 `n` 字节；返回 `true` = 该提示了（且保证**每个进程只提示一次**）。
    pub(crate) fn add(&mut self, n: u64, dir: &std::path::Path) -> bool {
        self.pending += n;
        if self.pending >= IMG_DIR_RECOUNT_BYTES || n == 0 {
            self.known = images_dir_bytes(dir);
            self.pending = 0;
        }
        if self.warned || self.known + self.pending < IMG_DIR_WARN_BYTES {
            return false;
        }
        self.warned = true;
        true
    }
}

/// windows 0.62 不导出 `RGB` 宏，这里按 Win32 `RGB(r,g,b)` 约定（BGR 布局）补一个。
#[inline]
#[allow(non_snake_case)]
pub(crate) fn RGB(r: u8, g: u8, b: u8) -> COLORREF {
    COLORREF((r as u32) | ((g as u32) << 8) | ((b as u32) << 16))
}

// ── 跨线程命令派发 ─────────────────────────────────────────────────────
/// 缩略图缓存的 LRU 上限（条）。面板可见行 ~15-20，三屏余量足够翻回浏览；
/// 按 ~1.1MB/条算峰值 ~55MB 且有界（用户实测拖滚动条涨内存的对策）。
pub(crate) const THUMB_CACHE_CAP: usize = 48;
/// 图标位图的 LRU 上限（条）。~2.3KB/条 × 512 = ~1.2MB，即使万条历史也不膨胀
/// （用户问 5000/10000 条的对策）；挤出的随时从盘上小图重解（亚毫秒）。
pub(crate) const THUMB_ICON_CAP: usize = 512;

pub(crate) static CMD_HWND: OnceLock<AtomicUsize> = OnceLock::new();
pub(crate) static START_ONCE: Once = Once::new();
pub(crate) static ORIG_EDIT: AtomicUsize = AtomicUsize::new(0);
/// 后台线程是否已"了结启动"（**成功建好窗、或明确失败，都置位**）。
///
/// ★★ 主线程只能等这个，绝不能死等 [`CMD_HWND`]：建窗失败时后者永远不会被设置，
/// 死等的结果就是——进程在任务管理器里活着，但没有托盘图标、点不开任何界面，
/// 用户只能强杀（实测）。失败也必须让启动继续走完。
pub(crate) static START_DONE: AtomicBool = AtomicBool::new(false);

pub(crate) fn mark_start_done() {
    START_DONE.store(true, Ordering::SeqCst);
}

/// 历史面板当前是否可见。
///
/// ★ 空闲工作集回收的判据之一：面板开着说明用户正在翻历史，此时裁工作集会让下一次
/// 悬停预览/滚动去缺页。由面板线程在 show/hide 时维护，读端是 UI 线程的低频对账。
pub(crate) static PANEL_VISIBLE: AtomicBool = AtomicBool::new(false);

pub fn panel_visible() -> bool {
    PANEL_VISIBLE.load(Ordering::Relaxed)
}

/// 模块配置镜像（命令载荷）。
#[derive(Clone, Copy)]
pub struct ClipCfg {
    pub enabled: bool,
    pub max_entries: usize,
    /// 粘贴方法：**true = 双击粘贴**（出厂默认，起），false = 单击粘贴（旧行为）。
    /// 面板窗口记忆（config.json 的 `clipboard.panel`；`None` = 无记忆 → 首开居中）。
    pub panel: Option<crate::core::config::ClipPanelGeom>,
}

/// 分类页签。
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum TabKind {
    All,
    Text,
    File,
    Image,
    Link,
    Fav,
}

/// 页签顺序（用户定案）：全部 → 文本 → 链接 → 图片 → 文件 → ★收藏。
/// 文本在前因为它就是"最常翻的东西"，链接紧跟（URL 本质也是文本），图片/文件这两个
/// 重体量的排后面，收藏永远在最右当"快捷视图"。
pub(crate) const TABS: [(&str, TabKind); 6] = [
    ("全部", TabKind::All),
    ("文本", TabKind::Text),
    ("链接", TabKind::Link),
    ("图片", TabKind::Image),
    ("文件", TabKind::File),
    ("★", TabKind::Fav),
];

/// 条目类型。
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Kind {
    Text,
    File,
    Image,
    Link,
}

/// 一条历史条目（JSONL 持久化）。
#[derive(Serialize, Deserialize, Clone)]
pub(crate) struct ClipEntry {
    pub(crate) id: u64,
    pub(crate) kind: Kind,
    pub(crate) text: String,
    pub(crate) files: Vec<String>,
    /// 缩略图路径（app-relative）；仅图片有。
    pub(crate) thumb: Option<String>,
    /// 原图尺寸（图片显示用）。
    pub(crate) w: i32,
    pub(crate) h: i32,
    /// 大文本全文或图片原件的落盘路径（app-relative）。
    ///
    /// 文本超过 `MAX_TEXT_BYTES` 时，`text` 只存预览（前 [`TEXT_PREVIEW_BYTES`] 字节，
    /// 按字符边界截断）；图片条目也复用该字段保存原始分辨率 PNG，不能只按文本理解。
    #[serde(default)]
    pub(crate) full: Option<String>,
    /// 富文本保真（CF_HTML）落盘路径（app-relative，`texts/<内容哈希>.html`）。
    /// 存的是 "HTML Format" 的**原样字节**（含头），粘贴时原样写回 —— 零解析零失真。
    /// 复制时剪贴板上没有 HTML（记事本等纯文本源）或超 [`crate::platform::clipboard_html::MAX_HTML_BYTES`] 时为 `None`。
    #[serde(default)]
    pub(crate) html: Option<String>,
    pub(crate) fav: bool,
    pub(crate) ts: u64,
    pub(crate) hash: u64,
    /// ★ 运行态：`files[]` 引用的外部文件是否**全部**不在原处（懒校验得出，
    /// **不落盘**——U 盘插回来就翻假，持久化会把暂时状态钉死）。
    #[serde(skip)]
    pub(crate) missing: bool,
}

// ── 贴图素材（runtime 的「贴图」快捷键从这里取内容）─────────────────────
//
// ★ 为什么贴图改读这里（用户报）：贴图原本只认自己那份**本次运行**的
// 贴图环——环靠 250ms 轮询碰运气攒内容，重启即空，于是连续按贴图键只会在那一两条
// 之间来回（用户原话："经过一个轮次以后就会重复贴图已经存在屏幕里的图"）。
// 而剪贴板历史早就把图文按复制顺序存好了（还有盘上原件），顺序就是用户在面板里
// 看到的顺序。所以贴图直接读它：图片解原件、文本栅格化、**文件条目跳过**
// （用户口径："文件可以不用"）。
//
// 为什么是一份镜像而不是让 runtime 直接读 `entries`：`entries` 归剪贴板线程独占，
// 跨线程要么等消息（会卡 UI 线程），要么共享锁（面板线程每帧都在碰）。镜像是一份
// 只读快照，在每次条目变动后由**面板线程**重建，读端只 clone 一份就走——一条锁、
// 零等待。代价只有一次 Vec clone（几十条元数据 + 文本），而 `persist()` 每次复制都要
// 把整份历史序列化写盘，这点开销在同一个量级里根本看不见。

/// 一条贴图素材：只收"能钉在桌面上"的两种形态。
#[derive(Clone)]
pub enum PinSource {
    /// 文本（含链接）。超限大文本给的是**面板所见的那份**（预览 + 一句说明）：
    /// 全文在 `texts/` 里，可十几万字栅格化既没意义，也会撞 `text_raster` 的 16384px
    /// 高度上限（那里会返回 `None`，用户看到的是"贴不出来"）。
    Text(String),
    /// 图片：全尺寸原件（`temp/clipboard/images/<hash>.png`）的 app 相对路径。
    /// 没有原件时退回缩略图路径（窄图不降采样，那份本身就是全尺寸）。
    Image(String),
}

/// 镜像里的一条（`id` 只供调用方判"剪贴板换过没有"，不作身份用）。
#[derive(Clone)]
pub struct PinItem {
    pub id: u64,
    pub source: PinSource,
}

/// 镜像深度：贴图回溯档最大 20（`core::config::PIN_CAP_VALUES`），留一点余量。
/// 更旧的内容不会再被回头翻到，没必要每复制一条就跟着搬一次。
pub(crate) const PIN_MIRROR_MAX: usize = 32;

pub(crate) static PIN_MIRROR: OnceLock<Mutex<Vec<PinItem>>> = OnceLock::new();

/// 重建贴图镜像（**只在剪贴板线程上调**，见 [`ClipboardMgr`] 里各变更点）。
pub(crate) fn sync_pin_mirror(entries: &[ClipEntry]) {
    let items: Vec<PinItem> = entries
        .iter()
        .filter_map(|e| {
            let source = match e.kind {
                Kind::Text | Kind::Link => PinSource::Text(e.text.clone()),
                Kind::Image => PinSource::Image(e.full.clone().or_else(|| e.thumb.clone())?),
                // 文件不进贴图（用户口径："文件可以不用"）——但它照旧留在历史面板里。
                Kind::File => return None,
            };
            Some(PinItem { id: e.id, source })
        })
        .take(PIN_MIRROR_MAX)
        .collect();
    let m = PIN_MIRROR.get_or_init(|| Mutex::new(Vec::new()));
    // 中毒也照收：这里存的是纯数据，恢复出来的值仍然自洽（本项目锁的统一口径）。
    *m.lock().unwrap_or_else(|e| e.into_inner()) = items;
}

/// 贴图素材快照（新→旧，只含图片与文本）。剪贴板模块没起来 / 历史为空时为空表。
pub fn pin_items() -> Vec<PinItem> {
    let m = PIN_MIRROR.get_or_init(|| Mutex::new(Vec::new()));
    m.lock().map(|g| g.clone()).unwrap_or_default()
}

// ── 公共入口（供 modules/clipboard 与 UI 调用）───────────────────────────

/// 启动后台管理器线程（幂等）。线程就绪后 `CMD_HWND` 才可用。
pub fn ensure_started() {
    START_ONCE.call_once(|| {
        // ★ 线程必须命名：崩溃报告按 `std::thread::current().name()` 标注出错线程
        // （见 `platform::crash::current_thread_label`），无名线程在报告里对不上号。
        let spawned = std::thread::Builder::new()
            .name("clip-cmd".into())
            .spawn(run);
        if let Err(e) = spawned {
            log::error!("剪贴板: 命令线程启动失败: {e}");
        }
    });
    // ★★ 等"有没有了结"，且**有上限**。以前是 `while CMD_HWND.get().is_none()` 死等：
    // 后台线程一旦在建窗那步失败（老代码是 `.expect` → 线程 panic），CMD_HWND 永远
    // 不会被设置，主线程就在这儿转一辈子 —— 托盘/覆盖层都没机会建出来，进程却活着
    // （僵尸进程）。现在失败也只是让本模块本次不可用。
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while !START_DONE.load(Ordering::SeqCst) {
        if std::time::Instant::now() >= deadline {
            log::error!("剪贴板: 后台线程 5s 未了结启动，放弃等待（本模块本次不可用）");
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

/// 推送配置（容量 / 启用）。每帧配置变化时才应调用。
///
/// ★ 不隐式启动后台线程：剪贴板功能关着时，管理器线程、隐藏监听窗、
/// 系统剪贴板监听链一律不存在。需要它跑起来的调用方（启用边沿）先显式
/// [`ensure_started`]，这里只负责投递。
pub fn set_config(cfg: ClipCfg) {
    let p = Box::into_raw(Box::new(cfg)) as isize;
    if let Some(a) = CMD_HWND.get() {
        let h = HWND(a.load(Ordering::Relaxed) as *mut c_void);
        unsafe {
            let _ = PostMessageW(Some(h), WM_APP_CLIP_CMD, WPARAM(CMD_SETCFG), LPARAM(p));
        }
    } else {
        // 未启动（功能关着）：丢弃这次配置，绝不能顺手把线程拉起来。
        // SAFETY: `p` 就是上面 `Box::into_raw` 交出的那一个，且这条分支里它**没有被投递**
        // （没有别的持有者），取回所有权立刻 drop 正好补上"谁分配谁释放"。
        unsafe {
            drop(Box::from_raw(p as *mut ClipCfg));
        }
    }
}

/// 快捷键：切换面板显隐。
pub fn toggle_panel() {
    ensure_started();
    if let Some(a) = CMD_HWND.get() {
        let h = HWND(a.load(Ordering::Relaxed) as *mut c_void);
        unsafe {
            let ok = PostMessageW(Some(h), WM_APP_CLIP_CMD, WPARAM(CMD_TOGGLE), LPARAM(0));
            log::info!("剪贴板: toggle 已投递 ok={}", ok.is_ok());
        }
    } else {
        log::warn!("剪贴板: toggle 时 CMD_HWND 未就绪");
    }
}

/// 功能开关被关掉时收起面板（无条件，不看当前可见性——见 [`CMD_HIDE`]）。
///
/// ★ 不启动后台线程：从没启用过剪贴板时，"收起面板"没有对象可收。
pub fn hide_panel() {
    if let Some(a) = CMD_HWND.get() {
        let h = HWND(a.load(Ordering::Relaxed) as *mut c_void);
        unsafe {
            let _ = PostMessageW(Some(h), WM_APP_CLIP_CMD, WPARAM(CMD_HIDE), LPARAM(0));
        }
    }
}

/// 「清空历史」按钮（tool.rs 调用）。
///
/// ★ 不启动后台线程：功能关着时没有历史可清，按钮应当是安静的 no-op。
pub fn request_clear_history() {
    if let Some(a) = CMD_HWND.get() {
        let h = HWND(a.load(Ordering::Relaxed) as *mut c_void);
        unsafe {
            let _ = PostMessageW(Some(h), WM_APP_CLIP_CMD, WPARAM(CMD_CLEAR), LPARAM(0));
        }
    }
}

// ── 工具 ───────────────────────────────────────────────────────────────
/// C 字符串（带结尾 NUL）：只给 `CreateWindowExW` / `RegisterClassExW` 这类要 `PCWSTR` 的。
pub(crate) fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// `DrawTextW` 专用：UTF-16 **不带结尾 NUL**。
///
/// ★★★ windows-rs 的 `DrawTextW(hdc, lpchtext: &mut [u16], ..)` 拿 `lpchtext.len()` 当
/// `cchText`，**不会**在 NUL 处停。把 [`wide`]（自带结尾 NUL）直接喂进去，那个 U+0000
/// 就会被当成一个字符画出来——表现是"图标右侧紧贴一个长方形"（豆腐块）。顶栏四个按钮
/// 和垃圾桶图标全中招（用户报）。所有 `DrawTextW` 一律走这里。
pub(crate) fn text16(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

/// 界面字体（Microsoft YaHei）。`px` 传正值，内部按 GDI 习惯取负（负值 = 按磅高取字形）。
pub(crate) unsafe fn make_ui_font(px: i32) -> HFONT {
    CreateFontW(
        -px,
        0,
        0,
        0,
        FW_NORMAL.0 as i32,
        0,
        0,
        0,
        DEFAULT_CHARSET,
        OUT_DEFAULT_PRECIS,
        CLIP_DEFAULT_PRECIS,
        CLEARTYPE_QUALITY,
        DEFAULT_PITCH.0 as u32,
        PCWSTR(wide("Microsoft YaHei").as_ptr()),
    )
}

/// 符号字体：**Segoe UI Symbol**（📌 ✕ 🔍 🗑 在里面都是单色轮廓字形，不会被回退成
/// 彩色 emoji，颜色完全跟 `SetTextColor` 走——与便签 `platform::sticky` 同口径）。
///
/// ★ 质量档用 **ANTIALIASED（灰阶抗锯齿）而不是 CLEARTYPE**（用户二报
/// "图标全是锯齿"）：ClearType 是**亚像素**渲染，靠红蓝边配平白底——那是给正文的；
/// 套在 17px 的小图标上就是一圈彩色镶边 + 阶梯感。灰阶 AA 对图标才是正解。
/// 实测（探针：同一 📌、同一 17px；脚本已随 `temp/` 一次性区清理）：
/// CLEARTYPE 7 级灰阶 + 彩边；ANTIALIASED **13 级灰阶**、边缘干净。
pub(crate) unsafe fn make_sym_font(px: i32) -> HFONT {
    CreateFontW(
        -px,
        0,
        0,
        0,
        FW_NORMAL.0 as i32,
        0,
        0,
        0,
        DEFAULT_CHARSET,
        OUT_TT_PRECIS,
        CLIP_DEFAULT_PRECIS,
        ANTIALIASED_QUALITY,
        (DEFAULT_PITCH.0 | FF_DONTCARE.0) as u32,
        PCWSTR(wide("Segoe UI Symbol").as_ptr()),
    )
}

pub(crate) fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub(crate) fn is_url(s: &str) -> bool {
    let t = s.trim();
    if t.is_empty() || t.contains('\n') || t.contains('\r') {
        return false;
    }
    t.starts_with("http://")
        || t.starts_with("https://")
        || t.starts_with("ftp://")
        || t.starts_with("www.")
}

pub(crate) fn thumbnail_of(shot: &Shot, max_w: i32) -> Shot {
    if shot.w <= max_w || shot.w <= 0 {
        return shot.clone();
    }
    let scale = max_w as f32 / shot.w as f32;
    let nw = max_w;
    let nh = (shot.h as f32 * scale).max(1.0) as i32;
    let stride = (shot.w as usize) * 4;
    let nstride = (nw as usize) * 4;
    let mut out = vec![0u8; (nw as usize) * (nh as usize) * 4];
    for y in 0..nh as usize {
        let sy = (y as f32 / scale) as usize;
        for x in 0..nw as usize {
            let sx = (x as f32 / scale) as usize;
            let s = sy * stride + sx * 4;
            let d = y * nstride + x * 4;
            out[d..d + 4].copy_from_slice(&shot.bgra[s..s + 4]);
        }
    }
    Shot {
        w: nw,
        h: nh,
        bgra: out,
    }
}

/// 缩略图 → 列表**图标**位图（双边适配 ≤`max`，盒式均值）。
///
/// # 为什么在解码入场时预缩（性能，用户实测拖滚动条 CPU 15%）
///
/// 面板每帧对每个可见行做 `StretchDIBits(≤720px → 24px)`，GDI 要读完整源图
/// （~1.5MB/行/帧）——拖滚动条时全屏重绘 × ~20 行，这就是 CPU 大头。预缩成
/// ≤24px 的小位图（~2.3KB）后，每帧从"读 1.5MB"变"读 2.3KB"，且行滚回视图
/// 不再重复付解码/缩放钱（图标全会话常驻，600 条也才 ~1.4MB）。
/// 用**盒式均值**而不是最近邻：缩到 24px 时最近邻整行整列丢像素，图标发花。
pub(crate) fn downscale_to_icon(shot: &Shot, max: i32) -> Shot {
    if shot.w <= 0 || shot.h <= 0 || (shot.w <= max && shot.h <= max) {
        return shot.clone();
    }
    let sc = (max as f32 / shot.w as f32).min(max as f32 / shot.h as f32);
    let nw = ((shot.w as f32 * sc) as i32).clamp(1, max);
    let nh = ((shot.h as f32 * sc) as i32).clamp(1, max);
    let stride = shot.w as usize * 4;
    let nstride = nw as usize * 4;
    let mut out = vec![0u8; nstride * nh as usize];
    for dy in 0..nh as usize {
        let sy0 = dy * shot.h as usize / nh as usize;
        let sy1 = ((dy + 1) * shot.h as usize / nh as usize)
            .max(sy0 + 1)
            .min(shot.h as usize);
        for dx in 0..nw as usize {
            let sx0 = dx * shot.w as usize / nw as usize;
            let sx1 = ((dx + 1) * shot.w as usize / nw as usize)
                .max(sx0 + 1)
                .min(shot.w as usize);
            let (mut r, mut g, mut b) = (0u32, 0u32, 0u32);
            let mut n = 0u32;
            for sy in sy0..sy1 {
                let rowbase = sy * stride;
                for sx in sx0..sx1 {
                    let p = rowbase + sx * 4;
                    b += shot.bgra[p] as u32;
                    g += shot.bgra[p + 1] as u32;
                    r += shot.bgra[p + 2] as u32;
                    n += 1;
                }
            }
            let d = dy * nstride + dx * 4;
            out[d] = (b / n) as u8;
            out[d + 1] = (g / n) as u8;
            out[d + 2] = (r / n) as u8;
            out[d + 3] = 255;
        }
    }
    Shot {
        w: nw,
        h: nh,
        bgra: out,
    }
}

/// PNG 文件 → 全尺寸位图。
///
/// ★ 实现已挪到 [`crate::platform::screenshot::load_png`]：那边是 `save_png` 的语义
/// 对家，而脚本侧也要读图（`ext:load_image`），两处必须共用一份解码。这里保留同名薄委托，
/// 因为这个模块里那四条调用链与两条"落盘再读回"的测试都认这个名字。
pub(crate) fn shot_from_png(path: &std::path::Path) -> Option<Shot> {
    crate::platform::screenshot::load_png(path)
}
/// 看着像图片扩展名？只用来挡住明显不是图片的文件（exe / zip / 视频…），别让
/// worker 为它们白跑一次 IO。能不能真的解出来交给 WIC——系统没装对应解码器时
/// （本机 WebP 就缺），`CreateDecoderFromFilename` 会直接失败，这里静默跳过。
pub(crate) fn is_image_ext(path: &str) -> bool {
    let ext = path
        .rsplit(['\\', '/'])
        .next()
        .and_then(|n| n.rsplit_once('.'))
        .map_or("", |(_, e)| e);
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "png"
            | "jpg"
            | "jpeg"
            | "jfif"
            | "gif"
            | "bmp"
            | "webp"
            | "ico"
            | "tif"
            | "tiff"
            | "heic"
            | "avif"
    )
}

/// 单文件图片 → 列表缩略图（也是预览大图的唯一来源）。
///
/// ★★★ WIC 的必经链路是 **`frame → scaler → converter → CopyPixels`**，三步都不能省：
///
/// ① **`CopyPixels` 不做像素格式转换**——它只按你给的 stride 把源字节原样拷出来，
/// "请求 BGRA" 不等于 "得到 BGRA"。 实测同一张图四种容器：JPEG/PNG/BMP
/// 的 alpha 是垃圾（25% 为 0，无法画），GIF 更彻底——它的原生格式是 `8bppIndexed`，
/// 拷出来的是**调色板索引**，中心像素 `[0,0,0,0]`（全透明），画上去一片空白。
/// 插上 [`IWICFormatConverter`] 显式转到 `GUID_WICPixelFormat32bppBGRA` 后，
/// alpha 归位（全部 255）、颜色也对得上（背景白 `[255,255,255,255]`）。
/// ★ 与录屏那条 MF 经验同型：「不显式声明 subtype/stride 就得不到 RGB32」——这里
/// 是「不显式过 converter 就得不到 BGRA」。请求的格式 ≠ 拿到的格式，两次都栽在这。
///
/// ★★ 追加实测，**别因此对 converter 掉以轻心**：这台机器上只拆掉
/// converter 那一步，测试仍然通过——scaler 自身也会把调色板图转成 BGRA。但微软
/// 文档写的是 scaler 保持源像素格式，本机行为属于未文档化的实现细节；留着
/// converter 是几乎不花钱的双重保险。（而**两个都拆**就一定炸：见那条测试的判据。）
///
/// ② **顺序必须是先 scaler 再 converter**。反过来的话会先把全尺寸解码出来再缩，
/// 4000×3000 实测峰值 **45.8MB**（decoder 会拉整幅缓冲）；先缩则全程只占
/// 720×540×4 = **1.48MB**，而且更快（同一张 big.jpg：全解 21ms → 先缩 9ms）。
pub(crate) fn decode_image_file(factory: &IWICImagingFactory, path: &str) -> Option<Shot> {
    decode_image_with_target(factory, path, Some(THUMB_MAX_W as u32))
}

/// 同一条 WIC 链，**目标宽度是参数**：`None` = 原尺寸（跳过 scaler）。
///
/// ★ 为什么必须共用这一份：`frame → [scaler] → converter → CopyPixels` 的四步、
/// 以及"必须过 converter 才拿得到 BGRA"（见上面那段实测），都是这条链的**规则**；
/// 抄一份出来给"读图"用，等于让两条路各记一套规则——一条改了另一条不会红。
/// 共用之后唯一的差别就是缩放目标：缩略图给 `Some(720)`，读文件给 `None`。
pub(crate) fn decode_image_with_target(
    factory: &IWICImagingFactory,
    path: &str,
    target_w: Option<u32>,
) -> Option<Shot> {
    unsafe {
        let dec = factory
            .CreateDecoderFromFilename(
                &HSTRING::from(path),
                None,
                GENERIC_READ,
                WICDecodeMetadataCacheOnLoad,
            )
            .ok()?;
        let frame = dec.GetFrame(0).ok()?;
        let (mut w, mut h) = (0u32, 0u32);
        frame.GetSize(&mut w, &mut h).ok()?;
        if w == 0 || h == 0 {
            return None;
        }
        // 目标宽度：缩略图那条给 720（窄图不放大），读文件那条给 `None` = **原尺寸**。
        // 原尺寸时**不建 scaler**：多一道 Fant 重采样没有意义，还多一次整幅拷贝。
        let (nw, nh, scaled) = match target_w {
            Some(t) => {
                let nw = t.min(w);
                let nh = ((h as f64) * (nw as f64 / w as f64)).max(1.0) as u32;
                (nw, nh, true)
            }
            None => (w, h, false),
        };
        let scaler: Option<IWICBitmapScaler> = if scaled {
            // WIC 的 Fant 重采样比 [`thumbnail_of`] 的最近邻好得多，所以这里直接缩到目标宽，
            // 不再二次采样。窄图也不放大，与 `thumbnail_of` 同一口径。
            let sc: IWICBitmapScaler = factory.CreateBitmapScaler().ok()?;
            sc.Initialize(&frame, nw, nh, WICBitmapInterpolationModeFant)
                .ok()?;
            Some(sc)
        } else {
            None
        };

        let conv: IWICFormatConverter = factory.CreateFormatConverter().ok()?;
        // 源：缩过就用 scaler，原尺寸就直接用 frame（都是 `IWICBitmapSource`）
        let source: IWICBitmapSource = match &scaler {
            Some(sc) => sc.cast::<IWICBitmapSource>().ok()?,
            None => frame.cast::<IWICBitmapSource>().ok()?,
        };
        conv.Initialize(
            &source,
            &GUID_WICPixelFormat32bppBGRA as *const _,
            WICBitmapDitherTypeNone,
            None,
            0.0,
            WICBitmapPaletteTypeCustom,
        )
        .ok()?;

        let src: IWICBitmapSource = conv.cast::<IWICBitmapSource>().ok()?;
        let stride = (nw as usize) * 4;
        let mut bgra = vec![0u8; stride * (nh as usize)];
        src.CopyPixels(std::ptr::null(), stride as u32, &mut bgra)
            .ok()?;
        Some(Shot {
            w: nw as i32,
            h: nh as i32,
            bgra,
        })
    }
}

/// COM 初始化守卫：保证 `CoInitializeEx` / `CoUninitialize` 配对。
///
/// WIC 走 COM，而 worker 是个**独立的后台线程**——COM 的公寓是线程级的，面板线程
/// 那边初始化过不代表这边有了。这里用 MTA（`COINIT_MULTITHREADED`），与 UI 线程的
/// STA 互不影响。
///
/// ★ 用守卫不手写配对：worker 平时跑 `recv()` 卡着不退出，但如果 SendError 让它
/// 掉出循环（面板关闭），退出路径也得回收——RAII 覆盖全部路径。
pub(crate) struct ComGuard {
    pub(crate) live: bool,
}

impl ComGuard {
    pub(crate) fn new() -> Self {
        let live = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).is_ok() };
        Self { live }
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.live {
            unsafe { CoUninitialize() };
        }
    }
}

/// 单个图片文件 → 列表缩略图（**不存原件**）。
///
/// 与 [`capture_image_bg`] 的关键差别：**这里刻意不存原件**。文件条目本来就是引用
/// 用户的原路径，粘回去自然是原文件、原分辨率，我们再往自己目录里拷一份毫无收益，
/// 只是平白长占磁盘。
pub(crate) fn capture_file_thumb_bg(
    factory: Option<&IWICImagingFactory>,
    path: &std::path::Path,
    dir: &std::path::Path,
) -> Option<CapturedImg> {
    let factory = factory?;
    // 先问大小再决定要不要解：为一张 720px 的小图去读几百 MB 的原始文件不值。
    let meta = std::fs::metadata(path).ok()?;
    if meta.len() > FILE_THUMB_MAX_BYTES {
        return None;
    }
    let shot = decode_image_file(factory, &path.to_string_lossy())?;
    // 与 Image 同一条纪律：按内容（缩略图像素）哈希命名，同一张图反复复制覆盖同一文件，
    // 不会在 `thumbs/` 里堆出历史。
    let hash = compute_sig(Kind::File, "", &[], shot.w, shot.h, Some(&shot)) ^ full_hash(&None);
    let p = dir.join(format!("{hash:016x}.png"));
    if save_png(&shot, &p).is_err() {
        return None;
    }
    Some(CapturedImg {
        rel: to_app_relative(&p),
        w: shot.w,
        h: shot.h,
        icon: downscale_to_icon(&shot, ICON_W),
        thumb: shot,
        // 恒 `None`：这一路**故意不存原件**——它是用户自己的文件，原分辨率一直在
        // 原路径上，不需要我们替他再保管一份。（详情见本函数上方的注释。）
        full: None,
    })
}

/// worker 线程：捕获剪贴板文本（大文本全文落盘 + CF_HTML 原样字节落盘）。
///
/// 与 [`capture_image_bg`] 同构——重活（全文哈希、预览拼装、两次写盘）全在 worker，
/// 面板线程只投递（`CapJob::TextCapture`）与入账（`CapMsg::TextCaptured` → `push`）。
/// 判据与旧同步路径逐行对齐：超限判据 [`MAX_TEXT_BYTES`]、全文文件名 = **全文**内容
/// 签名 `compute_sig(kind, &text, &[], 0, 0, None)`（`push` 的去重哈希掺的就是这个
/// 路径串，必须同参重算）、html 文件名 = CF_HTML 字节的 `DefaultHasher`（沿用旧函数，
/// 同内容落同名文件）。写盘失败各自降级（全文退截断内联、html 置 `None`），
/// 不让 IO 问题拖垮整条捕获链。
pub(crate) fn capture_text_bg(
    kind: Kind,
    text: String,
    html: Option<Vec<u8>>,
    texts_dir: &std::path::Path,
) -> CapturedText {
    // `texts_dir` 在 `ClipboardMgr::new()` 已建；worker 侧兜一次（测试临时目录也走这里）。
    let _ = std::fs::create_dir_all(texts_dir);
    // 超限大文本：全文落盘 `texts/<内容哈希>.txt`，条目只留预览——内存不再抱整篇。
    let (body, full) = if text.len() > MAX_TEXT_BYTES {
        let name = format!("{:016x}.txt", compute_sig(kind, &text, &[], 0, 0, None));
        let path = texts_dir.join(&name);
        match std::fs::write(&path, &text) {
            Ok(_) => (
                format!(
                    "{}\n…（全文已存文件，共 {} 字节）",
                    safe_prefix(&text, TEXT_PREVIEW_BYTES),
                    text.len()
                ),
                Some(to_app_relative(&path)),
            ),
            Err(_) => (safe_prefix(&text, MAX_TEXT_BYTES).to_string(), None),
        }
    } else {
        (text, None)
    };
    // 富文本保真（CF_HTML）：原样字节落盘（零解析零失真）；写失败 → None（粘贴回落纯文本）。
    let html_rel = html.and_then(|blob| {
        let name = format!("{:016x}.html", {
            let mut hs = DefaultHasher::new();
            blob.hash(&mut hs);
            hs.finish()
        });
        let path = texts_dir.join(&name);
        std::fs::write(&path, &blob)
            .ok()
            .map(|_| to_app_relative(&path))
    });
    CapturedText {
        kind,
        body,
        full,
        html_rel,
    }
}

/// worker 线程：捕获当前剪贴板图片（DIB→RGBA 解码 + 缩略 + PNG 编码 + 落盘）。
///
/// 返回 `None` = 自写屏蔽命中 / 剪贴板打开失败 / 已不是图片——与旧同步路径同一
/// 语义（拿不到就放弃，等下一次事件再试）。`last` 缓存上一次结果：同一张图
/// （哈希相同）跳过缩略 + PNG 编码 + 写盘直接复用——重复开面板不再反复编码
/// 同一张大图。哈希与文件名都和 `push` 的去重签名完全一致（同参重算）。
/// 返回值 = `(捕获结果, 本次新写入 `images/` 的字节数)`；字节数交给调用方累加做总量提示。
pub(crate) fn capture_image_bg(
    self_fmt: u32,
    dir: &std::path::Path,
    full_dir: Option<&std::path::Path>,
    last: &mut Option<(u64, CapturedImg)>,
) -> (Option<CapturedImg>, u64) {
    unsafe {
        // 自写屏蔽（与面板线程 `capture` 同判据）：我们粘贴写回触发的更新不收。
        if self_fmt != 0 && IsClipboardFormatAvailable(self_fmt).is_ok() {
            return (None, 0);
        }
        if !crate::platform::clipboard::image_available() {
            return (None, 0); // 投递与执行之间剪贴板可能已变（判据与 `get_image` 同源）。
        }
        // ★ 重写判据的起点：读图前的序列号。读图可能耗时（逐行拷贝 + 解码），期间
        // 用户复制了新内容的话，绝不能拿旧图去盖新板（`maybe_rewrite_board` 写前
        // 还会在开板状态下再验一次）。
        let seq0 = GetClipboardSequenceNumber();
        let shot = match get_image() {
            Some(s) => s,
            None => {
                // ★ 这一行是 「RStudio 复制图片不进历史」唯一缺的证据：
                // 以前这里只 `return (None, 0)`，于是"板上确实有图、读却是空"这种
                // 失败在日志里一个字都没有（源程序只写 PNG/DIBV5、系统给 CF_DIB
                // 合成一个"可用"的答复，真去 GetClipboardData 却可能拿不到）。
                // 留着它，下次任何来源的同形故障都能一眼定位。
                log::warn!("剪贴板: 板上图像格式存在但读不出像素，本次跳过");
                return (None, 0);
            }
        };
        let thumb = thumbnail_of(&shot, THUMB_MAX_W);
        // 与 `push` 完全同一套签名（kind=Image、全文 None）——面板侧 `push`
        // 用同参重算哈希去重，两边必须逐参一致。
        let hash =
            compute_sig(Kind::Image, "", &[], shot.w, shot.h, Some(&thumb)) ^ full_hash(&None);
        if let Some((h0, cap)) = last {
            if *h0 == hash {
                // 缓存命中：不重编码不重写盘。但**重写仍要做**——这次是来源程序又复制
                // 了一次同一张图，板上重新变回"裸图"（没有文件引用），不补的话这一份
                // 直接 Ctrl+V 到桌面又会"没有任何反应"。像素用刚从板上读回的 `shot`，
                // PNG 字节从盘上原件读，都不再付一次编码。
                if let Some(rel) = &cap.full {
                    let file = from_app_relative(rel);
                    if let Ok(bytes) = std::fs::read(&file) {
                        maybe_rewrite_board(self_fmt, seq0, &shot, &bytes, &file);
                    }
                }
                return (Some(cap.clone()), 0);
            }
        }
        let path = dir.join(format!("{hash:016x}.png"));
        let _ = save_png(&thumb, &path);
        // ★ 图标落盘：≤24px 小 PNG（~1-2KB）随缩略图一起
        // 写进 `thumbs/icons/`。下次会话/重启后列表滚动只解这份小图，不再碰 720px。
        let icon = downscale_to_icon(&thumb, ICON_W);
        // ★ 全尺寸原件：**恒存**（用户口径——图片条目本质上都是"文件"，
        // 剪贴板文件夹里必须有一份可上传的备份）。原实现只在**真的被降采样过**时才落：
        // `thumbnail_of` 对窄于阈值的图原样返回（见其首行 `shot.w <= max_w` 分支），
        // 当时这份文件只喂粘贴的像素，再写一遍"纯属浪费"；现在它还是"粘贴为文件"
        // （CF_HDROP）的引用目标，而 `thumbs/` 在语义上是显示用的降采样区，不适合当
        // 引用对象——`images/` 从此是"每个图片条目都有一份原件"的统一契约。窄图的
        // 这一份与缩略图同像素，代价只是一次小 PNG 编码；同图反复复制有 `last` 缓存
        // 与 push 哈希去重兜着，不会反复付。文件名沿用同一个哈希，覆盖同一文件。
        // PNG 字节只编一次：落盘（备份）与上板（重写时的 PNG 格式）共用同一份。
        let png_bytes = encode_png(&shot).ok();
        let full = full_dir
            .and_then(|d| {
                let bytes = png_bytes.as_ref()?;
                let p = d.join(format!("{hash:016x}.png"));
                std::fs::write(&p, bytes).ok()?;
                Some((to_app_relative(&p), bytes.len() as u64))
            })
            .unwrap_or((String::new(), 0));
        let nbytes = full.1;
        let full_rel = Some(full.0).filter(|s| !s.is_empty());
        // ★ 图标文件名必须与 `push` 算出的**条目哈希**一致：`push` 的哈希是
        // `compute_sig ^ full_hash(&full) ^ full_hash(&html)`，而本函数的 `hash` 只到
        // `compute_sig ^ full_hash(&None)`。差一项就会写成 `icons/<捕获哈希>.png`、
        // 读成 `icons/<条目哈希>.png` —— 图标缓存永不命中，删除时还留一堆孤儿。
        let icon_hash = hash ^ full_hash(&full_rel);
        let icons_dir = dir.join("icons");
        let _ = std::fs::create_dir_all(&icons_dir);
        let _ = save_png(&icon, &icons_dir.join(format!("{icon_hash:016x}.png")));
        let cap = CapturedImg {
            rel: to_app_relative(&path),
            w: shot.w,
            h: shot.h,
            thumb,
            icon,
            full: full_rel,
        };
        *last = Some((hash, cap.clone()));
        // ★ 捕获重写（二轮口径）：不进面板的**直接粘贴**也要成立——捕获到
        // 裸图后当场把板替换为"文件引用+像素(+PNG+原样文本/HTML)"，桌面/资源管理器
        // Ctrl+V 得文件、聊天框照旧得图片。备份没落成（编码/写盘失败）就没有文件
        // 可引用，整单放弃——宁缺毋滥。
        if let (Some(bytes), Some(rel)) = (png_bytes.as_deref(), cap.full.as_deref()) {
            maybe_rewrite_board(self_fmt, seq0, &shot, bytes, &from_app_relative(rel));
        }
        (Some(cap), nbytes)
    }
}

/// 图像内容签名的采样点数（见 [`compute_sig`]）。
///
/// 4096 个点、每点 4 字节 ≈ 16 KB 的读取量：面板线程（`push` 里重算）也负担得起，
/// 而对"两张内容不同的图"来说这已经是足够密的网格（差异区域占图面 1% 就有 40 个点命中）。
pub(crate) const SIG_SAMPLES: usize = 4096;

pub(crate) fn compute_sig(
    kind: Kind,
    text: &str,
    files: &[String],
    w: i32,
    h: i32,
    shot: Option<&Shot>,
) -> u64 {
    let mut hasher = DefaultHasher::new();
    kind.hash(&mut hasher);
    text.hash(&mut hasher);
    files.hash(&mut hasher);
    w.hash(&mut hasher);
    h.hash(&mut hasher);
    if let Some(s) = shot {
        // ★★★ 采样必须**覆盖整张图**（修）：旧实现取前 4096 **字节**
        // （= 前 1024 个像素，连 720 宽缩略图的一行半都不到）。RStudio 的 Plots
        // 面板尺寸固定（每张图同宽同高）、R 图顶部又常是白边/标题 ⇒ 两张内容
        // 完全不同的图在这段前缀上**逐字节相同**，签名相撞，`push` 判成"重复内容"
        // 只把旧条目上浮、新图整条丢弃（用户报"切第二张图就不进剪贴板"，
        // 且 `images/{hash}.png` 会被同名覆盖——他猜的"重名"正是这个机制）。
        // 改成按像素步长均匀采 [`SIG_SAMPLES`] 个点：成本恒定（约 16 KB 读取），
        // 覆盖面从"顶部一行半"变成整张图。
        let px = s.bgra.len() / 4;
        if px > 0 {
            let step = (px / SIG_SAMPLES).max(1);
            let mut i = 0;
            while i < px {
                s.bgra[i * 4..i * 4 + 4].hash(&mut hasher);
                i += step;
            }
            // 末像素单独掺一次：step 整除时上面的循环走不到最后一个像素，
            // 而"只有右下角不同"的图恰恰要靠它区分。
            let last = (px - 1) * 4;
            s.bgra[last..last + 4].hash(&mut hasher);
        }
    }
    hasher.finish()
}

/// `full` 落盘路径的独立哈希（与 [`compute_sig`] 异或掺和，见 `push` 注释）。
pub(crate) fn full_hash(full: &Option<String>) -> u64 {
    let mut hasher = DefaultHasher::new();
    full.hash(&mut hasher);
    hasher.finish()
}

/// 图片条目写回时该引用的**文件**（app 相对路径）：优先全尺寸原件（`images/`）；
/// 原件尚未普及前的老条目退到 `thumbs/`——≤720px 的图当年不做原件，那份缩略图
/// 本就是全尺寸像素；两者皆无 → `None`（调用方退纯像素写回，行为同旧版）。
///
/// 纯函数（只挑字段，不碰盘、不看存在性）：存在性校验在粘贴那一刻做（与文件条目
/// 同一道权威校验），这里保持可单测。
pub(crate) fn image_entry_file_rel(entry: &ClipEntry) -> Option<String> {
    entry
        .full
        .clone()
        .or_else(|| entry.thumb.clone())
        .filter(|s| !s.is_empty())
}

/// 纯函数：返回命中的条目索引（指向 `entries`，顺序为最新在前）。
pub(crate) fn visible(entries: &[ClipEntry], tab: TabKind, query: &str) -> Vec<usize> {
    let q = query.trim().to_lowercase();
    entries
        .iter()
        .enumerate()
        .filter(|(_, e)| {
            let tab_ok = match tab {
                TabKind::All => true,
                TabKind::Fav => e.fav,
                TabKind::Text => e.kind == Kind::Text,
                TabKind::File => e.kind == Kind::File,
                TabKind::Image => e.kind == Kind::Image,
                TabKind::Link => e.kind == Kind::Link,
            };
            if !tab_ok {
                return false;
            }
            if q.is_empty() {
                return true;
            }
            let hay = match e.kind {
                Kind::File => e.files.join("\n"),
                _ => e.text.clone(),
            };
            hay.to_lowercase().contains(&q)
        })
        .map(|(i, _)| i)
        .collect()
}

/// 条目**第二行**：内容 / 文件名（★ 一行卡片只有两行：第一行 [`meta_line`]，第二行这个）。
///
/// 旧版是三行（meta + 摘要 + "N 字符"），用户点名"第三行不要"——字符数属于 meta 那一档
/// 的信息，塞在第三行只会把行高顶起来、一屏能看的条数还变少了。
pub(crate) fn content_line(e: &ClipEntry) -> String {
    match e.kind {
        Kind::Text | Kind::Link => e.text.lines().next().unwrap_or("").trim().to_string(),
        Kind::File => match e.files.first() {
            None => String::new(),
            Some(f) => {
                let name = file_name_of(f);
                if e.files.len() > 1 {
                    format!("{name} 等 {} 项", e.files.len())
                } else {
                    name
                }
            }
        },
        // 尺寸已在第一行（meta）里给过，第二行给**文件名**（用户口径）：
        // 图片条目本来就落盘在 `temp/clipboard/thumbs/<id>.png`、条目只是"连接到那里"，
        // 把文件名亮出来，用户要去安装目录找这张图时直接照着抄；没有文件名的兜底标类型。
        Kind::Image => e
            .thumb
            .as_deref()
            .map(file_name_of)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "图片".to_string()),
    }
}

/// 取路径末段（文件名 / 文件夹名）。
///
/// ★ 按**字节**找最后一个分隔符：`\\` 与 `/` 都是 ASCII，绝不可能落在多字节字符中间，
/// 用 `chars()` 下标既慢又容易 panic（本项目铁律）。
pub(crate) fn file_name_of(p: &str) -> String {
    let b = p.as_bytes();
    let start = b
        .iter()
        .rposition(|&c| c == b'\\' || c == b'/')
        .map(|i| i + 1)
        .unwrap_or(0);
    String::from_utf8_lossy(&b[start..]).to_string()
}

/// 文件条目的外部引用是否**全部**不在原处。
///
/// 判"全部"而不是"任一"：一次拷贝一批文件时只要还有一条能落，粘贴就照常执行
/// （写回时只写存活的）；只有整体失效才把这条标成"源文件已不在"。空列表不算失效。
pub(crate) fn files_all_missing(files: &[String]) -> bool {
    !files.is_empty() && files.iter().all(|p| !std::path::Path::new(p).exists())
}

/// 源程序 opt-out 判定（纯函数）：密码管理器等复制时会额外放一个"请勿记录我"的
/// 标记格式，任一存在即请求不被收录。注册失败的 id 恒为 0，必须跳过——0 恰好是
/// `CF_*` 标准格式的取值域，拿去问 `IsClipboardFormatAvailable` 会误命中。
pub(crate) fn optout_requested(fmts: &[u32], has: &dyn Fn(u32) -> bool) -> bool {
    fmts.iter().any(|f| *f != 0 && has(*f))
}

/// 捕获重试决策（纯函数）：`(handled, wanted, 已重试次数) → (新计数, 是否再定时)`。
///
/// 只有"有我们认识的格式却没读到"（`!handled && wanted`）才重试，且最多
/// [`CAP_RETRY_MAX`] 次；成功或确实无内容一律归零——为空剪贴板空转定时器没有意义。
pub(crate) fn retry_decision(handled: bool, wanted: bool, done: u32) -> (u32, bool) {
    if handled || !wanted {
        return (0, false);
    }
    if done < CAP_RETRY_MAX {
        (done + 1, true)
    } else {
        (0, false)
    }
}

/// 单次捕获的结果分类（驱动序列号看门狗，纯逻辑不碰 Win32）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ClipCaptureOutcome {
    /// 内容已入账或按策略正常忽略，这个序列号算已结算。
    Settled,
    /// 格式在却没读到（锁竞争 / 延迟渲染），序列号保持未结算以便补抓。
    Retryable,
}

/// 序列号看门狗状态机（纯函数，可单测）：只认「已结算序列号」，补回丢失的
/// `WM_CLIPBOARDUPDATE` 通知与瞬时读失败，同时给同一失败序列号设有界重试上限，
/// 不会每秒空转。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SequenceTracker {
    settled: Option<u32>,
    retrying: Option<u32>,
    retries: u8,
    max_retries: u8,
}

impl SequenceTracker {
    pub(crate) fn new(initial: u32, max_retries: u8) -> Self {
        Self {
            settled: (initial != 0).then_some(initial),
            retrying: None,
            retries: 0,
            max_retries: max_retries.max(1),
        }
    }

    /// 看门狗该不该补抓：有非零序列号、未结算、且不在本轮重试中。
    pub(crate) fn should_process(&self, observed: u32) -> bool {
        observed != 0 && self.settled != Some(observed) && self.retrying != Some(observed)
    }

    /// 记录一次捕获结果；`before` 是读前序列号，`after` 是读后序列号。
    pub(crate) fn record(&mut self, before: u32, after: u32, outcome: ClipCaptureOutcome) {
        let observed = if before != 0 { before } else { after };
        match outcome {
            ClipCaptureOutcome::Settled => {
                if observed != 0 {
                    self.settled = Some(observed);
                }
                self.retrying = None;
                self.retries = 0;
            }
            ClipCaptureOutcome::Retryable => {
                // 读的过程中又有新复制：别把旧号钉死，留给下一拍抓新号。
                if before != 0 && after != 0 && before != after {
                    self.retrying = None;
                    self.retries = 0;
                    return;
                }
                if observed == 0 {
                    return;
                }
                let seq = observed;
                if self.retrying == Some(seq) {
                    self.retries = self.retries.saturating_add(1);
                } else {
                    self.retrying = Some(seq);
                    self.retries = 1;
                }
                if self.retries >= self.max_retries {
                    self.settled = Some(seq);
                    self.retrying = None;
                    self.retries = 0;
                }
            }
        }
    }
}

/// 隐私标记判定（纯函数）：两种 presence-only 标记任一在场，或
/// `CanIncludeInClipboardHistory` 在场且其 `DWORD` 为 0（含读不到负载时保守拒绝）
/// 即不收录。
///
/// ★ `CanUploadToCloudClipboard = 0` **不在此列**：那只禁微软云剪贴板，手机互联等
/// 本地桥接工具会写它防云回环，不该因此丢掉本地离线历史。
pub(crate) fn optout_marker_blocked(
    presence: &[u32],
    has: &dyn Fn(u32) -> bool,
    history_flag: u32,
    dword_of: &dyn Fn(u32) -> Option<u32>,
) -> bool {
    optout_requested(presence, has)
        || (history_flag != 0
            && has(history_flag)
            && dword_of(history_flag).map_or(true, |v| v == 0))
}

/// 检测 Windows 剪贴板文本错位乱码（纯函数）：`CF_HTML` 的 ASCII 头被误当 UTF-16LE
/// 解码，或单字符恰好是 `CF_LOCALE` LCID 低 16 位且落在撒马利亚区（`0x0800..=0x083F`）
/// ——这两类都是"字节读串了格式"而非用户真复制了一个字。命中即放弃本次并重试，
/// 保护西里尔等常用文字区块不受误伤。
pub(crate) fn detect_corrupted_windows_plain_text(plain: &str, locale_lcid: Option<u32>) -> bool {
    if plain.is_empty() {
        return false;
    }
    let head: String = plain.chars().take(32).collect();
    if head.starts_with("Version:") || head.starts_with("StartHTML:") {
        return true;
    }
    let mut chars = plain.chars();
    if let (Some(ch), None) = (chars.next(), chars.next()) {
        let cp = ch as u32;
        if matches!(cp, 0x0800..=0x083F) && locale_lcid.is_some_and(|l| (l & 0xFFFF) == cp) {
            return true;
        }
    }
    false
}

/// 这一条是不是"文件夹"：文件类条目里**每个**路径都是目录才画文件夹图标。
///
/// 为什么只改图标不新开分类（拍板）：一次 `CF_HDROP` 拷贝可以同时含文件和
/// 文件夹，拆成两类就得给混合拷贝造一个"既属于文件又属于文件夹"的第三条路，页签反而
/// 变啰嗦。分类保持文本/链接/图片/文件四项，靠图标把"拷的是整个文件夹"这件事说出来。
pub(crate) fn entry_is_folder(e: &ClipEntry) -> bool {
    e.kind == Kind::File
        && !e.files.is_empty()
        && e.files.iter().all(|p| std::path::Path::new(p).is_dir())
}

/// 滚动条滑块几何（纯函数）。`total` = 可见条目数，`scroll` = 当前偏移。
///
/// 内容不满一屏时返回**铺满整条**（视觉上等于"没有可滚的"），不隐藏——用户报的就是
/// "条目多时看不到滚动条"，让它始终有形状、只靠长短表达比例，比忽有忽无好认。
pub(crate) fn scroll_thumb(total: usize, rows: usize, scroll: usize) -> (i32, i32) {
    let t = scroll_track();
    let track_h = t.bottom - t.top;
    let rows = rows.max(1);
    if total <= rows {
        return (t.top, track_h);
    }
    let h = ((track_h as f64 * rows as f64 / total as f64) as i32)
        .max(16)
        .min(track_h);
    let max_scroll = (total - rows).max(1);
    let span = (track_h - h).max(1);
    let y = t.top + ((span as f64 * (scroll.min(max_scroll)) as f64 / max_scroll as f64) as i32);
    (y, h)
}

/// 最大滚动偏移（纯函数）。
pub(crate) fn max_scroll(total: usize, rows: usize) -> usize {
    total.saturating_sub(rows)
}

/// unix 秒 → "MM-DD HH:MM"（纯函数，civil_from_days 算法，避免引 chrono；按 UTC 算）。
///
/// ★ 只给测试用：面板显示走 [`fmt_time_hm_local`]（要跟系统时区/DST）。留着它是因为
/// 这条纯函数把 `civil_from_days` 的日期换算钉在单测里，而 Win32 那条链路测不了纪元。
/// unix 秒 → 本地时区 "MM-DD HH:MM"（Win32 FileTime 链路，DST 由系统处理）。
pub(crate) fn fmt_time_hm_local(ts: u64) -> String {
    unsafe {
        // unix → FILETIME（1601 起 100ns）。损坏/极端 JSONL 的时间戳不能让
        // debug 构建溢出 panic；超出 FILETIME 范围时显示占位。
        let Some(fts) = ts
            .checked_mul(10_000_000)
            .and_then(|v| v.checked_add(116_444_736_000_000_000))
        else {
            return "-- --:--".to_string();
        };
        let ft = FILETIME {
            dwLowDateTime: (fts & 0xFFFF_FFFF) as u32,
            dwHighDateTime: (fts >> 32) as u32,
        };
        let mut lft = FILETIME::default();
        let _ = FileTimeToLocalFileTime(&ft, &mut lft);
        let mut st = SYSTEMTIME::default();
        let _ = FileTimeToSystemTime(&lft, &mut st);
        format!(
            "{:02}-{:02} {:02}:{:02}",
            st.wMonth, st.wDay, st.wHour, st.wMinute
        )
    }
}

/// 字节数人性化："N B" / "N KB" / "N.N MB"。
pub(crate) fn human_bytes(n: usize) -> String {
    if n < 1024 {
        format!("{n} B")
    } else if n < 1024 * 1024 {
        format!("{} KB", n / 1024)
    } else {
        format!("{:.1} MB", n as f64 / (1024.0 * 1024.0))
    }
}

/// 条目**第一行**："MM-DD HH:MM · 20 KB"。
///
/// 图片带尺寸、文本/链接带字节数；文件没有体积可查（要 `fs::metadata` 逐条问盘），
/// 就写"文件 / 文件夹"——项数交给第二行（"报告.docx 等 3 项"）说，两行不重复。
pub(crate) fn meta_line(e: &ClipEntry) -> String {
    let size = match e.kind {
        Kind::Image => format!("{}×{}", e.w, e.h),
        Kind::File => {
            // ★ 外部引用失效时第一行直接说原因（第二行文件名转警示色见行绘制处）：
            // 这条不是错误数据，删不得——U 盘插回来它就自己好了。
            if e.missing {
                "源文件已不在".to_string()
            } else if entry_is_folder(e) {
                "文件夹".to_string()
            } else {
                "文件".to_string()
            }
        }
        _ => human_bytes(e.text.len()),
    };
    format!("{} · {}", fmt_time_hm_local(e.ts), size)
}

/// panel.json 一行式解析（旧文件/损坏 → 宽容回退）。
pub(crate) fn parse_panel_state(s: &str) -> (Option<(i32, i32)>, bool) {
    let v: serde_json::Value = match serde_json::from_str(s) {
        Ok(v) => v,
        Err(_) => return (None, false),
    };
    let pos = match (
        v.get("x").and_then(|x| x.as_i64()),
        v.get("y").and_then(|y| y.as_i64()),
    ) {
        (Some(x), Some(y)) => Some((x as i32, y as i32)),
        _ => None,
    };
    let pinned = v.get("pinned").and_then(|p| p.as_bool()).unwrap_or(false);
    (pos, pinned)
}

// ── 面板窗口记忆：线程间移交（剪贴板线程 → 帧循环）────────────────────────
//
// config.json 的唯一写者是运行时线程（`Config::save` 原子写）。剪贴板线程改了窗口
// 位置/置顶态后不能直接写它（双写者会互相踩），于是入这个槽位，由
// `Runtime` 的帧循环每帧取走并入内存 Config 再落盘。
pub(crate) fn panel_state_slot(
) -> &'static std::sync::Mutex<Vec<crate::core::config::ClipPanelGeom>> {
    static SLOT: OnceLock<std::sync::Mutex<Vec<crate::core::config::ClipPanelGeom>>> =
        OnceLock::new();
    SLOT.get_or_init(|| std::sync::Mutex::new(Vec::new()))
}

pub(crate) fn queue_panel_state(g: crate::core::config::ClipPanelGeom) {
    if let Ok(mut q) = panel_state_slot().lock() {
        q.push(g);
    }
}

/// 帧循环取走最新一条面板窗口记忆（后进优先：只认最后一次变更）。
pub fn take_pending_panel_state() -> Option<crate::core::config::ClipPanelGeom> {
    let mut q = panel_state_slot().lock().ok()?;
    q.pop()
}

/// 一次性迁移：旧的 `temp/clipboard/panel.json` → `config.json` 的 `clipboard.panel`。
///
/// 仅当总配置里还没有面板记忆时执行；迁完删旧文件。由 lib.rs 启动时调用
/// （那里 `Config` 可变、且是单实例，迁移副作用安全）。
pub fn migrate_legacy_panel_state(config: &mut crate::core::config::Config) {
    if config.clipboard.panel.is_some() {
        return;
    }
    let legacy = module_temp_dir("clipboard").join("panel.json");
    let Ok(s) = std::fs::read_to_string(&legacy) else {
        return;
    };
    let (pos, pinned) = parse_panel_state(&s);
    let Some((x, y)) = pos else {
        let _ = std::fs::remove_file(&legacy);
        return;
    };
    config.clipboard.panel = Some(crate::core::config::ClipPanelGeom { x, y, pinned });
    let _ = config.save();
    let _ = std::fs::remove_file(&legacy);
    log::info!("剪贴板: 旧 panel.json 窗口记忆已并入 config.json 并删除旧文件");
}

// ── 管理器（单后台线程独占）─────────────────────────────────────────────

/// worker 任务（面板线程 → worker）：重活全在后台线程，面板线程只投递/收结果。
pub(crate) enum CapJob {
    /// 解码一张历史缩略图（懒加载可见行，见 [`ClipboardMgr::ensure_visible_thumbs`]）。
    /// `icon_path` = 图标落盘目标（`thumbs/icons/<hash>.png`；Some 且解码有效才写，
    /// Ditto 式持久化——下次会话/重启后列表滚动只解这张小图，不再碰 720px）。
    Thumb {
        id: u64,
        path: PathBuf,
        icon_path: Option<PathBuf>,
    },
    /// 只解一张**已落盘的小图标**（≤24px，~1-2KB）。面板线程没有 COM，WIC 解码
    /// 必须在 worker。
    Icon(u64, PathBuf),
    /// 捕获当前剪贴板图片：DIB→RGBA 解码 + 缩略 + PNG 编码 + 落盘全在 worker。
    /// （用户报"打开面板悬停转圈好几秒"：旧实现这套同步跑在面板线程，
    /// 且去重在 `push` 里——同一张图每次开面板都白跑全套，消息泵停转 = 忙碌光标。）
    ///
    /// `full_dir` = 全尺寸原件目录（`images/`）；传 `None` 表示这一路不需要原件。
    Capture {
        self_fmt: u32,
        dir: PathBuf,
        full_dir: Option<PathBuf>,
    },
    /// 给**单个**图片文件补一张列表缩略图（见 [`is_image_ext`]）。
    ///
    /// ★ 注意这不复制文件本身：文件条目一向只是引用原路径（`files[]`），这里额外
    /// 生成的是一张 720px 预览小图，落 `thumbs/`——粘回去仍走原文件，原分辨率不变。
    ///
    /// `id` = 已经入账的那条 File 条目。worker 只回填它的 `thumb`/`w`/`h`，
    /// **不动时间戳与顺序**：用户此刻已经在历史里看见它了，补一张预览不该让它重新上浮。
    FileThumb {
        id: u64,
        path: PathBuf,
        dir: PathBuf,
    },
    /// 捕获当前剪贴板**文本**：大文本全文落盘 + CF_HTML 原样字节落盘，全在 worker。
    /// （原先这两次 `fs::write` 同步跑在消息泵线程——一次上 MB 的复制会把面板泵
    /// 卡住一个写盘周期。）剪贴板读取（`get_text` / `clipboard_html::read`）必须留在
    /// 泵线程（开板窗口的剪贴板访问语义），读到的裸数据**随任务一并下放**、不设
    /// 暂存队列：一条任务带齐 text + html，worker 写完回传，`push` 去重语义不变。
    TextCapture {
        kind: Kind,
        text: String,
        /// CF_HTML 原样字节（`clipboard_html::read()` 的直传，零转换）。
        html: Option<Vec<u8>>,
        /// 全文 / html 的落盘目录（`texts/`）。★ 与 `Capture` 一样按任务传目录而不是
        /// 在 worker 里记快照：`ClipboardMgr` 允许运行期改 `texts_dir`（测试与迁移都改），
        /// 闭包捕获的是 `new()` 那一刻的值，会写到错误的目录去。
        dir: PathBuf,
    },
}

/// worker 回传（对应 [`CapJob`]），`run` 消息循环抽干。
pub(crate) enum CapMsg {
    /// 缩略图解码完成；失败回传空 `Shot` 占位，避免面板对这条反复重试。
    /// 第三参 = 预缩好的列表图标（≤24px，worker 顺手算好，性能）。
    Thumb(u64, Shot, Shot),
    /// 小图标解码完成（图标落盘命中那条快路径）。
    Icon(u64, Shot),
    /// 剪贴板图片捕获完成；`None` = 剪贴板打开失败 / 自写屏蔽命中 / 已不是图片
    /// （投递与执行之间剪贴板可能已变，与旧同步路径同一语义：拿不到就放弃）。
    Captured(Option<CapturedImg>),
    /// ★ 全尺寸原件目录已越过 [`IMG_DIR_WARN_BYTES`]：带当前总字节数，面板侧展示一次。
    /// 只告知不处理——不设限、不自动清理是用户口径，删什么由用户点了算。
    StorageWarn(u64),
    /// 单文件图片的缩略图就绪。`None` = 不是图片 / 系统缺这类解码器（本机 WebP 就缺）/
    /// 文件超过 [`FILE_THUMB_MAX_BYTES`]——这几种情况都是"静默没有预览"，不该打扰用户。
    FileThumb(u64, Option<CapturedImg>),
    /// 剪贴板文本捕获完成。与图片路径不同，这里**不会**是"拿不到就放弃"：文本在
    /// 投递前已读出、随任务携带，worker 恒有数据；写盘失败也各自优雅降级（全文 →
    /// 截断内联、html → `None`），与旧同步路径同一兜底，所以无需 Option 包裹。
    TextCaptured(CapturedText),
}

/// worker 捕获完成的剪贴板文本（对应 [`CapJob::TextCapture`]）。面板线程收到后
/// 走同一个 `push`（哈希去重语义不变：已存在 → 上浮，新 → 入账+落盘元数据）。
pub(crate) struct CapturedText {
    pub(crate) kind: Kind,
    /// 入账正文：小文本=原文；超限大文本=预览 + "全文已存文件"提示。
    pub(crate) body: String,
    /// 超限大文本全文的落盘相对路径；`None` = 未超限，或写盘失败（退回截断内联）。
    pub(crate) full: Option<String>,
    /// CF_HTML 原样字节的落盘相对路径；`None` = 板上没有富文本，或写盘失败。
    pub(crate) html_rel: Option<String>,
}

/// worker 捕获完成的剪贴板图片。面板线程收到后只做入账（`push` 同一套哈希去重）。
#[derive(Clone)]
pub(crate) struct CapturedImg {
    /// 缩略图 app 相对路径（按内容哈希命名：同图反复捕获覆盖同一文件）。
    pub(crate) rel: String,
    /// 原图尺寸（哈希与条目元数据用全尺寸；缩略只是显示用）。
    pub(crate) w: i32,
    pub(crate) h: i32,
    /// 已解码缩略图：入账即插 `thumbs`，首屏不用再解码。
    pub(crate) thumb: Shot,
    /// 列表图标（≤24px，worker 顺手预缩，性能）：面板直接贴小图，
    /// 每帧不再从 720px 源读 ~1.5MB。
    pub(crate) icon: Shot,
    /// ★ 全尺寸原件路径（`images/<同一哈希>.png`，app 相对）。
    ///
    /// 为什么必须另存一份：`thumbs/` 里那份是 `thumbnail_of` 的**降采样副本**，面板显示
    /// 用它是对的，但粘贴时若也用它写回，用户拿到的就是 720px 宽的重采样图，原分辨率
    /// 永久丢失（`Capture` 只在入账这一刻经手整张像素，错过就再也拿不回来）。
    ///
    /// `None` 表示没有可用的原件副本（未传 full_dir、编码/写盘失败等）。当前实现
    /// 只要编码和写盘成功就恒存 `images/`，即使图片窄于 `THUMB_MAX_W`；失败时
    /// 自动退回旧行为（粘贴仍给缩略图），不让 IO 问题拖垮整条捕获链。
    pub(crate) full: Option<String>,
}

/// 流式读历史 JSONL：逐行解析（不把整文件读成一个大 String），返回条目 + next_id。
///
/// ★ 行序不再严格等价时间序（见 [`append_jsonl_line`]）：载入后按 `(ts, id)` 双键
/// 降序还原 newest-first。同秒复制很常见，文件追加序是旧→新，只按 ts 稳定排序会
/// 在重启后把同秒顺序颠倒；id 单调递增，足以还原先后。
/// 解不开的行静默跳过（崩溃留下的残行只会丢那一条，不会拖垮整个历史）。
pub(crate) fn read_jsonl_sorted(path: &std::path::Path) -> (Vec<ClipEntry>, u64) {
    use std::io::BufRead as _;
    let mut out: Vec<ClipEntry> = Vec::new();
    let mut next_id = 1u64;
    if let Ok(f) = std::fs::File::open(path) {
        // ★ 不能用 `lines().map_while(Result::ok)`：`lines()` 把非 UTF-8 当成 Err，
        // `map_while` 会在第一条坏行处**终止迭代**，之后追加的所有新条目都读不回来
        // （崩溃正好把一个多字节字符截断就会触发）。按字节切行、逐行判 UTF-8，
        // 坏行只丢自己。
        for raw in std::io::BufReader::new(f).split(b'\n') {
            let Ok(raw) = raw else { continue };
            let Ok(line) = std::str::from_utf8(&raw) else {
                log::warn!("剪贴板历史：跳过一条非 UTF-8 残行");
                continue;
            };
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            if let Ok(e) = serde_json::from_str::<ClipEntry>(line) {
                if e.id >= next_id {
                    next_id = e.id.saturating_add(1);
                }
                out.push(e);
            }
        }
    }
    out.sort_by_key(|e| (std::cmp::Reverse(e.ts), std::cmp::Reverse(e.id)));
    (out, next_id)
}

/// 流式写整表（临时文件 → rename 的前半段）：BufWriter 逐条 `to_writer`，
/// 内存占用 ~一行，不拼全表大 String。
pub(crate) fn write_jsonl_streaming(
    path: &std::path::Path,
    entries: &[ClipEntry],
) -> std::io::Result<()> {
    use std::io::Write as _;
    let f = std::fs::File::create(path)?;
    let mut w = std::io::BufWriter::new(f);
    for e in entries {
        serde_json::to_writer(&mut w, e)?;
        w.write_all(b"\n")?;
    }
    w.flush()
}

/// 新条目 **O(1) 追加一行**：每次捕获不再全表重写——万条历史下连续
/// 复制从"每条全表 IO"变"每条一行"。行落在文件尾部（快照块之后），载入端靠
/// [`read_jsonl_sorted`] 按 ts 还原顺序。同秒内多条的相对顺序在重启后保持文件序，
/// 与写入顺序一致，无副作用。失败返回 Err（调用方退回全量重写兑底）。
pub(crate) fn append_jsonl_line(path: &std::path::Path, e: &ClipEntry) -> std::io::Result<()> {
    use std::io::Write as _;
    let f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?;
    let mut w = std::io::BufWriter::new(f);
    serde_json::to_writer(&mut w, e)?;
    w.write_all(b"\n")?;
    w.flush()
}
