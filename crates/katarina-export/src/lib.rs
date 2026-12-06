//! Katarina 내보내기.
//!
//! [`katarina_core::RenderPlan`]을 받아 H.264/AAC MP4를 만든다. 어떤 프레임과
//! 샘플이 들어가는지는 미리보기와 같은 필터 그래프 생성기
//! (`katarina_media::graph`)가 정하므로, 화면에서 본 편집 결과와 내보낸
//! 파일의 순서·길이가 같다.

mod args;
mod job;
mod overlay;

pub use args::{BitrateMode, ExportSettings, Pass, Profile, Scaling, build_args, build_pass_args};
pub use job::{ExportError, ExportJob, ExportStatus};
pub use overlay::{Overlay, Picture, write_overlay};
