//! Katarina 편집 코어.
//!
//! 시간 모델, 미디어 자산, 시퀀스, 편집 명령을 담는다. UI·FFmpeg·파일 I/O에
//! 의존하지 않으며, 미리보기와 내보내기는 모두 여기서 만든 [`RenderPlan`]을
//! 통해 같은 편집 결과를 읽는다.

mod model;
mod project;
mod sequence;
mod time;

pub use model::{AssetId, AudioStreamInfo, Clip, ClipId, MediaAsset, MediaInfo, MediaNotice, VideoStreamInfo};
pub use project::{EditCommand, Project, RenderPlan, playhead_after_removal};
pub use sequence::{AudioSpan, EditError, OutputSettings, Removed, Segment, Sequence};
pub use time::{FrameRate, SeqFrame, SrcFrame};
