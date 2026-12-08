//! 색 보정([`FxKind::ColorGrading`])의 계산과 LUT 파일(FilmCraft `crates/render/src/effects.rs`의 `lumetri`·
//! `lumetri_advanced`·`hsl_secondary`, `crates/color/src/lut.rs`와 같은 식).
//!
//! 색 보정은 색 하나를 색 하나로 바꾸는 부분과, 픽셀 자리·이웃이 필요한 부분(비네트, HSL 보조의 노이즈 제거·흐림,
//! 선명하게)으로 나뉜다. 색을 바꾸는 부분은 3D LUT([`GRADE_LUT_SIZE`]³ 격자)로 구워 FFmpeg의 `lut3d`가 적용하고,
//! 나머지는 그 사이에 필터로 넣는다([`steps`]). 순서는 FilmCraft와 같다:
//!
//! ```text
//! 1단계(기본 보정·크리에이티브의 톤과 채도) → 비네트 → 2단계(룩, 휠, 곡선) → 3단계(HSL 보조) → 선명하게
//! ```
//!
//! 비네트가 없으면 1–3단계를 LUT 하나로 합치고, HSL 보조에 노이즈 제거·흐림이 없으면 2·3단계를 합친다.
//! 값은 sRGB로 인코딩한 0–1(화면에 보이는 값, 8비트 코드 ÷ 255)이고, "선형"은 그 sRGB 역감마다.

use crate::fx::{CURVE_ONE, Fx, FxKind, WHEEL_ONE, grading as g};

/// 색 보정을 굽는 3D LUT의 한 변 크기.
pub const GRADE_LUT_SIZE: usize = 33;

type Rgb = [f32; 3];

/// sRGB 인코딩 → 선형.
pub fn srgb_to_linear(v: f32) -> f32 {
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

/// 선형 → sRGB 인코딩.
pub fn linear_to_srgb(v: f32) -> f32 {
    if v <= 0.003_130_8 {
        v * 12.92
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    }
}

/// 선형 → 인코딩(0 아래는 0).
fn encode(c: Rgb) -> Rgb {
    c.map(|v| linear_to_srgb(v.max(0.0)))
}

/// 인코딩 → 선형(0–1로 맞춘다).
fn decode(v: Rgb) -> Rgb {
    v.map(|q| srgb_to_linear(q.clamp(0.0, 1.0)))
}

fn luma(v: Rgb) -> f32 {
    0.2126 * v[0] + 0.7152 * v[1] + 0.0722 * v[2]
}

fn clamp01(v: Rgb) -> Rgb {
    v.map(|q| q.clamp(0.0, 1.0))
}

/// RGB(0–1) → HSL(모두 0–1).
pub fn rgb_to_hsl(r: f32, g: f32, b: f32) -> Rgb {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) / 2.0;
    if (max - min).abs() < 1e-7 {
        return [0.0, 0.0, l];
    }
    let d = max - min;
    let s = if l > 0.5 {
        d / (2.0 - max - min)
    } else {
        d / (max + min)
    };
    let h = if max == r {
        (g - b) / d + if g < b { 6.0 } else { 0.0 }
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    [h / 6.0, s, l]
}

/// HSL → RGB.
pub fn hsl_to_rgb(h: f32, s: f32, l: f32) -> Rgb {
    if s <= 0.0 {
        return [l, l, l];
    }
    let q = if l < 0.5 { l * (1.0 + s) } else { l + s - l * s };
    let p = 2.0 * l - q;
    let f = |t: f32| {
        let t = t.rem_euclid(1.0);
        if t < 1.0 / 6.0 {
            p + (q - p) * 6.0 * t
        } else if t < 0.5 {
            q
        } else if t < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - t) * 6.0
        } else {
            p
        }
    };
    [f(h + 1.0 / 3.0), f(h), f(h - 1.0 / 3.0)]
}

/// 곡선을 0–1에서 `n`개로 잰 표: 점을 x로 정렬하고(거의 같은 x는 하나만) 단조 3차 에르미트(Fritsch–Carlson)로
/// 잇는다. 끝점 밖은 평평하다.
pub fn curve_table(points: &[[f32; 2]], n: usize) -> Vec<f32> {
    let mut pts = points.to_vec();
    pts.sort_by(|a, b| a[0].total_cmp(&b[0]));
    pts.dedup_by(|a, b| (a[0] - b[0]).abs() < 1e-6);
    if pts.len() < 2 {
        return match pts.first() {
            None => (0..n).map(|i| i as f32 / (n - 1) as f32).collect(),
            Some(p) => vec![p[1]; n],
        };
    }
    let m = pts.len();
    let d: Vec<f32> = (0..m - 1)
        .map(|i| (pts[i + 1][1] - pts[i][1]) / (pts[i + 1][0] - pts[i][0]).max(1e-6))
        .collect();
    let mut t = vec![0f32; m];
    t[0] = d[0];
    t[m - 1] = d[m - 2];
    for i in 1..m - 1 {
        t[i] = if d[i - 1] * d[i] <= 0.0 {
            0.0
        } else {
            (d[i - 1] + d[i]) / 2.0
        };
    }
    for i in 0..m - 1 {
        if d[i].abs() < 1e-9 {
            t[i] = 0.0;
            t[i + 1] = 0.0;
            continue;
        }
        let (a, b) = (t[i] / d[i], t[i + 1] / d[i]);
        let h = a * a + b * b;
        if h > 9.0 {
            let k = 3.0 / h.sqrt();
            t[i] = k * a * d[i];
            t[i + 1] = k * b * d[i];
        }
    }
    (0..n)
        .map(|j| {
            let x = j as f32 / (n - 1) as f32;
            if x <= pts[0][0] {
                return pts[0][1];
            }
            if x >= pts[m - 1][0] {
                return pts[m - 1][1];
            }
            let i = pts.partition_point(|p| p[0] <= x) - 1;
            let hh = pts[i + 1][0] - pts[i][0];
            let u = (x - pts[i][0]) / hh;
            let (h00, h10, h01, h11) = (
                2.0 * u * u * u - 3.0 * u * u + 1.0,
                u * u * u - 2.0 * u * u + u,
                -2.0 * u * u * u + 3.0 * u * u,
                u * u * u - u * u,
            );
            h00 * pts[i][1] + h10 * hh * t[i] + h01 * pts[i + 1][1] + h11 * hh * t[i + 1]
        })
        .collect()
}

/// 색조 곡선: 색상환을 한 바퀴 도는 곡선(앞뒤 한 바퀴씩 점을 되풀이해 잇는다). 점이 없으면 `None`(그대로).
pub fn hue_table(points: &[[f32; 2]], n: usize) -> Option<Vec<f32>> {
    if points.is_empty() {
        return None;
    }
    let mut wrapped = Vec::new();
    for offset in [-1.0f32, 0.0, 1.0] {
        for p in points {
            wrapped.push([(p[0] + offset + 1.0) / 3.0, p[1]]);
        }
    }
    let table = curve_table(&wrapped, 3 * n - 2);
    Some(table[n - 1..2 * n - 1].to_vec())
}

/// 표를 0–1의 `x`에서 선형으로 읽는다.
fn sample(table: &[f32], x: f32) -> f32 {
    let n = table.len();
    let p = x.clamp(0.0, 1.0) * (n - 1) as f32;
    let i = p as usize;
    let j = (i + 1).min(n - 1);
    table[i] + (table[j] - table[i]) * (p - i as f32)
}

/// 휠 점의 방향(평균이 0인 RGB): 0°가 빨강, 120°가 초록, 240°가 파랑.
fn wheel_rgb(x: f32, y: f32) -> Rgb {
    let len = x.hypot(y).min(1.0);
    if len < 1e-5 {
        return [0.0; 3];
    }
    let a = y.atan2(x);
    let tau = std::f32::consts::TAU;
    [a.cos() * len, (a - tau / 3.0).cos() * len, (a + tau / 3.0).cos() * len]
}

/// 룩(인코딩한 색에 적용, 1–8).
pub fn apply_look(look: i32, c: Rgb) -> Rgb {
    let l = luma(c);
    let mix = |a: Rgb, b: Rgb, k: f32| {
        [
            a[0] + (b[0] - a[0]) * k,
            a[1] + (b[1] - a[1]) * k,
            a[2] + (b[2] - a[2]) * k,
        ]
    };
    let s_curve = |v: f32, k: f32| {
        let x = v.clamp(0.0, 1.0);
        x + (x * x * (3.0 - 2.0 * x) - x) * k
    };
    match look {
        1 => {
            let (shadow, high) = ([0.0, 0.08, 0.1], [0.1, 0.04, -0.06]);
            [0, 1, 2]
                .map(|k| c[k] + shadow[k] * (1.0 - l) + high[k] * l)
                .map(|v| s_curve(v, 0.35))
        }
        2 => {
            let c = [c[0] * 1.06 + 0.02, c[1] + 0.01, c[2] * 0.9];
            mix(c, [l, l, l], 0.15).map(|v| v * 0.94 + 0.04)
        }
        3 => [c[0] * 0.9, c[1] * 0.98, c[2] * 1.1 + 0.02].map(|v| s_curve(v, 0.2)),
        4 => mix(c, [l, l, l], 0.55).map(|v| s_curve(v, 0.6)),
        5 => mix(c, [l, l, l], 0.25).map(|v| 0.08 + v * 0.84),
        6 => [l, l, l].map(|v| s_curve(v, 0.3)),
        7 => [c[0] * 1.1 + 0.03, c[1] * 1.02 + 0.01, c[2] * 0.82].map(|v| s_curve(v, 0.15)),
        8 => [c[0] * 0.75, c[1] * 0.85, c[2] * 1.15].map(|v| v * 0.8),
        _ => c,
    }
}

/// LUT 파일(.cube): 1D 표, 3D 표, 또는 1D(셰이퍼) 다음 3D. 3D는 사면체 보간, 1D는 선형이다.
#[derive(Clone, Debug, PartialEq)]
pub struct CubeLut {
    pub title: String,
    shaper: Option<Table1>,
    cube: Option<Table3>,
}

#[derive(Clone, Debug, PartialEq)]
struct Table1 {
    lo: Rgb,
    hi: Rgb,
    data: Vec<Rgb>,
}

#[derive(Clone, Debug, PartialEq)]
struct Table3 {
    size: usize,
    lo: Rgb,
    hi: Rgb,
    data: Vec<Rgb>,
}

impl Table1 {
    fn apply(&self, rgb: Rgb) -> Rgb {
        let n = self.data.len() - 1;
        let mut out = [0.0; 3];
        for c in 0..3 {
            let t = ((rgb[c] - self.lo[c]) / (self.hi[c] - self.lo[c])).clamp(0.0, 1.0) * n as f32;
            let i = (t as usize).min(n.saturating_sub(1));
            let f = t - i as f32;
            out[c] = self.data[i][c] + (self.data[(i + 1).min(n)][c] - self.data[i][c]) * f;
        }
        out
    }
}

impl Table3 {
    fn at(&self, r: usize, g: usize, b: usize) -> Rgb {
        self.data[r + g * self.size + b * self.size * self.size]
    }

    /// 사면체 보간(칸을 주대각선으로 여섯 사면체로 나눈다).
    fn apply(&self, rgb: Rgb) -> Rgb {
        let n = self.size;
        let coord = |v: f32, c: usize| ((v - self.lo[c]) / (self.hi[c] - self.lo[c])).clamp(0.0, 1.0) * (n - 1) as f32;
        let (x, y, z) = (coord(rgb[0], 0), coord(rgb[1], 1), coord(rgb[2], 2));
        let (r0, g0, b0) = (
            (x as usize).min(n - 2),
            (y as usize).min(n - 2),
            (z as usize).min(n - 2),
        );
        let (fr, fg, fb) = (x - r0 as f32, y - g0 as f32, z - b0 as f32);
        let c = |dr: usize, dg: usize, db: usize| self.at(r0 + dr, g0 + dg, b0 + db);
        let (c000, c111) = (c(0, 0, 0), c(1, 1, 1));
        let (ca, cb, w) = if fr > fg {
            if fg > fb {
                (c(1, 0, 0), c(1, 1, 0), [1.0 - fr, fr - fg, fg - fb, fb])
            } else if fr > fb {
                (c(1, 0, 0), c(1, 0, 1), [1.0 - fr, fr - fb, fb - fg, fg])
            } else {
                (c(0, 0, 1), c(1, 0, 1), [1.0 - fb, fb - fr, fr - fg, fg])
            }
        } else if fb > fg {
            (c(0, 0, 1), c(0, 1, 1), [1.0 - fb, fb - fg, fg - fr, fr])
        } else if fb > fr {
            (c(0, 1, 0), c(0, 1, 1), [1.0 - fg, fg - fb, fb - fr, fr])
        } else {
            (c(0, 1, 0), c(1, 1, 0), [1.0 - fg, fg - fr, fr - fb, fb])
        };
        [0, 1, 2].map(|k| w[0] * c000[k] + w[1] * ca[k] + w[2] * cb[k] + w[3] * c111[k])
    }
}

impl CubeLut {
    /// `.cube` 파일을 읽는다(Cube LUT Specification 1.0: `TITLE`, `LUT_1D_SIZE`, `LUT_3D_SIZE`, `DOMAIN_MIN`·
    /// `DOMAIN_MAX`, `LUT_1D_INPUT_RANGE`·`LUT_3D_INPUT_RANGE`, `#` 주석, 빨강이 가장 빨리 바뀌는 행).
    pub fn parse(text: &str) -> Result<CubeLut, String> {
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let (mut size1, mut size3) = (0usize, 0usize);
        let mut title = String::new();
        let (mut lo, mut hi) = ([0.0f32; 3], [1.0f32; 3]);
        let (mut range1, mut range3): (Option<[f32; 2]>, Option<[f32; 2]>) = (None, None);
        let mut rows: Vec<Rgb> = Vec::new();
        let floats = |s: &str| -> Result<Vec<f32>, String> {
            s.split_whitespace()
                .map(|v| v.parse::<f32>().map_err(|_| format!("not a number: {v}")))
                .collect()
        };
        for (n, raw) in text.lines().enumerate() {
            let line = raw.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            let key = line.split_whitespace().next().unwrap_or("");
            let err = |m: &str| format!("line {}: {m}", n + 1);
            if key.chars().next().is_some_and(|c| c.is_ascii_alphabetic()) {
                if !rows.is_empty() {
                    return Err(err("keyword after table data"));
                }
                let rest = line[key.len()..].trim();
                match key {
                    "TITLE" => title = rest.trim_matches('"').to_string(),
                    "LUT_1D_SIZE" => {
                        size1 = rest.parse().map_err(|_| err("bad LUT_1D_SIZE"))?;
                        if !(2..=65536).contains(&size1) {
                            return Err(err("LUT_1D_SIZE must be 2–65536"));
                        }
                    }
                    "LUT_3D_SIZE" => {
                        size3 = rest.parse().map_err(|_| err("bad LUT_3D_SIZE"))?;
                        if !(2..=256).contains(&size3) {
                            return Err(err("LUT_3D_SIZE must be 2–256"));
                        }
                    }
                    "DOMAIN_MIN" | "DOMAIN_MAX" => {
                        let v = floats(rest).map_err(|e| err(&e))?;
                        let target = if key == "DOMAIN_MIN" { &mut lo } else { &mut hi };
                        *target = v.try_into().map_err(|_| err("needs 3 values"))?;
                    }
                    "LUT_1D_INPUT_RANGE" | "LUT_3D_INPUT_RANGE" => {
                        let v = floats(rest).map_err(|e| err(&e))?;
                        let r: [f32; 2] = v.try_into().map_err(|_| err("needs 2 values"))?;
                        if r[1] <= r[0] {
                            return Err(err("the range maximum must exceed its minimum"));
                        }
                        if key == "LUT_1D_INPUT_RANGE" {
                            range1 = Some(r);
                        } else {
                            range3 = Some(r);
                        }
                    }
                    // 모르는 키워드는 무시한다(규격이 허락한다).
                    _ => {}
                }
                continue;
            }
            let v = floats(line).map_err(|e| err(&e))?;
            rows.push(v.try_into().map_err(|_| err("data rows need 3 values"))?);
        }
        if size1 == 0 && size3 == 0 {
            return Err("no LUT_1D_SIZE or LUT_3D_SIZE".into());
        }
        let want = size1 + size3 * size3 * size3;
        if rows.len() != want {
            return Err(format!("expected {want} table rows, found {}", rows.len()));
        }
        if (0..3).any(|c| hi[c] <= lo[c]) {
            return Err("DOMAIN_MAX must exceed DOMAIN_MIN".into());
        }
        let both = size1 > 0 && size3 > 0;
        // 둘 다 있으면 DOMAIN은 셰이퍼의 것이고, 3D 표는 셰이퍼의 출력(0–1)을 받는다.
        let domain = |range: Option<[f32; 2]>, own: bool| match range {
            Some(r) => ([r[0]; 3], [r[1]; 3]),
            None if own => (lo, hi),
            None => ([0.0; 3], [1.0; 3]),
        };
        let shaper = (size1 > 0).then(|| {
            let (lo, hi) = domain(range1, true);
            Table1 {
                lo,
                hi,
                data: rows[..size1].to_vec(),
            }
        });
        let cube = (size3 > 0).then(|| {
            let (lo, hi) = domain(range3, !both);
            Table3 {
                size: size3,
                lo,
                hi,
                data: rows[size1..].to_vec(),
            }
        });
        Ok(CubeLut { title, shaper, cube })
    }

    pub fn apply(&self, mut c: Rgb) -> Rgb {
        if let Some(s) = &self.shaper {
            c = s.apply(c);
        }
        if let Some(t) = &self.cube {
            c = t.apply(c);
        }
        c
    }
}

/// `size`³ 격자의 색 변환을 `.cube` 글로 쓴다(빨강이 가장 빨리 바뀐다, 0–1).
pub fn cube_text(size: usize, data: &[Rgb]) -> String {
    let mut s = format!("LUT_3D_SIZE {size}\n");
    for v in data {
        s.push_str(&format!("{:.6} {:.6} {:.6}\n", v[0], v[1], v[2]));
    }
    s
}

/// `f`를 `size`³ 격자(0–1)에서 잰 값들(빨강이 가장 빨리 바뀐다).
pub fn lattice(size: usize, f: impl Fn(Rgb) -> Rgb) -> Vec<Rgb> {
    let n = (size - 1) as f32;
    let mut data = Vec::with_capacity(size * size * size);
    for b in 0..size {
        for g in 0..size {
            for r in 0..size {
                data.push(f([r as f32 / n, g as f32 / n, b as f32 / n]));
            }
        }
    }
    data
}

/// 색 보정을 FFmpeg로 적용하는 단계들.
#[derive(Clone, Debug, PartialEq)]
pub enum GradeStep {
    /// 색 하나를 색 하나로 바꾸는 3D LUT([`GRADE_LUT_SIZE`]³, 인코딩한 0–1).
    Lut(Vec<Rgb>),
    /// 비네트(인코딩한 값에): 양이 음수면 곱하고 양수면 밝게 덮는다.
    Vignette {
        amount: f32,
        midpoint: f32,
        roundness: f32,
        feather: f32,
    },
    /// HSL 보조에 노이즈 제거나 흐림이 있을 때: 보정한 색(`correct`)과 키(`key`, 세 채널 모두 키)를 LUT로 따로
    /// 만들고, 키를 중앙값 필터(반지름 `median`, 양 `denoise`)와 가우시안(표준 편차 `sigma`)으로 다듬은 뒤 그만큼
    /// 섞는다.
    Secondary {
        correct: Vec<Rgb>,
        key: Vec<Rgb>,
        denoise: f32,
        median: u32,
        sigma: f32,
    },
    /// 선명하게(음수면 부드럽게): 표준 편차 1.2픽셀의 언샤프 마스크, 양 −1–1.
    Sharpen(f32),
}

/// 색 보정 매개변수를 읽어 쓰기 좋게 모은 것.
struct Grade {
    input_lut: Option<CubeLut>,
    temp: f32,
    tint: f32,
    exposure: f32,
    contrast: f32,
    highlights: f32,
    shadows: f32,
    whites: f32,
    blacks: f32,
    saturation: f32,
    vibrance: f32,
    faded: f32,
    /// 그림자·밝은 영역 색조(−0.5–0.5). 크리에이티브가 꺼져 있으면 `None`.
    split: Option<(Rgb, Rgb)>,
    look_lut: Option<CubeLut>,
    look: i32,
    look_intensity: f32,
    wheels: Option<[(Rgb, f32); 3]>,
    curves: [Option<Vec<f32>>; 4],
    hue_curves: [Option<Vec<f32>>; 5],
    hsl: Option<Secondary>,
}

struct Secondary {
    hue: f32,
    range: f32,
    sat_min: f32,
    luma_min: f32,
    luma_max: f32,
    soft: f32,
    show_mask: i32,
    temp: f32,
    tint: f32,
    sat: f32,
    shift: f32,
}

/// 곡선 표의 크기.
const CURVE_N: usize = 1024;

impl Grade {
    fn of(fx: &Fx) -> Grade {
        let on = |i: usize| fx.value(i) == 1;
        let r = |i: usize| fx.real(i) as f32;
        let (basic, creative, curves_on, wheels_on) =
            (on(g::BASIC_ON), on(g::CREATIVE_ON), on(g::CURVES_ON), on(g::WHEELS_ON));
        let basic_value = |i: usize| if basic { r(i) } else { 0.0 };
        let lut = |i: usize| fx.lut(i).and_then(|(_, text)| CubeLut::parse(text).ok());
        let tint_of = |i: usize| {
            let c = fx.value(i);
            [16, 8, 0].map(|s| (((c >> s) & 0xFF) as f32 - 128.0) / 255.0)
        };
        let points = |i: usize| -> Vec<[f32; 2]> {
            fx.curve(i)
                .into_iter()
                .map(|(x, y)| [x as f32 / CURVE_ONE as f32, y as f32 / CURVE_ONE as f32])
                .collect()
        };
        let curve = |i: usize| {
            let p = points(i);
            (curves_on && !p.iter().all(|q| (q[0] - q[1]).abs() < 1e-4)).then(|| curve_table(&p, CURVE_N))
        };
        let hue = |i: usize| curves_on.then(|| hue_table(&points(i), CURVE_N)).flatten();
        let vs_sat = |i: usize| {
            let p = points(i);
            (curves_on && !p.is_empty()).then(|| curve_table(&p, CURVE_N))
        };
        let wheel = |i: usize, light: usize| {
            let (x, y) = fx.point(i);
            (
                wheel_rgb(x as f32 / WHEEL_ONE as f32, y as f32 / WHEEL_ONE as f32),
                r(light) / 100.0,
            )
        };
        let wheels = [
            wheel(g::WHEEL_SHADOWS, g::WHEEL_SHADOWS_LIGHT),
            wheel(g::WHEEL_MIDTONES, g::WHEEL_MIDTONES_LIGHT),
            wheel(g::WHEEL_HIGHLIGHTS, g::WHEEL_HIGHLIGHTS_LIGHT),
        ];
        let wheels_active = wheels
            .iter()
            .any(|(rgb, l)| rgb.iter().any(|v| v.abs() > 1e-5) || l.abs() > 1e-5);
        let look_lut = if creative { lut(g::LOOK_LUT) } else { None };
        Grade {
            input_lut: if basic { lut(g::INPUT_LUT) } else { None },
            temp: basic_value(g::TEMPERATURE) / 100.0,
            tint: basic_value(g::TINT) / 100.0,
            exposure: 2f32.powf(basic_value(g::EXPOSURE)),
            contrast: basic_value(g::CONTRAST) / 100.0,
            highlights: basic_value(g::HIGHLIGHTS) / 100.0,
            shadows: basic_value(g::SHADOWS) / 100.0,
            whites: basic_value(g::WHITES) / 100.0,
            blacks: basic_value(g::BLACKS) / 100.0,
            saturation: if basic { r(g::SATURATION) / 100.0 } else { 1.0 }
                * if creative {
                    r(g::CREATIVE_SATURATION) / 100.0
                } else {
                    1.0
                },
            vibrance: if creative { r(g::VIBRANCE) / 100.0 } else { 0.0 },
            faded: if creative { r(g::FADED_FILM) / 100.0 } else { 0.0 },
            split: creative.then(|| (tint_of(g::SHADOW_TINT), tint_of(g::HIGHLIGHT_TINT))),
            look: if creative && look_lut.is_none() {
                fx.value(g::LOOK)
            } else {
                0
            },
            look_lut,
            look_intensity: r(g::LOOK_INTENSITY) / 100.0,
            wheels: (wheels_on && wheels_active).then_some(wheels),
            curves: [
                curve(g::CURVE_LUMA),
                curve(g::CURVE_RED),
                curve(g::CURVE_GREEN),
                curve(g::CURVE_BLUE),
            ],
            hue_curves: [
                hue(g::HUE_VS_SAT),
                hue(g::HUE_VS_HUE),
                hue(g::HUE_VS_LUMA),
                vs_sat(g::LUMA_VS_SAT),
                vs_sat(g::SAT_VS_SAT),
            ],
            hsl: on(g::HSL_ON).then(|| Secondary {
                hue: r(g::HSL_HUE) / 360.0,
                range: (r(g::HSL_HUE_RANGE) / 360.0).max(1e-3),
                sat_min: r(g::HSL_SAT_MIN) / 100.0,
                luma_min: r(g::HSL_LUMA_MIN) / 100.0,
                luma_max: r(g::HSL_LUMA_MAX) / 100.0,
                soft: (r(g::HSL_SOFT) / 100.0 * 0.3).max(0.01),
                show_mask: fx.value(g::HSL_SHOW_MASK),
                temp: r(g::HSL_TEMPERATURE) / 100.0,
                tint: r(g::HSL_TINT) / 100.0,
                sat: r(g::HSL_SATURATION) / 100.0,
                shift: r(g::HSL_HUE_SHIFT) / 360.0,
            }),
        }
    }

    /// 1단계(비네트 앞): 인코딩한 색 → 인코딩한 색(0–1로 맞추지 않는다).
    fn first(&self, e: Rgb) -> Rgb {
        let mut c = decode(e);
        if let Some(l) = &self.input_lut {
            c = decode(l.apply(clamp01(encode(c))));
        }
        let gains = [1.0 + 0.35 * self.temp, 1.0 - 0.3 * self.tint, 1.0 - 0.35 * self.temp];
        let mut v = encode([0, 1, 2].map(|k| c[k] * gains[k] * self.exposure));
        let (b0, w0) = (-self.blacks * 0.15, 1.0 - self.whites * 0.15);
        v = v.map(|q| (q - b0) / (w0 - b0).max(1e-3));
        let l = luma(v);
        let (ws, whl) = ((1.0 - l).clamp(0.0, 1.0).powi(3), l.clamp(0.0, 1.0).powi(3));
        let nl = (l + self.shadows * 0.35 * ws + self.highlights * 0.35 * whl).max(0.0);
        // 아주 어두운 픽셀(휘도 0.02 아래)은 비율 대신 더해 색 번짐이 커지지 않게 한다.
        let k = if l > 1e-5 {
            (nl / l).min(1.0 + (nl - l).max(0.0) / 0.02)
        } else {
            1.0
        };
        let add = nl - l.max(0.0) * k;
        v = v.map(|q| q * k + add);
        if self.contrast.abs() > 1e-4 {
            let k = 1.0 + self.contrast;
            v = v.map(|q| {
                let q = q.clamp(0.0, 1.0);
                let s = q * q * (3.0 - 2.0 * q);
                if k >= 1.0 {
                    q + (s - q) * (k - 1.0)
                } else {
                    0.5 + (q - 0.5) * k
                }
            });
        }
        if self.faded > 0.0 {
            v = v.map(|q| q * (1.0 - 0.25 * self.faded) + 0.12 * self.faded);
        }
        if let Some((shadow, high)) = self.split {
            let l2 = luma(v).clamp(0.0, 1.0);
            for k in 0..3 {
                v[k] += shadow[k] * 0.3 * (1.0 - l2) + high[k] * 0.3 * l2;
            }
        }
        let l3 = luma(v);
        let spread = v[0].max(v[1]).max(v[2]) - v[0].min(v[1]).min(v[2]);
        let s = self.saturation * (1.0 + self.vibrance * (1.0 - spread.clamp(0.0, 1.0)));
        v.map(|q| l3 + (q - l3) * s)
    }

    /// 2단계가 무엇을 하는지.
    fn second_active(&self) -> bool {
        self.look_lut.is_some()
            || self.look > 0
            || self.wheels.is_some()
            || self.curves.iter().any(Option::is_some)
            || self.hue_curves.iter().any(Option::is_some)
    }

    /// 2단계(룩, 휠, 곡선): 0–1의 인코딩한 색 → 0–1.
    fn second(&self, mut v: Rgb) -> Rgb {
        let k = self.look_intensity;
        let blend = |v: Rgb, look: Rgb| [0, 1, 2].map(|i| v[i] + (look[i] - v[i]) * k);
        if let Some(l) = &self.look_lut {
            v = blend(v, l.apply(clamp01(v)));
        } else if self.look > 0 {
            v = blend(v, apply_look(self.look, v));
        }
        if let Some(wheels) = &self.wheels {
            let l = luma(v).clamp(0.0, 1.0);
            let (wsh, whi) = ((1.0 - l).powi(2), l * l);
            let wmid = (1.0 - wsh - whi).max(0.0);
            let [(sh, ls), (mid, lm), (hi, lh)] = *wheels;
            for k in 0..3 {
                v[k] += (sh[k] * 0.3 + ls * 0.3) * wsh;
                v[k] += (mid[k] * 0.3 + lm * 0.3) * wmid;
                v[k] *= 1.0 + (hi[k] * 0.5 + lh * 0.5) * whi;
            }
        }
        let [luma_c, red, green, blue] = &self.curves;
        if let Some(t) = luma_c {
            v = v.map(|q| sample(t, q));
        }
        for (k, t) in [red, green, blue].into_iter().enumerate() {
            if let Some(t) = t {
                v[k] = sample(t, v[k]);
            }
        }
        let [hvs, hvh, hvl, lvs, svs] = &self.hue_curves;
        if self.hue_curves.iter().any(Option::is_some) {
            let u = clamp01(v);
            let mut h = rgb_to_hsl(u[0], u[1], u[2]);
            let (h0, s0, l0) = (h[0], h[1], h[2]);
            if let Some(t) = hvh {
                h[0] = (h[0] + (sample(t, h0) - 0.5)).rem_euclid(1.0);
            }
            let mut sm = 1.0;
            for (t, at) in [(hvs, h0), (lvs, l0), (svs, s0)] {
                if let Some(t) = t {
                    sm *= sample(t, at) * 2.0;
                }
            }
            h[1] = (h[1] * sm).clamp(0.0, 1.0);
            if let Some(t) = hvl {
                h[2] = (h[2] + (sample(t, h0) - 0.5) * 0.5).clamp(0.0, 1.0);
            }
            v = hsl_to_rgb(h[0], h[1], h[2]);
        }
        clamp01(v)
    }

    /// HSL 보조의 키(0–1의 인코딩한 색).
    fn key(s: &Secondary, u: Rgb) -> f32 {
        let h = rgb_to_hsl(u[0], u[1], u[2]);
        let dh = (h[0] - s.hue).abs().min(1.0 - (h[0] - s.hue).abs());
        let mh = 1.0 - ((dh - s.range / 2.0) / s.soft).clamp(0.0, 1.0);
        let ms = ((h[1] - s.sat_min) / s.soft).clamp(0.0, 1.0);
        let ml = ((h[2] - s.luma_min) / s.soft)
            .clamp(0.0, 1.0)
            .min(((s.luma_max - h[2]) / s.soft).clamp(0.0, 1.0));
        mh * ms * ml
    }

    /// HSL 보조로 보정한 색(키를 곱하지 않은 것) 또는 마스크 보기의 색.
    fn corrected(s: &Secondary, u: Rgb, m: f32) -> Rgb {
        match s.show_mask {
            1 => {
                let gray = rgb_to_hsl(u[0], u[1], u[2])[2];
                u.map(|q| gray + (q - gray) * m)
            }
            2 => u.map(|q| q * m),
            3 => [m, m, m],
            _ => {
                let mut hh = rgb_to_hsl(u[0], u[1], u[2]);
                hh[0] = (hh[0] + s.shift).rem_euclid(1.0);
                hh[1] = (hh[1] * s.sat).clamp(0.0, 1.0);
                let mut c = hsl_to_rgb(hh[0], hh[1], hh[2]);
                c[0] *= 1.0 + 0.25 * s.temp;
                c[2] *= 1.0 - 0.25 * s.temp;
                c[1] *= 1.0 - 0.2 * s.tint;
                [0, 1, 2].map(|k| u[k] + (c[k] - u[k]) * m)
            }
        }
    }

    /// 3단계(키를 다듬지 않는 HSL 보조): 0–1 → 0–1.
    fn third(&self, u: Rgb) -> Rgb {
        match &self.hsl {
            Some(s) => clamp01(Self::corrected(s, u, Self::key(s, u))),
            None => u,
        }
    }
}

/// 색 보정 효과를 FFmpeg로 적용하는 단계들(아무것도 하지 않으면 빈 목록).
pub fn steps(fx: &Fx) -> Vec<GradeStep> {
    debug_assert_eq!(fx.kind, FxKind::ColorGrading);
    let grade = Grade::of(fx);
    let on = |i: usize| fx.value(i) == 1;
    let vignette = (on(g::VIGNETTE_ON) && fx.real(g::VIGNETTE_AMOUNT).abs() > 1e-4).then(|| GradeStep::Vignette {
        amount: fx.real(g::VIGNETTE_AMOUNT) as f32,
        midpoint: fx.real(g::VIGNETTE_MIDPOINT) as f32 / 100.0,
        roundness: fx.real(g::VIGNETTE_ROUNDNESS) as f32 / 100.0,
        feather: fx.real(g::VIGNETTE_FEATHER) as f32 / 100.0,
    });
    let refine = grade.hsl.as_ref().and_then(|_| {
        let (denoise, blur) = (
            (fx.real(g::HSL_DENOISE) / 100.0).clamp(0.0, 1.0) as f32,
            (fx.real(g::HSL_BLUR) / 100.0).clamp(0.0, 1.0) as f32,
        );
        (denoise > 0.0 || blur * 20.0 >= 0.3).then_some((denoise, blur))
    });
    let first_identity = {
        grade.input_lut.is_none()
            && grade.temp == 0.0
            && grade.tint == 0.0
            && grade.exposure == 1.0
            && grade.contrast == 0.0
            && grade.highlights == 0.0
            && grade.shadows == 0.0
            && grade.whites == 0.0
            && grade.blacks == 0.0
            && grade.saturation == 1.0
            && grade.vibrance == 0.0
            && grade.faded == 0.0
            && grade.split.is_none_or(|(a, b)| a == [0.0; 3] && b == [0.0; 3])
    };
    let second = grade.second_active();
    let third = grade.hsl.is_some() && refine.is_none();
    let n = GRADE_LUT_SIZE;
    let mut out = Vec::new();
    // 비네트가 없으면 1–3단계를 하나로, 있으면 1단계 → 비네트 → 2·3단계.
    let first = |e: Rgb| clamp01(grade.first(e));
    let after = |u: Rgb| {
        let u = if second { grade.second(u) } else { u };
        if third { grade.third(u) } else { u }
    };
    match &vignette {
        None if !first_identity || second || third => {
            out.push(GradeStep::Lut(lattice(n, |e| {
                let u = if first_identity { e } else { first(e) };
                after(u)
            })));
        }
        None => {}
        Some(v) => {
            if !first_identity {
                out.push(GradeStep::Lut(lattice(n, first)));
            }
            out.push(v.clone());
            if second || third {
                out.push(GradeStep::Lut(lattice(n, after)));
            }
        }
    }
    if let (Some(s), Some((denoise, blur))) = (&grade.hsl, refine) {
        out.push(GradeStep::Secondary {
            correct: lattice(n, |u| clamp01(Grade::corrected(s, u, 1.0))),
            key: lattice(n, |u| {
                let k = Grade::key(s, u);
                [k, k, k]
            }),
            denoise,
            median: (1.0 + 2.0 * denoise).round().max(1.0) as u32,
            sigma: blur * 20.0,
        });
    }
    let sharpen = if on(g::CREATIVE_ON) {
        fx.real(g::SHARPEN) as f32 / 100.0
    } else {
        0.0
    };
    if sharpen.abs() > 1e-3 {
        out.push(GradeStep::Sharpen(sharpen.max(-1.0)));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fx::Extra;

    fn grading() -> Fx {
        Fx::new(FxKind::ColorGrading)
    }

    /// 단계가 LUT 하나뿐이면 그 값들.
    fn only_lut(fx: &Fx) -> Vec<Rgb> {
        match steps(fx).as_slice() {
            [GradeStep::Lut(data)] => data.clone(),
            other => panic!("expected one LUT, got {} steps", other.len()),
        }
    }

    fn lut_at(data: &[Rgb], e: Rgb) -> Rgb {
        Table3 {
            size: GRADE_LUT_SIZE,
            lo: [0.0; 3],
            hi: [1.0; 3],
            data: data.to_vec(),
        }
        .apply(e)
    }

    #[test]
    fn a_fresh_grade_does_nothing() {
        assert!(steps(&grading()).is_empty());
    }

    #[test]
    fn exposure_and_contrast_follow_filmcraft() {
        let mut fx = grading();
        fx.values[g::EXPOSURE] = 10; // +1 스톱
        let data = only_lut(&fx);
        // 선형 0.18(인코딩 약 0.461)이 0.36(약 0.630)이 된다.
        let e = linear_to_srgb(0.18);
        let out = lut_at(&data, [e; 3]);
        assert!((out[0] - linear_to_srgb(0.36)).abs() < 2.0 / 255.0, "{out:?}");
        // 대비 +100: S곡선(0.25 → 0.25²(3−0.5) = 0.15625).
        let mut fx = grading();
        fx.values[g::CONTRAST] = 1000;
        let data = only_lut(&fx);
        let out = lut_at(&data, [0.25; 3]);
        assert!((out[0] - 0.15625).abs() < 3.0 / 255.0, "{out:?}");
    }

    #[test]
    fn curves_wheels_and_secondary_are_baked() {
        // 빨강 곡선을 0.5 → 0.75로: 빨강만 밝아진다.
        let mut fx = grading();
        fx.extras.insert(
            g::CURVE_RED,
            Extra::Curve(vec![(0, 0), (5000, 7500), (CURVE_ONE, CURVE_ONE)]),
        );
        let data = only_lut(&fx);
        let out = lut_at(&data, [0.5, 0.5, 0.5]);
        assert!((out[0] - 0.75).abs() < 0.01 && (out[1] - 0.5).abs() < 0.01, "{out:?}");
        // 비네트가 있으면 1단계와 2단계 사이에 들어간다.
        fx.values[g::EXPOSURE] = 5;
        fx.values[g::VIGNETTE_AMOUNT] = -20;
        let kinds: Vec<&str> = steps(&fx)
            .iter()
            .map(|s| match s {
                GradeStep::Lut(_) => "lut",
                GradeStep::Vignette { .. } => "vignette",
                GradeStep::Secondary { .. } => "secondary",
                GradeStep::Sharpen(_) => "sharpen",
            })
            .collect();
        assert_eq!(kinds, ["lut", "vignette", "lut"]);
        // HSL 보조: 빨강 근처만 채도를 0으로(흰색/검정 마스크 보기는 키 그 자체).
        let mut fx = grading();
        fx.values[g::HSL_ON] = 1;
        fx.values[g::HSL_SHOW_MASK] = 3;
        let data = only_lut(&fx);
        assert!(lut_at(&data, [0.9, 0.1, 0.1])[0] > 0.9, "red is keyed");
        assert!(lut_at(&data, [0.1, 0.1, 0.9])[0] < 0.05, "blue is not");
        // 노이즈 제거가 있으면 키를 따로 다듬는다.
        fx.values[g::HSL_DENOISE] = 500;
        assert!(matches!(
            steps(&fx).as_slice(),
            [GradeStep::Secondary { median: 2, .. }]
        ));
    }

    #[test]
    fn cube_files_are_read_and_applied_tetrahedrally() {
        // 빨강과 파랑을 바꾸는 2³ LUT, 그리고 1D 셰이퍼와 함께인 것.
        let mut text = String::from("TITLE \"swap\"\n# comment\nLUT_3D_SIZE 2\n");
        for b in 0..2 {
            for g in 0..2 {
                for r in 0..2 {
                    text.push_str(&format!("{b} {g} {r}\n"));
                }
            }
        }
        let lut = CubeLut::parse(&text).unwrap();
        assert_eq!(lut.title, "swap");
        let out = lut.apply([0.8, 0.3, 0.1]);
        assert!((out[0] - 0.1).abs() < 1e-5 && (out[2] - 0.8).abs() < 1e-5, "{out:?}");
        let rows: String = text.lines().skip(3).map(|l| format!("{l}\n")).collect();
        let shaped = format!("LUT_1D_SIZE 2\nLUT_3D_SIZE 2\n0 0 0\n0.5 0.5 0.5\n{rows}");
        let out = CubeLut::parse(&shaped).unwrap().apply([0.8, 0.3, 0.1]);
        assert!((out[2] - 0.4).abs() < 1e-5, "{out:?}");
        assert!(CubeLut::parse("LUT_3D_SIZE 2\n0 0 0\n").is_err());
        assert!(CubeLut::parse("hello").is_err());
        // 쓴 LUT을 다시 읽으면 같다.
        let data = lattice(3, |c| [c[1], c[2], c[0]]);
        let back = CubeLut::parse(&cube_text(3, &data)).unwrap();
        assert!((back.apply([0.2, 0.4, 0.6])[0] - 0.4).abs() < 1e-5);
    }

    #[test]
    fn curves_are_monotone_and_hue_curves_wrap() {
        let t = curve_table(&[[0.0, 0.0], [0.5, 0.8], [1.0, 1.0]], 101);
        assert!(t.windows(2).all(|w| w[1] >= w[0] - 1e-6), "monotone");
        assert!((t[50] - 0.8).abs() < 1e-5);
        let h = hue_table(&[[0.0, 0.7], [0.5, 0.3]], 101).unwrap();
        assert!((h[0] - h[100]).abs() < 1e-5, "red at both ends");
        assert!(hue_table(&[], 10).is_none());
    }
}
