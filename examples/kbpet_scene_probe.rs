//! 键盘桌宠的离屏视觉探针（开发期工具，不进发布产物）。
//!
//! 走真实链路：`Config.keyboard_pet` → `KeyboardPetModule::draw` → `DrawList` →
//! 生产翻译层 `translate_offset` → `DibTarget` → PNG。用来肉眼验收：
//! 虚拟键盘布局在桌宠里的排布、180° 倒置、XYZ 三维旋转与键帽文字透视。
//!
//! 跑法（cwd 必须是 `main/`）：
//!   cargo run --release --example kbpet_scene_probe
//! 输出：`../temp/kbpet_scene_probe/*.png`

use std::path::PathBuf;

use curseen_ui::core::config::{Config, KeyboardPetSettings, VirtualKeyboardSettings};
use curseen_ui::core::draw::DrawList;
use curseen_ui::core::events::{InputEvent, KeyCode, Modifiers, MouseButton};
use curseen_ui::core::paths;
use curseen_ui::core::tick::Tick;
use curseen_ui::modules::keyboard_pet::KeyboardPetModule;
use curseen_ui::modules::Module;
use curseen_ui::platform::display::ScreenRect;
use curseen_ui::runtime::render::translate_offset;
use windui::render::{DibTarget, RenderTarget};
use windui::text::DWriteEngine;

const W: u32 = 1400;
const H: u32 = 1000;
const BG: (u8, u8, u8) = (58, 62, 70);

/// 临时文件 RAII：作用域结束即删除（探针的临时行为方案）。
struct CleanupFile<'a>(&'a std::path::Path);
impl Drop for CleanupFile<'_> {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(self.0);
    }
}

fn main() {
    let out_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("temp")
        .join("kbpet_scene_probe");
    std::fs::create_dir_all(&out_dir).expect("建输出目录");

    // (文件名, 布局, 视角, 紧凑样式)
    let cases: &[(&str, &str, (f32, f32, f32), bool)] = &[
        ("game-flat", "", (0.0, 0.0, 0.0), false),
        ("game-pitch25", "", (25.0, 0.0, 0.0), false),
        ("game-yaw35", "", (0.0, 35.0, 0.0), false),
        ("game-roll-20", "", (0.0, 0.0, -20.0), false),
        ("game-mix", "", (18.0, 28.0, 8.0), false),
        ("ansi60-flat", "ansi_60", (0.0, 0.0, 0.0), false),
        ("ansi104-flat", "ansi_104", (0.0, 0.0, 0.0), false),
        ("ansi104-mix", "ansi_104", (12.0, 20.0, 0.0), false),
        // 不按键 = 非打字态：验证完全按原版 DDNet 的常驻武器 + 无调整手。
        // 官方 6 把武器各出一张，逐把验收位置/角度/尺寸（15s 时间槽轮换）。
        ("idle-hold-weapon", "", (0.0, 0.0, 0.0), false),
        ("idle-hold-gun", "", (0.0, 0.0, 0.0), false),
        ("idle-hold-shotgun", "", (0.0, 0.0, 0.0), false),
        ("idle-hold-grenade", "", (0.0, 0.0, 0.0), false),
        ("idle-hold-laser", "", (0.0, 0.0, 0.0), false),
        ("idle-hold-ninja", "", (0.0, 0.0, 0.0), false),
        // 旁观坐姿（第一大类）：两只脚都在同一侧（teeview PoseType.Sit）。
        ("idle-sit", "", (0.0, 0.0, 0.0), false),
        // 睡眠武器三方案（2026-12-12 sleep.weapon 验收）：收起（不画）/ 背在身后 /
        // 放在脚边地上。
        ("sleep-hide-gun", "", (0.0, 0.0, 0.0), false),
        ("sleep-back-hammer", "", (0.0, 0.0, 0.0), false),
        ("sleep-back-gun", "", (0.0, 0.0, 0.0), false),
        ("sleep-ground-gun", "", (0.0, 0.0, 0.0), false),
        // 切枪动画中帧（2026-12-12 weapon_switch 验收）：换枪后 100/250ms。
        ("switch-anim-t100", "", (0.0, 0.0, 0.0), false),
        ("switch-anim-t250", "", (0.0, 0.0, 0.0), false),
        // 打字态（第二大类）：落键那只手 = 静止手的上下镜像（手尖朝下），另一只留基准位。
        ("typing-key", "", (0.0, 0.0, 0.0), false),
        ("typing-mouse", "", (0.0, 0.0, 0.0), false),
        ("typing-mix", "", (18.0, 28.0, 8.0), false),
        // 紧凑样式：小键盘 + 按键气泡（用户 2026-12-08 拍板的新样式）。
        ("compact-typing", "", (0.0, 0.0, 0.0), true),
        ("compact-mix", "", (18.0, 28.0, 8.0), true),
        // 紧凑 + 表情（用户反馈"表情相对人物太大"的尺寸校正目检）：
        // 打字 2 秒 ≥8 次连击触发 music（真实触发路径 record_activity）。
        ("compact-emote", "", (0.0, 0.0, 0.0), true),
    ];

    for (label, layout, view, compact) in cases {
        // 皮肤可用环境变量覆盖（排查某张皮肤的渲染问题时不用改代码重编）：
        //   KRBPET_SKIN=P_Panda_OneTwo cargo run --release --example kbpet_scene_probe
        let skin = std::env::var("KRBPET_SKIN").unwrap_or_else(|_| "twintri".to_string());
        let mut cfg = Config {
            keyboard_pet: KeyboardPetSettings {
                enabled: true,
                skin,
                width_pct: 55.0,
                placement: "top_left".into(),
                margin: 12,
                compact_keyboard: *compact,
                ..Default::default()
            },
            ..Default::default()
        };
        // ★ 2026-12-16 键盘合并：桌宠是「键盘 + Tee 桌宠」类型，键盘总开关不开整层不画。
        cfg.virtual_keyboard.enabled = true;
        // 桌布是否跟随「不透明度」要能量出来（KBPET_OPACITY=0.3 跑一遍对比像素）。
        if let Ok(v) = std::env::var("KBPET_OPACITY") {
            if let Ok(f) = v.parse::<f32>() {
                cfg.virtual_keyboard.opacity = f;
            }
        }
        // 布局 2026-12-16 起只有 `virtual_keyboard.layout` 一份（桌宠侧字段已删）。
        cfg.virtual_keyboard.layout = layout.to_string();
        cfg.virtual_keyboard.view_rot_x = view.0;

        cfg.virtual_keyboard.view_rot_y = view.1;
        cfg.virtual_keyboard.view_rot_z = view.2;
        let mut module = KeyboardPetModule::new(&cfg);
        module.set_screen(ScreenRect::new(0, 0, W as i32, H as i32));
        let tick = Tick {
            raw_ms: 0.0,
            smooth_ms: 0.0,
            dt_ms: 0.0,
            elapsed_ms: 0.0,
        };
        module.tick(&tick, &cfg, &None);
        // idle-hold-* / idle-sit 不按键：非打字态，完整保留原版持武器姿态；
        // 逐把武器出图，另出一张旁观坐姿（脚都在同一侧）。
        if *label == "idle-sit" {
            module.debug_backdate_activity(20_000.0);
        }
        // 睡眠武器三方案 + 切枪动画中帧（新功能离线验收）。
        match *label {
            "sleep-hide-gun" => {
                module.debug_force_sleep(0);
                module.debug_hold_weapon(1);
                let (tx, ty, sc) = module.debug_pet_frame(&cfg);
                println!(
                    "SLEEP_TOOL_CALIB tee_pos=({tx:.3},{ty:.3}) anim_scale={sc:.6}"
                );
            }
            "sleep-back-hammer" => {
                module.debug_force_sleep(1);
                module.debug_hold_weapon(0);
            }
            "sleep-back-gun" => {
                module.debug_force_sleep(1);
                module.debug_hold_weapon(1);
            }
            "sleep-ground-gun" => {
                module.debug_force_sleep(2);
                module.debug_hold_weapon(1);
            }
            "switch-anim-t100" => {
                module.debug_hold_weapon(1);
                module.debug_weapon_switch(100.0);
            }
            "switch-anim-t250" => {
                module.debug_hold_weapon(1);
                module.debug_weapon_switch(250.0);
            }
            _ => {}
        }
        if label.starts_with("idle-") {
            let idx = match *label {
                "idle-hold-gun" => 1,
                "idle-hold-shotgun" => 2,
                "idle-hold-grenade" => 3,
                "idle-hold-laser" => 4,
                "idle-hold-ninja" => 5,
                _ => 0,
            };
            module.debug_hold_weapon(idx);
            let mut list = DrawList::new();
            module.draw(&mut list, &cfg);
            let mut buf = vec![0u8; (W as usize) * (H as usize) * 4];
            for px in buf.chunks_exact_mut(4) {
                px.copy_from_slice(&[BG.0, BG.1, BG.2, 255]);
            }
            let mut engine = DWriteEngine::new();
            {
                let mut target = DibTarget::new(&mut buf, W, H);
                let mut canvas = target.make_canvas(&mut engine, 1.0);
                translate_offset(&list, &mut *canvas, 1.0, 0.0, 0.0);
            }
            let path = out_dir.join(format!("{label}.png"));
            if let Err(e) = write_png(&path, W, H, &buf) {
                eprintln!("写 PNG 失败 {}: {e}", path.display());
            } else {
                println!("{}（{} 条指令）", path.display(), list.cmds().len());
            }
            continue;
        }
        // 按几个键：验证键帽高亮与图例。★ 睡眠/切枪 case 不按键：按键会唤醒睡眠
        // （note_activity → wake_up）或推状态机进打字态，破坏验收姿态。
        let pose_frozen = label.starts_with("sleep-") || label.starts_with("switch-");
        if !pose_frozen {
        for key in [KeyCode::Char('a'), KeyCode::Char('w')] {
            module.tick(
                &tick,
                &cfg,
                &Some(InputEvent::KeyDown {
                    key,
                    mods: Modifiers::default(),
                    repeated: false,
                    time_ms: 0,
                }),
            );
        }
        }
        if *label == "compact-emote" {
            // 2 秒窗口 ≥8 次连击 → music（打字表情触发的真实路径）。Tick 的
            // elapsed_ms 决定 record_activity 的时间窗，必须递增。
            // ★ 触发有 4s 节流（emote_last_bounce，与撞墙共用），now 起点 > 4000
            // 才会真的打出第一枚表情。
            for i in 0..9u32 {
                let now = 5000.0 + i as f64 * 100.0;
                module.tick(
                    &Tick {
                        raw_ms: now as f32,
                        smooth_ms: now as f32,
                        dt_ms: 100.0,
                        elapsed_ms: now,
                    },
                    &cfg,
                    &Some(InputEvent::KeyDown {
                        key: KeyCode::Char('a'),
                        mods: Modifiers::default(),
                        repeated: false,
                        time_ms: i as u64,
                    }),
                );
            }
            // 表情在播期内出图：第 8 次按键（≈5700ms）触发，周期 2s；取 since≈1.1s
            // （长出完成、摆动已过、未淡出）。
            let now = 6800.0;
            module.tick(
                &Tick {
                    raw_ms: now as f32,
                    smooth_ms: now as f32,
                    dt_ms: 16.0,
                    elapsed_ms: now,
                },
                &cfg,
                &None,
            );
        }
        if label.starts_with("typing-") {
            // 鼠标键由鼠标事件进 `held`（键盘布局里它同样是可落指的键帽）。
            if *label != "typing-key" {
                module.tick(
                    &tick,
                    &cfg,
                    &Some(InputEvent::MouseDown {
                        button: MouseButton::Left,
                        x: 0,
                        y: 0,
                        time_ms: 0,
                    }),
                );
            }
            // 打字坐姿要等状态机走到中央才切（`Approach → Type`），只 tick 一帧还是
            // 走路姿态，调整手根本不会出现——这里推够时间再出图。
            for i in 1..=40 {
                let t = i as f32 * 16.0;
                module.tick(
                    &Tick {
                        raw_ms: t,
                        smooth_ms: t,
                        dt_ms: 16.0,
                        elapsed_ms: t as f64,
                    },
                    &cfg,
                    &None,
                );
            }
        }
        let mut list = DrawList::new();
        let t0 = std::time::Instant::now();
        module.draw(&mut list, &cfg);
        let cold = t0.elapsed().as_secs_f64() * 1000.0;
        let t1 = std::time::Instant::now();
        for _ in 0..8 {
            let mut warm = DrawList::new();
            module.draw(&mut warm, &cfg);
        }
        let warm = t1.elapsed().as_secs_f64() * 1000.0 / 8.0;
        println!("  draw cold {cold:.2} ms / warm {warm:.2} ms");

        let mut buf = vec![0u8; (W as usize) * (H as usize) * 4];
        for px in buf.chunks_exact_mut(4) {
            px.copy_from_slice(&[BG.0, BG.1, BG.2, 255]);
        }
        let mut engine = DWriteEngine::new();
        {
            let mut target = DibTarget::new(&mut buf, W, H);
            let mut canvas = target.make_canvas(&mut engine, 1.0);
            translate_offset(&list, &mut *canvas, 1.0, 0.0, 0.0);
        }
        let path = out_dir.join(format!("{label}.png"));
        if let Err(e) = write_png(&path, W, H, &buf) {
            eprintln!("写 PNG 失败 {}: {e}", path.display());
        } else {
            println!("{}（{} 条指令）", path.display(), list.cmds().len());
        }
        if *label == "sleep-hide-gun" {
            let (tx, ty, sc) = module.debug_pet_frame(&cfg);
            println!(
                "SLEEP_TOOL_CALIB tee_pos=({tx:.3},{ty:.3}) anim_scale={sc:.6}"
            );
        }
    }
    render_live(&out_dir);
    if std::env::var("SLEEP_GRID").as_deref() == Ok("1") {
        export_sleep_grid(&out_dir);
    }
}

/// 离屏工具：导出「睡眠武器摆放」的真实渲染图册（人物 + 武器 × 各摆法），
/// 供 HTML 调参工具做所见即所得素材，并打印每张图的武器矩形中心做坐标标定。
/// 环境变量 SLEEP_GRID=1 时调用。输出 temp/kbpet_scene_probe/sleep_grid/。
fn export_sleep_grid(out_dir: &std::path::Path) {
    let dir = out_dir.join("sleep_grid");
    let _ = std::fs::create_dir_all(&dir);
    // (标签, 武器idx, off_x, off_y, angle_turns)
    let weapons = [("hammer", 0usize), ("gun", 1), ("shotgun", 2),
                   ("grenade", 3), ("laser", 4), ("ninja", 5)];
    // 三方案 + 几个候选摆位（off 单位=anim_scale=3.125，angle 单位=圈）。
    let poses: &[(&str, f32, f32, f32)] = &[
        ("hidden", 0.0, 0.0, 0.0),   // 特殊：hide，下面单独处理
        // 用户 2026-12-12 定案：立着靠着（后背、与眼睛相反侧、竖立统一姿态）
        ("back", -22.0, -9.5, -0.25),
        ("back2", -26.0, -6.0, -0.25),
        // 放地上（脚边平躺、朝向随眼睛；angle 0=水平，左右由 flip_v 决定）
        ("floor", 12.0, 20.0, 0.0),
        ("floor2", 16.0, 18.0, 0.0),
    ];
    let cfg = Config {
        keyboard_pet: KeyboardPetSettings {
            enabled: true,
            skin: "twintri".into(),
            width_pct: 55.0,
            placement: "top_left".into(),
            margin: 12,
            ..Default::default()
        },
        ..Default::default()
    };
    let tick = Tick { raw_ms: 0.0, smooth_ms: 0.0, dt_ms: 0.0, elapsed_ms: 0.0 };
    // 导出 6 把武器的「烘焙正方形图」——工具的正确素材（等比不失真）。
    let sprite_dir = out_dir.join("weapon_sprites");
    let _ = std::fs::create_dir_all(&sprite_dir);
    for (wname, widx) in weapons {
        let mut m = KeyboardPetModule::new(&cfg);
        m.set_screen(ScreenRect::new(0, 0, W as i32, H as i32));
        m.tick(&tick, &cfg, &None);
        if let Some(sprite) = m.debug_weapon_sprite(widx) {
            let _ = write_png(
                &sprite_dir.join(format!("{wname}.png")),
                sprite.w, sprite.h, &sprite.rgba,
            );
            println!("SPRITE {wname} {}x{}", sprite.w, sprite.h);
        }
    }
    for (wname, widx) in weapons {
        for (pname, ox, oy, ang) in poses {
            // 朝右版 + 朝左镜像版（off_x 取反，人物朝向取反），验证左右随眼睛。
            for (suffix, facing, flip) in [("", 1.0f32, 1.0f32), ("_L", -1.0f32, -1.0f32)] {
                let mut module = KeyboardPetModule::new(&cfg);
                module.set_screen(ScreenRect::new(0, 0, W as i32, H as i32));
                module.tick(&tick, &cfg, &None);
                module.debug_hold_weapon(widx);
                module.debug_set_dir(facing);
                if *pname == "hidden" {
                    module.debug_force_sleep(0);
                    module.debug_weapon_pose(None);
                } else {
                    module.debug_force_sleep(2);
                    module.debug_weapon_pose(Some((ox * flip, *oy, *ang)));
                }
                let mut list = DrawList::new();
                module.draw(&mut list, &cfg);
                let mut buf = vec![0u8; (W as usize) * (H as usize) * 4];
                for px in buf.chunks_exact_mut(4) {
                    px.copy_from_slice(&[BG.0, BG.1, BG.2, 255]);
                }
                let mut engine = DWriteEngine::new();
                {
                    let mut target = DibTarget::new(&mut buf, W, H);
                    let mut canvas = target.make_canvas(&mut engine, 1.0);
                    translate_offset(&list, &mut *canvas, 1.0, 0.0, 0.0);
                }
                let (cx, cy, quad) = module.debug_pet_frame(&cfg);
                let name = format!("{}_{}{}", wname, pname, suffix);
                let path = dir.join(format!("{name}.png"));
                let _ = write_png(&path, W, H, &buf);
                println!(
                    "GRID {name} weapon_center=({cx:.1},{cy:.1}) quad={quad:.1}"
                );
            }
        }
    }
    // 真实路径验证：不设 override，只 force_sleep(Back/Ground) + set_dir，
    // 确认左右镜像、竖直/平躺与最终源码一致。
    for (wname, widx) in weapons {
        for (pname, sleep_mode) in [("realback", 1usize), ("realground", 2usize)] {
            for (suffix, facing) in [("", 1.0f32), ("_L", -1.0f32)] {
                let mut module = KeyboardPetModule::new(&cfg);
                module.set_screen(ScreenRect::new(0, 0, W as i32, H as i32));
                module.tick(&tick, &cfg, &None);
                module.debug_hold_weapon(widx);
                module.debug_set_dir(facing);
                module.debug_weapon_pose(None); // 关键：清掉 override，走真实源码逻辑
                module.debug_force_sleep(sleep_mode);
                let mut list = DrawList::new();
                module.draw(&mut list, &cfg);
                let mut buf = vec![0u8; (W as usize) * (H as usize) * 4];
                for px in buf.chunks_exact_mut(4) {
                    px.copy_from_slice(&[BG.0, BG.1, BG.2, 255]);
                }
                let mut engine = DWriteEngine::new();
                {
                    let mut target = DibTarget::new(&mut buf, W, H);
                    let mut canvas = target.make_canvas(&mut engine, 1.0);
                    translate_offset(&list, &mut *canvas, 1.0, 0.0, 0.0);
                }
                let name = format!("{}_{}{}", wname, pname, suffix);
                let _ = write_png(&dir.join(format!("{name}.png")), W, H, &buf);
                println!("REAL {name}");
            }
        }
    }
}

/// 真实配置预览：读 `../build/config.json` 的 `keyboard_pet`，按 1920×1080 屏摆在右下角，
/// 只裁出桌宠窗口那一块——用来确认用户桌面上**实际看到的样子**。
fn render_live(out_dir: &std::path::Path) {
    let cfg_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("build")
        .join("config.json");
    let Ok(text) = std::fs::read_to_string(&cfg_path) else {
        println!("跳过真实配置预览：读不到 {}", cfg_path.display());
        return;
    };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else {
        println!("跳过真实配置预览：{} 解析失败", cfg_path.display());
        return;
    };
    let pet: KeyboardPetSettings = match v.get("keyboard_pet") {
        Some(p) => serde_json::from_value(p.clone()).unwrap_or_default(),
        None => KeyboardPetSettings::default(),
    };
    let sw = 1920u32;
    let sh = 1080u32;
    let cfg = Config {
        keyboard_pet: KeyboardPetSettings {
            enabled: true,
            ..pet
        },
        ..Default::default()
    };
    let mut module = KeyboardPetModule::new(&cfg);
    module.set_screen(ScreenRect::new(0, 0, sw as i32, sh as i32));
    let tick = Tick {
        raw_ms: 0.0,
        smooth_ms: 0.0,
        dt_ms: 0.0,
        elapsed_ms: 0.0,
    };
    module.tick(&tick, &cfg, &None);
    for key in [KeyCode::Char('a'), KeyCode::Char('w')] {
        module.tick(
            &tick,
            &cfg,
            &Some(InputEvent::KeyDown {
                key,
                mods: Modifiers::default(),
                repeated: false,
                time_ms: 0,
            }),
        );
    }
    let mut list = DrawList::new();
    module.draw(&mut list, &cfg);
    let mut buf = vec![0u8; (sw as usize) * (sh as usize) * 4];
    for px in buf.chunks_exact_mut(4) {
        px.copy_from_slice(&[BG.0, BG.1, BG.2, 255]);
    }
    let mut engine = DWriteEngine::new();
    {
        let mut target = DibTarget::new(&mut buf, sw, sh);
        let mut canvas = target.make_canvas(&mut engine, 1.0);
        translate_offset(&list, &mut *canvas, 1.0, 0.0, 0.0);
    }
    // 裁右下角一块（桌宠位置 = bottom_right, margin 12, 宽 28%）。
    let cw = (sw as f32 * 0.28).round() as u32 + 24;
    let ch = cw;
    let x0 = sw - cw;
    let y0 = sh - ch;
    let mut crop = vec![0u8; (cw as usize) * (ch as usize) * 4];
    for y in 0..ch {
        let src = ((y0 + y) as usize * sw as usize + x0 as usize) * 4;
        let dst = (y as usize * cw as usize) * 4;
        crop[dst..dst + cw as usize * 4].copy_from_slice(&buf[src..src + cw as usize * 4]);
    }
    // 走动帧：松开按键 → 推一段时间让 calm 行为进入 wander，然后连拍若干帧存 PNG。
    let walk_dir = out_dir.join("walk");
    let _ = std::fs::create_dir_all(&walk_dir);
    let mut t_ms = 0.0f64;
    for key in [KeyCode::Char('a'), KeyCode::Char('w')] {
        t_ms += 33.0;
        module.tick(
            &Tick {
                raw_ms: t_ms as f32,
                smooth_ms: t_ms as f32,
                dt_ms: 33.0,
                elapsed_ms: t_ms,
            },
            &cfg,
            &Some(InputEvent::KeyUp {
                key,
                mods: Modifiers::default(),
                time_ms: 0,
            }),
        );
    }
    for _ in 0..300 {
        t_ms += 33.0;
        module.tick(
            &Tick {
                raw_ms: t_ms as f32,
                smooth_ms: t_ms as f32,
                dt_ms: 33.0,
                elapsed_ms: t_ms,
            },
            &cfg,
            &None,
        );
    }
    for k in 0..420u32 {
        t_ms += 33.0;
        module.tick(
            &Tick {
                raw_ms: t_ms as f32,
                smooth_ms: t_ms as f32,
                dt_ms: 33.0,
                elapsed_ms: t_ms,
            },
            &cfg,
            &None,
        );
        let mut fl = DrawList::new();
        module.draw(&mut fl, &cfg);
        let mut fbuf = vec![0u8; (sw as usize) * (sh as usize) * 4];
        for px in fbuf.chunks_exact_mut(4) {
            px.copy_from_slice(&[BG.0, BG.1, BG.2, 255]);
        }
        {
            let mut target = DibTarget::new(&mut fbuf, sw, sh);
            let mut canvas = target.make_canvas(&mut engine, 1.0);
            translate_offset(&fl, &mut *canvas, 1.0, 0.0, 0.0);
        }
        let fcw = (sw as f32 * 0.28).round() as u32 + 24;
        let fch = fcw;
        let fx0 = sw - fcw;
        let fy0 = sh - fch;
        let mut fcrop = vec![0u8; (fcw as usize) * (fch as usize) * 4];
        for y in 0..fch {
            let src = ((fy0 + y) as usize * sw as usize + fx0 as usize) * 4;
            let dst = (y as usize * fcw as usize) * 4;
            fcrop[dst..dst + fcw as usize * 4].copy_from_slice(&fbuf[src..src + fcw as usize * 4]);
        }
        let _ = write_png(&walk_dir.join(format!("walk_{k:02}.png")), fcw, fch, &fcrop);
    }
    // 表情验收：入睡（elapsed > sleep_after_ms=30s）冒官方 zzz（周期 2s/5s 重放），
    // 按键唤醒 → exclamation。两张各取"满弹出、无摆动/淡出"的稳定相位。
    let mut snap = |module: &KeyboardPetModule, name: &str| {
        let mut fl = DrawList::new();
        module.draw(&mut fl, &cfg);
        let mut fbuf = vec![0u8; (sw as usize) * (sh as usize) * 4];
        for px in fbuf.chunks_exact_mut(4) {
            px.copy_from_slice(&[BG.0, BG.1, BG.2, 255]);
        }
        {
            let mut target = DibTarget::new(&mut fbuf, sw, sh);
            let mut canvas = target.make_canvas(&mut engine, 1.0);
            translate_offset(&fl, &mut *canvas, 1.0, 0.0, 0.0);
        }
        let ecw = (sw as f32 * 0.28).round() as u32 + 24;
        let ech = ecw;
        let ex0 = sw - ecw;
        let ey0 = sh - ech;
        let mut ecrop = vec![0u8; (ecw as usize) * (ech as usize) * 4];
        for y in 0..ech {
            let src = ((ey0 + y) as usize * sw as usize + ex0 as usize) * 4;
            let dst = (y as usize * ecw as usize) * 4;
            ecrop[dst..dst + ecw as usize * 4].copy_from_slice(&fbuf[src..src + ecw as usize * 4]);
        }
        let _ = write_png(&out_dir.join(name), ecw, ech, &ecrop);
    };
    while t_ms < 31_000.0 {
        t_ms += 33.0;
        module.tick(
            &Tick {
                raw_ms: t_ms as f32,
                smooth_ms: t_ms as f32,
                dt_ms: 33.0,
                elapsed_ms: t_ms,
            },
            &cfg,
            &None,
        );
    }
    snap(&module, "emote-zzz.png");
    t_ms += 33.0;
    module.tick(
        &Tick {
            raw_ms: t_ms as f32,
            smooth_ms: t_ms as f32,
            dt_ms: 33.0,
            elapsed_ms: t_ms,
        },
        &cfg,
        &Some(InputEvent::KeyDown {
            key: KeyCode::Char('x'),
            mods: Modifiers::default(),
            repeated: false,
            time_ms: 0,
        }),
    );
    // since ≈ 0.9s：弹出完成、摆动已停、未淡出。
    for _ in 0..27 {
        t_ms += 33.0;
        module.tick(
            &Tick {
                raw_ms: t_ms as f32,
                smooth_ms: t_ms as f32,
                dt_ms: 33.0,
                elapsed_ms: t_ms,
            },
            &cfg,
            &None,
        );
    }
    snap(&module, "emote-wake.png");

    // 武器 / 钩锁验收：运行时写临时行为方案（概率拉满），跑完即删——
    // main/assets 不落草稿（AGENT.md 口径），草稿落在程序临时目录。
    let behavior_root = paths::module_temp_dir("kbpet_scene_probe");
    let behavior_dir = behavior_root.join("behaviors");
    std::fs::create_dir_all(&behavior_dir).expect("建临时行为目录");
    // ★ 行为 id 带本进程 PID，并用 create_new 原子创建：固定 id 会截断并删除用户
    //   同名方案，并发跑两个探针也会互相删文件。guard 只删这里成功创建的路径。
    let probe_pid = std::process::id();
    for (stem, out, chance) in [
        (
            "attack",
            "attack",
            r#"{"attack_chance":100,"hook_chance":0}"#,
        ),
        ("hook", "hook", r#"{"attack_chance":0,"hook_chance":100}"#),
    ] {
        let bid = format!("probe-{stem}-{probe_pid}");
        let probe_path = behavior_dir.join(format!("{bid}.json"));
        use std::io::Write;
        let mut f = match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&probe_path)
        {
            Ok(f) => f,
            Err(e) => {
                eprintln!("跳过 {stem}：无法独占创建 {}：{e}", probe_path.display());
                continue;
            }
        };
        f.write_all(
            format!(
                r#"{{"schema":1,"kind":"behavior","id":"{bid}","wander":{{"range_px":90,"walk_speed":55,"walk_period_px":37,"run_speed":110,"run_period_px":55,"decide_min_ms":1800,"decide_span_ms":1700,"wander_chance":0,"run_chance":0,"idle_chance":0}},"jump":{{"duration_ms":600,"chance":0}},"blink":{{"min_gap_ms":2500,"span_ms":2500,"duration_ms":150}},"sleep_after_ms":30000,"special":{chance}}}"#
            )
            .as_bytes(),
        )
        .expect("写临时行为方案");
        drop(f);
        let cleanup = CleanupFile(&probe_path);
        let cfg2 = Config {
            keyboard_pet: KeyboardPetSettings {
                enabled: true,
                behavior: bid.to_string(),
                ..cfg.keyboard_pet.clone()
            },
            // tick 的活动门是「键盘可见 && 桌宠启用」（`Config::pet_layer_active`）：
            // 只开桌宠时 tick 直接返回，皮肤与行为方案都不加载，验收帧恒为 0。
            virtual_keyboard: VirtualKeyboardSettings {
                enabled: true,
                ..cfg.virtual_keyboard.clone()
            },
            ..cfg.clone()
        };
        let mut m2 = KeyboardPetModule::new(&cfg2);
        // 草稿在临时根下，模块必须从同一根读，否则读的还是 assets 里的旧方案。
        m2.set_behavior_root(Some(behavior_root.clone()));
        m2.set_screen(ScreenRect::new(0, 0, sw as i32, sh as i32));
        let mut t2 = 0.0f64;
        // 预热到第一次抽签（~2s），基线帧数。
        for _ in 0..70 {
            t2 += 33.0;
            m2.tick(
                &Tick {
                    raw_ms: t2 as f32,
                    smooth_ms: t2 as f32,
                    dt_ms: 33.0,
                    elapsed_ms: t2,
                },
                &cfg2,
                &None,
            );
        }
        let mut saved = 0;
        let mut in_event = false;
        for _ in 0..400u32 {
            t2 += 33.0;
            m2.tick(
                &Tick {
                    raw_ms: t2 as f32,
                    smooth_ms: t2 as f32,
                    dt_ms: 33.0,
                    elapsed_ms: t2,
                },
                &cfg2,
                &None,
            );
            let mut fl = DrawList::new();
            m2.draw(&mut fl, &cfg2);
            let phase = m2.fx_phase();
            if !in_event && phase != 0 {
                in_event = true;
                saved = 0;
            }
            if in_event {
                let mut fbuf = vec![0u8; (sw as usize) * (sh as usize) * 4];
                for px in fbuf.chunks_exact_mut(4) {
                    px.copy_from_slice(&[BG.0, BG.1, BG.2, 255]);
                }
                {
                    let mut target = DibTarget::new(&mut fbuf, sw, sh);
                    let mut canvas = target.make_canvas(&mut engine, 1.0);
                    translate_offset(&fl, &mut *canvas, 1.0, 0.0, 0.0);
                }
                let fcw = (sw as f32 * 0.28).round() as u32 + 24;
                let fch = fcw;
                let fx0 = sw - fcw;
                let fy0 = sh - fch;
                let mut fcrop = vec![0u8; (fcw as usize) * (fch as usize) * 4];
                for y in 0..fch {
                    let src = ((fy0 + y) as usize * sw as usize + fx0 as usize) * 4;
                    let dst = (y as usize * fcw as usize) * 4;
                    fcrop[dst..dst + fcw as usize * 4]
                        .copy_from_slice(&fbuf[src..src + fcw as usize * 4]);
                }
                let _ = write_png(
                    &out_dir.join(format!("{out}_{saved}.png")),
                    fcw,
                    fch,
                    &fcrop,
                );
                saved += 1;
                if phase == 0 || saved >= 8 {
                    in_event = false;
                }
                if saved >= 8 {
                    break;
                }
            }
        }
        println!("{out}: captured {saved} frames");
        drop(cleanup);
    }

    let path = out_dir.join("live-bottom-right.png");
    match write_png(&path, cw, ch, &crop) {
        Ok(()) => println!(
            "{}（真实配置：布局 {:?}，宽 {}%，{} 条指令）",
            path.display(),
            cfg.virtual_keyboard.layout,
            cfg.keyboard_pet.width_pct,
            list.cmds().len()
        ),
        Err(e) => eprintln!("写 PNG 失败 {}: {e}", path.display()),
    }
}

fn write_png(path: &std::path::Path, w: u32, h: u32, rgba: &[u8]) -> std::io::Result<()> {
    let file = std::fs::File::create(path)?;
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), w, h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header()?.write_image_data(rgba)?;
    Ok(())
}
