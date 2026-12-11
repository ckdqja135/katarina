//! 편집 명령. 규칙은 프리미어·FilmCraft를 따른다.
//!
//! - **대상 트랙**: 삽입·덮어쓰기는 대상인 첫 비디오·오디오 트랙에 놓고, 편집점 추가와
//!   구간 삭제는 대상 트랙에 적용한다.
//! - **동기화 잠금**: 삽입과 리플 편집(리플 삭제, 구간 삭제(간격 닫기), 리플 다듬기)은
//!   동기화 잠금된 트랙을 함께 밀어 트랙끼리 어긋나지 않게 한다. 당기는 자리에 다른
//!   트랙의 클립이 있으면 거부한다.
//! - **연결**: 영상과 그 소리처럼 연결된 클립은 함께 지우고, 옮기고, 다듬는다.
//! - **잠금**: 잠긴 트랙은 어떤 편집으로도 바뀌지 않는다.
//!
//! 모든 명령은 실패하면 시퀀스를 바꾸지 않는다(복사본에서 실행하고 성공하면 바꿔 넣는다).

use std::collections::HashMap;
use std::fmt;

use crate::effects::{Effects, Keyframes};
use crate::model::{AssetId, ClipId, LinkId, MediaInfo, TrackId};
use crate::project::TrackChange;
use crate::speed::Pace;
use crate::time::{SeqFrame, Tick};
use crate::timeline::{Clip, Ids, LinkMap, Sequence, TrackKind};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditError {
    /// 시퀀스가 없다.
    NoSequence,
    /// 그 위치에 나눌 클립이 없다.
    NoClipAt(SeqFrame),
    /// 클립의 시작·끝 경계라서 나눌 수 없다.
    AtClipBoundary(SeqFrame),
    ClipNotFound(ClipId),
    UnknownAsset(AssetId),
    /// 고른 클립이 없다.
    NothingSelected,
    /// 대상 트랙이 없다(모두 잠겼거나 대상이 꺼져 있다).
    NoTargetTrack,
    /// 소스를 놓을 트랙이 없다(패치가 꺼져 있거나 패치한 트랙이 잠겨 있다).
    NoSourcePatch,
    /// 트랙이 잠겨 있다.
    TrackLocked(TrackId),
    /// 당기는 자리에 다른 트랙의 클립이 있다.
    Blocked(TrackId),
    /// 다듬거나 옮긴 결과가 이웃 클립과 겹친다.
    Overlap(ClipId),
    /// 소스 범위를 벗어난다.
    OutOfSource(ClipId),
    /// 클립이 1프레임보다 짧아진다.
    TooShort(ClipId),
    /// 시퀀스 앞(0 이전)으로 나간다.
    BeforeStart,
    /// 길이가 0이거나 거꾸로 된 구간.
    EmptyRange,
    /// 트랙 밖으로 옮긴다.
    NoSuchTrack,
    /// 원본 밖의 구간을 놓으려 한다.
    SourceRange(AssetId),
    /// 붙여 넣을 클립이 없다.
    EmptyClipboard,
    /// 그 자리에 마커가 없다(고칠 마커가 목록에 없다).
    NoMarker,
    /// 시퀀스로 자동화: 시퀀스에 번호 없는 마커(이름 없는 주석 마커)가 없다.
    NoUnnumberedMarkers,
    /// 클립 수정 ▸ 타임코드: `시:분:초:프레임`으로 읽을 수 없거나 파일이 아닌 항목이다.
    BadTimecode,
    /// 마커 값이 한도를 벗어났다(글 길이, 주소, 시간, 길이, 원본 밖).
    BadMarker,
    /// 닫을 빈 구간이 없다.
    NoGap,
    /// 추가하거나 지울 트랙이 없다(종류마다 한 트랙은 남는다).
    NoTracks,
    /// 재생 헤드 가까이(고른 클립 끝)에 전환을 놓을 편집점이 없다.
    NoEditPoint,
    /// 그런 전환이 없다.
    NoTransition,
    /// 그 자리에 이미 자막이 있다.
    CaptionHere,
    /// 자막이 같은 트랙의 다른 자막과 겹친다.
    CaptionOverlap,
    /// 자막이 1프레임보다 짧아진다.
    TooShortCaption,
    /// 그런 자막이 없다.
    NoCaption,
    /// 자막 파일에 자막이 없다.
    NoCaptions,
    /// 바꿀 것이 없다(이미 그 값이다).
    Unchanged,
    /// 시계(애니메이션)가 꺼진 속성이라 키프레임을 넣을 수 없다.
    NotAnimated,
    /// 그 자리에 키프레임이 없다.
    NoKeyframe,
    /// 키프레임이 클립에 보이는 구간 밖으로 나간다.
    KeyframeOutsideClip,
    /// 복사한 키프레임을 붙일 속성이 고른 클립에 없다.
    NoKeyframeTarget,
    /// 시간 다시 매기기는 속도/지속 시간을 바꾸지 않은 영상 클립에만 쓴다.
    NotRemappable,
    /// 시간 다시 매기기를 쓰는 클립은 속도/지속 시간을 바꿀 수 없다.
    Remapped,
    /// 멀티 카메라 클립이 없다(고른 것에도, 재생 헤드에도).
    NotMulticam,
    /// 멀티 카메라 소스 시퀀스에 그 카메라가 없다.
    NoSuchCamera,
    /// 멀티 카메라 소스 시퀀스는 영상이 있는 파일 원본으로 만든다.
    NoCameraClips,
    /// 클립 병합은 영상 클립 하나까지와 소리 클립 1–[`crate::multicam::MAX_MERGED_AUDIO`]개(모두 둘 이상)로 한다.
    NotMergeable,
    /// 속도를 바꾸었거나 프레임 레이트가 다른 멀티 카메라 클립은 펼칠 수 없다.
    NotFlattenable,
    /// 동기화할 기준점(타임코드, 클립 마커, 소리)을 찾지 못한 클립이 있다.
    NoSyncPoint,
    /// 동기화는 서로 다른 클립 둘 이상을 고른다.
    NothingToSync,
    /// 합성 항목의 크기(1–16384)나 길이(10시간까지)가 맞지 않는다.
    BadSyntheticItem,
    /// 속도는 0.01%–10000%, 길이는 한 프레임 이상이어야 한다.
    BadSpeed,
    /// 재생 헤드가 영상 클립 위에 있지 않다.
    NoVideoClipAt,
    /// 프레임 크기는 16–8192의 짝수여야 한다.
    BadFrameSize,
    /// 오디오 샘플 레이트는 8–192kHz여야 한다.
    BadSampleRate,
    /// 시퀀스를 자기 자신 안에(다른 시퀀스를 거쳐서라도) 넣을 수 없다.
    NestsItself,
    /// 효과를 놓을 클립이 없다(비디오 효과는 영상 클립에, 오디오 효과는 소리 클립에 놓는다).
    NoClipForEffect,
    /// 그런 효과가 없다.
    NoEffect,
    /// 그래픽 클립이나 그 레이어가 아니다.
    NoGraphic,
    /// 인트로와 아웃트로를 더하면 그래픽보다 길다.
    IntroOutroTooLong,
    /// 글꼴 이름이 비어 있다.
    EmptyFontName,
    /// 재생 헤드가 고른 클립의 시작이나 그 앞에 있다(앞 프레임 리플 삭제).
    PlayheadBeforeClip,
    /// 바꿀 클립에 맞는 영상이나 소리가 새 원본에 없다(클립으로 바꾸기).
    NoReplacementMedia,
    /// 소스 모니터의 재생 헤드 앞에 프레임을 맞출 만큼의 원본이 없다(클립으로 바꾸기, 프레임 일치).
    NotEnoughMedia,
    /// 원본이 클립보다 짧아 프레임 고정을 풀 수 없다.
    MediaTooShort,
    /// 하위 클립: 동영상·소리 파일 항목이 아니거나(만들기), 하위 클립이 아니다(편집).
    BadSubclip,
    /// 재생 헤드까지 트림: 고른 클립이나 대상 트랙의 재생 헤드 아래에 클립이 없다.
    NoClipAtPlayhead,
    /// 고른 트랙의 그 자리에 클립이 있다.
    TrackOccupied,
    /// 이미 소스 그래픽이다.
    AlreadySourceGraphic,
    /// 그런 마스크나 꼭짓점이 없다.
    NoMask,
    /// 마스크는 꼭짓점이 셋 이상이어야 한다.
    MaskVertices,
    /// 고른 오디오 클립에 잴 수 있는 소리가 없다(정규화).
    NoAudio,
    /// 이름이 비어 있다.
    EmptyName,
    /// 검색 빈에 찾을 글자가 없다.
    EmptySearch,
    /// 빈을 자기 자신이나 그 안의 빈으로 옮길 수 없다.
    BinInsideItself,
    /// 채널 맵의 클립마다 원본 채널(0부터 `channels` − 1)이 하나 이상 있어야 한다.
    BadChannels {
        channels: u16,
    },
    /// 오디오 유형이 없는 클립이다(기본 사운드에서 먼저 유형을 지정한다).
    NoAudioType,
    /// 그런 사전 설정이 없다(EQ·잔향 사전 설정).
    UnknownPreset,
    /// 라우드니스를 맞출 클립(오디오 유형이 있고 소리가 들리는 클립)이 없다.
    NothingToMatch,
    /// 더킹할 클립(음악·앰비언스)이 없다.
    NotDucked,
    /// 리믹스한 클립이 트랙의 다음 클립과 겹친다.
    NoRoomToRemix,
    /// 리믹스하지 않은 클립이다.
    NotRemixed,
}

/// 복사한 클립: (트랙 종류, 그 종류 안의 트랙 순번, 클립). 시작은 복사한 클립 중 가장 이른
/// 시작에서 잰다(FilmCraft와 같다).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Clipboard {
    pub clips: Vec<(TrackKind, usize, Clip)>,
    /// 함께 복사한 시퀀스 마커(마커 ▸ 복사/붙여넣기 시 시퀀스 마커 포함). 시작은 클립처럼 잰다.
    pub markers: Vec<crate::marker::Marker>,
}

impl Clipboard {
    pub fn is_empty(&self) -> bool {
        self.clips.is_empty()
    }
}

impl fmt::Display for EditError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for EditError {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    In,
    Out,
}

/// 소스에서 읽을 수 있는 구간(시작, 끝)을 알려 준다. 다듬기와 밀어넣기가 소스 밖을 읽지 않게 한다(경계로 제한한
/// 하위 클립은 그 구간, 아니면 파일 전체).
pub type SourceLength<'a> = &'a dyn Fn(AssetId) -> Option<(Tick, Tick)>;

/// 놓을 소스 구간.
#[derive(Clone, Copy, Debug)]
pub struct SourceRange<'a> {
    pub asset: AssetId,
    pub info: &'a MediaInfo,
    pub source_in: Tick,
    /// 시퀀스 프레임 단위 길이.
    pub frames: i64,
    /// 원본의 채널 맵(클립 수정 ▸ 오디오 채널): 오디오 클립마다 재생할 원본 채널. 첫 클립은 소리를 놓는 트랙에,
    /// 나머지는 그 아래 트랙들에 연결해 놓는다. 비면 기본 클립 하나다.
    pub channels: &'a [Vec<u16>],
}

/// 리플 편집으로 사라진 시퀀스 구간 `[start, start + len)`. 재생 헤드를 옮길 때 쓴다.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Removed {
    pub start: SeqFrame,
    pub len: i64,
}

impl Sequence {
    /// 복사본에서 편집을 실행하고, 성공했을 때만 바꿔 넣는다.
    pub(crate) fn transaction<T>(
        &mut self,
        edit: impl FnOnce(&mut Sequence) -> Result<T, EditError>,
    ) -> Result<T, EditError> {
        let mut draft = self.clone();
        let out = edit(&mut draft)?;
        *self = draft;
        Ok(out)
    }

    pub(crate) fn track_of(&self, clip: ClipId) -> Result<TrackId, EditError> {
        self.clip(clip).map(|(t, _)| t.id).ok_or(EditError::ClipNotFound(clip))
    }

    pub(crate) fn clip_copy(&self, clip: ClipId) -> Result<Clip, EditError> {
        self.clip(clip)
            .map(|(_, c)| c.clone())
            .ok_or(EditError::ClipNotFound(clip))
    }

    pub(crate) fn unlocked(&self, track: TrackId) -> Result<(), EditError> {
        match self.track(track) {
            Some(t) if t.locked => Err(EditError::TrackLocked(track)),
            Some(_) => Ok(()),
            None => Err(EditError::NoSuchTrack),
        }
    }

    /// 고른 클립과 그 연결 클립(중복 없이). 모르는 클립이 있으면 거부한다.
    pub fn with_links(&self, clips: &[ClipId]) -> Result<Vec<ClipId>, EditError> {
        let mut out = Vec::new();
        for &id in clips {
            self.clip(id).ok_or(EditError::ClipNotFound(id))?;
            for linked in self.linked(id) {
                if !out.contains(&linked) {
                    out.push(linked);
                }
            }
        }
        if out.is_empty() {
            return Err(EditError::NothingSelected);
        }
        Ok(out)
    }

    /// 소스가 패치된 비디오·오디오 트랙(잠기지 않은 것).
    pub fn patched_tracks(&self) -> (Option<TrackId>, Option<TrackId>) {
        let first = |kind: TrackKind| {
            self.tracks()
                .find(|t| t.kind == kind && t.patched && !t.locked)
                .map(|t| t.id)
        };
        (first(TrackKind::Video), first(TrackKind::Audio))
    }

    /// 트랙 대상이나 소스 패치를 바꾼다. 패치는 종류마다 하나만 켜진다.
    pub(crate) fn retarget(&mut self, track: TrackId, change: TrackChange) -> Result<(), EditError> {
        let kind = self.track(track).ok_or(EditError::NoSuchTrack)?.kind;
        match change {
            TrackChange::Target(on) => self.track_mut(track).expect("found above").targeted = on,
            TrackChange::Patch(on) => {
                for t in self.tracks_mut().filter(|t| t.kind == kind) {
                    if t.id == track {
                        t.patched = on;
                    } else if on {
                        t.patched = false;
                    }
                }
            }
            _ => unreachable!("only targeting changes"),
        }
        Ok(())
    }

    /// 리플 편집 때 함께 밀리는 트랙: 동기화 잠금되고 잠기지 않은 트랙과 `own`.
    pub(crate) fn ripple_tracks(&self, own: &[TrackId]) -> Vec<TrackId> {
        self.tracks()
            .filter(|t| !t.locked && (t.sync_lock || own.contains(&t.id)))
            .map(|t| t.id)
            .collect()
    }

    /// 편집점 추가: 대상 트랙(`all`이면 모든 트랙)에서 `at`을 품은 클립을 모두 나눈다.
    /// 나눈 오른쪽 조각들을 돌려준다.
    pub fn add_edit(&mut self, at: SeqFrame, all: bool, ids: &mut Ids) -> Result<Vec<ClipId>, EditError> {
        let rate = self.frame_rate();
        let targets: Vec<TrackId> = self
            .tracks()
            .filter(|t| (all || t.targeted) && !t.locked)
            .map(|t| t.id)
            .collect();
        if targets.is_empty() {
            return Err(EditError::NoTargetTrack);
        }
        let mut links = LinkMap::default();
        let mut made = Vec::new();
        for id in &targets {
            let track = self.track_mut(*id).expect("listed above");
            made.extend(track.split(at, rate, ids, &mut links));
        }
        if made.is_empty() {
            let boundary = targets
                .iter()
                .filter_map(|id| self.track(*id))
                .any(|t| t.clips().iter().any(|c| c.start == at || c.end() == at));
            return Err(if boundary {
                EditError::AtClipBoundary(at)
            } else {
                EditError::NoClipAt(at)
            });
        }
        Ok(made)
    }

    /// 자르기 도구: 클립과 연결 클립을 `at`에서 나눈다.
    pub fn razor(&mut self, clip: ClipId, at: SeqFrame, ids: &mut Ids) -> Result<Vec<ClipId>, EditError> {
        let target = self.clip_copy(clip)?;
        if !(target.start < at && at < target.end()) {
            return Err(EditError::AtClipBoundary(at));
        }
        self.unlocked(self.track_of(clip)?)?;
        let rate = self.frame_rate();
        let group = self.linked(clip);
        let mut links = LinkMap::default();
        let mut made = Vec::new();
        for id in group {
            let track = self.track_of(id)?;
            let track = self.track_mut(track).expect("found above");
            if track.locked || !track.clip(id).is_some_and(|c| c.start < at && at < c.end()) {
                continue;
            }
            made.extend(track.split(at, rate, ids, &mut links));
        }
        Ok(made)
    }

    /// 지우기: 클립과 연결 클립을 지우고 간격을 남긴다.
    pub fn clear(&mut self, clips: &[ClipId]) -> Result<(), EditError> {
        let group = self.with_links(clips)?;
        self.transaction(|seq| {
            for id in group {
                let track = seq.track_of(id)?;
                seq.unlocked(track)?;
                seq.track_mut(track).expect("found").remove(id);
            }
            Ok(())
        })
    }

    /// 클립 ▸ 클립으로 바꾸기(FilmCraft `crates/engine/src/clip_ops/replace.rs`): 고른 클립과 연결 클립의 원본을
    /// `item`으로 바꾼다. 길이, 자리, 효과, 속도는 그대로다. 영상 클립은 `item`에 영상이 있을 때만, 소리 클립은
    /// 소리가 있을 때만 바꾼다(그래픽 클립은 두다). 새 원본에서 `source_in`부터 읽고, `matched`(원본 시각,
    /// 시퀀스 프레임)가 있으면 그 시퀀스 프레임에 그 원본 시각이 보이게 맞춘다(프레임 일치). 프레임 고정과 멀티
    /// 카메라 설정은 지우고, 이름과 레이블은 새 원본의 것을 따른다. 바꾼 클립들을 돌려준다.
    pub fn replace_with_clip(
        &mut self,
        clips: &[ClipId],
        item: &crate::model::MediaAsset,
        source_in: Tick,
        matched: Option<(Tick, SeqFrame)>,
    ) -> Result<Vec<ClipId>, EditError> {
        let targets = self.with_links(clips)?;
        let rate = self.frame_rate();
        let channels = item.channel_map.as_ref().and_then(|m| m.clips.first().cloned());
        self.transaction(|seq| {
            let mut replaced = Vec::new();
            for id in targets {
                let track = seq.track_of(id)?;
                let kind = seq.track(track).expect("found").kind;
                let has = match kind {
                    TrackKind::Video => item.info.video.is_some(),
                    TrackKind::Audio => item.info.audio.is_some(),
                };
                let clip = seq.track(track).expect("found").clip(id).expect("found");
                if !has || clip.graphic.is_some() {
                    continue;
                }
                seq.unlocked(track)?;
                let start = match matched {
                    Some((source, at)) => Tick(source.0 - (clip.source_at(at, rate).0 - clip.source_in.0)),
                    None => source_in,
                };
                if start.0 < 0 {
                    return Err(EditError::NotEnoughMedia);
                }
                let clip = seq.track_mut(track).expect("found").clip_mut(id).expect("found");
                clip.asset = item.id;
                clip.source_in = start;
                clip.name = None;
                clip.label = None;
                clip.pace.hold = None;
                clip.multicam = None;
                if kind == TrackKind::Audio {
                    clip.channels = channels.clone().unwrap_or_default();
                }
                replaced.push(id);
            }
            if replaced.is_empty() {
                return Err(EditError::NoReplacementMedia);
            }
            seq.settle_transitions();
            Ok(replaced)
        })
    }

    /// 앞 프레임 리플 삭제(FilmCraft `edit.rippleDeleteHead`): 고른 클립과 연결 클립의 시작부터 재생 헤드 `at`까지를
    /// 지우고 뒤를 당긴다. 연결 묶음마다 한 번에 다듬고(묶음에서 가장 이른 시작부터), 재생 헤드가 묶음의 모든 클립의
    /// 끝을 지나면 묶음을 통째로 리플 삭제한다. 닫은 구간들을 돌려준다.
    pub fn ripple_delete_head(
        &mut self,
        clips: &[ClipId],
        at: SeqFrame,
        sources: SourceLength<'_>,
    ) -> Result<Vec<Removed>, EditError> {
        let all = self.with_links(clips)?;
        if all.is_empty() {
            return Err(EditError::NothingSelected);
        }
        let mut groups: Vec<Vec<ClipId>> = Vec::new();
        for id in &all {
            let (_, clip) = self.clip(*id).expect("listed");
            if at <= clip.start {
                return Err(EditError::PlayheadBeforeClip);
            }
            if !groups.iter().any(|g| g.contains(id)) {
                groups.push(self.linked(*id));
            }
        }
        // (시작, 지울 길이, 통째로인지, 묶음): 뒤쪽 묶음부터 지워야 앞쪽 위치가 그대로다.
        let mut spans: Vec<(SeqFrame, i64, bool, Vec<ClipId>)> = groups
            .into_iter()
            .map(|group| {
                let clips: Vec<&Clip> = group.iter().filter_map(|id| self.clip(*id).map(|(_, c)| c)).collect();
                let start = clips.iter().map(|c| c.start).min().expect("group is not empty");
                let whole = clips.iter().all(|c| c.end() <= at);
                (start, at.0 - start.0, whole, group)
            })
            .collect();
        spans.sort_by_key(|(start, ..)| std::cmp::Reverse(*start));
        self.transaction(|seq| {
            let mut removed = Vec::new();
            for (start, head, whole, group) in spans {
                if whole {
                    removed.extend(seq.ripple_delete(&group)?);
                } else {
                    seq.trim(group[0], Edge::In, head, true, true, sources)?;
                    removed.push(Removed { start, len: head });
                }
            }
            Ok(removed)
        })
    }

    /// 리플 삭제: 클립과 연결 클립을 지우고 뒤를 당긴다. 연결 묶음마다 그 묶음이 차지한
    /// 구간을 닫는다. 동기화 잠금된 다른 트랙의 그 구간에 클립이 있으면 거부한다.
    pub fn ripple_delete(&mut self, clips: &[ClipId]) -> Result<Vec<Removed>, EditError> {
        let all = self.with_links(clips)?;
        // 연결 묶음별로 나눈다(뒤쪽 묶음부터 지워야 앞쪽 위치가 그대로다).
        let mut groups: Vec<Vec<ClipId>> = Vec::new();
        for id in &all {
            if groups.iter().any(|g| g.contains(id)) {
                continue;
            }
            groups.push(self.linked(*id));
        }
        self.transaction(|seq| {
            let mut spans: Vec<(SeqFrame, SeqFrame, Vec<ClipId>)> = groups
                .into_iter()
                .map(|group| {
                    let clips: Vec<Clip> = group
                        .iter()
                        .filter_map(|id| seq.clip(*id).map(|(_, c)| c.clone()))
                        .collect();
                    let start = clips.iter().map(|c| c.start).min().expect("group is not empty");
                    let end = clips.iter().map(|c| c.end()).max().expect("group is not empty");
                    (start, end, group)
                })
                .collect();
            spans.sort_by_key(|(start, _, _)| std::cmp::Reverse(*start));
            let mut removed = Vec::new();
            for (start, end, group) in spans {
                let mut own = Vec::new();
                for id in &group {
                    let track = seq.track_of(*id)?;
                    seq.unlocked(track)?;
                    seq.track_mut(track).expect("found").remove(*id);
                    own.push(track);
                }
                let len = end.0 - start.0;
                for track in seq.ripple_tracks(&own) {
                    let t = seq.track(track).expect("listed");
                    if !t.is_free(start, end, &[]) {
                        return Err(EditError::Blocked(track));
                    }
                    seq.track_mut(track).expect("listed").shift(end, -len);
                }
                seq.captions_remove(start, end);
                removed.push(Removed { start, len });
            }
            Ok(removed)
        })
    }

    /// `track`에서 `at`을 품은 빈 구간 `[시작, 끝)`과, 그것을 닫을 수 없는 까닭(잠긴 트랙, 빈
    /// 구간이 아님, 동기화 잠금된 다른 트랙의 그 구간에 클립이 있음). 바꾸는 것은 없다.
    pub fn closable_gap(&self, track: TrackId, at: SeqFrame) -> Result<(SeqFrame, SeqFrame), EditError> {
        self.unlocked(track)?;
        let own = self.track(track).expect("checked above");
        let (start, end) = own
            .gaps()
            .into_iter()
            .find(|&(s, e)| s <= at && at < e)
            .ok_or(EditError::NoGap)?;
        if let Some(t) = self
            .tracks()
            .find(|t| t.id != track && !t.locked && t.sync_lock && !t.is_free(start, end, &[]))
        {
            return Err(EditError::Blocked(t.id));
        }
        Ok((start, end))
    }

    /// 간격 닫기(빈 구간에 리플 삭제): `track`에서 `at`을 품은 빈 구간을 닫는다. 그 트랙과
    /// 동기화 잠금된 트랙의 뒤쪽이 당겨진다.
    pub fn close_gap(&mut self, track: TrackId, at: SeqFrame) -> Result<Removed, EditError> {
        let (start, end) = self.closable_gap(track, at)?;
        let len = end.0 - start.0;
        for id in self.ripple_tracks(&[track]) {
            self.track_mut(id).expect("listed").shift(end, -len);
        }
        self.captions_remove(start, end);
        Ok(Removed { start, len })
    }

    /// 빈 구간 제거: `[start, end)` 안에서 어느 트랙에도 클립이 없는 구간을 모두 닫는다.
    /// 그 뒤에 클립이 있는 트랙이 잠겨 있으면 거부한다(그 트랙만 남고 나머지가 움직이므로).
    pub fn close_gaps(&mut self, start: SeqFrame, end: SeqFrame) -> Result<Vec<Removed>, EditError> {
        let gaps = self.gaps(start, end);
        let &(_, first_end) = gaps.first().ok_or(EditError::NoGap)?;
        if let Some(t) = self
            .tracks()
            .find(|t| t.locked && t.clips().iter().any(|c| c.start >= first_end))
        {
            return Err(EditError::TrackLocked(t.id));
        }
        let mut removed = Vec::new();
        for &(s, e) in gaps.iter().rev() {
            let len = e.0 - s.0;
            for track in self.tracks_mut() {
                track.shift(e, -len);
            }
            self.captions_remove(s, e);
            removed.push(Removed { start: s, len });
        }
        Ok(removed)
    }

    /// 트랙과 그 클립을 지운다. 종류마다 한 트랙은 남긴다: 모두 고르면 첫 트랙(V1, A1)이 남는다
    /// (FilmCraft와 같다). 소스가 패치된 트랙을 지우면 남은 첫 트랙에 패치한다. 지운 트랙 수를
    /// 돌려준다.
    pub fn delete_tracks(&mut self, tracks: &[TrackId]) -> Result<usize, EditError> {
        if tracks.iter().any(|id| self.track(*id).is_none()) {
            return Err(EditError::NoSuchTrack);
        }
        let mut deleted = 0;
        for kind in [TrackKind::Video, TrackKind::Audio] {
            let list = self.tracks_of_mut(kind);
            let mut doomed: Vec<TrackId> = list.iter().map(|t| t.id).filter(|id| tracks.contains(id)).collect();
            if doomed.len() == list.len() {
                let first = list[0].id;
                doomed.retain(|id| *id != first);
            }
            let unpatched = list.iter().any(|t| t.patched && doomed.contains(&t.id));
            list.retain(|t| !doomed.contains(&t.id));
            if unpatched {
                list[0].patched = true;
            }
            crate::timeline::renumber(list);
            deleted += doomed.len();
        }
        if deleted == 0 {
            return Err(EditError::NoTracks);
        }
        Ok(deleted)
    }

    /// 채널 맵의 오디오 클립이 여럿이면 그 수만큼 오디오 트랙이 있게 한다: 소리를 놓는 트랙부터 아래로 모자란 만큼
    /// 맨 아래에 새 트랙을 더한다(FilmCraft `ensure_audio_tracks`). 새 트랙은 놓는 트랙의 채널 형식·볼륨·팬을
    /// 따른다.
    fn ensure_audio_tracks(&mut self, source: &SourceRange<'_>, audio: Option<TrackId>, ids: &mut Ids) {
        let Some(track) = audio.filter(|_| source.info.audio.is_some() && source.channels.len() > 1) else {
            return;
        };
        let Some(first) = self.audio.iter().position(|t| t.id == track) else {
            return;
        };
        let need = first + source.channels.len();
        if need > self.audio.len() {
            let template = self.audio[first].clone();
            for id in self.insert_tracks(TrackKind::Audio, need - self.audio.len(), usize::MAX, ids) {
                self.track_mut(id).expect("just made").copy_strip(&template);
            }
        }
    }

    /// 소스 구간을 `tracks`(비디오, 오디오)에 놓을 클립들. 영상은 비디오 트랙에, 소리는 오디오
    /// 트랙에 놓고, 둘 다 놓으면 연결한다. 트랙이 없는 쪽은 놓지 않는다(FilmCraft와 같다). 채널 맵에 오디오
    /// 클립이 여럿이면 나머지는 소리를 놓는 트랙 아래 트랙들에 놓고 모두 연결한다.
    pub(crate) fn new_clips(
        &self,
        source: &SourceRange<'_>,
        at: SeqFrame,
        tracks: (Option<TrackId>, Option<TrackId>),
        ids: &mut Ids,
    ) -> Result<Vec<(TrackId, Clip)>, EditError> {
        if source.frames <= 0 {
            return Err(EditError::EmptyRange);
        }
        if at.0 < 0 {
            return Err(EditError::BeforeStart);
        }
        let video = tracks.0.filter(|_| source.info.video.is_some());
        let audio = tracks.1.filter(|_| source.info.audio.is_some());
        if video.is_none() && audio.is_none() {
            return Err(EditError::NoSourcePatch);
        }
        for (track, kind) in [(video, TrackKind::Video), (audio, TrackKind::Audio)] {
            if let Some(track) = track {
                if self.track(track).is_none_or(|t| t.kind != kind) {
                    return Err(EditError::NoSuchTrack);
                }
                self.unlocked(track)?;
            }
        }
        // 오디오 클립마다 (트랙, 재생할 채널): 첫 클립은 맵의 첫 항목, 나머지는 아래 트랙들(없는 트랙은 건너뛴다).
        let mut sounds: Vec<(TrackId, Vec<u16>)> = Vec::new();
        if let Some(track) = audio {
            sounds.push((track, source.channels.first().cloned().unwrap_or_default()));
            let first = self.audio.iter().position(|t| t.id == track).unwrap_or(0);
            for (k, channels) in source.channels.iter().enumerate().skip(1) {
                if let Some(t) = self.audio.get(first + k) {
                    self.unlocked(t.id)?;
                    sounds.push((t.id, channels.clone()));
                }
            }
        }
        let link = (usize::from(video.is_some()) + sounds.len() > 1).then(|| LinkId(ids.fresh()));
        let mut make = |track: TrackId, channels: Vec<u16>| {
            (
                track,
                Clip {
                    id: ClipId(ids.fresh()),
                    asset: source.asset,
                    start: at,
                    frames: source.frames,
                    source_in: source.source_in,
                    link,
                    disabled: false,
                    effects: Effects::default(),
                    keyframes: Keyframes::default(),
                    pace: Pace::default(),
                    remap: None,
                    multicam: None,
                    fx: Vec::new(),
                    graphic: None,
                    masks: Vec::new(),
                    name: None,
                    channels,
                    essential: None,
                    label: None,
                    group: None,
                    remix: None,
                },
            )
        };
        let mut made: Vec<(TrackId, Clip)> = video.into_iter().map(|t| make(t, Vec::new())).collect();
        made.extend(sounds.into_iter().map(|(t, c)| make(t, c)));
        Ok(made)
    }

    /// 삽입: 패치된 트랙의 `at`에 소스 구간을 넣고, 그 트랙과 동기화 잠금된 트랙의 뒤쪽을 그
    /// 길이만큼 민다. 놓은 클립들을 돌려준다.
    pub fn insert(&mut self, source: &SourceRange<'_>, at: SeqFrame, ids: &mut Ids) -> Result<Vec<ClipId>, EditError> {
        self.place(source, at, self.patched_tracks(), true, false, ids)
    }

    /// 덮어쓰기: 패치된 트랙의 `[at, at + 길이)`를 소스 구간으로 바꾼다. 다른 트랙은 그대로다.
    pub fn overwrite(
        &mut self,
        source: &SourceRange<'_>,
        at: SeqFrame,
        ids: &mut Ids,
    ) -> Result<Vec<ClipId>, EditError> {
        self.place(source, at, self.patched_tracks(), false, false, ids)
    }

    /// 소스 구간을 `tracks`(비디오, 오디오)의 `at`에 놓는다. `insert`면 그 트랙과 동기화 잠금된
    /// 트랙의 뒤쪽을 그 길이만큼 밀고, 아니면 그 자리를 덮어쓴다. `crossfade`면 덮어쓸 때 앞뒤
    /// 클립과 겹친 만큼 전환이 생긴다(타임라인으로 끌어 놓기). 놓은 클립들을 돌려준다.
    #[allow(clippy::too_many_arguments)]
    pub fn place(
        &mut self,
        source: &SourceRange<'_>,
        at: SeqFrame,
        tracks: (Option<TrackId>, Option<TrackId>),
        insert: bool,
        crossfade: bool,
        ids: &mut Ids,
    ) -> Result<Vec<ClipId>, EditError> {
        self.ensure_audio_tracks(source, tracks.1, ids);
        let placed = self.new_clips(source, at, tracks, ids)?;
        self.put_placed(placed, insert, crossfade, ids)
    }

    /// 분할 표시로 삽입·덮어쓰기(J·L 컷, FilmCraft `edit_at_source`): 영상은 `source`를 `at`에, 소리는
    /// 같은 원본의 `audio`(시작, 길이, 놓을 자리)로 패치된 트랙에 놓는다. 삽입은 놓은 구간 전체만큼 민다.
    /// 놓은 클립들과 그 구간을 돌려준다.
    pub fn place_split(
        &mut self,
        source: &SourceRange<'_>,
        at: SeqFrame,
        audio: (Tick, i64, SeqFrame),
        insert: bool,
        ids: &mut Ids,
    ) -> Result<(Vec<ClipId>, (SeqFrame, SeqFrame)), EditError> {
        let tracks = self.patched_tracks();
        self.ensure_audio_tracks(source, tracks.1, ids);
        let mut placed = self.new_clips(source, at, tracks, ids)?;
        let (audio_in, audio_frames, audio_at) = audio;
        for (track, clip) in &mut placed {
            if self.track(*track).is_some_and(|t| t.kind == TrackKind::Audio) {
                (clip.source_in, clip.frames, clip.start) = (audio_in, audio_frames.max(1), audio_at);
            }
        }
        if placed.iter().any(|(_, c)| c.start.0 < 0) {
            return Err(EditError::BeforeStart);
        }
        let start = placed.iter().map(|(_, c)| c.start).min().unwrap_or(at);
        let end = placed.iter().map(|(_, c)| c.end()).max().unwrap_or(at);
        Ok((self.put_placed(placed, insert, false, ids)?, (start, end)))
    }

    /// 만든 클립들을 놓는다: `insert`면 놓는 구간 전체(가장 이른 시작부터 가장 늦은 끝까지)만큼 그 트랙과
    /// 동기화 잠금된 트랙을 밀고, 아니면 클립마다 그 자리를 덮어쓴다.
    fn put_placed(
        &mut self,
        placed: Vec<(TrackId, Clip)>,
        insert: bool,
        crossfade: bool,
        ids: &mut Ids,
    ) -> Result<Vec<ClipId>, EditError> {
        let overlaps: Vec<_> = placed
            .iter()
            .map(|(track, clip)| {
                if crossfade && !insert {
                    self.overlap(*track, clip.start, clip.end())
                } else {
                    Default::default()
                }
            })
            .collect();
        let rate = self.frame_rate();
        let mut links = LinkMap::default();
        if insert {
            let at = placed.iter().map(|(_, c)| c.start).min().unwrap_or_default();
            let frames = placed.iter().map(|(_, c)| c.end().0).max().unwrap_or(at.0) - at.0;
            let own: Vec<TrackId> = placed.iter().map(|(t, _)| *t).collect();
            for track in self.ripple_tracks(&own) {
                let t = self.track_mut(track).expect("listed");
                t.split(at, rate, ids, &mut links);
                t.shift(at, frames);
            }
            self.captions_insert(at, frames);
        } else {
            for (track, clip) in &placed {
                self.track_mut(*track)
                    .expect("target")
                    .clear(clip.start, clip.end(), rate, ids, &mut links);
            }
        }
        let made = placed.iter().map(|(_, c)| c.id).collect();
        for ((track, clip), overlap) in placed.into_iter().zip(overlaps) {
            let id = clip.id;
            self.track_mut(track).expect("target").place(clip);
            self.crossfade_overlap(track, id, overlap, ids);
        }
        Ok(made)
    }

    /// 대상 트랙(잠기지 않은 것).
    pub(crate) fn targeted_tracks(&self) -> Vec<TrackId> {
        self.tracks()
            .filter(|t| t.targeted && !t.locked)
            .map(|t| t.id)
            .collect()
    }

    /// 구간 삭제(간격 유지): 대상 트랙의 `[start, end)`를 지운다.
    pub fn lift(&mut self, start: SeqFrame, end: SeqFrame, ids: &mut Ids) -> Result<(), EditError> {
        self.lift_on(&self.targeted_tracks(), start, end, ids)
    }

    /// 구간 삭제(간격 유지): `targets` 트랙의 `[start, end)`를 지운다.
    pub(crate) fn lift_on(
        &mut self,
        targets: &[TrackId],
        start: SeqFrame,
        end: SeqFrame,
        ids: &mut Ids,
    ) -> Result<(), EditError> {
        if start >= end {
            return Err(EditError::EmptyRange);
        }
        let rate = self.frame_rate();
        if targets.is_empty() {
            return Err(EditError::NoTargetTrack);
        }
        let mut links = LinkMap::default();
        for &track in targets {
            self.track_mut(track)
                .expect("listed")
                .clear(start, end, rate, ids, &mut links);
        }
        Ok(())
    }

    /// 구간 삭제(간격 닫기): 대상 트랙과 동기화 잠금된 트랙에서 `[start, end)`를 지우고 뒤를 당긴다.
    pub fn extract(&mut self, start: SeqFrame, end: SeqFrame, ids: &mut Ids) -> Result<Removed, EditError> {
        self.extract_on(&self.targeted_tracks(), start, end, ids)
    }

    /// 구간 삭제(간격 닫기): `targets` 트랙과 동기화 잠금된 트랙에서 `[start, end)`를 지우고 뒤를 당긴다.
    pub(crate) fn extract_on(
        &mut self,
        targets: &[TrackId],
        start: SeqFrame,
        end: SeqFrame,
        ids: &mut Ids,
    ) -> Result<Removed, EditError> {
        if start >= end {
            return Err(EditError::EmptyRange);
        }
        let rate = self.frame_rate();
        if targets.is_empty() {
            return Err(EditError::NoTargetTrack);
        }
        let mut links = LinkMap::default();
        let len = end.0 - start.0;
        for track in self.ripple_tracks(targets) {
            let t = self.track_mut(track).expect("listed");
            t.clear(start, end, rate, ids, &mut links);
            t.shift(end, -len);
        }
        self.captions_remove(start, end);
        Ok(Removed { start, len })
    }

    /// 옮기기: `clips`(연결 클립을 넣으려면 호출하는 쪽이 넣는다)를 `delta`프레임 옮기고,
    /// 비디오 클립은 `video_tracks`만큼, 오디오 클립은 `audio_tracks`만큼 다른 트랙으로 옮긴다
    /// (비디오는 위로, 오디오는 아래로가 양수). FilmCraft와 같이 원래 자리는 비워 두고,
    ///
    /// - 덮어쓰기(`insert = false`): 놓는 자리의 내용을 덮어쓴다.
    /// - 삽입(`insert = true`): 놓는 구간의 시작에서 놓는 트랙과 동기화 잠금된 트랙을 그 길이만큼 민다.
    /// - 복사(`copy = true`): 원래 클립은 그대로 두고 새 클립을 놓는다. 함께 복사한 연결 클립끼리 연결된다.
    ///
    /// 놓은 클립들을 돌려준다.
    #[allow(clippy::too_many_arguments)]
    pub fn move_clips(
        &mut self,
        clips: &[ClipId],
        delta: i64,
        video_tracks: isize,
        audio_tracks: isize,
        insert: bool,
        copy: bool,
        ids: &mut Ids,
    ) -> Result<Vec<ClipId>, EditError> {
        let mut group: Vec<ClipId> = Vec::new();
        for &id in clips {
            self.clip(id).ok_or(EditError::ClipNotFound(id))?;
            if !group.contains(&id) {
                group.push(id);
            }
        }
        if group.is_empty() {
            return Err(EditError::NothingSelected);
        }
        let rate = self.frame_rate();
        self.transaction(|seq| {
            let mut moving = Vec::new();
            let mut new_links: HashMap<LinkId, LinkId> = HashMap::new();
            let mut new_groups: HashMap<LinkId, LinkId> = HashMap::new();
            for id in &group {
                let track = seq.track_of(*id)?;
                if !copy {
                    seq.unlocked(track)?;
                }
                let (kind, index) = seq.position_of(track);
                let shift = if kind == TrackKind::Video {
                    video_tracks
                } else {
                    audio_tracks
                };
                let lane = index.checked_add_signed(shift).ok_or(EditError::NoSuchTrack)?;
                let dest = seq.lane(kind, lane).ok_or(EditError::NoSuchTrack)?;
                seq.unlocked(dest)?;
                let mut clip = if copy {
                    let mut clip = seq.clip_copy(*id)?;
                    clip.id = ClipId(ids.fresh());
                    clip.link = clip
                        .link
                        .map(|l| *new_links.entry(l).or_insert_with(|| LinkId(ids.fresh())));
                    // 복사본은 원래 그룹이 아니라 새 그룹이 된다(FilmCraft와 같다).
                    clip.group = clip
                        .group
                        .map(|g| *new_groups.entry(g).or_insert_with(|| LinkId(ids.fresh())));
                    clip
                } else {
                    seq.track_mut(track).expect("found").remove(*id).expect("found")
                };
                clip.start.0 += delta;
                if clip.start.0 < 0 {
                    return Err(EditError::BeforeStart);
                }
                moving.push((dest, clip));
            }
            if copy {
                // 짝 없이 복사된 클립은 연결하지 않는다.
                let links: Vec<LinkId> = moving.iter().filter_map(|(_, c)| c.link).collect();
                for (_, clip) in &mut moving {
                    if clip.link.is_some_and(|l| links.iter().filter(|x| **x == l).count() < 2) {
                        clip.link = None;
                    }
                }
            }
            // 덮어써 놓으면 앞뒤 클립과 겹친 만큼 전환이 생긴다.
            let overlaps: Vec<_> = moving
                .iter()
                .map(|(dest, c)| {
                    if insert {
                        Default::default()
                    } else {
                        seq.overlap(*dest, c.start, c.end())
                    }
                })
                .collect();
            let mut links = LinkMap::default();
            if insert {
                let at = moving.iter().map(|(_, c)| c.start).min().expect("not empty");
                let end = moving.iter().map(|(_, c)| c.end()).max().expect("not empty");
                let own: Vec<TrackId> = moving.iter().map(|(t, _)| *t).collect();
                for track in seq.ripple_tracks(&own) {
                    let t = seq.track_mut(track).expect("listed");
                    t.split(at, rate, ids, &mut links);
                    t.shift(at, end.0 - at.0);
                }
                seq.captions_insert(at, end.0 - at.0);
            } else {
                for (dest, clip) in &moving {
                    seq.track_mut(*dest)
                        .expect("dest")
                        .clear(clip.start, clip.end(), rate, ids, &mut links);
                }
            }
            let placed = moving.iter().map(|(_, c)| c.id).collect();
            for ((dest, clip), overlap) in moving.into_iter().zip(overlaps) {
                let id = clip.id;
                seq.track_mut(dest).expect("dest").place(clip);
                seq.crossfade_overlap(dest, id, overlap, ids);
            }
            Ok(placed)
        })
    }

    /// 클립을 쓰거나 쓰지 않게 뒤집는다(FilmCraft의 클립 ▸ 사용과 같다). 잠긴 트랙의 클립은
    /// 바꾸지 않는다.
    pub fn toggle_enabled(&mut self, clips: &[ClipId]) -> Result<(), EditError> {
        if clips.is_empty() {
            return Err(EditError::NothingSelected);
        }
        for id in clips {
            let track = self.track_of(*id)?;
            self.unlocked(track)?;
        }
        for track in self.tracks_mut() {
            for clip in track.clips.iter_mut().filter(|c| clips.contains(&c.id)) {
                clip.disabled = !clip.disabled;
            }
        }
        Ok(())
    }

    /// 클립들을 복사한다. 없는 클립은 건너뛴다.
    pub fn copy(&self, clips: &[ClipId]) -> Clipboard {
        let mut copied: Vec<(TrackKind, usize, Clip)> = self
            .tracks()
            .flat_map(|t| {
                let (kind, index) = self.position_of(t.id);
                t.clips()
                    .iter()
                    .filter(|c| clips.contains(&c.id))
                    .map(move |c| (kind, index, c.clone()))
            })
            .collect();
        let first = copied.iter().map(|(_, _, c)| c.start.0).min().unwrap_or(0);
        for (_, _, clip) in &mut copied {
            clip.start.0 -= first;
        }
        Clipboard {
            clips: copied,
            markers: Vec::new(),
        }
    }

    /// 클립들이 차지한 구간 `[첫 시작, 마지막 끝)`의 시퀀스 마커(시작은 첫 시작에서 잰다, FilmCraft와 같다).
    pub fn copy_markers(&self, clips: &[ClipId]) -> Vec<crate::marker::Marker> {
        let found = clips
            .iter()
            .filter_map(|c| self.clip(*c).map(|(_, c)| (c.start, c.end())));
        let Some((first, last)) = found.fold(None, |span: Option<(SeqFrame, SeqFrame)>, (s, e)| {
            Some(span.map_or((s, e), |(a, b)| (a.min(s), b.max(e))))
        }) else {
            return Vec::new();
        };
        self.markers
            .iter()
            .filter(|m| m.at >= first && m.at < last)
            .map(|m| {
                let mut m = m.clone();
                m.at.0 -= first.0;
                m
            })
            .collect()
    }

    /// 붙여넣기: 복사한 클립을 `at`부터 같은 순번의 트랙(없으면 그 종류의 마지막 트랙)에 놓는다.
    /// `insert`면 그 트랙과 동기화 잠금된 트랙의 뒤쪽을 붙여 넣는 길이만큼 밀고, 아니면 그 자리를
    /// 덮어쓴다. 새 클립끼리만 연결된다. 놓은 클립들을 돌려준다(FilmCraft와 같다).
    pub fn paste(
        &mut self,
        clipboard: &Clipboard,
        at: SeqFrame,
        insert: bool,
        ids: &mut Ids,
    ) -> Result<Vec<ClipId>, EditError> {
        if clipboard.is_empty() {
            return Err(EditError::EmptyClipboard);
        }
        if at.0 < 0 {
            return Err(EditError::BeforeStart);
        }
        let rate = self.frame_rate();
        self.transaction(|seq| {
            let mut new_links: HashMap<LinkId, LinkId> = HashMap::new();
            let mut new_groups: HashMap<LinkId, LinkId> = HashMap::new();
            let mut placing = Vec::new();
            for (kind, index, clip) in &clipboard.clips {
                let count = seq.tracks().filter(|t| t.kind == *kind).count();
                let dest = seq
                    .lane(*kind, (*index).min(count.saturating_sub(1)))
                    .ok_or(EditError::NoSuchTrack)?;
                seq.unlocked(dest)?;
                let mut clip = clip.clone();
                clip.id = ClipId(ids.fresh());
                clip.start.0 += at.0;
                clip.link = clip
                    .link
                    .map(|l| *new_links.entry(l).or_insert_with(|| LinkId(ids.fresh())));
                clip.group = clip
                    .group
                    .map(|g| *new_groups.entry(g).or_insert_with(|| LinkId(ids.fresh())));
                placing.push((dest, clip));
            }
            let mut links = LinkMap::default();
            if insert {
                let end = placing.iter().map(|(_, c)| c.end()).max().expect("not empty");
                let own: Vec<TrackId> = placing.iter().map(|(t, _)| *t).collect();
                for track in seq.ripple_tracks(&own) {
                    let t = seq.track_mut(track).expect("listed");
                    t.split(at, rate, ids, &mut links);
                    t.shift(at, end.0 - at.0);
                }
                seq.captions_insert(at, end.0 - at.0);
            } else {
                for (dest, clip) in &placing {
                    seq.track_mut(*dest)
                        .expect("dest")
                        .clear(clip.start, clip.end(), rate, ids, &mut links);
                }
            }
            let placed = placing.iter().map(|(_, c)| c.id).collect();
            for (dest, clip) in placing {
                seq.track_mut(dest).expect("dest").place(clip);
            }
            Ok(placed)
        })
    }

    /// 트랙의 종류와 그 종류 안에서의 순번(V1·A1이 0).
    fn position_of(&self, track: TrackId) -> (TrackKind, usize) {
        if let Some(i) = self.video.iter().position(|t| t.id == track) {
            (TrackKind::Video, i)
        } else {
            (
                TrackKind::Audio,
                self.audio.iter().position(|t| t.id == track).expect("track exists"),
            )
        }
    }

    fn lane(&self, kind: TrackKind, index: usize) -> Option<TrackId> {
        match kind {
            TrackKind::Video => self.video.get(index),
            TrackKind::Audio => self.audio.get(index),
        }
        .map(|t| t.id)
    }

    /// 다듬기: 클립(과 연결 클립)의 시작(`In`)이나 끝(`Out`)을 `delta`프레임 옮긴다.
    ///
    /// - 일반 다듬기(`ripple = false`): 다른 클립은 그대로이고 간격이 생기거나 줄어든다.
    ///   이웃 클립과 겹치면 거부한다.
    /// - 리플 다듬기(`ripple = true`): 클립의 시작 위치는 그대로이고, 뒤쪽 클립을
    ///   (동기화 잠금된 트랙까지) 길이가 바뀐 만큼 민다.
    pub fn trim(
        &mut self,
        clip: ClipId,
        edge: Edge,
        delta: i64,
        ripple: bool,
        linked: bool,
        sources: SourceLength<'_>,
    ) -> Result<(), EditError> {
        if delta == 0 {
            return Ok(());
        }
        let group = if linked {
            self.with_links(&[clip])?
        } else {
            self.clip(clip).ok_or(EditError::ClipNotFound(clip))?;
            vec![clip]
        };
        let rate = self.frame_rate();
        self.transaction(|seq| {
            let mut own = Vec::new();
            let mut pivot = None;
            for id in &group {
                let track = seq.track_of(*id)?;
                seq.unlocked(track)?;
                own.push(track);
                let old = seq.clip_copy(*id)?;
                let (lo, hi) = old.source_limits(sources(old.asset).ok_or(EditError::UnknownAsset(old.asset))?, rate);
                let mut new = old.clone();
                match edge {
                    Edge::In => {
                        new.frames -= delta;
                        new.source_in = old.source_in_after_start_move(delta, rate);
                        new.remap = old.remap_after_start_move(delta, rate);
                        if !ripple {
                            new.start.0 += delta;
                        }
                    }
                    Edge::Out => {
                        new.frames += delta;
                        new.source_in = old.source_in_after_end_move(delta, rate);
                    }
                }
                if new.frames < 1 {
                    return Err(EditError::TooShort(*id));
                }
                if new.source_in < lo || new.source_out(rate) > hi {
                    return Err(EditError::OutOfSource(*id));
                }
                if new.start.0 < 0 {
                    return Err(EditError::BeforeStart);
                }
                let t = seq.track(track).expect("found");
                if !ripple && !t.is_free(new.start, new.end(), &[*id]) {
                    return Err(EditError::Overlap(*id));
                }
                pivot.get_or_insert(old.end());
                *seq.track_mut(track).expect("found").clip_mut(*id).expect("found") = new;
            }
            if ripple {
                // 리플: 원래 끝 이후의 클립을 길이 변화만큼 민다.
                let at = pivot.expect("group is not empty");
                let shift = if edge == Edge::Out { delta } else { -delta };
                for track in seq.ripple_tracks(&own) {
                    let t = seq.track(track).expect("listed");
                    if shift < 0 && !t.is_free(SeqFrame(at.0 + shift), at, &group) {
                        return Err(EditError::Blocked(track));
                    }
                    let t = seq.track_mut(track).expect("listed");
                    for c in t.clips.iter_mut().filter(|c| c.start >= at && !group.contains(&c.id)) {
                        c.start.0 += shift;
                    }
                }
                if shift > 0 {
                    seq.captions_insert(at, shift);
                } else {
                    seq.captions_remove(SeqFrame(at.0 + shift), at);
                }
            }
            Ok(())
        })
    }

    /// 롤링 편집: `left` 클립과 바로 뒤에 붙은 클립 사이의 편집점을 `delta`프레임 옮긴다.
    /// 연결 클립도 같은 자리에 붙은 이웃이 있으면 함께 옮긴다. 시퀀스 길이는 그대로다.
    pub fn roll(&mut self, left: ClipId, delta: i64, sources: SourceLength<'_>) -> Result<(), EditError> {
        if delta == 0 {
            return Ok(());
        }
        let group = self.with_links(&[left])?;
        let rate = self.frame_rate();
        self.transaction(|seq| {
            let mut rolled = false;
            for id in &group {
                let track = seq.track_of(*id)?;
                let l = seq.clip_copy(*id)?;
                let Some(r) = seq
                    .track(track)
                    .expect("found")
                    .clips()
                    .iter()
                    .find(|c| c.start == l.end())
                    .cloned()
                else {
                    if *id == left {
                        return Err(EditError::NoClipAt(l.end()));
                    }
                    continue;
                };
                seq.unlocked(track)?;
                let mut nl = l.clone();
                nl.frames += delta;
                nl.source_in = l.source_in_after_end_move(delta, rate);
                let mut nr = r.clone();
                nr.start.0 += delta;
                nr.frames -= delta;
                nr.source_in = r.source_in_after_start_move(delta, rate);
                nr.remap = r.remap_after_start_move(delta, rate);
                for (c, before) in [(&nl, &l), (&nr, &r)] {
                    let (lo, hi) = c.source_limits(sources(c.asset).ok_or(EditError::UnknownAsset(c.asset))?, rate);
                    if c.frames < 1 {
                        return Err(EditError::TooShort(before.id));
                    }
                    if c.source_in < lo || c.source_out(rate) > hi {
                        return Err(EditError::OutOfSource(before.id));
                    }
                }
                let t = seq.track_mut(track).expect("found");
                *t.clip_mut(l.id).expect("found") = nl;
                *t.clip_mut(r.id).expect("found") = nr;
                rolled = true;
            }
            if rolled {
                Ok(())
            } else {
                Err(EditError::NoClipAt(SeqFrame(0)))
            }
        })
    }

    /// 밀어넣기(슬립): 클립의 자리와 길이는 그대로 두고 소스에서 쓰는 구간을 `delta`프레임 옮긴다.
    pub fn slip(&mut self, clip: ClipId, delta: i64, sources: SourceLength<'_>) -> Result<(), EditError> {
        if delta == 0 {
            return Ok(());
        }
        let group = self.with_links(&[clip])?;
        let rate = self.frame_rate();
        self.transaction(|seq| {
            for id in &group {
                let track = seq.track_of(*id)?;
                seq.unlocked(track)?;
                let old = seq.clip_copy(*id)?;
                let (lo, hi) = old.source_limits(sources(old.asset).ok_or(EditError::UnknownAsset(old.asset))?, rate);
                let new = old.slipped(delta, rate);
                if new.source_in < lo || new.source_out(rate) > hi {
                    return Err(EditError::OutOfSource(*id));
                }
                *seq.track_mut(track).expect("found").clip_mut(*id).expect("found") = new;
            }
            Ok(())
        })
    }

    /// 슬라이드: 클립을 `delta`프레임 옮기고, 앞에 붙은 클립의 끝과 뒤에 붙은 클립의 시작을
    /// 함께 옮겨 간격 없이 맞춘다. 클립 자체의 소스 구간은 그대로다.
    pub fn slide(&mut self, clip: ClipId, delta: i64, sources: SourceLength<'_>) -> Result<(), EditError> {
        if delta == 0 {
            return Ok(());
        }
        let group = self.with_links(&[clip])?;
        let rate = self.frame_rate();
        self.transaction(|seq| {
            for id in &group {
                let track = seq.track_of(*id)?;
                seq.unlocked(track)?;
                let c = seq.clip_copy(*id)?;
                let t = seq.track(track).expect("found");
                let prev = t.clips().iter().find(|p| p.end() == c.start).cloned();
                let next = t.clips().iter().find(|n| n.start == c.end()).cloned();
                let mut moved = c.clone();
                moved.start.0 += delta;
                if moved.start.0 < 0 {
                    return Err(EditError::BeforeStart);
                }
                let mut changed = vec![moved.clone()];
                if let Some(p) = &prev {
                    let mut np = p.clone();
                    np.frames += delta;
                    np.source_in = p.source_in_after_end_move(delta, rate);
                    changed.push(np);
                }
                if let Some(n) = &next {
                    let mut nn = n.clone();
                    nn.start.0 += delta;
                    nn.frames -= delta;
                    nn.source_in = n.source_in_after_start_move(delta, rate);
                    nn.remap = n.remap_after_start_move(delta, rate);
                    changed.push(nn);
                }
                for x in &changed {
                    let (lo, hi) = x.source_limits(sources(x.asset).ok_or(EditError::UnknownAsset(x.asset))?, rate);
                    if x.frames < 1 {
                        return Err(EditError::TooShort(x.id));
                    }
                    if x.source_in < lo || x.source_out(rate) > hi {
                        return Err(EditError::OutOfSource(x.id));
                    }
                }
                // 붙은 이웃이 없는 쪽으로는 빈 자리여야 한다.
                let skip: Vec<ClipId> = changed.iter().map(|x| x.id).collect();
                if !t.is_free(moved.start, moved.end(), &skip) {
                    return Err(EditError::Overlap(*id));
                }
                let t = seq.track_mut(track).expect("found");
                for x in changed {
                    let id = x.id;
                    *t.clip_mut(id).expect("found") = x;
                }
            }
            Ok(())
        })
    }

    /// 클립들을 한 묶음으로 연결한다.
    pub fn link(&mut self, clips: &[ClipId], ids: &mut Ids) -> Result<(), EditError> {
        if clips.len() < 2 {
            return Err(EditError::NothingSelected);
        }
        for id in clips {
            self.clip(*id).ok_or(EditError::ClipNotFound(*id))?;
        }
        let link = LinkId(ids.fresh());
        for track in self.tracks_mut() {
            for c in track.clips.iter_mut().filter(|c| clips.contains(&c.id)) {
                c.link = Some(link);
            }
        }
        Ok(())
    }

    /// 클립들(과 그 연결 클립)의 연결을 푼다.
    pub fn unlink(&mut self, clips: &[ClipId]) -> Result<(), EditError> {
        let group = self.with_links(clips)?;
        for track in self.tracks_mut() {
            for c in track.clips.iter_mut().filter(|c| group.contains(&c.id)) {
                c.link = None;
            }
        }
        Ok(())
    }
}
