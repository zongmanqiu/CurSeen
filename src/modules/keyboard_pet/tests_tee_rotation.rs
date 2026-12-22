//! E2 平面旋转去烘焙测试（从 tests_tee.rs 拆出，保持单文件行数门禁）：
//! 官方 RenderHand、持握武器、身体与合并双眼的稳定源图/角度路径。
use super::*;
use crate::core::draw::DrawCmd;

/// 没有按键、也没动鼠标 → **完全按原版 DDNet**：桌宠"调整后的手"不画，
/// 只有武器握把上的官方 RenderHand 握手（20 单位）。
/// 调整后的手只为击键服务，静止态不出现（用户口径）。
#[test]
fn idle_hands_hang_beside_the_body() {
    let cfg = enabled_config();
    let skin = hand_skin();
    let left_img = skin.hands["left"].bmp.clone();

    let mut m = KeyboardPetModule::new(&cfg);
    m.set_screen(ScreenRect::new(0, 0, 1000, 800));
    m.skin = Some(skin);
    m.skin_id = "test-idle-hands".into();
    m.set_cursor(500.0, 400.0);
    m.now_ms.set(3000.0);
    // 默认武器 hammer 官方无握手；换 gun 让官方握手出现（检验 RenderHand 口径）。
    m.held_weapon.set(props::Weapon::Gun);

    let mut dl = DrawList::new();
    m.draw(&mut dl, &cfg);

    // 官方握手在平面视角直接画带旋转角的原始手图（RenderHand 的 AngleOffset），
    // 不再每帧烘成 hypot=46 的正方形；静止无按键时出现的这只手只能是握手。
    let hand_idx = dl
        .images()
        .iter()
        .position(|b| Rc::ptr_eq(b, &left_img))
        .expect("gun 应画官方 RenderHand 握手（原始手图）");
    use crate::core::draw::DrawCmd;
    let (right, angle) = dl
        .cmds()
        .iter()
        .find_map(|c| match c {
            DrawCmd::Image { idx, dest, angle, .. } if *idx == hand_idx => Some((*dest, *angle)),
            _ => None,
        })
        .expect("握手应被绘制");
    assert!(
        angle.abs() > 1e-6,
        "官方握手应直接带 RenderHand 旋转角，实得 {angle}"
    );
    let dest = m.dest_rect(&cfg);
    let mid = dest.x + dest.w / 2.0;
    assert!(
        right.x + right.w / 2.0 > mid,
        "官方握手应在武器握把（身体右侧）：{right:?}"
    );
}

/// 左向武器：翻转图懒缓存一次后复用，且确实作为旋转源图直接绘制。
#[test]
fn left_facing_weapon_uses_cached_flipped_source() {
    let cfg = enabled_config();
    let skin = hand_skin();
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/Keyboard/weapons/default.png");
    let sheet = std::rc::Rc::new(props::GameSheet::load(&path).expect("随包 game.png 应能加载"));
    let gun_body = std::rc::Rc::clone(sheet.body(props::Weapon::Gun));
    let before = sheet.bytes();
    let flipped = std::rc::Rc::clone(sheet.body_flipped(props::Weapon::Gun));
    assert_eq!(
        sheet.bytes(),
        before + flipped.rgba.len(),
        "懒翻转图应计入 GameSheet 字节数"
    );
    assert!(!Rc::ptr_eq(&gun_body, &flipped), "翻转体应是新位图");
    assert!(
        Rc::ptr_eq(&flipped, sheet.body_flipped(props::Weapon::Gun)),
        "翻转体必须缓存复用（否则渲染缓存的指针会每帧变）"
    );
    let mut m = KeyboardPetModule::new(&cfg);
    m.game_sheet = std::cell::RefCell::new(Some(Some(sheet)));
    m.set_screen(ScreenRect::new(0, 0, 1000, 800));
    m.skin = Some(skin);
    m.skin_id = "test-weapon-left".into();
    m.dir.set(-1.0);
    m.held_weapon.set(props::Weapon::Gun);
    m.now_ms.set(3000.0);

    let mut dl = DrawList::new();
    m.draw(&mut dl, &cfg);
    assert!(
        dl.images().iter().any(|b| Rc::ptr_eq(b, &flipped)),
        "左向武器应直接绘制缓存翻转体"
    );
}

/// E2 平面旋转：身体与合并双眼都用源图 + Canvas 角度，不再每帧烘 hypot 方图。
#[test]
fn flat_rotated_body_and_joined_eyes_use_source_images() {
    let cfg = enabled_config();
    let mut skin = parts_skin_with_eyes(&["normal"]);
    let pair = Rc::new(RgbaBitmap::new(22, 16, vec![200; 22 * 16 * 4]).unwrap());
    skin.eyes_pair.insert(
        "normal".to_string(),
        PartImage {
            bmp: Rc::clone(&pair),
            x: 0.0,
            y: 0.0,
            s: 1.0,
        },
    );
    let body_bmp = skin.body.bmp.clone();
    let mut m = KeyboardPetModule::new(&cfg);
    m.set_screen(ScreenRect::new(0, 0, 1000, 800));
    m.skin = Some(skin);
    m.skin_id = "flat-rotate".into();
    m.now_ms.set(1000.0);
    m.blink_until.set(0.0);
    m.action.set(KeyboardPetAction::Idle);
    m.jelly_deform.set(jelly::JellyDeform {
        body_scale: (1.0, 1.0),
        feet_scale: (1.0, 1.0),
        body_angle: 0.25,
        feet_angle: 0.0,
    });

    let mut dl = DrawList::new();
    m.draw(&mut dl, &cfg);
    let expect = 0.25 / (2.0 * std::f32::consts::PI);
    let body_angle = dl
        .cmds()
        .iter()
        .find_map(|c| match c {
            DrawCmd::Image { idx, angle, .. }
                if Rc::ptr_eq(&dl.images()[*idx], &body_bmp) =>
            {
                Some(*angle)
            }
            _ => None,
        })
        .expect("身体应以源图直接旋转绘制");
    assert!(
        (body_angle - expect).abs() < 0.005,
        "body 角度应直接交给 Canvas，实际 {body_angle}"
    );
    let pair_angle = dl
        .cmds()
        .iter()
        .find_map(|c| match c {
            DrawCmd::Image { idx, angle, .. }
                if Rc::ptr_eq(&dl.images()[*idx], &pair) =>
            {
                Some(*angle)
            }
            _ => None,
        })
        .expect("合并双眼应以源图直接旋转绘制");
    assert!(
        (pair_angle - expect).abs() < 0.005,
        "双眼角度应与身体一致，实际 {pair_angle}"
    );
}

// ── jelly 旋转位图缓存实验（默认关，env CURSEEN_JELLY_ROT_CACHE=1 才开）──
//
// 测试用 `set_jelly_rot_for_test` 直接切开关，不读进程 env，避免并行测试串扰。
fn jelly_rot_fixture(
    on: bool,
    body_angle: f32,
) -> (KeyboardPetModule, Config, Rc<RgbaBitmap>, Rc<RgbaBitmap>) {
    let cfg = enabled_config();
    let mut skin = parts_skin_with_eyes(&["normal"]);
    let body = Rc::new(RgbaBitmap::new(12, 12, vec![90; 12 * 12 * 4]).unwrap());
    skin.body = PartImage {
        bmp: Rc::clone(&body),
        x: 0.0,
        y: 0.0,
        s: 1.0,
    };
    let pair = Rc::new(RgbaBitmap::new(22, 16, vec![200; 22 * 16 * 4]).unwrap());
    skin.eyes_pair.insert(
        "normal".to_string(),
        PartImage {
            bmp: Rc::clone(&pair),
            x: 0.0,
            y: 0.0,
            s: 1.0,
        },
    );
    let mut m = KeyboardPetModule::new(&cfg);
    m.set_screen(ScreenRect::new(0, 0, 1000, 800));
    m.skin = Some(skin);
    m.skin_id = "jelly-rot-test".into();
    m.now_ms.set(1000.0);
    m.blink_until.set(0.0);
    m.action.set(KeyboardPetAction::Idle);
    m.set_jelly_rot_for_test(on);
    m.jelly_deform.set(jelly::JellyDeform {
        body_scale: (1.0, 1.0),
        feet_scale: (1.0, 1.0),
        body_angle,
        feet_angle: 0.0,
    });
    (m, cfg, body, pair)
}

/// 关闭实验时与旧版逐字节同路径：源图 + Canvas 角度，缓存完全不占内存。
#[test]
fn jelly_rot_off_keeps_source_canvas_rotation() {
    let (m, cfg, body, pair) = jelly_rot_fixture(false, 0.055);
    let mut dl = DrawList::new();
    m.draw(&mut dl, &cfg);
    let has_rotated_source = |src: &Rc<RgbaBitmap>| {
        dl.cmds().iter().any(|c| match c {
            DrawCmd::Image { idx, angle, .. } => {
                angle.abs() > 1e-6 && Rc::ptr_eq(&dl.images()[*idx], src)
            }
            _ => false,
        })
    };
    assert!(
        has_rotated_source(&body),
        "关闭实验时身体必须仍是源图 + Canvas 角度"
    );
    assert!(
        has_rotated_source(&pair),
        "关闭实验时合并双眼必须仍是源图 + Canvas 角度"
    );
    assert_eq!(m.jelly_rot.borrow().len(), 0, "关闭时不得占用缓存");
    assert_eq!(m.jelly_rot.borrow().stats(), (0, 0));
}

/// 开启后首帧 body/pair 各烘一次，次帧两次命中且复用同一批位图。
#[test]
fn jelly_rot_on_bakes_once_then_hits() {
    let (m, cfg, body, pair) = jelly_rot_fixture(true, 0.055);
    let mut dl = DrawList::new();
    m.draw(&mut dl, &cfg);
    assert_eq!(
        m.jelly_rot.borrow().stats(),
        (0, 2),
        "首帧 body+pair 应各烘一次"
    );
    assert_eq!(m.jelly_rot.borrow().len(), 2);
    assert!(
        !dl.images().iter().any(|b| Rc::ptr_eq(b, &body))
            && !dl.images().iter().any(|b| Rc::ptr_eq(b, &pair)),
        "开启后应画预烘位图，不能仍是源图"
    );
    let mut dl2 = DrawList::new();
    m.draw(&mut dl2, &cfg);
    assert_eq!(
        m.jelly_rot.borrow().stats(),
        (2, 2),
        "次帧 body+pair 应各命中一次、不再重烘"
    );
    assert_eq!(m.jelly_rot.borrow().len(), 2);
}

/// 角度桶/换色使烘焙世代失效要重烘；换肤与资产重扫要整表清空。
#[test]
fn jelly_rot_rebakes_on_bucket_and_color_change_and_clears_on_reload() {
    let (mut m, cfg, _, _) = jelly_rot_fixture(true, 0.055);
    let mut dl = DrawList::new();
    m.draw(&mut dl, &cfg);
    assert_eq!(m.jelly_rot.borrow().stats().1, 2);

    // 角度跨桶：旧位图 stale，body+pair 再各烘一次。
    m.jelly_deform.set(jelly::JellyDeform {
        body_angle: -0.055,
        ..m.jelly_deform.get()
    });
    let mut dl = DrawList::new();
    m.draw(&mut dl, &cfg);
    assert_eq!(m.jelly_rot.borrow().stats().1, 4, "角度桶变化必须重烘");

    // 换色：bake_key 含色相，同样触发重烘。
    m.tint_hue.set(90.0);
    let mut dl = DrawList::new();
    m.draw(&mut dl, &cfg);
    assert_eq!(m.jelly_rot.borrow().stats().1, 6, "换色必须重烘");
    assert!(m.jelly_rot.borrow().bytes() > 0, "缓存应计入像素字节");

    // 换肤/资产重扫：旧位图指针可能复用，必须整表作废。
    m.reload_assets();
    assert_eq!(m.jelly_rot.borrow().len(), 0, "reload 必须清空缓存");
    assert_eq!(m.jelly_rot.borrow().bytes(), 0);
}

/// 关掉桌宠释放内存时同样清掉烘焙位图，避免常驻占用。
#[test]
fn jelly_rot_cleared_on_release_memory() {
    let (mut m, cfg, _, _) = jelly_rot_fixture(true, 0.055);
    let mut dl = DrawList::new();
    m.draw(&mut dl, &cfg);
    assert_eq!(m.jelly_rot.borrow().len(), 2);
    m.release_memory();
    assert_eq!(m.jelly_rot.borrow().len(), 0, "release 必须清空缓存");
    assert_eq!(m.jelly_rot.borrow().bytes(), 0);
}

/// 仅实验开启路径：单个烘焙结果超过 JELLY_ROT_MAX_BYTES 时仍应作为唯一项缓存，
/// 先淘汰其它条目，避免每帧重烘（2 MiB 总预算是常规多条目策略，不逐帧超限）。
#[test]
fn jelly_rot_caches_single_oversized_result_without_rebaking() {
    let (m, _, _, _) = jelly_rot_fixture(true, 0.055);
    assert!(m.jelly_rot_on.get(), "仅实验开关启用该缓存");
    let mut cache = m.jelly_rot.borrow_mut();
    let src = Rc::new(RgbaBitmap::new(8, 8, vec![120; 8 * 8 * 4]).unwrap());
    let key = |w: u32, h: u32, q: i32| tee::JellyRotKey {
        bake_key: "oversize".into(),
        src: Rc::as_ptr(&src) as usize,
        kind: 0,
        w,
        h,
        q,
    };
    // 800×800×4 = 2.56 MiB > 2 MiB 上限
    let big_key = key(800, 800, 1);
    let first = cache.get_or_bake(big_key.clone(), &src, 800.0, 800.0, 0.00025);
    assert!(
        first.rgba.len() > tee::JELLY_ROT_MAX_BYTES,
        "夹具应超出常规字节上限"
    );
    assert_eq!(cache.len(), 1, "单个超大结果也应作为唯一项缓存");
    let second = cache.get_or_bake(big_key, &src, 800.0, 800.0, 0.00025);
    assert_eq!(cache.stats(), (1, 1), "超大结果次帧必须命中、不得重烘");
    assert!(Rc::ptr_eq(&first, &second), "命中应复用同一位图");
    cache.get_or_bake(key(810, 810, 2), &src, 810.0, 810.0, 0.0005);
    assert_eq!(cache.len(), 1, "换另一个超大结果时应淘汰前一个，仅留唯一项");
}
