//! 文本文件的**字节级**策略门禁：行尾、编码（BOM）、末尾换行。
//!
//! # 为什么单独一个文件
//!
//! 这类判据与「文档有没有提到某个文件」无关，混在 `docs_consistency` 里只会让两件事的
//! 失败信息互相淹没。它只管一件事：磁盘上的字节是不是约定的样子。
//!
//! # 单一正本，不维护第二份清单
//!
//! 行尾规则**只写在 `.gitattributes`**（git 自己也读它）。本文件不复制一份扩展名表，
//! 而是解析它：一处改动，门禁与 git 同时生效。新加文件类型只需在 `.gitattributes`
//! 写一行；**忘了写会被"未登记"判据挡住**——这正是"全部统一"不靠人记的机制。
//!
//! 编码与末尾换行 `.gitattributes` 表达不了，规则写在下面两个常量里；`.editorconfig`
//! 是被校验方：它若与这里漂移，`test_editorconfig_agrees_with_gitattributes` 会红。
//!
//! # 这些例外都有依据，不是凑数
//!
//! - `*.bat` / `*.cmd` 必须 CRLF：cmd.exe 按字节解析块语句与续行，LF 会给出指不到
//!   真问题的报错（`cmd` 把整个 `(...)` 块当成一行命令，报错位置还是错的）。
//! - `*.ps1` 含中文时必须带 UTF-8 BOM：Windows PowerShell 5.1 读无 BOM 的 UTF-8 会
//!   按 ANSI 解码，中文全成乱码——现象是"脚本语法错误"，根因却是编码。
//! - `licenses/`、`build/licenses/`、`tests/fixtures/` 是**逐字保留的第三方原文**，
//!   多补一个换行就不再是原文，故豁免末尾换行判据（行尾仍要求 LF，避免 diff 抖动）。

use std::path::{Path, PathBuf};

/// 这些目录不归本门禁管：构建产物、第三方副本、一次性区。
const SKIP_DIRS: [&str; 8] = [
    ".git",
    "target",
    "temp",
    ".3rdParty",
    ".bf",
    "node_modules",
    "dist",
    "__pycache__",
];

/// 字节形状由「生产方」决定、我们无权改造的区域：豁免"末尾恰好一个换行"。
///
/// - `licenses/`、`build/licenses/`：第三方许可全文，多一个换行就不是原文；
/// - `tests/fixtures/`：回归夹具，与出厂资产**逐字节**比对；
/// - `assets/`、`docs/schemes/`：随包数据与素材，**导出工具产出的形状就是契约**——
///   虚拟键盘有"原样再导出一遍 = 官方文件逐字节相等"的判据，擅自给 SVG / JSON 补一个
///   末尾换行，那条判据立刻红。
const BYTE_EXACT_PREFIXES: [&str; 5] = [
    "licenses/",
    "build/licenses/",
    "tests/fixtures/",
    "assets/",
    "docs/schemes/",
];

/// 必须带 UTF-8 BOM 的扩展名（仅在文件含非 ASCII 时强制）。
const BOM_REQUIRED_EXTS: [&str; 1] = ["ps1"];

/// `.gitattributes` 里的一条规则。
struct Attr {
    pattern: String,
    /// `eol=lf` / `eol=crlf`；`binary` 或只写 `text` 时为 `None`。
    eol: Option<String>,
    binary: bool,
    line: usize,
}

fn gitattributes_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(".gitattributes")
}

fn parse_gitattributes(path: &Path) -> Vec<Attr> {
    let text = std::fs::read_to_string(path).unwrap_or_else(|e| {
        panic!(
            "读 {} 失败：{e}——行尾规则的正本必须在，否则门禁无从判起",
            path.display()
        )
    });
    let mut out = Vec::new();
    for (i, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut fields = line.split_whitespace();
        let Some(pattern) = fields.next() else {
            continue;
        };
        let mut eol = None;
        let mut binary = false;
        let mut saw_text = false;
        for tok in fields {
            if tok == "binary" {
                binary = true;
            } else if tok == "text" {
                saw_text = true;
            } else if let Some(v) = tok.strip_prefix("eol=") {
                eol = Some(v.to_string());
            }
        }
        let _ = saw_text; // "text" 只是标记；判定靠 eol / binary 两个字段
        out.push(Attr {
            pattern: pattern.to_string(),
            eol,
            binary,
            line: i + 1,
        });
    }
    out
}

/// 只支持仓库实际用到的三种写法；多一种写法就该扩展这里，而不是放宽匹配。
fn pattern_hits(pattern: &str, rel: &str) -> bool {
    if let Some(suffix) = pattern.strip_prefix('*') {
        // `*.rs` → 后缀匹配
        rel.ends_with(suffix)
    } else if let Some(prefix) = pattern.strip_suffix("/**") {
        // `patches/**` → 前缀匹配
        rel.starts_with(prefix)
    } else if pattern.contains('/') {
        rel.starts_with(pattern.trim_end_matches('*'))
    } else {
        // 无通配：按文件名匹配（`LICENSE`、`.gitignore`、`.editorconfig`）
        Path::new(rel).file_name().and_then(|n| n.to_str()) == Some(pattern)
    }
}

/// git 的语义：**最后一条匹配的规则生效**。
fn effective<'a>(attrs: &'a [Attr], rel: &str) -> Option<&'a Attr> {
    attrs
        .iter()
        .filter(|a| pattern_hits(&a.pattern, rel))
        .next_back()
}

fn walk(dir: &Path, root: &Path, out: &mut Vec<(PathBuf, String)>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(ft) = entry.file_type() else { continue };
        if ft.is_dir() {
            let name = entry.file_name().to_string_lossy().to_string();
            if SKIP_DIRS.contains(&name.as_str()) {
                continue;
            }
            walk(&path, root, out);
        } else if ft.is_file() {
            let rel = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            out.push((path, rel));
        }
    }
}

fn looks_binary(bytes: &[u8]) -> bool {
    bytes[..bytes.len().min(8192)].contains(&0)
}

#[test]
fn test_text_files_follow_gitattributes_and_encoding_policy() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let attrs = parse_gitattributes(&gitattributes_path());
    assert!(
        attrs.len() > 10,
        "只解析出 {} 条规则，.gitattributes 的写法可能变了（解析器要同步改）",
        attrs.len()
    );

    let mut files = Vec::new();
    walk(root, root, &mut files);
    assert!(
        files.len() > 100,
        "扫描到的文件太少（{}），路径或跳过规则可疑",
        files.len()
    );

    let mut hits: Vec<String> = Vec::new();
    for (path, rel) in files {
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        let attr = effective(&attrs, &rel);

        // ① 未登记的文本文件：不是"漏了一个扩展名"，而是规则本身有缺口。
        if attr.is_none() {
            if !looks_binary(&bytes) {
                hits.push(format!(
                    "{rel}: 文本文件未在 .gitattributes 登记 —— 加一行 `{} text eol=lf`（或 binary）",
                    rel.rsplit('/').next().unwrap_or(&rel)
                ));
            }
            continue;
        }
        let attr = attr.expect("刚判过非 None");
        if attr.binary {
            continue;
        }
        let Some(eol) = attr.eol.as_deref() else {
            hits.push(format!(
                "{rel}: .gitattributes 第 {} 行只写了 text 没写 eol —— 行尾无法判定",
                attr.line
            ));
            continue;
        };

        // ② 行尾
        let crlf = bytes.windows(2).filter(|w| *w == b"\r\n").count();
        match eol {
            "lf" => {
                if crlf > 0 {
                    hits.push(format!("{rel}: 应为 LF，实有 {crlf} 处 CRLF"));
                }
            }
            "crlf" => {
                let lf = bytes.iter().filter(|b| **b == b'\n').count();
                let cr = bytes.iter().filter(|b| **b == b'\r').count();
                let lone_lf = lf.saturating_sub(crlf);
                if lone_lf > 0 || cr != crlf {
                    hits.push(format!(
                        "{rel}: 应为 CRLF，实有 {lone_lf} 处孤立 LF、{} 处孤立 CR",
                        cr.saturating_sub(crlf)
                    ));
                }
            }
            other => hits.push(format!("{rel}: .gitattributes 里的 eol={other} 不认识")),
        }

        // ③ 编码：BOM 只允许出现在"必须带 BOM"的脚本里，且只在含非 ASCII 时才强制。
        let has_bom = bytes.starts_with(&[0xEF, 0xBB, 0xBF]);
        let ext = path
            .extension()
            .map(|e| e.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        let needs_bom =
            BOM_REQUIRED_EXTS.contains(&ext.as_str()) && bytes.iter().any(|b| *b > 0x7F);
        if has_bom && !needs_bom {
            hits.push(format!(
                "{rel}: 带 UTF-8 BOM —— 除含中文的 .ps1 外一律不要（BOM 会出现在渲染/解析的首字符）"
            ));
        }
        if needs_bom && !has_bom {
            hits.push(format!(
                "{rel}: 含非 ASCII 却没有 BOM —— Windows PowerShell 5.1 会按 ANSI 解码，中文变乱码"
            ));
        }

        // ④ 末尾换行：除逐字保留的第三方原文外，恰好一个。
        let verbatim = BYTE_EXACT_PREFIXES.iter().any(|p| rel.starts_with(p));
        if !verbatim {
            if !bytes.ends_with(b"\n") {
                hits.push(format!("{rel}: 末尾缺换行"));
            } else if bytes.ends_with(b"\n\n") {
                hits.push(format!("{rel}: 末尾多余空行"));
            }
        }
    }

    assert!(
        hits.is_empty(),
        "文本文件字节策略违规（{} 处）：\n  {}\n\
         ——行尾按 .gitattributes（它是唯一正本），编码与末尾换行按本文件顶部的常量；\
         修复要用二进制方式写，文本模式在 Windows 上会把换行转成 CRLF",
        hits.len(),
        hits.into_iter().take(15).collect::<Vec<_>>().join("\n  ")
    );
}

/// 分节读 `.editorconfig`（INI 的子集：`[glob]` + `key = value`）。
fn parse_editorconfig(path: &Path) -> Vec<(String, Vec<(String, String)>)> {
    let text =
        std::fs::read_to_string(path).unwrap_or_else(|e| panic!("读 .editorconfig 失败：{e}"));
    let mut out: Vec<(String, Vec<(String, String)>)> = Vec::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            out.push((line[1..line.len() - 1].trim().to_string(), Vec::new()));
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            if let Some(last) = out.last_mut() {
                last.1
                    .push((k.trim().to_lowercase(), v.trim().to_lowercase()));
            }
        }
    }
    out
}

fn section_value<'a>(
    sections: &'a [(String, Vec<(String, String)>)],
    glob: &str,
    key: &str,
) -> Option<&'a str> {
    sections
        .iter()
        .find(|(h, _)| h == glob)
        .and_then(|(_, kv)| kv.iter().find(|(k, _)| k == key))
        .map(|(_, v)| v.as_str())
}

/// `.editorconfig` 与 `.gitattributes` 必须说同一件事。
///
/// 两份文件管的**时机**不同（编辑器落盘 vs git 进出），所以不能删一份；但规则必须一致，
/// 否则"编辑器按 LF 存、git 按 CRLF 检"，谁都觉得对方是错的。这条判据就是防这种漂移。
#[test]
fn test_editorconfig_agrees_with_gitattributes() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let attrs = parse_gitattributes(&gitattributes_path());
    let sections = parse_editorconfig(&root.join(".editorconfig"));

    // 全局默认：LF + UTF-8 + 末尾换行。
    assert_eq!(
        section_value(&sections, "*", "end_of_line"),
        Some("lf"),
        ".editorconfig 的 [*] 必须声明 end_of_line = lf（与 .gitattributes 的默认一致）"
    );
    assert_eq!(
        section_value(&sections, "*", "charset"),
        Some("utf-8"),
        ".editorconfig 的 [*] 必须声明 charset = utf-8"
    );
    assert_eq!(
        section_value(&sections, "*", "insert_final_newline"),
        Some("true"),
        ".editorconfig 的 [*] 必须声明 insert_final_newline = true"
    );

    // CRLF 例外：.gitattributes 里 eol=crlf 的扩展名集合，必须与 .editorconfig 声明的一致。
    let mut git_crlf: Vec<String> = Vec::new();
    for a in &attrs {
        if a.eol.as_deref() == Some("crlf") {
            let ext = a
                .pattern
                .strip_prefix("*.")
                .unwrap_or(a.pattern.as_str())
                .to_string();
            git_crlf.push(ext);
        }
    }
    git_crlf.sort();

    let mut ec_crlf: Vec<String> = Vec::new();
    for (header, _) in &sections {
        if section_value(&sections, header, "end_of_line") != Some("crlf") {
            continue;
        }
        // `*.{bat,cmd}` / `*.bat`
        let body = header
            .trim_start_matches("*.")
            .trim_start_matches('{')
            .trim_end_matches('}');
        for part in body.split(',') {
            let part = part.trim();
            if !part.is_empty() {
                ec_crlf.push(part.to_string());
            }
        }
    }
    ec_crlf.sort();
    ec_crlf.dedup();

    assert_eq!(
        git_crlf, ec_crlf,
        "CRLF 例外两份清单不一致：.gitattributes={git_crlf:?}，.editorconfig={ec_crlf:?}\
         —— 改一边必须改另一边（它们管的是不同时机，都不能删）"
    );

    // BOM 例外：.gitattributes 表达不了，只能靠这条把它钉在 .editorconfig 上。
    assert_eq!(
        section_value(&sections, "*.ps1", "charset"),
        Some("utf-8-bom"),
        "[*.ps1] 必须声明 charset = utf-8-bom（含中文的 PowerShell 5.1 脚本没有 BOM 会乱码）"
    );

    // 数据/素材区：编辑器也不许顺手补末尾换行，否则"逐字节相等"的判据会红。
    assert_eq!(
        section_value(
            &sections,
            "{assets/**,docs/schemes/**}",
            "insert_final_newline"
        ),
        Some("false"),
        "[{{assets/**,docs/schemes/**}}] 必须声明 insert_final_newline = false\
         ——随包数据与素材的形状由导出工具决定，编辑器补一个换行就破坏了逐字节契约"
    );
}
