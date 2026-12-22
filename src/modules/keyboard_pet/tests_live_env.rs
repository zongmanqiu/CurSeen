//! 直播紧致信封（`live_env`）域测试。
//!
//! 背景（2026-12-13 用户口径）：直播小窗 / 浏览器源的框**就是观众看到的画幅**，
//! 不能沿用桌面覆盖层那套"96px 粗估环 + 顶部留满气泡列"——那样画面里人物头顶
//! 会出现一大片空白。但按键气泡是核心功能，**必须完整进画幅**。
//!
//! 三条不变量：① 比覆盖层矩形紧、但仍包住目标矩形；② 逐帧一致（不抖）；
//! ③ 气泡列顶出上沿时信封跟着往上长（气泡不可裁）。
use super::super::*;
use super::{enabled_config, parts_skin_with_eyes};

/// 装一块真键盘板的皮肤（气泡列按键盘右缘算锚点，没有板就没有气泡）。
fn skin_with_board(states: &[&str], key_size: f32) -> PartsSkin {
    let mut s = parts_skin_with_eyes(states);
    let kb = super::super::board::PetBoard::load(
        "ansi_60",
        612.0,
        super::super::keyboard::KeyboardPetStyle::builtin(),
        false,
        key_size,
    )
    .expect("随包 ansi_60 布局应能加载");
    s.scene = (
        612,
        (super::super::CHAR_ZONE_H + kb.height + super::super::KB_BOTTOM_PAD)
            .ceil()
            .max(410.0) as u32,
    );
    s.kb_layout = Some(kb);
    s
}

/// 装好夹具的模块。
///
/// `skin_id` 必须与配置一致：`ensure_skin` 见到 `asset_key` 为空且 `skin_id` 等于
/// 配置里的皮肤名，才认定"这是测试注入"，不会去磁盘重载把夹具覆盖掉——否则第一帧
/// 绘制后皮肤被换成真实资源，信封会跟着变（这条踩过：稳定性测试因此红）。
fn module_with_board(cfg: &Config) -> KeyboardPetModule {
    let mut m = KeyboardPetModule::new(cfg);
    m.set_screen(ScreenRect::new(0, 0, 1920, 1080));
    m.skin = Some(skin_with_board(&["normal"], 73.0));
    m.skin_id = cfg.keyboard_pet.skin.clone();
    m
}

fn draw_once(m: &mut KeyboardPetModule, cfg: &Config) {
    use crate::modules::Module;
    let mut dl = crate::core::draw::DrawList::new();
    m.draw(&mut dl, cfg);
}

/// ★ 直播信封必须比覆盖层那套**紧**，但仍完整包住目标矩形、且裁在屏内。
#[test]
fn live_env_is_tighter_than_overlay_bounds_but_covers_dest() {
    let cfg = enabled_config();
    let mut m = module_with_board(&cfg);
    draw_once(&mut m, &cfg);

    let dest = m.dest_rect(&cfg);
    let live = m
        .live_content_bounds(&cfg)
        .expect("有皮肤时必须给出直播信封");
    let overlay = m
        .content_bounds(&cfg)
        .expect("有皮肤时必须给出覆盖层矩形");

    let (lx, ly) = (live.x as f32, live.y as f32);
    let (lw, lh) = (live.w as f32, live.h as f32);
    assert!(
        lx <= dest.x && ly <= dest.y && lx + lw >= dest.x + dest.w && ly + lh >= dest.y + dest.h,
        "直播信封必须完整包住目标矩形（否则人物/键盘被裁）：dest={dest:?} live={live:?}"
    );
    assert!(
        live.x >= 0 && live.y >= 0 && live.x + live.w <= 1920 && live.y + live.h <= 1080,
        "直播信封必须裁在虚拟桌面内：{live:?}"
    );
    assert!(
        (live.w as i64) * (live.h as i64) < (overlay.w as i64) * (overlay.h as i64),
        "直播信封必须比覆盖层矩形紧（这正是去掉头顶空白的意义）：live={live:?} overlay={overlay:?}"
    );
    assert!(
        live.h < overlay.h,
        "直播信封不该比覆盖层还高：live={live:?} overlay={overlay:?}"
    );
}

/// ★ 信封按**最坏值**算 ⇒ 同一配置下逐帧一致。若随帧变化，直播窗和浏览器源会
/// 反复改尺寸（画面里能看见窗口抽动）。
#[test]
fn live_env_is_stable_across_frames() {
    let cfg = enabled_config();
    let mut m = module_with_board(&cfg);
    draw_once(&mut m, &cfg);
    let first = m.live_content_bounds(&cfg).expect("信封");

    for ms in [16.0f32, 33.0, 120.0, 400.0, 900.0, 1500.0] {
        let t = Tick {
            raw_ms: ms,
            smooth_ms: ms,
            dt_ms: 33.0,
            elapsed_ms: ms as f64,
        };
        m.tick(&t, &cfg, &None);
        draw_once(&mut m, &cfg);
        assert_eq!(
            m.live_content_bounds(&cfg),
            Some(first),
            "直播信封必须与帧时刻无关（否则窗子会抖）：ms={ms}"
        );
    }
}

/// ★ 气泡**必须**在画幅里：字号大到气泡列顶出目标矩形上沿时，信封要跟着往上长。
/// 这条是用户口径的机器判据——把气泡当可裁装饰就会红。
#[test]
fn live_env_grows_upward_when_bubble_column_overflows() {
    let mut small_cfg = enabled_config();
    small_cfg.keyboard_pet.bubble_font = 20.0;
    let mut big_cfg = enabled_config();
    big_cfg.keyboard_pet.bubble_font = 90.0;

    let measure = |cfg: &Config| -> (ScreenRect, f32) {
        let mut m = module_with_board(cfg);
        draw_once(&mut m, cfg);
        let dest = m.dest_rect(&cfg);
        let live = m.live_content_bounds(&cfg).expect("信封");
        (live, dest.y)
    };
    let (small, small_dest_y) = measure(&small_cfg);
    let (big, _big_dest_y) = measure(&big_cfg);

    assert!(
        (small.y as f32) >= small_dest_y - 64.0,
        "默认字号下气泡列落在目标矩形内，信封不该为它额外往上留太多：\
         live={small:?} dest_y={small_dest_y}"
    );
    assert!(
        (big.y as f32) < (small.y as f32) - 100.0,
        "气泡字号 90 时气泡列顶出上沿，信封必须往上长（气泡不能裁）：\
         small={small:?} big={big:?}"
    );
    assert!(
        big.h > small.h,
        "信封高度必须随气泡列变高：small={small:?} big={big:?}"
    );
    assert_eq!(
        (big.x, big.w),
        (small.x, small.w),
        "横向与气泡字号无关，不该跟着变：small={small:?} big={big:?}"
    );
}

/// ★ 没画过第一帧（皮肤还没就位）→ 退回覆盖层矩形，宁可大一点也不裁。
#[test]
fn live_env_falls_back_to_overlay_bounds_before_first_draw() {
    let cfg = enabled_config();
    let m = module_with_board(&cfg);
    assert_eq!(
        m.live_content_bounds(&cfg),
        m.content_bounds(&cfg),
        "首帧之前必须退回覆盖层矩形（宁可大也不裁）"
    );
}

/// ★ M2：直播取景必须包住桌布的**四个**投影角。
///
/// 透视 + 俯仰/偏航下左上、右下不再是极值（另两角会探出去）；旧实现只投这两角，
/// 直播画幅就会裁掉桌布边缘。这里按同一视角独立投影四角，逐个核对它们都在
/// `live_content_bounds` 内。
#[test]
fn live_env_contains_all_four_projected_deskmat_corners() {
    use crate::modules::virtual_keyboard::projection::{Projection, View};
    let mut cfg = enabled_config();
    cfg.virtual_keyboard.view_rot_x = 20.0;
    cfg.virtual_keyboard.view_rot_y = 45.0;
    // 出厂桌布已改为透明；本用例验的正是桌布四角，必须显式打开。
    cfg.keyboard_pet.deskmat_enabled = true;
    if cfg.keyboard_pet.deskmat_fill.trim().is_empty() {
        cfg.keyboard_pet.deskmat_fill =
            crate::core::config::KEYBOARD_PET_DESKMAT_FILL_DEFAULT.to_string();
    }
    let mut m = module_with_board(&cfg);
    m.action.set(KeyboardPetAction::Type); // 键盘可见，桌布才在绘制/取景里
    draw_once(&mut m, &cfg);

    let dest = m.dest_rect(&cfg);
    let live = m.live_content_bounds(&cfg).expect("画过必有信封");
    let skin = m.skin.as_ref().expect("皮肤");
    let kb = skin.kb_layout.as_ref().expect("键盘板");
    let scene = (skin.scene.0 as f32, skin.scene.1 as f32);
    let kb_x = (scene.0 - kb.width) / 2.0;
    let kb_y = scene.1 - kb.height - super::KB_BOTTOM_PAD;
    let extra = kb.width.min(kb.height) * 0.05;
    let proj = Projection::fit(
        View {
            rot_x: 20.0,
            rot_y: 45.0,
            rot_z: 0.0,
        },
        scene,
        dest,
    );
    let (rx1, ry1) = ((live.x + live.w) as f32, (live.y + live.h) as f32);
    for (name, (x, y)) in [
        ("左上", (kb_x - extra, kb_y - extra)),
        ("右上", (kb_x + kb.width + extra, kb_y - extra)),
        ("右下", (kb_x + kb.width + extra, kb_y + kb.height + extra)),
        ("左下", (kb_x - extra, kb_y + kb.height + extra)),
    ] {
        let q = proj.project(x, y);
        assert!(
            q.x >= live.x as f32 - 0.5
                && q.x <= rx1 + 0.5
                && q.y >= live.y as f32 - 0.5
                && q.y <= ry1 + 0.5,
            "桌布{name}角 ({x:.1},{y:.1}) 投影到 ({:.1},{:.1}) 落在直播信封 {live:?} 之外（会被裁）",
            q.x,
            q.y
        );
    }
}
