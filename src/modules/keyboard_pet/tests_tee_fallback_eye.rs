//! 独立眼回退分支（`eyes_pair` 为空）的回归测试（从 tests_tee.rs 拆出，保持单文件行数门禁）：
//! 回退眼的角度/中心与身体共用同一套侧身（lean）基准。
use super::super::actions;
use super::super::*;
use super::{enabled_config, hand_skin};

// ── 独立眼回退分支（`eyes_pair` 为空）与身体共用同一套侧身基准 ──
//
// `parts_skin_with_eyes` 不建合并双眼图，`draw_tee` 因此走"两只独立 quad"的回退
// 分支（生产皮肤总有合并图，只有夹具能到这条分支）。lean 由 scene 每帧从
// `body_lean_deg` 平滑得到：测试播种初值，再读回**实际用于绘制的那一帧**的值。

/// 造一帧"独立眼回退分支"的绘制环境：真实键盘板 skin（无合并双眼图）+ 一条
/// 眼睛旋转动作轨道（`eye_rot` 度 → `PartFx::rot`）+ 非零 lean 初值。
fn fallback_eye_frame(eye_rot: f32) -> (KeyboardPetModule, Config, Rc<RgbaBitmap>) {
    fallback_eye_frame_with(eye_rot, (1.0, 1.0))
}

/// 同上，但可指定 QQ 弹的非等比 `body_scale`（眼睛必须与身体同一形变）。
fn fallback_eye_frame_with(
    eye_rot: f32,
    body_scale: (f32, f32),
) -> (KeyboardPetModule, Config, Rc<RgbaBitmap>) {
    let cfg = enabled_config();
    let mut m = KeyboardPetModule::new(&cfg);
    m.set_screen(ScreenRect::new(0, 0, 1000, 800));
    m.skin = Some(hand_skin());
    m.skin_id = format!("fallback-eye-{eye_rot}");
    m.now_ms.set(5000.0);
    m.blink_until.set(0.0);
    m.action.set(KeyboardPetAction::Idle);
    m.body_lean_deg.set(22.0);
    m.set_jelly_rot_for_test(false); // 走源图 + Canvas 角度路径，身体/眼睛都可按指针找到
    m.jelly_deform.set(jelly::JellyDeform {
        body_scale,
        feet_scale: (1.0, 1.0),
        body_angle: 0.25,
        feet_angle: 0.0,
    });
    let key = |t: f32, rot: f32| actions::Key {
        t,
        x: 0.0,
        y: 0.0,
        rot,
        scale: 1.0,
        alpha: 1.0,
    };
    m.actions.replace(vec![actions::Clip {
        id: "eye-rot".into(),
        trigger: actions::Trigger {
            kind: actions::TriggerKind::Idle,
            after_ms: 0.0,
            every_ms: 1.0,
            weight: 100,
            cooldown_ms: 0.0,
        },
        duration_ms: 1000.0,
        emote: None,
        op: None,
        tracks: actions::Tracks {
            eyes: vec![key(0.0, eye_rot), key(1.0, eye_rot)],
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
    assert!(
        m.actions.tick(m.now_ms.get(), &ctx).fired.is_some(),
        "眼睛旋转轨道应起播"
    );
    let eye = Rc::clone(&m.skin.as_ref().expect("皮肤").eyes["normal"].bmp);
    (m, cfg, eye)
}

/// 画一帧，取回退眼的角度、双眼 quad 中心均值、身体 quad 中心（DrawList 物理像素）。
fn draw_fallback_eye(
    m: &mut KeyboardPetModule,
    cfg: &Config,
    eye: &Rc<RgbaBitmap>,
) -> (f32, (f32, f32)) {
    let body = Rc::clone(&m.skin.as_ref().expect("皮肤").body.bmp);
    let mut dl = DrawList::new();
    m.draw(&mut dl, cfg);
    // 同一张眼图会为左右两只眼各登记一次（每次 push 都是新的 idx），必须按
    // 指针比对每条指令引用的位图，不能只认 images() 里的首个下标。
    let eye_quads = quads_of(&dl, eye);
    assert_eq!(
        eye_quads.len(),
        2,
        "回退分支应画两只独立眼 quad，实际 {}",
        eye_quads.len()
    );
    let body_quads = quads_of(&dl, &body);
    assert_eq!(body_quads.len(), 1, "身体应画一个 quad");
    let mean = |qs: &[(Rect, f32)]| {
        let n = qs.len() as f32;
        (
            qs.iter().map(|(r, _)| r.x + r.w / 2.0).sum::<f32>() / n,
            qs.iter().map(|(r, _)| r.y + r.h / 2.0).sum::<f32>() / n,
        )
    };
    (eye_quads[0].1, mean(&eye_quads))
}

/// DrawList 里某张位图的全部绘制 quad（按位图指针比对）。
fn quads_of(dl: &DrawList, img: &Rc<RgbaBitmap>) -> Vec<(Rect, f32)> {
    use crate::core::draw::DrawCmd;
    dl.cmds()
        .iter()
        .filter_map(|c| match c {
            DrawCmd::Image {
                idx, dest, angle, ..
            } if Rc::ptr_eq(&dl.images()[*idx], img) => Some((*dest, *angle)),
            _ => None,
        })
        .collect()
}

/// 非零 lean：回退眼角度 = `ef.rot/360 + body_angle_turns + lean_turns`。
#[test]
fn fallback_independent_eye_angle_includes_action_rot_and_lean() {
    let (mut m, cfg, eye) = fallback_eye_frame(90.0);
    let (angle, _) = draw_fallback_eye(&mut m, &cfg, &eye);
    let body_angle_turns = 0.25 / (2.0 * std::f32::consts::PI);
    let lean_turns = m.body_lean_deg.get() / 360.0;
    assert!(
        lean_turns.abs() > 0.01,
        "夹具必须带非零 lean，实得 {lean_turns}"
    );
    let expect = 90.0 / 360.0 + body_angle_turns + lean_turns;
    assert!(
        (angle - expect).abs() < 0.005,
        "回退眼角度应为 ef.rot/360+body_angle_turns+lean_turns={expect:.4} 圈，实得 {angle:.4}"
    );
}

/// `ef.rot=0`：回退眼角度仍随 lean 变化（不是端平）。
#[test]
fn fallback_independent_eye_without_action_rot_still_turns_with_lean() {
    let (mut m, cfg, eye) = fallback_eye_frame(0.0);
    let (angle, _) = draw_fallback_eye(&mut m, &cfg, &eye);
    let body_angle_turns = 0.25 / (2.0 * std::f32::consts::PI);
    let lean_turns = m.body_lean_deg.get() / 360.0;
    assert!(
        lean_turns.abs() > 0.01,
        "夹具必须带非零 lean，实得 {lean_turns}"
    );
    let expect = body_angle_turns + lean_turns;
    assert!(
        (angle - expect).abs() < 0.005,
        "ef.rot=0 时回退眼也应随 lean 转到 {expect:.4} 圈，实得 {angle:.4}"
    );
}

/// 非零 lean：回退眼中心跟 `body_cx`（含侧身位移），不是未侧移的脸部基准。
#[test]
fn fallback_independent_eye_center_follows_lean_shifted_body() {
    let (mut m, cfg, eye) = fallback_eye_frame(0.0);
    // 基线帧：lean=0。第二帧播种 22°，scene 平滑后得到实际绘制用的 lean。
    m.body_lean_deg.set(0.0);
    let (_, rest_c) = draw_fallback_eye(&mut m, &cfg, &eye);
    m.body_lean_deg.set(22.0);
    let (_, lean_c) = draw_fallback_eye(&mut m, &cfg, &eye);
    let lean = m.body_lean_deg.get();
    assert!(lean.abs() > 0.01, "夹具必须带非零 lean，实得 {lean}");
    let dest = m.dest_rect(&cfg);
    let scene_w = m.skin.as_ref().expect("皮肤").scene.0 as f32;
    let scale = dest.w / scene_w;
    let shift = (lean_c.0 - rest_c.0) / scale;
    // 新口径：眼中心随 body_cx 平移 lean*1.2（另有注视偏移随 lean 旋转的约 1.7 场景 px）。
    // 旧口径（body_cx_base）眼中心几乎不动，只有那 1.7 px。
    let expect = lean * 1.2;
    assert!(
        (shift - expect).abs() < 3.5,
        "回退眼中心应随 body_cx 侧移约 {expect:.1} 场景 px，实得 {shift:.1}"
    );
}

/// 独立眼回退分支也必须吃 QQ 弹的 `body_scale`（合并眼路径已乘）：
/// 身体被非等比压扁时眼睛不变形、眼距不跟着收放，看起来就是"眼睛浮在身体外"。
#[test]
fn fallback_independent_eyes_follow_body_scale() {
    let (m0, cfg0, eye0) = fallback_eye_frame(0.0);
    let mut dl0 = DrawList::new();
    m0.draw(&mut dl0, &cfg0);
    let base = quads_of(&dl0, &eye0);
    assert_eq!(base.len(), 2);

    let (m1, cfg1, eye1) = fallback_eye_frame_with(0.0, (2.0, 0.5));
    let mut dl1 = DrawList::new();
    m1.draw(&mut dl1, &cfg1);
    let scaled = quads_of(&dl1, &eye1);
    assert_eq!(scaled.len(), 2);

    let ratio = |a: f32, b: f32| a / b.max(1e-6);
    assert!(
        (ratio(scaled[0].0.w, base[0].0.w) - 2.0).abs() < 0.1,
        "眼宽应乘 body_scale.x：{} vs {}",
        scaled[0].0.w,
        base[0].0.w
    );
    assert!(
        (ratio(scaled[0].0.h, base[0].0.h) - 0.5).abs() < 0.1,
        "眼高应乘 body_scale.y：{} vs {}",
        scaled[0].0.h,
        base[0].0.h
    );
    let sep = |qs: &[(Rect, f32)]| {
        ((qs[0].0.x + qs[0].0.w / 2.0) - (qs[1].0.x + qs[1].0.w / 2.0)).abs()
    };
    assert!(
        (ratio(sep(&scaled), sep(&base)) - 2.0).abs() < 0.1,
        "眼距应随 body_scale.x 收放：{} vs {}",
        sep(&scaled),
        sep(&base)
    );
}
