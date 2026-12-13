//! Katarina 내보내기.
//!
//! [`katarina_core::RenderPlan`]을 받아 고른 형식(H.264·ProRes·DNxHR 영상, 그림 시퀀스, GIF, 소리만)으로
//! 만든다. 어떤 프레임과 샘플이 들어가는지는 미리보기와 같은 필터 그래프 생성기
//! (`katarina_media::graph`)가 정하므로, 화면에서 본 편집 결과와 내보낸
//! 파일의 순서·길이가 같다.

mod args;
mod format;
mod job;
mod overlay;
mod presets;
mod still;

pub use args::{ExportSettings, HARDWARE_H264, Pass, build_args, build_pass_args, build_still_args, transparent_plan};
pub use format::{
    AudioCodec, BitrateMode, DnxhrProfile, ExrCompression, Format, Metadata, Mux, PixelAspect, ProResProfile, Profile,
    SampleSize, Scaling,
};
pub use job::{ExportError, ExportJob, ExportStatus};
pub use overlay::{Overlay, Picture, write_overlay};
pub use presets::{DEFAULT_PRESET, Preset, find_preset, preset_key, presets};
pub use still::{Still, StillFormat, export_still};
