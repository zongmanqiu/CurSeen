//! Q 弹速率量程回归：走真实 `KeyboardPetModule` tick，而不是纯 `JellyState`。
//!
//! 单独成文件：`tests.rs` 已贴近 3000 行硬上限（DESIGN_ADOPTION B8）。

use super::*;

/// ★ 速率上限 20 必须真的进弹簧：旧实现 `clamp(0.5, 10.0)` 把 11~20 全压成 10 档，
/// 滑条后半段是死区。只测纯 `JellyState` 证明不了模块把配置值原样传了进去。
#[test]
fn jelly_speed_twenty_differs_from_ten_through_module_tick() {
    // 只收集弹簧驱动的缩放分量：body_angle 含与速率无关的 move_lean（速度/11*0.055），
    // 走动时恒非零，单看它会把"两档完全相同"误判成"都活跃"。
    let trace = |speed: f32| -> Vec<(f32, f32, f32)> {
        let mut cfg = Config::default();
        cfg.virtual_keyboard.enabled = true;
        cfg.keyboard_pet.enabled = true;
        cfg.keyboard_pet.jelly_speed = speed;
        let mut m = KeyboardPetModule::new(&cfg);
        m.set_screen(ScreenRect::new(0, 0, 1000, 800));
        m.blink_next.set(1.0e9);
        m.action.set(KeyboardPetAction::Wander);
        m.dir.set(1.0);
        let tick = |m: &mut KeyboardPetModule, now: f64| {
            m.tick(
                &Tick {
                    raw_ms: 16.0,
                    smooth_ms: 16.0,
                    dt_ms: 16.0,
                    elapsed_ms: now,
                },
                &cfg,
                &None,
            );
        };
        tick(&mut m, 16.0);
        // 贴着右边界起步：随后会撞边换向（真实走动路径），速度 +v → -v 的突变给
        // 弹簧一记冲量。等速直走没有 delta_vel，弹簧恒为中性，两档无从区分。
        m.wander_x.set(m.activity_range.get() - 0.5);
        m.dir.set(1.0);
        let mut out = Vec::new();
        for i in 2..=8 {
            tick(&mut m, i as f64 * 16.0);
            let d = m.jelly_deform.get();
            out.push((d.body_scale.0, d.body_scale.1, d.feet_scale.1));
        }
        out
    };
    let slow = trace(10.0);
    let fast = trace(20.0);
    assert!(
        slow.iter().zip(&fast).any(|(a, b)| {
            (a.0 - b.0).abs() > 1e-4 || (a.1 - b.1).abs() > 1e-4 || (a.2 - b.2).abs() > 1e-4
        }),
        "speed=20 的形变收敛必须不同于 speed=10（旧 clamp(0.5,10) 会逐帧完全相同）：\n\
         slow={slow:?}\nfast={fast:?}"
    );
}
