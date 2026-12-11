//! 대본(텍스트 패널 ▸ 대본, AI ▸ 받아쓰기, FilmCraft `crates/project/src/transcript.rs`·
//! `crates/edit/src/transcript.rs`).
//!
//! [`Transcript`]는 원본 하나(프로젝트의 원본 번호)의 말한 낱말을 **원본 시각**으로 담는다. 그래서 클립을
//! 어떻게 다듬고 옮기고 다시 써도 그대로 맞다. 시퀀스의 대본([`sequence_words`])은 그 낱말을 소리를 내는
//! 오디오 클립을 거쳐 시퀀스 시각으로 옮긴 것이다.
//!
//! - 오디오 트랙은 위(A1)부터 읽는다. 낱말은 그 가운데를 덮는 대본 있는 클립이 처음 나오는 트랙에서만 가져오므로,
//!   두 트랙에 복제한 대사(또는 두 모노 트랙으로 나눈 스테레오)는 한 번만 읽힌다.
//! - 낱말의 가운데(클립 속도로 옮긴 것)가 클립 안에 있으면 그 클립의 낱말이다. 시퀀스 위치는 클립 안으로 자르므로
//!   편집점에 걸린 낱말은 잘린 채로 보인다.
//! - 쓰지 않는 클립, 거꾸로 재생, 프레임 고정, 시간 다시 매기기, 리믹스한 클립의 낱말은 없다(말을 그대로 내지
//!   않는다).
//!
//! 글로 하는 편집은 낱말 구간을 프레임으로 넓힌 시퀀스 구간([`word_range`])을 보통의 구간 삭제에 넘긴다. 일시
//! 정지·추임새 제거([`find_pauses`], [`find_fillers`])는 구간을 여럿 만들고, 한 번에 뒤 구간부터 리플
//! 삭제한다. 자막은 [`caption_blocks`]에서 나온다.

use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::Arc;

use katarina_i18n::tf;
use serde::{Deserialize, Serialize};

use crate::edit::{EditError, Removed};
use crate::model::{AssetId, ClipId, TrackId};
use crate::time::{FrameRate, SeqFrame, TICKS_PER_SECOND, Tick};
use crate::timeline::{Ids, Sequence};

/// 받아쓴 낱말 하나.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Word {
    /// 쓴 그대로의 낱말(붙은 문장 부호 포함, `"안녕하세요,"`). 앞뒤 공백은 없다.
    pub text: String,
    /// 첫 샘플의 원본 시각.
    pub start: Tick,
    /// 끝 바로 뒤의 원본 시각(포함하지 않는다).
    pub end: Tick,
    /// [`Transcript::speakers`]의 번호.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speaker: Option<u32>,
}

impl Word {
    pub fn new(text: impl Into<String>, start: Tick, end: Tick) -> Self {
        Self {
            text: text.into(),
            start,
            end,
            speaker: None,
        }
    }

    /// 앞뒤 문장 부호를 뗀 소문자(`"Um,"` → `"um"`): 찾기와 추임새 비교에 쓴다.
    pub fn normalized(&self) -> String {
        normalize_word(&self.text)
    }
}

/// 소문자로 바꾸고 양 끝의 문장 부호·기호를 뗀다(낱말 안의 아포스트로피는 남는다: `"Don't!"` → `"don't"`).
pub fn normalize_word(s: &str) -> String {
    s.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase()
}

/// 화자 이름.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Speaker {
    pub name: String,
}

/// [`Transcript::speaker_name`]이 돌려주는 가장 긴 화자 이름(바이트).
pub const MAX_SPEAKER_NAME_BYTES: usize = 256;

/// 대본 하나가 가질 수 있는 화자 수. [`Transcript::normalize`]가 더 큰 번호를 버린다.
pub const MAX_SPEAKERS: u32 = 1024;

/// 원본 하나의 대본.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Transcript {
    /// 말한 언어의 ISO 639-1 코드(`"ko"`).
    pub language: String,
    /// 만든 것: 받아쓴 모델(`"whisper-1"`) 등.
    pub source: String,
    pub speakers: Vec<Speaker>,
    /// 시간순이고 서로 겹치지 않는 낱말.
    pub words: Vec<Word>,
}

impl Transcript {
    /// `word`의 화자 이름(이름 목록이 짧으면 `"화자 2"`, 화자가 없으면 `None`). 시퀀스 대본의 낱말마다 이름을
    /// 하나씩 들고 가므로 [`MAX_SPEAKER_NAME_BYTES`]에서 자른다.
    pub fn speaker_name(&self, word: &Word) -> Option<String> {
        let i = word.speaker? as usize;
        Some(match self.speakers.get(i) {
            Some(s) => {
                let end = (0..=MAX_SPEAKER_NAME_BYTES.min(s.name.len()))
                    .rev()
                    .find(|&e| s.name.is_char_boundary(e))
                    .unwrap_or(0);
                s.name[..end].to_string()
            }
            None => speaker_label(i),
        })
    }

    /// 모든 낱말을 띄어 이은 글.
    pub fn text(&self) -> String {
        self.words.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" ")
    }

    /// 원본 구간 `[start, end)`에 걸친 낱말의 번호들.
    pub fn words_in(&self, start: Tick, end: Tick) -> Range<usize> {
        let a = self.words.partition_point(|w| w.end <= start);
        let b = self.words.partition_point(|w| w.start < end);
        a..b.max(a)
    }

    /// 낱말을 시간순으로 놓고 바르게 한다: 빈 낱말은 버리고, `end >= start`, 겹치지 않게(앞 낱말은 늦어도 다음
    /// 낱말의 시작에서 끝난다), 화자 번호는 목록 안에(없는 이름은 "화자 N"으로 채운다).
    pub fn normalize(&mut self) {
        self.words.retain(|w| !w.text.trim().is_empty());
        for w in &mut self.words {
            w.text = w.text.trim().to_string();
            if w.end < w.start {
                w.end = w.start;
            }
        }
        self.words.sort_by_key(|w| (w.start, w.end));
        for i in 1..self.words.len() {
            let s = self.words[i].start;
            if self.words[i - 1].end > s {
                self.words[i - 1].end = s.max(self.words[i - 1].start);
            }
        }
        // 가장 큰 번호가 이름 목록의 크기를 정하므로, 낱말 하나가 이름을 수십억 개 만들게 하지 않는다.
        for w in &mut self.words {
            if w.speaker.is_some_and(|s| s >= MAX_SPEAKERS) {
                w.speaker = None;
            }
        }
        if let Some(m) = self.words.iter().filter_map(|w| w.speaker).max() {
            while self.speakers.len() <= m as usize {
                let name = speaker_label(self.speakers.len());
                self.speakers.push(Speaker { name });
            }
        }
    }

    /// [`Transcript::normalize`]가 맞춰 두는 조건을 확인한다.
    pub fn check(&self) -> Result<(), String> {
        for (i, w) in self.words.iter().enumerate() {
            if w.end < w.start {
                return Err(format!("word {i} ({:?}) ends before it starts", w.text));
            }
            if i > 0 && self.words[i - 1].end > w.start {
                return Err(format!("word {i} ({:?}) overlaps the word before it", w.text));
            }
            if let Some(s) = w.speaker
                && s as usize >= self.speakers.len()
            {
                return Err(format!(
                    "word {i} has speaker {s}, but there are {} speakers",
                    self.speakers.len()
                ));
            }
        }
        Ok(())
    }
}

/// 이름 없는 화자 `i`(0부터)의 이름.
fn speaker_label(i: usize) -> String {
    tf!("화자 {n}", n = i + 1)
}

/// 시퀀스 대본의 낱말.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SeqWord {
    pub text: String,
    /// 시퀀스 시각(틱).
    pub start: Tick,
    pub end: Tick,
    /// 이 낱말이 들리는 클립과 그 원본.
    pub clip: ClipId,
    pub asset: AssetId,
    /// 원본 대본에서의 낱말 번호.
    pub index: usize,
    /// 오디오 트랙 번호(0 = A1).
    pub track: usize,
    pub speaker: Option<String>,
}

impl SeqWord {
    pub fn normalized(&self) -> String {
        normalize_word(&self.text)
    }
}

/// 원본별 대본(프로젝트에 저장된 것).
pub type Transcripts = BTreeMap<AssetId, Arc<Transcript>>;

/// 시퀀스 대본: 오디오 트랙의 대본 있는 클립들의 낱말을 시퀀스 시각 순서로(규칙은 모듈 설명). `transcript`는
/// 클립의 원본으로 그 대본을 찾는다.
pub fn sequence_words(seq: &Sequence, transcript: &dyn Fn(AssetId) -> Option<Arc<Transcript>>) -> Vec<SeqWord> {
    let rate = seq.frame_rate();
    let mut out: Vec<SeqWord> = Vec::new();
    // 위 트랙의 대본 있는 클립이 이미 들려주는 시퀀스 구간.
    let mut claimed = Coverage::default();
    for (ti, track) in seq.audio_tracks().iter().enumerate() {
        let mut mine = Vec::new();
        for clip in track.clips() {
            if clip.disabled
                || clip.pace.reverse
                || clip.pace.hold.is_some()
                || clip.pace.speed == 0
                || clip.remap.is_some()
                || clip.active_remix().is_some()
            {
                continue;
            }
            let Some(tr) = transcript(clip.asset) else {
                continue;
            };
            let (clip_start, clip_end) = (rate.frame_to_tick(clip.start.0), rate.frame_to_tick(clip.end().0));
            mine.push((clip_start, clip_end));
            let speed = i128::from(clip.pace.speed);
            let to_seq = |m: Tick| {
                let d = i128::from(m.0 - clip.source_in.0) * i128::from(crate::speed::FULL_SPEED) / speed;
                Tick(clip_start.0 + d as i64)
            };
            let media_end = clip.source_out(rate);
            for wi in tr.words_in(clip.source_in, media_end.max(clip.source_in)) {
                let w = &tr.words[wi];
                let (a, b) = (to_seq(w.start), to_seq(w.end.max(w.start)));
                let mid = Tick(a.0 + (b.0 - a.0) / 2);
                if mid < clip_start || mid >= clip_end || claimed.contains(mid) {
                    continue;
                }
                let start = a.max(clip_start);
                out.push(SeqWord {
                    text: w.text.clone(),
                    start,
                    end: b.min(clip_end).max(start),
                    clip: clip.id,
                    asset: clip.asset,
                    index: wi,
                    track: ti,
                    speaker: tr.speaker_name(w),
                });
            }
        }
        claimed.add(mine);
    }
    out.sort_by_key(|w| (w.start, w.track));
    out
}

/// 정렬되고 겹치지 않는 빈 아닌 `[start, end)` 구간들: 한 점을 이진 탐색으로 찾으므로 클립과 낱말이 많아도
/// 낱말마다 구간을 하나씩 보지 않는다.
#[derive(Debug, Default)]
struct Coverage(Vec<(Tick, Tick)>);

impl Coverage {
    /// `ranges`를 합친다(비거나 거꾸로 된 구간은 아무것도 덮지 않는다).
    fn add(&mut self, ranges: Vec<(Tick, Tick)>) {
        let mut all: Vec<(Tick, Tick)> = std::mem::take(&mut self.0);
        all.extend(ranges.into_iter().filter(|r| r.1 > r.0));
        all.sort_unstable();
        for (a, b) in all {
            match self.0.last_mut() {
                Some(last) if a <= last.1 => last.1 = last.1.max(b),
                _ => self.0.push((a, b)),
            }
        }
    }

    fn contains(&self, t: Tick) -> bool {
        let i = self.0.partition_point(|r| r.0 <= t);
        i.checked_sub(1).and_then(|i| self.0.get(i)).is_some_and(|r| t < r.1)
    }
}

/// 시각 `t`에 말하고 있는 낱말의 번호(`t` 이전에 시작한 마지막 낱말이 `t` 뒤에 끝나면).
pub fn word_at(words: &[SeqWord], t: Tick) -> Option<usize> {
    let i = words.partition_point(|w| w.start <= t).checked_sub(1)?;
    (t < words[i].end).then_some(i)
}

/// 문단(텍스트 패널의 덩어리): 화자가 바뀌거나 `gap` 이상 쉬는 곳에서 나눈 낱말들.
pub fn paragraphs(words: &[SeqWord], gap: Tick) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut a = 0;
    for i in 1..=words.len() {
        if i == words.len()
            || words[i].speaker != words[i - 1].speaker
            || words[i].start.0 - words[i - 1].end.0 >= gap.0
        {
            if a < i {
                out.push(a..i);
            }
            a = i;
        }
    }
    out
}

/// `query`(낱말 하나 이상, 대소문자와 문장 부호는 보지 않는다. 마지막 낱말은 앞부분만 맞아도 된다)가 나오는
/// 낱말 번호 구간들.
pub fn search(words: &[SeqWord], query: &str) -> Vec<Range<usize>> {
    let q: Vec<String> = query
        .split_whitespace()
        .map(normalize_word)
        .filter(|s| !s.is_empty())
        .collect();
    if q.is_empty() {
        return Vec::new();
    }
    let norm: Vec<String> = words.iter().map(SeqWord::normalized).collect();
    let m = q.len();
    // 앞 낱말들은 통째로 맞아야 하고 마지막은 앞부분만 맞으면 된다. 앞 낱말들이 나오는 곳을 한 번에 모두 찾는다
    // (KMP: 어긋나도 처음부터 다시 맞추지 않는다).
    let (lead, last) = (&q[..m - 1], &q[m - 1]);
    let mut fail = vec![0usize; lead.len()];
    for i in 1..lead.len() {
        let mut k = fail[i - 1];
        while k > 0 && lead[i] != lead[k] {
            k = fail[k - 1];
        }
        fail[i] = k + usize::from(lead[i] == lead[k]);
    }
    let mut starts = Vec::new();
    if lead.is_empty() {
        starts.extend(0..norm.len());
    } else {
        let mut k = 0;
        for (j, w) in norm.iter().enumerate() {
            while k > 0 && *w != lead[k] {
                k = fail[k - 1];
            }
            k += usize::from(*w == lead[k]);
            if k == lead.len() {
                starts.push(j + 1 - k);
                k = fail[k - 1];
            }
        }
    }
    starts
        .into_iter()
        .filter(|&i| norm.get(i + m - 1).is_some_and(|w| w.starts_with(last.as_str())))
        .map(|i| i..i + m)
        .collect()
}

/// `t`를 품은 프레임(내림).
fn floor_frame(rate: FrameRate, t: Tick) -> i64 {
    rate.tick_to_frame(t)
}

/// `t`에서 시작하거나 그 뒤의 첫 프레임 경계(올림).
fn ceil_frame(rate: FrameRate, t: Tick) -> i64 {
    let f = rate.tick_to_frame(t);
    if rate.frame_to_tick(f) < t { f + 1 } else { f }
}

/// `t`에 가장 가까운 프레임 경계(한가운데면 앞).
fn nearest_frame(rate: FrameRate, t: Tick) -> i64 {
    let f = rate.tick_to_frame(t);
    let (a, b) = (rate.frame_to_tick(f), rate.frame_to_tick(f + 1));
    if t.0 - a.0 > b.0 - t.0 { f + 1 } else { f }
}

/// 낱말 `a..=b`의 시퀀스 구간 `[start, end)`(프레임 바깥쪽으로 넓힌다).
pub fn word_range(words: &[SeqWord], a: usize, b: usize, rate: FrameRate) -> Option<(SeqFrame, SeqFrame)> {
    let (a, b) = (a.min(b), a.max(b));
    let (s, e) = (words.get(a)?.start, words.get(b)?.end);
    let s = floor_frame(rate, s);
    let e = ceil_frame(rate, e).max(s + 1);
    Some((SeqFrame(s), SeqFrame(e)))
}

/// 이어진 두 낱말 사이에 `min` 이상 쉬는 곳을 지울 구간으로: 양쪽 낱말 옆에 `keep`만큼 조용함을 남기고 프레임
/// 안쪽으로 좁힌다(그러고 한 프레임도 안 남으면 건너뛴다).
pub fn find_pauses(words: &[SeqWord], min: Tick, keep: Tick, rate: FrameRate) -> Vec<(SeqFrame, SeqFrame)> {
    let mut out = Vec::new();
    for p in words.windows(2) {
        let (a, b) = (p[0].end, p[1].start);
        if b.0 - a.0 < min.0 || b <= a {
            continue;
        }
        let s = ceil_frame(rate, Tick(a.0 + keep.0));
        let e = floor_frame(rate, Tick(b.0 - keep.0));
        if e > s {
            out.push((SeqFrame(s), SeqFrame(e)));
        }
    }
    out
}

/// 늘 지우는 추임새(한국어와 영어). 낱말 하나씩이고, 대소문자와 문장 부호는 보지 않는다.
pub const FILLERS: &[&str] = &[
    "어", "음", "으음", "아", "에", "흠", "엄", "um", "uh", "umm", "uhm", "erm", "er", "ah", "hmm", "mm", "mhm",
];

/// 뜻이 있는 말로도 쓰여서 AI가 추임새로 쓰였는지 판단할 때만 지우는 낱말.
pub const MAYBE_FILLERS: &[&str] = &["그", "저", "이제", "막", "약간", "뭐", "좀", "그냥", "진짜"];

/// 추임새: `fillers`(낱말 하나 또는 "you know" 같은 구, 대소문자와 문장 부호는 보지 않는다)와 맞는 낱말 번호
/// 구간들.
pub fn find_fillers(words: &[SeqWord], fillers: &[&str]) -> Vec<Range<usize>> {
    let norm: Vec<String> = words.iter().map(SeqWord::normalized).collect();
    let mut phrases: Vec<Vec<String>> = fillers
        .iter()
        .map(|f| {
            f.split_whitespace()
                .map(normalize_word)
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
        })
        .filter(|p| !p.is_empty())
        .collect();
    // 긴 구부터: "you know"가 "you" 하나보다 앞선다.
    phrases.sort_by_key(|p| std::cmp::Reverse(p.len()));
    let mut out = Vec::new();
    let mut i = 0;
    while i < norm.len() {
        let hit = phrases
            .iter()
            .find(|p| i + p.len() <= norm.len() && p.iter().enumerate().all(|(k, w)| norm[i + k] == *w));
        match hit {
            Some(p) => {
                out.push(i..i + p.len());
                i += p.len();
            }
            None => i += 1,
        }
    }
    out
}

/// 추임새 `hits`를 지우는 시퀀스 구간들: 낱말 구간을 가장 가까운 프레임으로 맞춘다(이웃 낱말의 프레임으로는
/// 들어가지 않는다).
pub fn filler_ranges(words: &[SeqWord], hits: &[Range<usize>], rate: FrameRate) -> Vec<(SeqFrame, SeqFrame)> {
    let mut out = Vec::new();
    for h in hits {
        if h.is_empty() || h.end > words.len() {
            continue;
        }
        let (a, b) = (h.start, h.end - 1);
        let mut s = nearest_frame(rate, words[a].start);
        let mut e = nearest_frame(rate, words[b].end);
        if a > 0 && rate.frame_to_tick(s) < words[a - 1].end {
            s = floor_frame(rate, words[a - 1].end) + 1;
        }
        if let Some(n) = words.get(b + 1)
            && rate.frame_to_tick(e) > n.start
        {
            e = floor_frame(rate, n.start);
        }
        if e > s {
            out.push((SeqFrame(s), SeqFrame(e)));
        }
    }
    out
}

/// 구간들을 정렬하고 겹치거나 맞닿은 것을 합친다.
pub fn merge_ranges(mut r: Vec<(SeqFrame, SeqFrame)>) -> Vec<(SeqFrame, SeqFrame)> {
    r.sort();
    let mut out: Vec<(SeqFrame, SeqFrame)> = Vec::new();
    for x in r.into_iter().filter(|x| x.1 > x.0) {
        match out.last_mut() {
            Some(l) if x.0 <= l.1 => l.1 = l.1.max(x.1),
            _ => out.push(x),
        }
    }
    out
}

/// 구간들을 잠기지 않은 모든 트랙(과 동기화 잠금된 자막 트랙)에서 리플 삭제한다. 앞 구간의 자리가 바뀌지 않게
/// 뒤 구간부터 지우고, 지운 차례대로 돌려준다.
pub(crate) fn ripple_delete_ranges(
    seq: &mut Sequence,
    ranges: &[(SeqFrame, SeqFrame)],
    ids: &mut Ids,
) -> Result<Vec<Removed>, EditError> {
    let ranges = merge_ranges(ranges.to_vec());
    if ranges.is_empty() {
        return Err(EditError::EmptyRange);
    }
    let tracks: Vec<TrackId> = seq.tracks().filter(|t| !t.locked).map(|t| t.id).collect();
    let mut removed = Vec::new();
    for (start, end) in ranges.into_iter().rev() {
        removed.push(seq.extract_on(&tracks, start, end, ids)?);
    }
    Ok(removed)
}

/// 대본으로 자막 만들기의 규칙(프리미어 창의 기본값).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CaptionRules {
    /// 한 줄의 최대 글자 수.
    pub max_chars: usize,
    /// 자막 하나의 줄 수(1 = 한 줄, 2 = 두 줄).
    pub lines: usize,
    /// 가장 짧은 자막 길이: 짧은 자막은 뒤의 조용한 곳으로 늘리되 다음 자막을 덮지 않는다.
    pub min_duration: Tick,
    /// 가장 긴 자막 길이.
    pub max_duration: Tick,
    /// 이어진 자막 사이에 비워 두는 프레임.
    pub gap_frames: i64,
    /// 이만큼 쉬면 새 자막을 시작한다.
    pub break_pause: Tick,
}

impl Default for CaptionRules {
    fn default() -> Self {
        let second = TICKS_PER_SECOND as i64;
        Self {
            max_chars: 42,
            lines: 2,
            min_duration: Tick(second),
            max_duration: Tick(7 * second),
            gap_frames: 0,
            break_pause: Tick(second),
        }
    }
}

/// 낱말로 만든 자막 하나: 시퀀스 프레임 `[start, end)`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CaptionBlock {
    pub start: SeqFrame,
    pub end: SeqFrame,
    /// 줄을 `\n`으로 이은 글.
    pub text: String,
    pub speaker: Option<String>,
    /// 보이는 낱말 번호 구간.
    pub words: Range<usize>,
}

/// 낱말을 자막으로 나눈다: 낱말은 `max_chars` 이하의 줄을 채우고(더 긴 낱말 하나는 한 줄을 다 쓴다) 자막은
/// `lines`줄이다. 화자가 바뀌거나, `break_pause`만큼 쉬거나, `max_duration`을 넘거나, 반 넘게 찬 자막에서 문장이
/// 끝나면 새 자막을 시작한다. 시각은 프레임에 맞추고, 자막끼리 겹치지 않으며 사이에 `gap_frames`를 둔다.
pub fn caption_blocks(words: &[SeqWord], rules: &CaptionRules, rate: FrameRate) -> Vec<CaptionBlock> {
    let max_chars = rules.max_chars.max(1);
    let max_lines = rules.lines.max(1);
    let cap_chars = max_chars * max_lines;
    let mut groups: Vec<Range<usize>> = Vec::new();
    let mut a = 0;
    let mut lines: Vec<usize> = vec![0];
    for i in 0..words.len() {
        let w = &words[i];
        let len = w.text.chars().count();
        if i > a {
            let prev = &words[i - 1];
            let cur = *lines.last().unwrap_or(&0);
            let fits_line = cur + 1 + len <= max_chars;
            let fits = fits_line || lines.len() < max_lines;
            let used: usize = lines.iter().sum::<usize>() + lines.len() - 1;
            let sentence_end = prev.text.ends_with(['.', '?', '!']) && used * 2 >= cap_chars;
            let brk = !fits
                || w.speaker != prev.speaker
                || w.start.0 - prev.end.0 >= rules.break_pause.0
                || w.end.0 - words[a].start.0 > rules.max_duration.0
                || sentence_end;
            if brk {
                groups.push(a..i);
                a = i;
                lines = vec![len];
                continue;
            }
            if fits_line {
                if let Some(l) = lines.last_mut() {
                    *l += 1 + len;
                }
            } else {
                lines.push(len);
            }
        } else {
            lines = vec![len];
        }
    }
    if a < words.len() {
        groups.push(a..words.len());
    }
    let gap = rules.gap_frames.max(0);
    let mut out: Vec<CaptionBlock> = Vec::new();
    for g in groups {
        let mut text_lines: Vec<String> = vec![String::new()];
        for w in &words[g.clone()] {
            let Some(l) = text_lines.last_mut() else {
                break;
            };
            if l.is_empty() {
                l.push_str(&w.text);
            } else if l.chars().count() + 1 + w.text.chars().count() <= max_chars {
                l.push(' ');
                l.push_str(&w.text);
            } else {
                text_lines.push(w.text.clone());
            }
        }
        let start = floor_frame(rate, words[g.start].start);
        let end = ceil_frame(rate, words[g.end - 1].end);
        out.push(CaptionBlock {
            start: SeqFrame(start),
            end: SeqFrame(end.max(start + 1)),
            text: text_lines.join("\n"),
            speaker: words[g.start].speaker.clone(),
            words: g,
        });
    }
    // 겹치지 않게, 가장 짧은 길이(뒤의 조용한 곳으로, 다음 자막은 덮지 않는다).
    for i in 0..out.len() {
        if i > 0 {
            let min_start = out[i - 1].end.0 + gap;
            if out[i].start.0 < min_start {
                out[i].start = SeqFrame(min_start);
                out[i].end = SeqFrame(out[i].end.0.max(min_start + 1));
            }
        }
        let next = out.get(i + 1).map(|n| n.start.0);
        let b = &mut out[i];
        let begins = rate.frame_to_tick(b.start.0);
        if rate.frame_to_tick(b.end.0).0 - begins.0 < rules.min_duration.0 {
            b.end = SeqFrame(ceil_frame(rate, Tick(begins.0 + rules.min_duration.0)));
        }
        if let Some(n) = next {
            b.end = SeqFrame(b.end.0.min(n - gap).max(b.start.0 + 1));
        }
    }
    out
}

#[cfg(test)]
mod tests;
