use crate::core::image::RgbaBitmap;
use std::cell::RefCell;
use std::rc::Rc;
use windui::render::image::Image as WImage;

// 兄弟子模块同属 pin 命名空间，glob 互引（未用不告警）。
use super::geom::*;
use super::*;

/// 存 PNG：「另存为」与 Ctrl+S **共用这一条**（语义收敛的落点）。
///
/// 只管"给一张位图 → 对话框 → 落盘"，像素由调用方交进来。线程边界因此只有一处要说清：
/// 画布像素只能从 [`current_bitmap`]（`thread_local` 登记表）取，而 windui 的
/// `defer_blocking` 排的闭包**同样在 UI 线程**跑（走 `DispatchResult::dialog`，不是新线程），
/// 所以两条入口都在本线程，不需要把图搬过线程。
pub fn save_bitmap_png(seq: u32, bmp: &RgbaBitmap) {
    let Some(path) = crate::platform::file_dialog::save_png(&format!("CurSeen_贴图_{seq}"))
    else {
        log::info!("另存为：用户在对话框里取消");
        return;
    };
    // 复用截图保存链（`bitmap_to_shot` + `save_png`）；α 原样带过去，不刷成实心。
    let Some(shot) = crate::core::backdrop::bitmap_to_shot(bmp) else {
        log::warn!("另存为：位图无法转回帧格式");
        return;
    };
    match crate::platform::screenshot::save_png(&shot, &path) {
        Ok(()) => log::info!("贴图 #{seq} 已另存为 {}", path.display()),
        Err(e) => log::warn!("贴图 #{seq} 另存为失败: {e}"),
    }
}

/// 存**画面上那一张**（旋转 / 镜像 / 脚本回写都算数）。UI 线程调。
///
/// 画布已经不在了（那张窗刚关）才退回 `fallback`——那是 Ctrl+S 那条路上唯一可能的兜底，
/// 且一定记一条日志：**静默把用户看到的内容换成别的**比失败更坏。右键菜单那条入口画布必然
/// 在（菜单就挂在那扇窗上），所以传 `None`：真取不到就如实报"存不了"，不拿出厂图冒充。
pub fn save_view_png(seq: u32, fallback: Option<&RgbaBitmap>) {
    let live = current_bitmap(seq);
    let src = match live.as_ref().or(fallback) {
        Some(s) => s,
        None => {
            log::warn!("另存为：#{seq} 既没有画布也没有出厂图，存不了");
            return;
        }
    };
    if live.is_none() {
        log::warn!("另存为：#{seq} 的画布已经不在了，存出厂那一份");
    }
    save_bitmap_png(seq, src);
}

/// 套用一次几何变换（旋转 / 镜像）到当前位图，并重建渲染对象、同步窗口尺寸。
///
/// 旋转会把宽高互换，所以变换后窗口必须跟着重设（保持左上角不动、缩放百分比不变）。
/// 全程在 `defer_blocking` 任务里跑——同步 `SetWindowPos` 派发的 `WM_SIZE` 不会再撞上
/// 活动的事件回调。变换是**原地生效**（不新贴一张）：`bitmap` 替换成新图、`img` 重建，
/// 窗口尺寸按新图 × 当前百分比重新计算。
pub(super) fn transform_pin(rc: &Rc<RefCell<PinCanvas>>, f: impl FnOnce(RgbaBitmap) -> RgbaBitmap) {
    let new_bmp = f((*rc.borrow().bitmap).clone());
    set_canvas_bitmap(rc, new_bmp);
}

/// **换掉一张贴图的像素**——右键「旋转 / 镜像」与脚本 `ext:set_image` 共用这一条缝。
///
/// 顺序照 [`transform_pin`] 原本的形状，一处都不许省：
/// 1. 先重建渲染对象（`img` 与 `bitmap` 必须是同一份像素，漏了就拉伸）；
/// 2. 新窗口尺寸 = 新图 × 当前缩放 + 2×`FRAME`（左上角不动）；
/// 3. **写完画布状态、释放可变借用，再动窗口**——`SetWindowPos` 会同步重入本窗的 paint，
/// 还持着 `borrow_mut` 就是 `RefCell already mutably borrowed` → panic 整进程崩
/// （用户实测：右键旋转必崩，见下方两段式借用注释）；
/// 4. 踢一次全局重排。
///
/// 返回 `false` = 渲染对象没建起来（像素为 0 或后端拒绝），此时**什么都不改**。
/// 一张位图以 `pct` 缩放显示时，贴图窗**外框**该是多大。
///
/// 单独抽出来是为了能被单测钉住：换图（旋转、脚本回写）最容易坏的就是这一步——
/// 算小了露黑边、算大了留空白，而两者都没有报错，只有眼睛看得见。
pub(super) fn window_size_for_bitmap(iw: u32, ih: u32, pct: u32) -> (i32, i32) {
    let (iw2, ih2) = zoomed_size(iw, ih, pct);
    (iw2 + 2 * FRAME, ih2 + 2 * FRAME)
}

pub(super) fn set_canvas_bitmap(rc: &Rc<RefCell<PinCanvas>>, new_bmp: RgbaBitmap) -> bool {
    let (hwnd, dpi, pct) = {
        let c = rc.borrow();
        (c.own_hwnd(), c.dpi, c.pct.get())
    };
    let Ok(new_img) = WImage::from_rgba(new_bmp.w, new_bmp.h, &new_bmp.rgba) else {
        log::warn!(
            "贴图换图：重建渲染对象失败（尺寸 {}×{}）",
            new_bmp.w,
            new_bmp.h
        );
        return false;
    };
    let (iw, ih) = (new_bmp.w, new_bmp.h);
    // 窗口 = 图片 + 2×FRAME 描边；只取尺寸（位置保持左上角不动）。
    let (nw, nh) = window_size_for_bitmap(iw, ih, pct);
    {
        let mut c = rc.borrow_mut();
        c.bitmap = Rc::new(new_bmp);
        c.img = new_img;
        // 换图后重新判定"要不要让 DWM 切圆角"（旋转保留角透明，脚本回写可能换成方图）。
        c.corner.set(false);
        c.target_size.set(Some((
            ((nw as f32 / dpi).round() as i32).max(1),
            ((nh as f32 / dpi).round() as i32).max(1),
        )));
    }
    // ★ 尺寸必须移出上面的 `borrow_mut` 块再改：`SetWindowPos` 会**同步**重入本窗的
    // paint（WM_SIZE → measure → `rc.borrow()`）。若此刻还持着可变借用，就是
    // `RefCell already mutably borrowed` → panic(abort) 整进程崩溃（用户实测：右键
    // 旋转/镜像必崩）。先写完画布状态、释放借用，再动窗口，两段式借用。
    if hwnd != 0 {
        // 保持左上角不动，只换尺寸（旋转换宽高）。
        if let Some((wx, wy, _, _)) = crate::platform::win_util::window_rect_hwnd(hwnd) {
            crate::platform::win_util::set_window_rect_hwnd(hwnd, wx, wy, nw, nh);
        }
    }
    windui::anim::request_relayout();
    true
}

/// UI 线程侧执行一次脚本回写。`Err` 里是给人看的原因（调用方原样回给脚本线程）。
pub fn apply_script_image(hwnd: isize, bitmap: RgbaBitmap) -> Result<(), String> {
    if hwnd == 0 {
        return Err("这一项要在贴图上右键触发：没有指定的那张贴图".to_string());
    }
    // ★ "必须在 UI 线程"这条不需要单独判据：登记表是线程局部的，站错线程只会查不到条目，
    // 自然落到下面那句"找不到那张贴图"。再立一套线程 id 比对，只会有一天两把尺子各说一遍。
    let rc = pin_by_hwnd(hwnd).ok_or_else(|| "找不到那张贴图（可能已经关掉了）".to_string())?;
    if set_canvas_bitmap(&rc, bitmap) {
        Ok(())
    } else {
        Err("换图失败：渲染对象没建起来（像素尺寸为 0 或后端拒绝）".to_string())
    }
}

/// 那张贴图**此刻**的像素（旋转 / 镜像 / 脚本回写之后的样子）。`None` = 那张窗已经不在了。
///
/// 给 Ctrl+S 用：它存的就是"用户屏幕上看到的那一张"，与右键「另存为」同一语义。
pub fn current_bitmap(seq: u32) -> Option<RgbaBitmap> {
    pin_by_seq(seq).map(|rc| (*rc.borrow().bitmap).clone())
}

/// 那张贴图此刻的窗口句柄（0 / 查不到 ⇒ `None`）。
///
/// 给热键触发的脚本用：脚本拿到 `ctx.hwnd` 才能把结果**回写到被处理的那一张**。
pub fn current_hwnd(seq: u32) -> Option<isize> {
    pin_by_seq(seq)
        .map(|rc| rc.borrow().own_hwnd())
        .filter(|h| *h != 0)
}

/// 这张贴图与"钉进来那一刻"是否已经不同（决定「恢复原图」要不要出现在菜单里）。
pub(super) fn bitmap_differs(a: &RgbaBitmap, b: &RgbaBitmap) -> bool {
    a.w != b.w || a.h != b.h || a.rgba != b.rgba
}

/// 这张贴图与出厂那份不同吗？（决定「恢复原图」出不出现在菜单里）
///
/// 两段式：先把出厂那份**取成 owned**（`pin_content` 返回克隆），再碰画布。把
/// `rc.borrow().rt.borrow()` 写进 `match` 的 scrutinee 会让这两层借用活到整个 match 体，
/// 臂内再 `borrow()` 就是 panic——门禁 `no_refcell_borrow_in_a_let_chain_scrutinee` 拦的正是这个形状。
pub(super) fn pin_was_transformed(rc: &Rc<RefCell<PinCanvas>>, seq: u32) -> bool {
    let orig = rc.borrow().rt.borrow().pin_content(seq);
    let cur = rc.borrow().bitmap.clone();
    match orig {
        Some(orig) => bitmap_differs(&cur, orig.bitmap()),
        // 记账里已经没有出厂内容 ⇒ 宁可让这一项出现，也别悄悄不可用。
        None => true,
    }
}

/// 把像素换回**钉进来那一刻那张**。与旋转 / 脚本回写共用 [`set_canvas_bitmap`]，所以窗口
/// 尺寸重算、两段式借用、重排提示都不另立规矩。已经是原图就直接返回（幂等，不闪一下）。
pub(super) fn restore_pin_original(rc: &Rc<RefCell<PinCanvas>>, seq: u32) {
    if !pin_was_transformed(rc, seq) {
        return;
    }
    let Some(orig) = rc.borrow().rt.borrow().pin_content(seq) else {
        log::warn!("恢复原图：#{seq} 的出厂内容已经不在了");
        return;
    };
    // `bitmap()` 是 `&Rc<RgbaBitmap>`：先剥 `&` 再剥 `Rc`，否则 `.clone()` 复制的是引用。
    let target = (**orig.bitmap()).clone();
    set_canvas_bitmap(rc, target);
}

/// 设置整窗透明度（右键子菜单项 / 兜底入口）。
pub(super) fn set_pin_alpha(rc: &Rc<RefCell<PinCanvas>>, pct: u8) {
    let (hwnd, p) = (rc.borrow().own_hwnd(), pct.clamp(ALPHA_MIN, ALPHA_MAX));
    rc.borrow().alpha_pct.set(p);
    if hwnd != 0 {
        crate::platform::win_util::set_window_alpha(hwnd, pct_to_alpha(p));
    }
}

/// 从「脚本」子菜单选中脚本 `id`，把当前贴图 + 该脚本的参数脱手给后台执行器跑。
/// 全程不碰 UI 线程（脚本可能阻塞 HTTP 60s），结果由执行器线程自己弹框。
pub(super) fn run_lua_ext(rc: &Rc<RefCell<PinCanvas>>, id: &str) {
    let (bmp, hwnd) = (rc.borrow().bitmap.clone(), rc.borrow().own_hwnd());
    // 回写靠 [`pin_by_hwnd`] 找回画布；登记在建窗时（见 `open` 里的 `register_pin`）而不是
    // 这里——否则只有"跑过一次脚本的贴图"才回写得动，而 Ctrl+S /「恢复原图」用的是同一张表。
    let ext_dir = rc.borrow().rt.borrow().lua_ext_dir().to_path_buf();
    let params = rc.borrow().rt.borrow().lua_ext_params(id);
    crate::scripting::ext_runner::run_ext_detached(
        &ext_dir,
        id,
        &params,
        Some(crate::scripting::ext_runner::ExtInput {
            image: (*bmp).clone(),
            hwnd: hwnd as usize,
        }),
    );
}
