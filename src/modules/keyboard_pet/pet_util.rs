//! 从 `mod.rs` 拆出的纯工具函数（单文件 2500 行上限）。
//!
//! 都只依赖 `core`，不碰 `KeyboardPetModule` 的状态：鼠标按键映射供输入事件用，
//! alpha 内容底边用于把人物按**可见像素**贴到键盘上缘（贴图矩形自带透明留白），
//! 键位物理坐标只剩回归测试在用（生产路径的落点来自布局里的真实键帽矩形）。

use crate::core::events::KeyCode;
use crate::core::events::MouseButton;
use crate::core::image::RgbaBitmap;

/// W3C code → 物理键盘坐标（列, 行；单位任意）。**仅测试使用**。
///
/// 数字行 row0、QWERT row1、ASDF row2、ZXCV row3；修饰键/方向键排在右缘。
/// 保留它是因为"键名 → 物理位置"是布局数据的契约：`board` 的键位必须能对上
/// 真实的键盘排布，测试拿它当独立参照系校验，而不是拿布局自己验自己。
#[cfg(test)]
pub(super) fn key_phys(name: &str) -> Option<(f32, f32)> {
    let row = |names: &[&str], r: f32| -> Option<(f32, f32)> {
        names.iter().position(|n| *n == name).map(|c| (c as f32, r))
    };
    row(
        &[
            "Num1", "Num2", "Num3", "Num4", "Num5", "Num6", "Num7", "Num8", "Num9", "Num0",
        ],
        0.0,
    )
    .or(row(
        &[
            "KeyQ", "KeyW", "KeyE", "KeyR", "KeyT", "KeyY", "KeyU", "KeyI", "KeyO", "KeyP",
        ],
        1.0,
    ))
    .or(row(
        &[
            "KeyA", "KeyS", "KeyD", "KeyF", "KeyG", "KeyH", "KeyJ", "KeyK", "KeyL",
        ],
        2.0,
    ))
    .or(row(
        &["KeyZ", "KeyX", "KeyC", "KeyV", "KeyB", "KeyN", "KeyM"],
        3.0,
    ))
    .or(match name {
        "Space" => Some((3.5, 4.0)),
        // `key_code_name(KeyCode::Enter)` 产出的是 W3C 名 "Return"；只认 "Enter"
        // 会让回车在"最近锚点"回退里永远找不到物理位置（落键手留在原地）。
        "Enter" | "Return" => Some((11.5, 2.6)),
        "Backspace" => Some((11.0, 0.0)),
        "Escape" => Some((-1.0, 0.0)),
        "Tab" => Some((-1.0, 1.0)),
        "CapsLock" => Some((-1.0, 2.0)),
        "ShiftLeft" | "ControlLeft" | "AltLeft" | "MetaLeft" => Some((
            match name {
                "ShiftLeft" => -1.0,
                "ControlLeft" => 0.5,
                "AltLeft" => 2.0,
                _ => -0.5,
            },
            4.0,
        )),
        "ShiftRight" | "ControlRight" | "AltRight" | "MetaRight" => Some((12.0, 4.0)),
        "ArrowLeft" => Some((11.5, 5.0)),
        "ArrowDown" => Some((12.5, 5.0)),
        "ArrowRight" => Some((13.5, 5.0)),
        "ArrowUp" => Some((12.5, 4.0)),
        _ => None,
    })
}

/// 鼠标按键 → `KeyCode`（映射不到的侧键/中键返回 `None`，键盘桌宠不给它们做手势）。
pub(super) fn mouse_button_code(button: &MouseButton) -> Option<KeyCode> {
    match button {
        MouseButton::Left => Some(KeyCode::MouseLeft),
        MouseButton::Right => Some(KeyCode::MouseRight),
        _ => None,
    }
}

/// 位图最下方**不透明**像素所在行（从 0 起）；全透明返回 0。
///
/// 为什么需要它：DDNet 格子里的身体/脚自带透明留白（tee-default 96×96 的身体
/// 内容只占 y=17..80、底部空 15px；68×68 的预烘脚底部空 22~23px）。按贴图
/// **矩形**底边对齐键盘时，可见人物会悬在键盘上方约 16 个动画单位——用户看到
/// 的"人和键盘离得太远"就是这个留白，不是姿态坐标错。对齐必须按可见内容算。
pub(super) fn alpha_bottom_row(bmp: &RgbaBitmap) -> u32 {
    for y in (0..bmp.h).rev() {
        let base = y as usize * bmp.w as usize * 4;
        for x in 0..bmp.w as usize {
            if bmp.rgba[base + x * 4 + 3] != 0 {
                return y;
            }
        }
    }
    0
}

/// 位图 alpha 内容包围盒的**高度占比**（0..1）；全透明 = 0。
///
/// 用于表情的尺寸校正（2026-12-08 用户反馈"表情相对人物太大"）：官方现行
/// `game.png` 是高清重制素材，body 精灵区被圆球撑满（实测占比 1.00）；桌宠随包皮肤
/// 还是老版 32px/格 规格，圆球只占精灵区的 ~0.61。渲染公式两边一致（quad=64
/// 单位），可见圆球就差了 40%——表情（跟随 quad）相对人物显得过大。让表情
/// 渲染尺寸改锚"圆球实际可见高度"后，比例与官方素材重制版一致；占比在皮肤
/// 载入时测一次（O(像素)，一次性），换肤自动适配。
pub(super) fn alpha_fill_h(bmp: &RgbaBitmap) -> f32 {
    let mut top = bmp.h as usize;
    let mut bottom = 0usize;
    let mut any = false;
    for y in 0..bmp.h as usize {
        let base = y * bmp.w as usize * 4;
        let has = (0..bmp.w as usize).any(|x| bmp.rgba[base + x * 4 + 3] != 0);
        if has {
            any = true;
            top = top.min(y);
            bottom = bottom.max(y);
        }
    }
    if !any || bmp.h == 0 {
        return 0.0;
    }
    (bottom - top + 1) as f32 / bmp.h as f32
}
