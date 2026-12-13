//! 随包 HTML 工具页的**只读数据代理**（仅监听 127.0.0.1）。
//!
//! # 为什么需要它
//!
//! `皮肤-ddnet.html` / `地图-ddnet.html` 由面板用默认浏览器以 `file://` 打开，此时
//! 页面 origin 是 `null`。ddnet.org 的 `skins.json` **不返回** `Access-Control-Allow-Origin`，
//! 页面自己 `fetch` 必然被 CORS 拦下（换 Edge / Zen / Chrome 结果一样，不是浏览器问题）。
//! 地图工具改用 `MAPS_URL`（该地址带 `Access-Control-Allow-Origin: *`，页面可直连），
//! 但皮肤索引没有这样的地址，只能由宿主代取。
//!
//! 这里起一个只绑定 `127.0.0.1` 的小服务：Rust 侧取到数据后补上
//! `Access-Control-Allow-Origin: *` 再回给页面。目标 URL **写死**（不做通用代理，
//! 避免变成任意 SSRF 入口）；页面按 `PORT_FIRST`..=`PORT_LAST` 扫 `/health` 找端口。
//!
//! 只读、无状态、不落盘；随进程退出。空闲时线程阻塞在 `accept`，零 CPU。

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicU16, Ordering};
use std::time::Duration;

/// 候选端口区间的下界（页面按同一区间扫描）。
pub const PORT_FIRST: u16 = 39417;
/// 候选端口区间的上界（含）。
pub const PORT_LAST: u16 = 39426;

/// 皮肤索引（ddnet.org 不提供 CORS 的那一个）。
const SKINS_URL: &str = "https://ddnet.org/skins/skin/skins.json";
/// 地图索引（官方 JSON，本身带 `Access-Control-Allow-Origin: *`；留在这里便于页面统一走代理）。
const MAPS_URL: &str = "https://ddnet.org/releases/maps.json";
/// 单次响应体上限（皮肤索引约 0.4 MB，地图索引约 1.1 MB，16 MB 留足余量）。
const MAX_BODY: u64 = 16 * 1024 * 1024;
/// 上游请求超时。
const UPSTREAM_TIMEOUT: Duration = Duration::from_secs(30);
/// 请求行/头部的读取上限。
const HEAD_MAX: usize = 8 * 1024;

const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) CurSeen/tool-proxy";

/// 已启动的端口（0 = 尚未启动/启动失败）。★ 用 `AtomicU16` 而不是
/// `OnceLock<Option<u16>>`（T3）：后者一旦首次因端口全占缓存了 `None`，进程存活期内
/// 就不再重试；用原子值则失败保持 0，下次调用还能再试（端口可能被别的进程释放了）。
static PORT: AtomicU16 = AtomicU16::new(0);

/// 启动（幂等）本地代理并返回实际端口；候选区间全被占用时返回 `None`。
pub fn ensure_started() -> Option<u16> {
    let started = PORT.load(Ordering::Relaxed);
    if started != 0 {
        return Some(started);
    }
    for port in PORT_FIRST..=PORT_LAST {
        let Ok(listener) = TcpListener::bind(("127.0.0.1", port)) else {
            continue;
        };
        let spawned = std::thread::Builder::new()
            .name("tool-proxy".into())
            .spawn(move || accept_loop(listener));
        match spawned {
            Ok(_) => {
                log::info!("工具页数据代理已监听 127.0.0.1:{port}");
                PORT.store(port, Ordering::Relaxed);
                return Some(port);
            }
            Err(e) => log::warn!("工具页数据代理线程启动失败: {e}"),
        }
    }
    log::warn!("工具页数据代理无可用端口（{PORT_FIRST}..={PORT_LAST}）");
    None
}

fn accept_loop(listener: TcpListener) {
    for stream in listener.incoming() {
        match stream {
            // ★ 每连接一线程（T1）：过去串行 handle，慢速滴字节头的客户端每次读间隔
            // <5s 就能把这条唯一线程占住很久，期间连 `/health` 都排不上。每条连接
            // 独立线程后，慢客户端只拖自己；读超时 2s 进一步封顶。
            Ok(sock) => {
                if let Err(e) = std::thread::Builder::new()
                    .name("tool-proxy-conn".into())
                    .spawn(move || handle(sock))
                {
                    log::warn!("工具页数据代理连接线程启动失败: {e}");
                }
            }
            Err(e) => log::debug!("工具页数据代理 accept 失败: {e}"),
        }
    }
}

fn handle(mut sock: TcpStream) {
    let _ = sock.set_read_timeout(Some(Duration::from_secs(2)));
    let _ = sock.set_write_timeout(Some(Duration::from_secs(30)));
    let mut buf = [0u8; HEAD_MAX];
    let mut used = 0usize;
    while used < buf.len() {
        match sock.read(&mut buf[used..]) {
            Ok(0) => break,
            Ok(n) => {
                used += n;
                if buf[..used].windows(4).any(|w| w == b"\r\n\r\n") {
                    break;
                }
            }
            Err(_) => return,
        }
    }
    let head = String::from_utf8_lossy(&buf[..used]);
    let mut first = head.lines().next().unwrap_or("").split_whitespace();
    let method = first.next().unwrap_or("");
    let path = first.next().unwrap_or("");
    // 浏览器从 file:// 访问本机端口时可能先发 OPTIONS（Private Network Access 预检）；
    // 一律回 204 + 允许头，否则真的 GET 还没发就被拦。
    if method == "OPTIONS" {
        respond(&mut sock, 204, "text/plain; charset=utf-8", b"");
        return;
    }
    match path {
        "/health" => respond(&mut sock, 200, "text/plain; charset=utf-8", b"ok"),
        "/skins" => proxy(&mut sock, SKINS_URL),
        "/maps" => proxy(&mut sock, MAPS_URL),
        _ => respond(&mut sock, 404, "text/plain; charset=utf-8", b"not found"),
    }
}

fn proxy(sock: &mut TcpStream, url: &str) {
    let fetched = (|| -> Result<Vec<u8>, String> {
        let agent = crate::platform::http::agent(UPSTREAM_TIMEOUT);
        let mut resp = agent
            .get(url)
            .header("User-Agent", USER_AGENT)
            .call()
            .map_err(|e| e.to_string())?;
        resp.body_mut()
            .with_config()
            .limit(MAX_BODY)
            .read_to_vec()
            .map_err(|e| e.to_string())
    })();
    match fetched {
        Ok(body) => respond(sock, 200, "application/json; charset=utf-8", &body),
        Err(e) => {
            log::warn!("工具页数据代理取数失败（{url}）：{e}");
            respond(
                sock,
                502,
                "text/plain; charset=utf-8",
                format!("upstream failed: {e}").as_bytes(),
            );
        }
    }
}

fn respond(sock: &mut TcpStream, status: u16, content_type: &str, body: &[u8]) {
    let reason = match status {
        200 => "OK",
        204 => "No Content",
        404 => "Not Found",
        _ => "Bad Gateway",
    };
    let head = format!(
        "HTTP/1.1 {status} {reason}\r\n\
         Content-Type: {content_type}\r\n\
         Content-Length: {}\r\n\
         Access-Control-Allow-Origin: *\r\n\
         Access-Control-Allow-Methods: GET, OPTIONS\r\n\
         Access-Control-Allow-Headers: *\r\n\
         Access-Control-Allow-Private-Network: true\r\n\
         Cache-Control: no-store\r\n\
         Connection: close\r\n\r\n",
        body.len()
    );
    let _ = sock.write_all(head.as_bytes());
    let _ = sock.write_all(body);
    let _ = sock.flush();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    /// 页面按这个区间扫描，改动必须两边同步；区间保持很小，避免一次打开扫十几次。
    /// ★ 只钉两个端点值：区间大小由这两条常量断言直接确定，再加一条 `PORT_LAST - PORT_FIRST < 16`
    /// 是编译期恒真（clippy `assertions_on_constants`，零信号）。
    #[test]
    fn port_range_is_small_and_fixed() {
        assert_eq!(PORT_FIRST, 39417);
        assert_eq!(PORT_LAST, 39426);
    }

    /// `/health` 必须带 CORS 头——页面从 file:// 靠它发现代理，缺了头会一直扫不到。
    #[test]
    fn health_endpoint_answers_with_cors() {
        let Some(port) = ensure_started() else {
            return; // 端口全被占：本用例不阻塞其它测试
        };
        let mut sock = TcpStream::connect(("127.0.0.1", port)).expect("连接本地代理");
        sock.write_all(b"GET /health HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n")
            .expect("写请求");
        let mut out = String::new();
        sock.read_to_string(&mut out).expect("读响应");
        assert!(out.starts_with("HTTP/1.1 200 OK"), "实际响应：{out}");
        assert!(
            out.contains("Access-Control-Allow-Origin: *"),
            "缺少 CORS 头：{out}"
        );
        assert!(out.ends_with("ok"));
    }

    /// 手工验证上游链路（默认 ignored：需要外网）。`cargo test --release --lib
    /// tool_proxy::tests::skins_endpoint_reaches_ddnet -- --ignored`。
    #[test]
    #[ignore = "需要网络：手工验证 /skins 上游取数"]
    fn skins_endpoint_reaches_ddnet() {
        let Some(port) = ensure_started() else { return };
        let mut sock = TcpStream::connect(("127.0.0.1", port)).expect("连接本地代理");
        sock.write_all(b"GET /skins HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n")
            .expect("写请求");
        let mut out = String::new();
        sock.read_to_string(&mut out).expect("读响应");
        assert!(
            out.starts_with("HTTP/1.1 200 OK"),
            "实际响应前 200 字：{}",
            &out[..out.len().min(200)]
        );
        assert!(out.contains("\"skins\""), "皮肤索引里应有 skins 数组");
    }
}
