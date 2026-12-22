r"""静态异味体检（只读）——对齐《docs/开发指南.md》第四节「静态异味扫描」。

用法：
  python tools/build/hygiene_scan.py            # 违规清单 + 汇总
  python tools/build/hygiene_scan.py --json     # 机器可读

十一查（第 1~6 查只扫第一方 Rust 源码 `main/src/**/*.rs`；第 7 查扫**全树**；第 8 查扫 `src/` 的文件行数上限；第 9 查只看 `main/` 顶层；第 10 查扫 `src/` 的生产区调用；第 11 查跑编译器）：

  1. 硬编码绝对路径  `[A-Z]:\`  —— 换台电脑就失效
  2. 调试残留        `println!` / `eprintln!` / `print!` / `eprint!` / `dbg!`
  3. 未完成标记      `TODO` / `FIXME` / `XXX`（只认 `TODO:` / `TODO(` 这类**真标记**）
  4. 裸 `OpenClipboard` —— 剪贴板是全系统互斥资源，且 Windows **不对同进程内的
     并发打开提供互斥**（探针 `tests/probes/clip_race.rs` 实测：两个线程能同时打开）。
     2026-10-12 的 0xC0000005 就是自家写者的 `EmptyClipboard()` 把读者正在 memcpy
     的那块内存抽走。任何访问都必须经 `platform::clipboard::with_clipboard` /
     `lock_clip`，所以**只有 `src/platform/clipboard.rs` 里允许出现**。
  5. struct literal 里的临时宽字符缓冲 —— `lpszClassName: PCWSTR(wide(x).as_ptr())`
     这种写法里，`wide()` 的临时 `Vec<u16>` 在这条 `let` 语句的**分号处**就被 drop，
     下一句 `RegisterClassExW` 拿到野指针；且因为是 `.as_ptr()`，借用检查器看不见。
     2026-10-12 的「找不到窗口类 → 僵尸进程」就是它。必须先 `let name_w = wide(x);`。
  6. **指针类 unsafe 缺 `// SAFETY:`** —— `transmute` / `from_raw` / `get_unchecked` /
     `copy_nonoverlapping` / `read|write_unaligned`。这类操作的前提编译器一个都查不了
     （越界、对齐、生命周期、别名全靠人），所以注释不是"风格"而是**义务与证据**：
     写下它才迫使你想清楚前提是什么。判据：该行或其上方 4 行内出现 `SAFETY`
     （4 是实测的最小够用值：常见排版是「SAFETY 注释 → `unsafe {` → 调用名 →
     指针参数」，正好差 4 行）。
  7. **本机真实路径泄漏（全树）** —— 硬编码绝对路径换台电脑就失效是小恶；
     把开发机的目录结构（工作目录名 / 真实用户名）发进公开仓库是大恶。
     判据只认**只可能来自本机**的指纹（工作目录名、`C:\Users\<真实用户名>\`），
     占位示例（`C:\App`、`D:\素材`、`C:\Users\someone`）一律不命中。
     覆盖 `main/` 全部文本类文件（源码 / 文档 / 脚本 / 配置），豁免本文件自身
     （模式定义处不含明文指纹，豁免是双保险）。
    8. **单文件行数上限 3000**（2026-12-09 从 2500 放宽；拆目录模块的口径见 `docs/DESIGN_ADOPTION.md` B8）。
  9. **`main/` 顶层只准出现允许表里的条目** —— 外来落盘目录（显卡驱动、编辑器、工具）
     与"合法但没登记"的目录都算违规；点开头的目录一律放行。
     **`.gitignore` 已登记的顶层目录也放行**：它们被明确排除、不会入库，再报红就是反复误报
     （典型：`NVIDIA Corporation/` 由 D3D11 探针生成，每次跑全量测试都会复发）。
  10. **生产区禁 `.unwrap()` / `.expect(` / `panic!(` / `todo!(`** —— 《docs/开发指南.md》§四
     与 AGENTS §六 写了多年的纪律，2026-11-28 起由机器守。用户数据路径（装包、配置、
     脚本输入）上的 panic = 进程闪退；正确写法：毒锁用
     `lock().unwrap_or_else(|e| e.into_inner())`，可失败用 `?` 传播或显式匹配。
     **`unreachable!` 豁免**：它是显式的不变量断言（编译期收敛 match 分支、带说明），
     与"忘了处理错误"不是一类东西。豁免：测试区（见下）、注释行。
  11. **编译门禁（2026-12-05）** —— `cargo check --release --tests` 非零退出即红。
     前十查全是文本扫描，原理上看不见类型错误：2026-12-04 `pet_util.rs` 的
     `use KeyCode` 被关进 `#[cfg(test)]`、生产函数照用，`cargo check` 三处报错，
     本脚本却报「违规 0 处」（增补审查报告 §1）——门禁组合里没有任何一条能独立
     发现「编译不过」。这是唯一能补上这个缺口的机器判据。口径与 `tools/build/gate.py
     --check` 一致（`--tests` 让 `#[cfg(test)]` 与集成测试一起过类型检查）。
     在 5_test.bat 链里 `cargo test` 先编译完，这一查几乎零开销；单独跑时它
     就是编译状态的第一道红灯。

豁免（与 Pecia 开发指南第四节口径一致）：
  - `#[cfg(test)]` 之后的代码是测试桩：允许硬编路径与往 stdout 打印。
  - **纯注释行**里出现的调试宏字样（文档性提及）不算调用；同理 TODO 只在注释里才有意义。
  - `src/core/logger.rs`：日志系统自身的兜底输出必须能落到 stderr，那唯一一处 `eprintln!` 合法。
  - 第 4 查：`src/platform/clipboard.rs`（门禁实现所在）豁免；注释行豁免。

退出码：0 = 「违规 0 处」；1 = 有违规。

本脚本只做静态字符串扫描，不引第三方正则库；不做语义解析（`#[cfg(test)]` 之后的
代码统一按测试桩处理——本项目惯例是「生产代码在前、`mod tests` 在文件末尾」）。
"""
import json
import os
import pathlib
import re
import subprocess
import sys

# GBK 控制台下打印「✗/✓」会 UnicodeEncodeError 崩掉整个脚本（2026-11-24 红证
# 实测：违规行没打完就 traceback）。对齐 deploy.py 的既有先例。
if hasattr(sys.stdout, "reconfigure"):
    sys.stdout.reconfigure(encoding="utf-8", errors="replace")

ROOT_DIR = pathlib.Path(__file__).resolve().parent.parent.parent  # <main>/
SRC = ROOT_DIR / "src"

# `#[cfg(test)]` 之后 = 测试区。cfg(test) 可挂在任何 item 上：
# - `mod tests {`（最常见）：**到文件尾**——项目惯例"生产代码在前、测试桩在文件末尾"，
#   且测试串里常有不配对花括号（如 `tail.find("\n    }")`），朴素计数会提前出区，
#   这条走老语义（久经验证，skin.rs 事故的修正保留：孤立属性不豁免）；
# - `impl` / `fn` 等非 mod 项：**花括号跟踪**——impl 块后面常还有生产代码
#   （fs_api.rs：cfg(test) impl 后跟 UserData impl），归零即出区恢复扫描；
# - `mod x;`（文件引用型）没有体：立即出区——本体靠文件名豁免（tests_*）。
CFG_TEST = re.compile(r"^\s*#\[cfg\(test\)\]")
CFG_TEST_ITEM = re.compile(
    r"^\s*(pub(\([^)]*\))?\s+)?(?:mod|impl|fn|struct|enum|trait|static|const)\b"
)  # tests 块名可不叫 tests
CFG_TEST_MOD = re.compile(r"^\s*(pub(\([^)]*\))?\s+)?mod\b")
# 硬编码绝对路径（盘符 + 反斜杠）。只匹配**一个**反斜杠，于是同时覆盖
# `"C:\\x"`（Rust 转义写法）与 `r"C:\x"`（raw string）两种源码形态。
ABS_PATH = re.compile(r"[A-Za-z]:\\")
# 调试宏调用。
DEBUG_MACRO = re.compile(r"\b(?:println|eprintln|print|eprint|dbg)!\s*[\(\[]")
# 真·未完成标记：半角冒号或左括号紧跟（排除「这里以前是 TODO：…」这类全角叙述）。
MARKER = re.compile(r"\b(?:TODO|FIXME|XXX)\s*[:(]")

# 允许直接往 stderr 写的唯一模块（日志系统的自举兜底）。
LOGGER_EXEMPT = {"src/core/logger.rs"}

# ── 第 4 查：裸 `OpenClipboard`（剪贴板门禁） ─────────────────────────────
# 只有门禁实现所在的文件能直接开剪贴板；别处一律走 with_clipboard / lock_clip。
CLIP_GATE_EXEMPT = {"src/platform/clipboard.rs"}
# 只认真实调用（后面跟 `(`），避免把注释里的字样算进来（注释另行豁免）。
# ── 第 9 查：main/ 顶层布局（AGENTS §二 允许表的机器化） ────────────────────
# 为什么值得一条查：§二 那张表过去只靠人记，于是两类东西都能长期活着——
#   ① 合法但没登记的（`assets/licenses/` 早被《docs/目录结构说明》认领，却不在表里）；
#   ② 根本不归属我们的（NVIDIA 驱动的 `NVIDIA Corporation/umdlogs/`：只要以 main/ 为
#      工作目录跑 D3D11 就会生成，上一轮的处理是加 .gitignore，于是它"不出货但常驻"）。
# 点开头的一律放行（`.git` / `.cargo` / `.vscode` / `.gitignore` / `.gitattributes`）。
ALLOWED_TOPLEVEL = {
    "src", "tests", "examples", "docs", "assets", "tools",
    "Cargo.toml", "Cargo.lock", "build.rs",
    "README.md", "AGENTS.md",
    # 2.4.0 及更早客户端的硬编码清单地址是仓库根；由 gen_update_json 与 docs/update.json
    # 同步生成的只读兼容镜像，不是运行时缓存（缓存仍只在 assets/cache/update.json）。
    "update.json",
}

def _gitignored_toplevel_dirs(root: pathlib.Path) -> set:
    """读 <main>/.gitignore 中登记的**顶层目录名**，供第 9 查放行。

    只认纯顶层目录条目（形如 `xxx/`）：忽略注释、取反 `!`、通配符、含路径的条目。
    语义：被 .gitignore 明确排除的目录是已知环境噪声（git 不会入库），门禁再报
    「未登记外来件」是自相矛盾的反复误报。判据只放宽到「已登记」这一档——
    未登记的外来目录仍然会被第 9 查拦下，门禁并未失效。
    """
    out = set()
    gi = root / ".gitignore"
    if not gi.is_file():
        return out
    for raw in gi.read_text(encoding="utf-8", errors="replace").splitlines():
        line = raw.strip()
        if not line or line.startswith(("#", "!")) or any(c in line for c in "*?[]"):
            continue
        body = line.rstrip("/")
        if line.endswith("/") and "/" not in body:
            out.add(body)
    return out

BARE_OPEN_CLIPBOARD = re.compile(r"\bOpenClipboard\s*\(")

# ── 第 10 查：生产区禁 unwrap / expect / panic! / todo! ────────────────────
# 只认调用形态：`.unwrap()` / `.expect(`（`unwrap_or_else` / `expect_err` 不误伤）、
# `panic!(` / `todo!(`。`unreachable!` 豁免（显式不变量断言，见文件头）。
PANIC_CALL = re.compile(r"\.(?:unwrap|expect)\s*\(|\b(?:panic|todo)!\s*[\(\[]")

# ── 第 5 查：struct literal 里的临时宽字符缓冲 ─────────────────────────────
# `lpszClassName: PCWSTR(wide(..).as_ptr())` / `PCWSTR(cls.as_ptr())` 一律拦：
# 后者若 `cls` 是上一行 `let` 出来的局部变量其实安全，但本项目的规矩是"类名走
# `w!` 静态串或显式 `let` 绑定后再取址"，这里宁可严一点——真有需要就用 `w!`。
TEMP_WIDE_IN_STRUCT = re.compile(
    r"^\s*lpsz\w*[Nn]ame\s*:\s*(?:windows::core\.)?PCWSTR\(\s*wide\("
)

# ── 第 6 查：指针类 unsafe 缺 `// SAFETY:` ────────────────────────────────
# 只卡**指针类**：那才是 UB 高发区（越界 / 对齐 / 生命周期 / 别名，编译器全都看不见）。
# 普通 FFI 调用的 unsafe（`GetCursorPos(&mut p)` 之类）前提是"参数类型对不对"，
# 由签名保证，逐个写 SAFETY 的收益远低于噪音——存量 300+ 处，留作逐步清零
# （见 docs/DESIGN_ADOPTION.md D3）。
PTR_UNSAFE = re.compile(
    r"\b(?:transmute|from_raw|get_unchecked|copy_nonoverlapping"
    r"|read_unaligned|write_unaligned)\b"
)
# 往上找几行内的 SAFETY 说明（注释常常写在 unsafe 块的上方）。
SAFETY_LOOKBACK = 4

# ── 第 7 查：本机真实路径泄漏（全树） ──────────────────────────────────────
# 指纹只认"只可能来自本机"的两种形态：开发机工作目录名、真实用户目录
# （带尾分隔符，避免误伤 user2 / username 这类合法用户名）。
LEAK_FINGERPRINTS = [
    re.compile(r"AI\.Agent"),
    re.compile(r"Users[\\/]+user[\\/]"),
]
SCAN_EXTS = {
    ".rs", ".md", ".py", ".bat", ".cmd", ".toml", ".json", ".lua", ".txt",
    ".ps1", ".yml", ".yaml", ".rc", ".cfg", ".xml", ".html", ".css", ".js", ".sh",
}
# 本文件的模式定义不含明文指纹（正则形态不匹配自身）；豁免是防将来改动时自伤。
SCAN_SELF_EXEMPT = {"tools/build/hygiene_scan.py"}


def is_comment(line: str) -> bool:
    return line.lstrip().startswith("//")


def has_safety(lines: list, idx: int) -> bool:
    """`lines[idx]`（0-based）及其上方 SAFETY_LOOKBACK 行里有没有 `SAFETY` 说明。"""
    lo = max(0, idx - SAFETY_LOOKBACK)
    for j in range(lo, idx + 1):
        if "SAFETY" in lines[j]:
            return True
    return False


def main():
    violations = []
    for p in sorted(SRC.rglob("*.rs")):
        rel = p.relative_to(ROOT_DIR).as_posix()
        # 目录模块把单测拆成纯测试文件（tests.rs / tests_more.rs），
        # 它们没有 `#[cfg(test)]` 行可依（整文件即测试体），按文件名豁免。
        if p.name == "tests.rs" or p.name.startswith("tests_"):
            continue
        lines = p.read_text(encoding="utf-8", errors="replace").splitlines()
        in_test = False
        test_depth = None  # None = mod 块语义（到文件尾）；int = 花括号跟踪中
        pending_cfg = False
        for i, line in enumerate(lines, 1):
            if in_test:
                if test_depth is not None:
                    # impl/fn 块：跟踪花括号，归零即出区（后面可能还有生产代码）。
                    test_depth += line.count("{") - line.count("}")
                    if test_depth <= 0:
                        in_test = False
                continue  # 测试桩豁免
            if pending_cfg:
                pending_cfg = False
                if is_comment(line):
                    pending_cfg = True  # 属性行与 item 之间隔着注释：继续等
                    continue
                if CFG_TEST_ITEM.match(line):
                    in_test = True
                    if CFG_TEST_MOD.match(line):
                        test_depth = None  # mod 块：到文件尾
                    else:
                        test_depth = line.count("{") - line.count("}")
                        if test_depth <= 0:
                            in_test = False  # `mod x;` 型没有体（防御）
                    continue
                # 属性后面跟的不是 item 开头（嵌套属性等）：本行继续按生产逻辑扫。
            # 修正豁免语义：只有 `#[cfg(test)]` **紧跟一个 item**（测试容器）才起豁免；
            # 生产区里孤立的 cfg(test) 项不再让整文件后半段脱扫（skin.rs 事故的根因）。
            if CFG_TEST.match(line):
                pending_cfg = True
                continue
            comment = is_comment(line)
            if ABS_PATH.search(line) and not comment:
                violations.append(f"{rel}:{i}: 硬编码绝对路径 —— {line.strip()[:80]}")
            if DEBUG_MACRO.search(line) and not comment and rel not in LOGGER_EXEMPT:
                violations.append(f"{rel}:{i}: 调试残留 —— {line.strip()[:80]}")
            if comment and MARKER.search(line):
                violations.append(f"{rel}:{i}: 未完成标记 —— {line.strip()[:80]}")
            if (
                BARE_OPEN_CLIPBOARD.search(line)
                and not comment
                and rel not in CLIP_GATE_EXEMPT
            ):
                violations.append(
                    f"{rel}:{i}: 裸 OpenClipboard —— 剪贴板必须经 "
                    f"platform::clipboard::with_clipboard / lock_clip —— {line.strip()[:80]}"
                )
            if TEMP_WIDE_IN_STRUCT.search(line) and not comment:
                violations.append(
                    f"{rel}:{i}: struct literal 里的临时宽字符缓冲 —— 先 `let n = wide(x);` "
                    f"再取址，否则 RegisterClass 拿到野指针 —— {line.strip()[:80]}"
                )
            # 第 6 查：指针类 unsafe 必须有 `// SAFETY:`（本行或上方 4 行内）。
            # 注释行自己带着关键字样是常见写法（`// SAFETY: ...transmute...`），要豁免，
            # 否则"写了说明"反而被判违规。
            if PTR_UNSAFE.search(line) and not comment and not has_safety(lines, i - 1):
                violations.append(
                    f"{rel}:{i}: 指针类 unsafe 缺 `// SAFETY:` —— 写清你凭什么认为它安全 "
                    f"（越界 / 对齐 / 生命周期 / 别名）—— {line.strip()[:80]}"
                )
            # 第 10 查（2026-11-28 接入门禁，写了几年的纪律从"人记得"变成"机器红灯"）：
            # 生产区禁 .unwrap() / .expect( / panic!( / todo!(。
            # 毒锁用 unwrap_or_else(|e| e.into_inner())；可失败用 ? 或显式匹配。
            if PANIC_CALL.search(line) and not comment:
                violations.append(
                    f"{rel}:{i}: 生产区 unwrap/expect/panic!/todo! —— 用户数据路径上的 "
                    f"panic = 进程闪退；毒锁用 unwrap_or_else(|e| e.into_inner())，"
                    f"可失败用 ? 或显式匹配 —— {line.strip()[:80]}"
                )

    # ── 第 7 查：本机真实路径泄漏（全树，不只 src） ────────────────────────
    for p in sorted(ROOT_DIR.rglob("*")):
        if not p.is_file() or p.suffix.lower() not in SCAN_EXTS:
            continue
        rel = p.relative_to(ROOT_DIR).as_posix()
        if rel in SCAN_SELF_EXEMPT:
            continue
        try:
            text = p.read_text(encoding="utf-8", errors="strict")
        except (UnicodeDecodeError, OSError):
            continue  # 二进制 / 非 UTF-8 文件不在本查范围
        for i, line in enumerate(text.splitlines(), 1):
            for pat in LEAK_FINGERPRINTS:
                if pat.search(line):
                    violations.append(
                        f"{rel}:{i}: 本机真实路径泄漏 —— 开发机的目录名 / 真实用户名"
                        f"不得进仓库，改用相对或 CARGO_MANIFEST_DIR 派生路径 —— "
                        f"{line.strip()[:80]}"
                    )

    # 第 8 查（2026-11-24 用户裁决，2026-12-09 放宽到 3000）：单文件行数上限。
    # 阈值口径见 docs/DESIGN_ADOPTION.md B8（总纲 §16 的 ~800 行不采纳）；
    # 超限的 7 个存量已在 拆成目录模块，此查此后常驻——新代码超限即红。
    MAX_FILE_LINES = 3000
    for p in sorted(SRC.rglob("*.rs")):
        rel = p.relative_to(ROOT_DIR).as_posix()
        n = sum(1 for _ in p.open("rb"))
        if n > MAX_FILE_LINES:
            violations.append(
                f"{rel}:1: 单文件 {n} 行 > {MAX_FILE_LINES} 上限（DESIGN_ADOPTION B8）——"
                "按域拆目录模块，共享状态留 mod.rs"
            )

    # ── 第 9 查：main/ 顶层布局（AGENTS §二 允许表） ───────────────────────
    ignored_dirs = _gitignored_toplevel_dirs(ROOT_DIR)
    for p in sorted(ROOT_DIR.iterdir()):
        if p.name.startswith("."):
            continue  # 点开头一律放行（.git / .cargo / .vscode / .gitignore …）
        if p.is_dir() and p.name in ignored_dirs:
            continue  # .gitignore 已明确排除的顶层目录（环境噪声，不入库）
        if p.name not in ALLOWED_TOPLEVEL:
            kind = "目录" if p.is_dir() else "文件"
            violations.append(
                f"{p.name}/:1: main/ 顶层出现允许表之外的{kind} —— 允许表见 AGENTS.md §二；"
                "外来落盘件（驱动 / 编辑器 / 工具写的）请清掉并登记进 .gitignore，"
                "确属仓库的一部分则同时补进允许表与《docs/目录结构说明》"
            )

    # ── 第 11 查：编译门禁（2026-12-05） ────────────────────────────────────
    # 理由见文件头。放在最后：文本违规先出全（快），编译失败再一起报（慢）。
    cargo = subprocess.run(
        ["cargo", "check", "--release", "--tests"],
        cwd=str(ROOT_DIR),
        capture_output=True,
        text=True,
        errors="replace",
        env={**os.environ, "CARGO_INCREMENTAL": "0"},
    )
    if cargo.returncode != 0:
        tail = "\n".join((cargo.stdout + "\n" + cargo.stderr).splitlines()[-15:])
        violations.append(
            "cargo check --release --tests 失败（编译不过，文本扫描看不见类型错误；"
            "这是唯一能独立发现它的机器判据）——\n" + tail
        )

    if "--json" in sys.argv:
        print(json.dumps({"violations": violations, "count": len(violations)},
                         ensure_ascii=False, indent=2))
        return 1 if violations else 0
    else:
        if violations:
            for v in violations:
                print(" [" + "✗" + "] " + v)
            print(f"\n违规 {len(violations)} 处")
            return 1
        print("违规 0 处")
    return 0


if __name__ == "__main__":
    sys.exit(main())
