//! 皮肤九宫格切边（image_slice）离屏探针（开发期工具，不进发布产物）。
//!
//! 用途：把「皮肤图 + 切边百分比」在**生产同一条链路**上渲染成 PNG，肉眼/数像素验收
//! 「切边处对不齐 / 中间被拉成一条 / 边界错位」这类只能看图才发现的问题。
//!
//! 跑法（cwd 必须是 `main/`）：
//!   cargo run --release --example vk_skin_slice_probe
//! 输出：`temp/vk_skin_slice_probe/<case>.png`（每档一张，裁到该键周围）+ stdout 键位矩形。

use std::collections::BTreeMap;
use std::path::PathBuf;

use curseen_ui::core::config::{Config, ParamValue, VirtualKeyboardSettings};
use curseen_ui::core::draw::DrawList;
use curseen_ui::modules::virtual_keyboard::VirtualKeyboardModule;
use curseen_ui::platform::display::ScreenRect;

use curseen_ui::runtime::render::translate_offset;
use windui::render::{DibTarget, RenderTarget};
use windui::text::DWriteEngine;

const W: u32 = 4200;
const H: u32 = 2400;
const BG: u8 = 255;

/// 一档：(名字, 皮肤图, 切边 [左,上,右,下] 或 None=整图拉伸, 1u 边长)
///
/// ★ 1u 边长必须能取**奇数**：50% 切边 + 奇数宽 = 两半各 69.5px，正是用户报的
///   「奇数/偶数不好分」那一类。只测偶数尺寸永远复现不出来。
type Case = (&'static str, &'static str, Option<[f32; 4]>, f32);

fn main() {
    let out_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("temp")
        .join("vk_skin_slice_probe");
    std::fs::create_dir_all(&out_dir).expect("建输出目录");

    let cases: [Case; 5] = [
        ("u139_50", "kitty_twintri.svg", Some([50.0; 4]), 139.0),
        ("u139_30", "kitty_twintri.svg", Some([30.0; 4]), 139.0),
        ("u139_0", "kitty_twintri.svg", None, 139.0),
        ("u160_50", "kitty_twintri.svg", Some([50.0; 4]), 160.0),
        (
            "u139_50lr",
            "kitty_twintri.svg",
            Some([50.0, 0.0, 50.0, 0.0]),
            139.0,
        ),
    ];

    for (name, image, slice, unit) in cases {
        let mut overrides: BTreeMap<String, ParamValue> = BTreeMap::new();
        overrides.insert(
            "roles.key.idle.image".into(),
            ParamValue::Str(image.to_string()),
        );
        overrides.insert("tokens.unit".into(), ParamValue::Float(unit));
        if let Some(s) = slice {
            overrides.insert("roles.key.idle.slice_left".into(), ParamValue::Float(s[0]));
            overrides.insert("roles.key.idle.slice_top".into(), ParamValue::Float(s[1]));
            overrides.insert("roles.key.idle.slice_right".into(), ParamValue::Float(s[2]));
            overrides.insert(
                "roles.key.idle.slice_bottom".into(),
                ParamValue::Float(s[3]),
            );
        }
        let mut style_overrides = BTreeMap::new();
        style_overrides.insert("skin-ddnet".to_string(), overrides);

        let s = VirtualKeyboardSettings {
            enabled: true,
            layout: "ansi_104".to_string(),
            style: "skin-ddnet".to_string(),
            key_size: 160,
            scale: 1.0,
            opacity: 1.0,
            placement: "top_left".into(),
            top_offset: 2.0,
            left_offset: 2.0,
            bottom_offset: 0.0,
            right_offset: 0.0,
            style_overrides,
            ..Default::default()
        };
        let mut cfg = Config::default();
        cfg.virtual_keyboard = s.clone();

        let screen = ScreenRect {
            x: 0,
            y: 0,
            w: W as i32,
            h: H as i32,
        };
        let mut module = VirtualKeyboardModule::new(&cfg);
        module.set_screen(screen);
        let boxes = module.layout_boxes(&s);

        let mut list = DrawList::new();
        curseen_ui::modules::Module::draw(&module, &mut list, &cfg);

        let mut ann = vec![0_u8; (W * H * 4) as usize];
        let mut engine = DWriteEngine::new();
        {
            let mut target = DibTarget::new(&mut ann, W, H);
            let mut canvas = target.make_canvas(&mut engine, 1.0);
            translate_offset(&list, &mut *canvas, 1.0, 0.0, 0.0);
        }
        let mut frame = opaque(W, H, BG);
        composite_premultiplied(&mut frame, &ann);

        // 只裁 NumEnter（1u×2u，与用户截图上那颗竖长键同形）。
        let target = boxes
            .iter()
            .find(|k| k.rect.h > k.rect.w * 1.5)
            .or_else(|| {
                boxes.iter().find(|k| {
                    k.label.contains("Num") || format!("{:?}", k.key.code).contains("Num")
                })
            });
        let Some(k) = target else {
            println!("[{name}] 找不到竖长键，跳过");
            continue;
        };
        let r = k.rect;
        println!(
            "[{name}] 键 {} 矩形 x{:.1} y{:.1} w{:.1} h{:.1}",
            k.label, r.x, r.y, r.w, r.h
        );
        let pad = 8i32;
        let x0 = (r.x as i32 - pad).max(0) as u32;
        let y0 = (r.y as i32 - pad).max(0) as u32;
        let x1 = ((r.x + r.w) as i32 + pad).min(W as i32 - 1) as u32;
        let y1 = ((r.y + r.h) as i32 + pad).min(H as i32 - 1) as u32;
        let cw = x1 - x0 + 1;
        let ch = y1 - y0 + 1;
        let mut cropped = vec![0u8; (cw * ch * 4) as usize];
        for y in 0..ch {
            for x in 0..cw {
                let si = (((y + y0) * W + (x + x0)) * 4) as usize;
                let di = ((y * cw + x) * 4) as usize;
                cropped[di..di + 4].copy_from_slice(&frame[si..si + 4]);
            }
        }
        let path = out_dir.join(format!("{name}.png"));
        write_png(&path, cw, ch, &cropped).expect("写 PNG");
        println!("    已写出 {} ({}x{})", path.display(), cw, ch);
        // 整块键盘也留一张：宽键（Caps/Shift/Space）与竖长键必须同时在画面里，
        // 只看单颗键做几何决策=过度修正（2026-11-28 踩过）。
        let (bx0, by0, bx1, by1) = content_bbox(&frame);
        let bw = bx1 - bx0 + 1;
        let bh = by1 - by0 + 1;
        let mut whole = vec![0u8; (bw * bh * 4) as usize];
        for y in 0..bh {
            let si = (((y + by0) * W + bx0) * 4) as usize;
            let di = (y * bw * 4) as usize;
            whole[di..di + (bw * 4) as usize].copy_from_slice(&frame[si..si + (bw * 4) as usize]);
        }
        let wpath = out_dir.join(format!("{name}_board.png"));
        write_png(&wpath, bw, bh, &whole).expect("写 PNG");
        println!("    整板 {} ({}x{})", wpath.display(), bw, bh);
    }
}

fn opaque(w: u32, h: u32, v: u8) -> Vec<u8> {
    let mut out = vec![0u8; (w * h * 4) as usize];
    for px in out.chunks_exact_mut(4) {
        px[0] = v;
        px[1] = v;
        px[2] = v;
        px[3] = 255;
    }
    out
}

fn composite_premultiplied(dst: &mut [u8], src: &[u8]) {
    for (d, s) in dst.chunks_exact_mut(4).zip(src.chunks_exact(4)) {
        let a = s[3] as f32 / 255.0;
        if a <= 0.0 {
            continue;
        }
        let sr = (s[0] as f32 / a).clamp(0.0, 255.0);
        let sg = (s[1] as f32 / a).clamp(0.0, 255.0);
        let sb = (s[2] as f32 / a).clamp(0.0, 255.0);
        d[0] = (sr * a + d[0] as f32 * (1.0 - a)).clamp(0.0, 255.0) as u8;
        d[1] = (sg * a + d[1] as f32 * (1.0 - a)).clamp(0.0, 255.0) as u8;
        d[2] = (sb * a + d[2] as f32 * (1.0 - a)).clamp(0.0, 255.0) as u8;
    }
}

fn write_png(path: &std::path::Path, w: u32, h: u32, rgba: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut raw = Vec::with_capacity((h as usize) * (1 + (w as usize) * 4));
    for y in 0..h {
        raw.push(0u8);
        let off = (y * w * 4) as usize;
        raw.extend_from_slice(&rgba[off..off + (w as usize) * 4]);
    }
    fn chunk(out: &mut Vec<u8>, ty: &[u8; 4], data: &[u8]) {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        out.extend_from_slice(ty);
        out.extend_from_slice(data);
        let mut crc = !0u32;
        for &b in ty.iter().chain(data.iter()) {
            crc ^= b as u32;
            for _ in 0..8 {
                crc = if crc & 1 != 0 {
                    (crc >> 1) ^ 0xEDB8_8320
                } else {
                    crc >> 1
                };
            }
        }
        out.extend_from_slice(&(!crc).to_be_bytes());
    }
    let mut png = Vec::new();
    png.extend_from_slice(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&w.to_be_bytes());
    ihdr.extend_from_slice(&h.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    chunk(&mut png, b"IHDR", &ihdr);
    // zlib stored blocks
    let mut idat = vec![0x78, 0x01];
    let mut rest = raw.as_slice();
    loop {
        let n = rest.len().min(65535);
        let last = n == rest.len();
        idat.push(if last { 1 } else { 0 });
        idat.extend_from_slice(&(n as u16).to_le_bytes());
        idat.extend_from_slice(&(n as u16 ^ 0xFFFF).to_le_bytes());
        idat.extend_from_slice(&rest[..n]);
        rest = &rest[n..];
        if last {
            break;
        }
    }
    let (mut a, mut b) = (1u32, 0u32);
    for &x in raw.iter() {
        a = (a + x as u32) % 65521;
        b = (b + a) % 65521;
    }
    idat.extend_from_slice(&((b << 16) | a).to_be_bytes());
    chunk(&mut png, b"IDAT", &idat);
    chunk(&mut png, b"IEND", b"");
    std::fs::File::create(path)?.write_all(&png)
}

/// 非背景内容的包围盒（整板裁边用）。
fn content_bbox(frame: &[u8]) -> (u32, u32, u32, u32) {
    let (mut x0, mut y0, mut x1, mut y1) = (W, H, 0u32, 0u32);
    for y in 0..H {
        for x in 0..W {
            let i = ((y * W + x) * 4) as usize;
            if frame[i] != BG || frame[i + 1] != BG || frame[i + 2] != BG {
                x0 = x0.min(x);
                y0 = y0.min(y);
                x1 = x1.max(x);
                y1 = y1.max(y);
            }
        }
    }
    if x0 > x1 {
        (0, 0, W - 1, H - 1)
    } else {
        (x0, y0, x1, y1)
    }
}
