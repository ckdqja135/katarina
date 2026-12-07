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

/// 켜져 있는 비디오 효과들의 필터(쉼표로 이은 것). `size`는 그림의 크기, `flags`는 크기를 바꿀 때의 방식이다.
/// 아무것도 하지 않는 효과는 뺀다.
pub(crate) fn video_chain(fx: &[Fx], size: (u32, u32), flags: &str) -> String {
    let filters: Vec<String> = fx
        .iter()
        .filter(|f| f.enabled)
        .filter_map(|f| video(f, size, flags))
        .collect();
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
        FxKind::DynamicsProcessing => (f.real(3) / 1000.0 * 5.0).clamp(0.05, 3.0),
        FxKind::HardLimiter => (f.real(3) / 1000.0 * 5.0).clamp(0.05, 2.0),
        FxKind::DeNoise => 1.0,
        FxKind::DeHummer | FxKind::Flanger => 0.2,
        FxKind::PitchShifter => 0.1,
        FxKind::Bandpass
        | FxKind::Bass
        | FxKind::Treble
        | FxKind::Highpass
        | FxKind::Lowpass
        | FxKind::SimpleNotch
        | FxKind::SimpleEq
        | FxKind::GraphicEq10 => 0.1,
        _ => 0.0,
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

/// 비디오 효과 하나의 필터. 아무것도 바꾸지 않는 값이면 `None`.
fn video(fx: &Fx, size: (u32, u32), flags: &str) -> Option<String> {
    let (w, h) = (f64::from(size.0.max(1)), f64::from(size.1.max(1)));
    match fx.kind {
        FxKind::GaussianBlur => {
            // 흐림 정도 하나가 표준 편차 0.5픽셀이다(FilmCraft와 같다).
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
            if fx.value(2) == 1 {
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
        FxKind::Noise => {
            let amount = fx.real(0) / 100.0;
            if amount <= 0.0 {
                return None;
            }
            // 칸(그레인 크기 픽셀)마다 프레임마다 −0.5–0.5의 고른 난수 × 양을 더한다. 회색 그림에 세기 100(±50)의
            // 노이즈를 만들어 크기를 맞추고 늘린 뒤, 원래 그림에 더한다(grainmerge: A + B − 128).
            let grain = fx.value(3).max(1) as u32;
            let (gw, gh) = (size.0.div_ceil(grain).max(1), size.1.div_ceil(grain).max(1));
            let gain = num(amount * 127.5 / 50.0);
            let noise = if fx.value(1) == 1 {
                "noise=c0s=100:c1s=100:c2s=100:allf=t+u".to_string()
            } else {
                "noise=c0s=100:c0f=t+u,colorchannelmixer=gr=1:gg=0:br=1:bb=0".to_string()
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
        FxKind::Mosaic => {
            // 블록 수로 블록 크기를 정한다(해상도와 상관없다). 블록마다 가운데의 색 하나.
            let across = fx.value(0).clamp(1, size.0 as i32);
            let down = fx.value(1).clamp(1, size.1 as i32);
            let soft = fx.real(3) / 100.0;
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
        _ => None,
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
            num(fx.real(2).clamp(0.1, 300.0)),
            num(fx.real(3).clamp(1.0, 3000.0)),
            db(6.0)
        )),
        FxKind::HardLimiter => Some(format!(
            // 예측 시간은 5ms로 고정이고, 줄이는 입력 부스트는 0으로 본다(FilmCraft와 같다).
            "alimiter=level_in={}:limit={}:attack=5:release={}:level=0",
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
            const BANDS: [f64; 10] = [
                31.5, 63.0, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16_000.0,
            ];
            let mut filters: Vec<String> = BANDS
                .iter()
                .enumerate()
                .filter(|(i, f)| fx.real(*i) != 0.0 && **f < f64::from(sample_rate) * 0.45)
                .map(|(i, f)| {
                    format!(
                        "equalizer=f={}:t=q:w={}:g={}",
                        num(*f),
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
            // 양 0–100%가 0–40dB 줄이기다.
            let reduction = fx.real(0) * 0.4;
            (reduction > 0.0).then(|| format!("afftdn=nr={}:tn=1", num(reduction.clamp(0.01, 97.0))))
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
        _ => None,
    }
}
