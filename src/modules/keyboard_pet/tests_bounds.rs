//! 内容矩形域测试（覆盖层缩窗用）：共享 fixture 在父模块 tests.rs。
//!
//! 背景：wind-ui 补丁 103 让覆盖层窗口按「桌宠那块」缩放（窗口尺寸 = 后备缓冲尺寸），
//! 因此宿主必须给出一个**完整包住桌宠**、又**裁在虚拟桌面内**的内容矩形。
//! 矩形算错的后果是双向的：包不住 → 桌宠被裁掉等于消失；算出界 → 白占后备缓冲。
use super::super::*;
use super::{enabled_config, parts_skin_with_eyes};

/// ★ 内容矩形必须**完整包住**桌宠目标矩形，且**裁在虚拟桌面内**。
///
/// 覆盖层窗口缩到这块时（补丁 103），桌宠被裁掉就等于桌宠消失了 —— 这是本条
/// 判据最不能出错的地方：包不住 = 功能坏掉，裁出界 = 白占后备缓冲。
#[test]
fn content_bounds_covers_the_pet_and_stays_inside_the_screen() {
    let cfg = enabled_config();
    let mut m = KeyboardPetModule::new(&cfg);
    m.set_screen(ScreenRect::new(0, 0, 1920, 1080));
    m.skin = Some(parts_skin_with_eyes(&["normal"]));

    let dest = m.dest_rect(&cfg.keyboard_pet);
    assert!(dest.w > 0.0 && dest.h > 0.0, "夹具应给出有效目标矩形");
    let r = m
        .content_bounds(&cfg.keyboard_pet)
        .expect("有皮肤时必须给出内容矩形");

    let (rx, ry) = (r.x as f32, r.y as f32);
    let (rw, rh) = (r.w as f32, r.h as f32);
    assert!(
        rx <= dest.x && ry <= dest.y && rx + rw >= dest.x + dest.w && ry + rh >= dest.y + dest.h,
        "内容矩形必须完整包住目标矩形：dest={dest:?} region={r:?}"
    );
    assert!(
        r.x >= 0 && r.y >= 0 && r.x + r.w <= 1920 && r.y + r.h <= 1080,
        "内容矩形必须裁在虚拟桌面内：{r:?}"
    );
    assert!(
        (r.w as u64) * (r.h as u64) < 1920 * 1080,
        "桌宠区域必须明显小于整屏（这正是缩窗省内存的意义）：{r:?}"
    );
}

/// ★ 气泡字号变大 → 气泡那一列冒得更高 → 内容矩形的**上边**必须相应让出。
///
/// 漏了这一条的后果：用户把气泡字号调大，最上那颗气泡被裁到窗口外看不见。
#[test]
fn content_bounds_grows_upward_with_the_bubble_font() {
    let mut cfg = enabled_config();
    let mut m = KeyboardPetModule::new(&cfg);
    m.set_screen(ScreenRect::new(0, 0, 1920, 1080));
    m.skin = Some(parts_skin_with_eyes(&["normal"]));

    cfg.keyboard_pet.bubble_font = 0.0;
    let small = m.content_bounds(&cfg.keyboard_pet).expect("小气泡");
    cfg.keyboard_pet.bubble_font = 48.0;
    let big = m.content_bounds(&cfg.keyboard_pet).expect("大气泡");

    assert!(
        big.y < small.y,
        "气泡字号变大后，内容矩形必须向上多留：small={small:?} big={big:?}"
    );
    assert_eq!(
        big.x, small.x,
        "左右两边与气泡无关，不该随字号变：small={small:?} big={big:?}"
    );
}

/// ★ 没有皮肤（桌宠还没载入）→ 没有内容 → 不给矩形（调用方应保持整窗）。
#[test]
fn content_bounds_is_none_without_a_skin() {
    let cfg = enabled_config();
    let mut m = KeyboardPetModule::new(&cfg);
    m.set_screen(ScreenRect::new(0, 0, 1920, 1080));
    assert!(m.skin.is_none(), "夹具前提：没装皮肤");
    assert!(
        m.content_bounds(&cfg.keyboard_pet).is_none(),
        "没有皮肤就没有内容，不该给出矩形"
    );
}
