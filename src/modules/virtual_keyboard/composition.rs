//! 布局 + 风格 → 运行时几何与外观。
//!
//! 组合只做一次：布局行/键转成运行时 `Layout`，风格交给 `StyleResolver` 查表。
//! 固定风格 bundle 不再看全局风格选择；普通布局才把选中的风格套上去。

use crate::core::config::VirtualKeyboardSettings;

use super::asset::{sample_path, LayoutBody, StyleBody};
use super::layout::{self, KeyDef, Layout, Row};
use super::registry::{AssetSource, LayoutEntry, VkCatalog};
use super::style::{default_role, StyleResolver};

/// 一次组合的产物。每帧只克隆 `Rc<VkComposition>`，不重复解析资产。
#[derive(Debug, Clone)]
pub struct VkComposition {
    pub layout: Layout,
    pub style: StyleBody,
    pub layout_id: String,
    pub style_id: String,
    /// bundle 的作者固定风格：有值时 UI 不显示风格下拉。
    pub fixed_layout: Option<String>,
    /// 风格文件所在目录（皮肤 `image` 相对它解析）：磁盘风格取该文件父目录；
    /// bundle 的内嵌风格取布局文件父目录；纯内置回退 None（皮肤不可用）。
    pub style_dir: Option<std::path::PathBuf>,
}

impl VkComposition {
    pub fn resolver(&self, overrides: &super::style::StyleOverrides) -> StyleResolver {
        StyleResolver::from_body(&self.style, overrides)
    }
}

/// 从 catalog 里选布局与风格。任何缺项都落到一个可画的空键盘，不 panic。
pub fn compose(catalog: &VkCatalog, settings: &VirtualKeyboardSettings) -> VkComposition {
    let entry = catalog
        .layout(&settings.layout)
        .or_else(|| catalog.layouts.first());
    let Some(entry) = entry else {
        return VkComposition {
            layout: Layout {
                id: settings.layout.clone(),
                label: settings.layout.clone(),
                rows: Vec::new(),
                backdrop: None,
                indicator: None,
                outline: false,
            },
            style: StyleBody::default(),
            layout_id: settings.layout.clone(),
            style_id: "curseen_default".into(),
            fixed_layout: None,
            style_dir: None,
        };
    };
    let layout = layout_of(entry);
    let (style, style_id, fixed_layout, style_dir) = if let Some(embedded) = &entry.embedded_style {
        // bundle：风格内嵌在布局文件里，皮肤相对布局文件所在目录解析。
        (
            embedded.clone(),
            entry.id.clone(),
            Some(entry.id.clone()),
            source_dir(&entry.source),
        )
    } else {
        // 布局的旧 `outline` 字段已废弃：颜色完全归 style 管（包括 fill），
        // 布局只提供位置/大小/形状/文字，不再干预填色。
        let requested_style = settings.style.clone();
        let style_entry = catalog
            .style(&requested_style)
            .or_else(|| catalog.style("curseen_default"));
        // 回退后必须使用实际生效的 ID 读取覆盖/图片目录，不能继续拿缺失 ID。
        let style_id = style_entry.map(|s| s.id.clone()).unwrap_or(requested_style);
        let style = style_entry.map(|s| s.body.clone()).unwrap_or_default();
        let dir = style_entry.and_then(|s| source_dir(&s.source));
        (style, style_id, None, dir)
    };
    VkComposition {
        layout,
        style,
        layout_id: entry.id.clone(),
        style_id,
        fixed_layout,
        style_dir,
    }
}

/// 磁盘资产 → 所在目录；内置回退无文件 → None。
fn source_dir(src: &AssetSource) -> Option<std::path::PathBuf> {
    match src {
        AssetSource::Disk(p) | AssetSource::Legacy(p) => p.parent().map(|p| p.to_path_buf()),
        AssetSource::Builtin => None,
    }
}

fn layout_of(entry: &LayoutEntry) -> Layout {
    let mut layout = Layout {
        id: entry.id.clone(),
        label: entry.name.clone(),
        rows: rows_of(&entry.layout),
        backdrop: entry.layout.backdrop.as_ref().map(|bd| layout::Backdrop {
            x: bd.x,
            y: bd.y,
            w: bd.w,
            h: bd.h,
            radius: bd.radius,
            role: bd.role.clone().unwrap_or_else(|| "key".to_string()),
            poly: bd.path.as_ref().map(sample_path).or_else(|| {
                bd.poly
                    .as_ref()
                    .map(|vs| vs.iter().map(|[x, y]| (*x, *y)).collect())
            }),
        }),
        indicator: None,
        outline: entry.layout.outline,
    };
    // 参数化组件（如鼠标）在此展开成键/底盘/方向指示：JSON 只存参数，顶点运行时算。
    if !entry.layout.widgets.is_empty() {
        let widgets: Vec<super::widget::WidgetDef> = entry
            .layout
            .widgets
            .iter()
            .map(|w| super::widget::WidgetDef {
                kind: w.kind.clone(),
                at: (w.at[0], w.at[1]),
                w: w.w,
                h: w.h,
                taper: w.taper,
                wheel_w: w.wheel_w,
                wheel_h: w.wheel_h,
                button_round: w.button_round,
                direction: w.direction.clone(),
            })
            .collect();
        super::widget::expand_into_layout(&widgets, &mut layout);
    }
    // 布局级独立指示器（见 asset::IndicatorDoc）：编辑器导出的纯 poly 布局走这条路。
    // 与 widget 展开的指示器并存时以独立字段为准，让"直接改 JSON 图形"能覆盖默认值。
    if let Some(ind) = &entry.layout.indicator {
        layout.indicator = if ind.style == "none" {
            None
        } else {
            Some(layout::DirectionIndicator {
                at: (ind.at[0], ind.at[1]),
                size: ind.size,
                style: ind.style.clone(),
                role: ind.role.clone().unwrap_or_else(|| "mouse.body".into()),
            })
        };
    }
    layout
}

fn rows_of(body: &LayoutBody) -> Vec<Row> {
    let mut rows = Vec::with_capacity(body.rows.len());
    for row in &body.rows {
        let mut keys = Vec::with_capacity(row.keys.len());
        for key in &row.keys {
            let Some(code) = layout::parse_code(&key.code) else {
                continue;
            };
            let base = key.text.clone().unwrap_or_default();
            let shift = key.shift_text.clone().unwrap_or_else(|| base.clone());
            keys.push(KeyDef {
                id: key.effective_id().to_string(),
                code,
                role: key
                    .role
                    .clone()
                    .unwrap_or_else(|| default_role(code).to_string()),
                w: key.w.max(0.05),
                h: key.h.max(0.05),
                pad: key.pad.max(0.0),
                base,
                shift,
                caps: key.caps,
                radius: key.radius,
                at: key.at.map(|[x, y]| (x, y)),
                poly: key.path.as_ref().map(sample_path).or_else(|| {
                    key.poly
                        .as_ref()
                        .map(|vs| vs.iter().map(|[x, y]| (*x, *y)).collect())
                }),
                italic: key.italic.unwrap_or(false),
            });
        }
        rows.push(Row { keys });
    }
    rows
}

/// 面板要展示的角色组：**风格声明过就全部列出**。
///
/// style 与 layout 是两个独立资产：风格天生覆盖所有按键和鼠标，不能因为当前布局
/// 恰好没用到某个角色就把调整入口藏掉——用户换布局后不该重新找控件。
pub fn roles_of(_catalog: &VkCatalog, composition: &VkComposition) -> Vec<String> {
    let mut roles: Vec<String> = composition.style.roles.keys().cloned().collect();
    // 面板顺序按用户认得的类别走（字母 → 数字 → 标点 → 小键盘 → 功能 → 鼠标），
    // 不按 role 字符串字典序（那会把「功能键」排到「字母键」前面）。
    roles.sort_by_key(|role| (role_rank(role), role.clone()));
    roles
}

fn role_rank(role: &str) -> u8 {
    // 面板顺序按用户认得的类别走：按键(父) → 各输入类 → 功能键(含其叶子) → 鼠标恒最后。
    // ★ `key` 必须显式排在前面：它落进 `_ => 100` 时会跑到 mouse 后面，
    // 用户就看到「鼠标卡在功能键和按键中间」这种莫名其妙的卡片顺序。
    // ★ 叶子角色（`key.function.escape` 等）要按最长已知前缀取 rank，否则也会落到
    // 100 而跑到 mouse 后面。
    if role == "key" {
        return 0;
    }
    if let Some(rest) = role.strip_prefix("key.input") {
        return match rest {
            ".alpha" => 2,
            ".digit" => 3,
            ".punctuation" => 4,
            ".numpad" => 5,
            _ => 1,
        };
    }
    if role.starts_with("key.function") {
        return 6;
    }
    match role {
        "mouse" => 90,
        "mouse.button" => 91,
        "mouse.wheel" => 92,
        "mouse.body" => 93,
        _ if role.starts_with("mouse.") => 94,
        _ => 50, // 未知角色排在键类之后、鼠标之前
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::virtual_keyboard::registry::load_catalog;
    use std::fs;
    use std::path::PathBuf;

    fn temp_dir(label: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("curseen-vk-comp-{}-{label}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("临时目录");
        dir
    }

    #[test]
    fn roles_come_only_from_style_and_must_be_used_by_layout() {
        let dir = temp_dir("roles");
        fs::write(
            dir.join("board.layout.json"),
            r##"{"schema":1,"kind":"layout","id":"board","name":"B","rows":[{"keys":[
              {"code":"A","role":"key.input.alpha"},
              {"code":"Esc","role":"key.function.escape"}
            ]}]}"##,
        )
        .expect("写布局");
        fs::write(
            dir.join("s.style.json"),
            r##"{"schema":1,"kind":"style","id":"s","name":"S","roles":{
              "key.input":{"idle":{"fill":"#FF0000FF"}},
              "key.function.escape":{"idle":{"fill":"#00FF00FF"}},
              "mouse.button":{"idle":{"fill":"#0000FFFF"}}
            }}"##,
        )
        .expect("写风格");
        let c = load_catalog(&dir);
        let s = VirtualKeyboardSettings {
            layout: "board".into(),
            style: "s".into(),
            ..Default::default()
        };
        let comp = compose(&c, &s);
        let roles = super::roles_of(&c, &comp);
        // 风格声明过的全部列出，不再按布局过滤（mouse.button 虽未被布局使用也要在）。
        assert_eq!(
            roles,
            vec!["key.input", "key.function.escape", "mouse.button"]
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn fixed_bundle_keeps_its_own_style() {
        let dir = temp_dir("fixed");
        fs::write(
            dir.join("fixed.json"),
            r##"{
              "schema":1,"kind":"keyboard","id":"fixed","name":"Fixed",
              "layout":{"rows":[{"keys":[{"code":"A","text":"A"}]}]},
              "style":{"tokens":{"fill":"#112233FF"}}
            }"##,
        )
        .expect("写文件");
        let c = load_catalog(&dir);
        let s = VirtualKeyboardSettings {
            layout: "fixed".into(),
            ..Default::default()
        };
        let comp = compose(&c, &s);
        assert_eq!(comp.fixed_layout.as_deref(), Some("fixed"));
        assert_eq!(comp.style.tokens.fill.as_deref(), Some("#112233FF"));
        assert_eq!(comp.layout.rows[0].keys[0].role, "key.input.alpha");
        let _ = fs::remove_dir_all(&dir);
    }

    /// ★ 独立 indicator 让纯 poly 布局也带方向提示，且覆盖 widget 默认值。
    #[test]
    fn standalone_indicator_overrides_widget_and_supports_none() {
        let dir = temp_dir("indicator");
        fs::write(
            dir.join("m.layout.json"),
            r##"{
              "schema":1,"kind":"layout","id":"m","name":"M",
              "rows":[],
              "widgets":[{"kind":"mouse","w":6,"h":8,"direction":"arrow"}],
              "indicator":{"at":[3,5],"size":2.2,"style":"dot","role":"mouse.body"}
            }"##,
        )
        .expect("写布局");
        let c = load_catalog(&dir);
        let s = VirtualKeyboardSettings {
            layout: "m".into(),
            ..Default::default()
        };
        let comp = compose(&c, &s);
        let ind = comp.layout.indicator.expect("应有独立指示器");
        assert_eq!(ind.style, "dot", "独立字段应覆盖 widget 的 arrow");
        assert_eq!(ind.at, (3.0, 5.0));
        let _ = fs::remove_dir_all(&dir);

        let dir2 = temp_dir("indicator_none");
        fs::write(
            dir2.join("m.layout.json"),
            r##"{
              "schema":1,"kind":"layout","id":"m","name":"M",
              "rows":[{"keys":[{"code":"A"}]}],
              "indicator":{"at":[0,0],"size":1,"style":"none"}
            }"##,
        )
        .expect("写布局");
        let c2 = load_catalog(&dir2);
        let comp2 = compose(&c2, &s);
        assert!(
            comp2.layout.indicator.is_none(),
            "style=none 应等价于不画指示器"
        );
        let _ = fs::remove_dir_all(&dir2);
    }

    #[test]
    fn plain_layout_uses_selected_style_body() {
        let dir = temp_dir("plain");
        fs::write(
            dir.join("board.layout.json"),
            r##"{
              "schema":1,"kind":"layout","id":"board","name":"Board",
              "rows":[{"keys":[{"code":"A","text":"A"}]}]
            }"##,
        )
        .expect("写布局");
        let c = load_catalog(&dir);
        let s = VirtualKeyboardSettings {
            layout: "board".into(),
            ..Default::default()
        };
        let comp = compose(&c, &s);
        assert_eq!(comp.fixed_layout, None);
        assert_eq!(comp.style_id, "curseen_default");
        let r = comp.resolver(&Default::default());
        assert!((r.gap() - 0.0).abs() < 1e-6);
        let _ = fs::remove_dir_all(&dir);
    }
}
