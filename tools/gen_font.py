#!/usr/bin/env python3
"""Одноразовый генератор src/font.rs.

Растеризует символы палитры моноширинным шрифтом в альфа-маски 12x20
и пишет их как статические массивы Rust (без внешних зависимостей в самом проекте).

Использование:
    python3 tools/gen_font.py /usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf > src/font.rs
"""
import sys

from PIL import Image, ImageDraw, ImageFont

RAMP = " .,:;-=+*oO#%@"
W, H = 12, 20

font = ImageFont.truetype(sys.argv[1], 16)
glyphs = []
for ch in RAMP:
    img = Image.new("L", (W, H), 0)
    if ch != " ":
        ImageDraw.Draw(img).text((W // 2, H // 2 - 1), ch, font=font, fill=255, anchor="mm")
    glyphs.append(list(img.tobytes()))

print("// Сгенерировано tools/gen_font.py. Не редактировать вручную.")
print(f"pub const GLYPH_W: usize = {W};")
print(f"pub const GLYPH_H: usize = {H};")
print(f'pub const RAMP: &[u8] = b"{RAMP}";')
print(f"pub static GLYPHS: [[u8; {W * H}]; {len(RAMP)}] = [")
for g in glyphs:
    print("    [" + ", ".join(str(v) for v in g) + "],")
print("];")
