//! 편집 기본값: 설정 ▸ 타임라인의 기본 길이(스틸 이미지, 비디오·오디오 전환)와 설정 ▸ 레이블의 레이블 기본값
//! (FilmCraft `crates/engine/src/settings/prefs.rs`의 `TimelinePrefs::still_duration` 등과 `labels.rs`의
//! `LabelDefaults`).
//!
//! 앱이 설정을 읽거나 바꿀 때 화면을 그리는 스레드에 [`set`]으로 둔다. 편집은 그 스레드에서 하므로 스레드마다
//! 두고, 설정하지 않은 스레드(작업 스레드, 테스트)는 FilmCraft의 기본값([`EditDefaults::default`])을 쓴다.

use std::cell::Cell;

use serde::{Deserialize, Serialize};

use crate::label::Label;
use crate::time::FrameRate;

/// 기본 길이 하나: 프레임 수나 초.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Length {
    Frames(i64),
    Seconds(f64),
}

impl Length {
    /// 빠르기 `rate`의 프레임 수(가장 가까운 프레임, 적어도 1).
    pub fn frames(self, rate: FrameRate) -> i64 {
        match self {
            Length::Frames(n) => n.max(1),
            Length::Seconds(s) => {
                let frames = s.max(0.0) * f64::from(rate.num()) / f64::from(rate.den());
                (frames.round() as i64).max(1)
            }
        }
    }
}

/// 설정 ▸ 레이블 ▸ 레이블 기본값: 종류마다 레이블을 붙이지 않은 항목이 쓰는 레이블([`crate::Project::item_label`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LabelDefaults {
    /// 동영상(오디오 및 비디오).
    pub movie: Label,
    pub video: Label,
    pub audio: Label,
    pub still: Label,
    pub sequence: Label,
    pub dynamic_link: Label,
    pub bin: Label,
    pub captions: Label,
}

impl Default for LabelDefaults {
    fn default() -> Self {
        Self {
            movie: Label::Iris,
            video: Label::Violet,
            audio: Label::Caribbean,
            still: Label::Lavender,
            sequence: Label::Forest,
            dynamic_link: Label::Rose,
            bin: Label::Mango,
            captions: Label::Mango,
        }
    }
}

/// 편집 기본값.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EditDefaults {
    /// 사진·그래픽·길이를 정하지 않은 합성 항목을 처음 놓을 때의 길이.
    pub still: Length,
    /// 영상·소리 트랙에 놓는 전환의 기본 길이.
    pub video_transition: Length,
    pub audio_transition: Length,
    pub labels: LabelDefaults,
}

impl Default for EditDefaults {
    fn default() -> Self {
        Self {
            still: Length::Seconds(5.0),
            video_transition: Length::Frames(30),
            audio_transition: Length::Seconds(1.0),
            labels: LabelDefaults::default(),
        }
    }
}

thread_local! {
    static DEFAULTS: Cell<Option<EditDefaults>> = const { Cell::new(None) };
}

/// 이 스레드의 편집 기본값.
pub fn get() -> EditDefaults {
    DEFAULTS.with(Cell::get).unwrap_or_default()
}

/// 이 스레드의 편집 기본값을 바꾼다.
pub fn set(defaults: EditDefaults) {
    DEFAULTS.with(|d| d.set(Some(defaults)));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lengths_round_to_whole_frames_and_defaults_are_per_thread() {
        let ntsc = FrameRate::new(30_000, 1001).unwrap();
        assert_eq!(Length::Seconds(5.0).frames(ntsc), 150);
        assert_eq!(Length::Seconds(0.001).frames(ntsc), 1);
        assert_eq!(Length::Frames(0).frames(ntsc), 1);
        assert_eq!(Length::Frames(12).frames(ntsc), 12);
        assert_eq!(get(), EditDefaults::default());
        set(EditDefaults {
            still: Length::Frames(48),
            ..EditDefaults::default()
        });
        assert_eq!(get().still, Length::Frames(48));
        std::thread::spawn(|| assert_eq!(get(), EditDefaults::default()))
            .join()
            .unwrap();
    }
}
