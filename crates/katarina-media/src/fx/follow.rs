//! 키프레임이 있는 효과 매개변수를 프레임마다 따르게 하는 필터(FilmCraft는 프레임마다 효과의 값을 다시 잰다).
//!
//! 값이 바뀌는 필터에 이름을 붙이고(`gblur@fx12`), 효과 앞에 `sendcmd`(소리는 `asendcmd`)를 둔다. 명령 파일에는
//! 원본 시각마다 그 필터의 옵션 값이 적혀 있다: 키프레임 구간을 1/1200초마다 재어(키프레임 자리는 그 시각
//! 그대로) 옵션 문자열이 바뀌는 곳마다 한 줄. 옵션 문자열은 그 시각의 값으로 고정한 효과([`Fx::at`])에서
//! 정지 효과와 같은 식으로 만든다.
//!
//! 효과 필터는 `-copyts`로 연 입력 바로 뒤에 붙으므로(소리는 원본 샘플 번호로 시각을 매긴 뒤) 필터가 보는
//! 시각이 곧 원본 시각이고, 키프레임도 원본 시각에 놓인다([`crate::graph`]). 명령 구간은 다음 바뀌는 곳에서
//! 끝나고 그 구간의 모든 옵션을 담는다: 프레임이 새 구간에 들어설 때만 명령이 가고, 중간부터 읽어도 그 프레임의
//! 구간 하나만 들어간다.
//!
//! 옵션을 바꾸면 필터가 다시 준비된다. `lutrgb`는 그때마다 표를 다시 만들어(1080p에서 명령 하나에 약 3 ms)
//! 값이 프레임마다 바뀌는 효과에는 `colorchannelmixer`(바꾸는 값이 거의 공짜)처럼 가벼운 필터를 쓴다.
//!
//! 매개변수의 구조(흐림의 여백, 아무것도 하지 않는 값에서 필터를 빼는 것)는 정지 효과와 달리 키프레임의 가장
//! 큰 값으로 정하고 필터를 늘 둔다.

use katarina_core::grade;
use katarina_core::{Fx, FxKind, TICKS_PER_SECOND, Tick};

use super::{GRAPHIC_EQ_10, LUMA, baked_lut, compressor_ms, hash_of, label, num, nyquist, rgb};

/// 재는 간격(틱): 1/1200초(24·25·30·50·60fps의 프레임 시각이 모두 이 격자 위에 있다).
const STEP: i64 = (TICKS_PER_SECOND / 1200) as i64;
/// 한 효과에서 재는 시각의 최대 수(아주 긴 키프레임 구간은 간격을 늘린다).
const MAX_SAMPLES: i64 = 60_000;

/// 필터 하나의 옵션들(이름, 값).
type Options = Vec<(&'static str, String)>;
/// 값을 따르는 필터 하나: 이름 붙인 필터와, 그 시각의 효과에서 옵션을 만드는 것.
type Target<'a> = (String, Box<dyn Fn(&Fx) -> Options + 'a>);

/// 값을 따르는 필터들을 모은다.
struct Follow<'a> {
    fx: &'a Fx,
    targets: Vec<Target<'a>>,
}

impl<'a> Follow<'a> {
    fn new(fx: &'a Fx) -> Self {
        Self {
            fx,
            targets: Vec::new(),
        }
    }

    /// 이름을 붙인 `filter`와 지금 값의 옵션들(`이름@번호=옵션=값:…`). 원본 시각마다 `options`로 다시 만든다.
    fn filter(&mut self, filter: &str, options: impl Fn(&Fx) -> Options + 'a) -> String {
        let name = format!("{filter}@{}", label());
        let now = options(self.fx);
        let text = now
            .iter()
            .map(|(k, v)| format!("{k}={}", quote(v)))
            .collect::<Vec<_>>()
            .join(":");
        self.targets.push((name.clone(), Box::new(options)));
        format!("{name}={text}")
    }

    /// `body`(이름 붙인 필터들을 쓰는 필터들) 앞에 명령 파일을 읽는 `sendcmd`를 둔다. 소리는 256샘플씩 나눠 그
    /// 단위로 값을 바꾼다(FilmCraft `crates/render/src/audio_fx.rs`와 같다).
    fn wrap(self, body: String, audio: bool) -> String {
        let file = commands(self.fx, &self.targets);
        if audio {
            format!("asetnsamples=n=256:p=0,asendcmd=f={file},{body}")
        } else {
            format!("sendcmd=f={file},{body}")
        }
    }
}

/// 필터 그래프 안의 옵션 값: 쉼표나 콜론이 있으면 작은따옴표로 감싼다.
fn quote(v: &str) -> String {
    if v.contains([',', ':', '(', ' ']) {
        format!("'{v}'")
    } else {
        v.to_string()
    }
}

/// 명령 파일을 LUT 폴더에 쓰고 그 이름을 돌려준다.
fn commands(fx: &Fx, targets: &[Target<'_>]) -> String {
    let lines = changes(fx, &|snapshot| {
        targets
            .iter()
            .flat_map(|(name, options)| {
                options(snapshot)
                    .into_iter()
                    .map(move |(k, v)| format!("[enter] {name} {k} '{v}'"))
            })
            .collect()
    });
    let mut text = String::new();
    for (i, (seconds, commands)) in lines.iter().enumerate() {
        let end = lines
            .get(i + 1)
            .map_or(String::new(), |(next, _)| format!("-{next:.6}"));
        text.push_str(&format!("{seconds:.6}{end} {};\n", commands.join(", ")));
    }
    let name = format!("{}cmd-{:016x}.txt", crate::hdr::FX_PREFIX, hash_of(&text));
    if let Err(e) = crate::hdr::write_lut(&name, || text) {
        log::warn!("could not write {name}: {e}");
    }
    name
}

/// 키프레임 구간을 재어 `make`(그 시각의 효과 → 명령들)가 바뀌는 시각(초)과 그 명령들. 처음 것은 0초다. 바뀌는
/// 자리는 앞뒤 잰 시각의 가운데로 둔다(키프레임 자리에서 바뀌는 홀드는 그보다 반 간격 앞).
fn changes(fx: &Fx, make: &dyn Fn(&Fx) -> Vec<String>) -> Vec<(f64, Vec<String>)> {
    let times = fx.keys.values().flatten().map(|k| k.at.0);
    let (Some(lo), Some(hi)) = (times.clone().min(), times.max()) else {
        return vec![(0.0, make(fx))];
    };
    let step = STEP.max((hi - lo) / MAX_SAMPLES + 1);
    let mut samples: Vec<i64> = (0..=(hi - lo) / step).map(|i| lo + i * step).collect();
    samples.extend(fx.keys.values().flatten().map(|k| k.at.0));
    samples.push(hi);
    samples.sort_unstable();
    samples.dedup();
    let mut out: Vec<(f64, Vec<String>)> = Vec::new();
    // 바로 앞에 잰 시각과 그때의 값들.
    let mut previous: Option<(i64, Vec<i32>)> = None;
    for t in samples {
        let snapshot = fx.at(Tick(t));
        let before = previous.replace((t, snapshot.values.clone()));
        if before.as_ref().is_some_and(|(_, v)| *v == snapshot.values) {
            continue;
        }
        let made = make(&snapshot);
        if out.last().is_none_or(|(_, last)| *last != made) {
            let at = before.map_or(0.0, |(b, _)| (b + t) as f64 / 2.0 / TICKS_PER_SECOND as f64);
            out.push((at, made));
        }
    }
    out
}

/// 숫자 매개변수 `index`의 가장 큰 실제 값(고정 값과 키프레임들).
fn peak(fx: &Fx, index: usize) -> f64 {
    let param = &fx.kind.params()[index];
    fx.keys
        .get(&index)
        .into_iter()
        .flatten()
        .map(|k| param.real(param.clamp(k.value.0)))
        .fold(fx.real(index), f64::max)
}

/// 키프레임이 있는 비디오 효과의 필터. 따를 수 없는 효과는 `None`(정지 값으로 그린다).
pub(super) fn video(fx: &Fx, size: (u32, u32)) -> Option<String> {
    let mut f = Follow::new(fx);
    let body = match fx.kind {
        FxKind::GaussianBlur | FxKind::GaussianBlurLegacy => {
            // 흐림 정도 하나가 표준 편차 0.5픽셀(정지 효과와 같다). 0.3 이하는 흐리지 않는다.
            let sigma = |fx: &Fx| {
                let s = (fx.real(0) * 0.5).min(1024.0);
                if s <= 0.3 { 0.0 } else { s }
            };
            let direction = fx.value(1);
            let options = move |fx: &Fx| {
                let s = sigma(fx);
                let (x, y) = match direction {
                    1 => (s, 0.0),
                    2 => (0.0, s),
                    _ => (s, s),
                };
                vec![("sigma", num(x.max(1e-3))), ("sigmaV", num(y.max(1e-3)))]
            };
            let blur = f.filter("gblur", options);
            if fx.kind == FxKind::GaussianBlur && fx.value(2) == 1 {
                blur
            } else {
                let m = ((peak(fx, 0) * 0.5).min(1024.0) * 3.0).ceil() as u32;
                format!(
                    "pad=iw+{0}:ih+{0}:{m}:{m}:black@0,premultiply=inplace=1,{blur},unpremultiply=inplace=1,\
                     crop={1}:{2}:{m}:{m}",
                    2 * m,
                    size.0,
                    size.1
                )
            }
        }
        FxKind::BrightnessContrast => {
            // 정지 효과의 `clip((값 − 127.5) × 대비 + 127.5 + 밝기)`를 채널 믹서로: 곱은 rr·gg·bb, 더하는 값은
            // 불투명하게 만든 투명도(255)에 곱하는 ra·ga·ba. 투명도는 원래 그림의 것으로 되돌린다. 믹서도 버림이다.
            let mixer = f.filter("colorchannelmixer", |fx: &Fx| {
                let k = 1.0 + fx.real(1) / 100.0;
                let offset = num((127.5 - 127.5 * k + 0.4 * fx.real(0) / 100.0 * 255.0) / 255.0);
                let k = num(k);
                vec![
                    ("rr", k.clone()),
                    ("gg", k.clone()),
                    ("bb", k),
                    ("ra", offset.clone()),
                    ("ga", offset.clone()),
                    ("ba", offset),
                ]
            });
            opaque_then(&mixer)
        }
        FxKind::Tint => {
            // 휘도(세 채널이 같다)를 검정·흰색 매핑 대상 사이의 색으로: 채널마다 검정 + (흰색 − 검정) × 휘도 / 255를
            // 믹서로(더하는 값은 불투명하게 만든 투명도에 곱한다, 정지 효과의 `lutrgb`처럼 버림).
            let tinted = f.filter("colorchannelmixer", |fx: &Fx| {
                let (black, white) = (rgb(fx.value(0)), rgb(fx.value(1)));
                let scale = |i: usize| num((white[i] - black[i]) / 255.0);
                let offset = |i: usize| num(black[i] / 255.0);
                vec![
                    ("rr", scale(0)),
                    ("gg", scale(1)),
                    ("bb", scale(2)),
                    ("ra", offset(0)),
                    ("ga", offset(1)),
                    ("ba", offset(2)),
                ]
            });
            let p = label();
            let blend = f.filter("blend", |fx: &Fx| {
                let o = num((fx.real(2) / 100.0).clamp(0.0, 1.0));
                vec![
                    ("c0_opacity", o.clone()),
                    ("c1_opacity", o.clone()),
                    ("c2_opacity", o),
                    ("c3_opacity", "0".to_string()),
                ]
            });
            format!("split=2[{p}o][{p}e];[{p}e]lutrgb=a=255,{LUMA},{tinted}[{p}d];[{p}d][{p}o]{blend}")
        }
        FxKind::Noise | FxKind::NoiseLegacy => {
            let grain = if fx.kind == FxKind::Noise {
                fx.value(3).max(1) as u32
            } else {
                1
            };
            let (gw, gh) = (size.0.div_ceil(grain).max(1), size.1.div_ceil(grain).max(1));
            let noise = if fx.value(1) == 1 {
                "noise=c0s=100:c1s=100:c2s=100:allf=t+u".to_string()
            } else {
                "noise=c0s=100:c0f=t+u,colorchannelmixer=rr=0:rg=1:bg=1:bb=0".to_string()
            };
            let gain = f.filter("lutrgb", |fx: &Fx| {
                let gain = num((fx.real(0) / 100.0).max(0.0) * 127.5 / 50.0);
                let expr = format!("clip((val-128)*{gain}+128,0,255)");
                vec![("r", expr.clone()), ("g", expr.clone()), ("b", expr)]
            });
            let p = label();
            format!(
                "split=2[{p}o][{p}g];[{p}g]lutrgb=r=128:g=128:b=128,scale={gw}:{gh}:flags=neighbor,{noise},\
                 {gain},scale={}:{}:flags=neighbor[{p}n];[{p}o][{p}n]\
                 blend=c0_mode=grainmerge:c1_mode=grainmerge:c2_mode=grainmerge:c3_mode=normal",
                size.0, size.1
            )
        }
        FxKind::Posterize => f.filter("lutrgb", |fx: &Fx| {
            let steps = f64::from(fx.value(0).clamp(2, 255) - 1);
            let expr = format!("round(round(val/255*{steps})/{steps}*255)");
            vec![("r", expr.clone()), ("g", expr.clone()), ("b", expr)]
        }),
        FxKind::Invert => {
            // 반전한 그림을 원래 그림과 섞는다(정지 효과와 같다). 알파 반전이면 투명도도 섞는다.
            let inverted = match fx.value(0) {
                1 => "lutrgb=r=negval",
                2 => "lutrgb=g=negval",
                3 => "lutrgb=b=negval",
                4 => "lutrgb=a=negval",
                _ => "lutrgb=r=negval:g=negval:b=negval",
            };
            let alpha = fx.value(0) == 4;
            let blend = f.filter("blend", move |fx: &Fx| {
                let o = num(1.0 - (fx.real(1) / 100.0).clamp(0.0, 1.0));
                vec![
                    ("c0_opacity", o.clone()),
                    ("c1_opacity", o.clone()),
                    ("c2_opacity", o.clone()),
                    ("c3_opacity", if alpha { o } else { "0".to_string() }),
                ]
            });
            let p = label();
            format!("split=2[{p}o][{p}e];[{p}e]{inverted}[{p}d];[{p}d][{p}o]{blend}")
        }
        FxKind::GammaCorrection => f.filter("lutrgb", |fx: &Fx| {
            let expr = format!("255*pow(val/255,{})", num(fx.real(0) / 10.0));
            vec![("r", expr.clone()), ("g", expr.clone()), ("b", expr)]
        }),
        FxKind::Mosaic | FxKind::MosaicLegacy => {
            // 블록 수만큼 줄였다가 그림 크기로 늘린다(정지 효과와 같다). 줄이는 크기를 바꾼다.
            let (width, height) = (size.0 as i32, size.1 as i32);
            let down = f.filter("scale", move |fx: &Fx| {
                vec![
                    ("w", fx.value(0).clamp(1, width).to_string()),
                    ("h", fx.value(1).clamp(1, height).to_string()),
                ]
            });
            let up = |flags: &str| format!("scale={}:{}:flags={flags}", size.0, size.1);
            if fx.kind == FxKind::MosaicLegacy {
                format!("{down}:flags=neighbor,{}", up("neighbor"))
            } else {
                // 부드러움: 블록 색과, 블록 격자를 부드럽게 이은 색을 그만큼 섞는다(0이면 블록 색 그대로).
                let blend = f.filter("blend", |fx: &Fx| {
                    let s = num((fx.real(3) / 100.0).clamp(0.0, 1.0));
                    vec![
                        ("c0_opacity", s.clone()),
                        ("c1_opacity", s.clone()),
                        ("c2_opacity", s.clone()),
                        ("c3_opacity", s),
                    ]
                });
                let p = label();
                format!(
                    "{down}:flags=neighbor,split=2[{p}a][{p}b];[{p}a]{}[{p}n];[{p}b]{}[{p}s];[{p}s][{p}n]{blend}",
                    up("neighbor"),
                    up("bilinear")
                )
            }
        }
        FxKind::ProcAmp => {
            // 밝기·대비는 밝기 및 대비처럼 채널 믹서로 따른다. 색조·채도(키프레임이 없다)는 그 앞에서 3D LUT로 건다.
            let mixer = f.filter("colorchannelmixer", |fx: &Fx| {
                let k = fx.real(1) / 100.0;
                let offset = num((127.5 - 127.5 * k + fx.real(0) / 100.0 * 0.4 * 255.0) / 255.0);
                let k = num(k);
                vec![
                    ("rr", k.clone()),
                    ("gg", k.clone()),
                    ("bb", k),
                    ("ra", offset.clone()),
                    ("ga", offset.clone()),
                    ("ba", offset),
                ]
            });
            let levels = opaque_then(&mixer);
            let (hue, saturation) = (fx.real(2).rem_euclid(360.0) / 360.0, fx.real(3) / 100.0);
            if hue == 0.0 && saturation == 1.0 {
                levels
            } else {
                let name = format!(
                    "{}procamp-hs-{:016x}.cube",
                    crate::hdr::FX_PREFIX,
                    hash_of((fx.value(2), fx.value(3)))
                );
                let (hue, saturation) = (hue as f32, saturation as f32);
                let turned = baked_lut(&name, 33, |c| {
                    let mut hsl = grade::rgb_to_hsl(c[0], c[1], c[2]);
                    hsl[0] = (hsl[0] + hue).rem_euclid(1.0);
                    hsl[1] = (hsl[1] * saturation).clamp(0.0, 1.0);
                    grade::hsl_to_rgb(hsl[0], hsl[1], hsl[2])
                });
                format!("{turned},{levels}")
            }
        }
        FxKind::Levels => {
            // 감마가 없으면 `colorlevels`가 입력 검정–흰색을 출력 검정–흰색으로 옮긴다(바꾸는 값이 거의 공짜). 감마가
            // 있으면(키프레임이 없다) 정지 효과의 식 그대로 표를 다시 만든다: 16비트로 나눠 계산하면 FFmpeg의 비트
            // 수 변환이 어두운 곳을 흩뜨려 감마가 그것을 키운다.
            fn unit(v: f64) -> String {
                num(v / 255.0)
            }
            fn all(names: [&'static str; 3], v: String) -> [(&'static str, String); 3] {
                names.map(|n| (n, v.clone()))
            }
            let exponent = 100.0 / fx.real(4).max(1.0);
            if exponent == 1.0 {
                f.filter("colorlevels", |fx: &Fx| {
                    let (black, white) = (fx.real(0), fx.real(1));
                    let white = if white == black { black + 1e-4 } else { white };
                    let mut options = Vec::new();
                    options.extend(all(["rimin", "gimin", "bimin"], unit(black)));
                    options.extend(all(["rimax", "gimax", "bimax"], unit(white)));
                    options.extend(all(["romin", "gomin", "bomin"], unit(fx.real(2))));
                    options.extend(all(["romax", "gomax", "bomax"], unit(fx.real(3))));
                    options
                })
            } else {
                f.filter("lutrgb", move |fx: &Fx| {
                    let [ib, iw, ob, ow] = [0, 1, 2, 3].map(|i| fx.real(i));
                    let span = if iw == ib { 1e-6 } else { iw - ib };
                    let expr = format!(
                        "{}+pow(clip((val-{})/{},0,1),{})*{}",
                        num(ob),
                        num(ib),
                        num(span),
                        num(exponent),
                        num(ow - ob)
                    );
                    vec![("r", expr.clone()), ("g", expr.clone()), ("b", expr)]
                })
            }
        }
        _ => return None,
    };
    Some(f.wrap(body, false))
}

/// 키프레임이 있는 오디오 효과의 필터. 따를 수 없는 효과는 `None`(정지 값으로 낸다).
pub(super) fn audio(fx: &Fx, sample_rate: u32) -> Option<String> {
    let mut f = Follow::new(fx);
    let hz = |fx: &Fx, i: usize| num(fx.real(i));
    // dB → 배율.
    let linear = |db: f64| num(10f64.powf(db / 20.0));
    // 볼륨(dB): −96 dB 이하는 무음.
    let level = |db: f64| {
        if db <= -96.0 {
            "0".to_string()
        } else {
            format!("{}dB", num(db))
        }
    };
    let body = match fx.kind {
        FxKind::Amplify => f.filter("volume", move |fx: &Fx| vec![("volume", level(fx.real(0)))]),
        // 바이패스면 정지 효과가 그대로 둔다.
        FxKind::Volume if fx.value(0) == 0 => f.filter("volume", move |fx: &Fx| vec![("volume", level(fx.real(1)))]),
        FxKind::ChannelVolume => {
            let gain = |db: f64| if db <= -96.0 { 0.0 } else { 10f64.powf(db / 20.0) };
            sides(&mut f, move |fx| (gain(fx.real(0)), gain(fx.real(1))))
        }
        FxKind::Balance => sides(&mut f, |fx| {
            // 양수면 왼쪽을, 음수면 오른쪽을 일정 파워로 줄인다(정지 효과와 같다).
            let p = (fx.real(0) / 100.0).clamp(-1.0, 1.0);
            (
                (p.max(0.0) * std::f64::consts::FRAC_PI_2).cos(),
                ((-p).max(0.0) * std::f64::consts::FRAC_PI_2).cos(),
            )
        }),
        FxKind::GraphicEq10 => {
            // 밴드마다 피킹 필터(Q = √2), 마지막은 마스터 게인. 키프레임이 있는 밴드는 늘 두고 게인을 바꾼다.
            let mut filters = Vec::new();
            for (i, band) in GRAPHIC_EQ_10.iter().enumerate() {
                let head = if fx.is_animated(i) {
                    f.filter("equalizer", move |fx: &Fx| vec![("g", num(fx.real(i)))])
                } else if fx.real(i) != 0.0 {
                    format!("equalizer=g={}", num(fx.real(i)))
                } else {
                    continue;
                };
                filters.push(format!(
                    "{head}:f={}:t=q:w={}",
                    num(nyquist(*band, sample_rate)),
                    num(2f64.sqrt())
                ));
            }
            if fx.is_animated(10) {
                filters.push(f.filter("volume", move |fx: &Fx| vec![("volume", level(fx.real(10)))]));
            } else if fx.real(10) != 0.0 {
                filters.push(format!("volume={}dB", num(fx.real(10))));
            }
            filters.join(",")
        }
        FxKind::GraphicEq20 => graphic(&mut f, fx, sample_rate, &super::sound::GEQ20, 0.5),
        FxKind::GraphicEq30 => graphic(&mut f, fx, sample_rate, &super::sound::GEQ30, 1.0 / 3.0),
        FxKind::ParametricEq => {
            // 하이 패스, 로우 셸프, 피킹 다섯, 하이 셸프, 로우 패스, 마스터 게인(정지 효과와 같은 순서). 켜진 밴드는
            // 키프레임이 있으면 늘 두고 주파수·게인·Q를 바꾼다. 켜기·기울기는 키프레임이 없다.
            let mut filters = Vec::new();
            pass(&mut f, fx, sample_rate, 1, "highpass", &mut filters);
            for (band, kind) in [
                "lowshelf",
                "equalizer",
                "equalizer",
                "equalizer",
                "equalizer",
                "equalizer",
                "highshelf",
            ]
            .into_iter()
            .enumerate()
            {
                let at = 4 + 4 * band;
                if fx.value(at) != 1 {
                    continue;
                }
                let keyed = (at + 1..at + 4).any(|i| fx.is_animated(i));
                if !keyed && fx.value(at + 2) == 0 {
                    continue;
                }
                let band = f.filter(kind, move |fx: &Fx| {
                    vec![
                        ("f", num(nyquist(fx.real(at + 1), sample_rate))),
                        ("w", num(fx.real(at + 3))),
                        ("g", num(fx.real(at + 2))),
                    ]
                });
                filters.push(format!("{band}:t=q"));
            }
            pass(&mut f, fx, sample_rate, 32, "lowpass", &mut filters);
            if fx.is_animated(0) {
                filters.push(f.filter("volume", move |fx: &Fx| vec![("volume", level(fx.real(0)))]));
            } else if fx.value(0) != 0 {
                filters.push(format!("volume={}dB", num(fx.real(0))));
            }
            if filters.is_empty() {
                "anull".to_string()
            } else {
                filters.join(",")
            }
        }
        FxKind::SingleBandCompressor => {
            // 피크 감지, 채널 연결, 무릎 없음(정지 효과와 같다). 비율 1이면 줄이지 않는다.
            let compressor = f.filter("acompressor", move |fx: &Fx| {
                vec![
                    ("threshold", linear(fx.real(0))),
                    ("ratio", num(fx.real(1).clamp(1.0, 20.0))),
                    ("attack", num(compressor_ms(fx.real(2), 2000.0))),
                    ("release", num(compressor_ms(fx.real(3), 9000.0))),
                ]
            });
            let gain = f.filter("volume", move |fx: &Fx| vec![("volume", level(fx.real(4)))]);
            format!("{compressor}:knee=1:makeup=1:detection=peak:link=maximum,{gain}")
        }
        FxKind::HardLimiter => {
            let limiter = f.filter("alimiter", move |fx: &Fx| {
                vec![
                    ("level_in", linear(fx.real(1).max(0.0))),
                    ("limit", linear(fx.real(0).clamp(-24.0, 0.0))),
                    ("release", num(fx.real(3).clamp(1.0, 1000.0))),
                ]
            });
            format!("{limiter}:attack=5:level=0:latency=1")
        }
        FxKind::Mute => f.filter("volume", |fx: &Fx| vec![("volume", (1 - fx.value(0)).to_string())]),
        FxKind::Bass => {
            let shelf = f.filter("lowshelf", |fx: &Fx| vec![("g", num(fx.real(0)))]);
            format!("{shelf}:f=200:t=q:w=0.707")
        }
        FxKind::Treble => {
            let shelf = f.filter("highshelf", |fx: &Fx| vec![("g", num(fx.real(0)))]);
            format!("{shelf}:f=4000:t=q:w=0.707")
        }
        FxKind::Highpass => {
            let pass = f.filter("highpass", move |fx: &Fx| vec![("f", hz(fx, 0))]);
            format!("{pass}:p=2:t=q:w=0.707")
        }
        FxKind::Lowpass => {
            let pass = f.filter("lowpass", move |fx: &Fx| vec![("f", hz(fx, 0))]);
            format!("{pass}:p=2:t=q:w=0.707")
        }
        FxKind::Bandpass => {
            let pass = f.filter("bandpass", move |fx: &Fx| {
                vec![("f", hz(fx, 0)), ("w", num(fx.real(1)))]
            });
            format!("{pass}:t=q")
        }
        FxKind::SimpleNotch => {
            let notch = f.filter("bandreject", move |fx: &Fx| {
                vec![("f", hz(fx, 0)), ("w", num(fx.real(1)))]
            });
            format!("{notch}:t=q")
        }
        FxKind::SimpleEq => {
            let eq = f.filter("equalizer", move |fx: &Fx| {
                vec![("f", hz(fx, 0)), ("w", num(fx.real(1))), ("g", num(fx.real(2)))]
            });
            format!("{eq}:t=q")
        }
        _ => return None,
    };
    Some(f.wrap(body, true))
}

/// 투명도를 255로 둔 그림에 `filter`(채널 믹서)를 걸고 투명도는 원래 그림의 것으로 되돌린다.
fn opaque_then(filter: &str) -> String {
    let p = label();
    format!(
        "split=2[{p}o][{p}e];[{p}e]lutrgb=a=255,{filter}[{p}d];[{p}d][{p}o]\
         blend=c0_opacity=1:c1_opacity=1:c2_opacity=1:c3_opacity=0"
    )
}

/// 왼쪽·오른쪽 채널에 따로 배율(`gains`: 그 시각의 효과 → (왼쪽, 오른쪽))을 건다: 채널을 나눠 `volume`을 걸고 다시
/// 묶는다.
fn sides<'a>(f: &mut Follow<'a>, gains: impl Fn(&Fx) -> (f64, f64) + Copy + 'a) -> String {
    let left = f.filter("volume", move |fx: &Fx| vec![("volume", num(gains(fx).0))]);
    let right = f.filter("volume", move |fx: &Fx| vec![("volume", num(gains(fx).1))]);
    let p = label();
    format!(
        "aformat=channel_layouts=stereo,channelsplit=channel_layout=stereo[{p}l][{p}r];[{p}l]{left}[{p}a];\
         [{p}r]{right}[{p}b];[{p}a][{p}b]join=inputs=2:channel_layout=stereo"
    )
}

/// 그래픽 이퀄라이저(20·30밴드): 밴드마다 `octaves` 옥타브 폭의 피킹(정지 효과와 같은 Q), 그 뒤 마스터 게인.
/// 키프레임이 있는 밴드는 늘 두고 게인을 바꾼다.
fn graphic<'a>(f: &mut Follow<'a>, fx: &Fx, sample_rate: u32, freqs: &[f64], octaves: f64) -> String {
    let p = 2f64.powf(octaves);
    let q = f64::from((p.sqrt() / (p - 1.0)) as f32);
    let mut filters = Vec::new();
    for (i, band) in freqs.iter().enumerate() {
        let head = if fx.is_animated(i) {
            f.filter("equalizer", move |fx: &Fx| vec![("g", num(fx.real(i)))])
        } else if fx.value(i) != 0 {
            format!("equalizer=g={}", num(fx.real(i)))
        } else {
            continue;
        };
        filters.push(format!("{head}:f={}:t=q:w={q:.9}", num(nyquist(*band, sample_rate))));
    }
    let master = freqs.len();
    if fx.is_animated(master) {
        filters.push(f.filter("volume", move |fx: &Fx| {
            vec![("volume", format!("{}dB", num(fx.real(master))))]
        }));
    } else if fx.value(master) != 0 {
        filters.push(format!("volume={}dB", num(fx.real(master))));
    }
    if filters.is_empty() {
        "anull".to_string()
    } else {
        filters.join(",")
    }
}

/// 파라메트릭 이퀄라이저의 패스 필터(켜짐 자리 `on`, 그다음 주파수, 기울기): 2m차 버터워스를 2차 구간으로 잇는다.
/// 주파수에 키프레임이 있으면 구간마다 따른다.
fn pass<'a>(f: &mut Follow<'a>, fx: &Fx, sample_rate: u32, on: usize, kind: &str, filters: &mut Vec<String>) {
    if fx.value(on) != 1 {
        return;
    }
    let m = f64::from(fx.value(on + 2) + 1);
    for k in 0..m as i32 {
        let q = 1.0 / (2.0 * (std::f64::consts::PI * f64::from(2 * k + 1) / (4.0 * m)).cos());
        let head = if fx.is_animated(on + 1) {
            f.filter(kind, move |fx: &Fx| {
                vec![("f", num(nyquist(fx.real(on + 1), sample_rate)))]
            })
        } else {
            format!("{kind}=f={}", num(nyquist(fx.real(on + 1), sample_rate)))
        };
        filters.push(format!("{head}:p=2:t=q:w={}", num(q)));
    }
}
