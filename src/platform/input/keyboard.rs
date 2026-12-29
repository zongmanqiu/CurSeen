//! WH_KEYBOARD_LL 的回调处理。
//!
//! ⚠️ 回调运行在系统输入路径上：任何耗时操作都会拖慢全系统的键盘响应。
//! 硬性要求：本函数只做「读结构体 → 归一化 → tx.send」，不做日志写盘、不做加锁等待、
//! 不做字符串格式化。

use std::sync::atomic::{AtomicBool, AtomicU16};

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
/// ★ 左右两侧**各占一位**（修正）：旧实现把左右压进同一个 bit，
/// 按住左 Shift 再按右 Shift、松开左 Shift 会把整个 bit 清零——缓存说"没按着"
/// 而右键明明还按着（12-05 审查报告 ；游戏双 Shift、剪辑双 Ctrl 是真实场景）。
static MODS: AtomicU16 = AtomicU16::new(0);

/// 修饰键位掩码（左右各一位；泛 VK 0x10/0x11/0x12 兜底按左侧算——LL 钩子收到的
/// 修饰键 vkCode 本就是 L/R 专用码，泛码只是防御）。
const MOD_LCTRL: u16 = 1 << 0;
const MOD_RCTRL: u16 = 1 << 1;
const MOD_LALT: u16 = 1 << 2;
const MOD_RALT: u16 = 1 << 3;
const MOD_LSHIFT: u16 = 1 << 4;
const MOD_RSHIFT: u16 = 1 << 5;
const MOD_LWIN: u16 = 1 << 6;
const MOD_RWIN: u16 = 1 << 7;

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
/// （保留"点虚拟键盘键帽会亮"的反馈）。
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

/// Ctrl 是否按着（供 UI/绘制低频路径使用；实时读 OS 键态）。
pub fn ctrl_held() -> bool {
    current_mods_realtime().ctrl
}

/// Shift 是否按着（标注的 Shift 约束绘制用；实时读 OS 键态，避免丢抬起后卡约束）。
pub fn shift_held() -> bool {
    current_mods_realtime().shift
}

/// Win 是否按着（同上，与 `ctrl_held` 配对成 Ctrl+Win+滚轮缩放手势）。
pub fn win_held() -> bool {
    current_mods_realtime().win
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

/// 钩子回调内使用的修饰键状态（零系统调用）。
fn current_mods() -> Modifiers {
    let m = MODS.load(std::sync::atomic::Ordering::Relaxed);
    Modifiers {
        ctrl: m & (MOD_LCTRL | MOD_RCTRL) != 0,
        alt: m & (MOD_LALT | MOD_RALT) != 0,
        shift: m & (MOD_LSHIFT | MOD_RSHIFT) != 0,
        win: m & (MOD_LWIN | MOD_RWIN) != 0,
    }
}

/// UI 消费事件前校准修饰键（K1）。
///
/// 低级钩子的 KeyUp 可能在 UAC/提权窗口或其它钩子超时期间丢失，原子缓存会留下
/// 幽灵 Ctrl/Shift。`GetAsyncKeyState` 读系统共享键态，每次**按键事件**调用一次
/// （人手频率，不在每键回调的内核约束内），并回写缓存供 Ctrl+S 等后续判定使用。
///
/// AltGr 在 Windows 上等价于 Ctrl+Alt，两者都报告按下是正确语义，不能据此去重。
pub fn current_mods_realtime() -> Modifiers {
    // SAFETY: 入参是固定 VK 常量，无指针与调用方内存；返回值最高位表示当前按下。
    unsafe {
        let down = |vk: u16| GetAsyncKeyState(vk as i32) < 0;
        let lctrl = down(vk_const::LCONTROL);
        let rctrl = down(vk_const::RCONTROL);
        let lalt = down(vk_const::LMENU);
        let ralt = down(vk_const::RMENU);
        let lshift = down(vk_const::LSHIFT);
        let rshift = down(vk_const::RSHIFT);
        let lwin = down(vk_const::LWIN);
        let rwin = down(vk_const::RWIN);
        let mut next = MODS.load(std::sync::atomic::Ordering::Relaxed);
        // 左右两侧必须分别回写：把 OR 结果同时填进两位，会在只松开真实那一侧后
        // 留下另一位幽灵按下，之后 Ctrl+S 等判定会一直以为修饰键还按着。
        next = set_bits(next, MOD_LCTRL, lctrl);
        next = set_bits(next, MOD_RCTRL, rctrl);
        next = set_bits(next, MOD_LALT, lalt);
        next = set_bits(next, MOD_RALT, ralt);
        next = set_bits(next, MOD_LSHIFT, lshift);
        next = set_bits(next, MOD_RSHIFT, rshift);
        // Win 位不写回钩子缓存：系统热键（Win+V 等）在 LWIN 按下瞬间
        // GetAsyncKeyState 仍是 false，写回会把 keyboard_proc 刚置上的 MOD_LWIN
        // 清掉，让紧随其后的 V 在钩子侧丢掉 win 修饰键。Win 抬起仍由钩子清位。
        MODS.store(next, std::sync::atomic::Ordering::Relaxed);
        Modifiers {
            ctrl: lctrl || rctrl,
            alt: lalt || ralt,
            shift: lshift || rshift,
            win: lwin || rwin,
        }
    }
}

fn set_bits(bits: u16, mask: u16, on: bool) -> u16 {
    if on {
        bits | mask
    } else {
        bits & !mask
    }
}

/// 修饰键缓存的一次状态转移（**纯函数**，可单测——转移原本内联在 `unsafe extern`
/// 钩子回调里，那种位置没有任何单元测试能进去）。
///
/// ★ 左右各占一位：按住左 Shift 再按住右 Shift、松开左 Shift，旧实现
/// 把整个 bit 清零，缓存说"没按着"而右键明明还按着（双 Shift 游戏、双 Ctrl 剪辑是
/// 真实场景）。泛 VK（0x10/0x11/0x12）LL 钩子基本不发，仍按左侧兜底。
/// `press` = `Some(true)` 按下 / `Some(false)` 松开 / `None` 其它消息（不动位图）。
fn mods_transition(prev: u16, vk: u16, press: Option<bool>) -> u16 {
    let bit = match vk {
        vk_const::LSHIFT | vk_const::SHIFT => MOD_LSHIFT,
        vk_const::RSHIFT => MOD_RSHIFT,
        vk_const::LCONTROL | vk_const::CONTROL => MOD_LCTRL,
        vk_const::RCONTROL => MOD_RCTRL,
        vk_const::LMENU | vk_const::MENU => MOD_LALT,
        vk_const::RMENU => MOD_RALT,
        vk_const::LWIN => MOD_LWIN,
        vk_const::RWIN => MOD_RWIN,
        _ => return prev,
    };
    match press {
        Some(true) => prev | bit,
        Some(false) => prev & !bit,
        None => prev,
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

    // 更新修饰键缓存（左右各一位；转移是纯函数 `mods_transition`，可单测）
    let press = if down {
        Some(true)
    } else if up {
        Some(false)
    } else {
        None
    };
    let prev = MODS.load(std::sync::atomic::Ordering::Relaxed);
    let next = mods_transition(prev, vk, press);
    if next != prev {
        MODS.store(next, std::sync::atomic::Ordering::Relaxed);
    }

    // CapsLock 状态（仅用于 Shift 修正，不作为 modifier）
    let caps = GetKeyState(VK_CAPITAL.0 as i32) & 1 != 0;
    let shift = MODS.load(std::sync::atomic::Ordering::Relaxed) & (MOD_LSHIFT | MOD_RSHIFT) != 0;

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

    /// ★ 左右分位的本意在**钩子里**，而 `unsafe extern` 回调进不了单元测试——所以先把它
    /// 抽成纯函数 `mods_transition`（复核补：代码落地时没有测试钉住这条）。
    /// 场景：按住左 Shift → 按住右 Shift → 松开左 Shift，右键必须仍报"按着"。
    #[test]
    fn releasing_one_shift_keeps_the_other_pressed() {
        let mut m = 0u16;
        m = mods_transition(m, vk_const::LSHIFT, Some(true));
        m = mods_transition(m, vk_const::RSHIFT, Some(true));
        assert_ne!(m & MOD_LSHIFT, 0);
        assert_ne!(m & MOD_RSHIFT, 0);
        m = mods_transition(m, vk_const::LSHIFT, Some(false));
        assert_eq!(m & MOD_LSHIFT, 0, "松开的那一侧要清");
        assert_ne!(
            m & MOD_RSHIFT,
            0,
            "松左 Shift 不许把右 Shift 的按下态一起清掉（旧实现整位清零 = 幽灵松键）"
        );
        // 合并出口语义不变（`current_mods` 的判据就是这个位或）
        assert_ne!(
            m & (MOD_LSHIFT | MOD_RSHIFT),
            0,
            "仍有一位按着 → shift 必须为真"
        );
        m = mods_transition(m, vk_const::RSHIFT, Some(false));
        assert_eq!(m & (MOD_LSHIFT | MOD_RSHIFT), 0, "两侧都松才报没按");
    }

    /// 三态与"不是修饰键就不动位图"：钩子还会转发别的消息（如 PrtSc 只有 Up），
    /// 误把非修饰键当松开清位 = 静默把用户按着的键当放开。
    #[test]
    fn realtime_sync_helper_clears_only_the_queried_group() {
        let bits = MOD_LCTRL | MOD_RSHIFT | MOD_LWIN;
        let next = set_bits(bits, MOD_LCTRL | MOD_RCTRL, false);
        assert_eq!(next, MOD_RSHIFT | MOD_LWIN);
        let next = set_bits(next, MOD_LCTRL | MOD_RCTRL, true);
        assert_eq!(next, MOD_LCTRL | MOD_RCTRL | MOD_RSHIFT | MOD_LWIN);
    }

    #[test]
    fn mods_transition_leaves_unrelated_keys_and_states_untouched() {
        let base = mods_transition(0, vk_const::LCONTROL, Some(true));
        assert_ne!(base & MOD_LCTRL, 0);
        // 非修饰键（A / 滚轮脉码）：按下与松开都不改位图
        assert_eq!(mods_transition(base, 0x41, Some(true)), base);
        assert_eq!(mods_transition(base, 0x41, Some(false)), base);
        // 既非按下也非抬起的消息：不动
        assert_eq!(mods_transition(base, vk_const::LCONTROL, None), base);
        // 泛 VK 兜底按左侧
        assert_ne!(
            mods_transition(0, vk_const::CONTROL, Some(true)) & MOD_LCTRL,
            0
        );
        // 松开后才算清零，其它位互不影响
        let both = mods_transition(base, vk_const::RMENU, Some(true));
        let after = mods_transition(both, vk_const::RMENU, Some(false));
        assert_ne!(after & MOD_LCTRL, 0, "松 Alt 不许清掉 Ctrl");
    }

    /// ★ 纠偏判据的安全边界：非键盘码（鼠标键帽 / 滚轮）`to_vk` 给不出 VK，必须一律报
    /// "按住"（true），否则 reconcile 会把滚轮脉冲 / 鼠标键帽的按下态当幽灵清掉。
    /// 普通字母键走 `GetAsyncKeyState` 实时查询，与测试环境耦合，不在此断言具体值。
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
