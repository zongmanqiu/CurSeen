//! 键盘页。
//!
//! 三张**功能父卡**（用户拍板顺序：击键音效提到虚拟键盘之前 —— 音效是
//! "按下去有什么反馈"、与击键回显同族，虚拟键盘是另一件东西，放最后）：
//!
//! ```text
//! [✓] 击键回显 [✓] 击键音效 [✓] 虚拟键盘 [方案 ▾]
//! ├ 位置方位+偏移 ├ 音效下拉 + 音量 ├ 工具布局器 / 皮肤 / DDNet
//! ├ 显示鼠标键+尺寸等 └ 脚本声明的参数行 ├ 直播捕获
//! └ 颜色四个色块 ├ 基础（风格/位置/窗口）
//! └ 风格分组卡（整体 / 每个 role，动态）
//! ```
//!
//! # 命名规则
//!
//! **子卡名 = 一个用户能自己回答的问题**，彼此不重叠：位置（在哪儿）/ 显示（显示什么、
//! 多大、多久）/ 颜色（什么颜色）。卡名一律不带"设置"后缀 —— 整页都是设置，后缀不承载
//! 信息。旧名「位置设置 / 外观设置 / 颜色设置 / 显示内容」已按此规则重构；旧「交互」
//! 子卡名不再使用——鼠标怎么对待它（穿透）现居「风格/位置/窗口」卡内。
//!
//! # 虚拟键盘：风格文件决定分组
//!
//! 固定子卡三张：「工具」（**无开关**，键盘布局、DDNet 资源两个入口）、「直播捕获」与
//! 「风格/位置/窗口」（风格选择 / 位置 / 偏移 / 穿透 + 缩放等全局项）——顺序即此
//! （用户拍板：工具入口与捕获在前，全局参数在后）。
//! 其余卡片由**所选风格的 `roles` 动态生成**：一个角色组一张卡，卡片里只出现该组
//! 显式声明过的字段；没声明的角色/字段不进面板，只继承父角色或 `tokens`。
//! 因此风格作者加一个角色不会改程序，也不会把每套布局的十几个叶子角色倒进面板。
//!
//! 分组卡的展开态不落盘：换风格即重建整组卡片，默认收起。
//!
//! # 开关架构（2.0）
//!
//! 每个功能的唯一开关在其**父卡标题行**上（→ `key_display.enabled` /
//! `virtual_keyboard.enabled`）；子卡是同一功能的参数面，不重复绑开关。

use windui::prelude::*;

use crate::ui::card::{self, FeatureCard};
use crate::ui::model::{self, PanelModel, VkControlItem, VkControlSignal, VkSchemeControls};

use super::trail::build_param_cell;
use crate::ui::tokens::{self, to_color};

// 数值滑块行已收拢进 `card::slider_row`（为「滑条 + 数值框」
// 三件套唯一正本：全软件所有数值条同一样式）。

/// 生成一个控件列表的行（全局卡的一组，或某个风格分组卡的一组）。
///
/// 行序由 `controls_of` 给；页面不在本地重排。切布局 / 切风格时由 `host_signal`
/// 换整张表，`visible_when` 只负责把当前方案的这一份留在屏上。
fn control_rows(
    items: &[VkControlItem],
    layout: Signal<usize>,
    index: usize,
    col1_w: i32,
    label_indent: i32,
) -> Element {
    // ★ 用户拍板：控件显隐**只由风格定义**，不再跟着"当前选了哪张皮肤图"变。
    // 风格声明了皮肤字段 → 四行切边就恒定在卡上（哪怕选了「无（矢量绘制）」）；
    // 没声明的风格 → controls_of 根本不生成这些行。UI 层不做二次隐藏，免得
    // "选个图就消失"让用户以为设置丢了（一个 style 就该定好它的卡片和选项）。
    let mut col = Element::col();
    for it in items {
        // ★ 统一 UI：控件形状全部走 `card` 正本函数（slider_row 三件套
        // / color_row 取色器 / checkbox），与鼠标页逐字节同款。
        let row = match &it.sig {
            VkControlSignal::Range(sig, text) => {
                let (min, max, decimals) = match it.def.kind {
                    crate::modules::virtual_keyboard::vk_config::ControlKind::Range {
                        min,
                        max,
                        decimals,
                        ..
                    } => (min, max, decimals),
                    _ => continue,
                };
                card::slider_row_with_indent(
                    &it.def.label,
                    *sig,
                    *text,
                    min,
                    max,
                    decimals,
                    col1_w,
                    label_indent,
                )
            }
            VkControlSignal::Color(sig) => {
                card::color_row_with_indent(&it.def.label, *sig, col1_w, label_indent)
            }
            VkControlSignal::Bool(sig) => card::option_row_with_indent(
                &it.def.label,
                Element::checkbox("", *sig),
                col1_w,
                label_indent,
            ),
            VkControlSignal::Choice(sig, options) => card::choice_row_with_indent(
                &it.def.label,
                options.clone(),
                *sig,
                col1_w,
                label_indent,
            ),
        };
        col = col.child(row.visible_when(move || layout.get() == index));
    }
    col
}

/// 风格生成的分组卡：每个声明的 role 组一张，默认收起。
pub fn build_key_display_page(m: &PanelModel) -> Element {
    // 展开态来自模型（落盘 + 各卡独立），id 见 `core::config::CARD_IDS`。
    let kd_expanded = m.expand("key_display");
    let kd_pos_expanded = m.expand("key_display.pos");
    let kd_display_expanded = m.expand("key_display.display");
    let kd_color_expanded = m.expand("key_display.color");

    // 列1宽度：全项目唯一常量（第六定案），所有页面同一条对齐线；
    // 分组卡的行标签是方案声明出来的，长短全看 JSON，不再按页计算列宽。
    let col1_w = card::COL1_W;

    let mut content = Element::col();




    // ── 击键回显（父卡：开关 + 模式下拉在标题行；下面三张子卡）──
    //
    // ★ 用户口径：把「显示」子卡里的**模式**下拉搬到标题栏 —— 它是本功能的
    // 功能级选择器（显示哪些键），与「虚拟键盘」标题栏的"方案"下拉同层级、同位置；
    // 沉在两层子卡里要展开两次才能改，也不该跟尺寸类参数混在一张卡。
    // 方位下拉仍留在「位置」子卡（它是位置参数，本卡与「虚拟键盘」的两张「位置」子卡
    // 因此严格同形）。`key_display.pos` 与全部卡片一样出厂收起（口径）。
    let (kd_title, kd_body, kd_exp) = FeatureCard::new("击键回显", kd_expanded)
        .switch(m.enabled_key)
        .title_dropdown(
            model::DISPLAY_MODES_LABELS
                .iter()
                .map(|s| s.to_string())
                .collect(),
            m.display_mode,
        )
        .body_fn({
            let mm = m.clone();
            move || {
                let m = &mm;

                            let mut col = Element::col();
                            // ── 位置（子卡：方位下拉 + 四向偏移，与虚拟键盘的「位置」同形）──
                            let (sub_title, sub_body, sub_exp) = FeatureCard::new("位置", kd_pos_expanded)
                                .body(
                                    Element::col()
                                        .child(card::choice_row(
                                            "位置",
                                            model::PLACEMENTS_LABELS
                                                .iter()
                                                .map(|s| s.to_string())
                                                .collect(),
                                            m.placement,
                                            col1_w,
                                        ))
                                        // ☆ 与画中画放大同型：两根偏移（屏幕百分比 0–50）。
                                        // 方位已决定贴哪条边，四根里有两根永远无效；
                                        // 运行时把两根信号映射到方位选中的那两根字段上。
                                        .child(card::slider_row(
                                            "水平偏移",
                                            m.offset_left,
                                            m.offset_left_text,
                                            0.0,
                                            50.0,
                                            0,
                                            col1_w,
                                        ))
                                        .child(card::slider_row(
                                            "垂直偏移",
                                            m.offset_bottom,
                                            m.offset_bottom_text,
                                            0.0,
                                            50.0,
                                            0,
                                            col1_w,
                                        )),
                                )
                                .build_title_row(col1_w, 0);
                            col = col
                                .child(sub_title)
                                .child(sub_body.visible_when(move || sub_exp.get()));
                            // ── 显示（子卡：弹窗尺寸 / 不透明度 / 淡出 / 合并 / 字号）──
                            //
                            // 由旧「显示内容」+ 旧「外观设置」合并而来（后者名叫"外观"却装着淡出延迟、
                            // 合并间隔与字号，名不副实），合并后这张卡回答的是同一个问题 ——
                            // "多大、多透明、留多久"。
                            //
                            // ★ 原来的「模式」下拉已搬到**父卡标题栏**（与「虚拟键盘」的方案
                            // 下拉同位置、同形式）。它是这份功能的**功能级选择器**（显示哪些键），
                            // 跟"位置 / 显示 / 颜色"三张子卡不是一个层级；沉在子卡里既要点开两层才看得见，
                            // 又让本卡的第一行（模式）与第二行（尺寸类参数）语义不同类。
                            let (sub_title, sub_body, sub_exp) = FeatureCard::new("显示", kd_display_expanded)
                                .body(
                                    Element::col()
                                        // ★ 旧「鼠标按键」开关已删（用户口径）：显示模式
                                        // 下拉的「排除鼠标」已覆盖这个意图，两处开关会互相打架。
                                        .child(card::slider_row(
                                            "弹窗宽度",
                                            m.popup_width,
                                            m.popup_width_text,
                                            5.0,
                                            50.0,
                                            0,
                                            col1_w,
                                        ))
                                        .child(card::slider_row(
                                            "不透明度",
                                            m.key_opacity,
                                            m.key_opacity_text,
                                            0.05,
                                            1.0,
                                            2,
                                            col1_w,
                                        ))
                                        .child(card::slider_row(
                                            "淡出延迟",
                                            m.fade_delay,
                                            m.fade_delay_text,
                                            1.0,
                                            30.0,
                                            0,
                                            col1_w,
                                        ))
                                        .child(card::slider_row(
                                            "合并间隔",
                                            m.merge_interval,
                                            m.merge_interval_text,
                                            0.5,
                                            10.0,
                                            1,
                                            col1_w,
                                        ))
                                        .child(card::slider_row(
                                            "字号",
                                            m.font_size,
                                            m.font_size_text,
                                            8.0,
                                            72.0,
                                            0,
                                            col1_w,
                                        )),
                                )
                                .build_title_row(col1_w, 0);
                            col = col
                                .child(sub_title)
                                .child(sub_body.visible_when(move || sub_exp.get()));
                            // ── 颜色（子卡：四个应用固定色）──
                            let (sub_title, sub_body, sub_exp) = FeatureCard::new("颜色", kd_color_expanded)
                                .body(
                                    Element::col()
                                        .child(card::color_row("字体色", m.color_font, col1_w))
                                        .child(card::color_row("功能键色", m.color_fun, col1_w))
                                        .child(card::color_row("符号色", m.color_symbol, col1_w))
                                        .child(card::color_row("背景色", m.color_bg, col1_w)),
                                )
                                .build_title_row(col1_w, 0);
                            col = col
                                .child(sub_title)
                                .child(sub_body.visible_when(move || sub_exp.get()));
                            col
        
        }
        })
        .build_title_row(col1_w, card::INDENT_CARD);
    content = content
        .child(kd_title)
        .child(kd_body.visible_when(move || kd_exp.get()));

    // ── 击键音效（模仿鼠标页「拖尾效果」的卡：开关 + 标题行脚本下拉）──
    // 脚本下拉列 `assets/lua` 里 `role="keysound"` 的脚本（面板每次打开重扫目录，
    // 丢新脚本即可选到）。★ 改版：音源统一为脚本参数里的 `file` 浏览
    // 按钮，浏览即引用：程序目录内记便携相对路径，外部记绝对路径，无中转目录），
    // 原「音效文件夹」「音效文件」两行已删——统一音效挑一个音、分类音效五类各挑
    // 一个，都在各自脚本的参数区完成。
    let ksound_expanded = m.expand("key_sound");
    let ksound_catalog = m.ksound_catalog.clone();
    let ksound_script = m.ksound_script;
    let (ks_title, ks_body, ks_exp) = FeatureCard::new("击键音效", ksound_expanded)
        .switch(m.ksound_enabled)
        .title_dropdown_signal(ksound_catalog.names, ksound_script)
        .body_fn({
            let mm = m.clone();
            move || {
                let m = &mm;
                Element::col()
                    .child(card::slider_row(
                        "音量",
                        m.ksound_volume,
                        m.ksound_volume_text,
                        0.0,
                        100.0,
                        0,
                        col1_w,
                    ))
                    // ★ 脚本参数段（对齐拖尾机制）：下面的选项行来自**当前脚本
                    // schema() 的声明**——`file` 参数渲染成「标签 + 浏览按钮 + 文件名」，
                    // 选不同脚本显示不同选项。改参数只存进该脚本自己的配置段，切换脚本、
                    // 重启都不丢。
                    .child({
                        // Signal 是 Copy：闭包捕副本，别在 move 闭包里通过 `m` 访问（引用会逃逸）。
                        let hk_cap = m.script_hotkey_cap;
                        Element::host_signal(m.ksound_params, move |c| {
                            build_param_cell(c, hk_cap, col1_w)
                        })
                    })
        }
        })
        .build_title_row(col1_w, card::INDENT_CARD);
    content = content
        .child(ks_title)
        .child(ks_body.visible_when(move || ks_exp.get()));


    // ── 统一「虚拟键盘」父卡：总开关 + 类型下拉；下面全部共用同一份设置且常显 ──
    let keyboard_expanded = m.expand("keyboard");
    let (tools_title, tools_body, tools_exp) = build_tools_subcard(m, col1_w);
    let (live_title, live_body, live_exp) =
        build_live_capture_subcard(m, col1_w, m.expand("keyboard.live"));
    let (layout_title, layout_body, layout_exp) = build_keyboard_layout_subcard(m, col1_w);
    let (place_title, place_body, place_exp) = build_keyboard_place_subcard(m, col1_w);
    let (view_title, view_body, view_exp) = build_keyboard_view_subcard(m, col1_w);
    let (style_title, style_body, style_exp) = build_style_subcard(m, col1_w);
    let (pet_title, pet_body, pet_exp) = build_keyboard_pet_subcard(m, col1_w);
    let (kb_title, kb_body, kb_exp) = FeatureCard::new("虚拟键盘", keyboard_expanded)
        .switch(m.vk_enabled)
        .title_dropdown(
            vec!["仅键盘".to_string(), "键盘 + Tee 桌宠".to_string()],
            m.keyboard_kind,
        )
        .body(
            Element::col()
                .child(tools_title)
                .child(tools_body.visible_when(move || tools_exp.get()))
                .child(live_title)
                .child(live_body.visible_when(move || live_exp.get()))
                .child(layout_title)
                .child(layout_body.visible_when(move || layout_exp.get()))
                .child(style_title)
                .child(style_body.visible_when(move || style_exp.get()))
                .child(place_title)
                .child(place_body.visible_when(move || place_exp.get()))
                .child(view_title)
                .child(view_body.visible_when(move || view_exp.get()))
                .child(pet_title)
                .child(pet_body.visible_when(move || pet_exp.get())),
        )
        .build_title_row(col1_w, card::INDENT_CARD);
    content = content
        .child(kb_title)
        .child(kb_body.visible_when(move || kb_exp.get()));

    Element::scroll().child(content.padding(16))
}

/// 直播捕获的四行参数（按目标读对应的信号组；两路设置互不干扰）。
fn live_capture_rows(m: &PanelModel, col1_w: i32) -> Element {
    let live_mode = m.live_mode;
    let live_bg = m.live_bg;
    let live_out_size = m.live_out_size;
    let copy_url = m.live_url;
    let copy_btn = Element::button("复制地址").on_click(move |ctx| {
        let url = copy_url.get();
        crate::platform::clipboard_history::copy_text(&url);
        let ok = crate::platform::clipboard::get_text().as_deref() == Some(url.as_str());
        if ok {
            ctx.toast_ok("地址已复制，粘贴到直播软件的「浏览器源」即可");
        } else {
            ctx.toast_err("复制失败：剪贴板被占用，请重试");
        }
    });
    Element::col()
        .child(card::choice_row(
            "画面来源",
            vec![
                "桌面".to_string(),
                "独立窗口".to_string(),
                "浏览器源".to_string(),
            ],
            live_mode,
            col1_w,
        ))
        .child(card::option_row(
            "抠图底色",
            Element::color_picker_opts(live_bg, ColorPickerOpts::default().alpha(false)),
            col1_w,
        ))
        .child(card::option_row("浏览器源地址", copy_btn, col1_w))
        .child(card::option_row(
            "来源尺寸",
            Element::label_signal(live_out_size)
                .font_size(tokens::FONT_MD)
                .fg(to_color(tokens::TEXT)),
            col1_w,
        ))
}

/// 直播捕获子卡（统一一张）：顶部「捕获对象」选择当前编辑哪一路设置
/// （虚拟键盘 / 键盘桌宠），两路 `config.live` / `config.pet_live` 各自独立保留。
fn build_live_capture_subcard(
    m: &PanelModel,
    col1_w: i32,
    expanded: Signal<bool>,
) -> (Element, Element, Signal<bool>) {
    FeatureCard::new("直播捕获", expanded)
        .body(live_capture_rows(m, col1_w))
        .build_title_row(col1_w, 0)
}

/// 「整体」组卡的附加行：显示桌布 + 桌布颜色（两路键盘共用同一份配置/渲染）。
struct PetOverallExtras {
    deskmat: Signal<Color>,
    deskmat_on: Signal<bool>,
}

/// 挂进「键盘风格」父卡的分组卡**标题**缩进一级（卡片 + 选项名缩进以体现从属）；
/// 正文行不整体平移，只把标签名内缩 `INDENT_CARD`，滑条/输入框/取色器仍与普通卡片
/// 的控件列对齐。
fn nested_group_card(el: Element) -> Element {
    Element::row()
        .child(Element::leaf().width(card::INDENT_CARD))
        .child(el.weight(1.0))
}

fn group_cards(
    sc: &VkSchemeControls,
    layout: Signal<usize>,
    col1_w: i32,
    extras: Option<&PetOverallExtras>,
) -> Element {
    let index = sc.index;
    let mut col = Element::col().visible_when(move || layout.get() == index);
    for g in &sc.groups {
        let items = g.items.clone();
        let mat = extras
            .filter(|_| g.key == "overall")
            .map(|ex| (ex.deskmat, ex.deskmat_on));
        let (title, body, exp) = FeatureCard::new(&g.label, g.expanded)
            .body_fn({
                move || {
                    let mut rows =
                        control_rows(&items, layout, index, col1_w, card::INDENT_CARD);
                    if let Some((deskmat, deskmat_on)) = mat {
                        rows = rows
                            .child(card::option_row_with_indent(
                                "显示桌布",
                                Element::checkbox("", deskmat_on),
                                col1_w,
                                card::INDENT_CARD,
                            ))
                            .child(card::color_row_with_indent(
                                "桌布颜色",
                                deskmat,
                                col1_w,
                                card::INDENT_CARD,
                            ));
                    }
                    rows
                }
            })
            .build_title_row(col1_w, 0);
        col = col
            .child(nested_group_card(title))
            .child(body.visible_when(move || exp.get()));
    }
    col
}

fn mount_vk_style_group_cards(
    m: &PanelModel,
    col: Element,
    col1_w: i32,
    extras: Option<PetOverallExtras>,
) -> Element {
    let group_layout = m.vk_layout;
    col.child(Element::host_signal(m.vk_controls, move |sc| {
        if sc.index != group_layout.get() {
            return Element::leaf().width(0).height(0);
        }
        group_cards(&sc, group_layout, col1_w, extras.as_ref())
    }))
}

/// 统一「键盘」父卡 · 共享工具子卡：键盘布局 / DDNet 资源（两把）。
fn build_tools_subcard(
    m: &PanelModel,
    col1_w: i32,
) -> (Element, Element, Signal<bool>) {
    let expanded = m.expand("keyboard.tools");
    let studio_html = crate::core::paths::vk_layout_studio_html();
    let studio_btn = Element::button("打开").on_click(move |ctx| {
        log::info!("打开键盘布局工具：{}", studio_html.display());
        if !crate::platform::win_util::open_doc(&studio_html) {
            ctx.toast_err("打开失败：键盘布局工具缺失（assets/Keyboard/）");
        }
    });
    /* 地图 + DDNet 资源已合并为一个 HTML：顶层 5 个平级分类（地图/武器/粒子/表情/皮肤），
       地图走 WebGL 烘焙成单张 PNG 后与资源共用同一套预览/选区。开页前拉起本机只读代理。 */
    let ddnet_html = crate::core::paths::ddnet_html();
    let ddnet_btn = Element::button("打开").on_click(move |ctx| {
        if !crate::platform::tool_proxy::open_tool_page(&ddnet_html) {
            ctx.toast_err("打开失败：DDNet 资源工具缺失（assets/Keyboard/）");
        }
    });
    FeatureCard::new("工具", expanded)
        .body(
            Element::col()
                .child(card::option_row("键盘布局", studio_btn, col1_w))
                .child(card::option_row("DDNet 资源", ddnet_btn, col1_w)),
        )
        .build_title_row(col1_w, 0)
}

/// 统一「键盘」父卡 · 共享「键盘风格」子卡：风格下拉 + 桌布 + 风格 roles 分组卡。
fn build_style_subcard(
    m: &PanelModel,
    col1_w: i32,
) -> (Element, Element, Signal<bool>) {
    let expanded = m.expand("keyboard.style");
    let style_fixed = m.vk_style_fixed;
    let extras = PetOverallExtras {
        deskmat: m.keyboard_pet_deskmat,
        deskmat_on: m.keyboard_pet_deskmat_enabled,
    };
    FeatureCard::new("键盘风格", expanded)
        // ★ 风格选择放**标题栏**（与父卡「仅键盘 / 键盘 + Tee 桌宠」同一套 chrome）：
        // 风格本来就是一把下拉，卡片收起时也该能换装。bundle 布局（风格内嵌在布局里，
        // 选风格不是用户动作）时整条隐藏，不留一个能点却无意义的框。
        .title_dropdown_signal(m.vk_style_names, m.vk_style)
        .title_dropdown_when(move || !style_fixed.get())
        .body(
            mount_vk_style_group_cards(
                m,
                Element::col(),
                col1_w,
                Some(extras),
            ),
        )
        .build_title_row(col1_w, 0)
}

/// 统一「键盘」父卡 · 共享「位置 / 视角 / 窗口」子卡：布局、位置、偏移、3D 旋转、
/// 鼠标穿透与当前方案的实例外观参数（不透明度/高亮/缩放/色相/下沉）全部一份。
/// 统一「虚拟键盘」父卡 · 「键盘布局 / 外观」子卡：选哪套键位，外加这块板自己的
/// 不透明度 / 按键高亮 / 按下下沉 / 缩放 / 整体色相（按布局存的实例参数）。
fn build_keyboard_layout_subcard(
    m: &PanelModel,
    col1_w: i32,
) -> (Element, Element, Signal<bool>) {
    let expanded = m.expand("keyboard.layout");
    let basic_layout = m.vk_layout;
    FeatureCard::new("键盘布局 / 外观", expanded)
        // ★ 布局选择放标题栏（与「键盘风格」的风格下拉同款）：卡片收起也能换布局。
        // 与风格不同，布局没有"内嵌固定"的情况，所以这把下拉恒可见。
        .title_dropdown_signal(m.vk_scheme_names, m.vk_layout)
        .body(
            Element::col().child(Element::host_signal(m.vk_controls, move |sc| {
                    if sc.index != basic_layout.get() {
                        return Element::leaf().width(0).height(0);
                    }
                    control_rows(&sc.basic, basic_layout, sc.index, col1_w, 0)
                })),
        )
        .build_title_row(col1_w, 0)
}

/// 统一「虚拟键盘」父卡 · 「位置 / 窗口」子卡：摆在屏幕哪一角、偏多少、点不点得穿。
fn build_keyboard_place_subcard(
    m: &PanelModel,
    col1_w: i32,
) -> (Element, Element, Signal<bool>) {
    let expanded = m.expand("keyboard.place");
    FeatureCard::new("位置 / 窗口", expanded)
        .body(
            Element::col()
                .child(card::choice_row(
                    "位置",
                    model::PLACEMENTS_LABELS
                        .iter()
                        .map(|s| s.to_string())
                        .collect(),
                    m.vk_placement,
                    col1_w,
                ))
                .child(card::slider_row(
                    "水平偏移",
                    m.vk_offset_left,
                    m.vk_offset_left_text,
                    0.0,
                    50.0,
                    1,
                    col1_w,
                ))
                .child(card::slider_row(
                    "垂直偏移",
                    m.vk_offset_bottom,
                    m.vk_offset_bottom_text,
                    0.0,
                    50.0,
                    1,
                    col1_w,
                ))
                .child(card::option_row(
                    "鼠标穿透",
                    Element::checkbox("", m.vk_click_through),
                    col1_w,
                )),
        )
        .build_title_row(col1_w, 0)
}

/// 统一「虚拟键盘」父卡 · 「3D 视角」子卡：XYZ 三轴，整块板（含人物/手/气泡）一起转。
fn build_keyboard_view_subcard(
    m: &PanelModel,
    col1_w: i32,
) -> (Element, Element, Signal<bool>) {
    let expanded = m.expand("keyboard.view");
    FeatureCard::new("3D 视角", expanded)
        .body(
            Element::col()
                .child(card::slider_row(
                    "X 俯仰",
                    m.keyboard_pet_rot_x,
                    m.keyboard_pet_rot_x_text,
                    -180.0,
                    180.0,
                    0,
                    col1_w,
                ))
                .child(card::slider_row(
                    "Y 偏航",
                    m.keyboard_pet_rot_y,
                    m.keyboard_pet_rot_y_text,
                    -180.0,
                    180.0,
                    0,
                    col1_w,
                ))
                .child(card::slider_row(
                    "Z 旋转",
                    m.keyboard_pet_rot_z,
                    m.keyboard_pet_rot_z_text,
                    -180.0,
                    180.0,
                    0,
                    col1_w,
                )),
        )
        .build_title_row(col1_w, 0)
}

/// 统一「虚拟键盘」父卡 · Tee 桌宠卡片（卡片 + 子卡片；两种类型下都常显）。
fn build_keyboard_pet_subcard(
    m: &PanelModel,
    col1_w: i32,
) -> (Element, Element, Signal<bool>) {
    let expanded = m.expand("keyboard.tee");
    FeatureCard::new("Tee 桌宠", expanded)
        .body(build_keyboard_pet_body(m, col1_w))
        .build_title_row(col1_w, 0)
}

/// 键盘桌宠子卡正文：桌宠专属子卡（组合方案 / 键盘板 / 位置视角 / Tee 形象 / 按键气泡）。
fn build_keyboard_pet_body(m: &PanelModel, col1_w: i32) -> Element {
    let parts_exp = m.expand("keyboard_pet.parts");
    let appearance_exp = m.expand("keyboard_pet.appearance");
    let bubble_exp = m.expand("keyboard_pet.bubble");

    let (parts_title, parts_body, parts_sig) =
        FeatureCard::new("组合方案", parts_exp)
            .body_fn({
                let mm = m.clone();
                move || {
                    let m = &mm;
                    Element::col()
                        // ★ 行为方案排第一（2026-12-20 用户口径）：它是桌宠自己的行为调度，
                        // 其余几项都是 DDNet 游戏原版资产（Tee 形象/武器/表情/粒子图集）。
                        // 下拉显示 labels（日常/仅打字/DDNet原版/默认Tee）；names 仍存 id 供写回。
                        .child(card::choice_row_signal_with_indent(
                            "行为方案",
                            m.keyboard_pet_behavior_labels,
                            m.keyboard_pet_behavior,
                            col1_w,
                            card::INDENT_CARD,
                        ))
                        .child(card::choice_row_signal_with_indent(
                            "Tee 形象",
                            m.keyboard_pet_skin_labels,
                            m.keyboard_pet_skin,
                            col1_w,
                            card::INDENT_CARD,
                        ))
                        .child(card::choice_row_signal_with_indent(
                            "武器图集",
                            m.keyboard_pet_weapon_sheet_labels,
                            m.keyboard_pet_weapon_sheet,
                            col1_w,
                            card::INDENT_CARD,
                        ))
                        .child(card::choice_row_signal_with_indent(
                            "表情图集",
                            m.keyboard_pet_emote_sheet_labels,
                            m.keyboard_pet_emote_sheet,
                            col1_w,
                            card::INDENT_CARD,
                        ))
                        .child(card::choice_row_signal_with_indent(
                            "粒子图集",
                            m.keyboard_pet_particle_sheet_labels,
                            m.keyboard_pet_particle_sheet,
                            col1_w,
                            card::INDENT_CARD,
                        ))
                }
            })
            .build_title_row(col1_w, 0);

    let (appearance_title, appearance_body, appearance_sig) =
        FeatureCard::new("Tee 形象", appearance_exp)
            .body_fn({
                let mm = m.clone();
                move || {
                    let m = &mm;
                    Element::col()
                        .child(card::slider_row_with_indent(
                            "人物比例",
                            m.keyboard_pet_pet_scale,
                            m.keyboard_pet_pet_scale_text,
                            0.1,
                            5.0,
                            2,
                            col1_w,
                            card::INDENT_CARD,
                        ))
                        .child(card::slider_row_with_indent(
                            "人物键盘距离",
                            m.keyboard_pet_kb_gap,
                            m.keyboard_pet_kb_gap_text,
                            -200.0,
                            200.0,
                            0,
                            col1_w,
                            card::INDENT_CARD,
                        ))
                        .child(card::slider_row_with_indent(
                            "色相旋转",
                            m.keyboard_pet_hue,
                            m.keyboard_pet_hue_text,
                            -180.0,
                            180.0,
                            0,
                            col1_w,
                            card::INDENT_CARD,
                        ))
                        .child(card::slider_row_with_indent(
                            "Q弹速率",
                            m.keyboard_pet_jelly_speed,
                            m.keyboard_pet_jelly_speed_text,
                            crate::core::config::KEYBOARD_PET_JELLY_SPEED_RANGE.0,
                            crate::core::config::KEYBOARD_PET_JELLY_SPEED_RANGE.1,
                            1,
                            col1_w,
                            card::INDENT_CARD,
                        ))
                        .child(card::choice_row_with_indent(
                            "常驻表情",
                            model::KBPET_EYE_LABELS
                                .iter()
                                .map(|s| s.to_string())
                                .collect(),
                            m.keyboard_pet_expression,
                            col1_w,
                            card::INDENT_CARD,
                        ))
                        .child(card::option_row_with_indent(
                            "头顶表情符号",
                            Element::checkbox("", m.keyboard_pet_emotes),
                            col1_w,
                            card::INDENT_CARD,
                        ))
                        // ★ 表情符号大小 ↔ 鼠标反应 交换位置并改名（2026-12-20 用户口径）：
                        // 「表情大小」改叫「表情符号大小」，排在「鼠标反应」之前（头顶表情符号之后）。
                        .child(card::slider_row_with_indent(
                            "表情符号大小",
                            m.keyboard_pet_emote_scale,
                            m.keyboard_pet_emote_scale_text,
                            0.5,
                            2.0,
                            1,
                            col1_w,
                            card::INDENT_CARD,
                        ))
                        .child(card::choice_row_with_indent(
                            "鼠标反应",
                            model::KBPET_MOUSE_REACTION_LABELS
                                .iter()
                                .map(|s| s.to_string())
                                .collect(),
                            m.keyboard_pet_mouse_reaction,
                            col1_w,
                            card::INDENT_CARD,
                        ))
                        // ★ 活动宽度 / 活动等待（2026-12-20 用户口径）：它们管的是"行为方案里
                        // 怎么活动"，与 Tee 的外形无关——从人物比例/键盘距离后面挪到卡片最底部，
                        // 排在所有外观项之后。配置键与语义不变。
                        .child(card::slider_row_with_indent(
                            "活动宽度",
                            m.keyboard_pet_activity_width,
                            m.keyboard_pet_activity_width_text,
                            1.0,
                            10.0,
                            0,
                            col1_w,
                            card::INDENT_CARD,
                        ))
                        .child(card::slider_row_with_indent(
                            "活动等待",
                            m.keyboard_pet_wander_wait,
                            m.keyboard_pet_wander_wait_text,
                            5.0,
                            30.0,
                            0,
                            col1_w,
                            card::INDENT_CARD,
                        ))
                }
            })
            .build_title_row(col1_w, 0);

    let (bubble_title, bubble_body, bubble_sig) =
        FeatureCard::new("按键气泡", bubble_exp)
            .body(
                Element::col()
                    .child(card::option_row_with_indent(
                        "气泡接管键帽文字",
                        Element::checkbox("", m.keyboard_pet_bubble_takeover),
                        col1_w,
                        card::INDENT_CARD,
                    ))
                    .child(card::choice_row_with_indent(
                        "气泡位置",
                        model::KBPET_BUBBLE_PLACEMENT_LABELS
                            .iter()
                            .map(|s| s.to_string())
                            .collect(),
                        m.keyboard_pet_bubble_placement,
                        col1_w,
                        card::INDENT_CARD,
                    ))
                    .child(card::slider_row_with_indent(
                        "气泡字大小",
                        m.keyboard_pet_bubble_font,
                        m.keyboard_pet_bubble_font_text,
                        12.0,
                        40.0,
                        0,
                        col1_w,
                        card::INDENT_CARD,
                    ))
                    // ★ 气泡样式 2026-12-22 起全局独立（不随键盘风格换装）：
                    // 倍率管整体几何、字大小只管文字；三色带 alpha。
                    .child(card::slider_row_with_indent(
                        "气泡大小",
                        m.keyboard_pet_bubble_scale,
                        m.keyboard_pet_bubble_scale_text,
                        crate::core::config::KeyboardPetSettings::BUBBLE_SCALE_RANGE.0,
                        crate::core::config::KeyboardPetSettings::BUBBLE_SCALE_RANGE.1,
                        1,
                        col1_w,
                        card::INDENT_CARD,
                    ))
                    .child(card::color_row_with_indent(
                        "气泡背景色",
                        m.keyboard_pet_bubble_fill,
                        col1_w,
                        card::INDENT_CARD,
                    ))
                    .child(card::color_row_with_indent(
                        "气泡文字色",
                        m.keyboard_pet_bubble_text,
                        col1_w,
                        card::INDENT_CARD,
                    ))
                    .child(card::color_row_with_indent(
                        "气泡边框色",
                        m.keyboard_pet_bubble_border,
                        col1_w,
                        card::INDENT_CARD,
                    ))
                    .child(card::slider_row_with_indent(
                        "气泡圆角",
                        m.keyboard_pet_bubble_radius,
                        m.keyboard_pet_bubble_radius_text,
                        crate::core::config::KeyboardPetSettings::BUBBLE_RADIUS_RANGE.0,
                        crate::core::config::KeyboardPetSettings::BUBBLE_RADIUS_RANGE.1,
                        0,
                        col1_w,
                        card::INDENT_CARD,
                    ))
                    .child(card::slider_row_with_indent(
                        "边框粗细",
                        m.keyboard_pet_bubble_border_width,
                        m.keyboard_pet_bubble_border_width_text,
                        crate::core::config::KeyboardPetSettings::BUBBLE_BORDER_WIDTH_RANGE.0,
                        crate::core::config::KeyboardPetSettings::BUBBLE_BORDER_WIDTH_RANGE.1,
                        1,
                        col1_w,
                        card::INDENT_CARD,
                    ))
                    .child(card::slider_row_with_indent(
                        "气泡数量",
                        m.keyboard_pet_bubble_count,
                        m.keyboard_pet_bubble_count_text,
                        1.0,
                        10.0,
                        0,
                        col1_w,
                        card::INDENT_CARD,
                    )),
            )
            .build_title_row(col1_w, 0);

    Element::col()
        .child(nested_group_card(parts_title))
        .child(parts_body.visible_when(move || parts_sig.get()))
        .child(nested_group_card(appearance_title))
        .child(appearance_body.visible_when(move || appearance_sig.get()))
        .child(nested_group_card(bubble_title))
        .child(bubble_body.visible_when(move || bubble_sig.get()))
}

#[cfg(test)]
mod tests {
    /// 生产区源码（`#[cfg(test)]` 之前），供结构门禁做文本扫描。
    /// ★ 与 `global.rs::production_src` 同款切法：切点是测试模块而不是第一个
    /// `#[cfg(test)]` 出现在注释里的情形——本文件此前没有测试区，首个出现处
    /// 就是本模块头，切出的正是生产代码。
    fn production_src() -> &'static str {
        let src = include_str!("key_display.rs");
        src.split("#[cfg(test)]").next().unwrap_or(src)
    }

    #[test]
    fn vk_group_cards_mounted_via_helper_once() {
        let src = production_src();
        let n = src.matches("mount_vk_style_group_cards(").count();
        assert_eq!(n, 2, "风格分组卡挂载应为 1 个调用点（+函数定义 1），实得 {n}");
        assert_eq!(
            src.matches("group_cards(&sc, group_layout, col1_w").count(),
            1,
            "group_cards 只能在挂载辅助函数里调用一次，页面不得内联"
        );
    }

    #[test]
    fn keyboard_pet_subcards_are_mounted_inside_parent_body() {
        let src = production_src();
        let fn_start = src
            .find("fn build_keyboard_pet_body")
            .expect("键盘桌宠正文应抽成自由函数");
        let mount_zone = &src[fn_start..];
        for sub in ["parts_title", "appearance_title", "bubble_title"] {
            assert!(
                mount_zone.contains(&format!("nested_group_card({sub})")),
                "桌宠专属子卡 {sub} 必须挂在父卡正文内且标题缩进一级"
            );
        }
        assert!(
            src.contains("FeatureCard::new(\"Tee 桌宠\", expanded)")
                && src.contains(".child(pet_title)"),
            "Tee 部分应为卡片+子卡片，且不按类型隐藏"
        );
        assert!(!src.contains("kind.get() == 1"), "不再按方案/类型隐藏卡片");
    }

    #[test]
    fn keyboard_parent_switch_and_type_dropdown_drive_presentation() {
        let src = production_src();
        let start = src
            .find("FeatureCard::new(\"虚拟键盘\"")
            .expect("统一键盘父卡应存在");
        let end = src[start..]
            .find(".build_title_row(col1_w, card::INDENT_CARD)")
            .expect("键盘父卡构建收口应存在");
        let body = &src[start..start + end];
        assert!(body.contains(".switch(m.vk_enabled)"), "总开关绑键盘启停");
        assert!(body.contains(".title_dropdown("), "类型选择是标题行下拉");
        assert!(body.contains("仅键盘") && body.contains("键盘 + Tee 桌宠"));
        assert!(!src.contains("FeatureCard::new(\"键盘桌宠 - Tee\""), "不再有独立桌宠壳");
    }

    #[test]
    fn keyboard_pet_parts_subcard_exposes_only_real_asset_choices() {
        let src = production_src();
        let start = src
            .find("FeatureCard::new(\"组合方案\"")
            .expect("「组合方案」子卡应存在");
        let end = src[start..]
            .find(".build_title_row(col1_w, 0)")
            .expect("组合方案子卡构建收口应存在");
        let body = &src[start..start + end];
        for (signal, label) in [
            ("m.keyboard_pet_behavior_labels", "行为方案"),
            ("m.keyboard_pet_skin_labels", "Tee 形象"),
            ("m.keyboard_pet_weapon_sheet_labels", "武器图集"),
            ("m.keyboard_pet_emote_sheet_labels", "表情图集"),
            ("m.keyboard_pet_particle_sheet_labels", "粒子图集"),
        ] {
            assert!(body.contains(signal), "组合方案子卡缺 {label} 下拉（必须绑显示名信号）");
        }
        // ★ 行为方案排第一个（2026-12-20 用户口径）：其余全是 DDNet 游戏资产。
        let mut prev = 0usize;
        for label in ["\"行为方案\"", "\"Tee 形象\"", "\"武器图集\"", "\"表情图集\"", "\"粒子图集\""] {
            let at = body.find(label).unwrap_or_else(|| panic!("缺组合方案下拉标签 {label}"));
            assert!(at >= prev, "组合方案下拉顺序应为 行为方案→Tee形象→武器→表情→粒子：{label} at={at} prev={prev}");
            prev = at;
        }
        assert!(
            !body.contains("m.vk_style_names"),
            "键盘风格下拉已上收到共享「键盘风格」卡，组合方案不应重复"
        );
        assert!(
            !body.contains("keyboard_pet_bubble_takeover"),
            "气泡接管勾选应归「按键气泡」卡"
        );
        assert!(
            !body.contains("键帽大小"),
            "键帽大小跟随风格 token，不应出现在组合方案"
        );
    }

    #[test]
    fn shared_style_card_owns_deskmat_and_group_cards() {
        let src = production_src();
        assert!(
            !src.contains("FeatureCard::new(\"桌布\""),
            "桌布卡已撤销"
        );
        let mount = src.find("fn group_cards(").expect("分组卡构建函数应存在");
        let zone = &src[mount
            ..src
                .find("fn mount_vk_style_group_cards")
                .expect("挂载函数应存在")];
        for row in ["显示桌布", "桌布颜色"] {
            assert!(zone.contains(row), "整体卡缺「{row}」（应在 extras 注入里）");
        }
        assert!(
            !zone.contains("气泡接管键帽文字"),
            "气泡行已移入桌宠专属「按键气泡」卡，不应留在共享风格分组卡"
        );
        let extras = src
            .find("struct PetOverallExtras")
            .expect("桌宠专属行结构体应存在");
        let zone = &src[extras..src.find("fn group_cards(").expect("分组卡构建函数应存在")];
        assert!(zone.contains("deskmat"), "PetOverallExtras 应携带桌布信号");
        let bubble = src
            .find("FeatureCard::new(\"按键气泡\"")
            .expect("「按键气泡」卡应存在");
        let zone = &src[bubble..src.find("Element::col()\n        .child(parts_title)").unwrap_or(src.len())];
        assert!(zone.contains("键盘_pet") || zone.contains("keyboard_pet_bubble_takeover"));
        assert!(zone.contains("keyboard_pet_bubble_font") || zone.contains("气泡字大小"));
        assert!(zone.contains("keyboard_pet_bubble_count") || zone.contains("气泡数量"));
        assert!(zone.contains("keyboard_pet_bubble_placement") || zone.contains("气泡位置"));
    }

    /// 「按键气泡」卡的全局独立气泡样式控件（2026-12-22）：倍率 / 三色 / 圆角 /
    /// 边框粗细都要在卡内，且原有「气泡字大小」量程保持 12–40。
    #[test]
    fn bubble_card_exposes_global_bubble_style_controls() {
        let src = production_src();
        let start = src
            .find("FeatureCard::new(\"按键气泡\"")
            .expect("「按键气泡」卡应存在");
        let end = src[start..]
            .find(".build_title_row(col1_w, 0)")
            .expect("「按键气泡」卡构建收口应存在");
        let body = &src[start..start + end];
        for (label, sig) in [
            ("气泡大小", "m.keyboard_pet_bubble_scale"),
            ("气泡背景色", "m.keyboard_pet_bubble_fill"),
            ("气泡文字色", "m.keyboard_pet_bubble_text"),
            ("气泡边框色", "m.keyboard_pet_bubble_border"),
            ("气泡圆角", "m.keyboard_pet_bubble_radius"),
            ("边框粗细", "m.keyboard_pet_bubble_border_width"),
        ] {
            assert!(body.contains(label), "「按键气泡」卡缺「{label}」控件");
            assert!(body.contains(sig), "「{label}」必须绑 {sig}");
        }
        for pair in [
            "keyboard_pet_bubble_scale_text",
            "keyboard_pet_bubble_radius_text",
            "keyboard_pet_bubble_border_width_text",
        ] {
            assert!(body.contains(pair), "滑条行必须同时绑数值输入框 {pair}");
        }
        let font_at = body.find("气泡字大小").expect("「气泡字大小」应保留");
        let font_zone = &body[font_at..];
        assert!(
            font_zone.contains("12.0") && font_zone.contains("40.0"),
            "「气泡字大小」量程应保持 12–40"
        );
        // 视觉顺序：字号 → 气泡大小 → 三色 → 圆角 → 边框粗细 → 数量。
        let mut prev = 0usize;
        for label in [
            "气泡字大小",
            "气泡大小",
            "气泡背景色",
            "气泡文字色",
            "气泡边框色",
            "气泡圆角",
            "边框粗细",
            "气泡数量",
        ] {
            let at = body.find(label).unwrap_or_else(|| panic!("缺「{label}」"));
            assert!(at >= prev, "「按键气泡」卡控件顺序不对：「{label}」");
            prev = at;
        }
    }

    #[test]
    fn style_picker_lives_in_the_card_title_not_the_body() {
        let src = production_src();
        let start = src
            .find("fn build_style_subcard")
            .expect("「键盘风格」卡构建函数应存在");
        let zone = &src[start..start + 1600];
        assert!(
            zone.contains(".title_dropdown_signal(m.vk_style_names, m.vk_style)"),
            "风格选择必须在标题栏（卡片收起也能换装）"
        );
        assert!(
            zone.contains(".title_dropdown_when("),
            "bundle 布局下标题下拉必须整条隐藏，不能留假可点"
        );
        assert!(
            !zone.contains("choice_row_signal(\"风格\""),
            "正文里不该再有一份风格下拉（同一件事两个入口）"
        );
    }

    #[test]
    fn style_group_cards_are_nested_with_aligned_controls() {
        let src = production_src();
        let start = src.find("fn group_cards(").expect("分组卡构建函数应存在");
        let end = src[start..]
            .find("fn mount_vk_style_group_cards")
            .expect("挂载函数应存在");
        let zone = &src[start..start + end];
        assert!(zone.contains("nested_group_card(title)"));
        assert!(!zone.contains("nested_group_card(body)"));
        assert!(zone.contains("control_rows(&items, layout, index, col1_w, card::INDENT_CARD)"));
        let helper = src.find("fn nested_group_card(").expect("缩进包装函数应存在");
        assert!(src[helper..start].contains("INDENT_CARD"));
        assert!(
            src.contains("m.expand(\"keyboard.style\")"),
            "共享「键盘风格」卡应有独立展开 id"
        );
        let style_parents = src.matches("FeatureCard::new(\"键盘风格\"").count();
        assert_eq!(style_parents, 1, "合并后只应有一张共享「键盘风格」卡");
    }

    /// 原来那张 14 行的「布局 / 位置 / 视角」已按语义拆成三张，且**桌宠专属行**
    /// （人物键盘距离）不许留在两块键盘共用的卡里——它在「仅键盘」类型下无效。
    #[test]
    fn keyboard_shared_cards_split_by_semantic_group() {
        let src = production_src();
        for (title, f) in [
            ("键盘布局 / 外观", "fn build_keyboard_layout_subcard("),
            ("位置 / 窗口", "fn build_keyboard_place_subcard("),
            ("3D 视角", "fn build_keyboard_view_subcard("),
        ] {
            assert!(src.contains(f), "缺 {f}");
            assert!(
                src.contains(&format!("FeatureCard::new(\"{title}\"")),
                "缺「{title}」卡"
            );
        }
        assert!(
            !src.contains("布局 / 位置 / 视角"),
            "旧的三合一标题不该再出现"
        );
        // 桌宠专属行只在「Tee 形象」卡正文里出现一次。
        let appearance = src
            .find("FeatureCard::new(\"Tee 形象\"")
            .expect("「Tee 形象」卡应存在");
        let bubble = src
            .find("FeatureCard::new(\"按键气泡\"")
            .expect("「按键气泡」卡应存在");
        let zone = &src[appearance..bubble];
        assert!(
            zone.contains("人物键盘距离"),
            "人物键盘距离应归位到「Tee 形象」卡"
        );
        // ★ 活动宽度 / 活动等待属于行为调度而非外形：必须排在 Tee 形象卡所有外观项之后、末尾。
        for earlier in [
            "人物比例",
            "人物键盘距离",
            "色相旋转",
            "Q弹速率",
            "常驻表情",
            "头顶表情符号",
            "表情符号大小",
            "鼠标反应",
        ] {
            let a = zone.find(earlier).unwrap_or_else(|| panic!("缺外观项 {earlier}"));
            let w = zone.find("活动宽度").expect("缺活动宽度");
            let wait = zone.find("活动等待").expect("缺活动等待");
            assert!(
                a < w && a < wait,
                "活动宽度/活动等待应在「{earlier}」之后（排在 Tee 形象卡末尾）：{earlier}={a} 宽度={w} 等待={wait}"
            );
        }
        // 2026-12-20：表情大小改名「表情符号大小」并与「鼠标反应」交换位置——
        // 现顺序为 头顶表情符号 → 表情符号大小 → 鼠标反应 → 活动宽度 → 活动等待。
        let size_at = zone.find("表情符号大小").expect("缺「表情符号大小」标签");
        let mouse_at = zone.find("鼠标反应").expect("缺「鼠标反应」");
        let head_at = zone.find("头顶表情符号").expect("缺「头顶表情符号」");
        assert!(
            head_at < size_at && size_at < mouse_at && mouse_at < zone.find("活动宽度").unwrap(),
            "顺序应为 头顶表情符号 → 表情符号大小 → 鼠标反应 → 活动宽度：头顶={head_at} 大小={size_at} 鼠标={mouse_at}"
        );
        assert!(
            !zone.contains("\"表情大小\""),
            "旧标签「表情大小」应已改名为「表情符号大小」"
        );
        assert!(
            zone.find("活动宽度").unwrap() < zone.find("活动等待").unwrap(),
            "末尾顺序应为 … → 活动宽度 → 活动等待"
        );
        // 布局选择同样在标题栏，正文不留第二把（同一件事两个入口）。
        let l0 = src
            .find("fn build_keyboard_layout_subcard(")
            .expect("「键盘布局 / 外观」卡构建函数应存在");
        let l1 = src
            .find("fn build_keyboard_place_subcard(")
            .expect("「位置 / 窗口」卡构建函数应存在");
        let layout_card = &src[l0..l1];
        assert!(
            layout_card.contains(".title_dropdown_signal(m.vk_scheme_names, m.vk_layout)"),
            "键盘布局必须在「键盘布局 / 外观」标题栏"
        );
        assert!(
            !layout_card.contains("choice_row_signal(\n                    \"键盘布局\""),
            "正文不该再有一份布局下拉"
        );
        let shared = &src[..src.find("fn build_keyboard_pet_subcard(").unwrap_or(src.len())];
        assert_eq!(
            shared.matches("人物键盘距离").count(),
            0,
            "共用卡里不该留桌宠专属行"
        );
    }

    #[test]
    fn unified_keyboard_parent_has_shared_tools_style_live_and_two_shells() {
        let src = production_src();
        assert!(
            src.contains("FeatureCard::new(\"虚拟键盘\""),
            "应有统一「虚拟键盘」父卡"
        );
        assert_eq!(
            src.matches("FeatureCard::new(\"工具\"").count(),
            1,
            "工具卡只应有一张（两个工具入口）"
        );
        assert_eq!(
            src.matches("FeatureCard::new(\"直播捕获\"").count(),
            1,
            "直播捕获卡只应有一张（统一 live 配置）"
        );
        let tools = src
            .find("FeatureCard::new(\"工具\"")
            .expect("工具卡应存在");
        let zone = &src[tools..src.find("FeatureCard::new(\"键盘风格\"").unwrap_or(src.len())];
        for label in ["键盘布局", "DDNet 资源"] {
            assert!(zone.contains(label), "共享工具卡缺入口「{label}」");
        }
        assert!(!zone.contains("地图-ddnet") && !zone.contains("DDNet资源"),
            "旧的两个 DDNet 入口应合并为单一的「DDNet 资源」");
        let live = src
            .find("fn build_live_capture_subcard(")
            .expect("直播捕获构造应存在");
        let zone = &src[live..src.find("struct PetOverallExtras").unwrap_or(src.len())];
        assert!(zone.contains("live_capture_rows(m, col1_w)"));
        assert!(!zone.contains("捕获对象"), "不再需要捕获对象选择器");
    }


    #[test]
    fn key_display_card_body_never_touches_vk_controls() {
        let src = production_src();
        let start = src
            .find("FeatureCard::new(\"击键回显\"")
            .expect("击键回显卡应存在");
        let end = src[start..]
            .find(".build_title_row(col1_w, card::INDENT_CARD)")
            .expect("击键回显父卡构建收口应存在");
        let kd_body = &src[start..start + end];
        assert!(
            !kd_body.contains("vk_controls"),
            "「击键回显」卡正文不得挂虚拟键盘控件（vk_controls）"
        );
    }
}
