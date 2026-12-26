//! 剪贴板历史单测（含从源码切片做结构断言的 helpers）。

// 兄弟子模块同属本模块命名空间，glob 互引（未用不告警）。
use super::api::*;
use super::panel::*;
use super::*;

// ── 纯函数单测（过滤 / 去重 / 淘汰 / URL 判定 / 缩略图 / 签名）──────────

fn entry(kind: Kind, text: &str, files: &[&str], w: i32, h: i32, sig: u64) -> ClipEntry {
    ClipEntry {
        id: 0,
        kind,
        text: text.into(),
        files: files.iter().map(|s| s.to_string()).collect(),
        thumb: None,
        w,
        h,
        full: None,
        html: None,
        fav: false,
        ts: 0,
        hash: sig,
        missing: false,
    }
}

/// ★ 贴图镜像的三条语义（把「贴图」的素材换成剪贴板历史）：
/// 文件不进、顺序跟历史（新→旧）、深度封顶 [`PIN_MIRROR_MAX`]。
///
/// 这三条合起来就是"按剪贴板顺序贴图"的全部内容。镜像顺序一旦反过来或漏掉图片，
/// 贴图键会退化成用户报的那个样子：翻来覆去只贴同一条。
#[test]
fn pin_mirror_keeps_images_and_text_in_history_order_but_skips_files() {
    let mut img = entry(Kind::Image, "", &[], 4, 4, 11);
    img.id = 3;
    img.full = Some("temp\\clipboard\\images\\aaa.png".into());
    // 没有全尺寸原件（窄图不降采样）时必须退回缩略图路径，否则这张图贴不出来。
    let mut thumb_only = entry(Kind::Image, "", &[], 2, 2, 14);
    thumb_only.id = 4;
    thumb_only.thumb = Some("temp\\clipboard\\thumbs\\bbb.png".into());
    let mut file = entry(Kind::File, "", &["C:\\a.txt"], 0, 0, 12);
    file.id = 2;
    let mut txt = entry(Kind::Text, "你好", &[], 0, 0, 13);
    txt.id = 1;

    sync_pin_mirror(&[thumb_only, img, file, txt]);
    let got = pin_items();
    assert_eq!(got.len(), 3, "文件条目不进贴图素材");
    assert_eq!(got[0].id, 4, "顺序必须跟历史（新→旧）");
    assert_eq!(got[1].id, 3);
    assert!(matches!(&got[0].source, PinSource::Image(p) if p.ends_with("bbb.png")));
    assert!(matches!(&got[1].source, PinSource::Image(p) if p.ends_with("aaa.png")));
    assert_eq!(got[2].id, 1);
    assert!(matches!(&got[2].source, PinSource::Text(t) if t == "你好"));

    // 深度封顶：比回溯档更深的老条目不再进镜像。
    let many: Vec<ClipEntry> = (0..(PIN_MIRROR_MAX + 8) as u64)
        .map(|i| {
            let mut e = entry(Kind::Text, "x", &[], 0, 0, i);
            e.id = i;
            e
        })
        .collect();
    sync_pin_mirror(&many);
    assert_eq!(pin_items().len(), PIN_MIRROR_MAX);

    // 清空历史必须同步清镜像，否则"清完还能贴出旧图"。
    sync_pin_mirror(&[]);
    assert!(pin_items().is_empty());
}

/// 图片条目的文件引用解析：新条目优先 `images/` 原件，老条目（无原件）退
/// `thumbs/`（≤720px 时代那份本就是全尺寸像素），皆无则 None（纯像素写回）。
/// 见 `image_entry_file_rel` 与 "粘贴为文件"改造。
#[test]
fn 图片条目文件引用优先原件再退缩略图() {
    let mut full = entry(Kind::Image, "", &[], 10, 10, 0);
    full.full = Some("images/ab.png".into());
    full.thumb = Some("thumbs/ab.png".into());
    assert_eq!(
        image_entry_file_rel(&full),
        Some("images/ab.png".to_string())
    );

    let mut legacy = entry(Kind::Image, "", &[], 10, 10, 0);
    legacy.thumb = Some("thumbs/ab.png".into());
    assert_eq!(
        image_entry_file_rel(&legacy),
        Some("thumbs/ab.png".to_string())
    );

    let none = entry(Kind::Image, "", &[], 10, 10, 0);
    assert_eq!(image_entry_file_rel(&none), None);
}

/// 门禁护栏（批次二教训）：真剪贴板端到端用例跑在**真实系统剪贴板**上。
/// 任何本程序实例（主程序 / 录制子进程）的剪贴板监控都会把测试写入的裸图**当场捕获
/// 并重写上板**，断言必然红——那不是代码缺陷，是环境干扰。ToolHelp 进程快照探测：
/// 检测到实例 → 打印原因并返回 false（调用方跳过）；没有实例 → true（放行）。
fn no_curseen_instance_or_skip() -> bool {
    use windows::Win32::System::Diagnostics::ToolHelp::*;
    let mut pids: Vec<u32> = Vec::new();
    unsafe {
        if let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) {
            let mut entry = PROCESSENTRY32W {
                dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
                ..Default::default()
            };
            if Process32FirstW(snap, &mut entry).is_ok() {
                loop {
                    // ★ szExeFile 是定长 [u16; 260]，带结尾 NUL——不 trim 掉的话
                    // "curseen.exe\0" 永远不等于 "curseen.exe"，护栏恒放行（首版踩过）。
                    let name = String::from_utf16_lossy(&entry.szExeFile);
                    let name = name.trim_end_matches('\0').to_ascii_lowercase();
                    if name == "curseen.exe" || name == "curseen-rec.exe" {
                        pids.push(entry.th32ProcessID);
                    }
                    if Process32NextW(snap, &mut entry).is_err() {
                        break;
                    }
                }
            }
            let _ = windows::Win32::Foundation::CloseHandle(snap);
        }
    }
    if pids.is_empty() {
        true
    } else {
        eprintln!(
            "跳过（环境干扰护栏， 批次二）：检测到本程序实例在跑（pid {pids:?}）——\
                 它们的剪贴板监控会把测试写入的裸图当场重写上板。停掉所有 CurSeen 实例再跑门禁。"
        );
        false
    }
}

/// 裸图判定：文件板 / 自写屏蔽命中 → 拒绝；纯位图板 → 放行。
/// （文本/HTML 板不拒——重写会原样搬走它们，不算损失。）
#[test]
fn 裸图判定_文件板拒绝_纯图放行() {
    if !no_curseen_instance_or_skip() {
        return;
    }
    // ★ 本测试往**真板**写文件板 / 裸图 / 自写屏蔽——必须与其它碰真板的测试互斥，
    // 否则和 e2e 并发时会把对方的板内容换掉，表现为"板上文件引用应指向 images/
    // 原件 left: None"这类随机假阴性（实测）。
    let _g = crate::platform::clipboard::CLIPBOARD_TEST_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    unsafe {
        // 文件板：绝不算裸图。
        write_files(&["C:\\curseen_probe\\a.png".to_string()]);
        assert!(!clipboard_is_bare_image(0));
        // 纯位图板（截图工具/画图这类来源）：裸图，允许重写。
        let shot = Shot {
            w: 2,
            h: 2,
            bgra: vec![1, 2, 3, 255, 4, 5, 6, 255, 7, 8, 9, 255, 10, 11, 12, 255],
        };
        assert!(crate::platform::screenshot::to_clipboard(&shot).is_ok());
        assert!(clipboard_is_bare_image(0));
        // 自写屏蔽命中：绝不重写（防回环）。
        let fmt = reg_fmt(crate::platform::screenshot::SELF_SHIELD_FORMAT);
        assert!(fmt != 0);
        crate::platform::clipboard::with_clipboard(|| {
            crate::platform::screenshot::set_self_shield_opened();
            Some(())
        });
        assert!(!clipboard_is_bare_image(fmt));
    }
}

/// 端到端（真板）：板上放一张裸图 → `capture_image_bg` → 板应被重写为
/// 文件引用 + 像素 + PNG，且 HDROP 第一条路径指向 `images/` 原件。
/// 这就是"复制图片 → 桌面直接 Ctrl+V 贴出文件"的产品判据。
#[test]
fn 捕获裸图后板上出现文件引用() {
    if !no_curseen_instance_or_skip() {
        return;
    }
    let _g = crate::platform::clipboard::CLIPBOARD_TEST_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let tmp = std::env::temp_dir().join("curseen_clip_rewrite_e2e");
    let thumbs = tmp.join("thumbs");
    let images = tmp.join("images");
    let _ = std::fs::create_dir_all(&thumbs);
    let _ = std::fs::create_dir_all(&images);
    let shot = Shot {
        w: 8,
        h: 8,
        bgra: vec![0x40_u8; 8 * 8 * 4],
    };
    assert!(crate::platform::screenshot::to_clipboard(&shot).is_ok());
    let mut last = None;
    let (cap, _) = capture_image_bg(0, &thumbs, Some(&images), &mut last);
    let cap = cap.expect("8x8 裸图应能捕获");
    let full_rel = cap.full.clone().expect("恒存口径下原件应已落盘");
    let full_abs = from_app_relative(&full_rel);
    assert!(
        full_abs.is_file(),
        "备份原件应真实存在：{}",
        full_abs.display()
    );
    unsafe {
        // `cargo test` 默认并行时，其他剪贴板测试可能在这一瞬占着板（同进程一次
        // 只有一个线程能开板）——读不到是瞬时 contention，重试而不是假阴性。
        let mut first = None;
        for _ in 0..20 {
            first = crate::platform::clipboard::with_clipboard(|| {
                use windows::Win32::Foundation::HGLOBAL;
                use windows::Win32::System::DataExchange::{
                    GetClipboardData, IsClipboardFormatAvailable,
                };
                use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
                if IsClipboardFormatAvailable(CF_HDROP_U).is_err() {
                    return None;
                }
                let h = GetClipboardData(CF_HDROP_U).ok()?;
                let ptr = GlobalLock(HGLOBAL(h.0));
                if ptr.is_null() {
                    return None;
                }
                let size = GlobalSize(HGLOBAL(h.0)) as usize;
                // SAFETY: ptr 是刚 GlobalLock 成功的指针，size 是系统报的长度；只读，
                // 读完整块 GlobalUnlock（剪贴板持有所有权，不 GlobalFree）。
                let bytes = std::slice::from_raw_parts(ptr.cast::<u8>(), size);
                let parsed = parse_dropfiles(bytes);
                let _ = GlobalUnlock(HGLOBAL(h.0));
                parsed.and_then(|v| v.first().cloned())
            });
            if first.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert_eq!(
            first.as_deref(),
            Some(full_abs.to_string_lossy().as_ref()),
            "板上文件引用应指向 images/ 原件"
        );
        let png_fmt = crate::platform::clipboard::png_format();
        assert!(
            png_fmt != 0 && IsClipboardFormatAvailable(png_fmt).is_ok(),
            "PNG 格式应随重写上板"
        );
    }
    let _ = std::fs::remove_dir_all(&tmp);
}

/// ★ 超限大文本预览截断必须按**字符边界**（多字节中文不能被拦腰切成半个字，
/// 更不能像旧实现 `&text[..n]` 那样直接 panic）。
// ── DROPFILES 自解析（崩溃后加：不再交给 shell32 解引用）──
fn dropfiles(wide: bool, paths: &[&str]) -> Vec<u8> {
    let mut v = vec![0u8; DROPFILES_HEADER];
    v[0..4].copy_from_slice(&(DROPFILES_HEADER as u32).to_le_bytes());
    v[16..20].copy_from_slice(&(u32::from(wide)).to_le_bytes());
    for p in paths {
        if wide {
            for u in p.encode_utf16() {
                v.extend_from_slice(&u.to_le_bytes());
            }
            v.extend_from_slice(&0u16.to_le_bytes());
        } else {
            v.extend_from_slice(p.as_bytes());
            v.push(0);
        }
    }
    if wide {
        v.extend_from_slice(&0u16.to_le_bytes());
    } else {
        v.push(0);
    }
    v
}

#[test]
fn dropfiles_parses_wide_and_ansi_lists() {
    let w = dropfiles(true, &["C:\\a.txt", "D:\\b b.docx"]);
    assert_eq!(
        parse_dropfiles(&w),
        Some(vec!["C:\\a.txt".to_string(), "D:\\b b.docx".to_string()])
    );
    let a = dropfiles(false, &["C:\\x", "C:\\y"]);
    assert_eq!(
        parse_dropfiles(&a),
        Some(vec!["C:\\x".to_string(), "C:\\y".to_string()])
    );
    // 空列表（只有双 NUL 结尾）
    let empty = dropfiles(true, &[]);
    assert_eq!(parse_dropfiles(&empty), Some(vec![]));
}

#[test]
fn dropfiles_rejects_untrusted_headers() {
    // 1) 头都装不下
    assert_eq!(parse_dropfiles(&[0u8; 8]), None);
    // 2) pFiles 指到缓冲外（就是崩溃那次的形状：shell32 会照着它去解引用）
    let mut bad = dropfiles(true, &["C:\\a.txt"]);
    bad[0..4].copy_from_slice(&0x7FFF_FFFFu32.to_le_bytes());
    assert_eq!(parse_dropfiles(&bad), None);
    // 3) pFiles 落在头之前
    let mut bad2 = dropfiles(true, &["C:\\a.txt"]);
    bad2[0..4].copy_from_slice(&4u32.to_le_bytes());
    assert_eq!(parse_dropfiles(&bad2), None);
    // 4) 最后一条没有收尾的 NUL（宽字符且截断到奇数长度也算）
    let mut bad3 = dropfiles(true, &["C:\\a.txt"]);
    bad3.pop();
    assert_eq!(parse_dropfiles(&bad3), None);
}

#[test]
fn dropfiles_caps_runaway_list() {
    // 缓冲全是 'A'（没有 NUL 收尾）：要么判畸形，要么按上限收住，绝不能死循环
    let mut v = vec![0u8; DROPFILES_HEADER];
    v[0..4].copy_from_slice(&(DROPFILES_HEADER as u32).to_le_bytes());
    v[16..20].copy_from_slice(&1u32.to_le_bytes());
    v.extend(std::iter::repeat_n(b'A', 4096));
    match parse_dropfiles(&v) {
        None => {}
        Some(list) => assert!(list.len() <= MAX_DROP_FILES, "列表条数未被上限收住"),
    }
}

#[test]
fn safe_prefix_cuts_on_char_boundaries_only() {
    // "红色" 每个 3 字节：max=4 落在第二字中间 → 回退到 3。
    assert_eq!(safe_prefix("红色红", 4), "红");
    assert_eq!(safe_prefix("红色红", 3), "红");
    assert_eq!(safe_prefix("红色红", 6), "红色");
    // 短文本原样。
    assert_eq!(safe_prefix("abc", 100), "abc");
    assert_eq!(safe_prefix("", 10), "");
    // emoji（4 字节）也不panic。
    assert_eq!(safe_prefix("😀😀", 5), "😀");
    // 长度语义：结果一定是合法 str 且字节长度 ≤ max。
    let big = "中".repeat(1000);
    let cut = safe_prefix(&big, 999);
    assert!(cut.len() <= 999 && cut.chars().all(|c| c == '中'));
}

/// 超限文本条目的 hash 必须掺入 `full`（不同全文、同预览不能互相吞并）。
#[test]
fn push_hash_distinguishes_different_full_paths() {
    let a = Some("temp/clipboard/texts/aaaa.txt".to_string());
    let b = Some("temp/clipboard/texts/bbbb.txt".to_string());
    assert_ne!(full_hash(&a), full_hash(&b));
    assert_eq!(full_hash(&a), full_hash(&a.clone()));
    assert_eq!(full_hash(&None), full_hash(&None));
}

#[test]
fn url_judgment() {
    assert!(is_url("https://example.com"));
    assert!(is_url("http://a.b/c"));
    assert!(is_url("www.example.com/x"));
    assert!(is_url("ftp://host/file"));
    assert!(!is_url("not a url"));
    assert!(!is_url("line1\nline2"));
    assert!(!is_url(""));
}

#[test]
fn title_bar_drag_excludes_only_the_interactive_bits() {
    // 可拖：放大镜、左侧空白、计数那条、顶栏上下那圈 GAP。
    for (x, y) in [
        (GAP, TOP_Y + 4),                   // 放大镜（旧版唯一能拖的一块）
        (GAP + DRAG_W + 1, TOP_Y),          // 放大镜右缘与搜索框之间的缝
        (count_rect().left + 8, TOP_B - 4), // 计数文字那条
        (edit_left() - 1, TOP_Y + 2),       // 搜索框左侧那道缝
        (12, TOP_Y - 1),                    // 顶栏上方的 GAP（x=12 已在搜索框列内）
        (120, TOP_Y - 1),                   // 同上：GAP 那条通吃
        (count_rect().right - 1, TOP_B - 1),
        (edit_right(), TOP_Y + 4), // 搜索框右沿外 1px：还差一格，仍归拖动
    ] {
        assert!(title_drag_at(x, y), "({x},{y}) 本该能拖");
    }
    // 不可拖：搜索框（原生 EDIT 子窗）——含它左沿内 1px；三颗按钮整条带；顶栏以下。
    for (x, y) in [
        (edit_left() + 4, TOP_Y + 4),
        (edit_right() - 1, TOP_Y + 4),
        (edit_left() + 4, TOP_B - 1),
        (PANEL_W - GAP - BTN_W * 3, TOP_Y + 4), // 置顶按钮左沿
        (PANEL_W - GAP - 1, TOP_Y + 4),         // 关闭按钮
        (PANEL_W - GAP - 1, TOP_B - 1),
    ] {
        assert!(!title_drag_at(x, y), "({x},{y}) 是交互控件，不该抢点击");
    }
    // 顶栏以下一律不是标题栏（页签 / 列表归各自的处理）。
    assert!(!title_drag_at(150, TOP_B));
    assert!(!title_drag_at(150, PANEL_H - 10));
}

#[test]
fn visible_filters_by_tab_and_query() {
    let mut v = vec![
        entry(Kind::Text, "hello world", &[], 0, 0, 1),
        entry(Kind::File, "", &["C:\\a.txt"], 0, 0, 2),
        entry(Kind::Link, "https://x.com", &[], 0, 0, 3),
        entry(Kind::Image, "", &[], 100, 80, 4),
    ];
    // 最新在前：Image, Link, File, Text
    assert_eq!(visible(&v, TabKind::All, "").len(), 4);
    assert_eq!(visible(&v, TabKind::Text, "").len(), 1);
    assert_eq!(visible(&v, TabKind::File, "").len(), 1);
    assert_eq!(visible(&v, TabKind::Link, "").len(), 1);
    assert_eq!(visible(&v, TabKind::Image, "").len(), 1);
    // 搜索
    assert_eq!(visible(&v, TabKind::All, "hello").len(), 1);
    assert_eq!(visible(&v, TabKind::All, "x.com").len(), 1);
    assert_eq!(visible(&v, TabKind::All, "a.txt").len(), 1);
    assert_eq!(visible(&v, TabKind::All, "nope").len(), 0);
    // 收藏：无收藏则为空
    assert_eq!(visible(&v, TabKind::Fav, "").len(), 0);
    v[1].fav = true;
    assert_eq!(visible(&v, TabKind::Fav, "").len(), 1);
}

#[test]
fn signature_is_content_stable() {
    let a = compute_sig(Kind::Text, "abc", &[], 0, 0, None);
    let b = compute_sig(Kind::Text, "abc", &[], 0, 0, None);
    let c = compute_sig(Kind::Text, "abd", &[], 0, 0, None);
    assert_eq!(a, b);
    assert_ne!(a, c);
    // 文件顺序不同视为不同（路径列表参与签名）
    let f1 = compute_sig(
        Kind::File,
        "",
        &["a".to_string(), "b".to_string()],
        0,
        0,
        None,
    );
    let f2 = compute_sig(
        Kind::File,
        "",
        &["b".to_string(), "a".to_string()],
        0,
        0,
        None,
    );
    assert_ne!(f1, f2);
}

/// ★★★ 同尺寸白底图**只有中部不同**时，签名必须不同（用户报
/// 「RStudio 切第二张图就不进剪贴板」）。
///
/// 形态就是 RStudio 的日常：Plots 面板尺寸固定 ⇒ 每张图同宽同高；R 图顶部是白边
/// ⇒ 前若干行逐字节相同。旧实现只把 `bgra[..4096]`（前 1024 像素，720 宽缩略图
/// 连一行半）掺进签名，于是两张内容完全不同的图签名相同 → `push` 判"重复内容"
/// → 新图整条丢弃（连 `images/{hash}.png` 都被同名覆盖）。
///
/// 这条判据在旧实现下红、新实现下绿（采样覆盖整张图）。样本刻意做成
/// **720×394 全白 + 中部一块黑**：任何"只看前缀"的实现都会把两者算成同一条。
#[test]
fn 同尺寸白底图只有中部不同也算两条() {
    let (w, h) = (720_i32, 394_i32);
    let mk = |paint: bool| {
        let mut bgra = vec![255_u8; (w as usize) * (h as usize) * 4];
        if paint {
            // 中部 80×60 的黑块：落在前 1024 像素**之外**。
            for y in 150..210usize {
                for x in 300..380usize {
                    let i = (y * (w as usize) + x) * 4;
                    bgra[i] = 0;
                    bgra[i + 1] = 0;
                    bgra[i + 2] = 0;
                }
            }
        }
        Shot { w, h, bgra }
    };
    let a = compute_sig(Kind::Image, "", &[], w, h, Some(&mk(false)));
    let b = compute_sig(Kind::Image, "", &[], w, h, Some(&mk(true)));
    assert_ne!(
        a, b,
        "两张内容不同的图撞了签名 —— 第二张会被当成重复内容丢掉（用户报的正是这个）"
    );
    // 同一份内容重复计算必须稳定（去重语义的另一半）。
    assert_eq!(a, compute_sig(Kind::Image, "", &[], w, h, Some(&mk(false))));
}

/// 末像素参与签名：右下角那一个像素不同也要算两条（采样循环走不到它）。
#[test]
fn 末像素差异也能区分() {
    let (w, h) = (100_i32, 100_i32);
    let mk = |last_black: bool| {
        let mut bgra = vec![255_u8; (w as usize) * (h as usize) * 4];
        if last_black {
            let i = bgra.len() - 4;
            bgra[i..i + 3].fill(0);
        }
        Shot { w, h, bgra }
    };
    assert_ne!(
        compute_sig(Kind::Image, "", &[], w, h, Some(&mk(false))),
        compute_sig(Kind::Image, "", &[], w, h, Some(&mk(true))),
    );
}

/// ★★ 这条钉的是整个改动的**收益本身**：写回去的必须是全尺寸，不是那张 720px 的副本。
///
/// `paste_shot` 走的就是这条路径（先试 `full` 再到 `thumbs`），一旦它退化成直接拿
/// `thumbs` 里的像素交差，用户粘回去的永远是降采样图，而这个错**肉眼几乎看不出来**——
/// 只有真的去比对尺寸才发现。所以这里把"原图 → 落盘 → 读回"整条跑一遍。
#[test]
fn original_size_survives_the_disk_round_trip() {
    let full_res = Shot {
        w: 1920,
        h: 1080,
        bgra: vec![0x77u8; (1920 * 1080 * 4) as usize],
    };
    // ① 先确认这张图确实是要被缩的：不存原件的话，能拿回来的就只有这份。
    let thumb = thumbnail_of(&full_res, THUMB_MAX_W);
    assert_eq!(
        thumb.w, THUMB_MAX_W,
        "1920 宽必须真被降采样，否则本测试无意义"
    );

    // ② 走真实落盘 + 真实解码（与运行时完全同一条 `save_png`/`shot_from_png`）。
    let dir = crate::core::paths::temp_dir().join("clip_test_roundtrip");
    let _ = std::fs::create_dir_all(&dir);
    let p = dir.join("orig.png");
    save_png(&full_res, &p).expect("原图应能落盘");
    let back = shot_from_png(&p).expect("原图应能读回");
    assert_eq!(
        (back.w, back.h),
        (full_res.w, full_res.h),
        "从 full 路径读回的必须是未降采样的 {}×{}，实际 {}×{}",
        full_res.w,
        full_res.h,
        back.w,
        back.h
    );
    assert_eq!(back.bgra.len(), full_res.bgra.len());
    let _ = std::fs::remove_file(&p);
    let _ = std::fs::remove_dir(&dir);
}

/// 一张 8×8 的索引色 GIF（4 色调色板，56 字节）。**素材不是随手挑的**，理由见下一条测试。
const TINY_INDEXED_GIF: &[u8] = &[
    0x47, 0x49, 0x46, 0x38, 0x37, 0x61, 0x08, 0x00, 0x08, 0x00, 0x81, 0x00, 0x00, 0xff, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x2c, 0x00, 0x00, 0x00, 0x00, 0x08, 0x00,
    0x08, 0x00, 0x00, 0x08, 0x0f, 0x00, 0x01, 0x08, 0x1c, 0x48, 0xb0, 0xa0, 0xc1, 0x83, 0x08, 0x13,
    0x2a, 0x4c, 0x18, 0x10, 0x00, 0x3b,
];

/// ★★★ 这条钉的是 WIC 那个必踩的坑，而素材**必须**是索引色图才测得出来。
///
/// 坑本身：[`decode_image_file`] 注释里写的——**`CopyPixels` 不做像素格式转换**，
/// 请求 BGRA 不等于得到 BGRA。踩过的实测：JPEG/PNG/BMP 的 alpha 有 25% 是垃圾，
/// GIF（原生 `8bppIndexed`）更彻底，拷出来的是**调色板索引**，画上去一整片空白。
///
/// ★ 曾经这条测试用的是纯色 PNG，结果把 converter 整段删掉它照样绿——因为那种图
/// 原生就是 32bppBGRA，根本不需要转换。测试看着在跑，其实什么都没看住。
#[test]
fn wic_decode_converts_paletted_images_into_opaque_pixels() {
    let dir = std::env::temp_dir().join("curseen_test_wic_gif");
    let _ = std::fs::create_dir_all(&dir);
    let p = dir.join("tiny.gif");
    std::fs::write(&p, TINY_INDEXED_GIF).expect("测试图应能写盘");

    let _com = ComGuard::new();
    let factory: IWICImagingFactory = unsafe {
        CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)
            .expect("WIC 工厂应该建得起来（系统自带）")
    };
    let shot = decode_image_file(&factory, &p.to_string_lossy()).expect("应该解得出来");
    assert_eq!((shot.w, shot.h), (8, 8), "小图不该被放大");
    // ★★★ 真正的判据：一个透明像素都不许有。
    assert!(
        shot.bgra.chunks_exact(4).all(|px| px[3] == 255),
        "少了 IWICFormatConverter：8bppIndexed 拷出来的是调色板索引，alpha 全 0，画上去是空白"
    );
    // 调色板第 0 项是红色，整张图应还原成红色（BGRA = 0,0,255,255），而不是吐索引值。
    assert_eq!(&shot.bgra[..4], &[0u8, 0, 255, 255], "索引色应还原成颜色");
    let _ = std::fs::remove_dir_all(&dir);
}

/// 宽图必须被缩到 [`THUMB_MAX_W`]，且还原色值不被这条链路改掉。
#[test]
fn wic_decode_scales_a_wide_source_down() {
    let dir = std::env::temp_dir().join("curseen_test_wic_scale");
    let _ = std::fs::create_dir_all(&dir);
    let (w, h) = (1000i32, 500i32);
    let bgra = std::iter::repeat_n([200u8, 100, 40, 255], (w * h) as usize)
        .flatten()
        .collect::<Vec<u8>>();
    let p = dir.join("src.png");
    assert!(
        save_png(&Shot { w, h, bgra }, &p).is_ok(),
        "测试用的底图应该能写盘"
    );

    let _com = ComGuard::new();
    let factory: IWICImagingFactory = unsafe {
        CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).expect("WIC 工厂")
    };
    let shot = decode_image_file(&factory, &p.to_string_lossy()).expect("应该解得出来");

    assert_eq!(shot.w, THUMB_MAX_W, "宽图应被缩到 THUMB_MAX_W");
    assert_eq!(shot.h, 500 * THUMB_MAX_W / 1000, "高按同比例缩");
    assert_eq!(&shot.bgra[..4], &[200u8, 100, 40, 255], "解码不该改变颜色");
    let _ = std::fs::remove_dir_all(&dir);
}

/// 给图片**文件**补预览：落到 `thumbs/`，且**不存原件**（否则跟 `images/` 重复占盘）。
#[test]
fn file_thumb_lands_on_disk_and_never_keeps_a_second_original() {
    let dir = std::env::temp_dir().join("curseen_test_filethumb");
    let _ = std::fs::create_dir_all(&dir);
    let thumbs = std::env::temp_dir().join("curseen_test_filethumb_thumbs");
    let _ = std::fs::create_dir_all(&thumbs);
    let (w, h) = (1600i32, 900i32);
    let bgra = std::iter::repeat_n([30u8, 90, 180, 255], (w * h) as usize)
        .flatten()
        .collect::<Vec<u8>>();
    let p = dir.join("pic.png");
    assert!(save_png(&Shot { w, h, bgra }, &p).is_ok());

    let _com = ComGuard::new();
    let factory: IWICImagingFactory = unsafe {
        CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).expect("WIC 工厂")
    };
    let cap = capture_file_thumb_bg(Some(&factory), &p, &thumbs).expect("应产出预览图");

    // ★ 这一路是"引用原文件"，所以**绝不该**再多存一份全尺寸原件。
    assert_eq!(cap.full, None, "文件条目多了 Image 那份原件就白占一份磁盘");
    assert_eq!(cap.w, THUMB_MAX_W, "预览宽不应超过缩略图上限");
    // 落盘的文件能被读回来，且尺寸与内存里的那份一致。
    let back = shot_from_png(&from_app_relative(&cap.rel)).expect("应能读回预览图");
    assert_eq!((back.w, back.h), (cap.w, cap.h));

    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&thumbs);
}

/// 白名单的唯一职责：挡住明显不是图片的文件，别让 worker 白跑一次 IO。
/// 能不能真解出来不是它的活——那是 WIC 的事（缺解码器时静默失败）。
#[test]
fn image_ext_gate_is_for_skipping_the_obvious_only() {
    for p in [
        "a.png",
        "A.JPG",
        "res/a.jpeg",
        "x.bmp",
        "y.gif",
        "z.webp",
        "n.tif",
        "q.tiff",
        "i.ico",
        "k.heic",
        "m.jfif",
        "v.avif",
    ] {
        assert!(is_image_ext(p), "{p} 应判为图片");
    }
    for p in [
        "setup.exe",
        "pack.zip",
        "movie.mp4",
        "noext",
        "a.png.exe",
        "a.exe.png.txt",
        "C:\\Users\\me\\Desktop\\报告.docx",
    ] {
        assert!(!is_image_ext(p), "{p} 不该判为图片");
    }
}

#[test]
fn thumbnail_scales_down_and_preserves_small() {
    let shot = Shot {
        w: 1920,
        h: 1080,
        bgra: vec![0u8; (1920 * 1080 * 4) as usize],
    };
    let t = thumbnail_of(&shot, 720);
    assert!(t.w <= 720);
    assert!(t.w > 0 && t.h > 0);
    // 小图不放大
    let small = Shot {
        w: 100,
        h: 100,
        bgra: vec![0u8; 100 * 100 * 4],
    };
    let t2 = thumbnail_of(&small, 720);
    assert_eq!(t2.w, 100);
}

#[test]
fn eviction_keeps_favorites() {
    let mut mgr = ClipboardMgr::new();
    mgr.cfg.max_entries = 3;
    for i in 0..10 {
        mgr.push(
            Kind::Text,
            format!("t{i}"),
            vec![],
            None,
            0,
            0,
            None,
            None,
            None,
        );
    }
    // 全部非收藏：应只留 3 条
    assert_eq!(mgr.entries.len(), 3);
    // 收藏最旧的一条后，再插入应保留它
    mgr.entries[2].fav = true;
    let before = mgr.entries[2].text.clone();
    mgr.push(
        Kind::Text,
        "new".into(),
        vec![],
        None,
        0,
        0,
        None,
        None,
        None,
    );
    assert_eq!(mgr.entries.len(), 3);
    assert!(mgr.entries.iter().any(|e| e.text == before));
}

// ── 历史持久化（追加一行 + 防抖 + 流式重写） ──

fn clipjsonl_test_dir(tag: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("curseen_clipjsonl_{}_{}", tag, std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn text_entry(id: u64, text: &str, ts: u64) -> ClipEntry {
    ClipEntry {
        id,
        kind: Kind::Text,
        text: text.into(),
        files: vec![],
        thumb: None,
        w: 0,
        h: 0,
        full: None,
        html: None,
        fav: false,
        ts,
        hash: id,
        missing: false,
    }
}

/// 追加行落在快照块尾部，载入端按 (ts,id) 降序还原 newest-first；同秒内后复制的在前。
#[test]
fn jsonl_append_lines_load_back_newest_first() {
    let d = clipjsonl_test_dir("append");
    let p = d.join("history.jsonl");
    // 上一会话的快照块（3 条，ts 乱序无所谓）
    write_jsonl_streaming(
        &p,
        &[
            text_entry(1, "old", 100),
            text_entry(2, "new", 200),
            text_entry(3, "mid", 150),
        ],
    )
    .unwrap();
    // 本会话的两条追加（落在文件尾部）+ 同秒一条
    append_jsonl_line(&p, &text_entry(4, "newest", 300)).unwrap();
    append_jsonl_line(&p, &text_entry(5, "same-second", 300)).unwrap();
    let (entries, next_id) = read_jsonl_sorted(&p);
    let ts_list: Vec<u64> = entries.iter().map(|e| e.ts).collect();
    assert_eq!(ts_list, vec![300, 300, 200, 150, 100], "降序还原");
    // 同秒两条：id 更大的 5 是后复制的，必须排在前面（旧实现按文件序会颠倒）。
    assert_eq!(entries[0].text, "same-second");
    assert_eq!(entries[1].text, "newest");
    assert_eq!(next_id, 6);
    let _ = std::fs::remove_dir_all(&d);
}

/// 流式重写往返：逐条 to_writer 的文件与旧版全表字符串写出的字节级等价，
/// 且行数不芜（一行一条）。
#[test]
fn jsonl_streaming_rewrite_roundtrip() {
    let d = clipjsonl_test_dir("stream");
    let p = d.join("history.jsonl.tmp");
    let entries: Vec<ClipEntry> = (1..=50)
        .map(|i| text_entry(i, &format!("t{i}"), 1000 - i))
        .collect();
    write_jsonl_streaming(&p, &entries).unwrap();
    let (back, next_id) = read_jsonl_sorted(&p);
    assert_eq!(back.len(), 50);
    assert_eq!(next_id, 51);
    assert_eq!(back[0].id, 1, "ts 最高（1000-1）在最前");
    assert_eq!(std::fs::read_to_string(&p).unwrap().lines().count(), 50);
    let _ = std::fs::remove_dir_all(&d);
}

/// push 走追加快路径；淘汰后记脏；面板无效（测试环境）→ 立即落盘，
/// 文件收敛到与内存一致（不再保留被淘汰的陈旧行）。
#[test]
fn push_appends_and_evicted_rewrite_converges_file() {
    let mut mgr = ClipboardMgr::new();
    let d = clipjsonl_test_dir("push");
    mgr.dir = d.clone();
    mgr.jsonl = d.join("history.jsonl");
    mgr.cfg.max_entries = 2;
    for i in 0..5 {
        mgr.push(
            Kind::Text,
            format!("t{i}"),
            vec![],
            None,
            0,
            0,
            None,
            None,
            None,
        );
    }
    assert_eq!(mgr.entries.len(), 2);
    assert!(!mgr.rewrite_pending, "面板无效路径应立即落盘并清脏标记");
    let (back, _) = read_jsonl_sorted(&mgr.jsonl);
    assert_eq!(back.len(), 2, "文件不应保留被淘汰的陈旧行");
    assert_eq!(back[0].text, "t4");
    let _ = std::fs::remove_dir_all(&d);
}

/// 防抖窗口：未到期不写、到期/强制才写；写完清脏标记。
#[test]
fn flush_rewrite_honors_due_window() {
    let mut mgr = ClipboardMgr::new();
    let d = clipjsonl_test_dir("flush");
    mgr.dir = d.clone();
    mgr.jsonl = d.join("history.jsonl");
    mgr.entries = vec![text_entry(1, "a", 10)];
    // 直接置脏（不经 note_rewrite —— 它在面板无效时会立即写）：未到期 → 不写。
    mgr.rewrite_pending = true;
    mgr.rewrite_due = Some(std::time::Instant::now() + std::time::Duration::from_secs(60));
    mgr.flush_rewrite(false);
    assert!(mgr.rewrite_pending);
    assert!(!mgr.jsonl.exists());
    // 强制（关板/窗销毁）→ 立即写。
    mgr.flush_rewrite(true);
    assert!(!mgr.rewrite_pending);
    let (back, _) = read_jsonl_sorted(&mgr.jsonl);
    assert_eq!(back.len(), 1);
    let _ = std::fs::remove_dir_all(&d);
}

/// ★ 缩略图缓存 LRU 上限（用户实测"拖滚动条一拉到底内存上涨"）：
/// 超过 [`THUMB_CACHE_CAP`] 条时挤掉最旧的；重新插入的 id 视为最新，不先被挤。
#[test]
fn thumb_cache_put_caps_and_evicts_oldest() {
    let mut mgr = ClipboardMgr::new();
    let shot = || Shot {
        w: 2,
        h: 2,
        bgra: vec![0u8; 16],
    };
    let cap = THUMB_CACHE_CAP as u64;
    for id in 1..=(cap + 5) {
        let s = shot();
        let icon = downscale_to_icon(&s, ICON_W);
        mgr.thumb_cache_put(id, s, icon);
    }
    assert_eq!(mgr.thumbs.len(), THUMB_CACHE_CAP, "超限必须挤旧");
    for id in 1..=5u64 {
        assert!(!mgr.thumbs.contains_key(&id), "最旧的 {id} 应被挤出");
    }
    for id in (cap + 1)..=(cap + 5) {
        assert!(mgr.thumbs.contains_key(&id), "最新插入的 {id} 应在场");
    }
    // 重新插入已有 id = 视为最新：再来一条，挤掉的应是次旧（7）而不是它（6）。
    {
        let s = shot();
        let icon = downscale_to_icon(&s, ICON_W);
        mgr.thumb_cache_put(6, s, icon);
    }
    {
        let s = shot();
        let icon = downscale_to_icon(&s, ICON_W);
        mgr.thumb_cache_put(cap + 6, s, icon);
    }
    // 图标表同步被挤：最旧的 1..=5 也不该在图标表里。
    for id in 1..=5u64 {
        assert!(!mgr.thumb_icons.contains_key(&id), "图标表同步挤出 {id}");
    }
    assert!(mgr.thumbs.contains_key(&6), "重新插入的 6 不该最先被挤");
    assert!(!mgr.thumbs.contains_key(&7), "被挤的应是次旧 7");
    assert_eq!(mgr.thumbs.len(), THUMB_CACHE_CAP, "总数恒为上限");
    assert_eq!(
        mgr.thumb_icons.len(),
        THUMB_CACHE_CAP,
        "图标表与缩略图表同步挤出（本用例到不了 512 的图标上限）"
    );
}

/// ★★ 图标缓存的 LRU 上限（揪出的绕行）：`CapMsg::Icon` 快路径
/// 回传原先直接 `thumb_icons.insert`，不进 `icons_order`、不受上限约束——万条
/// 历史滚一遍图标表无界。修复后所有图标写入都走 `icon_cache_put`，这里钉住上限。
#[test]
fn icon_cache_put_caps_the_icon_lru() {
    let mut mgr = ClipboardMgr::new();
    let shot = || Shot {
        w: 2,
        h: 2,
        bgra: vec![0u8; 16],
    };
    let cap = THUMB_ICON_CAP as u64;
    for id in 1..=(cap + 10) {
        mgr.icon_cache_put(id, shot());
    }
    assert_eq!(
        mgr.thumb_icons.len(),
        THUMB_ICON_CAP,
        "图标表被自己的上限封顶（修复：快路径不再绕过）"
    );
    assert!(!mgr.thumb_icons.contains_key(&1), "最旧的被挤出");
    assert!(mgr.thumb_icons.contains_key(&(cap + 10)), "最新在表");
}

/// ★★ 悬停预览的按需补解：图标落盘后列表行只有
/// 24px 图标、720px 不在内存 —— 悬停这些行时 `show_preview_for` 必须投解码任务
/// （修复前 = 预览窗永远空壳，早期里这些行会解 720px）。钉住发送端：预览无图
/// + thumb 文件在盘 → in_flight 挂上（任务已投）；盘上无文件则不投（免无谓往返）。
#[test]
fn hovering_a_row_without_720px_requests_a_decode() {
    let mut mgr = ClipboardMgr::new();
    let rel = "temp/clipboard/thumbs/hover_probe.png";
    let abs = crate::core::paths::from_app_relative(rel);
    std::fs::create_dir_all(abs.parent().unwrap()).unwrap();
    std::fs::write(&abs, b"png").unwrap();
    mgr.entries.push(ClipEntry {
        id: 7,
        kind: Kind::Image,
        text: String::new(),
        files: vec![],
        thumb: Some(rel.into()),
        w: 100,
        h: 80,
        full: None,
        html: None,
        fav: false,
        ts: 1,
        hash: 42,
        missing: false,
    });
    mgr.show_preview_for(0);
    assert!(
        mgr.in_flight.contains(&7),
        "悬停无 720px 的行必须投解码任务（回归锁）"
    );
    // thumb 不在盘（is_file 门不过）→ 不投。
    let mut mgr2 = ClipboardMgr::new();
    mgr2.entries.push(ClipEntry {
        id: 8,
        kind: Kind::Image,
        text: String::new(),
        files: vec![],
        thumb: Some("temp/clipboard/thumbs/no_such_file_hover.png".into()),
        w: 100,
        h: 80,
        full: None,
        html: None,
        fav: false,
        ts: 2,
        hash: 43,
        missing: false,
    });
    mgr2.show_preview_for(0);
    assert!(!mgr2.in_flight.contains(&8), "盘上无缩略图文件不该投任务");
    // 清理：测试在程序相对目录留的探针文件（二轮提醒）。
    let _ = std::fs::remove_file(&abs);
}

/// ★ 图标预缩（性能）：双边适配 ≤24、盒式均值对纯色块的结果精确等于源色。
#[test]
fn downscale_to_icon_fits_both_sides_and_averages() {
    // 800×100 的横条 → 24×3（双边适配，不是按宽算出 24×30 那种爆高）。
    let mut bgra = vec![0u8; 800 * 100 * 4];
    for p in bgra.chunks_exact_mut(4) {
        p.copy_from_slice(&[10, 20, 30, 255]);
    }
    let icon = downscale_to_icon(
        &Shot {
            w: 800,
            h: 100,
            bgra,
        },
        24,
    );
    assert_eq!(icon.w, 24);
    assert_eq!(icon.h, 3);
    for p in icon.bgra.chunks_exact(4) {
        assert_eq!(&p[0..3], &[10, 20, 30], "纯色块盒式均值必须保色");
    }
    // 竖图也不爆高。
    let icon2 = downscale_to_icon(
        &Shot {
            w: 100,
            h: 800,
            bgra: vec![0; 100 * 800 * 4],
        },
        24,
    );
    assert!(icon2.w <= 24 && icon2.h <= 24);
    // 已小于上限：原样返回。
    let icon3 = downscale_to_icon(
        &Shot {
            w: 16,
            h: 16,
            bgra: vec![1; 16 * 16 * 4],
        },
        24,
    );
    assert_eq!((icon3.w, icon3.h), (16, 16));
}

#[test]
fn dedup_floats_and_updates_ts() {
    let mut mgr = ClipboardMgr::new();
    mgr.cfg.max_entries = 10;
    mgr.push(
        Kind::Text,
        "dup".into(),
        vec![],
        None,
        0,
        0,
        None,
        None,
        None,
    );
    let first_id = mgr.entries[0].id;
    mgr.push(
        Kind::Text,
        "dup".into(),
        vec![],
        None,
        0,
        0,
        None,
        None,
        None,
    );
    // 不新增，仍 1 条，且位置在最前、id 不变
    assert_eq!(mgr.entries.len(), 1);
    assert_eq!(mgr.entries[0].id, first_id);
}

#[test]
fn once_lock_is_send_friendly() {
    // 静态入口可被多次调用而不 panic（幂等）。
    ensure_started();
}

#[test]
fn time_format_matches_known_timestamps() {
    // 00:00:00 UTC = 1_790_208_000（= 1_767_225_600 + 266 天）。
    assert_eq!(fmt_time_hm(1_790_208_000), "09-24 00:00");
    assert_eq!(
        fmt_time_hm(1_790_208_000 + 12 * 3600 + 34 * 60),
        "09-24 12:34"
    );
    // 纪元起点
    assert_eq!(fmt_time_hm(0), "01-01 00:00");
}

#[test]
fn human_bytes_buckets() {
    assert_eq!(human_bytes(0), "0 B");
    assert_eq!(human_bytes(1023), "1023 B");
    assert_eq!(human_bytes(20 * 1024), "20 KB");
    assert_eq!(human_bytes(5 * 1024 * 1024), "5.0 MB");
}

#[test]
fn panel_state_parses_and_falls_back() {
    assert_eq!(
        parse_panel_state(r#"{"x":100,"y":-5,"pinned":true}"#),
        (Some((100, -5)), true)
    );
    assert_eq!(parse_panel_state("garbage"), (None, false));
    assert_eq!(parse_panel_state("{}"), (None, false));
}

/// 本文件**生产代码**文本（`#[cfg(test)]` 之前那一段）——结构性门禁用。
/// 同款先例见 `ui::pages::other::tests::production_src`。
fn production_src() -> &'static str {
    // 拆分后生产文本散在四个文件：拼接后交给各结构门禁。
    // mod.rs 里唯一残留的测试痕迹是 `#[cfg(test)] mod tests;` 声明行，
    // 从它切一刀排除；子文件全部是生产代码。
    let all = concat!(
        include_str!("mod.rs"),
        include_str!("api.rs"),
        include_str!("mgr.rs"),
        include_str!("panel.rs"),
    );
    let cut = all.find("#[cfg(test)]\nmod tests;").unwrap_or(all.len());
    &all[..cut]
}

#[test]
fn text16_never_carries_the_nul_terminator() {
    // ★ DrawTextW 拿切片长度当字数：`wide()` 的结尾 NUL 会被当字符画出来（豆腐块），
    // 顶栏四个按钮 + 垃圾桶右侧那个长方形就是它（用户报）。
    assert_eq!(wide("✕"), vec![0x2715, 0]);
    assert_eq!(text16("✕"), vec![0x2715]);
    assert_eq!(text16(""), Vec::<u16>::new());
    // 非 BMP 字形（📌 🗑 🔍）是代理对：长度必须正好 2，多一位就多一个方块。
    assert_eq!(text16("\u{1F4CC}").len(), 2);
    assert_eq!(text16("\u{1F5D1}").len(), 2);
}

#[test]
fn tabs_follow_the_user_order() {
    let labels: Vec<&str> = TABS.iter().map(|(l, _)| *l).collect();
    assert_eq!(labels, vec!["全部", "文本", "链接", "图片", "文件", "★"]);
    assert!(TABS[0].1 == TabKind::All, "第一个页签必须是「全部」");
    assert!(TABS[5].1 == TabKind::Fav, "最后一个页签必须是「★收藏」");
}

#[test]
fn content_line_is_the_second_and_last_line() {
    let t = entry(Kind::Text, "第一行\n第二行", &[], 0, 0, 1);
    assert_eq!(content_line(&t), "第一行");
    let l = entry(Kind::Link, "https://x.com/a", &[], 0, 0, 2);
    assert_eq!(content_line(&l), "https://x.com/a");
    let one = entry(Kind::File, "", &[r"C:\dir\a.txt"], 0, 0, 3);
    assert_eq!(content_line(&one), "a.txt");
    let many = entry(Kind::File, "", &[r"C:\dir\a.txt", r"D:\b\bb.doc"], 0, 0, 4);
    assert_eq!(content_line(&many), "a.txt 等 2 项");
    let img = entry(Kind::Image, "", &[], 1920, 1080, 5);
    assert_eq!(content_line(&img), "图片");
    // ★ 用户点名：第三行（"N 字符"）不要。
    assert!(!content_line(&t).contains("字符"));
}

#[test]
fn meta_line_labels_kind_without_repeating_line_two() {
    let t = entry(Kind::Text, "hello", &[], 0, 0, 1);
    assert!(meta_line(&t).ends_with(" · 5 B"), "{}", meta_line(&t));
    let f = entry(Kind::File, "", &[r"C:\a\b.txt"], 0, 0, 2);
    assert!(meta_line(&f).ends_with(" · 文件"), "{}", meta_line(&f));
    let img = entry(Kind::Image, "", &[], 800, 600, 3);
    assert!(
        meta_line(&img).ends_with(" · 800×600"),
        "{}",
        meta_line(&img)
    );
    // ★ 两行不许说同一件事：尺寸归第一行，第二行只报类型。
    assert_ne!(meta_line(&img), content_line(&img));
}

#[test]
fn file_name_of_splits_on_both_separators() {
    assert_eq!(file_name_of(r"C:\a\b\file.txt"), "file.txt");
    assert_eq!(file_name_of("/mnt/x/file.txt"), "file.txt");
    assert_eq!(file_name_of("plain.txt"), "plain.txt");
    // 中文路径：按字节找分隔符，绝不能切在多字节字符中间。
    assert_eq!(file_name_of("C:\\目录\\文件.txt"), "文件.txt");
}

#[test]
fn scroll_thumb_maps_scroll_onto_the_track() {
    let t = scroll_track();
    let track_h = t.bottom - t.top;
    // 不满一屏 → 铺满整条（视觉上"没什么可滚的"）
    assert_eq!(scroll_thumb(5, 11, 0), (t.top, track_h));
    // 滚到顶 / 滚到底：滑块贴住轨道两端
    let (y0, h0) = scroll_thumb(100, 11, 0);
    let (y1, h1) = scroll_thumb(100, 11, 89);
    assert_eq!(y0, t.top);
    assert_eq!(y1 + h1, t.bottom);
    assert!(h0 >= 16 && h0 < track_h, "滑块要有最小高度且不撑满：h={h0}");
    // 越界夹取：不许滑出轨道
    let (y2, h2) = scroll_thumb(100, 11, 9999);
    assert!(y2 + h2 <= t.bottom);
}

#[test]
fn layout_shares_one_gap_and_rows_fit_the_panel() {
    // 顶栏 → 页签 → 列表首尾相接，间隔全是同一个 GAP。
    assert_eq!(TAB_Y, TOP_B + GAP);
    assert_eq!(LIST_TOP, TAB_Y + TAB_H + GAP);
    assert_eq!(ROW_H, ITEM_H - GAP);
    let rows = visible_rows();
    assert!(rows >= 8, "一屏至少 8 行，实际 {rows}");
    assert!(LIST_TOP + rows * ITEM_H <= PANEL_H - GAP);
    // 列表给滚动条让出那一列
    assert!(list_right() < PANEL_W - GAP);
    assert_eq!(scroll_track().right, PANEL_W - GAP);
}

#[test]
fn two_line_card_and_no_tofu_glyphs_are_locked_in() {
    let p = production_src();
    // 旧版 `summary()` 返回 ("…", format!("{} 字符", n))，被画成第三行。
    // 只钉这个**拼串**——"字符"两个字在注释里到处都有，整词卡会误伤自己的注释。
    assert!(
        !p.contains("{} 字符"),
        "记录卡片只有两行：不得再拼「N 字符」当第三行"
    );
    assert!(!p.contains("fn summary("), "三行摘要函数必须移除");
    assert!(!p.contains("kind_letter"), "T/F/I/L 字母块图标必须移除");
    assert!(
        !p.contains("&mut wide("),
        "DrawTextW 一律走 text16()：wide() 的结尾 NUL 会被画成豆腐块"
    );
}

/// 把 [`draw_kind_icon`] 画进**内存位图**再读回像素——真像素判据，不是"看代码像"。
/// 返回 `ICON_W × ICON_W` 的布尔矩阵（`true` = 这一格有墨）。
fn icon_ink(kind: Kind, folder: bool) -> Vec<Vec<bool>> {
    unsafe {
        // ★ 拿屏幕 DC 当基准：`CreateCompatibleDC(None)` 出来的是 1bpp 单色 DC，
        // 位图也跟着变单色，读回的像素没法当判据。
        let screen = GetDC(None);
        let dc = CreateCompatibleDC(Some(screen));
        let bmp = CreateCompatibleBitmap(screen, ICON_W, ICON_W);
        let _ = ReleaseDC(None, screen);
        let old_bmp = SelectObject(dc, HGDIOBJ(bmp.0));
        // 白底：墨色画纯黑，判据就是"非白即墨"。
        let white = CreateSolidBrush(RGB(255, 255, 255));
        let whole = RECT {
            left: 0,
            top: 0,
            right: ICON_W,
            bottom: ICON_W,
        };
        FillRect(dc, &whole, white);
        let _ = DeleteObject(HGDIOBJ(white.0));
        draw_kind_icon(dc, 0, 0, kind, folder, RGB(0, 0, 0), RGB(255, 255, 255));

        // 读回 32bpp；`biHeight` 取负 = 自上而下（省掉一次倒序翻转）。
        let mut bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: ICON_W,
                biHeight: -ICON_W,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut buf = vec![0u32; (ICON_W * ICON_W) as usize];
        let n = GetDIBits(
            dc,
            bmp,
            0,
            ICON_W as u32,
            Some(buf.as_mut_ptr() as *mut core::ffi::c_void),
            &mut bmi,
            DIB_RGB_COLORS,
        );
        SelectObject(dc, old_bmp);
        let _ = DeleteObject(HGDIOBJ(bmp.0));
        let _ = DeleteDC(dc);
        assert_eq!(n, ICON_W, "GetDIBits 应读回 {ICON_W} 行");
        // ★ 32bpp DIB 每像素是 B,G,R,**保留字节**（保留字节恒为 0），所以白点是
        // `0x00FF_FFFF` 而不是 `0xFFFF_FFFF`——按四字节整体比会把整幅图都判成有墨。
        (0..ICON_W)
            .map(|y| {
                (0..ICON_W)
                    .map(|x| buf[(y * ICON_W + x) as usize] & 0x00FF_FFFF != 0x00FF_FFFF)
                    .collect()
            })
            .collect()
    }
}

#[test]
fn link_icon_is_a_globe_not_a_chain() {
    // ★ 用户第 4 点："链接类图标太丑陋"。旧版是"两个环 + 中间一横"的链环，24px 下
    // 两个小环挤成一团；换成地球仪（外圈 + 赤道 + 子午线）后，判据就是：
    // ① 正中那一横没了（链环的心脏就是那一横）；② 上下极点有墨（链环到不了）。
    let g = icon_ink(Kind::Link, false);
    let row_ink = |y: usize| g[y].iter().filter(|&&b| b).count();
    // ★ 判据取"这一行里**最长的一段连续墨**"：地球仪在中行要穿过 6 条边（外圈左右
    // + 赤道左右 + 子午线左右），总墨数天然就有 8 格上下，但每一段都只有 1~2px。
    // 旧链环恰恰相反——它用 `fill_rect(x+4,y+11,x+20,y+13)` 铺了一条**不断开**的
    // 横杠。所以看最长连续段，而不是总格数。
    let longest_run = |y: usize| {
        let (mut best, mut cur) = (0usize, 0usize);
        for &b in &g[y] {
            if b {
                cur += 1;
                best = best.max(cur);
            } else {
                cur = 0;
            }
        }
        best
    };
    // ★ 只卡**正中那一行**（y=12）：赤道椭圆的上/下缘（y=11 / y=13）本来就是两条
    // 近水平的弧，出现长连续墨是地球仪该有的样子；而 y=12 是赤道的左右极点，
    // 只剩几个点——旧链环正是在这一行铺了一条不断开的横杠。
    assert!(
        longest_run(12) <= 3,
        "链接图标正中不该还有一整条横杠：最长连续 {} 格",
        longest_run(12)
    );
    // ② 子午线上下贯通（y+3 .. y+21）：旧链环的墨只落在 7..18，顶底两行是空的。
    assert!(row_ink(4) > 0, "地球仪顶极要有墨（旧链环到不了 y=4）");
    assert!(row_ink(20) > 0, "地球仪底极要有墨（旧链环到不了 y=20）");
    // ③ 左右极点（赤道两端与外圈相切）
    assert!(g[12][3] || g[12][4], "赤道左端要有墨");
    assert!(g[12][19] || g[12][20], "赤道右端要有墨");
}

#[test]
fn top_btn_at_hits_the_three_buttons_and_only_them() {
    // 自右往左：0=关闭 1=收起 2=置顶
    let y = TOP_Y + TOP_H / 2;
    assert_eq!(top_btn_at(PANEL_W - GAP - 1, y), Some(0));
    assert_eq!(top_btn_at(PANEL_W - GAP - BTN_W - 1, y), Some(1));
    // x=right-i*BTN_W 是第 i 颗按钮的左缘（半开区间里仍属于 i）。
    assert_eq!(
        top_btn_at(PANEL_W - GAP - BTN_W, y),
        Some(0),
        "关闭左缘 1px"
    );
    assert_eq!(
        top_btn_at(PANEL_W - GAP - BTN_W * 2, y),
        Some(1),
        "收起左缘 1px"
    );
    assert_eq!(
        top_btn_at(PANEL_W - GAP - BTN_W * 3, y),
        Some(2),
        "置顶左缘 1px"
    );
    // 三颗按钮左侧（搜索框 / 计数区）与上下越界 → 都不算按钮
    assert_eq!(top_btn_at(PANEL_W - GAP - BTN_W * 3 - 1, y), None);
    assert_eq!(top_btn_at(PANEL_W - GAP - 1, TOP_Y - 1), None);
    assert_eq!(top_btn_at(PANEL_W - GAP - 1, TOP_B + 1), None);
}

#[test]
fn count_text_shows_total_and_filtered() {
    // 没筛选（命中 == 总数）→ 只报总数
    assert_eq!(count_text(128, 128), "128 条");
    assert_eq!(count_text(0, 0), "0 条");
    // ★ 用户第 7 点：正在筛选时也要看得到总数，所以是"命中 / 总数"。
    assert_eq!(count_text(128, 3), "3 / 128");
    assert_eq!(count_text(128, 0), "0 / 128");
}

#[test]
fn long_counts_are_compacted_so_they_stay_short() {
    // ★ 用户第 2 点："假如以后有 123454 条记录，能装得下吗"。
    // 计数区宽度是固定的 → 数字本身必须有上界：过万收「万」，百万往上封顶。
    assert_eq!(compact_num(9_999), "9999");
    assert_eq!(compact_num(10_000), "1万");
    assert_eq!(compact_num(123_454), "12万");
    assert_eq!(compact_num(999_999), "99万");
    assert_eq!(compact_num(1_000_000), "99万+");
    assert_eq!(compact_num(usize::MAX), "99万+");
    // 组合起来也一样有界
    assert_eq!(count_text(123_454, 123_454), "12万 条");
    assert_eq!(count_text(123_454, 137), "137 / 12万");
    assert_eq!(count_text(usize::MAX, 7), "7 / 99万+");
}

/// 用 `DT_CALCRECT` **实量**一段文本在指定字号下的像素宽度（真度量，不是估的）。
fn text_w(px: i32, s: &str) -> i32 {
    unsafe {
        // 同 [`icon_ink`]：必须以屏幕 DC 为基准，否则拿到 1bpp 单色 DC。
        let screen = GetDC(None);
        let dc = CreateCompatibleDC(Some(screen));
        let _ = ReleaseDC(None, screen);
        let f = make_ui_font(px);
        let old = SelectObject(dc, HGDIOBJ(f.0));
        let mut buf = text16(s);
        let mut r = RECT::default();
        let _ = DrawTextW(dc, &mut buf, &mut r, DT_CALCRECT | DT_SINGLELINE);
        SelectObject(dc, old);
        let _ = DeleteObject(HGDIOBJ(f.0));
        let _ = DeleteDC(dc);
        r.right - r.left
    }
}

/// ★ 告知条**借用**计数那条槽位（见 [`warn_bytes_text`]），所以它同样受那条宽度的约束。
/// 溢出会把字画到三颗按钮上去，而这里并没有 `DT_END_ELLIPSIS` 之外的兜底。
#[test]
fn warn_text_fits_the_count_slot_it_borrows() {
    let slot = count_rect().right - count_rect().left;
    for bytes in [
        IMG_DIR_WARN_BYTES,
        IMG_DIR_WARN_BYTES + 512 * 1024 * 1024,
        10 * 1024 * 1024 * 1024,
        99 * 1024 * 1024 * 1024,
    ] {
        let s = warn_bytes_text(bytes);
        let w = text_w(14, &s);
        assert!(
            w <= slot,
            "告知条「{s}」在 14px 下宽 {w}px，超出借用来的计数区宽度 {slot}px"
        );
    }
}

#[test]
fn warn_bytes_text_speaks_in_the_users_own_unit() {
    // 用户口径是"到 5G 的时候就提示"，所以满 GB 就说 GB。整数即可——告知看的是量级，
    // 而每位小数都要多占约 7px（见上面那条宽度门禁）。
    assert_eq!(warn_bytes_text(IMG_DIR_WARN_BYTES), "已占 5 GB");
    assert_eq!(warn_bytes_text(10 * 1024 * 1024 * 1024), "已占 10 GB");
    // 没到 GB 就退回 MB（告知线之下本来也不会显示，这里是纯函数自己的完备性）。
    assert_eq!(warn_bytes_text(700 * 1024 * 1024), "已占 700 MB");
}

/// ★ 源文件失效告知同样借用计数槽位，宽度必须实量放下（同上条门禁的理由）。
#[test]
fn notice_text_fits_the_count_slot() {
    let slot = count_rect().right - count_rect().left;
    let s = notice_text(&TopNotice::SrcMissing);
    let w = text_w(14, &s);
    assert!(
        w <= slot,
        "告知条「{s}」在 14px 下宽 {w}px，超出借用来的计数区宽度 {slot}px"
    );
}

/// ★ 判"全部失效"才标行：一批里还有一条能落，粘贴照常（只写存活的）。
#[test]
fn files_all_missing_requires_every_path_gone() {
    // 全是不存在的路径 → 失效
    let gone = std::env::temp_dir()
        .join(format!("curseen_no_such_{}", std::process::id()))
        .to_string_lossy()
        .to_string();
    assert!(files_all_missing(std::slice::from_ref(&gone)));
    assert!(files_all_missing(&[gone.clone(), gone]));
    // 空列表不算失效（没有引用就没有"失效"可言）
    assert!(!files_all_missing(&[]));
    // 一条还在 → 不算失效
    let dir = std::env::temp_dir().join(format!("curseen_miss_{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let alive = dir.join("a.txt");
    let _ = std::fs::write(&alive, b"x");
    assert!(!files_all_missing(&[
        alive.to_string_lossy().to_string(),
        format!("{}.gone", alive.to_string_lossy())
    ]));
    let _ = std::fs::remove_dir_all(&dir);
}

/// ★ `missing` 是运行态：**绝不落盘**。U 盘插回来它就得自己翻假，
/// 序列化把它钉死等于把暂时状态写成永久判决。
#[test]
fn missing_flag_is_runtime_only_never_persisted() {
    let mut e = entry(Kind::File, "", &["C:\\\\no\\\\such\\\\a.txt"], 0, 0, 1);
    e.missing = true;
    let json = serde_json::to_string(&e).expect("应可序列化");
    assert!(!json.contains("missing"), "missing 不该进 JSON：{json}");
    let back: ClipEntry = serde_json::from_str(&json).expect("应可反序列化");
    assert!(!back.missing);
}

/// ★ 捕获重试状态机：只有「有格式却没读到」（别的监听程序握着剪贴板）才重试，
/// 至多 [`CAP_RETRY_MAX`] 次后放弃；成功或剪贴板上没内容一律归零不再定时。
#[test]
fn capture_retry_only_for_unread_wanted_content() {
    assert_eq!(retry_decision(true, true, 0), (0, false));
    assert_eq!(retry_decision(true, false, 5), (0, false));
    assert_eq!(retry_decision(false, false, 0), (0, false));
    assert_eq!(retry_decision(false, true, 0), (1, true));
    assert_eq!(retry_decision(false, true, 1), (2, true));
    assert_eq!(retry_decision(false, true, CAP_RETRY_MAX), (0, false));
    assert_eq!(retry_decision(false, true, 9), (0, false));
}

/// ★ 源程序 opt-out 判据：任一标记格式在剪贴板上即请求不收录；注册失败留下的
/// 0 号 id 必须被跳过（0 落在标准格式域，拿去问会误命中）。
#[test]
fn optout_marker_skips_capture_and_zero_ids_are_ignored() {
    let hit = |f: u32| f == 7;
    assert!(optout_requested(&[7, 0], &hit));
    assert!(optout_requested(&[0, 7], &hit));
    assert!(!optout_requested(&[0, 0], &hit), "全 0（注册失败）不得命中");
    assert!(!optout_requested(&[3, 4], &hit), "标记不在场不得命中");
    assert!(
        !optout_requested(&[0, 0], &|f: u32| f == 0),
        "0 号 id 即便\"存在\"也不算"
    );
}

/// ★ 源文件失效时第一行直接说原因，第二行只换色不加字（行高布局一概不动）。
#[test]
fn meta_line_says_why_when_source_is_gone() {
    let mut f = entry(Kind::File, "", &["C:\\no\\such.txt"], 0, 0, 1);
    assert!(meta_line(&f).ends_with(" · 文件"), "{}", meta_line(&f));
    f.missing = true;
    assert!(meta_line(&f).contains("源文件已不在"), "{}", meta_line(&f));
}

/// ★ 钉住 `clear` 的保留判据不再从文件名倒推条目 id。
///
/// 缩略图与原件都按**内容哈希**命名（十六进制），`file_stem().parse::<u64>()` 对含
/// `a–f` 的名字恒失败 ⇒ 旧实现据此判"不保留"，把收藏条目的图也一并删了。这个错
/// 安静得可怕：注释写着"收藏原样保留"，代码做的是相反的事，只有真去清空才会发现。
#[test]
fn clear_keeps_files_by_name_not_by_guessing_the_id() {
    let src = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/src/platform/clipboard_history/mgr.rs"
    ))
    .expect("源码应可读");
    // `texts/` 旧版从未被清理，新增的 `images/` 会重蹈同一处泄漏。
    let clear_body = src
        .split("fn clear(&mut self)")
        .nth(1)
        .and_then(|s| s.split("\n    fn ").next())
        .expect("应找得到 `clear` 的函数体");
    // ★ 只判**代码**：上面那段注释里引述了这个历史判据，`contains` 粗判会被自己
    // 的注释误伤。本条要锁的是"倒推 id 的代码不得回来"，不是"不许提这段历史"。
    let clear_code: String = clear_body
        .lines()
        .filter(|l| !l.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        !clear_code.contains("parse::<u64>()"),
        "clear 不该再从文件名倒推条目 id：哈希名含 a–f 时该 parse 恒失败，\
             会把收藏条目的图也删掉"
    );
    // 两个目录必须一起理：`texts/` 旧版从未被清理，新增的 `images/` 会重蹈同一处泄漏。
    assert!(
        clear_body.contains("self.images_dir"),
        "清空必须一并理 images/"
    );
    assert!(
        clear_body.contains("self.texts_dir"),
        "清空必须一并理 texts/"
    );
}

#[test]
fn count_fits_its_slot_even_when_the_number_gets_long() {
    // ★ 用户第 2 点的硬判据：**真去量**每条计数在 14px 字号下的像素宽度，
    // 必须塞得进"搜索框右边界 → 三颗按钮"那一条，否则又会去挤按钮边框。
    let slot = count_rect().right - count_rect().left;
    for (total, shown) in [
        (0usize, 0usize),
        (500, 500),
        (2_000, 2_000),
        (2_000, 1_377),
        (9_999, 9_998),
        (123_454, 123_454),
        (123_454, 12_345),
        (999_999, 999_998),
        (usize::MAX, usize::MAX),
        (usize::MAX, 1),
    ] {
        let s = count_text(total, shown);
        // 实测参考（14px 字号，计数区 94px）：最宽的是「9998 / 9999」= 78px，
        // 余量 16px；「12万条」= 48px、「99万 / 99万」= 74px。
        let w = text_w(14, &s);
        assert!(
            w <= slot,
            "计数「{s}」宽 {w}px 超出计数区 {slot}px（会挤到按钮上）"
        );
    }
}

/// 排版常量关系护栏：搜索框固定宽、计数区占满剩余、余量下限等——
/// 断言对象多为 const 间关系，clippy 的 assertions_on_constants 在此属误报，整测豁免。
#[test]
#[allow(clippy::assertions_on_constants)]
fn search_box_is_fixed_and_the_count_owns_the_rest() {
    // ★★ 用户第 2 点定案的排版：搜索框**固定** `EDIT_W`，剩下整条全归计数。
    assert_eq!(edit_right() - edit_left(), EDIT_W);
    assert_eq!(count_rect().left, edit_right());
    assert_eq!(count_rect().right, PANEL_W - GAP - BTN_W * 3);
    // 计数区得有足够余量放得下最长的计数（具体数值由上面的实测判据兜底）。
    assert!(count_rect().right - count_rect().left >= 60, "计数区太窄了");
    // 搜索框也不能被挤到没法输入。
    assert!(EDIT_W >= 80, "搜索框还得留得下输入：{EDIT_W}");
    // ★ 计数**水平居中**：源码里必须是 DT_CENTER（旧版 DT_RIGHT 就是被用户
    // 点名"贴着按钮边框"的元凶）。
    let p = production_src();
    assert!(
        p.contains("DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS"),
        "计数必须水平居中（DT_CENTER）"
    );
    // ★ 用户第 3 点：顶栏内部**零内边距**——按钮与搜索框都跟顶栏同高，于是"顶栏
    // 上下那一圈"只剩外面那个 GAP，跟条目之间的间隔一模一样。
    assert_eq!(SEARCH_BOX_H, TOP_H);
    assert_eq!(TOP_Y, GAP);
}

#[test]
fn search_text_is_pushed_to_the_vertical_center() {
    // ★ 用户第 3 点："搜索输入框文本不是垂直居中（Windows 固有缺陷）"。
    // 判据是格式化矩形的上下留白：顶/底各 `(28 - line_h)/2`，整行再 **下移 1px**
    // 补偿 ascent>descent（`EDIT_VCENTER_NUDGE`）。
    let w = EDIT_W;
    let line_h = 21; // Segoe UI 16px 的 tmHeight
    let r = edit_format_rect(w, line_h);
    let top_pad = r.top;
    let bottom_pad = SEARCH_BOX_H - r.bottom;
    assert_eq!(r.bottom - r.top, line_h, "格式化矩形正好一行高");
    assert!(
        (top_pad - bottom_pad).abs() <= 2,
        "上下留白必须差不多：top={top_pad} bottom={bottom_pad}"
    );
    assert_eq!(top_pad, (SEARCH_BOX_H - line_h) / 2 + EDIT_VCENTER_NUDGE);
    // 左右内边距（不然光标顶着框边）
    assert_eq!(r.left, EDIT_PAD_X);
    assert_eq!(r.right, w - EDIT_PAD_X);
    // ★★ `EM_SETRECT` 只对**多行** EDIT 生效（单行控件直接忽略它），所以搜索框
    // 必须建的是多行 EDIT，且不能带 `ES_WANTRETURN`（回车要留给粘贴）。
    let p = production_src();
    assert!(
        p.contains("ES_MULTILINE as u32 | ES_AUTOHSCROLL as u32"),
        "搜索框必须是多行 EDIT，否则 EM_SETRECT 无效"
    );
    // ★ 只卡**样式表达式**里那一项：`ES_WANTRETURN` 这串字在注释里也有（就是上面
    // 那段解释），整词匹配会变成假红。
    assert!(
        !p.contains("| ES_WANTRETURN as u32"),
        "回车不能被 EDIT 吃掉（ES_WANTRETURN 会让多行 EDIT 吞掉回车）"
    );
    assert!(p.contains("EM_SETRECT"), "必须发 EM_SETRECT 摁住文本行");
}

#[test]
fn panel_has_a_one_pixel_border() {
    // ★ 用户第 5 点："是否需要更好的边框线？或者来个 1px 纯黑边框线？"
    // 定案：1px，但用**深灰** `C_BORDER` 而不是纯黑——面板底是 240 的浅灰，纯黑
    // 太跳，也跟内部那条 `C_LINE` 抢戏；深灰比内线更深一档，层级是"外框 > 内线"。
    let lum = |c: (u8, u8, u8)| 0.299 * c.0 as f32 + 0.587 * c.1 as f32 + 0.114 * c.2 as f32;
    assert!(
        lum(C_BORDER) < lum(C_LINE) - 30.0,
        "外框必须比内部分隔线更深：{C_BORDER:?} vs {C_LINE:?}"
    );
    assert!(lum(C_BORDER) > 60.0, "外框不用纯黑：{C_BORDER:?}");
    // 画在最前面（列表段会收裁剪区，收完再画就只剩列表那一块）。
    let p = production_src();
    assert!(
        p.contains("FrameRect(hdc, &bg, self.border_brush)"),
        "必须有外框"
    );
}

#[test]
fn light_theme_is_locked_in() {
    // ★ 用户第 5 点："背景要浅灰色，文字和标题栏图标颜色等要偏暗色"。
    // 判据用**亮度**而不是具体色号——以后微调色号不至于把门禁撞倒。
    let lum = |c: (u8, u8, u8)| 0.299 * c.0 as f32 + 0.587 * c.1 as f32 + 0.114 * c.2 as f32;
    assert!(lum(C_BG) > 200.0, "面板底必须是浅灰：{C_BG:?}");
    assert!(lum(C_TEXT) < 90.0, "正文必须偏暗：{C_TEXT:?}");
    assert!(lum(C_TEXT_DIM) < 160.0, "次要说明也偏暗：{C_TEXT_DIM:?}");
    assert!(lum(C_ICON) < 140.0, "顶栏图标偏暗：{C_ICON:?}");
    // 四档必须拉得开：旧版 hover 与 bg 只差 13/255，用户直接报"没有 hover 变色"。
    assert!((lum(C_BG) - lum(C_ROW)).abs() > 3.0, "底色与行底太接近");
    assert!((lum(C_ROW) - lum(C_HOVER)).abs() > 8.0, "悬停看不出来");
    assert!((lum(C_HOVER) - lum(C_SEL)).abs() > 8.0, "选中看不出来");
    // 悬停底纹现算（不写死色号）：既要看得出来，又不能压成一坨黑。
    // 旧版 hover 与 bg 只差 13/255，用户直接报"没有 hover 变色"。
    let drop = lum(C_BG) - lum(mix(C_BG, C_TEXT, BTN_HOVER_MIX));
    assert!(drop > 12.0 && drop < 60.0, "悬停底纹压得不对：drop={drop}");
}

#[test]
fn flicker_guards_are_locked_in() {
    // ★ 用户第 1 点："鼠标在界面移动经常闪烁"。根因是三件事叠在一起，逐条钉死。
    let p = production_src();
    // ① 吞掉 WM_ERASEBKGND："先擦白再重画"中间那几毫秒，屏幕上就是一闪。
    assert!(p.contains("WM_ERASEBKGND =>"), "必须吞掉 WM_ERASEBKGND");
    // ② 双缓冲：内存里拼完一帧再整块贴上去，不在窗口 DC 上逐趟画。
    assert!(p.contains("CreateCompatibleDC(Some(hdc))"), "必须有内存 DC");
    assert!(p.contains("BitBlt("), "必须一次性 BitBlt 上屏");
    // ③ 不再带 CS_HREDRAW|CS_VREDRAW（尺寸一变就白付一次全客户区重画）。
    assert!(
        !p.contains("style: CS_HREDRAW"),
        "CS_HREDRAW|CS_VREDRAW 会强制整客户区重画，收起/展开时会闪"
    );
    // ④ hover 只脏列表、按钮只脏顶栏，别把整窗（含原生 EDIT）一起拖下水。
    assert!(p.contains("fn invalidate_list("), "hover 变化只重画列表");
    assert!(p.contains("fn invalidate_top("), "按钮悬停只重画顶栏");
}

#[test]
fn panel_is_narrower_now() {
    // ★ 用户第 6 点："面板宽度太宽，改小一点"（520 → 430）；
    // 第 4 点："再少一点点，300 差不多"（430 → **300**）。
    // 两侧都是常量 → 放 `const` 块里，编译期就钉死（顺便避开 clippy 的
    // `assertions_on_constants`：运行期再判毫无意义）。
    const {
        assert!(PANEL_W <= 320, "面板宽度应已收窄（旧版 520 → 430 → 300）");
    }
    // 高度按"10 行 + 四边 GAP"倒推，底部不留半行的空档。
    assert_eq!(PANEL_H, LIST_TOP + GAP + 10 * ITEM_H);
    assert_eq!(visible_rows(), 10);
}

/// 置顶按钮那颗**向上箭头**：必须抗锯齿、必须朝上、四角必须干净。
///
/// 这条锁的是用户"向上的箭头全是锯齿"这条反馈——换成图钉字形（📌）被明确否掉，
/// 换成 GDI `Polygon` 又回到零抗锯齿，所以只能用超采样掩码；掩码一旦被改坏
/// （比如三角头写反变成朝下、或退化成二值硬边），这里立刻红。
#[test]
fn up_arrow_mask_is_antialiased_and_points_up() {
    let n = ACT_W; // 与真实按钮同尺寸，判据才有意义
    let m = arrow_up_mask(n);
    assert_eq!(m.len(), (n * n) as usize);
    // ① 抗锯齿：必须有相当数量的中间灰阶（"没有锯齿"的可测判据）
    let aa = m.iter().filter(|&&v| v > 16 && v < 239).count();
    assert!(aa > 12, "边缘应有抗锯齿灰阶，实际只有 {aa} 个像素");
    // ② 实心：三角头内部与杆心都接近全实
    let cx = n / 2;
    assert!(
        m[(n / 3 * n + cx) as usize] > 200,
        "三角头内部应接近实心（用户要的是箭头，不是空心框）"
    );
    assert!(m[(n * 3 / 4 * n + cx) as usize] > 200, "杆心应接近实心");
    // ③ 四角必须干净（箭头不该糊满整格）
    for (x, y) in [(0, 0), (n - 1, 0), (0, n - 1), (n - 1, n - 1)] {
        assert_eq!(m[(y * n + x) as usize], 0, "({x},{y}) 应为空");
    }
    // ④ 朝上：上部的覆盖宽度必须大于下部
    let width = |row: i32| (0..n).filter(|&x| m[(row * n + x) as usize] > 128).count();
    let (top, bottom) = (width(n / 4), width(n * 4 / 5));
    assert!(
        top > bottom,
        "上部({top})应宽于下部({bottom})——箭头必须朝上"
    );
}

/// 箭头**不铺满按钮格**：用户口径"向上箭头特别好，就是太大了"。
///
/// 锁的是尺寸关系本身——图标必须明显小于按钮格（四边留余量），但又不能小到
/// 看不清（16 已经是下限：再小三角头只剩三四个像素，抗锯齿反而糊成一团）。
#[test]
fn up_arrow_is_smaller_than_its_button_cell() {
    // 常量判据放 const 块里（clippy: assertions_on_constants），编译期就红。
    const {
        assert!(ARROW_PX < ACT_W, "箭头必须小于按钮格，否则又顶到格边");
        assert!(ARROW_PX >= 14, "箭头小于 14 就认不出形状了");
        // 两侧留白各 (ACT_W - ARROW_PX)/2 px，太小等于没缩。
        assert!(ACT_W - ARROW_PX >= 4, "缩进太小，看不出来");
    }
}

#[cfg(test)]
pub(crate) fn fmt_time_hm(ts: u64) -> String {
    let days = (ts / 86_400) as i64;
    let secs = ts % 86_400;
    let (h, mi) = ((secs / 3600) as u32, (secs % 3600 / 60) as u32);
    // Howard Hinnant 的 civil_from_days（z 从 1970-01-01 起的天数）。
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    // 年算出来本该用于"1/2 月归到下一年"，但本函数只输出"月-日时:分"，不回带。
    let _ = y;
    format!("{:02}-{:02} {:02}:{:02}", m, d, h, mi)
}

// ── 大文本写盘下放（capture_text_bg 判据与旧同步路径逐行对齐） ──

/// 小文本：不落盘、原样入账（body=原文，full/html_rel 皆 None）。
#[test]
fn capture_text_bg_small_text_stays_inline() {
    let d = clipjsonl_test_dir("captext_small");
    let got = capture_text_bg(Kind::Text, "你好剪贴板".into(), None, &d);
    assert_eq!(got.body, "你好剪贴板");
    assert!(got.full.is_none());
    assert!(got.html_rel.is_none());
    assert_eq!(
        std::fs::read_dir(&d).unwrap().count(),
        0,
        "未超限不得写任何文件"
    );
    let _ = std::fs::remove_dir_all(&d);
}

/// 超限大文本：全文文件按**全文内容签名**命名且字节完整；条目正文=预览+提示；
/// `full` 指向的路径可解析回真实文件（`push` 的去重哈希掺的就是这个路径串）。
#[test]
fn capture_text_bg_big_text_writes_full_file_with_preview_body() {
    let d = clipjsonl_test_dir("captext_big");
    // 上限 + 尾部独特标记：既跨过判据，又能验证全文字节完整无损。
    let mut text = "a".repeat(MAX_TEXT_BYTES);
    text.push_str("尾部标记XYZ");
    let got = capture_text_bg(Kind::Text, text.clone(), None, &d);
    let full_rel = got.full.expect("超限必须有全文路径");
    let full_path = from_app_relative(&full_rel);
    let expected_name = format!(
        "{:016x}.txt",
        compute_sig(Kind::Text, &text, &[], 0, 0, None)
    );
    assert_eq!(
        full_path
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned(),
        expected_name,
        "全文文件名必须与旧同步路径同一签名公式"
    );
    assert_eq!(
        std::fs::read(&full_path).unwrap(),
        text.as_bytes(),
        "全文落盘字节必须完整"
    );
    assert_eq!(
        got.body,
        format!(
            "{}\n…（全文已存文件，共 {} 字节）",
            safe_prefix(&text, TEXT_PREVIEW_BYTES),
            text.len()
        )
    );
    let _ = std::fs::remove_dir_all(&d);
}

/// 富文本（CF_HTML）：原样字节落 `texts/<DefaultHasher>.html`，回传相对路径。
#[test]
fn capture_text_bg_html_blob_lands_on_disk() {
    let d = clipjsonl_test_dir("captext_html");
    let blob = b"<html><body>CF_HTML bytes</body></html>".to_vec();
    let got = capture_text_bg(Kind::Text, "正文".into(), Some(blob.clone()), &d);
    let rel = got.html_rel.expect("html 必须落盘");
    assert!(rel.ends_with(".html"));
    assert_eq!(
        std::fs::read(from_app_relative(&rel)).unwrap(),
        blob,
        "CF_HTML 必须原样字节落盘"
    );
    let _ = std::fs::remove_dir_all(&d);
}

/// 写盘失败兜底：texts_dir 落在普通文件下面（create_dir_all 必败）——
/// 大文本退回截断内联（full=None），html 置 None；不让 IO 问题拖垮捕获链。
#[test]
fn capture_text_bg_write_failure_degrades_gracefully() {
    let d = clipjsonl_test_dir("captext_fail");
    let blocker = d.join("blocker");
    std::fs::write(&blocker, b"x").unwrap();
    let bogus_dir = blocker.join("texts");
    let text = "b".repeat(MAX_TEXT_BYTES + 1);
    let got = capture_text_bg(Kind::Text, text.clone(), Some("<html/>".into()), &bogus_dir);
    assert!(got.full.is_none(), "写盘失败必须退回内联");
    assert_eq!(got.body, safe_prefix(&text, MAX_TEXT_BYTES));
    assert!(got.html_rel.is_none(), "html 写盘失败必须静默置 None");
    let _ = std::fs::remove_dir_all(&d);
}

/// ★★ 文本捕获的**端到端**（走真 worker 线程，复核补）：上面四条只测了
/// 纯函数 `capture_text_bg`，而写盘下放真正改的是**入账时机**（投递 → worker 写盘 →
/// 回传 → `push`）。这条钉整条异步链：worker 落盘可回读、回传类型正确、`push` 入账
/// 带齐预览/全文/富文本，且二次投递被哈希去重成一条（不产生重复历史）。
#[test]
fn text_capture_round_trips_through_the_worker() {
    let mut mgr = ClipboardMgr::new();
    let d = clipjsonl_test_dir("captext_async");
    mgr.dir = d.clone();
    mgr.jsonl = d.join("history.jsonl");
    mgr.texts_dir = d.join("texts");
    let text = "z".repeat(MAX_TEXT_BYTES + 11);
    let html = b"<p>rich</p>".to_vec();

    mgr.job_tx
        .send(CapJob::TextCapture {
            kind: Kind::Text,
            text: text.clone(),
            html: Some(html.clone()),
            dir: mgr.texts_dir.clone(),
        })
        .expect("worker 通道应可投递");
    let t = match mgr
        .thumb_rx
        .recv_timeout(std::time::Duration::from_secs(20))
    {
        Ok(CapMsg::TextCaptured(t)) => t,
        Ok(_) => panic!("worker 回传的不是 TextCaptured"),
        Err(e) => panic!("worker 没有回传（线程没起来或卡住）: {e}"),
    };
    assert!(matches!(t.kind, Kind::Text), "kind 必须原样带回");
    let full_rel = t.full.clone().expect("超限文本必须有全文路径");
    assert_eq!(
        std::fs::read(from_app_relative(&full_rel)).expect("worker 写的全文必须可读"),
        text.as_bytes()
    );
    let html_rel = t.html_rel.clone().expect("html 必须随任务落盘");
    assert_eq!(std::fs::read(from_app_relative(&html_rel)).unwrap(), html);

    // 入账：与图片路径同一个 push 入口。
    mgr.push(
        t.kind,
        t.body.clone(),
        Vec::new(),
        None,
        0,
        0,
        None,
        t.full.clone(),
        t.html_rel.clone(),
    );
    assert_eq!(mgr.entries.len(), 1);
    assert_eq!(mgr.entries[0].full.as_deref(), Some(full_rel.as_str()));
    assert_eq!(mgr.entries[0].html.as_deref(), Some(html_rel.as_str()));
    assert!(
        mgr.entries[0].text.contains("全文已存文件"),
        "入账正文必须是预览"
    );

    // 二次投递同内容 → 同一哈希 → 只上浮不新增（异步化不许破坏去重）。
    mgr.job_tx
        .send(CapJob::TextCapture {
            kind: Kind::Text,
            text: text.clone(),
            html: Some(html.clone()),
            dir: mgr.texts_dir.clone(),
        })
        .unwrap();
    let again = match mgr
        .thumb_rx
        .recv_timeout(std::time::Duration::from_secs(20))
    {
        Ok(CapMsg::TextCaptured(t)) => t,
        Ok(_) => panic!("第二次回传的不是 TextCaptured"),
        Err(e) => panic!("第二次没有回传: {e}"),
    };
    mgr.push(
        again.kind,
        again.body,
        Vec::new(),
        None,
        0,
        0,
        None,
        again.full,
        again.html_rel,
    );
    assert_eq!(mgr.entries.len(), 1, "同内容二次入账必须被哈希去重");
    let _ = std::fs::remove_dir_all(&d);
}

// ── 序列号看门狗 / 隐私标记 / 错位乱码自愈（纯函数）────────────────────

#[test]
fn sequence_tracker_settles_and_bounds_retries() {
    let mut t = SequenceTracker::new(10, 3);
    assert!(!t.should_process(10), "启动基线已结算");
    assert!(t.should_process(11), "丢通知的新序列号必须补抓");

    // 一次瞬时读失败：保持未结算，让 RETRY_TIMER / 看门狗再试。
    t.record(11, 11, ClipCaptureOutcome::Retryable);
    assert!(!t.should_process(11), "本轮重试中，看门狗不重复抓");
    t.record(11, 11, ClipCaptureOutcome::Settled);
    assert!(!t.should_process(11), "读成功后结算");

    // 连续失败到上限：结算掉，避免每秒空转。
    t.record(12, 12, ClipCaptureOutcome::Retryable);
    t.record(12, 12, ClipCaptureOutcome::Retryable);
    t.record(12, 12, ClipCaptureOutcome::Retryable);
    assert!(!t.should_process(12), "重试预算耗尽后必须结算");

    // 读取期间序列号前进：不把旧号钉死，下一拍抓新号。
    t.record(13, 14, ClipCaptureOutcome::Retryable);
    assert!(t.should_process(14), "读到一半变了不能结算旧号");
}

#[test]
fn optout_history_flag_zero_blocks_but_cloud_flag_does_not() {
    let hist = 40_001;
    let cloud = 40_002;
    let has = |f: u32| f == hist || f == cloud;
    let dword = |f: u32| match f {
        40_001 => Some(0),
        40_002 => Some(0),
        _ => None,
    };
    assert!(optout_marker_blocked(&[7, 0], &has, hist, &dword));
    assert!(
        !optout_marker_blocked(&[7, 0], &|f| f == cloud, 0, &dword),
        "只禁云同步的标记不应阻断本地历史"
    );
    assert!(
        !optout_marker_blocked(&[7, 0], &has, hist, &|f| {
            if f == hist {
                Some(1)
            } else {
                dword(f)
            }
        }),
        "DWORD=1 明确允许收录"
    );
    assert!(
        optout_marker_blocked(&[7, 0], &has, hist, &|_| None),
        "标记在场但读不到 DWORD 时保守拒绝"
    );
}

#[test]
fn detect_corrupted_windows_plain_text_catches_html_and_locale() {
    assert!(detect_corrupted_windows_plain_text(
        "Version:0.9\r\nStartHTML:0000000105",
        None
    ));
    // zh-CN LCID 0x0804 被误当 UTF-16LE 单字（撒马利亚字母 ࠄ）。
    assert!(detect_corrupted_windows_plain_text(
        "\u{0804}",
        Some(0x0804)
    ));
    // 西里尔 'Й' = 0x0419 与 ru-RU LCID 相同，但属于常用文字，不误判。
    assert!(!detect_corrupted_windows_plain_text("Й", Some(0x0419)));
    assert!(!detect_corrupted_windows_plain_text(
        "正常中文内容",
        Some(0x0804)
    ));
}
