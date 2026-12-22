//! keyboard_pet 单元测试：与 mod.rs 同目录，靠 `use super::*` 访问私有实现。
use super::keyboard;
use super::keyboard_pet_motion::advance_gait_phase;
use super::tee::{
    tee_pose, AnimTrack, ANIM_RUN_FOOT_B, ANIM_RUN_LEFT_FOOT_F, ANIM_WALK_BODY, ANIM_WALK_FOOT_B,
};
use super::*;
use crate::core::color::Argb;

/// ★ 只丢一张 DDNet PNG 也必须能用：布局按"显式 id → 皮肤同名 → 随包默认模块"
/// 三级回落；切割/动作/配色全固化在程序，不需要也不允许再放别的文件。
#[test]
fn modular_skin_loads_with_only_a_png_dropped_in() {
    let base = std::env::temp_dir().join(format!("curseen_kbpet_only_png_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let _ = std::fs::create_dir_all(base.join("skins"));
    let shipped = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/Keyboard");
    // 只有新皮肤 PNG 是"用户丢进来的"；布局来自虚拟键盘目录，桌宠目录不必再放任何 JSON。
    let copies = [("skins/default.png", "skins/fresh-skin.png")];
    for (src, dst) in copies {
        assert!(
            std::fs::copy(shipped.join(src), base.join(dst)).is_ok(),
            "夹具 {src} 拷贝失败"
        );
    }
    let ids = modular::SkinIds {
        skin: "fresh-skin",
        layout: "",
        hue: 0.0,
        style: super::keyboard::KeyboardPetStyle::builtin(),
        compact: false,
        key_size: 73.0,
    };
    match modular::load(&base, &ids) {
        Ok(Some(_)) => {}
        Ok(None) => panic!("只放 PNG 也应构建出完整皮肤"),
        Err(e) => panic!("只放 PNG 不该报错：{e}"),
    }
    let _ = std::fs::remove_dir_all(&base);
}

/// ★ 描边色必须取自**纹理自身**（对齐 DDNet 的 SetColor×纹理，不硬编码黑、也不改 RGB）：
/// alpha_composite 把 outline 底图和 fill 顶图按官方 blend 叠画，半透明像素的 RGB
/// 原样保留——黑描边得黑边、彩描边得彩边，换皮肤时描边是别的颜色也对。
#[test]
fn fringe_color_comes_from_texture_not_hardcoded_black() {
    // 黑描边皮肤：底图不透明黑 + 顶图透明 → 该点保持底图的黑，不被改色
    let mut bottom = vec![0u8; 2 * 4];
    bottom[0..4].copy_from_slice(&[0, 1, 3, 255]);
    bottom[4..8].copy_from_slice(&[0, 1, 3, 255]);
    let top = vec![0u8; 2 * 4]; // 全透明
    let out = modular::alpha_composite(
        &RgbaBitmap::new(2, 1, bottom).unwrap(),
        &RgbaBitmap::new(2, 1, top).unwrap(),
    ).unwrap();
    assert_eq!((out.rgba[4], out.rgba[5], out.rgba[6], out.rgba[7]), (0, 1, 3, 255),
        "黑描边皮肤：描边色原样来自纹理，不被改写");

    // 彩描边皮肤：底图不透明品红 + 顶图透明 → 保持品红（证明没硬编码黑）
    let mut bottom = vec![0u8; 2 * 4];
    bottom[0..4].copy_from_slice(&[200, 20, 180, 255]);
    bottom[4..8].copy_from_slice(&[200, 20, 180, 255]);
    let out = modular::alpha_composite(
        &RgbaBitmap::new(2, 1, bottom).unwrap(),
        &RgbaBitmap::new(2, 1, vec![0u8; 2 * 4]).unwrap(),
    ).unwrap();
    assert_eq!((out.rgba[4], out.rgba[5], out.rgba[6], out.rgba[7]), (200, 20, 180, 255),
        "彩描边皮肤：描边色原样来自纹理——不是黑，证明颜色来自纹理");
}

/// ★ 切割按 8×4 网格的百分比口径从**实际 PNG 尺寸**折算，标清 32/UHD 360 都走
/// 同一条路径。裁出的部件再归一到 32px/格 canonical（见下一条测试）。
#[test]
fn modular_cut_scales_with_the_actual_png_size() {
    let make = |w: u32, h: u32| {
        RgbaBitmap::new(w, h, vec![255u8; (w as usize) * (h as usize) * 4])
            .expect("夹具位图应构建成功")
    };
    let sd = make(256, 128);
    let uhd = make(2880, 1440);
    // body fill = 列 0..3 行 0..3 → 标清裁 96×96、UHD 裁 1080×1080，
    // 两者 resized 后都是 canonical 96×96，下游距离/角度不随分辨率漂移。
    let cut_sd = modular::cut_rect(&sd, (0, 0, 3, 3)).expect("标清切图应成功");
    let cut_uhd = modular::cut_rect(&uhd, (0, 0, 3, 3)).expect("UHD 切图应成功");
    assert_eq!((cut_sd.w, cut_sd.h), (96, 96));
    assert_eq!((cut_uhd.w, cut_uhd.h), (96, 96));
    // 手：1×1 格 → 32×32；不能因 UHD 图集变大而拿到 360px 的爪。
    let hand = modular::cut_rect(&uhd, (6, 0, 1, 1)).expect("UHD 手部切图应成功");
    assert_eq!((hand.w, hand.h), (32, 32));
}

/// ★ UHD 图集切出的部件必须归一到 32px/格，否则下游按 canonical 尺寸写的
/// 距离/缩放会把 360px 的爪摆飞（真实症状：人物跑出屏幕上方）。
/// 形象调整卡片：整体色相旋转必须改像素、0 度原样、alpha 不动。
#[test]
fn modular_tint_rotates_hue_and_preserves_alpha() {
    let mut rgba = vec![0u8; 2 * 2 * 4];
    rgba[0..4].copy_from_slice(&[255, 0, 0, 255]); // 红
    rgba[4..8].copy_from_slice(&[0, 0, 0, 0]); // 透明像素
    let src = RgbaBitmap::new(2, 2, rgba).expect("夹具位图应构建成功");

    let same = modular::tint_bitmap(&src, 0.0);
    assert_eq!(same.rgba, src.rgba, "0 度必须原样返回");

    let rotated = modular::tint_bitmap(&src, 120.0);
    assert_ne!(
        rotated.rgba[0..3],
        src.rgba[0..3],
        "红转 120 度应变成别的颜色"
    );
    assert_eq!(rotated.rgba[3], 255, "alpha 不动");
    assert_eq!(rotated.rgba[4..8], [0, 0, 0, 0], "透明像素不动");
}

/// 形象调整卡片：色相/亮度必须真的作用到切图结果，而不是只存进配置。
#[test]
fn modular_hue_rotate_changes_cut_parts() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/Keyboard");
    let ids = |hue: f32| modular::SkinIds {
        skin: "default",
        layout: "",
        hue,
        style: super::keyboard::KeyboardPetStyle::builtin(),
        compact: false,
        key_size: 73.0,
    };
    let plain = modular::load(&root, &ids(0.0))
        .expect("颜色 0 度加载")
        .expect("随包皮肤应存在");
    let rotated = modular::load(&root, &ids(120.0))
        .expect("色相 120 度加载")
        .expect("随包皮肤应存在");
    assert_ne!(
        plain.body.bmp.rgba, rotated.body.bmp.rgba,
        "转 120 度后身体像素必须变化"
    );
    assert_eq!(
        plain.body.bmp.rgba[3], rotated.body.bmp.rgba[3],
        "alpha 通道不受色相影响"
    );
}

/// 键盘风格：`SkinIds.style`（vk 风格解析产物）必须一路传到渲染层实际取用的
/// `KeyboardPetStyle`，而不是停在加载入口。
#[test]
fn modular_style_reaches_the_renderer() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/Keyboard");
    let style = super::keyboard::KeyboardPetStyle::from_json(serde_json::json!({
        "roles": {
            "key": {
                "idle": {"fill": "#123456", "radius": 0.25, "font_ratio": 0.4},
                "pressed": {"fill": "#654321"},
            }
        }
    }));
    let skin = modular::load(
        &root,
        &modular::SkinIds {
            skin: "default",
            layout: "",
            hue: 0.0,
            style,
            compact: false,
            key_size: 73.0,
        },
    )
    .expect("tee-default 模块化加载")
    .expect("随包皮肤应存在");
    let kb = skin.kb_layout.as_ref().expect("应带 JSON 键盘布局");
    let get =
        |role: &str, state: &str, key: &str| kb.style.color(role, state, key, Argb(0xFFFFFFFF));
    assert_eq!(
        get("key", "idle", "fill"),
        Argb::parse_hex("#123456").unwrap(),
        "键帽底色来自 vk 风格"
    );
    assert_eq!(
        get("key", "pressed", "fill"),
        Argb::parse_hex("#654321").unwrap(),
        "按下色来自 vk 风格"
    );
    assert!(kb.style.num("key", "idle", "radius", 0.0) - 0.25 < 1e-6);
    // 0 = 直角必须直达渲染（曾经的 config"负数哨兵"语义已随配色字段移除）。
    let style_square = super::keyboard::KeyboardPetStyle::from_json(serde_json::json!({
        "roles": {"key": {"idle": {"radius": 0.0}}}
    }));
    let skin2 = modular::load(
        &root,
        &modular::SkinIds {
            skin: "default",
            layout: "",
            hue: 0.0,
            style: style_square,
            compact: false,
            key_size: 73.0,
        },
    )
    .expect("tee-default 模块化加载")
    .expect("随包皮肤应存在");
    let kb2 = skin2.kb_layout.as_ref().expect("应带 JSON 键盘布局");
    assert_eq!(
        kb2.style.num("key", "idle", "radius", 99.0),
        0.0,
        "风格里的圆角 0 必须直达渲染（直角）"
    );
}

#[test]
fn modular_parts_are_normalized_to_the_reference_cell() {
    let mut rgba = vec![0u8; 4 * 4 * 4];
    rgba[0] = 10; // (0,0)
    rgba[8] = 20; // (2,0)
    let src = RgbaBitmap::new(4, 4, rgba).expect("4×4 夹具位图应构建成功");
    let small = modular::resize_nearest(&src, 2, 2).expect("2×2 位图应构建成功");
    assert_eq!((small.w, small.h), (2, 2));
    assert_eq!(small.rgba[0], 10, "左上像素原样保留");
    assert_eq!(small.rgba[4], 20, "目标 (1,0) 取源 (2,0)——最近邻不是拉伸");
}
#[test]
fn key_code_names_are_w3c_codes() {
    assert_eq!(key_code_name(&KeyCode::Char('a')).as_deref(), Some("KeyA"));
    assert_eq!(key_code_name(&KeyCode::Char('A')).as_deref(), Some("KeyA"));
    assert_eq!(key_code_name(&KeyCode::Char('7')).as_deref(), Some("Digit7"));
    assert_eq!(key_code_name(&KeyCode::Space).as_deref(), Some("Space"));
    assert_eq!(
        key_code_name(&KeyCode::LShift).as_deref(),
        Some("ShiftLeft")
    );
    assert_eq!(key_code_name(&KeyCode::Enter).as_deref(), Some("Return"));
    assert_eq!(key_code_name(&KeyCode::Up).as_deref(), Some("ArrowUp"));
    assert_eq!(key_code_name(&KeyCode::Esc).as_deref(), Some("Escape"));
    // ★ 回归：主键盘数字与小键盘数字不能同名，否则按 7 时两个键一起亮。
    // 这里钉住"两个 held_name 不相等"，而不只是各自的拼写——拼写对了仍可能撞。
    for n in 0..=9u8 {
        let main = key_code_name(&KeyCode::Char(char::from(b'0' + n)));
        let num = key_code_name(&KeyCode::Num(n));
        assert!(main.is_some() && num.is_some() && main != num,
            "数字 {n} 的主键盘名 {main:?} 与小键盘名 {num:?} 撞名会导致双亮");
    }
    // ★ 现象级回归：按下主键盘 7 时，ansi_104 布局里只有大键盘 7 该亮，
    // 小键盘 Num7 不能跟着亮。旧实现把 Char('7') 也命名成 Num7，两个键帽
    // held_name 撞车，于是同一次按键把两处一起点亮。
    {
        let board = super::board::PetBoard::load(
            "ansi_104",
            612.0,
            super::keyboard::KeyboardPetStyle::builtin(),
            false,
            999.0,
        )
        .expect("ansi_104 布局应能加载");
        let pressed = key_code_name(&KeyCode::Char('7')).expect("主键盘 7 应有 held 名");
        let lit: Vec<_> = board
            .keys
            .iter()
            .filter(|k| k.held_name.as_deref() == Some(pressed.as_str()))
            .collect();
        assert_eq!(lit.len(), 1, "主键盘 7 只能点亮一个键帽，实得 {:?}",
            lit.iter().map(|k| (&k.code, &k.held_name)).collect::<Vec<_>>());
        assert_eq!(lit[0].code, KeyCode::Char('7'));
    }
    // 必须与虚拟键盘 JSON 的 code_to_name 同名，否则小键盘/Win 键永远不高亮。
    for n in 0..=9u8 {
        assert_eq!(
            key_code_name(&KeyCode::Num(n)),
            Some(
                crate::modules::virtual_keyboard::layout::code_to_name(KeyCode::Num(n)).to_string()
            )
        );
    }
    for key in [
        KeyCode::NumEnter,
        KeyCode::NumDiv,
        KeyCode::NumMul,
        KeyCode::NumSub,
        KeyCode::NumAdd,
        KeyCode::NumDot,
        KeyCode::NumLock,
        KeyCode::LWin,
        KeyCode::RWin,
        KeyCode::Menu,
        KeyCode::MouseMiddle,
        KeyCode::MouseX1,
        KeyCode::MouseX2,
        KeyCode::WheelUp,
        KeyCode::WheelDown,
    ] {
        assert_eq!(
            key_code_name(&key),
            Some(crate::modules::virtual_keyboard::layout::code_to_name(key).to_string()),
            "键 {key:?} 的桌宠 held 名必须与布局码一致"
        );
    }
}
/// 随包 ddnet 皮肤（`assets/Keyboard/skins/default.png`）。
///
/// 桌宠只有这一条皮肤加载路径（键盘猫的 `skin.json` 目录格式已删），所以测试
/// 也直接走 `modular::load`，不再有"目录存在与否"的分支——随包资产缺失就该红。
pub(super) fn load_default_parts() -> Result<PartsSkin, String> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/Keyboard");
    let ids = modular::SkinIds {
        skin: "default",
        layout: "",
        hue: 0.0,
        style: super::keyboard::KeyboardPetStyle::builtin(),
        compact: false,
        key_size: 73.0,
    };
    modular::load(&root, &ids)?.ok_or_else(|| "缺 skins/default.png".to_string())
}

/// ★ 随包每一张皮肤都必须能加载（2026-12-09 加进 4 张官方预设后加的护栏）：
/// 目录里混进一张坏 PNG、或尺寸不合 8×4 图集口径，就在这里当场红，
/// 而不是等用户在下拉里选中它才看到一只"空白 tee"。
#[test]
fn every_shipped_skin_loads() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/Keyboard");
    let mut ids: Vec<String> = Vec::new();
    for e in std::fs::read_dir(root.join("skins")).into_iter().flatten().flatten() {
        let name = e.path();
        if name.extension().is_some_and(|x| x.eq_ignore_ascii_case("png")) {
            if let Some(stem) = name.file_stem().and_then(|s| s.to_str()) {
                ids.push(stem.to_string());
            }
        }
    }
    assert!(ids.len() >= 6, "随包皮肤应至少 6 张，实际 {ids:?}");
    for id in &ids {
        let skeys = modular::SkinIds {
            skin: id,
            layout: "",
            hue: 0.0,
            style: super::keyboard::KeyboardPetStyle::builtin(),
            compact: false,
            key_size: 73.0,
        };
        let parts = modular::load(&root, &skeys).ok().flatten();
        assert!(parts.is_some(), "皮肤 {id} 加载失败（PNG 坏了或不是 8×4 图集）");
    }
}

fn enabled_config() -> Config {
    Config {
        virtual_keyboard: crate::core::config::VirtualKeyboardSettings {
            enabled: true,
            ..Default::default()
        },
        keyboard_pet: crate::core::config::KeyboardPetSettings {
            enabled: true,
            // 几何类测试钉历史默认几何（kb_gap=0 贴合）；键帽大小走统一键盘配置。
            kb_gap_pct: 0.0,
            // 出厂默认关，但本 helper 代表"桌宠开启且完整交互"：老测试都写在
            // "光标移动会唤醒注视/手侧"的口径下，这里显式打开以保留 on-path 覆盖；
            // 新开关的 off-path 用单独构造的 config 测（见 tests_tee）。
            mouse_move_reaction: crate::core::config::MouseReactionMode::Full,
            ..Default::default()
        },
        ..Default::default()
    }
}

#[test]
fn hand_split_follows_physical_keyboard() {
    assert_eq!(hand_of(&KeyCode::Char('a')), Some(Hand::Left));
    assert_eq!(hand_of(&KeyCode::Char('A')), Some(Hand::Left));
    assert_eq!(hand_of(&KeyCode::Char('5')), Some(Hand::Left));
    assert_eq!(hand_of(&KeyCode::Char('6')), Some(Hand::Right));
    assert_eq!(hand_of(&KeyCode::Char('p')), Some(Hand::Right));
    assert_eq!(hand_of(&KeyCode::Space), Some(Hand::Left));
    assert_eq!(hand_of(&KeyCode::Enter), Some(Hand::Right));
    assert_eq!(hand_of(&KeyCode::F(1)), Some(Hand::Left));
    assert_eq!(hand_of(&KeyCode::F(8)), Some(Hand::Right));
}

/// `key_code_name(Enter)` 产出 W3C 名 "Return"；最近锚点回退必须认它，
/// 否则回车按下时找不到物理位置，手停在原地。
#[test]
fn return_key_has_a_physical_position() {
    assert!(key_phys("Enter").is_some());
    assert_eq!(key_phys("Return"), key_phys("Enter"));
}

/// 关掉桌宠期间没有 draw，过期的攻击/钩锁不会被 `attack_now/hook_now` 清场。
/// 再打开时若还在动画窗口内，会接着播"上辈子"的动作——禁用时要一并清掉。
#[test]
fn disabling_clears_running_effects() {
    let cfg = enabled_config();
    let mut m = KeyboardPetModule::new(&cfg);
    let tick = Tick {
        raw_ms: 16.0,
        smooth_ms: 16.0,
        dt_ms: 16.0,
        elapsed_ms: 1000.0,
    };
    m.tick(&tick, &cfg, &None);
    m.start_attack(None);
    m.start_hook();
    assert!(m.attack.borrow().is_some() && m.hook.borrow().is_some());

    let mut off = cfg.clone();
    off.keyboard_pet.enabled = false;
    m.tick(&tick, &off, &None);
    assert!(m.attack.borrow().is_none(), "禁用应清掉进行中的攻击");
    assert!(m.hook.borrow().is_none(), "禁用应清掉进行中的钩锁");
}

/// 同时按两个左手键、松开其中一个，爪子必须仍然按下（计数而非布尔）。
#[test]
fn holding_two_keys_keeps_both_hands_down_until_released() {
    let cfg = enabled_config();
    let mut m = KeyboardPetModule::new(&cfg);
    let t = Tick {
        raw_ms: 16.0,
        smooth_ms: 16.0,
        dt_ms: 16.0,
        elapsed_ms: 0.0,
    };
    let down = |c: char| {
        Some(InputEvent::KeyDown {
            key: KeyCode::Char(c),
            mods: Default::default(),
            repeated: false,
            time_ms: 0,
        })
    };
    let up = |c: char| {
        Some(InputEvent::KeyUp {
            key: KeyCode::Char(c),
            mods: Default::default(),
            time_ms: 0,
        })
    };
    m.tick(&t, &cfg, &down('a'));
    m.tick(&t, &cfg, &down('s'));
    assert_eq!(m.left_held, 2);
    m.tick(&t, &cfg, &up('a'));
    assert_eq!(m.left_held, 1, "松开一个键不该把手抬起来");
    m.tick(&t, &cfg, &up('s'));
    assert_eq!(m.left_held, 0);
}

    #[test]
    fn diag_dump_baked_hand_rgba() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/Keyboard");
        let skin = modular::load(
            &root,
            &modular::SkinIds {
                skin: "twintri", layout: "", hue: 180.0,
                style: super::keyboard::KeyboardPetStyle::builtin(),
                compact: false, key_size: 73.0,
            },
        ).expect("load").expect("skin");
        let out_dir = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().join("temp");
        for (tag, side) in [("left", "left"), ("right", "right")] {
            let spec = &skin.hands_rest[side];
            let baked = hand3d::bake_rest(&std::rc::Rc::new((*spec.bmp).clone()), spec.angle, spec.flip);
            let mut bytes = Vec::new();
            bytes.extend_from_slice(&baked.w.to_le_bytes());
            bytes.extend_from_slice(&baked.h.to_le_bytes());
            bytes.extend_from_slice(&baked.rgba);
            let _ = std::fs::write(out_dir.join(format!("diag_baked_{tag}.bin")), bytes);
        }
    }

    /// ★ defringe_white 精准门槛：只清「近白 + 低α」的透明区填充残留（twintri 白边），
    /// 有意义的彩色/黑色半透明抗锯齿（kirby 眼）与近白高α一概不碰。
    #[test]
    fn defringe_white_only_touches_low_alpha_near_white() {
        let w = 4u32;
        let mut rgba = vec![0u8; (w * 4) as usize];
        let set = |rgba: &mut [u8], x: u32, c: [u8; 4]| {
            let i = (x * 4) as usize;
            rgba[i..i + 4].copy_from_slice(&c);
        };
        // 源：不透明黑 | 近白低α(白边垃圾→应被染黑) | 彩色低α(kirby抗锯齿→不动) | 近白高α(眼白→不动)
        set(&mut rgba, 0, [5, 5, 5, 255]);
        set(&mut rgba, 1, [249, 249, 249, 29]);
        set(&mut rgba, 2, [255, 0, 0, 14]);
        set(&mut rgba, 3, [255, 255, 255, 240]);
        let out = modular::defringe_white(&RgbaBitmap::new(w, 1, rgba).unwrap());
        assert_eq!(
            (out.rgba[4], out.rgba[5], out.rgba[6], out.rgba[7]),
            (5, 5, 5, 29),
            "近白低α应被染成邻域描边色，alpha 不变"
        );
        assert_eq!(
            (out.rgba[8], out.rgba[9], out.rgba[10], out.rgba[11]),
            (255, 0, 0, 14),
            "彩色低α（kirby 案例的作者抗锯齿）必须原样保留"
        );
        assert_eq!(
            (out.rgba[12], out.rgba[13], out.rgba[14], out.rgba[15]),
            (255, 255, 255, 240),
            "近白高α（真实眼白）不能动"
        );
    }

    /// ★ alpha_composite 本身对半透明像素只做纯合成、不改写 RGB（白边清理在
    /// defringe_white 里做，合成保持 DDNet 两遍 blend 的数学等价）。
    #[test]
    fn alpha_composite_preserves_semi_transparent_rgb() {
        let w = 3u32;
        let mut bottom = vec![0u8; (w * 3 * 4) as usize];
        // 中心列：上=不透明黑，中=半透明纹理色(作者原样)，下=不透明黑
        let set = |rgba: &mut [u8], x: u32, y: u32, c: [u8; 4]| {
            let i = ((y * w + x) * 4) as usize;
            rgba[i..i + 4].copy_from_slice(&c);
        };
        set(&mut bottom, 1, 0, [0, 0, 0, 255]);
        set(&mut bottom, 1, 1, [110, 30, 60, 29]); // 半透明彩色边
        set(&mut bottom, 1, 2, [0, 0, 0, 255]);
        let out = modular::alpha_composite(
            &RgbaBitmap::new(w, 3, bottom).unwrap(),
            &RgbaBitmap::new(w, 3, vec![0u8; (w * 3 * 4) as usize]).unwrap(),
        ).unwrap();
        let i = (w as usize + 1) * 4;
        assert_eq!(out.rgba[i + 3], 29, "alpha 不变");
        assert_eq!(
            (out.rgba[i], out.rgba[i + 1], out.rgba[i + 2]),
            (110, 30, 60),
            "半透明像素 RGB 必须原样保留，不能被邻域色改写"
        );
    }

    /// ★ O5 原地版三件套与克隆版逐位等价（缓冲复用的正确性锁）：随机位图上
    /// `tint_inplace` / `defringe_inplace` / `alpha_composite_into` 的结果必须与
    /// 原版逐字节一致——覆盖 α=0 填充白、低α近白、彩色抗锯齿等边界情况。
    #[test]
    fn inplace_variants_match_clone_versions_bitwise() {
        // xorshift64 固定种子：可复现，且覆盖全部 α 谱段（含完全透明/满透明）。
        let rng = move || {
            let mut s = 0x1234_5678_9ABC_DEF0u64;
            move || {
                s ^= s << 13;
                s ^= s >> 7;
                s ^= s << 17;
                s
            }
        }();
        let (w, h) = (37u32, 23u32);
        let mk = move || -> RgbaBitmap {
            let mut rgba = Vec::with_capacity((w * h * 4) as usize);
            for _ in 0..w * h {
                rgba.push(rng() as u8);
                rgba.push(rng() as u8);
                rgba.push(rng() as u8);
                rgba.push(rng() as u8);
            }
            RgbaBitmap::new(w, h, rgba).unwrap()
        };

        // 1) tint：随机色相 + hue=0 no-op。
        let src = mk();
        let mut a = src.clone();
        modular::tint_inplace(&mut a, 120.0);
        let b = modular::tint_bitmap(&src, 120.0);
        assert_eq!(a.rgba, b.rgba, "tint_inplace 与 tint_bitmap 逐位不一致");
        let mut a0 = src.clone();
        modular::tint_inplace(&mut a0, 0.0);
        assert_eq!(a0.rgba, src.rgba, "tint_inplace(hue=0) 必须是 no-op");

        // 2) defringe：随机图含低α近白/高α/完全透明像素。
        let mut a = src.clone();
        modular::defringe_inplace(&mut a);
        let b = modular::defringe_white(&src);
        assert_eq!(a.rgba, b.rgba, "defringe_inplace 与 defringe_white 逐位不一致");

        // 3) composite：含 α=0 填充白场景（原地版必须与原版一样把 RGB 清零）。
        let bottom = mk();
        let top = mk();
        let mut a = bottom.clone();
        modular::alpha_composite_into(&mut a, &top).unwrap();
        let b = modular::alpha_composite(&bottom, &top).unwrap();
        assert_eq!(
            a.rgba, b.rgba,
            "alpha_composite_into 与 alpha_composite 逐位不一致（含 α=0 RGB 清零口径）"
        );
        // 尺寸不匹配：返回 None 且 bottom 原样（与原版 None 语义对齐）。
        let tall = RgbaBitmap::new(w, h + 1, vec![255u8; ((w * (h + 1)) * 4) as usize]).unwrap();
        let mut a = bottom.clone();
        assert!(modular::alpha_composite_into(&mut a, &tall).is_none());
        assert_eq!(a.rgba, bottom.rgba, "尺寸不匹配时 bottom 不得被改写");
    }

    /// ★ 睡眠武器决策三态（2026-12-12 用户口径）：首觉随机、连续觉（醒来后无输入）
    /// 延续上一觉、有过输入后重抽；JSON 固定方案不经随机与延续。决策是纯查询，
    /// 状态写入在入睡段（tick 内）。
    #[test]
    fn sleep_weapon_decision_continues_on_consecutive_sleep() {
        let cfg = enabled_config();
        let m = KeyboardPetModule::new(&cfg);
        let mut beh = behavior::Behavior {
            sleep_weapon: behavior::SleepWeaponMode::Random,
            ..Default::default()
        };
        // 固定熵：boot_seed=0、now=0 → roll_u64(0, 0x511EF) 确定 → 结果可复现。
        m.boot_seed.set(0);
        let fresh = m.decide_sleep_weapon(&beh, 0.0);
        assert!(matches!(
            fresh,
            tee::SleepWeapon::Hide | tee::SleepWeapon::Back | tee::SleepWeapon::Hold
        ));
        // 连续觉（醒来后无输入又睡）：延续上一觉，不重抽。
        m.input_since_wake.set(false);
        m.last_sleep_weapon.set(Some(tee::SleepWeapon::Back));
        assert_eq!(
            m.decide_sleep_weapon(&beh, 42.0),
            tee::SleepWeapon::Back,
            "连续觉必须延续上一觉方案"
        );
        // 有过真实输入 → 重新随机（返回合法三选一即可；与延续口径互斥）。
        m.input_since_wake.set(true);
        let again = m.decide_sleep_weapon(&beh, 42.0);
        assert!(matches!(
            again,
            tee::SleepWeapon::Hide | tee::SleepWeapon::Back | tee::SleepWeapon::Hold
        ));
        // JSON 固定方案：直接返回，不走随机与延续。
        beh.sleep_weapon = behavior::SleepWeaponMode::Hold;
        m.input_since_wake.set(false);
        m.last_sleep_weapon.set(Some(tee::SleepWeapon::Hide));
        assert_eq!(
            m.decide_sleep_weapon(&beh, 0.0),
            tee::SleepWeapon::Hold,
            "固定方案必须无视连续觉延续"
        );
    }

    /// ★ 键盘显隐（2026-12-12 用户口径）：键盘只在打字工作态出现，非按键状态一律收起。
    /// 睡眠(sleep_back)/旁观待机/走动/跑跳都不画；打字态画；人没回到中心不画。
    #[test]
    fn keyboard_visible_only_in_typing_state() {
        let cfg = enabled_config();
        let m = KeyboardPetModule::new(&cfg);
        // 默认 Idle、无输入 → 旁观待机，不画键盘。
        m.action.set(KeyboardPetAction::Idle);
        assert!(!m.keyboard_visible(), "旁观待机不该有键盘");
        // 睡眠（sleep_back 方案）：action 仍是 Idle，但 sleeping=true → 不画。
        m.debug_force_sleep(1);
        assert!(!m.keyboard_visible(), "睡眠不该有键盘");
        // 睡醒回 Idle，走动/跑/跳 → 不画。
        m.sleeping.set(false);
        for a in [
            KeyboardPetAction::Wander,
            KeyboardPetAction::Run,
            KeyboardPetAction::Jump,
        ] {
            m.action.set(a);
            assert!(!m.keyboard_visible(), "走动/跑/跳不该有键盘");
        }
        // 打字态 → 画。
        m.action.set(KeyboardPetAction::Type);
        assert!(m.keyboard_visible(), "打字态应有键盘");
        // 打字态但人还没回到中心 → 不画（往回走途中闪键盘 bug）。
        m.wander_x.set(20.0);
        assert!(!m.keyboard_visible(), "人没到位时不该闪键盘");
    }

    /// ★ 切枪动画真实触发链（2026-12-12）：常驻武器时间槽跨档的瞬间记录动画起点；
    /// 启动首帧槽位未跨不触发；动画随时间过期；debug 注入可回放中帧。
    #[test]
    fn weapon_switch_anim_starts_on_slot_change() {
        let cfg = enabled_config();
        let mut m = KeyboardPetModule::new(&cfg);
        let mk = |ms: f64| Tick {
            raw_ms: ms as f32,
            smooth_ms: ms as f32,
            dt_ms: 16.0,
            elapsed_ms: ms,
        };
        m.tick(&mk(0.0), &cfg, &None);
        assert_eq!(
            m.weapon_switch_start.get(),
            f64::NEG_INFINITY,
            "启动首帧槽位未跨不触发"
        );
        // 隔离随包动作表的随机抽签：新增空闲手势后，t=0 可能恰好抽到攻击把武器轮换锁住；
        // 本测试只验证常驻武器时间槽跨档的真实触发链。
        m.actions.replace(Vec::new());
        *m.attack.borrow_mut() = None;
        m.weapon_rot_lock_until.set(0.0);
        m.tick(&mk(props::WEAPON_ROTATE_MS as f64 + 1.0), &cfg, &None);
        assert_eq!(
            m.held_weapon.get(),
            props::Weapon::Gun,
            "跨槽后常驻武器应轮换到下一把"
        );
        let t = m.weapon_switch_start.get();
        assert!(
            (t - (props::WEAPON_ROTATE_MS as f64 + 1.0)).abs() < 1.0,
            "换枪瞬间应记录动画起点"
        );
        m.tick(&mk(props::WEAPON_ROTATE_MS as f64 + 501.0), &cfg, &None);
        assert!(m.weapon_switch_anim().is_none(), "动画应随时间过期(500ms窗)");
        m.debug_weapon_switch(100.0);
        assert!(m.weapon_switch_anim().is_some(), "切枪中帧应有动画参数");
    }

    /// ★ 攻击后摇锁（2026-12-12 用户实测"榴弹炮后摇没结束就切成激光枪"）：
    /// 攻击期间 + ATTACK_MS+后摇缓冲内 held_weapon 锁在攻击武器、禁止 auto_weapon
    /// 轮换；锁过后才按槽位换枪。
    #[test]
    fn weapon_rotation_waits_for_attack_recovery() {
        let cfg = enabled_config();
        let mut m = KeyboardPetModule::new(&cfg);
        let mk = |ms: f64| Tick {
            raw_ms: ms as f32,
            smooth_ms: ms as f32,
            dt_ms: 16.0,
            elapsed_ms: ms,
        };
        // t=45001 落在 slot 3（榴弹炮 45~60s）。先钉时钟再触发榴弹攻击，
        // 使攻击后摇锁按该时刻起算。
        let t0 = 45_001.0;
        m.now_ms.set(t0);
        m.start_attack(Some(props::Weapon::Grenade));
        assert_eq!(m.held_weapon.get(), props::Weapon::Grenade, "攻击武器即常驻武器");
        // 攻击结束后但仍在后摇缓冲内：槽位即便已走到激光，也不许换。
        let during_tail = t0 + props::ATTACK_MS + props::WEAPON_ROT_LOCK_TAIL_MS - 100.0;
        m.now_ms.set(during_tail);
        m.tick(&mk(during_tail), &cfg, &None);
        assert_eq!(
            m.held_weapon.get(),
            props::Weapon::Grenade,
            "后摇缓冲内不该切成激光枪"
        );
        // 锁过期后：轮换恢复，槽位 evolve 到激光（60s+）→ 换成激光。
        // 先模拟 draw 里 attack_now() 到点清掉攻击状态（测试不跑 draw）。
        let after = 60_100.0;
        m.now_ms.set(after);
        let _ = m.attack_now();
        m.tick(&mk(after), &cfg, &None);
        assert_eq!(
            m.held_weapon.get(),
            props::Weapon::Laser,
            "后摇结束后应正常轮换到当前槽位武器"
        );
    }

    /// ★ 切枪动画时机（2026-12-12）：武器不可见时（打字/睡眠）槽位照常轮换，但
    /// 不记录动画起点——否则动画在不可见期过期，显示出来时旋转已归零（用户报）。
    #[test]
    fn weapon_switch_anim_skipped_when_weapon_hidden() {
        let cfg = enabled_config();
        let mut m = KeyboardPetModule::new(&cfg);
        let mk = |ms: f64| Tick {
            raw_ms: ms as f32,
            smooth_ms: ms as f32,
            dt_ms: 16.0,
            elapsed_ms: ms,
        };
        // 打字态：武器不显示；跨槽瞬间不应记录动画起点（但槽位照常轮换）。
        m.action.set(KeyboardPetAction::Type);
        m.tick(&mk(props::WEAPON_ROTATE_MS as f64 + 1.0), &cfg, &None);
        assert_eq!(
            m.held_weapon.get(),
            props::Weapon::Gun,
            "不可见时槽位仍照常轮换"
        );
        assert_eq!(
            m.weapon_switch_start.get(),
            f64::NEG_INFINITY,
            "武器不可见时跨槽不应起播切枪动画"
        );
        // 睡眠态（收起）同理。
        m.action.set(KeyboardPetAction::Idle);
        m.debug_force_sleep(0); // Hide
        m.tick(&mk(props::WEAPON_ROTATE_MS as f64 * 2.0 + 1.0), &cfg, &None);
        assert_eq!(
            m.weapon_switch_start.get(),
            f64::NEG_INFINITY,
            "睡眠收起态跨槽不应起播切枪动画"
        );
    }

    #[test]
    fn modular_skin_slices_raw_png_into_parts() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/Keyboard");
    // ★ 用"保留独立眼"的入口：这条测试验的是**切图正确性**（尺寸、镜像关系），
    //   而生产路径在合并图齐备时会把独立眼位图释放掉（那是死数据，见下面那条测试）。
    let skin = modular::load_keep_standalone_eyes(
        &root,
        &modular::SkinIds {
            skin: "default",
            layout: "",
            hue: 0.0,
            style: super::keyboard::KeyboardPetStyle::builtin(),
            compact: false,
            key_size: 73.0,
        },
    )
    .expect("tee-default 模块化加载")
    .expect("随包皮肤应存在");
    let s = &skin;
    assert_eq!((s.body.bmp.w, s.body.bmp.h), (96, 96), "身体从 3×3 格切出");
    assert_eq!(
        (s.hands["left"].bmp.w, s.hands["left"].bmp.h),
        (32, 32),
        "手从 1×1 格切出"
    );
    // 6 种表情 × 2（原图 + `_m` 水平镜像，右眼用）：官方 RenderTee6 右眼是镜像 quad。
    assert_eq!(s.eyes.len(), 12, "六种表情各含原图与右眼镜像图");
    assert!(s.eyes.values().all(|e| e.bmp.w == 32 && e.bmp.h == 32));
    let normal = s.eyes["normal"].bmp.as_ref();
    let normal_m = s.eyes["normal_m"].bmp.as_ref();
    assert_eq!(
        &hand3d::flip_h(normal),
        normal_m,
        "右眼必须是左眼的水平镜像"
    );
    let fb = s.feet_rest.get("front").expect("前脚");
    assert_eq!(
        (fb.bmp.w, fb.bmp.h),
        (192, 96),
        "静止脚也用高分辨率源（与走动脚同款），不再降到 64×32——否则旋转后糊"
    );
    assert_eq!(s.hands_rest.len(), 2, "双手静止规格（左右各一）");
    // 键盘板来自虚拟键盘的默认布局（game）：有字母键、有尺寸。
    let kb = s.kb_layout.as_ref().expect("模块化皮肤应带键盘板");
    assert!(kb.keys.len() > 10, "游戏布局键位数：{}", kb.keys.len());
    assert!(kb.width > 100.0 && kb.height > 40.0);
    assert!(
        kb.keys.iter().any(|k| k.code == KeyCode::Char('w')),
        "应含 W"
    );
}

/// 生产路径：合并图齐备时**独立眼位图被释放**，但**键必须齐全**。
///
/// ★ 为什么能释放：渲染端 `draw_tee` 优先走合并图
///   （`eyes_pair.get(state).or_else(|| eyes_pair.get("normal"))`），只要 `eyes_pair`
///   非空，两只独立眼 quad 的回退分支就永远不会执行 —— 独立眼（原图 + 右眼镜像
///   共 12 张）是**死数据**，twintri 下 160×160×12 = 1.23 MB，占皮肤部件的 42%。
///
/// ★ 键不能删：表情状态判定走 `skin.eyes.contains_key(state)`，与像素无关。
#[test]
fn modular_releases_standalone_eyes_when_merged_pairs_exist() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/Keyboard");
    let skin = modular::load(
        &root,
        &modular::SkinIds {
            skin: "default",
            layout: "",
            hue: 0.0,
            style: super::keyboard::KeyboardPetStyle::builtin(),
            compact: false,
            key_size: 73.0,
        },
    )
    .expect("tee-default 模块化加载")
    .expect("随包皮肤应存在");
    let s = &skin;
    assert!(!s.eyes_pair.is_empty(), "随包皮肤应能合出双眼图");
    assert_eq!(s.eyes.len(), 12, "六种表情各含原图与右眼镜像图的**键**");
    assert!(
        s.eyes.values().all(|e| e.bmp.w == 1 && e.bmp.h == 1),
        "合并图齐备时独立眼位图应已释放为 1×1 占位"
    );
    assert_eq!(s.eyes_pair.len(), 6, "每个状态各一张合并图");
    // 合并图本身仍是真图（不是占位）。
    assert!(
        s.eyes_pair.values().all(|e| e.bmp.w > 1 && e.bmp.h > 1),
        "合并图必须保留真实像素"
    );
}

/// UHD 图集（0.7，360px/格）：身体/眼睛按**原生分辨率**烘到显示上限，不再压回 96px。
/// 压回 canonical 再放大正是"尺寸一大就糊"的根因（1px 描边在 96px 上只剩 1px）。
#[test]
fn modular_skin_keeps_native_detail_up_to_the_bake_cap() {
    // 2×2 格 × 128px = 256×256 的合成图集足够区分"原生保留"与"压回 canonical"。
    let cell = 128u32;
    let raw = RgbaBitmap::new(
        cell * 8,
        cell * 4,
        vec![255; (cell * 8 * cell * 4 * 4) as usize],
    )
    .unwrap();
    // 身体 3×3 格 = 384px，在上限 400 以内 → 原样保留。
    let body = modular::cut_rect_hi(&raw, (0, 0, 3, 3), (modular::BODY_BAKE, modular::BODY_BAKE))
        .expect("身体");
    assert_eq!((body.w, body.h), (384, 384), "UHD 身体应保留原生分辨率");
    // 眼睛 1×1 格 = 128px，在上限 160 以内 → 原样保留。
    let eye = modular::cut_rect_hi(&raw, (2, 3, 1, 1), (modular::EYE_BAKE, modular::EYE_BAKE))
        .expect("眼睛");
    assert_eq!((eye.w, eye.h), (128, 128), "UHD 眼睛应保留原生分辨率");
    // 超过上限时按上限缩（不然一张 2880×1440 的皮肤会白占 3MB/部件）。
    let big_cell = 256u32;
    let big = RgbaBitmap::new(
        big_cell * 8,
        big_cell * 4,
        vec![255; (big_cell * 8 * big_cell * 4 * 4) as usize],
    )
    .unwrap();
    let capped = modular::cut_rect_hi(&big, (0, 0, 3, 3), (modular::BODY_BAKE, modular::BODY_BAKE))
        .expect("身体");
    assert_eq!((capped.w, capped.h), (400, 400), "超过上限必须缩到烘焙上限");
}

/// 重复键（按住自动重复）不叠加计数。
#[test]
fn repeated_keydown_does_not_double_count() {
    let cfg = enabled_config();
    let mut m = KeyboardPetModule::new(&cfg);
    let t = Tick {
        raw_ms: 16.0,
        smooth_ms: 16.0,
        dt_ms: 16.0,
        elapsed_ms: 0.0,
    };
    for _ in 0..5 {
        m.tick(
            &t,
            &cfg,
            &Some(InputEvent::KeyDown {
                key: KeyCode::Char('a'),
                mods: Default::default(),
                repeated: true,
                time_ms: 0,
            }),
        );
    }
    assert_eq!(m.left_held, 0, "自动重复的 KeyDown 不算新按下");
}
/// ★ 动画补帧档必须 ≤ 32ms：windui 的消息循环只在 `due <= HIRES_MAX_MS(32)` 时
/// 把系统定时器分辨率提到 1ms（`platform/win32/mod.rs`）。33ms 会落在低分辨率区，
/// 等待被默认 ~15.6ms tick 向上取整成 31/47ms 来回抖（名义 30fps、实测 21–32fps）。
/// 这条钉死"再有人把 33 写回来就红"，并顺带核对 16ms 在 60Hz 屏上 due=16.67 → 60fps。
#[test]
fn anim_cadence_is_under_the_hires_timer_threshold() {
    const HIRES_MAX_MS: u32 = 32; // 与 wind-ui platform/win32/mod.rs 同值
    let ask = super::ANIM_FRAME_MS;
    assert!(
        ask <= HIRES_MAX_MS,
        "动画补帧 {ask}ms 超过 HIRES 阈值 {HIRES_MAX_MS}ms：定时器不提分辨率，帧距会被 tick 量化"
    );
    // 60Hz 屏上真实 due = max(16.67, ask)；必须仍 ≤ 阈值，否则 60fps 拿不到。
    let due_60hz = (1000.0 / 60.0_f64).max(f64::from(ask));
    assert!(due_60hz <= f64::from(HIRES_MAX_MS), "60Hz 下 due={due_60hz} 超阈值");
    assert!(due_60hz < 20.0, "60Hz 下帧距应稳定在 ~16.7ms：{due_60hz}");
}

/// DDNet 姿态与睡眠：空闲 >30s 入睡（入睡立即冒第一枚官方 zzz，此后每 5s 重放；
/// zzz 的 2s 动画播放期间要连续帧），任何键鼠活动唤醒。
#[test]
fn sleep_enters_after_idle_and_wakes_on_input() {
    let cfg = enabled_config();
    let mut m = KeyboardPetModule::new(&cfg);
    // 本测试只验睡眠/唤醒的帧门，不关心眨眼/闲逛的轮询拍——它们被睡眠分支的
    // 提前返回盖住；入睡在 tick_tee 抽签之前置位、睡眠中也不抽签，action 全程
    // Idle，唤醒后走 dirty 边沿判据（Some(0)）。
    m.skin = Some(parts_skin_with_eyes(&["normal"]));
    m.skin_id = cfg.keyboard_pet.skin.clone(); // 让 ensure_skin 早退，不被默认皮肤覆盖
    let t = Tick {
        raw_ms: 16.0,
        smooth_ms: 16.0,
        dt_ms: 16.0,
        elapsed_ms: 0.0,
    };
    m.tick(&t, &cfg, &None);
    assert!(!m.sleeping.get(), "刚启用不该睡");
    // 概率入睡（唯一 sleep_chance）：站定抽签命中 → 入睡；入睡当帧 dirty（第一枚 zzz
    // 立即触发）→ 立即出帧，边沿消费后 zzz 官方表情（2s 动画）播放中要 33ms 连续帧。
    let mut beh = m.behavior.get();
    for c in [&mut beh.wander_chance, &mut beh.run_chance, &mut beh.idle_chance,
              &mut beh.attack_chance, &mut beh.hook_chance, &mut beh.jump_chance,
              &mut beh.sit_chance] {
        *c = 0;
    }
    beh.sleep_chance = 100;
    m.behavior.set(beh);
    let mut late = t;
    late.elapsed_ms = 2_060.0;
    m.action.set(KeyboardPetAction::Idle);
    m.last_activity.set(2_060.0); // resting_sit=false，可进抽签
    m.decide_ms.set(0.0);
    m.recover_until.set(0.0);
    m.sleep_rest_until.set(0.0);
    m.tick(&late, &cfg, &None);
    assert!(m.sleeping.get(), "概率抽签应入睡");
    // 入睡当帧 zzz 段在 tick_tee 之前跑（那时还没睡），下一帧才冒第一枚 zzz → 立即出帧，
    // 边沿消费后 zzz 官方表情（2s 动画）播放中要连续帧。
    let mut zzz_tick = late;
    zzz_tick.elapsed_ms = 2_061.0;
    m.tick(&zzz_tick, &cfg, &None);
    assert_eq!(m.next_change_ms(), Some(0), "首枚 zzz 触发要立即出帧");
    assert_eq!(
        m.next_change_ms(),
        Some(super::ANIM_FRAME_MS),
        "睡眠中 zzz 表情动画播放中要连续帧（250ms 会把摆动/淡出跳掉）"
    );
    m.now_ms.set(2_061.0 + 2_100.0);
    assert_eq!(
        m.next_change_ms(),
        Some(250),
        "zzz 表情播完回 250ms 低频上飘轮询"
    );
    // 任何活动 → 唤醒
    m.record_activity();
    assert!(!m.sleeping.get(), "活动应唤醒");
    // 唤醒本身置 dirty（→Some(0)）；若同帧冒了表情，emote 动画接管为连续帧，
    // 两者都是"立即出帧"，功能等价。
    assert!(
        matches!(m.next_change_ms(), Some(0) | Some(super::ANIM_FRAME_MS)),
        "唤醒瞬间要立即出帧"
    );
}

/// ★ 自动醒来契约：冒够 max_zzz 枚 zzz 自动醒来，连睡计数 +1、设清醒期。
/// 入睡本身走概率抽签（另测），这里用 enter_sleep 直接进入以专测"醒"这一段。
#[test]
fn sleep_auto_wakes_after_max_zzz_and_rests_before_resleeping() {
    let cfg = enabled_config();
    let mut m = KeyboardPetModule::new(&cfg);
    m.skin = Some(parts_skin_with_eyes(&["normal"]));
    m.skin_id = cfg.keyboard_pet.skin.clone();
    let mut beh = m.behavior.get();
    beh.sleep_zzz_every_ms = 5_000.0;
    beh.sleep_max_zzz = 3;
    beh.sleep_wake_rest_ms = 8_000.0;
    m.behavior.set(beh);
    let tick = |ms: f64| Tick {
        raw_ms: 16.0,
        smooth_ms: 16.0,
        dt_ms: 16.0,
        elapsed_ms: ms,
    };

    // 概率入睡进入（emote_next_zzz=1000），下一帧起才冒 zzz（zzz 段在 tick_tee 之前）。
    m.enter_sleep(1_000.0, beh);
    assert!(m.sleeping.get());
    assert_eq!(m.sleep_streak.get(), 0, "首次入睡不计连睡");

    // 1.1s / 6s / 11s 各冒一枚 → count=3 触发自动醒来，连睡计数 +1。
    m.tick(&tick(1_100.0), &cfg, &None);
    assert_eq!(m.sleep_zzz_count.get(), 1, "第 1 枚 zzz");
    m.tick(&tick(6_100.0), &cfg, &None);
    assert_eq!(m.sleep_zzz_count.get(), 2, "第 2 枚 zzz");
    assert!(m.sleeping.get(), "还没冒够，仍在睡");
    m.tick(&tick(11_100.0), &cfg, &None);
    assert!(!m.sleeping.get(), "冒够 3 枚应自动醒来");
    assert_eq!(m.sleep_streak.get(), 1, "自动醒后连睡计数 +1");
    assert_eq!(m.sleep_rest_until.get(), 11_100.0 + 8_000.0, "醒来设 8s 清醒期");
    // 真实输入清零连睡计数。
    m.record_activity();
    assert_eq!(m.sleep_streak.get(), 0, "真实输入清零连睡计数");
}

/// max_zzz=0 = 无限睡（老行为），冒再多 zzz 也不自动醒。
#[test]
fn sleep_max_zzz_zero_means_never_auto_wake() {
    let cfg = enabled_config();
    let mut m = KeyboardPetModule::new(&cfg);
    m.skin = Some(parts_skin_with_eyes(&["normal"]));
    m.skin_id = cfg.keyboard_pet.skin.clone();
    let mut beh = m.behavior.get();
    beh.sleep_zzz_every_ms = 5_000.0;
    beh.sleep_max_zzz = 0;
    m.behavior.set(beh);
    let tick = |ms: f64| Tick {
        raw_ms: 16.0,
        smooth_ms: 16.0,
        dt_ms: 16.0,
        elapsed_ms: ms,
    };
    m.enter_sleep(1_000.0, beh);
    for s in [6_000.0, 11_000.0, 21_000.0, 41_000.0] {
        m.tick(&tick(s), &cfg, &None);
        assert!(m.sleeping.get(), "max_zzz=0 时 {s}ms 仍应在睡");
    }
}
/// `_shared` 这类共享资源目录不是皮肤：配置里混进来时回落**随包出厂形象**
/// （现为 `twintri`），且不再每帧重试刷 WARN（实测 build 配置里真的混进过）。
#[test]
fn ensure_skin_falls_back_on_underscore_prefix() {
    let mut cfg = enabled_config();
    cfg.keyboard_pet.skin = "_shared".into();
    let mut m = KeyboardPetModule::new(&cfg);
    assert!(m.ensure_skin(&cfg), "回落出厂形象应成功加载");
    assert_eq!(m.skin_id, "twintri", "_shared 请求要落到随包出厂形象");
}

// ─── 鼠标 → 键名 ───
/// 鼠标按下要进 `held`（键盘板按它高亮鼠标件，落键手按它定位）。
#[test]
fn mouse_down_registers_held_code() {
    let cfg = enabled_config();
    let mut m = KeyboardPetModule::new(&cfg);
    let t = Tick {
        raw_ms: 16.0,
        smooth_ms: 16.0,
        dt_ms: 16.0,
        elapsed_ms: 0.0,
    };
    let down = Some(InputEvent::MouseDown {
        button: crate::core::events::MouseButton::Left,
        x: 0,
        y: 0,
        time_ms: 0,
    });
    m.tick(&t, &cfg, &down);
    assert_eq!(
        m.held.get("MouseLeft"),
        Some(&(KeyCode::MouseLeft, 1)),
        "鼠标左键应登记为 MouseLeft"
    );
    let up = Some(InputEvent::MouseUp {
        button: crate::core::events::MouseButton::Left,
        x: 0,
        y: 0,
        time_ms: 0,
    });
    m.tick(&t, &cfg, &up);
    assert!(!m.held.contains_key("MouseLeft"), "抬起后要移出 held");
}

// ─── 表情轮换 ───

/// 确定性强度表：关闭邻档溢出，每档只留一枚指定符号，让频率→表情的断言可精确钉住。
fn fixed_emotion_table(symbols: &[&str]) -> behavior::TypingEmotion {
    let mut te = behavior::TypingEmotion {
        neighbor_spill: 0.0,
        ..Default::default()
    };
    for (l, name) in te.levels.iter_mut().zip(symbols.iter()) {
        l.emotes = vec![((*name).to_string(), 1)];
    }
    te
}

fn parts_skin_with_eyes(states: &[&str]) -> PartsSkin {
    let bmp = || Rc::new(RgbaBitmap::new(1, 1, vec![0; 4]).unwrap());
    let part = || PartImage {
        bmp: bmp(),
        x: 0.0,
        y: 0.0,
        s: 1.0,
    };
    let mut eyes = HashMap::new();
    for s in states {
        eyes.insert(s.to_string(), part());
    }
    PartsSkin {
        canvas: (200, 100),
        body: part(),
        eyes,
        // 测试夹具不预烘合并双眼图：渲染端走"两只独立 quad"老路径，
        // 既有的眼睛像素断言不受影响。合并图路径由 modular 加载测试单独覆盖。
        eyes_pair: HashMap::new(),
        hands: HashMap::new(),
        hands_rest: HashMap::new(),
        feet_back: None,
        feet_front: None,
        feet_hr: None,
        feet_rest: HashMap::new(),
        scene: (612, 410),
        kb_layout: None,
    }
}

/// 抽签进入 Idle 时按 `sit_chance` 掷签写 `sit_allowed`（坐下概率的真实入口）。
/// ★ 抽签已哈希化（2026-12-12 复核 P1-1），无法再手推"now=2060 → r=60"；改扫时间戳：
/// `sit_allowed=true` 只会由 Idle 抽签写入，可作"抽中 Idle"的观察信号。
#[test]
fn draw_idle_rolls_sit_chance() {
    let mut cfg = enabled_config();
    // skin id 与 cfg 一致 → ensure_skin 的 test_injected 命中，不会重载 behavior
    // （否则它用 default.json 的 sit_chance=20 覆盖我们要注入的值）。
    cfg.keyboard_pet.skin = "sit-roll".into();
    let mut m = KeyboardPetModule::new(&cfg);
    m.skin = Some(parts_skin_with_eyes(&["normal"]));
    m.skin_id = "sit-roll".into();
    let mk = |ms: f64| Tick {
        raw_ms: ms as f32,
        smooth_ms: ms as f32,
        dt_ms: 16.0,
        elapsed_ms: ms,
    };
    let setup = |m: &KeyboardPetModule, sit: u32, ms: f64| {
        let beh = behavior::Behavior {
            sit_chance: sit,
            sleep_chance: 0, // 关闭概率入睡，扫描不被睡姿打断
            ..Default::default()
        };
        m.behavior.set(beh);
        m.action.set(KeyboardPetAction::Idle);
        m.last_activity.set(ms); // 刚活动过：resting_sit=false，能进抽签分支
        m.decide_ms.set(0.0);
        m.recover_until.set(0.0);
        m.sleep_rest_until.set(0.0);
    };
    // sit_chance=0：无论如何不许坐。
    setup(&m, 0, 2060.0);
    for k in 0..200u64 {
        let ms = 2060.0 + k as f64 * 137.0; // 互质步长扫不同哈希
        m.sit_allowed.set(false);
        m.decide_ms.set(0.0);
        setup(&m, 0, ms);
        m.tick(&mk(ms), &cfg, &None);
        assert!(!m.sit_allowed.get(), "sit_chance=0：抽到 Idle 也不许坐");
        assert!(!m.sleeping.get(), "sleep_chance=0 不该入睡");
    }
    // sit_chance=100：只要抽中 Idle 必许坐——扫到出现过即证明信号可达。
    let mut saw_idle_draw = false;
    for k in 0..200u64 {
        let ms = 2060.0 + k as f64 * 137.0;
        m.sit_allowed.set(false);
        setup(&m, 100, ms);
        m.decide_ms.set(0.0);
        m.tick(&mk(ms), &cfg, &None);
        if m.sit_allowed.get() {
            saw_idle_draw = true;
            break;
        }
    }
    assert!(saw_idle_draw, "sit_chance=100：扫描窗口内应抽到 Idle 且必许坐");
}

/// ★ 入睡纳入活动抽签池（2026-12-12）：sleep_chance>0 时站定抽签可入睡，
/// sleep_chance=0 永不主动入睡；达连睡上限后本轮强制不睡（sleep_w=0）。
#[test]
fn sleep_comes_from_activity_roulette_not_timer() {
    let mut cfg = enabled_config();
    cfg.keyboard_pet.skin = "sleep-roll".into();
    let mut m = KeyboardPetModule::new(&cfg);
    m.skin = Some(parts_skin_with_eyes(&["normal"]));
    m.skin_id = "sleep-roll".into();
    let t = Tick { raw_ms: 16.0, smooth_ms: 16.0, dt_ms: 16.0, elapsed_ms: 2060.0 };

    // 其它概率全 0、只留 sleep_chance=12：站定抽签必入睡。
    let mut beh = behavior::Behavior::default();
    for c in [&mut beh.wander_chance, &mut beh.run_chance, &mut beh.idle_chance,
              &mut beh.attack_chance, &mut beh.hook_chance, &mut beh.jump_chance,
              &mut beh.sit_chance] {
        *c = 0;
    }
    beh.sleep_chance = 12;
    beh.sleep_streak_max = 3;
    m.behavior.set(beh);
    m.action.set(KeyboardPetAction::Idle);
    m.sleeping.set(false);
    m.last_activity.set(2060.0); // resting_sit=false，能进抽签分支
    m.decide_ms.set(0.0);
    m.recover_until.set(0.0);
    m.sleep_rest_until.set(0.0);
    m.tick(&t, &cfg, &None);
    assert!(m.sleeping.get(), "sleep_chance 唯一概率时应入睡");

    // sleep_chance=0：任何时刻都不主动入睡。
    let mut beh2 = behavior::Behavior::default();
    for c in [&mut beh2.wander_chance, &mut beh2.run_chance, &mut beh2.idle_chance,
              &mut beh2.attack_chance, &mut beh2.hook_chance, &mut beh2.jump_chance] {
        *c = 0;
    }
    beh2.sleep_chance = 0;
    m.behavior.set(beh2);
    m.sleeping.set(false);
    m.wake_up(t.elapsed_ms); // 清睡姿
    m.last_activity.set(t.elapsed_ms);
    m.decide_ms.set(0.0);
    m.recover_until.set(0.0);
    m.sleep_rest_until.set(0.0);
    m.tick(&t, &cfg, &None);
    assert!(!m.sleeping.get(), "sleep_chance=0 永不主动入睡");
}

/// ★ 连睡上限（2026-12-12）：streak 达上限时本轮抽签强制不睡，必须先活动。
#[test]
fn sleep_streak_cap_forces_activity() {
    let mut cfg = enabled_config();
    cfg.keyboard_pet.skin = "sleep-cap".into();
    let mut m = KeyboardPetModule::new(&cfg);
    m.skin = Some(parts_skin_with_eyes(&["normal"]));
    m.skin_id = "sleep-cap".into();
    let t = Tick { raw_ms: 16.0, smooth_ms: 16.0, dt_ms: 16.0, elapsed_ms: 2060.0 };
    let mut beh = behavior::Behavior::default();
    for c in [&mut beh.wander_chance, &mut beh.run_chance, &mut beh.idle_chance,
              &mut beh.attack_chance, &mut beh.hook_chance, &mut beh.jump_chance,
              &mut beh.sit_chance] {
        *c = 0;
    }
    beh.sleep_chance = 100;
    beh.sleep_streak_max = 3;
    m.behavior.set(beh);
    m.action.set(KeyboardPetAction::Idle);
    m.sleeping.set(false);
    m.last_activity.set(2060.0);
    m.decide_ms.set(0.0);
    m.recover_until.set(0.0);
    m.sleep_rest_until.set(0.0);
    // streak 已达上限 → sleep_w=0 → 本轮不睡。
    m.sleep_streak.set(3);
    m.tick(&t, &cfg, &None);
    assert!(!m.sleeping.get(), "连睡达上限应强制不睡、先活动");
}

/// ★ 弹道光尾（2026-12-12）：枪弹 = 头部 + 2 颗更小更暗的尾迹（见 particles 测试），
/// 这里确保随包枪械开火确实请求了 Bullet 粒子（有飞出去的东西）。
#[test]
fn gun_fire_requests_bullet_particles() {
    let cfg = Config::default();
    let m = KeyboardPetModule::new(&cfg);
    assert_eq!(m.particles.borrow().pending_len(), 0);
    m.start_attack(Some(props::Weapon::Gun));
    // Muzzle + Bullet 两类请求。
    assert!(
        m.particles.borrow().pending_len() >= 2,
        "枪开火应请求 muzzle+bullet"
    );
}

    /// ★ 概率入睡必须遵守活动等待门槛（2026-12-12）：打字滞留期内不抽签、不入睡。
#[test]
fn probability_sleep_respects_activity_wait_gate() {
    let mut cfg = enabled_config();
    cfg.keyboard_pet.skin = "sleep-gate".into();
    let mut m = KeyboardPetModule::new(&cfg);
    m.skin = Some(parts_skin_with_eyes(&["normal"]));
    m.skin_id = "sleep-gate".into();
    let mut beh = behavior::Behavior::default();
    for c in [&mut beh.wander_chance, &mut beh.run_chance, &mut beh.idle_chance,
              &mut beh.attack_chance, &mut beh.hook_chance, &mut beh.jump_chance] {
        *c = 0;
    }
    beh.sleep_chance = 100;
    m.behavior.set(beh);
    // 打字态刚松手（kb_last_ms 很近）：滞留期内不抽签。
    m.now_ms.set(2_000.0);
    m.kb_last_ms.set(2_000.0);
    m.action.set(KeyboardPetAction::Type);
    m.sleeping.set(false);
    m.decide_ms.set(0.0);
    let t = Tick { raw_ms: 16.0, smooth_ms: 16.0, dt_ms: 16.0, elapsed_ms: 2_000.0 };
    m.tick(&t, &cfg, &None);
    assert!(!m.sleeping.get(), "打字滞留期内不该入睡（活动等待门槛）");
}

/// ★ 发呆停留：抽到 Idle 后，下次决策时刻应推到 now + idle_hold（几秒），
/// 而不是普通的 decide_min/span（1.8~3.5s）——这样"走到某处停下发呆几秒才继续"。
/// ★ 抽签哈希化后无法手推 r：改扫时间戳，用 `sit_allowed`（sit_chance=100 时只有
/// Idle 抽签会写）作"抽中 Idle"信号；idle_hold 抬到 9000 与普通 1000 完全可分。
#[test]
fn idle_draw_holds_for_idle_hold_duration() {
    let mut cfg = enabled_config();
    cfg.keyboard_pet.skin = "idle-hold".into();
    let mut m = KeyboardPetModule::new(&cfg);
    m.skin = Some(parts_skin_with_eyes(&["normal"]));
    m.skin_id = "idle-hold".into();
    let mk = |ms: f64| Tick {
        raw_ms: ms as f32,
        smooth_ms: ms as f32,
        dt_ms: 16.0,
        elapsed_ms: ms,
    };
    let beh = behavior::Behavior {
        idle_hold_min_ms: 9000.0,
        idle_hold_span_ms: 0.0, // 固定 9s，与非 Idle 的 ≤1000+span 完全可分
        decide_min_ms: 1000.0, // 普通间隔明显更短，便于区分
        sit_chance: 100, // 抽中 Idle 必写 sit_allowed → 观察信号
        sleep_chance: 0,
        ..Default::default()
    };
    m.behavior.set(beh);
    let mut found = false;
    for k in 0..200u64 {
        let ms = 2060.0 + k as f64 * 137.0;
        m.sit_allowed.set(false);
        m.action.set(KeyboardPetAction::Idle);
        m.last_activity.set(ms);
        m.decide_ms.set(0.0);
        m.recover_until.set(0.0);
        m.sleep_rest_until.set(0.0);
        m.tick(&mk(ms), &cfg, &None);
        if m.sit_allowed.get() {
            found = true;
            let held = m.decide_ms.get() - ms;
            assert!(
                (held - 9000.0).abs() < 1.0,
                "发呆应停留 9s（idle_hold），实际 {held:.0}ms；不能用普通 decide 1s"
            );
            break;
        }
    }
    assert!(found, "扫描窗口内应抽到 Idle（idle_chance=25）");
}

/// ★ 手部弹簧稳定性：真实 33ms 帧（以及 50ms 大帧）下必须单调趋近目标、不过冲、
/// 不发散。这是"手被改出问题（来回抖/飞出去）"的根因——显式欧拉在 ω=40 + 33ms
/// 已接近稳定边界，闭式解对任意 dt 都稳。逐帧断言位置始终在 [起点,目标] 区间内。
#[test]
fn hand_spring_is_stable_at_real_frame_intervals() {
    use super::tee::crit_damped_spring_step;
    for dt_ms in [16.0f32, 33.0, 50.0] {
        let dt = dt_ms / 1000.0;
        let omega = 40.0f32;
        let target = 100.0f32;
        let (mut pos, mut vel) = (0.0f32, 0.0f32);
        for _ in 0..60 {
            let (np, nv) = crit_damped_spring_step(pos, vel, target, omega, dt);
            assert!(
                np >= -0.01 && np <= target + 0.01,
                "dt={dt_ms}ms 下弹簧过冲/发散：pos={np}"
            );
            pos = np;
            vel = nv;
        }
        assert!(
            (pos - target).abs() < 0.5,
            "dt={dt_ms}ms 下 60 帧后应收敛到目标：pos={pos}"
        );
    }
}

/// ★ 事件链路：真实 KeyDown/KeyUp 必须驱动手的归属（assign/release），
/// 否则"持久记忆 + 停留窗"这套机制在运行时根本不会被触发（测试直接调方法测不到断链）。
#[test]
fn key_events_drive_hand_assignment() {
    let cfg = enabled_config();
    let mut m = KeyboardPetModule::new(&cfg);
    m.set_screen(ScreenRect::new(0, 0, 1000, 800));
    m.skin = Some(parts_skin_with_eyes(&["normal"]));
    m.skin_id = "hand-events".into();
    m.now_ms.set(1000.0);

    let key = KeyCode::Char('a');
    m.tick(
        &Tick { raw_ms: 1000.0, smooth_ms: 1000.0, dt_ms: 16.0, elapsed_ms: 1000.0 },
        &cfg,
        &Some(InputEvent::KeyDown { key, mods: Default::default(), repeated: false, time_ms: 0 }),
    );
    // 按住后：某一只手记住了 KeyA，且 down=true。
    let keys = m.hand_key.borrow();
    let down = m.hand_key_down.get();
    assert!(
        (keys[0].as_deref() == Some("KeyA") && down[0]) || (keys[1].as_deref() == Some("KeyA") && down[1]),
        "KeyDown 应让某只手记住 KeyA 并 down：{keys:?} {down:?}"
    );
    drop(keys);

    m.tick(
        &Tick { raw_ms: 1016.0, smooth_ms: 1016.0, dt_ms: 16.0, elapsed_ms: 1016.0 },
        &cfg,
        &Some(InputEvent::KeyUp { key, mods: Default::default(), time_ms: 16 }),
    );
    // 松开后：该手 down=false（但 keyId/t0 保留供停留窗使用）。
    let keys = m.hand_key.borrow();
    let down = m.hand_key_down.get();
    let holder = if keys[0].as_deref() == Some("KeyA") { 0 } else { 1 };
    assert!(!down[holder], "KeyUp 应清掉持有手的 down 标志");
    assert!(keys[holder].as_deref() == Some("KeyA"), "keyId 应保留（停留窗用）");
}

/// QQ 弹由走动的真实速度驱动：进入 Wander 后 tick 推进，形变应激活；
/// 静止松开后回弹到中性；活跃期帧门必须连续补帧（否则回弹卡成幻灯片）。
#[test]
fn jelly_driven_by_walk_and_demands_frames_while_active() {
    let cfg = enabled_config();
    let mut m = KeyboardPetModule::new(&cfg);
    m.skin = Some(parts_skin_with_eyes(&["normal"]));
    m.skin_id = "jelly-walk".into();
    m.blink_next.set(1.0e9); // 眨眼推远，单看 jelly 的续帧贡献
    m.action.set(KeyboardPetAction::Wander);
    m.dir.set(1.0);
    let mut now = 0.0f64;
    for _ in 0..20 {
        now += 16.0;
        m.tick(&Tick { raw_ms: 16.0, smooth_ms: 16.0, dt_ms: 16.0, elapsed_ms: now }, &cfg, &None);
    }
    assert!(m.jelly_deform.get().is_active(), "走动应驱动 jelly 形变");
    let wake = m.next_change_ms().expect("jelly 活跃期要连续补帧");
    assert!(wake <= 33, "jelly 活跃期帧门应 ≤33ms，实际 {wake}");
    // "静止回弹到中性"由 jelly.rs 的 deformation_relaxes_back_to_neutral_after_stop
    // 单测钉死（纯弹簧，不受行为状态机抽签干扰）。
}

/// ★ 心情符号是眼睛表情的唯一真源：play_emote 任何符号都按 DDNet 官方关联
/// 自动派生表情，调用方不再硬编码 set_reactive_eye。JSON actions 里的 emote 也走这条。
#[test]
fn play_emote_derives_eye_state_from_symbol() {
    let cfg = enabled_config();
    let mut m = KeyboardPetModule::new(&cfg);
    m.skin = Some(parts_skin_with_eyes(&[
        "normal", "happy", "angry", "pain", "surprise",
    ]));
    let eye = |m: &KeyboardPetModule| m.expression_now(&cfg, m.skin.as_ref().unwrap());

    // 音符 → happy（官方 EYES/HEARTS/MUSIC → EMOTE_HAPPY）
    m.now_ms.set(1000.0);
    m.play_emote(emote::Emote::Music);
    assert_eq!(eye(&m), "happy");
    // 恶魔 → angry（官方 DEVILTEE → EMOTE_ANGRY）
    m.now_ms.set(1100.0);
    m.play_emote(emote::Emote::Deviltee);
    assert_eq!(eye(&m), "angry");
    // 爱心 → happy
    m.now_ms.set(1200.0);
    m.play_emote(emote::Emote::Hearts);
    assert_eq!(eye(&m), "happy");
    // 惊讶 → surprise
    m.now_ms.set(1300.0);
    m.play_emote(emote::Emote::Exclamation);
    assert_eq!(eye(&m), "surprise");
    // zzz → BLINK 组：清掉覆盖回 normal + 触发闭眼压扁（图案不变）
    m.now_ms.set(1400.0);
    m.play_emote(emote::Emote::Zzz);
    assert_eq!(eye(&m), "normal", "blink 组复位到 normal 眼图");
    assert!(m.eyes_closed(), "blink 组应触发闭眼压扁");
}

/// JSON 权重池的 emote 条目经 apply_fired → play_emote 也自动派生表情。
#[test]
fn json_emote_action_derives_eye_state() {
    let cfg = enabled_config();
    let mut m = KeyboardPetModule::new(&cfg);
    m.skin = Some(parts_skin_with_eyes(&["normal", "pain"]));
    m.now_ms.set(1000.0);
    // 模拟 JSON 抽中 oop 符号（官方 → pain），走 apply_fired 的真实入口。
    let fired = actions::Fired {
        op: Some(actions::Op::Emote(emote::Emote::Oop)),
        emote: None,
        duration_ms: 0.0,
    };
    m.apply_fired(1000.0, &fired);
    assert_eq!(
        m.expression_now(&cfg, m.skin.as_ref().unwrap()),
        "pain",
        "JSON emote 符号应自动派生官方眼睛表情"
    );
}

/// ★ 合并双眼图不能丢眼：左眼珠 + 镜像右眼珠都要保留。
/// blit 若用直接覆盖（copy_from_slice），右眼的透明边缘会抹掉左眼珠——
/// 这正是"眼睛只剩一半/一只"的根因。用带透明背景的合成眼图钉死。
#[test]
fn joined_eye_pair_keeps_both_eyeballs() {
    let w = 160u32;
    let mk = |color: [u8; 4]| {
        let mut px = vec![0u8; (w * w * 4) as usize];
        // 眼珠：中心 70..90 的方块，不透明；其余透明（模拟 DDNet eye sprite 的透明边距）。
        for y in 70..90u32 {
            for x in 70..90u32 {
                let i = ((y * w + x) * 4) as usize;
                px[i..i + 4].copy_from_slice(&color);
            }
        }
        RgbaBitmap::new(w, w, px).unwrap()
    };
    let left = mk([255, 0, 0, 255]); // 左眼珠=红
    let mirrored = mk([0, 0, 255, 255]); // 镜像右眼珠=蓝
    let pair = modular::join_eye_pair(&left, &mirrored).expect("拼图应成功");

    let at = |x: u32, y: u32| -> [u8; 4] {
        let i = ((y * pair.w + x) * 4) as usize;
        let mut c = [0u8; 4];
        c.copy_from_slice(&pair.rgba[i..i + 4]);
        c
    };
    // 半眼距 = 160*0.1875 = 30；左眼珠在合并图 x=0+80=80，
    // 右眼图贴 x=2*half_sep=60，其眼珠在合并图 x=60+80=140。
    let left_ball = at(80, 80);
    let right_ball = at(60 + 80, 80);
    assert!(left_ball[3] > 0, "左眼珠应保留（alpha={}），不能被右眼透明边缘抹掉", left_ball[3]);
    assert!(right_ball[3] > 0, "右眼珠应保留（alpha={}）", right_ball[3]);
}

/// 合并双眼图几何（QQ 弹单 quad 的地基）：左眼 + 镜像右眼按官方眼距拼成一张宽图，
/// 宽 = EYE_BAKE*1.375、高 = EYE_BAKE；半眼距 = EYE_BAKE*0.1875（=0.075*BaseSize）。
#[test]
fn joined_eye_pair_geometry_matches_official_separation() {
    let eye = RgbaBitmap::new(16, 16, vec![255; 16 * 16 * 4]).unwrap(); // 纯白便于数像素
    let mirror = eye.clone();
    let pair = modular::join_eye_pair(&eye, &mirror).expect("拼图应成功");
    // 半眼距 = 16*0.1875 = 3；宽 = 16 + 2*3 = 22，高 = 16。
    assert_eq!((pair.w, pair.h), (22, 16));
    // 两眼中心（局部 x=8 与 x=14）中点 = 11 = 图宽/2，即整图中心正好落在身体中心。
    assert_eq!((8 + 14) / 2, (pair.w / 2) as i32);
    // 裸尺寸不符时拒绝（不静默画错图）。
    let other = RgbaBitmap::new(8, 8, vec![0; 8 * 8 * 4]).unwrap();
    assert!(modular::join_eye_pair(&eye, &other).is_none());
}

/// 合并双眼图是 QQ 弹变形的前提：皮肤加载时每种表情都要烘一张（真实模块化皮肤）。
#[test]
fn modular_skin_bakes_joined_eye_pair_per_state() {
    let base = std::env::temp_dir().join(format!("curseen_kbpet_jelly_pair_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let _ = std::fs::create_dir_all(base.join("skins"));
    let shipped = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/Keyboard");
    assert!(std::fs::copy(shipped.join("skins/default.png"), base.join("skins/jelly.png")).is_ok());
    let ids = modular::SkinIds {
        skin: "jelly",
        layout: "",
        hue: 0.0,
        style: super::keyboard::KeyboardPetStyle::builtin(),
        compact: false,
        key_size: 73.0,
    };
    // ★ 用"保留独立眼"的入口：这条断言要拿**原眼宽度**去核对合并图宽度公式，
    //   而生产路径在合并图齐备时已把独立眼位图释放成 1×1 占位（那是死数据）。
    let skin = match modular::load_keep_standalone_eyes(&base, &ids) {
        Ok(Some(s)) => s,
        Ok(None) => panic!("模块化加载应返回皮肤，不是 None"),
        Err(e) => panic!("模块化加载应成功：{e}"),
    };
    let pair = skin.eyes_pair.get("normal").expect("normal 合并图应烘好");
    let eye = skin.eyes.get("normal").expect("normal 原眼");
    // 合并图宽 = 单眼宽 × 1.375（左右眼 + 官方眼距），高与单眼相同。
    // 不写死 220：cut_rect_hi 原生小于 EYE_BAKE 时原样返回（tee-default 即如此）。
    assert_eq!(pair.bmp.w, eye.bmp.w + 2 * ((eye.bmp.w as f32 * 0.1875).round() as u32));
    assert_eq!(pair.bmp.h, eye.bmp.h);
    assert_eq!(skin.eyes_pair.len(), skin.eyes.len() / 2, "每个状态各一张合并图");
    let _ = std::fs::remove_dir_all(&base);
}

/// auto 表情：眼睛跟随强度表命中档的符号官方映射（高频 angry、中频 happy、
/// 低频 normal），阈值与符号都读 typing_emotion 配置。
#[test]
fn auto_expression_follows_typing_frequency() {
    let cfg = enabled_config();
    let m = KeyboardPetModule::new(&cfg);
    m.expr_mode.set(2);
    // 关邻档 + 每档单符号：强度1 zzz(blink→normal)、强度2 hearts(happy)、
    // 强度3 exclamation(surprise)、强度4 oop(pain)、强度5 deviltee(angry)。
    m.typing_emotion.replace(fixed_emotion_table(&[
        "zzz", "hearts", "exclamation", "oop", "deviltee",
    ]));
    let skin = parts_skin_with_eyes(&["normal", "happy", "angry", "surprise", "pain"]);
    // 高频：10 次间隔 1ms → 窗口内 cps≈10 → 强度5 → angry 眼
    for i in 0..10 {
        m.now_ms.set(1000.0 + i as f64);
        m.record_activity();
    }
    assert_eq!(m.expression_now(&cfg, &skin), "angry");
    // 时间推走：全部落出 1s 窗口 → 无命中 → normal
    m.now_ms.set(1000.0 + 3000.0);
    assert_eq!(m.expression_now(&cfg, &skin), "normal");
    // 中频：3 次间隔 300ms → 窗口内 cps≈3 → 强度2 → happy 眼
    for i in 0..3 {
        m.now_ms.set(4000.0 + i as f64 * 300.0);
        m.record_activity();
    }
    assert_eq!(m.expression_now(&cfg, &skin), "happy");
    // 再推走 2s → normal
    m.now_ms.set(4000.0 + 3_000.0);
    assert_eq!(m.expression_now(&cfg, &skin), "normal");
}

/// 光标移动只算"活动"，**不算打字**：每秒几十次的 MouseMove 若进打字频率窗口，
/// 光是划鼠标就会刷出 music 表情、auto 表情也会跳 angry。
#[test]
fn cursor_movement_is_activity_but_not_typing() {
    let cfg = enabled_config();
    let mut m = KeyboardPetModule::new(&cfg);
    m.now_ms.set(5000.0);
    for i in 0..12 {
        let x = if i % 2 == 0 { 100.0 } else { 200.0 };
        m.set_cursor(x, 100.0);
    }
    assert!(
        m.key_times.borrow().is_empty(),
        "鼠标移动不该进打字频率窗口：{:?}",
        m.key_times.borrow()
    );
    assert!(m.emote_play.borrow().is_none(), "划鼠标不该触发 music 表情");
    assert_eq!(m.last_activity.get(), 5000.0, "仍要刷新活动时钟");

    // 键盘连击才计入：高频 → 强度5 → 愤怒系符号（官方 Deviltee → angry）。
    // 注入关邻档的强度表钉死强度5符号。
    // 2026-12-20 表情间隔新规：首键的低档反应会占住冷却；持续快速连打跨过最短升级间隔
    // （escalate_min_gap_ms=3000）后，更高强度才能提前于完整冷却触发。这里每 1ms 一发、
    // 连打 3.001s → 在 8001ms 时 cps≈64→强度5>上次强度1 且 gap=3000ms → Deviltee。
    m.typing_emotion
        .replace(fixed_emotion_table(&["zzz", "hearts", "exclamation", "oop", "deviltee"]));
    for i in 0..3001u64 {
        m.now_ms.set(5000.0 + i as f64 + 1.0);
        m.record_activity();
    }
    assert_eq!(
        m.emote_play.borrow().as_ref().map(|(e, _)| *e),
        Some(emote::Emote::Deviltee)
    );
}

/// cycle 表情：按固定顺序轮换，间隔由 cycle_ms 决定。
#[test]
fn cycle_expression_rotates_in_order() {
    let cfg = enabled_config();
    let m = KeyboardPetModule::new(&cfg);
    m.expr_mode.set(1);
    m.cycle_ms.set(1000);
    let skin = parts_skin_with_eyes(&["normal", "happy", "angry"]);
    m.now_ms.set(0.0);
    assert_eq!(m.expression_now(&cfg, &skin), "normal");
    m.now_ms.set(1000.0);
    assert_eq!(m.expression_now(&cfg, &skin), "happy");
    m.now_ms.set(2000.0);
    assert_eq!(m.expression_now(&cfg, &skin), "angry");
    m.now_ms.set(3000.0);
    assert_eq!(m.expression_now(&cfg, &skin), "normal", "轮换要回绕");
}

/// ★ 默认叠加：fixed+normal 下"空闲后首键"也要冒惊讶眼 + 感叹号——这是
/// "眼睛随按键变"的核心，用户不再需要手动切到 auto 模式。
#[test]
fn idle_first_key_shows_surprise_eyes_and_exclamation() {
    let cfg = enabled_config();
    let mut m = KeyboardPetModule::new(&cfg);
    m.now_ms.set(10_000.0);
    m.last_activity.set(5_000.0); // 空闲 5s，超过 SURPRISE_IDLE_MS
    m.skin = Some(parts_skin_with_eyes(&["normal", "happy", "angry", "surprise"]));
    // 清空强度表的符号池：让本次只有"空闲首键惊讶"兜底生效，隔离出惊讶语义。
    let mut te = behavior::TypingEmotion::default();
    for l in &mut te.levels {
        l.emotes.clear();
    }
    m.typing_emotion.replace(te);
    assert_eq!(
        m.expression_now(&cfg, m.skin.as_ref().unwrap()),
        "normal",
        "事件前是固定 normal"
    );
    m.record_activity();
    assert_eq!(
        m.expression_now(&cfg, m.skin.as_ref().unwrap()),
        "surprise"
    );
    assert_eq!(
        m.emote_play.borrow().as_ref().map(|(e, _)| *e),
        Some(emote::Emote::Exclamation)
    );
    // 闪现到点自动回落，不会把 fixed 的 normal 永久顶掉
    m.now_ms.set(10_000.0 + REACTIVE_EYE_MS + 1.0);
    assert_eq!(m.expression_now(&cfg, m.skin.as_ref().unwrap()), "normal");
}

/// ★ 连敲 → 愤怒；即便在 fixed 模式也生效（默认叠加的判据）。
/// 连敲发 Deviltee（DDNet 官方→EMOTE_ANGRY），表情由符号派生；频率覆盖首键惊讶。
#[test]
fn typing_burst_shows_angry_eyes_in_fixed_mode() {
    let cfg = enabled_config();
    let mut m = KeyboardPetModule::new(&cfg);
    m.skin = Some(parts_skin_with_eyes(&["normal", "happy", "angry", "surprise"]));
    m.emote_last_bounce.set(0.0);
    // 高频连敲 → cps 落在强度 5（≥6.5/s）→ 愤怒系符号（官方→angry）。
    // 窗口 1000ms，间隔 50ms：敲到第 15 下时窗口内约 20 下 → cps≈20（强度5）。
    // 关掉邻档溢出以钉死强度 5；符号池只留 Deviltee 让断言确定。
    let mut te = behavior::TypingEmotion {
        neighbor_spill: 0.0,
        ..Default::default()
    };
    let top = te.levels.last_mut().unwrap();
    top.emotes = vec![("deviltee".to_string(), 1)];
    m.typing_emotion.replace(te);
    // 2026-12-20：首键惊讶/低档反应先占冷却，随后以 50ms 间隔持续快敲约 3.25s。
    // 跨过最短升级间隔 escalate_min_gap_ms=3000ms 时，窗口内 cps≈20→强度5>上次强度1，
    // 允许提前于完整冷却(10s)触发 → Deviltee 盖过固定 normal。
    for i in 0..65 {
        m.now_ms.set(10_000.0 + i as f64 * 50.0);
        m.record_activity();
    }
    assert_eq!(
        m.expression_now(&cfg, m.skin.as_ref().unwrap()),
        "angry",
        "持续快敲达到升级间隔后命中强度 5，愤怒必须盖过固定 normal"
    );
    assert_eq!(
        m.emote_play.borrow().as_ref().map(|(e, _)| *e),
        Some(emote::Emote::Deviltee),
        "强度 5 抽愤怒系符号（官方→angry），符号与表情一致"
    );
}

/// ★ 鼠标左右键与键盘同口径计入操作频率：连点右键也能把 cps 顶到高强度档，
/// 冒出愤怒系符号（用户拍板：打字速度左右键都算）。
#[test]
fn mouse_left_right_count_toward_emotion_intensity() {
    let cfg = enabled_config();
    let mut m = KeyboardPetModule::new(&cfg);
    m.skin = Some(parts_skin_with_eyes(&["normal", "angry"]));
    let mut te = behavior::TypingEmotion {
        neighbor_spill: 0.0,
        ..Default::default()
    };
    let top = te.levels.last_mut().unwrap();
    top.emotes = vec![("deviltee".to_string(), 1)];
    m.typing_emotion.replace(te);
    // 2026-12-20：以 50ms 间隔持续连点右键约 3.25s。首键先触发低档反应；跨过最短升级间隔
    // 3000ms 时 cps≈20→强度5>上次强度1，提前于完整冷却触发 Deviltee。
    for i in 0..65 {
        m.now_ms.set(20_000.0 + i as f64 * 50.0);
        m.record_click();
    }
    assert_eq!(
        m.emote_play.borrow().as_ref().map(|(e, _)| *e),
        Some(emote::Emote::Deviltee),
        "鼠标左右键必须计入频率窗口，持续快连点同样触发高强度愤怒"
    );
}

/// JSON 动作的 `op:"eyes"` 优先于事件联动——显式动作不能被按键事件顶掉。
#[test]
fn json_eye_override_beats_reactive_eye() {
    let cfg = enabled_config();
    let mut m = KeyboardPetModule::new(&cfg);
    m.now_ms.set(1000.0);
    m.skin = Some(parts_skin_with_eyes(&["normal", "surprise", "pain"]));
    m.set_reactive_eye("surprise", 1000.0);
    *m.eye_override.borrow_mut() = Some(("pain".to_string(), 0.0));
    assert_eq!(m.expression_now(&cfg, m.skin.as_ref().unwrap()), "pain");
}

/// 撞墙搭配的痛苦眼走同一条事件覆盖通道：能被渲染，也能按时回落。
#[test]
fn reactive_pain_eye_renders_and_expires() {
    let cfg = enabled_config();
    let mut m = KeyboardPetModule::new(&cfg);
    m.now_ms.set(1000.0);
    m.skin = Some(parts_skin_with_eyes(&["normal", "pain"]));
    m.set_reactive_eye("pain", 1000.0);
    assert_eq!(m.expression_now(&cfg, m.skin.as_ref().unwrap()), "pain");
    m.now_ms.set(1000.0 + REACTIVE_EYE_MS + 1.0);
    assert_eq!(m.expression_now(&cfg, m.skin.as_ref().unwrap()), "normal");
}

/// cycle/auto 模式必须给帧门报周期唤醒，否则表情永远不动。
///
/// ★ 有皮肤就永远有**眨眼轮询**：空闲帧门 ≤500ms 醒一拍（`next_change_ms` 的
/// 眨眼分支），闲逛抽签/眨眼/表情全靠它推进。报 `None` 会把渲染线程睡死，
/// 宠物冻成贴纸——"fixed：静止零功耗"是 tee_mode 时代的口径（当时用非 tee
/// 皮肤把行为分支排除掉），tee_mode 删除后作废。故先把下一次眨眼推远，
/// 单看表情模式自己的贡献。
#[test]
fn expression_modes_demand_periodic_frames() {
    let cfg = enabled_config();
    let mut m = KeyboardPetModule::new(&cfg);
    m.skin = Some(parts_skin_with_eyes(&["normal"]));
    m.skin_id = "t".into();
    m.dirty.set(false);
    m.blink_next.set(1.0e9); // 眨眼推远：500ms 轮询是它设的地板，别盖住表情贡献
    m.now_ms.set(100.0);
    // fixed：不轮换表情，只剩眨眼轮询拍——绝不 None（None = 睡死帧门）
    assert_eq!(
        m.next_change_ms(),
        Some(500),
        "fixed 模式空闲也要有眨眼轮询拍；None 会睡死帧门把宠物冻住"
    );
    // cycle：轮换点进 500ms 地板内时，唤醒必须被拉到轮换点（表情不许迟到超过一拍）
    m.expr_mode.set(1);
    m.cycle_ms.set(6000);
    m.now_ms.set(5600.0);
    let w = m.next_change_ms().expect("cycle 要有周期唤醒");
    assert!(
        (399..=400).contains(&w),
        "距 6000ms 轮换点应剩 ~400ms，得到 {w}"
    );
    // auto：活跃期把唤醒拉到下次频率重估（≤500ms；此处 idle=9800ms，剩 200ms 到瞌睡阈值）
    m.expr_mode.set(2);
    m.now_ms.set(9000.0);
    m.last_activity.set(9000.0 - 9_800.0);
    assert_eq!(
        m.next_change_ms(),
        Some(200),
        "活跃期 500ms 重估/瞌睡阈值拍"
    );
    // auto：瞌睡（>10s 无活动）后不再报表达重估拍，但眨眼轮询照旧
    m.now_ms.set(29_000.0);
    assert_eq!(
        m.next_change_ms(),
        Some(500),
        "瞌睡后表达重估消失，眨眼轮询照旧（不是静止零功耗）"
    );
}

// ── 从 temp/ddnet 小测试融合过来的逐帧判据 ──

#[test]
fn idle_pose_stands_still_instead_of_marching() {
    let a = tee_pose(KeyboardPetAction::Idle, 0.0, 1.0);
    let b = tee_pose(KeyboardPetAction::Idle, 0.63, 1.0);
    assert_eq!(a.body.1, -4.0, "base 的身体下沉要保留");
    assert_eq!(a.foot_b, (-7.0, 10.0, 0.0), "IDLE 后脚站定");
    assert_eq!(a.foot_f, (7.0, 10.0, 0.0), "IDLE 前脚站定");
    assert_eq!(a.foot_b, b.foot_b, "站立不能继续倒脚");
    assert_eq!(a.foot_f, b.foot_f);
}

#[test]
fn walk_interpolates_and_run_is_mirrored() {
    let mid = tee_pose(KeyboardPetAction::Wander, 0.1, 1.0);
    // WALK.back_foot 在 0.0=8、0.2=-8，中点应为 0（再加 base 的 y=10）。
    assert!((mid.foot_b.0).abs() < 1e-5, "x={}", mid.foot_b.0);
    assert!((mid.foot_b.1 - 10.0).abs() < 1e-5);
    let right = tee_pose(KeyboardPetAction::Run, 0.4, 1.0);
    let left = tee_pose(KeyboardPetAction::Run, 0.6, -1.0);
    assert!((right.foot_b.0 + left.foot_b.0).abs() < 1e-4);
    assert!((right.foot_f.0 + left.foot_f.0).abs() < 1e-4);
    assert!((right.foot_b.1 - left.foot_b.1).abs() < 1e-4);
    assert!((right.foot_b.2 + left.foot_b.2).abs() < 1e-4);
}

#[test]
fn keyframes_wrap_seamlessly_and_empty_track_is_zero() {
    for track in [
        &ANIM_WALK_BODY,
        &ANIM_WALK_FOOT_B,
        &ANIM_RUN_FOOT_B,
        &ANIM_RUN_LEFT_FOOT_F,
    ] {
        let a = track.eval(0.0);
        let b = track.eval(1.0);
        assert!((a.0 - b.0).abs() < 1e-5 && (a.1 - b.1).abs() < 1e-5 && (a.2 - b.2).abs() < 1e-5);
    }
    assert_eq!(AnimTrack { frames: &[] }.eval(0.4), (0.0, 0.0, 0.0));
}

#[test]
fn walk_pose_ignores_direction_in_foot_frames() {
    // content.py 只有一套 walk（players.cpp 不按朝向选择）——向左的"反放感"由
    // **递减的相位**表达。历史实现按 dir 镜像脚位 x/角度，得到与游戏完全不同的
    // 帧序（镜像正放 ≠ 原图倒放），这条锁住"不再镜像"。
    let a = tee_pose(KeyboardPetAction::Wander, 0.42, 1.0);
    let b = tee_pose(KeyboardPetAction::Wander, 0.42, -1.0);
    assert_eq!(a.foot_b, b.foot_b, "walk 脚帧不得随朝向镜像");
    assert_eq!(a.foot_f, b.foot_f);
    assert_eq!(a.body, b.body);
}

/// ★ 走/跑关键帧绝对值锚点（2026-12-12 复核 P1-3）：现有四条测试全是性质断言
///（首尾连续/中点为零/镜像对称），把 ±8 改成 ±6 也全绿——只有离屏探针兜底。
/// 这里对 WALK/RUN 各钉 3 个采样点的**官方绝对值**（真源 = QmClient
/// `datasrc/content.py:518-587`，逐值核对过），渲染常量改动必须红一条。
/// 浮点用 1e-4 容差：关键帧插值 f32 有尾数噪声（-0.19999999）。
#[test]
fn walk_run_keyframes_match_official_values() {
    let close = |got: (f32, f32, f32), want: (f32, f32, f32), tag: &str| {
        for (g, w, ax) in [(got.0, want.0, 'x'), (got.1, want.1, 'y'), (got.2, want.2, 'r')] {
            assert!(
                (g - w).abs() < 1e-4,
                "{tag} 轴{ax}: got {g} want {w}"
            );
        }
    };
    // walk（content.py:518-538）。
    let w = tee_pose(KeyboardPetAction::Wander, 0.2, 1.0);
    close(w.foot_b, (-8.0, 10.0, 0.0), "walk back@0.2");
    let w4 = tee_pose(KeyboardPetAction::Wander, 0.4, 1.0);
    close(w4.foot_b, (-10.0, 6.0, 0.2), "walk back@0.4");
    close(w4.foot_f, (4.0, 6.0, -0.2), "walk front@0.4");
    let w6 = tee_pose(KeyboardPetAction::Wander, 0.6, 1.0);
    close(w6.foot_b, (-8.0, 2.0, 0.3), "walk back@0.6");
    // run_right（content.py:566-587）。
    let r = tee_pose(KeyboardPetAction::Run, 0.0, 1.0);
    close(r.foot_b, (-18.0, 2.0, 0.27), "run_right back@0");
    close(r.foot_f, (11.0, 7.5, -0.05), "run_right front@0");
    let r4 = tee_pose(KeyboardPetAction::Run, 0.4, 1.0);
    close(r4.foot_b, (13.0, 5.5, -0.05), "run_right back@0.4");
    // run_left（content.py:543-564）：x/角度取反、帧串反放。
    let rl = tee_pose(KeyboardPetAction::Run, 0.0, -1.0);
    close(rl.foot_b, (18.0, 2.0, -0.27), "run_left back@0");
}

#[test]
fn gait_phase_runs_backwards_when_moving_left() {
    // 官方判据：WalkTime = fmod(Position.x, 100) **随位置符号**变化——向左移动时
    // 相位递减、动画倒放（run_left 轨道正是按"倒着播"烘的关键帧）。丢符号用恒
    // 正速度推相位，向左跑时整套腿循环反着放（肉眼像在倒着跑）。
    let mut cfg = enabled_config();
    cfg.keyboard_pet.skin = "t-gait".into();
    let skin = parts_skin_with_eyes(&["normal"]);
    let mut m = KeyboardPetModule::new(&cfg);
    m.set_screen(ScreenRect::new(0, 0, 1000, 800));
    m.skin = Some(skin);
    m.skin_id = "t-gait".into();
    m.action.set(KeyboardPetAction::Wander);
    m.dir.set(-1.0);
    m.gait_phase.set(0.5);
    // walk_speed=55 / walk_period=37：0.1s 位移 → 相位 ±0.1486。
    let step =
        behavior::Behavior::default().walk_speed * 0.1 / behavior::Behavior::default().walk_period;
    let t = Tick {
        raw_ms: 16.0,
        smooth_ms: 16.0,
        dt_ms: 100.0,
        elapsed_ms: 100.0,
    };
    m.tick(&t, &cfg, &None);
    let back = (0.5 - step).rem_euclid(1.0);
    assert!(
        (m.gait_phase.get() - back).abs() < 1e-9,
        "向左移动相位必须倒放：{} 期望 {back}",
        m.gait_phase.get()
    );
    m.dir.set(1.0);
    m.tick(&t, &cfg, &None);
    let fwd = (back + step).rem_euclid(1.0);
    assert!(
        (m.gait_phase.get() - fwd).abs() < 1e-9,
        "向右移动相位正放：{} 期望 {fwd}",
        m.gait_phase.get()
    );
}

#[test]
fn gait_phase_advances_by_distance_not_wall_clock() {
    // 速度 = 步幅周期 → 每秒正好一个循环；增量式在换向/变速时不跳格。
    // 数值取缺省行为方案的 walk_speed / walk_period（与 behaviors/default.json 同值）。
    let (speed, period) = (
        behavior::Behavior::default().walk_speed,
        behavior::Behavior::default().walk_period,
    );
    let mut p = 0.0;
    for _ in 0..30 {
        p = advance_gait_phase(p, speed, period, 0.5 / 30.0);
    }
    let expected = (speed * 0.5 / period) % 1.0;
    assert!(
        (p - expected).abs() < 1e-9,
        "phase={p}, expected={expected}"
    );
    p = advance_gait_phase(0.98, speed, period, 0.1);
    let wrapped = (0.98 + speed * 0.1 / period) % 1.0;
    assert!(
        (p - wrapped).abs() < 1e-9,
        "应回绕而不是越界：{p} != {wrapped}"
    );
}

#[test]
fn tee_mode_draws_pre_rotated_feet() {
    use crate::core::draw::{DrawCmd, DrawList};

    let cfg = enabled_config();
    let mut skin = parts_skin_with_eyes(&["normal"]);
    let foot = || PartImage {
        bmp: Rc::new(RgbaBitmap::new(4, 2, vec![0; 32]).unwrap()),
        x: 0.0,
        y: 0.0,
        s: 1.0,
    };
    skin.feet_back = Some(foot());
    skin.feet_front = Some(foot());
    let mut m = KeyboardPetModule::new(&cfg);
    m.set_screen(ScreenRect::new(0, 0, 1000, 800));
    m.skin = Some(skin);
    m.skin_id = "test-rot".into();
    m.action.set(KeyboardPetAction::Wander);
    m.gait_phase.set(0.4);
    let mut dl = DrawList::new();
    m.draw(&mut dl, &cfg);
    // 补丁 101：正对画面走 DDNet 的"一张原始脚纹理 + 旋转 quad"，不再预烘 49 角度表。
    let raw_feet = dl.images().iter().filter(|b| b.w == 4 && b.h == 2).count();
    assert_eq!(raw_feet, 2, "前后脚都应画原始脚图（4×2），不预烘正方形");
    let rotated = dl
        .cmds()
        .iter()
        .filter(|c| matches!(c, DrawCmd::Image { angle, .. } if angle.abs() >= 1e-6))
        .count();
    assert!(
        rotated >= 2,
        "走动中的前后脚都应带旋转角度（实际 {rotated} 条），否则脚不跟着步态转"
    );
}
/// ★ 脚尖朝向：本作脚图有方向性，朝左走必须用水平镜像变体（否则脚尖一直朝右）。
/// 判据落在纯函数 `feet_flip_for_dir`：朝左镜像、朝右原图，且坐姿朝左也镜像。
#[test]
fn feet_flip_follows_facing_direction() {
    use super::tee::feet_flip_for_dir;
    assert!(!feet_flip_for_dir(1.0), "朝右走：脚用原图（脚尖朝右）");
    assert!(feet_flip_for_dir(-1.0), "朝左走：脚用镜像图（脚尖朝左）");
    assert!(!feet_flip_for_dir(0.0), "方向为 0 时不镜像");
}
/// 测试用键盘板：两颗 1u 键（A/B），板 100×60。
fn test_board() -> board::PetBoard {
    let key = |code: KeyCode, name: &str, base: &str, x: f32| board::PetKey {
        def: crate::modules::virtual_keyboard::layout::KeyDef::new(code, base, &base.to_uppercase()),
        code,
        held_name: Some(name.to_string()),
        base: base.to_string(),
        shift: base.to_uppercase(),
        caps: true,
        role: "key.input.alpha".into(),
        rect: Rect::new(x, 10.0, 40.0, 40.0),
        poly: None,
    };
    board::PetBoard {
        keys: vec![
            key(KeyCode::Char('a'), "KeyA", "A", 8.0),
            key(KeyCode::Char('b'), "KeyB", "B", 52.0),
        ],
        backdrop: None,
        indicator: None,
        width: 100.0,
        height: 60.0,
        unit: 40.0,
        style: super::keyboard::KeyboardPetStyle::builtin(),
        // 夹具不关心鼠标位移钳制（无鼠标件，None = 钳制归零不生效）。
        mouse_home: None,
        keys_home: None,
    }
}

/// 键盘板确实画在人物下方：按住 KeyA 时有一颗键帽用按下色，且图例按 180° 倒置。
#[test]
fn tee_mode_draws_keyboard_and_lights_held_key() {
    use crate::core::draw::{DrawCmd, Paint};

    let cfg = enabled_config();
    let mut skin = parts_skin_with_eyes(&["normal"]);
    skin.kb_layout = Some(test_board());
    skin.scene = (612, 362);
    let mut m = KeyboardPetModule::new(&cfg);
    // 屏幕取 2200 宽：出厂 28% 窗宽 ≈ 616px ≈ 场景 1:1。图例显隐是二值开关
    // （show_legends 入参，2026-12-15 起不再按字号可读线整板隐藏），宽度只影响
    // 观感不影响这条测试的判据；见 `key_legends_follow_show_legends_switch`。
    m.set_screen(ScreenRect::new(0, 0, 2200, 1400));
    m.skin = Some(skin);
    m.skin_id = "test-kb".into();
    m.held.insert("KeyA".into(), (KeyCode::Char('a'), 1));
    let mut dl = DrawList::new();
    m.draw(&mut dl, &cfg);

    let pressed = Argb(0xFBFF00CA); // 内建按下色（2026-12-11 出厂默认：黄 #FBFF00CA）
    let lit = dl.cmds().iter().any(|c| {
        matches!(
            c,
            DrawCmd::Fill {
                paint: Paint::Solid(color, _),
                ..
            } if *color == pressed
        )
    });
    assert!(lit, "按住 KeyA 时键帽必须用按下色");
    // ★ 键盘板大背景已去掉（用户口径）：不该再有旧外框填充色 0xFF161A20。
    let has_big_bg = dl.cmds().iter().any(|c| {
        matches!(
            c,
            DrawCmd::Fill { paint: Paint::Solid(color, _), .. } if *color == Argb(0xFF161A20)
        )
    });
    assert!(!has_big_bg, "不该再画键盘板大背景（旧外框填充 0xFF161A20）");
    let legend = dl
        .cmds()
        .iter()
        .any(|c| matches!(c, DrawCmd::TextInBox { text, .. } if text == "∀"));
    assert!(legend, "平面视角下键帽图例要按 180° 倒置");
    // 仍要画 tee 身体（1×1 占位图）。
    assert!(dl.images().iter().any(|b| b.w == 1 && b.h == 1));
}

/// 三维视角：键帽走投影多边形，图例预烘成位图（不再有轴对齐文字），
/// 人物部件也按各自的场景矩形透视采样。
#[test]
fn three_d_view_projects_keyboard_and_text() {
    use crate::core::draw::{DrawCmd, Shape};

    let mut cfg = enabled_config();
    cfg.virtual_keyboard.view_rot_x = 10.0;
    cfg.virtual_keyboard.view_rot_y = 25.0;
    let mut skin = parts_skin_with_eyes(&["normal"]);
    skin.kb_layout = Some(test_board());
    skin.scene = (612, 362);
    let mut m = KeyboardPetModule::new(&cfg);
    m.set_screen(ScreenRect::new(0, 0, 1000, 800));
    m.skin = Some(skin);
    m.skin_id = "test-kb-3d".into();
    m.held.insert("KeyA".into(), (KeyCode::Char('a'), 1));
    let mut dl = DrawList::new();
    m.draw(&mut dl, &cfg);

    let polys = dl
        .cmds()
        .iter()
        .filter(|c| {
            matches!(
                c,
                DrawCmd::Fill {
                    shape: Shape::Polyline { .. },
                    ..
                }
            )
        })
        .count();
    assert!(polys >= 2, "3D 下键帽/外框应是多边形填充：{polys}");
    let texts = dl
        .cmds()
        .iter()
        .filter(|c| matches!(c, DrawCmd::TextInBox { .. }))
        .count();
    assert_eq!(texts, 0, "3D 文字应预烘成位图，不该再走轴对齐文字");
    assert!(
        dl.images().len() >= 4,
        "应有图例位图 + 人物部件：{}",
        dl.images().len()
    );
}

#[test]
fn rotate_bitmap_preserves_pixels_and_alpha() {
    let src = RgbaBitmap::new(4, 2, [200, 100, 50, 255].repeat(8)).unwrap();
    let flat = rotate_bitmap(&src, 0.0);
    assert_eq!(flat.w, 5, "正方形边长应覆盖原图对角线");
    assert_eq!(flat.h, 5);
    let opaque = flat.rgba.chunks_exact(4).filter(|p| p[3] > 0).count();
    assert_eq!(opaque, 8, "旋转不能丢像素");
    let turned = rotate_bitmap(&src, 0.25);
    let opaque = turned.rgba.chunks_exact(4).filter(|p| p[3] > 0).count();
    // 最近邻采样在 90° 下可能把一个源像素投到两个输出格，故允许 8~9 个不透明格。
    assert!((8..=9).contains(&opaque), "90° 旋转不能丢像素：{opaque}");
    assert_ne!(turned.rgba, flat.rgba, "旋转必须改变像素分布");
    assert_eq!(foot_angle_index(-10.0), 0);
    assert_eq!(foot_angle_index(0.0), (foot_bake::FOOT_ANGLE_COUNT - 1) / 2);
    assert_eq!(foot_angle_index(10.0), foot_bake::FOOT_ANGLE_COUNT - 1);
}

#[test]
fn typing_stops_walking_and_resumes_after_release() {
    let mut cfg = enabled_config();
    cfg.keyboard_pet.skin = "test-type".into();
    let mut skin = parts_skin_with_eyes(&["normal"]);
    skin.canvas = (612, 470);
    skin.scene = (612, 470);
    let mut m = KeyboardPetModule::new(&cfg);
    m.set_screen(ScreenRect::new(0, 0, 1000, 800));
    m.skin = Some(skin);
    m.skin_id = "test-type".into();
    m.action.set(KeyboardPetAction::Wander);
    m.wander_x.set(10.0);
    let t = Tick {
        raw_ms: 16.0,
        smooth_ms: 16.0,
        dt_ms: 16.0,
        elapsed_ms: 1000.0,
    };
    m.held.insert("KeyA".into(), (KeyCode::Char('a'), 1));
    // 交互时先走回中央，到位后才进入打字坐姿（不做瞬移归中）。
    m.tick(&t, &cfg, &None);
    assert!(
        m.wander_x.get() > 0.0 && m.wander_x.get() < 10.0,
        "第一帧先走一步，不应瞬移：{}",
        m.wander_x.get()
    );
    let mut ms = 1000.0;
    for _ in 0..120 {
        if m.action.get() == KeyboardPetAction::Type {
            break;
        }
        ms += 16.0;
        let t = Tick {
            raw_ms: 16.0,
            smooth_ms: 16.0,
            dt_ms: 16.0,
            elapsed_ms: ms,
        };
        m.tick(&t, &cfg, &None);
    }
    assert_eq!(
        m.action.get(),
        KeyboardPetAction::Type,
        "走到中央后进入打字坐姿"
    );
    assert_eq!(m.wander_x.get(), 0.0, "到位后应归零");
    assert_eq!(m.gait_phase.get(), 0.0, "定中后脚站定、不倒脚");
    m.held.clear();
    ms += 16.0;
    let mut t_end = Tick {
        raw_ms: 16.0,
        smooth_ms: 16.0,
        dt_ms: 16.0,
        elapsed_ms: ms,
    };
    m.tick(&t_end, &cfg, &None);
    assert_eq!(
        m.action.get(),
        KeyboardPetAction::Type,
        "松手后先滞留坐姿，不立刻切游戏动作"
    );
    // 滞留期内任何键盘外输入都不影响：到点才起立站定（STAND_MS）。
    ms += TYPE_EXIT_LINGER_MS + 16.0;
    t_end.elapsed_ms = ms;
    m.tick(&t_end, &cfg, &None);
    assert_eq!(
        m.action.get(),
        KeyboardPetAction::Idle,
        "滞留结束后先起立站定，再进入常规抽签"
    );
}

/// 布局里**没有**的键不算键盘事件：按 R 时当前键盘没设 R，就不该把人叫回键盘前，
/// 也不该延长打字坐姿的滞留（用户口径："键盘里面的"才算）。
#[test]
fn keys_outside_the_board_do_not_enter_typing() {
    let cfg = enabled_config();
    let skin = load_default_parts().expect("tee-default 应能加载");
    let names: Vec<String> = skin
        .kb_layout
        .as_ref()
        .expect("随包皮肤带键盘板")
        .keys
        .iter()
        .filter_map(|k| k.held_name.clone())
        .collect();
    let absent = ["F24", "LaunchMail", "AudioVolumeUp", "IntlRo"]
        .into_iter()
        .find(|n| !names.iter().any(|x| x == n))
        .expect("总能找到一颗不在布局里的键");
    assert!(names.iter().any(|n| n == "KeyA"), "随包布局应有 KeyA");

    let mut m = KeyboardPetModule::new(&cfg);
    m.set_screen(ScreenRect::new(0, 0, 1000, 800));
    m.skin = Some(skin);
    m.skin_id = "default".into();
    m.action.set(KeyboardPetAction::Wander);
    m.wander_x.set(10.0);
    m.held.insert(absent.to_string(), (KeyCode::Char('z'), 1));
    let mut ms = 1000.0;
    for _ in 0..60 {
        ms += 16.0;
        let t = Tick {
            raw_ms: 16.0,
            smooth_ms: 16.0,
            dt_ms: 16.0,
            elapsed_ms: ms,
        };
        m.tick(&t, &cfg, &None);
    }
    assert!(
        m.action.get() != KeyboardPetAction::Type,
        "布局里没有的键不该进入打字坐姿"
    );
    assert!(!m.approach.get(), "布局里没有的键不该触发走回中央");

    // 换成板上真实存在的键 → 才会走回中央并进入打字坐姿。
    m.held.clear();
    m.held.insert("KeyA".into(), (KeyCode::Char('a'), 1));
    for _ in 0..200 {
        ms += 16.0;
        let t = Tick {
            raw_ms: 16.0,
            smooth_ms: 16.0,
            dt_ms: 16.0,
            elapsed_ms: ms,
        };
        m.tick(&t, &cfg, &None);
        if m.action.get() == KeyboardPetAction::Type {
            break;
        }
    }
    assert_eq!(
        m.action.get(),
        KeyboardPetAction::Type,
        "按板上存在的键应走回中央并进入打字坐姿"
    );
}

/// 像素画采样判据：tee 的**每一个**位图都必须是最近邻绘制。
///
/// 源图 96px 的身体画到 155px、眼睛 1.94×、脚 2.4×，双线性会把 1px 描边摊成 2–3px
/// 的灰渐变（用户反馈"稍微大一点就特别糊"）。矢量绘制（键盘）不受影响，故只查
/// `DrawCmd::Image`。
#[test]
fn tee_parts_are_drawn_with_nearest_sampling() {
    use crate::core::draw::DrawCmd;

    let skin = load_default_parts().expect("tee-default 应能加载");

    let cfg = enabled_config();
    let mut m = KeyboardPetModule::new(&cfg);
    m.set_screen(ScreenRect::new(0, 0, 1920, 1080));
    m.skin = Some(skin);
    m.skin_id = "default".into();

    let mut dl = DrawList::new();
    m.draw(&mut dl, &cfg);

    let mut total = 0;
    for c in dl.cmds() {
        if let DrawCmd::Image { nearest, .. } = c {
            total += 1;
            assert!(*nearest, "tee 部件必须逐张最近邻：双线性会把 1px 描边摊糊");
        }
    }
    assert!(total >= 4, "一帧至少 body + 双眼 + 双脚本，实得 {total} 张");
}

/// 取某张位图在这一帧里的绘制矩形（手部判据用）。
fn drawn_rect(dl: &DrawList, img: &Rc<RgbaBitmap>) -> Option<Rect> {
    use crate::core::draw::DrawCmd;

    let idx = dl.images().iter().position(|b| Rc::ptr_eq(b, img))?;
    dl.cmds().iter().find_map(|c| match c {
        DrawCmd::Image { idx: i, dest, .. } if *i == idx => Some(*dest),
        _ => None,
    })
}

/// 共用：带双手贴图的 ddnet 皮肤（手是 32×32 的空位图，靠指针识别）+ 随包 `game` 键盘板。
/// `pub(super)`：`tests_mouse_reaction`（直属 keyboard_pet 的兄弟模块）的渲染级档位回归也要用。
pub(super) fn hand_skin() -> PartsSkin {
    let mut skin = parts_skin_with_eyes(&["normal"]);
    skin.canvas = (612, 410);
    let hand = |x: f32| PartImage {
        bmp: Rc::new(RgbaBitmap::new(32, 32, vec![0; 32 * 32 * 4]).unwrap()),
        x,
        y: 250.0, // 键盘上方、身体两侧
        s: 1.0,
    }; // 按屏幕方位理解（用户口径）：json left=屏幕左(x 小)，right=屏幕右(x 大)。
    skin.hands.insert("left".into(), hand(232.0));
    skin.hands.insert("right".into(), hand(380.0));
    // 真实键盘板（随包 ansi_60_mouse 布局）：按键态手的落点判据要用键帽矩形；
    // 鼠标相关测试也共用这个夹具，所以必须带鼠标件（原为 game，收口后换成它）。
    let board = super::board::PetBoard::load(
        "ansi_60_mouse",
        612.0,
        super::keyboard::KeyboardPetStyle::builtin(),
        false,
        999.0,
    )
    .expect("随包 ansi_60_mouse 布局应能加载");
    skin.scene = (
        612,
        (super::CHAR_ZONE_H + board.height + super::KB_BOTTOM_PAD)
            .ceil()
            .max(410.0) as u32,
    );
    skin.kb_layout = Some(board);
    skin
}

/// 走动时脚必须用高分辨率源（官方观感）：canonical 64×32 脚图放大 3 倍必马赛克。
/// 补丁 101 后正对画面把 HR 源 192×96 **直接**交给旋转贴图（不再烘 49 角度表），
/// 断言画面里出现的是 HR 位图、且脚图指令带旋转角。
#[test]
fn walk_feet_use_high_res_source() {
    use crate::core::draw::DrawCmd;
    let cfg = enabled_config();
    let mut skin = hand_skin();
    let foot = Rc::new(RgbaBitmap::new(64, 32, vec![255; 64 * 32 * 4]).unwrap());
    let foot_hr = Rc::new(RgbaBitmap::new(192, 96, vec![255; 192 * 96 * 4]).unwrap());
    skin.feet_back = Some(PartImage {
        bmp: Rc::new(super::hand3d::flip_h(&foot)),
        x: 0.0,
        y: 0.0,
        s: 1.0,
    });
    skin.feet_front = Some(PartImage {
        bmp: Rc::clone(&foot),
        x: 0.0,
        y: 0.0,
        s: 1.0,
    });
    skin.feet_hr = Some((Rc::clone(&foot_hr), Rc::clone(&foot_hr)));

    let mut m = KeyboardPetModule::new(&cfg);
    m.set_screen(ScreenRect::new(0, 0, 1000, 800));
    m.skin = Some(skin);
    m.skin_id = "test-walk-hr".into();
    // 强制走动姿态 + 中段步态，触发脚旋转缓存构建。
    m.action.set(KeyboardPetAction::Wander);
    m.gait_phase.set(0.25);
    m.now_ms.set(1000.0);

    let mut dl = DrawList::new();
    m.draw(&mut dl, &cfg);

    assert!(
        m.foot_rot.borrow().is_none(),
        "正对画面不该构建 49 角度烘焙表（17.28MB）——直接旋转 HR 源"
    );
    assert!(
        dl.images().iter().any(|b| b.w == 192 && b.h == 96),
        "画面必须出现 HR 源 192×96，而不是放大 3 倍的 canonical 64×32"
    );
    let rotated = dl
        .cmds()
        .iter()
        .filter(|c| matches!(c, DrawCmd::Image { angle, .. } if angle.abs() >= 1e-6))
        .count();
    assert!(rotated >= 2, "走动前后脚都应带旋转角（实得 {rotated}）");
}

/// tee 人物域测试（手/眼/姿态/走动/键帽落点）：体量大，按域拆子模块（门禁）。
#[path = "tests_tee.rs"]
mod tee_tests;
/// 独立眼回退分支（`eyes_pair` 为空）与身体共用同一套侧身基准：从 tests_tee.rs 拆出（门禁）。
#[path = "tests_tee_fallback_eye.rs"]
mod tee_fallback_eye;
/// 审查整改回归（9/10/11）：对账松手、外观重载保留动作会话、坏桌布色告警去重。
#[path = "tests_remediation.rs"]
mod remediation_tests;

#[test]
fn feet_rest_parsed_symmetric_and_draws_in_front() {
    let skin = load_default_parts().unwrap();
    let s = skin;
    // feet_rest 从 json 解析：x 左右对称、y 相同、flip 镜像、angle 对称。
    let back = s.feet_rest.get("back").expect("后脚静止规格");
    let front = s.feet_rest.get("front").expect("前脚静止规格");
    assert!(
        (back.x - 11.0).abs() < 0.01 && (front.x + 11.0).abs() < 0.01,
        "脚 x 左右对称: back={} front={}",
        back.x,
        front.x
    );
    assert!((back.y - front.y).abs() < 0.01, "脚 y 相同");
    // flip 烘进 baked：back(原图) 与 front(镜像) 的位图应不同。
    assert!(
        !std::rc::Rc::ptr_eq(&back.baked, &front.baked),
        "脚镜像应烘进不同位图"
    );

    // 第二大类（打字态坐姿）的 draw：脚以 feet_rest 预烘图出现—— 定稿
    // 口径：feet_rest 是 Type 专属，第一大类 Idle 走官方 ANIM_IDLE_FOOT_* 脚帧
    // （与 `sitting_feet_only_in_keyboard_mode` 互为正反两侧的回归锁）。
    // 按 baked 位图的 Rc 身份识别，不再写死 64×32——角度非 0 时预烘图是旋转后的方图。
    let back_baked = std::rc::Rc::clone(&back.baked);
    let front_baked = std::rc::Rc::clone(&front.baked);
    let cfg = enabled_config();
    let mut m = KeyboardPetModule::new(&cfg);
    m.set_screen(ScreenRect::new(0, 0, 1000, 800));
    m.skin = Some(s); // 用同一份 skin，baked Rc 指针才对得上
    m.skin_id = "default".into();
    // 按键只说明"用户想打字"；姿态由状态机走到中央后切 Type 才变（见 tick_approach）。
    m.held.insert("KeyA".into(), (KeyCode::Char('a'), 1));
    m.action.set(KeyboardPetAction::Type);
    let mut dl = DrawList::new();
    m.draw(&mut dl, &cfg);
    let foot_count = dl
        .images()
        .iter()
        .filter(|b| std::rc::Rc::ptr_eq(b, &back_baked) || std::rc::Rc::ptr_eq(b, &front_baked))
        .count();
    assert!(
        foot_count >= 2,
        "静止态应画出两只脚(按 baked 位图身份), 实得 {}",
        foot_count
    );
}

#[test]
fn idle_feet_are_mirrored_about_body_center_not_overlapping() {
    let s = load_default_parts().unwrap();
    let back = s.feet_rest.get("back").unwrap();
    let front = s.feet_rest.get("front").unwrap();
    assert!(
        (back.x + front.x).abs() < 0.01,
        "双脚 x 应关于身体中心取反: {} / {}",
        back.x,
        front.x
    );
    assert!((back.y - front.y).abs() < 0.01, "双脚 y 应相同");
    assert!((back.s - front.s).abs() < 0.01, "双脚 s 应相同");
    // 关键回归：两脚 x 不能相等（否则像之前那样都跑到同一侧、重叠）
    assert!(
        (back.x - front.x).abs() > 10.0,
        "双脚必须分居两侧，不能重叠"
    );
}

#[test]
fn modular_assets_are_independently_selectable() {
    // 三类资源各自按 id 取；空 id 跟随 skin；不存在的 id 回退 skin 同名文件。
    // 切割方案已固化，不再有 id，也不再参与回落。
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/Keyboard");
    let base = modular::SkinIds {
        skin: "default",
        layout: "",
        hue: 0.0,
        style: super::keyboard::KeyboardPetStyle::builtin(),
        compact: false,
        key_size: 73.0,
    };
    let loaded = modular::load(&root, &base)
        .unwrap()
        .expect("随包皮肤应加载");
    assert!(loaded.kb_layout.is_some(), "默认 layout 应生效");

    let missing = modular::SkinIds {
        skin: "default",
        layout: "no-such-layout",
        hue: 0.0,
        style: super::keyboard::KeyboardPetStyle::builtin(),
        compact: false,
        key_size: 73.0,
    };
    let fallback = modular::load(&root, &missing)
        .unwrap()
        .expect("缺项应回退 skin 同名");
    // 回退后几何与默认一致（body 位置由固定切割方案决定）。
    assert!((fallback.body.x - loaded.body.x).abs() < 0.01);
    assert!((fallback.body.y - loaded.body.y).abs() < 0.01);
    assert!(fallback.kb_layout.is_some(), "回退后键盘布局仍应存在");

    // 不存在的皮肤 PNG → Ok(None)（回退旧皮肤格式）。
    let none = modular::SkinIds {
        skin: "no-such-skin",
        layout: "",
        hue: 0.0,
        style: super::keyboard::KeyboardPetStyle::builtin(),
        compact: false,
        key_size: 73.0,
    };
    assert!(modular::load(&root, &none).unwrap().is_none());
}

#[test]
fn ensemble_key_changes_when_any_asset_id_changes() {
    // 配置里任一 id 变化都要触发重载——切图在加载时完成，不能沿用缓存的 PartsSkin。
    let cfg = enabled_config();
    let mut m = KeyboardPetModule::new(&cfg);
    let tick0 = Tick {
        raw_ms: 16.0,
        smooth_ms: 16.0,
        dt_ms: 16.0,
        elapsed_ms: 0.0,
    };
    m.tick(&tick0, &cfg, &None);
    let key0 = m.asset_key.clone();
    assert!(!key0.is_empty(), "生产加载应写入组合 key");

    let mut cfg2 = cfg.clone();
    cfg2.virtual_keyboard.layout = "default".into();
    let tick1 = Tick {
        elapsed_ms: 16.0,
        ..tick0
    };
    m.tick(&tick1, &cfg2, &None);
    assert_ne!(m.asset_key, key0, "换布局 id 必须触发重载");
    assert_eq!(
        m.skin_id, "twintri",
        "skin_id 仍是纯皮肤名（出厂 twintri），供缓存做 key"
    );

    // vk 风格选择也在判据里（键帽配色 2026-12-14 起跟随 vk 风格）：漏进组合 key
    // 就会出现"虚拟键盘换了风格、桌宠没反应，重启才生效"。
    let key1 = m.asset_key.clone();
    let mut cfg3 = cfg2.clone();
    cfg3.virtual_keyboard.style = "ansi_dual".into();
    let tick2 = Tick {
        elapsed_ms: 32.0,
        ..tick0
    };
    m.tick(&tick2, &cfg3, &None);
    assert_ne!(m.asset_key, key1, "换 vk 风格必须触发重载");
}

/// 醒来不能瞬切成打字：先站定 [`WAKE_MS`]，恢复期内不位移、不进入 Type。
#[test]
fn waking_does_not_teleport_into_typing() {
    let mut cfg = enabled_config();
    cfg.keyboard_pet.skin = "test-wake".into();
    let mut m = KeyboardPetModule::new(&cfg);
    m.set_screen(ScreenRect::new(0, 0, 1000, 800));
    m.skin = Some(hand_skin());
    m.skin_id = "test-wake".into();
    m.now_ms.set(50_000.0);
    m.last_activity.set(10_000.0);
    m.sleeping.set(true);
    m.action.set(KeyboardPetAction::Idle);
    m.wander_x.set(30.0);
    m.held.insert("KeyA".into(), (KeyCode::Char('a'), 1));
    m.record_activity();
    assert!(!m.sleeping.get(), "输入应唤醒");
    assert!(m.recover_until.get() > 50_000.0, "醒来先进入站定恢复期");
    let t = Tick {
        raw_ms: 16.0,
        smooth_ms: 16.0,
        dt_ms: 16.0,
        elapsed_ms: 50_100.0,
    };
    m.tick(&t, &cfg, &None);
    assert_eq!(m.action.get(), KeyboardPetAction::Idle, "恢复期先站定");
    assert_eq!(m.wander_x.get(), 30.0, "恢复期不位移");
}

/// 坐姿遇到下一次决策：先站起来，不能从坐姿瞬切成奔跑。
#[test]
fn sitting_stands_before_next_decision() {
    let mut cfg = enabled_config();
    cfg.keyboard_pet.skin = "test-stand".into();
    let mut m = KeyboardPetModule::new(&cfg);
    m.set_screen(ScreenRect::new(0, 0, 1000, 800));
    m.skin = Some(hand_skin());
    m.skin_id = "test-stand".into();
    m.now_ms.set(20_000.0);
    m.last_activity.set(5_000.0);
    m.action.set(KeyboardPetAction::Idle);
    m.wander_x.set(20.0);
    m.decide_ms.set(1_000.0);
    assert!(m.resting_sit(), "15 秒无交互应已坐下");
    let t = Tick {
        raw_ms: 16.0,
        smooth_ms: 16.0,
        dt_ms: 16.0,
        elapsed_ms: 20_000.0,
    };
    m.tick(&t, &cfg, &None);
    assert!(
        m.recover_until.get() > 20_000.0,
        "下一次决策前先进入起立恢复"
    );
    assert_eq!(m.action.get(), KeyboardPetAction::Idle, "起立时先站着");
    assert_eq!(m.wander_x.get(), 20.0, "恢复期不位移");
}

/// JSON 强制睡眠到点：先醒来（站定恢复），不是直接跳下一个动作。
#[test]
fn forced_sleep_expiry_wakes_before_anything_else() {
    let mut cfg = enabled_config();
    cfg.keyboard_pet.skin = "test-forced-sleep".into();
    let mut m = KeyboardPetModule::new(&cfg);
    m.set_screen(ScreenRect::new(0, 0, 1000, 800));
    m.skin = Some(hand_skin());
    m.skin_id = "test-forced-sleep".into();
    m.now_ms.set(1_000.0);
    m.sleeping.set(true);
    m.force_sleep_until.set(1_000.0);
    m.action.set(KeyboardPetAction::Idle);
    let t = Tick {
        raw_ms: 16.0,
        smooth_ms: 16.0,
        dt_ms: 16.0,
        elapsed_ms: 1_000.0,
    };
    m.tick(&t, &cfg, &None);
    assert!(!m.sleeping.get(), "强制睡眠到点应醒来");
    assert!(m.recover_until.get() > 1_000.0, "醒来先站定恢复");
    assert_eq!(m.action.get(), KeyboardPetAction::Idle);
}

/// JSON 语义动作驱动官方状态：眼睛覆盖 / 强制坐 / 强制睡 / 指定武器。
#[test]
fn json_semantic_ops_drive_official_states() {
    let mut cfg = enabled_config();
    cfg.keyboard_pet.skin = "test-semantic".into();
    cfg.keyboard_pet.expression = "normal".into();
    let mut m = KeyboardPetModule::new(&cfg);
    m.set_screen(ScreenRect::new(0, 0, 1000, 800));
    m.skin = Some(parts_skin_with_eyes(&["normal", "angry"]));
    m.skin_id = "test-semantic".into();
    m.now_ms.set(1_000.0);
    m.last_activity.set(1_000.0);

    let fired = |op: Option<actions::Op>, duration_ms: f64| -> actions::Fired {
        actions::Fired {
            op,
            emote: None,
            duration_ms,
        }
    };
    let skin = m.skin.as_ref().expect("皮肤");

    // 眼睛：覆盖期内用动作指定的表情，到点回落到配置值。
    m.apply_fired(
        1_000.0,
        &fired(
            Some(actions::Op::Eyes {
                state: "angry".into(),
            }),
            500.0,
        ),
    );
    assert_eq!(m.expression_now(&cfg, skin), "angry");
    m.now_ms.set(2_000.0);
    assert_eq!(m.expression_now(&cfg, skin), "normal", "覆盖到点回落");

    // 强制坐姿：即使刚活动过也坐，直到被输入/起立恢复打断。
    assert!(!m.resting_sit());
    m.apply_fired(1_000.0, &fired(Some(actions::Op::Sit), 0.0));
    assert!(m.resting_sit(), "强制坐姿应压过空闲阈值");
    m.force_sit_until.set(1_000.0);
    m.expire_forced(1_000.0);
    assert!(!m.resting_sit(), "到点先站起来");

    // 强制睡眠。
    m.apply_fired(1_000.0, &fired(Some(actions::Op::Sleep), 0.0));
    assert!(m.sleeping.get(), "强制睡眠");
    assert_eq!(m.force_sleep_until.get(), FOREVER);

    // 开火用当前手上武器（2026-12-12 用户口径）：动作条目即使写死 weapon=Gun 也忽略，
    // 拿着什么就开什么火——避免"拿刀开火瞬间变激光/枪"。
    m.held_weapon.set(props::Weapon::Ninja);
    m.apply_fired(
        1_000.0,
        &fired(
            Some(actions::Op::Attack {
                weapon: Some(props::Weapon::Gun),
            }),
            0.0,
        ),
    );
    assert_eq!(
        m.attack.borrow().as_ref().map(|a| a.weapon),
        Some(props::Weapon::Ninja),
        "开火必须用当前 held_weapon，无视动作条目的 weapon 字段"
    );
    assert_eq!(m.held_weapon.get(), props::Weapon::Ninja, "开火不应改变手上武器");
}

/// 武器/表情/粒子是组合方案里的独立资源：动作只发请求，粒子池接住。
#[test]
fn weapon_attack_requests_particles_without_skin_dependency() {
    let cfg = Config::default();
    let m = KeyboardPetModule::new(&cfg);
    assert_eq!(m.particles.borrow().pending_len(), 0);
    m.start_attack(Some(props::Weapon::Grenade));
    assert_eq!(m.particles.borrow().pending_len(), 1, "榴弹炮必须请求爆炸粒子");
    assert_eq!(
        m.attack.borrow().as_ref().map(|a| a.weapon),
        Some(props::Weapon::Grenade)
    );
}

#[path = "tests_bubbles.rs"]
mod bubbles_tests;
/// 位置/活动范围/裁切三项回归独立成文件（单文件 3000 行门禁，见 DESIGN_ADOPTION B8）。
#[path = "tests_position.rs"]
mod position_tests;
/// 桌布（2026-12-22 用户口径）：出厂默认**完全透明**（空串 + 开关关），不画桌布；
/// 显式配置仍可开启，坏色串安全回落。
#[test]
fn deskmat_default_is_transparent_and_toggleable() {
    let cfg = crate::core::config::Config::default();
    assert!(!cfg.keyboard_pet.deskmat_enabled, "桌布开关出厂应为关");
    assert_eq!(cfg.keyboard_pet.deskmat_fill, "", "出厂桌布色应为空串");
    assert!(Argb::parse_hex("").is_none(), "空串关闭：解析失败→渲染跳过");
    assert!(Argb::parse_hex("not-a-color").is_none(), "非法色安全回落");
    let mut on = cfg;
    on.keyboard_pet.deskmat_enabled = true;
    on.keyboard_pet.deskmat_fill = "#123456FF".into();
    assert!(Argb::parse_hex(&on.keyboard_pet.deskmat_fill).is_some(), "显式配置仍可用");
}

/// ★ 桌布开关与尺寸（2026-12-22 用户口径）：四边统一外扩
/// `min(布局宽, 布局高) * 5%`；关开关后不画；桌布是连续 SDF 渐变位图
/// （不再是多层同心矩形）。
#[test]
fn deskmat_switch_hides_it_and_extent_scales_with_layout() {
    let mut cfg = enabled_config();
    cfg.keyboard_pet.deskmat_fill = "#123456FF".into();
    cfg.keyboard_pet.deskmat_enabled = true;
    let mut m = KeyboardPetModule::new(&cfg);
    m.set_screen(ScreenRect::new(0, 0, 1000, 800));
    m.skin = Some(hand_skin());
    m.skin_id = "test-deskmat-scale".into();
    m.now_ms.set(3000.0);
    m.action.set(KeyboardPetAction::Type);

    let deskmat_of = |m: &KeyboardPetModule, cfg: &Config| -> Option<(Rect, std::rc::Rc<RgbaBitmap>)> {
        let mut dl = DrawList::new();
        m.draw(&mut dl, cfg);
        let kb = m.skin.as_ref()?.kb_layout.as_ref()?;
        let scene_w = m.skin.as_ref()?.scene.0 as f32;
        let dest = m.dest_rect(&cfg);
        let scale = dest.w / scene_w;
        let extra = kb.width.min(kb.height) * 0.05;
        let want_w = ((kb.width + extra * 2.0) * scale).round();
        let want_h = ((kb.height + extra * 2.0) * scale).round();
        dl.cmds().iter().find_map(|c| match c {
            crate::core::draw::DrawCmd::Image {
                idx, dest, nearest, ..
            } if !*nearest
                && (dest.w - want_w).abs() <= 1.0
                && (dest.h - want_h).abs() <= 1.0 =>
            {
                Some((*dest, std::rc::Rc::clone(&dl.images()[*idx])))
            }
            _ => None,
        })
    };
    let (rect, bmp) = deskmat_of(&m, &cfg).expect("开启桌布时应画出柔光位图");
    let kb = m.skin.as_ref().unwrap().kb_layout.as_ref().unwrap();
    let scene_w = m.skin.as_ref().unwrap().scene.0 as f32;
    let dest = m.dest_rect(&cfg);
    let scale = dest.w / scene_w;
    let extra = kb.width.min(kb.height) * 0.05;
    let pad_x = (rect.w - kb.width * scale) / 2.0;
    let pad_y = (rect.h - kb.height * scale) / 2.0;
    assert!(
        (pad_x - extra * scale).abs() <= 0.5 && (pad_y - extra * scale).abs() <= 0.5,
        "四边应统一外扩 min(宽,高)*5%={:.2}px（实得 左右 {pad_x:.2} / 上下 {pad_y:.2}）",
        extra * scale
    );
    // 位图中心应带上配置色（非空白/非其它颜色）。
    let cx = bmp.w / 2;
    let cy = bmp.h / 2;
    let i = ((cy * bmp.w + cx) * 4) as usize;
    assert_eq!(
        (bmp.rgba[i], bmp.rgba[i + 1], bmp.rgba[i + 2]),
        (0x12, 0x34, 0x56),
        "桌布中心像素应为配置色"
    );
    assert!(bmp.rgba[i + 3] > 0, "桌布中心应有不透明度");
    let mut off = cfg.clone();
    off.keyboard_pet.deskmat_enabled = false;
    assert!(
        deskmat_of(&m, &off).is_none(),
        "关闭桌布开关后不应再画垫子"
    );
    assert!(
        !off.keyboard_pet.deskmat_fill.is_empty(),
        "关闭开关不应清空颜色配置（重开可恢复）"
    );

    // ★ 空串与坏串要分两种判据（用户口径「键盘在则桌布在」+ 既定的"空串=关闭"语义）：
    // 空串 = 显式关闭 → 不画；非空但解析失败 = 回落出厂色 → **仍然画**。
    let mut blank = cfg.clone();
    blank.keyboard_pet.deskmat_fill = String::new();
    assert!(
        deskmat_of(&m, &blank).is_none(),
        "空串是显式关闭，不该画垫子"
    );
    let mut broken = cfg.clone();
    broken.keyboard_pet.deskmat_fill = "not-a-color".into();
    let (brect, bbmp) = deskmat_of(&m, &broken).expect("坏色串应回落出厂色继续画");
    assert!(brect.w > 1.0 && !bbmp.is_empty(), "回落后可见垫子必须真的画出来");
    let bi = (((bbmp.h / 2) * bbmp.w + bbmp.w / 2) * 4) as usize;
    let fallback = Argb::parse_hex(crate::core::config::KEYBOARD_PET_DESKMAT_FILL_DEFAULT)
        .expect("出厂色合法");
    assert_eq!(
        (bbmp.rgba[bi], bbmp.rgba[bi + 1], bbmp.rgba[bi + 2]),
        (fallback.r(), fallback.g(), fallback.b()),
        "坏色串应画成出厂色"
    );
    // 中心在实心段内 → alpha = 渲染端的峰值（出厂 alpha × 1.15，封顶 255）。
    let peak = (f32::from(fallback.a()) * 1.15).clamp(0.0, 255.0).round() as u8;
    assert_eq!(bbmp.rgba[bi + 3], peak, "中心应落在满 alpha 实心段");
}

/// 身体侧身跟随"最近按键落点"：落点在左→负角、右→正角、正中→0；scenario 宽 1/4 归一化钳位。
#[test]
fn body_lean_follows_anchor() {
    use super::scene::body_lean_from_anchor;
    let cx = 306.0f32;
    let w = 612.0f32;
    assert_eq!(body_lean_from_anchor(cx, cx, w, 22.0), 0.0, "正中落点不侧身");
    assert!(body_lean_from_anchor(cx - 60.0, cx, w, 22.0) < 0.0, "左侧按键→负角");
    assert!(body_lean_from_anchor(cx + 60.0, cx, w, 22.0) > 0.0, "右侧按键→正角");
    assert_eq!(body_lean_from_anchor(cx - 1000.0, cx, w, 22.0), -22.0, "超范围钳 -max");
    assert_eq!(body_lean_from_anchor(cx + 1000.0, cx, w, 22.0), 22.0, "超范围钳 +max");
}

/// 手压扁出厂默认（2026-12-15 用户口径）：hand_press_flatten=0.65（**按键**时手掌
/// 等比缩小到 65%，平常撑开；推鼠标不缩小、手贴指示器中心——三次定稿收窄语义）。
/// 原 `mouse_hand_offset_y` 已随三次定稿退役（老 config 键 serde 静默忽略）。
#[test]
fn mouse_hand_defaults_cover_and_flatten() {
    let cfg = crate::core::config::Config::default();
    assert!((cfg.keyboard_pet.hand_press_flatten - 0.65).abs() < 1e-4, "按键缩小默认 0.65");
    // 等比缩几何：静止 s=1，按住 s=0.65（宽高同缩），不再有回弹变大。
    let w = 50.0f32;
    let s_press = cfg.keyboard_pet.hand_press_flatten.clamp(0.3, 1.0);
    let w_press = w * s_press;
    assert!((s_press - 0.65).abs() < 1e-4, "按住缩小系数 0.65");
    assert!(w_press < w && w_press > 0.0, "按住手等比缩小：{w_press}");
}

/// 布局外的键不该触发手的物理反应（2026-12-15 用户报的 bug：按布局外的键手也动）。
/// held/last_key 照常记（打字态/眼睛需要），但手的落点/记住的键只在板上键更新。
#[test]
fn off_board_key_does_not_trigger_hand() {
    let cfg = enabled_config();
    let mut m = KeyboardPetModule::new(&cfg);
    m.skin = Some(hand_skin()); // 带真实 kb_layout
    m.now_ms.set(1000.0);
    let t = Tick { raw_ms: 1000.0, smooth_ms: 1000.0, dt_ms: 16.0, elapsed_ms: 1000.0 };
    let down = |key: KeyCode| Some(InputEvent::KeyDown {
        key, mods: Default::default(), repeated: false, time_ms: 0,
    });
    // ansi_60_mouse 布局确定有 a；☃ 不在任何布局。
    // 板上键：手应记住这颗键。
    m.tick(&t, &cfg, &down(KeyCode::Char('a')));
    assert!(m.hand_key.borrow().iter().any(|k| k.is_some()), "板上键应触发手反应");
    // 复位手，按一个确定不在板上的键。
    m.hand_key.replace([None, None]);
    m.tick(&t, &cfg, &down(KeyCode::Char('\u{2603}'))); // ☃ 不在任何布局
    assert!(m.hand_key.borrow().iter().all(|k| k.is_none()), "板外键不该触发手");
}

#[path = "tests_bounds.rs"]
mod bounds_tests;

#[path = "tests_live_env.rs"]
mod live_env_tests;
