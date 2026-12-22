//! 「仅打字」行为方案（`typing_only`）回归（2026-12-20 定稿）。
//!
//! 用户口径：行为方案 JSON **只改概率与是否触发活动**，不碰「活动等待」等用户设置。
//! 所以 `typing_only.json` 只是把活动抽签概率全清零 + `actions: []`，没有任何引擎开关；
//! 引擎把"零权重且无动作表"的纯数据方案当不活动方案：按键照常打字，停手后仍按
//! `Tee 形象` 的「活动等待」(`wander_wait_sec`) 保持打字坐姿，到点退出打字原地待机/旁观坐姿，
//! 永不主动走动、跑步、跳跃、攻击、钩锁、入睡或周期性起立。

use std::path::Path;

use super::*;

fn tick_at(ms: f64) -> Tick {
    Tick {
        raw_ms: ms as f32,
        smooth_ms: ms as f32,
        dt_ms: 33.0,
        elapsed_ms: ms,
    }
}

fn typing_only_config() -> Config {
    let mut cfg = Config::default();
    cfg.virtual_keyboard.enabled = true;
    cfg.keyboard_pet.enabled = true;
    cfg.keyboard_pet.behavior = "typing_only".into();
    cfg
}

fn key_down(ms: u64) -> InputEvent {
    InputEvent::KeyDown {
        key: KeyCode::Char('a'),
        mods: Default::default(),
        repeated: false,
        time_ms: ms,
    }
}

fn key_up(ms: u64) -> InputEvent {
    InputEvent::KeyUp {
        key: KeyCode::Char('a'),
        mods: Default::default(),
        time_ms: ms,
    }
}

/// 随包只留两个行为方案：default（日常）与 typing_only（仅打字）。
/// `typing_only.json` 是纯数据：没有 `typing_only` 开关字段，活动权重全 0、动作表为空；
/// 默认方案仍是正常的有概率活动方案。
#[test]
fn typing_only_is_pure_zero_probability_data_and_only_two_presets_ship() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/Keyboard");
    let mut names: Vec<String> = std::fs::read_dir(root.join("behaviors"))
        .expect("behaviors 目录")
        .filter_map(|e| e.ok())
        .filter_map(|e| e.file_name().into_string().ok())
        .collect();
    names.sort();
    assert_eq!(names, vec!["default.json", "typing_only.json"], "随包行为方案只留两个");

    let raw: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(root.join("behaviors/typing_only.json")).expect("读 typing_only.json"),
    )
    .expect("合法 JSON");
    assert!(
        raw.get("typing_only").is_none(),
        "新格式不再用 typing_only 引擎开关：只改概率与动作表"
    );
    let beh = behavior::load(&root, "typing_only");
    assert_eq!(beh.wander_chance, 0, "不走动");
    assert_eq!(beh.run_chance, 0, "不跑步");
    assert_eq!(beh.idle_chance, 0, "不抽待机活动");
    assert_eq!(beh.sit_chance, 0, "不抽坐下");
    assert_eq!(beh.jump_chance, 0, "不跳跃");
    assert_eq!(beh.attack_chance, 0, "不攻击");
    assert_eq!(beh.hook_chance, 0, "不钩锁");
    assert_eq!(beh.sleep_chance, 0, "不入睡");
    assert_eq!(beh.activity_weight(), 0, "活动抽签池总权重为 0");
    assert!(actions::load(&root, "typing_only").is_empty(), "actions 为空：无空闲动作/表情");

    let normal = behavior::load(&root, "default");
    assert_eq!(normal.wander_chance, 45, "日常保留原来的活动概率");
    assert!(normal.activity_weight() > 0);
    assert!(!actions::load(&root, "default").is_empty(), "日常保留动作表");
    assert!(behavior::Behavior::default().activity_weight() > 0);
}

/// 未打字时只待机；按键即进打字坐姿/键盘显示；停手后按「活动等待」保持，到点退出打字。
/// 之后长时间不再有走动/跑跳/攻击/入睡，也不周期性起立。
#[test]
fn typing_only_types_on_demand_then_rests_after_activity_wait_without_activity() {
    let mut cfg = typing_only_config();
    cfg.keyboard_pet.wander_wait_sec = 5.0;
    let mut m = KeyboardPetModule::new(&cfg);
    m.set_screen(ScreenRect::new(0, 0, 1400, 1000));
    m.tick(&tick_at(0.0), &cfg, &None);
    assert_eq!(m.action.get(), KeyboardPetAction::Idle, "未打字时只待机，不霸占键盘");
    assert!(!m.keyboard_visible());
    assert!(!m.sleeping.get());

    // tick 先推进状态机、再消费本帧输入：KeyDown 当帧只记入 held，下一帧才进入打字坐姿。
    m.tick(&tick_at(100.0), &cfg, &Some(key_down(100)));
    assert!(m.held.contains_key("KeyA"), "KeyDown 已记入 held");
    m.tick(&tick_at(133.0), &cfg, &None);
    assert_eq!(m.action.get(), KeyboardPetAction::Type, "按住键即进入打字坐姿");
    assert!(m.keyboard_visible(), "打字时键盘显示");
    m.tick(&tick_at(166.0), &cfg, &None);
    m.tick(&tick_at(200.0), &cfg, &Some(key_up(200)));
    assert_eq!(m.action.get(), KeyboardPetAction::Type, "刚松手仍在活动等待内保持打字坐姿");
    assert!(m.keyboard_visible());

    // key-up 当帧 tick_tee 仍看到 held，kb_last_ms 续到 200ms；活动等待从此刻起算。
    let last_held = 200.0;
    let mut t = 200.0;
    let mut left_type_at = None;
    while t < 25_000.0 {
        t += 33.0;
        m.tick(&tick_at(t), &cfg, &None);
        match m.action.get() {
            KeyboardPetAction::Type => assert!(left_type_at.is_none(), "退出打字后不得再回到打字：t={t}"),
            KeyboardPetAction::Idle => {
                if left_type_at.is_none() {
                    left_type_at = Some(t);
                }
            }
            other => panic!("仅打字方案不应进入活动姿态 {other:?}：t={t}"),
        }
        assert_eq!(m.wander_x.get(), 0.0, "不游走：t={t}");
        assert!(!m.sleeping.get(), "不入睡：t={t}");
        assert!(!m.free_roam.get(), "不进入自由行动：t={t}");
    }
    let left = left_type_at.expect("活动等待到点后应退出打字坐姿");
    assert!(
        left >= last_held + 5_000.0,
        "活动等待 5s 内必须继续坐在键盘前：left={left} last_held={last_held}"
    );
    assert!(
        left <= last_held + 5_000.0 + 200.0,
        "活动等待到点后应在下一帧退出打字（不是永远打印）：left={left}"
    );
    assert_eq!(m.action.get(), KeyboardPetAction::Idle, "之后一直原地待机/旁观坐姿");
    assert!(!m.keyboard_visible(), "停手退出打字后键盘收起");
    assert!(m.resting_sit(), "空闲够久自然进入原地旁观坐姿；没有活动可抽、不周期性起立");
}

/// 「活动等待」仍是 Tee 形象滑条说了算：5s 档约 5 秒后退出打字；30s 档 10 秒时仍在打字、
/// 30 秒后才退出。行为 JSON 不覆盖这个时长。
#[test]
fn typing_only_does_not_override_activity_wait_setting() {
    for wait_sec in [5.0f32, 30.0] {
        let mut cfg = typing_only_config();
        cfg.keyboard_pet.wander_wait_sec = wait_sec;
        let mut m = KeyboardPetModule::new(&cfg);
        m.set_screen(ScreenRect::new(0, 0, 1400, 1000));
        m.tick(&tick_at(0.0), &cfg, &None);
        m.tick(&tick_at(100.0), &cfg, &Some(key_down(100)));
        m.tick(&tick_at(133.0), &cfg, &None);
        m.tick(&tick_at(166.0), &cfg, &None);
        m.tick(&tick_at(200.0), &cfg, &Some(key_up(200)));
        assert_eq!(m.action.get(), KeyboardPetAction::Type);
        let last_held = 200.0;
        let wait_ms = wait_sec as f64 * 1000.0;
        // 到点前 0.8 秒：仍在活动等待内 → 保持打字坐姿/键盘显示。
        let before = last_held + wait_ms - 800.0;
        let mut t = 200.0;
        while t < before {
            t += 33.0;
            m.tick(&tick_at(t), &cfg, &None);
        }
        assert_eq!(
            m.action.get(),
            KeyboardPetAction::Type,
            "活动等待={wait_sec}s：到点前应保持打字，t={t}"
        );
        assert!(m.keyboard_visible(), "活动等待={wait_sec}s：键盘仍显示");
        // 到点后 1 秒：应已退出打字并原地待机，不触发任何活动。
        let after = last_held + wait_ms + 1000.0;
        while t < after {
            t += 33.0;
            m.tick(&tick_at(t), &cfg, &None);
        }
        assert_eq!(
            m.action.get(),
            KeyboardPetAction::Idle,
            "活动等待={wait_sec}s：到点后应退出打字原地待机，t={t}"
        );
        assert!(!m.keyboard_visible(), "活动等待={wait_sec}s：退出打字后键盘收起");
        assert_eq!(m.wander_x.get(), 0.0);
        assert!(!m.sleeping.get());
    }
}

/// 仅打字仍正常响应按键：进 held、冒气泡，松开后活动等待内继续打字；只是到点后不活动。
#[test]
fn typing_only_still_types_and_reacts_normally() {
    let mut cfg = typing_only_config();
    cfg.keyboard_pet.bubble_takeover = true;
    let mut m = KeyboardPetModule::new(&cfg);
    m.set_screen(ScreenRect::new(0, 0, 1400, 1000));
    m.tick(&tick_at(0.0), &cfg, &None);
    m.tick(&tick_at(33.0), &cfg, &Some(key_down(33)));
    assert!(m.held.contains_key("KeyA"), "按键照常进 held");
    assert_eq!(m.bubbles.borrow().len(), 1, "按键气泡照常出现");
    m.tick(&tick_at(66.0), &cfg, &None);
    assert_eq!(m.action.get(), KeyboardPetAction::Type, "下一帧进入打字坐姿");
    m.tick(&tick_at(100.0), &cfg, &Some(key_up(100)));
    assert!(!m.held.contains_key("KeyA"), "松开照常清掉");
    let mut t = 100.0;
    for _ in 0..100 {
        t += 33.0;
        m.tick(&tick_at(t), &cfg, &None);
    }
    assert_eq!(
        m.action.get(),
        KeyboardPetAction::Type,
        "松手约3.3秒仍在默认5秒活动等待内，保持打字坐姿"
    );
    assert!(m.keyboard_visible(), "活动等待内键盘仍显示");
}
