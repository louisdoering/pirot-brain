#!/usr/bin/env python3
"""Render the Pirot app icon from the sprite in ui/bird.js (single source of truth).

Usage: make-icon.py <out.iconset dir>
Pure standard library: the PNGs are written by hand with zlib.
"""
import os, re, struct, sys, zlib

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
src = open(os.path.join(ROOT, "ui", "bird.js"), encoding="utf-8").read()
block = re.search(r"const BASE = \[(.*?)\];", src, re.S).group(1)
SPRITE = re.findall(r'"([^"]*)"', block)
SW = 28
SPRITE = [r.ljust(SW, ".") for r in SPRITE]
SH = len(SPRITE)

def hexc(h):
    h = h.lstrip("#")
    return tuple(int(h[i:i + 2], 16) for i in (0, 2, 4)) + (255,)

PAL = {k: hexc(v) for k, v in {"o": "#0b1117", "L": "#F0F5F7", "B": "#B8D0DE", "M": "#7394AC", "D": "#354B60", "e": "#101820"}.items()}
BG, BG2, EDGE = hexc("#101820"), hexc("#18242f"), hexc("#22323f")

def render(size):
    """Icon on a 1024 design grid, downsampled by nearest neighbour so pixels stay crisp."""
    G = 1024
    img = [[(0, 0, 0, 0)] * G for _ in range(G)]
    unit = 20
    x0, y0, x1, y1 = 100, 100, 924, 924  # macOS icon tile area (with the standard margin)
    steps = 5  # stepped pixel corners
    def inside(x, y):
        if not (x0 <= x < x1 and y0 <= y < y1):
            return False
        cx = min(x - x0, x1 - 1 - x) // unit
        cy = min(y - y0, y1 - 1 - y) // unit
        return cx + cy >= steps - 1 if cx < steps and cy < steps else True
    for y in range(y0, y1):
        row = img[y]
        for x in range(x0, x1):
            if not inside(x, y):
                continue
            # 2px edge highlight on the tile, then a halftone floor in the lower part
            if not inside(x - unit // 2, y) or not inside(x, y - unit // 2) or not inside(x + unit // 2, y) or not inside(x, y + unit // 2):
                row[x] = EDGE
                continue
            ux, uy = (x - x0) // unit, (y - y0) // unit
            band = uy - 27
            if band >= 0 and ((ux + uy) % 2 == 0 or band >= 6):
                row[x] = BG2
            else:
                row[x] = BG
    # the parrot: 28×33 sprite at 22 px per pixel, centred
    s = 22
    ox = (G - SW * s) // 2 + 10
    oy = (G - SH * s) // 2 + 6
    for sy, r in enumerate(SPRITE):
        for sx, ch in enumerate(r):
            if ch == ".":
                continue
            if ch == "h":
                ch = "M" if (sx + sy) % 2 else "B"
            elif ch == "d":
                ch = "D" if (sx + sy) % 2 else "M"
            c = PAL[ch]
            for yy in range(oy + sy * s, oy + sy * s + s):
                img[yy][ox + sx * s: ox + sx * s + s] = [c] * s
    if size == G:
        return img
    # box filter for small sizes keeps edges clean without blurring the shape
    f = G / size
    out = []
    for y in range(size):
        ry0, ry1 = int(y * f), max(int(y * f) + 1, int((y + 1) * f))
        line = []
        for x in range(size):
            rx0, rx1 = int(x * f), max(int(x * f) + 1, int((x + 1) * f))
            acc = [0, 0, 0, 0]; n = 0
            for yy in range(ry0, ry1, max(1, (ry1 - ry0) // 4)):
                for xx in range(rx0, rx1, max(1, (rx1 - rx0) // 4)):
                    p = img[yy][xx]; a = p[3]
                    acc[0] += p[0] * a; acc[1] += p[1] * a; acc[2] += p[2] * a; acc[3] += a; n += 1
            a = acc[3]
            line.append((acc[0] // a, acc[1] // a, acc[2] // a, a // n) if a else (0, 0, 0, 0))
        out.append(line)
    return out

def write_png(path, px):
    h, w = len(px), len(px[0])
    raw = b"".join(b"\x00" + bytes(v for p in row for v in p) for row in px)
    def chunk(t, d):
        c = struct.pack(">I", len(d)) + t + d
        return c + struct.pack(">I", zlib.crc32(t + d) & 0xFFFFFFFF)
    with open(path, "wb") as f:
        f.write(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 6, 0, 0, 0))
                + chunk(b"IDAT", zlib.compress(raw, 9)) + chunk(b"IEND", b""))

if __name__ == "__main__":
    out = sys.argv[1]
    os.makedirs(out, exist_ok=True)
    cache = {}
    for base in (16, 32, 128, 256, 512):
        for scale in (1, 2):
            px = base * scale
            if px not in cache:
                cache[px] = render(px)
            name = f"icon_{base}x{base}{'@2x' if scale == 2 else ''}.png"
            write_png(os.path.join(out, name), cache[px])
    print("icon:", len(cache), "sizes")
