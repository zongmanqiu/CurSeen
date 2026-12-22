//! 第六份独立差异审查报告剩余项的一致性门禁。
//!
//! R-08：补丁登记与源码标记此前只做单向核对（源码有标记 → 登记表有章节），
//! 于是“登记了却没标记”的补丁永远不会被抓住。这里反向核对 100 号起的登记章节，
//! 并要求补丁 110 的归档副本与 `.3rdParty` 副本同时带正式标记。
//!
//! P-01：`INPUT_WAKE_COVERED_BY_TRAIL` 的实际契约是“覆盖期内六类输入全部静默入队”，
//! 旧注释/登记文字却写成只限 MouseMove。这里钉住现口径，防止旧措辞被再次写回去。

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

fn main_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn project_root() -> PathBuf {
    main_dir()
        .parent()
        .expect("main 的上一级即项目根")
        .to_path_buf()
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|e| panic!("读 {path:?} 失败：{e}"))
}

fn patches_md() -> PathBuf {
    main_dir().join("tools/patches/wind-ui-rust-0.35.0/PATCHES.md")
}

/// 发现式定位 `.3rdParty` 里的 windui 源码根（不写死版本号）。
fn third_party_windui_src() -> PathBuf {
    let root = project_root().join(".3rdParty");
    let mut dirs: Vec<PathBuf> = std::fs::read_dir(&root)
        .unwrap_or_else(|e| panic!("读 {root:?} 失败：{e}"))
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_dir()
                && p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with("wind-ui-rust-"))
        })
        .collect();
    dirs.sort();
    let src = dirs
        .pop()
        .expect("找不到 .3rdParty/wind-ui-rust-*（门禁失效，不是“没打补丁”）")
        .join("src");
    assert!(src.is_dir(), "windui 源码目录不存在：{src:?}");
    src
}

/// `## 补丁 NNN` 的顶层章节号（`### …追加` 这类子节不算独立章节）。
fn registered_patch_ids(md: &str) -> BTreeSet<u32> {
    let mut ids = BTreeSet::new();
    for line in md.lines() {
        let Some(rest) = line.strip_prefix("## 补丁 ") else {
            continue;
        };
        let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        if digits.len() == 3 {
            if let Ok(id) = digits.parse() {
                ids.insert(id);
            }
        }
    }
    ids
}

fn collect_rs(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            collect_rs(&p, out);
        } else if p.extension().and_then(|x| x.to_str()) == Some("rs") {
            out.push(p);
        }
    }
}

/// R-08 反向门禁：登记表里 100 号及以后的每个章节，源码里都必须有正式标记。
///
/// 只从 100 起算：002–099 是迁移前的老章节，其标记形式不统一，一刀切会把
/// 历史补丁全部判红；100 起是当前补丁体系，必须逐号可追溯。
#[test]
fn every_registered_patch_from_100_on_has_a_source_marker() {
    let ids = registered_patch_ids(&read(&patches_md()));
    let recent: Vec<u32> = ids.iter().copied().filter(|id| *id >= 100).collect();
    assert!(
        recent.len() >= 10,
        "只从 PATCHES.md 提取到 {} 个 100+ 章节（{recent:?}）——\
         解析逻辑或登记表已坏，反向门禁会形同虚设",
        recent.len()
    );
    assert!(
        recent.contains(&110),
        "提取结果里没有 110（{recent:?}）——章节标题格式变了？"
    );

    let src = third_party_windui_src();
    let mut files = Vec::new();
    collect_rs(&src, &mut files);
    assert!(!files.is_empty(), "{src:?} 下没有 .rs 文件——扫错地方了");
    let mut all = String::new();
    for f in &files {
        all.push_str(&read(f));
        all.push('\n');
    }

    let missing: Vec<String> = recent
        .iter()
        .filter(|id| !all.contains(&format!("CurSeen 补丁 {id:03}")))
        .map(|id| format!("{id:03}"))
        .collect();
    assert!(
        missing.is_empty(),
        "以下补丁号在 PATCHES.md 已登记，但 .3rdParty 的 windui 源码里找不到 \
         `CurSeen 补丁 NNN` 正式标记：{missing:?}\n\
         ——AGENTS.md §六.9 要求被改文件用正式标记；补 110 这类缺口时不要给无关代码乱标"
    );
}

/// R-08 的另一半：110 的两份副本（`tools/patches/` 归档与 `.3rdParty`）都要有正式标记，
/// 且生产快路 helper 与对应测试旁各一处。
#[test]
fn patch_110_has_formal_markers_in_archive_and_third_party_copies() {
    let copies = [
        (
            "归档副本",
            main_dir().join("tools/patches/wind-ui-rust-0.35.0/src/render/skia.rs"),
        ),
        (
            ".3rdParty 副本",
            third_party_windui_src().join("render/skia.rs"),
        ),
    ];
    for (label, path) in copies {
        let body = read(&path);
        let marks = body.matches("CurSeen 补丁 110").count();
        assert!(
            marks >= 2,
            "{label}（{path:?}）只有 {marks} 处 `CurSeen 补丁 110` 正式标记：\
             生产快路 helper `blend_pixel_1to1` 与对应测试旁应各一处"
        );
    }
}

/// 把 PATCHES.md 切成「现行正文」与「历史原文引用块」。
///
/// 历史块从含 `历史原文（已被 2026-12-21 更正` 的行开始，随后连续的
/// 空行 / `>` 引用行都属于它；遇到其它行即结束（可有多段）。
fn split_patch_history(md: &str) -> (String, String) {
    const MARK: &str = "历史原文（已被 2026-12-21 更正";
    let mut current: Vec<&str> = Vec::new();
    let mut history: Vec<&str> = Vec::new();
    let mut in_history = false;
    for line in md.lines() {
        if !in_history && line.contains(MARK) {
            in_history = true;
            history.push(line);
        } else if in_history {
            if line.trim().is_empty() || line.trim_start().starts_with('>') {
                history.push(line);
            } else {
                in_history = false;
                current.push(line);
            }
        } else {
            current.push(line);
        }
    }
    (current.join("\n"), history.join("\n"))
}

fn scan_stale(name: &str, body: &str, patterns: &[&str], hits: &mut Vec<String>) {
    for (i, line) in body.lines().enumerate() {
        for pat in patterns {
            if line.contains(pat) {
                hits.push(format!(
                    "{name}:{} 含旧措辞「{pat}」：{}",
                    i + 1,
                    line.trim()
                ));
            }
        }
    }
}

/// P-01：注释/补丁登记必须按实际契约写——覆盖期内六类输入全部静默入队。
///
/// PATCHES.md 是史料（只增不减）：旧措辞只允许留在明确标注的“历史原文”引用块里，
/// 现行正文仍按新契约判。
#[test]
fn input_wake_contract_wording_matches_the_six_kind_implementation() {
    const STALE: &[&str] = &[
        "只允许输入桥",
        "其它输入事件仍走",
        "其它输入保持原唤醒语义",
        "其余事件（含按键、点击）仍由普通",
    ];

    let runtime = read(&main_dir().join("src/runtime/mod.rs"));
    let patches = read(&patches_md());
    let (current, _history) = split_patch_history(&patches);

    let mut hits = Vec::new();
    // runtime/mod.rs 没有历史豁免：旧措辞一处都不许有。
    scan_stale("src/runtime/mod.rs", &runtime, STALE, &mut hits);
    // PATCHES.md 只看历史块之外的现行正文。
    scan_stale(
        "tools/patches/wind-ui-rust-0.35.0/PATCHES.md（现行正文，历史引用块除外）",
        &current,
        STALE,
        &mut hits,
    );
    assert!(
        hits.is_empty(),
        "静默入队的旧口径又出现在现行正文里（实际实现是覆盖期六类输入全部静默入队）：\n  {}\n\
         ——现行契约请改注释/登记文字，历史原文只能放进标注清楚的引用块，不要改行为",
        hits.join("\n  ")
    );

    for (name, body) in [
        ("src/runtime/mod.rs", &runtime),
        ("tools/patches/wind-ui-rust-0.35.0/PATCHES.md", &patches),
    ] {
        for fact in ["六类", "静默入队"] {
            assert!(
                body.contains(fact),
                "{name} 缺少现口径「{fact}」——文档必须说明覆盖期内六类输入全部静默入队"
            );
        }
    }
    assert!(
        patches.contains("## 补丁 113"),
        "补丁 113 的登记章节不能删（补丁章节只增不减）"
    );
}

/// 取 `fn ...(` 起的一段源码，到下一个顶层 `fn ` 为止（够做结构断言）。
fn function_region<'a>(body: &'a str, needle: &str) -> &'a str {
    let start = body
        .find(needle)
        .unwrap_or_else(|| panic!("源码里找不到 {needle}"));
    let rest = &body[start + needle.len()..];
    let end = rest.find("\nfn ").unwrap_or(rest.len());
    &body[start..start + needle.len() + end]
}

/// 探针的临时行为方案不得落进 `assets/`：写到程序临时目录，模块也从同一根读。
///
/// 旧写法把草稿写进 `assets/Keyboard/behaviors/`，与探针自己的注释（"main/assets
/// 不落草稿"）自相矛盾，也与 AGENTS.md §一 的临时产物规则冲突。
#[test]
fn kbpet_scene_probe_writes_behavior_drafts_to_temp_not_assets() {
    let body = read(&main_dir().join("examples/kbpet_scene_probe.rs"));
    assert!(
        !body.contains(r#"keyboard_asset_dir().join("behaviors")"#),
        "探针仍把临时行为方案写进 assets/Keyboard/behaviors"
    );
    assert!(
        body.contains(r#"module_temp_dir("kbpet_scene_probe")"#),
        "探针应写到程序临时目录：paths::module_temp_dir(\"kbpet_scene_probe\")"
    );
    assert!(
        body.contains(r#".join("behaviors")"#),
        "临时根下必须建 behaviors/ 子目录（模块按 <root>/behaviors/<id>.json 读）"
    );
    assert!(
        body.contains("set_behavior_root"),
        "模块的行为加载 root 必须指向这个临时 root，否则写在那里也没人读"
    );
    assert!(
        body.contains("CleanupFile"),
        "临时行为方案仍要在作用域结束时删除"
    );
}

/// 三条固定 JSON 代理路由必须与二进制代理同策略：使用禁止重定向的 agent。
///
/// URL 虽是写死的，但"固定 URL 就允许跟随重定向"是两套口径；上游一旦返回 3xx，
/// 普通 agent 会替浏览器跳走，代理的"只取这几个地址"约束就名存实亡。
#[test]
fn tool_proxy_fixed_json_routes_use_no_redirect_agent() {
    let body = read(&main_dir().join("src/platform/tool_proxy.rs"));
    for route in [
        r#""/skins" => proxy("#,
        r#""/maps" => proxy("#,
        r#""/assets" => proxy("#,
    ] {
        assert!(body.contains(route), "固定 JSON 路由缺失：{route}");
    }
    assert!(
        body.contains(r#""/asset-img" => match asset_img_target"#),
        "/asset-img 必须继续走二进制代理分支"
    );
    let json_proxy = function_region(&body, "fn proxy(");
    assert!(
        json_proxy.contains("update_agent(Some(UPSTREAM_TIMEOUT))"),
        "JSON 代理必须使用禁止重定向的 update_agent：\n{json_proxy}"
    );
    assert!(
        !json_proxy.contains("http::agent("),
        "JSON 代理不得再用会跟随重定向的普通 agent：\n{json_proxy}"
    );
    let binary_proxy = function_region(&body, "fn proxy_binary(");
    assert!(
        binary_proxy.contains("update_agent(Some(UPSTREAM_TIMEOUT))"),
        "二进制代理的禁止重定向策略不得被回退：\n{binary_proxy}"
    );
}

/// 措辞门禁：`frame.rs` 里两处"静默入队"说明必须按六类输入的契约写。
///
/// 契约是「覆盖期内六类输入全部静默入队」，只写 MouseMove 会让后来人以为
/// 只有鼠标移动走这条路，从而把按键/点击的唤醒逻辑改回去。
#[test]
fn frame_comment_keeps_the_six_kind_silent_enqueue_wording() {
    let frame = read(&main_dir().join("src/runtime/frame.rs"));
    for stale in [
        "真时 MouseMove 静默入队",
        "输入桥接线程对 MouseMove 静默入队",
    ] {
        assert!(
            !frame.contains(stale),
            "src/runtime/frame.rs 仍有旧说法「{stale}」"
        );
    }
    for fresh in [
        "真时六类输入静默入队",
        "输入桥接线程对六类输入静默入队",
    ] {
        assert!(
            frame.contains(fresh),
            "src/runtime/frame.rs 缺少现口径「{fresh}」"
        );
    }
}

/// 补丁章节只增不减：113 的历史原文必须留档，且必须明确标注为历史。
#[test]
fn patch_113_keeps_its_historical_wording() {
    let patches = read(&patches_md());
    let (_current, history) = split_patch_history(&patches);
    assert!(
        !history.is_empty(),
        "PATCHES.md 里找不到 `历史原文（已被 2026-12-21 更正…` 标注的引用块"
    );
    for sentence in [
        "循环消费的 `MouseMove` 只入队、不额外唤醒，其它输入保持原唤醒语义。",
        "目前只允许输入桥在",
        "`InputEvent::MouseMove` 用它。首帧、特效不动画、其它输入事件仍走 `send`。",
    ] {
        assert!(
            history.contains(sentence),
            "PATCHES.md 的历史原文引用块缺少补丁 113 原句：{sentence}"
        );
    }
}
