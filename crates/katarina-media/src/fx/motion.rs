//! 클립 시간으로 움직이는 효과(카메라 흔들림, 흔들기, 확대, 축소, 이동, 회전, 파동 왜곡, 스트로브 조명, 시간
//! 포스터화)와 RGB 분할(FilmCraft `crates/render/src/vfx/distort.rs`, `effects.rs`, `vfx/temporal.rs`,
//! `vfx/lights.rs`의 식).
//!
//! **클립 시계**: FilmCraft는 클립 시작부터의 시간(초, `cx.seconds`)으로 효과를 움직인다. 효과 필터가 보는 시각은
//! 원본 시각이라(`-copyts`), 효과 앞에 레이어가 쓰는 것과 같은 격자의 `fps`를 두어([`Clock::grid`]) 출력 한 장에
//! 효과의 한 장이 오게 한다. 그 k번째 장(필터의 프레임 번호 `in − 1`, `n`, `N`)이 보이는 클립 시간은 [`Clock`]이
//! 안다. 그래서 클립이 원본 중간에서 시작해도, 속도·역방향이 바뀌어도, 재생을 클립 중간에서 시작해도 FilmCraft와
//! 같은 시간이다.
//!
//! **프레임마다의 아핀 사상**(Recipe P): `perspective`(`eval=frame`)의 모서리 여덟 좌표를 프레임 번호 `in`의 표로
//! 쓴다. 표는 읽는 장마다 FilmCraft의 `place`(노이즈는 Rust로 옮긴 `noise3`)를 계산해 균형 잡힌 `if`로 짓고, 길어서
//! LUT 폴더의 파일에 두어 옵션을 파일에서 읽는다(`/x0=파일`). 값이 바뀌지 않는 좌표는 숫자로 쓴다.

use std::f64::consts::TAU;
use std::sync::Arc;

use katarina_core::{FrameRate, Fx, FxKind, Stamp};

use super::{Affine, hash_of, label, num, rgb, then};

/// 효과가 보는 클립 시계: 효과 앞에서 프레임을 고르는 격자와, 그 격자의 k번째 장(0부터)이 보이는 클립 시간.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Clock {
    /// 격자의 프레임 레이트(원본 쪽, 분수)와 첫 장의 원본 시각(초, 레이어의 `fps`가 쓰는 `start_time` 그대로).
    pub fps: (u64, u64),
    pub start: String,
    /// 첫 장(k = 0)이 보이는 클립 시간(클립 시작부터의 시퀀스 프레임). 역방향이면 장마다 하나씩 준다.
    pub first: i64,
    pub reverse: bool,
    /// 프레임 고정: 격자의 첫 장만 되풀이한다(그 위에서 효과는 클립 시간대로 움직인다).
    pub hold: bool,
    /// 읽는 장 수.
    pub frames: i64,
    /// 클립 길이(시퀀스 프레임)와 시퀀스 프레임 레이트.
    pub length: i64,
    pub rate: FrameRate,
    /// 클립의 정보를 그리는 효과가 있으면 그 클립의 이름들과 시간.
    pub stamp: Option<Arc<Stamp>>,
    /// 클립의 장들을 분석하는 효과가 있으면 그 결과를 찾는 열쇠([`crate::analysis`]).
    pub clip: Option<u64>,
    /// 시퀀스 화면의 크기(자동 리프레임이 채울 화면).
    pub frame: (u32, u32),
}

impl Clock {
    /// k번째 장의 클립 시간(초, FilmCraft의 `cx.seconds`).
    pub(super) fn seconds(&self, k: i64) -> f64 {
        let frame = if self.reverse { self.first - k } else { self.first + k };
        frame as f64 * f64::from(self.rate.den()) / f64::from(self.rate.num())
    }

    /// 장 번호 식 `k`(0부터)의 클립 시간 식(초).
    fn seconds_expr(&self, k: &str) -> String {
        let sign = if self.reverse { '-' } else { '+' };
        format!("({}{sign}{k})*{}/{}", self.first, self.rate.den(), self.rate.num())
    }

    /// 클립 길이(초, FilmCraft의 `clip_seconds`).
    fn length_seconds(&self) -> f64 {
        self.length as f64 * f64::from(self.rate.den()) / f64::from(self.rate.num())
    }

    /// 효과 앞에 두는 격자: 레이어와 같은 `fps`로 출력 한 장에 한 장씩 고른다. 원본 끝(사진은 첫 장) 뒤는 마지막
    /// 장을 되풀이한다. 프레임 고정은 첫 장을 되풀이한다.
    pub(crate) fn grid(&self) -> String {
        let fps = self.fps_filter();
        if self.hold {
            format!("tpad=stop=-1:stop_mode=clone,{fps},trim=end_frame=1,tpad=stop=-1:stop_mode=clone")
        } else {
            format!("tpad=stop=-1:stop_mode=clone,{fps}")
        }
    }

    fn fps_filter(&self) -> String {
        format!(
            "fps=fps={}/{}:start_time={}:round=near",
            self.fps.0, self.fps.1, self.start
        )
    }
}

/// 효과가 표·지도 파일을 LUT 폴더에 굽는지.
pub(super) fn bakes_files(kind: FxKind) -> bool {
    matches!(
        kind,
        FxKind::CameraShake
            | FxKind::Wiggle
            | FxKind::Grow
            | FxKind::Shrink
            | FxKind::Move
            | FxKind::Spin
            | FxKind::WaveWarp
    )
}

/// 이 묶음의 비디오 효과 하나의 필터. 아무것도 바꾸지 않는 값이면 `None`. 클립 시간으로 움직이는 효과는 시계가
/// 없으면 그리지 않는다.
pub(super) fn video(fx: &Fx, size: (u32, u32), clock: Option<&Clock>) -> Option<String> {
    if size.0 == 0 || size.1 == 0 {
        return None;
    }
    match fx.kind {
        FxKind::RgbSplit => rgb_split(fx, size),
        FxKind::WaveWarp if fx.value(3) == 0 => wave_warp(fx, size, None),
        FxKind::WaveWarp => wave_warp(fx, size, Some(clock?)),
        FxKind::CameraShake => camera_shake(fx, size, clock?),
        FxKind::Wiggle => wiggle(fx, size, clock?),
        FxKind::Grow | FxKind::Shrink => grow(fx, size, clock?),
        FxKind::Move => move_fx(fx, size, clock?),
        FxKind::Spin => spin(fx, size, clock?),
        FxKind::StrobeLight => strobe(fx, clock?),
        FxKind::PosterizeTime => posterize_time(fx, clock?),
        _ => None,
    }
}

/// FilmCraft가 매개변수를 읽는 값(f32를 f64로 넓힌 것).
fn f(fx: &Fx, i: usize) -> f64 {
    f64::from(fx.real(i) as f32)
}

/// 색에 투명도를 곱한다(반올림). FFmpeg의 8비트 `premultiply`는 256으로 나눠 불투명한 밝은 값도 1 어두워진다.
fn premultiply() -> String {
    super::geometry::alpha_lut("round(x*y/255)")
}

/// 곱한 투명도를 되돌린다(반올림).
fn unpremultiply() -> String {
    super::geometry::alpha_lut("if(y,min(round(x*255/y),255),0)")
}

// ------------------------------------------------------------------ 노이즈(FilmCraft `vfx.rs`)

/// 정수 격자점의 해시(FilmCraft `hash_u`).
fn hash_u(x: i64, y: i64, z: i64, seed: u64) -> u64 {
    let mut h = (x as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
        ^ (y as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F)
        ^ (z as u64).wrapping_mul(0x1656_67B1_9E37_79F9)
        ^ seed.wrapping_mul(0x27D4_EB2F_1656_67C5);
    h ^= h >> 31;
    h = h.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    h ^= h >> 29;
    h = h.wrapping_mul(0x94D0_49BB_1331_11EB);
    h ^ (h >> 32)
}

fn fade(t: f32) -> f32 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

/// 정육면체의 모서리 방향 12개 가운데 하나와의 내적(Perlin 2002).
fn grad3(h: u64, x: f32, y: f32, z: f32) -> f32 {
    match h % 12 {
        0 => x + y,
        1 => -x + y,
        2 => x - y,
        3 => -x - y,
        4 => x + z,
        5 => -x + z,
        6 => x - z,
        7 => -x - z,
        8 => y + z,
        9 => -y + z,
        10 => y - z,
        _ => -y - z,
    }
}

/// 3차원 기울기 노이즈, 약 −1–1(FilmCraft `noise3`, f32 그대로).
pub(crate) fn noise3(x: f32, y: f32, z: f32, seed: u64) -> f32 {
    let (xi, yi, zi) = (x.floor(), y.floor(), z.floor());
    let (xf, yf, zf) = (x - xi, y - yi, z - zi);
    let (xi, yi, zi) = (xi as i64, yi as i64, zi as i64);
    let (u, v, w) = (fade(xf), fade(yf), fade(zf));
    let g = |dx: i64, dy: i64, dz: i64| {
        grad3(
            hash_u(xi + dx, yi + dy, zi + dz, seed),
            xf - dx as f32,
            yf - dy as f32,
            zf - dz as f32,
        )
    };
    let l = |a: f32, b: f32, t: f32| a + (b - a) * t;
    let x00 = l(g(0, 0, 0), g(1, 0, 0), u);
    let x10 = l(g(0, 1, 0), g(1, 1, 0), u);
    let x01 = l(g(0, 0, 1), g(1, 0, 1), u);
    let x11 = l(g(0, 1, 1), g(1, 1, 1), u);
    l(l(x00, x10, v), l(x01, x11, v), w) * 0.9
}

/// 시간에 따라 부드러운 1차원 노이즈(−1–1): 흔들기·흔들림의 채널(FilmCraft `noise1`).
fn noise1(t: f64, channel: u64, seed: u64) -> f32 {
    noise3(t as f32, channel as f32 * 7.31 + 0.5, 0.37, seed)
}

// ------------------------------------------------------------------ 프레임마다의 아핀 사상(Recipe P)

/// FilmCraft `place`: 그림을 `c` 둘레로 `scale`배 하고 `rot`도(시계 방향) 돌린 뒤 `off`만큼 옮긴다(원본 → 결과,
/// `T(c + off)·R(rot)·S(scale)·T(−c)`).
fn place(c: (f64, f64), off: (f64, f64), scale: f64, rot: f64) -> Affine {
    let (s, co) = rot.to_radians().sin_cos();
    let linear = [scale * co, scale * s, -scale * s, scale * co, 0.0, 0.0];
    then(
        [1.0, 0.0, 0.0, 1.0, c.0 + off.0, c.1 + off.1],
        then(linear, [1.0, 0.0, 0.0, 1.0, -c.0, -c.1]),
    )
}

/// FilmCraft `ease`(이징 메뉴의 번호).
fn ease(kind: i32, t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    match kind {
        1 => t * t,
        2 => 1.0 - (1.0 - t) * (1.0 - t),
        3 => t * t * (3.0 - 2.0 * t),
        _ => t,
    }
}

/// 클립의 진행(FilmCraft `clip_progress`): 첫 장 0, 클립 끝 1.
fn progress(clock: &Clock, seconds: f64) -> f64 {
    let d = clock.length_seconds();
    if d <= 1e-9 { 0.0 } else { (seconds / d).clamp(0.0, 1.0) }
}

/// FilmCraft `transformed`의 밉 단계: 두 배 넘게 줄이는 동안 반으로 줄인 횟수.
fn mip_level(m: &Affine, size: (u32, u32)) -> u32 {
    let shrink = 1.0 / m[0].hypot(m[1]).min(m[2].hypot(m[3])).max(1e-6);
    let (mut level, mut factor, (mut w, mut h)) = (0, shrink, size);
    while factor >= 2.0 && w >= 4 && h >= 4 {
        level += 1;
        factor /= 2.0;
        (w, h) = (w / 2, h / 2);
    }
    level
}

/// 숫자들의 표: 프레임 번호 `in`(1부터)의 값을 고르는 균형 잡힌 `if`(끝 밖은 끝 값). 값이 모두 같으면 그 숫자.
fn table(values: &[String]) -> String {
    fn tree(values: &[String], lo: usize, hi: usize, out: &mut String) {
        if hi - lo == 1 {
            out.push_str(&values[lo]);
            return;
        }
        let mid = (lo + hi) / 2;
        out.push_str(&format!("if(lt(in,{}),", mid + 1));
        tree(values, lo, mid, out);
        out.push(',');
        tree(values, mid, hi, out);
        out.push(')');
    }
    if values.iter().all(|v| *v == values[0]) {
        return values[0].clone();
    }
    let mut out = String::new();
    tree(values, 0, values.len(), &mut out);
    out
}

/// `perspective` 옵션 하나(`x0` …): 값이 하나면 숫자, 아니면 표를 LUT 폴더의 파일에 두고 파일에서 읽는다.
fn corner_option(name: &str, values: &[String]) -> String {
    let text = table(values);
    if !text.starts_with("if(") {
        return format!("{name}={text}");
    }
    let file = format!("{}motion-{:016x}.txt", crate::hdr::FX_PREFIX, hash_of(&text));
    if let Err(e) = crate::hdr::write_lut(&file, || text) {
        log::warn!("could not write {file}: {e}");
    }
    format!("/{name}={file}")
}

/// 읽는 장마다 사상 `at`(클립 시간(초), 표본 번호 → 원본 → 결과 사상)으로 옮긴 그림. 표본이 여럿이면(모션 흐림)
/// 표본마다 옮긴 그림을 곱한 투명도로 평균한다. 쌍선형이고 그림 밖은 투명하다(FilmCraft `transformed`). 모든 장이
/// 두 배 넘게 줄이는 같은 밉 단계면 원본을 먼저 그만큼 줄인다.
fn moving(clock: &Clock, size: (u32, u32), samples: usize, at: impl Fn(f64, usize) -> Affine) -> String {
    warped(clock, size, samples, false, at)
}

/// [`moving`]: `clamp`면 그림 밖이 투명하지 않고 가장자리 픽셀을 늘린 것이다(FilmCraft `sample_bilinear_clamped`).
pub(super) fn warped(
    clock: &Clock,
    size: (u32, u32),
    samples: usize,
    clamp: bool,
    at: impl Fn(f64, usize) -> Affine,
) -> String {
    let n = clock.frames.max(1);
    let mut maps: Vec<Vec<Affine>> = (0..samples)
        .map(|i| (0..n).map(|k| at(clock.seconds(k), i)).collect())
        .collect();
    let levels: Vec<u32> = maps.iter().flatten().map(|m| mip_level(m, size)).collect();
    let level = if levels.iter().all(|l| *l == levels[0]) {
        levels[0]
    } else {
        0
    };
    let mut filters = Vec::new();
    if level > 0 {
        filters.push(format!(
            "{},scale={}:{}:flags=area,{}",
            premultiply(),
            size.0 >> level,
            size.1 >> level,
            unpremultiply()
        ));
        let k = f64::from(1u32 << level);
        for m in maps.iter_mut().flatten() {
            *m = then(*m, [k, 0.0, 0.0, k, 0.0, 0.0]);
        }
    }
    // 줄인 그림도 원래 크기의 투명한 여백 안 왼쪽 위에 놓는다. 여백을 두른 그림의 픽셀 번호 P는 FilmCraft의 좌표
    // P − 1.5다.
    let (pw, ph) = (size.0 + 4, size.1 + 4);
    let corners = [(0, 0), (pw, 0), (0, ph), (pw, ph)].map(|(x, y)| (f64::from(x) - 1.5, f64::from(y) - 1.5));
    let warps: Vec<String> = maps
        .iter()
        .map(|frames| {
            let options: Vec<String> = (0..8)
                .map(|j| {
                    let (x, y) = corners[j / 2];
                    let values: Vec<String> = frames
                        .iter()
                        .map(|m| {
                            let v = if j % 2 == 0 {
                                m[0] * x + m[2] * y + m[4]
                            } else {
                                m[1] * x + m[3] * y + m[5]
                            };
                            format!("{:.3}", v + 1.5)
                        })
                        .collect();
                    corner_option(&format!("{}{}", if j % 2 == 0 { 'x' } else { 'y' }, j / 2), &values)
                })
                .collect();
            format!(
                "perspective={}:sense=destination:interpolation=linear:eval=frame",
                options.join(":")
            )
        })
        .collect();
    let edges = if clamp {
        ",fillborders=left=2:right=2:top=2:bottom=2:mode=smear"
    } else {
        ""
    };
    filters.push(format!("pad={pw}:{ph}:2:2:color=black@0{edges},{}", premultiply()));
    if let [only] = warps.as_slice() {
        filters.push(only.clone());
    } else {
        let p = label();
        let outs: String = (0..warps.len()).map(|i| format!("[{p}s{i}]")).collect();
        let mut graph = format!("split={}{outs}", warps.len());
        for (i, warp) in warps.iter().enumerate() {
            graph.push_str(&format!(";[{p}s{i}]{warp}[{p}w{i}]"));
        }
        graph.push(';');
        graph.extend((0..warps.len()).map(|i| format!("[{p}w{i}]")));
        graph.push_str(&format!("mix=inputs={}", warps.len()));
        filters.push(graph);
    }
    filters.push(format!("{},crop={}:{}:2:2", unpremultiply(), size.0, size.1));
    filters.join(",")
}

/// 카메라 흔들림(FilmCraft `camera_shake`): 옥타브를 겹친 노이즈로 위치·회전·확대/축소를 흔든다. 모션 흐림은
/// 시퀀스 한 프레임의 ±흐림/2 사이 다섯 시각의 평균이다.
fn camera_shake(fx: &Fx, size: (u32, u32), clock: &Clock) -> Option<String> {
    if (0..3).all(|i| fx.value(i) == 0) {
        return None;
    }
    let (amt, rot, zoom, freq) = (f(fx, 0), f(fx, 1), f(fx, 2) / 100.0, f(fx, 3));
    let octaves = (fx.real(4) as f32).clamp(1.0, 6.0) as usize;
    let blur = f(fx, 5) / 100.0;
    let seed = (fx.real(6) as f32).max(0.0) as u64;
    let fps = clock.rate.as_f64();
    let shake = |t: f64, ch: u64| -> f64 {
        let (mut s, mut a, mut f, mut norm) = (0.0, 1.0, 1.0, 0.0);
        for o in 0..octaves {
            s += f64::from(noise1(t * freq * f, ch * 10 + o as u64, seed)) * a;
            norm += a;
            a *= 0.5;
            f *= 2.0;
        }
        s / norm * 1.6
    };
    let c = (f64::from(size.0) / 2.0, f64::from(size.1) / 2.0);
    let samples = if blur > 0.0 { 5 } else { 1 };
    Some(moving(clock, size, samples, |t0, i| {
        let k = if samples > 1 { i as f64 / 4.0 - 0.5 } else { 0.0 };
        let t = t0 + k * blur / fps;
        let off = (shake(t, 0) * amt, shake(t, 1) * amt);
        let s = 1.0 + zoom * (0.5 + 0.5 * shake(t, 3));
        place(c, off, s, shake(t, 2) * rot)
    }))
}

/// 흔들기(FilmCraft `wiggle`): 한 옥타브 노이즈로 위치·회전·비율을 흔든다.
fn wiggle(fx: &Fx, size: (u32, u32), clock: &Clock) -> Option<String> {
    if (1..4).all(|i| fx.value(i) == 0) {
        return None;
    }
    let (freq, amt, rotation, scale) = (f(fx, 0), f(fx, 1), f(fx, 2), f(fx, 3));
    let dims = fx.value(4);
    let seed = (fx.real(5) as f32).max(0.0) as u64;
    let c = (f64::from(size.0) / 2.0, f64::from(size.1) / 2.0);
    Some(moving(clock, size, 1, |seconds, _| {
        let t = seconds * freq;
        let ox = if dims == 2 {
            0.0
        } else {
            f64::from(noise1(t, 0, seed)) * amt * 1.6
        };
        let oy = if dims == 1 {
            0.0
        } else {
            f64::from(noise1(t, 1, seed)) * amt * 1.6
        };
        let rot = f64::from(noise1(t, 2, seed)) * rotation * 1.6;
        let sc = 1.0 + f64::from(noise1(t, 3, seed)) * scale / 100.0 * 1.6;
        place(c, (ox, oy), sc.max(1e-3), rot)
    }))
}

/// 확대·축소(FilmCraft `grow`): 클립 동안 비율 시작에서 비율 끝으로 중앙 둘레로 키운다(이징).
fn grow(fx: &Fx, size: (u32, u32), clock: &Clock) -> Option<String> {
    if fx.value(0) == 1000 && fx.value(1) == 1000 {
        return None;
    }
    let (a, b) = (f(fx, 0), f(fx, 1));
    let c = (
        fx.real(2) / 100.0 * f64::from(size.0),
        fx.real(3) / 100.0 * f64::from(size.1),
    );
    let kind = fx.value(4);
    Some(moving(clock, size, 1, |seconds, _| {
        let p = ease(kind, progress(clock, seconds));
        let s = (a + (b - a) * p) / 100.0;
        place(c, (0.0, 0.0), s.max(1e-4), 0.0)
    }))
}

/// 이동(FilmCraft `move_fx`): 클립 동안 오프셋 시작에서 오프셋 끝으로 옮긴다(이징). 모션 흐림은 한 프레임의
/// 진행 ±흐림/2 사이 다섯 표본의 평균이다.
fn move_fx(fx: &Fx, size: (u32, u32), clock: &Clock) -> Option<String> {
    if (0..4).all(|i| fx.value(i) == 0) {
        return None;
    }
    let (from, to) = ((fx.real(0), fx.real(1)), (fx.real(2), fx.real(3)));
    let kind = fx.value(4);
    let blur = f(fx, 5) / 100.0;
    let span = 1.0 / (clock.rate.as_f64() * clock.length_seconds()).max(1.0);
    let samples = if blur > 0.0 && span > 0.0 { 5 } else { 1 };
    let c = (f64::from(size.0) / 2.0, f64::from(size.1) / 2.0);
    Some(moving(clock, size, samples, |seconds, i| {
        let k = if samples > 1 { i as f64 / 4.0 - 0.5 } else { 0.0 };
        let q = ease(kind, progress(clock, seconds) + k * blur * span);
        let off = (from.0 + (to.0 - from.0) * q, from.1 + (to.1 - from.1) * q);
        place(c, off, 1.0, 0.0)
    }))
}

/// 회전(FilmCraft `spin`): 클립 동안 회전량만큼 중앙 둘레로 돌린다(이징). 배율은 늘 같다.
fn spin(fx: &Fx, size: (u32, u32), clock: &Clock) -> Option<String> {
    if fx.value(0) == 0 && fx.value(4) == 1000 {
        return None;
    }
    let (amount, scale) = (f(fx, 0), f(fx, 4) / 100.0);
    let c = (
        fx.real(1) / 100.0 * f64::from(size.0),
        fx.real(2) / 100.0 * f64::from(size.1),
    );
    let kind = fx.value(3);
    Some(moving(clock, size, 1, |seconds, _| {
        let angle = amount * ease(kind, progress(clock, seconds));
        place(c, (0.0, 0.0), scale.max(1e-4), angle)
    }))
}

// ------------------------------------------------------------------ 파동 왜곡, 스트로브, 시간 포스터화

/// 파동 왜곡(FilmCraft `wave_warp`): 방향(0°가 위, 시계 방향)을 따라 사인 파동으로 그 수직 방향으로 민다. 파동은
/// 초당 속도만큼 방향 쪽으로 흐른다. 쌍선형이고 그림 밖은 투명하다. 속도가 0이면 프레임마다 같아 지도로 굽는다.
fn wave_warp(fx: &Fx, size: (u32, u32), clock: Option<&Clock>) -> Option<String> {
    let height = f(fx, 0);
    if height == 0.0 {
        return None;
    }
    let width = f(fx, 1).max(1.0);
    let dir = f(fx, 2).to_radians();
    let (ux, uy) = (dir.sin(), -dir.cos());
    let Some(clock) = clock else {
        let values: Vec<i32> = (0..3).map(|i| fx.value(i)).collect();
        return Some(super::geometry::remap("wave", values, size, |x, y| {
            let along = x * ux + y * uy;
            let off = height * (along / width * TAU).sin();
            Some((x - uy * off, y + ux * off))
        }));
    };
    // 여백 둘레(2픽셀, 투명)를 두른 그림의 픽셀 번호 X는 FilmCraft의 좌표 X − 1.5이고, 읽는 자리의 번호는 좌표 − 0.5 + 2다.
    // `geq`는 쌍선형으로 읽고 그림 밖은 가장자리(여백, 투명)다. 결과는 버림이라 0.5를 더해 반올림한다.
    let off = format!(
        "st(0,{height:e}*sin(((X-1.5)*({ux:e})+(Y-1.5)*({uy:e}))/{width:e}*2*PI-{}*{:e}*2*PI))",
        clock.seconds_expr("N"),
        f(fx, 3)
    );
    let read = |plane: &str| format!("'{off};{plane}(X-({uy:e})*ld(0),Y+({ux:e})*ld(0))+0.5'");
    let (w, h) = (size.0 + 4, size.1 + 4);
    Some(format!(
        "pad={w}:{h}:2:2:color=black@0,{},geq=r={}:g={}:b={}:a={},{},crop={}:{}:2:2",
        premultiply(),
        read("r"),
        read("g"),
        read("b"),
        read("alpha"),
        unpremultiply(),
        size.0,
        size.1
    ))
}

/// 스트로브 조명(FilmCraft `strobe`): 클립 시간이 주기 안에서 지속 시간보다 앞이면 그림을 스트로브 색과 원본을 섞은
/// 색(선형 빛)으로 바꾼다. 투명도는 그대로다.
fn strobe(fx: &Fx, clock: &Clock) -> Option<String> {
    let blend = fx.real(1) as f32 / 100.0;
    let duration = f(fx, 2);
    if duration <= 0.0 || blend >= 1.0 {
        return None;
    }
    let period = f64::from((fx.real(3) as f32).max(0.001));
    let dec = |v: f64| {
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    const LIN: &str = "if(lte(val/255,0.04045),val/255/12.92,pow((val/255+0.055)/1.055,2.4))";
    let channel = |c: f64| {
        let lc = dec(c / 255.0) as f32;
        let mix = format!("st(0,{:e}+({LIN}-{:e})*{:e})", lc, lc, f64::from(blend));
        format!("'{mix};255*if(lte(ld(0),0.0031308),ld(0)*12.92,1.055*pow(max(ld(0),0),1/2.4)-0.055)+0.5'")
    };
    let [r, g, b] = rgb(fx.value(0)).map(channel);
    // 클립 시간 % 주기 < 지속 시간(FilmCraft의 `%`처럼 0 쪽으로 자른 나머지).
    let enable = format!(
        "st(0,{});lt(ld(0)-{period:e}*trunc(ld(0)/{period:e}),{duration:e})",
        clock.seconds_expr("n")
    );
    Some(format!("lutrgb=r={r}:g={g}:b={b}:enable='{enable}'"))
}

/// 시간 포스터화(FilmCraft `posterize_time`): 클립 시간을 프레임 속도의 칸으로 내려(`⌊s·속도 + 10⁻⁶⌋/속도`) 그 시간의
/// 장을 보인다. 그 장(클립 시간 q의 장, `⌊q·시퀀스 레이트⌋`)만 남겨 칸이 시작하는 장으로 시각을 옮기고, 격자로 다시
/// 채운다(뒤 효과는 지금 시간으로 움직인다). 역방향은 원본 순서로 읽어 칸의 첫 장(클립 시간이 가장 늦은 장)을 보인다.
fn posterize_time(fx: &Fx, clock: &Clock) -> Option<String> {
    let r = f64::from((fx.real(0) as f32).max(0.01));
    let rate = clock.rate.as_f64();
    if r >= rate {
        return None;
    }
    let step = clock.fps.1 as f64 / clock.fps.0 as f64;
    let sign = if clock.reverse { '-' } else { '+' };
    let c = |n: &str| format!("({}{sign}{n})", clock.first);
    // 클립 시간 c(프레임)의 칸.
    let slot = |c: &str| format!("floor({c}*{}/{}+1e-6)", r, rate);
    let (keep, retime) = if clock.reverse {
        let keep = format!(
            "eq(n,0)+not(eq({},{}))",
            slot(&c("n")),
            slot(&format!("({}+1)", c("n")))
        );
        (keep, "PTS".to_string())
    } else {
        // 클립 시간 c 이상을 보이는 첫 칸 j, 그 칸이 보이는 장, 그 칸이 시작하는 장.
        let held = |c: &str| {
            format!(
                "st(0,{c});st(1,ceil((ld(0)-1e-9)*{r}/{rate}));st(2,floor(ld(1)*{rate}/{r}+1e-9));\
                 st(3,ceil((ld(1)-1e-6)*{rate}/{r}))"
            )
        };
        (
            format!("{};eq(n,0)+eq(ld(2),ld(0))", held(&c("n"))),
            format!("{};PTS+if(eq(ld(2),ld(0)),(ld(3)-ld(0))*{step:e}/TB,0)", held(&c("N"))),
        )
    };
    Some(format!("setpts='{retime}',select='{keep}',{}", clock.fps_filter()))
}

// ------------------------------------------------------------------ RGB 분할

/// 곱한 투명도의 그림을 사상 `m`(원본 → 결과)으로 옮긴다(쌍선형, 그림 밖은 투명, 투명도를 곱한 채로 둔다).
fn shifted(m: Affine, size: (u32, u32)) -> String {
    let (w, h) = (size.0 + 4, size.1 + 4);
    let corner = |x: u32, y: u32| {
        let (x, y) = (f64::from(x) - 1.5, f64::from(y) - 1.5);
        (m[0] * x + m[2] * y + m[4] + 1.5, m[1] * x + m[3] * y + m[5] + 1.5)
    };
    let points: Vec<String> = [corner(0, 0), corner(w, 0), corner(0, h), corner(w, h)]
        .iter()
        .enumerate()
        .map(|(i, (x, y))| format!("x{i}={}:y{i}={}", num(*x), num(*y)))
        .collect();
    format!(
        "pad={w}:{h}:2:2:color=black@0,perspective={}:sense=destination:interpolation=linear,crop={}:{}:2:2",
        points.join(":"),
        size.0,
        size.1
    )
}

/// RGB 분할(FilmCraft `rgb_split`): 빨강은 −오프셋, 파랑은 +오프셋 자리에서 읽고(쌍선형, 밖은 투명) 초록은 그대로,
/// 투명도는 셋 가운데 큰 것(곱한 투명도). 선형은 각도(0°가 오른쪽, 시계 방향) 쪽으로 수량만큼, 방사형은 중앙에서
/// 멀수록(화면 대각선의 반에서 수량) 벌어진다. 원본과 혼합은 네 채널을 섞는다.
fn rgb_split(fx: &Fx, size: (u32, u32)) -> Option<String> {
    let amt = fx.real(1) as f32;
    let blend = fx.real(5) / 100.0;
    if amt.abs() < 1e-3 || blend >= 1.0 {
        return None;
    }
    let (w, h) = (f64::from(size.0), f64::from(size.1));
    let (red, blue) = if fx.value(0) == 1 {
        let c = (fx.real(3) / 100.0 * w, fx.real(4) / 100.0 * h);
        let maxd = (w.hypot(h) / 2.0) as f32;
        let k = f64::from(amt / maxd);
        // 빨강은 c + (p − c)(1 − k)를, 파랑은 c + (p − c)(1 + k)를 읽는다.
        let red = 1.0 - k;
        let red = if red.abs() < 1e-6 { 1e-6 } else { red };
        (
            place(c, (0.0, 0.0), 1.0 / red, 0.0),
            place(c, (0.0, 0.0), 1.0 / (1.0 + k), 0.0),
        )
    } else {
        let angle = (fx.real(2) as f32).to_radians();
        let (ox, oy) = (f64::from(angle.cos() * amt), f64::from(angle.sin() * amt));
        ([1.0, 0.0, 0.0, 1.0, ox, oy], [1.0, 0.0, 0.0, 1.0, -ox, -oy])
    };
    let p = label();
    // 원본과 혼합: 나눈 그림을 위에, 원본을 아래에 (1 − 혼합)으로 섞는다(네 채널).
    let (copies, original, mixed) = if blend > 0.0 {
        (
            4,
            format!("[{p}o]"),
            format!("[{p}y];[{p}y][{p}o]blend=all_opacity={}", num(1.0 - blend)),
        )
    } else {
        (3, String::new(), String::new())
    };
    // gbrap의 blend 평면: c0 = G, c1 = B, c2 = R, c3 = A. 보통 섞기는 위 × 불투명도 + 아래 × (1 − 불투명도), 밝게는 큰 쪽.
    Some(format!(
        "{},split={copies}[{p}g][{p}r][{p}b]{original};[{p}r]{}[{p}r2];[{p}b]{}[{p}b2];\
         [{p}r2][{p}g]blend=c0_opacity=0:c1_opacity=0:c2_opacity=1:c3_mode=lighten[{p}x];\
         [{p}b2][{p}x]blend=c0_opacity=0:c1_opacity=1:c2_opacity=0:c3_mode=lighten{mixed},{}",
        premultiply(),
        shifted(red, size),
        shifted(blue, size),
        unpremultiply()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 30fps 클립의 클립 시간 30번째 장(원본 1초)부터 4장을 읽는 시계.
    fn clock(reverse: bool, hold: bool) -> Clock {
        Clock {
            fps: (30, 1),
            start: "1.000000000".into(),
            first: 30,
            reverse,
            hold,
            frames: 4,
            length: 60,
            rate: FrameRate::new(30, 1).unwrap(),
            stamp: None,
            clip: None,
            frame: (64, 36),
        }
    }

    fn chain(kind: FxKind, changes: &[(usize, i32)], clock: Option<&Clock>) -> Option<String> {
        let mut fx = Fx::new(kind);
        for (i, v) in changes {
            fx.values[*i] = *v;
        }
        video(&fx, (64, 36), clock)
    }

    /// 필터가 파일에서 읽는 표를 LUT 폴더에서 지운다.
    fn remove_tables(chain: &str) {
        for (at, _) in chain.match_indices("=fx-motion-") {
            let name = chain[at + 1..].split([':', ',']).next().unwrap();
            let _ = std::fs::remove_file(crate::hdr::lut_dir().join(name));
        }
    }

    #[test]
    fn neutral_values_do_nothing() {
        let c = clock(false, false);
        for (kind, changes) in [
            (FxKind::CameraShake, vec![(0, 0), (1, 0), (2, 0)]),
            (FxKind::Wiggle, vec![(1, 0)]),
            (FxKind::Grow, vec![(1, 1000)]),
            (FxKind::Shrink, vec![(0, 1000)]),
            (FxKind::Move, vec![(0, 0)]),
            (FxKind::Spin, vec![(0, 0)]),
            (FxKind::WaveWarp, vec![(0, 0)]),
            (FxKind::StrobeLight, vec![(2, 0)]),
            (FxKind::StrobeLight, vec![(1, 1000)]),
            // 시퀀스 프레임 레이트 이상이면 장마다 새 장이다.
            (FxKind::PosterizeTime, vec![(0, 3000)]),
            (FxKind::RgbSplit, vec![(1, 0)]),
            (FxKind::RgbSplit, vec![(5, 1000)]),
        ] {
            assert_eq!(chain(kind, &changes, Some(&c)), None, "{kind:?} {changes:?}");
        }
        // 시계가 없으면 클립 시간으로 움직이는 효과는 그리지 않는다(RGB 분할은 시간과 상관없다).
        assert_eq!(chain(FxKind::StrobeLight, &[], None), None);
        assert!(chain(FxKind::RgbSplit, &[], None).is_some());
    }

    #[test]
    fn the_clock_counts_clip_time_from_the_read() {
        let c = clock(false, false);
        assert_eq!(c.seconds(0), 1.0);
        assert_eq!(c.seconds(3), 1.1);
        assert_eq!(clock(true, false).seconds(3), 0.9);
        assert_eq!(c.seconds_expr("n"), "(30+n)*1/30");
        assert_eq!(clock(true, false).seconds_expr("N"), "(30-N)*1/30");
        assert_eq!(
            c.grid(),
            "tpad=stop=-1:stop_mode=clone,fps=fps=30/1:start_time=1.000000000:round=near"
        );
        // 프레임 고정은 첫 장을 되풀이한다.
        assert!(
            clock(false, true)
                .grid()
                .ends_with(",trim=end_frame=1,tpad=stop=-1:stop_mode=clone")
        );
        // 스트로브는 장 번호로 클립 시간을 잰다.
        let strobe = chain(FxKind::StrobeLight, &[], Some(&c)).unwrap();
        assert!(strobe.contains(":enable='st(0,(30+n)*1/30);lt(ld(0)-"), "{strobe}");
    }

    #[test]
    fn tables_choose_the_value_of_each_frame_with_balanced_ifs() {
        let values: Vec<String> = ["1", "2", "3", "4", "5"].map(String::from).to_vec();
        assert_eq!(
            table(&values),
            "if(lt(in,3),if(lt(in,2),1,2),if(lt(in,4),3,if(lt(in,5),4,5)))"
        );
        assert_eq!(table(&["7".to_string(), "7".to_string()]), "7");
        // 값이 하나뿐이면 표가 아니라 숫자다(파일을 쓰지 않는다).
        assert_eq!(corner_option("x0", &["1.500".to_string()]), "x0=1.500");
    }

    #[test]
    fn noise_is_zero_on_the_lattice_and_smooth_between() {
        assert_eq!(noise3(0.0, 0.0, 0.0, 0), 0.0);
        assert_eq!(noise3(3.0, -2.0, 5.0, 9), 0.0);
        let (a, b) = (noise1(1.0, 2, 7), noise1(1.0 + 1e-4, 2, 7));
        assert!((a - b).abs() < 1e-3 && a.abs() <= 1.0);
    }

    #[test]
    fn reads_shrunk_below_half_use_filmcrafts_mip_when_the_level_holds() {
        // 배율 25 %로만 줄이면 원본을 먼저 넷으로 줄인다. 읽는 동안 단계가 바뀌면 줄이지 않는다.
        let c = clock(false, false);
        let small = chain(FxKind::Spin, &[(0, 0), (4, 250)], Some(&c)).unwrap();
        assert!(small.contains("scale=16:9:flags=area"), "{small}");
        let c = Clock {
            frames: 60,
            first: 0,
            ..c
        };
        let mixed = chain(FxKind::Grow, &[(0, 1000), (1, 100)], Some(&c)).unwrap();
        assert!(
            !mixed.contains("flags=area") && mixed.contains("/x0=fx-motion-"),
            "{mixed}"
        );
        remove_tables(&mixed);
    }
}
