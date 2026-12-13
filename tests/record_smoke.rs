//! # 真录制冒烟测试（2026-10-06，修"不确定性录制失败"的回归判据）
//!
//! 旧版（0930）的两个真实失败症状——**保存/停止时软件卡死** 与 **产物打不开/损坏**——
//! 根因链是同一条：编码器反压/收尾等待楔住录制线程 → `finish()` 无限 join 把 UI 拖死
//! → 用户强杀 → `moov` 没写 → 产物打不开。修复 = 关节流 + 空音频流补静音 + 限时 join。
//!
//! 本测试用**真 DXGI + 真 MF + 真 SinkWriter**（不用 mock——三个修复全是平台行为，
//! mock 验不出）钉住两条底线：
//!
//! 1. 正常录完 ⇒ 产物有 `moov`（可播的必要条件）且有体量；
//! 2. **中途注入故障** ⇒ `finish()` 如实报错，且产物**仍然被 `SinkFinisher` 收尾出
//!    `moov`**——"录到的那部分不白录"。
//!
//! 跑法：`cargo test --release -- --test-threads=1`（DXGI 桌面复制全进程只容一份，
//! 这两个用例**必须串行**；仓库门禁本来就是单线程跑）。
//!
//! ★ 并行安全（2026-11-28）：裸 `cargo test --release`（默认并行）下这两个用例
//!   **互为毒药**——故障注入走进程级 env `CURSEEN_REC_FAULT_AFTER`，fault 用例
//!   set 到 remove 之间，normal 用例并发 start 就继承注入（"正常录制不应报错：
//!   Some(测试注入的中断)"）。修法 = 模块内互斥锁强制串行 + 每个用例起录制前
//!   **先清一次 env**（防前一个用例 panic 漏清）。至此并行也安全，但 DXGI 的
//!   "全进程只容一份"没变，串行仍是这里的最快跑法。
use curseen_ui::platform::recorder::{Hardware, RecKind, RecOptions, RecordArea, Recorder};
use std::sync::Mutex;
use std::time::Duration;

/// DXGI 桌面复制 + MF SinkWriter 全进程只容一份，两个用例强制串行。
static REC_GATE: Mutex<()> = Mutex::new(());

struct FaultEnvGuard;

impl Drop for FaultEnvGuard {
    fn drop(&mut self) {
        std::env::remove_var("CURSEEN_REC_FAULT_AFTER");
    }
}

/// 清掉 NVIDIA 驱动按进程 cwd 落下的空壳目录（2026-12-13）。
///
/// 真 DXGI / D3D11 录制初始化时，NVIDIA 驱动会在**当前工作目录**建
/// `NVIDIA Corporation/umdlogs/`（本测试进程 cwd = crate 根 `main/`，cargo 固定，改不了）。
/// 它纯空壳、无一字节日志、git 已忽略，但能让 hygiene 第 9 查误报、也会弄脏要上传的源码树。
/// 驱动侧无从配置落点，于是在每个用例作用域退出时（正常或 panic 都 drop）删掉它——
/// 本测试二进制是独立进程（cargo 每个 `--test` 单独 exe），guard 只作用于自己，不碰别的测试。
struct UmdLogGuard;

impl Drop for UmdLogGuard {
    fn drop(&mut self) {
        let dir = std::path::Path::new("NVIDIA Corporation");
        // 只删空壳：确认整棵目录树下没有任何文件才动手，绝不误删有内容的用户数据。
        fn has_file(dir: &std::path::Path) -> bool {
            std::fs::read_dir(dir)
                .map(|rd| {
                    rd.flatten().any(|e| {
                        if e.path().is_dir() {
                            has_file(&e.path())
                        } else {
                            true
                        }
                    })
                })
                .unwrap_or(false)
        }
        if dir.is_dir() && !has_file(dir) {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}

fn mp4_opts(path: std::path::PathBuf) -> RecOptions {
    RecOptions {
        kind: RecKind::Mp4,
        path,
        area: RecordArea::Primary,
        crop: None,
        fps: 30,
        bitrate_kbps: Some(4000),
        max_long_edge: 1280,
        hardware: Hardware::Auto,
        show_cursor: false,
        capture_mic: false,
        // 开 loopback：音频流**存在**。机器此刻有没有声音都能过——
        // 没声音 ⇒ 走静音填充（修复 B 的正路径）；有声音 ⇒ 真实样本。
        capture_speaker: true,
        mic_denoise: "off".into(),
        mic_device: String::new(),
        speaker_device: String::new(),
        gif_loop: true,
        // MP4 忽略 GIF 边框字段；给出厂无档（0 层）占位。
        gif_border_ring: 0,
        gif_border_inner: [0, 0, 0],
        gif_border_outer: [255, 255, 255],
    }
}

/// 产物底线：`moov` 盒存在（Finalize 完成过）且有体量。
fn assert_finalized(path: &std::path::Path) {
    let data = std::fs::read(path).expect("产物读不出来");
    assert!(
        data.len() > 100_000,
        "产物只有 {} 字节，等于没录上",
        data.len()
    );
    assert!(
        data.windows(4).any(|w| w == b"moov"),
        "产物没有 moov 盒 = 没有收尾 = 打不开（这正是要防的失败）"
    );
}

#[test]
fn record_normal_finishes_playable() {
    let _g = REC_GATE.lock().unwrap_or_else(|e| e.into_inner());
    let _umd = UmdLogGuard;
    // 防御性清注入：前一个用例若 panic 漏清 env，这里不能继承它的故障。
    std::env::remove_var("CURSEEN_REC_FAULT_AFTER");
    let dir = std::env::temp_dir().join("curseen_record_smoke");
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join(format!("smoke_normal_{}.mp4", std::process::id()));
    let _ = std::fs::remove_file(&path);

    let rec = Recorder::start(mp4_opts(path.clone())).expect("起录制失败");
    std::thread::sleep(Duration::from_secs(8));
    let outcome = rec.finish();
    assert!(
        outcome.error.is_none(),
        "正常录制不应报错：{:?}",
        outcome.error
    );
    assert!(outcome.bytes.unwrap_or(0) > 100_000);
    assert_finalized(&path);
}

#[test]
fn record_fault_midway_still_finalizes() {
    let _g = REC_GATE.lock().unwrap_or_else(|e| e.into_inner());
    let _umd = UmdLogGuard;
    let dir = std::env::temp_dir().join("curseen_record_smoke");
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join(format!("smoke_fault_{}.mp4", std::process::id()));
    let _ = std::fs::remove_file(&path);

    // 约 3 秒（第 90 帧）时在录制线程内注入 Err —— 模拟"录到一半硬件抽风"。
    // 修复 C 之后 `finish()` 的限时 join 也在本用例的覆盖面里（正常路径秒退）。
    // ★ 环境变量在录制线程启动**前**设置才生效，这里是先设后 start，顺序对。
    std::env::set_var("CURSEEN_REC_FAULT_AFTER", "90");
    let fault_env = FaultEnvGuard;
    let rec = Recorder::start(mp4_opts(path.clone())).expect("起录制失败");
    std::thread::sleep(Duration::from_secs(8));
    let outcome = rec.finish();
    drop(fault_env);

    assert!(outcome.error.is_some(), "注入了故障，finish 必须如实报错");
    assert_finalized(&path);
}
