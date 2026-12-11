//! 파일 ▸ 새로 만들기의 합성 항목(FilmCraft `crates/project/src/item.rs`의 `ItemKind::AdjustmentLayer`와
//! `crates/media/src/generators.rs`): 조정 레이어, 컬러 바 및 톤, 색상 매트, 블랙 비디오, 범용 카운트다운 리더, 투명
//! 비디오.
//!
//! 파일이 없는 프로젝트 항목이라 설정만 프로젝트 파일에 남고, 원본처럼 놓을 때는 [`SyntheticItem::as_source`]를
//! 쓴다. 사진처럼 길이에 제한이 없고, 처음 놓을 때의 길이는 만들 때 정한다(기본 5초).
//!
//! - **조정 레이어**는 그림이 없다. 그 클립의 효과·동작·불투명도·페이드·마스크·혼합 모드가 아래 트랙들을 합성한
//!   그림에 걸린다(렌더 계획의 층, [`crate::Layer`]). 전환은 그 효과를 서서히 넣고 뺀다.
//! - **색상 매트·블랙 비디오·투명 비디오**는 한 색의 그림이다. 색상 매트는 색을 바꿀 수 있다.
//! - **컬러 바 및 톤**은 SMPTE HD 컬러 바와 1 kHz −20 dBFS 소리, **범용 카운트다운 리더**는 8부터 세는 숫자와 도는
//!   바늘, 매초 첫 프레임 동안의 1 kHz −20 dBFS 소리다(소리는 스테레오 48 kHz).

use std::path::PathBuf;

use katarina_i18n::t;
use serde::{Deserialize, Serialize};

use crate::model::{AssetId, AudioStreamInfo, MediaAsset, MediaInfo, MediaKind, VideoStreamInfo};
use crate::time::FrameRate;

/// 합성 항목의 가장 큰 가로·세로(FilmCraft 색상 매트 창의 한도).
pub const MAX_SYNTHETIC_SIZE: u32 = 16_384;
/// 처음 놓을 때의 기본 길이와 가장 긴 길이(초, FilmCraft와 같다).
pub const SYNTHETIC_DEFAULT_SECONDS: i64 = 5;
pub const SYNTHETIC_MAX_SECONDS: i64 = 36_000;
/// 소리가 있는 합성 항목의 샘플 레이트(FilmCraft와 같다).
pub const SYNTHETIC_SAMPLE_RATE: u32 = 48_000;

/// 합성 항목의 종류.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Synthetic {
    /// 아래 트랙들을 합성한 그림에 효과를 거는 층.
    Adjustment,
    /// 한 색(sRGB)의 그림.
    ColorMatte {
        color: [u8; 3],
    },
    BlackVideo,
    /// 완전히 투명한 그림.
    TransparentVideo,
    /// SMPTE HD 컬러 바와 1 kHz 소리.
    BarsAndTone,
    /// 범용 카운트다운 리더: 8초 동안 세는 숫자와 매초의 삑 소리.
    CountingLeader,
}

impl Synthetic {
    /// 새로 만들 때의 이름(FilmCraft 한국어 번역과 같다).
    pub fn default_name(self) -> &'static str {
        match self {
            Synthetic::Adjustment => t!("조정 레이어"),
            Synthetic::ColorMatte { .. } => t!("색상 매트"),
            Synthetic::BlackVideo => t!("블랙 비디오"),
            Synthetic::TransparentVideo => t!("투명 비디오"),
            Synthetic::BarsAndTone => t!("컬러 바 및 톤"),
            Synthetic::CountingLeader => t!("범용 카운트다운 리더"),
        }
    }

    /// 소리가 있는지(컬러 바 및 톤, 범용 카운트다운 리더).
    pub fn has_audio(self) -> bool {
        matches!(self, Synthetic::BarsAndTone | Synthetic::CountingLeader)
    }

    /// 그림이 투명한지(조정 레이어도 아래가 비쳐 보인다).
    fn has_alpha(self) -> bool {
        matches!(self, Synthetic::Adjustment | Synthetic::TransparentVideo)
    }

    /// 그림의 한 색(RGBA). 한 색이 아니면(조정 레이어, 컬러 바, 리더) `None`.
    pub fn color(self) -> Option<[u8; 4]> {
        match self {
            Synthetic::Adjustment | Synthetic::BarsAndTone | Synthetic::CountingLeader => None,
            Synthetic::ColorMatte { color: [r, g, b] } => Some([r, g, b, 255]),
            Synthetic::BlackVideo => Some([0, 0, 0, 255]),
            Synthetic::TransparentVideo => Some([0, 0, 0, 0]),
        }
    }
}

/// 프로젝트 패널의 합성 항목 하나.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyntheticItem {
    pub id: AssetId,
    pub name: String,
    pub kind: Synthetic,
    pub width: u32,
    pub height: u32,
    pub frame_rate: FrameRate,
    /// 처음 놓을 때의 길이(`frame_rate`로 센 프레임).
    pub frames: i64,
}

impl SyntheticItem {
    /// 원본처럼 놓을 때의 자산(파일이 없다. 경로와 이름은 항목의 이름이다).
    pub fn as_source(&self) -> MediaAsset {
        MediaAsset {
            id: self.id,
            info: MediaInfo {
                path: PathBuf::from(&self.name),
                kind: MediaKind::Synthetic,
                frame_rate: self.frame_rate,
                frame_count: self.frames,
                video: Some(VideoStreamInfo {
                    index: 0,
                    codec: "synthetic".into(),
                    width: self.width,
                    height: self.height,
                    pix_fmt: if self.kind.has_alpha() { "rgba" } else { "rgb24" }.into(),
                    color_space: None,
                    hdr: None,
                    interlaced: false,
                    pixel_aspect: None,
                }),
                audio: self.kind.has_audio().then(|| AudioStreamInfo {
                    index: 1,
                    codec: "synthetic".into(),
                    sample_rate: SYNTHETIC_SAMPLE_RATE,
                    channels: 2,
                }),
                notices: Vec::new(),
                timecode: None,
                synthetic: Some(self.kind),
                identity: None,
                image_sequence: None,
            },
            // 이름에 `/`나 `.`이 있어도 그대로 보이게 경로에서 뽑지 않는다.
            name: Some(self.name.clone()),
            channel_map: None,
            timecode: None,
            tape_name: None,
            color_space: None,
            subclip: None,
            offline: false,
            proxy: None,
        }
    }

    /// 프로젝트 파일에서 읽은 값이 쓸 만한지.
    pub(crate) fn is_valid(&self) -> bool {
        (1..=MAX_SYNTHETIC_SIZE).contains(&self.width)
            && (1..=MAX_SYNTHETIC_SIZE).contains(&self.height)
            && self.frames > 0
            && i128::from(self.frames) * i128::from(self.frame_rate.den())
                <= i128::from(SYNTHETIC_MAX_SECONDS) * i128::from(self.frame_rate.num())
    }
}
