//! 클립 ▸ 리믹스(FilmCraft `crates/engine/src/remix.rs`·`crates/render/src/remix.rs`): 음악 클립을 박자 경계에서
//! 잘라 이어 목표 길이로 바꾼 것. 계획(조각들)은 분석해 만든 뒤 클립에 담고, 재생은 그것을 읽기만 한다.
//!
//! ```text
//!  원본  |인트로······|·····|··········|아웃트로|      anchor부터 original프레임
//!  출력  |인트로······|──────────|아웃트로|           조각₀ ⧺ 조각₁ ⧺ 조각₂ (이음매마다 크로스페이드)
//! ```
//!
//! 리믹스한 클립은 출력 시각 0이 원본의 `anchor`인 원본처럼 읽는다: 클립의 `source_in − anchor`가 출력에서 클립이
//! 시작하는 자리다. 그래서 다듬기·나누기·밀어 넣기는 그대로 맞는다(출력 끝 뒤는 무음). 속도를 바꾸거나 시간 다시
//! 매기기를 켜면 리믹스는 쉬고 원본을 그대로 읽는다(리믹스 되돌리기로 지울 수 있다).

use serde::{Deserialize, Serialize};

use crate::edit::EditError;
use crate::model::ClipId;
use crate::speed::Pace;
use crate::time::{FrameRate, TICKS_PER_SECOND, Tick};
use crate::timeline::{Clip, Sequence, TrackKind};

/// 리믹스의 한 조각: 원본 시각 `src`부터 `len`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemixPiece {
    pub src: Tick,
    pub len: Tick,
}

/// 클립의 리믹스.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Remix {
    /// 바란 길이(리믹스 속성의 목표 길이). 실제 길이는 박자에 맞춰 조금 다르다.
    pub target: Tick,
    /// 세그먼트·변형(0 … 100).
    pub segments: u8,
    pub variations: u8,
    /// 리믹스하기 전 클립의 길이(프레임)와 원본 시작: 분석한 구간이고 리믹스 되돌리기가 돌려놓는다.
    pub original: i64,
    pub anchor: Tick,
    /// 이음매의 크로스페이드.
    pub xfade: Tick,
    /// 출력에 차례로 놓는 원본 구간.
    pub pieces: Vec<RemixPiece>,
}

/// 틱을 `rate`Hz 표본으로(내림).
pub fn tick_samples(t: Tick, rate: u32) -> i64 {
    (i128::from(t.0) * i128::from(rate)).div_euclid(i128::from(TICKS_PER_SECOND)) as i64
}

/// `rate`Hz 표본을 틱으로.
pub fn sample_tick(n: i64, rate: u32) -> Tick {
    Tick((i128::from(n) * i128::from(TICKS_PER_SECOND) / i128::from(rate.max(1))) as i64)
}

impl Remix {
    /// 출력 길이.
    pub fn len(&self) -> Tick {
        Tick(self.pieces.iter().map(|p| p.len.0).sum())
    }

    pub fn is_empty(&self) -> bool {
        self.pieces.is_empty()
    }

    /// 리믹스한 클립의 길이(프레임, 올림: 아웃트로를 자르지 않는다).
    pub fn frames(&self, rate: FrameRate) -> i64 {
        let one = rate.frame_to_tick(1).0;
        (self.len().0 + one - 1).div_euclid(one).max(1)
    }

    /// `rate`Hz 표본으로 센 계획: 조각마다 (원본 표본, 길이)와 크로스페이드 표본 수. 조각 경계는 출력에서 내림해
    /// 이어지는 조각이 어느 레이트에서도 빈틈없이 맞닿는다.
    pub fn samples(&self, rate: u32) -> (Vec<(i64, i64)>, i64) {
        let mut out = Tick(0);
        let pieces = self
            .pieces
            .iter()
            .map(|p| {
                let a = tick_samples(out, rate);
                out = Tick(out.0 + p.len.0);
                (tick_samples(p.src, rate), tick_samples(out, rate) - a)
            })
            .collect();
        (pieces, tick_samples(self.xfade, rate))
    }

    /// 출력 시각 `out`(초, 출력 처음부터)에 들리는 원본 시각(초): 그 자리의 조각을 따른다(크로스페이드는 들어오는
    /// 조각, 끝 뒤는 마지막 조각을 잇는다).
    pub fn source_seconds(&self, out: f64) -> f64 {
        let seconds = |t: Tick| t.0 as f64 / TICKS_PER_SECOND as f64;
        let mut start = 0.0;
        for (i, p) in self.pieces.iter().enumerate() {
            let end = start + seconds(p.len);
            if out < end || i + 1 == self.pieces.len() {
                return seconds(p.src) + (out - start);
            }
            start = end;
        }
        seconds(self.anchor) + out
    }

    /// 원본에서 읽는 구간(프로젝트 관리자가 남길 범위): 분석한 구간.
    pub fn source_range(&self, rate: FrameRate) -> (Tick, Tick) {
        (self.anchor, Tick(self.anchor.0 + rate.frame_to_tick(self.original).0))
    }
}

impl Clip {
    /// 재생에 쓰는 리믹스: 원본을 1:1로 읽는 클립(속도 100%, 정방향, 프레임 고정·시간 다시 매기기 없음)만.
    pub fn active_remix(&self) -> Option<&Remix> {
        self.remix
            .as_ref()
            .filter(|_| self.pace.is_normal() && self.remap.is_none())
    }

    /// 다듬기·밀어 넣기가 지킬 원본 시각의 범위: 리믹스를 쓰면 그 출력(`anchor`부터 리믹스 길이), 아니면 원본
    /// 파일의 범위 `file`.
    pub fn source_limits(&self, file: (Tick, Tick), rate: FrameRate) -> (Tick, Tick) {
        match self.active_remix() {
            Some(r) => (r.anchor, Tick(r.anchor.0 + rate.frame_to_tick(r.frames(rate)).0)),
            None => file,
        }
    }
}

impl Sequence {
    /// 클립 ▸ 리믹스: 오디오 클립에 `remix`를 담고 길이를 그 출력 길이로 바꾸거나(속도·역방향은 기본으로),
    /// `None`이면 리믹스를 지우고 리믹스하기 전의 길이와 원본 시작으로 돌려놓는다. 트랙의 다음 클립과 겹치면
    /// 거부한다(FilmCraft와 같다).
    pub fn remix(&mut self, clip: ClipId, remix: Option<Remix>) -> Result<(), EditError> {
        let rate = self.frame_rate();
        self.transaction(|seq| {
            let track = seq.track_of(clip)?;
            seq.unlocked(track)?;
            let old = seq.clip_copy(clip)?;
            let t = seq.track(track).expect("found");
            if t.kind != TrackKind::Audio {
                return Err(EditError::NoAudio);
            }
            let mut new = old.clone();
            match remix {
                Some(r) => {
                    if r.is_empty() {
                        return Err(EditError::NoAudio);
                    }
                    new.frames = r.frames(rate);
                    new.source_in = r.anchor;
                    new.pace = Pace::default();
                    new.remix = Some(r);
                }
                None => {
                    let r = old.remix.as_ref().ok_or(EditError::NotRemixed)?;
                    new.frames = r.original.max(1);
                    new.source_in = r.anchor;
                    new.remix = None;
                }
            }
            if new == old {
                return Err(EditError::Unchanged);
            }
            let next = t
                .clips()
                .iter()
                .filter(|c| c.id != clip && c.start >= old.start)
                .map(|c| c.start.0)
                .min();
            if next.is_some_and(|n| new.end().0 > n) {
                return Err(EditError::NoRoomToRemix);
            }
            *seq.track_mut(track).expect("found").clip_mut(clip).expect("found") = new;
            Ok(())
        })
    }
}
