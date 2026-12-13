//! 面板内容区**「七页同挂」vs「只挂当前页」**的对照探针：按页惰性能省多少，量了才算。
//!
//! # 为什么要它
//!
//! [`panel_page_cost_probe`] 量的是**逐页**成本（一页一个进程，每页单独建树）。
//! 但面板真实结构是 `Element::stack()` 上**七页同时挂载**、用 `visible_signal` 切显隐
//! （见 `ui/content.rs`）。于是有两个数不一样：
//!
//! · 逐页探针把七页的树**分别**建起来再相减 → 得到"每页自己有多贵"；
//! · 面板真实开销是**七页一起挂**的树 —— 非当前页的节点照样存在（只是不参与布局与绘制）。
//!
//! ★ 「按页惰性」（只建当前页）到底能省多少，只能靠**同一个进程里两种结构对照**来量：
//! 「七页同挂」减「只挂当前页」= 省下的节点与控件开销。猜出来的数字不能当方案依据。
//!
//! # 跑法
//!
//! ```text
//! cargo run --release --example panel_lazy_page_probe -- all 0   # 七页同挂，当前页 = 0（鼠标）
//! cargo run --release --example panel_lazy_page_probe -- one 0   # 只挂当前页（鼠标）
//! ```
//!
//! ★ **每个模式各起一个进程**（Windows 堆按段提交，同进程相减会被分配器块状行为污染）。
//!
//! ⚠️ 必须在 crate 根目录跑：资源目录按「exe 目录 → CWD」解析（CWD 不对 → 脚本页读不到
//! `assets/lua`，测出来的脚本页会比真实的小）。
use std::mem::size_of;

use curseen_ui::core::config::Config;
use curseen_ui::ui::model::PanelModel;
use curseen_ui::ui::nav;
use curseen_ui::ui::pages;
use curseen_ui::ui::store_state::StoreState;
use curseen_ui::ui::temp_usage::TempUsageState;
use curseen_ui::update::state::UpdateState;
use windui::core::{Node, NodeId, Tree};
use windui::prelude::*;

use windows::Win32::System::ProcessStatus::{
    GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX2,
};
use windows::Win32::System::Threading::GetCurrentProcess;

const MB: f64 = 1024.0 * 1024.0;

/// 树里的节点数（含根）。
fn count_nodes(tree: &Tree, id: NodeId) -> usize {
    match tree.get(id) {
        None => 0,
        Some(node) => {
            1 + node
                .children
                .iter()
                .map(|c| count_nodes(tree, *c))
                .sum::<usize>()
        }
    }
}

/// 私有工作集 / 私有提交（字节）。
fn snap() -> (usize, usize) {
    unsafe {
        let mut m = PROCESS_MEMORY_COUNTERS_EX2 {
            cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32,
            ..Default::default()
        };
        let p = (&mut m as *mut PROCESS_MEMORY_COUNTERS_EX2).cast::<PROCESS_MEMORY_COUNTERS>();
        if GetProcessMemoryInfo(GetCurrentProcess(), p, m.cb).is_err() {
            return (0, 0);
        }
        (m.PrivateWorkingSetSize, m.PrivateUsage)
    }
}

/// 内容区：与 `ui/content.rs` 同构的七页 stack（`visible_signal` 切显隐）。
///
/// `only` = 只保留这一页（`Some(下标)`）或七页全留（`None`）。
fn build_pages(
    m: &PanelModel,
    store: &StoreState,
    temp: &TempUsageState,
    update: &UpdateState,
    current: usize,
    only: Option<usize>,
) -> Element {
    let keep = |idx: usize| only.map_or(true, |only| only == idx);
    let cur = signal(current);
    let mut stack = Element::stack();
    if keep(nav::NAV_TRAIL) {
        stack = stack.child(
            pages::trail::build_trail_page(m).visible_signal(cur.map(|c| *c == nav::NAV_TRAIL)),
        );
    }
    if keep(nav::NAV_KEY) {
        stack = stack.child(
            pages::key_display::build_key_display_page(m)
                .visible_signal(cur.map(|c| *c == nav::NAV_KEY)),
        );
    }
    if keep(nav::NAV_SCREEN) {
        stack = stack.child(
            pages::screen::build_screen_page(m).visible_signal(cur.map(|c| *c == nav::NAV_SCREEN)),
        );
    }
    if keep(nav::NAV_TOOL) {
        stack = stack.child(
            pages::tool::build_tool_page(m).visible_signal(cur.map(|c| *c == nav::NAV_TOOL)),
        );
    }
    if keep(nav::NAV_LUA) {
        stack = stack.child(
            pages::lua::build_lua_page(m, store.clone(), None)
                .visible_signal(cur.map(|c| *c == nav::NAV_LUA)),
        );
    }
    if keep(nav::NAV_GLOBAL) {
        stack = stack.child(
            pages::global::build_global_page(m, store.clone(), temp.clone(), None)
                .visible_signal(cur.map(|c| *c == nav::NAV_GLOBAL)),
        );
    }
    if keep(nav::NAV_ABOUT) {
        stack = stack.child(
            pages::about::build_about_page(update.clone(), None, store.source.clone())
                .visible_signal(cur.map(|c| *c == nav::NAV_ABOUT)),
        );
    }
    stack.width_match()
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let mode = args.get(1).map(String::as_str).unwrap_or("all");
    let current: usize = args
        .get(2)
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(nav::NAV_TRAIL);

    let cfg = Config::default();
    let model = PanelModel::from_config(&cfg);
    let update = UpdateState::new();
    let store = StoreState::new(0);
    let temp = TempUsageState::new();

    let only = match mode {
        "all" => None,
        "one" => Some(current),
        other => {
            eprintln!("未知模式：{other}（应为 all / one）");
            return;
        }
    };

    let base = snap();
    let el = build_pages(&model, &store, &temp, &update, current, only);
    let mid = snap();
    let mut tree = Tree::new();
    let root = el.build(&mut tree);
    let nodes = count_nodes(&tree, root);
    let after = snap();

    println!(
        "模式 [{mode}] 当前页 {current}（{}）",
        nav::get_page_name(current)
    );
    println!(
        "私有工作集 {:.2} → {:.2} MB（+{:.2}）| 私有提交 {:.2} → {:.2} MB（+{:.2}）",
        base.0 as f64 / MB,
        after.0 as f64 / MB,
        (after.0.saturating_sub(base.0)) as f64 / MB,
        base.1 as f64 / MB,
        after.1 as f64 / MB,
        (after.1.saturating_sub(base.1)) as f64 / MB,
    );
    println!(
        "节点 {nodes} 个（Node = {} B，按节点估 {:.3} MB）| 构建期临时 +{:.3} MB",
        size_of::<Node>(),
        (nodes * size_of::<Node>()) as f64 / MB,
        (mid.1.saturating_sub(base.1)) as f64 / MB,
    );

    std::mem::forget(tree);
}
