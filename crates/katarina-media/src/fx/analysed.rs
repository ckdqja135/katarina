//! 클립의 장들을 미리 분석해 움직이는 효과(FilmCraft `crates/render/src/vfx/temporal.rs` `warp_stabilizer`,
//! `auto_reframe`, `vfx/distort.rs` `auto_align`): 분석 결과([`crate::analysis`])로 장마다의 사상을 짓고
//! `perspective` 표로 옮긴다([`super::motion::warped`]). 결과가 없으면 아무것도 하지 않는다.
//!
//! 장 번호는 FilmCraft처럼 클립 시간 × 시퀀스 프레임 레이트를 반올림한 것이다. 매개변수의 키프레임은 쓰지 않는다
//! (고정 값).

use katarina_core::{Effects, Fx, FxKind};

use super::motion::{Clock, warped};
use super::{num, static_mask};
use crate::analysis::{self, Affine, IDENTITY, scale, then, translate};

/// FilmCraft가 매개변수를 읽는 값(f32를 f64로 넓힌 것).
fn f(fx: &Fx, i: usize) -> f64 {
    f64::from(fx.real(i) as f32)
}

/// 분석하는 효과 하나의 필터. 바꾸는 것이 없거나 분석 결과가 없으면 `None`.
pub(super) fn video(fx: &Fx, size: (u32, u32), clock: Option<&Clock>) -> Option<String> {
    if size.0 == 0 || size.1 == 0 {
        return None;
    }
    match fx.kind {
        FxKind::WarpStabilizer => stabilizer(fx, size, clock?),
        FxKind::AutoReframe => reframe(fx, size, clock?),
        FxKind::AutoAlign => align(fx, size, clock?),
        _ => None,
    }
}

/// 클립 시간 `seconds`에 보이는 분석한 장의 번호(`n`장 안으로).
fn index(clock: &Clock, seconds: f64, n: usize) -> usize {
    ((seconds * clock.rate.as_f64()).round().max(0.0) as usize).min(n.saturating_sub(1))
}

/// 읽는 장마다의 사상으로 옮긴 그림. 모두 항등이면 `None`.
fn moved(clock: &Clock, size: (u32, u32), clamp: bool, at: impl Fn(f64) -> Affine) -> Option<String> {
    let still = (0..clock.frames.max(1)).all(|k| {
        let m = at(clock.seconds(k));
        m.iter().zip(IDENTITY).all(|(a, b)| (a - b).abs() < 1e-9)
    });
    (!still).then(|| warped(clock, size, 1, clamp, |seconds, _| at(seconds)))
}

/// 워프 안정기: 분석한 카메라 길을 고르게 하거나(부드러운 동작) 멈춰(모션 없음) 장마다 그 길로 옮기고, 프레이밍대로
/// 가장자리를 다룬다.
fn stabilizer(fx: &Fx, size: (u32, u32), clock: &Clock) -> Option<String> {
    // 원근·하위 공간 왜곡도 유사 변환으로 따라간다(FilmCraft).
    let similarity = fx.value(2) != 0;
    let path = analysis::path(clock.clip?, similarity, fx.value(8) == 1)?;
    let fps = clock.rate.as_f64();
    let n = path.steps.len() + 1;
    let smooth = f(fx, 1) / 100.0 * fps;
    let crop_less = f(fx, 9) / 100.0;
    let corr = analysis::corrections(&path, smooth * (0.5 + crop_less), fx.value(0) == 1, fx.value(3) == 1);
    let framing = fx.value(4);
    let (aw, ah) = (path.w as f64, path.h as f64);
    let max_scale = (f(fx, 5) / 100.0).max(1.0);
    let safe = 1.0 + f(fx, 6) / 100.0;
    let extra = f(fx, 7) / 100.0;
    let zoom = match framing {
        2 => analysis::worst_cover(&corr, aw, ah, max_scale) * safe,
        _ => 1.0,
    } * extra;
    let (lw, lh) = (f64::from(size.0), f64::from(size.1));
    let s = lw / aw;
    let z = then(
        translate(lw / 2.0, lh / 2.0),
        then(scale(zoom), translate(-lw / 2.0, -lh / 2.0)),
    );
    let at = |seconds: f64| then(z, then(scale(s), then(corr[index(clock, seconds, n)], scale(1.0 / s))));
    match framing {
        // 자르기: 모든 장이 덮는 사각형 밖을 투명하게 한다.
        1 => {
            let worst = analysis::worst_cover(&corr, aw, ah, 4.0);
            let (mx, my) = (lw * (1.0 - 1.0 / worst) / 2.0, lh * (1.0 - 1.0 / worst) / 2.0);
            let moved = moved(clock, size, false, at);
            if mx <= 0.0 && my <= 0.0 {
                return moved;
            }
            let d = format!(
                "min(min(X+0.5-{},{}-X-0.5),min(Y+0.5-{},{}-Y-0.5))",
                num(mx),
                num(lw - mx),
                num(my),
                num(lh - my)
            );
            let mask = static_mask(&format!("clip({d}+0.5,0,1)"), size);
            Some(moved.map_or(mask.clone(), |m| format!("{m},{mask}")))
        }
        // 가장자리 합성: 옮긴 그림을, 가장자리를 늘려 옮긴 같은 그림 위에 얹는다.
        3 => {
            let clear = moved(clock, size, false, at)?;
            let smeared = warped(clock, size, 1, true, |seconds, _| at(seconds));
            let p = super::label();
            Some(format!(
                "split[{p}a][{p}b];[{p}a]{smeared}[{p}s];[{p}b]{clear}[{p}c];[{p}s][{p}c]overlay=format=auto"
            ))
        }
        _ => moved(clock, size, false, at),
    }
}

/// 자동 리프레임이 시퀀스 화면을 채우도록 키운 모션: 원본이 화면을 다 덮는 배율보다 작으면 그 배율로(클립의 다른
/// 모션 값은 그대로). 효과가 없거나 다른 종횡비면 그대로.
pub(crate) fn reframe_fill(look: &[Fx], effects: Effects, source: (u32, u32), output: (u32, u32)) -> Effects {
    let fills = look
        .iter()
        .any(|f| f.enabled && f.kind == FxKind::AutoReframe && f.value(4) == 0);
    if !fills || source.0 == 0 || source.1 == 0 {
        return effects;
    }
    let (rw, rh) = (
        f64::from(output.0) / f64::from(source.0),
        f64::from(output.1) / f64::from(source.1),
    );
    let need = (1000.0 * rw.max(rh) / rw.min(rh)).ceil() as i32;
    // 채우는 비율은 화면에 맞춘 크기에 대한 값이다.
    Effects {
        scale: effects.scale.max(need),
        scale_width: effects.scale_width.max(need),
        scale_to_frame: true,
        ..effects
    }
}

/// 자동 리프레임: 장마다 두드러진 곳(기울기 에너지의 무게 중심을 모션 사전 설정의 시간 동안 평균한 것)이 가운데에
/// 오게 옮기고 대상 화면을 채우게 키운다. "시퀀스"면 클립이 시퀀스 화면을 채우도록 키운 모션([`reframe_fill`])에서
/// 보이는 곳이 대상이다.
fn reframe(fx: &Fx, size: (u32, u32), clock: &Clock) -> Option<String> {
    let (lw, lh) = (f64::from(size.0), f64::from(size.1));
    let target = match fx.value(4) {
        0 => {
            let motion = reframe_fill(
                std::slice::from_ref(fx),
                clock.stamp.as_ref().map_or_else(Effects::default, |s| s.clip.effects),
                size,
                clock.frame,
            );
            let (sw, sh) = (f64::from(clock.frame.0), f64::from(clock.frame.1));
            let fit = (sw / lw).min(sh / lh);
            let (sx, sy) = motion.scale_xy();
            let k = fit * sx.min(sy);
            if k <= 0.0 {
                return None;
            }
            (sw / k, sh / k)
        }
        a => {
            let r = [16.0 / 9.0, 9.0 / 16.0, 1.0, 4.0 / 5.0, 16.0 / 9.0][a.clamp(0, 4) as usize];
            if lw / lh > r { (lh * r, lh) } else { (lw, lw / r) }
        }
    };
    let zoom_user = (f(fx, 3) / 100.0).max(1.0);
    let z = (target.0 / lw).max(target.1 / lh).max(1.0) * zoom_user;
    let (vw, vh) = (target.0.min(lw * z) / z, target.1.min(lh * z) / z);
    let (half, step) = [(1.0, 0.25), (0.5, 0.125), (0.15, 0.05)][fx.value(0).clamp(0, 2) as usize];
    let centroids = analysis::centroids(clock.clip?)?;
    if centroids.is_empty() {
        return None;
    }
    let fps = clock.rate.as_f64().max(1.0);
    let length = clock.length as f64 / fps;
    let off = (f(fx, 1), f(fx, 2));
    moved(clock, size, false, |now| {
        let mut acc = (0.0f64, 0.0f64, 0.0f64);
        let mut k = -half;
        while k <= half + 1e-9 {
            let t = now + k;
            if t >= -1e-9 && t <= length + 1e-9 {
                let id = ((t * fps).round().max(0.0) as usize).min(centroids.len() - 1);
                let (u, v) = centroids[id];
                let w = 1.0 - (k / (half + step)).abs();
                acc = (acc.0 + f64::from(u) * w, acc.1 + f64::from(v) * w, acc.2 + w);
            }
            k += step;
        }
        let subject = if acc.2 > 0.0 {
            (acc.0 / acc.2, acc.1 / acc.2)
        } else {
            (0.5, 0.5)
        };
        // 보이는 곳이 그림 밖으로 나가지 않게(가운데 둘레 반쪽 안으로) 둔다.
        let keep = |v: f64, lo: f64, hi: f64| v.min(hi).max(lo);
        let sx = keep(subject.0 * lw + off.0, vw / 2.0, lw - vw / 2.0);
        let sy = keep(subject.1 * lh + off.1, vh / 2.0, lh - vh / 2.0);
        if (z - 1.0).abs() < 1e-9 && (sx - lw / 2.0).abs() < 1e-6 && (sy - lh / 2.0).abs() < 1e-6 {
            return IDENTITY;
        }
        then(translate(lw / 2.0, lh / 2.0), then(scale(z), translate(-sx, -sy)))
    })
}

/// 자동 정렬: 장마다 보이는 부분(투명도의 경계 상자)을 가로·세로로 가장자리(여백만큼 떨어져)나 가운데로 옮긴다(정수
/// 픽셀). 투명도가 없는 원본은 그림 전체가 상자다.
fn align(fx: &Fx, size: (u32, u32), clock: &Clock) -> Option<String> {
    let (hz, vt) = (fx.value(0), fx.value(1));
    if hz == 0 && vt == 0 {
        return None;
    }
    let boxes = clock.clip.and_then(analysis::boxes);
    let (mx, my) = (f(fx, 2), f(fx, 3));
    let (fw, fh) = (f64::from(size.0), f64::from(size.1));
    moved(clock, size, false, |seconds| {
        let b = match &boxes {
            Some(list) if !list.is_empty() => list[index(clock, seconds, list.len())],
            _ => Some([0, size.0, 0, size.1]),
        };
        let Some([x0, x1, y0, y1]) = b.map(|b| b.map(f64::from)) else {
            return IDENTITY;
        };
        let dx = match hz {
            1 => mx - x0,
            2 => (fw - (x1 - x0)) / 2.0 - x0,
            3 => fw - mx - x1,
            _ => 0.0,
        };
        let dy = match vt {
            1 => my - y0,
            2 => (fh - (y1 - y0)) / 2.0 - y0,
            3 => fh - my - y1,
            _ => 0.0,
        };
        translate(dx.round(), dy.round())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sequence_target_fills_the_frame_and_keeps_larger_scales() {
        let fx = Fx::new(FxKind::AutoReframe);
        // 16:9 원본을 9:16 화면에: 맞춘 배율의 (16/9)² ≈ 3.16배.
        let e = reframe_fill(
            std::slice::from_ref(&fx),
            Effects::default(),
            (1920, 1080),
            (1080, 1920),
        );
        assert_eq!((e.scale, e.scale_width), (3161, 3161));
        let big = Effects {
            scale: 4000,
            ..Effects::default()
        };
        assert_eq!(
            reframe_fill(std::slice::from_ref(&fx), big, (1920, 1080), (1080, 1920)).scale,
            4000
        );
        // 같은 종횡비나 다른 대상 종횡비는 그대로다.
        assert_eq!(
            reframe_fill(std::slice::from_ref(&fx), Effects::default(), (1280, 720), (1920, 1080)).scale,
            1000
        );
        let mut vertical = fx;
        vertical.values[4] = 1;
        assert_eq!(
            reframe_fill(&[vertical], Effects::default(), (1920, 1080), (1080, 1920)).scale,
            1000
        );
    }
}
