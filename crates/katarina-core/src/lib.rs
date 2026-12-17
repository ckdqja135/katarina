//! Katarina 편집 코어.
//!
//! 시간 모델, 미디어 원본, 트랙과 클립으로 된 시퀀스, 편집 명령, 되돌리기, 프로젝트
//! 파일 형식을 담는다. UI·FFmpeg·파일 I/O에 의존하지 않으며, 미리보기와 내보내기는
//! 모두 여기서 만든 [`RenderPlan`]을 통해 같은 편집 결과를 읽는다.

pub mod attributes;
pub mod automate;
mod blend;
mod captions;
pub mod defaults;
mod edit;
pub mod effect_preset;
mod effects;
pub mod essential;
pub mod exchange;
mod fx;
pub mod grade;
pub mod graphic;
pub mod graphic_design;
pub mod image_sequence;
mod items;
pub mod keyframe;
pub mod keyframe_edit;
mod label;
mod marker;
pub mod mask;
mod model;
mod multicam;
mod nest;
pub mod previews;
mod project;
mod project_settings;
pub mod relink;
mod remap;
mod remix;
mod render;
mod search_bin;
pub mod simplify;
mod speed;
mod sync;
mod synthetic;
pub mod template;
pub mod through;
mod time;
mod timeline;
pub mod transcript;
mod transition;
mod trim_edit;

pub use automate::Automate;
pub use blend::Blend;
pub use captions::{
    CAPTION_SECONDS, CaptionAlign, CaptionAnchor, CaptionStyle, Cue, NEW_CAPTION_TEXT, parse_srt, write_srt,
    write_srt_range, write_vtt_range,
};
pub use edit::{Clipboard, Edge, EditError, Removed};
pub use effect_preset::{EffectPreset, KeyframeMode, PresetPreview};
pub use effects::{
    ANTI_FLICKER_RANGE, BALANCE_RANGE, CHANNEL_RANGE, EffectEdit, Effects, FRAME_SIZE_RANGE, FieldOptions,
    FieldProcessing, GAIN_RANGE, GainMode, Keyframe, Keyframes, OPACITY_RANGE, POSITION_RANGE, Property,
    ROTATION_RANGE, SCALE_RANGE, TimeInterpolation, VOLUME_RANGE, fill_scale,
};
pub use essential::{AudioType, EssentialSound, Section, Setting, SlotId};
pub use fx::{
    CURVE_ONE, Extra, Form, Fx, FxKind, LIGHT_PARAMS, LIGHTS, LUT_MAX_BYTES, Param, TEXT_MAX_BYTES, WHEEL_ONE, grading,
    ultra_key,
};
pub use graphic::{GRAPHIC_ASSET, Graphic, GraphicLayer};
pub use items::{Bin, NEW_BIN_NAME};
pub use label::{HexColor, Label};
pub use marker::{
    MARKER_AUTHOR_MAX, MARKER_FRAMES_MAX, MARKER_TEXT_MAX, MARKER_URL_MAX, Marker, MarkerChange, MarkerColor,
    MarkerKind, MarkerOwner, ripple_markers, web_url,
};
pub use model::{
    AssetId, AudioChannels, AudioStreamInfo, CaptionId, ChannelMap, ClipId, ColorSpace, DEFAULT_PQ_PEAK_NITS, Hdr,
    HlgSdr, LinkId, MarkerId, MediaAsset, MediaInfo, MediaKind, MediaNotice, STILL_DEFAULT_SECONDS, SdrConversion,
    Subclip, TrackId, TransitionId, VideoStreamInfo,
};
pub use multicam::{Camera, CameraPage, MAX_MERGED_AUDIO, MulticamAngle, MulticamAudio, MulticamSource};
pub use project::{
    EditCommand, FILE_FORMAT, FILE_VERSION, Gap, HISTORY_LIMIT, HistoryEntry, ImportFolder, ManagedFile, ManagerPlan,
    Moved, PlaceTrack, Project, ProjectFileError, ProjectSnapshot, SHORTS_SIZE, TrackChange, playhead_after_removal,
};
pub use project_settings::{CaptureFormat, IngestAction, IngestSettings, ProjectSettings, ScratchDisks, TimeDisplay};
pub use remap::{MAX_PAUSE, MAX_RAMP, Remap, RemapKeyChange, Run, SpeedKey};
pub use remix::{Remix, RemixPiece, sample_tick, tick_samples};
pub use render::{
    Animation, AudioCurve, AudioLane, AudioSpan, Fade, Layer, Mix, PICKED_SOURCE, RenderError, RenderPlan, Segment,
    Stack, Stamp, Timing, TrackStrip, clip_frames, tail_of,
};
pub use search_bin::{FindOp, FindQuery, FindRow, SearchBin};
pub use speed::{FULL_SPEED, HOLD_SEGMENT_SECONDS, HoldOn, Pace, SPEED_RANGE};
pub use sync::{SyncPoint, SyncUnit, parse_timecode, timecode_time};
pub use synthetic::{
    MAX_SYNTHETIC_SIZE, SYNTHETIC_DEFAULT_SECONDS, SYNTHETIC_MAX_SECONDS, SYNTHETIC_SAMPLE_RATE, Synthetic,
    SyntheticItem,
};
pub use time::{FrameRate, SeqFrame, SrcFrame, TICKS_PER_SECOND, Tick};
pub use timeline::{
    AutomationMode, Caption, CaptionTrack, Clip, Ids, Lane, LaneKey, Marks, MixStrip, OutputSettings, Sequence,
    SplitMarks, Strip, Track, TrackChannels, TrackKind, TrackLanes, Transition, TransitionKind, lane_value_at,
};
pub use transition::Align;
pub use trim_edit::{EditPoint, TrimBy, TrimKind};
