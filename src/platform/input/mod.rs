//! 全局输入捕获层：钩子启停、按帧对账的输入门、注入甄别（键盘）与命中归属（hit）。

pub mod hit;
pub mod hook;
pub mod inject;
pub mod keyboard;
pub mod mouse;
pub mod vk;

pub use hook::InputHook;
