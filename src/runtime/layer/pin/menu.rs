// 本文件由 从 pin.rs 纯移动拆出（零行为改动）；共享状态与对外 API 留在 `mod.rs`。
use std::cell::RefCell;
use std::rc::Rc;

// 兄弟子模块同属 pin 命名空间，glob 互引（未用不告警）。
use super::save::*;
use super::*;

/// 菜单文字的"显示列"数：ASCII 算半列，其余（汉字 / `°` / `…`）算整列。
///
/// 只服务 [`est_menu_width`] 的宽度估算，精度要求是"宁大勿小"而不是逐像素。
pub(super) fn label_cols(s: &str) -> usize {
    s.chars().map(|c| if c.is_ascii() { 1 } else { 2 }).sum()
}

/// 菜单宽度的**宁大勿小**估算（物理像素）。
///
/// 96dpi 下菜单字体（Segoe UI 9pt）每列约 8px，取 9 留余量；勾选槽 + 左右边距 +
/// 子菜单箭头约 56px。估算偏高只会让菜单离屏幕右缘更远一点（无害），偏低则防不住
/// 子菜单左翻盖住父菜单（见 [`anchor_x_with_submenu_room`]）。
pub(super) fn est_menu_width(max_cols: usize, dpi: f32) -> i32 {
    ((max_cols as f32 * 9.0 + 56.0) * dpi.max(1.0)) as i32
}

/// 右键菜单锚点 x 的留白钳位（纯函数）。
///
/// Windows 的规矩：子菜单在右侧放不下时会**向左翻转、盖住父菜单**（系统标准行为，
/// 但观感上"新菜单挡住老菜单"是错的——2026-09-26 用户口径）。原生 `TrackPopupMenu`
/// 不给子菜单定位的口子，唯一能做的是把**锚点**往屏内挪：保证「根菜单右缘 + 最宽
/// 子菜单」整个留在落点显示器的工作区内——子菜单有地方向右展开，就不会左翻。
///
/// 返回值恒在 `[wa_x, wa_x + wa_w - root_w - sub_w]` 内（屏幕窄到放不下时退到 `wa_x`）。
pub(super) fn anchor_x_with_submenu_room(
    x: i32,
    root_w: i32,
    sub_w: i32,
    wa_x: i32,
    wa_w: i32,
) -> i32 {
    let limit = wa_x + wa_w - root_w - sub_w;
    if limit < wa_x {
        return wa_x;
    }
    x.min(limit).max(wa_x)
}

/// 「脚本」子菜单要挂的行：`(命令号, 文本, 是否置灰)`。
///
/// 抽成纯函数是为了能把"恒挂载 + 没脚本就留空"钉在单测里——这类菜单 bug 只能看见、
/// 摸不到，靠手点验一轮就丢。
/// ★ 子菜单本身由调用方恒挂载，**这里永不使用"（脚本数 > 0）才加子菜单"的写法**：
///   入口跟着配置漂移，用户会以为功能坏了。
pub(super) fn lua_submenu_rows(items: &[(String, String)]) -> Vec<(i32, String, bool)> {
    if items.is_empty() {
        return vec![(0, LUA_SUB_EMPTY_HINT.to_string(), true)];
    }
    items
        .iter()
        .enumerate()
        .map(|(idx, (_id, text))| (CMD_LUA_MENU_BASE + idx as i32, text.clone(), false))
        .collect()
}

/// 弹出贴图右键菜单并分发所选命令。`x`/`y` 为光标屏幕坐标（物理像素）。
///
/// 菜单项与命令 ID 的对应见头部 [`CMD_*`] 常量。菜单用 `TrackPopupMenu` 同步弹出
/// （`TPM_RETURNCMD`），用户点选后返回命令号，再按命令分发。菜单用 `isize` 句柄传递，
/// 用完 `DestroyMenu` 释放（弹出子菜单随父菜单一并销毁，不单独释放）。
pub(super) fn show_context_menu(rc: &Rc<RefCell<PinCanvas>>, x: i32, y: i32) {
    let seq = rc.borrow().seq;
    let hwnd = rc.borrow().own_hwnd();
    // 菜单打开时读一遍锁定态：决定「锁定图片」是否打勾。
    let locked = rc.borrow().rt.borrow().pin_locked(seq);

    let menu = crate::platform::win_util::menu_new();
    if menu == 0 {
        return;
    }
    crate::platform::win_util::menu_append(menu, CMD_ROT_CW, "顺时针 90°");
    crate::platform::win_util::menu_append(menu, CMD_MIRROR_H, "水平镜像");
    crate::platform::win_util::menu_append(menu, CMD_MIRROR_V, "垂直镜像");
    // 「恢复原图」只在**确实不同**时出现：一张从没动过的贴图挂着这么条灰项，会让人怀疑
    // "我是不是改过了"。判据含逐字节比较（不是只比宽高）——脚本换一张同尺寸的灰度图，
    // 光看宽高是看不出来的。
    if pin_was_transformed(rc, seq) {
        crate::platform::win_util::menu_append(menu, CMD_RESTORE, "恢复原图");
    }
    // ★ 取色 = 开关（用户口径 2026-10-02："选项前面打勾，再选一次就退出"）：吸管激活时
    //   打勾，再选一次即退出。
    let picking = rc.borrow().pick.get();
    if picking {
        crate::platform::win_util::menu_append_checked(menu, CMD_PICK, "取色");
    } else {
        crate::platform::win_util::menu_append(menu, CMD_PICK, "取色");
    }
    crate::platform::win_util::menu_separator(menu);
    // 透明度子菜单：10%~100%，10% 一档（用户口径）。
    // ★ 当前档位打勾（2026-09-29 用户反馈：Ctrl+滚轮调过透明度后，菜单里看不出
    //   现在是哪档）。alpha_pct 恒是 ALPHA_STEP 的整数倍（滚轮与菜单都按步进走），
    //   直接按值比对即可。
    let alpha_sub = crate::platform::win_util::menu_submenu(menu, "透明度");
    if alpha_sub != 0 {
        let cur_alpha = rc.borrow().alpha_pct.get();
        let mut a = ALPHA_MIN;
        while a <= ALPHA_MAX {
            let id = CMD_ALPHA_BASE + (a as i32 / ALPHA_STEP as i32);
            if a == cur_alpha {
                crate::platform::win_util::menu_append_checked(alpha_sub, id, &format!("{a}%"));
            } else {
                crate::platform::win_util::menu_append(alpha_sub, id, &format!("{a}%"));
            }
            a += ALPHA_STEP;
        }
    }
    // ── 脚本：Lua 扩展（`assets/lua` 里声明了 menu 的脚本），子菜单项 ID=基底+稳定索引 ──
    // ★ 透明度与脚本之间只留一条间隔线（2026-09-26 用户口径：两条太挤）。
    // ★ 子菜单**恒挂载**，一个脚本都没勾开时才"留空"（挂一条灰色占位项，而不是把整个
    //   子菜单撤掉：撤掉 = 用户以为功能坏了 / 入口随配置漂移）。
    //   哪些脚本在里面由 `lua_ext_menu_items` 决定（= 磁盘扫描 ∧ `image_active` 开关），
    //   这里不再自己加第二道闸——两道闸同号才会一致。
    let lua_items = rc.borrow().rt.borrow().lua_ext_menu_items();
    crate::platform::win_util::menu_separator(menu);
    let lua_sub = crate::platform::win_util::menu_submenu(menu, "脚本");
    if lua_sub != 0 {
        for (cmd, text, disabled) in lua_submenu_rows(&lua_items) {
            if disabled {
                crate::platform::win_util::menu_append_disabled(lua_sub, &text);
            } else {
                crate::platform::win_util::menu_append(lua_sub, cmd, &text);
            }
        }
    }
    // ── 底部：锁定 / 另存为 / 关闭（用户口径：另存为与关闭在最底，另存为上方是锁定）──
    crate::platform::win_util::menu_separator(menu);
    if locked {
        crate::platform::win_util::menu_append_checked(menu, CMD_LOCK, "锁定图片");
    } else {
        crate::platform::win_util::menu_append(menu, CMD_LOCK, "锁定图片");
    }
    crate::platform::win_util::menu_append(menu, CMD_SAVE, "另存为（当前画面）…");
    crate::platform::win_util::menu_append(menu, CMD_CLOSE, "关闭");

    // ★ 子菜单防遮挡（2026-09-26 用户口径）：锚点太靠屏幕右缘时，「透明度 / 脚本」
    //   的子菜单会被 Windows 向左翻转、盖住父菜单。把锚点往屏内挪，给子菜单留出
    //   向右展开的空间（宽度用宁大勿小的估算，见 `est_menu_width`）。根级标签必须与
    //   上面逐字一致——它就在同一个函数里，改一处忘另一处编译不报错、这里会估错。
    let dpi = crate::platform::display::dpi_scale();
    let root_cols = [
        "顺时针 90°",
        "水平镜像",
        "垂直镜像",
        "取色",
        "透明度",
        "脚本",
        "锁定图片",
        "另存为…",
        "关闭",
    ]
    .iter()
    .map(|s| label_cols(s))
    .max()
    .unwrap_or(0);
    // 「脚本」子菜单的宽度：有脚本取最长脚本名，无脚本时那条灰色占位项就是最宽的。
    // 两个分支都保留 "100%"（透明度子菜单）作为下限——两张子菜单共享同一份估算。
    let mut sub_cols = label_cols("100%");
    if lua_items.is_empty() {
        sub_cols = sub_cols.max(label_cols(LUA_SUB_EMPTY_HINT));
    }
    for (_, text) in &lua_items {
        sub_cols = sub_cols.max(label_cols(text));
    }
    let wa = crate::platform::display::work_area_at(x, y);
    let x = anchor_x_with_submenu_room(
        x,
        est_menu_width(root_cols, dpi),
        est_menu_width(sub_cols, dpi),
        wa.x,
        wa.w,
    );

    let cmd = crate::platform::win_util::menu_track(menu, hwnd, x, y);
    crate::platform::win_util::menu_destroy(menu);
    let Some(cmd) = cmd else {
        return; // 用户点菜单外 / Esc，没选任何项。
    };

    // 透明度子菜单项区间（`CMD_ALPHA_BASE + 1`…`+10`）。
    if (CMD_ALPHA_BASE + 1..=CMD_ALPHA_BASE + 10).contains(&cmd) {
        let pct = ((cmd - CMD_ALPHA_BASE) as u8)
            .saturating_mul(ALPHA_STEP)
            .clamp(ALPHA_MIN, ALPHA_MAX);
        set_pin_alpha(rc, pct);
        return;
    }
    // 「脚本」脚本区间：`CMD_LUA_MENU_BASE + idx`（idx 对应 `lua_items` 的稳定索引）。
    let lua_len = lua_items.len() as i32;
    if (CMD_LUA_MENU_BASE..CMD_LUA_MENU_BASE + lua_len).contains(&cmd) {
        if let Some((id, _)) = lua_items.get((cmd - CMD_LUA_MENU_BASE) as usize) {
            run_lua_ext(rc, id);
        }
        return;
    }
    match cmd {
        CMD_LOCK => toggle_pin_locked(rc, seq),
        CMD_SAVE => save_view_png(seq, None),
        CMD_CLOSE => {
            crate::platform::win_util::post_close_by_title(&pin_title(seq));
        }
        CMD_RESTORE => restore_pin_original(rc, seq),
        CMD_ROT_CW => transform_pin(rc, |b| b.rotate_cw90()),
        CMD_MIRROR_H => transform_pin(rc, |b| b.flip_h()),
        CMD_MIRROR_V => transform_pin(rc, |b| b.flip_v()),
        CMD_PICK => toggle_pin_pick(rc),
        _ => {}
    }
}

/// 「取色」菜单开关（用户口径 2026-10-02："选项前面打勾，再选一次就退出"）：吸管未激活
/// 则进入，已激活则退出。菜单项在激活时打勾（见 `show_context_menu`）。
pub(super) fn toggle_pin_pick(rc: &Rc<RefCell<PinCanvas>>) {
    if rc.borrow().pick.get() {
        rc.borrow().exit_pick();
        windui::anim::request_relayout();
    } else {
        enter_pin_pick(rc);
    }
}

/// 进入吸管模式（右键菜单「取色」）：悬停显示光标下图片像素的颜色、单击复制。
/// ★ 不再换光标（2026-10-02 用户口径："光标变化不要了，维持原来的"——自绘吸管光标
///   观感反而更差，已删）。
/// 重绘出口与 `transform_pin` 同款——菜单任务里没有 `EventCtx`，
/// 用 `request_relayout` 踢一帧。
pub(super) fn enter_pin_pick(rc: &Rc<RefCell<PinCanvas>>) {
    {
        let c = rc.borrow();
        c.pick.set(true);
        c.pick_at.set(None);
        c.pick_copied.set(false);
    }
    windui::anim::request_relayout();
}

/// 切换「锁定图片」：**完全锁定**——Esc / 双击关不掉、拖不动、滚轮缩放与透明度全禁
/// （解除或右键「关闭」才消失）。
pub(super) fn toggle_pin_locked(rc: &Rc<RefCell<PinCanvas>>, seq: u32) {
    let cur = rc.borrow().rt.borrow().pin_locked(seq);
    rc.borrow().rt.borrow_mut().set_pin_locked(seq, !cur);
    log::info!("贴图 #{seq} 锁定状态 -> {}", !cur);
}
