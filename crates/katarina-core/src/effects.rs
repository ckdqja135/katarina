//! 클립의 고정 효과: 모션(위치·비율·비율 너비·균일 비율·회전·기준점·깜박임 방지 필터), 불투명도(불투명도·혼합
//! 모드), 볼륨(FilmCraft·프리미어의 효과 컨트롤 맨 위 효과들, `crates/project/src/effect.rs`).
//!
//! 값은 0.1 단위의 정수로 둔다. 정확히 같은지 비교할 수 있어 렌더 계획이 같은 효과의 구간을 합치고,
//! 저장한 값이 그대로 돌아온다. 비율 100%는 화면에 맞춘 크기다(FilmCraft의 "프레임 크기로 비율
//! 조정"을 켠 것과 같다). 클립 ▸ 비디오 옵션 ▸ 프레임 크기로 비율 조정을 끄면 원본 픽셀 크기가 기준이다.
//!
//! **키프레임**: 속성마다 시계(애니메이션)를 켜면 원본 시각에 값을 찍고, 그 사이는 선형으로 바뀐다
//! (FilmCraft `crates/project/src/keyframe.rs`의 기본 보간). 첫 키프레임 앞은 첫 값, 마지막 뒤는 마지막
//! 값이다. 시각은 원본 시각이라 클립을 자르거나 옮겨도 키프레임은 영상 내용에 붙어 따라간다. 시계가
//! 켜진 속성의 값을 바꾸면 재생 헤드 자리(클립 안으로 맞춘다)의 키프레임을 만들거나 고친다.

use katarina_i18n::{t, tc};
use serde::{Deserialize, Serialize};

use crate::keyframe::Interp;

use crate::blend::Blend;
use crate::edit::EditError;
use crate::model::ClipId;
use crate::time::{FrameRate, SeqFrame, Tick};
use crate::timeline::{Clip, Sequence};

/// 클립 하나의 고정 효과. 영상 클립은 모션과 불투명도를, 소리 클립은 볼륨을 쓴다.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct Effects {
    /// 클립 가운데가 놓이는 화면 위치(시퀀스 픽셀, 0.1 단위). `None`이면 화면 가운데.
    pub position: Option<(i32, i32)>,
    /// 비율(0.1% 단위, 1000이 100%). 화면에 맞춘 크기(프레임 크기로 비율 조정이 꺼져 있으면 원본 크기)에 곱한다.
    pub scale: i32,
    /// 회전(0.1° 단위, 시계 방향).
    pub rotation: i32,
    /// 기준점: 원본 가운데에서 잰 자리(원본의 보이는 픽셀, 0.1 단위). 위치에 놓이고 비율·회전의 중심이 되는 원본의
    /// 점이다. FilmCraft는 원본 픽셀의 절대 자리(기본값은 가운데)로 두지만, 원본 크기를 모르는 곳(키프레임, 렌더
    /// 계획)에서도 같은 값을 쓰도록 가운데를 0으로 둔다. 효과 컨트롤은 절대 자리로 보여 준다.
    #[serde(skip_serializing_if = "is_unity")]
    pub anchor: (i32, i32),
    /// 비율 너비(0.1% 단위). 균일 비율이 꺼져 있을 때만 가로 비율이 된다(켜져 있으면 값은 남고 쓰지 않는다).
    #[serde(skip_serializing_if = "is_full")]
    pub scale_width: i32,
    /// 균일 비율: 켜져 있으면 비율이 가로·세로 모두의 비율이다(키프레임이 없다).
    #[serde(skip_serializing_if = "is_on")]
    pub uniform_scale: bool,
    /// 깜박임 방지 필터(0.01 단위, 0–100). 저장하고 보이고 키프레임을 가질 뿐 그림을 바꾸지 않는다(FilmCraft와
    /// 같다).
    #[serde(skip_serializing_if = "is_zero")]
    pub anti_flicker: i32,
    /// 불투명도(0.1% 단위, 0–1000).
    pub opacity: i32,
    /// 혼합 모드(키프레임이 없다).
    #[serde(skip_serializing_if = "Blend::is_normal")]
    pub blend: Blend,
    /// 볼륨 레벨(0.1dB 단위).
    pub volume: i32,
    /// 클립 게인(0.1dB 단위, 클립 ▸ 오디오 옵션 ▸ 오디오 게인). 볼륨 효과와 따로 있고 키프레임이 없다
    /// (FilmCraft `TrackItem.gain_db`).
    #[serde(skip_serializing_if = "is_zero")]
    pub gain: i32,
    /// 볼륨 바이패스: 켜면 볼륨 레벨을 듣지 않는다(키프레임이 없다).
    #[serde(skip_serializing_if = "is_off")]
    pub volume_bypass: bool,
    /// 채널 볼륨(왼쪽, 오른쪽, 0.1dB 단위).
    #[serde(skip_serializing_if = "is_unity")]
    pub channel: (i32, i32),
    /// 채널 볼륨 바이패스.
    #[serde(skip_serializing_if = "is_off")]
    pub channel_bypass: bool,
    /// 패너 밸런스(0.1 단위, −100(왼쪽)–100(오른쪽)).
    #[serde(skip_serializing_if = "is_zero")]
    pub balance: i32,
    /// 클립 ▸ 비디오 옵션 ▸ 프레임 크기로 비율 조정(FilmCraft `TrackItem.scale_to_frame`, 키프레임이 없다): 켜져
    /// 있으면 비율 100%가 화면에 맞춘 크기, 끄면 원본 픽셀 하나가 시퀀스 픽셀 하나인 원본 크기다. 이 값이 없는 예전
    /// 프로젝트는 켜진 것으로 읽는다.
    #[serde(skip_serializing_if = "is_on")]
    pub scale_to_frame: bool,
    /// 클립 ▸ 비디오 옵션 ▸ 필드 옵션(키프레임이 없다). 저장하고 보일 뿐 그림을 바꾸지 않는다(FilmCraft와 같다).
    #[serde(skip_serializing_if = "FieldOptions::is_default")]
    pub field: FieldOptions,
    /// 클립 ▸ 비디오 옵션 ▸ 시간 보간(키프레임이 없다): 속도를 바꾸거나 프레임 레이트가 시퀀스와 다를 때 원본 장
    /// 사이의 시각을 그리는 방법.
    #[serde(skip_serializing_if = "TimeInterpolation::is_sampling")]
    pub interpolation: TimeInterpolation,
}

/// 클립 ▸ 비디오 옵션 ▸ 필드 옵션…(FilmCraft `crates/project/src/track.rs`의 `FieldOptions`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct FieldOptions {
    /// 필드 우선순위 반전.
    pub reverse_dominance: bool,
    /// 처리 옵션.
    pub processing: FieldProcessing,
}

impl FieldOptions {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// 시간 보간(FilmCraft `crates/project/src/track.rs`의 `TimeInterpolation`, MIT/Apache-2.0).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TimeInterpolation {
    /// 프레임 샘플링: 가장 가까운 원본 장을 되풀이하거나 건너뛴다.
    #[default]
    FrameSampling,
    /// 프레임 혼합: 정확한 원본 시각 앞뒤의 두 장을 그 시각의 비율로 섞는다.
    FrameBlending,
    /// 광학 흐름: 두 장의 움직임으로 사이 장을 만든다.
    OpticalFlow,
}

impl TimeInterpolation {
    pub const ALL: [TimeInterpolation; 3] = [
        TimeInterpolation::FrameSampling,
        TimeInterpolation::FrameBlending,
        TimeInterpolation::OpticalFlow,
    ];

    pub fn label(self) -> &'static str {
        match self {
            TimeInterpolation::FrameSampling => t!("프레임 샘플링"),
            TimeInterpolation::FrameBlending => t!("프레임 혼합"),
            TimeInterpolation::OpticalFlow => t!("광학 흐름"),
        }
    }

    pub fn is_sampling(&self) -> bool {
        *self == TimeInterpolation::FrameSampling
    }
}

/// 필드 옵션의 처리 옵션.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum FieldProcessing {
    /// 없음.
    #[default]
    None,
    /// 항상 디인터레이스.
    AlwaysDeinterlace,
    /// 깜박임 제거.
    FlickerRemoval,
}

fn is_zero(v: &i32) -> bool {
    *v == 0
}

fn is_off(v: &bool) -> bool {
    !*v
}

fn is_unity(v: &(i32, i32)) -> bool {
    *v == (0, 0)
}

fn is_full(v: &i32) -> bool {
    *v == 1000
}

fn is_on(v: &bool) -> bool {
    *v
}

impl Default for Effects {
    fn default() -> Self {
        Self {
            position: None,
            scale: 1000,
            rotation: 0,
            anchor: (0, 0),
            scale_width: 1000,
            uniform_scale: true,
            anti_flicker: 0,
            opacity: 1000,
            blend: Blend::Normal,
            volume: 0,
            gain: 0,
            volume_bypass: false,
            channel: (0, 0),
            channel_bypass: false,
            balance: 0,
            scale_to_frame: true,
            field: FieldOptions::default(),
            interpolation: TimeInterpolation::FrameSampling,
        }
    }
}

/// 값의 범위(0.1 단위). FilmCraft와 같다.
pub const SCALE_RANGE: (i32, i32) = (0, 100_000);
pub const ROTATION_RANGE: (i32, i32) = (-360_000, 360_000);
pub const OPACITY_RANGE: (i32, i32) = (0, 1000);
pub const VOLUME_RANGE: (i32, i32) = (-2875, 150);
pub const POSITION_RANGE: (i32, i32) = (-1_000_000, 1_000_000);
/// 클립 게인의 범위(0.1dB 단위, ±96dB).
pub const GAIN_RANGE: (i32, i32) = (-960, 960);
/// 채널 볼륨의 범위(0.1dB 단위).
pub const CHANNEL_RANGE: (i32, i32) = (-2875, 60);
/// 패너 밸런스의 범위(0.1 단위).
pub const BALANCE_RANGE: (i32, i32) = (-1000, 1000);
/// 깜박임 방지 필터의 범위(0.01 단위).
pub const ANTI_FLICKER_RANGE: (i32, i32) = (0, 100);

impl Effects {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// 비율 100%에서 `source` 크기 원본의 픽셀 하나가 `size`(시퀀스 크기 `output`을 같은 비율로 줄이거나 늘린 그릴
    /// 크기) 픽셀에서 차지하는 크기: 프레임 크기로 비율 조정이면 화면에 맞춘 크기, 아니면 원본 크기(원본 픽셀
    /// 하나가 시퀀스 픽셀 하나).
    pub fn base_fit(&self, source: (u32, u32), size: (u32, u32), output: (u32, u32)) -> f64 {
        let (w, h) = (f64::from(size.0), f64::from(size.1));
        if self.scale_to_frame {
            (w / f64::from(source.0.max(1))).min(h / f64::from(source.1.max(1)))
        } else {
            w / f64::from(output.0.max(1))
        }
    }

    /// 모션과 불투명도(혼합 모드 포함)가 기본값이라 영상이 화면에 맞춘 그대로 보이는지. 깜박임 방지 필터는 그림을
    /// 바꾸지 않고, 균일 비율이 켜져 있으면 비율 너비는 쓰이지 않는다.
    pub fn is_plain_picture(&self) -> bool {
        let base = Self::default();
        Self {
            anti_flicker: base.anti_flicker,
            uniform_scale: base.uniform_scale,
            scale_width: if self.uniform_scale {
                base.scale_width
            } else {
                self.scale_width
            },
            volume: base.volume,
            gain: base.gain,
            volume_bypass: base.volume_bypass,
            channel: base.channel,
            channel_bypass: base.channel_bypass,
            balance: base.balance,
            field: base.field,
            interpolation: base.interpolation,
            ..*self
        }
        .is_default()
    }

    /// 범위 밖의 값을 범위 안으로.
    pub fn clamped(self) -> Self {
        let clamp = |v: i32, (lo, hi): (i32, i32)| v.clamp(lo, hi);
        Self {
            position: self
                .position
                .map(|(x, y)| (clamp(x, POSITION_RANGE), clamp(y, POSITION_RANGE))),
            scale: clamp(self.scale, SCALE_RANGE),
            scale_width: clamp(self.scale_width, SCALE_RANGE),
            rotation: clamp(self.rotation, ROTATION_RANGE),
            anchor: (
                clamp(self.anchor.0, POSITION_RANGE),
                clamp(self.anchor.1, POSITION_RANGE),
            ),
            anti_flicker: clamp(self.anti_flicker, ANTI_FLICKER_RANGE),
            opacity: clamp(self.opacity, OPACITY_RANGE),
            volume: clamp(self.volume, VOLUME_RANGE),
            gain: clamp(self.gain, GAIN_RANGE),
            channel: (
                clamp(self.channel.0, CHANNEL_RANGE),
                clamp(self.channel.1, CHANNEL_RANGE),
            ),
            balance: clamp(self.balance, BALANCE_RANGE),
            ..self
        }
    }

    /// (가로, 세로) 비율(1이 100%): 균일 비율이면 둘 다 비율, 아니면 가로는 비율 너비.
    pub fn scale_xy(&self) -> (f64, f64) {
        let height = f64::from(self.scale) / 1000.0;
        let width = if self.uniform_scale {
            height
        } else {
            f64::from(self.scale_width) / 1000.0
        };
        (width, height)
    }

    /// 보이는 크기 `source` 원본에서 기준점의 자리(원본 픽셀).
    pub fn anchor_px(&self, source: (u32, u32)) -> (f64, f64) {
        (
            f64::from(source.0) / 2.0 + f64::from(self.anchor.0) / 10.0,
            f64::from(source.1) / 2.0 + f64::from(self.anchor.1) / 10.0,
        )
    }

    /// `width × height` 시퀀스에서 기준점이 놓이는 위치(픽셀).
    pub fn center(&self, width: u32, height: u32) -> (f64, f64) {
        self.position
            .map_or((f64::from(width) / 2.0, f64::from(height) / 2.0), |(x, y)| {
                (f64::from(x) / 10.0, f64::from(y) / 10.0)
            })
    }
}

/// 효과 컨트롤에서 바꾼 것. 작업 내역의 이름이 된다.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EffectEdit {
    Motion,
    Opacity,
    Volume,
    ChannelVolume,
    Panner,
    /// 효과 하나를 기본값으로 되돌린다.
    Reset,
}

impl EffectEdit {
    pub fn label(self) -> &'static str {
        match self {
            EffectEdit::Motion => t!("모션 변경"),
            EffectEdit::Opacity => t!("불투명도 변경"),
            EffectEdit::Volume => t!("볼륨 변경"),
            EffectEdit::ChannelVolume => t!("채널 볼륨 변경"),
            EffectEdit::Panner => t!("패너 변경"),
            EffectEdit::Reset => t!("효과 재설정"),
        }
    }
}

/// 키프레임을 가질 수 있는 속성.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Property {
    Position,
    Scale,
    Rotation,
    Opacity,
    Volume,
    /// 채널 볼륨의 왼쪽·오른쪽.
    ChannelLeft,
    ChannelRight,
    /// 패너의 밸런스.
    Balance,
    /// 모션의 비율 너비(균일 비율이 꺼져 있을 때의 가로 비율).
    ScaleWidth,
    /// 모션의 기준점(원본 가운데에서 잰 자리, (x, y)).
    Anchor,
    /// 모션의 깜박임 방지 필터(그리지 않는다).
    AntiFlicker,
}

impl Property {
    pub const ALL: [Property; 11] = [
        Property::Position,
        Property::Scale,
        Property::Rotation,
        Property::Opacity,
        Property::Volume,
        Property::ChannelLeft,
        Property::ChannelRight,
        Property::Balance,
        Property::ScaleWidth,
        Property::Anchor,
        Property::AntiFlicker,
    ];

    /// 효과 컨트롤의 이름.
    pub fn name(self) -> &'static str {
        match self {
            Property::Position => tc!("property", "위치"),
            Property::Scale => tc!("property", "비율"),
            Property::Rotation => t!("회전"),
            Property::Opacity => t!("불투명도"),
            Property::Volume => t!("레벨"),
            Property::ChannelLeft => t!("왼쪽"),
            Property::ChannelRight => t!("오른쪽"),
            Property::Balance => t!("밸런스"),
            Property::ScaleWidth => t!("비율 너비"),
            Property::Anchor => t!("기준점"),
            Property::AntiFlicker => t!("깜박임 방지 필터"),
        }
    }

    /// 영상의 모양(모션)을 바꾸는 속성인지.
    pub fn moves(self) -> bool {
        matches!(
            self,
            Property::Position | Property::Scale | Property::ScaleWidth | Property::Rotation | Property::Anchor
        )
    }

    /// 그리는 영상을 바꾸는 속성인지(모양과 불투명도). 깜박임 방지 필터는 그리지 않는다.
    pub fn is_picture(self) -> bool {
        self.moves() || self == Property::Opacity
    }

    /// 소리를 바꾸는 속성인지(볼륨, 채널 볼륨, 패너).
    pub fn is_audio(self) -> bool {
        matches!(
            self,
            Property::Volume | Property::ChannelLeft | Property::ChannelRight | Property::Balance
        )
    }

    /// 효과의 이 속성 값. 위치는 (x, y)이고 `None`(화면 가운데)이면 `center`, 나머지는 (값, 0)이다.
    pub fn read(self, e: &Effects, center: (i32, i32)) -> (i32, i32) {
        match self {
            Property::Position => e.position.unwrap_or(center),
            Property::Scale => (e.scale, 0),
            Property::Rotation => (e.rotation, 0),
            Property::Opacity => (e.opacity, 0),
            Property::Volume => (e.volume, 0),
            Property::ChannelLeft => (e.channel.0, 0),
            Property::ChannelRight => (e.channel.1, 0),
            Property::Balance => (e.balance, 0),
            Property::ScaleWidth => (e.scale_width, 0),
            Property::Anchor => e.anchor,
            Property::AntiFlicker => (e.anti_flicker, 0),
        }
    }

    pub fn write(self, e: &mut Effects, v: (i32, i32)) {
        match self {
            Property::Position => e.position = Some(v),
            Property::Scale => e.scale = v.0,
            Property::Rotation => e.rotation = v.0,
            Property::Opacity => e.opacity = v.0,
            Property::Volume => e.volume = v.0,
            Property::ChannelLeft => e.channel.0 = v.0,
            Property::ChannelRight => e.channel.1 = v.0,
            Property::Balance => e.balance = v.0,
            Property::ScaleWidth => e.scale_width = v.0,
            Property::Anchor => e.anchor = v,
            Property::AntiFlicker => e.anti_flicker = v.0,
        }
    }

    /// 두 효과에서 이 속성이 같은지(위치의 `None`은 그대로 비교한다).
    fn same(self, a: &Effects, b: &Effects) -> bool {
        match self {
            Property::Position => a.position == b.position,
            _ => self.read(a, (0, 0)) == self.read(b, (0, 0)),
        }
    }
}

/// 키프레임 하나: 원본 시각과 그때의 값(0.1 단위, 위치는 (x, y), 나머지는 (값, 0)), 이 키프레임을 떠나는
/// 구간의 보간과 베지어의 영향(1/1000, 기본 1/3).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Keyframe {
    pub at: Tick,
    pub value: (i32, i32),
    #[serde(default, skip_serializing_if = "is_linear")]
    pub interp: Interp,
    #[serde(default = "crate::keyframe::third", skip_serializing_if = "is_third")]
    pub out_influence: i32,
    #[serde(default = "crate::keyframe::third", skip_serializing_if = "is_third")]
    pub in_influence: i32,
}

fn is_linear(i: &Interp) -> bool {
    *i == Interp::Linear
}

fn is_third(v: &i32) -> bool {
    *v == crate::keyframe::DEFAULT_INFLUENCE
}

impl Keyframe {
    /// 선형 키프레임(영향은 기본값).
    pub fn new(at: Tick, value: (i32, i32)) -> Keyframe {
        Keyframe {
            at,
            value,
            interp: Interp::Linear,
            out_influence: crate::keyframe::DEFAULT_INFLUENCE,
            in_influence: crate::keyframe::DEFAULT_INFLUENCE,
        }
    }
}

/// 클립의 키프레임: 속성마다 원본 시각 순서. 비어 있으면 그 속성은 시간에 따라 바뀌지 않는다(시계가
/// 꺼져 있다).
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct Keyframes {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub position: Vec<Keyframe>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub scale: Vec<Keyframe>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub rotation: Vec<Keyframe>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub opacity: Vec<Keyframe>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub volume: Vec<Keyframe>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub channel_left: Vec<Keyframe>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub channel_right: Vec<Keyframe>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub balance: Vec<Keyframe>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub scale_width: Vec<Keyframe>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub anchor: Vec<Keyframe>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub anti_flicker: Vec<Keyframe>,
}

impl Keyframes {
    pub fn is_empty(&self) -> bool {
        Property::ALL.iter().all(|p| self.of(*p).is_empty())
    }

    pub fn of(&self, p: Property) -> &[Keyframe] {
        match p {
            Property::Position => &self.position,
            Property::Scale => &self.scale,
            Property::Rotation => &self.rotation,
            Property::Opacity => &self.opacity,
            Property::Volume => &self.volume,
            Property::ChannelLeft => &self.channel_left,
            Property::ChannelRight => &self.channel_right,
            Property::Balance => &self.balance,
            Property::ScaleWidth => &self.scale_width,
            Property::Anchor => &self.anchor,
            Property::AntiFlicker => &self.anti_flicker,
        }
    }

    pub fn of_mut(&mut self, p: Property) -> &mut Vec<Keyframe> {
        match p {
            Property::Position => &mut self.position,
            Property::Scale => &mut self.scale,
            Property::Rotation => &mut self.rotation,
            Property::Opacity => &mut self.opacity,
            Property::Volume => &mut self.volume,
            Property::ChannelLeft => &mut self.channel_left,
            Property::ChannelRight => &mut self.channel_right,
            Property::Balance => &mut self.balance,
            Property::ScaleWidth => &mut self.scale_width,
            Property::Anchor => &mut self.anchor,
            Property::AntiFlicker => &mut self.anti_flicker,
        }
    }

    /// 영상의 모양이나 불투명도가 시간에 따라 바뀌는지.
    pub fn changes_picture(&self) -> bool {
        Property::ALL.iter().any(|p| p.is_picture() && !self.of(*p).is_empty())
    }

    /// 원본 시각 `at`의 값: 앞뒤 키프레임 사이를 그 구간의 보간으로(홀드는 앞 값, 베지어 종류는 시간 곡선).
    /// 키프레임이 없으면 `None`.
    pub fn value_at(&self, p: Property, at: Tick) -> Option<(f64, f64)> {
        let keys = self.of(p);
        let (first, last) = (keys.first()?, keys.last()?);
        let f = |k: &Keyframe| (f64::from(k.value.0), f64::from(k.value.1));
        if at <= first.at {
            return Some(f(first));
        }
        if at >= last.at {
            return Some(f(last));
        }
        let next = keys.iter().position(|k| k.at > at)?;
        let (a, b) = (&keys[next - 1], &keys[next]);
        if a.at == at || a.interp == Interp::Hold {
            return Some(f(a));
        }
        let u = (at.0 - a.at.0) as f64 / (b.at.0 - a.at.0) as f64;
        let e = crate::keyframe::ease((a.interp, a.out_influence), (b.interp, b.in_influence), u);
        let ((ax, ay), (bx, by)) = (f(a), f(b));
        Some((ax + (bx - ax) * e, ay + (by - ay) * e))
    }

    /// `at`의 키프레임을 `value`로 만들거나 고친다(시각 순서를 지킨다). 새 키프레임의 보간은 `interp`, 없으면
    /// 앞 키프레임의 것(맨 앞이면 선형, FilmCraft와 같다).
    fn put(&mut self, p: Property, at: Tick, value: (i32, i32), interp: Option<Interp>) {
        let keys = self.of_mut(p);
        match keys.binary_search_by_key(&at, |k| k.at) {
            Ok(i) => keys[i].value = value,
            Err(i) => {
                let inherited = i.checked_sub(1).map_or(Interp::Linear, |prev| keys[prev].interp);
                keys.insert(
                    i,
                    Keyframe {
                        interp: interp.unwrap_or(inherited),
                        ..Keyframe::new(at, value)
                    },
                );
            }
        }
    }
}

impl Clip {
    /// 재생 헤드 `at`(클립 안으로 맞춘다)의 원본 시각: 키프레임을 찍는 자리. `rate`는 시퀀스 프레임 레이트.
    pub fn key_time(&self, at: SeqFrame, rate: FrameRate) -> Tick {
        let last = SeqFrame((self.end().0 - 1).max(self.start.0));
        self.source_at(SeqFrame(at.0.clamp(self.start.0, last.0)), rate)
    }

    /// 원본 시각 `at`(키프레임의 자리)이 시퀀스에서 놓이는 프레임: [`Clip::source_at`]을 거꾸로(속도와 거꾸로
    /// 재생을 따른다, 가장 가까운 프레임). 프레임 고정이면 속도 100 %처럼. `rate`는 시퀀스 프레임 레이트.
    pub fn key_frame(&self, at: Tick, rate: FrameRate) -> SeqFrame {
        if let Some(remap) = self.remap.as_ref().filter(|_| self.pace.hold.is_none()) {
            return SeqFrame(self.start.0 + remap.time_of(self.source_in, at, rate).round() as i64);
        }
        let speed = if self.pace.hold.is_some() {
            i128::from(crate::speed::FULL_SPEED)
        } else {
            i128::from(self.pace.speed.max(1))
        };
        // 원본 틱 → 시퀀스 틱 → 가장 가까운 프레임.
        let frames = |source: i64| {
            let seq = i128::from(source) * i128::from(crate::speed::FULL_SPEED) / speed;
            let half = i128::from(rate.frame_to_tick(1).0) / 2;
            rate.tick_to_frame(Tick((seq + half) as i64))
        };
        if self.pace.reverse && self.pace.hold.is_none() {
            let end = self.source_out(rate).0;
            SeqFrame(self.start.0 + frames(end - at.0) - 1)
        } else {
            SeqFrame(self.start.0 + frames(at.0 - self.source_in.0))
        }
    }

    /// 재생 헤드 `at`에서의 고정 효과(키프레임을 반영해 0.1 단위로 반올림한 값).
    pub fn effects_at(&self, at: SeqFrame, rate: FrameRate) -> Effects {
        let mut e = self.effects;
        if self.keyframes.is_empty() {
            return e;
        }
        let t = self.key_time(at, rate);
        for p in Property::ALL {
            if let Some((x, y)) = self.keyframes.value_at(p, t) {
                p.write(&mut e, (x.round() as i32, y.round() as i32));
            }
        }
        e
    }
}

impl Sequence {
    /// 시퀀스 크기의 가운데(0.1 단위): 위치가 `None`인 효과의 위치.
    fn center_tenths(&self) -> (i32, i32) {
        let output = self.output();
        ((output.width * 5) as i32, (output.height * 5) as i32)
    }

    fn effects_target(&mut self, clip: ClipId) -> Result<&mut Clip, EditError> {
        let track = self.clip(clip).ok_or(EditError::ClipNotFound(clip))?.0.id;
        self.unlocked(track)?;
        self.track_mut(track)
            .and_then(|t| t.clip_mut(clip))
            .ok_or(EditError::ClipNotFound(clip))
    }

    /// 클립의 고정 효과를 재생 헤드 `at`의 값으로 바꾼다. 범위 밖의 값은 범위 안으로 맞춘다. 시계가 켜진
    /// 속성은 `at`의 키프레임을 만들거나 고치고, 나머지는 그 값으로 둔다. 잠긴 트랙은 바꾸지 않는다.
    pub fn set_effects(&mut self, clip: ClipId, effects: Effects, at: SeqFrame) -> Result<(), EditError> {
        let (rate, center) = (self.frame_rate(), self.center_tenths());
        let effects = effects.clamped();
        let target = self.effects_target(clip)?;
        let now = target.effects_at(at, rate);
        let tick = target.key_time(at, rate);
        let mut changed = false;
        for p in Property::ALL {
            if !target.keyframes.of(p).is_empty() {
                if p.read(&effects, center) != p.read(&now, center) {
                    target.keyframes.put(p, tick, p.read(&effects, center), None);
                    changed = true;
                }
            } else if !p.same(&effects, &target.effects) {
                if p == Property::Position {
                    target.effects.position = effects.position;
                } else {
                    p.write(&mut target.effects, p.read(&effects, center));
                }
                changed = true;
            }
        }
        // 바이패스는 키프레임이 없는 켜기·끄기다.
        let bypass = (effects.volume_bypass, effects.channel_bypass);
        if bypass != (target.effects.volume_bypass, target.effects.channel_bypass) {
            (target.effects.volume_bypass, target.effects.channel_bypass) = bypass;
            changed = true;
        }
        // 균일 비율과 혼합 모드, 프레임 크기로 비율 조정도 키프레임이 없다.
        let plain = (effects.uniform_scale, effects.blend, effects.scale_to_frame);
        let now = (
            target.effects.uniform_scale,
            target.effects.blend,
            target.effects.scale_to_frame,
        );
        if plain != now {
            (
                target.effects.uniform_scale,
                target.effects.blend,
                target.effects.scale_to_frame,
            ) = plain;
            changed = true;
        }
        if changed { Ok(()) } else { Err(EditError::Unchanged) }
    }

    /// 속성의 시계를 켜거나 끈다. 켜면 재생 헤드 자리에 지금 값으로 첫 키프레임을 찍고, 끄면 재생 헤드
    /// 자리의 값을 남기고 키프레임을 모두 지운다(FilmCraft와 같다).
    pub fn toggle_animation(&mut self, clip: ClipId, p: Property, at: SeqFrame) -> Result<(), EditError> {
        let (rate, center) = (self.frame_rate(), self.center_tenths());
        let target = self.effects_target(clip)?;
        let now = p.read(&target.effects_at(at, rate), center);
        let tick = target.key_time(at, rate);
        if target.keyframes.of(p).is_empty() {
            target.keyframes.put(p, tick, now, Some(Interp::Linear));
        } else {
            p.write(&mut target.effects, now);
            target.keyframes.of_mut(p).clear();
        }
        Ok(())
    }

    /// 재생 헤드 자리에 키프레임이 있으면 지우고, 없으면 지금 값으로 찍는다. 시계가 켜진 속성만 된다.
    /// 마지막 키프레임을 지우면 그 값이 남고 시계가 꺼진다.
    pub fn toggle_keyframe(&mut self, clip: ClipId, p: Property, at: SeqFrame) -> Result<(), EditError> {
        let (rate, center) = (self.frame_rate(), self.center_tenths());
        let target = self.effects_target(clip)?;
        if target.keyframes.of(p).is_empty() {
            return Err(EditError::NotAnimated);
        }
        let now = p.read(&target.effects_at(at, rate), center);
        let tick = target.key_time(at, rate);
        let keys = target.keyframes.of_mut(p);
        match keys.iter().position(|k| k.at == tick) {
            Some(i) => {
                keys.remove(i);
                if keys.is_empty() {
                    p.write(&mut target.effects, now);
                }
            }
            None => target.keyframes.put(p, tick, now, Some(Interp::Linear)),
        }
        Ok(())
    }
}

impl Sequence {
    /// 고른 오디오 클립들의 볼륨을 `delta`(0.1 dB)만큼: 고정 값과 키프레임 모두(범위 안으로). 오디오 클립이
    /// 없으면 거부한다. 잠긴 트랙의 클립은 건너뛴다.
    pub fn adjust_clip_volume(&mut self, clips: &[ClipId], delta: i32) -> Result<(), EditError> {
        let audio: Vec<ClipId> = clips
            .iter()
            .copied()
            .filter(|c| {
                self.clip(*c)
                    .is_some_and(|(t, _)| t.kind == crate::timeline::TrackKind::Audio && !t.locked)
            })
            .collect();
        if audio.is_empty() {
            return Err(EditError::NothingSelected);
        }
        let shift = |v: i32| (v + delta).clamp(VOLUME_RANGE.0, VOLUME_RANGE.1);
        for id in audio {
            let c = self.effects_target(id)?;
            c.effects.volume = shift(c.effects.volume);
            for k in &mut c.keyframes.volume {
                k.value.0 = shift(k.value.0);
            }
        }
        Ok(())
    }

    /// 클립 ▸ 오디오 옵션 ▸ 오디오 게인(FilmCraft `crates/engine/src/mixer.rs`의 `audio_gain`): 고른 클립 가운데
    /// 오디오 트랙의 클립(잠긴 트랙은 빼고)의 게인을 바꾼다. 결과는 ±96dB 안으로 맞춘다. 오디오 클립이 없으면
    /// [`EditError::NothingSelected`], 정규화할 피크가 하나도 없으면 [`EditError::NoAudio`], 바뀐 게인이 없으면
    /// [`EditError::Unchanged`].
    pub fn audio_gain(&mut self, clips: &[ClipId], mode: &GainMode) -> Result<(), EditError> {
        let audio: Vec<(ClipId, i32)> = clips
            .iter()
            .filter_map(|c| {
                self.clip(*c)
                    .filter(|(t, _)| t.kind == crate::timeline::TrackKind::Audio && !t.locked)
                    .map(|(_, clip)| (*c, clip.effects.gain))
            })
            .collect();
        if audio.is_empty() {
            return Err(EditError::NothingSelected);
        }
        // 피크는 0.01dB, 게인은 0.1dB 단위다. 계산은 0.1dB 단위의 실수로 한다.
        let measured: Vec<(ClipId, f64, f64)> = match mode {
            GainMode::NormalizeMax { peaks, .. } | GainMode::NormalizeAll { peaks, .. } => peaks
                .iter()
                .filter_map(|(c, peak)| {
                    let gain = audio.iter().find(|(a, _)| a == c)?.1;
                    Some((*c, f64::from(*peak) / 10.0, f64::from(gain)))
                })
                .collect(),
            _ => Vec::new(),
        };
        let new: Vec<(ClipId, f64)> = match mode {
            GainMode::Set(db) => audio.iter().map(|(c, _)| (*c, f64::from(*db))).collect(),
            GainMode::Adjust(db) => audio.iter().map(|(c, g)| (*c, f64::from(g + db))).collect(),
            GainMode::NormalizeMax { target, .. } => {
                // 가장 큰 피크가 목표에 닿게 모두 같은 만큼 바꾼다(서로의 차이는 그대로).
                let loudest = measured.iter().map(|(_, p, g)| p + g).fold(f64::NEG_INFINITY, f64::max);
                let delta = f64::from(*target) - loudest;
                measured.iter().map(|(c, _, g)| (*c, g + delta)).collect()
            }
            // 클립마다 피크가 목표에 닿게(지금 게인은 버린다).
            GainMode::NormalizeAll { target, .. } => {
                measured.iter().map(|(c, p, _)| (*c, f64::from(*target) - p)).collect()
            }
        };
        if new.is_empty() {
            return Err(EditError::NoAudio);
        }
        let mut changed = false;
        for (id, gain) in new {
            let gain = (gain.round() as i32).clamp(GAIN_RANGE.0, GAIN_RANGE.1);
            let c = self.effects_target(id)?;
            changed |= c.effects.gain != gain;
            c.effects.gain = gain;
        }
        if changed { Ok(()) } else { Err(EditError::Unchanged) }
    }
}

/// 오디오 게인의 방식(대화상자의 네 줄). 값은 0.1dB 단위, 피크는 클립마다 원본 구간의 샘플 피크(0.01dB
/// 단위, 게인을 더하기 전)다. 피크가 없는 클립(소리가 없는 원본)은 정규화하지 않는다.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GainMode {
    /// 게인 설정: 게인을 이 값으로.
    Set(i32),
    /// 게인 조정: 게인에 이 값을 더한다.
    Adjust(i32),
    /// 최대 피크 정규화: 가장 큰 (피크 + 게인)이 이 값이 되게 모든 클립에 같은 만큼 더한다.
    NormalizeMax { target: i32, peaks: Vec<(ClipId, i32)> },
    /// 모든 피크 정규화: 클립마다 (피크 + 게인)이 이 값이 되게.
    NormalizeAll { target: i32, peaks: Vec<(ClipId, i32)> },
}

/// 프레임 크기의 범위(짝수만).
pub const FRAME_SIZE_RANGE: (u32, u32) = (16, 8192);

impl Sequence {
    /// 프레임 크기를 바꾼다. `scale_motion`이면 옛 화면 전체가 새 화면 안에 들어가는 배율로 위치(키프레임
    /// 포함)를 화면 가운데 기준으로 옮겨, 화면 비율이 바뀌어도 구성이 그대로 가운데에 놓인다(FilmCraft
    /// `crates/edit/src/frame_size.rs`). 비율은 화면에 맞춘 크기에 대한 값이라 그대로 둔다. 위치가
    /// `None`(화면 가운데)인 클립은 새 가운데를 따른다.
    pub(crate) fn set_frame_size(&mut self, width: u32, height: u32, scale_motion: bool) -> Result<(), EditError> {
        let (lo, hi) = FRAME_SIZE_RANGE;
        if !(lo..=hi).contains(&width) || !(lo..=hi).contains(&height) || width % 2 == 1 || height % 2 == 1 {
            return Err(EditError::BadFrameSize);
        }
        let old = self.output();
        if scale_motion {
            let (w0, h0, w1, h1) = (
                f64::from(old.width),
                f64::from(old.height),
                f64::from(width),
                f64::from(height),
            );
            let k = (w1 / w0).min(h1 / h0);
            let map = |(x, y): (i32, i32)| {
                (
                    (w1 * 5.0 + k * (f64::from(x) - w0 * 5.0)).round() as i32,
                    (h1 * 5.0 + k * (f64::from(y) - h0 * 5.0)).round() as i32,
                )
            };
            for clip in self.video.iter_mut().flat_map(|t| t.clips.iter_mut()) {
                clip.effects.position = clip.effects.position.map(map);
                for key in &mut clip.keyframes.position {
                    key.value = map(key.value);
                }
            }
        }
        self.output.width = width;
        self.output.height = height;
        Ok(())
    }

    /// 시퀀스 설정을 바꾼다: 이름(비우면 그대로), 프레임 크기, 오디오 샘플 레이트(8–192kHz). 바뀐 것이
    /// 없으면 [`EditError::Unchanged`].
    pub fn set_settings(
        &mut self,
        name: &str,
        size: (u32, u32),
        sample_rate: u32,
        scale_motion: bool,
        sdr: crate::SdrConversion,
    ) -> Result<(), EditError> {
        if !(8_000..=192_000).contains(&sample_rate) {
            return Err(EditError::BadSampleRate);
        }
        let name = name.trim();
        let old = (self.name.clone(), self.output(), self.sample_rate(), self.sdr);
        if (old.1.width, old.1.height) != size {
            self.set_frame_size(size.0, size.1, scale_motion)?;
        }
        if !name.is_empty() {
            self.name = name.to_string();
        }
        self.sample_rate = sample_rate;
        self.sdr = sdr;
        if (self.name.clone(), self.output(), self.sample_rate(), self.sdr) == old {
            return Err(EditError::Unchanged);
        }
        Ok(())
    }
}

/// `source`(보이는 크기) 원본이 `frame`을 남는 곳 없이 채우는 비율(0.1% 단위, 화면에 맞춘 크기에 대해).
pub fn fill_scale(source: (u32, u32), frame: (u32, u32)) -> i32 {
    let (iw, ih) = (f64::from(source.0.max(1)), f64::from(source.1.max(1)));
    let (w, h) = (f64::from(frame.0), f64::from(frame.1));
    let ratio = (w / iw).max(h / ih) / (w / iw).min(h / ih);
    // 남는 줄이 생기지 않게 올린다.
    (ratio * 1000.0 - 1e-6).ceil() as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clip_keys_hold_ease_and_inherit_their_interpolation() {
        let mut k = Keyframes::default();
        k.put(Property::Opacity, Tick(0), (0, 0), Some(Interp::Hold));
        k.put(Property::Opacity, Tick(100), (1000, 0), None);
        // 홀드: 다음 키프레임 직전까지 앞 값.
        assert_eq!(k.value_at(Property::Opacity, Tick(99)), Some((0.0, 0.0)));
        assert_eq!(k.value_at(Property::Opacity, Tick(100)), Some((1000.0, 0.0)));
        // 새 키프레임은 앞 키프레임의 보간을 받는다(맨 앞이면 선형).
        assert_eq!(k.opacity[1].interp, Interp::Hold);
        k.put(Property::Opacity, Tick(-10), (5, 0), None);
        assert_eq!(k.opacity[0].interp, Interp::Linear);
        // 베지어 둘: 가운데는 반, 앞쪽은 느리다.
        let mut b = Keyframes::default();
        b.put(Property::Scale, Tick(0), (0, 0), Some(Interp::Bezier));
        b.put(Property::Scale, Tick(100), (1000, 0), Some(Interp::Bezier));
        let (mid, _) = b.value_at(Property::Scale, Tick(50)).unwrap();
        let (early, _) = b.value_at(Property::Scale, Tick(10)).unwrap();
        assert!((mid - 500.0).abs() < 0.01 && early < 100.0, "{mid} {early}");
    }

    #[test]
    fn old_keyframes_without_interpolation_still_load() {
        let k: Keyframe = serde_json::from_str(r#"{"at":10,"value":[5,0]}"#).unwrap();
        assert_eq!(k, Keyframe::new(Tick(10), (5, 0)));
        // 기본값은 파일에 쓰지 않는다.
        assert_eq!(serde_json::to_string(&k).unwrap(), r#"{"at":10,"value":[5,0]}"#);
    }
}
