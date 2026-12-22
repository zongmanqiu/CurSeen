"""Generate build/licenses/THIRD-PARTY-LICENSES.txt — the **full licence texts**
of every third-party component that is compiled into the shipped binary.

Why this file exists
--------------------
MIT / Apache-2.0 / BSD-3-Clause all require the copyright notice **and** the
licence text to travel with every distributed copy. "The text is in the cargo
registry cache" does NOT satisfy that: the recipient is not assumed to have a
Rust toolchain. Listing name/version/licence in THIRD-PARTY-NOTICES.md is the
*index*; this file is the *payload* the index points at.

The local path dependency (windui) keeps its own verbatim files in the same
directory (see gen_licenses.py) — it ships upstream files as-is and is not
reproduced here to avoid duplicate copies.

Scope (2026-11-28 起)：**本文件只装传递依赖**（`COMPONENTS` 里点名那几个）。每一个
**直接依赖**——我们在 `Cargo.toml` 里主动声明的那些库——由 `gen_direct_dep_licenses.py`
从 `Cargo.toml` 派生成 `main/assets/licenses/<包名>-<上游文件名>.txt` 逐包单独随包。之前它们
挤在本文件里、靠一份手写名单维护，而那份名单与 `Cargo.toml` 之间没有任何机器在读，
结果实测漏了 6 个已编进 exe 的组件。`build_text()` 现在会把"两桶互斥 + 直接依赖单件
齐备"当硬错报出来。完整依赖树是 `Cargo.lock`（随包），也就是文件头说的那句。

Inputs: `main/Cargo.lock` (exact versions) + the cargo registry cache
(`~/.cargo/registry/src/<mirror>/<crate>-<version>/`). Both are present on any
machine that can build this project — compiling requires them.

Idempotent: rewritten only when the bytes differ.
"""

from __future__ import annotations

import glob
import os
import sys
import tomllib

# 同目录许可脚本会互相导入；禁止字节码缓存落进 main/tools/build/。
sys.dont_write_bytecode = True

TOOLS = os.path.dirname(os.path.abspath(__file__))
MAIN = os.path.dirname(os.path.dirname(TOOLS))
ROOT = os.path.dirname(MAIN)

OUT = os.path.join(ROOT, "build", "licenses", "THIRD-PARTY-LICENSES.txt")
LOCK = os.path.join(MAIN, "Cargo.lock")

# 传递依赖（**点名收录**的那些）：(crate, 人类可读用途, 上游主页)。
#
# ★ 2026-11-28 分桶：直接依赖的原文不再出现在这里——它们每包一份、逐字躺在仓库
#   `main/assets/licenses/<包名>-<上游文件名>.txt` 里（由 `gen_direct_dep_licenses.py` 从
#   `Cargo.toml` 派生）。理由不是好看：原来这份手写名单和 `Cargo.toml` 之间**没有任何
#   机器在读**，于是它悄悄落后了，实测随包缺 6 个已编进 exe 的组件（nnnoiseless 的
#   BSD-3-Clause、flate2、native-tls、windows-core、resvg、usvg）。名单归名单、清单归
#   清单，迟早出一样的洞。这里剩下的条目必须都是**真传递依赖**，`main()` 会核对这一点。
#
# 顺序 = THIRD-PARTY-NOTICES.md 第二节里点名传递依赖的先后。
COMPONENTS = [
    ("lua-src", "Lua 5.4 源码（mlua vendored）", "https://www.lua.org"),
    ("native-tls", "TLS 后端（经 ureq，Windows 侧落到 schannel）",
     "https://github.com/sfackler/rust-native-tls"),
    ("usvg", "SVG 解析（经 resvg）", "https://github.com/RazrFalcon/usvg"),
    ("tiny-skia", "CPU 软渲染光栅化（经 windui / resvg）", "https://github.com/linebender/tiny-skia"),
    ("toml", "TOML 解析（经 windui）", "https://github.com/toml-rs/toml"),
    ("easyfft", "FFT（经 nnnoiseless）", "https://github.com/nvllz/easyfft"),
    ("once_cell", "一次性初始化（经 nnnoiseless）", "https://github.com/matklad/once_cell"),
]

# File-name patterns that hold a licence text inside a crate source dir.
LIC_GLOBS = ("LICENSE*", "LICENCE*", "COPYING*", "UNLICENSE*")

HEADER_TMPL = """第三方组件许可全文（THIRD-PARTY-LICENSES.txt）

本文件随 CurSeen 发布包分发，收录**编进 exe 的第三方组件的许可原文**。
MIT / Apache-2.0 / BSD-3-Clause 等许可都要求"副本中保留版权声明与许可全文"，
`THIRD-PARTY-NOTICES.md` 只是索引（组件 / 版本 / 许可 / 上游），**本文件才是那份索引
指向的正文**。

· **本文件只装传递依赖**（下表点名的 {transitive} 个包）。我们自己声明的直接依赖
  ——也就是"主动使用的库"——共 {direct} 个，原文**逐包单独成文件**放在本目录
  （`<包名>-<上游文件名>.txt`，由 `main/tools/build/gen_direct_dep_licenses.py` 从
  `Cargo.toml` 派生），这里不重复收录；本地 path 依赖 `windui` 的原文同样在独立文件里。
· 完整依赖树见**随包的 `licenses/Cargo.lock`**（那里是权威的全集，{total_pkgs} 个包）。
  本文件没逐个收录正文的其余传递依赖，其许可类型与版本都在那份清单可查。
· CurSeen 自身以 GNU AGPL-3.0 授权，全文见同级的 `LICENSE`。
· 本文件由 `main/tools/build/gen_third_party_licenses.py` 从 `Cargo.lock` + cargo registry
  缓存生成，**不要手改**——改了会在下次部署被覆盖。

════════════════════════════════════════════════════════════════════════════════
"""


def direct_dep_names() -> list[str]:
    """我们主动声明的直接依赖（排除 path 依赖）——判据来自 `Cargo.toml`，不是手抄名单。

    延迟导入：`gen_direct_dep_licenses` 在模块级用本文件定位 registry，反向在函数里取
    才不成环。
    """
    import gen_direct_dep_licenses as direct

    deps, _skipped = direct.direct_deps()
    return deps



def lock_versions() -> dict[str, str]:
    """crate name -> exact version, from Cargo.lock (the authoritative tree)."""
    with open(LOCK, "rb") as f:
        data = tomllib.load(f)
    out: dict[str, str] = {}
    for pkg in data.get("package", []):
        out[pkg["name"]] = pkg["version"]
    return out


def find_crate_dir(name: str, version: str) -> str | None:
    """Locate the extracted crate source in whichever registry mirror has it."""
    for base in glob.glob(os.path.expanduser("~/.cargo/registry/src/*")):
        cand = os.path.join(base, f"{name}-{version}")
        if os.path.isdir(cand):
            return cand
    return None


def licence_files(crate_dir: str) -> list[str]:
    """Every licence-looking file in the crate root (sorted, deduped)."""
    found: list[str] = []
    for pat in LIC_GLOBS:
        found.extend(glob.glob(os.path.join(crate_dir, pat)))
    return sorted(set(p for p in found if os.path.isfile(p)))


def build_text(versions: dict[str, str]) -> tuple[str, list[str]]:
    """拼出大文件正文，并顺带核对"两桶互斥 + 直接依赖单件齐备"这两条线。"""
    missing: list[str] = []
    direct = direct_dep_names()
    header = HEADER_TMPL.format(
        transitive=len(COMPONENTS), direct=len(direct), total_pkgs=len(versions)
    )
    parts = [header]
    # 桶必须互斥：直接依赖已在独立文件里，重复收录是冗余；反向漏了则是缺签。
    overlap = [n for n, _l, _h in COMPONENTS if n in direct]
    if overlap:
        missing.append(
            "COMPONENTS 里出现了直接依赖（应由 main/assets/licenses/<包名>-*.txt 承担）: "
            + ", ".join(overlap)
        )
    # 每个直接依赖必须在 main/assets/licenses/ 里有原文——本文件不收录它，但它必须随包。
    lic_dir = os.path.join(MAIN, "assets", "licenses")
    present = os.listdir(lic_dir) if os.path.isdir(lic_dir) else []
    for name in direct:
        if not any(f.startswith(f"{name}-") and f.endswith(".txt") for f in present):
            missing.append(
                f"{name}: main/assets/licenses/ 里没有它的许可原文——跑一次 "
                "python tools/build/gen_direct_dep_licenses.py 补齐"
            )
    for name, label, home in COMPONENTS:
        ver = versions.get(name)
        if ver is None:
            missing.append(f"{name}: Cargo.lock 里没有这个包")
            continue
        cdir = find_crate_dir(name, ver)
        if cdir is None:
            missing.append(f"{name} {ver}: registry 缓存里没有源码目录")
            continue
        files = licence_files(cdir)
        if not files:
            missing.append(f"{name} {ver}: 源码目录里没有许可文件")
            continue
        parts.append(f"\n{'─' * 84}\n{name} {ver}   —   {label}\n{home}\n{'─' * 84}\n")
        for p in files:
            body = open(p, encoding="utf-8", errors="replace").read().strip("\n")
            parts.append(f"\n### {os.path.basename(p)}\n\n{body}\n")
    return "\n".join(parts), missing


def main() -> int:
    if not os.path.exists(LOCK):
        print(f"[MISSING] Cargo.lock: {LOCK}")
        return 1
    versions = lock_versions()
    text, missing = build_text(versions)

    os.makedirs(os.path.dirname(OUT), exist_ok=True)
    old = None
    if os.path.exists(OUT):
        old = open(OUT, encoding="utf-8", errors="replace").read()
    if old == text:
        print(f"[ok]      THIRD-PARTY-LICENSES.txt: unchanged ({len(text.encode('utf-8'))} B)")
    else:
        with open(OUT, "w", encoding="utf-8", newline="") as f:
            f.write(text)
        print(f"[WRITE]   THIRD-PARTY-LICENSES.txt: {len(text.encode('utf-8'))} B -> {OUT}")

    for m in missing:
        print(f"[MISSING] {m}")
    print(f"LICENSE_TEXTS_OK={not missing}  dest={OUT}")
    return 0 if not missing else 1


if __name__ == "__main__":
    sys.exit(main())
