//! 전환(페이드) 적용과 정리. 규칙은 FilmCraft·프리미어(`crates/engine/src/commands.rs`의
//! `preview_transition`, `crates/engine/src/sequence_extras.rs`의 `apply_to_selection`,
//! `crates/edit/src/transitions.rs`, `crates/ui-egui/src/panels/timeline/interact.rs`의
//! `effect_drop_preview`)와 같다.
//!
//! - **자리**: ⌘D는 재생 헤드에 있는(3프레임 안의) 대상 트랙의 편집점에, 클립을 골랐으면 고른
//!   클립의 양 끝(이미 전환이 있는 컷은 그대로)에 놓는다. 효과 패널에서 끌어 놓으면 놓은 클립의
//!   가까운 끝에 놓는다. 두 클립 사이면 정렬([`Align`])대로 컷에 걸치고, 한쪽에만 클립이 있으면
//!   그 클립 끝에서 시작하거나 끝난다.
//! - **길이**: 영상 30프레임, 소리 1초(설정 ▸ 타임라인에서 바꾼다: [`crate::defaults`]). 이어 붙은 클립보다
//!   길게 걸치지 않는다. 끝을 끌거나 길이를 입력해 바꾼다.
//! - **따라가기**: 전환은 클립에 붙어 있어 클립을 옮기거나 다듬으면 따라간다. 클립이 지워지거나
//!   두 클립이 떨어지면 전환도 사라진다.
//! - **겹쳐 놓기**: 클립을 끌어 같은 트랙의 앞 클립 끝(또는 뒤 클립 시작)에 겹쳐 놓으면 겹친 길이만큼
//!   교차 디졸브·크로스페이드가 된다(사용자의 결정, 베가스·캡컷처럼; FilmCraft는 덮어쓰기만 한다).
//!   두 클립의 경계는 겹친 구간 가운데로 옮기고, 앞 클립의 끝과 뒤 클립의 시작은 원본에서 되살려
//!   겹친 동안 두 클립의 내용이 모두 보인다.

use katarina_i18n::t;

use crate::edit::{Edge, EditError};
use crate::model::{ClipId, TrackId, TransitionId};
use crate::time::SeqFrame;
use crate::timeline::{Ids, Sequence, Track, TrackKind, Transition, TransitionKind};

/// 재생 헤드가 편집점에서 이만큼(프레임) 안에 있으면 그 편집점에 놓는다.
const NEAR_FRAMES: i64 = 3;

/// 전환이 컷에 놓이는 자리(FilmCraft·프리미어의 정렬).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    /// 컷 중앙.
    Center,
    /// 컷에서 시작(컷 뒤에 걸친다).
    Start,
    /// 컷에서 끝(컷 앞에 걸친다).
    End,
}

impl Align {
    /// 이름(FilmCraft 한국어 용어).
    pub fn name(self) -> &'static str {
        match self {
            Align::Center => t!("컷 중앙"),
            Align::Start => t!("컷 시작"),
            Align::End => t!("컷 끝"),
        }
    }
}

impl Sequence {
    /// 트랙 종류의 기본 전환 길이(프레임): 설정 ▸ 타임라인의 비디오·오디오 전환 기본 길이(기본값 영상 30프레임,
    /// 소리 1초).
    pub fn default_transition_frames(&self, kind: TrackKind) -> i64 {
        let defaults = crate::defaults::get();
        match kind {
            TrackKind::Video => defaults.video_transition,
            TrackKind::Audio => defaults.audio_transition,
        }
        .frames(self.frame_rate())
    }

    /// 재생 헤드 `at`의 편집점에 `kind` 전환을 놓는다. 대상 트랙 중 처음 찾은 편집점이다.
    pub fn apply_transition(
        &mut self,
        kind: TransitionKind,
        at: SeqFrame,
        ids: &mut Ids,
    ) -> Result<TransitionId, EditError> {
        let (track, from, to) = self
            .tracks()
            .filter(|t| t.kind == kind.track() && t.targeted)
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
        Ok(self.place_transition(track, from, to, kind, Align::Center, ids))
    }

    /// 고른 클립의 양 끝에 `kind` 전환을 놓는다. 이미 전환이 있는 컷과 잠긴 트랙은 건너뛴다.
    pub fn apply_transitions_to_clips(
        &mut self,
        kind: TransitionKind,
        clips: &[ClipId],
        ids: &mut Ids,
    ) -> Result<Vec<TransitionId>, EditError> {
        // (트랙, 나가는 클립, 들어오는 클립): 컷마다 하나.
        let mut edges: Vec<(TrackId, Option<ClipId>, Option<ClipId>)> = Vec::new();
        for &id in clips {
            let Some((track, _)) = self.clip(id) else { continue };
            if track.kind != kind.track() || track.locked {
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
            .map(|(track, from, to)| self.place_transition(track, from, to, kind, Align::Center, ids))
            .collect())
    }

    /// 효과 패널에서 끌어 놓은 전환: `clip`의 시작(`Edge::In`)이나 끝 편집점에 `kind`를 `align`대로
    /// 놓는다(그 컷에 있던 전환은 바꾼다).
    pub fn place_transition_at(
        &mut self,
        kind: TransitionKind,
        clip: ClipId,
        edge: Edge,
        align: Align,
        ids: &mut Ids,
    ) -> Result<TransitionId, EditError> {
        let (track, _) = self.clip(clip).ok_or(EditError::ClipNotFound(clip))?;
        if track.kind != kind.track() {
            return Err(EditError::NoEditPoint);
        }
        let (from, to) = edge_pair(track, clip, edge == Edge::In);
        let track = track.id;
        self.unlocked(track)?;
        Ok(self.place_transition(track, from, to, kind, align, ids))
    }

    /// 전환이 컷 앞 `before`, 뒤 `after`프레임에 걸치게 한다(끝을 끌거나 길이를 입력). 클립이 없는
    /// 쪽에는 걸치지 않고, 이어 붙은 클립보다 길게 걸치지 않는다.
    pub fn set_transition_span(&mut self, id: TransitionId, before: i64, after: i64) -> Result<(), EditError> {
        let (track, t) = self.transition(id).ok_or(EditError::NoTransition)?;
        self.unlocked(track.id)?;
        let length = |c: Option<ClipId>| c.and_then(|c| track.clip(c)).map_or(0, |c| c.frames);
        let (before, after) = (before.clamp(0, length(t.from)), after.clamp(0, length(t.to)));
        if before + after < 1 {
            return Err(EditError::NoTransition);
        }
        let track = track.id;
        let t = self
            .track_mut(track)
            .expect("found above")
            .transitions
            .iter_mut()
            .find(|t| t.id == id)
            .expect("found above");
        (t.before, t.frames) = (before, before + after);
        Ok(())
    }

    /// 전환의 종류를 바꾼다. 다른 트랙 종류의 전환이나 잠긴 트랙의 전환은 바꾸지 않는다.
    pub fn set_transition_kind(&mut self, transitions: &[TransitionId], kind: TransitionKind) -> Result<(), EditError> {
        for id in transitions {
            let (track, _) = self.transition(*id).ok_or(EditError::NoTransition)?;
            if track.kind != kind.track() {
                return Err(EditError::NoTransition);
            }
            self.unlocked(track.id)?;
        }
        for t in self.tracks_mut().flat_map(|t| t.transitions.iter_mut()) {
            if transitions.contains(&t.id) {
                t.kind = kind;
            }
        }
        Ok(())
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

    /// 컷에 기본 길이의 `kind` 전환을 놓는다(그 컷에 있던 전환은 바꾼다). 두 클립 사이면 `align`대로
    /// 걸치고, 한쪽뿐이면 그 클립 끝에서 시작하거나 끝난다. 어느 쪽도 이어 붙은 클립보다 길게
    /// 걸치지 않는다.
    fn place_transition(
        &mut self,
        track: TrackId,
        from: Option<ClipId>,
        to: Option<ClipId>,
        kind: TransitionKind,
        align: Align,
        ids: &mut Ids,
    ) -> TransitionId {
        let frames = self.default_transition_frames(kind.track());
        let before = match (from, to, align) {
            (Some(_), Some(_), Align::Center) => frames / 2,
            (Some(_), Some(_), Align::Start) => 0,
            (Some(_), Some(_), Align::End) | (Some(_), None, _) => frames,
            _ => 0,
        };
        self.put_transition(track, from, to, kind, before, frames - before, ids)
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
            if t.kind.track() != track.kind {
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

/// 덮어써 놓을 자리 `[start, end)`가 그 트랙의 앞 클립 끝(`head`)과 뒤 클립 시작(`tail`)에 걸친
/// 길이. 놓을 자리가 한 클립 안에 들어가거나 클립을 통째로 덮으면 겹침이 아니다.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Overlap {
    pub head: i64,
    pub tail: i64,
}

impl Sequence {
    /// 덮어쓰기 전에 잰 겹침. 옮기는 클립은 이미 트랙에서 뺀 뒤여야 한다.
    pub(crate) fn overlap(&self, track: TrackId, start: SeqFrame, end: SeqFrame) -> Overlap {
        let Some(t) = self.track(track) else {
            return Overlap::default();
        };
        let head = t
            .clips()
            .iter()
            .find(|c| c.start < start && start < c.end() && c.end() <= end)
            .map_or(0, |c| c.end().0 - start.0);
        let tail = t
            .clips()
            .iter()
            .find(|c| start < c.start && c.start < end && end < c.end())
            .map_or(0, |c| end.0 - c.start.0);
        Overlap { head, tail }
    }

    /// 덮어써 놓은 `clip`의 앞뒤에 겹쳤던 만큼 기본 전환을 놓는다. 경계는 겹친 구간 가운데로 옮겨
    /// 앞 클립은 끝을, 뒤 클립은 시작을 원본에서 되살리고, 전환은 겹친 구간 전체에 걸친다.
    pub(crate) fn crossfade_overlap(&mut self, track: TrackId, clip: ClipId, overlap: Overlap, ids: &mut Ids) {
        let rate = self.frame_rate();
        let Some(t) = self.track(track) else { return };
        let Some(c) = t.clip(clip) else { return };
        let kind = TransitionKind::for_track(t.kind);
        // 두 전환이 놓은 클립 안에서 겹치지 않게 한다.
        let head = overlap.head.min(c.frames);
        let tail = overlap.tail.min(c.frames - head);
        let before = t.clips().iter().find(|x| x.end() == c.start).map(|x| x.id);
        let after = t.clips().iter().find(|x| x.start == c.end()).map(|x| x.id);
        if let Some(prev) = before.filter(|_| head > 0) {
            // 경계를 겹친 구간 가운데로: 앞 클립은 늘고 놓은 클립은 시작이 뒤로 간다.
            let half = head / 2;
            let t = self.track_mut(track).expect("found above");
            let p = t.clip_mut(prev).expect("found above");
            p.source_in = p.source_in_after_end_move(half, rate);
            p.frames += half;
            let c = t.clip_mut(clip).expect("found above");
            (c.source_in, c.remap) = (
                c.source_in_after_start_move(half, rate),
                c.remap_after_start_move(half, rate),
            );
            c.start.0 += half;
            c.frames -= half;
            self.put_transition(track, Some(prev), Some(clip), kind, half, head - half, ids);
        }
        if let Some(next) = after.filter(|_| tail > 0) {
            // 놓은 클립은 끝이 앞으로 오고 뒤 클립은 시작이 앞으로 늘어난다.
            let back = tail - tail / 2;
            let t = self.track_mut(track).expect("found above");
            let c = t.clip_mut(clip).expect("found above");
            c.source_in = c.source_in_after_end_move(-back, rate);
            c.frames -= back;
            let n = t.clip_mut(next).expect("found above");
            (n.source_in, n.remap) = (
                n.source_in_after_start_move(-back, rate),
                n.remap_after_start_move(-back, rate),
            );
            n.start.0 -= back;
            n.frames += back;
            self.put_transition(track, Some(clip), Some(next), kind, tail / 2, back, ids);
        }
    }

    /// 컷 앞 `before`, 뒤 `after`프레임에 걸치는 `kind` 전환을 놓는다(그 컷에 있던 전환은 바꾼다).
    #[allow(clippy::too_many_arguments)]
    fn put_transition(
        &mut self,
        track: TrackId,
        from: Option<ClipId>,
        to: Option<ClipId>,
        kind: TransitionKind,
        before: i64,
        after: i64,
        ids: &mut Ids,
    ) -> TransitionId {
        let t = self.track_mut(track).expect("found above");
        let length = |id: Option<ClipId>| id.and_then(|c| t.clip(c)).map_or(0, |c| c.frames);
        let (before, after) = (before.min(length(from)), after.min(length(to)));
        let id = TransitionId(ids.fresh());
        t.transitions.retain(|x| !(x.from == from && x.to == to));
        t.transitions.push(Transition {
            id,
            kind,
            from,
            to,
            frames: before + after,
            before,
        });
        sort(t);
        id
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
