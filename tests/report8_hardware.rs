//! 第八份报告 P3-1 的回归测试（源码扫描式）：
//! `Renderer::Gpu` 强制模式在分层窗 / RDP 远程会话 / D2D 设备创建失败时，
//! 必须告警一次并退回软件渲染或 LayeredBackend，不得再用 `assert!` 终止进程。
//!
//! 扫描而不是行为测试：这三条分支要真实分层窗、RDP 会话、无可用适配器才触发，
//! 本机不可复现；能证明"没被改回 panic"的只有源码本身。
//!
//! 两份源码必须同步：补丁归档 `main/tools/patches/wind-ui-rust-0.35.0/` 与本地依赖
//! `.3rdParty/wind-ui-rust-0.35.0/`。归档是升级依赖时唯一的恢复依据，漂移即缺陷。

use std::fs;
use std::path::{Path, PathBuf};

fn repo_root() -> PathBuf {
    // tests/ 在 main/ 下，项目根是 main 的上一级。
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("main 的上一级即项目根")
        .to_path_buf()
}

fn read(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_else(|e| panic!("读 {path:?} 失败：{e}"))
}

/// 两份必须同步的 windui 源码：补丁归档 + 本地依赖。
fn windui_mod_rs_copies() -> Vec<PathBuf> {
    let root = repo_root();
    vec![
        root.join("main/tools/patches/wind-ui-rust-0.35.0/src/platform/win32/mod.rs"),
        root.join(".3rdParty/wind-ui-rust-0.35.0/src/platform/win32/mod.rs"),
    ]
}

const MARKER: &str = "★ CurSeen 补丁 115";

#[test]
fn gpu_forced_mode_never_asserts_near_requires_gpu() {
    for path in windui_mod_rs_copies() {
        let text = read(&path);
        let lines: Vec<&str> = text.lines().collect();
        let mut hits = 0usize;
        for (i, line) in lines.iter().enumerate() {
            if !line.contains("requires_gpu()") {
                continue;
            }
            hits += 1;
            // 上下文窗口：前 10 行、后 10 行。三个失败分支都不长，足够覆盖整段判据。
            let lo = i.saturating_sub(10);
            let hi = (i + 11).min(lines.len());
            let ctx = lines[lo..hi].join("\n");
            // 判 assert! 只看代码：注释里出现「原 assert! 改为…」是历史说明，不是 panic 源。
            let code_ctx = lines[lo..hi]
                .iter()
                .filter(|l| !l.trim_start().starts_with("//"))
                .copied()
                .collect::<Vec<_>>()
                .join("\n");
            assert!(
                !code_ctx.contains("assert!"),
                "{}:{} 的 `requires_gpu()` 附近仍有 assert!\
                 ——Renderer::Gpu 拿不到 GPU 时必须告警回退，不得终止：\n{code_ctx}",
                path.display(),
                i + 1
            );
            assert!(
                ctx.contains(MARKER),
                "{}:{} 的 `requires_gpu()` 附近缺少 `{MARKER}` 标记\
                 ——补丁号是升级依赖时唯一的恢复索引：\n{ctx}",
                path.display(),
                i + 1
            );
        }
        assert!(
            hits >= 3,
            "{} 里 `requires_gpu()` 只剩 {hits} 处，三层失败判据（分层窗 / RDP / D2D 创建失败）\
             应都在",
            path.display()
        );
    }
}

#[test]
fn both_windui_copies_carry_patch_115_marker() {
    for path in windui_mod_rs_copies() {
        let text = read(&path);
        assert!(
            text.contains(MARKER),
            "{} 缺少 `{MARKER}`：归档与 .3rdParty 必须同步",
            path.display()
        );
    }
}

#[test]
fn archived_and_local_windui_copies_are_byte_identical() {
    let copies = windui_mod_rs_copies();
    let a = fs::read(&copies[0]).unwrap_or_else(|e| panic!("读 {:?} 失败：{e}", copies[0]));
    let b = fs::read(&copies[1]).unwrap_or_else(|e| panic!("读 {:?} 失败：{e}", copies[1]));
    assert!(
        a == b,
        "两份 windui mod.rs 不一致（归档 {} 字节，.3rdParty {} 字节）\
         ——只改一处会让补丁在升级依赖后丢失或分叉",
        a.len(),
        b.len()
    );
}

#[test]
fn patch_record_registers_patch_115() {
    let record = read(&repo_root().join("main/tools/patches/wind-ui-rust-0.35.0/PATCHES.md"));
    assert!(
        record.contains("## 补丁 115"),
        "PATCHES.md 缺少 `## 补丁 115` 章节——源码里的补丁标记必须能回查到登记表"
    );
}

/// 第八份报告 P3-2：`gpu_sprite::draw` 过去对 `DrawCmd::Clear` 是空分支（静默忽略）。
/// Clear 的语义是擦除，静默跳过会把本该擦掉的像素留下；GPU 路径必须显式报错，
/// 交给 `web_out.rs` 既有的 GPU 失败回退走 CPU。
///
/// 无 D3D 设备也能验证的部分：纯判定函数存在、被 `render_with_view` 在 `ensure_target`
/// 之前调用、错误信息可回退，以及 `draw` 内的 Clear 分支确实 `return Err`。
#[test]
fn gpu_sprite_rejects_clear_instead_of_silently_dropping() {
    let path = repo_root().join("main/src/platform/gpu_sprite.rs");
    let text = read(&path);
    assert!(
        text.contains("fn draw_list_has_clear("),
        "{} 缺少无设备的纯判定 `draw_list_has_clear`",
        path.display()
    );

    // 判定必须在进入 D3D（ensure_target / 绑定 RT）之前。
    let render_fn = text
        .find("pub(crate) fn render_with_view(")
        .unwrap_or_else(|| panic!("{} 里找不到 render_with_view", path.display()));
    let check = text
        .find("draw_list_has_clear(list)")
        .unwrap_or_else(|| panic!("{} 的 render_with_view 未调用 draw_list_has_clear", path.display()));
    let target = text
        .find("self.ensure_target(width, height)?")
        .unwrap_or_else(|| panic!("{} 里找不到 ensure_target 调用", path.display()));
    assert!(
        render_fn < check && check < target,
        "{}：Clear 判定必须在进入 D3D（ensure_target）之前（render={render_fn} check={check} target={target}）",
        path.display()
    );
    assert!(
        text.contains("GPU sprite 不支持 DrawCmd::Clear，回退 CPU"),
        "{}：Clear 的错误信息缺失——回退日志与判据都靠它",
        path.display()
    );

    // draw 内的 Clear 分支必须 return Err，不能是空分支。
    let lines: Vec<&str> = text.lines().collect();
    let branch = lines
        .iter()
        .position(|line| line.trim() == "DrawCmd::Clear(_) => {")
        .unwrap_or_else(|| panic!("{}：draw 里的 Clear 分支不见了", path.display()));
    let body: Vec<&str> = lines[branch + 1..]
        .iter()
        .take_while(|line| line.trim() != "}")
        .copied()
        .collect();
    let body = body.join("\n");
    assert!(
        body.contains("return Err(") && body.contains("DrawCmd::Clear"),
        "{}:{}：Clear 分支必须返回 Err 而不是静默忽略：\n{body}",
        path.display(),
        branch + 1
    );
}

/// 第八份报告 P3-3：四个 DComp 探针都调 `CoInitializeEx`，却从不配对
/// `CoUninitialize`。要求各文件用 RAII guard 释放：只有初始化成功（含 `S_FALSE`）
/// 才在 Drop 里配对卸载，且 guard 必须绑定到变量（`let _ = ...` 会立即丢弃）。
#[test]
fn dcomp_probes_pair_com_initialization_with_raii_guard() {
    const PROBES: [&str; 4] = [
        "main/examples/dcomp_gpu_probe.rs",
        "main/examples/dcomp_sprite_probe.rs",
        "main/examples/windui_dcomp_live_probe.rs",
        "main/examples/windui_dcomp_pair_probe.rs",
    ];
    for probe in PROBES {
        let path = repo_root().join(probe);
        let text = read(&path);
        for needle in ["CoInitializeEx", "CoUninitialize", "ComGuard"] {
            assert!(
                text.contains(needle),
                "{} 缺少 `{needle}`：COM 初始化必须由 guard 配对释放",
                path.display()
            );
        }
        assert!(
            text.contains("let _com = ComGuard::init()"),
            "{}：guard 必须绑定到变量并持有到函数结束（写成 `let _ = ...` 会立即 Drop）",
            path.display()
        );
        let drop_impl = text
            .split("impl Drop for ComGuard")
            .nth(1)
            .unwrap_or_else(|| panic!("{} 缺少 `impl Drop for ComGuard`", path.display()));
        let body = drop_impl.split("\n}\n").next().unwrap_or(drop_impl);
        assert!(
            body.contains("if self.0"),
            "{}：只有 CoInitializeEx 成功才允许 CoUninitialize（RPC_E_CHANGED_MODE 的引用计数不是我们加的）：\n{body}",
            path.display()
        );
        assert!(
            body.contains("CoUninitialize"),
            "{}：ComGuard 的 Drop 没有释放 COM",
            path.display()
        );
    }
}
