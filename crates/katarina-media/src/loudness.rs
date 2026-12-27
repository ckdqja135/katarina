//! 음량 측정(ITU-R BS.1770-4, EBU R128): 순간(M), 단기(S), 통합(I) 음량과 트루 피크(TP).
//!
//! - K 가중: 권고안의 두 단계(고역 선반, RLB 고역 통과)를 아날로그 원형에서 쌍일차 변환으로
//!   만든다. 48kHz에서 권고안의 계수표와 같고, 다른 샘플 레이트도 된다. 설계식은 FilmCraft
//!   (`crates/audio-dsp/src/loudness.rs`)와 같은 원형 값을 쓴다.
//! - 순간은 400ms, 단기는 3초 창이고 100ms마다 갱신한다.
//! - 통합은 400ms 블록(75% 겹침)에 −70LUFS 절대 게이트와 −10LU 상대 게이트를 건다.
//! - 트루 피크는 4배(96kHz 이상은 2배) 오버샘플링한 값의 최댓값이다.

use std::collections::VecDeque;
use std::f64::consts::PI;

/// 단기 창(100ms 칸 수)과 순간 창.
const SHORT_TERM: usize = 30;
const MOMENTARY: usize = 4;
/// 오버샘플링 필터의 위상당 탭 수.
const TAPS: usize = 12;

#[derive(Clone, Copy, Debug)]
struct Biquad {
    b: [f64; 3],
    a: [f64; 2],
    z: [f64; 2],
}

impl Biquad {
    fn new(b: [f64; 3], a: [f64; 2]) -> Self {
        Self { b, a, z: [0.0; 2] }
    }

    /// 직접형 II(전치).
    fn run(&mut self, x: f64) -> f64 {
        let y = self.b[0] * x + self.z[0];
        self.z[0] = self.b[1] * x - self.a[0] * y + self.z[1];
        self.z[1] = self.b[2] * x - self.a[1] * y;
        y
    }
}

/// K 가중 1단계: 고역 선반.
fn pre_filter(rate: f64) -> Biquad {
    let (f0, gain_db, q) = (1_681.974_450_955_533, 3.999_843_853_973_347, 0.707_175_236_955_419_6);
    let k = (PI * f0 / rate).tan();
    let vh = 10f64.powf(gain_db / 20.0);
    let vb = vh.powf(0.499_666_774_154_541_6);
    let a0 = 1.0 + k / q + k * k;
    Biquad::new(
        [
            (vh + vb * k / q + k * k) / a0,
            2.0 * (k * k - vh) / a0,
            (vh - vb * k / q + k * k) / a0,
        ],
        [2.0 * (k * k - 1.0) / a0, (1.0 - k / q + k * k) / a0],
    )
}

/// K 가중 2단계: RLB 고역 통과.
fn rlb_filter(rate: f64) -> Biquad {
    let (f0, q) = (38.135_470_876_024_44, 0.500_327_037_323_877_3);
    let k = (PI * f0 / rate).tan();
    let a0 = 1.0 + k / q + k * k;
    Biquad::new([1.0, -2.0, 1.0], [2.0 * (k * k - 1.0) / a0, (1.0 - k / q + k * k) / a0])
}

/// 평균 제곱(채널 합)의 음량(LUFS).
fn lufs(energy: f64) -> f64 {
    if energy <= 0.0 {
        f64::NEG_INFINITY
    } else {
        -0.691 + 10.0 * energy.log10()
    }
}

/// 다상 보간 필터(카이저 창을 씌운 sinc). 한 채널의 지난 샘플을 기억한다.
#[derive(Clone, Debug)]
struct Oversampler {
    /// `coeffs[p][j]`는 위상 `p`에서 `x[n - j]`에 곱한다.
    coeffs: Vec<[f64; TAPS]>,
    history: [f64; TAPS],
    pos: usize,
}

fn bessel_i0(x: f64) -> f64 {
    let (mut sum, mut term) = (1.0, 1.0);
    for k in 1..50 {
        term *= (x / 2.0) / k as f64;
        sum += term * term;
        if term * term < 1e-12 * sum {
            break;
        }
    }
    sum
}

impl Oversampler {
    fn new(factor: usize) -> Self {
        let len = factor * TAPS;
        let centre = (len - 1) as f64 / 2.0;
        let beta = 8.0;
        let proto: Vec<f64> = (0..len)
            .map(|m| {
                let t = (m as f64 - centre) / factor as f64;
                let sinc = if t.abs() < 1e-12 {
                    1.0
                } else {
                    (PI * t).sin() / (PI * t)
                };
                let r = (m as f64 - centre) / (centre + 1.0);
                sinc * bessel_i0(beta * (1.0 - r * r).max(0.0).sqrt()) / bessel_i0(beta)
            })
            .collect();
        let coeffs = (0..factor)
            .map(|p| {
                let mut taps = [0.0; TAPS];
                for (j, tap) in taps.iter_mut().enumerate() {
                    *tap = proto[p + factor * j];
                }
                // 위상마다 직류 이득을 1로 맞춘다.
                let sum: f64 = taps.iter().sum();
                taps.iter_mut().for_each(|t| *t /= sum);
                taps
            })
            .collect();
        Self {
            coeffs,
            history: [0.0; TAPS],
            pos: 0,
        }
    }

    /// 샘플 하나를 넣고 그 사이 보간 값들의 최대 절댓값을 돌려준다.
    fn peak(&mut self, x: f64) -> f64 {
        self.pos = (self.pos + TAPS - 1) % TAPS;
        self.history[self.pos] = x;
        let mut peak = 0f64;
        for phase in &self.coeffs {
            let mut y = 0.0;
            for (j, c) in phase.iter().enumerate() {
                y += c * self.history[(self.pos + j) % TAPS];
            }
            peak = peak.max(y.abs());
        }
        peak.max(x.abs())
    }
}

/// 스테레오 음량계.
#[derive(Clone, Debug)]
pub struct Loudness {
    filters: [[Biquad; 2]; 2],
    oversamplers: [Oversampler; 2],
    /// 100ms 칸 길이(프레임)와 지금 칸에 쌓인 프레임 수, 채널별 제곱 합.
    sub_len: usize,
    sub_pos: usize,
    acc: [f64; 2],
    /// 최근 100ms 칸들의 평균 제곱(채널 합).
    subs: VecDeque<f64>,
    /// 게이트에 쓰는 400ms 블록들의 평균 제곱(100ms마다 하나).
    blocks: Vec<f64>,
    true_peak: f64,
}

impl Loudness {
    pub fn new(sample_rate: u32) -> Self {
        let rate = f64::from(sample_rate.max(1));
        let factor = if sample_rate < 96_000 { 4 } else { 2 };
        Self {
            filters: [[pre_filter(rate), rlb_filter(rate)]; 2],
            oversamplers: [Oversampler::new(factor), Oversampler::new(factor)],
            sub_len: (sample_rate as usize / 10).max(1),
            sub_pos: 0,
            acc: [0.0; 2],
            subs: VecDeque::with_capacity(SHORT_TERM + 1),
            blocks: Vec::new(),
            true_peak: 0.0,
        }
    }

    /// 스테레오 인터리브 샘플을 더한다.
    pub fn push(&mut self, interleaved: &[f32]) {
        for frame in interleaved.as_chunks::<2>().0 {
            for (ch, &x) in frame.iter().enumerate() {
                let x = f64::from(x);
                let [pre, rlb] = &mut self.filters[ch];
                let y = rlb.run(pre.run(x));
                self.acc[ch] += y * y;
                self.true_peak = self.true_peak.max(self.oversamplers[ch].peak(x));
            }
            self.sub_pos += 1;
            if self.sub_pos == self.sub_len {
                let energy = (self.acc[0] + self.acc[1]) / self.sub_len as f64;
                self.acc = [0.0; 2];
                self.sub_pos = 0;
                self.subs.push_back(energy);
                if self.subs.len() > SHORT_TERM {
                    self.subs.pop_front();
                }
                if self.subs.len() >= MOMENTARY {
                    self.blocks.push(self.window(MOMENTARY));
                }
            }
        }
    }

    /// 최근 `n`칸의 평균 제곱.
    fn window(&self, n: usize) -> f64 {
        self.subs.iter().rev().take(n).sum::<f64>() / n as f64
    }

    /// 순간 음량(LUFS, 최근 400ms). 아직 400ms가 안 됐으면 −∞.
    pub fn momentary(&self) -> f64 {
        if self.subs.len() < MOMENTARY {
            return f64::NEG_INFINITY;
        }
        lufs(self.window(MOMENTARY))
    }

    /// 단기 음량(LUFS, 최근 3초). 아직 3초가 안 됐으면 −∞.
    pub fn short_term(&self) -> f64 {
        if self.subs.len() < SHORT_TERM {
            return f64::NEG_INFINITY;
        }
        lufs(self.window(SHORT_TERM))
    }

    /// 통합 음량(LUFS): −70LUFS 절대 게이트, 그 평균에서 −10LU 상대 게이트.
    pub fn integrated(&self) -> f64 {
        let mean = |threshold: f64| {
            let (sum, n) = self
                .blocks
                .iter()
                .filter(|e| lufs(**e) >= threshold)
                .fold((0.0, 0usize), |(s, n), e| (s + e, n + 1));
            (n > 0).then_some(sum / n as f64)
        };
        let Some(absolute) = mean(-70.0) else {
            return f64::NEG_INFINITY;
        };
        mean(lufs(absolute) - 10.0).map_or(f64::NEG_INFINITY, lufs)
    }

    /// 지금까지의 트루 피크(dBTP).
    pub fn true_peak_dbtp(&self) -> f64 {
        if self.true_peak <= 0.0 {
            f64::NEG_INFINITY
        } else {
            20.0 * self.true_peak.log10()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 48_000;

    /// 두 채널에 같은 사인파(진폭 `amplitude`, `hz`)를 `seconds`초.
    fn sine(amplitude: f64, hz: f64, seconds: f64, phase: f64) -> Vec<f32> {
        let n = (seconds * f64::from(RATE)) as usize;
        (0..n)
            .flat_map(|i| {
                let v = (amplitude * (2.0 * PI * hz * i as f64 / f64::from(RATE) + phase).sin()) as f32;
                [v, v]
            })
            .collect()
    }

    fn db(v: f64) -> f64 {
        10f64.powf(v / 20.0)
    }

    #[test]
    fn a_stereo_sine_at_minus_23_dbfs_reads_minus_23_lufs() {
        // BS.1770의 보정: 두 채널 모두 1kHz 근처 사인파이면 음량은 진폭의 dB와 같다.
        let mut meter = Loudness::new(RATE);
        assert_eq!(meter.momentary(), f64::NEG_INFINITY);
        meter.push(&sine(db(-23.0), 997.0, 5.0, 0.0));
        for value in [meter.momentary(), meter.short_term(), meter.integrated()] {
            assert!((value + 23.0).abs() < 0.1, "{value}");
        }
        // 다른 샘플 레이트도 같다.
        let mut meter = Loudness::new(44_100);
        let n = 44_100 * 4;
        let samples: Vec<f32> = (0..n)
            .flat_map(|i| {
                let v = (db(-23.0) * (2.0 * PI * 997.0 * i as f64 / 44_100.0).sin()) as f32;
                [v, v]
            })
            .collect();
        meter.push(&samples);
        assert!((meter.integrated() + 23.0).abs() < 0.1, "{}", meter.integrated());
    }

    #[test]
    fn silence_and_quiet_parts_are_gated_out_of_the_integrated_loudness() {
        let mut meter = Loudness::new(RATE);
        meter.push(&sine(db(-20.0), 997.0, 5.0, 0.0));
        meter.push(&vec![0.0; RATE as usize * 2 * 5]);
        // 소리가 끝나는 자리에 걸친 블록 세 개(소리 3/4, 2/4, 1/4)는 게이트를 넘으므로 약간
        // 낮아진다(약 0.13LU). 무음 블록은 빠진다.
        let i = meter.integrated();
        assert!((i + 20.0).abs() < 0.2, "silence is below −70 LUFS: {i}");
        assert_eq!(meter.momentary(), f64::NEG_INFINITY);
        // −40 LUFS는 절대 게이트는 넘지만, 평균보다 10LU 넘게 낮아 상대 게이트에서 빠진다.
        meter.push(&sine(db(-40.0), 997.0, 5.0, 0.0));
        let i = meter.integrated();
        assert!((i + 20.0).abs() < 0.3, "{i}");
        assert!((meter.momentary() + 40.0).abs() < 0.1);
    }

    #[test]
    fn true_peak_finds_the_peak_between_samples() {
        // fs/4 사인파를 45° 어긋나게 찍으면 표본은 진폭의 0.707배지만 실제 꼭대기는 진폭이다.
        let mut meter = Loudness::new(RATE);
        meter.push(&sine(0.5, f64::from(RATE) / 4.0, 1.0, PI / 4.0));
        let sample_peak = 20.0 * (0.5f64 * (PI / 4.0).sin()).log10();
        let tp = meter.true_peak_dbtp();
        assert!((tp - 20.0 * 0.5f64.log10()).abs() < 0.3, "{tp} dBTP");
        assert!(tp > sample_peak + 2.5, "{tp} vs sample peak {sample_peak}");
    }
}
