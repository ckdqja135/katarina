//! 자막: 자막 트랙과 자막 편집, 리플 편집을 따라가기, SRT 읽고 쓰기.
//!
//! 규칙은 FilmCraft(`crates/engine/src/captions.rs`, `crates/edit/src/captions.rs`)·프리미어와 같다.
//!
//! - **추가**: 재생 헤드 자리에 3초짜리 자막을 첫 자막 트랙에 넣는다. 자막 트랙이 없으면 C1을
//!   만든다. 그 자리에 이미 자막이 있으면 넣지 않고, 다음 자막에 닿으면 그 앞까지만 넣는다.
//! - **겹치지 않음**: 한 트랙의 자막은 겹치지 않는다. 옮기거나 다듬어 겹치면 거부한다.
//! - **리플**: 동기화 잠금된 자막 트랙은 삽입·리플 삭제·구간 삭제(간격 닫기)·간격 닫기·리플
//!   다듬기 때 영상과 함께 밀리고 당겨진다. 지운 구간 안의 자막은 지우거나 잘라 낸다.

use crate::edit::{Edge, EditError};
use crate::model::{CaptionId, TrackId};
use crate::time::{FrameRate, SeqFrame};
use crate::timeline::{Caption, CaptionTrack, Ids, Sequence};

/// 재생 헤드에 추가하는 자막의 길이(초).
pub const CAPTION_SECONDS: i64 = 3;
/// 새 자막의 글(FilmCraft의 "New caption").
pub const NEW_CAPTION_TEXT: &str = "새 자막";

impl Sequence {
    /// 새 자막 트랙(C1, C2…)을 맨 아래 자막 트랙 뒤에 더한다.
    pub fn add_caption_track(&mut self, ids: &mut Ids) -> TrackId {
        let id = TrackId(ids.fresh());
        let name = format!("C{}", self.captions.len() + 1);
        self.captions.push(CaptionTrack {
            id,
            name,
            captions: Vec::new(),
            visible: true,
            locked: false,
            sync_lock: true,
        });
        id
    }

    /// 재생 헤드 `at`에 자막을 넣는다(첫 자막 트랙, 없으면 만든다).
    pub fn add_caption(&mut self, at: SeqFrame, text: &str, ids: &mut Ids) -> Result<CaptionId, EditError> {
        if at.0 < 0 {
            return Err(EditError::BeforeStart);
        }
        if self.captions.is_empty() {
            self.add_caption_track(ids);
        }
        let rate = self.frame_rate();
        let track = &mut self.captions[0];
        if track.locked {
            return Err(EditError::TrackLocked(track.id));
        }
        if track.caption_at(at).is_some() {
            return Err(EditError::CaptionHere);
        }
        let next = track
            .captions
            .iter()
            .map(|c| c.start.0)
            .filter(|s| *s > at.0)
            .min()
            .unwrap_or(i64::MAX);
        let frames = rate
            .units_to_frame(CAPTION_SECONDS * 1000, 1000)
            .min(next - at.0)
            .max(1);
        let id = CaptionId(ids.fresh());
        track.captions.push(Caption {
            id,
            start: at,
            frames,
            text: text.to_string(),
        });
        track.captions.sort_by_key(|c| c.start);
        Ok(id)
    }

    /// 자막 글을 바꾼다.
    pub fn set_caption_text(&mut self, id: CaptionId, text: &str) -> Result<(), EditError> {
        let (track, _) = self.caption_mut(id)?;
        track.captions.iter_mut().find(|c| c.id == id).expect("found").text = text.to_string();
        Ok(())
    }

    /// 자막들을 `delta`프레임 옮긴다. 같은 트랙의 다른 자막과 겹치거나 0 앞으로 가면 거부한다.
    pub fn move_captions(&mut self, ids: &[CaptionId], delta: i64) -> Result<(), EditError> {
        for id in ids {
            self.caption_mut(*id)?;
        }
        for track in &mut self.captions {
            let moving = |c: &Caption| ids.contains(&c.id);
            if !track.captions.iter().any(moving) {
                continue;
            }
            let mut next = track.captions.clone();
            for c in next.iter_mut().filter(|c| ids.contains(&c.id)) {
                c.start.0 += delta;
                if c.start.0 < 0 {
                    return Err(EditError::BeforeStart);
                }
            }
            next.sort_by_key(|c| c.start);
            if next.windows(2).any(|w| w[0].end() > w[1].start) {
                return Err(EditError::CaptionOverlap);
            }
            track.captions = next;
        }
        Ok(())
    }

    /// 자막의 시작(`Edge::In`)이나 끝을 `delta`프레임 옮긴다. 1프레임보다 짧아지거나 이웃 자막과
    /// 겹치면 거부한다.
    pub fn trim_caption(&mut self, id: CaptionId, edge: Edge, delta: i64) -> Result<(), EditError> {
        let (track, _) = self.caption_mut(id)?;
        let i = track.captions.iter().position(|c| c.id == id).expect("found");
        let mut c = track.captions[i].clone();
        match edge {
            Edge::In => {
                c.start.0 += delta;
                c.frames -= delta;
            }
            Edge::Out => c.frames += delta,
        }
        if c.frames < 1 {
            return Err(EditError::TooShortCaption);
        }
        if c.start.0 < 0 {
            return Err(EditError::BeforeStart);
        }
        let prev_end = i.checked_sub(1).map_or(SeqFrame(0), |p| track.captions[p].end());
        let next_start = track.captions.get(i + 1).map_or(SeqFrame(i64::MAX), |n| n.start);
        if c.start < prev_end || c.end() > next_start {
            return Err(EditError::CaptionOverlap);
        }
        track.captions[i] = c;
        Ok(())
    }

    /// 자막들을 지운다.
    pub fn delete_captions(&mut self, ids: &[CaptionId]) -> Result<(), EditError> {
        for id in ids {
            self.caption_mut(*id)?;
        }
        for track in &mut self.captions {
            track.captions.retain(|c| !ids.contains(&c.id));
        }
        Ok(())
    }

    /// 자막 파일에서 읽은 자막으로 새 자막 트랙을 만든다. 겹치는 자막은 앞 자막의 끝에서 자른다.
    pub fn import_captions(&mut self, cues: &[Cue], ids: &mut Ids) -> Result<TrackId, EditError> {
        if cues.is_empty() {
            return Err(EditError::NoCaptions);
        }
        let track = self.add_caption_track(ids);
        let mut sorted: Vec<&Cue> = cues.iter().collect();
        sorted.sort_by_key(|c| c.start);
        let mut captions: Vec<Caption> = Vec::new();
        for cue in sorted {
            let start = cue.start.max(captions.last().map_or(0, |c| c.end().0));
            let frames = cue.end - start;
            if frames < 1 {
                continue;
            }
            captions.push(Caption {
                id: CaptionId(ids.fresh()),
                start: SeqFrame(start),
                frames,
                text: cue.text.clone(),
            });
        }
        self.captions.last_mut().expect("just added").captions = captions;
        Ok(track)
    }

    pub(crate) fn caption_track_mut(&mut self, id: TrackId) -> Option<&mut CaptionTrack> {
        self.captions.iter_mut().find(|t| t.id == id)
    }

    fn caption_mut(&mut self, id: CaptionId) -> Result<(&mut CaptionTrack, usize), EditError> {
        let track = self
            .captions
            .iter_mut()
            .find(|t| t.captions.iter().any(|c| c.id == id))
            .ok_or(EditError::NoCaption)?;
        if track.locked {
            return Err(EditError::TrackLocked(track.id));
        }
        let i = track.captions.iter().position(|c| c.id == id).expect("found");
        Ok((track, i))
    }

    /// 삽입: 동기화 잠금된 자막 트랙에서 `at` 이후에 시작하는 자막을 `len`프레임 민다.
    pub(crate) fn captions_insert(&mut self, at: SeqFrame, len: i64) {
        for track in self.captions.iter_mut().filter(|t| t.sync_lock && !t.locked) {
            for c in track.captions.iter_mut().filter(|c| c.start >= at) {
                c.start.0 += len;
            }
        }
    }

    /// 리플로 `[start, end)`가 사라질 때: 동기화 잠금된 자막 트랙에서 그 안의 자막은 지우거나 잘라
    /// 내고, 뒤의 자막은 그 길이만큼 당긴다.
    pub(crate) fn captions_remove(&mut self, start: SeqFrame, end: SeqFrame) {
        let len = end.0 - start.0;
        if len <= 0 {
            return;
        }
        for track in self.captions.iter_mut().filter(|t| t.sync_lock && !t.locked) {
            track.captions.retain_mut(|c| {
                let (a, b) = (c.start.0, c.end().0);
                // 지운 구간을 뺀 나머지만 남긴다.
                let before = (start.0.min(b) - a).max(0);
                let after = (b - end.0.max(a)).max(0);
                c.frames = before + after;
                c.start = SeqFrame(if a < start.0 { a } else { a.max(end.0) - len });
                c.frames >= 1
            });
        }
    }
}

/// 자막 파일의 한 자막: 시퀀스 프레임 `[start, end)`와 글.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cue {
    pub start: i64,
    pub end: i64,
    pub text: String,
}

/// SRT를 읽는다. 시각은 시퀀스 프레임으로 바꾼다(시작은 그 시각에 보이는 프레임부터).
/// 번호·빈 줄·BOM·CRLF를 허용하고, 시각 줄이 맞지 않는 묶음은 건너뛴다.
pub fn parse_srt(text: &str, rate: FrameRate) -> Vec<Cue> {
    let text = text
        .trim_start_matches('\u{feff}')
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    let mut cues = Vec::new();
    for block in text.split("\n\n") {
        let mut lines = block.lines().map(str::trim_end).filter(|l| !l.is_empty()).peekable();
        // 번호 줄은 있어도 없어도 된다.
        if lines.peek().is_some_and(|l| !l.contains("-->")) {
            lines.next();
        }
        let Some((a, b)) = lines.next().and_then(|l| l.split_once("-->")) else {
            continue;
        };
        let (Some(a), Some(b)) = (srt_millis(a), srt_millis(b)) else {
            continue;
        };
        let body: Vec<&str> = lines.collect();
        let start = rate.units_to_frame(a, 1000);
        let end = rate.units_to_frame(b, 1000).max(start + 1);
        cues.push(Cue {
            start,
            end,
            text: body.join("\n"),
        });
    }
    cues
}

/// `HH:MM:SS,mmm`(마침표도 허용)을 밀리초로.
fn srt_millis(s: &str) -> Option<i64> {
    let s = s.split_whitespace().next()?;
    let (hms, ms) = s.split_once([',', '.'])?;
    let mut parts = hms.split(':').map(|p| p.parse::<i64>().ok());
    let (h, m, sec) = (parts.next()??, parts.next()??, parts.next()??);
    let ms: i64 = format!("{ms:0<3}")[..3].parse().ok()?;
    Some(((h * 60 + m) * 60 + sec) * 1000 + ms)
}

/// 자막 트랙을 SRT로 쓴다(시퀀스 프레임 경계를 밀리초로 반올림).
pub fn write_srt(track: &CaptionTrack, rate: FrameRate) -> String {
    write_srt_range(track, rate, SeqFrame(0), SeqFrame(i64::MAX))
}

/// `[start, end)`에 걸친 자막만 그 구간에 맞게 잘라 `start`를 0으로 하여 SRT로 쓴다(범위 내보내기).
pub fn write_srt_range(track: &CaptionTrack, rate: FrameRate, start: SeqFrame, end: SeqFrame) -> String {
    let stamp = |frame: i64| {
        let ms = rate.frame_to_units(frame, 1000);
        format!(
            "{:02}:{:02}:{:02},{:03}",
            ms / 3_600_000,
            ms / 60_000 % 60,
            ms / 1000 % 60,
            ms % 1000
        )
    };
    let mut out = String::new();
    let inside = track
        .captions
        .iter()
        .filter(|c| c.end() > start && c.start < end)
        .map(|c| {
            (
                c.start.0.max(start.0) - start.0,
                c.end().0.min(end.0) - start.0,
                &c.text,
            )
        });
    for (n, (a, b, text)) in inside.enumerate() {
        out.push_str(&format!("{}\n{} --> {}\n{}\n\n", n + 1, stamp(a), stamp(b), text));
    }
    out
}

impl Sequence {
    /// 번인할 자막: `[start, end)` 안에서 보이는 자막(보이는 트랙, C1부터)이 같은 구간마다
    /// (구간 시작, 끝, 글들). 위치는 `start`를 0으로 센다. 자막이 없는 구간은 빠진다.
    pub fn caption_spans(&self, start: SeqFrame, end: SeqFrame) -> Vec<(i64, i64, Vec<String>)> {
        let mut cuts: Vec<i64> = self
            .captions
            .iter()
            .filter(|t| t.visible)
            .flat_map(|t| t.captions.iter().flat_map(|c| [c.start.0, c.end().0]))
            .chain([start.0, end.0])
            .filter(|&f| f >= start.0 && f <= end.0)
            .collect();
        cuts.sort_unstable();
        cuts.dedup();
        let mut spans: Vec<(i64, i64, Vec<String>)> = Vec::new();
        for pair in cuts.windows(2) {
            let texts: Vec<String> = self
                .captions_at(SeqFrame(pair[0]))
                .into_iter()
                .map(|c| c.text.clone())
                .collect();
            if texts.is_empty() {
                continue;
            }
            let (a, b) = (pair[0] - start.0, pair[1] - start.0);
            match spans.last_mut() {
                Some(last) if last.1 == a && last.2 == texts => last.1 = b,
                _ => spans.push((a, b, texts)),
            }
        }
        spans
    }
}
