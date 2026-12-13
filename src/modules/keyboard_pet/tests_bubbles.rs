//! 气泡 / 键盘板 / 布局域测试（2026-12-13 自 tests.rs 拆出，单文件 3000 行门禁）：
//! 键帽图例显隐、气泡队列/样式/宽度、键盘缩放与紧凑布局。
//! 共享 fixture 在父模块 tests.rs（enabled_config / parts_skin_with_eyes 等）。
use super::super::board::PetBoard;
use super::super::*;
use super::enabled_config;

/// ★ 键帽图例"**要么整块有字、要么整块没字**"（2026-12-09 用户实测：别的字都消失了，
/// 只剩小键盘 Enter 还在）。可读性按**整板**判一次——按单键判时，2u 高的
/// `NumEnter`/`NumAdd` 字号是 1u 键的两倍，会独自跨过下限留下来。
#[test]
fn key_legends_hide_all_or_nothing() {
    use crate::core::draw::{DrawCmd, DrawList};
    use crate::core::geometry::{Point, Rect};
    use std::collections::HashMap;

    let texts = |scale: f32| -> usize {
        let board = super::board::PetBoard::load(
            "ansi_104",
            612.0,
            super::keyboard::KeyboardPetStyle::builtin(),
            false,
            scale,
        )
        .expect("随包 ansi_104 布局应能加载");
        // 模拟真实窗口的映射：dest = 28% × 2560 屏 ≈ 717px 宽，场景 612 宽
        // → 屏幕倍率 1.17。图例判的是**屏幕**像素，不模拟这条映射就等于换了尺寸。
        let dz = 717.0f32;
        let dest = Rect::new(0.0, 0.0, dz, board.height * dz / 612.0);
        let mut dl = DrawList::new();
        let caches = super::paint::PaintCaches::default();
        {
            let mut p = super::paint::Painter::new(
                &mut dl,
                dest,
                (612.0, board.height),
                super::scene3d::View::ZERO,
                &caches,
            );
            board.draw(
                &mut p,
                Point::new(0.0, 0.0),
                &HashMap::new(),
                false,
                (0.0, 0.0),
                true,
                false,
            );
        }
        dl.cmds()
            .iter()
            .filter(|c| matches!(c, DrawCmd::TextInBox { .. }))
            .count()
    };

    // 夹具必须有 2u 高的键，否则测不到"高键漏字"。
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

    // 键帽大小 47（≈旧 1.5 倍可用宽）字号 ≈47×0.36×1.17≈19.8 屏 px，一定看得清，
    // 作为"整块有字"的基准数。
    let n_full = texts(47.0);
    assert!(n_full > 0, "键帽大小 47 下必须整块有字");
    // 扫过阈值两侧：任何比例都不许出现"只有一部分键有字"。
    for size in [9.4f32, 12.6, 15.7, 18.8, 25.1, 31.4, 37.7] {
        let n = texts(size);
        assert!(
            n == 0 || n == n_full,
            "键帽大小 {size} 下出现部分键有字：{n}/{n_full}（应当是 0 或整块）"
        );
    }
    assert_eq!(texts(9.4), 0, "键帽大小 9.4 时字号远低于可读下限，应整块不画");
    // 用户实测的旧 0.5 倍（键帽大小 15.7）：整块都没字——以前只有 2u 高的 Enter 漏在外面。
    assert_eq!(texts(15.7), 0, "键帽大小 15.7 时应当整块无字（含 2u 高的 Enter）");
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
    cfg.keyboard_pet.layout = "game".into();
    cfg.keyboard_pet.compact_keyboard = false;
    // 键帽大小 24：真实字隐藏场景（unit×字号×屏幕倍率 ≈5.5px < 10px 隐藏线）——
    // 生成端（last_paint_scale）与绘制端（draw 重算）的判据自然一致，勿手动注入倍率。
    cfg.keyboard_pet.key_size = 24.0;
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
    // 字隐藏 → 气泡兜底接管（布局内的 a，冒键帽文本 "a"）。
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
    cfg3d.keyboard_pet.view_rot_x = 18.0;
    cfg3d.keyboard_pet.view_rot_y = 12.0;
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

/// ★ 气泡"从下往上冒"（2026-12-11 用户口径）：最新键在**最底部**、旧键依次往上。
/// 直接取证真实 draw 的 TextInBox 中心 y：born 越新 y 越大（屏幕 y 向下增长）。
/// 旧版按 push 顺序分配槽位 → 新键排到最上面，与本用例相反。
#[test]
fn bubbles_stack_newest_at_bottom() {
    use crate::core::draw::DrawCmd;
    let mut cfg = enabled_config();
    cfg.keyboard_pet.layout = "game".into();
    cfg.keyboard_pet.compact_keyboard = false;
    cfg.keyboard_pet.key_size = 24.0; // 字整板隐藏 → 气泡兜底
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
    use crate::modules::key_display::layout::text_advance;
    let font = 20.0_f32;
    let cap_h = font * 1.4;
    for label in ["a", "shift", "W", "iiii", "Backspace"] {
        let cap_w = KeyboardPetModule::bubble_cap_width(label, font);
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
        KeyboardPetModule::bubble_cap_width("WW", font)
            > KeyboardPetModule::bubble_cap_width("ii", font) + font * 0.5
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

/// ★ "字看不见才冒气泡"的单一真源：[`PetBoard::legends_visible`]（board.rs）。
/// 游戏布局键少格大：键帽大小 36.5 直控生效（布局上限 ≈73 不触发）；× 内建默认
/// 字号 0.36 × 屏幕倍率 0.878 ≈ 11.5px，仍在 10px 隐藏线上方（字在）；倍率再低
/// 就整板藏字，气泡接管。
#[test]
fn legends_visible_follows_board_readability_line() {
    let kb = PetBoard::load(
        "",
        612.0,
        keyboard::KeyboardPetStyle::builtin(),
        false,
        36.5,
    )
    .expect("game 布局应可载入");
    assert!(
        (kb.unit - 36.5).abs() < 0.05,
        "键帽大小 36.5 应直控生效：{}",
        kb.unit
    );
    assert!(
        kb.legends_visible(true, 0.878),
        "键帽大小 36.5 + 默认字号 ≈11.5px ≥ 10px 隐藏线 → 字仍在"
    );
    assert!(
        !kb.legends_visible(true, 0.3),
        "倍率 0.3 时约 4px < 10px 隐藏线 → 字整板隐藏"
    );
    assert!(
        !kb.legends_visible(false, 5.0),
        "紧凑样式（show_legends=false）永不印字"
    );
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

/// ★ 字看不见时普通样式也冒气泡（兜底），字看得见就不重复冒——生成端契约。
#[test]
fn bubbles_fallback_when_legends_hidden() {
    let mut cfg = enabled_config();
    cfg.keyboard_pet.compact_keyboard = false;
    cfg.keyboard_pet.key_size = 24.0; // 真实字隐藏场景（unit×字号×倍率 < 10px 隐藏线）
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
    // 字可见（倍率 1.5：24×0.36×1.5 ≈ 13px > 10px 隐藏线）→ 按键不冒泡。
    m.last_paint_scale.set(1.5);
    m.tick(
        &tick_at(t0 + 1.0, 1.0),
        &cfg,
        &key_ev('a', 101),
    );
    assert!(
        m.bubbles.borrow().is_empty(),
        "键帽字看得见就不重复冒气泡"
    );
    // 字不可见（倍率 0.64：24×0.36×0.64 ≈ 5.5px < 10px 隐藏线）→ 气泡兜底接管。
    m.last_paint_scale.set(0.64);
    m.tick(
        &tick_at(t0 + 2.0, 1.0),
        &cfg,
        &key_ev('a', 102),
    );
    assert_eq!(
        m.bubbles.borrow().len(),
        1,
        "字被隐藏时按键气泡接管键名"
    );
}

/// 按键气泡：紧凑模式下入队，文案取布局图例；超过上限丢弃最旧的。
#[test]
fn compact_bubbles_queue_and_cap() {
    let cfg = Config {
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
    let b = m.bubbles.borrow();
    assert_eq!(b.len(), BUBBLE_MAX, "气泡数量应封顶");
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
    cfg.keyboard_pet.layout = "game".into();
    cfg.keyboard_pet.compact_keyboard = false;
    cfg.keyboard_pet.key_size = 24.0; // 真实字隐藏场景（同上，两端判据一致）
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

/// ★ 气泡色自带 alpha 必须参与合成（2026-12-12 用户报"气泡颜色设了不透明度，
/// 显示还是全不透明"）：旧版用动画淡出 alpha 直接覆盖颜色 alpha，设 #FFFFFF85 恒显 0xFF。
/// 这条钉死：弹出完成段（动画 alpha=1）气泡胶囊的 Fill 颜色 alpha == 配置色的 0x85。
#[test]
fn bubble_fill_respects_configured_alpha() {
    use crate::core::draw::{DrawCmd, Paint};
    let mut cfg = enabled_config();
    cfg.keyboard_pet.layout = "game".into();
    cfg.keyboard_pet.compact_keyboard = false;
    cfg.keyboard_pet.key_size = 24.0; // 字隐藏 → 冒气泡
    cfg.keyboard_pet.bubble_fill = "#FFFFFF85".into(); // alpha=0x85
    let mut m = KeyboardPetModule::new(&cfg);
    m.set_screen(ScreenRect::new(0, 0, 1400, 1000));
    let tick_at = |ms: f64| Tick {
        raw_ms: ms as f32,
        smooth_ms: ms as f32,
        dt_ms: 1.0,
        elapsed_ms: ms,
    };
    let key_a = Some(InputEvent::KeyDown {
        key: KeyCode::Char('a'),
        mods: Default::default(),
        repeated: false,
        time_ms: 101,
    });
    m.tick(&tick_at(100.0), &cfg, &None);
    m.tick(&tick_at(101.0), &cfg, &key_a);
    assert_eq!(m.bubbles.borrow().len(), 1, "应有一颗气泡");
    // 弹出完成段、未进末段淡出：动画 alpha = 1.0，此时胶囊 alpha 应恰为配置 0x85。
    m.now_ms.set(101.0 + 500.0);
    let mut dl = DrawList::new();
    m.draw(&mut dl, &cfg);
    let cap_alphas: Vec<u8> = dl
        .cmds()
        .iter()
        .filter_map(|c| match c {
            DrawCmd::Fill { paint: Paint::Solid(color, _), .. }
                if color.r() == 0xFF && color.g() == 0xFF && color.b() == 0xFF =>
            {
                Some(color.a())
            }
            _ => None,
        })
        .collect();
    assert!(!cap_alphas.is_empty(), "应画出白色气泡胶囊");
    assert!(
        cap_alphas.iter().any(|&a| a == 0x85),
        "气泡胶囊 alpha 应为配置的 0x85(133)，不是被覆盖的 0xFF：实得 {cap_alphas:?}"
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
    let mut c = KeyboardPetSettings::default();
    c.bubble_life_ms = 0.0;
    assert_eq!(super::config_bubble_life(&c), 5_000.0, "0 应回落默认");
    c.bubble_life_ms = 9_000.0;
    assert_eq!(super::config_bubble_life(&c), 9_000.0, "正常值应采用");
}
