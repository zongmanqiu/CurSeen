//! 官方虚拟键盘资产的出厂门禁：布局/风格必须分开、可解析、可两两组合。

use std::fs;
use std::path::{Path, PathBuf};

use curseen_ui::core::config::{ParamValue, VirtualKeyboardSettings};
use curseen_ui::modules::virtual_keyboard::asset::{parse_asset, validate_asset};
use curseen_ui::modules::virtual_keyboard::registry::load_catalog;
use curseen_ui::modules::virtual_keyboard::style::StyleState;
use curseen_ui::modules::virtual_keyboard::vk_config::VkConfig;

fn asset_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("assets")
        .join("Keyboard")
}

/// 递归收集目录下指定后缀的 JSON 文本（2026-11-24 起官方资产分家到 `layouts/` 与
/// `styles/` 子文件夹；扫描口径与 `registry::read_json_files` 保持一致）。
fn collect_json_files(dir: &Path, suffix: &str, out: &mut Vec<(String, serde_json::Value)>) {
    let Ok(rd) = fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            collect_json_files(&p, suffix, out);
            continue;
        }
        if p.file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.ends_with(suffix))
        {
            let text = fs::read_to_string(&p).expect("读资产");
            out.push((
                p.file_name().unwrap().to_string_lossy().to_string(),
                serde_json::from_str(&text).expect("资产 JSON"),
            ));
        }
    }
}

fn layouts() -> Vec<(String, serde_json::Value)> {
    let mut out = Vec::new();
    collect_json_files(&asset_dir(), ".layout.json", &mut out);
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

fn styles() -> Vec<(String, serde_json::Value)> {
    let mut out = Vec::new();
    collect_json_files(&asset_dir(), ".style.json", &mut out);
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

#[test]
fn official_mouse_parts_have_no_text() {
    // ★ 2026-11-26 第 35 轮用户要求：「鼠标的组件不要有文字。至少我们官方提供的
    //   不要有文字。以后用户可以自己添加。」——官方布局里**不许**再写 `text`。
    //   （此前写的是占位空格 " "，渲染层会回退到 default_label，于是鼠标上冒出
    //   "LMB / 滚轮上 / 侧键1" 这类字样。）
    //   ★ 2026-11-26 ：判据从「文件名 mouse_*」改成「role 是 mouse.*」——
    //   内置件里出现了键盘+鼠标混排的布局（`game`），按文件名放行等于关掉这格守门。
    for (name, v) in layouts() {
        for row in v["rows"].as_array().expect("rows 数组") {
            for k in row["keys"].as_array().expect("keys 数组") {
                if !str_of(k, "role").starts_with("mouse.") {
                    continue;
                }
                assert!(
                    k.get("text").is_none(),
                    "{name}：官方鼠标件不许带文字（用户可在自己布局里加）：{k}"
                );
            }
        }
    }
}

/// 取一个 JSON 字段的字符串值（缺失或非串 → 空串）。
fn str_of(v: &serde_json::Value, key: &str) -> String {
    v.get(key)
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string()
}

#[test]
fn official_mouse_parts_render_without_text() {
    // 渲染层：鼠标角色没写有效文字时**不回退**到 default_label（图例为空）。
    let catalog = load_catalog(&asset_dir());
    // `game` 是键鼠混排：只对 `mouse.*` 角色断言无字，键盘键照常有图例。
    for layout in ["mouse_1", "game"] {
        let cfg = VkConfig::load_with_catalog(
            &VirtualKeyboardSettings {
                layout: layout.into(),
                style: "map-ddnet".into(),
                ..Default::default()
            },
            &catalog,
        );
        for row in cfg.layout().rows.iter() {
            for key in row.keys.iter() {
                if !key.role.starts_with("mouse.") {
                    continue;
                }
                let label = cfg.resolve_label(key, false, false);
                assert!(
                    label.trim().is_empty(),
                    "{layout} 的鼠标件不该有文字（实际 {label:?}）"
                );
            }
        }
    }
}

#[test]
fn official_vk_assets_are_split_and_valid() {
    let layouts = layouts();
    let styles = styles();
    assert_eq!(
        layouts.len(),
        6,
        "官方布局应有 6 个（ansi_104 / ansi_60 / ansi_60_mouse 紧凑款 / game / game_large / mouse_1 渲染夹具）：{layouts:?}"
    );
    assert_eq!(styles.len(), 9, "官方风格应有 9 个：{styles:?}");

    for (name, v) in &layouts {
        assert_eq!(v["schema"], 1, "{name} schema");
        assert_eq!(v["kind"], "layout", "{name} kind");
        assert!(v.get("tokens").is_none(), "{name} 不该有风格 tokens");
        assert!(v.get("roles").is_none(), "{name} 不该有风格 roles");
        let rows = v["rows"].as_array().expect("rows 数组");
        let widgets = v["widgets"].as_array();
        assert!(
            !rows.is_empty() || widgets.is_some_and(|w| !w.is_empty()),
            "{name} 行与 widget 不能同时为空"
        );
        for row in rows {
            for key in row["keys"].as_array().expect("keys 数组") {
                let role = key["role"].as_str().expect("每个官方键都要写 role");
                assert!(
                    role == "key"
                        || role.starts_with("key.input.")
                        || role.starts_with("key.function.")
                        || role.starts_with("mouse.button.")
                        || role.starts_with("mouse.wheel."),
                    "{name} 的角色 {role} 不在既定前缀内"
                );
            }
        }
    }

    for (name, v) in &styles {
        assert_eq!(v["schema"], 1, "{name} schema");
        assert_eq!(v["kind"], "style", "{name} kind");
        assert!(v.get("rows").is_none(), "{name} 不该有布局 rows");
        assert!(v.get("keys").is_none(), "{name} 不该有逐键 keys");
        assert!(v.get("layout").is_none(), "{name} 不是 bundle");
    }

    for (name, v) in layouts.iter().chain(styles.iter()) {
        let text = serde_json::to_string(v).expect("回写 JSON");
        let asset = parse_asset(&text, name).expect("资产应能解析");
        validate_asset(&asset).unwrap_or_else(|errs| panic!("{name} 校验失败：{errs:?}"));
    }
}

#[test]
fn official_layouts_resolve_with_every_official_style() {
    let catalog = load_catalog(&asset_dir());
    assert_eq!(catalog.layouts.len(), 6);
    assert_eq!(catalog.styles.len(), 9);
    for layout in &catalog.layouts {
        for style in &catalog.styles {
            let s = VirtualKeyboardSettings {
                layout: layout.id.clone(),
                style: style.id.clone(),
                ..Default::default()
            };
            let cfg = VkConfig::load_with_catalog(&s, &catalog);
            // 参数化组件（widget）在组合期展开成额外的行，所以运行时行数 >= JSON 行数。
            assert!(
                cfg.layout().rows.len() >= layout.layout.rows.len(),
                "组合后行数不应少于 JSON：{} < {}",
                cfg.layout().rows.len(),
                layout.layout.rows.len()
            );
            for c in cfg.controls() {
                assert!(
                    !c.label.contains("key.") && !c.label.contains("mouse."),
                    "面板标签不许直接显示角色路径：{}（bind={:?}）",
                    c.label,
                    c.bind
                );
            }
            for row in &cfg.layout().rows {
                for key in &row.keys {
                    assert!(key.w > 0.0 && key.h > 0.0);
                    assert!(!key.role.is_empty());
                    let st = cfg.resolve_style(key, StyleState::Idle);
                    assert!(st.radius >= 0.0 && st.depth >= 0.0);
                }
            }
        }
    }
}

#[test]
fn official_mouse_panel_has_no_keyboard_only_options() {
    let catalog = load_catalog(&asset_dir());
    let cfg = VkConfig::load_with_catalog(
        &VirtualKeyboardSettings {
            layout: "mouse_1".into(),
            style: "ansi_dual".into(),
            ..Default::default()
        },
        &catalog,
    );
    // ★ 2026-11-23 起 style 与 layout 分离：面板只由风格决定，不因当前布局缺某类
    //   零件而隐藏调整入口（换一套布局就能用到的参数，在任何布局下都可改，
    //   覆盖按风格 id 存）。仍然有效的边界只剩「鼠标是 poly 异形轮廓、没有图例」：
    //   文字色/侧壁/圆角即使风格声明了也不画，列出来只会让人以为“调了没反应”。
    let mouse: Vec<&str> = cfg
        .controls()
        .iter()
        .filter(|c| c.owner.key() == "mouse")
        .map(|c| c.label.as_str())
        .collect();
    assert!(mouse.contains(&"键帽色"), "鼠标键帽色应可调：{mouse:?}");
    assert!(mouse.contains(&"描边色"), "鼠标描边应可调：{mouse:?}");
    assert!(mouse.contains(&"按下色"), "按下高亮应可调：{mouse:?}");
    for gone in ["文字色", "侧壁色", "侧壁厚度", "圆角"] {
        assert!(!mouse.contains(&gone), "鼠标卡不该列「{gone}」：{mouse:?}");
    }
    for c in cfg.controls() {
        assert!(
            !c.label.contains("key.") && !c.label.contains("mouse."),
            "面板标签不许直接显示角色路径：{}",
            c.label
        );
    }
}

/// ★ 2026-11-24 风格命名法收敛为两段：`[来源/色系]-[主题]`。名字即结构清单，
/// 门禁按名字机械核对：
/// - 首段：声明 `key.idle.image` 的皮肤风格必须是「皮肤/图片」（2026-11-25 定名
///   「皮肤-ddnet」，首段=素材种类；「图片」保留兼容旧名）；其余按角色组数——
///   「双色」⟺ 声明 key.function，「单色」不得有。立体性不再进名字：side/depth
///   是**按 role** 声明的，同一套风格完全可以平键与立体键并存，写进名字必然以偏概全。
/// - 几何口径（unit/scale/gap/font_size）仍是每个风格「整体」的必备项。
/// - ★ 按压反馈门禁：每个声明角色的按下必须"再怎么也得有效果"——皮肤图（按下整体
///   下移可见）/ 换按下图 / 变色 / 侧壁下沉，至少其一（用户口径 2026-11-24）。
///   下沉幅度已全局化（settings.press_sink，默认 3px），风格文件不再声明 press_sink。
#[test]
fn official_style_names_follow_scheme() {
    let styles = styles();
    assert_eq!(styles.len(), 9, "官方风格应有 9 个：{styles:?}");
    for (name, v) in &styles {
        let display = v["name"].as_str().expect("风格 name");
        let parts: Vec<&str> = display.split('-').collect();
        assert_eq!(
            parts.len(),
            2,
            "{name} 的名字须为 来源/色系-主题 两段：{display}"
        );
        let (family, theme) = (parts[0], parts[1]);
        assert!(!theme.is_empty(), "{name} 主题段不能为空：{display}");

        let roles = v["roles"].as_object().expect("风格 roles");
        for role in roles.keys() {
            assert!(
                role == "key" || role == "key.function" || role == "mouse",
                "{name} 的角色 {role} 超出 key/key.function/mouse"
            );
        }
        assert!(roles.contains_key("key"), "{name} 必须声明 key 角色");
        let has_function = roles.contains_key("key.function");

        // ★ 皮肤声明（2026-11-24，2026-11-25 放宽）：声明了 key.idle.image → 首段须为「皮肤/图片」。
        let has_skin = v["roles"]["key"]["idle"]
            .get("image")
            .is_some_and(|i| i.as_str().is_some_and(|s| !s.trim().is_empty()));
        // ★ 地图图（2026-11-26）：style 级 `tokens.map_image` —— 一张整图当虚拟画布、
        //   每键按位置切一块。这是**第三类**外观来源（既不是整图铺满、也不是纯色），
        //   首段用「地图」标识素材种类，与「皮肤/图片」同一口径。
        let has_map = v["tokens"]
            .get("map_image")
            .and_then(|m| m.as_str())
            .is_some_and(|s| !s.trim().is_empty());
        if has_map {
            assert_eq!(
                family, "地图",
                "{name}：声明了地图图，首段必须是「地图」：{display}"
            );
            // 地图图风格不声明 role 级 image：两者都是「键帽底面交给位图」，
            // 同时声明会争抢同一块键帽底面（谁先谁后说不清）。
            assert!(
                !has_skin,
                "{name}：地图图与角色级皮肤图不能同时声明（两者争抢键帽底面）"
            );
        } else if has_skin {
            assert!(
                matches!(family, "皮肤" | "图片"),
                "{name}：声明了皮肤图，首段必须是「皮肤」或「图片」：{display}"
            );
        } else {
            assert!(
                matches!(family, "单色" | "双色"),
                "{name}：无皮肤图时首段须为 单色|双色：{display}"
            );
            assert_eq!(
                has_function,
                family == "双色",
                "{name}：双色必须且只能多声明 key.function，单色不得有"
            );
        }

        let overall = v["overall"].as_array().expect("风格 overall");
        for field in ["unit", "scale", "gap", "font_size"] {
            assert!(
                overall.iter().any(|f| f.as_str() == Some(field)),
                "{name}：「整体」必须列出 {field}（几何口径）"
            );
        }
        // 非皮肤风格仍必须给统一圆角（皮肤风格圆角免责）。
        // ★ 地图图风格**不再免责**（2026-11-26 用户第 4 条）：位图接管键帽底面后，
        //   圆角由位图自身的圆角遮罩承担（与矢量圆角同一半径），所以它同样要声明。
        if !has_skin {
            assert!(
                v["tokens"].get("radius").is_some(),
                "{name}：tokens.radius 必须显式给出（圆角是每个风格的必备项）"
            );
            assert!(
                overall.iter().any(|f| f.as_str() == Some("radius")),
                "{name}：非皮肤风格「整体」必须列出 radius（统一圆角口径）"
            );
        }

        // ★ 按压反馈门禁（2026-11-24）：皮肤图 / 换图 / 变色 / 侧壁下沉至少其一。
        //   下沉幅度已全局化，风格不再声明 press_sink——皮肤图按下时整图下移即反馈。
        let hex = |s: &str| s.trim().trim_start_matches('#').to_ascii_lowercase();
        let tokens = &v["tokens"];
        let states_fill = v["states"]["pressed"]["fill"].as_str();
        for (role_name, role_v) in roles {
            let idle = role_v.get("idle");
            let pressed = role_v.get("pressed");
            let idle_fill = idle
                .and_then(|p| p.get("fill"))
                .and_then(|f| f.as_str())
                .or_else(|| tokens.get("fill").and_then(|f| f.as_str()));
            let pressed_fill = pressed
                .and_then(|p| p.get("fill"))
                .and_then(|f| f.as_str())
                .or(states_fill);
            let has_image = |state_v: Option<&serde_json::Value>| {
                state_v
                    .and_then(|p| p.get("image"))
                    .is_some_and(|i| i.as_str().is_some_and(|s| !s.trim().is_empty()))
            };
            let pressed_image = has_image(pressed);
            let skin_image = has_image(idle);
            let depth = idle
                .and_then(|p| p.get("depth"))
                .and_then(|d| d.as_f64())
                .unwrap_or(0.0);
            let side_visible = idle
                .and_then(|p| p.get("side"))
                .and_then(|s| s.as_str())
                // ★ 原先拿整串 `ends_with("00")` 当"alpha=00"，把 `#FF0000`
                // 这类合法不透明色误判为不可见（6 位色根本没有 alpha 段）。只有带
                // alpha 的 8 位十六进制才看最后两位。
                .map(|s| {
                    let h = s.trim().trim_start_matches('#');
                    h.len() != 8 || !h[6..].eq_ignore_ascii_case("00")
                })
                .unwrap_or(false);
            let color_change = match (idle_fill, pressed_fill) {
                (Some(a), Some(b)) => hex(a) != hex(b),
                (None, Some(_)) => true,
                _ => false,
            };
            // ★ 地图图（2026-11-26）：地图图的按压反馈走**按下色相偏移**（tokens.press_hue）
            //   ——普通按下色叠层会遮蔽地图纹理（同 role 级皮肤图的口径）。声明了
            //   press_hue 且非 0 即算有反馈；否则地图图按下毫无变化。
            let map_hue = tokens
                .get("press_hue")
                .and_then(|h| h.as_f64())
                .unwrap_or(0.0)
                .abs()
                > f64::EPSILON;
            assert!(
                pressed_image
                    || skin_image
                    || color_change
                    || (side_visible && depth > 0.0)
                    || (has_map && map_hue),
                "{name}：角色 {role_name} 没有任何按压反馈（无皮肤图/换图/变色/侧壁下沉/地图色相偏移）"
            );
        }

        // ★ 地图图（2026-11-26）：声明的图片必须真实存在——缺图的风格会无声回退纯色键帽。
        if has_map {
            let img = v["tokens"]["map_image"].as_str().unwrap_or_default();
            let style_dir = asset_dir().join("styles");
            let named = style_dir.join(v["id"].as_str().unwrap_or("?")).join(img);
            let loose = style_dir.join(img);
            assert!(
                named.is_file() || loose.is_file(),
                "{name}：tokens.map_image 声明的 {img} 不存在（找过 {} 与 {}）",
                named.display(),
                loose.display()
            );
        }

        // ★ 皮肤声明（2026-11-24）：声明的 PNG/SVG 必须真实存在于同名文件夹或 styles 目录——
        //   图片与风格一起发行，缺图的风格在用户面板上会无声回退矢量绘制。
        for (state_key, state_v) in [
            ("idle", v["roles"].get("key").and_then(|r| r.get("idle"))),
            ("idle", v["roles"].get("mouse").and_then(|r| r.get("idle"))),
            (
                "pressed",
                v["roles"].get("key").and_then(|r| r.get("pressed")),
            ),
        ] {
            let Some(img) = state_v
                .and_then(|p| p.get("image"))
                .and_then(|i| i.as_str())
            else {
                continue;
            };
            let style_dir = asset_dir().join("styles");
            let named = style_dir.join(v["id"].as_str().unwrap_or("?")).join(img);
            let loose = style_dir.join(img);
            assert!(
                named.is_file() || loose.is_file(),
                "{name}：{state_key}.image 声明的 {img} 不存在（找过 {} 与 {}）",
                named.display(),
                loose.display()
            );
        }
    }
}
/// ★ 2026-11-25：官方皮肤文件夹里的 SVG 必须声明 viewBox——文档契约「SVG 的
/// 『源像素』= viewBox user unit，resvg 按 viewBox 原生尺寸栅格化」。随包收录的
/// 皮肤-ddnet 五件（PowerPoint 导出）已统一补齐，此门禁防止再收进无 viewBox 的件。
#[test]
fn official_skin_svgs_declare_viewbox() {
    let styles_dir = asset_dir().join("styles");
    let mut checked = 0usize;
    for style in fs::read_dir(&styles_dir).into_iter().flatten().flatten() {
        let dir = style.path();
        if !dir.is_dir() {
            continue;
        }
        for e in fs::read_dir(&dir).into_iter().flatten().flatten() {
            let p = e.path();
            if p.extension().and_then(|x| x.to_str()) != Some("svg") {
                continue;
            }
            let text = fs::read_to_string(&p).expect("读官方皮肤 SVG");
            let open_tag = text.split('>').next().unwrap_or_default();
            assert!(
                open_tag.contains("viewBox="),
                "官方皮肤 SVG 缺 viewBox（源像素口径失守）：{}",
                p.display()
            );
            checked += 1;
        }
    }
    assert!(
        checked >= 5,
        "skin-ddnet 应随包至少 5 个 SVG，实得 {checked}"
    );
}

/// ★ 2026-11-26 ：随包皮肤 SVG **文件自身**必须带署名与许可（Dublin Core），
///   且与同文件夹台账 `素材来源.md` 的行**逐字等值**。
///
/// 为什么要两来源互校而不是只查一边：许可此前只写在台账里，而 PNG 导出早就把
/// Author/License/Source 写进 tEXt「许可随图走」——同一件事两套形状，SVG 这一侧漏了。
/// 用户把单个 SVG 拷走用时，台账不在旁边，署名就丢了。
/// 顺带钉第二条口径：台账里标 ❌ 的件**不许出现在随包目录**（收录口径的机器面）。
#[test]
fn official_skin_svgs_carry_license_metadata() {
    let styles_dir = asset_dir().join("styles");
    let mut checked = 0usize;
    for style in fs::read_dir(&styles_dir).into_iter().flatten().flatten() {
        let dir = style.path();
        if !dir.is_dir() {
            continue;
        }
        let ledger = dir.join("素材来源.md");
        let svgs: Vec<_> = fs::read_dir(&dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().and_then(|x| x.to_str()) == Some("svg"))
            .collect();
        if svgs.is_empty() {
            continue;
        }
        let rows = ledger_rows(&ledger);
        for p in &svgs {
            let name = p.file_name().unwrap().to_string_lossy().to_string();
            let text = fs::read_to_string(p).expect("读官方皮肤 SVG");
            let row = rows
                .iter()
                .find(|r| r.file == name)
                .unwrap_or_else(|| panic!("{name}：台账 {ledger:?} 里没有这一行"));
            assert!(
                row.shipped,
                "{name}：台账标 ❌（{lic}），不收录的件不许随包",
                lic = row.license
            );
            for (tag, want) in [
                ("<dc:creator>", &row.author),
                ("<dc:rights>", &row.license),
                ("<dc:source>", &row.source),
            ] {
                let needle = format!("{}{}{}", tag, want, tag.replace('<', "</"));
                assert!(
                    text.contains(&needle),
                    "{name} 的 SVG 元数据与台账不一致（应为 {needle}）：{}",
                    p.display()
                );
            }
            assert!(
                text.contains("<dc:title>") && text.contains("<metadata>"),
                "{name}：SVG 里没有 metadata/标题（署名要随文件走）"
            );
            checked += 1;
        }
    }
    assert!(
        checked >= 5,
        "应至少核对 5 个带许可元数据的随包 SVG，实得 {checked}"
    );
}

/// 台账行：`| 文件 | 作者 | 许可 | 来源 | 收录 |`（只认表格行，❌ 行也要能读出来）。
struct LedgerRow {
    file: String,
    author: String,
    license: String,
    source: String,
    shipped: bool,
}

fn ledger_rows(path: &std::path::Path) -> Vec<LedgerRow> {
    let text =
        fs::read_to_string(path).unwrap_or_else(|_| panic!("读不到台账：{}", path.display()));
    let mut out = Vec::new();
    for line in text.lines() {
        let l = line.trim();
        if !l.starts_with('|') || !l.ends_with('|') {
            continue;
        }
        let cells: Vec<String> = l
            .trim_matches('|')
            .split('|')
            .map(|c| c.trim().to_string())
            .collect();
        if cells.len() < 5 || cells[0] == "文件" || cells[0].starts_with("---") {
            continue;
        }
        out.push(LedgerRow {
            file: cells[0].clone(),
            author: cells[1].clone(),
            license: cells[2].clone(),
            source: cells[3].clone(),
            shipped: cells[4].starts_with('✅'),
        });
    }
    out
}

// ── ：出厂风格之间的规律性（2026-11-27 用户拍板）───────────────────────
//
// 用户口径：除两套 ddnet 主题外，风格要**分类**，同类的大体 UI 设置相同；
// 数值（尤其颜色）不能各写各的。分类沿名字自带的两档：单色 / 双色。
// 侧壁是**独立的一轴**（用户原话「侧壁与单双色无关，单双色里都可以有个别 style 设侧壁」），
// 所以按"这套风格有没有声明 side"分，不按类别分。

/// ddnet 两套是**贴图系**（皮肤图 / 地图图），不参与"单色/双色"的骨架统一
/// （用户 原话「除了两个 ddnet 主题的 style」）。名单只有这两项是固定的，
/// 其余风格**从磁盘扫描得出**——新增第 10 套会自动进入全部规律门禁，
/// 不再需要手写名单（审计：手写 7 个 id 时新增一套可绕过全部规则）。
const DDNET_STYLES: [&str; 2] = ["skin-ddnet", "map-ddnet"];

fn style_ids_all() -> Vec<String> {
    let mut ids: Vec<String> = styles()
        .into_iter()
        .map(|(file, _)| file.trim_end_matches(".style.json").to_string())
        .collect();
    ids.sort();
    ids
}

fn plain_style_ids() -> Vec<String> {
    let ids: Vec<String> = style_ids_all()
        .into_iter()
        .filter(|id| !DDNET_STYLES.contains(&id.as_str()))
        .collect();
    assert_eq!(
        ids.len(),
        7,
        "非 ddnet 风格应为 7 套（新增/删除要同步分类口径与配套文档）：{ids:?}"
    );
    ids
}

/// 这套风格有没有功能键角色（名字里的「单色/双色」就是按它分的）。
fn style_has_function_role(id: &str) -> bool {
    style_json(id).pointer("/roles/key.function").is_some()
}

/// 这套风格有没有任何角色声明了**不透明侧壁色**（侧壁是独立一轴，与单双色无关）。
fn style_has_side(id: &str) -> bool {
    let v = style_json(id);
    let Some(roles) = v["roles"].as_object() else {
        return false;
    };
    roles.values().any(|role| {
        role.get("idle")
            .and_then(|s| s.get("side"))
            .and_then(|x| x.as_str())
            .map(|s| alpha_of(s) > 0)
            .unwrap_or(false)
    })
}

/// 颜色串的 alpha 字节（六位写法视为不透明）。
fn alpha_of(hex: &str) -> u8 {
    let h = hex.trim().trim_start_matches('#').to_uppercase();
    if h.len() >= 8 {
        u8::from_str_radix(&h[6..8], 16).unwrap_or(255)
    } else {
        255
    }
}

/// 颜色串的感知亮度（0–255），只用于"中性色阶差"判据。
fn luma_of(hex: &str) -> f32 {
    let h = hex.trim().trim_start_matches('#').to_uppercase();
    let byte =
        |i: usize| -> f32 { u8::from_str_radix(&h[i * 2..i * 2 + 2], 16).unwrap_or(0) as f32 };
    if h.len() >= 6 {
        0.299 * byte(0) + 0.587 * byte(1) + 0.114 * byte(2)
    } else {
        0.0
    }
}

const SIDE_ROWS: [&str; 2] = ["侧壁色", "侧壁厚度"];

fn style_json(id: &str) -> serde_json::Value {
    let p = asset_dir().join("styles").join(format!("{id}.style.json"));
    let text = fs::read_to_string(&p).unwrap_or_else(|e| panic!("读 {p:?} 失败：{e}"));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{id}.style.json 解析失败：{e}"))
}

/// 递归收集 JSON 里所有 `#xxx` 颜色串，**带完整路径**——不然分不清
/// `roles.key.idle.fill`（配色祖先）和 `roles.key.pressed.fill`（按下色）。
fn collect_colors(v: &serde_json::Value, path: &str, out: &mut Vec<(String, String)>) {
    match v {
        serde_json::Value::Object(map) => {
            for (k, child) in map {
                let p = if path.is_empty() {
                    k.clone()
                } else {
                    format!("{path}.{k}")
                };
                collect_colors(child, &p, out);
            }
        }
        serde_json::Value::Array(arr) => {
            for (i, child) in arr.iter().enumerate() {
                collect_colors(child, &format!("{path}[{i}]"), out);
            }
        }
        serde_json::Value::String(s) if s.starts_with('#') => {
            out.push((path.to_string(), s.clone()));
        }
        _ => {}
    }
}

fn hex8(s: &str) -> Option<String> {
    let t = s.trim().to_uppercase();
    let body = &t[1..];
    if t.starts_with('#') && body.len() == 6 && body.bytes().all(|b| b.is_ascii_hexdigit()) {
        Some(format!("{t}FF"))
    } else if t.starts_with('#') && body.len() == 8 && body.bytes().all(|b| b.is_ascii_hexdigit()) {
        Some(t)
    } else {
        None
    }
}

/// HSV 色相距离（0..180）。
fn hue_gap(a: f32, b: f32) -> f32 {
    let d = (a - b).abs() % 360.0;
    d.min(360.0 - d)
}

fn hsv_of(hex: &str) -> Option<(f32, f32, f32)> {
    hex8(hex)
        .as_deref()
        .and_then(curseen_ui::core::color::Argb::parse_hex)
        .map(|a| a.to_rgba().to_hsv())
}

/// R2：颜色一律写满八位 `#RRGGBBAA`，字母大写。**九套全管**——这是写法卫生，
/// 与 ddnet 的 UI 豁免无关（两套 ddnet 本来就全八位，这条不会翻它们的红）。
#[test]
fn style_colors_are_eight_digit_hex() {
    for (file, v) in styles() {
        let mut cols = Vec::new();
        collect_colors(&v, "", &mut cols);
        assert!(!cols.is_empty(), "{file} 里一个颜色都没有？判据失效");
        for (path, s) in &cols {
            assert!(
                s.len() == 9 && hex8(s).is_some(),
                "{file} 的 {path} 颜色 {s} 不是八位 #RRGGBBAA（六位数看不出它到底带不带透明）"
            );
            assert_eq!(*s, s.to_uppercase(), "{file} 的 {path} 颜色 {s} 字母没大写");
        }
    }
}

/// R1：`tokens` 与 `roles.key.idle` 同名字段必须等值。写而不等时，被角色盖住的
/// tokens 值是**读不到的死值**——它偏偏是 `control_default` 的取值来源。
/// 角色**不声明**该字段时 tokens 就是唯一来源（面板与渲染同源），无需比较、跳过是对的。
#[test]
fn plain_styles_tokens_agree_with_role_key() {
    for id in plain_style_ids() {
        let s = style_json(&id);
        let (Some(tokens), Some(key)) = (s.get("tokens"), s.pointer("/roles/key/idle")) else {
            panic!("{id} 缺 tokens 或 roles.key.idle");
        };
        for field in ["fill", "text", "border", "side"] {
            let (Some(t), Some(r)) = (tokens.get(field), key.get(field)) else {
                continue;
            };
            let (Some(tv), Some(rv)) = (t.as_str().and_then(hex8), r.as_str().and_then(hex8))
            else {
                continue;
            };
            assert_eq!(
                tv, rv,
                "{id}：tokens.{field}={tv} 与 roles.key.idle.{field}={rv} 矛盾（后者盖住前者）"
            );
        }
        for field in ["depth", "radius", "gap", "font_size", "unit"] {
            let (Some(t), Some(r)) = (tokens.get(field), key.get(field)) else {
                continue;
            };
            assert_eq!(
                t.as_f64(),
                r.as_f64(),
                "{id}：tokens.{field} 与 roles.key.idle.{field} 数值不等"
            );
        }
    }
}

/// R3：几何基准档。`unit` 一律 32（想大用「缩放 / 键帽大小」调，不是每套自己定）、
/// 字号 13–15、圆角 ≤ unit/4（再大被夹成半高＝圆形键，等于偷偷改风格）。
#[test]
fn plain_styles_geometry_defaults_are_in_band() {
    for id in plain_style_ids() {
        let s = style_json(&id);
        let t = s.get("tokens").expect("tokens");
        assert_eq!(
            t["unit"].as_f64(),
            Some(32.0),
            "{id}：unit 必须回到 32 基准档（切风格时键帽不该突然变大）"
        );
        let fs = t["font_size"].as_f64().expect("font_size");
        assert!(
            (13.0..=15.0).contains(&fs),
            "{id}：font_size={fs} 不在 13–15 档内"
        );
        let r = t["radius"].as_f64().expect("radius");
        assert!(
            (0.0..=8.0).contains(&r),
            "{id}：radius={r} 超出 0–8（unit/4）"
        );
    }
}

/// R5：描边色不得等于文字色——同色时键帽轮廓与图例糊在一起。
/// 覆盖**全部角色与全部状态**（idle/pressed/…，含 key.function）： 审计发现旧版只查
/// `key`/`mouse` 的 idle，pressed 与功能键都是盲区。
#[test]
fn plain_styles_border_differs_from_text() {
    for id in plain_style_ids() {
        let s = style_json(&id);
        let Some(roles) = s["roles"].as_object() else {
            panic!("{id} 缺 roles");
        };
        for (role, states) in roles {
            let Some(states) = states.as_object() else {
                continue;
            };
            for (state, st) in states {
                let (Some(b), Some(t)) = (
                    st.get("border").and_then(|x| x.as_str()).and_then(hex8),
                    st.get("text").and_then(|x| x.as_str()).and_then(hex8),
                ) else {
                    continue;
                };
                assert_ne!(
                    b, t,
                    "{id} 的 {role}.{state}：描边色与文字色同为 {b}，轮廓会糊进图例"
                );
            }
        }
    }
}

/// R4：**按下色必须属于该风格自己的配色**。
/// 判据：按下色色相要能在"这套风格已经出现过的非按下颜色"里找到同色相（±25°）的祖先；
/// 低饱和（s<0.15，黑白灰）改为**判色阶差**——加深/提亮本来就是中性色的做法，但不能再
/// 「低饱和即放行」：石墨、银白的按下色全是灰，那样两套恒真、等于没查。
/// 覆盖**全部九套**（两套 ddnet 的鼠标按下色 2026-11-27 已从外来黄收回自身色阶）；
/// 只查 `*.fill`：`pressed.text/border` 不是"按下色"，另有同色/描边门禁。
#[test]
fn plain_styles_press_colors_belong_to_their_palette() {
    for id in style_ids_all() {
        let s = style_json(&id);
        let mut cols = Vec::new();
        collect_colors(&s, "", &mut cols);
        let mut palette: Vec<(f32, f32)> = Vec::new();
        let mut presses: Vec<(String, String)> = Vec::new();
        let mut all: std::collections::BTreeMap<String, String> = std::collections::BTreeMap::new();
        let mut neutral_lumas: Vec<f32> = Vec::new();
        for (path, hex) in &cols {
            all.insert(path.clone(), hex.clone());
            if path.contains("pressed") {
                presses.push((path.clone(), hex.clone()));
            } else if let Some((h, sv, _)) = hsv_of(hex) {
                palette.push((h, sv));
                if sv < 0.15 {
                    neutral_lumas.push(luma_of(hex));
                }
            }
        }
        assert!(
            !palette.is_empty() && !presses.is_empty(),
            "{id}：配色或按下色集合为空"
        );
        for (path, hex) in &presses {
            // 只看"按下色"本体（fill）；文字/描边在 pressed 态允许与 idle 同值。
            if !path.ends_with(".fill") {
                continue;
            }
            let Some((h, sv, _)) = hsv_of(hex) else {
                panic!("{id}：按下色 {hex} 解析失败");
            };
            if sv < 0.15 {
                // 中性按下色：与同角色 idle 的对应字段比色阶差（≥8/255 才算"看得见"）。
                // 没有对应字段（如 states.pressed）时，要求这个灰确实出现在本风格的中性色里。
                let idle_path = path.replace(".pressed.", ".idle.");
                if let Some(idle_hex) = all.get(&idle_path) {
                    let delta = (luma_of(hex) - luma_of(idle_hex)).abs();
                    assert!(
                        delta >= 8.0,
                        "{id}：{path} = {hex} 与 {idle_path} = {idle_hex} 的色阶差 {delta:.1} < 8，按下看不出变化"
                    );
                } else {
                    assert!(
                        neutral_lumas
                            .iter()
                            .any(|l| (l - luma_of(hex)).abs() <= 12.0),
                        "{id}：{path} = {hex} 不在本风格的中性色阶里"
                    );
                }
                continue;
            }
            assert!(
                palette
                    .iter()
                    .any(|(ph, ps)| *ps >= 0.15 && hue_gap(h, *ph) <= 25.0),
                "{id}：{path} = {hex}（色相 {h:.0}°）不属于这套风格自己的配色"
            );
        }
    }
}

/// R6：同类风格的**控件表**（面板实际出的行）逐字相同。
/// 侧壁两行按"这套风格有没有 side"整体增删，与类别无关，所以比较时先摘掉它们，
/// 再单独核对"有侧壁 ⇒ 侧壁色与侧壁厚度成对出现"。
#[test]
fn plain_styles_control_tables_match_within_class() {
    // 先核对声明层：七套的 `overall` 必须逐字相同（含顺序）。面板还会再过滤一道，
    // 所以这条不等于"面板行数相同"——两条都要有，声明漂了当场就知道是谁改的。
    let ids = plain_style_ids();
    let base_overall = style_json(&ids[0])["overall"].clone();
    for id in &ids[1..] {
        assert_eq!(
            base_overall,
            style_json(id)["overall"],
            "{id}：overall 与 {} 不一致",
            ids[0]
        );
    }
    let catalog = load_catalog(&asset_dir());
    let mut table_of = std::collections::BTreeMap::<String, Vec<String>>::new();
    for id in &ids {
        let s = VirtualKeyboardSettings {
            layout: "ansi_104".into(),
            style: id.clone(),
            ..Default::default()
        };
        let cfg = VkConfig::load_with_catalog(&s, &catalog);
        let rows: Vec<String> = cfg
            .controls()
            .iter()
            .map(|c| {
                let owner = match &c.owner {
                    curseen_ui::modules::virtual_keyboard::vk_config::ControlOwner::Basic => {
                        "basic".to_string()
                    }
                    curseen_ui::modules::virtual_keyboard::vk_config::ControlOwner::Overall => {
                        "overall".to_string()
                    }
                    curseen_ui::modules::virtual_keyboard::vk_config::ControlOwner::Role(r) => {
                        format!("role:{r}")
                    }
                };
                format!("{owner}/{}", c.label)
            })
            .collect();
        let sides = rows
            .iter()
            .filter(|r| SIDE_ROWS.iter().any(|s| r.ends_with(s)))
            .count();
        let expect = if style_has_side(id) { 4 } else { 0 };
        assert_eq!(
            sides, expect,
            "{id}：侧壁行应为 {expect} 个（有 side 的角色卡各一对），实得 {sides}"
        );
        table_of.insert(
            id.clone(),
            rows.iter()
                .filter(|r| !SIDE_ROWS.iter().any(|s| r.ends_with(s)))
                .cloned()
                .collect(),
        );
    }
    // 分类从**文件内容**派生（有 key.function = 双色，否则单色）：新风格自动入类，
    // 不再依赖手写名单（审计：新增第 10 套曾可绕过全部规律门禁）。
    let mono: Vec<&String> = ids
        .iter()
        .filter(|id| !style_has_function_role(id))
        .collect();
    let dual: Vec<&String> = ids
        .iter()
        .filter(|id| style_has_function_role(id))
        .collect();
    assert!(
        !mono.is_empty() && !dual.is_empty(),
        "单色/双色两类都得有成员（实得 单色 {} / 双色 {}）",
        mono.len(),
        dual.len()
    );
    for (class, members) in [("单色", &mono[..]), ("双色", &dual[..])] {
        let base = table_of
            .get(members[0].as_str())
            .unwrap_or_else(|| panic!("没算出 {} 的控件表", members[0]));
        for id in &members[1..] {
            let got = table_of.get(id.as_str()).expect("控件表");
            assert_eq!(
                base, got,
                "{class}类：{id} 的面板行与 {} 不一致",
                members[0]
            );
        }
    }
    // 类别之间必须差一张功能键卡，否则"单色/双色"这个分类就是空的
    for id in &mono {
        assert!(
            !table_of[id.as_str()]
                .iter()
                .any(|r| r.contains("key.function")),
            "{id}：单色类不该出现功能键卡"
        );
    }
    for id in &dual {
        assert!(
            table_of[id.as_str()]
                .iter()
                .any(|r| r.contains("key.function")),
            "{id}：双色类必须有功能键卡"
        );
    }
}

/// 面板某行的 `default` 必须等于渲染实际取到的值（无用户覆盖时）。
/// 不等就是"看到 A、画面是 B"：`control_default` 取 tokens 原始声明，而取值口走
/// resolver（含角色覆盖），两边一旦分叉，用户拖的是自己看不见的东西。
#[test]
fn control_default_equals_rendered_value() {
    let catalog = load_catalog(&asset_dir());
    let ids: Vec<String> = styles()
        .into_iter()
        .map(|(f, _)| f.trim_end_matches(".style.json").to_string())
        .collect();
    let mut checked = 0usize;
    for id in &ids {
        let doc = style_json(id);
        let name = doc["name"].as_str().unwrap_or(id).to_string();
        let s = VirtualKeyboardSettings {
            layout: "ansi_104".into(),
            style: id.clone(),
            ..Default::default()
        };
        let cfg = VkConfig::load_with_catalog(&s, &catalog);
        for c in cfg.controls() {
            let cur = cfg.value_of(c);
            let same = match (&c.default, &cur) {
                (ParamValue::Float(a), ParamValue::Float(b)) => (a - b).abs() < 0.001,
                (ParamValue::Color(a), ParamValue::Color(b)) => hex8(a) == hex8(b),
                (a, b) => a == b,
            };
            assert!(
                same,
                "{name}：「{}」的 default={:?} 与渲染取到的 {:?} 不一致",
                c.label, c.default, cur
            );
            checked += 1;
        }
    }
    assert!(checked > 100, "控件行数异常（{checked}），判据可能失效");
}

/// 布局器内嵌的方案 / 整只鼠标模板必须与随包 `layouts/*.layout.json` **逐字段全等**。
///
/// 动机： 把官方方案重新内嵌进 HTML，两条路径（布局器预览 / 运行时资产）描述同一批
/// 布局；当时只有一次性 `temp/m106_presets_check.js` 在比，`temp/` 属一次性区，漂了没人抓
/// 。这里把比对落成常驻门禁：改了磁盘布局忘了重新内嵌，或反过来，当场红。
///
/// 2026-11-29 起分成两份数据：
/// - `PRESETS` = **方案下拉**里的起步模板，只列按键类三套（104 / 60 / 游戏）；
/// - `MOUSE_WHOLE` = 零件库「＋ 整只鼠标」与 `loadPreset` 用的鼠标模板，不进下拉
///   （整只鼠标一键添加，不需要成品布局占位）。
///
/// 2026-12-09 起鼠标造型只存 HTML：磁盘 `layouts/` 仅保留 `mouse_1` 作渲染夹具，
/// `mouse_2/3` 与新增的 `mouse_simple` 不再落盘。因此只对 PRESETS 三套与
/// `MOUSE_WHOLE.mouse_1` 做逐字段同源核对；其余整只鼠标模板是零件库专属数据，
/// 改它们只需重新内嵌 HTML，不需要磁盘文件。
#[test]
fn layouter_embedded_presets_match_official_layouts() {
    let html_path = asset_dir().join("虚拟键鼠布局器.html");
    let html =
        fs::read_to_string(&html_path).unwrap_or_else(|e| panic!("读 {html_path:?} 失败：{e}"));
    let presets = embedded_json(&html, "const PRESETS=", "// __PRESETS_END__", &html_path);
    let presets = presets.as_object().expect("PRESETS 必须是对象");
    let mut ids: Vec<&str> = presets.keys().map(String::as_str).collect();
    ids.sort_unstable();
    assert_eq!(
        ids.join(","),
        "ansi_104,ansi_60,game",
        "方案下拉只列按键类三套（鼠标件由零件库整只添加），实得 {ids:?}"
    );

    let whole = embedded_json(
        &html,
        "const MOUSE_WHOLE=",
        "// __MOUSE_WHOLE_END__",
        &html_path,
    );
    let whole = whole.as_object().expect("MOUSE_WHOLE 必须是对象");
    let mut whole_ids: Vec<&str> = whole.keys().map(String::as_str).collect();
    whole_ids.sort_unstable();
    assert_eq!(
        whole_ids.join(","),
        "mouse_1,mouse_2,mouse_3,mouse_simple",
        "整只鼠标模板应为三套官方 + mouse_simple（图片1.svg），实得 {whole_ids:?}"
    );

    let dir = asset_dir().join("layouts");
    // 只有按键类方案三套 + 唯一鼠标夹具 mouse_1 落盘；其余鼠标模板是零件库专属。
    let disk_backed: Vec<(&str, &serde_json::Value)> = presets
        .iter()
        .map(|(id, v)| (id.as_str(), v))
        .chain(whole.get("mouse_1").map(|v| ("mouse_1", v)))
        .collect();
    for (id, entry) in disk_backed {
        let disk_path = dir.join(format!("{id}.layout.json"));
        let disk = fs::read_to_string(&disk_path)
            .unwrap_or_else(|e| panic!("方案/夹具 {id} 在磁盘上没有对应文件 {disk_path:?}：{e}"));
        let disk: serde_json::Value = serde_json::from_str(&disk).expect("磁盘布局 JSON");
        assert_eq!(
            &entry["doc"], &disk,
            "方案/夹具 {id}：布局器内嵌数据与 {disk_path:?} 不一致（改磁盘后要重新内嵌，或反之）"
        );
        assert_eq!(
            entry["label"].as_str(),
            disk["name"].as_str(),
            "方案/夹具 {id}：内嵌 label 必须取磁盘布局自己的 name"
        );
    }
}

/// 从布局器 HTML 里取出 `const <名字>=` 到结束标记之间的 JSON。
fn embedded_json(html: &str, start: &str, end_marker: &str, path: &Path) -> serde_json::Value {
    let begin = html
        .find(start)
        .map(|i| i + start.len())
        .unwrap_or_else(|| panic!("{path:?} 里找不到 {start}"));
    let end = html[begin..]
        .find(end_marker)
        .map(|i| begin + i)
        .unwrap_or_else(|| panic!("{path:?} 里找不到 {end_marker} 标记"));
    let raw = html[begin..end].trim().trim_end_matches(';').trim();
    serde_json::from_str(raw).unwrap_or_else(|e| panic!("{path:?} 里的 {start} 不是合法 JSON：{e}"))
}
