//! 直播性能的**生产等效**进程探针（开发期工具，不进发布产物）。
//!
//! 旧版探针只跑 Runtime 的 frame()/render() 后抓一张离屏 DIB，量不到覆盖层、
//! 真实窗口、浏览器 HTTP 写出与系统调度。这里改成真实 `run_overlay` → 真实
//! 覆盖层 / 独立窗 / 浏览器服务器，再由自己产生键鼠输入，在后台测整个进程的
//! CPU、私有工作集、提交与 HTTP 写出量。
//!
//! 关键口径：
//! - CPU = 本进程全部线程的 user+kernel（GetProcessTimes），含探针自己的按键/
//!   鼠标发生器；浏览器场景另起一个只读 socket 的子进程当"直播端"，子进程的
//!   CPU 不计入（等价于 OBS 在另一个进程）。
//! - 内存 = 私有工作集 / 私有提交（与任务管理器一致），不做 EmptyWorkingSet。
//! - 只量 CurSeen 进程；OBS 的捕获/解码不在本进程。
//! - 每个场景都在一个有输入的分辨率下测，而不是 0 输入静止态。
//! - 不带 fx 的场景只开虚拟键盘 + 桌宠；带 fx 的场景额外开鼠标拖尾（覆盖层
//!   因此要从桌宠小区域恢复到整屏，用来量"录屏要录到鼠标特效"的代价）。
//!
//! 用法（cwd 必须是 main/，否则皮肤/资产路径不对）：
//!   cargo run --release --example live_mode_cost_probe -- desktop
//!   cargo run --release --example live_mode_cost_probe -- desktop-fx
//!   cargo run --release --example live_mode_cost_probe -- window
//!   cargo run --release --example live_mode_cost_probe -- window-fx
//!   cargo run --release --example live_mode_cost_probe -- browser
//!   cargo run --release --example live_mode_cost_probe -- browser-fx
//!
//! 可选参数：`--config <path>`（默认读编译时仓库根的 build/config.json；
//! 只借键盘/桌宠/底色/拖尾样式，其余功能强制关）、`--no-config`、
//! `--viewport <w> <h>`（浏览器源视口，默认 1920 1080）、`--idle`（热身后停止
//! 合成输入，测无输入后的稳定占用）、`--warmup <秒>`（默认 5）、
//! `--measure <秒>`（默认 20）。
//!
//! 输出最后一行固定为 `RESULT ...`，便于逐次记录和后续画图。用
//! `--features probe-metrics` 编译时会多出帧率/直播窗绘制次数/浏览器发布帧数字段；
//! 默认编译不打开该 feature，这些字段记 0 且 `probe_metrics=false`。
//!
//! 测量稳定环境变量：`CURSEEN_PROBE_HOLD_KEY=1` 时 active 场景持续按住 `a`
//!（每 128ms 重新按一次、停止时补齐 KeyUp），用来避免随机动作/启动种子把
//! 键盘从 active 帧里藏掉；只影响探针合成输入，不影响产品默认行为。

use std::cell::RefCell;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use curseen_ui::core::config::{Config, LiveMode};
use curseen_ui::core::events::{InputEvent, KeyCode, Modifiers};
use curseen_ui::core::geometry::ScreenRect;
use curseen_ui::platform::display::virtual_screen;
use curseen_ui::runtime::layer::{LiveTarget, WorldMap};
use curseen_ui::runtime::mem_stats;
use curseen_ui::runtime::overlay::run_overlay;
#[cfg(feature = "probe-metrics")]
use curseen_ui::runtime::probe_metrics;
use curseen_ui::runtime::Runtime;
use windows::core::{PCWSTR, HRESULT};
use windows::Win32::Foundation::{CloseHandle, FILETIME};
use windows::Win32::System::ProcessStatus::{
    GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX2,
};
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentThreadId, GetProcessTimes, GetThreadTimes, OpenThread,
    OpenMutexW, SYNCHRONIZATION_SYNCHRONIZE, THREAD_QUERY_INFORMATION,
};

const MB: f64 = 1024.0 * 1024.0;
const SAMPLE_MS: u64 = 250;
const DEFAULT_WARMUP_S: u64 = 5;
const DEFAULT_MEASURE_S: u64 = 20;
const DEFAULT_VIEWPORT: (u32, u32) = (1920, 1080);
const INPUT_INTERVAL_MS: u64 = 16;
/// `--idle` 在停止输入后先等这么久，让按键抬起、按键气泡（出厂默认 5s）与残余动画收敛。
const IDLE_SETTLE_MS: u64 = 6500;
/// 浏览器端帧头（8 字节小端 w/h）之外，先给服务器一点时间把新视口算进帧尺寸。
const VIEWPORT_SETTLE_MS: u64 = 700;
/// 浏览器消费者子进程通过 stdout 每 250ms 报一次"已读字节"。
static SINK_BYTES: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy)]
struct Scene {
    name: &'static str,
    mode: LiveMode,
    /// 是否打开鼠标拖尾。拖尾会把覆盖层从桌宠小区域扩回整屏，并持续重绘。
    effects: bool,
}

const SCENES: [Scene; 6] = [
    Scene {
        name: "desktop",
        mode: LiveMode::Desktop,
        effects: false,
    },
    Scene {
        name: "desktop-fx",
        mode: LiveMode::Desktop,
        effects: true,
    },
    Scene {
        name: "window",
        mode: LiveMode::Window,
        effects: false,
    },
    Scene {
        name: "window-fx",
        mode: LiveMode::Window,
        effects: true,
    },
    Scene {
        name: "browser",
        mode: LiveMode::Browser,
        effects: false,
    },
    Scene {
        name: "browser-fx",
        mode: LiveMode::Browser,
        effects: true,
    },
];

fn scene_by_name(name: &str) -> Option<Scene> {
    SCENES.iter().copied().find(|s| s.name == name)
}

struct Options {
    scene: Scene,
    viewport: (u32, u32),
    config: Option<PathBuf>,
    warmup: Duration,
    measure: Duration,
    idle: bool,
}

fn usage() -> &'static str {
    "用法：\n  cargo run --release --example live_mode_cost_probe -- <场景> [选项]\n\n\
     场景：desktop / desktop-fx / window / window-fx / browser / browser-fx\n\n\
     选项：\n  --config <path>   读取基础配置（默认仓库 build/config.json）\n\
     --no-config       不读磁盘配置，全部使用程序默认值\n\
     --viewport <w> <h> 浏览器源视口（默认 1920x1080）\n\
     --idle             热身后停止合成输入，测空闲占用\n\
     --warmup <秒>     热身（默认 5）\n\
     --measure <秒>    测量（默认 20）\n\n\
     每个场景应在独立进程里跑；本程序退出时后台线程会 process::exit，\n\
     所以不要在一次调用里连续起多个 run_overlay。"
}

fn die(msg: &str) -> ! {
    eprintln!("[probe] 失败：{msg}");
    std::process::exit(2);
}

fn flush_stdout() {
    let _ = std::io::stdout().flush();
}

fn parse_seconds(name: &str, text: &str) -> Result<Duration, String> {
    let secs: u64 = text
        .parse()
        .map_err(|_| format!("{name} 需要正整数秒，收到 {text:?}"))?;
    if secs == 0 || secs > 3600 {
        return Err(format!("{name} 必须在 1..3600 秒内，收到 {secs}"));
    }
    Ok(Duration::from_secs(secs))
}

fn parse_args(args: &[String]) -> Result<Options, String> {
    let default_cfg = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("build")
        .join("config.json");
    let mut opts = Options {
        scene: scene_by_name("desktop").unwrap_or(SCENES[0]),
        viewport: DEFAULT_VIEWPORT,
        config: Some(default_cfg),
        warmup: Duration::from_secs(DEFAULT_WARMUP_S),
        measure: Duration::from_secs(DEFAULT_MEASURE_S),
        idle: false,
    };
    let mut scene_seen = false;
    let mut i = 0usize;
    while i < args.len() {
        let arg = args[i].as_str();
        match arg {
            "--config" => {
                i += 1;
                let value = args.get(i).ok_or_else(|| "--config 缺少路径".to_string())?;
                opts.config = Some(PathBuf::from(value));
            }
            "--no-config" => opts.config = None,
            "--idle" => opts.idle = true,
            "--viewport" => {
                let w_text = args.get(i + 1).ok_or_else(|| "--viewport 缺少宽".to_string())?;
                let h_text = args.get(i + 2).ok_or_else(|| "--viewport 缺少高".to_string())?;
                let w: u32 = w_text
                    .parse()
                    .map_err(|_| format!("--viewport 宽无效：{w_text:?}"))?;
                let h: u32 = h_text
                    .parse()
                    .map_err(|_| format!("--viewport 高无效：{h_text:?}"))?;
                if w == 0 || h == 0 || w > 16384 || h > 16384 {
                    return Err(format!("--viewport 超出范围：{w}x{h}"));
                }
                opts.viewport = (w, h);
                i += 2;
            }
            "--warmup" => {
                i += 1;
                let value = args.get(i).ok_or_else(|| "--warmup 缺少数值".to_string())?;
                opts.warmup = parse_seconds("--warmup", value)?;
            }
            "--measure" => {
                i += 1;
                let value = args.get(i).ok_or_else(|| "--measure 缺少数值".to_string())?;
                opts.measure = parse_seconds("--measure", value)?;
            }
            _ if arg.starts_with("--") => return Err(format!("未知参数：{arg}")),
            _ => {
                if scene_seen {
                    return Err(format!("多余的场景名：{arg}"));
                }
                let scene = scene_by_name(arg).ok_or_else(|| {
                    format!(
                        "未知场景 {arg:?}（可用：{}）",
                        SCENES
                            .iter()
                            .map(|s| s.name)
                            .collect::<Vec<_>>()
                            .join(" / ")
                    )
                })?;
                opts.scene = scene;
                scene_seen = true;
            }
        }
        i += 1;
    }
    Ok(opts)
}

fn load_base_config(path: &Path) -> Result<Config, String> {
    let text = fs::read_to_string(path)
        .map_err(|e| format!("读取基础配置 {} 失败：{e}", path.display()))?;
    serde_json::from_str::<Config>(&text)
        .map_err(|e| format!("解析基础配置 {} 失败：{e}", path.display()))
}

/// 只借用户配置里会改变"画什么/画多大"的部分；其余一律保持程序默认（全关），
/// 避免把用户的录屏、脚本、面板等其他功能带进性能测量。
fn build_config(base: Option<&Config>, scene: Scene, idle: bool) -> Config {
    let mut config = Config::default();
    if let Some(base) = base {
        config.virtual_keyboard = base.virtual_keyboard.clone();
        config.keyboard_pet = base.keyboard_pet.clone();
        config.live.bg = base.live.bg;
        if !base.trail.trail_effect.is_empty() {
            config.trail.trail_effect = base.trail.trail_effect.clone();
        }
    }
    // 探针固定要测"有键盘 + 有桌宠"的直播复合内容；桌宠依附键盘总开关。
    config.virtual_keyboard.enabled = true;
    config.keyboard_pet.enabled = true;
    // ★ 探针的输入是直接 `Runtime::feed` 的合成事件，不会改变 OS 的异步键态；
    // 真正运行时 `KeyboardPet::reconcile_held(physical_key_down)` 每帧会用
    // `GetAsyncKeyState` 清掉“合成按下的键”（真实键盘才有 OS 键态），于是
    // active 场景的键盘会被藏掉。这里把正式产品的“鼠标反应”设为“完整反应”档，
    // 让探针持续发送的 MouseMove 走 `mouse_move_ms → mouse_move_recalls/mouse_work_active`
    // 这条真实路径，active 稳定显示键盘；idle 停止输入 6.5s 后键盘仍会自然
    // 隐藏。调用方对 idle 场景会把它设为关闭档，避免真实鼠标活动干扰空闲测量。
    // 只影响探针配置，不改产品默认。
    config.keyboard_pet.mouse_move_reaction = if idle {
        // idle：仅手部跟随档的纯移动不叫回/不刷新工作态，键盘停输入后自然隐藏。
        curseen_ui::core::config::MouseReactionMode::HandOnly
    } else {
        curseen_ui::core::config::MouseReactionMode::Full
    };
    // 选中的呈现方式；位置重置为"没拖过"，避免量到放在屏外的旧位置。
    config.live.mode = scene.mode;
    config.live.pos = [-1, -1];
    config.trail.trail_enabled = scene.effects;
    config.trail.hover_enabled = false;
    config
}

fn free_loopback_port() -> Result<u16, String> {
    let listener =
        TcpListener::bind(("127.0.0.1", 0)).map_err(|e| format!("申请临时端口失败：{e}"))?;
    let addr = listener
        .local_addr()
        .map_err(|e| format!("读取临时端口失败：{e}"))?;
    Ok(addr.port())
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

/// 从流里读到一个换行符结尾的行（包含行尾前的字节），返回该行。
fn read_chunk_line(
    stream: &mut TcpStream,
    buf: &mut Vec<u8>,
    pos: &mut usize,
    tmp: &mut [u8],
) -> Result<String, String> {
    loop {
        if let Some(rel) = find_subslice(&buf[*pos..], b"\r\n") {
            let end = *pos + rel;
            let line = std::str::from_utf8(&buf[*pos..end])
                .map_err(|_| "chunk 长度行不是 UTF-8".to_string())?
                .to_string();
            *pos = end + 2;
            return Ok(line);
        }
        let n = stream
            .read(tmp)
            .map_err(|e| format!("读取浏览器源 chunk 长度失败：{e}"))?;
        if n == 0 {
            return Err("浏览器源连接提前关闭（chunk 长度）".to_string());
        }
        buf.extend_from_slice(&tmp[..n]);
        if buf.len() > 4 * 1024 * 1024 {
            return Err("浏览器源响应头过大".to_string());
        }
    }
}

fn read_to_len(
    stream: &mut TcpStream,
    buf: &mut Vec<u8>,
    need: usize,
    tmp: &mut [u8],
) -> Result<(), String> {
    while buf.len() < need {
        let n = stream
            .read(tmp)
            .map_err(|e| format!("读取浏览器源帧头失败：{e}"))?;
        if n == 0 {
            return Err("浏览器源连接提前关闭（帧头）".to_string());
        }
        buf.extend_from_slice(&tmp[..n]);
        if buf.len() > 4 * 1024 * 1024 {
            return Err("浏览器源帧头过大".to_string());
        }
    }
    Ok(())
}

/// 建一条 `/frames` 连接，读回服务端首帧的 8 字节帧头。协议见 web_out.rs：
/// 响应头 + chunked，第一个 chunk 恰好是 `[w LE, h LE]`。
fn fetch_frame_header(port: u16, w: u32, h: u32) -> Result<(u32, u32), String> {
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_millis(3000))
        .map_err(|e| format!("连接浏览器源 127.0.0.1:{port} 失败：{e}"))?;
    let _ = stream.set_read_timeout(Some(Duration::from_millis(5000)));
    let _ = stream.set_nodelay(true);
    let request = format!(
        "GET /frames?w={w}&h={h} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
    );
    stream
        .write_all(request.as_bytes())
        .map_err(|e| format!("向浏览器源发送 /frames 请求失败：{e}"))?;

    let mut buf = Vec::new();
    let mut tmp = [0u8; 8192];
    let header_end = loop {
        if let Some(pos) = find_subslice(&buf, b"\r\n\r\n") {
            break pos + 4;
        }
        let n = stream
            .read(&mut tmp)
            .map_err(|e| format!("读取浏览器源响应头失败：{e}"))?;
        if n == 0 {
            return Err("浏览器源连接提前关闭（响应头）".to_string());
        }
        buf.extend_from_slice(&tmp[..n]);
        if buf.len() > 1024 * 1024 {
            return Err("浏览器源响应头过大".to_string());
        }
    };
    let header_text = std::str::from_utf8(&buf[..header_end]).unwrap_or("");
    if !header_text.starts_with("HTTP/1.1 200") {
        return Err(format!(
            "浏览器源响应不是 200：{}",
            header_text.lines().next().unwrap_or("(空)")
        ));
    }

    let mut pos = header_end;
    let mut payload = [0u8; 8];
    let mut filled = 0usize;
    while filled < payload.len() {
        let line = read_chunk_line(&mut stream, &mut buf, &mut pos, &mut tmp)?;
        if line.starts_with("HTTP/") && line.contains(" 200") {
            // 极少数情况下代理会先给一行，直接跳过；不影响下面找长度行。
            continue;
        }
        let hex = line.split(';').next().unwrap_or("").trim();
        let len = usize::from_str_radix(hex, 16)
            .map_err(|_| format!("浏览器源 chunk 长度不是十六进制：{line:?}"))?;
        if len == 0 {
            return Err("浏览器源第一帧为空".to_string());
        }
        let data_start = pos;
        let data_end = data_start.saturating_add(len);
        let need = data_end.saturating_add(2);
        read_to_len(&mut stream, &mut buf, need, &mut tmp)?;
        let take = (payload.len() - filled).min(len);
        payload[filled..filled + take].copy_from_slice(&buf[data_start..data_start + take]);
        filled += take;
        pos = need;
    }
    let fw = u32::from_le_bytes([payload[0], payload[1], payload[2], payload[3]]);
    let fh = u32::from_le_bytes([payload[4], payload[5], payload[6], payload[7]]);
    if fw == 0 || fh == 0 {
        return Err(format!("浏览器源返回了非法帧尺寸：{fw}x{fh}"));
    }
    Ok((fw, fh))
}

fn establish_viewport(port: u16, w: u32, h: u32) -> Result<(u32, u32), String> {
    // run_overlay 在这个线程之后才启动，HTTP 端口还没监听是正常现象：这里要等
    // 服务器就绪，而不是把一次 connection refused 当成握手失败。
    let deadline = Instant::now() + Duration::from_secs(20);
    let first = loop {
        match fetch_frame_header(port, w, h) {
            Ok(dim) => break dim,
            Err(e) => {
                if Instant::now() >= deadline {
                    return Err(e);
                }
                thread::sleep(Duration::from_millis(100));
            }
        }
    };
    eprintln!(
        "[probe] 浏览器源第一帧 {}x{}（请求视口 {}x{}）；等页面重出后确认",
        first.0, first.1, w, h
    );
    thread::sleep(Duration::from_millis(VIEWPORT_SETTLE_MS));
    let mut last_err = String::new();
    for _ in 0..4 {
        match fetch_frame_header(port, w, h) {
            Ok(dim) => return Ok(dim),
            Err(e) => {
                last_err = e;
                thread::sleep(Duration::from_millis(300));
            }
        }
    }
    eprintln!("[probe] 视口确认重连失败（{last_err}），沿用第一帧尺寸");
    Ok(first)
}

fn spawn_viewport_probe(port: u16, w: u32, h: u32, tx: Sender<Result<(u32, u32), String>>) {
    let spawned = thread::Builder::new()
        .name("probe-viewport".to_string())
        .spawn(move || {
            let _ = tx.send(establish_viewport(port, w, h));
        });
    if let Err(e) = spawned {
        eprintln!("[probe] 启动视口确认线程失败：{e}");
    }
}

/// 浏览器场景的消费者子进程：只把 `/frames` 的数据读走，不解析、不解码。
/// 它模拟 OBS 在另一个进程里拉流；被测进程的 CPU 不包含它。
fn run_sink(args: &[String]) -> ! {
    let port: u16 = match args.first().and_then(|s| s.parse().ok()) {
        Some(v) => v,
        None => {
            eprintln!("[probe-sink] 缺少端口");
            std::process::exit(2);
        }
    };
    let w: u32 = match args.get(1).and_then(|s| s.parse().ok()) {
        Some(v) => v,
        None => {
            eprintln!("[probe-sink] 缺少视口宽");
            std::process::exit(2);
        }
    };
    let h: u32 = match args.get(2).and_then(|s| s.parse().ok()) {
        Some(v) => v,
        None => {
            eprintln!("[probe-sink] 缺少视口高");
            std::process::exit(2);
        }
    };
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let request = format!(
        "GET /frames?w={w}&h={h} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
    );
    let mut buf = [0u8; 64 * 1024];
    let mut last_ok: Option<Instant> = None;
    let mut total_read: u64 = 0;
    let mut last_report = Instant::now();
    loop {
        match TcpStream::connect_timeout(&addr, Duration::from_millis(300)) {
            Ok(mut stream) => {
                if stream.write_all(request.as_bytes()).is_err() {
                    thread::sleep(Duration::from_millis(80));
                    continue;
                }
                last_ok = Some(Instant::now());
                loop {
                    match stream.read(&mut buf) {
                        Ok(0) => break,
                        Ok(n) => {
                            total_read = total_read.saturating_add(n as u64);
                            last_ok = Some(Instant::now());
                            if last_report.elapsed() >= Duration::from_millis(250) {
                                let mut stdout = std::io::stdout();
                                let _ = writeln!(stdout, "SINK_BYTES {total_read}");
                                let _ = stdout.flush();
                                last_report = Instant::now();
                            }
                        }
                        Err(_) => break,
                    }
                }
                // 帧尺寸变化时服务器会断连接，页面会重连；这里照做。
                thread::sleep(Duration::from_millis(60));
            }
            Err(_) => {
                let gave_up = last_ok
                    .map(|t| t.elapsed() > Duration::from_secs(15))
                    .unwrap_or(false);
                if gave_up {
                    std::process::exit(0);
                }
                thread::sleep(Duration::from_millis(150));
            }
        }
    }
}

fn spawn_browser_sink(port: u16, viewport: (u32, u32)) -> Result<(), String> {
    let exe = std::env::current_exe()
        .map_err(|e| format!("取当前探针 exe 路径失败：{e}"))?;
    let mut child = Command::new(exe)
        .arg("--sink")
        .arg(port.to_string())
        .arg(viewport.0.to_string())
        .arg(viewport.1.to_string())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .map_err(|e| format!("启动浏览器流消费者子进程失败：{e}"))?;
    if let Some(stdout) = child.stdout.take() {
        thread::Builder::new()
            .name("probe-sink-reader".to_string())
            .spawn(move || {
                let reader = BufReader::new(stdout);
                for line in reader.lines().map_while(Result::ok) {
                    if let Some(rest) = line.strip_prefix("SINK_BYTES ") {
                        if let Ok(bytes) = rest.trim().parse::<u64>() {
                            SINK_BYTES.store(bytes, Ordering::Relaxed);
                        }
                    }
                }
            })
            .map_err(|e| format!("启动浏览器流计数读取线程失败：{e}"))?;
    }
    Ok(())
}

/// 探针会和正式 GUI 争同一个 APP_ID，单实例仲裁会把先启动的那个留下。
///
/// 不按进程名查：`curseen.exe --mcp` 是无头工具，在 `main` 开头就分流了，根本不进
/// 单实例仲裁；把它算进来会让探针无法测量。这里直接检查 formal GUI 持有的命名
/// Mutex，名字与 windui 的 `single_instance::mutex_name` 及 `crate::APP_ID` 保持一致。
fn ensure_no_running_curseen() {
    let name: Vec<u16> = "Local\\curseen_si_mutex"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    // SAFETY: `name` 是以 NUL 结尾的 UTF-16 字符串，调用期间一直存活；OpenMutexW
    // 只读它，返回的有效句柄由 CloseHandle 关闭。
    let opened = unsafe { OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, PCWSTR(name.as_ptr())) };
    match opened {
        Ok(handle) => {
            // SAFETY: handle 是 OpenMutexW 刚返回的有效句柄。
            let _ = unsafe { CloseHandle(handle) };
            die("检测到 CurSeen GUI 正在运行；请先退出正式程序，避免单实例交接");
        }
        Err(error) if error.code() == HRESULT::from_win32(2) => {
            // ERROR_FILE_NOT_FOUND：没有 GUI 实例持有单实例锁。
        }
        Err(_) => {
            // 权限不足等无法判定的情况宁可停下，避免和真正运行中的 GUI 抢窗口。
            die("无法确认 CurSeen GUI 是否在运行；请退出正式程序后重试");
        }
    }
}

fn spawn_input(tx: Sender<InputEvent>, screen: ScreenRect, stop: Arc<AtomicBool>) {
    let spawned = thread::Builder::new()
        .name("probe-input".to_string())
        .spawn(move || {
            let keys = [
                KeyCode::Char('a'),
                KeyCode::Char('s'),
                KeyCode::Char('d'),
                KeyCode::Char('w'),
            ];
            let cx = screen.x as f64 + screen.w as f64 * 0.5;
            let cy = screen.y as f64 + screen.h as f64 * 0.5;
            let rx_amp = (screen.w as f64 * 0.35).abs();
            let ry_amp = (screen.h as f64 * 0.28).abs();
            let mut down: Option<KeyCode> = None;
            let hold_key = std::env::var_os("CURSEEN_PROBE_HOLD_KEY").is_some();
            let mut hold_down_count = 0u32;
            let mut i: u64 = 0;
            loop {
                if stop.load(Ordering::Relaxed) {
                    if let Some(key) = down {
                        let count = if hold_key { hold_down_count } else { 1 };
                        for _ in 0..count {
                            let _ = tx.send(InputEvent::KeyUp {
                                key,
                                mods: Modifiers::default(),
                                time_ms: i.saturating_mul(INPUT_INTERVAL_MS),
                            });
                        }
                    }
                    break;
                }
                let time_ms = i.saturating_mul(INPUT_INTERVAL_MS);
                let phase = i as f64 * 0.06;
                let x = (cx + phase.cos() * rx_amp).round() as i32;
                let y = (cy + phase.sin() * ry_amp).round() as i32;
                if tx
                    .send(InputEvent::MouseMove { x, y, time_ms })
                    .is_err()
                {
                    break;
                }
                // 每 8 拍（约 128ms）发一次按键，按 unit 交替按下/抬起，
                // 让桌宠进入打字态、虚拟键盘有按下高亮，而不是静止画面。
                if hold_key && i % 8 == 0 {
                    let key = keys[0];
                    down = Some(key);
                    hold_down_count = hold_down_count.saturating_add(1);
                    if tx
                        .send(InputEvent::KeyDown {
                            key,
                            mods: Modifiers::default(),
                            repeated: false,
                            time_ms,
                        })
                        .is_err()
                    {
                        break;
                    }
                } else if !hold_key && i % 8 == 0 {
                    let unit = i / 8;
                    let key = keys[(unit / 2) as usize % keys.len()];
                    let event = if unit % 2 == 0 {
                        down = Some(key);
                        InputEvent::KeyDown {
                            key,
                            mods: Modifiers::default(),
                            repeated: false,
                            time_ms,
                        }
                    } else {
                        down = None;
                        InputEvent::KeyUp {
                            key,
                            mods: Modifiers::default(),
                            time_ms,
                        }
                    };
                    if tx.send(event).is_err() {
                        break;
                    }
                }
                i = i.saturating_add(1);
                thread::sleep(Duration::from_millis(INPUT_INTERVAL_MS));
            }
        });
    if let Err(e) = spawned {
        eprintln!("[probe] 启动按键鼠标输入线程失败：{e}");
    }
}

#[derive(Clone, Copy, Default)]
struct MemSnapshot {
    pws: usize,
    commit: usize,
}

fn memory_snapshot() -> MemSnapshot {
    // SAFETY: GetCurrentProcess 返回伪句柄；m 以正确的 cb 初始化，是本次调用的有效输出。
    unsafe {
        let mut m = PROCESS_MEMORY_COUNTERS_EX2 {
            // ★ cb 是版本号：填 EX2 的大小，系统才填 PrivateWorkingSetSize。
            cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32,
            ..Default::default()
        };
        let p = (&mut m as *mut PROCESS_MEMORY_COUNTERS_EX2)
            .cast::<PROCESS_MEMORY_COUNTERS>();
        // SAFETY: GetCurrentProcess 返回伪句柄；p 指向有效且 cb 正确的结构体。
        if GetProcessMemoryInfo(GetCurrentProcess(), p, m.cb).is_err() {
            return MemSnapshot::default();
        }
        MemSnapshot {
            pws: m.PrivateWorkingSetSize,
            commit: m.PrivateUsage,
        }
    }
}

fn cpu_time_100ns() -> Option<u64> {
    // FILETIME 全零是有效的输出初值，GetProcessTimes 会填四个字段。
    // SAFETY: FILETIME 是 POD；四个指针都指向本栈上有效的输出变量。
    let (mut creation, mut exit, mut kernel, mut user) = unsafe {
        (
            std::mem::zeroed::<FILETIME>(),
            std::mem::zeroed::<FILETIME>(),
            std::mem::zeroed::<FILETIME>(),
            std::mem::zeroed::<FILETIME>(),
        )
    };
    // SAFETY: 伪句柄无需关闭；四个 FILETIME 是本栈上的有效输出指针。
    let ok = unsafe {
        GetProcessTimes(
            GetCurrentProcess(),
            &mut creation,
            &mut exit,
            &mut kernel,
            &mut user,
        )
        .is_ok()
    };
    if !ok {
        return None;
    }
    Some(filetime_value(kernel) + filetime_value(user))
}

fn filetime_value(ft: FILETIME) -> u64 {
    ((ft.dwHighDateTime as u64) << 32) | ft.dwLowDateTime as u64
}

/// 指定线程的累计 user+kernel 时间（100ns）。同进程内打开线程不需要提权；
/// 打开或取样失败时返回 `None`，由调用方把这一轮标成拆分不可用，绝不让探针崩。
fn thread_cpu_time_100ns(tid: u32) -> Option<u64> {
    // SAFETY: OpenThread 返回的新句柄归调用方所有；下方所有分支在返回前关闭它。
    let handle = match unsafe { OpenThread(THREAD_QUERY_INFORMATION, false, tid) } {
        Ok(h) => h,
        Err(_) => return None,
    };
    // SAFETY: FILETIME 是 POD；四个 FILETIME 都指向本栈上的有效输出变量，
    // 传入的线程句柄有 THREAD_QUERY_INFORMATION 权限且在本函数内保持有效。
    let (mut creation, mut exit, mut kernel, mut user) = unsafe {
        (
            std::mem::zeroed::<FILETIME>(),
            std::mem::zeroed::<FILETIME>(),
            std::mem::zeroed::<FILETIME>(),
            std::mem::zeroed::<FILETIME>(),
        )
    };
    // SAFETY: 同上一段，句柄和 FILETIME 输出指针均有效。
    let ok = unsafe { GetThreadTimes(handle, &mut creation, &mut exit, &mut kernel, &mut user) }
        .is_ok();
    // SAFETY: handle 来自本函数的 OpenThread，且尚未关闭；关闭后不再使用。
    let _ = unsafe { CloseHandle(handle) };
    if !ok {
        return None;
    }
    Some(filetime_value(kernel) + filetime_value(user))
}

#[derive(Clone, Copy, Default)]
struct FrameCountSnapshot {
    frames: u64,
    live_frames: u64,
    live_window_paints: u64,
    browser_frames: u64,
    browser_republishes: u64,
}

fn frame_count_snapshot() -> FrameCountSnapshot {
    #[cfg(feature = "probe-metrics")]
    {
        let s = probe_metrics::snapshot();
        FrameCountSnapshot {
            frames: s.frames,
            live_frames: s.live_frames,
            live_window_paints: s.live_window_paints,
            browser_frames: s.browser_frames,
            browser_republishes: s.browser_republishes,
        }
    }
    #[cfg(not(feature = "probe-metrics"))]
    {
        FrameCountSnapshot::default()
    }
}

struct MeasureArgs {
    scene: Scene,
    warmup: Duration,
    measure: Duration,
    viewport: (u32, u32),
    viewport_rx: Option<Receiver<Result<(u32, u32), String>>>,
    idle: bool,
    stop_input: Arc<AtomicBool>,
    ui_tid: u32,
}

fn spawn_monitor(args: MeasureArgs, port: Option<u16>) {
    let spawned = thread::Builder::new()
        .name("probe-monitor".to_string())
        .spawn(move || {
            let browser_frame = match args.viewport_rx {
                None => None,
                Some(rx) => match rx.recv_timeout(Duration::from_secs(20)) {
                    Ok(Ok(dim)) => {
                        eprintln!("[probe] 浏览器源帧尺寸确认：{}x{}", dim.0, dim.1);
                        if let Some(port) = port {
                            if let Err(e) = spawn_browser_sink(port, args.viewport) {
                                eprintln!("[probe] {e}");
                                std::process::exit(3);
                            }
                        }
                        Some(dim)
                    }
                    Ok(Err(e)) => {
                        eprintln!("[probe] 浏览器源握手失败：{e}");
                        std::process::exit(3);
                    }
                    Err(_) => {
                        eprintln!("[probe] 等待浏览器源视口超时");
                        std::process::exit(3);
                    }
                },
            };

            thread::sleep(args.warmup);
            if args.idle {
                args.stop_input.store(true, Ordering::Relaxed);
                eprintln!(
                    "[probe] 已停止合成输入，等待 {IDLE_SETTLE_MS}ms 后开始空闲采样"
                );
                thread::sleep(Duration::from_millis(IDLE_SETTLE_MS));
            }
            let cpu0 = cpu_time_100ns()
                .unwrap_or_else(|| {
                    eprintln!("[probe] GetProcessTimes 失败（开始）");
                    std::process::exit(3);
                });
            let mem0 = memory_snapshot();
            let wire0 = SINK_BYTES.load(Ordering::Relaxed);
            let ui_cpu0 = thread_cpu_time_100ns(args.ui_tid);
            let counts0 = frame_count_snapshot();
            let mut max_pws = mem0.pws;
            let mut max_commit = mem0.commit;
            let start = Instant::now();
            #[cfg(feature = "probe-metrics")]
            eprintln!("[probe] MEASURE_START");
            #[cfg(feature = "probe-metrics")]
            probe_metrics::reset_browser_gap_stats();
            #[cfg(feature = "probe-metrics")]
            let stages0 = probe_metrics::stage_snapshot();
            while start.elapsed() < args.measure {
                thread::sleep(Duration::from_millis(SAMPLE_MS));
                let m = memory_snapshot();
                max_pws = max_pws.max(m.pws);
                max_commit = max_commit.max(m.commit);
            }
            let wall = start.elapsed();
            #[cfg(feature = "probe-metrics")]
            eprintln!("[probe] MEASURE_END");
            let cpu1 = cpu_time_100ns()
                .unwrap_or_else(|| {
                    eprintln!("[probe] GetProcessTimes 失败（结束）");
                    std::process::exit(3);
                });
            let mem1 = memory_snapshot();
            let wire1 = SINK_BYTES.load(Ordering::Relaxed);
            let ui_cpu1 = thread_cpu_time_100ns(args.ui_tid);
            let counts1 = frame_count_snapshot();
            #[cfg(feature = "probe-metrics")]
            let stages1 = probe_metrics::stage_snapshot();
            #[cfg(feature = "probe-metrics")]
            let (gap_count, gap_p50_ms, gap_p95_ms, gap_max_ms) = {
                let gaps = probe_metrics::browser_gap_stats();
                (gaps.count, gaps.p50_ms, gaps.p95_ms, gaps.max_ms)
            };
            #[cfg(not(feature = "probe-metrics"))]
            let (gap_count, gap_p50_ms, gap_p95_ms, gap_max_ms): (u64, f64, f64, f64) =
                (0, 0.0, 0.0, 0.0);
            let wall_s = wall.as_secs_f64().max(0.001);
            let cpu_s = cpu1.saturating_sub(cpu0) as f64 / 10_000_000.0;
            let core_pct = cpu_s / wall_s * 100.0;
            let (ui_core_pct, other_core_pct) = match (ui_cpu0, ui_cpu1) {
                (Some(a), Some(b)) => {
                    let ui_s = b.saturating_sub(a) as f64 / 10_000_000.0;
                    let pct = ui_s / wall_s * 100.0;
                    (pct, (core_pct - pct).max(0.0))
                }
                _ => {
                    eprintln!("[probe] UI 线程 CPU 拆分不可用（OpenThread/GetThreadTimes 失败）");
                    (0.0, 0.0)
                }
            };
            let ncpu = thread::available_parallelism()
                .map(|n| n.get())
                .unwrap_or(1)
                .max(1);
            let total_pct = core_pct / ncpu as f64;
            let wire_mbps = wire1.saturating_sub(wire0) as f64 / MB / wall_s;
            let overlay_mb = windui::platform::overlay_buffer_bytes() as f64 / MB;
            let parked = windui::platform::overlay_is_parked();
            let cache_mb = mem_stats::render_cache_bytes() as f64 / MB;
            let pet = mem_stats::pet_detail();
            let pet_mb = pet.total() as f64 / MB;
            let frames_per_s =
                counts1.frames.saturating_sub(counts0.frames) as f64 / wall_s;
            let live_frames_per_s =
                counts1.live_frames.saturating_sub(counts0.live_frames) as f64 / wall_s;
            let live_window_paints_per_s =
                counts1
                    .live_window_paints
                    .saturating_sub(counts0.live_window_paints) as f64
                    / wall_s;
            let browser_frames_per_s =
                counts1.browser_frames.saturating_sub(counts0.browser_frames) as f64 / wall_s;
            let browser_republishes_per_s = counts1
                .browser_republishes
                .saturating_sub(counts0.browser_republishes) as f64
                / wall_s;
            let browser_frame_text = browser_frame
                .map(|(w, h)| format!("{w}x{h}"))
                .unwrap_or_else(|| "unused".to_string());
            println!(
                "RESULT scene={} mode={} effects={} idle={} cpu_core_pct={:.2} cpu_total_pct={:.2} \
                 cpu_ui_core_pct={:.2} cpu_other_core_pct={:.2} cpu_split={} \
                 frames_per_s={:.1} live_frames_per_s={:.1} \
                 live_window_paints_per_s={:.1} browser_frames_per_s={:.1} browser_republishes_per_s={:.1} \
                 browser_gap_count={} browser_gap_p50_ms={:.2} browser_gap_p95_ms={:.2} \
                 browser_gap_max_ms={:.2} probe_metrics={} \
                 cpu_seconds={:.2} wall_s={:.2} pws_mb={:.2} commit_mb={:.2} \
                 pws_max_mb={:.2} commit_max_mb={:.2} overlay_mb={:.2} overlay_parked={} \
                 render_cache_mb={:.2} pet_mb={:.2} browser_frame={} wire_mb_s={:.2}",
                args.scene.name,
                match args.scene.mode {
                    LiveMode::Desktop => "desktop",
                    LiveMode::Window => "window",
                    LiveMode::Browser => "browser",
                },
                args.scene.effects,
                args.idle,
                core_pct,
                total_pct,
                ui_core_pct,
                other_core_pct,
                if ui_cpu0.is_some() && ui_cpu1.is_some() { "ok" } else { "unavailable" },
                frames_per_s,
                live_frames_per_s,
                live_window_paints_per_s,
                browser_frames_per_s,
                browser_republishes_per_s,
                gap_count,
                gap_p50_ms,
                gap_p95_ms,
                gap_max_ms,
                cfg!(feature = "probe-metrics"),
                cpu_s,
                wall_s,
                mem1.pws as f64 / MB,
                mem1.commit as f64 / MB,
                max_pws as f64 / MB,
                max_commit as f64 / MB,
                overlay_mb,
                parked,
                cache_mb,
                pet_mb,
                browser_frame_text,
                wire_mbps,
            );
            #[cfg(feature = "probe-metrics")]
            {
                let wall_ns = wall.as_nanos().max(1) as f64;
                let pct = |ns: u64| ns as f64 / wall_ns * 100.0;
                let each = |ns: u64, calls: u64| {
                    if calls == 0 {
                        0.0
                    } else {
                        ns as f64 / 1e6 / calls as f64
                    }
                };
                let frame_ns = stages1.frame_ns.saturating_sub(stages0.frame_ns);
                let frame_calls = stages1.frame_calls.saturating_sub(stages0.frame_calls);
                let render_ns = stages1.render_ns.saturating_sub(stages0.render_ns);
                let render_calls = stages1.render_calls.saturating_sub(stages0.render_calls);
                let beat_ns = stages1.live_beat_ns.saturating_sub(stages0.live_beat_ns);
                let beat_calls = stages1.live_beat_calls.saturating_sub(stages0.live_beat_calls);
                let publish_ns = stages1.publish_ns.saturating_sub(stages0.publish_ns);
                let publish_calls = stages1.publish_calls.saturating_sub(stages0.publish_calls);
                let prep_ns = stages1.prep_ns.saturating_sub(stages0.prep_ns);
                let prep_calls = stages1.prep_calls.saturating_sub(stages0.prep_calls);
                let draw_ns = stages1.draw_ns.saturating_sub(stages0.draw_ns);
                let draw_calls = stages1.draw_calls.saturating_sub(stages0.draw_calls);
                let unpremul_ns = stages1.unpremul_ns.saturating_sub(stages0.unpremul_ns);
                let unpremul_calls =
                    stages1.unpremul_calls.saturating_sub(stages0.unpremul_calls);
                let publish_io_ns = stages1.publish_io_ns.saturating_sub(stages0.publish_io_ns);
                let publish_io_calls =
                    stages1.publish_io_calls.saturating_sub(stages0.publish_io_calls);
                println!(
                    "STAGES frame={:.2}ms/{} ({:.1}%) render={:.2}ms/{} ({:.1}%) live_beat={:.2}ms/{} ({:.1}%) publish={:.2}ms/{} ({:.1}%) prep={:.2}ms/{} draw={:.2}ms/{} unpremul={:.2}ms/{} publish_io={:.2}ms/{}",
                    each(frame_ns, frame_calls),
                    frame_calls,
                    pct(frame_ns),
                    each(render_ns, render_calls),
                    render_calls,
                    pct(render_ns),
                    each(beat_ns, beat_calls),
                    beat_calls,
                    pct(beat_ns),
                    each(publish_ns, publish_calls),
                    publish_calls,
                    pct(publish_ns),
                    each(prep_ns, prep_calls),
                    prep_calls,
                    each(draw_ns, draw_calls),
                    draw_calls,
                    each(unpremul_ns, unpremul_calls),
                    unpremul_calls,
                    each(publish_io_ns, publish_io_calls),
                    publish_io_calls,
                );
            }
            flush_stdout();
            std::process::exit(0);
        });
    if let Err(e) = spawned {
        die(&format!("启动采样线程失败：{e}"));
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("--sink") {
        run_sink(&args[1..]);
    }
    if args.iter().any(|a| a == "-h" || a == "--help") {
        println!("{}", usage());
        return;
    }
    let opts = match parse_args(&args) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("[probe] 参数错误：{e}\n\n{}", usage());
            std::process::exit(2);
        }
    };
    ensure_no_running_curseen();

    let base = match &opts.config {
        Some(path) => match load_base_config(path) {
            Ok(cfg) => {
                println!("[probe] 基础配置：{}", path.display());
                Some(cfg)
            }
            Err(e) => {
                if path.exists() {
                    die(&e);
                }
                println!("[probe] 未找到基础配置（{}），使用程序默认值", path.display());
                None
            }
        },
        None => None,
    };
    let mut config = build_config(base.as_ref(), opts.scene, opts.idle);
    let port = if opts.scene.mode == LiveMode::Browser {
        match free_loopback_port() {
            Ok(p) => {
                config.live.browser_port = p;
                println!("[probe] 浏览器源临时端口：{p}");
                Some(p)
            }
            Err(e) => die(&e),
        }
    } else {
        None
    };
    // SAFETY: GetCurrentThreadId 无前置条件，只返回调用线程的系统 ID。
    let ui_tid = unsafe { GetCurrentThreadId() };

    let screen = virtual_screen().or_fallback();
    let map = WorldMap::new(screen);
    let dpi = map.dpi();
    let mut runtime = Runtime::new(config);
    runtime.set_screen(screen);
    runtime.prepare_keyboard_pet_skin();
    runtime.frame();
    runtime.render();
    let region = runtime.overlay_content_region();
    let live_bounds = LiveTarget::VirtualKeyboard.content_bounds(&runtime);
    let (logical_w, logical_h) = map.logical_size();

    println!(
        "[probe] 场景={} 模式={:?} 鼠标特效={} 空闲态={} 屏幕={}x{}@({},{}) dpi={:.2} 逻辑窗={}x{}",
        opts.scene.name,
        opts.scene.mode,
        opts.scene.effects,
        opts.idle,
        screen.w,
        screen.h,
        screen.x,
        screen.y,
        dpi,
        logical_w,
        logical_h
    );
    println!(
        "[probe] 覆盖层初始区域={}x{}@({},{}) 直播包围盒={:?}",
        region.w, region.h, region.x, region.y, live_bounds
    );
    println!(
        "[probe] 热身 {:.0}s，采样 {:.0}s；只量本进程，浏览器源另起只读 socket 子进程",
        opts.warmup.as_secs_f64(),
        opts.measure.as_secs_f64()
    );
    flush_stdout();

    let (input_tx, input_rx): (Sender<InputEvent>, Receiver<InputEvent>) = mpsc::channel();
    let (viewport_tx, viewport_rx) = mpsc::channel::<Result<(u32, u32), String>>();
    let stop_input = Arc::new(AtomicBool::new(false));
    if let Some(p) = port {
        spawn_input(input_tx, screen, Arc::clone(&stop_input));
        spawn_viewport_probe(p, opts.viewport.0, opts.viewport.1, viewport_tx);
    } else {
        spawn_input(input_tx, screen, Arc::clone(&stop_input));
    }
    spawn_monitor(
        MeasureArgs {
            scene: opts.scene,
            warmup: opts.warmup,
            measure: opts.measure,
            viewport: opts.viewport,
            viewport_rx: port.map(|_| viewport_rx),
            idle: opts.idle,
            stop_input,
            ui_tid,
        },
        port,
    );

    let runtime = Rc::new(RefCell::new(runtime));
    run_overlay(runtime, input_rx);
    // run_overlay 正常永不返回；采样线程会在量完后自己退出进程。
    std::process::exit(0);
}
