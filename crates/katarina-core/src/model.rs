//! 미디어 자산과 식별자.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::time::{FrameRate, Tick};

/// 프로젝트 안에서 변하지 않는 자산 식별자.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct AssetId(pub u64);

/// 프로젝트 안에서 변하지 않는 클립 식별자. 순서가 바뀌거나 이웃 클립이
/// 지워져도 같은 클립은 같은 ID를 유지한다.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ClipId(pub u64);

/// 트랙 식별자.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct TrackId(pub u64);

/// 자막 식별자.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct CaptionId(pub u64);

/// 전환(페이드) 식별자.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct TransitionId(pub u64);

/// 마커 식별자(프로젝트의 ID 발급기에서 받는다). 옛 파일의 마커는 0이고, 읽을 때 새로 받는다.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct MarkerId(pub u64);

/// 함께 움직이는 클립 묶음(같은 원본의 영상과 소리)의 식별자.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct LinkId(pub u64);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VideoStreamInfo {
    /// 컨테이너 안의 스트림 번호.
    pub index: u32,
    pub codec: String,
    /// 화면에 보이는 크기(회전과 픽셀 비율을 반영한 것).
    pub width: u32,
    pub height: u32,
    pub pix_fmt: String,
    /// 파일에 기록된 색 행렬(예: `bt709`). 기록이 없으면 `None`.
    pub color_space: Option<String>,
    /// HDR 영상이면 그 전송 특성. SDR 시퀀스에서는 SDR로 바꿔 쓴다.
    #[serde(default)]
    pub hdr: Option<Hdr>,
    /// 인터레이스 영상이면 디코딩할 때 디인터레이스한다.
    #[serde(default)]
    pub interlaced: bool,
    /// 정사각형이 아닌 픽셀의 가로:세로 비율. `None`이면 정사각형이다.
    #[serde(default)]
    pub pixel_aspect: Option<(u32, u32)>,
}

impl VideoStreamInfo {
    /// 투명도가 있는 픽셀 형식인지(팔레트는 투명색이 있을 수 있어 포함한다).
    pub fn has_alpha(&self) -> bool {
        ["yuva", "gbrap", "rgba", "bgra", "argb", "abgr", "ya8", "ya16"]
            .iter()
            .any(|prefix| self.pix_fmt.starts_with(prefix))
            || self.pix_fmt == "pal8"
    }
}

/// HDR 전송 특성(BT.2100).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Hdr {
    /// HLG(ARIB STD-B67). 휴대폰 HDR 영상이 주로 쓴다.
    Hlg,
    /// PQ(SMPTE ST 2084). `peak_nits`는 SDR로 바꿀 때 기준으로 삼는 원본의 최대 밝기다.
    Pq { peak_nits: u32 },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioStreamInfo {
    /// 컨테이너 안의 스트림 번호.
    pub index: u32,
    pub codec: String,
    pub sample_rate: u32,
    pub channels: u16,
}

/// 가져오기는 성공했지만 사용자에게 알려야 하는 제한.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum MediaNotice {
    /// 오디오 스트림이 여러 개라 첫 번째만 쓴다.
    ExtraAudioStreamsIgnored { ignored: u32 },
    /// 영상이 컨테이너 시작보다 늦게 시작한다. 앞부분은 첫 프레임으로 채운다.
    VideoStartsLate { millis: u32 },
    /// 오디오가 컨테이너 시작보다 늦게 시작한다. 앞부분은 무음으로 채운다.
    AudioStartsLate { millis: u32 },
    /// 회전 정보가 있어 돌려서 쓴다(90, 180, 270). 90·270이면 가로·세로가 바뀐다.
    Rotated { degrees: u32 },
    /// 프레임 간격이 일정하지 않다. 명목 프레임레이트 격자에 맞춰 쓴다.
    VariableFrameRate { average: FrameRate },
    /// HDR 영상이라 SDR로 바꿔 쓴다.
    ToneMapped { hdr: Hdr },
}

/// 원본의 종류(FilmCraft와 같다).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum MediaKind {
    /// 영상. 소리가 있을 수도 있다.
    #[default]
    Movie,
    /// 소리만 있는 파일.
    AudioOnly,
    /// 사진 한 장. 길이가 정해져 있지 않아 원하는 만큼 놓는다.
    Still,
    /// 프로젝트의 다른 시퀀스(중첩). 파일이 아니라 그 시퀀스를 그린 결과가 원본이다. 프로젝트 파일에는
    /// 남지 않고, 시퀀스에서 그때그때 만든다([`crate::Sequence::as_source`]).
    Sequence,
    /// 그래픽 클립의 캔버스(레이어를 그린 투명한 그림). 사진처럼 길이가 정해져 있지 않다. 프로젝트 파일에는
    /// 남지 않는다([`crate::graphic`]).
    Graphic,
    /// 파일 ▸ 새로 만들기의 합성 항목(조정 레이어, 색상 매트…, [`crate::synthetic`]). 파일이 없고, 사진처럼 길이가
    /// 정해져 있지 않다. 무엇인지는 [`MediaInfo::synthetic`]에 있다.
    Synthetic,
}

/// 사진을 처음 놓을 때의 길이(초). FilmCraft의 Still Image Default Duration 기본값.
pub const STILL_DEFAULT_SECONDS: i64 = 5;
/// 사진의 길이. 정해져 있지 않지만 계산을 위해 하루로 둔다.
const STILL_LENGTH_SECONDS: i64 = 24 * 60 * 60;

/// 파일 검사 결과. 미디어 계층이 만들고 코어가 자산으로 등록한다.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaInfo {
    pub path: PathBuf,
    #[serde(default)]
    pub kind: MediaKind,
    /// 영상의 프레임 레이트. 사진은 29.97(FilmCraft의 Indeterminate Media Timebase 기본값),
    /// 소리 파일은 샘플 레이트다(프리미어처럼 한 칸이 한 샘플).
    pub frame_rate: FrameRate,
    /// `frame_rate` 격자 위의 총 길이. 유효한 소스 위치는 `[0, frame_count)`. 사진은 0.
    pub frame_count: i64,
    /// 영상 스트림. 소리 파일이면 `None`.
    pub video: Option<VideoStreamInfo>,
    pub audio: Option<AudioStreamInfo>,
    pub notices: Vec<MediaNotice>,
    /// 파일에 적힌 시작 타임코드(`01:00:00:00`, 드롭 프레임은 `;`). 동기화의 타임코드 기준점에 쓴다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timecode: Option<String>,
    /// 합성 항목이면 그 종류([`MediaKind::Synthetic`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub synthetic: Option<crate::synthetic::Synthetic>,
}

impl MediaInfo {
    /// 소스 전체 길이(틱). 사진은 길이가 없어 하루로 친다.
    pub fn duration(&self) -> Tick {
        match self.kind {
            MediaKind::Still | MediaKind::Graphic | MediaKind::Synthetic => {
                Tick(STILL_LENGTH_SECONDS * crate::time::TICKS_PER_SECOND as i64)
            }
            _ => self.frame_rate.frame_to_tick(self.frame_count),
        }
    }

    /// 프레임 레이트가 `rate`인 시퀀스에 통째로 놓을 때의 길이(프레임). 사진은 기본 길이(5초), 합성 항목은 만들 때
    /// 정한 길이.
    /// 소스 모니터에서 이 원본을 세는 프레임 격자: 영상과 사진은 원본의 프레임 레이트이고,
    /// 소리만 있는 원본은 `fallback`(시퀀스의 프레임 레이트)이다.
    pub fn monitor_rate(&self, fallback: FrameRate) -> FrameRate {
        match self.kind {
            MediaKind::AudioOnly => fallback,
            _ => self.frame_rate,
        }
    }

    pub fn placement_frames(&self, rate: FrameRate) -> i64 {
        match self.kind {
            // 5초를 가장 가까운 프레임 수로(최소 한 프레임).
            MediaKind::Still | MediaKind::Graphic => {
                let (n, d) = (STILL_DEFAULT_SECONDS * i64::from(rate.num()), i64::from(rate.den()));
                ((2 * n + d) / (2 * d)).max(1)
            }
            MediaKind::Synthetic => rate
                .tick_to_frame(self.frame_rate.frame_to_tick(self.frame_count))
                .max(1),
            _ => rate.tick_to_frame(self.duration()),
        }
    }
}

/// 채널 형식(FilmCraft `AudioChannels`): 클립의 채널 맵에 쓴다.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AudioChannels {
    Mono,
    #[default]
    Stereo,
    Surround51,
    Adaptive,
}

impl AudioChannels {
    pub const ALL: [AudioChannels; 4] = [
        AudioChannels::Mono,
        AudioChannels::Stereo,
        AudioChannels::Surround51,
        AudioChannels::Adaptive,
    ];

    /// 이름(FilmCraft 한국어 용어, 5.1은 번역이 없다).
    pub fn name(self) -> &'static str {
        match self {
            AudioChannels::Mono => "모노",
            AudioChannels::Stereo => "스테레오",
            AudioChannels::Surround51 => "5.1",
            AudioChannels::Adaptive => "적응형",
        }
    }
}

/// 클립 수정 ▸ 오디오 채널(FilmCraft `AudioChannelMap`): 채널 형식과, 원본을 놓을 때 만드는 오디오 클립마다
/// 재생할 원본 채널(0부터). 모노 클립은 채널 하나(양쪽에 같이), 스테레오 클립은 둘이다.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelMap {
    pub format: AudioChannels,
    pub clips: Vec<Vec<u16>>,
}

impl ChannelMap {
    /// `channels`채널 원본의 `format` 기본 맵: 모노는 채널마다 클립 하나, 스테레오는 두 채널씩(남는 마지막 채널은
    /// 모노 클립), 5.1과 적응형은 모든 채널을 가진 클립 하나.
    pub fn for_format(format: AudioChannels, channels: u16) -> Self {
        let n = channels.max(1);
        let clips = match format {
            AudioChannels::Mono => (0..n).map(|c| vec![c]).collect(),
            AudioChannels::Stereo => (0..n)
                .step_by(2)
                .map(|c| if c + 1 < n { vec![c, c + 1] } else { vec![c] })
                .collect(),
            AudioChannels::Surround51 | AudioChannels::Adaptive => vec![(0..n).collect()],
        };
        Self { format, clips }
    }

    /// 모든 클립이 채널을 하나 이상 갖고 모든 채널이 `channels`보다 작은지.
    pub fn fits(&self, channels: u16) -> bool {
        !self.clips.is_empty()
            && self
                .clips
                .iter()
                .all(|c| !c.is_empty() && c.iter().all(|ch| *ch < channels.max(1)))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaAsset {
    pub id: AssetId,
    pub info: MediaInfo,
    /// 프로젝트 패널에 보이는 이름(모노로 분리한 항목: "<이름> Left"). 없으면 파일 이름이다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// 클립 수정 ▸ 오디오 채널의 맵. 없으면 첫 두 채널의 스테레오 클립 하나다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel_map: Option<ChannelMap>,
}

impl MediaAsset {
    /// 붙인 이름(모노로 분리), 아니면 파일 이름(폴더 제외). 중첩 시퀀스는 그 시퀀스의 이름이다.
    pub fn name(&self) -> String {
        if let Some(name) = &self.name {
            return name.clone();
        }
        if matches!(self.info.kind, MediaKind::Sequence | MediaKind::Graphic) {
            return self.info.path.to_string_lossy().into_owned();
        }
        self.info
            .path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    }
}
