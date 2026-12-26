//! 剪贴板历史管理器（独立原生 Win32 模块）。
//!
//! 承载「剪贴板」模块的 7 个基础功能：监控复制、分类过滤、搜索、收藏、悬停预览、
//! 快捷键调出面板、点击粘贴。单后台线程持有全部状态（内存历史 + 监听窗 + 面板窗 +
//! 预览窗），模块与 UI 只经 `PostMessageW` 派发命令，绝不在 windui 每帧画布里画。
//!
//! 分层：`modules::clipboard` 只依赖 `core`（配置/快捷键/事件）与本模块（平台层在 modules 之下，
//! 合法）。本模块只依赖 `windows`、既有 `screenshot`（PNG 编解码 / CF_DIB 写回）、既有
//! `clipboard`（读文本 / 读图像）、`paths`（便携落盘）——零新依赖。
//!
//! 设计铁律（剪贴板工具实战 + 便签踩坑）：
//! - 格式优先级 files(CF_HDROP) > image(PNG / CF_DIBV5 / CF_DIB) > text(CF_UNICODETEXT)；
//! - ★ 图片写回 = CF_DIB（像素）+ CF_HDROP（原件文件引用）**双格式**：
//! 从别的软件复制的图板上往往只有像素，只认文件的目标（桌面/上传框等）粘不动；
//! 原件既已落盘 `images/<hash>.png`，写回时把文件一并放上——认位图/认文件的宿主
//! 各取所需（`to_clipboard_with_files`）；
//! - ★ 捕获即重写上板（二轮口径）：不进面板的**直接粘贴**也要成立——
//! 捕获到裸图后当场把板替换为"文件引用+像素(+PNG+原样文本/HTML)"，桌面/资源
//! 管理器 Ctrl+V 得文件、聊天框照旧得图片。安全阀见 `maybe_rewrite_board`：
//! OLE 嵌入/文件列表来源绝不动、序列号漂移绝不动、写不进就保留原样；
//! - 自写屏蔽用命名格式 `CurSeen.ClipboardSelf`（避免粘贴回环，比时间窗稳；名字
//! 正本在 `screenshot::SELF_SHIELD_FORMAT`）；
//! - 去重命中只更新时间戳并上浮，不新增；
//! - 粘贴时序：写剪贴板 → 隐藏面板 → 150ms → `SendInput` Ctrl+V（残留 Shift 先补 KEYUP）；
//! - 搜索 280ms 防抖、预览 400ms 触发（便签的 `TrackMouseEvent(TME_LEAVE)` 坑已规避）；
//! - 原生 EDIT 必须真 `SetFocus`（`WM_CTLCOLOREDIT` 的 DC 在 wParam）。

// 本模块大量调用 Win32「发了就走」的 API（SetWindowPos / SetFocus / InvalidateRect /
// PostMessageW 等），其返回的错误/BOOL 在单泵线程里无需逐处判定，统一在此抑制
// `unused_must_use`，避免噪音；关键路径（PostMessageW 派发命令）已显式 `let _ =`。
#![allow(unused_must_use, function_casts_as_integer)]

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::mpsc;

use windows::Win32::Foundation::*;

// ─── 拆分（纯移动）───
mod api;
mod mgr;
mod panel;
#[cfg(test)]
// 外部模块（image_decode 等）引用的 pub(crate) 项经父模块重导出，路径不变。
mod tests;
pub(crate) use api::*;
pub use api::{
    ensure_started, hide_panel, migrate_legacy_panel_state, panel_visible, pin_items,
    request_clear_history, set_config, take_pending_panel_state, toggle_panel, ClipCfg, PinItem,
    PinSource,
};
pub use panel::copy_text;
use windows::Win32::Graphics::Gdi::*;
// WIC：单文件图片的列表缩略图解码（[`decode_image_file`]）。系统自带解码器，
// 覆盖 jpg/png/gif/bmp —— 比 `png`+`gif` 两个 crate 更全，也不多一个第三方依赖。
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppBGRA, IWICBitmapScaler, IWICBitmapSource,
    IWICFormatConverter, IWICImagingFactory, WICBitmapDitherTypeNone,
    WICBitmapInterpolationModeFant, WICBitmapPaletteTypeCustom, WICDecodeMetadataCacheOnLoad,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::Memory::*;
use windows::Win32::UI::Controls::{EM_SETRECT, WM_MOUSELEAVE};
// ★ SYSTEMTIME 本体在 Foundation（已 glob 导入）；两个转换函数分属不同模块。
use std::path::PathBuf;
use windows::Win32::Storage::FileSystem::FileTimeToLocalFileTime;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::System::Time::FileTimeToSystemTime;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, ReleaseCapture, SendInput, SetCapture, SetFocus, TrackMouseEvent, INPUT,
    INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYBD_EVENT_FLAGS, MOUSEEVENTF_LEFTDOWN,
    MOUSEEVENTF_LEFTUP, MOUSEINPUT, TME_LEAVE, TRACKMOUSEEVENT, VIRTUAL_KEY,
};
// 注：CF_HDROP 的解析**不再**走 `DragQueryFileW`（崩溃实测：它会按数据里
// 不可信的 `pFiles` 解引用，在系统 DLL 内触发 0xC0000005）。见 `parse_dropfiles`。
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::core::paths::{from_app_relative, module_temp_dir, to_app_relative};
use crate::platform::clipboard::{
    get_image, get_text, get_text_raw, read_dword_format, sequence_number,
};
use crate::platform::screenshot::{
    alloc_dib, alloc_hdrop, encode_png, save_png, to_clipboard_with_files, Shot,
};

// ── 常量 ───────────────────────────────────────────────────────────────
const CF_HDROP_U: u32 = 15;
const CF_TEXT_U: u32 = 13;
const CF_LOCALE_U: u32 = 16;
/// `CF_DIB`（8）——捕获重写上板时放像素用（同款本地钉住，见 `screenshot.rs`）。
const CF_DIB_U: u32 = 8;
const WM_APP_CLIP_CMD: u32 = WM_APP + 1;

const CMD_TOGGLE: usize = 1;
const CMD_SETCFG: usize = 2;
const CMD_CLEAR: usize = 3;
// ★ 打开面板时"补采当前剪贴板"改用异步投递：show_panel 先让面板即时显隐，
// 再把 capture() 投回消息循环跑，避免同步解码当前图片把面板线程卡住、打开即转圈
// （「打开依然转圈」根因之一：show_panel 直接 self.capture()）。
const CMD_CAPTURE: usize = 4;
/// 收起面板（无条件）。与 [`CMD_TOGGLE`] 的区别是它**不看当前可见性** —— 面板已经收起时
/// 是空操作。功能开关被关掉时用这个：那时没人知道面板是开着还是收着，而"toggle"会把
/// 收着的面板重新打开（用户报"关掉剪贴板开关，面板自己冒出来了"）。
const CMD_HIDE: usize = 5;

const SEARCH_TIMER: usize = 1;
const HOVER_TIMER: usize = 2;
const PASTE_TIMER: usize = 3;
/// 存储告知条的自毁计时：显示 [`WARN_SHOW_MS`] 毫秒后自动收回，让位给条目计数。
const WARN_TIMER: usize = 4;
/// ★ 告知条**出世即开始倒计时**（用户口径："达到 5G 的时候给出提示就行了"）。
/// 它是"告知"不是"告警"—不设上限、不自动清理是用户的选择，所以不该常驻占着计数那条
/// 位置；8 秒足够读完一行字，之后计数照常回来。
const WARN_SHOW_MS: u32 = 8000;
/// ★ 捕获读失败重试：剪贴板是全系统互斥资源，别的监听
/// 程序抢先打开的那几十毫秒里 `OpenClipboard` 必失败；而 `WM_CLIPBOARDUPDATE` 已消费
/// 掉不会再来 ⇒ 格式明明在、这条复制却永久缺失。重试走 `SetTimer`（**绝不**在面板
/// 消息泵线程上 sleep），共 [`CAP_RETRY_MAX`] 次、每次隔 [`CAP_RETRY_MS`]。
const RETRY_TIMER: usize = 5;
const CAP_RETRY_MAX: u32 = 2;
const CAP_RETRY_MS: u32 = 60;
/// ★ 序列号看门狗：低频 1s 轮询系统剪贴板序列号，补回丢失的 `WM_CLIPBOARDUPDATE`
/// 或瞬时读失败；状态机 [`SequenceTracker`] 保证不会无界空转。
const SEQ_WATCHDOG_TIMER: usize = 10;
const SEQ_WATCHDOG_INTERVAL_MS: u32 = 1000;
/// ★ 突发复制合并：Excel / WPS 一次复制会连发多条更新，40ms 窗口内只抓一次
/// 且排空重复消息；走消息窗 `SetTimer`，消息泵线程不 sleep。
const COALESCE_TIMER: usize = 11;
const COALESCE_DELAY_MS: u32 = 40;
/// ★ 粘贴目标轮询（textus `remember_foreground_target` 同款）：面板可见期间每 500ms
/// 记一次「当前外部前台窗」到 `last_foreground`/`saved_focus`。WM_ACTIVATE(WA_INACTIVE)
/// 的失焦刷新只覆盖"面板被抢焦点"这一条路径；轮询兜底其余一切（Alt+Tab、点别的窗、
/// 目标窗自己切换焦点控件……），保证 do_paste 拿到的目标永远是"用户最近在用的窗"。
const TARGET_POLL_TIMER: usize = 6;
const TARGET_POLL_MS: u32 = 500;
/// ★ 粘贴发键二段：`do_paste` 切完前台后**不立即发键**，等目标应用消化完 WM_ACTIVATE、
/// 把内部焦点挂回输入框再发（QQ NT 等 Electron/Qt 系应用在切前台后 1ms 内收到注入键
/// 会落空 + 报错误音，日志实证；textus 同场景 sleep 50ms 后发 ⇒ 通吃）。
/// 不在消息泵上 sleep，走计时器。
const PASTE_SEND_TIMER: usize = 7;
/// 历史全量重写的防抖计时器：删除/收藏/淘汰风暴只落一次盘。
const REWRITE_TIMER: usize = 8;
/// 重写防抖窗口：首个变更后 2 秒统一落盘；窗口内后续变更不再重排到期时间。
const REWRITE_DEBOUNCE_MS: u32 = 2000;
const PASTE_SEND_DELAY_MS: u32 = 60;
/// ★ 发键前「前台稳定」判据（驱动实验定案）：写回剪贴板会触发目标应用
/// （QQ/TIM）自己的剪贴板助手气泡弹出抢前台/焦点，固定 60ms 后直接发键 = 赌运气
/// （同一批条目这一轮全到货、下一轮半数落空，实测截图显示落空时输入框 caret 消失）。
/// 发键线程轮询：前台==目标**连续稳定** [`PASTE_STABLE_HOLD_MS`] 且总等待≥
/// [`PASTE_STABLE_MIN_MS`] 才发；期间被抢就切回来（textus `ensure_external_focus`
/// 的循环化，80ms 节流防 alt-tap 刷屏）；[`PASTE_SEND_DEADLINE_MS`] 兜底，超时按
/// 现状直接发、不无限等。
const PASTE_STABLE_MIN_MS: u32 = 350;
const PASTE_STABLE_HOLD_MS: u32 = 250;
const PASTE_SEND_DEADLINE_MS: u32 = 1500;
/// 缩略图解码完一张 → 经此消息唤醒命令窗消息泵，去抽回传通道并刷新面板。
/// ★ 解码本身在**独立 worker 线程**做（见 `run`），UI 线程不参与解码——这是
/// 「首次打开剪贴板不再转圈」的根因修复（之前在 UI 线程 `WM_TIMER` 里同步解，
/// 解码期间消息泵被占、光标悬在面板上就转圈，且只首次缓存空时触发）。
const WM_APP_THUMB_WAKE: u32 = WM_APP + 2;

/// ★ 用户第 4 点（定案）："再少一点点，300 差不多" → 430 → **300**。
const PANEL_W: i32 = 300;
/// 高度按"顶栏 + 页签 + 10 行 + 四边 GAP"倒推（542 = 60 + 2 + 10×48），
/// 保证最后一行正好落在边距上、底部不留半行的空档。
const PANEL_H: i32 = LIST_TOP + GAP + 10 * ITEM_H;
/// ★ 统一间隔（用户定案）：外边距、顶栏→页签、页签→列表、行与行**全用这一个**。
/// 旧版外边距 `PAD=10`、页签上下各 6px、行间 4px 混着来，四边宽窄不一眼就能看出来。
const GAP: i32 = 2;
/// 顶栏（放大镜拖动区 + 搜索框 + 置顶/收起/关闭）：自 `GAP` 起，高 `TOP_H`。
///
/// ★★ 顶栏**内部不再留上下内边距**：按钮与搜索框都做成 `TOP_H` 整高（便签同款），
/// 于是"顶栏上下那一圈"就是外面那个 `GAP`，跟条目之间的间隔一模一样（用户第三次
/// 指出间隔不统一后才这么定）。
const TOP_Y: i32 = GAP;
const TOP_H: i32 = 28;
const TOP_B: i32 = TOP_Y + TOP_H;
const BTN_W: i32 = 28;
const DRAG_W: i32 = 28;
/// 顶栏内搜索框高度（与 `TOP_H` 同高，上下零内边距）。
const SEARCH_BOX_H: i32 = 28;
/// ★★ 搜索框**固定宽度**（用户第 2 点定案的排版）。
///
/// 旧版是"搜索框吃满剩下的空间、计数只留固定 54px 贴在最右"——于是计数被顶到贴着
/// 置顶按钮的边框（用户第 2 点报的"'条'字快碰到按钮边框"），而且数字一大就挤出边界。
/// 反过来做：搜索框**先**拿一个固定宽度（顶栏里输入的是关键词，88px ≈ 11 个英文字符
/// / 5 个汉字，够用），**剩下的整条全归计数**。
const EDIT_W: i32 = 88;
/// 搜索框（原生 EDIT）文本左右内边距。
const EDIT_PAD_X: i32 = 6;
/// ★ 搜索框文本垂直居中的**视觉补偿**（用户第 3 点）。
///
/// 见 [`edit_format_rect`]：字体 `ascent > descent`，按"ascent+descent 框"算出来的
/// 居中会让字形重心偏上，所以整行再往下摁 1px（textus 那边是同一条经验，只不过它
/// 是 windui 自绘、用 padding 补偿；这里是原生 EDIT，走 `EM_SETRECT`）。
const EDIT_VCENTER_NUDGE: i32 = 1;
/// 收起态 = 只剩顶栏。
const COLLAPSED_H: i32 = TOP_B + GAP;

/// 面板当前高度（收起只剩顶栏）。双缓冲的位图尺寸、背景矩形、边框**三处共用**——
/// 收起态按 `PANEL_H` 去贴会多画一截（无害但白付），按这个来才对得上。
const fn panel_h(collapsed: bool) -> i32 {
    if collapsed {
        COLLAPSED_H
    } else {
        PANEL_H
    }
}
/// 分类页签条：紧贴顶栏下方，间隔同样是 `GAP`。
const TAB_Y: i32 = TOP_B + GAP;
const TAB_H: i32 = 26;
const LIST_TOP: i32 = TAB_Y + TAB_H + GAP;
/// 自绘垂直滚动条宽度（见 [`scroll_thumb`]）。
const SCROLL_W: i32 = 6;
/// 行距 = 可见卡片 `ROW_H` + 行间 `GAP`。
const ITEM_H: i32 = 48;
const ROW_H: i32 = ITEM_H - GAP;
/// 行内类型图标边长（矢量手绘，见 [`draw_kind_icon`]）。
const ICON_W: i32 = 24;
/// 行右侧三个动作按钮（复制置顶 / 删除 / 收藏）的边长。
const ACT_W: i32 = 22;

/// 列表可视行数（纯函数：几何只由上面这组常量决定，绘制/命中/滚动三处共用）。
const fn visible_rows() -> i32 {
    (PANEL_H - LIST_TOP - GAP) / ITEM_H
}

/// 列表右边界（让出滚动条那一条）。
const fn list_right() -> i32 {
    PANEL_W - GAP - SCROLL_W - GAP
}

/// 搜索框左边界（顶栏里放大镜拖动区之后）。
const fn edit_left() -> i32 {
    GAP + DRAG_W + GAP
}

/// 搜索框右边界（固定宽度，不再随面板宽度漂）。
const fn edit_right() -> i32 {
    edit_left() + EDIT_W
}

/// 顶栏右侧那条"计数区"的矩形（纯函数，可单测）。
///
/// ★★ 用户第 2 点定案的排版：搜索框固定 `EDIT_W`，**剩下的整条**（到三颗按钮为止）
/// 全归计数，文本在这条里**水平居中**——于是计数不再贴着按钮边框，数字变长也只是
/// 从中心往两头长，永远不会去挤按钮。
const fn count_rect() -> RECT {
    RECT {
        left: edit_right(),
        top: TOP_Y,
        right: PANEL_W - GAP - BTN_W * 3,
        bottom: TOP_B,
    }
}

/// 计数能保证**不截断**地显示的量级上限（百万级）。
///
/// 「不限」档理论上是 `usize::MAX`（20 位数字），不可能也没必要显示；百万级往上统一
/// 收成 `"99万+"`，计数区的宽度就有了一个硬上界（见单测 [`count_fits_its_slot`]）。
const COUNT_SAFE_MAX: usize = 999_999;

struct ClipboardMgr {
    cfg: ClipCfg,
    entries: Vec<ClipEntry>,
    thumbs: HashMap<u64, Shot>,
    /// 列表行**图标位图**（≤[`ICON_W`]，见 [`downscale_to_icon`]，性能优化）：
    /// 缩略图 ≤720px，每帧 StretchDIBits 缩到 24px 等于每行每帧读 ~1.5MB 源像素——
    /// 拖滚动条时的 CPU 大头就是它（用户实测 15%）。图标在解码入场时
    /// 一次性预缩（~2.3KB/条，全会话 600 条也才 ~1.4MB），绘制只贴小图；
    /// 预览大图仍用 `thumbs`（≤720px 那份）。
    thumb_icons: HashMap<u64, Shot>,
    /// `thumb_icons` 的插入序（上限 [`THUMB_ICON_CAP`]，挤出后随时从盘上小图重解）。
    icons_order: VecDeque<u64>,
    /// `thumbs` 的插入序（用户口径：拖滚动条一拉到底会把每一屏可见行
    /// 都解码进 `thumbs`，面板开着期间只进不出 —— 600 条 × ~1.1MB ≈ 数百 MB。
    /// 配合 [`Self::thumb_cache_put`] 的 LRU 上限：超出 [`THUMB_CACHE_CAP`] 挤最旧的；
    /// 关板仍整体清空（`hide_panel`）。同 id 重复插入先从序里摘掉再入队尾。
    thumbs_order: VecDeque<u64>,
    /// 任务通道（面板线程 → worker）：只投递**可见行**的缩略图与"捕获当前剪贴板"，
    /// 任何解码/编码都不进面板线程（见 [`Self::ensure_visible_thumbs`]）。
    job_tx: mpsc::Sender<CapJob>,
    /// 回传通道（worker → 面板线程），在 `run` 消息循环里抽干并插 `thumbs` / 入账。
    thumb_rx: mpsc::Receiver<CapMsg>,
    /// 已投递但尚未回传的缩略图 id（去重回压，避免同一条重复解码）。
    in_flight: HashSet<u64>,
    /// 上一次 `refresh_panel` 算好的可见索引缓存 `(页签, 查询串, 索引表)`。
    ///
    /// ★ #2（用户问 5000/10000 条会不会膨胀）：`visible()` 的成本随历史线性涨
    /// （搜索态还要对每条 `to_lowercase()`），而面板一次刷新里 draw/ensure/recheck/
    /// 滚动条/命中测试会各算一遍 = 4×。现在只在刷新漏斗算一次，其余读这张表。
    /// 键含页签与查询串：切页/改搜索自动失效；entries 成员变化必然走 refresh_panel。
    vis_cache: Option<(TabKind, String, Vec<usize>)>,
    /// 历史文件有待重写：删除/收藏/淘汰/重排不直接全表重写，先记脏
    /// 标记 + 到期时间，由 [`REWRITE_TIMER`] / 关板 / 窗销毁统一落盘（防抖合流）。
    rewrite_pending: bool,
    rewrite_due: Option<std::time::Instant>,
    next_id: u64,
    dir: std::path::PathBuf,
    jsonl: std::path::PathBuf,
    thumbs_dir: std::path::PathBuf,
    /// 超限大文本的全文落盘目录（`texts/<内容哈希>.txt`，条目里只留预览）。
    texts_dir: std::path::PathBuf,
    /// 全尺寸图片原件目录（`images/<内容哈希>.png`，显示用 `thumbs/`、粘贴用这里）。
    images_dir: std::path::PathBuf,
    /// ★ 顶栏告知条当前内容（借用计数槽位亮相 [`WARN_SHOW_MS`] 毫秒；`None` = 没事，
    /// 点掉即清，不再复读）。
    top_notice: Option<TopNotice>,
    /// ★ 本次剪贴板变更已经因"格式在却读不到"重试过几次（见 [`RETRY_TIMER`]）。
    /// 任何一次成功捕获或"本来就没内容"都会归零。
    clip_retry: u32,
    self_fmt: u32,
    /// ★ 源程序 opt-out 标记格式（"ExcludeClipboardContentFromMonitorProcessing" /
    /// "Clipboard Viewer Ignore"）：任一在剪贴板上即跳过收录（见构造处的注册注释）。
    optout_fmts: [u32; 2],
    /// Windows 10+ `CanIncludeInClipboardHistory`：在场且 DWORD=0 时同样跳过收录。
    optout_history_flag: u32,
    /// 序列号看门狗状态机（见 [`SEQ_WATCHDOG_TIMER`]）。
    seq_tracker: SequenceTracker,

    panel: HWND,
    preview: HWND,
    edit: HWND,
    last_foreground: HWND,
    /// 面板弹出前目标线程的键盘焦点控件（焦点保存与归还思路）：
    /// 粘贴时用它把光标还回目标输入框——这是"点击条目后光标失焦"的修复。
    saved_focus: HWND,

    query: String,
    tab: TabKind,
    selected: usize,
    scroll: usize,
    hover: Option<usize>,
    /// 顶栏按钮的悬停序号（自右往左 `0`=关闭 `1`=收起 `2`=置顶）；`None` = 没压在按钮上。
    ///
    /// ★ 用户第 2 点：旧版顶栏图标悬停**没有任何背景变化**。便签的做法是"悬停时铺一层
    /// 底纹"，这里照抄——但 `WM_MOUSEMOVE` 不会让窗口变脏，改了必须自己重绘（同
    /// [`Self::hover`]）。
    hover_btn: Option<i32>,
    /// 行内动作按钮的悬停（`(行全局下标 gi, 按钮号 0=↑复制置顶 1=🗑 2=★)`）。
    ///
    /// ★ 用户要求：行右侧三颗动作按钮悬停也要有底纹（与顶栏按钮同款待遇）。
    /// 带上 gi 是为了鼠标换行时旧按钮底纹能正确消掉（只比按钮号不够）。
    hover_act: Option<(usize, u8)>,
    /// 置顶：blur 不再自动隐藏。
    pinned: bool,
    /// 收起：只剩顶栏。
    collapsed: bool,
    /// 上次面板位置（panel.json 记忆）。
    pos_saved: Option<(i32, i32)>,

    font: HFONT,
    /// 小一号字（meta 行 / 页签）：卡片两行里 meta 是"说明"，不该跟内容抢字号。
    font_sm: HFONT,
    /// Segoe UI Symbol 单色字形（📌 ✕ 🔍 🗑 ★），颜色跟 SetTextColor（便签定案）。
    sym_font: HFONT,
    bg_brush: HBRUSH,
    sel_brush: HBRUSH,
    hover_brush: HBRUSH,
    /// 卡片行底（未选中未悬停那档）。
    row_brush: HBRUSH,
    /// 搜索框（原生 EDIT）底。
    edit_bg_brush: HBRUSH,
    /// 页签条底（未激活）。
    tab_brush: HBRUSH,
    track_brush: HBRUSH,
    thumb_brush: HBRUSH,
    /// 顶栏按钮悬停底纹（[`mix`] 出来的那一档，见 `BTN_HOVER_MIX`）。
    btn_hover_brush: HBRUSH,
    /// 滚动条滑块"正在拖"的深一档。
    thumb_drag_brush: HBRUSH,
    /// 1px 外框（[`C_BORDER`]）。
    border_brush: HBRUSH,
    /// 拖动滚动条时的抓取偏移（`None` = 没在拖）。
    scroll_drag: Option<i32>,

    preview_entry: Option<ClipEntry>,
    preview_shot: Option<Shot>,
}
