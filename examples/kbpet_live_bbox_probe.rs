//! 桌宠直播包围盒实测探针（开发期工具，不进发布产物）。
//!
//! 目的：把「桌宠 + 按键气泡」实际绘制出的**墨迹包围盒**量出来，回答一个问题：
//! 直播小窗/浏览器源的框，相对 `dest`（皮肤场景矩形）到底需要多少余量？
//!
//! 背景：`content_bounds()` 为了桌面覆盖层缩窗，四周硬留 96px + 顶部再留气泡列
//! （默认字号约 185px）。直播直接复用它，画面上人物头顶就多出一大片空白
//! （2026-12-13 用户反馈）。要收紧就必须知道真实溢出量，而不是继续用粗估。
//!
//! 做法：用真实配置驱动 `KeyboardPetModule`，在 1920×1080 的离屏画布上
//! 跑数千帧（覆盖打字满气泡、站立、走动、跑跳、钩锁、睡眠），逐帧记录墨迹包围盒
//! 的并集。为了能反解出 `dest`，探针强制 `placement=top_left`、`margin=300`、
//! `offset=0`——这个位置离屏幕四边都够远，`content_bounds()` 不会被裁，
//! 于是 `dest` 可由它唯一反解。
//!
//! 跑法（cwd 必须是 `main/`）：
//!   cargo run --release --example kbpet_live_bbox_probe

use std::path::PathBuf;

use curseen_ui::core::config::{Config, KeyboardPetSettings};
use curseen_ui::core::draw::DrawList;
use curseen_ui::core::events::{InputEvent, KeyCode, Modifiers};
use curseen_ui::core::tick::Tick;
use curseen_ui::modules::keyboard_pet::KeyboardPetModule;
use curseen_ui::modules::Module;
use curseen_ui::platform::display::ScreenRect;
use curseen_ui::runtime::render::translate_offset;
use windui::render::{DibTarget, RenderTarget};
use windui::text::DWriteEngine;

const SW: u32 = 1920;
const SH: u32 = 1080;
const BG: (u8, u8, u8) = (58, 62, 70);
/// `content_bounds()` 里写死的四周余量（`CONTENT_MARGIN_PX`）。
const CONTENT_MARGIN_PX: i32 = 96;
/// 与 `KeyboardPetModule::BUBBLE_MAX` 同口径（气泡最多同时存活几颗）。
const BUBBLE_MAX: usize = 5;
/// 探针把桌宠钉在这个位置，保证 `content_bounds()` 四边都不被虚拟桌面裁掉。
const PROBE_MARGIN: i32 = 300;

struct InkBox {
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
    empty: bool,
}

impl InkBox {
    fn new() -> Self {
        Self {
            x0: i32::MAX,
            y0: i32::MAX,
            x1: i32::MIN,
            y1: i32::MIN,
            empty: true,
        }
    }
    fn add(&mut self, o: &InkBox) {
        if o.empty {
            return;
        }
        self.x0 = self.x0.min(o.x0);
        self.y0 = self.y0.min(o.y0);
        self.x1 = self.x1.max(o.x1);
        self.y1 = self.y1.max(o.y1);
        self.empty = false;
    }
    fn w(&self) -> i32 {
        self.x1 - self.x0 + 1
    }
    fn h(&self) -> i32 {
        self.y1 - self.y0 + 1
    }
}

fn main() {
    // 真实配置：优先读 exe 同级（发行）目录的 config.json，读不到就出厂默认。
    let mut pet = load_pet_settings();
    pet.enabled = true;
    // 钉死位置，便于反解 dest（见文件头说明）。
    pet.placement = "top_left".to_string();
    pet.margin = PROBE_MARGIN;
    pet.offset_x_pct = 0.0;
    pet.offset_y_pct = 0.0;

    let mut cfg = Config {
        keyboard_pet: pet,
        ..Default::default()
    };
    // ★ 2026-12-16 键盘合并：桌宠是「键盘 + Tee 桌宠」类型，键盘总开关不开整层不画。
    cfg.virtual_keyboard.enabled = true;
    let pcfg = cfg.keyboard_pet.clone();

    let mut module = KeyboardPetModule::new(&cfg);
    module.set_screen(ScreenRect::new(0, 0, SW as i32, SH as i32));

    // 皮肤是**惰性加载**的（首次 draw 才读资源），所以先空跑一帧把资源点着，
    // 否则 `content_bounds()` 恒为 None。
    {
        module.tick(&tick(0.0), &cfg, &None);
        let mut warm = DrawList::new();
        module.draw(&mut warm, &cfg);
    }

    // ── 反解 dest ────────────────────────────────────────────────────
    let Some(cb) = module.content_bounds(&cfg) else {
        println!("✗ content_bounds 返回 None：皮肤没加载，探针无法继续。");
        return;
    };
    let bstack = bubble_stack_height(&pcfg).round() as i32;
    let m = CONTENT_MARGIN_PX;
    let dest = (
        cb.x + m,
        cb.y + bstack + m,
        cb.w - 2 * m,
        cb.h - bstack - 2 * m,
    );
    println!("配置：width_pct={} placement={} margin={}", pcfg.width_pct, pcfg.placement, pcfg.margin);
    println!(
        "content_bounds = ({}, {}, {} × {})",
        cb.x, cb.y, cb.w, cb.h
    );
    println!(
        "反解 dest      = ({}, {}, {} × {})   [气泡列 {bstack}px + 余量 {m}px 反推]",
        dest.0, dest.1, dest.2, dest.3
    );

    // 只有 dest 四周一定范围内可能有墨迹，扫这块就够（快很多）。
    let pad = 420;
    let win = (
        (dest.0 - pad).max(0),
        (dest.1 - pad).max(0),
        (dest.0 + dest.2 + pad).min(SW as i32),
        (dest.1 + dest.3 + pad).min(SH as i32),
    );

    let mut buf = vec![0u8; (SW as usize) * (SH as usize) * 4];
    let mut engine = DWriteEngine::new();
    let mut union = InkBox::new();
    let mut typing = InkBox::new();

    let mut t_ms = 0.0f64;
    // ── ① 打字满气泡（同时存活 5 颗，最坏情况） ──────────────────────
    let keys = [
        KeyCode::Char('a'),
        KeyCode::Char('w'),
        KeyCode::Char('s'),
        KeyCode::Char('d'),
        KeyCode::Char('q'),
    ];
    for k in keys {
        t_ms += 30.0;
        module.tick(&tick(t_ms), &cfg, &Some(InputEvent::KeyDown {
            key: k,
            mods: Modifiers::default(),
            repeated: false,
            time_ms: 0,
        }));
    }
    for _ in 0..24 {
        t_ms += 33.0;
        module.tick(&tick(t_ms), &cfg, &None);
        let f = render(&mut module, &cfg, &mut buf, &mut engine, win);
        typing.add(&f);
        union.add(&f);
    }
    {
        let out_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("temp")
            .join("kbpet_live_bbox_probe");
        std::fs::create_dir_all(&out_dir).expect("建输出目录");
        save_win(&out_dir.join("typing-bubbles.png"), &buf, win);
    }

    // ── ② 长跑：松键后进入走动/跑/跳/钩锁/睡眠等行为 ─────────────────
    for k in keys {
        t_ms += 33.0;
        module.tick(&tick(t_ms), &cfg, &Some(InputEvent::KeyUp {
            key: k,
            mods: Modifiers::default(),
            time_ms: 0,
        }));
    }
    // 记录「谁在往左右/上顶」：出现新极限的那一帧存 PNG，便于肉眼确认是哪个部件。
    let out_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("temp")
        .join("kbpet_live_bbox_probe");
    std::fs::create_dir_all(&out_dir).expect("建输出目录");
    let (mut best_x, mut best_r, mut best_t) = (i32::MAX, i32::MIN, i32::MAX);
    let mut env0: Option<ScreenRect> = None;
    let mut env_drift = 0u32;
    for _ in 0..9000 {
        t_ms += 33.0;
        module.tick(&tick(t_ms), &cfg, &None);
        let f = render(&mut module, &cfg, &mut buf, &mut engine, win);
        // 信封稳定性：同一配置下不应该随帧变化（否则窗子/浏览器源会反复改尺寸）。
        let env = module.live_content_bounds(&cfg);
        match env0 {
            None => env0 = env,
            Some(a) if env != Some(a) => env_drift += 1,
            _ => {}
        }
        if !f.empty {
            if f.x0 < best_x {
                best_x = f.x0;
                save_win(&out_dir.join("extreme-left.png"), &buf, win);
            }
            if f.x1 > best_r {
                best_r = f.x1;
                save_win(&out_dir.join("extreme-right.png"), &buf, win);
            }
            if f.y0 < best_t {
                best_t = f.y0;
                save_win(&out_dir.join("extreme-top.png"), &buf, win);
            }
        }
        union.add(&f);
    }

    println!();
    println!("打字满气泡时墨迹  = ({}, {}, {} × {})", typing.x0, typing.y0, typing.w(), typing.h());
    println!("全部状态墨迹并集  = ({}, {}, {} × {})", union.x0, union.y0, union.w(), union.h());
    println!();
    println!("相对 dest 的溢出（正数 = 超出 dest 需要的余量，px）：");
    let up = dest.1 - union.y0;
    let down = (union.y1 + 1) - (dest.1 + dest.3);
    let left = dest.0 - union.x0;
    let right = (union.x1 + 1) - (dest.0 + dest.2);
    println!("  上 {up:>5}   下 {down:>5}   左 {left:>5}   右 {right:>5}");

    let tight_w = union.w();
    let tight_h = union.h();
    println!();
    println!("候选紧致盒 = 墨迹并集  → {tight_w} × {tight_h}");
    println!("当前直播盒 = content_bounds → {} × {}", cb.w, cb.h);

    // ── 新实现：直播专用紧致信封（`live_content_bounds`）──
    let live = module
        .live_content_bounds(&cfg)
        .expect("有皮肤时必须给出直播信封");
    println!();
    println!(
        "新直播信封 = live_content_bounds → ({}, {}) {} × {}",
        live.x, live.y, live.w, live.h
    );
    let slack_l = union.x0 - live.x;
    let slack_t = union.y0 - live.y;
    let slack_r = (live.x + live.w) - (union.x1 + 1);
    let slack_b = (live.y + live.h) - (union.y1 + 1);
    println!("信封相对墨迹的余量（负数 = 裁掉了内容）：左 {slack_l}  上 {slack_t}  右 {slack_r}  下 {slack_b}");
    let inside = slack_l >= 0 && slack_t >= 0 && slack_r >= 0 && slack_b >= 0;
    println!(
        "包含性判定：{}（墨迹 {} ⊆ 信封 {}）",
        if inside { "PASS" } else { "FAIL 有内容被裁" },
        format_args!("{}×{}", tight_w, tight_h),
        format_args!("{}×{}", live.w, live.h)
    );
    println!(
        "面积对比：旧 {} px² → 新 {} px²（{:.0}%，省下 {:.0}%）",
        cb.w as i64 * cb.h as i64,
        live.w as i64 * live.h as i64,
        100.0 * (live.w as f32 * live.h as f32) / (cb.w as f32 * cb.h as f32),
        100.0 * (1.0 - (live.w as f32 * live.h as f32) / (cb.w as f32 * cb.h as f32)),
    );
    println!("信封稳定性：9000 帧里尺寸变化 {env_drift} 次（应 0，否则直播窗会抖）");

    // 浏览器源同链路导出：2×（整数倍 → 最近邻，硬边）与 1.6×（非整数 → Lanczos）。
    {
        let out_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("temp")
            .join("kbpet_live_bbox_probe");
        dump_live_frame(&mut module, &cfg, live, 2.0, &mut engine, &out_dir.join("frame-2x.png"));
        dump_live_frame(&mut module, &cfg, live, 1.6, &mut engine, &out_dir.join("frame-16x.png"));
        println!("已导出：frame-2x.png / frame-16x.png（浏览器源同链路）");
    }
    println!(
        "面积比     = {:.0}%（旧盒多出 {} px 宽、{} px 高）",
        100.0 * (tight_w as f32 * tight_h as f32) / (cb.w as f32 * cb.h as f32),
        cb.w - tight_w,
        cb.h - tight_h
    );
    println!();
    println!("判读：上下左右的溢出量就是「不能再省的余量」；");
    println!("      旧盒在某一侧多出多少，就是画面里肉眼可见的空白。");
}


/// 按**浏览器源同一条链路**导出直播帧（与 `web_out::render_into` 逐字一致：
/// `engine.set_scale` + `make_canvas(scale)` + `translate_offset(1.0, -bx, -by)`）。
///
/// 用途：肉眼确认采样质量——2× 整数放大走最近邻应保硬边，1.6× 非整数倍仍走 Lanczos。
fn dump_live_frame(
    module: &mut KeyboardPetModule,
    cfg: &Config,
    live: ScreenRect,
    scale: f32,
    engine: &mut DWriteEngine,
    path: &std::path::Path,
) {
    let mut dl = DrawList::new();
    module.draw(&mut dl, cfg);
    let w = ((live.w as f32) * scale).round().max(1.0) as u32;
    let h = ((live.h as f32) * scale).round().max(1.0) as u32;
    let mut buf = vec![0u8; (w as usize) * (h as usize) * 4];
    {
        use windui::text::TextEngine as _;
        engine.set_scale(scale);
        let mut target = DibTarget::new(&mut buf, w, h);
        let mut canvas = target.make_canvas(engine, scale);
        let _ = translate_offset(&dl, &mut *canvas, 1.0, -(live.x as f32), -(live.y as f32));
    }
    let _ = write_png(path, w, h, &buf);
}

fn tick(t_ms: f64) -> Tick {
    Tick {
        raw_ms: t_ms as f32,
        smooth_ms: t_ms as f32,
        dt_ms: 33.0,
        elapsed_ms: t_ms,
    }
}

fn render(
    module: &mut KeyboardPetModule,
    cfg: &Config,
    buf: &mut [u8],
    engine: &mut DWriteEngine,
    win: (i32, i32, i32, i32),
) -> InkBox {
    for px in buf.chunks_exact_mut(4) {
        px.copy_from_slice(&[BG.0, BG.1, BG.2, 255]);
    }
    let list = {
        let mut l = DrawList::new();
        module.draw(&mut l, cfg);
        l
    };
    {
        let mut target = DibTarget::new(buf, SW, SH);
        let mut canvas = target.make_canvas(engine, 1.0);
        translate_offset(&list, &mut *canvas, 1.0, 0.0, 0.0);
    }
    scan_ink(buf, win)
}

fn scan_ink(buf: &[u8], win: (i32, i32, i32, i32)) -> InkBox {
    let mut b = InkBox::new();
    let (x0, y0, x1, y1) = win;
    for y in y0..y1 {
        let row = (y as usize) * (SW as usize) * 4;
        for x in x0..x1 {
            let i = row + (x as usize) * 4;
            let (r, g, bl, a) = (buf[i], buf[i + 1], buf[i + 2], buf[i + 3]);
            if a > 0 && (r != BG.0 || g != BG.1 || bl != BG.2) {
                if b.empty {
                    b.x0 = x;
                    b.x1 = x;
                    b.y0 = y;
                    b.y1 = y;
                    b.empty = false;
                } else {
                    b.x0 = b.x0.min(x);
                    b.x1 = b.x1.max(x);
                    b.y0 = b.y0.min(y);
                    b.y1 = b.y1.max(y);
                }
            }
        }
    }
    b
}

fn bubble_stack_height(cfg: &KeyboardPetSettings) -> f32 {
    let bubble_px = if cfg.bubble_font > 0.0 {
        cfg.bubble_font
    } else {
        20.0
    };
    let font = bubble_px.max(10.0);
    let cap_h = font * 1.4;
    let slot_step = cap_h * 1.3;
    (BUBBLE_MAX as f32 - 1.0) * slot_step + cap_h * 0.9 + cap_h * 0.5
}

/// 把扫描窗那块裁出来存 PNG（只用于肉眼确认"到底是谁探出去了"）。
fn save_win(path: &std::path::Path, buf: &[u8], win: (i32, i32, i32, i32)) {
    let (x0, y0, x1, y1) = win;
    let (w, h) = ((x1 - x0) as u32, (y1 - y0) as u32);
    let mut crop = vec![0u8; (w as usize) * (h as usize) * 4];
    for y in 0..h as usize {
        let src = ((y0 as usize + y) * SW as usize + x0 as usize) * 4;
        let dst = y * w as usize * 4;
        crop[dst..dst + w as usize * 4].copy_from_slice(&buf[src..src + w as usize * 4]);
    }
    let _ = write_png(path, w, h, &crop);
}

fn write_png(path: &std::path::Path, w: u32, h: u32, rgba: &[u8]) -> std::io::Result<()> {
    let file = std::fs::File::create(path)?;
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), w, h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header()?.write_image_data(rgba)?;
    Ok(())
}

fn load_pet_settings() -> KeyboardPetSettings {
    let cfg_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("build")
        .join("config.json");
    let Ok(text) = std::fs::read_to_string(&cfg_path) else {
        println!("读不到 {}，用出厂默认配置", cfg_path.display());
        return KeyboardPetSettings::default();
    };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else {
        println!("{} 解析失败，用出厂默认配置", cfg_path.display());
        return KeyboardPetSettings::default();
    };
    match v.get("keyboard_pet") {
        Some(p) => serde_json::from_value(p.clone()).unwrap_or_default(),
        None => KeyboardPetSettings::default(),
    }
}
