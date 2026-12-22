//! 文档一致性门禁（对齐 Pecia 的 `test_docs`）。
//!
//! 为什么要有这一文件：PR 里最常见的文档腐化是"代码挪了，说明还留在原处"。靠自觉核对
//! 不可靠——这里是让持续集成替我们记住这件事。它只查**事实**（文件在不在、提到了没有），
//! 不查文笔，所以误报率低、值得常驻。
//!
//! 覆盖五条事实：
//! 1. `AGENTS.md` / `docs/目录结构说明.md`（含 §九 文档登记表）/
//!    `docs/HISTORY.md` / `docs/DESIGN.md` / `tools/patches/README.md` / `tools/build/build_readme.md`
//!    这些受门禁约束的文件都存在且非空；
//! 2. `main/assets/licenses/LICENSE` 是**逐字**的 GNU AGPL-3.0 全文，且是 UTF-8（见
//!    `test_license_is_verbatim_agpl3_and_utf8`）——许可文本被改写或存成 UTF-16
//!    都是分发期才暴露的问题，这里提前挡住；
//! 3. `目录结构说明.md` 提到了 `src/` 下每一个顶层模块与关键文件——漏一个即代表有人
//!    加了模块却没写进结构说明；
//! 4. `.3rdParty/wind-ui-rust-*` 里每一处 `CurSeen 补丁 0NN` 标记，都能在
//!    `tools/patches/**/PATCHES.md` 找到对应小节——防止"改了第三方却没登记"，那是升级
//!    依赖时最容易丢的东西。（★ 发现式扫描：不写死版本号，0.16.1→0.19.0→0.20.0→0.30.0→0.35.0
//!    四次迁移都因为写死路径而扫错过地方。）
//!
//! 5. 现行文档只写"现在是什么"与"该怎么做"，不带"考古叙述"
//!    （`★ 2026-09-27 核查：…已不存在` 这类日期戳式审计记录，或指向
//!    `temp/notes-archive/` 这类不存在路径的死引用）。判据见《docs/开发指南.md》§七。

use std::path::{Path, PathBuf};

fn repo_root() -> PathBuf {
    // tests/ 在 main/ 下，项目根是 main 的上一级。
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("main 的上一级即项目根")
        .to_path_buf()
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|e| panic!("读 {path:?} 失败：{e}"))
}

#[test]
fn test_docs_checks_the_manifest_files_exist() {
    let root = repo_root();
    let listed = [
        ("main/AGENTS.md", "项目规则"),
        ("main/docs/目录结构说明.md", "结构说明"),
        ("main/docs/开发指南.md", "开发指南"),
        ("main/docs/HISTORY.md", "版本历史"),
        ("main/assets/licenses/THIRD-PARTY-NOTICES.md", "第三方许可"),
        ("main/docs/DESIGN.md", "设计指引"),
        ("main/tools/patches/README.md", "补丁目录说明"),
        ("main/tools/build/build_readme.md", "构建说明"),
    ];
    for (rel, why) in listed {
        let p = root.join(rel);
        assert!(p.is_file(), "{why}缺失：{rel}");
        let body = read(&p);
        assert!(
            !body.trim().is_empty(),
            "{why}为空：{rel}——空文档比没文档更糟，它会在核对时给出'已检查'的错觉"
        );
        assert!(body.lines().count() > 10, "{why}内容过短：{rel}");
    }
}

/// AGPL-3.0 第 11 条（专利）的官方措辞。
///
/// 为什么单独钉这一句：仓库里曾有一份"手抄"的 AGPL 文本把它写成
/// `you convey, or obtain by conveying`，少了 `or propagate by procuring conveyance of`
/// 这半句——整份许可看着天衣无缝，只有这一处是实质改写。用官方原文里最长的这段
/// 当指纹，任何删改/转录错误都会在这里现形。
const AGPL3_S11_FINGERPRINT: &str =
    "you convey, or propagate by procuring conveyance of, a covered work";

/// SPDX 官方 AGPL-3.0-only 纯文本（license-list-data）的全文指纹。
///
/// 算法：按空白分词后以单空格连接，再把 `https://` 规范成 `http://`。GNU 官方
/// 折行版与 SPDX 版排版不同，且 FSF 后来把许可里的 fsf.org 链接升级成 https；
/// 这个规范化只吸收这两类差异，**任何删段、改句、换词都会改变哈希**。
const AGPL3_CANONICAL_SHA256: &str =
    "0a7e77a9ebe3fa59cc00696f2180ffc7e0834b7445213b59eb4232c1a1b75746";

/// 极小的 SHA-256（无新增依赖）：只服务许可全文指纹，输入是 UTF-8 规范文本。
fn sha256_hex(input: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let bit_len = (input.len() as u64).wrapping_mul(8);
    let mut msg = input.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in msg.chunks_exact(64) {
        let mut w = [0u32; 64];
        for (i, bytes) in chunk.chunks_exact(4).take(16).enumerate() {
            w[i] = u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ (!e & g);
            let t1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        for (slot, v) in h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
            *slot = slot.wrapping_add(v);
        }
    }
    h.iter().map(|v| format!("{v:08x}")).collect()
}

#[test]
fn test_license_is_verbatim_agpl3_and_utf8() {
    let root = repo_root();
    let p = root.join("main/assets/licenses/LICENSE");
    assert!(
        p.is_file(),
        "缺少 main/assets/licenses/LICENSE——AGPL 要求随二进制分发许可全文"
    );

    // `read_to_string` 只接受合法 UTF-8：UTF-16（PowerShell 重定向的默认产物）
    // 会直接在这里炸掉，这正是我们要的判据。
    let body = std::fs::read_to_string(&p).expect("main/assets/licenses/LICENSE 不是合法 UTF-8");
    let raw = std::fs::read(&p).expect("读 main/assets/licenses/LICENSE 失败");
    assert!(
        !raw.starts_with(&[0xEF, 0xBB, 0xBF]),
        "main/assets/licenses/LICENSE 带 UTF-8 BOM——许可文本应保持无 BOM 的纯文本"
    );

    // 折行归一化：官方文本是硬折行的纯文本，一句话常被劈到两行上。
    // 压成单空格后再比对，判据就不受排版/换行风格影响。
    let flat: String = body.split_whitespace().collect::<Vec<_>>().join(" ");
    for needle in [
        "GNU AFFERO GENERAL PUBLIC LICENSE",
        "Version 3, 19 November 2007",
        "END OF TERMS AND CONDITIONS",
        AGPL3_S11_FINGERPRINT,
    ] {
        assert!(
            flat.contains(needle),
            "main/assets/licenses/LICENSE 缺少官方 AGPL-3.0 的锚点 {needle:?}——\
             说明这份许可被改写或不是 v3 全文"
        );
    }
    assert!(
        !flat.contains("or obtain by conveying"),
        "main/assets/licenses/LICENSE 含手抄版 AGPL 第 11 条的错误措辞——请从 \
         <https://www.gnu.org/licenses/agpl-3.0.txt> 重新取全文"
    );

    // 全文指纹：上面的锚点只能证明“几句还在”，改删其它段落照样能过。
    // 先按空白归一，再把 https 链接规范为 http（FSF 后期文本仅升级了链接协议）。
    let canonical = flat.replace("https://", "http://");
    let digest = sha256_hex(canonical.as_bytes());
    assert_eq!(
        digest, AGPL3_CANONICAL_SHA256,
        "main/assets/licenses/LICENSE 与官方 AGPL-3.0 全文不一致（规范化 SHA-256）；\
         若确认官方文本只是链接/排版变化，请同步更新 AGPL3_CANONICAL_SHA256 并说明依据"
    );

    // 逐字 = 一个字都不许多。这个文件必须**以官方标题行开头**，且不含本项目
    // 的任何痕迹——版权声明放在 README 与 Cargo.toml 的 authors，不进 LICENSE。
    // 一旦允许"只加一段在开头"，比对就退化为模糊匹配，官方出新版也无法直接覆盖。
    assert!(
        body.starts_with("                    GNU AFFERO GENERAL PUBLIC LICENSE\n"),
        "main/assets/licenses/LICENSE 首行不是官方标题行——许可文本必须逐字，\
         开头不允许加版权块或任何说明（版权声明见 README/Cargo.toml）"
    );
    for forbidden in ["CurSeen", "qiuzongman", "邱宗满"] {
        assert!(
            !body.contains(forbidden),
            "main/assets/licenses/LICENSE 里出现了 {forbidden:?}——本项目的署名不应写进许可文本，\
             请放到 README 的 License 章节"
        );
    }

    // 分发目录里的副本必须与正本逐字一致。这一步由 `tools/build/gen_licenses.py` 在部署时
    // 自动完成（copy-if-different，`6_deploy.bat` 的 [c/3] 会复核），所以正常情况下
    // 两者恒等；本断言是给"有人手工编辑了 build/ 里的副本"或"部署没跑"兜底。
    let shipped = root.join("build/LICENSE");
    if shipped.is_file() {
        assert_eq!(
            std::fs::read(&shipped).expect("读 build/LICENSE 失败"),
            raw,
            "build/LICENSE 与 main/assets/licenses/LICENSE 不一致——请重跑步骤 6（deploy.py 会调用 \
             tools/build/gen_licenses.py 同步），不要手工编辑发布目录里的副本"
        );
    }
}

/// 许可必须**随包分发**：`build/` 是可直接拿出去分发的目录，AGPL-3.0 要求随二进制
/// 保留自身许可全文 + 全部第三方许可声明（见 THIRD-PARTY-NOTICES.md 第四节）。
///
/// 本表是 `tools/build/gen_licenses.py` 里那张映射的**独立副本**，这是有意为之：门禁若直接
/// 读被测代码的表，就变成了"代码自己说自己对"。上游文件名不统一（windui 是
/// `LICENSE-MIT`/`LICENSE-APACHE`），所以必须逐个点名。
///
/// `build/` 是运行期目录（不进 git），没部署过的机器上它可能不存在 → 那时跳过；
/// 但只要它在，就必须是完整的。
#[test]
fn test_shipped_licence_bundle_is_complete() {
    let root = repo_root();
    let dest = root.join("build");
    let notices_dest = dest.join("licenses").join("THIRD-PARTY-NOTICES.md");
    if !notices_dest.is_file() {
        return; // 从未部署过，不做判据
    }

    // 本文件必须与正本逐字一致（正本是单一来源）。
    // 用 assert! + 长度对比而不是 assert_eq!：后者失败时会把两份文档的字节全 dump 出来，
    // 几万字节刷屏，反而看不见"到底哪个文件不一致"这句关键信息。
    let shipped_notices =
        std::fs::read(&notices_dest).expect("读发布版 THIRD-PARTY-NOTICES.md 失败");
    let canon_notices = std::fs::read(root.join("main/assets/licenses/THIRD-PARTY-NOTICES.md"))
        .expect("读正本 THIRD-PARTY-NOTICES.md 失败");
    assert!(
        shipped_notices == canon_notices,
        "build/licenses/THIRD-PARTY-NOTICES.md 与 main/ 的正本不一致（发布版 {} B，正本 {} B）——\
         请重跑步骤 6（python main/tools/build/gen_licenses.py 单独补也行）",
        shipped_notices.len(),
        canon_notices.len()
    );

    // 每个本地 path 依赖的许可原文都要在。缺一个 = 分发漏了署名义务。
    let lic = dest.join("licenses");
    // ★ 依赖全集清单必须随包：`THIRD-PARTY-LICENSES.txt` 里写着"完整依赖树见随包的
    //   licenses/Cargo.lock"，这句承诺得有文件兑现——2.2.0 的 zip 顶层只有
    //   `LICENSE / assets / curseen.exe / licenses`，**没有 Cargo.lock**，等于在法律文本里
    //   留了个假承诺。判据是"与正本逐字节相同"，不是"存在就算过"。
    let lock_ship = lic.join("Cargo.lock");
    assert!(
        lock_ship.is_file(),
        "缺少 build/licenses/Cargo.lock——发布包缺依赖全集，请重跑步骤 6（gen_licenses.py）"
    );
    let lock_canon = std::fs::read(root.join("main/Cargo.lock")).expect("读 main/Cargo.lock 失败");
    let lock_bytes = std::fs::read(&lock_ship).expect("读发布版 Cargo.lock 失败");
    assert!(
        lock_bytes == lock_canon,
        "build/licenses/Cargo.lock 与 main/Cargo.lock 不一致（发布版 {} B，正本 {} B）——\
         依赖动过却没重跑步骤 6，发布包会带着旧依赖树分发",
        lock_bytes.len(),
        lock_canon.len()
    );
    // ★ windui 目录**发现式**取（与本文件补丁门禁同一手法）——写死版本号
    // 会在升级依赖的那天把逐字比对悄悄降级成跳过。
    let windui_dir = std::fs::read_dir(root.join(".3rdParty"))
        .map(|rd| {
            rd.flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|n| n.starts_with("wind-ui-rust-"))
                .max()
        })
        .ok()
        .flatten();
    let expected: Vec<(String, String)> = match windui_dir {
        Some(d) => vec![
            (
                "windui-LICENSE-MIT.txt".into(),
                format!(".3rdParty/{d}/LICENSE-MIT"),
            ),
            (
                "windui-LICENSE-APACHE.txt".into(),
                format!(".3rdParty/{d}/LICENSE-APACHE"),
            ),
        ],
        None => Vec::new(),
    };
    for (shipped_name, src_rel) in expected {
        let p = lic.join(&shipped_name);
        assert!(
            p.is_file(),
            "缺少 build/licenses/{shipped_name}——发布目录缺许可原文，\
             请跑步骤 6（或用 python main/tools/build/gen_licenses.py 单独补）"
        );
        let body = read(&p);
        assert!(
            body.lines().count() > 3,
            "build/licenses/{shipped_name} 只有 {} 行，疑似被截断",
            body.lines().count()
        );
        // 源在（.3rdParty 已就位）时就逐字比对；源被清空则跳过比对（仍要求上面两条成立）。
        let src = root.join(&src_rel);
        if src.is_file() {
            let from_build = std::fs::read(&p).expect("读发布版许可失败");
            let from_src = std::fs::read(&src).expect("读 .3rdParty 许可源失败");
            assert!(
                from_build == from_src,
                "build/licenses/{shipped_name} 与 {src_rel} 不一致\
                 （{} B vs {} B）——许可文本必须逐字，不允许任何改写",
                from_build.len(),
                from_src.len()
            );
        }
    }
}

/// 我们**主动声明**的每一个直接依赖，许可原文必须逐包躺在 `main/assets/licenses/` 里，
/// 与 cargo registry 的上游原件逐字节一致，并整体镜像进 `build/licenses/`。
///
/// 为什么单独一条、且不共用 `tools/build/gen_*.py` 的名单（测试文件开头那条"代码自己说
/// 自己对"的规矩在这儿同样成立）：随包缺文本已经真出过一次——`gen_third_party_licenses.py`
/// 里那份手写 `COMPONENTS` 与 `Cargo.toml` 之间没有任何机器在读，于是**6 个已编进 exe 的
/// 组件**（`nnnoiseless` 的 BSD-3-Clause、`flate2`、`native-tls`、`windows-core`、`resvg`、
/// `usvg`）的正文压根没随包。BSD-3-Clause 要求再分发保留免责声明，这不是"不好看"而是没尽义务。
/// 本测试用**自己的**解析从 `Cargo.toml` 推出"主动用了哪些库"，与脚本各推各的，任一边漏了
/// 就红——两来源互校，而不是把同一张表读两遍。
///
/// 三段判据：① 仓里每包至少一份且与上游逐字节相同；② `licenses/` 里没有孤儿文件
/// （删了依赖不删文本 = 索引里查无此条的正文）；③ 传进 `build/licenses/` 的必须与正本一致
/// （`build/` 不在时只跳这一小段，前面两段与部署无关，照查）。
#[test]
fn test_direct_dependency_licences_ship_per_crate() {
    let root = repo_root();
    let main = root.join("main");
    let lic = main.join("assets").join("licenses");

    let (deps, path_deps) = direct_deps(&read(&main.join("Cargo.toml")));
    assert!(
        !deps.is_empty(),
        "Cargo.toml 里一个直接依赖都没读到——判据本身失效，不能当成通过"
    );
    assert!(
        path_deps.iter().any(|p| p == "windui"),
        "path 依赖应至少包含 windui（它的原文由 .3rdParty 逐字节核对）——读到空说明解析走偏了"
    );

    let versions = lock_versions(&read(&main.join("Cargo.lock")));
    let roots = registry_src_roots();
    let all_lic_files = files_with_prefix(&lic, "");
    assert!(
        !all_lic_files.is_empty(),
        "main/assets/licenses/ 是空的或不存在——许可正本目录不见了（判据失效，不算通过）"
    );
    let mut repo_files: Vec<String> = Vec::new();
    let mut cross_checked = 0usize;

    for dep in &deps {
        // **最长前缀**定归属：`windows-core-license-mit.txt` 属于 windows-core，不能被
        // windows 的 `windows-` 前缀顺走（否则这条门禁自己先假红）。
        let mut mine: Vec<String> = all_lic_files
            .iter()
            .filter(|f| owner_of(f, &deps) == Some(dep.as_str()))
            .cloned()
            .collect();
        mine.sort();
        assert!(
            !mine.is_empty(),
            "main/assets/licenses/ 里没有 {dep} 的许可原文。{dep} 是我们自己在 Cargo.toml 里声明的直接依赖、\
             编进了 exe，MIT/Apache-2.0/BSD 都要求许可全文随副本分发——\
             跑一次 python tools/build/gen_direct_dep_licenses.py 补齐"
        );
        for f in &mine {
            let bytes =
                std::fs::read(lic.join(f)).unwrap_or_else(|e| panic!("读 licenses/{f} 失败：{e}"));
            // 空文件或几行占位 = "有条目但没正文"，法律上等于没随包。
            assert!(
                bytes.len() > 200,
                "main/assets/licenses/{f} 只有 {} B，不像许可全文（最短的 MIT 也有一 KB 级）",
                bytes.len()
            );
            repo_files.push(f.clone());
        }
        // 上游逐字节核对：registry 缓存在场就必须一致；不在场只查仓内（换机/清缓存时不误红，
        // 但绝不把"没核对"说成"核对过"——计数在下面打印出来）。
        let Some(ver) = versions.get(dep) else {
            continue; // 本仓没锁这个版本（异常由上面的存在性判据覆盖），不在此处判
        };
        let Some(dir) = roots
            .iter()
            .map(|r| r.join(format!("{dep}-{ver}")))
            .find(|d| d.is_dir())
        else {
            continue;
        };
        let upstream = licence_files(&dir);
        let expect: Vec<String> = upstream
            .iter()
            .map(|n| format!("{dep}-{}.txt", n.strip_suffix(".txt").unwrap_or(n)))
            .collect();
        assert!(
            !upstream.is_empty(),
            "registry 里 {dep}-{ver} 找不到许可文件——命名规则变了？本判据会漏，必须人工看"
        );
        assert_eq!(
            mine, expect,
            "{dep} 的许可文件名与上游原件不符（仓内 {mine:?} / 上游算出 {expect:?}）——\
             上游文件名不统一（COPYING / LICENSE / LICENSE.txt / license-mit），照抄不要猜"
        );
        for (repo_name, up_name) in mine.iter().zip(&upstream) {
            let a = std::fs::read(lic.join(repo_name)).expect("读仓内许可失败");
            let b = std::fs::read(dir.join(up_name)).expect("读上游许可失败");
            assert!(
                a == b,
                "main/assets/licenses/{repo_name} 与上游 {dep}-{ver}/{up_name} 逐字节不一致\
                 （{} B vs {} B）——许可文本必须逐字，改写一个字都不行",
                a.len(),
                b.len()
            );
            cross_checked += 1;
        }
    }

    // ② 孤儿文本：licenses/ 只准装「直接依赖的原文」+「已登记的非 crate 许可」。
    repo_files.sort();
    let allowed_extras = [
        "CC0-1.0.txt",
        "windui-LICENSE-MIT.txt",
        "windui-LICENSE-APACHE.txt",
    ];
    for f in files_with_prefix(&lic, "") {
        if repo_files.contains(&f) || allowed_extras.contains(&f.as_str()) {
            continue;
        }
        let owner = path_deps.iter().find(|p| f.starts_with(&format!("{p}-")));
        assert!(
            owner.is_some(),
            "main/assets/licenses/{f} 不属于任何直接依赖（也不在已登记的例外里）——\
             依赖删了文本没删，或包名拼错；孤儿正文会让索引与文本对不上"
        );
    }

    // ③ 分桶互斥：直接依赖的正文在单文件里，不该又挤进那个大文件（重复不算错，
    //    但两处各存一份就会各漂各的——这次的漏签正是"同一个事实两处描述"造成的）。
    // ★ 发布目录是**项目根的 build/**（`deploy.py` 的落点），不是 `main/tools/build/`（那是脚本目录）。
    let bundle = root.join("build").join("licenses");
    let bundle = if bundle.is_dir() {
        bundle
    } else {
        println!(
            "SKIPPED build/licenses 不存在（本机没部署过）——发布目录镜像那半段未测；\
             仓内 {} 份正本已核对，其中 {} 份与上游逐字节比过",
            repo_files.len(),
            cross_checked
        );
        return;
    };
    for f in &repo_files {
        let a = std::fs::read(lic.join(f)).expect("读正本失败");
        let p = bundle.join(f);
        assert!(
            p.is_file(),
            "build/licenses/{f} 缺失——发布目录没带上直接依赖的许可原文，请重跑步骤 6"
        );
        let b = std::fs::read(&p).expect("读发布版失败");
        assert!(
            a == b,
            "build/licenses/{f} 与 main/assets/licenses/{f} 不一致（发布版 {} B，正本 {} B）",
            b.len(),
            a.len()
        );
    }
    if bundle.is_dir() {
        let big = bundle.join("THIRD-PARTY-LICENSES.txt");
        let body = read(&big);
        // 只认大文件自己的表头行（`<包名> <版本号>`），不去正文里 grep 包名——
        // 许可正文里出现 "windows " 这种串太常见，那样判会假红。
        let in_big: Vec<&str> = body
            .lines()
            .filter_map(|l| {
                let (name, rest) = l.split_once(' ')?;
                rest.chars()
                    .next()
                    .is_some_and(|c| c.is_ascii_digit())
                    .then_some(name)
            })
            .collect();
        for dep in &deps {
            assert!(
                !in_big.contains(&dep.as_str()),
                "{dep} 是直接依赖，正文应在 build/licenses/{dep}-*.txt 里，却又出现在\
                 THIRD-PARTY-LICENSES.txt 的表头——两桶重叠，下次改动只会改一边"
            );
        }
        assert!(
            in_big.len() >= 5,
            "THIRD-PARTY-LICENSES.txt 只认出 {} 个传递依赖表头，疑似被截断或格式改了",
            in_big.len()
        );
    }
    println!(
        "直接依赖 {} 个 / 许可正本 {} 份 / 与上游逐字节比过 {} 份",
        deps.len(),
        repo_files.len(),
        cross_checked
    );
}

/// `Cargo.toml` 的直接依赖：`[dependencies]` 与所有 `[target.*.dependencies]`。
///
/// 只按 TOML 的**段名**分流，`[dev-dependencies]` / `[build-dependencies]` / `[[example]]`
/// 天然不匹配（所以 tiny-skia 这种 dev 依赖不会混进来——它经 windui 传递时才算）。
/// 返回 (crates.io 依赖, path 依赖)。
fn direct_deps(cargo_toml: &str) -> (Vec<String>, Vec<String>) {
    let mut deps: Vec<String> = Vec::new();
    let mut path_deps: Vec<String> = Vec::new();
    let mut in_deps = false;
    for raw in cargo_toml.lines() {
        let line = raw.trim();
        if line.starts_with('#') || line.is_empty() {
            continue;
        }
        if line.starts_with('[') {
            in_deps = line == "[dependencies]"
                || (line.starts_with("[target.") && line.ends_with(".dependencies]"));
            continue;
        }
        if !in_deps {
            continue;
        }
        let Some((name, spec)) = line.split_once('=') else {
            continue;
        };
        let name = name.trim().to_string();
        if name.is_empty() {
            continue;
        }
        let is_path = spec.contains("path =") || spec.contains("path=");
        if is_path {
            path_deps.push(name);
        } else {
            deps.push(name);
        }
    }
    (deps, path_deps)
}

/// `Cargo.lock` 的 name -> version（不引 toml crate，逐行扫即可）。
fn lock_versions(lock: &str) -> std::collections::BTreeMap<String, String> {
    let mut out = std::collections::BTreeMap::new();
    let mut pending: Option<String> = None;
    for raw in lock.lines() {
        let l = raw.trim();
        if l == "[[package]]" {
            pending = None;
        } else if let Some(v) = l.strip_prefix("name = ") {
            pending = Some(v.trim_matches('"').to_string());
        } else if let Some(v) = l.strip_prefix("version = ") {
            if let Some(n) = pending.take() {
                out.insert(n, v.trim_matches('"').to_string());
            }
        }
    }
    out
}

fn registry_src_roots() -> Vec<PathBuf> {
    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
        .unwrap_or_default();
    let base = home.join(".cargo").join("registry").join("src");
    match std::fs::read_dir(&base) {
        Ok(rd) => rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .collect(),
        Err(_) => Vec::new(),
    }
}

/// 这份文本归哪个直接依赖？——**最长前缀**，专治 `windows` 与 `windows-core` 这种
/// 一个名字是另一个前缀的情况（否则 windows 会把 windows-core 的原文认成自己的）。
fn owner_of<'a>(file: &str, deps: &'a [String]) -> Option<&'a str> {
    deps.iter()
        .filter(|d| file.starts_with(&format!("{d}-")))
        .map(|d| d.as_str())
        .max_by_key(|d| d.len())
}

fn files_with_prefix(dir: &Path, prefix: &str) -> Vec<String> {
    match std::fs::read_dir(dir) {
        Ok(rd) => rd
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.starts_with(prefix) && n.ends_with(".txt"))
            .collect(),
        Err(_) => Vec::new(),
    }
}

/// 上游目录里的许可文件名（四种前缀，与脚本口径一致但各写各的）。
fn licence_files(crate_dir: &Path) -> Vec<String> {
    let mut out: Vec<String> = match std::fs::read_dir(crate_dir) {
        Ok(rd) => rd
            .flatten()
            .map(|e| (e.path(), e.file_name().to_string_lossy().into_owned()))
            .filter(|(p, n)| {
                p.is_file()
                    && ["LICENSE", "LICENCE", "COPYING", "UNLICENSE"]
                        .iter()
                        .any(|pat| n.to_uppercase().starts_with(pat))
            })
            .map(|(_p, n)| n)
            .collect(),
        Err(_) => Vec::new(),
    };
    out.sort();
    out
}

/// 构建脚本的一个已实测陷阱：**`echo` 行里的半角括号必须转义成 `^(` / `^)`**。
///
/// cmd.exe 不会把 `( ... )` 块里 `echo` 文本中的括号当成"嵌套"——第一个 `)` 就把块
/// 提前关掉了（实测见 `temp/paren_probe*.bat`）：
///
/// ```text
/// if 1==1 ( echo foo (bar) baz )   -> "baz was unexpected at this time"（同一行还有字）
/// if 1==1 ( echo foo (bar) )       -> 静默：块在 ")" 处结束，块内后续语句变成无条件执行
/// ```
///
/// 后者尤其阴——`full.bat` 里 `echo pipeline stopped at step 1 (toolchain)` 会把块内
/// 紧跟的 `pause` / `exit /b 1` 变成**无条件**执行，于是流水线每次都停在第 1 步。
/// 症状是"看起来跑通了但其实啥也没干"，靠肉眼极难发现，所以钉成门禁。
#[test]
fn test_build_batch_echo_lines_escape_parentheses() {
    let root = repo_root();
    let build = root.join("main/tools/build");
    let mut bat: Vec<PathBuf> = std::fs::read_dir(&build)
        .expect("读 main/tools/build 目录失败")
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|x| x.to_str()) == Some("bat"))
        .collect();
    bat.sort();
    assert!(!bat.is_empty(), "main/tools/build/ 下应有 .bat 脚本");

    let mut bad: Vec<String> = Vec::new();
    for p in &bat {
        let name = p
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("?")
            .to_string();
        for (i, line) in read(p).lines().enumerate() {
            let t = line.trim_start();
            if t.to_ascii_uppercase().starts_with("REM") {
                continue; // 注释行不经过 cmd 的 echo 解析
            }
            if !t.to_ascii_lowercase().starts_with("echo") {
                continue;
            }
            // 逐个字符找"没有被 ^ 转义"的括号。
            let bytes = t.as_bytes();
            for (j, &c) in bytes.iter().enumerate() {
                if c != b'(' && c != b')' {
                    continue;
                }
                let escaped = j > 0 && bytes[j - 1] == b'^';
                if !escaped {
                    bad.push(format!("{name}:{}: {}", i + 1, line.trim()));
                    break;
                }
            }
        }
    }
    assert!(
        bad.is_empty(),
        "以下 echo 行含未转义的半角括号——请写成 ^( 和 ^)：\n  {}\n\
         cmd.exe 会在第一个 ) 处提前关闭 if/for 块：同行还有字则直接语法错，\
         行尾则静默把块内后续语句变成无条件执行。",
        bad.join("\n  ")
    );
}

/// `main/tools/build/deps.txt` 是第三方源码的**下载登记表**（`2_download.bat` 逐行消费）。
///
/// 两条硬约束，都是实测踩过的：
/// 1. **必须 ASCII-only** —— 文件由 `cmd.exe` 按 OEM 码页解析（本机 GBK），
///    一旦写进非 ASCII（中文注释最容易）就会乱码，`for /f` 拆出来的 url/marker 全错；
/// 2. **每行必须是 `name=url|marker`** —— `name` 要和 `.3rdParty/<name>/` 目录名以及
///    `Cargo.toml` 的 path 依赖对上，否则下载下来也没人用。
#[test]
fn test_deps_download_manifest_is_ascii_and_well_formed() {
    let root = repo_root();
    let p = root.join("main/tools/build/deps.txt");
    assert!(
        p.is_file(),
        "缺少 main/tools/build/deps.txt——从头构建时无人知道去哪下依赖"
    );

    let raw = std::fs::read(&p).expect("读 deps.txt 失败");
    assert!(
        raw.is_ascii(),
        "deps.txt 必须 ASCII-only：cmd.exe 按 OEM 码页解析它，非 ASCII 会乱码成错的 url/marker"
    );
    let body = String::from_utf8(raw).expect("ASCII 即合法 UTF-8");
    let cargo = read(&root.join("main/Cargo.toml"));

    let mut entries = 0usize;
    for (i, line) in body.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (name, rest) = line
            .split_once('=')
            .unwrap_or_else(|| panic!("deps.txt 第 {} 行缺 '='：{line}", i + 1));
        let (url, marker) = rest
            .split_once('|')
            .unwrap_or_else(|| panic!("deps.txt 第 {} 行缺 '|marker'：{line}", i + 1));
        assert!(
            url.starts_with("https://"),
            "deps.txt 第 {} 行的 url 不是 https：{url}",
            i + 1
        );
        assert!(
            !marker.trim().is_empty(),
            "deps.txt 第 {} 行的 marker 为空——它是「这次下载完整吗」的唯一探针",
            i + 1
        );
        // name 必须真的被 Cargo.toml 当作 path 依赖引用，否则就是死条目。
        assert!(
            cargo.contains(&format!(".3rdParty/{name}")),
            "deps.txt 里的 {name} 没有出现在 main/Cargo.toml 的 .3rdParty/ 路径里——\
             下载了也没人用，要么是拼错了，要么该删掉这一行"
        );
        entries += 1;
    }
    // windui 是唯一的 path 依赖（nnnoiseless 2026-09-28 起走 crates.io）。
    // 门槛设 1 而不是 0：windui 要打补丁、必须本地持有，这条下载链路不许消失。
    assert!(
        entries >= 1,
        "deps.txt 只解析出 {entries} 条——扫描逻辑或文件内容已坏（预期 >= 1，windui）"
    );
}

#[test]
fn test_structure_doc_lists_every_source_module() {
    let root = repo_root();
    let doc = read(&root.join("main/docs/目录结构说明.md"));
    let src = root.join("main/src");

    // 顶层模块：每一个都必须在结构说明里出现，否则读者无从知道它负责什么。
    let mut missing: Vec<String> = Vec::new();
    let mut dirs: Vec<PathBuf> = std::fs::read_dir(&src)
        .expect("读 src 目录失败")
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false))
        .map(|e| e.path())
        .collect();
    dirs.sort();
    assert!(!dirs.is_empty(), "src 下应有子目录");
    for d in &dirs {
        let name = d
            .file_name()
            .and_then(|n| n.to_str())
            .expect("目录名应为 UTF-8");
        if !doc.contains(name) {
            missing.push(name.to_string());
        }
    }
    assert!(
        missing.is_empty(),
        "以下 src 子目录未出现在《目录结构说明.md》：{missing:?}\n\
         ——新增模块请在该文档第二节的表格里登记职责"
    );

    // 入口文件也要提到。
    for f in ["main.rs", "lib.rs"] {
        assert!(doc.contains(f), "《目录结构说明.md》未提到入口 {f}");
    }
}

/// 全 src 树里有没有**同名**文件（只比对文件名，不看路径）。
fn src_tree_contains(src_dir: &std::path::Path, file_name: &str) -> bool {
    let Ok(rd) = std::fs::read_dir(src_dir) else {
        return false;
    };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            if src_tree_contains(&p, file_name) {
                return true;
            }
        } else if p
            .file_name()
            .map(|n| n == std::ffi::OsStr::new(file_name))
            .unwrap_or(false)
        {
            return true;
        }
    }
    false
}

/// ★ 2026-09-27 补：增量门禁的另一半。
///
/// `test_structure_doc_lists_every_source_module` 只查"**列全**"（src 下每个模块都被提到），
/// 查不出"**列准**"——2026-09-27 删掉 `platform/keep_awake.rs` 后，《目录结构说明.md》
/// 的 platform 表格里仍写着它：文档指向一个不存在的文件，比不写更糟。
/// 本条把 §二「各目录职责」里点名的每一个 `.rs` 都对到磁盘上——**删文件必须同步删文档条目**。
#[test]
fn test_docs_named_source_files_must_actually_exist() {
    let root = repo_root();
    let doc = read(&root.join("main/docs/目录结构说明.md"));

    // ① 先按**全部** `### ` 标题切出「节起点」列表（不只看 `### src/`，见下）。
    //    边界计算必须用全部标题：否则 `### tests/ — 集成测试门禁` 会被当成 `src/app/`
    //    那一节的尾巴，于是 tests 段里点名的 `tests/docs_consistency.rs` 变成误报。
    // ② 再只挑标题以 `### src/` 开头的节。
    // ③ 每节的正文 = 起点 → 下一个**任意** `### ` 标题（或文末）。
    #[derive(Debug)]
    struct Sec {
        dir: String,
        body: String,
    }
    let mut secs: Vec<Sec> = Vec::new();
    let marks: Vec<(String, usize)> = doc
        .match_indices("\n### ")
        .map(|(i, _)| {
            let rest = &doc[i + 1..];
            let eol = rest.find('\n').unwrap_or(rest.len());
            (rest[..eol].trim().to_string(), i)
        })
        .collect();
    for idx in 0..marks.len() {
        let (head, at) = &marks[idx];
        if !head.starts_with("### src/") {
            continue;
        }
        // `### src/core/ — 纯逻辑层` / `### src/app/ / src/update/ — 应用层与自动更新`
        // → 都取到 `core` / `app`：先切破折号，再切 " / "，最后去尾斜杠。
        let mut dir = head
            .trim_start_matches("### ")
            .trim()
            .split('—')
            .next()
            .unwrap_or("")
            .split(" / ")
            .next()
            .unwrap_or("")
            .trim()
            .trim_end_matches('/')
            .to_string();
        if let Some(rest) = dir.strip_prefix("src/") {
            dir = rest.to_string();
        }
        if dir.is_empty() {
            continue;
        }
        let next_at = marks.get(idx + 1).map(|(_, a)| *a).unwrap_or(doc.len());
        let body = doc[*at..next_at].to_string();
        secs.push(Sec { dir, body });
    }
    assert!(
        secs.len() >= 6,
        "《目录结构说明.md》里应至少分出 6 个 src 小节，实际 {secs:?}"
    );

    // 正文里点名的每个 `.rs` 都必须在 src 树里真的存在。不能只按空白/反引号切词：
    // `foo.rs:123`、`foo.rs,`、`**foo.rs**` 都是常见写法，旧提取器会整段漏掉。
    let mut stale: Vec<String> = Vec::new();
    for sec in &secs {
        for name in rs_mentions(&sec.body) {
            // `platform/pip_window.rs` 按它自己的路径查；`audio.rs` 按本节目录查。
            // ★ 命中不了先别急：正文引用**别节**的 `.rs` 很常见（core 表提 `runtime/render.rs`、
            //   platform 表提 `core/logger.rs`），故再回退到全 src 树按同名找。
            let fname = format!("{name}.rs");
            let cand = root.join("main/src").join(if name.contains('/') {
                fname.clone()
            } else {
                format!("{}/{}", sec.dir, fname)
            });
            if !cand.is_file() && !src_tree_contains(&root.join("main/src"), &fname) {
                stale.push(format!(
                    "`{name}.rs` 在《目录结构说明.md》的 {} 节里被点名，但 src 树中没有该文件",
                    sec.dir
                ));
            }
        }
    }
    assert!(
        stale.is_empty(),
        "《目录结构说明.md》列出了已不存在的源码文件：\n  {}\n\
         ——删文件必须同步删掉文档里那一行（**别改成「该文件已删除」**：现行文档不写
         考古叙述，见 test_current_docs_carry_no_archaeology）",
        stale.join("\n  ")
    );
}

/// 从 Markdown 正文提取所有 `.rs` 引用的文件部分（不含 `:行号`、标点与强调标记）。
fn rs_mentions(body: &str) -> Vec<String> {
    let bytes = body.as_bytes();
    let mut out = Vec::new();
    let mut from = 0usize;
    while let Some(rel) = body[from..].find(".rs") {
        let end = from + rel + 3;
        // 向前取连续的路径字符；遇到空白、反引号、Markdown 强调/括号/冒号即停。
        let mut start = end;
        while start > 0 {
            let b = bytes[start - 1];
            let ok = b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'/' | b'\\' | b'.');
            if !ok {
                break;
            }
            start -= 1;
        }
        // 去掉 token 前部误吞的省略号/句点（如 `.../foo.rs` 的省略号）。
        let mut name = body[start..end].replace('\\', "/");
        while name.starts_with("..") && !name.starts_with("../") {
            name = name[2..].to_string();
        }
        name = name.trim_start_matches("./").to_string();
        // 返回的是**文件主名**（不含 `.rs`）：调用方统一再拼回扩展名，
        // 这样 `foo.rs` / `foo.rs:12` / `**foo.rs**` 落到同一个 key。
        let name = match name.strip_suffix(".rs") {
            Some(s) if !s.is_empty() => s.to_string(),
            _ => name,
        };
        if !name.is_empty() && name != ".rs" {
            out.push(name);
        }
        from = end;
    }
    out
}

#[test]
fn rs_mentions_keeps_paths_and_drops_markdown_suffixes() {
    let got = rs_mentions(
        "见 `runtime/render.rs:123`、[`core/image.rs`]、**platform/pip_window.rs**，\
         以及 foo.rs, 和 (bar.rs#L10)。",
    );
    assert_eq!(
        got,
        [
            "runtime/render",
            "core/image",
            "platform/pip_window",
            "foo",
            "bar"
        ]
    );
}

/// ★ 辅助：一行里出现 `★` 且其后 60 字符内含"核查" → 疑似考古日期戳。
fn looks_like_archaeology_stamp(line: &str) -> bool {
    let mut rest = line;
    while let Some(i) = rest.find('★') {
        let after: String = rest[i..].chars().take(60).collect();
        if after.contains("核查") {
            return true;
        }
        rest = &rest[i + '★'.len_utf8()..];
    }
    false
}

/// 现行文档不得携带"考古叙述"。
///
/// **判据**（《开发指南.md》§七）：现行文档只写"现在是什么"和"该怎么做"。
/// 违规的典型长相（都是这条门禁的起因，曾经在 6 份文档里互相抄）：
///   - `★ 2026-09-27 核查：temp/retired/ 该目录已不存在` —— 日期戳式审计记录；
///   - `别以为它还在` / `照旧路径去找一定扑空` —— 把"本文件不可信"写进本文件；
///   - `temp/notes-archive/**`、`工作区 notes/开发记录.md` —— 指向不存在路径的死引用。
///
/// **豁免**：`HISTORY.md`、`tools/patches/*/PATCHES.md` —— 它们是史料，按"只增不改"存档，
/// 考古叙述在那里是**应该有**的。同理，`★ CurSeen 补丁 0NN`
/// 这类标记不是考古（`★` 后紧跟的是补丁号，不含"核查"）。
#[test]
fn test_current_docs_carry_no_archaeology() {
    let root = repo_root();
    // 现行文档（受约束）。史料不在列 —— 见函数文档。
    const CURRENT: &[&str] = &[
        "main/README.md",
        "main/AGENTS.md",
        "main/docs/目录结构说明.md",
        "main/docs/开发指南.md",
        "main/assets/licenses/THIRD-PARTY-NOTICES.md",
        "main/tools/build/build_readme.md",
        "main/tools/patches/README.md",
        "main/docs/DESIGN.md",
        "main/docs/PLATFORM_NOTES.md",
        "main/docs/RELEASE_CHECKLIST.md",
        "main/docs/UI_COMPONENTS.md",
        "main/docs/pitfalls/踩坑记录.md",
        "main/docs/pitfalls/踩坑记录-2.md",
        "main/assets/README.md",
        "main/examples/README.md",
    ];
    // 死引用家族与考古结论。要加新条目先确认它在**现行**文档里确实不该出现。
    const BANNED: &[&str] = &[
        "notes-archive",
        "docs/archive",
        "工作区 `notes/",
        "该目录已不存在",
        "别以为它还在",
    ];

    let mut found: Vec<String> = Vec::new();
    for rel in CURRENT {
        let p = root.join(rel);
        let Ok(text) = std::fs::read_to_string(&p) else {
            panic!("{rel} 读不到——它在 CURRENT 名单里就必须存在");
        };
        for (n, line) in text.lines().enumerate() {
            for pat in BANNED {
                if line.contains(pat) {
                    found.push(format!(
                        "{rel}:{}  含「{pat}」\n      {}",
                        n + 1,
                        line.trim()
                    ));
                }
            }
            if looks_like_archaeology_stamp(line) {
                found.push(format!(
                    "{rel}:{}  似考古日期戳（`★` 后 60 字内出现「核查」）\n      {}",
                    n + 1,
                    line.trim()
                ));
            }
        }
    }
    assert!(
        found.is_empty(),
        "现行文档里出现了考古叙述（历史沿革请写进 HISTORY.md）：\n  {}\n\
         ——现行文档只写「现在是什么」与「该怎么做」，判据见《开发指南.md》§七",
        found.join("\n  ")
    );
}

/// 受控文档的规矩（2026-11-24 用户拍板，取代旧的「篇幅上限」口径）：
/// **文档不限制大小，但只记要点**——既然写进仓库，就是必要内容，
/// 不得为省篇幅删旧条目。版本历史 `HISTORY.md` 尤其如此：只会追加，不压缩旧版本。
///
/// **为什么改**：旧门禁 `test_controlled_docs_stay_concise` 给根文档 ≤ 400 行、
/// 专项文档 ≤ 800 行、踩坑记录每册 ≤ 500 行。2026-11-24 一次修复中，为守住 400 行
/// 把刚写的 HISTORY 条目从 1508 字压到 642 字，删掉了真实细节——用户指出这是本末倒置：
/// 「版本历史要记清楚，总不能删旧内容」。规矩因此改为**不设大小上限**，
/// 用「只记要点」约束内容质量，而不是用行数逼人删事实。
///
/// 本门禁现在只守结构性约定（与篇幅无关）：
/// - **踩坑记录必须分册**（`踩坑记录*.md`，册数不限）：发现式扫描，新增册自动受管；
///   不许改名 / 删光，否则源码里的 `《踩坑记录》§N` 全部落空。
/// - 旧条目的**只增不删**由 `.bf/` 快照与各文件自身规范约束，不靠行数。
#[test]
fn test_docs_are_point_notes_without_size_cap() {
    let root = repo_root();

    // 分册档：发现式扫 `main/docs/pitfalls/踩坑记录*.md`，新增一册即自动受管。
    let docs = root.join("main/docs/pitfalls");
    let mut volumes: Vec<String> = Vec::new();
    for e in std::fs::read_dir(&docs)
        .expect("读 main/docs/pitfalls 目录失败")
        .flatten()
    {
        let p = e.path();
        let name = match p.file_name().and_then(|n| n.to_str()) {
            Some(n) => n.to_string(),
            None => continue,
        };
        if !name.starts_with("踩坑记录") || !name.ends_with(".md") {
            continue;
        }
        volumes.push(name.clone());
        // 不再检查行数：文档大小无上限，写了就是必要内容。
    }
    volumes.sort();
    assert!(
        !volumes.is_empty(),
        "main/docs/pitfalls/ 下没有 `踩坑记录*.md` —— 分册被改名或删掉了，源码里的 `《踩坑记录》§N` 会落空"
    );
}

#[test]
fn test_patch_record_has_a_section_for_every_windui_patch() {
    let root = repo_root();

    // ★ 不要写死路径/版本号。补丁登记表放在 `main/tools/patches/<库名>-<版本>/PATCHES.md`，
    //   目录名带版本号（windui 0.16.1 → 0.19.0 迁移时这里就因为写死而扫错了地方）。
    //   改成发现式：在 `main/tools/patches/` 下找 PATCHES.md，找不到就明确报错。
    let patches_root = root.join("main/tools/patches");
    let mut record_paths: Vec<PathBuf> = Vec::new();
    collect_named(&patches_root, "PATCHES.md", &mut record_paths);
    record_paths.sort();
    assert!(
        !record_paths.is_empty(),
        "在 {patches_root:?} 下没找到任何 PATCHES.md —— \
         补丁登记表缺失（不是「没打补丁」，是「登记表没了」）"
    );
    let mut record = String::new();
    for p in &record_paths {
        record.push_str(&read(p));
        record.push('\n');
    }

    // ★ 不要写死版本号。0.16.1 → 0.19.0 迁移时这个路径没跟着改，于是门禁去扫一个
    //   已经不存在的目录 → `marks` 空 → 断言失败，而失败信息把原因指向"没打补丁"，
    //   完全误导（真实原因是"扫错了地方"）。改成发现式扫描 + 扫不到就明确报错。
    let third_root = root.join(".3rdParty");
    let mut third_dirs: Vec<PathBuf> = std::fs::read_dir(&third_root)
        .map(|rd| {
            rd.flatten()
                .map(|e| e.path())
                .filter(|p| {
                    p.is_dir()
                        && p.file_name()
                            .and_then(|n| n.to_str())
                            .is_some_and(|n| n.starts_with("wind-ui-rust-"))
                })
                .map(|p| p.join("src"))
                .collect()
        })
        .unwrap_or_default();
    third_dirs.sort();
    assert!(
        !third_dirs.is_empty(),
        "在 {third_root:?} 下没找到任何 wind-ui-rust-* 源码目录 —— \
         门禁失效了（不是「没打补丁」，是「扫错了地方」）"
    );

    // 收集源码里所有 `CurSeen 补丁 0NN` 标记。
    let mut marks: Vec<String> = Vec::new();
    let mut scanned: Vec<String> = Vec::new();
    for dir in &third_dirs {
        assert!(dir.is_dir(), "缺少 windui 源码目录：{dir:?}");
        scanned.push(format!(
            "{}: {}",
            dir.display(),
            regex_like_scan(dir, &mut marks)
        ));
    }

    assert!(
        !marks.is_empty(),
        "未在 windui 源码中找到任何 'CurSeen 补丁' 标记：{scanned:?}\n\
         ——如果对第三方源码做了修改，必须在每处用 `★ CurSeen 补丁 0NN` 标注（见 AGENTS.md 第六节）"
    );

    let mut unrecorded: Vec<String> = Vec::new();
    for m in &marks {
        // 登记表里应有 `## 补丁 0NN`。
        if !record.contains(&format!("## 补丁 {m}")) {
            unrecorded.push(m.clone());
        }
    }
    assert!(
        unrecorded.is_empty(),
        "以下补丁号在 windui 源码里有标记、却没在 main/tools/patches/**/PATCHES.md 登记章节：{unrecorded:?}\n\
         ——登记表是对依赖升级时唯一的恢复依据，缺失会在重建 .3rdParty 时静默丢失改动"
    );
}

/// 递归收集指定文件名的路径（不引第三方正则库）。
fn collect_named(dir: &Path, name: &str, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() {
            collect_named(&p, name, out);
        } else if p.file_name().and_then(|n| n.to_str()) == Some(name) {
            out.push(p);
        }
    }
}

/// 遍历三方源码目录，把所有 `CurSeen 补丁 0NN` 的编号收集起来（不引第三方正则库）。
fn regex_like_scan(dir: &Path, out: &mut Vec<String>) -> String {
    let mut visited = 0usize;
    walk(dir, out, &mut visited);
    out.sort();
    out.dedup();
    format!("已扫描 {visited} 个文件")
}

fn walk(dir: &Path, out: &mut Vec<String>, visited: &mut usize) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() {
            walk(&p, out, visited);
            continue;
        }
        if p.extension().and_then(|x| x.to_str()) != Some("rs") {
            continue;
        }
        *visited += 1;
        if let Ok(body) = std::fs::read_to_string(&p) {
            collect_ids(&body, out);
        }
    }
}

/// 从文本里抓 `CurSeen 补丁 0NN…` 形式的三位编号。
fn collect_ids(body: &str, out: &mut Vec<String>) {
    const KEY: &str = "CurSeen 补丁 ";
    for (idx, _) in body.match_indices(KEY) {
        let id: String = body[idx + KEY.len()..]
            .chars()
            .take_while(|c| c.is_ascii_digit())
            .collect();
        if id.len() == 3 {
            out.push(id);
        }
    }
}

/// 面板源码里用到的**展开态 id** 必须都在 `CARD_IDS` 里。
///
/// # 为什么值得一条门禁
///
/// `PanelModel::expand(id)` 对未知 id 会**静默**回落到一个兜底信号（不报错、不 panic，
/// 见 `ui::model` 里 `no_expand` 的注释）——这是刻意的（老配置里可能有已删除的键），
/// 但代价是把 `record.video.audio` 写成 `record.video.sound` 的后果是"那张子卡永远展不开
/// （或永远展得开）"，而**没有任何提示**：用户只会说"面板又抽风了"，开发者只会去怀疑渲染层。
///
/// # 扫描的局限（已用 `checked` 下限兜住）
///
/// 只认**同一行**的 `expand("literal")` 写法。用 `format!("ripple.{key}")` 拼出来的那批
/// 在源码里带 `{}`，静态扫不出真实值 —— 它们由 `config.rs` 的
/// `card_ids_follow_the_naming_rule` 从命名规则侧兜住，这里显式跳过。
#[test]
fn test_panel_expand_ids_exist_in_card_ids() {
    use curseen_ui::core::config::CARD_IDS;

    let root = repo_root();
    let dir = root.join("main/src/ui/pages");
    let mut checked = 0usize;
    let mut unknown: Vec<String> = Vec::new();
    for entry in std::fs::read_dir(&dir)
        .expect("读 ui/pages 目录失败")
        .flatten()
    {
        let p = entry.path();
        if p.extension().and_then(|x| x.to_str()) != Some("rs") {
            continue;
        }
        let body = read(&p);
        let file = p
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        for id in scan_expand_ids(&body) {
            if id.contains('{') {
                continue; // `format!` 拼出来的，交给 CARD_IDS 命名规则那条单测
            }
            checked += 1;
            if !CARD_IDS.contains(&id.as_str()) {
                unknown.push(format!("{file}: {id}"));
            }
        }
    }
    // 下限只用来兜住"扫描逻辑自己坏了"（正则/标记串被改坏时上面会一个都扫不到，
    // 于是断言恒真、门禁变成摆设）。当前实测 21 条，取 15 留出删页面的余地。
    assert!(
        checked >= 15,
        "静态扫到的展开 id 太少（{checked} 条）——扫描逻辑可能已失效，门禁形同虚设"
    );
    assert!(
        unknown.is_empty(),
        "以下展开 id 不在 CARD_IDS 里：{unknown:?}\n\
         —— `PanelModel::expand` 对未知 id 不会报错，只会让那张卡永远展不开/永远展得开。\n\
         请二选一：把 id 改成 CARD_IDS 里的那个，或把新 id 加进 CARD_IDS。"
    );
}

/// 仓库卫生：`main/` 是要上传 git 的目录，布局对齐 pecia 两分法（2026-09-25）。
///
/// # 为什么值得一条门禁
///
/// 过程性文档混进源码树有两个坏处：半年后没人维护，却会被后来者当成"现行约定"读；
/// 而且它会让仓库被几百 KB 的一次性文字淹没。本次重构就是从这个坑里爬出来的——
/// `main/docs/archive/` 里堆着 8 份 2026-09 的方案与评估，`main/开发指引.md` 长到
/// 249 KB（后半全是逐次开发的落地流水）。
///
/// 两分法只有两类，没有第三类（原"项目根 notes/"灰色目录已于 2026-09-25 撤销）：
/// - **有长期价值 → 入库**：现行文档（设计 / 方案 / 说明）放 `main/docs/`，
///   且必须在《目录结构说明.md》§九 登记表登记；
/// - **一次性 / 仅追溯 → 仓库外可丢区**：根 `temp/`（含 `temp/notes-archive/`）。
///
/// 本条钉三件可判定的事实：
/// 1. `main/` 根目录的 `.md` 只允许白名单里的那些（防止随手往仓库根丢文档）；
/// 2. `main/docs/` 下不许出现归档目录；
/// 3. `main/docs/` 下每个 `.md` 必须登记在《目录结构说明.md》§九 登记表（防止未受控文档溜进仓库）。
#[test]
fn test_repo_holds_no_process_documents() {
    let root = repo_root();
    let main_dir = root.join("main");

    // (1) 根目录白名单。新增受控文档时请同时更新本表与《docs/目录结构说明》§九 登记表。
    //   UI_DESIGN.md 已于 2026-09-25 移除（09-13 的 plan 文档，与现行实现脱节；
    //   视觉结论以 docs/DESIGN.md 与 ui/ 源码为准）。
    //   2026-12-22 结构收纳后：根只留 README / AGENTS，其余受控文档全在 docs/ 与
    //   assets/licenses/ 下。
    let allowed = ["README.md", "AGENTS.md"];
    let mut stray: Vec<String> = Vec::new();
    for e in std::fs::read_dir(&main_dir)
        .expect("读 main 目录失败")
        .flatten()
    {
        let p = e.path();
        if !p.is_file() {
            continue;
        }
        if p.extension().and_then(|x| x.to_str()) != Some("md") {
            continue;
        }
        let name = p
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_string();
        if !allowed.contains(&name.as_str()) {
            stray.push(name);
        }
    }
    assert!(
        stray.is_empty(),
        "main/ 根目录出现了白名单外的文档：{stray:?}\n\
         ——仓库根只放长期受控文档。一次性草稿 / 实测转储请放根 temp/（不入库），\n\
         长期文档请放 main/docs/ 并在目录结构说明.md §九 登记"
    );

    // (2) docs/ 下不许再有归档目录——历史件去根 temp/notes-archive/（可丢，仅追溯）。
    let docs = main_dir.join("docs");
    assert!(
        !docs.join("archive").exists(),
        "main/docs/archive/ 不应存在 —— 归档类文档请移到项目根 temp/notes-archive/"
    );

    // (3) docs/ 下每个 .md 必须登记在《目录结构说明》§九——单一来源防"随手一丢"。
    //   自证：docs 下至少 3 份现行文档（DESIGN / PLATFORM_NOTES / RELEASE_CHECKLIST；
    //   踩坑记录也在 docs/），扫不到这个量说明目录结构变了，
    //   本断言就失去了保护意义，必须跟着改。
    let manifest = read(&main_dir.join("docs").join("目录结构说明.md"));
    let mut unregistered: Vec<String> = Vec::new();
    let mut seen = 0usize;
    let mut stack = vec![docs.clone()];
    while let Some(dir) = stack.pop() {
        for e in std::fs::read_dir(&dir)
            .expect("读 main/docs 目录失败")
            .flatten()
        {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
                continue;
            }
            if p.extension().and_then(|x| x.to_str()) != Some("md") {
                continue;
            }
            seen += 1;
            let name = p
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default()
                .to_string();
            let sub = p
                .strip_prefix(&docs)
                .expect("docs 内的文件必须能剥掉 docs 前缀")
                .to_string_lossy()
                .replace('\\', "/");
            let rel = format!("docs/{sub}");
            // 登记表可能写 `docs/<sub>`（当前路径），也可能写 `<name>`（史料式旧条目）；
            // 两种都算登记，但只有这两种——不因"文档里恰好提到这个词"就放过。
            if !manifest.contains(&rel) && !manifest.contains(&name) {
                unregistered.push(rel);
            }
        }
    }
    assert!(
        seen >= 3,
        "main/docs/ 下只扫到 {seen} 份 .md（预期 >= 3）——目录结构变了，\
         请同步修订本门禁的基线数量"
    );
    assert!(
        unregistered.is_empty(),
        "main/docs/ 下出现了未登记的文档：{unregistered:?}\n\
         ——要么在目录结构说明.md §九 登记（入库受控），要么移出 main/（一次性件去根 temp/）"
    );
}

/// 扫出源码里 `expand("…")` 的字符串字面量（不引第三方正则库）。
fn scan_expand_ids(src: &str) -> Vec<String> {
    const MARK: &str = "expand(\"";
    let bytes = src.as_bytes();
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < src.len() {
        let Some(pos) = src[i..].find(MARK) else {
            break;
        };
        let start = i + pos + MARK.len();
        let mut j = start;
        while j < bytes.len() && bytes[j] != b'"' {
            j += 1;
        }
        if j >= bytes.len() {
            break; // 没找到收尾引号：源码不完整，别硬编
        }
        if j > start {
            out.push(src[start..j].to_string());
        }
        i = j + 1; // 引号是 ASCII，+1 一定落在字符边界上
    }
    out
}

/// 帮助里只留**一份**人读手册：`操作手册.html`。Lua 接口只给 AI 的 `.md`（MCP 读取），
/// 不再随包第二份手抄的 HTML——两份描述同一套接口，迟早互相指错。
#[test]
fn test_help_ships_exactly_one_html_manual() {
    let root = repo_root();
    assert!(
        root.join("main/assets/docs/操作手册.html").is_file(),
        "唯一的人读手册缺失"
    );
    for gone in [
        "main/assets/docs/隐藏快捷键手册.html",
        "main/assets/docs/隐藏快捷键手册.md",
        "main/assets/lua/Lua脚本手册.html",
        "main/tools/build/gen_manual_tables.py",
    ] {
        assert!(
            !root.join(gone).exists(),
            "{gone} 已并入操作手册或不再需要，不应再随仓库分发"
        );
    }
    let src = read(&root.join("main/src/ui/pages/global.rs"));
    assert!(
        src.contains("assets/docs/操作手册.html"),
        "设置页「帮助」必须打开操作手册"
    );
    assert!(
        !src.contains("Lua脚本手册"),
        "帮助里不许再出现第二份 Lua 手册入口"
    );
}

/// 工具台（`--lua-check` / `--mcp`）报给 AI 的文档路径**必须真的存在**。
///
/// 为什么要门禁：这份清单是"别让 AI 靠猜路径"的唯一机制。一旦文件被移走/改名而清单没跟上，
/// AI 会照着提示读到 404，然后开始自己编路径——比没有提示更糟（它连"提示是错的"都不会说）。
/// 资产合并后，活动代码/离屏探针/现行文档不能再把旧目录当资产来源。
/// HISTORY 与踩坑记录保留历史事实，不在此列。
/// `main/` 是上传单位，禁止 Python 字节码缓存落盘（AGENTS.md §二）。
#[test]
fn test_main_tree_has_no_python_bytecode_cache() {
    let root = repo_root().join("main");
    let mut found = Vec::new();
    for entry in walkdir(&root) {
        let rel = entry.strip_prefix(&root).expect("子路径").to_string_lossy();
        if entry.is_dir() && entry.file_name().and_then(|n| n.to_str()) == Some("__pycache__") {
            found.push(rel.to_string());
        }
        if entry.extension().and_then(|e| e.to_str()) == Some("pyc") {
            found.push(rel.to_string());
        }
    }
    assert!(
        found.is_empty(),
        "main/ 内存在 Python 缓存：{}",
        found.join(", ")
    );
}

fn walkdir(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(dir) else {
        return out;
    };
    for entry in rd.flatten() {
        let path = entry.path();
        out.push(path.clone());
        if path.is_dir() {
            out.extend(walkdir(&path));
        }
    }
    out
}

#[test]
fn test_active_files_do_not_use_retired_keyboard_asset_paths() {
    let root = repo_root();
    let mut active = Vec::new();

    for rel in [
        "main/examples/kbpet_scene_probe.rs",
        "main/examples/vk_layout_probe.rs",
        "main/examples/vk_map_probe.rs",
        "main/docs/目录结构说明.md",
        "main/assets/licenses/THIRD-PARTY-NOTICES.md",
        "main/assets/README.md",
        "main/assets/docs/文件与目录.md",
        "main/assets/docs/虚拟键盘.md",
        "main/assets/Keyboard/styles/map-ddnet/素材来源.md",
        "main/assets/Keyboard/styles/skin-ddnet/素材来源.md",
    ] {
        let path = root.join(rel);
        let text = read(&path);
        let mut hit = false;
        for needle in [
            "assets/KeyboardPet",
            "assets\\KeyboardPet",
            "assets/VirtualKeyboards",
            "assets\\VirtualKeyboards",
        ] {
            if text.contains(needle) {
                hit = true;
            }
        }
        if hit {
            active.push(rel);
        }
    }

    assert!(
        active.is_empty(),
        "活动文件仍引用退役资产目录：{}",
        active.join(", ")
    );
}

/// 第三份报告问题 B：所有 examples 都必须用统一资产根，不能只修当前点名的三个文件。
#[test]
fn test_all_examples_avoid_retired_keyboard_asset_directories() {
    let root = repo_root();
    let dir = root.join("main/examples");
    let mut stale = Vec::new();
    for path in walkdir(&dir) {
        if path.extension().and_then(|e| e.to_str()) != Some("rs") {
            continue;
        }
        let text = read(&path);
        if text.contains("VirtualKeyboards") || text.contains("KeyboardPet/behaviors") {
            stale.push(
                path.strip_prefix(&root)
                    .expect("子路径")
                    .to_string_lossy()
                    .to_string(),
            );
        }
    }
    assert!(
        stale.is_empty(),
        "探针仍指向退役资产目录：{}",
        stale.join(", ")
    );
}

/// 第三份报告问题 D：scene3d.rs 已删除，现行设计/随包文档不能继续指向它。
#[test]
fn test_current_docs_do_not_point_at_deleted_scene3d() {
    let root = repo_root();
    let mut stale = Vec::new();
    for rel in ["main/docs/DESIGN.md", "main/assets/Keyboard/README.md"] {
        let text = read(&root.join(rel));
        if text.contains("scene3d") {
            stale.push(rel);
        }
    }
    assert!(
        stale.is_empty(),
        "现行文档仍引用 scene3d：{}",
        stale.join(", ")
    );
}

#[test]
fn test_lua_tool_docs_point_at_real_files() {
    let root = repo_root();
    let docs = curseen_ui::runtime::lua_tool::DOCS;
    assert!(
        docs.len() >= 4,
        "文档清单只有 {} 项，等于没指路",
        docs.len()
    );
    for (rel, about) in docs {
        assert!(!about.trim().is_empty(), "{rel} 没有一句话说明");
        let p = root.join("main").join(rel);
        assert!(p.is_file(), "工具台指向的文档不存在：{rel}");
        let len = std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
        assert!(len > 200, "{rel} 只有 {len} 字节，等于空文件");
    }

    // 索引（`assets/docs/README.md`）是 AI 的第一站：清单里每一份都得在它里面出现，
    // 否则"藏在目录里但没人告诉你"就等于不存在。
    let index = read(&root.join("main/assets/docs/README.md"));
    for (rel, _) in docs {
        let tail = rel.strip_prefix("assets/").unwrap_or(rel);
        if tail == "docs/README.md" {
            continue; // 索引不必推销自己
        }
        // 索引里的链接可以是 `docs/` 内部的相对写法（`配置说明.md`），也可以是跨目录的
        // （`../lua/API.md`）——两种都认，否则判据会逼着文档写自己不自然的样子。
        let short = tail.strip_prefix("docs/").unwrap_or(tail);
        assert!(
            index.contains(tail) || index.contains(short),
            "文档索引没有提到 `{tail}`——AI 读索引也找不到它"
        );
    }
}

/// 《配置说明》里写的每一个 `config.json` 键，都必须在出厂配置里真实存在。
///
/// 抓的是最贵的一类腐化：键改名（`hover_params` → 别的）后文档继续教人写老键名。
/// 而 `config.json` 里写错的键**不报错**（静默忽略），所以这种错不会在现场露头，
/// 只会表现为"照着文档改了，没反应"。
#[test]
fn test_config_doc_keys_exist_in_the_default_config() {
    let root = repo_root();
    let doc = read(&root.join("main/assets/docs/配置说明.md"));
    let cfg = serde_json::to_value(curseen_ui::core::config::Config::default())
        .expect("出厂配置应可序列化");

    // `skip_serializing_if` 的字段在出厂配置里根本不出现在 JSON 里（空表 / false 不落盘），
    // 但文档必须写它们——不然"多开列表""image 脚本开关"这些能力就没地方说明。
    // 每条都给理由：白名单只准收这类"确实存在、只是不落盘"的键。
    const NOT_SERIALIZED: &[&str] = &[
        "trail.hover_active",        // Option，None 不落盘（按 hover_type 播种）
        "trail.ripple_params_reset", // 一次性迁移标记，false 不落盘
        "lua_ext.composite_active",  // 空列表不落盘
        "lua_ext.image_active",      // 空列表不落盘
        "lua_ext.pack_selected",     // 空表不落盘
    ];

    let mut checked = 0usize;
    for tok in backticked_tokens(&doc) {
        let is_cfg_path = ["trail.", "lua_ext.", "key_sound."]
            .iter()
            .any(|p| tok.starts_with(p));
        if !is_cfg_path
            || !tok
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_')
        {
            continue; // `trail.ripple_bindings.<键>.script` 这类带占位符的不参与
        }
        if NOT_SERIALIZED.contains(&tok.as_str()) {
            checked += 1;
            continue;
        }
        assert!(
            json_lookup(&cfg, &tok).is_some(),
            "《配置说明.md》写了 `{tok}`，但出厂配置里没有这个键——是改名了，还是文档猜的？"
        );
        checked += 1;
    }
    assert!(
        checked >= 15,
        "只抽到 {checked} 个配置键，判据等于没跑（文档结构变了？）"
    );
}

/// 2.3.0 虚拟键盘文档必须同时讲清布局、风格、bundle 三件事，并写明 bundle 显示“随布局”。
#[test]
fn test_virtual_keyboard_docs_cover_layout_style_bundle() {
    let root = repo_root();
    let doc = read(&root.join("main/assets/docs/虚拟键盘.md"));
    for token in ["布局", "风格", "bundle"] {
        assert!(doc.contains(token), "虚拟键盘文档缺 `{token}`：{doc}");
    }
    assert!(
        doc.contains("随布局"),
        "虚拟键盘文档必须说明固定风格 bundle 显示「随布局」"
    );
    assert!(
        doc.contains("style_overrides"),
        "虚拟键盘文档必须说明用户覆盖落在 style_overrides"
    );
}

/// `HISTORY.md` 只记功能变更，不记施工过程。
///
/// # 为什么值得一条门禁
///
/// 本文件开头就写着「只记版本要点，不写实现过程；一次性过程件放根 `temp/`，可复用判据写进测试」，
/// 但 2.3.0 小节一度写成操作日志：**149 处**施工痕迹（一次性脚本名、`.bf` 快照路径、md5、
/// `N passed` 计数、`rc=`、`xxx.rs:123` 行号、`MD5_MATCH` 部署回显），占全文的 98%；
/// 其余 14 个版本小节合计只有 2 处。危害不是难看：
/// - 过程件在一次性区，**读者照着找不到东西**（"真有用就该进源码"，进不去就不该点名）；
/// - 这一节的原文会被抄进 `update.json` 的 notes 与 Release 正文，操作日志就这样发给了用户；
/// - 行号与快照路径必然随后续改动失真，等于在版本历史里埋死引用。
///
/// # 判据
///
/// 全文零容忍（现值就是 0，不需要豁免表）。刻意只认"形状"而不认词，避免误伤正常叙述：
/// `temp/` 只算后面带扩展名的文件；`.rs:` 只算后面紧跟数字的；十六进制只算连续 32 位。
#[test]
fn test_history_records_changes_not_operations() {
    let root = repo_root();
    let text = read(&root.join("main/docs/HISTORY.md"));

    let mut hits: Vec<String> = Vec::new();

    // temp/<文件名>.<扩展名>
    for (i, _) in text.match_indices("temp/") {
        let rest = &text[i + 5..];
        let name: String = rest
            .chars()
            .take_while(|c| !" \t\r\n`）)、，。".contains(*c))
            .collect();
        if name.contains('.') {
            hits.push(format!("temp 过程件：temp/{}", name));
        }
    }
    for pat in [".bf/", "MD5_MATCH", "SIZE_MATCH", "VERINFO", "rc="] {
        for (i, _) in text.match_indices(pat) {
            let line = text[..i]
                .lines()
                .next_back()
                .map(str::to_string)
                .unwrap_or_default();
            hits.push(format!("「{pat}」：{}", line.trim()));
        }
    }
    // "<数字> passed"
    for (i, _) in text.match_indices(" passed") {
        let digits = text[..i]
            .chars()
            .rev()
            .take_while(|c| c.is_ascii_digit())
            .count();
        if digits > 0 {
            hits.push(format!("测试计数：…{} passed", &text[i - digits..i]));
        }
    }
    // "<文件>.rs:<数字>"
    for (i, _) in text.match_indices(".rs:") {
        if text[i + 4..]
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_digit())
        {
            hits.push(format!("行号引用：{}", &text[i..(i + 16).min(text.len())]));
        }
    }
    // 连续 32 位小写十六进制（md5）
    let hex = |c: char| c.is_ascii_digit() || ('a'..='f').contains(&c);
    let chars: Vec<char> = text.chars().collect();
    let mut run = 0usize;
    for (idx, c) in chars.iter().enumerate() {
        run = if hex(*c) { run + 1 } else { 0 };
        if run == 32 {
            let s: String = chars[idx - 31..=idx].iter().collect();
            hits.push(format!("md5 值：{s}"));
        }
    }

    assert!(
        hits.is_empty(),
        "HISTORY.md 里出现了施工过程内容（{} 处），它只该记功能变更：\n  {}\n\
         ——可复用的判据写成测试，一次性件留在 temp/ 且不要在版本历史里点名；\
         本节原文会进 update.json 的 notes 与 Release 正文",
        hits.len(),
        hits.into_iter().take(12).collect::<Vec<_>>().join("\n  ")
    );
}

/// 取出 Markdown 里所有反引号包起来的片段（不引第三方正则：按反引号切即可）。
fn backticked_tokens(text: &str) -> Vec<String> {
    text.split('`')
        .enumerate()
        .filter(|(i, _)| i % 2 == 1)
        .map(|(_, s)| s.trim().to_string())
        .collect()
}

/// 按 `a.b.c` 在 JSON 里逐层找键（只走对象，不进数组）。
fn json_lookup(v: &serde_json::Value, path: &str) -> Option<serde_json::Value> {
    let mut cur = v;
    for key in path.split('.') {
        cur = cur.get(key)?;
    }
    Some(cur.clone())
}

/// 按 `tools/build/gen_update_json.py` 的规则取 HISTORY 顶部小节。
///
/// 与脚本同源的三条：标题是 `## <版本>`（可带 `（日期）` / `（开发中）` 后缀）；
/// 正文取到下一个 `## ` 标题或独占一行的 `---` 之前；首尾空白去掉。
fn current_history_section(history: &str) -> (String, String) {
    let mut version = String::new();
    let mut body: Vec<&str> = Vec::new();
    let mut inside = false;
    for line in history.lines() {
        if !inside {
            let Some(rest) = line.strip_prefix("## ") else {
                continue;
            };
            let rest = rest.trim();
            if !rest.starts_with(|c: char| c.is_ascii_digit()) {
                continue;
            }
            version = rest
                .split(|c: char| c == '（' || c.is_whitespace())
                .next()
                .unwrap_or(rest)
                .to_string();
            inside = true;
            continue;
        }
        if line.starts_with("## ") || line.trim_end() == "---" {
            break;
        }
        body.push(line);
    }
    (version, body.join("\n").trim().to_string())
}

/// 更新清单的 `notes` 必须就是 HISTORY 当前小节的原文。
///
/// 为什么要门禁：`update.json` 的 notes 是发版时从 HISTORY 抄出来的一份快照，只改
/// HISTORY 不重跑 `tools/build/gen_update_json.py`，更新弹窗就会继续给用户看旧说明
/// （2.4.1 的清单里甚至留着已退役的 Tee 行为编辑器介绍）。两份清单还各自是宿主与
/// `assets/cache/` 的读源，必须互相一致。判据与脚本同源，避免"测试一套、生成另一套"。
#[test]
fn test_update_manifests_match_history_current_section() {
    let root = repo_root();
    let (version, expected) = current_history_section(&read(&root.join("main/docs/HISTORY.md")));
    assert!(!version.is_empty(), "HISTORY.md 里没找到 `## <版本>` 小节");
    assert!(
        !expected.is_empty(),
        "HISTORY.md 的 `## {version}` 小节是空的"
    );

    for rel in [
        "main/docs/update.json",
        "main/update.json",
        "main/assets/cache/update.json",
    ] {
        let body = read(&root.join(rel));
        let v: serde_json::Value =
            serde_json::from_str(&body).unwrap_or_else(|e| panic!("{rel} 不是合法 JSON：{e}"));
        assert_eq!(
            v["version"].as_str(),
            Some(version.as_str()),
            "{rel} 的 version 与 HISTORY 顶部小节 `## {version}` 不一致"
        );
        let notes = v["notes"]
            .as_str()
            .unwrap_or_else(|| panic!("{rel} 缺 notes"));
        assert_eq!(
            notes, expected,
            "{rel} 的 notes 与 HISTORY 的 `## {version}` 小节不一致——\
             请跑 python -B tools/build/gen_update_json.py 重新生成，不要手改生成结果"
        );
    }
}

/// 扫描一份现行文档/注释里的旧工具口径。
///
/// 只认"旧工具名"与"三/四/五把"的计数：它们都是**现在**已经不成立的事实。
/// 不按 `地图` / `皮肤` 这类泛词判，免得把 `styles/map-ddnet/` 这种仍在用的资产误伤。
fn scan_old_html_tool_wording(rel: &str, text: &str, hits: &mut Vec<String>) {
    const OLD_TOOLS: &[&str] = &["Tee 行为编辑器", "地图-ddnet", "桌宠资源下载", "皮肤-ddnet"];
    const OLD_COUNTS: &[&str] = &["三把", "四把", "五把"];
    for (n, line) in text.lines().enumerate() {
        for pat in OLD_TOOLS.iter().copied().chain(OLD_COUNTS.iter().copied()) {
            if line.contains(pat) {
                hits.push(format!("{rel}:{} 含「{pat}」：{}", n + 1, line.trim()));
            }
        }
    }
}

/// 随包 HTML 工具的文档口径必须与磁盘上的实际件数一致。
///
/// 为什么：工具从五把一路精简到两把（键盘布局器 + DDNet 资源），文档里却长期并存
/// 「三把 / 四把 / 五把」和已退役的 Tee 行为编辑器、地图图导出、桌宠资源下载等旧名。
/// 用户照着文档去找一个不存在的工具，比没有文档更糟。
///
/// 判据：① `assets/Keyboard/*.html` 恰好是这两份；② 现行文档与 `key_display.rs`
/// 的注释里不再出现旧工具名与旧计数。HISTORY / 踩坑记录是史料，不在此列。
#[test]
fn test_shipped_html_tool_docs_match_actual_tools() {
    let root = repo_root();
    let dir = root.join("main/assets/Keyboard");
    let mut html: Vec<String> = std::fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("读 {dir:?} 失败：{e}"))
        .flatten()
        .filter(|e| e.file_type().map(|t| t.is_file()).unwrap_or(false))
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.ends_with(".html"))
        .collect();
    html.sort();
    assert_eq!(
        html,
        ["DDNet.html", "虚拟键鼠布局器.html"],
        "assets/Keyboard/ 下的随包 HTML 工具应是键盘布局器与 DDNet 资源两把"
    );

    let mut hits: Vec<String> = Vec::new();
    for rel in [
        "main/docs/目录结构说明.md",
        "main/assets/README.md",
        "main/assets/docs/文件与目录.md",
        "main/assets/docs/虚拟键盘.md",
        "main/docs/HTML工具准则.md",
    ] {
        scan_old_html_tool_wording(rel, &read(&root.join(rel)), &mut hits);
    }
    // 源码只扫注释行：测试代码里"断言旧入口不存在"的字符串是有意的，不该算口径。
    let src = read(&root.join("main/src/ui/pages/key_display.rs"));
    let comments: String = src
        .lines()
        .filter(|l| l.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n");
    scan_old_html_tool_wording(
        "main/src/ui/pages/key_display.rs（注释）",
        &comments,
        &mut hits,
    );

    assert!(
        hits.is_empty(),
        "现行文档/注释里的随包 HTML 工具口径已过期（实际只有两把）：\n  {}\n\
         ——只写现在存在的工具，旧工具与旧计数（三/四/五把）交给 HISTORY.md",
        hits.join("\n  ")
    );
}

/// 桌宠专属卡在 UI 里是**统一挂载**的（`key_display.rs` 不再按类型隐藏），
/// 文档口径必须跟代码一致：不能再写“仅在桌宠类型显示”。
///
/// 为什么值得门禁：代码已无条件挂载并由 `key_display.rs` 单测锁定“不再按类型隐藏”，
/// 而 HISTORY 当前小节与《键盘桌宠》说明仍写着旧口径——用户会以为切到「仅键盘」
/// 这些卡就消失。真正的差别只是“仅键盘”类型下相关项不生效/无意义，卡本身仍在。
#[test]
fn test_pet_only_cards_documented_as_always_mounted() {
    let root = repo_root();
    let src = read(&root.join("main/src/ui/pages/key_display.rs"));
    let prod = src.split("#[cfg(test)]").next().unwrap_or(src.as_str());
    assert!(
        prod.contains(".child(pet_title)"),
        "桌宠卡应挂在统一键盘父卡正文里"
    );
    assert!(
        !prod.contains("pet_title.visible_when"),
        "桌宠卡不能按类型隐藏"
    );

    // 版本历史按版本冻结：统一键盘的说明写在首次引入它的 2.5.0 小节，补丁版（如 2.5.1）
    // 的当前小节只列修复，不能要求每个补丁重复抄一遍功能描述。这里查整份 HISTORY：
    // 既有正确口径、且没有任何一节还留着“仅在桌宠类型显示”的旧说法。
    let history = read(&root.join("main/docs/HISTORY.md"));
    let doc = read(&root.join("main/assets/docs/键盘桌宠.md"));
    for (rel, text) in [
        ("HISTORY.md", history.as_str()),
        ("assets/docs/键盘桌宠.md", doc.as_str()),
    ] {
        assert!(
            !text.contains("仅在桌宠类型显示"),
            "{rel} 仍写「仅在桌宠类型显示」，与代码（统一挂载）不符"
        );
        assert!(
            text.contains("统一显示"),
            "{rel} 应写明桌宠专属卡统一显示、仅键盘类型下相关项不生效"
        );
    }
}
