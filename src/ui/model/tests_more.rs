//! model 单测后半（与 `tests.rs` 同源拆分，共享助手经 `use super::tests::*`）。
use super::*;

/// ★★ 每一根数值滑块都必须"存进去什么、原样读回来什么"。
///
/// 滑块内部恒存 `0..=1`，配置里是真实量纲（秒 / 比例 / 倍数），两端靠 `v2s`/`s2v`
/// 抵消。**漏做一端**是这个项目反复犯的同一类错（虚拟键盘键帽缩成一小块；
/// 画中画倍率拖了恒为 1）：初值看着正常、一拖滑块就把 `0.xx` 当成真实值
/// 写进配置。
///
/// 只测 `Config::default()` 的固定点抓不到它 —— 默认值换算后仍是默认值，**看起来是
/// 自洽的**。必须把滑块拨到别处再读回来，才逼得出量程错位。所以这里逐个字段：
/// 取一个非默认的真实值 → `from_config` → `apply_to` → 必须回到同一个值。
/// 一根数值滑块的往返检查用例：(字段说明, 改配置, 读滑块, 从滑块读回配置)。
type SliderCase = (
    &'static str,
    fn(&mut Config),
    fn(&PanelModel) -> f32,
    fn(&Config) -> f32,
);
use crate::core::color::Argb;
use crate::core::config::{
    ParamValue, PIP_ZOOM_MAX, PIP_ZOOM_MIN, TIMER_DURATION_MAX, TIMER_DURATION_MIN,
};

#[test]
fn every_real_valued_slider_roundtrips_through_the_panel() {
    let base = Config::default();
    let cases: Vec<SliderCase> = vec![
        (
            "倒计时时长(秒)",
            |c| c.global.timer.duration_sec = 1500,
            |m| m.timer_duration.get(),
            |c| c.global.timer.duration_sec as f32,
        ),
        (
            "计时器水平偏移",
            |c| c.global.timer.offset_x = 30,
            |m| m.timer_offset_x.get(),
            |c| c.global.timer.offset_x as f32,
        ),
        (
            "计时器垂直偏移",
            |c| c.global.timer.offset_y = 15,
            |m| m.timer_offset_y.get(),
            |c| c.global.timer.offset_y as f32,
        ),
        (
            "计时器字号",
            |c| c.global.timer.font_pt = 96,
            |m| m.timer_font.get(),
            |c| c.global.timer.font_pt as f32,
        ),
        (
            "画中画面板宽",
            |c| c.magnifier_pip.panel_width = 0.3,
            |m| m.pip_panel_w.get(),
            |c| c.magnifier_pip.panel_width,
        ),
        (
            "画中画面板高",
            |c| c.magnifier_pip.panel_height = 0.45,
            |m| m.pip_panel_h.get(),
            |c| c.magnifier_pip.panel_height,
        ),
        (
            "画中画放大倍率",
            |c| c.magnifier_pip.zoom = 4,
            |m| m.pip_zoom.get(),
            |c| c.magnifier_pip.zoom as f32,
        ),
        (
            "画中画水平偏移",
            |c| c.magnifier_pip.offset_x = 37,
            |m| m.pip_offset_x.get(),
            |c| c.magnifier_pip.offset_x as f32,
        ),
        (
            "画中画垂直偏移",
            |c| c.magnifier_pip.offset_y = 12,
            |m| m.pip_offset_y.get(),
            |c| c.magnifier_pip.offset_y as f32,
        ),
        (
            // ★ 量程起统一收敛到 1–5，取 5（到顶、非默认 2）：
            // 若哪天有人把上限改回去或把全屏倍率接回 `PIP_ZOOM_*`，这条会立刻红。
            "全屏放大倍率",
            |c| c.magnifier_fullscreen.zoom = 5,
            |m| m.fs_zoom.get(),
            |c| c.magnifier_fullscreen.zoom as f32,
        ),
        (
            "桌宠人物比例",
            |c| c.keyboard_pet.pet_scale = 1.6,
            |m| m.keyboard_pet_pet_scale.get(),
            |c| c.keyboard_pet.pet_scale,
        ),
        (
            "桌宠水平偏移",
            |c| c.keyboard_pet.offset_x_pct = -12.5,
            |m| m.keyboard_pet_offset_x.get(),
            |c| c.keyboard_pet.offset_x_pct,
        ),
        (
            "桌宠垂直偏移",
            |c| c.keyboard_pet.offset_y_pct = 17.0,
            |m| m.keyboard_pet_offset_y.get(),
            |c| c.keyboard_pet.offset_y_pct,
        ),
        (
            "桌宠色相",
            |c| c.keyboard_pet.hue_rotate = 90.0,
            |m| m.keyboard_pet_hue.get(),
            |c| c.keyboard_pet.hue_rotate,
        ),
        (
            "桌宠 X 视角",
            |c| c.virtual_keyboard.view_rot_x = -45.0,
            |m| m.keyboard_pet_rot_x.get(),
            |c| c.virtual_keyboard.view_rot_x,
        ),
        (
            "桌宠 Y 视角",
            |c| c.virtual_keyboard.view_rot_y = 60.0,
            |m| m.keyboard_pet_rot_y.get(),
            |c| c.virtual_keyboard.view_rot_y,
        ),
        (
            "桌宠 Z 视角",
            |c| c.virtual_keyboard.view_rot_z = -120.0,
            |m| m.keyboard_pet_rot_z.get(),
            |c| c.virtual_keyboard.view_rot_z,
        ),
        (
            "桌宠表情符号大小",
            |c| c.keyboard_pet.emote_scale = 1.8,
            |m| m.keyboard_pet_emote_scale.get(),
            |c| c.keyboard_pet.emote_scale,
        ),
    ];
    for (name, set, read_slider, read_cfg) in cases {
        let mut cfg = base.clone();
        set(&mut cfg);
        let want = read_cfg(&cfg);
        let m = PanelModel::from_config(&cfg);
        // 滑条位置必须在 0..=1 内（真实值直接塞进来时会 >1，滑条自己会 clamp 掉）。
        let at = read_slider(&m);
        assert!(
            (0.0..=1.0).contains(&at),
            "{name}：滑块装的是 {at}，不在 0..=1 内 —— 真实值没走 `v2s` 归一化"
        );
        let mut back = cfg.clone();
        m.apply_to(&mut back);
        let got = read_cfg(&back);
        // 整数/量化字段允许各自的取整误差；不能用统一的 1.0 宽限把 0.1..0.5
        // 量程的整体错位也吞掉。
        let tol = if name.contains("桌宠") && name.contains("缩放") {
            0.011
        } else if name.contains("桌宠") {
            0.11
        } else {
            1.0
        };
        assert!(
            (got - want).abs() <= tol,
            "{name}：拖都没拖就被改写成 {got}（原值 {want}，容差 {tol}）—— 两端换算没有抵消"
        );
    }
}

/// `emote_scale ≤ 0` 是"未设置"：面板与 apply 都必须按归一化后的 1.0 对账。
/// 旧实现显示 0.0、首次 apply 量化成 0.5 并把 0.5 写回配置，往返一次值就漂了。
#[test]
fn emote_scale_zero_roundtrips_as_one() {
    for raw in [0.0f32, -2.0] {
        let mut cfg = Config::default();
        cfg.keyboard_pet.emote_scale = raw;
        let m = PanelModel::from_config(&cfg);
        assert!(
            (m.keyboard_pet_emote_scale.get() - v2s(1.0, 0.5, 2.0)).abs() < 1e-6,
            "emote_scale={raw}：滑条应按归一化值 1.0 定位，实得 {}",
            m.keyboard_pet_emote_scale.get()
        );
        assert_eq!(
            m.keyboard_pet_emote_scale_text.get(),
            "1.0",
            "emote_scale={raw}：输入框应显示归一化值 1.0，而不是 {raw}"
        );
        let mut back = cfg.clone();
        assert!(m.apply_to(&mut back), "emote_scale={raw}：首次 apply 应把 ≤0 归一化写回");
        assert_eq!(
            back.keyboard_pet.emote_scale, 1.0,
            "emote_scale={raw}：不得被量化成 0.5"
        );
        assert!(!m.apply_to(&mut back), "归一化后必须收敛，不再改写");
        assert_eq!(back.keyboard_pet.emote_scale, 1.0);
    }
}

/// 全滑条三件套的门禁：**固定参数**滑条（`slider_pair_sync`
/// 消费者）的输入框同样是第二入口——以击键音效音量为样本钉四条：
/// ① 文本赢 → 配置跟文本、滑条跳过去；② 拖滑条 → 文本回写；③ 空串中间态不动
/// 配置也不回写打架；④ 对账收敛，不得反复改写。
#[test]
fn fixed_slider_text_entry_wins_and_converges() {
    let cfg = Config::default();
    let m = PanelModel::from_config(&cfg);
    let initial = cfg.key_sound.volume;

    // ① 文本赢。
    m.ksound_volume_text.set("77".to_string());
    let mut back = cfg.clone();
    assert!(m.apply_to(&mut back), "输入框编辑必须产生一次配置改动");
    assert_eq!(back.key_sound.volume, 77);
    assert!(
        (m.ksound_volume.get() - v2s(77.0, 0.0, 100.0)).abs() < 1e-6,
        "滑条没跟上输入框"
    );
    assert_eq!(m.ksound_volume_text.get(), "77", "文本赢时不得回写文本");

    // ② 滑条赢：拖到 30 → 配置 30，文本回写成 "30"。
    m.ksound_volume.set(v2s(30.0, 0.0, 100.0));
    assert!(m.apply_to(&mut back), "拖滑条必须产生一次配置改动");
    assert_eq!(back.key_sound.volume, 30);
    assert_eq!(m.ksound_volume_text.get(), "30", "滑条动后文本必须回写");

    // ③ 空串是打字中间态：配置不动、文本不被回写成旧值。
    m.ksound_volume_text.set(String::new());
    let mut back2 = back.clone();
    assert!(!m.apply_to(&mut back2), "空串不该动配置");
    assert_eq!(back2.key_sound.volume, 30);
    assert_eq!(m.ksound_volume_text.get(), "");

    // ④ 收敛：对账完再同步一次不得产生第二笔改动。
    m.ksound_volume_text.set("30".to_string());
    assert!(!m.apply_to(&mut back2), "对账必须收敛，不得反复改写");
    let _ = initial;
}

/// 桌宠人物/键盘比例输入框：数值必须能"清空后手动填入"，且滑条跟上。
/// 回归：旧总缩放把倍率换算成整百分比 f32，输入 1.10 会被下一帧回写成 1.11，
/// 用户删一位立刻复原（slider_pair_sync 的"谁动谁赢"对账失效）。
#[test]
fn keyboard_pet_pet_scale_text_entry_is_not_rewritten() {
    let cfg = Config::default();
    let m = PanelModel::from_config(&cfg);
    let mut back = cfg.clone();

    // 文本赢：输入两位小数，配置按 f32 精确保存。
    m.keyboard_pet_pet_scale_text.set("1.10".to_string());
    assert!(m.apply_to(&mut back), "比例输入框编辑必须产生配置改动");
    assert!(
        (back.keyboard_pet.pet_scale - 1.10).abs() <= 1e-4,
        "人物比例应精确保存 1.10：{}",
        back.keyboard_pet.pet_scale
    );
    assert_eq!(m.keyboard_pet_pet_scale_text.get(), "1.10", "文本赢时不得回写");
    assert!(
        (m.keyboard_pet_pet_scale.get() - v2s(1.10, 0.1, 5.0)).abs() < 1e-6,
        "滑条必须跟上输入框"
    );

    // 空串是打字中间态：配置不动、文本也不被回写成旧值。
    m.keyboard_pet_pet_scale_text.set(String::new());
    let mut back2 = back.clone();
    assert!(!m.apply_to(&mut back2), "空串不该改配置");
    assert_eq!(m.keyboard_pet_pet_scale_text.get(), "", "空串不该被回写");

    // 收敛：对账完再同步一次不得产生第二笔改动。
    m.keyboard_pet_pet_scale_text.set("1.10".to_string());
    assert!(!m.apply_to(&mut back2), "比例对账必须收敛");
}

/// 时长输入框：文本是滑条之外的第二入口，四条路都要对——
/// ① 文本编辑写进配置并带动滑条；② 拖滑条回写文本；③ 空串/非数字等打字中间态
/// 不动配置、也不回写打架；④ 越界钳制且前导零原样保留。最后钉一条收敛：
/// 对账完不得反复改写（`model_no_spurious_change` 的时长专项版）。
#[test]
fn timer_duration_text_box_and_slider_stay_in_sync() {
    let cfg = Config::default();
    let m = PanelModel::from_config(&cfg);
    assert_eq!(m.timer_duration_text.get(), "300");

    // ① 文本赢：输入 125 → 配置 125，滑条刻度跟着跳，文本保持原样（不重排）。
    m.timer_duration_text.set("125".to_string());
    let mut back = cfg.clone();
    assert!(m.apply_to(&mut back), "输入框编辑必须产生一次配置改动");
    assert_eq!(back.global.timer.duration_sec, 125);
    let at = v2s(125.0, TIMER_DURATION_MIN as f32, TIMER_DURATION_MAX as f32);
    assert!(
        (m.timer_duration.get() - at).abs() < 1e-6,
        "滑条没跟上输入框"
    );
    assert_eq!(m.timer_duration_text.get(), "125");

    // ② 滑条赢：拖到 600（过 `v2s` 刻度）→ 配置 600，文本回写成 "600"。
    m.timer_duration.set(v2s(
        600.0,
        TIMER_DURATION_MIN as f32,
        TIMER_DURATION_MAX as f32,
    ));
    assert!(m.apply_to(&mut back), "拖滑条必须产生一次配置改动");
    assert_eq!(back.global.timer.duration_sec, 600);
    assert_eq!(m.timer_duration_text.get(), "600", "滑条动后文本必须回写");

    // ③ 中间态：空串不产生改动、配置不动、文本也不被回写成旧值（清空重输）。
    m.timer_duration_text.set(String::new());
    let mut back2 = back.clone();
    assert!(!m.apply_to(&mut back2), "空串是打字中间态，不该动配置");
    assert_eq!(back2.global.timer.duration_sec, 600);
    assert_eq!(m.timer_duration_text.get(), "", "中间态不得被回写打架");

    // ④ 越界 + 前导零："09999" → 钳到 3600，文本原样保留（不打断输入）。
    m.timer_duration_text.set("09999".to_string());
    let mut back3 = back2;
    assert!(m.apply_to(&mut back3), "越界值钳制后仍是一次改动");
    assert_eq!(back3.global.timer.duration_sec, 3600);
    assert_eq!(m.timer_duration_text.get(), "09999");

    // 收敛：同一状态下再同步一次，不得产生第二笔改动。
    let mut back4 = back3.clone();
    assert!(!m.apply_to(&mut back4), "对账必须收敛，不得反复改写");
    assert_eq!(back4, back3);
}

/// 拖动倍率滑条**必须真的改到倍率**：这是用户报的那个症状的直接判据。
///
/// 修复前：滑块被拨到 0.75 → `round()` → 1 → `clamp(1,5)` → 仍是 1，拖到头都不动。
/// 这条把"拨到最右就该是 5 倍"钉住，不依赖任何具体默认值。
#[test]
fn dragging_the_zoom_slider_actually_changes_the_zoom() {
    let cfg = Config::default();
    let m = PanelModel::from_config(&cfg);
    // ★ 先钉**读端**：滑块初值必须是"默认倍率"在量程里的刻度，而不是真实值本身。
    // 这条单独就能抓住"真实值直塞滑块"——只测拨动是不够的（拨动会覆盖掉错误的
    // 初值，于是写端对了就绿，读端的错被漏掉）。
    let at = v2s(
        cfg.magnifier_pip.zoom as f32,
        PIP_ZOOM_MIN as f32,
        PIP_ZOOM_MAX as f32,
    );
    assert!(
        (m.pip_zoom.get() - at).abs() < 1e-6,
        "倍率滑块初值应是默认 {} 倍对应的刻度 {at}，实际 {}",
        cfg.magnifier_pip.zoom,
        m.pip_zoom.get()
    );
    let mut seen = Vec::new();
    // ★ 配置必须**跨轮累积**：对账判据
    // "谁与基准偏离谁赢"的前提是基准（配置现值）与信号状态同一条时间线——
    // 上一轮拖动后文本被回写成 "1"，若每轮仍拿原始默认配置当基准，
    // "sv==基准 && 文本≠sv" 会让**上一轮的旧文本**反过来吃掉这一轮的拖动。
    // 真实应用里配置是连续演进的（面板开着持续 apply），这里与之同构。
    let mut back = cfg.clone();
    for pos in [0.0f32, 0.34, 0.67, 1.0] {
        m.pip_zoom.set(pos);
        m.apply_to(&mut back);
        seen.push(back.magnifier_pip.zoom);
    }
    assert!(
        seen.iter().zip(seen.iter().skip(1)).all(|(a, b)| b > a),
        "倍率必须随滑块单调上升，实际 {seen:?}"
    );
    assert_eq!(seen.first(), Some(&PIP_ZOOM_MIN), "滑块拉到最左 = 最小倍率");
    assert_eq!(seen.last(), Some(&PIP_ZOOM_MAX), "滑块拉到最右 = 最大倍率");
}

/// ★ 老配置文件（带已删除的截图键、缺本轮新增的环容量键）补齐后，面板首帧
/// **也不该**报改动。
///
/// 这是"出厂默认必须是面板解析后的固定点"在**存量配置**上的回归：新增键的默认值若
/// 与它对应的控件（下拉档位 / 快捷键框）解析不回同一处，用户只是打开面板就会让
/// 配置被无端重写一遍——而且每开一次都可能再写一次。
///
/// ★ 老配置里还带着 `hotkey_shot_last` / `save_dir` / `copy_to_clipboard`
/// / `notify` / `clipboard_poll` / `pin_hover_outline` 六个已删除的键，它们必须被
/// **静默忽略**（不能因为"读到一个不认识的键"就回退默认或报错）。
#[test]
fn legacy_screenshot_keys_backfill_without_spurious_change() {
    // 逐字取自 2.0.0 之前真实落盘的那份 screenshot 段（含已删除键）。
    let old = r#"{"screenshot":{"hotkey":"Ctrl+F1","hotkey_pin":"Ctrl+Alt+Q",
        "hotkey_pin_clipboard":"Ctrl+Alt+P","save_dir":"","copy_to_clipboard":true,
        "notify":true,"hotkey_shot_last":"Alt+Shift+S","clipboard_poll":true,
        "pin_hover_outline":false}}"#;
    let cfg: Config = serde_json::from_str(old).expect("老配置应能反序列化");
    assert_eq!(cfg.screenshot.pin_ring_cap, 10, "缺失的环容量应补出厂默认");
    assert_eq!(cfg.screenshot.hotkey, "Ctrl+F1", "老键的值必须原样保留");

    let m = PanelModel::from_config(&cfg);
    let mut back = cfg.clone();
    assert!(!m.apply_to(&mut back), "老配置补齐后不该被面板改写");
    assert_eq!(back, cfg);
}

#[test]
fn trail_switch_writes_its_own_card() {
    // ★ 开关架构：拖尾效果卡片的开关只写 `trail.trail_enabled`，功能总开关已废除。
    let cfg = Config::default();
    let m = PanelModel::from_config(&cfg);
    m.trail_enabled.set(true);
    m.trail_effect.set(m.catalog.index_of("ribbon"));
    let mut back = cfg.clone();
    assert!(m.apply_to(&mut back));
    assert!(back.trail.trail_enabled);
    assert_eq!(back.trail.trail_effect, "ribbon");
}

/// 「只存当前方案」：切到新方案时，落盘里**所有**命名空间参数键（含新旧两个
/// 方案自己的）一并丢弃，新方案从脚本 schema 默认起步；同一方案内不切换时调参照常保留。
#[test]
fn switching_effect_drops_all_stored_params() {
    let mut cfg = Config::default();
    cfg.trail.trail_effect = "pixie_dust".into();
    cfg.trail
        .trail_settings
        .extra
        .insert("pixie_dust.particle_size".into(), serde_json::json!(20.0));
    cfg.trail
        .trail_settings
        .extra
        .insert("ribbon.max_width".into(), serde_json::json!(20.0));
    let m = PanelModel::from_config(&cfg);
    m.trail_effect.set(m.catalog.index_of("ribbon"));
    let mut back = cfg.clone();
    assert!(m.apply_to(&mut back));
    assert!(
        !back
            .trail
            .trail_settings
            .extra
            .keys()
            .any(|k| k.contains('.')),
        "切方案后不应残留任何命名空间参数键，实际 {:?}",
        back.trail.trail_settings.extra
    );
    // 再 apply 一帧：单元初值 = schema 默认，new == initial 不落键，配置保持干净。
    let mut back2 = back.clone();
    assert!(!m.apply_to(&mut back2), "切完方案后零操作不该产生伪落盘");
}

/// 颜色影子修复：legacy 共享字段 `trail_settings.fixed_color`（Python 时代
/// 默认 `#FFFF00`）不得再盖住脚本 schema 默认 `#FF0000`——用户实测 UI 与脚本
/// 颜色不一致的根因。
#[test]
fn legacy_shared_fixed_color_no_longer_shadows_schema_default() {
    let mut cfg = Config::default();
    cfg.trail.trail_settings.fixed_color = "#FFFF00".into();
    let m = PanelModel::from_config(&cfg);
    let cell = m
        .effect_params
        .get()
        .into_iter()
        .find(|c| c.key() == "fixed_color")
        .unwrap_or_else(|| panic!("pixie_dust schema 应声明 fixed_color"));
    match cell {
        EffectParamCell::Color { sig, alpha, .. } => {
            assert_eq!(
                fmt_color(sig.get(), alpha),
                fmt_color(hex_to_color("#FF0000"), false),
                "UI 固定色应来自脚本 schema 默认，而非共享字段"
            );
        }
        _ => panic!("fixed_color 应是 Color 单元"),
    }
}

#[test]
fn feature_card_switches_write_their_own_sections() {
    // ★ 开关架构：击键回显/屏幕书写卡片的开关分别写 `key_display.enabled` /
    // `drawing.enabled`（原 `global.enabled_key/enabled_draw` 已废除）。
    let cfg = Config::default();
    let m = PanelModel::from_config(&cfg);
    m.enabled_key.set(true);
    m.enabled_draw.set(true);
    let mut back = cfg.clone();
    assert!(m.apply_to(&mut back));
    assert!(back.key_display.enabled);
    assert!(back.drawing.enabled);
    // 运行时帧门按各功能段派生：开任一卡片即激活。
    assert!(back.trail_module_active() || back.key_display.enabled || back.drawing.enabled);
}

/// ★★ 两段语义（用户口径）：勾选 = 载入，两个模块**可同时载入**
/// （互斥移到运行态：`runtime::zoom` 激活一边退另一边）。面板这里只保证
/// **取消勾选 = 顺带退出运行态**——载出模块时不许残留快捷键激活的窗。
/// 另外勾选位本身不得产生伪 diff（打开面板不碰开关 = 零改动）。
#[test]
fn unchecking_a_magnifier_also_exits_its_running_state() {
    let mut cfg = Config::default();
    cfg.magnifier_pip.enabled = true;
    cfg.magnifier_pip.active = true;
    cfg.magnifier_fullscreen.enabled = true;
    cfg.magnifier_fullscreen.active = true;
    let m = PanelModel::from_config(&cfg);
    // 两个都载入：互不排挤。
    assert!(m.pip_enabled.get() && m.fs_enabled.get(), "载入态不互斥");
    // 取消画中画勾选：它的运行态必须一并退出；全屏不受牵连。
    m.pip_enabled.set(false);
    let mut back = cfg.clone();
    assert!(m.apply_to(&mut back));
    assert!(!back.magnifier_pip.enabled);
    assert!(!back.magnifier_pip.active, "载出要连带退出运行态");
    assert!(back.magnifier_fullscreen.enabled);
}

/// 出厂默认仍然自洽（新增的 `magnifier_fullscreen` 段不该让面板首帧误报改动）。
#[test]
fn fullscreen_zoom_defaults_are_a_fixed_point() {
    let cfg = Config::default();
    let m = PanelModel::from_config(&cfg);
    let mut back = cfg.clone();
    assert!(!m.apply_to(&mut back), "未操作控件不该改配置");
    assert_eq!(back, cfg);
}

#[test]
fn panel_page_roundtrips_through_config() {
    // ★ 主窗口状态记忆：切页 → 配置（下标 + 页 id 双写）；重开面板（from_config）
    // 按 id 还原。页 id 是稳定键，页序重排后老配置照样落回正确的页。
    let cfg = Config::default();
    let m = PanelModel::from_config(&cfg);
    assert_eq!(cfg.ui.panel_page, 0);
    m.page.set(crate::ui::nav::NAV_SCREEN);
    let mut back = cfg.clone();
    assert!(m.apply_to(&mut back), "切页应报改动");
    assert_eq!(back.ui.panel_page, crate::ui::nav::NAV_SCREEN);
    assert_eq!(back.ui.panel_page_id.as_deref(), Some("screen"));

    // 老配置：没有页 id，只有 8 页时代的下标 —— 按映射表翻新页。
    // 旧 3 =「录制」并进了屏幕页，旧 4 =「其它」改名工具页，旧 7 = Lua → 脚本页。
    let mut legacy = cfg.clone();
    legacy.ui.panel_page = 3;
    legacy.ui.panel_page_id = None;
    let m2 = PanelModel::from_config(&legacy);
    assert_eq!(m2.page.get(), crate::ui::nav::NAV_SCREEN);
    let mut legacy4 = cfg.clone();
    legacy4.ui.panel_page = 4;
    legacy4.ui.panel_page_id = None;
    assert_eq!(
        PanelModel::from_config(&legacy4).page.get(),
        crate::ui::nav::NAV_TOOL
    );
    let mut legacy7 = cfg.clone();
    legacy7.ui.panel_page = 7;
    legacy7.ui.panel_page_id = None;
    assert_eq!(
        PanelModel::from_config(&legacy7).page.get(),
        crate::ui::nav::NAV_LUA
    );

    // 手改配置越界（99）时兜底到第一页，导航不至于失明。
    let mut bad = cfg.clone();
    bad.ui.panel_page = 99;
    bad.ui.panel_page_id = None;
    let m3 = PanelModel::from_config(&bad);
    assert_eq!(m3.page.get(), 0);
}

#[test]
fn hover_switch_writes_hover_enabled() {
    // ★ 开关架构：悬浮标卡片开关直写 trail.hover_enabled（无 cursor_mode 中转）。
    let cfg = Config::default();
    let m = PanelModel::from_config(&cfg);
    let mut back = cfg.clone();
    m.hover_enabled.set(true);
    assert!(m.apply_to(&mut back));
    assert!(back.trail.hover_enabled);
    m.hover_enabled.set(false);
    assert!(m.apply_to(&mut back));
    assert!(!back.trail.hover_enabled);
}

#[test]
fn kd_display_mode_switch_writes_config() {
    // ★ 显示模式下拉（原「鼠标按键」开关测试改写——该开关已删，改为模式下拉直写）。
    let cfg = Config::default();
    let m = PanelModel::from_config(&cfg);
    let mut back = cfg.clone();
    m.display_mode.set(1); // "排除鼠标"
    assert!(m.apply_to(&mut back));
    assert_eq!(back.key_display.display_mode, "no_mouse");
    m.display_mode.set(0); // "全部"
    assert!(m.apply_to(&mut back));
    assert_eq!(back.key_display.display_mode, "all");
}

#[test]
fn hover_type_switch_and_image_writeback() {
    let cfg = Config::default();
    let m = PanelModel::from_config(&cfg);
    m.hover_image.set("cursor.png".into());
    let png_idx = m.hover_catalog.index_of("png");
    m.hover_type.set(png_idx);
    let mut back = cfg.clone();
    assert!(m.apply_to(&mut back));
    assert_eq!(back.trail.hover_image, "cursor.png");
    assert_eq!(back.trail.hover_type, "png");
}

#[test]
fn hover_param_edit_writes_only_changed_keys() {
    // 打开面板不动任何控件 → 不产生参数落盘（无伪变更）。
    let cfg = Config::default();
    let m = PanelModel::from_config(&cfg);
    let mut back = cfg.clone();
    assert!(!m.apply_to(&mut back));
    assert!(back.trail.hover_params.is_empty());
}

#[test]
fn legacy_cursor_color_survives_untouched() {
    // ★ 迁移语义：cursor_color 是老字段，新架构不再从 UI 写它；但已有值必须原样保留
    // （迁移读它 → hover_params 种子化）。
    let mut cfg = Config::default();
    cfg.trail.trail_settings.fixed_color = "#FFFF00".into(); // 6 位
    cfg.trail.cursor_color = "#FF000080".into(); // 8 位
    let m = PanelModel::from_config(&cfg);
    let mut back = cfg.clone();
    assert!(!m.apply_to(&mut back));
    assert_eq!(back.trail.trail_settings.fixed_color, "#FFFF00");
    assert_eq!(back.trail.cursor_color, "#FF000080");
}

#[test]
fn blank_hotkey_is_dropped_to_empty_string() {
    let cfg = Config::default();
    let m = PanelModel::from_config(&cfg);
    m.hk_screen.set("   ".into());
    let mut back = cfg.clone();
    m.apply_to(&mut back);
    assert_eq!(back.drawing.hotkeys.draw_hk_screen, "");
}

/// ★ 回归锁：每张卡的展开信号必须**各自独立**。
///
/// 曾经的写法 `let key_expanded = [signal(false); 5]` 只求值一次（数组重复语法 +
/// `Signal: Copy`），五个子卡共用同一个句柄 → 点一个，五个全展开。这里用"改一个、
/// 断言其余不动"来钉死它——比比较句柄地址更贴近用户看到的现象。
#[test]
fn card_expand_signals_are_independent() {
    let cfg = Config::default();
    let m = PanelModel::from_config(&cfg);

    // ★ 单卡化后波纹/声音各只剩一张卡；独立性改用「击键回显」的
    // 三张子卡验证（这是同一套 `m.expand` 机制）。
    m.expand("key_display.pos").set(true);
    assert!(m.expand("key_display.pos").get());
    for k in ["display", "color"] {
        assert!(
            !m.expand(&format!("key_display.{k}")).get(),
            "key_display.{k} 跟着 key_display.pos 一起展开了：信号被共用"
        );
    }
    // 声音父卡：改它，波纹父卡（以及别的卡）都不能动（出厂全折叠，
    // 改"展开声音"来验证波纹不受牵连）。
    m.expand("sound").set(true);
    assert!(m.expand("sound").get());
    assert!(
        !m.expand("ripple").get(),
        "声音父卡动了，波纹父卡也跟着动：信号被共用"
    );
    // 顶层卡同样各自独立
    m.expand("hover").set(true);
    assert!(m.expand("hover").get());
    assert!(!m.expand("key_display.display").get());
}

/// ★ 两张鼠标父卡（「点击效果」「点击声音」）的展开信号必须是**具名**的
/// （它们可折叠；单卡化后子卡消失，只剩父卡）。
///
/// 判据取"初值 = 出厂展开态 + 两张父卡互不牵连 + 确实落盘"：卡若漏了
/// `CARD_IDS` 里的裸名 id，`m.expand("ripple")` 会落到兜底信号（`signal(false)`
/// 的共享句柄），于是第一条初值断言就会挂 —— 这正是不报错的静默失效。
#[test]
fn mouse_parent_cards_have_their_own_expand_signals() {
    let cfg = Config::default();
    let m = PanelModel::from_config(&cfg);
    for parent in ["ripple", "sound"] {
        assert!(!m.expand(parent).get(), "{parent} 卡出厂应折叠");
    }

    // 展开一张不动另一张。
    m.expand("ripple").set(true);
    assert!(m.expand("ripple").get());
    assert!(!m.expand("sound").get(), "声音卡没动过，仍是出厂折叠");

    // 展开是用户的真实选择 → 必须落盘，并在重开面板时还原。
    let mut back = cfg.clone();
    assert!(m.apply_to(&mut back), "动过展开态就该报改动");
    assert_eq!(back.ui.expanded.get("ripple"), Some(&true));
    let m2 = PanelModel::from_config(&back);
    assert!(m2.expand("ripple").get(), "波纹卡应保持展开");
    assert!(!m2.expand("sound").get(), "没动过的声音卡仍是默认折叠");
}

/// ★ 单卡化：声音的「关闭/文件」组合下拉、共享音量与总开关的写回。
///
/// 锁三件事：① 下拉选文件 = 启用该键（首项「关闭」= 停用）；② 共享音量写五键
/// + legacy `sound_volume` 同步；③ 重开面板读回后是稳定态（无伪落盘）。
#[test]
fn click_sound_single_card_writeback() {
    let cfg = Config::default();
    let m = PanelModel::from_config(&cfg);

    // 出厂：总开关关（所有功能默认全关）、五键全关（combo=0）。
    assert!(!m.sound_master.get());
    assert!(m.sound.iter().all(|s| s.combo.get() == 0));

    // 用户：左键选 mouseclick1（choices[0] = 关闭，故下标 = 目录位置 + 1）、
    // 音量拉到 80、总开关不动。
    let pos = m
        .sound_choices
        .get()
        .iter()
        .position(|n| n.starts_with("mouseclick1"))
        .expect("出厂声音应出现在下拉里");
    m.sound[0].combo.set(pos);
    m.sound_volume.set(v2s(80.0, 0.0, 100.0));

    let mut back = cfg.clone();
    assert!(m.apply_to(&mut back));
    let left = &back.trail.sound_bindings["left"];
    assert!(left.enabled, "下拉选了文件 = 启用该键");
    assert_eq!(left.file, "mouseclick1");
    assert_eq!(left.volume, 80, "共享音量应写进绑定");
    for k in ["right", "middle", "x1", "x2"] {
        assert!(!back.trail.sound_bindings[k].enabled, "{k} 仍是关闭");
        assert_eq!(
            back.trail.sound_bindings[k].volume, 80,
            "{k} 音量应与共享值一致"
        );
    }
    assert_eq!(back.trail.sound_volume, 80, "legacy 字段保持同步");
    assert!(!back.trail.sound_enabled, "总开关没动过（出厂即关）");

    // 重开面板 → 原样读回 → 再 diff 无改动（稳定态）。
    let m2 = PanelModel::from_config(&back);
    assert_eq!(m2.sound[0].combo.get(), pos, "左键下拉应停在同一位");
    let mut again = back.clone();
    assert!(!m2.apply_to(&mut again));
    assert_eq!(again, back);

    // 总开关开 → 配置 true（出厂已改关，反向验证总开关写回路径）。
    m2.sound_master.set(true);
    let mut back2 = back.clone();
    assert!(m2.apply_to(&mut back2));
    assert!(back2.trail.sound_enabled);
}

/// ★ 单卡化：波纹组合下拉（0 = 关闭）与总开关的写回；
/// 关闭**不丢**"上次的效果"（script 保留、参数单元不清空）。
#[test]
fn click_ripple_single_card_writeback() {
    let cfg = Config::default();
    let m = PanelModel::from_config(&cfg);
    assert!(!m.ripple_master.get(), "总开关出厂关");
    assert!(m.ripple.iter().all(|k| k.combo.get() == 0), "五键出厂全关");

    // 右键选 choices[2]（= 目录效果下标 1）→ 启用 + script 解析 + 参数单元重建。
    m.ripple[1].combo.set(2);
    let mut back = cfg.clone();
    assert!(m.apply_to(&mut back));
    let want = m.clickfx_catalog.id_at(1);
    let right = &back.trail.ripple_bindings["right"];
    assert!(right.enabled);
    assert_eq!(right.script, want);
    assert_eq!(
        m.ripple[1].clickfx_params.get().len(),
        m.clickfx_catalog.schema_for(&want).len(),
        "换效果后参数单元应整批重建"
    );
    // 左键没动：仍关闭，script 保持出厂解析值。
    assert!(!back.trail.ripple_bindings["left"].enabled);
    assert_eq!(back.trail.ripple_bindings["left"].script, "disc");

    // 关闭回去：enabled=false，script 保留（"上次的效果"不丢）。
    m.ripple[1].combo.set(0);
    let mut back2 = back.clone();
    assert!(m.apply_to(&mut back2));
    let right2 = &back2.trail.ripple_bindings["right"];
    assert!(!right2.enabled);
    assert_eq!(right2.script, want, "关闭不丢上次的效果");

    // 总开关开 → 配置 true（出厂已改关，反向验证总开关写回路径）。
    m.ripple_master.set(true);
    let mut back3 = back2.clone();
    assert!(m.apply_to(&mut back3));
    assert!(back3.trail.ripple_enabled);
}

/// ★ 「只记录当前方案」：换效果即**丢弃**旧效果的参数。
///
/// 旧行为是泄漏：script_params 用裸参数名共键，ring 调过的 color 会被当成
/// thin 的初值，切回 ring 又复活旧调参——等于给每个效果偷偷记一套状态。
/// 新口径：每键只记其**当前**效果的参数；换效果清空重建（取 schema 默认值，
/// 未动过的参数不落盘）；关闭不算换效果（script 与参数都保留）。
#[test]
fn ripple_script_switch_discards_stale_params() {
    let mut cfg = Config::default();
    let left = cfg
        .trail
        .ripple_bindings
        .entry("left".to_string())
        .or_default();
    left.enabled = true;
    left.script = "disc".to_string();
    left.script_params
        .insert("color".to_string(), json!("#FF0000"));

    let m = PanelModel::from_config(&cfg);
    let disc_pos = 1 + m.clickfx_catalog.index_of("disc");
    assert_eq!(
        m.ripple[0].combo.get(),
        disc_pos,
        "启用 + disc → 组合下标应就位"
    );

    // 关闭（combo=0）不算换效果：script 与参数都保留。
    m.ripple[0].combo.set(0);
    let mut back = cfg.clone();
    assert!(m.apply_to(&mut back));
    let l = &back.trail.ripple_bindings["left"];
    assert!(!l.enabled);
    assert_eq!(l.script, "disc", "关闭不丢上次的效果");
    assert_eq!(
        l.script_params.get("color").and_then(|v| v.as_str()),
        Some("#FF0000"),
        "关闭不动参数"
    );

    // 换效果（disc → multi_ring）：参数即弃；multi_ring 从默认开始，未动过的不落盘。
    let mr_pos = 1 + m.clickfx_catalog.index_of("multi_ring");
    m.ripple[0].combo.set(mr_pos);
    let mut back2 = back.clone();
    assert!(m.apply_to(&mut back2));
    let l2 = &back2.trail.ripple_bindings["left"];
    assert_eq!(l2.script, "multi_ring");
    assert!(l2.script_params.is_empty(), "旧调参应被丢弃");

    // 切回 disc：从默认开始，旧调参不复活。
    m.ripple[0].combo.set(disc_pos);
    let mut back3 = back2.clone();
    assert!(m.apply_to(&mut back3));
    let l3 = &back3.trail.ripple_bindings["left"];
    assert_eq!(l3.script, "disc");
    assert!(l3.script_params.is_empty(), "切回旧效果不复活参数");

    // 重开面板稳定态：无伪落盘。
    let m2 = PanelModel::from_config(&back3);
    assert_eq!(m2.ripple[0].combo.get(), disc_pos);
    let mut again = back3.clone();
    assert!(!m2.apply_to(&mut again));
    assert_eq!(again, back3);
}

/// 一次性清毒之后，用户合法调出的非默认参数必须跨“关闭并重开面板”保留，
/// 且 from_config/apply_to 不得产生伪改动。
#[test]
fn ripple_saved_params_survive_panel_reopen() {
    let mut cfg = Config::default();
    cfg.trail.ripple_params_reset = true;
    let left = cfg
        .trail
        .ripple_bindings
        .entry("left".to_string())
        .or_default();
    left.enabled = true;
    left.script = "disc".to_string();
    left.script_params
        .insert("color".to_string(), json!("#123456"));
    left.script_params
        .insert("duration".to_string(), json!(777));

    let m = PanelModel::from_config(&cfg);
    let cells = m.ripple[0].clickfx_params.get();
    let color = cells
        .iter()
        .find(|c| c.key() == "color")
        .expect("disc.lua schema 应声明 color");
    match color {
        EffectParamCell::Color { sig, .. } => {
            // disc 的 schema 未开 alpha；UI 会把 8 位旧值归一为 6 位，
            // apply_to 也应保持同一写法，不产生“仅位数不同”的伪改动。
            assert_eq!(fmt_color(sig.get(), false), "#123456");
        }
        _ => panic!("color 应是 Color 单元"),
    }

    let mut back = cfg.clone();
    assert!(!m.apply_to(&mut back), "仅重开面板不应把用户参数判成改动");
    assert_eq!(back, cfg, "配置 JSON 对应的数据必须原样保留");
}

/// ★ 颜色影子根治：legacy `e.color` 不得进入 UI。历史播种的 `script_params`
/// 只有在一次性清毒尚未执行时才由配置加载层清空；本测试直接构造未清毒配置，
/// 因此先模拟那次重置，再验证 schema 默认色。
#[test]
fn ripple_legacy_color_never_shadows_schema_default() {
    let mut cfg = Config::default();
    let left = cfg
        .trail
        .ripple_bindings
        .entry("left".to_string())
        .or_default();
    left.enabled = true;
    left.color = "#FFFF00".to_string();
    left.script_params
        .insert("color".to_string(), json!("#F1F10AFF"));
    cfg.reset_ripple_script_params();

    let m = PanelModel::from_config(&cfg);
    let cells = m.ripple[0].clickfx_params.get();
    let color = cells
        .iter()
        .find(|c| c.key() == "color")
        .expect("disc.lua schema 应声明 color");
    match color {
        EffectParamCell::Color { sig, alpha, .. } => {
            assert!(*alpha, "波纹颜色带透明度条");
            assert_eq!(
                fmt_color(sig.get(), false),
                "#FF0000",
                "UI 颜色必须来自脚本 schema 默认，legacy #FFFF00 / 播种值不得影子"
            );
        }
        _ => panic!("color 应是 Color 单元"),
    }
}

/// ★ 「击键回显」的**模式**下拉从「显示」子卡搬到了**父卡标题栏**
/// （与「虚拟键盘」标题栏的"方案"下拉同层级）。
///
/// UI 树本身没有可断言的纯数据，这条锁住搬家后最容易坏的那一半：下拉的两张表 ——
/// `*_LABELS`（显示名）与对应的值表（写进配置的字符串）—— 必须**等长同序**。
/// 少一个显示名 = 下拉少一项（选项消失）；顺序错位 = 选「仅快捷键」写进去的却是
/// "快捷键 + 功能键"（写错值，且不报错、不崩）。
#[test]
fn dropdown_value_and_label_tables_line_up() {
    for (values, labels, what) in [
        (DISPLAY_MODES, DISPLAY_MODES_LABELS, "显示内容模式"),
        (PLACEMENTS, PLACEMENTS_LABELS, "弹窗位置"),
        (PEN_STYLES, PEN_STYLES_LABELS, "笔迹样式"),
    ] {
        assert_eq!(
            values.len(),
            labels.len(),
            "{what}：显示名与配置值个数不一致"
        );
        for (i, (v, label)) in values.iter().zip(labels).enumerate() {
            assert_eq!(pick(values, i), *v, "{what}：第 {i} 项应映射到 {v}");
            assert!(!label.is_empty(), "{what}：第 {i} 项的显示名不能为空");
            assert_eq!(
                idx_of(values, v),
                i,
                "{what}：{v} 的下标应为 {i}（往返抵消）"
            );
        }
    }

    // 模式下拉的初值落在配置值对应的下标上（父卡标题栏读的就是这个信号）。
    let cfg = Config::default();
    let m = PanelModel::from_config(&cfg);
    assert_eq!(
        m.display_mode.get(),
        idx_of(DISPLAY_MODES, &cfg.key_display.display_mode),
        "模式下拉初值应由 `key_display.display_mode` 反查得到"
    );
}

/// 展开态要能落盘、并在"下次打开面板"时还原（用户诉求：读文件配置）。
#[test]
fn card_expand_state_is_persisted_and_restored() {
    let cfg = Config::default();
    let m = PanelModel::from_config(&cfg);
    // 出厂：全部卡片折叠
    assert!(!m.expand("trail").get());
    assert!(!m.expand("hover").get());
    assert!(!m.expand("drawing.pen").get());

    // 用户操作：展开键盘页「显示」子卡、展开拖尾、展开全局页「快捷键」集合卡
    m.expand("key_display.display").set(true);
    m.expand("trail").set(true);
    m.expand("global.hotkey").set(true);

    let mut back = cfg.clone();
    assert!(m.apply_to(&mut back), "动过展开态就该报改动");
    assert_eq!(back.ui.expanded.get("key_display.display"), Some(&true));
    assert_eq!(back.ui.expanded.get("trail"), Some(&true));
    assert_eq!(back.ui.expanded.get("global.hotkey"), Some(&true));

    // 重开面板：一律从配置读回来
    let m2 = PanelModel::from_config(&back);
    assert!(
        m2.expand("key_display.display").get(),
        "「显示」子卡应保持展开"
    );
    assert!(m2.expand("trail").get(), "拖尾应保持展开");
    assert!(m2.expand("global.hotkey").get(), "「快捷键」卡应保持展开");
    assert!(
        !m2.expand("key_display.color").get(),
        "没动过的子卡仍是默认收起"
    );
    assert!(
        !m2.expand("key_display").get() && !m2.expand("key_display.pos").get(),
        "没动过的键盘页：父卡与「位置」子卡都仍是默认收起"
    );

    // 读回来后再原样 diff，不该再产生改动（配置是稳定态）
    let mut again = back.clone();
    assert!(!m2.apply_to(&mut again));
    assert_eq!(again, back);
}

/// 回到出厂默认时把键删掉：配置文件只留用户真改过的项。
#[test]
fn returning_to_default_drops_the_stored_key() {
    let cfg = Config::default();
    let m = PanelModel::from_config(&cfg);
    m.expand("hover").set(true);
    let mut back = cfg.clone();
    assert!(m.apply_to(&mut back));
    assert_eq!(back.ui.expanded.get("hover"), Some(&true));

    // 再收回去 → 与出厂默认一致 → 键应被删掉
    m.expand("hover").set(false);
    assert!(m.apply_to(&mut back), "从非默认回到默认也算改动");
    assert!(
        !back.ui.expanded.contains_key("hover"),
        "回到默认应删键，而不是存一个等于默认的值"
    );
}

/// ★ 虚拟键盘控件的面板 ↔ 配置往返：滑块装的是 0..=1，两端换算必须**抵消**。
///
/// 的事故：只做了"读"端没做"写"端（或反之），于是面板初值看着正常，
/// 拖一下滑块就把 0.xx 当成像素写进配置 —— 键帽大小一改，键盘缩成一小块。
/// 这条把"存进去的是真实量纲、读回来的是滑块比例"同时钉住。
/// ★ 回归锁（夜）：击键回显背景色出厂 `#00000040`，取色器必须**显示同一个串**。
///
/// 三套口径**必须完全一致**，混了就是"颜色悄悄错却不报错"：
///
/// - 配置数组是 **`[R, G, B, A]`**（`array_to_color` / `color_to_array` 与模块层
/// `rgba_to_argb` 三处一致）；
/// - **取色器显示**走 windui `Color::to_hex_string` = **`#RRGGBBAA`**（不透明时 6 位）——
/// 用户眼睛看到的就是这个，所以"出厂色"要按它校验；
/// - 写入**脚本参数 / 配置**的颜色串走 [`color_hex`]，同样是 **`#RRGGBBAA`**
/// （与 `Argb::parse_hex`、Lua `hex_to_rgb` 同一口径）。
///
/// ★ 之前第三条是 `#AARRGGBB`，于是 Lua 里"红 + 25% 透明"
/// （`default = "#FF000040"`）被读成不透明深蓝、标尺的 `#00FFCCBF` 被读成
/// 全透明——同一个颜色在面板上和屏幕上不是一个颜色。现在三处逐字节一致。
///
/// 写默认值时把 alpha 放首位（`[0x40, 0, 0, 0]`）会被读成"透明红"，面板显示
/// `#40000000` —— 正是那次实测被抓住的错误。
#[test]
fn key_display_bg_color_default_reads_as_the_picker_shows_it() {
    let cfg = Config::default();
    assert_eq!(cfg.key_display.bg_color, [0, 0, 0, 0x40], "[R,G,B,A]");
    let m = PanelModel::from_config(&cfg);
    let c = m.color_bg.get();
    assert_eq!(
        c.to_hex_string(),
        "#00000040",
        "取色器按 #RRGGBBAA 显示，出厂色应显示成 #00000040（不是 #40000000）"
    );
    // 落盘串也必须是同一个串（三处口径已统一：不再是 #AARRGGBB）。
    assert_eq!(color_hex(c), "#00000040", "#RRGGBBAA 口径");
    assert_eq!(
        crate::core::color::Argb::parse_hex("#00000040").map(|a| (a.r(), a.g(), a.b(), a.a())),
        Some((0, 0, 0, 0x40)),
        "解析回来还是黑 + alpha 0x40"
    );
    // 反向：面板原样读回 → 落盘不变（无伪差异）。
    let mut back = cfg.clone();
    assert!(!m.apply_to(&mut back), "没动过颜色就不该报改动");
    assert_eq!(back.key_display.bg_color, [0, 0, 0, 0x40]);
}

/// ★ 音频来源三态下标：初始化与保存是**互逆**的，且偏移量只有一处定义。
///
/// 旧实现里"开关"和"来源"是两个信号、偏移各写一遍（`i - 1`），改一处漏一处
/// 不会报错，只会把声音录成别的设备。这条用例把偏移钉在 `AUDIO_SRC_*` 上。
///
/// ★ 这条此前**根本没被执行** —— `#[test]` 被误放在了前面那条用例的
/// 文档块里（两个 `#[test]` 叠在同一个 fn 上），本体退化成死代码（编译器只报
/// "never used"，测试数里它一直是缺席的）。
#[test]
fn audio_source_index_roundtrips() {
    let devs: Vec<String> = vec!["麦克风 A".into(), "麦克风 B".into()];
    // 三态 → 下标
    assert_eq!(source_index(None, &devs), 0, "关闭 = 0");
    assert_eq!(source_index(Some(""), &devs), 1, "跟随默认 = 1");
    assert_eq!(
        source_index(Some("麦克风 B"), &devs),
        3,
        "第 2 台设备 = 下标 3"
    );
    // 下标 → 三态（必须回得来）
    assert_eq!(source_from_index(0, &devs), None);
    assert_eq!(source_from_index(1, &devs), Some(""));
    assert_eq!(source_from_index(2, &devs), Some("麦克风 A"));
    assert_eq!(source_from_index(3, &devs), Some("麦克风 B"));
    // 越界不写非法状态：按「跟随默认」兜底。
    assert_eq!(source_from_index(9, &devs), Some(""));
    // 配置里那台设备枚举不到时，要补进列表（否则下拉显示「关闭」→ 一保存就丢设置）。
    let mut gone: Vec<String> = vec!["麦克风 A".into()];
    keep_configured_device(&mut gone, "已拔掉的麦");
    assert_eq!(gone.len(), 2);
    assert_eq!(gone[1], "已拔掉的麦", "应追加到末尾，不能插在前面");
    assert_eq!(
        source_index(Some("已拔掉的麦"), &gone),
        3,
        "补进去之后仍应能定位到它（列表第 2 项 → 下标 2 + 1 = 3）"
    );
}

/// 「默认」这一项要标出当前跟的是哪台，并且**默认设备必须从可钉死的列表里消失**。
///
/// 背景（用户报）：配置里钉的设备恰好就是系统默认，于是下拉显示成
/// 「扬声器 (Realtek…)」，用户看不出这和「默认」是同一台，也看不出「默认」会跟随谁。
#[test]
fn default_device_is_named_and_excluded_from_the_list() {
    let def = DefaultDevice {
        full: "麦克风 (UGREEN CM379 USB Audio)".into(),
        short: "UGREEN CM379 USB Audio".into(),
    };
    let mut devs: Vec<String> = vec!["麦克风 A".into(), def.full.clone()];
    // 先补配置里钉的（若恰好是默认，补了也要被剔掉）
    keep_configured_device(&mut devs, &def.full);
    drop_default_device(&mut devs, Some(&def));
    assert_eq!(
        devs,
        vec!["麦克风 A".to_string()],
        "默认设备必须从列表里剔掉，否则和「默认 (…)」重复"
    );
    // 配置里钉的就是当前默认 → 显示成「默认」，而不是一台叫得出名字的设备。
    assert_eq!(
        source_index(Some(&def.full), &devs),
        AUDIO_SRC_DEFAULT,
        "钉的正好是当前默认时，应显示「默认」"
    );
    // 钉的是**别的**设备时照旧定位到它。
    assert_eq!(source_index(Some("麦克风 A"), &devs), AUDIO_SRC_DEVICE_BASE);
    // 没有默认端点时不能动列表（否则会把仅有的设备剔没）。
    let mut only: Vec<String> = vec!["麦克风 A".into()];
    drop_default_device(&mut only, None);
    assert_eq!(only.len(), 1);
    // 大小写不同也算同一台（Windows 设备名会随驱动换大小写）。
    let mut cased: Vec<String> = vec!["microphone (usb audio)".into()];
    drop_default_device(
        &mut cased,
        Some(&DefaultDevice {
            full: "Microphone (USB Audio)".into(),
            short: "USB Audio".into(),
        }),
    );
    assert!(cased.is_empty(), "比较应忽略大小写");
}

/// ★ 资产重扫后，所有"从目录扫出来"的下拉都走信号；否则面板不重开就看不到
/// 新拖尾 / 新点击效果 / 新声音 / 新虚拟键盘方案。
#[test]
fn asset_scanned_dropdowns_are_signal_driven() {
    let vk = include_str!("../pages/key_display.rs");
    assert!(
        vk.contains("m.vk_scheme_names") && vk.contains("m.vk_layout"),
        "虚拟键盘方案下拉必须绑信号"
    );
    assert!(
        vk.contains("Element::host_signal(m.vk_controls"),
        "虚拟键盘控件行必须随方案表信号重建"
    );
    let trail = include_str!("../pages/trail.rs");
    assert!(
        trail.contains(".title_dropdown_signal(m.ripple_choices, ks.combo)"),
        "点击效果下拉必须绑信号"
    );
    assert!(
        trail.contains("card::choice_row_signal("),
        "点击声音下拉必须绑信号"
    );
}

/// 重扫不能悄悄换掉用户选中的资产：按 id 重新定位，不按下标。
/// 分类排序：有 category 的按 mouse→picture→text→ai→未知分类先排；
/// **没有 category 的老脚本最后**，组内仍按原来的 id 顺序。
#[test]
fn cards_with_category_group_first_and_uncategorized_keep_id_order() {
    let dir = std::env::temp_dir().join(format!("curseen_card_order_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("scripts")).unwrap();
    let write = |name: &str, body: &str| {
        std::fs::write(dir.join("scripts").join(name), body).unwrap();
    };
    write(
        "z_unclassified.lua",
        "role = \"image\"
name = \"Z\"
",
    );
    write(
        "a_unclassified.lua",
        "role = \"image\"
name = \"A\"
",
    );
    write(
        "m_mouse.lua",
        "role = \"image\"
category = \"mouse\"
name = \"M\"
",
    );
    write(
        "p_picture.lua",
        "role = \"image\"
category = \"picture\"
name = \"P\"
",
    );
    write(
        "t_text.lua",
        "role = \"image\"
category = \"text\"
name = \"T\"
",
    );
    write(
        "i_ai.lua",
        "role = \"image\"
category = \"ai\"
name = \"I\"
",
    );
    write(
        "x_custom.lua",
        "role = \"image\"
category = \"zzz\"
name = \"X\"
",
    );

    let cards = build_lua_cards(&Config::default(), &dir);
    let ids: Vec<&str> = cards.iter().map(|c| c.id.as_str()).collect();
    assert_eq!(
        ids,
        vec![
            "scripts/m_mouse",
            "scripts/p_picture",
            "scripts/t_text",
            "scripts/i_ai",
            "scripts/x_custom",
            "scripts/a_unclassified",
            "scripts/z_unclassified",
        ],
        "分类卡片先排，无分类老脚本按 id 排最后"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn reload_asset_lists_keeps_selected_ids() {
    let cfg = Config::default();
    let mut m = PanelModel::from_config(&cfg);
    if m.catalog.display_names().len() > 2 {
        m.trail_effect.set(2);
    }
    if m.hover_catalog.display_names().len() > 1 {
        m.hover_type.set(1);
    }
    let trail = m.catalog.id_at(m.trail_effect.get());
    let hover = m.hover_catalog.id_at(m.hover_type.get());
    let vk = m.vk_schemes[m.vk_layout.get()].id.clone();
    let ks = m.ksound_catalog.id_at(m.ksound_script.get());
    let ripples: Vec<usize> = m.ripple.iter().map(|k| k.combo.get()).collect();
    let sounds: Vec<usize> = m.sound.iter().map(|k| k.combo.get()).collect();

    m.reload_asset_lists(&cfg);

    assert_eq!(m.catalog.id_at(m.trail_effect.get()), trail);
    assert_eq!(m.hover_catalog.id_at(m.hover_type.get()), hover);
    assert_eq!(m.vk_schemes[m.vk_layout.get()].id, vk);
    assert_eq!(m.ksound_catalog.id_at(m.ksound_script.get()), ks);
    assert_eq!(
        m.ripple.iter().map(|k| k.combo.get()).collect::<Vec<_>>(),
        ripples
    );
    assert_eq!(
        m.sound.iter().map(|k| k.combo.get()).collect::<Vec<_>>(),
        sounds
    );
}

#[test]
fn vk_color_control_writes_style_overrides_not_params() {
    use crate::modules::virtual_keyboard::vk_config::Bind;

    let cfg = Config::default();
    let m = PanelModel::from_config(&cfg);
    assert!(!m.vk_style_fixed.get(), "ansi_104 现在是普通布局");
    let style_id = m.vk_styles[m.vk_style.get()].id.clone();
    let group = m
        .vk_controls
        .get()
        .iter()
        .find(|sc| sc.scheme_id == "ansi_104")
        .cloned()
        .expect("应有 ansi_104 控件组");
    let fill = group
        .groups
        .iter()
        .flat_map(|g| g.items.iter())
        .find(|it| it.def.bind == Bind::StyleFill("key".into()))
        .expect("应有按键 · 键帽色控件");
    let VkControlSignal::Color(sig) = fill.sig else {
        panic!("键帽色应是取色器");
    };
    sig.set(Color::rgba(1, 2, 3, 255));
    let mut back = cfg.clone();
    assert!(m.apply_to(&mut back), "改色应产生改动");
    let ov = &back.virtual_keyboard.style_overrides[&style_id];
    assert_eq!(
        ov.get("roles.key.idle.fill"),
        Some(&ParamValue::Color(color_hex(sig.get())))
    );
    assert!(
        back.virtual_keyboard
            .params
            .get("ansi_104")
            .and_then(|p| p.get("tokens.fill"))
            .is_none(),
        "风格项不许再写进 params"
    );
    let m2 = PanelModel::from_config(&back);
    assert!(!m2.vk_style_fixed.get());
    assert_eq!(m2.vk_styles[m2.vk_style.get()].id, style_id);
}

/// ★ 回归钉桩：皮肤图下拉选「无（矢量绘制）」必须落**空串**——
/// 此前把中文标签本身当值写进配置（一个不可能存在的文件名），且
/// `style.rs` 依赖"空串 = 清掉继承链上的图"，标签串让该分支永不生效。
#[test]
fn vk_skin_choice_first_option_writes_empty_string_not_label() {
    use crate::modules::virtual_keyboard::vk_config::Bind;

    let mut cfg = Config::default();
    cfg.virtual_keyboard.style = "skin-ddnet".into();
    let m = PanelModel::from_config(&cfg);
    let group = m
        .vk_controls
        .get()
        .iter()
        .find(|sc| sc.scheme_id == "ansi_104")
        .cloned()
        .expect("应有 ansi_104 控件组");
    let item = group
        .groups
        .iter()
        .flat_map(|g| g.items.iter())
        .find(|it| matches!(it.def.bind, Bind::StyleSkinImage(_)))
        .expect("ddnet 声明了皮肤图，应有下拉");
    let (sig, options) = match &item.sig {
        VkControlSignal::Choice(s, o) => (*s, (*o).clone()),
        _ => panic!("皮肤图应为下拉控件"),
    };
    assert_eq!(options[0], "无（矢量绘制）");
    sig.set(0);
    let mut back = cfg.clone();
    assert!(m.apply_to(&mut back), "选「无」应产生改动");
    let ov = &back.virtual_keyboard.style_overrides["skin-ddnet"];
    assert_eq!(
        ov.get("roles.key.idle.image"),
        Some(&ParamValue::Str(String::new())),
        "「无」必须落空串，不能落标签"
    );
}

/// ★ 用户口径：全局卡要有「整体色相」滑条，写进 params 的
/// defaults.hueShift，出厂 0；改它对风格覆盖与其它布局不产生副作用。
#[test]
fn vk_global_hue_slider_writes_params_and_keeps_overrides() {
    use crate::modules::virtual_keyboard::vk_config::Bind;

    let cfg = Config::default();
    let m = PanelModel::from_config(&cfg);
    let sc = m.vk_controls.get().first().expect("应有控件组").clone();
    let item = sc
        .basic
        .iter()
        .find(|it| it.def.bind == Bind::HueShift)
        .expect("全局卡应有「整体色相」");
    let VkControlSignal::Range(sig, _) = item.sig else {
        panic!("色相应是滑条");
    };
    assert!((sig.get() - 0.5).abs() < 1e-6, "出厂色相 0（滑块居中）");
    sig.set(0.75); // -180..=180 → +90
    let mut back = cfg.clone();
    assert!(m.apply_to(&mut back), "改色相应产生配置改动");
    let got = back
        .virtual_keyboard
        .params
        .values()
        .next()
        .and_then(|m| m.get("defaults.hueShift"));
    assert!(
        matches!(got, Some(ParamValue::Float(h)) if (*h - 90.0).abs() < 1e-6),
        "色相写入 params[布局].defaults.hueShift：{got:?}"
    );
    assert!(
        back.virtual_keyboard.style_overrides.is_empty(),
        "色相是全局视觉变换，不该污染逐风格覆盖"
    );
}

/// ★ 用户口径：描边色必须能在面板里选，而不是只能改风格 JSON；
/// 仅在有皮肤图的键上出现，全透明即关闭。
#[test]
fn vk_skin_outline_color_is_editable_and_only_on_skin_styles() {
    use crate::modules::virtual_keyboard::vk_config::Bind;

    assert_eq!(
        Bind::parse("roles.key.idle.text_outline"),
        Some(Bind::StyleOutline("key".into()))
    );
    let mut cfg = Config::default();
    cfg.virtual_keyboard.style = "skin-ddnet".into();
    let m = PanelModel::from_config(&cfg);
    let sc = m
        .vk_controls
        .get()
        .iter()
        .find(|sc| sc.scheme_id == "ansi_104")
        .cloned()
        .expect("应有 ansi_104 控件组");
    let item = sc
        .basic
        .iter()
        .chain(sc.groups.iter().flat_map(|g| g.items.iter()))
        .find(|it| it.def.bind == Bind::StyleOutline("key".into()))
        .expect("皮肤-ddnet 应有「文字描边色」取色器");
    assert!(
        !sc.basic
            .iter()
            .chain(sc.groups.iter().flat_map(|g| g.items.iter()))
            .any(|it| matches!(&it.def.bind, Bind::StylePress(r) if r == "key"),),
        "皮肤风格的按键卡不该有「按下色」（实色叠层遮蔽图案，用户拍板废弃）"
    );
    assert!(
        sc.basic
            .iter()
            .chain(sc.groups.iter().flat_map(|g| g.items.iter()))
            .any(|it| it.def.bind == Bind::PressHue),
        "皮肤-ddnet 应有「按下色相偏移」（overall 声明，整体卡）"
    );
    let VkControlSignal::Color(sig) = item.sig else {
        panic!("描边色应是取色器");
    };
    sig.set(Color::rgba(200, 10, 20, 255));
    let mut back = cfg.clone();
    assert!(m.apply_to(&mut back), "改描边色应产生配置改动");
    assert_eq!(
        back.virtual_keyboard.style_overrides["skin-ddnet"].get("roles.key.idle.text_outline"),
        Some(&ParamValue::Color(color_hex(sig.get())))
    );

    let plain = PanelModel::from_config(&Config::default());
    let has_outline_control = plain.vk_controls.get().iter().any(|sc| {
        sc.basic
            .iter()
            .chain(sc.groups.iter().flat_map(|g| g.items.iter()))
            .any(|it| matches!(it.def.bind, Bind::StyleOutline(_)))
    });
    assert!(!has_outline_control, "矢量风格不该出现描边色控件");
}

/// ★ 用户实测（截图）：已把 ddnet 皮肤图换成 generic.svg、文字色改黄、
/// 四边切边 50 的这套配置里，「文字描边色」仍必须在按键卡上。
#[test]
fn vk_skin_outline_survives_user_ddnet_overrides() {
    use crate::modules::virtual_keyboard::vk_config::Bind;
    use std::collections::BTreeMap;

    let mut cfg = Config::default();
    cfg.virtual_keyboard.style = "skin-ddnet".into();
    cfg.virtual_keyboard.style_overrides.insert(
        "skin-ddnet".into(),
        [
            (
                "roles.key.idle.image".to_string(),
                ParamValue::Str("generic.svg".into()),
            ),
            (
                "roles.key.idle.text".to_string(),
                ParamValue::Color("#FBFF00FF".into()),
            ),
            (
                "roles.key.idle.slice_left".to_string(),
                ParamValue::Float(50.0),
            ),
        ]
        .into_iter()
        .collect::<BTreeMap<_, _>>(),
    );
    let m = PanelModel::from_config(&cfg);
    let has = m.vk_controls.get().iter().any(|sc| {
        sc.basic
            .iter()
            .chain(sc.groups.iter().flat_map(|g| g.items.iter()))
            .any(|it| it.def.bind == Bind::StyleOutline("key".into()))
    });
    assert!(has, "用户当前 ddnet 覆盖配置下也应看到「文字描边色」");
}

/// ★ 用户实测：手放的皮肤图不在下拉扫描结果里时，首帧不得把它改成「无」。
/// 起 froghat.svg 已随包收录进下拉，改用从未存在的手放名继续钉这条路径。
#[test]
fn vk_unlisted_skin_choice_survives_first_apply() {
    let mut cfg = Config::default();
    cfg.virtual_keyboard.style = "skin-ddnet".into();
    cfg.virtual_keyboard.style_overrides.insert(
        "skin-ddnet".into(),
        [(
            "roles.key.idle.image".to_string(),
            ParamValue::Str("hand_made.svg".into()),
        )]
        .into_iter()
        .collect(),
    );
    let m = PanelModel::from_config(&cfg);
    let mut back = cfg.clone();
    let changed = m.apply_to(&mut back);
    assert!(
        !changed,
        "未知下拉现值不该在首帧被改成「无」并每帧 bump config_version；\
         before={:?} after={:?}",
        cfg.virtual_keyboard.style_overrides, back.virtual_keyboard.style_overrides
    );
    assert_eq!(
        back.virtual_keyboard.style_overrides["skin-ddnet"].get("roles.key.idle.image"),
        Some(&ParamValue::Str("hand_made.svg".into()))
    );
}

/// ★ 用户口径：切布局不重置风格设置；只有切风格才刷回默认。
#[test]
fn vk_switching_layout_keeps_style_overrides() {
    use crate::modules::virtual_keyboard::vk_config::Bind;

    let mut cfg = Config::default();
    cfg.virtual_keyboard.style = "curseen_default".into();
    let m = PanelModel::from_config(&cfg);
    // 先在当前布局（ansi_104）把「键间空隙」拖到 9，落盘成风格覆盖。
    let sc = m
        .vk_controls
        .get()
        .iter()
        .find(|sc| sc.scheme_id == "ansi_104")
        .cloned()
        .expect("应有 ansi_104 控件组");
    let gap = sc
        .groups
        .iter()
        .flat_map(|g| g.items.iter())
        .find(|it| it.def.bind == Bind::Gap)
        .expect("应有键间空隙控件");
    let VkControlSignal::Range(sig, _) = gap.sig else {
        panic!("键间空隙应是滑块");
    };
    sig.set(gap.def.kind.to_slider(9.0));
    let mut back = cfg.clone();
    assert!(m.apply_to(&mut back), "调滑条应产生配置改动");
    assert_eq!(
        back.virtual_keyboard.style_overrides["curseen_default"].get("tokens.gap"),
        Some(&ParamValue::Float(9.0)),
    );

    // 再切到另一个布局：那份控件是建面板时的旧信号（还是默认 0）。
    let idx = m
        .vk_schemes
        .iter()
        .position(|e| e.id == "ansi_60")
        .expect("应有 ansi_60 布局");
    m.vk_layout.set(idx);
    let mut back2 = back.clone();
    assert!(m.apply_to(&mut back2), "切布局应产生配置改动");
    assert_eq!(
        back2.virtual_keyboard.style_overrides["curseen_default"].get("tokens.gap"),
        Some(&ParamValue::Float(9.0)),
        "切布局不得把已保存的风格覆盖当成回到默认而删掉"
    );
}

/// ★ 同上口径的窗口项版本：每个布局的 params 桶互不干涉。
#[test]
fn vk_switching_layout_preserves_other_layout_params() {
    let mut cfg = Config::default();
    cfg.virtual_keyboard.params.insert(
        "ansi_104".into(),
        [("defaults.scale".to_string(), ParamValue::Float(1.5))]
            .into_iter()
            .collect(),
    );
    let m = PanelModel::from_config(&cfg);
    let idx = m
        .vk_schemes
        .iter()
        .position(|e| e.id == "ansi_60")
        .expect("应有 ansi_60 布局");
    m.vk_layout.set(idx);
    let mut back = cfg.clone();
    assert!(m.apply_to(&mut back), "切布局应产生配置改动");
    assert!(
        back.virtual_keyboard.params.contains_key("ansi_104"),
        "切到别的布局不得清掉原布局的窗口项覆盖"
    );
}

#[test]
fn vk_switching_style_resets_target_overrides_to_defaults() {
    use crate::modules::virtual_keyboard::vk_config::Bind;

    let mut cfg = Config::default();
    cfg.virtual_keyboard.style = "curseen_default".into();
    // 两个风格各自有旧覆盖：切换只清目标风格，另一个必须原样保留。
    cfg.virtual_keyboard.style_overrides.insert(
        "curseen_default".into(),
        [("tokens.gap".to_string(), ParamValue::Float(9.0))]
            .into_iter()
            .collect(),
    );
    cfg.virtual_keyboard.style_overrides.insert(
        "ansi_dual".into(),
        [
            ("tokens.gap".to_string(), ParamValue::Float(17.0)),
            ("tokens.radius".to_string(), ParamValue::Float(13.0)),
        ]
        .into_iter()
        .collect(),
    );
    let m = PanelModel::from_config(&cfg);
    let idx = m
        .vk_styles
        .iter()
        .position(|e| e.id == "ansi_dual")
        .expect("应有 ansi_dual 风格");
    m.vk_style.set(idx);
    let mut back = cfg.clone();
    assert!(m.apply_to(&mut back), "切风格应产生配置改动");
    assert_eq!(back.virtual_keyboard.style, "ansi_dual");
    assert!(
        !back
            .virtual_keyboard
            .style_overrides
            .contains_key("ansi_dual"),
        "切换目标风格的旧覆盖必须清掉，参数应回到风格默认"
    );
    assert!(
        back.virtual_keyboard
            .style_overrides
            .contains_key("curseen_default"),
        "其他风格的覆盖不该被误清"
    );
    // 重建后的控件当前值必须回到 ansi_dual 声明的 gap=0，而不是旧覆盖 17。
    let sc = m
        .vk_controls
        .get()
        .iter()
        .find(|sc| sc.scheme_id == "ansi_104")
        .cloned()
        .expect("应有 ansi_104 控件组");
    let gap = sc
        .groups
        .iter()
        .flat_map(|g| g.items.iter())
        .find(|it| it.def.bind == Bind::Gap)
        .expect("应有键间空隙控件");
    assert_eq!(gap.def.default, ParamValue::Float(0.0));

    // 再切回原风格，同样从默认开始（不是只清第一次进入的风格）。
    let back_idx = m
        .vk_styles
        .iter()
        .position(|e| e.id == "curseen_default")
        .expect("应有 curseen_default 风格");
    m.vk_style.set(back_idx);
    let mut back2 = back.clone();
    assert!(m.apply_to(&mut back2));
    assert!(
        !back2
            .virtual_keyboard
            .style_overrides
            .contains_key("curseen_default"),
        "每次切回风格都应回到默认"
    );
}

#[test]
fn vk_group_cards_follow_style_roles() {
    use crate::modules::virtual_keyboard::vk_config::Bind;

    let mut cfg = Config::default();
    cfg.virtual_keyboard.style = "ansi_dual".into();
    let m = PanelModel::from_config(&cfg);
    let sc = m
        .vk_controls
        .get()
        .iter()
        .find(|sc| sc.scheme_id == "ansi_104")
        .cloned()
        .expect("应有 ansi_104 控件组");
    for bind in [Bind::Opacity, Bind::Highlight, Bind::Scale] {
        assert!(
            sc.basic.iter().any(|it| it.def.bind == bind),
            "全局卡缺少 {bind:?}"
        );
    }
    assert!(
        !sc.basic.iter().any(|it| it.def.bind == Bind::KeySize),
        "键帽大小由风格定义，应进整体卡"
    );
    let labels: Vec<&str> = sc.groups.iter().map(|g| g.label.as_str()).collect();
    assert_eq!(
        labels,
        vec!["整体", "按键", "功能键", "鼠标"],
        "双色按语义只有 key / key.function / mouse 三组；鼠标不因 104 没鼠标键而隐藏"
    );
    for g in &sc.groups {
        for it in &g.items {
            assert!(
                !it.def.label.contains(&g.label),
                "组卡标题已经写了「{}」，行名不该重复前缀：{}",
                g.label,
                it.def.label
            );
        }
    }
    let overall = sc
        .groups
        .iter()
        .find(|g| g.key == "overall")
        .expect("整体组");
    for bind in [Bind::KeySize, Bind::Gap] {
        assert!(
            overall.items.iter().any(|it| it.def.bind == bind),
            "整体卡缺少 {bind:?}"
        );
    }
    assert!(
        sc.basic.iter().any(|it| it.def.bind == Bind::Scale),
        "缩放是全局项，应出现在风格/位置/窗口卡"
    );
    assert!(
        !overall.items.iter().any(|it| it.def.bind.is_color()),
        "有分组时整体不该出现颜色控件"
    );

    cfg.virtual_keyboard.style = "curseen_default".into();
    let m = PanelModel::from_config(&cfg);
    let sc = m
        .vk_controls
        .get()
        .iter()
        .find(|sc| sc.scheme_id == "ansi_104")
        .cloned()
        .expect("同上");
    assert_eq!(
        sc.groups
            .iter()
            .map(|g| g.label.as_str())
            .collect::<Vec<_>>(),
        vec!["整体", "按键", "鼠标"],
        "出厂风格声明 key + mouse 两组"
    );
    let overall = sc
        .groups
        .iter()
        .find(|g| g.key == "overall")
        .expect("整体组");
    assert!(
        !overall.items.iter().any(|it| it.def.bind.is_color()),
        "角色已声明颜色，整体不该再出会被覆盖的颜色控件"
    );
}

#[test]
fn vk_group_color_reaches_only_that_role() {
    use crate::modules::virtual_keyboard::vk_config::{Bind, StyleState, VkConfig};

    let mut cfg = Config::default();
    cfg.virtual_keyboard.style = "ansi_dual".into();
    let m = PanelModel::from_config(&cfg);
    let sc = m
        .vk_controls
        .get()
        .iter()
        .find(|sc| sc.scheme_id == "ansi_104")
        .cloned()
        .expect("应有 ansi_104 控件组");
    let alpha = sc
        .groups
        .iter()
        .find(|g| g.key == "key")
        .expect("应有按键分组");
    let fill = alpha
        .items
        .iter()
        .find(|it| it.def.bind == Bind::StyleFill("key".into()))
        .expect("按键组应有键帽色");
    let VkControlSignal::Color(sig) = fill.sig else {
        panic!("键帽色应是取色器");
    };
    sig.set(Color::rgba(255, 0, 0, 255));
    let mut back = cfg.clone();
    assert!(m.apply_to(&mut back), "改分组颜色应产生改动");
    let ov = &back.virtual_keyboard.style_overrides["ansi_dual"];
    assert_eq!(
        ov.get("roles.key.idle.fill"),
        Some(&ParamValue::Color(color_hex(sig.get())))
    );
    let root = crate::core::paths::keyboard_asset_dir();
    let catalog = crate::modules::virtual_keyboard::registry::load_catalog(&root);
    let vc = VkConfig::load_with_catalog(&back.virtual_keyboard, &catalog);
    let alpha_key = vc
        .layout()
        .rows
        .iter()
        .flat_map(|r| r.keys.iter())
        .find(|k| k.role == "key.input.alpha")
        .expect("应有一颗字母键");
    let function_key = vc
        .layout()
        .rows
        .iter()
        .flat_map(|r| r.keys.iter())
        .find(|k| k.role.starts_with("key.function"))
        .expect("应有一颗功能键");
    let red = Argb::parse_hex(&color_hex(sig.get())).expect("色值");
    assert_eq!(vc.resolve_style(alpha_key, StyleState::Idle).fill, red);
    assert_ne!(
        vc.resolve_style(function_key, StyleState::Idle).fill,
        red,
        "key 的覆盖不能串到 key.function"
    );
}

#[test]
fn vk_slider_roundtrip_preserves_the_value() {
    use crate::modules::virtual_keyboard::vk_config::Bind;

    let cfg = Config::default();
    let m = PanelModel::from_config(&cfg);
    let controls = m.vk_controls.get();
    let group = controls
        .iter()
        .find(|sc| sc.scheme_id == "ansi_104")
        .expect("出厂 104 方案应在控件列表里");
    let ks = group
        .groups
        .iter()
        .find(|g| g.key == "overall")
        .and_then(|g| g.items.iter().find(|it| it.def.bind == Bind::KeySize))
        .expect("应有键帽大小控件");
    let VkControlSignal::Range(sig, _) = ks.sig else {
        panic!("键帽大小应是滑块");
    };

    // 初值 = 默认值归一化后的位置（漏算时这里会是 1.0 顶格）。
    let dflt = ks.def.default.as_f32().expect("默认值应是数值");
    let at = ks.def.kind.to_slider(dflt);
    assert!(
        (sig.get() - at).abs() < 1e-6,
        "初值应是默认值的归一化位置 {at}，实际 {}",
        sig.get()
    );

    // 滑到 80%：期望值按量程算（不写死，量程改了这条跟着走），吸附 step 1。
    let expect = ks.def.kind.from_slider(0.8);
    sig.set(0.8);
    let mut back = cfg.clone();
    assert!(m.apply_to(&mut back), "改了控件应报改动");
    let saved = back
        .virtual_keyboard
        .style_overrides
        .get(&back.virtual_keyboard.style)
        .and_then(|p| p.get(&ks.def.id));
    assert_eq!(
        saved,
        Some(&ParamValue::Float(expect)),
        "存进配置的必须是真实像素 {expect}，不是滑块位置 0.8"
    );

    // 再读回来：滑块位置该在 0.8 附近（漏算读端会变成 79 → 顶格）。
    let m2 = PanelModel::from_config(&back);
    let controls2 = m2.vk_controls.get();
    let g2 = controls2
        .iter()
        .find(|sc| sc.scheme_id == "ansi_104")
        .expect("同上");
    let ks2 = g2
        .groups
        .iter()
        .find(|g| g.key == "overall")
        .and_then(|g| g.items.iter().find(|it| it.def.bind == Bind::KeySize))
        .expect("同上");
    let VkControlSignal::Range(sig2, _) = ks2.sig else {
        panic!("键帽大小应是滑块");
    };
    assert!(
        (sig2.get() - 0.8).abs() < 0.01,
        "读回来滑块应在 0.8 附近，实际 {}",
        sig2.get()
    );
}

/// ★ 虚拟键盘全局卡（风格/位置/窗口）的滑条与输入框**必须同进同退**（用户实测报的：
/// 拖滑条有效果，右边输入框的数字纹丝不动）。
///
/// 根因：那一支 Range 手写了一份"谁赢"的判据，抄漏了两点 ——
/// ① 滑条动了**不回写**镜像文本（就是用户看到的症状）；
/// ② 基准取的是**方案默认**而不是配置现值，于是"拖过一次之后再往输入框打字"
/// 永远被判成滑条赢（第二个 bug，用户还没撞上）。
/// 现在走 `slider_pair_sync` 正本，这两条由它统一保证。
#[test]
fn vk_slider_drags_write_back_the_input_box_and_typing_still_wins() {
    use crate::modules::virtual_keyboard::vk_config::{Bind, ControlKind};

    let cfg = Config::default();
    let m = PanelModel::from_config(&cfg);
    let controls = m.vk_controls.get();
    let ks = controls
        .iter()
        .find(|sc| sc.scheme_id == "ansi_104")
        .and_then(|sc| sc.groups.iter().find(|g| g.key == "overall"))
        .and_then(|g| g.items.iter().find(|it| it.def.bind == Bind::KeySize))
        .expect("出厂 104 方案应有键帽大小控件");
    let VkControlSignal::Range(sig, text) = ks.sig else {
        panic!("键帽大小应是滑块三件套");
    };
    let (min, max, step, decimals) = match ks.def.kind {
        ControlKind::Range {
            min,
            max,
            step,
            decimals,
            ..
        } => (min, max, step, decimals),
        _ => panic!("键帽大小应是 Range"),
    };
    let saved = |c: &Config| {
        c.virtual_keyboard
            .style_overrides
            .get(&c.virtual_keyboard.style)
            .and_then(|p| p.get(&ks.def.id))
            .and_then(|v| v.as_f32())
    };

    // ① 拖滑条 → 输入框必须跟着变（本条就是用户报的那个症状）。
    let typed_before = text.get();
    sig.set(0.8);
    let mut back = cfg.clone();
    assert!(m.apply_to(&mut back), "拖滑条应产生一次改动");
    let dragged = ks.def.kind.from_slider(0.8);
    assert_eq!(
        text.get(),
        format!("{:.*}", decimals as usize, dragged),
        "滑条动后输入框必须回写成新值（原样 {}）",
        typed_before
    );

    // ② 拖过之后再往输入框打字，仍然要生效（基准若是方案默认，这一步会失效）。
    let typed = (min + (max - min) * 0.4).round();
    assert!(
        (typed - dragged).abs() > 1.0,
        "用例前提：键入值 {} 要与滑条值 {} 不同",
        typed,
        dragged
    );
    text.set(format!("{:.0}", typed));
    let mut back2 = back.clone();
    assert!(m.apply_to(&mut back2), "输入框键入应产生一次改动");
    assert_eq!(
        saved(&back2),
        Some(quantize(typed, min, max, step, decimals)),
        "拖过滑条之后键入仍必须生效（旧实现会停在滑条值 {dragged}）"
    );
    // 滑条也要跟着输入框跳过去（三件套的两侧永远一致）。
    let at = v2s(quantize(typed, min, max, step, decimals), min, max);
    assert!(
        (sig.get() - at).abs() < 1e-4,
        "文本赢后滑条应跳到 {at}，实际 {}",
        sig.get()
    );

    // ③ 收敛：同一状态再对账一次不得改写（`model_no_spurious_change` 的专项版）。
    let mut back3 = back2.clone();
    assert!(!m.apply_to(&mut back3), "对账必须收敛");
    assert_eq!(back3, back2);
}

/// ★ **默认值只准有一个来源**。界面控件过去各自写一遍"缺键怎么兜"
/// （`raw.and_then(as_bool).unwrap_or_else(|| p.default…)`），脚本侧则什么都拿不到，
/// 于是同一个 `schema()` 有两种答案。现在两边都走 `ParamDef::value_or_default`。
///
/// 这格读的是**产品真入口**（`cell_from_param` = 脚本页/特效页那一片控件的构造函数），
/// 比的是"界面显示的初值 == 交棒给脚本的那一份默认值"，逐档类型各一格。
/// 两边将来任何一处改动都会在这里翻红——这条判据买的就是"飘"本身。
#[test]
fn the_ui_initial_value_is_the_default_the_script_gets() {
    use crate::scripting::ParamType;
    let empty: HashMap<String, serde_json::Value> = HashMap::new();
    // 每档各配一个**类型对得上**的 `default`（脚本写了 `default` 的那一档走声明值）。
    // ★ 刻意不测"default 与声明类型不符"：那种时候 UI 交 `as_xxx().unwrap_or(…)`、
    // 宿主交那个不符的值——两边都没承诺过，测它等于**当场发明第三条规则**，
    // 而不是核对现有的一条。
    let typed: Vec<(ParamType, serde_json::Value)> = vec![
        (ParamType::Bool, serde_json::json!(true)),
        (ParamType::Int, serde_json::json!(4)),
        (ParamType::Float, serde_json::json!(4.5)),
        (ParamType::Choice, serde_json::json!("zzz")),
        (ParamType::Color, serde_json::json!("#00FF00")),
        (ParamType::Sound, serde_json::json!("ding")),
        (ParamType::Folder, serde_json::json!("D:/x")),
        (ParamType::Str, serde_json::json!("s")),
        (ParamType::File, serde_json::json!("D:/x.png")),
        (ParamType::Hotkey, serde_json::json!("Ctrl+F9")),
        (ParamType::Image, serde_json::json!("D:/x.png")),
    ];
    for (t, declared) in typed {
        // 两遍：脚本"没写 default"（走类型兜底）与"写了 default"（走声明值）——
        // 只测后者会漏掉 `default_value()` 里那半条兜底规则。
        for d in [serde_json::Value::Null, declared] {
            let p = ParamDef {
                key: "k".to_string(),
                label: "K".to_string(),
                ptype: t,
                min: 1.0,
                max: 9.0,
                step: 0.5,
                default: d.clone(),
                choices: vec!["7".to_string()],
                choice_labels: Vec::new(),
                group: String::new(),
                alpha: true,
            };
            let want = p.value_or_default(None);
            let cell = cell_from_param(&p, &empty);
            assert_eq!(
                cell.initial(),
                &want,
                "{t:?} 档（default＝{d:?}）：界面初值与脚本默认值不是同一个来源"
            );
        }
    }
}

/// ★ 整张配置的黄金快照：
/// 现有测试都是逐字段抽查，这条把 `from_config → apply_to` 的"零操作不改配置"
/// 钉在**全 Config 的 JSON** 上——任何字段漏读、写反、被默认值覆盖都会红。
#[test]
fn panel_zero_operation_apply_keeps_the_whole_config() {
    let cfg = Config::default();
    let before = serde_json::to_value(&cfg).unwrap();
    let m = PanelModel::from_config(&cfg);
    let mut back = cfg;
    assert!(
        !m.apply_to(&mut back),
        "出厂配置经面板一轮 diff 不该报告任何改动"
    );
    assert_eq!(
        serde_json::to_value(&back).unwrap(),
        before,
        "整张配置逐字段不变（黄金快照）"
    );
}

/// ★ 桌宠「组合方案」下拉契约（2026-12-09 用户口径）：选项 = 对应目录里的文件名，
/// 随包默认就叫 `default`，不再插「默认（随包 xxx）」长标签；配置 id 就是选项名，
/// 下标按 id 定位（无 +1 偏移）。目录监听重扫后按 id 保住选中项。
#[test]
fn keyboard_pet_choices_are_plain_file_stems_with_default_first() {
    use crate::ui::model::helpers::KeyboardPetAssetKind;
    let kinds = [
        KeyboardPetAssetKind::Skin,
        KeyboardPetAssetKind::Behavior,
        KeyboardPetAssetKind::Weapon,
        KeyboardPetAssetKind::Emote,
        KeyboardPetAssetKind::Particle,
    ];
    for (ki, kind) in kinds.into_iter().enumerate() {
        let names = keyboard_pet_choices(kind);
        assert!(
            names.iter().any(|n| n == "default"),
            "第{ki}类 随包默认应叫 default，实际 {names:?}"
        );
        assert!(
            names.iter().all(|n| !n.contains("随包") && !n.contains("默认")),
            "第{ki}类 下拉不该再出现长标签：{names:?}"
        );
        // 首项即 default：**显式钉死**（不再是"排序恰好在前"）——2026-12-09 加进
        // 官方皮肤 `P_Panda_OneTwo` 后，大写 P 按字节序排在小写 d 之前，靠排序会翻车。
        assert_eq!(names[0], "default", "第{ki}类 随包 default 应排在首位");
        // ★ 资产目录本身（weapons/emotes/particles…）不能被旧版"一目录一套皮肤"
        // 的兼容逻辑误列成皮肤选项——那是 2026-12-09 真实踩过的假选项 bug。
        assert!(
            !names.iter().any(|n| matches!(n.as_str(), "weapons" | "emotes" | "particles" | "behaviors")),
            "第{ki}类 不该把资产目录名当选项：{names:?}"
        );
        assert_eq!(
            keyboard_pet_asset_index(kind, "default"),
            0,
            "第{ki}类 default id 应定位到第一项"
        );
    }
    // 老配置空串（未迁移）也落到 default，不会指到别的方案。
    assert_eq!(
        keyboard_pet_asset_index(KeyboardPetAssetKind::Weapon, ""),
        0
    );

    // ★ 2026-12-20：id 仍是目录文件名（写回配置/加载用），面板显示名单独映射。
    let behavior_ids = keyboard_pet_choices(KeyboardPetAssetKind::Behavior);
    assert_eq!(behavior_ids, vec!["default", "typing_only"], "随包行为方案只留日常与仅打字");
    assert_eq!(
        keyboard_pet_choice_labels(KeyboardPetAssetKind::Behavior, &behavior_ids),
        vec!["日常", "仅打字"],
        "行为方案下拉显示友好名"
    );
    let skin_ids = keyboard_pet_choices(KeyboardPetAssetKind::Skin);
    let skin_labels = keyboard_pet_choice_labels(KeyboardPetAssetKind::Skin, &skin_ids);
    let default_skin_at = skin_ids.iter().position(|s| s == "default").expect("皮肤 default");
    assert_eq!(skin_labels[default_skin_at], "默认Tee", "皮肤 default 用原版默认 Tee 的名字");
    assert!(skin_ids.iter().any(|s| s == "twintri"), "原版具名皮肤照常保留");
    for kind in [
        KeyboardPetAssetKind::Weapon,
        KeyboardPetAssetKind::Emote,
        KeyboardPetAssetKind::Particle,
    ] {
        let ids = keyboard_pet_choices(kind);
        assert_eq!(ids, vec!["default"]);
        assert_eq!(
            keyboard_pet_choice_labels(kind, &ids),
            vec!["DDNet原版"],
            "DDNet 三类图集的 default 显示为 DDNet原版"
        );
    }
    // 用户自备文件不被改名，照常显示 id。
    assert_eq!(keyboard_pet_asset_label(KeyboardPetAssetKind::Behavior, "my_pet"), "my_pet");
    assert_eq!(keyboard_pet_asset_label(KeyboardPetAssetKind::Skin, "my_tee"), "my_tee");
}

/// ★ 桌宠布局池与虚拟键盘**合一**（2026-12-14 用户拍板，推翻 2026-12-09 的文件级解耦）：
/// 桌宠下拉与 vk 同源 `scheme_list`（同一份 `assets/Keyboard/layouts/`），
/// 桌宠自己的 layouts 目录已删除；`game` 共享版以桌宠调过的小鼠标为准。
#[test]
fn pet_layout_pool_is_shared_with_vk() {
    let schemes = crate::modules::virtual_keyboard::vk_config::scheme_list();
    assert!(!schemes.is_empty(), "共享布局池应有随包布局");
    for id in ["game", "ansi_104", "ansi_60", "ansi_60_mouse"] {
        assert!(
            schemes.iter().any(|e| e.id == id),
            "共享布局 {id} 必须在 Keyboard/layouts/ 里"
        );
    }
    // ★ 2026-12-16 目录合一：两个旧资产目录（与更早的 DeskPet）都不该再出现在仓库里，
    // 七个子目录必须平级齐全（一把下拉一个目录）。
    let assets_root = crate::core::paths::asset_dir("");
    for legacy in ["VirtualKeyboards", "KeyboardPet", "DeskPet"] {
        assert!(
            !assets_root.join(legacy).exists(),
            "旧键盘资产目录 {legacy} 应已并入 Keyboard/"
        );
    }
    let vk_root = crate::core::paths::keyboard_asset_dir();
    for sub in [
        "layouts",
        "styles",
        "skins",
        "behaviors",
        "weapons",
        "emotes",
        "particles",
    ] {
        assert!(
            vk_root.join(sub).is_dir(),
            "Keyboard/{sub} 必须存在（一把下拉一个目录）"
        );
    }
    let disk = std::fs::read_dir(vk_root.join("layouts"))
        .map(|rd| rd.filter_map(|e| e.ok()).count())
        .unwrap_or(0);
    assert!(
        disk >= schemes.len(),
        "vk 下拉来自磁盘布局（可减内置项），不应多于磁盘文件数"
    );
}

/// 工坊 HTML 已删除（2026-12-09），面板不应再有入口，源码也不该引用其路径函数。
#[test]
fn keyboard_pet_workshop_is_removed() {
    let html = crate::core::paths::keyboard_asset_dir().join("键盘桌宠工坊.html");
    assert!(!html.exists(), "工坊 HTML 应从随包目录移除");
    let page = include_str!("../pages/key_display.rs");
    assert!(
        !page.contains("键盘桌宠工坊"),
        "面板不应再保留已删工具的入口"
    );
}

/// 目录监听重扫：往列表里插入新 id 后，按 cfg 里的 id 重新定位，选中项不能被换掉。
#[test]
fn reload_asset_lists_keeps_keyboard_pet_selection_by_id() {
    let mut cfg = Config::default();
    cfg.keyboard_pet.skin = "twintri".into();
    cfg.keyboard_pet.behavior = "default".into();
    cfg.keyboard_pet.weapon_sheet = "default".into();
    cfg.keyboard_pet.emote_sheet = "default".into();
    cfg.keyboard_pet.particle_sheet = "default".into();
    let mut m = PanelModel::from_config(&cfg);
    // 记下当前选中的皮肤 id（twintri 在 default 之后）。
    let skin_idx = m.keyboard_pet_skin.get();
    let skin_id = m.keyboard_pet_skin_names.get()[skin_idx].clone();
    assert_eq!(skin_id, "twintri");

    m.reload_asset_lists(&cfg);

    let after_idx = m.keyboard_pet_skin.get();
    assert_eq!(m.keyboard_pet_skin_names.get()[after_idx], skin_id);
    assert_eq!(m.keyboard_pet_behavior_names.get()[m.keyboard_pet_behavior.get()], "default");
    assert_eq!(
        m.keyboard_pet_weapon_sheet_names.get()[m.keyboard_pet_weapon_sheet.get()],
        "default"
    );
    assert_eq!(
        m.keyboard_pet_emote_sheet_names.get()[m.keyboard_pet_emote_sheet.get()],
        "default"
    );
    assert_eq!(
        m.keyboard_pet_particle_sheet_names.get()[m.keyboard_pet_particle_sheet.get()],
        "default"
    );

    // ★ 显示名与 id 解耦：重扫后 labels 同序刷新；选「仅打字」写回的是 id `typing_only`。
    assert_eq!(m.keyboard_pet_behavior_labels.get(), vec!["日常", "仅打字"]);
    assert_eq!(m.keyboard_pet_behavior_labels.get()[m.keyboard_pet_behavior.get()], "日常");
    assert_eq!(m.keyboard_pet_weapon_sheet_labels.get(), vec!["DDNet原版"]);
    assert_eq!(m.keyboard_pet_emote_sheet_labels.get(), vec!["DDNet原版"]);
    assert_eq!(m.keyboard_pet_particle_sheet_labels.get(), vec!["DDNet原版"]);
    let skin_labels = m.keyboard_pet_skin_labels.get();
    assert_eq!(skin_labels[m.keyboard_pet_skin.get()], "twintri", "具名皮肤仍显示自身名字");
    let behavior_ids = m.keyboard_pet_behavior_names.get();
    let typing_at = behavior_ids.iter().position(|s| s == "typing_only").expect("仅打字选项");
    m.keyboard_pet_behavior.set(typing_at);
    let mut edited = cfg.clone();
    assert!(m.apply_to(&mut edited), "切换仅打字应写回配置");
    assert_eq!(edited.keyboard_pet.behavior, "typing_only", "写回的是 id 而非显示名「仅打字」");
    assert_eq!(
        edited.keyboard_pet.weapon_sheet, "default",
        "未动过的 DDNet原版 图集写回仍是 id default"
    );
    let reopened = PanelModel::from_config(&edited);
    assert_eq!(reopened.keyboard_pet_behavior_labels.get()[reopened.keyboard_pet_behavior.get()], "仅打字");
}

/// ★ Q弹 0 = 关闭（2026-12-09）：面板必须原样呈现 0，不回落成出厂 5.0；
/// apply 后配置仍是 0，运行层据此跳过弹簧积分。
#[test]
fn jelly_speed_zero_means_off_not_default() {
    let mut cfg = Config::default();
    cfg.keyboard_pet.jelly_speed = 0.0;
    let m = PanelModel::from_config(&cfg);
    assert!(
        (m.keyboard_pet_jelly_speed.get() - v2s(0.0, 0.0, 20.0)).abs() < 1e-6,
        "0 档必须原样呈现，不能被回落成 5.0"
    );
    assert_eq!(m.keyboard_pet_jelly_speed_text.get(), "0.00");
    let mut back = cfg.clone();
    assert!(!m.apply_to(&mut back), "0 是用户明确选择，不应被写回默认");
    assert_eq!(back.keyboard_pet.jelly_speed, 0.0);
}

/// 人物比例默认 1.0、出厂值可回写（键帽大小已跟随 vk 风格，桌宠侧无滑条）。
#[test]
fn pet_scale_roundtrips_independently() {
    let mut cfg = Config::default();
    assert_eq!(cfg.keyboard_pet.pet_scale, 1.0);
    let m = PanelModel::from_config(&cfg);
    assert!((m.keyboard_pet_pet_scale.get() - v2s(1.0, 0.1, 5.0)).abs() < 1e-6);

    m.keyboard_pet_pet_scale_text.set("2.5".to_string());
    assert!(m.apply_to(&mut cfg));
    assert!((cfg.keyboard_pet.pet_scale - 2.5).abs() < 1e-4);
    // 键帽大小统一走 virtual_keyboard.key_size（桌宠侧无独立键）。
    assert_eq!(cfg.virtual_keyboard.key_size, 32);
}

/// 「气泡接管键帽文字」开关往返：勾选 → 落盘 → 重开面板保持勾选。
#[test]
fn pet_bubble_takeover_roundtrips() {
    let mut cfg = Config::default();
    assert!(!cfg.keyboard_pet.bubble_takeover, "出厂关（自动判据）");
    let m = PanelModel::from_config(&cfg);
    m.keyboard_pet_bubble_takeover.set(true);
    assert!(m.apply_to(&mut cfg), "开气泡接管应产生配置改动");
    assert!(cfg.keyboard_pet.bubble_takeover);
    let m2 = PanelModel::from_config(&cfg);
    assert!(m2.keyboard_pet_bubble_takeover.get(), "重开面板保持勾选");
}

/// 「鼠标反应」三档下拉往返：只删关闭档；出厂默认完整反应；逐档落盘、重开面板保持选中；旧值可读。
#[test]
fn pet_mouse_move_reaction_roundtrips() {
    use crate::core::config::MouseReactionMode;
    assert_eq!(
        MouseReactionMode::ALL,
        [
            MouseReactionMode::HandOnly,
            MouseReactionMode::GazeOnPress,
            MouseReactionMode::Full
        ],
        "面板提供三档：仅手部跟随 / 按键时注视 / 完整反应（不设关闭档）"
    );
    let mut cfg = Config::default();
    assert_eq!(
        cfg.keyboard_pet.mouse_move_reaction,
        MouseReactionMode::Full,
        "出厂默认完整反应"
    );
    let m = PanelModel::from_config(&cfg);
    assert_eq!(
        m.keyboard_pet_mouse_reaction.get(),
        MouseReactionMode::Full.index(),
        "面板默认选中完整反应档（下标 2）"
    );
    for (idx, mode) in [
        (0usize, MouseReactionMode::HandOnly),
        (1, MouseReactionMode::GazeOnPress),
        (2, MouseReactionMode::Full),
    ] {
        m.keyboard_pet_mouse_reaction.set(idx);
        assert!(m.apply_to(&mut cfg), "切换鼠标反应档位应产生配置改动：{mode:?}");
        assert_eq!(cfg.keyboard_pet.mouse_move_reaction, mode);
        let m2 = PanelModel::from_config(&cfg);
        assert_eq!(
            m2.keyboard_pet_mouse_reaction.get(),
            idx,
            "重开面板保持该档位：{mode:?}"
        );
    }
    // 旧配置兼容：布尔 false / 旧关闭档 off → 仅手部跟随；gaze_on_press → 按键时注视；true/full → 完整反应。
    let old_false: crate::core::config::KeyboardPetSettings =
        serde_json::from_str(r#"{"mouse_move_reaction": false}"#).expect("旧 false 应可读");
    assert_eq!(old_false.mouse_move_reaction, MouseReactionMode::HandOnly);
    let old_off: crate::core::config::KeyboardPetSettings =
        serde_json::from_str(r#"{"mouse_move_reaction":"off"}"#).expect("旧 off 应可读");
    assert_eq!(old_off.mouse_move_reaction, MouseReactionMode::HandOnly);
    let old_gaze: crate::core::config::KeyboardPetSettings =
        serde_json::from_str(r#"{"mouse_move_reaction":"gaze_on_press"}"#).expect("gaze_on_press 应可读");
    assert_eq!(old_gaze.mouse_move_reaction, MouseReactionMode::GazeOnPress);
    let old_true: crate::core::config::KeyboardPetSettings =
        serde_json::from_str(r#"{"mouse_move_reaction": true}"#).expect("旧 true 应可读");
    assert_eq!(old_true.mouse_move_reaction, MouseReactionMode::Full);
}

/// 「气泡数量」滑条往返：出厂 5、范围 1~10；调大/调小都落盘；文本框手改越界会被钳回。
#[test]
fn pet_bubble_count_roundtrips_and_clamps() {
    let mut cfg = Config::default();
    assert_eq!(cfg.keyboard_pet.bubble_max, 5, "气泡数量出厂默认 5");
    let m = PanelModel::from_config(&cfg);
    assert!(
        (m.keyboard_pet_bubble_count_text.get().parse::<f32>().expect("数量文本") - 5.0).abs()
            < 0.01,
        "面板默认显示 5"
    );
    // 滑条调到 10（上限）：允许最多 10 个。
    m.keyboard_pet_bubble_count_text.set("10".into());
    assert!(m.apply_to(&mut cfg), "改气泡数量应产生配置改动");
    assert_eq!(cfg.keyboard_pet.bubble_max, 10);
    let m2 = PanelModel::from_config(&cfg);
    assert!(
        (m2.keyboard_pet_bubble_count_text.get().parse::<f32>().expect("数量文本") - 10.0).abs()
            < 0.01
    );
    // 手改越界：99 钳到 10，0 钳到 1（都从出厂 5 起改，确保是真实变化）。
    let mut cfg_hi = Config::default();
    cfg_hi.keyboard_pet.bubble_max = 5;
    let m3 = PanelModel::from_config(&cfg_hi);
    m3.keyboard_pet_bubble_count_text.set("99".into());
    assert!(m3.apply_to(&mut cfg_hi), "越界 99 应被钳成 10 并产生改动");
    assert_eq!(cfg_hi.keyboard_pet.bubble_max, 10, "超过 10 钳到 10");
    let mut cfg_lo = Config::default();
    cfg_lo.keyboard_pet.bubble_max = 5;
    let m4 = PanelModel::from_config(&cfg_lo);
    m4.keyboard_pet_bubble_count_text.set("0".into());
    assert!(m4.apply_to(&mut cfg_lo), "越界 0 应被钳成 1 并产生改动");
    assert_eq!(cfg_lo.keyboard_pet.bubble_max, 1, "低于 1 钳到 1");
}

/// 「气泡位置」三档下拉往返：出厂右侧竖排；左/下各档落盘、重开面板保持；缺省右竖排。
#[test]
fn pet_bubble_placement_roundtrips() {
    use crate::core::config::{BubblePlacement, KeyboardPetSettings};
    assert_eq!(
        KeyboardPetSettings::default().bubble_placement,
        BubblePlacement::RightVertical,
        "气泡位置出厂默认右侧竖排（现状）"
    );
    assert_eq!(
        BubblePlacement::ALL,
        [
            BubblePlacement::RightVertical,
            BubblePlacement::LeftVertical,
            BubblePlacement::BottomHorizontal
        ],
        "只提供右/左/下三档"
    );
    let mut cfg = Config::default();
    let m = PanelModel::from_config(&cfg);
    assert_eq!(
        m.keyboard_pet_bubble_placement.get(),
        BubblePlacement::RightVertical.index(),
        "面板默认选中右侧竖排（下标 0）"
    );
    for (idx, placement) in [
        (1usize, BubblePlacement::LeftVertical),
        (2, BubblePlacement::BottomHorizontal),
        (0, BubblePlacement::RightVertical),
    ] {
        m.keyboard_pet_bubble_placement.set(idx);
        assert!(m.apply_to(&mut cfg), "切换气泡位置应产生配置改动：{placement:?}");
        assert_eq!(cfg.keyboard_pet.bubble_placement, placement);
        let m2 = PanelModel::from_config(&cfg);
        assert_eq!(
            m2.keyboard_pet_bubble_placement.get(),
            idx,
            "重开面板保持该位置：{placement:?}"
        );
    }
    // 越界下标回落默认右竖排。
    let m3 = PanelModel::from_config(&cfg);
    m3.keyboard_pet_bubble_placement.set(99);
    assert!(!m3.apply_to(&mut cfg), "越界回落默认右竖排=原值，不产生伪改动");
    assert_eq!(cfg.keyboard_pet.bubble_placement, BubblePlacement::RightVertical);
}

/// 桌布开关往返：出厂关；打开只改开关不动颜色，重开面板保持开启。
#[test]
fn pet_deskmat_enabled_roundtrips_without_clearing_color() {
    let mut cfg = Config::default();
    assert!(!cfg.keyboard_pet.deskmat_enabled, "桌布开关出厂应关");
    let fill_before = cfg.keyboard_pet.deskmat_fill.clone();
    let m = PanelModel::from_config(&cfg);
    assert!(!m.keyboard_pet_deskmat_enabled.get());
    m.keyboard_pet_deskmat_enabled.set(true);
    assert!(m.apply_to(&mut cfg), "开桌布开关应产生配置改动");
    assert!(cfg.keyboard_pet.deskmat_enabled);
    assert_eq!(cfg.keyboard_pet.deskmat_fill, fill_before, "开关不应动颜色");
    let m2 = PanelModel::from_config(&cfg);
    assert!(m2.keyboard_pet_deskmat_enabled.get(), "重开面板保持开启");
}

/// 桌布颜色往返：面板改色必须写回 `deskmat_fill`；透明（alpha=0）= 关闭 → 空串。
///
/// 旧实现只写 `deskmat_enabled`：颜色行拖了也永远不落盘，重开面板又变回旧色。
#[test]
fn pet_deskmat_color_writes_back_and_reloads() {
    let mut cfg = Config::default();
    let m = PanelModel::from_config(&cfg);
    let red = Color::rgba(255, 0, 0, 255);
    m.keyboard_pet_deskmat.set(red);
    assert!(m.apply_to(&mut cfg), "改桌布颜色应产生配置改动");
    assert_eq!(cfg.keyboard_pet.deskmat_fill, "#FF0000", "颜色要写回配置");
    // 新模型从改后的配置读回同一颜色。
    let m2 = PanelModel::from_config(&cfg);
    assert_eq!(
        m2.keyboard_pet_deskmat.get().to_hex_string(),
        red.to_hex_string(),
        "新模型应读回刚写入的颜色"
    );
    // 配置再改色 → 新模型仍读回新色（不是只在第一次 from_config 时生效）。
    cfg.keyboard_pet.deskmat_fill = "#00FF0080".into();
    let m3 = PanelModel::from_config(&cfg);
    assert_eq!(m3.keyboard_pet_deskmat.get().to_hex_string(), "#00FF0080");
    // 全透明 = 未设置/关闭：写回空串（与 fromcfg 的"空串 → 全透明"语义闭环）。
    m3.keyboard_pet_deskmat.set(Color::rgba(0, 0, 0, 0));
    assert!(m3.apply_to(&mut cfg), "改成全透明也是改动");
    assert_eq!(
        cfg.keyboard_pet.deskmat_fill, "",
        "alpha=0 语义是关闭，写回空串"
    );
    let m4 = PanelModel::from_config(&cfg);
    assert_eq!(m4.keyboard_pet_deskmat.get().a, 0, "空串读回全透明");
}

/// 「人物键盘距离」滑条（kb_gap_pct，-50~100）：负值（键盘叠到脚上）也要能原样回写。
#[test]
fn keyboard_pet_kb_gap_roundtrip() {
    let mut cfg = Config::default();
    assert_eq!(cfg.keyboard_pet.kb_gap_pct, -20.0, "出厂 = 键盘叠到脚上（2026-12-11 拍板）");
    let m = PanelModel::from_config(&cfg);
    m.keyboard_pet_kb_gap_text.set("-30".to_string());
    assert!(m.apply_to(&mut cfg));
    assert!((cfg.keyboard_pet.kb_gap_pct - (-30.0)).abs() < 1e-4, "负距离要能落盘");
    // 收敛：同值再对账不得产生第二笔改动。
    assert!(!m.apply_to(&mut cfg), "距离对账必须收敛");

    }
    /// ★ Q弹量程曾散在四处（滑条字面量 / `v2s` 刻度 / 读盘夹取 / 写回同步），抬上限时
    /// 只改了两处 ⇒ 滑条画到 20 但输入被夹回 10。现在四处共用
    /// `KEYBOARD_PET_JELLY_SPEED_RANGE`。
    ///
    /// 判据形状：任何 `jelly_speed` 引用行之后 8 行内，**不得出现裸数值范围行**
    /// （形如 `10.0,`）。不按"窗口里有没有函数名"筛——那样会把下一个滑条的范围
    /// 圈进来误报（写前两版各误报过一次）。另外每个文件至少要引用一次常量，
    /// 否则判据本身失效也算通过。
    #[test]
    fn jelly_speed_range_has_a_single_source() {
        let numeric_arg = |l: &str| -> bool {
            let t = l.trim();
            t.len() >= 3
                && t.ends_with(',')
                && t[..t.len() - 1].parse::<f32>().is_ok()
                && !["0.1,", "1,", "0.5,"].contains(&t)
        };
        for (name, src) in [
            ("fromcfg.rs", include_str!("fromcfg.rs")),
            ("apply.rs", include_str!("apply.rs")),
            ("key_display.rs", include_str!("../pages/key_display.rs")),
        ] {
            assert!(
                src.contains("KEYBOARD_PET_JELLY_SPEED_RANGE"),
                "{name} 没引用 Q弹量程正本"
            );
            let lines: Vec<&str> = src.lines().collect();
            for (idx, line) in lines.iter().enumerate() {
                if !line.contains("jelly_speed") {
                    continue;
                }
                let stop = (idx + 8).min(lines.len());
                for l in &lines[idx..stop] {
                    assert!(
                        !numeric_arg(l),
                        "{name} 第 {} 行附近有裸数值范围（Q弹量程的第二真源）：{}",
                        idx + 1,
                        l.trim()
                    );
                }
            }
        }
    }

/// 气泡样式全局独立七项：打开面板零操作不得产生任何配置改动
/// （否则每次开面板都会 bump 版本、触发整链重同步与落盘）。
#[test]
fn pet_bubble_style_zero_op_keeps_config_untouched() {
    let mut cfg = Config::default();
    let before = cfg.clone();
    let m = PanelModel::from_config(&cfg);
    assert!(!m.apply_to(&mut cfg), "零操作不得产生配置改动");
    assert_eq!(cfg, before, "零操作后配置逐字段不变");
}

/// 气泡样式改色 / 改倍率：落盘、重开面板读回；颜色带 alpha 不丢。
#[test]
fn pet_bubble_style_color_and_scale_roundtrip() {
    let mut cfg = Config::default();
    let m = PanelModel::from_config(&cfg);
    m.keyboard_pet_bubble_fill.set(Color::rgba(255, 0, 0, 128));
    m.keyboard_pet_bubble_text.set(Color::rgba(0, 255, 0, 255));
    m.keyboard_pet_bubble_border.set(Color::rgba(0, 0, 255, 64));
    m.keyboard_pet_bubble_scale_text.set("1.5".into());
    m.keyboard_pet_bubble_border_width_text.set("2.5".into());
    m.keyboard_pet_bubble_radius_text.set("12".into());
    assert!(m.apply_to(&mut cfg), "改动应产生配置改动");
    assert_eq!(cfg.keyboard_pet.bubble_fill, "#FF000080");
    assert_eq!(cfg.keyboard_pet.bubble_text, "#00FF00FF");
    assert_eq!(cfg.keyboard_pet.bubble_border, "#0000FF40");
    assert_eq!(cfg.keyboard_pet.bubble_scale, 1.5);
    assert_eq!(cfg.keyboard_pet.bubble_border_width, 2.5);
    assert_eq!(cfg.keyboard_pet.bubble_radius, 12.0);
    assert!(!m.apply_to(&mut cfg), "同一模型再对账必须收敛");

    let m2 = PanelModel::from_config(&cfg);
    let fill = m2.keyboard_pet_bubble_fill.get();
    assert_eq!((fill.r, fill.g, fill.b, fill.a), (255, 0, 0, 128));
    let text = m2.keyboard_pet_bubble_text.get();
    assert_eq!((text.r, text.g, text.b, text.a), (0, 255, 0, 255));
    let border = m2.keyboard_pet_bubble_border.get();
    assert_eq!((border.r, border.g, border.b, border.a), (0, 0, 255, 64));
    assert!(
        (m2.keyboard_pet_bubble_scale_text
            .get()
            .parse::<f32>()
            .expect("倍率文本")
            - 1.5)
            .abs()
            < 1e-6
    );
}

/// 气泡样式越界文本被钳进范围；非数字文本是打字中间态，不动配置。
#[test]
fn pet_bubble_style_clamps_and_ignores_bad_text() {
    let mut cfg = Config::default();
    let m = PanelModel::from_config(&cfg);
    m.keyboard_pet_bubble_scale_text.set("99".into());
    m.keyboard_pet_bubble_border_width_text.set("-5".into());
    m.keyboard_pet_bubble_radius_text.set("99".into());
    assert!(m.apply_to(&mut cfg));
    assert_eq!(cfg.keyboard_pet.bubble_scale, 2.0, "倍率上限 2.0");
    assert_eq!(cfg.keyboard_pet.bubble_border_width, 0.0, "边框粗细下限 0");
    assert_eq!(cfg.keyboard_pet.bubble_radius, 40.0, "圆角上限 40（参考键盘风格）");

    let mut cfg2 = Config::default();
    let m2 = PanelModel::from_config(&cfg2);
    m2.keyboard_pet_bubble_scale_text.set("abc".into());
    assert!(!m2.apply_to(&mut cfg2), "非数字文本不得写配置");
    assert_eq!(cfg2.keyboard_pet.bubble_scale, 1.0);
}

/// 坏色串：面板读时回落到固定默认色（不把坏串带进渲染），写回时修成合法色。
#[test]
fn pet_bubble_style_bad_color_falls_back_to_default() {
    let mut cfg = Config::default();
    cfg.keyboard_pet.bubble_fill = "not-a-color".into();
    let m = PanelModel::from_config(&cfg);
    assert_eq!(
        m.keyboard_pet_bubble_fill.get().to_hex_string(),
        "#000000BF",
        "坏串回落固定默认背景色"
    );
    assert!(m.apply_to(&mut cfg), "坏串应在对账时被修成合法色");
    assert_eq!(cfg.keyboard_pet.bubble_fill, "#000000BF");
}

/// 字号哨兵：`bubble_font = 0` 时面板显示内建 20，且零操作不把 0 改写成 20。
#[test]
fn pet_bubble_font_zero_shows_builtin_20_without_writing_back() {
    let mut cfg = Config::default();
    assert_eq!(cfg.keyboard_pet.bubble_font, 0.0);
    let m = PanelModel::from_config(&cfg);
    assert_eq!(m.keyboard_pet_bubble_font_text.get(), "20");
    assert!((m.keyboard_pet_bubble_font.get() - v2s(20.0, 12.0, 40.0)).abs() < 1e-6);
    assert!(!m.apply_to(&mut cfg), "0 哨兵不得被面板改写成 20");
    assert_eq!(cfg.keyboard_pet.bubble_font, 0.0);
}

/// 桌布坏色串：读侧必须与渲染端同源回落到 `KEYBOARD_PET_DESKMAT_FILL_DEFAULT`
/// （半透明深蓝灰），而不是 `hex_to_color` 的纯黑不透明；零操作也不得写坏配置。
#[test]
fn pet_deskmat_bad_color_falls_back_to_render_default() {
    let mut cfg = Config::default();
    cfg.keyboard_pet.deskmat_fill = "not-a-color".into();
    let m = PanelModel::from_config(&cfg);
    assert_eq!(
        m.keyboard_pet_deskmat.get().to_hex_string(),
        "#20242CB0",
        "坏串应回落渲染端出厂桌布色，而非纯黑"
    );
    m.apply_to(&mut cfg);
    assert_eq!(
        cfg.keyboard_pet.deskmat_fill, "#20242CB0",
        "坏串对账时应修成渲染端出厂桌布色，绝不能写成 #000000/#000000FF"
    );
}

/// 配置里引用的自定义桌宠资产暂时缺失（文件被移走/未落盘）时，下拉必须保留该 id、
/// 选中指向它，apply 与热重载都不得把它永久改写成 default；文件恢复后仍指向原 id。
#[test]
fn pet_missing_asset_id_survives_reload_and_apply() {
    let mut cfg = Config::default();
    let missing_behavior = "custom_behavior_missing_probe";
    let missing_skin = "custom_skin_missing_probe";
    cfg.keyboard_pet.behavior = missing_behavior.into();
    cfg.keyboard_pet.skin = missing_skin.into();

    let m = PanelModel::from_config(&cfg);
    let behavior_names = m.keyboard_pet_behavior_names.get();
    let behavior_idx = m.keyboard_pet_behavior.get();
    assert_eq!(
        behavior_names.get(behavior_idx).map(String::as_str),
        Some(missing_behavior),
        "初始化下拉应保留缺失行为 id"
    );
    assert_eq!(
        m.keyboard_pet_behavior_labels
            .get()
            .get(behavior_idx)
            .map(String::as_str),
        Some(missing_behavior),
        "labels 与 names 必须同序"
    );
    let skin_names = m.keyboard_pet_skin_names.get();
    let skin_idx = m.keyboard_pet_skin.get();
    assert_eq!(
        skin_names.get(skin_idx).map(String::as_str),
        Some(missing_skin),
        "初始化下拉应保留缺失皮肤 id"
    );
    assert!(
        !m.apply_to(&mut cfg),
        "缺失资产不得被 apply 改写成 default"
    );
    assert_eq!(cfg.keyboard_pet.behavior, missing_behavior);
    assert_eq!(cfg.keyboard_pet.skin, missing_skin);

    let mut m2 = m.clone();
    m2.reload_asset_lists(&cfg);
    let names2 = m2.keyboard_pet_behavior_names.get();
    assert_eq!(
        names2.get(m2.keyboard_pet_behavior.get()).map(String::as_str),
        Some(missing_behavior),
        "热重载后仍应指向缺失行为 id"
    );
    assert_eq!(
        m2.keyboard_pet_skin_names
            .get()
            .get(m2.keyboard_pet_skin.get())
            .map(String::as_str),
        Some(missing_skin),
        "热重载后仍应指向缺失皮肤 id"
    );
    assert!(!m2.apply_to(&mut cfg), "热重载后不得改写配置");
    assert_eq!(cfg.keyboard_pet.behavior, missing_behavior);
    assert_eq!(cfg.keyboard_pet.skin, missing_skin);

    // 文件恢复（真实目录里再次出现该 id）：选中仍指向原 id，无重复项。
    cfg.keyboard_pet.behavior = "default".into();
    let m3 = PanelModel::from_config(&cfg);
    assert_eq!(m3.keyboard_pet_behavior_names.get().iter().filter(|n| n.as_str() == "default").count(), 1);
    let m4 = PanelModel::from_config(&cfg);
    assert_eq!(m4.keyboard_pet_behavior_names.get(), m3.keyboard_pet_behavior_names.get());
    assert_eq!(m4.keyboard_pet_behavior_labels.get(), m3.keyboard_pet_behavior_labels.get());
}

/// 缺失资产保留的边界：空 id 仍走首项；皮肤 `_` 开头是共享目录不是用户皮肤；
/// names 与 labels 由同一次扫描派生，严格同序同长。
#[test]
fn pet_choices_with_missing_keeps_id_order_and_exclusions() {
    use super::helpers::{
        keyboard_pet_choice_labels, keyboard_pet_choices_with_missing, keyboard_pet_index_in,
    };
    let selected = "custom_missing_probe";
    for kind in [
        KeyboardPetAssetKind::Skin,
        KeyboardPetAssetKind::Behavior,
        KeyboardPetAssetKind::Weapon,
        KeyboardPetAssetKind::Emote,
        KeyboardPetAssetKind::Particle,
    ] {
        let ids = keyboard_pet_choices_with_missing(kind, selected);
        let labels = keyboard_pet_choice_labels(kind, &ids);
        assert_eq!(ids.len(), labels.len(), "names 与 labels 必须同长");
        assert_eq!(ids.first().map(String::as_str), Some("default"), "首项恒为 default");
        assert_eq!(ids.iter().filter(|n| n.as_str() == selected).count(), 1);
        assert_eq!(
            keyboard_pet_index_in(&ids, selected),
            ids.iter().position(|n| n == selected).expect("缺失 id 应在表内")
        );
        assert_eq!(keyboard_pet_index_in(&ids, ""), 0, "空 id 仍走首项");
        assert_eq!(keyboard_pet_index_in(&ids, "no_such_id"), 0);

        // id 真实存在时不重复插入。
        let present = keyboard_pet_choices_with_missing(kind, "default");
        assert_eq!(present.iter().filter(|n| n.as_str() == "default").count(), 1);
    }
    let shared = keyboard_pet_choices_with_missing(KeyboardPetAssetKind::Skin, "_shared");
    assert!(!shared.iter().any(|n| n == "_shared"), "皮肤 _ 开头共享目录不得保留");
}
