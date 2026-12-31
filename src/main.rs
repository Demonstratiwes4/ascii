//! Генератор анимированных ASCII-обоев.
//!
//! Сцена: медленно вращающийся 3D-тор из символов с направленным светом,
//! поверх волнового фона, дрейфующих символов-пылинок и мягкого свечения.
//! Все фазы периодичны: последний кадр плавно переходит в первый.
//!
//! Кадры рендерятся в память и передаются в ffmpeg через stdin (rawvideo rgb24),
//! который кодирует H.264 в MP4. Проект не имеет внешних зависимостей Rust.

mod arch;
mod font;

use std::f32::consts::PI;
use std::io::Write;
use std::process::{exit, Command, Stdio};

use font::{GLYPHS, GLYPH_H as CH, GLYPH_W as CW, RAMP};

const RAMP_LEN: usize = RAMP.len();
const BG_COLOR: [f32; 3] = [4.0, 7.0, 12.0];
const BG_STOPS: [[f32; 3]; 4] = [
    [10.0, 28.0, 38.0],
    [19.0, 62.0, 76.0],
    [35.0, 108.0, 118.0],
    [58.0, 152.0, 156.0],
];
const OBJ_STOPS: [[f32; 3]; 7] = [
    [18.0, 58.0, 72.0],
    [28.0, 112.0, 130.0],
    [58.0, 184.0, 194.0],
    [140.0, 236.0, 230.0],
    [235.0, 246.0, 224.0],
    [255.0, 214.0, 146.0],
    [255.0, 158.0, 102.0],
];
const BG_PAL_LEN: usize = 12;
const OBJ_PAL_LEN: usize = 18;
pub(crate) const GLOW_DIV: usize = 8;
const TORUS_R: f32 = 1.55;
const TORUS_MINOR_R: f32 = 0.56;
const TORUS_NU: usize = 260;
const TORUS_NV: usize = 92;

// ---------- параметры командной строки ----------

struct Options {
    scene: String,
    width: usize,
    height: usize,
    fps: u32,
    duration: f32,
    out: String,
    ffmpeg: String,
}

fn die(msg: &str) -> ! {
    eprintln!("Ошибка: {msg}");
    exit(1)
}

fn usage() -> ! {
    println!(
        "ascii-wallpaper [--scene torus|arch] [--width 1920] [--height 1080] [--fps 24] [--duration 12] \
         [--out ascii-wallpaper.mp4] [--ffmpeg ffmpeg]\n\
         Переменная окружения FFMPEG тоже задаёт путь к ffmpeg."
    );
    exit(0)
}

fn parse_args() -> Options {
    let mut o = Options {
        scene: "torus".into(),
        width: 1920,
        height: 1080,
        fps: 24,
        duration: 12.0,
        out: "ascii-wallpaper.mp4".into(),
        ffmpeg: std::env::var("FFMPEG").unwrap_or_else(|_| "ffmpeg".into()),
    };
    let mut it = std::env::args().skip(1);
    while let Some(flag) = it.next() {
        let mut value = || {
            it.next()
                .unwrap_or_else(|| die(&format!("нет значения для {flag}")))
        };
        match flag.as_str() {
            "--width" => o.width = value().parse().unwrap_or_else(|_| die("--width")),
            "--height" => o.height = value().parse().unwrap_or_else(|_| die("--height")),
            "--fps" => o.fps = value().parse().unwrap_or_else(|_| die("--fps")),
            "--duration" => o.duration = value().parse().unwrap_or_else(|_| die("--duration")),
            "--out" => o.out = value(),
            "--ffmpeg" => o.ffmpeg = value(),
            "--scene" => o.scene = value(),
            "-h" | "--help" => usage(),
            other => die(&format!("неизвестный параметр {other}")),
        }
    }
    if o.scene != "torus" && o.scene != "arch" {
        die("--scene: torus или arch");
    }
    if o.width % 2 != 0 || o.height % 2 != 0 {
        die("ширина и высота должны быть чётными (требование yuv420p)");
    }
    if o.width < CW * 8 || o.height < CH * 8 {
        die("слишком маленькое разрешение");
    }
    o
}

// ---------- малая математика ----------

type Vec3 = [f32; 3];
type Mat3 = [[f32; 3]; 3];

fn dot(a: Vec3, b: Vec3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn normalize(v: Vec3) -> Vec3 {
    let l = dot(v, v).sqrt();
    [v[0] / l, v[1] / l, v[2] / l]
}

fn mat_mul(a: &Mat3, b: &Mat3) -> Mat3 {
    let mut r = [[0.0f32; 3]; 3];
    for i in 0..3 {
        for j in 0..3 {
            r[i][j] = (0..3).map(|k| a[i][k] * b[k][j]).sum();
        }
    }
    r
}

fn mat_vec(m: &Mat3, v: Vec3) -> Vec3 {
    [dot(m[0], v), dot(m[1], v), dot(m[2], v)]
}

fn rot_x(a: f32) -> Mat3 {
    let (c, s) = (a.cos(), a.sin());
    [[1.0, 0.0, 0.0], [0.0, c, -s], [0.0, s, c]]
}

fn rot_y(a: f32) -> Mat3 {
    let (c, s) = (a.cos(), a.sin());
    [[c, 0.0, s], [0.0, 1.0, 0.0], [-s, 0.0, c]]
}

fn rot_z(a: f32) -> Mat3 {
    let (c, s) = (a.cos(), a.sin());
    [[c, -s, 0.0], [s, c, 0.0], [0.0, 0.0, 1.0]]
}

/// Линейная интерполяция палитры между опорными цветами.
fn palette(stops: &[[f32; 3]], n: usize) -> Vec<[f32; 3]> {
    (0..n)
        .map(|i| {
            let pos = i as f32 / (n - 1) as f32 * (stops.len() - 1) as f32;
            let i0 = (pos.floor() as usize).min(stops.len() - 2);
            let f = pos - i0 as f32;
            let (a, b) = (stops[i0], stops[i0 + 1]);
            [
                a[0] + (b[0] - a[0]) * f,
                a[1] + (b[1] - a[1]) * f,
                a[2] + (b[2] - a[2]) * f,
            ]
        })
        .collect()
}

/// Детерминированный генератор случайных чисел (xorshift64*).
pub(crate) struct Rng(pub u64);

impl Rng {
    fn next_u64(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    /// Равномерное число в [0, 1).
    pub(crate) fn unit(&mut self) -> f32 {
        (self.next_u64() >> 40) as f32 / (1u64 << 24) as f32
    }
}

// ---------- сцена ----------

struct Dust {
    px: f32,
    py: usize,
    speed: f32,
    level: usize,
    ch: usize,
}

struct Scene {
    w: usize,
    h: usize,
    cols: usize,
    rows: usize,
    bg_pal: Vec<[f32; 3]>,
    obj_pal: Vec<[f32; 3]>,
    /// Множитель яркости по пикселям (виньетка), 1.0 в центре.
    vignette: Vec<f32>,
    dust: Vec<Dust>,
}

impl Scene {
    fn new(w: usize, h: usize) -> Self {
        let cols = w / CW;
        let rows = h / CH;

        let mut vignette = Vec::with_capacity(w * h);
        for y in 0..h {
            for x in 0..w {
                let nx = (x as f32 / w as f32 - 0.5) * 2.0;
                let ny = (y as f32 / h as f32 - 0.5) * 2.0;
                let rad = (nx * nx + ny * ny).sqrt();
                let a = ((rad - 0.65) / 0.85).clamp(0.0, 1.0).powf(1.6) * 145.0;
                vignette.push(1.0 - a / 255.0);
            }
        }

        let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
        let dust = (0..110)
            .map(|_| Dust {
                px: rng.unit() * cols as f32,
                py: (rng.unit() * rows as f32) as usize % rows,
                speed: 0.4 + rng.unit() * 1.4,
                level: 1 + (rng.unit() * 3.0) as usize,
                ch: 1 + (rng.unit() * 4.0) as usize,
            })
            .collect();

        Scene {
            w,
            h,
            cols,
            rows,
            bg_pal: palette(&BG_STOPS, BG_PAL_LEN),
            obj_pal: palette(&OBJ_STOPS, OBJ_PAL_LEN),
            vignette,
            dust,
        }
    }
}

/// Один кадр. `t` в [0, 1) — положение внутри цикла.
fn render(s: &Scene, t: f32, out: &mut [f32]) {
    let phase = 2.0 * PI * t;
    let n = s.cols * s.rows;
    let mut glyph = vec![0u8; n];
    let mut color = vec![0u8; n];
    let mut is_obj = vec![false; n];
    let mut depth = vec![f32::NEG_INFINITY; n];

    // 1. Фоновое волновое поле.
    for r in 0..s.rows {
        for c in 0..s.cols {
            let x = (c as f32 + 0.5) / s.cols as f32;
            let y = (r as f32 + 0.5) / s.rows as f32;
            let dx = (x - 0.5) * 2.0;
            let dy = (y - 0.5) * 2.0;
            let rad = (dx * dx + (dy * 1.25).powi(2)).sqrt();
            let wave = ((5.0 * dx + 3.2 * dy + phase).sin()
                + (3.6 * dy - 4.4 * dx - phase).sin()
                + 0.7 * (7.5 * rad - 2.0 * phase).sin())
                / 2.7;
            let wave = 0.5 + 0.5 * wave;
            let focus = (1.25 - 0.55 * rad).clamp(0.25, 1.0);
            let bg_val = (wave * focus * 0.62).clamp(0.0, 1.0);
            let gi = ((bg_val * (RAMP_LEN - 1) as f32 * 0.55) as usize).min(RAMP_LEN - 1);
            let ci = ((bg_val * (BG_PAL_LEN - 1) as f32) as usize).min(BG_PAL_LEN - 1);
            glyph[r * s.cols + c] = gi as u8;
            color[r * s.cols + c] = ci as u8;
        }
    }

    // 2. Пылинки символов (дрейфуют по горизонтали с заворачиванием).
    for d in &s.dust {
        let cx = ((d.px + t * d.speed).rem_euclid(s.cols as f32) as usize).min(s.cols - 1);
        let idx = d.py * s.cols + cx;
        glyph[idx] = glyph[idx].max(d.ch as u8);
        color[idx] = color[idx].max((d.level + 2).min(BG_PAL_LEN - 1) as u8);
    }

    // 3. Тор: вращение, проекция и z-буфер по ячейкам сетки символов.
    let ax = 0.62 + 0.24 * phase.sin();
    let ay = phase; // ровно один оборот за цикл
    let az = 0.16 * (2.0 * phase).sin();
    let m = mat_mul(&rot_z(az), &mat_mul(&rot_y(ay), &rot_x(ax)));
    let scale = s.w.min(s.h) as f32 * 0.215;
    let light = normalize([-0.45, 0.55, 0.70]);
    let spec_dir = normalize([-0.25, 0.35, 0.90]);

    for iu in 0..TORUS_NU {
        let u = 2.0 * PI * iu as f32 / TORUS_NU as f32;
        let (cu, su) = (u.cos(), u.sin());
        for iv in 0..TORUS_NV {
            let v = 2.0 * PI * iv as f32 / TORUS_NV as f32;
            let (cv, sv) = (v.cos(), v.sin());
            let ring = TORUS_R + TORUS_MINOR_R * cv;
            let p = [ring * cu, ring * su, TORUS_MINOR_R * sv];
            let nn = [cv * cu, cv * su, sv];
            let rp = mat_vec(&m, p);
            let rn = mat_vec(&m, nn);

            let persp = 5.4 / (5.4 - rp[2]);
            let px = s.w as f32 * 0.5 + rp[0] * scale * persp;
            let py = s.h as f32 * 0.5 - rp[1] * scale * persp;
            let col = (px / CW as f32).floor();
            let row = (py / CH as f32).floor();
            if col < 0.0 || row < 0.0 || col >= s.cols as f32 || row >= s.rows as f32 {
                continue;
            }
            let idx = row as usize * s.cols + col as usize;
            if rp[2] < depth[idx] {
                continue; // за другой поверхностью
            }
            depth[idx] = rp[2];

            // Освещение: направленный свет, блик, полосы по долготе и глубина.
            let diff = dot(rn, light).max(0.0);
            let spec = dot(rn, spec_dir).max(0.0).powi(10);
            let stripe = 0.8 + 0.2 * (14.0 * u + 3.0 * v).cos();
            let depth_f = ((rp[2] + 2.2) / 4.4).clamp(0.0, 1.0);
            let lum = ((0.26 + 0.92 * diff + 0.30 * spec) * stripe * (0.62 + 0.38 * depth_f))
                .clamp(0.0, 1.0);
            let og = ((lum * (RAMP_LEN - 1) as f32 * 0.92 + 1.0) as usize).clamp(1, RAMP_LEN - 1);
            let oc = ((lum * (OBJ_PAL_LEN - 1) as f32) as usize).min(OBJ_PAL_LEN - 1);
            glyph[idx] = og as u8;
            color[idx] = oc as u8;
            is_obj[idx] = true;
        }
    }

    // 4. Свечение (bloom) от ярких символов тора, считается в 1/8 разрешения.
    let gw = s.w / GLOW_DIV;
    let gh = s.h / GLOW_DIV;
    let mut glow = vec![[0.0f32; 3]; gw * gh];
    for r in 0..s.rows {
        for c in 0..s.cols {
            let idx = r * s.cols + c;
            let gi = glyph[idx] as usize;
            if !is_obj[idx] || gi < 6 {
                continue;
            }
            let base = s.obj_pal[color[idx] as usize];
            let k = (gi - 5) as f32 / (RAMP_LEN - 5) as f32;
            let gx0 = c * CW / GLOW_DIV;
            let gy0 = r * CH / GLOW_DIV;
            let val = [base[0] * 0.55 * k, base[1] * 0.65 * k, base[2] * 0.7 * k];
            for gy in gy0..(gy0 + 2).min(gh) {
                for gx in gx0..(gx0 + 2).min(gw) {
                    let g = &mut glow[gy * gw + gx];
                    for ch in 0..3 {
                        g[ch] = g[ch].max(val[ch]);
                    }
                }
            }
        }
    }
    let glow = blur_box3(&glow, gw, gh, 7);

    // 5. Сборка кадра: фон, свечение (screen), символы (over), виньетка.
    let w = s.w;
    for y in 0..s.h {
        for x in 0..w {
            let gx = ((x as f32 + 0.5) / GLOW_DIV as f32 - 0.5).clamp(0.0, (gw - 1) as f32);
            let gy = ((y as f32 + 0.5) / GLOW_DIV as f32 - 0.5).clamp(0.0, (gh - 1) as f32);
            let b = sample_bilinear(&glow, gw, gx, gy);
            let o = (y * w + x) * 3;
            for ch in 0..3 {
                let a = BG_COLOR[ch] / 255.0;
                let bl = b[ch] / 255.0;
                out[o + ch] = 255.0 * (1.0 - (1.0 - a) * (1.0 - bl));
            }
        }
    }

    for r in 0..s.rows {
        for c in 0..s.cols {
            let idx = r * s.cols + c;
            let gi = glyph[idx] as usize;
            if gi == 0 {
                continue;
            }
            let col = if is_obj[idx] {
                s.obj_pal[color[idx] as usize]
            } else {
                s.bg_pal[color[idx] as usize]
            };
            let tile = &GLYPHS[gi];
            for y in 0..CH {
                for x in 0..CW {
                    let a = tile[y * CW + x] as f32 / 255.0;
                    if a == 0.0 {
                        continue;
                    }
                    let o = ((r * CH + y) * w + (c * CW + x)) * 3;
                    for ch in 0..3 {
                        out[o + ch] = out[o + ch] * (1.0 - a) + col[ch] * a;
                    }
                }
            }
        }
    }

    for (i, px) in out.iter_mut().enumerate() {
        *px *= s.vignette[i / 3];
    }
}

/// Три прохода box-blur дают приближение к гауссовскому размытию.
pub(crate) fn blur_box3(src: &[[f32; 3]], w: usize, h: usize, radius: usize) -> Vec<[f32; 3]> {
    let mut a = src.to_vec();
    for _ in 0..3 {
        a = box_pass(&a, w, h, radius, true);
        a = box_pass(&a, w, h, radius, false);
    }
    a
}

fn box_pass(src: &[[f32; 3]], w: usize, h: usize, rad: usize, horizontal: bool) -> Vec<[f32; 3]> {
    let mut dst = vec![[0.0f32; 3]; w * h];
    let norm = 1.0 / (2 * rad + 1) as f32;
    for y in 0..h {
        for x in 0..w {
            let mut acc = [0.0f32; 3];
            for k in 0..=2 * rad {
                let (sx, sy) = if horizontal {
                    ((x + k).saturating_sub(rad).min(w - 1), y)
                } else {
                    (x, (y + k).saturating_sub(rad).min(h - 1))
                };
                let p = src[sy * w + sx];
                acc[0] += p[0];
                acc[1] += p[1];
                acc[2] += p[2];
            }
            dst[y * w + x] = [acc[0] * norm, acc[1] * norm, acc[2] * norm];
        }
    }
    dst
}

pub(crate) fn sample_bilinear(g: &[[f32; 3]], w: usize, x: f32, y: f32) -> [f32; 3] {
    let x0 = x.floor() as usize;
    let y0 = y.floor() as usize;
    let x1 = (x0 + 1).min(w - 1);
    let h = g.len() / w;
    let y1 = (y0 + 1).min(h - 1);
    let fx = x - x0 as f32;
    let fy = y - y0 as f32;
    let p00 = g[y0 * w + x0];
    let p10 = g[y0 * w + x1];
    let p01 = g[y1 * w + x0];
    let p11 = g[y1 * w + x1];
    let mut r = [0.0f32; 3];
    for ch in 0..3 {
        let top = p00[ch] + (p10[ch] - p00[ch]) * fx;
        let bot = p01[ch] + (p11[ch] - p01[ch]) * fx;
        r[ch] = top + (bot - top) * fy;
    }
    r
}

fn main() {
    let o = parse_args();
    let frames = (o.fps as f32 * o.duration).round() as usize;
    if frames == 0 {
        die("длительность и fps дают ноль кадров");
    }
    let render_fn: Box<dyn Fn(f32, &mut [f32])> = if o.scene == "arch" {
        let a = arch::ArchScene::new(o.width, o.height);
        Box::new(move |t, buf| arch::render(&a, t, buf))
    } else {
        let sc = Scene::new(o.width, o.height);
        Box::new(move |t, buf| render(&sc, t, buf))
    };
    let size = format!("{}x{}", o.width, o.height);
    let fps = o.fps.to_string();

    let mut child = Command::new(&o.ffmpeg)
        .args(["-y", "-loglevel", "error"])
        .args(["-f", "rawvideo", "-pix_fmt", "rgb24", "-s", &size, "-r", &fps, "-i", "-"])
        .args(["-an", "-c:v", "libx264", "-preset", "medium", "-crf", "18"])
        .args(["-pix_fmt", "yuv420p", "-movflags", "+faststart", &o.out])
        .stdin(Stdio::piped())
        .spawn()
        .unwrap_or_else(|e| die(&format!("не удалось запустить ffmpeg ({}): {e}", o.ffmpeg)));

    let mut stdin = child.stdin.take().expect("stdin ffmpeg");
    let mut float_buf = vec![0.0f32; o.width * o.height * 3];
    let mut bytes = vec![0u8; o.width * o.height * 3];

    for i in 0..frames {
        let t = i as f32 / frames as f32;
        render_fn(t, &mut float_buf);
        for (b, f) in bytes.iter_mut().zip(&float_buf) {
            *b = f.round().clamp(0.0, 255.0) as u8;
        }
        if stdin.write_all(&bytes).is_err() {
            die("ffmpeg закрыл поток раньше времени");
        }
        if (i + 1) % 24 == 0 || i + 1 == frames {
            println!("кадр {}/{}", i + 1, frames);
        }
    }
    drop(stdin);

    match child.wait() {
        Ok(st) if st.success() => println!("Готово: {}", o.out),
        _ => die("ffmpeg завершился с ошибкой"),
    }
}
