#!/usr/bin/env python3
"""生成宿主更新清单 update.json（版本 / HISTORY 当前段 / 双镜像 zip 地址）。

清单里**不记哈希**（2026-11-09 用户口径）：更新只校验**版本号**与**包文件名**，
下载到的 zip 不做字节级校验。所以这里除了版本号，唯一有约束力的就是地址末段必须
等于 `CurSeen_<版本>.zip`。

用法（在 main/ 下）：
    python tools/build/gen_update_json.py --version 2.1.0 --zip ../build/release/CurSeen_2.1.0.zip
    python tools/build/gen_update_json.py --version 2.1.0 --zip ... --out ../docs/update.json

`--zip` 只用来确认"这个版本的包确实打好了"（存在即可），不参与任何计算。
默认输出到 main/docs/update.json，并在仓库根同时写一份更新内容相同的 `update.json`：
2.4.0 及更早版本的客户端写死读取根路径，迁到 docs/ 后必须保留这个兼容镜像，否则旧版
永远拉不到新清单。根镜像只给旧版更新器读取，不进发行包，也不替代 docs/ 正本。
`notes` 只取 docs/HISTORY.md 里 `## <version>`（允许 `（日期）` 后缀）到下一个 `## ` 或 `---` 之前，
不把整份 HISTORY 塞进客户端弹窗。
"""

import argparse
import json
import re
import sys
from datetime import date
from pathlib import Path
from typing import Optional

ROOT = Path(__file__).resolve().parent.parent.parent
HISTORY = ROOT / "docs" / "HISTORY.md"
CARGO_TOML = ROOT / "Cargo.toml"
DOCS_UPDATE = ROOT / "docs" / "update.json"
LEGACY_UPDATE = ROOT / "update.json"
VERSION_RE = re.compile(r"^\d+(\.\d+)*$")


def fail(msg: str) -> None:
    print(f"[x] {msg}", file=sys.stderr)
    sys.exit(1)


def cargo_package_version() -> str:
    """Cargo.toml 的 [package].version 是版本号唯一正本（发行脚本不自带第二份）。"""
    text = CARGO_TOML.read_text(encoding="utf-8-sig")
    section = re.search(r"(?ms)^\[package\](.*?)(?=^\[|\Z)", text)
    if not section:
        fail(f"Cargo.toml 缺少 [package] 段：{CARGO_TOML}")
    m = re.search(r'(?m)^version\s*=\s*"([^"]+)"', section.group(1))
    if not m:
        fail(f"Cargo.toml 的 [package] 段没有 version：{CARGO_TOML}")
    return m.group(1)


def require_version_matches_cargo(version: str) -> None:
    """--version 必须等于 Cargo.toml：版本号会进清单与双源下载地址，错了不可逆。"""
    cargo = cargo_package_version()
    if version != cargo:
        fail(
            f"--version {version} 与 Cargo.toml [package].version {cargo} 不一致；"
            "版本号唯一正本是 Cargo.toml，先改它再生成清单"
        )


# 更新说明的 Markdown 子集边界（与 `src/ui/md_rich.rs` 的解析器一一对应）：
# 子集 = `#{1,6}` 标题 + `- ` 列表（2 空格缩进）+ `**粗体**` + `` `行内码` `` +
# `> ` 引用 + 独占一行 `---`。出现子集外语法就**在这里红**——否则它会被 md_rich
# 按原文显示出来而没人知道（要么在 md_rich 补规则，要么改写 notes）。
_FORBIDDEN = [
    ("链接", re.compile(r"\[[^\]]*\]\([^)]*\)")),
    ("图片", re.compile(r"!\[[^\]]*\]\(")),
    ("表格", re.compile(r"^\s*\|")),
    ("围栏代码", re.compile(r"^\s*```")),
    ("有序列表", re.compile(r"^\s*\d+\.\s")),
]
_ITALIC_STAR = re.compile(r"\*(?!\*)")
_ITALIC_UNDER = re.compile(r"(?<![A-Za-z0-9_])_[^_\s][^_]*_(?![A-Za-z0-9_])")


def _find_tick_run(line: str, start: int, n: int) -> Optional[int]:
    """在 `line[start..]` 里找长度**恰好为 `n`** 的反引号游程的起始下标。"""
    i = start
    while i < len(line):
        if line[i] != "`":
            i += 1
            continue
        run = 1
        while i + run < len(line) and line[i + run] == "`":
            run += 1
        if run == n:
            return i
        i += run
    return None


def strip_inline_code(line: str) -> str:
    """把行内码区间换成空格；配对规则与 `src/ui/md_rich.rs` 一致。

    n 枚连续反引号只由**恰好 n 枚**的下一段游程闭合；找不到闭合就按字面留下
    （md_rich 对落单游程也是原样输出）。旧写法 `` `[^`]*` `` 只认单反引号，
    双反引号代码里的 `*` / 链接会漏到码外被误报。

    用空格占位而不是删除：删掉会让两侧文字粘在一起（`` `[a]`(x) `` 会拼出一个
    并不存在的链接），空格不会制造新语法。
    """
    out = []
    i = 0
    while i < len(line):
        if line[i] != "`":
            out.append(line[i])
            i += 1
            continue
        n = 1
        while i + n < len(line) and line[i + n] == "`":
            n += 1
        close = _find_tick_run(line, i + n, n)
        if close is None:
            out.append(line[i:i + n])
            i += n
            continue
        out.append(" ")
        i = close + n
    return "".join(out)


def lint_notes(notes: str) -> None:
    """notes 里出现 md_rich 子集外的语法就 fail（带行号与原文片段）。"""
    for n, line in enumerate(notes.splitlines(), 1):
        # 围栏在"剥行内码"之前查：三个反引号会被行内码词法当成一对空 span 吃掉
        if re.match(r"^\s*```", line):
            fail(
                f"HISTORY 第 {n} 行用了子集外语法（围栏代码）：{line.strip()[:80]}\n"
                f"    md_rich 会按原文显示——在 src/ui/md_rich.rs 补规则，或改写这一行"
            )
        # 再剥掉行内码（里面写什么都是字面）和成对的 ** 粗体
        stripped = strip_inline_code(line).replace("**", "")
        for name, pat in _FORBIDDEN:
            if pat.search(stripped):
                fail(
                    f"HISTORY 第 {n} 行用了子集外语法（{name}）：{line.strip()[:80]}\n"
                    f"    md_rich 会按原文显示——在 src/ui/md_rich.rs 补规则，或改写这一行"
                )
        if _ITALIC_STAR.search(stripped) or _ITALIC_UNDER.search(stripped):
            fail(
                f"HISTORY 第 {n} 行用了斜体（子集外）：{line.strip()[:80]}\n"
                f"    md_rich 会按原文显示——改写为普通文字或加粗"
            )


def history_notes(version: str) -> str:
    text = HISTORY.read_text(encoding="utf-8")
    # `## 2.1.0（2026-10-30）` 或 `## 2.1.0`；下一节标题或分隔线为止。
    pat = re.compile(
        rf"(?ms)^## {re.escape(version)}(?:\s*（[^）]*）)?\s*\n(.*?)(?=^## |^---\s*$|\Z)"
    )
    m = pat.search(text)
    if not m:
        fail(f"docs/HISTORY.md 缺少 `## {version}` 段（先按发布清单压缩本版历史）")
    notes = m.group(1).strip()
    if not notes:
        fail(f"docs/HISTORY.md 的 `## {version}` 段是空的")
    lint_notes(notes)
    return notes


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--version", required=True, help="发布版本号，如 2.1.0")
    ap.add_argument("--zip", required=True, help="对应的 CurSeen_<version>.zip（只确认存在）")
    ap.add_argument(
        "--published",
        default=date.today().isoformat(),
        help="发布日期（默认今天，ISO 形式）",
    )
    ap.add_argument("--out", default=str(DOCS_UPDATE), help="输出路径（默认正本；自动同步根目录旧版兼容镜像）")
    args = ap.parse_args()

    version = args.version.strip()
    if not VERSION_RE.match(version):
        fail(f"版本号不合法：{version}")
    require_version_matches_cargo(version)
    zip_path = Path(args.zip)
    if not zip_path.is_file():
        fail(f"zip 不存在：{zip_path}")
    name = f"CurSeen_{version}.zip"
    data = {
        "version": version,
        "published": args.published,
        "notes": history_notes(version),
        "urls": {
            "gitee": f"https://gitee.com/qiuzongman/curseen/releases/download/{version}/{name}",
            "github": f"https://github.com/zongmanqiu/CurSeen/releases/download/{version}/{name}",
        },
    }
    out = Path(args.out)
    out.parent.mkdir(parents=True, exist_ok=True)
    text = json.dumps(data, ensure_ascii=False, indent=2) + "\n"
    # 按字节写：Windows 文本模式会把 \n 翻成 \r\n，而 .gitattributes 要求 *.json 为 LF。
    payload = text.encode("utf-8")
    out.write_bytes(payload)
    written = [out]
    # 2.4.0 的更新器读 `<分支>/update.json`；只有写 docs 正本时才补根镜像，
    # `--out assets/cache/update.json` 或探针临时输出绝不反写仓库。
    if out.resolve() == DOCS_UPDATE.resolve():
        LEGACY_UPDATE.write_bytes(payload)
        written.append(LEGACY_UPDATE)
    print(f"已生成 {'、'.join(str(p) for p in written)}（{version}，{name}）")


if __name__ == "__main__":
    main()
