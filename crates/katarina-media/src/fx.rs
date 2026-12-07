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

/// 켜져 있는 오디오 효과들의 필터(필터마다 앞에 쉼표). 아무것도 하지 않는 효과는 뺀다.
pub(crate) fn audio_chain(fx: &[Fx]) -> String {
    fx.iter()
        .filter(|f| f.enabled)
        .filter_map(audio)
        .map(|f| format!(",{f}"))
        .collect()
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
        _ => None,
    }
}

/// 오디오 효과 하나의 필터. 아무것도 바꾸지 않는 값이면 `None`. 채널을 다루는 효과는 먼저 스테레오로 맞춘다.
fn audio(fx: &Fx) -> Option<String> {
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
            let (same, other) = (num((1.0 + width) / 2.0), num((1.0 - width) / 2.0));
            Some(stereo(&format!("c0={same}*c0+{other}*c1|c1={other}*c0+{same}*c1")))
        }
        FxKind::Mute => (fx.value(0) == 1).then(|| "volume=0".to_string()),
        _ => None,
    }
}
