//! 시퀀스: 비디오·오디오 트랙과 그 위의 클립.
//!
//! 시퀀스 쪽 위치와 길이는 시퀀스 프레임(정수)이고, 소스 쪽 시작점은 틱이다. 클립은
//! 트랙마다 시작 위치 순서로 놓이고 서로 겹치지 않는다. 빈 구간(간격)은 있을 수 있다.
//! 편집 명령은 `edit.rs`에 있다.

use std::collections::HashMap;
use std::sync::Arc;

use katarina_i18n::{t, tf};
use serde::{Deserialize, Serialize};

use crate::effects::{Effects, Keyframes};
use crate::fx::Fx;
use crate::marker::Marker;
use crate::model::{AssetId, CaptionId, ClipId, LinkId, TrackId, TransitionId};
use crate::speed::Pace;
use crate::time::{FrameRate, SeqFrame, Tick};

/// 시퀀스의 출력 설정.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutputSettings {
    pub width: u32,
    pub height: u32,
    pub frame_rate: FrameRate,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TrackKind {
    Video,
    Audio,
}

/// 트랙 위의 클립: 자산의 한 구간을 시퀀스의 `[start, start + frames)`에 놓는다.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Clip {
    pub id: ClipId,
    pub asset: AssetId,
    pub start: SeqFrame,
    /// 길이(시퀀스 프레임). 항상 1 이상이다.
    pub frames: i64,
    /// 소스에서 읽기 시작하는 시각.
    pub source_in: Tick,
    /// 같은 묶음의 클립(영상과 그 소리)은 함께 선택되고 함께 움직인다.
    pub link: Option<LinkId>,
    /// 쓰지 않는 클립(클립 ▸ 사용을 끈 것): 자리는 차지하지만 보이지도 들리지도 않는다.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub disabled: bool,
    /// 모션·불투명도·볼륨(효과 컨트롤). 키프레임이 있는 속성은 키프레임이 정한다.
    #[serde(default, skip_serializing_if = "Effects::is_default")]
    pub effects: Effects,
    /// 시간에 따라 바뀌는 속성의 키프레임.
    #[serde(default, skip_serializing_if = "Keyframes::is_empty")]
    pub keyframes: Keyframes,
    /// 속도·역방향·프레임 고정(속도/지속 시간).
    #[serde(default, skip_serializing_if = "Pace::is_default")]
    pub pace: Pace,
    /// 시간 다시 매기기(효과 컨트롤). 있으면 `pace`는 기본값이다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remap: Option<crate::remap::Remap>,
    /// 적용한 효과들(효과 패널에서 놓은 것, 적용 순서).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fx: Vec<Fx>,
    /// 그래픽 클립의 레이어들. 있으면 `asset`은 [`crate::GRAPHIC_ASSET`]이거나 소스 그래픽의 번호다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub graphic: Option<Arc<crate::graphic::Graphic>>,
    /// 불투명도의 마스크(위에서 아래로 합친다): 클립을 오려 낸다.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub masks: Vec<crate::mask::Mask>,
    /// 클립 ▸ 이름 바꾸기…로 붙인 이름. 없으면 원본(그래픽은 글자)의 이름이 보인다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// 오디오 클립이 재생하는 원본 채널(클립 수정 ▸ 오디오 채널, 모노로 분리, FilmCraft `source_channels`). 비면 첫
    /// 두 채널(모노 원본은 양쪽에 같이), 하나면 그 채널을 양쪽에, 둘 이상이면 앞의 둘을 왼쪽·오른쪽에, 여섯 이상이면
    /// 그 여섯을 5.1로 보고 스테레오로 접는다.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub channels: Vec<u16>,
    /// 기본 사운드 패널의 오디오 유형과 설정([`crate::essential`]). 없으면 유형이 없는 클립이다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub essential: Option<crate::essential::EssentialSound>,
    /// 멀티 카메라 클립(원본이 멀티 카메라 소스 시퀀스)이 보이는 카메라와 사용. 없으면 카메라 1, 사용.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub multicam: Option<crate::multicam::MulticamAngle>,
    /// 클립 ▸ 그룹(⌘G)으로 묶은 번호. 같은 번호의 클립은 함께 골라지고 함께 움직인다(복사본은 새 그룹이 된다).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<LinkId>,
    /// 편집 ▸ 레이블로 붙인 색. 없으면 원본 항목의 레이블이다([`crate::Project::clip_label`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<crate::label::Label>,
    /// 클립 ▸ 리믹스로 다시 짠 음악([`crate::Remix`]). 재생은 [`Clip::active_remix`]일 때만 따른다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remix: Option<crate::remix::Remix>,
}

impl Clip {
    /// 렌더 계획에서 이 클립이 읽는 원본: 그래픽이면 그 내용의 그림.
    pub fn source(&self, rate: FrameRate) -> AssetId {
        self.placed_graphic(rate).map_or(self.asset, |g| g.source_id())
    }

    /// 렌더 계획에 넣을 그래픽: 움직이는 그래픽이면 놓인 자리(원본 시작과 길이)를 붙인다.
    pub fn placed_graphic(&self, rate: FrameRate) -> Option<Arc<crate::graphic::Graphic>> {
        let g = self.graphic.as_ref()?;
        if !g.animated() {
            return Some(g.clone());
        }
        Some(Arc::new(crate::graphic::Graphic {
            placement: Some(crate::graphic::Placement {
                source_in: self.source_in.0,
                length: self.source_span(rate).0,
            }),
            ..(**g).clone()
        }))
    }

    pub fn end(&self) -> SeqFrame {
        SeqFrame(self.start.0 + self.frames)
    }

    /// 타임라인에 보이는 이름: 붙인 이름(이름 바꾸기), 그래픽이면 그 글자, 아니면 원본 `asset`의 이름.
    pub fn label(&self, asset: Option<&crate::model::MediaAsset>) -> String {
        if let Some(name) = &self.name {
            return name.clone();
        }
        match &self.graphic {
            Some(g) => g.clip_name(),
            None => asset.map(crate::model::MediaAsset::name).unwrap_or_default(),
        }
    }

    /// `at`이 클립 안에 있는지(끝은 제외).
    pub fn contains(&self, at: SeqFrame) -> bool {
        self.start <= at && at < self.end()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Track {
    pub id: TrackId,
    pub kind: TrackKind,
    pub name: String,
    /// 시작 위치 순서이고 서로 겹치지 않는다.
    pub(crate) clips: Vec<Clip>,
    /// 잠긴 트랙은 어떤 편집으로도 바뀌지 않는다.
    pub locked: bool,
    /// 비디오는 눈(보이기), 오디오는 트랙 켜기.
    pub enabled: bool,
    pub muted: bool,
    pub solo: bool,
    /// 삽입과 리플 편집 때 다른 트랙과 함께 밀린다.
    pub sync_lock: bool,
    /// 트랙 대상: 편집점 추가와 구간 삭제가 적용된다. 처음에는 모든 트랙이 대상이다.
    pub targeted: bool,
    /// 소스 패치: 삽입·덮어쓰기가 놓이는 트랙. 비디오와 오디오에 하나씩만 있다.
    /// 이 값이 없던 때 저장한 프로젝트는 패치 없이 열린다.
    #[serde(default)]
    pub patched: bool,
    /// 이 트랙의 전환(시작 위치 순서).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) transitions: Vec<Transition>,
    /// 오디오 트랙 믹서의 페이더(0.1 dB, −96 dB 이하는 무음).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub volume: i32,
    /// 팬(0.1 단위, −1000 왼쪽 – 1000 오른쪽). 모노 트랙은 −3 dB 법칙, 스테레오·적응형 트랙은 밸런스다.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub pan: i32,
    /// 오디오 트랙의 채널 형식(트랙 유형).
    #[serde(default, skip_serializing_if = "is_default")]
    pub channels: TrackChannels,
    /// 트랙 키프레임(시퀀스 시각).
    #[serde(default, skip_serializing_if = "is_default")]
    pub lanes: TrackLanes,
    /// 자동화 모드(끔이면 트랙 키프레임을 읽지 않고 고정 값을 쓴다).
    #[serde(default, skip_serializing_if = "is_default")]
    pub automation: AutomationMode,
    /// 녹음 활성화(R).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub record_arm: bool,
    /// 출력 지정(오디오 트랙과 서브믹스): 서브믹스, 없으면 믹스(FilmCraft와 같다). 서브믹스는 그 뒤의 서브믹스로만
    /// 보낸다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<TrackId>,
}

fn is_zero(v: &i32) -> bool {
    *v == 0
}

fn is_default<T: Default + PartialEq>(v: &T) -> bool {
    *v == T::default()
}

/// 오디오 트랙의 채널 형식(FilmCraft `AudioChannels` 가운데 트랙이 쓰는 것, 5.1은 아직 없다).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TrackChannels {
    /// 표준(스테레오).
    #[default]
    Stereo,
    /// 모노: 왼쪽·오른쪽을 (L + R) / 2로 합친 뒤 −3 dB 법칙으로 팬한다.
    Mono,
    /// 적응형: 스테레오와 똑같이 들린다.
    Adaptive,
}

impl TrackChannels {
    /// 트랙 추가 대화상자의 순서(FilmCraft와 같다).
    pub const ALL: [TrackChannels; 3] = [TrackChannels::Stereo, TrackChannels::Adaptive, TrackChannels::Mono];

    /// 트랙 유형 이름(FilmCraft 한국어 용어).
    pub fn name(self) -> &'static str {
        match self {
            TrackChannels::Stereo => t!("표준"),
            TrackChannels::Mono => t!("모노"),
            TrackChannels::Adaptive => t!("적응형"),
        }
    }
}

/// 자동화 모드(FilmCraft `AutomationMode`). 끔이 아니면 트랙 키프레임을 읽는다. 기록(래치·터치·쓰기)은 아직 없다.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AutomationMode {
    Off,
    #[default]
    Read,
    Latch,
    Touch,
    Write,
}

impl AutomationMode {
    pub const ALL: [AutomationMode; 5] = [
        AutomationMode::Off,
        AutomationMode::Read,
        AutomationMode::Latch,
        AutomationMode::Touch,
        AutomationMode::Write,
    ];

    /// 이름(FilmCraft 한국어 용어).
    pub fn name(self) -> &'static str {
        match self {
            AutomationMode::Off => t!("끔"),
            AutomationMode::Read => t!("읽기"),
            AutomationMode::Latch => t!("래치"),
            AutomationMode::Touch => t!("터치"),
            AutomationMode::Write => t!("쓰기"),
        }
    }

    /// 재생할 때 트랙 키프레임을 읽는지.
    pub fn reads(self) -> bool {
        self != AutomationMode::Off
    }
}

/// 트랙 키프레임 줄(FilmCraft의 레인 `volume`·`pan`·`mute`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Lane {
    /// 페이더(0.1 dB, −960–150). 키프레임 사이는 dB로 선형.
    Volume,
    /// 팬(0.1 단위, ±1000). 선형.
    Pan,
    /// 음소거(0·1). 다음 키프레임까지 그대로(홀드).
    Mute,
}

impl Lane {
    pub const ALL: [Lane; 3] = [Lane::Volume, Lane::Pan, Lane::Mute];

    /// 값의 범위(0.1 단위).
    pub fn range(self) -> (i32, i32) {
        match self {
            Lane::Volume => (-960, 150),
            Lane::Pan => (-1000, 1000),
            Lane::Mute => (0, 1),
        }
    }

    /// 키프레임 사이에서 앞 값을 그대로 두는지.
    pub fn hold(self) -> bool {
        self == Lane::Mute
    }

    /// 이름(트랙 키프레임 메뉴, FilmCraft 한국어 용어).
    pub fn name(self) -> &'static str {
        match self {
            Lane::Volume => t!("볼륨"),
            Lane::Pan => t!("패너"),
            Lane::Mute => t!("음소거"),
        }
    }
}

/// 트랙 키프레임 하나: 시퀀스 시각과 값(0.1 단위, 음소거는 0·1).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct LaneKey {
    pub at: Tick,
    pub value: i32,
}

/// 트랙 키프레임 줄들(시각 순서, 같은 시각에 둘은 없다).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackLanes {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub volume: Vec<LaneKey>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pan: Vec<LaneKey>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mute: Vec<LaneKey>,
}

impl TrackLanes {
    pub fn of(&self, lane: Lane) -> &[LaneKey] {
        match lane {
            Lane::Volume => &self.volume,
            Lane::Pan => &self.pan,
            Lane::Mute => &self.mute,
        }
    }

    pub(crate) fn of_mut(&mut self, lane: Lane) -> &mut Vec<LaneKey> {
        match lane {
            Lane::Volume => &mut self.volume,
            Lane::Pan => &mut self.pan,
            Lane::Mute => &mut self.mute,
        }
    }
}

/// 키프레임을 시각 순서 자리에 넣는다(같은 시각이면 값을 바꾼다). 바뀌었으면 참.
fn put_key(keys: &mut Vec<LaneKey>, key: LaneKey) -> bool {
    match keys.binary_search_by_key(&key.at, |k| k.at) {
        Ok(i) => std::mem::replace(&mut keys[i], key) != key,
        Err(i) => {
            keys.insert(i, key);
            true
        }
    }
}

/// 키프레임들의 `at` 값(FilmCraft `Param::scalar_at`): 첫 키프레임 앞은 첫 값, 마지막 뒤는 마지막 값, 사이는
/// 선형(`hold`면 앞 값). 키프레임이 없으면 `None`.
pub fn lane_value_at(keys: &[LaneKey], at: Tick, hold: bool) -> Option<f64> {
    let (first, last) = (keys.first()?, keys.last()?);
    if at <= first.at {
        return Some(f64::from(first.value));
    }
    if at >= last.at {
        return Some(f64::from(last.value));
    }
    let i = keys.partition_point(|k| k.at <= at) - 1;
    let (a, b) = (keys[i], keys[i + 1]);
    if hold || a.at == at {
        return Some(f64::from(a.value));
    }
    let u = (at.0 - a.at.0) as f64 / (b.at.0 - a.at.0) as f64;
    Some(f64::from(a.value) + f64::from(b.value - a.value) * u)
}

/// 믹스(마스터) 트랙: 페이더와 그 키프레임, 자동화 모드. 팬·음소거는 없다.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MixStrip {
    /// 0.1 dB.
    #[serde(default)]
    pub volume: i32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lanes: Vec<LaneKey>,
    #[serde(default)]
    pub automation: AutomationMode,
}

/// 믹서 줄(스트립): 오디오 트랙이나 믹스.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Strip {
    Track(TrackId),
    Mix,
}

impl Track {
    /// 줄의 고정 값(0.1 단위, 음소거는 0·1).
    pub fn lane_static(&self, lane: Lane) -> i32 {
        match lane {
            Lane::Volume => self.volume,
            Lane::Pan => self.pan,
            Lane::Mute => i32::from(self.muted),
        }
    }

    /// 재생에서 들리는 줄의 값(FilmCraft `lane_value`): 끔이 아니고 키프레임이 있으면 그 값, 아니면 고정 값.
    pub fn lane_value(&self, lane: Lane, at: Tick) -> f64 {
        self.automation
            .reads()
            .then(|| lane_value_at(self.lanes.of(lane), at, lane.hold()))
            .flatten()
            .unwrap_or_else(|| f64::from(self.lane_static(lane)))
    }

    /// 트랙 키프레임이 줄에 있고 재생이 그것을 읽는지.
    pub fn reads_lane(&self, lane: Lane) -> bool {
        self.automation.reads() && !self.lanes.of(lane).is_empty()
    }

    /// 새 트랙이 놓는 트랙에서 물려받는 믹서 설정(FilmCraft `ensure_audio_tracks`): 채널 형식, 볼륨, 팬.
    pub(crate) fn copy_strip(&mut self, from: &Track) {
        self.channels = from.channels;
        self.volume = from.volume;
        self.pan = from.pan;
    }
}

impl MixStrip {
    /// 재생에서 들리는 믹스 페이더(0.1 dB 단위의 값).
    pub fn value(&self, at: Tick) -> f64 {
        self.automation
            .reads()
            .then(|| lane_value_at(&self.lanes, at, false))
            .flatten()
            .unwrap_or_else(|| f64::from(self.volume))
    }
}

/// 전환의 종류.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TransitionKind {
    /// 교차 디졸브: 나가는 클립이 들어오는 클립으로 겹치며 바뀐다. 한쪽뿐이면 검정에서 나타나거나
    /// 검정으로 사라진다.
    CrossDissolve,
    /// 검정으로 물들이기: 나가는 클립이 검게 사라지고 들어오는 클립이 검정에서 나타난다.
    DipToBlack,
    /// 일정 파워: 소리가 사인 곡선으로 엇갈려 줄고 커진다(두 클립 사이면 겹쳐 더한다).
    ConstantPower,
    /// 일정 게인: 소리가 직선으로 줄고 커진다(나가는 쪽 1 − p, 들어오는 쪽 p).
    ConstantGain,
    /// 지수 페이드: 나가는 쪽 (1 − p)³, 들어오는 쪽 1 − (1 − p)³(FilmCraft `crates/render/src/transitions.rs`).
    ExponentialFade,
}

impl TransitionKind {
    /// 트랙 종류의 기본 전환(FilmCraft와 같다: 영상은 교차 디졸브, 소리는 일정 파워).
    pub fn for_track(kind: TrackKind) -> Self {
        match kind {
            TrackKind::Video => TransitionKind::CrossDissolve,
            TrackKind::Audio => TransitionKind::ConstantPower,
        }
    }

    /// 놓일 수 있는 트랙 종류.
    pub fn track(self) -> TrackKind {
        match self {
            TransitionKind::CrossDissolve | TransitionKind::DipToBlack => TrackKind::Video,
            TransitionKind::ConstantPower | TransitionKind::ConstantGain | TransitionKind::ExponentialFade => {
                TrackKind::Audio
            }
        }
    }

    /// 두 클립 사이에서 두 클립을 겹쳐 섞는지(아니면 검정·무음을 거친다).
    pub fn mixes(self) -> bool {
        !matches!(self, TransitionKind::DipToBlack)
    }

    /// 소리 페이드의 곡선. 영상 전환은 쓰지 않는다(기본값).
    pub fn audio_curve(self) -> crate::render::AudioCurve {
        match self {
            TransitionKind::ConstantGain => crate::render::AudioCurve::ConstantGain,
            TransitionKind::ExponentialFade => crate::render::AudioCurve::Exponential,
            _ => crate::render::AudioCurve::ConstantPower,
        }
    }

    /// 이름(FilmCraft 한국어 용어).
    pub fn name(self) -> &'static str {
        match self {
            TransitionKind::CrossDissolve => t!("교차 디졸브"),
            TransitionKind::DipToBlack => t!("검정으로 물들이기"),
            TransitionKind::ConstantPower => t!("일정 파워"),
            TransitionKind::ConstantGain => t!("일정 게인"),
            TransitionKind::ExponentialFade => t!("지수 페이드"),
        }
    }
}

/// 트랙 위의 전환: 두 클립 사이(컷)나 클립 한쪽 끝에 걸친다. 자리는 클립을 따라간다: 컷보다
/// `before`프레임 앞에서 시작해 `frames`프레임 이어진다. 컷은 `from`의 끝(없으면 `to`의 시작)이다.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Transition {
    pub id: TransitionId,
    pub kind: TransitionKind,
    /// 나가는 클립(왼쪽). 없으면 검정·무음에서 나타나는 페이드 인이다.
    pub from: Option<ClipId>,
    /// 들어오는 클립(오른쪽). 없으면 검정·무음으로 사라지는 페이드 아웃이다.
    pub to: Option<ClipId>,
    pub frames: i64,
    /// 컷 앞에 걸친 프레임 수(0..=frames).
    pub before: i64,
}

impl Track {
    pub fn new(id: TrackId, kind: TrackKind, name: impl Into<String>) -> Self {
        Self {
            id,
            kind,
            name: name.into(),
            clips: Vec::new(),
            locked: false,
            enabled: true,
            muted: false,
            solo: false,
            sync_lock: true,
            targeted: true,
            patched: false,
            transitions: Vec::new(),
            volume: 0,
            pan: 0,
            channels: TrackChannels::Stereo,
            lanes: TrackLanes::default(),
            automation: AutomationMode::Read,
            record_arm: false,
            output: None,
        }
    }

    /// 이 트랙의 전환(시작 위치 순서).
    pub fn transitions(&self) -> &[Transition] {
        &self.transitions
    }

    /// 전환이 걸친 `[시작, 끝)`과 컷. 그 클립이 이 트랙에 없으면 `None`.
    pub fn transition_span(&self, t: &Transition) -> Option<(SeqFrame, SeqFrame, SeqFrame)> {
        let cut = match (t.from, t.to) {
            (Some(from), _) => self.clip(from)?.end(),
            (None, Some(to)) => self.clip(to)?.start,
            (None, None) => return None,
        };
        let start = SeqFrame(cut.0 - t.before);
        Some((start, SeqFrame(start.0 + t.frames), cut))
    }

    pub fn clips(&self) -> &[Clip] {
        &self.clips
    }

    /// `at`을 포함하는 클립.
    pub fn clip_at(&self, at: SeqFrame) -> Option<&Clip> {
        self.clips.iter().find(|c| c.contains(at))
    }

    pub fn clip(&self, id: ClipId) -> Option<&Clip> {
        self.clips.iter().find(|c| c.id == id)
    }

    pub(crate) fn clip_mut(&mut self, id: ClipId) -> Option<&mut Clip> {
        self.clips.iter_mut().find(|c| c.id == id)
    }

    /// 마지막 클립의 끝.
    pub fn end(&self) -> SeqFrame {
        self.clips.last().map_or(SeqFrame(0), Clip::end)
    }

    /// 빈 구간 `[시작, 끝)`: 시퀀스 처음이나 클립 끝에서 다음 클립 시작까지. 마지막 클립 뒤는
    /// 빈 구간이 아니다(FilmCraft와 같다).
    pub fn gaps(&self) -> Vec<(SeqFrame, SeqFrame)> {
        gaps_of(self.clips.iter().map(|c| (c.start, c.end())))
    }

    /// `[start, end)`에 `except`를 뺀 클립이 하나도 없는지.
    pub fn is_free(&self, start: SeqFrame, end: SeqFrame, except: &[ClipId]) -> bool {
        self.clips
            .iter()
            .all(|c| except.contains(&c.id) || c.end() <= start || c.start >= end)
    }

    /// 클립을 놓는다. 그 자리는 비어 있어야 한다.
    pub(crate) fn place(&mut self, clip: Clip) {
        debug_assert!(clip.frames > 0, "empty clip {clip:?}");
        debug_assert!(
            self.is_free(clip.start, clip.end(), &[]),
            "{clip:?} overlaps on {:?}",
            self.id
        );
        let index = self.clips.partition_point(|c| c.start < clip.start);
        self.clips.insert(index, clip);
    }

    pub(crate) fn remove(&mut self, id: ClipId) -> Option<Clip> {
        let index = self.clips.iter().position(|c| c.id == id)?;
        Some(self.clips.remove(index))
    }

    /// `at`을 안쪽에 품은 클립을 둘로 나눈다. 왼쪽이 원래 ID를 유지하고, 오른쪽은 새 ID와
    /// (연결돼 있었으면) `links`가 정한 새 연결을 받는다. 나눴으면 오른쪽 ID를 돌려준다.
    pub(crate) fn split(
        &mut self,
        at: SeqFrame,
        rate: FrameRate,
        ids: &mut Ids,
        links: &mut LinkMap,
    ) -> Option<ClipId> {
        let index = self.clips.iter().position(|c| c.start < at && at < c.end())?;
        let left = &mut self.clips[index];
        let (left_source, right_source) = left.split_sources(at, rate);
        // 오른쪽 조각의 머리가 정지 구간이나 거꾸로 재생 안이면 남은 만큼만 지닌다.
        let right_remap = left.remap_after_start_move(at.0 - left.start.0, rate);
        let right = Clip {
            id: ClipId(ids.fresh()),
            asset: left.asset,
            start: at,
            frames: left.end().0 - at.0,
            source_in: right_source,
            link: links.relink(left.link, ids),
            disabled: left.disabled,
            effects: left.effects,
            keyframes: left.keyframes.clone(),
            pace: left.pace,
            remap: right_remap,
            fx: left.fx.clone(),
            graphic: left.graphic.clone(),
            masks: left.masks.clone(),
            name: left.name.clone(),
            channels: left.channels.clone(),
            essential: left.essential.clone(),
            multicam: left.multicam,
            label: left.label,
            group: left.group,
            remix: left.remix.clone(),
        };
        left.frames = at.0 - left.start.0;
        left.source_in = left_source;
        let (left_id, id) = (left.id, right.id);
        self.clips.insert(index + 1, right);
        // 나눈 클립 끝에 걸린 전환은 끝을 가진 오른쪽 조각을 따라간다.
        for t in self.transitions.iter_mut().filter(|t| t.from == Some(left_id)) {
            t.from = Some(id);
        }
        Some(id)
    }

    /// `[start, end)`의 내용을 지운다(간격이 남는다). 걸친 클립은 잘라 남긴다.
    pub(crate) fn clear(
        &mut self,
        start: SeqFrame,
        end: SeqFrame,
        rate: FrameRate,
        ids: &mut Ids,
        links: &mut LinkMap,
    ) {
        if start >= end {
            return;
        }
        self.split(start, rate, ids, links);
        self.split(end, rate, ids, links);
        self.clips.retain(|c| c.end() <= start || c.start >= end);
    }

    /// `from` 이후에 시작하는 클립을 `delta`만큼 옮긴다.
    pub(crate) fn shift(&mut self, from: SeqFrame, delta: i64) {
        for clip in self.clips.iter_mut().filter(|c| c.start >= from) {
            clip.start.0 += delta;
        }
    }

    /// 순서와 겹침 규칙을 지키는지(파일에서 읽은 트랙 검사용).
    pub(crate) fn is_well_formed(&self) -> bool {
        self.clips.iter().all(|c| c.frames > 0 && c.start.0 >= 0)
            && self.clips.windows(2).all(|w| w[0].end() <= w[1].start)
    }
}

/// 새 ID를 나눠 주는 곳. 문서 안의 모든 ID(자산, 클립, 트랙, 연결)가 여기서 나온다.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Ids {
    last: u64,
}

impl Ids {
    pub fn fresh(&mut self) -> u64 {
        self.last += 1;
        self.last
    }

    /// 읽어 들인 문서의 ID보다 큰 값부터 나눠 주게 한다.
    pub(crate) fn at_least(&mut self, used: u64) {
        self.last = self.last.max(used);
    }
}

/// 한 편집 안에서 클립을 나눌 때 오른쪽 조각들의 새 연결. 같은 묶음의 영상과 소리를
/// 같은 자리에서 나누면 오른쪽 조각끼리 다시 한 묶음이 된다.
#[derive(Default)]
pub(crate) struct LinkMap(HashMap<LinkId, LinkId>);

impl LinkMap {
    pub fn relink(&mut self, old: Option<LinkId>, ids: &mut Ids) -> Option<LinkId> {
        old.map(|old| *self.0.entry(old).or_insert_with(|| LinkId(ids.fresh())))
    }
}

/// 시작·끝 표시. 끝 표시는 구간에 들어가는 마지막 프레임이다(그 프레임까지 포함).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Marks<T> {
    pub mark_in: Option<T>,
    pub mark_out: Option<T>,
}

impl<T> Marks<T> {
    pub fn is_empty(&self) -> bool {
        self.mark_in.is_none() && self.mark_out.is_none()
    }
}

/// 마커 ▸ 분할 표시(FilmCraft `SplitMarks`): 영상만·소리만의 시작·끝 표시(J·L 컷). 없는 쪽은 보통 표시를
/// 따른다. 보통 시작 표시를 바꾸면 두 시작 분할 표시가, 끝 표시를 바꾸면 두 끝 분할 표시가 지워진다.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SplitMarks<T> {
    pub video_in: Option<T>,
    pub video_out: Option<T>,
    pub audio_in: Option<T>,
    pub audio_out: Option<T>,
}

impl<T: Copy + PartialEq> SplitMarks<T> {
    pub fn is_empty(&self) -> bool {
        self.video_in.is_none() && self.video_out.is_none() && self.audio_in.is_none() && self.audio_out.is_none()
    }

    /// 보통 표시가 `old`에서 `new`로 바뀌었으면 그 쪽(시작·끝)의 분할 표시를 지운다.
    pub(crate) fn follow(&mut self, old: Marks<T>, new: Marks<T>) {
        if old.mark_in != new.mark_in {
            (self.video_in, self.audio_in) = (None, None);
        }
        if old.mark_out != new.mark_out {
            (self.video_out, self.audio_out) = (None, None);
        }
    }
}

/// 시퀀스. 트랙은 비디오 V1(맨 아래)부터, 오디오 A1(맨 위)부터 차례로 있다.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sequence {
    /// 프로젝트 안의 식별자. 원본과 같은 번호를 나눠 쓰므로, 다른 시퀀스의 클립이 이 시퀀스를 원본처럼
    /// 가리킬 수 있다(중첩). 시퀀스가 하나뿐이던 옛 파일에는 없다(읽을 때 새로 준다).
    #[serde(default = "no_id")]
    pub(crate) id: AssetId,
    pub name: String,
    pub(crate) output: OutputSettings,
    /// 오디오 샘플 레이트. 첫 영상을 따른다.
    pub(crate) sample_rate: u32,
    pub(crate) video: Vec<Track>,
    pub(crate) audio: Vec<Track>,
    /// 시퀀스의 시작·끝 표시(구간 삭제와 3점 편집에 쓴다).
    #[serde(default)]
    pub(crate) marks: Marks<SeqFrame>,
    /// 시퀀스의 분할 표시.
    #[serde(default, skip_serializing_if = "SplitMarks::is_empty")]
    pub(crate) split: SplitMarks<SeqFrame>,
    /// 시퀀스 마커(시간순). 마커 ▸ 시퀀스 마커 리플이 켜져 있을 때만 리플 편집을 따라간다(FilmCraft와 같다).
    #[serde(default)]
    pub(crate) markers: Vec<Marker>,
    /// 자막 트랙(C1부터, 타임라인 맨 위부터).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) captions: Vec<CaptionTrack>,
    /// 믹스(마스터) 트랙.
    #[serde(default, skip_serializing_if = "is_default")]
    pub(crate) mix: MixStrip,
    /// 오디오 서브믹스 트랙(클립이 없다, 믹서에만 보인다): 트랙과 앞의 서브믹스가 보낸 소리를 모아 그 출력(뒤의
    /// 서브믹스나 믹스)으로 보낸다(FilmCraft와 같다).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) submixes: Vec<Track>,
    /// 멀티 카메라 소스 시퀀스이면 그 카메라들.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) multicam: Option<crate::multicam::MulticamSource>,
    /// 병합된 클립(클립 ▸ 클립 병합…이 만든 시퀀스). 프로젝트 패널에 그렇게 보이는 것 말고는 보통 시퀀스다.
    #[serde(default, skip_serializing_if = "is_default")]
    pub(crate) merged: bool,
    /// 색상 관리(HDR·로그 원본을 SDR로 바꾸는 방법).
    #[serde(default, skip_serializing_if = "is_default")]
    pub(crate) sdr: crate::SdrConversion,
}

/// 아직 번호를 받지 않은 시퀀스의 식별자.
pub(crate) fn no_id() -> AssetId {
    AssetId(0)
}

/// 자막 트랙: 겹치지 않는 자막이 시간순으로 놓인다. 동기화 잠금이면 리플 편집 때 영상과 함께
/// 밀리고 당겨진다.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CaptionTrack {
    pub id: TrackId,
    pub name: String,
    pub(crate) captions: Vec<Caption>,
    /// 이 트랙의 자막 모양.
    #[serde(default)]
    pub style: crate::captions::CaptionStyle,
    /// 눈: 프로그램 모니터와 번인에 보인다.
    pub visible: bool,
    pub locked: bool,
    pub sync_lock: bool,
}

/// 자막 한 칸: `[start, start + frames)` 동안 보이는 글(줄바꿈은 `\n`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Caption {
    pub id: CaptionId,
    pub start: SeqFrame,
    pub frames: i64,
    pub text: String,
}

impl Caption {
    pub fn end(&self) -> SeqFrame {
        SeqFrame(self.start.0 + self.frames)
    }
}

impl CaptionTrack {
    pub fn captions(&self) -> &[Caption] {
        &self.captions
    }

    /// `at`에 보이는 자막.
    pub fn caption_at(&self, at: SeqFrame) -> Option<&Caption> {
        self.captions.iter().find(|c| c.start <= at && at < c.end())
    }
}

/// 새 시퀀스의 트랙 수(프리미어·FilmCraft와 같다).
const DEFAULT_TRACKS: usize = 3;

impl Sequence {
    /// 비디오 3개, 오디오 3개 트랙을 가진 빈 시퀀스. 모든 트랙이 대상이고 V1과 A1에 소스가
    /// 패치된다(FilmCraft와 같다).
    pub fn new(name: impl Into<String>, output: OutputSettings, sample_rate: u32, ids: &mut Ids) -> Self {
        let mut make = |kind: TrackKind, prefix: char| -> Vec<Track> {
            (1..=DEFAULT_TRACKS)
                .map(|n| {
                    let mut track = Track::new(TrackId(ids.fresh()), kind, format!("{prefix}{n}"));
                    track.patched = n == 1;
                    track
                })
                .collect()
        };
        let video = make(TrackKind::Video, 'V');
        let audio = make(TrackKind::Audio, 'A');
        Self {
            id: no_id(),
            name: name.into(),
            output,
            sample_rate,
            video,
            audio,
            marks: Marks::default(),
            split: SplitMarks::default(),
            markers: Vec::new(),
            captions: Vec::new(),
            mix: MixStrip::default(),
            submixes: Vec::new(),
            multicam: None,
            merged: false,
            sdr: crate::SdrConversion::default(),
        }
    }

    /// 믹스 페이더의 고정 값과 키프레임을 `gain`(0.1 dB)만큼 옮긴다(페이더 범위 안에서).
    pub(crate) fn shift_mix(&mut self, gain: i32) -> Result<(), crate::edit::EditError> {
        let (lo, hi) = Lane::Volume.range();
        let mix = &mut self.mix;
        let before = (mix.volume, mix.lanes.clone());
        mix.volume = (mix.volume + gain).clamp(lo, hi);
        for key in &mut mix.lanes {
            key.value = (key.value + gain).clamp(lo, hi);
        }
        if (mix.volume, &mix.lanes) == (before.0, &before.1) {
            return Err(crate::edit::EditError::Unchanged);
        }
        Ok(())
    }

    /// 오디오 서브믹스 트랙(믹서 순서).
    pub fn submix_tracks(&self) -> &[Track] {
        &self.submixes
    }

    /// `track`의 소리가 믹스에 가기 전에 지나는 서브믹스들(차례대로). 없는 서브믹스나 앞의 서브믹스를 가리키면 거기서
    /// 믹스로 간다.
    pub fn route(&self, track: &Track) -> Vec<&Track> {
        let mut route = Vec::new();
        let mut after = self.submixes.iter().position(|t| t.id == track.id);
        let mut output = track.output;
        while let Some(at) = output.and_then(|o| self.submixes.iter().position(|t| t.id == o)) {
            if after.is_some_and(|a| at <= a) {
                break;
            }
            route.push(&self.submixes[at]);
            after = Some(at);
            output = self.submixes[at].output;
        }
        route
    }

    /// 새 서브믹스 트랙(`서브믹스 N`)을 맨 뒤에 더한다.
    pub(crate) fn add_submix(&mut self, channels: TrackChannels, ids: &mut Ids) -> TrackId {
        let id = TrackId(ids.fresh());
        let mut track = Track::new(id, TrackKind::Audio, tf!("서브믹스 {n}", n = self.submixes.len() + 1));
        track.channels = channels;
        self.submixes.push(track);
        id
    }

    /// 서브믹스 트랙을 지운다. 그리로 보내던 줄은 믹스로 보낸다(FilmCraft와 같다).
    pub(crate) fn delete_submix(&mut self, id: TrackId) -> Result<(), crate::edit::EditError> {
        let at = self
            .submixes
            .iter()
            .position(|t| t.id == id)
            .ok_or(crate::edit::EditError::NoSuchTrack)?;
        self.submixes.remove(at);
        for track in self.audio.iter_mut().chain(&mut self.submixes) {
            if track.output == Some(id) {
                track.output = None;
            }
        }
        Ok(())
    }

    /// 오디오 트랙이나 서브믹스의 출력을 `output`(서브믹스, 없으면 믹스)으로 한다. 서브믹스는 그 뒤의 서브믹스로만
    /// 보낼 수 있다(되먹임이 없게).
    pub(crate) fn set_output(&mut self, track: TrackId, output: Option<TrackId>) -> Result<(), crate::edit::EditError> {
        use crate::edit::EditError;
        let me = self.submixes.iter().position(|t| t.id == track);
        if let Some(o) = output {
            let to = self
                .submixes
                .iter()
                .position(|t| t.id == o)
                .ok_or(EditError::NoSuchTrack)?;
            if me.is_some_and(|m| to <= m) {
                return Err(EditError::NoSuchTrack);
            }
        }
        let t = match me {
            Some(m) => &mut self.submixes[m],
            None => self
                .audio
                .iter_mut()
                .find(|t| t.id == track)
                .ok_or(EditError::NoSuchTrack)?,
        };
        if std::mem::replace(&mut t.output, output) == output {
            return Err(EditError::Unchanged);
        }
        Ok(())
    }

    pub fn id(&self) -> AssetId {
        self.id
    }

    /// 믹스(마스터) 트랙.
    pub fn mix(&self) -> &MixStrip {
        &self.mix
    }

    /// 믹서 줄의 재생에서 들리는 값(믹스는 볼륨만 있다).
    pub fn strip_value(&self, strip: Strip, lane: Lane, at: Tick) -> Option<f64> {
        match strip {
            Strip::Track(id) => Some(self.track(id)?.lane_value(lane, at)),
            Strip::Mix => (lane == Lane::Volume).then(|| self.mix.value(at)),
        }
    }

    /// 믹서 줄의 키프레임들(믹스는 볼륨만).
    pub fn strip_keys(&self, strip: Strip, lane: Lane) -> &[LaneKey] {
        match strip {
            Strip::Track(id) => self.track(id).map_or(&[], |t| t.lanes.of(lane)),
            Strip::Mix if lane == Lane::Volume => &self.mix.lanes,
            Strip::Mix => &[],
        }
    }

    /// 믹서 줄의 (키프레임, 고정 값, 자동화 모드)를 고친다. 오디오 트랙이나 믹스의 볼륨이 아니면
    /// [`EditError::NoSuchTrack`](crate::edit::EditError::NoSuchTrack).
    fn with_strip<R>(
        &mut self,
        strip: Strip,
        lane: Lane,
        f: impl FnOnce(&mut Vec<LaneKey>, &mut i32, &mut AutomationMode) -> R,
    ) -> Result<R, crate::edit::EditError> {
        use crate::edit::EditError;
        match strip {
            Strip::Track(id) => {
                let t = self
                    .track_mut(id)
                    .filter(|t| t.kind == TrackKind::Audio)
                    .ok_or(EditError::NoSuchTrack)?;
                let mut fixed = t.lane_static(lane);
                let out = f(t.lanes.of_mut(lane), &mut fixed, &mut t.automation);
                match lane {
                    Lane::Volume => t.volume = fixed,
                    Lane::Pan => t.pan = fixed,
                    Lane::Mute => t.muted = fixed != 0,
                }
                Ok(out)
            }
            Strip::Mix if lane == Lane::Volume => {
                let mix = &mut self.mix;
                Ok(f(&mut mix.lanes, &mut mix.volume, &mut mix.automation))
            }
            Strip::Mix => Err(EditError::NoSuchTrack),
        }
    }

    /// 믹서의 컨트롤을 놓았을 때(FilmCraft `mixer.setValue`): 줄에 키프레임이 있고 자동화를 읽으면 `at`에 키프레임을
    /// 넣고(있으면 바꾸고), 아니면 고정 값을 바꾼다. 값은 줄의 범위로 맞춘다. 그대로면
    /// [`EditError::Unchanged`](crate::edit::EditError::Unchanged).
    pub fn set_strip_value(
        &mut self,
        strip: Strip,
        lane: Lane,
        value: i32,
        at: Tick,
    ) -> Result<(), crate::edit::EditError> {
        let (lo, hi) = lane.range();
        let value = value.clamp(lo, hi);
        let changed = self.with_strip(strip, lane, |keys, fixed, mode| {
            if mode.reads() && !keys.is_empty() {
                put_key(keys, LaneKey { at, value })
            } else {
                std::mem::replace(fixed, value) != value
            }
        })?;
        if changed {
            Ok(())
        } else {
            Err(crate::edit::EditError::Unchanged)
        }
    }

    /// 믹서 줄의 자동화 모드.
    pub fn set_automation(&mut self, strip: Strip, mode: AutomationMode) -> Result<(), crate::edit::EditError> {
        let changed = self.with_strip(strip, Lane::Volume, |_, _, m| std::mem::replace(m, mode) != mode)?;
        if changed {
            Ok(())
        } else {
            Err(crate::edit::EditError::Unchanged)
        }
    }

    /// 트랙 키프레임을 넣는다(FilmCraft `mixer.setKeyframe`, 펜 도구나 ⌘-클릭). 같은 시각에 있으면 값을 바꾼다.
    pub fn add_lane_key(
        &mut self,
        strip: Strip,
        lane: Lane,
        at: Tick,
        value: i32,
    ) -> Result<(), crate::edit::EditError> {
        if at.0 < 0 {
            return Err(crate::edit::EditError::BeforeStart);
        }
        let (lo, hi) = lane.range();
        let value = value.clamp(lo, hi);
        self.with_strip(strip, lane, |keys, _, _| put_key(keys, LaneKey { at, value }))?;
        Ok(())
    }

    /// 트랙 키프레임을 옮기고 값을 바꾼다(FilmCraft `mixer.moveKeyframe`): 시각은 이웃 키프레임 사이(한 틱 떨어진
    /// 곳까지)와 0 이후로 맞춘다.
    pub fn move_lane_key(
        &mut self,
        strip: Strip,
        lane: Lane,
        at: Tick,
        to: Tick,
        value: i32,
    ) -> Result<(), crate::edit::EditError> {
        use crate::edit::EditError;
        let (lo, hi) = lane.range();
        let value = value.clamp(lo, hi);
        self.with_strip(strip, lane, |keys, _, _| {
            let i = keys.iter().position(|k| k.at == at).ok_or(EditError::NoKeyframe)?;
            let before = keys.remove(i);
            let low = i.checked_sub(1).map_or(0, |j| keys[j].at.0 + 1);
            let high = keys.get(i).map_or(i64::MAX, |n| n.at.0 - 1);
            let key = LaneKey {
                at: Tick(to.0.clamp(low, high.max(low))),
                value,
            };
            // 이웃 사이로 맞추므로 순서는 그대로다.
            keys.insert(i, key);
            if key == before {
                Err(EditError::Unchanged)
            } else {
                Ok(())
            }
        })?
    }

    /// 트랙 키프레임을 지운다(FilmCraft `mixer.deleteKeyframe`). 마지막 것을 지우면 고정 값이 다시 들린다.
    pub fn delete_lane_key(&mut self, strip: Strip, lane: Lane, at: Tick) -> Result<(), crate::edit::EditError> {
        use crate::edit::EditError;
        self.with_strip(strip, lane, |keys, _, _| {
            let i = keys.iter().position(|k| k.at == at).ok_or(EditError::NoKeyframe)?;
            keys.remove(i);
            Ok(())
        })?
    }

    pub fn marks(&self) -> Marks<SeqFrame> {
        self.marks
    }

    pub fn split_marks(&self) -> SplitMarks<SeqFrame> {
        self.split
    }

    /// 시퀀스 마커(시간순).
    pub fn markers(&self) -> &[Marker] {
        &self.markers
    }

    /// 마커를 더한다. 같은 자리에도 여러 개를 둘 수 있다(FilmCraft와 같다).
    pub(crate) fn add_marker(&mut self, marker: Marker) {
        self.markers.push(marker);
        self.markers.sort_by_key(|m| m.at);
    }

    /// 마커 하나.
    pub fn marker(&self, id: crate::model::MarkerId) -> Option<&Marker> {
        self.markers.iter().find(|m| m.id == id)
    }

    /// `at`에 있는 마커를 지운다. 지운 것이 없으면 `false`.
    pub(crate) fn clear_marker(&mut self, at: SeqFrame) -> bool {
        let before = self.markers.len();
        self.markers.retain(|m| m.at != at);
        self.markers.len() != before
    }

    /// 표시한 구간 `[시작, 끝 + 1)`. 표시가 없는 쪽은 시퀀스의 처음과 끝이다.
    pub fn marked_range(&self) -> (SeqFrame, SeqFrame) {
        let start = self.marks.mark_in.unwrap_or(SeqFrame(0));
        let end = self
            .marks
            .mark_out
            .map_or(SeqFrame(self.duration()), |o| SeqFrame(o.0 + 1));
        (start, end)
    }

    pub fn output(&self) -> OutputSettings {
        self.output
    }

    pub fn frame_rate(&self) -> FrameRate {
        self.output.frame_rate
    }

    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// 색상 관리: HDR·로그 원본을 SDR로 바꾸는 방법.
    pub fn sdr(&self) -> crate::SdrConversion {
        self.sdr
    }

    /// 비디오 트랙(V1부터).
    pub fn video_tracks(&self) -> &[Track] {
        &self.video
    }

    /// 오디오 트랙(A1부터).
    pub fn audio_tracks(&self) -> &[Track] {
        &self.audio
    }

    /// 모든 트랙(비디오, 오디오 순).
    pub fn tracks(&self) -> impl Iterator<Item = &Track> {
        self.video.iter().chain(&self.audio)
    }

    /// 맨 위 비디오 트랙 위나 맨 아래 오디오 트랙 아래에 새 트랙(V4, A4…)을 더한다.
    pub(crate) fn add_track(&mut self, kind: TrackKind, ids: &mut Ids) -> TrackId {
        self.insert_tracks(kind, 1, usize::MAX, ids)[0]
    }

    /// 그 종류의 트랙 `after`개 뒤(0이면 맨 앞, 비디오는 V1 아래·오디오는 A1 위)에 새 트랙
    /// `count`개를 넣는다. 트랙 이름(V1, A2…)은 자리 순서로 다시 붙인다(FilmCraft와 같다).
    pub(crate) fn insert_tracks(&mut self, kind: TrackKind, count: usize, after: usize, ids: &mut Ids) -> Vec<TrackId> {
        let tracks = self.tracks_of_mut(kind);
        let at = after.min(tracks.len());
        let made: Vec<TrackId> = (0..count).map(|_| TrackId(ids.fresh())).collect();
        for (i, id) in made.iter().enumerate() {
            tracks.insert(at + i, Track::new(*id, kind, ""));
        }
        renumber(tracks);
        made
    }

    /// 그 종류의 트랙들(비디오는 V1부터, 오디오는 A1부터).
    pub(crate) fn tracks_of(&self, kind: TrackKind) -> &[Track] {
        match kind {
            TrackKind::Video => &self.video,
            TrackKind::Audio => &self.audio,
        }
    }

    pub(crate) fn tracks_of_mut(&mut self, kind: TrackKind) -> &mut Vec<Track> {
        match kind {
            TrackKind::Video => &mut self.video,
            TrackKind::Audio => &mut self.audio,
        }
    }

    pub(crate) fn tracks_mut(&mut self) -> impl Iterator<Item = &mut Track> {
        self.video.iter_mut().chain(&mut self.audio)
    }

    /// 트랙(서브믹스 포함).
    pub fn track(&self, id: TrackId) -> Option<&Track> {
        self.tracks().chain(&self.submixes).find(|t| t.id == id)
    }

    pub(crate) fn track_mut(&mut self, id: TrackId) -> Option<&mut Track> {
        self.video
            .iter_mut()
            .chain(&mut self.audio)
            .chain(&mut self.submixes)
            .find(|t| t.id == id)
    }

    /// 모든 클립.
    pub fn clips(&self) -> impl Iterator<Item = &Clip> {
        self.tracks().flat_map(|t| t.clips.iter())
    }

    /// 전환과 그 트랙.
    pub fn transition(&self, id: TransitionId) -> Option<(&Track, &Transition)> {
        self.tracks()
            .find_map(|t| t.transitions.iter().find(|x| x.id == id).map(|x| (t, x)))
    }

    /// 클립과 그 트랙.
    pub fn clip(&self, id: ClipId) -> Option<(&Track, &Clip)> {
        self.tracks().find_map(|t| t.clip(id).map(|c| (t, c)))
    }

    /// 시퀀스 길이: 가장 늦게 끝나는 클립이나 자막의 끝(프레임).
    pub fn duration(&self) -> i64 {
        let clips = self.tracks().map(|t| t.end().0);
        let captions = self.captions.iter().flat_map(|t| t.captions.last().map(|c| c.end().0));
        clips.chain(captions).max().unwrap_or(0)
    }

    /// 자막 트랙(C1부터).
    pub fn caption_tracks(&self) -> &[CaptionTrack] {
        &self.captions
    }

    /// 자막과 그 트랙.
    pub fn caption(&self, id: CaptionId) -> Option<(&CaptionTrack, &Caption)> {
        self.captions
            .iter()
            .find_map(|t| t.captions.iter().find(|c| c.id == id).map(|c| (t, c)))
    }

    /// `at`에 보이는 자막들(보이는 트랙만, C1부터).
    pub fn captions_at(&self, at: SeqFrame) -> Vec<&Caption> {
        self.captions
            .iter()
            .filter(|t| t.visible)
            .filter_map(|t| t.caption_at(at))
            .collect()
    }

    pub fn is_empty(&self) -> bool {
        self.clips().next().is_none()
    }

    /// 클립과 같은 묶음에 있는 클립들(자기 자신 포함, 트랙 순서).
    /// 클립과 같은 그룹(클립 ▸ 그룹)의 클립들과, `links`면 그 연결 클립들(더 붙는 것이 없을 때까지: 그룹에 든
    /// 클립의 연결 클립은 그 그룹을 데려온다, FilmCraft `with_groups_and_links`).
    pub fn grouped(&self, clips: &[ClipId], links: bool) -> Vec<ClipId> {
        let mut out: Vec<ClipId> = Vec::new();
        for c in clips {
            if !out.contains(c) && self.clip(*c).is_some() {
                out.push(*c);
            }
        }
        loop {
            let before = out.len();
            let groups: Vec<LinkId> = out
                .iter()
                .filter_map(|c| self.clip(*c).and_then(|(_, c)| c.group))
                .collect();
            for c in self.clips() {
                let joins = c.group.is_some_and(|g| groups.contains(&g))
                    || links
                        && c.link.is_some()
                        && out.iter().any(|o| self.clip(*o).is_some_and(|(_, o)| o.link == c.link));
                if joins && !out.contains(&c.id) {
                    out.push(c.id);
                }
            }
            if out.len() == before {
                return out;
            }
        }
    }

    /// 클립 ▸ 그룹(⌘G): 클립들을 새 그룹 하나로 묶는다.
    pub fn group_clips(&mut self, clips: &[ClipId], ids: &mut Ids) -> Result<(), crate::edit::EditError> {
        if clips.is_empty() {
            return Err(crate::edit::EditError::NothingSelected);
        }
        let group = LinkId(ids.fresh());
        for id in clips {
            let track = self.track_of(*id)?;
            self.track_mut(track)
                .expect("found")
                .clip_mut(*id)
                .expect("found")
                .group = Some(group);
        }
        Ok(())
    }

    /// 클립 ▸ 그룹 해제(⇧⌘G): 클립들을 그룹에서 뺀다.
    pub fn ungroup_clips(&mut self, clips: &[ClipId]) -> Result<(), crate::edit::EditError> {
        let mut changed = false;
        for id in clips {
            let track = self.track_of(*id)?;
            let clip = self.track_mut(track).expect("found").clip_mut(*id).expect("found");
            changed |= clip.group.take().is_some();
        }
        if changed {
            Ok(())
        } else {
            Err(crate::edit::EditError::Unchanged)
        }
    }

    pub fn linked(&self, id: ClipId) -> Vec<ClipId> {
        match self.clip(id).and_then(|(_, c)| c.link) {
            Some(link) => self.clips().filter(|c| c.link == Some(link)).map(|c| c.id).collect(),
            None if self.clip(id).is_some() => vec![id],
            None => Vec::new(),
        }
    }

    /// 클립 ▸ 이름 바꾸기…(FilmCraft `clip.rename`): 클립들(연결된 영상과 소리를 함께)의 이름을 `name`(앞뒤
    /// 공백을 뺀 것)으로. 빈 이름은 [`EditError::EmptyName`], 모두 이미 그 이름이면 [`EditError::Unchanged`],
    /// 잠긴 트랙의 클립이 있으면 [`EditError::TrackLocked`].
    pub fn rename_clips(&mut self, clips: &[ClipId], name: &str) -> Result<(), crate::edit::EditError> {
        let name = name.trim();
        if name.is_empty() {
            return Err(crate::edit::EditError::EmptyName);
        }
        if clips.is_empty() {
            return Err(crate::edit::EditError::NothingSelected);
        }
        let mut changed = false;
        for id in clips {
            let track = self.clip(*id).ok_or(crate::edit::EditError::ClipNotFound(*id))?.0.id;
            self.unlocked(track)?;
            let clip = self
                .track_mut(track)
                .and_then(|t| t.clip_mut(*id))
                .ok_or(crate::edit::EditError::ClipNotFound(*id))?;
            changed |= clip.name.as_deref() != Some(name);
            clip.name = Some(name.to_string());
        }
        if changed {
            Ok(())
        } else {
            Err(crate::edit::EditError::Unchanged)
        }
    }

    /// 클립 수정 ▸ 오디오 채널(FilmCraft `clip.audioChannels`의 `channels`): `clips` 가운데 오디오 트랙의 클립들이
    /// 재생할 원본 채널을 `channels`로(비면 기본). 영상 클립은 건너뛴다. 오디오 클립이 없으면
    /// [`EditError::NothingSelected`], 모두 이미 그렇게 재생하면 [`EditError::Unchanged`].
    pub fn set_clip_channels(&mut self, clips: &[ClipId], channels: &[u16]) -> Result<(), crate::edit::EditError> {
        use crate::edit::EditError;
        let mut audio = Vec::new();
        for id in clips {
            let (track, _) = self.clip(*id).ok_or(EditError::ClipNotFound(*id))?;
            if track.kind == TrackKind::Audio {
                self.unlocked(track.id)?;
                audio.push((track.id, *id));
            }
        }
        if audio.is_empty() {
            return Err(EditError::NothingSelected);
        }
        let mut changed = false;
        for (track, id) in audio {
            let clip = self
                .track_mut(track)
                .and_then(|t| t.clip_mut(id))
                .ok_or(EditError::ClipNotFound(id))?;
            changed |= clip.channels != channels;
            clip.channels = channels.to_vec();
        }
        if changed { Ok(()) } else { Err(EditError::Unchanged) }
    }

    /// 시퀀스의 빈 구간: 어느 트랙에도 클립이나 자막이 없는 구간 중 `[start, end)` 안에 있는 것.
    pub fn gaps(&self, start: SeqFrame, end: SeqFrame) -> Vec<(SeqFrame, SeqFrame)> {
        let captions = self
            .captions
            .iter()
            .flat_map(|t| t.captions.iter().map(|c| (c.start, c.end())));
        let mut spans: Vec<(SeqFrame, SeqFrame)> = self.clips().map(|c| (c.start, c.end())).chain(captions).collect();
        spans.sort_unstable();
        let mut gaps = gaps_of(spans.into_iter());
        gaps.retain(|&(s, e)| s >= start && e <= end);
        gaps
    }

    /// 편집 지점: 모든 클립의 시작과 끝, 오름차순.
    pub fn edit_points(&self) -> Vec<SeqFrame> {
        let mut points: Vec<SeqFrame> = self.clips().flat_map(|c| [c.start, c.end()]).collect();
        points.sort_unstable();
        points.dedup();
        points
    }

    /// 파일에서 읽은 시퀀스가 규칙(트랙마다 순서·겹침 없음, ID 중복 없음)을 지키는지.
    pub(crate) fn is_well_formed(&self) -> bool {
        let mut ids: Vec<u64> = self.clips().map(|c| c.id.0).collect();
        let count = ids.len();
        ids.sort_unstable();
        ids.dedup();
        ids.len() == count
            && self.video.iter().all(|t| t.kind == TrackKind::Video)
            && self.audio.iter().all(|t| t.kind == TrackKind::Audio)
            && self
                .submixes
                .iter()
                .all(|t| t.kind == TrackKind::Audio && t.clips.is_empty())
            && self.tracks().all(Track::is_well_formed)
    }

    /// 문서 안에서 쓰인 가장 큰 ID.
    pub(crate) fn largest_id(&self) -> u64 {
        self.tracks()
            .chain(&self.submixes)
            .flat_map(|t| {
                std::iter::once(t.id.0)
                    .chain(
                        t.clips
                            .iter()
                            // 그래픽 클립의 캔버스 번호(가장 큰 수)는 번호를 매긴 것이 아니다.
                            .flat_map(|c| {
                                let asset = if c.asset == crate::graphic::GRAPHIC_ASSET {
                                    0
                                } else {
                                    c.asset.0
                                };
                                [c.id.0, asset, c.link.map_or(0, |l| l.0)]
                            }),
                    )
                    .chain(t.transitions.iter().map(|x| x.id.0))
            })
            .chain(
                self.captions
                    .iter()
                    .flat_map(|t| std::iter::once(t.id.0).chain(t.captions.iter().map(|c| c.id.0))),
            )
            .chain(self.markers.iter().map(|m| m.id.0))
            .max()
            .unwrap_or(0)
    }
}

/// 트랙 이름을 자리 순서(V1, V2… / A1, A2…)로 붙인다.
pub(crate) fn renumber(tracks: &mut [Track]) {
    for (i, t) in tracks.iter_mut().enumerate() {
        let prefix = match t.kind {
            TrackKind::Video => 'V',
            TrackKind::Audio => 'A',
        };
        t.name = format!("{prefix}{}", i + 1);
    }
}

/// 시작순으로 놓인 구간들 사이의 빈 구간(0부터).
fn gaps_of(spans: impl Iterator<Item = (SeqFrame, SeqFrame)>) -> Vec<(SeqFrame, SeqFrame)> {
    let mut gaps = Vec::new();
    let mut covered = SeqFrame(0);
    for (start, end) in spans {
        if start > covered {
            gaps.push((covered, start));
        }
        covered = covered.max(end);
    }
    gaps
}
