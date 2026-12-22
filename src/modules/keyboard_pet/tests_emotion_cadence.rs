//! 打字情绪表情节拍回归（2026-12-20：用户反馈"按键的时候人物表情太频繁"）。
//!
//! 新规则：`cooldown_ms` 默认 3000→**10000**；强度升级不再完全无视冷却，最早也要等
//! `escalate_min_gap_ms`（默认 **3000**）；空闲首键的感叹号同样受完整冷却约束。
//! 这组用例锁住：一次常见打字节奏下表情不再连冒、最短间隔生效、完整冷却后恢复触发。

use super::*;

fn cfg_and_module() -> (Config, KeyboardPetModule) {
    let mut cfg = Config::default();
    cfg.virtual_keyboard.enabled = true;
    cfg.keyboard_pet.enabled = true;
    let m = KeyboardPetModule::new(&cfg);
    // 关邻档 + 每档单符号：低频 zzz(强度1→感叹号惊讶替代) / 中频 hearts(2) / 中高 exclamation(3)
    // / 高强度 oop(4) / 最高 deviltee(5)，便于精确判断何时触发了哪一档。
    let mut te = behavior::TypingEmotion {
        neighbor_spill: 0.0,
        ..Default::default()
    };
    for (l, name) in te
        .levels
        .iter_mut()
        .zip(["zzz", "hearts", "exclamation", "oop", "deviltee"].iter())
    {
        l.emotes = vec![((*name).to_string(), 1)];
    }
    m.typing_emotion.replace(te);
    (cfg, m)
}

/// 默认节拍：完整冷却 10s、最短升级间隔 3s；随包行为文件解析出同一组值。
#[test]
fn typing_emotion_defaults_use_slower_cadence() {
    let d = behavior::TypingEmotion::default();
    assert_eq!(d.cooldown_ms, 10_000.0, "完整冷却默认应为 10 秒（原 3 秒）");
    assert_eq!(d.escalate_min_gap_ms, 3_000.0, "强度升级最短间隔默认 3 秒");
    assert_eq!(d.window_ms, 1_000.0);
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/Keyboard");
    for id in ["", "default", "typing_only"] {
        let te = behavior::load_typing_emotion(&root, id);
        assert_eq!(te.cooldown_ms, 10_000.0, "{id:?} 随包方案冷却应为 10s");
        assert_eq!(te.escalate_min_gap_ms, 3_000.0, "{id:?} 随包方案最短升级间隔应为 3s");
    }
    // 老方案文件没有 escalate_min_gap_ms：读不到就用默认 3000；显式 0 表示允许升级立即触发（兼容老观感）。
    let tmp = std::env::temp_dir().join(format!("curseen-behavior-cadence-{}", std::process::id()));
    let _ = std::fs::create_dir_all(tmp.join("behaviors"));
    let p = tmp.join("behaviors/legacy.json");
    std::fs::write(
        &p,
        r#"{"typing_emotion":{"window_ms":1000,"cooldown_ms":5000,"neighbor_spill":0.0,
            "escalate_min_gap_ms":0,"levels":[{"intensity":1,"min_cps":0,"max_cps":null,"emotes":[{"name":"zzz","weight":1}]}]}}"#,
    )
    .expect("写临时方案");
    let te = behavior::load_typing_emotion(&tmp, "legacy");
    assert_eq!(te.cooldown_ms, 5_000.0, "显式旧冷却值照旧采用");
    assert_eq!(te.escalate_min_gap_ms, 0.0, "显式 0 合法（允许升级立即触发）");
    let _ = std::fs::remove_file(&p);
    let _ = std::fs::remove_dir_all(&tmp);
}

/// ★ 典型连续打字（5 键/秒，持续约 12 秒）：旧规则会冒 8 个表情（首秒就 5 个）；
/// 新规则下整段只应触发 2 次：开头空闲惊讶 → 3 秒后升级到高强度愤怒；之后等完整 10s 冷却。
#[test]
fn steady_typing_no_longer_spams_expressions() {
    let (_cfg, m) = cfg_and_module();
    let mut plays: Vec<(f64, emote::Emote)> = Vec::new();
    let mut last_start = f64::NAN;
    for i in 0..60u64 {
        let t = 100_000.0 + i as f64 * 200.0; // 5 keys/s
        m.now_ms.set(t);
        m.record_activity();
        let played = *m.emote_play.borrow();
        if let Some((e, start)) = played {
            if start != last_start {
                last_start = start;
                plays.push((start, e));
            }
        }
    }
    let times: Vec<f64> = plays.iter().map(|(t, _)| *t).collect();
    assert_eq!(
        plays.len(),
        2,
        "5键/秒连续打字约12秒，新节拍应只触发2次（旧版8次），实得：{plays:?}"
    );
    assert_eq!(plays[0], (100_000.0, emote::Emote::Exclamation), "第一次：空闲后首键惊讶");
    assert_eq!(
        plays[1].0, 103_000.0,
        "第二次最早只能在最短升级间隔3000ms后（高强度升级提前触发）：{times:?}"
    );
    assert_eq!(plays[1].1, emote::Emote::Deviltee, "持续快敲升到强度5→Deviltee");
    for w in plays.windows(2) {
        assert!(
            w[1].0 - w[0].0 >= 3_000.0,
            "任意两次打字表情间隔不得小于最短升级间隔3000ms：{plays:?}"
        );
    }
}

/// ★ 短暂停顿不再每个首键都冒感叹号：表情后 2 秒（>旧惊讶阈值1.5s）的慢键不触发；
/// 距上次表情超过完整冷却10秒后，慢键才重新触发一次空闲首键惊讶。
#[test]
fn pause_after_expression_respects_full_cooldown() {
    let (_cfg, m) = cfg_and_module();
    m.now_ms.set(100_000.0);
    m.record_activity(); // 首次按键：空闲够久 + 首次无冷却 → 感叹号
    let first = *m.emote_play.borrow();
    assert!(
        matches!(first, Some((emote::Emote::Exclamation, t)) if t == 100_000.0),
        "首键应触发感叹号：{first:?}"
    );
    // 停 2 秒再按一下：空闲 2s≥1.5s 是"空闲首键"，但距上次表情只有2s < 完整冷却10s → 不再冒。
    m.now_ms.set(102_000.0);
    m.record_activity();
    assert_eq!(
        *m.emote_play.borrow(),
        first,
        "完整冷却内的短暂停顿首键不得再冒表情（旧版每次停1.5s就冒感叹号）"
    );
    // 再停到距上次表情 11s：慢键（cps=1→强度1 + 空闲首键）重新允许 → 感叹号。
    m.now_ms.set(111_000.0);
    m.record_activity();
    let third = *m.emote_play.borrow();
    assert!(
        matches!(third, Some((emote::Emote::Exclamation, t)) if t == 111_000.0),
        "距上次表情超过完整冷却10s后应恢复触发：{third:?}"
    );
}

/// ★ 快速连敲的最短升级间隔闸门：表情刚播出后的 2.9 秒内即便强度飙升也不覆盖；
/// 跨过 3.0 秒后更高强度才可提前触发；同档在完整10s冷却内不重触发。
#[test]
fn escalation_respects_min_gap_and_same_level_waits_full_cooldown() {
    let (_cfg, m) = cfg_and_module();
    // 先用一次空闲首键触发强度1（占住冷却）。
    m.now_ms.set(10_000.0);
    m.record_activity();
    let first = *m.emote_play.borrow();
    assert!(matches!(first, Some((emote::Emote::Exclamation, 10_000.0))), "{first:?}");
    // 立刻以 20 键/秒快敲 100ms~2.95s：强度会升到5>1，但距首键 <3000ms → 不得覆盖。
    for i in 0..58u64 {
        m.now_ms.set(10_100.0 + i as f64 * 50.0); // 10100 ..= 12950
        m.record_activity();
    }
    assert_eq!(*m.emote_play.borrow(), first, "最短升级间隔(3000ms)内高强度也不得覆盖");
    // 继续快敲到距上次 3.0s：强度5>上次强度1 且 gap≥3000ms → 允许提前触发 Deviltee。
    m.now_ms.set(13_000.0);
    m.record_activity();
    let upgraded = *m.emote_play.borrow();
    assert!(
        matches!(upgraded, Some((emote::Emote::Deviltee, 13_000.0))),
        "跨过最短升级间隔后高强度应提前触发：{upgraded:?}"
    );
    // 同档（强度5）继续快敲到距上次 9.9s：未过完整冷却10s → 不重触发。
    let mut t = 13_050.0;
    while t < 22_900.0 {
        m.now_ms.set(t);
        m.record_activity();
        t += 50.0;
    }
    assert_eq!(*m.emote_play.borrow(), upgraded, "同档在完整冷却10s内不应重触发");
    // 距上次超过10s且强度不再升高：普通冷却闸门重新允许一次（强度5 → Deviltee）。
    m.now_ms.set(23_100.0);
    m.record_activity();
    let again = *m.emote_play.borrow();
    assert!(
        matches!(again, Some((emote::Emote::Deviltee, 23_100.0))),
        "完整冷却10s后应恢复触发：{again:?}"
    );
}
