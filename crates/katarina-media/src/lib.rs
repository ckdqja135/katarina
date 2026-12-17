//! Katarina 미디어 계층.
//!
//! FFmpeg·ffprobe를 외부 프로세스로 실행해 파일을 검사하고, 미리보기용
//! 프레임과 PCM을 디코딩하고, 오디오 장치로 소리를 낸다. 어떤 프레임과
//! 샘플을 쓸지는 `katarina-core`의 [`katarina_core::RenderPlan`]이 정한다.

pub mod analysis;
mod animate;
mod audio_in;
mod audio_out;
pub mod blend;
mod color_space;
pub mod decode;
pub mod drawn;
mod fx;
pub mod graph;
pub mod graphic;
pub mod hdr;
mod image_sequence;
pub mod loudness;
pub mod mask;
pub mod offline;
pub mod overview;
pub mod peak;
mod player;
pub mod probe;
pub mod process;
pub mod remix;
mod reverb;
pub mod scene;
pub mod shorts;
pub mod speech;
pub mod sync;
mod synthetic;
pub mod tools;

pub use audio_in::{AudioInput, DeviceInput, InputFormat};
pub use audio_out::{AudioDevices, OutputConfig, SimulatedAudio, audio_devices, set_output_config};
pub use decode::VideoFrame;
pub use overview::Thumbnail;
pub use player::{AudioBackend, AudioStatus, MAX_PREVIEW_SIZE, Player, Snapshot};
pub use probe::{ProbeError, Unsupported, probe, probe_cancellable};
pub use tools::{Encoders, FfmpegTools, PcmRequest, ToolError};
