//! 更新说明的 Markdown 子集 → windui 富文本 [`RichDoc`]（零依赖，不引解析 crate）。
//!
//! 为什么是子集而不是 CommonMark：notes 是我们自己从 HISTORY 定稿小节生成的
//! （`gen_update_json.py`），语法封闭——实测整份 HISTORY 只用到 `#{2,3}` 标题、
//! `- ` 列表（含 2 空格嵌套）、`**粗体**`、`` `行内码` ``、`> ` 引用与 `---` 分隔线；
//! 斜体 / 链接 / 表格 / 代码围栏 / 图片 / 有序列表一次都没出现。子集外的写法一律
//! 按原文输出，不丢字、不 panic；真到要写链接/表格那天再换 `pulldown-cmark`
//! （事件流直接映射 RichDoc）或继续在这里加规则。
//!
//! # 刻意的方言（别当 bug 修）
//!
//! - `#{1,6}` 后**必须有空格**才算标题（`###foo` 按原文）。
//! - `---` 独占一行才算分隔线；上一行是文字时 CommonMark 会当成 setext H2，
//!   这里有意仍当分隔线（我们不在 HISTORY 里写 setext 标题）。
//! - 行内**先配对反引号、再在非 code 片段里配对恰好两枚的 `**`**：`` `**x**` `` 保持字面。
//! - 未配对的 `**`、三连及以上 `*` 或落单的反引号按字面输出（不吞字符）。
//! - 粗体可以跨行内码：`**含 `码` 的粗体**` 三段都带粗体。
//!
//! 两段式：[`parse`] 产出纯数据的块/行内游程（单测直接断结构），[`to_rich_doc`]
//! 只做映射到 windui（`RichDoc` 的字段是私有的，只能靠 `plain_text()` 核对）。

use windui::geometry::Color;
use windui::ui::{Para, RichColor, RichDoc, SpanStyle};

/// 正文基准字号（与更新窗用的一致）。
const BODY_PX: f32 = 14.0;
/// 标题逐级字号（H1..H6）。
const HEADING_PX: [f32; 6] = [20.0, 17.0, 15.5, 14.0, 14.0, 14.0];
/// 行内码底色（浅灰）。
const CODE_BG: [u8; 3] = [240, 242, 245];
/// 列表基础缩进与每层增量（逻辑 px）。
const LIST_INDENT: i32 = 8;
const LIST_LEVEL_PX: i32 = 18;
/// 「• 」前缀的宽度（悬挂缩进的续行对齐量）。
const BULLET: &str = "• ";
const BULLET_HANG: i32 = 14;
/// 引用块缩进。
const QUOTE_INDENT: i32 = 14;

/// 行内游程的种类（决定加粗 / 等宽）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RunKind {
    Text,
    Bold,
    Code,
    BoldCode,
}

/// 一段同样式文字。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Run {
    pub kind: RunKind,
    pub text: String,
}

/// 块级节点。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Block {
    Heading {
        level: u8,
        runs: Vec<Run>,
    },
    Para {
        indent: i32,
        hanging: Option<i32>,
        quote: bool,
        runs: Vec<Run>,
    },
    Divider,
}

/// 一行是不是分隔线：独占一行、3 个以上同一种 `-`/`*`/`_`。
fn is_rule(trimmed: &str) -> bool {
    let mut chars = trimmed.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !matches!(first, '-' | '*' | '_') {
        return false;
    }
    let mut n = 0usize;
    for c in trimmed.chars() {
        if c != first {
            return false;
        }
        n += 1;
    }
    n >= 3
}

/// 标题：`#{1,6}` 后**必须**跟空格。
fn heading(line: &str) -> Option<(u8, &str)> {
    let hashes = line.bytes().take_while(|b| *b == b'#').count();
    if !(1..=6).contains(&hashes) {
        return None;
    }
    let rest = line.get(hashes..)?;
    let rest = rest.strip_prefix(' ')?;
    Some((hashes as u8, rest.trim_start()))
}

/// 列表项：前导空格（每 2 个一级）+ `- `/`* `。返回 (层级, 项正文)。
fn bullet(line: &str) -> Option<(u8, &str)> {
    let spaces = line.bytes().take_while(|b| *b == b' ').count();
    // 只认 0~4 个前导空格（更深的当缩进正文，不猜）
    if spaces > 4 {
        return None;
    }
    let rest = line.get(spaces..)?;
    let body = rest
        .strip_prefix("- ")
        .or_else(|| rest.strip_prefix("* "))?;
    Some(((spaces / 2) as u8, body.trim_start()))
}

/// 引用行：`> ` 或单独一个 `>`。
fn quote_line(line: &str) -> Option<&str> {
    let t = line.trim_start();
    if let Some(rest) = t.strip_prefix("> ") {
        Some(rest.trim_start())
    } else if t == ">" {
        Some("")
    } else {
        None
    }
}

/// 在 `bytes[from..]` 里找长度**恰好为 `n`** 的反引号游程的起始下标。
fn find_tick_run(bytes: &[u8], from: usize, n: usize) -> Option<usize> {
    let mut j = from;
    while j < bytes.len() {
        if bytes[j] == b'`' {
            let mut m = 0usize;
            while j + m < bytes.len() && bytes[j + m] == b'`' {
                m += 1;
            }
            if m == n {
                return Some(j);
            }
            j += m;
        } else {
            j += 1;
        }
    }
    None
}

/// 把一个段落的原始文字切成行内游程。
///
/// 三遍扫描（顺序是硬要求，反了必错）：
/// 1. 圈出行内码区间（反引号按同长度配对；落单的游程不算 code，按字面）；
/// 2. **在行内码区间之外**找 `**` 的位置，两两成对；个数为奇数时**最后一个**
///    按字面（不吞字符）；区间内的 `**` 一律不动；
/// 3. 按这些标记切游程并切换粗体。
///
/// 之前把"有没有闭合 `**`"写成每次都往后找——闭合那一枚后面自然没有 `**`，
/// 于是被当字面，粗体永远关不掉（单测当场红）。
pub(crate) fn inline(text: &str) -> Vec<Run> {
    let bytes = text.as_bytes();

    // 1) 行内码区间：(反引号游程起点, 内容起点, 内容终点, 闭合游程之后)
    let mut code: Vec<(usize, usize, usize, usize)> = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'`' {
            let mut n = 0usize;
            while i + n < bytes.len() && bytes[i + n] == b'`' {
                n += 1;
            }
            if let Some(close) = find_tick_run(bytes, i + n, n) {
                code.push((i, i + n, close, close + n));
                i = close + n;
                continue;
            }
            i += n;
            continue;
        }
        i += 1;
    }
    let in_code = |pos: usize| {
        // code 区间按起点递增且互不重叠（扫描顺序保证），二分定位即可。
        let idx = code.partition_point(|&(s, _, _, _)| s <= pos);
        idx > 0 && pos < code[idx - 1].3
    };

    // 2) 区间外**恰好两枚**的 `*` 游程位置，成对；三连及以上不在子集内，
    //    整段按字面输出，避免把 `***x***` 消费成加粗的 `*x*`（吞星号）。
    let mut marks: Vec<usize> = Vec::new();
    let mut j = 0usize;
    while j < bytes.len() {
        if bytes[j] == b'*' && !in_code(j) {
            let mut n = 0usize;
            while j + n < bytes.len() && bytes[j + n] == b'*' && !in_code(j + n) {
                n += 1;
            }
            if n == 2 {
                marks.push(j);
            }
            j += n;
        } else {
            j += 1;
        }
    }
    if marks.len() % 2 == 1 {
        marks.pop();
    }
    let is_mark = |pos: usize| marks.binary_search(&pos).is_ok();

    // 3) 切游程
    let mut runs: Vec<Run> = Vec::new();
    let mut cur = String::new();
    let mut bold = false;
    let mut i = 0usize;
    let flush = |runs: &mut Vec<Run>, cur: &mut String, bold: bool| {
        if cur.is_empty() {
            return;
        }
        let kind = if bold { RunKind::Bold } else { RunKind::Text };
        runs.push(Run {
            kind,
            text: std::mem::take(cur),
        });
    };
    while i < bytes.len() {
        let code_at = code.binary_search_by_key(&i, |&(s, _, _, _)| s).ok();
        if let Some(ci) = code_at {
            let (_, c_start, c_end, after) = code[ci];
            flush(&mut runs, &mut cur, bold);
            let mut content = &text[c_start..c_end];
            // CommonMark：两端各一个空格且不是全空格时各剥一个
            if content.len() >= 2
                && content.starts_with(' ')
                && content.ends_with(' ')
                && !content.trim().is_empty()
            {
                content = &content[1..content.len() - 1];
            }
            runs.push(Run {
                kind: if bold { RunKind::BoldCode } else { RunKind::Code },
                text: content.to_string(),
            });
            i = after;
            continue;
        }
        if bytes[i] == b'*'
            && i + 1 < bytes.len()
            && bytes[i + 1] == b'*'
            && !in_code(i)
            && is_mark(i)
        {
            flush(&mut runs, &mut cur, bold);
            bold = !bold;
            i += 2;
            continue;
        }
        let Some(ch) = text.get(i..).and_then(|s| s.chars().next()) else {
            break;
        };
        cur.push(ch);
        i += ch.len_utf8();
    }
    flush(&mut runs, &mut cur, bold);
    runs
}

/// 一段续行是否该直接拼接（中文直接拼，ASCII 边界补空格）。
fn join_soft(acc: &mut String, next: &str) {
    if acc.is_empty() {
        acc.push_str(next);
        return;
    }
    let prev_cjk = acc.chars().next_back().is_some_and(|c| !c.is_ascii());
    let next_cjk = next.chars().next().is_some_and(|c| !c.is_ascii());
    if prev_cjk || next_cjk || acc.ends_with(' ') {
        acc.push_str(next);
    } else {
        acc.push(' ');
        acc.push_str(next);
    }
}

/// Markdown 子集 → 块序列。
pub(crate) fn parse(md: &str) -> Vec<Block> {
    let mut blocks: Vec<Block> = Vec::new();
    // 正在累积的普通段落：(indent, hanging, quote, 原文)
    let mut para: Option<(i32, Option<i32>, bool, String)> = None;

    fn flush(para: &mut Option<(i32, Option<i32>, bool, String)>, blocks: &mut Vec<Block>) {
        if let Some((indent, hanging, quote, text)) = para.take() {
            blocks.push(Block::Para {
                indent,
                hanging,
                quote,
                runs: inline(&text),
            });
        }
    }

    for raw in md.lines() {
        let line = raw.trim_end_matches('\r');
        let trimmed = line.trim();
        if trimmed.is_empty() {
            flush(&mut para, &mut blocks);
            continue;
        }
        if is_rule(trimmed) {
            flush(&mut para, &mut blocks);
            blocks.push(Block::Divider);
            continue;
        }
        if let Some((level, rest)) = heading(line) {
            flush(&mut para, &mut blocks);
            blocks.push(Block::Heading {
                level,
                runs: inline(rest),
            });
            continue;
        }
        if let Some((level, rest)) = bullet(line) {
            flush(&mut para, &mut blocks);
            let indent = LIST_INDENT + i32::from(level) * LIST_LEVEL_PX;
            let mut runs = vec![Run {
                kind: RunKind::Text,
                text: BULLET.to_string(),
            }];
            runs.extend(inline(rest));
            blocks.push(Block::Para {
                indent,
                hanging: Some(BULLET_HANG),
                quote: false,
                runs,
            });
            continue;
        }
        if let Some(rest) = quote_line(line) {
            match para.as_mut() {
                Some((_, _, true, text)) => join_soft(text, rest),
                _ => {
                    flush(&mut para, &mut blocks);
                    para = Some((QUOTE_INDENT, None, true, rest.to_string()));
                }
            }
            continue;
        }
        // 普通续行：并入当前段落（列表项/引用的续行也走这里）
        match para.as_mut() {
            Some((_, _, _, text)) => join_soft(text, trimmed),
            None => para = Some((0, None, false, trimmed.to_string())),
        }
    }
    flush(&mut para, &mut blocks);
    blocks
}

/// 游程 → `SpanStyle`（标题带字号 + 加粗；引用用次要色；行内码等宽 + 浅底）。
fn run_style(run: &Run, heading_px: Option<f32>, quote: bool) -> SpanStyle {
    let mut st = SpanStyle::new();
    if let Some(px) = heading_px {
        st = st.size(px).weight(600);
    }
    if quote {
        st = st.fg(RichColor::Muted);
    }
    match run.kind {
        RunKind::Text => st,
        RunKind::Bold => st.weight(600),
        RunKind::Code => st
            .family("Consolas")
            .bg(RichColor::Fixed(Color::rgba(CODE_BG[0], CODE_BG[1], CODE_BG[2], 255))),
        RunKind::BoldCode => st
            .weight(600)
            .family("Consolas")
            .bg(RichColor::Fixed(Color::rgba(CODE_BG[0], CODE_BG[1], CODE_BG[2], 255))),
    }
}

/// Markdown 子集 → windui 富文本文档（更新说明窗直接用 `Element::rich`）。
pub(crate) fn to_rich_doc(md: &str) -> RichDoc {
    let mut doc = RichDoc::new();
    for block in parse(md) {
        match block {
            Block::Divider => {
                doc = doc.divider();
            }
            Block::Heading { level, runs } => {
                let idx = usize::from(level.clamp(1, 6) - 1);
                let px = HEADING_PX.get(idx).copied().unwrap_or(BODY_PX);
                let mut p = Para::new().spacing_before(10);
                for r in &runs {
                    p = p.span(r.text.clone(), run_style(r, Some(px), false));
                }
                doc = doc.para(p);
            }
            Block::Para {
                indent,
                hanging,
                quote,
                runs,
            } => {
                let mut p = Para::new();
                if indent > 0 {
                    p = p.indent(indent);
                }
                if let Some(h) = hanging {
                    p = p.hanging(h);
                }
                for r in &runs {
                    p = p.span(r.text.clone(), run_style(r, None, quote));
                }
                doc = doc.para(p);
            }
        }
    }
    doc
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(runs: &[Run]) -> Vec<(RunKind, &str)> {
        runs.iter().map(|r| (r.kind, r.text.as_str())).collect()
    }

    #[test]
    fn heading_needs_space_after_hashes() {
        let b = parse("### 新增");
        assert!(matches!(&b[0], Block::Heading { level: 3, .. }), "{b:?}");
        // ###foo 不是标题，按原文段落
        let b = parse("###foo");
        assert!(
            matches!(&b[0], Block::Para { .. }),
            "无空格不是标题：{b:?}"
        );
        assert_eq!(to_rich_doc("###foo").plain_text(), "###foo");
    }

    #[test]
    fn bold_and_code_precedence() {
        // code span 内部字面：** 不变粗
        let runs = inline("`**x**`");
        assert_eq!(kinds(&runs), vec![(RunKind::Code, "**x**")]);
        // 粗体里含行内码：三段都在粗体里
        let runs = inline("**含 `码` 的粗体**");
        assert_eq!(
            kinds(&runs),
            vec![
                (RunKind::Bold, "含 "),
                (RunKind::BoldCode, "码"),
                (RunKind::Bold, " 的粗体"),
            ]
        );
    }

    #[test]
    fn unpaired_markers_stay_literal() {
        let runs = inline("a **b");
        assert_eq!(kinds(&runs), vec![(RunKind::Text, "a **b")]);
        let runs = inline("a `b");
        assert_eq!(kinds(&runs), vec![(RunKind::Text, "a `b")]);
        // 三段里落单的那个 `**` 留字面，不吞字符
        let runs = inline("**a** b **c");
        assert_eq!(
            kinds(&runs),
            vec![(RunKind::Bold, "a"), (RunKind::Text, " b **c")]
        );
    }

    #[test]
    fn bullet_levels_and_rule_dialect() {
        let b = parse("- 一级\n  - 二级\n---\n> 引用");
        assert!(matches!(&b[0], Block::Para { indent: 8, hanging: Some(14), .. }));
        assert!(matches!(&b[1], Block::Para { indent: 26, hanging: Some(14), .. }));
        assert!(matches!(&b[2], Block::Divider));
        assert!(matches!(&b[3], Block::Para { indent: 14, quote: true, .. }));
        // 列表项里的行内语法照常解析
        let b = parse("- **粗体** 和 `码`");
        if let Block::Para { runs, .. } = &b[0] {
            assert_eq!(
                kinds(runs),
                vec![
                    (RunKind::Text, "• "),
                    (RunKind::Bold, "粗体"),
                    (RunKind::Text, " 和 "),
                    (RunKind::Code, "码"),
                ]
            );
        } else {
            panic!("应是列表段");
        }
    }

    #[test]
    fn plain_text_keeps_every_character_of_plain_input() {
        // 不含标记字符的任意输入：plain_text 与源文除换行外逐字一致
        for s in [
            "普通一句话。",
            "a b c",
            "含 空格 与 中文 标点，。！",
            "CodeLike: keyboard_pet.layout = x",
        ] {
            assert_eq!(to_rich_doc(s).plain_text(), s, "{s:?}");
        }
    }

    #[test]
    fn arbitrary_markdown_never_panics_and_loses_no_text() {
        let cases = [
            "",
            "***",
            "`````",
            "**",
            "** **",
            "**`x`",
            "`x**y**z`",
            "###",
            "####### x",
            "- ",
            "-",
            ">",
            ">\n>\n>",
            "- **粗体 `码` **尾**",
            "a\r\nb\r\n\r\n- c",
        ];
        for s in cases {
            let doc = to_rich_doc(s);
            let _ = doc.plain_text();
        }
        // 未配对标记不丢字
        assert_eq!(to_rich_doc("**a** b **c").plain_text(), "a b **c");
        assert_eq!(to_rich_doc("`a").plain_text(), "`a");
    }

    #[test]
    fn full_history_parses_without_losing_key_phrases() {
        let src = include_str!("../../docs/HISTORY.md");
        let doc = to_rich_doc(src);
        let text = doc.plain_text();
        // 抽几条各小节的关键句：标记被剥掉，正文要在
        for needle in [
            "键盘桌宠桌布忽隐忽现与偏淡",
            "键盘资产合成一个文件夹",
            "键盘桌宠动作更顺滑",
        ] {
            assert!(text.contains(needle), "HISTORY 文本丢了：{needle}");
        }
        // 剥掉标记后不应残留未配对的包装符（成对标记必须被消费）
        assert!(!text.contains("**"), "成对的 ** 应被消费掉");
        // 每行非空正文去掉标记后的片段都应出现在 plain_text 里（粗粒度不丢字）
        for line in src.lines().filter(|l| !l.trim().is_empty()) {
            let cleaned: String = line
                .trim_start_matches(['#', ' '])
                .trim_start_matches("- ")
                .trim_start_matches("> ")
                .replace("**", "")
                .replace('`', "");
            let cleaned = cleaned.trim();
            if cleaned.len() < 6 {
                continue;
            }
            let probe: String = cleaned.chars().take(12).collect();
            assert!(
                text.contains(&probe),
                "HISTORY 一行丢了：{probe}（源 {line}）"
            );
        }
    }

    #[test]
    fn r7b_inline_code_boundaries_stay_literal() {
        // code 区间两端与 `**` 紧贴：区间内的 `**` 一律字面，区间外的照常配对。
        assert_eq!(
            kinds(&inline("a `**x**` b")),
            vec![
                (RunKind::Text, "a "),
                (RunKind::Code, "**x**"),
                (RunKind::Text, " b"),
            ]
        );
        assert_eq!(
            kinds(&inline("**`a`**")),
            vec![(RunKind::BoldCode, "a")]
        );
        assert_eq!(
            kinds(&inline("`a` **b** `c`")),
            vec![
                (RunKind::Code, "a"),
                (RunKind::Text, " "),
                (RunKind::Bold, "b"),
                (RunKind::Text, " "),
                (RunKind::Code, "c"),
            ]
        );
        // 多反引号游程按同长度配对，内容里的单个反引号是字面。
        assert_eq!(kinds(&inline("``a`b``")), vec![(RunKind::Code, "a`b")]);
        // 落单的 `**` 仍是字面。
        assert_eq!(kinds(&inline("`x` **")), vec![(RunKind::Code, "x"), (RunKind::Text, " **")]);
    }

    /// r7b（低-5）：长输入上 in_code / marks 的线性查找会退化成 O(n²)。
    /// 这里用 3000 段行内码 + 20000 个 `**`：旧实现约 2.6 亿次比较（release 数秒），
    /// 二分实现是毫秒级。阈值放得很宽，只拦"数量级退化"，不跟机器噪声较劲。
    #[test]
    fn r7b_inline_stays_fast_on_long_mixed_input() {
        let mut s = String::new();
        for i in 0..3000 {
            s.push_str("`c");
            s.push_str(&i.to_string());
            s.push_str("` ");
        }
        for _ in 0..20_000 {
            s.push_str("**b");
        }
        let started = std::time::Instant::now();
        let runs = inline(&s);
        let elapsed = started.elapsed();
        assert!(!runs.is_empty());
        assert!(
            elapsed < std::time::Duration::from_secs(2),
            "inline 在 {} 字节上用了 {elapsed:?}，疑似退化为 O(n²)",
            s.len()
        );
    }

    /// 三连及以上 `*` 不在子集内：按字面输出，不得吞掉星号。
    #[test]
    fn triple_asterisks_never_lose_characters() {
        for s in [
            "***x***",
            "****x****",
            "a ***b*** c",
        ] {
            assert_eq!(to_rich_doc(s).plain_text(), s, "不应吞字符：{s}");
        }
        assert_eq!(
            kinds(&inline("***x***")),
            vec![(RunKind::Text, "***x***")]
        );
        // 合法的两连 `**` 仍要成对消费。
        assert_eq!(
            kinds(&inline("**x**")),
            vec![(RunKind::Bold, "x")]
        );
    }
}
