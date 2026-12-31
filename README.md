# ascii

Генератор анимированных ASCII-обоев (1920×1080, MP4, бесшовный цикл).

## Запуск

```bash
python3 -m venv .venv && .venv/bin/pip install pillow numpy imageio-ffmpeg
.venv/bin/python generate_wallpaper.py
```

Параметры: `--width`, `--height`, `--fps`, `--duration` (длина цикла, сек), `--out`, `--poster`.
Готовые MP4/PNG в git не хранятся (они большие).
