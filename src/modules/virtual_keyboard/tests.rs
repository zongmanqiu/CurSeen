//! `virtual_keyboard` 模块的单测（从 `mod.rs` 拆出）。
//!
//! 拆出的原因：门禁限单文件 2500 行（hygiene_scan 第 8 查），而 `mod.rs` 的
//! 生产代码只到 1200 行、后面全是内联测试。同款做法见 `ui/model`、`runtime/layer/pin`、
//! `platform/clipboard_history`。**整文件即测试体**（没有 `#[cfg(test)]` 行可依），
//! hygiene_scan 按文件名豁免前 6 查——与仓库既有约定一致。

use super::*;
use crate::core::events::Modifiers;

/// ★ 鼠标图形的两条硬约束——底盘纳入包围盒、绝对定位的键都落在机身内。
///
/// 若 `at` 被忽略（退回行流式），鼠标键会横排开、宽度超过机身 ⇒ 本条必红；
/// 若包围盒漏算底盘，机身会被窗口裁掉 ⇒ 第一条断言必红。
/// 夹具用现役的 `mouse_1`（纯鼠标布局 + backdrop），只验鼠标键是否落在机身范围内。
#[test]
fn backdrop_bounds_and_at_keys_fit_inside() {
    let mut c = cfg();
    c.virtual_keyboard.layout = "mouse_1".to_string();
    let m = VirtualKeyboardModule::new(&c);
    let (bx, by, bw, bh) = m
        .layout_world_bounds(&c.virtual_keyboard)
        .expect("鼠标布局应有包围盒");
    let vk_cfg = vk_config::VkConfig::load(&c.virtual_keyboard);
    let g = m.geom(&c.virtual_keyboard, &vk_cfg);
    let bd = g.plate.backdrop.as_ref().expect("鼠标布局应有底盘");
    let br = g.place_rect(bd.rect);

    assert!(bx <= br.x && by <= br.y, "包围盒未覆盖机身左上");
    assert!(bx + bw >= br.x + br.w, "包围盒未覆盖机身右下（宽度）");
    assert!(by + bh >= br.y + br.h, "包围盒未覆盖机身右下（高度）");

    let boxes = m.layout_boxes(&c.virtual_keyboard);
    // 官方鼠标布局只有左/右键（中键仅为底层占位，SVG 未给，布局不摆）。
    let mouse_codes = [KeyCode::MouseLeft, KeyCode::MouseRight];
    let mouse_keys: Vec<_> = boxes
        .iter()
        .filter(|b| mouse_codes.contains(&b.key.code))
        .collect();
    assert_eq!(mouse_keys.len(), 2, "鼠标应有左/右两键");
    for b in mouse_keys {
        assert!(
            b.rect.x >= bx - 1.0 && b.rect.x + b.rect.w <= bx + bw + 1.0,
            "{:?} 超出整体包围盒水平范围",
            b.key.code
        );
        assert!(
            b.rect.y >= by - 1.0 && b.rect.y + b.rect.h <= by + bh + 1.0,
            "{:?} 超出整体包围盒垂直范围",
            b.key.code
        );
    }
}

/// 测试用的配置：键盘开着 + **不穿透**。
///
/// ★ 穿透必须显式关掉：出厂默认就是 true（104 键太宽，默认不吃鼠标），
/// 而"命中区"只在**不穿透**时才发布 —— 这两个用例验的正是那条链路。
fn cfg() -> Config {
    let mut c = Config::default();
    c.virtual_keyboard.enabled = true;
    c.virtual_keyboard.click_through = false;
    // 桌布默认关闭会影响紧致包围盒/纯键帽像素用例；需要桌布的用例自己打开。
    c.keyboard_pet.deskmat_enabled = false;
    c
}

/// ★ 桌布空串 = 完全透明（2026-12-22 用户口径）：即使开关打开也不画，
/// 且不得回落出厂色（那会在每帧 tick 里刷“解析失败”WARN）。
#[test]
fn empty_deskmat_fill_is_transparent_even_when_enabled() {
    let mut c = cfg();
    c.keyboard_pet.deskmat_enabled = true;
    c.keyboard_pet.deskmat_fill = String::new();
    assert_eq!(
        super::deskmat_from_config(&c),
        (false, Argb::TRANSPARENT),
        "空串应直接判透明，不回落任何颜色"
    );
    // 缺省配置（空串 + 关）同样透明。
    assert_eq!(
        super::deskmat_from_config(&Config::default()),
        (false, Argb::TRANSPARENT)
    );
}

/// ★ 坏桌布颜色串：回落内建色，且**同值只告警一次**。
///
/// `deskmat_from_config` 每帧 `tick` 都跑；不去重的话一个坏十六进制串会按帧刷
/// WARN。这里用纯 helper 判据（全局静态状态不适合在并行单测里断言）。
#[test]
fn bad_deskmat_falls_back_and_warns_once_per_value() {
    let mut c = cfg();
    c.keyboard_pet.deskmat_enabled = true;
    c.keyboard_pet.deskmat_fill = "#NOTHEX".into();
    let (on, fill) = super::deskmat_from_config(&c);
    assert!(on, "开关打开时应保持启用");
    assert_eq!(
        fill,
        Argb::parse_hex(crate::core::config::KEYBOARD_PET_DESKMAT_FILL_DEFAULT)
            .expect("内建桌布色必须是合法十六进制"),
        "坏串应回落内建桌布色"
    );

    let mut last = None;
    assert!(super::should_warn_bad_deskmat(&mut last, "#NOTHEX"));
    assert!(
        !super::should_warn_bad_deskmat(&mut last, "#NOTHEX"),
        "同一个坏值第二次不得再告警"
    );
    assert!(
        super::should_warn_bad_deskmat(&mut last, "#ALSOBAD"),
        "换一个坏值应重新告警"
    );
}

/// ★ 红证：`vk_cfg_cached` 必须在 settings 不变时复用同一份 composition
/// （`Rc` 指针相等 = 没重新 load），settings 变化时失效重建（layout_id 跟着变）。
/// 若把缓存去掉（每次都 load），第一条断言 `ptr::eq` 必失败。
#[test]
fn vk_cfg_cache_hits_on_same_settings_and_invalidates_on_change() {
    const _: () = assert!(
        VirtualKeyboardModule::VK_CFG_CACHE,
        "该红证在缓存开关打开时才有意义"
    );
    let c = cfg();
    let m = VirtualKeyboardModule::new(&c);
    let s = c.virtual_keyboard.clone();

    let a = m.vk_cfg_cached(&s);
    let b = m.vk_cfg_cached(&s);
    assert!(
        std::ptr::eq(a.composition(), b.composition()),
        "相同 settings 应命中缓存（同一 composition 引用），却重建了"
    );

    let mut s2 = s.clone();
    s2.layout = "ansi_60".to_string();
    let d = m.vk_cfg_cached(&s2);
    assert_eq!(d.scheme_id(), "ansi_60", "layout 变化后缓存应失效并重建");
    assert_ne!(d.scheme_id(), a.scheme_id(), "新旧配置不该是同一份缓存");
}

fn key(c: char, shift: bool) -> InputEvent {
    InputEvent::KeyDown {
        key: KeyCode::Char(c),
        mods: Modifiers {
            shift,
            ..Default::default()
        },
        repeated: false,
        time_ms: 0,
    }
}

#[test]
fn press_marks_glow() {
    let c = cfg();
    let mut m = VirtualKeyboardModule::new(&c);
    let t = Tick {
        raw_ms: 16.0,
        smooth_ms: 16.0,
        dt_ms: 16.0,
        elapsed_ms: 1.0,
    };
    m.tick(&t, &c, &Some(key('a', false)));
    let boxes = m.layout_boxes(&c.virtual_keyboard);
    let a = boxes
        .iter()
        .find(|b| b.label.eq_ignore_ascii_case("A"))
        .expect("布局里应有 A 键");
    assert!(a.glow > 0.9, "刚按下的 A 应该全亮，实际 {}", a.glow);
}

#[test]
fn sink_and_glow_both_release_on_keyup() {
    // ★ 松开即灭：松开那一帧下沉弹回、高亮同灭（恢复走事件不走定时帧）。
    let c = cfg();
    let mut m = VirtualKeyboardModule::new(&c);
    let t = Tick {
        raw_ms: 16.0,
        smooth_ms: 16.0,
        dt_ms: 16.0,
        elapsed_ms: 1.0,
    };
    let find_a = |m: &VirtualKeyboardModule, c: &Config| {
        let boxes = m.layout_boxes(&c.virtual_keyboard);
        boxes
            .into_iter()
            .find(|b| b.key.code == KeyCode::Char('a'))
            .expect("有 A 键")
    };
    // 按下：真实按住 + 高亮都在。
    m.tick(&t, &c, &Some(key('a', false)));
    let a = find_a(&m, &c);
    assert!(a.down && a.glow > 0.9, "按住时应既沉又亮");
    // 松开：高亮与下沉同一帧都归位。
    m.tick(
        &t,
        &c,
        &Some(InputEvent::KeyUp {
            key: KeyCode::Char('a'),
            mods: Modifiers::default(),
            time_ms: 10,
        }),
    );
    let a = find_a(&m, &c);
    assert!(a.glow < 0.1, "松开那一帧高亮就该熄灭，实际 {}", a.glow);
    assert!(!a.down, "松开后下沉必须弹回");
}

#[test]
fn shift_switches_legend() {
    let c = cfg();
    let mut m = VirtualKeyboardModule::new(&c);
    let t = Tick {
        raw_ms: 16.0,
        smooth_ms: 16.0,
        dt_ms: 16.0,
        elapsed_ms: 1.0,
    };
    m.tick(&t, &c, &Some(key('1', true)));
    let boxes = m.layout_boxes(&c.virtual_keyboard);
    // 只看主键盘那颗 `1`（第 1 行、base 为 "1"、shift 为 "!" 的那颗）：
    // 小键盘也有一颗恒为 "1" 的键，拿全集判断会误判。
    let one = boxes
        .iter()
        .find(|b| b.label == "1" || b.label == "!")
        .expect("主键盘应有 1 键");
    assert_eq!(one.label, "!", "Shift 态应显示 '!'，实际 {}", one.label);
}

/// ★ 回归（用户实测"按了立刻松开、按住色还在"）：故意只送按下不送抬起，模拟
/// keyup 丢失致 `held` 滞留。reconcile 用桩判据清掉已松开的幽灵键、保留真按住的。
#[test]
fn reconcile_prunes_stranded_held_from_lost_keyup() {
    let c = cfg();
    let mut m = VirtualKeyboardModule::new(&c);
    m.on_event(&key('a', false));
    assert!(m.held.contains(&KeyCode::Char('a')), "前提：按下进了 held");
    // OS 实时态说"没按着" → 纠偏必须清掉已松开的幽灵键。
    m.reconcile_held(|_| false);
    assert!(
        !m.held.contains(&KeyCode::Char('a')),
        "OS 判已松开，幽灵 held 要被清"
    );
    let now = m.now_s();
    assert_eq!(
        m.glow_of(KeyCode::Char('a'), now + MIN_VISIBLE_SEC + 1.0, true),
        0.0,
        "纠偏后过窗高亮应归零"
    );
    // 反向：真按着的键（判据为真）不得被清。
    m.on_event(&key('b', false));
    m.reconcile_held(|code| code == KeyCode::Char('b'));
    assert!(
        m.held.contains(&KeyCode::Char('b')),
        "OS 判仍按着的键要保留"
    );
}

#[test]
fn release_clears_glow_immediately() {
    let c = cfg();
    let mut m = VirtualKeyboardModule::new(&c);
    let t = Tick {
        raw_ms: 16.0,
        smooth_ms: 16.0,
        dt_ms: 16.0,
        elapsed_ms: 1.0,
    };
    m.tick(&t, &c, &Some(key('a', false)));
    let up = InputEvent::KeyUp {
        key: KeyCode::Char('a'),
        mods: Modifiers::default(),
        time_ms: 10,
    };
    m.tick(&t, &c, &Some(up));
    let boxes = m.layout_boxes(&c.virtual_keyboard);
    // ★ 按**键码**找：标签随真机 CapsLock/Shift 变大小写（`caps_lock_on()` 读物理键灯），
    let a = boxes
        .iter()
        .find(|b| b.key.code == KeyCode::Char('a'))
        .expect("有 A 键");
    assert!(a.label.eq_ignore_ascii_case("a"));
    // ★ 松开即灭：不再有"松开后保持窗口"，松开那一帧就是 0。
    assert_eq!(a.glow, 0.0, "松开那一帧高亮必须清零，实际 {}", a.glow);
}

#[test]
fn wheel_pulse_and_regular_keys_use_visible_window() {
    let c = cfg();
    let mut m = VirtualKeyboardModule::new(&c);
    let wheel = InputEvent::MouseWheel {
        delta: 120,
        horizontal: false,
        x: 0,
        y: 0,
        time_ms: 0,
    };
    m.on_event(&wheel);
    let now = m.now_s();
    // 脉冲必须留一帧：渲染发生在事件之后，严格 0 会永远看不到。
    assert!(m.glow_of(KeyCode::WheelUp, now + 0.01, true) > 0.9);
    assert!(
        m.next_change_ms().is_some(),
        "脉冲必须在帧调度里报下一次变化，否则渲染根本不会发生"
    );
    // 可见窗口结束后照常熄灭，不会变成永久高亮。
    assert_eq!(m.glow_of(KeyCode::WheelUp, now + 0.12, true), 0.0);
    // 普通键松开后立即熄灭（松开即灭），不再走脉冲窗口。
    m.note_press(KeyCode::Char('a'), true);
    assert!(m.glow_of(KeyCode::Char('a'), now, true) > 0.9, "按住要亮");
    m.note_press(KeyCode::Char('a'), false);
    assert_eq!(m.glow_of(KeyCode::Char('a'), now + 0.01, true), 0.0);
}

#[test]
fn wheel_pulse_still_schedules_sweep_when_highlight_is_off() {
    let mut c = cfg();
    c.virtual_keyboard.highlight = false;
    let mut m = VirtualKeyboardModule::new(&c);
    m.on_event(&InputEvent::MouseWheel {
        delta: 120,
        horizontal: false,
        x: 0,
        y: 0,
        time_ms: 0,
    });
    assert!(
        m.next_change_ms().is_some(),
        "关闭高亮后，滚轮几何下沉到期仍必须请求一次 sweep 帧"
    );
}

#[test]
fn disabled_clears_state() {
    let mut c = cfg();
    let mut m = VirtualKeyboardModule::new(&c);
    let t = Tick {
        raw_ms: 16.0,
        smooth_ms: 16.0,
        dt_ms: 16.0,
        elapsed_ms: 1.0,
    };
    m.tick(&t, &c, &Some(key('a', false)));
    c.virtual_keyboard.enabled = false;
    m.tick(&t, &c, &None);
    assert!(!m.has_glow(), "关掉后不该还有高亮残留");
}

/// ★ 直播捕获窗的尺寸来自**真实键帽矩形的并集**，因此必须
/// **包住每一颗键帽**——窗比画面小就是"直播里键盘缺一条边"，而那种缺陷在
/// 单测里一行就能断死，不该等到用户在直播画面里看见。
/// 同时断言它**紧致**：不许退回到"整块虚拟桌面 1:1"（那正是捕获软件认不出它的形态）。
#[test]
fn layout_world_bounds_contains_every_keycap_and_is_tight() {
    let mut s = VirtualKeyboardSettings {
        enabled: true,
        ..Default::default()
    };
    let c = cfg();
    let m = VirtualKeyboardModule::new(&c);
    // 紧致判据只在纯键盘布局成立：键帽并集 ≈ 包围盒。鼠标布局的机身底盘本就比
    // 键帽宽，其包围盒覆盖另由 backdrop_bounds_and_at_keys_fit_inside 验。
    for layout in ["ansi_104", "ansi_60"] {
        s.layout = layout.to_string();
        let (bx, by, bw, bh) = m
            .layout_world_bounds(&s)
            .unwrap_or_else(|| panic!("{layout} 应算得出包围盒"));
        let cfg = vk_config::VkConfig::load(&s);
        let rects = m.layout_rects_with(&s, &cfg);
        assert!(!rects.is_empty(), "{layout} 没有键帽？");
        for (_code, r) in &rects {
            assert!(
                r.x >= bx && r.y >= by && r.x + r.w <= bx + bw && r.y + r.h <= by + bh,
                "{layout} 键帽 ({},{},{},{}) 超出了包围盒 ({bx},{by},{bw},{bh})",
                r.x,
                r.y,
                r.w,
                r.h
            );
        }
        // 紧致：包围盒不得比键帽并集宽出 2px 以上（余量只有描边粗细 1.0 + 2 那一圈；
        // 描边粗细 2026-12-15 全局化，出厂 1.0 = 原 BORDER_W）。
        let min_x = rects.iter().map(|(_, r)| r.x).fold(f32::INFINITY, f32::min);
        let max_x = rects
            .iter()
            .map(|(_, r)| r.x + r.w)
            .fold(f32::NEG_INFINITY, f32::max);
        let used_w = max_x - min_x;
        assert!(
            bw - used_w <= (1.0 + 2.0) * 2.0 + 0.5,
            "{layout} 包围盒宽 {bw}，键帽并集只有 {used_w} —— 不紧致"
        );
        // 绝不是整屏尺寸（老形态）。
        assert!(bw < 1920.0 && bh < 1080.0, "{layout} 包围盒不该等于整屏");
    }
}

/// ★ 方向指示器也必须算进直播包围盒：自定义布局把它摆到键帽并集之外时，
/// 漏算会让直播窗/浏览器源把指示器裁掉。
#[test]
fn layout_world_bounds_covers_indicator_outside_the_keycaps() {
    let dir = std::env::temp_dir().join(format!("curseen-vk-indicator-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("临时目录");
    std::fs::write(
        dir.join("wide.layout.json"),
        r##"{"schema":1,"kind":"layout","id":"wide","name":"W","rows":[{"keys":[{"code":"A","role":"key.input.alpha"}]}],"indicator":{"at":[20,0],"size":2,"style":"dot"}}"##,
    )
    .expect("写布局");
    let catalog = crate::modules::virtual_keyboard::registry::load_catalog(&dir);
    let s = VirtualKeyboardSettings {
        enabled: true,
        layout: "wide".into(),
        ..Default::default()
    };
    let c = cfg();
    let m = VirtualKeyboardModule::new(&c);
    let vk_cfg = vk_config::VkConfig::load_with_catalog(&s, &catalog);
    let (bx, by, bw, bh) = m
        .layout_world_bounds_with(&s, &vk_cfg)
        .expect("自定义布局应有包围盒");
    let g = m.geom(&s, &vk_cfg);
    let ind = g.plate.indicator.as_ref().expect("自定义布局应带指示器");
    let half = ind.diameter / 2.0;
    let r = g.place_rect(Rect::new(
        ind.center.0 - half,
        ind.center.1 - half,
        ind.diameter,
        ind.diameter,
    ));
    assert!(
        r.x >= bx && r.y >= by && r.x + r.w <= bx + bw && r.y + r.h <= by + bh,
        "指示器 {r:?} 超出直播包围盒 ({bx},{by},{bw},{bh})"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// ★ 现役带指示器的布局（ansi_60_mouse）：指示器本就落在键帽/底盘并集内，
/// 纳入包围盒后结果必须与旧口径（只并键帽 + 底盘）逐值相等。
#[test]
fn indicator_inside_the_board_keeps_world_bounds_unchanged() {
    let s = VirtualKeyboardSettings {
        enabled: true,
        layout: "ansi_60_mouse".into(),
        ..Default::default()
    };
    let c = cfg();
    let m = VirtualKeyboardModule::new(&c);
    let vk_cfg = vk_config::VkConfig::load(&s);
    let (bx, by, bw, bh) = m
        .layout_world_bounds_with(&s, &vk_cfg)
        .expect("应有包围盒");
    let g = m.geom(&s, &vk_cfg);
    assert!(
        g.plate.indicator.is_some(),
        "夹具前提：ansi_60_mouse 必须带方向指示器"
    );
    let mut x0 = f32::MAX;
    let mut y0 = f32::MAX;
    let mut x1 = f32::MIN;
    let mut y1 = f32::MIN;
    for (_code, r) in m.layout_rects_with(&s, &vk_cfg) {
        x0 = x0.min(r.x);
        y0 = y0.min(r.y);
        x1 = x1.max(r.x + r.w);
        y1 = y1.max(r.y + r.h);
    }
    if let Some(bd) = &g.plate.backdrop {
        let r = g.place_rect(bd.rect);
        x0 = x0.min(r.x);
        y0 = y0.min(r.y);
        x1 = x1.max(r.x + r.w);
        y1 = y1.max(r.y + r.h);
    }
    let pad = vk_cfg.num(&vk_config::Bind::BorderWidth).max(0.5) + 2.0;
    let expect = (x0 - pad, y0 - pad, x1 - x0 + 2.0 * pad, y1 - y0 + 2.0 * pad);
    assert!(
        (bx - expect.0).abs() < 1e-3
            && (by - expect.1).abs() < 1e-3
            && (bw - expect.2).abs() < 1e-3
            && (bh - expect.3).abs() < 1e-3,
        "现役布局包围盒不应因纳入指示器而变化：实得 ({bx},{by},{bw},{bh})，旧口径 {expect:?}"
    );
}

/// ★ 后的帧调度契约：按住期间 `next_change_ms` 报脉冲窗口；松开当帧归
/// Idle、不再报定时变化——恢复走事件，没有松开后的定时唤醒（饿帧残留路径）。
#[test]
fn next_change_ms_held_reports_window_release_goes_idle() {
    let c = cfg();
    let mut m = VirtualKeyboardModule::new(&c);
    let t = Tick {
        raw_ms: 16.0,
        smooth_ms: 16.0,
        dt_ms: 16.0,
        elapsed_ms: 1.0,
    };
    m.tick(&t, &c, &Some(key('a', false)));
    let left = m.next_change_ms().expect("按住时应排下一次变化帧");
    assert!(left > 0, "应报剩余时间而不是连帧；实得 {left}");

    m.tick(
        &t,
        &c,
        &Some(InputEvent::KeyUp {
            key: KeyCode::Char('a'),
            mods: Modifiers::default(),
            time_ms: 10,
        }),
    );
    assert_eq!(
        m.next_change_ms(),
        None,
        "松开后画面已当帧归 Idle，不应再报定时变化"
    );
}

#[test]
fn normalize_maps_shifted_chars_back() {
    assert_eq!(normalize(KeyCode::Char('!')), KeyCode::Char('1'));
    assert_eq!(normalize(KeyCode::Char('A')), KeyCode::Char('a'));
    assert_eq!(normalize(KeyCode::Char(' ')), KeyCode::Space);
    assert_eq!(normalize(KeyCode::Char('?')), KeyCode::Char('/'));
    assert_eq!(normalize(KeyCode::F(5)), KeyCode::F(5));
}

/// ★ 方向指示器：相邻两次 MouseMove 的位移要归一化成单位向量，
/// 微小抖动（<1.5px）不改变方向。静止超时归零在 tick 里单独处理。
#[test]
fn mouse_move_updates_direction_indicator() {
    use crate::core::events::InputEvent;
    let c = cfg();
    let mut m = VirtualKeyboardModule::new(&c);
    // 第一次只记起点，没有方向
    m.on_event(&InputEvent::MouseMove {
        x: 100,
        y: 100,
        time_ms: 0,
    });
    assert_eq!(m.move_dir, (0.0, 0.0), "只有起点时方向应为零");
    // 向右上大幅移动 → 单位向量 x>0, y<0
    m.on_event(&InputEvent::MouseMove {
        x: 200,
        y: 20,
        time_ms: 16,
    });
    let (dx, dy) = m.move_dir;
    let dir_str = format!("{dx:.3},{dy:.3}");
    assert!(dx > 0.0 && dy < 0.0, "右上移动应得 x>0,y<0：{dir_str}");
    assert!(
        ((dx * dx + dy * dy).sqrt() - 1.0).abs() < 1e-4,
        "方向应是单位向量：{dir_str}"
    );
    // 微小抖动不改变方向
    m.on_event(&InputEvent::MouseMove {
        x: 201,
        y: 20,
        time_ms: 32,
    });
    assert_eq!(m.move_dir, (dx, dy), "1px 抖动不应改变方向");
}

/// ★ 带方向指示器的方案必须点亮 wants_move_indicator，
/// 否则输入桥在穿透态丢弃 MouseMove，圆点永远不动。
#[test]
fn wants_move_indicator_follows_layout() {
    let mut c = cfg();
    // 唯一的官方鼠标夹具 `mouse_1` 与键鼠混排的内置件 `game` 都带 dot 指示器 —— 要开门；
    // 纯键盘不开。mouse_2/3 已退役：鼠标造型只存布局器零件库，磁盘不再留成品布局。
    for (layout, want) in [
        ("mouse_1", true),
        ("game", true),
        ("ansi_104", false),
    ] {
        c.virtual_keyboard.layout = layout.to_string();
        let mut m = VirtualKeyboardModule::new(&c);
        let t = Tick {
            raw_ms: 16.0,
            smooth_ms: 16.0,
            dt_ms: 16.0,
            elapsed_ms: 1.0,
        };
        m.tick(&t, &c, &None);
        assert_eq!(
            m.wants_move_indicator(),
            want,
            "{layout} 的 wants_move_indicator 应为 {want}"
        );
    }
}

/// ★ 方向指示器回正必须报一帧，否则圆点卡在最后的偏移处。
#[test]
fn next_change_ms_reports_direction_recenter() {
    let c = cfg();
    let mut m = VirtualKeyboardModule::new(&c);
    assert_eq!(m.next_change_ms(), None, "静止无高亮时不该报帧");
    m.move_dir = (1.0, 0.0);
    m.move_at = m.now_s();
    let ms = m.next_change_ms().expect("偏移后应报回正那一帧");
    assert!((250..=350).contains(&ms), "应在约 350ms 后回正，实得 {ms}");
}

/// ★ 鼠标板：鼠标左/右键按下要能点亮对应键帽。
///
/// 通路是 `InputEvent::MouseDown/MouseUp` → `mouse_code` → `KeyCode::MouseLeft/Right`
/// —— 键码是新增变体，只作显示用（`to_vk` 不认，快捷键也注册不了）。
#[test]
fn mouse_down_lights_the_game_board() {
    let mut c = cfg();
    c.virtual_keyboard.layout = "mouse_1".to_string();
    let mut m = VirtualKeyboardModule::new(&c);
    let t = Tick {
        raw_ms: 16.0,
        smooth_ms: 16.0,
        dt_ms: 16.0,
        elapsed_ms: 1.0,
    };
    m.tick(
        &t,
        &c,
        &Some(InputEvent::MouseDown {
            button: crate::core::events::MouseButton::Left,
            x: 0,
            y: 0,
            time_ms: 0,
        }),
    );
    let boxes = m.layout_boxes(&c.virtual_keyboard);
    let lmb = boxes
        .iter()
        .find(|b| b.key.code == KeyCode::MouseLeft)
        .expect("游戏板应有「左键」键帽");
    assert!(lmb.glow > 0.9, "左键按下应全亮，实际 {}", lmb.glow);
    let rmb = boxes
        .iter()
        .find(|b| b.key.code == KeyCode::MouseRight)
        .expect("游戏板应有「右键」键帽");
    assert_eq!(rmb.glow, 0.0, "右键不该被左键带着亮");

    // 松开 → 当帧熄灭（松开即灭，与键盘键同语义）。
    m.tick(
        &t,
        &c,
        &Some(InputEvent::MouseUp {
            button: crate::core::events::MouseButton::Left,
            x: 0,
            y: 0,
            time_ms: 10,
        }),
    );
    let boxes = m.layout_boxes(&c.virtual_keyboard);
    let lmb = boxes
        .iter()
        .find(|b| b.key.code == KeyCode::MouseLeft)
        .expect("应有「左键」键帽");
    assert_eq!(lmb.glow, 0.0, "松开那一帧高亮必须清零，实际 {}", lmb.glow);
}

/// ★★ 「点键帽」那条路也要点亮（修）。
///
/// 点在键帽上时 `Runtime::vk_pointer_begin` 会**主动吃掉**这条鼠标事件（不给拖尾
/// 留一笔），事件因此进不了 `tick`。鼠标键帽更是连注入都做不到（没有可注入的 VK），
/// 旧实现于是"注入失败 + 吞掉事件 + 键帽不亮"三头落空 —— 用户看到的就是"点了没反应"。
/// [`VirtualKeyboardModule::note_press`] 是这条路的补记入口，这里钉住它。
#[test]
fn note_press_lights_a_keycap_without_an_input_event() {
    let mut c = cfg();
    c.virtual_keyboard.layout = "keymouse_fps".to_string();
    let mut m = VirtualKeyboardModule::new(&c);
    assert_eq!(m.glow_of(KeyCode::MouseLeft, m.now_s(), true), 0.0);

    m.note_press(KeyCode::MouseLeft, true);
    assert!(
        m.glow_of(KeyCode::MouseLeft, m.now_s(), true) > 0.9,
        "记一次按下应立刻点亮"
    );
    assert!(m.held.contains(&KeyCode::MouseLeft), "按下态要记进 held");

    // 抬起：移出 held，高亮当帧熄灭（松开即灭，与 KeyUp 同款，无淡出斜坡）。
    m.note_press(KeyCode::MouseLeft, false);
    assert!(!m.held.contains(&KeyCode::MouseLeft));
    assert!(
        m.glow_of(KeyCode::MouseLeft, m.now_s(), true) == 0.0,
        "松开后必须立即熄灭"
    );
    assert!(
        m.glow_of(KeyCode::MouseRight, m.now_s(), true) == 0.0,
        "不该波及另一颗键"
    );
}

/// ★ 滚轮是脉冲事件（没有"抬起"）：上/下滚各记一次按下时刻，走最小可见
/// 窗口、由 sweep 收走；横向倾斜不记。中/侧键与普通键同一条按下通路。
///
/// 直接断言 `press_at`（键帽级点亮已在 `mouse_down_lights_the_game_board`
/// 验过同一条通路，这里不重复摆几何）。
#[test]
fn wheel_and_extra_mouse_buttons_reach_the_timeline() {
    let c = cfg();
    let mut m = VirtualKeyboardModule::new(&c);
    let t = Tick {
        raw_ms: 16.0,
        smooth_ms: 16.0,
        dt_ms: 16.0,
        elapsed_ms: 1.0,
    };
    m.tick(
        &t,
        &c,
        &Some(InputEvent::MouseWheel {
            delta: 120,
            horizontal: false,
            x: 0,
            y: 0,
            time_ms: 0,
        }),
    );
    assert!(m.press_at.contains_key(&KeyCode::WheelUp), "上滚要记时刻");
    assert!(
        !m.press_at.contains_key(&KeyCode::WheelDown),
        "下滚不该被带上"
    );

    m.tick(
        &t,
        &c,
        &Some(InputEvent::MouseWheel {
            delta: -120,
            horizontal: false,
            x: 0,
            y: 0,
            time_ms: 0,
        }),
    );
    assert!(m.press_at.contains_key(&KeyCode::WheelDown), "下滚要记时刻");

    // 横向倾斜：不记（键帽里没有它）。
    m.press_at.clear();
    m.tick(
        &t,
        &c,
        &Some(InputEvent::MouseWheel {
            delta: 120,
            horizontal: true,
            x: 0,
            y: 0,
            time_ms: 0,
        }),
    );
    assert!(m.press_at.is_empty(), "横向倾斜不该点亮任何键帽");

    // 中键/侧键按下 → 记"按住"；抬起 → 清。
    for (btn, code) in [
        (
            crate::core::events::MouseButton::Middle,
            KeyCode::MouseMiddle,
        ),
        (crate::core::events::MouseButton::X1, KeyCode::MouseX1),
        (crate::core::events::MouseButton::X2, KeyCode::MouseX2),
    ] {
        m.press_at.clear();
        m.held.clear();
        m.tick(
            &t,
            &c,
            &Some(InputEvent::MouseDown {
                button: btn,
                x: 0,
                y: 0,
                time_ms: 0,
            }),
        );
        assert!(
            m.held.contains(&code) && m.press_at.contains_key(&code),
            "{code:?} 按下要进时间线"
        );
        m.tick(
            &t,
            &c,
            &Some(InputEvent::MouseUp {
                button: btn,
                x: 0,
                y: 0,
                time_ms: 0,
            }),
        );
        assert!(!m.held.contains(&code), "{code:?} 抬起要清按住态");
    }

    // 滚轮脉冲没有"抬起"，只能靠 sweep 收走。
    m.press_at.clear();
    m.press_at.insert(KeyCode::WheelUp, m.now_s() - 10.0);
    m.sweep(m.now_s());
    assert!(
        !m.press_at.contains_key(&KeyCode::WheelUp),
        "过期脉冲要被 sweep 收走"
    );
}

/// 新鼠标键码族在"键名 → 键码 → 键名"上必须闭环（方案 JSON 的 keys 表靠这个）。
#[test]
fn mouse_code_names_round_trip() {
    for code in [
        KeyCode::MouseLeft,
        KeyCode::MouseRight,
        KeyCode::MouseMiddle,
        KeyCode::MouseX1,
        KeyCode::MouseX2,
        KeyCode::WheelUp,
        KeyCode::WheelDown,
    ] {
        assert_eq!(
            crate::modules::virtual_keyboard::layout::parse_code(
                crate::modules::virtual_keyboard::layout::code_to_name(code)
            ),
            Some(code),
            "{code:?} 往返失败"
        );
    }
}

#[test]
fn geometry_fits_screen() {
    let c = cfg();
    let mut m = VirtualKeyboardModule::new(&c);
    m.set_screen(ScreenRect {
        x: 0,
        y: 0,
        w: 1920,
        h: 1080,
    });
    let boxes = m.layout_boxes(&c.virtual_keyboard);
    assert!(!boxes.is_empty());
    for b in &boxes {
        assert!(
            b.rect.w > 0.0 && b.rect.h > 0.0,
            "键帽尺寸应为正：{:?}",
            b.rect
        );
        assert!(
            b.rect.x >= 0.0 && b.rect.y >= 0.0,
            "不该画出屏幕左上角之外：{:?}",
            b.rect
        );
    }
    let max_x = boxes
        .iter()
        .map(|b| b.rect.x + b.rect.w)
        .fold(0.0f32, f32::max);
    let max_y = boxes
        .iter()
        .map(|b| b.rect.y + b.rect.h)
        .fold(0.0f32, f32::max);
    assert!(max_x <= 1920.0, "整块键盘该在屏内，实际右边缘 {max_x}");
    assert!(max_y <= 1080.0, "整块键盘该在屏内，实际下边缘 {max_y}");
}

#[test]
fn layout_has_104_keys() {
    let c = cfg();
    let m = VirtualKeyboardModule::new(&c);
    let boxes = m.layout_boxes(&c.virtual_keyboard);
    assert_eq!(boxes.len(), 104, "ANSI 104 布局应恰好 104 个键位");
}

#[test]
fn draw_emits_commands() {
    let c = cfg();
    let mut m = VirtualKeyboardModule::new(&c);
    let t = Tick {
        raw_ms: 16.0,
        smooth_ms: 16.0,
        dt_ms: 16.0,
        elapsed_ms: 1.0,
    };
    m.tick(&t, &c, &Some(key('a', false)));
    let mut list = DrawList::new();
    m.draw(&mut list, &c);
    assert!(list.cmds().len() > 100, "104 个键帽至少该有上百条指令");
}

/// ★ 用户口径：侧键 / 滚轮 / **移动指示器**永远压在左右键与机身上面。
///
/// 运行时此前把指示器画在键帽**之前**（注释写的是"机身之上、键帽之下"），按住左右键
/// 就把它盖住了；而编辑器里它是数组最后一件（最上层）——两边不一致，用户看编辑器
/// 以为在最上面，真机却被挡。判据：整帧**最后一条填充**是指示器的圆。
#[test]
fn move_indicator_sits_on_top_of_every_part() {
    use crate::core::draw::DrawCmd;

    let mut c = cfg();
    c.virtual_keyboard.layout = "mouse_1".to_string();
    let mut m = VirtualKeyboardModule::new(&c);
    m.set_screen(ScreenRect {
        x: 0,
        y: 0,
        w: 1920,
        h: 1080,
    });
    let mut list = DrawList::new();
    m.draw(&mut list, &c);

    let fills: Vec<&DrawCmd> = list
        .cmds()
        .iter()
        .filter(|cmd| matches!(cmd, DrawCmd::Fill { .. }))
        .collect();
    assert!(
        fills.len() > 5,
        "鼠标方案也该有若干填充指令（键帽 / 机身 / 指示器）"
    );
    // 指示器的圆点是 10 边形填充（`fill_polygon(circle_poly(..))`），很小；
    // 键帽/机身的多边形要大得多。最后一条填充必须是个"小东西"= 圆点还在最上层。
    match fills.last() {
        Some(DrawCmd::Fill {
            shape: crate::core::draw::Shape::Polyline { points, closed },
            ..
        }) if *closed => {
            let pts = list.range(*points);
            assert!(
                pts.len() <= 16,
                "最后一条填充的点数 {} 不像指示器圆点",
                pts.len()
            );
            let (mut x0, mut x1) = (f32::MAX, f32::MIN);
            let (mut y0, mut y1) = (f32::MAX, f32::MIN);
            for p in pts {
                x0 = x0.min(p.x);
                x1 = x1.max(p.x);
                y0 = y0.min(p.y);
                y1 = y1.max(p.y);
            }
            assert!(
                x1 - x0 < 32.0 && y1 - y0 < 32.0,
                "最后一条填充尺寸 {}×{} 太大，不像指示器圆点（说明它被别的零件盖住了）",
                x1 - x0,
                y1 - y0
            );
        }
        other => {
            panic!("最后一条填充应是指示器的圆点（它必须最上层，不许被键帽盖住），实得 {other:?}")
        }
    }
}

/// 全局色相必须同时改变矢量图例色与皮肤位图像素——只改前者会让皮肤-ddnet
/// 这类皮肤"滑条动了、主画面没变"（用户明确要求图片也跟着调）。
#[test]
fn global_hue_tints_legend_and_skin_pixels() {
    use crate::core::draw::DrawCmd;

    let mut base = cfg();
    base.virtual_keyboard.style = "skin-ddnet".into();
    let mut shifted = base.clone();
    shifted.virtual_keyboard.hue_shift = 180.0;
    let draw = |c: &Config| {
        let mut m = VirtualKeyboardModule::new(c);
        let t = Tick {
            raw_ms: 16.0,
            smooth_ms: 16.0,
            dt_ms: 16.0,
            elapsed_ms: 1.0,
        };
        m.tick(&t, c, &Some(key('a', false)));
        let mut list = DrawList::new();
        m.draw(&mut list, c);
        list
    };
    let plain = draw(&base);
    let tinted = draw(&shifted);
    let text_colors = |l: &DrawList| -> Vec<Argb> {
        let mut colors: Vec<Argb> = l
            .cmds()
            .iter()
            .filter_map(|cmd| match cmd {
                DrawCmd::TextInBox { color, .. } => Some(*color),
                _ => None,
            })
            .collect();
        colors.sort_by_key(|c| c.0);
        colors.dedup();
        colors
    };
    let c0 = text_colors(&plain);
    let c1 = text_colors(&tinted);
    assert!(!c0.is_empty(), "应有图例文字");
    assert_ne!(
        c0, c1,
        "整体色相应改变矢量图例色（描边灰阶可不变）\n{c0:?}\n{c1:?}"
    );
    let b0 = plain.images().first().expect("皮肤-ddnet 应产出皮肤位图");
    let b1 = tinted.images().first().expect("皮肤-ddnet 应产出皮肤位图");
    // 默认皮肤图是彩色图，HSV 旋转会改像素——这里钉住色相确实传到了皮肤
    // 合成路径（不同角度落不同缓存条目）；彩色像素的真实旋转由 skin.rs 单测覆盖。
    assert!(!std::rc::Rc::ptr_eq(b0, b1), "整体色相应进入皮肤合成缓存键");
}

/// ★ 描边是最轻方案：不改 DrawCmd，8 次偏移 TextInBox + 原位文字。
/// 只在有皮肤图的风格（skin-ddnet）生效；默认风格指令数不变。
#[test]
fn skin_text_outline_emits_halo_only_with_skin() {
    use crate::core::draw::DrawCmd;

    // ★ 描边默认黑色（推翻「跟随文字色」）。皮肤-ddnet 文字 #F2F2EC 与
    // 黑色描边异色，故可按色分离计数。
    let halo = Argb::BLACK;
    let count_outline = |style: &str| -> usize {
        let mut c = cfg();
        c.virtual_keyboard.style = style.to_string();
        let mut m = VirtualKeyboardModule::new(&c);
        let t = Tick {
            raw_ms: 16.0,
            smooth_ms: 16.0,
            dt_ms: 16.0,
            elapsed_ms: 1.0,
        };
        m.tick(&t, &c, &Some(key('a', false)));
        let mut list = DrawList::new();
        m.draw(&mut list, &c);
        list.cmds()
            .iter()
            .filter(|cmd| matches!(cmd, DrawCmd::TextInBox { color, .. } if *color == halo))
            .count()
    };
    let with_skin = count_outline("skin-ddnet");
    let without_skin = count_outline("curseen_default");
    assert_eq!(without_skin, 0, "矢量键帽不得产生描边指令");
    let labels = {
        let c = cfg();
        let m = VirtualKeyboardModule::new(&c);
        m.layout_boxes(&c.virtual_keyboard)
            .iter()
            .filter(|b| !b.label.is_empty())
            .count()
    };
    // ★ 黑色描边（与文字不同色）：每颗皮肤键 8 条描边指令（文字本体另色，不计）。
    assert_eq!(
        with_skin,
        labels * 8,
        "每颗皮肤键应 8 条黑色描边指令，实得 {with_skin}（labels={labels}）"
    );

    // 面板选「全透明」= 关闭：不得再白画 8 遍。
    let mut c_off = cfg();
    c_off.virtual_keyboard.style = "skin-ddnet".into();
    c_off.virtual_keyboard.style_overrides.insert(
        "skin-ddnet".into(),
        [(
            "roles.key.idle.text_outline".to_string(),
            crate::core::config::ParamValue::Color("#00000000".into()),
        )]
        .into_iter()
        .collect(),
    );
    let mut m_off = VirtualKeyboardModule::new(&c_off);
    let t_off = Tick {
        raw_ms: 16.0,
        smooth_ms: 16.0,
        dt_ms: 16.0,
        elapsed_ms: 1.0,
    };
    m_off.tick(&t_off, &c_off, &Some(key('a', false)));
    let mut list_off = DrawList::new();
    m_off.draw(&mut list_off, &c_off);
    let transparent_cnt = list_off
        .cmds()
        .iter()
        .filter(|cmd| matches!(cmd, DrawCmd::TextInBox { color, .. } if *color == halo))
        .count();
    assert_eq!(
        transparent_cnt, 0,
        "全透明描边色应不再产生 8 向描边指令（描边关闭）"
    );
}

/// ★ 命中区（`layout_rects_with`）与画出来的键帽（`layout_boxes_with`）必须逐颗一致。
///
/// 拆成两条路是为了省掉每帧对 165 颗键的克隆与 `GetKeyState`，代价是"两份几何"的
/// 漂移风险。一旦漂移，症状是**看得见的键帽与点得中的键帽错位**——差几个像素肉眼
/// 完全看不出来，但鼠标落在键帽边缘就会漏一次输入。所以把它钉成断言。
#[test]
fn hit_rects_match_drawn_boxes() {
    for id in ["ansi_104", "ansi_60"] {
        let mut c = cfg();
        c.virtual_keyboard.layout = id.to_string();
        let m = VirtualKeyboardModule::new(&c);
        let s = &c.virtual_keyboard;
        let vk_cfg = vk_config::VkConfig::load(s);

        let boxes = m.layout_boxes_with(s, &vk_cfg);
        let rects = m.layout_rects_with(s, &vk_cfg);
        assert_eq!(boxes.len(), rects.len(), "{id}：两条路的键数应一致");
        for (b, (code, rect)) in boxes.iter().zip(rects.iter()) {
            assert_eq!(b.code(), *code, "{id}：键序应一致");
            assert_eq!(b.rect, *rect, "{id}：{code:?} 的矩形应逐位一致");
        }
    }
}

/// ★ 每一颗出厂键帽都得能注入。
///
/// 方案 JSON 是**用户可写的**：写了一个我们没做映射的键码，那枚键帽就会"点了没
/// 反应"，而面板上不会有任何提示。出厂两套必须 100% 命中——这条断言就是兜住
/// "布局加了新键、`to_vk` 忘了跟"的那一类改动。
#[test]
fn every_builtin_key_is_injectable() {
    for id in ["ansi_104", "ansi_60"] {
        let mut c = cfg();
        c.virtual_keyboard.layout = id.to_string();
        let m = VirtualKeyboardModule::new(&c);
        let s = &c.virtual_keyboard;
        let vk_cfg = vk_config::VkConfig::load(s);
        for (code, _) in m.layout_rects_with(s, &vk_cfg) {
            assert!(
                crate::platform::input::vk::to_vk_ext(code).is_some(),
                "{id} 的 {code:?} 没有注入映射 —— 鼠标点它会毫无反应"
            );
        }
    }
}

/// ★ 端到端：发布真实几何后，点**每一颗**键帽的正中都能命中**那颗**键。
///
/// 这条把"用户报的点了没反应"整条路径一次钉住：几何 → 发布到共享区 → 钩子侧判定。
/// 只测其中一段都会漏 —— 发布对了但坐标空间不对（键盘用虚拟桌面物理像素、钩子给的是
/// MSLLHOOKSTRUCT 的 `pt`，两者必须同一空间）时，前面所有单测照样全绿，而实际点哪儿
/// 都不中。多显示器（原点为负）尤其容易踩，这里用带负原点的虚拟桌面跑一遍。
#[test]
fn hit_finds_the_clicked_key_end_to_end() {
    // 命中区是进程级共享区：与用它家的其它用例串行（见 `hit::test_lock`）。
    let _g = crate::platform::input::hit::test_lock()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    for id in ["ansi_104", "ansi_60"] {
        for screen in [
            ScreenRect {
                x: 0,
                y: 0,
                w: 1920,
                h: 1080,
            },
            // 双屏且左屏为主：虚拟桌面原点为负。
            ScreenRect {
                x: -1920,
                y: -200,
                w: 3840,
                h: 1280,
            },
        ] {
            let mut c = cfg();
            c.virtual_keyboard.layout = id.to_string();
            let mut m = VirtualKeyboardModule::new(&c);
            m.set_screen(screen);
            m.publish_hit_region(&c.virtual_keyboard);

            let rects = m.layout_rects_with(
                &c.virtual_keyboard,
                &vk_config::VkConfig::load(&c.virtual_keyboard),
            );
            assert!(!rects.is_empty());
            for (code, r) in &rects {
                let (cx, cy) = ((r.x + r.w / 2.0) as i32, (r.y + r.h / 2.0) as i32);
                assert_eq!(
                    crate::platform::input::hit::hit(cx, cy),
                    Some(*code),
                    "{id} @ {screen:?}：点键帽正中 {cx},{cy} 应命中 {code:?}，矩形 {r:?}"
                );
            }
            // 键盘之外的点必须落空（否则会吞掉用户在别处的点击）。
            let outside = (screen.x - 50, screen.y - 50);
            assert_eq!(
                crate::platform::input::hit::hit(outside.0, outside.1),
                None,
                "{id}：键盘之外的点不该被吞"
            );
        }
    }
    // 复原全局状态，别影响同进程的其它用例。
    crate::platform::input::hit::publish(Vec::new(), false);
}

/// 命中区只在"键盘开着且没勾穿透"时活跃：勾上穿透后必须发布非活跃标记，
/// 否则鼠标点键帽仍会被钩子吞掉，而用户以为已经变成纯展示了。
#[test]
fn hit_region_follows_enable_and_click_through() {
    let _g = crate::platform::input::hit::test_lock()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let mut c = cfg();
    let m = VirtualKeyboardModule::new(&c);
    let s = &mut c.virtual_keyboard;

    m.publish_hit_region(s);
    assert!(
        crate::platform::input::hit::is_active(),
        "开着且没穿透 → 应可点"
    );

    s.click_through = true;
    m.publish_hit_region(s);
    assert!(
        !crate::platform::input::hit::is_active(),
        "勾了穿透 → 不该再吞点击"
    );

    s.click_through = false;
    s.enabled = false;
    m.publish_hit_region(s);
    assert!(
        !crate::platform::input::hit::is_active(),
        "关掉功能 → 不该再吞点击"
    );

    // 复原（本用例与 hits.rs 的用例同进程，别把全局状态留给别人）。
    s.enabled = true;
    m.publish_hit_region(s);
}

// ── 描边四边等厚（用户报告）─────────────────────────────

/// ★ 回归锁：键帽矩形必须落在**整数物理像素**上。
///
/// 用户实测的现象是"右侧和上方描边 2px、左侧和下方 1px，而且不同键帽变厚的边不一样"。
/// 直接成因是描边墨迹压在半像素上被抗锯齿摊开，而**半像素来自偏移的百分比**：
/// 水平偏移 0.5% × 屏宽 1921 = 9.605，`x0` 从此带上小数尾巴，每颗键都跟着偏。
///
/// 对旧代码是真红：没有吸附时 `x0 + x_u*step` 的小数尾巴会一直传到 `KeyBox::rect`。
#[test]
fn key_rects_snap_to_whole_pixels_with_a_fractional_offset() {
    let mut c = cfg();
    // 奇数屏宽 + 0.5% 偏移 → x0 必然带小数（1921 * 0.005 = 9.605）。
    c.virtual_keyboard.right_offset = 0.5;
    c.virtual_keyboard.bottom_offset = 5.0;
    let mut m = VirtualKeyboardModule::new(&c);
    m.set_screen(ScreenRect {
        x: 0,
        y: 0,
        w: 1921,
        h: 1080,
    });
    let boxes = m.layout_boxes(&c.virtual_keyboard);
    assert!(!boxes.is_empty(), "104 方案应算出键位");
    for b in &boxes {
        let r = b.rect;
        assert_eq!(r.x.fract(), 0.0, "键 {:?} 的 x 未吸附: {}", b.key.code, r.x);
        assert_eq!(r.y.fract(), 0.0, "键 {:?} 的 y 未吸附: {}", b.key.code, r.y);
        assert_eq!(r.w.fract(), 0.0, "键 {:?} 的 w 未吸附: {}", b.key.code, r.w);
        assert_eq!(r.h.fract(), 0.0, "键 {:?} 的 h 未吸附: {}", b.key.code, r.h);
        assert!(r.w >= 1.0 && r.h >= 1.0, "吸附后不该被压没: {r:?}");
    }
}

/// ★ 回归锁：整数矩形 + 整数笔宽 ⇒ 描边墨迹正好是**最外一圈像素**，四边等厚。
///
/// 判据就是那句人话："墨迹左缘 = 键帽左缘，墨迹右缘 = 键帽右缘，厚度 = 笔宽"。
/// 旧代码笔宽 1.5 时这一圈必然跨到第二行（那半行往哪边摊不等），四边厚度就不一样。
///
/// ★★ 这条的**几何式子重写过一次**，因为原式子把 windui 的 API 语义记反了：
/// `stroke_round_rect` 传入的矩形是**墨迹外框**（库内部再内缩半个笔宽建中心线），
/// 不是中心线。旧断言 `stroke.x - hw == r.x` 假定"传入即中心线"，于是 `cap_rects` 预先
/// 内缩半个笔宽也能满足它——**测试绿着，产品却把左/上两条描边弄丢了**（用户实测截图）。
/// 像素那半在 `main/tests/vk_border_pixels.rs`（分层门禁：modules 层禁引 `windui`，
/// 而数像素必须握渲染后端）。这里只把"矩形必须落在整数像素、且就是键帽矩形本身"这层契约钉住。
#[test]
fn cap_border_is_exactly_one_pixel_ring_on_all_four_sides() {
    let r = Rect::new(10.0, 20.0, 32.0, 32.0);
    // 描边粗细全局化（2026-12-15）：笔宽参数化——钉出厂 1.0 与粗描边 3.0 两档，
    // 契约对任意笔宽成立（"传入矩形 = 键帽矩形、内衬接描边内缘"）。
    for w in [1.0f32, 3.0] {
        let (stroke, stroke_w, fill) = cap_rects(r, 6.0, w);
        assert_eq!(stroke_w, w, "笔宽必须原样返回");
        // 传入矩形 = 键帽矩形本身：不许预先内缩，也不许多出半像素（半像素边会被物理像素吸附推走）。
        assert_eq!(stroke, r, "描边墨迹框必须就是键帽矩形");
        for v in [stroke.x, stroke.y, stroke.w, stroke.h] {
            assert_eq!(v.fract(), 0.0, "墨迹框的边与尺寸都得落在整数像素：{v}");
        }
        // 墨迹四边外缘 == 键帽四边，厚度 == 笔宽（上下左右一式一份，不多不少）。
        assert_eq!(stroke.x, r.x, "左缘");
        assert_eq!(stroke.y, r.y, "上缘");
        assert_eq!(stroke.x + stroke.w, r.x + r.w, "右缘");
        assert_eq!(stroke.y + stroke.h, r.y + r.h, "下缘");
        // 填色接在描边内缘：不重叠（半透明描边不会叠深）、不留缝（不漏背景）。
        assert_eq!(fill.x, r.x + stroke_w);
        assert_eq!(fill.y, r.y + stroke_w);
        assert_eq!(fill.x + fill.w, r.x + r.w - stroke_w);
        assert_eq!(fill.y + fill.h, r.y + r.h - stroke_w);
    }

    // ★ 圆角 0 是另一条描边分支（墨迹**压在边界上**，经 `.5` 向上吸附后右/下落到框外一列），
    // 内衬必须跟着改接法：左/上内缩、右/下顶到框边。否则 gap>0 时右/下露出一列背景
    // （用户实测 ansi_104 + 单色-终端绿 radius=0 / gap=9：
    // 截图横切面 `16=描边 | 17..59=填色 | 60=纯背景 | 61=描边`）。
    let (stroke0, w0, fill0) = cap_rects(r, 0.0, 1.0);
    assert_eq!(stroke0, r, "圆角 0 的墨迹框也必须是键帽矩形本身");
    assert_eq!(fill0.x, r.x + w0, "左：内衬接在框内那条描边之后");
    assert_eq!(fill0.y, r.y + w0, "上：内衬接在框内那条描边之后");
    assert_eq!(
        fill0.x + fill0.w,
        r.x + r.w,
        "右：内衬必须顶到框边，才接得上框外那列描边"
    );
    assert_eq!(fill0.y + fill0.h, r.y + r.h, "下：同上");
    // gap=0 时邻键的左描边正好共用这一列，所以这样接不会把相邻分隔线加粗。
    assert_eq!(fill0.w, r.w - w0, "圆角 0 只内缩左/上 ⇒ 宽 = w − 笔宽");
}

/// 风格里的圆角/侧壁厚度是**逻辑像素**，与 unit/gap 同款乘全局缩放与 DPI。
///
/// 反证：改前键帽直接拿 `style.radius` 当物理像素，150% 屏上圆角只有标称的 2/3，
/// 而机身圆角乘了 `scale*dpi` —— 同一套风格、同一块屏，两种观感。
#[test]
fn cap_radius_and_depth_scale_with_zoom_and_dpi() {
    assert!((cap_radius_px(6.0, 1.0, 1.5) - 9.0).abs() < 1e-5, "150% 屏");
    assert!(
        (cap_radius_px(6.0, 2.0, 1.0) - 12.0).abs() < 1e-5,
        "200% 缩放"
    );
    assert!(
        (cap_radius_px(8.0, 1.5, 1.25) - 15.0).abs() < 1e-5,
        "缩放×DPI"
    );
    assert_eq!(cap_radius_px(-3.0, 1.0, 1.0), 0.0, "负值按 0 处理");
    assert!((cap_depth_px(5.0, 1.0, 1.25) - 6.25).abs() < 1e-5);
    assert!((cap_depth_px(4.0, 2.0, 1.0) - 8.0).abs() < 1e-5);
    assert_eq!(cap_depth_px(-1.0, 1.0, 1.0), 0.0);
}

fn gap_catalog(label: &str) -> (std::path::PathBuf, registry::VkCatalog) {
    use std::fs;
    let dir = std::env::temp_dir().join(format!("curseen-vk-hit-{}-{label}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("临时目录");
    fs::write(
        dir.join("board.layout.json"),
        r##"{"schema":1,"kind":"layout","id":"board","name":"B","rows":[{"keys":[{"code":"A"},{"code":"B"}]}]}"##,
    )
    .expect("写布局");
    for (id, gap, fill) in [("s0", 0, "#FF0000FF"), ("s6", 6, "#00FF00FF")] {
        fs::write(
            dir.join(format!("{id}.style.json")),
            format!(
                r##"{{"schema":1,"kind":"style","id":"{id}","name":"{id}","tokens":{{"gap":{gap},"fill":"{fill}"}}}}"##
            ),
        )
        .expect("写风格");
    }
    let c = registry::load_catalog(&dir);
    (dir, c)
}

fn rects_for_style(
    c: &registry::VkCatalog,
    style: &str,
) -> (Vec<(KeyCode, Rect)>, VirtualKeyboardModule) {
    let mut s = cfg().virtual_keyboard;
    s.layout = "board".into();
    s.style = style.into();
    let vc = vk_config::VkConfig::load_with_catalog(&s, c);
    let m = VirtualKeyboardModule::new(&cfg());
    (m.layout_rects_with(&s, &vc), m)
}

#[test]
fn style_change_republishes_hit_boxes() {
    let (dir, c) = gap_catalog("gap");
    let (r0, _) = rects_for_style(&c, "s0");
    let (r6, _) = rects_for_style(&c, "s6");
    assert_eq!(r0.len(), r6.len());
    let dpi = crate::platform::display::dpi_scale();
    let d0 = r0[1].1.x - r0[0].1.x;
    let d6 = r6[1].1.x - r6[0].1.x;
    assert!(
        ((d6 - d0) - 6.0 * dpi).abs() < 0.6,
        "gap 改变后命中矩形必须跟着换：d0={d0} d6={d6} dpi={dpi}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn click_injection_uses_layout_geometry_not_style_role() {
    let (dir, c) = gap_catalog("roles");
    let (a, _) = rects_for_style(&c, "s0");
    let (b, _) = rects_for_style(&c, "s6");
    let codes_a: Vec<KeyCode> = a.iter().map(|x| x.0).collect();
    let codes_b: Vec<KeyCode> = b.iter().map(|x| x.0).collect();
    assert_eq!(codes_a, codes_b, "风格只能改外观，不能改注入的键码");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn live_bounds_follow_style_gap() {
    let (dir, c) = gap_catalog("bounds");
    let mut s = cfg().virtual_keyboard;
    s.layout = "board".into();
    s.style = "s0".into();
    let vc0 = vk_config::VkConfig::load_with_catalog(&s, &c);
    let m = VirtualKeyboardModule::new(&cfg());
    let b0 = m.layout_world_bounds_with(&s, &vc0).expect("有包围盒");
    s.style = "s6".into();
    let vc6 = vk_config::VkConfig::load_with_catalog(&s, &c);
    let b6 = m.layout_world_bounds_with(&s, &vc6).expect("有包围盒");
    let dpi = crate::platform::display::dpi_scale();
    assert!(
        ((b6.2 - b0.2) - 6.0 * dpi).abs() < 0.6,
        "直播包围盒必须随风格 gap 变：w0={} w6={} dpi={dpi}",
        b0.2,
        b6.2
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn style_gap_does_not_distort_absolute_mouse_shapes() {
    use std::fs;
    let dir = std::env::temp_dir().join(format!(
        "curseen-vk-abs-gap-{}-{}",
        std::process::id(),
        MIN_VISIBLE_SEC as u32
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("临时目录");
    fs::write(
        dir.join("abs.layout.json"),
        r##"{"schema":1,"kind":"layout","id":"abs","name":"A","rows":[{"keys":[
            {"code":"MouseLeft","at":[1,1],"w":2.5,"h":3},
            {"code":"WheelUp","at":[4,1],"w":0.4,"h":0.6},
            {"code":"WheelDown","at":[4,2],"w":0.4,"h":0.6},
            {"code":"A","at":[0,0],"w":2,"h":1}
        ]}]}"##,
    )
    .expect("写绝对定位布局");
    for (id, gap) in [("g0", 0), ("g20", 20)] {
        fs::write(
            dir.join(format!("{id}.style.json")),
            format!(
                r##"{{"schema":1,"kind":"style","id":"{id}","name":"{id}","tokens":{{"gap":{gap}}}}}"##
            ),
        )
        .expect("写风格");
    }
    let c = registry::load_catalog(&dir);
    let mut s = cfg().virtual_keyboard;
    s.layout = "abs".into();
    let m = VirtualKeyboardModule::new(&cfg());
    let mut rects = Vec::new();
    for style in ["g0", "g20"] {
        s.style = style.into();
        let vc = vk_config::VkConfig::load_with_catalog(&s, &c);
        rects.push(m.layout_rects_with(&s, &vc));
    }
    assert_eq!(rects[0].len(), 4);
    let find = |rs: &Vec<(KeyCode, Rect)>, code| {
        rs.iter().find(|(c, _)| *c == code).expect("键位应存在").1
    };
    // ★ 口径修正：鼠标造型件整组**随键盘 gap 平移**（锚点 at*20），
    // 但尺寸与组内相对缝不变。旧口径「位置逐像素不变」会让 gap>0 时键盘向右
    // 膨胀、鼠标原地不动 → 鼠标被键盘淹没（用户实测 gap=15 错位约 363px）。
    // 此布局无机身，锚点取首只鼠标键 at=(1,1)，故整组平移 (1*20dpi, 1*20dpi)。
    let dpi = crate::platform::display::dpi_scale();
    let shift = 20.0 * dpi;
    for code in [KeyCode::MouseLeft, KeyCode::WheelUp, KeyCode::WheelDown] {
        let r0 = find(&rects[0], code);
        let r20 = find(&rects[1], code);
        assert_eq!(r0.w, r20.w, "鼠标件尺寸不该被 gap 拉散：{code:?}");
        assert_eq!(r0.h, r20.h, "鼠标件高度不该被 gap 拉散：{code:?}");
        assert!(
            ((r20.x - r0.x) - shift).abs() < 1.0 && ((r20.y - r0.y) - shift).abs() < 1.0,
            "鼠标整组应随 gap 平移锚点量：{code:?} 位移 {} / {}（期望 {shift}）",
            r20.x - r0.x,
            r20.y - r0.y
        );
    }
    // 键盘键即使写成绝对坐标 at，也照常吃 gap（宽 2u 的键多补一道缝）。
    let a0 = find(&rects[0], KeyCode::Char('a'));
    let a20 = find(&rects[1], KeyCode::Char('a'));
    assert!(
        ((a20.w - a0.w) - 20.0 * dpi).abs() < 1.0,
        "键盘键必须随 gap 变宽：{} -> {}",
        a0.w,
        a20.w
    );
    // 组内相对缝在两个 gap 下都保持 unit 尺度（平移不能改变组内关系）。
    for (rs, label) in [(&rects[0], "gap0"), (&rects[1], "gap20")] {
        let left = find(rs, KeyCode::MouseLeft);
        let wheel = find(rs, KeyCode::WheelUp);
        assert!(
            ((wheel.x - (left.x + left.w)) - 0.5 * left.w / 2.5).abs() < 1.0,
            "{label}：左右键与滚轮的造型缝应按 unit 保持，实际 {}",
            wheel.x - (left.x + left.w)
        );
    }
    let _ = fs::remove_dir_all(&dir);
}

/// ★ 回归（用户实测）：混合布局（键盘+鼠标机身）改 gap 时，
/// 鼠标必须紧跟键盘、不被向右膨胀的键盘键淹没。
///
/// 复刻用户的 ansi_104_custom 几何关系：鼠标机身 backdrop.at=(23.9,3.0)、
/// 左右键 at≈23.9/25.8，键盘第 24 列 at=24。断言鼠标左键与「第 24 列键」
/// 的相对水平偏移在 gap=0 与 gap=15 下几乎相同（旧实现会漂移 ≈15*24dpi）。
#[test]
fn mixed_layout_mouse_follows_keyboard_gap() {
    use std::fs;
    let dir = std::env::temp_dir().join(format!(
        "curseen-vk-mix-gap-{}-{}",
        std::process::id(),
        MIN_VISIBLE_SEC as u32
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("临时目录");
    fs::write(
        dir.join("mix.layout.json"),
        r##"{"schema":1,"kind":"layout","id":"mix","name":"M","rows":[
            {"keys":[
                {"code":"A","at":[0,0],"w":1,"h":1},
                {"code":"NumLock","at":[24,1],"w":1,"h":1},
                {"code":"MouseLeft","at":[23.9,1],"w":1.7,"h":1.7},
                {"code":"MouseRight","at":[25.8,1],"w":1.7,"h":1.7},
                {"code":"WheelUp","at":[25.5,2.4],"w":0.4,"h":0.5}
            ]}
        ],"backdrop":{"x":23.9,"y":3.0,"w":3.6,"h":2.9,"radius":0,"role":"mouse.body"}}"##,
    )
    .expect("写混合布局");
    for (id, gap) in [("g0", 0), ("g15", 15)] {
        fs::write(
            dir.join(format!("{id}.style.json")),
            format!(
                r##"{{"schema":1,"kind":"style","id":"{id}","name":"{id}","tokens":{{"gap":{gap}}}}}"##
            ),
        )
        .expect("写风格");
    }
    let c = registry::load_catalog(&dir);
    let mut s = cfg().virtual_keyboard;
    s.layout = "mix".into();
    let m = VirtualKeyboardModule::new(&cfg());
    let find = |rs: &Vec<(KeyCode, Rect)>, code| {
        rs.iter().find(|(c, _)| *c == code).expect("键位应存在").1
    };
    let mut data = Vec::new();
    for style in ["g0", "g15"] {
        s.style = style.into();
        let vc = vk_config::VkConfig::load_with_catalog(&s, &c);
        data.push(m.layout_rects_with(&s, &vc));
    }
    assert_eq!(data[0].len(), 5);
    // 鼠标左键中心与键盘第 24 列（NumLock）中心的水平偏移，两个 gap 下应一致。
    let offsets: Vec<f32> = data
        .iter()
        .map(|rs| {
            let left = find(rs, KeyCode::MouseLeft);
            let num = find(rs, KeyCode::NumLock);
            (left.x + left.w / 2.0) - (num.x + num.w / 2.0)
        })
        .collect();
    assert!(
        (offsets[0] - offsets[1]).abs() < 4.0,
        "gap 变化不该让鼠标脱离键盘：gap0 偏移={} gap15 偏移={}（旧实现差约 {}px）",
        offsets[0],
        offsets[1],
        15.0 * crate::platform::display::dpi_scale() * 24.0
    );
    // 鼠标件宽度不随 gap 变（组内缝只按 unit）。rect_of 吸附整数像素，容 1px。
    let w0 = find(&data[0], KeyCode::MouseLeft).w;
    let w15 = find(&data[1], KeyCode::MouseLeft).w;
    assert!(
        (w0 - w15).abs() <= 1.0,
        "鼠标件尺寸不该被 gap 拉散：gap0={w0} gap15={w15}（若被拉散会差约 25px）"
    );
    let _ = fs::remove_dir_all(&dir);
}

/// ★ 回归（用户实测）：地图贴图必须画在描边内衬矩形里，不能铺满整颗键帽。
/// 旧实现位图铺 `b.rect`、描边走内缩 0.5px 的 `stroke_rect`，位图比描边外扩 1px →
/// 红框左/上侧贴图溢出。钉死 `map_image_target_rect == cap_rects().2`：位图与底色同框，
/// 描边正好压住位图边缘。
#[test]
fn map_image_stays_inside_cap_border() {
    let rect = Rect::new(100.0, 50.0, 60.0, 30.0);
    // 描边粗细全局化（2026-12-15）：cap_rects/map_image_target_rect 按传入笔宽参数化，
    // 钉 1.0（出厂）与 3.0（粗描边）两档——内衬/贴图矩形必须始终与描边同源。
    for w in [1.0f32, 3.0] {
        for radius in [6.0, 0.0] {
            let (stroke_rect, stroke_w, inner_rect) = super::cap_rects(rect, radius, w);
            let img = super::map_image_target_rect(rect, radius, w);
            assert_eq!(
                img, inner_rect,
                "贴图矩形必须等于底色内衬矩形（radius={radius} w={w}）"
            );
            // 位图四边都不得越过描边矩形（圆角 0 时右/下正好顶到框边，描边压在外面一列）。
            assert!(img.x >= stroke_rect.x, "贴图左边不得超出描边");
            assert!(img.y >= stroke_rect.y, "贴图上边不得超出描边");
            assert!(
                img.x + img.w <= stroke_rect.x + stroke_rect.w,
                "贴图右边不得超出描边（radius={radius}）"
            );
            assert!(
                img.y + img.h <= stroke_rect.y + stroke_rect.h,
                "贴图下边不得超出描边（radius={radius}）"
            );
            assert_eq!(stroke_w, w, "笔宽必须原样返回（w={w}）");
        }
    }
}

/// ★ 桌布推广到虚拟键盘（2026-12-16）：与桌宠共用 `keyboard_pet.deskmat_*`
/// 配置与同一套柔光位图；关闭时不出图，开启时出一张平滑位图且直播包围盒也外扩。
#[test]
fn vk_draws_shared_deskmat_and_bounds_include_glow() {
    use crate::core::draw::DrawCmd;
    let off_cfg = cfg(); // deskmat_enabled = false
    let mut on_cfg = off_cfg.clone();
    on_cfg.keyboard_pet.deskmat_enabled = true;
    on_cfg.keyboard_pet.deskmat_fill = "#123456FF".into();

    let images = |c: &Config| -> usize {
        let m = VirtualKeyboardModule::new(c);
        let mut list = DrawList::new();
        m.draw(&mut list, c);
        list.cmds()
            .iter()
            .filter(|cmd| matches!(cmd, DrawCmd::Image { nearest: false, .. }))
            .count()
    };
    assert_eq!(images(&off_cfg), 0, "关闭桌布时不应画柔光位图");
    assert_eq!(images(&on_cfg), 1, "开启桌布时应画一张柔光位图");

    let m_off = VirtualKeyboardModule::new(&off_cfg);
    let m_on = VirtualKeyboardModule::new(&on_cfg);
    let b_off = m_off
        .layout_world_bounds(&off_cfg.virtual_keyboard)
        .expect("默认布局有包围盒");
    let b_on = m_on
        .layout_world_bounds(&on_cfg.virtual_keyboard)
        .expect("默认布局有包围盒");
    assert!(
        b_on.2 > b_off.2 + 10.0 && b_on.3 > b_off.3 + 4.0,
        "直播包围盒应包含桌布外扩：off={b_off:?} on={b_on:?}"
    );
}

/// ★ 垂直偏移 0 时，含桌布+描边的完整内容必须仍贴屏幕底、不出屏。
/// 旧版按纯键帽底贴边 ⇒ 桌布外沿与描边余量出屏被截（用户报"底部截断"）。
#[test]
fn bottom_anchored_bounds_include_deskmat_and_stroke() {
    let screen_h = 1080.0_f32;
    for deskmat in [true, false] {
        let mut c = cfg();
        c.keyboard_pet.deskmat_enabled = deskmat;
        c.virtual_keyboard.bottom_offset = 0.0;
        c.virtual_keyboard.placement = "bottom_right".into();
        let mut m = VirtualKeyboardModule::new(&c);
        m.set_screen(crate::core::geometry::ScreenRect::new(
            0, 0, 1920, screen_h as i32,
        ));
        let b = m
            .layout_world_bounds_with(&c.virtual_keyboard, &m.vk_cfg_cached(&c.virtual_keyboard))
            .expect("默认布局有包围盒");
        let bottom = b.1 + b.3;
        assert!(
            bottom <= screen_h + 0.5 && bottom >= screen_h - 2.0,
            "偏移 0 时完整内容应贴屏幕底 {screen_h}，实得 {bottom:.1}（桌布={deskmat}）：{b:?}"
        );
    }
}

/// ★ 桌布四边统一外扩后，贴边补偿必须按 placement 覆盖四条对应边。
/// 旧实现只扣底边：top/left/right 在偏移很小时桌布外沿出屏被截。
/// 判据取绘制同款桌布矩形（geom 四周各外扩 `deskmat_extent`），四条边都要在屏内。
#[test]
fn deskmat_stays_inside_screen_on_every_anchored_edge() {
    let screen = ScreenRect::new(0, 0, 1920, 1080);
    for placement in ["top_left", "top_right", "bottom_left", "bottom_right"] {
        let mut c = cfg();
        c.keyboard_pet.deskmat_enabled = true;
        c.keyboard_pet.deskmat_fill = "#123456FF".into();
        c.virtual_keyboard.placement = placement.into();
        c.virtual_keyboard.top_offset = 0.0;
        c.virtual_keyboard.bottom_offset = 0.0;
        c.virtual_keyboard.left_offset = 0.0;
        c.virtual_keyboard.right_offset = 0.0;
        let mut m = VirtualKeyboardModule::new(&c);
        m.set_screen(screen);
        let vk_cfg = m.vk_cfg_cached(&c.virtual_keyboard);
        let g = m.geom(&c.virtual_keyboard, &vk_cfg);
        let extra = deskmat_extent(g.w, g.h);
        assert!(extra > 0.0, "{placement}: 夹具应给出非零桌布外扩");
        let mat = Rect::new(
            g.x0 - extra,
            g.y0 - extra,
            g.w + extra * 2.0,
            g.h + extra * 2.0,
        );
        assert!(
            mat.x >= screen.x as f32 - 0.5
                && mat.y >= screen.y as f32 - 0.5
                && mat.right() <= (screen.x + screen.w) as f32 + 0.5
                && mat.bottom() <= (screen.y + screen.h) as f32 + 0.5,
            "{placement}: 偏移 0 时整张桌布必须留在屏幕内，实得 {mat:?}（geom x0={} y0={}）",
            g.x0,
            g.y0
        );
    }
}

/// ★ 补偿只在贴边时生效：偏移已经盖过桌布外扩 + 描边余量时，
/// 开不开桌布都不得平移键盘（不改变桌面/中心附近的摆放）。
#[test]
fn deskmat_does_not_shift_keyboard_when_offset_clears_the_edge() {
    let screen = ScreenRect::new(0, 0, 1920, 1080);
    for placement in ["top_left", "top_right", "bottom_left", "bottom_right"] {
        let mut c = cfg();
        c.virtual_keyboard.placement = placement.into();
        c.virtual_keyboard.top_offset = 30.0;
        c.virtual_keyboard.bottom_offset = 30.0;
        c.virtual_keyboard.left_offset = 30.0;
        c.virtual_keyboard.right_offset = 30.0;
        c.keyboard_pet.deskmat_fill = "#123456FF".into();
        // 桌布开关在构造时缓存进模块字段：开关两组必须各建一个模块。
        let geom = |deskmat: bool| {
            let mut c = c.clone();
            c.keyboard_pet.deskmat_enabled = deskmat;
            let mut m = VirtualKeyboardModule::new(&c);
            m.set_screen(screen);
            let vk_cfg = m.vk_cfg_cached(&c.virtual_keyboard);
            m.geom(&c.virtual_keyboard, &vk_cfg)
        };
        let on = geom(true);
        let off = geom(false);
        assert_eq!(
            (on.x0, on.y0),
            (off.x0, off.y0),
            "{placement}: 偏移 30% 已远离屏幕边，桌布不得再平移键盘"
        );
    }
}


#[test]
fn nonzero_view_rotation_renders_projected_keyboard_without_panicking() {
    use crate::core::draw::DrawCmd;
    let mut c = cfg();
    c.virtual_keyboard.view_rot_y = 35.0;
    c.virtual_keyboard.view_rot_x = 12.0;
    let mut m = VirtualKeyboardModule::new(&c);
    m.set_screen(ScreenRect {
        x: 0,
        y: 0,
        w: 1920,
        h: 1080,
    });
    let mut list = DrawList::new();
    m.draw(&mut list, &c);
    assert!(!list.cmds().is_empty(), "3D 视角也必须画出键盘板");
    let has_fill = list.cmds().iter().any(|c| matches!(c, DrawCmd::Fill { .. }));
    assert!(has_fill, "3D 投影路径应包含键帽填充多边形");
    // 视角变化必须改变画面（非零投影不能退化成平面直画）。
    c.virtual_keyboard.view_rot_y = 0.0;
    c.virtual_keyboard.view_rot_x = 0.0;
    let mut flat = DrawList::new();
    m.draw(&mut flat, &c);
    let proj_fill = list
        .cmds()
        .iter()
        .find_map(|c| match c {
            DrawCmd::Fill { shape, .. } => Some(format!("{shape:?}")),
            _ => None,
        })
        .unwrap_or_default();
    let flat_fill = flat
        .cmds()
        .iter()
        .find_map(|c| match c {
            DrawCmd::Fill { shape, .. } => Some(format!("{shape:?}")),
            _ => None,
        })
        .unwrap_or_default();
    assert_ne!(proj_fill, flat_fill, "3D 视角与平面视角的绘制几何必须不同");
}

/// 非零 3D 视角下命中区必须与绘制同源：把键帽轮廓套上**同一份** `Projection`。
///
/// 旧实现只要任一 `view_rot_*` 非 0.01 就发布空命中区 + 非活跃标记，
/// 用户没勾「鼠标穿透」也点不动键盘。判据：投影后每颗键帽的中心都命中它自己，
/// 键盘之外的点不命中。
#[test]
fn hit_region_projects_keycaps_at_nonzero_view_angles() {
    use crate::platform::input::hit;

    let _g = hit::test_lock().lock().unwrap_or_else(|e| e.into_inner());
    let mut c = cfg();
    c.virtual_keyboard.view_rot_x = 12.0;
    c.virtual_keyboard.view_rot_y = 35.0;
    let mut m = VirtualKeyboardModule::new(&c);
    m.set_screen(ScreenRect {
        x: 0,
        y: 0,
        w: 1920,
        h: 1080,
    });
    let s = &c.virtual_keyboard;

    m.publish_hit_region(s);
    assert!(
        hit::is_active(),
        "非零视角 + 未勾「鼠标穿透」→ 命中区必须活跃（旧实现直接发布空区）"
    );

    // 直接调生产共享的投影构造：draw 与命中区发布走的就是它（不复制几何式，漂移即红）。
    let vk_cfg = m.vk_cfg_cached(s);
    let g = m.geom(s, &vk_cfg);
    let proj = projection_of(view_of(s), &g);

    assert_eq!(g.plate.keys.len(), 104, "ansi_104 应逐颗验证");
    for k in &g.plate.keys {
        let p = proj.project(k.rect.x + k.rect.w / 2.0, k.rect.y + k.rect.h / 2.0);
        assert_eq!(
            hit::hit(p.x as i32, p.y as i32),
            Some(k.def.code),
            "{:?} 投影后的键帽中心 ({:.1}, {:.1}) 应命中自己",
            k.def.code,
            p.x,
            p.y
        );
    }
    assert_eq!(hit::hit(-50, -50), None, "键盘之外的点不该被吞");

    // 复原全局命中区，别影响同进程的其它用例。
    hit::publish(Vec::new(), false);
}

/// ★ 投影命中不得退化成“外接矩形命中”：`HitKey.poly` 必须带着投影后的真实轮廓。
///
/// 用生产同一个 `projected_hit_key` 发一个菱形（bbox 四角都在形状外）：
/// 中心命中、bbox 内但在 poly 外的角落必须落空。若哪天把 poly 丢掉、只发 bbox，
/// 角落那条断言立刻红。
#[test]
fn projected_hit_key_keeps_polygon_not_just_bbox() {
    use crate::platform::input::hit;

    let _g = hit::test_lock().lock().unwrap_or_else(|e| e.into_inner());
    let code = KeyCode::Char('x');
    let diamond = [
        Point::new(50.0, 0.0),
        Point::new(100.0, 50.0),
        Point::new(50.0, 100.0),
        Point::new(0.0, 50.0),
    ];
    let hk = projected_hit_key(code, &diamond).expect("斜四边形应可发布");
    assert_eq!(hk.rect, Rect::new(0.0, 0.0, 100.0, 100.0), "bbox 应包住轮廓");
    assert!(hk.poly.is_some(), "必须发布归一化多边形，不能只发 bbox");
    hit::publish(vec![hk], true);

    assert_eq!(hit::hit(50, 50), Some(code), "形状中心应命中");
    assert_eq!(
        hit::hit(5, 5),
        None,
        "落在 bbox 内、但菱形轮廓之外 → 不得命中（退化成 bbox 就会命中）"
    );
    assert_eq!(hit::hit(95, 95), None, "另一个 bbox 角落同样不命中");

    hit::publish(Vec::new(), false);
}

/// ★ 3D 投影下的描边笔宽是**物理像素**口径，不随 `fit_scale` 缩放。
///
/// 平面路径给的是 `logical_len(POLY_BORDER_W)` / `physical_len(borderWidth)`；
/// 投影路径若再乘一次 `fit_scale`，同一颗键在不同视角下粗细就不同，也与
/// `plate.rs` 的物理像素约定矛盾。判据直接比 DrawList 里的笔宽序列。
#[test]
fn projected_stroke_width_stays_physical_across_view_angles() {
    use crate::core::draw::DrawCmd;

    let widths = |c: &Config| -> Vec<f32> {
        let m = VirtualKeyboardModule::new(c);
        let mut list = DrawList::new();
        m.draw(&mut list, c);
        list.cmds()
            .iter()
            .filter_map(|cmd| match cmd {
                DrawCmd::Stroke { width, .. } => Some(*width),
                _ => None,
            })
            .collect()
    };

    let dpi = crate::platform::display::dpi_scale();
    let poly_w = POLY_BORDER_W * dpi;
    assert!(poly_w > 1.0 && 3.0 > 1.0, "笔宽须高于 1px 下限才有区分度");
    let mut saw_border = false;
    let mut saw_poly = false;
    for layout in ["ansi_104", "mouse_1"] {
        let mut c = cfg();
        c.virtual_keyboard.layout = layout.to_string();
        // 高于 1px 下限，缩放差异才不会被 `.max(1.0)` 吃掉。
        c.virtual_keyboard.border_width = 3.0;
        let flat = widths(&c);
        assert!(!flat.is_empty(), "{layout}：平面视角应有描边指令");
        for w in &flat {
            saw_border |= (*w - 3.0).abs() < 1e-4;
            saw_poly |= (*w - poly_w).abs() < 1e-4;
        }
        c.virtual_keyboard.view_rot_x = 12.0;
        c.virtual_keyboard.view_rot_y = 35.0;
        assert_eq!(
            flat,
            widths(&c),
            "{layout}：笔宽是物理像素口径，3D 投影不得再乘 fit_scale"
        );
    }
    assert!(
        saw_border && saw_poly,
        "两档物理笔宽（矩形描边 3.0 / poly 轮廓 {poly_w}）都要被覆盖：\
         border={saw_border} poly={saw_poly}"
    );
}
