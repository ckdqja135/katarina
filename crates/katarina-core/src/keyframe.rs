//! 키프레임의 시간 보간(FilmCraft `crates/project/src/keyframe.rs`): 클립 효과, 그래픽 레이어가 함께 쓴다.
//!
//! 키프레임의 `interp`는 그 키프레임을 **떠나는** 구간을 정한다. 베지어 종류는 CSS `cubic-bezier`와 같은 시간
//! 곡선으로, 영향(influence)이 손잡이의 길이다(기본 1/3). 손잡이는 늘 평평해서 키프레임 자리의 빠르기는 0이다.
//!
//! ```text
//!  선형  ╱      홀드 ─┐      베지어 ╭─
//!       ╱             └─         ─╯
//! ```

use katarina_i18n::t;
use serde::{Deserialize, Serialize};

/// 키프레임에서 다음 키프레임까지 가는 방법.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Interp {
    #[default]
    Linear,
    Hold,
    Bezier,
    AutoBezier,
    ContinuousBezier,
    EaseIn,
    EaseOut,
}

impl Interp {
    /// 메뉴 순서(FilmCraft와 같다).
    pub const MENU: [Interp; 7] = [
        Interp::Linear,
        Interp::Bezier,
        Interp::AutoBezier,
        Interp::ContinuousBezier,
        Interp::Hold,
        Interp::EaseIn,
        Interp::EaseOut,
    ];

    /// 한국어 이름.
    pub fn name(self) -> &'static str {
        match self {
            Interp::Linear => t!("선형"),
            Interp::Hold => t!("홀드"),
            Interp::Bezier => t!("베지어"),
            Interp::AutoBezier => t!("자동 베지어"),
            Interp::ContinuousBezier => t!("연속 베지어"),
            Interp::EaseIn => t!("천천히 들어가기"),
            Interp::EaseOut => t!("천천히 나오기"),
        }
    }
}

/// 앞 보간 `a`에서 뒤 보간 `b`로 가는 구간이 곧은 선인지(홀드나 시간 곡선이 아니다).
pub fn is_linear(a: Interp, b: Interp) -> bool {
    use Interp::*;
    let out_ease = matches!(a, Bezier | AutoBezier | ContinuousBezier | EaseOut);
    let in_ease =
        matches!(b, Bezier | AutoBezier | ContinuousBezier | EaseIn) || matches!(a, Bezier | ContinuousBezier);
    a != Hold && !out_ease && !in_ease
}

/// 영향의 기본값(1/1000 단위, 1/3).
pub const DEFAULT_INFLUENCE: i32 = 333;

pub(crate) fn third() -> i32 {
    DEFAULT_INFLUENCE
}

/// 3차 베지어 시간 곡선(CSS의 cubic-bezier와 같다): `u`(0–1)에서의 진행. 뉴턴법 8번, 안 되면 이분법 60번.
pub fn cubic(x1: f64, y1: f64, x2: f64, y2: f64, u: f64) -> f64 {
    let b = |s: f64, p1: f64, p2: f64| {
        let r = 1.0 - s;
        3.0 * r * r * s * p1 + 3.0 * r * s * s * p2 + s * s * s
    };
    let db = |s: f64, p1: f64, p2: f64| {
        let r = 1.0 - s;
        3.0 * r * r * p1 + 6.0 * r * s * (p2 - p1) + 3.0 * s * s * (1.0 - p2)
    };
    let mut s = u;
    let mut ok = false;
    for _ in 0..8 {
        let x = b(s, x1, x2) - u;
        if x.abs() <= 1e-7 {
            ok = true;
            break;
        }
        let d = db(s, x1, x2);
        if d.abs() < 1e-9 {
            break;
        }
        let next = s - x / d;
        if !(0.0..=1.0).contains(&next) {
            break;
        }
        s = next;
    }
    if !ok && (b(s, x1, x2) - u).abs() > 1e-7 {
        let (mut lo, mut hi) = (0.0, 1.0);
        for _ in 0..60 {
            s = (lo + hi) / 2.0;
            if b(s, x1, x2) < u {
                lo = s;
            } else {
                hi = s;
            }
        }
    }
    b(s, y1, y2)
}

/// 앞 키프레임(`a`: 보간, 나가는 영향)에서 뒤 키프레임(`b`: 보간, 들어오는 영향)까지 `u`(0–1)의 진행. 영향은
/// 1/1000 단위이고 0.01–1로 맞춘다.
pub fn ease(a: (Interp, i32), b: (Interp, i32), u: f64) -> f64 {
    use Interp::*;
    let out_ease = matches!(a.0, Bezier | AutoBezier | ContinuousBezier | EaseOut);
    let in_ease =
        matches!(b.0, Bezier | AutoBezier | ContinuousBezier | EaseIn) || matches!(a.0, Bezier | ContinuousBezier);
    if !out_ease && !in_ease {
        return u;
    }
    let influence = |v: i32| (f64::from(v) / 1000.0).clamp(0.01, 1.0);
    let (x1, y1) = if out_ease {
        (influence(a.1), 0.0)
    } else {
        (1.0 / 3.0, 1.0 / 3.0)
    };
    let (x2, y2) = if in_ease {
        (1.0 - influence(b.1), 1.0)
    } else {
        (2.0 / 3.0, 2.0 / 3.0)
    };
    cubic(x1, y1, x2, y2, u)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linear_and_eased_progress() {
        let l = (Interp::Linear, DEFAULT_INFLUENCE);
        let b = (Interp::Bezier, DEFAULT_INFLUENCE);
        assert_eq!(ease(l, l, 0.25), 0.25);
        // 베지어 둘: 가운데는 반, 처음과 끝은 느리다.
        assert!((ease(b, b, 0.5) - 0.5).abs() < 1e-6);
        assert!(ease(b, b, 0.1) < 0.1);
        assert!(ease(b, b, 0.9) > 0.9);
        // 앞이 베지어면 뒤가 선형이어도 들어갈 때 느려진다(FilmCraft와 같다).
        assert!(ease(b, l, 0.9) > 0.9);
        // 천천히 나오기는 나갈 때만.
        let out = (Interp::EaseOut, DEFAULT_INFLUENCE);
        assert!(ease(out, l, 0.1) < 0.1);
    }
}
