//! 历史面板窗：布局与绘制、命中路由、粘贴注入（`SendInput`）与面板几何回报。

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use windows::core::PCWSTR;
use windows::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
};

// 兄弟子模块同属本模块命名空间，glob 互引（未用不告警）。
use super::api::*;
use super::*;

// ── 行内类型图标（矢量手绘）───────────────────────────────────────────

/// ★ 用户定案：整体翻成**浅灰底 + 暗色文字**（原深灰底 30/42/64/86 + 亮字
/// 被明确否掉）。档次一路**往下压**：底 240 → 行 250（比底还浅一档，卡片才浮得出来）
/// → 悬停 226 → 选中 200；文字 34 / 次要说明 104 全在暗端。
pub(crate) const C_BG: (u8, u8, u8) = (240, 240, 243);
pub(crate) const C_ROW: (u8, u8, u8) = (250, 250, 252);
pub(crate) const C_HOVER: (u8, u8, u8) = (226, 233, 245);
pub(crate) const C_SEL: (u8, u8, u8) = (200, 214, 238);
/// 正文 / 次要说明（都在暗端）。
pub(crate) const C_TEXT: (u8, u8, u8) = (34, 36, 42);
pub(crate) const C_TEXT_DIM: (u8, u8, u8) = (104, 110, 122);
/// 存储告知条的字色：比计数（[`C_TEXT_DIM`]）更醒目的暖橙，但**不用告警红**——它说的是
/// "你攒了这么多"，不是"出错了"；红色会把一次中性告知读成故障。
pub(crate) const C_WARN_TEXT: (u8, u8, u8) = (176, 106, 24);
/// 顶栏图标：**暗色**（用户第 5 点）。未置顶再淡一档，置顶走强调蓝。
pub(crate) const C_ICON: (u8, u8, u8) = (86, 92, 104);
pub(crate) const C_ICON_OFF: (u8, u8, u8) = (152, 158, 170);
pub(crate) const C_ICON_ON: (u8, u8, u8) = (22, 106, 196);
/// 页签：未激活底 / 未激活字 / 激活字（激活底复用 `C_SEL`）。
pub(crate) const C_TAB: (u8, u8, u8) = (232, 234, 239);
pub(crate) const C_TAB_TEXT: (u8, u8, u8) = (96, 102, 114);
pub(crate) const C_TAB_ON_TEXT: (u8, u8, u8) = (28, 30, 36);
/// 顶栏按钮悬停底纹朝文字色压多少（0..1）。
///
/// 浅色主题下必须**往下压**才看得见（便签在深色主题下是往上提 18%，同一个 `mix` 反过来
/// 用）。所以底纹色由 [`mix`] **现算**而不写死色号——以后翻主题或微调深浅只改这个数。
pub(crate) const BTN_HOVER_MIX: f32 = 0.14;
/// 滚动条：轨道 / 滑块 / 拖动中。
pub(crate) const C_TRACK: (u8, u8, u8) = (228, 231, 236);
pub(crate) const C_THUMB: (u8, u8, u8) = (170, 178, 192);
pub(crate) const C_THUMB_DRAG: (u8, u8, u8) = (130, 142, 162);
/// 搜索框（原生 EDIT）：白底 + 暗字，跟浅灰卡片拉开层次。
pub(crate) const C_EDIT_BG: (u8, u8, u8) = (255, 255, 255);
pub(crate) const C_EDIT_TEXT: (u8, u8, u8) = (30, 32, 38);
/// 分隔线 / 预览窗边框。
pub(crate) const C_LINE: (u8, u8, u8) = (206, 210, 218);
/// ★ 1px 外框（用户第 5 点）。比内部 `C_LINE` 深一档：外框交代"面板到这儿为止"，
/// 内线只负责分组，两者不该一样重。
pub(crate) const C_BORDER: (u8, u8, u8) = (110, 116, 128);
/// 行右侧三颗动作按钮：🗑 删除 / ★ 收藏（未收藏时压到几乎看不见，别跟正文抢）/ ↑ 复制置顶。
pub(crate) const C_ACT: (u8, u8, u8) = (92, 98, 110);
pub(crate) const C_STAR: (u8, u8, u8) = (232, 168, 24);
pub(crate) const C_STAR_OFF: (u8, u8, u8) = (162, 166, 176);

/// 线性插值（`t` = 朝 `b` 走多少，0..1）。悬停底纹照便签的做法：取底色与前景色之间
/// 的一档——主题翻转时不必重新挑色，改 `t` 就行。
pub(crate) fn mix(a: (u8, u8, u8), b: (u8, u8, u8), t: f32) -> (u8, u8, u8) {
    let f = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    (f(a.0, b.0), f(a.1, b.1), f(a.2, b.2))
}

/// 这一行的底色（图标折角要按它抹除）。
pub(crate) fn row_bg(is_sel: bool, is_hov: bool) -> COLORREF {
    let c = if is_sel {
        C_SEL
    } else if is_hov {
        C_HOVER
    } else {
        C_ROW
    };
    RGB(c.0, c.1, c.2)
}

/// 各类型的图标色（浅灰底上要压得住，所以比旧版整体调深）。
pub(crate) fn kind_color(kind: Kind, folder: bool) -> COLORREF {
    if folder {
        return RGB(198, 146, 34);
    }
    match kind {
        Kind::Text => RGB(108, 118, 134),
        Kind::Link => RGB(24, 112, 196),
        Kind::Image => RGB(36, 132, 84),
        Kind::File => RGB(176, 132, 44),
    }
}

pub(crate) unsafe fn fill_rect(dc: HDC, brush: HBRUSH, l: i32, t: i32, r: i32, b: i32) {
    let rc = RECT {
        left: l,
        top: t,
        right: r,
        bottom: b,
    };
    FillRect(dc, &rc, brush);
}

/// 1px 描边矩形（GDI `FrameRect`：比四条 `FillRect` 省事，四角也不重叠加深）。
pub(crate) unsafe fn frame_rect(dc: HDC, brush: HBRUSH, l: i32, t: i32, r: i32, b: i32) {
    let rc = RECT {
        left: l,
        top: t,
        right: r,
        bottom: b,
    };
    FrameRect(dc, &rc, brush);
}

/// 条目类型图标：在 `ICON_W` 见方的格子（左上角 `x,y`）里**手绘**，不碰任何符号字体。
///
/// ★ 为什么手绘而不是"找个现成图标"：① 旧版是 T/F/I/L 字母块，用户直接说"图标不太对"；
/// ② 换 Segoe UI Symbol 又有回退风险——顶栏字形刚因为把结尾 NUL 一起递给 `DrawTextW`
/// 而多画出豆腐块（见 [`text16`]）；③ 矢量顺带把**颜色**也用上，四类一眼分开。
///
/// 几何纪律（与便签 `draw_icon` 同）：横平竖直的笔画一律 `FillRect` + 显式矩形（GDI 宽笔
/// 端点会向右/下多铺一像素，笔画两端不对称）；斜线只允许 45°，像素阶梯最干净。
pub(crate) unsafe fn draw_kind_icon(
    dc: HDC,
    x: i32,
    y: i32,
    kind: Kind,
    folder: bool,
    icon: COLORREF,
    rowbg: COLORREF,
) {
    let brush = CreateSolidBrush(icon);
    let pen = CreatePen(PS_SOLID, 1, icon);
    let old_pen = SelectObject(dc, HGDIOBJ(pen.0));
    let old_brush = SelectObject(dc, HGDIOBJ(brush.0));
    match kind {
        // 文本：一页纸 + 三行字
        Kind::Text => {
            frame_rect(dc, brush, x + 5, y + 2, x + 19, y + 22);
            fill_rect(dc, brush, x + 8, y + 7, x + 16, y + 9);
            fill_rect(dc, brush, x + 8, y + 11, x + 16, y + 13);
            fill_rect(dc, brush, x + 8, y + 15, x + 16, y + 17);
        }
        // 链接：地球仪（外圈 + 赤道 + 本初子午线）。
        //
        // ★ 旧版是"两个环 + 中间一横"的链环，24px 下两个小环挤成一团，用户直接说"太丑
        // 陋"。改成地球仪：三个椭圆**互为相切**——外圈 18px，赤道 rx=9/ry=2（在左右
        // 极点与外圈重合），子午线 rx=5/ry=9（在上下极点与外圈重合）。三个都画满格，
        // 不用裁剪区也不用算弦长，笔画端点天然落在圆上。
        Kind::Link => {
            let null_brush = HBRUSH(GetStockObject(NULL_BRUSH).0);
            let prev = SelectObject(dc, HGDIOBJ(null_brush.0));
            let _ = Ellipse(dc, x + 3, y + 3, x + 21, y + 21);
            let _ = Ellipse(dc, x + 3, y + 10, x + 21, y + 14);
            let _ = Ellipse(dc, x + 7, y + 3, x + 17, y + 21);
            SelectObject(dc, prev);
        }
        // 图片：画框 + 太阳 + 山（两条 45° 边）
        Kind::Image => {
            frame_rect(dc, brush, x + 3, y + 4, x + 21, y + 20);
            let _ = Ellipse(dc, x + 6, y + 7, x + 10, y + 11);
            let _ = MoveToEx(dc, x + 4, y + 18, None);
            let _ = LineTo(dc, x + 11, y + 11);
            let _ = LineTo(dc, x + 18, y + 18);
        }
        // 文件：一页纸带折角；整条都是目录时改画文件夹
        Kind::File => {
            if folder {
                fill_rect(dc, brush, x + 3, y + 6, x + 11, y + 10);
                frame_rect(dc, brush, x + 3, y + 10, x + 21, y + 21);
            } else {
                frame_rect(dc, brush, x + 5, y + 3, x + 19, y + 21);
                // 折角：先按行底色抹掉右上角那一小块，再补一条 45° 折线。
                let bg = CreateSolidBrush(rowbg);
                fill_rect(dc, bg, x + 14, y + 3, x + 19, y + 8);
                let _ = DeleteObject(HGDIOBJ(bg.0));
                let _ = MoveToEx(dc, x + 14, y + 3, None);
                let _ = LineTo(dc, x + 18, y + 7);
            }
        }
    }
    SelectObject(dc, old_pen);
    SelectObject(dc, old_brush);
    let _ = DeleteObject(HGDIOBJ(pen.0));
    let _ = DeleteObject(HGDIOBJ(brush.0));
}

// ── 自由函数：剪贴板写回 ───────────────────────────────────────────────

/// ★ 模块外的纯文本复制入口（截屏取色 ）。
///
/// 走同一条 [`write_text`]：`CF_TEXT` + 自写屏蔽（我们写回触发的剪贴板更新
/// 不会被自己的历史收录——一段色值进历史只是噪声）。
pub fn copy_text(s: &str) {
    unsafe { write_text(s) };
}

pub(crate) unsafe fn write_text(s: &str) -> bool {
    let Some(hg) = alloc_utf16_block(s) else {
        return false;
    };
    // ★ 走进程级门禁：`EmptyClipboard()` 会把 `clip-thumb` 正在读的
    // 那块内存抽走 —— 它是 use-after-free，不是"读失败"。
    let ok = crate::platform::clipboard::with_clipboard(|| unsafe {
        if EmptyClipboard().is_err() {
            return None;
        }
        if SetClipboardData(CF_TEXT_U, Some(HANDLE(hg.0))).is_err() {
            return Some(false);
        }
        crate::platform::screenshot::set_self_shield_opened();
        Some(true)
    });
    match ok {
        Some(true) => true,
        Some(false) => {
            let _ = GlobalFree(Some(hg));
            false
        }
        None => {
            let _ = GlobalFree(Some(hg));
            false
        }
    }
}

pub(crate) unsafe fn write_files(files: &[String]) -> bool {
    // DROPFILES 构造统一走 `screenshot::alloc_hdrop`（pFiles=20, fWide=TRUE）——与
    // 图片条目"粘贴为文件"（`to_clipboard_with_files`）共用同一份字节布局，两边
    // 不再各写一份、也不会漂移。
    let hg = match crate::platform::screenshot::alloc_hdrop(files) {
        Ok(h) => h,
        Err(_) => return false,
    };
    // ★ 走进程级门禁：`EmptyClipboard()` 会把 `clip-thumb` 正在读的
    // 那块内存抽走 —— 它是 use-after-free，不是"读失败"。
    let ok = crate::platform::clipboard::with_clipboard(|| unsafe {
        if EmptyClipboard().is_err() {
            return None;
        }
        if SetClipboardData(CF_HDROP_U, Some(HANDLE(hg.0))).is_err() {
            return Some(false);
        }
        // 明示"复制"语义（防目标把粘贴解释成移动、把文件搬走）+ 自写屏蔽。
        crate::platform::screenshot::set_preferred_drop_effect_copy();
        crate::platform::screenshot::set_self_shield_opened();
        Some(true)
    });
    match ok {
        Some(true) => true,
        _ => {
            let _ = GlobalFree(Some(hg));
            false
        }
    }
}

/// 注册名 → 剪贴板格式号。与 `clipboard.rs::register_format` 同义（那边私有，这里
/// 自持一份——注册在系统级幂等，同名必同号，两份不会分叉）。
pub(crate) fn reg_fmt(name: &str) -> u32 {
    let w: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe { RegisterClipboardFormatW(PCWSTR(w.as_ptr())) }
}

/// 板上是否"裸图"：除了图像格式与富格式（文本 / CF_HTML——重写时会**原样搬走**，
/// 不算损失），没有任何我们搬不走的语义。
///
/// 拒绝名单（重写会毁掉它们，一律不动板）：
/// - `CF_HDROP`：文件板（文件语义不是我们能"搬走重放"的）；
/// - OLE 嵌入族（Embed Source / Link Source / Object Descriptor / Ole Private Data /
/// Embedded Object / Link Source Descriptor）：Excel、Word、PowerPoint 复制时放的
/// "可粘回原程序的对象"，重写即毁；
/// - `FileName(W)`：与文件语义绑定的引用格式；
/// - 自写屏蔽命中（self_fmt 在板上）= 这是我们自己刚写回的板，绝不再动（防回环）。
pub(crate) unsafe fn clipboard_is_bare_image(self_fmt: u32) -> bool {
    if self_fmt != 0 && IsClipboardFormatAvailable(self_fmt).is_ok() {
        return false;
    }
    if IsClipboardFormatAvailable(CF_HDROP_U).is_ok() {
        return false;
    }
    const VETO: [&str; 8] = [
        "Embed Source",
        "Link Source",
        "Object Descriptor",
        "Ole Private Data",
        "Embedded Object",
        "Link Source Descriptor",
        "FileName",
        "FileNameW",
    ];
    !VETO.iter().any(|n| {
        let f = reg_fmt(n);
        f != 0 && IsClipboardFormatAvailable(f).is_ok()
    })
}

/// 分配一块装好 UTF-16（含终止符）的全局内存。
pub(crate) unsafe fn alloc_utf16_block(s: &str) -> Option<HGLOBAL> {
    let utf16: Vec<u16> = s.encode_utf16().chain(std::iter::once(0)).collect();
    let hg = GlobalAlloc(GHND, (utf16.len() * 2) as usize).ok()?;
    let p = GlobalLock(hg);
    if p.is_null() {
        let _ = GlobalFree(Some(hg));
        return None;
    }
    // SAFETY: `p` 是 `GlobalLock` 刚成功的可写指针，块大小恰为源字节数；源是本地
    // `Vec`、目的是全局堆块，不重叠；写完立刻 `GlobalUnlock`。
    std::ptr::copy_nonoverlapping(utf16.as_ptr(), p.cast::<u16>(), utf16.len());
    GlobalUnlock(hg);
    Some(hg)
}

/// 分配一块按字节原样拷入的全局内存（PNG / CF_HTML 等二进制格式共用）。
pub(crate) unsafe fn alloc_byte_block(bytes: &[u8]) -> Option<HGLOBAL> {
    if bytes.is_empty() {
        return None;
    }
    let hg = GlobalAlloc(GHND, bytes.len()).ok()?;
    let p = GlobalLock(hg);
    if p.is_null() {
        let _ = GlobalFree(Some(hg));
        return None;
    }
    // SAFETY: 同 `alloc_utf16_block`——块大小恰为源长度，源为本地切片。
    std::ptr::copy_nonoverlapping(bytes.as_ptr(), p.cast::<u8>(), bytes.len());
    GlobalUnlock(hg);
    Some(hg)
}

/// 捕获成功后的**上板重写**（二轮口径）：把板上那张裸图替换为
/// **文件引用（CF_HDROP）+ 像素（CF_DIB）+ PNG**，板上原有的文本 / CF_HTML 原样
/// 搬走。目的：不进面板、直接 Ctrl+V 的粘贴也成立——桌面 / 资源管理器贴出文件，
/// 聊天框等认位图的宿主照旧拿像素。
///
/// 三道安全阀（缺一不动板）：
/// ① [`clipboard_is_bare_image`]：OLE 嵌入 / 文件列表来源绝不碰；
/// ② 序列号两验（这里一次 + 开板后一次）：读图或搬运期间用户复制了新内容就放弃，
/// 绝不拿旧图盖新板；
/// ③ 写不进（板被占）就放弃，板上保留来源原样——重写是增强，不是必需。
///
/// 返回 true = 板已被替换。失败/放弃全部静默（这是后台增强路径，不值得打扰用户）。
pub(crate) unsafe fn maybe_rewrite_board(
    self_fmt: u32,
    seq0: u32,
    shot: &Shot,
    png: &[u8],
    file: &std::path::Path,
) -> bool {
    if !clipboard_is_bare_image(self_fmt) {
        return false;
    }
    if GetClipboardSequenceNumber() != seq0 {
        return false;
    }
    // 能无损搬走的富格式先取走（各自内部开板读；此刻板仍是 seq0 那份内容）。
    let text = get_text_raw();
    let html = crate::platform::clipboard_html::read().filter(|b| {
        crate::platform::clipboard_html::plausible(b)
            && b.len() <= crate::platform::clipboard_html::MAX_HTML_BYTES
    });

    // 五块内存备齐：HDROP / DIB 必需（备不齐整单放弃），PNG / 文本 / HTML 有则带上。
    let Ok(hdrop) = alloc_hdrop(&[file.to_string_lossy().into_owned()]) else {
        return false;
    };
    let Ok(dib) = alloc_dib(shot.w, shot.h, &shot.bgra, false) else {
        let _ = GlobalFree(Some(hdrop));
        return false;
    };
    let png_blk = alloc_byte_block(png);
    let text_blk = text.as_ref().and_then(|s| alloc_utf16_block(s));
    let html_blk = html.as_ref().and_then(|b| alloc_byte_block(b));

    // 一次开板完成全部写入（读端 `get_text_raw` / `clipboard_html::read` 自己开关板，
    // 与进程级门禁互斥——所以搬运必须发生在这次开板**之外**）。
    let r = crate::platform::clipboard::with_clipboard(|| unsafe {
        // 开板后最后再验一次序列号：搬运期间板变了就整单放弃（内存全数自收）。
        if GetClipboardSequenceNumber() != seq0 {
            return None;
        }
        let _ = EmptyClipboard();
        let mut ok = false;
        let png_fmt = crate::platform::clipboard::png_format();
        if SetClipboardData(CF_HDROP_U, Some(HANDLE(hdrop.0))).is_ok() {
            ok = true;
        } else {
            let _ = GlobalFree(Some(hdrop));
        }
        if let Some(h) = png_blk {
            if png_fmt == 0 || SetClipboardData(png_fmt, Some(HANDLE(h.0))).is_err() {
                let _ = GlobalFree(Some(h));
            }
        }
        if SetClipboardData(CF_DIB_U, Some(HANDLE(dib.0))).is_err() {
            let _ = GlobalFree(Some(dib));
        }
        if let Some(h) = text_blk {
            if SetClipboardData(CF_TEXT_U, Some(HANDLE(h.0))).is_err() {
                let _ = GlobalFree(Some(h));
            }
        }
        if let Some(h) = html_blk {
            let fmt = crate::platform::clipboard_html::html_format();
            if fmt == 0 || SetClipboardData(fmt, Some(HANDLE(h.0))).is_err() {
                let _ = GlobalFree(Some(h));
            }
        }
        // 明示"复制"语义（防目标把粘贴解释成移动、把备份原件搬走）+ 自写屏蔽
        // （监听端见之即跳过，不会把我们刚重写的板又录一遍）。
        if ok {
            crate::platform::screenshot::set_preferred_drop_effect_copy();
        }
        crate::platform::screenshot::set_self_shield_opened();
        Some(ok)
    });
    match r {
        Some(true) => {
            log::info!(
                "剪贴板: 已把图片以 文件+像素 双格式重写上板（桌面/资源管理器直接粘贴可得文件）：{}",
                file.display()
            );
            true
        }
        Some(false) => false,
        // 开板失败 / 序列号变了：闭包没跑或提前退出，没交出去的块自己回收。
        None => unsafe {
            let _ = GlobalFree(Some(hdrop));
            let _ = GlobalFree(Some(dib));
            if let Some(h) = png_blk {
                let _ = GlobalFree(Some(h));
            }
            if let Some(h) = text_blk {
                let _ = GlobalFree(Some(h));
            }
            if let Some(h) = html_blk {
                let _ = GlobalFree(Some(h));
            }
            false
        },
    }
}

pub(crate) unsafe fn read_files_opened() -> Option<Vec<String>> {
    // ★ 走进程级门禁：读 CF_HDROP 期间不许有写者 `EmptyClipboard()`。
    crate::platform::clipboard::with_clipboard(|| unsafe {
        if IsClipboardFormatAvailable(CF_HDROP_U).is_err() {
            return None;
        }
        let h = GetClipboardData(CF_HDROP_U).ok()?;
        let hg = HGLOBAL(h.0);
        // ★ 先看分配大小：拿到 0 说明句柄已经不可信，比头还小说明装不下 DROPFILES。
        let total = GlobalSize(hg) as usize;
        if total < DROPFILES_HEADER + 2 {
            return None;
        }
        let ptr = GlobalLock(hg);
        if ptr.is_null() {
            return None;
        }
        let _unlock = MemoryUnlocker(hg);
        parse_dropfiles(std::slice::from_raw_parts(ptr as *const u8, total))
    })
}

/// DROPFILES 头大小：`pFiles(4) + pt(8) + fNC(4) + fWide(4)`。
pub(crate) const DROPFILES_HEADER: usize = 20;
/// 一次 CF_HDROP 最多认这么多条：畸形数据可能让列表"永远不到头"。
pub(crate) const MAX_DROP_FILES: usize = 512;

/// 在**已锁定的剪贴板缓冲**里解析 DROPFILES 的文件列表；`None` = 结构不可信，跳过。
///
/// ★ 为什么不再用 `DragQueryFileW`（崩溃实测）：剪贴板里的 CF_HDROP 是
/// **别的进程**放的，头里的 `pFiles`（字符串区起点）完全可能是乱写的；shell32 的
/// `DragQueryFileW` 直接拿它去解引用，实测在一次启动扫描上读到无效堆地址 →
/// 0xC0000005，故障点在 `Windows.Storage.dll!DragQueryFileAorW`（系统 DLL 内部，
/// 我们既拦不住也救不回来）。数据本来就已经锁在我们手里，自己按界解析就够了，
/// 顺带不再依赖 shell32 这条链。
pub(crate) fn parse_dropfiles(buf: &[u8]) -> Option<Vec<String>> {
    if buf.len() < DROPFILES_HEADER + 2 {
        return None;
    }
    let p_files = u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]]) as usize;
    let wide = u32::from_le_bytes([buf[16], buf[17], buf[18], buf[19]]) != 0;
    // 字符串区必须落在缓冲内，且至少放得下"空列表"的双 NUL 结尾。
    if !(DROPFILES_HEADER..=buf.len() - 2).contains(&p_files) {
        return None;
    }
    let unit = if wide { 2 } else { 1 };
    let mut files: Vec<String> = Vec::new();
    let mut i = p_files;
    loop {
        let start = i;
        // 找这一条的结尾 NUL
        loop {
            if i + unit > buf.len() {
                return None; // 一直到缓冲末尾都没有收尾的 NUL —— 畸形，不认
            }
            let zero = if wide {
                buf[i] == 0 && buf[i + 1] == 0
            } else {
                buf[i] == 0
            };
            if zero {
                break;
            }
            i += unit;
        }
        if i == start {
            break; // 空串 = 列表结束
        }
        files.push(if wide {
            let units: Vec<u16> = buf[start..i]
                .chunks_exact(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .collect();
            String::from_utf16_lossy(&units)
        } else {
            // ANSI 的 CF_HDROP 是老格式（现代程序都置 fWide=TRUE）；非 ASCII 字节
            // 会降级成替换字符，这里不为此引入额外的代码页转换。
            String::from_utf8_lossy(&buf[start..i]).into_owned()
        });
        i += unit;
        if files.len() >= MAX_DROP_FILES {
            break;
        }
    }
    Some(files)
}

pub(crate) unsafe fn send_key(vk: u32, up: bool) {
    let inp = INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(vk as u16),
                wScan: 0,
                dwFlags: if up {
                    KEYBD_EVENT_FLAGS(0x0002)
                } else {
                    KEYBD_EVENT_FLAGS(0)
                },
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    let _ = SendInput(&[inp], std::mem::size_of::<INPUT>() as i32);
}

/// 目标顶层窗所在线程当前的键盘焦点控件：
/// 查不到（线程挂了/无焦点）返回空 HWND。
pub(crate) unsafe fn thread_focus_of(target: HWND) -> HWND {
    if target.is_invalid() || !IsWindow(Some(target)).as_bool() {
        return HWND::default();
    }
    let tid = GetWindowThreadProcessId(target, None);
    if tid == 0 {
        return HWND::default();
    }
    let mut info = GUITHREADINFO {
        cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    if GetGUIThreadInfo(tid, &mut info).is_ok() {
        info.hwndFocus
    } else {
        HWND::default()
    }
}

/// 清除系统的「应用启动中」锁存（深夜定案，转圈根因终局）。
///
/// 机制：explorer 双击启动 → 自提权重启后，系统一直认为该进程"还没处理过任何
/// 真实输入"，鼠标悬停面板就显示启动转圈（用户实测：手动点一下标题栏立刻消失；
/// SetForegroundWindow/激活不解锁——API 调用不是输入事件；脚本启动复现不了，
/// 因为不经过 explorer）。修 = 首开时把光标移到顶栏计数区（[`count_rect`]，标题
/// 拖动区里离搜索框/按钮/页签都最远），SendInput 注入一次**真实**左键单击（进
/// 系统输入队列，与用户手点等效；PostMessage 不算输入、无效），点完立刻还原
/// 光标。每进程只做一次（调用方静态旗标）。
pub(crate) unsafe fn clear_appstart_latch(panel: HWND) {
    let t0 = std::time::Instant::now();
    let mut orig = POINT::default();
    let _ = GetCursorPos(&mut orig);
    // 计数区中心（客户区坐标 → 屏幕坐标）。
    let r = count_rect();
    let mut pt = POINT {
        x: (r.left + r.right) / 2,
        y: (r.top + r.bottom) / 2,
    };
    let _ = ClientToScreen(panel, &mut pt);
    let _ = SetCursorPos(pt.x, pt.y);
    let mut down: INPUT = std::mem::zeroed();
    down.r#type = INPUT_MOUSE;
    down.Anonymous.mi = MOUSEINPUT {
        mouseData: 0,
        dwFlags: MOUSEEVENTF_LEFTDOWN,
        ..Default::default()
    };
    let mut up: INPUT = std::mem::zeroed();
    up.r#type = INPUT_MOUSE;
    up.Anonymous.mi = MOUSEINPUT {
        mouseData: 0,
        dwFlags: MOUSEEVENTF_LEFTUP,
        ..Default::default()
    };
    // 合并发送：对我们自己的窗口无需键间隔（那是 QQ 逐键规矩，鼠标单击无此坑）。
    let _ = SendInput(&[down, up], std::mem::size_of::<INPUT>() as i32);
    std::thread::sleep(std::time::Duration::from_millis(30));
    let _ = SetCursorPos(orig.x, orig.y);
    log::info!(
        "剪贴板: 启动锁存清除点击已注入 耗时={}ms",
        t0.elapsed().as_millis()
    );
}

/// 单键 SendInput（textus send_one 同款），返回是否成功。
pub(crate) unsafe fn send_one_key(vk: u16, flags: KEYBD_EVENT_FLAGS) -> bool {
    let mut input: INPUT = std::mem::zeroed();
    input.r#type = INPUT_KEYBOARD;
    input.Anonymous.ki = KEYBDINPUT {
        wVk: VIRTUAL_KEY(vk),
        wScan: 0,
        dwFlags: flags,
        time: 0,
        dwExtraInfo: 0,
    };
    SendInput(&[input], std::mem::size_of::<INPUT>() as i32) == 1
}

/// ★ textus 式 Ctrl+V（照抄 textus src/paste.rs send_ctrl_key(VK_V)）：
/// **逐个单事件** SendInput、每键间隔 10ms、左 Ctrl(0x11) + EXTENDEDKEY、
/// 中途失败也保证 Ctrl 抬起。QQ 等 CEF/Qt 应用对"一次 SendInput 打包四事件"
/// 的注入序列不认（实测落空+报错误音），逐键发才吃。
pub(crate) unsafe fn send_paste_keys_textus() {
    const VK_CTRL: u16 = 0x11; // VK_CONTROL（左）
    const VK_KEY_V: u16 = 0x56;
    const KEYUP: KEYBD_EVENT_FLAGS = KEYBD_EVENT_FLAGS(0x0002); // KEYEVENTF_KEYUP
    const EXT: KEYBD_EVENT_FLAGS = KEYBD_EVENT_FLAGS(0x0001); // KEYEVENTF_EXTENDEDKEY
    unsafe {
        if !send_one_key(VK_CTRL, EXT) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
        if !send_one_key(VK_KEY_V, KEYBD_EVENT_FLAGS(0)) {
            let _ = send_one_key(VK_CTRL, EXT | KEYUP);
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
        let _ = send_one_key(VK_KEY_V, KEYUP);
        std::thread::sleep(std::time::Duration::from_millis(10));
        let _ = send_one_key(VK_CTRL, EXT | KEYUP);
    }
}

/// 注入一次无害的 Alt 按下+抬起（down/up 相邻，中间无其它键，不会组成组合键）。
///
/// 用途见 [`Self::do_paste`]：向系统证明"用户刚操作过"，换取一次前台切换许可。
pub(crate) unsafe fn send_alt_tap() {
    let mut inputs: [INPUT; 2] = std::mem::zeroed();
    for (i, up) in [false, true].iter().enumerate() {
        inputs[i].r#type = INPUT_KEYBOARD;
        inputs[i].Anonymous.ki = KEYBDINPUT {
            wVk: VIRTUAL_KEY(VK_MENU_R as u16),
            wScan: 0,
            dwFlags: if *up {
                KEYBD_EVENT_FLAGS(0x0002)
            } else {
                KEYBD_EVENT_FLAGS(0)
            },
            time: 0,
            dwExtraInfo: 0,
        };
    }
    let _ = SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
}

pub(crate) unsafe fn draw_shot_to(hdc: HDC, dx: i32, dy: i32, dw: i32, dh: i32, shot: &Shot) {
    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: shot.w,
            biHeight: -shot.h, // 负 = 自上而下
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    StretchDIBits(
        hdc,
        dx,
        dy,
        dw,
        dh,
        0,
        0,
        shot.w,
        shot.h,
        Some(shot.bgra.as_ptr() as *const c_void),
        &bmi,
        DIB_RGB_COLORS,
        SRCCOPY,
    );
}

// ── 向上箭头（抗锯齿自绘）────────────────────────────────────────────────
//
// 为什么自己栅格化，而不用 GDI 图元或字体字形：
// · GDI 的 `Polygon` / `LineTo` **零抗锯齿**——用户报"向上的箭头全是锯齿"就是它；
// · 字体字形（↑ U+2191 / ▲ U+25B2）在 17px 上只有 4 级灰阶，笔画还偏细，看着发虚。
// 这里用 4×4 超采样把"三角头 ∪ 方杆"栅格化成一张 **alpha 覆盖掩码**，再按按钮底色
// 现混成不透明位图贴上去——边缘是 17 级灰阶，任何 DPI / 缩放都平滑，且不依赖字体。

/// 每个像素方向上的超采样数（4 → 每像素 16 个采样点 → 17 级灰阶）。
pub(crate) const ARROW_SS: i32 = 4;

/// 箭头边长上限（按钮格是 `ACT_W`=22，铺满会顶到格边显得笨重 —— 用户
/// 口径："向上箭头图标特别好，就是太大了，要缩小一点点"）。16 是 22 格的 ~0.73，
/// 四边各留 3px 余量，视觉上与旁边 🗑/★ 的视觉重量相当。
pub(crate) const ARROW_PX: i32 = 16;

/// 单位方格内的箭头形状：三角头 ∪ 方杆。`x` / `y` ∈ [0,1]，y 向下。
pub(crate) fn arrow_up_shape(x: f32, y: f32) -> bool {
    // 方杆（先判，与三角头是并集关系）
    if (0.402..=0.598).contains(&x) && (0.430..=0.960).contains(&y) {
        return true;
    }
    // 三角头：顶点 (0.5, 0.06)，底边 y = 0.50 处半宽 0.44。
    let t = (y - 0.06) / 0.44;
    if (0.0..=1.0).contains(&t) && (x - 0.5).abs() <= 0.44 * t {
        return true;
    }
    false
}

/// `size × size` 的箭头覆盖掩码：0 = 空，255 = 实心，中间值 = 抗锯齿边缘。
pub(crate) fn arrow_up_mask(size: i32) -> Vec<u8> {
    let n = size.max(1);
    let per_px = ARROW_SS * ARROW_SS;
    let mut out = Vec::with_capacity((n * n) as usize);
    for py in 0..n {
        for px in 0..n {
            let mut hit = 0i32;
            for sy in 0..ARROW_SS {
                for sx in 0..ARROW_SS {
                    let x = (px as f32 + (sx as f32 + 0.5) / ARROW_SS as f32) / n as f32;
                    let y = (py as f32 + (sy as f32 + 0.5) / ARROW_SS as f32) / n as f32;
                    if arrow_up_shape(x, y) {
                        hit += 1;
                    }
                }
            }
            out.push((hit * 255 / per_px) as u8);
        }
    }
    out
}

/// 把抗锯齿向上箭头画进按钮矩形（中心对齐，不拉伸）。
///
/// `fg` / `bg` 都是 `(R, G, B)`：掩码的每一档按 `bg → fg` 现混，得到**不透明**位图，
/// 直接 `StretchDIBits` 上去 —— 不做 alpha 混合，就不必依赖 `AlphaBlend` 的预乘约定。
pub(crate) unsafe fn draw_arrow_up(hdc: HDC, r: RECT, fg: (u8, u8, u8), bg: (u8, u8, u8)) {
    // 不再"铺满按钮格"，改按 [`ARROW_PX`] 定边长（格内居中，四边留余量）。
    let n = ARROW_PX.min(r.right - r.left).min(r.bottom - r.top);
    if n <= 0 {
        return;
    }
    let mask = arrow_up_mask(n);
    let mut bgra = Vec::with_capacity((n * n * 4) as usize);
    for a in &mask {
        let t = *a as u32;
        let ch = |b: u8, f: u8| ((b as u32 * (255 - t) + f as u32 * t) / 255) as u8;
        // `Shot::bgra` 是 **B**GRA 顺序
        bgra.push(ch(bg.2, fg.2));
        bgra.push(ch(bg.1, fg.1));
        bgra.push(ch(bg.0, fg.0));
        bgra.push(255);
    }
    let shot = Shot { w: n, h: n, bgra };
    draw_shot_to(
        hdc,
        r.left + ((r.right - r.left) - n) / 2,
        r.top + ((r.bottom - r.top) - n) / 2,
        n,
        n,
        &shot,
    );
}

// ── 全局辅助 ───────────────────────────────────────────────────────────
pub(crate) unsafe fn cursor_pos() -> (i32, i32) {
    let mut pt = POINT { x: 0, y: 0 };
    GetCursorPos(&mut pt);
    (pt.x, pt.y)
}

pub(crate) fn work_rect_at(x: i32, y: i32) -> RECT {
    unsafe {
        let pt = POINT { x, y };
        let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(mon, &mut mi).as_bool() {
            mi.rcWork
        } else {
            RECT {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1080,
            }
        }
    }
}

/// 主显示器的工作区（"居中"的基准）。
///
/// ★ 不能拿 [`work_rect_at`] 顶替：那个要一个点，而"没记忆、首次打开"恰恰是**没有点**
/// （跟着光标走才需要点）。取 `MONITOR_DEFAULTTOPRIMARY` 才稳：光标可能在别的屏上，
/// 但新用户第一次开面板就该落在这块屏幕的正中。
pub(crate) fn work_rect_primary() -> RECT {
    unsafe {
        let mon = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(mon, &mut mi).as_bool() {
            mi.rcWork
        } else {
            RECT {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1080,
            }
        }
    }
}

pub(crate) fn lparam_x(l: LPARAM) -> i32 {
    ((l.0 as u32) & 0xFFFF) as i16 as i32
}
pub(crate) fn lparam_y(l: LPARAM) -> i32 {
    ((l.0 as u32) >> 16) as i16 as i32
}

pub(crate) struct MemoryUnlocker(HGLOBAL);
impl Drop for MemoryUnlocker {
    fn drop(&mut self) {
        unsafe {
            let _ = GlobalUnlock(self.0);
        }
    }
}

// ── 窗口过程 ───────────────────────────────────────────────────────────
/// 突发合并定时器是否已挂（沿用最早到期时间，不被连续消息不断推迟）。
static COALESCE_ARMED: AtomicBool = AtomicBool::new(false);

unsafe extern "system" fn listener_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_CLIPBOARDUPDATE {
        // ★ 突发更新合并：Excel / WPS 一次复制连发多条通知，40ms 内只抓一次，
        // 走一次性 timer，消息泵线程不 sleep（睡眠会让悬停/面板转圈）。
        if !COALESCE_ARMED.swap(true, Ordering::AcqRel) {
            unsafe {
                SetTimer(Some(hwnd), COALESCE_TIMER, COALESCE_DELAY_MS, None);
            }
        }
        return LRESULT(0);
    }
    if msg == WM_TIMER && wparam.0 == COALESCE_TIMER {
        unsafe {
            KillTimer(Some(hwnd), COALESCE_TIMER);
            COALESCE_ARMED.store(false, Ordering::Release);
            // 排空合并窗口里积压的重复通知。
            let mut pending = MSG::default();
            while PeekMessageW(
                &mut pending,
                Some(hwnd),
                WM_CLIPBOARDUPDATE,
                WM_CLIPBOARDUPDATE,
                PM_REMOVE,
            )
            .as_bool()
            {}
            let mgr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut ClipboardMgr;
            if !mgr.is_null() {
                (*mgr).capture();
            }
        }
        return LRESULT(0);
    }
    if msg == WM_DESTROY {
        unsafe {
            KillTimer(Some(hwnd), COALESCE_TIMER);
        }
        COALESCE_ARMED.store(false, Ordering::Release);
        // 退出前把待重写的历史落盘：防抖窗口内的删除/收藏不能丢。
        let mgr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut ClipboardMgr;
        if !mgr.is_null() {
            (*mgr).flush_rewrite(true);
        }
        let _ = RemoveClipboardFormatListener(hwnd);
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

unsafe extern "system" fn cmd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_APP_CLIP_CMD {
        let mgr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut ClipboardMgr;
        if !mgr.is_null() {
            match wparam.0 {
                CMD_TOGGLE => {
                    let t0 = std::time::Instant::now();
                    log::info!("剪贴板: 收到 toggle");
                    (*mgr).toggle();
                    let ms = t0.elapsed().as_millis();
                    if ms >= 20 {
                        log::warn!("剪贴板: toggle 处理耗时 {ms}ms（≥20ms，首次打开转圈嫌疑）");
                    }
                }
                CMD_SETCFG => {
                    // SAFETY: 指针由本文件 `CMD_SETCFG` 发送点 `Box::into_raw(Box::new(cfg))`
                    // 一次性移交：成功投递后除本消息外没有第二个持有者；投递失败路径就地
                    // `from_raw` drop 回收（见发送点注释）→ 处理路径重建 Box 恰好一次，
                    // 无双析构、无悬垂。
                    let cfg = *Box::from_raw(lparam.0 as *mut ClipCfg);
                    (*mgr).apply_config(cfg);
                }
                CMD_CLEAR => (*mgr).clear(),
                // ★ 异步补采当前剪贴板（见 show_panel）：仅唤醒消息泵去跑 capture()，
                // 此时面板已经可见、正在抽消息，不会因同步解码图片而转圈。
                CMD_CAPTURE => {
                    let t0 = std::time::Instant::now();
                    (*mgr).capture();
                    let ms = t0.elapsed().as_millis();
                    if ms >= 10 {
                        log::warn!("剪贴板: capture 耗时 {ms}ms（≥10ms，开面板后泵卡嫌疑）");
                    }
                }
                // ★ 只在**可见**时收：已经收着就别再动（重开一次会丢滚动位置）。
                // （守卫写进 match 臂：满足 clippy collapsible-if，行为不变）
                CMD_HIDE if unsafe { IsWindowVisible((*mgr).panel) }.as_bool() => {
                    (*mgr).hide_panel();
                }
                CMD_HIDE => {}
                _ => {}
            }
        }
        return LRESULT(0);
    }
    if msg == WM_APP_THUMB_WAKE {
        // 仅唤醒命令窗消息泵去抽缩略图回传通道（真正的插入 + 刷新在 `run` 的循环里）。
        return LRESULT(0);
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

unsafe extern "system" fn panel_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let mgr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut ClipboardMgr;
    match msg {
        WM_PAINT => {
            if !mgr.is_null() {
                (*mgr).draw_panel(hwnd);
            }
            LRESULT(0)
        }
        WM_CTLCOLOREDIT => {
            // ★ DC 在 wParam，lParam 是控件 HWND（便签踩过的坑）。
            let hdc = HDC(wparam.0 as *mut _);
            if !mgr.is_null() {
                SetTextColor(hdc, RGB(C_EDIT_TEXT.0, C_EDIT_TEXT.1, C_EDIT_TEXT.2));
                SetBkColor(hdc, RGB(C_EDIT_BG.0, C_EDIT_BG.1, C_EDIT_BG.2));
            }
            let brush = if !mgr.is_null() {
                (*mgr).edit_bg_brush
            } else {
                HBRUSH(GetStockObject(WHITE_BRUSH).0)
            };
            LRESULT(brush.0 as isize)
        }
        WM_ERASEBKGND => {
            // ★ 闪烁的另一半：默认流程会在 `WM_PAINT` 前先把客户区擦一遍（"擦"和"画"
            // 之间那几毫秒，屏幕上是空白/旧色）。绘制走双缓冲、每帧都铺满整个客户区，
            // 这一趟擦除纯属多余——直接吞掉。
            LRESULT(1)
        }
        WM_COMMAND => {
            let code = (wparam.0 >> 16) as u16;
            if code == EN_CHANGE_R && !mgr.is_null() {
                let _ = SetTimer(Some((*mgr).panel), SEARCH_TIMER, 280, None);
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            if !mgr.is_null() {
                match wparam.0 as u32 {
                    VK_UP_R => (*mgr).move_sel(-1),
                    VK_DOWN_R => (*mgr).move_sel(1),
                    VK_ESCAPE_R => (*mgr).hide_panel(),
                    _ => {}
                }
            }
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            if !mgr.is_null() {
                let delta = ((wparam.0 >> 16) as i16) as i32;
                let step = if delta < 0 { 3 } else { -3 };
                let vis = visible(&(*mgr).entries, (*mgr).tab, &(*mgr).query);
                let rows = visible_rows() as usize;
                let max_scroll = max_scroll(vis.len(), rows);
                let ns =
                    ((*mgr).scroll as isize + step as isize).clamp(0, max_scroll as isize) as usize;
                (*mgr).scroll = ns;
                (*mgr).refresh_panel();
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            if !mgr.is_null() {
                (*mgr).on_mouse_move(lparam);
                // 跟踪移出
                let mut tme = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                TrackMouseEvent(&mut tme);
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            if !mgr.is_null() {
                (*mgr).on_mouse_leave();
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            log::info!(
                "剪贴板: 面板收到 LBUTTONDOWN x={} y={}",
                lparam_x(lparam),
                lparam_y(lparam)
            );
            if !mgr.is_null() {
                let x = lparam_x(lparam);
                let y = lparam_y(lparam);
                // 顶栏按钮：置顶 / 收起 / 关闭（放大镜区走 NCHITTEST 拖动，到不了这）
                // ★ 命中走 [`top_btn_at`]——跟绘制、悬停共用同一份几何，不会出现
                // "画在一处、点在另一处"（旧版这里自己又抄了一遍算式）。
                if let Some(i) = top_btn_at(x, y) {
                    // 自右往左：0=关闭 1=收起 2=置顶
                    match i {
                        0 => (*mgr).hide_panel(),
                        1 => (*mgr).toggle_collapsed(),
                        _ => (*mgr).toggle_pinned(),
                    }
                    return LRESULT(0);
                }
                // 页签点击（顶栏之下、列表之上）
                let tab_w = (PANEL_W - 2 * GAP) / TABS.len() as i32;
                if (TAB_Y..=TAB_Y + TAB_H).contains(&y) && (GAP..=PANEL_W - GAP).contains(&x) {
                    let mut i = (x - GAP) / tab_w;
                    if i < 0 {
                        i = 0;
                    }
                    if i as usize >= TABS.len() {
                        i = (TABS.len() - 1) as i32;
                    }
                    (*mgr).set_tab(TABS[i as usize].1);
                    return LRESULT(0);
                }
                // 滚动条（在列表右外侧，必须先于行判定，否则边缘那几列会被当行点击）
                let t = scroll_track();
                if x >= t.left && x <= t.right && y >= t.top && y <= t.bottom {
                    (*mgr).on_scroll_down(y);
                    return LRESULT(0);
                }
                if x >= GAP && x <= list_right() && (LIST_TOP..=PANEL_H - GAP).contains(&y) {
                    let row = (y - LIST_TOP) / ITEM_H;
                    let rows = visible_rows();
                    let vi = (*mgr).scroll as i32 + row;
                    let vis = visible(&(*mgr).entries, (*mgr).tab, &(*mgr).query);
                    if vi >= 0 && (vi as usize) < vis.len() && row < rows {
                        let gi = vis[vi as usize];
                        // ★ 收藏 / 🗑 删除 / ↑ 复制置顶（自右往左三颗 ACT_W 见方）
                        let r = list_right();
                        if x > r - GAP - ACT_W {
                            log::info!("剪贴板: 行点击 star gi={gi}");
                            (*mgr).toggle_fav(gi);
                        } else if x > r - GAP - ACT_W - GAP - ACT_W {
                            log::info!("剪贴板: 行点击 trash gi={gi}");
                            (*mgr).delete_entry(gi);
                        } else if x > r - GAP - 3 * ACT_W - 2 * GAP {
                            log::info!("剪贴板: 行点击 recopy gi={gi}");
                            (*mgr).recopy_entry(gi);
                        } else {
                            // ★ 单击即粘（用户定案：双击粘贴档废弃）。防误触
                            // 靠"动作钮区先于行判定"挡住，扫历史误触的成本可接受。
                            log::info!("剪贴板: 行点击 paste gi={gi} x={x} y={y} row={row}");
                            (*mgr).selected = vi as usize;
                            (*mgr).paste_selected();
                        }
                    } else {
                        log::info!(
                            "剪贴板: 行点击落空 x={x} y={y} row={row} vi={vi} vis={}",
                            vis.len()
                        );
                    }
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            // 拖滚动条的手松开：清抓取态 + 释放鼠标捕获（不清的话鼠标离开面板还在滚）。
            if !mgr.is_null() {
                (*mgr).on_lbutton_up();
            }
            LRESULT(0)
        }
        WM_TIMER => {
            if !mgr.is_null() {
                match wparam.0 {
                    SEARCH_TIMER => {
                        KillTimer(Some((*mgr).panel), SEARCH_TIMER);
                        let mut buf = vec![0u16; 256];
                        let n = GetWindowTextW((*mgr).edit, &mut buf);
                        let q = String::from_utf16_lossy(&buf[..n as usize]);
                        (*mgr).set_query(q);
                    }
                    HOVER_TIMER => {
                        KillTimer(Some((*mgr).panel), HOVER_TIMER);
                        if let Some(gi) = (*mgr).hover {
                            (*mgr).show_preview_for(gi);
                        }
                    }
                    PASTE_TIMER => {
                        KillTimer(Some((*mgr).panel), PASTE_TIMER);
                        (*mgr).do_paste();
                    }
                    PASTE_SEND_TIMER => {
                        KillTimer(Some((*mgr).panel), PASTE_SEND_TIMER);
                        (*mgr).do_paste_send();
                    }
                    WARN_TIMER => {
                        // 告知条到点自毁：让计数回到它自己的位置（见 [`WARN_SHOW_MS`]）。
                        KillTimer(Some((*mgr).panel), WARN_TIMER);
                        if (*mgr).top_notice.take().is_some() {
                            (*mgr).refresh_panel();
                        }
                    }
                    REWRITE_TIMER => {
                        // 历史重写防抖到点：一次性把窗口内合并的变更落盘。
                        KillTimer(Some((*mgr).panel), REWRITE_TIMER);
                        (*mgr).flush_rewrite(true);
                    }
                    RETRY_TIMER => {
                        // 捕获读失败重试：重新走一遍 capture（内部自带归零/再定时的判定）。
                        KillTimer(Some((*mgr).panel), RETRY_TIMER);
                        (*mgr).capture();
                    }
                    SEQ_WATCHDOG_TIMER => {
                        // ★ 低频序列号看门狗：系统通知丢失或瞬时读失败时按序列号补抓，
                        // 未结算且有界重试未耗尽才跑，稳态几乎零开销。
                        if (*mgr).seq_tracker.should_process(sequence_number())
                            && (*mgr).clip_retry == 0
                        {
                            (*mgr).capture();
                        }
                    }
                    TARGET_POLL_TIMER if IsWindowVisible((*mgr).panel).as_bool() => {
                        // ★ 粘贴目标轮询（见 [`TARGET_POLL_TIMER`]）：只记**外部**窗口
                        // （本进程任何窗口 / 系统菜单 #32768 都不算）。这里不 kill ——
                        // 周期计时器随 show/hide 挂/摘。
                        let fg = GetForegroundWindow();
                        if !fg.is_invalid() && fg != (*mgr).panel {
                            let mut pid = 0u32;
                            GetWindowThreadProcessId(fg, Some(&mut pid));
                            if pid != 0 && pid != GetCurrentProcessId() {
                                let mut buf = [0u16; 64];
                                let n = GetClassNameW(fg, &mut buf);
                                let cls = String::from_utf16_lossy(&buf[..n.max(0) as usize]);
                                if cls != "#32768" {
                                    (*mgr).last_foreground = fg;
                                    (*mgr).saved_focus = thread_focus_of(fg);
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
            LRESULT(0)
        }
        WM_ACTIVATE => {
            if (wparam.0 as u16) == 0 {
                // WA_INACTIVE：失焦自动隐藏（blur-hide）；置顶时不隐藏。
                if !mgr.is_null() {
                    // ★★ 失焦时**刷新粘贴目标**（粘不出去的根因修复）：
                    // `last_foreground` 原本只在 show_panel 记一次并冻结。置顶面板下
                    // 用户"点目标应用 → 点面板行粘贴"，目标仍是**开面板那一刻**的窗口
                    // ⇒ Ctrl+V 切到一个过期窗口（日志全 ok=true 但用户看着没粘上）。
                    // 有效粘贴目标跟着前台走：谁抢走焦点谁就是新目标。
                    // 只记外部窗口（系统菜单 / 自己的其它窗口不算）。
                    let new_fg = GetForegroundWindow();
                    if !new_fg.is_invalid() && new_fg != (*mgr).panel {
                        let mut buf = [0u16; 64];
                        let n = GetClassNameW(new_fg, &mut buf);
                        let cls = String::from_utf16_lossy(&buf[..n.max(0) as usize]);
                        if cls != "#32768" {
                            (*mgr).last_foreground = new_fg;
                            (*mgr).saved_focus = thread_focus_of(new_fg);
                        }
                    }
                    if !(*mgr).pinned {
                        (*mgr).hide_panel();
                    }
                }
            }
            LRESULT(0)
        }
        WM_NCHITTEST => {
            // 顶栏除交互控件外整条 = 原生拖动把手（HTCAPTION），其余走默认。
            // ★ 判据走 [`title_drag_at`]，与绘制/悬停共用同一份几何。
            if !mgr.is_null() {
                let mut pt = POINT {
                    x: (lparam.0 & 0xFFFF) as i16 as i32,
                    y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
                };
                let _ = ScreenToClient(hwnd, &mut pt);
                if title_drag_at(pt.x, pt.y) {
                    return LRESULT(HTCAPTION as isize);
                }
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_EXITSIZEMOVE => {
            // 拖动结束：记住位置。
            if !mgr.is_null() {
                (*mgr).save_panel_state();
            }
            LRESULT(0)
        }
        WM_MOUSEACTIVATE => {
            // ★ 间实测推翻"点击不抢焦点"方案（原 MA_NOACTIVATE 已删）：
            // 驱动实验对照（temp/panel_drive + 取证日志）：面板被激活的点击（TIM 走完
            // 失活→再激活周期）粘贴到货；MA_NOACTIVATE 让 TIM 保持前台的点击反而
            // MISS——写回剪贴板触发 TIM 自己的剪贴板助手气泡弹出又消，前台被打成
            // 0x0 悬空、TIM 内部焦点丢在已销毁的气泡上，Ctrl+V 落空报错误音。
            // textus（TIM 下粘贴可靠）正是故意让窗口激活（见其 main.rs：不设
            // WS_EX_NOACTIVATE）。所以这里**不再拦截**，让面板正常激活，切前台
            // 回目标应用交给 do_paste 的既有流程。
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

unsafe extern "system" fn preview_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let mgr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut ClipboardMgr;
    match msg {
        WM_PAINT => {
            if !mgr.is_null() {
                (*mgr).draw_preview(hwnd);
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

unsafe extern "system" fn edit_subclass(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let mgr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut ClipboardMgr;
    if !mgr.is_null() && msg == WM_KEYDOWN {
        match wparam.0 as u32 {
            VK_UP_R => {
                (*mgr).move_sel(-1);
                return LRESULT(0);
            }
            VK_DOWN_R => {
                (*mgr).move_sel(1);
                return LRESULT(0);
            }
            VK_RETURN_R => {
                (*mgr).paste_selected();
                return LRESULT(0);
            }
            VK_ESCAPE_R => {
                (*mgr).hide_panel();
                return LRESULT(0);
            }
            _ => {}
        }
    }
    let orig = ORIG_EDIT.load(Ordering::Relaxed) as *mut ();
    CallWindowProcW(
        // SAFETY: ORIG_EDIT 保存的是子类化入口那一刻的原窗口过程地址（*mut () 只是
        // 擦类型的存放形式），此处还原为 CallWindowProcW 期望的 WNDPROC 签名；x64 上
        // `unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT` 与原窗口
        // 过程导出签名逐参数一致，且该指针只可能来自那次保存、从不写入其它代码地址。
        Some(std::mem::transmute::<
            *mut (),
            unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT,
        >(orig)),
        hwnd,
        msg,
        wparam,
        lparam,
    )
}

/// 建窗：失败只记日志并返回 `None`，**绝不 panic**。
///
/// ★★ 这条线程一 panic，`CMD_HWND` 就永远不会被设置，主线程会一直等下去：进程在任务
/// 管理器里活着，但没有托盘图标、点不开任何界面，用户只能强杀（实测）。
/// 所以建窗失败改成**降级**——本模块本次不可用，其余功能照常起来。
#[allow(clippy::too_many_arguments)]
pub(crate) unsafe fn create_clip_window(
    ex: WINDOW_EX_STYLE,
    class: &str,
    title: &str,
    style: WINDOW_STYLE,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    parent: Option<HWND>,
    hinst: HINSTANCE,
) -> Option<HWND> {
    match CreateWindowExW(
        ex,
        PCWSTR(wide(class).as_ptr()),
        PCWSTR(wide(title).as_ptr()),
        style,
        x,
        y,
        w,
        h,
        parent,
        None,
        Some(hinst),
        None,
    ) {
        Ok(hwnd) => Some(hwnd),
        Err(e) => {
            log::error!("剪贴板: 建窗失败 class={class}: {e}");
            None
        }
    }
}

// ── 线程入口 ───────────────────────────────────────────────────────────
pub(crate) fn run() {
    unsafe {
        let hinst: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
        let mut mgr = ClipboardMgr::new();
        // ★ `mgr.load()` 挪到 CMD_HWND.set 之后（见下方注释）——`ensure_started()`
        // 在主线程上忙等这个句柄，load 放在前面等于让主线程替后台线程的启动买单。
        let mgr_ptr = &mut mgr as *mut ClipboardMgr;

        // 注册类（★ 用**非短路**的 `&`：四个都要真跑一遍，好让每个失败都留下日志，
        // 而不是第一个失败就把后面三个的原因吞掉）
        let classes_ok = register_class("CurSeenClipCmd", cmd_proc, hinst)
            & register_class("CurSeenClipListener", listener_proc, hinst)
            & register_class("CurSeenClipPanel", panel_proc, hinst)
            & register_class("CurSeenClipPreview", preview_proc, hinst);
        if !classes_ok {
            log::error!("剪贴板: 窗口类注册失败，本模块本次不可用（其余功能不受影响）");
            mark_start_done();
            return;
        }

        // 命令窗（message-only）
        let Some(cmd) = create_clip_window(
            WINDOW_EX_STYLE(0),
            "CurSeenClipCmd",
            "clipcmd",
            WS_OVERLAPPED,
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            hinst,
        ) else {
            mark_start_done();
            return;
        };
        SetWindowLongPtrW(cmd, GWLP_USERDATA, mgr_ptr as isize);

        // 监听窗（message-only）
        let Some(listener) = create_clip_window(
            WINDOW_EX_STYLE(0),
            "CurSeenClipListener",
            "clipln",
            WS_OVERLAPPED,
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            hinst,
        ) else {
            mark_start_done();
            return;
        };
        SetWindowLongPtrW(listener, GWLP_USERDATA, mgr_ptr as isize);
        let _ = AddClipboardFormatListener(listener);

        // 面板窗
        let Some(panel) = create_clip_window(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            "CurSeenClipPanel",
            "剪贴板",
            WS_POPUP | WS_CLIPCHILDREN,
            0,
            0,
            PANEL_W,
            PANEL_H,
            None,
            hinst,
        ) else {
            mark_start_done();
            return;
        };
        SetWindowLongPtrW(panel, GWLP_USERDATA, mgr_ptr as isize);
        mgr.panel = panel;

        // ★ 窗口级圆角（UI 统一，与面板卡片/控件的对齐见 ui/tokens.rs）：
        // Win11 用 DWM 合成期硬件圆角（抗锯齿），GDI 的方角 FillRect **无需改动**——
        // DWM 裁四角的效果与系统对普通窗的做法完全一致。Win10（build<22000）上属性
        // 号 33 无合法占用、返回 E_INVALIDARG 被丢弃 → 自动降级方角，与 windui
        // frameless 分支 DONOTROUND 同一套机制（那边取值相反：内容即窗口要直角）。
        // 本窗非 layered（WS_EX_TOPMOST|TOOLWINDOW 而已），DWM 圆角对其生效。
        // 预览浮窗刻意不加：它显示的是图片内容，矩形就该是矩形。
        let pref = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(
            panel,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &pref as *const _ as *const std::ffi::c_void,
            std::mem::size_of_val(&pref) as u32,
        );

        // 搜索框（原生 EDIT 子控件，真焦点）
        //
        // ★★ 用户第 3 点：文本不垂直居中。
        // * 单行 EDIT 用系统那套"按 ascent+descent 框居中"，Segoe UI 的 ascent 明显
        // 大于 descent，字形**视觉重心**偏上——这是 Windows 的老毛病。
        // * 唯一能摁住文本行的通道是 `EM_SETRECT`，而它**只对多行 EDIT 生效**（单行
        // 控件直接忽略）。所以这里改成多行 EDIT：`ES_MULTILINE` + `ES_AUTOHSCROLL`
        // （后者让多行也不自动换行，行为跟单行一致），**不带** `ES_WANTRETURN`
        // （回车不插换行，且子类里本来就把 VK_RETURN 吃掉了 → 走粘贴）。
        let edit_w = edit_right() - edit_left();
        let Some(edit) = create_clip_window(
            WINDOW_EX_STYLE(0),
            "EDIT",
            "",
            WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | ES_MULTILINE as u32 | ES_AUTOHSCROLL as u32),
            edit_left(),
            TOP_Y,
            edit_w,
            SEARCH_BOX_H,
            Some(panel),
            hinst,
        ) else {
            mark_start_done();
            return;
        };
        SetWindowLongPtrW(edit, GWLP_USERDATA, mgr_ptr as isize);
        SendMessageW(
            edit,
            WM_SETFONT,
            Some(WPARAM(mgr.font.0 as usize)),
            Some(LPARAM(1)),
        );
        // ★ 把文本行摁到垂直居中（+1px 视觉补偿），左右各留 `EDIT_PAD_X`。
        // 行高问的是**装进去之后**的字体度量——字体是在上面 `WM_SETFONT` 才给的，
        // 必须排在它后面取。
        let line_h = {
            let edc = GetDC(Some(edit));
            let old = SelectObject(edc, HGDIOBJ(mgr.font.0));
            let mut tm = TEXTMETRICW::default();
            let _ = GetTextMetricsW(edc, &mut tm);
            SelectObject(edc, old);
            let _ = ReleaseDC(Some(edit), edc);
            tm.tmHeight
        };
        let fr = edit_format_rect(edit_w, line_h);
        SendMessageW(
            edit,
            EM_SETRECT,
            None,
            Some(LPARAM(&fr as *const RECT as isize)),
        );
        SetFocus(Some(edit));
        // 子类 EDIT 以拦截方向键/回车/Esc
        let orig = SetWindowLongPtrW(edit, GWLP_WNDPROC, edit_subclass as *const () as isize);
        ORIG_EDIT.store(orig as usize, Ordering::Relaxed);
        mgr.edit = edit;

        // 预览窗（无激活，不抢焦点；★ WS_EX_TRANSPARENT 点击穿透——
        // hover 400ms 后预览弹出，用户此刻点击必须落到下面的列表行，
        // 而不是被预览窗吃掉变成死点击）
        let Some(preview) = create_clip_window(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT,
            "CurSeenClipPreview",
            "预览",
            WS_POPUP,
            0,
            0,
            10,
            10,
            None,
            hinst,
        ) else {
            mark_start_done();
            return;
        };
        SetWindowLongPtrW(preview, GWLP_USERDATA, mgr_ptr as isize);
        mgr.preview = preview;

        // ★ 序列号看门狗挂在同一消息泵的 cmd 窗上：1s 一次只读一个 u32，
        // 补回丢失的剪贴板变更通知（不新增线程、不轮询内容）。
        SetTimer(
            Some(cmd),
            SEQ_WATCHDOG_TIMER,
            SEQ_WATCHDOG_INTERVAL_MS,
            None,
        );
        CMD_HWND.set(AtomicUsize::new(cmd.0 as usize)).ok();
        // ★ 成功也要"了结"：主线程等的是这个旗标（见 `ensure_started`）。
        mark_start_done();
        log::info!("剪贴板: 后台线程就绪（窗口已创建）");

        // ★ 主线程此刻已解锁。历史元数据在这里载（纯文本行解析，毫秒级；不解码像素）。
        mgr.load();

        // ★ 缩略图**不在这里解码**（用户报"首次打开转圈好几秒"）：解码任务
        // 通道与 worker 已在 `ClipboardMgr::new()` 建好；首开只解**可见行**——`show_panel`
        // / 滚动 / 切页 / 搜索时 `ensure_visible_thumbs` 把屏幕上那 ~20 行投递给 worker，
        // worker 独立线程解码后经 `WM_APP_THUMB_WAKE` 唤醒本循环抽通道、插 `thumbs`、
        // 刷面板。面板线程全程在响应消息，光标不再转圈（且只首开缓存空时触发）。

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
            // 抽干 worker 回传通道：缩略图插缓存、清在途标记；剪贴板捕获入账
            // （`push` 自带哈希去重：已存在 → 上浮，新条目 → 入账+落盘元数据+刷面板，
            // 与旧同步路径完全同一入口）。一次抽干后最多一次重绘，不阻塞消息泵。
            let mut got = false;
            while let Ok(m) = mgr.thumb_rx.try_recv() {
                match m {
                    CapMsg::Thumb(id, shot, icon) => {
                        // ★ 面板已收起时的迟到回传只清在途、不入缓存（否则关板后
                        // 在途解码又把像素塞回来，hide_panel 的清空白做）。
                        if PANEL_VISIBLE.load(Ordering::Relaxed) {
                            mgr.thumb_cache_put(id, shot, icon);
                            // 悬停预览的懒解回传：预览正挂着这条就补上大图并重绘预览窗。
                            mgr.refresh_preview_if_showing(id);
                        }
                        mgr.in_flight.remove(&id);
                        got = true;
                    }
                    CapMsg::Icon(id, icon) => {
                        // 图标落盘命中的快路径回传：只插图标表，720px 不解（要预览时再按需）。
                        // ★ 必须走 `icon_cache_put`（带 LRU 上限）：直接 insert 会绕过
                        // icons_order 与 THUMB_ICON_CAP（揪出）。
                        // ★ 与 Thumb 臂同款 PANEL_VISIBLE 守卫（二轮补）：关板后的
                        // 在途回传不回填缓存，守住“关板归零”的口径。
                        if PANEL_VISIBLE.load(Ordering::Relaxed) {
                            mgr.icon_cache_put(id, icon);
                        }
                        mgr.in_flight.remove(&id);
                        got = true;
                    }
                    CapMsg::Captured(cap) => {
                        if let Some(c) = cap {
                            mgr.push(
                                Kind::Image,
                                String::new(),
                                Vec::new(),
                                Some(c.rel),
                                c.w,
                                c.h,
                                Some(c.thumb.clone()),
                                // ★ 全尺寸原件：`full` 字段本来是给超限大文本留的，语义完全一致
                                // （"正文放盘上、条目里留个预览"），所以直接复用，不去新开字段。
                                // 顺带白拿三条既有清理路径（`evict`/`clear`/`delete_entry`
                                // 都在删 `full`），也不必担心它们误删——那里存的恒是我们自己创建的相对路径。
                                c.full,
                                None,
                            );
                            // 图标位图入缓存（capture_image_bg 已在 worker 预缩好）：
                            // 条目 id = push 后的表头条（去重上浮/新入账都在表头）。
                            if PANEL_VISIBLE.load(Ordering::Relaxed) {
                                if let Some(e) = mgr.entries.first() {
                                    let id = e.id;
                                    mgr.thumb_cache_put(id, c.thumb, c.icon);
                                }
                            }
                        }
                    }
                    CapMsg::TextCaptured(t) => {
                        // 与图片路径同一入口：push 自带哈希去重（已存在 → 上浮，新 → 入账
                        // +落盘元数据+刷面板）。正文/全文路径/富文本路径由 worker 整备
                        // （capture_text_bg），这里零 IO——消息泵只做入账。
                        mgr.push(
                            t.kind,
                            t.body,
                            Vec::new(),
                            None,
                            0,
                            0,
                            None,
                            t.full,
                            t.html_rel,
                        );
                    }
                    CapMsg::FileThumb(id, cap) => {
                        mgr.in_flight.remove(&id);
                        // 回填的是"给这条补一张预览"，不是新内容：只动 `thumb` 相关，
                        // **不改时间戳、不上浮**——用户此刻已经看见它躺在历史里了，
                        // 一张预览迟到了几百毫秒没有理由把它顶回第一位。
                        let mut decoded = None;
                        if let Some(c) = cap {
                            if let Some(e) = mgr.entries.iter_mut().find(|e| e.id == id) {
                                e.thumb = Some(c.rel);
                                // ★ 刻意不写 `w`/`h`：那两个字段在条目里的语义是"我们持有的
                                // 这张图的尺寸"，而我们在家里没存原图，只有这张 720px 预览。
                                // 填上去会让人误以为列表里躺着的就是这个分辨率。
                                decoded = Some(c.thumb);
                            }
                        }
                        if let Some(shot) = decoded {
                            // ★ 同上：面板收起后迟到回传不入缓存（盘上文件已写好，下次可见再解）。
                            if PANEL_VISIBLE.load(Ordering::Relaxed) {
                                let icon = downscale_to_icon(&shot, ICON_W);
                                mgr.thumb_cache_put(id, shot, icon);
                            }
                            // 回填 thumb 相对路径属于文件变更：记脏防抖。
                            mgr.note_rewrite();
                            got = true;
                        }
                    }
                    CapMsg::StorageWarn(total) => {
                        mgr.top_notice = Some(TopNotice::Storage(total));
                        got = true;
                        // 出世即倒计时（重复投递只会把同一个计时器重新开一遍）。
                        SetTimer(Some(mgr.panel), WARN_TIMER, WARN_SHOW_MS, None);
                    }
                }
            }
            // ★ 面板收起时不要刷新：`Icon` 回传在隐藏态刻意不填缓存（关板归零），
            // 若这里仍 `refresh_panel`，懒加载会立刻把同一条图标任务重新投出去，
            // 形成“投递 → 回传 → 再投递”的空转（实测两线程吃满 1.5 个核）。
            // 重新开板时 `show_panel` 会自己刷新一次，不丢内容。
            if got && PANEL_VISIBLE.load(Ordering::Relaxed) {
                mgr.refresh_panel();
            }
        }
    }
}

/// Win32 错误码 1410：窗口类已存在（重注一次是幂等的，不算失败）。
pub(crate) const ERROR_CLASS_ALREADY_EXISTS: u32 = 1410;

/// 注册窗口类；返回"这个类现在**可用**吗"。
///
/// ★★ 老代码是 `let _ = register_class(..)` —— 失败被彻底吞掉，紧接着的
/// `CreateWindowExW` 必报 1407「找不到窗口类」，再被 `.expect` 打成 panic，
/// 后台线程死掉 → `CMD_HWND` 永不设置 → 主线程死等 → 进程变成没有托盘的僵尸
/// （实测）。所以这里**必须出声**，并把结论交回调用方决定降级。
/// ★ 1410「类已存在」不算失败：类是幂等的，重注一次无副作用。
pub(crate) unsafe fn register_class(
    name: &str,
    wndproc: unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT,
    hinst: HINSTANCE,
) -> bool {
    // ★★★ 类名缓冲**必须**先绑到局部变量（根因修复）。
    //
    // `wide(name)` 返回的是一个临时 `Vec<u16>`。把它直接写进 struct literal 里的话，
    // 它在 `let wc = ...;` 这条语句结束的**分号处**就被 drop 了，下一句
    // `RegisterClassExW(&wc)` 拿到的是一块**已释放**的堆地址。因为这里用的是
    // `.as_ptr()`（裸指针，不产生借用），借用检查器**看不见**它，编译静默通过。
    //
    // 后果链条（与 23:11:51 的现场逐字对应）：类被注成一个乱码名字
    // （或注册失败）→ `CreateWindowExW("CurSeenClipPanel")` 报 1407「找不到窗口类」
    // → `.expect()` panic → clip-cmd 线程死 → `CMD_HWND` 永不置位 → 主线程
    // `ensure_started()` 死等 → 进程活着、托盘出不来、单实例互斥被占 ⇒ **僵尸**。
    //
    // ★ 时好时坏也解释得通：堆刚 free 时字节通常还在，侥幸能用；被复用时才暴露。
    let name_w = wide(name);
    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        // ★ 不用 `CS_HREDRAW | CS_VREDRAW`：这两个 class style 会在**任何**尺寸变化时
        // 强制整客户区重画一次；本模块每次 `SetWindowPos` 后都自己 `refresh_panel`，
        // 那份"自动重画"是白付的，收起/展开（高度变化）时它会先闪一下旧高度的残影。
        // ★ 要 `CS_DBLCLKS`：双击粘贴模式靠 `WM_LBUTTONDBLCLK` 触发粘贴。
        // 命令窗共用本类，多收一条 DBLCLK 无害（没人处理它）。
        style: WNDCLASS_STYLES(CS_DBLCLKS.0),
        lpfnWndProc: Some(wndproc),
        hInstance: hinst,
        lpszClassName: PCWSTR(name_w.as_ptr()),
        ..Default::default()
    };
    // ★ 注意返回值是 **ATOM（u16）不是 Result**：0 才是失败，失败原因要自己问
    // `GetLastError`（windows crate 这个绑定不做转换）。
    if RegisterClassExW(&wc) != 0 {
        return true;
    }
    let err = GetLastError().0;
    if err == ERROR_CLASS_ALREADY_EXISTS {
        true
    } else {
        log::error!("剪贴板: 窗口类 {name} 注册失败，GetLastError={err}");
        false
    }
}
