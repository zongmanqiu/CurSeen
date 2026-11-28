//! WH_KEYBOARD_LL 的回调处理。
//!
//! ⚠️ 回调运行在系统输入路径上：任何耗时操作都会拖慢全系统的键盘响应。
//! 硬性要求：本函数只做「读结构体 → 归一化 → tx.send」，不做日志写盘、不做加锁等待、
//! 不做字符串格式化。

use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU8};

use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, GetKeyState, VK_CAPITAL};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, KBDLLHOOKSTRUCT, LLKHF_EXTENDED, LLKHF_INJECTED, WM_KEYDOWN, WM_KEYUP,
    WM_SYSKEYDOWN, WM_SYSKEYUP,
};

use super::hook::HOOK_TX;
use super::vk::{self, vk_const};
use crate::core::events::{InputEvent, KeyCode, Modifiers};

/// 修饰键状态缓存：回调内不调 GetKeyState（它要进内核），用缓存值。
/// 唯一例外是 CapsLock 状态查询（见下方 `keyboard_proc` 内注释）。
static MODS: AtomicU8 = AtomicU8::new(0);

/// 修饰键位掩码
const MOD_CTRL: u8 = 1;
const MOD_ALT: u8 = 2;
const MOD_SHIFT: u8 = 4;
const MOD_WIN: u8 = 8;

/// 上一次按下的键（用于判定长按重复）
static LAST_DOWN: AtomicU16 = AtomicU16::new(0);

/// 是否收到了上次 LAST_DOWN 对应的 KeyUp
static LAST_UP: AtomicBool = AtomicBool::new(true);

/// PrtSc 特殊处理：系统只发 Up 不发 Down，需要合成 Down
static PRTSC_PENDING: AtomicBool = AtomicBool::new(false);

/// 注入甄别：自家注入的键打这个 `dwExtraInfo` 魔数，钩子据此识别。
/// 取一个业务上不可能自然出现的值（"CVK" + 版本序号），避免和别的注入源撞车。
pub(crate) const INJECT_MAGIC: usize = 0x4356_4B01;

/// 注入甄别开关：UI 线程每帧从 config 同步（同 `MOUSE_HOOK_WANTED` 模式）。
/// true = 丢弃"非自家注入"的键（宏/脚本/按键精灵），真实物理键与自家点键帽照常。
static REJECT_EXTERNAL_INJECT: AtomicBool = AtomicBool::new(false);

/// UI 线程每帧调用，把配置开关同步给钩子线程。
pub fn set_reject_external_inject(on: bool) {
    REJECT_EXTERNAL_INJECT.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// 纯函数（可单测）：本次按键事件是否应该发给下游。
///
/// - 真实物理键（无 INJECTED 位）→ 永远放行。
/// - 自家注入（有 INJECTED 位 + `dwExtraInfo == INJECT_MAGIC`）→ 永远放行
///   （保留"点虚拟键盘键帽会亮"的反馈）。
/// - 外部注入（有 INJECTED 位但无魔数）→ 仅当 `reject` 开启时丢弃。
#[inline]
fn should_emit(flags: u32, extra_info: usize, reject: bool) -> bool {
    let injected = (flags & LLKHF_INJECTED.0) != 0;
    if !injected {
        return true;
    }
    if extra_info == INJECT_MAGIC {
        return true;
    }
    !reject
}

/// Ctrl 是否按着（鼠标钩子判定缩放滚轮用；读本线程维护的缓存，零系统调用）。
pub fn ctrl_held() -> bool {
    MODS.load(std::sync::atomic::Ordering::Relaxed) & MOD_CTRL != 0
}

/// Shift 是否按着（标注的 Shift 约束绘制用；读本线程维护的缓存，零系统调用）。
pub fn shift_held() -> bool {
    MODS.load(std::sync::atomic::Ordering::Relaxed) & MOD_SHIFT != 0
}

/// Win 是否按着（同上，与 `ctrl_held` 配对成 Ctrl+Win+滚轮 缩放手势）。
pub fn win_held() -> bool {
    MODS.load(std::sync::atomic::Ordering::Relaxed) & MOD_WIN != 0
}

/// 该键此刻是否**物理按住**——给虚拟键盘纠偏滞留 `held` 用（m 本轮）。
///
/// 键盘钩子是"按下/抬起事件记账"：一旦某条 `WM_KEYUP` 丢失（焦点切换、提权弹窗、
/// 快捷键捕获框只吃了一半配对），模块的 `held` 集合会永久留着这颗键 → 皮肤按下色相
/// 永不回退（用户实测"按了立刻松开，按住色还在"）。这里以 `GetAsyncKeyState` 的 OS
/// 实时状态为准纠偏——它是内核查询，比钩子缓存更可信（见 `platform/input/mouse.rs`
/// "修饰键必须用 GetAsyncKeyState 实时读"的同源结论）。
///
/// **非键盘码**（鼠标键帽 / 滚轮 / 无法映射的 `Unknown`）`to_vk` 返回 `None`，一律报
/// `true`：交给各自的抬起事件路径，绝不被这里误清（滚轮本就是脉冲、无"按住"可言）。
pub fn physical_key_down(code: KeyCode) -> bool {
    let Some(vk) = vk::to_vk(code) else {
        return true;
    };
    // SAFETY: GetAsyncKeyState 是只读的全局键态查询（入参为常量 VK，无指针、不触碰
    // 调用方内存）；返回值的最高位表示当前是否按下，<0 即"按住"。
    unsafe { GetAsyncKeyState(vk as i32) < 0 }
}

/// 获取当前修饰键状态
fn current_mods() -> Modifiers {
    let m = MODS.load(std::sync::atomic::Ordering::Relaxed);
    Modifiers {
        ctrl: m & MOD_CTRL != 0,
        alt: m & MOD_ALT != 0,
        shift: m & MOD_SHIFT != 0,
        win: m & MOD_WIN != 0,
    }
}

/// 键盘钩子回调。
///
/// # Safety
/// 必须作为 WH_KEYBOARD_LL 的回调函数传入 SetWindowsHookExW。
pub unsafe extern "system" fn keyboard_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code < 0 {
        return CallNextHookEx(None, code, wparam, lparam);
    }

    let kb = &*(lparam.0 as *const KBDLLHOOKSTRUCT);
    let flags = kb.flags;
    let extended = (flags.0 & LLKHF_EXTENDED.0) != 0;
    let vk = kb.vkCode as u16;
    let scan = kb.scanCode as u16;
    let time_ms = kb.time as u64;
    let msg = wparam.0 as u32;

    let down = matches!(msg, WM_KEYDOWN | WM_SYSKEYDOWN);
    let up = matches!(msg, WM_KEYUP | WM_SYSKEYUP);

    // 注入甄别：外部程序注入的键（宏/脚本/按键精灵）在开关打开时
    // 不通知我们自己的下游——只做"甄别"，绝不吞系统按键（仍 CallNextHookEx）。
    // 放在最前面，连修饰键缓存也不让它污染。
    if !should_emit(
        flags.0,
        kb.dwExtraInfo,
        REJECT_EXTERNAL_INJECT.load(std::sync::atomic::Ordering::Relaxed),
    ) {
        return CallNextHookEx(None, code, wparam, lparam);
    }

    // 更新修饰键缓存
    match vk {
        vk_const::LSHIFT | vk_const::RSHIFT | vk_const::SHIFT => {
            if down {
                MODS.fetch_or(MOD_SHIFT, std::sync::atomic::Ordering::Relaxed);
            } else if up {
                MODS.fetch_and(!MOD_SHIFT, std::sync::atomic::Ordering::Relaxed);
            }
        }
        vk_const::LCONTROL | vk_const::RCONTROL | vk_const::CONTROL => {
            if down {
                MODS.fetch_or(MOD_CTRL, std::sync::atomic::Ordering::Relaxed);
            } else if up {
                MODS.fetch_and(!MOD_CTRL, std::sync::atomic::Ordering::Relaxed);
            }
        }
        vk_const::LMENU | vk_const::RMENU | vk_const::MENU => {
            if down {
                MODS.fetch_or(MOD_ALT, std::sync::atomic::Ordering::Relaxed);
            } else if up {
                MODS.fetch_and(!MOD_ALT, std::sync::atomic::Ordering::Relaxed);
            }
        }
        vk_const::LWIN | vk_const::RWIN => {
            if down {
                MODS.fetch_or(MOD_WIN, std::sync::atomic::Ordering::Relaxed);
            } else if up {
                MODS.fetch_and(!MOD_WIN, std::sync::atomic::Ordering::Relaxed);
            }
        }
        _ => {}
    }

    // CapsLock 状态（仅用于 Shift 修正，不作为 modifier）
    let caps = GetKeyState(VK_CAPITAL.0 as i32) & 1 != 0;
    let shift = MODS.load(std::sync::atomic::Ordering::Relaxed) & MOD_SHIFT != 0;

    // 映射到 KeyCode
    let key = vk::from_vk(vk, scan, extended, shift, caps);

    // 长按重复判定
    let repeated = if down {
        let last = LAST_DOWN.load(std::sync::atomic::Ordering::Relaxed);
        let last_up = LAST_UP.load(std::sync::atomic::Ordering::Relaxed);
        !last_up && last == vk
    } else {
        false
    };

    // PrtSc 特殊处理：系统只发 Up，合成一个 Down
    if vk == vk_const::SNAPSHOT {
        if up && !PRTSC_PENDING.swap(true, std::sync::atomic::Ordering::Relaxed) {
            let mods = current_mods();
            if let Some(tx) = HOOK_TX.get() {
                let _ = tx.send(InputEvent::KeyDown {
                    key: KeyCode::PrtSc,
                    mods,
                    repeated: false,
                    time_ms,
                });
            }
        }
        if up {
            if PRTSC_PENDING.swap(false, std::sync::atomic::Ordering::Relaxed) {
                let mods = current_mods();
                if let Some(tx) = HOOK_TX.get() {
                    let _ = tx.send(InputEvent::KeyUp {
                        key: KeyCode::PrtSc,
                        mods,
                        time_ms,
                    });
                }
            }
            return CallNextHookEx(None, code, wparam, lparam);
        }
    }

    if down {
        LAST_DOWN.store(vk, std::sync::atomic::Ordering::Relaxed);
        LAST_UP.store(false, std::sync::atomic::Ordering::Relaxed);
        let mods = current_mods();
        if let Some(tx) = HOOK_TX.get() {
            let _ = tx.send(InputEvent::KeyDown {
                key,
                mods,
                repeated,
                time_ms,
            });
        }
    } else if up {
        LAST_UP.store(true, std::sync::atomic::Ordering::Relaxed);
        let mods = current_mods();
        if let Some(tx) = HOOK_TX.get() {
            let _ = tx.send(InputEvent::KeyUp { key, mods, time_ms });
        }
    }

    CallNextHookEx(None, code, wparam, lparam)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ★ 红证：`should_emit` 的四格真值表。
    /// 真实键永远放行；自家注入（魔数）永远放行；外部注入仅在开关开时丢弃。
    /// 若把判别写反（如 always true / 漏判魔数），此测试必红。
    #[test]
    fn inject_discrimination_truth_table() {
        let real = 0u32; // 无 INJECTED 位
        let external = LLKHF_INJECTED.0;
        let own = LLKHF_INJECTED.0;
        let own_extra = INJECT_MAGIC;

        // 真实物理键：开关两态都放行
        assert!(should_emit(real, 0, false), "真实键在开关关时应放行");
        assert!(should_emit(real, 0, true), "真实键在开关开时应放行");

        // 自家注入（点键帽）：开关两态都放行——保住键帽高亮反馈
        assert!(should_emit(own, own_extra, false), "自家注入开关关应放行");
        assert!(
            should_emit(own, own_extra, true),
            "自家注入开关开也应放行（保反馈）"
        );

        // 外部注入：开关关放行（现行行为），开关开丢弃（超车点）
        assert!(
            should_emit(external, 0, false),
            "外部注入开关关应放行（默认行为）"
        );
        assert!(!should_emit(external, 0, true), "外部注入开关开应丢弃");

        // 带 EXTENDED 位的真实键仍放行（不该被无关标志误伤）
        assert!(
            should_emit(LLKHF_EXTENDED.0, 0, true),
            "EXTENDED 真实键应放行"
        );
    }

    /// ★ 纠偏判据的安全边界：非键盘码（鼠标键帽 / 滚轮）`to_vk` 给不出 VK，必须一律报
    ///   "按住"（true），否则 reconcile 会把滚轮脉冲 / 鼠标键帽的按下态当幽灵清掉。
    ///   普通字母键走 `GetAsyncKeyState` 实时查询，与测试环境耦合，不在此断言具体值。
    #[test]
    fn physical_key_down_never_prunes_non_keyboard_codes() {
        assert!(
            physical_key_down(KeyCode::MouseLeft),
            "鼠标键帽无 VK，不得被纠偏清掉"
        );
        assert!(
            physical_key_down(KeyCode::WheelUp),
            "滚轮脉冲无 VK，不得被纠偏清掉"
        );
        assert!(
            physical_key_down(KeyCode::Unknown(0xFFFF)),
            "未知码无 VK，不得被纠偏清掉"
        );
    }
}
