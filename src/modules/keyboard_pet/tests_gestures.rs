//! 待机手势（挥挥手 / 伸伸懒腰）真实生效链路回归。
//!
//! 2026-12-21 用户实测"在 CurSeen 里根本没起作用"：调度其实抽中了，但 hand_left/hand_right
//! 轨道以前只在打字姿态的 `draw_tee_hands` 里消费——待机时手根本不画，于是挥挥手只剩爱心
//! 气泡、伸伸懒腰只有轻微鼓起。这里锁住：动作有多只手轨道、待机时确实画出手、爪子有位移、
//! 淡入淡出包络生效，避免再退化成"只有表情在动"。

use std::rc::Rc;

use super::*;
use crate::core::draw::DrawCmd;

fn real_actions(ids: &[&str]) -> Vec<actions::Clip> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/Keyboard");
    actions::load(&root, "default")
        .into_iter()
        .filter(|c| ids.contains(&c.id.as_str()))
        .collect()
}

fn idle_module_with(ids: &[&str], sitting: bool) -> (Config, KeyboardPetModule, usize) {
    let mut cfg = Config::default();
    cfg.virtual_keyboard.enabled = true;
    cfg.keyboard_pet.enabled = true;
    cfg.keyboard_pet.behavior = "typing_only".into();
    let mut m = KeyboardPetModule::new(&cfg);
    m.set_screen(ScreenRect::new(0, 0, 1400, 1000));
    let mk = |ms: f64| Tick {
        raw_ms: ms as f32,
        smooth_ms: ms as f32,
        dt_ms: 16.0,
        elapsed_ms: ms,
    };
    m.tick(&mk(0.0), &cfg, &None); // 载入真实皮肤/行为表（仅打字：actions 为空）
    m.action.set(KeyboardPetAction::Idle);
    m.sleeping.set(false);
    m.recover_until.set(0.0);
    *m.attack.borrow_mut() = None;
    *m.hook.borrow_mut() = None;
    if sitting {
        m.debug_backdate_activity(20_000.0);
    }
    // 待机基线：没有手势时不该出现自定义手爪。
    let mut base = DrawList::new();
    m.draw(&mut base, &cfg);
    let baseline_images = image_cmd_count(&base);
    {
        let skin = m.skin.as_ref().expect("真实皮肤已加载");
        let cache = m.hand_cache(skin).expect("真实皮肤应有双手缓存");
        assert!(
            !base.images().iter().any(|b| Rc::ptr_eq(b, &cache.left_rest.baked) || Rc::ptr_eq(b, &cache.right_rest.baked)),
            "待机平时不应画自定义手势爪"
        );
    }
    let clips = real_actions(ids);
    assert_eq!(clips.len(), ids.len(), "随包日常应含 {ids:?}");
    // 前置活动：真正走 Op::SitFront 进入「正面坐着」状态（不是测试里直接塞渲染开关）。
    m.apply_fired(
        0.0,
        &actions::Fired { op: Some(actions::Op::SitFront), emote: None, duration_ms: 12_000.0 },
    );
    assert!(m.front_sitting(), "前置活动应已把 Tee 切到正面坐着");
    assert!(!m.resting_sit(), "正面坐着时不再算官方侧向打盹坐姿");
    m.actions.replace(clips);
    m.tick(&mk(16.0), &cfg, &None); // 正面坐着之后，sit_front 触发器才让手势进池子并起播
    (cfg, m, baseline_images)
}

fn image_cmd_count(dl: &DrawList) -> usize {
    dl.cmds()
        .iter()
        .filter(|c| matches!(c, DrawCmd::Image { .. }))
        .count()
}

fn image_alpha_of(dl: &DrawList, idx: usize) -> Option<f32> {
    dl.cmds().iter().find_map(|c| match c {
        DrawCmd::Image { idx: i, alpha, .. } if *i == idx => Some(*alpha),
        _ => None,
    })
}

/// 调度层：两条动作都带手轨道；wave 只带右手、stretch 双手+身体；待机手势双手有淡入淡出。
#[test]
fn idle_gesture_tracks_are_registered_and_fade_in_out() {
    use super::actions::{Actions, Ctx};
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/Keyboard");
    let all = actions::load(&root, "default");
    // 正面坐着状态：idle_pose/standing=false，只有 front_sit=true；sit_front 触发器的唯一门槛。
    let ctx = Ctx {
        idle_ms: 10_000.0,
        idle_pose: false,
        standing: false,
        front_sit: true,
        can_play: true,
    };

    let wave = all.iter().find(|c| c.id == "wave").expect("wave").clone();
    // 前置门槛：同样是空闲待机，但只要没有正面坐着（front_sit=false），挥手就不进池子。
    let standing = Ctx { idle_ms: 10_000.0, idle_pose: true, standing: true, front_sit: false, can_play: true };
    let blocked = Actions::empty();
    blocked.replace(vec![wave.clone()]);
    assert!(blocked.tick(16.0, &standing).fired.is_none(), "没正面坐着时不得触发挥手");
    assert_eq!(blocked.active_hand_tracks(), [false, false]);
    let acts = Actions::empty();
    acts.replace(vec![wave]);
    let fired = acts.tick(16.0, &ctx).fired.expect("正面坐着后 wave 才起播");
    assert_eq!(fired.emote, Some(super::emote::Emote::Hearts));
    assert_eq!(acts.active_hand_tracks(), [false, true], "挥手只驱动右手");
    // 三周期圆弧挥手：起点右端、1/12 周期到弧顶、1/6 周期到左端、1/3 周期回右端……全程 rot=0。
    let start = 16.0;
    let r_pt = (start + 1500.0 / 3.0, 26.0, -28.0);
    let l_pt = (start + 1500.0 / 6.0, -42.0, -28.0);
    // 相邻两帧在弧顶两侧对称，经过线性插值后最高点约 (-8,-49.26)（理论圆弧顶点约 -50.02，误差<1px）。
    let apex = (start + 1500.0 / 12.0, -8.0, -49.26);
    assert_eq!(acts.gesture_hand_alpha(start), 0.0, "起播帧爪子透明（淡入起点）");
    let mid = r_pt.0;
    assert_eq!(acts.gesture_hand_alpha(mid), 1.0, "动作中段爪子完全可见");
    for (t, x, y) in [r_pt, apex, l_pt, (start + 500.0, 26.0, -28.0), (start + 750.0, -42.0, -28.0)] {
        let pose = acts.pose(t);
        assert!((pose.hand_right.x - x).abs() < 0.15 && (pose.hand_right.y - y).abs() < 0.15, "t={t}: 应在圆弧 ({x},{y})，实得 {:?}", pose.hand_right);
        assert_eq!(pose.hand_right.rot, 0.0, "挥手全程保持作者手型朝向不变（rot=0）");
        assert_eq!(pose.hand_right.scale, 1.0, "挥手不缩放");
        assert!(pose.hand_left.y.abs() < 0.01 && pose.body.y.abs() < 0.01, "左手/身体不参与挥手");
    }
    assert!(apex.2 < r_pt.2 - 20.0, "弧顶明显高于两端点");
    let pose_mid = acts.pose(start + 250.0);
    assert!(pose_mid.hand_right.y < -15.0, "右手中段应抬起：{:?}", pose_mid.hand_right);
    let tail = start + 1500.0 * 0.95;
    assert!(acts.gesture_hand_alpha(tail) < 0.5, "收尾淡出：{}", acts.gesture_hand_alpha(tail));
    let end = acts.tick(start + 1500.0, &ctx);
    assert!(end.ended);
    assert_eq!(acts.active_hand_tracks(), [false, false], "动作结束不再画手势手");
    assert_eq!(acts.gesture_hand_alpha(mid), 0.0);

    let stretch = all.iter().find(|c| c.id == "stretch").expect("stretch").clone();
    let acts = Actions::empty();
    acts.replace(vec![stretch]);
    let fired = acts.tick(16.0, &ctx).fired.expect("stretch 应在空闲首帧起播");
    assert_eq!(fired.emote, Some(super::emote::Emote::Exclamation));
    assert_eq!(acts.active_hand_tracks(), [true, true], "伸懒腰双手都要抬起来");
    let mid = 16.0 + 1600.0 * 0.42;
    let pose = acts.pose(mid);
    assert!(pose.body.scale > 1.08, "身体应拉长鼓起：{:?}", pose.body);
    assert!(pose.body.y < -3.0, "身体应向上伸展：{:?}", pose.body);
    assert!(pose.hand_left.y < -12.0 && pose.hand_right.y < -12.0, "双手都应上举：{:?} / {:?}", pose.hand_left, pose.hand_right);
    assert!(pose.hand_left.rot > 10.0 && pose.hand_right.rot < -10.0, "双手应向外张开旋转");
    assert_eq!(acts.gesture_hand_alpha(mid), 1.0);
    let small = all.iter().find(|c| c.id == "mood-hearts").expect("mood-hearts");
    let acts = Actions::empty();
    acts.replace(vec![small.clone()]);
    // 纯表情动作没有手轨道：即使有 active 也只是语义符号，不应凭空画待机爪。
    assert_eq!(acts.active_hand_tracks(), [false, false]);
    assert_eq!(acts.gesture_hand_alpha(mid), 0.0);
}

/// 渲染层（真实皮肤/真实 draw）：空闲平时不画自定义爪；挥手/伸懒腰起播后，即使不是 Type
/// 也会画出两只待机手势爪，并有明显的透明淡入与右手位移。站姿和旁观坐姿都成立。
#[test]
fn idle_gestures_draw_animated_paws_in_standing_and_sitting() {
    for (id, sitting, mid_ms) in [
        // 挥手取第一个左端点时刻（起播后 250ms，淡入已完成、完全可见）。
        ("wave", false, 266.0),
        ("wave", true, 266.0),
        ("stretch", false, 704.0),
        ("stretch", true, 704.0),
    ] {
        let (cfg, mut m, baseline_images) = idle_module_with(&[id], sitting);
        let skin = m.skin.as_ref().expect("真实皮肤已加载");
        let cache = m.hand_cache(skin).expect("真实皮肤应有双手缓存");
        let left_rest = Rc::clone(&cache.left_rest.baked);
        let right_rest = Rc::clone(&cache.right_rest.baked);
        // 前置活动已把状态置为正面坐着；原先无论站姿还是官方旁观坐姿，手势期间渲染都是同一专用坐姿。
        assert!(!m.resting_sit(), "测试前提 {id}: 正面坐姿生效期间不再是官方侧坐");

        // 中段：手应真实可见（alpha 高）。至少静止的左爪仍用原图；右手/双手的旋转图会另生成位图。
        m.tick(
            &Tick { raw_ms: mid_ms as f32, smooth_ms: mid_ms as f32, dt_ms: 16.0, elapsed_ms: mid_ms },
            &cfg,
            &None,
        );
        let mut dl = DrawList::new();
        m.draw(&mut dl, &cfg);
        let pose = m.actions.pose(mid_ms);
        if id == "wave" {
            // 弧线左端点：右手已从右端沿上弧摆到 (-42,-28)，全程只平移、不旋转（朝向保持作者手型）。
            assert!((pose.hand_right.x + 42.0).abs() < 0.2 && (pose.hand_right.y + 28.0).abs() < 0.2, "右手应到圆弧左端 (-42,-28)：{:?}", pose.hand_right);
            assert_eq!(pose.hand_right.rot, 0.0, "挥手手型朝向必须保持不变");
            assert_eq!(pose.hand_right.scale, 1.0, "挥手不缩放");
            for (name, ptr) in [("左爪", &left_rest), ("右爪", &right_rest)] {
                let idx = dl.images().iter().position(|b| Rc::ptr_eq(b, ptr)).unwrap_or_else(|| panic!("挥手应画出{name}的原始手型位图（不旋转）"));
                let a = image_alpha_of(&dl, idx).expect("手势爪应有绘制命令");
                assert!(a > 0.95, "中段{name}应完全可见，alpha={a}");
            }
            assert!(
                image_cmd_count(&dl) >= baseline_images + 2,
                "挥手应比待机基线多出左手+右手两条手图命令：基线 {baseline_images}，现在 {}",
                image_cmd_count(&dl)
            );
        } else {
            assert!(pose.hand_left.y < -12.0 && pose.hand_right.y < -12.0, "双手应上举：{:?} / {:?}", pose.hand_left, pose.hand_right);
            assert!(pose.body.scale > 1.08, "身体应拉伸：{:?}", pose.body);
            // 双手都有旋转 → image_live 生成新位图；确认确实多了两条手图命令（不是只有原来的武器/身体）。
            assert!(
                image_cmd_count(&dl) >= baseline_images + 2,
                "伸懒腰应比待机基线多出两只抬起的手：基线 {baseline_images}，现在 {}",
                image_cmd_count(&dl)
            );
        }
        // 专用「正前方坐姿」：用轴对称 feet_rest，不是官方侧坐的脚；且手势期间绝不带武器。
        {
            let skin = m.skin.as_ref().expect("真实皮肤");
            for fr in skin.feet_rest.values() {
                assert!(
                    dl.images().iter().any(|b| Rc::ptr_eq(b, &fr.baked)),
                    "{id}: 待机手势应使用正前方坐姿的轴对称 feet_rest 脚图"
                );
            }
        }
        if let Some(sheet) = m.game_sheet() {
            let weapon_bmp = sheet.body(m.held_weapon.get());
            assert!(
                !dl.images().iter().any(|b| Rc::ptr_eq(b, weapon_bmp)),
                "{id}: 做待机手势时身上不能带武器"
            );
        }

        // 收尾：淡出接近 0；再走过时长后动作收场，不再画手势手。
        let end_ms = 16.0 + if id == "wave" { 1500.0 } else { 1600.0 };
        let mut dl2 = DrawList::new();
        m.now_ms.set(end_ms - 20.0);
        m.draw(&mut dl2, &cfg);
        assert!(m.actions.gesture_hand_alpha(end_ms - 20.0) < 0.2, "收尾应快淡出");
        m.tick(
            &Tick { raw_ms: end_ms as f32, smooth_ms: end_ms as f32, dt_ms: 16.0, elapsed_ms: end_ms },
            &cfg,
            &None,
        );
        let mut dl3 = DrawList::new();
        m.draw(&mut dl3, &cfg);
        assert_eq!(m.actions.active_hand_tracks(), [false, false]);
        assert!(m.front_sitting(), "动作播完仍在本次正面坐着活动内");
        // 正面坐着必须一直有双手：手势收势后回到身侧静止手，不再是“只有圆球没有手”。
        for (name, ptr) in [("左爪", &left_rest), ("右爪", &right_rest)] {
            let idx = dl3.images().iter().position(|b| Rc::ptr_eq(b, ptr)).unwrap_or_else(|| panic!("手势结束后正面坐着仍应显示静止的{name}"));
            let a = image_alpha_of(&dl3, idx).expect("静止手应有绘制命令");
            assert!(a > 0.95, "静坐静止的{name}应完全可见，alpha={a}");
        }
        m.front_sit_until.set(0.0); // 退出正面坐着后才收起这套坐姿手
        let mut dl4 = DrawList::new();
        m.draw(&mut dl4, &cfg);
        assert!(!dl4.images().iter().any(|b| Rc::ptr_eq(b, &left_rest) || Rc::ptr_eq(b, &right_rest)), "退出正面坐姿后不再挂坐姿手");
    }
}

/// 前置活动本身：`Op::SitFront` 真能进入持久正面坐姿（平时不靠手势也正坐、无武器、双手自然垂在身侧），
/// 键鼠输入立即打断，持续时间到点自动起身恢复。
#[test]
fn front_sitting_is_a_persistent_state_with_input_and_timeout_exit() {
    let mut cfg = Config::default();
    cfg.virtual_keyboard.enabled = true;
    cfg.keyboard_pet.enabled = true;
    cfg.keyboard_pet.behavior = "typing_only".into();
    let mut m = KeyboardPetModule::new(&cfg);
    m.set_screen(ScreenRect::new(0, 0, 1400, 1000));
    let mk = |ms: f64| Tick { raw_ms: ms as f32, smooth_ms: ms as f32, dt_ms: 16.0, elapsed_ms: ms };
    m.tick(&mk(0.0), &cfg, &None);
    m.action.set(KeyboardPetAction::Idle);
    m.apply_fired(0.0, &actions::Fired { op: Some(actions::Op::SitFront), emote: None, duration_ms: 1000.0 });
    assert!(m.front_sitting(), "Op::SitFront 应进入正面坐着状态");
    m.tick(&mk(100.0), &cfg, &None);
    assert!(m.front_sitting() && m.actions.active_hand_tracks() == [false, false], "静坐期间即使没有手势也保持正面坐姿");
    let mut dl = DrawList::new();
    m.draw(&mut dl, &cfg);
    let skin = m.skin.as_ref().expect("真实皮肤");
    for fr in skin.feet_rest.values() {
        assert!(dl.images().iter().any(|b| Rc::ptr_eq(b, &fr.baked)), "静坐时脚也是轴对称正面放前");
    }
    if let Some(sheet) = m.game_sheet() {
        let weapon = sheet.body(m.held_weapon.get());
        assert!(!dl.images().iter().any(|b| Rc::ptr_eq(b, weapon)), "静坐时身上不带武器");
    }
    let cache = m.hand_cache(skin).expect("双手缓存");
    for (name, ptr) in [("左爪", &cache.left_rest.baked), ("右爪", &cache.right_rest.baked)] {
        let idx = dl.images().iter().position(|b| Rc::ptr_eq(b, ptr)).unwrap_or_else(|| panic!("正面坐着静坐时也应画出自然垂在身侧的{name}"));
        assert!(image_alpha_of(&dl, idx).is_some_and(|a| a > 0.95), "静坐的{name}应完全可见");
    }
    // 键鼠输入立即结束静坐：正在播的坐姿手势也一起叫停，不继续压着前坐姿态。
    m.actions.replace(real_actions(&["wave"]));
    m.tick(&mk(116.0), &cfg, &None);
    assert_eq!(m.actions.active_hand_tracks(), [false, true], "静坐时挥手已起播（测试前提）");
    m.note_activity();
    assert!(!m.front_sitting(), "任何输入都应打断正面坐着");
    assert_eq!(m.actions.active_hand_tracks(), [false, false], "输入打断坐姿时正在播的手势也要停");
    // 再进入（清空动作表，单独验证坐姿自然到期）：到点自动起立恢复（begin_recover 300ms），不是永久卡住。
    m.actions.replace(Vec::new());
    m.apply_fired(100.0, &actions::Fired { op: Some(actions::Op::SitFront), emote: None, duration_ms: 500.0 });
    m.tick(&mk(300.0), &cfg, &None);
    assert!(m.front_sitting(), "持续时间内保持坐着");
    m.tick(&mk(601.0), &cfg, &None);
    assert!(!m.front_sitting(), "到点应退出正面坐着");
    assert!(m.recover_until.get() > 601.0, "到点后进入起身恢复期");
}

/// 真实「日常」活动链：从普通待机开始按 16ms 正常推进，必然先由活动抽中 sit-front 进入
/// 正面坐着，之后挥挥手/伸伸懒腰才会起播；手势只在正面坐着状态内出现（前置条件真实生效）。
#[test]
fn daily_activity_enters_front_sit_and_then_triggers_gestures() {
    let mut cfg = Config::default();
    cfg.virtual_keyboard.enabled = true;
    cfg.keyboard_pet.enabled = true;
    cfg.keyboard_pet.behavior = "default".into();
    // 多个固定种子依次尝试（活动抽签受真实游荡/停留时刻影响）：只要有一个正常运行轨迹
    // 在时限内先坐下再起手势即证明整条链；同时所有尝试中都不允许手势出现在非正面坐着时。
    let mut gesture_outside_front = 0;
    let mut found = None;
    for seed_offset in 0..64u64 {
        let mut m = KeyboardPetModule::new(&cfg);
        m.set_screen(ScreenRect::new(0, 0, 1400, 1000));
        m.boot_seed.set(0x5EED_2026 + seed_offset);
        let mut first_front = None;
        let mut first_gesture = None;
        for i in 0..=12_000 {
            let now = i as f64 * 16.0;
            m.tick(&Tick { raw_ms: now as f32, smooth_ms: now as f32, dt_ms: 16.0, elapsed_ms: now }, &cfg, &None);
            let _ = m.attack_now(); // 真实运行每帧 draw 会清掉过期攻击；纯 tick 回归手动对账同一边界
            let front = m.front_sitting();
            if front && first_front.is_none() {
                first_front = Some(now);
            }
            if m.actions.active_hand_tracks().iter().any(|&on| on) {
                if first_gesture.is_none() {
                    first_gesture = Some(now);
                }
                if !front {
                    gesture_outside_front += 1;
                }
            }
            if let (Some(_), Some(_)) = (first_front, first_gesture) {
                break;
            }
        }
        if let (Some(s), Some(g)) = (first_front, first_gesture) {
            found = Some((m, s, g, seed_offset));
            break;
        }
    }
    let (m, sit_at, gesture_at, seed_offset) = found.expect("随包日常在 64 个固定正常轨迹内应出现：先抽中正面坐着，再触发挥手/伸懒腰");
    assert!(gesture_at > sit_at, "必须先坐好（{sit_at}ms，seed+{seed_offset}）才有机会触发手势（{gesture_at}ms）");
    assert_eq!(gesture_outside_front, 0, "手势不得在非正面坐着状态起播");
    assert!(m.action.get() == KeyboardPetAction::Idle, "正面坐姿活动期间状态仍为空闲活动，不是打字 Type");
}
