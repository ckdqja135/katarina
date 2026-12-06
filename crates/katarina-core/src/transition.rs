//! 전환(페이드) 적용과 정리. 규칙은 FilmCraft(`crates/engine/src/commands.rs`의
//! `preview_transition`, `crates/engine/src/sequence_extras.rs`의 `apply_to_selection`,
//! `crates/edit/src/transitions.rs`)와 같다.
//!
//! - **자리**: 재생 헤드에 있는(3프레임 안의) 대상 트랙의 편집점. 두 클립 사이면 컷의 가운데에,
//!   한쪽에만 클립이 있으면 그 클립 끝에서 시작하거나 끝난다. 클립을 고르고 적용하면 고른
//!   클립의 양 끝(이미 전환이 있는 컷은 그대로)에 놓는다.
//! - **길이**: 영상 30프레임, 소리 1초. 이어 붙은 클립보다 길게 걸치지 않는다.
//! - **따라가기**: 전환은 클립에 붙어 있어 클립을 옮기거나 다듬으면 따라간다. 클립이 지워지거나
//!   두 클립이 떨어지면 전환도 사라진다.

use crate::edit::EditError;
use crate::model::{ClipId, TrackId, TransitionId};
use crate::time::SeqFrame;
use crate::timeline::{Ids, Sequence, Track, TrackKind, Transition, TransitionKind};

/// 영상 전환의 기본 길이(프레임).
const VIDEO_FRAMES: i64 = 30;
/// 재생 헤드가 편집점에서 이만큼(프레임) 안에 있으면 그 편집점에 놓는다.
const NEAR_FRAMES: i64 = 3;

impl Sequence {
    /// 트랙 종류의 기본 전환 길이(프레임): 영상 30프레임, 소리 1초.
    pub fn default_transition_frames(&self, kind: TrackKind) -> i64 {
        match kind {
            TrackKind::Video => VIDEO_FRAMES,
            TrackKind::Audio => self.frame_rate().units_to_frame(1000, 1000).max(1),
        }
    }

    /// 재생 헤드 `at`의 편집점에 기본 전환을 놓는다. 대상 트랙 중 처음 찾은 편집점이다.
    pub fn apply_transition(
        &mut self,
        kind: TrackKind,
        at: SeqFrame,
        ids: &mut Ids,
    ) -> Result<TransitionId, EditError> {
        let frames = self.default_transition_frames(kind);
        let (track, from, to) = self
            .tracks()
            .filter(|t| t.kind == kind && t.targeted)
            .find_map(|t| {
                t.clips().iter().find_map(|c| {
                    let near = |edge: SeqFrame| (edge.0 - at.0).abs() < NEAR_FRAMES;
                    if !near(c.start) && !near(c.end()) {
                        return None;
                    }
                    let use_in = (at.0 - c.start.0).abs() <= (at.0 - c.end().0).abs();
                    let (from, to) = edge_pair(t, c.id, use_in);
                    Some((t.id, from, to))
                })
            })
            .ok_or(EditError::NoEditPoint)?;
        self.unlocked(track)?;
        Ok(self.place_transition(track, from, to, frames, ids))
    }

    /// 고른 클립의 양 끝에 기본 전환을 놓는다. 이미 전환이 있는 컷과 잠긴 트랙은 건너뛴다.
    pub fn apply_transitions_to_clips(
        &mut self,
        kind: TrackKind,
        clips: &[ClipId],
        ids: &mut Ids,
    ) -> Result<Vec<TransitionId>, EditError> {
        let frames = self.default_transition_frames(kind);
        // (트랙, 나가는 클립, 들어오는 클립): 컷마다 하나.
        let mut edges: Vec<(TrackId, Option<ClipId>, Option<ClipId>)> = Vec::new();
        for &id in clips {
            let Some((track, _)) = self.clip(id) else { continue };
            if track.kind != kind || track.locked {
                continue;
            }
            for use_in in [true, false] {
                let (from, to) = edge_pair(track, id, use_in);
                let taken = track.transitions.iter().any(|t| t.from == from && t.to == to);
                if !taken && !edges.contains(&(track.id, from, to)) {
                    edges.push((track.id, from, to));
                }
            }
        }
        if edges.is_empty() {
            return Err(EditError::NoEditPoint);
        }
        Ok(edges
            .into_iter()
            .map(|(track, from, to)| self.place_transition(track, from, to, frames, ids))
            .collect())
    }

    /// 전환을 지운다. 잠긴 트랙의 전환은 지우지 않는다.
    pub fn remove_transitions(&mut self, transitions: &[TransitionId]) -> Result<(), EditError> {
        for id in transitions {
            let (track, _) = self.transition(*id).ok_or(EditError::NoTransition)?;
            self.unlocked(track.id)?;
        }
        for track in self.tracks_mut() {
            track.transitions.retain(|t| !transitions.contains(&t.id));
        }
        Ok(())
    }

    /// 컷에 전환을 놓는다. 그 컷에 있던 전환은 바꾼다. 두 클립 사이면 가운데에 걸치고, 어느
    /// 쪽도 이어 붙은 클립보다 길게 걸치지 않는다.
    fn place_transition(
        &mut self,
        track: TrackId,
        from: Option<ClipId>,
        to: Option<ClipId>,
        frames: i64,
        ids: &mut Ids,
    ) -> TransitionId {
        let t = self.track_mut(track).expect("found above");
        let length = |id: Option<ClipId>| id.and_then(|c| t.clip(c)).map_or(0, |c| c.frames);
        let (before, after) = match (from, to) {
            (Some(_), Some(_)) => (frames / 2, frames - frames / 2),
            (Some(_), None) => (frames, 0),
            _ => (0, frames),
        };
        let (before, after) = (before.min(length(from)), after.min(length(to)));
        let id = TransitionId(ids.fresh());
        t.transitions.retain(|x| !(x.from == from && x.to == to));
        t.transitions.push(Transition {
            id,
            kind: TransitionKind::for_track(t.kind),
            from,
            to,
            frames: before + after,
            before,
        });
        sort(t);
        id
    }

    /// 편집 뒤에 전환을 클립에 맞춘다: 클립을 따라 그 트랙으로 옮기고, 이어 붙은 클립보다 길면
    /// 줄이고, 클립이 없거나 두 클립이 떨어졌으면 지운다.
    pub(crate) fn settle_transitions(&mut self) {
        let all: Vec<Transition> = self
            .tracks_mut()
            .flat_map(|t| std::mem::take(&mut t.transitions))
            .collect();
        for mut t in all {
            let home = match (t.from, t.to) {
                (Some(from), Some(to)) => self.clip(from).and_then(|(track, a)| {
                    let b = track.clip(to)?;
                    (a.end() == b.start).then_some(track.id)
                }),
                (Some(clip), None) | (None, Some(clip)) => self.clip(clip).map(|(track, _)| track.id),
                (None, None) => None,
            };
            let Some(home) = home else { continue };
            let track = self.track(home).expect("found above");
            if TransitionKind::for_track(track.kind) != t.kind {
                continue;
            }
            let length = |id: Option<ClipId>| id.and_then(|c| track.clip(c)).map_or(0, |c| c.frames);
            let before = t.before.min(length(t.from));
            let after = (t.frames - t.before).min(length(t.to));
            if before + after < 1 || track.transitions.iter().any(|x| x.from == t.from && x.to == t.to) {
                continue;
            }
            (t.before, t.frames) = (before, before + after);
            let track = self.track_mut(home).expect("found above");
            track.transitions.push(t);
            sort(track);
        }
    }
}

/// 클립의 시작(`use_in`)이나 끝의 편집점: (나가는 클립, 들어오는 클립). 맞붙은 이웃이 없으면 그쪽은
/// `None`이다.
fn edge_pair(track: &Track, clip: ClipId, use_in: bool) -> (Option<ClipId>, Option<ClipId>) {
    let c = track.clip(clip).expect("the clip is on this track");
    if use_in {
        let prev = track.clips().iter().find(|p| p.end() == c.start).map(|p| p.id);
        (prev, Some(clip))
    } else {
        let next = track.clips().iter().find(|n| n.start == c.end()).map(|n| n.id);
        (Some(clip), next)
    }
}

fn sort(track: &mut Track) {
    let starts: Vec<(TransitionId, i64)> = track
        .transitions
        .iter()
        .map(|t| (t.id, track.transition_span(t).map_or(0, |(s, _, _)| s.0)))
        .collect();
    let start = |id: TransitionId| starts.iter().find(|(x, _)| *x == id).map_or(0, |(_, s)| *s);
    track.transitions.sort_by_key(|t| start(t.id));
}
