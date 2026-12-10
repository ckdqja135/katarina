//! 클립 ▸ 시퀀스로 자동화…(FilmCraft `crates/engine/src/project_tools.rs`의 `automate_to_sequence`,
//! MIT/Apache-2.0): 고른 프로젝트 항목들을 보는 시퀀스의 패치된 트랙에 놓는다. 재생 헤드부터 차례로 놓거나
//! (클립 겹침만큼 앞 클립에 겹치고, 겹친 컷에 기본 전환) 번호 없는 마커(이름 없는 주석 마커)마다 하나씩 놓는다.

use serde::{Deserialize, Serialize};

use crate::SeqFrame;
use crate::edit::{Edge, EditError, SourceRange};
use crate::marker::MarkerKind;
use crate::model::{ClipId, TrackId};
use crate::timeline::{Ids, LinkMap, Sequence, TrackKind, TransitionKind};
use crate::transition::Align;

/// 시퀀스로 자동화 창의 선택(정렬은 호출하는 쪽이 항목 순서로 정한다).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Automate {
    /// 번호 없는 마커에 놓는다. 아니면 재생 헤드부터 차례로 놓는다.
    pub at_markers: bool,
    /// 삽입 편집(아니면 덮어쓰기 편집).
    pub insert: bool,
    /// 차례로 놓을 때 앞 클립과 겹치는 프레임. 어느 쪽 클립 길이의 절반도 넘지 않는다.
    pub overlap: i64,
    pub video_transition: bool,
    pub audio_transition: bool,
    pub ignore_video: bool,
    pub ignore_audio: bool,
}

impl Default for Automate {
    fn default() -> Self {
        Self {
            at_markers: false,
            insert: true,
            overlap: 30,
            video_transition: true,
            audio_transition: true,
            ignore_video: false,
            ignore_audio: false,
        }
    }
}

/// 놓은 클립들과, 차례로 삽입했으면 민 구간(시작, 길이).
type Automated = (Vec<ClipId>, Option<(SeqFrame, i64)>);

impl Sequence {
    /// `sources`를 차례로 놓고 놓은 클립들과, 차례로 삽입했으면 민 구간(시작, 길이)을 돌려준다(차례로 놓기는
    /// `at`부터).
    pub(crate) fn automate(
        &mut self,
        sources: &[SourceRange<'_>],
        at: SeqFrame,
        o: &Automate,
        ids: &mut Ids,
    ) -> Result<Automated, EditError> {
        if sources.is_empty() {
            return Err(EditError::NothingSelected);
        }
        let (video, audio) = self.patched_tracks();
        let tracks = (video.filter(|_| !o.ignore_video), audio.filter(|_| !o.ignore_audio));
        if tracks.0.is_none() && tracks.1.is_none() {
            return Err(EditError::NoSourcePatch);
        }
        let mut sources: Vec<&SourceRange<'_>> = sources.iter().collect();
        // 놓을 자리와, 차례로 놓을 때 컷마다의 겹침.
        let mut overlaps = Vec::new();
        let starts: Vec<SeqFrame> = if o.at_markers {
            let mut marks: Vec<SeqFrame> = self
                .markers()
                .iter()
                .filter(|m| m.name.is_empty() && m.kind == MarkerKind::Comment)
                .map(|m| m.at)
                .collect();
            marks.sort();
            if marks.is_empty() {
                return Err(EditError::NoUnnumberedMarkers);
            }
            sources.truncate(marks.len());
            marks.truncate(sources.len());
            marks
        } else {
            let mut next = at.0;
            let mut starts = Vec::new();
            for (k, s) in sources.iter().enumerate() {
                if k > 0 {
                    let overlap = o.overlap.max(0).min(sources[k - 1].frames / 2).min(s.frames / 2);
                    overlaps.push(overlap);
                    next -= overlap;
                }
                starts.push(SeqFrame(next));
                next += s.frames;
            }
            starts
        };
        if starts.iter().any(|s| s.0 < 0) {
            return Err(EditError::BeforeStart);
        }
        // 차례로 삽입: 놓을 구간 전체만큼 먼저 밀고 그 자리에 덮어쓴다.
        let mut pushed = None;
        if o.insert && !o.at_markers {
            let first = starts[0];
            let end = starts
                .iter()
                .zip(&sources)
                .map(|(a, s)| a.0 + s.frames)
                .max()
                .unwrap_or(first.0);
            let own: Vec<TrackId> = [tracks.0, tracks.1].into_iter().flatten().collect();
            let (rate, mut links) = (self.frame_rate(), LinkMap::default());
            for track in self.ripple_tracks(&own) {
                let t = self.track_mut(track).expect("listed");
                t.split(first, rate, ids, &mut links);
                t.shift(first, end - first.0);
            }
            self.captions_insert(first, end - first.0);
            pushed = Some((first, end - first.0));
        }
        let mut placed: Vec<Vec<ClipId>> = Vec::new();
        for (source, start) in sources.iter().zip(&starts) {
            let insert = o.insert && o.at_markers;
            placed.push(self.place(source, *start, tracks, insert, false, ids)?);
        }
        // 차례로 놓은 컷마다 기본 전환(겹침이 있으면 그 길이, 없으면 기본 길이).
        if !o.at_markers && (o.video_transition || o.audio_transition) {
            for (clips, overlap) in placed.iter().skip(1).zip(&overlaps) {
                for &clip in clips {
                    let Some((track, _)) = self.clip(clip) else { continue };
                    let kind = track.kind;
                    let wanted = match kind {
                        TrackKind::Video => o.video_transition,
                        TrackKind::Audio => o.audio_transition,
                    };
                    if !wanted {
                        continue;
                    }
                    let kind = TransitionKind::for_track(kind);
                    if let Ok(id) = self.place_transition_at(kind, clip, Edge::In, Align::Center, ids)
                        && *overlap > 0
                    {
                        let _ = self.set_transition_span(id, overlap / 2, overlap - overlap / 2);
                    }
                }
            }
        }
        Ok((placed.into_iter().flatten().collect(), pushed))
    }
}
