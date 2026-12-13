//! 面板**每页控件树**的内存归因探针：把「七页控件树 ≈6MB」拆到页。
//!
//! # 为什么要它
//!
//! [`panel_cost_probe`] 测出：面板开着时私有提交比关掉多 ≈7.4MB，其中 windui 两块整窗
//! 缓冲 ≈2.1MB（补丁 104 后 ≈1.1MB），**剩下的 ≈6MB 属于七页控件树**——但那 6MB 到底
//! 花在哪儿，一直只有"平均每页 1.0MB"这种**除法**，没有归因。
//!
//! ★ 归属不同，修法完全不同：
//!
//! · 若大头是 **arena 里的节点**（`Tree::slots`，每节点一个 `Node`）→ 节点数是杠杆，
//!   而「只建当前页」能砍掉 6/7；节点本身瘦不瘦是另一条路。
//! · 若大头是**控件自己的堆分配**（图片、字体、下拉项）→ 惰性建页省不掉，得逐控件找。
//! · 若大头是**文本排版缓存**（DWrite 字形）→ 只能收字号，那会动清晰度，先不做。
//!
//! **没归因就动手 = 拿猜测当方案**，所以先有它。
//!
//! # 测法（**每页一个进程**，逐段相减）
//!
//! ① 基线：只把依赖备好（`PanelModel` / `UpdateState` / `StoreState` / `TempUsageState`）。
//! ② 构建该页的 **Element 构建树**（还没进窗口）→ 这一段的私有提交增量。
//! ③ 再把同一棵 Element 树 **build 进 `Tree`**（这才是面板真正长住的东西）→ 增量。
//!
//! ★ **为什么一页一个进程**：Windows 堆按段（segment）提交，一次申请会**整段**提交，
//! 于是"逐页相减"会看到一堆 0.000MB 与一个突兀的 0.7MB——那是分配器的块状行为，
//! 不是这一页花了 0.7MB。**每页单独起进程**后基线与终点都在同一块新鲜堆上，
//! 差值才是这一页的真身。
//!
//! ② 与 ③ 的差 = 「构建期临时物」与「长住节点」的分界；同时给出每页**节点数**，
//! 便于和 `size_of::<Node>()` 对账：若 节点数 × Node 大小 ≈ 实测增量，则这块就是节点开销。
//!
//! # 跑法
//!
//! ```text
//! cargo run --release --example panel_page_cost_probe            # 七页依次测（同一进程，仅供节点数对账）
//! cargo run --release --example panel_page_cost_probe -- 鼠标     # 单页独立进程（内存口径以此为准）
//! ```
//!
//! ⚠️ 必须在 crate 根目录跑：资源目录按「exe 目录 → CWD」解析（CWD 不对 → 脚本页读不到
//! `assets/lua`，测出来的脚本页会比真实的小）。
use std::mem::size_of;

use curseen_ui::core::config::Config;
use curseen_ui::ui::model::PanelModel;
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

/// 面板窗口的客户区尺寸（物理像素）——软件后端两块整窗缓冲就按它算。
///
/// 找不到面板（还没开 / 已关）时返回 `None`。
fn snap() -> (usize, usize) {
    unsafe {
        let mut m = PROCESS_MEMORY_COUNTERS_EX2 {
            // ★ `cb` 就是版本号：填 EX2 的大小，系统才会填 `PrivateWorkingSetSize`。
            cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32,
            ..Default::default()
        };
        // 形参类型是 EX（收窄版），EX2 的指针按它传即可——版本由上面的 `cb` 表达。
        let p = (&mut m as *mut PROCESS_MEMORY_COUNTERS_EX2).cast::<PROCESS_MEMORY_COUNTERS>();
        if GetProcessMemoryInfo(GetCurrentProcess(), p, m.cb).is_err() {
            return (0, 0);
        }
        (m.PrivateWorkingSetSize, m.PrivateUsage)
    }
}

/// 一页的构建闭包：签名统一，才能列表化。
type PageFn = Box<dyn Fn(&PanelModel, &StoreState, &TempUsageState, &UpdateState) -> Element>;

/// 七页的定义表（名字 = 侧边栏标签）。
fn page_table() -> Vec<(&'static str, PageFn)> {
    vec![
        (
            "鼠标",
            Box::new(|m: &PanelModel, _: &StoreState, _: &TempUsageState, _: &UpdateState| {
                pages::trail::build_trail_page(m)
            }),
        ),
        (
            "键盘",
            Box::new(|m: &PanelModel, _: &StoreState, _: &TempUsageState, _: &UpdateState| {
                pages::key_display::build_key_display_page(m)
            }),
        ),
        (
            "屏幕",
            Box::new(|m: &PanelModel, _: &StoreState, _: &TempUsageState, _: &UpdateState| {
                pages::screen::build_screen_page(m)
            }),
        ),
        (
            "工具",
            Box::new(|m: &PanelModel, _: &StoreState, _: &TempUsageState, _: &UpdateState| {
                pages::tool::build_tool_page(m)
            }),
        ),
        (
            "脚本",
            Box::new(
                |m: &PanelModel, s: &StoreState, _: &TempUsageState, _: &UpdateState| {
                    pages::lua::build_lua_page(m, s.clone(), None)
                },
            ),
        ),
        (
            "设置",
            Box::new(
                |m: &PanelModel, s: &StoreState, t: &TempUsageState, _: &UpdateState| {
                    pages::global::build_global_page(m, s.clone(), t.clone(), None)
                },
            ),
        ),
        (
            "关于",
            Box::new(
                |m: &PanelModel, s: &StoreState, _: &TempUsageState, u: &UpdateState| {
                    let _ = m;
                    pages::about::build_about_page(u.clone(), None, s.source.clone())
                },
            ),
        ),
    ]
}

fn main() {
    println!(
        "size_of::<Element>() = {} B | size_of::<Node>() = {} B",
        size_of::<Element>(),
        size_of::<Node>()
    );

    let cfg = Config::default();
    let model = PanelModel::from_config(&cfg);
    let update = UpdateState::new();
    let store = StoreState::new(0);
    let temp = TempUsageState::new();

    // ── 模型快照的成本（惰性闭包要用 'static 的模型） ────────────────────
    //
    // ★ 惰性建卡正文时，闭包必须是 'static ⇒ 只能**拥有**一份模型。克隆成本决定这条路
    // 值不值得：若每张卡的克隆都要几十 KB，48~61 张加起来就吃掉大半收益。
    let before_clone = snap();
    let mut clones: Vec<PanelModel> = Vec::with_capacity(61);
    for _ in 0..61 {
        clones.push(model.clone());
    }
    let after_clone = snap();
    println!(
        "模型快照：size_of::<PanelModel>() = {} B | 61 份克隆 = {:+.3} MB（每份 {:+.1} KB）",
        size_of::<PanelModel>(),
        (after_clone.1.saturating_sub(before_clone.1)) as f64 / MB,
        (after_clone.1.saturating_sub(before_clone.1)) as f64 / 1024.0 / 61.0
    );
    std::mem::forget(clones);

    let table = page_table();
    // 单页模式：命令行给页名（或下标）。内存口径只以单页模式为准。
    let only = std::env::args().nth(1);

    let base = snap();
    println!(
        "基线：私有工作集 {:.2} MB | 私有提交 {:.2} MB",
        base.0 as f64 / MB,
        base.1 as f64 / MB
    );

    let mut total_delta = 0usize;
    let mut total_nodes = 0usize;

    for (name, build) in &table {
        if let Some(want) = &only {
            let matches = want == name
                || want.parse::<usize>().ok() == table.iter().position(|(n, _)| n == name);
            if !matches {
                continue;
            }
        }
        let before = snap();
        let el = build(&model, &store, &temp, &update);
        let mid = snap();
        let mut tree = Tree::new();
        let root = el.build(&mut tree);
        let nodes = count_nodes(&tree, root);
        let after = snap();
        let elem_delta = mid.1.saturating_sub(before.1);
        let tree_delta = after.1.saturating_sub(mid.1);
        total_delta += after.1.saturating_sub(before.1);
        total_nodes += nodes;
        println!(
            "[{name}] 元素树 +{:.3} MB | 长住树 +{:.3} MB | 合计 +{:.3} MB | 节点 {} 个（按 Node 大小估 {:.3} MB）",
            elem_delta as f64 / MB,
            tree_delta as f64 / MB,
            (after.1.saturating_sub(before.1)) as f64 / MB,
            nodes,
            (nodes * size_of::<Node>()) as f64 / MB
        );
        println!(
            "    私有工作集 {:.2} → {:.2} MB（+{:.2}）",
            before.0 as f64 / MB,
            after.0 as f64 / MB,
            (after.0.saturating_sub(before.0)) as f64 / MB
        );
        std::mem::forget(tree);

        // ── 第二遍：同一页再建一次（第一棵子树不释放）────────────────────
        //
        // ★ 为什么要第二遍：第一遍的增量里混着**进程级一次性初始化**（字体引擎、
        // 解码器注册表等），那部分与"这一页有多大"无关。第二遍在**已占住**第一份
        // 内存的前提下重建同一页，增量才是这一页的**纯自身成本**；两遍之差 = 一次性
        // 初始化（页面无关，不该记在某一页头上）。
        let before2 = snap();
        let el2 = build(&model, &store, &temp, &update);
        let mid2 = snap();
        let mut tree2 = Tree::new();
        let _ = el2.build(&mut tree2);
        let after2 = snap();
        println!(
            "    [第二遍] 元素树 +{:.3} MB | 长住树 +{:.3} MB | 纯自身成本 +{:.3} MB",
            mid2.1.saturating_sub(before2.1) as f64 / MB,
            after2.1.saturating_sub(mid2.1) as f64 / MB,
            after2.1.saturating_sub(before2.1) as f64 / MB
        );
        std::mem::forget(tree2);
    }

    println!(
        "本页合计：私有提交 +{:.3} MB | 节点 {} 个",
        total_delta as f64 / MB,
        total_nodes
    );
}
