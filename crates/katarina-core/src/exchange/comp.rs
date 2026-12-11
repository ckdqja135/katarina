//! AAF와 OMF가 함께 쓰는 몹(mob) 짜임의 구성 모델과 [`Timeline`] 사이의 변환(FilmCraft
//! `crates/interchange/src/comp.rs`, `essence.rs`와 craft-libs `craft-aaf`의 `model.rs`).
//!
//! 두 형식 모두 타임라인을 슬롯(트랙)의 구성으로 적는다. 슬롯은 빈칸·원본 클립·전환이 이어진 것이고, 전환은 앞
//! 조각의 끝과 뒤 조각의 머리에 **겹친다**(트랙 길이 = 조각 길이의 합 − 전환 길이의 합). 클립은 마스터 몹과 파일
//! 원본 몹을 거쳐 미디어를 가리킨다: 여기서는 에센스마다 [`Source`] 하나, 같은 미디어는 `key`로 묶는다.
//! 시간은 모두 틱이고, 형식이 편집 단위로 바꾼다.
//!
//! ```text
//!  클립 A ────────────┐                 A의 조각: [A 머리, 전환 끝]
//!               ┌─ 전환 ─┐  (컷 = 시작 + cut)
//!                └──────── 클립 B       B의 조각: [전환 시작, B 끝]
//! ```

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use katarina_i18n::{t, tf};

use super::{Fade, Gain, Item, Lane, Mark, Media, Timeline, color_word, kind_of, label_of};
use crate::model::MediaKind;
use crate::time::{FrameRate, TICKS_PER_SECOND, Tick};
use crate::timeline::TransitionKind;

/// 그림이나 소리.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CKind {
    Picture,
    Sound,
}

/// 문서 하나: 구성들과 그것이 가리키는 미디어.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Document {
    /// 맨 위 구성들(시퀀스).
    pub compositions: Vec<Composition>,
    pub sources: Vec<Source>,
}

/// 구성 하나(시퀀스).
#[derive(Clone, Debug, PartialEq)]
pub struct Composition {
    pub name: String,
    pub rate: FrameRate,
    pub sample_rate: u32,
    pub width: u32,
    pub height: u32,
    /// 시작 타임코드(`rate`의 프레임).
    pub start_tc: i64,
    pub drop: bool,
    pub tracks: Vec<CTrack>,
    pub markers: Vec<CMarker>,
}

/// 구성의 트랙 하나.
#[derive(Clone, Debug, PartialEq)]
pub struct CTrack {
    pub kind: CKind,
    pub name: String,
    /// 물리 트랙 번호(종류마다 1부터).
    pub number: u32,
    /// 소리: 트랙의 채널 수(1 모노, 2 스테레오).
    pub channels: u32,
    pub items: Vec<CItem>,
}

/// 트랙의 조각 하나.
#[derive(Clone, Debug, PartialEq)]
pub enum CItem {
    Filler(i64),
    Clip(CClip),
    Transition(CTransition),
}

impl CItem {
    pub(crate) fn len(&self) -> i64 {
        match self {
            CItem::Filler(l) => *l,
            CItem::Clip(c) => c.len,
            CItem::Transition(t) => t.len,
        }
    }
}

/// 트랙 조각들의 길이(전환은 겹치므로 뺀다).
pub fn track_length(items: &[CItem]) -> i64 {
    items.iter().fold(0i64, |a, i| match i {
        CItem::Transition(t) => a.saturating_sub(t.len),
        other => a.saturating_add(other.len()),
    })
}

/// 원본 하나의 구간.
#[derive(Clone, Debug, PartialEq)]
pub struct CClip {
    pub len: i64,
    /// [`Document::sources`]의 번호.
    pub source: usize,
    /// 조각 첫 시각의 원본(파일) 시각.
    pub start: i64,
    /// 소리: 클립 게인(점은 조각 머리에서 잰다).
    pub gain: Option<Gain>,
    pub name: String,
}

/// 앞뒤 조각 사이의 전환.
#[derive(Clone, Debug, PartialEq)]
pub struct CTransition {
    pub len: i64,
    /// 전환 시작에서 컷까지.
    pub cut: i64,
    /// 전환 이름(쓴 프로그램이 정한다): `cross_dissolve`, `dip_to_black`, `wipe`가 든 이름, 소리는
    /// `constant_power`, `constant_gain`, `exponential_fade`.
    pub effect: String,
}

/// 구성의 마커.
#[derive(Clone, Debug, PartialEq)]
pub struct CMarker {
    pub start: i64,
    pub duration: i64,
    pub name: String,
    pub comment: String,
    pub color: Option<String>,
}

/// 에센스 하나: 미디어의 그림, 또는 소리의 몇 채널을 담은 파일(또는 문서 안의 데이터).
#[derive(Clone, Debug, PartialEq)]
pub struct Source {
    /// 같은 미디어(마스터 몹 하나)의 원본을 묶는다.
    pub key: String,
    pub name: String,
    pub kind: CKind,
    /// 에센스가 있는 파일. 문서 안의 데이터면 `None`.
    pub path: Option<PathBuf>,
    /// 소리: 이 원본이 내보이는 파일의 채널(0부터, 모노로 나눈 것). `None`이면 모두.
    pub channel: Option<u32>,
    /// 소리: 내보이는 채널 수(`channel`이 있으면 1).
    pub channels: u32,
    /// 소리: 파일(데이터)의 채널 수.
    pub file_channels: u32,
    pub width: u32,
    pub height: u32,
    /// 그림: 미디어의 프레임 레이트.
    pub frame_rate: FrameRate,
    pub sample_rate: u32,
    pub bits: u16,
    /// 에센스의 길이.
    pub length: i64,
    /// 에센스 0의 미디어 시각(잘라 낸 에센스).
    pub offset: i64,
    /// 문서 안에 든 PCM(리틀 엔디언, 채널이 번갈아).
    pub embedded: Option<Vec<u8>>,
}

/// 문서에서 읽는 시간의 한계(약 3.3일).
pub const MAX_TIME: i64 = 1 << 56;

/// 레이트 `num/den`의 편집 단위 `n`개의 틱(가까운 틱).
pub fn units_to_ticks(n: i64, num: i64, den: i64) -> i64 {
    if num <= 0 || den <= 0 {
        return 0;
    }
    let t = i128::from(n) * i128::from(den) * i128::from(TICKS_PER_SECOND);
    let (q, r) = (t.div_euclid(i128::from(num)), t.rem_euclid(i128::from(num)));
    let q = q + i128::from(r * 2 >= i128::from(num));
    q.clamp(-i128::from(MAX_TIME), i128::from(MAX_TIME)) as i64
}

/// `t`에 가장 가까운 편집 단위 수와 `t`가 단위 위에 있는지.
pub fn ticks_to_units(t: i64, num: i64, den: i64) -> (i64, bool) {
    if num <= 0 || den <= 0 {
        return (0, false);
    }
    let x = i128::from(t) * i128::from(num);
    let d = i128::from(den) * i128::from(TICKS_PER_SECOND);
    let (q, r) = (x.div_euclid(d), x.rem_euclid(d));
    let n = q + i128::from(r * 2 >= d);
    (n.clamp(i128::from(i64::MIN), i128::from(i64::MAX)) as i64, r == 0)
}

/// 레이트의 반올림한 초당 프레임(타임코드의 FPS).
pub fn timecode_base(rate: FrameRate) -> i64 {
    (i64::from(rate.num()) + i64::from(rate.den()) / 2) / i64::from(rate.den())
}

/// 같은 경고는 한 번만.
/// FNV-1a: 쓴 파일의 ID를 내용에서 만든다(같은 시퀀스는 같은 파일).
pub(crate) fn fnv(s: &[u8], h: u64) -> u64 {
    s.iter()
        .fold(h, |h, &b| (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01B3))
}

pub(crate) fn warn(warnings: &mut Vec<String>, text: impl Into<String>) {
    let text = text.into();
    if !warnings.contains(&text) {
        warnings.push(text);
    }
}

// ---------------------------------------------------------------------------------------------
// 내보내기: 타임라인 → 구성
// ---------------------------------------------------------------------------------------------

/// 에센스의 바이트가 있는 곳.
#[derive(Clone, Debug, PartialEq)]
pub enum EssenceData {
    /// 문서에 넣는 PCM(리틀 엔디언, 채널이 번갈아).
    Embedded(Vec<u8>),
    /// 따로 쓴 파일.
    File(PathBuf),
}

/// 내보내며 준비한 소리 한 덩이: 미디어 하나(모노로 나누면 그 채널 하나)의 구간.
#[derive(Clone, Debug, PartialEq)]
pub struct Essence {
    /// [`Timeline::media`]의 번호.
    pub media: usize,
    /// `Some(c)`: 원본 채널 `c`만 담은 모노 에센스.
    pub channel: Option<u16>,
    /// 첫 표본의 미디어 시각.
    pub start: i64,
    pub frames: u64,
    pub sample_rate: u32,
    pub bits: u16,
    pub channels: u16,
    pub data: EssenceData,
}

/// 내보내기 설정.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ExportOptions {
    /// 여러 채널의 소리를 모노 트랙들로 나눈다(채널마다 슬롯 하나).
    pub breakout: bool,
    /// 비디오 트랙을 쓰지 않는다(OMF).
    pub audio_only: bool,
    /// 준비한 소리. 에센스가 없는 미디어는 원래 파일을 가리킨다.
    pub essence: Vec<Essence>,
}

/// 문서가 가리킬 소리 구간 하나(핸들 포함, 미디어 안으로).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AudioNeed {
    pub media: usize,
    pub start: i64,
    pub end: i64,
}

/// 오디오 트랙의 클립이 쓰는 소리 구간들(미디어마다 하나, 미디어 순서). 클립은 100% 빠르기로 쓰므로
/// 원본 시작부터 클립 길이만큼이다. `whole`이면 미디어 전체.
pub fn audio_needs(timeline: &Timeline, handles: i64, whole: bool) -> Vec<AudioNeed> {
    let mut needs: Vec<AudioNeed> = Vec::new();
    for item in timeline.audio.iter().flat_map(|l| &l.clips) {
        let Some(media) = timeline.media.get(item.media).filter(|m| m.sound.is_some()) else {
            continue;
        };
        let length = media.length.0.max(0);
        let len = timeline.rate.frame_to_tick(item.frames).0;
        let (mut start, mut end) = ((item.source_in.0 - handles).max(0), item.source_in.0 + len + handles);
        if length > 0 {
            end = end.min(length);
        }
        if whole {
            (start, end) = (0, length.max(end));
        }
        match needs.iter_mut().find(|n| n.media == item.media) {
            Some(n) => (n.start, n.end) = (n.start.min(start), n.end.max(end)),
            None => needs.push(AudioNeed {
                media: item.media,
                start,
                end,
            }),
        }
    }
    needs.sort_by_key(|n| n.media);
    needs
}

/// 전환이 클립에 놓인 모양.
#[derive(Clone, Copy)]
enum Side {
    /// 이웃 클립과 함께: 전환의 타임라인 구간.
    TwoSided(i64, i64),
    /// 없음에서/으로의 페이드: 길이.
    OneSided(i64),
}

struct Exporter<'a> {
    timeline: &'a Timeline,
    opts: &'a ExportOptions,
    doc: Document,
    memo: HashMap<(usize, CKind, Option<u32>), usize>,
    warnings: &'a mut Vec<String>,
}

/// 내보낼 문서: 시퀀스 하나를 맨 위 구성으로. 담지 못한 것은 `warnings`에 더한다.
pub fn document(timeline: &Timeline, opts: &ExportOptions, warnings: &mut Vec<String>) -> Document {
    let rate = timeline.rate;
    let mut ex = Exporter {
        timeline,
        opts,
        doc: Document::default(),
        memo: HashMap::new(),
        warnings,
    };
    let tick = |frames: i64| rate.frame_to_tick(frames).0;
    let mut comp = Composition {
        name: timeline.name.clone(),
        rate,
        sample_rate: timeline.sample_rate.max(1),
        width: timeline.width,
        height: timeline.height,
        start_tc: 0,
        drop: matches!((rate.num(), rate.den()), (30_000 | 60_000, 1001)),
        tracks: Vec::new(),
        markers: timeline
            .markers
            .iter()
            .map(|m| CMarker {
                start: tick(m.at),
                duration: tick(m.len),
                name: m.name.clone(),
                comment: m.comment.clone(),
                color: Some(color_word(m.color).to_string()),
            })
            .collect(),
    };
    if !opts.audio_only {
        for (i, lane) in timeline.video.iter().enumerate() {
            let items = ex.track(lane, CKind::Picture, None);
            comp.tracks.push(CTrack {
                kind: CKind::Picture,
                name: format!("V{}", i + 1),
                number: i as u32 + 1,
                channels: 0,
                items,
            });
        }
    }
    let mut n = 0;
    for lane in &timeline.audio {
        // 트랙의 채널 수: 클립이 듣는 채널 수의 최댓값(빈 트랙은 스테레오).
        let channels = lane
            .clips
            .iter()
            .filter_map(|c| {
                let (_, ch) = timeline.media.get(c.media)?.sound?;
                Some(if c.channel.is_some() { 1 } else { u32::from(ch) })
            })
            .max()
            .unwrap_or(2)
            .clamp(1, 6);
        if opts.breakout {
            for c in 0..channels {
                n += 1;
                let items = ex.track(lane, CKind::Sound, Some(c));
                comp.tracks.push(CTrack {
                    kind: CKind::Sound,
                    name: format!("A{n}"),
                    number: n,
                    channels: 1,
                    items,
                });
            }
        } else {
            n += 1;
            let items = ex.track(lane, CKind::Sound, None);
            comp.tracks.push(CTrack {
                kind: CKind::Sound,
                name: format!("A{n}"),
                number: n,
                channels,
                items,
            });
        }
    }
    if opts.audio_only && !timeline.video.iter().all(|l| l.clips.is_empty()) {
        warn(ex.warnings, t!("OMF에는 소리만 씁니다. 비디오 트랙은 빠졌습니다."));
    }
    ex.doc.compositions.push(comp);
    ex.doc
}

impl Exporter<'_> {
    /// 클립의 원본(`sub`: 모노로 나눈 트랙의 채널). 그 종류가 없으면 `None`.
    fn source_of(&mut self, item: &Item, kind: CKind, sub: Option<u32>) -> Option<usize> {
        let media = self.timeline.media.get(item.media)?;
        // 이 슬롯이 듣는 원본 채널.
        let channel = match (sub, item.channel) {
            (Some(0), Some(k)) => Some(u32::from(k)),
            (Some(_), Some(_)) => return None,
            (Some(c), None) => Some(c),
            (None, k) => k.map(u32::from),
        };
        match kind {
            CKind::Picture if media.picture.is_none() && media.kind != MediaKind::Still => return None,
            CKind::Sound => {
                let (_, file_channels) = media.sound?;
                if channel.is_some_and(|c| c >= u32::from(file_channels)) {
                    return None;
                }
            }
            _ => {}
        }
        let channel = channel.filter(|_| kind == CKind::Sound);
        if let Some(&i) = self.memo.get(&(item.media, kind, channel)) {
            return Some(i);
        }
        let essence = self
            .opts
            .essence
            .iter()
            .find(|e| e.media == item.media && (e.channel.map(u32::from) == channel || e.channel.is_none()))
            .filter(|_| kind == CKind::Sound);
        let (width, height) = media.picture.unwrap_or((0, 0));
        let (sample_rate, file_channels) = media.sound.unwrap_or((48_000, 2));
        let mut s = Source {
            key: format!("media:{}", item.media),
            name: media.name.clone(),
            kind,
            path: Some(media.path.clone()),
            channel: None,
            channels: 0,
            file_channels: 0,
            width,
            height,
            frame_rate: media.rate,
            sample_rate: sample_rate.max(1),
            bits: 16,
            length: if media.kind == MediaKind::Still {
                0
            } else {
                media.length.0.max(0)
            },
            offset: 0,
            embedded: None,
        };
        if kind == CKind::Sound {
            s.file_channels = u32::from(file_channels.max(1));
            s.channel = channel;
            if let Some(e) = essence {
                s.sample_rate = e.sample_rate.max(1);
                s.bits = e.bits;
                s.file_channels = u32::from(e.channels.max(1));
                // 채널마다의 에센스는 모노 파일이다.
                if e.channel.is_some() {
                    s.channel = None;
                }
                s.offset = e.start;
                s.length = units_to_ticks(e.frames as i64, i64::from(s.sample_rate), 1);
                match &e.data {
                    EssenceData::Embedded(d) => {
                        s.path = None;
                        s.embedded = Some(d.clone());
                    }
                    EssenceData::File(path) => s.path = Some(path.clone()),
                }
            }
            s.channels = if s.channel.is_some() { 1 } else { s.file_channels };
        }
        let i = self.doc.sources.len();
        self.doc.sources.push(s);
        self.memo.insert((item.media, kind, channel), i);
        Some(i)
    }

    /// 트랙 하나의 조각들(FilmCraft `Exporter::track`).
    fn track(&mut self, lane: &Lane, kind: CKind, sub: Option<u32>) -> Vec<CItem> {
        let rate = self.timeline.rate;
        let tick = |frames: i64| rate.frame_to_tick(frames).0;
        // 쓸 수 있는 클립과 그 원본, 그리고 레인 번호 → 여기 번호.
        let mut clips: Vec<(&Item, usize)> = Vec::new();
        let mut index: HashMap<usize, usize> = HashMap::new();
        for (k, c) in lane.clips.iter().enumerate() {
            if let Some(s) = self.source_of(c, kind, sub) {
                index.insert(k, clips.len());
                clips.push((c, s));
            }
        }
        let mut tin: Vec<Option<(Side, &Fade)>> = vec![None; clips.len()];
        let mut tout: Vec<Option<(Side, &Fade)>> = vec![None; clips.len()];
        for f in &lane.fades {
            let a = f.from.and_then(|i| index.get(&i).copied());
            let b = f.to.and_then(|i| index.get(&i).copied());
            let cut = match (a, b) {
                (Some(a), _) => tick(clips[a].0.end()),
                (_, Some(b)) => tick(clips[b].0.start),
                _ => continue,
            };
            let (ts, te) = (cut - tick(f.before), cut - tick(f.before) + tick(f.frames));
            match (a, b) {
                (Some(a), Some(b)) if b == a + 1 && clips[a].0.end() == clips[b].0.start => {
                    tout[a] = Some((Side::TwoSided(ts, te), f));
                    tin[b] = Some((Side::TwoSided(ts, te), f));
                }
                (None, Some(b)) => {
                    let c = clips[b].0;
                    let len = (te.min(tick(c.end())) - ts.max(tick(c.start))).max(0);
                    if len > 0 {
                        tin[b] = Some((Side::OneSided(len), f));
                    }
                }
                (Some(a), None) => {
                    let c = clips[a].0;
                    let len = (te.min(tick(c.end())) - ts.max(tick(c.start))).max(0);
                    if len > 0 {
                        tout[a] = Some((Side::OneSided(len), f));
                    }
                }
                _ => {}
            }
        }
        let mut out = Vec::new();
        let mut cursor = 0i64;
        // 타임라인은 적어도 여기까지(페이드 아웃 뒤).
        let mut tail = 0i64;
        for (i, &(c, src)) in clips.iter().enumerate() {
            let (s, e) = (tick(c.start), tick(c.end()));
            let mut seg_start = s;
            match tin[i] {
                Some((Side::TwoSided(ts, _), _)) => seg_start = ts,
                Some((Side::OneSided(len), f)) => {
                    // 빈칸이 페이드 끝까지 가고, 전환이 그 끝 `len`과 클립 머리에 걸친다.
                    if s + len > cursor {
                        out.push(CItem::Filler(s + len - cursor));
                    }
                    out.push(CItem::Transition(CTransition {
                        len,
                        cut: 0,
                        effect: effect_name(f.kind).into(),
                    }));
                }
                None => {
                    if s > cursor {
                        out.push(CItem::Filler(s - cursor));
                    }
                }
            }
            let seg_end = match tout[i] {
                Some((Side::TwoSided(_, te), _)) => te,
                _ => e,
            };
            if c.speed != 1.0 {
                warn(
                    self.warnings,
                    t!("속도·역방향·프레임 고정은 쓰지 않았습니다(클립은 100%로 재생합니다)."),
                );
            }
            let offset = self.doc.sources[src].offset;
            // 100%로 쓰므로 타임라인과 미디어가 함께 간다.
            let start = c.source_in.0 + (seg_start - s) - offset;
            if start < 0 {
                warn(self.warnings, t!("클립이 잘라 낸 에센스보다 앞의 미디어를 씁니다."));
            }
            let mut gain = c.gain.clone().filter(|_| kind == CKind::Sound);
            if let Some(Gain::Varying { points, .. }) = &mut gain {
                for p in points.iter_mut() {
                    p.0 += s - seg_start;
                }
            }
            out.push(CItem::Clip(CClip {
                len: seg_end - seg_start,
                source: src,
                start,
                gain,
                name: c.name.clone(),
            }));
            cursor = seg_end;
            match tout[i] {
                Some((Side::TwoSided(ts, _), f)) => {
                    out.push(CItem::Transition(CTransition {
                        len: seg_end - ts,
                        cut: e - ts,
                        effect: effect_name(f.kind).into(),
                    }));
                    cursor = ts;
                    tail = tail.max(seg_end);
                }
                Some((Side::OneSided(len), f)) => {
                    out.push(CItem::Transition(CTransition {
                        len,
                        cut: len,
                        effect: effect_name(f.kind).into(),
                    }));
                    cursor = e - len;
                    tail = tail.max(e);
                }
                None => tail = tail.max(e),
            }
        }
        if tail > cursor {
            out.push(CItem::Filler(tail - cursor));
        }
        out
    }
}

/// 전환 종류의 모델 이름.
fn effect_name(kind: TransitionKind) -> &'static str {
    match kind {
        TransitionKind::CrossDissolve => "cross_dissolve",
        TransitionKind::DipToBlack => "dip_to_black",
        TransitionKind::ConstantPower => "constant_power",
        TransitionKind::ConstantGain => "constant_gain",
        TransitionKind::ExponentialFade => "exponential_fade",
    }
}

/// 모델 이름의 전환 종류(모르는 것은 기본 전환).
fn effect_kind(name: &str, sound: bool, warnings: &mut Vec<String>) -> TransitionKind {
    match (name, sound) {
        ("constant_gain", true) => TransitionKind::ConstantGain,
        ("exponential_fade", true) => TransitionKind::ExponentialFade,
        (_, true) => TransitionKind::ConstantPower,
        ("dip_to_black", false) => TransitionKind::DipToBlack,
        (n, false) => {
            if n.contains("wipe") {
                warn(warnings, t!("와이프 전환은 교차 디졸브로 가져왔습니다."));
            }
            TransitionKind::CrossDissolve
        }
    }
}

// ---------------------------------------------------------------------------------------------
// 가져오기: 구성 → 타임라인
// ---------------------------------------------------------------------------------------------

/// 문서 안에 들어 있던 소리: 가져오면서 WAVE 파일로 쓸 것.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Extracted {
    pub path: PathBuf,
    pub bytes: Vec<u8>,
}

/// 파일 이름에 쓸 수 없는 글자를 `_`로.
fn safe_name(name: &str) -> String {
    let n: String = name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || " -_.".contains(c) {
                c
            } else {
                '_'
            }
        })
        .collect();
    let n = n.trim().trim_matches('.').to_string();
    if n.is_empty() { "오디오".into() } else { n }
}

/// 문서의 첫 구성을 타임라인으로. 문서 안의 소리는 `folder`에 쓸 WAVE 파일로 돌려준다. 타임라인은
/// [`Timeline::tidy`]를 거친 것이다.
pub fn timeline(doc: &Document, folder: &Path, warnings: &mut Vec<String>) -> Option<(Timeline, Vec<Extracted>)> {
    let comp = doc.compositions.first()?;
    if doc.compositions.len() > 1 {
        warn(
            warnings,
            tf!(
                "시퀀스 {n}개 가운데 첫 시퀀스만 가져왔습니다.",
                n = doc.compositions.len()
            ),
        );
    }
    let rate = FrameRate::new(comp.rate.num(), comp.rate.den()).unwrap_or(comp.rate);
    let frame = rate.frame_to_tick(1).0.max(1);
    let mut inexact = false;
    let mut near = |t: i64| {
        inexact |= t % frame != 0;
        rate.tick_to_frame(Tick(t.saturating_add(frame / 2)))
    };
    // 원본 → 미디어 번호. 문서 안의 소리는 파일로 꺼낸다.
    let mut extracted: Vec<(String, Extracted)> = Vec::new();
    let mut media: Vec<Media> = Vec::new();
    let mut media_of: Vec<Option<usize>> = vec![None; doc.sources.len()];
    let mut used: Vec<bool> = vec![false; doc.sources.len()];
    for t in &comp.tracks {
        for i in &t.items {
            if let CItem::Clip(c) = i
                && let Some(u) = used.get_mut(c.source)
            {
                *u = true;
            }
        }
    }
    for (i, s) in doc.sources.iter().enumerate() {
        if !used[i] {
            continue;
        }
        let path = match (&s.path, &s.embedded) {
            (_, Some(pcm)) => {
                let bytes = super::pcm::wav_file(
                    pcm,
                    u16::try_from(s.file_channels.max(1)).unwrap_or(u16::MAX),
                    s.sample_rate,
                    s.bits,
                );
                match extracted.iter().find(|(key, e)| *key == s.key && e.bytes == bytes) {
                    Some((_, e)) => e.path.clone(),
                    None => {
                        // 미디어 이름의 확장자(".mov" 같은)는 뺀다.
                        let name = Path::new(&s.name).file_stem().unwrap_or_default().to_string_lossy();
                        let stem = safe_name(&name);
                        let mut name = format!("{stem}.wav");
                        let mut k = 1;
                        while extracted.iter().any(|(_, e)| {
                            e.path
                                .file_name()
                                .is_some_and(|f| f.to_string_lossy().eq_ignore_ascii_case(&name))
                        }) {
                            k += 1;
                            name = format!("{stem} ({k}).wav");
                        }
                        let path = folder.join(name);
                        extracted.push((
                            s.key.clone(),
                            Extracted {
                                path: path.clone(),
                                bytes,
                            },
                        ));
                        path
                    }
                }
            }
            (Some(p), None) => p.clone(),
            (None, None) => {
                warn(
                    warnings,
                    t!("파일도 데이터도 없는 미디어를 가리키는 클립은 빈 곳으로 가져왔습니다."),
                );
                continue;
            }
        };
        let k = match media.iter().position(|m| m.path == path) {
            Some(k) => k,
            None => {
                media.push(Media {
                    name: if s.name.is_empty() {
                        path.file_name().unwrap_or_default().to_string_lossy().into_owned()
                    } else {
                        s.name.clone()
                    },
                    path,
                    kind: MediaKind::Movie,
                    rate,
                    length: Tick(0),
                    picture: None,
                    sound: None,
                });
                media.len() - 1
            }
        };
        let m = &mut media[k];
        m.length = Tick(m.length.0.max(s.length.saturating_add(s.offset)));
        match s.kind {
            CKind::Picture => {
                m.picture = Some((s.width, s.height));
                if let Some(r) = FrameRate::new(s.frame_rate.num(), s.frame_rate.den()) {
                    m.rate = r;
                }
            }
            CKind::Sound => {
                let channels = u16::try_from(s.file_channels.max(1)).unwrap_or(u16::MAX);
                m.sound = Some((s.sample_rate.max(1), channels));
            }
        }
        media_of[i] = Some(k);
    }
    for m in &mut media {
        m.kind = kind_of(&m.path, m.picture.is_some(), m.sound.is_some());
    }
    let mut timeline = Timeline {
        name: comp.name.clone(),
        rate,
        width: comp.width,
        height: comp.height,
        sample_rate: comp.sample_rate,
        media,
        video: Vec::new(),
        audio: Vec::new(),
        markers: Vec::new(),
    };
    for t in &comp.tracks {
        let lane = lane_of(&t.items, doc, &media_of, &mut near, warnings);
        match t.kind {
            CKind::Picture => timeline.video.push(lane),
            CKind::Sound => timeline.audio.push(lane),
        }
    }
    timeline.markers = comp
        .markers
        .iter()
        .map(|m| Mark {
            at: near(m.start),
            len: near(m.duration),
            name: m.name.clone(),
            comment: m.comment.clone(),
            color: label_of(m.color.as_deref().unwrap_or("")),
        })
        .collect();
    link_clips(&mut timeline);
    if inexact {
        warn(
            warnings,
            t!("프레임 경계에 놓이지 않은 시간은 가까운 프레임으로 맞췄습니다."),
        );
    }
    timeline.tidy(warnings);
    Some((timeline, extracted.into_iter().map(|(_, e)| e).collect()))
}

/// 한 트랙의 조각들을 레인으로: 두 클립 사이의 전환은 컷에서 자르고, 빈칸 옆의 전환은 페이드다.
fn lane_of(
    items: &[CItem],
    doc: &Document,
    media_of: &[Option<usize>],
    near: &mut impl FnMut(i64) -> i64,
    warnings: &mut Vec<String>,
) -> Lane {
    // (조각 시작, 조각 끝, 클립)
    let mut segs: Vec<(i64, i64, &CClip)> = Vec::new();
    // (앞 클립, 뒤 클립, 시작, 전환)
    let mut trans: Vec<(Option<usize>, Option<usize>, i64, &CTransition)> = Vec::new();
    let mut cursor = 0i64;
    let mut last_clip: Option<usize> = None;
    let mut open: Option<usize> = None;
    for item in items {
        match item {
            CItem::Filler(l) => {
                cursor = cursor.saturating_add(*l);
                last_clip = None;
                open = None;
            }
            CItem::Clip(c) => {
                let k = segs.len();
                segs.push((cursor, cursor.saturating_add(c.len), c));
                if let Some(t) = open.take() {
                    trans[t].1 = Some(k);
                }
                cursor = cursor.saturating_add(c.len);
                last_clip = Some(k);
            }
            CItem::Transition(t) => {
                let ts = cursor - t.len;
                trans.push((last_clip, None, ts, t));
                open = Some(trans.len() - 1);
                cursor = ts;
                last_clip = None;
            }
        }
    }
    // 클립마다 타임라인 구간(조각에서 전환의 컷까지).
    let mut range: Vec<(i64, i64)> = segs.iter().map(|&(s, e, _)| (s, e)).collect();
    let mut fades = Vec::new();
    for &(a, b, ts, t) in &trans {
        let sound = segs
            .get(a.or(b).unwrap_or(usize::MAX))
            .and_then(|(_, _, c)| doc.sources.get(c.source))
            .is_some_and(|s| s.kind == CKind::Sound);
        let kind = effect_kind(&t.effect, sound, warnings);
        let cut = ts + t.cut;
        match (a, b) {
            (Some(a), Some(b)) => {
                range[a].1 = cut;
                range[b].0 = cut;
                fades.push((Some(a), Some(b), kind, t.len, t.cut));
            }
            (None, Some(b)) => fades.push((None, Some(b), kind, t.len, 0)),
            (Some(a), None) => fades.push((Some(a), None, kind, t.len, t.len)),
            (None, None) => {}
        }
    }
    let mut lane = Lane::default();
    let mut index: Vec<Option<usize>> = vec![None; segs.len()];
    for (k, &(seg_start, _, c)) in segs.iter().enumerate() {
        let Some(m) = media_of.get(c.source).copied().flatten() else {
            continue;
        };
        let source = &doc.sources[c.source];
        let (s, e) = range[k];
        let start = near(s);
        let frames = near(e) - start;
        if frames <= 0 {
            continue;
        }
        let mut gain = c.gain.clone().filter(|_| source.kind == CKind::Sound);
        if let Some(Gain::Varying { points, .. }) = &mut gain {
            for p in points.iter_mut() {
                p.0 -= s - seg_start;
            }
        }
        index[k] = Some(lane.clips.len());
        lane.clips.push(Item {
            media: m,
            name: if c.name.is_empty() {
                source.name.clone()
            } else {
                c.name.clone()
            },
            start,
            frames,
            source_in: Tick(c.start + source.offset + (s - seg_start)),
            speed: 1.0,
            enabled: true,
            link: None,
            channel: source.channel.and_then(|c| u16::try_from(c).ok()),
            gain,
        });
    }
    for (a, b, kind, len, before) in fades {
        let from = a.and_then(|a| index[a]);
        let to = b.and_then(|b| index[b]);
        if from.is_none() && to.is_none() || (a.is_some() && from.is_none()) || (b.is_some() && to.is_none()) {
            continue;
        }
        lane.fades.push(Fade {
            kind,
            from,
            to,
            frames: near(len),
            before: near(before),
        });
    }
    lane
}

/// 같은 미디어를 같은 자리·같은 원본 시각에 놓은 비디오 클립과 오디오 클립을 잇는다.
fn link_clips(timeline: &mut Timeline) {
    let mut next = 0u32;
    let mut keys: HashMap<(usize, i64, i64, i64), u32> = HashMap::new();
    for lane in &timeline.video {
        for c in &lane.clips {
            keys.entry((c.media, c.start, c.frames, c.source_in.0))
                .or_insert_with(|| {
                    next += 1;
                    next
                });
        }
    }
    let mut linked: HashMap<u32, usize> = HashMap::new();
    for lane in &mut timeline.audio {
        for c in &mut lane.clips {
            if let Some(&id) = keys.get(&(c.media, c.start, c.frames, c.source_in.0)) {
                c.link = Some(id);
                *linked.entry(id).or_default() += 1;
            }
        }
    }
    for lane in &mut timeline.video {
        for c in &mut lane.clips {
            let id = keys[&(c.media, c.start, c.frames, c.source_in.0)];
            c.link = linked.contains_key(&id).then_some(id);
        }
    }
}
