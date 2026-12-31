//! Сцена «тёмное фэнтези»: лиловое небо, три слоя гор в дымке, звёзды,
//! облака, луна и большой пурпурный логотип Arch Linux в небе. Всё — символами.
//!
//! Анимация периодична по t в [0, 1): облака покачиваются синусом, горы чуть
//! дышат, звёзды мерцают целым числом циклов, пыль дрейфует на целое число экранов.
//! Поэтому последний кадр плавно переходит в первый.

use std::f32::consts::PI;

use crate::font::{GLYPHS, GLYPH_H as CH, GLYPH_W as CW, RAMP};
use crate::{blur_box3, sample_bilinear, Rng, GLOW_DIV};

type Rgb = [f32; 3];

const RAMP_LEN: usize = RAMP.len();
// Индексы символов в RAMP: " .,:;-=+*oO#%@"
const G_DOT: usize = 1;
const G_COMMA: usize = 2;
const G_EQ: usize = 6;
const G_PLUS: usize = 7;
const G_STAR: usize = 8;
const G_HASH: usize = 11;
const G_PCT: usize = 12;
const G_AT: usize = 13;

const SKY_TOP: Rgb = [7.0, 2.0, 18.0];
const SKY_MID: Rgb = [34.0, 10.0, 62.0];
const SKY_HORIZON: Rgb = [102.0, 40.0, 134.0];
const MOON: Rgb = [228.0, 200.0, 255.0];
const STAR: Rgb = [235.0, 215.0, 255.0];
const CLOUD: Rgb = [130.0, 74.0, 186.0];
const CLOUD_LIT: Rgb = [206.0, 150.0, 255.0];
const LOGO_TOP: Rgb = [214.0, 128.0, 255.0];
const LOGO_BOTTOM: Rgb = [120.0, 40.0, 204.0];
const LOGO_EDGE: Rgb = [255.0, 226.0, 255.0];
const DUST: Rgb = [206.0, 130.0, 255.0];

struct Mountain {
    /// Базовая линия слоя (доля высоты экрана).
    base: f32,
    /// Максимальная высота пиков над базой (доля высоты).
    amp: f32,
    seed: f32,
    body: Rgb,
    rim: Rgb,
    fill: usize,
}

// Слои от дальнего к ближнему: ближний перекрывает дальний.
const MOUNTAINS: [Mountain; 3] = [
    Mountain {
        base: 0.66,
        amp: 0.20,
        seed: 0.0,
        body: [74.0, 30.0, 112.0],
        rim: [176.0, 116.0, 226.0],
        fill: G_DOT,
    },
    Mountain {
        base: 0.78,
        amp: 0.20,
        seed: 1.7,
        body: [38.0, 15.0, 62.0],
        rim: [134.0, 84.0, 186.0],
        fill: G_PLUS,
    },
    Mountain {
        base: 0.90,
        amp: 0.14,
        seed: 3.1,
        body: [11.0, 4.0, 21.0],
        rim: [98.0, 54.0, 142.0],
        fill: G_HASH,
    },
];

pub struct ArchScene {
    w: usize,
    h: usize,
    cols: usize,
    rows: usize,
    vignette: Vec<f32>,
    dust: Vec<Dust>,
}

struct Dust {
    x: usize,
    y0: f32,
    /// Экранов за цикл (целое число, чтобы цикл замыкался).
    speed: f32,
}

#[derive(Clone, Copy)]
struct Cell {
    g: usize,
    fg: Rgb,
    bg: Rgb,
}

/// Хеш клетки в [0, 1): стабильный «шум», не зависящий от кадра.
fn hash(x: i64, y: i64, seed: u64) -> f32 {
    let mut h = seed
        ^ (x as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
        ^ (y as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F);
    h ^= h >> 33;
    h = h.wrapping_mul(0xFF51_AFD7_ED55_8CCD);
    h ^= h >> 33;
    h = h.wrapping_mul(0xC4CE_B9FE_1A85_EC53);
    h ^= h >> 33;
    (h >> 40) as f32 / (1u64 << 24) as f32
}

fn lerp3(a: Rgb, b: Rgb, t: f32) -> Rgb {
    let t = t.clamp(0.0, 1.0);
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

fn sky_color(v: f32) -> Rgb {
    if v < 0.55 {
        lerp3(SKY_TOP, SKY_MID, v / 0.55)
    } else {
        lerp3(SKY_MID, SKY_HORIZON, (v - 0.55) / 0.25)
    }
}

/// Логотип Arch: треугольник с вырезом внизу. Координаты в единицах масштаба логотипа.
fn arch_inside(lu: f32, lv: f32) -> bool {
    if !(-1.0..=1.0).contains(&lv) {
        return false;
    }
    let outer = lu.abs() <= (lv + 1.0) * 0.5;
    let notch = lv > 0.1 && lu.abs() < (lv - 0.1) * 0.55;
    outer && !notch
}

fn ridge_y(m: &Mountain, px: f32, w: f32, h: f32, phase: f32) -> f32 {
    let x = px / w * 2.0 * PI;
    let sway = 0.04 * (phase + m.seed).sin();
    // Треугольные волны дают острые пики, а не скруглённые холмы.
    let tri = |a: f32| 1.0 - (2.0 * (a / (2.0 * PI)).fract() - 1.0).abs();
    let peak = 0.55 * tri(x * 1.5 + m.seed + sway)
        + 0.30 * tri(x * 2.9 + m.seed * 2.0)
        + 0.15 * tri(x * 6.1 + m.seed * 3.0 - sway);
    (m.base - m.amp * peak) * h
}

fn shade(s: &ArchScene, t: f32, c: usize, r: usize) -> Cell {
    let w = s.w as f32;
    let h = s.h as f32;
    let px = (c as f32 + 0.5) * CW as f32;
    let py = (r as f32 + 0.5) * CH as f32;
    let v = py / h;
    let phase = 2.0 * PI * t;
    let (ci, ri) = (c as i64, r as i64);

    // 1. Небо и редкая зернистость.
    let bg = sky_color(v);
    let mut cell = Cell { g: 0, fg: bg, bg };
    if hash(ci, ri, 11) < 0.08 {
        cell.g = G_DOT;
        cell.fg = lerp3(bg, CLOUD, 0.35);
    }

    // 2. Звёзды в верхней половине неба.
    if v < 0.5 && hash(ci, ri, 23) > 0.985 {
        let speed = if hash(ci, ri, 29) < 0.5 { 1.0 } else { 2.0 };
        let ph = hash(ci, ri, 31) * 2.0 * PI;
        let tw = 0.5 + 0.5 * (speed * phase + ph).sin();
        cell.g = if tw > 0.6 { G_STAR } else { G_COMMA };
        cell.fg = lerp3(bg, STAR, tw);
    }

    // 3. Луна справа вверху.
    let (mx, my, mr) = (0.80 * w, 0.20 * h, 0.085 * h);
    let d = ((px - mx).powi(2) + (py - my).powi(2)).sqrt() / mr;
    if d < 1.0 {
        let lum = (1.0 - 0.45 * d * d).clamp(0.0, 1.0);
        cell.g = ((lum * 0.9 + 0.1) * (RAMP_LEN - 1) as f32) as usize;
        cell.fg = lerp3(bg, MOON, lum);
    } else if d < 2.4 && hash(ci, ri, 41) < 0.5 {
        cell.g = G_DOT;
        cell.fg = lerp3(bg, MOON, (2.4 - d) / 1.4 * 0.5);
    }

    // 4. Облака: плывут полосой, покачиваются синусом.
    let band = (1.0 - ((v - 0.42) / 0.22).powi(2)).clamp(0.0, 1.0);
    if band > 0.0 {
        let sway = phase.sin() * 0.04;
        let fx = px / w + sway;
        let field = 0.5
            + 0.25 * (fx * 2.0 * PI * 1.3 + v * 5.0).sin()
            + 0.25 * (fx * 2.0 * PI * 2.7 - v * 3.1 + 0.8).sin();
        let cover = ((field - 0.55) * 4.0).clamp(0.0, 1.0) * band;
        if cover > 0.02 {
            cell.g = (cover * 0.6 * (RAMP_LEN - 1) as f32) as usize;
            cell.fg = lerp3(cell.fg, CLOUD_LIT, cover * 0.7);
        }
    }

    // 5. Логотип Arch в небе.
    let sc = 0.23 * h;
    let (lcx, lcy) = (0.5 * w, 0.30 * h);
    let lu = (px - lcx) / sc;
    let lv = (py - lcy) / sc;
    if arch_inside(lu, lv) {
        let du = CW as f32 / sc;
        let dv = CH as f32 / sc;
        let edge = !arch_inside(lu + du, lv)
            || !arch_inside(lu - du, lv)
            || !arch_inside(lu, lv + dv)
            || !arch_inside(lu, lv - dv);
        let depth = ((lv + 1.0) * 0.5).clamp(0.0, 1.0);
        let base = lerp3(LOGO_TOP, LOGO_BOTTOM, depth);
        // Медленная волна света по логотипу, периодична по t.
        let shimmer = 0.5 + 0.5 * (phase + lu * 3.0).sin();
        cell.bg = lerp3(cell.bg, base, 0.10);
        if edge {
            cell.g = G_AT;
            cell.fg = lerp3(base, LOGO_EDGE, 0.55);
        } else {
            cell.g = if shimmer > 0.5 { G_PCT } else { G_HASH };
            cell.fg = lerp3(base, LOGO_TOP, 0.25 * shimmer);
        }
    }

    // 6. Горы: слои от дальнего к ближнему, ближний перекрывает.
    for m in MOUNTAINS.iter() {
        let ry = ridge_y(m, px, w, h, phase);
        if py >= ry {
            cell.bg = m.body;
            if py - ry < CH as f32 * 1.3 {
                // гребень освещён
                cell.g = G_EQ;
                cell.fg = m.rim;
            } else {
                cell.g = m.fill;
                cell.fg = lerp3(m.body, m.rim, 0.18);
            }
        }
    }

    cell
}

impl ArchScene {
    pub fn new(w: usize, h: usize) -> Self {
        let cols = w / CW;
        let rows = h / CH;

        let mut vignette = Vec::with_capacity(w * h);
        for y in 0..h {
            for x in 0..w {
                let nx = (x as f32 / w as f32 - 0.5) * 2.0;
                let ny = (y as f32 / h as f32 - 0.5) * 2.0;
                let rad = (nx * nx + ny * ny).sqrt();
                let a = ((rad - 0.7) / 0.8).clamp(0.0, 1.0).powf(1.6) * 0.5;
                vignette.push(1.0 - a);
            }
        }

        let mut rng = Rng(0xA5C4_1E00_F00D_1234);
        let dust = (0..45)
            .map(|_| Dust {
                x: ((rng.unit() * cols as f32) as usize).min(cols - 1),
                y0: rng.unit() * rows as f32,
                speed: if rng.unit() < 0.5 { 1.0 } else { 2.0 },
            })
            .collect();

        ArchScene { w, h, cols, rows, vignette, dust }
    }
}

/// Один кадр. `t` в [0, 1) — положение внутри цикла.
pub fn render(s: &ArchScene, t: f32, out: &mut [f32]) {
    let (w, h, cols, rows) = (s.w, s.h, s.cols, s.rows);

    // Пыль: позиции клеток на этом кадре.
    let mut dust_mask = vec![false; cols * rows];
    for d in &s.dust {
        let y = (d.y0 - t * rows as f32 * d.speed).rem_euclid(rows as f32) as usize;
        dust_mask[y.min(rows - 1) * cols + d.x] = true;
    }

    let mut cells = Vec::with_capacity(cols * rows);
    for r in 0..rows {
        for c in 0..cols {
            let mut cell = shade(s, t, c, r);
            if dust_mask[r * cols + c] {
                cell.g = G_PLUS;
                cell.fg = DUST;
            }
            cells.push(cell);
        }
    }

    // 1. Фон: заливка клеток цветом фона, остальные пиксели — цвет неба.
    for px in out.chunks_exact_mut(3) {
        px.copy_from_slice(&SKY_TOP);
    }
    for r in 0..rows {
        for c in 0..cols {
            let cell = cells[r * cols + c];
            for y in 0..CH {
                let row = r * CH + y;
                for x in 0..CW {
                    let o = (row * w + c * CW + x) * 3;
                    out[o..o + 3].copy_from_slice(&cell.bg);
                }
            }
        }
    }

    // 2. Свечение от ярких символов (звёзды, луна, логотип, пыль).
    let gw = w / GLOW_DIV;
    let gh = h / GLOW_DIV;
    let mut glow = vec![[0.0f32; 3]; gw * gh];
    for r in 0..rows {
        for c in 0..cols {
            let cell = cells[r * cols + c];
            let lum = (cell.fg[0] + cell.fg[1] + cell.fg[2]) / 3.0;
            if cell.g < G_STAR || lum < 150.0 {
                continue;
            }
            let gx0 = c * CW / GLOW_DIV;
            let gy0 = r * CH / GLOW_DIV;
            let val = [cell.fg[0] * 0.5, cell.fg[1] * 0.5, cell.fg[2] * 0.5];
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
    let glow = blur_box3(&glow, gw, gh, 6);
    for y in 0..h {
        for x in 0..w {
            let gx = ((x as f32 + 0.5) / GLOW_DIV as f32 - 0.5).clamp(0.0, (gw - 1) as f32);
            let gy = ((y as f32 + 0.5) / GLOW_DIV as f32 - 0.5).clamp(0.0, (gh - 1) as f32);
            let b = sample_bilinear(&glow, gw, gx, gy);
            let o = (y * w + x) * 3;
            for ch in 0..3 {
                let a = out[o + ch] / 255.0;
                let bl = b[ch] / 255.0;
                out[o + ch] = 255.0 * (1.0 - (1.0 - a) * (1.0 - bl));
            }
        }
    }

    // 3. Символы поверх.
    for r in 0..rows {
        for c in 0..cols {
            let cell = cells[r * cols + c];
            if cell.g == 0 {
                continue;
            }
            let tile = &GLYPHS[cell.g];
            for y in 0..CH {
                for x in 0..CW {
                    let a = tile[y * CW + x] as f32 / 255.0;
                    if a == 0.0 {
                        continue;
                    }
                    let o = ((r * CH + y) * w + (c * CW + x)) * 3;
                    for ch in 0..3 {
                        out[o + ch] = out[o + ch] * (1.0 - a) + cell.fg[ch] * a;
                    }
                }
            }
        }
    }

    // 4. Виньетка.
    for (i, px) in out.iter_mut().enumerate() {
        *px *= s.vignette[i / 3];
    }
}
