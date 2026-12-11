//! 비디오 스코프의 계산과 그림(FilmCraft `crates/scopes/src/lib.rs`·`paint.rs`, `crates/ui-egui/src/panels/scopes.rs`와
//! 같은 식).
//!
//! 프로그램 모니터에 보이는 장(효과·색 보정이 다 걸린 것)을 가로 480, 세로 270 안으로 줄여(가까운 점) 신호로 쓴다.
//!
//! | 스코프 | 그리는 것 |
//! |---|---|
//! | 파형 | 열마다 값의 분포(RGB, 루마, YC, YC(크로마 없음)) |
//! | 퍼레이드 | 채널들의 파형을 나란히(RGB, YUV, RGB-흰색) |
//! | 히스토그램 | R·G·B 256칸, 아래가 0, 길이는 √(수/최대) |
//! | 벡터스코프 YUV | Cb 가로, Cr 위, ±0.6 |
//! | 벡터스코프 HLS | 빨강이 BT.709의 빨강 각도, 색조가 각, HLS 채도 × 0.5가 반지름 |

use eframe::egui::{Rect, vec2};
use katarina_i18n::{t, tn};

/// 신호의 최대 크기.
const SIGNAL_MAX: (usize, usize) = (480, 270);
/// 벡터스코프 격자의 크기와 범위.
pub const VECTOR_SIZE: usize = 255;
pub const VECTOR_EXTENT: f32 = 0.6;
/// 피부색 선의 각(도).
pub const SKIN_TONE_DEG: f32 = 123.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ScopeKind {
    VectorscopeYuv,
    VectorscopeHls,
    Histogram,
    Parade,
    Waveform,
}

impl ScopeKind {
    pub const ALL: [ScopeKind; 5] = [
        ScopeKind::VectorscopeYuv,
        ScopeKind::VectorscopeHls,
        ScopeKind::Histogram,
        ScopeKind::Parade,
        ScopeKind::Waveform,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ScopeKind::VectorscopeYuv => t!("벡터스코프 YUV"),
            ScopeKind::VectorscopeHls => t!("벡터스코프 HLS"),
            ScopeKind::Histogram => t!("히스토그램"),
            ScopeKind::Parade => t!("퍼레이드"),
            ScopeKind::Waveform => t!("파형"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WaveformType {
    Rgb,
    Luma,
    Yc,
    YcNoChroma,
}

impl WaveformType {
    pub const ALL: [WaveformType; 4] = [
        WaveformType::Rgb,
        WaveformType::Luma,
        WaveformType::Yc,
        WaveformType::YcNoChroma,
    ];

    pub fn label(self) -> &'static str {
        match self {
            WaveformType::Rgb => "RGB",
            WaveformType::Luma => t!("루마"),
            WaveformType::Yc => "YC",
            WaveformType::YcNoChroma => t!("YC(크로마 없음)"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ParadeType {
    Rgb,
    Yuv,
    RgbWhite,
}

impl ParadeType {
    pub const ALL: [ParadeType; 3] = [ParadeType::Rgb, ParadeType::Yuv, ParadeType::RgbWhite];

    pub fn label(self) -> &'static str {
        match self {
            ParadeType::Rgb => "RGB",
            ParadeType::Yuv => "YUV",
            ParadeType::RgbWhite => t!("RGB-흰색"),
        }
    }
}

/// 색 공간(휘도·색차의 계수). 자동은 Rec. 709다(Katarina는 SDR만 다룬다).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ColorSpace {
    Auto,
    Rec601,
    Rec709,
}

impl ColorSpace {
    pub const ALL: [ColorSpace; 3] = [ColorSpace::Auto, ColorSpace::Rec601, ColorSpace::Rec709];

    pub fn label(self) -> &'static str {
        match self {
            ColorSpace::Auto => t!("자동"),
            ColorSpace::Rec601 => "Rec. 601",
            ColorSpace::Rec709 => "Rec. 709",
        }
    }

    /// (kr, kb).
    fn coefficients(self) -> (f32, f32) {
        match self {
            ColorSpace::Rec601 => (0.299, 0.114),
            ColorSpace::Auto | ColorSpace::Rec709 => (0.2126, 0.0722),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Brightness {
    Dimmed,
    Normal,
    Bright,
}

impl Brightness {
    pub const ALL: [Brightness; 3] = [Brightness::Dimmed, Brightness::Normal, Brightness::Bright];

    pub fn label(self) -> &'static str {
        match self {
            Brightness::Dimmed => t!("흐리게"),
            Brightness::Normal => t!("표준"),
            Brightness::Bright => t!("밝음"),
        }
    }

    pub fn gain(self) -> f32 {
        match self {
            Brightness::Dimmed => 0.55,
            Brightness::Normal => 1.0,
            Brightness::Bright => 1.6,
        }
    }
}

/// 눈금의 단위.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Scale {
    Bits8,
    Float,
}

impl Scale {
    pub const ALL: [Scale; 2] = [Scale::Bits8, Scale::Float];

    pub fn label(self) -> &'static str {
        match self {
            Scale::Bits8 => t!("8비트"),
            Scale::Float => t!("부동"),
        }
    }
}

/// 벡터스코프의 색 막대 표적.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Targets {
    Percent75,
    Percent100,
}

impl Targets {
    pub const ALL: [Targets; 2] = [Targets::Percent75, Targets::Percent100];

    pub fn label(self) -> &'static str {
        match self {
            Targets::Percent75 => "75%",
            Targets::Percent100 => "100%",
        }
    }
}

/// 스코프 패널의 설정(오른쪽 클릭·≡ 메뉴와 아래 줄).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ScopesState {
    /// 보이는 스코프(배치 순서).
    pub shown: Vec<ScopeKind>,
    pub waveform_type: WaveformType,
    pub parade_type: ParadeType,
    pub color_space: ColorSpace,
    pub brightness: Brightness,
    pub scale: Scale,
    /// 신호 제한: 0–1 밖은 0–1로.
    pub clamp: bool,
    pub targets: Targets,
    /// 마지막으로 고른 사전 설정(바꾸면 비운다).
    pub preset: &'static str,
}

impl Default for ScopesState {
    fn default() -> Self {
        Self {
            shown: vec![ScopeKind::Parade],
            waveform_type: WaveformType::Rgb,
            parade_type: ParadeType::Rgb,
            color_space: ColorSpace::Auto,
            brightness: Brightness::Normal,
            scale: Scale::Bits8,
            clamp: true,
            targets: Targets::Percent75,
            preset: "",
        }
    }
}

/// 사전 설정: (이름, 스코프들, 파형 유형, 퍼레이드 유형, 눈금, 신호 제한).
pub type Preset = (
    &'static str,
    &'static [ScopeKind],
    WaveformType,
    ParadeType,
    Scale,
    bool,
);

pub const PRESETS: [Preset; 8] = {
    use ScopeKind::*;
    [
        (
            tn!("파형(RGB)"),
            &[Waveform],
            WaveformType::Rgb,
            ParadeType::Rgb,
            Scale::Bits8,
            true,
        ),
        (
            tn!("파형(루마)"),
            &[Waveform],
            WaveformType::Luma,
            ParadeType::Rgb,
            Scale::Bits8,
            true,
        ),
        (
            tn!("퍼레이드(RGB)"),
            &[Parade],
            WaveformType::Rgb,
            ParadeType::Rgb,
            Scale::Bits8,
            true,
        ),
        (
            tn!("벡터스코프(YUV)"),
            &[VectorscopeYuv],
            WaveformType::Rgb,
            ParadeType::Rgb,
            Scale::Bits8,
            true,
        ),
        (
            tn!("벡터스코프 + 파형 YC"),
            &[VectorscopeYuv, Waveform],
            WaveformType::Yc,
            ParadeType::Rgb,
            Scale::Bits8,
            true,
        ),
        (
            tn!("4개 스코프(YUV, 부동, 클램프 없음)"),
            &[VectorscopeYuv, Histogram, Parade, Waveform],
            WaveformType::Yc,
            ParadeType::Yuv,
            Scale::Float,
            false,
        ),
        (
            tn!("4개 스코프(RGB, 8비트)"),
            &[VectorscopeYuv, Histogram, Parade, Waveform],
            WaveformType::Rgb,
            ParadeType::Rgb,
            Scale::Bits8,
            true,
        ),
        (
            tn!("HLS 벡터스코프 + 히스토그램"),
            &[VectorscopeHls, Histogram],
            WaveformType::Rgb,
            ParadeType::Rgb,
            Scale::Bits8,
            true,
        ),
    ]
};

impl ScopesState {
    pub fn apply_preset(&mut self, preset: &Preset) {
        self.shown = preset.1.to_vec();
        self.waveform_type = preset.2;
        self.parade_type = preset.3;
        self.scale = preset.4;
        self.clamp = preset.5;
        self.preset = preset.0;
    }
}

/// 스코프가 읽는 신호: 0–1 RGB(인코딩한 값).
#[derive(Clone, Debug, PartialEq)]
pub struct Signal {
    pub w: usize,
    pub h: usize,
    pub rgb: Vec<[f32; 3]>,
}

/// RGBA 장을 최대 480×270으로 줄인(가까운 점) 신호.
pub fn signal(rgba: &[u8], width: usize, height: usize) -> Signal {
    let scale = (SIGNAL_MAX.0 as f32 / width.max(1) as f32)
        .min(SIGNAL_MAX.1 as f32 / height.max(1) as f32)
        .min(1.0);
    let (w, h) = (
        ((width as f32 * scale).round() as usize).max(1),
        ((height as f32 * scale).round() as usize).max(1),
    );
    let mut rgb = Vec::with_capacity(w * h);
    for y in 0..h {
        let sy = (((y as f32 + 0.5) / scale) as usize).min(height - 1);
        for x in 0..w {
            let sx = (((x as f32 + 0.5) / scale) as usize).min(width - 1);
            let p = &rgba[(sy * width + sx) * 4..];
            rgb.push([0, 1, 2].map(|k| f32::from(p[k]) / 255.0));
        }
    }
    Signal { w, h, rgb }
}

/// RGB → (Y, Cb, Cr), Cb·Cr는 −0.5–0.5.
pub fn ycbcr(rgb: [f32; 3], space: ColorSpace) -> [f32; 3] {
    let (kr, kb) = space.coefficients();
    let y = kr * rgb[0] + (1.0 - kr - kb) * rgb[1] + kb * rgb[2];
    [y, (rgb[2] - y) / (2.0 * (1.0 - kb)), (rgb[0] - y) / (2.0 * (1.0 - kr))]
}

/// (Y, Cb, Cr) → RGB.
fn rgb_of(y: f32, cb: f32, cr: f32, space: ColorSpace) -> [f32; 3] {
    let (kr, kb) = space.coefficients();
    let r = y + 2.0 * (1.0 - kr) * cr;
    let b = y + 2.0 * (1.0 - kb) * cb;
    let g = (y - kr * r - kb * b) / (1.0 - kr - kb);
    [r, g, b]
}

/// 한 줄기의 칸 수: 열마다, 값의 층마다.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Grid {
    pub name: &'static str,
    pub cols: usize,
    pub rows: usize,
    pub data: Vec<u32>,
}

/// 파형·퍼레이드: 줄기들과 열마다의 표본 수.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Waveform {
    pub per_column: usize,
    pub traces: Vec<Grid>,
}

/// 신호 제한이면 0–1, 아니면 −0.1–1.1.
pub fn range(clamp: bool) -> (f32, f32) {
    if clamp { (0.0, 1.0) } else { (-0.1, 1.1) }
}

fn build(
    s: &Signal,
    clamp: bool,
    rows: usize,
    names: &[&'static str],
    hits: impl Fn([f32; 3]) -> Vec<(usize, f32)>,
) -> Waveform {
    let (lo, hi) = range(clamp);
    let rows = rows.max(2);
    let mut traces: Vec<Grid> = names
        .iter()
        .map(|name| Grid {
            name,
            cols: s.w,
            rows,
            data: vec![0; s.w * rows],
        })
        .collect();
    for y in 0..s.h {
        for x in 0..s.w {
            let mut c = s.rgb[y * s.w + x];
            if clamp {
                c = c.map(|v| v.clamp(0.0, 1.0));
            }
            for (t, v) in hits(c) {
                let v = if clamp { v.clamp(0.0, 1.0) } else { v };
                let f = (v - lo) / (hi - lo);
                if (0.0..=1.0).contains(&f) {
                    let row = ((f * (rows - 1) as f32).round() as usize).min(rows - 1);
                    let grid = &mut traces[t];
                    grid.data[row * grid.cols + x] += 1;
                }
            }
        }
    }
    Waveform {
        per_column: s.h,
        traces,
    }
}

pub fn waveform(s: &Signal, kind: WaveformType, space: ColorSpace, clamp: bool, rows: usize) -> Waveform {
    match kind {
        WaveformType::Rgb => build(s, clamp, rows, &["R", "G", "B"], |c| {
            vec![(0, c[0]), (1, c[1]), (2, c[2])]
        }),
        WaveformType::Luma | WaveformType::YcNoChroma => {
            build(s, clamp, rows, &["Y"], |c| vec![(0, ycbcr(c, space)[0])])
        }
        WaveformType::Yc => build(s, clamp, rows, &["Y", "C"], |c| {
            let [y, cb, cr] = ycbcr(c, space);
            let chroma = cb.hypot(cr);
            if chroma > 1e-6 {
                vec![(0, y), (1, y + chroma), (1, y - chroma)]
            } else {
                vec![(0, y), (1, y)]
            }
        }),
    }
}

pub fn parade(s: &Signal, kind: ParadeType, space: ColorSpace, clamp: bool, rows: usize) -> Waveform {
    match kind {
        ParadeType::Rgb => build(s, clamp, rows, &["R", "G", "B"], |c| {
            vec![(0, c[0]), (1, c[1]), (2, c[2])]
        }),
        ParadeType::RgbWhite => build(s, clamp, rows, &["R", "G", "B", "Y"], |c| {
            vec![(0, c[0]), (1, c[1]), (2, c[2]), (3, ycbcr(c, space)[0])]
        }),
        ParadeType::Yuv => build(s, clamp, rows, &["Y", "Cb", "Cr"], |c| {
            let [y, cb, cr] = ycbcr(c, space);
            vec![(0, y), (1, cb + 0.5), (2, cr + 0.5)]
        }),
    }
}

/// R·G·B 256칸 히스토그램.
pub fn histogram(s: &Signal) -> [Vec<u32>; 3] {
    let mut h = [vec![0u32; 256], vec![0u32; 256], vec![0u32; 256]];
    for c in &s.rgb {
        for k in 0..3 {
            h[k][((c[k].clamp(0.0, 1.0) * 255.0).round() as usize).min(255)] += 1;
        }
    }
    h
}

/// 벡터스코프: `data[y * size + x]`, x = Cb(오른쪽이 +), y = Cr(0행이 +).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Vectorscope {
    pub size: usize,
    pub data: Vec<u32>,
    pub samples: u32,
}

impl Vectorscope {
    fn plot(&mut self, cb: f32, cr: f32) {
        let n = (self.size - 1) as f32;
        let fx = (cb / VECTOR_EXTENT * 0.5 + 0.5) * n;
        let fy = (0.5 - cr / VECTOR_EXTENT * 0.5) * n;
        if (0.0..=n).contains(&fx) && (0.0..=n).contains(&fy) {
            self.data[fy.round() as usize * self.size + fx.round() as usize] += 1;
            self.samples += 1;
        }
    }

    /// 칸 가운데의 (Cb, Cr).
    fn point(&self, x: usize, y: usize) -> [f32; 2] {
        let n = (self.size - 1) as f32;
        [
            (x as f32 / n - 0.5) * 2.0 * VECTOR_EXTENT,
            (0.5 - y as f32 / n) * 2.0 * VECTOR_EXTENT,
        ]
    }
}

/// 색차 점의 각(+Cb에서 반시계, 도).
fn angle_deg(cb: f32, cr: f32) -> f32 {
    cr.atan2(cb).to_degrees().rem_euclid(360.0)
}

/// 순수한 빨강의 각(HLS 벡터스코프가 색조 0을 여기에 둔다).
pub fn red_angle(space: ColorSpace) -> f32 {
    let [_, cb, cr] = ycbcr([1.0, 0.0, 0.0], space);
    angle_deg(cb, cr)
}

pub fn vectorscope(s: &Signal, hls: bool, space: ColorSpace, clamp: bool) -> Vectorscope {
    let mut v = Vectorscope {
        size: VECTOR_SIZE,
        data: vec![0; VECTOR_SIZE * VECTOR_SIZE],
        samples: 0,
    };
    let red = red_angle(space);
    for &c in &s.rgb {
        if hls {
            let c = c.map(|x| x.clamp(0.0, 1.0));
            let [h, sat, _] = katarina_core::grade::rgb_to_hsl(c[0], c[1], c[2]);
            let a = (red + h * 360.0).to_radians();
            let r = sat.clamp(0.0, 1.0) * 0.5;
            v.plot(r * a.cos(), r * a.sin());
        } else {
            let c = if clamp { c.map(|x| x.clamp(0.0, 1.0)) } else { c };
            let [_, cb, cr] = ycbcr(c, space);
            v.plot(cb, cr);
        }
    }
    v
}

/// 색 막대 표적(R, Mg, B, Cy, G, Yl): (이름, RGB, Cb, Cr).
pub fn targets(space: ColorSpace, amplitude: f32) -> [(&'static str, [f32; 3], f32, f32); 6] {
    let a = amplitude;
    let t = |name, rgb: [f32; 3]| {
        let [_, cb, cr] = ycbcr(rgb, space);
        (name, rgb, cb, cr)
    };
    [
        t("R", [a, 0.0, 0.0]),
        t("Mg", [a, 0.0, a]),
        t("B", [0.0, 0.0, a]),
        t("Cy", [0.0, a, a]),
        t("G", [0.0, a, 0.0]),
        t("Yl", [a, a, 0.0]),
    ]
}

/// HLS 벡터스코프의 색조 이름(반지름 0.5): (이름, Cb, Cr).
pub fn hls_targets(space: ColorSpace) -> [(&'static str, f32, f32); 6] {
    let red = red_angle(space);
    let at = |name, h: f32| {
        let a = (red + h).to_radians();
        (name, 0.5 * a.cos(), 0.5 * a.sin())
    };
    [
        at("R", 0.0),
        at("Yl", 60.0),
        at("G", 120.0),
        at("Cy", 180.0),
        at("B", 240.0),
        at("Mg", 300.0),
    ]
}

/// 칸의 밝기(0–1): 표본 수의 로그를 "가득 찬 칸"의 수에 견준다.
fn intensity(count: u32, reference: f32, gain: f32) -> f32 {
    if count == 0 {
        return 0.0;
    }
    let r = (1.0 + reference.max(1.0)).ln();
    (gain * (0.12 + 0.88 * (1.0 + count as f32).ln() / r)).clamp(0.0, 1.0)
}

/// 그린 그림: (너비, 높이, 곱한 투명도의 RGBA).
pub type Image = (usize, usize, Vec<u8>);

pub const RED: [f32; 3] = [1.0, 0.16, 0.16];
pub const GREEN: [f32; 3] = [0.16, 1.0, 0.16];
pub const BLUE: [f32; 3] = [0.3, 0.38, 1.0];
pub const WHITE: [f32; 3] = [0.85, 0.85, 0.85];
const LUMA: [f32; 3] = [0.55, 1.0, 0.7];

/// 줄기의 색.
pub fn trace_color(name: &str, waveform: Option<WaveformType>) -> [f32; 3] {
    match (name, waveform) {
        ("R", _) => RED,
        ("G", _) => GREEN,
        ("B", _) | ("Cb", _) | ("C", _) => BLUE,
        ("Cr", _) => [1.0, 0.45, 0.45],
        ("Y", Some(WaveformType::Luma)) => WHITE,
        ("Y", Some(_)) => LUMA,
        _ => WHITE,
    }
}

/// 줄기들을 더해 그린다(가장 높은 값이 위). 빈 칸은 투명하다.
pub fn paint_grids(layers: &[(&Grid, [f32; 3])], per_column: usize, gain: f32) -> Image {
    let Some((first, _)) = layers.first() else {
        return (0, 0, Vec::new());
    };
    let (w, h) = (first.cols, first.rows);
    let reference = (per_column as f32 / 2.0).max(1.0);
    let mut acc = vec![[0f32; 3]; w * h];
    for (grid, color) in layers {
        for row in 0..h {
            let dst = (h - 1 - row) * w;
            for x in 0..w {
                let c = grid.data[row * w + x];
                if c > 0 {
                    let i = intensity(c, reference, gain);
                    for k in 0..3 {
                        acc[dst + x][k] += color[k] * i;
                    }
                }
            }
        }
    }
    let mut out = vec![0u8; w * h * 4];
    for (o, a) in out.as_chunks_mut::<4>().0.iter_mut().zip(&acc) {
        let m = a[0].max(a[1]).max(a[2]);
        if m > 0.0 {
            o.copy_from_slice(&[
                (a[0].min(1.0) * 255.0).round() as u8,
                (a[1].min(1.0) * 255.0).round() as u8,
                (a[2].min(1.0) * 255.0).round() as u8,
                (m.min(1.0) * 255.0).round() as u8,
            ]);
        }
    }
    (w, h, out)
}

/// 퍼레이드: 줄기들을 나란히(사이에 폭의 1/24).
pub fn paint_parade(w: &Waveform, gain: f32) -> Image {
    let n = w.traces.len();
    let Some(first) = w.traces.first() else {
        return (0, 0, Vec::new());
    };
    let (cw, rows) = (first.cols, first.rows);
    let gap = (cw / 24).max(2);
    let width = cw * n + gap * (n - 1);
    let mut out = vec![0u8; width * rows * 4];
    for (i, grid) in w.traces.iter().enumerate() {
        let (_, _, px) = paint_grids(&[(grid, trace_color(grid.name, None))], w.per_column, gain);
        let x0 = i * (cw + gap);
        for y in 0..rows {
            out[(y * width + x0) * 4..(y * width + x0 + cw) * 4].copy_from_slice(&px[y * cw * 4..(y + 1) * cw * 4]);
        }
    }
    (width, rows, out)
}

/// 히스토그램: 아래가 0, 오른쪽으로 √(수/최대), R·G·B를 더한다.
pub fn paint_histogram(h: &[Vec<u32>; 3], gain: f32) -> Image {
    let (w, rows) = (256usize, 256usize);
    let max = h.iter().flatten().copied().max().unwrap_or(0).max(1) as f32;
    let len = |c: u32| ((c as f32 / max).sqrt() * w as f32).round() as usize;
    let mut out = vec![0u8; w * rows * 4];
    for (bin, ((r, g), b)) in h[0].iter().zip(&h[1]).zip(&h[2]).enumerate().take(rows) {
        let y = rows - 1 - bin;
        let lengths = [len(*r), len(*g), len(*b)];
        for x in 0..w {
            let mut s = [0f32; 3];
            for (k, color) in [RED, GREEN, BLUE].iter().enumerate() {
                if x < lengths[k] {
                    for c in 0..3 {
                        s[c] += color[c];
                    }
                }
            }
            let s = s.map(|v| (v * 0.75 * gain).min(1.0));
            let a = s[0].max(s[1]).max(s[2]);
            if a > 0.0 {
                out[(y * w + x) * 4..(y * w + x) * 4 + 4].copy_from_slice(&[
                    (s[0] * 255.0) as u8,
                    (s[1] * 255.0) as u8,
                    (s[2] * 255.0) as u8,
                    (a * 255.0) as u8,
                ]);
            }
        }
    }
    (w, rows, out)
}

/// 벡터스코프: 점마다 그 자리의 색(가운데 밝기, 흰색 쪽으로 옅게)으로 3×3에 번진다.
pub fn paint_vectorscope(v: &Vectorscope, gain: f32) -> Image {
    let n = v.size;
    let reference = (v.samples as f32 / 64.0).max(1.0);
    let mut level = vec![0f32; n * n];
    let mut tint = vec![[0f32; 3]; n * n];
    for y in 0..n {
        for x in 0..n {
            let c = v.data[y * n + x];
            if c == 0 {
                continue;
            }
            let i = intensity(c, reference, gain);
            let [cb, cr] = v.point(x, y);
            let rgb = rgb_of(0.6, cb * 0.8, cr * 0.8, ColorSpace::Rec709);
            let t = rgb.map(|q| 0.55 + 0.45 * q.clamp(0.0, 1.0));
            for (dy, dx, w) in [
                (0i64, 0i64, 1.0f32),
                (-1, 0, 0.6),
                (1, 0, 0.6),
                (0, -1, 0.6),
                (0, 1, 0.6),
                (-1, -1, 0.35),
                (-1, 1, 0.35),
                (1, -1, 0.35),
                (1, 1, 0.35),
            ] {
                let (yy, xx) = (y as i64 + dy, x as i64 + dx);
                if yy < 0 || xx < 0 || yy >= n as i64 || xx >= n as i64 {
                    continue;
                }
                let k = yy as usize * n + xx as usize;
                if i * w > level[k] {
                    level[k] = i * w;
                    tint[k] = t;
                }
            }
        }
    }
    let mut out = vec![0u8; n * n * 4];
    for ((o, l), t) in out.as_chunks_mut::<4>().0.iter_mut().zip(&level).zip(&tint) {
        if *l > 0.0 {
            o.copy_from_slice(&[
                (t[0] * l * 255.0).round() as u8,
                (t[1] * l * 255.0).round() as u8,
                (t[2] * l * 255.0).round() as u8,
                (l * 255.0).round() as u8,
            ]);
        }
    }
    (n, n, out)
}

/// 스코프 `n`개의 칸: 칸의 비율이 4:3에 가장 가까운 격자.
pub fn layout(area: Rect, n: usize) -> Vec<Rect> {
    if n == 0 {
        return Vec::new();
    }
    let best = (1..=n)
        .map(|cols| {
            let rows = n.div_ceil(cols);
            let a = (area.width() / cols as f32) / (area.height() / rows as f32).max(1.0);
            (cols, (a / 1.33).ln().abs() + if cols * rows > n { 0.15 } else { 0.0 })
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map_or(1, |x| x.0);
    let rows = n.div_ceil(best);
    let (cw, ch) = (area.width() / best as f32, area.height() / rows as f32);
    (0..n)
        .map(|i| {
            Rect::from_min_size(
                area.min + vec2((i % best) as f32 * cw, (i / best) as f32 * ch),
                vec2(cw, ch),
            )
            .shrink(2.0)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 왼쪽 반은 빨강(255, 0, 0), 오른쪽 반은 회색 128인 8×4 그림.
    fn frame() -> Vec<u8> {
        let mut rgba = Vec::new();
        for _y in 0..4 {
            for x in 0..8 {
                rgba.extend_from_slice(if x < 4 {
                    &[255, 0, 0, 255]
                } else {
                    &[128, 128, 128, 255]
                });
            }
        }
        rgba
    }

    #[test]
    fn waveforms_count_each_column() {
        let s = signal(&frame(), 8, 4);
        assert_eq!((s.w, s.h), (8, 4));
        let w = waveform(&s, WaveformType::Rgb, ColorSpace::Auto, true, 256);
        let red = &w.traces[0];
        // 왼쪽 열의 빨강은 맨 위(255), 오른쪽 열은 가운데(128).
        assert_eq!(red.data[255 * 8], 4);
        assert_eq!(red.data[128 * 8 + 7], 4);
        let luma = waveform(&s, WaveformType::Luma, ColorSpace::Rec709, true, 256);
        // 빨강의 BT.709 휘도 0.2126 → 약 54번째 층.
        assert_eq!(luma.traces[0].data[54 * 8], 4);
        let p = parade(&s, ParadeType::Yuv, ColorSpace::Rec709, true, 256);
        assert_eq!(p.traces.len(), 3);
    }

    #[test]
    fn histograms_and_vectorscopes_place_colours() {
        let s = signal(&frame(), 8, 4);
        let h = histogram(&s);
        assert_eq!((h[0][255], h[0][128], h[1][0]), (16, 16, 16));
        let v = vectorscope(&s, false, ColorSpace::Rec709, true);
        assert_eq!(v.samples, 32);
        // 회색은 가운데, 빨강은 빨강 표적 자리.
        let centre = (VECTOR_SIZE / 2) * VECTOR_SIZE + VECTOR_SIZE / 2;
        assert_eq!(v.data[centre], 16);
        let red = targets(ColorSpace::Rec709, 1.0)[0];
        let n = (VECTOR_SIZE - 1) as f32;
        let (x, y) = (
            ((red.2 / VECTOR_EXTENT * 0.5 + 0.5) * n).round() as usize,
            ((0.5 - red.3 / VECTOR_EXTENT * 0.5) * n).round() as usize,
        );
        assert_eq!(v.data[y * VECTOR_SIZE + x], 16);
        assert!((red_angle(ColorSpace::Rec709) - 103.0).abs() < 2.0);
        let (w, h, px) = paint_vectorscope(&v, 1.0);
        assert_eq!(
            (w, h, px.len()),
            (VECTOR_SIZE, VECTOR_SIZE, VECTOR_SIZE * VECTOR_SIZE * 4)
        );
    }

    #[test]
    fn layout_prefers_four_by_three_cells() {
        let cells = layout(
            Rect::from_min_size(eframe::egui::pos2(0.0, 0.0), vec2(1200.0, 300.0)),
            4,
        );
        assert_eq!(cells.len(), 4);
        // 넓은 칸이면 한 줄에 넷.
        assert!(cells[3].min.y < 10.0, "{cells:?}");
        let cells = layout(Rect::from_min_size(eframe::egui::pos2(0.0, 0.0), vec2(400.0, 300.0)), 4);
        assert!(cells[2].min.y > 100.0, "two rows");
    }
}
