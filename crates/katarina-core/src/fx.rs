//! 클립에 적용하는 효과: 효과 패널의 비디오 효과와 오디오 효과(FilmCraft `crates/project/src/effect.rs`,
//! 프리미어의 표준 효과).
//!
//! 고정 효과(모션·불투명도·볼륨, [`crate::Effects`])와 달리 클립마다 여러 개를 차례로 쌓는다. 영상 클립에는
//! 비디오 효과가, 소리 클립에는 오디오 효과가 놓인다. 효과는 목록 순서대로 적용되고, 그 뒤에 고정 효과가
//! 적용된다(효과를 건 그림을 옮기고 키우고 투명하게 한다. 소리는 효과 뒤에 볼륨이 듣는다).
//!
//! 매개변수는 정수로 둔다([`Form::Number`]는 소수 자릿수만큼 10을 곱한 값). 정확히 같은지 비교할 수 있어
//! 렌더 계획이 같은 효과의 구간을 합치고, 저장한 값이 그대로 돌아온다. 매개변수의 키프레임은 아직 없다.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::edit::EditError;
use crate::model::ClipId;
use crate::timeline::{Clip, Sequence, TrackKind};

/// 매개변수의 모양.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Form {
    /// 숫자. 값은 `10^decimals`을 곱한 정수이고, 범위도 그렇다. `min`·`max`는 입력할 수 있는 범위,
    /// `soft`는 끌기의 범위다(끌기 한 점에 그 폭의 1/400이 바뀐다, FilmCraft와 같다).
    Number {
        min: i32,
        max: i32,
        soft: (i32, i32),
        decimals: u8,
        unit: &'static str,
    },
    /// 켜고 끄기(0이나 1).
    Check,
    /// 색(0xRRGGBB).
    Color,
    /// 여럿 가운데 하나(그 번호).
    Choice(&'static [&'static str]),
    /// 곡선(점들, [`Fx::curve`]). `hue`면 색조 곡선(점이 없으면 그대로, 0.5가 그대로)이고, 아니면 0–1 곡선(처음에는
    /// 대각선)이다.
    Curve { hue: bool },
    /// 색상 휠의 점(단위 원 안, [`Fx::point`]).
    Wheel,
    /// LUT 파일([`Fx::lut`]).
    Lut,
}

/// 숫자로 담지 못하는 매개변수 값(곡선, 휠, LUT).
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Extra {
    /// 곡선의 점 (x, y), 0–10000(1이 10000), 더한 순서대로.
    Curve(Vec<(i32, i32)>),
    /// 휠의 점 (x, y), 0.001 단위, 단위 원 안.
    Point(i32, i32),
    /// LUT 파일: 이름과 내용(.cube). 프로젝트에 내용을 담아 파일을 옮겨도 그대로다.
    Lut { name: String, text: String },
}

/// 곡선 점의 단위(1이 이것).
pub const CURVE_ONE: i32 = 10_000;
/// 휠 점의 단위(1이 이것).
pub const WHEEL_ONE: i32 = 1000;
/// 프로젝트에 담을 수 있는 LUT 파일의 최대 크기(바이트).
pub const LUT_MAX_BYTES: usize = 16 * 1024 * 1024;

/// 매개변수 하나의 정의.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Param {
    pub name: &'static str,
    pub default: i32,
    pub form: Form,
}

impl Param {
    /// 받을 수 있는 값으로 맞춘다.
    pub fn clamp(&self, value: i32) -> i32 {
        match self.form {
            Form::Number { min, max, .. } => value.clamp(min, max),
            Form::Check => value.clamp(0, 1),
            Form::Color => value & 0xFF_FFFF,
            Form::Choice(names) => value.clamp(0, names.len() as i32 - 1),
            Form::Curve { .. } | Form::Wheel | Form::Lut => 0,
        }
    }

    /// 숫자 매개변수의 실제 값(소수 자릿수를 되돌린 것). 다른 모양은 저장한 값 그대로다.
    pub fn real(&self, value: i32) -> f64 {
        match self.form {
            Form::Number { decimals, .. } => f64::from(value) / 10f64.powi(i32::from(decimals)),
            _ => f64::from(value),
        }
    }
}

/// 숫자 매개변수. `default`·`min`·`max`는 실제 값에 `10^decimals`를 곱한 정수다. 끌기의 범위는 입력 범위와
/// 같다([`soft`]로 좁힌다).
const fn number(name: &'static str, default: i32, min: i32, max: i32, decimals: u8, unit: &'static str) -> Param {
    Param {
        name,
        default,
        form: Form::Number {
            min,
            max,
            soft: (min, max),
            decimals,
            unit,
        },
    }
}

/// 끌기의 범위를 입력 범위보다 좁힌 숫자 매개변수.
const fn soft(param: Param, lo: i32, hi: i32) -> Param {
    match param.form {
        Form::Number {
            min,
            max,
            decimals,
            unit,
            ..
        } => Param {
            form: Form::Number {
                min,
                max,
                soft: (lo, hi),
                decimals,
                unit,
            },
            ..param
        },
        _ => param,
    }
}

/// 점의 한 좌표: 원본 그림의 %(소수 두 자리), −200–300 %, 끌기는 0–100 %. FilmCraft의 점(원본 픽셀)은 효과가
/// 원본 크기에서 계산되므로 `% × 폭 / 100`으로 같은 자리다.
const fn point(name: &'static str, default: i32) -> Param {
    soft(number(name, default, -20_000, 30_000, 2, PERCENT), 0, 10_000)
}

/// 각도(°, 소수 한 자리): ±36000°, 끌기는 ±360°.
const fn angle(name: &'static str) -> Param {
    soft(number(name, 0, -360_000, 360_000, 1, "°"), -3600, 3600)
}

const fn check(name: &'static str, default: bool) -> Param {
    Param {
        name,
        default: default as i32,
        form: Form::Check,
    }
}

const fn color(name: &'static str, default: i32) -> Param {
    Param {
        name,
        default,
        form: Form::Color,
    }
}

const fn choice(name: &'static str, default: i32, names: &'static [&'static str]) -> Param {
    Param {
        name,
        default,
        form: Form::Choice(names),
    }
}

const fn curve(name: &'static str, hue: bool) -> Param {
    Param {
        name,
        default: 0,
        form: Form::Curve { hue },
    }
}

const fn wheel(name: &'static str) -> Param {
    Param {
        name,
        default: 0,
        form: Form::Wheel,
    }
}

const fn lut(name: &'static str) -> Param {
    Param {
        name,
        default: 0,
        form: Form::Lut,
    }
}

/// 색 보정 효과([`FxKind::ColorGrading`]) 매개변수의 자리(FilmCraft `crates/project/src/effect.rs`의 `lumetri`와
/// 같은 순서, HDR에서만 듣는 값은 뺐다).
pub mod grading {
    pub const BASIC_ON: usize = 0;
    pub const INPUT_LUT: usize = 1;
    pub const TEMPERATURE: usize = 2;
    pub const TINT: usize = 3;
    pub const EXPOSURE: usize = 4;
    pub const CONTRAST: usize = 5;
    pub const HIGHLIGHTS: usize = 6;
    pub const SHADOWS: usize = 7;
    pub const WHITES: usize = 8;
    pub const BLACKS: usize = 9;
    pub const SATURATION: usize = 10;
    pub const CREATIVE_ON: usize = 11;
    pub const LOOK: usize = 12;
    pub const LOOK_LUT: usize = 13;
    pub const LOOK_INTENSITY: usize = 14;
    pub const FADED_FILM: usize = 15;
    pub const SHARPEN: usize = 16;
    pub const VIBRANCE: usize = 17;
    pub const CREATIVE_SATURATION: usize = 18;
    pub const SHADOW_TINT: usize = 19;
    pub const HIGHLIGHT_TINT: usize = 20;
    pub const CURVES_ON: usize = 21;
    pub const CURVE_LUMA: usize = 22;
    pub const CURVE_RED: usize = 23;
    pub const CURVE_GREEN: usize = 24;
    pub const CURVE_BLUE: usize = 25;
    pub const HUE_VS_SAT: usize = 26;
    pub const HUE_VS_HUE: usize = 27;
    pub const HUE_VS_LUMA: usize = 28;
    pub const LUMA_VS_SAT: usize = 29;
    pub const SAT_VS_SAT: usize = 30;
    pub const WHEELS_ON: usize = 31;
    pub const WHEEL_SHADOWS: usize = 32;
    pub const WHEEL_SHADOWS_LIGHT: usize = 33;
    pub const WHEEL_MIDTONES: usize = 34;
    pub const WHEEL_MIDTONES_LIGHT: usize = 35;
    pub const WHEEL_HIGHLIGHTS: usize = 36;
    pub const WHEEL_HIGHLIGHTS_LIGHT: usize = 37;
    pub const HSL_ON: usize = 38;
    pub const HSL_HUE: usize = 39;
    pub const HSL_HUE_RANGE: usize = 40;
    pub const HSL_SAT_MIN: usize = 41;
    pub const HSL_LUMA_MIN: usize = 42;
    pub const HSL_LUMA_MAX: usize = 43;
    pub const HSL_SOFT: usize = 44;
    pub const HSL_SHOW_MASK: usize = 45;
    pub const HSL_DENOISE: usize = 46;
    pub const HSL_BLUR: usize = 47;
    pub const HSL_TEMPERATURE: usize = 48;
    pub const HSL_TINT: usize = 49;
    pub const HSL_SATURATION: usize = 50;
    pub const HSL_HUE_SHIFT: usize = 51;
    pub const VIGNETTE_ON: usize = 52;
    pub const VIGNETTE_AMOUNT: usize = 53;
    pub const VIGNETTE_MIDPOINT: usize = 54;
    pub const VIGNETTE_ROUNDNESS: usize = 55;
    pub const VIGNETTE_FEATHER: usize = 56;
    /// 룩 메뉴(0은 없음).
    pub const LOOKS: &[&str] = &[
        "없음",
        "틸 & 오렌지",
        "따뜻한 필름",
        "차가운 파랑",
        "블리치 바이패스",
        "바랜 매트",
        "단색",
        "골든 아워",
        "야간",
    ];
    /// 마스크 표시 메뉴.
    pub const MASK_VIEWS: &[&str] = &["끔", "색상/회색", "색상/검정", "흰색/검정"];
}

/// 울트라 키([`FxKind::UltraKey`])의 설정 메뉴와 그 값들(FilmCraft `ultra_key_setting`).
pub mod ultra_key {
    /// 설정 매개변수의 자리.
    pub const SETTING: usize = 2;
    /// 설정 메뉴. 마지막(사용자 정의)만 아래 매개변수 값을 그대로 쓴다.
    pub const SETTINGS: &[&str] = &["기본값", "느슨함", "강하게", "사용자 정의"];
    /// 설정이 정하는 매개변수들의 첫 자리(투명도부터 루마까지 13개, 매개변수 순서).
    pub const PRESET_FIRST: usize = 3;

    /// 설정 `setting`이 정하는 값들(투명도, 밝은 영역, 그림자, 허용치, 페데스탈, 초크, 부드럽게, 대비, 중간점,
    /// 번짐, 채도 감소, 범위, 루마; 소수 한 자리 정수). 사용자 정의면 `None`.
    pub fn preset(setting: i32) -> Option<[i32; 13]> {
        match setting {
            0 => Some([450, 100, 500, 500, 100, 0, 0, 0, 500, 500, 250, 500, 500]),
            1 => Some([300, 150, 350, 700, 50, 0, 80, 0, 500, 400, 150, 500, 500]),
            2 => Some([400, 100, 550, 900, 500, 100, 100, 100, 500, 500, 500, 500, 500]),
            _ => None,
        }
    }
}

const PERCENT: &str = " %";
const DB: &str = " dB";
const HZ: &str = " Hz";
const MS: &str = " ms";

/// 효과의 종류(FilmCraft `crates/project/src/effect.rs`·`effect/audio.rs`의 효과 가운데 Katarina에 있는 것).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum FxKind {
    // 비디오 효과.
    Levels,
    GaussianBlur,
    Sharpen,
    BrightnessContrast,
    Tint,
    Vignette,
    BlackAndWhite,
    GammaCorrection,
    Invert,
    LumaKey,
    Noise,
    Mosaic,
    Posterize,
    HorizontalFlip,
    VerticalFlip,
    Crop,
    DropShadow,
    LensDistortion,
    CameraBlur,
    EdgeFeather,
    LinearWipe,
    ColorGrading,
    UltraKey,
    ColorKey,
    Transform,
    Mirror,
    DirectionalBlur,
    UnsharpMask,
    ProcAmp,
    RoundedCrop,
    // 오디오 효과(이 뒤로는 모두 오디오 효과다).
    Amplify,
    DynamicsProcessing,
    HardLimiter,
    ChannelMixer,
    ChannelVolume,
    Delay,
    MultitapDelay,
    GraphicEq10,
    Flanger,
    DeHummer,
    DeNoise,
    StereoExpander,
    PitchShifter,
    Balance,
    Bandpass,
    Bass,
    Highpass,
    Lowpass,
    SimpleNotch,
    SimpleEq,
    Treble,
    FillLeft,
    FillRight,
    SwapChannels,
    InvertAudio,
    StereoWidth,
    Mute,
    ParametricEq,
    SingleBandCompressor,
    DeEsser,
    StudioReverb,
    ConvolutionReverb,
}

impl FxKind {
    /// 모든 효과.
    pub const ALL: [FxKind; 62] = [
        FxKind::Levels,
        FxKind::GaussianBlur,
        FxKind::Sharpen,
        FxKind::BrightnessContrast,
        FxKind::Tint,
        FxKind::Vignette,
        FxKind::BlackAndWhite,
        FxKind::GammaCorrection,
        FxKind::Invert,
        FxKind::LumaKey,
        FxKind::Noise,
        FxKind::Mosaic,
        FxKind::Posterize,
        FxKind::HorizontalFlip,
        FxKind::VerticalFlip,
        FxKind::Crop,
        FxKind::DropShadow,
        FxKind::LensDistortion,
        FxKind::CameraBlur,
        FxKind::EdgeFeather,
        FxKind::LinearWipe,
        FxKind::ColorGrading,
        FxKind::UltraKey,
        FxKind::ColorKey,
        FxKind::Transform,
        FxKind::Mirror,
        FxKind::DirectionalBlur,
        FxKind::UnsharpMask,
        FxKind::ProcAmp,
        FxKind::RoundedCrop,
        FxKind::Amplify,
        FxKind::DynamicsProcessing,
        FxKind::HardLimiter,
        FxKind::ChannelMixer,
        FxKind::ChannelVolume,
        FxKind::Delay,
        FxKind::MultitapDelay,
        FxKind::GraphicEq10,
        FxKind::Flanger,
        FxKind::DeHummer,
        FxKind::DeNoise,
        FxKind::StereoExpander,
        FxKind::PitchShifter,
        FxKind::Balance,
        FxKind::Bandpass,
        FxKind::Bass,
        FxKind::Highpass,
        FxKind::Lowpass,
        FxKind::SimpleNotch,
        FxKind::SimpleEq,
        FxKind::Treble,
        FxKind::FillLeft,
        FxKind::FillRight,
        FxKind::SwapChannels,
        FxKind::InvertAudio,
        FxKind::StereoWidth,
        FxKind::Mute,
        FxKind::ParametricEq,
        FxKind::SingleBandCompressor,
        FxKind::DeEsser,
        FxKind::StudioReverb,
        FxKind::ConvolutionReverb,
    ];

    /// 소리 클립에 놓는 효과인지(아니면 영상 클립에 놓는다).
    pub fn is_audio(self) -> bool {
        self >= FxKind::Amplify
    }

    /// 이 효과를 놓는 트랙의 종류.
    pub fn track(self) -> TrackKind {
        if self.is_audio() {
            TrackKind::Audio
        } else {
            TrackKind::Video
        }
    }

    /// 효과 이름(FilmCraft의 한국어 이름).
    pub fn name(self) -> &'static str {
        match self {
            FxKind::Levels => "레벨",
            FxKind::GaussianBlur => "가우시안 흐림",
            FxKind::Sharpen => "선명하게",
            FxKind::BrightnessContrast => "밝기 및 대비",
            FxKind::Tint => "색조",
            FxKind::Vignette => "비네트",
            FxKind::BlackAndWhite => "흑백",
            FxKind::GammaCorrection => "감마 보정",
            FxKind::Invert | FxKind::InvertAudio => "반전",
            FxKind::LumaKey => "루마 키",
            FxKind::Noise => "노이즈",
            FxKind::Mosaic => "모자이크",
            FxKind::Posterize => "포스터화",
            FxKind::HorizontalFlip => "가로 뒤집기",
            FxKind::VerticalFlip => "세로 뒤집기",
            FxKind::Crop => "자르기",
            FxKind::DropShadow => "그림자 효과",
            FxKind::LensDistortion => "렌즈 왜곡",
            FxKind::CameraBlur => "카메라 흐림",
            FxKind::EdgeFeather => "가장자리 페더",
            FxKind::LinearWipe => "선형 닦아내기(레거시)",
            FxKind::ColorGrading => "색 보정",
            FxKind::UltraKey => "울트라 키",
            FxKind::ColorKey => "색상 키",
            FxKind::Transform => "변형",
            FxKind::Mirror => "미러",
            FxKind::DirectionalBlur => "방향 흐림",
            FxKind::UnsharpMask => "언샤프 마스크",
            FxKind::ProcAmp => "ProcAmp",
            FxKind::RoundedCrop => "둥근 자르기",
            FxKind::ParametricEq => "파라메트릭 이퀄라이저",
            FxKind::SingleBandCompressor => "단일 대역 컴프레서",
            FxKind::DeEsser => "디에서",
            FxKind::StudioReverb => "스튜디오 리버브",
            FxKind::ConvolutionReverb => "컨볼루션 리버브",
            FxKind::Amplify => "증폭",
            FxKind::ChannelMixer => "채널 믹서",
            FxKind::ChannelVolume => "채널 볼륨",
            FxKind::MultitapDelay => "멀티탭 딜레이",
            FxKind::GraphicEq10 => "그래픽 이퀄라이저(10밴드)",
            FxKind::Flanger => "플랜저",
            FxKind::DeHummer => "험 제거",
            FxKind::DeNoise => "노이즈 제거",
            FxKind::StereoExpander => "스테레오 확장기",
            FxKind::PitchShifter => "피치 시프터",
            FxKind::Balance => "밸런스",
            FxKind::DynamicsProcessing => "다이내믹 처리",
            FxKind::HardLimiter => "하드 리미터",
            FxKind::Delay => "지연",
            FxKind::Bandpass => "대역 통과",
            FxKind::Bass => "저음",
            FxKind::Highpass => "하이패스",
            FxKind::Lowpass => "로우패스",
            FxKind::SimpleNotch => "단순 노치 필터",
            FxKind::SimpleEq => "단순 파라메트릭 EQ",
            FxKind::Treble => "고음",
            FxKind::FillLeft => "왼쪽을 오른쪽으로 채우기",
            FxKind::FillRight => "오른쪽을 왼쪽으로 채우기",
            FxKind::SwapChannels => "채널 바꾸기",
            FxKind::StereoWidth => "스테레오 폭",
            FxKind::Mute => "음소거",
        }
    }

    /// 영어 이름: 효과 패널은 이것으로 정렬하고(FilmCraft와 같다), 검색은 한국어 이름과 이것을 함께 찾는다.
    pub fn english(self) -> &'static str {
        match self {
            FxKind::Levels => "Levels",
            FxKind::GaussianBlur => "Gaussian Blur",
            FxKind::Sharpen => "Sharpen",
            FxKind::BrightnessContrast => "Brightness & Contrast",
            FxKind::Tint => "Tint",
            FxKind::Vignette => "Vignette",
            FxKind::BlackAndWhite => "Black & White",
            FxKind::GammaCorrection => "Gamma Correction",
            FxKind::Invert | FxKind::InvertAudio => "Invert",
            FxKind::LumaKey => "Luma Key",
            FxKind::Noise => "Noise",
            FxKind::Mosaic => "Mosaic",
            FxKind::Posterize => "Posterize",
            FxKind::HorizontalFlip => "Horizontal Flip",
            FxKind::VerticalFlip => "Vertical Flip",
            FxKind::Crop => "Crop",
            FxKind::DropShadow => "Drop Shadow",
            FxKind::LensDistortion => "Lens Distortion",
            FxKind::CameraBlur => "Camera Blur",
            FxKind::EdgeFeather => "Edge Feather",
            FxKind::LinearWipe => "Linear Wipe (Legacy)",
            FxKind::ColorGrading => "Color Grading",
            FxKind::UltraKey => "Ultra Key",
            FxKind::ColorKey => "Color Key",
            FxKind::Transform => "Transform",
            FxKind::Mirror => "Mirror",
            FxKind::DirectionalBlur => "Directional Blur",
            FxKind::UnsharpMask => "Unsharp Mask",
            FxKind::ProcAmp => "ProcAmp",
            FxKind::RoundedCrop => "Rounded Crop",
            FxKind::ParametricEq => "Parametric Equalizer",
            FxKind::SingleBandCompressor => "Single-band Compressor",
            FxKind::DeEsser => "DeEsser",
            FxKind::StudioReverb => "Studio Reverb",
            FxKind::ConvolutionReverb => "Convolution Reverb",
            FxKind::Amplify => "Amplify",
            FxKind::ChannelMixer => "Channel Mixer",
            FxKind::ChannelVolume => "Channel Volume",
            FxKind::MultitapDelay => "Multitap Delay",
            FxKind::GraphicEq10 => "Graphic Equalizer (10 Bands)",
            FxKind::Flanger => "Flanger",
            FxKind::DeHummer => "DeHummer",
            FxKind::DeNoise => "DeNoise",
            FxKind::StereoExpander => "Stereo Expander",
            FxKind::PitchShifter => "Pitch Shifter",
            FxKind::Balance => "Balance",
            FxKind::DynamicsProcessing => "Dynamics Processing",
            FxKind::HardLimiter => "Hard Limiter",
            FxKind::Delay => "Delay",
            FxKind::Bandpass => "Bandpass",
            FxKind::Bass => "Bass",
            FxKind::Highpass => "Highpass",
            FxKind::Lowpass => "Lowpass",
            FxKind::SimpleNotch => "Simple Notch Filter",
            FxKind::SimpleEq => "Simple Parametric EQ",
            FxKind::Treble => "Treble",
            FxKind::FillLeft => "Fill Left with Right",
            FxKind::FillRight => "Fill Right with Left",
            FxKind::SwapChannels => "Swap Channels",
            FxKind::StereoWidth => "Stereo Width",
            FxKind::Mute => "Mute",
        }
    }

    /// 효과 패널의 자리: (위 폴더, 아래 폴더의 한국어 이름, 아래 폴더의 영어 이름). 아래 폴더가 비어 있으면 위
    /// 폴더에 바로 놓인다. 자르기는 FilmCraft처럼 레거시 ▸ 비디오 효과에 있다.
    pub fn folder(self) -> (&'static str, &'static str, &'static str) {
        use FxKind::*;
        let (ko, en) = match self {
            Levels | ProcAmp => ("조정", "Adjust"),
            GaussianBlur | Sharpen | DirectionalBlur | UnsharpMask => ("흐림 및 선명", "Blur & Sharpen"),
            BrightnessContrast | Tint | Vignette | ColorGrading => ("색상 보정", "Color Correction"),
            BlackAndWhite | GammaCorrection | Invert | RoundedCrop => ("이미지 컨트롤", "Image Control"),
            LumaKey | UltraKey | ColorKey => ("키잉", "Keying"),
            Noise => ("노이즈 및 그레인", "Noise & Grain"),
            Mosaic | Posterize => ("스타일화", "Stylize"),
            HorizontalFlip | VerticalFlip | Transform => ("변형", "Transform"),
            LensDistortion | Mirror => ("왜곡", "Distort"),
            DropShadow => ("원근", "Perspective"),
            Crop | CameraBlur | EdgeFeather | LinearWipe => return ("레거시", "비디오 효과", "Video Effects"),
            Amplify | DynamicsProcessing | HardLimiter | ChannelMixer | ChannelVolume | SingleBandCompressor
            | DeEsser => ("진폭 및 압축", "1"),
            Delay | MultitapDelay => ("지연 및 에코", "2"),
            Bandpass | Bass | Highpass | Lowpass | SimpleNotch | SimpleEq | Treble | GraphicEq10 | ParametricEq => {
                ("필터 및 EQ", "3")
            }
            Flanger => ("변조", "4"),
            DeHummer | DeNoise => ("노이즈 감소/복원", "5"),
            StudioReverb | ConvolutionReverb => ("잔향", "6"),
            FillLeft | FillRight | SwapChannels | InvertAudio => ("특수", "7"),
            StereoExpander | StereoWidth => ("스테레오 이미지", "8"),
            PitchShifter => ("시간 및 피치", "9"),
            Mute | Balance => ("", "z"),
        };
        // 오디오 효과의 폴더는 FilmCraft의 정의 순서로 놓는다(영어 이름 대신 그 순번으로 정렬한다).
        (
            if self.is_audio() {
                "오디오 효과"
            } else {
                "비디오 효과"
            },
            ko,
            en,
        )
    }

    /// 매개변수들(효과 컨트롤에 보이는 순서, [`Fx::values`]의 순서). 이름·기본값·범위는 FilmCraft와 같다.
    pub fn params(self) -> &'static [Param] {
        use FxKind::*;
        match self {
            Levels => {
                const {
                    &[
                        number("(RGB) 입력 검정 레벨", 0, 0, 255, 0, ""),
                        number("(RGB) 입력 흰색 레벨", 255, 0, 255, 0, ""),
                        number("(RGB) 출력 검정 레벨", 0, 0, 255, 0, ""),
                        number("(RGB) 출력 흰색 레벨", 255, 0, 255, 0, ""),
                        soft(number("(RGB) 감마", 100, 10, 1000, 0, ""), 10, 300),
                    ]
                }
            }
            GaussianBlur => {
                const {
                    &[
                        soft(number("흐림 정도", 0, 0, 30_000, 1, ""), 0, 1000),
                        choice("흐림 방향", 0, &["가로 및 세로", "가로", "세로"]),
                        check("가장자리 픽셀 반복", false),
                    ]
                }
            }
            Sharpen => const { &[soft(number("선명하게 양", 0, 0, 4000, 0, ""), 0, 100)] },
            BrightnessContrast => {
                const {
                    &[
                        number("밝기", 0, -1000, 1000, 1, ""),
                        number("대비", 0, -1000, 1000, 1, ""),
                    ]
                }
            }
            Tint => {
                const {
                    &[
                        color("검정 매핑 대상", 0x00_0000),
                        color("흰색 매핑 대상", 0xFF_FFFF),
                        number("색조 입히기 양", 1000, 0, 1000, 1, PERCENT),
                    ]
                }
            }
            Vignette => {
                const {
                    &[
                        number("양", -500, -1000, 1000, 1, ""),
                        number("중간점", 500, 0, 1000, 1, PERCENT),
                        number("둥글기", 0, -1000, 1000, 1, ""),
                        number("페더", 500, 0, 1000, 1, PERCENT),
                        color("색상", 0x00_0000),
                    ]
                }
            }
            GammaCorrection => const { &[number("감마", 10, 1, 28, 0, "")] },
            Invert => {
                const {
                    &[
                        choice("채널", 0, &["RGB", "빨강", "초록", "파랑", "알파"]),
                        number("원본과 혼합", 0, 0, 1000, 1, PERCENT),
                    ]
                }
            }
            LumaKey => {
                const {
                    &[
                        number("임계값", 0, 0, 1000, 1, PERCENT),
                        number("차단", 0, 0, 1000, 1, PERCENT),
                        check("밝은 영역 키 아웃", false),
                    ]
                }
            }
            Noise => {
                const {
                    &[
                        number("노이즈 양", 0, 0, 1000, 1, PERCENT),
                        check("색상 노이즈 사용", true),
                        check("클리핑", true),
                        soft(number("그레인 크기", 1, 1, 10, 0, ""), 1, 6),
                    ]
                }
            }
            Mosaic => {
                const {
                    &[
                        soft(number("가로 블록", 10, 1, 4000, 0, ""), 1, 200),
                        soft(number("세로 블록", 10, 1, 4000, 0, ""), 1, 200),
                        check("선명한 색상", false),
                        number("부드러움", 0, 0, 1000, 1, PERCENT),
                    ]
                }
            }
            Posterize => const { &[soft(number("레벨", 7, 2, 255, 0, ""), 2, 32)] },
            Crop => {
                const {
                    &[
                        number("왼쪽", 0, 0, 1000, 1, PERCENT),
                        number("위쪽", 0, 0, 1000, 1, PERCENT),
                        number("오른쪽", 0, 0, 1000, 1, PERCENT),
                        number("아래쪽", 0, 0, 1000, 1, PERCENT),
                        check("확대/축소", false),
                        soft(number("가장자리 페더", 0, 0, 1000, 0, ""), 0, 100),
                    ]
                }
            }
            Amplify => const { &[soft(number("게인", 0, -960, 240, 1, DB), -240, 240)] },
            DynamicsProcessing => {
                const {
                    &[
                        number("임계값", -200, -600, 0, 1, DB),
                        number("비율", 40, 10, 300, 1, ":1"),
                        number("어택", 100, 1, 5000, 1, MS),
                        number("릴리스", 100, 1, 5000, 0, MS),
                    ]
                }
            }
            HardLimiter => {
                const {
                    &[
                        number("최대 진폭", -1, -300, 0, 1, DB),
                        number("입력 부스트", 0, -300, 300, 1, DB),
                        number("예측 시간", 70, 0, 300, 1, MS),
                        number("해제 시간", 100, 1, 1000, 0, MS),
                    ]
                }
            }
            Delay => {
                const {
                    &[
                        number("지연", 100, 0, 200, 2, " 초"),
                        number("피드백", 0, 0, 1000, 1, PERCENT),
                        number("믹스", 500, 0, 1000, 1, PERCENT),
                    ]
                }
            }
            Bandpass => {
                const {
                    &[
                        number("중앙", 1000, 20, 20_000, 0, HZ),
                        number("Q", 100, 10, 2000, 2, ""),
                    ]
                }
            }
            Bass | Treble => const { &[number("부스트", 0, -240, 240, 1, DB)] },
            Highpass => const { &[soft(number("차단", 80, 20, 20_000, 0, HZ), 20, 2000)] },
            Lowpass => const { &[soft(number("차단", 8000, 20, 20_000, 0, HZ), 500, 20_000)] },
            SimpleNotch => {
                const {
                    &[
                        number("중앙", 1000, 20, 20_000, 0, HZ),
                        number("Q", 100, 1, 1000, 1, ""),
                    ]
                }
            }
            SimpleEq => {
                const {
                    &[
                        number("중앙", 1000, 20, 20_000, 0, HZ),
                        number("Q", 100, 10, 2000, 2, ""),
                        number("부스트", 0, -240, 240, 1, DB),
                    ]
                }
            }
            StereoWidth => const { &[number("너비", 100, 0, 200, 0, PERCENT)] },
            Mute => const { &[check("음소거", false)] },
            DropShadow => {
                const {
                    &[
                        color("그림자 색상", 0x00_0000),
                        number("불투명도", 500, 0, 1000, 1, PERCENT),
                        soft(number("방향", 1350, -360_000, 360_000, 1, "°"), -3600, 3600),
                        soft(number("거리", 50, 0, 40_000, 1, ""), 0, 1200),
                        soft(number("부드러움", 0, 0, 10_000, 1, ""), 0, 2500),
                        check("그림자만", false),
                    ]
                }
            }
            LensDistortion => {
                const {
                    &[
                        number("곡률", 0, -1000, 1000, 1, ""),
                        number("세로 중심 이탈", 0, -1000, 1000, 1, ""),
                        number("가로 편심", 0, -1000, 1000, 1, ""),
                    ]
                }
            }
            CameraBlur => const { &[number("흐림 비율", 0, 0, 1000, 1, "")] },
            EdgeFeather => const { &[number("양", 0, 0, 100, 0, "")] },
            LinearWipe => {
                const {
                    &[
                        number("전환 완료", 0, 0, 1000, 1, PERCENT),
                        soft(number("와이프 각도", 900, -360_000, 360_000, 1, "°"), -3600, 3600),
                        soft(number("페더", 0, 0, 40_000, 1, ""), 0, 4000),
                    ]
                }
            }
            ChannelMixer => {
                const {
                    &[
                        number("왼쪽 - 왼쪽", 100, -100, 100, 0, PERCENT),
                        number("왼쪽 - 오른쪽", 0, -100, 100, 0, PERCENT),
                        check("왼쪽 반전", false),
                        number("오른쪽 - 왼쪽", 0, -100, 100, 0, PERCENT),
                        number("오른쪽 - 오른쪽", 100, -100, 100, 0, PERCENT),
                        check("오른쪽 반전", false),
                    ]
                }
            }
            ChannelVolume => {
                const {
                    &[
                        soft(number("왼쪽", 0, -960, 240, 1, DB), -600, 60),
                        soft(number("오른쪽", 0, -960, 240, 1, DB), -600, 60),
                    ]
                }
            }
            MultitapDelay => {
                const {
                    &[
                        number("지연 1", 2500, 10, 40_000, 1, MS),
                        number("피드백 1", 0, 0, 95, 0, PERCENT),
                        number("레벨 1", -60, -960, 0, 1, DB),
                        number("지연 2", 5000, 10, 40_000, 1, MS),
                        number("피드백 2", 0, 0, 95, 0, PERCENT),
                        number("레벨 2", -90, -960, 0, 1, DB),
                        number("지연 3", 7500, 10, 40_000, 1, MS),
                        number("피드백 3", 0, 0, 95, 0, PERCENT),
                        number("레벨 3", -120, -960, 0, 1, DB),
                        number("지연 4", 10_000, 10, 40_000, 1, MS),
                        number("피드백 4", 0, 0, 95, 0, PERCENT),
                        number("레벨 4", -150, -960, 0, 1, DB),
                        number("믹스", 50, 0, 100, 0, PERCENT),
                    ]
                }
            }
            GraphicEq10 => {
                const {
                    &[
                        number("31.5 Hz", 0, -240, 240, 1, DB),
                        number("63 Hz", 0, -240, 240, 1, DB),
                        number("125 Hz", 0, -240, 240, 1, DB),
                        number("250 Hz", 0, -240, 240, 1, DB),
                        number("500 Hz", 0, -240, 240, 1, DB),
                        number("1 kHz", 0, -240, 240, 1, DB),
                        number("2 kHz", 0, -240, 240, 1, DB),
                        number("4 kHz", 0, -240, 240, 1, DB),
                        number("8 kHz", 0, -240, 240, 1, DB),
                        number("16 kHz", 0, -240, 240, 1, DB),
                        number("마스터 게인", 0, -240, 240, 1, DB),
                    ]
                }
            }
            Flanger => {
                const {
                    &[
                        number("초기 지연", 10, 1, 200, 1, MS),
                        number("최종 지연", 50, 1, 200, 1, MS),
                        number("스테레오 위상", 90, 0, 180, 0, "°"),
                        number("피드백", 50, -100, 100, 0, PERCENT),
                        number("변조 속도", 50, 1, 1000, 2, HZ),
                        check("반전됨", false),
                        check("특수 효과", false),
                        check("사인파", true),
                        number("믹스", 50, 0, 100, 0, PERCENT),
                    ]
                }
            }
            DeHummer => {
                const {
                    &[
                        choice("주파수", 1, &["50 Hz", "60 Hz"]),
                        number("게인", -400, -800, 0, 1, DB),
                        number("배음 수", 5, 1, 10, 0, ""),
                        number("Q", 30, 1, 100, 0, ""),
                    ]
                }
            }
            DeNoise => const { &[number("양", 400, 0, 1000, 1, PERCENT)] },
            StereoExpander => {
                const {
                    &[
                        number("센터 채널 팬", 0, -100, 100, 0, ""),
                        number("스테레오 확장", 100, 0, 300, 0, PERCENT),
                    ]
                }
            }
            PitchShifter => const { &[number("반음", 0, -12, 12, 0, ""), number("센트", 0, -100, 100, 0, "")] },
            Balance => const { &[number("밸런스", 0, -1000, 1000, 1, "")] },
            ColorGrading => {
                const {
                    &[
                        check("기본 보정", true),
                        lut("입력 LUT"),
                        number("색온도", 0, -1000, 1000, 1, ""),
                        number("색조", 0, -1000, 1000, 1, ""),
                        number("노출", 0, -50, 50, 1, ""),
                        number("대비", 0, -1000, 1000, 1, ""),
                        number("밝은 영역", 0, -1000, 1000, 1, ""),
                        number("어두운 영역", 0, -1000, 1000, 1, ""),
                        number("흰색", 0, -1000, 1000, 1, ""),
                        number("검정", 0, -1000, 1000, 1, ""),
                        number("채도", 1000, 0, 2000, 1, ""),
                        check("크리에이티브", true),
                        choice("룩", 0, grading::LOOKS),
                        lut("룩 LUT"),
                        number("강도", 1000, 0, 2000, 1, ""),
                        number("바랜 필름", 0, 0, 1000, 1, ""),
                        number("선명하게", 0, -1000, 1000, 1, ""),
                        number("활기", 0, -1000, 1000, 1, ""),
                        number("채도", 1000, 0, 2000, 1, ""),
                        color("그림자 색조", 0x80_8080),
                        color("밝은 영역 색조", 0x80_8080),
                        check("곡선", true),
                        curve("루마 곡선", false),
                        curve("빨강 곡선", false),
                        curve("녹색 곡선", false),
                        curve("파랑 곡선", false),
                        curve("색조 대 채도", true),
                        curve("색조 대 색조", true),
                        curve("색조 대 휘도", true),
                        curve("휘도 대 채도", true),
                        curve("채도 대 채도", true),
                        check("색상 휠 및 일치", true),
                        wheel("어두운 영역"),
                        number("어두운 영역 밝기", 0, -1000, 1000, 1, ""),
                        wheel("중간 톤"),
                        number("중간 톤 밝기", 0, -1000, 1000, 1, ""),
                        wheel("밝은 영역"),
                        number("밝은 영역 밝기", 0, -1000, 1000, 1, ""),
                        check("HSL 보조 사용", false),
                        number("색조 중심", 0, 0, 360, 0, "°"),
                        number("색조 범위", 30, 1, 180, 0, "°"),
                        number("채도 최소", 10, 0, 100, 0, ""),
                        number("휘도 최소", 5, 0, 100, 0, ""),
                        number("휘도 최대", 95, 0, 100, 0, ""),
                        number("부드럽게", 200, 0, 1000, 1, ""),
                        choice("마스크 표시", 0, grading::MASK_VIEWS),
                        number("노이즈 제거", 0, 0, 1000, 1, ""),
                        number("흐림", 0, 0, 1000, 1, ""),
                        number("색온도", 0, -1000, 1000, 1, ""),
                        number("색조", 0, -1000, 1000, 1, ""),
                        number("채도", 1000, 0, 2000, 1, ""),
                        number("색조 이동", 0, -1800, 1800, 1, "°"),
                        check("비네트", true),
                        number("양", 0, -50, 50, 1, ""),
                        number("중간점", 500, 0, 1000, 1, ""),
                        number("둥글기", 0, -1000, 1000, 1, ""),
                        number("페더", 500, 0, 1000, 1, ""),
                    ]
                }
            }
            UltraKey => {
                const {
                    &[
                        color("키 색상", 0x00_CC33),
                        choice("출력", 0, &["합성", "알파 채널", "색상 채널"]),
                        choice("설정", 0, ultra_key::SETTINGS),
                        number("투명도", 450, 0, 1000, 1, ""),
                        number("밝은 영역", 100, 0, 1000, 1, ""),
                        number("그림자", 500, 0, 1000, 1, ""),
                        number("허용치", 500, 0, 1000, 1, ""),
                        number("페데스탈", 100, 0, 1000, 1, ""),
                        number("초크", 0, 0, 1000, 1, ""),
                        number("부드럽게", 0, 0, 1000, 1, ""),
                        number("대비", 0, 0, 1000, 1, ""),
                        number("중간점", 500, 0, 1000, 1, ""),
                        number("번짐", 500, 0, 1000, 1, ""),
                        number("채도 감소", 250, 0, 1000, 1, ""),
                        number("범위", 500, 0, 1000, 1, ""),
                        number("루마", 500, 0, 1000, 1, ""),
                        number("채도", 1000, 0, 2000, 1, ""),
                        angle("색조"),
                        number("휘도", 1000, 0, 2000, 1, ""),
                    ]
                }
            }
            ColorKey => {
                const {
                    &[
                        color("키 색상", 0x00_00FF),
                        number("색상 허용치", 0, 0, 255, 0, ""),
                        // FilmCraft도 읽지 않는 값이다(맞춰 둘 뿐이다).
                        number("가장자리 얇게", 0, -5, 5, 0, ""),
                        number("가장자리 페더", 0, 0, 500, 1, ""),
                    ]
                }
            }
            Transform => {
                const {
                    &[
                        point("기준점 X", 5000),
                        point("기준점 Y", 5000),
                        point("위치 X", 5000),
                        point("위치 Y", 5000),
                        check("균일 비율", true),
                        soft(number("비율 높이", 1000, 0, 100_000, 1, ""), 0, 6000),
                        soft(number("비율 너비", 1000, 0, 100_000, 1, ""), 0, 6000),
                        number("기울이기", 0, -700, 700, 1, ""),
                        angle("기울이기 축"),
                        angle("회전"),
                        number("불투명도", 1000, 0, 1000, 1, ""),
                        // 셔터 각도는 키프레임이 있어야 듣는다(FilmCraft도 값이 그대로면 흐림이 없다).
                        check("효과 셔터 각도 사용", false),
                        number("셔터 각도", 1800, 0, 3600, 1, ""),
                    ]
                }
            }
            Mirror => {
                const {
                    &[
                        point("반사 중심 X", 5000),
                        point("반사 중심 Y", 5000),
                        angle("반사 각도"),
                    ]
                }
            }
            DirectionalBlur => const { &[angle("방향"), soft(number("흐림 길이", 0, 0, 10_000, 1, ""), 0, 200)] },
            UnsharpMask => {
                const {
                    &[
                        number("수량", 50, 0, 500, 0, ""),
                        number("반경", 10, 1, 2500, 1, ""),
                        number("임계값", 0, 0, 255, 0, ""),
                    ]
                }
            }
            ProcAmp => {
                const {
                    &[
                        number("밝기", 0, -1000, 1000, 1, ""),
                        number("대비", 1000, 0, 2000, 1, ""),
                        angle("색조"),
                        number("채도", 1000, 0, 2000, 1, ""),
                    ]
                }
            }
            RoundedCrop => {
                const {
                    &[
                        number("왼쪽", 0, 0, 1000, 1, PERCENT),
                        number("위쪽", 0, 0, 1000, 1, PERCENT),
                        number("오른쪽", 0, 0, 1000, 1, PERCENT),
                        number("아래쪽", 0, 0, 1000, 1, PERCENT),
                        soft(number("둥글기", 400, 0, 20_000, 1, ""), 0, 4000),
                        soft(number("페더", 0, 0, 5000, 1, ""), 0, 1000),
                        soft(number("테두리 너비", 0, 0, 5000, 1, ""), 0, 1000),
                        color("테두리 색상", 0xFF_FFFF),
                    ]
                }
            }
            ParametricEq => {
                const SLOPES: &[&str] = &["12 dB/oct", "24 dB/oct", "36 dB/oct", "48 dB/oct"];
                // 밴드마다 켬, 주파수, 게인, Q(이름, 주파수, Q × 100).
                macro_rules! bands {
                    ($(($name:literal, $freq:expr, $q:expr)),*) => {
                        const {
                            &[
                                number("마스터 게인", 0, -300, 300, 1, DB),
                                check("하이 패스 켬", false),
                                number("하이 패스 주파수", 30, 10, 20_000, 0, HZ),
                                choice("하이 패스 기울기", 0, SLOPES),
                                $(
                                    check(concat!($name, " 켬"), true),
                                    number(concat!($name, " 주파수"), $freq, 20, 20_000, 0, HZ),
                                    number(concat!($name, " 게인"), 0, -300, 300, 1, DB),
                                    number(concat!($name, " Q"), $q, 10, 3000, 2, ""),
                                )*
                                check("로우 패스 켬", false),
                                number("로우 패스 주파수", 18_000, 20, 22_000, 0, HZ),
                                choice("로우 패스 기울기", 0, SLOPES),
                            ]
                        }
                    };
                }
                bands!(
                    ("로우 셸프", 100, 71),
                    ("밴드 1", 200, 100),
                    ("밴드 2", 500, 100),
                    ("밴드 3", 1000, 100),
                    ("밴드 4", 2000, 100),
                    ("밴드 5", 5000, 100),
                    ("하이 셸프", 8000, 71)
                )
            }
            SingleBandCompressor => {
                const {
                    &[
                        number("임계값", -200, -600, 0, 1, DB),
                        number("비율", 40, 10, 300, 1, ":1"),
                        number("어택", 100, 1, 3000, 1, MS),
                        number("릴리스", 1000, 10, 30_000, 1, MS),
                        number("출력 게인", 0, -300, 300, 1, DB),
                    ]
                }
            }
            DeEsser => {
                const {
                    &[
                        number("주파수", 6000, 2000, 12_000, 0, HZ),
                        number("임계값", -120, -400, 0, 1, DB),
                        number("최대 감소량", 80, 0, 240, 1, DB),
                    ]
                }
            }
            StudioReverb => {
                const {
                    &[
                        number("공간 크기", 500, 0, 1000, 1, PERCENT),
                        number("감쇠", 500, 0, 1000, 1, PERCENT),
                        number("고주파 감쇠", 500, 0, 1000, 1, PERCENT),
                        number("드라이", 900, 0, 1000, 1, PERCENT),
                        number("웻", 350, 0, 1000, 1, PERCENT),
                    ]
                }
            }
            ConvolutionReverb => {
                const {
                    &[
                        choice(
                            "임펄스",
                            1,
                            &[
                                "작은 방",
                                "중형 룸",
                                "대형 홀",
                                "대성당",
                                "플레이트",
                                "앰비언스",
                                "보컬 부스",
                            ],
                        ),
                        number("믹스", 30, 0, 100, 0, PERCENT),
                        number("공간 크기", 100, 10, 100, 0, PERCENT),
                        number("저역 감쇠", 10, 10, 1000, 0, HZ),
                        number("고역 감쇠", 20_000, 1000, 20_000, 0, HZ),
                        number("프리딜레이", 0, 0, 5000, 1, MS),
                        number("너비", 100, 0, 100, 0, PERCENT),
                        number("게인", 0, -240, 120, 1, DB),
                    ]
                }
            }
            BlackAndWhite | HorizontalFlip | VerticalFlip | FillLeft | FillRight | SwapChannels | InvertAudio => &[],
        }
    }
}

/// 클립에 적용한 효과 하나.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Fx {
    pub kind: FxKind,
    /// fx 단추: 끄면 값은 남고 적용되지 않는다.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub enabled: bool,
    /// 매개변수 값([`FxKind::params`]의 순서). 모자라는 뒤쪽은 기본값이다.
    pub values: Vec<i32>,
    /// 숫자가 아닌 매개변수 값(곡선, 휠, LUT): 매개변수 자리마다. 없으면 기본값이다.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extras: BTreeMap<usize, Extra>,
}

fn on() -> bool {
    true
}

fn is_on(enabled: &bool) -> bool {
    *enabled
}

impl Fx {
    /// 기본값의 효과.
    pub fn new(kind: FxKind) -> Self {
        Self {
            kind,
            enabled: true,
            values: kind.params().iter().map(|p| p.default).collect(),
            extras: BTreeMap::new(),
        }
    }

    /// `index`번째 곡선 매개변수의 점들(0–[`CURVE_ONE`]). 값이 없으면 0–1 곡선은 대각선, 색조 곡선은 비어 있다.
    pub fn curve(&self, index: usize) -> Vec<(i32, i32)> {
        match (self.extras.get(&index), self.kind.params().get(index).map(|p| p.form)) {
            (Some(Extra::Curve(points)), _) => points.clone(),
            (_, Some(Form::Curve { hue: false })) => vec![(0, 0), (CURVE_ONE, CURVE_ONE)],
            _ => Vec::new(),
        }
    }

    /// `index`번째 휠 매개변수의 점(0.001 단위). 값이 없으면 가운데.
    pub fn point(&self, index: usize) -> (i32, i32) {
        match self.extras.get(&index) {
            Some(Extra::Point(x, y)) => (*x, *y),
            _ => (0, 0),
        }
    }

    /// `index`번째 LUT 매개변수: (이름, .cube 내용). 없으면 `None`.
    pub fn lut(&self, index: usize) -> Option<(&str, &str)> {
        match self.extras.get(&index) {
            Some(Extra::Lut { name, text }) => Some((name, text)),
            _ => None,
        }
    }

    /// `index`번째 매개변수의 값(저장한 값이 없으면 기본값).
    pub fn value(&self, index: usize) -> i32 {
        let param = &self.kind.params()[index];
        self.values.get(index).map_or(param.default, |v| param.clamp(*v))
    }

    /// `index`번째 숫자 매개변수의 실제 값.
    pub fn real(&self, index: usize) -> f64 {
        self.kind.params()[index].real(self.value(index))
    }

    /// 화면을 다 가리던 그림이 이 효과 뒤에도 다 가리는지(투명한 곳을 만들지 않는지).
    pub fn keeps_cover(&self) -> bool {
        match self.kind {
            // 확대/축소면 남은 부분이 화면을 채운다.
            FxKind::Crop => (0..4).all(|i| self.value(i) == 0) || self.value(4) == 1,
            FxKind::LumaKey => false,
            FxKind::DropShadow => self.value(5) == 0,
            // 렌즈 왜곡은 그림 밖을 읽는 곳이 투명해진다.
            FxKind::LensDistortion => (0..3).all(|i| self.value(i) == 0),
            FxKind::EdgeFeather => self.value(0) == 0,
            FxKind::LinearWipe => self.value(0) == 0,
            FxKind::Invert => self.value(0) != 4,
            // 가장자리 픽셀을 반복하지 않으면 가장자리가 투명하게 번진다.
            FxKind::GaussianBlur => self.value(0) == 0 || self.value(2) == 1,
            // 합성일 때만 키 색이 투명해진다.
            FxKind::UltraKey => self.value(1) != 0,
            FxKind::ColorKey => false,
            // 둥글기 0, 페더 0, 테두리 0으로 하나도 자르지 않을 때만.
            FxKind::RoundedCrop => (0..7).all(|i| self.value(i) == 0),
            // 기울이지 않고 돌리지 않아, 옮기고 늘린 그림이 화면을 다 덮을 때만(돌리면 화면 비율에 달렸다).
            FxKind::Transform => {
                let sh = self.real(5) / 100.0;
                let sw = if self.value(4) == 1 { sh } else { self.real(6) / 100.0 };
                let covers = |position: f64, anchor: f64, s: f64| {
                    position - anchor * s <= 0.0 && position + (100.0 - anchor) * s >= 100.0
                };
                self.value(10) == 1000
                    && self.value(7) == 0
                    && self.value(9) % 3600 == 0
                    && covers(self.real(2), self.real(0), sw)
                    && covers(self.real(3), self.real(1), sh)
            }
            // 반사가 그림 안에서 읽을 때만(축에 나란한 각도).
            FxKind::Mirror => match self.value(2).rem_euclid(3600) {
                0 => self.value(0) >= 5000,
                1800 => self.value(0) <= 5000,
                900 => self.value(1) >= 5000,
                2700 => self.value(1) <= 5000,
                _ => false,
            },
            _ => true,
        }
    }

    /// 모든 매개변수가 기본값인지.
    pub fn is_default(&self) -> bool {
        let params = self.kind.params();
        (0..params.len()).all(|i| self.value(i) == params[i].default) && self.extras.is_empty()
    }
}

impl Clip {
    /// 켜져 있는 효과들(적용 순서).
    pub fn active_fx(&self) -> Vec<Fx> {
        self.fx.iter().filter(|f| f.enabled).cloned().collect()
    }
}

impl Sequence {
    /// 잠기지 않은 트랙의 클립.
    pub(crate) fn fx_target(&mut self, clip: ClipId) -> Result<&mut Clip, EditError> {
        let track = self.clip(clip).ok_or(EditError::ClipNotFound(clip))?.0.id;
        self.unlocked(track)?;
        self.track_mut(track)
            .and_then(|t| t.clip_mut(clip))
            .ok_or(EditError::ClipNotFound(clip))
    }

    /// 고른 클립들 가운데 효과의 종류에 맞는 클립(비디오 효과는 영상 클립, 오디오 효과는 소리 클립)마다 효과를
    /// 목록 끝에 더한다. 같은 효과를 다시 적용하면 하나 더 쌓인다. 잠긴 트랙의 클립은 건너뛴다. 맞는 클립이
    /// 없으면 거부한다.
    pub fn apply_fx(&mut self, clips: &[ClipId], kind: FxKind) -> Result<(), EditError> {
        let targets: Vec<ClipId> = clips
            .iter()
            .copied()
            .filter(|id| self.clip(*id).is_some_and(|(t, _)| t.kind == kind.track() && !t.locked))
            .collect();
        if targets.is_empty() {
            return Err(EditError::NoClipForEffect);
        }
        for id in targets {
            self.fx_target(id)?.fx.push(Fx::new(kind));
        }
        Ok(())
    }

    /// 클립의 `index`번째 효과.
    fn fx_mut(&mut self, clip: ClipId, index: usize) -> Result<&mut Fx, EditError> {
        self.fx_target(clip)?.fx.get_mut(index).ok_or(EditError::NoEffect)
    }

    /// 효과의 매개변수 값을 바꾼다(범위 안으로 맞춘다). 울트라 키의 설정을 바꾸면 그 설정의 값들을 쓴다(FilmCraft와
    /// 같다).
    pub fn set_fx(&mut self, clip: ClipId, index: usize, values: &[i32]) -> Result<(), EditError> {
        let fx = self.fx_mut(clip, index)?;
        let params = fx.kind.params();
        let mut fitted: Vec<i32> = (0..params.len())
            .map(|i| params[i].clamp(values.get(i).copied().unwrap_or(params[i].default)))
            .collect();
        let now: Vec<i32> = (0..params.len()).map(|i| fx.value(i)).collect();
        if fx.kind == FxKind::UltraKey
            && fitted[ultra_key::SETTING] != now[ultra_key::SETTING]
            && let Some(row) = ultra_key::preset(fitted[ultra_key::SETTING])
        {
            fitted[ultra_key::PRESET_FIRST..ultra_key::PRESET_FIRST + row.len()].copy_from_slice(&row);
        }
        if fitted == now {
            return Err(EditError::Unchanged);
        }
        fx.values = fitted;
        Ok(())
    }

    /// 효과의 곡선·휠·LUT 매개변수 하나를 바꾼다(`None`이면 기본값으로). 맞지 않는 값은 거부한다.
    pub fn set_fx_extra(
        &mut self,
        clip: ClipId,
        index: usize,
        param: usize,
        extra: Option<Extra>,
    ) -> Result<(), EditError> {
        let fx = self.fx_mut(clip, index)?;
        let form = fx.kind.params().get(param).map(|p| p.form).ok_or(EditError::NoEffect)?;
        let extra = match (form, extra) {
            (_, None) => None,
            (Form::Curve { .. }, Some(Extra::Curve(points))) => Some(Extra::Curve(
                points
                    .into_iter()
                    .map(|(x, y)| (x.clamp(0, CURVE_ONE), y.clamp(0, CURVE_ONE)))
                    .collect(),
            )),
            (Form::Wheel, Some(Extra::Point(x, y))) => {
                // 단위 원 안으로.
                let len = (f64::from(x).hypot(f64::from(y)) / f64::from(WHEEL_ONE)).max(1.0);
                Some(Extra::Point(
                    (f64::from(x) / len).round() as i32,
                    (f64::from(y) / len).round() as i32,
                ))
            }
            (Form::Lut, Some(Extra::Lut { name, text })) if text.len() <= LUT_MAX_BYTES => {
                Some(Extra::Lut { name, text })
            }
            _ => return Err(EditError::NoEffect),
        };
        // 기본값과 같으면 지운다(곡선은 대각선·빈 곡선, 휠은 가운데).
        let default = |e: &Extra| match e {
            Extra::Point(0, 0) => true,
            Extra::Curve(points) => match form {
                Form::Curve { hue: true } => points.is_empty(),
                _ => *points == [(0, 0), (CURVE_ONE, CURVE_ONE)],
            },
            _ => false,
        };
        let extra = extra.filter(|e| !default(e));
        if fx.extras.get(&param) == extra.as_ref() {
            return Err(EditError::Unchanged);
        }
        match extra {
            Some(e) => fx.extras.insert(param, e),
            None => fx.extras.remove(&param),
        };
        Ok(())
    }

    /// 효과를 켜거나 끈다(fx 단추).
    pub fn toggle_fx(&mut self, clip: ClipId, index: usize) -> Result<(), EditError> {
        let fx = self.fx_mut(clip, index)?;
        fx.enabled = !fx.enabled;
        Ok(())
    }

    /// 효과를 지운다.
    pub fn remove_fx(&mut self, clip: ClipId, index: usize) -> Result<(), EditError> {
        let target = self.fx_target(clip)?;
        if index >= target.fx.len() {
            return Err(EditError::NoEffect);
        }
        target.fx.remove(index);
        Ok(())
    }
}
