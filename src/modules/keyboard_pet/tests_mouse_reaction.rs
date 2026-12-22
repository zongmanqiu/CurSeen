//! 「鼠标反应」三档（HandOnly 仅手部跟随 / GazeOnPress 按键时注视 / Full 完整反应）回归（2026-12-20 定稿）。
//!
//! 只删「关闭」档，三档都保留桌宠「要玩」的互动：纯移动三档都让手跟随；
//! 鼠标按键三档都是强互动——落手、刷新活动时钟/唤醒、把活动中的桌宠叫回键盘前并保持。
//! 差别只在鼠标是否驱动**眼神/倾身/叫回工作态（纯移动）/连点情绪表情**：
//! - HandOnly（最减频）：纯移动只跟手（不追眼、不倾、不叫回、不唤醒）；鼠标键只落手 + 强互动
//!   （不看鼠标、不倾身、不计频率表情）。
//! - GazeOnPress（中间档）：纯移动只跟手（同 HandOnly）；鼠标键走完整按键反应——落手、
//!   眼看鼠标、身体倾、计入频率表情。
//! - Full（出厂默认）：纯移动就手跟 + 眼追 + 叫回/保持工作态；鼠标键全反应。
//!
//! 键盘按键（手落键、眼看键帽、身体倾、情绪表情）三档都不变。

use super::*;
use crate::core::config::MouseReactionMode;

fn cfg_with(mode: MouseReactionMode) -> Config {
    let mut cfg = Config::default();
    cfg.virtual_keyboard.enabled = true;
    cfg.keyboard_pet.enabled = true;
    cfg.keyboard_pet.mouse_move_reaction = mode;
    cfg
}

fn module_at_5000(mode: MouseReactionMode) -> KeyboardPetModule {
    let m = KeyboardPetModule::new(&cfg_with(mode));
    m.now_ms.set(5000.0);
    m
}

fn mouse_board() -> board::PetBoard {
    board::PetBoard::load(
        "ansi_60_mouse",
        612.0,
        keyboard::KeyboardPetStyle::builtin(),
        false,
        999.0,
    )
    .expect("随包 ansi_60_mouse 布局应能加载")
}

/// 三档默认值 / 字符串往返 / 旧值迁移。字段名沿用 `mouse_move_reaction`。
#[test]
fn mouse_reaction_mode_serde_defaults_and_legacy_values() {
    assert_eq!(
        Config::default().keyboard_pet.mouse_move_reaction,
        MouseReactionMode::Full,
        "出厂默认完整反应"
    );
    assert_eq!(
        MouseReactionMode::ALL,
        [
            MouseReactionMode::HandOnly,
            MouseReactionMode::GazeOnPress,
            MouseReactionMode::Full
        ],
        "删除关闭后剩三档：仅手部跟随 / 按键时注视 / 完整反应"
    );
    for (idx, mode) in MouseReactionMode::ALL.into_iter().enumerate() {
        assert_eq!(mode.index(), idx, "ALL 顺序 = index()");
        assert_eq!(MouseReactionMode::from_index(idx), mode);
        let s = serde_json::to_string(&mode).expect("序列化");
        let back: MouseReactionMode = serde_json::from_str(&s).expect("反序列化");
        assert_eq!(back, mode, "{s} 往返");
    }
    let parse = |raw: &str| serde_json::from_str::<MouseReactionMode>(raw).expect("应可读");
    assert_eq!(parse("true"), MouseReactionMode::Full, "旧 true → 完整反应");
    assert_eq!(parse("false"), MouseReactionMode::HandOnly, "旧 false → 仅手部跟随");
    assert_eq!(parse(r#""full""#), MouseReactionMode::Full);
    assert_eq!(parse(r#""gaze_on_press""#), MouseReactionMode::GazeOnPress, "按键时注视保留");
    assert_eq!(parse(r#""hand_only""#), MouseReactionMode::HandOnly);
    // 已撤掉的「关闭」档：旧配置归入减频的仅手部跟随。
    assert_eq!(parse(r#""off""#), MouseReactionMode::HandOnly);
    // 认不出的值回落出厂默认（完整反应）。
    assert_eq!(parse(r#""bogus""#), MouseReactionMode::Full);
    assert_eq!(
        MouseReactionMode::from_index(99),
        MouseReactionMode::Full,
        "越界下标回落出厂默认（完整反应）"
    );
    assert_eq!(MouseReactionMode::default(), MouseReactionMode::Full);
    // 字段缺省（老配置里还没有这个键）也是出厂默认 Full。
    let missing: crate::core::config::KeyboardPetSettings =
        serde_json::from_str("{}").expect("缺字段可读");
    assert_eq!(missing.mouse_move_reaction, MouseReactionMode::Full);
}

/// 纯光标移动的矩阵：三档手都跟随；眼睛追鼠标、叫回/保持工作态、唤醒睡眠、
/// 刷新活动时钟、续打字滞留只属于完整反应档（仅手部跟随与按键时注视纯移动都不叫回）。
#[test]
fn pure_move_matrix_across_modes() {
    for mode in MouseReactionMode::ALL {
        let mut m = module_at_5000(mode);
        m.set_cursor(100.0, 200.0);
        assert_eq!(m.mouse_move_ms.get(), 5000.0, "{mode:?}: 光标时刻总记录");
        assert!(m.mouse_move_recent(), "{mode:?}: 移动时间戳本身新鲜");
        assert!(m.mouse_hand_following(), "{mode:?}: 三档纯移动都让手跟随");
        assert_eq!(
            m.mouse_move_recalls(),
            mode.is_full(),
            "{mode:?}: 纯移动叫回工作态只属于完整反应档"
        );
        assert_eq!(
            m.mouse_work_active(),
            mode.is_full(),
            "{mode:?}: 纯移动后是否处于工作态只看完整反应档"
        );
        assert_eq!(
            m.keyboard_visible(),
            mode.is_full(),
            "{mode:?}: 键盘只因纯移动出现的只有完整反应档"
        );
        if mode.is_full() {
            assert_eq!(m.kb_last_ms.get(), 5000.0, "完整反应续打字滞留时钟");
            assert!((m.last_activity.get() - 5000.0).abs() < 0.001, "完整反应刷新活动时钟");
        } else {
            assert!(m.kb_last_ms.get() < 0.0, "{mode:?}: 纯移动不续滞留时钟");
            assert!(
                m.last_activity.get().abs() < 1e-9,
                "{mode:?}: 纯移动不刷新活动时钟，实得 {}",
                m.last_activity.get()
            );
        }
    }
}

/// 纯移动鼠标：仅手部跟随档不惊醒睡着的桌宠；完整反应档照旧一動即醒。
#[test]
fn pure_move_only_wakes_a_sleeping_pet_in_full_mode() {
    for mode in MouseReactionMode::ALL {
        let mut m = module_at_5000(mode);
        m.sleeping.set(true);
        m.set_cursor(100.0, 200.0);
        if mode.is_full() {
            assert!(!m.sleeping.get(), "{mode:?}: 完整反应档光标一动就唤醒");
        } else {
            assert!(m.sleeping.get(), "{mode:?}: 纯移动不惊醒睡眠");
        }
    }
}

/// 纯光标移动时眼睛的注视目标：完整反应档看鼠标件；仅手部跟随档正视前方（None）。
#[test]
fn pure_move_gaze_only_in_full_mode() {
    let kb = mouse_board();
    for mode in MouseReactionMode::ALL {
        let mut m = module_at_5000(mode);
        m.set_cursor(100.0, 200.0);
        let anchor = m
            .mouse_anchor(&kb, 0.0, 0.0, (0.0, 0.0))
            .expect("ansi_60_mouse 应带位置指示器");
        let gaze = m.gaze_anchor(&kb, 0.0, 0.0, (0.0, 0.0));
        if mode.gaze_on_move() {
            assert_eq!(gaze, Some(anchor), "{mode:?}: 纯移动时眼睛看鼠标件");
        } else {
            assert_eq!(gaze, None, "{mode:?}: 纯移动时眼睛不看鼠标");
        }
    }
}

/// 按下鼠标键：三档都是强互动（进 held、算工作态）；眼睛看鼠标只在「按键时注视」
/// 「完整反应」两档为真，「仅手部跟随」不看。
#[test]
fn mouse_button_gaze_follows_button_reaction() {
    let kb = mouse_board();
    for mode in MouseReactionMode::ALL {
        let mut m = module_at_5000(mode);
        m.held.insert("MouseLeft".into(), (KeyCode::MouseLeft, 1));
        m.last_key = Some("MouseLeft".into());
        assert!(m.mouse_button_held(), "{mode:?}: 按住鼠标键是强信号");
        assert!(m.mouse_work_active(), "{mode:?}: 三档按鼠标键都算工作态（会叫回键盘）");
        let anchor = m
            .mouse_anchor(&kb, 0.0, 0.0, (0.0, 0.0))
            .expect("ansi_60_mouse 应带位置指示器");
        let gaze = m.gaze_anchor(&kb, 0.0, 0.0, (0.0, 0.0));
        if mode.full_button_react() {
            assert_eq!(gaze, Some(anchor), "{mode:?}: 按鼠标键时眼睛看鼠标件");
        } else {
            assert_eq!(gaze, None, "{mode:?}: 仅手部跟随档按鼠标键眼睛不看鼠标");
        }
    }
}

/// 鼠标按键计入连点情绪频率表情：只在「按键时注视」「完整反应」两档；
/// 「仅手部跟随」只刷新活动时钟/唤醒/叫回（键帽高亮三档都有）。
#[test]
fn mouse_click_emotion_frequency_only_in_button_reaction_modes() {
    for mode in MouseReactionMode::ALL {
        let cfg = cfg_with(mode);
        let mut m = KeyboardPetModule::new(&cfg);
        m.now_ms.set(5000.0);
        m.last_activity.set(0.0);
        let t = Tick {
            raw_ms: 5000.0,
            smooth_ms: 5000.0,
            dt_ms: 16.0,
            elapsed_ms: 5000.0,
        };
        m.tick(
            &t,
            &cfg,
            &Some(InputEvent::MouseDown {
                button: MouseButton::Left,
                x: 0,
                y: 0,
                time_ms: 0,
            }),
        );
        assert!(m.held.contains_key("MouseLeft"), "{mode:?}: 键帽高亮三档都保留");
        assert!(
            (m.last_activity.get() - 5000.0).abs() < 0.001,
            "{mode:?}: 三档点鼠标都刷新活动时钟/唤醒"
        );
        assert_eq!(
            !m.key_times.borrow().is_empty(),
            mode.full_button_react(),
            "{mode:?}: 连点情绪频率表情只给按键时注视 / 完整反应"
        );
    }
}

/// 键盘按键是打字的核心反应，任何档位都照常：眼睛看键帽、倾身锚点取键盘键。
#[test]
fn keyboard_key_gaze_and_anchor_unchanged_in_every_mode() {
    let kb = mouse_board();
    for mode in MouseReactionMode::ALL {
        let mut m = module_at_5000(mode);
        // 即使鼠标刚动过（完整反应档会 linger），键盘键信号仍然优先。
        m.set_cursor(900.0, 400.0);
        m.held.insert("KeyD".into(), (KeyCode::Char('d'), 1));
        m.last_key = Some("KeyD".into());
        let key_anchor = m
            .pressed_keyboard_anchor(&kb, 0.0, 0.0, (0.0, 0.0))
            .expect("ansi_60_mouse 上应有 KeyD");
        assert_eq!(
            m.pressed_key_anchor(&kb, 0.0, 0.0, (0.0, 0.0)),
            Some(key_anchor),
            "{mode:?}: 全量锚点对键盘键与只看键盘键一致"
        );
        assert_eq!(
            m.gaze_anchor(&kb, 0.0, 0.0, (0.0, 0.0)),
            Some(key_anchor),
            "{mode:?}: 键盘键的注视在两档都不变"
        );
        // 倾身锚点：场景按 full_button_react() 在两种锚点间选；键盘键在两种口径下都在。
        let lean_anchor = if mode.full_button_react() {
            m.pressed_key_anchor(&kb, 0.0, 0.0, (0.0, 0.0))
        } else {
            m.pressed_keyboard_anchor(&kb, 0.0, 0.0, (0.0, 0.0))
        };
        assert_eq!(lean_anchor, Some(key_anchor), "{mode:?}: 键盘键照常驱动倾身");
    }
}

// ── 渲染级（真实 DrawList）：手跟随是否真的画出来 / 身体是否真的倾 ──

fn drawn_rect(dl: &DrawList, img: &std::rc::Rc<RgbaBitmap>) -> Option<Rect> {
    use crate::core::draw::DrawCmd;
    let idx = dl.images().iter().position(|b| std::rc::Rc::ptr_eq(b, img))?;
    dl.cmds().iter().find_map(|c| match c {
        DrawCmd::Image { idx: i, dest, .. } if i == &idx => Some(*dest),
        _ => None,
    })
}

/// 渲染用的真实夹具：`tests::hand_skin()`（ansi_60_mouse 键盘板 + 双手贴图）。
fn render_module(mode: MouseReactionMode) -> (Config, KeyboardPetModule) {
    let mut cfg = cfg_with(mode);
    cfg.keyboard_pet.kb_gap_pct = 0.0;
    let mut m = KeyboardPetModule::new(&cfg);
    m.set_screen(ScreenRect::new(0, 0, 1000, 800));
    m.skin = Some(super::tests::hand_skin());
    m.skin_id = cfg.keyboard_pet.skin.clone();
    (cfg, m)
}

type HandPair = (std::rc::Rc<RgbaBitmap>, std::rc::Rc<RgbaBitmap>);

fn press_hands(m: &KeyboardPetModule) -> HandPair {
    let s = m.skin.as_ref().expect("皮肤");
    let c = m.hand_cache(s).expect("手缓存");
    (std::rc::Rc::clone(&c.left_press), std::rc::Rc::clone(&c.right_press))
}

fn rest_hands(m: &KeyboardPetModule) -> HandPair {
    let s = m.skin.as_ref().expect("皮肤");
    let c = m.hand_cache(s).expect("手缓存");
    (
        std::rc::Rc::clone(&c.left_rest.baked),
        std::rc::Rc::clone(&c.right_rest.baked),
    )
}

/// ★ 手的推鼠标跟随：三档纯移动都让近手贴指示器（减频档只是不追眼、不倾、不叫回）。
#[test]
fn hover_hand_follows_cursor_in_all_modes() {
    for mode in MouseReactionMode::ALL {
        let (cfg, mut m) = render_module(mode);
        m.now_ms.set(0.0);
        m.set_cursor(200.0, 400.0); // 光标在屏幕左侧：ansi_60_mouse 翻转后近手是左手
        m.action.set(KeyboardPetAction::Type);
        let mut dl = DrawList::new();
        m.draw(&mut dl, &cfg);
        let (left_press, right_press) = press_hands(&m);
        let (_, right_rest) = rest_hands(&m);
        assert!(
            drawn_rect(&dl, &left_press).is_some(),
            "{mode:?}: 纯移动时近手（左手）应贴指示器跟随"
        );
        assert!(drawn_rect(&dl, &right_press).is_none(), "{mode:?}: 只有近手跟随");
        assert!(drawn_rect(&dl, &right_rest).is_some(), "{mode:?}: 远手应留在基准位");
    }
}

/// ★ 倾身（真实 draw 后的 body_lean_deg）：按鼠标键时「按键时注视」「完整反应」两档
/// 朝鼠标键倾；「仅手部跟随」档不倾（只落手 + 叫回/唤醒强互动）。
#[test]
fn mouse_button_leans_body_only_with_button_reaction() {
    for mode in MouseReactionMode::ALL {
        let (cfg, mut m) = render_module(mode);
        m.now_ms.set(5000.0);
        m.action.set(KeyboardPetAction::Type);
        m.held.insert("MouseLeft".into(), (KeyCode::MouseLeft, 1));
        m.last_key = Some("MouseLeft".into());
        let mut dl = DrawList::new();
        m.draw(&mut dl, &cfg);
        let lean = m.body_lean_deg.get();
        if mode.full_button_react() {
            assert!(lean.abs() > 0.5, "{mode:?}: 按鼠标键时身体应朝鼠标键倾，实得 {lean}");
        } else {
            assert!(
                lean.abs() < 1e-4,
                "{mode:?}: 仅手部跟随档按鼠标键身体不倾，实得 {lean}"
            );
        }
    }
}

/// ★ 用户口径（2026-12-20）：仅手部跟随档下，如果人物正在自由活动（走/跑），
/// 按下鼠标键应当把它**叫回键盘前**并落手（按键是强互动），但不计连点频率表情。
#[test]
fn hand_only_mouse_button_recalls_roaming_pet_and_lands_hand() {
    let (cfg, mut m) = render_module(MouseReactionMode::HandOnly);
    let t = |ms: f64| Tick {
        raw_ms: ms as f32,
        smooth_ms: ms as f32,
        dt_ms: 16.0,
        elapsed_ms: ms,
    };
    m.now_ms.set(1000.0);
    m.last_activity.set(1000.0);
    m.actions.replace(Vec::new()); // 防随机动作插入，隔离"点鼠标叫回"这一条路径
    m.decide_ms.set(1e12);
    m.wander_x.set(60.0);
    m.free_roam.set(true);
    m.action.set(KeyboardPetAction::Run);
    m.tick(&t(1000.0), &cfg, &None);
    assert!(m.free_roam.get(), "夹具应处于自由活动（纯 tick 不应被打断）");
    // 按下鼠标左键（真实事件入口）。
    m.tick(
        &t(1016.0),
        &cfg,
        &Some(InputEvent::MouseDown {
            button: MouseButton::Left,
            x: 0,
            y: 0,
            time_ms: 0,
        }),
    );
    assert!(m.held.contains_key("MouseLeft"), "鼠标键进 held");
    assert!(
        m.hand_key.borrow().iter().any(|k| k.as_deref() == Some("MouseLeft")),
        "鼠标键应分配落键手：{:?}",
        m.hand_key.borrow()
    );
    assert!(
        (m.last_activity.get() - 1016.0).abs() < 0.001,
        "鼠标按键刷新活动时钟：{}",
        m.last_activity.get()
    );
    assert!(
        m.key_times.borrow().is_empty(),
        "仅手部跟随档鼠标键不计入连点频率表情"
    );
    // 按住鼠标键：桌宠应走回中央进入 Type（与打字同一条 tick_approach 路径）。
    let mut ms = 1032.0;
    for _ in 0..240 {
        m.tick(&t(ms), &cfg, &None);
        if m.action.get() == KeyboardPetAction::Type {
            break;
        }
        ms += 16.0;
    }
    assert_eq!(
        m.action.get(),
        KeyboardPetAction::Type,
        "点鼠标应把活动中的桌宠叫回键盘前（实得 {:?}，wander_x={}）",
        m.action.get(),
        m.wander_x.get()
    );
    assert!(!m.free_roam.get(), "自由活动应被鼠标按键打断");
    assert_eq!(m.wander_x.get(), 0.0, "应已走到中央");
    // 落手：真实绘制应出现按键手（翻转手型），另一只手在基准位。
    let mut dl = DrawList::new();
    m.draw(&mut dl, &cfg);
    let (left_press, right_press) = press_hands(&m);
    assert!(drawn_rect(&dl, &left_press).is_some(), "按下鼠标左键应画左手落键");
    assert!(drawn_rect(&dl, &right_press).is_none(), "另一只手不该落键");
    // 抬起：正常释放。
    let up = ms + 16.0;
    m.now_ms.set(up);
    m.tick(
        &t(up),
        &cfg,
        &Some(InputEvent::MouseUp {
            button: MouseButton::Left,
            x: 0,
            y: 0,
            time_ms: 0,
        }),
    );
    assert!(!m.held.contains_key("MouseLeft"), "抬起后 held 清掉");
}

/// ★ 仅手部跟随档：鼠标按键也是强信号——睡着时点鼠标会唤醒（通用感叹号），
/// 并刷新活动时钟；不是"完全不理鼠标"。
#[test]
fn hand_only_mouse_button_wakes_sleeping_pet_and_refreshes_activity() {
    let (cfg, mut m) = render_module(MouseReactionMode::HandOnly);
    m.now_ms.set(5000.0);
    m.last_activity.set(0.0);
    m.sleeping.set(true);
    let t = Tick {
        raw_ms: 5000.0,
        smooth_ms: 5000.0,
        dt_ms: 16.0,
        elapsed_ms: 5000.0,
    };
    m.tick(
        &t,
        &cfg,
        &Some(InputEvent::MouseDown {
            button: MouseButton::Left,
            x: 0,
            y: 0,
            time_ms: 0,
        }),
    );
    assert!(!m.sleeping.get(), "鼠标按键应唤醒睡眠中的桌宠");
    assert!(
        (m.last_activity.get() - 5000.0).abs() < 0.001,
        "鼠标按键刷新活动时钟，实得 {}",
        m.last_activity.get()
    );
    assert!(
        matches!(
            m.emote_play.borrow().as_ref().map(|(e, _)| *e),
            Some(emote::Emote::Exclamation)
        ),
        "醒来冒通用感叹号（不是盯鼠标的注视反应）"
    );
    assert!(m.held.contains_key("MouseLeft"), "held 记录了鼠标键");
}

/// ★ 运行时从「完整反应」切到「按键时注视」、再切到「仅手部跟随」、最后切回：
/// 同一模块下一次 tick 即生效。
#[test]
fn switching_modes_takes_effect_at_runtime() {
    let kb = mouse_board();
    // 用真实手/键盘夹具（ansi_60_mouse 含鼠标件）：tick 不会重载掉它，MouseLeft 在板上。
    let (mut cfg, mut m) = render_module(MouseReactionMode::Full);
    let t = |ms: f64| Tick {
        raw_ms: ms as f32,
        smooth_ms: ms as f32,
        dt_ms: 16.0,
        elapsed_ms: ms,
    };
    m.tick(&t(1000.0), &cfg, &None);
    m.set_cursor(100.0, 200.0);
    assert!(m.mouse_hand_following(), "完整反应：纯移动时手跟随");
    assert!(m.mouse_move_recalls(), "完整反应：纯移动会把桌宠叫回工作态");

    // 面板把下拉改成「按键时注视」：纯移动只跟手，不再叫回/追眼（与仅手部同），按键才走完整反应。
    cfg.keyboard_pet.mouse_move_reaction = MouseReactionMode::GazeOnPress;
    m.tick(&t(1033.0), &cfg, &None);
    assert_eq!(m.mouse_reaction.get(), MouseReactionMode::GazeOnPress, "模块已取到按键时注视档");
    let anchor = m.mouse_anchor(&kb, 0.0, 0.0, (0.0, 0.0)).expect("位置指示器");
    m.set_cursor(200.0, 300.0);
    assert!(m.mouse_hand_following(), "按键时注视档：纯移动仍然让手跟随");
    assert!(!m.mouse_move_recalls(), "按键时注视档：纯移动不叫回工作态");
    assert!(!m.mouse_work_active(), "按键时注视档：纯移动不算工作态");
    assert!(!m.keyboard_visible(), "按键时注视档：纯移动不把键盘叫出来");
    assert_eq!(m.gaze_anchor(&kb, 0.0, 0.0, (0.0, 0.0)), None, "按键时注视档：纯移动不追眼");
    m.held.insert("MouseLeft".into(), (KeyCode::MouseLeft, 1));
    m.last_key = Some("MouseLeft".into());
    assert_eq!(m.gaze_anchor(&kb, 0.0, 0.0, (0.0, 0.0)), Some(anchor), "按键时注视档：按鼠标键眼睛看鼠标");
    m.held.clear();
    m.last_key = None;

    // 面板把下拉改成「仅手部跟随」：纯移动仍只手跟随；按键不再看鼠标/倾身，但仍落手/叫回。
    cfg.keyboard_pet.mouse_move_reaction = MouseReactionMode::HandOnly;
    m.tick(&t(1066.0), &cfg, &None);
    assert_eq!(m.mouse_reaction.get(), MouseReactionMode::HandOnly, "模块已取到仅手部跟随档");
    // 时间越过 gaze_last 的短停留窗（HAND_KEY_LINGER_MS=220ms），避免上一档的注视余晖干扰判据。
    m.now_ms.set(1566.0);
    m.set_cursor(250.0, 350.0);
    assert!(m.mouse_hand_following(), "仅手部跟随档：纯移动仍让手跟随");
    assert!(!m.mouse_move_recalls(), "仅手部跟随档：纯移动不叫回");
    m.held.insert("MouseLeft".into(), (KeyCode::MouseLeft, 1));
    m.last_key = Some("MouseLeft".into());
    assert_eq!(m.gaze_anchor(&kb, 0.0, 0.0, (0.0, 0.0)), None, "仅手部跟随档：按鼠标键也不看鼠标");
    assert!(m.mouse_work_active(), "仅手部跟随档：按鼠标键仍是工作态强信号（会叫回）");
    m.held.clear();
    m.last_key = None;

    // 再切回「完整反应」：同样下一次 tick 恢复。
    cfg.keyboard_pet.mouse_move_reaction = MouseReactionMode::Full;
    m.tick(&t(1599.0), &cfg, &None);
    m.set_cursor(300.0, 400.0);
    assert!(m.mouse_hand_following(), "切回完整反应后手跟随保持");
    assert!(m.mouse_move_recalls(), "切回完整反应后叫回工作态恢复");
}

/// 「仅手部跟随」档下键盘键仍要倾身——减频只减鼠标驱动的眼神/倾身，不是打字反应。
#[test]
fn keyboard_key_still_leans_in_hand_only_mode() {
    let (cfg, mut m) = render_module(MouseReactionMode::HandOnly);
    m.now_ms.set(5000.0);
    m.action.set(KeyboardPetAction::Type);
    m.held.insert("KeyD".into(), (KeyCode::Char('d'), 1));
    m.last_key = Some("KeyD".into());
    let mut dl = DrawList::new();
    m.draw(&mut dl, &cfg);
    assert!(
        m.body_lean_deg.get().abs() > 0.01,
        "键盘键仍应驱动倾身，实得 {}",
        m.body_lean_deg.get()
    );
}

/// 悬停人物冒爱心彩蛋已删除：光标从键盘区移到人物区不再触发 Hearts/开心眼。
#[test]
fn hovering_pet_no_longer_triggers_hearts_or_happy_eyes() {
    let mut cfg = cfg_with(MouseReactionMode::Full);
    cfg.keyboard_pet.skin = "test-hover".into();
    let mut m = KeyboardPetModule::new(&cfg);
    m.set_screen(ScreenRect::new(0, 0, 1000, 800));
    m.skin = Some(super::tests::hand_skin());
    m.skin_id = "test-hover".into();
    m.now_ms.set(10_000.0);
    m.emote_last_bounce.set(0.0);
    let t = Tick {
        raw_ms: 16.0,
        smooth_ms: 16.0,
        dt_ms: 16.0,
        elapsed_ms: 10_000.0,
    };
    // 先停在键盘区，再移到人物区（旧版会在进入边沿冒 Hearts + 切 happy 眼）。
    m.set_cursor(800.0, 790.0);
    m.tick(&t, &cfg, &None);
    m.set_cursor(800.0, 620.0);
    m.tick(&t, &cfg, &None);
    assert!(
        m.emote_play.borrow().is_none(),
        "悬停人物不应再冒爱心（彩蛋已删）"
    );
    assert_ne!(
        m.expression_now(&cfg, m.skin.as_ref().unwrap()),
        "happy",
        "悬停人物不应再把眼睛切成开心"
    );
}
