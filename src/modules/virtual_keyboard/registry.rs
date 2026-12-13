//! 虚拟键盘资产注册表：目录扫描、内置 fallback、ID 冲突诊断。
//!
//! 新格式与旧格式在磁盘上可以共存；旧格式只在内存里转成 bundle，不进入渲染路径。
//! 同一类资源重复 `id` 一律视为冲突：两个文件都不加载，写诊断，不按目录顺序猜。

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::Deserialize;

use super::asset::{AssetDoc, LayoutBody, StyleBody};
use super::legacy;

const BUILTIN_LAYOUTS: &[(&str, &str)] = &[
    (
        "ansi_104",
        include_str!("../../../assets/VirtualKeyboards/layouts/ansi_104.layout.json"),
    ),
    (
        "ansi_60",
        include_str!("../../../assets/VirtualKeyboards/layouts/ansi_60.layout.json"),
    ),
];

const BUILTIN_STYLES: &[(&str, &str)] = &[
    (
        "curseen_default",
        include_str!("../../../assets/VirtualKeyboards/styles/curseen_default.style.json"),
    ),
    (
        "ansi_dual",
        include_str!("../../../assets/VirtualKeyboards/styles/ansi_dual.style.json"),
    ),
    (
        "kb_double",
        include_str!("../../../assets/VirtualKeyboards/styles/kb_double.style.json"),
    ),
    (
        "kiosk_dark",
        include_str!("../../../assets/VirtualKeyboards/styles/kiosk_dark.style.json"),
    ),
    (
        "vhand_dark",
        include_str!("../../../assets/VirtualKeyboards/styles/vhand_dark.style.json"),
    ),
    (
        "zh_light",
        include_str!("../../../assets/VirtualKeyboards/styles/zh_light.style.json"),
    ),
];

/// 一个资源的来源。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AssetSource {
    Disk(PathBuf),
    Legacy(PathBuf),
    Builtin,
}

impl AssetSource {
    pub fn describe(&self) -> String {
        match self {
            Self::Disk(p) => p.display().to_string(),
            Self::Legacy(p) => format!("{}（旧格式）", p.display()),
            Self::Builtin => "内置".into(),
        }
    }
}

/// 一条未加载原因。UI 只显示短数字，详细内容进日志。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssetDiagnostic {
    pub kind: &'static str,
    pub id: String,
    pub source: String,
    pub message: String,
}

/// 布局条目。`keyboard` bundle 也出现在布局下拉里。
#[derive(Debug, Clone)]
pub struct LayoutEntry {
    pub id: String,
    pub name: String,
    pub source: AssetSource,
    pub layout: LayoutBody,
    pub embedded_style: Option<StyleBody>,
}

impl LayoutEntry {
    pub fn is_bundle(&self) -> bool {
        self.embedded_style.is_some()
    }
}

#[derive(Debug, Clone)]
pub struct StyleEntry {
    pub id: String,
    pub name: String,
    pub source: AssetSource,
    pub body: StyleBody,
}

/// 一次扫描的完整结果。
#[derive(Debug, Clone, Default)]
pub struct VkCatalog {
    pub layouts: Vec<LayoutEntry>,
    pub styles: Vec<StyleEntry>,
    pub diagnostics: Vec<AssetDiagnostic>,
}

impl VkCatalog {
    pub fn layout(&self, id: &str) -> Option<&LayoutEntry> {
        self.layouts.iter().find(|e| e.id == id)
    }

    pub fn style(&self, id: &str) -> Option<&StyleEntry> {
        self.styles.iter().find(|e| e.id == id)
    }
}

#[derive(Debug, Deserialize, Default)]
#[serde(default)]
struct LegacyProbe {
    rows: Vec<serde_json::Value>,
}

/// 扫描目录并合并内置 fallback。永不 panic；坏文件只产生诊断。
pub fn load_catalog(root: &Path) -> VkCatalog {
    let mut catalog = VkCatalog::default();
    let mut disk_ids: BTreeSet<String> = BTreeSet::new();
    let mut layout_groups: HashMap<String, Vec<LayoutEntry>> = HashMap::new();
    let mut style_groups: HashMap<String, Vec<StyleEntry>> = HashMap::new();
    let mut base_layouts: BTreeMap<String, LayoutBody> = BTreeMap::new();
    seed_builtin_bases(&mut base_layouts);
    let mut legacy_files: Vec<(PathBuf, String)> = Vec::new();

    for (path, text) in read_json_files(root, &mut catalog.diagnostics) {
        let origin = path.display().to_string();
        match super::asset::parse_asset(&text, &origin) {
            Ok(doc) => {
                disk_ids.insert(doc.id().to_string());
                if let Err(errs) = super::asset::validate_asset(&doc) {
                    for err in errs {
                        catalog.diagnostics.push(AssetDiagnostic {
                            kind: "资产",
                            id: doc.id().to_string(),
                            source: origin.clone(),
                            message: err.to_string(),
                        });
                    }
                    continue;
                }
                add_new_asset(
                    doc,
                    path,
                    &mut layout_groups,
                    &mut style_groups,
                    &mut base_layouts,
                );
            }
            Err(super::asset::AssetError::LegacyFormat) => {
                legacy_files.push((path, text));
            }
            Err(err) => {
                catalog.diagnostics.push(AssetDiagnostic {
                    kind: "资产",
                    id: String::new(),
                    source: origin,
                    message: err.to_string(),
                });
            }
        }
    }

    // 旧格式两遍：先有 rows 的布局，再只写 baseLayout 的样式方案。
    let (with_rows, style_only): (Vec<_>, Vec<_>) =
        legacy_files.into_iter().partition(|(_, text)| {
            serde_json::from_str::<LegacyProbe>(text)
                .map(|p| !p.rows.is_empty())
                .unwrap_or(true)
        });
    for (path, text) in with_rows {
        add_legacy(
            path,
            &text,
            &mut layout_groups,
            &mut base_layouts,
            &mut catalog.diagnostics,
        );
    }
    for (path, text) in style_only {
        add_legacy(
            path,
            &text,
            &mut layout_groups,
            &mut base_layouts,
            &mut catalog.diagnostics,
        );
    }

    // 冲突：同一类里同 id 的全部条目都不加载。
    for (id, entries) in layout_groups {
        if entries.len() > 1 {
            for e in &entries {
                catalog.diagnostics.push(AssetDiagnostic {
                    kind: "布局",
                    id: id.clone(),
                    source: e.source.describe(),
                    message: "id 重复，两个文件都不加载".into(),
                });
            }
            continue;
        }
        if let Some(e) = entries.into_iter().next() {
            disk_ids.insert(id);
            catalog.layouts.push(e);
        }
    }
    for (id, entries) in style_groups {
        if entries.len() > 1 {
            for e in &entries {
                catalog.diagnostics.push(AssetDiagnostic {
                    kind: "风格",
                    id: id.clone(),
                    source: e.source.describe(),
                    message: "id 重复，两个文件都不加载".into(),
                });
            }
            continue;
        }
        if let Some(e) = entries.into_iter().next() {
            disk_ids.insert(id);
            catalog.styles.push(e);
        }
    }

    add_builtins(&disk_ids, &mut catalog, &mut base_layouts);
    catalog.layouts.sort_by(|a, b| a.id.cmp(&b.id));
    // 风格按**显示名**排（命名法 `色系-立体性-主题` 下，同类自动聚在一起）；
    // 同名列内按 id 稳定。面板下拉（`vk_config::style_list`）原样透传这里的顺序。
    catalog
        .styles
        .sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.id.cmp(&b.id)));
    for d in &catalog.diagnostics {
        log::warn!(
            "虚拟键盘资产未加载：{} {} {}：{}",
            d.kind,
            d.id,
            d.source,
            d.message
        );
    }
    catalog
}

/// 500ms 进程内缓存。渲染每帧调 `VkConfig::load`，不能每帧扫磁盘。
/// 代数不符（`clear_catalog_cache` 被调过）时即便在 TTL 内也强制重扫。
pub fn load_catalog_cached(root: &Path) -> VkCatalog {
    const TTL: Duration = Duration::from_millis(500);
    let gen = CATALOG_GEN.load(std::sync::atomic::Ordering::Relaxed);
    let hit = CATALOG_CACHE.with(|c| {
        let b = c.borrow();
        b.as_ref()
            .filter(|(p, at, g, _)| p == root && at.elapsed() < TTL && *g == gen)
            .map(|(_, _, _, v)| v.clone())
    });
    if let Some(v) = hit {
        return v;
    }
    let v = load_catalog(root);
    CATALOG_CACHE.with(|c| {
        *c.borrow_mut() = Some((root.to_path_buf(), Instant::now(), gen, v.clone()));
    });
    v
}

/// ★ catalog 缓存的失效代数。缓存本体是 thread_local（每帧读取无锁），
/// 但资产热重载只会发生在线程之一上——若不清理，其它线程（或同一线程稍后重建的
/// VkConfig）仍会命中变更前 ≤500ms 的旧 catalog 并被回填进 cfg_cache 长期驻留
/// （dir_watch 的脏标记一次即取，不会重试）。写侧登记当时的代数，读侧代数不符即
/// 视为过期；`clear_catalog_cache` 自增一次即让全部线程的缓存同时作废。
static CATALOG_GEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// 丢弃全部线程的 catalog 缓存。`invalidate_asset_cache` 必须**先调这里**再重建
/// VkConfig，否则同帧重建装入的还是旧目录（审查 H1）。
pub fn clear_catalog_cache() {
    CATALOG_GEN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}

thread_local! {
    static CATALOG_CACHE: RefCell<Option<(PathBuf, Instant, u64, VkCatalog)>> =
        const { RefCell::new(None) };
}

/// 递归扫根目录下的 `*.json`（`layouts/` 与 `styles/` 子文件夹是官方资产的
/// 正式位置，老平铺位置继续兼容）；坏文件只产生诊断，永不 panic。深度用 `depth` 防环。
fn read_json_files(root: &Path, diagnostics: &mut Vec<AssetDiagnostic>) -> Vec<(PathBuf, String)> {
    fn walk(
        dir: &Path,
        depth: u8,
        out: &mut Vec<(PathBuf, String)>,
        diagnostics: &mut Vec<AssetDiagnostic>,
    ) {
        if depth > 4 {
            return;
        }
        let Ok(rd) = fs::read_dir(dir) else {
            return;
        };
        for entry in rd.flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, depth + 1, out, diagnostics);
                continue;
            }
            if path.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            match fs::read_to_string(&path) {
                Ok(text) => out.push((path, text)),
                Err(e) => diagnostics.push(AssetDiagnostic {
                    kind: "文件",
                    id: String::new(),
                    source: path.display().to_string(),
                    message: e.to_string(),
                }),
            }
        }
    }
    let mut out = Vec::new();
    walk(root, 0, &mut out, diagnostics);
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

fn add_new_asset(
    doc: AssetDoc,
    path: PathBuf,
    layouts: &mut HashMap<String, Vec<LayoutEntry>>,
    styles: &mut HashMap<String, Vec<StyleEntry>>,
    base_layouts: &mut BTreeMap<String, LayoutBody>,
) {
    match doc {
        AssetDoc::Layout(doc) => {
            let id = doc.id.clone();
            let body = doc.body();
            base_layouts.insert(id.clone(), body.clone());
            layouts.entry(id.clone()).or_default().push(LayoutEntry {
                id,
                name: doc.name,
                source: AssetSource::Disk(path),
                layout: body,
                embedded_style: None,
            });
        }
        AssetDoc::Style(doc) => {
            let id = doc.id.clone();
            let body = doc.body();
            styles.entry(id.clone()).or_default().push(StyleEntry {
                id,
                name: doc.name,
                source: AssetSource::Disk(path),
                body,
            });
        }
        AssetDoc::Keyboard(doc) => {
            let id = doc.id.clone();
            base_layouts.insert(id.clone(), doc.layout.clone());
            layouts.entry(id.clone()).or_default().push(LayoutEntry {
                id,
                name: doc.name,
                source: AssetSource::Disk(path),
                layout: doc.layout,
                embedded_style: Some(doc.style),
            });
        }
    }
}

/// 旧的官方单文件方案。升级是覆盖式解压，磁盘上会与新拆分资产并存；
/// 同名的旧几何文件会与新布局撞 id，旧样式文件会多出一排自带风格的固定方案。
/// 它们是随包资产（文档写明只读），按文件名退休即可——用户的配置由
/// `vk_config::migrate_style` 迁到新的布局 + 风格。
fn retired_official_stem(stem: &str) -> bool {
    matches!(
        stem,
        "ansi_104"
            | "ansi_60"
            | "wasd_gaming"
            | "ansi_104_dark"
            | "ansi_104_kb_double"
            | "ansi_104_kiosk_dark"
            | "ansi_104_vhand_dark"
            | "ansi_104_zh_light"
    )
}

fn add_legacy(
    path: PathBuf,
    text: &str,
    layouts: &mut HashMap<String, Vec<LayoutEntry>>,
    base_layouts: &mut BTreeMap<String, LayoutBody>,
    diagnostics: &mut Vec<AssetDiagnostic>,
) {
    let id = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("legacy")
        .to_string();
    if retired_official_stem(&id) {
        return;
    }
    let origin = path.display().to_string();
    // 新格式探测允许 UTF-8 BOM；旧格式转换也必须先剥掉，否则记事本保存的
    // 无 kind 旧方案会在 serde_json 起点处报 expected value。
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    match legacy::convert_legacy(text, &id, &origin, base_layouts) {
        Ok(doc) => {
            let asset = AssetDoc::Keyboard(Box::new(doc.clone()));
            if let Err(errs) = super::asset::validate_asset(&asset) {
                for err in errs {
                    diagnostics.push(AssetDiagnostic {
                        kind: "旧格式",
                        id: id.clone(),
                        source: origin.clone(),
                        message: err.to_string(),
                    });
                }
                return;
            }
            base_layouts.insert(doc.id.clone(), doc.layout.clone());
            layouts
                .entry(doc.id.clone())
                .or_default()
                .push(LayoutEntry {
                    id: doc.id.clone(),
                    name: doc.name.clone(),
                    source: AssetSource::Legacy(path),
                    layout: doc.layout,
                    embedded_style: Some(doc.style),
                });
        }
        Err(err) => diagnostics.push(AssetDiagnostic {
            kind: "旧格式",
            id,
            source: origin,
            message: err.to_string(),
        }),
    }
}

fn seed_builtin_bases(base_layouts: &mut BTreeMap<String, LayoutBody>) {
    for (id, text) in BUILTIN_LAYOUTS {
        let origin = format!("builtin:{id}");
        if let Ok(AssetDoc::Layout(doc)) = super::asset::parse_asset(text, &origin) {
            base_layouts.insert((*id).to_string(), doc.body());
        }
    }
}

fn add_builtins(
    disk_ids: &BTreeSet<String>,
    catalog: &mut VkCatalog,
    _base_layouts: &mut BTreeMap<String, LayoutBody>,
) {
    for (id, text) in BUILTIN_LAYOUTS {
        if disk_ids.contains(*id) {
            continue;
        }
        let origin = format!("builtin:{id}");
        match super::asset::parse_asset(text, &origin) {
            Ok(doc) => {
                if let Err(errs) = super::asset::validate_asset(&doc) {
                    for err in errs {
                        catalog.diagnostics.push(AssetDiagnostic {
                            kind: "内置布局",
                            id: (*id).to_string(),
                            source: "内置".into(),
                            message: err.to_string(),
                        });
                    }
                    continue;
                }
                if let AssetDoc::Layout(doc) = doc {
                    catalog.layouts.push(LayoutEntry {
                        id: doc.id.clone(),
                        name: doc.name.clone(),
                        source: AssetSource::Builtin,
                        layout: doc.body(),
                        embedded_style: None,
                    });
                }
            }
            Err(err) => catalog.diagnostics.push(AssetDiagnostic {
                kind: "内置布局",
                id: (*id).to_string(),
                source: "内置".into(),
                message: err.to_string(),
            }),
        }
    }
    for (id, text) in BUILTIN_STYLES {
        if disk_ids.contains(*id) {
            continue;
        }
        let origin = format!("builtin:{id}");
        match super::asset::parse_asset(text, &origin) {
            Ok(doc) => {
                if let Err(errs) = super::asset::validate_asset(&doc) {
                    for err in errs {
                        catalog.diagnostics.push(AssetDiagnostic {
                            kind: "内置风格",
                            id: (*id).to_string(),
                            source: "内置".into(),
                            message: err.to_string(),
                        });
                    }
                    continue;
                }
                if let AssetDoc::Style(doc) = doc {
                    catalog.styles.push(StyleEntry {
                        id: doc.id.clone(),
                        name: doc.name.clone(),
                        source: AssetSource::Builtin,
                        body: doc.body(),
                    });
                }
            }
            Err(err) => catalog.diagnostics.push(AssetDiagnostic {
                kind: "内置风格",
                id: (*id).to_string(),
                source: "内置".into(),
                message: err.to_string(),
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    static SEQ: AtomicU32 = AtomicU32::new(0);

    fn temp_dir(label: &str) -> PathBuf {
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("curseen-vk-{}-{label}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("创建临时目录");
        dir
    }

    fn layout_json(id: &str, name: &str) -> String {
        format!(
            r##"{{
              "schema":1,"kind":"layout","id":"{id}","name":"{name}",
              "rows":[{{"keys":[{{"code":"A","text":"A","role":"key.input.alpha"}}]}}]
            }}"##
        )
    }

    fn write(dir: &Path, name: &str, text: &str) {
        fs::write(dir.join(name), text).expect("写测试文件");
    }

    /// ★ 回归钉桩：TTL 窗口内新增的资产文件，只有 `clear_catalog_cache`
    /// 之后才可见——热重载链路（`invalidate_asset_cache`）正是靠它，否则旧目录
    /// 会被回填进上层 VkConfig 缓存长期驻留（"改资产不生效"的根因）。
    #[test]
    fn clear_catalog_cache_defeats_ttl() {
        let dir = temp_dir("catgen");
        write(&dir, "a.layout.json", &layout_json("cat_a", "A"));
        let base = load_catalog_cached(&dir).layouts.len();
        write(&dir, "b.layout.json", &layout_json("cat_b", "B"));
        // TTL 未过期 → 仍旧快照（这一步同时证明"没有 clear 就看不见"）。
        assert_eq!(load_catalog_cached(&dir).layouts.len(), base);
        clear_catalog_cache();
        assert_eq!(
            load_catalog_cached(&dir).layouts.len(),
            base + 1,
            "clear 之后必须立即重扫磁盘"
        );
        // 重扫后新快照已回写，再次读取仍为 base+1（不是回退）。
        assert_eq!(load_catalog_cached(&dir).layouts.len(), base + 1);
        let _ = fs::remove_dir_all(&dir);
    }

    /// ★ 官方资产分家到 `layouts/` / `styles/` 子文件夹，扫描必须递归。
    #[test]
    fn subfolder_assets_are_scanned() {
        let dir = temp_dir("subdirs");
        fs::create_dir_all(dir.join("layouts")).unwrap();
        fs::create_dir_all(dir.join("styles")).unwrap();
        write(
            &dir.join("layouts"),
            "a.layout.json",
            &layout_json("a", "A"),
        );
        write(
            &dir.join("styles"),
            "s.style.json",
            r##"{"schema":1,"kind":"style","id":"s","name":"S","tokens":{"fill":"#000000FF"}}"##,
        );
        let c = load_catalog(&dir);
        assert!(c.layout("a").is_some(), "子文件夹里的布局应被扫到");
        assert!(c.style("s").is_some(), "子文件夹里的风格应被扫到");
        assert!(c.diagnostics.is_empty(), "{:?}", c.diagnostics);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn duplicate_layout_id_is_reported_and_both_excluded() {
        let dir = temp_dir("dup-id");
        write(&dir, "a.layout.json", &layout_json("dup", "A"));
        write(&dir, "b.layout.json", &layout_json("dup", "B"));
        let c = load_catalog(&dir);
        assert!(c.layout("dup").is_none());
        assert!(
            c.diagnostics.iter().filter(|d| d.id == "dup").count() >= 2,
            "{:?}",
            c.diagnostics
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn duplicate_name_is_allowed() {
        let dir = temp_dir("dup-name");
        write(&dir, "a.layout.json", &layout_json("a", "Same"));
        write(&dir, "b.layout.json", &layout_json("b", "Same"));
        let c = load_catalog(&dir);
        assert!(c.layout("a").is_some());
        assert!(c.layout("b").is_some());
        let _ = fs::remove_dir_all(&dir);
    }

    /// ★ 风格下拉按**显示名**排序（不是 id/文件名），同名按 id 稳定。
    #[test]
    fn styles_are_sorted_by_display_name() {
        let dir = temp_dir("style-order");
        write(
            &dir,
            "z_first.style.json",
            r##"{"schema":1,"kind":"style","id":"z_first","name":"甲","tokens":{"fill":"#000000FF"}}"##,
        );
        write(
            &dir,
            "a_second.style.json",
            r##"{"schema":1,"kind":"style","id":"a_second","name":"乙","tokens":{"fill":"#000000FF"}}"##,
        );
        write(
            &dir,
            "c_same.style.json",
            r##"{"schema":1,"kind":"style","id":"c_same","name":"甲","tokens":{"fill":"#000000FF"}}"##,
        );
        let c = load_catalog(&dir);
        // load_catalog 会合入内置出厂风格，这里只看临时目录三套的相对顺序。
        let mine: Vec<&str> = c
            .styles
            .iter()
            .map(|e| e.id.as_str())
            .filter(|id| matches!(*id, "a_second" | "c_same" | "z_first"))
            .collect();
        assert_eq!(
            mine,
            vec!["a_second", "c_same", "z_first"],
            "应按显示名排序而非 id/文件名；同名按 id 稳定"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn disk_layout_shadows_builtin_fallback() {
        let dir = temp_dir("shadow");
        write(
            &dir,
            "ansi_104.layout.json",
            &layout_json("ansi_104", "Disk"),
        );
        let c = load_catalog(&dir);
        let e = c.layout("ansi_104").expect("磁盘布局应存在");
        assert_eq!(
            e.source,
            AssetSource::Disk(dir.join("ansi_104.layout.json"))
        );
        assert_eq!(e.name, "Disk");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn broken_json_does_not_remove_other_assets() {
        let dir = temp_dir("broken");
        write(&dir, "bad.json", "{");
        write(&dir, "good.layout.json", &layout_json("good", "Good"));
        let c = load_catalog(&dir);
        assert!(c.layout("good").is_some());
        assert!(!c.diagnostics.is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn legacy_style_only_file_resolves_base_from_new_layout() {
        let dir = temp_dir("legacy-base");
        write(
            &dir,
            "ansi_104.layout.json",
            &layout_json("ansi_104", "Base"),
        );
        let old = r##"{
          "name":"Old",
          "baseLayout":"ansi_104",
          "styles":{"s":{"fill":"#FF0000FF","press":"#00FF00FF"}},
          "keys":{"CharA":{"style":"s"}}
        }"##;
        write(&dir, "old.json", old);
        let c = load_catalog(&dir);
        let e = c.layout("old").expect("旧样式方案应转成 bundle");
        let key = &e.layout.rows[0].keys[0];
        assert_eq!(key.role.as_deref(), Some("legacy.s"));
        assert!(e.is_bundle());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn retired_official_legacy_files_are_ignored_after_split() {
        let dir = temp_dir("retired-legacy");
        write(
            &dir,
            "ansi_104.layout.json",
            &layout_json("ansi_104", "Base"),
        );
        // 升级目录会同时留下 2.2.0 的旧官方文件；不跳过就会与新布局同 id 冲突。
        write(
            &dir,
            "ansi_104.json",
            r##"{"name":"Old","rows":[{"keys":[{"code":"A","text":"A"}]}]}"##,
        );
        write(
            &dir,
            "ansi_104_dark.json",
            r##"{"name":"OldDark","baseLayout":"ansi_104","styles":{"s":{"fill":"#FF0000FF"}}}"##,
        );
        let c = load_catalog(&dir);
        assert!(c.layout("ansi_104").is_some(), "{:?}", c.diagnostics);
        assert!(c.layout("ansi_104_dark").is_none());
        assert!(
            c.diagnostics.is_empty(),
            "旧官方文件应静默忽略，不该报冲突：{:?}",
            c.diagnostics
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn builtin_fallback_exists_without_disk_files() {
        let dir = temp_dir("builtin");
        let c = load_catalog(&dir);
        assert!(c.layout("ansi_104").is_some());
        assert!(c.style("curseen_default").is_some());
        let _ = fs::remove_dir_all(&dir);
    }
}
