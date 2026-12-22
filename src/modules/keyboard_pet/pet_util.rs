//! 从 `mod.rs` 拆出的纯工具函数（单文件 2500 行上限）。
//!
//! 都只依赖 `core`，不碰 `KeyboardPetModule` 的状态：鼠标按键映射供输入事件用，
//! alpha 内容底边用于把人物按**可见像素**贴到键盘上缘（贴图矩形自带透明留白），
//! 键位物理坐标只剩回归测试在用（生产路径的落点来自布局里的真实键帽矩形）。

use std::path::Path;
use std::rc::Rc;

use crate::core::events::KeyCode;
use crate::core::events::MouseButton;
use crate::core::image::{load_png, RgbaBitmap};

/// 气泡默认寿命（毫秒）：高级设置 `keyboard_pet.bubble_life_ms` 缺失/0 时回落。
pub(super) const BUBBLE_LIFE_MS_DEFAULT: f64 = 5_000.0;

/// 从配置读气泡寿命：0 / 负数 / 非有限一律回落默认值。
pub(super) fn config_bubble_life(
    cfg: &crate::core::config::KeyboardPetSettings,
) -> f64 {
    let v = cfg.bubble_life_ms;
    if v.is_finite() && v > 0.0 {
        v
    } else {
        BUBBLE_LIFE_MS_DEFAULT
    }
}

/// 气泡同时最多显示几颗：把 `keyboard_pet.bubble_max` 钳进允许范围（1~10，出厂 5）。
/// 手改配置写 0 或 99 也不会关掉整个气泡列或撑爆取景信封；面板滑条与这里共用同一范围常量。
pub(super) fn config_bubble_max(
    cfg: &crate::core::config::KeyboardPetSettings,
) -> usize {
    let (lo, hi) = crate::core::config::KEYBOARD_PET_BUBBLE_MAX_RANGE;
    cfg.bubble_max.clamp(lo, hi) as usize
}

/// 气泡字号（屏幕 px）：配置 `bubble_font <= 0` 用内建 20，下限 10 防手填糊字。
pub(super) fn bubble_font_px(cfg: &crate::core::config::KeyboardPetSettings) -> f32 {
    let px = if cfg.bubble_font > 0.0 {
        cfg.bubble_font
    } else {
        20.0
    };
    px.max(10.0)
}

/// 气泡胶囊基准高（屏幕 px）：标准字号 20 × 1.4；圆角也以它为 1:1 基准。
pub(super) const BUBBLE_BASE_CAP_H: f32 = 28.0;

/// 气泡胶囊高（屏幕 px）：整体倍率 × 基准 28，再与字号 ×1.15 的防裁字下限取大。
///
/// ★ 2026-12-22 起尺寸只由全局 `bubble_scale` 放大；字号只通过下限参与，
/// 不再隐式把整个胶囊等比撑大（"气泡大小"与"文字大小"是两个独立滑条）。
pub(super) fn bubble_cap_h(cfg: &crate::core::config::KeyboardPetSettings) -> f32 {
    (BUBBLE_BASE_CAP_H * cfg.bubble_scale.clamp(0.6, 2.0))
        .max(bubble_font_px(cfg) * 1.15)
}

/// 按键气泡是否处于"会冒泡"的模式：气泡接管键帽文字 或 紧凑样式（两者都靠气泡兜底）。
/// 只有会冒泡时才为下方横排预留气泡带；不会冒泡时不白移键盘、不留空带。
pub(super) fn bubbles_enabled(cfg: &crate::core::config::KeyboardPetSettings) -> bool {
    cfg.bubble_takeover || cfg.compact_keyboard
}

/// **竖排**气泡列（右/左）最多往上冒多高（屏幕 px，用于取景/内容包络上沿预留）。
///
/// 与 `scene::draw_bubbles` 同一套参数：胶囊高 = [`bubble_cap_h`]，槽间隔 = 胶囊高 × 1.3，
/// 同时存活 `config_bubble_max(cfg)` 颗（1~10，出厂 5），最上那颗还要再上浮
/// 胶囊高 × 0.9，自身半高 胶囊高 / 2。
pub(super) fn bubble_stack_height(cfg: &crate::core::config::KeyboardPetSettings) -> f32 {
    let cap_h = bubble_cap_h(cfg);
    let slot_step = cap_h * 1.3;
    (config_bubble_max(cfg) as f32 - 1.0) * slot_step + cap_h * 0.9 + cap_h * 0.5
}

/// 下方横排气泡带：桌布外沿底到气泡名义顶之间的间距（胶囊高的 0.35）。
pub(super) fn bubble_row_gap(cfg: &crate::core::config::KeyboardPetSettings) -> f32 {
    bubble_cap_h(cfg) * 0.35
}

/// **下方横排**气泡带的总高（屏幕 px）= 间距 + 一行胶囊高 + 旋转/微错落/抗锯齿安全余量。
/// 选下方横排时整组内容（键盘/桌宠/桌布）常驻上移这么多：无气泡时留空不跳动，
/// 气泡永久落在桌布底沿之外、屏幕之内。出厂（胶囊高 28）约 47.6px，倍率/字号拉满约 95.2px。
pub(super) fn bubble_row_height(cfg: &crate::core::config::KeyboardPetSettings) -> f32 {
    bubble_cap_h(cfg) * (1.0 + 0.35 + 0.35)
}

pub(super) fn load_file(path: &Path) -> Result<Rc<RgbaBitmap>, String> {
    load_png(path)
        .map(Rc::new)
        .ok_or_else(|| format!("PNG 加载失败：{}", path.display()))
}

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

/// 鼠标按键 → `KeyCode`（与虚拟键盘 `mouse_code` 同口径：左/右/中/侧键全认）。
/// 滚轮是脉冲事件，走 `InputEvent::MouseWheel` 单独归一。
pub(super) fn mouse_button_code(button: &MouseButton) -> Option<KeyCode> {
    match button {
        MouseButton::Left => Some(KeyCode::MouseLeft),
        MouseButton::Right => Some(KeyCode::MouseRight),
        MouseButton::Middle => Some(KeyCode::MouseMiddle),
        MouseButton::X1 => Some(KeyCode::MouseX1),
        MouseButton::X2 => Some(KeyCode::MouseX2),
    }
}

/// 滚轮事件 → 键码（脉冲：上/下）；横向倾斜没有对应键帽，返回 None。
pub(super) fn wheel_button_code(delta: i32) -> Option<KeyCode> {
    if delta > 0 {
        Some(KeyCode::WheelUp)
    } else if delta < 0 {
        Some(KeyCode::WheelDown)
    } else {
        None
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
