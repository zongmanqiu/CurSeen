"""把 release 产物复制到 build/ 并做 MD5 对账（避免留下旧 exe）。

同时同步 assets（`build.rs` 不拷 assets，漏了会出现"代码改了但面板里选不到新脚本/音效"）。

PowerShell 前台 stdout 在本机取不到，所以结果写文件。
"""

import hashlib
import os
import shutil
import subprocess
import sys
import time

# 报告里含 © 等非 GBK 字符：GBK 控制台（默认中文 Windows）下 print 直接炸，
# 而报告本身早已写 UTF-8 文件——stdout 统一改 UTF-8，不再依赖调用方设 PYTHONIOENCODING。
if hasattr(sys.stdout, "reconfigure"):
    sys.stdout.reconfigure(encoding="utf-8", errors="replace")

TOOLS = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(TOOLS)))
# `.cargo/config.toml` 把 target-dir 设成 "../temp/target"（相对 main）。ROOT 由
# __file__ 词法推出，main 若被折叠成别的层级会错一层，所以两种候选都试，取存在的那个。
def _find_built(name):
    cands = [
        os.path.normpath(os.path.join(ROOT, "temp", "target", "release", name)),
        os.path.normpath(os.path.join(ROOT, "..", "temp", "target", "release", name)),
    ]
    for c in cands:
        if os.path.exists(c):
            return c
    return cands[0]


SRC = _find_built("curseen.exe")
DST = os.path.join(ROOT, "build", "curseen.exe")
OUT = os.path.join(ROOT, "temp", "deploy_report.txt")


def md5(p):
    h = hashlib.md5()
    with open(p, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def version_info(path):
    """读 PE 的版本资源（VERSIONINFO），返回 (是否完整, 说明)。

    为什么部署要查这个（总纲 §11.1 / §16）：**没有厂商、描述、版本号的"三无 exe"
    是杀软云查杀的重点关照对象**，而版本资源是在 `build.rs` 里现编的 —— 机器上没有
    `rc.exe`、或者有人改坏了 `build.rs`，构建照样成功、exe 照样能跑，只是悄悄变成了
    三无文件，等到用户报"被 360 拦截"才被发现。把它做成部署期断言，就是这个失败
    模式唯一的提前暴露点。

    判据：`CompanyName` / `FileDescription` / `FileVersion` / `LegalCopyright` 四个
    **必填字段**都非空才算完整（总纲 §11.1 的必填清单）。
    """
    try:
        import ctypes
        from ctypes import wintypes
    except ImportError:  # 非 Windows / 极简环境：无法校验，明确报 unknown 而不是假装通过
        return None, "unknown（无法加载 ctypes）"

    try:
        ver = ctypes.WinDLL("version", use_last_error=True)
    except OSError:
        return None, "unknown（无 version.dll）"
    ver.GetFileVersionInfoSizeW.argtypes = [wintypes.LPCWSTR, ctypes.POINTER(wintypes.DWORD)]
    ver.GetFileVersionInfoSizeW.restype = wintypes.DWORD
    ver.GetFileVersionInfoW.argtypes = [
        wintypes.LPCWSTR, wintypes.DWORD, wintypes.DWORD, ctypes.c_void_p]
    ver.GetFileVersionInfoW.restype = wintypes.BOOL
    ver.VerQueryValueW.argtypes = [
        ctypes.c_void_p, wintypes.LPCWSTR,
        ctypes.POINTER(ctypes.c_void_p), ctypes.POINTER(wintypes.UINT)]
    ver.VerQueryValueW.restype = wintypes.BOOL

    dummy = wintypes.DWORD(0)
    size = ver.GetFileVersionInfoSizeW(path, ctypes.byref(dummy))
    if size == 0:
        return False, "missing（exe 里根本没有版本资源：build.rs 没编成，或机器上没有 rc.exe）"
    buf = (ctypes.c_char * size)()
    if not ver.GetFileVersionInfoW(path, 0, size, buf):
        return False, "missing（GetFileVersionInfoW 失败）"

    # 语言/代码页由 VarFileInfo\Translation 给出（本仓固定 0804/04b0 = 简体中文 + UTF-16LE），
    # 但照读一遍比写死稳：改了 .rc 的语言块这里也不会失效。
    ptr = ctypes.c_void_p()
    plen = wintypes.UINT(0)
    lang = "080404b0"
    if ver.VerQueryValueW(buf, r"\VarFileInfo\Translation",
                          ctypes.byref(ptr), ctypes.byref(plen)) and plen.value >= 4:
        arr = ctypes.cast(ptr, ctypes.POINTER(ctypes.c_uint16))
        lang = "%04x%04x" % (arr[0], arr[1])

    got = {}
    for field in ("CompanyName", "FileDescription", "FileVersion", "LegalCopyright"):
        p = ctypes.c_void_p()
        n = wintypes.UINT(0)
        key = "\\StringFileInfo\\%s\\%s" % (lang, field)
        if ver.VerQueryValueW(buf, key, ctypes.byref(p), ctypes.byref(n)) and n.value:
            s = ctypes.wstring_at(p, n.value - 1)  # n 含结尾 NUL
        else:
            s = ""
        got[field] = s.strip()
    empty = [k for k, v in got.items() if not v]
    detail = " ".join(f"{k}={got[k]!r}" for k in got)
    if empty:
        return False, f"incomplete（缺 {', '.join(empty)}） {detail}"
    return True, detail


def place_file(src, dst):
    """把 src 放到 dst，返回 (方式, 残留备份路径或 None)；两种放置方式都失败时抛 OSError。

    目标可能正被用户运行中的 CurSeen（甚至是**提权**实例）当作映像映射着。进程
    映像句柄带 FILE_SHARE_DELETE 却**不带** FILE_SHARE_WRITE，于是：
      - `shutil.copy2`（CopyFile2，要 GENERIC_WRITE）→ WinError 32 另一个程序正在使用此文件
      - 本脚本不主动杀用户进程，因此回退到**只动目录项**：先写一个全新文件
        （新建不受旧句柄影响），再把旧文件改名让位、新文件改名顶上。运行中的实例
        继续用旧映像（Windows 保活 section），新启动的进程拿到新 exe。
    复制与原子改名都失败时向上抛错，由调用方写明确报告并返回失败。
    """
    tmp = dst + ".new"
    old = dst + ".old"
    for p in (tmp, old):
        if os.path.exists(p):
            try:
                os.remove(p)      # 上一轮残留（.old 若仍是映像则删不掉，跳过即可）
            except OSError:
                pass
    try:
        shutil.copy2(src, dst)
        return "copy2", (old if os.path.exists(old) else None)
    except OSError as copy_err:
        copy_err_detail = str(copy_err)

    try:
        shutil.copy2(src, tmp)        # 全新文件，不受旧句柄影响
        if os.path.exists(dst):
            os.rename(dst, old)       # 只依赖 FILE_SHARE_DELETE，实测可行
        os.rename(tmp, dst)
    except OSError as swap_err:
        raise OSError(
            f"copy2({dst}) 失败：{copy_err_detail}；atomic-swap({dst}) 失败：{swap_err}"
        ) from swap_err
    leftover = None
    if os.path.exists(old):
        try:
            os.remove(old)        # 若仍是映像（delete-pending）会失败，留给系统回收
        except OSError:
            leftover = old
    return "atomic-swap", leftover


lines = []
ver_ok = None          # None = 未校验（源缺失 / 环境不支持）；False = 三无 exe，不放行
# 不主动 taskkill：用户可能正跑着 CurSeen，无条件杀进程会误杀实例。
# 直接尝试 place_file 的复制 / 原子改名回退；两者都失败时写明确报告并返回失败。
deploy_ok = True
if not os.path.exists(SRC):
    deploy_ok = False
    lines.append(f"SRC_MISSING {SRC}")
else:
    method = None
    leftover = None
    try:
        method, leftover = place_file(SRC, DST)
    except OSError as e:
        deploy_ok = False
        lines.append(f"PLACE_FAILED {DST}：{e}")
        lines.append("   → 若因文件被占用，请关闭正在运行的 CurSeen 后重跑；本脚本不会主动终止用户进程")
    if method is not None:
        lines.append(f"PLACE_METHOD={method}" + (f" leftover={leftover}" if leftover else ""))
        a, b = md5(SRC), md5(DST)
        sa, sb = os.path.getsize(SRC), os.path.getsize(DST)
        lines.append(f"SRC {SRC}\n    size={sa} md5={a} mtime={os.path.getmtime(SRC)}")
        lines.append(f"DST {DST}\n    size={sb} md5={b} mtime={os.path.getmtime(DST)}")
        lines.append(f"MD5_MATCH={a == b}  SIZE_MATCH={sa == sb}")
        if a != b or sa != sb:
            deploy_ok = False
            lines.append("   → 源/目标字节不一致：部署目录不是这次编译的产物，判失败")
        # `dir` 的输出是控制台代码页（中文系统 GBK），必须显式 `errors="replace"`：
        # 否则 `text=True` 会在读取线程里抛 UnicodeDecodeError——那行 traceback 会混在
        # 部署日志里，看着像部署失败，实际只是这一句在解码上摔了一跤（2026-09-17 修）。
        _bt = subprocess.run(
            ['cmd', '/C', 'dir /T:W "' + DST + '"'],
            capture_output=True,
            encoding="utf-8",
            errors="replace",
        ).stdout.strip()
        lines.append(f"BUILD_TIME={_bt}")
        # 版本资源（VERSIONINFO）断言：见 version_info() 的注释。缺了它 build/ 里的 exe
        # 是"三无文件"——杀软误报的头号来源，且平时看不出来。
        ver_ok, ver_detail = version_info(DST)
        lines.append(f"VERINFO={'ok' if ver_ok else ('未知' if ver_ok is None else 'MISSING')}"
                     f"  {ver_detail}")
        if ver_ok is False:
            lines.append("   → 排查：build.rs 的 compile_version_resource 是否成功？"
                         "（机器上找不到 rc.exe 时会静默跳过，只在 cargo warning 里留一句）")

        # PDB 归档：用户侧崩溃的 .dmp 要配**同一次构建**的 PDB 才能精确到行。
        # `temp/target/release/curseen.pdb` 每次重编都被覆盖，若不在这里钉一份，
        # 下次构建后旧 dump 就永远解不开了（Pecia 用 /MAP+固定基址解决同一问题，
        # 本仓保留 ASLR，改用按构建归档 PDB）。放 temp/symbols/（开发侧），不进
        # 分发目录；留最近 KEEP_SYMBOLS 份。
        KEEP_SYMBOLS = 10
        PDB_SRC = _find_built("curseen.pdb")
        SYM_DIR = os.path.join(ROOT, "temp", "symbols")
        if os.path.exists(PDB_SRC):
            os.makedirs(SYM_DIR, exist_ok=True)
            stamp = time.strftime("%Y%m%d-%H%M%S", time.localtime(os.path.getmtime(PDB_SRC)))
            sym_dst = os.path.join(SYM_DIR, f"curseen-{stamp}.pdb")
            if not os.path.exists(sym_dst):
                shutil.copy2(PDB_SRC, sym_dst)
            olds = sorted(
                (f for f in os.listdir(SYM_DIR) if f.endswith(".pdb")),
                key=lambda f: os.path.getmtime(os.path.join(SYM_DIR, f)),
                reverse=True,
            )
            for f in olds[KEEP_SYMBOLS:]:
                try:
                    os.remove(os.path.join(SYM_DIR, f))
                except OSError:
                    pass
            lines.append(f"SYMBOL_ARCHIVED {sym_dst}")
        else:
            lines.append(f"SYMBOL_MISSING {PDB_SRC}")

# 旧录制子进程已废（2026-10-07 收回进程内）：分发目录里不该再出现它。
stale_rec = os.path.join(ROOT, "build", "curseen-rec.exe")
if os.path.exists(stale_rec):
    os.remove(stale_rec)
    lines.append(f"REMOVED_STALE_REC {stale_rec}")
else:
    lines.append("stale curseen-rec.exe 不存在（无需清理）")

# 插桩探针 exe 用完即删，别留在 build/ 里（它默认展开点击波纹，是调试产物）。
probe = os.path.join(ROOT, "build", "curseen_probe.exe")
if os.path.exists(probe):
    os.remove(probe)
    lines.append(f"REMOVED_PROBE {probe}")
else:
    lines.append("probe exe 不存在（无需清理）")

# assets 同步（main/assets → build/assets，只增不改删）。漏这步的典型症状：
# 面板下拉里看不到新加的 .lua / .wav。
sync = os.path.join(TOOLS, "sync_assets.py")
r = subprocess.run(
    [sys.executable, "-B", sync], capture_output=True, text=True, encoding="utf-8", errors="replace"
)
lines.append(f"--- sync_assets exit={r.returncode} ---")
assets_ok = r.returncode == 0
report = os.path.join(ROOT, "temp", "assets_sync.txt")
if os.path.exists(report):
    with open(report, encoding="utf-8") as f:
        # 只摘摘要行，逐文件清单太长
        for ln in f.read().splitlines():
            if ln.startswith(("新增", "同步后不一致", "SRC", "DST")):
                lines.append(ln)

# 许可证随包分发：LICENSE + THIRD-PARTY-NOTICES.md + licenses/（各本地 path 依赖
# 的许可原文，自 .3rdParty/ 逐字拷来）。这一步让 build/ 变成**自足的分发目录**，
# 等价于 Pecia 的 `pecia_copy_licenses` CMake ALL 目标。
# 源缺失时 gen_licenses 返回 1 —— 此时 build/ 缺许可声明，不能当成品发出去，
# 所以本脚本也返回 1，让 full.bat 的步骤 6 失败（而不是静默发一个缺许可的包）。
lic = os.path.join(TOOLS, "gen_licenses.py")
r = subprocess.run(
    [sys.executable, "-B", lic], capture_output=True, text=True, encoding="utf-8", errors="replace"
)
lines.append(f"--- gen_licenses exit={r.returncode} ---")
rep = os.path.join(ROOT, "temp", "licenses_report.txt")
if os.path.exists(rep):
    with open(rep, encoding="utf-8") as f:
        lines.extend(f.read().splitlines())
lic_ok = r.returncode == 0

with open(OUT, "w", encoding="utf-8") as f:
    f.write("\n".join(lines))
print("\n".join(lines))

# 只有 exe 就位 **且** 资源同步成功 **且** 许可就位 **且** 版本资源完整，
# 才算一个能分发的 build/。
# （VERINFO 为 None = 环境不支持校验，不算失败；为 False = 三无 exe，不放行。）
sys.exit(0 if (deploy_ok and assets_ok and lic_ok and ver_ok is not False) else 1)
