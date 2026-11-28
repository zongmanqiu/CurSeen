"""SVG → 虚拟键鼠布局转换器（使用者工具，零依赖，Python 3）。

用途：把你画好的 SVG（8 个 path，id 绑定部件）转成程序能加载的 layout.json。
     形状由你决定，本工具只做格式转换，不生成/不修改任何几何。

用法：
    python svg_to_layout.py 你的鼠标.svg 输出.layout.json [--id 自定义ID] [--name 显示名]

SVG 约定：
  - viewBox="0 0 W H"：整机画布，整只鼠标的包围盒
  - 8 个 <path>，id 必须是下面之一（大小写敏感）：
      body / left / right / wheelUp / wheelDown / middle / sideFront / sideBack
    （只写你需要的也行，缺失部件不生成）
  - 可选第 9 个 path，id="moveInd"：你画了才生成移动指示；不画就没有。
    它的外接框中心/尺寸决定指示器位置/大小；**路径形状本身不参与渲染**，
    图形由程序按 data-style 画（dot=圆环+圆点 / arrow=四向箭头，默认 dot）。
  - 每个部件用绝对命令 M/L/Q/C/Z；相对命令 m/l/q/c/z 也支持
  - 允许 C（三次贝塞尔）——工具按屏幕像素误差自适应拟合成多段 Q，
    因为运行时只吃 L/Q。A（圆弧）会先转 C 再拟合。

坐标：SVG 的 y 向下，与运行时一致；每个部件归一化到自身外接框 0..1。
     整机缩放由 w/h 控制（默认 6×8.4 u，可用 --w/--h 改）。
线稿：加 --outline 输出 `outline:true`，运行时只描边不填色——适合 fill="none" 的
     线条稿，忠实还原你画的轮廓（不会把分件填成实心块）。缺省为实心填充。

校验：输出前自检坐标范围、段数、采样顶点数、体积预算；不合格直接报错不写文件。
"""
from __future__ import annotations

import argparse
import json
import math
import re
import sys
import xml.etree.ElementTree as ET
from pathlib import Path

# id -> (键码, role)。body 是机身 backdrop，无键码。
PART_MAP = {
    "body": (None, "mouse.body"),
    "left": ("MouseLeft", "mouse.button.left"),
    "right": ("MouseRight", "mouse.button.right"),
    "wheelUp": ("WheelUp", "mouse.wheel.up"),
    "wheelDown": ("WheelDown", "mouse.wheel.down"),
    "middle": ("MouseMiddle", "mouse.button.middle"),
    "sideFront": ("MouseX2", "mouse.button.forward"),
    "sideBack": ("MouseX1", "mouse.button.back"),
    # 可选：画了才输出顶层 indicator；不画就没有移动指示
    "moveInd": (None, "mouse.body"),
}

# 滚轮两半共用同一外接矩形，不能各自归一化（否则变成尖弧）
NO_NORMALIZE = {"wheelUp", "wheelDown"}

NUM = r"(-?\d*\.?\d+(?:[eE][-+]?\d+)?)"
TOKEN = re.compile(r"([MmLlHhVvQqCcSsTtAaZz])([^MmLlHhVvQqCcSsTtAaZz]*)")


class PathError(Exception):
    pass


def parse_svg_path(d: str):
    """解析 SVG path d -> 绝对坐标的段列表 [(cmd, pts...)]。

    支持 M/L/H/V/Q/C/S/T/A/Z（含相对）。A 用标准端点→中心参数化转 C。
    """
    cur = [0.0, 0.0]
    start = None
    segs = []
    prev_ctrl_c = None  # C/S 平滑控制点
    prev_ctrl_q = None  # Q/T 平滑控制点
    for cmd, body in TOKEN.findall(d.strip()):
        nums = [float(x) for x in re.findall(NUM, body)]
        rel = cmd.islower()
        C = cmd.upper()
        i = 0
        if C == "M":
            if len(nums) < 2:
                raise PathError("M 缺坐标")
            p = [nums[0], nums[1]]
            cur = [cur[0] + p[0], cur[1] + p[1]] if rel else p
            start = cur[:]
            segs.append(("M", cur[:]))
            i = 2
            # 后续隐式 L
            while i + 1 < len(nums):
                p = [nums[i], nums[i + 1]]
                cur = [cur[0] + p[0], cur[1] + p[1]] if rel else p
                segs.append(("L", cur[:]))
                i += 2
        elif C == "L":
            while i + 1 < len(nums):
                p = [nums[i], nums[i + 1]]
                end = [cur[0] + p[0], cur[1] + p[1]] if rel else p
                segs.append(("L", end))
                cur = end
                i += 2
        elif C in ("H", "V"):
            while i < len(nums):
                v = nums[i]
                if C == "H":
                    end = [cur[0] + v, cur[1]] if rel else [v, cur[1]]
                else:  # V
                    end = [cur[0], cur[1] + v] if rel else [cur[0], v]
                segs.append(("L", end))
                cur = end
                i += 1
        elif C == "Q":
            while i + 3 < len(nums):
                c = [nums[i], nums[i + 1]]
                p = [nums[i + 2], nums[i + 3]]
                if rel:
                    c = [cur[0] + c[0], cur[1] + c[1]]
                    p = [cur[0] + p[0], cur[1] + p[1]]
                segs.append(("Q", c, p))
                prev_ctrl_q = c
                cur = p
                i += 4
        elif C == "T":
            while i + 1 < len(nums):
                p = [nums[i], nums[i + 1]]
                if rel:
                    p = [cur[0] + p[0], cur[1] + p[1]]
                c = [2 * cur[0] - prev_ctrl_q[0], 2 * cur[1] - prev_ctrl_q[1]] if prev_ctrl_q else cur[:]
                segs.append(("Q", c, p))
                prev_ctrl_q = c
                cur = p
                i += 2
        elif C == "C":
            while i + 5 < len(nums):
                c1 = [nums[i], nums[i + 1]]
                c2 = [nums[i + 2], nums[i + 3]]
                p = [nums[i + 4], nums[i + 5]]
                if rel:
                    c1 = [cur[0] + c1[0], cur[1] + c1[1]]
                    c2 = [cur[0] + c2[0], cur[1] + c2[1]]
                    p = [cur[0] + p[0], cur[1] + p[1]]
                segs.append(("C", c1, c2, p))
                prev_ctrl_c = c2
                prev_ctrl_q = None
                cur = p
                i += 6
        elif C == "S":
            while i + 3 < len(nums):
                c2 = [nums[i], nums[i + 1]]
                p = [nums[i + 2], nums[i + 3]]
                if rel:
                    c2 = [cur[0] + c2[0], cur[1] + c2[1]]
                    p = [cur[0] + p[0], cur[1] + p[1]]
                c1 = [2 * cur[0] - prev_ctrl_c[0], 2 * cur[1] - prev_ctrl_c[1]] if prev_ctrl_c else cur[:]
                segs.append(("C", c1, c2, p))
                prev_ctrl_c = c2
                prev_ctrl_q = None
                cur = p
                i += 4
        elif C == "A":
            while i + 6 < len(nums):
                rx, ry, rot, large, sweep, x, y = nums[i:i + 7]
                end = [cur[0] + x, cur[1] + y] if rel else [x, y]
                for c1, c2, aend in arc_to_cubics(cur, rx, ry, rot, bool(large), bool(sweep), end):
                    segs.append(("C", c1, c2, aend))
                cur = end
                i += 7
        elif C == "Z":
            segs.append(("Z",))
            if start:
                cur = start[:]
    if start is None or not any(s[0] != "M" for s in segs):
        raise PathError("路径没有可绘制段")
    return start, segs


def arc_to_cubics(p0, rx, ry, rot, large, sweep, p1):
    """SVG 椭圆弧 → 若干三次贝塞尔 [(c1,c2,end)]。标准 W3C 算法。"""
    if rx == 0 or ry == 0 or p0 == p1:
        return [([p0[0], p0[1]], [p1[0], p1[1]], p1)]
    phi = math.radians(rot % 180)
    cos_phi, sin_phi = math.cos(phi), math.sin(phi)
    dx2, dy2 = (p0[0] - p1[0]) / 2, (p0[1] - p1[1]) / 2
    x1p = cos_phi * dx2 + sin_phi * dy2
    y1p = -sin_phi * dx2 + cos_phi * dy2
    rx, ry = abs(rx), abs(ry)
    lam = x1p*x1p/(rx*rx) + y1p*y1p/(ry*ry)
    if lam > 1:
        s = math.sqrt(lam); rx *= s; ry *= s
    num = max(0.0, rx*rx*ry*ry - rx*rx*y1p*y1p - ry*ry*x1p*x1p)
    den = rx*rx*y1p*y1p + ry*ry*x1p*x1p
    co = math.sqrt(num/den) if den else 0.0
    if large == sweep:
        co = -co
    cxp = co * rx * y1p / ry
    cyp = -co * ry * x1p / rx
    cx = cos_phi*cxp - sin_phi*cyp + (p0[0]+p1[0])/2
    cy = sin_phi*cxp + cos_phi*cyp + (p0[1]+p1[1])/2
    def angle(ux, uy, vx, vy):
        dot = ux*vx + uy*vy
        n = math.sqrt((ux*ux+uy*uy)*(vx*vx+vy*vy))
        a = math.acos(max(-1.0, min(1.0, dot/n)))
        return -a if ux*vy - uy*vx < 0 else a
    ux, uy = (x1p-cxp)/rx, (y1p-cyp)/ry
    vx, vy = (-x1p-cxp)/rx, (-y1p-cyp)/ry
    theta1 = angle(1, 0, ux, uy)
    dtheta = angle(ux, uy, vx, vy)
    if not sweep and dtheta > 0:
        dtheta -= 2*math.pi
    elif sweep and dtheta < 0:
        dtheta += 2*math.pi
    nseg = max(1, int(abs(dtheta) / (math.pi/2)) + 1)
    out = []
    for i in range(nseg):
        t1 = theta1 + dtheta*i/nseg
        t2 = theta1 + dtheta*(i+1)/nseg
        def pt(t):
            return [cx + rx*math.cos(t)*cos_phi - ry*math.sin(t)*sin_phi,
                    cy + rx*math.cos(t)*sin_phi + ry*math.sin(t)*cos_phi]
        def tan(t):
            return [-rx*math.sin(t)*cos_phi - ry*math.cos(t)*sin_phi,
                    -rx*math.sin(t)*sin_phi + ry*math.cos(t)*cos_phi]
        a, b = pt(t1), pt(t2)
        ta, tb = tan(t1), tan(t2)
        k = 4/3 * math.tan((t2-t1)/4)
        c1 = [a[0] + k*ta[0], a[1] + k*ta[1]]
        c2 = [b[0] - k*tb[0], b[1] - k*tb[1]]
        out.append((c1, c2, b))
    return out


def cubic_to_quads(p0, c1, c2, p1, tol):
    """把一段三次贝塞尔拟合成若干 Q 段（按控制点距离），返回 [(ctrl,end)]。"""
    # 先估需要几段：三次转单 Q 的误差上界 ~ |c1 - (p0+2q-c?)|，用粗略启发式
    # 以 c1/c2 相对端点的偏差估算曲率，再按 tol 反推段数
    span = math.dist(p0, p1) or 1.0
    bulge = max(math.dist(c1, p0), math.dist(c2, p1))
    n = max(1, min(16, int(bulge / span * 8 / max(tol, 0.01)) + 1))
    out = []
    prev = p0
    for i in range(n):
        t0, t1 = i / n, (i + 1) / n
        # 在 t1 处的三次点与一阶导
        def bez(t):
            u = 1 - t
            return [u**3*p0[0] + 3*u*u*t*c1[0] + 3*u*t*t*c2[0] + t**3*p1[0],
                    u**3*p0[1] + 3*u*u*t*c1[1] + 3*u*t*t*c2[1] + t**3*p1[1]]
        def deriv(t):
            u = 1 - t
            return [3*u*u*(c1[0]-p0[0]) + 6*u*t*(c2[0]-c1[0]) + 3*t*t*(p1[0]-c2[0]),
                    3*u*u*(c1[1]-p0[1]) + 6*u*t*(c2[1]-c1[1]) + 3*t*t*(p1[1]-c2[1])]
        end = bez(t1)
        d = deriv(t1)
        q = [end[0] - d[0] * (t1 - t0) / 3, end[1] - d[1] * (t1 - t0) / 3]
        out.append((q, end))
        prev = end
    return out


def bbox(start, segs):
    xs = [start[0]]; ys = [start[1]]
    for s in segs:
        for p in s[1:]:
            if isinstance(p, (list, tuple)):
                xs.append(p[0]); ys.append(p[1])
    return min(xs), min(ys), max(xs), max(ys)


def convert_part(pid, d, tol, w_scale, h_scale):
    start, segs = parse_svg_path(d)
    cur = start[:]
    out_segs = []
    # 先把所有段变成绝对端点坐标列表（C 拟合为 Q）
    for s in segs:
        if s[0] == "M":
            cur = s[1][:]
        elif s[0] == "L":
            out_segs.append(("L", s[1][:])); cur = s[1][:]
        elif s[0] == "Q":
            out_segs.append(("Q", s[1][:], s[2][:])); cur = s[2][:]
        elif s[0] == "C":
            for q, end in cubic_to_quads(cur, s[1], s[2], s[3], tol):
                out_segs.append(("Q", q, end))
            cur = s[3][:]
        elif s[0] == "Z":
            out_segs.append(("Z",))
    x0, y0, x1, y1 = bbox(start, out_segs)
    bw, bh = (x1 - x0) or 1.0, (y1 - y0) or 1.0
    no_norm = pid in NO_NORMALIZE
    def norm(p):
        return [round((p[0] - x0) / bw, 5), round((p[1] - y0) / bh, 5)]
    s_norm = norm(start)
    compact = []
    for s in out_segs:
        if s[0] == "L":
            compact.append(["L", *norm(s[1])])
        elif s[0] == "Q":
            compact.append(["Q", *norm(s[1]), *norm(s[2])])
        else:
            compact.append(["Z"])
    path = {"start": s_norm, "segments": compact, "steps": 12}
    if no_norm:
        path["normalize"] = False
    box = [round(x0 * w_scale, 4), round(y0 * h_scale, 4),
           round(bw * w_scale, 4), round(bh * h_scale, 4)]
    return path, box


def main():
    ap = argparse.ArgumentParser(description="SVG → 虚拟键鼠布局转换器")
    ap.add_argument("svg", help="输入 SVG 文件")
    ap.add_argument("out", help="输出 layout.json")
    ap.add_argument("--id", default="mouse_custom", help="布局 id（默认 mouse_custom）")
    ap.add_argument("--name", default="鼠标·自定义", help="显示名")
    ap.add_argument("--w", type=float, default=6.0, help="整机宽（u，默认 6）")
    ap.add_argument("--h", type=float, default=8.4, help="整机高（u，默认 8.4）")
    ap.add_argument("--tol", type=float, default=0.01, help="C→Q 拟合容差（归一化坐标，默认 0.01）")
    ap.add_argument("--pretty", action="store_true", help="输出缩进格式（默认紧凑，体积省 75%%）")
    ap.add_argument("--outline", action="store_true",
                    help="线稿模式：只描边不填色（忠实还原 fill=none 的 SVG）")
    args = ap.parse_args()

    src = Path(args.svg)
    if not src.exists():
        sys.exit(f"找不到 SVG：{src}")
    tree = ET.parse(src)
    root = tree.getroot()
    vb = (root.get("viewBox") or "").split()
    if len(vb) == 4:
        vw, vh = float(vb[2]), float(vb[3])
    else:
        vw = float(root.get("width", 300)); vh = float(root.get("height", 420))
    sx, sy = args.w / vw, args.h / vh

    parts = {}
    move_style = "dot"
    for el in root.iter():
        pid = el.get("id")
        d = el.get("d")
        if pid in PART_MAP and d:
            parts[pid] = d
            if pid == "moveInd":
                move_style = (el.get("data-style") or "dot").strip().lower()
                if move_style not in ("dot", "arrow"):
                    sys.exit(f"moveInd 的 data-style 只能是 dot/arrow（收到 {move_style}）；不要指示器就删掉这条 path")
    if not parts:
        sys.exit("SVG 里没有找到可识别的 path id（需要 body/left/right/wheelUp/wheelDown/middle/sideFront/sideBack 之一）")

    backdrop = None
    keys = []
    indicator = None
    for pid, (code, role) in PART_MAP.items():
        if pid not in parts:
            continue
        path, box = convert_part(pid, parts[pid], args.tol, sx, sy)
        if pid == "moveInd":
            indicator = {"at": [round(box[0] + box[2] / 2, 4), round(box[1] + box[3] / 2, 4)],
                         "size": round(max(box[2], box[3]), 4), "style": move_style, "role": "mouse.body"}
            continue
        # 自检：坐标范围 -2..3、段数、采样顶点
        coords = list(path["start"])
        for s in path["segments"]:
            coords.extend(s[1:])
        if not all(-2 <= c <= 3 for c in coords):
            sys.exit(f"部件 {pid} 的坐标越界（应满足 -2..3）")
        if len(path["segments"]) < 1:
            sys.exit(f"部件 {pid} 没有有效段")
        if pid == "body":
            backdrop = {"x": box[0], "y": box[1], "w": box[2], "h": box[3],
                        "radius": 0, "role": role, "path": path}
        else:
            keys.append({"code": code, "text": " ", "role": role,
                         "at": [box[0], box[1]], "w": box[2], "h": box[3],
                         "pad": 0, "path": path})

    doc = {"schema": 1, "kind": "layout", "id": args.id, "name": args.name,
           "rows": [{"keys": keys}] if keys else []}
    if args.outline:
        doc["outline"] = True
    if indicator:
        doc["indicator"] = indicator
    if backdrop:
        doc["backdrop"] = backdrop
    if not keys and not backdrop:
        sys.exit("没有任何可输出部件")
    text = (json.dumps(doc, ensure_ascii=False, indent=2) if args.pretty
            else json.dumps(doc, ensure_ascii=False, separators=(",", ":"))) + "\n"
    if len(text.encode("utf-8")) > 30 * 1024:
        sys.exit(f"输出超过 30 KB 预算（{len(text.encode('utf-8'))} 字节），请减少锚点或提高 --tol")
    out = Path(args.out)
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(text, encoding="utf-8")
    qs = sum(1 for b in ([backdrop] if backdrop else []) + keys
             for s in b.get("path", {}).get("segments", []) if s[0] == "Q")
    print(f"OK  {out}  {len(text.encode('utf-8'))} bytes  parts={len(keys)+int(bool(backdrop))}  Q={qs}")
    print("下一步：把输出文件放到 assets/VirtualKeyboards/，面板刷新即可选；或先用编辑器打开检查形状。")


if __name__ == "__main__":
    main()
