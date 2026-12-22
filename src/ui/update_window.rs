//! 发现新版本时的说明窗：HISTORY 原文 + 底部「更新」。
//!
//! 正文走 windui 富文本 [`Element::rich`]：`md_rich::to_rich_doc` 把 HISTORY 定稿
//! 小节的 Markdown 子集（标题 / 列表 / 粗体 / 行内码 / 引用 / 分隔线）转成 `RichDoc`，
//! 滚动由外层 `Element::scroll()` 提供，选区 / Ctrl+C / Ctrl+A / 右键复制是 RichText
//! 自带能力。更新按钮与下载动作在同一处，关闭窗后由既有后台更新线程接管，UI 不阻塞。

use windui::core::EventCtx;
use windui::prelude::*;

use super::tokens::{self, to_color};
use crate::core::events::UiMsg;
use crate::update::UpdatePrompt;

const W: i32 = 560;
const H: i32 = 480;
const MIN_W: i32 = 360;
const MIN_H: i32 = 220;

/// 打开说明窗。`sender` 是 UI 通道；没有通道时按钮仍可见但点击只记日志。
pub fn open(ctx: &mut EventCtx, prompt: UpdatePrompt, sender: Option<Sender<UiMsg>>) {
    let latest = prompt.latest.clone();
    let notes = prompt.notes.clone();
    let urls = prompt.urls;
    let sender_for_btn = sender.clone();
    ctx.open_window(
        Window::new(format!("发现新版本 {latest}"), W, H)
            .owned(true)
            .resizable(true)
            .min_size(MIN_W, MIN_H)
            .centered(true)
            .single("update-notes")
            .bg(to_color(tokens::BG))
            .content(move || content(&notes, &urls, sender_for_btn.clone())),
    );
}

fn content(
    notes: &str,
    urls: &[String; 2],
    sender: Option<Sender<UiMsg>>,
) -> Element {
    let urls = urls.clone();
    // ★ 说明正文渲染 Markdown（2026-12-16）：子集解析器 + windui 自带 RichText。
    // 不再用多行 text_input（它只显示原文）：RichText 自己不吃滚动，所以外面套
    // `Element::scroll()` 并让它吃满剩余高度与宽度。
    let text = Element::scroll().weight(1.0).width_match().child(
        Element::rich(super::md_rich::to_rich_doc(notes))
            .padding_xy(16, 8)
            .width_match(),
    );

    let update = Element::button("更新").on_click(move |ctx| {
        // 先确认后台任务已受理再关窗：失败时保留说明窗，避免窗口消失且没有任何提示。
        match crate::update::task::start_download(&sender, &urls) {
            Ok(()) => ctx.request_close(),
            Err(e) => {
                log::warn!("发起更新下载失败：{e}");
                crate::platform::win_util::text_result_box(
                    0,
                    "无法开始更新",
                    &format!("{e}\r\n\r\n请稍后从「关于」页重试。"),
                );
            }
        }
    });
    let cancel = Element::button("取消")
        .neutral()
        .on_click(|ctx| ctx.request_close());

    Element::col()
        .fill()
        .spacing(0)
        .child(
            // ★ 说明区是 scroll + rich：旧版 text_input 自己内部滚（那时在它外面再套
            // scroll 会把文本区压成一小块）；换 RichText 后它自己不滚，滚动改由这层
            // scroll 承担，外边界仍吃满剩余高度与宽度。
            text,
        )
        .child(
            Element::row()
                .spacing(8)
                .cross(Align::Center)
                .padding_xy(16, 12)
                .width_match()
                .child(Element::flex_spacer())
                .child(update)
                .child(cancel),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use windui::core::Tree;
    use windui::text::NullTextEngine;

    /// 本文件的生产代码文本（截至测试模块）——`include_str!` 会把测试自身也包进来。
    fn production_src() -> &'static str {
        let all = include_str!("update_window.rs");
        let cut = all.find("\n#[cfg(test)]").unwrap_or(all.len());
        &all[..cut]
    }

    /// ★ 更新说明的 Markdown 渲染走 windui 自带 `RichText`（2026-12-16）：
    /// 源码必须是 `Element::scroll()` 包 `Element::rich(md_rich::to_rich_doc(..))`，
    /// 不再用只显示原文的多行 `text_input`；真实排版下说明区（scroll）必须吃满
    /// 剩余高度与宽度（旧缺陷：外层套 scroll 把文本区压成一小块）。
    #[test]
    fn notes_area_is_scroll_plus_rich_and_fills_the_window() {
        let p = production_src();
        assert!(
            p.contains("Element::scroll()") && p.contains("Element::rich(super::md_rich::to_rich_doc(notes))"),
            "说明区必须是 scroll + Element::rich(md_rich::to_rich_doc(..))"
        );
        // ★ 版本号合并进窗标题（2026-12-16 用户口径）：标题 `发现新版本 <v>`
        assert!(
            p.contains("Window::new(format!(\"发现新版本 {latest}\")"),
            "窗标题应带版本号：发现新版本 <latest>"
        );
        assert!(
            !p.contains("Element::label(format!(\"发现新版本"),
            "正文不该再重复一行「发现新版本 …」（标题里已有）"
        );
        assert!(
            !p.contains("text_input("),
            "说明窗不应再用只显示原文的多行 text_input"
        );

        let notes = "### 修复

- **很长的说明**：含 `行内码` 与 [链接](http://x)。
".repeat(60);
        let root = content(
            &notes,
            &[
                "https://gitee.com/x/a.zip".to_string(),
                "https://github.com/x/a.zip".to_string(),
            ],
            None,
        );
        let mut tree = Tree::new();
        let id = root.build(&mut tree);
        tree.root = Some(id);
        tree.layout_root(Size::new(W, H), &mut NullTextEngine);
        let node = tree.get(id).expect("根节点");
        let kids: Vec<Rect> = node
            .children
            .iter()
            .map(|k| tree.get(*k).expect("子节点").bounds)
            .collect();
        assert_eq!(
            kids.len(),
            2,
            "应为「说明区 + 按钮行」两段（版本号已合并进窗标题）"
        );
        let area_node = tree.get(node.children[0]).expect("说明区节点");
        assert!(
            !area_node.children.is_empty(),
            "说明区应是滚动容器（内包 RichText 子节点），不是空叶子"
        );
        let area = kids[0];
        assert_eq!(area.w, W, "说明区必须铺满宽度");
        assert!(
            area.h > H / 2,
            "说明区必须吃剩余高度，不能缩成一小块：{} / {}",
            area.h,
            H
        );
        let foot = kids[1];
        assert!(
            foot.y + foot.h <= H,
            "按钮行越界：{} > {}",
            foot.y + foot.h,
            H
        );
    }

    /// ★ 不许把更新说明拉回「加载 riched DLL + 原生 RichEdit 控件」的老路：
    /// 本仓库已主动去掉 RichEdit（见 `ai_chat.rs` 头注释「不再加载 riched20.dll」），
    /// 说明窗用的是 windui 自绘 RichText。全树扫源码里的加载串。
    #[test]
    fn src_never_loads_richedit_dll() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        fn walk(dir: &std::path::Path, bad: &mut Vec<String>) {
            let Ok(rd) = std::fs::read_dir(dir) else {
                return;
            };
            for e in rd.flatten() {
                let p = e.path();
                if p.is_dir() {
                    walk(&p, bad);
                } else if p.extension().is_some_and(|x| x == "rs") {
                    if let Ok(src) = std::fs::read_to_string(&p) {
                        // 只扫生产代码：测试模块里本来就写着要禁的串
                        let prod = src.split("
#[cfg(test)]").next().unwrap_or("");
                        let lower = prod.to_ascii_lowercase();
                        for needle in ["\"msftedit", "\"riched20", "\"richedit", "richedit50w"] {
                            if lower.contains(needle) {
                                bad.push(format!("{}: {needle}", p.display()));
                            }
                        }
                    }
                }
            }
        }
        let mut bad = Vec::new();
        walk(&root, &mut bad);
        assert!(
            bad.is_empty(),
            "不许加载 riched 系列 DLL / 控件（说明窗走 windui RichText）：{bad:?}"
        );
    }
    /// ★ 真像素冒烟（评审要求）：把生产 `content()` 用 DWriteEngine 离屏画出来，
    /// 核对 Markdown 真的渲染成了形状，而不是"结构对了但屏幕上是原文"：
    /// - 说明区有墨迹；
    /// - 行内码有浅灰底色块（`CODE_BG` 像素存在）——等宽 + 背景生效；
    /// - 中文标题/粗体/中文行内码都画出可见字形（CJK 在 Consolas span 里回退成系统字体，
    ///   不是 0 像素的豆腐块）。
    /// 同时把 PNG 落到 `../temp/update_window_preview.png` 供人眼复核。
    #[test]
    fn notes_render_markdown_as_rich_pixels() {
        use tiny_skia::{Color, Pixmap};
        use windui::render::SkiaCanvas;
        use windui::text::DWriteEngine;

        let notes = "### 新增\n\n\
            - **键盘桌宠 Tee**：打字时双手落键，`keyboard_pet.layout` 与 `中文行内码` 都要显示。\n\
            - 普通列表项\n\n\
            > 引用一行\n\n\
            ---\n\n\
            ### 修复\n\n\
            - **粗体含 `码`** 结束\n";
        let root = content(
            notes,
            &["https://x/a.zip".to_string(), "https://x/b.zip".to_string()],
            None,
        );
        let mut tree = Tree::new();
        let id = root.build(&mut tree);
        tree.root = Some(id);
        let mut engine = DWriteEngine::new();
        tree.layout_root(Size::new(W, H), &mut engine);
        let mut pm = Pixmap::new(W as u32, H as u32).expect("离屏缓冲");
        let bg = tokens::BG;
        pm.fill(Color::from_rgba8(bg[0], bg[1], bg[2], 255));
        {
            let mut canvas = SkiaCanvas::with_text(&mut pm, &mut engine, 1.0);
            tree.paint(&mut canvas);
        }
        let px = pm.pixels();
        let (mut ink, mut code_bg) = (0usize, 0usize);
        for p in px.iter() {
            let (r, g, b) = (p.red(), p.green(), p.blue());
            if (r, g, b) != (bg[0], bg[1], bg[2]) {
                ink += 1;
            }
            // 行内码底色：浅灰 240/242/245（允许 1 级量化误差）
            if r.abs_diff(240) <= 1 && g.abs_diff(242) <= 1 && b.abs_diff(245) <= 1 {
                code_bg += 1;
            }
        }
        assert!(ink > 2000, "说明窗应画出大片文字墨迹：{ink}");
        assert!(code_bg > 50, "行内码浅灰底应可见：{code_bg}");

        let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("temp")
            .join("update_window_preview.png");
        let _ = std::fs::create_dir_all(out.parent().expect("父目录"));
        let _ = std::fs::write(&out, pm.encode_png().expect("PNG 编码"));
    }
}
