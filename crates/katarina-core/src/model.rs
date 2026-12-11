//! 미디어 자산과 식별자.

use std::path::PathBuf;

use katarina_i18n::t;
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
    /// HDR 영상이면 그 전송 특성. SDR 시퀀스에서는 SDR로 바꿔 쓴다. 그릴 때는 푸티지 해석의 색 공간이 여기에
    /// 들어온다([`MediaAsset::interpreted`]).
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

/// HDR 전송 특성(BT.2100). 푸티지 해석으로 고른, SDR BT.709가 아닌 그 밖의 색 공간도 여기에 담아 같은 방법(3D
/// LUT)으로 SDR로 바꾼다([`MediaAsset::interpreted`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Hdr {
    /// HLG(ARIB STD-B67). 휴대폰 HDR 영상이 주로 쓴다.
    Hlg,
    /// PQ(SMPTE ST 2084). `peak_nits`는 SDR로 바꿀 때 기준으로 삼는 원본의 최대 밝기다.
    Pq { peak_nits: u32 },
    /// 푸티지 해석으로 고른 카메라 로그, 광색역 SDR, 선형 색 공간. 파일에서 읽지는 않는다.
    Space(ColorSpace),
    /// 시퀀스의 미디어 자동 톤 매핑을 끈 HDR·로그 원본(HLG·PQ·로그 색 공간): SDR 흰색을 넘는 밝기는 잘린다.
    /// 그릴 때만 생긴다([`MediaAsset::interpreted_in`]).
    Unmapped(ColorSpace),
    /// HLG를 BT.2446-1 방법 A로 SDR로 바꾼다(시퀀스의 HLG를 SDR로 변환). 그릴 때만 생긴다.
    HlgBt2446,
}

impl Hdr {
    /// 시퀀스의 색상 관리(`sdr`)에 맞춘 변환. 기본값이면 그대로다.
    pub fn managed(self, sdr: SdrConversion) -> Hdr {
        let space = match self {
            Hdr::Hlg => ColorSpace::Rec2100Hlg,
            Hdr::Pq { .. } => ColorSpace::Rec2100Pq,
            Hdr::Space(space) if space.is_log() => space,
            other => return other,
        };
        match (sdr.tone_map, sdr.hlg) {
            (false, _) => Hdr::Unmapped(space),
            (true, HlgSdr::Bt2446) if self == Hdr::Hlg => Hdr::HlgBt2446,
            _ => self,
        }
    }
}

/// HLG를 SDR로 바꾸는 방법(FilmCraft `crates/color/src/spaces.rs`의 `HlgSdr`, MIT/Apache-2.0).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum HlgSdr {
    /// SDR 디스플레이(100cd/m²)의 시스템 감마로 BT.2100 OOTF를 다시 적용한다: HLG 100%가 SDR 흰색이 된다(Apple,
    /// 휴대폰).
    #[default]
    Ootf,
    /// ITU-R BT.2446-1 방법 A(1000 → 100cd/m², 방송).
    Bt2446,
}

impl HlgSdr {
    pub const ALL: [HlgSdr; 2] = [HlgSdr::Ootf, HlgSdr::Bt2446];

    pub fn label(self) -> &'static str {
        match self {
            HlgSdr::Ootf => t!("HLG OOTF(Apple, 휴대폰)"),
            HlgSdr::Bt2446 => t!("BT.2446-1 A(방송)"),
        }
    }
}

/// 시퀀스 ▸ 색상 관리: HDR·로그 원본을 SDR(Rec. 709) 시퀀스에 넣는 방법(FilmCraft `ColorPipeline`의
/// `auto_tone_map`·`hlg_sdr`). 작업 색 공간은 Rec. 709뿐이다.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SdrConversion {
    /// 미디어 자동 톤 매핑(HDR·로그를 SDR로). 끄면 SDR 흰색을 넘는 밝기가 잘린다.
    pub tone_map: bool,
    /// HLG를 SDR로 변환(톤 매핑이 켜져 있을 때).
    #[serde(default)]
    pub hlg: HlgSdr,
}

impl Default for SdrConversion {
    fn default() -> Self {
        SdrConversion {
            tone_map: true,
            hlg: HlgSdr::Ootf,
        }
    }
}

/// 메타데이터가 없는 PQ 영상의 최대 밝기(cd/m²).
pub const DEFAULT_PQ_PEAK_NITS: u32 = 1000;

/// 푸티지 해석 ▸ 색상 관리에서 고르는 원본 색 공간(FilmCraft `crates/color/src/spaces.rs`의 `ColorSpace`,
/// MIT/Apache-2.0). 곡선과 원색은 `katarina-media`의 `color_space`가 안다.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ColorSpace {
    Rec709,
    Srgb,
    /// Rec. 2020 SDR(BT.2020 원색, BT.709식 곡선).
    Rec2020,
    /// Display P3(D65) SDR.
    P3D65,
    Rec2100Pq,
    Rec2100Hlg,
    SLog3SGamut3Cine,
    SLog3SGamut3,
    VLogVGamut,
    CLog2CinemaGamut,
    CLog3CinemaGamut,
    LogC3Awg3,
    LogC4Awg4,
    /// Apple Log(BT.2020 원색).
    AppleLog,
    DLogDGamut,
    /// Fujifilm F-Log / F-Gamut(BT.2020 원색).
    FLogFGamut,
    /// Fujifilm F-Log2 / F-Gamut(BT.2020 원색).
    FLog2FGamut,
    /// Fujifilm F-Log2 C / F-Gamut C.
    FLog2CFGamutC,
    /// BT.709 원색의 선형 빛(EXR 같은 실수 원본).
    Linear709,
}

impl ColorSpace {
    pub const ALL: [ColorSpace; 19] = [
        ColorSpace::Rec709,
        ColorSpace::Srgb,
        ColorSpace::Rec2020,
        ColorSpace::P3D65,
        ColorSpace::Rec2100Pq,
        ColorSpace::Rec2100Hlg,
        ColorSpace::SLog3SGamut3Cine,
        ColorSpace::SLog3SGamut3,
        ColorSpace::VLogVGamut,
        ColorSpace::CLog2CinemaGamut,
        ColorSpace::CLog3CinemaGamut,
        ColorSpace::LogC3Awg3,
        ColorSpace::LogC4Awg4,
        ColorSpace::AppleLog,
        ColorSpace::DLogDGamut,
        ColorSpace::FLogFGamut,
        ColorSpace::FLog2FGamut,
        ColorSpace::FLog2CFGamutC,
        ColorSpace::Linear709,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ColorSpace::Rec709 => "Rec. 709",
            ColorSpace::Srgb => "sRGB",
            ColorSpace::Rec2020 => "Rec. 2020",
            ColorSpace::P3D65 => "P3 D65",
            ColorSpace::Rec2100Pq => "Rec. 2100 PQ",
            ColorSpace::Rec2100Hlg => "Rec. 2100 HLG",
            ColorSpace::SLog3SGamut3Cine => "Sony S-Log3 / S-Gamut3.Cine",
            ColorSpace::SLog3SGamut3 => "Sony S-Log3 / S-Gamut3",
            ColorSpace::VLogVGamut => "Panasonic V-Log / V-Gamut",
            ColorSpace::CLog2CinemaGamut => "Canon Log 2 / Cinema Gamut",
            ColorSpace::CLog3CinemaGamut => "Canon Log 3 / Cinema Gamut",
            ColorSpace::LogC3Awg3 => "ARRI LogC3 / ARRI Wide Gamut 3",
            ColorSpace::LogC4Awg4 => "ARRI LogC4 / ARRI Wide Gamut 4",
            ColorSpace::AppleLog => "Apple Log / Rec. 2020",
            ColorSpace::DLogDGamut => "DJI D-Log / D-Gamut",
            ColorSpace::FLogFGamut => "Fujifilm F-Log / F-Gamut",
            ColorSpace::FLog2FGamut => "Fujifilm F-Log2 / F-Gamut",
            ColorSpace::FLog2CFGamutC => "Fujifilm F-Log2 C / F-Gamut C",
            ColorSpace::Linear709 => t!("선형(Rec. 709 원색)"),
        }
    }

    /// 카메라 로그 색 공간(톤 매핑 대상).
    pub fn is_log(self) -> bool {
        !matches!(
            self,
            ColorSpace::Rec709
                | ColorSpace::Srgb
                | ColorSpace::Rec2020
                | ColorSpace::P3D65
                | ColorSpace::Rec2100Pq
                | ColorSpace::Rec2100Hlg
                | ColorSpace::Linear709
        )
    }

    /// 파일 정보가 말하는 색 공간(HDR이 아니면 Rec. 709).
    pub fn of_file(video: &VideoStreamInfo) -> ColorSpace {
        match video.hdr {
            Some(Hdr::Hlg | Hdr::HlgBt2446) => ColorSpace::Rec2100Hlg,
            Some(Hdr::Pq { .. }) => ColorSpace::Rec2100Pq,
            Some(Hdr::Space(space) | Hdr::Unmapped(space)) => space,
            None => ColorSpace::Rec709,
        }
    }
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

/// 사진을 처음 놓을 때의 길이(초). FilmCraft의 Still Image Default Duration 기본값(설정 ▸ 타임라인에서 바꾼다:
/// [`crate::defaults`]).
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
    /// 가져올 때 읽은 파일의 크기와 내용 지문([`crate::relink`]). 다시 연결할 파일이 같은 파일인지 본다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub identity: Option<crate::relink::MediaIdentity>,
    /// 번호 붙은 사진들을 한 영상으로 읽는 원본이면 그 정보([`crate::image_sequence`]). `path`는 첫 장이다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_sequence: Option<crate::image_sequence::ImageSequence>,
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

    /// 프레임 레이트가 `rate`인 시퀀스에 통째로 놓을 때의 길이(프레임). 사진은 기본 길이(설정 ▸ 타임라인 ▸ 스틸
    /// 이미지 기본 길이, [`crate::defaults`]), 합성 항목은 만들 때 정한 길이.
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
            // 가장 가까운 프레임 수로(최소 한 프레임).
            MediaKind::Still | MediaKind::Graphic => crate::defaults::get().still.frames(rate),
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
            AudioChannels::Mono => t!("모노"),
            AudioChannels::Stereo => t!("스테레오"),
            AudioChannels::Surround51 => "5.1",
            AudioChannels::Adaptive => t!("적응형"),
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
    /// 클립 수정 ▸ 타임코드로 정한 시작 타임코드. 없으면 파일의 것([`MediaInfo::timecode`])이다. 파일 정보는 다시
    /// 연결하면 바뀌므로 따로 둔다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timecode: Option<String>,
    /// 클립 수정 ▸ 타임코드의 테이프 이름.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tape_name: Option<String>,
    /// 푸티지 해석 ▸ 색상 관리로 정한 원본 색 공간. 없으면 파일 메타데이터대로다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color_space: Option<ColorSpace>,
    /// 하위 클립이면 그 구간(파일은 원래 항목과 같다).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subclip: Option<Subclip>,
    /// 파일 ▸ 오프라인으로 만들기…로 오프라인이 된 항목. 다시 연결할 때까지 클립은 오프라인 화면과 무음이다.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub offline: bool,
    /// 클립 ▸ 프록시로 붙인 가벼운 사본(FilmCraft `crates/project/src/item.rs`의 `proxy`). 보기 ▸ 프록시 전환을
    /// 켜면 모니터가 그림을 이 파일에서 읽는다([`crate::RenderPlan::with_proxies`]). 소리와 내보내기는 언제나 원본이다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proxy: Option<PathBuf>,
}

/// 하위 클립(FilmCraft `crates/project/src/item.rs`의 `ItemKind::Subclip`, MIT/Apache-2.0): 원본 파일의 한 구간을
/// 따로 둔 프로젝트 항목. 소스 모니터에는 이 구간만 보이고, 놓으면 이 구간이 놓인다. 클립은 파일의 시각을 그대로
/// 쓴다.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Subclip {
    /// 시작(포함)과 끝(제외), 파일 시각.
    pub start: Tick,
    pub end: Tick,
    /// 트림을 하위 클립 경계로 제한: 이 항목의 클립을 구간 밖까지 늘이지 못한다(끄면 파일 끝까지).
    #[serde(default)]
    pub restrict_trims: bool,
}

impl MediaAsset {
    /// 소스 모니터의 처음이 파일의 어디인지: 하위 클립이면 그 시작, 아니면 0. 소스 모니터의 위치와 그 표시·마커는
    /// 여기서부터 센다.
    pub fn source_offset(&self) -> Tick {
        self.subclip.map_or(Tick(0), |sub| sub.start)
    }

    /// 소스 모니터에 보이고 놓이는 길이(`rate` 격자의 프레임 수): 하위 클립이면 그 구간, 아니면
    /// [`MediaInfo::placement_frames`].
    pub fn placement_frames(&self, rate: FrameRate) -> i64 {
        match self.subclip {
            Some(sub) => rate.tick_to_frame(Tick(sub.end.0 - sub.start.0)).max(1),
            None => self.info.placement_frames(rate),
        }
    }

    /// 소스 마커를 둘 수 있는 길이(소스 모니터의 시각): 하위 클립이면 그 구간, 아니면 파일 길이.
    pub fn marker_length(&self) -> Tick {
        self.subclip
            .map_or(self.info.duration(), |sub| Tick(sub.end.0 - sub.start.0))
    }

    /// 이 항목의 클립을 다듬을 수 있는 한계(파일 시각): 경계로 제한한 하위 클립은 그 구간, 아니면 파일 전체.
    pub fn trim_bounds(&self) -> (Tick, Tick) {
        match self.subclip {
            Some(sub) if sub.restrict_trims => (sub.start, sub.end),
            _ => (Tick(0), self.info.duration()),
        }
    }

    /// 그릴 때 읽는 모습: 푸티지 해석의 색 공간을 영상 정보([`VideoStreamInfo::hdr`])에 옮긴 사본. Rec. 709와
    /// sRGB는 SDR 그대로, HLG·PQ는 HDR 변환(PQ의 최대 밝기는 파일이 PQ면 파일의 것), 그 밖은 [`Hdr::Space`]다.
    pub fn interpreted(&self) -> MediaAsset {
        let mut asset = self.clone();
        if let (Some(space), Some(video)) = (self.color_space, asset.info.video.as_mut()) {
            video.hdr = match space {
                ColorSpace::Rec709 | ColorSpace::Srgb => None,
                ColorSpace::Rec2100Hlg => Some(Hdr::Hlg),
                ColorSpace::Rec2100Pq => Some(match video.hdr {
                    Some(pq @ Hdr::Pq { .. }) => pq,
                    _ => Hdr::Pq {
                        peak_nits: DEFAULT_PQ_PEAK_NITS,
                    },
                }),
                other => Some(Hdr::Space(other)),
            };
        }
        asset
    }

    /// [`Self::interpreted`]에 시퀀스의 색상 관리(`sdr`)를 더한 모습.
    pub fn interpreted_in(&self, sdr: SdrConversion) -> MediaAsset {
        let mut asset = self.interpreted();
        if let Some(video) = asset.info.video.as_mut() {
            video.hdr = video.hdr.map(|hdr| hdr.managed(sdr));
        }
        asset
    }

    /// 이 항목의 시작 타임코드: 정한 것, 아니면 파일의 것.
    pub fn start_timecode(&self) -> Option<&str> {
        self.timecode.as_deref().or(self.info.timecode.as_deref())
    }

    /// 오프라인 화면으로 그릴 때의 항목(렌더 계획에서): 오프라인으로 표시하고, 그림은 SDR 사진처럼(순차 주사, 정사각
    /// 픽셀) 다룬다. 원래 영상의 HDR 변환이나 디인터레이스가 오프라인 화면에 걸리지 않게 한다.
    pub fn as_offline(&self) -> MediaAsset {
        let mut asset = self.clone();
        asset.offline = true;
        asset.color_space = None;
        if let Some(video) = asset.info.video.as_mut() {
            video.hdr = None;
            video.interlaced = false;
            video.pixel_aspect = None;
            video.color_space = None;
            video.pix_fmt = "rgb24".into();
        }
        asset
    }

    /// 그림을 프록시에서 읽을 때의 항목(프록시가 없거나, 동영상이 아니거나, 오프라인이면 `None`). 프록시는
    /// 내보내기와 같은 길로 원본을 Rec. 709 SDR로 줄여 쓴 것이므로(프록시 만들기) SDR·순차 주사로 읽고, 원래 보이는
    /// 크기로 다시 늘린다(`pixel_aspect`가 있으면 디코딩할 때 `width`×`height`로 맞춘다). 알파가 있는 원본의 프록시는
    /// 알파를 담는다.
    pub fn proxied(&self) -> Option<MediaAsset> {
        let proxy = self.proxy.as_ref()?;
        if self.offline || self.info.kind != MediaKind::Movie || self.info.image_sequence.is_some() {
            return None;
        }
        let mut asset = self.clone();
        asset.info.path = proxy.clone();
        asset.color_space = None;
        let video = asset.info.video.as_mut()?;
        let alpha = video.has_alpha();
        video.index = 0;
        video.hdr = None;
        video.interlaced = false;
        video.pixel_aspect = Some((1, 1));
        video.color_space = Some("bt709".into());
        video.pix_fmt = if alpha { "yuva444p10le" } else { "yuv422p10le" }.into();
        Some(asset)
    }

    /// 파일에서 온 항목인지(동영상·소리 파일·사진). 시퀀스·그래픽·합성 항목은 파일이 없다.
    pub fn has_file(&self) -> bool {
        self.info.synthetic.is_none()
            && matches!(
                self.info.kind,
                MediaKind::Movie | MediaKind::AudioOnly | MediaKind::Still
            )
    }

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
