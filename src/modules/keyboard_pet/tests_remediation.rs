//! 审查整改回归（9/10/11）：对账松手、外观重载保留动作会话、坏桌布色告警去重。
use super::{enabled_config, hand_skin};
use super::super::*;
use super::super::scene;

/// 对账（OS 实时键态）删掉 `held` 里的滞留键时，手也必须松开：
/// `hand_key_down` 是"手停在按下帧"的判据，只清 `held` 会留下永久按下。
#[test]
fn reconcile_held_releases_hand_down_for_stale_keys() {
    let cfg = enabled_config();
    let mut m = KeyboardPetModule::new(&cfg);
    m.set_screen(ScreenRect::new(0, 0, 1000, 800));
    m.skin = Some(hand_skin());
    m.skin_id = "test-reconcile-hand".into();
    m.now_ms.set(3000.0);
    m.held.insert("KeyD".into(), (KeyCode::Char('d'), 1));
    m.last_key = Some("KeyD".into());
    let side = m.hand_side_for("KeyD");
    m.assign_hand_key("KeyD", 3000.0, side);

    // OS 仍说按着：对账保留，手保持按下。
    m.reconcile_held(|_| true);
    assert!(m.held.contains_key("KeyD"), "仍按着的键不该被清");
    assert!(m.hand_key_down.get()[side], "仍按着的键手应保持按下");

    // 钩子丢了 KeyUp：OS 说已抬起 → held 被删，手必须一起松开。
    m.reconcile_held(|_| false);
    assert!(m.held.is_empty(), "对账应清掉滞留键");
    assert!(
        !m.hand_key_down.get()[side],
        "被对账删掉的键正由手按着时 hand_key_down 必须清掉（否则手永久停在按下帧）"
    );
    assert!(m.last_key.is_none(), "last_key 也应回落到空");
}

/// 坏桌布色每帧都会被问很多遍（绘制、取景、贴底定位各自调用 `deskmat_color_of`），
/// 同一个坏值必须只 WARN 一次；坏值变了要重新 WARN，空串（显式关闭）则从不 WARN。
/// 日志在测试里不可捕获，因此断言的是产出「是否告警」的同一个决策函数。
#[test]
fn deskmat_bad_color_warns_once_per_value() {
    let mut cfg = enabled_config();
    cfg.keyboard_pet.deskmat_enabled = true;
    cfg.keyboard_pet.deskmat_fill = "#NOTHEX".into();
    let mut warned = None;

    let (mat, warn) = scene::deskmat_color_decide(&cfg.keyboard_pet, &mut warned);
    assert!(warn, "首次坏值应告警");
    assert!(mat.is_some(), "非空坏串应回落内建色，不该让桌布消失");

    let (_, warn) = scene::deskmat_color_decide(&cfg.keyboard_pet, &mut warned);
    assert!(!warn, "同一个坏值不得重复告警（每帧多处调用会刷屏）");

    cfg.keyboard_pet.deskmat_fill = "#ALSOBAD".into();
    let (_, warn) = scene::deskmat_color_decide(&cfg.keyboard_pet, &mut warned);
    assert!(warn, "坏值变化应重新告警");

    cfg.keyboard_pet.deskmat_fill = String::new();
    let (mat, warn) = scene::deskmat_color_decide(&cfg.keyboard_pet, &mut warned);
    assert!(mat.is_none(), "空串 = 显式关闭，不画桌布");
    assert!(!warn, "空串不该告警");

    cfg.keyboard_pet.deskmat_fill = "#11223344".into();
    let (mat, warn) = scene::deskmat_color_decide(&cfg.keyboard_pet, &mut warned);
    assert!(mat.is_some(), "合法颜色应正常解析");
    assert!(!warn, "合法颜色不该告警");
}

/// 外观字段变化会重建皮肤并重读行为文件，但**动作会话不能被清掉**：
/// 正在播的关键帧动作与冷却都属于会话态，只有行为方案/动作资产真的变了才重置。
#[test]
fn appearance_reload_keeps_action_session_but_behavior_change_resets() {
    let mut cfg = enabled_config();
    let mut m = KeyboardPetModule::new(&cfg);
    m.set_screen(ScreenRect::new(0, 0, 1000, 800));
    assert!(m.load_skin(&cfg), "首次应载入皮肤与行为");

    // 起播一条长动作：动作表内容由测试直接给，签名保持磁盘口径不变，
    // 这样下面的外观重载会得到 behavior_changed=false（真实路径的判据）。
    let key = |t: f32, y: f32| actions::Key {
        t,
        x: 0.0,
        y,
        rot: 0.0,
        scale: 1.0,
        alpha: 1.0,
    };
    m.actions.replace(vec![actions::Clip {
        id: "hold".into(),
        trigger: actions::Trigger {
            kind: actions::TriggerKind::Interval,
            after_ms: 0.0,
            every_ms: 1.0,
            weight: 100,
            cooldown_ms: 100_000.0,
        },
        duration_ms: 10_000.0,
        emote: None,
        op: None,
        tracks: actions::Tracks {
            body: vec![key(0.0, 0.0), key(1.0, 8.0)],
            ..Default::default()
        },
    }]);
    let ctx = actions::Ctx {
        idle_ms: 10_000.0,
        idle_pose: true,
        standing: true,
        front_sit: false,
        can_play: true,
    };
    assert!(m.actions.tick(1000.0, &ctx).fired.is_some(), "夹具动作应起播");
    assert!(m.actions.is_active(1001.0));

    // 外观变化（色相）→ 重载，但正在播的动作与冷却原样保留。
    cfg.keyboard_pet.hue_rotate = 45.0;
    assert!(m.load_skin(&cfg), "外观变化应触发重载");
    assert!(
        m.actions.is_active(1001.0),
        "外观重载不得清掉正在播放的动作"
    );
    assert!(
        m.actions.tick(12_000.0, &ctx).fired.is_none(),
        "外观重载不得清掉动作冷却（到期后仍在冷却内不该立刻重播）"
    );

    // 行为方案变化 → 必须结束动作会话。
    assert!(
        m.actions.tick(101_001.0, &ctx).fired.is_some(),
        "冷却结束后应能再播"
    );
    assert!(m.actions.is_active(101_002.0));
    cfg.keyboard_pet.behavior = "typing_only".into();
    assert!(m.load_skin(&cfg), "行为方案变化应触发重载");
    assert!(
        !m.actions.is_active(101_002.0),
        "行为方案变化必须重置动作会话"
    );
}

/// 停用桌宠必须清掉「正面坐着」会话态：duration_ms=0 的永久前坐若残留，
/// 重开后没有真实输入就再也不会自然到期，常规抽签全被 front_active 挡死。
#[test]
fn disabling_pet_clears_permanent_front_sit_on_re_enable() {
    let cfg = enabled_config();
    let mut m = KeyboardPetModule::new(&cfg);
    m.set_screen(ScreenRect::new(0, 0, 1000, 800));
    let mk = |ms: f64| Tick {
        raw_ms: ms as f32,
        smooth_ms: ms as f32,
        dt_ms: 16.0,
        elapsed_ms: ms,
    };
    m.tick(&mk(1000.0), &cfg, &None);
    m.apply_fired(
        1000.0,
        &actions::Fired {
            op: Some(actions::Op::SitFront),
            emote: None,
            duration_ms: 0.0, // FOREVER
        },
    );
    assert!(m.front_sitting_at(1000.0), "前置坐姿应已进入永久状态");

    let mut off = cfg.clone();
    off.keyboard_pet.enabled = false;
    m.tick(&mk(1016.0), &off, &None);
    assert!(
        !m.front_sitting_at(1016.0),
        "停用必须清掉永久前坐会话，否则重开后卡死"
    );
    m.tick(&mk(1032.0), &cfg, &None);
    assert!(!m.front_sitting(), "重新启用后不得仍卡在正面坐姿");
}

/// 资产热更新按全局脏标记重扫：皮肤 PNG 缺失/损坏时，修改 behaviors JSON
/// 仍须重载 behavior / typing_emotion / actions，不能被皮肤的失败负缓存吞掉。
#[test]
fn behavior_reload_works_when_skin_is_missing() {
    let root = std::env::temp_dir().join(format!(
        "curseen_behavior_hotreload_{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("behaviors")).expect("建行为目录");
    let path = root.join("behaviors/default.json");
    std::fs::copy(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("assets/Keyboard/behaviors/default.json"),
        &path,
    )
    .expect("复制基础行为");

    let mut cfg = enabled_config();
    cfg.keyboard_pet.skin = "definitely_missing_skin_for_hotreload".into();
    cfg.keyboard_pet.behavior = "default".into();
    let mk = |ms: f64| Tick {
        raw_ms: ms as f32,
        smooth_ms: ms as f32,
        dt_ms: 16.0,
        elapsed_ms: ms,
    };
    let mut m = KeyboardPetModule::new(&cfg);
    m.set_screen(ScreenRect::new(0, 0, 1000, 800));
    m.set_behavior_root(Some(root.clone()));
    m.tick(&mk(0.0), &cfg, &None);
    assert!(m.skin.is_none(), "缺皮肤应降级为 None");
    assert_eq!(m.behavior.get().sleep_chance, 12, "初始随包行为");

    let mut v: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).expect("读行为")).expect("合法 JSON");
    v["sleep"]["chance"] = serde_json::json!(77);
    v["typing_emotion"]["cooldown_ms"] = serde_json::json!(42_000.0);
    for c in v["actions"].as_array_mut().expect("actions 数组") {
        if c["id"] == "mood-hearts" {
            c["weight"] = serde_json::json!(33);
        }
    }
    std::fs::write(&path, serde_json::to_string(&v).expect("序列化")).expect("写新行为");
    m.reload_assets();
    m.tick(&mk(16.0), &cfg, &None);
    assert!(m.skin.is_none(), "皮肤仍缺失");
    assert_eq!(
        m.behavior.get().sleep_chance,
        77,
        "皮肤缺失仍须重读 behavior"
    );
    assert_eq!(
        m.typing_emotion.borrow().cooldown_ms,
        42_000.0,
        "皮肤缺失仍须重读 typing_emotion"
    );
    assert_eq!(
        m.actions.weight_for("mood-hearts"),
        Some(33),
        "皮肤缺失仍须重读动作表"
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// 配置来源的资产 id 必须是单段文件名：`../` 或 `..\` 不得逃出资产目录读到根外诱饵文件。
#[test]
fn config_asset_ids_cannot_escape_asset_root() {
    let base = std::env::temp_dir().join(format!("curseen_asset_escape_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let root = base.join("assets_root");
    let outside = base.join("outside");
    std::fs::create_dir_all(root.join("behaviors")).expect("建行为目录");
    std::fs::create_dir_all(root.join("skins")).expect("建皮肤目录");
    std::fs::create_dir_all(&outside).expect("建根外目录");

    // root/behaviors/../../outside/escape.json 与 root/skins/../../outside/escape.png
    // 都会落到 base/outside/escape.*：若未收口就能读到这两份真实诱饵。
    let mut bait: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("assets/Keyboard/behaviors/default.json"),
        )
        .expect("读随包行为"),
    )
    .expect("合法 JSON");
    bait["sleep"]["chance"] = serde_json::json!(77);
    bait["typing_emotion"]["cooldown_ms"] = serde_json::json!(42_000.0);
    for c in bait["actions"].as_array_mut().expect("actions 数组") {
        if c["id"] == "mood-hearts" {
            c["weight"] = serde_json::json!(33);
        }
    }
    std::fs::write(outside.join("escape.json"), serde_json::to_string(&bait).unwrap())
        .expect("写根外行为诱饵");
    std::fs::copy(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("assets/Keyboard/skins/twintri.png"),
        outside.join("escape.png"),
    )
    .expect("写根外皮肤诱饵");

    let mut cfg = enabled_config();
    cfg.keyboard_pet.behavior = "../../outside/escape".into();
    let mk = |ms: f64| Tick {
        raw_ms: ms as f32,
        smooth_ms: ms as f32,
        dt_ms: 16.0,
        elapsed_ms: ms,
    };
    let mut m = KeyboardPetModule::new(&cfg);
    m.set_screen(ScreenRect::new(0, 0, 1000, 800));
    m.set_behavior_root(Some(root.clone()));
    m.tick(&mk(0.0), &cfg, &None);
    assert_eq!(
        m.behavior.get().sleep_chance,
        12,
        "配置 ../../outside/escape 不得读到根外 behavior"
    );
    assert_eq!(m.typing_emotion.borrow().cooldown_ms, 10_000.0);
    assert_eq!(
        m.actions.weight_for("mood-hearts"),
        None,
        "不得读到根外动作表的权重 33"
    );

    assert_eq!(
        behavior::load(&root, "..\\..\\outside\\escape").sleep_chance,
        12,
        "反斜杠穿越也必须按默认处理"
    );
    assert!(actions::load(&root, "../../outside/escape").is_empty());
    assert_eq!(
        behavior::load_typing_emotion(&root, "..\\..\\outside\\escape").cooldown_ms,
        10_000.0
    );
    let ids = modular::SkinIds {
        skin: "../../outside/escape",
        layout: "game",
        hue: 0.0,
        style: keyboard::KeyboardPetStyle::builtin(),
        compact: false,
        key_size: 24.0,
    };
    assert!(
        matches!(modular::load(&root, &ids), Ok(None)),
        "皮肤加载不得拼出根外 PNG"
    );
    let _ = std::fs::remove_dir_all(&base);
}

/// 白名单不得追溯否定正常资产名：中文/空格/连字符/下划线、随包默认仍照常加载。
#[test]
fn normal_asset_ids_still_load_after_whitelist() {
    let root = std::env::temp_dir().join(format!("curseen_asset_ok_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("behaviors")).expect("建行为目录");
    std::fs::write(
        root.join("behaviors/我的 方案.json"),
        r#"{"wander":{"range_px":123},"actions":[
            {"id":"a1","trigger":"idle","weight":10,"op":"attack"}]}"#,
    )
    .expect("写中文/空格方案");
    assert_eq!(behavior::load(&root, "我的 方案").wander_range, 123.0);
    assert_eq!(actions::load(&root, "我的 方案").len(), 1);
    assert_eq!(behavior::load(&root, "").wander_range, 90.0, "空串仍回落默认");

    let shipped = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/Keyboard");
    assert_eq!(behavior::load(&shipped, "default").sleep_chance, 12);
    assert_eq!(
        actions::load(&shipped, "").len(),
        27,
        "随包 default 动作表仍照常加载"
    );
    for ok in ["twintri", "map-ddnet", "P_Panda_OneTwo", "我的 方案", "my pet-1"] {
        assert!(
            actions::readable_asset_id(ok),
            "合法资产名不应被白名单拒绝：{ok}"
        );
    }
    for bad in ["../escape", "..\\escape", "a/b", "C:evil", "a<b", ""] {
        assert!(
            !actions::readable_asset_id(bad),
            "路径穿越/非法名必须拒绝：{bad}"
        );
    }
    assert_eq!(
        KeyboardPetModule::sheet_path(&root, "weapons", ""),
        Some(root.join("weapons/default.png")),
        "空串图集 id 仍回落 default"
    );
    assert_eq!(
        KeyboardPetModule::sheet_path(&root, "weapons", "my pet-1"),
        Some(root.join("weapons/my pet-1.png"))
    );
    assert!(
        KeyboardPetModule::sheet_path(&root, "weapons", "../../outside/escape").is_none()
            && KeyboardPetModule::sheet_path(&root, "emotes", "..\\..\\outside\\escape").is_none()
            && KeyboardPetModule::sheet_path(&root, "particles", "../escape").is_none(),
        "三类图集入口都必须拒绝路径穿越"
    );
    let _ = std::fs::remove_dir_all(&root);
}
