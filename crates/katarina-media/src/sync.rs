//! 소리로 맞추기(FilmCraft `crates/audio-dsp/src/sync.rs`를 줄인 것): 같은 일을 녹음한 원본들이 서로 얼마나
//! 어긋나 있는지 소리 파형을 맞대어 찾는다. 클립 ▸ 동기화…와 멀티 카메라 소스 시퀀스 만들기의 "오디오"가 쓴다.
//!
//! 두 소리를 FFmpeg로 한 채널, 낮은 샘플레이트(길이에 따라 최대 8kHz)로 읽어 평균을 빼고 세기를 맞춘 뒤, 일반화
//! 상호상관 GCC-PHAT-β(`R = A·B* / |A·B*|^β`, β = 0.75)를 FFT 한 번으로 구한다. PHAT 가중은 스펙트럼을 고르게 해
//! 마이크의 세기와 음색에 상관없이 봉우리가 뾰족하다. FilmCraft는 이어서 원래 샘플레이트로 다듬지만, 우리는 프레임
//! 단위로 놓으므로 이 한 번으로 충분하다.
//!
//! 믿을 만한지는 봉우리 높이를 상관값의 RMS로 나눈 값(8 이상)과 50ms 넘게 떨어진 다음 봉우리로 나눈 값(1.5 이상)으로
//! 본다(FilmCraft와 같다).
//!
//! 참고: Knapp & Carter, "The generalized correlation method for estimation of time delay", IEEE Trans. ASSP
//! 24(4), 1976.

use std::io::Read;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};

use katarina_core::{MediaAsset, TICKS_PER_SECOND, Tick};

use crate::graph::GLOBAL_ARGS;
use crate::process::{ProcessSlot, command, drain_stderr};
use crate::tools::FfmpegTools;

/// 원본 하나에서 읽는 가장 긴 소리(30분).
const LONGEST_SECONDS: f64 = 1800.0;
/// 두 소리를 합친 샘플 수의 상한(FFT 크기 2^22 이하).
const MOST_SAMPLES: f64 = (1 << 21) as f64;
const PHAT_BETA: f32 = 0.75;

/// 찾은 어긋남: `b[n] ≈ g·a[n + lag]`(샘플). `b`가 `a`보다 2초 늦게 녹음을 시작했으면 `lag`는 2초다.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Offset {
    pub lag: i64,
    /// 봉우리 높이 / 상관값의 RMS.
    pub confidence: f32,
    /// 봉우리 높이 / 50ms 넘게 떨어진 다음 봉우리.
    pub distinct: f32,
}

impl Offset {
    pub fn reliable(&self) -> bool {
        self.confidence >= 8.0 && self.distinct >= 1.5
    }
}

/// 소리 구간들(원본, 원본 시작, 길이)의 기준점: 같은 순간 = 원본 시간 − 기준점, 첫 구간의 기준점이 0이다. 소리가
/// 없는 원본이나 합성 항목(파일이 없다)이 있거나 맞는 곳을 믿을 만하게 찾지 못하면 `None`이다. `cancel`이 켜지면
/// 멈추고 오류를 돌려준다.
pub fn audio_anchors(
    tools: &FfmpegTools,
    sources: &[(&MediaAsset, Tick, Tick)],
    cancel: &AtomicBool,
) -> Result<Option<Vec<Tick>>, String> {
    if sources
        .iter()
        .any(|(asset, _, _)| asset.info.audio.is_none() || asset.info.synthetic.is_some())
    {
        return Ok(None);
    }
    let seconds = |t: Tick| t.0 as f64 / TICKS_PER_SECOND as f64;
    let longest = sources
        .iter()
        .map(|(_, _, length)| seconds(*length).min(LONGEST_SECONDS))
        .fold(1.0, f64::max);
    let rate = (MOST_SAMPLES / longest).clamp(500.0, 8000.0) as u32;
    let mut signals = Vec::new();
    for (asset, from, length) in sources {
        signals.push(mono(
            tools,
            asset,
            seconds(*from),
            seconds(*length).min(LONGEST_SECONDS),
            rate,
            cancel,
        )?);
    }
    let mut anchors = vec![Tick(0)];
    for (signal, (_, from, _)) in signals.iter().zip(sources).skip(1) {
        let Some(found) = find_offset(&signals[0], signal, rate).filter(Offset::reliable) else {
            return Ok(None);
        };
        // b의 원본 시간 B0 + v는 a의 A0 + v + lag와 같은 순간이다.
        let lag = i128::from(found.lag) * i128::from(TICKS_PER_SECOND) / i128::from(rate);
        anchors.push(Tick((i128::from(from.0) - i128::from(sources[0].1.0) - lag) as i64));
    }
    Ok(Some(anchors))
}

/// 원본의 소리를 `from`초부터 `length`초만큼 한 채널, `rate`Hz로 읽는다.
fn mono(
    tools: &FfmpegTools,
    asset: &MediaAsset,
    from: f64,
    length: f64,
    rate: u32,
    cancel: &AtomicBool,
) -> Result<Vec<f32>, String> {
    let audio = asset.info.audio.as_ref().expect("checked by the caller");
    let mut cmd = command(&tools.ffmpeg);
    cmd.args(GLOBAL_ARGS)
        .args(["-ss", &format!("{from:.6}"), "-t", &format!("{length:.6}"), "-i"])
        .arg(&asset.info.path)
        .args([
            "-map",
            &format!("0:{}", audio.index),
            "-ac",
            "1",
            "-af",
            &format!("aresample={rate}"),
            "-f",
            "f32le",
            "pipe:1",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(|e| format!("could not start ffmpeg: {e}"))?;
    let mut stdout = child.stdout.take().expect("stdout is piped");
    let stderr = drain_stderr(child.stderr.take().expect("stderr is piped"));
    let slot = ProcessSlot::default();
    slot.put(child);
    let mut bytes = Vec::new();
    let mut chunk = vec![0u8; 1 << 16];
    let mut cancelled = false;
    loop {
        if cancel.load(Ordering::Acquire) {
            cancelled = true;
            break;
        }
        match stdout.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(n) => bytes.extend_from_slice(&chunk[..n]),
        }
    }
    drop(stdout);
    if cancelled {
        slot.kill();
    }
    let status = slot.reap();
    let log = stderr.join().unwrap_or_default();
    if cancelled {
        return Err("cancelled".to_string());
    }
    match status {
        Some(s) if s.success() => Ok(bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| f32::from_le_bytes(*b))
            .collect()),
        _ if log.is_empty() => Err("ffmpeg failed".to_string()),
        _ => Err(log),
    }
}

/// `b[n] ≈ g·a[n + lag]`인 `lag`(모듈 설명). 어느 한쪽이 너무 짧거나 조용하면 `None`이다.
pub fn find_offset(a: &[f32], b: &[f32], rate: u32) -> Option<Offset> {
    let rate = rate.max(1) as usize;
    let shortest = (rate / 10).max(64);
    if a.len() < shortest || b.len() < shortest {
        return None;
    }
    let (a, b) = (normalised(a)?, normalised(b)?);
    let (la, lb) = (a.len() as i64, b.len() as i64);
    let n = (a.len() + b.len()).next_power_of_two();
    let r = gcc(&a, &b, n, (40.0 / rate as f32).min(0.05));
    // b[0..lb)와 a[L..L + lb)가 조금은 겹쳐야 한다.
    let overlap = (rate as i64 / 2).min(la.min(lb) / 4).max(8);
    let (lo, hi) = (-(lb - overlap), la - overlap);
    let at = |lag: i64| r[lag.rem_euclid(n as i64) as usize];
    let (mut best, mut sum2) = ((0i64, 0f32), 0f64);
    for lag in lo..=hi {
        let v = at(lag);
        sum2 += f64::from(v) * f64::from(v);
        if v.abs() > best.1.abs() {
            best = (lag, v);
        }
    }
    if best.1 == 0.0 {
        return None;
    }
    let rms = (sum2 / (hi - lo + 1) as f64).sqrt().max(1e-30) as f32;
    let guard = (rate as i64 / 20).max(2);
    let second = (lo..=hi)
        .filter(|lag| (lag - best.0).abs() > guard)
        .map(|lag| at(lag).abs())
        .fold(0f32, f32::max);
    Some(Offset {
        lag: best.0,
        confidence: best.1.abs() / rms,
        distinct: if second > 0.0 {
            best.1.abs() / second
        } else {
            f32::INFINITY
        },
    })
}

/// 평균을 빼고 RMS가 1이 되게 한 사본. 소리가 없으면 `None`이다.
fn normalised(x: &[f32]) -> Option<Vec<f32>> {
    let mean = x.iter().map(|v| f64::from(*v)).sum::<f64>() / x.len() as f64;
    let rms = (x.iter().map(|v| (f64::from(*v) - mean).powi(2)).sum::<f64>() / x.len() as f64).sqrt();
    (rms > 1e-6).then(|| x.iter().map(|v| ((f64::from(*v) - mean) / rms) as f32).collect())
}

/// `a`와 `b`(길이 `n`까지 0을 채운다)의 GCC-PHAT-β: `r[L mod n] = Σ a[i + L]·b[i]`(고르게 한 스펙트럼). 주파수(샘플당
/// 주기)가 `low`보다 낮은 칸은 뺀다.
fn gcc(a: &[f32], b: &[f32], n: usize, low: f32) -> Vec<f32> {
    let mut re = vec![0f32; n];
    let mut im = vec![0f32; n];
    re[..a.len()].copy_from_slice(a);
    im[..b.len()].copy_from_slice(b);
    fft(&mut re, &mut im, false);
    // 실수 a, b를 X = A + iB로 한 번에 변환했다: A(k) = (X(k) + X*(n−k)) / 2, B(k) = (X(k) − X*(n−k)) / 2i.
    let weigh = |k: usize, (xr, xi): (f32, f32), (yr, yi): (f32, f32)| -> (f32, f32) {
        let (ar, ai) = (0.5 * (xr + yr), 0.5 * (xi - yi));
        let (br, bi) = (0.5 * (xi + yi), -0.5 * (xr - yr));
        // R = A·conj(B)
        let (rr, ri) = (ar * br + ai * bi, ai * br - ar * bi);
        let mag = (rr * rr + ri * ri).sqrt();
        if (k.min(n - k) as f32 / n as f32) < low || mag <= 1e-30 {
            return (0.0, 0.0);
        }
        let w = mag.powf(-PHAT_BETA);
        (rr * w, ri * w)
    };
    for k in 0..=n / 2 {
        let j = (n - k) % n;
        let (x, y) = ((re[k], im[k]), (re[j], im[j]));
        let (rk, rj) = (weigh(k, x, y), weigh(j, y, x));
        (re[k], im[k]) = rk;
        (re[j], im[j]) = rj;
    }
    fft(&mut re, &mut im, true);
    re
}

/// 제자리 기수 2 FFT(`re.len()`은 2의 거듭제곱). `inverse`면 역변환이고 `n`으로 나누지 않는다.
pub(crate) fn fft(re: &mut [f32], im: &mut [f32], inverse: bool) {
    let n = re.len();
    debug_assert!(n.is_power_of_two() && im.len() == n);
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j |= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let sign = if inverse { 1.0 } else { -1.0 };
    let mut size = 2;
    while size <= n {
        let half = size / 2;
        let step = sign * std::f64::consts::TAU / size as f64;
        for k in 0..half {
            let (wr, wi) = ((step * k as f64).cos() as f32, (step * k as f64).sin() as f32);
            for start in (0..n).step_by(size) {
                let (p, q) = (start + k, start + k + half);
                let (tr, ti) = (re[q] * wr - im[q] * wi, re[q] * wi + im[q] * wr);
                (re[q], im[q]) = (re[p] - tr, im[p] - ti);
                (re[p], im[p]) = (re[p] + tr, im[p] + ti);
            }
        }
        size *= 2;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 말소리처럼 들쭉날쭉한 잡음(같은 씨앗이면 같다).
    fn speechy(len: usize, seed: u64) -> Vec<f32> {
        let mut state = seed | 1;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 40) as f32 / (1u64 << 24) as f32 - 0.5
        };
        let mut level = 0f32;
        (0..len)
            .map(|i| {
                if i % 400 == 0 {
                    level = next().abs() * 2.0;
                }
                next() * level
            })
            .collect()
    }

    #[test]
    fn the_fft_matches_a_plain_transform() {
        let x: Vec<f32> = (0..16).map(|i| ((i * 7) % 5) as f32 - 2.0).collect();
        let (mut re, mut im) = (x.clone(), vec![0f32; 16]);
        fft(&mut re, &mut im, false);
        for k in 0..16 {
            let (mut sr, mut si) = (0f64, 0f64);
            for (i, v) in x.iter().enumerate() {
                let angle = -std::f64::consts::TAU * (k * i) as f64 / 16.0;
                sr += f64::from(*v) * angle.cos();
                si += f64::from(*v) * angle.sin();
            }
            assert!(
                (f64::from(re[k]) - sr).abs() < 1e-4 && (f64::from(im[k]) - si).abs() < 1e-4,
                "{k}"
            );
        }
        fft(&mut re, &mut im, true);
        for (back, v) in re.iter().zip(&x) {
            assert!((back / 16.0 - v).abs() < 1e-5);
        }
    }

    #[test]
    fn a_later_quieter_noisier_recording_is_found_and_unrelated_sound_is_not_trusted() {
        let rate = 8000;
        let event = speechy(rate * 12, 7);
        // a는 처음부터, b는 2초 늦게 시작해 절반 세기에 잡음이 섞였다.
        let a = event[..rate * 10].to_vec();
        let noise = speechy(rate * 10, 99);
        let b: Vec<f32> = event[rate * 2..]
            .iter()
            .zip(&noise)
            .map(|(v, n)| 0.5 * v + 0.1 * n)
            .collect();
        let found = find_offset(&a, &b, rate as u32).unwrap();
        assert_eq!(found.lag, 2 * rate as i64);
        assert!(found.reliable(), "{found:?}");
        // 반대쪽(a가 늦게 시작했다)은 음수다.
        assert_eq!(find_offset(&b, &a, rate as u32).unwrap().lag, -2 * rate as i64);
        // 관계없는 소리는 믿지 않는다. 조용하면 찾지 않는다.
        assert!(
            !find_offset(&a, &speechy(rate * 10, 1234), rate as u32)
                .unwrap()
                .reliable()
        );
        assert_eq!(find_offset(&a, &vec![0.0; rate * 10], rate as u32), None);
    }
}
