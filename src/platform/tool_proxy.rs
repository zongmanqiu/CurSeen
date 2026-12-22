//! 随包 HTML 工具页的**可选只读增强代理**（仅监听 127.0.0.1）。
//!
//! `DDNet.html` 自己就是可复制的单文件工具：没有宿主注入的会话时绝不扫描本机端口，
//! 用内嵌清单/缓存、CORS 允许的官方图片与本地文件选择即可工作。只有用户从 CurSeen
//! 面板打开时，宿主才在运行期临时副本里注入一次性 `{port, token}`；受限图床
//! （`up.muui.cn` 只允许 `*.ddrace.cn`）与没有 CORS 头的官方皮肤索引才经这里代取。
//!
//! 安全边界：目标 URL **写死**（不是通用代理）；所有数据路由必须带每进程随机令牌；
//! 连接数与整次请求读取时间有上限，令牌只发给本次打开的临时页面，不写进随包源文件。
//! 只读、无状态、不落盘；随进程退出。空闲时线程阻塞在 `accept`，零 CPU。

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::sync::atomic::{AtomicU16, AtomicUsize, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

/// 候选端口区间的下界（页面按同一区间扫描）。
pub const PORT_FIRST: u16 = 39417;
/// 候选端口区间的上界（含）。
pub const PORT_LAST: u16 = 39426;

/// 皮肤索引（ddnet.org 不提供 CORS 的那一个）。
const SKINS_URL: &str = "https://ddnet.org/skins/skin/skins.json";
/// 地图索引（官方 JSON，本身带 `Access-Control-Allow-Origin: *`；留在这里便于页面统一走代理）。
const MAPS_URL: &str = "https://ddnet.org/releases/maps.json";
/// 桌宠资源商店清单（QmClient 的 WORKSHOP_ASSETS_URL；本身带 CORS `*`，统一走代理便于页面同构）。
const ASSETS_URL: &str = "https://www.ddrace.cn/data/assets.json";
/// 资源图片 CDN 白名单前缀。线上清单的 image_url/download_url 都落在 up.muui.cn 的
/// assets 路径下；www.ddrace.cn 只提供 `/data/assets.json`，不能开放整个域给图片代理。
/// 只放行实际资源路径，避免 `/asset-img?url=` 变成任意 SSRF 入口。
const ASSET_IMG_PREFIXES: [&str; 2] = [
    "https://up.muui.cn/DDNet/assets/",
    "https://www.ddrace.cn/data/assets/",
];
/// 单次响应体上限（皮肤索引约 0.4 MB，地图索引约 1.1 MB，16 MB 留足余量）。
const MAX_BODY: u64 = 16 * 1024 * 1024;
/// 上游请求超时。
const UPSTREAM_TIMEOUT: Duration = Duration::from_secs(30);
/// 请求行/头部的读取上限。
const HEAD_MAX: usize = 8 * 1024;
/// 同时处理的连接上限：令牌已经挡住陌生网页，这里再防止脚本误开大量请求耗尽线程。
const MAX_CONNECTIONS: usize = 8;
/// 一条连接从建立到收完请求头的总时限（不是每次 read 的 idle 超时）。
const HEAD_DEADLINE: Duration = Duration::from_secs(5);
/// 当前已占用连接槽位数。
static ACTIVE_CONNECTIONS: AtomicUsize = AtomicUsize::new(0);
/// 每进程随机会话令牌；只由 [`open_tool_page`] 注入运行期临时页面。
static SESSION_TOKEN: OnceLock<String> = OnceLock::new();

struct ConnectionSlot;
impl Drop for ConnectionSlot {
    fn drop(&mut self) {
        ACTIVE_CONNECTIONS.fetch_sub(1, Ordering::Relaxed);
    }
}

fn session_token() -> &'static str {
    SESSION_TOKEN.get_or_init(|| {
        use rand::RngCore;
        let mut rng = rand::thread_rng();
        format!("{:016x}{:016x}", rng.next_u64(), rng.next_u64())
    })
}

fn token_matches(got: Option<&str>) -> bool {
    got.is_some_and(|s| {
        let want = session_token().as_bytes();
        s.len() == want.len()
            && s.as_bytes()
                .iter()
                .zip(want)
                .fold(0u8, |acc, (a, b)| acc | (*a ^ *b))
                == 0
    })
}

fn query_token(query: Option<&str>) -> Option<&str> {
    query?.split('&').find_map(|kv| kv.strip_prefix("token="))
}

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

/// 把一个运行期会话注入进 DDNet 页面临时副本。随包原文件保持无令牌、可独立复制。
fn inject_session(html: &str, port: u16, token: &str) -> Option<String> {
    if !html.contains("<head>") {
        return None;
    }
    let script = format!(
        "<head>\n<script>window.__CURSEEN_PROXY__={{\"port\":{port},\"token\":\"{token}\"}};</script>"
    );
    Some(html.replacen("<head>", &script, 1))
}

/// 从面板打开 DDNet 工具：起有界会话代理，把令牌注入 `temp/tool_pages/` 下的临时副本并
/// 交给默认浏览器。任何一步失败都回退到打开原始单文件（去宿主独立模式仍可用）。
pub fn open_tool_page(path: &Path) -> bool {
    let Some(port) = ensure_started() else {
        log::warn!("工具页会话代理不可用，以单文件独立模式打开：{}", path.display());
        return crate::platform::win_util::open_doc(path);
    };
    let staged = (|| -> std::io::Result<std::path::PathBuf> {
        let html = std::fs::read_to_string(path)?;
        let page = inject_session(&html, port, session_token())
            .ok_or_else(|| std::io::Error::other("页面缺少可注入会话的 <head>"))?;
        let dir = crate::core::paths::temp_dir().join("tool_pages");
        std::fs::create_dir_all(&dir)?;
        // 文件名带令牌前缀：进程号复用或浏览器缓存同一文件 URL 也不会拿到旧令牌。
        let staged = dir.join(format!(
            "DDNet-session-{}-{}.html",
            std::process::id(),
            &session_token()[..8]
        ));
        std::fs::write(&staged, page.as_bytes())?;
        Ok(staged)
    })();
    match staged {
        Ok(staged) => {
            log::info!("打开 DDNet 资源：{}（会话增强代理 :{port}）", path.display());
            crate::platform::win_util::open_doc(&staged)
        }
        Err(e) => {
            log::warn!("创建工具会话页失败（{e}），以独立模式打开：{}", path.display());
            crate::platform::win_util::open_doc(path)
        }
    }
}

fn accept_loop(listener: TcpListener) {
    for stream in listener.incoming() {
        match stream {
            // 每连接一线程但全局有上限；整次请求头读取另有总 deadline，慢滴字节不能长期占槽。
            Ok(sock) => {
                if ACTIVE_CONNECTIONS
                    .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
                        (n < MAX_CONNECTIONS).then_some(n + 1)
                    })
                    .is_err()
                {
                    continue;
                }
                let slot = ConnectionSlot;
                if let Err(e) = std::thread::Builder::new()
                    .name("tool-proxy-conn".into())
                    .spawn(move || {
                        let _slot = slot;
                        handle(sock);
                    })
                {
                    log::warn!("工具页数据代理连接线程启动失败: {e}");
                }
            }
            Err(e) => log::debug!("工具页数据代理 accept 失败: {e}"),
        }
    }
}

fn handle(mut sock: TcpStream) {
    let _ = sock.set_write_timeout(Some(Duration::from_secs(30)));
    let deadline = Instant::now() + HEAD_DEADLINE;
    let mut buf = [0u8; HEAD_MAX];
    let mut used = 0usize;
    while used < buf.len() {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return;
        }
        let _ = sock.set_read_timeout(Some(left.min(Duration::from_secs(2))));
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
    // 一律回 204 + 允许头，否则真的 GET 还没发就被拦。预检不含数据，真正路由仍验令牌。
    if method == "OPTIONS" {
        respond(&mut sock, 204, "text/plain; charset=utf-8", b"");
        return;
    }
    // 路径里可能带查询串（/asset-img?url=...），按 `?` 切开再匹配。
    let (route, query) = match path.split_once('?') {
        Some((r, q)) => (r, Some(q)),
        None => (path, None),
    };
    if !token_matches(query_token(query)) {
        respond(&mut sock, 403, "text/plain; charset=utf-8", b"invalid session");
        return;
    }
    match route {
        "/health" => respond(&mut sock, 200, "text/plain; charset=utf-8", b"ok"),
        "/skins" => proxy(&mut sock, SKINS_URL),
        "/maps" => proxy(&mut sock, MAPS_URL),
        "/assets" => proxy(&mut sock, ASSETS_URL),
        "/asset-img" => match asset_img_target(query) {
            Some(target) => proxy_binary(&mut sock, &target),
            None => respond(&mut sock, 403, "text/plain; charset=utf-8", b"url not allowed"),
        },
        _ => respond(&mut sock, 404, "text/plain; charset=utf-8", b"not found"),
    }
}

/// 极简 percent-decode（只处理 `%XX`；查询串里的 URL 已被 encodeURIComponent 编码）。
/// 裸 `%` 或非两位十六进制一律失败（返回 `None`）——放它过去等于把坏转义交给上游再解。
fn percent_decode(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let h = |c: u8| -> Option<u8> {
                match c {
                    b'0'..=b'9' => Some(c - b'0'),
                    b'a'..=b'f' => Some(c - b'a' + 10),
                    b'A'..=b'F' => Some(c - b'A' + 10),
                    _ => None,
                }
            };
            let hi = h(b.get(i + 1).copied()?)?;
            let lo = h(b.get(i + 2).copied()?)?;
            out.push(hi * 16 + lo);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// DDNet 地图预览前缀（`DDNet.html` 的 `mapMapURL` 拼出的地址）。
const MAP_PREVIEW_PREFIX: &str = "https://ddnet.org/mappreview/";

/// 地图预览只允许 `MAP_PREVIEW_PREFIX` + 单个 `.map` 文件名。
///
/// 文件名由页面 `encodeURIComponent` 编码后进来，一次解码后仍可能夹带结构字符：
/// 原始形态拒绝 `/` `\` `?` `#` 与上跳段 `..`；每个 `%XX` 再解一次后也不得是
/// `/` `\` `?`、控制字符或 `..`（防 `%2F` / `%2e%2e`）。`%20` / `%23` / `%25`
/// （空格 / `#` / 字面 `%`）放行：转发给上游的是**编码后**的 URL，`%23` 不会变成
/// 请求行的片段分隔符。裸 `%` 由 [`percent_decode`] 判失败。
fn map_preview_allowed(url: &str) -> bool {
    let Some(name) = url.strip_prefix(MAP_PREVIEW_PREFIX) else {
        return false;
    };
    if name.len() <= ".map".len() || !name.ends_with(".map") {
        return false;
    }
    if name.chars().any(|c| matches!(c, '/' | '\\' | '?' | '#')) || name.contains("..") {
        return false;
    }
    let Some(decoded) = percent_decode(name) else {
        return false;
    };
    !decoded.contains("..")
        && !decoded
            .chars()
            .any(|c| matches!(c, '/' | '\\' | '?') || c.is_control())
}

/// 只放行资源 CDN 白名单前缀与严格的地图预览路由，且不允许 `?`/`#` 之后的夹带
/// （清单里的真实 URL 都干净）。
fn asset_img_allowed(url: &str) -> bool {
    // 查询串/片段可能把白名单 URL 变成开放重定向入口；真实资源 URL 不含两者。
    if url.contains('?')
        || url.contains('#')
        || url
            .chars()
            .any(|c| c == '\\' || c.is_control() || c.is_whitespace())
    {
        return false;
    }
    // 前缀命中还不够：URL 解析器会把 `.` / `..` 段归一化，必须先按解码后的原始路径
    // 拒绝空段/上跳段，否则 `assets/../../other` 能偷渡到同一 CDN 域的其他目录。
    if let Some(rest) = ASSET_IMG_PREFIXES.iter().find_map(|p| url.strip_prefix(p)) {
        return !rest.is_empty()
            && rest.split('/').all(|seg| {
                if seg.is_empty() || matches!(seg, "." | "..") {
                    return false;
                }
                // 二次解码：防外层 `%252e%252e` 经 `asset_img_target` 一次解码后仍留给
                // URL 解析器继续识别。真实资源文件名里的 `%20` 等合法编码照常放行。
                let Some(decoded) = percent_decode(seg) else {
                    return false;
                };
                !decoded.is_empty()
                    && !matches!(decoded.as_str(), "." | "..")
                    && !decoded.contains(['/', '\\'])
                    && !decoded.chars().any(char::is_control)
            });
    }
    map_preview_allowed(url)
}

/// 从查询串 `url=<percent-encoded>` 里取出真实 URL 并过白名单。
/// ★ 必须**先剥掉 `url=` 参数名再解码**（2026-12-13 预览一直 403 的真因）：
/// 早期版本把整个查询串直接 decode，解码结果带明文 `url=` 前缀，白名单按前缀比对
/// 必然拒绝——每一张图片都返回 403，缩略图与大预览全空。皮肤工具没有图片代理，
/// 所以这个 bug 只在桌宠资源下载页暴露。
fn asset_img_target(query: Option<&str>) -> Option<String> {
    let query = query?;
    // 面板打开的会话页把令牌放首位（`token=...&url=...`）；纯解析测试仍可直接传 `url=...`。
    let encoded = query.strip_prefix("url=").or_else(|| {
        let (first, rest) = query.split_once('&')?;
        first
            .strip_prefix("token=")
            .and_then(|_| rest.strip_prefix("url="))
    })?;
    let decoded = percent_decode(encoded)?;
    asset_img_allowed(&decoded).then_some(decoded)
}

/// 转发二进制资源（图片）：与 [`proxy`] 同一条上游链，但 Content-Type 取上游的
/// （webp / png 都可能），让浏览器能正确解码。
fn proxy_binary(sock: &mut TcpStream, url: &str) {
    let fetched = (|| -> Result<(String, Vec<u8>), String> {
        // 白名单 URL 仍可能返回 3xx；不能让代理替上游跳进内网。
        let agent = crate::platform::http::update_agent(Some(UPSTREAM_TIMEOUT));
        let mut resp = agent
            .get(url)
            .header("User-Agent", USER_AGENT)
            .call()
            .map_err(|e| e.to_string())?;
        let ct = resp
            .headers()
            .get("Content-Type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("application/octet-stream")
            .to_string();
        let body = resp
            .body_mut()
            .with_config()
            .limit(MAX_BODY)
            .read_to_vec()
            .map_err(|e| e.to_string())?;
        Ok((ct, body))
    })();
    match fetched {
        Ok((ct, body)) => respond(sock, 200, &ct, &body),
        Err(e) => {
            log::warn!("工具页图片代理取数失败（{url}）：{e}");
            respond(sock, 502, "text/plain; charset=utf-8", format!("upstream failed: {e}").as_bytes())
        }
    }
}

fn proxy(sock: &mut TcpStream, url: &str) {
    let fetched = (|| -> Result<Vec<u8>, String> {
        // 与 [`proxy_binary`] 同策略：固定 URL 也不跟随重定向，3xx 原样当失败。
        let agent = crate::platform::http::update_agent(Some(UPSTREAM_TIMEOUT));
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
        403 => "Forbidden",
        404 => "Not Found",
        _ => "Bad Gateway",
    };
    let head = format!(
        "HTTP/1.1 {status} {reason}\r\n\
         Content-Type: {content_type}\r\n\
         X-Content-Type-Options: nosniff\r\n\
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

    /// `/health` 只有带着宿主注入的会话令牌才应答 200；无令牌/错令牌都是 403，
    /// 页面只有从 CurSeen 打开时才会拿到令牌并探测端口。
    #[test]
    fn health_endpoint_requires_session_token_and_answers_with_cors() {
        let Some(port) = ensure_started() else {
            return; // 端口全被占：本用例不阻塞其它测试
        };
        let ask = |target: &str| -> String {
            let mut sock = TcpStream::connect(("127.0.0.1", port)).expect("连接本地代理");
            let req = format!("GET {target} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n");
            sock.write_all(req.as_bytes()).expect("写请求");
            let mut out = String::new();
            sock.read_to_string(&mut out).expect("读响应");
            out
        };
        let denied = ask("/health");
        assert!(denied.starts_with("HTTP/1.1 403 Forbidden"), "无令牌必须拒绝：{denied}");
        let wrong = ask("/health?token=00000000000000000000000000000000");
        assert!(wrong.starts_with("HTTP/1.1 403 Forbidden"), "错令牌必须拒绝：{wrong}");
        let out = ask(&format!("/health?token={}", session_token()));
        assert!(out.starts_with("HTTP/1.1 200 OK"), "实际响应：{out}");
        assert!(
            out.contains("Access-Control-Allow-Origin: *"),
            "缺少 CORS 头：{out}"
        );
        assert!(out.ends_with("ok"));
    }

    #[test]
    fn session_page_injects_random_token_without_touching_original() {
        let html = "<html><head><title>x</title></head><body>独立工具</body></html>";
        let token = session_token();
        let injected = inject_session(html, 39418, token).expect("应能注入");
        assert!(injected.contains(&format!(
            "window.__CURSEEN_PROXY__={{\"port\":39418,\"token\":\"{token}\"}}"
        )));
        assert!(injected.contains("独立工具"), "原页面内容必须保留");
        assert!(!html.contains(token), "随包原文不能带任何令牌");
        assert!(inject_session("<body>no head</body>", 1, token).is_none());
        assert!(token_matches(Some(token)));
        assert!(!token_matches(Some("")) && !token_matches(None));
        assert_eq!(query_token(Some("token=abc&url=https%3A%2F%2Fx")), Some("abc"));
    }

    /// 403 的原因短语必须是 `Forbidden`（不是把 4xx 也当上游失败的 `Bad Gateway`），
    /// 且每个响应都带 `nosniff`：浏览器不许再按内容猜类型。
    ///
    /// 地图 `.map` 走 `application/octet-stream` 也要能下载，所以只加 nosniff、
    /// **不**把 Content-Type 限制成 `image/*`。
    #[test]
    fn respond_uses_forbidden_reason_and_nosniff() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).expect("绑定测试服务器");
        let addr = listener.local_addr().expect("测试服务器地址");
        let server = std::thread::spawn(move || {
            let (mut sock, _) = listener.accept().expect("接受连接");
            respond(&mut sock, 403, "text/plain; charset=utf-8", b"url not allowed");
        });
        let mut sock = TcpStream::connect(addr).expect("连接测试服务器");
        let mut out = String::new();
        sock.read_to_string(&mut out).expect("读响应");
        server.join().expect("服务器线程");

        assert!(out.starts_with("HTTP/1.1 403 Forbidden"), "实际响应：{out}");
        assert!(
            !out.contains("Bad Gateway"),
            "403 不该用上游失败的原因短语：{out}"
        );
        assert!(
            out.contains("X-Content-Type-Options: nosniff"),
            "缺 nosniff：{out}"
        );
    }

    /// 图片代理只放行资源 CDN 白名单前缀——防 SSRF：任何别的域名/协议必须拒绝。
    #[test]
    fn asset_img_whitelist_rejects_arbitrary_urls() {
        for ok in [
            "https://up.muui.cn/DDNet/assets/hash/abc.png",
            "https://www.ddrace.cn/data/assets/x.png",
        ] {
            assert!(asset_img_allowed(ok), "白名单 URL 被误拒：{ok}");
        }
        for bad in [
            "http://127.0.0.1/secret",
            "https://evil.com/x.png",
            "file:///C:/Windows/x",
            "https://up.muui.cn.evil.com/DDNet/assets/x.png",
            "https://up.muui.cn/DDNet/assets/../../other.png",
            "https://up.muui.cn/DDNet/assets/%2e%2e/other.png",
            "https://up.muui.cn/DDNet/assets//other.png",
            "https://up.muui.cn/DDNet/assets/a\\b.png",
            "",
        ] {
            assert!(!asset_img_allowed(bad), "危险 URL 被误放行：{bad}");
        }
        // 已解码的 `..` 不能被当作白名单内路径；百分号形态经 asset_img_target 解码后同样拒绝。
        assert!(asset_img_target(Some(
            "url=https%3A%2F%2Fup.muui.cn%2FDDNet%2Fassets%2F..%2F..%2Fother.png"
        ))
        .is_none());
        let token = "0123456789abcdef0123456789abcdef";
        let good = "https://up.muui.cn/DDNet/assets/x.png";
        let q = format!("token={token}&url={}", percent_encode_for_test(good));
        assert_eq!(asset_img_target(Some(&q)).as_deref(), Some(good));
    }

    fn percent_encode_for_test(raw: &str) -> String {
        raw.bytes()
            .map(|b| format!("%{b:02X}"))
            .collect::<String>()
    }

    /// ddrace 白名单只覆盖资源数据目录，且不允许查询串/片段夹带。
    #[test]
    fn asset_img_whitelist_rejects_non_asset_ddrace_paths() {
        for ok in [
            "https://www.ddrace.cn/data/assets/icon.png",
            "https://up.muui.cn/DDNet/assets/hash/abc.png",
        ] {
            assert!(asset_img_allowed(ok), "资源 CDN URL 被误拒：{ok}");
        }
        for bad in [
            "https://www.ddrace.cn/redirect?to=http%3A%2F%2F127.0.0.1%2Fsecret",
            "https://www.ddrace.cn/api/anything",
            "https://www.ddrace.cn/data/x.png?proxy=http://127.0.0.1/secret",
            "https://www.ddrace.cn/data/x.png#fragment",
            "https://up.muui.cn/DDNet/assets/x.png?proxy=http://127.0.0.1/secret",
        ] {
            assert!(!asset_img_allowed(bad), "非资源 URL 被误放行：{bad}");
        }
    }

    /// 即使上游返回 3xx，本地代理也不能替它跟随到内网地址。
    #[test]
    fn asset_img_target_never_allows_redirect_payloads() {
        for encoded in [
            "https%3A%2F%2Fwww.ddrace.cn%2Fredirect%3Fto%3Dhttp%3A%2F%2F127.0.0.1%2Fsecret",
            "https%3A%2F%2Fwww.ddrace.cn%2Fdata%2Fx.png%3Fnext%3Dhttp%3A%2F%2F127.0.0.1",
        ] {
            assert!(
                asset_img_target(Some(&format!("url={encoded}"))).is_none(),
                "重定向/查询串被放行：{encoded}"
            );
        }
    }

    /// M6：DDNet 地图预览回退（`/asset-img?url=`）必须放行，但只限
    /// `https://ddnet.org/mappreview/<单段文件名>.map`。
    ///
    /// 页面 `mapMapURL(name)` = `'https://ddnet.org/mappreview/' + encodeURIComponent(name) + '.map'`，
    /// 再 `encodeURIComponent` 进查询串；正例用同形态的编码串钉住端到端解码路径。
    #[test]
    fn asset_img_allows_ddnet_map_preview_only() {
        // encodeURIComponent("https://ddnet.org/mappreview/Kobra%204.map")
        let q = "url=https%3A%2F%2Fddnet.org%2Fmappreview%2FKobra%25204.map";
        assert_eq!(
            asset_img_target(Some(q)).as_deref(),
            Some("https://ddnet.org/mappreview/Kobra%204.map")
        );
        // 含 `#` 的地图名：页面编成 `%23`，代理只解查询那一层、原样把 `%23` 发上游。
        let q = "url=https%3A%2F%2Fddnet.org%2Fmappreview%2FXeno%2520Race%2520%25231.map";
        assert_eq!(
            asset_img_target(Some(q)).as_deref(),
            Some("https://ddnet.org/mappreview/Xeno%20Race%20%231.map")
        );
        // 含字面 `%` 的地图名：页面编成 `%25`，不得被当成坏转义拒绝。
        let q = "url=https%3A%2F%2Fddnet.org%2Fmappreview%2F100%2525.map";
        assert_eq!(
            asset_img_target(Some(q)).as_deref(),
            Some("https://ddnet.org/mappreview/100%25.map")
        );

        for ok in [
            "https://ddnet.org/mappreview/Kobra.map",
            "https://ddnet.org/mappreview/Kobra%204.map",
            "https://ddnet.org/mappreview/Xeno%20Race%20%231.map",
            "https://ddnet.org/mappreview/100%25.map",
            "https://ddnet.org/mappreview/地图.map",
        ] {
            assert!(asset_img_allowed(ok), "合法地图预览 URL 被误拒：{ok}");
        }
        for bad in [
            // 非 .map / 空文件名
            "https://ddnet.org/mappreview/Kobra.png",
            "https://ddnet.org/mappreview/.map",
            // 查询串 / 片段 / 反斜杠
            "https://ddnet.org/mappreview/Kobra.map?next=http://127.0.0.1/secret",
            "https://ddnet.org/mappreview/Kobra.map#frag",
            "https://ddnet.org/mappreview/a\\b.map",
            // 嵌套路径 / 上跳 / 二次转义
            "https://ddnet.org/mappreview/a/b.map",
            "https://ddnet.org/mappreview/../secret.map",
            "https://ddnet.org/mappreview/a%2Fb.map",
            "https://ddnet.org/mappreview/%2e%2e%2Fsecret.map",
            "https://ddnet.org/mappreview/a%2e%2eb.map",
            // 一次解码后仍是结构字符 / 控制字符 / 坏转义
            "https://ddnet.org/mappreview/a%5Cb.map",
            "https://ddnet.org/mappreview/a%3Fb.map",
            "https://ddnet.org/mappreview/a%00b.map",
            "https://ddnet.org/mappreview/a%2Gb.map",
            "https://ddnet.org/mappreview/100%.map",
            "https://ddnet.org/mappreview/100%2.map",
            // 域名伪造 / 协议
            "https://ddnet.org.evil.com/mappreview/Kobra.map",
            "https://ddnet.org@evil.com/mappreview/Kobra.map",
            "http://ddnet.org/mappreview/Kobra.map",
            "https://evil.com/mappreview/Kobra.map",
            "",
        ] {
            assert!(!asset_img_allowed(bad), "危险地图预览 URL 被误放行：{bad}");
        }

        // 查询串里的 `?` 与上跳段经一次解码后仍是明文，必须拒绝。
        assert!(asset_img_target(Some(
            "url=https%3A%2F%2Fddnet.org%2Fmappreview%2FKobra.map%3Fx%3D1"
        ))
        .is_none());
        assert!(asset_img_target(Some(
            "url=https%3A%2F%2Fddnet.org%2Fmappreview%2F..%2Fsecret.map"
        ))
        .is_none());
    }

    /// 白名单 URL 仍可能遇到 3xx；代理不能替上游跳到内网。
    #[test]
    fn asset_img_proxy_does_not_follow_redirect() {
        use std::net::TcpListener;
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::Arc;
        use std::thread;

        let inner_hit = Arc::new(AtomicBool::new(false));
        let inner = TcpListener::bind(("127.0.0.1", 0)).expect("绑定内层服务器");
        let inner_port = inner.local_addr().expect("内层地址").port();
        let hit_flag = inner_hit.clone();
        let inner_thread = thread::spawn(move || {
            let (mut sock, _) = inner.accept().expect("内层收到请求");
            hit_flag.store(true, Ordering::SeqCst);
            let mut buf = [0u8; 1024];
            let _ = sock.read(&mut buf);
            sock.write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: 13\r\n\r\nprivate-secret",
            )
            .expect("写内层响应");
        });

        let outer = TcpListener::bind(("127.0.0.1", 0)).expect("绑定重定向服务器");
        let outer_port = outer.local_addr().expect("外层地址").port();
        let outer_thread = thread::spawn(move || {
            let (mut sock, _) = outer.accept().expect("外层收到请求");
            let mut buf = [0u8; 1024];
            let _ = sock.read(&mut buf);
            let body = format!(
                "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:{inner_port}/secret\r\nContent-Length: 0\r\n\r\n"
            );
            sock.write_all(body.as_bytes()).expect("写 302");
        });

        let sink = TcpListener::bind(("127.0.0.1", 0)).expect("绑定响应接收端");
        let sink_addr = sink.local_addr().expect("接收端地址");
        let sink_thread = thread::spawn(move || {
            let (mut sock, _) = sink.accept().expect("接收代理响应");
            let mut out = String::new();
            let _ = sock.read_to_string(&mut out);
            out
        });

        let mut sock = TcpStream::connect(sink_addr).expect("连接响应接收端");
        proxy_binary(&mut sock, &format!("http://127.0.0.1:{outer_port}/start"));
        drop(sock);
        let response = sink_thread.join().expect("接收线程");
        outer_thread.join().expect("外层线程");
        if inner_hit.load(Ordering::SeqCst) {
            inner_thread.join().expect("内层线程");
        }

        assert!(
            !inner_hit.load(Ordering::SeqCst),
            "代理跟随了 302 到内网地址"
        );
        assert!(
            !response.contains("private-secret"),
            "内网响应被回显：{response}"
        );
    }

    /// 查询串 percent-decode：`encodeURIComponent` 把 `:` `/` 都编成 %XX，必须还原。
    #[test]
    fn percent_decode_restores_encoded_url() {
        let enc = "https%3A%2F%2Fup.muui.cn%2FDDNet%2Fassets%2Fx.png";
        assert_eq!(
            percent_decode(enc).as_deref(),
            Some("https://up.muui.cn/DDNet/assets/x.png")
        );
    }

    /// /asset-img 查询串必须先剥 `url=` 再解码（2026-12-13 预览全 403 真因的回归锁）。
    /// 纯解析、不依赖网络；同时确认危险 URL 与缺参数名仍被拒。
    #[test]
    fn asset_img_query_strips_param_name_before_decode() {
        let q = "url=https%3A%2F%2Fup.muui.cn%2FDDNet%2Fassets%2Fhash%2Fdb903f86b16e.png%21%2Fformat%2Fwebp";
        assert_eq!(
            asset_img_target(Some(q)).as_deref(),
            Some("https://up.muui.cn/DDNet/assets/hash/db903f86b16e.png!/format/webp")
        );
        // 少了 url= 参数名：不能因为整串 decode 就误放行
        assert!(asset_img_target(Some(
            "https%3A%2F%2Fup.muui.cn%2FDDNet%2Fassets%2Fx.png"
        ))
        .is_none());
        // 危险 URL 即便带正确的参数名也要被白名单拦下
        assert!(asset_img_target(Some("url=https%3A%2F%2Fevil.com%2Fx.png")).is_none());
        assert!(asset_img_target(None).is_none());
    }

    /// 手工验证上游链路（默认 ignored：需要外网）。`cargo test --release --lib
    /// tool_proxy::tests::skins_endpoint_reaches_ddnet -- --ignored`。
    #[test]
    #[ignore = "需要网络：手工验证 /skins 上游取数"]
    fn skins_endpoint_reaches_ddnet() {
        let Some(port) = ensure_started() else { return };
        let mut sock = TcpStream::connect(("127.0.0.1", port)).expect("连接本地代理");
        let req = format!(
            "GET /skins?token={} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n",
            session_token()
        );
        sock.write_all(req.as_bytes()).expect("写请求");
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
