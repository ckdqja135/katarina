//! 에코(FilmCraft `crates/render/src/vfx/temporal.rs` `echo`): 지금 장에 클립 시간으로 `k·에코 시간`만큼 떨어진 장들을
//! 무게를 곱해 겹친다.
//!
//! 효과 앞의 격자(클립 시계)는 시퀀스 한 프레임에 한 장이라, k번째 에코는 격자에서 `⌊k·dt·R⌋`장 떨어진 장이다(R은
//! 시퀀스 프레임 레이트). 그 장들은 효과 목록에서 에코 앞의 효과를 지난 그림이다. 구간 앞뒤의 장은 그래프가 미리
//! 읽어 둔다([`reach`]); 원본 밖은 첫 장이나 끝 장을 되풀이한다(FilmCraft는 그 에코를 뺀다). 겹치기는 곱한 투명도의
//! 16비트 선형 빛에서 한다(FilmCraft는 부동소수라 1을 넘는 값도 남지만 여기서는 1에서 잘린다).

use katarina_core::{FrameRate, Fx, FxKind};

use super::glow::{linear, straight};
use super::{Clock, label, num};

/// 에코 하나의 필터. 에코가 없으면(수 0, 시간 0) `None`. 클립 시계가 없으면(조정 레이어) 그리지 않는다.
pub(super) fn video(fx: &Fx, clock: Option<&Clock>) -> Option<String> {
    if fx.kind != FxKind::Echo {
        return None;
    }
    let clock = clock?;
    let offsets = offsets(fx, clock.rate)?;
    let w0 = fx.real(2).clamp(0.0, 1.0);
    if w0 <= 0.0 {
        // 무게가 모두 0이다: 투명한 검정(FilmCraft는 혼합의 0/0도 0으로 둔다).
        return Some("format=gbrap,colorchannelmixer=rr=0:gg=0:bb=0:aa=0".into());
    }
    let decay = fx.real(3).max(0.0);
    let weights: Vec<f64> = (0..=offsets.len()).map(|k| w0 * decay.powi(k as i32)).collect();
    let p = label();
    let n = offsets.len();
    let copies: String = (0..=n).map(|k| format!("[{p}c{k}]")).collect();
    let mut out = format!("{},split={}{copies}", linear(), n + 1);
    // 역방향 조각은 격자가 원본 순서라, 클립 시간으로 앞의 장이 격자의 뒤에 있다.
    let flip = if clock.reverse { -1 } else { 1 };
    let mixed = matches!(fx.value(4), 0 | 6);
    let mut layers = Vec::new();
    for k in 0..=n {
        let mut filters = Vec::new();
        let g = if k == 0 { 0 } else { flip * offsets[k - 1] };
        if g < 0 {
            filters.push(format!("tpad=start={}:start_mode=clone", -g));
        } else if g > 0 {
            filters.push(format!(
                "trim=start_frame={g},setpts=PTS-{g}/FRAME_RATE/TB,tpad=stop={g}:stop_mode=clone"
            ));
        }
        // 더하기와 혼합은 `mix`가 무게를 곱한다.
        if !mixed && weights[k] != 1.0 {
            let w = num(weights[k]);
            filters.push(format!("colorchannelmixer=rr={w}:gg={w}:bb={w}:aa={w}"));
        }
        if filters.is_empty() {
            layers.push(format!("{p}c{k}"));
        } else {
            out.push_str(&format!(";[{p}c{k}]{}[{p}s{k}]", filters.join(",")));
            layers.push(format!("{p}s{k}"));
        }
    }
    let end = straight();
    match fx.value(4) {
        // 더하기: Σ w·p(1에서 잘린다). 혼합: Σ w·p / Σ w.
        op @ (0 | 6) => {
            let inputs: String = layers.iter().map(|l| format!("[{l}]")).collect();
            let w: Vec<String> = weights.iter().map(|w| num(*w)).collect();
            out.push_str(&format!(
                ";{inputs}mix=inputs={}:weights='{}':scale={}:duration=first,{end}",
                n + 1,
                w.join(" "),
                if op == 0 { 1 } else { 0 }
            ));
        }
        // 최대, 최소, 스크린: 채널마다 차례로.
        op @ 1..=3 => {
            let mode = ["lighten", "darken", "screen"][op as usize - 1];
            let mut acc = layers[0].clone();
            for (k, layer) in layers.iter().enumerate().skip(1) {
                let tail = if k == n {
                    format!(",{end}")
                } else {
                    format!("[{p}f{k}]")
                };
                out.push_str(&format!(";[{acc}][{layer}]blend=all_mode={mode}:shortest=1{tail}"));
                acc = format!("{p}f{k}");
            }
        }
        // 뒤에 합성: 마지막 에코부터 앞의 장을 위에 얹어 지금 장이 맨 위다. 앞에 합성: 지금 장 위에 에코를 차례로 얹는다.
        op => {
            let (mut acc, tops): (String, Vec<usize>) = if op == 4 {
                (layers[n].clone(), (0..n).rev().collect())
            } else {
                (layers[0].clone(), (1..=n).collect())
            };
            for (i, &t) in tops.iter().enumerate() {
                let last = i + 1 == tops.len();
                out.push_str(&over(&layers[t], &acc, &format!("{p}o{i}"), last));
                if last {
                    out.push_str(&format!(",{end}"));
                }
                acc = format!("{p}o{i}");
            }
        }
    }
    Some(out)
}

/// 곱한 투명도의 `[top]`을 `[bottom]` 위에 얹는 문장들(top + bottom·(1 − top의 투명도), 16비트). `last`면 결과 라벨을
/// 붙이지 않고 다음 필터로 잇는다.
fn over(top: &str, bottom: &str, out: &str, last: bool) -> String {
    let tail = if last { String::new() } else { format!("[{out}]") };
    format!(
        ";[{top}]split[{out}t][{out}u];[{out}u]colorchannelmixer=rr=0:gg=0:bb=0:ra=1:ga=1:ba=1,\
         lutrgb=r=negval:g=negval:b=negval:a=negval[{out}i];[{bottom}][{out}i]blend=all_mode=multiply:shortest=1[{out}b];\
         [{out}t][{out}b]blend=all_mode=addition:shortest=1{tail}"
    )
}

/// 에코마다 클립 시간으로 떨어진 장 수(음수는 앞, FilmCraft가 시각 `t + k·dt`에 보이는 장). 에코가 없으면 `None`.
fn offsets(fx: &Fx, rate: FrameRate) -> Option<Vec<i64>> {
    let dt = fx.real(0);
    let n = fx.real(1).clamp(0.0, 30.0) as usize;
    if n == 0 || dt.abs() < 1e-6 {
        return None;
    }
    let fps = f64::from(rate.num()) / f64::from(rate.den());
    Some((1..=n).map(|k| (k as f64 * dt * fps + 1e-6).floor() as i64).collect())
}

/// 효과 목록의 에코들이 읽는 클립 시간의 (앞, 뒤) 장 수: 구간 앞뒤로 이만큼 더 읽어 효과를 지난 뒤 자른다.
pub(crate) fn reach(fx: &[Fx], rate: FrameRate) -> (i64, i64) {
    fx.iter()
        .filter(|f| f.enabled)
        .filter_map(|f| (f.kind == FxKind::Echo).then(|| offsets(f, rate)).flatten())
        .fold((0, 0), |(before, after), o| {
            let lo = o.iter().copied().min().unwrap_or(0).min(0);
            let hi = o.iter().copied().max().unwrap_or(0).max(0);
            (before - lo, after + hi)
        })
}
