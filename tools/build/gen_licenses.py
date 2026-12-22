"""Assemble the licence bundle that ships inside <project>\\build\\.

<project>\\build\\ is a *distributable* directory (exe + assets + config). For
licence compliance it must also be self-contained:

    LICENSE                 <- main\\assets\\licenses\\LICENSE                 (verbatim)
    licenses\\THIRD-PARTY-NOTICES.md
                            <- main\\assets\\licenses\\THIRD-PARTY-NOTICES.md  (verbatim)
    licenses\\*.txt        <- main\\assets\\licenses\\*.txt   (整目录随包，逐项核对见下)

`main\\assets\\licenses\\` 是许可原文的**仓库正本**目录，"有没有漏"这件事全部由脚本判定：

  * 我们主动声明的每一个**直接依赖**（= Cargo.toml 的 [dependencies] +
    [target.*.dependencies]）各有一份 `<包名>-<上游文件名>.txt`，由
    `gen_direct_dep_licenses.py --check` 核对它存在、且与 cargo registry 里的上游
    原件逐字节一致（缺 = 部署红）。加了依赖不补许可就会红——不再像过去那样
    只靠一份手写名单（2026-11-28 实测随包缺 6 个已编进 exe 的组件）。
  * 本地 path 依赖（windui）与素材许可（CC0）走 LICENSE_BUNDLE 那条显式核对，
    .3rdParty 在场时与上游原件逐字节比（上游换许可 = 部署红）。
  * 传递依赖的全文在 THIRD-PARTY-LICENSES.txt 里（gen_third_party_licenses.py），
    "两桶互斥 + 直接依赖单件齐备"由那个脚本自己核对。

This is the CurSeen equivalent of Pecia's `pecia_copy_licenses` CMake target
(an ALL target that runs on every build and uses copy_if_different so it is
idempotent). Step 6 (deploy) calls it, which is why `build\\` needs no manual
touch-up before shipping.

Notes
-----
* One-file-per-crate applies to the crates.io dependencies we declare ourselves
  (direct deps): each has `main\\assets\\licenses\\<crate>-<upstream file>.txt`, derived
  from Cargo.toml by gen_direct_dep_licenses.py and cross-checked byte-for-byte
  against the registry copy. The transitive ones are concatenated into
  `licenses/THIRD-PARTY-LICENSES.txt` by `gen_third_party_licenses.py` (called
  from here, so deploy needs no extra step). Both buckets together are the
  payload; THIRD-PARTY-NOTICES.md is the index. An index alone is not enough:
  MIT/Apache-2.0/BSD need the *text* to travel with the copy,
  and "it lives in the cargo registry cache" does not hold for a recipient
  without a Rust toolchain.
* The copying below IS a glob (main\\assets\\licenses\\*.txt -> build\\licenses\\), because
  every registration point is a future omission - that is exactly how six
  shipped components lost their texts. What stays explicit is the *upstream
  cross-check* mapping: source names differ per upstream (windui ships
  LICENSE-MIT + LICENSE-APACHE), so it is named rather than guessed - same
  lesson Pecia recorded ("注意上游文件名不统一").
* Idempotent: a file is only rewritten when its bytes differ.
* Exit code is 1 when a source is missing, so full.bat's step 6 fails loudly
  instead of silently shipping a build\\ without licences. (On a clean
  checkout this cannot happen: step 2 populates .3rdParty\\ first.)
"""

import os
import shutil
import subprocess
import sys

TOOLS = os.path.dirname(os.path.abspath(__file__))
MAIN = os.path.dirname(os.path.dirname(TOOLS))
ROOT = os.path.dirname(MAIN)

DEST = os.path.join(ROOT, "build")
DEST_LIC = os.path.join(DEST, "licenses")
REPORT = os.path.join(ROOT, "temp", "licenses_report.txt")

# 许可正本（仓库内）：main\assets\licenses\。
LIC_SRC = os.path.join(MAIN, "assets", "licenses")

# Files copied verbatim out of main\assets\licenses\ into build\.
# LICENSE sits at build\ root (the "what am I licensed under" entry point);
# NOTICES groups with the other third-party licence files in build\licenses\.
MAIN_FILES = [
    ("LICENSE", "本程序 AGPL-3.0 全文", True),
    ("THIRD-PARTY-NOTICES.md", "第三方组件清单 / 修改说明 / 分发义务", False),
]

# dest-name inside build\licenses\ <- source relative to the project root.
# Keep the dest name "<pkg>-<upstream-name>.txt" so it is obvious where it came
# from even after .3rdParty\ is gone.
# (nnnoiseless used to be here too; since 2026-09-28 it is a plain crates.io
#  dependency, so its COPYING is generated into main\\assets\\licenses\\ by
#  gen_direct_dep_licenses.py like every other direct dependency.)
LICENSE_BUNDLE = [
    # dest 名 / **仓内保真副本** / 说明 / 上游原件（用于逐字节核对，可为 None）
    # ★ windui 是我们**改过源码并分发**的本地 path 依赖：许可原文必须躺在仓库里，
    #   deploy 不能依赖一次 `2_download` 把 .3rdParty 拉回来才有得抄。
    #   .3rdParty 里若存在原件，这里逐字节核对——不一致就是"上游换许可了"，人工确认。
    ("windui-LICENSE-MIT.txt", "main/assets/licenses/windui-LICENSE-MIT.txt", "windui WINDUIVER (MIT)", "WINDUI/LICENSE-MIT"),
    ("windui-LICENSE-APACHE.txt", "main/assets/licenses/windui-LICENSE-APACHE.txt", "windui WINDUIVER (Apache-2.0)", "WINDUI/LICENSE-APACHE"),
    # 出厂声音素材（assets/Sounds/*.wav，Kenney UI Audio）的 CC0 原文。
    # CC0 本无署名义务，但随包带上全文是最干净的姿势（2026-09-29 用户要求）。
    ("CC0-1.0.txt", "main/assets/licenses/CC0-1.0.txt", "Kenney UI Audio (CC0 1.0)", None),
]


def _resolve_windui(root):
    """找到 .3rdParty 里最新的 wind-ui-rust-* 目录，返回 (目录名, 版本号)。"""
    import glob as _glob

    cands = sorted(_glob.glob(os.path.join(root, ".3rdParty", "wind-ui-rust-*")))
    if not cands:
        return None, None
    d = os.path.basename(cands[-1])
    return d, d[len("wind-ui-rust-"):]


def _same(a, b):
    """Byte-identical?"""
    if not (os.path.exists(a) and os.path.exists(b)):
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


def place(src, dst, lines, label):
    """copy_if_different; returns True on success, False when src is missing."""
    if not os.path.exists(src):
        lines.append(f"[MISSING] {label}: no source {src}")
        return False
    os.makedirs(os.path.dirname(dst), exist_ok=True)
    if _same(src, dst):
        lines.append(f"[ok]      {label}: unchanged ({os.path.getsize(src)} B)")
    else:
        shutil.copy2(src, dst)
        lines.append(f"[COPY]    {label}: {os.path.getsize(src)} B -> {dst}")
    return True


def main():
    lines = []
    ok = True

    # 1. our own licence + the notices file, straight out of main\
    for name, label, at_root in MAIN_FILES:
        target = os.path.join(DEST if at_root else DEST_LIC, name)
        ok &= place(os.path.join(LIC_SRC, name), target, lines, name + "  " + label)

    # 2. path 依赖的许可必须与**上游原件**逐字节核对（源仍是仓里那份保真副本）——
    #    .3rdParty 在场就比，内容不一致就 FAIL；缺失只是 SKIP（不假装核对过）。
    wdir, wver = _resolve_windui(ROOT)
    for dest_name, rel_src, label, upstream in LICENSE_BUNDLE:
        if wver:
            label = label.replace("WINDUIVER", wver)
        if not os.path.exists(os.path.join(ROOT, rel_src)):
            lines.append(f"[FAIL]    {dest_name}: 仓内正本缺失 {rel_src}")
            ok = False
        if not upstream:
            continue
        if wdir is None:
            lines.append(f"[SKIP]    {dest_name}: .3rdParty 里没有 wind-ui-rust-*，未核对上游（仓内副本已随包）")
            continue
        up = os.path.join(ROOT, upstream.replace("WINDUI", f".3rdParty/{wdir}"))
        repo = os.path.join(ROOT, rel_src)
        if not os.path.exists(up):
            lines.append(f"[FAIL]    {dest_name}: 上游原件缺失 {up}")
            ok = False
        elif not _same(up, repo):
            lines.append(
                f"[FAIL]    {dest_name}: 上游许可原文与仓内保真副本逐字节不一致 "
                "—— 上游换许可了？人工确认后再更新 main\\assets\\licenses\\"
            )
            ok = False
        else:
            lines.append(f"[ok]      {dest_name}: 与上游 {wdir} 原件逐字节一致")

    # 2c. **直接依赖**的许可正本（"我们主动用的每一个库"）——判据来自 Cargo.toml，
    #     不是这里的手写名单：加一个依赖，随包文本必须跟着有，否则部署当场红。
    rc = subprocess.run(
        [sys.executable, "-B", os.path.join(TOOLS, "gen_direct_dep_licenses.py"), "--check"],
        cwd=ROOT,
    ).returncode
    ok &= rc == 0
    lines.append(
        f"[{'ok' if rc == 0 else 'FAIL'}]      直接依赖许可正本: gen_direct_dep_licenses --check exit={rc}"
        + ("" if rc == 0 else "（跑 python tools/build/gen_direct_dep_licenses.py 补齐）")
    )

    # 2d. 整目录随包：新增一个包不必回来登记一次（登记点=漏签点，见 2c 的教训）。
    src_dir = os.path.join(MAIN, "assets", "licenses")
    for fn in sorted(os.listdir(src_dir)) if os.path.isdir(src_dir) else []:
        if not fn.endswith(".txt"):
            continue
        ok &= place(os.path.join(src_dir, fn), os.path.join(DEST_LIC, fn), lines, fn)

    # 2b. 依赖全集的权威清单随包：`THIRD-PARTY-LICENSES.txt` 说"完整依赖树见随包的
    #     licenses/Cargo.lock"，那句话必须有文件兑现（2.2.0 的 zip 里当时根本没有它）。
    ok &= place(
        os.path.join(MAIN, "Cargo.lock"),
        os.path.join(DEST_LIC, "Cargo.lock"),
        lines,
        "Cargo.lock  依赖全集（包名/版本/来源，许可正文覆盖范围的核对依据）",
    )

    # 3. the full licence texts of every crates.io component compiled into the exe.
    #    MIT / Apache-2.0 / BSD all require the text to travel with the copy —
    #    "it is in the cargo registry cache" does not satisfy that for a
    #    recipient without a Rust toolchain. THIRD-PARTY-NOTICES.md is the index,
    #    THIRD-PARTY-LICENSES.txt is the payload it points at.
    rc = subprocess.run(
        [sys.executable, "-B", os.path.join(TOOLS, "gen_third_party_licenses.py")],
        cwd=ROOT,
    ).returncode
    ok &= rc == 0
    lines.append(f"[{'ok' if rc == 0 else 'FAIL'}]      THIRD-PARTY-LICENSES.txt: gen_third_party_licenses exit={rc}")

    summary = f"LICENSES_OK={ok}  dest={DEST}"
    lines.append(summary)

    os.makedirs(os.path.dirname(REPORT), exist_ok=True)
    with open(REPORT, "w", encoding="utf-8") as f:
        f.write("\n".join(lines) + "\n")
    print("\n".join(lines))
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
