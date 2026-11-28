"""外部 SVG → 规范化 SVG（官方鼠标资产管线第 1 步），零依赖，Python 3。

作用：把绘图软件导出的 SVG 变成 svg_to_layout.py 能吃的格式。
  1. 烘焙 <g>/<path> 上的 transform（translate/matrix/scale），写进 d 的坐标
  2. 去掉外层 transform，输出扁平 <svg viewBox=...>
  3. 按 --map 给 path 绑定部件 id

不修改任何几何造型：只做坐标变换和重新序列化（绝对 M/L/Q/C/Z）。

用法：
  python svg_normalize.py 输入.svg 输出.svg --map 4:left,1:right,2:body,5:sideFront,6:sideBack
  （序号按 SVG 里 <path> 的出现顺序，从 1 开始）

滚轮上下两键：用 --wheel 指定滚轮那条 path 的序号，工具按外接框水平中线
  平切成 wheelUp / wheelDown 两条闭合路径（保留原 C 曲线，不折线化）。
  例：--wheel 3

完整示例：
  python svg_normalize.py 1.svg 1.norm.svg --map 4:left,1:right,2:body,5:sideFront,6:sideBack --wheel 3
  python svg_to_layout.py 1.norm.svg 鼠标.layout.json --id mouse_4 --name 鼠标·4
"""
from __future__ import annotations

import argparse
import re
import sys
import xml.etree.ElementTree as ET
from pathlib import Path

TOOLS = Path(__file__).resolve().parent
sys.path.insert(0, str(TOOLS))
from svg_to_layout import parse_svg_path, cubic_to_quads  # noqa: E402

NS = "{http://www.w3.org/2000/svg}"
NUM_RE = re.compile(r"[-+]?\d*\.?\d+(?:[eE][-+]?\d+)?")


def mat_identity():
    return (1.0, 0.0, 0.0, 1.0, 0.0, 0.0)


def mat_mul(a, b):
    """组合 a∘b：先应用 b，再应用 a（SVG 语义：子变换先、父变换后）。"""
    a1, a2, a3, a4, a5, a6 = a
    b1, b2, b3, b4, b5, b6 = b
    return (
        a1 * b1 + a3 * b2, a2 * b1 + a4 * b2,
        a1 * b3 + a3 * b4, a2 * b3 + a4 * b4,
        a1 * b5 + a3 * b6 + a5, a2 * b5 + a4 * b6 + a6,
    )


def mat_parse(txt):
    m = mat_identity()
    if not txt:
        return m
    for name, body in re.findall(r"(matrix|translate|scale)\s*\(([^)]*)\)", txt):
        v = [float(x) for x in NUM_RE.findall(body)]
        if name == "matrix" and len(v) == 6:
            m = mat_mul(m, tuple(v))
        elif name == "translate":
            t = (1, 0, 0, 1, v[0], v[1] if len(v) > 1 else 0)
            m = mat_mul(m, t)
        elif name == "scale":
            s = (v[0], 0, 0, v[1] if len(v) > 1 else v[0], 0, 0)
            m = mat_mul(s, m) if m == mat_identity() else mat_mul(m, s)
        else:
            raise ValueError(f"不支持的 transform: {name}({body})")
    if re.search(r"rotate\s*\(", txt):
        raise ValueError("暂不支持 rotate；请先在绘图软件里展开为路径坐标")
    return m


def xf(m, p):
    a, b, c, d, e, f = m
    return [a * p[0] + c * p[1] + e, b * p[0] + d * p[1] + f]


def fmt(v):
    s = f"{v:.3f}".rstrip("0").rstrip(".")
    return "0" if s in ("", "-0") else s


def d_from_segs(segs):
    out = []
    for s in segs:
        k = s[0]
        if k == "M":
            out.append(f"M{fmt(s[1][0])} {fmt(s[1][1])}")
        elif k == "L":
            out.append(f"L{fmt(s[1][0])} {fmt(s[1][1])}")
        elif k == "Q":
            out.append(f"Q{fmt(s[1][0])} {fmt(s[1][1])} {fmt(s[2][0])} {fmt(s[2][1])}")
        elif k == "C":
            out.append(f"C{fmt(s[1][0])} {fmt(s[1][1])} {fmt(s[2][0])} {fmt(s[2][1])} "
                       f"{fmt(s[3][0])} {fmt(s[3][1])}")
        elif k == "Z":
            out.append("Z")
    return " ".join(out)


def points_of(segs):
    pts = []
    for s in segs:
        for p in s[1:]:
            if isinstance(p, (list, tuple)) and len(p) == 2:
                pts.append(p)
    return pts


def split_wheel(segs, m):
    """按外接框水平中线平切为上下两条闭合路径（保留 C 曲线，不折线化）。

    适用于左右直边、上下圆角的胶囊形（滚轮）。跨界直线段按线性插值切开。
    """
    flat = []
    cur_raw = None
    for s in segs:
        k = s[0]
        if k == "M":
            cur_raw = s[1]
        elif k == "L":
            flat.append(("L", xf(m, s[1])))
        elif k == "Q":
            flat.append(("Q", xf(m, s[1]), xf(m, s[2])))
        elif k == "C":
            flat.append(("C", xf(m, s[1]), xf(m, s[2]), xf(m, s[3])))
            cur_raw = s[3]
        elif k == "Z":
            pass
    pts = points_of(flat)
    x0, x1 = min(p[0] for p in pts), max(p[0] for p in pts)
    y0, y1 = min(p[1] for p in pts), max(p[1] for p in pts)
    mid = (y0 + y1) / 2
    if y1 - y0 < 1e-6:
        raise ValueError("滚轮路径高度为 0，无法平切")

    # 起点（M）本身要补一条竖直边到中线
    m_start = xf(m, segs[0][1])
    top, bot = [], []
    cur = m_start
    for s in flat:
        k = s[0]
        if k == "L":
            b = s[1]
            if (cur[1] - mid) * (b[1] - mid) < 0:
                t = (mid - cur[1]) / (b[1] - cur[1])
                cut = [cur[0] + (b[0] - cur[0]) * t, mid]
                if cur[1] <= mid:
                    top.append(("L", cut))
                    bot.extend([("M", cut), ("L", b)])
                else:
                    bot.append(("L", cut))
                    top.extend([("M", cut), ("L", b)])
            elif cur[1] <= mid:
                top.append(("L", b))
            else:
                bot.append(("L", b))
            cur = b
        else:
            (top if cur[1] <= mid else bot).append(s)
            cur = s[-1]

    top_path = [("M", [x0, mid]), ("L", m_start)] + top + [("L", [x1, mid]), ("Z",)]
    bot_path = [("M", [x1, mid])] + bot + [("L", [x0, mid]), ("Z",)]
    return top_path, bot_path


def main():
    ap = argparse.ArgumentParser(description="外部 SVG 规范化（烘焙 transform + 绑定 id）")
    ap.add_argument("src")
    ap.add_argument("out")
    ap.add_argument("--map", required=True, help="路径序号:部件id，逗号分隔，如 4:left,2:body")
    ap.add_argument("--wheel", type=int, help="滚轮路径序号；指定则平切为 wheelUp/wheelDown")
    args = ap.parse_args()

    root = ET.parse(args.src).getroot()
    idx2id = {}
    for item in args.map.split(","):
        if not item.strip():
            continue
        i, pid = item.split(":")
        idx2id[int(i.strip())] = pid.strip()

    # SVG 语义：元素的 transform 先应用，再应用父级 transform
    info = []
    def walk(el, parent_m):
        m = mat_mul(parent_m, mat_parse(el.get("transform", "")))
        if el.tag == NS + "path" and el.get("d"):
            info.append((el, m))
        for ch in el:
            walk(ch, m)
    walk(root, mat_identity())

    out_paths = []
    for i, (el, m) in enumerate(info, 1):
        start, segs = parse_svg_path(el.get("d", ""))
        pid = idx2id.get(i)
        if args.wheel == i:
            up, down = split_wheel(segs, m)
            out_paths.append(("wheelUp", up, el))
            out_paths.append(("wheelDown", down, el))
        elif pid is not None:
            # C 拟合为 Q 留给 svg_to_layout.py；这里保留 C/S 原样
            out = []
            for s in segs:
                if s[0] == "Z":
                    out.append(("Z",))
                else:
                    out.append((s[0],) + tuple(xf(m, p) if isinstance(p, list) else p for p in s[1:]))
            out_paths.append((pid, out, el))

    pts = []
    for _, segs, _ in out_paths:
        pts.extend(points_of(segs))
    x0, y0 = min(p[0] for p in pts), min(p[1] for p in pts)
    x1, y1 = max(p[0] for p in pts), max(p[1] for p in pts)
    w, h = x1 - x0, y1 - y0

    lines = [
        '<?xml version="1.0" encoding="UTF-8"?>',
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="{fmt(x0)} {fmt(y0)} {fmt(w)} {fmt(h)}" '
        f'width="{fmt(w)}" height="{fmt(h)}">',
        f'  <!-- 由 svg_normalize.py 生成：transform 已烘焙，几何未改；源={Path(args.src).name} -->',
    ]
    for pid, segs, el in out_paths:
        extra = f' data-style="{el.get("data-style")}"' if el.get("data-style") else ""
        lines.append(f'  <path id="{pid}"{extra} d="{d_from_segs(segs)}" fill="none" stroke="#000" stroke-width="1"/>')
    lines.append("</svg>")
    out = Path(args.out)
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text("\n".join(lines) + "\n", encoding="utf-8")
    print(f"OK {out}  parts={[p[0] for p in out_paths]}  viewBox={fmt(x0)} {fmt(y0)} {fmt(w)} {fmt(h)}")


if __name__ == "__main__":
    main()
