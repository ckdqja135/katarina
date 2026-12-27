//! [`RenderPlan`]을 FFmpeg 인자로 바꾼다. 프로세스를 실행하지 않는 순수 함수다.
//!
//! 어떤 프레임과 샘플이 들어가는지(필터 그래프)는 형식과 상관없이 같다. 끝에 형식마다 다른 마무리 필터,
//! 인코더 인자([`video_codec`], [`audio_codec`]), 담는 형식 인자([`container`])가 붙는다.

use std::ffi::OsString;
use std::path::Path;

use katarina_core::{FrameRate, RenderError, RenderPlan, Sequence};
use katarina_i18n::t;
use katarina_media::graph::{GLOBAL_ARGS, Graph, silence};

use crate::format::{
    AudioCodec, BitrateMode, DnxhrProfile, ExrCompression, Format, Metadata, Mux, PixelAspect, ProResProfile, Profile,
    SampleSize, Scaling,
};
use crate::overlay::Overlay;
use crate::still::Still;

/// 컷 사이 간격이 이보다 짧으면 같은 입력에서 디코딩으로 건너뛴다(밀리초).
/// 더 길면 입력을 하나 더 열어 그 위치로 탐색한다.
const MAX_GAP_MS: i64 = 10_000;
/// 한 번에 여는 입력 수 상한. 입력마다 디코더가 뜨므로 제한한다.
const MAX_INPUTS: usize = 8;

/// 인코딩 설정. 기본값은 FilmCraft의 기본 사전 설정 "소스와 일치 – 적응형 높은 비트 전송률"과
/// 같다: H.264 High, VBR 1패스, 픽셀당 0.2비트, AAC 320kbps 48kHz 스테레오.
#[derive(Clone, Debug, PartialEq)]
pub struct ExportSettings {
    /// 형식. 바꿀 때는 [`ExportSettings::switch_format`]으로 그 형식의 기본값에서 시작한다.
    pub format: Format,
    /// 출력 크기. `None`이면 시퀀스(소스)와 같다. 영상 코덱은 짝수로 내린다.
    pub frame_size: Option<(u32, u32)>,
    /// 출력 프레임 레이트. `None`이면 시퀀스와 같다.
    pub frame_rate: Option<FrameRate>,
    pub scaling: Scaling,
    pub pixel_aspect: PixelAspect,
    /// 알파 채널을 담는다(담을 수 있는 형식에서만, [`ExportSettings::keeps_alpha`]). 아니면 검은 바탕에 얹는다.
    pub alpha: bool,
    pub profile: Profile,
    /// 모든 프레임을 키프레임으로(H.264). 켜면 키프레임 간격은 쓰지 않는다.
    pub all_intra: bool,
    /// H.264 레벨(예: "4.1"). `None`이면 자동.
    pub level: Option<String>,
    pub bitrate: BitrateMode,
    /// 목표 비트 전송률(Mbps). `None`이면 적응형(픽셀당 [`ExportSettings::adaptive_bits`]비트).
    pub target_mbps: Option<f64>,
    /// 적응형 비트 전송률의 픽셀당 비트(높은 0.2, 중간 0.1, 낮은 0.05).
    pub adaptive_bits: f64,
    /// 최대 비트 전송률(Mbps, VBR에서 목표를 정했을 때). `None`이면 목표의 1.5배.
    pub max_mbps: Option<f64>,
    /// CRF 방식의 품질(0~51, 낮을수록 고화질).
    pub crf: u8,
    /// 키프레임 간격(프레임). `None`이면 2초.
    pub keyframe_distance: Option<u32>,
    /// libx264 속도 사전 설정.
    pub preset: String,
    /// H.264를 가능하면 시스템의 하드웨어 인코더([`HARDWARE_H264`])로 인코딩한다. 기본은 끔: 하드웨어 인코더는
    /// 같은 비트 전송률에서 화질이 조금 낮고 기계마다 다른 파일을 만든다. 하드웨어 인코더가 받지 않는 설정
    /// ([`ExportSettings::hardware_declined`])이나 하드웨어 인코더가 없는 기계에서는 x264로 인코딩한다.
    pub hardware: bool,
    /// H.264를 담는 파일 형식.
    pub mux: Mux,
    pub prores: ProResProfile,
    pub dnxhr: DnxhrProfile,
    /// JPEG 품질(1~100, Motion JPEG과 JPEG 시퀀스).
    pub quality: u8,
    pub exr_compression: ExrCompression,
    /// 영상 형식에 소리를 담는다(소리만 내보내는 형식은 늘 담는다).
    pub export_audio: bool,
    /// 영상에 담는 소리의 코덱. 담는 형식이 받지 않으면 형식의 기본으로 바뀐다([`ExportSettings::audio_codec`]).
    pub audio_codec: AudioCodec,
    /// 출력 샘플 레이트. `None`이면 시퀀스와 같다.
    pub sample_rate: Option<u32>,
    /// 1(모노), 2(스테레오), 6(5.1).
    pub channels: u32,
    pub audio_bitrate_kbps: u32,
    /// PCM·FLAC 샘플 크기.
    pub sample_size: SampleSize,
    /// FLAC 압축 수준(0 가장 빠름 ~ 8 가장 작음). 모두 무손실이다.
    pub flac_level: u8,
    /// AAC 오디오를 MPEG-4(.m4a) 대신 ADTS(.aac)로 쓴다. 목적지 이름이 .aac로 끝나면 내보내기 작업이 켠다
    /// (FilmCraft와 같다).
    pub adts: bool,
    pub metadata: Metadata,
    /// 영상 위에 얹을 그림 흐름(번인할 자막). 시퀀스 크기에서 얹고, 출력 크기가 다르면 함께 바뀐다.
    pub overlay: Option<Overlay>,
}

impl Default for ExportSettings {
    fn default() -> Self {
        Self {
            format: Format::H264,
            frame_size: None,
            frame_rate: None,
            scaling: Scaling::Fit,
            pixel_aspect: PixelAspect::Square,
            alpha: false,
            profile: Profile::High,
            all_intra: false,
            level: None,
            bitrate: BitrateMode::Vbr1,
            target_mbps: None,
            adaptive_bits: ADAPTIVE_BITS_PER_PIXEL,
            max_mbps: None,
            crf: 23,
            keyframe_distance: None,
            preset: "medium".to_string(),
            hardware: false,
            mux: Mux::Mp4,
            prores: ProResProfile::Hq,
            dnxhr: DnxhrProfile::Hq,
            quality: 90,
            exr_compression: ExrCompression::None,
            export_audio: true,
            audio_codec: AudioCodec::Aac,
            sample_rate: Some(48_000),
            channels: 2,
            audio_bitrate_kbps: 320,
            sample_size: SampleSize::Int16,
            flac_level: 5,
            adts: false,
            metadata: Metadata::default(),
            overlay: None,
        }
    }
}

/// H.264 하드웨어 인코더: macOS의 VideoToolbox. 다른 운영체제는 아직 없다.
pub const HARDWARE_H264: Option<&str> = if cfg!(target_os = "macos") {
    Some("h264_videotoolbox")
} else {
    None
};

/// 적응형 비트 전송률의 픽셀당 비트(기본, 높은 비트 전송률).
const ADAPTIVE_BITS_PER_PIXEL: f64 = 0.2;
/// H.264 목표 비트 전송률의 하한(bps, FilmCraft와 같다).
const MIN_VIDEO_BPS: f64 = 100_000.0;
/// MP3가 담는 가장 높은 샘플 레이트. 이보다 높으면 이 레이트로 바꿔 담는다.
const MP3_MAX_RATE: u32 = 48_000;

impl ExportSettings {
    /// `format`의 기본 설정(FilmCraft처럼 형식마다 같은 기본값에서, 소리 코덱만 형식에 맞춘다).
    pub fn for_format(format: Format) -> Self {
        Self {
            format,
            audio_codec: default_audio_codec(format),
            ..Self::default()
        }
    }

    /// 형식을 바꾼다. 그 형식의 기본값에서 시작하고 프레임 크기·프레임 레이트, 숨은 x264 속도, 하드웨어 인코딩,
    /// 메타데이터만 그대로 둔다.
    pub fn switch_format(&mut self, format: Format) {
        *self = Self {
            frame_size: self.frame_size,
            frame_rate: self.frame_rate,
            preset: std::mem::take(&mut self.preset),
            hardware: self.hardware,
            metadata: std::mem::take(&mut self.metadata),
            ..Self::for_format(format)
        };
    }

    /// 파일 확장자.
    pub fn extension(&self) -> &'static str {
        match self.format {
            Format::H264 if self.mux == Mux::QuickTime => "mov",
            Format::Aac if self.adts => "aac",
            format => format.extension(),
        }
    }

    /// QuickTime(MOV) 파일에 담는다.
    pub fn quicktime(&self) -> bool {
        match self.format {
            Format::H264 => self.mux == Mux::QuickTime,
            format => matches!(format, Format::ProRes | Format::DnxHr | Format::Mjpeg),
        }
    }

    /// 영상 형식이 이 소리 코덱을 담지 못하면 그 이유. MP4는 AAC·FLAC, QuickTime은 AAC·PCM을 담는다
    /// (FilmCraft는 QuickTime에도 FLAC을 담지만 FFmpeg의 QuickTime 멀티플렉서는 FLAC을 받지 않는다).
    pub fn audio_codec_unavailable(&self, codec: AudioCodec) -> Option<&'static str> {
        match (self.quicktime(), codec) {
            (false, AudioCodec::Pcm) => Some(t!("MP4에는 비압축(PCM) 소리를 담을 수 없습니다")),
            (true, AudioCodec::Flac) => Some(t!("QuickTime에는 FLAC 소리를 담을 수 없습니다")),
            _ => None,
        }
    }

    /// 실제로 쓰는 소리 코덱.
    pub fn audio_codec(&self) -> AudioCodec {
        match self.format {
            Format::Wav | Format::Aiff => AudioCodec::Pcm,
            Format::Flac => AudioCodec::Flac,
            Format::Aac => AudioCodec::Aac,
            Format::Mp3 => AudioCodec::Mp3,
            _ if self.audio_codec_unavailable(self.audio_codec).is_none() => self.audio_codec,
            format => default_audio_codec(format),
        }
    }

    /// 소리 코덱이 이 샘플 크기를 담지 못하면 그 이유.
    pub fn sample_size_unavailable(&self, size: SampleSize) -> Option<&'static str> {
        match (self.audio_codec(), size) {
            (AudioCodec::Flac, SampleSize::Float32) => Some(t!("FLAC은 정수 샘플만 저장합니다")),
            (AudioCodec::Flac, SampleSize::Int32) => Some(t!("FFmpeg에서 32비트 FLAC은 아직 실험 기능입니다")),
            _ => None,
        }
    }

    /// 실제로 쓰는 샘플 크기: 고른 것을 담지 못하면 담을 수 있는 가장 큰 것.
    pub fn sample_size(&self) -> SampleSize {
        if self.sample_size_unavailable(self.sample_size).is_none() {
            return self.sample_size;
        }
        SampleSize::ALL
            .into_iter()
            .rev()
            .find(|s| self.sample_size_unavailable(*s).is_none())
            .unwrap_or(SampleSize::Int16)
    }

    /// 이 형식이 알파 채널을 담을 수 있다: PNG·TIFF·Targa·OpenEXR, GIF(투명/불투명 두 가지), ProRes 4444·4444 XQ.
    pub fn supports_alpha(&self) -> bool {
        match self.format {
            Format::Png | Format::Tiff | Format::Targa | Format::OpenExr | Format::Gif => true,
            Format::ProRes => self.prores.is_4444(),
            _ => false,
        }
    }

    /// 알파 채널을 담아 내보낸다.
    pub fn keeps_alpha(&self) -> bool {
        self.alpha && self.supports_alpha()
    }

    /// 출력 채널 수(1, 2, 6). MP3는 5.1을 스테레오로 담는다.
    pub fn channel_count(&self) -> u32 {
        match self.channels {
            0 | 1 => 1,
            6.. if self.channels_unavailable(6).is_none() => 6,
            _ => 2,
        }
    }

    /// 소리 코덱이 이 채널 수를 담지 못하면 그 이유.
    pub fn channels_unavailable(&self, channels: u32) -> Option<&'static str> {
        (self.audio_codec() == AudioCodec::Mp3 && channels > 2).then(|| t!("MP3는 스테레오까지 담습니다"))
    }

    /// 소리 코덱이 이 샘플 레이트를 담지 못하면 그 이유.
    pub fn sample_rate_unavailable(&self, rate: u32) -> Option<&'static str> {
        (self.audio_codec() == AudioCodec::Mp3 && rate > MP3_MAX_RATE).then(|| t!("MP3는 48 kHz까지 담습니다"))
    }

    /// 출력 크기와 프레임 레이트.
    pub fn output(&self, plan: &RenderPlan) -> ((u32, u32), FrameRate) {
        let (mut w, mut h) = self
            .frame_size
            .map_or((plan.output.width, plan.output.height), |(w, h)| (w.max(2), h.max(2)));
        if self.format.even_size() {
            (w, h) = (w & !1, h & !1);
        }
        ((w, h), self.frame_rate.unwrap_or(plan.output.frame_rate))
    }

    /// H.264 목표 비트 전송률(bps, 100kbps 이상). CRF이면 `None`.
    pub fn video_bps(&self, plan: &RenderPlan) -> Option<f64> {
        if self.bitrate == BitrateMode::Crf {
            return None;
        }
        let ((w, h), rate) = self.output(plan);
        let bps = self
            .target_mbps
            .map_or(self.adaptive_bits * f64::from(w) * f64::from(h) * rate.as_f64(), |m| {
                m * 1e6
            });
        Some(bps.max(MIN_VIDEO_BPS))
    }

    /// 출력 샘플 레이트. MP3는 48 kHz보다 높으면 48 kHz로 담는다.
    pub fn audio_rate(&self, plan: &RenderPlan) -> u32 {
        self.written_rate(self.sample_rate.unwrap_or(plan.sample_rate))
    }

    /// 샘플 레이트 `rate`를 고르면 실제로 담는 레이트. MP3는 48 kHz보다 높으면 48 kHz다.
    pub fn written_rate(&self, rate: u32) -> u32 {
        if self.sample_rate_unavailable(rate).is_some() {
            MP3_MAX_RATE
        } else {
            rate
        }
    }

    /// 소리를 내보낸다(영상 형식은 담기로 했고 시퀀스에 소리가 있을 때, 소리만 내보내는 형식은 늘).
    pub fn has_audio(&self, plan: &RenderPlan) -> bool {
        self.format.is_audio_only() || (self.format.carries_audio() && self.export_audio && plan.has_audio())
    }

    /// 예상 파일 크기(바이트, FilmCraft의 어림). H.264 CRF는 알 수 없다.
    pub fn estimated_bytes(&self, plan: &RenderPlan) -> Option<u64> {
        let ((w, h), rate) = self.output(plan);
        let (px, fps) = (f64::from(w) * f64::from(h), rate.as_f64());
        let bytes_per_pixel = |opaque: f64, alpha: f64| if self.keeps_alpha() { alpha } else { opaque };
        let nominal = |mbps: f64| mbps * 1e6 * px / (1920.0 * 1080.0) * fps / 29.97;
        let video = match self.format {
            Format::H264 => self.video_bps(plan)?,
            Format::ProRes => nominal(self.prores.nominal_mbps()),
            Format::DnxHr => nominal(self.dnxhr.nominal_mbps()),
            Format::Mjpeg | Format::Jpeg => px * 8.0 * (0.4 + f64::from(self.quality) / 100.0 * 2.0) * fps / 8.0,
            Format::Png => px * bytes_per_pixel(3.0, 4.0) * 0.45 * 8.0 * fps,
            Format::Bmp => px * 3.0 * 8.0 * fps,
            Format::Tiff | Format::Targa => px * bytes_per_pixel(3.0, 4.0) * 8.0 * fps,
            Format::Dpx => px * 4.0 * 8.0 * fps,
            Format::OpenExr => {
                let packed = if self.exr_compression == ExrCompression::None {
                    1.0
                } else {
                    0.5
                };
                px * bytes_per_pixel(6.0, 8.0) * 8.0 * fps * packed
            }
            Format::Gif => px * 0.6 * 8.0 * fps,
            Format::Wav | Format::Aiff | Format::Aac | Format::Mp3 | Format::Flac => 0.0,
        };
        let audio = if self.has_audio(plan) {
            let pcm = f64::from(self.audio_rate(plan))
                * f64::from(self.channel_count())
                * f64::from(self.sample_size().bits());
            match self.audio_codec() {
                AudioCodec::Aac | AudioCodec::Mp3 => f64::from(self.audio_bitrate_kbps) * 1000.0,
                AudioCodec::Pcm => pcm,
                // 음악과 말소리에서 흔한 정도(잡음은 덜, 무음은 훨씬 더 줄어든다).
                AudioCodec::Flac => pcm * 0.6,
            }
        } else {
            0.0
        };
        let seconds = plan.total_frames as f64 / plan.output.frame_rate.as_f64();
        Some(((video + audio) * seconds / 8.0) as u64)
    }

    /// 하드웨어 인코더가 이 H.264 설정을 받지 않으면 그 이유. 하드웨어 인코더는 한 번에 인코딩하고 고정 품질이
    /// 없으며, 8비트, 레벨 5.2까지, 키프레임 간격이 있는 영상만 만든다.
    pub fn hardware_declined(&self) -> Option<&'static str> {
        if self.profile == Profile::High10 {
            Some(t!("하드웨어 인코더는 10비트 H.264를 만들지 않습니다"))
        } else if self.all_intra {
            Some(t!("하드웨어 인코더는 올 인트라로 인코딩하지 않습니다"))
        } else if self.bitrate == BitrateMode::Vbr2 {
            Some(t!("하드웨어 인코더는 2패스로 인코딩하지 않습니다"))
        } else if self.bitrate == BitrateMode::Crf {
            Some(t!("하드웨어 인코더에는 CRF(고정 품질)가 없습니다"))
        } else if self.level.as_deref().is_some_and(|l| l.starts_with('6')) {
            Some(t!("하드웨어 인코더는 레벨 6을 쓰지 않습니다"))
        } else {
            None
        }
    }

    /// 하드웨어 인코더로 인코딩한다. 하드웨어 인코더가 시작하지 못하면 내보내기 작업이 x264로 다시 한다.
    pub fn uses_hardware(&self) -> bool {
        self.format == Format::H264 && self.hardware && HARDWARE_H264.is_some() && self.hardware_declined().is_none()
    }

    /// 두 번 인코딩하는지.
    pub fn two_pass(&self) -> bool {
        self.format == Format::H264 && self.bitrate == BitrateMode::Vbr2
    }

    /// 출력 프레임 수(진행률 계산용).
    pub fn output_frames(&self, plan: &RenderPlan) -> u64 {
        let (_, rate) = self.output(plan);
        let seconds = plan.total_frames as f64 / plan.output.frame_rate.as_f64();
        (seconds * rate.as_f64()).round().max(1.0) as u64
    }
}

/// 형식을 처음 고를 때의 소리 코덱: QuickTime 전문가용 형식은 비압축, FLAC은 FLAC, 나머지는 AAC.
fn default_audio_codec(format: Format) -> AudioCodec {
    match format {
        Format::ProRes | Format::DnxHr | Format::Mjpeg | Format::Wav | Format::Aiff => AudioCodec::Pcm,
        Format::Flac => AudioCodec::Flac,
        _ => AudioCodec::Aac,
    }
}

/// 알파 채널을 담아 내보낼 계획: `sequence`를 다른 시퀀스 안에 놓인 것처럼 그려 클립이 없는 곳을 투명하게
/// 한다. `plan`은 그 시퀀스의 보통 계획이다(안에 놓인 시퀀스와 그래픽의 원본·계획을 여기서 가져온다).
pub fn transparent_plan(sequence: &Sequence, plan: &RenderPlan) -> Result<RenderPlan, RenderError> {
    let mut clear = RenderPlan::build(sequence, &plan.assets, true)?;
    clear.nests = plan.nests.clone();
    clear.graphics = plan.graphics.clone();
    Ok(clear)
}

/// 두 번 인코딩할 때의 몇 번째 인코딩인지.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pass {
    /// 한 번에 끝낸다.
    Only,
    /// 첫 번째: 분석만 하고 파일은 버린다.
    First,
    Second,
}

/// `plan`을 `output`에 `settings`의 형식으로 쓰는 FFmpeg 인자. 그림 시퀀스는 `output`이 번호 자리
/// (`%03d`)가 있는 이름이다.
///
/// 컷은 프레임·샘플 단위로 정확히 자르고 전체를 다시 인코딩한다. 키프레임에
/// 맞춰 컷 위치를 옮기지 않는다. 크기·프레임 레이트·샘플 레이트가 다른 원본은
/// 시퀀스 설정으로 맞추고, 간격은 검은 화면과 무음으로 채우고, 들리는 오디오 트랙은
/// 더해 섞는다. 진행률은 표준 출력으로 나온다.
pub fn build_args(plan: &RenderPlan, settings: &ExportSettings, output: &Path) -> Vec<OsString> {
    build_pass_args(plan, settings, output, Pass::Only, None)
}

/// 두 번 인코딩할 때 각 번째의 FFmpeg 인자. `pass_log`는 분석 기록 파일의 앞부분 경로다.
pub fn build_pass_args(
    plan: &RenderPlan,
    settings: &ExportSettings,
    output: &Path,
    pass: Pass,
    pass_log: Option<&Path>,
) -> Vec<OsString> {
    assemble(plan, settings, output, pass, pass_log, None)
}

/// 프레임 내보내기의 FFmpeg 인자: `plan`의 첫 프레임을 그림 한 장으로 `output`에 쓴다. `overlay`는 얹을
/// 자막이다.
pub fn build_still_args(plan: &RenderPlan, still: Still, overlay: Option<Overlay>, output: &Path) -> Vec<OsString> {
    assemble(plan, &still.settings(overlay), output, Pass::Only, None, Some(still))
}

/// FFmpeg 인자를 만든다. `still`이면 그림 시퀀스 대신 그림 한 장을 쓴다.
fn assemble(
    plan: &RenderPlan,
    settings: &ExportSettings,
    output: &Path,
    pass: Pass,
    pass_log: Option<&Path>,
    still: Option<Still>,
) -> Vec<OsString> {
    let rate = plan.output.frame_rate;
    let max_gap = rate.units_to_frame(MAX_GAP_MS, 1000);
    let size = (plan.output.width, plan.output.height);
    let video = !settings.format.is_audio_only();
    // 시퀀스 크기·프레임으로 만들고(번인할 자막은 여기서 얹는다), 출력 크기·프레임 레이트와 형식에 맞춘다.
    let base = format!("settb=expr={}/{},setpts=N", rate.den(), rate.num());
    let finish = finish(plan, settings);

    // 이어 붙인 뒤 타임스탬프를 프레임 번호·샘플 번호로 다시 매긴다.
    // 영상은 n번째 프레임이 정확히 n/fps초, 오디오는 n번째 샘플이 정확히 n/샘플레이트초가 된다.
    let mut graph = Graph::default();
    let overlay = settings.overlay.as_ref().filter(|_| video);
    // GIF는 다 만든 영상에서 프레임마다 팔레트를 만들어 [v]로 낸다.
    let gif = settings.format == Format::Gif;
    let made = if gif { "vg" } else { "v" };
    if video {
        let (out, tail) = match overlay {
            None => (made, format!("{base}{finish}")),
            Some(_) => ("vb", base.clone()),
        };
        graph.video(plan, &plan.segments, size, "bicubic", max_gap, MAX_INPUTS, &tail, out);
    }
    let audio = pass != Pass::First && settings.has_audio(plan) && {
        // 출력 레이트로의 변환은 샘플 번호로 자르고 섞은 뒤에만 한다(레이트를 적지 않으면 FFmpeg가 앞으로 당긴다).
        let mut tail = format!("aformat=sample_rates={0},asettb=expr=1/{0},asetpts=N", plan.sample_rate);
        if settings.channel_count() == 6 {
            // 소리는 스테레오로 섞으므로 5.1은 왼쪽·오른쪽 앞에 두고 나머지 채널은 비운다.
            tail.push_str(",pan=5.1|FL=c0|FR=c1");
        }
        graph.audio(plan, &plan.audio, &plan.mix, max_gap, MAX_INPUTS, &tail, "a") || {
            // 소리만 내보내는데 들리는 트랙이 없으면 길이만큼 무음을 쓴다.
            let samples = rate.sample_at_frame(plan.total_frames, plan.sample_rate);
            graph.statements.push(silence("as", samples, plan.sample_rate));
            graph.statements.push(format!("[as]{tail}[a]"));
            true
        }
    };
    if let Some(o) = overlay {
        // 그림 흐름은 영상·소리 입력이 모두 붙은 뒤의 입력이다. 끝나면 마지막(투명한) 그림이 남는다.
        // overlay는 영상이 끝난 뒤의 그림에도 프레임을 하나 더 내므로 영상 길이로 자르고, 두 입력의
        // 공통 시간 단위로 내보내므로 프레임 번호로 다시 매긴다.
        graph.statements.push(format!(
            "[vb][{}:v]overlay=x={}:y={}:eof_action=repeat,trim=end_frame={},{base}{finish}[{made}]",
            graph.input_count(),
            o.x,
            o.y,
            plan.total_frames,
        ));
    }
    if gif {
        // 프레임마다 팔레트를 새로 만든다(FilmCraft처럼). 알파는 128 미만이 투명, 이상이 불투명이다.
        let (reserve, threshold) = if settings.keeps_alpha() {
            (1, ":alpha_threshold=128")
        } else {
            (0, "")
        };
        graph.statements.extend([
            "[vg]split[vg0][vg1]".to_string(),
            format!("[vg0]palettegen=stats_mode=single:reserve_transparent={reserve}[vgp]"),
            format!("[vg1][vgp]paletteuse=new=1:dither=sierra2_4a{threshold}[v]"),
        ]);
    }

    let mut args: Vec<OsString> = GLOBAL_ARGS.iter().map(OsString::from).collect();
    // 출력 경로는 방금 이 작업이 새로 만든 임시 파일(폴더)이므로 덮어써도 된다.
    args.push("-y".into());
    args.extend(graph.inputs);
    if let Some(o) = overlay {
        args.extend(["-f", "concat", "-safe", "0", "-i"].map(OsString::from));
        args.push(o.list.clone().into());
    }
    let text = |s: String| OsString::from(s);
    args.extend(katarina_media::graph::filter_complex(&graph.statements));
    if video {
        args.extend(["-map", "[v]"].map(OsString::from));
    }
    if audio {
        args.extend(["-map", "[a]"].map(OsString::from));
    }
    if video {
        args.extend(video_codec(
            plan,
            settings,
            pass,
            pass_log,
            still.is_some_and(|s| s.deep()),
        ));
        let (_, out_rate) = settings.output(plan);
        args.extend([
            "-r".into(),
            text(format!("{}/{}", out_rate.num(), out_rate.den())),
            "-fps_mode".into(),
            "cfr".into(),
        ]);
    }
    if pass == Pass::First {
        // 첫 번째 인코딩은 분석만 한다: 소리 없이, 파일 없이.
        args.extend(["-an", "-f", "null", "-progress", "pipe:1", "-nostats"].map(OsString::from));
        args.push(if cfg!(windows) { "NUL" } else { "/dev/null" }.into());
        return args;
    }
    if audio {
        args.extend(audio_codec(plan, settings));
    }
    // 원본 파일의 태그(제목·설명 등)와 챕터는 옮기지 않는다: FFmpeg는 기본으로 첫 입력의 것을 복사한다.
    args.extend(["-map_metadata", "-1", "-map_chapters", "-1"].map(OsString::from));
    if settings.format.has_metadata() {
        args.extend(metadata(&settings.metadata));
    }
    let (options, muxer) = match still {
        // 번호 없는 이름 하나에 한 장만 쓴다.
        Some(_) => (vec!["-frames:v", "1", "-update", "1"], "image2"),
        None => container(settings),
    };
    args.extend(options.into_iter().map(OsString::from));
    args.extend(["-progress", "pipe:1", "-nostats", "-f", muxer].map(OsString::from));
    args.push(output.into());
    args
}

/// 시퀀스 크기·프레임으로 만든 영상을 출력 크기·픽셀 종횡비·프레임 레이트로 바꾸고 형식에 맞추는 필터들
/// (앞에 쉼표, 바꿀 것이 없으면 비어 있다).
fn finish(plan: &RenderPlan, settings: &ExportSettings) -> String {
    let size = (plan.output.width, plan.output.height);
    let ((out_w, out_h), out_rate) = settings.output(plan);
    // 알파를 담으면 남는 곳은 투명하다.
    let pad = if settings.keeps_alpha() { "black@0" } else { "black" };
    let mut finish = String::new();
    let (n, d) = settings.pixel_aspect.ratio();
    if n != d {
        // FilmCraft처럼 보이는 크기(가로 × 픽셀 종횡비)에 맞춘 뒤 가로를 종횡비만큼 줄여 담는다.
        let (cw, ch) = content_size(
            size,
            (out_w, out_h),
            f64::from(n) / f64::from(d),
            settings.scaling == Scaling::Fill,
            settings.format.even_size(),
        );
        finish.push_str(&match settings.scaling {
            Scaling::Fit => {
                format!(",scale={cw}:{ch}:flags=bicubic,pad={out_w}:{out_h}:(ow-iw)/2:(oh-ih)/2:{pad}")
            }
            Scaling::Fill => format!(",scale={cw}:{ch}:flags=bicubic,crop={out_w}:{out_h}"),
            Scaling::Stretch => format!(",scale={out_w}:{out_h}:flags=bicubic"),
        });
        finish.push_str(&format!(",setsar={n}/{d}"));
    } else if (out_w, out_h) != size {
        finish.push(',');
        finish.push_str(&match settings.scaling {
            Scaling::Fit => format!(
                "scale={out_w}:{out_h}:force_original_aspect_ratio=decrease:force_divisible_by=2:flags=bicubic,pad={out_w}:{out_h}:(ow-iw)/2:(oh-ih)/2:{pad}"
            ),
            Scaling::Fill => format!(
                "scale={out_w}:{out_h}:force_original_aspect_ratio=increase:flags=bicubic,crop={out_w}:{out_h}"
            ),
            Scaling::Stretch => format!("scale={out_w}:{out_h}:flags=bicubic"),
        });
        finish.push_str(",setsar=1");
    }
    if out_rate != plan.output.frame_rate {
        finish.push_str(&format!(",fps=fps={}/{}", out_rate.num(), out_rate.den()));
    }
    if matches!(settings.format, Format::H264 | Format::ProRes | Format::DnxHr) {
        // SDR 영상은 BT.709로 표시한다(FilmCraft와 같다. Apple 앱은 ProRes의 색을 이 표시에서만 읽는다).
        // FFmpeg 9는 인코더 옵션보다 프레임의 표시를 따르므로 프레임에 단다.
        finish.push_str(",setparams=color_primaries=bt709:color_trc=bt709:colorspace=bt709:range=tv");
    }
    if settings.format == Format::OpenExr {
        // OpenEXR은 장면 선형 값이다(FilmCraft와 같다): sRGB 곡선을 펴서 half float로 쓴다. 알파는 곱해 둔다.
        let linear = "'65535*if(lte(val/65535\\,0.04045)\\,val/65535/12.92\\,pow((val/65535+0.055)/1.055\\,2.4))'";
        let lut = format!("lutrgb=r={linear}:g={linear}:b={linear}");
        finish.push_str(&if settings.keeps_alpha() {
            format!(",format=rgba64le,{lut},format=gbrapf32le,premultiply=inplace=1")
        } else {
            format!(",format=rgb48le,{lut},format=gbrpf32le")
        });
    }
    finish
}

/// 픽셀 종횡비가 `par`인 `out` 크기 화면에 `seq` 크기의 시퀀스를 담을 크기(FilmCraft `pipeline.rs`의
/// `Geometry`). `fill`이면 빈 곳 없이 채우고(넘치는 곳은 자른다), 아니면 전체가 보이게 한다.
fn content_size(seq: (u32, u32), out: (u32, u32), par: f64, fill: bool, even: bool) -> (u32, u32) {
    let (sw, sh) = (f64::from(seq.0.max(1)), f64::from(seq.1.max(1)));
    let (fx, fy) = (f64::from(out.0) * par / sw, f64::from(out.1) / sh);
    let s = if fill { fx.max(fy) } else { fx.min(fy) };
    let round = |v: f64| {
        let v = (v.round() as u32).max(2);
        if even { v & !1 } else { v }
    };
    (round(sw * s / par), round(sh * s))
}

/// 영상 인코더 인자. `deep`이면 PNG·TIFF를 16비트(알파 포함)로 쓴다(프레임 내보내기).
fn video_codec(
    plan: &RenderPlan,
    settings: &ExportSettings,
    pass: Pass,
    pass_log: Option<&Path>,
    deep: bool,
) -> Vec<OsString> {
    let alpha = settings.keeps_alpha();
    let args = |list: &[&str]| list.iter().map(OsString::from).collect::<Vec<_>>();
    match settings.format {
        Format::H264 => h264(plan, settings, pass, pass_log),
        Format::ProRes => {
            let pix_fmt = match (settings.prores.is_4444(), alpha) {
                (false, _) => "yuv422p10le",
                (true, false) => "yuv444p10le",
                (true, true) => "yuva444p10le",
            };
            let mut list = vec!["-c:v", "prores_ks", "-profile:v", settings.prores.name()];
            list.extend(["-vendor", "apl0", "-pix_fmt", pix_fmt]);
            if alpha {
                list.extend(["-alpha_bits", "16"]);
            }
            args(&list)
        }
        Format::DnxHr => {
            let pix_fmt = if settings.dnxhr == DnxhrProfile::Hqx {
                "yuv422p10le"
            } else {
                "yuv422p"
            };
            args(&[
                "-c:v",
                "dnxhd",
                "-profile:v",
                settings.dnxhr.name(),
                "-pix_fmt",
                pix_fmt,
            ])
        }
        Format::Mjpeg => args(&[
            "-c:v",
            "mjpeg",
            "-q:v",
            &jpeg_q(settings.quality),
            "-pix_fmt",
            "yuvj422p",
        ]),
        Format::Jpeg => args(&[
            "-c:v",
            "mjpeg",
            "-q:v",
            &jpeg_q(settings.quality),
            "-pix_fmt",
            "yuvj444p",
        ]),
        Format::Png => args(&[
            "-c:v",
            "png",
            "-pix_fmt",
            match (deep, alpha) {
                (true, _) => "rgba64be",
                (false, true) => "rgba",
                (false, false) => "rgb24",
            },
        ]),
        Format::Tiff => args(&[
            "-c:v",
            "tiff",
            "-pix_fmt",
            match (deep, alpha) {
                (true, _) => "rgba64le",
                (false, true) => "rgba",
                (false, false) => "rgb24",
            },
            "-compression_algo",
            "raw",
        ]),
        Format::Bmp => args(&["-c:v", "bmp", "-pix_fmt", "bgr24"]),
        Format::Targa => args(&[
            "-c:v",
            "targa",
            "-pix_fmt",
            if alpha { "bgra" } else { "bgr24" },
            "-rle",
            "0",
        ]),
        Format::Dpx => args(&["-c:v", "dpx", "-pix_fmt", "gbrp10le"]),
        Format::OpenExr => args(&[
            "-c:v",
            "exr",
            "-format",
            "half",
            "-compression",
            settings.exr_compression.name(),
        ]),
        Format::Gif => args(&["-c:v", "gif"]),
        Format::Wav | Format::Aiff | Format::Aac | Format::Mp3 | Format::Flac => Vec::new(),
    }
}

/// FFmpeg의 JPEG 양자화 값(2 고화질 ~ 31 저화질). 품질 100 → 2, 90 → 5, 1 → 31.
fn jpeg_q(quality: u8) -> String {
    let quality = i32::from(quality.clamp(1, 100));
    (2 + ((100 - quality) * 29 + 49) / 99).to_string()
}

/// H.264 인자: 하드웨어 인코더를 쓰면 [`h264_hardware`], 아니면 libx264.
fn h264(plan: &RenderPlan, settings: &ExportSettings, pass: Pass, pass_log: Option<&Path>) -> Vec<OsString> {
    if let Some(encoder) = HARDWARE_H264.filter(|_| settings.uses_hardware()) {
        return h264_hardware(encoder, plan, settings);
    }
    let text = |s: String| OsString::from(s);
    let mut args: Vec<OsString> = ["-c:v", "libx264", "-preset"].map(OsString::from).to_vec();
    args.push(text(settings.preset.clone()));
    let (profile, pix_fmt) = match settings.profile {
        Profile::Baseline => ("baseline", "yuv420p"),
        Profile::Main => ("main", "yuv420p"),
        Profile::High => ("high", "yuv420p"),
        Profile::High10 => ("high10", "yuv420p10le"),
    };
    args.extend(["-profile:v", profile, "-pix_fmt", pix_fmt].map(OsString::from));
    if let Some(level) = &settings.level {
        args.extend(["-level:v".into(), text(level.clone())]);
    }
    args.extend(["-g".into(), text(keyframe_distance(plan, settings).to_string())]);
    match (settings.bitrate, settings.video_bps(plan)) {
        (BitrateMode::Crf, _) | (_, None) => args.extend(["-crf".into(), text(settings.crf.to_string())]),
        (BitrateMode::Cbr, Some(bps)) => {
            let bps = format!("{}", bps.round() as u64);
            args.extend([
                "-b:v".into(),
                text(bps.clone()),
                "-minrate".into(),
                text(bps.clone()),
                "-maxrate".into(),
                text(bps.clone()),
                "-bufsize".into(),
                text(bps),
                "-x264-params".into(),
                "nal-hrd=cbr".into(),
            ]);
        }
        (BitrateMode::Vbr1 | BitrateMode::Vbr2, Some(bps)) => {
            let max = max_bps(settings, bps);
            args.extend([
                "-b:v".into(),
                text(format!("{}", bps.round() as u64)),
                "-maxrate".into(),
                text(format!("{}", max.round() as u64)),
                "-bufsize".into(),
                text(format!("{}", (2.0 * max).round() as u64)),
            ]);
        }
    }
    if let (BitrateMode::Vbr2, Some(log)) = (settings.bitrate, pass_log) {
        let n = if pass == Pass::First { "1" } else { "2" };
        args.extend([
            "-pass".into(),
            n.into(),
            "-passlogfile".into(),
            log.as_os_str().to_owned(),
        ]);
    }
    args
}

/// 하드웨어 H.264 인자. 프로필·레벨·키프레임 간격·비트 전송률은 x264와 같은 값을 쓴다
/// ([`ExportSettings::hardware_declined`]가 없는 설정만 온다).
fn h264_hardware(encoder: &str, plan: &RenderPlan, settings: &ExportSettings) -> Vec<OsString> {
    let text = |s: String| OsString::from(s);
    let profile = match settings.profile {
        Profile::Baseline => "baseline",
        Profile::Main => "main",
        Profile::High | Profile::High10 => "high",
    };
    let mut args: Vec<OsString> = ["-c:v", encoder, "-profile:v", profile, "-pix_fmt", "yuv420p"]
        .map(OsString::from)
        .to_vec();
    if let Some(level) = &settings.level {
        args.extend(["-level:v".into(), text(level.clone())]);
    }
    args.extend(["-g".into(), text(keyframe_distance(plan, settings).to_string())]);
    // 비트 전송률 방식은 CBR과 VBR 1패스만 온다. CBR은 macOS 13부터 된다(그 전에는 x264로 다시 한다).
    if let Some(bps) = settings.video_bps(plan) {
        args.extend(["-b:v".into(), text(format!("{}", bps.round() as u64))]);
        if settings.bitrate == BitrateMode::Cbr {
            args.extend(["-constant_bit_rate", "1"].map(OsString::from));
        } else {
            args.extend([
                "-maxrate".into(),
                text(format!("{}", max_bps(settings, bps).round() as u64)),
            ]);
        }
    }
    args
}

/// H.264 키프레임 간격(프레임): 올 인트라면 1, 정하지 않으면 2초마다(x264의 기본은 250프레임).
fn keyframe_distance(plan: &RenderPlan, settings: &ExportSettings) -> u32 {
    let (_, out_rate) = settings.output(plan);
    if settings.all_intra {
        1
    } else {
        settings
            .keyframe_distance
            .unwrap_or_else(|| (2.0 * out_rate.as_f64()).round() as u32)
            .max(1)
    }
}

/// VBR의 최대 비트 전송률(bps): 정하지 않으면 목표의 1.5배다(적응형도).
fn max_bps(settings: &ExportSettings, bps: f64) -> f64 {
    settings.max_mbps.map_or(bps * 1.5, |m| m * 1e6).max(bps)
}

/// 소리 인코더 인자.
fn audio_codec(plan: &RenderPlan, settings: &ExportSettings) -> Vec<OsString> {
    let mut args: Vec<OsString> = Vec::new();
    let size = settings.sample_size();
    match settings.audio_codec() {
        AudioCodec::Aac => args.extend([
            "-c:a".into(),
            "aac".into(),
            "-b:a".into(),
            format!("{}k", settings.audio_bitrate_kbps).into(),
        ]),
        // LAME은 -b:a만 주면 고정 비트 전송률로 쓴다.
        AudioCodec::Mp3 => args.extend([
            "-c:a".into(),
            "libmp3lame".into(),
            "-b:a".into(),
            format!("{}k", settings.audio_bitrate_kbps).into(),
        ]),
        AudioCodec::Pcm => {
            let kind = match size {
                SampleSize::Int16 => "s16",
                SampleSize::Int24 => "s24",
                SampleSize::Int32 => "s32",
                SampleSize::Float32 => "f32",
            };
            // AIFF는 빅 엔디언, WAV·QuickTime은 리틀 엔디언이다.
            let endian = if settings.format == Format::Aiff { "be" } else { "le" };
            args.extend(["-c:a".into(), format!("pcm_{kind}{endian}").into()]);
        }
        AudioCodec::Flac => {
            args.extend(["-c:a", "flac"].map(OsString::from));
            let samples: &[&str] = match size {
                SampleSize::Int16 => &["-sample_fmt", "s16"],
                _ => &["-sample_fmt", "s32", "-bits_per_raw_sample", "24"],
            };
            args.extend(samples.iter().map(OsString::from));
            args.extend([
                "-compression_level".into(),
                settings.flac_level.min(8).to_string().into(),
            ]);
        }
    }
    args.extend([
        "-ar".into(),
        settings.audio_rate(plan).to_string().into(),
        "-ac".into(),
        settings.channel_count().to_string().into(),
    ]);
    args
}

/// 메타데이터 인자(빈 칸은 쓰지 않는다).
fn metadata(m: &Metadata) -> Vec<OsString> {
    [
        ("title", &m.title),
        ("artist", &m.creator),
        ("copyright", &m.copyright),
        ("description", &m.description),
        ("comment", &m.comment),
    ]
    .into_iter()
    .filter(|(_, value)| !value.trim().is_empty())
    .flat_map(|(key, value)| ["-metadata".into(), OsString::from(format!("{key}={}", value.trim()))])
    .collect()
}

/// 담는 형식의 옵션과 FFmpeg 멀티플렉서 이름.
fn container(settings: &ExportSettings) -> (Vec<&'static str>, &'static str) {
    match settings.format {
        format if format.is_image_sequence() => (vec!["-start_number", "0"], "image2"),
        Format::Gif => (vec!["-loop", "0"], "gif"),
        // 4GiB를 넘으면 RF64로 쓴다(FilmCraft와 같다).
        Format::Wav => (vec!["-rf64", "auto"], "wav"),
        Format::Aiff => (Vec::new(), "aiff"),
        Format::Aac if settings.adts => (Vec::new(), "adts"),
        Format::Aac => (Vec::new(), "ipod"),
        Format::Mp3 => (Vec::new(), "mp3"),
        Format::Flac => (Vec::new(), "flac"),
        // QuickTime은 이 옵션 없이는 설명(description)을 버린다.
        _ if settings.quicktime() && !settings.metadata.description.trim().is_empty() => {
            (vec!["-movflags", "+faststart+use_metadata_tags"], "mov")
        }
        _ if settings.quicktime() => (vec!["-movflags", "+faststart"], "mov"),
        _ => (vec!["-movflags", "+faststart"], "mp4"),
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use katarina_core::{
        AudioStreamInfo, ClipId, EditCommand, FrameRate, MediaInfo, Project, SeqFrame, VideoStreamInfo,
    };

    fn info(frames: i64, audio: bool) -> MediaInfo {
        MediaInfo {
            path: PathBuf::from("/영상 모음/내 영상 01.mp4"),
            frame_rate: FrameRate::new(30, 1).unwrap(),
            frame_count: frames,
            kind: katarina_core::MediaKind::Movie,
            video: Some(VideoStreamInfo {
                hdr: None,
                interlaced: false,
                pixel_aspect: None,
                index: 0,
                codec: "h264".into(),
                width: 1920,
                height: 1080,
                pix_fmt: "yuv420p".into(),
                color_space: None,
            }),
            audio: audio.then(|| AudioStreamInfo {
                index: 1,
                codec: "aac".into(),
                sample_rate: 48_000,
                channels: 2,
            }),
            notices: Vec::new(),
            timecode: None,
            synthetic: None,
            identity: None,
            image_sequence: None,
        }
    }

    /// `cuts`에서 나눈 뒤 `delete`번째 클립들을 지운 계획.
    fn plan(info: MediaInfo, cuts: &[i64], delete: &[usize]) -> RenderPlan {
        let mut project = Project::new();
        project.load_media(info);
        for cut in cuts {
            project.apply(EditCommand::AddEdit { at: SeqFrame(*cut) }).unwrap();
        }
        let ids: Vec<ClipId> = project.sequence().unwrap().video_tracks()[0]
            .clips()
            .iter()
            .map(|c| c.id)
            .collect();
        for index in delete {
            project
                .apply(EditCommand::RippleDelete {
                    clips: vec![ids[*index]],
                })
                .unwrap();
        }
        project.render_plan().unwrap()
    }

    fn strings(args: &[OsString]) -> Vec<String> {
        args.iter().map(|a| a.to_str().unwrap().to_string()).collect()
    }

    fn value_after<'a>(args: &'a [String], flag: &str) -> &'a str {
        &args[args
            .iter()
            .position(|a| a == flag)
            .unwrap_or_else(|| panic!("{flag} is present"))
            + 1]
    }

    #[test]
    fn spec_example_becomes_one_input_with_two_cuts() {
        // 12초 영상을 4초·8초에서 나누고 가운데를 지운다.
        let plan = plan(info(360, true), &[120, 240], &[1]);
        let args = strings(&build_args(
            &plan,
            &ExportSettings::default(),
            Path::new("/출력 폴더/결과 영상.mp4"),
        ));

        assert_eq!(
            args[..7],
            [
                "-hide_banner",
                "-loglevel",
                "error",
                "-nostdin",
                "-copyts",
                "-start_at_zero",
                "-y"
            ]
        );
        // 간격이 4초라 영상과 소리가 입력을 하나씩 연다. 경로는 공백·한글이 있어도 인자 하나로 그대로 간다.
        assert_eq!(args.iter().filter(|a| *a == "-i").count(), 2);
        assert_eq!(
            args[7..15],
            [
                "-protocol_whitelist",
                "file",
                "-i",
                "/영상 모음/내 영상 01.mp4",
                "-protocol_whitelist",
                "file",
                "-i",
                "/영상 모음/내 영상 01.mp4"
            ]
        );
        assert_eq!(
            value_after(&args, "-filter_complex").split(';').collect::<Vec<_>>(),
            [
                "[0:0]scale=1920:1080:force_original_aspect_ratio=decrease:force_divisible_by=2:flags=bicubic:in_color_matrix=bt709,pad=1920:1080:(ow-iw)/2:(oh-ih)/2:black,setsar=1,\
                 fps=fps=30/1:start_time=0.000000000:round=near,tpad=stop=-1:stop_mode=clone,split=2[v0v0][v0v1]",
                "[v0v0]trim=start_pts=0:end_pts=120,setpts=PTS-STARTPTS[v0vt0]",
                "[v0v1]trim=start_pts=240:end_pts=360,setpts=PTS-STARTPTS[v0vt1]",
                "[v0vt0][v0vt1]concat=n=2:v=1:a=0,settb=expr=1/30,setpts=N,\
                 setparams=color_primaries=bt709:color_trc=bt709:colorspace=bt709:range=tv[v]",
                "[1:1]aresample=48000:async=1:first_pts=0,apad,asplit=2[a0x0a0][a0x0a1]",
                "[a0x0a0]atrim=start_pts=0:end_pts=192000,asetpts=PTS-STARTPTS,aformat=sample_fmts=fltp:channel_layouts=stereo[a0x0at0]",
                "[a0x0a1]atrim=start_pts=384000:end_pts=576000,asetpts=PTS-STARTPTS,aformat=sample_fmts=fltp:channel_layouts=stereo[a0x0at1]",
                "[a0x0at0][a0x0at1]concat=n=2:v=0:a=1,anull[a0]",
                "[a0]aformat=sample_rates=48000,asettb=expr=1/48000,asetpts=N[a]",
            ]
        );
        let tail = &args[args.iter().position(|a| a == "-map").unwrap()..];
        // 키프레임은 2초(60프레임)마다, 적응형도 최대 비트 전송률을 목표의 1.5배로 둔다(FilmCraft와 같다).
        assert_eq!(
            tail,
            [
                "-map",
                "[v]",
                "-map",
                "[a]",
                "-c:v",
                "libx264",
                "-preset",
                "medium",
                "-profile:v",
                "high",
                "-pix_fmt",
                "yuv420p",
                "-g",
                "60",
                "-b:v",
                "12441600",
                "-maxrate",
                "18662400",
                "-bufsize",
                "37324800",
                "-r",
                "30/1",
                "-fps_mode",
                "cfr",
                "-c:a",
                "aac",
                "-b:a",
                "320k",
                "-ar",
                "48000",
                "-ac",
                "2",
                "-map_metadata",
                "-1",
                "-map_chapters",
                "-1",
                "-movflags",
                "+faststart",
                "-progress",
                "pipe:1",
                "-nostats",
                "-f",
                "mp4",
                "/출력 폴더/결과 영상.mp4",
            ]
        );
    }

    #[test]
    fn video_only_source_has_no_audio_options() {
        let plan = plan(info(90, false), &[], &[]);
        let args = strings(&build_args(&plan, &ExportSettings::default(), Path::new("/out.mp4")));
        assert_eq!(
            value_after(&args, "-filter_complex"),
            "[0:0]scale=1920:1080:force_original_aspect_ratio=decrease:force_divisible_by=2:flags=bicubic:in_color_matrix=bt709,pad=1920:1080:(ow-iw)/2:(oh-ih)/2:black,setsar=1,\
             fps=fps=30/1:start_time=0.000000000:round=near,tpad=stop=-1:stop_mode=clone,\
             trim=start_pts=0:end_pts=90,setpts=PTS-STARTPTS[v0vt0];[v0vt0]settb=expr=1/30,setpts=N,\
             setparams=color_primaries=bt709:color_trc=bt709:colorspace=bt709:range=tv[v]"
        );
        assert_eq!(args.iter().filter(|a| *a == "-i").count(), 1);
        assert!(!args.iter().any(|a| a == "[a]" || a == "-c:a" || a == "-b:a"));
    }

    #[test]
    fn distant_cuts_open_another_input_and_seek() {
        // 20초 길이에서 0.5~18초를 지운다. 간격 17.5초 > 10초라 두 번째 구간은 새 입력으로 탐색한다.
        let plan = plan(info(600, true), &[15, 540], &[1]);
        let args = strings(&build_args(&plan, &ExportSettings::default(), Path::new("/out.mp4")));
        // 영상 입력 둘, 소리 입력 둘.
        assert_eq!(args.iter().filter(|a| *a == "-i").count(), 4);
        // 둘째 영상 입력은 프레임 540의 1/4프레임 앞에서, 둘째 소리 입력은 오디오
        // 프리롤(4프레임)만큼 더 앞에서 시작한다.
        let seeks: Vec<&str> = args
            .iter()
            .enumerate()
            .filter(|(_, a)| *a == "-ss")
            .map(|(i, _)| args[i + 1].as_str())
            .collect();
        assert_eq!(seeks, ["17.991666", "17.858333"]);
        let graph = value_after(&args, "-filter_complex");
        assert!(
            graph.contains("setsar=1,fps=fps=30/1:start_time=18.000000000:round=near"),
            "{graph}"
        );
        assert!(graph.contains("trim=start_pts=540:end_pts=600"), "{graph}");
        assert!(
            graph.contains("[3:1]aresample=48000:async=1:first_pts=864000,apad,atrim=start_pts=864000:end_pts=960000"),
            "{graph}"
        );
        assert!(graph.contains("[v0vt0][v1vt0]concat=n=2:v=1:a=0"), "{graph}");
        assert!(graph.contains("[a0x0at0][a0x1at0]concat=n=2:v=0:a=1"), "{graph}");
    }

    #[test]
    fn inputs_are_capped() {
        // 20개 구간이 각각 12초씩 떨어져 있어도 입력은 영상·소리 각각 8개를 넘지 않는다.
        let frames = 20 * 390;
        let cuts: Vec<i64> = (0..20)
            .flat_map(|k| [k * 390 + 30, (k + 1) * 390])
            .filter(|c| *c < frames)
            .collect();
        let delete: Vec<usize> = (0..20).map(|k| 2 * k + 1).collect();
        let plan = plan(info(frames, true), &cuts, &delete);
        assert_eq!(plan.segments.len(), 20);
        let args = strings(&build_args(&plan, &ExportSettings::default(), Path::new("/out.mp4")));
        assert_eq!(args.iter().filter(|a| *a == "-i").count(), 16);
        // 그래도 모든 구간이 순서대로 들어간다.
        let graph = value_after(&args, "-filter_complex");
        assert_eq!(graph.matches("trim=start_pts=").count(), 40);
        assert!(graph.contains("concat=n=20:v=1:a=0"), "{graph}");
    }

    #[test]
    fn settings_are_applied() {
        let plan = plan(info(90, true), &[], &[]);
        // FilmCraft 기본값: High, VBR 1패스, 픽셀당 0.2비트(1920×1080×30 → 12.4Mbps), AAC 320k 48kHz 스테레오.
        let args = strings(&build_args(&plan, &ExportSettings::default(), Path::new("/out.mp4")));
        assert_eq!(value_after(&args, "-profile:v"), "high");
        assert_eq!(value_after(&args, "-b:v"), "12441600");
        assert_eq!(value_after(&args, "-maxrate"), "18662400");
        assert!(!args.iter().any(|a| a == "-crf"));
        assert_eq!(
            (
                value_after(&args, "-b:a"),
                value_after(&args, "-ar"),
                value_after(&args, "-ac")
            ),
            ("320k", "48000", "2")
        );

        // CRF, 정한 크기·프레임 레이트, 모노, 키프레임 간격, 레벨.
        let settings = ExportSettings {
            bitrate: BitrateMode::Crf,
            crf: 20,
            preset: "veryfast".into(),
            frame_size: Some((640, 480)),
            frame_rate: Some(FrameRate::new(25, 1).unwrap()),
            scaling: Scaling::Fill,
            keyframe_distance: Some(48),
            level: Some("4.1".into()),
            profile: Profile::Main,
            channels: 1,
            audio_bitrate_kbps: 128,
            ..ExportSettings::default()
        };
        let args = strings(&build_args(&plan, &settings, Path::new("/out.mp4")));
        assert_eq!(
            (
                value_after(&args, "-crf"),
                value_after(&args, "-preset"),
                value_after(&args, "-b:a"),
                value_after(&args, "-ac"),
                value_after(&args, "-g"),
                value_after(&args, "-level:v"),
                value_after(&args, "-profile:v"),
                value_after(&args, "-r"),
            ),
            ("20", "veryfast", "128k", "1", "48", "4.1", "main", "25/1")
        );
        let graph = value_after(&args, "-filter_complex");
        assert!(
            graph.contains("crop=640:480") && graph.contains("fps=fps=25/1"),
            "{graph}"
        );
        assert_eq!(settings.estimated_bytes(&plan), None, "CRF has no target size");

        // CBR은 목표로 최소·최대를 고정하고, 목표를 정한 VBR은 최대를 1.5배로 둔다.
        let cbr = ExportSettings {
            bitrate: BitrateMode::Cbr,
            target_mbps: Some(8.0),
            ..ExportSettings::default()
        };
        let args = strings(&build_args(&plan, &cbr, Path::new("/out.mp4")));
        assert_eq!(
            (value_after(&args, "-minrate"), value_after(&args, "-maxrate")),
            ("8000000", "8000000")
        );
        let vbr = ExportSettings {
            target_mbps: Some(8.0),
            ..ExportSettings::default()
        };
        let args = strings(&build_args(&plan, &vbr, Path::new("/out.mp4")));
        assert_eq!(value_after(&args, "-maxrate"), "12000000");
        // 3초, 8Mbps + 320kbps → 약 3.1MB.
        assert_eq!(vbr.estimated_bytes(&plan), Some(3_120_000));

        // 소리를 내보내지 않으면 소리 입력도 열지 않는다.
        let silent = ExportSettings {
            export_audio: false,
            ..ExportSettings::default()
        };
        let args = strings(&build_args(&plan, &silent, Path::new("/out.mp4")));
        assert!(!args.iter().any(|a| a == "-c:a"));
        assert_eq!(args.iter().filter(|a| *a == "-i").count(), 1);

        // 두 번 인코딩: 첫 번째는 분석 기록만 남기고 소리 없이 버린다.
        let two = ExportSettings {
            bitrate: BitrateMode::Vbr2,
            ..ExportSettings::default()
        };
        let log = Path::new("/tmp/x.partial-pass");
        let first = strings(&build_pass_args(
            &plan,
            &two,
            Path::new("/out.mp4"),
            Pass::First,
            Some(log),
        ));
        assert_eq!(value_after(&first, "-pass"), "1");
        assert_eq!(value_after(&first, "-f"), "null");
        assert!(!first.iter().any(|a| a == "-c:a"));
        let second = strings(&build_pass_args(
            &plan,
            &two,
            Path::new("/out.mp4"),
            Pass::Second,
            Some(log),
        ));
        assert_eq!(value_after(&second, "-pass"), "2");
        assert_eq!(value_after(&second, "-passlogfile"), "/tmp/x.partial-pass");
        assert_eq!(value_after(&second, "-c:a"), "aac");

        // 목표는 100kbps 아래로 내려가지 않는다.
        let tiny = ExportSettings {
            target_mbps: Some(0.01),
            ..ExportSettings::default()
        };
        assert_eq!(
            value_after(&strings(&build_args(&plan, &tiny, Path::new("/o"))), "-b:v"),
            "100000"
        );
    }

    /// `settings`로 만든 인자(1초 30fps 1920×1080, 소리 있음).
    fn args_for(settings: &ExportSettings) -> Vec<String> {
        strings(&build_args(
            &plan(info(30, true), &[], &[]),
            settings,
            Path::new("/out/x"),
        ))
    }

    /// `flag` 바로 뒤 값들(나온 순서).
    fn values_after(args: &[String], flag: &str) -> Vec<String> {
        args.iter()
            .enumerate()
            .filter(|(_, a)| *a == flag)
            .map(|(i, _)| args[i + 1].clone())
            .collect()
    }

    #[test]
    fn h264_high_10_all_intra_and_quicktime() {
        let settings = ExportSettings {
            profile: Profile::High10,
            all_intra: true,
            keyframe_distance: Some(48),
            mux: Mux::QuickTime,
            audio_codec: AudioCodec::Pcm,
            sample_size: SampleSize::Int24,
            ..ExportSettings::default()
        };
        let args = args_for(&settings);
        // 올 인트라는 키프레임 간격 대신 모든 프레임을 키프레임으로 한다.
        assert_eq!(
            (
                value_after(&args, "-profile:v"),
                value_after(&args, "-pix_fmt"),
                value_after(&args, "-g"),
                value_after(&args, "-c:a"),
                value_after(&args, "-f"),
            ),
            ("high10", "yuv420p10le", "1", "pcm_s24le", "mov")
        );
        assert_eq!(settings.extension(), "mov");
        // MP4는 PCM을 담지 못하므로 AAC로 쓰고, FLAC은 24비트로 담는다.
        let mp4 = ExportSettings {
            audio_codec: AudioCodec::Pcm,
            ..ExportSettings::default()
        };
        assert_eq!(value_after(&args_for(&mp4), "-c:a"), "aac");
        assert!(mp4.audio_codec_unavailable(AudioCodec::Pcm).is_some());
        let flac = ExportSettings {
            audio_codec: AudioCodec::Flac,
            sample_size: SampleSize::Float32,
            flac_level: 8,
            ..ExportSettings::default()
        };
        let args = args_for(&flac);
        assert_eq!(
            (
                value_after(&args, "-c:a"),
                value_after(&args, "-sample_fmt"),
                value_after(&args, "-bits_per_raw_sample"),
                value_after(&args, "-compression_level"),
                value_after(&args, "-f"),
            ),
            ("flac", "s32", "24", "8", "mp4")
        );
        // QuickTime에는 FLAC을 담지 못한다(FFmpeg): 형식의 기본(AAC)으로 쓴다.
        let mov_flac = ExportSettings {
            mux: Mux::QuickTime,
            ..flac
        };
        assert_eq!(mov_flac.audio_codec(), AudioCodec::Aac);
    }

    #[test]
    fn hardware_h264_takes_one_pass_8_bit_settings() {
        let hardware = ExportSettings {
            hardware: true,
            level: Some("4.1".into()),
            ..ExportSettings::default()
        };
        assert_eq!(hardware.hardware_declined(), None);
        let args = args_for(&hardware);
        if cfg!(target_os = "macos") {
            // x264와 같은 프로필·레벨·키프레임 간격(2초)·비트 전송률(픽셀당 0.2비트, 최대 1.5배).
            assert_eq!(
                ["-c:v", "-profile:v", "-pix_fmt", "-level:v", "-g", "-b:v", "-maxrate"]
                    .map(|flag| value_after(&args, flag)),
                [
                    "h264_videotoolbox",
                    "high",
                    "yuv420p",
                    "4.1",
                    "60",
                    "12441600",
                    "18662400"
                ]
            );
            assert!(!args.iter().any(|a| a == "-preset" || a == "-bufsize"), "{args:?}");
            let cbr = args_for(&ExportSettings {
                bitrate: BitrateMode::Cbr,
                ..hardware.clone()
            });
            assert_eq!(
                (value_after(&cbr, "-b:v"), value_after(&cbr, "-constant_bit_rate")),
                ("12441600", "1")
            );
        } else {
            assert_eq!(value_after(&args, "-c:v"), "libx264");
        }
        // 하드웨어 인코더가 받지 않는 설정은 x264로 인코딩한다.
        for declined in [
            ExportSettings {
                profile: Profile::High10,
                ..hardware.clone()
            },
            ExportSettings {
                all_intra: true,
                ..hardware.clone()
            },
            ExportSettings {
                bitrate: BitrateMode::Vbr2,
                ..hardware.clone()
            },
            ExportSettings {
                bitrate: BitrateMode::Crf,
                ..hardware.clone()
            },
            ExportSettings {
                level: Some("6.1".into()),
                ..hardware.clone()
            },
        ] {
            assert!(declined.hardware_declined().is_some() && !declined.uses_hardware());
            assert_eq!(value_after(&args_for(&declined), "-c:v"), "libx264");
        }
        // 형식을 바꿔도 하드웨어 인코딩은 그대로다.
        let mut switched = hardware;
        switched.switch_format(Format::ProRes);
        switched.switch_format(Format::H264);
        assert!(switched.hardware);
        assert_eq!(switched.uses_hardware(), cfg!(target_os = "macos"));
    }

    #[test]
    fn pixel_aspect_squeezes_the_picture_and_marks_the_pixels() {
        // 1920×1080 시퀀스를 1440×1080 HD 아나모픽(4:3)으로: 보이는 폭 1920에 맞춰 가로를 1440으로 줄인다.
        let anamorphic = ExportSettings {
            frame_size: Some((1440, 1080)),
            pixel_aspect: PixelAspect::HdAnamorphic,
            ..ExportSettings::default()
        };
        let graph = value_after(&args_for(&anamorphic), "-filter_complex").to_string();
        assert!(
            graph.contains(",scale=1440:1080:flags=bicubic,pad=1440:1080:(ow-iw)/2:(oh-ih)/2:black,setsar=4/3,"),
            "{graph}"
        );
        // 소스 크기 그대로 D1 NTSC(10:11)면 보이는 폭이 좁아져 위아래가 남는다.
        assert_eq!(
            content_size((1920, 1080), (1920, 1080), 10.0 / 11.0, false, true),
            (1920, 982)
        );
        assert_eq!(
            content_size((1920, 1080), (1920, 1080), 10.0 / 11.0, true, true),
            (2112, 1080)
        );
    }

    #[test]
    fn prores_and_dnxhr_go_into_quicktime_with_pcm() {
        let mut settings = ExportSettings::default();
        settings.switch_format(Format::ProRes);
        let args = args_for(&settings);
        assert_eq!(
            args[args.iter().position(|a| a == "-c:v").unwrap()..][..10],
            [
                "-c:v",
                "prores_ks",
                "-profile:v",
                "hq",
                "-vendor",
                "apl0",
                "-pix_fmt",
                "yuv422p10le",
                "-r",
                "30/1"
            ]
        );
        assert_eq!(
            (value_after(&args, "-c:a"), value_after(&args, "-f")),
            ("pcm_s16le", "mov")
        );
        assert!(
            value_after(&args, "-filter_complex")
                .contains("setparams=color_primaries=bt709:color_trc=bt709:colorspace=bt709:range=tv[v]")
        );
        // 알파는 4444에서만 담는다.
        settings.alpha = true;
        assert!(!settings.keeps_alpha());
        settings.prores = ProResProfile::P4444;
        let args = args_for(&settings);
        assert_eq!(
            (value_after(&args, "-pix_fmt"), value_after(&args, "-alpha_bits")),
            ("yuva444p10le", "16")
        );
        settings.prores = ProResProfile::P4444Xq;
        settings.alpha = false;
        let args = args_for(&settings);
        assert_eq!(
            (value_after(&args, "-profile:v"), value_after(&args, "-pix_fmt")),
            ("4444xq", "yuv444p10le")
        );

        settings.switch_format(Format::DnxHr);
        let args = args_for(&settings);
        assert_eq!(
            (
                value_after(&args, "-c:v"),
                value_after(&args, "-profile:v"),
                value_after(&args, "-pix_fmt")
            ),
            ("dnxhd", "dnxhr_hq", "yuv422p")
        );
        settings.dnxhr = DnxhrProfile::Hqx;
        assert_eq!(value_after(&args_for(&settings), "-pix_fmt"), "yuv422p10le");
        // 5.1: 스테레오로 섞은 소리를 앞 왼쪽·오른쪽에 둔다.
        settings.channels = 6;
        let args = args_for(&settings);
        assert!(value_after(&args, "-filter_complex").contains("asetpts=N,pan=5.1|FL=c0|FR=c1[a]"));
        assert_eq!(value_after(&args, "-ac"), "6");
    }

    #[test]
    fn motion_jpeg_and_stills() {
        assert_eq!([100, 90, 50, 1].map(jpeg_q), ["2", "5", "17", "31"].map(String::from));
        let mut settings = ExportSettings::for_format(Format::Mjpeg);
        let args = args_for(&settings);
        assert_eq!(
            (
                value_after(&args, "-c:v"),
                value_after(&args, "-q:v"),
                value_after(&args, "-pix_fmt"),
                value_after(&args, "-c:a"),
                value_after(&args, "-f"),
            ),
            ("mjpeg", "5", "yuvj422p", "pcm_s16le", "mov")
        );
        // 그림 시퀀스: 소리 없이 번호 붙인 그림, 0번부터.
        for (format, codec, pix_fmt) in [
            (Format::Png, "png", "rgb24"),
            (Format::Tiff, "tiff", "rgb24"),
            (Format::Bmp, "bmp", "bgr24"),
            (Format::Jpeg, "mjpeg", "yuvj444p"),
            (Format::Targa, "targa", "bgr24"),
            (Format::Dpx, "dpx", "gbrp10le"),
        ] {
            settings.switch_format(format);
            let args = args_for(&settings);
            assert_eq!(
                (
                    value_after(&args, "-c:v"),
                    value_after(&args, "-pix_fmt"),
                    value_after(&args, "-start_number"),
                    value_after(&args, "-f"),
                ),
                (codec, pix_fmt, "0", "image2"),
                "{format:?}"
            );
            assert!(!args.iter().any(|a| a == "-c:a" || a == "[a]"), "{format:?}");
            assert_eq!(args.iter().filter(|a| *a == "-i").count(), 1, "{format:?}");
        }
        assert_eq!(value_after(&args_for(&settings), "-pix_fmt"), "gbrp10le");
        // 알파를 담을 수 있는 그림은 투명도까지 쓴다.
        for (format, pix_fmt) in [(Format::Png, "rgba"), (Format::Tiff, "rgba"), (Format::Targa, "bgra")] {
            settings.switch_format(format);
            settings.alpha = true;
            assert_eq!(value_after(&args_for(&settings), "-pix_fmt"), pix_fmt);
        }
        // 크기를 바꾸면 남는 곳도 투명하다.
        settings.frame_size = Some((641, 361));
        let graph = value_after(&args_for(&settings), "-filter_complex").to_string();
        assert!(graph.contains("pad=641:361:(ow-iw)/2:(oh-ih)/2:black@0"), "{graph}");
        // OpenEXR은 선형 half float.
        settings.switch_format(Format::OpenExr);
        settings.exr_compression = ExrCompression::Zip16;
        let args = args_for(&settings);
        assert_eq!(
            (value_after(&args, "-format"), value_after(&args, "-compression")),
            ("half", "zip16")
        );
        let graph = value_after(&args, "-filter_complex");
        assert!(
            graph.contains(",format=rgb48le,lutrgb=r='65535*if(lte(val/65535\\,0.04045)")
                && graph.ends_with(",format=gbrpf32le[v]"),
            "{graph}"
        );
        settings.alpha = true;
        let graph = value_after(&args_for(&settings), "-filter_complex").to_string();
        assert!(
            graph.ends_with(",format=gbrapf32le,premultiply=inplace=1[v]"),
            "{graph}"
        );
    }

    #[test]
    fn a_still_is_one_full_size_picture_without_sound() {
        use crate::still::StillFormat;
        // 4초 자리의 한 프레임.
        let plan = plan(info(300, true), &[], &[]).slice(SeqFrame(120), SeqFrame(121));
        for (format, sixteen_bit, codec, pix_fmt) in [
            (StillFormat::Png, false, "png", "rgba"),
            (StillFormat::Png, true, "png", "rgba64be"),
            (StillFormat::Tiff, false, "tiff", "rgb24"),
            (StillFormat::Tiff, true, "tiff", "rgba64le"),
            (StillFormat::Bmp, true, "bmp", "bgr24"),
            (StillFormat::Jpeg, false, "mjpeg", "yuvj444p"),
        ] {
            let still = Still { format, sixteen_bit };
            let args = strings(&build_still_args(&plan, still, None, Path::new("/out/그림.png")));
            assert_eq!(
                (
                    value_after(&args, "-c:v"),
                    value_after(&args, "-pix_fmt"),
                    value_after(&args, "-frames:v"),
                    value_after(&args, "-update"),
                    value_after(&args, "-f"),
                    args.last().unwrap().as_str(),
                ),
                (codec, pix_fmt, "1", "1", "image2", "/out/그림.png"),
                "{still:?}"
            );
            assert!(!args.iter().any(|a| a == "-c:a" || a == "-start_number"), "{still:?}");
        }
        // JPEG 품질 95.
        let jpeg = Still {
            format: StillFormat::Jpeg,
            sixteen_bit: false,
        };
        let args = strings(&build_still_args(&plan, jpeg, None, Path::new("/out/x.jpg")));
        assert_eq!(value_after(&args, "-q:v"), "3");
    }

    #[test]
    fn gif_makes_a_palette_per_frame() {
        let mut settings = ExportSettings::for_format(Format::Gif);
        settings.frame_size = Some((641, 361));
        let args = args_for(&settings);
        assert_eq!(
            settings.output(&plan(info(30, true), &[], &[])).0,
            (641, 361),
            "GIF keeps odd sizes"
        );
        let graph = value_after(&args, "-filter_complex");
        assert!(
            graph.ends_with(
                ";[vg]split[vg0][vg1];[vg0]palettegen=stats_mode=single:reserve_transparent=0[vgp];\
                 [vg1][vgp]paletteuse=new=1:dither=sierra2_4a[v]"
            ),
            "{graph}"
        );
        assert_eq!((value_after(&args, "-loop"), value_after(&args, "-f")), ("0", "gif"));
        assert!(!args.iter().any(|a| a == "[a]"));
        settings.alpha = true;
        let graph = value_after(&args_for(&settings), "-filter_complex").to_string();
        assert!(
            graph.contains("reserve_transparent=1") && graph.ends_with("alpha_threshold=128[v]"),
            "{graph}"
        );
    }

    #[test]
    fn audio_only_formats_have_no_video() {
        let mut settings = ExportSettings::default();
        for (format, codec, muxer) in [
            (Format::Wav, "pcm_s16le", "wav"),
            (Format::Aiff, "pcm_s16be", "aiff"),
            (Format::Aac, "aac", "ipod"),
            (Format::Mp3, "libmp3lame", "mp3"),
            (Format::Flac, "flac", "flac"),
        ] {
            settings.switch_format(format);
            // 소리만 내보내는 형식은 "오디오 내보내기"를 꺼도 소리를 쓴다.
            settings.export_audio = false;
            let args = args_for(&settings);
            assert_eq!(
                (value_after(&args, "-c:a"), value_after(&args, "-f")),
                (codec, muxer),
                "{format:?}"
            );
            assert_eq!(values_after(&args, "-map"), ["[a]"], "{format:?}");
            assert!(!args.iter().any(|a| a == "-c:v" || a == "-r"), "{format:?}");
            assert!(!value_after(&args, "-filter_complex").contains("[v]"), "{format:?}");
        }
        assert_eq!(value_after(&args_for(&settings), "-sample_fmt"), "s16");
        settings.switch_format(Format::Wav);
        settings.sample_size = SampleSize::Float32;
        let args = args_for(&settings);
        assert_eq!(
            (value_after(&args, "-c:a"), value_after(&args, "-rf64")),
            ("pcm_f32le", "auto")
        );
        settings.switch_format(Format::Aac);
        settings.adts = true;
        assert_eq!(value_after(&args_for(&settings), "-f"), "adts");
        assert_eq!(settings.extension(), "aac");

        // 들리는 트랙이 없으면 길이만큼 무음을 쓴다.
        let silent = plan(info(30, false), &[], &[]);
        settings.switch_format(Format::Wav);
        let args = strings(&build_args(&silent, &settings, Path::new("/out/x.wav")));
        assert_eq!(
            value_after(&args, "-filter_complex"),
            "anullsrc=r=48000:cl=stereo,atrim=end_sample=48000,aformat=sample_fmts=fltp:channel_layouts=stereo[as];\
             [as]aformat=sample_rates=48000,asettb=expr=1/48000,asetpts=N[a]"
        );
        assert_eq!(args.iter().filter(|a| *a == "-i").count(), 0);
    }

    #[test]
    fn mp3_holds_up_to_stereo_48_khz() {
        let mut settings = ExportSettings::for_format(Format::Mp3);
        assert_eq!(settings.extension(), "mp3");
        let args = args_for(&settings);
        assert_eq!(
            (
                value_after(&args, "-b:a"),
                value_after(&args, "-ar"),
                value_after(&args, "-ac")
            ),
            ("320k", "48000", "2")
        );
        // 5.1과 48 kHz보다 높은 레이트는 고를 수 없고, 그렇게 저장된 설정은 스테레오 48 kHz로 쓴다.
        assert!(settings.channels_unavailable(6).is_some() && settings.channels_unavailable(2).is_none());
        assert!(settings.sample_rate_unavailable(96_000).is_some());
        assert!(settings.sample_rate_unavailable(48_000).is_none());
        assert_eq!(
            (settings.written_rate(96_000), settings.written_rate(44_100)),
            (48_000, 44_100)
        );
        (settings.channels, settings.sample_rate, settings.audio_bitrate_kbps) = (6, Some(96_000), 128);
        let args = args_for(&settings);
        assert_eq!(
            (
                value_after(&args, "-b:a"),
                value_after(&args, "-ar"),
                value_after(&args, "-ac")
            ),
            ("128k", "48000", "2")
        );
        // 다른 형식은 그대로 쓴다.
        settings.switch_format(Format::Wav);
        (settings.channels, settings.sample_rate) = (6, Some(96_000));
        assert!(settings.channels_unavailable(6).is_none() && settings.sample_rate_unavailable(96_000).is_none());
        let args = args_for(&settings);
        assert_eq!((value_after(&args, "-ar"), value_after(&args, "-ac")), ("96000", "6"));
    }

    #[test]
    fn metadata_is_written_when_filled_in() {
        let settings = ExportSettings {
            metadata: Metadata {
                title: " 여행 ".into(),
                comment: "메모".into(),
                ..Metadata::default()
            },
            ..ExportSettings::default()
        };
        let args = args_for(&settings);
        assert_eq!(values_after(&args, "-metadata"), ["title=여행", "comment=메모"]);
        assert_eq!(value_after(&args, "-movflags"), "+faststart");
        // QuickTime은 설명이 있으면 메타데이터 태그로 쓴다(아니면 설명이 사라진다).
        let mut mov = settings.clone();
        mov.switch_format(Format::ProRes);
        mov.metadata.description = "설명".into();
        let args = args_for(&mov);
        assert_eq!(values_after(&args, "-metadata").len(), 3);
        assert_eq!(value_after(&args, "-movflags"), "+faststart+use_metadata_tags");
        // 그림 시퀀스에는 쓰지 않는다.
        mov.switch_format(Format::Png);
        assert!(!args_for(&mov).iter().any(|a| a == "-metadata"));
    }

    #[test]
    fn switching_format_starts_from_its_defaults() {
        let mut settings = ExportSettings {
            frame_size: Some((640, 360)),
            frame_rate: FrameRate::new(25, 1),
            preset: "veryfast".into(),
            bitrate: BitrateMode::Crf,
            channels: 1,
            ..ExportSettings::default()
        };
        settings.switch_format(Format::ProRes);
        assert_eq!(
            settings,
            ExportSettings {
                format: Format::ProRes,
                frame_size: Some((640, 360)),
                frame_rate: FrameRate::new(25, 1),
                preset: "veryfast".into(),
                audio_codec: AudioCodec::Pcm,
                ..ExportSettings::default()
            }
        );
        // FLAC은 32비트 정수·부동 소수점을 담지 못해 24비트로 쓴다.
        settings.switch_format(Format::Flac);
        settings.sample_size = SampleSize::Float32;
        assert_eq!(settings.sample_size(), SampleSize::Int24);
        assert!(settings.sample_size_unavailable(SampleSize::Int32).is_some());
    }

    #[test]
    fn estimates_follow_filmcraft() {
        let plan = plan(info(30, true), &[], &[]);
        let estimate = |format: Format, f: &dyn Fn(&mut ExportSettings)| {
            let mut s = ExportSettings::for_format(format);
            f(&mut s);
            s.estimated_bytes(&plan).unwrap()
        };
        // ProRes 422 HQ 1080p30 1초: 220Mb/s × 30/29.97 + 16비트 48kHz 스테레오 PCM.
        let pcm = 48_000.0 * 2.0 * 16.0;
        let want = ((220e6 * 30.0 / 29.97 + pcm) / 8.0) as u64;
        assert_eq!(estimate(Format::ProRes, &|_| {}), want);
        // BMP 1초 30장: 1920×1080×3바이트 × 30.
        assert_eq!(estimate(Format::Bmp, &|_| {}), 1920 * 1080 * 3 * 30);
        assert_eq!(
            estimate(Format::Wav, &|s| s.sample_size = SampleSize::Int24),
            48_000 * 2 * 3
        );
        assert_eq!(estimate(Format::Aac, &|_| {}), 40_000);
        assert_eq!(estimate(Format::Mp3, &|s| s.audio_bitrate_kbps = 128), 16_000);
    }
}
