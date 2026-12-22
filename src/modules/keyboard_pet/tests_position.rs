//! 桌宠「位置 / 活动范围 / 裁切」回归（从 tests.rs 拆出，守单文件 3000 行门禁）。
//!
//! 三项都是用户实际反馈过的现象，各钉一条：
//! ① 活动宽度滑条过半无反应；② 面板偏移滑条无效；③ 人物活动时图像被裁。
use super::*;
use crate::modules::Module;

/// ★ 活动宽度必须在常用区间随滑条变化：旧版上限 `scene_w/2 - pet_w/2`≈256 把
/// 出厂 3(=300) 及更大的档全截成 256，滑条过半无反应（用户报"没起作用"）。
/// 现在 1..6 单调增长，7..10 才在画布边缘收口（避免人物走出屏幕）。
#[test]
fn activity_width_slider_is_monotonic_across_its_whole_range() {
    let scene = 612.0_f32;
    let ranges: Vec<f32> = [1.0, 2.0, 3.0, 4.0, 5.0, 6.0]
        .iter()
        .map(|w| {
            let mut cfg = Config::default();
            cfg.keyboard_pet.pet_scale = 1.0;
            cfg.keyboard_pet.activity_width = *w;
            KeyboardPetModule::activity_range_of(&cfg.keyboard_pet, scene)
        })
        .collect();
    for pair in ranges.windows(2) {
        assert!(
            pair[1] > pair[0],
            "活动宽度滑条必须单调递增，实得 {ranges:?}"
        );
    }
    assert!(ranges[0] > 0.0, "活动范围必须为正：{ranges:?}");
    assert!(
        (*ranges.last().expect("非空") - 600.0).abs() < 1e-4,
        "6 档应为 6 × pet_w(100) = 600，不再被 256 截断：{ranges:?}"
    );
}

/// 旧桌宠配置的 `margin` 是“距屏幕边的像素边距”，统一键盘后不能被百分比偏移吞掉。
/// 这里用真实 `dest_rect` 验证：非零 margin 必须把桌宠内容从对应屏幕边推开。
#[test]
fn legacy_pet_margin_shifts_dest_rect_from_screen_edge() {
    let mut cfg = enabled_config();
    cfg.virtual_keyboard.placement = "top_left".into();
    cfg.virtual_keyboard.legacy_margin_px = 120;
    cfg.keyboard_pet.offset_x_pct = 0.0;
    cfg.keyboard_pet.offset_y_pct = 0.0;
    cfg.keyboard_pet.deskmat_enabled = false;
    let mut m = KeyboardPetModule::new(&cfg);
    m.set_screen(ScreenRect::new(0, 0, 1920, 1080));
    m.skin = Some(hand_skin());
    m.skin_id = "legacy-margin".into();

    let offset = m.dest_rect(&cfg);
    cfg.virtual_keyboard.legacy_margin_px = 0;
    let edge = m.dest_rect(&cfg);
    assert!(
        offset.x > edge.x + 100.0 && offset.y > edge.y + 100.0,
        "旧 margin=120 应把左上角内容推离屏幕边：edge={edge:?} offset={offset:?}"
    );
}

/// ★ 桌宠自己的水平/垂直偏移（面板 -25~25%）必须真正平移目标矩形。
/// 此前 `offset_x_pct/y_pct` 只在 config/UI 出现、绘制端从未消费 → 滑条无效。
#[test]
fn pet_offset_pct_shifts_dest_rect() {
    let base_cfg = super::enabled_config();
    let mut shifted_cfg = base_cfg.clone();
    shifted_cfg.keyboard_pet.offset_x_pct = 10.0;
    shifted_cfg.keyboard_pet.offset_y_pct = -10.0;

    let mk = |cfg: &Config| {
        let mut m = KeyboardPetModule::new(cfg);
        m.set_screen(ScreenRect::new(0, 0, 1920, 1080));
        m.skin = Some(super::hand_skin());
        m.skin_id = cfg.keyboard_pet.skin.clone();
        m.dest_rect(cfg)
    };
    let base = mk(&base_cfg);
    let shifted = mk(&shifted_cfg);
    assert!(
        (shifted.x - base.x - 192.0).abs() < 1.0,
        "水平 10% 应右移 192px：base={base:?} shifted={shifted:?}"
    );
    assert!(
        (shifted.y - base.y + 108.0).abs() < 1.0,
        "垂直 -10% 应上移 108px：base={base:?} shifted={shifted:?}"
    );
}

/// ★ 桌面覆盖层的内容区必须横向包住整段走动范围：旧版只留 96px，
/// 活动宽度调大后人物走到边界会被裁掉（用户报"活动时图像被截断"）。
#[test]
fn overlay_bounds_cover_the_whole_walk_range() {
    let measure = |width: f32| {
        let mut cfg = super::enabled_config();
        cfg.keyboard_pet.activity_width = width;
        let mut m = KeyboardPetModule::new(&cfg);
        m.set_screen(ScreenRect::new(0, 0, 1920, 1080));
        m.skin = Some(super::hand_skin());
        m.skin_id = cfg.keyboard_pet.skin.clone();
        let dest = m.dest_rect(&cfg);
        let bounds = m.content_bounds(&cfg).expect("有皮肤必须给出内容区");
        (bounds, dest)
    };
    let (small_bounds, small_dest) = measure(1.0);
    let (big_bounds, big_dest) = measure(8.0);

    // 两条都必须完整包住目标矩形——否则桌宠/键盘一出场就被裁。
    for (bounds, dest) in [(small_bounds, small_dest), (big_bounds, big_dest)] {
        assert!(
            (bounds.x as f32) <= dest.x
                && (bounds.y as f32) <= dest.y
                && (bounds.x + bounds.w) as f32 >= dest.x + dest.w
                && (bounds.y + bounds.h) as f32 >= dest.y + dest.h,
            "内容区必须完整包住目标矩形：bounds={bounds:?} dest={dest:?}"
        );
    }
    // 活动宽度调大 → 可见取景范围真的变大（到屏幕边缘为止）。
    assert!(
        big_bounds.w >= small_bounds.w && big_bounds.h >= small_bounds.h,
        "活动宽度调大后取景不该反而变小：small={small_bounds:?} big={big_bounds:?}"
    );
}

/// 首帧之前退回覆盖层矩形（宁可大也不裁）——位置类回归的兜底不变量。
#[test]
fn live_bounds_fall_back_when_no_frame_yet() {
    let cfg = super::enabled_config();
    let mut m = KeyboardPetModule::new(&cfg);
    m.set_screen(ScreenRect::new(0, 0, 1920, 1080));
    m.skin = Some(super::hand_skin());
    m.skin_id = cfg.keyboard_pet.skin.clone();
    assert_eq!(
        m.live_content_bounds(&cfg),
        m.content_bounds(&cfg),
        "没画过第一帧时必须退回覆盖层矩形"
    );
    // 画一帧后取景信封必须仍包住目标矩形。
    let mut dl = crate::core::draw::DrawList::new();
    m.draw(&mut dl, &cfg);
    let dest = m.dest_rect(&cfg);
    let live = m.live_content_bounds(&cfg).expect("画过必须给出信封");
    assert!(
        (live.x as f32) <= dest.x
            && (live.y as f32) <= dest.y
            && (live.x + live.w) as f32 >= dest.x + dest.w
            && (live.y + live.h) as f32 >= dest.y + dest.h,
        "取景信封必须包住目标矩形：live={live:?} dest={dest:?}"
    );
}

/// ★ 桌布画在键盘板之外，取景信封必须把它整个包住（用户报"底边被截断"）。
/// 桌布矩形与 `draw`/`record_live_env` 同源：四边统一 `min(宽, 高) * 5%`，
/// 底沿 = kb_y + kb.height + extra，可能超过场景底（KB_BOTTOM_PAD 只有 6px）。
#[test]
fn live_bounds_cover_deskmat_overflow() {
    let mut cfg = super::enabled_config();
    cfg.keyboard_pet.deskmat_enabled = true;
    if cfg.keyboard_pet.deskmat_fill.trim().is_empty() {
        cfg.keyboard_pet.deskmat_fill =
            crate::core::config::KEYBOARD_PET_DESKMAT_FILL_DEFAULT.to_string();
    }
    let mut m = KeyboardPetModule::new(&cfg);
    m.set_screen(ScreenRect::new(0, 0, 1920, 1080));
    m.skin = Some(super::hand_skin());
    m.skin_id = cfg.keyboard_pet.skin.clone();
    // 桌布只在键盘可见（打字/工作态）时画——测试必须显式进入该态，不能依赖
    // 全局输入状态或测试执行顺序（这条在全量跑时曾被前序用例改成非打字态）。
    m.now_ms.set(1000.0);
    m.action.set(crate::modules::keyboard_pet::KeyboardPetAction::Type);
    m.record_activity();
    assert!(m.keyboard_visible(), "夹具必须处于键盘可见态，桌布才会画");
    let mut dl = crate::core::draw::DrawList::new();
    m.draw(&mut dl, &cfg);

    let live = m.live_content_bounds(&cfg).expect("画过必须给出信封");
    let skin = m.skin.as_ref().expect("夹具皮肤");
    let kb = skin.kb_layout.as_ref().expect("夹具键盘板");
    let extra_y = kb.width.min(kb.height) * 0.05;
    let scale = m.dest_rect(&cfg).w / (skin.scene.0 as f32).max(1.0);
    // 桌布下缘相对场景底的溢出（场景单位 → 屏幕 px）。
    let overflow = (extra_y - super::KB_BOTTOM_PAD).max(0.0) * scale;
    let dest = m.dest_rect(&cfg);
    let mat_bottom = dest.y + dest.h - super::KB_BOTTOM_PAD * scale + extra_y * scale;
    assert!(
        (live.y + live.h) as f32 >= mat_bottom - 1.0,
        "取景信封必须包住桌布下缘 {mat_bottom:.0}（溢出 {overflow:.0}px）：live={live:?}"
    );
}

/// 生产路径（共享 VkConfig 样式 + 真实 twintri 皮肤）的桌宠模块：全程停留在打字态
/// （键盘/桌布可见）。`hand_skin()` 的 `builtin()` 样式走 legacy 定位分支，测不到
/// 线上真正使用的 `dest_rect` 共享分支，所以贴底这类几何回归必须用真资产。
fn prod_pet_at_zero_offset(deskmat: bool, fill: Option<&str>) -> (Config, KeyboardPetModule) {
    let mut cfg = super::enabled_config();
    cfg.virtual_keyboard.layout = "game".into();
    cfg.virtual_keyboard.style = "curseen_default".into();
    cfg.virtual_keyboard.bottom_offset = 0.0;
    cfg.virtual_keyboard.right_offset = 48.5;
    cfg.keyboard_pet.kb_gap_pct = -20.0;
    cfg.keyboard_pet.deskmat_enabled = deskmat;
    if deskmat && cfg.keyboard_pet.deskmat_fill.trim().is_empty() {
        cfg.keyboard_pet.deskmat_fill =
            crate::core::config::KEYBOARD_PET_DESKMAT_FILL_DEFAULT.to_string();
    }
    if let Some(fill) = fill {
        cfg.keyboard_pet.deskmat_fill = fill.to_string();
    }
    let resolved = super::super::style::resolve_for_pet(&cfg.virtual_keyboard);
    let ids = super::super::modular::SkinIds {
        skin: "twintri",
        layout: "game",
        hue: 0.0,
        style: resolved.style,
        compact: false,
        key_size: resolved.unit.unwrap_or(32.0),
    };
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/Keyboard");
    let skin = super::super::modular::load(&root, &ids)
        .expect("twintri 皮肤应能加载")
        .expect("twintri 皮肤应存在");
    let mut m = KeyboardPetModule::new(&cfg);
    m.set_screen(ScreenRect::new(0, 0, 1920, 1080));
    m.skin = Some(skin);
    m.skin_id = cfg.keyboard_pet.skin.clone();
    m.now_ms.set(1000.0);
    m.action.set(crate::modules::keyboard_pet::KeyboardPetAction::Type);
    m.record_activity();
    assert!(m.keyboard_visible(), "夹具必须处于键盘可见态");
    (cfg, m)
}

/// DrawList 里所有「柔光平滑位图」（nearest=false）的落点：桌宠的桌布是唯一一张。
fn smooth_images(dl: &crate::core::draw::DrawList) -> Vec<Rect> {
    use crate::core::draw::DrawCmd;
    dl.cmds()
        .iter()
        .filter_map(|c| match c {
            DrawCmd::Image {
                nearest: false,
                dest,
                ..
            } => Some(*dest),
            _ => None,
        })
        .collect()
}

/// ★ 桌宠路径的垂直偏移 0（生产配置）：含桌布的完整内容必须落在屏幕内、底沿贴
/// 屏幕底（留描边余量），直播取景信封必须包住整张桌布。
///
/// 旧版 `dest_rect` 只按键帽内容高贴底，而桌宠的键盘板含 bezel、桌布又相对整板向外
/// 多探 extra_y ⇒ 偏移 0 时桌布整段落在屏幕外（用户截图："底部还是没有见到桌布"）。
/// 也不能靠把桌布画短来凑：桌布的高必须是含上下 extra_y 的完整尺寸（与
/// `deskmat_switch_hides_it_and_extent_scales_with_layout` 同一契约）。
#[test]
fn pet_bottom_anchor_includes_deskmat_at_zero_offset() {
    let screen_bottom = 1080.0_f32;
    // 开桌布（含"非空但色值非法→回落出厂色"：定位与绘制必须同源）。
    for fill in [None, Some("not-a-color")] {
        let (cfg, m) = prod_pet_at_zero_offset(true, fill);
        let mut dl = crate::core::draw::DrawList::new();
        m.draw(&mut dl, &cfg);
        let dest = m.dest_rect(&cfg);
        let skin = m.skin.as_ref().expect("皮肤");
        let kb = skin.kb_layout.as_ref().expect("夹具键盘板");
        let scale = dest.w / skin.scene.0 as f32;
        let extra = kb.width.min(kb.height) * 0.05;
        let want_w = ((kb.width + extra * 2.0) * scale).round();
        let want_h = ((kb.height + extra * 2.0) * scale).round();
        let mats = smooth_images(&dl);
        assert_eq!(mats.len(), 1, "开桌布应恰好画一张柔光位图（fill={fill:?}）");
        let mat = mats[0];
        assert!(
            (mat.w - want_w).abs() <= 1.0 && (mat.h - want_h).abs() <= 1.0,
            "桌布必须是完整尺寸 {want_w}x{want_h}（不得截短），实得 {mat:?}"
        );
        let mat_bottom = mat.y + mat.h;
        let stroke_pad = kb.style.border_w().max(0.5) + 2.0;
        assert!(
            mat_bottom <= screen_bottom - 1.0,
            "偏移 0 时桌布底沿出屏（> {screen_bottom}）：mat={mat:?} dest={dest:?}"
        );
        assert!(
            mat_bottom >= screen_bottom - stroke_pad - 1.5,
            "偏移 0 时桌布底沿应贴屏幕底（只留描边余量 {stroke_pad}），实得 {mat_bottom}：mat={mat:?}"
        );
        assert!(
            dest.y + dest.h <= screen_bottom + 0.5,
            "偏移 0 时桌宠场景底也应在屏内：dest={dest:?}"
        );
        let live = m.live_content_bounds(&cfg).expect("画过必有信封");
        let live_bottom = (live.y + live.h) as f32;
        assert!(
            (live.y as f32) <= mat.y && live_bottom >= mat_bottom - 0.5,
            "直播信封必须包住整张桌布：live={live:?} mat={mat:?}"
        );
        assert!(
            live_bottom <= screen_bottom && live.w > 0 && live.h > 0,
            "直播信封必须裁在屏幕内：live={live:?}"
        );
    }

    // 关桌布：不画桌布；最底内容 = 键帽内容底，同样贴屏幕底只留描边余量（不因 bezel 白上移）。
    let (cfg_off, m_off) = prod_pet_at_zero_offset(false, None);
    let mut dl_off = crate::core::draw::DrawList::new();
    m_off.draw(&mut dl_off, &cfg_off);
    assert!(
        smooth_images(&dl_off).is_empty(),
        "关桌布时不应画柔光位图"
    );
    let dest_off = m_off.dest_rect(&cfg_off);
    let skin_off = m_off.skin.as_ref().expect("皮肤");
    let kb_off = skin_off.kb_layout.as_ref().expect("夹具键盘板");
    let scale_off = dest_off.w / skin_off.scene.0 as f32;
    let bezel = super::super::board::BEZEL_U * kb_off.unit;
    let kb_y = skin_off.scene.1 as f32 - kb_off.height - super::KB_BOTTOM_PAD;
    let keyboard_bottom = dest_off.y + (kb_y + kb_off.height - bezel) * scale_off;
    let stroke_pad = kb_off.style.border_w().max(0.5) + 2.0;
    assert!(
        (keyboard_bottom - (screen_bottom - stroke_pad)).abs() <= 1.0,
        "关桌布时键帽内容底应贴屏幕底（只留描边余量 {stroke_pad}），实得 {keyboard_bottom}：dest={dest_off:?}"
    );
}

/// 桌布在屏幕上的实际矩形：与 `draw_parts` 同一份（键盘板局部矩形四边外扩
/// `deskmat_extent`），经 `dest_rect` 映射到屏幕。
fn deskmat_on_screen(cfg: &Config, m: &KeyboardPetModule) -> Rect {
    let skin = m.skin.as_ref().expect("夹具皮肤");
    let kb = skin.kb_layout.as_ref().expect("夹具键盘板");
    let dest = m.dest_rect(cfg);
    let scale = dest.w / (skin.scene.0 as f32).max(1.0);
    let extra = crate::core::geometry::deskmat_extent(kb.width, kb.height);
    let kb_x = (skin.scene.0 as f32 - kb.width) / 2.0;
    let kb_y = skin.scene.1 as f32 - kb.height - super::KB_BOTTOM_PAD;
    Rect::new(
        dest.x + (kb_x - extra) * scale,
        dest.y + (kb_y - extra) * scale,
        (kb.width + extra * 2.0) * scale,
        (kb.height + extra * 2.0) * scale,
    )
}

fn assert_deskmat_inside_screen(cfg: &Config, m: &KeyboardPetModule, placement: &str, branch: &str) {
    let mat = deskmat_on_screen(cfg, m);
    let (sw, sh) = (1920.0_f32, 1080.0_f32);
    assert!(
        mat.x >= -0.5 && mat.y >= -0.5 && mat.right() <= sw + 0.5 && mat.bottom() <= sh + 0.5,
        "{branch} 分支 {placement}: 偏移 0 时整张桌布必须留在屏幕内，实得 {mat:?}"
    );
}

fn flush_offsets(cfg: &mut Config) {
    cfg.virtual_keyboard.top_offset = 0.0;
    cfg.virtual_keyboard.bottom_offset = 0.0;
    cfg.virtual_keyboard.left_offset = 0.0;
    cfg.virtual_keyboard.right_offset = 0.0;
}

/// ★ 共享定位分支：桌布四边统一外扩，贴边补偿也必须四边同口径。
/// 旧实现只扣底边，top/left/right 在偏移 0 时桌布外沿出屏被截。
#[test]
fn shared_dest_rect_keeps_deskmat_on_screen_for_every_placement() {
    for placement in ["top_left", "top_right", "bottom_left", "bottom_right"] {
        let (mut cfg, m) = prod_pet_at_zero_offset(true, None);
        cfg.virtual_keyboard.placement = placement.into();
        flush_offsets(&mut cfg);
        assert_deskmat_inside_screen(&cfg, &m, placement, "shared");
    }
}

/// ★ legacy 定位分支同样四边补偿（与共享分支同一份判据）。
#[test]
fn legacy_dest_rect_keeps_deskmat_on_screen_for_every_placement() {
    for placement in ["top_left", "top_right", "bottom_left", "bottom_right"] {
        let mut cfg = super::enabled_config();
        cfg.keyboard_pet.deskmat_enabled = true;
        if cfg.keyboard_pet.deskmat_fill.trim().is_empty() {
            cfg.keyboard_pet.deskmat_fill =
                crate::core::config::KEYBOARD_PET_DESKMAT_FILL_DEFAULT.to_string();
        }
        cfg.virtual_keyboard.placement = placement.into();
        flush_offsets(&mut cfg);
        let mut m = KeyboardPetModule::new(&cfg);
        m.set_screen(ScreenRect::new(0, 0, 1920, 1080));
        m.skin = Some(super::hand_skin());
        m.skin_id = cfg.keyboard_pet.skin.clone();
        assert_deskmat_inside_screen(&cfg, &m, placement, "legacy");
    }
}

/// ★ 补偿只在贴边时生效：偏移已经盖过桌布外扩 + 描边余量时，
/// 开不开桌布都不得平移目标矩形（不改变桌面/中心附近的摆放）。
#[test]
fn deskmat_does_not_shift_dest_rect_when_offset_clears_the_edge() {
    for placement in ["top_left", "top_right", "bottom_left", "bottom_right"] {
        for shared in [true, false] {
            let (mut cfg, m) = if shared {
                prod_pet_at_zero_offset(true, None)
            } else {
                let mut cfg = super::enabled_config();
                cfg.keyboard_pet.deskmat_enabled = true;
                if cfg.keyboard_pet.deskmat_fill.trim().is_empty() {
                    cfg.keyboard_pet.deskmat_fill =
                        crate::core::config::KEYBOARD_PET_DESKMAT_FILL_DEFAULT.to_string();
                }
                let mut m = KeyboardPetModule::new(&cfg);
                m.set_screen(ScreenRect::new(0, 0, 1920, 1080));
                m.skin = Some(super::hand_skin());
                m.skin_id = cfg.keyboard_pet.skin.clone();
                (cfg, m)
            };
            cfg.virtual_keyboard.placement = placement.into();
            cfg.virtual_keyboard.top_offset = 30.0;
            cfg.virtual_keyboard.bottom_offset = 30.0;
            cfg.virtual_keyboard.left_offset = 30.0;
            cfg.virtual_keyboard.right_offset = 30.0;
            let on = m.dest_rect(&cfg);
            cfg.keyboard_pet.deskmat_enabled = false;
            let off = m.dest_rect(&cfg);
            assert_eq!(
                (on.x, on.y),
                (off.x, off.y),
                "{} 分支 {placement}: 偏移 30% 已远离屏幕边，桌布不得再平移目标矩形",
                if shared { "shared" } else { "legacy" }
            );
        }
    }
}
