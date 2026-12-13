//! `PanelModel` 单测（前半）：roundtrip、改动检测、各页控件与 `Config` 的对应关系。
//!
//! 与 `tests_more.rs` 共享助手（`use super::tests::*`），两者合计覆盖全部控件。
//!
//! ★ `use super::*` 上的 `#[allow(unused_imports)]`：lint 报 unused 与编译事实矛盾
//! （删掉后 171 处不可解析，疑与 `tests_more` 的 glob 链有关），以编译为准就地豁免并留证。
#[allow(unused_imports)]
use super::*;

/// ★ 刷新 = **重扫目录 + 换掉卡片表**，而且
/// ① 刚放进目录的脚本能出现（这是按钮存在的理由）；
/// ② 配置一字不动（"正在跑"的实例表还在）；
/// ③ 新卡片按配置现值初始化（已经打开的开关刷新后仍然是开的）。
///
/// 用临时目录而不是 `assets/lua`：判据要能证明"扫描的是**传进来那个目录**"——
/// 拿真资产测的话，即使实现忽略参数、只会扫出厂目录，这一格也会绿。
#[test]
pub(crate) fn reload_lua_cards_picks_up_new_scripts_without_touching_config() {
    let root = std::env::temp_dir().join(format!("curseen_refresh_{}", std::process::id()));
    let scripts = root.join("scripts");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&scripts).unwrap();
    std::fs::write(
        scripts.join("demo.lua"),
        "name = \"演示\"
role = \"image\"
menu = \"演示\"
function run(ctx) return \"ok\" end
",
    )
    .unwrap();

    let mut cfg = crate::core::config::Config::default();
    // 一个"正在跑"的复合实例：刷新不许把它从配置里抹掉。
    cfg.lua_ext.composite_active = vec!["scripts/running_now".to_string()];
    // 已经勾开的 image 脚本：刷新后新卡片的开关必须还是开的（按现值初始化）。
    cfg.lua_ext.image_active = vec!["scripts/demo".to_string()];

    let m = PanelModel::from_config(&cfg);
    let before_running = cfg.lua_ext.composite_active.clone();

    let n = m.reload_lua_cards(&cfg, &root);
    assert_eq!(n, 1, "临时目录里只有一个脚本");
    let cards = m.lua_ext_cards.get();
    let demo = cards
        .iter()
        .find(|c| c.id == "scripts/demo")
        .expect("刷新后应出现刚放进目录的脚本");
    assert!(demo.is_script_card(), "scripts/ 下的脚本应出卡");
    assert!(demo.toggle.get(), "开关初值必须按配置现值来（不是恒关）");

    std::fs::write(
        scripts.join("second.lua"),
        "name = \"第二个\"
function run(ctx) return \"ok\" end
",
    )
    .unwrap();
    assert_eq!(m.reload_lua_cards(&cfg, &root), 2);

    assert_eq!(
        cfg.lua_ext.composite_active, before_running,
        "刷新不许改运行列表"
    );
    assert_eq!(cfg.lua_ext.image_active, vec!["scripts/demo".to_string()]);

    // ★★ 审查修：设置页那列镜像行绑的是**面板打开时**的旧卡片信号。
    // 刷新必须**沿用旧实例**（外形没变时），否则那些行绑到孤儿信号上——
    // 拨开关看着有反应、`apply_to` 却读不到。
    let demo_old = m
        .lua_ext_cards
        .get()
        .iter()
        .find(|c| c.id == "scripts/demo")
        .cloned()
        .expect("刷新后应有 demo 卡");
    m.reload_lua_cards(&cfg, &root);
    demo_old.toggle.set(false); // 模拟"另一页的镜像行拨了一下"
    let demo_now = m
        .lua_ext_cards
        .get()
        .into_iter()
        .find(|c| c.id == "scripts/demo")
        .expect("demo 卡还在");
    assert!(
        !demo_now.toggle.get(),
        "外形没变时必须复用旧卡片实例，否则旧句柄（镜像行）写不进当前卡片"
    );

    // 形状变了（schema 多一格）⇒ 不复用：卡片要重建，新参数才出得来。
    std::fs::write(
        scripts.join("demo.lua"),
        "name = \"演示\"
role = \"image\"
menu = \"演示\"
         function schema() return { { key = \"extra\", label = \"多一格\", type = \"bool\", default = true } } end
         function run(ctx) return \"ok\" end
",
    )
    .unwrap();
    m.reload_lua_cards(&cfg, &root);
    let demo_new = m
        .lua_ext_cards
        .get()
        .into_iter()
        .find(|c| c.id == "scripts/demo")
        .expect("demo 卡还在");
    assert_eq!(
        demo_new.params.get().len(),
        1,
        "schema 变了必须重建卡片（新参数要出现）"
    );
    let before = demo_new.toggle.get();
    demo_old.toggle.set(!before); // 旧句柄拨到反相
    assert_eq!(
        demo_new.toggle.get(),
        before,
        "形状变过之后旧句柄就该失效（这是刻意接受的代价：镜像行要重开面板才恢复）"
    );

    let _ = std::fs::remove_dir_all(&root);
}

/// ★ 快捷键**互斥**（用户口径）：一把键只能挂一个功能，后配的赢。
///
/// 不互斥时同一组合挂两个功能，谁生效取决于各处的匹配顺序（书写表 / 动作分支），
/// 用户看到的是"配了却没反应"，而两份配置看起来都对。
#[test]
pub(crate) fn a_newly_captured_hotkey_vacates_its_previous_owner() {
    let m = PanelModel::from_config(&Config::default());
    m.set_hotkey_exclusive(HotkeyField::Record, "F3".to_string());
    let cleared = m.set_hotkey_exclusive(HotkeyField::Timer, "F3".to_string());

    assert_eq!(
        m.hotkey_signal(HotkeyField::Record).get(),
        "",
        "旧占用者必须被清空（留空即停用，框里显示「（空）」）"
    );
    assert_eq!(m.hotkey_signal(HotkeyField::Timer).get(), "F3");
    assert_eq!(cleared.len(), 1, "应报告被回收的那一个");
}

/// ★ 裸键分类：只有标注态工具键允许裸键，其余全部是全局语义。
///
/// 分辨力在两端：`Pen1`/`Mosaic`（出厂裸 `1`/`0`）必须放行——出厂键位若被拒，
/// 捕获校验会把用户重配的工具键也挡掉；`Screen`/`Panel` 必须拒——这两把从 park
/// 态就能按（toggle / 呼出面板），裸 `S` 会在打字时疯狂触发。两把 toggle（Screen /
/// White）虽在标注热键表里，但它们标注没开也要生效，属于全局语义，与工具键分家。
#[test]
pub(crate) fn bare_keys_are_only_allowed_for_annotation_tool_fields() {
    // 工具键：裸键合法（出厂键位就是这么发的）。
    for f in [
        HotkeyField::Pen1,
        HotkeyField::Pen2,
        HotkeyField::Pen3,
        HotkeyField::Line,
        HotkeyField::Arrow,
        HotkeyField::Rect,
        HotkeyField::Ellipse,
        HotkeyField::Text,
        HotkeyField::Stamp,
        HotkeyField::Mosaic,
        HotkeyField::Eraser,
    ] {
        assert!(
            f.allows_bare_key(),
            "{f:?} 是标注态工具键，必须允许裸键（出厂默认 1..9/0）"
        );
    }
    // 两把 toggle + 全部全局动作键：裸键一律拒绝。
    for f in [
        HotkeyField::Screen,
        HotkeyField::White,
        HotkeyField::Shot,
        HotkeyField::ShotPin,
        HotkeyField::PinClip,
        HotkeyField::ShotScroll,
        HotkeyField::ShotScrollWide,
        HotkeyField::Record,
        HotkeyField::Gif,
        HotkeyField::Trim,
        HotkeyField::RecordRegion,
        HotkeyField::RecordTrim,
        HotkeyField::RecordAudio,
        HotkeyField::Timer,
        HotkeyField::FullscreenZoom,
        HotkeyField::PipToggle,
        HotkeyField::Sticky,
        HotkeyField::Clipboard,
        HotkeyField::Panel,
    ] {
        assert!(
            !f.allows_bare_key(),
            "{f:?} 是全局语义，裸键会在打字时误触发，必须拒绝"
        );
    }
}

/// 冲突判定走**归一化**后的串：换个写法（顺序 / 大小写 / 空白）也躲不过互斥。
#[test]
pub(crate) fn hotkey_exclusion_compares_normalized_forms() {
    let m = PanelModel::from_config(&Config::default());
    m.set_hotkey_exclusive(HotkeyField::Gif, "Ctrl+Shift+D".to_string());
    let cleared = m.set_hotkey_exclusive(HotkeyField::Clipboard, "shift + ctrl + d".to_string());

    assert_eq!(
        cleared.len(),
        1,
        "`Ctrl+Shift+D` 与 `shift + ctrl + d` 是同一把键"
    );
    assert_eq!(m.hotkey_signal(HotkeyField::Gif).get(), "");
}

/// 置空**不参与**互斥：否则"空 == 空"会把别人的快捷键一起清掉
/// （点框清空自己 = 捕获流程的第一步，天天发生）。
#[test]
pub(crate) fn clearing_a_hotkey_never_vacates_others() {
    let m = PanelModel::from_config(&Config::default());
    m.set_hotkey_exclusive(HotkeyField::Sticky, "Alt+S".to_string());
    m.set_hotkey_exclusive(HotkeyField::Panel, String::new());

    assert_eq!(
        m.hotkey_signal(HotkeyField::Sticky).get(),
        "Alt+S",
        "清空自己不该牵连别人"
    );
}

/// 秒类参数（step 0.2）：滑块拖出来的连续值必须吸附到 0.2 的网格上，
/// 并且**回写滑块**——读数与落盘值必须同源，不能"显示 1.37、按 1.4 生效"。
#[test]
pub(crate) fn float_params_snap_to_the_schema_step() {
    // 量纲 0.2–5.0 秒、步长 0.2：min=0.2 起算的网格是 0.2/0.4/0.6…
    assert_eq!(decimals_for_step(0.2), 1, "0.2 秒档显示 1 位小数");
    assert_eq!(decimals_for_step(0.01), 2);
    assert_eq!(decimals_for_step(5.0), 0);

    let q = |v: f32| quantize(v, 0.2, 5.0, 0.2, decimals_for_step(0.2));
    assert!(
        (q(1.37) - 1.4).abs() < 1e-4,
        "1.37 应吸附到 1.4，实际 {}",
        q(1.37)
    );
    assert!(
        (q(1.29) - 1.2).abs() < 1e-4,
        "1.29 应吸附到 1.2，实际 {}",
        q(1.29)
    );
    assert!(
        (q(3.0) - 3.0).abs() < 1e-4,
        "已在网格上的值不动：{}",
        q(3.0)
    );
    // 越界钳回量程，且仍落在网格上。
    assert!(
        (q(9.0) - 5.0).abs() < 1e-4,
        "超上限钳到 5.0，实际 {}",
        q(9.0)
    );
    assert!(
        (q(-3.0) - 0.2).abs() < 1e-4,
        "低于下限钳到 0.2，实际 {}",
        q(-3.0)
    );

    // 落盘值 + 回写：把滑块摆到"两档之间"，apply_to 之后滑块自己也该归到那一档。
    let sig = signal(0.0_f32);
    sig.set(v2s(1.37, 0.2, 5.0));
    let text = signal("1.4".to_string());
    let stored = HashMap::new();
    let cell = EffectParamCell::Float {
        key: "k".into(),
        label: "k".into(),
        sig,
        text,
        min: 0.2,
        max: 5.0,
        step: 0.2,
        decimals: 1,
        init: json!(1.4),
    };
    let q = float_param_sync(&stored, "k", &cell, &sig, &text, 0.2, 5.0, 0.2, 1);
    assert!((q - 1.4).abs() < 1e-4, "落盘值必须是吸附后的 1.4，实际 {q}");
    let back = s2v(sig.get(), 0.2, 5.0);
    assert!(
        (back - 1.4).abs() < 1e-3,
        "滑块读数必须同步到 1.4，实际 {back}"
    );
}

/// 脚本参数输入框：Float/Int 单元的文本第二入口四条路 + 收敛。
/// 对账规则与面板固定参数同款（谁与基准偏离谁赢），见 `float_param_sync`。
#[test]
pub(crate) fn script_param_text_box_and_slider_stay_in_sync() {
    let sig = signal(v2s(2.0, 0.2, 5.0));
    let text = signal("2.0".to_string());
    let mut stored = HashMap::new();
    let make_cell = |init: Value| EffectParamCell::Float {
        key: "k".into(),
        label: "k".into(),
        sig,
        text,
        min: 0.2,
        max: 5.0,
        step: 0.2,
        decimals: 1,
        init,
    };
    let cell = make_cell(json!(2.0));

    // ① referee 必须取**配置现值**（stored 里有键就压过 schema 默认 initial=2.0）：
    // 滑条/文本都与 stored=3.0 一致 → 值 3.0，且不产生任何回写。
    stored.insert("k".to_string(), json!(3.0));
    sig.set(v2s(3.0, 0.2, 5.0));
    text.set("3.0".to_string());
    let q = float_param_sync(&stored, "k", &cell, &sig, &text, 0.2, 5.0, 0.2, 1);
    assert!(
        (q - 3.0).abs() < 1e-4,
        "referee 必须取配置现值 3.0，实际 {q}"
    );
    assert!(
        (s2v(sig.get(), 0.2, 5.0) - 3.0).abs() < 1e-3,
        "一致态不得动滑条"
    );

    // ② 文本赢：滑条在基准上、文本改成合法新值 → 值跟文本，滑条跳过去。
    text.set("4.6".to_string());
    let q = float_param_sync(&stored, "k", &cell, &sig, &text, 0.2, 5.0, 0.2, 1);
    assert!((q - 4.6).abs() < 1e-4, "文本赢：值应为 4.6，实际 {q}");
    assert!(
        (s2v(sig.get(), 0.2, 5.0) - 4.6).abs() < 1e-3,
        "滑条必须跟上输入框"
    );
    assert_eq!(text.get(), "4.6", "文本赢时不得回写文本");
    // 真实流程里 `apply_param_value` 会随后把 4.6 落进 stored——模拟之。
    stored.insert("k".to_string(), json!(4.6));

    // ③ 滑条赢：滑条拖离基准 → 值跟滑条，文本回写成新值。
    sig.set(v2s(1.0, 0.2, 5.0));
    let q = float_param_sync(&stored, "k", &cell, &sig, &text, 0.2, 5.0, 0.2, 1);
    assert!((q - 1.0).abs() < 1e-4, "滑条赢：值应为 1.0，实际 {q}");
    assert_eq!(text.get(), "1.0", "滑条赢时文本必须回写");
    // 同上：模拟 apply_param_value 落盘（新值 ≠ initial 才会写，这里会写）。
    stored.insert("k".to_string(), json!(1.0));

    // ④ 中间态（基准已同步后）：空串不动值、不回写；前导零原样保留。
    text.set(String::new());
    let q = float_param_sync(&stored, "k", &cell, &sig, &text, 0.2, 5.0, 0.2, 1);
    assert!((q - 1.0).abs() < 1e-4, "空串是打字中间态：值跟滑条");
    assert_eq!(text.get(), "", "空串不得被回写打架");
    text.set("03.0".to_string());
    let q = float_param_sync(&stored, "k", &cell, &sig, &text, 0.2, 5.0, 0.2, 1);
    assert!((q - 3.0).abs() < 1e-4, "前导零解析为 3.0（越界钳制内）");
    assert_eq!(text.get(), "03.0", "前导零原样保留，不打断输入");
}

/// 「自动清理」下拉：下标 ↔ 天数双向对账 + 同值不落盘。
#[test]
pub(crate) fn temp_cleanup_dropdown_writes_back_days() {
    let mut cfg = crate::core::config::Config::default();
    let m = PanelModel::from_config(&cfg);
    assert_eq!(m.temp_cleanup.get(), 0, "出厂默认 = 永不（0 天）");

    // 选「7天之前」→ 写回 7。
    m.temp_cleanup.set(1);
    assert!(m.apply_to(&mut cfg), "换了档位应报改动");
    assert_eq!(cfg.general.temp_cleanup_days, 7);

    // 回读：7 天 → 下标 1；再 apply 同值不该报改动（无伪落盘）。
    let m2 = PanelModel::from_config(&cfg);
    assert_eq!(m2.temp_cleanup.get(), 1);
    assert!(!m2.apply_to(&mut cfg), "同值不应产生改动");
    assert_eq!(cfg.general.temp_cleanup_days, 7);

    // 回「永不」→ 0。
    m2.temp_cleanup.set(0);
    assert!(m2.apply_to(&mut cfg));
    assert_eq!(cfg.general.temp_cleanup_days, 0);
}

/// 「系统 > 管理员权限启动」勾选 → 落 `general.admin_launch`；回读再 apply 同值
/// 不报改动（无伪落盘）——与自动清理同一套对账纪律。
#[test]
pub(crate) fn admin_launch_toggle_writes_back_and_is_stable() {
    // 出厂默认不勾。
    let mut cfg = Config::default();
    assert!(!cfg.general.admin_launch, "出厂默认必须是普通权限启动");
    let m = PanelModel::from_config(&cfg);
    assert!(!m.admin_launch.get());
    assert!(!m.apply_to(&mut cfg), "出厂值未动不应产生改动");

    // 勾选 → 落盘 true。
    m.admin_launch.set(true);
    assert!(m.apply_to(&mut cfg), "勾选应报改动");
    assert!(cfg.general.admin_launch);

    // 回读 + 同值不伪落盘。
    let m2 = PanelModel::from_config(&cfg);
    assert!(m2.admin_launch.get());
    assert!(!m2.apply_to(&mut cfg), "同值不应产生改动");

    // 取消勾选 → 落回 false（下次启动恢复普通权限）。
    m2.admin_launch.set(false);
    assert!(m2.apply_to(&mut cfg));
    assert!(!cfg.general.admin_launch);
}

/// 「取消勾选 → 再勾选」必须落得回去（真 bug）。
///
/// 旧判据 `new_val == initial → 跳过` 会让第二步永久失效：配置里留下 `show_fine=false`
/// 就再也回不来（关掉悬浮标重开也一样，因为读的就是这份配置）。用户报的
/// "细分刻度取消再勾选不出现、关了重开也没有"，根因就这一行。
#[test]
pub(crate) fn hover_bool_toggled_off_then_on_writes_back() {
    // 出厂：`show_fine` 默认 true，配置里还没有这个键。
    let mut cell = EffectParamCell::Bool {
        key: "show_fine".to_string(),
        label: "细分刻度".to_string(),
        sig: signal(true),
        init: json!(true),
    };
    let mut stored: HashMap<String, Value> = HashMap::new();

    // ① 什么都不动：不落盘（脚本侧有同值默认）。
    assert!(
        !apply_param_value(&mut stored, &cell, json!(true), "show_fine"),
        "没动过不该产生落盘"
    );
    assert!(stored.is_empty());

    // ② 取消勾选 → 落盘 false。
    cell = EffectParamCell::Bool {
        key: "show_fine".to_string(),
        label: "细分刻度".to_string(),
        sig: signal(false),
        init: json!(true),
    };
    assert!(apply_param_value(
        &mut stored,
        &cell,
        json!(false),
        "show_fine"
    ));
    assert_eq!(stored.get("show_fine"), Some(&json!(false)));

    // ③ ★ 再勾回来：值回到了 `initial`，但配置里现在是 false —— 必须把 true
    // **写回配置**。绝不能摘键交回脚本默认：initial 可能来自配置现值而非默认，
    // 摘键会让脚本悄悄跳回默认值（"取消勾选没反应"的真凶，二版）。
    cell = EffectParamCell::Bool {
        key: "show_fine".to_string(),
        label: "细分刻度".to_string(),
        sig: signal(true),
        init: json!(true),
    };
    assert!(
        apply_param_value(&mut stored, &cell, json!(true), "show_fine"),
        "勾回来必须产生一次配置改动（写回 true），否则配置永久停在 false"
    );
    assert_eq!(
        stored.get("show_fine"),
        Some(&json!(true)),
        "必须显式写回 true，不能摘键"
    );

    // ④ 再取消一次：仍然要能落盘 false。
    cell = EffectParamCell::Bool {
        key: "show_fine".to_string(),
        label: "细分刻度".to_string(),
        sig: signal(false),
        init: json!(true),
    };
    assert!(apply_param_value(
        &mut stored,
        &cell,
        json!(false),
        "show_fine"
    ));
    assert_eq!(stored.get("show_fine"), Some(&json!(false)));

    // ⑤ "没动过不落盘"的承诺只对"配置无键"成立：配置已有键且与面板一致时
    // 对账结果就是"已一致"，同样零改动（不能为它摘键、也不能反复写）。
    cell = EffectParamCell::Bool {
        key: "show_fine".to_string(),
        label: "细分刻度".to_string(),
        sig: signal(false),
        init: json!(false), // 初值来自配置现值（面板重建后的形态）
    };
    assert!(
        !apply_param_value(&mut stored, &cell, json!(false), "show_fine"),
        "配置已是 false 且没动过 → 零改动"
    );
}

/// 颜色参数的位数由脚本声明的 `alpha` 决定，且与 `hex_to_color` 严格互逆
/// （互逆不成立 = 打开面板什么都不动也被判成"改过"，每帧反复落盘）。
#[test]
pub(crate) fn color_cell_hex_width_follows_alpha_flag() {
    let c = Color::rgba(0x00, 0xE5, 0xCC, 0x80);
    assert_eq!(fmt_color(c, false), "#00E5CC", "不带 alpha → 6 位");
    assert_eq!(fmt_color(c, true), "#00E5CC80", "带 alpha → 8 位 #RRGGBBAA");

    // 互逆：8 位串解析回来必须还是同一个颜色（含 alpha）。
    let back = hex_to_color(&fmt_color(c, true));
    assert_eq!((back.r, back.g, back.b, back.a), (0x00, 0xE5, 0xCC, 0x80));
    // 6 位串解析回来 alpha 恒为不透明。
    let back6 = hex_to_color(&fmt_color(c, false));
    assert_eq!(back6.a, 255);
}

/// ★★ 真实链路回归：配置 `show_fine=false` → 打开面板 → 勾选 → `apply_to` →
/// 配置必须变 true；反向同理。用**真 `PanelModel`** 而不是裸 helper——
/// 这条链上任何一环断了（初值读取、信号共享、落盘判据）它都会红。
/// 用户报"细分刻度取消再勾选不出现"，就要靠它保证面板层永不再断。
#[test]
pub(crate) fn hover_show_fine_toggles_roundtrip_through_the_real_panel() {
    // 用户取消过细分刻度后的真实配置状态。
    let mut cfg = Config::default();
    cfg.trail.hover_enabled = true;
    cfg.trail.hover_type = "ruler".to_string();
    cfg.trail
        .hover_params
        .entry("ruler".to_string())
        .or_default()
        .insert("show_fine".to_string(), json!(false));

    // 打开面板：真实构建路径。
    let m = PanelModel::from_config(&cfg);
    let cell = m
        .hover_params
        .get()
        .into_iter()
        .find(|c| c.key() == "show_fine")
        .expect("悬浮标标尺面板必须有细分刻度单元格");
    let EffectParamCell::Bool { sig, init, .. } = cell else {
        panic!("show_fine 应是 Bool 单元格");
    };
    assert_eq!(init, json!(false), "初值必须是配置现值 false");
    assert!(!sig.get(), "复选框应显示未勾选");

    // 勾上 → sync_panel 每 250ms 的真实落盘路径。
    sig.set(true);
    let mut back = cfg.clone();
    assert!(m.apply_to(&mut back), "勾选细分刻度必须产生一次配置改动");
    assert_eq!(
        back.trail.hover_params["ruler"]["show_fine"],
        json!(true),
        "勾选必须写进配置"
    );

    // 再取消 → 必须写回 false（不能停在 true）。
    sig.set(false);
    let mut back = back.clone();
    assert!(m.apply_to(&mut back), "取消勾选必须产生一次配置改动");
    assert_eq!(
        back.trail.hover_params["ruler"]["show_fine"],
        json!(false),
        "取消必须写回 false"
    );

    // 再勾回来（用户报的第三步）：到这一步配置已经是 false，最怕"判成没动过"。
    sig.set(true);
    let mut back = back.clone();
    assert!(
        m.apply_to(&mut back),
        "再勾选必须产生一次配置改动（修复的正是这一步）"
    );
    assert_eq!(back.trail.hover_params["ruler"]["show_fine"], json!(true),);
}

/// ★ 换脚本即刷新（用户口径）：配置只记录**当前选中脚本**及其参数。
///
/// 三个断言面：
/// 1. 切走 → 旧脚本的参数条目**整条删除**（含老版本残留的带前缀键）；
/// 2. 新脚本没动过参数 → 不落盘（schema 默认接管）；
/// 3. 切回来 → **不复活**旧调参，单元初值即 schema 默认。
#[test]
pub(crate) fn hover_switch_drops_previous_script_params_and_starts_fresh() {
    let mut cfg = Config::default();
    cfg.trail.hover_type = "solid".to_string();
    cfg.trail
        .hover_params
        .entry("solid".to_string())
        .or_default()
        .insert("color".to_string(), json!("#00FF0080"));
    // 老版本残留：带前缀键 + "已删除脚本"的条目，都必须被对账清掉。
    cfg.trail
        .hover_params
        .entry("HoverDot/solid".to_string())
        .or_default()
        .insert("color".to_string(), json!("#12345678"));
    cfg.trail
        .hover_params
        .entry("vanished".to_string())
        .or_default()
        .insert("x".to_string(), json!(1));

    let m = PanelModel::from_config(&cfg);
    // 切到 ruler。
    let ruler = m.hover_catalog.index_of("ruler");
    assert_ne!(ruler, usize::MAX, "测试依赖内置 ruler 脚本在目录里");
    m.hover_type.set(ruler);
    let mut back = cfg.clone();
    assert!(m.apply_to(&mut back), "切换 + 清理必须产生配置改动");
    assert!(
        !back.trail.hover_params.contains_key("solid"),
        "旧脚本的参数必须整条删除"
    );
    assert!(
        !back.trail.hover_params.contains_key("HoverDot/solid")
            && !back.trail.hover_params.contains_key("vanished"),
        "带前缀残留 / 已删除脚本的条目必须清掉"
    );
    assert!(
        !back.trail.hover_params.contains_key("ruler"),
        "新脚本没动过参数不落盘（schema 默认接管）"
    );
    // 新单元必须整批换成 ruler 的 schema（键集合与 schema 一一对应）。
    let mut cell_keys: Vec<String> = m
        .hover_params
        .get()
        .iter()
        .map(|c| c.key().to_string())
        .collect();
    cell_keys.sort();
    let mut schema_keys: Vec<String> = m
        .hover_catalog
        .schema_for("ruler")
        .iter()
        .map(|p| p.key.clone())
        .collect();
    schema_keys.sort();
    assert_eq!(
        cell_keys, schema_keys,
        "切走后参数单元必须整批换成新脚本的 schema"
    );

    // 切回 solid → 不复活旧调参。
    let solid = m.hover_catalog.index_of("solid");
    m.hover_type.set(solid);
    let mut back2 = back.clone();
    assert!(m.apply_to(&mut back2), "切回必须产生改动（清上一任）");
    assert_eq!(
        back2.trail.hover_params.get("solid"),
        None,
        "切回旧脚本不得复活旧调参——每次切换都是刷新"
    );
    let color = m
        .hover_params
        .get()
        .into_iter()
        .find(|c| c.key() == "color")
        .expect("solid 必须有 color 单元");
    assert_eq!(
        *color.initial(),
        json!("#FF000040"),
        "单元初值必须是 schema 默认色"
    );
}

/// ★ 拖尾 extra 同口径：命名空间键只留当前特效的，老配置残留的其它特效键清掉；
/// 非命名空间键不属于任何脚本，保留。
#[test]
pub(crate) fn trail_extra_prunes_keys_of_other_effects() {
    let mut cfg = Config::default();
    cfg.trail
        .trail_settings
        .extra
        .insert("glow.color".to_string(), json!("#123456"));
    cfg.trail
        .trail_settings
        .extra
        .insert("not_namespaced".to_string(), json!(true));

    let m = PanelModel::from_config(&cfg);
    let mut back = cfg.clone();
    assert!(m.apply_to(&mut back), "清理残留必须产生配置改动");
    assert!(
        !back.trail.trail_settings.extra.contains_key("glow.color"),
        "其它特效的命名空间键必须清掉"
    );
    assert_eq!(
        back.trail.trail_settings.extra.get("not_namespaced"),
        Some(&json!(true)),
        "非命名空间键不属于任何脚本，保留"
    );
}

/// ★ 出厂口径的**面板侧**锚点：信号初值必须等于新出厂值。
///
/// `core::config` 里的用例锁的是"配置层"，这条锁的是"用户打开面板第一眼看到的
/// 东西"——两者中间还隔着 `from_config` 那一层翻译（来源下标 / 档位下标 /
/// 每脚本开关），翻译错了配置层再对也没用。
#[test]
pub(crate) fn panel_signals_start_at_the_2026_09_26_factory_defaults() {
    let cfg = Config::default();
    let m = PanelModel::from_config(&cfg);

    // 设个本地别名，避免下面几行被完整路径淹掉（`DEFAULT_MIC_DENOISE` 是唯一方向源的那一处）。
    use crate::core::config::{DEFAULT_MIC_DENOISE, MIC_DENOISE_LABELS};

    // ① 三把录制快捷键：面板上是空的（= 未配键，停用）。
    assert!(m.hk_record.get().is_empty(), "录屏快捷键框出厂应为空");
    assert!(m.hk_gif.get().is_empty(), "GIF 录制快捷键框出厂应为空");
    assert!(m.hk_gif_trim.get().is_empty(), "裁剪快捷键框出厂应为空");
    assert!(
        m.hk_record_region.get().is_empty(),
        "选区录屏快捷键框出厂应为空"
    );
    assert!(
        m.hk_record_trim.get().is_empty(),
        "MP4 裁剪快捷键框出厂应为空"
    );

    // ② 音频两路：**下拉停在第 2 项「默认」**（0=关闭 / 1=默认）。
    assert_eq!(m.rec_mic_source.get(), AUDIO_SRC_DEFAULT);
    assert_eq!(m.rec_speaker_source.get(), AUDIO_SRC_DEFAULT);

    // ③ 降噪档位下标必须指向「中」，且这个下标的标签真是「中」——下标与标签表
    // 错位会让用户以为选了"中"、实际录出来是另一档，且不报错。
    assert_eq!(m.rec_denoise.get(), DEFAULT_MIC_DENOISE);
    assert_eq!(MIC_DENOISE_LABELS[DEFAULT_MIC_DENOISE], "中");

    // ④ 脚本出厂全关：**每一种 role 的开关初值都必须是未勾选**——所有 role 都画开关，
    // composite 的运行开关与 image 的菜单开关都算。
    // （扫不到脚本 = 环境不对，`assets/lua` 没解析到——这时直接红，
    // 而不是悄悄退化成"零张卡、全通过"的假绿。）
    assert!(
        !m.lua_ext_cards.get().is_empty(),
        "脚本卡列表空了——`assets/lua` 没扫到，这条用例会退化成假绿"
    );
    assert!(
        m.lua_ext_cards
            .get()
            .iter()
            .any(|c| c.id == "KeySound/class_sound"),
        "内置音效脚本没扫到，这条用例遍历范围不对"
    );
    for card in m.lua_ext_cards.get() {
        assert!(
            !card.toggle.get(),
            "脚本「{}」（role={}）出厂不应是开着",
            card.id,
            card.role
        );
    }
}

/// 脚本卡的开关按 role 落进**对应**的列表：image → `image_active`、
/// composite → `composite_active`，互不得串（串了就变成"勾了没反应"或"关了还在跑"）。
#[test]
pub(crate) fn script_card_toggles_write_to_the_list_of_their_own_role() {
    // 图片体检 / OCR 迁到 CurSeen-Scripts 后，内置已经没有 image 脚本；这条判据
    // 只关心"开关按 role 落到各自的表"，所以用两枚临时脚本造出 image + composite。
    let dir = std::env::temp_dir().join(format!("curseen_cards_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("scripts")).unwrap();
    std::fs::write(
        dir.join("scripts/demo_image.lua"),
        "role = \"image\"\nname = \"图片演示\"\nmenu = \"图片演示\"\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("scripts/demo_composite.lua"),
        "role = \"composite\"\nname = \"复合演示\"\n",
    )
    .unwrap();
    let cfg = Config::default();
    let m = PanelModel::from_config(&cfg);
    m.lua_ext_cards.set(build_lua_cards(&cfg, &dir));
    let cards = m.lua_ext_cards.get();
    let image_card = cards
        .iter()
        .find(|c| c.role == "image")
        .expect("临时 image 脚本没扫到，这条用例退化成假绿");
    let composite_card = cards
        .iter()
        .find(|c| c.role == "composite")
        .expect("临时 composite 脚本没扫到");

    let mut back = cfg.clone();
    assert!(
        !m.apply_to(&mut back),
        "打开面板原样 diff 回去不应产生任何改动"
    );
    // 勾上 image 卡：只许动 image_active，composite_active 必须原封不动。
    image_card.toggle.set(true);
    assert!(m.apply_to(&mut back));
    assert_eq!(
        back.lua_ext.image_active,
        vec![image_card.id.clone()],
        "image 卡开关只该进 image_active"
    );
    assert!(
        back.lua_ext.composite_active.is_empty(),
        "image 卡开关污染了 composite_active"
    );
    // 再勾上 composite 卡：两列同时有值，各自独立。
    composite_card.toggle.set(true);
    let mut back2 = back.clone();
    assert!(m.apply_to(&mut back2));
    assert_eq!(
        back2.lua_ext.composite_active,
        vec![composite_card.id.clone()]
    );
    assert_eq!(
        back2.lua_ext.image_active, back.lua_ext.image_active,
        "写 composite 不该回头改 image 那一列"
    );
    // 关掉 image 卡：只从 image_active 里摘，composite_active 不受牵连。
    image_card.toggle.set(false);
    let mut back3 = back2.clone();
    assert!(m.apply_to(&mut back3));
    assert!(
        back3.lua_ext.image_active.is_empty(),
        "关掉就该从列表里移除"
    );
    assert_eq!(
        back3.lua_ext.composite_active,
        back2.lua_ext.composite_active
    );
}

/// 打开面板再原样 diff 回去，不应产生任何改动（否则会每帧误报改动、反复落盘）。
/// ★ 击键音效参数：按脚本分段落盘 + 切换重建 + 重启恢复（对齐 hover_params）。
/// ★ 改版：音效选择是脚本参数里的 `file` 浏览按钮（无外部文件夹配置）。
#[test]
pub(crate) fn ksound_params_are_per_script_and_survive_restart() {
    let mut cfg = Config::default();
    cfg.key_sound.enabled = true;
    cfg.key_sound.script = "KeySound/unified_sound".into();
    let m = PanelModel::from_config(&cfg);
    // 统一音效 = 「音效」file 浏览 + 「长按连发出声」bool，共 2 个参数。
    let keys: Vec<String> = m
        .ksound_params
        .get()
        .iter()
        .map(|c| c.key().to_string())
        .collect();
    assert_eq!(
        keys,
        vec!["sound".to_string(), "repeat_sound".to_string()],
        "统一音效应是 file + bool 两个参数：{keys:?}"
    );
    // 关掉「长按连发出声」→ apply_to 只写进统一音效自己的段。
    for c in &m.ksound_params.get() {
        if let EffectParamCell::Bool { sig, .. } = c {
            sig.set(false);
        }
    }
    let mut back = cfg.clone();
    assert!(m.apply_to(&mut back), "改参数应产生配置变更");
    assert_eq!(
        back.key_sound
            .params
            .get("KeySound/unified_sound")
            .and_then(|p| p.get("repeat_sound")),
        Some(&json!(false))
    );
    // 切到分类音效：单元重建为它自己的 schema（5 个音效 + 连发开关，共 6 个，键名不同）。
    let idx = m.ksound_catalog.index_of("KeySound/class_sound");
    m.ksound_script.set(idx);
    let mut back2 = back.clone();
    assert!(m.apply_to(&mut back2), "换脚本应产生配置变更");
    let keys2: Vec<String> = m
        .ksound_params
        .get()
        .iter()
        .map(|c| c.key().to_string())
        .collect();
    assert_eq!(
        keys2.len(),
        6,
        "分类音效应重建出 6 个参数单元（5 类音效 + 连发开关）：{keys2:?}"
    );
    assert!(
        keys2.contains(&"letter_sound".to_string()),
        "切换后应是分类音效自己的参数：{keys2:?}"
    );
    // ★ 五类音效都是 `file` 单元（浏览按钮），初值为空（没挑过 = 落回默认音）。
    let cells2 = m.ksound_params.get();
    let letter = cells2
        .iter()
        .find(|c| c.key() == "letter_sound")
        .expect("分类音效要有字母键音效");
    if let EffectParamCell::File { sig, init, .. } = letter {
        assert_eq!(sig.get(), "", "没挑过时音效应为空");
        assert_eq!(init, &json!(""), "初值也应为空（脚本默认）");
    } else {
        panic!("letter_sound 应是 File 单元（浏览按钮）");
    }
    // 模拟用户挑了一个音（信号直设，等价于浏览按钮回写）→ 落进分类音效自己的段。
    for c in &m.ksound_params.get() {
        if let EffectParamCell::File { sig, .. } = c {
            if c.key() == "letter_sound" {
                sig.set("thock.wav".to_string());
            }
        }
    }
    let mut back3 = back2.clone();
    assert!(m.apply_to(&mut back3), "挑音效应产生配置变更");
    assert_eq!(
        back3.key_sound.params["KeySound/class_sound"]["letter_sound"],
        json!("thock.wav")
    );
    // 重启模拟：用落盘后的配置重建面板——当前脚本已是「分类音效」，参数单元
    // 仍是它自己的 6 项；统一音效段里关掉的连发也随配置保留。
    let m2 = PanelModel::from_config(&back3);
    let keys3: Vec<String> = m2
        .ksound_params
        .get()
        .iter()
        .map(|c| c.key().to_string())
        .collect();
    assert_eq!(
        keys3,
        vec![
            "fn_sound".to_string(),
            "mod_sound".to_string(),
            "symbol_sound".to_string(),
            "digit_sound".to_string(),
            "letter_sound".to_string(),
            "repeat_sound".to_string(),
        ],
        "重启后仍应停在分类音效自己的参数上：{keys3:?}"
    );
    assert_eq!(
        back3.key_sound.params["KeySound/unified_sound"]["repeat_sound"],
        json!(false)
    );
}

#[test]
pub(crate) fn model_no_spurious_change() {
    let cfg = Config::default();
    let m = PanelModel::from_config(&cfg);
    let mut back = cfg.clone();
    assert!(!m.apply_to(&mut back), "未操作控件不该改配置");
    assert_eq!(back, cfg);
}

/// 包卡：`scripts/CursorFX/` 下的平铺 `.lua` 必须聚合成**一张**卡，
/// 下拉项按 id 排序，且出厂不动不写 `pack_selected`。
#[test]
pub(crate) fn cursorfx_pack_is_one_card_with_flat_effects() {
    let cfg = Config::default();
    let m = PanelModel::from_config(&cfg);
    let cards = m.lua_ext_cards.get();
    let card = cards
        .iter()
        .find(|c| c.id == "scripts/CursorFX")
        .expect("应扫描到 CursorFX 包卡");
    let sel = card.selector.as_ref().expect("包卡应有下拉选择器");
    let names = sel.names.get();
    assert_eq!(names.len(), 42, "CursorFX 应有 42 个子脚本");
    let effect_names = sel
        .effects
        .borrow()
        .iter()
        .map(|e| e.name.clone())
        .collect::<Vec<_>>();
    for expected in ["fire", "ring", "ripple", "bubbles", "stars"] {
        assert!(
            effect_names.iter().any(|n| n == expected),
            "缺少 {expected}"
        );
    }
    assert!(names.iter().any(|n| n == "bubbles (拖尾)"));
    assert!(names.iter().any(|n| n == "bubbles (点击)"));
    assert_eq!(
        sel.effects
            .borrow()
            .get(sel.selected.get())
            .map(|e| e.name.as_str()),
        Some("fire"),
        "pack.json.default 应选中 fire"
    );
    assert!(sel.default_id.ends_with("/fire"));
    assert!(!card.toggle.get(), "包卡应关闭");
    assert!(
        card.params.get().len() >= 3,
        "默认子脚本 fire 的四项参数应已生成"
    );
    assert!(
        !m.lua_ext_cards
            .get()
            .iter()
            .any(|c| c.id.starts_with("scripts/CursorFX/")),
        "包内子脚本不得各自成卡"
    );
    let mut back = cfg.clone();
    assert!(!m.apply_to(&mut back), "包卡首次出现不应写 pack_selected");
    assert_eq!(back, cfg);
}

/// MouseEffects 包卡：33 个子脚本聚合为一张卡，默认项是 pack.json 的 aurora，
/// 子脚本不得各自成卡。
#[test]
pub(crate) fn mouseeffects_pack_is_one_card_with_flat_effects() {
    let cfg = Config::default();
    let m = PanelModel::from_config(&cfg);
    let cards = m.lua_ext_cards.get();
    let card = cards
        .iter()
        .find(|c| c.id == "scripts/MouseEffects")
        .expect("应扫描到 MouseEffects 包卡");
    let sel = card.selector.as_ref().expect("包卡应有下拉选择器");
    let names = sel.names.get();
    assert_eq!(names.len(), 33, "MouseEffects 应有 33 个子脚本");
    let effect_names = sel
        .effects
        .borrow()
        .iter()
        .map(|e| e.name.clone())
        .collect::<Vec<_>>();
    for expected in ["Aurora", "Firework", "Zoom", "Tesla", "Nebula"] {
        assert!(
            effect_names.iter().any(|n| n == expected),
            "缺少 {expected}"
        );
    }
    assert_eq!(
        sel.effects
            .borrow()
            .get(sel.selected.get())
            .map(|e| e.name.as_str()),
        Some("Aurora"),
        "pack.json.default 应选中 aurora"
    );
    assert!(sel.default_id.ends_with("/aurora"));
    assert!(!card.toggle.get(), "包卡应关闭");
    assert!(
        !m.lua_ext_cards
            .get()
            .iter()
            .any(|c| c.id.starts_with("scripts/MouseEffects/")),
        "包内子脚本不得各自成卡"
    );
}

/// `single: true` 的工具包（OCR/条码/图片体检）只出一个普通脚本卡，不摆一项的下拉；
/// 普通多脚本包仍聚合成包卡。
#[test]
pub(crate) fn single_pack_renders_a_plain_card_and_multi_pack_still_aggregates() {
    let root = std::env::temp_dir().join(format!("curseen_single_{}", std::process::id()));
    let scripts = root.join("scripts");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(scripts.join("Tool")).unwrap();
    std::fs::create_dir_all(scripts.join("Pack")).unwrap();
    std::fs::write(
        scripts.join("Tool/pack.json"),
        r#"{"id":"Tool","name":"工具","version":"1.0.0","category":"text","single":true}"#,
    )
    .unwrap();
    std::fs::write(
        scripts.join("Tool/tool.lua"),
        "name = \"工具\"
category = \"text\"
role = \"image\"
function run(ctx) return \"ok\" end
",
    )
    .unwrap();
    std::fs::write(
        scripts.join("Pack/pack.json"),
        r#"{"id":"Pack","name":"包","version":"1.0.0","default":"one"}"#,
    )
    .unwrap();
    for name in ["one", "two"] {
        std::fs::write(
            scripts.join(format!("Pack/{name}.lua")),
            format!(
                "name = \"{name}\"
kind = \"trail\"
function run(ctx) return \"ok\" end
"
            ),
        )
        .unwrap();
    }

    let cards = build_lua_cards(&crate::core::config::Config::default(), &root);
    let tool = cards
        .iter()
        .find(|c| c.id == "scripts/Tool/tool")
        .expect("single 包应出普通脚本卡");
    assert!(tool.selector.is_none(), "普通卡不许带包下拉");
    assert_eq!(tool.category, "text");
    assert!(
        !cards.iter().any(|c| c.id == "scripts/Tool"),
        "single 包不许再出包卡"
    );
    let pack = cards
        .iter()
        .find(|c| c.id == "scripts/Pack")
        .expect("多脚本包仍应聚合");
    assert_eq!(
        pack.selector
            .as_ref()
            .expect("多脚本包应有下拉")
            .names
            .get()
            .len(),
        2
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// 包卡下拉切换 / 开关必须落到“当前子脚本 id”的 `composite_active`，
/// 而不是包 id；回到出厂默认项时 `pack_selected` 要清空。
#[test]
pub(crate) fn cursorfx_pack_switch_and_toggle_drive_composite_active() {
    let mut cfg = Config::default();
    cfg.lua_ext.params.insert(
        "scripts/CursorFX/ring".to_string(),
        HashMap::from([("size".to_string(), json!(60))]),
    );
    cfg.lua_ext.params.insert(
        "scripts/CursorFX/fire".to_string(),
        HashMap::from([("rate".to_string(), json!(3.0))]),
    );
    let m = PanelModel::from_config(&cfg);
    let cards = m.lua_ext_cards.get();
    let card = cards
        .iter()
        .find(|c| c.id == "scripts/CursorFX")
        .expect("应扫描到 CursorFX 包卡");
    let sel = card.selector.as_ref().expect("包卡应有下拉选择器");
    let ring_idx = sel
        .effects
        .borrow()
        .iter()
        .position(|e| e.name == "ring")
        .expect("缺少 ring");
    let fire_idx = sel
        .effects
        .borrow()
        .iter()
        .position(|e| e.name == "fire")
        .expect("缺少 fire");

    sel.selected.set(ring_idx);
    let mut back = cfg.clone();
    assert!(m.apply_to(&mut back), "切换子脚本应写配置");
    assert_eq!(
        back.lua_ext.pack_selected.get("scripts/CursorFX"),
        Some(&"scripts/CursorFX/ring".to_string())
    );
    assert!(
        back.lua_ext.composite_active.is_empty(),
        "包卡开关仍关着，不应启动"
    );
    assert!(
        !back.lua_ext.params.contains_key("scripts/CursorFX/ring")
            && !back.lua_ext.params.contains_key("scripts/CursorFX/fire"),
        "切换子脚本应丢弃本包旧参数，新脚本从 schema 默认起步"
    );

    card.toggle.set(true);
    let mut back = cfg.clone();
    assert!(m.apply_to(&mut back), "打开包卡应启动当前子脚本");
    assert!(
        back.lua_ext
            .composite_active
            .iter()
            .any(|id| id == "scripts/CursorFX/ring"),
        "composite_active 里应是子脚本 id，不是包 id"
    );

    sel.selected.set(fire_idx);
    assert!(m.apply_to(&mut back), "切回默认项应更新运行列表");
    assert!(
        back.lua_ext.pack_selected.is_empty(),
        "停在 default 时应清掉 pack_selected"
    );
    assert!(
        back.lua_ext
            .composite_active
            .iter()
            .any(|id| id == "scripts/CursorFX/fire"),
        "新子脚本应接替运行"
    );
}
