# ascii

Генератор анимированных ASCII-обоев на Rust: 1920×1080, H.264 MP4, 24 fps,
12 секунд, бесшовный цикл. Сцена — вращающийся 3D-тор из символов на волновом фоне.

Внешних крейтов нет (только стандартная библиотека). Кодирование делает `ffmpeg`.

## Сборка и запуск

```bash
cargo build --release
./target/release/ascii-wallpaper --out ascii-wallpaper.mp4
```

Параметры:

| флаг | по умолчанию |
|---|---|
| `--width` | 1920 |
| `--height` | 1080 |
| `--fps` | 24 |
| `--duration` | 12 (длина цикла, сек) |
| `--out` | ascii-wallpaper.mp4 |
| `--ffmpeg` | ffmpeg (или переменная `FFMPEG`) |

Нужен `ffmpeg` с libx264 в PATH.

## Структура

- `src/main.rs` — рендер сцены, z-буфер, освещение, свечение, запуск ffmpeg
- `src/font.rs` — растровые маски символов (12×20), генерируется скриптом
- `tools/gen_font.py` — одноразовая генерация `src/font.rs` из TTF (нужен Pillow)

Готовые MP4 не хранятся в git, они выкладываются в GitHub Releases.
