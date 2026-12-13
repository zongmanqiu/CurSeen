//! 内容区布局组件。
//!
//! ★ 七页**按需建树**（`visited_pages` 驱动）：没访问过的页**一棵节点都不建**。
//!
//! # 为什么不是"七页同时挂"
//!
//! 早期版本把七页同时挂在 `Element::stack()` 上、用 `visible_signal` 切显隐。控件的选中态、
//! 展开态都挂在模型信号上，切页不会丢状态，但**七页的控件树全都在内存里**——实测这是面板
//! 内存的大头（七页合计 401 个节点、≈0.9MB 私有提交）。
//!
//! 现在改成：**点过哪页才建哪页**，建过的页**留在树上**（滚动位置、搜索词、展开态都还在，
//! 来回切页不丢状态）。省下的是"从没去过的那几页"的节点与控件开销。
//!
//! ★ 关键约束：**访问过的页不许被拆掉**。若改成"只留当前页"，切页会重建子树——
//! 滚动位置归零、商店页的搜索词被清掉（那两样都不在模型信号里）。所以这里用
//! "访问过就保留"，而不是"只留当前页"。

use std::rc::Rc;

use windui::prelude::*;

use super::model::PanelModel;
use super::nav;
use super::pages;
use super::panel;
use crate::core::events::UiMsg;
use crate::ui::temp_usage::TempUsageState;
use crate::update::state::UpdateState;

/// 创建内容区。
///
/// 两页需要"外部世界"：关于页要显示更新进度、要点按钮起后台线程；「高级」卡的「工作文件夹」段
/// 要显示后台统计出来的占用。这些分别由 [`UpdateState`] / [`TempUsageState`]（信号）与
/// [`Sender<UiMsg>`]（发意图）承担——都是**可拥有的值**，因此闭包可以直接捕获，本页也就
/// 不必认识 `Runtime`（依赖倒置，见 [`crate::ui::PanelHost`]）。
///
/// ★ `visited` = 已访问过的页（导航点页时记下，见 [`super::nav::build_nav`]）：每一页的
/// 控件树都由它驱动——没访问过的页不建，访问过的建一次就一直留着。
pub fn build_content(
    current: Signal<usize>,
    visited: Signal<Vec<usize>>,
    m: &PanelModel,
    update: UpdateState,
    host_store: crate::ui::store_state::StoreState,
    temp_usage: TempUsageState,
    sender: Option<Sender<UiMsg>>,
) -> Element {
    // ★ 惰性建树的闭包要 `'static` ⇒ 自己拥有模型。`Rc` 包一份：七页各持一个 `Rc`
    // 克隆（8 字节），而不是七份深拷贝（每份 2.4KB + 堆上几 KB）。
    let model = Rc::new(m.clone());
    let update_c = update.clone();
    let store_c = host_store.clone();
    let temp_c = temp_usage.clone();
    let sender_c = sender.clone();

    // 某页"访问过"→ 数据里放一条 → `host_signal` 建出这一页的控件树；没访问过 → 空 → 不建。
    let seen = |idx: usize, visited: Signal<Vec<usize>>| {
        visited.map(move |v| {
            if v.contains(&idx) {
                vec![1u8]
            } else {
                vec![]
            }
        })
    };

    let trail = {
        let model = model.clone();
        Element::host_signal(seen(nav::NAV_TRAIL, visited), move |_| {
            pages::trail::build_trail_page(&model)
        })
        .visible_signal(current.map(|c| *c == nav::NAV_TRAIL))
    };

    let key_display = {
        let model = model.clone();
        Element::host_signal(seen(nav::NAV_KEY, visited), move |_| {
            pages::key_display::build_key_display_page(&model)
        })
        .visible_signal(current.map(|c| *c == nav::NAV_KEY))
    };

    let screen = {
        let model = model.clone();
        Element::host_signal(seen(nav::NAV_SCREEN, visited), move |_| {
            pages::screen::build_screen_page(&model)
        })
        .visible_signal(current.map(|c| *c == nav::NAV_SCREEN))
    };

    let tool = {
        let model = model.clone();
        Element::host_signal(seen(nav::NAV_TOOL, visited), move |_| {
            // 工具页：便签 / 剪贴板 / 计时器——不对应任何硬件的那一类功能。
            pages::tool::build_tool_page(&model)
        })
        .visible_signal(current.map(|c| *c == nav::NAV_TOOL))
    };

    let lua = {
        let model = model.clone();
        let store = store_c.clone();
        let sender = sender_c.clone();
        Element::host_signal(seen(nav::NAV_LUA, visited), move |_| {
            // 脚本页（原 Lua 页）：**官方资源下载是固定第一张卡**，其下是
            // `assets/lua` 每脚本一张卡。商店卡的清单/安装状态与发意图的通道从这里注入。
            pages::lua::build_lua_page(&model, store.clone(), sender.clone())
        })
        .visible_signal(current.map(|c| *c == nav::NAV_LUA))
    };

    let global = {
        let model = model.clone();
        let store = store_c.clone();
        let temp = temp_c.clone();
        let sender = sender_c.clone();
        Element::host_signal(seen(nav::NAV_GLOBAL, visited), move |_| {
            // 设置页的「工作文件夹」占用统计（后台线程）由这里注入；「高级」卡
            // 还摆着商店/更新共用的下载源下拉（只取 `StoreState::source`）。
            pages::global::build_global_page(&model, store.clone(), temp.clone(), sender.clone())
        })
        .visible_signal(current.map(|c| *c == nav::NAV_GLOBAL))
    };

    let about = {
        let update = update_c.clone();
        let store = store_c.clone();
        let sender = sender_c.clone();
        Element::host_signal(seen(nav::NAV_ABOUT, visited), move |_| {
            // 关于页要更新按钮（检查/下载），它的外部依赖从这里注入；来源灰字与商店卡
            // 读同一个信号（`StoreState::source`），不新增第二份来源状态。
            pages::about::build_about_page(update.clone(), sender.clone(), store.source.clone())
        })
        .visible_signal(current.map(|c| *c == nav::NAV_ABOUT))
    };

    let pages = Element::stack()
        .child(trail)
        .child(key_display)
        .child(screen)
        .child(tool)
        .child(global)
        .child(about)
        .child(lua)
        .width_match()
        .max_width(panel::CONTENT_MAX_W);

    // ★ 内容列限宽并居中（面板可缩放之后才需要的一条）。
    //
    // 实测：卡片本身是 `width_match`，把窗拉到 1400 时**七页的卡片会跟着铺满**——
    // 结果是一条空带：勾选框与标签靠左、展开箭头被顶到最右，中间约 1000px 什么也没有；
    // 只有「关于」页按内容宽排，右边是真空白。两种都不是"宽度变成了内容"。
    // 所以这里给内容列一个上限（`panel::CONTENT_MAX_W`），超出部分作为左右留白居中分掉：
    // 出厂 616 档可用宽 550 < 上限 ⇒ **逐像素等于今天**；再拖宽只是留白变多，
    // 而真正的收益来自纵向（各页都是滚动容器，最大化后一屏能看的卡片多几倍）。
    Element::col().weight(1.0).cross(Align::Center).child(pages)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::config::Config;
    use windui::core::{NodeId, Tree};
    use windui::text::NullTextEngine;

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

    /// ★ 内容区**按页惰性**：没访问过的页**一个节点都不建**；访问过的那一刻才建出来。
    ///
    /// 这条钉的是"省内存"这件事本身——惰性一旦失效（七页照旧全建），节点数会回到
    /// 七页的规模（约 400），而面板内存的大头正是它们。
    #[test]
    fn only_visited_pages_are_built() {
        let cfg = Config::default();
        let model = PanelModel::from_config(&cfg);
        let visited = signal(vec![nav::NAV_TRAIL]);
        let el = build_content(
            signal(nav::NAV_TRAIL),
            visited,
            &model,
            UpdateState::new(),
            crate::ui::store_state::StoreState::new(0),
            TempUsageState::new(),
            None,
        );
        let mut tree = Tree::new();
        let root = el.build(&mut tree);
        tree.root = Some(root);
        tree.layout_root(Size::new(616, 450), &mut NullTextEngine);
        let one_page = count_nodes(&tree, root);
        assert!(one_page > 0, "当前页必须真的有内容");

        // 再访问两页：那两页此刻才建出来，节点数随之变大。
        visited.set(vec![nav::NAV_TRAIL, nav::NAV_KEY, nav::NAV_SCREEN]);
        tree.layout_root(Size::new(616, 450), &mut NullTextEngine);
        let three_pages = count_nodes(&tree, root);
        assert!(
            three_pages > one_page,
            "访问过的页应被建出来：{one_page} → {three_pages}"
        );
    }
}
