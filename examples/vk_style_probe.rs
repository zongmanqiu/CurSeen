//! 出厂风格的**控件表**离屏探针（开发期工具，不进发布产物）。
//!
//! 为什么需要它：风格 JSON 里的 `overall` 数组**不等于**面板实际出的行——还要过两道过滤
//! （「整体项被角色级同名设置盖住就不出」、「没有侧壁色就不出侧壁厚度」）。
//! 2026-11-27 用户问"每个风格的 UI 设置是否统一"，这必须用生成的控件表来答，
//! 拿声明文件回答就是猜。
//!
//! 同时打印每一行的 `default` 与**生产取值口** `VkConfig::value_of`（＝渲染实际用的值）：
//! 两者不一致 ⇒ 用户看到 A、画面是 B，标 `<<<`。这条不变量由门禁
//! `control_default_equals_rendered_value` 钉住，本探针只是给人看的那一份。
//!
//! 跑法（cwd 必须是 `main/`）：`cargo run --release --example vk_style_probe`
//! 输出：stdout + `temp/vk_style_probe/controls.txt`

use std::path::PathBuf;

use curseen_ui::core::config::{ParamValue, VirtualKeyboardSettings};
use curseen_ui::modules::virtual_keyboard::vk_config::{ControlOwner, VkConfig};

/// default 与当前值折成同一种可比字符串：颜色走大写 `#RRGGBBAA`，数值走三位小数。
fn canon(p: &ParamValue) -> String {
    match p {
        ParamValue::Float(f) => format!("{f:.3}"),
        ParamValue::Color(s) => s.to_uppercase(),
        ParamValue::Str(s) => s.clone(),
        ParamValue::Bool(b) => b.to_string(),
    }
}

fn main() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("assets")
        .join("VirtualKeyboards");
    let catalog = curseen_ui::modules::virtual_keyboard::registry::load_catalog(&root);
    let mut entries: Vec<_> = catalog
        .styles
        .iter()
        .map(|e| (e.id.clone(), e.name.clone()))
        .collect();
    entries.sort();

    let mut lines: Vec<String> = Vec::new();
    let mut drift = 0usize;
    for (id, name) in &entries {
        let s = VirtualKeyboardSettings {
            layout: "ansi_104".into(),
            style: id.clone(),
            ..Default::default()
        };
        let cfg = VkConfig::load_with_catalog(&s, &catalog);
        lines.push(format!(
            "=== {name} ({id}) · 控件 {} 行",
            cfg.controls().len()
        ));
        let mut last = String::new();
        for c in cfg.controls() {
            let owner = match &c.owner {
                ControlOwner::Basic => "basic".to_string(),
                ControlOwner::Overall => "overall".to_string(),
                ControlOwner::Role(r) => format!("role:{r}"),
            };
            if owner != last {
                lines.push(format!("  [{owner}]"));
                last = owner.clone();
            }
            let d = canon(&c.default);
            let cur = canon(&cfg.value_of(c));
            let same = d == cur;
            if !same {
                drift += 1;
            }
            lines.push(format!(
                "    {:<12} default={:<11} 渲染={:<11}{}",
                c.label,
                d,
                cur,
                if same {
                    String::new()
                } else {
                    "   <<< 不一致".to_string()
                }
            ));
        }
    }
    lines.push(format!("合计 default≠渲染 的行数：{drift}"));
    let txt = lines.join("\n") + "\n";
    println!("{txt}");
    let out_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("temp")
        .join("vk_style_probe");
    let _ = std::fs::create_dir_all(&out_dir);
    if let Err(e) = std::fs::write(out_dir.join("controls.txt"), txt.as_bytes()) {
        eprintln!("写文件失败：{e}");
    }
}
