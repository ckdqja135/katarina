//! 클립 효과([`katarina_core::Fx`])의 FFmpeg 필터.
//!
//! **비디오 효과**는 원본을 보이는 크기로 바꾼 그림에, 그 크기 그대로(원본 픽셀 단위) 적용한다(FilmCraft
//! `crates/render/src/effects.rs`와 같다). 그림은 투명도가 있는 8비트 RGB(`gbrap`, 곱하지 않은 투명도)이고,
//! 색은 화면에 보이는 값(감마가 걸린 0–255)으로 계산한다. 계산은 FilmCraft의 식을 따른다(밝기·흑백·색조의
//! 휘도는 감마가 걸린 값으로 구하는 점만 다르다).
//!
//! 프레임마다 같은 가림판(자르기, 비네트)은 한 장만 만들어 두고 모든 프레임에 쓴다. 필터 그래프의 라벨은
//! 효과마다 새 번호로 짓는다([`label`]).
//!
//! **오디오 효과**는 클립 조각마다(자른 뒤, 페이드와 볼륨 앞에) 적용한다.

use std::sync::atomic::{AtomicU64, Ordering};

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex};

use katarina_core::grade::{self, GRADE_LUT_SIZE, GradeStep};
use katarina_core::{Fx, FxKind};

mod analysed;
mod echo;
mod follow;
mod geometry;
mod glow;
mod image;
mod motion;
mod sound;
mod text;
mod track;

pub(crate) use analysed::reframe_fill;
pub(crate) use echo::reach as echo_reach;
pub(crate) use track::on_track;

pub(crate) use motion::Clock;

/// 효과를 적용하는 그림의 픽셀 형식.
pub(crate) const WORKING: &str = "format=gbrap";

/// 소수 여섯 자리 숫자(필터 인자).
fn num(v: f64) -> String {
    let v = if v.abs() < 5e-7 { 0.0 } else { v };
    format!("{v:.6}")
}

/// 0xRRGGBB의 세 성분(0–255).
fn rgb(color: i32) -> [f64; 3] {
    [16, 8, 0].map(|shift| f64::from((color >> shift) & 0xFF))
}

/// 필터 그래프 안에서 겹치지 않는 라벨의 앞부분.
fn label() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    format!("fx{}", NEXT.fetch_add(1, Ordering::Relaxed))
}

/// 효과가 필터 그래프에서 파일 이름으로 가리키는 파일(LUT, 임펄스 응답)을 LUT 폴더에 굽는지.
pub(crate) fn bakes_files(kind: FxKind) -> bool {
    matches!(
        kind,
        FxKind::ColorGrading
            | FxKind::UltraKey
            | FxKind::ProcAmp
            | FxKind::StudioReverb
            | FxKind::ConvolutionReverb
            | FxKind::SurroundReverb
            | FxKind::Extract
            | FxKind::AscCdl
            | FxKind::ColorPass
            | FxKind::ColorReplace
            | FxKind::VideoLimiter
            | FxKind::LeaveColor
            | FxKind::ChangeToColor
            | FxKind::ColorBalance
            | FxKind::ThreeWayColorCorrector
            | FxKind::SimpleText
            | FxKind::MetadataBurnIn
            | FxKind::ClipName
            | FxKind::Timecode
    ) || geometry::bakes_files(kind)
        || motion::bakes_files(kind)
        || glow::bakes_files(kind)
}

/// 효과 파일 이름에 넣는 값들의 해시.
fn hash_of(values: impl Hash) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    values.hash(&mut hasher);
    hasher.finish()
}

/// `name`의 3D LUT 파일(빨강이 가장 빨리 바뀌는 `size`³ 격자에서 `f`를 잰 것)을 LUT 폴더에 두고 그것을 적용하는 필터.
/// 파일이 이미 있으면 다시 계산하지 않는다.
fn baked_lut(name: &str, size: usize, f: impl Fn([f32; 3]) -> [f32; 3]) -> String {
    if let Err(e) = crate::hdr::write_lut(name, || grade::cube_text(size, &grade::lattice(size, f))) {
        log::warn!("could not write {name}: {e}");
    }
    format!("lut3d=file={name}:interp=tetrahedral")
}

/// 켜져 있는 비디오 효과들의 필터(쉼표로 이은 것). `size`는 그림의 크기, `flags`는 크기를 바꿀 때의 방식이다.
/// 아무것도 하지 않는 효과는 뺀다. `clock`은 이 그림을 읽는 클립 시계다(효과 목록에 클립 시간으로 움직이는 효과가
/// 있을 때, [`katarina_core::RenderPlan::clocks`]): 효과들 맨 앞에 그 격자를 둔다([`Clock::grid`]).
pub(crate) fn video_chain(fx: &[Fx], size: (u32, u32), flags: &str, clock: Option<&Clock>) -> String {
    let mut filters: Vec<String> = fx
        .iter()
        .filter(|f| f.enabled)
        .filter_map(|f| video(f, size, flags, clock))
        .collect();
    if let Some(clock) = clock.filter(|_| !filters.is_empty()) {
        filters.insert(0, clock.grid());
    }
    filters.join(",")
}

/// 켜져 있는 오디오 효과들의 필터(필터마다 앞에 쉼표). `sample_rate`는 그 자리의 샘플 레이트다. 아무것도 하지
/// 않는 효과는 뺀다.
pub(crate) fn audio_chain(fx: &[Fx], sample_rate: u32) -> String {
    fx.iter()
        .filter(|f| f.enabled)
        .filter_map(|f| audio(f, sample_rate))
        .map(|f| format!(",{f}"))
        .collect()
}

/// 소리 효과가 클립의 앞부분을 먼저 들어야 하는 길이(초): 지연의 메아리, 압축기의 릴리스, 필터가 자리 잡는
/// 시간(FilmCraft `crates/render/src/audio_fx.rs`의 pre-roll과 같다). 재생을 클립 중간에서 시작하거나 클립이
/// 여러 조각으로 나뉘어도 효과가 끊기지 않게 한다.
pub(crate) fn preroll(fx: &[Fx]) -> f64 {
    let echoes = |time: f64, feedback: f64| {
        let feedback = feedback.clamp(0.0, 0.95);
        let repeats = if feedback > 0.001 {
            (-4.0 / feedback.log10()).clamp(1.0, 60.0)
        } else {
            1.0
        };
        time * repeats
    };
    let each = |f: &Fx| match f.kind {
        FxKind::Delay => echoes(f.real(0).max(0.001), f.real(1) / 100.0).min(8.0),
        FxKind::MultitapDelay => (0..4)
            .map(|k| echoes(f.real(k * 3).max(1.0) / 1000.0, f.real(k * 3 + 1) / 100.0))
            .fold(0.0, f64::max)
            .clamp(0.12, 8.0),
        FxKind::DynamicsProcessing | FxKind::SingleBandCompressor => (f.real(3) / 1000.0 * 5.0).clamp(0.05, 3.0),
        FxKind::HardLimiter => (f.real(3) / 1000.0 * 5.0).clamp(0.05, 2.0),
        FxKind::DeNoise => 1.0,
        FxKind::DeHummer | FxKind::Flanger => 0.2,
        FxKind::PitchShifter | FxKind::DeEsser => 0.1,
        FxKind::ParametricEq => 0.12,
        // 잔향이 −60 dB로 줄어드는 길이(FilmCraft는 2.4초에서 자르지만 앞 소리의 꼬리를 다 듣는다).
        FxKind::StudioReverb => (crate::reverb::studio_rt60(f.real(1)) + 0.02).min(8.0),
        FxKind::ConvolutionReverb => (crate::reverb::impulse_rt60(f.value(0) as usize) * 1.1 * f.real(2) / 100.0
            + f.real(5) / 1000.0)
            .clamp(0.12, 4.0),
        FxKind::Bandpass
        | FxKind::Bass
        | FxKind::Treble
        | FxKind::Highpass
        | FxKind::Lowpass
        | FxKind::SimpleNotch
        | FxKind::SimpleEq
        | FxKind::GraphicEq10 => 0.1,
        _ => sound::preroll(f),
    };
    fx.iter().filter(|f| f.enabled).map(each).fold(0.0, f64::max)
}

/// `pan` 필터의 한 출력: 계수와 입력 채널의 합(음수 계수는 빼기로 쓴다).
fn mix_terms(terms: &[(f64, &str)]) -> String {
    let mut out = String::new();
    for (k, (gain, channel)) in terms.iter().enumerate() {
        let sign = if *gain < 0.0 {
            "-"
        } else if k > 0 {
            "+"
        } else {
            ""
        };
        out.push_str(&format!("{sign}{}*{channel}", num(gain.abs())));
    }
    out
}

/// 스테레오 두 출력을 입력 두 채널의 합으로: `[[왼쪽←왼쪽, 왼쪽←오른쪽], [오른쪽←왼쪽, 오른쪽←오른쪽]]`.
fn stereo_matrix(m: [[f64; 2]; 2]) -> String {
    format!(
        "aformat=channel_layouts=stereo,pan=stereo|c0={}|c1={}",
        mix_terms(&[(m[0][0], "c0"), (m[0][1], "c1")]),
        mix_terms(&[(m[1][0], "c0"), (m[1][1], "c1")])
    )
}

/// 효과를 건 그림(`effect`, 그림 하나를 받아 하나를 내는 필터들)을 원래 그림과 `amount`(0–1)만큼 섞는다. 투명도는
/// 원래 그림의 것이다.
fn mixed(effect: &str, amount: f64) -> String {
    if amount >= 1.0 {
        return effect.to_string();
    }
    let p = label();
    let o = num(amount);
    format!(
        "split=2[{p}o][{p}e];[{p}e]{effect}[{p}d];[{p}d][{p}o]blend=c0_opacity={o}:c1_opacity={o}:c2_opacity={o}:c3_opacity=0"
    )
}

/// 그림의 투명도에 `mask`(그림 하나를 받아 투명도가 가림판인 그림을 내는 필터들)를 곱한다.
fn masked(mask: &str) -> String {
    let p = label();
    format!(
        "split=2[{p}o][{p}k];[{p}k]{mask}[{p}m];[{p}o][{p}m]blend=c0_mode=normal:c1_mode=normal:c2_mode=normal:c3_mode=multiply"
    )
}

/// 그림의 투명도에, 프레임마다 같은 가림판(`alpha`: 픽셀 자리 X, Y와 그림 크기 W, H로 0–1을 내는 식)을 곱한다.
/// 가림판은 한 장만 계산한다.
fn static_mask(alpha: &str, size: (u32, u32)) -> String {
    let p = label();
    format!(
        "null[{p}o];color=c=white:s={}x{}:r=1:d=1,{WORKING},geq=r=255:g=255:b=255:a='255*({alpha})',\
         trim=end_frame=1[{p}m];[{p}o][{p}m]blend=c0_mode=normal:c1_mode=normal:c2_mode=normal:c3_mode=multiply",
        size.0, size.1
    )
}

/// 세 채널에 같은 식을 쓰는 `lutrgb`.
fn per_channel(expr: &str) -> String {
    format!("lutrgb=r='{expr}':g='{expr}':b='{expr}'")
}

/// 감마가 걸린 값의 휘도(BT.709 계수)를 세 채널에 쓴다.
const LUMA: &str = "colorchannelmixer=rr=0.2126:rg=0.7152:rb=0.0722:gr=0.2126:gg=0.7152:gb=0.0722:\
                    br=0.2126:bg=0.7152:bb=0.0722";

/// 비디오 효과 하나의 필터. 아무것도 바꾸지 않는 값이면 `None`. `clock`은 클립 시간으로 움직이는 효과가 쓴다.
fn video(fx: &Fx, size: (u32, u32), flags: &str, clock: Option<&Clock>) -> Option<String> {
    if fx.has_keys()
        && let Some(filter) = follow::video(fx, size)
    {
        return Some(filter);
    }
    let (w, h) = (f64::from(size.0.max(1)), f64::from(size.1.max(1)));
    match fx.kind {
        FxKind::GaussianBlur | FxKind::GaussianBlurLegacy => {
            // 흐림 정도 하나가 표준 편차 0.5픽셀이다(FilmCraft와 같다). 레거시는 가장자리 픽셀을 반복하지 않는다.
            let sigma = (fx.real(0) * 0.5).min(1024.0);
            if sigma <= 0.3 {
                return None;
            }
            let (x, y) = match fx.value(1) {
                1 => (sigma, 0.0),
                2 => (0.0, sigma),
                _ => (sigma, sigma),
            };
            // 0은 "가로와 같다"는 뜻이라 아주 작은 값으로 준다.
            let blur = format!("gblur=sigma={}:sigmaV={}", num(x.max(1e-3)), num(y.max(1e-3)));
            if fx.kind == FxKind::GaussianBlur && fx.value(2) == 1 {
                // 가장자리 픽셀 반복: 그림 밖을 가장자리 색으로 본다.
                return Some(blur);
            }
            // 그림 밖을 투명으로 보고 흐린다: 투명한 여백을 두르고 곱한 투명도로 흐린 뒤 되돌린다.
            let m = (sigma * 3.0).ceil() as u32;
            Some(format!(
                "pad=iw+{0}:ih+{0}:{m}:{m}:black@0,premultiply=inplace=1,{blur},unpremultiply=inplace=1,\
                 crop={1}:{2}:{m}:{m}",
                2 * m,
                size.0,
                size.1
            ))
        }
        FxKind::Sharpen => {
            // 원래 값 + (원래 값 − 흐린 값) × 양: 흐림은 표준 편차 약 1픽셀(1, 4, 6, 4, 1의 이항 커널)이다.
            let k = fx.real(0) / 100.0;
            if k <= 0.0 {
                return None;
            }
            let taps = [1.0, 4.0, 6.0, 4.0, 1.0];
            let mut matrix = [0i64; 25];
            for (i, a) in taps.iter().enumerate() {
                for (j, b) in taps.iter().enumerate() {
                    matrix[i * 5 + j] = (-k * a * b).round() as i64;
                }
            }
            let others: i64 = matrix.iter().sum::<i64>() - matrix[12];
            matrix[12] = 256 - others;
            let m: Vec<String> = matrix.iter().map(i64::to_string).collect();
            let m = m.join(" ");
            Some(format!(
                "convolution=0m='{m}':0rdiv=1/256:1m='{m}':1rdiv=1/256:2m='{m}':2rdiv=1/256"
            ))
        }
        FxKind::BrightnessContrast => {
            let (brightness, contrast) = (fx.real(0), fx.real(1));
            if brightness == 0.0 && contrast == 0.0 {
                return None;
            }
            // (값 − 0.5) × (1 + 대비/100) + 0.5 + 0.4 × 밝기/100.
            Some(per_channel(&format!(
                "clip((val-127.5)*{}+127.5+{},0,255)",
                num(1.0 + contrast / 100.0),
                num(0.4 * brightness / 100.0 * 255.0)
            )))
        }
        FxKind::Tint => {
            let (black, white, amount) = (rgb(fx.value(0)), rgb(fx.value(1)), fx.real(2) / 100.0);
            if amount <= 0.0 {
                return None;
            }
            // 휘도를 검정 매핑 대상과 흰색 매핑 대상 사이의 색으로 바꾸고, 양만큼 원래 그림과 섞는다.
            let channel = |i: usize| format!("{}+{}*val/255", num(black[i]), num(white[i] - black[i]));
            let tinted = format!("{LUMA},lutrgb=r='{}':g='{}':b='{}'", channel(0), channel(1), channel(2));
            Some(mixed(&tinted, amount))
        }
        FxKind::Vignette => {
            let amount = fx.real(0) / 100.0;
            if amount == 0.0 {
                return None;
            }
            let (mid, feather, round) = (fx.real(1) / 100.0, (fx.real(3) / 100.0).max(0.01), fx.real(2) / 100.0);
            // 가운데 0, 모서리 1인 거리(둥글기에 따라 모양이 바뀐다), 그 거리의 부드러운 계단 × |양|.
            let stretch = if round > 0.0 { 1.0 + (w / h - 1.0) * round } else { 1.0 };
            let p = if round < 0.0 { 2.0 + 6.0 * round.abs() } else { 2.0 };
            let (lo, hi) = (mid - feather / 2.0, mid + feather / 2.0);
            let d = format!(
                "pow(pow(abs(((X+0.5)/W*2-1)*{}),{p})+pow(abs((Y+0.5)/H*2-1),{p}),{inv})/{norm}",
                num(stretch),
                p = num(p),
                inv = num(1.0 / p),
                norm = num(2f64.powf(1.0 / p))
            );
            let t = format!("clip(({d}-({}))/{},0,1)", num(lo), num((hi - lo).max(1e-6)));
            let weight = format!("255*{t}*{t}*(3-2*{t})*{}", num(amount.abs()));
            let target = if amount < 0.0 { fx.value(4) } else { 0xFF_FFFF };
            let p = label();
            Some(format!(
                "null[{p}o];color=c=0x{target:06X}:s={sw}x{sh}:r=1:d=1,{WORKING},trim=end_frame=1[{p}c];\
                 color=c=black:s={sw}x{sh}:r=1:d=1,{WORKING},geq=r='{weight}':g='{weight}':b='{weight}':a=0,\
                 trim=end_frame=1[{p}m];[{p}o][{p}c][{p}m]maskedmerge=planes=7",
                sw = size.0,
                sh = size.1
            ))
        }
        FxKind::BlackAndWhite => Some(LUMA.to_string()),
        FxKind::GammaCorrection => {
            let gamma = fx.real(0) / 10.0;
            (gamma != 1.0).then(|| per_channel(&format!("255*pow(val/255,{})", num(gamma))))
        }
        FxKind::Invert => {
            let keep = fx.real(1) / 100.0;
            if keep >= 1.0 {
                return None;
            }
            let inverted = match fx.value(0) {
                1 => "lutrgb=r=negval",
                2 => "lutrgb=g=negval",
                3 => "lutrgb=b=negval",
                4 => "lutrgb=a=negval",
                _ => "lutrgb=r=negval:g=negval:b=negval",
            };
            if keep <= 0.0 {
                return Some(inverted.to_string());
            }
            // 원래 그림과 섞는다(알파 반전이면 투명도도 섞는다).
            let p = label();
            let o = num(1.0 - keep);
            let alpha = if fx.value(0) == 4 { o.clone() } else { "0".to_string() };
            Some(format!(
                "split=2[{p}o][{p}e];[{p}e]{inverted}[{p}d];[{p}d][{p}o]\
                 blend=c0_opacity={o}:c1_opacity={o}:c2_opacity={o}:c3_opacity={alpha}"
            ))
        }
        FxKind::Levels => {
            let [ib, iw, ob, ow, gamma] = [0, 1, 2, 3, 4].map(|i| fx.real(i));
            if (ib, iw, ob, ow, gamma) == (0.0, 255.0, 0.0, 255.0, 100.0) {
                return None;
            }
            let span = if iw == ib { 1e-6 } else { iw - ib };
            Some(per_channel(&format!(
                "{ob}+pow(clip((val-{ib})/{span},0,1),{g})*{range}",
                ob = num(ob),
                ib = num(ib),
                span = num(span),
                g = num(100.0 / gamma.max(1.0)),
                range = num(ow - ob)
            )))
        }
        FxKind::LumaKey => {
            let (threshold, cutoff) = (fx.real(0) / 100.0, fx.real(1) / 100.0);
            let top = threshold.max(cutoff + 0.001);
            let luma = if fx.value(2) == 1 { "(1-val/255)" } else { "val/255" };
            // 휘도가 차단 이하면 투명, 임계값 이상이면 불투명, 그 사이는 선형이다.
            Some(masked(&format!(
                "colorchannelmixer=ar=0.2126:ag=0.7152:ab=0.0722:aa=0,lutrgb=a='255*clip(({luma}-{})/{},0,1)'",
                num(cutoff),
                num(top - cutoff)
            )))
        }
        FxKind::Noise | FxKind::NoiseLegacy => {
            let amount = fx.real(0) / 100.0;
            if amount <= 0.0 {
                return None;
            }
            // 칸(그레인 크기 픽셀)마다 프레임마다 −0.5–0.5의 고른 난수 × 양을 더한다. 회색 그림에 세기 100(±50)의
            // 노이즈를 만들어 크기를 맞추고 늘린 뒤, 원래 그림에 더한다(grainmerge: A + B − 128).
            // 레거시에는 그레인 크기가 없다(1픽셀).
            let grain = if fx.kind == FxKind::Noise {
                fx.value(3).max(1) as u32
            } else {
                1
            };
            let (gw, gh) = (size.0.div_ceil(grain).max(1), size.1.div_ceil(grain).max(1));
            let gain = num(amount * 127.5 / 50.0);
            // 색상 노이즈를 쓰지 않으면 초록(gbrap의 첫 평면)에만 만든 노이즈를 빨강·파랑에 복사한다.
            let noise = if fx.value(1) == 1 {
                "noise=c0s=100:c1s=100:c2s=100:allf=t+u".to_string()
            } else {
                "noise=c0s=100:c0f=t+u,colorchannelmixer=rr=0:rg=1:bg=1:bb=0".to_string()
            };
            let p = label();
            Some(format!(
                "split=2[{p}o][{p}g];[{p}g]lutrgb=r=128:g=128:b=128,scale={gw}:{gh}:flags=neighbor,{noise},\
                 lutrgb=r='clip((val-128)*{gain}+128,0,255)':g='clip((val-128)*{gain}+128,0,255)':\
                 b='clip((val-128)*{gain}+128,0,255)',scale={}:{}:flags=neighbor[{p}n];[{p}o][{p}n]\
                 blend=c0_mode=grainmerge:c1_mode=grainmerge:c2_mode=grainmerge:c3_mode=normal",
                size.0, size.1
            ))
        }
        FxKind::Mosaic | FxKind::MosaicLegacy => {
            // 블록 수로 블록 크기를 정한다(해상도와 상관없다). 블록마다 가운데의 색 하나. 레거시에는 부드러움이 없다.
            let across = fx.value(0).clamp(1, size.0 as i32);
            let down = fx.value(1).clamp(1, size.1 as i32);
            let soft = if fx.kind == FxKind::Mosaic {
                fx.real(3) / 100.0
            } else {
                0.0
            };
            let blocks = format!(
                "scale={across}:{down}:flags=neighbor,scale={}:{}:flags=neighbor",
                size.0, size.1
            );
            if soft <= 0.0 {
                return Some(blocks);
            }
            // 부드러움: 블록 색과, 블록 격자를 부드럽게 이은 색을 그만큼 섞는다.
            let p = label();
            let s = num(soft);
            Some(format!(
                "scale={across}:{down}:flags=neighbor,split=2[{p}a][{p}b];[{p}a]scale={0}:{1}:flags=neighbor[{p}n];\
                 [{p}b]scale={0}:{1}:flags=bilinear[{p}s];[{p}s][{p}n]\
                 blend=c0_opacity={s}:c1_opacity={s}:c2_opacity={s}:c3_opacity={s}",
                size.0, size.1
            ))
        }
        FxKind::Posterize => {
            let steps = f64::from(fx.value(0).clamp(2, 255) - 1);
            Some(per_channel(&format!("round(round(val/255*{steps})/{steps}*255)")))
        }
        FxKind::HorizontalFlip => Some("hflip".into()),
        FxKind::VerticalFlip => Some("vflip".into()),
        FxKind::Crop => {
            let [left, top, right, bottom] = [0, 1, 2, 3].map(|i| fx.real(i) / 100.0);
            if left + top + right + bottom <= 0.0 {
                return None;
            }
            if left + right >= 1.0 || top + bottom >= 1.0 {
                // 다 잘렸다: 아무것도 남지 않는다.
                return Some("lutrgb=a=0".into());
            }
            let (x0, x1, y0, y1) = (left * w, w * (1.0 - right), top * h, h * (1.0 - bottom));
            if fx.value(4) == 1 && left + right < 0.99 && top + bottom < 0.99 {
                // 확대/축소: 남은 부분을 그림 크기로 늘린다.
                return Some(format!(
                    "crop={}:{}:{}:{}:exact=1,scale={}:{}:flags={flags}",
                    num(x1 - x0),
                    num(y1 - y0),
                    num(x0),
                    num(y0),
                    size.0,
                    size.1
                ));
            }
            // 남은 사각형 밖은 투명하다. 가장자리 페더는 안쪽으로 그만큼(픽셀) 투명해지고, 없으면 반 픽셀을
            // 부드럽게 자른다.
            let d = format!(
                "min(min(X+0.5-{},{}-X-0.5),min(Y+0.5-{},{}-Y-0.5))",
                num(x0),
                num(x1),
                num(y0),
                num(y1)
            );
            let feather = fx.real(5);
            let alpha = if feather > 0.0 {
                format!("clip({d}/{},0,1)", num(feather))
            } else {
                format!("clip({d}+0.5,0,1)")
            };
            Some(static_mask(&alpha, size))
        }
        FxKind::DropShadow => {
            // 그림의 투명도 모양을 방향·거리만큼 옮겨 그림자 색으로 칠하고(× 불투명도), 부드러움만큼 흐린 뒤
            // 그 위에 원래 그림을 얹는다. 그림 밖으로 나간 그림자는 잘린다(FilmCraft와 같다).
            let [r, g, b] = rgb(fx.value(0));
            let (opacity, angle) = (fx.real(1) / 100.0, fx.real(2).to_radians());
            let (dx, dy) = ((angle.sin() * fx.real(3)).round(), (-angle.cos() * fx.real(3)).round());
            let m = dx.abs().max(dy.abs()) as i64 + 1;
            let mut shadow = format!(
                "lutrgb=r={r}:g={g}:b={b}:a='val*{}',pad=iw+{}:ih+{}:{}:{}:black@0,crop={}:{}:{m}:{m}",
                num(opacity),
                2 * m,
                2 * m,
                m + dx as i64,
                m + dy as i64,
                size.0,
                size.1
            );
            let sigma = (fx.real(4) * 0.5).min(1024.0);
            if sigma > 0.3 {
                let e = (sigma * 3.0).ceil() as u32;
                shadow.push_str(&format!(
                    ",pad=iw+{0}:ih+{0}:{e}:{e}:black@0,premultiply=inplace=1,gblur=sigma={1},\
                     unpremultiply=inplace=1,crop={2}:{3}:{e}:{e}",
                    2 * e,
                    num(sigma),
                    size.0,
                    size.1
                ));
            }
            if fx.value(5) == 1 {
                return Some(shadow);
            }
            let p = label();
            Some(format!(
                "split=2[{p}o][{p}s];[{p}s]{shadow}[{p}h];[{p}h][{p}o]overlay=format=auto"
            ))
        }
        FxKind::LensDistortion => {
            let k = fx.real(0) / 100.0;
            let (v, h) = (fx.real(1) / 100.0, fx.real(2) / 100.0);
            if k == 0.0 {
                return None;
            }
            // 출력 픽셀은 가운데에서 δ·(1 − k·r²) 자리를 읽는다(r은 반대각선으로 나눈 거리). 그림 밖은 투명하다.
            Some(format!(
                "lenscorrection=k1={}:k2=0:cx={}:cy={}:i=bilinear:fc=black@0",
                num(-k.clamp(-1.0, 1.0)),
                num((0.5 + h / 2.0).clamp(0.0, 1.0)),
                num((0.5 + v / 2.0).clamp(0.0, 1.0))
            ))
        }
        FxKind::CameraBlur => {
            // 흐림 비율 하나가 표준 편차 0.3픽셀이고, 가장자리 픽셀을 반복한다.
            let sigma = (fx.real(0) * 0.3).min(1024.0);
            (sigma > 0.3).then(|| format!("gblur=sigma={}", num(sigma)))
        }
        FxKind::EdgeFeather => {
            // 그림 가장자리부터 짧은 변의 반 × 양만큼 안쪽으로 투명하게 번진다.
            let feather = fx.real(0) / 100.0 * w.min(h) * 0.5;
            if feather <= 0.0 {
                return None;
            }
            let d = format!("min(min(X+0.5,{}-X-0.5),min(Y+0.5,{}-Y-0.5))", num(w), num(h));
            Some(static_mask(&format!("clip({d}/{},0,1)", num(feather)), size))
        }
        FxKind::LinearWipe => {
            let done = fx.real(0) / 100.0;
            if done <= 0.0 {
                return None;
            }
            // 와이프 방향으로 그림의 처음(0)부터 끝(1)까지 잰 자리가 완료보다 앞이면 투명하다. 페더는 그 폭이다.
            let angle = fx.real(1).to_radians();
            let (dx, dy) = (angle.sin(), -angle.cos());
            let along = [(0.0, 0.0), (w, 0.0), (0.0, h), (w, h)].map(|(x, y)| x * dx + y * dy);
            let lo = along.iter().copied().fold(f64::INFINITY, f64::min);
            let hi = along.iter().copied().fold(f64::NEG_INFINITY, f64::max);
            let extent = (hi - lo).max(1.0);
            let g = format!(
                "(((X+0.5)*{}+(Y+0.5)*{}-({}))/{})",
                num(dx),
                num(dy),
                num(lo),
                num(extent)
            );
            let soft = fx.real(2) / extent;
            let alpha = if soft <= 1e-4 {
                format!("gte({g},{})", num(done))
            } else {
                let t = done * (1.0 + soft);
                format!("clip(({g}-{}+{})/{},0,1)", num(t), num(soft), num(soft))
            };
            Some(static_mask(&alpha, size))
        }
        FxKind::ColorGrading => color_grading(fx, size),
        FxKind::UltraKey => Some(ultra_key(fx, size)),
        FxKind::ColorKey => {
            // 키 색과의 Y′CbCr 거리(색차 + 0.15 × 휘도 차)가 허용치 안이면 투명하고, 페더만큼 부드럽게 불투명해진다.
            // 가장자리 얇게는 FilmCraft도 쓰지 않는다.
            let k = ycbcr(rgb(fx.value(0)).map(|c| c as f32 / 255.0)).map(f64::from);
            let tolerance = fx.real(1) / 255.0 * 0.6 + 0.01;
            let soft = fx.real(3) / 50.0 * 0.2 + 0.01;
            Some(masked(&format!(
                "geq=r=0:g=0:b=0:a='st(0,(0.2126*r(X,Y)+0.7152*g(X,Y)+0.0722*b(X,Y))/255);\
                 255*clip((hypot((b(X,Y)/255-ld(0))/1.8556-({}),(r(X,Y)/255-ld(0))/1.5748-({}))\
                 +0.15*abs(ld(0)-({}))-{})/{},0,1)'",
                num(k[1]),
                num(k[2]),
                num(k[0]),
                num(tolerance),
                num(soft)
            )))
        }
        FxKind::Transform => transform(fx, size),
        FxKind::Mirror => Some(mirror(fx, size)),
        FxKind::DirectionalBlur | FxKind::DirectionalBlurLegacy => {
            // FilmCraft는 방향(0°는 세로, 시계 방향)으로 ±길이에 고르게 놓인 N개(⌈2·길이⌉, 2–64)의 쌍선형 표본을
            // 평균한다(가장자리 픽셀 반복). 같은 폭의 2^K(≥ N)개 표본을, 좌우로 ±a만큼 옮긴 두 그림의 평균을 K번
            // 거듭해 만든다(a는 단계마다 두 배). 곱한 투명도로 평균한다.
            let length = fx.real(1);
            if length < 0.25 {
                return None;
            }
            let stages = (2.0 * length).ceil().clamp(2.0, 64.0).log2().ceil() as i32;
            let delta = 2.0 * length / (2f64.powi(stages) - 1.0);
            let (sin, cos) = fx.real(0).to_radians().sin_cos();
            let shift = |dx: f64, dy: f64| {
                format!(
                    "perspective=x0={0}:y0={1}:x1={2}:y1={1}:x2={0}:y2={3}:x3={2}:y3={3}:interpolation=linear",
                    num(dx),
                    num(dy),
                    num(w + dx),
                    num(h + dy)
                )
            };
            let mut filters = vec!["premultiply=inplace=1".to_string()];
            for j in 0..stages {
                let a = delta * 2f64.powi(j - 1);
                let p = label();
                filters.push(format!(
                    "split=2[{p}a][{p}b];[{p}a]{}[{p}c];[{p}b]{}[{p}d];[{p}c][{p}d]mix=inputs=2",
                    shift(a * sin, -a * cos),
                    shift(-a * sin, a * cos)
                ));
            }
            filters.push("unpremultiply=inplace=1".into());
            Some(filters.join(","))
        }
        FxKind::UnsharpMask => {
            // 원래 값과 흐린 값(표준 편차 = 반경)의 차가 임계값 이상인 곳만 차 × 수량을 더한다. 흐림은 FilmCraft의 세 번
            // 상자 흐림처럼 가우시안에 가깝게 세 번 거듭한다(기본 한 번은 가장자리 무리가 좁다).
            let (amount, radius, threshold) = (fx.real(0) / 100.0, fx.real(1), fx.real(2));
            if amount <= 0.0 || radius <= 0.3 {
                return None;
            }
            let expr = format!(
                "if(gte(abs(A-B),{}),clip(A+(A-B)*{},0,255),A)",
                num(threshold),
                num(amount)
            );
            let p = label();
            Some(format!(
                "split=2[{p}o][{p}s];[{p}s]gblur=sigma={}:steps=3[{p}b];[{p}o][{p}b]\
                 blend=c0_expr='{expr}':c1_expr='{expr}':c2_expr='{expr}':c3_expr=A",
                num(radius.min(1024.0))
            ))
        }
        FxKind::ProcAmp => {
            // HSL로 색조를 돌리고 채도를 곱한 뒤, (값 − 0.5) × 대비 + 0.5 + 0.4 × 밝기(FilmCraft와 같다, 감마가 걸린
            // 값). 색조·채도가 그대로면 채널마다 같은 식이고, 아니면 3D LUT로 굽는다.
            let (brightness, contrast) = (fx.real(0) / 100.0 * 0.4, fx.real(1) / 100.0);
            let (hue, saturation) = (fx.real(2).rem_euclid(360.0) / 360.0, fx.real(3) / 100.0);
            if hue == 0.0 && saturation == 1.0 {
                if brightness == 0.0 && contrast == 1.0 {
                    return None;
                }
                return Some(per_channel(&format!(
                    "clip((val-127.5)*{}+127.5+{},0,255)",
                    num(contrast),
                    num(brightness * 255.0)
                )));
            }
            let name = format!(
                "{}procamp-{:016x}.cube",
                crate::hdr::FX_PREFIX,
                hash_of((0..4).map(|i| fx.value(i)).collect::<Vec<_>>())
            );
            let (br, co, hue, sat) = (brightness as f32, contrast as f32, hue as f32, saturation as f32);
            Some(baked_lut(&name, 33, |c| {
                let mut hsl = grade::rgb_to_hsl(c[0], c[1], c[2]);
                hsl[0] = (hsl[0] + hue).rem_euclid(1.0);
                hsl[1] = (hsl[1] * sat).clamp(0.0, 1.0);
                grade::hsl_to_rgb(hsl[0], hsl[1], hsl[2]).map(|v| ((v - 0.5) * co + 0.5 + br).clamp(0.0, 1.0))
            }))
        }
        FxKind::RoundedCrop => rounded_crop(fx, size),
        _ => image::video(fx, size)
            .or_else(|| geometry::video(fx, size))
            .or_else(|| motion::video(fx, size, clock))
            .or_else(|| glow::video(fx, size, clock))
            .or_else(|| text::video(fx, size, clock))
            .or_else(|| track::video(fx))
            .or_else(|| echo::video(fx, clock))
            .or_else(|| analysed::video(fx, size, clock)),
    }
}

/// 아핀 사상 `[a, b, c, d, e, f]`: x' = a·x + c·y + e, y' = b·x + d·y + f(FilmCraft `Affine`과 같은 배치).
type Affine = [f64; 6];

/// `m`을 먼저 하고 `n`을 한다(n ∘ m).
fn then(n: Affine, m: Affine) -> Affine {
    [
        n[0] * m[0] + n[2] * m[1],
        n[1] * m[0] + n[3] * m[1],
        n[0] * m[2] + n[2] * m[3],
        n[1] * m[2] + n[3] * m[3],
        n[0] * m[4] + n[2] * m[5] + n[4],
        n[1] * m[4] + n[3] * m[5] + n[5],
    ]
}

/// 화면에서 시계 방향으로 `deg`도 돌리기(y가 아래로 자란다).
fn rotation(deg: f64) -> Affine {
    let (s, c) = deg.to_radians().sin_cos();
    [c, s, -s, c, 0.0, 0.0]
}

/// 원본 그림을 아핀 사상 `m`(원본 좌표 → 결과 좌표, 픽셀 `i`의 중심이 `i + 0.5`인 FilmCraft의 좌표)으로 옮겨
/// `size` 크기에 그린다. 쌍선형 보간이고 그림 밖은 투명하다(FilmCraft의 `sample_bilinear`와 같다).
///
/// 둘레에 2픽셀의 투명한 여백을 두른 그림을 `perspective`로 옮긴다: `perspective`는 픽셀 번호를 옮기고 가장자리
/// 픽셀을 늘이므로, 여백이 그림 밖을 투명하게 한다. 들어오는 그림은 `size`보다 작아도 된다(왼쪽 위에 놓인다).
fn warp(m: Affine, size: (u32, u32)) -> String {
    let (w, h) = (size.0 + 4, size.1 + 4);
    // 여백을 두른 그림의 픽셀 번호 P는 FilmCraft의 좌표 P − 1.5다.
    let corner = |x: u32, y: u32| {
        let (x, y) = (f64::from(x) - 1.5, f64::from(y) - 1.5);
        (m[0] * x + m[2] * y + m[4] + 1.5, m[1] * x + m[3] * y + m[5] + 1.5)
    };
    let corners = [corner(0, 0), corner(w, 0), corner(0, h), corner(w, h)];
    let points: Vec<String> = corners
        .iter()
        .enumerate()
        .map(|(i, (x, y))| format!("x{i}={}:y{i}={}", num(*x), num(*y)))
        .collect();
    format!(
        "pad={w}:{h}:2:2:color=black@0,premultiply=inplace=1,perspective={}:sense=destination:interpolation=linear,\
         unpremultiply=inplace=1,crop={}:{}:2:2",
        points.join(":"),
        size.0,
        size.1
    )
}

/// 변형(FilmCraft `transform`): 기준점을 위치로 옮기고 비율·기울이기·회전을 건다. 두 배 넘게 줄이면 먼저 반씩
/// 줄여 둔다(FilmCraft의 밉 단계). 불투명도는 투명도에 곱한다.
fn transform(fx: &Fx, size: (u32, u32)) -> Option<String> {
    let (w, h) = (f64::from(size.0.max(1)), f64::from(size.1.max(1)));
    let (anchor, position) = (
        (fx.real(0) / 100.0 * w, fx.real(1) / 100.0 * h),
        (fx.real(2) / 100.0 * w, fx.real(3) / 100.0 * h),
    );
    let sh = fx.real(5) / 100.0;
    let sw = if fx.value(4) == 1 { sh } else { fx.real(6) / 100.0 };
    let skew_axis = fx.real(8);
    let skew = [1.0, 0.0, fx.real(7).to_radians().tan(), 1.0, 0.0, 0.0];
    let sheared = then(rotation(skew_axis), then(skew, rotation(-skew_axis)));
    let linear = then(rotation(fx.real(9)), then(sheared, [sw, 0.0, 0.0, sh, 0.0, 0.0]));
    let mut m = then(
        [1.0, 0.0, 0.0, 1.0, position.0, position.1],
        then(linear, [1.0, 0.0, 0.0, 1.0, -anchor.0, -anchor.1]),
    );
    let opacity = fx.real(10) / 100.0;
    let identity = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
    if m.iter().zip(identity).all(|(a, b)| (a - b).abs() < 1e-9) && opacity >= 1.0 {
        return None;
    }
    if opacity <= 0.0 || (m[0] * m[3] - m[1] * m[2]).abs() < 1e-12 {
        // 다 투명하거나 한 점·선으로 줄었다.
        return Some("lutrgb=a=0".into());
    }
    // 밉: 두 배 넘게 줄이는 동안 원본을 반으로 줄이고 사상에 2배를 곱한다.
    let mut filters = Vec::new();
    let (mut mw, mut mh) = size;
    while 1.0 / m[0].hypot(m[1]).min(m[2].hypot(m[3])) >= 2.0 && mw >= 4 && mh >= 4 {
        m = then(m, [2.0, 0.0, 0.0, 2.0, 0.0, 0.0]);
        (mw, mh) = (mw / 2, mh / 2);
    }
    if (mw, mh) != size {
        filters.push(format!(
            "premultiply=inplace=1,scale={mw}:{mh}:flags=area,unpremultiply=inplace=1"
        ));
    }
    filters.push(warp(m, size));
    if opacity < 1.0 {
        filters.push(format!("lutrgb=a='val*{}'", num(opacity)));
    }
    Some(filters.join(","))
}

/// 미러(FilmCraft `mirror`): 반사 중심을 지나고 반사 각도(+x에서 시계 방향)를 법선으로 하는 직선의 앞쪽을 뒤쪽의
/// 거울상으로 바꾼다. 경계는 부드럽게 하지 않는다(FilmCraft와 같다).
fn mirror(fx: &Fx, size: (u32, u32)) -> String {
    let (w, h) = (f64::from(size.0.max(1)), f64::from(size.1.max(1)));
    let (cx, cy) = (fx.real(0) / 100.0 * w, fx.real(1) / 100.0 * h);
    let (ny, nx) = fx.real(2).to_radians().sin_cos();
    // q − 2((q − c)·n)n.
    let along = 2.0 * (cx * nx + cy * ny);
    let reflect = [
        1.0 - 2.0 * nx * nx,
        -2.0 * nx * ny,
        -2.0 * nx * ny,
        1.0 - 2.0 * ny * ny,
        along * nx,
        along * ny,
    ];
    let side = format!(
        "255*gt((X+0.5-({}))*({})+(Y+0.5-({}))*({}),0)",
        num(cx),
        num(nx),
        num(cy),
        num(ny)
    );
    let p = label();
    format!(
        "split=2[{p}o][{p}r];[{p}r]{}[{p}f];color=c=black:s={}x{}:r=1:d=1,{WORKING},\
         geq=r='{side}':g='{side}':b='{side}':a='{side}',trim=end_frame=1[{p}m];[{p}o][{p}f][{p}m]maskedmerge=planes=15",
        warp(reflect, size),
        size.0,
        size.1
    )
}

/// 둥근 자르기(FilmCraft `rounded_crop`): 네 변을 잘라 남은 사각형의 모서리를 둥글게 하고(둥글기는 짧은 변의 반까지),
/// 그 밖을 투명하게 한다. 페더는 안쪽으로 그 폭만큼 투명해지고, 없으면 반 픽셀을 부드럽게 자른다. 테두리는 가장자리
/// 안쪽의 띠에 테두리 색을 덮는다. 모두 프레임마다 같아 가림판을 한 장만 만든다.
fn rounded_crop(fx: &Fx, size: (u32, u32)) -> Option<String> {
    if (0..7).all(|i| fx.value(i) == 0) {
        return None;
    }
    let (w, h) = (f64::from(size.0.max(1)), f64::from(size.1.max(1)));
    let [left, top, right, bottom] = [0, 1, 2, 3].map(|i| fx.real(i) / 100.0);
    let (x0, y0, x1, y1) = (left * w, top * h, w - right * w, h - bottom * h);
    let radius = fx.real(4).min(((x1 - x0).min(y1 - y0) / 2.0).max(0.0));
    let (feather, border) = (fx.real(5), fx.real(6));
    // 둥근 사각형까지의 거리(안쪽이 음수, 픽셀 중심에서 잰다): ld(2).
    let d = format!(
        "st(0,abs(X+0.5-{})-{});st(1,abs(Y+0.5-{})-{});\
         st(2,hypot(max(ld(0),0),max(ld(1),0))+min(max(ld(0),ld(1)),0)-{})",
        num((x0 + x1) / 2.0),
        num((x1 - x0) / 2.0 - radius),
        num((y0 + y1) / 2.0),
        num((y1 - y0) / 2.0 - radius),
        num(radius)
    );
    let mut filters = Vec::new();
    if border > 0.0 {
        let k = format!("255*({d};clip(0.5-ld(2),0,1)-clip(0.5-ld(2)-{},0,1))", num(border));
        let p = label();
        filters.push(format!(
            "null[{p}o];color=c=0x{:06X}:s={sw}x{sh}:r=1:d=1,{WORKING},trim=end_frame=1[{p}c];\
             color=c=black:s={sw}x{sh}:r=1:d=1,{WORKING},geq=r='{k}':g='{k}':b='{k}':a='{k}',trim=end_frame=1[{p}m];\
             [{p}o][{p}c][{p}m]maskedmerge=planes=15",
            fx.value(7),
            sw = size.0,
            sh = size.1
        ));
    }
    let alpha = if feather > 0.0 {
        format!("{d};clip(-ld(2)/{},0,1)", num(feather))
    } else {
        format!("{d};clip(0.5-ld(2),0,1)")
    };
    filters.push(static_mask(&alpha, size));
    Some(filters.join(","))
}

/// BT.709 Y′CbCr(감마가 걸린 0–1 값, Cb·Cr는 −0.5–0.5).
fn ycbcr(c: [f32; 3]) -> [f32; 3] {
    let y = 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
    [y, (c[2] - y) / 1.8556, (c[0] - y) / 1.5748]
}

/// 감마가 걸린 값의 휘도(BT.709 계수).
fn luma709(c: [f32; 3]) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0).max(1e-6)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// 0 둘레로 `e`픽셀을 검게 두르고 `sigma`로 흐린 뒤 되자르는 필터(그림 밖을 0으로 보는 가우시안, FilmCraft의
/// `blur_plane`과 같다). RGB만 흐린다.
fn blur_zero_edge(sigma: f64, size: (u32, u32)) -> String {
    let e = (sigma * 3.0).ceil() as u32 + 1;
    format!(
        "pad=iw+{0}:ih+{0}:{e}:{e}:black,gblur=sigma={1}:planes=7,crop={2}:{3}:{e}:{e}",
        2 * e,
        num(sigma),
        size.0,
        size.1
    )
}

/// 울트라 키(FilmCraft `crates/render/src/vfx/color.rs`의 `ultra_key`). 매트(키 색에 대한 색차)와 번짐 억제·색
/// 보정은 픽셀의 색 하나로 정해지므로 3D LUT 파일로 굽고(매트는 65³, 색은 33³), 매트 다듬기(초크·부드럽게·대비)는
/// 필터로 한다. 설정이 사용자 정의가 아니면 그 설정의 값을 쓴다(저장한 값과 달라도, FilmCraft와 같다).
fn ultra_key(fx: &Fx, size: (u32, u32)) -> String {
    use katarina_core::ultra_key::{PRESET_FIRST, SETTING, preset};
    let row = preset(fx.value(SETTING));
    let value = |i: usize| match row {
        Some(r) if (PRESET_FIRST..PRESET_FIRST + r.len()).contains(&i) => r[i - PRESET_FIRST],
        _ => fx.value(i),
    };
    // 0–1(매개변수는 0–100, 소수 한 자리).
    let unit = |i: usize| value(i) as f32 / 1000.0;
    let key = rgb(fx.value(0)).map(|c| c as f32 / 255.0);

    // 매트: 키 색 방향으로 얼마나 가까운지(proj)와 그 옆으로 벗어난 정도(perp).
    let matte_name = format!(
        "{}ukm-{:016x}.cube",
        crate::hdr::FX_PREFIX,
        hash_of((fx.value(0), (3..8).map(value).collect::<Vec<_>>()))
    );
    let k = ycbcr(key);
    let kmag2 = (k[1] * k[1] + k[2] * k[2]).max(1e-6);
    let (transparency, highlight, shadow) = (unit(3), unit(4), unit(5));
    let tolerance = 0.08 + unit(6) * 0.5;
    let pedestal = (unit(7) * 0.3).min(0.9);
    let gain = 1.0 + 2.0 * transparency;
    let matte = baked_lut(&matte_name, 65, |c| {
        let y = ycbcr(c);
        let proj = (y[1] * k[1] + y[2] * k[2]) / kmag2;
        let perp = ((y[1] - proj * k[1]).powi(2) + (y[2] - proj * k[2]).powi(2)).sqrt() / kmag2.sqrt();
        let keyness = proj.clamp(0.0, 1.5) * (1.0 - smoothstep(0.0, tolerance, perp));
        let mut m = (1.0 - keyness * gain).clamp(0.0, 1.0);
        m += (y[0] - k[0]).max(0.0) * highlight * 2.0 * keyness.min(1.0);
        m += (k[0] - y[0]).max(0.0) * shadow * 2.0 * keyness.min(1.0);
        let m = ((m.clamp(0.0, 1.0) - pedestal) / (1.0 - pedestal)).clamp(0.0, 1.0);
        [m; 3]
    });

    // 매트 다듬기: 초크(흐린 매트를 문턱으로 깎은 만큼만 남긴다), 부드럽게(흐림), 대비. 흐림은 그림 밖을 0으로 본다.
    let p = label();
    let mut cleanup = String::new();
    let choke = unit(8);
    if choke > 0.0 {
        let c = f64::from(choke) * 0.5;
        let expr = format!("min(A,clip((B-{})/{},0,255))", num(255.0 * c), num(1.0 - c));
        cleanup.push_str(&format!(
            ",split=2[{p}k1][{p}k2];[{p}k2]{}[{p}kb];[{p}k1][{p}kb]blend=c0_expr='{expr}':c1_expr='{expr}':\
             c2_expr='{expr}':c3_expr=A",
            blur_zero_edge(f64::from(choke * 4.0).max(0.5), size)
        ));
    }
    let soften = f64::from(unit(9)) * 10.0;
    if soften > 0.3 {
        cleanup.push_str(&format!(",{}", blur_zero_edge(soften, size)));
    }
    let contrast = f64::from(unit(10));
    if contrast > 0.0 {
        let mid = 255.0 * f64::from(unit(11));
        cleanup.push_str(&format!(
            ",{}",
            per_channel(&format!(
                "clip((val-{0})*{1}+{0},0,255)",
                num(mid),
                num(1.0 + contrast * 4.0)
            ))
        ));
    }

    // 번짐 억제(키 색의 주된 채널이 나머지보다 넘치는 만큼 덜고 채도·휘도를 맞춘다)와 색 보정(HSL).
    let colour_name = format!(
        "{}ukc-{:016x}.cube",
        crate::hdr::FX_PREFIX,
        hash_of((
            fx.value(0),
            (12..16).map(value).collect::<Vec<_>>(),
            (16..19).map(|i| fx.value(i)).collect::<Vec<_>>()
        ))
    );
    let dom = if key[1] >= key[0] && key[1] >= key[2] {
        1
    } else if key[2] >= key[0] {
        2
    } else {
        0
    };
    let (spill, desaturate, range, spill_luma) = (unit(12), unit(13), unit(14), unit(15));
    let (cc_sat, cc_hue, cc_lum) = (
        fx.real(16) as f32 / 100.0,
        fx.real(17) as f32 / 360.0,
        fx.real(18) as f32 / 100.0,
    );
    let cc = (cc_sat - 1.0).abs() > 1e-4 || cc_hue.abs() > 1e-6 || (cc_lum - 1.0).abs() > 1e-4;
    // 번짐 억제도 색 보정도 없으면 색은 그대로다.
    let colour = if spill <= 0.0 && !cc {
        "null".to_string()
    } else {
        baked_lut(&colour_name, 33, |mut v| {
            let (o1, o2) = (v[(dom + 1) % 3], v[(dom + 2) % 3]);
            let limit = o1.max(o2) * (1.0 - range) + (o1 + o2) * 0.5 * range;
            let excess = (v[dom] - limit).max(0.0);
            if excess > 0.0 && spill > 0.0 {
                let l0 = luma709(v);
                v[dom] -= excess * spill;
                let l1 = luma709(v);
                v = v.map(|q| l1 + (q - l1) * (1.0 - desaturate * (excess * 4.0).min(1.0)));
                let comp = (l0 - l1) * spill_luma;
                v = v.map(|q| q + comp);
            }
            if cc {
                let mut h = grade::rgb_to_hsl(v[0].clamp(0.0, 1.0), v[1].clamp(0.0, 1.0), v[2].clamp(0.0, 1.0));
                h[0] = (h[0] + cc_hue).rem_euclid(1.0);
                h[1] = (h[1] * cc_sat).clamp(0.0, 1.0);
                h[2] = (h[2] * cc_lum).clamp(0.0, 1.0);
                v = grade::hsl_to_rgb(h[0], h[1], h[2]);
            }
            v.map(|q| q.clamp(0.0, 1.0))
        })
    };

    match fx.value(1) {
        // 알파 채널: 매트를 회색으로(투명도는 그대로).
        1 => format!("{matte}{cleanup}"),
        // 색상 채널: 번짐을 억제한 색(투명도는 그대로).
        2 => colour,
        // 합성: 번짐을 억제한 색, 투명도 × 매트.
        _ => format!(
            "split=2[{p}o][{p}k];[{p}k]{matte}{cleanup},colorchannelmixer=aa=0:ar=1[{p}m];[{p}o]{colour}[{p}c];\
             [{p}c][{p}m]blend=c0_mode=normal:c1_mode=normal:c2_mode=normal:c3_mode=multiply"
        ),
    }
}

/// 색 보정의 단계들. 같은 값이면 다시 계산하지 않는다(프레임마다 명령을 만들기 때문이다).
fn grading_steps(fx: &Fx) -> (u64, Arc<Vec<GradeStep>>) {
    static CACHE: Mutex<Option<HashMap<u64, Arc<Vec<GradeStep>>>>> = Mutex::new(None);
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    fx.hash(&mut hasher);
    let key = hasher.finish();
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let cache = cache.get_or_insert_with(HashMap::new);
    // 단계 하나가 1MB쯤이라 최근 것 몇 개만 둔다.
    if cache.len() > 8 {
        cache.clear();
    }
    let steps = cache.entry(key).or_insert_with(|| Arc::new(grade::steps(fx))).clone();
    (key, steps)
}

/// 색 보정: 색을 바꾸는 부분은 3D LUT 파일로 구워 `lut3d`로, 비네트·HSL 보조의 키 다듬기·선명하게는 필터로.
fn color_grading(fx: &Fx, size: (u32, u32)) -> Option<String> {
    let (key, steps) = grading_steps(fx);
    let cube = |i: usize, which: &str, data: &[[f32; 3]]| {
        let name = format!("{}{key:016x}-{i}{which}.cube", crate::hdr::GRADE_PREFIX);
        if let Err(e) = crate::hdr::write_lut(&name, || grade::cube_text(GRADE_LUT_SIZE, data)) {
            log::warn!("could not write {name}: {e}");
        }
        format!("lut3d=file={name}:interp=tetrahedral")
    };
    let mut filters = Vec::new();
    for (i, step) in steps.iter().enumerate() {
        match step {
            GradeStep::Lut(data) => filters.push(cube(i, "", data)),
            GradeStep::Vignette {
                amount,
                midpoint,
                roundness,
                feather,
            } => {
                // 가장자리로 갈수록 1에 가까운 부드러운 계단 e로 k = 1 + 0.2·양·e. 음수면 곱하고(어둡게), 양수면
                // 덮는다(밝게: v + (1 − v)(k − 1)). 가림판은 한 장만 계산한다.
                let (w, h) = (f64::from(size.0.max(1)), f64::from(size.1.max(1)));
                let stretch = (w / h).powf(f64::from(roundness.clamp(-1.0, 1.0)));
                let edge = format!(
                    "clip((hypot((X/W-0.5)*2*{},(Y/H-0.5)*2)/sqrt(2)-{})/{},0,1)",
                    num(stretch),
                    num(f64::from(midpoint * 0.9)),
                    num(f64::from(feather.max(0.01) * 0.9))
                );
                let smooth = format!("({edge})*({edge})*(3-2*({edge}))");
                let amount = f64::from(*amount);
                let value = if amount < 0.0 {
                    format!("255*max(1+{}*{smooth},0)", num(0.2 * amount))
                } else {
                    format!("255*clip({}*{smooth},0,1)", num(0.2 * amount))
                };
                let mode = if amount < 0.0 { "multiply" } else { "screen" };
                let p = label();
                filters.push(format!(
                    "null[{p}o];color=c=black:s={}x{}:r=1:d=1,{WORKING},geq=r='{value}':g='{value}':b='{value}':a=255,\
                     trim=end_frame=1[{p}m];[{p}o][{p}m]blend=c0_mode={mode}:c1_mode={mode}:c2_mode={mode}:c3_mode=normal",
                    size.0, size.1
                ));
            }
            GradeStep::Secondary {
                correct,
                key: mask,
                denoise,
                median,
                sigma,
            } => {
                // 보정한 색과 키를 따로 만들고, 키를 다듬은 만큼 섞는다.
                let p = label();
                let mut refine = String::new();
                if *denoise > 0.0 {
                    refine.push_str(&format!(
                        ",split=2[{p}a][{p}b];[{p}a]median=radius={median}[{p}d];[{p}d][{p}b]\
                         blend=c0_opacity={0}:c1_opacity={0}:c2_opacity={0}:c3_opacity=0",
                        num(f64::from(denoise.min(1.0)))
                    ));
                }
                if *sigma >= 0.3 {
                    refine.push_str(&format!(",gblur=sigma={}", num(f64::from(*sigma))));
                }
                filters.push(format!(
                    "split=3[{p}o][{p}c][{p}k];[{p}c]{}[{p}cc];[{p}k]{}{refine}[{p}kk];[{p}o][{p}cc][{p}kk]maskedmerge=planes=7",
                    cube(i, "c", correct),
                    cube(i, "k", mask)
                ));
            }
            GradeStep::Sharpen(amount) => {
                // 원래 값 + (원래 값 − 흐린 값) × 양: 흐림은 표준 편차 1.2픽셀(7×7)이다.
                let k = f64::from(*amount);
                let taps: Vec<f64> = (-3..=3)
                    .map(|i| (-(f64::from(i * i)) / (2.0 * 1.2 * 1.2)).exp())
                    .collect();
                let total: f64 = taps.iter().sum::<f64>().powi(2);
                let mut matrix = [0i64; 49];
                for (i, a) in taps.iter().enumerate() {
                    for (j, b) in taps.iter().enumerate() {
                        matrix[i * 7 + j] = (-k * a * b / total * 4096.0).round() as i64;
                    }
                }
                let others: i64 = matrix.iter().sum::<i64>() - matrix[24];
                matrix[24] = 4096 - others;
                let m: Vec<String> = matrix.iter().map(i64::to_string).collect();
                let m = m.join(" ");
                filters.push(format!(
                    "convolution=0m='{m}':0rdiv=1/4096:1m='{m}':1rdiv=1/4096:2m='{m}':2rdiv=1/4096"
                ));
            }
        }
    }
    (!filters.is_empty()).then(|| filters.join(","))
}

/// 오디오 효과 하나의 필터. 아무것도 바꾸지 않는 값이면 `None`. 채널을 다루는 효과는 먼저 스테레오로 맞춘다.
fn audio(fx: &Fx, sample_rate: u32) -> Option<String> {
    if fx.has_keys()
        && let Some(filter) = follow::audio(fx, sample_rate)
    {
        return Some(filter);
    }
    let stereo = |pan: &str| format!("aformat=channel_layouts=stereo,pan=stereo|{pan}");
    let db = |v: f64| num(10f64.powf(v / 20.0));
    match fx.kind {
        FxKind::Amplify => {
            let gain = fx.real(0);
            match gain {
                g if g <= -96.0 => Some("volume=0".into()),
                0.0 => None,
                g => Some(format!("volume={}dB", num(g))),
            }
        }
        FxKind::DynamicsProcessing => Some(format!(
            // 피크 감지, 채널 연결, 6dB 폭의 부드러운 무릎, 메이크업 없음(FilmCraft와 같다).
            "acompressor=threshold={}:ratio={}:attack={}:release={}:knee={}:makeup=1:detection=peak:link=maximum",
            db(fx.real(0)),
            num(fx.real(1).max(1.0)),
            num(compressor_ms(fx.real(2).clamp(0.1, 300.0), 2000.0)),
            num(compressor_ms(fx.real(3).clamp(1.0, 3000.0), 9000.0)),
            db(6.0)
        )),
        FxKind::HardLimiter => Some(format!(
            // 예측 시간은 5ms로 고정이고, 줄이는 입력 부스트는 0으로 본다(FilmCraft와 같다). 예측 시간만큼 늦어지는
            // 것은 되돌린다(FilmCraft도 지연을 메운다).
            "alimiter=level_in={}:limit={}:attack=5:release={}:level=0:latency=1",
            db(fx.real(1).max(0.0)),
            db(fx.real(0).clamp(-24.0, 0.0)),
            num(fx.real(3).clamp(1.0, 1000.0))
        )),
        FxKind::Delay => {
            let delay = (fx.real(0) * 1000.0).clamp(1.0, 2000.0);
            let (feedback, mix) = ((fx.real(1) / 100.0).min(0.95), fx.real(2) / 100.0);
            if mix <= 0.0 {
                return None;
            }
            // 원래 소리 × (1 − 믹스) + 믹스 × (지연 k번의 소리 × 피드백^(k−1))의 합.
            let echoes: Vec<(f64, f64)> = (1..=64)
                .map(|k| (delay * f64::from(k), mix * feedback.powi(k - 1)))
                .take_while(|(at, level)| *level > 0.001 && *at <= 90_000.0)
                .collect();
            let delays: Vec<String> = echoes.iter().map(|e| num(e.0)).collect();
            let decays: Vec<String> = echoes.iter().map(|e| num(e.1.min(1.0))).collect();
            Some(format!(
                "aecho=in_gain={}:out_gain=1:delays={}:decays={}",
                num(1.0 - mix),
                delays.join("|"),
                decays.join("|")
            ))
        }
        FxKind::Bandpass => Some(format!("bandpass=f={}:t=q:w={}", num(fx.real(0)), num(fx.real(1)))),
        FxKind::Bass => {
            let gain = fx.real(0);
            (gain != 0.0).then(|| format!("lowshelf=g={}:f=200:t=q:w=0.707", num(gain)))
        }
        FxKind::Treble => {
            let gain = fx.real(0);
            (gain != 0.0).then(|| format!("highshelf=g={}:f=4000:t=q:w=0.707", num(gain)))
        }
        FxKind::Highpass => Some(format!("highpass=f={}:p=2:t=q:w=0.707", num(fx.real(0)))),
        FxKind::Lowpass => Some(format!("lowpass=f={}:p=2:t=q:w=0.707", num(fx.real(0)))),
        FxKind::SimpleNotch => Some(format!("bandreject=f={}:t=q:w={}", num(fx.real(0)), num(fx.real(1)))),
        FxKind::SimpleEq => {
            let gain = fx.real(2);
            (gain != 0.0).then(|| {
                format!(
                    "equalizer=f={}:t=q:w={}:g={}",
                    num(fx.real(0)),
                    num(fx.real(1)),
                    num(gain)
                )
            })
        }
        FxKind::FillLeft => Some(stereo("c0=c1|c1=c1")),
        FxKind::FillRight => Some(stereo("c0=c0|c1=c0")),
        FxKind::SwapChannels => Some(stereo("c0=c1|c1=c0")),
        FxKind::InvertAudio => Some(stereo("c0=-1*c0|c1=-1*c1")),
        FxKind::StereoWidth => {
            let width = fx.real(0) / 100.0;
            if width == 1.0 {
                return None;
            }
            // 가운데(M)는 그대로, 양옆(S)은 너비만큼: L' = (1+w)/2·L + (1−w)/2·R.
            let (same, other) = ((1.0 + width) / 2.0, (1.0 - width) / 2.0);
            Some(stereo_matrix([[same, other], [other, same]]))
        }
        FxKind::ChannelMixer => {
            let (left, right) = (
                if fx.value(2) == 1 { -1.0 } else { 1.0 },
                if fx.value(5) == 1 { -1.0 } else { 1.0 },
            );
            let g = |i: usize| fx.real(i) / 100.0;
            let m = [[left * g(0), left * g(1)], [right * g(3), right * g(4)]];
            (m != [[1.0, 0.0], [0.0, 1.0]]).then(|| stereo_matrix(m))
        }
        FxKind::ChannelVolume => {
            let gain = |i: usize| {
                if fx.real(i) <= -96.0 {
                    0.0
                } else {
                    10f64.powf(fx.real(i) / 20.0)
                }
            };
            let (l, r) = (gain(0), gain(1));
            ((l, r) != (1.0, 1.0)).then(|| stereo_matrix([[l, 0.0], [0.0, r]]))
        }
        FxKind::Balance => {
            // 양수면 왼쪽을, 음수면 오른쪽을 일정 파워로 줄인다(FilmCraft와 같다).
            let p = (fx.real(0) / 100.0).clamp(-1.0, 1.0);
            let (l, r) = (
                (p.max(0.0) * std::f64::consts::FRAC_PI_2).cos(),
                ((-p).max(0.0) * std::f64::consts::FRAC_PI_2).cos(),
            );
            (p != 0.0).then(|| stereo_matrix([[l, 0.0], [0.0, r]]))
        }
        FxKind::StereoExpander => {
            // 가운데를 팬하고 양옆을 넓힌다: L' = M·gl + S, R' = M·gr − S(M = (L+R)/2, S = (L−R)/2·확장).
            let p = fx.real(0) / 100.0;
            let (gl, gr, w) = ((1.0 - p).min(1.0), (1.0 + p).min(1.0), fx.real(1) / 100.0);
            let m = [[(gl + w) / 2.0, (gl - w) / 2.0], [(gr - w) / 2.0, (gr + w) / 2.0]];
            (m != [[1.0, 0.0], [0.0, 1.0]]).then(|| stereo_matrix(m))
        }
        FxKind::MultitapDelay => {
            // 탭마다 지연 k번의 소리 × 피드백^(k−1) × 레벨을 더하고, 원래 소리와 믹스만큼 섞는다.
            let mix = fx.real(12) / 100.0;
            if mix <= 0.0 {
                return None;
            }
            let mut echoes: Vec<(f64, f64)> = Vec::new();
            for tap in 0..4 {
                let (delay, feedback, level) = (fx.real(tap * 3), fx.real(tap * 3 + 1) / 100.0, fx.real(tap * 3 + 2));
                let level = if level <= -96.0 { 0.0 } else { 10f64.powf(level / 20.0) };
                echoes.extend(
                    (1..=64)
                        .map(|k| (delay * f64::from(k), mix * level * feedback.powi(k - 1)))
                        .take_while(|(at, gain)| *gain > 0.001 && *at <= 90_000.0),
                );
            }
            if echoes.is_empty() {
                return Some(format!("volume={}", num(1.0 - mix)));
            }
            let delays: Vec<String> = echoes.iter().map(|e| num(e.0)).collect();
            let decays: Vec<String> = echoes.iter().map(|e| num(e.1.min(1.0))).collect();
            Some(format!(
                "aecho=in_gain={}:out_gain=1:delays={}:decays={}",
                num(1.0 - mix),
                delays.join("|"),
                decays.join("|")
            ))
        }
        FxKind::GraphicEq10 => {
            // 옥타브 폭의 피킹 밴드(Q = √2), 마지막은 마스터 게인.
            let mut filters: Vec<String> = GRAPHIC_EQ_10
                .iter()
                .enumerate()
                .filter(|(i, _)| fx.real(*i) != 0.0)
                .map(|(i, f)| {
                    format!(
                        "equalizer=f={}:t=q:w={}:g={}",
                        num(nyquist(*f, sample_rate)),
                        num(2f64.sqrt()),
                        num(fx.real(i))
                    )
                })
                .collect();
            if fx.real(10) != 0.0 {
                filters.push(format!("volume={}dB", num(fx.real(10))));
            }
            (!filters.is_empty()).then(|| filters.join(","))
        }
        FxKind::Flanger => {
            let (a, b) = (fx.real(0), fx.real(1));
            let feedback = fx.real(3).clamp(-95.0, 95.0) * if fx.value(5) == 1 { -1.0 } else { 1.0 };
            Some(format!(
                "aformat=channel_layouts=stereo,flanger=delay={}:depth={}:regen={}:width={}:speed={}:shape={}:phase={}:interp=linear",
                num(a.min(b).clamp(0.0, 30.0)),
                num((a - b).abs().min(10.0)),
                num(feedback),
                num(fx.real(8).clamp(0.0, 100.0)),
                num(fx.real(4).clamp(0.1, 10.0)),
                if fx.value(7) == 1 { "sinusoidal" } else { "triangular" },
                num(fx.real(2) / 360.0 * 100.0)
            ))
        }
        FxKind::DeHummer => {
            // 기본 주파수와 그 배음의 노치를 지나는 소리를, 험이 10^(게인/20)만 남도록 원래 소리와 섞는다.
            let wet = 1.0 - 10f64.powf(fx.real(1).min(0.0) / 20.0);
            if wet <= 0.0 {
                return None;
            }
            let base = if fx.value(0) == 0 { 50.0 } else { 60.0 };
            let notches: Vec<String> = (1..=fx.value(2).clamp(1, 10))
                .map(|k| base * f64::from(k))
                .filter(|f| *f < f64::from(sample_rate) * 0.45)
                .map(|f| format!("bandreject=f={}:t=q:w={}", num(f), num(fx.real(3).max(1.0))))
                .collect();
            let p = label();
            Some(format!(
                "asplit=2[{p}d][{p}w];[{p}w]{}[{p}n];[{p}d][{p}n]amix=inputs=2:weights='{} {}':normalize=0",
                notches.join(","),
                num(1.0 - wet),
                num(wet)
            ))
        }
        FxKind::DeNoise => {
            // 양 0–100%가 0–40dB 줄이기다. `afftdn`은 소리를 창(50ms)의 반만큼 늦추므로(9.1에서 잰 것) 그만큼 앞을
            // 버린다(뒤는 이 효과 목록 뒤의 `apad`가 채운다).
            let reduction = fx.real(0) * 0.4;
            (reduction > 0.0).then(|| {
                format!(
                    "afftdn=nr={}:tn=1,atrim=start_sample={}",
                    num(reduction.clamp(0.01, 97.0)),
                    (f64::from(sample_rate) * 0.05).round() as u32 / 2
                )
            })
        }
        FxKind::PitchShifter => {
            // 길이는 그대로 두고 음높이만 바꾼다: 재생 속도를 바꾼 뒤 그만큼 늘리거나 줄인다.
            let semitones = (fx.real(0) + fx.real(1) / 100.0).clamp(-12.0, 12.0);
            if semitones == 0.0 {
                return None;
            }
            let ratio = 2f64.powf(semitones / 12.0);
            Some(format!(
                "asetrate={},aresample={sample_rate},atempo={}",
                (f64::from(sample_rate) * ratio).round(),
                num(1.0 / ratio)
            ))
        }
        FxKind::Mute => (fx.value(0) == 1).then(|| "volume=0".to_string()),
        FxKind::ParametricEq => parametric_eq(fx, sample_rate),
        FxKind::StudioReverb => {
            // 믹스 = 웻 / (드라이 + 웻)(둘 다 0이면 그대로). 원래 소리 × (1 − 믹스) + 젖은 소리 × 믹스.
            let (dry, wet) = (fx.real(3).max(0.0), fx.real(4).max(0.0));
            let mix = if dry + wet > 0.0 { wet / (dry + wet) } else { 0.0 };
            if mix <= 0.0 {
                return None;
            }
            let rt60 = crate::reverb::studio_rt60(fx.real(1));
            let (room, damping) = (fx.real(0) as f32, fx.real(2) as f32);
            let name = format!(
                "{}studio-{:016x}.wav",
                crate::hdr::FX_PREFIX,
                hash_of((fx.value(0), fx.value(1), fx.value(2), sample_rate))
            );
            let ir = || crate::reverb::studio(room, rt60 as f32, damping, sample_rate);
            let seconds = 0.02 + 1.5 * rt60 + 0.15;
            Some(convolved(&name, ir, seconds, sample_rate, (1.0 - mix, mix)))
        }
        FxKind::ConvolutionReverb => {
            let mix = fx.real(1) / 100.0;
            if mix <= 0.0 {
                return None;
            }
            let values: Vec<i32> = [0, 2, 3, 4, 5, 6].iter().map(|i| fx.value(*i)).collect();
            let name = format!(
                "{}convolution-{:016x}.wav",
                crate::hdr::FX_PREFIX,
                hash_of((values, sample_rate))
            );
            let ir = || {
                crate::reverb::convolution(
                    fx.value(0) as usize,
                    fx.real(2) as f32 / 100.0,
                    fx.real(3) as f32,
                    fx.real(4) as f32,
                    fx.real(5) as f32,
                    fx.real(6) as f32 / 100.0,
                    sample_rate,
                )
            };
            // 초기 반사는 120ms를 넘지 않는다.
            let seconds = crate::reverb::impulse_rt60(fx.value(0) as usize) * 1.1 + 0.13 + fx.real(5) / 1000.0;
            let gain = 10f64.powf(fx.real(7) / 20.0);
            Some(convolved(&name, ir, seconds, sample_rate, (1.0 - mix, mix * gain)))
        }
        FxKind::SingleBandCompressor => {
            let (ratio, output) = (fx.real(1), fx.real(4));
            if ratio <= 1.0 && output == 0.0 {
                return None;
            }
            // 피크 감지, 채널 연결, 무릎 없음(FilmCraft와 같다). 출력 게인은 줄일 수도 있어 따로 건다.
            let mut filters = vec![format!(
                "acompressor=threshold={}:ratio={}:knee=1:attack={}:release={}:makeup=1:detection=peak:link=maximum",
                db(fx.real(0)),
                num(ratio.clamp(1.0, 20.0)),
                num(compressor_ms(fx.real(2), 2000.0)),
                num(compressor_ms(fx.real(3), 9000.0))
            )];
            if output != 0.0 {
                filters.push(format!("volume={}dB", num(output)));
            }
            Some(filters.join(","))
        }
        FxKind::DeEsser => {
            // FilmCraft는 주파수 위(하이패스)의 힘이 전체 힘보다 임계값 넘게 크면 넘은 dB의 두 배(최대 감소량까지)만큼
            // 같은 주파수의 하이 셸프를 낮춘다. FFmpeg에는 두 힘을 나누는 감지기가 없어, 대사의 보통 크기(−20 dBFS)를
            // 기준으로 한 절대 임계값으로 본다. `adynamicequalizer`는 셸프를 비율·범위의 두 배 dB만큼 낮추므로(9.1에서
            // 잰 것) 비율 1, 범위는 최대 감소량의 반이다.
            let reduction = fx.real(2);
            if reduction <= 0.0 {
                return None;
            }
            let frequency = num(nyquist(fx.real(0), sample_rate));
            Some(format!(
                "adynamicequalizer=threshold={}:dfrequency={frequency}:dqfactor=0.7071:dftype=highpass:\
                 tfrequency={frequency}:tqfactor=0.7071:tftype=highshelf:mode=cutabove:ratio=1:range={}:\
                 attack=1:release=60",
                db(fx.real(1) - 20.0),
                num((reduction / 2.0).max(1.0))
            ))
        }
        _ => sound::audio(fx, sample_rate),
    }
}

/// 리버브: 두 채널의 평균을 임펄스 응답(`ir`, 왼쪽·오른쪽, 길이는 `seconds`초 이하)으로 컨볼루션한 젖은 소리 ×
/// `wet`와 원래 소리 × `dry`의 합. 임펄스 응답은 이 샘플 레이트의 WAV 파일 `name`으로 구워 두고(다르면 `afir`가
/// 몰래 리샘플한다) 이름으로 읽는다. `afir`는 늦추지 않고, 정규화 없이 그대로 컨볼루션한다.
fn convolved(
    name: &str,
    ir: impl FnOnce() -> [Vec<f32>; 2],
    seconds: f64,
    sample_rate: u32,
    (dry, wet): (f64, f64),
) -> String {
    if let Err(e) = crate::hdr::write_lut(name, || crate::reverb::wav(&ir(), sample_rate)) {
        log::warn!("could not write {name}: {e}");
    }
    let p = label();
    format!(
        "aformat=channel_layouts=stereo,asplit=2[{p}d][{p}w];[{p}w]pan=stereo|c0=0.5*c0+0.5*c1|c1=0.5*c0+0.5*c1[{p}m];\
         amovie=filename={name}[{p}h];[{p}m][{p}h]afir=irnorm=-1:irgain=1:maxir={}[{p}r];\
         [{p}d][{p}r]amix=inputs=2:weights='{} {}':normalize=0",
        seconds.ceil().clamp(1.0, 60.0),
        num(dry),
        num(wet)
    )
}

/// 필터 주파수의 위 끝: 나이퀴스트에 닿거나 넘으면 FFmpeg 필터는 소리를 그대로 두므로, FilmCraft처럼 0.49 × 샘플
/// 레이트로 맞춘다.
/// 그래픽 EQ(10밴드)의 밴드 주파수(Hz).
const GRAPHIC_EQ_10: [f64; 10] = [
    31.5, 63.0, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16_000.0,
];

fn nyquist(frequency: f64, sample_rate: u32) -> f64 {
    frequency.min(0.49 * f64::from(sample_rate))
}

/// `acompressor`의 어택·릴리스(ms): 레벨을 시간 상수 ms/4로 다듬으므로(9.1에서 잰 것) FilmCraft의 ms(이득을 그 시간
/// 상수로 다듬는다)에 4를 곱한다. `max`는 FFmpeg가 받는 최대다.
fn compressor_ms(ms: f64, max: f64) -> f64 {
    (ms * 4.0).clamp(0.01, max)
}

/// 파라메트릭 이퀄라이저(FilmCraft `FullParametricEq`): 하이 패스, 로우 셸프, 피킹 다섯, 하이 셸프, 로우 패스, 마스터
/// 게인 순서. 패스 필터는 기울기만큼 2차 버터워스 구간을 잇는다. 꺼졌거나 0 dB인 밴드는 그대로라 뺀다.
fn parametric_eq(fx: &Fx, sample_rate: u32) -> Option<String> {
    let f = |i: usize| num(nyquist(fx.real(i), sample_rate));
    // 2m차 버터워스의 구간별 Q.
    let pass = |kind: &str, on: usize| -> Vec<String> {
        if fx.value(on) != 1 {
            return Vec::new();
        }
        let m = f64::from(fx.value(on + 2) + 1);
        (0..m as i32)
            .map(|k| {
                let q = 1.0 / (2.0 * (std::f64::consts::PI * f64::from(2 * k + 1) / (4.0 * m)).cos());
                format!("{kind}=f={}:p=2:t=q:w={}", f(on + 1), num(q))
            })
            .collect()
    };
    let mut filters = pass("highpass", 1);
    for (band, kind) in [
        "lowshelf",
        "equalizer",
        "equalizer",
        "equalizer",
        "equalizer",
        "equalizer",
        "highshelf",
    ]
    .iter()
    .enumerate()
    {
        let at = 4 + 4 * band;
        if fx.value(at) == 1 && fx.value(at + 2) != 0 {
            filters.push(format!(
                "{kind}=f={}:t=q:w={}:g={}",
                f(at + 1),
                num(fx.real(at + 3)),
                num(fx.real(at + 2))
            ));
        }
    }
    filters.extend(pass("lowpass", 32));
    if fx.value(0) != 0 {
        filters.push(format!("volume={}dB", num(fx.real(0))));
    }
    (!filters.is_empty()).then(|| filters.join(","))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `kind`의 기본값에서 `changes`(자리, 값)만 바꾼 효과.
    fn effect(kind: FxKind, changes: &[(usize, i32)]) -> Fx {
        let mut fx = Fx::new(kind);
        for (i, v) in changes {
            fx.values[*i] = *v;
        }
        fx
    }

    fn video_of(kind: FxKind, changes: &[(usize, i32)]) -> Option<String> {
        video(&effect(kind, changes), (320, 180), "bilinear", None)
    }

    /// 라벨 번호를 지운 필터 문자열(같은 효과를 두 번 만든 것을 비교한다).
    fn unlabelled(chain: &str) -> String {
        let mut out = String::new();
        let mut rest = chain;
        while let Some(at) = rest.find("[fx") {
            out.push_str(&rest[..at + 3]);
            rest = rest[at + 3..].trim_start_matches(|c: char| c.is_ascii_digit());
        }
        out + rest
    }

    /// 필터 문자열 속 효과 파일 이름들(라벨 번호와 상관없이 비교한다).
    fn files(chain: &str) -> Vec<&str> {
        chain
            .match_indices("=fx-")
            .map(|(at, _)| chain[at + 1..].split([':', '[']).next().unwrap())
            .collect()
    }

    #[test]
    fn ultra_key_bakes_a_matte_and_a_colour_table() {
        let composite = video_of(FxKind::UltraKey, &[]).unwrap();
        let names = files(&composite);
        assert_eq!(names.len(), 2, "{composite}");
        assert!(names[0].starts_with("fx-ukm-") && names[1].starts_with("fx-ukc-"));
        assert!(composite.contains("colorchannelmixer=aa=0:ar=1") && composite.contains("c3_mode=multiply"));
        // 기본값에는 다듬기가 없다.
        assert!(!composite.contains("gblur"));
        // 알파 채널은 매트만, 색상 채널은 색만.
        let alpha = video_of(FxKind::UltraKey, &[(1, 1)]).unwrap();
        assert_eq!(files(&alpha), [names[0]]);
        assert!(!alpha.contains("blend"));
        let colour = video_of(FxKind::UltraKey, &[(1, 2)]).unwrap();
        assert_eq!(files(&colour), [names[1]]);
        // 설정이 기본값이면 매개변수를 바꿔도 같은 표다. 사용자 정의면 바뀐다.
        let edited = video_of(FxKind::UltraKey, &[(3, 0)]).unwrap();
        assert_eq!(files(&edited), names);
        let custom = video_of(FxKind::UltraKey, &[(2, 3), (3, 0)]).unwrap();
        assert_ne!(files(&custom)[0], names[0]);
        assert_eq!(files(&custom)[1], names[1], "transparency only changes the matte");
        // 강하게: 초크(흐림과 문턱), 부드럽게(흐림), 대비.
        let aggressive = video_of(FxKind::UltraKey, &[(2, 2)]).unwrap();
        assert_eq!(aggressive.matches("gblur").count(), 2, "{aggressive}");
        assert!(aggressive.contains("min(A,clip((B-12.750000)/0.950000,0,255))"));
        assert!(aggressive.contains("clip((val-127.500000)*1.400000+127.500000,0,255)"));
        // 번짐 억제도 색 보정도 없으면 색 표를 굽지 않는다.
        let plain = video_of(FxKind::UltraKey, &[(2, 3), (12, 0)]).unwrap();
        assert_eq!(files(&plain).len(), 1);
    }

    #[test]
    fn color_key_multiplies_alpha_by_the_distance_to_the_key() {
        // 기본값: 파랑(Y 0.0722, Cb 0.5), 허용치 0.01, 부드러움 0.01.
        let chain = video_of(FxKind::ColorKey, &[]).unwrap();
        assert!(chain.contains("c3_mode=multiply") && chain.contains("geq=r=0:g=0:b=0:a='"));
        assert!(
            chain.contains("/1.8556-(0.500000)") && chain.contains("abs(ld(0)-(0.072200))-0.010000)/0.010000,0,1)")
        );
        // 허용치 255, 페더 50: 0.61, 0.21.
        let wide = video_of(FxKind::ColorKey, &[(1, 255), (3, 500)]).unwrap();
        assert!(wide.contains("-0.610000)/0.210000,0,1)"), "{wide}");
        // 가장자리 얇게는 아무것도 바꾸지 않는다.
        assert_eq!(
            unlabelled(&video_of(FxKind::ColorKey, &[(2, 5)]).unwrap()),
            unlabelled(&chain)
        );
    }

    #[test]
    fn transform_maps_the_padded_corners_through_filmcrafts_matrix() {
        assert_eq!(video_of(FxKind::Transform, &[]), None);
        // 기준점과 위치를 함께 옮기면 그대로다.
        assert_eq!(video_of(FxKind::Transform, &[(0, 2500), (2, 2500)]), None);
        assert_eq!(video_of(FxKind::Transform, &[(10, 0)]).unwrap(), "lutrgb=a=0");
        // 가운데 기준 60 %: x' = 0.6·x + 64, y' = 0.6·y + 36. 여백 두른 324×184의 모서리 (−1.5, −1.5) → (63.1,
        // 35.1), 다시 +1.5.
        let smaller = video_of(FxKind::Transform, &[(5, 600)]).unwrap();
        assert!(
            smaller.starts_with(
                "pad=324:184:2:2:color=black@0,premultiply=inplace=1,perspective=x0=64.600000:y0=36.600000:\
                 x1=259.000000:y1=36.600000:x2=64.600000:y2=147.000000:x3=259.000000:y3=147.000000:\
                 sense=destination:interpolation=linear,unpremultiply=inplace=1,crop=320:180:2:2"
            ),
            "{smaller}"
        );
        // 50 % 이하는 FilmCraft처럼 원본을 반으로 줄인 뒤 옮긴다(사상에는 2배를 곱해 옮기기만 남는다). 25 %는
        // 두 번 줄인다.
        let half = video_of(FxKind::Transform, &[(5, 500)]).unwrap();
        assert!(half.starts_with("premultiply=inplace=1,scale=160:90:flags=area,unpremultiply=inplace=1,pad="));
        assert!(half.contains("x0=80.000000:y0=45.000000:x1=404.000000"), "{half}");
        let quarter = video_of(FxKind::Transform, &[(5, 250)]).unwrap();
        assert!(quarter.starts_with("premultiply=inplace=1,scale=80:45:flags=area,unpremultiply=inplace=1,pad="));
        // 회전 90°: 가로가 세로로(x' = −y + 250, y' = x − 70).
        let turned = video_of(FxKind::Transform, &[(9, 900)]).unwrap();
        assert!(
            turned.contains("x0=253.000000:y0=-70.000000:x1=253.000000:y1=254.000000"),
            "{turned}"
        );
        let faded = video_of(FxKind::Transform, &[(10, 250)]).unwrap();
        assert!(faded.ends_with(",lutrgb=a='val*0.250000'"), "{faded}");
    }

    #[test]
    fn mirror_reflects_the_far_side_of_the_line() {
        // 가운데, 0°: x' = 320 − x, 오른쪽(X + 0.5 > 160)만 바꾼다.
        let chain = video_of(FxKind::Mirror, &[]).unwrap();
        assert!(
            chain.contains("perspective=x0=323.000000:y0=0.000000:x1=-1.000000:y1=0.000000"),
            "{chain}"
        );
        assert!(chain.contains("255*gt((X+0.5-(160.000000))*(1.000000)+(Y+0.5-(90.000000))*(0.000000),0)"));
        assert!(chain.ends_with("maskedmerge=planes=15"));
        // 90°: 아래쪽을 바꾼다(y' = 180 − y).
        let down = video_of(FxKind::Mirror, &[(2, 900)]).unwrap();
        assert!(down.contains("x0=0.000000:y0=183.000000"), "{down}");
    }

    #[test]
    fn directional_blur_doubles_its_shift_each_stage() {
        assert_eq!(video_of(FxKind::DirectionalBlur, &[(1, 2)]), None);
        // 길이 0.3: 표본 2개(±0.3), 한 단계.
        let short = video_of(FxKind::DirectionalBlur, &[(1, 3)]).unwrap();
        assert_eq!(short.matches("mix=inputs=2").count(), 1);
        assert!(
            short.contains("perspective=x0=0.000000:y0=-0.300000:x1=320.000000:y1=-0.300000"),
            "{short}"
        );
        // 90°, 길이 3: 표본 6개 → 8개(세 단계), 간격 6/7, 옮김 3/7, 6/7, 12/7(가로).
        let three = video_of(FxKind::DirectionalBlur, &[(0, 900), (1, 30)]).unwrap();
        assert_eq!(three.matches("mix=inputs=2").count(), 3);
        for a in ["0.428571", "0.857143", "1.714286"] {
            assert!(
                three.contains(&format!("x0={a}:y0=0.000000")) && three.contains(&format!("x0=-{a}:y0=0.000000")),
                "{a}: {three}"
            );
        }
        assert!(three.starts_with("premultiply=inplace=1,") && three.ends_with(",unpremultiply=inplace=1"));
        // 길이가 아무리 길어도 표본은 64개(여섯 단계)다.
        let long = video_of(FxKind::DirectionalBlur, &[(1, 10_000)]).unwrap();
        assert_eq!(long.matches("mix=inputs=2").count(), 6);
    }

    #[test]
    fn unsharp_mask_adds_the_difference_above_the_threshold() {
        let chain = video_of(FxKind::UnsharpMask, &[]).unwrap();
        assert!(chain.contains("gblur=sigma=1.000000:steps=3"), "{chain}");
        assert!(chain.contains("c0_expr='if(gte(abs(A-B),0.000000),clip(A+(A-B)*0.500000,0,255),A)'"));
        assert!(chain.ends_with(":c3_expr=A"));
        let edged = video_of(FxKind::UnsharpMask, &[(0, 300), (1, 25), (2, 10)]).unwrap();
        assert!(
            edged.contains("gblur=sigma=2.500000") && edged.contains("gte(abs(A-B),10.000000),clip(A+(A-B)*3.000000")
        );
        assert_eq!(video_of(FxKind::UnsharpMask, &[(0, 0)]), None);
        assert_eq!(video_of(FxKind::UnsharpMask, &[(1, 3)]), None);
    }

    #[test]
    fn proc_amp_bakes_a_table_only_for_hue_and_saturation() {
        assert_eq!(video_of(FxKind::ProcAmp, &[]), None);
        // 한 바퀴 돌린 색조는 그대로다.
        assert_eq!(video_of(FxKind::ProcAmp, &[(2, 3600)]), None);
        assert_eq!(
            video_of(FxKind::ProcAmp, &[(0, 500), (1, 2000)]).unwrap(),
            per_channel("clip((val-127.5)*2.000000+127.5+51.000000,0,255)")
        );
        let turned = video_of(FxKind::ProcAmp, &[(2, 1200)]).unwrap();
        assert!(turned.starts_with("lut3d=file=fx-procamp-") && turned.ends_with(".cube:interp=tetrahedral"));
        assert_ne!(turned, video_of(FxKind::ProcAmp, &[(3, 500)]).unwrap());
    }

    #[test]
    fn rounded_crop_masks_with_a_rounded_rectangle_distance() {
        // 둥글기 40, 자르지 않음: 가운데 (160, 90), 반폭 120·50.
        let chain = video_of(FxKind::RoundedCrop, &[]).unwrap();
        assert!(
            chain.contains("st(0,abs(X+0.5-160.000000)-120.000000);st(1,abs(Y+0.5-90.000000)-50.000000)"),
            "{chain}"
        );
        assert!(chain.contains("-40.000000);clip(0.5-ld(2),0,1))'") && !chain.contains("maskedmerge"));
        // 둥글기는 짧은 변의 반까지: 위아래 40 %씩 자르면 높이 36, 둥글기 18.
        let thin = video_of(FxKind::RoundedCrop, &[(1, 400), (3, 400)]).unwrap();
        assert!(thin.contains("-18.000000);clip("), "{thin}");
        // 테두리와 페더.
        let framed = video_of(FxKind::RoundedCrop, &[(4, 0), (5, 50), (6, 30), (7, 0xFF0000)]).unwrap();
        assert!(framed.contains("color=c=0xFF0000") && framed.contains("clip(0.5-ld(2)-3.000000,0,1)"));
        assert!(framed.contains("clip(-ld(2)/5.000000,0,1)"));
        assert_eq!(video_of(FxKind::RoundedCrop, &[(4, 0)]), None);
    }

    fn audio_of(kind: FxKind, changes: &[(usize, i32)], sample_rate: u32) -> Option<String> {
        audio(&effect(kind, changes), sample_rate)
    }

    /// 0.1초에 0.5 크기의 임펄스(두 채널)가 있는 1초 소리에 `chain`을 건 결과(LUT 폴더에서 FFmpeg를 돌린다).
    fn impulse_through(chain: &str, sample_rate: u32) -> Vec<f32> {
        let tools = katarina_testkit::tools();
        let at = sample_rate / 10;
        let source = format!("aevalsrc='if(eq(n,{at}),0.5,0)|if(eq(n,{at}),0.5,0)':s={sample_rate}:d=1");
        katarina_testkit::f32_samples(&katarina_testkit::run(
            std::process::Command::new(&tools.ffmpeg)
                .current_dir(crate::hdr::lut_dir())
                .args(["-hide_banner", "-loglevel", "error", "-f", "lavfi", "-i", &source])
                .args(["-filter_complex", &format!("[0]{chain}[out]"), "-map", "[out]"])
                .args(["-f", "f32le", "pipe:1"]),
        ))
    }

    /// 임펄스(0.5, 0.1초)의 응답이 원래 소리 × `dry` + 임펄스 응답 × `wet`과 같은지(늦지 않고 크기가 맞는지).
    fn assert_convolved(out: &[f32], ir: &[Vec<f32>; 2], sample_rate: u32, dry: f32, wet: f32) {
        let at = (sample_rate / 10) as usize;
        assert!(
            out[..2 * at].iter().all(|v| v.abs() < 1e-6),
            "nothing before the impulse"
        );
        let mut worst = 0f32;
        for n in 0..(out.len() / 2 - at).min(ir[0].len()) {
            for c in 0..2 {
                let want = 0.5 * wet * ir[c][n] + if n == 0 { 0.5 * dry } else { 0.0 };
                worst = worst.max((out[2 * (at + n) + c] - want).abs());
            }
        }
        assert!(worst < 2e-5, "differs by {worst}");
    }

    #[test]
    fn studio_reverb_convolves_with_the_filmcraft_network_impulse() {
        // 기본값: 드라이 90, 웻 35 → 믹스 0.28.
        let chain = audio_of(FxKind::StudioReverb, &[], 48_000).unwrap();
        assert!(chain.starts_with("aformat=channel_layouts=stereo,asplit=2"), "{chain}");
        assert!(chain.contains("afir=irnorm=-1:irgain=1:maxir=3[") && chain.contains("weights='0.720000 0.280000'"));
        assert_eq!(files(&chain).len(), 1);
        assert!(files(&chain)[0].starts_with("fx-studio-") && files(&chain)[0].ends_with(".wav"));
        let ir = crate::reverb::studio(50.0, crate::reverb::studio_rt60(50.0) as f32, 50.0, 48_000);
        assert_convolved(&impulse_through(&chain, 48_000), &ir, 48_000, 0.72, 0.28);
        // 웻 0이면(드라이도 0이어도) 그대로다. 샘플 레이트가 다르면 다른 파일이다.
        assert_eq!(audio_of(FxKind::StudioReverb, &[(4, 0)], 48_000), None);
        assert_eq!(audio_of(FxKind::StudioReverb, &[(3, 0), (4, 0)], 48_000), None);
        assert_ne!(
            files(&audio_of(FxKind::StudioReverb, &[], 44_100).unwrap()),
            files(&chain)
        );
    }

    #[test]
    fn convolution_reverb_bakes_predelay_and_width_into_the_impulse() {
        // 대형 홀, 믹스 40 %, 공간 80 %, 고역 감쇠 8 kHz, 프리딜레이 12.3 ms, 너비 60 %, 게인 −6 dB, 44.1 kHz.
        let changes = [(0, 2), (1, 40), (2, 80), (4, 8000), (5, 123), (6, 60), (7, -60)];
        let chain = audio_of(FxKind::ConvolutionReverb, &changes, 44_100).unwrap();
        let wet = 0.4 * 10f32.powf(-0.3);
        assert!(
            chain.contains(&format!("weights='0.600000 {}'", num(f64::from(wet)))),
            "{chain}"
        );
        let ir = crate::reverb::convolution(2, 0.8, 10.0, 8000.0, 12.3, 0.6, 44_100);
        assert_convolved(&impulse_through(&chain, 44_100), &ir, 44_100, 0.6, wet);
        assert_eq!(audio_of(FxKind::ConvolutionReverb, &[(1, 0)], 48_000), None);
    }

    #[test]
    fn eq_compressor_and_de_esser_chains() {
        assert_eq!(audio_of(FxKind::ParametricEq, &[], 48_000), None);
        // 하이 패스 36 dB/oct는 2차 구간 셋(Q 0.517638, 0.707107, 1.931852), 로우 패스 22 kHz는 0.49 × 32 kHz로.
        let eq = audio_of(
            FxKind::ParametricEq,
            &[(1, 1), (2, 80), (3, 2), (6, 30), (32, 1), (33, 22_000), (0, -15)],
            32_000,
        )
        .unwrap();
        assert_eq!(
            eq,
            "highpass=f=80.000000:p=2:t=q:w=0.517638,highpass=f=80.000000:p=2:t=q:w=0.707107,\
             highpass=f=80.000000:p=2:t=q:w=1.931852,lowshelf=f=100.000000:t=q:w=0.710000:g=3.000000,\
             lowpass=f=15680.000000:p=2:t=q:w=0.707107,volume=-1.500000dB"
        );
        let comp = audio_of(FxKind::SingleBandCompressor, &[(1, 300), (3, 30_000), (4, -30)], 48_000).unwrap();
        assert_eq!(
            comp,
            "acompressor=threshold=0.100000:ratio=20.000000:knee=1:attack=40.000000:release=9000.000000:makeup=1:\
             detection=peak:link=maximum,volume=-3.000000dB"
        );
        assert_eq!(audio_of(FxKind::SingleBandCompressor, &[(1, 10)], 48_000), None);
        let de_esser = audio_of(FxKind::DeEsser, &[], 48_000).unwrap();
        assert!(de_esser.starts_with("adynamicequalizer=threshold=0.025119:dfrequency=6000.000000:"));
        assert!(de_esser.contains("tftype=highshelf:mode=cutabove:ratio=1:range=4.000000:attack=1:release=60"));
        assert!(
            audio_of(FxKind::DeEsser, &[(0, 12_000)], 22_050)
                .unwrap()
                .contains("dfrequency=10804.500000")
        );
        assert_eq!(audio_of(FxKind::DeEsser, &[(2, 0)], 48_000), None);
    }

    #[test]
    fn fixed_effects_keep_filmcrafts_timing_and_bands() {
        // 하드 리미터는 예측 시간만큼 늦지 않는다.
        assert!(
            audio_of(FxKind::HardLimiter, &[], 48_000)
                .unwrap()
                .ends_with(":latency=1")
        );
        // 노이즈 제거는 창의 반(25 ms)을 버린다.
        let denoise = audio_of(FxKind::DeNoise, &[], 44_100).unwrap();
        assert!(denoise.ends_with(",atrim=start_sample=1102"), "{denoise}");
        // 그래픽 이퀄라이저의 16 kHz는 32 kHz에서 빠지지 않고 15.68 kHz로 맞춘다.
        let graphic = audio_of(FxKind::GraphicEq10, &[(9, 60)], 32_000).unwrap();
        assert_eq!(graphic, "equalizer=f=15680.000000:t=q:w=1.414214:g=6.000000");
        // 다이내믹 처리의 어택·릴리스는 4배(레벨을 ms/4로 다듬는다).
        let dynamics = audio_of(FxKind::DynamicsProcessing, &[], 48_000).unwrap();
        assert!(dynamics.contains(":attack=40.000000:release=400.000000:"), "{dynamics}");
        // 색상 노이즈를 끄면 초록의 노이즈를 빨강·파랑으로 복사한다.
        let mono = video_of(FxKind::Noise, &[(0, 500), (1, 0)]).unwrap();
        assert!(
            mono.contains("noise=c0s=100:c0f=t+u,colorchannelmixer=rr=0:rg=1:bg=1:bb=0"),
            "{mono}"
        );
    }
}
