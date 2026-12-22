//! E4 试针：windui 分层透明窗（UpdateLayeredWindow）的鼠标命中。
//!
//! 只用于和 DComp 探针对照：窗口完全透明、不设 WS_EX_TRANSPARENT；
//! 由 `WINDUI_PROBE_NCHIT=client|transparent` 决定 NCHITTEST 钩子返回值，
//! 不给这个环境变量则走 windui 默认命中。`WINDUI_PROBE_LOG` 记录钩子调用与点击。
//! `WINDUI_PROBE_PLATE=1` 时给根 Element 铺 α=1 的不可见命中底，用来对照
//! 完全透明像素与“几乎不透明”像素的命中差异（产品的隐形命中底同理）。
//! `WINDUI_PROBE_MASK=block|block_off` 时改为只铺一块 200×200、α=1 的局部命中底：
//! `block` 盖住窗口中心（点击点 [428,371] 的窗口本地坐标 [328,271]），`block_off`
//! 故意放在左上角，用来验证分层窗的逐像素 alpha 命中。
//! `WINDUI_PROBE_WIDTH/HEIGHT/X/Y` 可改窗口几何（默认 800×600@100,100）；
//! 用于测 1920×1080 整屏输入面的空闲 CPU/内存开销。
//! `WINDUI_PROBE_ANIMATE=plate|marker` 时以 16ms 间隔翻转一个整屏命中底或 32×32
//! 小方块，用于测输入面动态重绘的 CPU 压力上限（不是产品常态）。
//! `WINDUI_PROBE_PUMP=1` 时另建一个同线程的消息窗并开 16ms 定时器；
//! `WINDUI_PROBE_PUMP_LOG=<file>` 记录 pump-start 和每次 WM_TIMER 的线程号/计数，
//! 用于验证 windui `App::run()` 的消息循环能否同时泵同线程上的其他窗口。
//!
//! 运行：cargo build --release --example windui_layered_probe

use std::cell::{Cell, RefCell};
use std::env;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, HWND_MESSAGE, RegisterClassExW, SetTimer, WM_TIMER,
    WINDOW_EX_STYLE, WNDCLASSEXW, WS_OVERLAPPED,
};
use windui::event::NcHit;
use windui::geometry::Point;
use windui::prelude::*;

const TITLE: &str = "CurSeen E4 Windui Layered Probe";
// 定时器 ID 用大值，避开 windui 周期回调的编号段（它从 1 开始编号、挂在它自己的窗口上）。
// 实测 id=1 也能在 windui 消息循环中持续；此前“约 50 次后停”是测试脚本把两次采样紧挨着做，
// 与定时器 ID 无关。这里用大值只是防御性措施，避免以后误改成线程/全局计时器时相撞。
const PUMP_TIMER_ID: usize = 0xE4A1;
const PUMP_INTERVAL_MS: u32 = 16;

thread_local! {
    static PUMP_LOG: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
    static PUMP_TICKS: Cell<u64> = const { Cell::new(0) };
}

fn env_i32(name: &str, default: i32) -> i32 {
    env::var(name)
        .ok()
        .and_then(|value| value.parse::<i32>().ok())
        .unwrap_or(default)
}

fn append_log(path: &Path, text: &str) {
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = file.write_all(text.as_bytes());
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// 同线程消息窗只负责把 WM_TIMER 记进日志，不显示、不激活。
///
/// 试针专用：用来观察 windui 的消息循环是否也会派发同线程上其他窗口的消息；
/// 这并不等于 DComp 窗口本身已经完成同线程集成。
fn start_native_pump(log_path: &Path) -> bool {
    let _ = fs::remove_file(log_path);
    PUMP_LOG.with(|log| *log.borrow_mut() = Some(log_path.to_path_buf()));
    PUMP_TICKS.with(|ticks| ticks.set(0));

    // SAFETY: 类名/窗口名缓冲区在本次注册与建窗期间存活；窗口在本进程主线程创建，
    // 生命周期延续到进程退出；消息窗挂在 HWND_MESSAGE 上，不显示、不参与命中。
    let created = unsafe {
        let class_name = wide("CurSeenE4NativePump");
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(pump_proc),
            lpszClassName: PCWSTR(class_name.as_ptr()),
            ..Default::default()
        };
        let _ = RegisterClassExW(&wc);
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR(class_name.as_ptr()),
            PCWSTR::null(),
            WS_OVERLAPPED,
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            None,
            None,
        )
        .ok()
    };
    let Some(hwnd) = created else {
        append_log(log_path, "pump-create-failed\n");
        return false;
    };

    // SAFETY: hwnd 是刚在本线程创建的有效消息窗；TIMERPROC 为空，WM_TIMER 投递到本线程队列。
    if unsafe { SetTimer(Some(hwnd), PUMP_TIMER_ID, PUMP_INTERVAL_MS, None) } == 0 {
        append_log(log_path, "pump-timer-failed\n");
        return false;
    }
    // SAFETY: GetCurrentThreadId 无参数，不接收也不返回任何指针。
    let thread_id = unsafe { GetCurrentThreadId() };
    append_log(
        log_path,
        &format!("pump-start thread={thread_id} hwnd=0x{:X}\n", hwnd.0 as usize),
    );
    true
}

extern "system" fn pump_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if msg == WM_TIMER && wparam.0 == PUMP_TIMER_ID {
        let tick = PUMP_TICKS.with(|ticks| {
            let next = ticks.get().saturating_add(1);
            ticks.set(next);
            next
        });
        PUMP_LOG.with(|log| {
            if let Some(path) = log.borrow().as_deref() {
                // SAFETY: GetCurrentThreadId 无参数；线程内状态仅在主线程使用。
                let thread_id = unsafe { GetCurrentThreadId() };
                append_log(path, &format!("pump-tick {tick} thread={thread_id}\n"));
            }
        });
        return LRESULT(0);
    }
    // SAFETY: 未处理的消息交给系统默认过程；hwnd 由系统持有，调用期间有效。
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

fn main() {
    let log_path = env::var("WINDUI_PROBE_LOG").ok().map(PathBuf::from);
    if let Some(path) = log_path.as_deref() {
        let _ = fs::remove_file(path);
    }
    let pump = env::var("WINDUI_PROBE_PUMP").ok().as_deref() == Some("1");
    let pump_log = env::var("WINDUI_PROBE_PUMP_LOG")
        .ok()
        .filter(|path| !path.is_empty())
        .map(PathBuf::from);

    let nchit_mode = env::var("WINDUI_PROBE_NCHIT").unwrap_or_else(|_| "default".to_string());
    let plate = env::var("WINDUI_PROBE_PLATE").ok().as_deref() == Some("1");
    let mask = env::var("WINDUI_PROBE_MASK").unwrap_or_default();
    let width = env_i32("WINDUI_PROBE_WIDTH", 800);
    let height = env_i32("WINDUI_PROBE_HEIGHT", 600);
    let x = env_i32("WINDUI_PROBE_X", 100);
    let y = env_i32("WINDUI_PROBE_Y", 100);
    let animate = env::var("WINDUI_PROBE_ANIMATE").unwrap_or_default();
    let mut app = App::new(TITLE, width, height)
        .position(x, y)
        .layered()
        .tool_window()
        .no_activate()
        .bg(Color::TRANSPARENT);

    // 动态重绘测试只驱动一个信号，让输入窗每 16ms 产生一次真实 alpha 变化。
    // 默认不启用，原有命中测试路径保持不变。
    let blink = signal(true);
    if animate == "plate" || animate == "marker" {
        let tick = blink.clone();
        app = app.on_interval(Duration::from_millis(16), move |_ctx| {
            tick.set(!tick.get());
        });
    }

    if nchit_mode == "client" || nchit_mode == "transparent" {
        let hook_log = log_path.clone();
        app = app.on_nchit(move |point: Point| {
            if let Some(path) = hook_log.as_deref() {
                append_log(path, &format!("nchit {:.0} {:.0}\n", point.x, point.y));
            }
            Some(if nchit_mode == "client" {
                NcHit::Client
            } else {
                NcHit::Transparent
            })
        });
    }

    let content = if animate == "plate" {
        Element::stack().fill().child(
            Element::col()
                .fill()
                .bg(Color::rgba(0, 0, 0, 1))
                .visible_signal(blink),
        )
    } else if animate == "marker" {
        Element::stack().fill().child(
            Element::col()
                .place(10, 10)
                .size(32, 32)
                .bg(Color::rgba(0, 0, 0, 1))
                .visible_signal(blink),
        )
    } else if mask == "block" || mask == "block_off" {
        let (block_x, block_y) = if mask == "block" { (228, 171) } else { (0, 0) };
        let block_log = log_path.clone();
        Element::stack().fill().child(
            Element::col()
                .place(block_x, block_y)
                .size(200, 200)
                .bg(Color::rgba(0, 0, 0, 1))
                .clickable()
                .on_click(move |_ctx| {
                    if let Some(path) = block_log.as_deref() {
                        append_log(path, "click\n");
                    }
                }),
        )
    } else {
        let content_bg = if plate {
            Color::rgba(0, 0, 0, 1)
        } else {
            Color::TRANSPARENT
        };
        let click_log = log_path;
        Element::col()
            .fill()
            .bg(content_bg)
            .clickable()
            .on_click(move |_ctx| {
                if let Some(path) = click_log.as_deref() {
                    append_log(path, "click\n");
                }
            })
    };
    if pump {
        match pump_log.as_deref() {
            Some(path) => {
                let _ = start_native_pump(path);
            }
            None => eprintln!("WINDUI_PROBE_PUMP=1 需要 WINDUI_PROBE_PUMP_LOG"),
        }
    }
    app.content(content).run();
}
