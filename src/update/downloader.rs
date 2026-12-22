//! 下载更新包并落到中转文件。对齐 Python `update/downloader.py`（那里用
//! `QNetworkAccessManager` + `downloadProgress` 信号；这里换成阻塞读取 + 进度回调）。
//!
//! ★ 分块读写而不是 `read_to_vec()`：更新包实测几十 MB 一档（27MB 量级），要留出进度反馈，且避免把
//! 整个响应体先堆在内存里再落盘（内存指标是硬约束）。

use std::path::{Path, PathBuf};

use super::checker::{MAX_BODY, USER_AGENT};

/// 手工跟随重定向的最大跳数。GitHub Release 实测 1~2 跳；有界才不会绕圈。
const MAX_REDIRECTS: usize = 5;

/// 更新包落地路径：`<程序目录>/update/curseen_update.zip`。
///
/// 不用 `%TEMP%`：用户要求"运行程序产生的文件留在程序目录"。放在 `update/` 子目录而不是
/// 摊在根目录，替换完成后由更新脚本把整个目录删掉。
pub fn update_zip_path() -> PathBuf {
    crate::core::paths::update_dir().join("curseen_update.zip")
}

/// 把 `url` 下载到 `dest`。`on_progress(已收字节, 总字节)` 在每块之后回调一次；
/// 服务端未给 `Content-Length` 时 `total` 为 0（调用方据此显示"未知总量"）。
///
/// 阻塞函数：调用方负责放到后台线程（见 `update::task`）。
pub fn download_to_file<F>(url: &str, dest: &Path, on_progress: F) -> Result<(), String>
where
    F: FnMut(u64, u64),
{
    // 只允许从官方 Gitee 域名拉更新包：挡掉仓库被控时 API 可能回填的
    // `file://` / 内网地址等恶意 `browser_download_url`（ureq 默认跟重定向、且支持
    // `file:` 协议，SSRF 面不能裸开）。**这道策略只在更新这条路上有**——
    // 脚本的 `ext:download` 是用户自己的代码，不套它（信任模型见 API.md）。
    if !super::checker::is_safe_update_url(url) {
        return Err(format!("拒绝非信任更新地址: {url}"));
    }
    // 更新包也禁止**自动**跟随重定向：首 URL 过白名单不等于重定向目标可信。
    // 但 GitHub Release 资产必然 302 到 objects.githubusercontent.com，全禁会让备用源
    // 恒失败；所以手工逐跳跟随，并对每一跳重新过白名单（见 `redirect_target`）。
    let agent = crate::platform::http::update_agent(None);
    let headers = [("User-Agent".to_string(), USER_AGENT.to_string())];
    let mut current = url.to_string();
    for _ in 0..=MAX_REDIRECTS {
        let mut req = agent.get(&current);
        for (k, v) in &headers {
            req = req.header(k.as_str(), v.as_str());
        }
        // 这里只给"连接这一层"的上下文；"下载失败"的外层前缀由调用方加。
        let mut resp = req.call().map_err(|e| format!("连接失败: {e}"))?;
        let status = resp.status().as_u16();
        if !(300..400).contains(&status) {
            return crate::platform::http::stream_body_to_file(
                resp.body_mut(),
                dest,
                MAX_BODY,
                on_progress,
            )
            .map(|_| ());
        }
        let location = resp
            .headers()
            .get("location")
            .and_then(|v| v.to_str().ok())
            .map(str::to_string)
            .ok_or_else(|| format!("重定向缺少 Location（{status}）: {current}"))?;
        let next = redirect_target(&current, &location)?;
        log::info!("更新包下载重定向：{current} -> {next}");
        current = next;
    }
    Err(format!("重定向次数过多（超过 {MAX_REDIRECTS} 次）: {url}"))
}

/// 把 `Location` 解析成绝对 URL（不引 URL 解析 crate：只覆盖 http(s) 的常见形态）。
///
/// 支持绝对 URL、协议相对（`//host/path`）、根相对（`/path`）与路径相对（`next.zip`）。
/// 非 http(s) 的绝对形式（`file:` / `javascript:` 等）原样返回，交给白名单拒绝。
fn resolve_redirect_url(base: &str, location: &str) -> Result<String, String> {
    let loc = location.trim();
    if loc.is_empty() {
        return Err("重定向 Location 为空".to_string());
    }
    if loc.chars().any(|c| c.is_control()) {
        return Err(format!("重定向 Location 含控制字符: {location:?}"));
    }
    // 带 scheme 的绝对形式：原样返回，由白名单决定是否可信。
    if has_scheme(loc) {
        return Ok(loc.to_string());
    }
    let (scheme, rest) = base
        .split_once("://")
        .ok_or_else(|| format!("基础 URL 不是绝对地址: {base}"))?;
    let (authority, base_path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    if loc.starts_with("//") {
        return Ok(format!("{scheme}:{loc}"));
    }
    if loc.starts_with('/') {
        return Ok(format!("{scheme}://{authority}{loc}"));
    }
    let base_path = base_path.split(['?', '#']).next().unwrap_or("/");
    if loc.starts_with('?') || loc.starts_with('#') {
        return Ok(format!("{scheme}://{authority}{base_path}{loc}"));
    }
    let dir = match base_path.rfind('/') {
        Some(i) => &base_path[..=i],
        None => "/",
    };
    Ok(format!("{scheme}://{authority}{dir}{loc}"))
}

/// `s` 是否以 URI scheme 开头（`https:` / `file:` …，而不是 `a/b:c` 这类相对路径）。
fn has_scheme(s: &str) -> bool {
    let Some(colon) = s.find(':') else {
        return false;
    };
    let scheme = &s[..colon];
    !scheme.is_empty()
        && !scheme.contains('/')
        && scheme.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
        && scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
}

/// 解析一跳重定向并校验目标白名单。
fn redirect_target(current: &str, location: &str) -> Result<String, String> {
    let next = resolve_redirect_url(current, location)?;
    if !super::manifest::is_safe_download_redirect(&next) {
        return Err(format!("拒绝非官方更新重定向地址: {next}"));
    }
    Ok(next)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 重定向白名单：官方仓库地址与官方 Release 资产 CDN 放行，其余（含内网 / file / 仿冒域）拒绝。
    #[test]
    fn redirect_whitelist_is_official_only() {
        for good in [
            "https://gitee.com/qiuzongman/curseen/releases/download/2.4.0/CurSeen_2.4.0.zip",
            "https://gitee.com/qiuzongman/curseen/attach_files/4291231/download/CurSeen_2.5.0.zip",
            "https://foruda.gitee.com/attach_file/1797951543547492104/curseen_2.5.0.zip?token=x&ts=1797952554&attname=CurSeen_2.5.0.zip",
            "https://github.com/zongmanqiu/CurSeen/releases/download/2.4.0/CurSeen_2.4.0.zip",
            "https://objects.githubusercontent.com/github-production-release-asset-2e65be/1/2?X-Amz-Algorithm=AWS4-HMAC-SHA256&X-Amz-Signature=x",
            "https://release-assets.githubusercontent.com/github-production-release-asset/1/2?x=y",
        ] {
            assert!(
                super::super::manifest::is_safe_download_redirect(good),
                "官方跳转目标应放行：{good}"
            );
        }
        for bad in [
            "http://127.0.0.1:8080/x.zip",
            "http://localhost/x",
            "file:///C:/Windows/win.ini",
            "https://evil.example/CurSeen_2.4.0.zip",
            "https://objects.githubusercontent.com.evil.example/x",
            "https://github.com.evil.example/zongmanqiu/CurSeen/x.zip",
            "https://foruda.gitee.com.evil.example/attach_file/x.zip",
            "https://foruda.gitee.com/other_path/x.zip",
            "http://objects.githubusercontent.com/x",
        ] {
            assert!(
                !super::super::manifest::is_safe_download_redirect(bad),
                "非官方跳转目标不该放行：{bad}"
            );
        }
    }

    /// 相对 / 协议相对 / 绝对 `Location` 都要能拼成绝对 URL。
    #[test]
    fn redirect_location_resolves_against_the_current_url() {
        let base =
            "https://github.com/zongmanqiu/CurSeen/releases/download/2.4.0/CurSeen_2.4.0.zip";
        assert_eq!(
            resolve_redirect_url(base, "https://objects.githubusercontent.com/a?b=1").unwrap(),
            "https://objects.githubusercontent.com/a?b=1"
        );
        assert_eq!(
            resolve_redirect_url(base, "//release-assets.githubusercontent.com/x").unwrap(),
            "https://release-assets.githubusercontent.com/x"
        );
        assert_eq!(
            resolve_redirect_url(base, "/qiuzongman/curseen/x.zip").unwrap(),
            "https://github.com/qiuzongman/curseen/x.zip"
        );
        assert_eq!(
            resolve_redirect_url(base, "next.zip").unwrap(),
            "https://github.com/zongmanqiu/CurSeen/releases/download/2.4.0/next.zip"
        );
        assert_eq!(
            resolve_redirect_url(base, "file:///C:/Windows/win.ini").unwrap(),
            "file:///C:/Windows/win.ini"
        );
    }

    /// 一跳的解析 + 白名单：GitHub 官方 CDN 放行，内网 / file / 非官方域拒绝。
    #[test]
    fn redirect_target_only_allows_official_hosts() {
        let gh =
            "https://github.com/zongmanqiu/CurSeen/releases/download/2.4.0/CurSeen_2.4.0.zip";
        assert!(redirect_target(
            gh,
            "https://objects.githubusercontent.com/github-production-release-asset/x?X-Amz-Signature=abc"
        )
        .is_ok());
        assert!(redirect_target(gh, "//release-assets.githubusercontent.com/x").is_ok());
        for bad in [
            "http://127.0.0.1/x.zip",
            "file:///C:/Windows/win.ini",
            "https://evil.example/x.zip",
            "https://objects.githubusercontent.com.evil.example/x",
        ] {
            assert!(redirect_target(gh, bad).is_err(), "不该放行：{bad}");
        }
    }

    #[test]
    fn zip_path_is_portable_update_dir() {
        let p = update_zip_path();
        assert!(p.is_absolute(), "程序目录应是绝对路径: {p:?}");
        assert_eq!(
            p.file_name().and_then(|s| s.to_str()),
            Some("curseen_update.zip")
        );
        assert_eq!(p.parent(), Some(crate::core::paths::update_dir().as_path()));
        // 便携约束：不落到 %TEMP%，也不落到 %APPDATA%。
        assert_eq!(
            p.parent().and_then(|d| d.parent()),
            Some(crate::core::paths::app_dir().as_path())
        );
    }

    /// ★ 回归：下载必须走**无全局超时**的构造路。
    /// 全局超时覆盖整个响应体读取，任何时限都会掐到慢网络用户（10s 版实测半路
    /// 「timeout: global」；600s 版同样存在被掐面，用户拍板取消总时限）。
    #[test]
    fn unbounded_agent_has_no_global_timeout() {
        use std::time::Duration;
        let a = crate::platform::http::agent_unbounded();
        assert!(
            a.config().timeouts().global.is_none(),
            "下载 Agent 不得带全局超时（会掐到慢网络用户）"
        );
        // 对照组：限时构造的全局超时应原样生效。
        assert_eq!(
            crate::platform::http::agent(Duration::from_secs(7))
                .config()
                .timeouts()
                .global,
            Some(Duration::from_secs(7)),
            "限时 agent() 的语义不应被连带改动"
        );
    }
}
