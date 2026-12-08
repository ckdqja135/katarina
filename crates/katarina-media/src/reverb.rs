//! 리버브의 임펄스 응답(FilmCraft `crates/audio-dsp/src/effects/reverbs.rs`의 컨볼루션 리버브, `time.rs`의 FDN
//! 리버브).
//!
//! 매개변수가 그대로인 두 리버브는 선형 시불변이라, 젖은 소리 = 입력의 채널 평균 ∗ 임펄스 응답(왼쪽, 오른쪽)이다.
//! FilmCraft의 계산(같은 f32·f64 연산)을 그대로 옮겨 임펄스 응답을 만들고, 조각의 샘플 레이트로 WAV 파일을 구워
//! FFmpeg의 `afir`로 컨볼루션한다([`crate::fx`]).

use std::f64::consts::PI;

/// 아주 작은 값을 0으로(FilmCraft `flush`).
fn flush(x: f64) -> f64 {
    if (1e-30..=f64::MAX).contains(&x.abs()) { x } else { 0.0 }
}

/// f32 지연선용(FilmCraft `flush32`).
fn flush32(x: f32) -> f32 {
    if (1e-25..=f32::MAX).contains(&x.abs()) { x } else { 0.0 }
}

/// 한 극 로우패스(FilmCraft `OnePole`).
#[derive(Default)]
struct OnePole {
    y: f64,
}

impl OnePole {
    /// 차단 주파수 `hz`(−3 dB)의 계수.
    fn alpha(hz: f32, sr: f32) -> f64 {
        1.0 - (-2.0 * PI * f64::from(hz.clamp(1.0, sr * 0.49)) / f64::from(sr)).exp()
    }

    fn lp(&mut self, a: f64, x: f32) -> f32 {
        self.y = flush(self.y + a * (f64::from(x) - self.y));
        self.y as f32
    }

    fn hp(&mut self, a: f64, x: f32) -> f32 {
        x - self.lp(a, x)
    }
}

/// 임펄스를 만드는 난수(FilmCraft `Prng`, xorshift64*).
struct Prng(u64);

impl Prng {
    fn new(seed: u64) -> Self {
        Prng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    /// [−1, 1)의 고른 난수.
    fn uniform(&mut self) -> f32 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        ((x.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 40) as f32 / (1u64 << 24) as f32) * 2.0 - 1.0
    }
}

/// 컨볼루션 리버브의 기본 임펄스: (RT60 초, 초기 반사 ms, 초기 반사 수, 고역 감쇠 /초, 시작 ms, 씨앗).
const IMPULSES: [(f32, f32, usize, f32, f32, u64); 7] = [
    (0.45, 25.0, 10, 6.0, 8.0, 11),
    (0.8, 45.0, 14, 4.0, 15.0, 12),
    (1.9, 80.0, 18, 2.2, 30.0, 13),
    (3.2, 120.0, 22, 1.4, 45.0, 14),
    (1.6, 0.0, 0, 1.0, 1.0, 15),
    (0.3, 15.0, 8, 8.0, 4.0, 16),
    (0.2, 8.0, 6, 12.0, 2.0, 17),
];

/// 컨볼루션 리버브 임펄스 `index`의 RT60(초).
pub(crate) fn impulse_rt60(index: usize) -> f64 {
    f64::from(IMPULSES[index.min(IMPULSES.len() - 1)].0)
}

/// 컨볼루션 리버브의 기본 임펄스(FilmCraft `generate_ir`): 시작에 걸쳐 커지며 고역이 먼저 줄어드는 지수 감쇠
/// 노이즈와 드문 초기 반사, 채널마다 에너지 1.
fn generated(index: usize, sr: f32) -> [Vec<f32>; 2] {
    let (rt60, er_ms, er_count, hf_decay, onset_ms, seed) = IMPULSES[index.min(IMPULSES.len() - 1)];
    let len = ((rt60 * 1.1 + er_ms * 0.001) * sr) as usize + 1;
    [0, 1].map(|c| {
        let mut buf = vec![0f32; len];
        let mut rng = Prng::new(seed * 2 + c);
        let mut lp = OnePole::default();
        let onset = (onset_ms * 0.001 * sr).max(1.0);
        for (i, v) in buf.iter_mut().enumerate() {
            let t = i as f32 / sr;
            let env = (-6.907_755 * t / rt60).exp();
            let fade = (i as f32 / onset).min(1.0);
            let fc = (16000.0 * (-t * hf_decay).exp()).max(800.0);
            *v = lp.lp(OnePole::alpha(fc, sr), rng.uniform()) * env * fade;
        }
        for _ in 0..er_count {
            let t = 0.002 + (rng.uniform() * 0.5 + 0.5) * er_ms * 0.001;
            let i = ((t * sr) as usize).min(len - 1);
            let sign = if rng.uniform() < 0.0 { -1.0 } else { 1.0 };
            buf[i] += 0.6 * (-3.0 * t / (er_ms * 0.001 + 1e-3)).exp() * sign;
        }
        let energy: f64 = buf.iter().map(|&v| f64::from(v) * f64::from(v)).sum();
        let gain = if energy > 0.0 {
            (1.0 / energy.sqrt()) as f32
        } else {
            0.0
        };
        buf.iter_mut().for_each(|v| *v *= gain);
        buf
    })
}

/// 컨볼루션 리버브의 임펄스 응답(FilmCraft `ConvolutionReverb`): 공간 크기만큼 줄이고(선형 보간, 에너지 유지),
/// 저역·고역 감쇠(한 극 필터)를 건 뒤, 프리딜레이(선형 보간)와 너비(양옆 성분 × 너비)를 넣는다. `room`·`width`는
/// 0–1, `predelay`는 ms.
pub(crate) fn convolution(
    index: usize,
    room: f32,
    damping_lf: f32,
    damping_hf: f32,
    predelay: f32,
    width: f32,
    sr: u32,
) -> [Vec<f32>; 2] {
    let srf = sr as f32;
    let base = generated(index, srf);
    let scale = room.clamp(0.1, 1.0);
    let len = ((base[0].len() as f32 * scale) as usize).max(1);
    let (alf, ahf) = (OnePole::alpha(damping_lf, srf), OnePole::alpha(damping_hf, srf));
    let shaped = base.map(|b| {
        let (mut hp, mut lp) = (OnePole::default(), OnePole::default());
        (0..len)
            .map(|i| {
                let src = i as f32 / scale;
                let i0 = src as usize;
                let fr = src - i0 as f32;
                let v0 = b.get(i0).copied().unwrap_or(0.0);
                let v1 = b.get(i0 + 1).copied().unwrap_or(0.0);
                let mut v = (v0 + (v1 - v0) * fr) * scale.sqrt().recip();
                if damping_lf > 10.5 {
                    v = hp.hp(alf, v);
                }
                if damping_hf < 19999.0 {
                    v = lp.lp(ahf, v);
                }
                v
            })
            .collect::<Vec<f32>>()
    });
    // 프리딜레이 D + f 샘플: (1 − f)·h[n − D] + f·h[n − D − 1].
    let delay = predelay.clamp(0.0, 500.0) * 0.001 * srf;
    let (whole, frac) = (delay.floor() as usize, delay - delay.floor());
    let delayed = shaped.map(|h| {
        let mut out = vec![0f32; h.len() + whole + 1];
        for (n, v) in h.iter().enumerate() {
            out[n + whole] += (1.0 - frac) * v;
            out[n + whole + 1] += frac * v;
        }
        out
    });
    // 너비: 왼쪽 = m + w(왼쪽 − m), m = 두 채널의 평균.
    let (same, other) = ((1.0 + width) / 2.0, (1.0 - width) / 2.0);
    let [l, r] = &delayed;
    [
        l.iter().zip(r).map(|(a, b)| same * a + other * b).collect(),
        l.iter().zip(r).map(|(a, b)| other * a + same * b).collect(),
    ]
}

/// FDN 지연선의 길이(ms, 공간 크기 50 %일 때의 약 1.2배)와 출력 부호.
const FDN_MS: [f32; 8] = [29.7, 37.1, 41.1, 43.7, 53.9, 59.3, 67.1, 73.3];
const SIGN_L: [f32; 8] = [1.0, -1.0, 1.0, -1.0, 1.0, 1.0, -1.0, -1.0];
const SIGN_R: [f32; 8] = [1.0, 1.0, -1.0, -1.0, 1.0, -1.0, 1.0, -1.0];

/// 원형 버퍼에서 `delay`(≥ 1) 샘플 앞을 읽는 자리와 분수(FilmCraft `prepare_delay`).
fn prepare_delay(len: usize, delay: f32) -> (usize, f32) {
    let d = delay.clamp(1.0, (len - 2) as f32);
    let di = d.floor();
    (di as usize, d - di)
}

/// 쓰기 자리 `w`에서 `distance` 샘플 앞(선형 보간, FilmCraft `read_prepared`).
fn read_prepared(buf: &[f32], w: usize, (distance, frac): (usize, f32)) -> f32 {
    let len = buf.len();
    let i0 = if w >= distance {
        w - distance
    } else {
        len - (distance - w)
    };
    let i1 = if i0 == 0 { len - 1 } else { i0 - 1 };
    buf[i0] + (buf[i1] - buf[i0]) * frac
}

/// 스튜디오 리버브의 RT60(초, FilmCraft `studio_reverb`의 감쇠 매핑): 감쇠 0–100 %가 0.3–9초.
pub(crate) fn studio_rt60(decay: f64) -> f64 {
    (0.3 * 30f64.powf(decay / 100.0)).clamp(0.1, 20.0)
}

/// 스튜디오 리버브의 임펄스 응답(FilmCraft `Reverb`, 8×8 하우스홀더 FDN, 프리딜레이 20ms): 채널 평균에 넣은
/// 임펄스 하나에 대한 젖은 소리(왼쪽, 오른쪽)를 −90 dB까지(최대 30초). `room`·`damping`은 0–100 %.
pub(crate) fn studio(room: f32, rt60: f32, damping: f32, sr: u32) -> [Vec<f32>; 2] {
    let n = (((0.02 + 1.5 * f64::from(rt60) + 0.15) * f64::from(sr)).ceil() as usize).min(30 * sr as usize);
    fdn(room, rt60, damping, 20.0, sr, n)
}

/// FilmCraft `Reverb`(8×8 하우스홀더 FDN)의 젖은 소리(왼쪽, 오른쪽) `n` 샘플: 채널 평균에 넣은 임펄스 하나에 대한
/// 것. `room`·`damping`은 0–100 %, `predelay`는 ms(0–200).
fn fdn(room: f32, rt60: f32, damping: f32, predelay: f32, sr: u32, n: usize) -> [Vec<f32>; 2] {
    let srf = sr as f32;
    let scale = 0.35 + (2.0 - 0.35) * room / 100.0;
    let line_len = (FDN_MS[7] * 2.0 * 0.001 * srf) as usize + 4;
    let lengths = FDN_MS.map(|ms| ms * scale * 0.001 * srf);
    let delays = lengths.map(|l| prepare_delay(line_len, l));
    let pre_len = (0.2 * srf) as usize + 4;
    let predelay = prepare_delay(pre_len, (predelay * 0.001 * srf).max(1.0));
    let damp = damping / 100.0 * 0.85;
    let rt = rt60.max(0.01);
    let gains = lengths.map(|l| 10f32.powf(-3.0 * l / (rt * srf)));

    let mut lines = vec![vec![0f32; line_len]; 8];
    let mut pre = vec![0f32; pre_len];
    let (mut w, mut pre_w) = (0, 0);
    let mut lp = [0f32; 8];
    let mut out = [Vec::with_capacity(n), Vec::with_capacity(n)];
    for i in 0..n {
        pre[pre_w] = if i == 0 { 1.0 } else { 0.0 };
        let input = read_prepared(&pre, pre_w, predelay);
        pre_w = if pre_w + 1 == pre_len { 0 } else { pre_w + 1 };
        let mut v = [0f32; 8];
        let mut sum = 0.0;
        for k in 0..8 {
            let d = read_prepared(&lines[k], w, delays[k]);
            lp[k] = flush32(d + (lp[k] - d) * damp);
            v[k] = lp[k] * gains[k];
            sum += v[k];
        }
        let (mut wl, mut wr) = (0.0, 0.0);
        for k in 0..8 {
            lines[k][w] = flush32(v[k] - 0.25 * sum + input * 0.5);
            wl += SIGN_L[k] * v[k];
            wr += SIGN_R[k] * v[k];
        }
        w = if w + 1 == line_len { 0 } else { w + 1 };
        out[0].push(wl * 0.35);
        out[1].push(wr * 0.35);
    }
    out
}

/// 서라운드 리버브의 매개변수(FilmCraft `SurroundReverb`).
pub(crate) struct Surround {
    /// 센터 입력(0–1).
    pub centre: f32,
    /// 공간 크기(0–100 %).
    pub room: f32,
    /// 감쇠 시간(RT60, 초).
    pub decay: f32,
    /// 프리딜레이(ms).
    pub predelay: f32,
    /// 고주파 감쇠(0–100 %).
    pub damping: f32,
    /// 초기 반사(0–1).
    pub early: f32,
    /// 저주파 차단(Hz).
    pub low_cut: f32,
    /// 고주파 차단(Hz).
    pub high_cut: f32,
    /// 너비(0–1).
    pub width: f32,
}

/// 초기 반사의 탭(ms, 공간 크기 50 %에서)과 게인: 짝수 번째는 왼쪽, 홀수 번째는 오른쪽으로 간다.
const ER_MS: [f32; 8] = [7.1, 11.3, 15.7, 19.9, 24.2, 31.7, 38.3, 47.9];
const ER_GAIN: [f32; 8] = [0.8, -0.7, 0.62, -0.55, 0.47, -0.4, 0.33, -0.27];

/// 서라운드 리버브 임펄스 응답의 길이(초): 프리딜레이 + 1.5 × 감쇠 시간 + 0.2초(최대 30초).
pub(crate) fn surround_seconds(decay: f64, predelay_ms: f64) -> f64 {
    (predelay_ms / 1000.0 + 1.5 * decay + 0.2).min(30.0)
}

/// 서라운드 리버브의 임펄스 응답(FilmCraft `SurroundReverb`): 가운데(두 채널의 평균)에 넣은 임펄스 하나에 대한
/// 젖은 소리(왼쪽, 오른쪽). 잔향은 FDN에 센터 입력만큼 들어가고(양옆 성분은 FDN이 채널을 평균하며 사라진다),
/// 초기 반사를 더한 뒤 저주파·고주파 차단(한 극 필터)과 너비를 건다.
pub(crate) fn surround(s: Surround, sr: u32) -> [Vec<f32>; 2] {
    let srf = sr as f32;
    let n = (surround_seconds(f64::from(s.decay), f64::from(s.predelay)) * f64::from(sr)).ceil() as usize;
    let late = fdn(s.room, s.decay, s.damping, s.predelay, sr, n);
    // 초기 반사: 100 ms 지연선(FilmCraft `DelayLine`: 넣은 뒤 d 샘플 앞을 선형 보간으로 읽는다).
    let size = 0.5 + s.room / 100.0;
    let line_len = (0.1 * srf) as usize + 3;
    let taps = ER_MS.map(|ms| {
        let d = (ms * size * 0.001 * srf).clamp(0.0, (line_len - 3) as f32);
        (d.floor() as usize, d - d.floor())
    });
    let mut line = vec![0f32; line_len];
    let mut w = 0;
    let (alc, ahc) = (OnePole::alpha(s.low_cut, srf), OnePole::alpha(s.high_cut, srf));
    let mut low = [OnePole::default(), OnePole::default()];
    let mut high = [OnePole::default(), OnePole::default()];
    let mut out = [Vec::with_capacity(n), Vec::with_capacity(n)];
    for (i, (left, right)) in late[0].iter().zip(&late[1]).enumerate() {
        line[w] = if i == 0 { 1.0 } else { 0.0 };
        w = if w + 1 == line_len { 0 } else { w + 1 };
        let mut early = [0f32; 2];
        for (k, (whole, frac)) in taps.iter().enumerate() {
            let i0 = (w + line_len - 1 - whole) % line_len;
            let i1 = if i0 == 0 { line_len - 1 } else { i0 - 1 };
            early[k % 2] += ER_GAIN[k] * (line[i0] + (line[i1] - line[i0]) * frac);
        }
        let tail = [*left, *right];
        let mut wet = [0f32; 2];
        for c in 0..2 {
            let v = s.centre * tail[c] + s.early * early[c];
            wet[c] = high[c].lp(ahc, low[c].hp(alc, v));
        }
        let m = 0.5 * (wet[0] + wet[1]);
        out[0].push(m + s.width * (wet[0] - m));
        out[1].push(m + s.width * (wet[1] - m));
    }
    out
}

/// 2채널 32비트 실수 WAV(채널을 번갈아 쓴다).
pub(crate) fn wav(ir: &[Vec<f32>; 2], sr: u32) -> Vec<u8> {
    let frames = ir[0].len().min(ir[1].len());
    let data = (frames * 8) as u32;
    let mut out = Vec::with_capacity(44 + data as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    // IEEE 실수, 2채널, 샘플 레이트, 초당 바이트, 블록 정렬, 비트 수.
    out.extend_from_slice(&3u16.to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&sr.to_le_bytes());
    out.extend_from_slice(&(sr * 8).to_le_bytes());
    out.extend_from_slice(&8u16.to_le_bytes());
    out.extend_from_slice(&32u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data.to_le_bytes());
    for (l, r) in ir[0].iter().zip(&ir[1]) {
        out.extend_from_slice(&l.to_le_bytes());
        out.extend_from_slice(&r.to_le_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn energy(v: &[f32]) -> f64 {
        v.iter().map(|&x| f64::from(x) * f64::from(x)).sum()
    }

    #[test]
    fn generated_impulses_have_filmcrafts_lengths_and_unit_energy() {
        // FilmCraft의 길이(48 kHz, f32 반올림으로 ±1).
        let lengths = [24_961, 44_401, 104_161, 174_721, 84_481, 16_561, 10_945];
        for (index, want) in lengths.iter().enumerate() {
            let ir = convolution(index, 1.0, 10.0, 20_000.0, 0.0, 1.0, 48_000);
            // 프리딜레이 0이어도 분수 자리 하나가 붙는다.
            let len = ir[0].len() as i64 - 1;
            assert!((len - want).abs() <= 1, "{index}: {len}");
            for channel in &ir {
                assert!((energy(channel) - 1.0).abs() < 1e-4, "{index}: {}", energy(channel));
            }
            assert_ne!(ir[0], ir[1], "decorrelated channels");
        }
    }

    #[test]
    fn room_damping_predelay_and_width_shape_the_impulse() {
        let base = convolution(1, 1.0, 10.0, 20_000.0, 0.0, 1.0, 48_000);
        // 공간 크기 50 %: 길이가 반이고 에너지는 그대로(1/√s를 곱한다).
        let half = convolution(1, 0.5, 10.0, 20_000.0, 0.0, 1.0, 48_000);
        assert_eq!(half[0].len(), (base[0].len() - 1) / 2 + 1);
        assert!((energy(&half[0]) - 1.0).abs() < 0.05, "{}", energy(&half[0]));
        // 고역 감쇠는 에너지를 줄인다.
        let dark = convolution(1, 1.0, 10.0, 1000.0, 0.0, 1.0, 48_000);
        assert!(energy(&dark[0]) < 0.5);
        // 프리딜레이 10.01 ms(480.48 샘플): 0.52·h[n − 480] + 0.48·h[n − 481].
        let late = convolution(1, 1.0, 10.0, 20_000.0, 10.01, 1.0, 48_000);
        assert!(late[0][..480].iter().all(|v| *v == 0.0));
        let want = 0.52 * base[0][1] + 0.48 * base[0][0];
        assert!(
            (late[0][481] - want).abs() < 1e-3 * want.abs().max(1e-3),
            "{} {want}",
            late[0][481]
        );
        // 너비 0: 두 채널이 같다(가운데만).
        let mono = convolution(1, 1.0, 10.0, 20_000.0, 0.0, 0.0, 48_000);
        assert_eq!(mono[0], mono[1]);
        assert!((mono[0][100] - (base[0][100] + base[1][100]) / 2.0).abs() < 1e-7);
    }

    #[test]
    fn the_studio_network_decays_by_sixty_db_over_its_decay_time() {
        let rt60 = studio_rt60(50.0);
        assert!((rt60 - 1.643).abs() < 0.001, "{rt60}");
        let ir = studio(50.0, rt60 as f32, 50.0, 48_000);
        assert_eq!(ir[0].len(), ((0.02 + 1.5 * rt60 + 0.15) * 48_000.0).ceil() as usize);
        // 프리딜레이 20 ms(960) 뒤에 들어가 가장 짧은 지연선(29.7 ms × 1.175 = 1675.08 샘플)을 한 번 돈 뒤 나온다.
        let first = ir[0].iter().position(|v| *v != 0.0).unwrap();
        assert!((2635..=2637).contains(&first), "{first}");
        // 0.2–0.3초와 RT60 + 0.2–0.3초의 힘은 60 dB 차이다(고역 감쇠가 조금 더 줄인다).
        let window = |from: f64| {
            let at = (from * 48_000.0) as usize;
            energy(&ir[0][at..at + 4800]) + energy(&ir[1][at..at + 4800])
        };
        let drop = 10.0 * (window(0.2) / window(0.2 + rt60)).log10();
        assert!((drop - 60.0).abs() < 6.0, "{drop}");
        // 감쇠가 길수록 꼬리가 길다.
        assert!(studio(50.0, studio_rt60(100.0) as f32, 50.0, 48_000)[0].len() > ir[0].len() * 4);
    }

    #[test]
    fn the_surround_impulse_has_early_taps_then_the_centre_weighted_network() {
        let base = Surround {
            centre: 1.0,
            room: 50.0,
            decay: 1.5,
            predelay: 20.0,
            damping: 40.0,
            early: 0.4,
            low_cut: 20.0,
            high_cut: 20_000.0,
            width: 1.0,
        };
        let ir = surround(Surround { ..base }, 48_000);
        assert_eq!(ir[0].len(), (surround_seconds(1.5, 20.0) * 48_000.0).ceil() as usize);
        // 첫 초기 반사(7.1 ms × 1.0 = 340.8 샘플)는 왼쪽, 둘째(11.3 ms, 542.4)는 오른쪽에 온다. 그 앞은 조용하다.
        assert!(ir[0][..340].iter().all(|v| v.abs() < 1e-6) && ir[0][341].abs() > 0.1);
        assert!(ir[1][..542].iter().all(|v| v.abs() < 1e-6) && ir[1][542].abs() > 0.1);
        // 초기 반사를 빼면 센터 입력만큼의 FDN이다(20 Hz 차단이 조금 덜어 에너지는 거의 같다).
        let late = surround(Surround { early: 0.0, ..base }, 48_000);
        let half = surround(
            Surround {
                early: 0.0,
                centre: 0.5,
                ..base
            },
            48_000,
        );
        let fdn = fdn(50.0, 1.5, 40.0, 20.0, 48_000, late[0].len());
        let ratio = 10.0 * (energy(&late[0][4800..48_000]) / energy(&fdn[0][4800..48_000])).log10();
        assert!(ratio.abs() < 0.5, "{ratio} dB");
        assert!((half[1][6000] - 0.5 * late[1][6000]).abs() < 1e-6);
        // 너비 0: 두 채널이 같다.
        let mono = surround(Surround { width: 0.0, ..base }, 48_000);
        assert_eq!(mono[0], mono[1]);
    }

    #[test]
    fn the_wav_file_interleaves_two_float_channels() {
        let bytes = wav(&[vec![0.5, -1.0], vec![0.25, 1.0]], 44_100);
        assert_eq!(&bytes[..4], b"RIFF");
        assert_eq!(u32::from_le_bytes(bytes[4..8].try_into().unwrap()), 36 + 16);
        assert_eq!(u16::from_le_bytes(bytes[20..22].try_into().unwrap()), 3);
        assert_eq!(u32::from_le_bytes(bytes[24..28].try_into().unwrap()), 44_100);
        let samples: Vec<f32> = bytes[44..]
            .chunks(4)
            .map(|c| f32::from_le_bytes(c.try_into().unwrap()))
            .collect();
        assert_eq!(samples, [0.5, 0.25, -1.0, 1.0]);
    }
}
