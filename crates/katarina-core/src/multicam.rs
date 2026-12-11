//! 멀티 카메라(프리미어·FilmCraft와 같다).
//!
//! - **멀티 카메라 소스 시퀀스**: 카메라마다 비디오 트랙 하나와 그 오디오 트랙들에 시간을 맞춰 놓은 클립이 있는 보통
//!   시퀀스다([`Sequence::multicam`]). 클립 ▸ 멀티 카메라 소스 시퀀스 만들기…([`create`])가 만든다.
//! - **멀티 카메라 클립**: 그런 시퀀스를 다른 시퀀스에 놓은 클립. 보통 중첩 클립과 달리 고른 카메라의 비디오 트랙만
//!   보이고, 소리는 시퀀스의 오디오 설정을 따른다([`Sequence::angle_view`]). 고른 카메라는 [`Clip::multicam`]에
//!   있다(없으면 카메라 1). 클립 ▸ 멀티 카메라 ▸ 사용을 끄면 보통 중첩 클립이다.
//! - **병합된 클립**: 영상 클립 하나와 따로 녹음한 소리 클립들을 시간을 맞춰 놓은 시퀀스다([`Sequence::is_merged`]).
//!   클립 ▸ 클립 병합…([`merge`])이 만들고, 보통 시퀀스처럼 다른 시퀀스에 놓아 한 클립으로 쓴다(FilmCraft와 같다).
//! - 카메라 바꾸기([`Sequence::switch_camera`]), 재생 헤드에서 자르고 바꾸기([`Sequence::cut_to_camera`]), 재생하며
//!   바꾼 것을 멈출 때 한꺼번에 적용하기([`Sequence::record_cameras`]).

use std::collections::{BTreeMap, HashMap};

use katarina_i18n::tf;
use serde::{Deserialize, Serialize};

use crate::edit::{EditError, SourceRange};
use crate::effects::Effects;
use crate::marker::Marker;
use crate::model::{AssetId, ClipId, LinkId, MediaAsset, MediaKind, TrackId};
use crate::sync::{SyncPoint, SyncSource};
use crate::time::{SeqFrame, Tick};
use crate::timeline::{Clip, Ids, LinkMap, Marks, Sequence, Track, TrackKind};

/// 멀티 카메라 보기의 카메라 격자 한 쪽(프리미어·FilmCraft와 같다): 보이는 카메라가 16대까지면 모두 드는 가장 작은
/// 정사각 격자 한 쪽이고, 넘으면 4×4씩 쪽을 넘겨 본다.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CameraPage {
    /// 한 줄의 칸 수(쪽마다 `columns`×`columns`칸).
    pub columns: usize,
    /// 보이는 쪽(0부터)과 쪽 수.
    pub page: usize,
    pub pages: usize,
    /// 이 쪽 첫 칸의 카메라(보이는 카메라 가운데 0부터).
    pub first: usize,
}

impl CameraPage {
    /// 보이는 카메라 `cameras`대의 `page`쪽(없는 쪽이면 마지막 쪽).
    pub fn of(cameras: usize, page: usize) -> Self {
        let columns = (1..=4).find(|c| c * c >= cameras).unwrap_or(4);
        let per = columns * columns;
        let pages = cameras.div_ceil(per).max(1);
        let page = page.min(pages - 1);
        Self {
            columns,
            page,
            pages,
            first: page * per,
        }
    }
}

/// 병합된 클립에 넣는 소리 클립 수 상한(프리미어·FilmCraft와 같다).
pub const MAX_MERGED_AUDIO: usize = 16;

/// 멀티 카메라 소스 시퀀스가 내는 소리(만들기 창의 "오디오").
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MulticamAudio {
    /// 카메라 1의 소리(와 카메라가 아닌 소리 원본).
    #[default]
    Camera1,
    /// 모든 카메라의 소리.
    AllCameras,
    /// 고른 카메라의 소리(와 카메라가 아닌 소리 원본): 카메라를 바꾸면 소리도 바뀐다.
    SwitchAudio,
}

/// 멀티 카메라 소스 시퀀스의 카메라 하나: 비디오 트랙과 그 소리의 트랙들. 끈 카메라(카메라 편집)는 멀티 카메라
/// 보기에 보이지 않는다.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Camera {
    pub name: String,
    pub video: TrackId,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub audio: Vec<TrackId>,
    #[serde(default = "yes", skip_serializing_if = "is_yes")]
    pub enabled: bool,
}

/// 시퀀스가 멀티 카메라 소스 시퀀스이면 그 카메라들(카메라 1부터)과 소리 설정.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MulticamSource {
    pub cameras: Vec<Camera>,
    #[serde(default)]
    pub audio: MulticamAudio,
}

impl MulticamSource {
    /// 카메라 `angle`을 보일 때 오디오 트랙 `track`이 들리는지. 카메라의 것이 아닌 트랙은 늘 들린다.
    pub(crate) fn heard(&self, angle: usize, track: TrackId) -> bool {
        let owned = self.cameras.iter().any(|c| c.audio.contains(&track));
        let of = |k: usize| self.cameras.get(k).is_some_and(|c| c.audio.contains(&track));
        match self.audio {
            MulticamAudio::AllCameras => true,
            MulticamAudio::Camera1 => !owned || of(0),
            MulticamAudio::SwitchAudio => !owned || of(angle),
        }
    }

    /// 멀티 카메라 보기에 보이는 카메라들(켠 것, 카메라 1부터). 격자의 칸과 1–9가 이 순서다.
    pub fn shown(&self) -> Vec<usize> {
        (0..self.cameras.len()).filter(|k| self.cameras[*k].enabled).collect()
    }
}

/// 멀티 카메라 클립이 보이는 카메라(0부터)와 클립 ▸ 멀티 카메라 ▸ 사용.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MulticamAngle {
    pub angle: u16,
    #[serde(default = "yes", skip_serializing_if = "is_yes")]
    pub enabled: bool,
}

fn yes() -> bool {
    true
}

fn is_yes(on: &bool) -> bool {
    *on
}

impl Default for MulticamAngle {
    fn default() -> Self {
        Self {
            angle: 0,
            enabled: true,
        }
    }
}

/// 렌더 계획의 중첩 원본 번호: 시퀀스 `inner`를 카메라 `angle`로 본 것. 파일 원본·시퀀스의 번호(작은 수)와
/// 그래픽 그림의 번호(맨 윗비트)와 겹치지 않는다.
pub(crate) fn angle_source(inner: AssetId, angle: usize) -> AssetId {
    AssetId((1 << 62) | (inner.0 << 5) | angle as u64)
}

impl Clip {
    /// 멀티 카메라 클립으로서 고른 카메라와 사용(원본이 멀티 카메라 소스 시퀀스일 때만 뜻이 있다).
    pub fn camera(&self) -> MulticamAngle {
        self.multicam.unwrap_or_default()
    }
}

/// 클립이 렌더 계획에서 보일 카메라: `inner`가 멀티 카메라 소스 시퀀스이고 클립이 멀티 카메라를 쓸 때.
pub(crate) fn shown_angle(clip: &Clip, inner: &Sequence) -> Option<usize> {
    let cameras = inner.multicam.as_ref()?.cameras.len();
    let pick = clip.camera();
    (pick.enabled && cameras > 0).then(|| usize::from(pick.angle).min(cameras - 1))
}

impl Sequence {
    /// 멀티 카메라 소스 시퀀스이면 그 카메라들.
    pub fn multicam(&self) -> Option<&MulticamSource> {
        self.multicam.as_ref()
    }

    /// 병합된 클립인지(클립 ▸ 클립 병합…이 만든 시퀀스).
    pub fn is_merged(&self) -> bool {
        self.merged
    }

    /// 카메라 `angle`로 본 사본: 그 카메라의 비디오 트랙과 오디오 설정이 고른 오디오 트랙만 남긴다(나머지 트랙은
    /// 비운다). 멀티 카메라 소스 시퀀스가 아니면 `None`이다.
    pub(crate) fn angle_view(&self, angle: usize) -> Option<Sequence> {
        let source = self.multicam.as_ref()?;
        let camera = source.cameras.get(angle);
        let heard = |id: TrackId| source.heard(angle, id);
        let mut view = self.clone();
        let empty = |track: &mut Track| {
            track.clips.clear();
            track.transitions.clear();
        };
        for track in &mut view.video {
            if camera.is_none_or(|c| c.video != track.id) {
                empty(track);
            }
        }
        for track in &mut view.audio {
            if !heard(track.id) {
                empty(track);
            }
        }
        Some(view)
    }

    /// `at`을 품은 멀티 카메라 클립(사용 중인 것): 대상 비디오 트랙을 먼저, 아래 트랙부터 찾는다(FilmCraft와
    /// 같다). `cameras`는 원본이 멀티 카메라 소스 시퀀스이면 그 카메라 수다.
    pub fn multicam_clip_at(&self, at: SeqFrame, cameras: impl Fn(AssetId) -> Option<usize>) -> Option<&Clip> {
        let found = |targeted: bool| {
            self.video
                .iter()
                .filter(|t| t.targeted || !targeted)
                .filter_map(|t| t.clips.iter().find(|c| c.start <= at && at < c.end()))
                .find(|c| c.camera().enabled && cameras(c.asset).is_some())
        };
        found(true).or_else(|| found(false))
    }

    /// 카메라 바꾸기: 고른 멀티 카메라 클립들(과 연결 클립)이 카메라 `angle`을 보이게 한다. 멀티 카메라 클립이 아닌
    /// 클립은 건너뛴다.
    pub fn switch_camera(
        &mut self,
        clips: &[ClipId],
        angle: u16,
        cameras: impl Fn(AssetId) -> Option<usize>,
    ) -> Result<(), EditError> {
        let group = self.with_links(clips)?;
        let chosen: Vec<(ClipId, usize)> = group
            .iter()
            .filter_map(|id| {
                let (_, clip) = self.clip(*id)?;
                cameras(clip.asset).map(|n| (*id, n))
            })
            .collect();
        if chosen.is_empty() {
            return Err(EditError::NotMulticam);
        }
        if chosen.iter().any(|(_, n)| usize::from(angle) >= *n) {
            return Err(EditError::NoSuchCamera);
        }
        for (id, _) in &chosen {
            self.unlocked(self.track_of(*id)?)?;
        }
        let mut changed = false;
        for (id, _) in chosen {
            let clip = self.clip_mut(id).expect("found above");
            let pick = clip.camera();
            if pick.angle != angle {
                clip.multicam = Some(MulticamAngle { angle, ..pick });
                changed = true;
            }
        }
        if changed { Ok(()) } else { Err(EditError::Unchanged) }
    }

    /// 카메라로 자르기(⌘1–9): `at`의 멀티 카메라 클립을 `at`에서 나누고(연결 클립도) 뒤쪽이 카메라 `angle`을
    /// 보이게 한다. `at`이 클립의 시작이면 나누지 않고 바꾼다.
    pub fn cut_to_camera(
        &mut self,
        at: SeqFrame,
        angle: u16,
        cameras: impl Fn(AssetId) -> Option<usize> + Copy,
        ids: &mut Ids,
    ) -> Result<(), EditError> {
        let clip = self.multicam_clip_at(at, cameras).ok_or(EditError::NotMulticam)?;
        if cameras(clip.asset).is_none_or(|n| usize::from(angle) >= n) {
            return Err(EditError::NoSuchCamera);
        }
        if clip.camera().angle == angle {
            return Err(EditError::Unchanged);
        }
        let (id, start) = (clip.id, clip.start);
        self.transaction(|seq| {
            let right = if start == at { vec![id] } else { seq.razor(id, at, ids)? };
            seq.switch_camera(&right, angle, cameras)
        })
    }

    /// 멀티 카메라 녹화(재생하며 고른 카메라를 멈출 때 한꺼번에): `cuts`(시퀀스 위치, 카메라)마다 그 자리부터 다음
    /// 자리(마지막은 `end`)까지 원본이 `source`인 멀티 카메라 클립이 그 카메라를 보이게 한다. 첫 자리의 멀티 카메라
    /// 클립이 있는 트랙만 바꾸고(연결 클립은 함께), 보이는 카메라가 바뀌는 곳만 나눈다.
    pub fn record_cameras(
        &mut self,
        source: AssetId,
        cuts: &[(SeqFrame, u16)],
        end: SeqFrame,
        cameras: impl Fn(AssetId) -> Option<usize> + Copy,
        ids: &mut Ids,
    ) -> Result<(), EditError> {
        let count = cameras(source).ok_or(EditError::NotMulticam)?;
        // 같은 자리에 여럿이면 마지막 것.
        let mut by_time: BTreeMap<SeqFrame, u16> = BTreeMap::new();
        for &(at, angle) in cuts.iter().filter(|(at, _)| *at < end) {
            if usize::from(angle) >= count {
                return Err(EditError::NoSuchCamera);
            }
            by_time.insert(at, angle);
        }
        let first = *by_time.keys().next().ok_or(EditError::Unchanged)?;
        let ours = |c: &Clip| c.asset == source && c.camera().enabled;
        let track = self
            .video
            .iter()
            .find(|t| t.clips.iter().any(|c| ours(c) && c.start <= first && first < c.end()))
            .map(|t| t.id)
            .ok_or(EditError::NotMulticam)?;
        let wanted = |at: SeqFrame| -> Option<u16> {
            if at < first || at >= end {
                return None;
            }
            by_time.range(..=at).next_back().map(|(_, angle)| *angle)
        };
        let before = self.clone();
        self.transaction(|seq| {
            seq.unlocked(track)?;
            let edges = by_time.keys().copied().chain([end]);
            for at in edges {
                let lane = seq.track(track).expect("found above");
                let Some(clip) = lane.clips.iter().find(|c| ours(c) && c.start < at && at < c.end()) else {
                    continue;
                };
                let (id, shown) = (clip.id, clip.camera().angle);
                let left = wanted(SeqFrame(at.0 - 1)).unwrap_or(shown);
                let right = wanted(at).unwrap_or(shown);
                if left != right {
                    seq.razor(id, at, ids)?;
                }
            }
            let pieces: Vec<(ClipId, u16)> = seq
                .track(track)
                .expect("found above")
                .clips
                .iter()
                .filter(|c| ours(c) && c.start < end && first < c.end())
                .filter_map(|c| wanted(c.start.max(first)).map(|angle| (c.id, angle)))
                .filter(|(id, angle)| seq.clip(*id).is_some_and(|(_, c)| c.camera().angle != *angle))
                .collect();
            for (id, angle) in pieces {
                seq.switch_camera(&[id], angle, cameras)?;
            }
            Ok(())
        })?;
        if *self == before {
            return Err(EditError::Unchanged);
        }
        Ok(())
    }

    /// 클립 ▸ 멀티 카메라 ▸ 사용: 고른 멀티 카메라 클립들(과 연결 클립)을 켜거나 끈다(첫 클립의 반대로).
    pub fn toggle_multicam(
        &mut self,
        clips: &[ClipId],
        cameras: impl Fn(AssetId) -> Option<usize>,
    ) -> Result<(), EditError> {
        let group = self.with_links(clips)?;
        let chosen: Vec<ClipId> = group
            .into_iter()
            .filter(|id| self.clip(*id).is_some_and(|(_, c)| cameras(c.asset).is_some()))
            .collect();
        let first = chosen.first().ok_or(EditError::NotMulticam)?;
        let on = !self.clip(*first).expect("listed").1.camera().enabled;
        for id in &chosen {
            self.unlocked(self.track_of(*id)?)?;
        }
        for id in chosen {
            let clip = self.clip_mut(id).expect("listed");
            clip.multicam = Some(MulticamAngle {
                enabled: on,
                ..clip.camera()
            });
        }
        Ok(())
    }

    /// 멀티 카메라 보기의 카메라 격자: 멀티 카메라 클립이 있는 비디오 트랙 하나(`at`의 것, 없으면 대상 트랙부터 아래
    /// 트랙부터)의 멀티 카메라 클립마다 보이는 카메라([`MulticamSource::shown`]) 가운데 `page`쪽의 것 수만큼 사본을 같은
    /// 자리에 두고, 그 쪽의 k번째 카메라를 k번째 칸(한 줄에 `columns`칸, 왼쪽 위부터)에 줄여 놓은 그림만의 시퀀스와 그
    /// 쪽([`CameraPage`]). 시퀀스와 같은 시간에 재생된다. `shown`은 원본이 멀티 카메라 소스 시퀀스이면 그 보이는
    /// 카메라들이다.
    pub(crate) fn camera_grid(
        &self,
        at: SeqFrame,
        page: usize,
        shown: impl Fn(AssetId) -> Option<Vec<usize>>,
    ) -> Option<(Sequence, CameraPage)> {
        let cameras = |id: AssetId| shown(id).map(|list| list.len());
        let ours = |c: &Clip| c.camera().enabled && cameras(c.asset).is_some();
        let track = match self.multicam_clip_at(at, cameras) {
            Some(clip) => self.track_of(clip.id).ok()?,
            None => {
                let pick = |targeted: bool| {
                    self.video
                        .iter()
                        .filter(|t| t.targeted || !targeted)
                        .find(|t| t.clips.iter().any(ours))
                        .map(|t| t.id)
                };
                pick(true).or_else(|| pick(false))?
            }
        };
        let source = self.track(track)?;
        let clips: Vec<&Clip> = source.clips.iter().filter(|c| ours(c)).collect();
        let most = clips.iter().filter_map(|c| cameras(c.asset)).max().filter(|n| *n > 0)?;
        let layout = CameraPage::of(most, page);
        let columns = layout.columns;
        let (w, h) = (i64::from(self.output().width), i64::from(self.output().height));
        let n = columns as i64;
        let mut grid = self.clone();
        for track in &mut grid.audio {
            track.clips.clear();
            track.transitions.clear();
        }
        // 칸 k는 이 쪽의 k번째 카메라다.
        grid.video = (0..(most - layout.first).min(columns * columns))
            .map(|k| {
                let mut lane = source.clone();
                lane.id = TrackId(u64::MAX - k as u64);
                lane.enabled = true;
                lane.transitions.clear();
                let (col, row) = ((k % columns) as i64, (k / columns) as i64);
                let tile = Effects {
                    // 0.1 픽셀 단위의 칸 가운데.
                    position: Some((((2 * col + 1) * w * 5 / n) as i32, ((2 * row + 1) * h * 5 / n) as i32)),
                    scale: (1000 / n) as i32,
                    ..Effects::default()
                };
                lane.clips = clips
                    .iter()
                    .filter_map(|c| Some((c, *shown(c.asset)?.get(layout.first + k)?)))
                    .enumerate()
                    .map(|(i, (c, angle))| Clip {
                        id: ClipId(u64::MAX - (k * clips.len() + i) as u64),
                        link: None,
                        disabled: false,
                        effects: tile,
                        keyframes: Default::default(),
                        fx: Vec::new(),
                        masks: Vec::new(),
                        multicam: Some(MulticamAngle {
                            angle: angle as u16,
                            enabled: true,
                        }),
                        ..(*c).clone()
                    })
                    .collect();
                lane
            })
            .collect();
        Some((grid, layout))
    }

    /// 클립 ▸ 멀티 카메라 ▸ 멀티카메라 클립 펼치기: 고른 멀티 카메라 클립(사용 중인 것, 연결 클립 함께)을 그 클립이
    /// 보이고 들려주는 원래 클립들로 바꾼다. 영상은 보이는 카메라의 비디오 트랙에서, 소리는 들리는 오디오 트랙마다
    /// 한 트랙씩(모자라면 더한다) 같은 자리, 같은 길이로 잘라 온다. 바깥 클립의 효과는 효과를 바꾸지 않은 조각에
    /// 옮긴다(FilmCraft와 같다). 속도를 바꾼 클립이나 프레임 레이트가 다른 원본은 펼칠 수 없다. 놓은 클립들을 돌려준다.
    pub(crate) fn flatten_multicam<'a>(
        &mut self,
        clips: &[ClipId],
        inner: impl Fn(AssetId) -> Option<&'a Sequence>,
        ids: &mut Ids,
    ) -> Result<Vec<ClipId>, EditError> {
        let rate = self.frame_rate();
        let group = self.with_links(clips)?;
        // (클립, 트랙 종류, 트랙 자리)
        let mut targets: Vec<(Clip, TrackKind, usize)> = Vec::new();
        for (kind, tracks) in [(TrackKind::Video, &self.video), (TrackKind::Audio, &self.audio)] {
            for (index, track) in tracks.iter().enumerate() {
                for clip in track.clips.iter().filter(|c| group.contains(&c.id)) {
                    if inner(clip.asset).is_some_and(|s| shown_angle(clip, s).is_some()) {
                        targets.push((clip.clone(), kind, index));
                    }
                }
            }
        }
        if targets.is_empty() {
            return Err(EditError::NotMulticam);
        }
        self.transaction(|seq| {
            let mut split_links = LinkMap::default();
            // 안쪽 연결을 바깥 클립 묶음(연결된 영상·소리 클립, 연결이 없으면 클립 하나)마다 새 연결로 바꾼다. 같은
            // 카메라가 여러 번 나와도 조각마다 따로 연결된다.
            let mut new_links: HashMap<(Option<LinkId>, Option<ClipId>, LinkId), LinkId> = HashMap::new();
            let mut made = Vec::new();
            for (outer, kind, index) in &targets {
                let nested = inner(outer.asset).expect("checked above");
                let source = nested.multicam.as_ref().expect("checked above");
                let angle = shown_angle(outer, nested).expect("checked above");
                if !outer.pace.is_normal() || outer.remap.is_some() || nested.frame_rate() != rate {
                    return Err(EditError::NotFlattenable);
                }
                let lanes: Vec<&Track> = match kind {
                    TrackKind::Video => nested
                        .video
                        .iter()
                        .filter(|t| t.id == source.cameras[angle].video)
                        .collect(),
                    TrackKind::Audio => nested.audio.iter().filter(|t| source.heard(angle, t.id)).collect(),
                };
                let first = SeqFrame(rate.tick_to_frame(outer.source_in));
                let last = SeqFrame(first.0 + outer.frames);
                // 바깥 클립 자리를 비운다.
                let track = seq.track_of(outer.id)?;
                seq.unlocked(track)?;
                let lane = seq.track_mut(track).expect("found");
                lane.remove(outer.id);
                lane.transitions
                    .retain(|t| t.from != Some(outer.id) && t.to != Some(outer.id));
                for (k, from) in lanes.into_iter().enumerate() {
                    let dest = match kind {
                        TrackKind::Video => track,
                        TrackKind::Audio => {
                            while seq.audio.len() <= index + k {
                                seq.add_track(TrackKind::Audio, ids);
                            }
                            seq.audio[index + k].id
                        }
                    };
                    seq.unlocked(dest)?;
                    let mut copy = from.clone();
                    copy.split(first, rate, ids, &mut split_links);
                    copy.split(last, rate, ids, &mut split_links);
                    let start = outer.start;
                    let end = SeqFrame(start.0 + outer.frames);
                    let mut pieces: Vec<Clip> = copy
                        .clips
                        .into_iter()
                        .filter(|c| first <= c.start && c.end() <= last)
                        .map(|mut c| {
                            c.id = ClipId(ids.fresh());
                            c.start = SeqFrame(start.0 + (c.start.0 - first.0));
                            let group = (outer.link, outer.link.is_none().then_some(outer.id));
                            c.link = c.link.map(|l| {
                                *new_links
                                    .entry((group.0, group.1, l))
                                    .or_insert_with(|| LinkId(ids.fresh()))
                            });
                            if c.effects == Effects::default() {
                                c.effects = outer.effects;
                            }
                            c.fx.extend(outer.fx.iter().cloned());
                            c
                        })
                        .collect();
                    let lane = seq.track_mut(dest).expect("listed");
                    lane.clear(start, end, rate, ids, &mut split_links);
                    pieces.sort_by_key(|c| c.start);
                    for piece in pieces {
                        made.push(piece.id);
                        lane.place(piece);
                    }
                }
            }
            Ok(made)
        })
    }

    /// 카메라 편집: 멀티 카메라 소스 시퀀스의 카메라 이름(비우면 그대로), 켜기(끈 카메라는 멀티 카메라 보기에 보이지
    /// 않는다, 하나는 켜 둔다), 오디오 설정을 바꾼다.
    pub(crate) fn edit_cameras(&mut self, cameras: &[(String, bool)], audio: MulticamAudio) -> Result<(), EditError> {
        let source = self.multicam.as_mut().ok_or(EditError::NotMulticam)?;
        if cameras.len() != source.cameras.len() || !cameras.iter().any(|(_, on)| *on) {
            return Err(EditError::NoSuchCamera);
        }
        let before = source.clone();
        for (camera, (name, on)) in source.cameras.iter_mut().zip(cameras) {
            if !name.trim().is_empty() {
                camera.name = name.trim().to_string();
            }
            camera.enabled = *on;
        }
        source.audio = audio;
        if *source == before {
            return Err(EditError::Unchanged);
        }
        Ok(())
    }

    pub(crate) fn clip_mut(&mut self, id: ClipId) -> Option<&mut Clip> {
        self.video
            .iter_mut()
            .chain(self.audio.iter_mut())
            .find_map(|t| t.clip_mut(id))
    }
}

/// 클립 ▸ 멀티 카메라 소스 시퀀스 만들기…: 원본 `items`(영상이 있는 것이 카메라, 고른 순서. 소리만 있는 것은 그 뒤에
/// 늘 들리는 소리로)를 `sync`로 시간을 맞춰 새 시퀀스에 놓는다. 카메라마다 비디오 트랙 하나와 오디오 트랙(들)을
/// 쓴다. 설정은 첫 카메라 원본을 따르고, 이름을 비우면 "<첫 카메라> 멀티캠"이다(FilmCraft와 같다). 시퀀스를
/// 돌려준다(부르는 쪽이 문서에 넣는다).
#[allow(clippy::too_many_arguments)]
pub(crate) fn create(
    assets: &[MediaAsset],
    marks: &BTreeMap<AssetId, Marks<Tick>>,
    markers: &BTreeMap<AssetId, Vec<Marker<Tick>>>,
    items: &[AssetId],
    name: &str,
    (sync, offset): (&SyncPoint, i64),
    audio: MulticamAudio,
    output: impl Fn(&MediaAsset) -> (crate::timeline::OutputSettings, u32),
    ids: &mut Ids,
) -> Result<Sequence, EditError> {
    let mut chosen: Vec<&MediaAsset> = Vec::new();
    for id in items {
        let asset = assets
            .iter()
            .find(|a| a.id == *id)
            .ok_or(EditError::UnknownAsset(*id))?;
        if matches!(asset.info.kind, MediaKind::Sequence | MediaKind::Graphic) {
            return Err(EditError::NoCameraClips);
        }
        if !chosen.iter().any(|a| a.id == asset.id) {
            chosen.push(asset);
        }
    }
    // 카메라(영상이 있는 것) 먼저, 그다음 소리만 있는 것(고른 순서는 그대로).
    chosen.sort_by_key(|a| a.info.video.is_none());
    let cameras = chosen.iter().filter(|a| a.info.video.is_some()).count();
    if cameras == 0 {
        return Err(EditError::NoCameraClips);
    }
    let (settings, sample_rate) = output(chosen[0]);
    let rate = settings.frame_rate;
    let starts = starts(&chosen, marks, markers, (sync, offset), rate)?;
    let name = match name.trim() {
        "" => tf!("{name} 멀티캠", name = chosen[0].name()),
        name => name.to_string(),
    };
    let mut seq = Sequence::new(name, settings, sample_rate, ids);
    seq.id = AssetId(ids.fresh());
    let mut list = Vec::new();
    let mut next_audio = 0;
    for (k, (asset, start)) in chosen.iter().zip(starts).enumerate() {
        let source = SourceRange {
            asset: asset.id,
            info: &asset.info,
            source_in: Tick(0),
            frames: asset.info.placement_frames(rate),
            channels: asset.channel_map.as_ref().map_or(&[], |m| m.clips.as_slice()),
        };
        let video = asset.info.video.is_some().then(|| {
            while seq.video.len() <= k {
                seq.add_track(TrackKind::Video, ids);
            }
            seq.video[k].id
        });
        let sound = asset.info.audio.is_some().then(|| {
            while seq.audio.len() <= next_audio {
                seq.add_track(TrackKind::Audio, ids);
            }
            seq.audio[next_audio].id
        });
        let made = seq.place(&source, start, (video, sound), false, false, ids)?;
        let heard: Vec<TrackId> = seq
            .audio
            .iter()
            .filter(|t| t.clips.iter().any(|c| made.contains(&c.id)))
            .map(|t| t.id)
            .collect();
        if let Some(last) = heard.last() {
            next_audio = seq.audio.iter().position(|t| t.id == *last).expect("listed") + 1;
        }
        if let Some(video) = video {
            list.push(Camera {
                name: asset.name().to_string(),
                video,
                audio: heard,
                enabled: true,
            });
        }
    }
    seq.video.truncate(cameras);
    seq.audio.truncate(next_audio.max(1));
    seq.multicam = Some(MulticamSource { cameras: list, audio });
    Ok(seq)
}

/// 원본마다의 기준점으로 놓을 자리(가장 이른 것이 0). 첫 원본이 아닌 것은 `offset`프레임 더 뒤다.
fn starts(
    chosen: &[&MediaAsset],
    marks: &BTreeMap<AssetId, Marks<Tick>>,
    markers: &BTreeMap<AssetId, Vec<Marker<Tick>>>,
    (sync, offset): (&SyncPoint, i64),
    rate: crate::time::FrameRate,
) -> Result<Vec<SeqFrame>, EditError> {
    let sources: Vec<SyncSource<'_>> = chosen
        .iter()
        .map(|a| {
            let marked = marks.get(&a.id).copied().unwrap_or_default();
            // 끝 표시는 그 프레임까지 든다.
            let frame = a.info.monitor_rate(rate).frame_to_tick(1);
            SyncSource {
                key: a.id.0,
                info: &a.info,
                timecode: a.start_timecode(),
                marks: (
                    marked.mark_in.unwrap_or(Tick(0)),
                    marked
                        .mark_out
                        .map_or_else(|| a.info.duration(), |t| Tick(t.0 + frame.0)),
                ),
                markers: markers
                    .get(&a.id)
                    .map_or_else(Vec::new, |list| list.iter().map(|m| (m.at, m.name.as_str())).collect()),
            }
        })
        .collect();
    crate::sync::placements(sync, offset, &sources, rate)
}

/// 클립 ▸ 클립 병합…: 원본 `items`(영상이 있는 것 하나까지와 소리만 있는 것 1–[`MAX_MERGED_AUDIO`]개)를 `sync`로 시간을
/// 맞춰 새 시퀀스에 놓고 모두 연결한다. 영상 클립(없으면 첫 소리 클립)이 기준이라 설정은 그것을 따르고, 이름을
/// 비우면 "<기준 클립> - 병합됨"이다. `remove_video_audio`면 영상 클립의 소리는 넣지 않는다(FilmCraft와 같다).
#[allow(clippy::too_many_arguments)]
pub(crate) fn merge(
    assets: &[MediaAsset],
    marks: &BTreeMap<AssetId, Marks<Tick>>,
    markers: &BTreeMap<AssetId, Vec<Marker<Tick>>>,
    items: &[AssetId],
    name: &str,
    (sync, offset): (&SyncPoint, i64),
    remove_video_audio: bool,
    output: impl Fn(&MediaAsset) -> (crate::timeline::OutputSettings, u32),
    ids: &mut Ids,
) -> Result<Sequence, EditError> {
    let mut chosen: Vec<&MediaAsset> = Vec::new();
    for id in items {
        let asset = assets.iter().find(|a| a.id == *id).ok_or(EditError::NotMergeable)?;
        if matches!(asset.info.kind, MediaKind::Sequence | MediaKind::Graphic) {
            return Err(EditError::NotMergeable);
        }
        if !chosen.iter().any(|a| a.id == asset.id) {
            chosen.push(asset);
        }
    }
    // 영상 클립이 맨 앞(기준), 소리 클립은 고른 순서대로.
    chosen.sort_by_key(|a| a.info.video.is_none());
    let videos = chosen.iter().filter(|a| a.info.video.is_some()).count();
    let sounds = chosen.len() - videos;
    if videos > 1 || !(1..=MAX_MERGED_AUDIO).contains(&sounds) || chosen.len() < 2 {
        return Err(EditError::NotMergeable);
    }
    let (settings, sample_rate) = output(chosen[0]);
    let rate = settings.frame_rate;
    let starts = starts(&chosen, marks, markers, (sync, offset), rate)?;
    let name = match name.trim() {
        "" => tf!("{name} - 병합됨", name = chosen[0].name()),
        name => name.to_string(),
    };
    let mut seq = Sequence::new(name, settings, sample_rate, ids);
    seq.id = AssetId(ids.fresh());
    let mut next_audio = 0;
    for (asset, start) in chosen.iter().zip(starts) {
        let source = SourceRange {
            asset: asset.id,
            info: &asset.info,
            source_in: Tick(0),
            frames: asset.info.placement_frames(rate),
            channels: asset.channel_map.as_ref().map_or(&[], |m| m.clips.as_slice()),
        };
        let video = asset.info.video.is_some().then(|| seq.video[0].id);
        let heard = asset.info.audio.is_some() && !(video.is_some() && remove_video_audio);
        let sound = heard.then(|| {
            while seq.audio.len() <= next_audio {
                seq.add_track(TrackKind::Audio, ids);
            }
            seq.audio[next_audio].id
        });
        let made = seq.place(&source, start, (video, sound), false, false, ids)?;
        if let Some(last) = seq
            .audio
            .iter()
            .rposition(|t| t.clips.iter().any(|c| made.contains(&c.id)))
        {
            next_audio = last + 1;
        }
    }
    seq.video.truncate(1);
    seq.audio.truncate(next_audio.max(1));
    // 한 클립처럼 함께 움직이게 모두 한 묶음으로 연결한다.
    let link = Some(LinkId(ids.fresh()));
    for clip in seq
        .video
        .iter_mut()
        .chain(seq.audio.iter_mut())
        .flat_map(|t| t.clips.iter_mut())
    {
        clip.link = link;
    }
    seq.merged = true;
    Ok(seq)
}
