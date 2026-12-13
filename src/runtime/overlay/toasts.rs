use std::cell::RefCell;
use std::rc::Rc;

use windui::core::EventCtx;

use crate::platform::display::ScreenRect;
use crate::runtime::Runtime;

// 兄弟子模块同属本模块命名空间，glob 互引（未用不告警）。
use super::*;

/// 录制成功提示窗的尺寸（逻辑像素）。
pub(crate) const REC_TOAST_W: i32 = 400;
pub(crate) const REC_TOAST_H: i32 = 150;
/// 提示窗内容区的内边距（`Element::col().padding(14)`，四边同值）。
pub(crate) const REC_TOAST_PAD: i32 = 14;
/// 内容区可用文字宽（逻辑 px）= 窗宽 − 左右内边距 = 372。
///
/// ★ windui 的文本**不换行**、超宽即溢出，而这个窗是固定 400×150 且不可缩放，所以
/// 文件名与目录只能**按这个预算截断**（[`rec_toast_elide`]）。★ 不要试图靠缩小字号
/// 去"挤"：一条 40–60 字符的绝对路径按 14px 排要 400+px、按 12px 排也要 340+px，
/// 缩字号只是让溢出来得晚一点，并没有真正解决。
pub(crate) const REC_TOAST_TEXT_W: f32 = (REC_TOAST_W - REC_TOAST_PAD * 2) as f32;
/// 「保存位置：」前缀。★ 单独量它、路径只在**剩下的**预算里截断：截断是保尾部的，
/// 把前缀和路径拼成一行再截会把这个前缀切掉。
pub(crate) const REC_TOAST_FOLDER_LABEL: &str = "保存位置：";
/// 提示窗底边与任务栏顶边之间留的空隙（物理像素）：确保**绝不**遮挡任务栏。
pub(crate) const TASKBAR_MARGIN: i32 = 8;

/// 取主显示器的工作区（`rcWork`，已排除任务栏）与其 DPI 缩放比。
///
/// 用 `GetMonitorInfo` 的 `rcWork` 而不是 `SPI_GETWORKAREA`：前者是「按显示器」的、
/// 能正确反映任务栏所在那块屏的工作区；`SPI_GETWORKAREA` 在多屏/自动隐藏任务栏等配置下
/// 偶发返回全屏（任务栏被算进工作区），导致提示窗底边压到任务栏上。
/// 返回 `(工作区矩形, dpi/96)`：矩形是物理像素、`Window::position` 直接吃物理像素，
/// 尺寸换算用同一块的 dpi 才不会出现「位置对、大小错」的错位。
pub(crate) fn primary_work_rect() -> (ScreenRect, f32) {
    use windows::Win32::Foundation::{HWND, RECT};
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTOPRIMARY,
    };
    use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_DEFAULT};
    unsafe {
        let mon = MonitorFromWindow(HWND(std::ptr::null_mut()), MONITOR_DEFAULTTOPRIMARY);
        if !mon.is_invalid() {
            let mut info = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if GetMonitorInfoW(mon, &mut info).as_bool() {
                let r: RECT = info.rcWork;
                let mut dx = 96u32;
                let mut dy = 96u32;
                let _ = GetDpiForMonitor(mon, MDT_DEFAULT, &mut dx, &mut dy);
                return (
                    ScreenRect {
                        x: r.left,
                        y: r.top,
                        w: r.right - r.left,
                        h: r.bottom - r.top,
                    },
                    dx as f32 / 96.0,
                );
            }
        }
    }
    // 极端兜底：取不到主屏信息就退回全工作区 + 1.0 缩放（逻辑=物理）。
    (crate::platform::display::work_area(), 1.0)
}

/// 打开录制成功提示窗：桌面右下角，显示文件名与保存位置，
/// 按提示窗的文字宽截断文件名/目录（保尾部，见 [`card::ellipsize`]）。
///
/// 字号统一走 `FONT_MD`（面板正文档）——**不为了塞下而降档**：窗是固定宽、文本不换行，
/// 长路径按 12px 一样会溢出，降档只是把溢出门槛推远，反而多出一档没人认领的字号。
pub(crate) fn rec_toast_elide(s: &str, budget: f32) -> String {
    crate::ui::card::ellipsize(s, budget, crate::ui::tokens::FONT_MD)
}

/// 提供「打开文件夹」（explorer /select 选中该文件）。
///
/// 用户口径：提示窗**不自动消失**，由用户手动关闭。每次产物使用独立 single key：
/// windui 的同 key 已存在时会丢弃新闭包，若共用 key，第二份录制仍显示/操作旧路径。
/// ★ 定位用 work_area（排除任务栏），窗口标题栏自带关闭按钮，不再额外加。
pub(crate) fn open_rec_toast(
    ctx: &mut EventCtx,
    rt: &Rc<RefCell<Runtime>>,
    path: std::path::PathBuf,
    _vs: ScreenRect,
    _dpi: f32,
) {
    // 用主显示器工作区（排除任务栏）定位；尺寸按该显示器 dpi 把逻辑 dp 换算回物理。
    let (wa, scale) = primary_work_rect();
    let phys_w = (REC_TOAST_W as f32 * scale) as i32;
    let phys_h = (REC_TOAST_H as f32 * scale) as i32;
    // 右边留 12px；底边留 `TASKBAR_MARGIN`(8px) 余量，窗口底边严格在任务栏上方、绝不遮挡。
    let x = wa.x + wa.w - phys_w - 12;
    let y = wa.y + wa.h - phys_h - TASKBAR_MARGIN;

    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let folder = path
        .parent()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    let open_path = path.clone();
    // 「裁剪」：直接打开**刚录这份产物**的裁剪窗，按扩展名路由（MP4 → 时间裁剪窗，
    // GIF → 裁剪窗）。 用户口径：按钮直接叫「裁剪」，且 GIF 也要有——
    // 之前 GIF 只能再按一次控件条上的剪刀（提示窗一关就没了入口）。
    let is_mp4 = path
        .extension()
        .map(|e| e.eq_ignore_ascii_case("mp4"))
        .unwrap_or(false);
    // ★ M4A 录音（#3）也有「裁剪」：按指定路径开时间裁剪窗（窗口对音频文件
    // 自适应：无预览画面，时间轴照常）。录音与录屏产物线分开，不吃 last_mp4。
    let is_m4a = path
        .extension()
        .map(|e| e.eq_ignore_ascii_case("m4a"))
        .unwrap_or(false);
    let rt_trim = rt.clone();
    let mut btns = Element::row()
        .padding_xy(0, 8)
        // ★ 两颗按钮之间留一档间距：贴在一起看着像一根 doubled 按钮（用户报）。
        .spacing(12)
        .child(Element::button("打开文件夹").on_click(move |_ctx| {
            // explorer /select：打开所在文件夹并选中文件。
            // spawn 不等待；失败只记日志（提示窗还在，用户可手动找）。
            if let Err(e) = std::process::Command::new("explorer")
                .arg(format!("/select,{}", open_path.display()))
                .spawn()
            {
                log::warn!("打开文件夹失败: {e}");
            }
        }));
    if is_m4a {
        let trim_path = path.clone();
        btns = btns.child(Element::button("裁剪").on_click(move |_ctx| {
            rt_trim
                .borrow_mut()
                .request_mp4_trim_path(trim_path.clone());
        }));
    } else if is_mp4 {
        let trim_path = path.clone();
        btns = btns.child(Element::button("裁剪").on_click(move |_ctx| {
            rt_trim
                .borrow_mut()
                .request_mp4_trim_from_toast(trim_path.clone());
        }));
    } else {
        // ★ GIF 与其它旧格式照旧直达 GIF 裁剪窗——不走 `request_gif_trim`
        // （它按 `sel_kind` 转发，可能被后来的选框改道）：提示窗对应的就是
        // 刚落盘的这份产物，按产物类型直达。
        let is_gif = path
            .extension()
            .map(|e| e.eq_ignore_ascii_case("gif"))
            .unwrap_or(false);
        if is_gif {
            let trim_path = path.clone();
            btns = btns.child(Element::button("裁剪").on_click(move |_ctx| {
                rt_trim
                    .borrow_mut()
                    .request_gif_trim_from_toast(trim_path.clone());
            }));
        }
    }
    log::info!("录制成功提示 @ ({x},{y})：{}", path.display());
    // ★ 窗宽固定、文本不换行 → 先按像素预算截断（字号仍用面板正文档，不降档）。
    let folder_budget = REC_TOAST_TEXT_W
        - crate::ui::card::text_width(REC_TOAST_FOLDER_LABEL, crate::ui::tokens::FONT_MD);
    let file_name = rec_toast_elide(&file_name, REC_TOAST_TEXT_W);
    let folder = rec_toast_elide(&folder, folder_budget);

    // 产物文件名含时间戳，足以区分不同录制；不要再做一次同步 metadata I/O。
    let toast_key = format!(
        "rec_toast_{}",
        path.file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "unknown".into())
    );
    ctx.open_window(
        Window::new("CurSeen 录制完成", REC_TOAST_W, REC_TOAST_H)
            .single(&toast_key)
            .resizable(false)
            .position(x, y)
            .bg(to_color(crate::ui::tokens::BG))
            .content(move || {
                Element::col()
                    .fill()
                    .padding(14)
                    .child(
                        Element::label("录制成功")
                            .font_size(crate::ui::tokens::FONT_MD)
                            .fg(to_color(crate::ui::tokens::TEXT)),
                    )
                    // ★ 下面两行的字号与面板完全一致（`FONT_MD`）：放不下的是路径长度，
                    // 不是字号——长度交给上面的 `rec_toast_elide` 按像素预算截断解决。
                    .child(
                        Element::label(file_name.clone())
                            .font_size(crate::ui::tokens::FONT_MD)
                            .fg(to_color(crate::ui::tokens::TEXT_SECONDARY))
                            .padding_xy(0, 4),
                    )
                    .child(
                        Element::label(format!("{REC_TOAST_FOLDER_LABEL}{folder}"))
                            .font_size(crate::ui::tokens::FONT_MD)
                            .fg(to_color(crate::ui::tokens::TEXT_SECONDARY)),
                    )
                    .child(btns)
            }),
    );
}

/// 把 `Runtime` 备好的那张图另存为 PNG（截图 / 屏幕标注的保存按钮）。
///
/// 必须在 UI 线程、且经 `ctx.defer_blocking` 跑：原生保存对话框自带消息泵、会阻塞到
/// 松开为止，从窗口过程或帧回调里直接调就是重入（与「浏览…」选图同一条纪律）。
pub(crate) fn save_shot_as(rt: &Rc<RefCell<Runtime>>) {
    // 先把要用的东西取出来、**立刻结束借用**：下面要弹对话框，它会抽消息、可能让覆盖层
    // 的窗口过程跑起来（那条路会再借一次同一份状态）。
    let Some((shot, name)) = rt.borrow_mut().take_pending_save_as() else {
        return;
    };
    let Some(path) = crate::platform::file_dialog::save_shot(&name, None, None) else {
        log::info!("另存为：用户在对话框里取消");
        return;
    };
    match crate::platform::screenshot::save_png(&shot, &path) {
        Ok(()) => {
            log::info!("截图已另存为 {}", path.display());
            // 浮字报**用户挑的那个路径**（默认位置那句写的是 temp\...，两者必须分得清）。
            rt.borrow_mut()
                .show_notify(&format!("已另存为　{}", path.display()));
        }
        Err(e) => {
            log::warn!("另存为失败: {e}");
            rt.borrow_mut().show_notify("另存为失败");
        }
    }
}

/// 把选中的贴图另存为 PNG（Ctrl+S）。**存的是屏幕上这一张**。
///
/// 必须在 UI 线程、且经 `ctx.defer_blocking` 跑：原生保存对话框自带消息泵、会阻塞到
/// 松开为止，从窗口过程或帧回调里直接调就是重入（与「浏览…」选图同一条纪律）。
/// `defer_blocking` 的闭包仍在 UI 线程执行，所以这里能读到画布的登记（`pin::PINS` 是
/// `thread_local`）——像素怎么取、兜底怎么记，全部收在 [`pin::save_view_png`] 一处，
/// 与右键「另存为」是同一份实现（同一个"保存"不许有两个含义，也不许有两份代码）。
pub(crate) fn save_pin_as(rt: &Rc<RefCell<Runtime>>, seq: u32) {
    let content = rt.borrow().pin_content(seq);
    match content {
        // `bitmap()` 是 `&Rc<RgbaBitmap>`：剥 `&` 再剥 `Rc` 才拿到出厂那份像素。
        Some(c) => crate::runtime::layer::pin::save_view_png(seq, Some(&**c.bitmap())),
        None => log::warn!("另存为：#{seq} 已不存在"),
    }
}
