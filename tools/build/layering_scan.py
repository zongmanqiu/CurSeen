"""分层依赖体检（只读）——对齐 AGENTS.md 第三节的强制分层。

用法：
  python tools/build/layering_scan.py            # 常规输出：违规清单 + 汇总
  python tools/build/layering_scan.py --json     # 机器可读：违规明细 JSON

分层（低 → 高）：core → platform → scripting → modules → update → app → ui → runtime
规则：
  1. 高层可知道低层，低层**不得**知道高层（目标层 > 本层 → 违规）。
  2. `core` 与 `modules` **禁用** `windui` / `windows` crate（可测性的根基）。
退出码：0 = 「违规 0 处」；1 = 有违规。

本脚本只做静态字符串扫描，不引第三方正则库。规则 1 查**两种形态**：
  - `use crate::<X>` 直引（行首判定）；
  - **内联全限定路径** `crate::<X>::item`（2026-11-28 接入——core/image.rs 曾用签名引用
    `platform::display::ScreenRect`、platform/input/mouse.rs 曾读 `runtime::PEN_ACTIVE`，
    都靠内联路径逃过了行首判定；外部审计两度点名）。
    测试区豁免（`#[cfg(test)]` 门控的 mod / impl / fn，及整文件 tests_*.rs）：
    跨层对拍钉契约是测试的正当用法（core/config 用 runtime::snap::PIN_RING_CAP 对拍）。
"""
import json
import pathlib
import re
import sys

# GBK 控制台打印「✗」会 UnicodeEncodeError（同 hygiene_scan / deploy.py 先例）。
if hasattr(sys.stdout, "reconfigure"):
    sys.stdout.reconfigure(encoding="utf-8", errors="replace")

# 层名 → 层序（数字越大越高层）。与《目录结构说明.md》第三节一一对应。
LAYER_ORDER = {
    "core": 0,
    "platform": 1,
    "scripting": 2,
    "modules": 3,
    "update": 4,
    "app": 5,
    "ui": 6,
    "runtime": 7,
}

# 这些顶层模块允许被 `use crate::` 引用（lib.rs / main.rs 的装配代码，不判层）。
# 其它一律按 LAYER_ORDER 判。
ROOT_DIR = pathlib.Path(__file__).resolve().parent.parent.parent  # <main>/src 的父级
SRC = ROOT_DIR / "src"

# core 与 modules 禁用的外部 crate（裸调用，可测试性红线）。
BARRED_CRATES = {"windui", "windows"}
BARRED_LAYERS = {0, 3}  # core=0, modules=3

# 内联全限定路径：`crate::<顶层模块>::`。只认路径段边界（后面跟 `::` 或 ` ` 或行尾），
# 避免把 `crate::core_extra` 这类更长标识符误切出 core。
FQ_PATH = re.compile(
    r"crate::(core|platform|scripting|modules|update|app|ui|runtime)(?:::|\b)"
)

# `#[cfg(test)]` 判定（与 hygiene_scan 同款语义：mod 块到文件尾，impl/fn 花括号跟踪）。
CFG_TEST_ATTR = re.compile(r"^\s*#\[cfg\(test\)\]")
CFG_TEST_ITEM = re.compile(
    r"^\s*(pub(\([^)]*\))?\s+)?(?:mod|impl|fn|struct|enum|trait|static|const)\b"
)


def file_layer(rel: str):
    """取 `src/<X>/.../f.rs` 的第一个路径段 → 层名 → 层序。非分层文件返回 None。"""
    parts = rel.replace("\\", "/").split("/")
    if not parts:
        return None
    name = parts[0]
    idx = LAYER_ORDER.get(name)
    return idx if idx is not None else None


def iter_rs():
    for p in sorted(SRC.rglob("*.rs")):
        yield p


def scan_uses(body: str):
    """抓所有 `use crate::<X>` 的目标模块名（同一行可多段，兼容 `use crate::{a, b}`）。"""
    out = []
    for line in body.splitlines():
        s = line.strip()
        if not s.startswith("use crate::"):
            continue
        rest = s[len("use crate::"):]
        # 掐掉行尾分号
        rest = rest.split(";")[0].split(" as ")[0].strip()
        # `use crate::{a, b}` vs `use crate::a::…`
        if rest.startswith("{"):
            rest = rest[1:]
        if "}" in rest:
            rest = rest.split("}")[0]
        for item in rest.split(","):
            item = item.strip()
            if not item:
                continue
            name = item.split("::")[0]
            if name:
                out.append(name)
    return out


def strip_line_comments(body: str) -> str:
    """去掉 `//` 行注释（含 `//!` / `///`），用于"全限定路径"判定。

    只做行注释：本仓库没有把 `windui::` 写进块注释的用法，真出现时宁可误报也不要漏报。
    """
    return "\n".join(line.split("//", 1)[0] for line in body.splitlines())


def main():
    violations = []
    for p in iter_rs():
        rel = p.relative_to(SRC.parent).as_posix()
        fl = file_layer(str(p.relative_to(SRC)))
        if fl is None:
            continue  # src 根下的单文件（如 lib.rs 分支）不判
        body = p.read_text(encoding="utf-8", errors="replace")
        lines = body.splitlines()
        for target in scan_uses(body):
            t_idx = LAYER_ORDER.get(target)
            if t_idx is None:
                continue  # 非顶层模块 crate（如 crate::core::x 的 core 已覆盖）
            if t_idx > fl:
                violations.append(
                    f"{rel}: `use crate::{target}` —— 低层({list(LAYER_ORDER)[fl]})"
                    f"不得引用高层({target})"
                )
        # ── 规则 1 之形二：内联全限定路径（测试区豁免，剥行注释防文档性提及） ──
        is_test_file = p.name == "tests.rs" or p.name.startswith("tests_")
        if not is_test_file:
            in_test = False
            test_depth = None
            pending_cfg = False
            for i, line in enumerate(lines, 1):
                code = line.split("//", 1)[0]  # 剥行注释：文档里提到路径不算
                if in_test:
                    if test_depth is not None:
                        test_depth += code.count("{") - code.count("}")
                        if test_depth <= 0:
                            in_test = False
                    continue
                if pending_cfg:
                    pending_cfg = False
                    if not code.strip():
                        pending_cfg = True
                        continue
                    if CFG_TEST_ITEM.match(code):
                        in_test = True
                        if re.match(r"^\s*(pub(\([^)]*\))?\s+)?mod\b", code):
                            test_depth = None  # mod 块：到文件尾
                        else:
                            test_depth = code.count("{") - code.count("}")
                            if test_depth <= 0:
                                in_test = False
                        continue
                if CFG_TEST_ATTR.match(line):
                    pending_cfg = True
                    continue
                for m in FQ_PATH.finditer(code):
                    tgt = m.group(1)
                    if LAYER_ORDER[tgt] > fl:
                        violations.append(
                            f"{rel}:{i}: 内联 `crate::{tgt}::` —— 低层"
                            f"({list(LAYER_ORDER)[fl]})不得引用高层({tgt})"
                        )

        # core 与 modules 禁引外部 crate（**含全限定路径**：`let t = windui::render::…`）
        # ★ 旧版只认 `use windui::`，于是 `src/modules/virtual_keyboard/tests.rs`
        #   里那条 像素测试用全限定路径绕过了门禁多年（审计发现）。
        #   这里先剥行注释再判：注释里提到 crate 名不该算违规。
        if fl in BARRED_LAYERS:
            code = strip_line_comments(body)
            for word in BARRED_CRATES:
                # 只认“路径起点”的 crate 名：`std::os::windows::fs::…` 里的 windows
                # 是 std 的模块名，不是 windows crate；旧实现用裸子串判定，会把它误报。
                if re.search(rf"(?<![\w:]){re.escape(word)}::", code) or \
                        re.search(rf"^\s*use {re.escape(word)}\s*;", code, re.M):
                    violations.append(
                        f"{rel}: {list(LAYER_ORDER)[fl]} 层禁引外部 crate `{word}`"
                    )

    if "--json" in sys.argv:
        print(json.dumps({"violations": violations, "count": len(violations)},
                         ensure_ascii=False, indent=2))
        return 1 if violations else 0
    else:
        if violations:
            for v in violations:
                print(" [" + "✗".center(1) + "] " + v)
            print(f"\n违规 {len(violations)} 处")
            return 1
        print("违规 0 处")
    return 0


if __name__ == "__main__":
    sys.exit(main())
