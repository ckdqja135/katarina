//! 중첩: 시퀀스를 다른 시퀀스의 원본으로 쓴다.
//!
//! 시퀀스는 원본과 같은 번호([`AssetId`])를 나눠 쓰므로 클립이 원본 대신 시퀀스를 가리킬 수 있다. 그런
//! 클립에게 시퀀스는 [`MediaKind::Sequence`]인 원본이다([`Sequence::as_source`]): 시퀀스의 크기·프레임
//! 레이트·길이를 가진 영상과 스테레오 소리. 그래서 놓기·다듬기·속도·효과가 파일 원본과 똑같이 듣는다.
//!
//! - 시퀀스는 자기 자신을 (다른 시퀀스를 거쳐서라도) 품을 수 없다([`contains`]).
//! - 중첩 명령([`nest`])은 고른 클립들을 새 시퀀스로 옮기고 그 자리에 새 시퀀스를 클립으로 놓는다.
//! - 렌더 계획([`plan`])은 안에 놓인 시퀀스들의 계획을 함께 만든다.

use std::borrow::Cow;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use katarina_i18n::t;

use crate::edit::{EditError, SourceRange};
use crate::model::{AssetId, AudioStreamInfo, ClipId, MediaAsset, MediaInfo, MediaKind, TransitionId, VideoStreamInfo};
use crate::render::{RenderError, RenderPlan};
use crate::time::{SeqFrame, Tick};
use crate::timeline::{Clip, Ids, Sequence, Track, TrackKind, Transition};

impl Sequence {
    /// 이 시퀀스를 다른 시퀀스에 놓을 때의 원본 정보: 시퀀스의 크기·프레임 레이트·길이인 영상과 스테레오
    /// 소리. 이름은 시퀀스 이름이다([`MediaAsset::name`]).
    pub fn as_source(&self) -> MediaAsset {
        let output = self.output();
        MediaAsset {
            id: self.id,
            info: MediaInfo {
                path: PathBuf::from(&self.name),
                kind: MediaKind::Sequence,
                frame_rate: output.frame_rate,
                frame_count: self.duration(),
                video: Some(VideoStreamInfo {
                    index: 0,
                    codec: "sequence".into(),
                    width: output.width,
                    height: output.height,
                    pix_fmt: "yuv420p".into(),
                    color_space: Some("bt709".into()),
                    hdr: None,
                    interlaced: false,
                    pixel_aspect: None,
                }),
                audio: Some(AudioStreamInfo {
                    index: 0,
                    codec: "sequence".into(),
                    sample_rate: self.sample_rate(),
                    channels: 2,
                }),
                notices: Vec::new(),
                timecode: None,
                synthetic: None,
                identity: None,
                image_sequence: None,
            },
            name: None,
            channel_map: None,
            timecode: None,
            tape_name: None,
            color_space: None,
            subclip: None,
            offline: false,
            proxy: None,
        }
    }
}

/// 시퀀스 `from`이 시퀀스 `target`을 클립으로 (다른 시퀀스를 거쳐서라도) 품는지.
pub(crate) fn contains(sequences: &[Arc<Sequence>], from: AssetId, target: AssetId) -> bool {
    let find = |id: AssetId| sequences.iter().find(|s| s.id == id);
    let (mut seen, mut todo) = (vec![from], vec![from]);
    while let Some(seq) = todo.pop().and_then(find) {
        for clip in seq.clips() {
            if clip.asset == target {
                return true;
            }
            if !seen.contains(&clip.asset) && find(clip.asset).is_some() {
                seen.push(clip.asset);
                todo.push(clip.asset);
            }
        }
    }
    false
}

/// 아직 쓰지 않은 이름 가운데 번호가 가장 작은 것: `시퀀스 02`, `중첩 시퀀스 01`.
pub(crate) fn next_name(sequences: &[Arc<Sequence>], prefix: &str) -> String {
    (1..)
        .map(|n| format!("{prefix} {n:02}"))
        .find(|name| !sequences.iter().any(|s| s.name == *name))
        .expect("some number is free")
}

/// 시퀀스의 렌더 계획. 그 안에 클립으로 놓인 시퀀스들의 계획도 만들어 단다(`memo`: 이미 만든 것).
/// `nested`면 이 시퀀스가 다른 시퀀스 안에 놓인 것이다(빈 곳이 투명하다). 안에 놓인 시퀀스에 투명한 곳이
/// 있으면 투명한 부분이 있는 영상 원본으로 알린다. 클립이 없는 시퀀스가 안에 놓여 있으면 그 자리는 비어 보인다.
pub(crate) fn plan(
    sequence: &Sequence,
    assets: &[MediaAsset],
    sequences: &[Arc<Sequence>],
    memo: &mut HashMap<AssetId, Arc<RenderPlan>>,
    nested: bool,
) -> Result<RenderPlan, RenderError> {
    let mut sources = assets.to_vec();
    let mut nests = Vec::new();
    // 멀티 카메라 클립은 고른 카메라로 본 시퀀스([`Sequence::angle_view`])를 원본으로 읽는다.
    let mut shown = Cow::Borrowed(sequence);
    for clip in sequence.clips() {
        let Some(inner) = sequences.iter().find(|s| s.id == clip.asset) else {
            continue;
        };
        let angle = crate::multicam::shown_angle(clip, inner);
        let key = angle.map_or(inner.id, |a| crate::multicam::angle_source(inner.id, a));
        if angle.is_some() {
            shown.to_mut().clip_mut(clip.id).expect("listed above").asset = key;
        }
        if nests.iter().any(|(id, _)| *id == key) {
            continue;
        }
        let built = match memo.get(&key) {
            Some(built) => built.clone(),
            None => {
                let view = angle.and_then(|a| inner.angle_view(a));
                let built = Arc::new(
                    match plan(view.as_ref().unwrap_or(inner), assets, sequences, memo, true) {
                        Ok(built) => built,
                        Err(RenderError::Empty) => RenderPlan::blank(inner),
                        Err(e) => return Err(e),
                    },
                );
                memo.insert(key, built.clone());
                built
            }
        };
        let mut source = inner.as_source();
        source.id = key;
        if let Some(video) = source.info.video.as_mut().filter(|_| built.transparent) {
            video.pix_fmt = "yuva420p".into();
        }
        sources.push(source);
        nests.push((key, built));
    }
    // 그래픽 클립: 내용마다 그 그림을 원본으로.
    let mut graphics: Vec<(AssetId, Arc<crate::graphic::Graphic>)> = Vec::new();
    for clip in sequence.clips() {
        let Some(graphic) = clip.placed_graphic(sequence.frame_rate()) else {
            continue;
        };
        let id = graphic.source_id();
        if graphics.iter().all(|(g, _)| *g != id) {
            sources.push(graphic.as_source(sequence.frame_rate()));
            graphics.push((id, graphic));
        }
    }
    let mut plan = RenderPlan::build(&shown, &sources, nested)?;
    plan.nests = nests;
    plan.graphics = graphics;
    Ok(plan)
}

/// 중첩: `sequences[index]`에서 고른 클립들(연결 클립 포함, 잠긴 트랙의 클립은 빼고)을 새 시퀀스로 옮기고, 그
/// 자리에 새 시퀀스를 클립으로 놓는다. 새 시퀀스를 돌려준다(부르는 쪽이 문서에 넣는다). FilmCraft
/// `crates/engine/src/commands.rs`의 `nest`와 같은 규칙이다(프리미어를 따른 것).
///
/// **새 시퀀스**
/// - 설정(크기, 프레임 레이트, 샘플 레이트)이 같고, 가장 이른 클립이 0에서 시작한다.
/// - 비디오 트랙은 자리를 지킨다(V1부터 쓰인 가장 높은 트랙까지). 오디오 트랙은 A1이 언제나 있고 쓰인 나머지
///   트랙이 그 뒤에 차례로 온다(A1·A3은 A1·A2로, A3만이면 빈 A1과 A2로).
/// - 옮긴 클립끼리의 전환(한쪽 끝의 페이드 포함)도 함께 간다. 고르지 않은 클립과의 전환은 사라진다.
///
/// **놓는 클립**: 옮긴 클립들이 차지하던 `[가장 이른 시작, 가장 늦은 끝)` 길이의 영상 하나와 소리 하나(연결).
/// - 소리는 고른 소리가 한 트랙에만 있고 그 트랙의 그 구간에 다른 클립이 없을 때만 놓는다. 아니면 영상만
///   놓고, 고른 소리는 연결이 풀린 채 제자리에 남으며 그 사본이 새 시퀀스에 들어간다.
/// - 영상은 고른 가장 아래 비디오 트랙부터 위로, 그 구간이 비어 있고 잠기지 않은 첫 트랙에 놓는다(고른 클립이
///   있던 그 위 트랙들 가운데 번호가 "소리가 있던 가장 높은 오디오 트랙 번호"보다 작은 것도 비어 있어야
///   한다). 소리는 있던 트랙부터 아래로 첫 빈 트랙에 놓는다. 놓을 트랙이 없으면 새 트랙을 더한다.
pub(crate) fn nest(
    sequences: &mut [Arc<Sequence>],
    index: usize,
    clips: &[ClipId],
    name: &str,
    ids: &mut Ids,
) -> Result<Sequence, EditError> {
    let parent = &*sequences[index];
    let group = parent.with_links(clips)?;
    // (종류, 그 종류 안의 트랙 순번, 클립).
    let mut moved: Vec<(TrackKind, usize, Clip)> = Vec::new();
    let mut transitions: Vec<(TrackKind, usize, Transition)> = Vec::new();
    for kind in [TrackKind::Video, TrackKind::Audio] {
        for (order, track) in parent.tracks_of(kind).iter().enumerate().filter(|(_, t)| !t.locked) {
            let chosen = track.clips().iter().filter(|c| group.contains(&c.id));
            moved.extend(chosen.map(|c| (kind, order, c.clone())));
            let goes = |id: Option<ClipId>| id.is_none_or(|id| group.contains(&id));
            let whole = track.transitions().iter().filter(|t| goes(t.from) && goes(t.to));
            transitions.extend(whole.map(|t| (kind, order, t.clone())));
        }
    }
    if moved.is_empty() {
        return Err(EditError::NothingSelected);
    }
    let start = moved.iter().map(|m| m.2.start).min().expect("a clip is selected");
    let end = moved.iter().map(|m| m.2.end()).max().expect("a clip is selected");
    let used = |kind: TrackKind| -> Vec<usize> {
        let mut orders: Vec<usize> = moved.iter().filter(|m| m.0 == kind).map(|m| m.1).collect();
        orders.sort_unstable();
        orders.dedup();
        orders
    };
    let (video, audio) = (used(TrackKind::Video), used(TrackKind::Audio));
    let free = |track: &Track| !track.locked && !track.clips().iter().any(|c| c.start < end && start < c.end());
    let others_in_the_way = |order: usize| {
        let others = parent.audio_tracks()[order]
            .clips()
            .iter()
            .filter(|c| !group.contains(&c.id));
        others.into_iter().any(|c| c.start < end && start < c.end())
    };
    let video_only = !video.is_empty() && (audio.len() > 1 || audio.first().is_some_and(|&a| others_in_the_way(a)));
    let stays = |kind: TrackKind| video_only && kind == TrackKind::Audio;
    let name = match name.trim() {
        "" => next_name(sequences, t!("중첩 시퀀스")),
        name => name.to_string(),
    };

    let mut inner = Sequence::new(name, parent.output(), parent.sample_rate(), ids);
    inner.id = AssetId(ids.fresh());
    let slot = |kind: TrackKind, order: usize| match kind {
        TrackKind::Video => order,
        TrackKind::Audio if order == 0 => 0,
        TrackKind::Audio => 1 + audio.iter().filter(|&&a| a != 0 && a < order).count(),
    };
    for (kind, orders) in [(TrackKind::Video, &video), (TrackKind::Audio, &audio)] {
        let count = orders.iter().map(|&o| slot(kind, o) + 1).max().unwrap_or(1);
        inner.tracks_of_mut(kind).truncate(count);
        while inner.tracks_of(kind).len() < count {
            inner.add_track(kind, ids);
        }
    }
    // 제자리에 남는 소리의 사본은 새 번호를 받는다.
    let fresh: Vec<(ClipId, ClipId)> = moved
        .iter()
        .filter(|m| stays(m.0))
        .map(|m| (m.2.id, ClipId(ids.fresh())))
        .collect();
    let copy = |id: ClipId| fresh.iter().find(|f| f.0 == id).map_or(id, |f| f.1);
    for (kind, order, clip) in &moved {
        inner.tracks_of_mut(*kind)[slot(*kind, *order)].place(Clip {
            id: copy(clip.id),
            start: SeqFrame(clip.start.0 - start.0),
            ..clip.clone()
        });
    }
    for (kind, order, transition) in &transitions {
        inner.tracks_of_mut(*kind)[slot(*kind, *order)]
            .transitions
            .push(Transition {
                id: if stays(*kind) {
                    TransitionId(ids.fresh())
                } else {
                    transition.id
                },
                from: transition.from.map(copy),
                to: transition.to.map(copy),
                ..transition.clone()
            });
    }
    inner.settle_transitions();

    let source = inner.as_source();
    let range = SourceRange {
        asset: inner.id,
        info: &source.info,
        source_in: Tick(0),
        frames: end.0 - start.0,
        channels: &[],
    };
    let highest_sound = audio.last().map_or(0, |a| a + 1);
    Arc::make_mut(&mut sequences[index]).transaction(|seq| {
        for (kind, _, clip) in &moved {
            let track = seq.track_of(clip.id)?;
            if stays(*kind) {
                // 영상을 잃은 소리는 연결이 풀린다.
                let left = seq
                    .track_mut(track)
                    .expect("found")
                    .clips
                    .iter_mut()
                    .find(|c| c.id == clip.id);
                left.expect("found").link = None;
            } else {
                seq.track_mut(track).expect("found").remove(clip.id);
            }
        }
        let mut home = |kind: TrackKind, lowest: Option<usize>| {
            let lowest = lowest?;
            let tracks = seq.tracks_of(kind);
            let above_clear = |t: usize| {
                kind != TrackKind::Video
                    || video
                        .iter()
                        .filter(|&&v| v >= t && v + 1 < highest_sound)
                        .all(|&v| free(&tracks[v]))
            };
            let found = (lowest..tracks.len())
                .find(|&t| free(&tracks[t]) && above_clear(t))
                .map(|t| tracks[t].id);
            Some(found.unwrap_or_else(|| seq.add_track(kind, ids)))
        };
        let tracks = (
            home(TrackKind::Video, video.first().copied()),
            home(TrackKind::Audio, audio.first().copied().filter(|_| !video_only)),
        );
        for (track, clip) in seq.new_clips(&range, start, tracks, ids)? {
            seq.track_mut(track).expect("checked by new_clips").place(clip);
        }
        seq.settle_transitions();
        Ok(())
    })?;
    Ok(inner)
}
