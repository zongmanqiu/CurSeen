//! 应用运行态。不持久化，与 Config 分开：Config 是"用户设置"，State 是"当前正在发生什么"。
//!
//! 线程约定：State 只在 UI 线程访问。捕获线程只通过 channel 通信。

use super::config::Config;
use super::tick::FrameClock;

/// ★ 笔驱动绘制的进程级标志（2026-11-28 自 `runtime` 下沉到 `core`：读端是
///   `platform::input::mouse` 的低级钩子线程，写端是 `runtime::overlay` 的 UI 线程——
///   平台层不得反向引用 runtime，跨层协调量只能放更低的层。纯 std 原子，无 Win32）。
///
/// 笔的输入走覆盖层窗口的 `WM_POINTER` 直通（windui 补丁 093），笔尖接触的**当帧**就到；
/// 而系统"指针→传统鼠标消息"翻译层补发的那份要晚 ~0.5s 才被 `WH_MOUSE_LL` 看到
/// （Windows Ink 已知行为：起笔段被手势消歧缓冲，见 docs/踩坑记录）。两份都喂绘制
/// 就会把一笔画两遍、还倒着画 —— 所以笔驱动绘制期间，钩子侧把补发的鼠标消息整段丢弃。
///
/// - `PEN_ACTIVE`：本进程真的在用笔驱动绘制（覆盖层按下置位 / 抬起清位）。
/// - `PEN_LAST_MS`：最后一次笔事件的 `win_util::tick_ms()` —— 笔的 Up 万一丢失
///   （切屏、消息异常），钩子靠 1.5s 新鲜度自动恢复放行，**绝不会**把鼠标永久吞掉。
///
/// 读端在钩子线程（`platform::input::mouse`），写端在 UI 线程（`runtime::overlay`）；
/// 无锁，只靠原子序。
pub static PEN_ACTIVE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub static PEN_LAST_MS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

#[derive(Debug, Clone, Default)]
pub struct ModuleSwitches {
    pub trail: bool,
    pub key_display: bool,
    pub drawing: bool,
}

/// 已注册快捷键（冲突检测用）。
#[derive(Debug, Clone, Default)]
pub struct HotkeyRegistry {
    pub registered: Vec<(String, u32)>, // (hotkey_str, id)
}

#[derive(Debug, Clone, Default)]
pub struct CaptureState {
    pub capturing: bool,
    pub target: Option<String>,
}

/// 覆盖层运行标志。
#[derive(Debug, Clone)]
pub struct OverlayRuntimeFlags {
    pub click_through: bool,
    pub drawing_mode: bool,
    pub opacity: f32,
}

impl Default for OverlayRuntimeFlags {
    fn default() -> Self {
        Self {
            click_through: false,
            drawing_mode: false,
            opacity: 1.0,
        }
    }
}

/// 更新检查状态。
#[derive(Debug, Clone, Default)]
pub struct UpdateState {
    pub checking: bool,
    pub last_check: Option<u64>,
}

/// 应用运行态。
pub struct AppState {
    pub config: Config,
    pub modules: ModuleSwitches,
    pub hotkeys: HotkeyRegistry,
    pub capture: CaptureState,
    pub overlay: OverlayRuntimeFlags,
    pub update: UpdateState,
    pub clock: FrameClock,
}

impl AppState {
    pub fn new(config: Config) -> Self {
        Self {
            modules: ModuleSwitches {
                // ★ 开关架构：各模块只听自己功能段的开关（无功能总开关）。
                trail: config.trail_module_active(),
                key_display: config.key_display.enabled,
                drawing: config.drawing.enabled,
            },
            config,
            hotkeys: HotkeyRegistry::default(),
            capture: CaptureState::default(),
            overlay: OverlayRuntimeFlags::default(),
            update: UpdateState::default(),
            clock: FrameClock::new(),
        }
    }
}
