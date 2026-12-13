"""按需跑门禁：只验你刚改的那一块，而不是每次都把上千条全过一遍。

★ 先说清楚**省的是哪一头**（本机实测，2026-09-22）：
  - **上千条测试本身只跑几秒**（`cargo test --release --lib` 的输出里
    "finished in 1.04s"）。所以"少跑几条测试"省下的是**毫秒级**，不是分钟级。
  - 真正的开销是**编译**：改一个 .rs 后 cargo 要重编整个 crate（149 个文件）
    ≈ **1m12s**。加过滤**挡不住**这笔开销。
  - 于是"按需检验"的真实价值是**信号**（改哪验哪、失败列表短、不会被无关用例的
    噪声淹掉），而不是省时间。
  - 真正省时间的两件事：① `build.rs` 里 `rerun-if-changed` 指向不存在的路径会让
    **每次** cargo 调用都全量重编（已修，零改动从 1m12s 降到 1.7s）；
    ② 改完一批再编一次，不要"改一行编一次"。

用法：
  python build/gate.py                     # 全量（默认；含集成测试——docs_consistency 住 tests/）
  python build/gate.py paths key_display   # 只跑这两组
  python build/gate.py --list              # 看有哪些组
  python build/gate.py --check             # 只做类型检查（cargo check --release --tests）
"""

import os
import re
import subprocess
import sys
import time

# 本脚本在 `<项目>/main/build/` 下：上一级就是 crate 根（别写成 dirname(dirname(...))，
# 那样会得到 `main/main`，subprocess 直接 WinError 267 目录名称无效）。
TOOLS = os.path.dirname(os.path.abspath(__file__))
CRATE = os.path.dirname(TOOLS)

# 组名 → libtest 过滤子串。按**改动点**分组，一组就是一"你刚碰过的东西"。
TEST_RESULT_RE = re.compile(
    r"^test result:.*?\b(\d+) passed;\s*(\d+) failed;\s*(\d+) ignored;"
)

AREAS = {
    "paths": "core::paths",          # 便携路径 / 目录解析
    "config": "core::config",        # 配置字段、默认值、卡片 id
    "sfx": "ui::sfx",                # 音效目录/候选表/显示
    "keysound": "key_sound",         # 击键音效模块
    "keydisp": "key_display",        # 击键回显（含鼠标按键）
    "vk": "virtual_keyboard",        # 虚拟键盘
    "trail": "trail",                # 鼠标拖尾
    "hover": "hover",                # 悬浮标
    "magnifier": "magnifier",        # 画中画 / 全屏放大
    "record": "recorder",            # 录制链路（platform::recorder；2026-11-28 由 "recording" 修正——
                                     # 旧值匹配不到任何测试名，这一组实际恒跑 0 条）
    "gif": "gif_trim",               # GIF 裁剪 / 选区
    "mp4": "mp4_trim",               # MP4 时间裁剪
    "audio": "audio_capture",        # 音频采集
    "sticky": "sticky_note",         # 便签
    "pip": "capture_share",          # 录制合成通道
    "clipboard": "clipboard",        # 剪贴板 / 历史面板
    "image": "core::image",          # 位图容器与图像处理
    "runtime": "runtime::",          # 帧驱动 / 输入门
    "layout": "layout",              # 面板布局
    "script": "script",              # Lua 脚本宿主
    "pet": "keyboard_pet",           # 键盘桌宠（2026-12-12 补：改桌宠后可按域跑）
    # ★ 2026-12-13 全项目审计补：以下高风险域此前无对应组，改到只能 `python gate.py --all`
    # 才知道结果，或干脆没有过滤器漏跑。前缀均已对照 `cargo test --lib -- --list` 核实。
    "drawing": "modules::drawing",   # 画板（111 条）——此前无组
    "update": "update::",            # 更新/安装/校验（39 条，含 installer 12）——此前无组
    "app": "app::",                  # 托盘/热键/启动（2 条）——此前无组
    "screenshot": "screenshot",      # 截图（11 条）——此前无组
    "aichat": "ai_chat",             # AI 对话（21 条）——此前无组
    "core_misc": "core::",           # core 兜底（gif_enc/hotkeys/... 除 paths/config/image 外）——
                                     # 注意 paths/config/image 已有专属组，core_misc 会并集覆盖之，
                                     # 用于"改了 core 其它文件"时的粗跑；按需改用专属组更精准。
}


def run(args, label, require_test_results=False):
    t0 = time.time()
    r = subprocess.run(args, cwd=CRATE, capture_output=True, text=True,
                       errors="replace", env={**os.environ, "CARGO_INCREMENTAL": "0"})
    dt = time.time() - t0
    passed = failed = ignored = 0
    result_lines = 0
    for line in (r.stdout + "\n" + r.stderr).splitlines():
        m = TEST_RESULT_RE.match(line.strip())
        if m:
            result_lines += 1
            passed += int(m.group(1))
            failed += int(m.group(2))
            ignored += int(m.group(3))
    executed = passed + failed
    tests_ok = not require_test_results or (executed > 0 and failed == 0)
    ok = r.returncode == 0 and tests_ok
    # 只把"跑了几条/结果"抠出来，不把整页输出糊到屏幕上。
    summary = [l.strip() for l in r.stdout.splitlines()
               if l.startswith("test result:") or "panicked" in l or l.startswith("error")]
    print(f"--- {label}  [{dt:.1f}s]  {'OK' if ok else '✗ 失败'} ---")
    for s in summary[:6]:
        print("   " + s)
    if require_test_results and result_lines:
        print(f"   合计: {passed} passed; {failed} failed; {ignored} ignored")
    if require_test_results and r.returncode == 0 and executed == 0:
        print("   [ERROR] 没有执行任何测试（passed+failed=0，或缺少 test result 行）")
    if not ok:
        print("   （详细输出见下方 stderr / 重跑时不重定向 stdout）")
        tail = "\n".join(r.stdout.splitlines()[-25:])
        print(tail)
    return ok, dt


def main():
    args = sys.argv[1:]
    if "--list" in args:
        for k, v in AREAS.items():
            print(f"{k:12s} → {v}")
        return 0

    if "--check" in args:
        # ★ 必须带 --tests：不带只编 lib，#[cfg(test)] 代码里的类型错误要等跑测试才炸。
        #   下面两条 `cargo test` 本来就编 cfg(test)，不需要再加。
        ok, _ = run(["cargo", "check", "--release", "--tests"], "cargo check --release --tests")
        return 0 if ok else 1

    picked = [a for a in args if not a.startswith("--")]
    if not picked:
        # ★ 全量必须含集成测试（2026-11-28 由 `--lib` 改 `--tests`）：docs_consistency
        #   那 18 条文档腐化门禁住在 tests/ 里，`--lib` 分支让它们永远不跑——
        #   "全量"名不副实。并行现在是安全的（测试隔离已按并行口径修过，见台账）。
        ok, _ = run(["cargo", "test", "--release", "--tests"], "全量测试（集成 + lib）",
                    require_test_results=True)
        return 0 if ok else 1

    unknown = [p for p in picked if p not in AREAS]
    if unknown:
        print(f"不认识的组：{unknown}；用 --list 看全部")
        return 2

    all_ok = True
    t0 = time.time()
    for p in picked:
        ok, _ = run(["cargo", "test", "--release", "--lib", AREAS[p]], f"{p} ({AREAS[p]})",
                    require_test_results=True)
        all_ok &= ok
    print(f"=== 合计 {time.time() - t0:.1f}s，{'全绿' if all_ok else '有失败'} ===")
    return 0 if all_ok else 1


if __name__ == "__main__":
    sys.exit(main())
