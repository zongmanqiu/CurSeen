//! 「切换武器」语义动作：Op::SwitchWeapon 真换到目标/下一把、播放既有切枪动画、锁住自动轮换15秒。
use super::*;
use crate::core::config::Config;
use crate::core::tick::Tick;
use crate::platform::display::ScreenRect;

fn fixture() -> (Config, KeyboardPetModule) {
    let mut cfg = Config::default();
    cfg.virtual_keyboard.enabled = true;
    cfg.keyboard_pet.enabled = true;
    cfg.keyboard_pet.behavior = "typing_only".into(); // 清空动作表，隔离自动轮换/切枪逻辑
    let mut m = KeyboardPetModule::new(&cfg);
    m.set_screen(ScreenRect::new(0, 0, 1400, 1000));
    let tick = Tick { raw_ms: 2000.0, smooth_ms: 2000.0, dt_ms: 16.0, elapsed_ms: 2000.0 };
    m.tick(&tick, &cfg, &None);
    (cfg, m)
}

fn fire(m: &KeyboardPetModule, now: f64, weapon: Option<props::Weapon>) {
    m.now_ms.set(now);
    m.apply_fired(now, &actions::Fired { op: Some(actions::Op::SwitchWeapon { weapon }), emote: None, duration_ms: 0.0 });
}

#[test]
fn switch_weapon_next_and_named_target_use_real_animation() {
    let (_cfg, m) = fixture();
    assert_eq!(m.held_weapon.get(), props::Weapon::Hammer, "起始锤子");
    fire(&m, 2000.0, None);
    assert_eq!(m.held_weapon.get(), props::Weapon::Gun, "省略目标 = 下一把（锤→枪）");
    assert_eq!(m.weapon_switch_start.get(), 2000.0, "可见时记录切枪动画起点");
    let beh = m.behavior.get();
    let (rot, dx, dy) = m.weapon_switch_anim().expect("切枪瞬间应有动画");
    assert!((rot - beh.weapon_switch_rotation_deg as f32 / 360.0).abs() < 1e-5, "起点旋转一整段 180°：{rot}");
    assert!((dx - beh.weapon_switch_distance as f32).abs() < 1e-3 && dy == 0.0, "起点沿朝向弹出40px：{dx},{dy}");
    m.now_ms.set(2175.0);
    let (rot_mid, dx_mid, _) = m.weapon_switch_anim().expect("动画中段");
    assert!(rot_mid > 0.0 && rot_mid < rot, "旋转随 ease-out 归零：{rot_mid}");
    assert!(dx_mid > 0.0 && dx_mid < dx, "弹出距离收回：{dx_mid}");
    m.now_ms.set(2350.0);
    assert!(m.weapon_switch_anim().is_none(), "350ms 后动画收完");
    // 指定具体武器：直接切到激光枪（不是只接受 next）。
    fire(&m, 3000.0, Some(props::Weapon::Laser));
    assert_eq!(m.held_weapon.get(), props::Weapon::Laser);
    assert_eq!(m.weapon_switch_start.get(), 3000.0);
}

#[test]
fn unarmed_persists_skips_auto_rotation_and_attack_becomes_two_punches_then_switch_rearms() {
    let (cfg, mut m) = fixture();
    m.now_ms.set(2000.0);
    m.apply_fired(2000.0, &actions::Fired { op: Some(actions::Op::Unarmed), emote: None, duration_ms: 0.0 });
    assert!(m.unarmed.get() && !m.weapon_visible_now(), "空手：收起武器、不显示 RenderHand/切枪");
    let tick = |ms: f64| Tick { raw_ms: ms as f32, smooth_ms: ms as f32, dt_ms: 16.0, elapsed_ms: ms };
    m.tick(&tick(60000.0), &cfg, &None); // 跨过多个15秒自动轮换槽，空手期间都不应自动拿枪
    assert_eq!(m.held_weapon.get(), props::Weapon::Hammer, "空手是持续状态，自动轮换不重新武装");
    assert!(!m.punch_active(), "放下武器本身不出拳");
    // 收到普通“使用武器”信号：不产生任何武器攻击，改为原地两拳。
    m.now_ms.set(60000.0);
    m.apply_fired(60000.0, &actions::Fired { op: Some(actions::Op::Attack { weapon: None }), emote: None, duration_ms: 0.0 });
    assert!(m.attack.borrow().is_none(), "空手攻击不得启动武器攻击");
    assert_eq!(m.held_weapon.get(), props::Weapon::Hammer, "不会凭空变出武器");
    assert!(!m.free_roam.get(), "原地正对屏幕出拳，不跑出去");
    assert!(m.punch_active());
    let f0 = m.punch_fx().expect("起拳帧"); assert!((f0[0].scale - 1.0).abs() < 1e-4 && (f0[1].scale - 1.0).abs() < 1e-4);
    m.now_ms.set(60150.0);
    let r = m.punch_fx().expect("右拳峰值"); // [left,right]
    assert!((r[1].scale - 2.2).abs() < 1e-4 && (r[0].scale - 0.85).abs() < 1e-4, "右拳近大、左拳远小：{:?}", r);
    assert!(r[1].x > 20.0 && r[1].y < -8.0 && r[0].x > 0.0 && r[0].y > 0.0, "右拳向前上方探出、左手略收：{:?}", r);
    m.now_ms.set(60455.0);
    let l = m.punch_fx().expect("左拳峰值");
    assert!(l[0].scale > 2.19 && l[1].scale < 0.86, "左拳接力时左大右小：{:?}", l);
    assert!(l[0].x < -20.0 && l[0].y < -8.0 && l[1].x < 0.0, "左拳向前上方探出、右手略收：{:?}", l);
    m.now_ms.set(60700.0);
    assert!(!m.punch_active() && m.punch_fx().is_none(), "约700ms两拳收势回位");
    // 重新拿武器：下一把从上次持有的锤子继续到枪；切枪后攻击恢复为真实武器攻击。
    m.apply_fired(60700.0, &actions::Fired { op: Some(actions::Op::SwitchWeapon { weapon: None }), emote: None, duration_ms: 0.0 });
    assert!(!m.unarmed.get() && m.held_weapon.get() == props::Weapon::Gun, "切换武器重新武装并继续循环到枪");
    assert!(m.weapon_visible_now());
    m.apply_fired(60700.0, &actions::Fired { op: Some(actions::Op::Attack { weapon: None }), emote: None, duration_ms: 0.0 });
    assert!(m.attack.borrow().as_ref().is_some_and(|a| a.weapon == props::Weapon::Gun), "重新拿起武器后攻击恢复真实持枪攻击");
    assert!(!m.punch_active(), "持枪时不再出空手拳");
}

/// M3：空手状态属于"动作会话"，换方案/配方内容变化/停用桌宠时必须结束。
/// 否则新方案里没有 switch_weapon，unarmed 就再也解不开，只能重启进程。
#[test]
fn task4a2_m3_unarmed_resets_on_behavior_switch_and_disable() {
    let (mut cfg, mut m) = fixture();
    let tick = |ms: f64| Tick { raw_ms: ms as f32, smooth_ms: ms as f32, dt_ms: 16.0, elapsed_ms: ms };
    let unarmed = actions::Fired { op: Some(actions::Op::Unarmed), emote: None, duration_ms: 0.0 };
    m.now_ms.set(2000.0);
    m.apply_fired(2000.0, &unarmed);
    assert!(m.unarmed.get(), "先进入空手");

    cfg.keyboard_pet.behavior = "default".into(); // 新方案不含 unarmed/switch-weapon
    m.tick(&tick(2100.0), &cfg, &None);
    assert!(!m.unarmed.get(), "换方案后必须恢复持武器");
    assert_eq!(m.punch_start.get(), f64::NEG_INFINITY, "出拳会话清零");
    assert_eq!(m.weapon_switch_start.get(), f64::NEG_INFINITY, "切枪动画会话清零");
    assert_eq!(m.weapon_rot_lock_until.get(), 0.0, "自动轮换锁清零");
    // 不查 weapon_visible_now：本帧「日常」可能恰好抽中钩锁，武器可视性不是恢复判据。
    assert_eq!(m.held_weapon.get(), props::auto_weapon(2100.0), "恢复默认武器槽");

    m.now_ms.set(2200.0);
    m.apply_fired(2200.0, &unarmed);
    assert!(m.unarmed.get());
    cfg.keyboard_pet.enabled = false;
    m.tick(&tick(2300.0), &cfg, &None);
    assert!(!m.unarmed.get(), "停用桌宠也必须清空空手");
}

/// 外观变化（风格/缩放/透明度/描边/皮肤）只重建皮肤与位图，不得结束动作会话：
/// 空手、切枪动画和 15 秒轮换锁必须原样保留。用 `asset_key` 变化证明确实走了
/// 重载路径，否则这条测试会在"根本没重载"时假绿。
#[test]
fn appearance_change_keeps_action_session() {
    let (mut cfg, mut m) = fixture();
    let tick = |ms: f64| Tick { raw_ms: ms as f32, smooth_ms: ms as f32, dt_ms: 16.0, elapsed_ms: ms };
    m.now_ms.set(2000.0);
    m.apply_fired(2000.0, &actions::Fired { op: Some(actions::Op::Unarmed), emote: None, duration_ms: 0.0 });
    m.weapon_switch_start.set(2000.0);
    m.weapon_rot_lock_until.set(17000.0);
    assert!(m.skin.is_some(), "前置：皮肤已加载，重载成功分支才可达");
    let key_before = m.asset_key.clone();

    cfg.virtual_keyboard.scale = 1.35;
    cfg.virtual_keyboard.opacity = 0.5;
    m.tick(&tick(2100.0), &cfg, &None);

    assert_ne!(m.asset_key, key_before, "外观变化必须真的触发皮肤重载");
    assert!(m.skin.is_some(), "重载应成功");
    assert!(m.unarmed.get(), "外观变化不得清空空手");
    assert_eq!(m.weapon_switch_start.get(), 2000.0, "外观变化不得清切枪动画");
    assert_eq!(m.weapon_rot_lock_until.get(), 17000.0, "外观变化不得清 15 秒轮换锁");
}

#[test]
fn manual_switch_holds_weapon_for_one_full_rotation_slot() {
    let (cfg, mut m) = fixture();
    fire(&m, 2000.0, Some(props::Weapon::Laser));
    assert_eq!(m.held_weapon.get(), props::Weapon::Laser);
    assert_eq!(m.weapon_rot_lock_until.get(), 17000.0, "锁定到 now+15s");
    let tick = |ms: f64| Tick { raw_ms: ms as f32, smooth_ms: ms as f32, dt_ms: 16.0, elapsed_ms: ms };
    // 16s：自动槽位本来是手枪，但手动选择仍在保护期 → 保持激光枪。
    m.tick(&tick(16000.0), &cfg, &None);
    assert_eq!(m.held_weapon.get(), props::Weapon::Laser, "15s 保护期内不被 auto_weapon 覆盖");
    // 17.001s：保护到期，自动轮换接管（该时刻时间槽是手枪）。
    m.tick(&tick(17001.0), &cfg, &None);
    assert_eq!(m.held_weapon.get(), props::Weapon::Gun, "保护期满恢复每15秒自动轮换");
    assert_eq!(m.weapon_switch_start.get(), 17001.0, "自动接管换枪时也起播切枪动画");
}
