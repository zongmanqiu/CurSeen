r"""把**我们主动声明的直接依赖**的许可原文逐个收进 `main/assets/licenses/`（仓库正本）。

为什么要有这个脚本
------------------
`THIRD-PARTY-NOTICES.md` 第二节是"我们用了哪些库"的索引，`licenses/` 是正文。在这之前，
"哪些库算直接依赖"这件事只靠人在 `gen_third_party_licenses.py` 里手抄一份名单，于是它
**必然**会落后于 `Cargo.toml`：实测 2026-11-28 那一版随包文本缺了 6 个已编进 exe 的组件
（`nnnoiseless` 的 BSD-3-Clause、`flate2`、`native-tls`、`windows-core`、`resvg`、`usvg`）。
BSD-3-Clause 第三条要求再分发时保留免责声明，缺文本不是"不好看"而是**没尽义务**。

判据的来源是 `Cargo.toml` 本身，不是任何手抄名单：

  · 直接依赖 = `[dependencies]` + 全部 `[target.*.dependencies]` 里的条目；
  · 排除 `path = ` 依赖（`windui` 的原文走 `gen_licenses.py` 的 `.3rdParty` 逐字节核对，
    因为它不是 crates.io 上的原样版本）；
  · 排除 `[dev-dependencies]` / `[build-dependencies]`（不进发布产物）。

落盘形态：`assets/licenses/<包名>-<上游文件名>.txt`。上游文件名**极不统一**（`COPYING` /
`LICENSE` / `LICENSE.txt` / `LICENSE-MIT` / 小写 `license-mit`），这里逐个原样保留，
一眼能看出抄自哪个文件——同一条教训在 windui 上已经记过一次。

用法
----
  python tools/build/gen_direct_dep_licenses.py           # 写盘（只在字节不同时重写）
  python tools/build/gen_direct_dep_licenses.py --check    # 只核对，不写；不一致就 rc=1
  python tools/build/gen_direct_dep_licenses.py --json     # 机器可读（门禁与部署用它读数）

`--check` 是部署与门禁走的那条路：**deploy 不回写源码树**。仓里的正本缺了就是缺了，
报错让人去跑一次无参数的写法，而不是悄悄补一个文件进仓库。
"""

from __future__ import annotations

import json
import os
import sys
import tomllib

TOOLS = os.path.dirname(os.path.abspath(__file__))
MAIN = os.path.dirname(os.path.dirname(TOOLS))
ROOT = os.path.dirname(MAIN)
sys.path.insert(0, TOOLS)
# 本脚本可能被部署/用户直接以不带 -B 的 python 调用；导入同目录模块不能往仓库写 __pycache__。
sys.dont_write_bytecode = True

import gen_third_party_licenses as texts  # noqa: E402  复用同一套 registry 定位/文件匹配

LIC_DIR = os.path.join(MAIN, "assets", "licenses")

# 与"直接依赖"无关、但合法住在 assets/licenses/ 里的文件前缀（素材许可 + path 依赖）。
# path 依赖另有核对通道（gen_licenses.py 与 .3rdParty 逐字节比），这里不越权生成。
NON_CRATE_PREFIXES = ("CC0-", "windui-")


def direct_deps() -> tuple[list[str], dict[str, str]]:
    """从 Cargo.toml 读出直接依赖名集合，并带回被排除项的原因（供报告与门禁核对）。

    返回 (依赖名列表, 排除说明 dict)。排除必须是**有理由的**，不能是"忘了"。
    """
    with open(os.path.join(MAIN, "Cargo.toml"), "rb") as f:
        ct = tomllib.load(f)
    declared: dict[str, object] = dict(ct.get("dependencies", {}))
    for tgt in ct.get("target", {}).values():
        declared.update(tgt.get("dependencies", {}))
    skipped: dict[str, str] = {}
    out: list[str] = []
    for name, spec in declared.items():
        if isinstance(spec, dict) and spec.get("path"):
            skipped[name] = "path 依赖（正本在 .3rdParty，由 gen_licenses.py 核对）"
            continue
        if isinstance(spec, dict) and spec.get("optional"):
            # 可选依赖只在开了 feature 时才编进去——但"没编进去"这句话必须是当下的事实，
            # 一旦有代码在非 feature 路径上用它，这条排除就变成漏签。所以单独报出来让人复核。
            skipped[name] = "optional 依赖（需人工确认它是否进了发布产物）"
            continue
        out.append(name)
    return sorted(out), skipped


def same_bytes(a: str, b: str) -> bool:
    """两份文件逐字节相同？（任一边不在 = False，让调用方去区分"缺失"与"不一致"）"""
    if not (os.path.isfile(a) and os.path.isfile(b)):
        return False
    if os.path.getsize(a) != os.path.getsize(b):
        return False
    with open(a, "rb") as fa, open(b, "rb") as fb:
        while True:
            x, y = fa.read(1 << 16), fb.read(1 << 16)
            if x != y:
                return False
            if not x:
                return True


def owner_of(fname: str, deps: list[str]) -> str | None:
    """这份文本归哪个直接依赖？——**最长前缀**。

    `windows` 是 `windows-core` 的前缀，按短前缀会把别人的原文算到自己头上
    （门禁 `tests/docs_consistency.rs` 里同一件事用的是同一条规则）。
    """
    best = None
    for d in deps:
        if fname.startswith(d + "-") and (best is None or len(d) > len(best)):
            best = d
    return best

def expected_files(name: str, version: str) -> list[tuple[str, str]]:
    """(仓库内文件名, registry 源路径) —— 该包应有的许可文件。"""
    cdir = texts.find_crate_dir(name, version)
    if not cdir:
        return []
    out = []
    for p in texts.licence_files(cdir):
        base = os.path.basename(p)
        stem = base[:-4] if base.lower().endswith(".txt") else base
        out.append((f"{name}-{stem}.txt", p))
    return out


def upstream_label(src: str) -> str:
    """把 registry 绝对路径写成通用形态 `~/.cargo/registry/src/<mirror>/<pkg>-<ver>/<文件>`。

    报错文本会进日志；开发机的真实目录名 / 用户名不该出现在任何可被复制走的地方
    （与 hygiene_scan 第 7 查同一条口径）。
    """
    parts = os.path.normpath(src).split(os.sep)
    try:
        i = parts.index("src")
    except ValueError:
        return os.path.basename(src)
    return "~/.cargo/registry/src/" + "/".join(parts[i + 1 :])


def main() -> int:
    check = "--check" in sys.argv
    as_json = "--json" in sys.argv
    deps, skipped = direct_deps()
    versions = texts.lock_versions()

    report = {
        "mode": "check" if check else "write",
        "direct_deps": len(deps),
        "skipped": skipped,
        "files_ok": 0,
        "files_written": 0,
        "problems": [],
        "registry_absent": [],
    }

    for name in deps:
        ver = versions.get(name)
        if ver is None:
            report["problems"].append(f"{name}: Cargo.lock 里没有这个包")
            continue
        pairs = expected_files(name, ver)
        if not pairs:
            report["registry_absent"].append(f"{name} {ver}")
            # registry 缓存不在（换机 / 清缓存）时，仓里必须已经有正本，否则就是漏签。
            have = [
                f
                for f in (os.listdir(LIC_DIR) if os.path.isdir(LIC_DIR) else [])
                if owner_of(f, deps) == name and f.endswith(".txt")
            ]
            if not have:
                report["problems"].append(
                    f"{name} {ver}: registry 缓存无源码目录，且仓里没有它的许可正本"
                )
            else:
                report["files_ok"] += len(have)
            continue
        for dest_name, src in pairs:
            dst = os.path.join(LIC_DIR, dest_name)
            same = same_bytes(dst, src)
            if same:
                report["files_ok"] += 1
                continue
            if check:
                state = "与上游不一致" if os.path.exists(dst) else "仓里缺失"
                report["problems"].append(f"{dest_name}: {state}（源 {upstream_label(src)}）")
            else:
                os.makedirs(LIC_DIR, exist_ok=True)
                with open(src, "rb") as fi, open(dst + ".tmp", "wb") as fo:
                    fo.write(fi.read())
                os.replace(dst + ".tmp", dst)
                report["files_written"] += 1

    # 孤儿文件：曾经有、后来删了依赖，或名字写错了。留着就是"索引里没有的许可正文"。
    # 判据只看"能不能归到某个直接依赖"——不看本轮 registry 里算出了什么，否则在
    # 没有缓存的机器上仓里的正本会被全判成孤儿（假红，且与"仓内是正本"自相矛盾）。
    if os.path.isdir(LIC_DIR):
        for f in sorted(os.listdir(LIC_DIR)):
            if not f.endswith(".txt") or f.startswith(NON_CRATE_PREFIXES):
                continue
            if owner_of(f, deps) is None:
                report["problems"].append(f"{f}: 不属于任何直接依赖（孤儿文件，或包名拼错）")

    ok = not report["problems"]
    if as_json:
        report["ok"] = ok
        print(json.dumps(report, ensure_ascii=False, indent=2))
    else:
        print(
            f"直接依赖 {report['direct_deps']} 个（排除：{', '.join(skipped) or '无'}）"
            f"· 许可正本 {report['files_ok']} 份 · 本次写入 {report['files_written']} 份"
            f"· registry 缺包：{', '.join(report['registry_absent']) or '无'}"
        )
        for p in report["problems"]:
            print(" [x] " + p)
        print(f"DIRECT_DEP_LICENSES={'ok' if ok else 'FAIL'}  mode={report['mode']}")

    # 一条硬线：依赖一个都没解析出来 = 读 Cargo.toml 的方式错了，不是"这个项目没依赖"。
    if report["direct_deps"] == 0:
        print(" [x] Cargo.toml 里一个直接依赖都没读到 —— 判据失效，不能算通过")
        return 1
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
