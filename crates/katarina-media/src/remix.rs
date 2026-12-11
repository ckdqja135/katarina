//! 클립 ▸ 리믹스의 분석과 계획(FilmCraft `crates/audio-dsp/src/remix.rs`): 음악을 비슷하게 들리는 박자 경계에서 잘라
//! 이어 목표 길이로 바꾼다.
//!
//! ```text
//!  모노 ─► STFT(≈46ms 핸 창, ¼ 홉) ─► 로그 크기 스펙트럼 플럭스 = 어택 곡선
//!       ─► 템포: 곡선의 자기상관, 50–200 BPM, 120 BPM 중심의 로그 가우스 가중
//!       ─► 박자: 동적 계획법(어택 세기 + 박자 간격이 주기에서 벗어난 만큼의 벌점), 가장 센 끝에서 되짚기
//!       ─► 박자마다 크로마 12개와 멜 켑스트럼 12개(멜 26밴드, DCT-II, c0 뺌)
//!       ─► 박자끼리 닮음 S(i, j) = 0.6·cos(크로마) + 0.4·(1 + cos(정규화한 켑스트럼)) / 2
//!  계획: 출력 = 조각₀ ⧺ 조각₁ ⧺ …; 이음매는 박자 경계 b_i에서 원본을 떠나 다른 박자 경계 b_j로 가며, 앞뒤
//!        `CONTEXT`박자의 닮음 평균이 가장 큰 곳을 고른다.
//!  재생: 이음매마다 20ms 등전력 크로스페이드(오디오 그래프).
//! ```
//!
//! | 값 | 범위 | 기본 | 뜻 |
//! |---|---|---|---|
//! | 세그먼트 | 0 … 100 | 50 | 이음매 수: 0–33 → 1, 34–67 → 2, 68–100 → 3(길게 늘이면 더) |
//! | 변형 | 0 … 100 | 50 | 고르게 나눈 자리에서 이음매가 더 잘 맞는 곳을 찾아 옮겨 가는 거리: ±(1 + 7·v/100)박자 |
//!
//! 첫 조각은 원본의 처음에서, 마지막 조각은 원본의 끝에서 끝난다(인트로와 아웃트로를 남긴다). 박자 격자가 허락하면
//! 계획 길이는 목표에서 반 박자 안, 언제나 한 박자 안이다. 같은 소리·목표·값이면 늘 같은 계획이다. 위치는 분석한
//! 신호의 샘플이다.

use std::sync::atomic::AtomicBool;

use katarina_core::{FrameRate, MediaAsset, RemixPiece, RenderPlan, SeqFrame, Tick, sample_tick, tick_samples};
use katarina_i18n::t;

use crate::FfmpegTools;

/// 이음매 앞뒤로 닮음을 보는 박자 수.
pub const CONTEXT: usize = 4;
/// 가장 짧은 조각(박자).
pub const MIN_PIECE_BEATS: usize = 4;
/// 이음매의 크로스페이드(초).
pub const XFADE_S: f64 = 0.02;
/// 분석하는 가장 긴 소리(초).
pub const MAX_ANALYSIS_SECONDS: u64 = 10 * 60;
/// 닮음 표의 가장 큰 칸 수.
const MAX_SIMILARITY_CELLS: usize = 4_000_000;
/// 분석하는 가장 높은 샘플 레이트.
pub const MAX_ANALYSIS_SAMPLE_RATE: u32 = 384_000;
/// 계획의 가장 많은 이음매.
const MAX_PLAN_JOINTS: usize = 1024;
/// 박자가 없다고 보는 자기상관의 크기(주기에서, 0 지연에 견준 값).
const MIN_PULSE: f64 = 0.1;
/// 켑스트럼의 멜 밴드 수.
const BANDS: usize = 26;

/// 출력의 한 조각: 원본의 `src`부터 `len`샘플.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Piece {
    pub src: i64,
    pub len: i64,
}

/// 리믹스: 조각들을 차례로 잇고 이음매마다 `xfade`샘플 크로스페이드한다.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    pub pieces: Vec<Piece>,
    pub xfade: i64,
}

impl Plan {
    /// 원본을 그대로 재생하는 계획.
    pub fn identity(len: i64, xfade: i64) -> Plan {
        Plan {
            pieces: vec![Piece { src: 0, len }],
            xfade,
        }
    }

    /// 출력 길이(샘플).
    pub fn len(&self) -> i64 {
        self.pieces.iter().map(|p| p.len).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// 이음매마다 (나가는 조각이 끝나는 원본 위치, 들어오는 조각이 시작하는 원본 위치).
    pub fn cuts(&self) -> Vec<(i64, i64)> {
        self.pieces
            .windows(2)
            .map(|w| (w[0].src + w[0].len, w[1].src))
            .collect()
    }
}

/// 리믹스 값(세그먼트·변형, 0 … 100).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Params {
    pub segments: u8,
    pub variations: u8,
}

impl Default for Params {
    fn default() -> Self {
        Params {
            segments: 50,
            variations: 50,
        }
    }
}

/// 계획에 필요한 음악의 분석.
#[derive(Clone, Debug, PartialEq)]
pub struct Analysis {
    pub sample_rate: u32,
    /// 원본 길이(샘플).
    pub len: i64,
    /// 박자 위치(샘플, 오름차순).
    pub beats: Vec<i64>,
    /// 박자 주기(샘플).
    pub period: f64,
    pub bpm: f64,
    /// 박자끼리의 닮음(`beats.len()²`, 행 우선). 박자 `i`는 `[beats[i], beats[i + 1])`(마지막은 끝까지).
    sim: Vec<f32>,
}

impl Analysis {
    fn sim(&self, i: usize, j: usize) -> f32 {
        self.sim[i * self.beats.len() + j]
    }

    /// 박자 경계 `i`에서 떠나 `j`로 가는 이음매가 맞는 정도: `i`·`j` 뒤의 박자들과 앞의 박자들이 `CONTEXT`박자
    /// 동안 닮은 평균(0 … 1).
    fn jump_score(&self, i: usize, j: usize) -> f32 {
        let m = self.beats.len();
        let (mut sum, mut n) = (0f32, 0f32);
        for k in 0..CONTEXT {
            if i + k < m && j + k < m {
                sum += self.sim(i + k, j + k);
                n += 1.0;
            }
            if i > k && j > k {
                sum += self.sim(i - 1 - k, j - 1 - k);
                n += 1.0;
            }
        }
        if n > 0.0 { sum / n } else { 0.0 }
    }
}

/// 리믹스할 수 없는 까닭.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RemixError {
    InvalidSampleRate,
    TooLong,
    TooComplex,
    NoBeat,
    TooShort,
    TargetTooShort,
}

impl std::fmt::Display for RemixError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            RemixError::InvalidSampleRate => t!("리믹스할 수 없는 샘플 레이트입니다."),
            RemixError::TooLong => t!("음악이 너무 길어 리믹스할 수 없습니다(10분까지)."),
            RemixError::TooComplex => t!("박자가 너무 많아 리믹스할 수 없습니다."),
            RemixError::NoBeat => t!("소리에서 박자를 찾지 못했습니다."),
            RemixError::TooShort => t!("음악이 너무 짧아 리믹스할 수 없습니다."),
            RemixError::TargetTooShort => t!("목표 길이가 이 음악에는 너무 짧습니다."),
        })
    }
}

fn hann(n: usize) -> Vec<f32> {
    (0..n)
        .map(|i| (0.5 - 0.5 * (std::f64::consts::TAU * i as f64 / n as f64).cos()) as f32)
        .collect()
}

/// `x`의 크기 스펙트럼들(창 `n`, 홉 `hop`, 창은 `t·hop`에서 시작).
fn stft_mag(x: &[f32], n: usize, hop: usize) -> Vec<Vec<f32>> {
    let window = hann(n);
    let frames = if x.len() >= n { (x.len() - n) / hop + 1 } else { 1 };
    let (mut re, mut im) = (vec![0f32; n], vec![0f32; n]);
    let mut out = Vec::with_capacity(frames);
    for t in 0..frames {
        let start = t * hop;
        for i in 0..n {
            re[i] = x.get(start + i).copied().unwrap_or(0.0) * window[i];
            im[i] = 0.0;
        }
        crate::sync::fft(&mut re, &mut im, false);
        out.push((0..n / 2 + 1).map(|k| (re[k] * re[k] + im[k] * im[k]).sqrt()).collect());
    }
    out
}

/// 어택 곡선의 창: 46ms에 가장 가까운 2의 거듭제곱(22.05kHz에서 1024, 44.1·48kHz에서 2048).
fn onset_frame(sr: u32) -> usize {
    let n = (f64::from(sr.min(MAX_ANALYSIS_SAMPLE_RATE)) * 0.046).max(256.0);
    1usize << n.log2().round() as u32
}

/// 홉마다의 어택 세기: 반파 정류한 로그 크기 스펙트럼 플럭스(표준 편차 1로). (곡선, 창, 홉).
fn onset_envelope(x: &[f32], sr: u32) -> (Vec<f32>, usize, usize) {
    let n = onset_frame(sr);
    let hop = n / 4;
    let logs: Vec<Vec<f32>> = stft_mag(x, n, hop)
        .iter()
        .map(|m| m.iter().map(|v| (1.0 + 1000.0 * v).ln()).collect())
        .collect();
    let mut env = vec![0f32; logs.len()];
    for t in 1..logs.len() {
        env[t] = logs[t].iter().zip(&logs[t - 1]).map(|(a, b)| (a - b).max(0.0)).sum();
    }
    let count = env.len().max(1) as f32;
    let mean = env.iter().sum::<f32>() / count;
    let sd = (env.iter().map(|v| (v - mean) * (v - mean)).sum::<f32>() / count).sqrt();
    if sd > 0.0 {
        env.iter_mut().for_each(|v| *v /= sd);
    }
    (env, n, hop)
}

/// 박자 주기(곡선의 칸): 자기상관에서 50–200 BPM, 120 BPM 중심 가중.
fn tempo(env: &[f32], frame_rate: f64) -> Option<f64> {
    let mean = env.iter().sum::<f32>() / env.len().max(1) as f32;
    let e: Vec<f32> = env.iter().map(|v| v - mean).collect();
    let lo = (frame_rate * 60.0 / 200.0).floor().max(2.0) as usize;
    let hi = ((frame_rate * 60.0 / 50.0).ceil() as usize).min(e.len() / 2);
    if hi <= lo + 2 {
        return None;
    }
    let ac = |lag: usize| -> f64 {
        e.iter()
            .zip(&e[lag..])
            .map(|(a, b)| f64::from(*a) * f64::from(*b))
            .sum::<f64>()
            / (e.len() - lag) as f64
    };
    let raw: Vec<f64> = (lo - 1..=hi + 1).map(ac).collect();
    let (mut best, mut at) = (f64::MIN, 0usize);
    for (k, value) in raw.iter().enumerate().take(raw.len() - 1).skip(1) {
        let bpm = 60.0 * frame_rate / (lo - 1 + k) as f64;
        let weighted = value * (-0.5 * (bpm / 120.0).log2().powi(2)).exp();
        if weighted > best {
            best = weighted;
            at = k;
        }
    }
    if best <= 0.0 || raw[at] <= MIN_PULSE * ac(0) {
        return None;
    }
    // 포물선으로 다듬는다.
    let (a, b, c) = (raw[at - 1], raw[at], raw[at + 1]);
    let den = a - 2.0 * b + c;
    let d = if den < 0.0 {
        (0.5 * (a - c) / den).clamp(-0.5, 0.5)
    } else {
        0.0
    };
    Some((lo - 1 + at) as f64 + d)
}

/// 동적 계획법 박자 추적: 박자가 있는 곡선의 칸들.
fn track_beats(env: &[f32], period: f64) -> Vec<usize> {
    let n = env.len();
    let mut score = vec![0f64; n];
    let mut back = vec![usize::MAX; n];
    let lo = (period * 0.5).round().max(1.0) as usize;
    let hi = (period * 2.0).round() as usize;
    for t in 0..n {
        let (mut best, mut arg) = (0.0f64, usize::MAX);
        if t >= lo {
            let first = t.saturating_sub(hi);
            for (prev, earlier) in score.iter().enumerate().take(t - lo + 1).skip(first) {
                let r = ((t - prev) as f64 / period).ln();
                let v = earlier - 100.0 * r * r;
                if arg == usize::MAX || v > best {
                    best = v;
                    arg = prev;
                }
            }
        }
        score[t] = f64::from(env[t]) + if arg == usize::MAX { 0.0 } else { best.max(0.0) };
        back[t] = if arg != usize::MAX && best > 0.0 {
            arg
        } else {
            usize::MAX
        };
    }
    // 마지막 한 주기 안에서 가장 센 끝.
    let tail = n.saturating_sub(period.ceil() as usize + 1);
    let mut t = (tail..n)
        .max_by(|&a, &b| score[a].total_cmp(&score[b]).then(b.cmp(&a)))
        .unwrap_or(0);
    let mut beats = vec![t];
    while back[t] != usize::MAX {
        t = back[t];
        beats.push(t);
    }
    beats.reverse();
    beats
}

fn hz_to_mel(f: f64) -> f64 {
    2595.0 * (1.0 + f / 700.0).log10()
}

fn mel_to_hz(m: f64) -> f64 {
    700.0 * (10f64.powf(m / 2595.0) - 1.0)
}

/// 삼각 멜 필터(26밴드, 30Hz … min(8kHz, 나이퀴스트)): 밴드마다 덮는 칸과 가중치.
fn mel_weights(sr: u32, n: usize) -> Vec<Vec<(usize, f64)>> {
    let hz = |k: usize| k as f64 * f64::from(sr) / n as f64;
    let top = (f64::from(sr) / 2.0).min(8000.0);
    let (m0, m1) = (hz_to_mel(30.0), hz_to_mel(top));
    let edges: Vec<f64> = (0..BANDS + 2)
        .map(|i| mel_to_hz(m0 + (m1 - m0) * i as f64 / (BANDS + 1) as f64))
        .collect();
    (0..BANDS)
        .map(|b| {
            let (l, c, r) = (edges[b], edges[b + 1], edges[b + 2]);
            (0..n / 2 + 1)
                .filter_map(|k| {
                    let f = hz(k);
                    if f > l && f < c {
                        Some((k, (f - l) / (c - l)))
                    } else if f >= c && f < r {
                        Some((k, (r - f) / (r - c)))
                    } else {
                        None
                    }
                })
                .collect()
        })
        .collect()
}

/// 박자마다의 크로마(12)와 켑스트럼(12), 어택 곡선보다 두 배 큰 창으로.
fn beat_features(x: &[f32], sr: u32, beats: &[i64]) -> (Vec<[f32; 12]>, Vec<[f32; 12]>) {
    let n = (onset_frame(sr) * 2).max(1024);
    let hop = n / 2;
    let mags = stft_mag(x, n, hop);
    let hz = |k: usize| k as f64 * f64::from(sr) / n as f64;
    let pitch: Vec<Option<usize>> = (0..n / 2 + 1)
        .map(|k| {
            let f = hz(k);
            (55.0..=5000.0)
                .contains(&f)
                .then(|| ((12.0 * (f / 440.0).log2()).round() as i64 + 9).rem_euclid(12) as usize)
        })
        .collect();
    let mel = mel_weights(sr, n);
    let mut chroma = vec![[0f32; 12]; beats.len()];
    let mut cep = vec![[0f32; 12]; beats.len()];
    let mut counts = vec![0f32; beats.len()];
    let end = x.len() as i64;
    let mut beat = 0;
    for (t, m) in mags.iter().enumerate() {
        let centre = (t * hop + n / 2) as i64;
        while beat + 1 < beats.len() && centre >= beats[beat + 1] {
            beat += 1;
        }
        if centre < beats[beat] || centre >= end {
            continue;
        }
        for (k, v) in m.iter().enumerate() {
            if let Some(p) = pitch[k] {
                chroma[beat][p] += v * v;
            }
        }
        let logs: Vec<f64> = mel
            .iter()
            .map(|weights| {
                let e: f64 = weights
                    .iter()
                    .map(|&(k, w)| w * f64::from(m[k]) * f64::from(m[k]))
                    .sum();
                (e + 1e-10).ln()
            })
            .collect();
        for (q, c) in cep[beat].iter_mut().enumerate() {
            let q = (q + 1) as f64;
            *c += logs
                .iter()
                .enumerate()
                .map(|(b, v)| v * (std::f64::consts::PI * q * (b as f64 + 0.5) / BANDS as f64).cos())
                .sum::<f64>() as f32;
        }
        counts[beat] += 1.0;
    }
    for ((c, q), count) in chroma.iter_mut().zip(&mut cep).zip(counts) {
        if count > 0.0 {
            q.iter_mut().for_each(|v| *v /= count);
        }
        let norm = c.iter().map(|v| v * v).sum::<f32>().sqrt();
        if norm > 0.0 {
            c.iter_mut().for_each(|v| *v /= norm);
        }
    }
    // 켑스트럼은 박자들에 걸쳐 표준화한다.
    let m = cep.len().max(1) as f32;
    for k in 0..12 {
        let mean = cep.iter().map(|c| c[k]).sum::<f32>() / m;
        let sd = (cep.iter().map(|c| (c[k] - mean).powi(2)).sum::<f32>() / m)
            .sqrt()
            .max(1e-6);
        cep.iter_mut().for_each(|c| c[k] = (c[k] - mean) / sd);
    }
    (chroma, cep)
}

fn norm(a: &[f32; 12]) -> f32 {
    a.iter().map(|v| v * v).sum::<f32>().sqrt()
}

fn cosine(a: &[f32; 12], na: f32, b: &[f32; 12], nb: f32) -> f32 {
    let dot: f32 = a.iter().zip(b).map(|(x, y)| x * y).sum();
    if na > 0.0 && nb > 0.0 { dot / (na * nb) } else { 0.0 }
}

/// 박자가 어택보다 앞서는 샘플 수(크로스페이드의 반): 이음매의 페이드가 박자의 어택 전에 끝난다.
fn beat_lead(sample_rate: u32) -> i64 {
    (XFADE_S * 0.5 * f64::from(sample_rate)).round() as i64
}

fn local_max(env: &[f32], t: usize, r: usize) -> f32 {
    env[t.saturating_sub(r)..(t + r + 1).min(env.len())]
        .iter()
        .copied()
        .fold(0.0, f32::max)
}

/// 소리(채널들을 모노로 더한다)를 분석한다.
pub fn analyze(channels: &[&[f32]], sample_rate: u32) -> Result<Analysis, RemixError> {
    if sample_rate == 0 || sample_rate > MAX_ANALYSIS_SAMPLE_RATE {
        return Err(RemixError::InvalidSampleRate);
    }
    let len = channels.iter().map(|c| c.len()).max().unwrap_or(0);
    if len as u64 > u64::from(sample_rate) * MAX_ANALYSIS_SECONDS {
        return Err(RemixError::TooLong);
    }
    let k = 1.0 / channels.len().max(1) as f32;
    let mono: Vec<f32> = (0..len)
        .map(|i| channels.iter().map(|c| c.get(i).copied().unwrap_or(0.0)).sum::<f32>() * k)
        .collect();
    let (env, n, hop) = onset_envelope(&mono, sample_rate);
    let period = tempo(&env, f64::from(sample_rate) / hop as f64).ok_or(RemixError::NoBeat)?;
    let mut frames = track_beats(&env, period);
    // 음악 앞뒤의 약한 박자(무음)는 박자가 아니다.
    let mut strengths: Vec<f32> = frames.iter().map(|&t| local_max(&env, t, 2)).collect();
    strengths.sort_by(f32::total_cmp);
    let median = strengths.get(strengths.len() / 2).copied().unwrap_or(0.0);
    while frames.first().is_some_and(|&t| local_max(&env, t, 2) < 0.3 * median) {
        frames.remove(0);
    }
    while frames.last().is_some_and(|&t| local_max(&env, t, 2) < 0.3 * median) {
        frames.pop();
    }
    // 격자에서 벗어난 가장자리 박자도 뺀다.
    let off_grid = |a: usize, b: usize| ((b - a) as f64 / period - 1.0).abs() > 0.05;
    while frames.len() > 2 && off_grid(frames[frames.len() - 2], frames[frames.len() - 1]) {
        frames.pop();
    }
    while frames.len() > 2 && off_grid(frames[0], frames[1]) {
        frames.remove(0);
    }
    // 칸 t의 플럭스는 어택이 새 창에 들어오자마자(t·hop + n − ¾·hop쯤) 솟는다. 이음매는 그보다 크로스페이드의
    // 반만큼 앞에 둔다.
    let mut beats: Vec<i64> = frames
        .iter()
        .map(|&t| (t * hop + n) as i64 - 3 * hop as i64 / 4 - beat_lead(sample_rate))
        .filter(|&b| b > 0 && b < len as i64)
        .collect();
    beats.dedup();
    if beats.len() < 2 * MIN_PIECE_BEATS + 2 {
        return Err(if beats.len() < 4 {
            RemixError::NoBeat
        } else {
            RemixError::TooShort
        });
    }
    let m = beats.len();
    let cells = m
        .checked_mul(m)
        .filter(|&c| c <= MAX_SIMILARITY_CELLS)
        .ok_or(RemixError::TooComplex)?;
    let (chroma, cep) = beat_features(&mono, sample_rate, &beats);
    let chroma_norm: Vec<f32> = chroma.iter().map(norm).collect();
    let cep_norm: Vec<f32> = cep.iter().map(norm).collect();
    let mut sim = vec![0f32; cells];
    for i in 0..m {
        for j in i..m {
            let s = 0.6 * cosine(&chroma[i], chroma_norm[i], &chroma[j], chroma_norm[j])
                + 0.4 * (1.0 + cosine(&cep[i], cep_norm[i], &cep[j], cep_norm[j])) * 0.5;
            sim[i * m + j] = s;
            sim[j * m + i] = s;
        }
    }
    let period = period * hop as f64;
    Ok(Analysis {
        sample_rate,
        len: len as i64,
        beats,
        period,
        bpm: 60.0 * f64::from(sample_rate) / period,
        sim,
    })
}

/// 세그먼트 값이 바라는 이음매 수.
fn joints_for(segments: u8) -> usize {
    1 + usize::from(segments.min(100)) / 34
}

/// 분석한 음악을 `target`샘플로 리믹스하는 계획.
pub fn plan(a: &Analysis, target: i64, params: Params) -> Result<Plan, RemixError> {
    let xfade = (XFADE_S * f64::from(a.sample_rate)).round() as i64;
    let (len, b) = (a.len, &a.beats);
    let m = b.len();
    if m < 2 || !a.period.is_finite() || a.period <= 0.0 {
        return Err(RemixError::TooShort);
    }
    let half = (a.period / 2.0) as i64;
    if (target - len).abs() <= half {
        return Ok(Plan::identity(len, xfade));
    }
    let min_piece = (MIN_PIECE_BEATS as f64 * a.period) as i64;
    if target < 2 * min_piece {
        return Err(RemixError::TargetTooShort);
    }
    let window = 1 + (7.0 * f64::from(params.variations.min(100)) / 100.0).round() as usize;
    let mut k = joints_for(params.segments).min(((target - len).abs() as f64 / a.period).round().max(1.0) as usize);
    // 조각이 가장 짧은 것보다 짧아지지 않게.
    while k > 1 && target / (k as i64 + 1) < min_piece {
        k -= 1;
    }
    // 뒤로 가는 이음매 하나는 인트로와 아웃트로 사이의 음악만큼만 되풀이할 수 있다.
    if target > len {
        let max_span = (len - 2 * min_piece).max(a.period as i64);
        while k < MAX_PLAN_JOINTS
            && ((target - len) as f64 / k as f64) > max_span as f64 * 0.9
            && target / (k as i64 + 2) >= min_piece
        {
            k += 1;
        }
    }
    let nearest = |x: i64| -> usize { b.partition_point(|&v| v < x).min(m - 1) };
    let closest = |x: i64| -> usize {
        let i = nearest(x);
        if i > 0 && (x - b[i - 1]).abs() <= (b[i] - x).abs() {
            i - 1
        } else {
            i
        }
    };
    let mut pieces = Vec::new();
    let (mut src, mut out) = (0i64, 0i64);
    for joint in 0..k {
        let left = (k - joint) as i64;
        let out_left = target - out;
        let piece = out_left / (left + 1);
        let span = (len - src - out_left) / left;
        let ni = closest(src + piece);
        let last = joint + 1 == k;
        let mut best: Option<(f32, i64, usize, usize)> = None;
        for i in ni.saturating_sub(window)..=(ni + window).min(m - 1) {
            if b[i] - src < min_piece {
                continue;
            }
            let nj = closest(b[i] + span);
            for j in nj.saturating_sub(window)..=(nj + window).min(m - 1) {
                if j == i || len - b[j] < min_piece || (b[j] > b[i]) != (target < len) {
                    continue;
                }
                let new_out = out + (b[i] - src);
                let rest = len - b[j];
                let err = (target - new_out) - rest;
                if last {
                    if err.abs() > half.max(1) * 2 {
                        continue;
                    }
                } else {
                    let remaining = target - new_out;
                    if remaining < left * min_piece {
                        continue;
                    }
                    // 남은 이음매들도 한 박자 넘게 건너뛰거나 되풀이해야 한다.
                    let r = rest - remaining;
                    if r.signum() != (len - target).signum() || (r.abs() as f64) < (left - 1) as f64 * a.period * 0.75 {
                        continue;
                    }
                }
                let score = a.jump_score(i, j);
                // 마지막 이음매는 목표에 가장 가깝게, 그다음 닮음으로.
                let miss = if last { err.abs() / half.max(1) } else { 0 };
                let better = best.is_none_or(|(s, e, bi, bj)| {
                    let order = miss.cmp(&e);
                    order.is_lt() || (order.is_eq() && (score > s || (score == s && (i, j) < (bi, bj))))
                });
                if better {
                    best = Some((score, miss, i, j));
                }
            }
        }
        let (_, _, i, j) = best.ok_or(RemixError::TargetTooShort)?;
        pieces.push(Piece { src, len: b[i] - src });
        out += b[i] - src;
        src = b[j];
    }
    pieces.push(Piece { src, len: len - src });
    Ok(Plan { pieces, xfade })
}

/// 클립을 분석하는 샘플 레이트: 박자와 화음을 찾기에 넉넉하고 48kHz보다 두 배 빠르다.
pub const ANALYSIS_RATE: u32 = 22_050;

/// 원본 `asset`(파일 시각)의 `[from, from + span)` 소리를 [`ANALYSIS_RATE`]Hz 스테레오로 읽어 분석한다(클립 ▸
/// 리믹스). `rate`는 영상이 없는 원본을 세는 프레임 격자다. `cancel`이 켜지면 읽기를 멈추고 `Err`.
pub fn analyze_source(
    tools: &FfmpegTools,
    asset: &MediaAsset,
    (from, span): (Tick, Tick),
    rate: FrameRate,
    cancel: &AtomicBool,
) -> Result<Analysis, String> {
    let len = tick_samples(span, ANALYSIS_RATE).max(0);
    if len as u64 > u64::from(ANALYSIS_RATE) * MAX_ANALYSIS_SECONDS {
        return Err(RemixError::TooLong.to_string());
    }
    // 하위 클립도 파일 전체의 격자로 센다(클립의 원본 시각은 파일 시각이다).
    let whole = MediaAsset {
        subclip: None,
        ..asset.clone()
    };
    let mut plan = RenderPlan::source(&whole, rate);
    plan.sample_rate = ANALYSIS_RATE;
    let grid = plan.output.frame_rate;
    let first = grid.tick_to_frame(from);
    let plan = plan.slice(SeqFrame(first), SeqFrame(grid.tick_to_frame(Tick(from.0 + span.0)) + 1));
    let skip = tick_samples(from, ANALYSIS_RATE) - grid.sample_at_frame(first, ANALYSIS_RATE);
    let (mut left, mut right) = (Vec::with_capacity(len as usize), Vec::with_capacity(len as usize));
    let mut at = 0i64;
    crate::decode::read_audio(tools, &plan, cancel, |samples| {
        for pair in samples.as_chunks::<2>().0 {
            if (skip..skip + len).contains(&at) {
                left.push(pair[0]);
                right.push(pair[1]);
            }
            at += 1;
        }
    })?;
    left.resize(len as usize, 0.0);
    right.resize(len as usize, 0.0);
    analyze(&[&left, &right], ANALYSIS_RATE).map_err(|e| e.to_string())
}

/// 분석한 음악(원본 시각 `anchor`부터 `original`프레임)을 `target` 길이로 리믹스한 클립의 리믹스.
pub fn remix_to(
    a: &Analysis,
    target: Tick,
    params: Params,
    anchor: Tick,
    original: i64,
) -> Result<katarina_core::Remix, RemixError> {
    let rate = a.sample_rate;
    let plan = plan(a, tick_samples(target, rate), params)?;
    Ok(katarina_core::Remix {
        target,
        segments: params.segments.min(100),
        variations: params.variations.min(100),
        original,
        anchor,
        xfade: sample_tick(plan.xfade, rate),
        pieces: plan
            .pieces
            .iter()
            .map(|p| RemixPiece {
                src: Tick(anchor.0 + sample_tick(p.src, rate).0),
                len: sample_tick(p.len, rate),
            })
            .collect(),
    })
}

/// 테스트용 음악: 박자마다 드럼, 박자마다 베이스, 마디마다 화음(네 마디 진행 A·A·B·A·B·A). 스테레오와 박자 위치.
#[doc(hidden)]
pub fn test_music(sr: u32, bpm: f64, bars: usize, seed: u32) -> (Vec<Vec<f32>>, Vec<i64>) {
    let beat = f64::from(sr) * 60.0 / bpm;
    let n = (bars as f64 * 4.0 * beat).round() as usize;
    let mut l = vec![0f32; n];
    let mut rng = seed.wrapping_mul(747_796_405).wrapping_add(2_891_336_453);
    let mut noise = move || {
        rng = rng.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (rng >> 8) as f32 / (1u32 << 24) as f32 * 2.0 - 1.0
    };
    let a_section = [3, 0, 8, 10];
    let b_section = [5, 10, 7, 0];
    let form = [a_section, a_section, b_section, a_section, b_section, a_section];
    let tau = std::f64::consts::TAU;
    let mut beats = Vec::new();
    for bar in 0..bars {
        let root: i32 = form[(bar / 4) % form.len()][bar % 4];
        let third = if matches!(root, 0 | 5 | 7) { 3 } else { 4 };
        let notes = [root, root + third, root + 7];
        let b0 = (bar as f64 * 4.0 * beat).round() as usize;
        let b1 = ((bar + 1) as f64 * 4.0 * beat).round() as usize;
        for (i, s) in l.iter_mut().enumerate().take(b1.min(n)).skip(b0) {
            let t = (i - b0) as f64 / f64::from(sr);
            let env = (1.0 - (-t * 30.0).exp()) * 0.9f64.powf(t);
            let v: f64 = notes
                .iter()
                .map(|&note| {
                    let f = 220.0 * 2f64.powf(f64::from(note) / 12.0);
                    let x = tau * f * i as f64 / f64::from(sr);
                    x.sin() + 0.3 * (2.0 * x).sin()
                })
                .sum();
            *s += (0.06 * env * v) as f32;
        }
        for q in 0..4 {
            let start = ((bar * 4 + q) as f64 * beat).round() as usize;
            beats.push(start as i64);
            let bass =
                110.0 * 2f64.powf(f64::from(root) / 12.0) / if q % 2 == 0 { 1.0 } else { 2f64.powf(-7.0 / 12.0) };
            for k in 0..((beat * 0.9) as usize).min(n.saturating_sub(start)) {
                let t = k as f64 / f64::from(sr);
                let i = start + k;
                if q % 2 == 0 {
                    let f = 50.0 + 90.0 * (-t * 25.0).exp();
                    l[i] += (0.8 * (-t * 9.0).exp() * (tau * f * t).sin()) as f32;
                } else if t < 0.2 {
                    l[i] += 0.35 * (-t as f32 * 22.0).exp() * noise();
                }
                l[i] += (0.15 * (-t * 3.0).exp() * (tau * bass * t).sin()) as f32;
            }
            for h in 0..2 {
                let hs = start + (h as f64 * beat / 2.0) as usize;
                for k in 0..(sr as usize / 25).min(n.saturating_sub(hs)) {
                    let t = k as f32 / sr as f32;
                    l[hs + k] += 0.08 * (-t * 120.0).exp() * noise();
                }
            }
        }
    }
    let r = l.clone();
    (vec![l, r], beats)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: u32 = 22_050;

    fn music(bpm: f64, bars: usize) -> Analysis {
        let (m, _) = test_music(SR, bpm, bars, 7);
        let refs: Vec<&[f32]> = m.iter().map(Vec::as_slice).collect();
        analyze(&refs, SR).expect("analysis")
    }

    #[test]
    fn finds_tempo_and_beats() {
        for (bpm, sr) in [(100.0, SR), (128.0, SR), (120.0, 48_000)] {
            let (m, truth) = test_music(sr, bpm, 16, 7);
            let refs: Vec<&[f32]> = m.iter().map(Vec::as_slice).collect();
            let a = analyze(&refs, sr).unwrap();
            assert!((a.bpm - bpm).abs() < 1.0, "bpm {} vs {bpm}", a.bpm);
            // 찾은 박자(앞선 만큼 더한)는 모두 참 박자에서 10ms 안이다.
            let tol = (0.010 * f64::from(sr)) as i64;
            for beat in a.beats.iter().map(|b| b + beat_lead(sr)) {
                let d = truth.iter().map(|t| (t - beat).abs()).min().unwrap();
                assert!(d <= tol, "{bpm} BPM: beat {beat} off by {d}");
            }
            assert!(a.beats.len() + 2 >= truth.len());
        }
    }

    #[test]
    fn plans_hit_targets_at_beat_boundaries() {
        let a = music(120.0, 24); // 48초
        let beat = a.period as i64;
        for secs in [20.0, 30.0, 47.0, 60.0, 100.0] {
            for (segments, variations) in [(0, 0), (50, 50), (100, 100)] {
                let target = (secs * f64::from(SR)) as i64;
                let p = plan(&a, target, Params { segments, variations }).unwrap();
                assert!((p.len() - target).abs() <= beat, "{secs}s: {} vs {target}", p.len());
                assert_eq!(p.pieces[0].src, 0, "starts at the intro");
                let last = p.pieces.last().unwrap();
                assert_eq!(last.src + last.len, a.len, "ends at the outro");
                for (out, into) in p.cuts() {
                    assert!(a.beats.contains(&out) && a.beats.contains(&into));
                }
                for piece in &p.pieces {
                    assert!(piece.len >= (MIN_PIECE_BEATS as f64 * a.period) as i64 - 2);
                }
            }
        }
    }

    #[test]
    fn plans_are_deterministic_and_the_sliders_matter() {
        let a = music(120.0, 24);
        assert_eq!(a, music(120.0, 24));
        let t = 30 * i64::from(SR);
        let few = plan(
            &a,
            t,
            Params {
                segments: 0,
                variations: 50,
            },
        )
        .unwrap();
        let many = plan(
            &a,
            t,
            Params {
                segments: 100,
                variations: 50,
            },
        )
        .unwrap();
        assert!(few.pieces.len() < many.pieces.len());
        assert_eq!(plan(&a, a.len, Params::default()).unwrap().pieces.len(), 1);
        assert_eq!(
            plan(&a, i64::from(SR), Params::default()),
            Err(RemixError::TargetTooShort)
        );
    }

    #[test]
    fn silence_tones_and_noise_have_no_beat() {
        let silence = vec![0f32; SR as usize * 10];
        assert!(analyze(&[&silence], SR).is_err());
        let tone: Vec<f32> = (0..SR as usize * 20).map(|i| (i as f32 * 0.05).sin() * 0.3).collect();
        assert!(analyze(&[&tone], SR).is_err());
        assert_eq!(analyze(&[], 0), Err(RemixError::InvalidSampleRate));
        let long = vec![0.0; MAX_ANALYSIS_SECONDS as usize + 1];
        assert_eq!(analyze(&[&long], 1), Err(RemixError::TooLong));
    }
}
