//! 平台相关模块。

pub mod ai_chat;
pub mod audio;
pub mod audio_capture;
pub mod audio_record;
pub mod capture_exclusion;
pub mod capture_share;
pub mod clipboard;
pub mod clipboard_history;
pub mod clipboard_html;
pub mod crash;
pub mod cursor_hint;
pub mod dir_watch;
pub mod display;
pub mod elevate;
pub mod file_dialog;
pub mod gpu_sprite;
pub mod hide_cursor;
pub mod http;
pub mod icon;
pub mod image_decode;
pub mod input;
pub mod mp4_trim;
pub mod pip_window;
/// 外部进程调用：全仓唯一允许起子进程的模块（超时/kill/截字节都在那里定死）。
pub mod process;
pub mod recorder;
pub mod screenshot;
pub mod scroll_capture;
pub mod sticky;
pub mod text_raster;
/// 随包 HTML 工具页的只读数据代理（仅 127.0.0.1，见模块头）。
pub mod tool_proxy;
pub mod topmost;
pub mod unzip;
pub mod wgc_capture;
pub mod win_util;
pub mod window_probe;
pub mod working_set;
