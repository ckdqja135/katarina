//! 통과 편집점: 한 원본의 이어지는 두 조각 사이의 편집점(편집점 추가가 남기는 것). 시퀀스 ▸ 통과 편집점 표시가
//! 타임라인에 표시하고, 클립 메뉴의 통과 편집점 결합이 이어 붙인다(왼쪽 조각의 효과와 특성이 남는다).
//!
//! FilmCraft(`crates/edit/src/through.rs`, MIT/Apache-2.0)와 같다: 같은 원본, 같은 속도와 방향, 같은 효과와
//! 특성이고, 오른쪽 조각이 왼쪽 조각의 원본 시각을 이어받을 때(속도 바꾸기의 반올림을 위해 2틱까지 봐준다).

use crate::edit::EditError;
use crate::model::{ClipId, TrackId};
use crate::time::{FrameRate, SeqFrame};
use crate::timeline::{Clip, Sequence};

/// 조각의 원본 시각을 비교할 때 봐주는 틱.
const MEDIA_SLACK: i64 = 2;

/// 통과 편집점 하나.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ThroughEdit {
    pub track: TrackId,
    pub left: ClipId,
    pub right: ClipId,
    pub at: SeqFrame,
}

/// 붙어 있는 `a`(왼쪽)와 `b`(오른쪽) 사이가 통과 편집점인지.
pub fn is_through_edit(a: &Clip, b: &Clip, rate: FrameRate) -> bool {
    let same = a.end() == b.start
        && a.asset == b.asset
        && a.pace == b.pace
        && a.multicam == b.multicam
        && a.disabled == b.disabled
        && a.effects == b.effects
        && a.keyframes == b.keyframes
        && a.fx == b.fx
        && a.masks == b.masks
        && a.channels == b.channels
        && a.essential == b.essential
        && a.remap.is_none()
        && b.remap.is_none()
        && a.graphic.is_none()
        && b.graphic.is_none();
    if !same {
        return false;
    }
    if a.pace.hold.is_some() {
        return true;
    }
    let gap = if a.pace.reverse {
        b.source_out(rate).0 - a.source_in.0
    } else {
        b.source_in.0 - a.source_out(rate).0
    };
    gap.abs() <= MEDIA_SLACK
}

impl Sequence {
    /// 모든 트랙의 통과 편집점(트랙마다 왼쪽부터).
    pub fn through_edits(&self) -> Vec<ThroughEdit> {
        let rate = self.frame_rate();
        self.tracks()
            .flat_map(|t| {
                t.clips()
                    .windows(2)
                    .filter(|w| is_through_edit(&w[0], &w[1], rate))
                    .map(|w| ThroughEdit {
                        track: t.id,
                        left: w[0].id,
                        right: w[1].id,
                        at: w[1].start,
                    })
                    .collect::<Vec<_>>()
            })
            .collect()
    }

    /// 통과 편집점 결합: 잠기지 않은 트랙의 통과 편집점 가운데 `only`(비면 모두)의 클립이 낀 것을 이어 붙인다. 왼쪽
    /// 조각이 오른쪽 조각을 품고(거꾸로 재생이면 오른쪽 조각의 원본 시작을 받는다), 편집점 위의 전환은 지운다.
    /// 이은 수를 돌려준다. 이을 것이 없으면 [`EditError::Unchanged`].
    pub fn join_through_edits(&mut self, only: &[ClipId]) -> Result<usize, EditError> {
        let rate = self.frame_rate();
        // 고른 조각을 품은 왼쪽 조각도 고른 것으로 친다: 가운데 조각을 고르면 그 양쪽 편집점이 모두 이어진다.
        let mut only = only.to_vec();
        let all = only.is_empty();
        let mut joined = 0;
        for track in self.tracks_mut() {
            if track.locked {
                continue;
            }
            let mut i = 0;
            while i + 1 < track.clips.len() {
                let (a, b) = (&track.clips[i], &track.clips[i + 1]);
                let edit = ThroughEdit {
                    track: track.id,
                    left: a.id,
                    right: b.id,
                    at: b.start,
                };
                let wanted = all || only.contains(&edit.left) || only.contains(&edit.right);
                if !(wanted && is_through_edit(a, b, rate)) {
                    i += 1;
                    continue;
                }
                let (frames, source_in) = (b.frames, b.source_in);
                let left = &mut track.clips[i];
                left.frames += frames;
                if left.pace.reverse {
                    left.source_in = source_in;
                }
                track.clips.remove(i + 1);
                if only.contains(&edit.right) {
                    only.push(edit.left);
                }
                track
                    .transitions
                    .retain(|t| !(t.from == Some(edit.left) && t.to == Some(edit.right)));
                for t in &mut track.transitions {
                    if t.from == Some(edit.right) {
                        t.from = Some(edit.left);
                    }
                }
                joined += 1;
            }
        }
        if joined == 0 {
            return Err(EditError::Unchanged);
        }
        self.settle_transitions();
        Ok(joined)
    }
}
