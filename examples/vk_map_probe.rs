//! 虚拟键盘布局的离屏视觉验收探针（开发期工具，不进发布产物）。
//!
//! 走真实链路：`Config.virtual_keyboard` → `VirtualKeyboardModule::draw` 产出
//! **生产同一个 DrawList** → 生产翻译层 `translate_offset` → `DibTarget` →
//! 预乘合成 → PNG。绕开窗口与输入，只读资产，不改系统状态。
//!
//! 用途：把 assets/VirtualKeyboards 里指定布局 + 风格渲染成 PNG，肉眼验收
//! "键帽是否变形 / 图例是否被遮挡"。
//!
//! 跑法（cwd 必须是 `main/`，资产按相对路径解析）：
//!   cargo run --release --example vk_map_probe
//! 输出：temp/vk_map_probe/<layout>__<style>.png

use std::path::PathBuf;

use curseen_ui::core::config::{Config, VirtualKeyboardSettings};
use curseen_ui::core::draw::DrawList;
use curseen_ui::modules::virtual_keyboard::VirtualKeyboardModule;
use curseen_ui::platform::display::ScreenRect;

use curseen_ui::runtime::render::translate_offset;
use windui::render::{DibTarget, RenderTarget};
use windui::text::DWriteEngine;

const W: u32 = 1600;
const H: u32 = 1000;
const BG: u8 = 255; // 白底：深色键帽 + 近白描边在白底上描边会淡，但键帽/文字对比清晰

fn main() {
    let out_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("temp")
        .join("vk_map_probe");
    std::fs::create_dir_all(&out_dir).expect("建输出目录");

    // 地图图探针：键盘布局 + 地图-ddnet 风格（每键从整图上切一块）。
    // mouse_2/3 必带：这两套机身/键帽是**凹形**（滚轮槽、L 形缺口），一行有 4 个交点，
    // 遮罩的奇偶判定只在凹形上才暴露（2026-11-26 用户实测「凹陷处也有图片内容」）。
    let pairs = [
        ("ansi_104", "map-ddnet"),
        ("mouse_1", "map-ddnet"),
        ("mouse_2", "map-ddnet"),
        ("mouse_3", "map-ddnet"),
    ];

    for (layout, style) in pairs {
        let mut cfg = Config::default();
        let s = VirtualKeyboardSettings {
            enabled: true,
            layout: layout.to_string(),
            style: style.to_string(),
            key_size: 96, // 放大便于观察形状与图例
            scale: 1.0,
            opacity: 1.0,
            placement: "top_left".into(), // 从左上排布，避免贴底被屏幕裁切
            top_offset: 2.0,
            left_offset: 2.0,
            bottom_offset: 0.0,
            right_offset: 0.0,
            ..Default::default()
        };
        cfg.virtual_keyboard = s;

        let screen = ScreenRect {
            x: 0,
            y: 0,
            w: W as i32,
            h: H as i32,
        };
        let mut module = VirtualKeyboardModule::new(&cfg);
        module.set_screen(screen);

        let mut list = DrawList::new();
        curseen_ui::modules::Module::draw(&module, &mut list, &cfg);

        let mut ann = vec![0_u8; (W * H * 4) as usize];
        let mut engine = DWriteEngine::new();
        {
            let mut target = DibTarget::new(&mut ann, W, H);
            let mut canvas = target.make_canvas(&mut engine, 1.0);
            translate_offset(&list, &mut *canvas, 1.0, 0.0, 0.0);
        }

        let mut frame = opaque(W, H, (BG, BG, BG));
        composite_premultiplied(&mut frame, &ann);

        // 只保留有内容的包围盒并留边，裁掉大片空白便于查看。
        let (x0, y0, x1, y1) = content_bbox(&frame, W, H);
        let pad = 12u32;
        let cx0 = x0.saturating_sub(pad);
        let cy0 = y0.saturating_sub(pad);
        let cx1 = (x1 + pad).min(W - 1);
        let cy1 = (y1 + pad).min(H - 1);
        let cw = cx1 - cx0 + 1;
        let ch = cy1 - cy0 + 1;
        let mut cropped = vec![0_u8; (cw * ch * 4) as usize];
        for y in 0..ch {
            for x in 0..cw {
                let si = (((y + cy0) * W + (x + cx0)) * 4) as usize;
                let di = ((y * cw + x) * 4) as usize;
                cropped[di..di + 4].copy_from_slice(&frame[si..si + 4]);
            }
        }

        let path = out_dir.join(format!("{layout}__{style}.png"));
        write_png(&path, cw, ch, &cropped).expect("写 PNG");
        println!(
            "已写出 {} ({}x{}, 内容框 {},{},{},{})",
            path.display(),
            cw,
            ch,
            x0,
            y0,
            x1,
            y1
        );
    }
}

fn opaque(w: u32, h: u32, rgb: (u8, u8, u8)) -> Vec<u8> {
    let mut v = vec![0_u8; (w * h * 4) as usize];
    for px in v.chunks_exact_mut(4) {
        px[0] = rgb.0;
        px[1] = rgb.1;
        px[2] = rgb.2;
        px[3] = 255;
    }
    v
}

/// 离屏缓冲是**预乘 RGBA**（tiny-skia 的 Pixmap 布局，与 Windows DIB 的 BGRA 不同）：
/// 与白底合成后按 (r, g, b, 255) 写回标准 PNG 的 RGBA。
///
/// ★ 2026-11-26 修正：原先按 BGRA 解读（把 `s[2]` 当 R），PNG 里**红蓝通道被对调**——
///   地图切图明明对位，截图看上去却像"切错位置"（橙块变蓝、蓝块变橙），白查半天。
fn composite_premultiplied(dst: &mut [u8], src: &[u8]) {
    for (d, s) in dst.chunks_exact_mut(4).zip(src.chunks_exact(4)) {
        let a = s[3] as f32 / 255.0;
        if a <= 0.0 {
            continue;
        }
        // src 为预乘 RGBA：s[0]=R*a, s[1]=G*a, s[2]=B*a
        let sr = (s[0] as f32 / a).clamp(0.0, 255.0);
        let sg = (s[1] as f32 / a).clamp(0.0, 255.0);
        let sb = (s[2] as f32 / a).clamp(0.0, 255.0);
        let dr = d[0] as f32;
        let dg = d[1] as f32;
        let db = d[2] as f32;
        d[0] = (sr * a + dr * (1.0 - a)).clamp(0.0, 255.0) as u8;
        d[1] = (sg * a + dg * (1.0 - a)).clamp(0.0, 255.0) as u8;
        d[2] = (sb * a + db * (1.0 - a)).clamp(0.0, 255.0) as u8;
    }
}

fn content_bbox(frame: &[u8], w: u32, h: u32) -> (u32, u32, u32, u32) {
    let bg = BG;
    let mut x0 = w;
    let mut y0 = h;
    let mut x1 = 0;
    let mut y1 = 0;
    for y in 0..h {
        for x in 0..w {
            let i = ((y * w + x) * 4) as usize;
            if frame[i] != bg || frame[i + 1] != bg || frame[i + 2] != bg {
                x0 = x0.min(x);
                y0 = y0.min(y);
                x1 = x1.max(x);
                y1 = y1.max(y);
            }
        }
    }
    if x0 > x1 {
        (0, 0, w - 1, h - 1)
    } else {
        (x0, y0, x1, y1)
    }
}

fn write_png(path: &std::path::Path, w: u32, h: u32, rgba: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut rows = Vec::with_capacity((h as usize) * (1 + (w as usize) * 4));
    for y in 0..h {
        rows.push(0u8);
        let off = (y * w * 4) as usize;
        for x in 0..w {
            let p = off + (x * 4) as usize;
            rows.push(rgba[p]);
            rows.push(rgba[p + 1]);
            rows.push(rgba[p + 2]);
            rows.push(rgba[p + 3]);
        }
    }
    let crc = |data: &[u8]| -> u32 {
        let mut c = 0xFFFF_FFFFu32;
        for &b in data {
            c ^= b as u32;
            for _ in 0..8 {
                c = if c & 1 != 0 {
                    (c >> 1) ^ 0xEDB8_8320
                } else {
                    c >> 1
                };
            }
        }
        !c
    };
    let chunk = |tag: &[u8; 4], data: &[u8], out: &mut Vec<u8>| {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        out.extend_from_slice(tag);
        out.extend_from_slice(data);
        let mut crc_data = Vec::with_capacity(4 + data.len());
        crc_data.extend_from_slice(tag);
        crc_data.extend_from_slice(data);
        out.extend_from_slice(&crc(&crc_data).to_be_bytes());
    };
    let mut png = Vec::new();
    png.extend_from_slice(&[137, 80, 78, 71, 13, 10, 26, 10]);
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&w.to_be_bytes());
    ihdr.extend_from_slice(&h.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    chunk(b"IHDR", &ihdr, &mut png);
    chunk(b"IDAT", &zlib_compress(&rows), &mut png);
    chunk(b"IEND", &[], &mut png);
    let mut f = std::fs::File::create(path)?;
    f.write_all(&png)
}

fn zlib_compress(data: &[u8]) -> Vec<u8> {
    // 用 stored deflate 块（无压缩），实现简单且正确。
    let mut out = Vec::new();
    out.push(0x78);
    out.push(0x01);
    let mut off = 0usize;
    loop {
        let n = (data.len() - off).min(65535);
        let final_ = if off + n == data.len() { 1u8 } else { 0u8 };
        out.push(final_);
        let len = n as u16;
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(&(!len).to_le_bytes());
        out.extend_from_slice(&data[off..off + n]);
        off += n;
        if off == data.len() {
            break;
        }
    }
    let mut adler = 1u32;
    const P: u32 = 65521;
    for &b in data {
        adler = (adler + b as u32) % P;
    }
    // 上面 adler 需按 s1/s2 两条累加，重算：
    let mut s1 = 1u32;
    let mut s2 = 0u32;
    for &b in data {
        s1 = (s1 + b as u32) % P;
        s2 = (s2 + s1) % P;
    }
    let _ = adler;
    out.extend_from_slice(&((s2 << 16) | s1).to_be_bytes());
    out
}
