//! 阻塞 HTTP（worker 线程专用）。
//!
//! 本模块同时是全仓**唯一的 `ureq::Agent` 构造点**：AI 对话窗（[`crate::platform::ai_chat`]）
//! 的 `post_json`、`ext:http`（`scripting::api_ext`）与自动更新（`update::checker`）
//! 三条链路都从这里取 Agent，任何新增的 HTTP 调用也必须走 [`agent`]——
//! 理由见该函数文档（漏出一个自带配置的 Agent 就是一个 HTTPS 运行期 panic）。
//! 依赖方向仍是单项的：平台层不得反向引用脚本层（core←platform←scripting）。
//!
//! 阻塞上限由调用方给定（[`agent_unbounded`] 例外：下载不限总时长）；必须在**非 UI 线程**调用。
//!
//! - AI 对话 `/chat/completions`：`post_json` 发 POST、读全文，把 `(status, body)`
//! 交回窗口线程做 UI。
//! - 其余 GET/PUT/DELETE：`scripting::api_ext::http_blocking`（Lua 错误语义）
//! 与 `update/`（版本检查 / 下载）各自用自己的超时参数调 [`agent`]。

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// 构造一个 HTTP 客户端（带全局超时）。**全仓唯一的构造点。**
///
/// ★★ `provider` 与 `root_certs` 两个都必须显式写出，缺一个就出事：
///
/// - **`provider`**：`ureq` 的默认 provider 是 `Rustls`（`#[default]`）。只要有人动了
/// `Cargo.toml` 里 `ureq` 的 features 却没同步这里，结果**不是编译报错，而是
/// 运行期 panic** —— `provider is X but feature is not enabled: X`
/// （实测过，详见 `Cargo.toml` 的 `ureq` 注释）。
/// - **`root_certs`**：不指定会落到默认的 `RootCerts::WebPki`，它会
/// `disable_built_in_roots(true)`，**丢掉 Windows 系统根证书库**、改用 ureq 打包的
/// 根；实测那样配 6 个站点有 2 个握手失败。必须指定 `PlatformVerifier` 才走真正的
/// 系统信任链。
///
/// ⇒ 所以 Agent 集中在这一处构造，各处不得自配。
pub fn agent(global_timeout: Duration) -> ureq::Agent {
    agent_impl(Some(global_timeout))
}

/// 无**全局**超时的变体：下载更新包专用（用户拍板）。
///
/// 全局超时覆盖**整个响应体读取**——更新包 27MB，网络不好的用户要下好几分钟，
/// 任何总时限都是在掐他们（10s 版实测「下载到一半 timeout: global」，600s 版仍有
/// 被掐的理论面）。下载宁可一直等，也不能半路失败。注意 ureq 3.4 的默认连接
/// 超时同样是 `None`；本函数只表示“不设全局总时限”，并不保证连接或读取会按时失败。
pub fn agent_unbounded() -> ureq::Agent {
    agent_impl(None)
}

fn agent_impl(global_timeout: Option<Duration>) -> ureq::Agent {
    ureq::Agent::config_builder()
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .provider(ureq::tls::TlsProvider::NativeTls)
                .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                .build(),
        )
        .timeout_global(global_timeout)
        .build()
        .into()
}

/// 脚本 `ext:http` 专用：60s 总超时，保留 4xx/5xx 响应供脚本判断。
pub fn script_http_agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .provider(ureq::tls::TlsProvider::NativeTls)
                .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                .build(),
        )
        .timeout_global(Some(Duration::from_secs(60)))
        // 脚本需要自行处理 4xx/5xx 的状态码与响应体，不能让 ureq 提前转成 Err。
        .http_status_as_error(false)
        .build()
        .into()
}

/// 更新链路专用：共享 TLS/超时配置，并禁止自动跟随重定向。
pub fn update_agent(global_timeout: Option<Duration>) -> ureq::Agent {
    ureq::Agent::config_builder()
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .provider(ureq::tls::TlsProvider::NativeTls)
                .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                .build(),
        )
        .timeout_global(global_timeout)
        .max_redirects(0)
        .build()
        .into()
}

/// POST JSON 并读取全部响应体。
///
/// 返回 `(HTTP 状态码, body)`；网络层失败（连接不上、超时等）状态码为 0、
/// 错误信息放进 body——调用方（AI 对话窗口）统一按文本展示，不再细分错误类型。
pub fn post_json(url: &str, headers: &[(String, String)], body: &str) -> (i64, String) {
    let agent = agent(Duration::from_secs(60));
    let mut req = agent.post(url).header("Content-Type", "application/json");
    for (k, v) in headers {
        req = req.header(k.as_str(), v.as_str());
    }
    match req.send(body.to_string()) {
        Ok(resp) => {
            let status = resp.status().as_u16() as i64;
            let text = resp.into_body().read_to_string().unwrap_or_default();
            (status, text)
        }
        Err(e) => (0, format!("请求失败：{e}")),
    }
}

/// 流式下载到文件：先写目标同目录的唯一临时文件，成功后再**原子改名**；
/// 任何中途失败都只删掉本次的半成品。返回落盘字节数。
///
/// 这一份是**全仓唯一的流式下载实现**（从 `update/downloader` 搬来并参数化）：
/// 更新包与脚本的 `ext:download` 都走它——分块读写（不把整包堆进内存）、
/// `Content-Length` 校验、大小上限、失败清理，这些纪律只写一遍。
///
/// 三个参数的来源要说清：
/// · `headers`：调用方给（脚本可带 `Authorization` 之类）；
/// · `max_bytes`：调用方给（更新包用 64 MB，脚本用 [`SCRIPT_DOWNLOAD_MAX`]）；
/// · 超时：普通下载**不限总时长**（[`agent_unbounded`]）——全局超时覆盖整个响应体
/// 读取，慢网络会半路被掐；ureq 默认连接/读取超时为 None，静默对端仍可能长期阻塞。
pub fn download_to_file<F: FnMut(u64, u64)>(
    url: &str,
    dest: &Path,
    headers: &[(String, String)],
    max_bytes: u64,
    on_progress: F,
) -> Result<u64, String> {
    download_to_file_with_agent(
        agent_unbounded(),
        url,
        dest,
        headers,
        max_bytes,
        on_progress,
    )
}

/// 与 [`download_to_file`] 相同，但允许调用方提供带额外策略（如禁止重定向）的 Agent。
pub fn download_to_file_with_agent<F: FnMut(u64, u64)>(
    agent: ureq::Agent,
    url: &str,
    dest: &Path,
    headers: &[(String, String)],
    max_bytes: u64,
    on_progress: F,
) -> Result<u64, String> {
    let mut req = agent.get(url);
    for (k, v) in headers {
        req = req.header(k.as_str(), v.as_str());
    }
    // 这里只给"连接这一层"的上下文；"下载失败"的外层前缀由调用方加，避免出现
    // 「下载失败：下载失败: …」这种重复（更新页与商店各自有自己的动作名）。
    let mut resp = req.call().map_err(|e| format!("连接失败: {e}"))?;
    stream_body_to_file(resp.body_mut(), dest, max_bytes, on_progress)
}

/// 把响应体流式写入 `dest`：每次下载在目标同目录建唯一临时文件，成功后原子改名，
/// 任何中途失败都只删掉自己的临时文件。返回落盘字节数。
///
/// 需要自己处理重定向的调用方（更新包下载）在拿到最终响应后也走这里，落盘纪律只写一遍。
pub fn stream_body_to_file<F: FnMut(u64, u64)>(
    body: &mut ureq::Body,
    dest: &Path,
    max_bytes: u64,
    on_progress: F,
) -> Result<u64, String> {
    // `content_length()` 在分块传输/gzip 下可能为 None，那时退化成"未知总量"。
    let total = body.content_length().unwrap_or(0);
    let mut reader = body.with_config().limit(max_bytes).reader();
    write_stream_to_path(&mut reader, total, dest, on_progress)
}

/// 本次下载专用的临时文件路径（目标同目录，保证原子 rename 不跨卷）。
/// 固定 `<dest>.partial` 会让并发/重复下载相互覆盖并清理对方的半成品，故每次取新名。
fn unique_temp_path(dest: &Path) -> PathBuf {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let dir = dest.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."));
    let pid = std::process::id();
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    for _ in 0..64 {
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let candidate = dir.join(format!(".curseen-dl-{pid}-{seq}-{nanos}.part"));
        if !candidate.exists() {
            return candidate;
        }
    }
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    dir.join(format!(".curseen-dl-{pid}-{seq}-{nanos}.part"))
}

/// 成功改名后清空路径，其余任何返回路径（含提前 Err）都只清理自己这一个临时文件。
struct TempGuard(PathBuf);

impl Drop for TempGuard {
    fn drop(&mut self) {
        if !self.0.as_os_str().is_empty() {
            let _ = std::fs::remove_file(&self.0);
        }
    }
}

fn write_stream_to_path<R: Read, F: FnMut(u64, u64)>(
    reader: &mut R,
    total: u64,
    dest: &Path,
    mut on_progress: F,
) -> Result<u64, String> {
    if let Some(parent) = dest.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent).map_err(|e| format!("创建下载目录失败: {e}"))?;
    }
    let mut guard = TempGuard(unique_temp_path(dest));
    let mut file =
        std::fs::File::create(&guard.0).map_err(|e| format!("创建临时文件失败: {e}"))?;
    let mut buf = vec![0u8; CHUNK];
    let mut received = 0u64;
    loop {
        let n = reader
            .read(&mut buf)
            .map_err(|e| format!("读取响应失败: {e}"))?;
        if n == 0 {
            break;
        }
        if let Err(e) = file.write_all(&buf[..n]) {
            return Err(format!("写入临时文件失败: {e}"));
        }
        received += n as u64;
        on_progress(received, total);
    }
    if let Err(e) = file.flush() {
        return Err(format!("写入临时文件失败: {e}"));
    }
    drop(file);
    if received == 0 {
        return Err("下载内容为空".to_string());
    }
    // 服务端给了 Content-Length 就校验：对不上说明传输被截断。
    if total != 0 && received != total {
        return Err(format!(
            "下载不完整: 收到 {received} 字节 / 期望 {total} 字节"
        ));
    }
    std::fs::rename(&guard.0, dest).map_err(|e| format!("保存下载文件失败: {e}"))?;
    guard.0.clear();
    Ok(received)
}

/// 取一段文本响应（GET，带 UA）。上限 `max_bytes`；非 2xx 或网络失败给原因。
///
/// 只给"小文本"用（脚本清单、版本号这类）；大文件走 [`download_to_file`]。
///
/// ★ **必须是带总时限的 agent**：清单拉取占用 `store_task` 的 `BusyGuard`，无总超时的
/// agent 遇上"连上了但一直不回正文"的服务器，会让在线脚本库永远停在"正在获取清单…"
/// （按钮全灰、也取消不了）。30 s 对一张几十 KB 的清单足够。
/// `update::checker::get_text` 是刻意保留的同形实现（那边 10 s、且下载口另有域名白名单）。
pub fn get_text(url: &str, max_bytes: u64) -> Result<String, String> {
    let mut resp = agent(std::time::Duration::from_secs(30))
        .get(url)
        .header("User-Agent", DEFAULT_UA)
        .call()
        .map_err(|e| format!("请求失败: {e}"))?;
    resp.body_mut()
        .with_config()
        .limit(max_bytes)
        .lossy_utf8(true)
        .read_to_string()
        .map_err(|e| format!("读取响应失败: {e}"))
}

/// 每次读的块大小（64KB：够大以减少系统调用，又不至于让进度显示卡顿）。
const CHUNK: usize = 64 * 1024;

/// 脚本下载的默认上限（`ext:download`）：512 MiB。
///
/// 面板自动更新用的是 `update::checker::MAX_BODY`（64 MB，更新包实测 27MB 量级）；
/// 脚本要下的是"zip 素材包"这类东西，给一个更大的、但**仍然有头**的数——
/// 没头的下载在一个常驻小工具里是失控。
pub const SCRIPT_DOWNLOAD_MAX: u64 = 512 * 1024 * 1024;

/// 默认 UA：与更新包同一串（有些站点直接拒绝 ureq 的默认 UA）。
pub const DEFAULT_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) CurSeen/2.0";

#[cfg(test)]
mod tests {
    use super::*;
    use std::io;
    use std::sync::atomic::{AtomicU64, Ordering};

    struct TestDir(PathBuf);

    impl TestDir {
        fn new(tag: &str) -> Self {
            static SEQ: AtomicU64 = AtomicU64::new(0);
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos();
            let dir = std::env::temp_dir().join(format!(
                "curseen_http_{tag}_{}_{}_{}",
                std::process::id(),
                nanos,
                SEQ.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn temp_path_is_unique_per_dest_and_call() {
        let dir = TestDir::new("unique");
        let a = dir.path().join("a.bin");
        let b = dir.path().join("b.bin");
        let p1 = unique_temp_path(&a);
        let p2 = unique_temp_path(&a);
        assert_eq!(p1.parent(), a.parent(), "临时文件必须与目标同目录");
        assert_ne!(p1, p2, "同一目标重复调用必须给不同临时路径");
        assert_ne!(p1, unique_temp_path(&b));
        assert_ne!(p1.extension().and_then(|s| s.to_str()), Some("partial"));
    }

    #[test]
    fn stream_write_commits_and_leaves_legacy_partial_untouched() {
        let dir = TestDir::new("commit");
        let dest = dir.path().join("out.bin");
        let legacy = dest.with_extension("partial");
        std::fs::write(&legacy, b"stale").unwrap();

        let mut reader = io::Cursor::new(b"hello world".to_vec());
        let mut progress = Vec::new();
        let written = write_stream_to_path(&mut reader, 11, &dest, |got, total| {
            progress.push((got, total));
        })
        .unwrap();

        assert_eq!(written, 11);
        assert_eq!(std::fs::read(&dest).unwrap(), b"hello world");
        assert_eq!(progress, vec![(11, 11)]);
        assert_eq!(std::fs::read(&legacy).unwrap(), b"stale", "旧 partial 不该被碰");
        assert_eq!(
            std::fs::read_dir(dir.path()).unwrap().count(),
            2,
            "只应留下目标与旧 partial，无本轮临时文件"
        );
    }

    struct FailingReader;

    impl Read for FailingReader {
        fn read(&mut self, _buf: &mut [u8]) -> io::Result<usize> {
            Err(io::Error::other("模拟读取失败"))
        }
    }

    #[test]
    fn stream_write_failure_cleans_only_own_temp() {
        let dir = TestDir::new("fail");
        let dest = dir.path().join("out.bin");
        let legacy = dest.with_extension("partial");
        std::fs::write(&legacy, b"stale").unwrap();

        let err = write_stream_to_path(&mut FailingReader, 10, &dest, |_, _| {}).unwrap_err();
        assert!(err.contains("读取响应失败"), "错误须带操作上下文: {err}");
        assert!(!dest.exists(), "失败不得产出目标文件");
        assert_eq!(std::fs::read(&legacy).unwrap(), b"stale", "旧 partial 不该被删");
        assert_eq!(
            std::fs::read_dir(dir.path()).unwrap().count(),
            1,
            "本轮临时文件必须清理"
        );
    }

    #[test]
    fn stream_write_rename_failure_cleans_own_temp() {
        let dir = TestDir::new("rename");
        let dest = dir.path().join("already_a_dir");
        std::fs::create_dir(&dest).unwrap();
        let mut reader = io::Cursor::new(b"payload".to_vec());
        let err = write_stream_to_path(&mut reader, 7, &dest, |_, _| {}).unwrap_err();
        assert!(err.contains("保存下载文件失败"), "错误须带操作上下文: {err}");
        assert_eq!(
            std::fs::read_dir(dir.path()).unwrap().count(),
            1,
            "改名失败也要删自己的临时文件"
        );
    }
}
