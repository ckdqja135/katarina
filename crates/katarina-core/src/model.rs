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

/// 파일 검사 결과. 미디어 계층이 만들고 코어가 자산으로 등록한다.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaInfo {
    pub path: PathBuf,
    pub frame_rate: FrameRate,
    /// 프레임 격자 위의 총 길이. 유효한 소스 프레임은 `[0, frame_count)`.
    pub frame_count: i64,
    pub video: VideoStreamInfo,
    pub audio: Option<AudioStreamInfo>,
    pub notices: Vec<MediaNotice>,
}

impl MediaInfo {
    /// 소스 전체 길이(틱).
    pub fn duration(&self) -> Tick {
        self.frame_rate.frame_to_tick(self.frame_count)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaAsset {
    pub id: AssetId,
    pub info: MediaInfo,
}

impl MediaAsset {
    /// 파일 이름(폴더 제외).
    pub fn name(&self) -> String {
        self.info
            .path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    }
}
