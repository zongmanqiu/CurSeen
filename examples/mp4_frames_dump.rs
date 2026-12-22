//! MP4 帧导出探针（开发期工具，不进发布产物）：把一段视频按固定帧率逐帧解成 PNG。
//!
//! 为什么要它：判断"顺不顺滑"必须看**相邻帧之间**动了多少，而肉眼看视频只会记住
//! 整体印象。走生产同一套解码（`platform::mp4_trim::frame_rgba_at`，Media Foundation
//! Source Reader 出 RGB32），量出来的帧序列与产品预览看到的是同一批像素。
//!
//! 跑法（cwd 必须是 `main/`）：
//!   cargo run --release --example mp4_frames_dump -- <mp4 路径> <输出目录> [fps=30]
//! 输出：`<输出目录>/f0000.png …` + 首行摘要打到 stdout。

use std::io::Write;
use std::path::PathBuf;

use curseen_ui::platform::mp4_trim::{frame_rgba_at, mp4_duration};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() < 2 {
        println!("用法：mp4_frames_dump <mp4 路径> <输出目录> [fps]");
        return;
    }
    let src = PathBuf::from(&args[0]);
    let out = PathBuf::from(&args[1]);
    let fps: f64 = args
        .get(2)
        .and_then(|s| s.parse::<f64>().ok())
        .unwrap_or(30.0)
        .clamp(1.0, 120.0);
    if let Err(e) = std::fs::create_dir_all(&out) {
        println!("建输出目录失败：{e}");
        return;
    }
    let Some(dur) = mp4_duration(&src) else {
        println!("读不到时长（解码链路失败或文件不可读）：{}", src.display());
        return;
    };
    let n = (dur * fps) as usize;
    println!("时长 {dur:.3}s，按 {fps} fps 导出 {n} 帧 → {}", out.display());

    let mut wrote = 0usize;
    let mut first_size = (0u32, 0u32);
    for i in 0..n {
        let t = i as f64 / fps;
        match frame_rgba_at(&src, t) {
            Ok((w, h, rgba)) => {
                if i == 0 {
                    first_size = (w, h);
                }
                let path = out.join(format!("f{i:04}.png"));
                let file = match std::fs::File::create(&path) {
                    Ok(f) => f,
                    Err(e) => {
                        println!("写 {path:?} 失败：{e}");
                        break;
                    }
                };
                let mut enc = png::Encoder::new(std::io::BufWriter::new(file), w, h);
                enc.set_color(png::ColorType::Rgba);
                enc.set_depth(png::BitDepth::Eight);
                if let Err(e) = enc.write_header().and_then(|mut wtr| wtr.write_image_data(&rgba)) {
                    println!("编码 {path:?} 失败：{e}");
                    break;
                }
                wrote += 1;
            }
            Err(e) => {
                let mut msg = format!("第 {i} 帧（t={t:.3}s）解码失败：{e}\n");
                if wrote > 0 {
                    msg.push_str("已导出的帧可用，按已写帧数继续分析。\n");
                }
                let _ = std::io::stderr().write_all(msg.as_bytes());
                break;
            }
        }
    }
    println!(
        "实际写出 {wrote} 帧，尺寸 {}x{}",
        first_size.0, first_size.1
    );
}
