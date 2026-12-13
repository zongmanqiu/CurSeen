use std::cell::RefCell;
use std::rc::Rc;

use windui::anim::request_repaint;
use windui::core::EventCtx;

use crate::app::hotkeys;
use crate::core::events::InputEvent;
use crate::core::geometry::Point;
use crate::platform::display::ScreenRect;
use crate::runtime::Runtime;

// 兄弟子模块同属本模块命名空间，glob 互引（未用不告警）。
use super::eventloop::*;
use super::*;

/// 文字输入窗的尺寸（逻辑像素）。
///
/// ★ 紧凑卡片（两轮打磨）：第一轮 400×128 收窄到 360×92；第二轮
/// 用户要求 Enter 换行 + 按钮-only 的退出方式（Esc 太容易连击误退整个画板），
/// 输入区升为多行（高度 72 ≈ 三行）、底部一排「取消 / 确定」按钮。
/// ★ 高度按内容实算：padding 12×2 + 输入 72 + spacing 8 + 按钮行 ≈32 = 136，
/// 取 138（±2 余量）。写大了余量全堆在底部——上一版 156 时按钮离下边
/// 多出一条明显的空带，就是这个原因。
pub(crate) const TEXT_BOX_W: i32 = 360;
pub(crate) const TEXT_BOX_H: i32 = 138;

/// 文字输入窗的落点：**落笔点的右下方**，再钳进虚拟桌面内。
///
/// 不做屏幕居中：双屏合计 3840 宽时屏幕中心离用户刚点的那一点可能有一整屏远，
/// 输入框"从别处冒出来"会让人找不到。落在手边才跟得上手指。
///
/// 单位为物理像素，与 `Window::position` 同一坐标系（虚拟桌面，副屏在左时 x 为负）。
pub(crate) fn text_box_pos(anchor: Point, screen: ScreenRect, w: i32, h: i32) -> (i32, i32) {
    // 落点右下偏一点：不要压住用户刚点的地方，也避开光标本身。
    let x = anchor.x as i32 + 12;
    let y = anchor.y as i32 + 12;

    // 右/下越界时回退到落点的左/上方（`screen` 是整块虚拟桌面，含负原点）。
    let max_x = screen.x.saturating_add(screen.w).saturating_sub(w);
    let max_y = screen.y.saturating_add(screen.h).saturating_sub(h);
    let x = x.min(max_x).max(screen.x);
    let y = y.min(max_y).max(screen.y);
    (x, y)
}

/// 文字工具的落点已定 → 开一个小的输入窗。
///
/// 边沿触发：`take_text_request` 取过一次就不再给，所以这里可以挂在每条 UI 消息之后。
///
/// 必须是**真窗口**而不是画在覆盖层里：覆盖层是 `WS_EX_TOOLWINDOW` 的穿透窗，拿不到键盘
/// 焦点，也就没有 IME——中文标注就写不出来。Python 1.0.0 用的是同一个思路
/// （`QInputDialog.getText`）。
pub(crate) fn open_text_input(ctx: &mut EventCtx, rt: &Rc<RefCell<Runtime>>) {
    // ★ 单实例硬门（用户口径："文本框只能出现 1 个，多次点击无效"）。
    // 挂起守卫（`DrawingModule::suspended`）在正常时序下已经拦住了窗口开着期间的
    // 点击，但它是"每帧开头才对账"的软门——消息批处理、窗口开关与帧交界的竞态
    // 里仍可能漏进一条落笔请求。这里在 UI 层再立一道**硬门**：窗口还开着，任何
    // 新请求（新落笔 / 再编辑）一律取走即弃，绝不重入 `open_window`。两道门
    // 判据同源（都读 `text_window_open`），谁先到谁生效，行为一致。
    if rt.borrow().text_window_open() {
        // 先 take 再判（两次 borrow_mut 不能写在同一条件里：RefCell 重入，
        // 见本文件 `pin_req` 处的同一条纪律）。
        let stale_new = rt.borrow_mut().drawing.take_text_request();
        let stale_edit = rt.borrow_mut().drawing.take_text_edit_request();
        if stale_new.is_some() || stale_edit.is_some() {
            log::info!("文字输入窗已开着：丢弃迟到的文字请求（多次点击无效）");
        }
        return;
    }

    // ★ 两种请求先到先得：新文字（落笔锚点）或再编辑（条目下标 + 旧文字预填）。
    // 再编辑由双击已有文字触发（见 `DrawingController::begin_stroke` 的 Text 分支）。
    let new_anchor = rt.borrow_mut().drawing.take_text_request();
    let edit = if new_anchor.is_none() {
        rt.borrow_mut().drawing.take_text_edit_request()
    } else {
        None
    };
    let Some((anchor, initial, editing)) = (match (new_anchor, edit) {
        (Some(a), _) => Some((a, String::new(), None)),
        (None, Some(e)) => Some((e.anchor, e.text, Some(e.idx))),
        (None, None) => None,
    }) else {
        return;
    };

    // `Window::position` 用物理像素，但 TEXT_BOX_W/H 是逻辑 dp；钳制前按落点所在
    // 显示器 DPI 换算，否则高缩放下右/下缘会超出屏幕。
    let screen = rt.borrow().screen;
    let dpi = crate::platform::display::dpi_scale_at(anchor.x as i32, anchor.y as i32);
    let phys_w = (TEXT_BOX_W as f32 * dpi).round() as i32;
    let phys_h = (TEXT_BOX_H as f32 * dpi).round() as i32;
    let (bx, by) = text_box_pos(anchor, screen, phys_w, phys_h);
    log::info!(
        "文字工具落点在 ({:.0},{:.0})，打开输入窗 @ ({bx},{by}) {}",
        anchor.x,
        anchor.y,
        if editing.is_some() {
            "（再编辑）"
        } else {
            "（新文字）"
        }
    );

    let input = signal(initial);
    let rt_ok = rt.clone();
    let rt_close = rt.clone();

    // 先登记"输入窗开着"：标注输入随即挂起（键鼠一起），点按钮不会多出一笔。
    rt.borrow_mut().set_text_window_open(true);

    let editing_ok = editing;
    ctx.open_window(
        Window::new("标注文字", TEXT_BOX_W, TEXT_BOX_H)
            .single("drawing_text")
            .owned(true)
            .resizable(false)
            // ★ 无边框：这只是一个"落笔点旁边的小输入条"，系统标题栏（占 30+px 高、
            // 与面板风格完全脱节）是用户说"丑"的主要来源。关窗出口 = 底部两个按钮，
            // 不依赖标题栏的 X。
            .frameless(true)
            // ★★ **吞掉 Esc**（用户口径："输入框不能用 Esc 退出"）：
            // windui 的 Esc 兜底（未消费的 Escape → 关窗）会把这个输入窗关掉，
            // 而用户手快连按两下 Esc 时，第一下关窗、第二下就落到标注层——
            // `text_window_open` 已翻回 false，**整个画板被退出**。把 Esc 在窗口级
            // 消费掉（on_shortcut 先于 Esc 兜底，返回 true = 已处理），输入窗对
            // Esc 彻底无反应；退出只走「取消 / 确定」两个按钮。钩子侧仍会看到
            // Esc，但标注层有 `!text_window_open` 守卫，窗口开着时它不认 Esc。
            .on_shortcut(|_ctx, ev| ev.key == windui::event::Key::Escape)
            .position(bx, by)
            .bg(to_color(crate::ui::tokens::BG))
            .on_close_request(move |_ctx| {
                // 关窗 = 这次文字作废（空串提交、Esc、点标题栏 X 都走这里）。已经落过笔的
                // 那条路径在 `commit_text` 里已经把待落点取走了，这里的 `cancel_text`
                // 于是是空操作——不必分辨是哪条路。再编辑同理：cancel 不改原文。
                rt_close.borrow_mut().set_text_window_open(false);
                rt_close.borrow_mut().drawing.controller_mut().cancel_text();
                rt_close
                    .borrow_mut()
                    .drawing
                    .controller_mut()
                    .cancel_text_edit();
                // 立刻让覆盖层重画一次——落笔要**当场看见**那段文字（否则要等用户下次动
                // 鼠标，而此刻他手在键盘上），取消要把插入符/高亮框抹掉。两条路都需要它。
                request_repaint();
                true
            })
            .content(move || {
                let is_edit = editing_ok.is_some();
                Element::col()
                    .fill()
                    .padding(12)
                    .spacing(8)
                    .child(
                        // ★ 多行：Enter 插入换行（windui multiline 语义），不再"回车即提交"
                        // ——提交只走下面的「确定」按钮，换行与提交从此不打架。
                        // ★ 输入框必须显式撑满：windui 的 TextInput::measure 恒返回
                        // 固定宽 160px（0.35 归档 inputs.rs:2309），不继承父容器——不加
                        // width_match 它就是窄窄一条贴在左上，窗口右侧全空。
                        Element::text_input(
                            input,
                            if is_edit {
                                "修改文字"
                            } else {
                                "输入文字"
                            },
                        )
                        .multiline()
                        .width_match()
                        .height(72)
                        .autofocus_select_all()
                        .font_size(crate::ui::tokens::FONT_MD),
                    )
                    .child(
                        // ★ 按钮行底部靠右打包（`.align(End)` 把整行钉到行尾），
                        // 行内「确定」在左、「取消」在右（用户口径）。
                        Element::row()
                            .spacing(8)
                            .align(windui::prelude::Align::End)
                            .child(Element::button("确定").on_click(move |ctx| {
                                // 空串由 `commit_text` / `commit_text_edit` 自己判为取消
                                // （返回 false，不留痕迹 / 保留原文）。
                                let mut ok = rt_ok.borrow_mut();
                                if let Some(idx) = editing_ok {
                                    ok.drawing
                                        .controller_mut()
                                        .commit_text_edit(idx, &input.get());
                                } else {
                                    ok.drawing.controller_mut().commit_text(&input.get());
                                }
                                drop(ok);
                                ctx.request_close();
                            }))
                            .child(Element::button("取消").neutral().on_click(|ctx| {
                                // 关窗即可：`on_close_request` 统一做取消收尾。
                                ctx.request_close();
                            })),
                    )
            }),
    );
}

/// 这次按键是否命中面板快捷键。
///
/// ★ 长按自动重复（`repeated=true`）不算命中：面板快捷键是 **toggle**，按住不放会
/// 被系统连发成几十条 `KeyDown`，那等于面板疯狂开合。与截图 / 标注等 toggle 键
/// 同一纪律（见 `Runtime::is_action_hotkey`）。
pub(crate) fn panel_hotkey_hit(rt: &Rc<RefCell<Runtime>>, ev: &InputEvent) -> bool {
    let InputEvent::KeyDown {
        key,
        mods,
        repeated,
        ..
    } = ev
    else {
        return false;
    };
    if *repeated {
        return false;
    }
    let spec = hotkeys::panel_hotkey(&rt.borrow().config).to_string();
    !spec.is_empty() && hotkeys::matches(&spec, *key, *mods)
}

/// 面板快捷键的动作：**关着就开、开着就收**（见调用点的说明）。
pub(crate) fn toggle_panel(ctx: &mut EventCtx, rt: &Rc<RefCell<Runtime>>) {
    if rt.borrow().panel_open() {
        log::info!("面板快捷键：收起控制面板");
        crate::platform::win_util::post_close_by_title(crate::ui::panel::TITLE);
    } else {
        open_panel(ctx, rt);
    }
}
