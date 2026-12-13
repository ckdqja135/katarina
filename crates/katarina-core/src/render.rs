//! 재생과 내보내기가 읽는 렌더 계획.
//!
//! - **영상**: 보이는 비디오 트랙을 위에서부터 펼쳐, 구간([`Segment`])이 빈틈 없이 이어지는
//!   목록으로 만든다. 위 트랙의 클립이 아래 트랙을 가리고, 클립이 없는 자리는 간격(검은
//!   화면) 구간이다.
//! - **소리**: 들리는 오디오 트랙마다 같은 방식의 구간 목록(간격은 무음)을 만든다. 재생과
//!   내보내기는 트랙들을 더해 섞는다. 음소거·솔로·트랙 끄기를 반영한다.
//! - **페이드**: 전환이 걸친 구간은 따로 나누고 페이드([`Fade`])를 단다. 영상은 검정에서
//!   나타나거나 검정으로 사라지고(선형), 소리는 무음에서 커지거나 무음으로 줄어든다(전환 종류의 곡선,
//!   [`AudioCurve`]).
//!   맨 위에 보이는 클립의 전환만 영상에 반영한다.
//! - **섞기**: 두 클립 사이의 교차 디졸브·크로스페이드는 구간 하나([`Mix`])로 만든다. 나가는 클립은
//!   끝 뒤로, 들어오는 클립은 시작 앞으로 원본을 이어 읽어 전환 동안 둘을 겹쳐 섞는다.
//! - **겹쳐 그리기**: 맨 위 클립이 화면을 다 가리지 않으면(모션·불투명도를 바꿨거나, 화면 비율이
//!   다르거나, 투명한 부분이 있거나, 투명해지는 페이드 중이면) 그 아래 트랙의 클립을 화면을 다 가리는
//!   클립이 나올 때까지 모아 층([`Stack`])으로 겹쳐 그린다. 다 가리는 클립 하나만 보이면 지금처럼
//!   그 클립만 그린다.
//! - **볼륨**: 소리 구간은 클립의 게인·볼륨·채널 볼륨·패너([`Effects`])를 갖는다.
//! - **키프레임**: 시간에 따라 바뀌는 클립은 [`Animation`]을 가리킨다(원본 프레임마다의 값). 영상의
//!   모양이나 불투명도가 바뀌는 클립은 언제나 겹쳐 그린다.
//! - **속도**: 원본을 1:1이 아니게 읽는 클립(속도·역방향·프레임 고정)의 구간은 원본 프레임 대신 클립
//!   시간(클립 시작부터의 프레임)으로 세고 [`Timing`]을 갖는다. 페이드·섞기·키프레임의 자리도 그
//!   클립 시간이다.
//! - **중첩**: 원본이 다른 시퀀스인 클립은 그 시퀀스의 계획([`RenderPlan::nests`])을 그린 결과를 원본으로
//!   읽는다. 그 시퀀스의 크기·프레임 레이트·길이를 가진 영상과 스테레오 소리가 든 파일처럼 다룬다. 안에
//!   놓인 시퀀스는 클립이 없는 곳과 화면을 다 가리지 않는 곳이 검정이 아니라 투명해서
//!   ([`RenderPlan::transparent`]) 바깥 시퀀스의 아래 트랙이 비친다.
//! - **마스크·혼합 모드**: 불투명도의 마스크(활성인 것)가 있거나 혼합 모드가 보통이 아닌 클립은 화면을 다
//!   가리지 않으므로 언제나 겹쳐 그린다. 층의 마스크는 [`Stack::masks`]에 한 번씩 담기고 층이 그 번호를 가리킨다.
//! - **효과**: 클립에 켜져 있는 효과들은 [`RenderPlan::looks`]에 한 번씩 담기고 구간과 층이 그 번호를
//!   가리킨다. 효과가 있는 클립은 화면을 다 가릴 때만 혼자 그리고, 아니면 겹쳐 그린다(효과가 투명한 곳을
//!   만들 수 있다).
//! - **소스 위치**는 시퀀스의 프레임 격자로 센다: 소스 시각을 시퀀스의 한 프레임 길이로
//!   나눈 번호다. 프레임 레이트가 시퀀스와 같은 원본은 이것이 곧 소스 프레임 번호이고,
//!   다른 원본은 디코더가 시퀀스 프레임 레이트로 맞춘 뒤(fps 변환) 같은 번호로 고른다.

use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;

use crate::effects::{Effects, Property, TimeInterpolation};
use crate::fx::{Fx, FxKind};
use crate::mask::{Mask, MaskMode};
use crate::model::{AssetId, ClipId, MediaAsset};
use crate::speed::{FULL_SPEED, Pace};
use crate::time::{FrameRate, SeqFrame, SrcFrame, Tick};
use crate::timeline::{Clip, Lane, LaneKey, OutputSettings, Sequence, Track, TrackChannels, TransitionKind};

/// 시퀀스의 한 구간: 원본에서 연속으로 이어지는 내용이거나 간격.
///
/// 나누기만 하고 지우지 않은 이웃 클립은 한 구간으로 합쳐지므로, 구간 경계는 실제로
/// 내용이 건너뛰는 지점이다.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Segment {
    /// 원본. `None`이면 간격(영상은 검은 화면, 소리는 무음).
    pub asset: Option<AssetId>,
    /// 원본 안의 위치(시퀀스 프레임 격자). 간격이면 0부터 길이만큼.
    pub src_in: SrcFrame,
    pub src_out: SrcFrame,
    pub seq_start: SeqFrame,
    /// 이 구간에 걸친 페이드. 구간이 페이드 중간에서 시작할 수도 있다(재생 위치에서 자른 구간).
    pub fade: Option<Fade>,
    /// 이 구간(나가는 클립)에 들어오는 클립을 겹쳐 섞는다(교차 디졸브·크로스페이드).
    pub mix: Option<Mix>,
    /// 클립의 고정 효과. 영상 구간은 겹쳐 그리지 않으면 언제나 기본값이고, 소리 구간은 볼륨을 쓴다.
    pub effects: Effects,
    /// 겹쳐 그리는 구간이면 [`RenderPlan::stacks`]의 번호. 이때 `asset`·`src_in`은 맨 위 층의 것이다.
    pub stack: Option<usize>,
    /// 클립의 키프레임([`RenderPlan::animations`]의 번호). 영상 구간은 겹쳐 그리는 층에만 있다.
    pub animation: Option<usize>,
    /// 원본을 1:1이 아니게 읽으면 그 시간. 이때 `src_in`·`src_out`은 클립 시간이다.
    pub timing: Option<Timing>,
    /// 클립에 켜져 있는 효과들([`RenderPlan::looks`]의 번호). 영상 구간은 비디오 효과, 소리 구간은 오디오 효과다.
    pub fx: Option<usize>,
    /// 같은 클립에서 이 구간 앞에 있는 길이(`src_in`과 같은 단위). 소리 효과가 클립의 앞부분을 먼저 듣는 데
    /// 쓴다(그보다 앞은 클립 밖이다).
    pub lead: i64,
    /// 리믹스한 소리 클립이면 [`RenderPlan::remixes`]의 번호. `src_in`·`src_out`은 1:1로 읽는 클립처럼 원본
    /// 프레임으로 세고, 그 원본 시각에서 리믹스의 `anchor`를 뺀 자리를 리믹스의 출력에서 읽는다.
    pub remix: Option<usize>,
}

/// 원본을 1:1이 아니게 읽는 클립(속도·역방향·프레임 고정, 시간 보간)의 시간: 클립 시간 `t`(클립 시작부터의
/// 프레임)에 보이는 원본 시각을 클립과 같은 식으로 구한다.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Timing {
    pub source_in: Tick,
    pub frames: i64,
    pub pace: Pace,
    /// 원본 장 사이의 시각을 그리는 방법(프레임 고정이면 쓰지 않는다).
    pub interpolation: TimeInterpolation,
}

impl Timing {
    /// 클립의 시간. 원본을 1:1로 읽으면 `None`. 시간 보간을 켠 클립은 속도가 100%여도 이 시간으로 읽는다(원본의
    /// 프레임 레이트가 시퀀스와 다르면 사이 장을 그린다).
    pub fn of(clip: &Clip) -> Option<Self> {
        let interpolation = clip.effects.interpolation;
        (!clip.pace.is_normal() || !interpolation.is_sampling()).then_some(Self {
            source_in: clip.source_in,
            frames: clip.frames,
            pace: clip.pace,
            interpolation,
        })
    }

    /// 클립의 `at` 자리가 든 구간의 시간: 시간 다시 매기기를 쓰면 그 자리가 든 조각([`Clip::remap_run`])의 속도로
    /// 읽는 시간(그 조각 안에서 클립과 같은 원본 시각이 나온다), 아니면 [`Timing::of`].
    pub fn at(clip: &Clip, at: SeqFrame, rate: FrameRate) -> Option<Self> {
        let Some(run) = clip.remap_run(at.0 - clip.start.0, rate) else {
            return Self::of(clip);
        };
        let pace = Pace {
            speed: run.speed,
            reverse: run.reverse,
            hold: run.hold.then_some(run.source),
            ..Pace::default()
        };
        // [`Timing::source_at`]이 조각의 첫 프레임에서 `run.source`를 내게 한다.
        let before = |frames: i64| pace.scale(rate.frame_to_tick(frames)).0;
        let source_in = if run.reverse {
            run.source.0 - before(clip.frames) + before(run.from + 1)
        } else {
            run.source.0 - before(run.from)
        };
        Some(Self {
            source_in: Tick(source_in),
            frames: clip.frames,
            pace,
            interpolation: clip.effects.interpolation,
        })
    }

    /// 클립 시간 `t`에 보이는 원본 시각(클립 밖도 같은 식으로 잇는다).
    pub fn source_at(&self, t: i64, rate: FrameRate) -> Tick {
        if let Some(hold) = self.pace.hold {
            return hold;
        }
        if self.pace.reverse {
            let span = self.pace.scale(rate.frame_to_tick(self.frames));
            Tick(self.source_in.0 + span.0 - self.pace.scale(rate.frame_to_tick(t + 1)).0)
        } else {
            Tick(self.source_in.0 + self.pace.scale(rate.frame_to_tick(t)).0)
        }
    }

    /// 원본 시각 `at`이 보이는 클립 시간(가장 가까운 프레임). 프레임 고정이면 0.
    pub fn time_of(&self, at: Tick, rate: FrameRate) -> i64 {
        if self.pace.hold.is_some() {
            return 0;
        }
        let step = rate.frame_to_tick(1).0 as f64 * f64::from(self.pace.speed) / f64::from(FULL_SPEED);
        let t = if self.pace.reverse {
            let end = self.source_in.0 + self.pace.scale(rate.frame_to_tick(self.frames)).0;
            (end - at.0) as f64 / step - 1.0
        } else {
            (at.0 - self.source_in.0) as f64 / step
        };
        t.round() as i64
    }

    /// 속도(1이 100%).
    pub fn speed(&self) -> f64 {
        f64::from(self.pace.speed) / f64::from(FULL_SPEED)
    }
}

/// 클립의 시퀀스 위치 `at`을 구간이 세는 자리로: 원본을 1:1로 읽으면 원본 프레임, 아니면 클립 시간.
fn clip_time(clip: &Clip, at: SeqFrame, rate: FrameRate) -> i64 {
    if clip.pace.is_normal() && clip.remap.is_none() {
        rate.tick_to_frame(clip.source_at(at, rate))
    } else {
        at.0 - clip.start.0
    }
}

/// 클립의 키프레임을 원본 프레임(시퀀스 프레임 격자)으로 센 것: 속성마다 (원본 프레임, 값). 그 사이는
/// 선형으로 바뀌고, 첫 키프레임 앞은 첫 값, 마지막 뒤는 마지막 값이다.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Animation {
    pub keys: Vec<(Property, Vec<FrameKey>)>,
}

/// 원본 프레임(시퀀스 프레임 격자)과 그 키프레임의 값(0.1 단위, 위치는 (x, y), 나머지는 (값, 0)).
pub type FrameKey = (i64, (i32, i32));

impl Animation {
    /// 속성의 키프레임(없으면 비어 있다).
    pub fn of(&self, p: Property) -> &[FrameKey] {
        self.keys
            .iter()
            .find(|(q, _)| *q == p)
            .map_or(&[], |(_, k)| k.as_slice())
    }

    /// 영상의 모양이나 불투명도가 바뀌는지.
    pub fn changes_picture(&self) -> bool {
        self.keys.iter().any(|(p, _)| p.is_picture())
    }
}

/// 곧지 않은 키프레임 구간 하나에 넣는 점의 최대 수.
const MAX_EASED_POINTS: i64 = 240;

/// 계획을 만드는 동안 클립마다 한 번씩 만든 [`Animation`]과 효과 목록.
struct Animations<'a> {
    list: Vec<Animation>,
    by_clip: HashMap<(ClipId, bool), usize>,
    rate: FrameRate,
    /// 클립들에 켜져 있는 효과 목록(같은 목록은 한 번만 담는다)과 그 시계([`RenderPlan::clocks`]), 클립의 정보
    /// ([`RenderPlan::stamps`]).
    looks: Vec<Vec<Fx>>,
    clocks: Vec<Option<Timing>>,
    stamps: Vec<Option<Arc<Stamp>>>,
    /// 원본들과 시퀀스 이름([`Stamp`]을 만드는 데 쓴다).
    assets: &'a [MediaAsset],
    sequence: &'a str,
    /// 원본 채널을 골라 읽는 소리 클립의 원본: (원본, 고른 채널) → 계획 안에서만 쓰는 번호([`PICKED_SOURCE`]부터).
    picks: Vec<(AssetId, Vec<u16>)>,
    /// 시퀀스의 비디오 트랙 수(효과가 고른 트랙이 있는지 본다).
    video_tracks: usize,
    /// 리믹스한 소리 클립들의 리믹스(같은 것은 한 번만 담는다, [`RenderPlan::remixes`]).
    remixes: Vec<crate::remix::Remix>,
}

/// 클립 시간(클립 시작부터의 초, FilmCraft의 `cx.seconds`)으로 움직이거나 클립의 앞뒤 장을 읽는(에코) 효과인지.
fn clocked(kind: FxKind) -> bool {
    use FxKind::*;
    matches!(
        kind,
        CameraShake | Wiggle | Grow | Shrink | Move | Spin | WaveWarp | StrobeLight | PosterizeTime | LightLeaks | Echo
    )
}

/// 클립의 정보를 글자로 그리거나(이름·시간) 클립의 장들을 미리 분석하는(워프 안정기·자동 리프레임·자동 정렬)
/// 효과인지([`Stamp`]). 이 효과들도 클립 시계를 받는다.
fn stamped(kind: FxKind) -> bool {
    matches!(
        kind,
        FxKind::ClipName
            | FxKind::Timecode
            | FxKind::MetadataBurnIn
            | FxKind::WarpStabilizer
            | FxKind::AutoReframe
            | FxKind::AutoAlign
    )
}

/// 클립의 정보를 글자로 그리는 효과(클립 이름, 타임코드, 메타데이터 및 타임코드 번인)가 읽는 그 클립의 이름들과
/// 시간. 분석하는 효과는 그 클립의 장들([`clip_frames`])을 읽는다.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stamp {
    /// 타임라인에 보이는 클립 이름([`Clip::label`]), 원본(프로젝트 항목)의 이름, 시퀀스 이름.
    pub clip_name: String,
    pub file_name: String,
    pub sequence_name: String,
    /// 클립: 시퀀스 위치와 원본 시각([`Clip::source_at`])을 센다.
    pub clip: Clip,
    /// 원본의 프레임 레이트(영상이 없으면 시퀀스의 것). 미디어 시간을 프레임으로 셀 때 쓴다.
    pub source_rate: FrameRate,
}

/// 원본 채널을 골라 읽는 소리([`Clip::channels`])의 원본 번호가 시작하는 곳. 계획은 그 원본을 이 번호의 원본으로
/// 따로 담고, 그 [`MediaAsset::channel_map`]의 첫 클립에 고른 채널을 둔다(영상은 없다). 프로젝트의 번호(작은
/// 수)나 그래픽의 번호(맨 위 비트)와 겹치지 않는다.
pub const PICKED_SOURCE: u64 = 1 << 62;

impl Animations<'_> {
    /// 소리 클립의 리믹스 번호(재생에 쓰는 리믹스가 없으면 `None`).
    fn remix(&mut self, clip: &Clip) -> Option<usize> {
        let remix = clip.active_remix()?;
        Some(self.remixes.iter().position(|r| r == remix).unwrap_or_else(|| {
            self.remixes.push(remix.clone());
            self.remixes.len() - 1
        }))
    }

    /// 소리 클립이 읽는 원본: 원본 채널을 고른 클립이면 그 고름을 담은 원본의 번호.
    fn audio_source(&mut self, clip: &Clip) -> AssetId {
        let asset = clip.source(self.rate);
        if clip.channels.is_empty() {
            return asset;
        }
        let key = (asset, clip.channels.clone());
        let index = self.picks.iter().position(|p| *p == key).unwrap_or_else(|| {
            self.picks.push(key);
            self.picks.len() - 1
        });
        AssetId(PICKED_SOURCE + index as u64)
    }

    /// 고른 채널을 담은 원본들(원본 정보는 원래 것에서 영상만 뺀다).
    fn picked_sources(&self, assets: &[MediaAsset]) -> Vec<MediaAsset> {
        self.picks
            .iter()
            .enumerate()
            .filter_map(|(i, (asset, channels))| {
                let original = assets.iter().find(|a| a.id == *asset)?;
                Some(MediaAsset {
                    id: AssetId(PICKED_SOURCE + i as u64),
                    info: crate::model::MediaInfo {
                        video: None,
                        ..original.info.clone()
                    },
                    name: None,
                    channel_map: Some(crate::model::ChannelMap {
                        format: crate::model::AudioChannels::Adaptive,
                        clips: vec![channels.clone()],
                    }),
                    timecode: None,
                    tape_name: None,
                    color_space: None,
                    subclip: None,
                    offline: original.offline,
                    proxy: None,
                })
            })
            .collect()
    }

    /// 클립에 켜져 있는 효과들의 번호. 없으면 `None`. 클립 시간으로 움직이거나 클립의 정보를 그리는 효과가
    /// 있으면 클립마다 따로 담아(그 클립의 시계·정보와 함께) 다른 클립의 구간과 합쳐지지 않게 한다.
    fn fx(&mut self, clip: &Clip) -> Option<usize> {
        let mut active = clip.active_fx();
        for fx in &mut active {
            fx.forget_missing_track(self.video_tracks);
        }
        if active.is_empty() {
            return None;
        }
        let stamp = active.iter().any(|f| stamped(f.kind)).then(|| {
            let asset = self.assets.iter().find(|a| a.id == clip.asset);
            let clip_name = clip.label(asset);
            Arc::new(Stamp {
                file_name: asset.map_or_else(|| clip_name.clone(), MediaAsset::name),
                clip_name,
                sequence_name: self.sequence.to_string(),
                clip: clip.clone(),
                source_rate: asset
                    .filter(|a| a.info.video.is_some())
                    .map_or(self.rate, |a| a.info.frame_rate),
            })
        });
        // 사진처럼 그림이 한 장뿐인 원본은 효과의 키프레임도 시계의 격자(장마다 그 원본 시각)를 지나야 움직인다.
        let one_picture = self.assets.iter().find(|a| a.id == clip.asset).is_some_and(|a| {
            matches!(
                a.info.kind,
                crate::model::MediaKind::Still | crate::model::MediaKind::Graphic | crate::model::MediaKind::Synthetic
            )
        });
        let clock = active
            .iter()
            .any(|f| clocked(f.kind) || stamped(f.kind) || (one_picture && f.has_keys()))
            .then_some(Timing {
                source_in: clip.source_in,
                frames: clip.frames,
                pace: clip.pace,
                interpolation: TimeInterpolation::FrameSampling,
            });
        let found = (self.looks.iter().zip(&self.clocks).zip(&self.stamps))
            .position(|((l, c), s)| *l == active && *c == clock && *s == stamp);
        Some(found.unwrap_or_else(|| {
            self.looks.push(active);
            self.clocks.push(clock);
            self.stamps.push(stamp);
            self.looks.len() - 1
        }))
    }

    /// 클립의 키프레임 번호. `picture`면 영상(모양·불투명도), 아니면 소리(볼륨·채널 볼륨·패너)의 키프레임만 센다.
    fn index(&mut self, clip: &Clip, picture: bool) -> Option<usize> {
        // 프레임 고정 클립은 한 시각만 보이므로 키프레임도 그 시각의 값에 멈춘다(구간의 고정 효과).
        if clip.pace.hold.is_some() {
            return None;
        }
        let rate = self.rate;
        let timing = Timing::of(clip);
        // 시간 다시 매기기면 클립 시간으로 센다(클립과 같은 식).
        let remapped = clip.remap.is_some();
        let frame = |at: Tick| {
            if remapped {
                clip.key_frame(at, rate).0 - clip.start.0
            } else {
                timing.map_or_else(|| rate.tick_to_frame(at), |t| t.time_of(at, rate))
            }
        };
        let source = |f: i64| {
            if remapped {
                clip.source_at(SeqFrame(clip.start.0 + f), rate)
            } else {
                timing.map_or_else(|| rate.frame_to_tick(f), |t| t.source_at(f, rate))
            }
        };
        let keys: Vec<(Property, Vec<FrameKey>)> = Property::ALL
            .into_iter()
            .filter(|p| if picture { p.is_picture() } else { p.is_audio() })
            .filter(|p| !clip.keyframes.of(*p).is_empty())
            .map(|p| {
                let all = clip.keyframes.of(p);
                let mut keys: Vec<FrameKey> = all.iter().map(|k| (frame(k.at), k.value)).collect();
                // 곧지 않은 구간(홀드, 시간 곡선)은 프레임마다의 값을 점으로 더해 선형 식이 따라가게 한다. 긴
                // 구간은 점을 솎는다(식이 너무 깊어지지 않게).
                for pair in all.windows(2) {
                    let (a, b) = (&pair[0], &pair[1]);
                    if crate::keyframe::is_linear(a.interp, b.interp) {
                        continue;
                    }
                    let (fa, fb) = (frame(a.at), frame(b.at));
                    let (lo, hi) = (fa.min(fb), fa.max(fb));
                    let step = ((hi - lo) / MAX_EASED_POINTS).max(1);
                    let mut f = lo + 1;
                    while f < hi {
                        // 홀드는 다음 키프레임 바로 앞 프레임까지 앞 값이어야 한다.
                        let at = if a.interp == crate::keyframe::Interp::Hold {
                            f.min(hi - 1)
                        } else {
                            f
                        };
                        if let Some((x, y)) = clip.keyframes.value_at(p, source(at)) {
                            keys.push((at, (x.round() as i32, y.round() as i32)));
                        }
                        f = if f + step >= hi && f < hi - 1 { hi - 1 } else { f + step };
                    }
                }
                // 역방향이면 클립 시간의 순서가 원본과 거꾸로다.
                keys.sort_by_key(|k| k.0);
                keys.dedup_by_key(|k| k.0);
                (p, keys)
            })
            .collect();
        if keys.is_empty() {
            return None;
        }
        let list = &mut self.list;
        Some(*self.by_clip.entry((clip.id, picture)).or_insert_with(|| {
            list.push(Animation { keys });
            list.len() - 1
        }))
    }
}

/// 겹쳐 그리는 구간의 층들(아래부터 위로).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stack {
    pub layers: Vec<Layer>,
    /// 맨 아래 층이 화면을 다 가린다(그 아래 검은 바탕이 보이지 않는다).
    pub covered: bool,
    /// 층들의 불투명도 마스크 목록([`Layer::masks`]·[`Layer::incoming_masks`]가 가리킨다. 같은 목록은 한 번만).
    pub masks: Vec<Vec<Mask>>,
    /// 층의 효과가 읽는 비디오 트랙([`Fx::track`])마다 그 트랙만 그린 층([`RenderPlan::stacks`]의 번호, 투명한 바탕에
    /// 그린다). 그 자리가 비었거나 지금 그리고 있는 트랙을 다시 읽으면(순환) `None`: 투명한 화면이다. 시퀀스에
    /// 없는 트랙은 들어 있지 않다(그 효과는 아무것도 하지 않는다).
    pub tracks: Vec<(usize, Option<usize>)>,
}

/// 겹쳐 그리는 한 층: 보이는 클립 하나.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layer {
    pub asset: AssetId,
    /// 이 층의 원본 위치에서 구간(맨 위 층)의 원본 위치를 뺀 값. 구간을 잘라도 그대로다.
    pub shift: i64,
    pub fade: Option<Fade>,
    pub mix: Option<Mix>,
    pub effects: Effects,
    pub animation: Option<usize>,
    pub timing: Option<Timing>,
    pub fx: Option<usize>,
    /// 불투명도의 마스크([`Stack::masks`]의 번호). 활성 마스크가 없으면 `None`.
    pub masks: Option<usize>,
    /// 섞는 층이면 들어오는 클립의 불투명도 마스크([`Stack::masks`]의 번호).
    pub incoming_masks: Option<usize>,
}

impl Layer {
    /// 구간 `segment`가 시작하는 자리에서 이 층의 원본 위치.
    pub fn src_in(&self, segment: &Segment) -> SrcFrame {
        SrcFrame(segment.src_in.0 + self.shift)
    }
}

/// 두 클립 사이의 교차 디졸브·크로스페이드. 구간의 원본이 나가는 클립이고, 전환 시작에서 0번째,
/// `frames`프레임 동안 나가는 클립에서 들어오는 클립으로 바뀐다. 위치는 원본 쪽 프레임(시퀀스
/// 프레임 격자)이라 구간을 잘라도 그대로다. 들어오는 쪽은 클립 시작보다 앞이라 0보다 작을 수
/// 있고, 원본에 없는 프레임은 끝 프레임(소리는 무음)으로 채운다.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mix {
    /// 들어오는 클립의 원본.
    pub asset: AssetId,
    /// 전환이 시작하는 자리의 나가는 클립 원본 위치.
    pub from: SrcFrame,
    /// 전환이 시작하는 자리의 들어오는 클립 원본 위치.
    pub to: SrcFrame,
    pub frames: i64,
    /// 들어오는 클립의 고정 효과(겹쳐 그리는 층의 모션·불투명도, 소리의 볼륨).
    pub incoming: Effects,
    /// 들어오는 클립의 키프레임([`RenderPlan::animations`]의 번호).
    pub incoming_animation: Option<usize>,
    /// 들어오는 클립이 원본을 1:1이 아니게 읽으면 그 시간(`to`는 그 클립 시간).
    pub incoming_timing: Option<Timing>,
    /// 들어오는 클립에 켜져 있는 효과들([`RenderPlan::looks`]의 번호).
    pub incoming_fx: Option<usize>,
    /// 소리를 섞는 곡선(오디오 전환의 종류).
    pub curve: AudioCurve,
}

impl Mix {
    /// 구간이 전환 시작에서 몇 프레임 뒤에서 시작하는지.
    pub fn offset(&self, segment: &Segment) -> i64 {
        segment.src_in.0 - self.from.0
    }
}

/// 페이드: 검정·무음에서 나타나거나(`out`이 아니면) 검정·무음으로 사라진다. 위치는 원본 쪽
/// 프레임(시퀀스 프레임 격자)이라 구간을 잘라도 그대로다. `start`에서 0번째, `frames`프레임 동안
/// 이어진다(FFmpeg의 `fade`·`afade`와 같은 계산).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fade {
    pub out: bool,
    pub start: SrcFrame,
    pub frames: i64,
    /// 검정을 거친다(검정으로 물들이기). 아니면 투명해져 아래 트랙이 비친다(맨 아래면 검정).
    pub black: bool,
    /// 소리 페이드의 곡선(오디오 전환의 종류).
    pub curve: AudioCurve,
}

/// 소리 페이드·크로스페이드의 곡선(FilmCraft `crates/render/src/transitions.rs`의 `audio_gains`). 진행 `p`에서
/// (나가는 쪽, 들어오는 쪽)의 크기다. 영상 전환은 기본값(일정 파워)을 갖지만 쓰지 않는다.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AudioCurve {
    /// 일정 파워: (cos pπ/2, sin pπ/2).
    #[default]
    ConstantPower,
    /// 일정 게인: (1 − p, p).
    ConstantGain,
    /// 지수 페이드: ((1 − p)³, 1 − (1 − p)³).
    Exponential,
}

/// 구간의 오디오 샘플 범위.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AudioSpan {
    /// 소스에서 읽기 시작할 샘플(원본의 샘플 레이트).
    pub src_start: i64,
    /// 소스에서 읽을 샘플 수(원본의 샘플 레이트).
    pub src_len: i64,
    /// 출력에서 이 구간이 시작하는 샘플(시퀀스의 샘플 레이트).
    pub out_start: i64,
    /// 출력 샘플 수(시퀀스의 샘플 레이트).
    pub out_len: i64,
}

impl Segment {
    /// 간격 구간.
    pub fn gap(seq_start: SeqFrame, frames: i64) -> Self {
        Self {
            asset: None,
            src_in: SrcFrame(0),
            src_out: SrcFrame(frames),
            seq_start,
            fade: None,
            mix: None,
            effects: Effects::default(),
            stack: None,
            animation: None,
            timing: None,
            fx: None,
            lead: 0,
            remix: None,
        }
    }

    pub fn is_gap(&self) -> bool {
        self.asset.is_none()
    }

    /// 구간 길이(프레임).
    pub fn frames(&self) -> i64 {
        self.src_out.0 - self.src_in.0
    }

    pub fn seq_end(&self) -> SeqFrame {
        SeqFrame(self.seq_start.0 + self.frames())
    }

    /// 이 구간의 오디오 범위.
    ///
    /// 출력 쪽 시작·끝은 **시퀀스** 프레임 경계를 샘플로 바꾼 값이고, 길이는 그 차이다.
    /// 따라서 구간 길이의 합은 항상 시퀀스 끝 경계의 샘플 위치와 같고, 컷이 많아져도 영상과
    /// 오디오가 벌어지지 않는다. 소스 쪽 시작은 소스 프레임 경계를 따로 반올림하므로 컷
    /// 하나에서 소스 오디오가 최대 1샘플 겹치거나 빠질 수 있다(누적되지 않음).
    ///
    /// 원본과 시퀀스의 샘플 레이트가 같으면 소스에서 출력 길이만큼 정확히 읽는다. 다르면
    /// 소스 구간을 읽어 변환한 뒤 출력 길이에 맞춘다.
    pub fn audio_span(&self, frame_rate: FrameRate, source_rate: u32, output_rate: u32) -> AudioSpan {
        let out_start = frame_rate.sample_at_frame(self.seq_start.0, output_rate);
        let out_end = frame_rate.sample_at_frame(self.seq_end().0, output_rate);
        let src_start = frame_rate.sample_at_frame(self.src_in.0, source_rate);
        let src_len = if source_rate == output_rate {
            out_end - out_start
        } else {
            frame_rate.sample_at_frame(self.src_out.0, source_rate) - src_start
        };
        AudioSpan {
            src_start,
            src_len,
            out_start,
            out_len: out_end - out_start,
        }
    }
}

/// 들리는 오디오 트랙 하나: 구간들(간격 포함)과 그 트랙의 믹서.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AudioLane {
    pub segments: Vec<Segment>,
    pub strip: TrackStrip,
    /// 트랙의 소리가 믹스 전에 지나는 서브믹스 줄(차례대로). 서브믹스의 페이더·팬·음소거는 선형이라 트랙마다 이어
    /// 거는 것이 더한 뒤 거는 것과 같다.
    pub route: Vec<TrackStrip>,
}

/// 계획에 담는 믹서 줄(FilmCraft `crates/render/src/mixer.rs`의 트랙 스트립): 모노 트랙인지, 페이더, 팬과 자동화를
/// 읽는 줄의 키프레임(끔이면 비어 있다). 키프레임 시각은 계획의 처음(0)부터 잰 틱이다(계획을 자르면 함께 옮긴다).
/// 믹스(마스터)는 페이더만 쓴다.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TrackStrip {
    /// 모노 트랙: (L + R) / 2를 −3 dB 법칙으로 팬한다. 아니면 밸런스(가운데는 그대로).
    pub mono: bool,
    /// 0.1 dB(−96 dB 이하는 무음).
    pub volume: i32,
    /// 0.1 단위(±1000).
    pub pan: i32,
    pub volume_keys: Vec<LaneKey>,
    pub pan_keys: Vec<LaneKey>,
    /// 음소거 키프레임(0·1, 홀드). 고정 음소거인 트랙은 계획에 들어오지 않는다.
    pub mute_keys: Vec<LaneKey>,
}

impl TrackStrip {
    /// 오디오 트랙의 믹서.
    pub fn of(track: &Track) -> Self {
        let read = |lane: Lane| {
            if track.reads_lane(lane) {
                track.lanes.of(lane).to_vec()
            } else {
                Vec::new()
            }
        };
        Self {
            mono: track.channels == TrackChannels::Mono,
            volume: track.volume,
            pan: track.pan,
            volume_keys: read(Lane::Volume),
            pan_keys: read(Lane::Pan),
            mute_keys: read(Lane::Mute),
        }
    }

    /// 시퀀스의 믹스 트랙(페이더만).
    pub fn mix(sequence: &Sequence) -> Self {
        let mix = sequence.mix();
        Self {
            volume: mix.volume,
            volume_keys: if mix.automation.reads() {
                mix.lanes.clone()
            } else {
                Vec::new()
            },
            ..Self::default()
        }
    }

    /// 키프레임이 있는지(표본마다 계산해야 하는지).
    pub fn animated(&self) -> bool {
        !(self.volume_keys.is_empty() && self.pan_keys.is_empty() && self.mute_keys.is_empty())
    }

    /// 계획의 처음을 `by`틱 뒤로 옮긴 것(키프레임 시각에서 뺀다).
    pub fn shifted(&self, by: Tick) -> Self {
        let shift = |keys: &[LaneKey]| {
            keys.iter()
                .map(|k| LaneKey {
                    at: Tick(k.at.0 - by.0),
                    value: k.value,
                })
                .collect()
        };
        Self {
            volume_keys: shift(&self.volume_keys),
            pan_keys: shift(&self.pan_keys),
            mute_keys: shift(&self.mute_keys),
            ..*self
        }
    }
}

/// 내보내기나 미리보기를 시작할 때 확정하는 시퀀스 스냅샷과 출력 설정.
/// 이후의 편집은 이미 만든 계획에 영향을 주지 않는다.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RenderPlan {
    pub output: OutputSettings,
    /// 출력 오디오의 샘플 레이트.
    pub sample_rate: u32,
    pub total_frames: i64,
    /// 영상: 시퀀스 순서대로, 빈틈 없이 이어지는 구간(간격 포함).
    pub segments: Vec<Segment>,
    /// 소리: 들리는 오디오 트랙마다 빈틈 없이 이어지는 구간(간격 포함)과 그 트랙의 믹서. 섞어서 쓴다.
    pub audio: Vec<AudioLane>,
    /// 믹스(마스터) 트랙의 페이더.
    pub mix: TrackStrip,
    /// 겹쳐 그리는 구간들의 층([`Segment::stack`]이 가리킨다).
    pub stacks: Vec<Stack>,
    /// 클립들의 키프레임([`Segment::animation`]·[`Layer::animation`]이 가리킨다).
    pub animations: Vec<Animation>,
    /// 클립들에 켜져 있는 효과 목록([`Segment::fx`]·[`Layer::fx`]·[`Mix::incoming_fx`]가 가리킨다).
    pub looks: Vec<Vec<Fx>>,
    /// 효과 목록마다(같은 번호) 클립 시간으로 움직이는 효과가 있으면 그 클립의 시간(원본 시작, 길이, 속도). 효과가
    /// 보는 원본 시각을 클립 시작부터의 시간으로 바꾸는 데 쓴다.
    pub clocks: Vec<Option<Timing>>,
    /// 효과 목록마다(같은 번호) 클립의 정보를 그리는 효과가 있으면 그 클립의 정보.
    pub stamps: Vec<Option<Arc<Stamp>>>,
    /// 원본들. 중첩된 시퀀스는 [`MediaKind::Sequence`](crate::MediaKind::Sequence)인 원본으로 들어 있다.
    pub assets: Vec<MediaAsset>,
    /// 이 시퀀스에 클립으로 놓인 다른 시퀀스들의 계획(그 시퀀스를 가리키는 원본 번호와 함께).
    pub nests: Vec<(AssetId, Arc<RenderPlan>)>,
    /// 그래픽 클립의 내용(그 그림을 가리키는 원본 번호와 함께, [`crate::Graphic::source_id`]).
    pub graphics: Vec<(AssetId, Arc<crate::graphic::Graphic>)>,
    /// 리믹스한 소리 클립들의 리믹스([`Segment::remix`]가 가리킨다).
    pub remixes: Vec<crate::remix::Remix>,
    /// 간격과 화면을 다 가리지 않는 곳을 검정 대신 투명하게 그린다(다른 시퀀스 안에 놓인 시퀀스 가운데
    /// 그런 곳이 있는 것). 이 계획을 읽는 쪽은 투명한 부분이 있는 영상으로 다룬다.
    pub transparent: bool,
}

/// 렌더 계획을 만들 수 없는 이유.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RenderError {
    /// 시퀀스가 없거나 비어 있다.
    Empty,
    /// 프로젝트에 없는 원본을 가리킨다.
    MissingAsset(AssetId),
}

impl fmt::Display for RenderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for RenderError {}

/// 트랙들의 클립 경계, 전환의 시작·컷·끝, 시간 다시 매기기의 조각 경계(0과 `duration` 포함, 정렬).
fn edges(tracks: &[&Track], duration: i64, rate: FrameRate) -> Vec<i64> {
    let mut edges: Vec<i64> = tracks
        .iter()
        .flat_map(|t| {
            let clips = t.clips().iter().flat_map(|c| {
                let runs = c
                    .remap
                    .as_ref()
                    .map_or_else(Vec::new, |r| r.runs(c.source_in, c.frames, rate));
                [c.start.0, c.end().0]
                    .into_iter()
                    .chain(runs.into_iter().map(|r| c.start.0 + r.from))
                    .collect::<Vec<_>>()
            });
            let fades = t
                .transitions()
                .iter()
                .filter_map(|x| t.transition_span(x))
                .flat_map(|(s, e, cut)| [s.0, e.0, cut.0]);
            clips.chain(fades).collect::<Vec<_>>()
        })
        .chain([0, duration])
        .filter(|&e| e <= duration)
        .collect();
    edges.sort_unstable();
    edges.dedup();
    edges
}

/// 클립 하나의 `[from, to)` 구간(섞기·페이드·키프레임 포함). 섞는 구간이면 나가는 클립의 원본을 이어
/// 읽는다. `picture`면 영상 구간이다(소리는 볼륨 키프레임만 센다).
#[allow(clippy::too_many_arguments)]
fn clip_piece(
    track: &Track,
    clip: &Clip,
    from: SeqFrame,
    to: SeqFrame,
    rate: FrameRate,
    picture: bool,
    animations: &mut Animations<'_>,
    can_mix: impl Fn(AssetId) -> bool,
) -> Segment {
    let remixed = |c: &Clip| !picture && c.active_remix().is_some();
    match mix_at(track, clip, from, rate) {
        // 교차 디졸브·크로스페이드: 나가는 클립을 이어 읽고 들어오는 클립을 겹친다. 리믹스한 소리 클립은 섞지 않고
        // 페이드한다.
        Some((a, b, mix, start))
            if can_mix(a.source(rate)) && can_mix(b.source(rate)) && !remixed(a) && !remixed(b) =>
        {
            Segment {
                asset: Some(a.source(rate)),
                src_in: SrcFrame(mix.from.0 + (from.0 - start.0)),
                src_out: SrcFrame(mix.from.0 + (to.0 - start.0)),
                seq_start: from,
                fade: None,
                mix: Some(Mix {
                    incoming_animation: animations.index(b, picture),
                    incoming_timing: Timing::at(b, from, rate),
                    incoming_fx: animations.fx(b),
                    ..mix
                }),
                effects: still_effects(a, rate),
                stack: None,
                animation: animations.index(a, picture),
                timing: Timing::at(a, from, rate),
                fx: animations.fx(a),
                lead: mix.from.0 + (from.0 - start.0) - clip_time(a, a.start, rate),
                remix: None,
            }
        }
        _ => {
            let src_in = SrcFrame(clip_time(clip, from, rate));
            let remix = if picture { None } else { animations.remix(clip) };
            Segment {
                asset: Some(clip.source(rate)),
                src_in,
                src_out: SrcFrame(src_in.0 + (to.0 - from.0)),
                seq_start: from,
                fade: fade_at(track, clip, from, rate),
                mix: None,
                effects: still_effects(clip, rate),
                stack: None,
                animation: animations.index(clip, picture),
                timing: Timing::at(clip, from, rate).filter(|_| remix.is_none()),
                fx: animations.fx(clip),
                lead: src_in.0 - clip_time(clip, clip.start, rate),
                remix,
            }
        }
    }
}

/// 클립 자신의 그림을 처음부터 끝까지(클립 시간, 시퀀스 프레임 격자) 읽는 구간들: 효과·모션·페이드·섞기 없이,
/// 시간 다시 매기기면 그 조각마다. 첫 구간의 `seq_start`가 0이다. 분석하는 효과가 클립의 장들을 읽는 데 쓴다.
pub fn clip_frames(clip: &Clip, rate: FrameRate) -> Vec<Segment> {
    let mut cuts = vec![0, clip.frames];
    if let Some(remap) = &clip.remap {
        cuts.extend(remap.runs(clip.source_in, clip.frames, rate).iter().map(|r| r.from));
    }
    cuts.retain(|c| (0..=clip.frames).contains(c));
    cuts.sort_unstable();
    cuts.dedup();
    let first = clip_time(clip, clip.start, rate);
    cuts.windows(2)
        .map(|w| {
            let from = SeqFrame(clip.start.0 + w[0]);
            let src_in = SrcFrame(clip_time(clip, from, rate));
            Segment {
                asset: Some(clip.source(rate)),
                src_in,
                src_out: SrcFrame(src_in.0 + (w[1] - w[0])),
                seq_start: SeqFrame(w[0]),
                fade: None,
                mix: None,
                effects: Effects::default(),
                stack: None,
                animation: None,
                timing: Timing::at(clip, from, rate),
                fx: None,
                lead: src_in.0 - first,
                remix: None,
            }
        })
        .collect()
}

/// 구간의 고정 효과: 프레임 고정 클립은 고정한 시각의 값(키프레임 반영), 나머지는 클립의 고정값.
fn still_effects(clip: &Clip, rate: FrameRate) -> Effects {
    if clip.pace.hold.is_some() {
        clip.effects_at(clip.start, rate)
    } else {
        clip.effects
    }
}

/// 앞 구간에 이어 붙일 수 있으면 붙이고, 아니면 새 구간으로 넣는다.
fn push_piece(segments: &mut Vec<Segment>, piece: Segment) {
    match segments.last_mut() {
        Some(last) if last.is_gap() && piece.is_gap() => last.src_out.0 += piece.frames(),
        Some(last)
            if !piece.is_gap()
                && last.asset == piece.asset
                && last.src_out == piece.src_in
                && last.fade == piece.fade
                && last.mix == piece.mix
                && last.effects == piece.effects
                && last.stack == piece.stack
                && last.animation == piece.animation
                && last.timing == piece.timing
                && last.fx == piece.fx
                && last.remix == piece.remix =>
        {
            last.src_out = piece.src_out
        }
        _ => segments.push(piece),
    }
}

/// 소리 트랙 하나를 펼친 구간 목록. 쓰지 않는 클립과 `usable`이 아닌 원본은 무음이다.
fn flatten_audio(
    track: &Track,
    duration: i64,
    assets: &[MediaAsset],
    animations: &mut Animations<'_>,
    usable: impl Fn(&MediaAsset) -> bool,
) -> Result<Vec<Segment>, RenderError> {
    let rate = animations.rate;
    let find = |id: AssetId| assets.iter().find(|a| a.id == id).ok_or(RenderError::MissingAsset(id));
    let mut segments: Vec<Segment> = Vec::new();
    for pair in edges(&[track], duration, rate).windows(2) {
        let (from, to) = (SeqFrame(pair[0]), SeqFrame(pair[1]));
        // 기본 사운드에서 음소거한 클립은 간격처럼 무음이다(FilmCraft와 같다).
        let piece = match track.clip_at(from).filter(|c| !c.disabled && !c.is_sound_muted()) {
            Some(clip) if usable(find(clip.source(rate))?) => {
                let mixing = mix_at(track, clip, from, rate);
                for id in mixing
                    .as_ref()
                    .map(|m| [m.0.source(rate), m.1.source(rate)])
                    .into_iter()
                    .flatten()
                {
                    find(id)?;
                }
                let mut piece = clip_piece(track, clip, from, to, rate, false, animations, |id| {
                    find(id).is_ok_and(&usable)
                });
                // 원본 채널을 고른 클립은 그 고름을 담은 원본을 읽는다.
                match (piece.mix.as_mut(), mixing) {
                    (Some(mix), Some((a, b, _, _))) => {
                        piece.asset = Some(animations.audio_source(a));
                        mix.asset = animations.audio_source(b);
                    }
                    _ => piece.asset = Some(animations.audio_source(clip)),
                }
                piece
            }
            _ => Segment::gap(from, to.0 - from.0),
        };
        push_piece(&mut segments, piece);
    }
    Ok(segments)
}

/// 보이는 비디오 트랙들을 펼친 구간 목록. `all`은 시퀀스의 모든 비디오 트랙(아래 트랙부터)이다: 숨긴 트랙은
/// 효과가 읽을 때만 그린다. 겹쳐 그리는 구간의 층은 `stacks`에 더한다.
fn flatten_video(
    all: &[Track],
    duration: i64,
    output: OutputSettings,
    assets: &[MediaAsset],
    stacks: &mut Vec<Stack>,
    animations: &mut Animations<'_>,
    transparent: bool,
) -> Result<Vec<Segment>, RenderError> {
    let rate = output.frame_rate;
    let tracks: Vec<&Track> = all.iter().filter(|t| t.enabled).collect();
    // 효과가 읽는 트랙의 자르는 곳에서도 구간을 나눈다(숨긴 트랙도 읽는다).
    let read: Vec<usize> = all
        .iter()
        .flat_map(|t| t.clips())
        .flat_map(Clip::active_fx)
        .filter_map(|f| f.track())
        .collect();
    let mut cut_by = tracks.clone();
    cut_by.extend(all.iter().enumerate().filter(|(i, _)| read.contains(i)).map(|(_, t)| t));
    let mut segments: Vec<Segment> = Vec::new();
    for pair in edges(&cut_by, duration, rate).windows(2) {
        let (from, to) = (SeqFrame(pair[0]), SeqFrame(pair[1]));
        // 위 트랙부터 보이는 클립을 모은다. 화면을 다 가리는 클립이 나오면 그 아래는 보이지 않는다.
        // 쓰지 않는 클립은 없는 것처럼 아래 트랙이 보인다.
        // (조각, 마스크, 섞으면 들어오는 클립의 마스크).
        let mut pieces: Vec<(Segment, Masks, Masks)> = Vec::new();
        let mut covered = false;
        for track in tracks.iter().rev() {
            let Some(clip) = track.clip_at(from).filter(|c| !c.disabled) else {
                continue;
            };
            let (piece, masks, incoming_masks, covers) =
                visible_piece(track, clip, (from, to), output, assets, animations)?;
            covered = covers;
            pieces.push((piece, masks, incoming_masks));
            if covered {
                break;
            }
        }
        let piece = match pieces.as_slice() {
            [] => Segment::gap(from, to.0 - from.0),
            // 하나만 보이고 모션·불투명도가 기본이며 바뀌지 않으면 지금처럼 그 클립만 그린다(남는 곳·
            // 페이드·투명한 부분은 검정). 투명하게 그리는 계획이거나 효과가 있으면(효과가 투명한 곳을 만들 수
            // 있다) 화면을 다 가릴 때만 그렇게 한다.
            [(only, None, None)]
                if (covered
                    || (!transparent && only.fx.is_none() && only.mix.is_none_or(|m| m.incoming_fx.is_none())))
                    && only.effects.is_plain_picture()
                    && only.animation.is_none()
                    && only
                        .mix
                        .is_none_or(|m| m.incoming.is_plain_picture() && m.incoming_animation.is_none()) =>
            {
                Segment {
                    effects: Effects::default(),
                    ..*only
                }
            }
            [(top, ..), ..] => {
                let mut masks: Vec<Vec<Mask>> = Vec::new();
                let layers: Vec<Layer> = pieces
                    .iter()
                    .rev()
                    .map(|(p, out, incoming)| layer_of(p, (out, incoming), top.src_in, &mut masks))
                    .collect();
                let reading = Reading {
                    all,
                    span: (from, to),
                    top: top.src_in,
                    output,
                    assets,
                };
                let tracks = reading.tracks(&layers, &[], stacks, animations)?;
                let stack = Stack {
                    layers,
                    covered,
                    masks,
                    tracks,
                };
                // 앞 구간과 층이 같으면 그 번호를 쓴다(이어 붙는다).
                let index = match segments.last().and_then(|l| l.stack) {
                    Some(i) if stacks[i] == stack => i,
                    _ => {
                        stacks.push(stack);
                        stacks.len() - 1
                    }
                };
                Segment {
                    asset: top.asset,
                    src_in: top.src_in,
                    src_out: top.src_out,
                    seq_start: from,
                    fade: None,
                    mix: None,
                    effects: Effects::default(),
                    stack: Some(index),
                    animation: None,
                    timing: None,
                    fx: None,
                    lead: 0,
                    remix: None,
                }
            }
        };
        push_piece(&mut segments, piece);
    }
    Ok(segments)
}

/// 층 하나의 불투명도 마스크(활성 마스크가 없으면 `None`).
type Masks = Option<Vec<Mask>>;

/// 트랙 `track`에서 `[from, to)`에 보이는 클립 `clip`의 조각(섞기·페이드·키프레임 포함), 불투명도의 마스크(섞는
/// 조각이면 나가는 클립과 들어오는 클립의 것), 화면을 다 가리는지.
fn visible_piece(
    track: &Track,
    clip: &Clip,
    span: (SeqFrame, SeqFrame),
    output: OutputSettings,
    assets: &[MediaAsset],
    animations: &mut Animations<'_>,
) -> Result<(Segment, Masks, Masks, bool), RenderError> {
    let (rate, (from, to)) = (output.frame_rate, span);
    let find = |id: AssetId| assets.iter().find(|a| a.id == id).ok_or(RenderError::MissingAsset(id));
    find(clip.source(rate))?;
    let piece = clip_piece(track, clip, from, to, rate, true, animations, |id| find(id).is_ok());
    if let Some(mix) = piece.mix {
        find(mix.asset)?;
    }
    let (outgoing, incoming) = match piece.mix.and_then(|_| mix_at(track, clip, from, rate)) {
        Some((a, b, ..)) => (a, Some(b)),
        None => (clip, None),
    };
    let (masks, incoming_masks) = (active_masks(outgoing), incoming.and_then(active_masks));
    let covered = masks.is_none() && incoming_masks.is_none() && covers(&piece, assets, output, animations);
    Ok((piece, masks, incoming_masks, covered))
}

/// 조각 `p`의 층. 원본 위치는 구간의 맨 위 층(`top`)에서 센다. 마스크는 `list`에 넣고 그 번호를 쓴다.
fn layer_of(p: &Segment, masks: (&Masks, &Masks), top: SrcFrame, list: &mut Vec<Vec<Mask>>) -> Layer {
    Layer {
        asset: p.asset.expect("a clip piece has a source"),
        shift: p.src_in.0 - top.0,
        fade: p.fade,
        mix: p.mix,
        effects: p.effects,
        animation: p.animation,
        timing: p.timing,
        fx: p.fx,
        masks: masks.0.as_ref().map(|m| mask_index(list, m)),
        incoming_masks: masks.1.as_ref().map(|m| mask_index(list, m)),
    }
}

/// 한 구간에서 효과가 읽는 트랙들을 그 트랙만 그린 층으로 만든다.
struct Reading<'a> {
    /// 시퀀스의 모든 비디오 트랙(숨긴 것도).
    all: &'a [Track],
    span: (SeqFrame, SeqFrame),
    /// 구간의 맨 위 층의 원본 위치(층의 위치를 여기서 센다).
    top: SrcFrame,
    output: OutputSettings,
    assets: &'a [MediaAsset],
}

impl Reading<'_> {
    /// 층들의 효과가 읽는 트랙마다 그 트랙만 그린 층([`Stack::tracks`]). `drawing`은 지금 그리고 있는 트랙들이다
    /// (다시 읽으면 순환이라 빈 화면). 같은 층은 `stacks`에 한 번만 넣는다.
    fn tracks(
        &self,
        layers: &[Layer],
        drawing: &[usize],
        stacks: &mut Vec<Stack>,
        animations: &mut Animations<'_>,
    ) -> Result<Vec<(usize, Option<usize>)>, RenderError> {
        let mut read: Vec<usize> = layers
            .iter()
            .flat_map(|l| l.fx.into_iter().chain(l.mix.and_then(|m| m.incoming_fx)))
            .flat_map(|i| animations.looks[i].iter().filter_map(Fx::track))
            .filter(|&n| n < self.all.len())
            .collect();
        read.sort_unstable();
        read.dedup();
        let mut tracks = Vec::new();
        for n in read {
            let track = &self.all[n];
            let clip = track.clip_at(self.span.0).filter(|c| !c.disabled);
            let Some(clip) = clip.filter(|_| !drawing.contains(&n)) else {
                tracks.push((n, None));
                continue;
            };
            let (piece, masks, incoming_masks, covered) =
                visible_piece(track, clip, self.span, self.output, self.assets, animations)?;
            let mut list = Vec::new();
            let layers = vec![layer_of(&piece, (&masks, &incoming_masks), self.top, &mut list)];
            let deeper = [drawing, &[n]].concat();
            let stack = Stack {
                tracks: self.tracks(&layers, &deeper, stacks, animations)?,
                layers,
                covered,
                masks: list,
            };
            let index = stacks.iter().position(|s| *s == stack).unwrap_or_else(|| {
                stacks.push(stack);
                stacks.len() - 1
            });
            tracks.push((n, Some(index)));
        }
        Ok(tracks)
    }
}

/// 클립의 불투명도 마스크(활성인 것이 하나라도 있을 때만, 모드가 없음인 것도 함께).
fn active_masks(clip: &Clip) -> Masks {
    clip.masks
        .iter()
        .any(|m| m.mode != MaskMode::None)
        .then(|| clip.masks.clone())
}

/// 마스크 목록의 번호(없으면 더한다).
fn mask_index(list: &mut Vec<Vec<Mask>>, masks: &[Mask]) -> usize {
    list.iter().position(|m| m == masks).unwrap_or_else(|| {
        list.push(masks.to_vec());
        list.len() - 1
    })
}

/// 클립 조각이 화면을 다 가리는지: 모션·불투명도가 기본이고, 원본이 투명한 부분 없이 시퀀스와 같은
/// 화면 비율이고, 투명해지는 페이드 중이 아니고, 투명한 곳을 만드는 효과가 없다. 섞는 조각은 두 클립이
/// 모두 가려야 한다.
fn covers(piece: &Segment, assets: &[MediaAsset], output: OutputSettings, tables: &Animations<'_>) -> bool {
    let animations = &tables.list;
    let still = |animation: Option<usize>| animation.is_none_or(|i| !animations[i].changes_picture());
    let solid = |fx: Option<usize>| fx.is_none_or(|i| tables.looks[i].iter().all(Fx::keeps_cover));
    let fills = |id: Option<AssetId>, effects: Effects| {
        let video = id
            .and_then(|id| assets.iter().find(|a| a.id == id))
            .and_then(|a| a.info.video.as_ref());
        effects.is_plain_picture()
            && video.is_some_and(|v| {
                !v.has_alpha()
                    && u64::from(v.width) * u64::from(output.height) == u64::from(v.height) * u64::from(output.width)
            })
    };
    fills(piece.asset, piece.effects)
        && still(piece.animation)
        && solid(piece.fx)
        && piece.fade.is_none_or(|f| f.black)
        && piece
            .mix
            .is_none_or(|m| fills(Some(m.asset), m.incoming) && still(m.incoming_animation) && solid(m.incoming_fx))
}

/// 클립의 `at` 자리에 걸친, 두 클립을 섞는 전환: (나가는 클립, 들어오는 클립, 섞기, 전환 시작). 들어오는
/// 클립의 키프레임은 부르는 쪽이 채운다. 어느 한 클립을 쓰지 않으면 섞지 않는다(페이드가 된다).
fn mix_at<'a>(
    track: &'a Track,
    clip: &Clip,
    at: SeqFrame,
    rate: FrameRate,
) -> Option<(&'a Clip, &'a Clip, Mix, SeqFrame)> {
    track.transitions().iter().find_map(|t| {
        let (a, b) = (track.clip(t.from?)?, track.clip(t.to?)?);
        // 기본 사운드에서 음소거한 소리 클립도 쓰지 않는 클립처럼 섞지 않는다.
        if !t.kind.mixes() || a.disabled || b.disabled || a.is_sound_muted() || b.is_sound_muted() {
            return None;
        }
        let (start, end, cut) = track.transition_span(t)?;
        let here = (clip.id == a.id && start <= at && at < cut) || (clip.id == b.id && cut <= at && at < end);
        if !here {
            return None;
        }
        let source = |c: &Clip| SrcFrame(clip_time(c, start, rate));
        let mix = Mix {
            asset: b.source(rate),
            from: source(a),
            to: source(b),
            frames: t.frames,
            incoming: still_effects(b, rate),
            incoming_animation: None,
            incoming_timing: None,
            incoming_fx: None,
            curve: t.kind.audio_curve(),
        };
        Some((a, b, mix, start))
    })
}

/// 클립의 `at` 자리에 걸친 전환의 페이드: 나가는 쪽(컷 앞)이면 사라지고, 들어오는 쪽(컷
/// 뒤)이면 나타난다.
fn fade_at(track: &Track, clip: &Clip, at: SeqFrame, rate: FrameRate) -> Option<Fade> {
    let source = |x: SeqFrame| SrcFrame(clip_time(clip, x, rate));
    track.transitions().iter().find_map(|t| {
        let (start, end, cut) = track.transition_span(t)?;
        let (black, curve) = (t.kind == TransitionKind::DipToBlack, t.kind.audio_curve());
        if t.from == Some(clip.id) && start <= at && at < cut {
            Some(Fade {
                out: true,
                start: source(start),
                frames: cut.0 - start.0,
                black,
                curve,
            })
        } else if t.to == Some(clip.id) && cut <= at && at < end {
            Some(Fade {
                out: false,
                start: source(cut),
                frames: end.0 - cut.0,
                black,
                curve,
            })
        } else {
            None
        }
    })
}

/// 구간 목록에서 `at`부터 끝까지. `at`이 구간 중간이면 그 구간의 앞을 잘라낸다.
pub fn tail_of(segments: &[Segment], at: SeqFrame) -> Vec<Segment> {
    segments
        .iter()
        .filter(|s| s.seq_end() > at)
        .map(|s| {
            let skip = (at.0 - s.seq_start.0).max(0);
            Segment {
                src_in: SrcFrame(s.src_in.0 + skip),
                seq_start: SeqFrame(s.seq_start.0 + skip),
                lead: s.lead + skip,
                ..*s
            }
        })
        .collect()
}

impl RenderPlan {
    /// 시퀀스를 펼쳐 계획을 만든다. `nested`면 다른 시퀀스 안에 놓인 시퀀스다: 클립이 없는 곳과 화면을 다
    /// 가리지 않는 곳을 투명하게 그린다.
    pub fn build(sequence: &Sequence, assets: &[MediaAsset], nested: bool) -> Result<RenderPlan, RenderError> {
        let duration = sequence.duration();
        if duration <= 0 {
            return Err(RenderError::Empty);
        }
        let rate = sequence.frame_rate();
        let mut stacks = Vec::new();
        let mut animations = Animations {
            list: Vec::new(),
            by_clip: HashMap::new(),
            rate,
            looks: Vec::new(),
            clocks: Vec::new(),
            stamps: Vec::new(),
            assets,
            sequence: &sequence.name,
            picks: Vec::new(),
            video_tracks: sequence.video_tracks().len(),
            remixes: Vec::new(),
        };
        let segments = flatten_video(
            sequence.video_tracks(),
            duration,
            sequence.output(),
            assets,
            &mut stacks,
            &mut animations,
            nested,
        )?;
        // 효과가 읽는 트랙만 그린 층은 투명한 바탕에 그리므로 세지 않는다.
        let transparent = nested
            && segments
                .iter()
                .any(|s| s.is_gap() || s.stack.is_some_and(|i| !stacks[i].covered));

        // 솔로인 트랙이 있으면 솔로 트랙만 들리고, 음소거한 트랙은 솔로여도 들리지 않는다(FilmCraft와 같다). 음소거
        // 키프레임을 읽는 트랙은 키프레임이 정한다. 서브믹스를 솔로로 하면 그리로 가는 트랙이 들리고, 음소거한
        // 서브믹스를 지나는 트랙은 들리지 않는다.
        let tracks = sequence.audio_tracks();
        let submixes = sequence.submix_tracks();
        let any_solo = tracks.iter().any(|t| t.solo && t.enabled) || submixes.iter().any(|t| t.solo);
        let muted = |t: &Track| t.muted && !t.reads_lane(Lane::Mute);
        let mut audio = Vec::new();
        for track in tracks {
            let route = sequence.route(track);
            let solo = track.solo || route.iter().any(|t| t.solo);
            let audible = track.enabled && (!any_solo || solo) && !muted(track) && !route.iter().any(|t| muted(t));
            if !audible || track.clips().is_empty() {
                continue;
            }
            let lane = flatten_audio(track, duration, assets, &mut animations, |a| a.info.audio.is_some())?;
            if lane.iter().any(|s| !s.is_gap()) {
                audio.push(AudioLane {
                    segments: lane,
                    strip: TrackStrip::of(track),
                    route: route.into_iter().map(TrackStrip::of).collect(),
                });
            }
        }
        // 계획 안의 원본은 채널 맵이 고른 채널(위)만 뜻한다. 프로젝트 항목의 맵은 놓을 때만 쓴다. 푸티지 해석의 색
        // 공간은 영상 정보에 옮겨 둔다.
        let mut sources: Vec<MediaAsset> = assets
            .iter()
            .map(|a| MediaAsset {
                channel_map: None,
                ..a.interpreted_in(sequence.sdr())
            })
            .collect();
        sources.extend(animations.picked_sources(assets));
        Ok(RenderPlan {
            output: sequence.output(),
            sample_rate: sequence.sample_rate(),
            total_frames: duration,
            segments,
            audio,
            mix: TrackStrip::mix(sequence),
            stacks,
            animations: animations.list,
            looks: animations.looks,
            clocks: animations.clocks,
            stamps: animations.stamps,
            assets: sources,
            nests: Vec::new(),
            graphics: Vec::new(),
            remixes: animations.remixes,
            transparent,
        })
    }

    /// 빈 시퀀스의 계획: 투명한 화면 한 프레임이고 소리가 없다(다른 시퀀스 안에 놓인 빈 시퀀스).
    pub fn blank(sequence: &Sequence) -> RenderPlan {
        RenderPlan {
            output: sequence.output(),
            sample_rate: sequence.sample_rate(),
            total_frames: 1,
            segments: vec![Segment::gap(SeqFrame(0), 1)],
            audio: Vec::new(),
            mix: TrackStrip::default(),
            stacks: Vec::new(),
            animations: Vec::new(),
            looks: Vec::new(),
            clocks: Vec::new(),
            stamps: Vec::new(),
            assets: Vec::new(),
            nests: Vec::new(),
            graphics: Vec::new(),
            remixes: Vec::new(),
            transparent: true,
        }
    }

    /// 원본 하나를 처음부터 끝까지 보여 주는 계획(소스 모니터). 원본을
    /// [`MediaInfo::monitor_rate`](crate::MediaInfo::monitor_rate)의 격자로 센다. 영상이 없는
    /// 원본은 검은 화면이다.
    pub fn source(asset: &MediaAsset, fallback_rate: FrameRate) -> RenderPlan {
        let info = &asset.info;
        let rate = info.monitor_rate(fallback_rate);
        let total = asset.placement_frames(rate).max(1);
        // 하위 클립은 그 구간만 보인다.
        let first = rate.tick_to_frame(asset.source_offset());
        let (width, height) = info.video.as_ref().map_or((1920, 1080), |v| (v.width, v.height));
        let whole = Segment {
            asset: Some(asset.id),
            src_in: SrcFrame(first),
            src_out: SrcFrame(first + total),
            seq_start: SeqFrame(0),
            fade: None,
            mix: None,
            effects: Effects::default(),
            stack: None,
            animation: None,
            timing: None,
            fx: None,
            lead: 0,
            remix: None,
        };
        RenderPlan {
            output: OutputSettings {
                width,
                height,
                frame_rate: rate,
            },
            sample_rate: info.audio.as_ref().map_or(48_000, |a| a.sample_rate),
            total_frames: total,
            segments: vec![if info.video.is_some() {
                whole
            } else {
                Segment::gap(SeqFrame(0), total)
            }],
            audio: if info.audio.is_some() {
                vec![AudioLane {
                    segments: vec![whole],
                    strip: TrackStrip::default(),
                    route: Vec::new(),
                }]
            } else {
                Vec::new()
            },
            mix: TrackStrip::default(),
            stacks: Vec::new(),
            animations: Vec::new(),
            looks: Vec::new(),
            clocks: Vec::new(),
            stamps: Vec::new(),
            assets: vec![asset.interpreted()],
            nests: Vec::new(),
            graphics: Vec::new(),
            remixes: Vec::new(),
            transparent: false,
        }
    }

    pub fn asset(&self, id: AssetId) -> Option<&MediaAsset> {
        self.assets.iter().find(|a| a.id == id)
    }

    /// 원본 `id`가 그래픽 클립의 그림이면 그 그래픽.
    pub fn graphic(&self, id: AssetId) -> Option<&Arc<crate::graphic::Graphic>> {
        self.graphics.iter().find(|(g, _)| *g == id).map(|(_, g)| g)
    }

    /// 원본 `id`가 중첩된 시퀀스면 그 계획.
    /// 그림을 프록시에서 읽는 계획(보기 ▸ 프록시 전환, FilmCraft와 같다): 프록시가 붙어 있고 그 파일이 있는
    /// (`exists`) 원본을 [`MediaAsset::proxied`]로 바꾼다. 중첩된 계획도 바꾼다. 바꿀 것이 없으면 `None`이다. 소리는
    /// 원본에서 읽어야 하므로 이 계획은 그림을 읽는 데만 쓴다.
    pub fn with_proxies(&self, exists: &dyn Fn(&std::path::Path) -> bool) -> Option<RenderPlan> {
        let assets: Vec<Option<MediaAsset>> = self
            .assets
            .iter()
            .map(|a| a.proxied().filter(|p| exists(&p.info.path)))
            .collect();
        let nests: Vec<Option<RenderPlan>> = self.nests.iter().map(|(_, plan)| plan.with_proxies(exists)).collect();
        if assets.iter().all(Option::is_none) && nests.iter().all(Option::is_none) {
            return None;
        }
        let mut plan = self.clone();
        for (slot, proxied) in plan.assets.iter_mut().zip(assets) {
            if let Some(proxied) = proxied {
                *slot = proxied;
            }
        }
        for (slot, nested) in plan.nests.iter_mut().zip(nests) {
            if let Some(nested) = nested {
                slot.1 = Arc::new(nested);
            }
        }
        Some(plan)
    }

    pub fn nest(&self, id: AssetId) -> Option<&RenderPlan> {
        self.nests.iter().find(|(n, _)| *n == id).map(|(_, p)| &**p)
    }

    /// 이 계획과 그 안에 중첩된 계획들이 읽는 파일 원본 모두(중첩 시퀀스, 그래픽 클립의 그림, 합성 항목은 뺀다).
    pub fn media(&self) -> Vec<&MediaAsset> {
        let mut all: Vec<&MediaAsset> = self
            .assets
            .iter()
            .filter(|a| {
                !matches!(
                    a.info.kind,
                    crate::model::MediaKind::Sequence
                        | crate::model::MediaKind::Graphic
                        | crate::model::MediaKind::Synthetic
                )
            })
            .collect();
        for (_, nest) in &self.nests {
            for asset in nest.media() {
                if !all.iter().any(|a| a.id == asset.id) {
                    all.push(asset);
                }
            }
        }
        all
    }

    /// 들리는 소리가 있는지.
    pub fn has_audio(&self) -> bool {
        !self.audio.is_empty()
    }

    /// 시퀀스 위치 `at`의 한 프레임짜리 영상 구간(페이드 포함). 간격이면 `None`.
    pub fn frame_at(&self, at: SeqFrame) -> Option<Segment> {
        let s = tail_of(&self.segments, at).into_iter().next()?;
        (!s.is_gap() && s.seq_start == at).then_some(Segment {
            src_out: SrcFrame(s.src_in.0 + 1),
            ..s
        })
    }

    /// 시퀀스 위치를 소스 위치로 바꾼다. 간격이면 `None`.
    pub fn to_source(&self, at: SeqFrame) -> Option<(AssetId, SrcFrame)> {
        self.segments
            .iter()
            .find(|s| s.seq_start <= at && at < s.seq_end())
            .and_then(|s| {
                s.asset
                    .map(|asset| (asset, SrcFrame(s.src_in.0 + (at.0 - s.seq_start.0))))
            })
    }

    /// `at`부터 시퀀스 끝까지의 영상 구간.
    pub fn tail_from(&self, at: SeqFrame) -> Vec<Segment> {
        tail_of(&self.segments, at)
    }

    /// `[start, end)`만 남긴 계획(범위 내보내기). 위치는 `start`가 0이 되도록 옮긴다.
    pub fn slice(&self, start: SeqFrame, end: SeqFrame) -> RenderPlan {
        let (start, end) = (
            SeqFrame(start.0.clamp(0, self.total_frames)),
            SeqFrame(end.0.clamp(0, self.total_frames)),
        );
        let shift = self.output.frame_rate.frame_to_tick(start.0);
        let cut = |segments: &[Segment]| -> Vec<Segment> {
            tail_of(segments, start)
                .into_iter()
                .filter(|s| s.seq_start < end)
                .map(|s| {
                    let over = (s.seq_end().0 - end.0).max(0);
                    Segment {
                        src_out: SrcFrame(s.src_out.0 - over),
                        seq_start: SeqFrame(s.seq_start.0 - start.0),
                        ..s
                    }
                })
                .collect()
        };
        RenderPlan {
            output: self.output,
            sample_rate: self.sample_rate,
            total_frames: (end.0 - start.0).max(0),
            segments: cut(&self.segments),
            audio: self
                .audio
                .iter()
                .map(|lane| AudioLane {
                    segments: cut(&lane.segments),
                    strip: lane.strip.shifted(shift),
                    route: lane.route.iter().map(|r| r.shifted(shift)).collect(),
                })
                .filter(|lane| lane.segments.iter().any(|s| !s.is_gap()))
                .collect(),
            mix: self.mix.shifted(shift),
            stacks: self.stacks.clone(),
            animations: self.animations.clone(),
            looks: self.looks.clone(),
            clocks: self.clocks.clone(),
            stamps: self.stamps.clone(),
            assets: self.assets.clone(),
            nests: self.nests.clone(),
            graphics: self.graphics.clone(),
            remixes: self.remixes.clone(),
            transparent: self.transparent,
        }
    }

    /// `at`부터 시퀀스 끝까지, 들리는 트랙마다의 소리 구간과 믹서(키프레임 시각은 `at`부터 잰다).
    pub fn audio_tail_from(&self, at: SeqFrame) -> Vec<AudioLane> {
        let shift = self.output.frame_rate.frame_to_tick(at.0);
        self.audio
            .iter()
            .map(|lane| AudioLane {
                segments: tail_of(&lane.segments, at),
                strip: lane.strip.shifted(shift),
                route: lane.route.iter().map(|r| r.shifted(shift)).collect(),
            })
            .collect()
    }

    /// `at`부터 시작하는 믹스 페이더(키프레임 시각은 `at`부터 잰다).
    pub fn mix_from(&self, at: SeqFrame) -> TrackStrip {
        self.mix.shifted(self.output.frame_rate.frame_to_tick(at.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ASSET: AssetId = AssetId(1);

    #[test]
    fn audio_spans_follow_frame_boundaries() {
        let ntsc = FrameRate::new(30000, 1001).unwrap();
        // 홀수 프레임 위치에서 자른 구간들이 이어진다.
        let mut seq_start = 0;
        let segments: Vec<Segment> = [(0, 1), (8, 21), (101, 333), (334, 700), (700, 900)]
            .into_iter()
            .map(|(a, b)| {
                let s = Segment {
                    asset: Some(ASSET),
                    src_in: SrcFrame(a),
                    src_out: SrcFrame(b),
                    seq_start: SeqFrame(seq_start),
                    fade: None,
                    mix: None,
                    effects: Effects::default(),
                    stack: None,
                    animation: None,
                    timing: None,
                    fx: None,
                    lead: 0,
                    remix: None,
                };
                seq_start += b - a;
                s
            })
            .collect();
        let mut next = 0;
        for s in &segments {
            let span = s.audio_span(ntsc, 48_000, 48_000);
            // 출력 오디오는 빈틈 없이 이어진다.
            assert_eq!(span.out_start, next);
            assert_eq!(span.src_start, ntsc.sample_at_frame(s.src_in.0, 48_000));
            assert_eq!(span.src_len, span.out_len, "same rate reads exactly what it writes");
            next += span.out_len;
        }
        // 합은 시퀀스 끝 경계와 정확히 일치한다.
        assert_eq!(next, ntsc.sample_at_frame(seq_start, 48_000));
    }

    #[test]
    fn other_sample_rates_read_their_own_range_and_fill_the_output_range() {
        let fps30 = FrameRate::new(30, 1).unwrap();
        let s = Segment {
            asset: Some(ASSET),
            src_in: SrcFrame(30),
            src_out: SrcFrame(60),
            seq_start: SeqFrame(90),
            fade: None,
            mix: None,
            effects: Effects::default(),
            stack: None,
            animation: None,
            timing: None,
            fx: None,
            lead: 0,
            remix: None,
        };
        let span = s.audio_span(fps30, 44_100, 48_000);
        assert_eq!(
            span,
            AudioSpan {
                src_start: 44_100,
                src_len: 44_100,
                out_start: 144_000,
                out_len: 48_000,
            }
        );
    }

    #[test]
    fn tails_cut_gaps_and_clips_alike() {
        let segments = [
            Segment::gap(SeqFrame(0), 10),
            Segment {
                asset: Some(ASSET),
                src_in: SrcFrame(100),
                src_out: SrcFrame(120),
                seq_start: SeqFrame(10),
                fade: None,
                mix: None,
                effects: Effects::default(),
                stack: None,
                animation: None,
                timing: None,
                fx: None,
                lead: 0,
                remix: None,
            },
        ];
        assert_eq!(
            tail_of(&segments, SeqFrame(4)),
            [
                Segment {
                    asset: None,
                    src_in: SrcFrame(4),
                    src_out: SrcFrame(10),
                    seq_start: SeqFrame(4),
                    fade: None,
                    mix: None,
                    effects: Effects::default(),
                    stack: None,
                    animation: None,
                    timing: None,
                    fx: None,
                    lead: 4,
                    remix: None,
                },
                segments[1],
            ]
        );
        assert_eq!(tail_of(&segments, SeqFrame(15))[0].src_in, SrcFrame(105));
        assert!(tail_of(&segments, SeqFrame(30)).is_empty());
    }
}
