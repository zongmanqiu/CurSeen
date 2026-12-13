//! 键盘页。
//!
//! 三张**功能父卡**（用户拍板顺序：击键音效提到虚拟键盘之前 —— 音效是
//! "按下去有什么反馈"、与击键回显同族，虚拟键盘是另一件东西，放最后）：
//!
//! ```text
//! [✓] 击键回显 [✓] 击键音效 [✓] 虚拟键盘 [方案 ▾]
//! ├ 位置方位+偏移 ├ 音效下拉 + 音量 ├ 工具布局器 / 皮肤 / 地图-ddnet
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
//! 固定子卡三张：「工具」（**无开关**，布局器、皮肤-ddnet、地图-ddnet 三个入口）、「直播捕获」与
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
/// 直播捕获子卡：画面来源 + 抠图底色 + 浏览器源地址 + 来源尺寸。
///
/// ★ 虚拟键盘卡与键盘桌宠卡共用这一份构造，但**信号各自独立**（按 `target` 分派）：
/// `config.live.*` 与 `config.pet_live.*` 是两份设置，两路直播捕获可同时开、互不串画面。
/// `expanded` 由调用方传**各自的**展开 id，避免两张卡展开态联动。
fn build_live_capture_subcard(
    m: &PanelModel,
    col1_w: i32,
    expanded: Signal<bool>,
    is_pet: bool,
) -> (Element, Element, Signal<bool>) {
    // UI 层不引用 runtime 的 LiveTarget（分层门禁）：纯 bool 决定读哪一组面板信号。
    let live_mode = if is_pet { m.pet_live_mode } else { m.live_mode };
    let live_bg = if is_pet { m.pet_live_bg } else { m.live_bg };
    let live_out_size = if is_pet { m.pet_live_out_size } else { m.live_out_size };
    // 桌面 = 与从前一致；独立窗口 = 键盘搬进 `CurSeen 虚拟键盘` 小窗（窗口捕获 +
    // 色键，矢量重绘不糊）；浏览器源 = 本机 HTTP 服务，桌面不出窗、透明底不用色键。
    // ★ 所有行常显（用户口径）：不按来源隐藏，扫一眼就知道有哪些可调项。
    // 复制按钮的判据是**读回剪贴板**：`copy_text` 失败只落日志、不报错，单看调用
    // 结果会把"没复制上"报成成功（剪贴板被别的程序占着就会这样）。
    // ★ 地址读的是信号（不是构建时的字符串）：首选端口被占、服务顺延后，
    // 信号里是**实际**在用的地址，复制出去的才不会指错端口。
    let copy_url = if is_pet { m.pet_live_url } else { m.live_url };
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
    FeatureCard::new("直播捕获", expanded)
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
                    live_mode,
                    col1_w,
                ))
                // ★ 这里原先有一行「窗口缩放」（0.5–3×）。 用户拍板删掉：
                // 放大键盘已有「键帽大小 / 缩放」这一处，而且它三个呈现面
                // 同吃；两个放大并存只会让人以为"直播捕获的放大也管浏览器源"
                // （实际只管独立窗口），调完还怪画面糊。
                .child(card::option_row(
                    "抠图底色",
                    Element::color_picker_opts(live_bg, ColorPickerOpts::default().alpha(false)),
                    col1_w,
                ))
                // 浏览器源地址**不展示明文**，只留复制按钮（用户口径）：省得手打，
                // 也避免有人照着屏幕抄错协议（直播姬会把裸地址补成 https，画面全空）。
                .child(card::option_row("浏览器源地址", copy_btn, col1_w))
                // 「来源尺寸」= 直播软件里浏览器源该填的宽高。 起帧跟着
                // 页面上报的视口走，照填只为消黑边，不填也不会糊。
                .child(card::option_row(
                    "来源尺寸",
                    Element::label_signal(live_out_size)
                        .font_size(tokens::FONT_MD)
                        .fg(to_color(tokens::TEXT)),
                    col1_w,
                )),
        )
        .build_title_row(col1_w, 0)
}

fn group_cards(sc: &VkSchemeControls, layout: Signal<usize>, col1_w: i32) -> Element {
    let index = sc.index;
    let mut col = Element::col().visible_when(move || layout.get() == index);
    for g in &sc.groups {
        // ★ 惰性正文（`body_fn`）：收起时这棵控件行整棵不建。
        // 闭包要 `'static`，所以**自己拥有**这份行表（`g` 只是借用，不能进闭包）。
        let items = g.items.clone();
        let (title, body, exp) = FeatureCard::new(&g.label, g.expanded)
            .body_fn({
                move || {
                    control_rows(&items, layout, index, col1_w)
            }
            })
            .build_title_row(col1_w, 0);
        col = col.child(title).child(body.visible_when(move || exp.get()));
    }
    col
}

/// 键盘桌宠父卡的正文：五张子卡（组合方案 / 位置 / 视图 / 形象调整 / 键盘风格）＋挂载。
///
/// ★ 抽成自由函数：父卡正文这几百行构造内联会层层缩进，抽成函数后调用处只一行。
/// 曾试过改成惰性 `body_fn`（键盘页 97 → 52 节点），但实测会让「虚拟键盘」卡的
/// 展开态串位、正文整个不建（见 temp/mem-opt 截图），已回退为急切 `.body(...)`。
///
/// ★ 展开信号全部来自模型（`m.expand(...)`：纯查表、幂等），拆函数不影响信号来源。
fn build_keyboard_pet_body(m: &PanelModel, col1_w: i32) -> Element {
    // 父卡展开态：五张子卡的标题与正文都随它显隐。
    let keyboard_pet_expanded = m.expand("keyboard_pet");
    let keyboard_pet_parts_expanded = m.expand("keyboard_pet.parts");
    let keyboard_pet_position_expanded = m.expand("keyboard_pet.position");
    let keyboard_pet_appearance_expanded = m.expand("keyboard_pet.appearance");
    let keyboard_pet_view_expanded = m.expand("keyboard_pet.view");
    let keyboard_pet_style_expanded = m.expand("keyboard_pet.style");
    // 直播捕获：与虚拟键盘卡共用同一份构造，独立展开 id（避免两卡联动）。
    let keyboard_pet_live_expanded = m.expand("keyboard_pet.live");
    let (live_title, live_body, live_exp) = build_live_capture_subcard(
        m,
        col1_w,
        keyboard_pet_live_expanded,
        true,
    );

    // 子卡：形象 + 三类可组合资源，"默认"= 跟随形象 / 布局声明（空串落盘）。
    let (parts_title, parts_body, parts_exp) =
        FeatureCard::new("组合方案", keyboard_pet_parts_expanded)
            .body_fn({
                let mm = m.clone();
                move || {
                    let m = &mm;
                    Element::col()
                        // ★ 五类资产下拉全部绑信号：往对应文件夹丢文件后，目录监听
                        // 在 250ms 对账里重扫并替换选项表，面板不重建就能看到新项。
                        .child(card::choice_row_signal(
                            "形象",
                            m.keyboard_pet_skin_names,
                            m.keyboard_pet_skin,
                            col1_w,
                        ))
                        .child(card::choice_row_signal(
                            "键盘布局",
                            m.keyboard_pet_layout_names,
                            m.keyboard_pet_layout,
                            col1_w,
                        ))
                        .child(card::choice_row_signal(
                            "行为方案",
                            m.keyboard_pet_behavior_names,
                            m.keyboard_pet_behavior,
                            col1_w,
                        ))
                        // ★ 与皮肤/布局/行为同级的三类 DDNet 图集：武器 / 头顶表情 / 粒子。
                        // 各自独立替换，动作调度与皮肤都不读它们的具体文件名。
                        .child(card::choice_row_signal(
                            "武器图集",
                            m.keyboard_pet_weapon_sheet_names,
                            m.keyboard_pet_weapon_sheet,
                            col1_w,
                        ))
                        .child(card::choice_row_signal(
                            "表情图集",
                            m.keyboard_pet_emote_sheet_names,
                            m.keyboard_pet_emote_sheet,
                            col1_w,
                        ))
                        .child(card::choice_row_signal(
                            "粒子图集",
                            m.keyboard_pet_particle_sheet_names,
                            m.keyboard_pet_particle_sheet,
                            col1_w,
                        ))
            }
            })
            .build_title_row(col1_w, 0);

    // 子卡：位置（位置 / 人物与键盘距离 / 水平偏移 / 垂直偏移）。2026-12-09 从父卡散项收拢。
    let (position_title, position_body, position_exp) =
        FeatureCard::new("位置", keyboard_pet_position_expanded)
            .body_fn({
                let mm = m.clone();
                move || {
                    let m = &mm;
                    Element::col()
                        .child(card::choice_row(
                            "位置",
                            model::PLACEMENTS_LABELS
                                .iter()
                                .map(|s| s.to_string())
                                .collect(),
                            m.keyboard_pet_placement,
                            col1_w,
                        ))
                        // 人物与键盘距离（人物高度 %）：负值把键盘叠到脚上（坐姿托键盘）。
                        .child(card::slider_row(
                            "人物键盘距离",
                            m.keyboard_pet_kb_gap,
                            m.keyboard_pet_kb_gap_text,
                            -200.0,
                            200.0,
                            0,
                            col1_w,
                        ))
                        .child(card::slider_row(
                            "水平偏移",
                            m.keyboard_pet_offset_x,
                            m.keyboard_pet_offset_x_text,
                            -25.0,
                            25.0,
                            1,
                            col1_w,
                        ))
                        .child(card::slider_row(
                            "垂直偏移",
                            m.keyboard_pet_offset_y,
                            m.keyboard_pet_offset_y_text,
                            -25.0,
                            25.0,
                            1,
                            col1_w,
                        ))
            }
            })
            .build_title_row(col1_w, 0);

    // 子卡：形象调整（人物比例 / 色相 / Q弹 / 表情）。不落文件，直接写 config。
    let (appearance_title, appearance_body, appearance_exp) =
        FeatureCard::new("形象调整", keyboard_pet_appearance_expanded)
            .body_fn({
                let mm = m.clone();
                move || {
                    let m = &mm;
                    Element::col()
                        .child(card::slider_row(
                            "人物比例",
                            m.keyboard_pet_pet_scale,
                            m.keyboard_pet_pet_scale_text,
                            0.1,
                            5.0,
                            2,
                            col1_w,
                        ))
                        // 活动宽度（2026-12-09）：单位 = 人物可见宽度，默认 3、最高 10；
                        // 决定人物离中央能走多远（钩锁/忍者突进也会落在这个范围里）。
                        .child(card::slider_row(
                            "活动宽度",
                            m.keyboard_pet_activity_width,
                            m.keyboard_pet_activity_width_text,
                            1.0,
                            10.0,
                            0,
                            col1_w,
                        ))
                        // 活动等待（秒）：最后一次键鼠活动后先坐/站这么久才起身/入睡，
                        // 默认与最低都是 5 秒，最高 30 秒。
                        .child(card::slider_row(
                            "活动等待",
                            m.keyboard_pet_wander_wait,
                            m.keyboard_pet_wander_wait_text,
                            5.0,
                            30.0,
                            0,
                            col1_w,
                        ))
                        .child(card::slider_row(
                            "色相旋转",
                            m.keyboard_pet_hue,
                            m.keyboard_pet_hue_text,
                            -180.0,
                            180.0,
                            0,
                            col1_w,
                        ))
                        // Q弹从父卡移入（2026-12-09）：0 = 关闭形变，1~10 速度倍率。
                        .child(card::slider_row(
                            "Q弹速率",
                            m.keyboard_pet_jelly_speed,
                            m.keyboard_pet_jelly_speed_text,
                            0.0,
                            10.0,
                            1,
                            col1_w,
                        ))
                        .child(card::choice_row(
                            "常驻表情",
                            model::KBPET_EYE_LABELS
                                .iter()
                                .map(|s| s.to_string())
                                .collect(),
                            m.keyboard_pet_expression,
                            col1_w,
                        ))
                        // 头顶 16 枚官方 emoticons 符号（唤醒/连击/撞墙/睡眠等）。
                        // ★ 与上面的「常驻表情」不是一回事：那个换眼睛，这个只管头顶符号；
                        // 老标签「游戏表情」太含糊，改名为「头顶表情符号」。
                        .child(card::option_row(
                            "头顶表情符号",
                            Element::checkbox("", m.keyboard_pet_emotes),
                            col1_w,
                        ))
            }
            })
            .build_title_row(col1_w, 0);

    // 子卡：3D旋转（整场景 XYZ 三维旋转，写 config；0/0/0 = 正对画面）。
    // ★ 不叫「键盘视角」：这套旋转同时作用于键盘板与人物，名字必须说清是 3D 旋转。
    let (view_title, view_body, view_exp) =
        FeatureCard::new("3D旋转", keyboard_pet_view_expanded)
            .body_fn({
                let mm = m.clone();
                move || {
                    let m = &mm;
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
                        ))
            }
            })
            .build_title_row(col1_w, 0);

    // 子卡：键盘风格（10 项：键盘比例 + 按键色/按下色/键帽描边/按键文字颜色/按键字大小
    // + 气泡四项；都写 config，空色/0 = 内建默认）。按键色/按下色键鼠统一；气泡四项控气泡。
    // 按键字大小绑 key_font_ratio（0.2~0.8；配置 0=内建默认哨兵，显示换算成默认值）。
    let (style_title, style_body, style_exp) =
        FeatureCard::new("键盘风格", keyboard_pet_style_expanded)
            .body_fn({
                let mm = m.clone();
                move || {
                    let m = &mm;
                    Element::col()
                        // 键帽大小（2026-12-11）：画布 px 直控每格尺寸——板宽=内容×格尺寸，
                        // 键帽字=格×按键字比例、鼠标件同格派生，换布局键帽大小不变。
                        .child(card::slider_row(
                            "键帽大小",
                            m.keyboard_pet_key_size,
                            m.keyboard_pet_key_size_text,
                            6.0,
                            72.0,
                            0,
                            col1_w,
                        ))
                        .child(card::color_row(
                            "按键颜色",
                            m.keyboard_pet_key_fill,
                            col1_w,
                        ))
                        .child(card::color_row(
                            "按下颜色",
                            m.keyboard_pet_key_pressed,
                            col1_w,
                        ))
                        .child(card::color_row(
                            "键帽描边",
                            m.keyboard_pet_key_border,
                            col1_w,
                        ))
                        .child(card::color_row(
                            "按键文字颜色",
                            m.keyboard_pet_key_text,
                            col1_w,
                        ))
                        .child(card::slider_row(
                            "按键字大小",
                            m.keyboard_pet_key_font,
                            m.keyboard_pet_key_font_text,
                            0.2,
                            0.8,
                            2,
                            col1_w,
                        ))
                        .child(card::color_row(
                            "气泡颜色",
                            m.keyboard_pet_bubble_fill,
                            col1_w,
                        ))
                        .child(card::slider_row(
                            "气泡字大小",
                            m.keyboard_pet_bubble_font,
                            m.keyboard_pet_bubble_font_text,
                            12.0,
                            40.0,
                            0,
                            col1_w,
                        ))
                        .child(card::color_row(
                            "气泡文字颜色",
                            m.keyboard_pet_bubble_text,
                            col1_w,
                        ))
                        .child(card::color_row(
                            "气泡描边颜色",
                            m.keyboard_pet_bubble_border,
                            col1_w,
                        ))
            }
            })
            .build_title_row(col1_w, 0);

    // 父卡正文只挂子卡（子卡因此继承父卡 body_indent 的缩进）。
    // 2026-12-09：原父卡里的"缩放 / 位置 / 偏移 / Q弹"四行已按职责收进三张子卡——
    // 位置类归「位置尺寸」、Q弹归「形象调整」、总缩放删除改人物/键盘各自比例。

    let mut pet_body = Element::col();
    // 直播捕获排第一（2026-12-13 用户口径）：桌宠的主用途就是直播出画，展开卡先看到它。
    // 与虚拟键盘卡同款——缩进继承父卡、展开态独立（`keyboard_pet.live`）。
    pet_body = pet_body
        .child(live_title.visible_when(move || keyboard_pet_expanded.get()))
        .child(live_body.visible_when(move || {
            keyboard_pet_expanded.get() && live_exp.get()
        }))
        .child(parts_title.visible_when(move || keyboard_pet_expanded.get()))
        .child(parts_body.visible_when(move || {
            keyboard_pet_expanded.get() && parts_exp.get()
        }))
        .child(position_title.visible_when(move || keyboard_pet_expanded.get()))
        .child(position_body.visible_when(move || {
            keyboard_pet_expanded.get() && position_exp.get()
        }))
        // 3D旋转紧跟「位置」：两者都是作用在**整块场景**上的全局变换（2026-12-09 口径）。
        .child(view_title.visible_when(move || keyboard_pet_expanded.get()))
        .child(view_body.visible_when(move || {
            keyboard_pet_expanded.get() && view_exp.get()
        }))
        .child(appearance_title.visible_when(move || keyboard_pet_expanded.get()))
        .child(appearance_body.visible_when(move || {
            keyboard_pet_expanded.get() && appearance_exp.get()
        }))
        .child(style_title.visible_when(move || keyboard_pet_expanded.get()))
        .child(style_body.visible_when(move || {
            keyboard_pet_expanded.get() && style_exp.get()
        }));

    pet_body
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
    // 键盘桌宠：独立模块、独立卡片（用户口径：形象不一定是猫，不叫键盘猫）。
    let keyboard_pet_expanded = m.expand("keyboard_pet");
    let vk_basic_expanded = m.expand("virtual_keyboard.basic");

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
        .body_fn({
            let mm = m.clone();
            move || {
                let m = &mm;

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
                            // 三行：布局器（摆零件导出 layout.json）、皮肤-ddnet
                            // （裁切键帽 PNG 存回 styles/skin-ddnet/）、地图-ddnet
                            // （解析官网 .map 导出选区 PNG 存回 styles/map-ddnet/）。都不是参数面，
                            // 导出丢回资产目录，面板刷新即生效，不用重编译。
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
                            // ── 直播捕获（子卡）：构造抽成自由函数，与「键盘桌宠」卡共用。
                            // 底层 `config.live.*` 是键盘页全局一份设置（frame.rs 把虚拟键盘与桌宠
                            // 一起画进同一张直播画布），两处只是同一组设置的面板入口。
                            let (sub_title, sub_body, sub_exp) = build_live_capture_subcard(
                                m,
                                col1_w,
                                m.expand("virtual_keyboard.live"),
                                false,
                            );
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
                                            //
                                            // ★ 只建**当前方案**那一份：`vk_controls` 里**每个方案各一份**
                                            // 控件（出厂 5 个方案 → 5 份卡片行），而屏上只会显示当前方案的
                                            // 那一份——其余 4 份是纯浪费（每份几十个节点，白占内存）。
                                            // 对不上当前方案的直接给一片零尺寸叶子：不建节点、不占位。
                                            //
                                            // 切方案时 `vk_controls` 整表重建（见 `model::apply`），这份
                                            // 跟着重建——屏上看到的内容与从前**逐像素一致**。
                                            .child({
                                                let basic_layout = m.vk_layout;
                                                Element::host_signal(m.vk_controls, move |sc| {
                                                    if sc.index != basic_layout.get() {
                                                        return Element::leaf().width(0).height(0);
                                                    }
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
                            // ★ 同上：只建当前方案那一份，其余方案的分组卡不建节点。
                            let group_layout = m.vk_layout;
                            col.child(Element::host_signal(m.vk_controls, move |sc| {
                                if sc.index != group_layout.get() {
                                    return Element::leaf().width(0).height(0);
                                }
                                group_cards(&sc, group_layout, col1_w)
                            }))
        
        }
        })
        .build_title_row(col1_w, card::INDENT_CARD);
    content = content
        .child(vk_title)
        .child(vk_body.visible_when(move || vk_exp.get()));

    // ── 键盘桌宠（PNG 图层式形象；换形象 = 换 assets/KeyboardPet/skins/ 下一张 PNG）──
    //
    // 父卡只放两项常用参数（宽度 / 位置）；形象与动作/布局/样式统一收进「组合方案」
    // 子卡——用户拍板"形象属于组合方案"，且四类下拉各自对应一类资产文件夹。
    // 切割方案已固化进程序（8×4 网格百分比切图），不再出现在下拉里。
    // 它与虚拟键盘是**两个模块**，不能挂在虚拟键盘卡正文里
    // （`key_display_card_body_never_touches_vk_controls` 同类约束）。
    // ★ 子卡挂进父卡 `pet_body`：这是"和虚拟键盘的直播捕获同款缩进"的正解。
    // 整块（含五张子卡的构造）集中在 `build_keyboard_pet_body`（急切调用）。
    // build_title_row 的标题行永远不缩进（card.rs 明确），子卡的缩进只有一条来源——
    // 挂在父卡正文里、继承父卡 body_indent=INDENT_CARD 的 24px 前导叶子。上一版把子卡
    // 挂在 content 上（与父卡标题平级），改子卡自己的 body_indent 完全无效（用户报的 bug）。
    // 子卡的可见性用 `keyboard_pet_expanded`（= 父卡 build_title_row 返回的同一个信号）。

    // ★ 父卡正文急切构建（`.body(...)`）：五张子卡的标题行与正文连同挂载一起在
    // 自由函数 `build_keyboard_pet_body` 里。曾试过惰性 `body_fn` 省约 0.26MB，
    // 但实测让「虚拟键盘」卡展开态串位、正文不建，已回退。
    // 子卡的展开信号来自模型（`m.expand(...)`，纯查表、幂等），拆分不影响信号来源。
    let (keyboard_pet_title, keyboard_pet_body, keyboard_pet_exp) =
        FeatureCard::new("键盘桌宠 - Tee", keyboard_pet_expanded)
            .switch(m.keyboard_pet_enabled)
            .body(build_keyboard_pet_body(m, col1_w))
            .build_title_row(col1_w, card::INDENT_CARD);
    content = content
        .child(keyboard_pet_title)
        .child(keyboard_pet_body.visible_when(move || keyboard_pet_exp.get()));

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

    /// ★ 回归（全仓审查发现）：风格分组卡的挂载必须**恰好一处**——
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

    /// 键盘桌宠是**独立模块**：卡片必须自带开关、能选形象，且正文不得引用虚拟键盘信号。
    /// ★ 子卡缩进正解（用户报"依然没缩进"两轮）：子卡必须挂进父卡 body（pet_body），
    /// 继承父卡 body_indent=INDENT_CARD 的缩进——标题行自己不缩进，改子卡的 body_indent
    /// 完全无效。此测试钉死：6 张子卡的 title/body 挂载都在 `build_keyboard_pet_body`
    /// 的 `pet_body` 里，且用模型里的展开信号（`m.expand(...)`，与全页同源）。
    ///
    /// ★ 父卡正文走急切 `.body(...)`：构造集中在自由函数 `build_keyboard_pet_body`。
    /// 曾改成惰性 `body_fn`（键盘页 97 → 52 节点）导致虚拟键盘卡正文变空，已回退；
    /// 本测试钉死 6 张子卡仍挂在父卡 pet_body 内（缩进正确），不因回退而散落。
    #[test]
    fn keyboard_pet_subcards_are_mounted_inside_parent_body() {
        let src = production_src();
        let fn_start = src
            .find("fn build_keyboard_pet_body")
            .expect("键盘桌宠正文应抽成自由函数（惰性构建用）");
        let pet_body_start = src[fn_start..]
            .find("let mut pet_body")
            .expect("父卡 pet_body 应存在")
            + fn_start;
        let pet_body_end = src[pet_body_start..]
            .find("\n    pet_body\n}")
            .expect("自由函数应以 pet_body 收口")
            + pet_body_start;
        let mount_zone = &src[pet_body_start..pet_body_end];
        for sub in [
            "parts_title",
            "position_title",
            "view_title",
            "appearance_title",
            "style_title",
            "live_title",
        ] {
            assert!(
                mount_zone.contains(&format!(".child({sub}")),
                "子卡 {sub} 必须挂在父卡 pet_body 内（继承缩进）"
            );
        }
        // 父卡走**急切**正文：曾改惰性 body_fn 导致虚拟键盘卡正文变空，已回退。
        let parent = src
            .find("FeatureCard::new(\"键盘桌宠 - Tee\"")
            .expect("键盘桌宠父卡应存在");
        assert!(
            src[parent..].contains(".body(build_keyboard_pet_body(m, col1_w))"),
            "键盘桌宠父卡正文应急切构建（.body），不用 body_fn（曾致虚拟键盘卡正文变空）"
        );
        // 父卡正文确实用 INDENT_CARD（缩进叶子来源）。
        assert!(
            src[parent..].contains(".build_title_row(col1_w, card::INDENT_CARD)"),
            "父卡 body_indent 应为 INDENT_CARD（子卡缩进的来源）"
        );
    }

    #[test]
    fn keyboard_pet_card_owns_its_switch_and_never_touches_vk_signals() {
        let src = production_src();
        let start = src
            .find("FeatureCard::new(\"键盘桌宠 - Tee\"")
            .expect("键盘桌宠卡应存在");
        let end = src[start..]
            .find(".build_title_row(col1_w, card::INDENT_CARD)")
            .expect("键盘桌宠卡构建收口应存在");
        let body = &src[start..start + end];
        assert!(
            body.contains(".switch(m.keyboard_pet_enabled)"),
            "键盘桌宠卡必须自带开关（模块自治，不借虚拟键盘的开关）"
        );
        assert!(
            !body.contains("m.keyboard_pet_skin"),
            "形象下拉已按用户拍板移入「组合方案」子卡，父卡不应再有"
        );
        assert!(
            !body.contains("m.vk_"),
            "键盘桌宠卡正文不得引用虚拟键盘的控件信号"
        );
    }

    #[test]
    fn keyboard_pet_parts_subcard_exposes_only_real_asset_choices() {
        let src = production_src();
        let start = src
            .find("FeatureCard::new(\"组合方案\"")
            .expect("键盘桌宠「组合方案」子卡应存在");
        let end = src[start..]
            // ★ 子卡缩进已改为 0（与别的模块一致），收口锚点同步用 0；
            // 父卡才用 INDENT_CARD——这里找的是"组合方案"子卡自身的收口。
            .find(".build_title_row(col1_w, 0)")
            .expect("组合方案子卡构建收口应存在");
        let body = &src[start..start + end];
        for (signal, label) in [
            ("m.keyboard_pet_skin", "形象"),
            ("m.keyboard_pet_layout", "键盘布局"),
            ("m.keyboard_pet_behavior", "行为方案"),
            ("m.keyboard_pet_weapon_sheet", "武器图集"),
            ("m.keyboard_pet_emote_sheet", "表情图集"),
            ("m.keyboard_pet_particle_sheet", "粒子图集"),
        ] {
            assert!(body.contains(signal), "组合方案子卡缺 {label} 下拉");
        }
        for (signal, label) in [
            ("m.keyboard_pet_slice", "切割"),
            ("m.keyboard_pet_action", "动作"),
            ("m.keyboard_pet_style", "样式"),
        ] {
            assert!(
                !body.contains(signal),
                "{label} 已固化/改 UI 卡片，不应再出现在组合方案子卡"
            );
        }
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
