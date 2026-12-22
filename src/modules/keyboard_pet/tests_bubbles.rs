//! 气泡 / 键盘板 / 布局域测试（2026-12-13 自 tests.rs 拆出，单文件 3000 行门禁）：
//! 键帽图例显隐、气泡队列/样式/宽度、键盘缩放与紧凑布局。
//! 共享 fixture 在父模块 tests.rs（enabled_config / parts_skin_with_eyes 等）。
use super::super::board::PetBoard;
use super::super::*;
use super::{enabled_config, hand_skin};
use super::tee_tests::{fill_centroid, mouse_config};

/// ★ 键帽图例显隐（2026-12-15 二值化）：`draw` 的 `show_legends` 入参是唯一判据。
/// true = 整块有字（任何键帽大小都印字——旧"字号低于可读线整板隐藏"的自动判据
/// 已删，用户口径：没勾气泡接管就应该总有键帽文字）；false = 整块没字（紧凑样式
/// /气泡接管）。仍保持"要么整块有字、要么整块没字"，不存在单键判。
#[test]
fn key_legends_follow_show_legends_switch() {
    use crate::core::draw::{DrawCmd, DrawList};
    use crate::core::geometry::{Point, Rect};
    use std::collections::HashMap;

    let texts = |scale: f32, show: bool| -> usize {
        let board = super::board::PetBoard::load(
            "ansi_104",
            612.0,
            super::keyboard::KeyboardPetStyle::builtin(),
            false,
            scale,
        )
        .expect("随包 ansi_104 布局应能加载");
        // 模拟真实窗口的映射：dest = 28% × 2560 屏 ≈ 717px 宽，场景 612 宽
        // → 屏幕倍率 1.17。字号是几何同比，不模拟这条映射就等于换了尺寸。
        let dz = 717.0f32;
        let dest = Rect::new(0.0, 0.0, dz, board.height * dz / 612.0);
        let mut dl = DrawList::new();
        let caches = super::paint::PaintCaches::default();
        {
            let mut p = super::paint::Painter::new(
                &mut dl,
                dest,
                (612.0, board.height),
                crate::modules::virtual_keyboard::projection::View::ZERO,
                &caches,
            );
            board.draw(
                &mut p,
                Point::new(0.0, 0.0),
                &HashMap::new(),
                false,
                (0.0, 0.0),
                (0.0, 0.0),
                show,
                false,
            );
        }
        dl.cmds()
            .iter()
            .filter(|c| matches!(c, DrawCmd::TextInBox { .. }))
            .count()
    };

    // 夹具必须有 2u 高的键，否则测不到"高键漏字"的历史 bug。
    let full = super::board::PetBoard::load(
        "ansi_104",
        612.0,
        super::keyboard::KeyboardPetStyle::builtin(),
        false,
        31.4,
    )
    .expect("ansi_104");
    assert!(
        full.keys.iter().any(|k| k.rect.h > full.unit * 1.5),
        "夹具必须含 2u 高的键（小键盘 Enter / +）"
    );

    // 整块有字的基准数（键帽大小 47）。
    let n_full = texts(47.0, true);
    assert!(n_full > 0, "show_legends=true 时必须整块有字");
    // 扫过历史"可读线"两侧：任何键帽大小下 true 都整块有字、false 都整块无字。
    for size in [9.4f32, 12.6, 15.7, 18.8, 25.1, 31.4, 37.7] {
        assert_eq!(
            texts(size, true),
            n_full,
            "键帽大小 {size} + show_legends=true 应整块有字（旧可读线判据已删）"
        );
        assert_eq!(
            texts(size, false),
            0,
            "键帽大小 {size} + show_legends=false 应整块无字"
        );
    }
}

/// 紧凑样式：键盘板按 `COMPACT_BOARD_RATIO` 缩小，场景高度随之下降。
#[test]
fn compact_keyboard_shrinks_board_and_scene() {
    let style = super::keyboard::KeyboardPetStyle::builtin();
    // 两步自适应：先 load 999 探出该布局的 unit 上限（fit），再取 0.8×fit 作为
    // 两边共同的 key_size——保证 full/compact 都不触钳，紧凑样式在 load 内自动
    // ×0.23，板宽应恰为完整的 0.23 倍（任何布局都成立，不依赖手估内容宽）。
    let fit = super::board::PetBoard::load("ansi_104", 612.0, style.clone(), false, 999.0)
        .expect("完整布局")
        .unit;
    let key = fit * 0.8;
    let full = super::board::PetBoard::load("ansi_104", 612.0, style.clone(), false, key).expect("完整布局");
    let compact = super::board::PetBoard::load("ansi_104", 612.0, style, true, key).expect("紧凑布局");
    assert!(
        (compact.width - full.width * super::board::COMPACT_BOARD_RATIO).abs() < 0.01,
        "紧凑板宽应按比例缩小"
    );
    assert!(compact.height < full.height, "紧凑板高应同步下降");
    let full_scene = super::CHAR_ZONE_H + full.height + super::KB_BOTTOM_PAD;
    let compact_scene = super::CHAR_ZONE_H + compact.height + super::KB_BOTTOM_PAD;
    assert!(compact_scene < full_scene, "紧凑场景应更矮");
}

/// ★ 气泡屏幕空间契约（2026-12-11 用户口径：气泡文字是给用户看的，不随 3D 旋转）：
/// 走真实 draw 取证 DrawList——TextInBox 的 size 恒等于配置的屏幕 px（出厂 20，
/// 无任何场景换算），平面与 3D 视角下一致（旧投影版字号会随透视缩放）。
/// ★ 跑前请确认机器的 **Caps Lock 是关的**（气泡文案按布局的 shift_text 走，
/// Caps Lock 开着时 `a` 的气泡是 "A"）。
#[test]
fn bubble_text_is_plain_screen_space() {
    use crate::core::draw::DrawCmd;
    let mut cfg = enabled_config();
    cfg.virtual_keyboard.layout = "game".into();
    cfg.keyboard_pet.compact_keyboard = false;
    // 勾「气泡接管」（2026-12-15 二值开关）：键帽文字隐藏、按键一律冒气泡。
    cfg.keyboard_pet.bubble_takeover = true;
    let mut m = KeyboardPetModule::new(&cfg);
    m.set_screen(ScreenRect::new(0, 0, 1400, 1000));
    let tick_at = |ms: f64, dt: f64| Tick {
        raw_ms: ms as f32,
        smooth_ms: ms as f32,
        dt_ms: dt as f32,
        elapsed_ms: ms,
    };
    let key_ev = |c: char, ms: u64| {
        Some(InputEvent::KeyDown {
            key: KeyCode::Char(c),
            mods: Default::default(),
            repeated: false,
            time_ms: ms,
        })
    };
    m.tick(&tick_at(100.0, 0.0), &cfg, &None);
    // 勾选接管 → 按键冒气泡（布局内的 a，冒键帽文本 "a"）。
    m.tick(&tick_at(101.0, 1.0), &cfg, &key_ev('a', 101));
    assert_eq!(m.bubbles.borrow().len(), 1, "布局内的键应冒气泡");
    assert_eq!(m.bubbles.borrow()[0].0, "a", "键帽文本原文（布局权威）");

    let sizes_of = |dl: &DrawList| -> Vec<f32> {
        dl.cmds()
            .iter()
            .filter_map(|c| match c {
                DrawCmd::TextInBox { text, size, .. } if text == "a" => Some(*size),
                _ => None,
            })
            .collect()
    };

    // ① 平面：TextInBox.size == 配置的屏幕 px（出厂 20）。
    m.now_ms.set(1100.0); // 弹出完成段（pop = 1.0）
    let mut dl = DrawList::new();
    m.draw(&mut dl, &cfg);
    let sizes = sizes_of(&dl);
    assert!(!sizes.is_empty(), "气泡文字应被绘制");
    for sz in &sizes {
        assert!((sz - 20.0).abs() < 0.01, "屏幕字号应恒等于配置 20px：{sz}");
    }

    // ② 3D 视角：字号仍恒 20（不随透视变形——屏幕空间绘制的核心诉求）。
    let mut cfg3d = cfg.clone();
    cfg3d.virtual_keyboard.view_rot_x = 18.0;
    cfg3d.virtual_keyboard.view_rot_y = 12.0;
    m.tick(&tick_at(102.0, 1.0), &cfg3d, &key_ev('a', 102));
    m.now_ms.set(1200.0);
    let mut dl3d = DrawList::new();
    m.draw(&mut dl3d, &cfg3d);
    let sizes3d = sizes_of(&dl3d);
    assert!(!sizes3d.is_empty(), "3D 下气泡文字仍应绘制");
    for sz in &sizes3d {
        assert!((sz - 20.0).abs() < 0.01, "3D 下屏幕字号也应恒 20px：{sz}");
    }
}

/// ★ 整体倍率与字号彼此独立（2026-12-22 用户口径）：`bubble_scale` 只放大气泡
/// 几何（28×倍率），字号只决定文字并把胶囊高抬到 font×1.15 的防裁字下限；两者
/// 不再互相隐式联动。
#[test]
fn bubble_scale_scales_capsule_independently_of_font() {
    use crate::core::config::KeyboardPetSettings;
    let d = KeyboardPetSettings::default();
    assert!(
        (super::bubble_cap_h(&d) - 28.0).abs() < 1e-4,
        "出厂：28×1.0 与 20×1.15 取大 = 28，实得 {}",
        super::bubble_cap_h(&d)
    );
    let scaled = KeyboardPetSettings {
        bubble_scale: 2.0,
        ..d.clone()
    };
    assert!(
        (super::bubble_cap_h(&scaled) - 56.0).abs() < 1e-4,
        "倍率 2.0 应只放大胶囊高到 56，实得 {}",
        super::bubble_cap_h(&scaled)
    );
    let tiny = KeyboardPetSettings {
        bubble_scale: 0.6,
        ..d.clone()
    };
    assert!(
        (super::bubble_cap_h(&tiny) - 23.0).abs() < 1e-4,
        "倍率 0.6 时字号下限 20×1.15=23 兜底，实得 {}",
        super::bubble_cap_h(&tiny)
    );
    let big_font = KeyboardPetSettings {
        bubble_font: 40.0,
        ..d.clone()
    };
    assert!(
        (super::bubble_cap_h(&big_font) - 46.0).abs() < 1e-4,
        "字号 40 只把下限抬到 46（不是旧的 56），实得 {}",
        super::bubble_cap_h(&big_font)
    );
    assert_eq!(super::bubble_font_px(&scaled), 20.0, "倍率不改字号");
    assert!(
        super::bubble_stack_height(&scaled) > super::bubble_stack_height(&d),
        "倍率变大，气泡列预留高度应变高"
    );
    assert!(
        super::bubble_stack_height(&big_font) > super::bubble_stack_height(&d),
        "字号变大，气泡列预留高度也应变高"
    );
}

/// ★ 圆角/边框粗细的运行期钳制：圆角不超过胶囊高的一半（再多就成了椭圆端），
/// 边框 0–4px。取值来自纯 helper `bubble_style_of`，绘制端原样使用。
#[test]
fn bubble_style_clamps_radius_and_border_width() {
    use crate::core::config::KeyboardPetSettings;
    let d = KeyboardPetSettings::default();
    let (_, _, _, bw, radius) = super::scene::bubble_style_of(&d);
    assert!((bw - 1.0).abs() < 1e-4, "出厂边框 1px：{bw}");
    assert!((radius - 7.0).abs() < 1e-4, "出厂圆角 7px：{radius}");
    let maxed = KeyboardPetSettings {
        bubble_border_width: 99.0,
        bubble_radius: 99.0,
        ..d.clone()
    };
    let cap_h = super::bubble_cap_h(&maxed);
    let (_, _, _, bw, radius) = super::scene::bubble_style_of(&maxed);
    assert!((bw - 4.0).abs() < 1e-4, "边框上限 4px：{bw}");
    assert!(
        (radius - cap_h * 0.5).abs() < 1e-4,
        "圆角上限 = 胶囊高一半 {:.1}：{radius}",
        cap_h * 0.5
    );
    let negative = KeyboardPetSettings {
        bubble_border_width: -5.0,
        bubble_radius: -1.0,
        ..d
    };
    let (_, _, _, bw, radius) = super::scene::bubble_style_of(&negative);
    assert_eq!((bw, radius), (0.0, 0.0), "负数钳到 0");
}

/// ★ 边框粗细进绘制参数：配置 99 钳到 4 后，气泡描边命令的 width 必须是 4
///（旧实现写死 1.0）。
#[test]
fn bubble_border_width_reaches_stroke_command() {
    let mut cfg = bubble_cfg_for(crate::core::config::BubblePlacement::RightVertical);
    cfg.keyboard_pet.bubble_border_width = 99.0;
    let (_, _, dl, _) = bubble_sample_with(cfg);
    let (_, _, _, width) = last_bubble_paint(&dl);
    assert!(
        (width - 4.0).abs() < 1e-4,
        "描边宽度应使用钳制后的配置值 4，实得 {width}"
    );
}


/// 气泡圆角"参考键盘风格参数范围与缩放口径"：范围 0–40px，并随 bubble_scale 同比缩放，
/// 最后仍钳到胶囊半高。标准尺寸下默认 7px 不变；大/小气泡里 20 都能达到完整胶囊端。
#[test]
fn bubble_radius_matches_keyboard_style_range_and_scale_policy() {
    use crate::core::config::KeyboardPetSettings;
    assert_eq!(
        KeyboardPetSettings::BUBBLE_RADIUS_RANGE,
        (0.0, 40.0),
        "气泡圆角范围应与键盘风格一致（0–40px）"
    );
    let base = KeyboardPetSettings::default();
    let (_, _, _, _, default_r) = super::scene::bubble_style_of(&base);
    assert!((default_r - 7.0).abs() < 1e-4, "标准尺寸默认圆角仍为 7px：{default_r}");

    let scaled = KeyboardPetSettings {
        bubble_scale: 2.0,
        ..base.clone()
    };
    let (_, _, _, _, scaled_r) = super::scene::bubble_style_of(&scaled);
    assert!(
        (scaled_r - 14.0).abs() < 1e-4,
        "默认 7px 在 scale=2（cap_h=56）下应同比变成 14px：{scaled_r}"
    );

    // 字号把胶囊撑高时，圆角也要随实际高度同比放大，否则 20 在大字号气泡上
    // 只会变成四角圆角而不是完整半圆端。
    for (scale, font) in [(0.6, 40.0), (1.0, 40.0), (2.0, 40.0)] {
        let cfg = KeyboardPetSettings {
            bubble_scale: scale,
            bubble_font: font,
            bubble_radius: 20.0,
            ..base.clone()
        };
        let cap_h = super::bubble_cap_h(&cfg);
        let (_, _, _, _, radius) = super::scene::bubble_style_of(&cfg);
        assert!(
            (radius - cap_h * 0.5).abs() < 1e-4,
            "scale={scale} font={font} cap_h={cap_h:.1}：圆角 20 应顶到半高 {:.1}，实得 {radius:.1}",
            cap_h * 0.5
        );
    }

    for scale in [0.6, 1.0, 2.0] {
        let cfg = KeyboardPetSettings {
            bubble_scale: scale,
            bubble_radius: 20.0,
            ..base.clone()
        };
        let cap_h = super::bubble_cap_h(&cfg);
        let (_, _, _, _, radius) = super::scene::bubble_style_of(&cfg);
        assert!(
            (radius - cap_h * 0.5).abs() < 1e-4,
            "scale={scale} cap_h={cap_h:.1}：圆角 20 应顶到半高 {:.1}，实得 {radius:.1}",
            cap_h * 0.5
        );
    }

    let large_font = KeyboardPetSettings {
        bubble_font: 40.0,
        bubble_radius: 40.0,
        ..base
    };
    let cap_h = super::bubble_cap_h(&large_font);
    let (_, _, _, _, radius) = super::scene::bubble_style_of(&large_font);
    assert!(
        (radius - cap_h * 0.5).abs() < 1e-4,
        "字号 40 时圆角上限 40 应仍能顶到半高 {:.1}：{radius:.1}",
        cap_h * 0.5
    );
}

/// 边框设为 0 时不应出现气泡描边指令（`stroke_poly_screen` 自身有 1px 下限，
/// 必须在调用点跳过；否则用户调 0 仍会看到发丝线）。
#[test]
fn bubble_border_zero_skips_stroke_command() {
    use crate::core::draw::{DrawCmd, Paint};
    let mut cfg = bubble_cfg_for(crate::core::config::BubblePlacement::RightVertical);
    cfg.keyboard_pet.bubble_border_width = 0.0;
    let (_, _, dl, _) = bubble_sample_with(cfg.clone());
    // 键盘本体也有描边；用同一画布仅在 border=0 / 1 间对照，隔离气泡描边数的增量。
    let mut one_cfg = cfg;
    one_cfg.keyboard_pet.bubble_border_width = 1.0;
    let (_, _, dl_one, _) = bubble_sample_with(one_cfg);
    let solid_strokes = |list: &DrawList| {
        list.cmds()
            .iter()
            .filter(|c| matches!(c, DrawCmd::Stroke { paint: Paint::Solid(..), .. }))
            .count()
    };
    let zero_strokes = solid_strokes(&dl);
    let one_strokes = solid_strokes(&dl_one);
    assert_eq!(
        one_strokes - zero_strokes,
        3,
        "边框 0 应少画 3 颗气泡的描边：0={zero_strokes} 1={one_strokes}"
    );
    let fill_count = dl
        .cmds()
        .iter()
        .filter(|c| matches!(c, DrawCmd::Fill { paint: Paint::Solid(..), .. }))
        .count();
    assert!(fill_count >= 3, "胶囊底色与文字仍应绘制");
}

/// ★ 气泡"从下往上冒"（2026-12-11 用户口径）：最新键在**最底部**、旧键依次往上。
/// 直接取证真实 draw 的 TextInBox 中心 y：born 越新 y 越大（屏幕 y 向下增长）。
/// 旧版按 push 顺序分配槽位 → 新键排到最上面，与本用例相反。
#[test]
fn bubbles_stack_newest_at_bottom() {
    use crate::core::draw::DrawCmd;
    let mut cfg = enabled_config();
    cfg.virtual_keyboard.layout = "game".into();
    cfg.keyboard_pet.compact_keyboard = false;
    cfg.keyboard_pet.bubble_takeover = true; // 勾接管 → 按键一律冒气泡
    let mut m = KeyboardPetModule::new(&cfg);
    m.set_screen(ScreenRect::new(0, 0, 1400, 1000));
    let tick_at = |ms: f64| Tick {
        raw_ms: ms as f32,
        smooth_ms: ms as f32,
        dt_ms: 1.0,
        elapsed_ms: ms,
    };
    m.tick(&tick_at(100.0), &cfg, &None);
    // 连按三键（a 最旧 → d 最新），间隔 1ms 保证都存活且落在不同槽位。
    for (i, c) in ['a', 's', 'd'].into_iter().enumerate() {
        let ms = 101.0 + i as f64;
        m.tick(
            &tick_at(ms),
            &cfg,
            &Some(InputEvent::KeyDown {
                key: KeyCode::Char(c),
                mods: Default::default(),
                repeated: false,
                time_ms: ms as u64,
            }),
        );
    }
    m.now_ms.set(500.0); // 弹出完成、未淡出
    let mut dl = DrawList::new();
    m.draw(&mut dl, &cfg);
    // 每个文案的文字盒中心 y：pop 均为 1，槽位差 = cap_h×1.3 = 36.4px。
    let center_y_of = |label: &str| -> f32 {
        dl.cmds()
            .iter()
            .find_map(|c| match c {
                DrawCmd::TextInBox { text, rect, .. } if text == label => {
                    Some(rect.y + rect.h / 2.0)
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("{label} 气泡文字应被绘制"))
    };
    let y_oldest = center_y_of("a");
    let y_middle = center_y_of("s");
    let y_newest = center_y_of("d");
    assert!(
        y_newest > y_middle + 10.0 && y_middle > y_oldest + 10.0,
        "新键应在最底部、旧键往上排：a={y_oldest:.1} s={y_middle:.1} d={y_newest:.1}"
    );
}

/// ★ 气泡宽度自适应（2026-12-11 用户口径）：左右留白对任何文案都恒定。
/// 胶囊宽 = 逐字符 advance + 固定留白，不是 char_count×0.62em（后者让 "shift"
/// 这种窄字母串留白远多于 "a"）。用项目统一的 advance 表直接钉口径。
#[test]
fn bubble_width_uses_real_advance_not_char_count() {
    use crate::core::config::KeyboardPetSettings;
    use crate::modules::key_display::layout::text_advance;
    let font = 20.0_f32;
    let cap_h = super::bubble_cap_h(&KeyboardPetSettings::default());
    for label in ["a", "shift", "W", "iiii", "Backspace"] {
        let cap_w = KeyboardPetModule::bubble_cap_width(label, font, cap_h);
        let text_w = text_advance(label, font);
        let pad = (cap_w - text_w) / 2.0;
        assert!(
            (pad - cap_h * 0.35).abs() < 0.01,
            "{label} 左右留白应恒为 cap_h×0.35={:.1}，实得 {pad:.1}",
            cap_h * 0.35
        );
    }
    // 同样的字符数，宽字母 W 的气泡应比窄字母 i 明显宽——这正是自适应要的效果。
    assert!(
        KeyboardPetModule::bubble_cap_width("WW", font, cap_h)
            > KeyboardPetModule::bubble_cap_width("ii", font, cap_h) + font * 0.5
    );
}

/// ★ 胶囊宽随 `cap_h`（整体倍率）而非字号：留白恒为 cap_h×0.7、最小宽 cap_h×1.1；
/// 空格无字体 advance，仍按一个字符宽 font×0.62 计。
#[test]
fn bubble_cap_width_uses_cap_h_for_padding_and_min_width() {
    use crate::modules::key_display::layout::text_advance;
    let font = 20.0_f32;
    let cap_h = 40.0_f32;
    let w = KeyboardPetModule::bubble_cap_width("W", font, cap_h);
    assert!(
        (w - (text_advance("W", font) + cap_h * 0.7)).abs() < 0.01,
        "常规文案 = advance + cap_h×0.7：{w}"
    );
    let narrow = KeyboardPetModule::bubble_cap_width("i", font, cap_h);
    assert!(
        (narrow - cap_h * 1.1).abs() < 0.01,
        "极窄文案应抬到最小宽 cap_h×1.1：{narrow}"
    );
    let space = KeyboardPetModule::bubble_cap_width("␣", font, 28.0);
    assert!(
        (space - (font * 0.62 + 28.0 * 0.7)).abs() < 0.01,
        "空格按 font×0.62 计字宽：{space}"
    );
}

/// ★ 空格 ␣ 自绘几何按字号派生、与字母同量级（2026-12-11 用户口径：空格字偏大）。
/// 旧版按气泡胶囊 w/h 派生（w 含留白、h=字号×1.4）→ 画出来比字母大一圈。
#[test]
fn space_glyph_scales_with_font_not_capsule() {
    let (gw, gh, sw) = KeyboardPetModule::space_glyph_size(20.0, 1.0);
    // 宽 ≈ 一个字母 advance(0.62em=12.4)，高 0.5em=10，笔画 0.09em=1.8。
    assert!((gw - 12.4).abs() < 0.01, "␣ 宽应按字号 0.62em：{gw}");
    assert!((gh - 10.0).abs() < 0.01, "␣ 高应按字号 0.5em：{gh}");
    assert!((sw - 1.8).abs() < 0.01, "␣ 笔画应按字号 0.09em：{sw}");
    // 与字号严格同比（随 pop 缩放），不再受胶囊宽/布局几何影响。
    let (gw2, gh2, sw2) = KeyboardPetModule::space_glyph_size(40.0, 1.0);
    assert!((gw2 - gw * 2.0).abs() < 0.01 && (gh2 - gh * 2.0).abs() < 0.01 && (sw2 - sw * 2.0).abs() < 0.01);
    let (gwp, _, _) = KeyboardPetModule::space_glyph_size(20.0, 0.5);
    assert!((gwp - gw * 0.5).abs() < 0.01, "␣ 应随弹出 pop 缩放");
}

/// ★ 气泡触发二值化（2026-12-15 用户拍板）：勾「气泡接管」= 文字整板隐藏、按键
/// 一律冒气泡；不勾 = 键帽文字总是显示、不冒气泡——旧"字号低于可读线整板隐藏
/// 才冒气泡"的自动判据已删，触发不再依赖绘制倍率（last_paint_scale 已随之删除）。
#[test]
fn bubble_takeover_is_the_only_bubble_trigger() {
    let mut cfg = enabled_config();
    cfg.keyboard_pet.compact_keyboard = false;
    let mut m = KeyboardPetModule::new(&cfg);
    m.set_screen(ScreenRect::new(0, 0, 1400, 1000));
    let t0 = 100.0_f64;
    let tick_at = |ms: f64, dt: f64| Tick {
        raw_ms: ms as f32,
        smooth_ms: ms as f32,
        dt_ms: dt as f32,
        elapsed_ms: ms,
    };
    let key_ev = |c: char, ms: u64| {
        Some(InputEvent::KeyDown {
            key: KeyCode::Char(c),
            mods: Default::default(),
            repeated: false,
            time_ms: ms,
        })
    };
    // 先 tick 一帧让 ensure_skin 载入真实皮肤（带 kb_layout）。
    m.tick(&tick_at(t0, 0.0), &cfg, &None);
    // 不勾：文字总是显示（不看可读线）→ 按键不冒气泡。
    m.tick(&tick_at(t0 + 1.0, 1.0), &cfg, &key_ev('a', 101));
    assert!(
        m.bubbles.borrow().is_empty(),
        "不勾气泡接管时键帽文字总是显示，不冒气泡"
    );
    // 勾选：文字隐藏，按键一律冒气泡。
    cfg.keyboard_pet.bubble_takeover = true;
    m.tick(&tick_at(t0 + 2.0, 1.0), &cfg, &key_ev('a', 102));
    assert_eq!(m.bubbles.borrow().len(), 1, "勾选接管后按键一律冒气泡");
}

/// ★ 键帽大小直控契约（2026-12-11）：`key_size` 直接决定 unit——换布局键帽大小
/// 不变；紧凑样式取 [`COMPACT_BOARD_RATIO`] 倍；超过布局自适应上限被钳制（板不出画布）。
#[test]
fn key_size_directly_controls_unit_with_clamp_and_compact_ratio() {
    // 直控：key_size=40 → unit=40（game 上限 ≈73 不触发）。
    let kb = super::board::PetBoard::load(
        "",
        612.0,
        keyboard::KeyboardPetStyle::builtin(),
        false,
        40.0,
    )
    .expect("game 布局应可载入");
    assert!((kb.unit - 40.0).abs() < 0.01, "unit 应直等于 key_size：{}", kb.unit);
    // 上限钳制：key_size=999 → 钳到布局自适应上限，板不出画布。
    let kb2 = super::board::PetBoard::load(
        "",
        612.0,
        keyboard::KeyboardPetStyle::builtin(),
        false,
        999.0,
    )
    .expect("game 布局应可载入");
    assert!(
        kb2.unit < 999.0 && kb2.width <= 612.0 + 0.5,
        "超上限应钳制且板宽不出画布：unit={} w={}",
        kb2.unit,
        kb2.width
    );
    // 紧凑样式：unit = key_size × 0.23。
    let kb3 = super::board::PetBoard::load(
        "",
        612.0,
        keyboard::KeyboardPetStyle::builtin(),
        true,
        40.0,
    )
    .expect("紧凑布局应可载入");
    assert!(
        (kb3.unit - 40.0 * super::board::COMPACT_BOARD_RATIO).abs() < 0.05,
        "紧凑 unit 应为 0.23 倍：{}",
        kb3.unit
    );
}

/// 按键气泡：紧凑模式下入队，文案取布局图例；超过上限丢弃最旧的。
#[test]
fn compact_bubbles_queue_and_cap() {
    let cfg = Config {
        virtual_keyboard: crate::core::config::VirtualKeyboardSettings {
            enabled: true,
            ..Default::default()
        },
        keyboard_pet: crate::core::config::KeyboardPetSettings {
            enabled: true,
            compact_keyboard: true,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut m = KeyboardPetModule::new(&cfg);
    m.set_screen(ScreenRect::new(0, 0, 1400, 1000));
    let t0 = 100.0_f64;
    m.tick(
        &Tick {
            raw_ms: t0 as f32,
            smooth_ms: t0 as f32,
            dt_ms: 0.0,
            elapsed_ms: t0,
        },
        &cfg,
        &None,
    );
    for i in 0..8u64 {
        let now = t0 + i as f64;
        m.tick(
            &Tick {
                raw_ms: now as f32,
                smooth_ms: now as f32,
                dt_ms: 1.0,
                elapsed_ms: now,
            },
            &cfg,
            &Some(InputEvent::KeyDown {
                key: KeyCode::Char('a'),
                mods: Default::default(),
                repeated: false,
                time_ms: i + 100,
            }),
        );
    }
    let expect = super::config_bubble_max(&cfg.keyboard_pet);
    assert_eq!(expect, 5, "出厂默认同时最多 5 颗气泡");
    let b = m.bubbles.borrow();
    assert_eq!(b.len(), expect, "气泡数量应封顶在配置上限（默认 5）");
    assert!(b.iter().all(|(label, _)| !label.is_empty()), "气泡文案非空");
    drop(b);

    // 把数量调到允许的最大值 10：连按 12 颗只保留最新 10 颗（配置可调的封顶）。
    let mut cfg10 = cfg.clone();
    cfg10.keyboard_pet.bubble_max = 10;
    let mut m10 = KeyboardPetModule::new(&cfg10);
    m10.set_screen(ScreenRect::new(0, 0, 1400, 1000));
    m10.tick(
        &Tick {
            raw_ms: t0 as f32,
            smooth_ms: t0 as f32,
            dt_ms: 0.0,
            elapsed_ms: t0,
        },
        &cfg10,
        &None,
    );
    for i in 0..12u64 {
        let now = t0 + i as f64;
        m10.tick(
            &Tick {
                raw_ms: now as f32,
                smooth_ms: now as f32,
                dt_ms: 1.0,
                elapsed_ms: now,
            },
            &cfg10,
            &Some(InputEvent::KeyDown {
                key: KeyCode::Char('a'),
                mods: Default::default(),
                repeated: false,
                time_ms: i + 100,
            }),
        );
    }
    let b = m10.bubbles.borrow();
    assert_eq!(b.len(), 10, "bubble_max=10 时应允许同时 10 颗气泡");
    assert!(b.iter().all(|(label, _)| !label.is_empty()), "气泡文案非空");
}

/// 按键气泡文案：给人看的短文案，不与 W3C code 混用。
/// ★ 布局权威闭环（2026-12-11 用户口径）：布局**没有**的键不冒气泡——game 布局
/// 没有 Backspace，按它不应有任何气泡（键盘上没画这颗键）；布局内的键冒键帽文本
/// 原文；无文本键（空格/鼠标件）兜底 `␣`/`L`/`R`。
///
/// ★ **跑这些用例前先把机器的 Caps Lock 关掉**：气泡文案按**布局的 shift_text** 走
/// （布局里 `a` 的 `shift_text` 是 `A`），而 Caps Lock 开着时模块会取大写形态 → 气泡
/// 变成 "A"，断言 "a" 就红。**这不是回归**：2026-12-12 有一次门禁红在三条气泡用例上，
/// 根因就是跑测期间机器的 Caps Lock 被打开（其余 2000+ 条全绿）。
#[test]
fn bubbles_skip_keys_not_in_layout() {
    let mut cfg = enabled_config();
    cfg.virtual_keyboard.layout = "game".into();
    cfg.keyboard_pet.compact_keyboard = false;
    cfg.keyboard_pet.bubble_takeover = true; // 勾接管 → 按键一律冒气泡
    let mut m = KeyboardPetModule::new(&cfg);
    m.set_screen(ScreenRect::new(0, 0, 1400, 1000));
    let tick_at = |ms: f64, dt: f64| Tick {
        raw_ms: ms as f32,
        smooth_ms: ms as f32,
        dt_ms: dt as f32,
        elapsed_ms: ms,
    };
    let key_ev = |code: KeyCode, ms: u64| {
        Some(InputEvent::KeyDown {
            key: code,
            mods: Default::default(),
            repeated: false,
            time_ms: ms,
        })
    };
    m.tick(&tick_at(100.0, 0.0), &cfg, &None);
    // 布局内的 a：冒键帽文本原文 "a"。
    m.tick(&tick_at(101.0, 1.0), &cfg, &key_ev(KeyCode::Char('a'), 101));
    assert_eq!(m.bubbles.borrow().len(), 1, "布局内的键应冒气泡");
    assert_eq!(m.bubbles.borrow()[0].0, "a");
    // 布局外的 Backspace（game 布局没有它）：不冒。
    m.bubbles.borrow_mut().clear();
    m.tick(&tick_at(102.0, 1.0), &cfg, &key_ev(KeyCode::Backspace, 102));
    assert!(
        m.bubbles.borrow().is_empty(),
        "布局外的键不冒气泡（键盘上没画这颗键）"
    );
    // 布局内无文本键 Space：兜底 ␣。
    m.tick(&tick_at(103.0, 1.0), &cfg, &key_ev(KeyCode::Space, 103));
    assert_eq!(
        m.bubbles.borrow().last().map(|(l, _)| l.as_str()),
        Some("␣")
    );
    // 布局内鼠标件：兜底 L。
    m.tick(&tick_at(104.0, 1.0), &cfg, &key_ev(KeyCode::MouseLeft, 104));
    assert_eq!(
        m.bubbles.borrow().last().map(|(l, _)| l.as_str()),
        Some("L")
    );
}

/// 紧凑样式默认用密集 60% 布局（60% + 鼠标组），而不是出厂 game 的 14 键。
/// 用户的 `layout` 非空的显式选择不受影响。
#[test]
fn compact_defaults_to_dense_layout() {
    let style = super::keyboard::KeyboardPetStyle::builtin();
    let dense = super::board::PetBoard::load("", 612.0, style.clone(), true, 999.0).expect("紧凑默认布局");
    let plain = super::board::PetBoard::load("", 612.0, style, false, 999.0).expect("完整默认布局");
    // 完整默认 = game（14 键 + 左右鼠标键），紧凑默认 = ansi_60_mouse（60% + 鼠标组）。
    // 两者键数不同、各自能加载；紧凑带鼠标件（鼠标交互的载体）。
    assert_eq!(plain.keys.len(), 14, "完整默认应是随包 game（14 键）");
    assert!(dense.keys.len() > 60,
        "紧凑默认应是 60% + 鼠标组：{} vs {}", dense.keys.len(), plain.keys.len());
    assert!(dense.keys.iter().any(|k| k.role.starts_with("mouse.")),
        "紧凑默认必须含鼠标件");
    // 显式指定时以用户选择为准，不被紧凑默认值覆盖。
    let explicit = super::board::PetBoard::load(
        "ansi_104",
        612.0,
        super::keyboard::KeyboardPetStyle::builtin(),
        true,
        999.0,
    )
    .expect("显式 ansi_104 布局");
    assert_eq!(explicit.keys.len(), 104, "显式布局应尊重用户选择，不被紧凑默认值覆盖");
}


/// ★ 键盘比例（2026-12-09）：只缩放键盘板宽度，不改人物。用户用键鼠混排布局时
/// 鼠标件偏大，调小比例应让整块板（含鼠标件）等比缩小；1.0 仍是出厂宽度。
#[test]
fn keyboard_scale_shrinks_board_without_changing_layout() {
    let style = super::keyboard::KeyboardPetStyle::builtin();
    let full = super::board::PetBoard::load(
        "ansi_60_mouse",
        612.0,
        style.clone(),
        false,
        999.0,
    )
    .expect("ansi_60_mouse 布局应能加载");
    // ansi_60_mouse 自适应上限 ≈24.7（60% 键区+鼠标组横向并排）；small=19.8≈0.8×
    // 上限，不触钳——与 full（999 钳到上限）形成宽度对比。
    let small = super::board::PetBoard::load("ansi_60_mouse", 612.0, style, false, 19.8)
        .expect("键帽大小 19.8（≈0.8 倍上限）的 ansi_60_mouse 应能加载");
    assert!(
        small.width < full.width,
        "调小键帽大小应变窄键盘：19.8={:.1} 999={:.1}",
        small.width,
        full.width
    );
    assert_eq!(small.keys.len(), full.keys.len(), "比例不该改变键数");
}

/// ★ 键鼠混排布局（2026-12-09 桌宠收口后 = `ansi_60_mouse`）：随包必须能加载，
/// 且左右鼠标键都在（左手落鼠标的锚点依赖它）。此前的 kuro 简化布局已删除，
/// 但"有鼠标件的布局能加载"这条判据仍要钉住——它是鼠标交互的载体。
#[test]
fn kuro_layout_loads_with_mouse_buttons() {
    let board = super::board::PetBoard::load(
        "ansi_60_mouse",
        612.0,
        super::keyboard::KeyboardPetStyle::builtin(),
        false,
        999.0,
    )
    .expect("ansi_60_mouse 布局应能加载");
    assert!(board.keys.len() >= 60, "60% 键区 + 鼠标组应至少 60 键，实得 {}", board.keys.len());
    let mouse = board
        .keys
        .iter()
        .filter(|k| k.role.starts_with("mouse.button"))
        .count();
    assert!(mouse >= 2, "必须有左右鼠标键（ansi_60_mouse 还含滚轮/侧键），实得 {mouse}");
    assert!(board.width > 0.0 && board.height > 0.0);
}

/// 最后一颗气泡的 (胶囊底色, 文字色, 边框色, 边框粗细)。
///
/// 气泡是 `draw_parts` 里最后画的东西：字母气泡的指令序 = Fill(胶囊) → Stroke(边框)
/// → TextInBox(文字)，所以「最后一个 Fill / Stroke / TextInBox」就是气泡的三层。
/// 气泡模式下键帽图例整板隐藏，不会混进来。
fn last_bubble_paint(dl: &DrawList) -> (Argb, Argb, Argb, f32) {
    use crate::core::draw::{DrawCmd, Paint};
    let mut fill = None;
    let mut text = None;
    let mut stroke = None;
    for c in dl.cmds() {
        match c {
            DrawCmd::Fill {
                paint: Paint::Solid(color, _),
                ..
            } => fill = Some(*color),
            DrawCmd::Stroke {
                paint: Paint::Solid(color, _),
                width,
                ..
            } => stroke = Some((*color, *width)),
            DrawCmd::TextInBox { color, .. } => text = Some(*color),
            _ => {}
        }
    }
    let (border, width) = stroke.expect("气泡边框描边应被绘制");
    (
        fill.expect("气泡胶囊填充应被绘制"),
        text.expect("气泡文字应被绘制"),
        border,
        width,
    )
}

fn argb(s: &str) -> Argb {
    Argb::parse_hex(s).expect("测试色值应合法")
}

/// ★ 全局独立气泡样式（2026-12-22 用户拍板）：气泡不再取键盘风格 `key.idle`
/// 的三色。把键帽 idle 三色覆盖成显眼色，气泡仍必须是固定的内建默认三色。
#[test]
fn bubble_style_is_global_and_ignores_keyboard_style() {
    use crate::core::config::ParamValue;
    use std::collections::BTreeMap;
    let mut cfg = bubble_cfg_for(crate::core::config::BubblePlacement::RightVertical);
    cfg.virtual_keyboard.style_overrides.insert(
        "curseen_default".into(),
        BTreeMap::from([
            (
                "roles.key.idle.fill".into(),
                ParamValue::Color("#1234567F".into()),
            ),
            (
                "roles.key.idle.text".into(),
                ParamValue::Color("#654321AA".into()),
            ),
            (
                "roles.key.idle.border".into(),
                ParamValue::Color("#0F0E0DFF".into()),
            ),
        ]),
    );
    let (_, _, dl, _) = bubble_sample_with(cfg);
    let (fill, text, border, width) = last_bubble_paint(&dl);
    assert_eq!(fill, argb("#000000BF"), "底色应恒为内建默认，不随键盘风格");
    assert_eq!(text, argb("#FFFF00FF"), "文字色应恒为内建默认，不随键盘风格");
    assert_eq!(border, argb("#00FFFFBF"), "边框色应恒为内建默认，不随键盘风格");
    assert!((width - 1.0).abs() < 1e-4, "出厂边框 1px：{width}");
}

/// ★ 坏色串兜底：三个气泡色都不可解析时回落固定内建默认（不是透明、也不是
/// 键盘风格色）。这里每帧都会跑，所以只是静默回落，不按帧刷 WARN。
#[test]
fn bubble_bad_color_strings_fall_back_to_fixed_defaults() {
    use crate::core::config::ParamValue;
    use std::collections::BTreeMap;
    let mut cfg = bubble_cfg_for(crate::core::config::BubblePlacement::RightVertical);
    cfg.keyboard_pet.bubble_fill = "not-a-color".into();
    cfg.keyboard_pet.bubble_text = String::new();
    cfg.keyboard_pet.bubble_border = "#GGGGGG".into();
    cfg.virtual_keyboard.style_overrides.insert(
        "curseen_default".into(),
        BTreeMap::from([(
            "roles.key.idle.fill".into(),
            ParamValue::Color("#1234567F".into()),
        )]),
    );
    let (_, _, dl, _) = bubble_sample_with(cfg);
    let (fill, text, border, _) = last_bubble_paint(&dl);
    assert_eq!(fill, argb("#000000BF"), "坏底色应回落内建默认");
    assert_eq!(text, argb("#FFFF00FF"), "坏文字色应回落内建默认");
    assert_eq!(border, argb("#00FFFFBF"), "坏边框色应回落内建默认");
}

/// ★ 颜色自带 alpha × 动画淡出 alpha（2026-12-12 修复口径）：气泡样式的 alpha
/// 参与合成，不被动画 alpha 覆盖成全不透明，也不反过来吞掉动画淡出。
#[test]
fn bubble_color_alpha_multiplies_animation_alpha() {
    let mut cfg = bubble_cfg_for(crate::core::config::BubblePlacement::RightVertical);
    cfg.keyboard_pet.bubble_fill = "#11223380".into();
    let (cfg, m, dl, _) = bubble_sample_with(cfg);
    let (fill, _, _, _) = last_bubble_paint(&dl);
    assert_eq!(
        (fill.r(), fill.g(), fill.b()),
        (0x11, 0x22, 0x33),
        "配置底色应生效"
    );
    assert_eq!(fill.a(), 0x80, "动画 alpha = 1 时保持颜色自身 alpha");
    // 末段淡出：now=4401 时 t≈0.86 → 动画 alpha≈0.5。
    m.now_ms.set(4401.0);
    let mut dl2 = DrawList::new();
    m.draw(&mut dl2, &cfg);
    let (fill2, _, _, _) = last_bubble_paint(&dl2);
    assert!(
        (i32::from(fill2.a()) - 0x40).abs() <= 1,
        "0x80 × 0.5 应约为 0x40，实得 {:#04X}",
        fill2.a()
    );
}

/// ★ 气泡寿命：出厂默认 5000ms（用户口径 5 秒），高级设置可配、不进 UI。
/// 钉死 config 读取与回落（0/负数用默认）。
#[test]
fn bubble_life_is_configurable_defaults_to_5000() {
    use crate::core::config::KeyboardPetSettings;
    // 出厂默认 = 5000
    let d = KeyboardPetSettings::default();
    assert_eq!(d.bubble_life_ms, 5_000.0, "气泡寿命出厂默认应为 5000ms");
    // serde 缺字段也回落 5000（高级设置可能不在老 config 里）
    let parsed: KeyboardPetSettings = serde_json::from_str("{}").unwrap();
    assert_eq!(parsed.bubble_life_ms, 5_000.0, "老配置缺字段应回落 5000ms");
    // 显式配置被采用
    let parsed2: KeyboardPetSettings = serde_json::from_str(r#"{"bubble_life_ms":8000}"#).unwrap();
    assert_eq!(parsed2.bubble_life_ms, 8_000.0, "显式寿命应生效");
    // 辅助函数对非法值回落到默认
    let c = KeyboardPetSettings {
        bubble_life_ms: 0.0,
        ..Default::default()
    };
    assert_eq!(super::config_bubble_life(&c), 5_000.0, "0 应回落默认");
    let c = KeyboardPetSettings {
        bubble_life_ms: 9_000.0,
        ..Default::default()
    };
    assert_eq!(super::config_bubble_life(&c), 9_000.0, "正常值应采用");
}

/// ★ 气泡数量（2026-12-20 用户口径）：出厂默认 5，允许最多 10（1~10）；手改越界钳到端点；
/// 气泡列预留高度（live_env / content_bounds 的上沿）随数量增长。
#[test]
fn bubble_count_defaults_to_5_caps_at_10_and_scales_stack_height() {
    use crate::core::config::KeyboardPetSettings;
    let d = KeyboardPetSettings::default();
    assert_eq!(d.bubble_max, 5, "气泡数量出厂默认应为 5");
    let parsed: KeyboardPetSettings = serde_json::from_str("{}").expect("空对象可读");
    assert_eq!(parsed.bubble_max, 5, "老配置缺字段应回落 5");
    let parsed10: KeyboardPetSettings =
        serde_json::from_str(r#"{"bubble_max":10}"#).expect("10 可读");
    assert_eq!(parsed10.bubble_max, 10, "显式 10 应生效（允许上限）");
    for (raw, expected) in [(0u32, 1usize), (1, 1), (5, 5), (10, 10), (11, 10), (99, 10)] {
        let c = KeyboardPetSettings {
            bubble_max: raw,
            ..Default::default()
        };
        assert_eq!(
            super::config_bubble_max(&c),
            expected,
            "bubble_max={raw} 运行时钳到 {expected}"
        );
    }
    // 上沿预留高度随数量增长：10 颗 > 5 颗 > 1 颗，步长 = 每槽间隔（cap_h×1.3）。
    let height = |n: u32| {
        super::bubble_stack_height(&KeyboardPetSettings {
            bubble_max: n,
            ..Default::default()
        })
    };
    let (h1, h5, h10) = (height(1), height(5), height(10));
    assert!(h1 < h5 && h5 < h10, "气泡列预留高度应随数量增长：{h1} {h5} {h10}");
    let step = super::bubble_cap_h(&KeyboardPetSettings::default()) * 1.3;
    assert!(
        ((h5 - h1) - 4.0 * step).abs() < 0.01,
        "5 颗应比 1 颗多 4 个槽：{}",
        h5 - h1
    );
    assert!(
        ((h10 - h5) - 5.0 * step).abs() < 0.01,
        "10 颗应比 5 颗多 5 个槽：{}",
        h10 - h5
    );
}

/// ★ 鼠标件跟随风格的 mouse 组（2026-12-15 用户报"鼠标选项失效"）：机身/鼠标键/
/// 指示器沿前缀链取 roles.mouse 声明色，键帽仍读 key 组——两组互不串色。
#[test]
fn mouse_pieces_follow_style_mouse_role() {
    use crate::core::draw::{DrawCmd, Paint};
    use crate::core::geometry::{Point, Rect};
    use std::collections::HashMap;
    let style = keyboard::KeyboardPetStyle::from_json(serde_json::json!({
        "gap_u": 0.0,
        "roles": {
            "key": { "idle": { "fill": "#010203FF" } },
            "mouse": { "idle": { "fill": "#0A0B0CFF" } }
        }
    }));
    let board = PetBoard::load("game", 612.0, style, false, 40.0).expect("game 布局应可载入");
    // 模拟真实窗口映射（与图例测试同款）：dest ≈ 717px 宽。
    let dz = 717.0f32;
    let dest = Rect::new(0.0, 0.0, dz, board.height * dz / 612.0);
    let mut dl = DrawList::new();
    let caches = super::paint::PaintCaches::default();
    {
        let mut p = super::paint::Painter::new(
            &mut dl,
            dest,
            (612.0, board.height),
            crate::modules::virtual_keyboard::projection::View::ZERO,
            &caches,
        );
        board.draw(
            &mut p,
            Point::new(0.0, 0.0),
            &HashMap::new(),
            false,
            (0.0, 0.0),
            (0.0, 0.0),
            true,
            false,
        );
    }
    let has_fill = |rgb: (u8, u8, u8)| {
        dl.cmds().iter().any(|c| {
            matches!(
                c,
                DrawCmd::Fill {
                    paint: Paint::Solid(color, _),
                    ..
                } if (color.r(), color.g(), color.b()) == rgb
            )
        })
    };
    assert!(has_fill((0x0A, 0x0B, 0x0C)), "鼠标件应画 mouse 组底色");
    assert!(has_fill((0x01, 0x02, 0x03)), "键帽应画 key 组底色");
}

/// ★ 鼠标活动范围约束（2026-12-15 用户截图实测）：键区与鼠标件水平相邻的布局里，
/// ±16px 的鼠标位移会压到键帽上。`clamp_mouse_shift` 按键帽/鼠标两组静止 bbox 的
/// 分离关系钳制：朝缝方向最多贴到 2px 缝边、远离自由、钳制后的位置与键帽 bbox
/// （外扩 2px）不相交。夹具用键帽大小 18（缝 ∝ unit，要构造出"缝 < 16px 位移"）。
#[test]
fn mouse_shift_is_clamped_to_never_overlap_keys() {
    let kb = PetBoard::load(
        "",
        612.0,
        keyboard::KeyboardPetStyle::builtin(),
        false,
        18.0,
    )
    .expect("game 布局应可载入");
    let m = kb.mouse_home.expect("game 布局有鼠标整组");
    let k = kb.keys_home.expect("game 布局有键帽");
    assert!(
        m.x >= k.x + k.w,
        "game 布局鼠标整组应在键区右侧（钳制的目标场景）：mouse={m:?} keys={k:?}"
    );
    const PAD: f32 = 2.0;
    let gap = m.x - (k.x + k.w);
    assert!(
        gap > 0.0 && gap < 16.0,
        "夹具应构造出「键鼠缝小于位移幅度」的场景（键帽大小 18 → 缝 {gap:.1}px）"
    );
    let overlaps = |dx: f32, dy: f32| {
        let (mx, my) = (m.x + dx, m.y + dy);
        mx < k.x + k.w + PAD && k.x - PAD < mx + m.w && my < k.y + k.h + PAD && k.y - PAD < my + m.h
    };
    // 满幅朝键区推（向左）+ 纵向满幅：钳制后不得压键。
    let (dx, dy) = kb.clamp_mouse_shift(-16.0, 16.0);
    assert!(!overlaps(dx, dy), "钳制后不得压键：dx={dx} dy={dy}");
    // 纵向与键区同高（game 如此）：水平必须被钳到缝边、纵向自由。
    if m.y < k.y + k.h && k.y < m.y + m.h {
        assert!(
            (dx - (PAD - gap)).abs() < 0.01,
            "向左位移应恰好钳到缝边：dx={dx} gap={gap}"
        );
        assert!((dy - 16.0).abs() < 0.01, "水平分离时纵向位移自由：dy={dy}");
    }
    // 远离键区（向右）不受约束。
    assert_eq!(
        kb.clamp_mouse_shift(16.0, 0.0),
        (16.0, 0.0),
        "远离键区的位移自由（鼠标件本就待在内衬里）"
    );
}

/// ★ 2026-12-16 用户报：桌宠的滚轮与侧键失效。与虚拟键盘同口径：侧键走 MouseDown/Up
/// （高亮 + 落键手），滚轮走 MouseWheel 脉冲（50ms 高亮、不驱动手）；键名与布局一致。
#[test]
fn mouse_side_buttons_and_wheel_highlight_like_virtual_keyboard() {
    let mut cfg = mouse_config();
    cfg.keyboard_pet.skin = "test-mouse-side".into();
    let mut m = KeyboardPetModule::new(&cfg);
    m.set_screen(ScreenRect::new(0, 0, 1000, 800));
    m.skin = Some(hand_skin());
    m.skin_id = "test-mouse-side".into();
    let t = Tick {
        raw_ms: 1000.0,
        smooth_ms: 1000.0,
        dt_ms: 16.0,
        elapsed_ms: 1000.0,
    };
    let pressed_color = super::super::board::UNIFIED_PRESSED;
    let pressed_fill = |m: &KeyboardPetModule| {
        let mut dl = DrawList::new();
        m.draw(&mut dl, &cfg);
        fill_centroid(&dl, pressed_color).is_some()
    };
    // 侧键（X1）：与虚拟键盘 mouse_code 同口径进 held + 落键手。
    m.tick(
        &t,
        &cfg,
        &Some(InputEvent::MouseDown {
            button: crate::core::events::MouseButton::X1,
            x: 0,
            y: 0,
            time_ms: 0,
        }),
    );
    assert!(m.held.contains_key("MouseX1"), "侧键按下应进 held 并以 MouseX1 高亮");
    assert!(
        m.hand_key
            .borrow()
            .iter()
            .any(|k| k.as_deref() == Some("MouseX1")),
        "侧键按下应有落键手：{:?}",
        m.hand_key.borrow()
    );
    m.action.set(KeyboardPetAction::Type);
    assert!(pressed_fill(&m), "侧键按下应画按下高亮");
    m.tick(
        &t,
        &cfg,
        &Some(InputEvent::MouseUp {
            button: crate::core::events::MouseButton::X1,
            x: 0,
            y: 0,
            time_ms: 0,
        }),
    );
    assert!(!m.held.contains_key("MouseX1"), "侧键抬起应移出 held");
    assert!(
        !m.hand_key_down.get().iter().any(|d| *d),
        "侧键抬起应释放落键手 down"
    );
    // 滚轮：脉冲高亮 50ms，不分配落键手。
    m.tick(
        &t,
        &cfg,
        &Some(InputEvent::MouseWheel {
            delta: 120,
            horizontal: false,
            x: 0,
            y: 0,
            time_ms: 0,
        }),
    );
    assert!(
        m.held.contains_key("WheelUp"),
        "上滚应脉冲点亮 WheelUp（与虚拟键盘一致）"
    );
    assert!(
        !m.hand_key
            .borrow()
            .iter()
            .any(|k| k.as_deref() == Some("WheelUp")),
        "滚轮只亮键帽，不分配落键手"
    );
    m.action.set(KeyboardPetAction::Type);
    assert!(pressed_fill(&m), "滚动时应画 WheelUp 按下高亮");
    let t2 = Tick {
        raw_ms: 1060.0,
        smooth_ms: 1060.0,
        dt_ms: 16.0,
        elapsed_ms: 1060.0,
    };
    m.tick(&t2, &cfg, &None);
    assert!(
        !m.held.contains_key("WheelUp"),
        "滚轮脉冲 50ms 后应自动收走（无抬起事件）"
    );
}

/// 帧门滚轮武装判据：桌宠布局含滚轮键帽（ansi_60_mouse）才要回滚轮事件；
/// 纯键盘布局（game 无滚轮件）不武装，避免"每滚一格唤醒一帧"的空开销。
#[test]
fn wants_wheel_follows_layout_wheel_keys() {
    let cfg = enabled_config();
    let mut m = KeyboardPetModule::new(&cfg);
    assert!(!m.wants_wheel(), "未加载皮肤时不应要求滚轮事件");
    let mut with_mouse = hand_skin();
    with_mouse.kb_layout = Some(PetBoard::load(
        "ansi_60_mouse",
        612.0,
        super::super::keyboard::KeyboardPetStyle::builtin(),
        false,
        999.0,
    )
    .expect("ansi_60_mouse"));
    m.skin = Some(with_mouse);
    assert!(m.wants_wheel(), "ansi_60_mouse 含滚轮键帽，应要求滚轮事件");
    let mut plain = hand_skin();
    plain.kb_layout = Some(PetBoard::load(
        "game",
        612.0,
        super::super::keyboard::KeyboardPetStyle::builtin(),
        false,
        999.0,
    )
    .expect("game"));
    m.skin = Some(plain);
    assert!(!m.wants_wheel(), "game 布局无滚轮键帽，不该武装滚轮门");
}

/// ★ 桌布渐变平滑度（2026-12-16 用户反馈"阶梯感 + 上下发光少"）：
/// 连续 SDF 位图沿横向/纵向 alpha 单调递增、相邻像素无跳变，上下边缘留足发光带。
#[test]
fn deskmat_glow_bitmap_is_smooth_and_glows_vertically() {
    let color = Argb::parse_hex("#123456FF").expect("色值合法");
    // band 由调用点按留白给定（见 `paint::deskmat_glow_bitmap` 文档）：这里对应
    // 板宽 267 的 5% 留白 ≈ 13.4，取 0.9 倍 ≈ 12。
    let bmp = super::super::paint::deskmat_glow_bitmap(294.0, 154.0, 18.0, color, 12.0);
    assert!(bmp.w >= 64 && bmp.h >= 24, "柔光位图尺寸应有效");
    let alpha = |x: u32, y: u32| bmp.rgba[((y * bmp.w + x) * 4 + 3) as usize];
    let cx = bmp.w / 2;
    let cy = bmp.h / 2;
    let peak = alpha(cx, cy);
    assert!(peak > 100, "中心应有足够不透明度：{peak}");
    // ★ 实心段判据（用户报"桌布变淡"）：键盘板外缘（离布边一个留白 ≈13.4px）必须
    // **已达峰值**。旧口径 band 按位图短边反推（=30.8）时这里只有约 44% 峰值——
    // 可见的一圈全在衰减带里，整块垫子永远淡。
    let board_edge = (13.4 / 294.0 * bmp.w as f32) as u32;
    assert_eq!(
        alpha(board_edge, cy),
        peak,
        "板外缘应已达满 alpha，否则可见圈全在衰减带内（x={board_edge}）"
    );
    assert_eq!(alpha(0, 0), 0, "圆角外缘应全透明");
    // 中心到边缘单调递减；相邻像素差受**梯度上界**约束。上界随 `band` 走：带越窄斜率
    // 越陡是设计意图（实心段要靠留白内完成），"抓阶梯"的牙齿在下面 `seen.len()` 那一条。
    let texel = 294.0 / bmp.w as f32;
    let limit = (f32::from(peak) * texel * 1.5 / 12.0).ceil() as u32;
    let mut seen = std::collections::HashSet::new();
    for x in 1..=cx {
        let (a, b) = (alpha(x - 1, cy), alpha(x, cy));
        assert!(
            i32::from(b) + 1 >= i32::from(a),
            "横向 alpha 应单调：x={x} {a}->{b}"
        );
        assert!(
            u32::from(a.abs_diff(b)) <= limit,
            "横向出现跳变：x={x} {a}->{b}"
        );
        seen.insert(b);
    }
    for y in 1..=cy {
        let (a, b) = (alpha(cx, y - 1), alpha(cx, y));
        assert!(
            i32::from(b) + 1 >= i32::from(a),
            "纵向 alpha 应单调：y={y} {a}->{b}"
        );
        assert!(
            u32::from(a.abs_diff(b)) <= limit,
            "纵向出现跳变：y={y} {a}->{b}"
        );
        seen.insert(b);
    }
    // 连续色阶判据要跟着**带宽**走：band=12 时整条衰减带只有约 10 个纹素，
    // 再要求"≥24 档"就是在考一个物理上不可能的事。真正要钉住的是"带被铺满"——
    // 硬边（2~3 档）或粗叠层都会当场红；带宽变大时这条判据自动变严。
    let ramp_texels = (12.0 / texel).floor() as usize;
    assert!(
        seen.len() + 2 >= ramp_texels,
        "渐变应铺满整条衰减带（不是硬边或粗叠层）：带宽约 {ramp_texels} 格，实得 {} 档",
        seen.len()
    );
    // 纵向发光带不能太薄：距顶 12% 高度处已有明显辉光。
    let top_glow = alpha(cx, (bmp.h * 12 / 100).max(1));
    assert!(
        i32::from(top_glow) * 4 > i32::from(peak),
        "上下发光太弱：距顶 12% 高度 alpha={top_glow}，中心 {peak}"
    );
    let i = ((cy * bmp.w + cx) * 4) as usize;
    assert_eq!(
        (bmp.rgba[i], bmp.rgba[i + 1], bmp.rgba[i + 2]),
        (0x12, 0x34, 0x56),
        "柔光位图 RGB 应为配置色"
    );
}

// ── 气泡位置三档（2026-12-20 定稿：只提供 右侧竖排 / 左侧竖排 / 下方横排；不放上方）──

/// 位置枚举：出厂右侧竖排；三档往返；未知/缺省回落默认（不让坏值拖垮配置）。
#[test]
fn bubble_placement_serde_defaults_and_roundtrips() {
    use crate::core::config::{BubblePlacement, KeyboardPetSettings};
    assert_eq!(
        KeyboardPetSettings::default().bubble_placement,
        BubblePlacement::RightVertical,
        "出厂默认右侧竖排（现状）"
    );
    assert_eq!(
        BubblePlacement::ALL,
        [
            BubblePlacement::RightVertical,
            BubblePlacement::LeftVertical,
            BubblePlacement::BottomHorizontal
        ],
        "只提供右/左/下三档，不提供上方"
    );
    for (idx, p) in BubblePlacement::ALL.into_iter().enumerate() {
        assert_eq!(p.index(), idx);
        assert_eq!(BubblePlacement::from_index(idx), p);
        let s = serde_json::to_string(&p).expect("序列化");
        let back: BubblePlacement = serde_json::from_str(&s).expect("反序列化");
        assert_eq!(back, p, "{s} 往返");
    }
    let parse = |raw: &str| serde_json::from_str::<BubblePlacement>(raw).expect("应可读");
    assert_eq!(parse(r#""right_vertical""#), BubblePlacement::RightVertical);
    assert_eq!(parse(r#""left_vertical""#), BubblePlacement::LeftVertical);
    assert_eq!(parse(r#""bottom_horizontal""#), BubblePlacement::BottomHorizontal);
    // 认不出的值（例如设想过的上方）回落默认，不让异常值破坏整份配置。
    assert_eq!(parse(r#""top_horizontal""#), BubblePlacement::RightVertical);
    assert_eq!(parse(r#""bogus""#), BubblePlacement::RightVertical);
    assert_eq!(BubblePlacement::from_index(99), BubblePlacement::RightVertical);
    let missing: KeyboardPetSettings = serde_json::from_str("{}").expect("缺字段可读");
    assert_eq!(missing.bubble_placement, BubblePlacement::RightVertical);
}

/// 气泡带几何：出厂（倍率1、字号20）→ 胶囊高28、间距9.8、带高47.6；
/// 字号 40 时胶囊高只被防裁字下限抬到 46（带高78.2），倍率 2.0 才到 56（带高95.2）；
/// 只有真的会冒泡的模式（接管键帽文字 / 紧凑样式）才启用下方气泡带。
#[test]
fn bubble_band_metrics_follow_font_and_enabled_state() {
    use crate::core::config::KeyboardPetSettings;
    let d = KeyboardPetSettings::default();
    assert!(!super::bubbles_enabled(&d), "默认不接管、不紧凑 → 不会冒泡");
    let mut takeover = d.clone();
    takeover.bubble_takeover = true;
    assert!(super::bubbles_enabled(&takeover));
    let mut compact = d.clone();
    compact.compact_keyboard = true;
    assert!(super::bubbles_enabled(&compact));
    let cap = super::bubble_cap_h(&d);
    assert!((cap - 28.0).abs() < 1e-4, "默认字号20 → 胶囊高28，实得 {cap}");
    let gap = super::bubble_row_gap(&d);
    assert!((gap - 9.8).abs() < 1e-3, "间距=0.35×胶囊高=9.8，实得 {gap}");
    let row = super::bubble_row_height(&d);
    assert!(
        (row - 47.6).abs() < 1e-3,
        "默认下方横排气泡带高=间距+胶囊高+安全余量=47.6，实得 {row}"
    );
    let mut big = d.clone();
    big.bubble_font = 40.0;
    assert!(
        (super::bubble_cap_h(&big) - 46.0).abs() < 1e-3,
        "字号40 只抬到防裁字下限 46，实得 {}",
        super::bubble_cap_h(&big)
    );
    assert!(
        (super::bubble_row_height(&big) - 78.2).abs() < 1e-3,
        "字号40 → 带高78.2，实得 {}",
        super::bubble_row_height(&big)
    );
    assert!(super::bubble_row_height(&big) > row, "字号越大预留带越高");
}

fn bubble_cfg_for(placement: crate::core::config::BubblePlacement) -> Config {
    let mut cfg = enabled_config();
    cfg.virtual_keyboard.layout = "game".into();
    cfg.keyboard_pet.compact_keyboard = false;
    cfg.keyboard_pet.bubble_takeover = true; // 勾接管 → 按键一律冒气泡
    cfg.keyboard_pet.bubble_placement = placement;
    // 出厂桌布已改为透明；下方横排的停靠线依赖桌布外沿，这里显式打开。
    cfg.keyboard_pet.deskmat_enabled = true;
    if cfg.keyboard_pet.deskmat_fill.trim().is_empty() {
        cfg.keyboard_pet.deskmat_fill =
            crate::core::config::KEYBOARD_PET_DESKMAT_FILL_DEFAULT.to_string();
    }
    cfg
}

fn bubble_text_centers(dl: &DrawList, labels: &[&str]) -> Vec<(f32, f32)> {
    use crate::core::draw::DrawCmd;
    labels
        .iter()
        .map(|label| {
            dl.cmds()
                .iter()
                .find_map(|c| match c {
                    DrawCmd::TextInBox { text, rect, .. } if text == label => {
                        Some((rect.x + rect.w / 2.0, rect.y + rect.h / 2.0))
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("{label} 气泡文字应被绘制"))
        })
        .collect()
}

/// 真实 draw 取样：接管模式下连按 a / s / d 三键（a 最旧 → d 最新），
/// 返回配置、模块、DrawList 与三颗气泡文字的中心（顺序 a,s,d）。
fn bubble_sample(
    placement: crate::core::config::BubblePlacement,
) -> (Config, KeyboardPetModule, DrawList, Vec<(f32, f32)>) {
    bubble_sample_with(bubble_cfg_for(placement))
}

/// 同上，但由调用方给完整配置（3D 视角等）。
fn bubble_sample_with(cfg: Config) -> (Config, KeyboardPetModule, DrawList, Vec<(f32, f32)>) {
    let mut m = KeyboardPetModule::new(&cfg);
    m.set_screen(ScreenRect::new(0, 0, 1400, 1000));
    let tick_at = |ms: f64| Tick {
        raw_ms: ms as f32,
        smooth_ms: ms as f32,
        dt_ms: 1.0,
        elapsed_ms: ms,
    };
    m.tick(&tick_at(100.0), &cfg, &None);
    for (i, c) in ['a', 's', 'd'].into_iter().enumerate() {
        let ms = 101.0 + i as f64;
        m.tick(
            &tick_at(ms),
            &cfg,
            &Some(InputEvent::KeyDown {
                key: KeyCode::Char(c),
                mods: Default::default(),
                repeated: false,
                time_ms: ms as u64,
            }),
        );
    }
    m.now_ms.set(1500.0); // 年龄≈1.4s：弹出完成(pop=1)、未淡出(alpha=1)
    let mut dl = DrawList::new();
    m.draw(&mut dl, &cfg);
    let centers = bubble_text_centers(&dl, &["a", "s", "d"]);
    (cfg, m, dl, centers)
}

/// 同上，但开一个非零 3D 视角（键盘在 3D 路径下会先做 180° 预旋转）。
fn bubble_sample_3d(
    placement: crate::core::config::BubblePlacement,
    rx: f32,
    ry: f32,
) -> (Config, KeyboardPetModule, DrawList, Vec<(f32, f32)>) {
    let mut cfg = bubble_cfg_for(placement);
    cfg.virtual_keyboard.view_rot_x = rx;
    cfg.virtual_keyboard.view_rot_y = ry;
    bubble_sample_with(cfg)
}

/// ★ M1（3D 竖排锚点）：右/左竖排必须共用同一条**投影后的视觉底边**作槽位基线。
///
/// 180° 预旋转绕键盘中心，矩形角点集合不变 ⇒ 只比较左右气泡的 max/min x 区分不了
/// 新旧（旧实现的单侧边恰好含全局极值）。旧实现真正的错在 **y**：槽位基线取"该侧边
/// 两点投影的最大 y"，右列取到的是右缘底角，而视觉底边是另一角（透视下更低）。
/// 判据：同一视角下右/左两列最新气泡的中心 y 必须一致。
#[test]
fn bubble_vertical_columns_share_projected_visual_bottom_under_3d_view() {
    use crate::core::config::BubblePlacement;
    use crate::modules::virtual_keyboard::projection::{Projection, View};
    let (rx, ry) = (20.0, 45.0);
    let (cfg_r, m_r, _, c_r) = bubble_sample_3d(BubblePlacement::RightVertical, rx, ry);
    let (cfg_l, m_l, _, c_l) = bubble_sample_3d(BubblePlacement::LeftVertical, rx, ry);

    // 独立投影键盘四角（带键盘自身 180° 预旋转）求视觉底边。
    let visual_bottom = |cfg: &Config, m: &KeyboardPetModule| -> f32 {
        let dest = m.dest_rect(cfg);
        let skin = m.skin.as_ref().expect("皮肤");
        let kb = skin.kb_layout.as_ref().expect("键盘板");
        let scene = (skin.scene.0 as f32, skin.scene.1 as f32);
        let kb_x = (scene.0 - kb.width) / 2.0;
        let kb_y = scene.1 - kb.height - super::KB_BOTTOM_PAD;
        let proj = Projection::fit(
            View {
                rot_x: rx,
                rot_y: ry,
                rot_z: 0.0,
            },
            scene,
            dest,
        )
        .with_pre(180.0, (scene.0 / 2.0, kb_y + kb.height / 2.0));
        [
            (kb_x, kb_y),
            (kb_x + kb.width, kb_y),
            (kb_x + kb.width, kb_y + kb.height),
            (kb_x, kb_y + kb.height),
        ]
        .iter()
        .map(|&(x, y)| proj.project(x, y).y)
        .fold(f32::NEG_INFINITY, f32::max)
    };

    let cap_h = super::bubble_cap_h(&cfg_r.keyboard_pet);
    let (newest_r, newest_l) = (c_r[2].1, c_l[2].1);
    assert!(
        (newest_r - newest_l).abs() < 1.0,
        "右/左竖排的槽位基线必须一致（同一条视觉底边）：right={newest_r} left={newest_l}"
    );
    for (side, y, cfg, m) in [
        ("右", newest_r, &cfg_r, &m_r),
        ("左", newest_l, &cfg_l, &m_l),
    ] {
        let bottom = visual_bottom(cfg, m);
        assert!(
            y > bottom - cap_h * 1.5,
            "{side}列最新气泡应贴着视觉底边 {bottom:.1} 往上排，实得 y={y}"
        );
    }
}

/// ★ M1（3D 下方锚点）：横排气泡的停靠线必须取**投影后的视觉底边**，不是未翻转
/// 底边两点的投影。这里独立按同一视角 + 180° 预旋转投影桌布四角取最大 y 作期望；
/// 旧实现翻转后那两点落在视觉顶边，气泡会压到桌布上（偏离即红）。
#[test]
fn bottom_bubbles_dock_at_projected_visual_bottom_under_3d_view() {
    use crate::core::config::BubblePlacement;
    use crate::modules::virtual_keyboard::projection::{Projection, View};
    let (rx, ry) = (20.0, 45.0);
    let (cfg, m, _, centers) = bubble_sample_3d(BubblePlacement::BottomHorizontal, rx, ry);
    let dest = m.dest_rect(&cfg);
    let skin = m.skin.as_ref().expect("皮肤");
    let kb = skin.kb_layout.as_ref().expect("键盘板");
    let scene = (skin.scene.0 as f32, skin.scene.1 as f32);
    let kb_x = (scene.0 - kb.width) / 2.0;
    let kb_y = scene.1 - kb.height - super::KB_BOTTOM_PAD;
    let extra = kb.width.min(kb.height) * 0.05;
    let proj = Projection::fit(
        View {
            rot_x: rx,
            rot_y: ry,
            rot_z: 0.0,
        },
        scene,
        dest,
    )
    .with_pre(180.0, (scene.0 / 2.0, kb_y + kb.height / 2.0));
    let visual_bottom = [
        (kb_x - extra, kb_y - extra),
        (kb_x + kb.width + extra, kb_y - extra),
        (kb_x + kb.width + extra, kb_y + kb.height + extra),
        (kb_x - extra, kb_y + kb.height + extra),
    ]
    .iter()
    .map(|&(x, y)| proj.project(x, y).y)
    .fold(f32::NEG_INFINITY, f32::max);
    let cap_h = super::bubble_cap_h(&cfg.keyboard_pet);
    let expected_cy = visual_bottom + super::bubble_row_gap(&cfg.keyboard_pet) + cap_h * 0.5;
    let jitter_max = cap_h * 0.7 * 0.35 * 0.5;
    for (i, (_, y)) in centers.iter().enumerate() {
        assert!(
            *y > visual_bottom,
            "第{i}颗气泡必须落在视觉底边 {visual_bottom:.1} 之下，实得 y={y}"
        );
        assert!(
            (*y - expected_cy).abs() <= jitter_max + 0.05,
            "第{i}颗气泡应停在视觉底边外的横排带中心 {expected_cy:.1}（±{jitter_max:.1}），实得 y={y}"
        );
    }
}

/// ★ 左/右竖排：右为现状默认，左为其镜像（贴键盘/桌布左缘外侧）；
/// 两档都是"最新在最底、旧键往上排"，y 坐标一致，x 各在键盘相应一侧之外。
#[test]
fn bubble_placement_right_and_left_are_mirrored_vertical_columns() {
    use crate::core::config::BubblePlacement;
    let (cfg_r, m_r, _, c_r) = bubble_sample(BubblePlacement::RightVertical);
    let (cfg_l, m_l, _, c_l) = bubble_sample(BubblePlacement::LeftVertical);
    let edges = |m: &KeyboardPetModule, cfg: &Config| -> (f32, f32) {
        let dest = m.dest_rect(cfg);
        let skin = m.skin.as_ref().expect("皮肤");
        let kb = skin.kb_layout.as_ref().expect("键盘板");
        let scale = dest.w / skin.scene.0 as f32;
        let kb_x = (skin.scene.0 as f32 - kb.width) / 2.0;
        (
            dest.x + kb_x * scale,
            dest.x + (kb_x + kb.width) * scale,
        )
    };
    let (r_left, r_right) = edges(&m_r, &cfg_r);
    let (l_left, l_right) = edges(&m_l, &cfg_l);
    assert!((r_left - l_left).abs() < 0.01 && (r_right - l_right).abs() < 0.01, "同屏同键盘");
    for (x, _) in &c_r {
        assert!(*x > r_right + 5.0, "右侧竖排气泡应在键盘右缘之外：x={x} right={r_right}");
    }
    for (x, _) in &c_l {
        assert!(*x < l_left - 5.0, "左侧竖排气泡应在键盘左缘之外：x={x} left={l_left}");
    }
    // 纵向顺序与位置完全一致：a(最旧) 最高、d(最新) 最低。
    for i in 0..3 {
        assert!(
            (c_r[i].1 - c_l[i].1).abs() < 0.01,
            "左/右竖排的 y 应一致：{:?} vs {:?}",
            c_r,
            c_l
        );
    }
    assert!(
        c_r[2].1 > c_r[1].1 + 10.0 && c_r[1].1 > c_r[0].1 + 10.0,
        "右侧竖排：新键在最底、旧键往上：{c_r:?}"
    );
    assert!(
        c_l[2].1 > c_l[1].1 + 10.0 && c_l[1].1 > c_l[0].1 + 10.0,
        "左侧竖排：新键在最底、旧键往上：{c_l:?}"
    );
    // 左竖排仍在目标矩形内（不越出桌宠窗口）。
    let dest_l = m_l.dest_rect(&cfg_l);
    for (x, _) in &c_l {
        assert!(
            *x > dest_l.x + 4.0 && *x < dest_l.x + dest_l.w - 4.0,
            "左竖排气泡应钳在目标矩形内：x={x} dest={dest_l:?}"
        );
    }
}

/// ★ 下方横排（2026-12-20 用户定稿）：固定停在桌布底沿之外的预留气泡带里。
/// - dest 整体常驻上移一条带高（即使此刻没有气泡位置也已预留；与有无气泡无关）；
/// - 气泡在桌布底沿之下、同一行、旧→新从左到右、新键在右端、不纵向漂移；
/// - 取景下沿包住整条气泡带且不越出屏幕（垂直偏移默认时安全余量足够）。
#[test]
fn bubble_placement_bottom_horizontal_sits_below_deskmat_in_reserved_band() {
    use crate::core::config::BubblePlacement;
    let (cfg_r, m_r, _, _) = bubble_sample(BubblePlacement::RightVertical);
    let (cfg_b, m_b, _dl, c) = bubble_sample(BubblePlacement::BottomHorizontal);
    let dest_r = m_r.dest_rect(&cfg_r);
    let dest_b = m_b.dest_rect(&cfg_b);
    let lift = super::bubble_row_height(&cfg_b.keyboard_pet);
    assert!(
        (dest_r.y - dest_b.y - lift).abs() < 0.51,
        "下方横排整组应常驻上移一条带高 {lift}：right.y={} bottom.y={}",
        dest_r.y,
        dest_b.y
    );
    assert!(
        (dest_r.x - dest_b.x).abs() < 0.01
            && (dest_r.w - dest_b.w).abs() < 0.01
            && (dest_r.h - dest_b.h).abs() < 0.01,
        "位置只应影响纵向；宽高/横向不变：r={dest_r:?} b={dest_b:?}"
    );

    // 参照几何（平面）：桌布外沿底 = dock_y；气泡带 = [dock_y+gap, dock_y+row_height]。
    let skin = m_b.skin.as_ref().expect("皮肤");
    let kb = skin.kb_layout.as_ref().expect("键盘板");
    let scene = (skin.scene.0 as f32, skin.scene.1 as f32);
    let scale = dest_b.w / scene.0;
    let kb_y = scene.1 - kb.height - super::KB_BOTTOM_PAD;
    let extra_y = kb.width.min(kb.height) * 0.05;
    let dock_y = dest_b.y + (kb_y + kb.height + extra_y) * scale;
    let cap_h = super::bubble_cap_h(&cfg_b.keyboard_pet);
    let gap = super::bubble_row_gap(&cfg_b.keyboard_pet);
    let row_h = super::bubble_row_height(&cfg_b.keyboard_pet);
    let row_cy = dock_y + gap + cap_h * 0.5;
    let max_jitter = cap_h * 0.7 * 0.35 * 0.5;
    for (label, (x, y)) in ["a", "s", "d"].iter().zip(c.iter()) {
        assert!(
            (*y - row_cy).abs() <= max_jitter + 0.05,
            "{label} 应落在桌布底沿之外的下方横排带中心 {row_cy:.1} 附近（±{max_jitter:.1}），实得 y={y}"
        );
        assert!(
            *y - cap_h * 0.5 > dock_y + 1.0,
            "{label} 气泡应整体在桌布外沿底 {dock_y:.1} 之下，实得中心 y={y}"
        );
        assert!(
            *x > dest_b.x + 4.0 && *x < dest_b.x + dest_b.w - 4.0,
            "{label} 应在目标矩形横向范围内：x={x} dest={dest_b:?}"
        );
    }
    // 同一行（仅小幅随机纵向错落）且旧→新 从左到右，新键加在右端。
    let ys: Vec<f32> = c.iter().map(|p| p.1).collect();
    let (ymin, ymax) = ys.iter().fold((f32::MAX, f32::MIN), |(lo, hi), &v| (lo.min(v), hi.max(v)));
    assert!(ymax - ymin <= cap_h * 0.7 * 0.35 + 0.05, "横排应在同一行：ys={ys:?}");
    assert!(
        c[0].0 + 10.0 < c[1].0 && c[1].0 + 10.0 < c[2].0,
        "旧→新应从左到右，新键在右端：a={} s={} d={}",
        c[0].0,
        c[1].0,
        c[2].0
    );
    // 预留带底沿在屏内，且直播取景信封的下沿包住整条带（全量测试真实 draw 已记录 live_env）。
    let band_bottom = dock_y + row_h;
    assert!(band_bottom <= 1000.0 + 0.5, "预留气泡带应在屏内：band_bottom={band_bottom:.1}");
    let live = m_b.live_content_bounds(&cfg_b).expect("画过必有信封");
    assert!(
        (live.y + live.h) as f32 >= band_bottom - 0.5,
        "取景信封下沿应包住气泡带底 {band_bottom:.1}：live={live:?}"
    );
    assert!((live.y + live.h) as f32 <= 1000.0, "取景信封应裁在屏内：live={live:?}");
}

/// ★ 下方横排的承诺：哪怕**垂直偏移 = 0**，预留气泡带也完整留在屏幕内、贴屏幕底只留描边余量，
/// 气泡全部在屏内、取景信封包住整条带——不再出现"贴底就看不到/被截"。
#[test]
fn bubble_placement_bottom_reserves_band_even_at_zero_vertical_offset() {
    use crate::core::config::BubblePlacement;
    let mut cfg = bubble_cfg_for(BubblePlacement::BottomHorizontal);
    cfg.virtual_keyboard.bottom_offset = 0.0;
    let mut m = KeyboardPetModule::new(&cfg);
    m.set_screen(ScreenRect::new(0, 0, 1400, 1000));
    let tick_at = |ms: f64| Tick {
        raw_ms: ms as f32,
        smooth_ms: ms as f32,
        dt_ms: 1.0,
        elapsed_ms: ms,
    };
    m.tick(&tick_at(100.0), &cfg, &None);
    for (i, c) in ['a', 's', 'd'].into_iter().enumerate() {
        let ms = 101.0 + i as f64;
        m.tick(
            &tick_at(ms),
            &cfg,
            &Some(InputEvent::KeyDown {
                key: KeyCode::Char(c),
                mods: Default::default(),
                repeated: false,
                time_ms: ms as u64,
            }),
        );
    }
    m.now_ms.set(1500.0);
    let mut dl = DrawList::new();
    m.draw(&mut dl, &cfg);
    let centers = bubble_text_centers(&dl, &["a", "s", "d"]);

    let dest = m.dest_rect(&cfg);
    let skin = m.skin.as_ref().expect("皮肤");
    let kb = skin.kb_layout.as_ref().expect("键盘板");
    let scene = (skin.scene.0 as f32, skin.scene.1 as f32);
    let scale = dest.w / scene.0;
    let kb_y = scene.1 - kb.height - super::KB_BOTTOM_PAD;
    let extra_y = kb.width.min(kb.height) * 0.05;
    let dock_y = dest.y + (kb_y + kb.height + extra_y) * scale;
    let row_h = super::bubble_row_height(&cfg.keyboard_pet);
    let band_bottom = dock_y + row_h;
    let stroke_pad = kb.style.border_w().max(0.5) + 2.0;
    assert!(
        band_bottom <= 1000.0 + 0.5 && band_bottom >= 1000.0 - stroke_pad - 1.0,
        "偏移0时气泡带底沿应贴屏幕底1000（只留描边余量 {stroke_pad}），实得 {band_bottom:.1}（dock={dock_y:.1} lift={row_h:.1} dest={dest:?}）"
    );
    for (label, (_, y)) in ["a", "s", "d"].iter().zip(centers.iter()) {
        assert!(*y < 1000.0, "{label} 气泡应在屏内：y={y}");
        assert!(*y > dock_y, "{label} 气泡应在桌布底沿 {dock_y:.1} 之下：y={y}");
    }
    let live = m.live_content_bounds(&cfg).expect("信封");
    assert!(
        (live.y + live.h) as f32 >= band_bottom - 0.5 && (live.y + live.h) as f32 <= 1000.0,
        "取景信封应包住气泡带底 {band_bottom:.1} 且不出屏：live={live:?}"
    );
}

/// 不会冒泡的模式（未勾气泡接管、也非紧凑）：即使选了下方横排，也不预留、不上移键盘。
#[test]
fn bubble_placement_bottom_does_not_lift_when_bubbles_disabled() {
    use crate::core::config::BubblePlacement;
    let mut cfg_r = bubble_cfg_for(BubblePlacement::RightVertical);
    cfg_r.keyboard_pet.bubble_takeover = false;
    cfg_r.keyboard_pet.compact_keyboard = false;
    let mut cfg_b = cfg_r.clone();
    cfg_b.keyboard_pet.bubble_placement = BubblePlacement::BottomHorizontal;
    let warm = Tick {
        raw_ms: 100.0,
        smooth_ms: 100.0,
        dt_ms: 1.0,
        elapsed_ms: 100.0,
    };
    let mut m_r = KeyboardPetModule::new(&cfg_r);
    m_r.set_screen(ScreenRect::new(0, 0, 1400, 1000));
    m_r.tick(&warm, &cfg_r, &None);
    let mut m_b = KeyboardPetModule::new(&cfg_b);
    m_b.set_screen(ScreenRect::new(0, 0, 1400, 1000));
    m_b.tick(&warm, &cfg_b, &None);
    assert!(
        (m_r.dest_rect(&cfg_r).y - m_b.dest_rect(&cfg_b).y).abs() < 0.01,
        "不冒泡时下方横排不应让键盘上移：r={:?} b={:?}",
        m_r.dest_rect(&cfg_r),
        m_b.dest_rect(&cfg_b)
    );
}
