//! 浏览器源输出：把虚拟键盘推给直播软件的「浏览器源」。
//!
//! ## 为什么是它
//!
//! 用户的目标是「桌面上完全看不见键盘，但直播画面里有」。窗口做不到（屏外/隐藏/最小化/
//! `WDA_EXCLUDEFROMCAPTURE` 四条全部真机判废）；虚拟摄像头这条，直播姬的摄像头列表
//! **不认 DShow 设备**（实测）。而直播姬/OBS 都带 CEF 的**浏览器源**：它在后台
//! 离屏渲染，桌面上不出窗口，而且**支持透明**（不需要色键）。
//!
//! ## 形状
//!
//! 进程内起一个只监听 `127.0.0.1` 的 HTTP 服务：
//!
//! - `GET /` → 内置页面（canvas + `fetch` 流）
//! - `GET /frames` → 先发 8 字节头（`u32 w` / `u32 h`，小端），随后是定长原始 RGBA 帧
//! （straight alpha：`DibTarget` 出来是预乘的，[`publish_from`] 统一反预乘一次）。
//!
//! **不做 JPEG/PNG 编码**：本地回环带宽白送（742×198×4 ≈ 588 KB/帧 @30fps ≈ 17.6 MB/s），
//! 换来的是零编解码开销 + 像素级透明，不引入任何新依赖。
//!
//! ## 帧从哪来
//!
//! 不在这里画键帽：`live_draw_list` 由覆盖层的帧引擎（`frame.rs::render`）算好，本模块只在
//! 「直播帧脏标记被排空」的那一拍把它渲成位图（与合成窗同一条 `translate_offset` 路径）。
//! 静止时不出帧——与「静止零功耗」同一条口径。

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::runtime::layer::LiveTarget;
use crate::runtime::Runtime;

const PAGE: &str = include_str!("web_out.html");

struct Frame {
    w: u32,
    h: u32,
    /// 定长 `w*h*4`，straight-alpha RGBA。
    data: Vec<u8>,
}

struct Inner {
    frame: Option<Arc<Frame>>,
    seq: u64,
    closed: bool,
    /// 页面报上来的**视口**像素（`innerWidth×dpr`，`innerHeight×dpr`）：帧按它出，
    /// canvas 就与显示 1:1，不会被浏览器二次缩放。`None` = 还没有客户端连过。
    viewport: Option<(u32, u32)>,
    /// 视口变化的代数：运行时比它就知道"该按新尺寸重出一帧"（键盘静止时没人催帧）。
    box_epoch: u64,
}

/// 最新一帧的共享槽：渲染线程 `publish`，HTTP 线程 `wait_new`。
pub(crate) struct FrameHub {
    inner: Mutex<Inner>,
    cv: Condvar,
}

impl FrameHub {
    pub(crate) fn new() -> Arc<Self> {
        Arc::new(Self {
            inner: Mutex::new(Inner {
                frame: None,
                seq: 0,
                closed: true,
                viewport: None,
                box_epoch: 0,
            }),
            cv: Condvar::new(),
        })
    }

    /// 记下页面视口（像素）。变了才推进代数——`serve_frames` 每个连接都带一次尺寸，
    /// 不变就重出一帧纯属浪费。
    fn set_box(&self, w: u32, h: u32) {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if g.viewport != Some((w, h)) {
            g.viewport = Some((w, h));
            g.box_epoch = g.box_epoch.wrapping_add(1);
        }
    }

    fn box_size(&self) -> Option<(u32, u32)> {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .viewport
    }

    pub(crate) fn box_epoch(&self) -> u64 {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .box_epoch
    }

    /// 发布一帧，返回被顶掉的**旧帧数据**供调用方复用（背压配套）：
    /// 浏览器线程不再持有引用时（`Arc::try_unwrap` 成功）才拿得回来——拿不回
    /// （`None`）就正常丢，下一帧照常分配。
    fn publish(&self, w: u32, h: u32, data: Vec<u8>) -> Option<Vec<u8>> {
        if data.len() != (w as usize) * (h as usize) * 4 {
            return None;
        }
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let old = g
            .frame
            .take()
            .and_then(|arc| Arc::try_unwrap(arc).ok().map(|f| f.data));
        g.frame = Some(Arc::new(Frame { w, h, data }));
        g.seq = g.seq.wrapping_add(1);
        g.closed = false;
        self.cv.notify_all();
        old
    }

    /// 停掉输出：等着的连接会收到 `closed` 并断开（页面的重连循环会一直等，直到重新开）。
    fn clear(&self) {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        g.frame = None;
        g.seq = g.seq.wrapping_add(1);
        g.closed = true;
        self.cv.notify_all();
    }

    pub(crate) fn has_frame(&self) -> bool {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .frame
            .is_some()
    }

    fn is_closed(&self) -> bool {
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).closed
    }

    /// 等一帧比 `last` 新的；超时返回 `None`（调用方继续等，别把页面踢掉）。
    fn wait_new(&self, last: u64, timeout: Duration) -> Option<(u64, Arc<Frame>)> {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let deadline = Instant::now() + timeout;
        loop {
            if g.seq != last {
                return g.frame.clone().map(|f| (g.seq, f));
            }
            let now = Instant::now();
            if now >= deadline {
                return None;
            }
            g = self
                .cv
                .wait_timeout(g, deadline - now)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
    }
}

/// 运行中的本地服务。`Drop` = 停 accept + 叫醒 + 收线程。
pub(crate) struct Server {
    /// **优先**端口（= 配置里的值）：对账拿它比，看不懂回退后的实际端口。
    desired: u16,
    /// 实际绑定成功的端口（首选被占时顺延）。
    port: u16,
    stop: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}

/// 首选端口被占时向后顺延的个数（含首选共 10 个候选）。
///
/// ★ 普适性：别人的电脑上 8765 很可能早被别的程序占着（开发工具、其它直播脚本……）。
/// 一个固定端口 + 无声失败 = 新用户第一次用就是空白画面。顺延后把**实际**地址复制给
/// 用户，功能就自愈了。
const PORT_FALLBACK_TRIES: u16 = 10;

impl Server {
    pub(crate) fn start(desired: u16, hub: Arc<FrameHub>) -> std::io::Result<Server> {
        // 首选 → 顺延。只绑定 127.0.0.1；端口全部被占才报错（上层 3 秒后重试）。
        let mut listener = None;
        let mut actual = desired;
        if desired == 0 {
            // 0 的语义是让操作系统分配空闲端口（测试/临时集成会用）；
            // 不能跳过 0 后从 1 开始逐个尝试特权/常用端口。
            let l = TcpListener::bind(("127.0.0.1", 0))?;
            actual = l.local_addr()?.port();
            listener = Some(l);
        } else {
            for off in 0..PORT_FALLBACK_TRIES {
                let p = desired.saturating_add(off);
                match TcpListener::bind(("127.0.0.1", p)) {
                    Ok(l) => {
                        actual = p;
                        listener = Some(l);
                        break;
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => continue,
                    Err(e) => return Err(e),
                }
            }
        }
        let listener = listener.ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::AddrInUse,
                format!("127.0.0.1:{desired} 起连续 {PORT_FALLBACK_TRIES} 个端口都被占用"),
            )
        })?;
        if actual != desired {
            log::warn!(
                "浏览器源：端口 {desired} 被占用，改用 {actual}（面板「复制地址」给的是后者）"
            );
        }
        listener.set_nonblocking(true)?;
        let stop = Arc::new(AtomicBool::new(false));
        let st = stop.clone();
        let join = std::thread::Builder::new()
            .name("curseen-web-out".into())
            .spawn(move || accept_loop(listener, hub, st))?;
        Ok(Server {
            desired,
            port: actual,
            stop,
            join: Some(join),
        })
    }

    pub(crate) fn port(&self) -> u16 {
        self.port
    }

    /// 拿配置里的**优先**端口对账：回退后的实际端口不参与"是否要重启"的判断。
    pub(crate) fn desired(&self) -> u16 {
        self.desired
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        // 叫醒阻塞在 accept 上的线程（非阻塞轮询下这只是一次普通连接，随后自己退出）。
        let _ = TcpStream::connect(("127.0.0.1", self.port));
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

/// 当前活跃连接数（W1）。上限 [`MAX_CONNS`]：本机任意进程可连 127.0.0.1，
/// 无上限时"连上不发数据/不读"能各占一条永久线程。
static CONNS: AtomicUsize = AtomicUsize::new(0);
/// 最多同时服务的连接数。直播页只有一个，8 留足重连/多标签的余量。
const MAX_CONNS: usize = 8;

/// 连接计数守卫：drop 时归还名额，异常/提前 return 都不漏。
struct ConnGuard;
impl Drop for ConnGuard {
    fn drop(&mut self) {
        CONNS.fetch_sub(1, Ordering::Relaxed);
    }
}

fn accept_loop(listener: TcpListener, hub: Arc<FrameHub>, stop: Arc<AtomicBool>) {
    while !stop.load(Ordering::SeqCst) {
        match listener.accept() {
            Ok((mut sock, _)) => {
                // 先占名额再起线程：满了就关闭这条连接（写一句 503 让页面知道要重连）。
                if CONNS
                    .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
                        (n < MAX_CONNS).then_some(n + 1)
                    })
                    .is_err()
                {
                    let _ = sock.write_all(
                        b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    );
                    continue;
                }
                let hub = hub.clone();
                let spawned = std::thread::Builder::new()
                    .name("web-out-conn".into())
                    .spawn(move || {
                        let _guard = ConnGuard; // 线程退出（含 panic 前的 return）必归还
                        handle(sock, hub);
                    });
                if let Err(e) = spawned {
                    CONNS.fetch_sub(1, Ordering::Relaxed); // 起线程失败：立刻还名额
                    log::warn!("直播帧服务连接线程启动失败: {e}");
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(40));
            }
            Err(_) => break,
        }
    }
}

fn handle(mut sock: TcpStream, hub: Arc<FrameHub>) {
    let _ = sock.set_nodelay(true);
    // ★ 读写超时（W1）：过去读请求头、写帧都没有超时，"连上不发数据"或"不读帧"
    // 的本机连接能各占一条线程到天荒地老。读 2s（请求头很小）、写 5s（慢客户端断开）。
    let _ = sock.set_read_timeout(Some(Duration::from_secs(2)));
    let _ = sock.set_write_timeout(Some(Duration::from_secs(5)));
    let mut buf = [0u8; 4096];
    let mut n = 0usize;
    // 只读到请求头结束：GET 请求没有 body。
    while n < buf.len() {
        match sock.read(&mut buf[n..]) {
            Ok(0) => return,
            Ok(k) => {
                n += k;
                if buf[..n].windows(4).any(|w| w == b"\r\n\r\n") {
                    break;
                }
            }
            Err(_) => return,
        }
    }
    let head = String::from_utf8_lossy(&buf[..n]);
    let path = head
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .unwrap_or("/");
    let (route, query) = path.split_once('?').unwrap_or((path, ""));

    if route == "/frames" || route == "/frames/" {
        // 页面每（重）连一次都带视口尺寸：按它出帧才能真正 1:1。
        if let Some(b) = parse_box(query) {
            hub.set_box(b.0, b.1);
        }
        serve_frames(sock, hub);
    } else if path == "/" || path.starts_with("/?") {
        let mut head = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\n\
             Cache-Control: no-store\r\nConnection: close\r\nContent-Length: {}\r\n\r\n",
            PAGE.len()
        )
        .into_bytes();
        head.extend_from_slice(PAGE.as_bytes());
        let _ = sock.write_all(&head);
    } else {
        let _ = sock
            .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
    }
}

fn serve_frames(mut sock: TcpStream, hub: Arc<FrameHub>) {
    let mut last = 0u64;
    let mut size: Option<(u32, u32)> = None;
    loop {
        let Some((seq, frame)) = hub.wait_new(last, Duration::from_millis(400)) else {
            // 超时：直播页还开着但键盘静止（正常）。关掉输出时要主动断开。
            if hub.is_closed() {
                return;
            }
            // 还没出过帧（刚开）→ 继续等；出过帧 → 继续挂着等下一帧。
            continue;
        };
        if size.is_none() {
            let head = "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\n\
                        Cache-Control: no-store\r\nConnection: close\r\n\
                        Transfer-Encoding: chunked\r\n\r\n";
            let hdr = [(frame.w).to_le_bytes(), (frame.h).to_le_bytes()].concat();
            if sock.write_all(head.as_bytes()).is_err() || write_chunk(&mut sock, &hdr).is_err() {
                return;
            }
            size = Some((frame.w, frame.h));
        } else if size != Some((frame.w, frame.h)) {
            // 键盘换了方案/缩放：尺寸变了。断开让页面重连，用新尺寸重新开流
            // （浏览器 canvas 的尺寸只在连接建立时定一次）。
            return;
        }
        if write_chunk(&mut sock, &frame.data).is_err() {
            return;
        }
        last = seq;
    }
}

fn write_chunk(sock: &mut TcpStream, data: &[u8]) -> std::io::Result<()> {
    sock.write_all(format!("{:X}\r\n", data.len()).as_bytes())?;
    sock.write_all(data)?;
    sock.write_all(b"\r\n")
}

/// 把预乘 RGBA 反成 straight RGBA（浏览器 `ImageData` 要后者）。
fn unpremultiply(buf: &mut [u8]) {
    for px in buf.chunks_exact_mut(4) {
        let a = px[3] as u32;
        if a == 0 {
            px[0] = 0;
            px[1] = 0;
            px[2] = 0;
        } else if a < 255 {
            for c in &mut px[..3] {
                *c = ((u32::from(*c) * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }
}

/// 还没有页面连过时的兜底倍率：2×（物理像素）。
///
/// ★ 只用于「面板先有个数可显示」和「首帧还没拿到视口」这两处；**实际出帧的倍率
/// 一律由 [`frame_scale`] 从帧尺寸反解**。把它当常数落进渲染路径，就是早期版本
/// 的缺陷（帧跟视口走、内容不跟）。
const OUT_SCALE: f32 = 2.0;

/// 当前键盘该输出多大的帧（像素）。
///
/// ★ 唯一来源：键帽包围盒 × [`OUT_SCALE`]——换方案、改键帽尺寸都会得到不同的值。
/// 这条尺寸同时是**面板上「来源尺寸」那一行**给的数字（直播软件里浏览器源的宽高照填，
/// 键盘正好铺满），所以发布路径与展示路径必须同源，不许各算一遍。
pub(crate) fn output_size(
    rt: &Runtime,
    target: LiveTarget,
) -> Option<(u32, u32)> {
    let (_, _, bw, bh) = target.content_bounds(rt)?;
    Some(frame_px(bw, bh))
}

/// 包围盒（世界物理像素）→ 帧像素。发布与展示共用这一条换算。
fn frame_px(bw: f32, bh: f32) -> (u32, u32) {
    (
        (bw * OUT_SCALE).round().max(1.0) as u32,
        (bh * OUT_SCALE).round().max(1.0) as u32,
    )
}

/// 帧像素上限：4 M px（≈16 MB/帧）。浏览器源开成 4K 时不至于每帧拷几百 MB。
const MAX_FRAME_PX: f32 = 4_000_000.0;
/// 跟随视口时的缩放范围：太小/太大都按边界夹，避免异常视口把帧撑爆或缩没。
const FIT_SCALE_MIN: f32 = 0.25;
const FIT_SCALE_MAX: f32 = 4.0;

/// 页面上报的视口 → 帧像素（**保持键盘包围盒的宽高比**，页面那边再 contain 一次就是 1:1）。
///
/// ★ 为什么要跟视口走（用户实测「放大以后浏览器源清晰度下降」）：帧原先**只**
/// 按 `包围盒×2` 出，而页面把帧 `contain` 进直播软件的来源宽高。只要来源宽高与
/// `包围盒×2` 不等（OBS 里拉大、或改了键帽大小/整体缩放却忘了改来源尺寸），浏览器
/// 就要二次缩放——放大即糊，缩小时非整数比也会发虚。按视口出帧后，页面上的缩放比
/// 恒为 1，任何来源尺寸都清晰；「来源尺寸」那一行退化成"照填更好，不填也不糊"。
///
/// `box = None`（还没有客户端连过）→ 回落到 `包围盒×2`（与旧行为一致，面板也有数可显示）。
fn frame_px_in(bw: f32, bh: f32, box_size: Option<(u32, u32)>) -> (u32, u32) {
    let Some((bw_px, bh_px)) = box_size else {
        let (mut w, mut h) = frame_px(bw, bh);
        // 没有 viewport 也不能绕过 4M px 字节预算（异常大的包围盒/配置）。
        if (w as f32) * (h as f32) > MAX_FRAME_PX {
            let k = (MAX_FRAME_PX / ((w as f32) * (h as f32))).sqrt();
            w = ((w as f32) * k).round().max(1.0) as u32;
            h = ((h as f32) * k).round().max(1.0) as u32;
        }
        return (w, h);
    };
    let (bw_px, bh_px) = (bw_px as f32, bh_px as f32);
    let s = (bw_px / bw)
        .min(bh_px / bh)
        .clamp(FIT_SCALE_MIN, FIT_SCALE_MAX);
    let mut w = (bw * s).round().max(1.0);
    let mut h = (bh * s).round().max(1.0);
    if w * h > MAX_FRAME_PX {
        let k = (MAX_FRAME_PX / (w * h)).sqrt();
        w = (w * k).round().max(1.0);
        h = (h * k).round().max(1.0);
    }
    (w as u32, h as u32)
}

/// 帧像素 → 内容倍率：**必须由实际帧尺寸反解**，不能写成常数。
///
/// ★ 早期版本让帧跟着视口走，倍率却留在写死的 2×——帧 1920 时
/// 内容只画到 `2×包围盒`（出厂 ansi_104 ≈ 1484），右边一条全透明；倍率一旦小于 2
/// （把「缩放」拉大，或来源框变小），内容又超出帧被裁。帧与内容必须同源：
/// 宽/高各算一次取小值，四舍五入留的 1px 余量落在帧边（宁可留一条透明，不可裁边）。
fn frame_scale(w: u32, h: u32, bw: f32, bh: f32) -> f32 {
    (w as f32 / bw).min(h as f32 / bh)
}

/// 从 `/frames?...&w=1920&h=520&t=...` 里取视口像素；缺项/越界一律当没报。
fn parse_box(query: &str) -> Option<(u32, u32)> {
    let mut w = None;
    let mut h = None;
    for kv in query.split('&') {
        let Some((k, v)) = kv.split_once('=') else {
            continue;
        };
        let Ok(n) = v.trim().parse::<u32>() else {
            continue;
        };
        match k.trim() {
            "w" => w = Some(n),
            "h" => h = Some(n),
            _ => {}
        }
    }
    match (w, h) {
        (Some(w), Some(h)) if (16..=8192).contains(&w) && (16..=8192).contains(&h) => Some((w, h)),
        _ => None,
    }
}

/// 把一份 `DrawList` 按「世界物理坐标 − 包围盒原点」渲进 RGBA 缓冲。
///
/// ★ 倍率必须由调用方给（[`frame_scale`] 从**实际帧尺寸**反解），并且**两条路同时给对**
/// （两次真机各踩一半）：
/// - 图元（键帽）：画布 `make_canvas(.., scale)`；
/// - **文字**：引擎 `set_scale(scale)`——画布的 scale 不作用到文字，漏了这一行
/// 就是"键帽放大了、字还是原大小"，字还钉在键帽左上角，看起来像整体偏移
/// （真机第二次反馈）。`translate_offset` 保持 1:1，坐标都交给这两处。
/// - 写成常数（旧版 2.0）= 帧一大就只填一角、帧一小就裁边；两边都乘 = 倍率平方。
fn render_into(
    list: &crate::core::draw::DrawList,
    engine: &mut windui::text::DWriteEngine,
    buf: &mut [u8],
    size: (u32, u32),
    origin: (f32, f32),
    scale: f32,
) {
    use windui::render::{DibTarget, RenderTarget};
    let (w, h) = size;
    let (bx, by) = origin;
    let mut target = DibTarget::new(buf, w, h);
    use windui::text::TextEngine as _;
    engine.set_scale(scale);
    let mut canvas = target.make_canvas(engine, scale);
    crate::runtime::render::translate_offset(list, &mut *canvas, 1.0, -bx, -by);
}

/// 把当前 `live_draw_list` 渲成带 alpha 的位图并发布。
///
/// ★ 尺寸/原点与合成窗同一来源（`vk.layout_world_bounds`），只是这次底色不画——
/// 键帽以外 alpha=0，直播软件里透出场景背景，不需要色键。
///
/// 返回 `Some((w,h))` 当且仅当**帧尺寸刚刚变过**（调用方拿它回灌面板的「来源尺寸」；
/// 尺寸没变时不重复刷信号）。
pub(crate) fn publish_from(rt: &Runtime, target: LiveTarget) -> Option<(u32, u32)> {
    let Some((bx, by, bw, bh)) = target.content_bounds(rt) else {
        rt.web_frames_for(target).clear();
        return None;
    };
    let (w, h) = frame_px_in(bw, bh, rt.web_frames_for(target).box_size());
    // ★ 倍率与帧同源：帧可能是「视口容器」或「包围盒×2」，两者算出来的倍率不同；
    // 渲染路径必须用前者反解，否则内容与帧脱钩（早期版本的缺陷）。
    let scale = frame_scale(w, h, bw, bh);
    // 帧缓冲复用：优先重填上一帧被顶掉的 Vec（publish 返回值），尺寸变了也保
    // 容量（resize 只在变长时重分配）；池空（浏览器持引用/首帧）才全新分配。
    let needed = (w as usize) * (h as usize) * 4;
    let mut buf = rt
        .web_frame_reuse_for(target)
        .borrow_mut()
        .take()
        .unwrap_or_else(|| Vec::with_capacity(needed));
    buf.clear();
    buf.resize(needed, 0);
    {
        let mut slot = rt.web_text.borrow_mut();
        let engine = slot.get_or_insert_with(windui::text::DWriteEngine::new);
        render_into(
            rt.live_draw_list_for(target),
            engine,
            &mut buf,
            (w, h),
            (bx, by),
            scale,
        );
    }
    unpremultiply(&mut buf);
    let changed = rt.web_last_size_for(target).get() != (w, h);
    if changed {
        rt.web_last_size_for(target).set((w, h));
        log::info!("浏览器源：发布 {}x{} 帧（{}）", w, h, target.title());
    }
    let old = rt.web_frames_for(target).publish(w, h, buf);
    *rt.web_frame_reuse_for(target).borrow_mut() = old;
    changed.then_some((w, h))
}

/// 开/关/换端口对账（挂在覆盖层的 33ms 轮询上，与直播窗同一个节拍）。
///
/// 绑定失败（端口被占）不是致命的：记一次日志，3 秒后再试；期间不影响其它功能。
pub(crate) fn sync(rt: &std::rc::Rc<std::cell::RefCell<Runtime>>, target: LiveTarget) {
    let (want, port) = {
        let r = rt.borrow();
        let s = target.settings(&r);
        (s.browser_active(), s.browser_port)
    };
    // 借用拆分：先读出服务/重试/帧槽的当前值，再对 Runtime 可变借用写回，
    // 避免同一表达式里既持有 web_server 的不可变引用又要 &mut r。
    let (running, same, retry_at, frames) = {
        let r = rt.borrow();
        let srv = match target {
            LiveTarget::VirtualKeyboard => r.web_server.as_ref(),
            LiveTarget::KeyboardPet => r.pet_web_server.as_ref(),
        };
        let same = srv.map(|s| s.desired() == port).unwrap_or(false);
        let retry = match target {
            LiveTarget::VirtualKeyboard => r.web_retry_at,
            LiveTarget::KeyboardPet => r.pet_web_retry_at,
        };
        (srv.is_some(), same, retry, r.web_frames_for(target).clone())
    };
    if running {
        if want && same {
            return;
        }
        let stop_url = target.settings(&rt.borrow()).browser_url();
        {
            let mut r = rt.borrow_mut();
            match target {
                LiveTarget::VirtualKeyboard => r.web_server = None,
                LiveTarget::KeyboardPet => r.pet_web_server = None,
            }
        }
        frames.clear();
        rt.borrow_mut().panel_set_live_url(target, stop_url);
    }
    if !want {
        return;
    }
    let now = Instant::now();
    if let Some(next) = retry_at {
        if now < next {
            return;
        }
    }
    match Server::start(port, frames) {
        Ok(srv) => {
            let url = format!("http://127.0.0.1:{}/", srv.port());
            log::info!("浏览器源：{} 已监听 {url}", target.title());
            rt.borrow_mut().panel_set_live_url(target, url);
            let mut r = rt.borrow_mut();
            match target {
                LiveTarget::VirtualKeyboard => {
                    r.web_server = Some(srv);
                    r.web_retry_at = None;
                }
                LiveTarget::KeyboardPet => {
                    r.pet_web_server = Some(srv);
                    r.pet_web_retry_at = None;
                }
            }
        }
        Err(e) => {
            log::warn!(
                "浏览器源：{} 端口 {} 绑定失败：{}（3 秒后重试）",
                target.title(), port, e
            );
            let mut r = rt.borrow_mut();
            match target {
                LiveTarget::VirtualKeyboard => r.web_retry_at = Some(now + Duration::from_secs(3)),
                LiveTarget::KeyboardPet => r.pet_web_retry_at = Some(now + Duration::from_secs(3)),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::config::{Config, LiveMode};

    #[test]
    fn first_frame_without_viewport_is_still_bounded() {
        let (w, h) = frame_px_in(10_000.0, 10_000.0, None);
        assert!((w as u64) * (h as u64) <= MAX_FRAME_PX as u64);
        assert!(w > 0 && h > 0);
    }

    /// 帧内非透明像素的包围盒 `(x0, y0, x1, y1)`；整帧透明返回 `None`。
    fn ink_box(f: &Frame) -> Option<(usize, usize, usize, usize)> {
        let (w, h) = (f.w as usize, f.h as usize);
        let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0usize, 0usize);
        let mut any = false;
        for y in 0..h {
            for x in 0..w {
                if f.data[(y * w + x) * 4 + 3] != 0 {
                    any = true;
                    x0 = x0.min(x);
                    x1 = x1.max(x);
                    y0 = y0.min(y);
                    y1 = y1.max(y);
                }
            }
        }
        any.then_some((x0, y0, x1, y1))
    }

    /// 内容包围盒占帧的比例（宽, 高）。写死倍率时它会明显小于 1。
    fn coverage(f: &Frame) -> (f32, f32) {
        let Some((x0, y0, x1, y1)) = ink_box(f) else {
            return (0.0, 0.0);
        };
        (
            (x1 + 1 - x0) as f32 / f.w as f32,
            (y1 + 1 - y0) as f32 / f.h as f32,
        )
    }

    /// ★ 回归（真机）：推给浏览器的帧里，键帽必须**铺满整帧**。
    ///
    /// 真机现象是"键盘只占画面左上角一小块、其余透明"——根因是帧按 2× 分配、绘制却按
    /// 1× 落笔（倍率只给了一边）。这条用例量的是**内容包围盒占帧的比例**：1× 落笔时
    /// 宽高各只有一半（≈0.5），两边都乘又会画到帧外。判据取 0.95，跑得动也留得下
    /// 键帽自带的 1–2 像素余量。
    #[test]
    fn published_frame_is_filled_by_the_keyboard() {
        let mut rt = Runtime::new(Config::default());
        rt.config.virtual_keyboard.enabled = true;
        rt.config.live.mode = LiveMode::Browser;
        rt.frame(); // 解析方案（否则没有可画的内容，判据会假绿）
        rt.render();
        publish_from(&rt, LiveTarget::VirtualKeyboard);
        let (_, f) = rt
            .web_frames
            .wait_new(0, Duration::from_millis(1))
            .expect("发布后应立刻能取到帧");
        let (cov_w, cov_h) = coverage(&f);
        assert!(
            cov_w > 0.95 && cov_h > 0.95,
            "键帽必须铺满整帧，实际覆盖率 {cov_w:.2}×{cov_h:.2}（宽×高）——\
             倍率只给画布或只给 View 一处，两边都乘/都不乘会把键盘缩在角落"
        );
    }

    /// ★ 换方案尺寸必须跟着变（用户需求：款式很多，窗口/源要按键盘实际大小走）。
    /// 这条同时钉住"面板里的「来源尺寸」与发布路径同源"：两者都走 [`output_size`]。
    #[test]
    fn output_size_follows_the_keyboard_layout() {
        let mut rt = Runtime::new(Config::default());
        rt.config.virtual_keyboard.enabled = true;
        let a = output_size(&rt, LiveTarget::VirtualKeyboard).expect("ansi_104 应有包围盒");
        rt.config.virtual_keyboard.layout = "ansi_60".into();
        let b = output_size(&rt, LiveTarget::VirtualKeyboard).expect("ansi_60 应有包围盒");
        assert_ne!(a, b, "另一种键盘必须算出另一种输出尺寸：{a:?} vs {b:?}");
        // 尺寸不是随手写的常量：帧 = 包围盒 × 2（面板照着填宽高才能铺满）。
        let (_, _, bw, bh) = rt
            .vk
            .layout_world_bounds(&rt.config.virtual_keyboard)
            .unwrap();
        assert_eq!(b, ((bw * 2.0).round() as u32, (bh * 2.0).round() as u32));
    }

    /// ★ 用户实测「放大以后浏览器源清晰度下降」：帧原先**只**按 `包围盒×2`
    /// 出，页面却把它 `contain` 进直播软件的来源宽高——两边不相等就要二次缩放。
    /// 现在帧跟着页面上报的视口走（宽高比仍是键盘的），页面上缩放比恒为 1。
    #[test]
    fn frame_follows_reported_viewport() {
        let mut rt = Runtime::new(Config::default());
        rt.config.virtual_keyboard.enabled = true;
        rt.config.live.mode = LiveMode::Browser;
        rt.frame();
        rt.render();
        let (_, _, bw, bh) = rt
            .vk
            .layout_world_bounds(&rt.config.virtual_keyboard)
            .expect("应有包围盒");

        // 视口 1920×1080（宽受限）⇒ 帧宽应当正好 1920，宽高比与包围盒一致。
        rt.web_frames.set_box(1920, 1080);
        publish_from(&rt, LiveTarget::VirtualKeyboard);
        let (_, f) = rt
            .web_frames
            .wait_new(0, Duration::from_millis(1))
            .expect("发布后应能取到帧");
        assert!(
            (f.w as f32 - 1920.0).abs() <= 1.0,
            "帧宽应铺满视口宽：{} vs 1920（包围盒 {bw}×{bh}）",
            f.w
        );
        let want_ratio = bw / bh;
        let got_ratio = f.w as f32 / f.h as f32;
        assert!(
            (got_ratio - want_ratio).abs() < want_ratio * 0.02,
            "帧宽高比必须跟键盘走（{got_ratio:.3} vs {want_ratio:.3}），否则页面要 letterbox + 重采样"
        );
        // 换一个更小的视口：帧必须跟着变小（这就是"不按旧尺寸硬放大"）。
        rt.web_frames.set_box(960, 540);
        publish_from(&rt, LiveTarget::VirtualKeyboard);
        let (_, f2) = rt
            .web_frames
            .wait_new(0, Duration::from_millis(1))
            .expect("换视口后应能取到帧");
        assert!(f2.w < f.w, "视口减半后帧必须跟着变小：{} → {}", f.w, f2.w);
    }

    /// ★ 帧按视口出之后，**内容倍率也必须跟着视口**。
    ///
    /// 早期版本只改了帧尺寸、渲染仍写死 2×：视口 1920 时键盘只画到 `2×包围盒`（出厂
    /// ansi_104 ≈ 1484，右边 436px 全透明）；视口更小时内容反而超出帧、右边被裁。
    /// 判据两条：① 覆盖率 > 0.95；② 最右列/最下行必须全透明——包围盒自带 3px 余量，
    /// 一旦裁边这两条就会被键帽填满。
    #[test]
    fn viewport_frame_is_filled_and_not_clipped() {
        let mut rt = Runtime::new(Config::default());
        rt.config.keyboard_pet.enabled = false; // ★ 出厂默认开桌宠后，本测只钉虚拟键盘视口
        rt.config.virtual_keyboard.enabled = true;
        rt.config.live.mode = LiveMode::Browser;
        rt.frame();
        rt.render();

        // 大视口（倍率 > 2）、小视口（倍率 < 2）、方形视口（高受限）各来一次。
        for (vw, vh) in [(1920u32, 1080u32), (960, 540), (1280, 1280)] {
            rt.web_frames.set_box(vw, vh);
            publish_from(&rt, LiveTarget::VirtualKeyboard);
            let (_, f) = rt
                .web_frames
                .wait_new(0, Duration::from_millis(1))
                .expect("发布后应能取到帧");
            let (cov_w, cov_h) = coverage(&f);
            assert!(
                cov_w > 0.95 && cov_h > 0.95,
                "视口 {vw}×{vh}：内容必须铺满帧，实际 {cov_w:.2}×{cov_h:.2}（帧 {}×{}）",
                f.w,
                f.h
            );
            let (w, h) = (f.w as usize, f.h as usize);
            assert!(
                (0..h).all(|y| f.data[(y * w + w - 1) * 4 + 3] == 0),
                "视口 {vw}×{vh}：最右列必须留透明余量，内容被裁边了"
            );
            assert!(
                (0..w).all(|x| f.data[((h - 1) * w + x) * 4 + 3] == 0),
                "视口 {vw}×{vh}：最下行必须留透明余量，内容被裁边了"
            );
        }
    }

    /// 视口报到 4K 也不能把每帧缓冲撑爆：面积上限 4 M px（≈16 MB/帧）。
    #[test]
    fn huge_viewport_is_capped() {
        let mut rt = Runtime::new(Config::default());
        rt.config.virtual_keyboard.enabled = true;
        rt.config.live.mode = LiveMode::Browser;
        rt.frame();
        rt.render();
        rt.web_frames.set_box(8192, 8192);
        publish_from(&rt, LiveTarget::VirtualKeyboard);
        let (_, f) = rt
            .web_frames
            .wait_new(0, Duration::from_millis(1))
            .expect("发布后应能取到帧");
        assert!(
            (f.w as f32) * (f.h as f32) <= MAX_FRAME_PX * 1.02,
            "帧面积必须夹在上限内：{}×{}",
            f.w,
            f.h
        );
    }

    /// 查询串解析：缺项、非数字、离谱值一律当"没报"（回落到包围盒×2）。
    #[test]
    fn parse_box_takes_only_sane_wh() {
        assert_eq!(parse_box("w=1920&h=520&t=17"), Some((1920, 520)));
        assert_eq!(parse_box("t=1&h=520&w=1920"), Some((1920, 520)));
        assert_eq!(parse_box("w=1920"), None);
        assert_eq!(parse_box("w=abc&h=520"), None);
        assert_eq!(parse_box("w=8&h=520"), None, "太小的视口当没报");
        assert_eq!(parse_box("w=9000&h=520"), None, "越界当没报");
        assert_eq!(parse_box(""), None);
    }

    /// ★ 回归（真机第二次）：文字必须和键帽一起放大到 2×。
    ///
    /// 真机现象是"键帽放大了、字还是原大小，字钉在左上角，看起来整体偏移"——画布的
    /// scale 不作用于文字，文字倍率在 `DWriteEngine::set_scale` 上，漏了那一行。
    /// 判据用**自校准比例**：同一段文字走生产路径（2×）与本地 1× 对照，墨迹高度之比
    /// 必须≈2；漏 `set_scale` 时该比值≈1（字大小没变），一眼能红。
    #[test]
    fn text_glyphs_scale_with_the_frame() {
        use crate::core::color::Argb;
        use crate::core::draw::DrawList;
        let mut list = DrawList::new();
        list.text(0.0, 0.0, "Hg", 40.0, Argb::new(255, 255, 255, 255), None);

        let (w, h) = (320u32, 160u32);
        let mut two_x = vec![0u8; (w * h * 4) as usize];
        let mut eng = windui::text::DWriteEngine::new();
        render_into(&list, &mut eng, &mut two_x, (w, h), (0.0, 0.0), 2.0);
        let h2 = ink_height(&two_x, w, h);

        // 1× 对照：与修复前的写法等价（画布 1×、引擎 1×）。
        let mut one_x = vec![0u8; (w * h * 4) as usize];
        {
            use windui::render::{DibTarget, RenderTarget};
            let mut eng1 = windui::text::DWriteEngine::new();
            let mut target = DibTarget::new(&mut one_x, w, h);
            let mut canvas = target.make_canvas(&mut eng1, 1.0);
            crate::runtime::render::translate_offset(&list, &mut *canvas, 1.0, 0.0, 0.0);
        }
        let h1 = ink_height(&one_x, w, h);
        assert!(
            h1 > 0 && h2 > 0,
            "两侧都要有墨迹（否则判据假绿）：1×={h1} 2×={h2}"
        );
        let ratio = h2 as f32 / h1 as f32;
        assert!(
            (1.7..=2.3).contains(&ratio),
            "文字必须随 2× 画布一起放大，实测墨迹高度比 {ratio:.2}（1×={h1}, 2×={h2}）"
        );
    }

    fn ink_height(buf: &[u8], w: u32, h: u32) -> u32 {
        let (mut y0, mut y1) = (u32::MAX, 0u32);
        let mut any = false;
        for y in 0..h {
            for x in 0..w {
                if buf[((y * w + x) * 4 + 3) as usize] > 8 {
                    any = true;
                    y0 = y0.min(y);
                    y1 = y1.max(y);
                }
            }
        }
        if any {
            y1 - y0 + 1
        } else {
            0
        }
    }

    /// 反预乘：alpha=0 → RGB 归零；alpha=255 → 原样；半透明 → 按 a 还原。
    /// ★ 为什么必须测：`DibTarget` 出的是预乘值，直接当 `ImageData` 喂给浏览器会让
    /// 半透明区域整体发暗（"键帽边缘一圈黑边"），而这种缺陷只有对着像素才看得出。
    #[test]
    fn unpremultiply_restores_straight_alpha() {
        let mut px = vec![0, 0, 0, 0, 10, 20, 30, 255, 128, 64, 32, 128];
        unpremultiply(&mut px);
        assert_eq!(&px[0..4], &[0, 0, 0, 0], "全透明像素 RGB 必须归零");
        assert_eq!(&px[4..8], &[10, 20, 30, 255], "不透明像素不许动");
        // 预乘 128/255 的 (128,64,32) 还原 = (255,128,64)（(c*255 + a/2)/a）
        assert_eq!(&px[8..12], &[255, 128, 64, 128]);
    }

    /// ★ 普适性：首选端口被别的程序占着时必须自动顺延，而不是"页面一直空白"。
    /// 判据同时钉住"对账看 desired、连接看实际端口"这两半。
    #[test]
    fn server_falls_back_when_port_is_taken() {
        let hold = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let busy = hold.local_addr().unwrap().port();
        let srv = Server::start(busy, FrameHub::new()).expect("应顺延到下一个端口");
        assert_eq!(srv.desired(), busy, "对账仍看首选端口");
        assert_ne!(srv.port(), busy, "首选被占必须换一个");
        assert!(
            std::net::TcpStream::connect(("127.0.0.1", srv.port())).is_ok(),
            "顺延后的端口必须真能连上"
        );
    }

    /// ★ 半径 0 的键帽在**非整数倍率**下，下/右描边会被像素吸附
    /// 到框内、再被后画的填色盖成一条暗线——用户实测「浏览器源最底部少一点点，看不到
    /// 底部框线」。1× 时吸附后描边与内衬正好相邻，所以桌面看不出来；帧倍率 1.7× 才暴露。
    ///
    /// 判据：取最后一个墨迹行（y1），数「描边色」像素——正常应接近通长；被盖住时只剩
    /// 竖边那几十个。再加一条顶部对照，防止夹具/分类色写错导致空跑。
    #[test]
    fn bottom_border_stays_visible_at_fractional_scale() {
        let mut rt = Runtime::new(Config::default());
        rt.config.keyboard_pet.enabled = false; // ★ 出厂默认开桌宠后，本测只钉虚拟键盘视口
        rt.config.virtual_keyboard.enabled = true;
        rt.config.live.mode = LiveMode::Browser;
        rt.frame();
        rt.render();
        // 1600 宽 / 742 包围盒 ≈ 2.16×：非整数倍率是触发条件。
        rt.web_frames.set_box(1600, 1000);
        publish_from(&rt, LiveTarget::VirtualKeyboard);
        let (_, f) = rt
            .web_frames
            .wait_new(0, Duration::from_millis(1))
            .expect("发布后应能取到帧");
        let w = f.w as usize;
        let (_, y0, _, y1) = ink_box(&f).expect("应有墨迹");
        let cyan = |y: usize| {
            (0..w)
                .filter(|&x| {
                    let i = (y * w + x) * 4;
                    f.data[i] < 40 && f.data[i + 1] > 120 && f.data[i + 2] > 120
                })
                .count()
        };
        let (top, bottom) = (cyan(y0), cyan(y1));
        assert!(
            top as f32 > w as f32 * 0.5,
            "顶部对照不成立（{top}/{w}）——分类色或夹具不对，本条用例无效"
        );
        assert!(
            bottom as f32 > w as f32 * 0.5,
            "底边描边必须是一条通长亮线，实测只有 {bottom}/{w} 个描边像素——\
             被后画的填色盖住了？（描边要画在内衬之后）"
        );
    }

    /// 端到端：页面那条 `GET /frames?w=&h=` 必须真的把视口记进 hub（并推进代数）。
    ///
    /// 只测 `parse_box` 不够——路由判断、请求行解析、`set_box` 调用任何一处漏了，
    /// 帧就还按旧的"包围盒×2"出，画面照样糊，而单测全绿。
    #[test]
    fn frames_request_records_viewport() {
        use std::io::Write;
        let hub = FrameHub::new();
        let srv = Server::start(0, hub.clone()).expect("应能绑定随机端口");
        let mut sock = std::net::TcpStream::connect(("127.0.0.1", srv.port())).expect("连上");
        sock.set_read_timeout(Some(Duration::from_millis(500))).ok();
        let _ = sock.write_all(b"GET /frames?w=1920&h=520&t=1 HTTP/1.1\r\nHost: x\r\n\r\n");
        // 服务端要先读到请求头再记账；给它几毫秒（读不到帧时它会挂着等，不影响断言）。
        for _ in 0..40 {
            if hub.box_size() == Some((1920, 520)) {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(hub.box_size(), Some((1920, 520)), "视口没送达 hub");
        assert!(
            hub.box_epoch() > 0,
            "视口变了必须推进代数（否则静止时不会重出帧）"
        );
    }

    /// 槽语义：发布后可立刻等到；尺寸不符的帧被拒；clear 让等待方看到 closed。
    #[test]
    fn hub_publishes_frame_and_closes() {
        let hub = FrameHub::new();
        assert!(!hub.has_frame());
        hub.publish(2, 1, vec![1, 2, 3, 4, 5, 6, 7, 8]);
        assert!(hub.has_frame());
        let (seq, f) = hub
            .wait_new(0, Duration::from_millis(1))
            .expect("应立刻拿到帧");
        assert!(seq > 0);
        assert_eq!((f.w, f.h, f.data.len()), (2, 1, 8));
        // 长度与尺寸不自洽的帧不进槽（守住"定长帧"这个协议前提）。
        hub.publish(4, 4, vec![0; 8]);
        assert!(
            hub.wait_new(seq, Duration::from_millis(1)).is_none(),
            "尺寸与实际长度不符的帧必须被拒（槽里仍是上一帧）"
        );
        hub.clear();
        assert!(hub.is_closed());
        assert!(!hub.has_frame());
    }

    /// ★ publish 返回被顶掉的旧帧供复用：无人持引用时拿回、
    /// 浏览器在读（`Arc` 被克隆）时拿不回——这就是“分配次数/分钟”判据的机器判据。
    #[test]
    fn publish_returns_the_evicted_frame_for_reuse() {
        let hub = FrameHub::new();
        hub.publish(2, 2, vec![0u8; 16]);
        // 无人持有旧帧 → 顶出可复用。
        let old = hub
            .publish(2, 2, vec![1u8; 16])
            .expect("旧帧应被顶出供复用");
        assert_eq!(old.len(), 16);
        // wait_new 克隆 Arc 给“浏览器” → 强引用 >1 → 顶不出来。
        let (_, f) = hub
            .wait_new(0, Duration::from_millis(1))
            .expect("应有帧可取");
        assert!(
            hub.publish(2, 2, vec![2u8; 16]).is_none(),
            "浏览器持有引用时不得复用（所有权在共享槽里）"
        );
        // 浏览器放手后再发布 → 又能拿回。
        drop(f);
        let old3 = hub
            .publish(2, 2, vec![3u8; 16])
            .expect("浏览器放手后旧帧应可回收");
        assert_eq!(old3.len(), 16);
    }

    // ── 每个模块直播捕获独立（用户拍板"每个模块都得是独立的"）──

    #[test]
    fn live_targets_have_distinct_titles_and_ports() {
        use crate::runtime::layer::LiveTarget;
        assert_ne!(
            LiveTarget::VirtualKeyboard.title(),
            LiveTarget::KeyboardPet.title(),
            "两扇直播小窗标题必须不同，直播软件窗口列表里才能区分"
        );
        assert!(LiveTarget::KeyboardPet.title().contains("桌宠"));
        let rt = Runtime::new(Config::default());
        assert_ne!(
            rt.config.live.browser_port,
            rt.config.pet_live.browser_port,
            "Runtime 启动时必须把两路浏览器源端口错开"
        );
        assert_ne!(
            LiveTarget::VirtualKeyboard.single_id(),
            LiveTarget::KeyboardPet.single_id(),
            "windui single(id) 必须不同，否则两扇窗被当同一扇互相顶掉"
        );
    }

    #[test]
    fn pet_live_defaults_to_desktop_with_no_regression() {
        let cfg = Config::default();
        assert_eq!(cfg.live.mode, LiveMode::Desktop);
        assert_eq!(cfg.pet_live.mode, LiveMode::Desktop,
            "桌宠直播出厂必须是桌面模式：老用户不改设置时行为与改造前一致");
        assert!(!cfg.pet_live.any_surface());
        assert!(cfg.pet_live.draws_on_desktop());
    }

    #[test]
    fn two_targets_have_independent_frame_hubs() {
        use crate::runtime::layer::LiveTarget;
        let rt = Runtime::new(Config::default());
        // 两路是不同的 Arc，互不共享。
        assert!(Arc::ptr_eq(&rt.web_frames, &rt.web_frames_for(LiveTarget::VirtualKeyboard)));
        assert!(Arc::ptr_eq(&rt.pet_web_frames, &rt.web_frames_for(LiveTarget::KeyboardPet)));
        assert!(!Arc::ptr_eq(&rt.web_frames, &rt.pet_web_frames));
        rt.web_frames.publish(2, 2, vec![1u8; 16]);
        rt.pet_web_frames.publish(3, 3, vec![2u8; 36]);
        assert!(rt.web_frames.has_frame());
        assert!(rt.pet_web_frames.has_frame());
        // clear 键盘那路，桌宠那路仍在。
        rt.web_frames_for(LiveTarget::VirtualKeyboard).clear();
        assert!(!rt.web_frames.has_frame());
        assert!(rt.pet_web_frames.has_frame());
    }

    #[test]
    fn content_bounds_dispatches_per_target() {
        use crate::runtime::layer::LiveTarget;
        let mut cfg = Config::default();
        cfg.virtual_keyboard.enabled = true;
        cfg.keyboard_pet.enabled = true;
        let rt = Runtime::new(cfg);
        // 两个目标走完全不同的包围盒来源（键帽并集 / 桌宠形象），互不串。
        // 测试环境未加载桌宠皮肤 ⇒ 桌宠安全退化 None（不 panic）；
        // 生产启动会 reload_assets 加载出厂皮肤，届时有值。关键是要独立分派。
        let kb = LiveTarget::VirtualKeyboard.content_bounds(&rt);
        let pet = LiveTarget::KeyboardPet.content_bounds(&rt);
        assert!(kb.is_some(), "虚拟键盘启用后应有键帽包围盒");
        assert!(pet.is_none(), "桌宠未加载皮肤时应安全退化 None，而非借用键盘包围盒");
    }

}
