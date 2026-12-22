//! tee 人物域测试：手/眼/姿态/走动/按键落点。共享 fixture 在父模块 tests.rs。
use super::super::actions;
use super::super::hand3d::{self, rotate_bitmap_3d};
use super::super::*;
use super::{drawn_rect, enabled_config, hand_skin, load_default_parts, parts_skin_with_eyes};

/// 鼠标交互测试专用配置：出厂布局 game 是纯键盘（无小键盘/鼠标本体指示器），
/// 鼠标件在 ansi_60_mouse 里，
/// 不显式指定会让"眼睛看鼠标 / 左手落鼠标 / 按下高亮"这些判据失去载体。
pub(super) fn mouse_config() -> crate::core::config::Config {
    let mut cfg = enabled_config();
    cfg.virtual_keyboard.layout = "ansi_60_mouse".into();
    cfg
}

/// 第二大类（打字态坐姿）画的是 press 位图（静止手的上下镜像，手尖朝下），
/// 不是 `skin.hands` 的原图——测试要按**实际绘制的那张**去 DrawList 里找。
/// 返回（屏幕左手的 press，屏幕右手的 press）。
fn press_hand_images(
    m: &KeyboardPetModule,
) -> (
    std::rc::Rc<crate::core::image::RgbaBitmap>,
    std::rc::Rc<crate::core::image::RgbaBitmap>,
) {
    let s = m.skin.as_ref().expect("皮肤已设置");
    let c = m.hand_cache(s).expect("手缓存");
    (
        std::rc::Rc::clone(&c.left_press),
        std::rc::Rc::clone(&c.right_press),
    )
}

/// 静止手（`hands` 的 angle/flip 预烘，竖着）：不落键的那只手用它。
fn rest_hand_images(
    m: &KeyboardPetModule,
) -> (
    std::rc::Rc<crate::core::image::RgbaBitmap>,
    std::rc::Rc<crate::core::image::RgbaBitmap>,
) {
    let s = m.skin.as_ref().expect("皮肤已设置");
    let c = m.hand_cache(s).expect("手缓存");
    (
        std::rc::Rc::clone(&c.left_rest.baked),
        std::rc::Rc::clone(&c.right_rest.baked),
    )
}

/// 按住 KeyD → 对应侧手落到那颗键帽中心（180° 翻转后的可见位置），
/// 另一只不落键的手**留在自己的基准位**（竖着的静止手，不落到键帽高度）——否则就像
/// 两只手同时按下。松开 → 退出第二大类，调整手全部消失。
#[test]
fn typing_brings_the_left_hand_to_the_key() {
    let cfg = enabled_config();

    let mut m = KeyboardPetModule::new(&cfg);
    m.set_screen(ScreenRect::new(0, 0, 1000, 800));
    m.skin = Some(hand_skin());
    m.skin_id = "test-typing-hand".into();
    m.set_cursor(500.0, 400.0);
    m.now_ms.set(3000.0); // 鼠标早已停手
    m.held.insert("KeyD".into(), (KeyCode::Char('d'), 1));
    m.last_key = Some("KeyD".into());
    // ★ 事件驱动：模拟 KeyDown 写入手归属（鼠标静默 → 按屏幕半区分）。
    let side = m.hand_side_for("KeyD");
    m.assign_hand_key("KeyD", 3000.0, side);
    // 打字姿态由状态机决定（走到中央后才进 Type），绘制端不再看 held 推断。
    m.action.set(KeyboardPetAction::Type);

    let mut dl = DrawList::new();
    m.draw(&mut dl, &cfg);
    // draw 之后再取图：确保拿到的是本次绘制真正用的缓存。
    let (left_press_img, right_press_img) = press_hand_images(&m);
    let (left_rest_img, right_rest_img) = rest_hand_images(&m);

    let dest = m.dest_rect(&cfg);
    // 先把键帽几何拷出来（owned），后面还要 &mut m。
    let cap_local = {
        let s = m.skin.as_ref().unwrap();
        let p = s;
        let kb = p.kb_layout.as_ref().expect("fixture 带键盘板");
        let key = kb
            .keys
            .iter()
            .find(|k| k.held_name.as_deref() == Some("KeyD"))
            .expect("game 布局含 KeyD");
        let scene = (p.scene.0 as f32, p.scene.1 as f32);
        let kb_x = (scene.0 - kb.width) / 2.0;
        let kb_y = scene.1 - kb.height - super::KB_BOTTOM_PAD;
        // 翻转后的键帽中心（场景坐标）。
        (
            kb_x + kb.width - (key.rect.x + key.rect.w / 2.0),
            kb_y + kb.height - (key.rect.y + key.rect.h / 2.0),
        )
    };
    let scale = dest.w / 612.0; // fixture scene.0 = 612
    let cap = (dest.x + cap_local.0 * scale, dest.y + cap_local.1 * scale);
    let mid = dest.x + dest.w / 2.0;
    // 落键那只 = 按键手（上下镜像、手尖朝下）；另一只 = 静止手（竖着）。屏幕左 = json left。
    let (press_img, idle_img, idle_press_img) = if cap.0 < mid {
        (&left_press_img, &right_rest_img, &right_press_img)
    } else {
        (&right_press_img, &left_rest_img, &left_press_img)
    };
    let press = drawn_rect(&dl, press_img).expect("落键手（按键手）");
    let idle = drawn_rect(&dl, idle_img).expect("不落键的手（静止手，竖着）");
    assert!(
        drawn_rect(&dl, idle_press_img).is_none(),
        "不落键的手不该用扁的按键手"
    );
    let idle_c = (idle.x + idle.w / 2.0, idle.y + idle.h / 2.0);
    assert!(
        ((press.x + press.w / 2.0) - cap.0).abs() < 1.5
            && ((press.y + press.h / 2.0) - cap.1).abs() < 1.5,
        "按下的手应落在键帽中心：手 {press:?} vs 键帽 {cap:?}"
    );
    // 不落键的手**留在自己的基准位**（竖着的静止手），不跟着落到键帽高度——
    // 否则看起来像两只手同时按下去（用户实测：只点一下鼠标左键，两手都"按下"）。
    let s = m.skin.as_ref().expect("皮肤");
    let idle_side = if cap.0 < mid { "right" } else { "left" };
    let h = s.hands.get(idle_side).expect("另一侧手");
    let expect_x = mid + (h.x - s.canvas.0 as f32 / 2.0) * scale;
    assert!(
        (idle_c.0 - expect_x).abs() < 2.5,
        "不落键的手应停在自己的基准位：idle {idle:?} vs 期望 x {expect_x}"
    );
    assert!(
        idle_c.1 < cap.1 - 5.0,
        "不落键的手不能跟着落到键帽高度：idle {idle:?} vs 键帽 {cap:?}"
    );
    // 松开 → 退出打字态 → 调整后的手全部消失，完全按原版（武器握把由官方 RenderHand 画）。
    m.held.clear();
    m.last_key = None;
    m.action.set(KeyboardPetAction::Idle);
    let mut dl = DrawList::new();
    m.draw(&mut dl, &cfg);
    assert!(
        drawn_rect(&dl, &left_press_img).is_none() && drawn_rect(&dl, &left_rest_img).is_none(),
        "松开后不应再画桌宠调整后的手"
    );
}

/// 光标在动 → **离鼠标更近的那只手**（本夹具 ansi_60_mouse 翻转后鼠标在屏幕左侧
/// → 左手）贴着位置指示器中心走，且用**翻转手型**（按键手那张上下镜像图，手尖朝下），
/// 但悬停不缩小；停手超过 1.2s → 调整手全部消失。
///
/// 这条锁两个方向：`set_cursor` 必须续上活跃时间窗，`mouse_hand_following` 必须让它
/// 自然过期。只做前半，手会永远赖着不收；只做后半，手永远不会出来。
#[test]
fn mouse_move_rides_the_indicator_and_linger_hides_it() {
    let cfg = mouse_config();

    let mut m = KeyboardPetModule::new(&cfg);
    m.set_screen(ScreenRect::new(0, 0, 1000, 800));
    m.skin = Some(hand_skin());
    m.skin_id = "test-mouse-linger".into();

    // 先固定时钟再移动光标：set_cursor 用当前 now_ms 续活跃窗，倒退时钟会让窗口失效。
    m.now_ms.set(0.0);
    m.set_cursor(200.0, 400.0);
    // 鼠标联动到位后的坐姿由状态机设置（绘制端不再按 mouse 活跃推断 Type）。
    m.action.set(KeyboardPetAction::Type);
    let mut dl = DrawList::new();
    m.draw(&mut dl, &cfg);
    let (left_press, right_press) = press_hand_images(&m);
    let (left_rest, right_rest) = rest_hand_images(&m);
    // ★ 推鼠标 = 离指示器更近的手（本布局翻转后鼠标在屏幕左 → 左手）用**翻转手型**
    // （按键手那张上下镜像图，手尖朝下；2026-12-16 用户口径），悬停不缩小。
    let ride = drawn_rect(&dl, &left_press)
        .expect("推鼠标时近手（左）应贴指示器且用翻转手型（按键手图）");
    assert!(
        drawn_rect(&dl, &left_rest).is_none(),
        "推鼠标时近手不该用未翻转的静止手图"
    );
    // 悬停不缩小：改 press_flatten 不应改变悬停手的尺寸。
    let mut cfg_thin = cfg.clone();
    cfg_thin.keyboard_pet.hand_press_flatten = 0.3;
    let mut dl_thin = DrawList::new();
    m.draw(&mut dl_thin, &cfg_thin);
    let ride_thin = drawn_rect(&dl_thin, &left_press).expect("悬停手仍在");
    assert!(
        (ride_thin.w - ride.w).abs() < 0.01 && (ride_thin.h - ride.h).abs() < 0.01,
        "推鼠标悬停不缩小：{}x{} vs {}x{}",
        ride.w,
        ride.h,
        ride_thin.w,
        ride_thin.h
    );
    // 位置：手中心 ≈ 指示器中心（同一套 180° 翻转 + mouse_shift → 屏幕）。
    let dest = m.dest_rect(&cfg);
    let scale = dest.w / 612.0;
    let ind = {
        let s = m.skin.as_ref().expect("皮肤");
        let kb = s.kb_layout.as_ref().expect("fixture 带键盘板");
        let scene = (s.scene.0 as f32, s.scene.1 as f32);
        let kb_x = (scene.0 - kb.width) / 2.0;
        let kb_y = scene.1 - kb.height - super::KB_BOTTOM_PAD;
        let shift = m.mouse_shift();
        (
            dest.x + (kb_x + kb.width - kb.indicator.as_ref().unwrap().at.0 - shift.0) * scale,
            dest.y + (kb_y + kb.height - kb.indicator.as_ref().unwrap().at.1 - shift.1) * scale,
        )
    };
    let ride_c = (ride.x + ride.w / 2.0, ride.y + ride.h / 2.0);
    assert!(
        ((ride_c.0 - ind.0).abs() < 2.0 && (ride_c.1 - ind.1).abs() < 2.0),
        "推鼠标的近手应贴指示器中心：手 {ride_c:?} vs 指示器 {ind:?}"
    );
    // 远手（本布局是右手）留在键盘侧基准位（静止手），不用按键手。
    assert!(
        drawn_rect(&dl, &right_press).is_none(),
        "远手不该去鼠标（最近手优先）"
    );
    assert!(
        drawn_rect(&dl, &right_rest).is_some(),
        "远手应留在键盘侧基准位（静止手）"
    );

    m.now_ms.set(1500.0);
    // 停手超窗 → 状态机回 Idle（这里直接模拟），调整手随之消失。
    m.action.set(KeyboardPetAction::Idle);
    let mut dl = DrawList::new();
    m.draw(&mut dl, &cfg);
    // 停手超过活跃窗 → 退出打字态 → 调整手消失（完全按原版，无桌宠手）。
    assert!(
        drawn_rect(&dl, &right_rest).is_none() && drawn_rect(&dl, &left_rest).is_none(),
        "停手超窗后不应再画调整后的手"
    );
}

/// ★ KuroCat 双手模式：纯打字（鼠标静默）时同时按屏幕左右半区各一键，
/// 两只手应**各自落到自己的键帽**（两只按键手都画出），不再"永远只有一只手打字"。
#[test]
fn two_keys_light_up_both_hands() {
    let cfg = enabled_config();
    let mut m = KeyboardPetModule::new(&cfg);
    m.set_screen(ScreenRect::new(0, 0, 1000, 800));
    m.skin = Some(hand_skin());
    m.skin_id = "test-two-hands".into();
    m.set_cursor(500.0, 400.0);
    m.now_ms.set(3000.0); // 鼠标早已停手 → 非 mousing

    // 从 game 布局找翻转后落在左半 / 右半的各一颗非鼠标键。
    let (left_name, right_name) = {
        let s = m.skin.as_ref().unwrap();
        let kb = s.kb_layout.as_ref().expect("fixture 带键盘板");
        let scene = (s.scene.0 as f32, s.scene.1 as f32);
        let kb_x = (scene.0 - kb.width) / 2.0;
        let mid = kb_x + kb.width / 2.0;
        let visible_x = |k: &board::PetKey| kb_x + kb.width - (k.rect.x + k.rect.w / 2.0);
        let left = kb.keys.iter().find(|k| {
            !k.role.starts_with("mouse")
                && k.held_name.is_some()
                && visible_x(k) < mid - 4.0
        }).expect("有左半区键").held_name.clone().unwrap();
        let right = kb.keys.iter().find(|k| {
            !k.role.starts_with("mouse")
                && k.held_name.is_some()
                && visible_x(k) > mid + 4.0
        }).expect("有右半区键").held_name.clone().unwrap();
        (left, right)
    };
    m.held.insert(left_name.clone(), (KeyCode::Char('a'), 1));
    m.held.insert(right_name.clone(), (KeyCode::Char('l'), 1));
    m.last_key = Some(left_name.clone());
    // ★ 事件驱动：两次 KeyDown 各写一只手的归属（鼠标静默 → 按屏幕半区分）。
    let ls = m.hand_side_for(&left_name);
    let rs = m.hand_side_for(&right_name);
    m.assign_hand_key(&left_name, 3000.0, ls);
    m.assign_hand_key(&right_name, 3000.0, rs);
    m.action.set(KeyboardPetAction::Type);

    let mut dl = DrawList::new();
    m.draw(&mut dl, &cfg);
    let (left_press, right_press) = press_hand_images(&m);
    let (left_rest, right_rest) = rest_hand_images(&m);
    // 两只按键手都应画出（左右手各按一颗键）。
    assert!(
        drawn_rect(&dl, &left_press).is_some(),
        "左手应按在左半区键 {left_name} 上（按键手图出现）"
    );
    assert!(
        drawn_rect(&dl, &right_press).is_some(),
        "右手应按在右半区键 {right_name} 上（按键手图出现）"
    );
    assert!(
        drawn_rect(&dl, &left_rest).is_none() && drawn_rect(&dl, &right_rest).is_none(),
        "双手都在按键时不该还有竖着的静止手"
    );
    // hand_key 状态应各记一颗键。
    let hk = m.hand_key.borrow();
    assert!(hk[0].is_some() && hk[1].is_some(), "左右手各自记住自己的键：{hk:?}");
}

/// ★★ 本次核心：交替打字（held 里常只有一颗键）时，两只手仍各自停留在最近按过的键上。
/// 松开左手键后停留窗内、又按了右手键——held 只有右键一颗，但左手因 t0 未过期
/// 仍在自己的键上。旧实现只读 held → 永远只有一只手动；这就是"按键反应"的区别。
#[test]
fn alternating_keys_keep_both_hands_on_keyboard() {
    let cfg = enabled_config();
    let mut m = KeyboardPetModule::new(&cfg);
    m.set_screen(ScreenRect::new(0, 0, 1000, 800));
    m.skin = Some(hand_skin());
    m.skin_id = "test-alt-hands".into();
    m.set_cursor(500.0, 400.0);
    m.now_ms.set(3000.0); // 鼠标静默

    // 找屏幕左右半区各一颗键。
    let (left_name, right_name) = {
        let s = m.skin.as_ref().unwrap();
        let kb = s.kb_layout.as_ref().unwrap();
        let kb_x = (s.scene.0 as f32 - kb.width) / 2.0;
        let mid = kb_x + kb.width / 2.0;
        let vx = |k: &board::PetKey| kb_x + kb.width - (k.rect.x + k.rect.w / 2.0);
        let l = kb.keys.iter().find(|k| !k.role.starts_with("mouse") && k.held_name.is_some() && vx(k) < mid - 4.0).unwrap().held_name.clone().unwrap();
        let r = kb.keys.iter().find(|k| !k.role.starts_with("mouse") && k.held_name.is_some() && vx(k) > mid + 4.0).unwrap().held_name.clone().unwrap();
        (l, r)
    };
    // 先按左键（左手记住它），再按右键（右手记住它）——模拟交替打字。
    let ls = m.hand_side_for(&left_name);
    let rs = m.hand_side_for(&right_name);
    m.assign_hand_key(&left_name, 3000.0, ls);
    m.assign_hand_key(&right_name, 3100.0, rs);
    // held 里只放右键（左手键已"松开"）——但左手 t0=3000 仍在停留窗内。
    m.held.insert(right_name.clone(), (KeyCode::Char('l'), 1));
    m.last_key = Some(right_name.clone());
    m.release_hand_key(&left_name); // ★ KeyUp：左手 down=false，但 t0 保留 → 停留窗内仍在键上
    m.now_ms.set(3200.0); // 左手距 t0 200ms < 220ms → 仍在停留窗
    m.action.set(KeyboardPetAction::Type);

    let mut dl = DrawList::new();
    m.draw(&mut dl, &cfg);
    let (left_press, right_press) = press_hand_images(&m);
    assert!(
        drawn_rect(&dl, &left_press).is_some(),
        "左手键已松开但仍在停留窗 → 左手应还停在左键上（不是回基准位）"
    );
    assert!(
        drawn_rect(&dl, &right_press).is_some(),
        "右手应按在刚按的右键上"
    );

    // 分别数左右按键手图被画的个数（左右 press 图不同，各自数自己的）。
    let count_of = |dl: &DrawList, img: &std::rc::Rc<crate::core::image::RgbaBitmap>| -> usize {
        use crate::core::draw::DrawCmd;
        dl.cmds()
            .iter()
            .filter(|c| matches!(c, DrawCmd::Image { idx, .. }
                if Rc::ptr_eq(&dl.images()[*idx], img)))
            .count()
    };
    assert_eq!(
        count_of(&dl, &left_press), 1,
        "停留窗内左手虽松开但 t0 未过期 → 左手仍按在左键上"
    );
    assert_eq!(
        count_of(&dl, &right_press), 1,
        "右手按在刚按的右键上"
    );

    // 超过停留窗后左手回基准位（左手按键手图消失）。
    m.now_ms.set(3000.0 + super::super::HAND_KEY_LINGER_MS + 100.0);
    let mut dl = DrawList::new();
    m.draw(&mut dl, &cfg);
    assert_eq!(
        count_of(&dl, &left_press), 0,
        "左手停留窗过期后回基准位，不再画左手按键手"
    );
}

/// 光标从屏幕左侧移到右侧，屏幕左手**钉住不动**：调整手只按打字态出没
/// （鼠标活跃窗），不跟真实光标走。
#[test]
fn mouse_hand_does_not_move_with_the_real_cursor() {
    let cfg = enabled_config();
    let mut skin = parts_skin_with_eyes(&["normal"]);
    skin.canvas = (612, 440);
    skin.scene = (612, 440);
    let hand = || PartImage {
        bmp: Rc::new(RgbaBitmap::new(32, 32, vec![0; 32 * 32 * 4]).unwrap()),
        x: 0.0,
        y: 0.0,
        s: 1.0,
    };
    skin.hands.insert("left".into(), hand());
    skin.hands.insert("right".into(), hand());

    let mut m = KeyboardPetModule::new(&cfg);
    m.set_screen(ScreenRect::new(0, 0, 1000, 800));
    m.skin = Some(skin);
    m.skin_id = "test-mouse".into();

    assert!(
        m.wants_cursor_follow(),
        "ddnet 模式帧门仍跟随光标（无关手位）"
    );

    m.set_cursor(50.0, 400.0);
    m.action.set(KeyboardPetAction::Type);
    let mut dl = DrawList::new();
    m.draw(&mut dl, &cfg);
    let (hand_img, _) = rest_hand_images(&m); // 屏幕左手（竖着的静止手）管鼠标
    let at_left = drawn_rect(&dl, &hand_img).expect("屏幕左手");

    m.set_cursor(950.0, 400.0);
    m.action.set(KeyboardPetAction::Type);
    let mut dl = DrawList::new();
    m.draw(&mut dl, &cfg);
    let (hand_img2, _) = rest_hand_images(&m);
    let at_right = drawn_rect(&dl, &hand_img2).expect("屏幕左手");

    assert!(
        (at_right.x - at_left.x).abs() < 2.0,
        "键盘取消后手固定在身体两侧，不随光标移动：{at_left:?} → {at_right:?}"
    );
}

/// 指定颜色填充的几何中心：矩形取中心，闭合多边形取顶点均值。鼠标件全带 `path`
/// （多边形），键盘键才是圆角矩形，两种都要认。
pub(super) fn fill_centroid(dl: &DrawList, want: crate::core::color::Argb) -> Option<(f32, f32)> {
    use crate::core::draw::{DrawCmd, Paint, Shape};
    for c in dl.cmds() {
        let DrawCmd::Fill { shape, paint, .. } = c else {
            continue;
        };
        let Paint::Solid(color, _) = paint else {
            continue;
        };
        if *color != want {
            continue;
        }
        match shape {
            Shape::Rect { rect, .. } => {
                return Some((rect.x + rect.w / 2.0, rect.y + rect.h / 2.0))
            }
            Shape::Polyline { points, closed } if *closed => {
                let lo = points.start as usize;
                let hi = lo + points.len as usize;
                let pts = &dl.points()[lo..hi];
                if pts.is_empty() {
                    continue;
                }
                let n = pts.len() as f32;
                return Some((
                    pts.iter().map(|p| p.x).sum::<f32>() / n,
                    pts.iter().map(|p| p.y).sum::<f32>() / n,
                ));
            }
            _ => continue,
        }
    }
    None
}

/// 面积最大的矩形填充 = 键盘板外框（键帽/机身都远小于整板）。
fn widest_fill_rect(dl: &DrawList) -> Rect {
    use crate::core::draw::{DrawCmd, Shape};
    dl.cmds()
        .iter()
        .filter_map(|c| match c {
            DrawCmd::Fill {
                shape: Shape::Rect { rect, .. },
                ..
            } => Some(*rect),
            _ => None,
        })
        .max_by(|a, b| {
            (a.w * a.h)
                .partial_cmp(&(b.w * b.h))
                .unwrap_or(std::cmp::Ordering::Equal)
        })
        .expect("键盘板至少有一个矩形填充")
}

/// 鼠标整组随真实光标轻微平移（KuroCat `onGlobalMouseMove` 同款）：鼠标键平移、
/// 键盘板框不动、落键手始终压在鼠标键上。按下时鼠标键还必须**换色**——资产里没有
/// `mouse.button.*` 样式，缺省值的 pressed 若与 idle 相同，按下就完全看不出反馈。
///
/// ★ 方向是**反的**：桌宠坐在键盘对面、整板转了 180°，物理光标右移 ⇒ 虚拟鼠标左移，
/// 物理光标下移 ⇒ 虚拟鼠标上移。跟随方向必须与键位翻转同一条规则。
#[test]
fn mouse_group_follows_the_cursor_and_lights_up_on_press() {
    const PRESSED: crate::core::color::Argb = crate::core::color::Argb(0xFBFF00CA);
    let cfg = mouse_config();
    let mut m = KeyboardPetModule::new(&cfg);
    m.set_screen(ScreenRect::new(0, 0, 1000, 800));
    m.skin = Some(hand_skin());
    m.skin_id = "test-mouse-follow".into();
    m.now_ms.set(3000.0);
    m.set_cursor(500.0, 400.0);

    let frame = |m: &KeyboardPetModule| {
        let mut dl = DrawList::new();
        m.draw(&mut dl, &cfg);
        widest_fill_rect(&dl)
    };
    let button = |m: &KeyboardPetModule| {
        let mut dl = DrawList::new();
        m.draw(&mut dl, &cfg);
        fill_centroid(&dl, PRESSED).expect("按下时鼠标键应高亮")
    };
    // 落键手（2026-12-15 单手口径：**右手**包办鼠标——按左键也是右手移到左键帽位）
    // 与鼠标键必须同进同退。
    let hand_on_button = |m: &KeyboardPetModule| {
        let mut dl = DrawList::new();
        m.draw(&mut dl, &cfg);
        let (_, right_press) = press_hand_images(m);
        drawn_rect(&dl, &right_press).expect("落键手（右手包办鼠标）")
    };

    let mut dl = DrawList::new();
    m.draw(&mut dl, &cfg);
    assert!(
        fill_centroid(&dl, PRESSED).is_none(),
        "没按下时不该出现高亮填充"
    );

    m.held.insert("MouseLeft".into(), (KeyCode::MouseLeft, 1));
    // 事件链（KeyDown 全效果）：按鼠标键锁归属——鼠标活跃全给右手（单手包办）。
    m.assign_hand_key("MouseLeft", 3000.0, 1);
    // 打字坐姿才画"调整后的手"（绘制端只认状态机的 `Type`）。
    m.action.set(KeyboardPetAction::Type);
    let center = button(&m);
    let frame0 = frame(&m);
    let hand0 = hand_on_button(&m);

    m.set_cursor(950.0, 400.0);
    let right = button(&m);
    assert!(
        right.0 < center.0 - 1.0,
        "光标右移 → 虚拟鼠标**左**移（板转了 180°）：{center:?} → {right:?}"
    );
    assert!(
        (right.1 - center.1).abs() < 0.5,
        "只横向移光标不该改变纵向位置：{center:?} → {right:?}"
    );
    assert_eq!(frame(&m), frame0, "键盘板框不该跟着鼠标动");
    // 手吃的是同一份位移（且方向一致），否则会按在鼠标移走前的位置。
    let hand1 = hand_on_button(&m);
    let dx_hand = (hand1.x + hand1.w / 2.0) - (hand0.x + hand0.w / 2.0);
    assert!(
        (dx_hand - (right.0 - center.0)).abs() < 1.0,
        "落键手应与鼠标键同位移：手 {dx_hand:.2} vs 键 {:.2}",
        right.0 - center.0
    );

    m.set_cursor(950.0, 780.0);
    let down = button(&m);
    assert!(
        down.1 < right.1 - 1.0,
        "光标下移 → 虚拟鼠标**上**移：{right:?} → {down:?}"
    );
}

/// ★ 2026-12-15 用户报：按鼠标左/右键时手没有移到对应键帽位、也没有按键缩小。
/// 事件链（MouseDown/MouseUp）必须和键盘键同一套归属：最近手接手（本布局翻转后
/// 鼠标在屏幕左 → 左手）；按下画按键手并缩小，落在对应鼠标键帽中心，抬起释放 down。
#[test]
fn mouse_button_press_moves_nearest_hand_to_cap_and_flattens() {
    let mut cfg = mouse_config();
    cfg.keyboard_pet.skin = "test-mouse-press".into();
    let mut m = KeyboardPetModule::new(&cfg);
    m.set_screen(ScreenRect::new(0, 0, 1000, 800));
    m.skin = Some(hand_skin());
    m.skin_id = "test-mouse-press".into();
    let t = Tick {
        raw_ms: 1000.0,
        smooth_ms: 1000.0,
        dt_ms: 16.0,
        elapsed_ms: 1000.0,
    };
    m.tick(
        &t,
        &cfg,
        &Some(InputEvent::MouseDown {
            button: crate::core::events::MouseButton::Left,
            x: 0,
            y: 0,
            time_ms: 0,
        }),
    );
    {
        let keys = m.hand_key.borrow();
        let down = m.hand_key_down.get();
        assert_eq!(
            keys[0].as_deref(),
            Some("MouseLeft"),
            "按鼠标左键应归最近手（屏幕左/左手）：{keys:?}"
        );
        assert!(down[0], "按住的左键应标 down");
        assert_eq!(keys[1], None, "远手不该跟着按");
    }
    m.action.set(KeyboardPetAction::Type);
    m.now_ms.set(1000.0);
    let mut dl = DrawList::new();
    m.draw(&mut dl, &cfg);
    let (left_press, right_press) = press_hand_images(&m);
    let press = drawn_rect(&dl, &left_press).expect("按下鼠标左键应画左手按键手");
    assert!(drawn_rect(&dl, &right_press).is_none(), "另一只手不该按");
    let dest = m.dest_rect(&cfg);
    let scale = dest.w / 612.0;
    let (cap_x, cap_y, ind_x, ind_y) = {
        let s = m.skin.as_ref().unwrap();
        let kb = s.kb_layout.as_ref().unwrap();
        let key = kb
            .keys
            .iter()
            .find(|k| k.held_name.as_deref() == Some("MouseLeft"))
            .expect("布局含 MouseLeft");
        let scene = (s.scene.0 as f32, s.scene.1 as f32);
        let kb_x = (scene.0 - kb.width) / 2.0;
        let kb_y = scene.1 - kb.height - super::KB_BOTTOM_PAD;
        let shift = m.mouse_shift();
        let ind = kb.indicator.as_ref().expect("鼠标布局含指示器");
        (
            dest.x + (kb_x + kb.width - (key.rect.x + key.rect.w / 2.0) - shift.0) * scale,
            dest.y + (kb_y + kb.height - (key.rect.y + key.rect.h / 2.0) - shift.1) * scale,
            dest.x + (kb_x + kb.width - ind.at.0 - shift.0) * scale,
            dest.y + (kb_y + kb.height - ind.at.1 - shift.1) * scale,
        )
    };
    // 2026-12-16 用户口径：按下鼠标左右键时手位稍偏向指示器中心（避免小鼠被手整个盖住）。
    let bias = super::super::tee::MOUSE_PRESS_INDICATOR_BIAS;
    let (want_x, want_y) = (
        cap_x + (ind_x - cap_x) * bias,
        cap_y + (ind_y - cap_y) * bias,
    );
    let pc = (press.x + press.w / 2.0, press.y + press.h / 2.0);
    assert!(
        (pc.0 - want_x).abs() < 2.0 && (pc.1 - want_y).abs() < 2.0,
        "按下的手应落在 MouseLeft 键帽向指示器偏移 {bias} 处：手 {pc:?} vs 期望 ({want_x:.1},{want_y:.1})"
    );
    assert!(
        (pc.1 - cap_y).abs() > 2.0,
        "手应确实向指示器偏了一点（不是停在键帽中心）：手 {pc:?} vs 键帽 ({cap_x:.1},{cap_y:.1})"
    );
    // 按键缩小：同一状态下把 flatten 设回 1.0 再画一帧，宽高应恰好是 0.65 倍。
    let mut cfg_flat = cfg.clone();
    cfg_flat.keyboard_pet.hand_press_flatten = 1.0;
    let mut dl_flat = DrawList::new();
    m.draw(&mut dl_flat, &cfg_flat);
    let press_flat = drawn_rect(&dl_flat, &left_press).expect("flatten=1 时的按键手");
    let k = cfg.keyboard_pet.hand_press_flatten;
    assert!(
        (press.w / press_flat.w - k).abs() < 0.05 && (press.h / press_flat.h - k).abs() < 0.05,
        "按键手应等比缩小到 {k}：{}x{} vs {}x{}",
        press.w,
        press.h,
        press_flat.w,
        press_flat.h
    );
    // 抬起：down 释放（停留窗内仍记住鼠标键）。
    m.tick(
        &t,
        &cfg,
        &Some(InputEvent::MouseUp {
            button: crate::core::events::MouseButton::Left,
            x: 0,
            y: 0,
            time_ms: 0,
        }),
    );
    assert!(!m.hand_key_down.get()[0], "MouseUp 后该手 down 应释放");
    assert_eq!(
        m.hand_key.borrow()[0].as_deref(),
        Some("MouseLeft"),
        "停留窗内仍记住鼠标键"
    );
}

/// 「近一点的那只手优先，操作不过来才用远手」：两个都离近手近的键同时按住，
/// 第二颗必须交给另一只手（否则同一只手同时按两颗，另一只手闲置）。
#[test]
fn busy_near_hand_falls_back_to_far_hand() {
    let mut cfg = mouse_config();
    cfg.keyboard_pet.skin = "test-hand-fallback".into();
    let mut m = KeyboardPetModule::new(&cfg);
    m.set_screen(ScreenRect::new(0, 0, 1000, 800));
    m.skin = Some(hand_skin());
    m.skin_id = "test-hand-fallback".into();
    let t = Tick {
        raw_ms: 1000.0,
        smooth_ms: 1000.0,
        dt_ms: 16.0,
        elapsed_ms: 1000.0,
    };
    let down = |c: char| {
        Some(InputEvent::KeyDown {
            key: KeyCode::Char(c),
            mods: Default::default(),
            repeated: false,
            time_ms: 0,
        })
    };
    // ansi_60_mouse 翻转后 q / w 都在屏幕右侧 → 最近的同为右手(1)。
    m.tick(&t, &cfg, &down('q'));
    {
        let keys = m.hand_key.borrow();
        assert_eq!(
            keys[1].as_deref(),
            Some("KeyQ"),
            "Q 应归最近的右手：{keys:?}"
        );
    }
    m.tick(&t, &cfg, &down('w'));
    {
        let keys = m.hand_key.borrow();
        assert_eq!(
            keys[0].as_deref(),
            Some("KeyW"),
            "近手（右）正按着 Q → W 应交给远手（左）：{keys:?}"
        );
        assert_eq!(keys[1].as_deref(), Some("KeyQ"), "右手仍按着 Q");
    }
}

/// 滚轮与侧键照常绘制（2026-12-15 用户拍板取消屏蔽）：它们是布局里真实的键，
/// 统一走键帽渲染管线；左右键必须仍在（有反馈的按键）。
#[test]
fn pet_board_draws_wheel_and_side_buttons() {
    let style = super::super::keyboard::KeyboardPetStyle::builtin();
    // 鼠标相关判据必须加载带鼠标件的布局；共享布局池里 ansi_60_mouse 含滚轮/侧键组。
    let kb = super::super::board::PetBoard::load("ansi_60_mouse", 612.0, style, false, 999.0)
        .expect("ansi_60_mouse 布局");
    let roles: Vec<&str> = kb.keys.iter().map(|k| k.role.as_str()).collect();
    for role in ["mouse.wheel", "mouse.button.back", "mouse.button.forward"] {
        assert!(
            roles.iter().any(|r| r.starts_with(role)),
            "滚轮/侧键应照常绘制，缺 {role}"
        );
    }
    assert!(roles.iter().any(|r| r.starts_with("mouse.button.left")));
    assert!(roles.iter().any(|r| r.starts_with("mouse.button.right")));
}

// ── 按键态手（静止手的上下镜像）──

/// 按键手 = 静止手上下镜像 + 手尖朝下校正。
///
/// ★ 不比对"左右按键手是否相同"：`tee-default` 的左右静止手共用同一张镜像手图，
/// 只差外摆角（-105°/-75°），校正到竖直后左右必然同图——这是资产口径决定的，
/// 不是漏了分开烘焙。
#[test]
fn press_hands_are_mirrored_rest_hands() {
    let cfg = enabled_config();
    let mut m = KeyboardPetModule::new(&cfg);
    m.skin = Some(load_default_parts().unwrap());
    m.skin_id = "default".into();
    let s = m.skin.as_ref().unwrap();
    let c = m.hand_cache(s).expect("手缓存");
    assert_ne!(
        c.left_press.rgba, c.left_rest.baked.rgba,
        "按键手应是静止手的上下镜像+校正，不是原样"
    );
    assert_ne!(c.right_press.rgba, c.right_rest.baked.rgba, "右手同理");
    // 镜像的是"已摆好角度的那只"：直接把原图拿来当按键手是不行的（必须过镜像）。
    assert_ne!(
        c.left_press.rgba, s.hands["left"].bmp.rgba,
        "按键手不是原图，必须经过镜像"
    );
}

fn opaque_bbox_h(bmp: &RgbaBitmap) -> u32 {
    let mut lo = bmp.h;
    let mut hi = 0;
    for y in 0..bmp.h {
        for x in 0..bmp.w {
            let a = bmp.rgba[((y * bmp.w + x) * 4 + 3) as usize];
            if a > 0 {
                lo = lo.min(y);
                hi = hi.max(y);
            }
        }
    }
    hi.saturating_sub(lo) + 1
}

#[test]
fn hand_3d_no_rotation_preserves_shape() {
    let src = RgbaBitmap::new(20, 20, vec![255; 20 * 20 * 4]).unwrap();
    let out = rotate_bitmap_3d(&src, 0.0, 0.0, 0.0, 1.0, false);
    assert_eq!(opaque_bbox_h(&out), 20, "无旋转 scale=1 应保留原高度");
}

#[test]
fn hand_3d_rotx_60_flattens_hand() {
    let src = RgbaBitmap::new(20, 20, vec![255; 20 * 20 * 4]).unwrap();
    let flat = rotate_bitmap_3d(&src, 60.0, 0.0, 0.0, 1.0, false);
    let h = opaque_bbox_h(&flat);
    assert!(h > 0 && h < 16, "绕X俯仰60°应把高度压到约一半，实际 {h}");
}

#[test]
fn hand_3d_scale_enlarges_and_flip_mirrors() {
    let src = RgbaBitmap::new(10, 10, vec![255; 10 * 10 * 4]).unwrap();
    let big = rotate_bitmap_3d(&src, 0.0, 0.0, 0.0, 2.0, false);
    assert!(big.w > src.w, "scale=2 应放大");
    let mirrored = rotate_bitmap_3d(&src, 0.0, 0.0, 0.0, 1.0, true);
    // flip 只改 x 映射，像素总量不变
    let cnt = |b: &RgbaBitmap| b.rgba.chunks_exact(4).filter(|p| p[3] > 0).count();
    assert_eq!(cnt(&mirrored), cnt(&src));
}

#[test]
fn hand_3d_authoritative_pose_is_nonempty() {
    // 现在唯一的"按键姿态"：静止手的上下镜像（rotX=180）+ 手尖朝下校正（rotZ）。
    let src = RgbaBitmap::new(32, 32, vec![255; 32 * 32 * 4]).unwrap();
    let out = rotate_bitmap_3d(&src, 180.0, 0.0, 15.0, 1.0, false);
    assert!(!out.is_empty(), "按键姿态必须产出非空图");
    assert!(
        out.rgba.chunks_exact(4).any(|p| p[3] > 0),
        "按键姿态必须有不透明像素"
    );
}

/// 按键手必须是**上下镜像**：DDNet 手贴图阴影在右侧，180° 旋转会把阴影翻到左边
/// （用户实测："手是 180 度旋转的，阴影从右边变到了左边"）。
#[test]
fn press_hand_keeps_the_shadow_on_the_right() {
    let cfg = enabled_config();
    let mut m = KeyboardPetModule::new(&cfg);
    m.skin = Some(load_default_parts().unwrap());
    m.skin_id = "default".into();
    let s = m.skin.as_ref().unwrap();
    let c = m.hand_cache(s).expect("手缓存");
    // 不透明包围盒左右各三分之一，按 alpha 加权的平均亮度：阴影侧更暗。
    let side_luma = |b: &RgbaBitmap| -> (f32, f32) {
        let (mut x0, mut x1) = (u32::MAX, 0);
        for y in 0..b.h {
            for x in 0..b.w {
                if b.rgba[((y * b.w + x) * 4 + 3) as usize] > 8 {
                    x0 = x0.min(x);
                    x1 = x1.max(x);
                }
            }
        }
        let third = (x1.saturating_sub(x0) + 1) / 3;
        let sum = |xa: u32, xb: u32| -> (f32, f32) {
            let (mut l, mut a) = (0.0f32, 0.0f32);
            for y in 0..b.h {
                for x in xa..=xb.min(b.w - 1) {
                    let i = ((y * b.w + x) * 4) as usize;
                    let al = b.rgba[i + 3] as f32;
                    if al == 0.0 {
                        continue;
                    }
                    let lum = 0.299 * b.rgba[i] as f32
                        + 0.587 * b.rgba[i + 1] as f32
                        + 0.114 * b.rgba[i + 2] as f32;
                    l += lum * al;
                    a += al;
                }
            }
            (l, a)
        };
        let (ll, la) = sum(x0, x0 + third);
        let (rl, ra) = sum(x1.saturating_sub(third), x1);
        (ll / la.max(1.0), rl / ra.max(1.0))
    };
    for (name, b) in [("left", &c.left_press), ("right", &c.right_press)] {
        let (l, r) = side_luma(b);
        assert!(
            r < l,
            "{name} 按键手阴影应在右侧：左亮度 {l:.1} / 右亮度 {r:.1}"
        );
    }
}

#[test]
fn idle_hands_use_json_rest_pose() {
    let skin = load_default_parts().expect("tee-default 应能加载");
    let s = skin;

    // 静止手参数从 json 读出：绝对 x/y/s、angle、flip（用户调好的工具坐标）。
    let l = s.hands_rest.get("left").expect("左手静止规格");
    assert!((l.x - 242.5).abs() < 0.01, "左手 x 来自 json: {}", l.x);
    assert!((l.y - 288.5).abs() < 0.01, "左手 y 来自 json: {}", l.y);
    assert!(
        (l.angle + 105.0).abs() < 0.01,
        "左手 angle 来自 json: {}",
        l.angle
    );
    assert!(l.flip, "左手 flip 来自 json");
    assert!(
        (l.scale - 2.0).abs() < 0.01,
        "左手 s 来自 json: {}",
        l.scale
    );
    let r = s.hands_rest.get("right").expect("右手静止规格");
    assert!((r.x - 369.5).abs() < 0.01);
    assert!((r.angle + 75.0).abs() < 0.01);
    assert!(!r.flip);

    // 静止手预烘只含 angle/flip，尺寸放大留到绘制时按 base 算。
    let baked = hand3d::bake_rest(&l.bmp, l.angle, l.flip);
    assert!(baked.w > 0, "静止手预烘非空: {}x{}", baked.w, baked.h);
}

#[test]
fn mouse_activity_walks_pet_back_to_center() {
    // 鼠标活动 → 走回中央再进入打字坐姿；不再瞬移归中（用户口径：不要割裂）。
    let mut cfg = enabled_config();
    cfg.keyboard_pet.skin = "test-freeze".into(); // 避免 tick 里 ensure_skin 重载掉测试 skin
    let skin = hand_skin();
    let mut m = KeyboardPetModule::new(&cfg);
    m.set_screen(ScreenRect::new(0, 0, 1000, 800));
    m.skin = Some(skin);
    m.skin_id = "test-freeze".into();
    m.action.set(KeyboardPetAction::Wander);
    m.wander_x.set(40.0);
    // 光标刚动过：mouse_move_ms 新鲜 → 视为交互中
    m.mouse_move_ms.set(500.0);
    m.now_ms.set(500.0);
    let t = Tick {
        raw_ms: 16.0,
        smooth_ms: 16.0,
        dt_ms: 16.0,
        elapsed_ms: 500.0,
    };
    m.tick(&t, &cfg, &None);
    assert!(
        m.wander_x.get() > 0.0 && m.wander_x.get() < 40.0,
        "第一帧应先走一步，而不是瞬移归中：{}",
        m.wander_x.get()
    );
    assert!(matches!(
        m.action.get(),
        KeyboardPetAction::Wander | KeyboardPetAction::Run
    ));
    let mut ms = 500.0;
    for _ in 0..120 {
        if m.action.get() == KeyboardPetAction::Type {
            break;
        }
        ms += 16.0;
        m.mouse_move_ms.set(ms);
        m.now_ms.set(ms);
        let t = Tick {
            raw_ms: 16.0,
            smooth_ms: 16.0,
            dt_ms: 16.0,
            elapsed_ms: ms,
        };
        m.tick(&t, &cfg, &None);
    }
    assert_eq!(m.wander_x.get(), 0.0, "走到中央后应归零");
    assert_eq!(
        m.action.get(),
        KeyboardPetAction::Type,
        "到位后才进入打字坐姿"
    );
}
/// 真实随包皮肤：人物**可见像素**底与键盘上沿相切不重叠。
///
/// 量的是 alpha 内容底边，不是贴图矩形底边——格子自带透明留白，量矩形会让
/// "人和键盘离得远"这个 bug 一直在测试眼皮底下溜过去。
#[test]
fn tee_layout_feet_reach_keyboard_top() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/Keyboard");
    let skin = modular::load(
        &root,
        &modular::SkinIds {
            skin: "default",
            layout: "",
            hue: 0.0,
            style: super::super::keyboard::KeyboardPetStyle::builtin(),
            compact: false,
            key_size: 999.0,
        },
    )
    .expect("加载")
    .expect("随包皮肤应存在");
    let cfg = enabled_config();
    let mut m = KeyboardPetModule::new(&cfg);
    m.set_screen(ScreenRect::new(0, 0, 1000, 800));
    m.skin = Some(skin);
    m.skin_id = "default".into();
    // 量的是**第二大类坐姿**：双脚轴对称伸在身前、落在键盘上沿。
    // （第一大类 Idle 用官方 ANIM_IDLE_FOOT_* 脚帧，不是 feet_rest。）
    m.held.insert("KeyA".into(), (KeyCode::Char('a'), 1));
    m.last_key = Some("KeyA".into());
    // 打字姿态由状态机决定（走到中央后才进 Type），绘制端不再看 held 推断。
    m.action.set(KeyboardPetAction::Type);
    let skin = m.skin.as_ref().unwrap();
    let mut dl = DrawList::new();
    m.draw(&mut dl, &cfg);

    let dest = m.dest_rect(&cfg);
    let scale = dest.w / skin.scene.0 as f32;
    let kb = skin.kb_layout.as_ref().expect("应带键盘板");
    let kb_top = dest.y + (skin.scene.1 as f32 - kb.height - KB_BOTTOM_PAD) * scale;
    let is_person = |bmp: &std::rc::Rc<crate::core::image::RgbaBitmap>| {
        std::rc::Rc::ptr_eq(bmp, &skin.body.bmp)
            || skin
                .feet_rest
                .values()
                .any(|f| std::rc::Rc::ptr_eq(bmp, &f.baked))
    };
    let person_bottom = dl
        .cmds()
        .iter()
        .filter_map(|c| match c {
            crate::core::draw::DrawCmd::Image { idx, dest: r, .. } => {
                let bmp = &dl.images()[*idx];
                if is_person(bmp) {
                    let row = alpha_bottom_row(bmp) as f32;
                    Some(r.y + (row + 0.5) / bmp.h as f32 * r.h)
                } else {
                    None
                }
            }
            _ => None,
        })
        .fold(f32::MIN, f32::max);
    let gap = kb_top - person_bottom;
    assert!(
        (-0.5..=3.0).contains(&gap),
        "人物可见像素底应贴住键盘上沿（留 1~3px 缝，不压边框线）: 间隙 {gap:.1}px, 人物底 {person_bottom:.1} vs 键盘顶 {kb_top:.1}"
    );
}
/// 随包默认布局必须来自虚拟键盘（`game`），且确实带字母键。
#[test]
fn bundled_layout_is_a_virtual_keyboard_layout() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/Keyboard");
    let skin = modular::load(
        &root,
        &modular::SkinIds {
            skin: "default",
            layout: "",
            hue: 0.0,
            style: super::super::keyboard::KeyboardPetStyle::builtin(),
            compact: false,
            key_size: 999.0,
        },
    )
    .expect("加载")
    .expect("随包皮肤应存在");
    let kb = skin.kb_layout.as_ref().expect("应带键盘板");
    assert!(
        kb.keys.iter().any(|k| k.code == KeyCode::Char('w')),
        "游戏布局应含 W"
    );
    assert!(
        kb.keys.iter().any(|k| k.code == KeyCode::Char('a')),
        "游戏布局应含 A"
    );
    assert!(kb.width > 100.0 && kb.height > 40.0, "键盘板尺寸应有效");
}

#[test]
fn idle_hands_sit_beside_body_center() {
    // 工具几何：base=200、pos_y=0.72H；手 json 绝对坐标应与身体中心同高度、分居两侧。
    let skin = load_default_parts().unwrap();
    let s = skin;
    let scale = 1.0f32; // 皮肤画布单位
    let base = 200.0 * scale;
    let body_cy = 410.0 * 0.72 - 4.0 * (base / 64.0); // 282.7
    let body_cx = 612.0 / 2.0; // 306
    for (side, sign) in [("left", -1.0), ("right", 1.0)] {
        let h = s.hands.get(side).expect("手");
        assert!(
            (h.y - body_cy).abs() < 12.0,
            "{} 手 y={} 应与身体中心 {} 同高度",
            side,
            h.y,
            body_cy
        );
        assert!(
            (h.x - body_cx).signum() == sign,
            "{} 手应在身体中心{}侧",
            side,
            if sign < 0.0 { "左" } else { "右" }
        );
    }
}

#[test]
fn hands_follow_walk_and_jump_anchor() {
    // ★ 桌宠"调整后的手"只服务打字态，且与身体共用 tee_pos 锚点跟位移；
    // 休息态（静止无按键/走动/跳跃）完全按原版 DDNet，不画这套调整手。
    let cfg = enabled_config();

    let mut m = KeyboardPetModule::new(&cfg);
    m.set_screen(ScreenRect::new(0, 0, 1000, 800));
    m.skin = Some(hand_skin());
    m.skin_id = "test-follow".into();
    m.now_ms.set(100.0);
    m.action.set(KeyboardPetAction::Idle);

    // 每次 draw 后按当前缓存取图——绘制可能重建缓存，提前取会拿到过期 Rc。
    // 只问"有没有调整手"：落键手是按键手、另一只是静止手，两侧图都要看。
    let draw_any_hand = |m: &KeyboardPetModule| -> bool {
        let mut dl = DrawList::new();
        m.draw(&mut dl, &cfg);
        let (lp, rp) = press_hand_images(m);
        let (lr, rr) = rest_hand_images(m);
        drawn_rect(&dl, &lp).is_some()
            || drawn_rect(&dl, &rp).is_some()
            || drawn_rect(&dl, &lr).is_some()
            || drawn_rect(&dl, &rr).is_some()
    };

    // 静止无按键（Idle）：完全原版，不画桌宠调整手。
    assert!(!draw_any_hand(&m), "静止无按键不应画调整后的手");

    // 打字态（走回中央、状态机切 Type 后）：调整手出现在键帽上。
    m.held.insert("KeyA".into(), (KeyCode::Char('a'), 1));
    m.action.set(KeyboardPetAction::Type);
    assert!(draw_any_hand(&m), "打字态（到位后）应有调整手落在键帽上");
    assert_eq!(m.wander_x.get(), 0.0, "打字坐姿必须已经在中央");

    // 走回中央途中（Approach：held 仍非空，但 action 是 Wander/Run）：
    // 绝不能提前摆出落键手（用户实测的割裂感）。
    m.action.set(KeyboardPetAction::Wander);
    m.wander_x.set(40.0);
    assert!(!draw_any_hand(&m), "走回中央途中不应出现键帽手");

    // 松开 → 回到原版：调整手消失。
    m.held.clear();
    m.wander_x.set(0.0);
    m.action.set(KeyboardPetAction::Idle);
    assert!(!draw_any_hand(&m), "松开后调整手消失（完全原版）");

    // 休息态走动（Wander）：不画调整手。
    m.action.set(KeyboardPetAction::Wander);
    assert!(!draw_any_hand(&m), "走动不应画调整后的手");

    // 休息态跳跃：不画调整手。
    m.action.set(KeyboardPetAction::Idle);
    m.jump_start.set(50.0);
    assert!(!draw_any_hand(&m), "跳跃不应画调整后的手");

    // 落地站定：仍无按键 → 仍不画。
    m.jump_start.set(0.0);
    assert!(!draw_any_hand(&m), "落地站定无按键仍不画调整手");
}

/// 眼睛朝向（官方 RenderTee6 口径）：走路/站立时整双眼随移动方向偏移
/// ★ 眼神停留窗：慢节奏打字（两次按键间隙）目标短暂消失时，眼睛沿用上次目标
/// 一小段，不立刻回正——否则视线回正又移回，看起来眼神飘忽。窗口=手停留窗（HAND_KEY_LINGER_MS）。
#[test]
fn gaze_holds_briefly_after_target_disappears() {
    let cfg = enabled_config();
    let mut m = KeyboardPetModule::new(&cfg);
    m.set_screen(ScreenRect::new(0, 0, 1000, 800));
    m.skin = Some(hand_skin());
    m.skin_id = "test-gaze-linger".into();
    m.now_ms.set(3000.0);
    m.set_cursor(500.0, 400.0);
    m.now_ms.set(9000.0); // 鼠标静默，非 mousing

    let (kb_x, kb_y) = {
        let s = m.skin.as_ref().unwrap();
        let kb = s.kb_layout.as_ref().unwrap();
        ((s.scene.0 as f32 - kb.width) / 2.0, s.scene.1 as f32 - kb.height - super::KB_BOTTOM_PAD)
    };
    let gaze = |m: &KeyboardPetModule| {
        let s = m.skin.as_ref().unwrap();
        m.gaze_anchor(s.kb_layout.as_ref().unwrap(), kb_x, kb_y, (0.0, 0.0))
    };

    // 建立目标：按住屏幕右侧的 KeyD。
    m.held.insert("KeyD".into(), (KeyCode::Char('d'), 1));
    m.last_key = Some("KeyD".into());
    let with_key = gaze(&m);
    assert!(with_key.is_some(), "按着键应有注视目标");

    // 松开键（目标消失），但距上次 <停留窗 → 仍沿用。
    m.held.clear();
    m.last_key = None;
    m.now_ms.set(9200.0); // +200ms < 220ms
    assert_eq!(gaze(&m), with_key, "停留窗内应沿用上次注视目标，不回正");

    // 超过停留窗 → 回正（None）。上次目标写在 9000（建立时），这里推到 9000+600。
    m.now_ms.set(9000.0 + super::super::HAND_KEY_LINGER_MS + 100.0);
    assert_eq!(gaze(&m), None, "停留窗过期后注视目标应清空（正视前方）");
}

/// ★ 用户报的 bug（2026-12-15）：移鼠标马上停下、再敲键盘另一边的键，眼睛/身体还盯着鼠标。
/// 根因：旧 gaze 在 mouse_active（linger 1.2s）时优先鼠标件。修法：键盘键信号优先——
/// 只要没真按着鼠标键、且有键盘键信号，就看向键盘键，不被 linger 的鼠标拽住。
#[test]
fn gaze_follows_key_over_lingering_mouse() {
    let cfg = mouse_config();
    let mut m = KeyboardPetModule::new(&cfg);
    m.set_screen(ScreenRect::new(0, 0, 1000, 800));
    m.skin = Some(hand_skin());
    m.skin_id = "test-gaze-key-over-mouse".into();
    m.now_ms.set(5000.0);
    m.set_cursor(900.0, 400.0);      // 移动鼠标 → mouse_move_ms=5000，linger 活跃
    m.now_ms.set(5100.0);            // 停下 100ms，仍在 1.2s linger 窗内
    let (kb_x, kb_y) = {
        let s = m.skin.as_ref().unwrap();
        let kb = s.kb_layout.as_ref().unwrap();
        ((s.scene.0 as f32 - kb.width) / 2.0, s.scene.1 as f32 - kb.height - super::KB_BOTTOM_PAD)
    };
    // 按住键盘键（非鼠标键），last_key 指向它。
    m.held.insert("KeyD".into(), (KeyCode::Char('d'), 1));
    m.last_key = Some("KeyD".into());
    let mouse_only = m.mouse_anchor(m.skin.as_ref().unwrap().kb_layout.as_ref().unwrap(), kb_x, kb_y, (0.0, 0.0));
    let gaze = m.gaze_anchor(m.skin.as_ref().unwrap().kb_layout.as_ref().unwrap(), kb_x, kb_y, (0.0, 0.0));
    let key_anchor = m.pressed_key_anchor(m.skin.as_ref().unwrap().kb_layout.as_ref().unwrap(), kb_x, kb_y, (0.0, 0.0));
    assert_eq!(gaze, key_anchor, "有键盘键信号时应看向键帽，不看 lingering 鼠标");
    assert_ne!(gaze, mouse_only, "不应被 linger 的鼠标件位置覆盖");
}

/// ★ 用户报的 bug：只移动鼠标（不按键）时眼睛没看鼠标。
/// 鼠标只移动不按键 → held 无键 → 旧 `pressed_key_anchor` 返回 None → 正视前方。
/// 修法：鼠标活跃时 gaze_anchor 取鼠标件中心（手按鼠标处）。本测试驱动真实光标事件、
/// held 全空，断言眼睛朝鼠标件（屏幕左侧）偏转。
#[test]
fn eyes_look_at_mouse_when_only_cursor_moves() {
    let cfg = mouse_config();
    let mut skin = hand_skin();
    skin.eyes.insert(
        "normal_m".to_string(),
        PartImage {
            bmp: Rc::new(RgbaBitmap::new(1, 1, vec![0; 4]).unwrap()),
            x: 0.0, y: 0.0, s: 1.0,
        },
    );
    let left_img = skin.eyes["normal"].bmp.clone();
    let right_img = skin.eyes["normal_m"].bmp.clone();
    let mut m = KeyboardPetModule::new(&cfg);
    m.set_screen(ScreenRect::new(0, 0, 1000, 800));
    m.skin = Some(skin);
    m.skin_id = "test-eye-mouse".into();
    m.blink_until.set(0.0);
    m.action.set(KeyboardPetAction::Type);

    let eye_mid_x = |m: &KeyboardPetModule| -> f32 {
        let mut dl = DrawList::new();
        m.draw(&mut dl, &cfg);
        let l = drawn_rect(&dl, &left_img).expect("左眼");
        let r = drawn_rect(&dl, &right_img).expect("右眼");
        (l.x + l.w / 2.0 + r.x + r.w / 2.0) / 2.0
    };

    // 基准：鼠标静默、无按键 → 正视前方。
    m.now_ms.set(5000.0);
    m.set_cursor(500.0, 400.0); // set_cursor 用 now=5000 续活跃窗
    m.now_ms.set(9000.0); // 4s 后早已过 1.2s 活跃窗 → 静默
    for i in 1..=12 {
        m.now_ms.set(9000.0 + i as f64 * 33.0);
        let mut dl = DrawList::new();
        m.draw(&mut dl, &cfg);
    }
    let mid_idle = eye_mid_x(&m);

    // 只移动光标（不按键）：set_cursor 刷新活跃窗，held 始终空。
    m.now_ms.set(20000.0);
    m.set_cursor(300.0, 500.0);
    m.held.clear();
    for i in 1..=12 {
        m.now_ms.set(20000.0 + i as f64 * 33.0);
        let mut dl = DrawList::new();
        m.draw(&mut dl, &cfg);
    }
    let mid_mouse = eye_mid_x(&m);

    assert!(
        mid_mouse < mid_idle - 1.0,
        "只移动鼠标（不按键）眼睛应看鼠标件（屏幕左侧）：{mid_idle} -> {mid_mouse}"
    );
    m.action.set(KeyboardPetAction::Idle);
}

/// （Offset.x = dir × 0.125 × BaseSize，眼距随 |dir| 收拢）；**打字时看向正按的
/// 键帽/鼠标**（game 夹具布局里 KeyD 在屏幕右侧、鼠标件在屏幕左侧），无按键按下
/// 时正视前方。
#[test]
fn eyes_look_at_the_pressed_key_while_typing() {
    let cfg = mouse_config();
    let mut skin = hand_skin();
    // 补一个指针不同的镜像眼：drawn_rect 才能分别找到左右两只。
    skin.eyes.insert(
        "normal_m".to_string(),
        PartImage {
            bmp: Rc::new(RgbaBitmap::new(1, 1, vec![0; 4]).unwrap()),
            x: 0.0,
            y: 0.0,
            s: 1.0,
        },
    );
    let left_img = skin.eyes["normal"].bmp.clone();
    let right_img = skin.eyes["normal_m"].bmp.clone();

    let mut m = KeyboardPetModule::new(&cfg);
    m.set_screen(ScreenRect::new(0, 0, 1000, 800));
    m.skin = Some(skin);
    m.skin_id = "test-eye-dir".into();
    m.now_ms.set(3000.0); // 鼠标早已停手
    m.blink_until.set(0.0); // 不闭眼

    // 返回（双眼中心 x，双眼间距）。
    let eye_mid = |m: &KeyboardPetModule| -> (f32, f32) {
        let mut dl = DrawList::new();
        m.draw(&mut dl, &cfg);
        let l = drawn_rect(&dl, &left_img).expect("左眼");
        let r = drawn_rect(&dl, &right_img).expect("右眼");
        let (lc, rc) = (l.x + l.w / 2.0, r.x + r.w / 2.0);
        ((lc + rc) / 2.0, (rc - lc).abs())
    };

    // 打字态基准：无按键按下 → 正视前方。
    m.action.set(KeyboardPetAction::Type);
    let (mid_none, sep_none) = eye_mid(&m);

    // 打字按屏幕右侧的键（KeyD）→ 眼睛右看；按鼠标件（屏幕左侧）→ 左看。
    // ★ 注视是指数平滑（EYE_LOOK_TAU_MS=100ms）：必须推进若干帧让收敛（98%+）
    // 再量，否则量到的是半路上的值。
    let converge = |m: &KeyboardPetModule, start: f64| {
        for i in 1..=12 {
            m.now_ms.set(start + i as f64 * 33.0);
            let mut dl = DrawList::new();
            m.draw(&mut dl, &cfg);
        }
    };
    m.held.insert("KeyD".into(), (KeyCode::Char('d'), 1));
    converge(&m, 3000.0);
    let (mid_key, sep_key) = eye_mid(&m);
    m.held.clear();
    m.held.insert("MouseLeft".into(), (KeyCode::MouseLeft, 1));
    converge(&m, 5000.0);
    let (mid_mouse, _) = eye_mid(&m);
    m.held.clear();
    m.action.set(KeyboardPetAction::Idle);
    // 上面打字段的侧身会残留（scene 每帧只按比例衰减），而本节量的是朝向/注视
    // 对眼位的贡献；不清零 lean 就会把 body_cx 的侧移混进来，让 0.125×base 的期望失真。
    m.body_lean_deg.set(0.0);

    assert!(
        mid_key > mid_none + 1.0,
        "打字按 KeyD（屏幕右侧）眼睛应右看：{mid_none} -> {mid_key}"
    );
    assert!(
        mid_mouse < mid_none - 1.0,
        "打字按鼠标件（屏幕左侧）眼睛应左看：{mid_none} -> {mid_mouse}"
    );
    assert!(
        sep_key < sep_none,
        "看向键帽时 |eye_dir|>0，眼距应收拢：{sep_none} -> {sep_key}"
    );

    // 站立朝右 / 朝左 → 眼睛整体偏向朝向（基准 = 正视）。
    m.dir.set(1.0);
    let (mid_right, sep_side) = eye_mid(&m);
    m.dir.set(-1.0);
    let (mid_left, _) = eye_mid(&m);

    // base = 200 场景单位（人物基座，只跟宽度走）；场景→屏幕比例 = dest.w / scene.0。
    let dest = m.dest_rect(&cfg);
    let scale = dest.w / 612.0;
    let expect_dx = 0.125 * 200.0 * scale;
    assert!(
        (mid_right - mid_none - expect_dx).abs() < 1.5,
        "朝右时双眼应整体右移 {expect_dx}px：{mid_none} -> {mid_right}"
    );
    assert!(
        (mid_left - mid_none + expect_dx).abs() < 1.5,
        "朝左时双眼应整体左移 {expect_dx}px：{mid_none} -> {mid_left}"
    );
    // 眼距：正视 0.075×base，侧向收拢到 (0.075−0.010)×base。
    let sep_full = 2.0 * 0.075 * 200.0 * scale;
    let sep_narrow = 2.0 * 0.065 * 200.0 * scale;
    assert!(
        (sep_none - sep_full).abs() < 1.5 && (sep_side - sep_narrow).abs() < 1.5,
        "眼距应随朝向收拢：正视 {sep_none}≈{sep_full}，侧向 {sep_side}≈{sep_narrow}"
    );
}

// ── 游戏官方表情（emote.rs）──

/// 图集切图：16 枚全出、128px/枚、格位顺序 = content.py:410-425（行优先）。
#[test]
fn emote_sheet_cuts_all_sixteen_grid_cells() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/Keyboard/emotes/default.png");
    let sheet = emote::EmoteSheet::load(&path).expect("随包表情图集应能加载");
    for (i, (kind, name, gx, gy)) in emote::Emote::ALL.iter().enumerate() {
        let sprite = sheet.sprite(*kind);
        assert_eq!(
            (sprite.w, sprite.h),
            (128, 128),
            "表情 {name} 应为 128px 单格"
        );
        // 行优先枚举序 == 格位序（枚举声明顺序即 content.py 顺序）。
        let expect = (gy * 4 + gx) as usize;
        assert_eq!(i, expect, "枚举顺序应与图集格位一致：{name}");
    }
}

/// 渲染：头顶浮起，满弹出期（h=1、无摆动、不透明）矩形 = base 大小、贴头顶锚点；
/// 2 秒周期结束后不再绘制。
#[test]
fn emote_floats_above_head_with_official_params() {
    let cfg = enabled_config();
    let skin = hand_skin();
    let mut m = KeyboardPetModule::new(&cfg);
    m.set_screen(ScreenRect::new(0, 0, 1000, 800));
    m.skin = Some(skin);
    m.skin_id = "test-emote".into();
    m.now_ms.set(1000.0);
    // 弹出完成、未摆动、未淡出：since = 1000ms。
    m.emote_play
        .borrow_mut()
        .replace((emote::Emote::Hearts, 0.0));

    let sheet = m.emote_sheet().expect("懒加载表情图集");
    let sprite = sheet.sprite(emote::Emote::Hearts);

    let mut dl = DrawList::new();
    m.draw(&mut dl, &cfg);
    let dest = m.dest_rect(&cfg);
    let scale = dest.w / 612.0;
    let r = drawn_rect(&dl, &sprite).expect("表情应被绘制");
    // 满弹出：宽 = EMOTE_SIZE × base（固定倍率，不随皮肤 body_fill 变，见渲染处注释）。
    let expect_w = super::emote::EMOTE_SIZE * 200.0 * scale;
    assert!(
        ((r.w - expect_w).abs()) < 2.0,
        "表情满弹出宽度应 = EMOTE_SIZE×base：{r:?} vs {expect_w}"
    );
    // 头顶：整体在人物上半区（tee 锚点 = 0.72×scene.1，头顶在其上方 23 单位）。
    // 不复刻 tee_y 的完整公式（含 alpha 底边/缝隙微调），只锁“明显在头顶上方”的区间。
    let foot_anchor = dest.y + dest.h * 0.72;
    let emote_bottom = r.y + r.h;
    assert!(
        emote_bottom < foot_anchor && emote_bottom > dest.y + dest.h * 0.15,
        "表情应悬在头顶与画面上部之间：底 {emote_bottom}，脚锚 {foot_anchor}"
    );
    // 周期结束（since = 2200ms > 2s）：不再绘制。
    m.now_ms.set(2200.0);
    let mut dl2 = DrawList::new();
    m.draw(&mut dl2, &cfg);
    assert!(drawn_rect(&dl2, &sprite).is_none(), "表情 2 秒周期后应消失");
}

/// 表情独立大小倍率（2026-12-14 用户反馈"表情有点大"）：`emote_scale` 乘在
/// `EMOTE_SIZE × base` 上（面板滑条 0.5~2.0）；≤0 视为未设置回落 1.0，出厂观感不变。
#[test]
fn emote_scale_multiplies_emote_size() {
    let mut cfg = enabled_config();
    let skin = hand_skin();
    let mut m = KeyboardPetModule::new(&cfg);
    m.set_screen(ScreenRect::new(0, 0, 1000, 800));
    m.skin = Some(skin);
    m.skin_id = "test-emote-scale".into();
    m.now_ms.set(1000.0); // 满弹出参考帧（h=1、无摆动、不透明）。
    m.emote_play
        .borrow_mut()
        .replace((emote::Emote::Hearts, 0.0));
    let sheet = m.emote_sheet().expect("随包表情图集");
    let sprite = sheet.sprite(emote::Emote::Hearts);
    let dest = m.dest_rect(&cfg);
    let scale = dest.w / 612.0;

    // ×2 倍率：满弹出宽度翻倍。
    cfg.keyboard_pet.emote_scale = 2.0;
    let mut dl = DrawList::new();
    m.draw(&mut dl, &cfg);
    let r = drawn_rect(&dl, &sprite).expect("×2 表情应被绘制");
    let expect = super::emote::EMOTE_SIZE * 200.0 * 2.0 * scale;
    assert!(
        (r.w - expect).abs() < 2.0,
        "emote_scale=2 应放大到两倍：{r:?} vs {expect}"
    );

    // ≤0 未设置：回落 1.0，与出厂观感一致。
    cfg.keyboard_pet.emote_scale = 0.0;
    let mut dl0 = DrawList::new();
    m.draw(&mut dl0, &cfg);
    let r0 = drawn_rect(&dl0, &sprite).expect("未设置倍率表情应被绘制");
    let expect1 = super::emote::EMOTE_SIZE * 200.0 * scale;
    assert!(
        (r0.w - expect1).abs() < 2.0,
        "emote_scale≤0 应回落 1.0：{r0:?} vs {expect1}"
    );
}

/// 表情长出段按官方口径：quad **只缩高度**（宽恒 64、高 64h），中心
/// `y − 23 − 32h`；摆动期是"先把精灵缩放成 64×64h 再旋转"（平面交给 Canvas）
/// （players.cpp `RenderQuadContainerAsSprite(…, 1.f, (64.f*h)/64.f)`——第二个参数
/// 是 **x 缩放 1.0**）。曾把它误读成"宽高同比缩成正方形"，长出期气泡窄一半。
#[test]
fn emote_pop_scales_height_only_like_the_game() {
    let cfg = enabled_config();
    let skin = hand_skin();
    let mut m = KeyboardPetModule::new(&cfg);
    m.set_screen(ScreenRect::new(0, 0, 1000, 800));
    m.skin = Some(skin);
    m.skin_id = "test-emote-pop".into();
    m.emote_play
        .borrow_mut()
        .replace((emote::Emote::Hearts, 0.0));
    let sheet = m.emote_sheet().expect("随包表情图集");
    let sprite = sheet.sprite(emote::Emote::Hearts);

    // 满弹出参考帧：since=1000（h=1、摆动已过、未淡出）→ 表情格 = EMOTE_SIZE×base。
    m.now_ms.set(1000.0);
    let mut dl = DrawList::new();
    m.draw(&mut dl, &cfg);
    let full = drawn_rect(&dl, &sprite).expect("满尺寸表情");
    let dest = m.dest_rect(&cfg);
    let scale = dest.w / 612.0;
    // EMOTE_SIZE=0.62 → 满弹出 = 124 场景单位（固定倍率，不随皮肤变）。
    let em = super::emote::EMOTE_SIZE * 200.0;
    assert!(
        (full.w - em * scale).abs() < 2.0 && (full.h - em * scale).abs() < 2.0,
        "满弹出应 = EMOTE_SIZE×base（{em} 单位）：{full:?}"
    );

    // 长出段：since=50ms → h=0.5，摆动 π/6·sin(2π·0.25) = 30°。
    // 平面视角应直接旋转原精灵，内容矩形仍是宽 em、高 em/2；3D 才需要预烘。
    m.now_ms.set(50.0);
    let mut dl2 = DrawList::new();
    m.draw(&mut dl2, &cfg);
    use crate::core::draw::DrawCmd;
    let expected_turns = 30.0f32.to_radians() / (2.0 * std::f32::consts::PI);
    let (r, angle) = dl2
        .cmds()
        .iter()
        .find_map(|c| match c {
            DrawCmd::Image { idx, dest, angle, .. }
                if Rc::ptr_eq(&dl2.images()[*idx], &sprite) =>
            {
                Some((*dest, *angle))
            }
            _ => None,
        })
        .expect("长出期表情应走原精灵的旋转图像");
    assert!(
        (angle - expected_turns).abs() < 1e-4,
        "50ms 摆动角应为 30°（{expected_turns} 圈），实际 {angle}"
    );
    assert!(
        (r.w - em * scale).abs() < 2.0,
        "平面旋转内容矩形宽度应恒为 EMOTE_SIZE×base：{r:?}"
    );
    assert!(
        (r.h - em * 0.5 * scale).abs() < 2.0,
        "h=0.5 的 quad 只缩高度，内容矩形高度应为其一半：{r:?}"
    );
    assert!(
        r.w > r.h + 5.0,
        "气泡必须宽大于高（宽恒定、只缩高度）；画成方形说明宽度又被 h 乘了：{r:?}"
    );
    assert!(
        r.h < full.h,
        "长出中的高度必须小于满尺寸：{r:?} vs {full:?}"
    );
}

/// 触发器（2026-12-20 表情间隔新规）：唤醒 → exclamation；最短升级间隔内连击**不**覆盖；
/// 持续快敲跨过 escalate_min_gap_ms(3000ms) 后，更高强度（强度5）可提前触发愤怒系符号；
/// 同档在完整冷却(10s)内不重触发。
#[test]
fn emote_triggers_on_wake_and_typing_burst() {
    let cfg = enabled_config();
    let m = KeyboardPetModule::new(&cfg);
    m.now_ms.set(5000.0);
    // 固定强度表：关邻档、每档单符号，钉死强度5=Deviltee。
    let mut te = behavior::TypingEmotion {
        neighbor_spill: 0.0,
        ..Default::default()
    };
    for (l, name) in te.levels.iter_mut().zip(
        ["zzz", "hearts", "exclamation", "oop", "deviltee"].iter(),
    ) {
        l.emotes = vec![((*name).to_string(), 1)];
    }
    m.typing_emotion.replace(te);

    // 唤醒（强度1 + 空闲首键 → 惊讶特权）。
    m.sleeping.set(true);
    m.record_activity();
    assert!(!m.sleeping.get(), "应被唤醒");
    assert_eq!(
        m.emote_play.borrow().as_ref().map(|(e, _)| *e),
        Some(emote::Emote::Exclamation),
        "唤醒应触发 exclamation"
    );

    // 刚唤醒已冒感叹号（占住冷却）：立刻 15 连击（间隔 1ms，cps 很快升高）在最短升级间隔
    // 3000ms/完整冷却 10000ms 内都不得再触发——旧版会在一次连击里连冒多个表情。
    for i in 0..15 {
        m.now_ms.set(5000.0 + i as f64);
        m.record_activity();
    }
    assert_eq!(
        m.emote_play.borrow().as_ref().map(|(e, _)| *e),
        Some(emote::Emote::Exclamation),
        "唤醒后的最短升级间隔内不得被连击覆盖（表情不再连冒）"
    );
    assert_eq!(
        m.emote_play.borrow().as_ref().unwrap().1,
        5000.0,
        "被闸门挡下时不更新表情起始时间"
    );
    // 持续快速打字（每 50ms 一键）跨过最短升级间隔：约 3s 后 cps≈20→强度5>上次强度1，
    // 允许提前于完整冷却触发 → Deviltee（官方→angry）。
    let mut t = 5000.0 + 3100.0;
    let mut hit = false;
    for _ in 0..80 {
        m.now_ms.set(t);
        m.record_activity();
        if matches!(
            m.emote_play.borrow().as_ref().map(|(e, _)| *e),
            Some(emote::Emote::Deviltee)
        ) {
            hit = true;
            break;
        }
        t += 50.0;
    }
    assert!(hit, "持续快敲跨过最短升级间隔后应触发强度5愤怒系符号（官方→angry）");
    let after_burst = m.emote_play.borrow().as_ref().unwrap().1;
    // 同档/非升级：完整冷却(10000ms)内继续快敲不覆盖（仍是 Deviltee 且起始时间不变）。
    for i in 0..20 {
        m.now_ms.set(after_burst + 100.0 + i as f64 * 50.0);
        m.record_activity();
    }
    assert_eq!(
        m.emote_play.borrow().as_ref().map(|(e, _)| *e),
        Some(emote::Emote::Deviltee),
        "完整冷却内同档不应重触发"
    );
    assert_eq!(
        m.emote_play.borrow().as_ref().unwrap().1,
        after_burst,
        "完整冷却内表情起始时间不变"
    );
}

/// 睡眠：入睡即冒第一枚 zzz，之后每 5 秒重放。
#[test]
fn emote_zzz_repeats_while_sleeping() {
    let cfg = enabled_config();
    let mut m = KeyboardPetModule::new(&cfg);
    m.set_screen(ScreenRect::new(0, 0, 1000, 800));
    let skin = parts_skin_with_eyes(&["normal"]);
    m.skin = Some(skin);
    m.now_ms.set(100.0);
    // 概率入睡（2026-12-12）：直接进入睡眠，专测 zzz 重复节奏（入睡来源另测）。
    let beh = m.behavior.get();
    m.enter_sleep(100.0, beh);
    let tick = |m: &mut KeyboardPetModule, t: f64| {
        m.tick(
            &Tick {
                raw_ms: t as f32,
                smooth_ms: t as f32,
                dt_ms: 33.0,
                elapsed_ms: t,
            },
            &cfg,
            &None,
        );
    };
    tick(&mut m, 200.0); // 首枚 zzz（emote_next_zzz=100）
    assert!(m.sleeping.get(), "应在睡");
    assert_eq!(
        m.emote_play.borrow().as_ref().map(|(e, _)| *e),
        Some(emote::Emote::Zzz),
        "入睡应冒 zzz"
    );
    tick(&mut m, 5_300.0); // 距上次 200ms 已 > 5s → 重放
    let played = *m.emote_play.borrow();
    let (_, start) = played.unwrap();
    assert!(
        (5_200.0..=5_300.0).contains(&start),
        "zzz 应在 5s 阈值后的首个 tick 重放：start={start}"
    );
}

// ── 武器攻击与钩锁（props.rs，计划 P2/P3）──

/// game.png 切图：武器 body 单格尺寸对照 content.py:355-385；muzzle 仅 gun/shotgun；
/// 钩头 2:1、链 1:1。
#[test]
fn game_sheet_cuts_weapons_muzzles_and_hook() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/Keyboard/weapons/default.png");
    let sheet = props::GameSheet::load(&path).expect("随包 game.png 应能加载");
    // hammer 4×3 = 128×96；gun 4×2 = 128×64；shotgun 8×2 = 256×64。
    assert_eq!(
        (
            sheet.body(props::Weapon::Hammer).w,
            sheet.body(props::Weapon::Hammer).h
        ),
        (128, 96)
    );
    assert_eq!(
        (
            sheet.body(props::Weapon::Gun).w,
            sheet.body(props::Weapon::Gun).h
        ),
        (128, 64)
    );
    assert_eq!(
        (
            sheet.body(props::Weapon::Shotgun).w,
            sheet.body(props::Weapon::Shotgun).h
        ),
        (256, 64)
    );
    // ninja 8×2 = 256×64（content.py:365）。
    assert_eq!(
        (
            sheet.body(props::Weapon::Ninja).w,
            sheet.body(props::Weapon::Ninja).h
        ),
        (256, 64)
    );
    // muzzle：gun/shotgun 三帧 + ninja hadoken 三帧，其余武器无。
    for w in [
        props::Weapon::Gun,
        props::Weapon::Shotgun,
        props::Weapon::Ninja,
    ] {
        for f in 0..3 {
            assert!(sheet.muzzle(w, f).is_some(), "{w:?} 应有第 {f} 帧 muzzle");
        }
    }
    for w in [
        props::Weapon::Hammer,
        props::Weapon::Grenade,
        props::Weapon::Laser,
    ] {
        assert!(sheet.muzzle(w, 0).is_none(), "{w:?} 不应有 muzzle");
    }
    // hook_chain (1×1=32) / hook_head (2×1=64×32)。
    assert_eq!((sheet.chain().w, sheet.chain().h), (32, 32));
    assert_eq!((sheet.head().w, sheet.head().h), (64, 32));
}

/// 攻击生命周期：fx_phase 1 → 超时清场 → 0；钩锁同理且强制站定、目标在场景内。
#[test]
fn attack_and_hook_lifecycle() {
    let cfg = enabled_config();
    let mut m = KeyboardPetModule::new(&cfg);
    m.set_screen(ScreenRect::new(0, 0, 1000, 800));
    m.now_ms.set(1000.0);
    assert_eq!(m.fx_phase(), 0);

    // 武器攻击。
    m.start_attack(None);
    assert_eq!(m.fx_phase(), 1, "start_attack 后应处于攻击相位");
    m.now_ms.set(1000.0 + 100.0);
    assert_eq!(m.fx_phase(), 1, "攻击窗口内仍为 1");
    m.now_ms.set(1000.0 + 700.0); // > ATTACK_MS(620)
    assert_eq!(m.fx_phase(), 0, "攻击超时应清场");
    assert!(m.attack_now().is_none());

    // 钩锁：强制站定 + 目标落在场景内 + 超时清场。
    m.now_ms.set(2000.0);
    m.dir.set(1.0);
    m.start_hook();
    assert_eq!(m.fx_phase(), 2, "start_hook 后应处于钩锁相位");
    assert!(
        matches!(
            m.action.get(),
            KeyboardPetAction::Idle | KeyboardPetAction::Type
        ),
        "钩锁起手应定中站定"
    );
    let hook = m.hook_now().expect("钩锁进行中");
    let (tx, ty) = hook.target;
    assert!(
        tx > 0.0 && tx < m.scene_w() as f32 && ty < 40.0,
        "钩点应贴窗口上缘且在场景内：{tx},{ty}"
    );
    m.now_ms.set(2000.0 + 1700.0); // > HOOK_TOTAL_MS(1600)
    assert_eq!(m.fx_phase(), 0, "钩锁超时应清场");
}

/// 窄画布（场景宽 < 80）抽中钩锁也不能 panic：`f32::clamp(min, max)` 在
/// min > max 时直接 panic，而皮肤 canvas 来自用户磁盘（编码纪律：模块内不留 panic）。
#[test]
fn hook_target_does_not_panic_on_a_tiny_scene() {
    let cfg = enabled_config();
    let mut skin = parts_skin_with_eyes(&["normal"]);
    skin.scene = (60, 60);
    let mut m = KeyboardPetModule::new(&cfg);
    m.set_screen(ScreenRect::new(0, 0, 1000, 800));
    m.skin = Some(skin);
    m.skin_id = "test-tiny-scene".into();
    m.now_ms.set(1000.0);
    m.dir.set(1.0);
    m.start_hook();
    let hook = m.hook_now().expect("钩锁应起手");
    assert!(
        hook.target.0.is_finite() && hook.target.0 >= 40.0,
        "钩点必须落在有限坐标（不 panic）：{:?}",
        hook.target
    );
}

/// calm 方案的特效概率入抽签（sum-based 模数）：attack 14 / hook 8 / jump 20。
#[test]
fn calm_behavior_has_special_chances() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/Keyboard");
    let b = super::super::behavior::load(&root, "");
    assert_eq!(b.attack_chance, 14, "calm.attack_chance");
    assert_eq!(b.hook_chance, 8, "calm.hook_chance");
    assert_eq!(b.jump_chance, 20, "calm.jump.chance");
    // 概率总和 > 100 也要正确判定（sum-based 模数回归锁）。
    assert!(
        b.wander_chance
            + b.run_chance
            + b.idle_chance
            + b.attack_chance
            + b.hook_chance
            + b.jump_chance
            > 100
    );
}

/// 武器比例与相对位置完全按官方口径（用户要求）：
/// visual_size = quad 对角线长（hammer/shotgun/grenade 96 / gun 64 / laser 92），
/// offset = tee Position 到武器中心的偏移，握手只有 gun/shotgun/grenade 有。
#[test]
fn weapon_geometry_matches_official_ddnet() {
    use props::Weapon;
    assert_eq!(Weapon::Hammer.visual_size(), 96.0);
    assert_eq!(Weapon::Gun.visual_size(), 64.0);
    assert_eq!(Weapon::Shotgun.visual_size(), 96.0);
    assert_eq!(Weapon::Grenade.visual_size(), 96.0);
    assert_eq!(Weapon::Laser.visual_size(), 92.0);
    assert_eq!(Weapon::Ninja.visual_size(), 96.0);
    assert_eq!(Weapon::Hammer.offsets(), (4.0, -20.0));
    assert_eq!(Weapon::Gun.offsets(), (32.0, 4.0));
    assert_eq!(Weapon::Shotgun.offsets(), (24.0, -2.0));
    assert_eq!(Weapon::Grenade.offsets(), (24.0, -2.0));
    assert_eq!(Weapon::Laser.offsets(), (24.0, -2.0));
    assert_eq!(Weapon::Ninja.offsets(), (0.0, 0.0));
    assert!(Weapon::Gun.hand_pose().is_some());
    assert!(Weapon::Shotgun.hand_pose().is_some());
    assert!(Weapon::Grenade.hand_pose().is_some());
    assert!(Weapon::Hammer.hand_pose().is_none());
    assert!(Weapon::Laser.hand_pose().is_none());
    assert!(Weapon::Ninja.hand_pose().is_none());
    assert_eq!(Weapon::Gun.hand_pose().unwrap().1, (-15.0, 4.0));
    // 枪口/特效在**起手帧**出现：官方 AttackTicksPassed 从 m_AttackTick 起算，
    // 不是等 200ms 挥击结束（旧实现把 gun/shotgun 填成 200），ninja 同为 0。
    assert_eq!(Weapon::Gun.fire_at(), 0.0);
    assert_eq!(Weapon::Shotgun.fire_at(), 0.0);
    assert_eq!(Weapon::Ninja.fire_at(), 0.0);
}

/// 武器 quad（官方 players.cpp:1096-1101）保持对角线 = VisualSize、内容不拉伸。
/// E2：平视改为 Canvas 直接旋转源图，不再每帧烘 hypot 正方形。
#[test]
fn weapon_quad_keeps_official_diagonal_without_baking() {
    let cfg = enabled_config();
    let skin = hand_skin();
    let body_bmp = skin.body.bmp.clone();
    // 直接注入图集：模块懒加载走 exe 目录，测试进程里通常没有随包 game.png。
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/Keyboard/weapons/default.png");
    let sheet = std::rc::Rc::new(props::GameSheet::load(&path).expect("随包 game.png 应能加载"));
    let gun_body = std::rc::Rc::clone(sheet.body(props::Weapon::Gun));
    let src_ratio = gun_body.w as f32 / gun_body.h as f32;
    let mut m = KeyboardPetModule::new(&cfg);
    m.game_sheet = std::cell::RefCell::new(Some(Some(sheet)));
    m.set_screen(ScreenRect::new(0, 0, 1000, 800));
    m.skin = Some(skin);
    m.skin_id = "test-weapon-quad".into();
    m.held_weapon.set(props::Weapon::Gun);
    m.now_ms.set(3000.0);

    let mut dl = DrawList::new();
    m.draw(&mut dl, &cfg);
    use crate::core::draw::DrawCmd;
    let dest_of = |idx: usize| {
        dl.cmds()
            .iter()
            .find_map(|c| match c {
                DrawCmd::Image { idx: i, dest, .. } if *i == idx => Some(*dest),
                _ => None,
            })
            .unwrap_or_else(|| panic!("图 {idx} 应被绘制"))
    };
    let body_idx = dl
        .images()
        .iter()
        .position(|b| Rc::ptr_eq(b, &body_bmp))
        .expect("身体位图应被绘制");
    let body_dest = dest_of(body_idx);
    let weapon_dest = dl
        .cmds()
        .iter()
        .find_map(|c| match c {
            DrawCmd::Image { idx, dest, .. }
                if Rc::ptr_eq(&dl.images()[*idx], &gun_body) =>
            {
                Some(*dest)
            }
            _ => None,
        })
        .expect("gun 的源图应被直接绘制（不再烘成 144×144）");
    // 内容矩形保留源宽高比；对角线应等于官方 quad（body 宽 × VisualSize/64）。
    let expect = body_dest.w * props::Weapon::Gun.visual_size() / 64.0;
    let diag = weapon_dest.w.hypot(weapon_dest.h);
    assert!(
        (diag - expect).abs() < 2.0,
        "gun 内容对角线应为 {expect:.1}（quad = VisualSize），实际 {weapon_dest:?}"
    );
    assert!(
        (weapon_dest.w / weapon_dest.h - src_ratio).abs() < 0.05,
        "gun 内容矩形应保留源图 {src_ratio:.2}:1，不能烘成正方形，实际 {weapon_dest:?}"
    );
}

/// 常驻武器按时间槽轮换，官方 6 把都要出现。
#[test]
fn held_weapon_rotates_through_all_six() {
    use props::Weapon;
    let at = |slot: u64| props::auto_weapon((slot * props::WEAPON_ROTATE_MS) as f64 + 1.0);
    assert_eq!(at(0), Weapon::Hammer);
    assert_eq!(at(1), Weapon::Gun);
    assert_eq!(at(2), Weapon::Shotgun);
    assert_eq!(at(3), Weapon::Grenade, "炮（榴弹发射器）必须出现在轮换里");
    assert_eq!(at(4), Weapon::Laser);
    assert_eq!(at(5), Weapon::Ninja, "官方第六把 ninja 必须出现在轮换里");
    assert_eq!(at(6), Weapon::Hammer, "6 槽后应循环回锤子");
}

/// 6 把武器都能真的画出来，且 quad = `VisualSize`（正方形画布、不额外缩放）。
/// 桌宠按时间槽轮换（锤→枪→散弹→榴弹→激光→ninja），每条路径都必须可用。
#[test]
fn every_weapon_renders_with_official_quad() {
    let cfg = enabled_config();
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/Keyboard/weapons/default.png");
    for w in [
        props::Weapon::Hammer,
        props::Weapon::Gun,
        props::Weapon::Shotgun,
        props::Weapon::Grenade,
        props::Weapon::Laser,
        props::Weapon::Ninja,
    ] {
        let s = hand_skin();
        let body_bmp = s.body.bmp.clone();
        let sheet = std::rc::Rc::new(props::GameSheet::load(&path).expect("加载"));
        let weapon_body = std::rc::Rc::clone(sheet.body(w));
        let src_ratio = weapon_body.w as f32 / weapon_body.h as f32;
        let mut m = KeyboardPetModule::new(&cfg);
        m.game_sheet = std::cell::RefCell::new(Some(Some(sheet)));
        m.set_screen(ScreenRect::new(0, 0, 1000, 800));
        m.skin = Some(s);
        m.skin_id = format!("test-weapon-{w:?}");
        m.held_weapon.set(w);
        m.now_ms.set(3000.0);

        let mut dl = DrawList::new();
        m.draw(&mut dl, &cfg);
        use crate::core::draw::DrawCmd;
        let idx = dl
            .images()
            .iter()
            .position(|b| Rc::ptr_eq(b, &weapon_body))
            .unwrap_or_else(|| panic!("{w:?} 的 body 应以源图直接绘制"));
        let dest_of = |idx: usize| {
            dl.cmds()
                .iter()
                .find_map(|c| match c {
                    DrawCmd::Image { idx: i, dest, .. } if *i == idx => Some(*dest),
                    _ => None,
                })
                .unwrap_or_else(|| panic!("图 {idx} 应被绘制"))
        };
        let dest = dest_of(idx);
        // 以身体在屏幕上的实际尺寸为基准：body 画满 64 单位，武器 quad = VisualSize。
        let body_idx = dl
            .images()
            .iter()
            .position(|b| std::rc::Rc::ptr_eq(b, &body_bmp))
            .expect("身体位图应被绘制");
        let body_w = dest_of(body_idx).w;
        let expect = body_w * w.visual_size() / 64.0;
        let diag = dest.w.hypot(dest.h);
        assert!(
            (diag - expect).abs() < 2.0,
            "{w:?} quad 对角线应为 身体宽×VisualSize/64 = {expect:.1}，实际 {dest:?}"
        );
        assert!(
            (dest.w / dest.h - src_ratio).abs() < 0.05,
            "{w:?} 内容矩形应保留源图 {src_ratio:.2}:1，实际 {dest:?}"
        );
    }
}

/// 武器必须画在人物**之前**——官方 `RenderHand`(846-848) → `RenderTee`(866)、
/// teeview `Canvas.merge`（weapon → hand → … → body）都是这么叠的。
/// 后画的身体会盖住先画的武器，这就是游戏里"锤子挂在人物身后"的观感；
/// 反过来（武器最后画）会变成糊在脸上。
#[test]
fn weapon_is_drawn_behind_the_tee() {
    let cfg = enabled_config();
    let skin = hand_skin();
    let body_bmp = skin.body.bmp.clone();
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/Keyboard/weapons/default.png");
    let sheet = std::rc::Rc::new(props::GameSheet::load(&path).expect("随包 game.png 应能加载"));
    let hammer_body = std::rc::Rc::clone(sheet.body(props::Weapon::Hammer));
    let mut m = KeyboardPetModule::new(&cfg);
    m.game_sheet = std::cell::RefCell::new(Some(Some(sheet)));
    m.set_screen(ScreenRect::new(0, 0, 1000, 800));
    m.skin = Some(skin);
    m.skin_id = "test-weapon-z".into();
    m.held_weapon.set(props::Weapon::Hammer);
    m.now_ms.set(3000.0);

    let mut dl = DrawList::new();
    m.draw(&mut dl, &cfg);
    use crate::core::draw::DrawCmd;
    // E2：平面直接画原始源图（不再烘成 160×160）。
    let weapon_idx = dl
        .images()
        .iter()
        .position(|b| Rc::ptr_eq(b, &hammer_body))
        .expect("hammer body 应以源图直接绘制");
    let body_idx = dl
        .images()
        .iter()
        .position(|b| std::rc::Rc::ptr_eq(b, &body_bmp))
        .expect("身体位图应被绘制");
    let pos_of = |idx: usize| {
        dl.cmds()
            .iter()
            .position(|c| matches!(c, DrawCmd::Image { idx: i, .. } if *i == idx))
            .expect("命令应存在")
    };
    assert!(
        pos_of(weapon_idx) < pos_of(body_idx),
        "武器必须画在身体之前（在人物身后、被遮挡）"
    );
}

/// 攻击收尾不得把武器淡出：曾按"收武器"润色在最后 120 ms 把 alpha 压到 0，
/// 620 ms 一过又由常驻武器以满 alpha 重画（同一把、同一姿态）——用户看到的就是
/// "攻击收尾时画面闪一下"（实测：拿锤子时偶尔闪）。
#[test]
fn attack_end_never_fades_the_weapon_out() {
    let cfg = enabled_config();
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/Keyboard/weapons/default.png");
    let sheet = props::GameSheet::load(&path).expect("随包 game.png 应能加载");
    let mut m = KeyboardPetModule::new(&cfg);
    m.game_sheet = std::cell::RefCell::new(Some(Some(std::rc::Rc::new(sheet))));
    m.set_screen(ScreenRect::new(0, 0, 1000, 800));
    m.skin = Some(hand_skin());
    m.skin_id = "test-attack-alpha".into();
    m.held_weapon.set(props::Weapon::Hammer);
    m.now_ms.set(3000.0);
    m.start_attack(None);

    use crate::core::draw::DrawCmd;
    let min_image_alpha = |m: &KeyboardPetModule| -> f32 {
        let mut dl = DrawList::new();
        m.draw(&mut dl, &cfg);
        dl.cmds()
            .iter()
            .filter_map(|c| match c {
                DrawCmd::Image { alpha, .. } => Some(*alpha),
                _ => None,
            })
            .fold(f32::INFINITY, f32::min)
    };
    // 旧淡出窗口是 500..620 ms；逐帧跨过收尾点，任何一帧都不许变暗。
    for since in [0.0, 250.0, 500.0, 560.0, 600.0, 619.0, 630.0, 900.0] {
        m.now_ms.set(3000.0 + since);
        let min_alpha = min_image_alpha(&m);
        assert!(
            min_alpha >= 1.0,
            "攻击收尾不得淡出武器（since={since}ms，最小 alpha={min_alpha}）"
        );
    }
}

/// 第一大类"旁观坐姿"：完全照抄官方 `content.py:496-510` 的 `sit_left`/`sit_right`，
/// 两只脚都在**同一侧**、同角度，body 比 idle 下沉 3 单位。
///
/// ★ 关键：`m_Angle` 单位是**转数**（渲染时 ×2π），官方値 ±0.1 圈 = ±36°。
/// 曾误写成 `-36.0`（度），被 `foot_angle_index` clamp 到最偏角度——因此这里
/// 连数值带单位一起锁死，不能只断言"两脚同号"。
#[test]
fn sit_pose_keeps_both_feet_on_one_side() {
    for (dir, sign) in [(1.0f32, 1.0f32), (-1.0, -1.0)] {
        let p = tee::sit_pose(dir);
        assert!(
            p.foot_b.0.signum() == sign && p.foot_f.0.signum() == sign,
            "dir={dir}: 两只脚都应在同一侧，实际 {:?} / {:?}",
            p.foot_b,
            p.foot_f
        );
        assert!(p.foot_b.0 * p.foot_f.0 > 0.0, "两脚必须同号（同侧）");
        assert_eq!(p.foot_b.2, p.foot_f.2, "两脚角度相同（都朝一边）");
        // 官方 sit_right back=12/front=8、sit_left 取镜像；y 与 idle 同为 base 的 10。
        assert!(
            (p.foot_b.0 - 12.0 * sign).abs() < 0.01 && (p.foot_f.0 - 8.0 * sign).abs() < 0.01,
            "dir={dir}: 脚位应为官方 (12/8)×{sign}，实际 {:?} / {:?}",
            p.foot_b,
            p.foot_f
        );
        // 角度是转数：官方 ±0.1 圈（-0.1 给 sit_right，+0.1 给 sit_left）。
        assert!(
            (p.foot_b.2 + 0.1 * sign).abs() < 1e-6,
            "dir={dir}: 脚角应为 ±0.1 **圈**（±36°），实际 {}；写成度数会被 clamp 到最偏角度",
            p.foot_b.2
        );
        assert!(
            p.foot_b.2.abs() <= -super::super::foot_bake::FOOT_ANGLE_MIN,
            "脚角必须落在预烘区间内（转数）"
        );
        let idle = tee::tee_pose(KeyboardPetAction::Idle, 0.0, dir);
        assert!(
            (p.body.1 - idle.body.1 - 3.0).abs() < 0.01,
            "坐下应比 idle 下沉 3 单位：{} vs {}",
            p.body.1,
            idle.body.1
        );
    }
}

/// 旁观坐姿的触发：无交互 10 s 且行为停在 Idle 才坐；按键/走动/跳跃/攻击都不坐。
#[test]
fn idle_sits_down_after_a_while_without_input() {
    let cfg = enabled_config();
    let mut m = KeyboardPetModule::new(&cfg);
    m.set_screen(ScreenRect::new(0, 0, 1000, 800));
    m.skin = Some(hand_skin());
    m.skin_id = "test-sit".into();
    m.action.set(KeyboardPetAction::Idle);
    m.last_activity.set(0.0);

    m.now_ms.set(5_000.0);
    assert!(!m.resting_sit(), "5 秒还不该坐下");
    m.now_ms.set(11_000.0);
    assert!(m.resting_sit(), "11 秒无交互应坐下");

    m.held.insert("KeyA".into(), (KeyCode::Char('a'), 1));
    assert!(!m.resting_sit(), "按键时不应坐");
    m.held.clear();

    m.action.set(KeyboardPetAction::Wander);
    assert!(!m.resting_sit(), "走动时不应坐");
    m.action.set(KeyboardPetAction::Idle);

    m.jump_start.set(10_500.0);
    assert!(!m.resting_sit(), "跳跃时不应坐");
}

/// 坐下概率旋钮（behavior.sit_chance）：抽到 Idle 但没掷中时只是站着待机，
/// 不再"过 10 秒必然坐下"。睡眠 / JSON 强制坐姿 / 打字坐姿不受此开关影响。
#[test]
fn sit_chance_gates_idle_sit_but_not_sleep_or_forced() {
    let cfg = enabled_config();
    let mut m = KeyboardPetModule::new(&cfg);
    m.set_screen(ScreenRect::new(0, 0, 1000, 800));
    m.skin = Some(hand_skin());
    m.skin_id = "test-sit-chance".into();
    m.action.set(KeyboardPetAction::Idle);
    m.last_activity.set(0.0);
    m.now_ms.set(11_000.0);

    // 掷签未中：长时间 Idle 也只是站着。
    m.sit_allowed.set(false);
    assert!(!m.resting_sit(), "sit_chance 未掷中时 Idle 超时不坐");
    // 掷签命中：恢复原行为。
    m.sit_allowed.set(true);
    assert!(m.resting_sit(), "sit_chance 命中时 Idle 超时照常坐");

    // 睡眠仍坐（独立于 sit_chance）。
    m.sit_allowed.set(false);
    m.sleeping.set(true);
    assert!(m.resting_sit(), "睡眠必坐，不受 sit_chance 影响");
    m.sleeping.set(false);

    // JSON 强制坐姿仍坐（独立于 sit_chance）。
    m.sit_allowed.set(false);
    m.force_sit_until.set(20_000.0);
    assert!(m.resting_sit(), "JSON 强制坐姿不受 sit_chance 影响");
}

/// 表情与姿态的官方口径：
///
/// - **坐姿不换表情图**——官方 AFK 只是 `EMOTE_BLINK`（闭眼），眼睛图案仍是当前表情；
///   之前"坐下 → happy"是自己发明的，用户反馈 sit 表情不对。
/// - 攻击中 → angry（桌宠的主动作表现，压过配置）。
/// - 闭眼 = `eyes_closed()`：睡眠 / 坐姿 / 主动眨眼；攻击时不闭眼。
#[test]
fn expression_follows_posture() {
    let cfg = enabled_config();
    let mut m = KeyboardPetModule::new(&cfg);
    m.set_screen(ScreenRect::new(0, 0, 1000, 800));
    m.skin = Some(parts_skin_with_eyes(&["normal", "happy", "angry"]));
    m.skin_id = "test-expr".into();
    m.action.set(KeyboardPetAction::Idle);
    m.last_activity.set(0.0);
    m.now_ms.set(20_000.0);

    assert!(m.resting_sit(), "20 秒无交互应已坐下");
    let skin = m.skin.as_ref().unwrap();
    assert_eq!(
        m.expression_now(&cfg, skin),
        cfg.keyboard_pet.expression,
        "坐姿不得换表情图（官方 AFK 只闭眼）"
    );
    assert!(m.eyes_closed(), "坐姿应闭眼（EMOTE_BLINK 口径）");

    m.start_attack(None);
    let skin = m.skin.as_ref().unwrap();
    assert_eq!(m.expression_now(&cfg, skin), "angry", "攻击中应 angry");
    assert!(!m.eyes_closed(), "攻击是主动作，不坐不闭眼");
}

/// 两套姿态严格分离（用户定义，勿合并）：
///
/// - **第一大类**（游戏风格 DDNet/teeview）：Idle / Wander / Run / Jump / 攻击 / 钩锁 /
///   表情，脚一律用官方 `ANIM_*` 脚帧。游戏自己也有"坐着"的 idle，但那是官方帧，
///   **不是**桌宠那对轴对称脚。
/// - **第二大类**（键盘桌宠）：只有打字态坐姿，双脚**轴对称**伸在身前（`feet_rest` 两张
///   都画）、双手**轴对称**前伸落键帽。
#[test]
fn sitting_feet_only_in_keyboard_mode() {
    // 坐姿脚只在真实皮肤里有（fixture 是简化手架），用随包 tee-default 量。
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/Keyboard");
    let skin = modular::load(
        &root,
        &modular::SkinIds {
            skin: "default",
            layout: "",
            hue: 0.0,
            style: super::super::keyboard::KeyboardPetStyle::builtin(),
            compact: false,
            key_size: 999.0,
        },
    )
    .expect("加载")
    .expect("随包皮肤应存在");
    let rest_imgs: Vec<_> = skin.feet_rest.values().map(|f| f.baked.clone()).collect();
    assert_eq!(rest_imgs.len(), 2, "随包皮肤应有一对轴对称坐姿脚");

    let cfg = enabled_config();
    let mut m = KeyboardPetModule::new(&cfg);
    m.set_screen(ScreenRect::new(0, 0, 1000, 800));
    m.skin = Some(skin);
    m.skin_id = "default".into();
    m.set_cursor(500.0, 400.0);
    m.now_ms.set(3000.0);
    m.action.set(KeyboardPetAction::Idle);

    let count_rest_feet = |m: &KeyboardPetModule| -> usize {
        let mut dl = DrawList::new();
        m.draw(&mut dl, &cfg);
        rest_imgs
            .iter()
            .filter(|img| drawn_rect(&dl, img).is_some())
            .count()
    };

    // 第一大类 Idle：官方 idle 脚（非轴对称），不出现坐姿脚。
    assert_eq!(count_rest_feet(&m), 0, "第一大类 Idle 不应画轴对称坐姿脚");

    // 第一大类走动 / 跳跃：同样不出现。
    m.action.set(KeyboardPetAction::Wander);
    assert_eq!(count_rest_feet(&m), 0, "第一大类走动不应画坐姿脚");
    m.action.set(KeyboardPetAction::Idle);
    m.jump_start.set(50.0);
    assert_eq!(count_rest_feet(&m), 0, "第一大类跳跃不应画坐姿脚");

    // 第二大类（打字态）：两只坐姿脚都在——轴对称。
    m.jump_start.set(0.0);
    m.held.insert("KeyA".into(), (KeyCode::Char('a'), 1));
    m.last_key = Some("KeyA".into());
    // 打字姿态由状态机决定（走到中央后才进 Type），绘制端不再看 held 推断。
    m.action.set(KeyboardPetAction::Type);
    assert_eq!(count_rest_feet(&m), 2, "第二大类打字态应画一对轴对称坐姿脚");
}

/// 官方 quad 尺寸锁：枪口先 70.93×35.48 缩放再旋转（不是正方形），
/// 钩头/链节是 24×16（不是精灵像素 64×32）。
#[test]
fn muzzle_and_hook_quads_use_official_sizes() {
    use crate::core::image::RgbaBitmap;
    let (gw, gh) = props::muzzle_quad_size(64.0);
    assert!((gw - 71.0016).abs() < 0.01, "gun muzzle 宽 {gw}");
    assert!((gh - 35.5008).abs() < 0.01, "gun muzzle 高 {gh}");
    assert!(((gw / gh) - 2.0).abs() < 0.01, "枪口必须是 2:1 矩形");
    let (sw, sh) = props::muzzle_quad_size(96.0);
    assert!((sw - 106.5024).abs() < 0.01 && (sh - 53.2512).abs() < 0.01);
    assert_eq!(
        (
            props::HOOK_HEAD_W_U,
            props::HOOK_HEAD_H_U,
            props::CHAIN_W_U,
            props::CHAIN_H_U
        ),
        (24.0, 16.0, 24.0, 16.0),
        "players.cpp:1111-1114 注册的是 24×16 quad"
    );

    // 烘焙次序：先按官方 quad 缩放再旋转，0° 时画布刚好是 quad 的像素尺寸。
    let src = RgbaBitmap::new(128, 64, vec![255u8; 128 * 64 * 4]).unwrap();
    let (bmp, bw, bh) = super::super::rotate_scaled_bitmap(&src, 0.0, gw, gh);
    assert_eq!((bmp.w, bmp.h), (72, 36), "枪口烘焙画布不应再是正方形");
    assert!((bw - gw).abs() < 0.01 && (bh - gh).abs() < 0.01);
    // 钩头精灵 64×32 被压进 24×16，不能按像素尺寸画成 64×32。
    let head = RgbaBitmap::new(64, 32, vec![255u8; 64 * 32 * 4]).unwrap();
    let (hbmp, hw, hh) =
        super::super::rotate_scaled_bitmap(&head, 0.0, props::HOOK_HEAD_W_U, props::HOOK_HEAD_H_U);
    assert_eq!((hbmp.w, hbmp.h, hw, hh), (24, 16, 24.0, 16.0));
}

/// 脚尖朝向：本作脚图有方向性（脚尖朝一侧），按 `dir` 水平镜像——朝左就用镜像
/// 变体（两只脚同时换），朝右原图。走路/跑动也要镜像，不只是坐姿（用户报的 bug：
/// 向左走脚尖仍朝右）。判据用红=原图/蓝=镜像脚的实际像素。
#[test]
fn feet_flip_follows_facing_direction() {
    use crate::core::image::RgbaBitmap;
    let red = || Rc::new(RgbaBitmap::new(64, 32, vec![255u8; 64 * 32 * 4]).unwrap());
    let blue = || {
        let mut px = vec![0u8; 64 * 32 * 4];
        for c in px.chunks_exact_mut(4) {
            c[2] = 255;
            c[3] = 255;
        }
        Rc::new(RgbaBitmap::new(64, 32, px).unwrap())
    };
    let color_of = |dl: &DrawList| -> Option<u8> {
        // 补丁 101：正对画面不再烘 72×72 旋转方形，直接用 64×32 原始脚图 + 旋转 quad。
        dl.images()
            .iter()
            .find(|b| b.w == 64 && b.h == 32)
            .map(|b| {
                let i = ((b.h as usize / 2 * b.w as usize) + b.w as usize / 2) * 4;
                if b.rgba[i] > 128 {
                    1
                } else {
                    2
                }
            })
    };
    let setup = |dir: f32, sit: bool| {
        let cfg = enabled_config();
        let mut skin = hand_skin();
        skin.feet_back = Some(PartImage {
            bmp: blue(),
            x: 0.0,
            y: 0.0,
            s: 1.0,
        });
        skin.feet_front = Some(PartImage {
            bmp: red(),
            x: 0.0,
            y: 0.0,
            s: 1.0,
        });
        let mut m = KeyboardPetModule::new(&cfg);
        m.set_screen(ScreenRect::new(0, 0, 1000, 800));
        m.skin = Some(skin);
        m.skin_id = format!("test-feet-flip-{dir}-{sit}");
        m.now_ms.set(3000.0);
        m.debug_backdate_activity(if sit { 20_000.0 } else { 0.0 });
        m.dir.set(dir);
        let mut dl = DrawList::new();
        m.draw(&mut dl, &cfg);
        color_of(&dl)
    };
    assert_eq!(setup(1.0, false), Some(1), "朝右站立应画原图脚（红）");
    assert_eq!(setup(-1.0, false), Some(2), "朝左站立应画镜像脚（蓝）——走路脚尖跟着朝向");
    assert_eq!(setup(1.0, true), Some(1), "朝右坐姿仍应画原图脚（红）");
    assert_eq!(setup(-1.0, true), Some(2), "朝左坐姿画镜像脚（蓝）");
}

/// 官方第六把 ninja：挥击 500 ms / hadoken 起手即出、quad 按精灵自身尺寸算。
#[test]
fn ninja_swing_and_hadoken_follow_official() {
    assert_eq!(props::NINJA_SWING_MS, 500.0);
    assert_eq!(props::ANIM_NINJA_SWING.frames[0].3, -0.25);
    assert_eq!(props::Weapon::Ninja.fire_at(), 0.0);
    let (mw, mh) = props::ninja_muzzle_quad_size();
    assert!((mw - 138.94).abs() < 0.1 && (mh - 79.39).abs() < 0.1);
    // 链节绘制宽在官方 24 上加 CHAIN_OVERLAP_U 盖住接缝（常量见 props.rs）。

    let cfg = enabled_config();
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/Keyboard/weapons/default.png");
    let sheet = props::GameSheet::load(&path).expect("随包 game.png 应能加载");
    let mut m = KeyboardPetModule::new(&cfg);
    m.game_sheet = std::cell::RefCell::new(Some(Some(std::rc::Rc::new(sheet))));
    m.set_screen(ScreenRect::new(0, 0, 1000, 800));
    m.skin = Some(hand_skin());
    m.skin_id = "test-ninja".into();
    m.held_weapon.set(props::Weapon::Ninja);
    m.dir.set(1.0);
    // ★ 起手时刻取 0：端点判据要 `since == NINJA_HADOKEN_MS` 精确成立。毫秒量级
    // 的起手时刻（如 1000.0）下 `now - start` 落在 2^-42 网格上，端点 1000/6
    // 在 2^-45 网格上，相减必带 ~1e-13 噪声——端点帧永远踩不准。
    m.now_ms.set(0.0);
    m.start_attack(None);
    m.now_ms.set(10.0); // hadoken 窗口 0..1/6s（不是枪口的 100ms）

    let mut dl = DrawList::new();
    m.draw(&mut dl, &cfg);
    // 烘焙画布按 anim_scale 缩放，所以只锁纵横比（官方 ≈1.75:1）。
    let hadoken = dl
        .images()
        .iter()
        .position(|b| (b.w as f32 / b.h as f32 - 138.92 / 79.38).abs() < 0.02)
        .expect("ninja hadoken 应按 224×128 精灵的官方 quad 纵横比烘焙");
    assert!(dl.cmds().iter().any(|c| matches!(
        c,
        crate::core::draw::DrawCmd::Image { idx, .. } if *idx == hadoken
    )));

    // 官方 hadoken 的窗口是 AttackTime <= 1/6 s，且整段满 alpha（players.cpp:749），
    // 不是枪口 `muzzleduration` 的 100ms 淡出。
    assert!((props::NINJA_HADOKEN_MS - 1000.0 / 6.0).abs() < 1e-6);
    let hadoken_ratio = 138.92 / 79.38;
    // 窗口端点帧仍要画：官方 `AttackTime <= 1/6` 是**闭区间**（含等号，players.cpp:749）。
    m.now_ms.set(props::NINJA_HADOKEN_MS);
    let mut dl_late = DrawList::new();
    m.draw(&mut dl_late, &cfg);
    assert!(
        dl_late
            .images()
            .iter()
            .any(|b| (b.w as f32 / b.h as f32 - hadoken_ratio).abs() < 0.02),
        "hadoken 在 1/6s 窗口端点帧仍应显示（官方含等号）"
    );
    m.now_ms.set(props::NINJA_HADOKEN_MS + 10.0);
    let mut dl_gone = DrawList::new();
    m.draw(&mut dl_gone, &cfg);
    assert!(
        dl_gone
            .images()
            .iter()
            .all(|b| (b.w as f32 / b.h as f32 - hadoken_ratio).abs() >= 0.02),
        "hadoken 超过 1/6s 必须消失"
    );
}

/// 官方 `ANIM_INAIR` 只有双脚关键帧（content.py:491-494），body 仍只有
/// `ANIM_BASE` 的 -4。Jump 分支曾把 ANIM_BASE 当成动作再叠一次 → body -8，
/// 跳起时整个人比游戏高 4 单位。
#[test]
fn jump_body_keeps_official_base_offset() {
    let pose = super::super::tee::tee_pose(KeyboardPetAction::Jump, 0.0, 1.0);
    assert!(
        (pose.body.1 - (-4.0)).abs() < 1e-6,
        "跳跃 body 应是 ANIM_BASE 的 -4，不是叠加两次的 -8：{}",
        pose.body.1
    );
    assert!((pose.foot_b.0 - (-3.0)).abs() < 1e-6, "后脚官方 x=-3");
    assert!((pose.foot_f.0 - 3.0).abs() < 1e-6, "前脚官方 x=+3");
    assert!(
        (pose.foot_b.2 - (-0.1)).abs() < 1e-6,
        "后脚官方角度 -0.1 转"
    );
}

/// 睡眠靠背武器位图烘自武器图集、缓存 key 又不含图集 id：资产热更新必须清缓存，
/// 否则同样的 (方案,武器,朝向) 命中旧图，睡着靠的还是旧武器（2.4.1 修复）。
#[test]
fn reload_assets_invalidates_sleep_weapon_bake() {
    let cfg = enabled_config();
    let mut m = KeyboardPetModule::new(&cfg);
    let dummy = Rc::new(RgbaBitmap::new(1, 1, vec![255, 0, 0, 255]).unwrap());
    *m.sleep_weapon_bake.borrow_mut() = Some((
        (tee::SleepWeapon::Back, props::Weapon::Gun, false),
        dummy,
        1.0,
    ));
    assert!(m.sleep_weapon_bake.borrow().is_some(), "缓存应已注入");
    m.reload_assets();
    assert!(
        m.sleep_weapon_bake.borrow().is_none(),
        "资产热更新必须作废睡眠武器烘焙位图"
    );
}

/// 只换武器图集 id（皮肤/布局/行为/色相都不变）也应让靠背睡的旧烘焙图失效。
#[test]
fn changing_weapon_sheet_invalidates_sleep_weapon_bake() {
    let mut cfg = enabled_config();
    let mut m = KeyboardPetModule::new(&cfg);
    assert!(m.ensure_skin(&cfg), "首次加载应成功");
    let dummy = Rc::new(RgbaBitmap::new(1, 1, vec![255, 0, 0, 255]).unwrap());
    *m.sleep_weapon_bake.borrow_mut() = Some((
        (tee::SleepWeapon::Back, props::Weapon::Gun, false),
        dummy,
        0.5,
    ));
    assert!(m.sleep_weapon_bake.borrow().is_some(), "缓存应已注入");
    cfg.keyboard_pet.weapon_sheet = "alt-sheet".into();
    assert!(m.ensure_skin(&cfg), "换图集后重载应成功");
    assert!(
        m.sleep_weapon_bake.borrow().is_none(),
        "换武器图集必须作废睡眠武器烘焙位图，否则靠背睡仍是旧武器"
    );
}

/// 挥击轨道是一次性的：官方 `clamp(LastAttackTime*scale, 0, 1)`（players.cpp:677-681）
/// 到 1 停在末帧；`AnimTrack::eval` 的回绕只服务步态。攻击 620ms 里 200ms
/// 之后的锤子不能再挥一遍。
#[test]
fn hammer_swing_does_not_loop_during_attack_tail() {
    let cfg = enabled_config();
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/Keyboard/weapons/default.png");
    let sheet = std::rc::Rc::new(props::GameSheet::load(&path).expect("随包 game.png 应能加载"));
    let hammer_body = std::rc::Rc::clone(sheet.body(props::Weapon::Hammer));
    let mut m = KeyboardPetModule::new(&cfg);
    m.game_sheet = std::cell::RefCell::new(Some(Some(sheet)));
    m.set_screen(ScreenRect::new(0, 0, 1000, 800));
    m.skin = Some(hand_skin());
    m.skin_id = "test-swing-tail".into();
    m.dir.set(1.0);
    m.held_weapon.set(props::Weapon::Hammer);
    m.now_ms.set(1000.0);

    let weapon_angle = |m: &KeyboardPetModule| -> Option<f32> {
        let mut dl = DrawList::new();
        m.draw(&mut dl, &cfg);
        use crate::core::draw::DrawCmd;
        dl.cmds().iter().find_map(|c| match c {
            DrawCmd::Image { idx, angle, .. }
                if Rc::ptr_eq(&dl.images()[*idx], &hammer_body) =>
            {
                Some(*angle)
            }
            _ => None,
        })
    };
    let idle = weapon_angle(&m).expect("常驻锤子应画出");
    m.start_attack(None);
    m.now_ms.set(1250.0); // 挥击 200ms 已结束，但攻击 620ms 还没结束
    let tail = weapon_angle(&m).expect("攻击尾段锤子仍应画出");
    assert!(
        (tail - idle).abs() < 0.001,
        "挥击末帧后必须停在静止角，不能按 200ms 周期回绕重挥：{idle} vs {tail}"
    );
}

/// 闭眼（EMOTE_BLINK）压扁的是**当前表情**的贴图，不是强制换 normal。
/// 睡眠/旁观坐姿的闭眼由 `eyes_closed()` 统一负责，表情图仍走配置值。
#[test]
fn sleeping_keeps_configured_eye_sprite_and_only_squashes() {
    use crate::core::image::RgbaBitmap;
    let mut cfg = enabled_config();
    cfg.keyboard_pet.expression = "happy".into();
    let mut skin = hand_skin();
    let happy = Rc::new(RgbaBitmap::new(64, 64, vec![255u8; 64 * 64 * 4]).unwrap());
    skin.eyes.insert(
        "happy".into(),
        PartImage {
            bmp: Rc::clone(&happy),
            x: 0.0,
            y: 0.0,
            s: 1.0,
        },
    );
    skin.eyes.insert(
        "happy_m".into(),
        PartImage {
            bmp: Rc::clone(&happy),
            x: 0.0,
            y: 0.0,
            s: 1.0,
        },
    );

    let mut m = KeyboardPetModule::new(&cfg);
    m.set_screen(ScreenRect::new(0, 0, 1000, 800));
    m.skin = Some(skin);
    m.skin_id = "test-sleep-eye".into();
    m.now_ms.set(3000.0);
    m.sleeping.set(true);

    let mut dl = DrawList::new();
    m.draw(&mut dl, &cfg);
    let r = drawn_rect(&dl, &happy).expect("睡眠仍应画配置表情的眼睛图");
    // 眼睛的基座是 **tee rect 的高**（200 场景单位），不是整个窗口——窗口高度还
    // 含键盘板（scene.1 随布局长高）。场景→屏幕只按宽度缩放。
    let dest = m.dest_rect(&cfg);
    let base = 200.0 * dest.w / 612.0;
    assert!(
        (r.h - base * 0.15).abs() < 1.5,
        "闭眼应压扁到 15% 而不是换图：{r:?}（base={base}）"
    );
}

/// JSON 动作表是数据驱动的：`body` 轨道的位移必须真的改变身体绘制矩形；
/// 没注入动作时（随包 calm 方案）身体位置逐像素不变。
#[test]
fn json_action_offsets_move_the_drawn_body() {
    let cfg = enabled_config();
    let skin = load_default_parts().expect("随包皮肤应存在");
    let body = Rc::clone(&skin.body.bmp);
    let mut m = KeyboardPetModule::new(&cfg);
    m.set_screen(ScreenRect::new(0, 0, 1000, 800));
    m.skin = Some(skin);
    m.skin_id = "test-json-action".into();
    m.now_ms.set(1000.0);

    let find_body = |m: &KeyboardPetModule, cfg: &crate::core::config::Config| -> Rect {
        let mut dl = DrawList::new();
        m.draw(&mut dl, cfg);
        dl.cmds()
            .iter()
            .find_map(|c| match c {
                crate::core::draw::DrawCmd::Image { idx, dest, .. } => {
                    if Rc::ptr_eq(&dl.images()[*idx], &body) {
                        Some(*dest)
                    } else {
                        None
                    }
                }
                _ => None,
            })
            .expect("身体应被绘制")
    };
    let base = find_body(&m, &cfg);

    let key = |t: f32, y: f32| actions::Key {
        t,
        x: 0.0,
        y,
        rot: 0.0,
        scale: 1.0,
        alpha: 1.0,
    };
    let clip = actions::Clip {
        id: "drop".into(),
        trigger: actions::Trigger {
            kind: actions::TriggerKind::Idle,
            after_ms: 0.0,
            every_ms: 1.0,
            weight: 100,
            cooldown_ms: 0.0,
        },
        duration_ms: 1000.0,
        emote: None,
        op: None,
        tracks: actions::Tracks {
            body: vec![key(0.0, 0.0), key(1.0, 20.0)],
            ..Default::default()
        },
    };
    m.actions.replace(vec![clip]);
    let ctx = actions::Ctx {
        idle_ms: 10_000.0,
        idle_pose: true,
        standing: true,
        front_sit: false,
        can_play: true,
    };
    assert!(
        m.actions.tick(1000.0, &ctx).fired.is_some(),
        "满足条件应起播"
    );
    // 采样点 p=1：画布位移 20px → 屏幕位移按场景宽等比缩放。
    m.now_ms.set(2000.0);
    let moved = find_body(&m, &cfg);
    let dest = m.dest_rect(&cfg);
    let scene_w = m.skin.as_ref().expect("皮肤").scene.0 as f32;
    let expect = 20.0 * dest.w / scene_w;
     assert!(
         (moved.y - base.y - expect).abs() <= 1.5,
         "身体应下移 {expect:.1}px：{} → {}",
         base.y,
         moved.y
     );
}

/// QQ 弹：合并双眼图路径画**一个** quad（不是两只独立眼），且该 quad 与身体
/// 共用同一次 body_scale/body_angle——形变时两眼不会裂开。
#[test]
fn joined_eyes_draw_as_one_quad_and_share_body_deform() {
    let cfg = enabled_config();
    let mut skin = parts_skin_with_eyes(&["normal"]);
    // 造一张合并图（22×16），放进 skin.eyes_pair；字符像素随便，靠位图指针找它。
    let pair = Rc::new(RgbaBitmap::new(22, 16, vec![200; 22 * 16 * 4]).unwrap());
    skin.eyes_pair.insert(
        "normal".to_string(),
        PartImage { bmp: Rc::clone(&pair), x: 0.0, y: 0.0, s: 1.0 },
    );
    let mut m = KeyboardPetModule::new(&cfg);
    m.set_screen(ScreenRect::new(0, 0, 1000, 800));
    m.skin = Some(skin);
    m.skin_id = "jelly-pair".into();
    m.now_ms.set(1000.0);
    m.blink_until.set(0.0);
    m.action.set(KeyboardPetAction::Idle);

    // 中性形变：合并图恰好被画一次。
    let mut dl = DrawList::new();
    m.draw(&mut dl, &cfg);
    let pair_quads = dl.cmds().iter().filter(|c| matches!(
        c, crate::core::draw::DrawCmd::Image { idx, .. } if Rc::ptr_eq(&dl.images()[*idx], &pair)
    )).count();
    assert_eq!(pair_quads, 1, "合并双眼应只画一个 quad，实际 {pair_quads}");

    // 注入横向拉伸形变（模拟跑步中段），合并 quad 的宽应随之变大，且与身体同向。
    let stretched = jelly::JellyDeform {
        body_scale: (1.20, 0.90),
        feet_scale: (1.0, 1.0),
        body_angle: 0.0,
        feet_angle: 0.0,
    };
    m.jelly_deform.set(stretched);
    let mut dl2 = DrawList::new();
    m.draw(&mut dl2, &cfg);
    let pair_rect = drawn_rect(&dl2, &pair).expect("合并图 quad 应仍在");
    // 合并 quad 基准宽 = 0.55*base（base = dest.h）；拉伸后宽应 = 基准*1.20。
    let base = m.dest_rect(&cfg).h;
    let expect_w = (base * 0.55 * 1.20).round();
    assert!(
        (pair_rect.w - expect_w).abs() <= 2.0,
        "合并双眼 quad 应随 body_scale.x 拉伸到 {expect_w:.0}，实际 {:.0}",
        pair_rect.w
    );
    // 高度按 body_scale.y 压缩：0.40*base*0.90。
    let expect_h = (base * 0.40 * 0.90).round();
    assert!(
        (pair_rect.h - expect_h).abs() <= 2.0,
        "合并双眼 quad 应随 body_scale.y 压到 {expect_h:.0}，实际 {:.0}",
        pair_rect.h
    );
}

/// QQ 弹：换向/急停驱动的形变必须作用在身体 quad 上（非等比缩放可见）。
#[test]
fn jelly_deform_scales_body_quad_non_uniformly() {
    let cfg = enabled_config();
    let mut m = KeyboardPetModule::new(&cfg);
    m.set_screen(ScreenRect::new(0, 0, 1000, 800));
    m.skin = Some(hand_skin());
    m.skin_id = "jelly-body".into();
    m.now_ms.set(1000.0);
    m.action.set(KeyboardPetAction::Idle);
    let body_bmp = m.skin.as_ref().unwrap().body.bmp.clone();

    let neutral = drawn_rect(&{
        let mut dl = DrawList::new();
        m.draw(&mut dl, &cfg);
        dl
    }, &body_bmp).expect("身体");

    m.jelly_deform.set(jelly::JellyDeform {
        body_scale: (1.20, 0.90),
        feet_scale: (1.0, 1.0),
        body_angle: 0.0,
        feet_angle: 0.0,
    });
    let squeezed = drawn_rect(&{
        let mut dl = DrawList::new();
        m.draw(&mut dl, &cfg);
        dl
    }, &body_bmp).expect("身体");
    assert!(
        squeezed.w > neutral.w + 2.0 && squeezed.h < neutral.h - 2.0,
        "身体应横向拉伸、纵向压扁：{neutral:?} → {squeezed:?}"
    );
}

/// ★ 钩锁悬挂段必须**看得见荡**：程序化钟摆从原地出发、朝钩点摆出去、再回到原地，
/// 左右两侧对称；发射段与收回段不位移（避免链条交界处跳位）。
#[test]
fn hook_pendulum_swings_from_rest_and_back() {
    use super::super::props;
    let base = 300.0f32;
    let hook = 430.0f32; // 钩在右边
    let fly = props::HOOK_FLY_MS;
    let hang = props::HOOK_HANG_MS;
    assert_eq!(
        super::tee::hook_pendulum_offset(base, hook, fly - 1.0),
        (0.0, 0.0),
        "发射段不摆"
    );
    // 悬挂段是**单向**的：从原地荡向另一侧，中途不回头。
    let a = super::tee::hook_pendulum_offset(base, hook, fly + hang * 0.3).0;
    let b = super::tee::hook_pendulum_offset(base, hook, fly + hang * 0.7).0;
    let c = super::tee::hook_pendulum_offset(base, hook, fly + hang - 1.0).0;
    assert!(a < b && b < c, "悬挂段必须单向递增：{a:.1} < {b:.1} < {c:.1}");
    assert!(
        c > hook - base,
        "悬挂结束必须越过钩点落到另一侧：{c:.1} 应大于起始距离 {}",
        hook - base
    );
    let (_, y_mid) = super::tee::hook_pendulum_offset(base, hook, fly + hang * 0.5);
    assert!(y_mid < -5.0, "摆到中途应略抬高：y={y_mid}");
    // 收回段保持落点不动（钩子离手后由落地位移收回），不是回摆。
    let (x_ret, _) = super::tee::hook_pendulum_offset(base, hook, fly + hang + 100.0);
    assert!((x_ret - c).abs() < 0.01, "收回段应保持落点：{x_ret} vs {c}");
    assert_eq!(
        super::tee::hook_pendulum_offset(base, hook, props::HOOK_TOTAL_MS + 1.0),
        (0.0, 0.0),
        "动作结束后不再偏移"
    );
    let (x_left, _) = super::tee::hook_pendulum_offset(base, 170.0, fly + hang - 1.0);
    assert!((x_left + c).abs() < 0.01, "左右钩点应镜像：{x_left} vs {c}");
}

/// ★ 钩锁离地时用官方 `ANIM_INAIR` 脚姿（双脚伸起），不能还是站立/打字脚；
/// 并且整条链路真的把人从一侧荡到另一侧，钩子离手后平滑落地、不瞬移。
#[test]
fn hook_uses_in_air_feet_and_lands_on_the_other_side() {
    use super::super::props;
    // 空中脚姿 ≠ 站立脚姿。
    let air = super::tee::tee_pose_in_air();
    let idle = super::tee::tee_pose(KeyboardPetAction::Idle, 0.0, 1.0);
    assert_ne!(air.foot_b, idle.foot_b, "钩锁离地应换成 ANIM_INAIR 脚姿");

    let cfg = enabled_config();
    let mut m = KeyboardPetModule::new(&cfg);
    m.set_screen(ScreenRect::new(0, 0, 1000, 800));
    m.now_ms.set(1000.0);
    m.dir.set(1.0);
    m.start_hook();
    let rect = crate::core::geometry::Rect::new(0.0, 0.0, m.scene_w() as f32, m.scene_h() as f32);
    let start_x = m.tee_pos(rect).0;
    // 悬挂结束：已荡到钩点另一侧。
    m.now_ms.set(1000.0 + props::HOOK_FLY_MS + props::HOOK_HANG_MS - 1.0);
    let swung_x = m.tee_pos(rect).0;
    assert!(
        swung_x > start_x + 130.0,
        "应越过钩点荡到另一侧：{start_x:.1} -> {swung_x:.1}"
    );
    // 钩子离手后的第一帧：仍停在落点（不瞬移回中位）。
    m.now_ms.set(1000.0 + props::HOOK_TOTAL_MS + 1.0);
    let landed_x = m.tee_pos(rect).0;
    assert!(
        (landed_x - swung_x).abs() < 30.0,
        "离手瞬间不该瞬移：{swung_x:.1} -> {landed_x:.1}"
    );
    // 不再复位：站在那里继续做动作（用户口径 2026-12-09）。
    m.now_ms.set(1000.0 + props::HOOK_TOTAL_MS + 5_000.0);
    let stay_x = m.tee_pos(rect).0;
    assert!(
        (stay_x - swung_x).abs() < 5.0,
        "钩锁结束后应留在荡到的位置：{swung_x:.1} -> {stay_x:.1}"
    );
}

/// ★ 忍者攻击要**真位移**（官方 `HandleNinja` 200ms 按方向给速度），不是只挥手。
/// 突进落点写进 `wander_x`，并且不能超出活动范围。
#[test]
fn ninja_attack_dashes_forward_and_stays_in_range() {
    use super::super::props;
    let cfg = enabled_config();
    let mut m = KeyboardPetModule::new(&cfg);
    m.set_screen(ScreenRect::new(0, 0, 1000, 800));
    m.skin = Some(hand_skin());
    m.skin_id = "test-ninja-dash".into();
    m.now_ms.set(1000.0);
    m.dir.set(1.0);
    m.activity_range.set(200.0);
    m.decide_ms.set(1e9); // 别让抽签插进来换动作
    let x0 = m.wander_x.get();
    m.start_attack(Some(props::Weapon::Ninja));
    assert!(m.dash_start.get() > 0.0, "忍者起手应登记突进");
    for i in 1..=14 {
        let t = Tick {
            raw_ms: 16.0,
            smooth_ms: 16.0,
            dt_ms: 16.0,
            elapsed_ms: 1000.0 + i as f64 * 16.0,
        };
        m.now_ms.set(t.elapsed_ms);
        m.tick_tee(&t);
    }
    let x1 = m.wander_x.get();
    assert!(x1 > x0 + 80.0, "忍者应真的向前位移：{x0:.1} -> {x1:.1}");
    assert!(x1 <= 200.0 + 0.01, "突进不能越过活动范围：{x1:.1}");
}

/// ★ 走动/跑动时收起键盘（用户口径：走动时不按键，键盘挡在人脚下）。
#[test]
fn keyboard_is_hidden_while_walking() {
    use crate::core::draw::DrawList;
    let cfg = enabled_config();
    let mut m = KeyboardPetModule::new(&cfg);
    m.set_screen(ScreenRect::new(0, 0, 1000, 800));
    m.skin = Some(hand_skin());
    m.skin_id = "test-hide-kb".into();
    m.now_ms.set(4000.0);
    let count = |m: &KeyboardPetModule, action| {
        m.action.set(action);
        let mut dl = DrawList::new();
        m.draw(&mut dl, &cfg);
        dl.cmds().len()
    };
    // 新口径（2026-12-12）：键盘只在打字态出现，非按键状态一律收起。
    // 基准改成打字态画键盘；走动不画，故 cmd 数更少。
    let typing = count(&m, KeyboardPetAction::Type);
    let walk = count(&m, KeyboardPetAction::Wander);
    assert!(
        walk < typing,
        "走动不该画键盘、打字态才画：walk {walk} vs typing {typing}"
    );
    // 旁观待机（Idle）同样不画键盘。
    let idle = count(&m, KeyboardPetAction::Idle);
    assert!(idle < typing, "非按键的待机态不该画键盘：idle {idle} vs typing {typing}");
}

/// ★ 自由活动期间键盘必须一直收着：走动 → 钩锁/攻击 → 跳起来 → 落地坐下，
/// 直到**真实键鼠输入**才让键盘回到画面上。
///
/// 用户实测的 bug：跳起来、坐下的那几帧键盘会反复冒出来。根因是旧判据只看
/// `action == Wander|Run`——`Jump` 与坐姿的 `Idle` 都被当成"在键盘前"。
#[test]
fn keyboard_stays_hidden_through_jump_and_sit_until_input() {
    use crate::core::draw::DrawList;
    let cfg = enabled_config();
    let mut m = KeyboardPetModule::new(&cfg);
    m.set_screen(ScreenRect::new(0, 0, 1000, 800));
    m.skin = Some(hand_skin());
    m.skin_id = "test-free-roam-kb".into();
    m.now_ms.set(9_000.0);
    let count = |m: &KeyboardPetModule, action| {
        m.action.set(action);
        let mut dl = DrawList::new();
        m.draw(&mut dl, &cfg);
        dl.cmds().len()
    };
    // 基准：打字态（真正按键工作区）→ 画键盘。非按键状态一律不画（新口径 2026-12-12）。
    let at_keyboard = count(&m, KeyboardPetAction::Type);

    // 抽中钩锁 = 离开键盘开始活动，走的是 JSON 动作真正的那条路径。
    m.apply_fired(
        m.now_ms.get(),
        &actions::Fired {
            op: Some(actions::Op::Hook),
            emote: None,
            duration_ms: 0.0,
        },
    );
    // 钩链本身也会画东西，这里只验"键盘在不在"，清掉钩锁只看键盘。
    *m.hook.borrow_mut() = None;
    let after_roam = count(&m, KeyboardPetAction::Idle);
    assert!(
        after_roam < at_keyboard,
        "离开键盘后的站立不该再画键盘：{after_roam} vs {at_keyboard}"
    );

    // 跳起来 → 落地坐下：都不许把键盘带回来。
    m.jump_start.set(m.now_ms.get());
    let jumping = count(&m, KeyboardPetAction::Jump);
    m.jump_start.set(0.0);
    m.sit_allowed.set(true);
    let sitting = count(&m, KeyboardPetAction::Idle);
    assert!(
        jumping < at_keyboard && sitting < at_keyboard,
        "跳跃/坐姿都不该画键盘：jump {jumping} / sit {sitting} vs {at_keyboard}"
    );

    // 真实键鼠输入：人已在中位 → 直接回打字态，键盘重新画出来。
    // 动作表清空、决策推远，避免这一帧被别的动作插进来。
    m.actions.replace(Vec::new());
    m.decide_ms.set(1e9);
    m.wander_x.set(0.0);
    let now = m.now_ms.get() + 16.0;
    m.now_ms.set(now);
    m.mouse_move_ms.set(now);
    m.last_activity.set(now);
    let t = Tick {
        raw_ms: 16.0,
        smooth_ms: 16.0,
        dt_ms: 16.0,
        elapsed_ms: now,
    };
    m.tick_tee(&t);
    assert_eq!(
        m.action.get(),
        KeyboardPetAction::Type,
        "有输入应回到打字态"
    );
    let back = count(&m, KeyboardPetAction::Type);
    assert!(
        back > sitting,
        "回到键盘后键盘应重新出现：{back} vs {sitting}"
    );
}

#[path = "tests_tee_rotation.rs"]
mod rotation;
