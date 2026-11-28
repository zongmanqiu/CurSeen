//! 键盘页。
//!
//! 三张**功能父卡**（2026-09-22 用户拍板顺序：击键音效提到虚拟键盘之前 —— 音效是
//! "按下去有什么反馈"、与击键回显同族，虚拟键盘是另一件东西，放最后）：
//!
//! ```text
//! [✓] 击键回显           [✓] 击键音效                [✓] 虚拟键盘  [方案 ▾]
//!     ├ 位置  方位+偏移      ├ 音效下拉 + 音量            ├ 工具        布局器 / 皮肤 / 地图-ddnet
//!     ├ 显示  鼠标键+尺寸等   └ 脚本声明的参数行            ├ 直播捕获
//!     └ 颜色  四个色块                                     ├ 基础（风格/位置/窗口）
//!                                                          └ 风格分组卡（整体 / 每个 role，动态）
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
//! 固定子卡三张：「工具」（**无开关**，布局器、皮肤-ddnet、地图-ddnet 三个入口）、「直播捕获」与
//! 「风格/位置/窗口」（风格选择 / 位置 / 偏移 / 穿透 + 缩放等全局项）——顺序即此
//! （2026-11-24 用户拍板：工具入口与捕获在前，全局参数在后）。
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

// 数值滑块行已收拢进 `card::slider_row`（2026-09-25 §35 起为「滑条 + 数值框」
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
) -> Element {
    // ★ 2026-11-24 用户拍板：控件显隐**只由风格定义**，不再跟着"当前选了哪张皮肤图"变。
    //   风格声明了皮肤字段 → 四行切边就恒定在卡上（哪怕选了「无（矢量绘制）」）；
    //   没声明的风格 → controls_of 根本不生成这些行。UI 层不做二次隐藏，免得
    //   "选个图就消失"让用户以为设置丢了（一个 style 就该定好它的卡片和选项）。
    let mut col = Element::col();
    for it in items {
        // ★ 2026-09-25 统一 UI：控件形状全部走 `card` 正本函数（slider_row 三件套
        //   / color_row 取色器 / checkbox），与鼠标页逐字节同款。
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
                card::slider_row(&it.def.label, *sig, *text, min, max, decimals, col1_w)
            }
            VkControlSignal::Color(sig) => card::color_row(&it.def.label, *sig, col1_w),
            VkControlSignal::Bool(sig) => {
                card::option_row(&it.def.label, Element::checkbox("", *sig), col1_w)
            }
            VkControlSignal::Choice(sig, options) => {
                card::choice_row(&it.def.label, options.clone(), *sig, col1_w)
            }
        };
        col = col.child(row.visible_when(move || layout.get() == index));
    }
    col
}

/// 风格生成的分组卡：每个声明的 role 组一张，默认收起。
fn group_cards(sc: &VkSchemeControls, layout: Signal<usize>, col1_w: i32) -> Element {
    let index = sc.index;
    let mut col = Element::col().visible_when(move || layout.get() == index);
    for g in &sc.groups {
        let (title, body, exp) = FeatureCard::new(&g.label, g.expanded)
            .body(control_rows(&g.items, layout, index, col1_w))
            .build_title_row(col1_w, 0);
        col = col.child(title).child(body.visible_when(move || exp.get()));
    }
    col
}

pub fn build_key_display_page(m: &PanelModel) -> Element {
    // 展开态来自模型（落盘 + 各卡独立），id 见 `core::config::CARD_IDS`。
    let kd_expanded = m.expand("key_display");
    let kd_pos_expanded = m.expand("key_display.pos");
    let kd_display_expanded = m.expand("key_display.display");
    let kd_color_expanded = m.expand("key_display.color");
    // 虚拟键盘：父卡（开关 + 布局下拉在标题行）+ 工具 / 直播捕获两张固定子卡在前，
    // 「风格/位置/窗口」全局卡随后，其余分组卡由风格 roles 动态生成。
    let vk_expanded = m.expand("virtual_keyboard");
    let vk_basic_expanded = m.expand("virtual_keyboard.basic");

    // 列1宽度：全项目唯一常量（2026-09-25 第六定案），所有页面同一条对齐线；
    // 分组卡的行标签是方案声明出来的，长短全看 JSON，不再按页计算列宽。
    let col1_w = card::COL1_W;

    let mut content = Element::col();

    // ── 击键回显（父卡：开关 + 模式下拉在标题行；下面三张子卡）──
    //
    // ★ 2026-09-22 用户口径：把「显示」子卡里的**模式**下拉搬到标题栏 —— 它是本功能的
    // 功能级选择器（显示哪些键），与「虚拟键盘」标题栏的"方案"下拉同层级、同位置；
    // 沉在两层子卡里要展开两次才能改，也不该跟尺寸类参数混在一张卡。
    // 方位下拉仍留在「位置」子卡（它是位置参数，本卡与「虚拟键盘」的两张「位置」子卡
    // 因此严格同形）。`key_display.pos` 与全部卡片一样出厂收起（2026-09-25 晚口径）。
    let (kd_title, kd_body, kd_exp) = FeatureCard::new("击键回显", kd_expanded)
        .switch(m.enabled_key)
        .title_dropdown(
            model::DISPLAY_MODES_LABELS
                .iter()
                .map(|s| s.to_string())
                .collect(),
            m.display_mode,
        )
        .body({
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
            // ★ 2026-09-22：原来的「模式」下拉已搬到**父卡标题栏**（与「虚拟键盘」的方案
            //   下拉同位置、同形式）。它是这份功能的**功能级选择器**（显示哪些键），
            //   跟"位置 / 显示 / 颜色"三张子卡不是一个层级；沉在子卡里既要点开两层才看得见，
            //   又让本卡的第一行（模式）与第二行（尺寸类参数）语义不同类。
            let (sub_title, sub_body, sub_exp) = FeatureCard::new("显示", kd_display_expanded)
                .body(
                    Element::col()
                        // ★ 旧「鼠标按键」开关已删（2026-09-25 用户口径）：显示模式
                        //   下拉的「排除鼠标」已覆盖这个意图，两处开关会互相打架。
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
        })
        .build_title_row(col1_w, card::INDENT_CARD);
    content = content
        .child(kd_title)
        .child(kd_body.visible_when(move || kd_exp.get()));

    // ── 击键音效（模仿鼠标页「拖尾效果」的卡：开关 + 标题行脚本下拉）──
    // 脚本下拉列 `assets/lua` 里 `role="keysound"` 的脚本（面板每次打开重扫目录，
    // 丢新脚本即可选到）。★ 2026-09-25 改版：音源统一为脚本参数里的 `file` 浏览
    // 按钮，浏览即引用：程序目录内记便携相对路径，外部记绝对路径，无中转目录），
    // 原「音效文件夹」「音效文件」两行已删——统一音效挑一个音、分类音效五类各挑
    // 一个，都在各自脚本的参数区完成。
    let ksound_expanded = m.expand("key_sound");
    let ksound_catalog = m.ksound_catalog.clone();
    let ksound_script = m.ksound_script;
    let (ks_title, ks_body, ks_exp) = FeatureCard::new("击键音效", ksound_expanded)
        .switch(m.ksound_enabled)
        .title_dropdown_signal(ksound_catalog.names, ksound_script)
        .body(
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
                // ★ 脚本参数段（2026-09-21 对齐拖尾机制）：下面的选项行来自**当前脚本
                //   schema() 的声明**——`file` 参数渲染成「标签 + 浏览按钮 + 文件名」，
                //   选不同脚本显示不同选项。改参数只存进该脚本自己的配置段，切换脚本、
                //   重启都不丢。
                .child({
                    // Signal 是 Copy：闭包捕副本，别在 move 闭包里通过 `m` 访问（引用会逃逸）。
                    let hk_cap = m.script_hotkey_cap;
                    Element::host_signal(m.ksound_params, move |c| {
                        build_param_cell(c, hk_cap, col1_w)
                    })
                }),
        )
        .build_title_row(col1_w, card::INDENT_CARD);
    content = content
        .child(ks_title)
        .child(ks_body.visible_when(move || ks_exp.get()));

    // ── 虚拟键盘（父卡：勾选框 +「虚拟键盘」+ 布局下拉都在标题行）──
    //
    // 正文固定卡（注：顺序与名目以本文件模块头为准）：「工具」→「直播捕获」
    // →「风格/位置/窗口」（风格选择 / 位置 / 偏移 / 穿透 + 缩放等全局项）；
    // 再往下是风格 `roles` 生成的分组卡。整组缩进由父卡 `body_indent` 统一给
    // （`card::INDENT_CARD`），子卡缩进 0 —— 缩进全靠父卡，子卡因此填满父内容区，
    // 右边缘与父标题栏对齐（见 `card::FeatureCard::build_title_row`）。
    //
    // 分组卡的行由**选中的布局 + 风格**自动生成（见 `vk_config::controls_of`）：
    // 风格声明哪些 role、每个 role 写了哪些字段，面板就出哪些行。
    let (vk_title, vk_body, vk_exp) = FeatureCard::new("虚拟键盘", vk_expanded)
        .switch(m.vk_enabled)
        // 下拉的选项 = **方案目录扫描结果**（`assets/VirtualKeyboards/` 的 layouts/styles
        // 分目录 + 出厂内嵌兜底，见 `virtual_keyboard::registry`）。用信号：往目录里丢
        // 一个方案，目录监听重扫后这里直接出现。
        .title_dropdown_signal(m.vk_scheme_names, m.vk_layout)
        .body({
            let mut col = Element::col();
            // 资产诊断：只在有未加载资源时出现，详细原因进日志。
            let asset_errors = m.vk_asset_errors;
            col = col.child(
                Element::label_signal(asset_errors)
                    .font_size(tokens::FONT_MD)
                    .fg(to_color(tokens::TEXT_ACCENT))
                    .padding_xy(16, 0)
                    .visible_when(move || !asset_errors.get().is_empty()),
            );
            // ── 工具（子卡，**无开关**）：随包 HTML 工具入口，系统默认浏览器打开。
            //    三行：布局器（摆零件导出 layout.json）、皮肤-ddnet
            //    （裁切键帽 PNG 存回 styles/skin-ddnet/）、地图-ddnet
            //    （解析官网 .map 导出选区 PNG 存回 styles/map-ddnet/）。都不是参数面，
            //    导出丢回资产目录，面板刷新即生效，不用重编译。
            let vk_studio_expanded = m.expand("virtual_keyboard.layout_studio");
            let studio_html = crate::core::paths::vk_layout_studio_html();
            let studio_btn = Element::button("打开").on_click(move |ctx| {
                // 与全局页「打开文件夹」同款：只发起、不等，`ShellExecuteW` 交给系统；
                // `info` 是真机验收里「按钮真的被点到了」的证据。
                log::info!("打开虚拟键盘布局器：{}", studio_html.display());
                if !crate::platform::win_util::open_doc(&studio_html) {
                    ctx.toast_err("打开失败：布局器文件缺失（assets/VirtualKeyboards/）");
                }
            });
            let cutter_html = crate::core::paths::vk_skin_ddnet_html();
            let cutter_btn = Element::button("打开").on_click(move |ctx| {
                log::info!("打开皮肤-ddnet：{}", cutter_html.display());
                // 皮肤索引 `skins.json` 不带 CORS 头，file:// 页面自己 fetch 必被拦；
                // 开页前先把本机只读代理拉起来（页面会扫 39417..39426 找它）。
                let _ = crate::platform::tool_proxy::ensure_started();
                if !crate::platform::win_util::open_doc(&cutter_html) {
                    ctx.toast_err("打开失败：裁切器文件缺失（assets/VirtualKeyboards/）");
                }
            });
            let map_html = crate::core::paths::vk_map_ddnet_html();
            let map_btn = Element::button("打开").on_click(move |ctx| {
                log::info!("打开地图-ddnet：{}", map_html.display());
                if !crate::platform::win_util::open_doc(&map_html) {
                    ctx.toast_err("打开失败：地图工具文件缺失（assets/VirtualKeyboards/）");
                }
            });
            let (sub_title, sub_body, sub_exp) = FeatureCard::new("工具", vk_studio_expanded)
                .body(
                    Element::col()
                        .child(card::option_row("布局器", studio_btn, col1_w))
                        .child(card::option_row("皮肤-ddnet", cutter_btn, col1_w))
                        .child(card::option_row("地图-ddnet", map_btn, col1_w)),
                )
                .build_title_row(col1_w, 0);
            col = col
                .child(sub_title)
                .child(sub_body.visible_when(move || sub_exp.get()));
            // ── 直播捕获（子卡， B6 / B17/B19）：画面来源 + 所有参数**恒显示**。
            //    桌面 = 与从前一致；独立窗口 = 键盘搬进 `CurSeen 虚拟键盘` 小窗（窗口捕获 +
            //    色键，窗口可按倍数等比放大、矢量重绘所以不糊）；浏览器源 = 本机 HTTP 服务，
            //    桌面不出窗、透明底不用色键。同一时刻只有一个表面。
            //    ★ 所有行常显（用户口径）：不按来源隐藏，扫一眼就知道有哪些可调项。
            let vk_live_expanded = m.expand("virtual_keyboard.live");
            // 复制按钮的判据是**读回剪贴板**：`copy_text` 失败只落日志、不报错，单看调用
            // 结果会把"没复制上"报成成功（剪贴板被别的程序占着就会这样）。
            // ★ 地址读的是信号（不是构建时的字符串）：首选端口被占、服务顺延后，
            //   信号里是**实际**在用的地址，复制出去的才不会指错端口。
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
            let (sub_title, sub_body, sub_exp) = FeatureCard::new("直播捕获", vk_live_expanded)
                .body(
                    Element::col()
                        // 三选一用下拉（复用全项目同款「标签 + 下拉」，与它处控件列对齐）。
                        .child(card::choice_row(
                            "画面来源",
                            vec![
                                "桌面".to_string(),
                                "独立窗口".to_string(),
                                "浏览器源".to_string(),
                            ],
                            m.live_mode,
                            col1_w,
                        ))
                        // 窗口等比放大：窗口本身变大、内容重新矢量渲染，窗口捕获抓到的
                        // 就是大尺寸原图——在直播软件里拉大只会放大像素（用户实测没改善）。
                        .child(card::slider_row(
                            "窗口缩放",
                            m.live_win_scale,
                            m.live_win_scale_text,
                            crate::core::config::LIVE_WINDOW_SCALE_MIN,
                            crate::core::config::LIVE_WINDOW_SCALE_MAX,
                            2,
                            col1_w,
                        ))
                        .child(card::option_row(
                            "抠图底色",
                            Element::color_picker_opts(
                                m.live_bg,
                                ColorPickerOpts::default().alpha(false),
                            ),
                            col1_w,
                        ))
                        // 浏览器源地址**不展示明文**，只留复制按钮（用户口径）：省得手打，
                        // 也避免有人照着屏幕抄错协议（直播姬会把裸地址补成 https，画面全空）。
                        .child(card::option_row("浏览器源地址", copy_btn, col1_w))
                        // 「来源尺寸」= 直播软件里浏览器源该填的宽高（2× 像素），随键盘方案变。
                        .child(card::option_row(
                            "来源尺寸",
                            Element::label_signal(m.live_out_size)
                                .font_size(tokens::FONT_MD)
                                .fg(to_color(tokens::TEXT)),
                            col1_w,
                        )),
                )
                .build_title_row(col1_w, 0);
            col = col
                .child(sub_title)
                .child(sub_body.visible_when(move || sub_exp.get()));
            // ── 风格/位置/窗口（子卡：风格 / 位置 / 偏移 / 鼠标穿透 / 高亮 / 下沉 / 不透明度 / 缩放）──
            // 全局设置收在这里（含缩放）；放在两张工具/捕获卡之后，
            // 分组卡（风格 roles 生成）仍在整个固定卡序列的最后。
            let style_fixed = m.vk_style_fixed;
            let (sub_title, sub_body, sub_exp) =
                FeatureCard::new("风格/位置/窗口", vk_basic_expanded)
                    .body(
                        Element::col()
                            .child(
                                card::choice_row_signal(
                                    "风格",
                                    m.vk_style_names,
                                    m.vk_style,
                                    col1_w,
                                )
                                .visible_when(move || !style_fixed.get()),
                            )
                            .child(card::choice_row(
                                "位置",
                                model::PLACEMENTS_LABELS
                                    .iter()
                                    .map(|s| s.to_string())
                                    .collect(),
                                m.vk_placement,
                                col1_w,
                            ))
                            // ☆ 与击键回显同型：两根偏移（屏幕百分比 0–50），
                            // 运行时映射到方位选中的那两根字段（另两根恒 0）。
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
                            // 鼠标穿透是虚拟键盘私有属性；「总在最上 / 全屏避让」在全局页
                            // 「图层覆盖」卡，管的是整层 z 序，不在这里。
                            .child(card::option_row(
                                "鼠标穿透",
                                Element::checkbox("", m.vk_click_through),
                                col1_w,
                            ))
                            // 窗口级项：与布局/风格无关，放这张全局卡。
                            .child({
                                let basic_layout = m.vk_layout;
                                Element::host_signal(m.vk_controls, move |sc| {
                                    control_rows(&sc.basic, basic_layout, sc.index, col1_w)
                                })
                            }),
                    )
                    .build_title_row(col1_w, 0);
            col = col
                .child(sub_title)
                .child(sub_body.visible_when(move || sub_exp.get()));
            // ── 风格生成的分组卡（整体 + 每个声明的 role 组）──
            // 换风格时 `vk_controls` 整表重建，这里跟着换成新风格声明的那几组。
            let group_layout = m.vk_layout;
            col.child(Element::host_signal(m.vk_controls, move |sc| {
                group_cards(&sc, group_layout, col1_w)
            }))
        })
        .build_title_row(col1_w, card::INDENT_CARD);
    content = content
        .child(vk_title)
        .child(vk_body.visible_when(move || vk_exp.get()));

    Element::scroll().child(content.padding(16))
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

    /// ★ 回归（2026-11-25 全仓审查发现）：风格分组卡的挂载必须**恰好一处**——
    /// 虚拟键盘父卡正文末尾。曾把同一块 `host_signal(m.vk_controls → group_cards)`
    /// 复制进了「击键回显」卡正文（「颜色」子卡之后），两处同时挂载：展开击键回显
    /// 会把虚拟键盘的全部风格分组卡重复渲染一遍。挂载位置是元素树结构，
    /// `CARD_IDS` 门禁（只查 id 集合）扫不到，故用源码扫描钉死：出现次数 ≠ 1 必红。
    #[test]
    fn vk_group_cards_are_mounted_exactly_once() {
        let src = production_src();
        let n = src
            .matches("group_cards(&sc, group_layout, col1_w)")
            .count();
        assert_eq!(n, 1, "风格分组卡应只在虚拟键盘卡挂载一次，实得 {n} 处");
    }

    /// ★ 击键回显卡正文不得引用虚拟键盘的控件信号（`vk_controls`）：
    /// 两个功能各自独立，父卡正文互不掺挂——错挂变体（换一种写法/换个信号）
    /// 也要红，故按卡片构建区间扫描而不是数调用点。
    #[test]
    fn key_display_card_body_never_touches_vk_controls() {
        let src = production_src();
        let start = src
            .find("FeatureCard::new(\"击键回显\"")
            .expect("击键回显卡应存在");
        // 父卡自身的收口是 `INDENT_CARD`（子卡全是 0 缩进），首个命中即父卡末尾。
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
