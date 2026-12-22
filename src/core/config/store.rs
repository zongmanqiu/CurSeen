//! 脚本商店与更新源的地址常量，以及 `StoreSettings`（用户自定义的镜像地址）。

use serde::{Deserialize, Serialize};

// 兄弟子模块同属本模块命名空间，glob 互引（未用不告警）。

// ─── 主配置结构体 ───

/// 官方脚本清单的默认地址（Gitee 镜像）。
pub const DEFAULT_STORE_GITEE_URL: &str =
    "https://gitee.com/qiuzongman/CurSeen-Scripts/raw/main/scripts.json";
/// 官方脚本清单的默认地址（GitHub 镜像）。
pub const DEFAULT_STORE_GITHUB_URL: &str =
    "https://raw.githubusercontent.com/zongmanqiu/CurSeen-Scripts/main/scripts.json";

/// 本体更新清单的默认地址（Gitee raw CDN）。
pub const DEFAULT_UPDATE_GITEE_URL: &str =
    "https://raw.giteeusercontent.com/qiuzongman/curseen/raw/main/docs/update.json";
/// 本体更新清单的默认地址（GitHub raw）。
pub const DEFAULT_UPDATE_GITHUB_URL: &str =
    "https://raw.githubusercontent.com/zongmanqiu/CurSeen/refs/heads/main/docs/update.json";

/// 在线脚本库（设置页「官方资源下载」）。
///
/// ★ 两条清单地址**进配置**（用户口径）：换镜像/自建镜像都只改 `config.json`，
/// 不必重新编译；面板上的来源下拉选中的是哪一条也一并持久化（下次开面板还在）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct StoreSettings {
    /// Gitee 镜像的清单地址；空串 = 该来源不可用（界面按钮置灰、刷新跳过）。
    pub gitee_url: String,
    /// GitHub 镜像的清单地址；空串 = 该来源不可用。
    pub github_url: String,
    /// 选中的来源下标：0 = Gitee / 1 = GitHub。
    pub source: usize,
}

impl Default for StoreSettings {
    fn default() -> Self {
        Self {
            gitee_url: DEFAULT_STORE_GITEE_URL.to_string(),
            github_url: DEFAULT_STORE_GITHUB_URL.to_string(),
            source: 0,
        }
    }
}

impl StoreSettings {
    /// 两条地址按 [`StoreSettings::source`] 的下标顺序交出（`[Gitee, GitHub]`）。
    pub fn urls(&self) -> [String; 2] {
        [self.gitee_url.clone(), self.github_url.clone()]
    }

    /// 夹到合法范围（配置里手写成 9 也不许把界面弄崩）。
    pub fn source_index(&self) -> usize {
        self.source.min(1)
    }

    /// 写入选中来源（夹到 0..=1）。**返回是否真的改了**——面板每帧对账靠它判断脏，
    /// 恒返回 true 会让"开面板零操作也写一次盘"。
    pub fn set_source(&mut self, source: usize) -> bool {
        let source = source.min(1);
        if self.source == source {
            return false;
        }
        self.source = source;
        true
    }
}

/// 本体更新清单（About 页「版本更新」）。
///
/// 选中源**跟随** [`StoreSettings::source`]：同一台机器只需要在设置页「高级」卡里
/// 选一次 Gitee/GitHub，脚本包与本体更新走同一个镜像。两条清单地址仍可分别配置；
/// 但更新清单有官方域名白名单，自定义的非官方地址会在请求前被拒绝。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct UpdateSettings {
    /// Gitee 镜像的 `update.json` 地址；空串 = 该来源不可用。
    pub gitee_url: String,
    /// GitHub 镜像的 `update.json` 地址；空串 = 该来源不可用。
    pub github_url: String,
}

impl Default for UpdateSettings {
    fn default() -> Self {
        Self {
            gitee_url: DEFAULT_UPDATE_GITEE_URL.to_string(),
            github_url: DEFAULT_UPDATE_GITHUB_URL.to_string(),
        }
    }
}

impl UpdateSettings {
    /// 两条地址按 `[Gitee, GitHub]` 交出。
    pub fn urls(&self) -> [String; 2] {
        [self.gitee_url.clone(), self.github_url.clone()]
    }
}
