//! 内存自省：把"渲染缓存实际占多少""桌宠模块持有多少位图"这两个数实时发布出去。
//!
//! # 为什么要有它
//!
//! 桌宠一开，进程私有内存能到 30MB+，但"这些字节到底是谁占的"一直只能靠手工
//! PowerShell 采样 + 事后猜：缓存的**上限**（`IMG_CACHE_BYTES_CAP` 等）是天花板，
//! 不是实占；上限填没填满、填了哪几张，猜不出来。
//!
//! 这里把两个实占数用原子变量发布出来，探针（`examples/mem_probe.rs`）与外部脚本
//! 随时可读，回归时不必再手工归因一遍。
//!
//! # 为什么用原子变量而不是 `Arc<Mutex<…>>`
//!
//! 发布方在 UI 线程（帧循环），读取方可能是探针的后台采样线程。用两个 `AtomicUsize`
//! 就够：写侧每帧覆盖一次、读侧随时取快照，不需要锁、也不会与帧循环抢锁。
//!
//! ★ 口径提醒：这里统计的是**像素字节**（`rgba.len()`），不含 Rust 结构体开销、
//! 不含分配器碎片、不含 GDI/系统侧内存。它回答的是"我们的位图占了多少"，
//! 不是"进程占了多少"——后者要用 [`crate::platform::working_set`] 那套计数器。

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use crate::modules::keyboard_pet::RetainedBytes;

/// 渲染层两张位图缓存（`IMG_CACHE` + `SCALE_CACHE`）的当前实际占用（字节）。
static RENDER_CACHE: AtomicUsize = AtomicUsize::new(0);

/// 桌宠模块持有的位图分项（按位图指针去重）。
static PET: Mutex<RetainedBytes> = Mutex::new(RetainedBytes::ZERO);

/// 发布本帧的两个实占数。
///
/// 由 runtime 的帧循环按固定周期调用（不必每帧——统计要遍历模块持有的位图，
/// 每帧做是白开销）。两个数**各自独立**发布：桌宠没开时 `pet_retained` 为 0，
/// 不是"未知"。
pub fn publish(render_cache: usize, pet: RetainedBytes) {
    RENDER_CACHE.store(render_cache, Ordering::Relaxed);
    // 锁只在 250ms 一次的发布与探针的偶发读取之间争用，不在帧热路径上。
    if let Ok(mut slot) = PET.lock() {
        *slot = pet;
    }
}

/// 渲染层两张位图缓存的当前实际占用（字节）。
pub fn render_cache_bytes() -> usize {
    RENDER_CACHE.load(Ordering::Relaxed)
}

/// 桌宠模块当前持有的位图像素（字节，按位图指针去重）。
pub fn pet_retained_bytes() -> usize {
    pet_detail().total()
}

/// 桌宠模块持有位图的**分项**（供归因：想知道"是皮肤大"还是"是缓存满"）。
pub fn pet_detail() -> RetainedBytes {
    PET.lock().map(|s| *s).unwrap_or(RetainedBytes::ZERO)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 发布出去的数必须能被读回，且互不串台（两个数各自独立）。
    #[test]
    fn publish_roundtrips_and_keeps_slots_separate() {
        let pet = RetainedBytes {
            skin: 222,
            sheets: 33,
            foot_rot: 44,
            hand: 55,
            paints: 66,
        };
        publish(111, pet);
        assert_eq!(render_cache_bytes(), 111);
        assert_eq!(pet_retained_bytes(), pet.total());
        assert_eq!(pet_detail().skin, 222);
        assert_eq!(pet_detail().sheets, 33);
    }
}
