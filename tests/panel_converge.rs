//! 面板对账收敛判据：`PanelModel::apply_to` 没动控件就必须报「无改动」。
//!
//! 为什么单独立一个文件：`Runtime::sync_panel` 每帧（以及覆盖层的 250ms 定时器）
//! 都会跑一次 `apply_to`，它返回 true 就 bump `config_version`，各模块随之整段重放
//! ——`modules::trail::controller::sync_settings` 里还含悬浮标图片解码。所以
//! 「用户没动控件却一直返回 true」不是小毛病：面板打开期间它会按帧频反复重放。
//!
//! `ui::model` 里的 `model_no_spurious_change` 只钉住 `Config::default()`；真机上跑
//! 的是用户自己的 `build/config.json`（出厂默认之外的取值组合才逼得出量程错位），
//! 本文件把同一条承诺钉在它上面。文件不存在（全新克隆还没有产物目录）则跳过。

use curseen_ui::core::config::Config;
use curseen_ui::ui::model::PanelModel;
use serde_json::Value;

/// 运行期配置（便携版：配置落在程序目录）。
/// 与 `config_pipeline_e2e.rs` 同一份——那条是绘制链路，这条是对账收敛。
const SHIPPED_CONFIG: &str = concat!(env!("CARGO_MANIFEST_DIR"), "\\..\\build\\config.json");

/// 收集两份 JSON 里取值不同的叶子路径（够定位到字段，不做数组逐项对齐以外的智能匹配）。
fn diff_paths(a: &Value, b: &Value, path: &str, out: &mut Vec<String>) {
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => {
            let mut keys: Vec<&str> = x.keys().map(|s| s.as_str()).collect();
            for k in y.keys() {
                if !x.contains_key(k.as_str()) {
                    keys.push(k.as_str());
                }
            }
            keys.sort_unstable();
            for k in keys {
                let p = if path.is_empty() {
                    k.to_string()
                } else {
                    format!("{path}.{k}")
                };
                match (x.get(k), y.get(k)) {
                    (Some(l), Some(r)) => diff_paths(l, r, &p, out),
                    (l, r) => out.push(format!("{p}: {l:?} → {r:?}")),
                }
            }
        }
        (Value::Array(x), Value::Array(y)) if x.len() == y.len() => {
            for (i, (l, r)) in x.iter().zip(y.iter()).enumerate() {
                diff_paths(l, r, &format!("{path}[{i}]"), out);
            }
        }
        (x, y) => {
            if x != y {
                out.push(format!("{path}: {x} → {y}"));
            }
        }
    }
}

/// 判据：建好面板 → 对账一次 → 再对账一次，两次都必须是「无改动」。
fn assert_converges(cfg: &Config, tag: &str) {
    let m = PanelModel::from_config(cfg);
    let mut back = cfg.clone();
    let first = m.apply_to(&mut back);
    let (ja, jb) = (
        serde_json::to_value(cfg).unwrap_or(Value::Null),
        serde_json::to_value(&back).unwrap_or(Value::Null),
    );
    let mut d1 = Vec::new();
    diff_paths(&ja, &jb, "", &mut d1);
    assert!(
        !first,
        "{tag}：面板刚建好、没动任何控件，apply_to 就报了改动 ⇒ 每帧都会 bump \
         config_version（差异 {} 处：{:?}）",
        d1.len(),
        &d1[..d1.len().min(12)]
    );

    // 第二次同样必须静默：防「第一次改过去、第二次又改回来」的振荡。
    let mut again = back.clone();
    let second = m.apply_to(&mut again);
    let jc = serde_json::to_value(&again).unwrap_or(Value::Null);
    let mut d2 = Vec::new();
    diff_paths(&jb, &jc, "", &mut d2);
    assert!(
        !second,
        "{tag}：第二次对账仍报改动 ⇒ 值在两个状态间来回跳（差异 {} 处：{:?}）",
        d2.len(),
        &d2[..d2.len().min(12)]
    );
}

#[test]
fn panel_converges_on_factory_defaults() {
    assert_converges(&Config::default(), "出厂默认配置");
}

/// 借入资产的 panic-safe 清理：测试中途 assert 失败也不能把临时文件留在源码仓。
struct BorrowedAssets(Vec<std::path::PathBuf>);

impl Drop for BorrowedAssets {
    fn drop(&mut self) {
        for p in &self.0 {
            let _ = std::fs::remove_file(p);
        }
    }
}

#[test]
fn panel_converges_on_shipped_config() {
    let text = match std::fs::read_to_string(SHIPPED_CONFIG) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            eprintln!("[SKIP] 真实配置不存在：{SHIPPED_CONFIG}");
            return; // 产物目录尚未生成：全新克隆，明确跳过
        }
        Err(e) => panic!("真实配置不可读（不是 NotFound）：{SHIPPED_CONFIG}: {e}"),
    };
    let mut cfg = serde_json::from_str::<Config>(&text)
        .unwrap_or_else(|e| panic!("真实配置解析失败，不能静默跳过：{SHIPPED_CONFIG}: {e}"));
    // 与启动链同口径：旧键音 id、风格 id 改名、2.2→2.3 虚拟键盘迁移全跑完，
    // 再看面板是否还会自己改配置。
    // ★ catalog 资产目录必须与配置同源：运行时从 exe 同级 build/assets 读，用户
    //   自定义布局（如 ansi_104_custom）只在 build 里、源码仓 main/assets 没有。
    //   若只扫 main/assets，面板方案下拉认不出用户布局 → 归一到出厂布局 →
    //   apply_to 误报改动（2026-11-26 用户切到自定义布局后此门禁首次暴露）。
    //   两份目录合并到临时目录再加载：出厂资产打底，build 的用户资产覆盖同名。
    cfg.migrate_lua_script_folders();
    let vk = &mut cfg.virtual_keyboard;
    curseen_ui::modules::virtual_keyboard::vk_config::migrate_skin_style_rename(vk);
    let manifest = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let src_root = manifest.join("assets/VirtualKeyboards");
    let shipped_root = manifest.join("../build/assets/VirtualKeyboards");

    // PanelModel 内部经 `vk_config::scheme_list()` 从 `asset_dir` 读方案目录，
    // 测试进程在 temp/target 下、回退到源码仓 main/assets —— 看不到用户放在
    // build/assets 的自定义布局。把这些「仅 build 有」的 JSON 临时补进源码仓，
    // 由 RAII guard 在测试结束（含 panic）时删除；create_new 保证绝不覆盖同名资产。
    let mut borrowed = BorrowedAssets(Vec::new());
    for sub in ["layouts", "styles"] {
        let from = shipped_root.join(sub);
        let to = src_root.join(sub);
        if !from.is_dir() || !to.is_dir() {
            continue;
        }
        for ent in std::fs::read_dir(&from).into_iter().flatten().flatten() {
            let p = ent.path();
            if !p
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("json"))
            {
                continue;
            }
            let dst = to.join(ent.file_name());
            copy_only_if_absent(&p, &dst, &mut borrowed);
        }
    }
    // ★ 键盘桌宠同理（2026-12-02 改名后发现）：用户自己丢进 build/assets/KeyboardPet/
    // 的皮肤 / 四类模块只在发行侧，源码仓扫不到 → 「形象」下拉认不出配置里的 id，
    // 下标回落到 0 后 apply_to 就把皮肤改写掉。这里按同一口径临时借入，
    // 只补源码仓缺失的文件，测完随 borrowed 一起删。
    let pet_src_root = manifest.join("assets/KeyboardPet");
    let pet_shipped_root = manifest.join("../build/assets/KeyboardPet");
    // 2026-12-03 资产扁平化：`modules/{skins,actions,layouts}/` 提到根，
    // `slices/` 已删除（切割固化进程序）。键盘布局改由虚拟键盘目录提供（上面已借入），
    // 桌宠侧只剩皮肤与行为方案。
    // ★ 另有 emotes/weapons/particles 三类**可换图集**：用户可在面板把表情/武器/粒子
    // 换成 build/assets/KeyboardPet/ 下自己丢进去的 PNG（如 brawlstars_pins/006/060）。
    // 它们同样只在发行侧、源码仓扫不到——不借入就会让「图集」下拉认不出 config 里的 id，
    // 下标回落 0 → apply_to 改写配置 → 收敛判据误报。按同一口径一起借入。
    for sub in [
        "skins",
        "behaviors",
        "emotes",
        "weapons",
        "particles",
    ] {
        let from = pet_shipped_root.join(sub);
        let to = pet_src_root.join(sub);
        if !from.is_dir() || !to.is_dir() {
            continue;
        }
        for ent in std::fs::read_dir(&from).into_iter().flatten().flatten() {
            let p = ent.path();
            if !p.is_file() {
                continue;
            }
            let dst = to.join(ent.file_name());
            copy_only_if_absent(&p, &dst, &mut borrowed);
        }
    }
    let catalog = curseen_ui::modules::virtual_keyboard::registry::load_catalog(&src_root);
    curseen_ui::modules::virtual_keyboard::vk_config::migrate_style(vk, &catalog);
    curseen_ui::modules::virtual_keyboard::vk_config::migrate_scale_to_settings(vk);
    curseen_ui::modules::virtual_keyboard::vk_config::migrate_press_sink_to_settings(vk);
    curseen_ui::modules::virtual_keyboard::vk_config::migrate_hold_to_highlight(vk);
    // 借入的布局必须留到 PanelModel::from_config / apply_to 之后才能删；
    // `borrowed` 在此处 drop，即使 assert_converges panic 也会清理。
    assert_converges(&cfg, "用户真实配置");
}

/// 只创建目标尚不存在的文件；成功创建后交给 guard 删除。读取/写入失败时清理半截文件，
/// 不让后续扫描看到残缺 JSON，也不覆盖并发测试或用户后来放入的同名资产。
fn copy_only_if_absent(
    src: &std::path::Path,
    dst: &std::path::Path,
    borrowed: &mut BorrowedAssets,
) {
    use std::io::Write;
    let Ok(bytes) = std::fs::read(src) else {
        return;
    };
    let mut out = match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(dst)
    {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => return,
        Err(_) => return,
    };
    if out.write_all(&bytes).is_ok() {
        drop(out);
        borrowed.0.push(dst.to_path_buf());
    } else {
        drop(out);
        let _ = std::fs::remove_file(dst);
    }
}
