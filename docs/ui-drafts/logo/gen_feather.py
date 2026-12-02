"""生成"几何羽"(方案 D)的各尺寸 SVG 和预览页。

用法:python -I gen_feather.py
输出:本脚本所在目录下的 SVG 和预览页 feather-d.html;程序用的 ICO 写到 crates/app/resources/icons/
(qingyu.ico、tray-dark.ico、tray-light.ico,每种尺寸都用 PNG 存放)。只用 Python 标准库。

- 16、20、24、32 像素是逐像素画的(每个像素一个 rect,crispEdges),40 及以上用矢量主图。
- 羽毛转 45 度:羽轴是像素对角线,羽枝变成竖线(向上)和横线(向右),都能对齐像素网格。
- 托盘用单色、无底色的版本,深色任务栏用白色,浅色任务栏用深色。
"""

from pathlib import Path

BLUE = "#3B6CF6"
WHITE = "#FFFFFF"
DARK = "#1C1D21"
OUT = Path(__file__).resolve().parent

# 每个尺寸的像素规格:
#   s      羽轴所在的对角线 x + y = s
#   tail   羽轴尾端的 x(左下),tip 顶端的 x(右上)
#   barbs  [(根部的 x, 长度)],从尾到尖
#   w      线宽(1 或 2 像素)
#   r      底色圆角半径(像素),托盘版无底色
PIXEL_SPECS = {
    # 彩色(蓝底白羽)
    ("color", 16): dict(s=15, tail=2, tip=13, barbs=[(5, 3), (7, 3), (9, 2), (11, 1)], w=1, r=3.5),
    ("color", 20): dict(s=19, tail=3, tip=16, barbs=[(6, 4), (8, 4), (10, 3), (12, 2), (14, 1)], w=1, r=4.5),
    ("color", 24): dict(s=23, tail=3, tip=20, barbs=[(7, 4), (10, 4), (13, 3), (16, 2)], w=2, r=5.5),
    ("color", 32): dict(s=31, tail=4, tip=27, barbs=[(9, 6), (12, 6), (15, 5), (18, 4), (21, 3), (24, 1)], w=2, r=7),
    # 托盘(单色、无底色,占满画布)
    ("tray", 16): dict(s=15, tail=0, tip=15, barbs=[(3, 4), (5, 4), (7, 4), (9, 3), (11, 2), (13, 1)], w=1, r=0),
    ("tray", 20): dict(s=19, tail=0, tip=19, barbs=[(4, 5), (6, 5), (8, 5), (10, 4), (12, 3), (14, 2), (16, 1)], w=1, r=0),
    ("tray", 24): dict(s=23, tail=0, tip=22, barbs=[(4, 6), (7, 6), (10, 5), (13, 4), (16, 3), (19, 1)], w=2, r=0),
    ("tray", 32): dict(s=31, tail=0, tip=30, barbs=[(5, 8), (8, 8), (11, 8), (14, 6), (17, 5), (20, 4), (23, 3), (26, 1)], w=2, r=0),
}


def feather_pixels(n, s, tail, tip, barbs, w, **_):
    px = set()
    for x in range(tail, tip + 1):
        for k in range(w):
            px.add((x, s - x + k))
    for bx, length in barbs:
        by = s - bx
        for i in range(1, length + 1):
            for k in range(w):
                px.add((bx + k, by - i))  # 竖线,向上
                px.add((bx + i, by + k))  # 横线,向右
    return {(x, y) for x, y in px if 0 <= x < n and 0 <= y < n}


def corner_alpha(n, r, x, y):
    """圆角矩形在像素 (x, y) 上的覆盖率(4×4 采样)。"""
    if r <= 0:
        return 1.0
    inside = 0
    for i in range(4):
        for j in range(4):
            px, py = x + (i + 0.5) / 4, y + (j + 0.5) / 4
            cx = min(max(px, r), n - r)
            cy = min(max(py, r), n - r)
            inside += (px - cx) ** 2 + (py - cy) ** 2 <= r * r
    return inside / 16


def pixel_svg(kind, n, fg):
    spec = PIXEL_SPECS[(kind, n)]
    glyph = feather_pixels(n, **spec)
    rects = []
    for y in range(n):
        for x in range(n):
            if (x, y) in glyph:
                rects.append(f'<rect x="{x}" y="{y}" width="1" height="1" fill="{fg}"/>')
            elif kind == "color":
                a = corner_alpha(n, spec["r"], x, y)
                if a > 0:
                    op = "" if a == 1 else f' fill-opacity="{a:.2f}"'
                    rects.append(f'<rect x="{x}" y="{y}" width="1" height="1" fill="{BLUE}"{op}/>')
    body = "".join(rects)
    return (
        f'<svg xmlns="http://www.w3.org/2000/svg" width="{n}" height="{n}" viewBox="0 0 {n} {n}" '
        f'shape-rendering="crispEdges">{body}</svg>\n'
    )


# 矢量主图(64 网格,羽毛竖直、尖朝上;画的时候转 45 度),40 像素及以上用它。
# 线段同时用于写 SVG 和栅格化成 ICO,保证两者一致。
SEGMENTS = [
    ((32, 8), (32, 58)),
    ((32, 18), (27, 13)), ((32, 18), (37, 13)),
    ((32, 26), (24, 19)), ((32, 26), (40, 19)),
    ((32, 34), (22, 26)), ((32, 34), (42, 26)),
    ((32, 42), (23, 34)), ((32, 42), (41, 34)),
]
# 每种用途的变换:(缩放, 缩放中心 y, 线宽)。托盘版没有底色,放大一些占满画布
VECTOR_STYLE = {"color": (1.0, 32, 3.2), "tray": (1.22, 33, 3.4)}


def vector_svg(kind, fg):
    scale, cy, sw = VECTOR_STYLE[kind]
    bg = f'<rect width="64" height="64" rx="14" fill="{BLUE}"/>' if kind == "color" else ""
    tf = f"translate(32 32) rotate(45) scale({scale}) translate(-32 -{cy})"
    glyph = "".join(f'<path d="M{a[0]} {a[1]} L{b[0]} {b[1]}"/>' for a, b in SEGMENTS)
    return (
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64">{bg}'
        f'<g transform="{tf}" stroke="{fg}" stroke-width="{sw}" stroke-linecap="round" fill="none">'
        f"{glyph}</g></svg>\n"
    )


# ---------------- 栅格化与 ICO(只用标准库) ----------------

import math
import struct
import zlib


def hex_rgb(c):
    return tuple(int(c[i : i + 2], 16) for i in (1, 3, 5))


def vector_rgba(kind, n, fg):
    """把矢量图画成 n×n 的 RGBA:到线段的距离场,每像素 4×4 采样。"""
    scale, cy, sw = VECTOR_STYLE[kind]
    c = math.sqrt(0.5)

    def tf(p):  # 与 vector_svg 的 transform 相同
        x, y = (p[0] - 32) * scale, (p[1] - cy) * scale
        return (32 + x * c - y * c, 32 + x * c + y * c)

    segs = [(tf(a), tf(b)) for a, b in SEGMENTS]
    half = sw * scale / 2

    def in_glyph(x, y):
        for (ax, ay), (bx, by) in segs:
            dx, dy = bx - ax, by - ay
            t = max(0.0, min(1.0, ((x - ax) * dx + (y - ay) * dy) / (dx * dx + dy * dy)))
            if (x - ax - t * dx) ** 2 + (y - ay - t * dy) ** 2 <= half * half:
                return True
        return False

    def in_bg(x, y):
        r = 14
        qx, qy = min(max(x, r), 64 - r), min(max(y, r), 64 - r)
        return (x - qx) ** 2 + (y - qy) ** 2 <= r * r

    ss = 4
    fr, fgc, fb = hex_rgb(fg)
    br, bgc, bb = hex_rgb(BLUE)
    out = bytearray()
    k = 64 / n
    for py in range(n):
        for px in range(n):
            g = b = 0
            for i in range(ss):
                for j in range(ss):
                    x, y = (px + (i + 0.5) / ss) * k, (py + (j + 0.5) / ss) * k
                    if in_glyph(x, y):
                        g += 1
                    elif kind == "color" and in_bg(x, y):
                        b += 1
            total = ss * ss
            a = (g + b) / total
            if a == 0:
                out += b"\0\0\0\0"
                continue
            # 前景和底色按覆盖率混合(两者都不透明,只有边缘是半透明)
            mix = lambda f, bgv: round((f * g + bgv * b) / (g + b))
            out += bytes((mix(fr, br), mix(fgc, bgc), mix(fb, bb), round(a * 255)))
    return bytes(out)


def pixel_rgba(kind, n, fg):
    spec = PIXEL_SPECS[(kind, n)]
    glyph = feather_pixels(n, **spec)
    fr = hex_rgb(fg)
    br = hex_rgb(BLUE)
    out = bytearray()
    for y in range(n):
        for x in range(n):
            if (x, y) in glyph:
                out += bytes((*fr, 255))
            elif kind == "color":
                out += bytes((*br, round(corner_alpha(n, spec["r"], x, y) * 255)))
            else:
                out += b"\0\0\0\0"
    return bytes(out)


def png(n, rgba):
    raw = b"".join(b"\0" + rgba[y * n * 4 : (y + 1) * n * 4] for y in range(n))
    chunk = lambda t, d: struct.pack(">I", len(d)) + t + d + struct.pack(">I", zlib.crc32(t + d) & 0xFFFFFFFF)
    return (
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", struct.pack(">IIBBBBB", n, n, 8, 6, 0, 0, 0))
        + chunk(b"IDAT", zlib.compress(raw, 9))
        + chunk(b"IEND", b"")
    )


def ico(images):
    """images: [(尺寸, png 字节)]。每张都用 PNG 存(Vista 起支持)。"""
    head = struct.pack("<HHH", 0, 1, len(images))
    offset = 6 + 16 * len(images)
    entries, data = b"", b""
    for n, p in images:
        dim = 0 if n >= 256 else n
        entries += struct.pack("<BBBBHHII", dim, dim, 0, 0, 1, 32, len(p), offset + len(data))
        data += p
    return head + entries + data


APP_SIZES = (16, 20, 24, 32, 40, 48, 64, 256)
TRAY_SIZES = (16, 20, 24, 32, 40, 48)


def rgba_for(kind, n, fg):
    return pixel_rgba(kind, n, fg) if (kind, n) in PIXEL_SPECS else vector_rgba(kind, n, fg)


def build_icons(dest):
    """写出程序用的三个 ICO:程序图标、深色任务栏用(白色)、浅色任务栏用(深色)。"""
    dest.mkdir(parents=True, exist_ok=True)
    sets = {
        "qingyu.ico": [(n, png(n, rgba_for("color", n, WHITE))) for n in APP_SIZES],
        "tray-dark.ico": [(n, png(n, rgba_for("tray", n, WHITE))) for n in TRAY_SIZES],
        "tray-light.ico": [(n, png(n, rgba_for("tray", n, DARK))) for n in TRAY_SIZES],
    }
    for name, images in sets.items():
        (dest / name).write_bytes(ico(images))
    return list(sets)


def main():
    files = {}
    files["logo-d.svg"] = vector_svg("color", WHITE)
    files["logo-d-tray-white.svg"] = vector_svg("tray", WHITE)
    files["logo-d-tray-dark.svg"] = vector_svg("tray", DARK)
    for n in (16, 20, 24, 32):
        files[f"logo-d-{n}.svg"] = pixel_svg("color", n, WHITE)
        files[f"logo-d-tray-white-{n}.svg"] = pixel_svg("tray", n, WHITE)
        files[f"logo-d-tray-dark-{n}.svg"] = pixel_svg("tray", n, DARK)
    for name, text in files.items():
        (OUT / name).write_text(text, encoding="utf-8")
    (OUT / "feather-d.html").write_text(preview(files), encoding="utf-8")
    print(f"wrote {len(files) + 1} files to {OUT}")
    icons = OUT.parents[2] / "crates" / "app" / "resources" / "icons"
    print(f"wrote {build_icons(icons)} to {icons}")


def img(files, name, size, zoom=1):
    svg = files[name].replace(
        "<svg ", f'<svg style="width:{size * zoom}px;height:{size * zoom}px;display:block" ', 1
    )
    return f'<div class="cell">{svg}<span>{size}{"×" + str(zoom) if zoom > 1 else ""}</span></div>'


def pick(kind, n, tray_color="white"):
    if kind == "color":
        return f"logo-d-{n}.svg" if n <= 32 else "logo-d.svg"
    return f"logo-d-tray-{tray_color}-{n}.svg" if n <= 32 else f"logo-d-tray-{tray_color}.svg"


def preview(files):
    sizes = (16, 20, 24, 32, 40, 48, 64, 256)
    tray_sizes = (16, 20, 24, 32, 40, 48)
    real = lambda kind, tc="white": "".join(img(files, pick(kind, n, tc), n) for n in sizes if kind == "color" or n in tray_sizes)
    zoomed = lambda kind, tc="white": "".join(img(files, pick(kind, n, tc), n, 6) for n in (16, 20, 24, 32))
    return f"""<!DOCTYPE html>
<html lang="zh-CN"><head><meta charset="utf-8"><title>轻语 · 几何羽 各尺寸</title>
<style>
body {{ font: 14px/1.6 "Segoe UI", "Microsoft YaHei", sans-serif; margin: 24px; background: #F4F5F7; color: #1C1D21; }}
h1 {{ font-size: 20px; margin: 0 0 4px; }} h2 {{ font-size: 15px; margin: 24px 0 8px; }}
p {{ margin: 0 0 12px; color: #555; max-width: 60em; }}
.row {{ display: flex; align-items: flex-end; gap: 18px; padding: 14px 16px; border-radius: 8px; flex-wrap: wrap; }}
.cell {{ display: flex; flex-direction: column; align-items: center; gap: 4px; }}
.cell span {{ font: 11px Consolas, monospace; color: #888; }}
.white {{ background: #fff; border: 1px solid #E3E5EA; }} .dark {{ background: #202020; }} .light {{ background: #F3F3F3; border: 1px solid #E3E5EA; }}
.dark span {{ color: #aaa; }}
svg {{ image-rendering: pixelated; }}
</style></head><body>
<h1>轻语 · 几何羽(方案 D)各尺寸</h1>
<p>羽毛转成 45 度:羽轴是像素对角线,羽枝是竖线和横线,所以 16 ~ 32 像素可以逐像素对齐(这几档是手工像素图,40 及以上用矢量图)。托盘版不带底色,深色任务栏用白色,浅色任务栏用深色。注意:浏览器按显示缩放放大,150% 缩放的屏幕上"16"实际占 24 个物理像素;"×6"那几行是把真实像素放大 6 倍,看的是任务栏和托盘里的真实效果。</p>

<h2>程序图标(资源管理器、任务栏、Alt+Tab)</h2>
<div class="row white">{real("color")}</div>
<div class="row dark">{real("color")}</div>
<h2>程序图标 · 真实像素放大 6 倍</h2>
<div class="row white">{zoomed("color")}</div>

<h2>托盘 · 深色任务栏(白色)</h2>
<div class="row dark">{real("tray", "white")}</div>
<div class="row dark">{zoomed("tray", "white")}</div>
<h2>托盘 · 浅色任务栏(深色)</h2>
<div class="row light">{real("tray", "dark")}</div>
<div class="row light">{zoomed("tray", "dark")}</div>
</body></html>
"""


if __name__ == "__main__":
    main()
