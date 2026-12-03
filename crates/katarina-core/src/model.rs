//! 미디어 자산과 클립.

use std::path::PathBuf;

use crate::time::{FrameRate, SrcFrame};

/// 프로젝트 안에서 변하지 않는 자산 식별자.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct AssetId(pub u64);

/// 프로젝트 안에서 변하지 않는 클립 식별자. 순서가 바뀌거나 이웃 클립이
/// 지워져도 같은 클립은 같은 ID를 유지한다.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ClipId(pub u64);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoStreamInfo {
    /// 컨테이너 안의 스트림 번호.
    pub index: u32,
    pub codec: String,
    pub width: u32,
    pub height: u32,
    pub pix_fmt: String,
    /// 파일에 기록된 색 행렬(예: `bt709`). 기록이 없으면 `None`.
    pub color_space: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AudioStreamInfo {
    /// 컨테이너 안의 스트림 번호.
    pub index: u32,
    pub codec: String,
    pub sample_rate: u32,
    pub channels: u16,
}

/// 가져오기는 성공했지만 사용자에게 알려야 하는 제한.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MediaNotice {
    /// 오디오 스트림이 여러 개라 첫 번째만 쓴다.
    ExtraAudioStreamsIgnored { ignored: u32 },
    /// 영상이 컨테이너 시작보다 늦게 시작한다. 앞부분은 첫 프레임으로 채운다.
    VideoStartsLate { millis: u32 },
    /// 오디오가 컨테이너 시작보다 늦게 시작한다. 앞부분은 무음으로 채운다.
    AudioStartsLate { millis: u32 },
}

/// 파일 검사 결과. 미디어 계층이 만들고 코어가 자산으로 등록한다.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MediaInfo {
    pub path: PathBuf,
    pub frame_rate: FrameRate,
    /// 프레임 격자 위의 총 길이. 유효한 소스 프레임은 `[0, frame_count)`.
    pub frame_count: i64,
    pub video: VideoStreamInfo,
    pub audio: Option<AudioStreamInfo>,
    pub notices: Vec<MediaNotice>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MediaAsset {
    pub id: AssetId,
    pub info: MediaInfo,
}

/// 자산의 `[source_in, source_out)` 구간을 가리키는 클립. 길이는 항상 1프레임 이상이다.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Clip {
    pub id: ClipId,
    pub asset: AssetId,
    pub source_in: SrcFrame,
    pub source_out: SrcFrame,
}

impl Clip {
    /// 클립 길이(프레임).
    pub fn frames(&self) -> i64 {
        self.source_out.0 - self.source_in.0
    }
}
