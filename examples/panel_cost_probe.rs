//! 面板常驻成本归因探针：把"面板那 ~7MB"拆成 **缓冲 / 内容 / 其它** 三块。
//!
//! # 为什么要它
//!
//! 部署版实测（1920×1080 / 100% DPI / 只开桌宠）：面板开着私有提交 **24.67MB**，
//! 关掉 4 秒后 **17.77MB** —— 面板常驻 ≈ **6.9MB 真实内存**（不是工作集抖动：
//! 私有提交同时掉了 6.9MB）。
//!
//! 但这 6.9MB 分成几块、各块多少，此前只有**推算**：windui 软件后端每个窗口占两块
//! 整窗缓冲（`pixmap` RGBA 跨帧持久 + `upload` BGRA 整窗）= 2×客户区×4；面板 616×450
//! ⇒ 2.22MB（且随 DPI **平方**放大：150% → 4.99MB、200% → 8.87MB）。
//! 剩下的 ~4.7MB（控件树 / PanelModel 与信号 / DWrite 字形缓存 / 窗口本身）**归属未知**。
//!
//! ★ 归属不同，修法完全不同：缓冲要去 windui、内容要动面板架构、字体缓存多半只能收字号。
//! **没归因就动手 = 拿猜测当方案**。所以先有它。
//!
//! # 测法（同一进程、同一时刻，逐段相减）
//!
//! ① 裸基线：进程起来，还没建 `Runtime`。
//! ② 覆盖层起 + 面板自动开（生产代码启动即开面板）→ 面板总成本。
//! ③ 关面板（`post_close_by_title`，**不改生产代码**）→ 基线 B。
//! ④ 等回收（`request_trim_soon` 的 2s/12s 两刀）→ 稳态 B。
//! ⑤ 合成面板快捷键（`Ctrl+Shift+D`，出厂默认）重开 → 面板能否原样回来（可重复性）。
//!
//! 缓冲块用**解析式**对照（2×客户区×4），差值即内容块。
//!
//! # 跑法
//!
//! ```text
//! cargo run --release --example panel_cost_probe
//! ```
//!
//! ⚠️ 必须在 crate 根目录跑：资源目录按「exe 目录 → CWD」解析，CWD 不对 → 桌宠皮肤
//! 加载不到 → 覆盖层一帧不画 → 测出来的是"空覆盖层"（看着更省）。
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::mpsc::channel;
use std::time::Duration;

use curseen_ui::core::config::Config;
use curseen_ui::core::events::InputEvent;
use curseen_ui::platform::display::virtual_screen;
use curseen_ui::runtime::overlay::run_overlay;
use curseen_ui::runtime::Runtime;
use windows::Win32::System::ProcessStatus::{
    GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX2,
};
use windows::Win32::System::Threading::GetCurrentProcess;

/// 两个口径：任务管理器看 `pws`（私有工作集），`commit` 是私有提交（堆的实际占用）。
#[derive(Clone, Copy)]
struct Snap {
    pws: usize,
    commit: usize,
}

fn snap() -> Snap {
    unsafe {
        let mut m = PROCESS_MEMORY_COUNTERS_EX2 {
            // ★ `cb` 就是版本号：填 EX2 的大小，系统才会填 `PrivateWorkingSetSize`。
            cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32,
            ..Default::default()
        };
        // 形参类型是 EX（收窄版），EX2 的指针按它传即可——版本由上面的 `cb` 表达。
        let p = (&mut m as *mut PROCESS_MEMORY_COUNTERS_EX2).cast::<PROCESS_MEMORY_COUNTERS>();
        if GetProcessMemoryInfo(GetCurrentProcess(), p, m.cb).is_err() {
            return Snap { pws: 0, commit: 0 };
        }
        Snap {
            pws: m.PrivateWorkingSetSize,
            commit: m.PrivateUsage,
        }
    }
}

const MB: f64 = 1024.0 * 1024.0;

fn show(tag: &str, s: Snap) {
    // 图像缓存实占（`runtime/mem_stats` 原子发布）：面板每页的图标/预览图会进这块，
    // 它有自己的预算上限（IMG/SCALE 两层）。不把它单列出来，就分不清"控件树"与
    // "缓存里躺着的图"。
    let cache_mb = curseen_ui::runtime::mem_stats::render_cache_bytes() as f64 / MB;
    let pet = curseen_ui::runtime::mem_stats::pet_detail();
    println!(
        "{tag:<34} 私有工作集 {:>6.2} MB | 私有提交 {:>6.2} MB | 图像缓存 {:>5.2} MB | 桌宠位图 {:>5.2} MB",
        s.pws as f64 / MB,
        s.commit as f64 / MB,
        cache_mb,
        pet.total() as f64 / MB
    );
}

/// 面板窗口的客户区尺寸（物理像素）——软件后端两块整窗缓冲就按它算。
///
/// 找不到面板（还没开 / 已关）时返回 `None`。
fn panel_client_size() -> Option<(i32, i32)> {
    use windows::Win32::Foundation::RECT;
    use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, GetClientRect};
    let mut wide = Vec::new();
    wide.extend(curseen_ui::ui::panel::TITLE.encode_utf16());
    wide.push(0);
    let hwnd = unsafe { FindWindowW(None, windows::core::PCWSTR(wide.as_ptr())) }.ok()?;
    if hwnd.0.is_null() {
        return None;
    }
    let mut rc = RECT::default();
    unsafe { GetClientRect(hwnd, &mut rc) }.ok()?;
    Some((rc.right - rc.left, rc.bottom - rc.top))
}

/// 面板窗口当前在不在（存在且可见）。
fn panel_present() -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, IsWindowVisible};
    let mut wide = Vec::new();
    wide.extend(curseen_ui::ui::panel::TITLE.encode_utf16());
    wide.push(0);
    match unsafe { FindWindowW(None, windows::core::PCWSTR(wide.as_ptr())) } {
        Ok(h) => unsafe { IsWindowVisible(h).as_bool() },
        Err(_) => false,
    }
}

/// 同标题的顶层窗有几个（**不管可见与否**）。
///
/// 这一项专治"看着只有一扇、其实叠了两扇"：同标题窗口如果没被销毁，`IsWindowVisible`
/// 只看得到最上面那扇，内存却按两扇算。
fn panel_window_count() -> usize {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use windows::Win32::Foundation::{HWND, LPARAM, TRUE};
    use windows::core::BOOL;
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowTextLengthW, GetWindowTextW,
    };

    static COUNT: AtomicUsize = AtomicUsize::new(0);

    extern "system" fn cb(hwnd: HWND, _lparam: LPARAM) -> BOOL {
        let len = unsafe { GetWindowTextLengthW(hwnd) };
        if len <= 0 {
            return TRUE;
        }
        let mut buf = vec![0u16; (len + 1) as usize];
        unsafe { GetWindowTextW(hwnd, &mut buf) };
        let title = String::from_utf16_lossy(&buf[..buf.len().saturating_sub(1)]);
        if title == curseen_ui::ui::panel::TITLE {
            COUNT.fetch_add(1, Ordering::Relaxed);
        }
        TRUE
    }

    COUNT.store(0, Ordering::Relaxed);
    unsafe {
        let _ = EnumWindows(Some(cb), LPARAM(0));
    }
    COUNT.load(Ordering::Relaxed)
}

/// 把面板重新叫回来的可靠办法：**再起一个同 exe 的实例**。
///
/// 走单实例的 argv 转交：二次实例把 argv 交给首实例，首实例的回调发 `UiMsg::OpenPanel`
///（`runtime/overlay/eventloop.rs` 的 `App::single_instance`）。比合成按键可靠——全局热键
/// 可能被别的程序占着，也可能被应用按"注入事件"过滤掉。
fn reopen_panel_via_second_instance() {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let _ = std::process::Command::new(exe)
        .arg("--open-panel")
        .spawn();
}

fn main() {
    let vs = virtual_screen().or_fallback();
    println!(
        "虚拟屏 {}x{} | 面板客户区 {}x{} → windui 软件后端两块整窗缓冲 = {:.2} MB",
        vs.w,
        vs.h,
        curseen_ui::ui::panel::WIDTH,
        curseen_ui::ui::panel::HEIGHT,
        2.0 * (curseen_ui::ui::panel::WIDTH * curseen_ui::ui::panel::HEIGHT * 4) as f64 / MB
    );

    show("① 裸基线", snap());

    let mut config = Config::default();
    // 桌宠档位：合并后桌宠依附键盘总开关，两个都要开，否则整层不画（静默量到空载）。
    // 覆盖层因此带着那块键盘板——这就是合并后的真实形态，不是探针的额外负担。
    config.keyboard_pet.enabled = true;
    config.virtual_keyboard.enabled = true;
    let mut runtime = Runtime::new(config);
    runtime.set_screen(vs);
    let runtime = Rc::new(RefCell::new(runtime));
    show("② Runtime::new 后", snap());

    let (_tx, rx): (_, std::sync::mpsc::Receiver<InputEvent>) = channel();

    // 采样线程：只读进程级计数器 + 发 Win32 消息，不碰 Runtime。
    std::thread::spawn(move || {
        let mut cycle = 0;
        // 三轮「开 → 关」，每轮都记：面板窗**有几扇**（同标题，可能叠着）、私有提交、
        // 私有工作集。第三轮若比第一轮高出一截，就是**每开一次漏一次**。
        loop {
            cycle += 1;
            // 等覆盖层起稳、面板自动打开（第一轮由生产代码开，之后由二次实例转交 argv 开）。
            std::thread::sleep(Duration::from_millis(4000));
            show(&format!("[{cycle}] 面板开 +4s"), snap());
            println!(
                "   面板可见：{} | 同标题窗口数：{}",
                panel_present(),
                panel_window_count()
            );
            if let Some((w, h)) = panel_client_size() {
                println!(
                    "   面板客户区实测 {}x{} → 两块整窗缓冲 = {:.2} MB",
                    w,
                    h,
                    2.0 * (w * h * 4) as f64 / MB
                );
            }
            std::thread::sleep(Duration::from_millis(4000));
            show(&format!("[{cycle}] 面板开 +8s"), snap());
            println!("   同标题窗口数：{}", panel_window_count());

            // 关面板：走生产代码的关窗路径（`Runtime::close_panel` → 释放 + 裁剪）。
            let closed =
                curseen_ui::platform::win_util::post_close_by_title(curseen_ui::ui::panel::TITLE);
            println!("   投递关闭面板：{closed}");
            std::thread::sleep(Duration::from_millis(2500));
            show(&format!("[{cycle}] 面板关 +2.5s"), snap());
            println!("   同标题窗口数：{}", panel_window_count());
            std::thread::sleep(Duration::from_millis(10000));
            show(&format!("[{cycle}] 面板关 +12.5s（回收后）"), snap());
            std::thread::sleep(Duration::from_millis(20000));
            show(&format!("[{cycle}] 面板关 +32s（稳态）"), snap());
            println!("   同标题窗口数：{}", panel_window_count());

            if cycle >= 3 {
                break;
            }
            // 重开：再起一个同 exe 的实例（argv 转交 → `UiMsg::OpenPanel`），
            // 验证"关掉再开能不能原样回来"。
            reopen_panel_via_second_instance();
        }
        std::process::exit(0);
    });

    run_overlay(runtime, rx);
    std::process::exit(0);
}
