#!/usr/bin/env python3
"""Генератор бесшовного анимированного ASCII-обоев (1920x1080, H.264 MP4).

Сцена: медленно вращающийся 3D-тор из ASCII-символов с направленным светом,
поверх спокойного волнового поля и редких «пылинок» символов.
Все фазы периодичны, поэтому последний кадр плавно переходит в первый.

Зависимости: pillow, numpy, imageio-ffmpeg
    pip install pillow numpy imageio-ffmpeg
"""

import argparse
import math
import os
import subprocess
import sys

import numpy as np
from PIL import Image, ImageChops, ImageDraw, ImageFilter, ImageFont

import imageio_ffmpeg

RAMP = " .,:;-=+*oO#%@"  # от пустоты к плотным символам
CELL_W, CELL_H = 12, 20
BG_COLOR = (4, 7, 12)

# Палитры: фон (холодный глубокий бирюзовый) и объект (бирюза -> тёплый янтарь)
BG_STOPS = [(10, 28, 38), (19, 62, 76), (35, 108, 118), (58, 152, 156)]
OBJ_STOPS = [
    (18, 58, 72),
    (28, 112, 130),
    (58, 184, 194),
    (140, 236, 230),
    (235, 246, 224),
    (255, 214, 146),
    (255, 158, 102),
]


def palette(stops, size):
    """Линейная интерполяция палитры из цветов-опорных точек."""
    x = np.linspace(0, 1, size)
    sx = np.linspace(0, 1, len(stops))
    arr = np.array(stops, dtype=float)
    return [
        tuple(int(round(v)) for v in [np.interp(x, sx, arr[:, c]) for c in range(3)])
        for x in x
    ]


def find_font():
    candidates = [
        "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
        "/usr/share/fonts/truetype/liberation2/LiberationMono-Regular.ttf",
        "/usr/share/fonts/truetype/freefont/FreeMono.ttf",
    ]
    for path in candidates:
        if os.path.exists(path):
            return path
    return None


def build_atlas(font, bg_pal, obj_pal):
    """Предрендер глифов: (палитра, индекс цвета, индекс глифа) -> RGBA-тайл."""
    atlas = {}
    for name, pal in (("bg", bg_pal), ("obj", obj_pal)):
        for ci, color in enumerate(pal):
            for gi, ch in enumerate(RAMP):
                if ch == " ":
                    continue
                tile = Image.new("RGBA", (CELL_W, CELL_H), (0, 0, 0, 0))
                d = ImageDraw.Draw(tile)
                # лёгкое свечение символа за счёт полупрозрачной тени
                d.text((CELL_W // 2, CELL_H // 2 - 1), ch, font=font,
                       fill=(*color, 255), anchor="mm")
                atlas[(name, ci, gi)] = tile
    return atlas


def rot_matrix(ax, ay, az):
    cx, sx = math.cos(ax), math.sin(ax)
    cy, sy = math.cos(ay), math.sin(ay)
    cz, sz = math.cos(az), math.sin(az)
    rx = np.array([[1, 0, 0], [0, cx, -sx], [0, sx, cx]])
    ry = np.array([[cy, 0, sy], [0, 1, 0], [-sy, 0, cy]])
    rz = np.array([[cz, -sz, 0], [sz, cz, 0], [0, 0, 1]])
    return rz @ ry @ rx


def torus_points(u, v, R=1.55, r=0.56):
    """Параметрические точки тора и их нормали."""
    cu, su = np.cos(u), np.sin(u)
    cv, sv = np.cos(v), np.sin(v)
    ring = R + r * cv
    pts = np.stack([ring * cu, ring * su, r * sv], axis=-1)
    nrm = np.stack([cv * cu, cv * su, sv], axis=-1)
    return pts, nrm


def make_vignette(w, h):
    yy, xx = np.mgrid[0:h, 0:w]
    nx = (xx / w - 0.5) * 2
    ny = (yy / h - 0.5) * 2
    rad = np.sqrt(nx * nx + ny * ny)
    alpha = np.clip((rad - 0.65) / 0.85, 0, 1) ** 1.6 * 145
    return Image.fromarray(alpha.astype(np.uint8), "L")


def render_frame(t, cols, rows, atlas, bg_pal, obj_pal, vignette, dust, w, h):
    """Один кадр: t в [0, 1) — положение в цикле."""
    phase = 2 * math.pi * t

    # Сетка координат в долях экрана
    gy, gx = np.mgrid[0:rows, 0:cols]
    x = (gx + 0.5) / cols
    y = (gy + 0.5) / rows
    dx = (x - 0.5) * 2.0
    dy = (y - 0.5) * 2.0

    # --- Фоновое волновое поле (мягкие интерференционные волны) ---
    rad = np.sqrt(dx * dx + (dy * 1.25) ** 2)
    wave = (
        np.sin(5.0 * dx + 3.2 * dy + phase)
        + np.sin(3.6 * dy - 4.4 * dx - phase)
        + 0.7 * np.sin(7.5 * rad - 2 * phase)
    ) / 2.7
    wave = 0.5 + 0.5 * wave
    # приглушаем края, чтобы композиция не «шумела» по периметру
    focus = np.clip(1.25 - 0.55 * rad, 0.25, 1.0)
    bg_val = np.clip(wave * focus * 0.62, 0, 1)

    glyph_idx = np.clip((bg_val * (len(RAMP) - 1) * 0.55).astype(int), 0, len(RAMP) - 1)
    color_idx = np.clip((bg_val * (len(bg_pal) - 1)).astype(int), 0, len(bg_pal) - 1)

    # --- Пылинки символов, медленно дрейфующие и заворачивающиеся по сетке ---
    for px, py, speed, level, ch in dust:
        cx = int((px + t * speed) % cols)
        cy = int(py) % rows
        glyph_idx[cy, cx] = max(glyph_idx[cy, cx], ch)
        color_idx[cy, cx] = max(color_idx[cy, cx], min(level + 2, len(bg_pal) - 1))

    # --- 3D-тор: параметрическая сетка, вращение, z-буфер ---
    u = np.linspace(0, 2 * math.pi, 260, endpoint=False)
    v = np.linspace(0, 2 * math.pi, 92, endpoint=False)
    U, V = np.meshgrid(u, v, indexing="ij")
    pts, nrm = torus_points(U.ravel(), V.ravel())

    ax = 0.62 + 0.24 * math.sin(phase)
    ay = phase  # ровно один полный оборот за цикл
    az = 0.16 * math.sin(2 * phase)
    M = rot_matrix(ax, ay, az)
    rp = pts @ M.T
    rn = nrm @ M.T

    dist = 5.4
    persp = dist / (dist - rp[:, 2])
    scale = min(w, h) * 0.215
    px = w * 0.5 + rp[:, 0] * scale * persp
    py = h * 0.5 - rp[:, 1] * scale * persp
    col = np.floor(px / CELL_W).astype(int)
    row = np.floor(py / CELL_H).astype(int)
    valid = (col >= 0) & (col < cols) & (row >= 0) & (row < rows)
    col, row, rp, rn, Uf, Vf = (
        col[valid], row[valid], rp[valid], rn[valid], U.ravel()[valid], V.ravel()[valid]
    )

    flat = row * cols + col
    zbuf = np.full(cols * rows, -1e9, dtype=float)
    np.maximum.at(zbuf, flat, rp[:, 2])
    visible = rp[:, 2] >= zbuf[flat] - 1e-6

    # Освещение: направленный свет + мягкий контровой + полосы по долготе
    L = np.array([-0.45, 0.55, 0.70])
    L /= np.linalg.norm(L)
    diff = np.clip(rn @ L, 0, 1)
    spec = np.power(np.clip(rn @ np.array([-0.25, 0.35, 0.90]), 0, 1), 10)
    stripe = 0.80 + 0.20 * np.cos(14 * Uf + 3 * Vf)
    depth = np.clip((rp[:, 2] + 2.2) / 4.4, 0, 1)
    lum = np.clip((0.26 + 0.92 * diff + 0.30 * spec) * stripe * (0.62 + 0.38 * depth), 0, 1)

    og = np.clip((lum * (len(RAMP) - 1) * 0.92 + 1).astype(int), 1, len(RAMP) - 1)
    oc = np.clip((lum * (len(obj_pal) - 1)).astype(int), 0, len(obj_pal) - 1)

    glyph_idx[row[visible], col[visible]] = og[visible]
    color_idx[row[visible], col[visible]] = oc[visible]
    is_obj = np.zeros((rows, cols), dtype=bool)
    is_obj[row[visible], col[visible]] = True

    # --- Сборка кадра из глифов ---
    canvas = Image.new("RGB", (w, h), BG_COLOR)
    ink = Image.new("RGBA", (w, h), (0, 0, 0, 0))
    # карта свечения в 1/8 разрешения — только яркие объектные символы
    glow = Image.new("RGB", (w // 8, h // 8), (0, 0, 0))
    gd = ImageDraw.Draw(glow)

    for r in range(rows):
        y0 = r * CELL_H
        for c in range(cols):
            gi = glyph_idx[r, c]
            if gi == 0:
                continue
            name = "obj" if is_obj[r, c] else "bg"
            tile = atlas.get((name, color_idx[r, c], gi))
            if tile is None:
                continue
            x0 = c * CELL_W
            ink.paste(tile, (x0, y0), tile)
            if is_obj[r, c] and gi >= 6:
                cr, cg, cb = obj_pal[color_idx[r, c]]
                k = (gi - 5) / (len(RAMP) - 5)
                gd.rectangle(
                    (x0 // 8, y0 // 8, x0 // 8 + 1, y0 // 8 + 1),
                    fill=(int(cr * 0.55 * k), int(cg * 0.65 * k), int(cb * 0.7 * k)),
                )

    # Мягкое свечение (bloom) под символами
    bloom = glow.filter(ImageFilter.GaussianBlur(7)).resize((w, h), Image.Resampling.BILINEAR)
    canvas = ImageChops.screen(canvas, bloom)
    canvas = Image.alpha_composite(canvas.convert("RGBA"), ink).convert("RGB")
    # Виньетка
    canvas.paste(Image.new("RGB", (w, h), (0, 0, 0)), (0, 0), vignette)
    return canvas


def make_dust(cols, rows, seed=7):
    rng = np.random.default_rng(seed)
    dust = []
    for _ in range(110):
        px = rng.uniform(0, cols)
        py = rng.integers(0, rows)
        speed = rng.uniform(0.4, 1.8)
        level = int(rng.integers(1, 4))
        ch_idx = int(rng.integers(1, 5))
        dust.append((px, py, speed, level, ch_idx))
    return dust


def main():
    ap = argparse.ArgumentParser(description="ASCII-обои: анимированный MP4")
    ap.add_argument("--width", type=int, default=1920)
    ap.add_argument("--height", type=int, default=1080)
    ap.add_argument("--fps", type=int, default=24)
    ap.add_argument("--duration", type=float, default=12.0, help="длина бесшовного цикла, сек")
    ap.add_argument("--out", default="ascii-wallpaper.mp4")
    ap.add_argument("--poster", default="ascii-wallpaper-preview.png")
    args = ap.parse_args()

    w, h = args.width, args.height
    cols, rows = w // CELL_W, h // CELL_H
    frames = int(round(args.fps * args.duration))

    font_path = find_font()
    if font_path is None:
        sys.exit("Не найден моноширинный шрифт (DejaVuSansMono / LiberationMono / FreeMono)")
    font = ImageFont.truetype(font_path, 16)
    bg_pal = palette(BG_STOPS, 12)
    obj_pal = palette(OBJ_STOPS, 18)
    atlas = build_atlas(font, bg_pal, obj_pal)
    vignette = make_vignette(w, h)
    dust = make_dust(cols, rows)

    ffmpeg = imageio_ffmpeg.get_ffmpeg_exe()
    cmd = [
        ffmpeg, "-y", "-loglevel", "error",
        "-f", "rawvideo", "-vcodec", "rawvideo",
        "-s", f"{w}x{h}", "-pix_fmt", "rgb24", "-r", str(args.fps),
        "-i", "-",
        "-an", "-c:v", "libx264", "-preset", "medium", "-crf", "18",
        "-pix_fmt", "yuv420p", "-movflags", "+faststart",
        args.out,
    ]
    proc = subprocess.Popen(cmd, stdin=subprocess.PIPE)
    try:
        for i in range(frames):
            t = i / frames
            frame = render_frame(t, cols, rows, atlas, bg_pal, obj_pal, vignette, dust, w, h)
            if i == frames // 4:  # удачный кадр для статичного превью
                frame.save(args.poster)
            proc.stdin.write(frame.tobytes())
            if (i + 1) % 24 == 0 or i == frames - 1:
                print(f"кадр {i + 1}/{frames}", flush=True)
    finally:
        proc.stdin.close()
    if proc.wait() != 0:
        sys.exit("Ошибка кодирования ffmpeg")
    print(f"Готово: {args.out}, {args.poster}")


if __name__ == "__main__":
    main()
