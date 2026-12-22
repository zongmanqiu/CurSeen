//! 极简行为配方的常驻门禁：HTML 编辑器已退役；配方只覆盖触发权重；
//! 随包文档必须列出全部内置动作，避免“说明一套、引擎另一套”。

use std::fs;
use std::path::{Path, PathBuf};

fn main_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn temp_root(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("curseen-recipe-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("behaviors")).expect("建临时行为目录");
    fs::copy(
        main_root().join("assets/Keyboard/behaviors/default.json"),
        root.join("behaviors/default.json"),
    )
    .expect("复制日常作为继承基础");
    root
}

#[test]
fn html_behavior_editor_is_retired() {
    let root = main_root();
    assert!(
        !root.join("assets/Keyboard/Tee 行为编辑器.html").exists(),
        "Tee 行为编辑器 HTML 应已退役，改为面板内原生权重配方编辑"
    );
    let paths = include_str!("../src/core/paths.rs");
    assert!(
        !paths.contains("kbpet_behavior_editor_html"),
        "paths.rs 不应再保留已删除 HTML 的路径函数"
    );
    let page = include_str!("../src/ui/pages/key_display.rs");
    assert!(
        !page.contains("打开 Tee 行为编辑器"),
        "原生面板不应再打开 HTML 编辑器"
    );
    assert!(
        page.contains("choice_row_signal_with_indent(\n                            \"行为方案\""),
        "行为方案在原生面板里必须仍是下拉选择"
    );
    assert!(
        !page.contains("build_behavior_recipe_rows")
            && !page.contains("试一下")
            && !page.contains("keyboard_pet_recipe_text"),
        "面板不应出现配方输入框、保存或试看按钮：UI 只保留方案下拉"
    );
}

#[test]
fn recipe_only_overrides_trigger_weights_and_inherits_actions() {
    let root = temp_root("override");
    let text = r#"{"schema":2,"based_on":"default","weights":{"mood-hearts":50,"wave":0}}"#;
    let ids = curseen_ui::modules::keyboard_pet::validate_recipe(&root, text)
        .expect("合法配方应通过校验");
    assert_eq!(ids, vec!["mood-hearts", "wave"]);
    fs::write(root.join("behaviors/my-recipe.json"), text).expect("写临时配方");
    assert_eq!(
        curseen_ui::modules::keyboard_pet::action_weight(&root, "my-recipe", "mood-hearts"),
        Some(50),
        "配方中的权重应覆盖基础方案"
    );
    assert_eq!(
        curseen_ui::modules::keyboard_pet::action_weight(&root, "my-recipe", "wave"),
        Some(0),
        "权重 0 应关闭动作"
    );
    assert_eq!(
        curseen_ui::modules::keyboard_pet::action_weight(&root, "my-recipe", "atk-hammer"),
        Some(6),
        "未写到的动作继续继承「日常」的权重，且没有坐标复制"
    );
    let small = fs::read_to_string(root.join("behaviors/my-recipe.json")).expect("读临时配方");
    assert!(!small.contains("tracks"), "新配方不应携带动画坐标");
    assert!(small.len() < 200, "配方应该足够小：{} bytes", small.len());
}

#[test]
fn invalid_recipe_is_rejected_before_writing() {
    let root = temp_root("invalid");
    let bad_id = r#"{"schema":2,"based_on":"default","weights":{"not-an-action":3}}"#;
    let err = curseen_ui::modules::keyboard_pet::validate_recipe(&root, bad_id)
        .expect_err("未知动作 ID 必须报错");
    assert!(err.contains("未知动作 ID"), "错误应指出未知动作：{err}");
    let bad_weight = r#"{"schema":2,"based_on":"default","weights":{"wave":-1}}"#;
    let err = curseen_ui::modules::keyboard_pet::validate_recipe(&root, bad_weight)
        .expect_err("负权重必须报错");
    assert!(err.contains("0..10000"), "错误应指出权重范围：{err}");
    for name in ["../evil", "", "a/b", "中文名"] {
        assert!(
            curseen_ui::modules::keyboard_pet::validate_recipe_name(name).is_err(),
            "非法方案名必须拒绝：{name}"
        );
    }
    assert!(curseen_ui::modules::keyboard_pet::validate_recipe_name("my_behavior-1").is_ok());
}

#[test]
fn behavior_doc_lists_every_builtin_action_and_weight_terminology() {
    let root = main_root();
    let doc = fs::read_to_string(root.join("assets/docs/行为方案自定义.md")).expect("行为文档");
    let daily: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(root.join("assets/Keyboard/behaviors/default.json")).expect("日常方案"))
            .expect("日常方案是合法 JSON");
    let actions = daily["actions"].as_array().expect("日常方案动作表");
    assert!(actions.len() >= 27, "动作目录不能少：{}", actions.len());
    for action in actions {
        let id = action["id"].as_str().expect("动作 id");
        assert!(
            doc.contains(&format!("| `{id}` |")),
            "行为文档必须列出动作 `{id}`，避免文档与引擎漂移"
        );
    }
    assert!(doc.contains("触发权重"), "统一用「触发权重」口径");
    assert!(
        !doc.contains("出现份额") && !doc.contains("出现份量"),
        "不应再把输入项叫“出现份额/出现份量”，统一为触发权重"
    );
    assert!(doc.contains("10 ÷ (10+30) = 25%"), "必须解释权重不是固定概率");
    assert!(doc.contains("正面坐着"), "必须解释动作之间的前置关系");
    assert!(doc.contains("空手状态"), "必须解释空手与攻击信号的关系");
}

#[test]
fn ships_two_full_behaviors_and_no_html_editor_asset() {
    let dir = main_root().join("assets/Keyboard");
    let mut names: Vec<String> = fs::read_dir(dir.join("behaviors"))
        .expect("behaviors 目录")
        .filter_map(|e| e.ok())
        .filter_map(|e| e.file_name().into_string().ok())
        .collect();
    names.sort();
    assert_eq!(names, vec!["default.json", "typing_only.json"], "随包仍只保留两份完整基础方案；配方由用户另存");
    let mut html: Vec<String> = fs::read_dir(dir)
        .expect("Keyboard 资产目录")
        .filter_map(|e| e.ok())
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| n.ends_with(".html"))
        .collect();
    html.sort();
    assert_eq!(html, vec!["DDNet.html", "虚拟键鼠布局器.html"], "行为编辑器 HTML 已退役，其它 HTML 工具保留");
}

fn _path_marker(_: &Path) {}
