//! 키프레임이 있는 층과 소리의 FFmpeg 필터.
//!
//! 키프레임은 원본 프레임(시퀀스 프레임 격자)마다의 값이라, 원본 프레임을 변수로 둔 식으로 쓴다.
//! 키프레임 사이는 선형이고, 첫 키프레임 앞은 첫 값, 마지막 뒤는 마지막 값이다.
//!
//! - **모양**(위치·비율·비율 너비·회전·기준점): 화면에 맞춘 그림을 투명한 화면(출력보다 조금 크다) 가운데에
//!   두고, `perspective`로 그 화면의 네 모서리를 프레임마다 옮긴다(기준점을 위치에 놓고 그 둘레로 키우고
//!   돌린다). 프레임마다 크기가 바뀌는 필터 없이 같은 크기의 화면이 이어지므로 아래 층에 그대로 얹는다. 크게 키울 때는 화면에 맞춘 그림을 늘리므로,
//!   화면보다 큰 원본(4K 등)의 세부는 키프레임이 없을 때보다 덜 산다.
//! - **불투명도**: 2×2 화면에 프레임마다의 값을 `geq`로 쓰고 늘려, 투명도를 지운 그림과 원래 그림
//!   사이를 그 값으로 섞는다(`maskedmerge`). 프레임마다 명령을 보내는 방식과 달리 필터 문장이 키프레임
//!   수만큼만 길어진다.
//! - **소리**: 클립 게인·볼륨·채널 볼륨·패너를 곱한다([`sound`]). 레벨만 바뀌면 `volume`을 프레임마다,
//!   채널 볼륨이나 밸런스가 바뀌면 `aeval`로 표본마다 계산한다.

use katarina_core::{Animation, Effects, FrameRate, Property, VideoStreamInfo};

/// 출력 화면 둘레의 투명한 여백(픽셀): `perspective`가 가장자리 픽셀을 늘려 채우므로 그림 둘레를
/// 투명하게 둔다.
const MARGIN: u32 = 2;

/// 소수 여섯 자리 숫자.
fn num(v: f64) -> String {
    let v = if v.abs() < 5e-7 { 0.0 } else { v };
    format!("{v:.6}")
}

/// 키프레임 사이를 선형으로 잇는 식. `at`은 원본 프레임을 계산하는 식이다. FFmpeg 식은 90단계쯤 겹치면 읽지
/// 못하므로 구간을 반씩 나누는 나무 모양으로 쓴다(키프레임이 4000개여도 12단계쯤). 첫 구간은 앞으로, 마지막
/// 구간은 뒤로 값이 그대로 이어진다.
pub(crate) fn piecewise(keys: &[(i64, f64)], at: &str) -> String {
    // 같은 프레임의 키프레임은 뒤의 것만 남긴다(나누기 0을 피한다).
    let mut keys: Vec<(i64, f64)> = keys.to_vec();
    keys.dedup_by(|b, a| {
        let same = a.0 == b.0;
        if same {
            a.1 = b.1;
        }
        same
    });
    match keys.as_slice() {
        [] => "0".to_string(),
        [(_, v)] => num(*v),
        _ => tree(&keys, at),
    }
}

/// 키프레임 둘 이상을 잇는 식: 하나의 구간이면 그 직선, 아니면 가운데 키프레임에서 나눈다.
fn tree(keys: &[(i64, f64)], at: &str) -> String {
    if let [(f0, v0), (f1, v1)] = keys {
        return format!("{}+({})*clip(({at}-({f0}))/{},0,1)", num(*v0), num(v1 - v0), f1 - f0);
    }
    let mid = keys.len() / 2;
    format!(
        "if(lt({at},{}),{},{})",
        keys[mid].0,
        tree(&keys[..=mid], at),
        tree(&keys[mid..], at)
    )
}

/// 속성의 (원본 프레임, 값) 목록. 키프레임이 없으면 고정값 하나.
fn track(animation: &Animation, p: Property, effects: &Effects, center: (i32, i32)) -> Vec<(i64, (f64, f64))> {
    let keys = animation.of(p);
    if keys.is_empty() {
        let (x, y) = p.read(effects, center);
        return vec![(0, (f64::from(x), f64::from(y)))];
    }
    keys.iter()
        .map(|(f, (x, y))| (*f, (f64::from(*x), f64::from(*y))))
        .collect()
}

fn component(keys: &[(i64, (f64, f64))], pick: impl Fn((f64, f64)) -> f64) -> Vec<(i64, f64)> {
    keys.iter().map(|(f, v)| (*f, pick(*v))).collect()
}

/// 키프레임이 있는 층의 필터.
pub(crate) struct AnimatedLayer {
    /// 디코딩한 그림을 화면에 맞추고 투명한 화면 가운데에 두는 필터(fps 앞).
    pub prepare: String,
    /// 자른 뒤 붙이는 필터(앞에 쉼표): 모서리를 옮기고 출력 크기로 자른다. 결과는 (0, 0)에 얹는다.
    pub tail: String,
    /// 불투명도가 바뀌면 그 값(0–1)의 식(`N`은 층의 첫 장부터 센 프레임 번호).
    pub opacity: Option<String>,
    /// `prepare`가 낸 투명한 화면과, 원본 픽셀을 그 화면 픽셀로 옮기는 식: 마스크를 그릴 자리(`tail` 앞에 곱한다).
    pub raster: crate::mask::Raster,
}

/// 키프레임이 있는 층. `first`는 층의 첫 장의 원본 프레임, `output`은 시퀀스 크기(위치의 단위),
/// `size`는 그릴 크기다. `convert`는 원본을 보이는 크기로 바꾸고 주어진 `scale`과 끝 필터를 붙인다.
pub(crate) fn animated_layer(
    video: &VideoStreamInfo,
    effects: &Effects,
    animation: &Animation,
    first: i64,
    output: (u32, u32),
    size: (u32, u32),
    convert: impl Fn(&str, &str) -> String,
) -> AnimatedLayer {
    let (w, h) = (f64::from(size.0), f64::from(size.1));
    let (iw, ih) = (f64::from(video.width.max(1)), f64::from(video.height.max(1)));
    let fit = (w / iw).min(h / ih);
    // 그림은 화면에 맞춘 크기로 준비하고, 프레임 크기로 비율 조정이 꺼져 있으면 원본 크기가 되게 비율에 곱한다.
    let grow = effects.base_fit((video.width, video.height), size, output) / fit;
    let (pw, ph) = ((iw * fit).round().max(1.0) as u32, (ih * fit).round().max(1.0) as u32);
    let (cw, ch) = (size.0 + 2 * MARGIN, size.1 + 2 * MARGIN);
    let (ox, oy) = ((cw - pw) / 2, (ch - ph) / 2);
    let prepare = convert(
        &format!("scale={pw}:{ph}"),
        &format!("setsar=1,format=yuva444p,pad={cw}:{ch}:{ox}:{oy}:color=black@0"),
    );

    // 프레임마다의 값: 출력 픽셀의 가운데, 화면에 맞춘 크기에 대한 비율, 회전(라디안).
    let center = ((output.0 * 5) as i32, (output.1 * 5) as i32);
    let at = format!("(in-1+{first})");
    let (sx, sy) = (w / f64::from(output.0.max(1)), h / f64::from(output.1.max(1)));
    let position = track(animation, Property::Position, effects, center);
    let cx = piecewise(&component(&position, |(x, _)| x / 10.0 * sx), &at);
    let cy = piecewise(&component(&position, |(_, y)| y / 10.0 * sy), &at);
    let scale = piecewise(
        &component(&track(animation, Property::Scale, effects, center), |(v, _)| {
            v / 1000.0 * grow
        }),
        &at,
    );
    // 균일 비율이 꺼져 있으면 가로는 비율 너비다.
    let width = if effects.uniform_scale {
        scale.clone()
    } else {
        piecewise(
            &component(&track(animation, Property::ScaleWidth, effects, center), |(v, _)| {
                v / 1000.0 * grow
            }),
            &at,
        )
    };
    // 기준점(원본 가운데에서 잰 자리)을 화면에 맞춘 그림의 픽셀로.
    let (fx, fy) = (f64::from(pw) / iw, f64::from(ph) / ih);
    let anchor = track(animation, Property::Anchor, effects, center);
    let ax = piecewise(&component(&anchor, |(x, _)| x / 10.0 * fx), &at);
    let ay = piecewise(&component(&anchor, |(_, y)| y / 10.0 * fy), &at);
    let angle = piecewise(
        &component(&track(animation, Property::Rotation, effects, center), |(v, _)| {
            (v / 10.0).to_radians()
        }),
        &at,
    );
    // 투명한 화면의 네 모서리(그림 가운데에서 잰 것)가 갈 자리(여백을 더한 출력 화면 좌표): 기준점에서 잰 것을
    // (가로, 세로) 비율로 키우고 돌려 위치에 더한다.
    let (pcx, pcy) = (f64::from(ox) + f64::from(pw) / 2.0, f64::from(oy) + f64::from(ph) / 2.0);
    let m = f64::from(MARGIN);
    let corner = |ux: f64, uy: f64| {
        let (u, v) = (
            format!("({width})*({}-({ax}))", num(ux)),
            format!("({scale})*({}-({ay}))", num(uy)),
        );
        (
            format!("{}+{cx}+{u}*cos({angle})-{v}*sin({angle})", num(m)),
            format!("{}+{cy}+{u}*sin({angle})+{v}*cos({angle})", num(m)),
        )
    };
    let (cwf, chf) = (f64::from(cw), f64::from(ch));
    let corners = [
        corner(-pcx, -pcy),
        corner(cwf - pcx, -pcy),
        corner(-pcx, chf - pcy),
        corner(cwf - pcx, chf - pcy),
    ];
    let mut tail = String::from(",perspective=");
    for (k, (x, y)) in corners.iter().enumerate() {
        tail.push_str(&format!("x{k}='{x}':y{k}='{y}':"));
    }
    tail.push_str(&format!(
        "sense=destination:eval=frame,crop={}:{}:{MARGIN}:{MARGIN}",
        size.0, size.1
    ));

    let opacity_keys = animation.of(Property::Opacity);
    let opacity = if opacity_keys.is_empty() {
        if effects.opacity < 1000 {
            tail.push_str(&format!(",lutyuv=a=val*{}", num(f64::from(effects.opacity) / 1000.0)));
        }
        None
    } else {
        let keys: Vec<(i64, f64)> = opacity_keys
            .iter()
            .map(|(f, (v, _))| (*f, f64::from(*v) / 1000.0))
            .collect();
        Some(piecewise(&keys, &format!("(N+{first})")))
    };
    let raster = crate::mask::Raster {
        size: (cw, ch),
        scale: (fx, fy),
        offset: (f64::from(ox), f64::from(oy)),
    };
    AnimatedLayer {
        prepare,
        tail,
        opacity,
        raster,
    }
}

/// 그림 `picture`(`size`)의 투명도에 프레임마다 `opacity`(0–1 식)를 곱하는 문장들. 결과 라벨을 돌려준다.
pub(crate) fn fade_alpha(
    statements: &mut Vec<String>,
    picture: &str,
    opacity: &str,
    frames: i64,
    size: (u32, u32),
    rate: FrameRate,
    prefix: &str,
) -> String {
    let (keep, clear, zero, mask, out) = (
        format!("{prefix}k"),
        format!("{prefix}c"),
        format!("{prefix}z"),
        format!("{prefix}m"),
        format!("{prefix}o"),
    );
    let e = format!("255*clip({opacity},0,1)");
    statements.push(format!("[{picture}]split[{keep}][{clear}]"));
    statements.push(format!("[{clear}]lutyuv=a=0[{zero}]"));
    statements.push(format!(
        "color=c=black:s=2x2:r={}/{},format=yuva444p,geq=lum='{e}':cb='{e}':cr='{e}':a='{e}',\
         scale={}:{}:flags=neighbor,trim=end_frame={frames},setpts=PTS-STARTPTS[{mask}]",
        rate.num(),
        rate.den(),
        size.0,
        size.1
    ));
    statements.push(format!("[{zero}][{keep}][{mask}]maskedmerge[{out}]"));
    out
}

/// 이 값(dB) 이하의 게인은 정확히 0(무음)이다(FilmCraft `crates/render/src/audio.rs`의 `db_to_gain`).
const SILENT_DB: f64 = -96.0;

/// dB 식 `db`를 배율 식으로: −96dB 이하는 0. `extra`(dB)는 그 뒤에 더하는 고정 게인이다.
fn gain_expr(db: &str, extra: f64) -> String {
    format!("if(lte({db},{SILENT_DB}),0,pow(10,(({db})+({extra}))/20))")
}

/// 0.1dB 값의 배율(−96dB 이하는 0).
fn factor(tenths: i32) -> f64 {
    let db = f64::from(tenths) / 10.0;
    if db <= SILENT_DB { 0.0 } else { 10f64.powf(db / 20.0) }
}

/// 배율 숫자(소수 아홉 자리: −96dB 가까이도 정확하다).
fn coef(v: f64) -> String {
    format!("{v:.9}")
}

/// 패너 밸런스 `p`(−1–1)의 (왼쪽, 오른쪽) 배율(FilmCraft `crates/render/src/audio.rs`의 `pan_gains`): 가운데는
/// 둘 다 1이고, 한쪽으로 돌리면 다른 쪽이 −3dB 일정 파워 곡선으로 줄어 끝에서 0이 된다. 효과 패널의
/// 밸런스(`balance_a`)와는 다른 곡선이다.
fn pan_gains(p: f64) -> (f64, f64) {
    let a = (p + 1.0) * std::f64::consts::FRAC_PI_4;
    let k = std::f64::consts::SQRT_2;
    ((a.cos() * k).min(1.0), (a.sin() * k).min(1.0))
}

/// 소리 클립의 고정 효과 필터(앞에 쉼표, FilmCraft `crates/render/src/audio.rs`의 `mix_item`): 클립 게인 × 볼륨
/// 레벨(바이패스면 빼고) × 채널 볼륨(왼쪽·오른쪽, 바이패스면 빼고) × 패너(밸런스). dB 값은 저마다 −96dB
/// 이하면 무음이다. `t`(초)에 `rate`를 곱하고 `first`를 더한 값이 원본 프레임이다.
///
/// - 시간에 따라 바뀌는 것이 없으면: 양쪽이 같으면 `volume`(0dB면 비어 있다), 다르면 `pan`.
/// - 레벨만 바뀌면: `volume` 식을 프레임마다 계산하고, 채널 볼륨·패너는 고정값으로 곱한다.
/// - 채널 볼륨이나 밸런스가 바뀌면: `aeval`로 표본마다 양쪽을 계산한다(FilmCraft는 64표본마다).
pub(crate) fn sound(effects: &Effects, animation: Option<&Animation>, rate: FrameRate, first: i64) -> String {
    let gain = f64::from(effects.gain) / 10.0;
    if gain <= SILENT_DB {
        return ",volume=0".to_string();
    }
    let keys = |p: Property| animation.map_or(&[][..], |a| a.of(p));
    // 속성의 키프레임을 잇는 식(0.1 단위를 1 단위로).
    let tree = |p: Property| {
        let keys: Vec<(i64, f64)> = keys(p).iter().map(|(f, (v, _))| (*f, f64::from(*v) / 10.0)).collect();
        piecewise(&keys, &format!("(t*{}/{}+{first})", rate.num(), rate.den()))
    };
    let level = if effects.volume_bypass { 0 } else { effects.volume };
    let (cl, cr) = if effects.channel_bypass {
        (0, 0)
    } else {
        effects.channel
    };
    let level_moves = !effects.volume_bypass && !keys(Property::Volume).is_empty();
    let channel_moves = |p: Property| !effects.channel_bypass && !keys(p).is_empty();
    let balance_moves = !keys(Property::Balance).is_empty();
    let (pl, pr) = pan_gains(f64::from(effects.balance) / 1000.0);

    if channel_moves(Property::ChannelLeft) || channel_moves(Property::ChannelRight) || balance_moves {
        let g = if level_moves {
            gain_expr(&tree(Property::Volume), gain)
        } else {
            coef(factor(effects.gain) * factor(level))
        };
        let side = |p: Property, fixed: i32, pan: f64, trig: &str| {
            let c = if channel_moves(p) {
                gain_expr(&tree(p), 0.0)
            } else {
                coef(factor(fixed))
            };
            let pan = if balance_moves {
                format!("min(1,sqrt(2)*{trig}((({})/100+1)*PI/4))", tree(Property::Balance))
            } else {
                coef(pan)
            };
            format!("({g})*({c})*({pan})")
        };
        let (left, right) = (
            side(Property::ChannelLeft, cl, pl, "cos"),
            side(Property::ChannelRight, cr, pr, "sin"),
        );
        return format!(",aeval='val(0)*{left}|val(1)*{right}':c=same");
    }
    let (l, r) = (factor(cl) * pl, factor(cr) * pr);
    if level_moves {
        let expr = gain_expr(&tree(Property::Volume), gain);
        return match (l == r, l == 1.0) {
            (true, true) => format!(",volume='{expr}':eval=frame"),
            (true, false) => format!(",volume='({expr})*{}':eval=frame", coef(l)),
            (false, _) => format!(
                ",volume='{expr}':eval=frame,pan=stereo|c0={}*c0|c1={}*c1",
                coef(l),
                coef(r)
            ),
        };
    }
    let g = factor(effects.gain) * factor(level);
    if l != r {
        return format!(",pan=stereo|c0={}*c0|c1={}*c1", coef(g * l), coef(g * r));
    }
    if g * l == 0.0 {
        return ",volume=0".to_string();
    }
    // 가운데(채널 볼륨도 양쪽이 같다)면 dB를 0.1dB의 합으로 정확히 쓴다.
    match (effects.balance, effects.gain + level + cl) {
        (0, 0) => String::new(),
        (0, tenths) => format!(",volume={}dB", f64::from(tenths) / 10.0),
        _ => format!(",volume={}", coef(g * l)),
    }
}

/// 홀드 키프레임의 식: 그 자리까지 지난 마지막 키프레임의 값(첫 키프레임 앞은 첫 값). 반씩 나누는 나무 모양이다.
fn steps(keys: &[(i64, f64)], at: &str) -> String {
    match keys {
        [] => "0".to_string(),
        [(_, v)] => num(*v),
        _ => {
            let mid = keys.len() / 2;
            format!(
                "if(lt({at},{}),{},{})",
                keys[mid].0,
                steps(&keys[..mid], at),
                steps(&keys[mid..], at)
            )
        }
    }
}

/// 트랙 믹서의 필터(FilmCraft `crates/render/src/mixer.rs`의 `run_strip`, 앞에 쉼표 없음). 트랙의 소리를 다 이은 뒤에
/// 붙인다. 할 것이 없으면 `None`.
///
/// 순서: 모노 트랙이면 (L + R) / 2로 합치고 → 음소거 → 페이더(−96 dB 이하는 무음) → 팬(모노는 −3 dB 법칙 `cos a`·`sin a`,
/// 스테레오·적응형은 밸런스 `min(1, √2·cos a)`·`min(1, √2·sin a)`, `a = (p + 1)·π/4`). 키프레임이 없으면 `volume`이나
/// `pan`으로 곱하고, 있으면 `aeval`로 표본마다 계산한다(시각 `t`초는 계획의 처음부터, 키프레임과 같은 틱으로 잰다).
pub(crate) fn strip(strip: &katarina_core::TrackStrip) -> Option<String> {
    let tick = katarina_core::TICKS_PER_SECOND;
    let at = format!("(t*{tick})");
    let tree = |keys: &[katarina_core::LaneKey], hold: bool| {
        let keys: Vec<(i64, f64)> = keys.iter().map(|k| (k.at.0, f64::from(k.value) / 10.0)).collect();
        if hold { steps(&keys, &at) } else { piecewise(&keys, &at) }
    };
    let pan = f64::from(strip.pan) / 1000.0;
    if strip.animated() {
        let volume = if strip.volume_keys.is_empty() {
            num(f64::from(strip.volume) / 10.0)
        } else {
            tree(&strip.volume_keys, false)
        };
        // 음소거 키프레임은 0·1이므로 0.1 단위로 나눈 값의 0.05가 반이다.
        let mute = if strip.mute_keys.is_empty() {
            "1".to_string()
        } else {
            format!("if(gte({},0.05),0,1)", tree(&strip.mute_keys, true))
        };
        let gain = format!("{mute}*{}", gain_expr(&volume, 0.0));
        let p = if strip.pan_keys.is_empty() {
            num(pan * 100.0)
        } else {
            tree(&strip.pan_keys, false)
        };
        let angle = format!("(({p})/100+1)*PI/4");
        let (input, left, right) = if strip.mono {
            ("(val(0)+val(1))*0.5", format!("cos({angle})"), format!("sin({angle})"))
        } else {
            (
                "",
                format!("min(1,sqrt(2)*cos({angle}))"),
                format!("min(1,sqrt(2)*sin({angle}))"),
            )
        };
        let side = |ch: &str, law: &str| {
            let signal = if input.is_empty() { ch } else { input };
            format!("{signal}*({gain})*({law})")
        };
        return Some(format!(
            "aeval='{}|{}':c=same",
            side("val(0)", &left),
            side("val(1)", &right)
        ));
    }
    let g = factor(strip.volume);
    let a = (pan + 1.0) * std::f64::consts::FRAC_PI_4;
    if strip.mono {
        let (l, r) = (0.5 * g * a.cos(), 0.5 * g * a.sin());
        return Some(format!(
            "pan=stereo|c0={l}*c0+{l}*c1|c1={r}*c0+{r}*c1",
            l = coef(l),
            r = coef(r)
        ));
    }
    let (pl, pr) = pan_gains(pan);
    if pl != pr {
        return Some(format!("pan=stereo|c0={}*c0|c1={}*c1", coef(g * pl), coef(g * pr)));
    }
    match strip.volume {
        0 => None,
        _ if g == 0.0 => Some("volume=0".to_string()),
        tenths => Some(format!("volume={}dB", f64::from(tenths) / 10.0)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hold_keyframes_keep_the_last_value_until_the_next() {
        assert_eq!(steps(&[], "F"), "0");
        assert_eq!(steps(&[(10, 1.0)], "F"), "1.000000");
        assert_eq!(
            steps(&[(0, 0.0), (10, 1.0), (20, 0.0)], "F"),
            "if(lt(F,10),0.000000,if(lt(F,20),1.000000,0.000000))"
        );
    }

    #[test]
    fn static_strips_use_volume_or_pan_and_animated_ones_aeval() {
        use katarina_core::{LaneKey, Tick, TrackStrip};
        let plain = TrackStrip::default();
        assert_eq!(strip(&plain), None);
        let quiet = TrackStrip {
            volume: -60,
            ..TrackStrip::default()
        };
        assert_eq!(strip(&quiet).as_deref(), Some("volume=-6dB"));
        let silent = TrackStrip {
            volume: -960,
            ..TrackStrip::default()
        };
        assert_eq!(strip(&silent).as_deref(), Some("volume=0"));
        // 모노 트랙은 가운데에서 양쪽 0.7071(−3 dB)이다: (L + R) / 2 × 0.7071.
        let mono = TrackStrip {
            mono: true,
            ..TrackStrip::default()
        };
        assert_eq!(
            strip(&mono).as_deref(),
            Some("pan=stereo|c0=0.353553391*c0+0.353553391*c1|c1=0.353553391*c0+0.353553391*c1")
        );
        let keyed = TrackStrip {
            mute_keys: vec![LaneKey { at: Tick(0), value: 0 }, LaneKey { at: Tick(5), value: 1 }],
            ..TrackStrip::default()
        };
        let e = strip(&keyed).unwrap();
        assert!(e.starts_with("aeval='val(0)*(if(gte(if(lt((t*"), "{e}");
        assert!(e.ends_with(":c=same"));
    }

    #[test]
    fn piecewise_is_linear_between_keyframes_and_flat_outside() {
        assert_eq!(piecewise(&[], "F"), "0");
        assert_eq!(piecewise(&[(10, 2.5)], "F"), "2.500000");
        let e = piecewise(&[(0, 1.0), (10, 3.0), (20, 3.0)], "F");
        assert_eq!(
            e,
            "if(lt(F,10),1.000000+(2.000000)*clip((F-(0))/10,0,1),3.000000+(0.000000)*clip((F-(10))/10,0,1))"
        );
        // 같은 프레임의 키프레임은 뒤의 것만 남는다.
        assert_eq!(piecewise(&[(5, 1.0), (5, 4.0)], "F"), "4.000000");
    }

    #[test]
    fn many_keyframes_stay_shallow_enough_for_ffmpeg() {
        let keys: Vec<(i64, f64)> = (0..5000).map(|f| (f, f as f64)).collect();
        let e = piecewise(&keys, "F");
        let (mut depth, mut deepest) = (0i32, 0i32);
        for c in e.chars() {
            match c {
                '(' => {
                    depth += 1;
                    deepest = deepest.max(depth);
                }
                ')' => depth -= 1,
                _ => {}
            }
        }
        // FFmpeg는 90단계쯤에서 읽지 못한다.
        assert!(deepest < 40, "{deepest}");
    }
}
