//! 트림 편집(FilmCraft `crates/engine/src/trim.rs`와 `keyboard.rs`의 `extend_edit`, MIT/Apache-2.0): 고른
//! 편집점을 키보드로 다듬기(⌥←·⌥→, E), 재생 헤드까지 리플 트림·트림(Q·W, ⌥Q·⌥W), 이전·다음 편집을 재생 헤드까지
//! 확장(⇧Q·⇧W).
//!
//! 편집점은 클립의 한 끝과 트림 유형이다. 트림·리플은 그 끝을, 롤은 같은 트랙에 붙은 이웃과 함께인 편집점을
//! 옮긴다. 옮기기는 마우스로 끄는 다듬기([`Sequence::trim`])·롤링 편집([`Sequence::roll`])과 같아서 연결 클립과
//! 동기화 잠금도 같다. 옮길 수 없을 만큼이면 옮길 수 있는 데까지 옮긴다.

use crate::edit::{Edge, EditError, SourceLength};
use crate::model::{ClipId, TrackId};
use crate::time::SeqFrame;
use crate::timeline::{Ids, Sequence};

/// 편집점의 트림 유형. 타임라인의 괄호는 리플이 빨강, 나머지가 노랑이다.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TrimKind {
    /// 그 끝만 옮긴다(간격이 생기거나 줄어든다).
    #[default]
    Trim,
    /// 그 끝을 옮기고 뒤를 당기거나 민다.
    Ripple,
    /// 붙은 두 클립 사이의 편집점을 옮긴다(길이는 그대로).
    Roll,
}

impl TrimKind {
    /// 트림 유형 전환(⌃T): 리플 → 롤 → 트림 → 리플.
    pub fn next(self) -> Self {
        match self {
            TrimKind::Ripple => TrimKind::Roll,
            TrimKind::Roll => TrimKind::Trim,
            TrimKind::Trim => TrimKind::Ripple,
        }
    }
}

/// 고른 편집점: 클립의 한 끝과 트림 유형.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EditPoint {
    pub clip: ClipId,
    pub edge: Edge,
    pub kind: TrimKind,
}

/// 편집점을 옮기는 양: 프레임 수(양수는 뒤로), 또는 시퀀스의 한 자리까지.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrimBy {
    Frames(i64),
    To(SeqFrame),
}

impl Sequence {
    /// 편집점의 시퀀스 자리.
    pub fn edit_point_at(&self, point: &EditPoint) -> Option<SeqFrame> {
        let (_, clip) = self.clip(point.clip)?;
        Some(match point.edge {
            Edge::In => clip.start,
            Edge::Out => clip.end(),
        })
    }

    /// 편집점의 나가는 클립과 들어오는 클립(같은 트랙에서 그 자리에 붙은 것): 끝 편집점은 그 클립이 나가는 쪽,
    /// 시작 편집점은 들어오는 쪽이다.
    pub fn trim_sides(&self, point: &EditPoint) -> (Option<ClipId>, Option<ClipId>) {
        let Some((track, clip)) = self.clip(point.clip) else {
            return (None, None);
        };
        match point.edge {
            Edge::Out => (
                Some(clip.id),
                track.clips().iter().find(|c| c.start == clip.end()).map(|c| c.id),
            ),
            Edge::In => (
                track.clips().iter().find(|c| c.end() == clip.start).map(|c| c.id),
                Some(clip.id),
            ),
        }
    }

    /// 롤의 왼쪽 클립(두 클립이 붙어 있을 때).
    fn roll_left(&self, point: &EditPoint) -> Option<ClipId> {
        match self.trim_sides(point) {
            (Some(left), Some(_)) => Some(left),
            _ => None,
        }
    }

    /// 편집점을 고르면 함께 고르는 것: 연결 클립의 같은 끝(롤은 그 자리에 붙은 이웃이 있는 것만, 잠긴 트랙은
    /// 빼고). `linked`가 아니면 그 편집점만이다.
    pub fn linked_edit_points(&self, point: EditPoint, linked: bool) -> Vec<EditPoint> {
        if !linked {
            return vec![point];
        }
        let at = self.edit_point_at(&point);
        self.linked(point.clip)
            .into_iter()
            .map(|clip| EditPoint { clip, ..point })
            .filter(|p| {
                p.clip == point.clip
                    || self.clip(p.clip).is_some_and(|(t, _)| !t.locked)
                        && self.edit_point_at(p) == at
                        && (p.kind != TrimKind::Roll || self.roll_left(p).is_some())
            })
            .collect()
    }

    /// 트림 편집(⇧T): 대상 트랙(없으면 모든 트랙)마다 `at`에 가장 가까운 편집점. 롤은 붙은 두 클립 사이만이다.
    pub fn nearest_edit_points(&self, at: SeqFrame, kind: TrimKind, linked: bool) -> Vec<EditPoint> {
        let targeted: Vec<TrackId> = self.tracks().filter(|t| t.targeted).map(|t| t.id).collect();
        let mut points: Vec<EditPoint> = Vec::new();
        for track in self
            .tracks()
            .filter(|t| !t.locked && (targeted.is_empty() || targeted.contains(&t.id)))
        {
            let mut best: Option<(i64, EditPoint)> = None;
            for clip in track.clips() {
                for edge in [Edge::In, Edge::Out] {
                    let point = EditPoint {
                        clip: clip.id,
                        edge,
                        kind,
                    };
                    if kind == TrimKind::Roll && self.roll_left(&point).is_none() {
                        continue;
                    }
                    let t = if edge == Edge::In { clip.start } else { clip.end() };
                    let d = (t.0 - at.0).abs();
                    if best.is_none_or(|(b, _)| d < b) {
                        best = Some((d, point));
                    }
                }
            }
            if let Some((_, point)) = best {
                for p in self.linked_edit_points(point, linked) {
                    if !points.iter().any(|q| self.same_edit(q, &p)) {
                        points.push(p);
                    }
                }
            }
        }
        points
    }

    /// 같은 편집점인지: 같은 클립의 같은 끝, 또는 같은 컷의 두 롤.
    pub fn same_edit(&self, a: &EditPoint, b: &EditPoint) -> bool {
        (a.clip == b.clip && a.edge == b.edge)
            || a.kind == TrimKind::Roll
                && b.kind == TrimKind::Roll
                && self.roll_left(a).is_some()
                && self.roll_left(a) == self.roll_left(b)
    }

    /// 편집점들을 옮긴다(앞뒤 끄기와 같은 다듬기·리플·롤). 연결 클립은 `linked`면 함께 옮기고, 한 번 옮긴
    /// 클립의 편집점은 건너뛴다. 옮길 수 없을 만큼이면 옮길 수 있는 데까지다.
    pub(crate) fn trim_edit_points(
        &mut self,
        points: &[EditPoint],
        by: TrimBy,
        linked: bool,
        sources: SourceLength<'_>,
    ) -> Result<(), EditError> {
        let mut done: Vec<ClipId> = Vec::new();
        let mut any = false;
        for point in points {
            if done.contains(&point.clip) {
                continue;
            }
            let Some(at) = self.edit_point_at(point) else { continue };
            let want = match by {
                TrimBy::Frames(n) => n,
                TrimBy::To(to) => to.0 - at.0,
            };
            let roll = (point.kind == TrimKind::Roll).then(|| self.roll_left(point)).flatten();
            let apply = |seq: &mut Sequence, delta: i64| match roll {
                Some(left) => seq.roll(left, delta, sources),
                None => seq.trim(
                    point.clip,
                    point.edge,
                    delta,
                    point.kind == TrimKind::Ripple,
                    linked,
                    sources,
                ),
            };
            self.clamped(want, apply)?;
            any |= want != 0;
            let (left, right) = self.trim_sides(point);
            let moved: Vec<ClipId> = match roll {
                Some(_) => [left, right].into_iter().flatten().collect(),
                None => vec![point.clip],
            };
            for clip in moved {
                if linked || roll.is_some() {
                    done.extend(self.linked(clip));
                } else {
                    done.push(clip);
                }
            }
        }
        if any { Ok(()) } else { Err(EditError::Unchanged) }
    }

    /// `edit`을 `want`만큼, 안 되면 0 쪽으로 줄여 되는 데까지 한다. 한 프레임도 안 되면 그 오류다.
    fn clamped(
        &mut self,
        want: i64,
        edit: impl Fn(&mut Sequence, i64) -> Result<(), EditError>,
    ) -> Result<(), EditError> {
        if want == 0 {
            return Ok(());
        }
        let error = match self.transaction(|seq| edit(seq, want)) {
            Ok(()) => return Ok(()),
            Err(e) => e,
        };
        // 되는 가장 큰 크기를 찾는다(0은 언제나 된다).
        let (mut ok, mut bad) = (0, want.abs());
        while bad - ok > 1 {
            let mid = (ok + bad) / 2;
            if self.clone().transaction(|seq| edit(seq, mid * want.signum())).is_ok() {
                ok = mid;
            } else {
                bad = mid;
            }
        }
        if ok == 0 {
            return Err(error);
        }
        self.transaction(|seq| edit(seq, ok * want.signum()))
    }

    /// 이전·다음 편집점을 재생 헤드까지 리플 트림(Q·W)하거나 트림(⌥Q·⌥W): 재생 헤드 아래의 고른 클립(과 연결
    /// 클립)의 트랙, 없으면 재생 헤드 아래에 클립이 있는 대상 트랙에서, 재생 헤드와 그 트랙들의 가장 가까운
    /// 편집점 사이를 지운다. 리플은 뒤를 당긴다(동기화 잠금된 트랙까지). 지운 구간의 시작을 돌려준다.
    pub(crate) fn trim_to_playhead(
        &mut self,
        at: SeqFrame,
        next: bool,
        ripple: bool,
        selection: &[ClipId],
        ids: &mut Ids,
    ) -> Result<(SeqFrame, SeqFrame), EditError> {
        let under = |seq: &Sequence, track: TrackId, keep: &dyn Fn(ClipId) -> bool| {
            seq.track(track)
                .is_some_and(|t| t.clips().iter().any(|c| c.start < at && at < c.end() && keep(c.id)))
        };
        let chosen: Vec<ClipId> = selection
            .iter()
            .filter(|c| self.clip(**c).is_some())
            .flat_map(|c| self.linked(*c))
            .collect();
        let unlocked: Vec<TrackId> = self.tracks().filter(|t| !t.locked).map(|t| t.id).collect();
        let mut tracks: Vec<TrackId> = unlocked
            .iter()
            .copied()
            .filter(|t| under(self, *t, &|c| chosen.contains(&c)))
            .collect();
        if tracks.is_empty() {
            tracks = self
                .targeted_tracks()
                .into_iter()
                .filter(|t| under(self, *t, &|_| true))
                .collect();
        }
        if tracks.is_empty() {
            return Err(EditError::NoClipAtPlayhead);
        }
        let edits = tracks
            .iter()
            .filter_map(|t| self.track(*t))
            .flat_map(|t| t.clips().iter().flat_map(|c| [c.start, c.end()]));
        let edge = if next {
            edits.filter(|e| *e > at).min()
        } else {
            edits.filter(|e| *e < at).max()
        }
        .ok_or(EditError::NoEditPoint)?;
        let (start, end) = if next { (at, edge) } else { (edge, at) };
        if ripple {
            self.extract_on(&tracks, start, end, ids)?;
        } else {
            self.lift_on(&tracks, start, end, ids)?;
        }
        Ok((start, end))
    }

    /// 이전·다음 편집을 재생 헤드까지 확장(⇧Q·⇧W): 대상 트랙마다 재생 헤드 앞(뒤)의 가장 가까운 편집점을 재생
    /// 헤드로 옮긴다. 붙은 두 클립 사이면 롤링 편집, 한쪽만 있으면 그 끝을 다듬는다.
    pub(crate) fn extend_edit(&mut self, at: SeqFrame, next: bool, sources: SourceLength<'_>) -> Result<(), EditError> {
        let mut ops = Vec::new();
        for track in self.tracks().filter(|t| t.targeted && !t.locked) {
            let edges = track.clips().iter().flat_map(|c| [c.start, c.end()]);
            let edge = if next {
                edges.filter(|e| *e > at).min()
            } else {
                edges.filter(|e| *e < at).max()
            };
            let Some(edge) = edge else { continue };
            let left = track.clips().iter().find(|c| c.end() == edge).map(|c| c.id);
            let right = track.clips().iter().find(|c| c.start == edge).map(|c| c.id);
            ops.push((left, right, at.0 - edge.0));
        }
        if ops.is_empty() {
            return Err(EditError::NoEditPoint);
        }
        self.transaction(|seq| {
            // 롤링 편집은 연결 클립의 같은 컷도 옮긴다: 그 컷은 다시 옮기지 않는다.
            let mut done: Vec<ClipId> = Vec::new();
            for (left, right, delta) in ops {
                if [left, right].iter().flatten().any(|c| done.contains(c)) {
                    continue;
                }
                match (left, right) {
                    (Some(l), Some(r)) => {
                        seq.roll(l, delta, sources)?;
                        done.extend(seq.linked(l));
                        done.extend(seq.linked(r));
                    }
                    (Some(l), None) => seq.trim(l, Edge::Out, delta, false, false, sources)?,
                    (None, Some(r)) => seq.trim(r, Edge::In, delta, false, false, sources)?,
                    (None, None) => {}
                }
            }
            Ok(())
        })
    }
}
