//! 오디오 효과의 둘째 묶음: 노치 필터, 왜곡, 보컬 향상, 자동 클릭 제거, 진공관 모델 컴프레서, 그래픽 이퀄라이저
//! (20·30밴드), FFT 필터, 볼륨, 코러스/플랜저, 다이내믹, 멀티밴드 컴프레서, 서라운드 리버브, 음성 향상(FilmCraft
//! `crates/audio-dsp/src/effects`의 식).
//!
//! 압축기·게이트의 어택·릴리스는 FilmCraft의 ms에 4를 곱한다([`compressor_ms`]: FFmpeg는 레벨을 ms/4로 다듬는다).
//! FFmpeg에는 이득을 dB로 다듬는 압축기가 없어 그런 효과는 가깝게만 맞는다.

use katarina_core::{Fx, FxKind};

use super::{compressor_ms, convolved, hash_of, label, num, nyquist};

/// 이 묶음의 오디오 효과 하나의 필터. 아무것도 바꾸지 않는 값이면 `None`.
pub(super) fn audio(fx: &Fx, sample_rate: u32) -> Option<String> {
    match fx.kind {
        FxKind::NotchFilter => notch(fx, sample_rate),
        FxKind::Distortion => distortion(fx, sample_rate),
        FxKind::VocalEnhancer => Some(vocal_enhancer(fx, sample_rate)),
        FxKind::ClickRemover => Some(click_remover(fx, sample_rate)),
        FxKind::TubeCompressor => Some(tube_compressor(fx)),
        FxKind::GraphicEq20 => graphic_eq(fx, sample_rate, &GEQ20, 0.5),
        FxKind::GraphicEq30 => graphic_eq(fx, sample_rate, &GEQ30, 1.0 / 3.0),
        FxKind::FftFilter => fft_filter(fx, sample_rate),
        FxKind::Volume => {
            // 바이패스면 그대로, −96 dB 이하는 무음(FilmCraft의 증폭과 같다).
            let level = fx.real(1);
            match (fx.value(0) == 1, level) {
                (true, _) | (_, 0.0) => None,
                (_, l) if l <= -96.0 => Some("volume=0".into()),
                (_, l) => Some(format!("volume={}dB", num(l))),
            }
        }
        FxKind::ChorusFlanger => chorus_flanger(fx, sample_rate),
        FxKind::Dynamics => dynamics(fx),
        FxKind::MultibandCompressor => multiband(fx, sample_rate),
        FxKind::SurroundReverb => surround_reverb(fx, sample_rate),
        FxKind::EnhanceSpeech => enhance_speech(fx, sample_rate),
        _ => None,
    }
}

/// 이 묶음의 효과가 앞당겨 들어야 하는 길이(초, FilmCraft `audio_fx.rs`의 pre-roll). 다른 효과는 0.
pub(super) fn preroll(fx: &Fx) -> f64 {
    match fx.kind {
        FxKind::Dynamics | FxKind::MultibandCompressor => 1.0,
        FxKind::TubeCompressor => 1.5,
        FxKind::VocalEnhancer | FxKind::EnhanceSpeech => 0.3,
        FxKind::NotchFilter
        | FxKind::Distortion
        | FxKind::ClickRemover
        | FxKind::GraphicEq20
        | FxKind::GraphicEq30
        | FxKind::FftFilter => 0.12,
        // 되먹임이 −60 dB로 줄어드는 길이(1초까지). FilmCraft는 0.12초지만 강도 100 %의 플랜저는 0.7초쯤 울린다.
        FxKind::ChorusFlanger => {
            let (delay, g) = if fx.value(0) == 1 {
                (0.005, 0.95 * fx.real(3) / 100.0)
            } else {
                (0.035, 0.6 * fx.real(3) / 100.0)
            };
            if g <= 0.0 {
                0.12
            } else {
                (delay * 3.0 / -g.log10()).clamp(0.12, 1.0)
            }
        }
        FxKind::SurroundReverb => (fx.real(2) + fx.real(3) / 1000.0).clamp(0.12, 8.0),
        _ => 0.0,
    }
}

/// dB → 크기(필터 인자).
fn gain(db: f64) -> String {
    num(10f64.powf(db / 20.0))
}

/// 노치 필터(FilmCraft `NotchFilter`): 켠 노치마다 FilmCraft의 컷 필터(1 + (g − 1)·대역 통과)를 잇는다. 컷은 같은
/// 주파수·게인의 피킹 필터에서 Q를 10^(−게인/40)배 한 것과 같다(계수가 같다).
fn notch(fx: &Fx, sample_rate: u32) -> Option<String> {
    let q = [8.0, 20.0, 50.0][fx.value(18) as usize];
    let filters: Vec<String> = (0..6)
        .filter(|k| fx.value(3 * k) == 1 && fx.real(3 * k + 2) < 0.0)
        .map(|k| {
            let g = fx.real(3 * k + 2);
            format!(
                "equalizer=f={}:t=q:w={}:g={}:precision=f64",
                num(nyquist(fx.real(3 * k + 1), sample_rate)),
                num(q * 10f64.powf(-g / 40.0)),
                num(g)
            )
        })
        .collect();
    (!filters.is_empty()).then(|| filters.join(","))
}

/// 왜곡(FilmCraft `Distortion`): 곡선(d·x + 비대칭) − 곡선(비대칭), 20 Hz 직류 차단, 톤(한 극 로우패스), 원래
/// 소리와 믹스만큼 섞는다(출력 게인은 젖은 소리에만).
fn distortion(fx: &Fx, sample_rate: u32) -> Option<String> {
    let mix = fx.real(5) / 100.0;
    if mix <= 0.0 {
        return None;
    }
    let drive = num(10f64.powf(fx.real(0) / 20.0));
    let bias = 0.5 * fx.real(2) / 100.0;
    let b = num(bias);
    let expr = match fx.value(1) {
        1 => format!("clip({drive}*val(ch)+{b},-1,1)-({})", num(bias.clamp(-1.0, 1.0))),
        2 => {
            let tube = |v: f64| if v >= 0.0 { v.tanh() } else { (1.6 * v).tanh() / 1.6 };
            format!(
                "st(0,{drive}*val(ch)+{b});if(gte(ld(0),0),tanh(ld(0)),tanh(1.6*ld(0))/1.6)-({})",
                num(tube(bias))
            )
        }
        3 => format!("sin({drive}*val(ch)+{b})-({})", num(bias.sin())),
        _ => format!("tanh({drive}*val(ch)+{b})-({})", num(bias.tanh())),
    };
    // 직류 차단 y = x − x₁ + R·y₁, R = 1 − 2π·20/샘플 레이트.
    let r = 1.0 - 2.0 * std::f64::consts::PI * 20.0 / f64::from(sample_rate);
    let mut wet = format!(
        "aeval=exprs='{expr}':c=same,biquad=b0=1:b1=-1:b2=0:a0=1:a1={:.17e}:a2=0:precision=f64",
        -r
    );
    let tone = fx.real(3);
    if tone < 19_999.0 {
        wet.push_str(&format!(",lowpass=f={}:p=1", num(nyquist(tone, sample_rate))));
    }
    let out = mix * 10f64.powf(fx.real(4) / 20.0);
    if mix >= 1.0 {
        return Some(format!("aformat=channel_layouts=stereo,{wet},volume={}", num(out)));
    }
    let p = label();
    Some(format!(
        "aformat=channel_layouts=stereo,asplit=2[{p}d][{p}w];[{p}w]{wet}[{p}y];\
         [{p}d][{p}y]amix=inputs=2:weights='{} {}':normalize=0",
        num(1.0 - mix),
        num(out)
    ))
}

/// 보컬 향상(FilmCraft `VocalEnhancer`): 모드마다 정해진 EQ, 목소리 모드는 그 뒤에 −18 dB 2:1 압축(어택 5 ms,
/// 릴리스 150 ms).
fn vocal_enhancer(fx: &Fx, sample_rate: u32) -> String {
    let f = |hz: f64| num(nyquist(hz, sample_rate));
    let (hp, mud, presence, shelf) = match fx.value(0) {
        0 => (80.0, (250.0, 1.0, -3.0), (3000.0, 1.0, 3.0), Some(1.5)),
        1 => (120.0, (400.0, 1.0, -2.0), (5000.0, 1.0, 3.0), Some(2.0)),
        _ => (40.0, (1500.0, 0.7, -4.0), (3500.0, 1.0, -2.0), None),
    };
    let mut filters = vec![
        "aformat=channel_layouts=stereo".to_string(),
        format!("highpass=f={}:p=2:t=q:w=0.707", f(hp)),
    ];
    for (hz, q, g) in [mud, presence] {
        filters.push(format!("equalizer=f={}:t=q:w={}:g={}", f(hz), num(q), num(g)));
    }
    if let Some(g) = shelf {
        filters.push(format!("highshelf=f={}:t=q:w=0.707:g={}", f(10_000.0), num(g)));
        filters.push(format!(
            "acompressor=threshold={}:ratio=2:knee=1:attack={}:release={}:makeup=1:detection=peak:link=maximum",
            gain(-18.0),
            num(compressor_ms(5.0, 2000.0)),
            num(compressor_ms(150.0, 9000.0))
        ));
    }
    filters.join(",")
}

/// 자동 클릭 제거(FilmCraft `ClickRemover`): 1152 샘플 창(겹침 640/1152), 복잡도에 따른 AR 차수, 문턱 4 + 0.2 ×
/// 임계값(× 잔차의 크기), 4 샘플 안의 클릭은 하나로. FFmpeg의 `adeclick`은 같은 모델이지만 보간 방식이 다르다.
/// `adeclick`의 묶음 폭(b)은 문서와 달리 창의 천분율이다(9.1에서 잰 것: 백분율로 주면 0 샘플이 되어 고치지 못한다).
fn click_remover(fx: &Fx, sample_rate: u32) -> String {
    let order = (8.0 + 24.0 * (fx.real(1) - 1.0) / 99.0).round();
    format!(
        "adeclick=w={}:o=55.6:a={}:t={}:b={}:m=s",
        num((1_152_000.0 / f64::from(sample_rate)).clamp(10.0, 100.0)),
        num(100.0 * order / 1152.0),
        num(4.0 + 0.2 * fx.real(0)),
        num(4000.0 / 1152.0)
    )
}

/// 진공관 모델 컴프레서(FilmCraft `TubeCompressor`): RMS 감지, 10 dB 폭의 무릎, 그 뒤 tanh(0.5·x)/0.5 포화와 출력
/// 게인. 소리에 따라 바뀌는 릴리스는 FFmpeg에 없다.
fn tube_compressor(fx: &Fx) -> String {
    let mut chain = format!(
        "acompressor=threshold={}:ratio={}:knee={}:attack={}:release={}:makeup=1:detection=rms:link=maximum,\
         aeval=exprs='tanh(0.5*val(ch))/0.5':c=same",
        gain(fx.real(0)),
        num(fx.real(1).clamp(1.0, 20.0)),
        num(10f64.powf(10.0 / 20.0)),
        num(compressor_ms(fx.real(2), 2000.0)),
        num(compressor_ms(fx.real(3), 9000.0))
    );
    if fx.real(4) != 0.0 {
        chain.push_str(&format!(",volume={}dB", num(fx.real(4))));
    }
    chain
}

/// 그래픽 이퀄라이저 20밴드의 주파수(FilmCraft `GEQ20_FREQS`).
pub(super) const GEQ20: [f64; 20] = [
    31.5, 44.0, 63.0, 88.0, 125.0, 177.0, 250.0, 355.0, 500.0, 710.0, 1000.0, 1400.0, 2000.0, 2800.0, 4000.0, 5600.0,
    8000.0, 11_200.0, 16_000.0, 22_400.0,
];
/// 그래픽 이퀄라이저 30밴드의 주파수(FilmCraft `GEQ30_FREQS`).
pub(super) const GEQ30: [f64; 30] = [
    25.0, 31.5, 40.0, 50.0, 63.0, 80.0, 100.0, 125.0, 160.0, 200.0, 250.0, 315.0, 400.0, 500.0, 630.0, 800.0, 1000.0,
    1250.0, 1600.0, 2000.0, 2500.0, 3150.0, 4000.0, 5000.0, 6300.0, 8000.0, 10_000.0, 12_500.0, 16_000.0, 20_000.0,
];

/// 그래픽 이퀄라이저: 밴드마다 `octaves` 옥타브 폭의 피킹(FilmCraft는 Q를 f32로 둔다), 그 뒤 마스터 게인. 0 dB인
/// 밴드는 그대로라 빼고, 나이퀴스트에 닿는 밴드는 빼지 않고 0.49 × 샘플 레이트로 맞춘다.
fn graphic_eq(fx: &Fx, sample_rate: u32, freqs: &[f64], octaves: f64) -> Option<String> {
    let p = 2f64.powf(octaves);
    let q = f64::from((p.sqrt() / (p - 1.0)) as f32);
    let mut filters: Vec<String> = freqs
        .iter()
        .enumerate()
        .filter(|(i, _)| fx.value(*i) != 0)
        .map(|(i, f)| {
            format!(
                "equalizer=f={}:t=q:w={q:.9}:g={}",
                num(nyquist(*f, sample_rate)),
                num(fx.real(i))
            )
        })
        .collect();
    let master = fx.real(freqs.len());
    if master != 0.0 {
        filters.push(format!("volume={}dB", num(master)));
    }
    (!filters.is_empty()).then(|| filters.join(","))
}

/// FFT 필터(FilmCraft `FftFilter`): 점 여덟 개를 잇는 곡선(로그 주파수에서 선형이나 부드러운 계단, 끝점 밖은
/// 평평하다)의 게인을 주파수 칸마다 곱한다. 같은 STFT(창 2048–8192, 75 % 겹침)이고, `afftfilt`가 늦추는 창의 3/4는
/// 뒤를 그만큼 채운 뒤 앞을 버려 되돌린다.
fn fft_filter(fx: &Fx, sample_rate: u32) -> Option<String> {
    if (0..8).all(|k| fx.value(2 * k + 1) == 0) {
        return None;
    }
    let mut points: Vec<(f64, f64)> = (0..8).map(|k| (fx.real(2 * k), fx.real(2 * k + 1))).collect();
    points.sort_by(|a, b| a.0.total_cmp(&b.0));
    let smooth = fx.value(16) == 1;
    // 주파수는 ld(0). 뒤의 구간부터 안쪽으로 감싼다(너비가 0인 구간에는 닿지 않는다).
    let mut curve = num(points[7].1);
    for pair in points.windows(2).rev() {
        let ((f0, g0), (f1, g1)) = (pair[0], pair[1]);
        if f1 <= f0 {
            continue;
        }
        if g1 == g0 {
            curve = format!("if(lte(ld(0),{}),{},{curve})", num(f1), num(g0));
            continue;
        }
        let t = format!("log(ld(0)/{})*{}", num(f0), num(1.0 / (f1 / f0).ln()));
        let t = if smooth {
            format!("(st(1,{t});ld(1)*ld(1)*(3-2*ld(1)))")
        } else {
            format!("({t})")
        };
        curve = format!("if(lte(ld(0),{}),{}+{}*{t},{curve})", num(f1), num(g0), num(g1 - g0));
    }
    curve = format!("if(lte(ld(0),{}),{},{curve})", num(points[0].0), num(points[0].1));
    let n: u32 = match sample_rate {
        0..=50_000 => 2048,
        50_001..=100_000 => 4096,
        _ => 8192,
    };
    let g = format!(
        "st(0,max(b*{},1));pow(10,({curve})/20)",
        num(f64::from(sample_rate) / f64::from(n))
    );
    let lag = n * 3 / 4;
    Some(format!(
        "apad=pad_len={lag},afftfilt=win_size={n}:win_func=hann:overlap=0.75:real='re*({g})':imag='im*({g})',\
         asetpts=N/SR/TB,atrim=start_sample={lag}"
    ))
}

/// 코러스/플랜저(FilmCraft `ChorusFlanger`). FFmpeg `flanger`의 출력은 F = x/2 + y·(1 − g)/2(너비 100 %, g는
/// 되먹임)이므로, 원래 소리와 함께 모아 `pan`으로 (1 − m)·x + m·y를 만든다(m은 믹스). 코러스는 LFO를 ⅓ 주기씩 어긋낸
/// 세 목소리의 평균이다: 앞에 무음을 그만큼 붙여 LFO를 앞당기고 그 앞을 버린다. 트랜지언스는 FFmpeg에 없다.
fn chorus_flanger(fx: &Fx, sample_rate: u32) -> Option<String> {
    let mix = fx.real(5) / 100.0;
    if mix <= 0.0 {
        return None;
    }
    let (width, intensity) = (fx.real(2) / 100.0, fx.real(3) / 100.0);
    let speed = fx.real(1).max(0.1);
    let flanger = fx.value(0) == 1;
    let (g, voices): (f64, usize) = if flanger {
        (0.95 * intensity, 1)
    } else {
        (0.6 * intensity, 3)
    };
    // FilmCraft는 지연선에 쓰기 전에 읽어 한 샘플 더 늦으므로 지연에 한 샘플을 더한다(되먹임 고리는 한 샘플
    // 길어진다).
    let one = 1000.0 / f64::from(sample_rate);
    let voice = if flanger {
        format!(
            "flanger=delay={}:depth={}:regen={}:width=100:speed={}:shape=triangular:phase=25:interp=linear",
            num(0.3 + one),
            num(4.7 * width),
            num(95.0 * intensity),
            num(speed)
        )
    } else {
        // FFmpeg의 깊이는 10 ms까지라 너비 50 % 넘게는 그만큼에서 멈춘다.
        format!(
            "flanger=delay={}:depth={}:regen={}:width=100:speed={}:shape=sinusoidal:phase=25:interp=linear",
            num(15.0 + one),
            num((20.0 * width).min(10.0)),
            num(60.0 * intensity),
            num(speed)
        )
    };
    let a = 1.0 - mix - mix / (1.0 - g);
    let b = 2.0 * mix / (voices as f64 * (1.0 - g));
    let p = label();
    let mut parts = vec![format!(
        "aformat=channel_layouts=stereo,asplit={}[{p}x]{}",
        voices + 1,
        (0..voices).map(|v| format!("[{p}v{v}]")).collect::<String>()
    )];
    for v in 0..voices {
        let pad = (f64::from(sample_rate) * v as f64 / (3.0 * speed)).round() as u64;
        parts.push(if pad == 0 {
            format!("[{p}v{v}]{voice}[{p}f{v}]")
        } else {
            format!(
                "[{p}v{v}]adelay=delays={pad}S:all=1,{voice},atrim=start_sample={pad},asetpts=PTS-{pad}/SR/TB[{p}f{v}]"
            )
        });
    }
    // 모은 채널: 원래 소리(0, 1), 목소리 v(2 + 2v, 3 + 2v).
    let side = |c: usize| {
        let names: Vec<String> = (0..=voices).map(|v| format!("c{}", 2 * v + c)).collect();
        let terms: Vec<(f64, &str)> = names
            .iter()
            .enumerate()
            .map(|(i, n)| (if i == 0 { a } else { b }, n.as_str()))
            .collect();
        super::mix_terms(&terms)
    };
    parts.push(format!(
        "[{p}x]{}amerge=inputs={},pan=stereo|c0={}|c1={}",
        (0..voices).map(|v| format!("[{p}f{v}]")).collect::<String>(),
        voices + 1,
        side(0),
        side(1)
    ));
    Some(parts.join(";"))
}

/// 리미터: 소리를 임계값만큼 키워 0 dBFS에서 누르고 되돌린 뒤(`alimiter`의 문턱은 −24 dB까지라), 넘치는 것을
/// 임계값에서 자른다(소프트 클립이면 임계값의 반부터 둥글게, FilmCraft `soft_clip`).
fn limiter(threshold_db: f64, release_ms: f64, soft: bool) -> String {
    let up = 10f64.powf(-threshold_db / 20.0);
    let limit = 10f64.powf(threshold_db / 20.0);
    let clip = if soft {
        let k = num(limit / 2.0);
        format!(
            "aeval=exprs='st(0,abs(val(ch)));if(lte(ld(0),{k}),val(ch),(st(1,min((ld(0)-{k})/(2*{k}),1));\
             sgn(val(ch))*({k}+{k}*(2*ld(1)-ld(1)*ld(1)))))':c=same"
        )
    } else {
        format!("asoftclip=type=hard:threshold={}", num(limit))
    };
    format!(
        "alimiter=level_in={}:level_out={}:limit=1:attack=0.1:release={}:level=0:latency=1,{clip}",
        num(up),
        num(1.0 / up),
        num(release_ms.clamp(1.0, 8000.0))
    )
}

/// 다이내믹(FilmCraft `DynamicsRack`): 켠 단계를 FilmCraft의 순서(게이트 → 익스팬더 → 컴프레서 → 리미터)로 잇고,
/// 출력 게인과 메이크업을 끝에 더한다. 게이트의 홀드는 FFmpeg에 없다.
fn dynamics(fx: &Fx) -> Option<String> {
    let on = |i: usize| fx.value(i) == 1;
    let mut stages = Vec::new();
    if on(0) {
        stages.push(format!(
            "agate=threshold={}:range=0.0001:ratio=9000:knee=1:attack={}:release={}:detection=peak:link=maximum",
            gain(fx.real(1)),
            num(compressor_ms(fx.real(2), 9000.0)),
            num(compressor_ms(fx.real(3), 9000.0))
        ));
    }
    if on(12) && fx.real(14) > 1.0 {
        // 줄일 때 1 ms, 되돌릴 때 80 ms(게이트에서는 열 때가 어택이다), 최대 −60 dB.
        stages.push(format!(
            "agate=threshold={}:range=0.001:ratio={}:knee=1:attack={}:release={}:detection=peak:link=maximum",
            gain(fx.real(13)),
            num(fx.real(14)),
            num(compressor_ms(80.0, 9000.0)),
            num(compressor_ms(1.0, 9000.0))
        ));
    }
    let (threshold, ratio) = (fx.real(6), fx.real(7));
    if on(5) && ratio > 1.0 {
        stages.push(format!(
            "acompressor=threshold={}:ratio={}:knee=1:attack={}:release={}:makeup=1:detection=peak:link=maximum",
            gain(threshold),
            num(ratio.min(20.0)),
            num(compressor_ms(fx.real(8), 2000.0)),
            num(compressor_ms(fx.real(9), 9000.0))
        ));
    }
    if on(15) {
        stages.push(limiter(fx.real(16), fx.real(17), on(18)));
    }
    let makeup = if on(5) {
        fx.real(11)
            + if on(10) {
                -0.5 * threshold * (1.0 - 1.0 / ratio.max(1.0))
            } else {
                0.0
            }
    } else {
        0.0
    };
    let out = fx.real(19) + makeup;
    if out != 0.0 {
        stages.push(format!("volume={}dB", num(out)));
    }
    (!stages.is_empty()).then(|| stages.join(","))
}

/// 멀티밴드 컴프레서(FilmCraft `MultibandCompressor`): LR4 크로스오버 셋(올패스로 맞춰 더하면 평평하다)으로 나눈
/// 네 밴드를 따로 압축하고 게인을 곱해 더한 뒤, 출력 게인과 리미터. 솔로가 있으면 솔로가 아닌 밴드는 빠지고,
/// 바이패스한 밴드는 그대로 더한다. 채널 연결을 끄면 채널마다 따로 압축한다.
fn multiband(fx: &Fx, sample_rate: u32) -> Option<String> {
    let band = |k: usize, i: usize| 3 + 7 * k + i;
    let any_solo = (0..4).any(|k| fx.value(band(k, 5)) == 1);
    let (output, limit_on, link) = (fx.real(31), fx.value(32) == 1, fx.value(35) == 1);
    let idle = |k: usize| fx.value(band(k, 6)) == 1 || (fx.real(band(k, 1)) <= 1.0 && fx.value(band(k, 4)) == 0);
    if !limit_on && output == 0.0 && !any_solo && (0..4).all(idle) {
        return None;
    }
    // 크로스오버는 25 %씩 벌리고 0.45 × 샘플 레이트 아래로 둔다(FilmCraft와 같다).
    let a = fx.real(0);
    let mut b = fx.real(1).max(1.25 * a);
    let c = fx.real(2).max(1.25 * b).min(0.45 * f64::from(sample_rate));
    b = b.min(c / 1.25);
    let p = label();
    let mut parts = vec![format!(
        "aformat=channel_layouts=stereo,acrossover=split={} {} {}:order=4th:precision=double[{p}b0][{p}b1][{p}b2][{p}b3]",
        num(a),
        num(b),
        num(c)
    )];
    let mut kept = Vec::new();
    for k in 0..4 {
        if any_solo && fx.value(band(k, 5)) == 0 {
            parts.push(format!("[{p}b{k}]anullsink"));
            continue;
        }
        kept.push(k);
        let ratio = fx.real(band(k, 1));
        let mut filters = Vec::new();
        if fx.value(band(k, 6)) == 0 {
            if ratio > 1.0 {
                let compressor = format!(
                    "acompressor=threshold={}:ratio={}:knee=1:attack={}:release={}:makeup=1:detection=peak:link=maximum",
                    gain(fx.real(band(k, 0))),
                    num(ratio.min(20.0)),
                    num(compressor_ms(fx.real(band(k, 2)), 2000.0)),
                    num(compressor_ms(fx.real(band(k, 3)), 9000.0))
                );
                filters.push(if link {
                    compressor
                } else {
                    format!(
                        "channelsplit=channel_layout=stereo[{p}l{k}][{p}r{k}];[{p}l{k}]{compressor}[{p}cl{k}];\
                         [{p}r{k}]{compressor}[{p}cr{k}];[{p}cl{k}][{p}cr{k}]join=inputs=2:channel_layout=stereo"
                    )
                });
            }
            if fx.value(band(k, 4)) != 0 {
                filters.push(format!("volume={}dB", num(fx.real(band(k, 4)))));
            }
        }
        if filters.is_empty() {
            filters.push("anull".into());
        }
        parts.push(format!("[{p}b{k}]{}[{p}q{k}]", filters.join(",")));
    }
    let mut tail = format!(
        "{}amix=inputs={}:normalize=0",
        kept.iter().map(|k| format!("[{p}q{k}]")).collect::<String>(),
        kept.len()
    );
    if output != 0.0 {
        tail.push_str(&format!(",volume={}dB", num(output)));
    }
    if limit_on {
        tail.push(',');
        tail.push_str(&limiter(fx.real(33), fx.real(34), false));
    }
    parts.push(tail);
    Some(parts.join(";"))
}

/// 서라운드 리버브(FilmCraft `SurroundReverb`): 가운데(두 채널의 평균)에 대한 임펄스 응답(센터 입력만큼의 FDN 잔향,
/// 초기 반사, 저주파·고주파 차단, 너비)으로 컨볼루션한 젖은 소리 × 웻과 원래 소리 × 드라이의 합.
fn surround_reverb(fx: &Fx, sample_rate: u32) -> Option<String> {
    let (dry, wet) = (fx.real(9) / 100.0, fx.real(10) / 100.0);
    if wet <= 0.0 {
        return (dry != 1.0).then(|| format!("volume={}", num(dry)));
    }
    let values: Vec<i32> = (0..9).map(|i| fx.value(i)).collect();
    let name = format!(
        "{}surround-{:016x}.wav",
        crate::hdr::FX_PREFIX,
        hash_of((values, sample_rate))
    );
    let r = |i: usize| fx.real(i) as f32;
    let ir = || {
        crate::reverb::surround(
            crate::reverb::Surround {
                centre: r(0) / 100.0,
                room: r(1),
                decay: r(2),
                predelay: r(3),
                damping: r(4),
                early: r(5) / 100.0,
                low_cut: r(6),
                high_cut: r(7),
                width: r(8) / 100.0,
            },
            sample_rate,
        )
    };
    let seconds = crate::reverb::surround_seconds(fx.real(2), fx.real(3));
    Some(convolved(&name, ir, seconds, sample_rate, (dry, wet)))
}

/// 음성 향상(FilmCraft `SpeechEnhance`): EQ(80 Hz 하이패스, 탁한 대역 −3 dB, 존재감 +4 dB, 10 kHz +2 dB 셸프), −50 dB
/// 아래를 줄이는 익스팬더, −24 dB 3:1 컴프레서, +3 dB, 그리고 원래 소리와 믹스만큼 섞는다.
fn enhance_speech(fx: &Fx, sample_rate: u32) -> Option<String> {
    let mix = fx.real(0) / 100.0;
    if mix <= 0.0 {
        return None;
    }
    let f = |hz: f64| num(nyquist(hz, sample_rate));
    let (mud, presence) = if fx.value(1) == 1 {
        (350.0, 4000.0)
    } else {
        (250.0, 2500.0)
    };
    let wet = format!(
        "highpass=f={}:p=2:t=q:w=0.707107,equalizer=f={}:t=q:w=1:g=-3,equalizer=f={}:t=q:w=1:g=4,\
         highshelf=f={}:t=q:w=0.707107:g=2,agate=threshold={}:ratio=3:range={}:attack={}:release={}:knee=1:\
         detection=rms:link=maximum,acompressor=threshold={}:ratio=3:attack={}:release={}:knee={}:detection=rms:\
         link=maximum:makeup=1,volume=3dB",
        f(80.0),
        f(mud),
        f(presence),
        f(10_000.0),
        gain(-50.0),
        gain(-18.0),
        num(compressor_ms(3.0, 9000.0)),
        num(compressor_ms(30.0, 9000.0)),
        gain(-24.0),
        num(compressor_ms(3.0, 2000.0)),
        num(compressor_ms(120.0, 9000.0)),
        gain(6.0)
    );
    if mix >= 1.0 {
        return Some(format!("aformat=channel_layouts=stereo,{wet}"));
    }
    let p = label();
    Some(format!(
        "aformat=channel_layouts=stereo,asplit=2[{p}d][{p}w];[{p}w]{wet}[{p}e];\
         [{p}d][{p}e]amix=inputs=2:weights='{} {}':normalize=0",
        num(1.0 - mix),
        num(mix)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `kind`의 기본값에서 `changes`(자리, 값)만 바꾼 효과의 필터.
    fn chain(kind: FxKind, changes: &[(usize, i32)], sample_rate: u32) -> Option<String> {
        let mut fx = Fx::new(kind);
        for (i, v) in changes {
            fx.values[*i] = *v;
        }
        audio(&fx, sample_rate)
    }

    /// 두 채널이 `expr`(`aevalsrc` 식)인 0.5초 소리에 `chain`을 건 결과(LUT 폴더에서 FFmpeg를 돌린다).
    fn through(chain: &str, expr: &str, sample_rate: u32) -> Vec<f32> {
        let tools = katarina_testkit::tools();
        let source = format!("aevalsrc='{expr}|{expr}':s={sample_rate}:d=0.5");
        std::fs::create_dir_all(crate::hdr::lut_dir()).unwrap();
        katarina_testkit::f32_samples(&katarina_testkit::run(
            std::process::Command::new(&tools.ffmpeg)
                .current_dir(crate::hdr::lut_dir())
                .args(["-hide_banner", "-loglevel", "error", "-f", "lavfi", "-i", &source])
                .args(["-filter_complex", &format!("[0]{chain}[out]"), "-map", "[out]"])
                .args(["-f", "f32le", "pipe:1"]),
        ))
    }

    #[test]
    fn every_default_chain_runs_and_keeps_the_length() {
        for kind in FxKind::ALL.into_iter().filter(|k| k.is_audio()) {
            let Some(chain) = chain(kind, &[], 48_000) else {
                continue;
            };
            let out = through(&chain, "0.3*sin(2*PI*440*t)+0.05*random(0)", 48_000);
            // 효과는 길이를 바꾸지 않는다(FFT 필터의 늦음도, 코러스의 앞 무음도 되돌린다).
            assert_eq!(out.len(), 48_000, "{kind:?}: {chain}");
            assert!(out.iter().all(|v| v.is_finite()), "{kind:?}");
        }
    }

    #[test]
    fn notch_filter_turns_filmcrafts_cut_into_a_narrower_peak() {
        assert_eq!(chain(FxKind::NotchFilter, &[], 48_000), None);
        // 꺼진 노치나 0 dB 노치는 빠진다.
        assert_eq!(chain(FxKind::NotchFilter, &[(3, 1), (5, 0)], 48_000), None);
        // 1 kHz, −30 dB, 좁게(Q 8): Q' = 8 × 10^(30/40) = 44.99.
        assert_eq!(
            chain(FxKind::NotchFilter, &[(0, 1), (1, 1000)], 48_000).unwrap(),
            "equalizer=f=1000.000000:t=q:w=44.987306:g=-30.000000:precision=f64"
        );
        // 매우 좁음(Q 50) −90 dB, 20 kHz는 0.49 × 22.05 kHz로.
        let two = chain(
            FxKind::NotchFilter,
            &[(0, 1), (15, 1), (16, 20_000), (17, -900), (18, 2)],
            22_050,
        )
        .unwrap();
        assert!(
            two.ends_with(",equalizer=f=10804.500000:t=q:w=8891.397050:g=-90.000000:precision=f64"),
            "{two}"
        );
    }

    #[test]
    fn distortion_subtracts_the_shaped_bias_and_blocks_dc() {
        let soft = chain(FxKind::Distortion, &[], 48_000).unwrap();
        assert!(
            soft.starts_with("aformat=channel_layouts=stereo,aeval=exprs='tanh(3.981072*val(ch)+0.000000)-(0.000000)'")
        );
        assert!(
            soft.contains(":a1=-9.97382006") && soft.ends_with(",volume=1.000000"),
            "{soft}"
        );
        // 비대칭 100 %(b = 0.5), 진공관, 톤 5 kHz, 믹스 40 %, 출력 +6 dB.
        let tube = chain(
            FxKind::Distortion,
            &[(1, 2), (2, 100), (3, 5000), (4, 60), (5, 40)],
            48_000,
        )
        .unwrap();
        assert!(
            tube.contains("if(gte(ld(0),0),tanh(ld(0)),tanh(1.6*ld(0))/1.6)-(0.462117)"),
            "{tube}"
        );
        assert!(tube.contains(",lowpass=f=5000.000000:p=1[") && tube.contains("weights='0.600000 0.798105'"));
        assert!(
            chain(FxKind::Distortion, &[(1, 3)], 48_000)
                .unwrap()
                .contains("sin(3.981072*val(ch)")
        );
        assert_eq!(chain(FxKind::Distortion, &[(5, 0)], 48_000), None);
    }

    #[test]
    fn voice_effects_use_filmcrafts_fixed_settings() {
        let male = chain(FxKind::VocalEnhancer, &[], 48_000).unwrap();
        assert_eq!(
            male,
            "aformat=channel_layouts=stereo,highpass=f=80.000000:p=2:t=q:w=0.707,\
             equalizer=f=250.000000:t=q:w=1.000000:g=-3.000000,equalizer=f=3000.000000:t=q:w=1.000000:g=3.000000,\
             highshelf=f=10000.000000:t=q:w=0.707:g=1.500000,acompressor=threshold=0.125893:ratio=2:knee=1:\
             attack=20.000000:release=600.000000:makeup=1:detection=peak:link=maximum"
        );
        // 음악은 압축하지 않고 셸프도 없다. 22.05 kHz에서는 10 kHz 셸프를 0.49 × 샘플 레이트로.
        let music = chain(FxKind::VocalEnhancer, &[(0, 2)], 48_000).unwrap();
        assert!(!music.contains("acompressor") && !music.contains("highshelf"));
        assert!(
            chain(FxKind::VocalEnhancer, &[(0, 1)], 16_000)
                .unwrap()
                .contains("highshelf=f=7840.000000")
        );

        let speech = chain(FxKind::EnhanceSpeech, &[], 48_000).unwrap();
        assert!(!speech.contains("amix") && speech.ends_with(",volume=3dB"), "{speech}");
        assert!(speech.contains("agate=threshold=0.003162:ratio=3:range=0.125893:attack=12.000000:release=120.000000"));
        assert!(
            speech.contains("acompressor=threshold=0.063096:ratio=3:attack=12.000000:release=480.000000:knee=1.995262")
        );
        let high = chain(FxKind::EnhanceSpeech, &[(0, 250), (1, 1)], 48_000).unwrap();
        assert!(high.contains("equalizer=f=350.000000") && high.contains("equalizer=f=4000.000000"));
        assert!(high.contains("weights='0.750000 0.250000'"));
        assert_eq!(chain(FxKind::EnhanceSpeech, &[(0, 0)], 48_000), None);
    }

    #[test]
    fn click_remover_scales_filmcrafts_window_to_the_sample_rate() {
        // 48 kHz: 1152 샘플 = 24 ms, 복잡도 16 → AR 12차(1.04 %), 임계값 30 → 10, 4 샘플(3.47 ‰).
        assert_eq!(
            chain(FxKind::ClickRemover, &[], 48_000).unwrap(),
            "adeclick=w=24.000000:o=55.6:a=1.041667:t=10.000000:b=3.472222:m=s"
        );
        assert!(
            chain(FxKind::ClickRemover, &[(0, 100), (1, 100)], 96_000)
                .unwrap()
                .starts_with("adeclick=w=12.000000:o=55.6:a=2.777778:t=24.000000")
        );
    }

    #[test]
    fn compressors_scale_filmcrafts_times_and_cap_the_ratio() {
        assert_eq!(
            chain(FxKind::TubeCompressor, &[(1, 300), (4, -30)], 48_000).unwrap(),
            "acompressor=threshold=0.100000:ratio=20.000000:knee=3.162278:attack=40.000000:release=400.000000:\
             makeup=1:detection=rms:link=maximum,aeval=exprs='tanh(0.5*val(ch))/0.5':c=same,volume=-3.000000dB"
        );
        // 다이내믹 기본값은 컴프레서(−20 dB, 2:1)뿐이다. 비율 1이고 다른 단계가 없으면 그대로다.
        assert_eq!(
            chain(FxKind::Dynamics, &[], 48_000).unwrap(),
            "acompressor=threshold=0.100000:ratio=2.000000:knee=1:attack=40.000000:release=400.000000:makeup=1:\
             detection=peak:link=maximum"
        );
        assert_eq!(chain(FxKind::Dynamics, &[(7, 10)], 48_000), None);
        // 순서는 게이트 → 익스팬더 → 컴프레서 → 리미터 → 출력 게인(자동 메이크업 +5 dB 포함).
        let all = chain(
            FxKind::Dynamics,
            &[(0, 1), (12, 1), (15, 1), (16, -60), (10, 1), (19, 10)],
            48_000,
        )
        .unwrap();
        let at = |s: &str| all.find(s).unwrap_or_else(|| panic!("{s}: {all}"));
        assert!(at("agate=threshold=0.003162:range=0.0001") < at("agate=threshold=0.001000:range=0.001"));
        assert!(at("range=0.001:ratio=2") < at("acompressor") && at("acompressor") < at("alimiter"));
        assert!(all.contains("alimiter=level_in=1.995262:level_out=0.501187:limit=1:attack=0.1:release=50.000000"));
        assert!(all.contains("asoftclip=type=hard:threshold=0.501187") && all.ends_with(",volume=6.000000dB"));
        let soft = chain(FxKind::Dynamics, &[(15, 1), (18, 1)], 48_000).unwrap();
        assert!(soft.contains("if(lte(ld(0),0.445625),val(ch),"), "{soft}");
    }

    #[test]
    fn multiband_compressor_drops_soloed_out_bands_and_spaces_the_crossovers() {
        let all = chain(FxKind::MultibandCompressor, &[], 48_000).unwrap();
        assert!(all.starts_with(
            "aformat=channel_layouts=stereo,acrossover=split=120.000000 2000.000000 10000.000000:order=4th"
        ));
        assert_eq!(all.matches("acompressor=threshold=0.125893:ratio=3.000000").count(), 4);
        assert!(all.ends_with("amix=inputs=4:normalize=0"));
        // 비율 1, 게인 0인 밴드뿐이면 그대로다.
        let flat: Vec<(usize, i32)> = (0..4).map(|k| (4 + 7 * k, 10)).collect();
        assert_eq!(chain(FxKind::MultibandCompressor, &flat, 48_000), None);
        // 밴드 2 솔로: 나머지는 버린다. 밴드 2를 바이패스해도 솔로면 그대로 더한다.
        let solo = chain(FxKind::MultibandCompressor, &[(15, 1), (16, 1)], 48_000).unwrap();
        assert_eq!(solo.matches("anullsink").count(), 3);
        assert!(solo.contains("b1]anull[") && solo.contains("amix=inputs=1"), "{solo}");
        // 크로스오버는 25 %씩 벌어지고 0.45 × 샘플 레이트 아래다: 1000, 1250, 8000 → 16 kHz에서 1000, 1250, 7200.
        let tight = chain(FxKind::MultibandCompressor, &[(0, 1000), (1, 100), (2, 8000)], 16_000).unwrap();
        assert!(tight.contains("split=1000.000000 1250.000000 7200.000000"), "{tight}");
        // 채널 연결을 끄면 채널마다 압축한다. 리미터와 출력 게인은 끝에.
        let apart = chain(FxKind::MultibandCompressor, &[(35, 0), (31, 30), (32, 1)], 48_000).unwrap();
        assert_eq!(apart.matches("channelsplit").count(), 4);
        assert!(apart.contains("amix=inputs=4:normalize=0,volume=3.000000dB,alimiter="));
    }

    #[test]
    fn equalizers_clamp_bands_and_skip_flat_ones() {
        assert_eq!(chain(FxKind::GraphicEq20, &[], 48_000), None);
        // 20밴드의 22.4 kHz는 0.49 × 44.1 kHz로, Q는 반 옥타브(FilmCraft의 f32 값).
        assert_eq!(
            chain(FxKind::GraphicEq20, &[(19, 60), (20, -30)], 44_100).unwrap(),
            "equalizer=f=21609.000000:t=q:w=2.871000051:g=6.000000,volume=-3.000000dB"
        );
        assert_eq!(
            chain(FxKind::GraphicEq30, &[(0, -15)], 48_000).unwrap(),
            "equalizer=f=25.000000:t=q:w=4.318472862:g=-1.500000"
        );
        // FFT 필터: 게인이 모두 0이면 그대로. 창은 샘플 레이트에 따라 2048·4096·8192, 늦음(3/4 창)을 되돌린다.
        assert_eq!(chain(FxKind::FftFilter, &[], 48_000), None);
        let fft = chain(FxKind::FftFilter, &[(9, -200)], 48_000).unwrap();
        assert!(fft.starts_with("apad=pad_len=1536,afftfilt=win_size=2048:win_func=hann:overlap=0.75:"));
        assert!(fft.ends_with(",asetpts=N/SR/TB,atrim=start_sample=1536"));
        assert!(fft.contains("st(0,max(b*23.437500,1))") && fft.contains("ld(1)*ld(1)*(3-2*ld(1))"));
        // 같은 게인 사이는 상수다(1.5 kHz와 4 kHz 사이만 곡선이고 나머지는 0).
        assert_eq!(fft.matches("log(ld(0)/").count(), 4, "{fft}");
        let linear = chain(FxKind::FftFilter, &[(9, -200), (16, 0)], 96_000).unwrap();
        assert!(linear.contains("win_size=4096") && !linear.contains("st(1,"));
        assert!(
            chain(FxKind::FftFilter, &[(1, 10)], 192_000)
                .unwrap()
                .contains("win_size=8192")
        );
    }

    #[test]
    fn volume_and_chorus_flanger_chains() {
        assert_eq!(chain(FxKind::Volume, &[], 48_000), None);
        assert_eq!(chain(FxKind::Volume, &[(0, 1), (1, -60)], 48_000), None);
        assert_eq!(
            chain(FxKind::Volume, &[(1, -60)], 48_000).unwrap(),
            "volume=-6.000000dB"
        );
        assert_eq!(chain(FxKind::Volume, &[(1, -960)], 48_000).unwrap(), "volume=0");

        // 플랜저(강도 30 %, 믹스 50 %): g = 0.285, A = 1 − 0.5 − 0.5/0.715, B = 1/0.715.
        let flanger = chain(FxKind::ChorusFlanger, &[(0, 1)], 48_000).unwrap();
        assert!(flanger.contains(
            "flanger=delay=0.320833:depth=2.350000:regen=28.500000:width=100:speed=0.800000:shape=triangular:phase=25"
        ));
        assert!(
            flanger.ends_with("amerge=inputs=2,pan=stereo|c0=-0.199301*c0+1.398601*c2|c1=-0.199301*c1+1.398601*c3"),
            "{flanger}"
        );
        // 코러스: 세 목소리, 둘째·셋째는 0.8 Hz 주기의 ⅓·⅔(20000·40000 샘플)만큼 LFO를 앞당긴다.
        let chorus = chain(FxKind::ChorusFlanger, &[], 48_000).unwrap();
        assert_eq!(
            chorus
                .matches("flanger=delay=15.020833:depth=10.000000:regen=18.000000")
                .count(),
            3
        );
        assert!(chorus.contains("adelay=delays=20000S:all=1,") && chorus.contains("atrim=start_sample=40000,"));
        assert!(chorus.contains("pan=stereo|c0=-0.109756*c0+0.406504*c2+0.406504*c4+0.406504*c6|"));
        assert_eq!(chain(FxKind::ChorusFlanger, &[(5, 0)], 48_000), None);
    }

    #[test]
    fn surround_reverb_convolves_the_middle_with_its_impulse() {
        // 기본값: 드라이 80 %, 웻 30 %.
        let reverb = chain(FxKind::SurroundReverb, &[], 48_000).unwrap();
        let name = reverb
            .split("amovie=filename=")
            .nth(1)
            .unwrap()
            .split('[')
            .next()
            .unwrap();
        assert!(name.starts_with("fx-surround-") && name.ends_with(".wav"));
        assert!(reverb.contains("afir=irnorm=-1:irgain=1:maxir=3[") && reverb.contains("weights='0.800000 0.300000'"));
        // 0.1초의 임펄스(0.5): 그 자리에 0.4, 그 뒤는 웻 × 0.5 × 임펄스 응답.
        let out = through(&reverb, "if(eq(n,4800),0.5,0)", 48_000);
        let ir = crate::reverb::surround(
            crate::reverb::Surround {
                centre: 1.0,
                room: 50.0,
                decay: 1.5,
                predelay: 20.0,
                damping: 40.0,
                early: 0.4,
                low_cut: 20.0,
                high_cut: 12_000.0,
                width: 1.0,
            },
            48_000,
        );
        let mut worst = 0f32;
        for n in 0..(out.len() / 2 - 4800) {
            for c in 0..2 {
                let want = 0.15 * ir[c][n] + if n == 0 { 0.4 } else { 0.0 };
                worst = worst.max((out[2 * (4800 + n) + c] - want).abs());
            }
        }
        assert!(worst < 2e-5, "differs by {worst}");
        // 웻 0이면 드라이만큼 줄이고, 드라이도 100 %면 그대로다.
        assert_eq!(
            chain(FxKind::SurroundReverb, &[(10, 0)], 48_000).unwrap(),
            "volume=0.800000"
        );
        assert_eq!(chain(FxKind::SurroundReverb, &[(9, 100), (10, 0)], 48_000), None);
    }

    #[test]
    fn prerolls_cover_each_effects_memory() {
        let of = |kind: FxKind, changes: &[(usize, i32)]| {
            let mut fx = Fx::new(kind);
            for (i, v) in changes {
                fx.values[*i] = *v;
            }
            preroll(&fx)
        };
        assert_eq!(of(FxKind::TubeCompressor, &[]), 1.5);
        assert_eq!(of(FxKind::Dynamics, &[]), 1.0);
        assert_eq!(of(FxKind::EnhanceSpeech, &[]), 0.3);
        assert_eq!(of(FxKind::Volume, &[]), 0.0);
        // 서라운드: 감쇠 1.5초 + 프리딜레이 20 ms.
        assert!((of(FxKind::SurroundReverb, &[]) - 1.52).abs() < 1e-9);
        // 플랜저 강도 100 %(g 0.95): 5 ms × 3 / 0.0223 = 0.67초. 강도 0은 0.12초.
        assert!((of(FxKind::ChorusFlanger, &[(0, 1), (3, 100)]) - 0.6735).abs() < 0.001);
        assert_eq!(of(FxKind::ChorusFlanger, &[(3, 0)]), 0.12);
    }
}
