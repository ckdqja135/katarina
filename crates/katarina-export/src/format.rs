//! 내보내기 형식과 형식마다의 선택지.
//!
//! 목록 순서, 이름, 확장자, 기본값은 FilmCraft(`crates/export/src/format.rs`, `settings.rs`)와 같다. FilmCraft에
//! 있지만 번들 FFmpeg에 인코더가 없는 형식(H.265, AV1, APV)과 MXF는 아직 없다.

use katarina_i18n::t;

/// 내보내기 형식(형식 목록의 순서).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Format {
    #[default]
    H264,
    ProRes,
    DnxHr,
    /// QuickTime(Motion JPEG).
    Mjpeg,
    Png,
    Tiff,
    Bmp,
    Jpeg,
    Targa,
    Dpx,
    OpenExr,
    /// 애니메이션 GIF.
    Gif,
    /// 파형 오디오(WAV).
    Wav,
    Aiff,
    /// AAC 오디오(.m4a, 파일 이름이 .aac로 끝나면 ADTS).
    Aac,
    /// MP3 오디오(고정 비트 전송률).
    Mp3,
    Flac,
}

impl Format {
    pub const ALL: [Format; 17] = [
        Format::H264,
        Format::ProRes,
        Format::DnxHr,
        Format::Mjpeg,
        Format::Png,
        Format::Tiff,
        Format::Bmp,
        Format::Jpeg,
        Format::Targa,
        Format::Dpx,
        Format::OpenExr,
        Format::Gif,
        Format::Wav,
        Format::Aiff,
        Format::Aac,
        Format::Mp3,
        Format::Flac,
    ];

    /// 형식 목록에 보이는 이름.
    pub fn label(self) -> &'static str {
        match self {
            Format::H264 => "H.264",
            Format::ProRes => "Apple ProRes",
            Format::DnxHr => "Avid DNxHR",
            Format::Mjpeg => "QuickTime (Motion JPEG)",
            Format::Png => "PNG",
            Format::Tiff => "TIFF",
            Format::Bmp => "BMP",
            Format::Jpeg => "JPEG",
            Format::Targa => "Targa",
            Format::Dpx => "DPX",
            Format::OpenExr => "OpenEXR",
            Format::Gif => t!("애니메이션 GIF"),
            Format::Wav => t!("파형 오디오"),
            Format::Aiff => "AIFF",
            Format::Aac => t!("AAC 오디오"),
            Format::Mp3 => "MP3",
            Format::Flac => "FLAC",
        }
    }

    /// 파일 확장자. H.264는 MP4의 것이다(QuickTime 멀티플렉서는
    /// [`ExportSettings::extension`](crate::ExportSettings::extension)).
    pub fn extension(self) -> &'static str {
        match self {
            Format::H264 => "mp4",
            Format::ProRes | Format::DnxHr | Format::Mjpeg => "mov",
            Format::Png => "png",
            Format::Tiff => "tif",
            Format::Bmp => "bmp",
            Format::Jpeg => "jpg",
            Format::Targa => "tga",
            Format::Dpx => "dpx",
            Format::OpenExr => "exr",
            Format::Gif => "gif",
            Format::Wav => "wav",
            Format::Aiff => "aif",
            Format::Aac => "m4a",
            Format::Mp3 => "mp3",
            Format::Flac => "flac",
        }
    }

    /// 소리만 내보낸다.
    pub fn is_audio_only(self) -> bool {
        matches!(
            self,
            Format::Wav | Format::Aiff | Format::Aac | Format::Mp3 | Format::Flac
        )
    }

    /// 번호를 붙인 그림 파일들로 내보낸다.
    pub fn is_image_sequence(self) -> bool {
        matches!(
            self,
            Format::Png | Format::Tiff | Format::Bmp | Format::Jpeg | Format::Targa | Format::Dpx | Format::OpenExr
        )
    }

    /// 소리를 담을 수 있다(그림 시퀀스와 GIF는 그림만).
    pub fn carries_audio(self) -> bool {
        !self.is_image_sequence() && self != Format::Gif
    }

    /// 영상 크기가 짝수여야 한다(색을 줄여 담는 영상 코덱). 그림 시퀀스와 GIF는 홀수도 된다.
    pub fn even_size(self) -> bool {
        matches!(self, Format::H264 | Format::ProRes | Format::DnxHr | Format::Mjpeg)
    }

    /// 제목·작성자 같은 메타데이터를 담는다(MP4·QuickTime 영상).
    pub fn has_metadata(self) -> bool {
        matches!(self, Format::H264 | Format::ProRes | Format::DnxHr | Format::Mjpeg)
    }

    /// 이 형식을 만드는 FFmpeg 인코더. 이것이 없는 FFmpeg에서는 형식을 고를 수 없다.
    pub fn encoder(self) -> &'static str {
        match self {
            Format::H264 => "libx264",
            Format::ProRes => "prores_ks",
            Format::DnxHr => "dnxhd",
            Format::Mjpeg | Format::Jpeg => "mjpeg",
            Format::Png => "png",
            Format::Tiff => "tiff",
            Format::Bmp => "bmp",
            Format::Targa => "targa",
            Format::Dpx => "dpx",
            Format::OpenExr => "exr",
            Format::Gif => "gif",
            Format::Wav => "pcm_s16le",
            Format::Aiff => "pcm_s16be",
            Format::Aac => "aac",
            Format::Mp3 => "libmp3lame",
            Format::Flac => "flac",
        }
    }
}

/// H.264를 담는 파일 형식(멀티플렉서).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mux {
    #[default]
    Mp4,
    QuickTime,
}

/// H.264 프로파일.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Profile {
    Baseline,
    Main,
    High,
    /// 10비트 색상.
    High10,
}

/// 프레임 크기가 시퀀스와 비율이 다를 때 맞추는 방법.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scaling {
    /// 전체가 보이게 줄이고 남는 곳은 검게.
    Fit,
    /// 빈 곳 없이 채우고 넘치는 곳은 자른다.
    Fill,
    /// 비율을 무시하고 늘린다.
    Stretch,
}

/// 비트 전송률 방식.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BitrateMode {
    /// 고정 비트 전송률.
    Cbr,
    /// 가변 비트 전송률, 한 번 인코딩.
    Vbr1,
    /// 가변 비트 전송률, 두 번 인코딩(첫 번째는 분석).
    Vbr2,
    /// 일정한 품질(CRF).
    Crf,
}

/// 픽셀 종횡비(FilmCraft의 목록).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PixelAspect {
    #[default]
    Square,
    D1Ntsc,
    D1Pal,
    HdAnamorphic,
    DvcproHd,
    Anamorphic2,
}

impl PixelAspect {
    pub const ALL: [PixelAspect; 6] = [
        PixelAspect::Square,
        PixelAspect::D1Ntsc,
        PixelAspect::D1Pal,
        PixelAspect::HdAnamorphic,
        PixelAspect::DvcproHd,
        PixelAspect::Anamorphic2,
    ];

    pub fn label(self) -> &'static str {
        match self {
            PixelAspect::Square => t!("정사각형 픽셀 (1.0)"),
            PixelAspect::D1Ntsc => "D1/DV NTSC(0.9091)",
            PixelAspect::D1Pal => "D1/DV PAL(1.0940)",
            PixelAspect::HdAnamorphic => t!("HD 아나모픽 1080(1.333)"),
            PixelAspect::DvcproHd => "DVCPRO HD(1.5)",
            PixelAspect::Anamorphic2 => t!("아나모픽 2:1(2.0)"),
        }
    }

    /// 픽셀의 가로:세로.
    pub fn ratio(self) -> (u32, u32) {
        match self {
            PixelAspect::Square => (1, 1),
            PixelAspect::D1Ntsc => (10, 11),
            PixelAspect::D1Pal => (59, 54),
            PixelAspect::HdAnamorphic => (4, 3),
            PixelAspect::DvcproHd => (3, 2),
            PixelAspect::Anamorphic2 => (2, 1),
        }
    }
}

/// Apple ProRes 프로파일.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ProResProfile {
    Proxy,
    Lt,
    Standard,
    #[default]
    Hq,
    P4444,
    P4444Xq,
}

impl ProResProfile {
    pub const ALL: [ProResProfile; 6] = [
        ProResProfile::Proxy,
        ProResProfile::Lt,
        ProResProfile::Standard,
        ProResProfile::Hq,
        ProResProfile::P4444,
        ProResProfile::P4444Xq,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ProResProfile::Proxy => "Apple ProRes 422 Proxy",
            ProResProfile::Lt => "Apple ProRes 422 LT",
            ProResProfile::Standard => "Apple ProRes 422",
            ProResProfile::Hq => "Apple ProRes 422 HQ",
            ProResProfile::P4444 => "Apple ProRes 4444",
            ProResProfile::P4444Xq => "Apple ProRes 4444 XQ",
        }
    }

    /// `prores_ks`의 프로파일 이름.
    pub(crate) fn name(self) -> &'static str {
        match self {
            ProResProfile::Proxy => "proxy",
            ProResProfile::Lt => "lt",
            ProResProfile::Standard => "standard",
            ProResProfile::Hq => "hq",
            ProResProfile::P4444 => "4444",
            ProResProfile::P4444Xq => "4444xq",
        }
    }

    /// 4:4:4(알파를 담을 수 있다).
    pub fn is_4444(self) -> bool {
        matches!(self, ProResProfile::P4444 | ProResProfile::P4444Xq)
    }

    /// 1080p 29.97fps의 명목 비트 전송률(Mb/s, Apple 백서).
    pub(crate) fn nominal_mbps(self) -> f64 {
        match self {
            ProResProfile::Proxy => 45.0,
            ProResProfile::Lt => 102.0,
            ProResProfile::Standard => 147.0,
            ProResProfile::Hq => 220.0,
            ProResProfile::P4444 => 330.0,
            ProResProfile::P4444Xq => 500.0,
        }
    }
}

/// Avid DNxHR 프로파일.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DnxhrProfile {
    Lb,
    Sq,
    #[default]
    Hq,
    /// 10비트.
    Hqx,
}

impl DnxhrProfile {
    pub const ALL: [DnxhrProfile; 4] = [DnxhrProfile::Lb, DnxhrProfile::Sq, DnxhrProfile::Hq, DnxhrProfile::Hqx];

    pub fn label(self) -> &'static str {
        match self {
            DnxhrProfile::Lb => "DNxHR LB",
            DnxhrProfile::Sq => "DNxHR SQ",
            DnxhrProfile::Hq => "DNxHR HQ",
            DnxhrProfile::Hqx => t!("DNxHR HQX (10비트)"),
        }
    }

    /// `dnxhd` 인코더의 프로파일 이름.
    pub(crate) fn name(self) -> &'static str {
        match self {
            DnxhrProfile::Lb => "dnxhr_lb",
            DnxhrProfile::Sq => "dnxhr_sq",
            DnxhrProfile::Hq => "dnxhr_hq",
            DnxhrProfile::Hqx => "dnxhr_hqx",
        }
    }

    /// 1080p 29.97fps의 명목 비트 전송률(Mb/s). HQ와 HQX는 FilmCraft처럼 같게 본다.
    pub(crate) fn nominal_mbps(self) -> f64 {
        match self {
            DnxhrProfile::Lb => 45.0,
            DnxhrProfile::Sq => 145.0,
            DnxhrProfile::Hq | DnxhrProfile::Hqx => 220.0,
        }
    }
}

/// OpenEXR 압축(모두 무손실).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ExrCompression {
    #[default]
    None,
    Rle,
    /// ZIP, 스캔 라인 1개씩.
    Zip1,
    /// ZIP, 스캔 라인 16개씩.
    Zip16,
}

impl ExrCompression {
    pub const ALL: [ExrCompression; 4] = [
        ExrCompression::None,
        ExrCompression::Rle,
        ExrCompression::Zip1,
        ExrCompression::Zip16,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ExrCompression::None => t!("없음"),
            ExrCompression::Rle => "RLE",
            ExrCompression::Zip1 => t!("ZIP (스캔 라인 1개)"),
            ExrCompression::Zip16 => t!("ZIP (스캔 라인 16개)"),
        }
    }

    /// `exr` 인코더의 압축 이름.
    pub(crate) fn name(self) -> &'static str {
        match self {
            ExrCompression::None => "none",
            ExrCompression::Rle => "rle",
            ExrCompression::Zip1 => "zip1",
            ExrCompression::Zip16 => "zip16",
        }
    }
}

/// 영상에 담는 소리의 코덱.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AudioCodec {
    #[default]
    Aac,
    /// 비압축(PCM).
    Pcm,
    /// FLAC(무손실).
    Flac,
    /// MP3. MP3 형식에만 쓰고 영상에는 담지 않는다.
    Mp3,
}

impl AudioCodec {
    /// 영상에 담을 수 있는 코덱.
    pub const ALL: [AudioCodec; 3] = [AudioCodec::Aac, AudioCodec::Pcm, AudioCodec::Flac];

    pub fn label(self) -> &'static str {
        match self {
            AudioCodec::Aac => "AAC",
            AudioCodec::Pcm => t!("비압축(PCM)"),
            AudioCodec::Flac => t!("FLAC(무손실)"),
            AudioCodec::Mp3 => "MP3",
        }
    }
}

/// PCM·FLAC 샘플 크기.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SampleSize {
    #[default]
    Int16,
    Int24,
    Int32,
    Float32,
}

impl SampleSize {
    pub const ALL: [SampleSize; 4] = [
        SampleSize::Int16,
        SampleSize::Int24,
        SampleSize::Int32,
        SampleSize::Float32,
    ];

    pub fn label(self) -> &'static str {
        match self {
            SampleSize::Int16 => t!("16비트"),
            SampleSize::Int24 => t!("24비트"),
            SampleSize::Int32 => t!("32비트"),
            SampleSize::Float32 => t!("32비트 부동 소수점"),
        }
    }

    pub fn bits(self) -> u32 {
        match self {
            SampleSize::Int16 => 16,
            SampleSize::Int24 => 24,
            SampleSize::Int32 | SampleSize::Float32 => 32,
        }
    }
}

/// MP4·QuickTime에 쓰는 메타데이터. 빈 칸은 쓰지 않는다.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Metadata {
    pub title: String,
    pub creator: String,
    pub copyright: String,
    pub description: String,
    pub comment: String,
}
