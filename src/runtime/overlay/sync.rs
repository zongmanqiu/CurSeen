use std::cell::{Cell, RefCell};
use std::rc::Rc;

use windui::anim::request_repaint;
use windui::core::EventCtx;

use crate::runtime::layer::{self};
use crate::runtime::{Runtime, TrimKind, TrimRequest};

// 兄弟子模块同属本模块命名空间，glob 互引（未用不告警）。
use super::*;

/// 同步覆盖层的**鼠标穿透三态**（[`MouseMode`]）。
///
/// 判据（都在 `Runtime` 上，这里只做决策不重写逻辑）：
/// - [`GifRegion`](MouseMode::GifRegion)：`gif_interaction_enabled()` 且没有我们的
/// 独立顶层窗压在上面。优先级最高——录屏选区框内要穿透操作被录应用，而 8 手柄与
/// 边框带得收得到鼠标，只能靠 NCHITTEST 选点。
/// - [`Interactive`](MouseMode::Interactive)：`LayerSession::click_through` 判"关闭"
/// （标注 / 截图区域选择中），整窗收鼠标。
/// - [`Transparent`](MouseMode::Transparent)：其余一切，照旧置 `WS_EX_TRANSPARENT`。
///
/// 只在模式真正翻转时调一次 `ctx.set_click_through`（鼠标事件约 1000 条/秒，稳定态
/// 不碰平台 API）。进入 `GifRegion` 时补一次 `request_repaint`，保证这一帧边框已画出
/// （否则下一帧前用户看不到可拖的手柄）。
/// 三态决策的**纯函数**（可测）：给定 Runtime 状态，此刻覆盖层该是哪种鼠标模式。
///
/// 抽出来的理由：的"长截图就绪态拖不动"正是决策埋在 `sync_mouse_mode`
/// （要 `EventCtx`，测不了）里漏掉的——回归锁 `mouse_mode_covers_every_draggable_stream`
/// 直接钉住"每一条可拖流都必须落在 `GifRegion`"。
pub(crate) fn mouse_mode_for(rt: &Runtime) -> MouseMode {
    // ★ 合并判据（GIF 选框交互 **或** 长截图就绪态选框）：只认"此刻有可拖选区挂着"。
    // 实测翻车：只写 `gif_interaction_enabled()` 时，长截图就绪态落到
    // `Transparent`，窗口带着 `WS_EX_TRANSPARENT`——OS 把鼠标直接给下层窗口，
    // NCHITTEST 闭包**根本不会被问**，`zone_at_rt`/拖拽路由全成摆设（用户口径：
    // "选框结束后无法调整"）。与 GIF 的翻车是同一个病：门在窗口级穿透，
    // 不在事件路由。
    if rt.drag_interaction_enabled() {
        // ★ 不再叠 `!overlay_yields_to_our_windows()`。
        // 控制面板默认开机就开，若把"面板开着"挡在外面，NCHITTEST 永远
        // 收不到 → 手柄/边框悬停光标不变、也拖不动（实测翻车）。框内/框外
        // 的穿透本来就由 `on_nchit` 钩子逐点回 HTTRANSPARENT 保证，面板开不开不影响
        // "边框可拖 + 框内穿透"；录制中断由 `gif_interaction_enabled()` 里的
        // `!gif_armed()` 到位。
        MouseMode::GifRegion
    } else if !rt.layer().click_through(rt.overlay_yields_to_our_windows()) {
        // `LayerSession::click_through` 为 false = 标注 / 截图区域选择正占着鼠标。
        MouseMode::Interactive
    } else {
        MouseMode::Transparent
    }
}

pub(crate) fn sync_mouse_mode(
    ctx: &mut EventCtx,
    rt: &Rc<RefCell<Runtime>>,
    last: &Cell<MouseMode>,
) {
    let mode = mouse_mode_for(&rt.borrow());
    if last.get() == mode {
        return;
    }
    last.set(mode);
    // `GifRegion` 与 `Interactive` 都清 `WS_EX_TRANSPARENT`，让 NCHITTEST 能收到鼠标
    // （`Transparent` 置回去）。
    ctx.set_click_through(mode == MouseMode::Transparent);
    if mode == MouseMode::GifRegion {
        // 清白自若靠 `on_nchit` 选点（见 `eventloop.rs`）；这里只保证首帧把柄画出来。
        request_repaint();
    }
    log::info!(
        "覆盖层鼠标模式 → {:?}（{}）",
        mode,
        match mode {
            MouseMode::Transparent => "非叠层态或面板开着，鼠标照常操作下面的窗口",
            MouseMode::Interactive => "截图 / 标注中，鼠标归我们",
            MouseMode::GifRegion => "可拖选区交互（GIF 选框/长截图就绪）：边框可拖、框内穿透",
        }
    );
}

/// 按 `Runtime::gif_selection()` 同步 GIF 控件条窗口的生死。
///
/// # 为什么判据是"选框在不在"，而不是一条一次性的开窗请求
///
/// 控件条的**语义**就是"选框的附属物"：选框在，它才该在。用一次性请求会漏掉两种情形，
/// 两种都在的实测里出现过：
///
/// 1. 请求只在**有 UI 消息**时被读走，而确认选框那条路径（区域窗直接调
/// `Runtime::confirm_snap`）不产生 UI 消息 → 控件条有时不出现；
/// 2. `gif_sel` 被快捷键清掉时窗口不会跟着关 → 屏幕上留着一排**点了没反应**的按钮
/// （`toggle_gif_from_bar` 看到 `gif_sel` 为空就静默返回）。
///
/// 改成状态驱动之后，两个调用点（通道回调 + 250ms 对账）都只是"对账"，重复调用无副作用。
///
/// # 为什么关窗走 `WM_CLOSE` 而不是记 HWND
///
/// 窗口句柄只在 windui 的 UI 回调里可见，存不到 `Runtime` 里；`FindWindowW` 按标题查是
/// 这个项目里已经用了三处的既定做法（面板、贴图、提示窗）。
pub(crate) fn sync_gif_bar(
    ctx: &mut EventCtx,
    rt: &Rc<RefCell<Runtime>>,
    open_rec: &Cell<bool>,
    open_scroll: &Cell<bool>,
) {
    // ★ 两条流的控件条是**两个独立窗口**（双条共存，用户要求 GIF 选框与
    // 长截图选框可以同时挂着、各自的按钮条都要在）：各对各的账，一条的状态不影响
    // 另一条。窗口的开/关由各模式自己的标题寻址（`bar_title`）。

    // ── 录制条（GIF / 选区 MP4） ──
    let want_rec = rt.borrow().gif_selection().is_some();
    if want_rec != open_rec.get() {
        open_rec.set(want_rec);
        if want_rec {
            // ★ 先 drop 借用再开窗：开窗会再 `borrow_mut()`（Rust 2021 的经典坑，
            // 本项目已在 `pin_req` / `take_rec_toast` 两处踩过并写成注释）。
            layer::gif_bar::open(ctx, rt, layer::gif_bar::BarMode::Rec);
        } else {
            log::info!("GIF 控件条收起");
            crate::platform::win_util::post_close_by_title(layer::gif_bar::BAR_TITLE);
        }
    }

    // ── 长截图条 ──
    let want_scroll = rt.borrow().scroll_bar_selection().is_some();
    if want_scroll != open_scroll.get() {
        open_scroll.set(want_scroll);
        if want_scroll {
            layer::gif_bar::open(ctx, rt, layer::gif_bar::BarMode::Scroll);
        } else {
            log::info!("长截图控件条收起");
            crate::platform::win_util::post_close_by_title(layer::gif_bar::SCROLL_BAR_TITLE);
        }
    }
}

/// 控件条**拖动/缩放后**跟随选框（位置 + 宽度随选框），录制条与长截图条各自独立。
///
/// 控件条打开时按 `bar_rect` 定一次位，但选框之后还能被 8 点/边框拖动缩放 ——
/// windui 没有"父窗口几何变了就同步子窗"的机制，所以这个对账周期性地检查选区，
/// 条不在正确位置/尺寸就 `SetWindowPos` 追过去。
///
/// ★ 幂等：`bar_rect` 不变时一次 API 都不调（`FindWindowW` 也省了）。只在选框移动/
/// 缩放导致目标矩形变化时才发一次重定位。
pub fn sync_gif_bar_geometry(
    rt: &Rc<RefCell<Runtime>>,
    last_rec: &Cell<(i32, i32, i32, i32)>,
    last_scroll: &Cell<(i32, i32, i32, i32)>,
) {
    // ── 录制条 ──
    {
        let (target, vs) = {
            let r = rt.borrow();
            match r.gif_selection() {
                Some(sel) => (
                    Some(crate::runtime::layer::gif_bar::bar_rect(sel, r.screen)),
                    r.screen,
                ),
                None => (None, r.screen),
            }
        };
        sync_bar_geometry(target, vs, last_rec, layer::gif_bar::BAR_TITLE);
    }
    // ── 长截图条 ──
    {
        let (target, vs) = {
            let r = rt.borrow();
            let t = r.scroll_bar_selection().map(|(sel, _)| {
                crate::runtime::layer::gif_bar::bar_rect_for(
                    sel,
                    r.screen,
                    crate::runtime::layer::gif_bar::BarMode::Scroll,
                )
            });
            (t, r.screen)
        };
        sync_bar_geometry(target, vs, last_scroll, layer::gif_bar::SCROLL_BAR_TITLE);
    }
}

/// [`sync_gif_bar_geometry`] 的单条实现（目标矩形 + 上次矩形 + 窗口标题）。
pub(crate) fn sync_bar_geometry(
    target: Option<(i32, i32, i32, i32)>,
    vs: crate::core::geometry::ScreenRect,
    last: &Cell<(i32, i32, i32, i32)>,
    title: &str,
) {
    let Some((x, y, w, h)) = target else {
        // 选框没了（条正在收起）：作废上次的矩形，下次重开第一拍必然对齐。
        last.set((i32::MAX, i32::MAX, i32::MAX, i32::MAX));
        return;
    };
    if last.get() == (x, y, w, h) {
        return;
    }
    last.set((x, y, w, h));
    log::info!(
        "控件条跟随选框（{title}）→ 位置 ({},{}) 尺寸 {}×{}，屏 {}×{}",
        x,
        y,
        w,
        h,
        vs.w,
        vs.h
    );
    crate::platform::win_util::set_window_rect_by_title(title, x, y, w, h);
}

/// 打开裁剪窗：GIF 走 [`layer::gif_trim`]，MP4 走 [`layer::mp4_trim`]，按来意决定初始状态。
///
/// | 来意 | 初始状态 | 动不动 GIF 选框 |
/// |---|---|---|
/// | [`TrimRequest::Last`]（控件条/提示窗「裁剪」） | 载入刚录的那份 | **收掉**（仅 GIF） |
/// | [`TrimRequest::Blank`]（裁剪快捷键） | 空窗，等「打开…」 | 不动 |
///
/// 「收掉选框」的理由：裁剪的语义是"**这段录制结束了**，接下来是编辑"。留着那条蓝/红边框
/// 既没有意义（已经不在录了），又会和居中的裁剪窗在视觉上打架。想重录的用户再按一次 GIF
/// 快捷键即可 —— 那本来就是一个全新的选框。
///
/// 而裁剪快捷键**跟"刚录的那段"毫无关系**，收掉边框只会让用户莫名其妙地丢掉刚框好的区域。
///
/// ★ `close_gif_bar()` 会再 `borrow_mut()`（它还要推消息），所以这次借用必须先结束 ——
/// 与 `take_pin_request` / `take_rec_toast` 两处是同一个坑（Rust 2021 的 `if let`
/// 临时量活到语句末尾）。
pub(crate) fn open_gif_trim(ctx: &mut EventCtx, rt: &Rc<RefCell<Runtime>>, what: TrimRequest) {
    // `.single` 会丢弃“再开一份”的内容请求。已开着时不再构造一个新 core 并假装成功，
    // 而是明确告诉用户在现有窗口里打开目标文件；重复快捷键仍只聚焦旧窗、保留编辑进度。
    let (kind, explicit_path) = match &what {
        TrimRequest::Blank(k) => (*k, None),
        TrimRequest::Last(k) => (*k, None),
        TrimRequest::Path(k, p) => (*k, Some(p.clone())),
    };
    let already = rt.borrow().trim_kind_open(kind)
        || match kind {
            TrimKind::Gif => layer::gif_trim::window_exists(),
            TrimKind::Mp4 => layer::mp4_trim::window_exists(),
        };
    if already {
        if explicit_path.is_some() || matches!(what, TrimRequest::Last(_)) {
            rt.borrow_mut()
                .show_notify("裁剪窗已打开；请在该窗「打开…」中选择另一份文件");
        }
        rt.borrow_mut().note_gif_trim_opened();
        return;
    }
    // ★ 登记**必须挂在"窗真的开出来了"这一支上**。`last_gif` 读不出来（或那份文件坏掉）
    // 时 `open()` 返回 `false` 且**一个窗都没建** —— 那时登记就把状态置成了"开着"，
    // 于是覆盖层**永久**保持穿透、标注输入**永久**挂起（要等用户开一次再关一次裁剪窗
    // 才能恢复）。与 `close_gif_trim` 成对是这条纪律的全部内容。
    match what {
        TrimRequest::Blank(kind) => match kind {
            TrimKind::Gif => {
                layer::gif_trim::open_blank(ctx, rt);
                rt.borrow_mut().note_trim_opened(TrimKind::Gif);
            }
            TrimKind::Mp4 => {
                // `open_blank` 可能不开窗（没录过只提示），所以按返回值登记。
                if layer::mp4_trim::open_blank(ctx, rt) {
                    rt.borrow_mut().note_trim_opened(TrimKind::Mp4);
                }
            }
        },
        TrimRequest::Last(kind) => match kind {
            TrimKind::Gif => {
                let Some(path) = rt.borrow().last_gif() else {
                    return;
                };
                rt.borrow_mut().close_gif_bar();
                if layer::gif_trim::open(ctx, rt, path) {
                    rt.borrow_mut().note_trim_opened(TrimKind::Gif);
                } else {
                    rt.borrow_mut().show_notify("这个 GIF 打不开，无法裁剪");
                }
            }
            TrimKind::Mp4 => {
                let Some(path) = rt.borrow().last_mp4() else {
                    return;
                };
                // 与 GIF 同一条语义：从控件条剪刀进来 = "这段录完了，去编辑"，收掉选框。
                rt.borrow_mut().close_gif_bar();
                if layer::mp4_trim::open(ctx, rt, path) {
                    rt.borrow_mut().note_trim_opened(TrimKind::Mp4);
                } else {
                    rt.borrow_mut().show_notify("这个 MP4 打不开，无法裁剪");
                }
            }
        },
        TrimRequest::Path(kind, path) => match kind {
            // 「打开」对话框选出来的明确文件：直接开，不碰 `last_*` 也不动选框
            // （快捷键这条路跟"刚录的那段"毫无关系）。
            TrimKind::Gif => {
                if layer::gif_trim::open(ctx, rt, path) {
                    rt.borrow_mut().note_trim_opened(TrimKind::Gif);
                } else {
                    rt.borrow_mut().show_notify("这个 GIF 打不开，无法裁剪");
                }
            }
            TrimKind::Mp4 => {
                if layer::mp4_trim::open(ctx, rt, path) {
                    rt.borrow_mut().note_trim_opened(TrimKind::Mp4);
                } else {
                    rt.borrow_mut().show_notify("这个 MP4 打不开，无法裁剪");
                }
            }
        },
    }
}
