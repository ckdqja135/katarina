//! 클립에 적용하는 효과: 효과 패널의 비디오 효과와 오디오 효과(FilmCraft `crates/project/src/effect.rs`,
//! 프리미어의 표준 효과).
//!
//! 고정 효과(모션·불투명도·볼륨, [`crate::Effects`])와 달리 클립마다 여러 개를 차례로 쌓는다. 영상 클립에는
//! 비디오 효과가, 소리 클립에는 오디오 효과가 놓인다. 효과는 목록 순서대로 적용되고, 그 뒤에 고정 효과가
//! 적용된다(효과를 건 그림을 옮기고 키우고 투명하게 한다. 소리는 효과 뒤에 볼륨이 듣는다).
//!
//! 매개변수는 정수로 둔다([`Form::Number`]는 소수 자릿수만큼 10을 곱한 값). 정확히 같은지 비교할 수 있어
//! 렌더 계획이 같은 효과의 구간을 합치고, 저장한 값이 그대로 돌아온다.
//!
//! 숫자·색 매개변수(오디오의 음소거는 확인란도)는 키프레임을 가질 수 있다([`Fx::keys`], FilmCraft와 같은 규칙).
//! 시계는 렌더가 프레임마다 따르는 매개변수에만 보인다([`FxKind::animates`]).

use std::collections::BTreeMap;

use katarina_i18n::tn;
use serde::{Deserialize, Serialize};

use crate::edit::EditError;
use crate::effects::Keyframe;
use crate::keyframe::Interp;
use crate::model::ClipId;
use crate::time::{SeqFrame, Tick};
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
    /// 한 줄 글자([`Fx::text`]). 처음에는 `default`다.
    Text { default: &'static str },
}

/// 숫자로 담지 못하는 매개변수 값(곡선, 휠, LUT, 글자).
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Extra {
    /// 곡선의 점 (x, y), 0–10000(1이 10000), 더한 순서대로.
    Curve(Vec<(i32, i32)>),
    /// 휠의 점 (x, y), 0.001 단위, 단위 원 안.
    Point(i32, i32),
    /// LUT 파일: 이름과 내용(.cube). 프로젝트에 내용을 담아 파일을 옮겨도 그대로다.
    Lut { name: String, text: String },
    /// 글자.
    Text(String),
}

/// 곡선 점의 단위(1이 이것).
pub const CURVE_ONE: i32 = 10_000;
/// 휠 점의 단위(1이 이것).
pub const WHEEL_ONE: i32 = 1000;
/// 프로젝트에 담을 수 있는 LUT 파일의 최대 크기(바이트).
pub const LUT_MAX_BYTES: usize = 16 * 1024 * 1024;
/// 글자 매개변수의 최대 길이(바이트).
pub const TEXT_MAX_BYTES: usize = 4096;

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
            Form::Curve { .. } | Form::Wheel | Form::Lut | Form::Text { .. } => 0,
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

const fn text(name: &'static str, default: &'static str) -> Param {
    Param {
        name,
        default: 0,
        form: Form::Text { default },
    }
}

/// 색 보정 효과([`FxKind::ColorGrading`]) 매개변수의 자리(FilmCraft `crates/project/src/effect.rs`의 `lumetri`와
/// 같은 순서, HDR에서만 듣는 값은 뺐다).
pub mod grading {
    use katarina_i18n::tn;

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
        tn!("없음"),
        tn!("틸 & 오렌지"),
        tn!("따뜻한 필름"),
        tn!("차가운 파랑"),
        tn!("블리치 바이패스"),
        tn!("바랜 매트"),
        tn!("단색"),
        tn!("골든 아워"),
        tn!("야간"),
    ];
    /// 마스크 표시 메뉴.
    pub const MASK_VIEWS: &[&str] = &[tn!("끔"), tn!("색상/회색"), tn!("색상/검정"), tn!("흰색/검정")];
}

/// 울트라 키([`FxKind::UltraKey`])의 설정 메뉴와 그 값들(FilmCraft `ultra_key_setting`).
pub mod ultra_key {
    use katarina_i18n::tn;

    /// 설정 매개변수의 자리.
    pub const SETTING: usize = 2;
    /// 설정 메뉴. 마지막(사용자 정의)만 아래 매개변수 값을 그대로 쓴다.
    pub const SETTINGS: &[&str] = &[tn!("기본값"), tn!("느슨함"), tn!("강하게"), tn!("사용자 정의")];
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
/// 다른 비디오 트랙을 읽는 효과에서 트랙을 고르는 매개변수의 번호.
fn track_param(kind: FxKind) -> Option<usize> {
    match kind {
        FxKind::TrackMatteKey | FxKind::CompoundBlur => Some(0),
        FxKind::GradientWipeLegacy => Some(2),
        _ => None,
    }
}

/// 다른 비디오 트랙을 읽는 효과의 트랙 메뉴(FilmCraft `TRACK_CHOICES`): 없음, 비디오 1–8.
const TRACKS: &[&str] = &[
    tn!("없음"),
    tn!("비디오 1"),
    tn!("비디오 2"),
    tn!("비디오 3"),
    tn!("비디오 4"),
    tn!("비디오 5"),
    tn!("비디오 6"),
    tn!("비디오 7"),
    tn!("비디오 8"),
];
const DB: &str = " dB";
const HZ: &str = " Hz";
const MS: &str = " ms";
/// 확대·축소·이동·회전 효과의 이징 메뉴(FilmCraft `EASINGS`).
/// 조명 효과([`FxKind::LightingEffects`])의 조명 하나: 유형, 색상, 중앙 X·Y, 장반경, 단반경, 각도, 강도, 초점(FilmCraft는
/// 조명마다 묶음으로 두지만 여기는 이름 앞에 조명 번호를 붙여 늘어놓는다).
macro_rules! light {
    ($n:literal, $kind:literal) => {
        [
            choice(
                concat!("조명 ", $n, " 유형"),
                $kind,
                &[tn!("없음"), tn!("방향성"), tn!("무지향"), tn!("스포트라이트")],
            ),
            color(concat!("조명 ", $n, " 색상"), 0xFF_FFFF),
            point(concat!("조명 ", $n, " 중앙 X"), 5000),
            point(concat!("조명 ", $n, " 중앙 Y"), 5000),
            number(concat!("조명 ", $n, " 장반경"), 200, 0, 1000, 1, ""),
            number(concat!("조명 ", $n, " 단반경"), 200, 0, 1000, 1, ""),
            angle(concat!("조명 ", $n, " 각도")),
            number(concat!("조명 ", $n, " 강도"), 200, -1000, 1000, 1, ""),
            number(concat!("조명 ", $n, " 초점"), 500, 0, 1000, 1, ""),
        ]
    };
}

/// 조명 효과의 조명 하나가 쓰는 매개변수 수.
pub const LIGHT_PARAMS: usize = 9;
/// 조명 효과의 조명 수.
pub const LIGHTS: usize = 5;

/// 조명 효과의 매개변수: 조명 다섯(첫 조명만 스포트라이트), 앰비언스 조명 색상·강도, 표면 광택·재질, 노출, 돌출 높이,
/// 흰색이 높음.
const LIGHTING: [Param; LIGHTS * LIGHT_PARAMS + 7] = {
    let lights = [
        light!("1", 3),
        light!("2", 0),
        light!("3", 0),
        light!("4", 0),
        light!("5", 0),
    ];
    let shared = [
        color(tn!("앰비언스 조명 색상"), 0xFF_FFFF),
        number(tn!("앰비언스 강도"), 200, -1000, 1000, 1, ""),
        number(tn!("표면 광택"), 0, -1000, 1000, 1, ""),
        number(tn!("표면 재질"), 0, -1000, 1000, 1, ""),
        number(tn!("노출"), 0, -1000, 1000, 1, ""),
        number(tn!("돌출 높이"), 0, -1000, 1000, 1, ""),
        check(tn!("흰색이 높음"), true),
    ];
    let mut out = [check("", false); LIGHTS * LIGHT_PARAMS + 7];
    let mut i = 0;
    while i < LIGHTS * LIGHT_PARAMS {
        out[i] = lights[i / LIGHT_PARAMS][i % LIGHT_PARAMS];
        i += 1;
    }
    while i < out.len() {
        out[i] = shared[i - LIGHTS * LIGHT_PARAMS];
        i += 1;
    }
    out
};

const EASINGS: &[&str] = &[
    tn!("선형"),
    tn!("천천히 들어가기"),
    tn!("천천히 나오기"),
    tn!("천천히 시작 및 끝"),
];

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
    Extract,
    ChannelBlur,
    ReduceInterlaceFlicker,
    AscCdl,
    VideoLimiter,
    ChannelMix,
    ColorPass,
    ColorReplace,
    AlphaAdjust,
    LogoCutout,
    FindEdges,
    CineonConverter,
    ColorEmboss,
    LeaveColor,
    ChangeToColor,
    ColorBalance,
    ThreeWayColorCorrector,
    Median,
    Emboss,
    DirectionalBlurLegacy,
    GaussianBlurLegacy,
    MosaicLegacy,
    NoiseLegacy,
    CornerPin,
    Offset,
    Magnify,
    Twirl,
    Spherize,
    Basic3d,
    Rotate3d,
    Gradient,
    FourColorGradient,
    Ramp,
    FocusBlur,
    Spacer,
    Clone,
    Stroke,
    MagnifyLegacy,
    TwirlLegacy,
    CameraShake,
    Wiggle,
    Grow,
    Shrink,
    Move,
    Spin,
    WaveWarp,
    StrobeLight,
    PosterizeTime,
    RgbSplit,
    EchoGlow,
    EdgeGlow,
    Glint,
    LensFlare,
    LightLeaks,
    VolumetricRays,
    WonderGlow,
    BokehBlur,
    LongShadow,
    AlphaGlow,
    LightingEffects,
    SimpleText,
    MetadataBurnIn,
    ClipName,
    Timecode,
    TrackMatteKey,
    CompoundBlur,
    GradientWipeLegacy,
    Echo,
    WarpStabilizer,
    AutoReframe,
    AutoAlign,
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
    NotchFilter,
    Distortion,
    VocalEnhancer,
    ClickRemover,
    TubeCompressor,
    GraphicEq20,
    GraphicEq30,
    FftFilter,
    Volume,
    ChorusFlanger,
    Dynamics,
    MultibandCompressor,
    SurroundReverb,
    EnhanceSpeech,
}

impl FxKind {
    /// 모든 효과.
    pub const ALL: [FxKind; 147] = [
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
        FxKind::Extract,
        FxKind::ChannelBlur,
        FxKind::ReduceInterlaceFlicker,
        FxKind::AscCdl,
        FxKind::VideoLimiter,
        FxKind::ChannelMix,
        FxKind::ColorPass,
        FxKind::ColorReplace,
        FxKind::AlphaAdjust,
        FxKind::LogoCutout,
        FxKind::FindEdges,
        FxKind::CineonConverter,
        FxKind::ColorEmboss,
        FxKind::LeaveColor,
        FxKind::ChangeToColor,
        FxKind::ColorBalance,
        FxKind::ThreeWayColorCorrector,
        FxKind::Median,
        FxKind::Emboss,
        FxKind::DirectionalBlurLegacy,
        FxKind::GaussianBlurLegacy,
        FxKind::MosaicLegacy,
        FxKind::NoiseLegacy,
        FxKind::CornerPin,
        FxKind::Offset,
        FxKind::Magnify,
        FxKind::Twirl,
        FxKind::Spherize,
        FxKind::Basic3d,
        FxKind::Rotate3d,
        FxKind::Gradient,
        FxKind::FourColorGradient,
        FxKind::Ramp,
        FxKind::FocusBlur,
        FxKind::Spacer,
        FxKind::Clone,
        FxKind::Stroke,
        FxKind::MagnifyLegacy,
        FxKind::TwirlLegacy,
        FxKind::CameraShake,
        FxKind::Wiggle,
        FxKind::Grow,
        FxKind::Shrink,
        FxKind::Move,
        FxKind::Spin,
        FxKind::WaveWarp,
        FxKind::StrobeLight,
        FxKind::PosterizeTime,
        FxKind::RgbSplit,
        FxKind::EchoGlow,
        FxKind::EdgeGlow,
        FxKind::Glint,
        FxKind::LensFlare,
        FxKind::LightLeaks,
        FxKind::VolumetricRays,
        FxKind::WonderGlow,
        FxKind::BokehBlur,
        FxKind::LongShadow,
        FxKind::AlphaGlow,
        FxKind::LightingEffects,
        FxKind::SimpleText,
        FxKind::MetadataBurnIn,
        FxKind::ClipName,
        FxKind::Timecode,
        FxKind::TrackMatteKey,
        FxKind::CompoundBlur,
        FxKind::GradientWipeLegacy,
        FxKind::Echo,
        FxKind::WarpStabilizer,
        FxKind::AutoReframe,
        FxKind::AutoAlign,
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
        FxKind::NotchFilter,
        FxKind::Distortion,
        FxKind::VocalEnhancer,
        FxKind::ClickRemover,
        FxKind::TubeCompressor,
        FxKind::GraphicEq20,
        FxKind::GraphicEq30,
        FxKind::FftFilter,
        FxKind::Volume,
        FxKind::ChorusFlanger,
        FxKind::Dynamics,
        FxKind::MultibandCompressor,
        FxKind::SurroundReverb,
        FxKind::EnhanceSpeech,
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
            FxKind::Levels => tn!("레벨"),
            FxKind::GaussianBlur => tn!("가우시안 흐림"),
            FxKind::Sharpen => tn!("선명하게"),
            FxKind::BrightnessContrast => tn!("밝기 및 대비"),
            FxKind::Tint => tn!("색조"),
            FxKind::Vignette => tn!("비네트"),
            FxKind::BlackAndWhite => tn!("흑백"),
            FxKind::GammaCorrection => tn!("감마 보정"),
            FxKind::Invert | FxKind::InvertAudio => tn!("반전"),
            FxKind::LumaKey => tn!("루마 키"),
            FxKind::Noise => tn!("노이즈"),
            FxKind::Mosaic => tn!("모자이크"),
            FxKind::Posterize => tn!("포스터화"),
            FxKind::HorizontalFlip => tn!("가로 뒤집기"),
            FxKind::VerticalFlip => tn!("세로 뒤집기"),
            FxKind::Crop => tn!("자르기"),
            FxKind::DropShadow => tn!("그림자 효과"),
            FxKind::LensDistortion => tn!("렌즈 왜곡"),
            FxKind::CameraBlur => tn!("카메라 흐림"),
            FxKind::EdgeFeather => tn!("가장자리 페더"),
            FxKind::LinearWipe => tn!("선형 닦아내기(레거시)"),
            FxKind::ColorGrading => tn!("색 보정"),
            FxKind::UltraKey => tn!("울트라 키"),
            FxKind::ColorKey => tn!("색상 키"),
            FxKind::Transform => tn!("변형"),
            FxKind::Mirror => tn!("미러"),
            FxKind::DirectionalBlur => tn!("방향 흐림"),
            FxKind::UnsharpMask => tn!("언샤프 마스크"),
            FxKind::ProcAmp => "ProcAmp",
            FxKind::RoundedCrop => tn!("둥근 자르기"),
            // FilmCraft의 한국어 이름은 편집 명령(구간 삭제)과 같아 효과의 뜻으로 쓴다.
            FxKind::Extract => tn!("추출"),
            FxKind::ChannelBlur => tn!("채널 흐림"),
            FxKind::ReduceInterlaceFlicker => tn!("인터레이스 깜박임 줄이기"),
            FxKind::AscCdl => "ASC CDL",
            FxKind::VideoLimiter => tn!("비디오 리미터"),
            FxKind::ChannelMix => tn!("채널 혼합"),
            FxKind::ColorPass => tn!("색상 패스"),
            FxKind::ColorReplace => tn!("색상 바꾸기"),
            FxKind::AlphaAdjust => tn!("알파 조정"),
            FxKind::LogoCutout => tn!("로고 잘라내기"),
            FxKind::FindEdges => tn!("가장자리 찾기"),
            FxKind::CineonConverter => tn!("Cineon 변환기"),
            FxKind::ColorEmboss => tn!("색상 엠보스"),
            FxKind::LeaveColor => tn!("색상 유지"),
            FxKind::ChangeToColor => tn!("색상 변경"),
            FxKind::ColorBalance => tn!("색상 균형"),
            FxKind::ThreeWayColorCorrector => tn!("3방향 색상 교정기"),
            FxKind::Median => tn!("중앙값"),
            FxKind::Emboss => tn!("엠보스"),
            FxKind::DirectionalBlurLegacy => tn!("방향 흐림(레거시)"),
            FxKind::GaussianBlurLegacy => tn!("가우시안 흐림(레거시)"),
            FxKind::MosaicLegacy => tn!("모자이크(레거시)"),
            FxKind::NoiseLegacy => tn!("노이즈(레거시)"),
            FxKind::CornerPin => tn!("모서리 고정"),
            FxKind::Offset => tn!("오프셋"),
            FxKind::Magnify => tn!("돋보기"),
            FxKind::Twirl => tn!("소용돌이"),
            FxKind::Spherize => tn!("구형화"),
            FxKind::Basic3d => tn!("기본 3D"),
            FxKind::Rotate3d => tn!("3D 회전"),
            FxKind::Gradient => tn!("그레이디언트"),
            FxKind::FourColorGradient => tn!("4색 그라디언트"),
            FxKind::Ramp => tn!("램프"),
            FxKind::FocusBlur => tn!("초점 흐림"),
            FxKind::Spacer => tn!("스페이서"),
            FxKind::Clone => tn!("복제"),
            FxKind::Stroke => tn!("선"),
            FxKind::MagnifyLegacy => tn!("돋보기(레거시)"),
            FxKind::TwirlLegacy => tn!("소용돌이(레거시)"),
            FxKind::CameraShake => tn!("카메라 흔들림"),
            FxKind::Wiggle => tn!("흔들기"),
            FxKind::Grow => tn!("확대"),
            FxKind::Shrink => tn!("축소"),
            FxKind::Move => tn!("이동"),
            // FilmCraft의 이름이다(모션의 회전과 같은 말).
            FxKind::Spin => tn!("회전"),
            FxKind::WaveWarp => tn!("파동 왜곡"),
            FxKind::StrobeLight => tn!("스트로브 조명"),
            FxKind::PosterizeTime => tn!("시간 포스터화"),
            FxKind::RgbSplit => tn!("RGB 분할"),
            FxKind::EchoGlow => tn!("에코 광선"),
            FxKind::EdgeGlow => tn!("가장자리 광선"),
            FxKind::Glint => tn!("반짝임"),
            FxKind::LensFlare => tn!("렌즈 플레어"),
            FxKind::LightLeaks => tn!("라이트 릭"),
            FxKind::VolumetricRays => tn!("볼륨 광선"),
            FxKind::WonderGlow => tn!("원더 글로우"),
            FxKind::BokehBlur => tn!("보케 흐림"),
            FxKind::LongShadow => tn!("긴 그림자"),
            FxKind::AlphaGlow => tn!("알파 광선"),
            FxKind::LightingEffects => tn!("조명 효과"),
            FxKind::SimpleText => tn!("단순 텍스트"),
            FxKind::MetadataBurnIn => tn!("메타데이터 및 타임코드 번인"),
            FxKind::ClipName => tn!("클립 이름"),
            FxKind::Timecode => tn!("타임코드"),
            FxKind::TrackMatteKey => tn!("트랙 매트 키"),
            FxKind::CompoundBlur => tn!("복합 흐림"),
            FxKind::GradientWipeLegacy => tn!("그레이디언트 와이프(레거시)"),
            FxKind::Echo => tn!("에코"),
            FxKind::WarpStabilizer => tn!("워프 안정기"),
            FxKind::AutoReframe => tn!("자동 리프레임"),
            FxKind::AutoAlign => tn!("자동 정렬"),
            FxKind::NotchFilter => tn!("노치 필터"),
            FxKind::Distortion => tn!("왜곡"),
            FxKind::VocalEnhancer => tn!("보컬 향상"),
            FxKind::ClickRemover => tn!("자동 클릭 제거"),
            FxKind::TubeCompressor => tn!("진공관 모델 컴프레서"),
            FxKind::GraphicEq20 => tn!("그래픽 이퀄라이저(20밴드)"),
            FxKind::GraphicEq30 => tn!("그래픽 이퀄라이저(30밴드)"),
            FxKind::FftFilter => tn!("FFT 필터"),
            FxKind::Volume => tn!("볼륨"),
            FxKind::ChorusFlanger => tn!("코러스/플랜저"),
            FxKind::Dynamics => tn!("다이내믹"),
            FxKind::MultibandCompressor => tn!("멀티밴드 컴프레서"),
            FxKind::SurroundReverb => tn!("서라운드 리버브"),
            FxKind::EnhanceSpeech => tn!("음성 향상"),
            FxKind::ParametricEq => tn!("파라메트릭 이퀄라이저"),
            FxKind::SingleBandCompressor => tn!("단일 대역 컴프레서"),
            FxKind::DeEsser => tn!("디에서"),
            FxKind::StudioReverb => tn!("스튜디오 리버브"),
            FxKind::ConvolutionReverb => tn!("컨볼루션 리버브"),
            FxKind::Amplify => tn!("증폭"),
            FxKind::ChannelMixer => tn!("채널 믹서"),
            FxKind::ChannelVolume => tn!("채널 볼륨"),
            FxKind::MultitapDelay => tn!("멀티탭 딜레이"),
            FxKind::GraphicEq10 => tn!("그래픽 이퀄라이저(10밴드)"),
            FxKind::Flanger => tn!("플랜저"),
            FxKind::DeHummer => tn!("험 제거"),
            FxKind::DeNoise => tn!("노이즈 제거"),
            FxKind::StereoExpander => tn!("스테레오 확장기"),
            FxKind::PitchShifter => tn!("피치 시프터"),
            FxKind::Balance => tn!("밸런스"),
            FxKind::DynamicsProcessing => tn!("다이내믹 처리"),
            FxKind::HardLimiter => tn!("하드 리미터"),
            FxKind::Delay => tn!("지연"),
            FxKind::Bandpass => tn!("대역 통과"),
            FxKind::Bass => tn!("저음"),
            FxKind::Highpass => tn!("하이패스"),
            FxKind::Lowpass => tn!("로우패스"),
            FxKind::SimpleNotch => tn!("단순 노치 필터"),
            FxKind::SimpleEq => tn!("단순 파라메트릭 EQ"),
            FxKind::Treble => tn!("고음"),
            FxKind::FillLeft => tn!("왼쪽을 오른쪽으로 채우기"),
            FxKind::FillRight => tn!("오른쪽을 왼쪽으로 채우기"),
            FxKind::SwapChannels => tn!("채널 바꾸기"),
            FxKind::StereoWidth => tn!("스테레오 폭"),
            FxKind::Mute => tn!("음소거"),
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
            FxKind::Extract => "Extract",
            FxKind::ChannelBlur => "Channel Blur",
            FxKind::ReduceInterlaceFlicker => "Reduce Interlace Flicker",
            FxKind::AscCdl => "ASC CDL",
            FxKind::VideoLimiter => "Video Limiter",
            FxKind::ChannelMix => "Channel Mix",
            FxKind::ColorPass => "Color Pass",
            FxKind::ColorReplace => "Color Replace",
            FxKind::AlphaAdjust => "Alpha Adjust",
            FxKind::LogoCutout => "Logo Cutout",
            FxKind::FindEdges => "Find Edges",
            FxKind::CineonConverter => "Cineon Converter",
            FxKind::ColorEmboss => "Color Emboss",
            FxKind::LeaveColor => "Leave Color",
            FxKind::ChangeToColor => "Change to Color",
            FxKind::ColorBalance => "Color Balance",
            FxKind::ThreeWayColorCorrector => "Three-Way Color Corrector",
            FxKind::Median => "Median",
            FxKind::Emboss => "Emboss",
            FxKind::DirectionalBlurLegacy => "Directional Blur (Legacy)",
            FxKind::GaussianBlurLegacy => "Gaussian Blur (Legacy)",
            FxKind::MosaicLegacy => "Mosaic (Legacy)",
            FxKind::NoiseLegacy => "Noise (Legacy)",
            FxKind::CornerPin => "Corner Pin",
            FxKind::Offset => "Offset",
            FxKind::Magnify => "Magnify",
            FxKind::Twirl => "Twirl",
            FxKind::Spherize => "Spherize",
            FxKind::Basic3d => "Basic 3D",
            FxKind::Rotate3d => "3D Rotate",
            FxKind::Gradient => "Gradient",
            FxKind::FourColorGradient => "4-Color Gradient",
            FxKind::Ramp => "Ramp",
            FxKind::FocusBlur => "Focus Blur",
            FxKind::Spacer => "Spacer",
            FxKind::Clone => "Clone",
            FxKind::Stroke => "Stroke",
            FxKind::MagnifyLegacy => "Magnify (Legacy)",
            FxKind::TwirlLegacy => "Twirl (Legacy)",
            FxKind::CameraShake => "Camera Shake",
            FxKind::Wiggle => "Wiggle",
            FxKind::Grow => "Grow",
            FxKind::Shrink => "Shrink",
            FxKind::Move => "Move",
            FxKind::Spin => "Spin",
            FxKind::WaveWarp => "Wave Warp",
            FxKind::StrobeLight => "Strobe Light",
            FxKind::PosterizeTime => "Posterize Time",
            FxKind::RgbSplit => "RGB Split",
            FxKind::EchoGlow => "Echo Glow",
            FxKind::EdgeGlow => "Edge Glow",
            FxKind::Glint => "Glint",
            FxKind::LensFlare => "Lens Flare",
            FxKind::LightLeaks => "Light Leaks",
            FxKind::VolumetricRays => "Volumetric Rays",
            FxKind::WonderGlow => "Wonder Glow",
            FxKind::BokehBlur => "Bokeh Blur",
            FxKind::LongShadow => "Long Shadow",
            FxKind::AlphaGlow => "Alpha Glow",
            FxKind::LightingEffects => "Lighting Effects",
            FxKind::SimpleText => "Simple Text",
            FxKind::MetadataBurnIn => "Metadata & Timecode Burn-in",
            FxKind::ClipName => "Clip Name",
            FxKind::Timecode => "Timecode",
            FxKind::TrackMatteKey => "Track Matte Key",
            FxKind::CompoundBlur => "Compound Blur",
            FxKind::GradientWipeLegacy => "Gradient Wipe (Legacy)",
            FxKind::Echo => "Echo",
            FxKind::WarpStabilizer => "Warp Stabilizer",
            FxKind::AutoReframe => "Auto Reframe",
            FxKind::AutoAlign => "Auto Align",
            FxKind::NotchFilter => "Notch Filter",
            FxKind::Distortion => "Distortion",
            FxKind::VocalEnhancer => "Vocal Enhancer",
            FxKind::ClickRemover => "Automatic Click Remover",
            FxKind::TubeCompressor => "Tube-modeled Compressor",
            FxKind::GraphicEq20 => "Graphic Equalizer (20 Bands)",
            FxKind::GraphicEq30 => "Graphic Equalizer (30 Bands)",
            FxKind::FftFilter => "FFT Filter",
            FxKind::Volume => "Volume",
            FxKind::ChorusFlanger => "Chorus/Flanger",
            FxKind::Dynamics => "Dynamics",
            FxKind::MultibandCompressor => "Multiband Compressor",
            FxKind::SurroundReverb => "Surround Reverb",
            FxKind::EnhanceSpeech => "Enhance Speech",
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
    /// 폴더에 바로 놓인다. 자르기는 FilmCraft처럼 레거시 ▸ 비디오 효과에 있다. 사용 안 함(Obsolete)은 옛 프로젝트를
    /// 위해 남은 효과들이고 비디오 효과의 맨 끝에 놓인다.
    pub fn folder(self) -> (&'static str, &'static str, &'static str) {
        use FxKind::*;
        let (ko, en) = match self {
            Levels | ProcAmp | Extract | LightingEffects => (tn!("조정"), "Adjust"),
            GaussianBlur
            | Sharpen
            | DirectionalBlur
            | UnsharpMask
            | ChannelBlur
            | ReduceInterlaceFlicker
            | FocusBlur
            | BokehBlur
            | CompoundBlur => (tn!("흐림 및 선명"), "Blur & Sharpen"),
            BrightnessContrast | Tint | Vignette | ColorGrading | AscCdl | VideoLimiter => {
                (tn!("색상 보정"), "Color Correction")
            }
            BlackAndWhite | GammaCorrection | Invert | RoundedCrop | ChannelMix | ColorPass | ColorReplace => {
                (tn!("이미지 컨트롤"), "Image Control")
            }
            LumaKey | UltraKey | ColorKey | AlphaAdjust | LogoCutout | TrackMatteKey => (tn!("키잉"), "Keying"),
            Noise => (tn!("노이즈 및 그레인"), "Noise & Grain"),
            Mosaic | Posterize | FindEdges | ColorEmboss | StrobeLight => (tn!("스타일화"), "Stylize"),
            HorizontalFlip | VerticalFlip | Transform | Offset | Rotate3d | Spacer | CameraShake | Wiggle | Grow
            | Shrink | Move | Spin | AutoReframe => (tn!("변형"), "Transform"),
            LensDistortion | Mirror | CornerPin | Magnify | Twirl | Spherize | WaveWarp | WarpStabilizer => {
                (tn!("왜곡"), "Distort")
            }
            PosterizeTime => (tn!("시간"), "Time"),
            RgbSplit | EchoGlow | EdgeGlow | Glint | LensFlare | LightLeaks | VolumetricRays | WonderGlow => {
                (tn!("조명 및 글로우"), "Lights & Glows")
            }
            DropShadow | Basic3d | LongShadow => (tn!("원근"), "Perspective"),
            Gradient | FourColorGradient => (tn!("생성"), "Generate"),
            CineonConverter | Clone | Stroke | SimpleText | AutoAlign => (tn!("유틸리티"), "Utility"),
            MetadataBurnIn => (tn!("비디오"), "Video"),
            LeaveColor
            | ChangeToColor
            | ColorBalance
            | ThreeWayColorCorrector
            | Median
            | Emboss
            | ClipName
            | Timecode
            | Echo => (tn!("사용 안 함"), "Obsolete"),
            Crop
            | CameraBlur
            | EdgeFeather
            | LinearWipe
            | DirectionalBlurLegacy
            | GaussianBlurLegacy
            | MosaicLegacy
            | NoiseLegacy
            | MagnifyLegacy
            | TwirlLegacy
            | Ramp
            | AlphaGlow
            | GradientWipeLegacy => return (tn!("레거시"), tn!("비디오 효과"), "Video Effects"),
            Amplify | DynamicsProcessing | HardLimiter | ChannelMixer | ChannelVolume | SingleBandCompressor
            | DeEsser | TubeCompressor | Dynamics | MultibandCompressor => (tn!("진폭 및 압축"), "1"),
            Delay | MultitapDelay => (tn!("지연 및 에코"), "2"),
            Bandpass | Bass | Highpass | Lowpass | SimpleNotch | SimpleEq | Treble | GraphicEq10 | ParametricEq
            | NotchFilter | GraphicEq20 | GraphicEq30 | FftFilter => (tn!("필터 및 EQ"), "3"),
            Flanger | ChorusFlanger => (tn!("변조"), "4"),
            DeHummer | DeNoise | ClickRemover | EnhanceSpeech => (tn!("노이즈 감소/복원"), "5"),
            StudioReverb | ConvolutionReverb | SurroundReverb => (tn!("잔향"), "6"),
            FillLeft | FillRight | SwapChannels | InvertAudio | Distortion | VocalEnhancer => (tn!("특수"), "7"),
            StereoExpander | StereoWidth => (tn!("스테레오 이미지"), "8"),
            PitchShifter => (tn!("시간 및 피치"), "9"),
            Mute | Balance | Volume => ("", "z"),
        };
        // 오디오 효과의 폴더는 FilmCraft의 정의 순서로 놓는다(영어 이름 대신 그 순번으로 정렬한다).
        (
            if self.is_audio() {
                tn!("오디오 효과")
            } else {
                tn!("비디오 효과")
            },
            ko,
            en,
        )
    }

    /// 매개변수들(효과 컨트롤에 보이는 순서, [`Fx::values`]의 순서). 이름·기본값·범위는 FilmCraft와 같다.
    /// `param`번째 매개변수에 시계(키프레임)를 켤 수 있는지: FilmCraft가 움직이는 매개변수(숫자·색, 음소거의
    /// 확인란) 가운데 렌더가 프레임마다 따르는 것(`katarina-media`의 `fx/follow.rs`). 나머지는 늘려 간다.
    pub fn animates(self, param: usize) -> bool {
        use FxKind::*;
        match self {
            GaussianBlur | GaussianBlurLegacy | Noise | NoiseLegacy | Posterize => param == 0,
            BrightnessContrast | ProcAmp | MosaicLegacy => param < 2,
            Tint => param < 3,
            // 선명한 색상(확인란)은 빼고.
            Mosaic => matches!(param, 0 | 1 | 3),
            // 감마는 빼고.
            Levels => param < 4,
            Amplify | Mute | Bass | Treble | Highpass | Lowpass | Balance => param == 0,
            Bandpass | SimpleNotch | ChannelVolume => param < 2,
            SimpleEq => param < 3,
            // 바이패스(확인란)는 빼고.
            Volume => param == 1,
            GraphicEq10 => param < 11,
            GraphicEq20 => param < 21,
            GraphicEq30 => param < 31,
            // 마스터 게인, 패스 주파수, 밴드의 주파수·게인·Q(켜기와 기울기는 빼고).
            ParametricEq => matches!(param, 0 | 2 | 33) || ((4..32).contains(&param) && !(param - 4).is_multiple_of(4)),
            Invert => param == 1,
            GammaCorrection => param == 0,
            SingleBandCompressor => param < 5,
            // 예측 시간은 고정이다.
            HardLimiter => matches!(param, 0 | 1 | 3),
            _ => false,
        }
    }

    pub fn params(self) -> &'static [Param] {
        use FxKind::*;
        match self {
            Levels => {
                const {
                    &[
                        number(tn!("(RGB) 입력 검정 레벨"), 0, 0, 255, 0, ""),
                        number(tn!("(RGB) 입력 흰색 레벨"), 255, 0, 255, 0, ""),
                        number(tn!("(RGB) 출력 검정 레벨"), 0, 0, 255, 0, ""),
                        number(tn!("(RGB) 출력 흰색 레벨"), 255, 0, 255, 0, ""),
                        soft(number(tn!("(RGB) 감마"), 100, 10, 1000, 0, ""), 10, 300),
                    ]
                }
            }
            GaussianBlur => {
                const {
                    &[
                        soft(number(tn!("흐림 정도"), 0, 0, 30_000, 1, ""), 0, 1000),
                        choice(tn!("흐림 방향"), 0, &[tn!("가로 및 세로"), tn!("가로"), tn!("세로")]),
                        check(tn!("가장자리 픽셀 반복"), false),
                    ]
                }
            }
            Sharpen => const { &[soft(number(tn!("선명하게 양"), 0, 0, 4000, 0, ""), 0, 100)] },
            BrightnessContrast => {
                const {
                    &[
                        number(tn!("밝기"), 0, -1000, 1000, 1, ""),
                        number(tn!("대비"), 0, -1000, 1000, 1, ""),
                    ]
                }
            }
            Tint => {
                const {
                    &[
                        color(tn!("검정 매핑 대상"), 0x00_0000),
                        color(tn!("흰색 매핑 대상"), 0xFF_FFFF),
                        number(tn!("색조 입히기 양"), 1000, 0, 1000, 1, PERCENT),
                    ]
                }
            }
            Vignette => {
                const {
                    &[
                        number(tn!("양"), -500, -1000, 1000, 1, ""),
                        number(tn!("중간점"), 500, 0, 1000, 1, PERCENT),
                        number(tn!("둥글기"), 0, -1000, 1000, 1, ""),
                        number(tn!("페더"), 500, 0, 1000, 1, PERCENT),
                        color(tn!("색상"), 0x00_0000),
                    ]
                }
            }
            GammaCorrection => const { &[number(tn!("감마"), 10, 1, 28, 0, "")] },
            Invert => {
                const {
                    &[
                        choice(
                            tn!("채널"),
                            0,
                            &["RGB", tn!("빨강"), tn!("초록"), tn!("파랑"), tn!("알파")],
                        ),
                        number(tn!("원본과 혼합"), 0, 0, 1000, 1, PERCENT),
                    ]
                }
            }
            LumaKey => {
                const {
                    &[
                        number(tn!("임계값"), 0, 0, 1000, 1, PERCENT),
                        number(tn!("차단"), 0, 0, 1000, 1, PERCENT),
                        check(tn!("밝은 영역 키 아웃"), false),
                    ]
                }
            }
            Noise => {
                const {
                    &[
                        number(tn!("노이즈 양"), 0, 0, 1000, 1, PERCENT),
                        check(tn!("색상 노이즈 사용"), true),
                        check(tn!("클리핑"), true),
                        soft(number(tn!("그레인 크기"), 1, 1, 10, 0, ""), 1, 6),
                    ]
                }
            }
            Mosaic => {
                const {
                    &[
                        soft(number(tn!("가로 블록"), 10, 1, 4000, 0, ""), 1, 200),
                        soft(number(tn!("세로 블록"), 10, 1, 4000, 0, ""), 1, 200),
                        check(tn!("선명한 색상"), false),
                        number(tn!("부드러움"), 0, 0, 1000, 1, PERCENT),
                    ]
                }
            }
            Posterize => const { &[soft(number(tn!("레벨"), 7, 2, 255, 0, ""), 2, 32)] },
            Crop => {
                const {
                    &[
                        number(tn!("왼쪽"), 0, 0, 1000, 1, PERCENT),
                        number(tn!("위쪽"), 0, 0, 1000, 1, PERCENT),
                        number(tn!("오른쪽"), 0, 0, 1000, 1, PERCENT),
                        number(tn!("아래쪽"), 0, 0, 1000, 1, PERCENT),
                        check(tn!("확대/축소"), false),
                        soft(number(tn!("가장자리 페더"), 0, 0, 1000, 0, ""), 0, 100),
                    ]
                }
            }
            Amplify => const { &[soft(number(tn!("게인"), 0, -960, 240, 1, DB), -240, 240)] },
            DynamicsProcessing => {
                const {
                    &[
                        number(tn!("임계값"), -200, -600, 0, 1, DB),
                        number(tn!("비율"), 40, 10, 300, 1, ":1"),
                        number(tn!("어택"), 100, 1, 5000, 1, MS),
                        number(tn!("릴리스"), 100, 1, 5000, 0, MS),
                    ]
                }
            }
            HardLimiter => {
                const {
                    &[
                        number(tn!("최대 진폭"), -1, -300, 0, 1, DB),
                        number(tn!("입력 부스트"), 0, -300, 300, 1, DB),
                        number(tn!("예측 시간"), 70, 0, 300, 1, MS),
                        number(tn!("해제 시간"), 100, 1, 1000, 0, MS),
                    ]
                }
            }
            Delay => {
                const {
                    &[
                        number(tn!("지연"), 100, 0, 200, 2, tn!(" 초")),
                        number(tn!("피드백"), 0, 0, 1000, 1, PERCENT),
                        number(tn!("믹스"), 500, 0, 1000, 1, PERCENT),
                    ]
                }
            }
            Bandpass => {
                const {
                    &[
                        number(tn!("중앙"), 1000, 20, 20_000, 0, HZ),
                        number("Q", 100, 10, 2000, 2, ""),
                    ]
                }
            }
            Bass | Treble => const { &[number(tn!("부스트"), 0, -240, 240, 1, DB)] },
            Highpass => const { &[soft(number(tn!("차단"), 80, 20, 20_000, 0, HZ), 20, 2000)] },
            Lowpass => const { &[soft(number(tn!("차단"), 8000, 20, 20_000, 0, HZ), 500, 20_000)] },
            SimpleNotch => {
                const {
                    &[
                        number(tn!("중앙"), 1000, 20, 20_000, 0, HZ),
                        number("Q", 100, 1, 1000, 1, ""),
                    ]
                }
            }
            SimpleEq => {
                const {
                    &[
                        number(tn!("중앙"), 1000, 20, 20_000, 0, HZ),
                        number("Q", 100, 10, 2000, 2, ""),
                        number(tn!("부스트"), 0, -240, 240, 1, DB),
                    ]
                }
            }
            StereoWidth => const { &[number(tn!("너비"), 100, 0, 200, 0, PERCENT)] },
            Mute => const { &[check(tn!("음소거"), false)] },
            DropShadow => {
                const {
                    &[
                        color(tn!("그림자 색상"), 0x00_0000),
                        number(tn!("불투명도"), 500, 0, 1000, 1, PERCENT),
                        soft(number(tn!("방향"), 1350, -360_000, 360_000, 1, "°"), -3600, 3600),
                        soft(number(tn!("거리"), 50, 0, 40_000, 1, ""), 0, 1200),
                        soft(number(tn!("부드러움"), 0, 0, 10_000, 1, ""), 0, 2500),
                        check(tn!("그림자만"), false),
                    ]
                }
            }
            LensDistortion => {
                const {
                    &[
                        number(tn!("곡률"), 0, -1000, 1000, 1, ""),
                        number(tn!("세로 중심 이탈"), 0, -1000, 1000, 1, ""),
                        number(tn!("가로 편심"), 0, -1000, 1000, 1, ""),
                    ]
                }
            }
            CameraBlur => const { &[number(tn!("흐림 비율"), 0, 0, 1000, 1, "")] },
            EdgeFeather => const { &[number(tn!("양"), 0, 0, 100, 0, "")] },
            LinearWipe => {
                const {
                    &[
                        number(tn!("전환 완료"), 0, 0, 1000, 1, PERCENT),
                        soft(number(tn!("와이프 각도"), 900, -360_000, 360_000, 1, "°"), -3600, 3600),
                        soft(number(tn!("페더"), 0, 0, 40_000, 1, ""), 0, 4000),
                    ]
                }
            }
            ChannelMixer => {
                const {
                    &[
                        number(tn!("왼쪽 - 왼쪽"), 100, -100, 100, 0, PERCENT),
                        number(tn!("왼쪽 - 오른쪽"), 0, -100, 100, 0, PERCENT),
                        check(tn!("왼쪽 반전"), false),
                        number(tn!("오른쪽 - 왼쪽"), 0, -100, 100, 0, PERCENT),
                        number(tn!("오른쪽 - 오른쪽"), 100, -100, 100, 0, PERCENT),
                        check(tn!("오른쪽 반전"), false),
                    ]
                }
            }
            ChannelVolume => {
                const {
                    &[
                        soft(number(tn!("왼쪽"), 0, -960, 240, 1, DB), -600, 60),
                        soft(number(tn!("오른쪽"), 0, -960, 240, 1, DB), -600, 60),
                    ]
                }
            }
            MultitapDelay => {
                const {
                    &[
                        number(tn!("지연 1"), 2500, 10, 40_000, 1, MS),
                        number(tn!("피드백 1"), 0, 0, 95, 0, PERCENT),
                        number(tn!("레벨 1"), -60, -960, 0, 1, DB),
                        number(tn!("지연 2"), 5000, 10, 40_000, 1, MS),
                        number(tn!("피드백 2"), 0, 0, 95, 0, PERCENT),
                        number(tn!("레벨 2"), -90, -960, 0, 1, DB),
                        number(tn!("지연 3"), 7500, 10, 40_000, 1, MS),
                        number(tn!("피드백 3"), 0, 0, 95, 0, PERCENT),
                        number(tn!("레벨 3"), -120, -960, 0, 1, DB),
                        number(tn!("지연 4"), 10_000, 10, 40_000, 1, MS),
                        number(tn!("피드백 4"), 0, 0, 95, 0, PERCENT),
                        number(tn!("레벨 4"), -150, -960, 0, 1, DB),
                        number(tn!("믹스"), 50, 0, 100, 0, PERCENT),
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
                        number(tn!("마스터 게인"), 0, -240, 240, 1, DB),
                    ]
                }
            }
            Flanger => {
                const {
                    &[
                        number(tn!("초기 지연"), 10, 1, 200, 1, MS),
                        number(tn!("최종 지연"), 50, 1, 200, 1, MS),
                        number(tn!("스테레오 위상"), 90, 0, 180, 0, "°"),
                        number(tn!("피드백"), 50, -100, 100, 0, PERCENT),
                        number(tn!("변조 속도"), 50, 1, 1000, 2, HZ),
                        check(tn!("반전됨"), false),
                        check(tn!("특수 효과"), false),
                        check(tn!("사인파"), true),
                        number(tn!("믹스"), 50, 0, 100, 0, PERCENT),
                    ]
                }
            }
            DeHummer => {
                const {
                    &[
                        choice(tn!("주파수"), 1, &["50 Hz", "60 Hz"]),
                        number(tn!("게인"), -400, -800, 0, 1, DB),
                        number(tn!("배음 수"), 5, 1, 10, 0, ""),
                        number("Q", 30, 1, 100, 0, ""),
                    ]
                }
            }
            DeNoise => const { &[number(tn!("양"), 400, 0, 1000, 1, PERCENT)] },
            StereoExpander => {
                const {
                    &[
                        number(tn!("센터 채널 팬"), 0, -100, 100, 0, ""),
                        number(tn!("스테레오 확장"), 100, 0, 300, 0, PERCENT),
                    ]
                }
            }
            PitchShifter => {
                const {
                    &[
                        number(tn!("반음"), 0, -12, 12, 0, ""),
                        number(tn!("센트"), 0, -100, 100, 0, ""),
                    ]
                }
            }
            Balance => const { &[number(tn!("밸런스"), 0, -1000, 1000, 1, "")] },
            ColorGrading => {
                const {
                    &[
                        check(tn!("기본 보정"), true),
                        lut(tn!("입력 LUT")),
                        number(tn!("색온도"), 0, -1000, 1000, 1, ""),
                        number(tn!("색조"), 0, -1000, 1000, 1, ""),
                        number(tn!("노출"), 0, -50, 50, 1, ""),
                        number(tn!("대비"), 0, -1000, 1000, 1, ""),
                        number(tn!("밝은 영역"), 0, -1000, 1000, 1, ""),
                        number(tn!("어두운 영역"), 0, -1000, 1000, 1, ""),
                        number(tn!("흰색"), 0, -1000, 1000, 1, ""),
                        number(tn!("검정"), 0, -1000, 1000, 1, ""),
                        number(tn!("채도"), 1000, 0, 2000, 1, ""),
                        check(tn!("크리에이티브"), true),
                        choice(tn!("룩"), 0, grading::LOOKS),
                        lut(tn!("룩 LUT")),
                        number(tn!("강도"), 1000, 0, 2000, 1, ""),
                        number(tn!("바랜 필름"), 0, 0, 1000, 1, ""),
                        number(tn!("선명하게"), 0, -1000, 1000, 1, ""),
                        number(tn!("활기"), 0, -1000, 1000, 1, ""),
                        number(tn!("채도"), 1000, 0, 2000, 1, ""),
                        color(tn!("그림자 색조"), 0x80_8080),
                        color(tn!("밝은 영역 색조"), 0x80_8080),
                        check(tn!("곡선"), true),
                        curve(tn!("루마 곡선"), false),
                        curve(tn!("빨강 곡선"), false),
                        curve(tn!("녹색 곡선"), false),
                        curve(tn!("파랑 곡선"), false),
                        curve(tn!("색조 대 채도"), true),
                        curve(tn!("색조 대 색조"), true),
                        curve(tn!("색조 대 휘도"), true),
                        curve(tn!("휘도 대 채도"), true),
                        curve(tn!("채도 대 채도"), true),
                        check(tn!("색상 휠 및 일치"), true),
                        wheel(tn!("어두운 영역")),
                        number(tn!("어두운 영역 밝기"), 0, -1000, 1000, 1, ""),
                        wheel(tn!("중간 톤")),
                        number(tn!("중간 톤 밝기"), 0, -1000, 1000, 1, ""),
                        wheel(tn!("밝은 영역")),
                        number(tn!("밝은 영역 밝기"), 0, -1000, 1000, 1, ""),
                        check(tn!("HSL 보조 사용"), false),
                        number(tn!("색조 중심"), 0, 0, 360, 0, "°"),
                        number(tn!("색조 범위"), 30, 1, 180, 0, "°"),
                        number(tn!("채도 최소"), 10, 0, 100, 0, ""),
                        number(tn!("휘도 최소"), 5, 0, 100, 0, ""),
                        number(tn!("휘도 최대"), 95, 0, 100, 0, ""),
                        number(tn!("부드럽게"), 200, 0, 1000, 1, ""),
                        choice(tn!("마스크 표시"), 0, grading::MASK_VIEWS),
                        number(tn!("노이즈 제거"), 0, 0, 1000, 1, ""),
                        number(tn!("흐림"), 0, 0, 1000, 1, ""),
                        number(tn!("색온도"), 0, -1000, 1000, 1, ""),
                        number(tn!("색조"), 0, -1000, 1000, 1, ""),
                        number(tn!("채도"), 1000, 0, 2000, 1, ""),
                        number(tn!("색조 이동"), 0, -1800, 1800, 1, "°"),
                        check(tn!("비네트"), true),
                        number(tn!("양"), 0, -50, 50, 1, ""),
                        number(tn!("중간점"), 500, 0, 1000, 1, ""),
                        number(tn!("둥글기"), 0, -1000, 1000, 1, ""),
                        number(tn!("페더"), 500, 0, 1000, 1, ""),
                    ]
                }
            }
            UltraKey => {
                const {
                    &[
                        color(tn!("키 색상"), 0x00_CC33),
                        choice(tn!("출력"), 0, &[tn!("합성"), tn!("알파 채널"), tn!("색상 채널")]),
                        choice(tn!("설정"), 0, ultra_key::SETTINGS),
                        number(tn!("투명도"), 450, 0, 1000, 1, ""),
                        number(tn!("밝은 영역"), 100, 0, 1000, 1, ""),
                        number(tn!("그림자"), 500, 0, 1000, 1, ""),
                        number(tn!("허용치"), 500, 0, 1000, 1, ""),
                        number(tn!("페데스탈"), 100, 0, 1000, 1, ""),
                        number(tn!("초크"), 0, 0, 1000, 1, ""),
                        number(tn!("부드럽게"), 0, 0, 1000, 1, ""),
                        number(tn!("대비"), 0, 0, 1000, 1, ""),
                        number(tn!("중간점"), 500, 0, 1000, 1, ""),
                        number(tn!("번짐"), 500, 0, 1000, 1, ""),
                        number(tn!("채도 감소"), 250, 0, 1000, 1, ""),
                        number(tn!("범위"), 500, 0, 1000, 1, ""),
                        number(tn!("루마"), 500, 0, 1000, 1, ""),
                        number(tn!("채도"), 1000, 0, 2000, 1, ""),
                        angle(tn!("색조")),
                        number(tn!("휘도"), 1000, 0, 2000, 1, ""),
                    ]
                }
            }
            ColorKey => {
                const {
                    &[
                        color(tn!("키 색상"), 0x00_00FF),
                        number(tn!("색상 허용치"), 0, 0, 255, 0, ""),
                        // FilmCraft도 읽지 않는 값이다(맞춰 둘 뿐이다).
                        number(tn!("가장자리 얇게"), 0, -5, 5, 0, ""),
                        number(tn!("가장자리 페더"), 0, 0, 500, 1, ""),
                    ]
                }
            }
            Transform => {
                const {
                    &[
                        point(tn!("기준점 X"), 5000),
                        point(tn!("기준점 Y"), 5000),
                        point(tn!("위치 X"), 5000),
                        point(tn!("위치 Y"), 5000),
                        check(tn!("균일 비율"), true),
                        soft(number(tn!("비율 높이"), 1000, 0, 100_000, 1, ""), 0, 6000),
                        soft(number(tn!("비율 너비"), 1000, 0, 100_000, 1, ""), 0, 6000),
                        number(tn!("기울이기"), 0, -700, 700, 1, ""),
                        angle(tn!("기울이기 축")),
                        angle(tn!("회전")),
                        number(tn!("불투명도"), 1000, 0, 1000, 1, ""),
                        // 셔터 각도는 키프레임이 있어야 듣는다(FilmCraft도 값이 그대로면 흐림이 없다).
                        check(tn!("효과 셔터 각도 사용"), false),
                        number(tn!("셔터 각도"), 1800, 0, 3600, 1, ""),
                    ]
                }
            }
            Mirror => {
                const {
                    &[
                        point(tn!("반사 중심 X"), 5000),
                        point(tn!("반사 중심 Y"), 5000),
                        angle(tn!("반사 각도")),
                    ]
                }
            }
            DirectionalBlur | DirectionalBlurLegacy => {
                const {
                    &[
                        angle(tn!("방향")),
                        soft(number(tn!("흐림 길이"), 0, 0, 10_000, 1, ""), 0, 200),
                    ]
                }
            }
            UnsharpMask => {
                const {
                    &[
                        number(tn!("수량"), 50, 0, 500, 0, ""),
                        number(tn!("반경"), 10, 1, 2500, 1, ""),
                        number(tn!("임계값"), 0, 0, 255, 0, ""),
                    ]
                }
            }
            ProcAmp => {
                const {
                    &[
                        number(tn!("밝기"), 0, -1000, 1000, 1, ""),
                        number(tn!("대비"), 1000, 0, 2000, 1, ""),
                        angle(tn!("색조")),
                        number(tn!("채도"), 1000, 0, 2000, 1, ""),
                    ]
                }
            }
            RoundedCrop => {
                const {
                    &[
                        number(tn!("왼쪽"), 0, 0, 1000, 1, PERCENT),
                        number(tn!("위쪽"), 0, 0, 1000, 1, PERCENT),
                        number(tn!("오른쪽"), 0, 0, 1000, 1, PERCENT),
                        number(tn!("아래쪽"), 0, 0, 1000, 1, PERCENT),
                        soft(number(tn!("둥글기"), 400, 0, 20_000, 1, ""), 0, 4000),
                        soft(number(tn!("페더"), 0, 0, 5000, 1, ""), 0, 1000),
                        soft(number(tn!("테두리 너비"), 0, 0, 5000, 1, ""), 0, 1000),
                        color(tn!("테두리 색상"), 0xFF_FFFF),
                    ]
                }
            }
            ParametricEq => {
                const SLOPES: &[&str] = &["12 dB/oct", "24 dB/oct", "36 dB/oct", "48 dB/oct"];
                // 밴드마다 켬, 주파수, 게인, Q(이름, 주파수, Q × 100).
                macro_rules! bands {
                    ($(($name:expr, $freq:expr, $q:expr)),*) => {
                        const {
                            &[
                                number(tn!("마스터 게인"), 0, -300, 300, 1, DB),
                                check(tn!("하이 패스 켬"), false),
                                number(tn!("하이 패스 주파수"), 30, 10, 20_000, 0, HZ),
                                choice(tn!("하이 패스 기울기"), 0, SLOPES),
                                $(
                                    check(concat!($name, " 켬"), true),
                                    number(concat!($name, " 주파수"), $freq, 20, 20_000, 0, HZ),
                                    number(concat!($name, " 게인"), 0, -300, 300, 1, DB),
                                    number(concat!($name, " Q"), $q, 10, 3000, 2, ""),
                                )*
                                check(tn!("로우 패스 켬"), false),
                                number(tn!("로우 패스 주파수"), 18_000, 20, 22_000, 0, HZ),
                                choice(tn!("로우 패스 기울기"), 0, SLOPES),
                            ]
                        }
                    };
                }
                bands!(
                    (tn!("로우 셸프"), 100, 71),
                    (tn!("밴드 1"), 200, 100),
                    (tn!("밴드 2"), 500, 100),
                    (tn!("밴드 3"), 1000, 100),
                    (tn!("밴드 4"), 2000, 100),
                    (tn!("밴드 5"), 5000, 100),
                    (tn!("하이 셸프"), 8000, 71)
                )
            }
            SingleBandCompressor => {
                const {
                    &[
                        number(tn!("임계값"), -200, -600, 0, 1, DB),
                        number(tn!("비율"), 40, 10, 300, 1, ":1"),
                        number(tn!("어택"), 100, 1, 3000, 1, MS),
                        number(tn!("릴리스"), 1000, 10, 30_000, 1, MS),
                        number(tn!("출력 게인"), 0, -300, 300, 1, DB),
                    ]
                }
            }
            DeEsser => {
                const {
                    &[
                        number(tn!("주파수"), 6000, 2000, 12_000, 0, HZ),
                        number(tn!("임계값"), -120, -400, 0, 1, DB),
                        number(tn!("최대 감소량"), 80, 0, 240, 1, DB),
                    ]
                }
            }
            StudioReverb => {
                const {
                    &[
                        number(tn!("공간 크기"), 500, 0, 1000, 1, PERCENT),
                        number(tn!("감쇠"), 500, 0, 1000, 1, PERCENT),
                        number(tn!("고주파 감쇠"), 500, 0, 1000, 1, PERCENT),
                        number(tn!("드라이"), 900, 0, 1000, 1, PERCENT),
                        number(tn!("웻"), 350, 0, 1000, 1, PERCENT),
                    ]
                }
            }
            ConvolutionReverb => {
                const {
                    &[
                        choice(
                            tn!("임펄스"),
                            1,
                            &[
                                tn!("작은 방"),
                                tn!("중형 룸"),
                                tn!("대형 홀"),
                                tn!("대성당"),
                                tn!("플레이트"),
                                tn!("앰비언스"),
                                tn!("보컬 부스"),
                            ],
                        ),
                        number(tn!("믹스"), 30, 0, 100, 0, PERCENT),
                        number(tn!("공간 크기"), 100, 10, 100, 0, PERCENT),
                        number(tn!("저역 감쇠"), 10, 10, 1000, 0, HZ),
                        number(tn!("고역 감쇠"), 20_000, 1000, 20_000, 0, HZ),
                        number(tn!("프리딜레이"), 0, 0, 5000, 1, MS),
                        number(tn!("너비"), 100, 0, 100, 0, PERCENT),
                        number(tn!("게인"), 0, -240, 120, 1, DB),
                    ]
                }
            }
            Extract => {
                const {
                    &[
                        number(tn!("검정 입력 레벨"), 0, 0, 255, 0, ""),
                        number(tn!("흰색 입력 레벨"), 255, 0, 255, 0, ""),
                        number(tn!("부드러움"), 0, 0, 1000, 1, ""),
                        check(tn!("반전"), false),
                    ]
                }
            }
            ChannelBlur => {
                const {
                    &[
                        soft(number(tn!("빨강 흐림"), 0, 0, 10_000, 1, ""), 0, 1000),
                        soft(number(tn!("녹색 흐림"), 0, 0, 10_000, 1, ""), 0, 1000),
                        soft(number(tn!("파랑 흐림"), 0, 0, 10_000, 1, ""), 0, 1000),
                        soft(number(tn!("알파 흐림"), 0, 0, 10_000, 1, ""), 0, 1000),
                        check(tn!("가장자리 픽셀 반복"), false),
                        choice(tn!("흐림 방향"), 0, &[tn!("가로 및 세로"), tn!("가로"), tn!("세로")]),
                    ]
                }
            }
            ReduceInterlaceFlicker => const { &[number(tn!("부드러움"), 0, 0, 1000, 2, "")] },
            AscCdl => {
                const {
                    &[
                        soft(number(tn!("빨강 기울기"), 1000, 0, 10_000, 3, ""), 0, 4000),
                        number(tn!("빨강 오프셋"), 0, -1000, 1000, 3, ""),
                        soft(number(tn!("빨강 파워"), 1000, 0, 10_000, 3, ""), 0, 4000),
                        soft(number(tn!("녹색 기울기"), 1000, 0, 10_000, 3, ""), 0, 4000),
                        number(tn!("녹색 오프셋"), 0, -1000, 1000, 3, ""),
                        soft(number(tn!("녹색 파워"), 1000, 0, 10_000, 3, ""), 0, 4000),
                        soft(number(tn!("파랑 기울기"), 1000, 0, 10_000, 3, ""), 0, 4000),
                        number(tn!("파랑 오프셋"), 0, -1000, 1000, 3, ""),
                        soft(number(tn!("파랑 파워"), 1000, 0, 10_000, 3, ""), 0, 4000),
                        soft(number(tn!("채도"), 1000, 0, 10_000, 3, ""), 0, 4000),
                    ]
                }
            }
            VideoLimiter => {
                const {
                    &[
                        choice(
                            tn!("클립 레벨"),
                            0,
                            &[
                                "100 IRE", "101 IRE", "102 IRE", "103 IRE", "104 IRE", "105 IRE", "106 IRE", "107 IRE",
                                "108 IRE", "109 IRE",
                            ],
                        ),
                        choice(tn!("클리핑 전 압축"), 1, &[tn!("없음"), "3%", "5%", "10%", "20%"]),
                        choice(
                            tn!("축 줄이기"),
                            3,
                            &[tn!("루마"), tn!("채도"), tn!("루마 및 크로마"), tn!("스마트 제한")],
                        ),
                        check(tn!("색역 경고"), false),
                        color(tn!("색역 경고 색상"), 0xFF_0000),
                    ]
                }
            }
            ChannelMix => {
                const {
                    &[
                        number(tn!("빨강-빨강"), 1000, -2000, 2000, 1, ""),
                        number(tn!("빨강-초록"), 0, -2000, 2000, 1, ""),
                        number(tn!("빨강-파랑"), 0, -2000, 2000, 1, ""),
                        number(tn!("빨강-상수"), 0, -2000, 2000, 1, ""),
                        number(tn!("녹색-빨강"), 0, -2000, 2000, 1, ""),
                        number(tn!("녹색-녹색"), 1000, -2000, 2000, 1, ""),
                        number(tn!("녹색-파랑"), 0, -2000, 2000, 1, ""),
                        number(tn!("녹색-상수"), 0, -2000, 2000, 1, ""),
                        number(tn!("파랑-빨강"), 0, -2000, 2000, 1, ""),
                        number(tn!("파랑-녹색"), 0, -2000, 2000, 1, ""),
                        number(tn!("파랑-파랑"), 1000, -2000, 2000, 1, ""),
                        number(tn!("파랑-상수"), 0, -2000, 2000, 1, ""),
                        check(tn!("단색"), false),
                    ]
                }
            }
            ColorPass => {
                const {
                    &[
                        color(tn!("색상"), 0xFF_0000),
                        number(tn!("유사성"), 100, 0, 1000, 1, ""),
                        check(tn!("반전"), false),
                    ]
                }
            }
            ColorReplace => {
                const {
                    &[
                        number(tn!("유사성"), 100, 0, 1000, 1, PERCENT),
                        check(tn!("단색"), false),
                        color(tn!("대상 색상"), 0xFF_0000),
                        color(tn!("색상 바꾸기"), 0x00_00FF),
                    ]
                }
            }
            AlphaAdjust => {
                const {
                    &[
                        number(tn!("불투명도"), 1000, 0, 1000, 1, PERCENT),
                        check(tn!("알파 무시"), false),
                        check(tn!("알파 반전"), false),
                        check(tn!("마스크만"), false),
                    ]
                }
            }
            LogoCutout => {
                const {
                    &[
                        choice(tn!("배경"), 0, &[tn!("흰색"), tn!("검정"), tn!("사용자 정의 색상")]),
                        color(tn!("배경 색상"), 0xFF_FFFF),
                        number(tn!("임계값"), 50, 0, 1000, 1, PERCENT),
                        number(tn!("부드러움"), 100, 0, 1000, 1, PERCENT),
                        check(tn!("가장자리 색 번짐 제거"), true),
                        check(tn!("반전"), false),
                    ]
                }
            }
            FindEdges => {
                const {
                    &[
                        check(tn!("반전"), false),
                        number(tn!("원본과 혼합"), 0, 0, 1000, 1, PERCENT),
                    ]
                }
            }
            CineonConverter => {
                const {
                    &[
                        choice(
                            tn!("변환 유형"),
                            0,
                            &[tn!("로그에서 선형으로"), tn!("선형에서 로그로"), tn!("로그에서 로그로")],
                        ),
                        number(tn!("10비트 검정 점"), 95, 0, 1023, 0, ""),
                        number(tn!("내부 검정 점"), 0, 0, 255, 0, ""),
                        number(tn!("10비트 흰색 점"), 685, 0, 1023, 0, ""),
                        number(tn!("내부 흰색 점"), 255, 0, 255, 0, ""),
                        number(tn!("감마"), 170, 10, 500, 2, ""),
                        soft(number(tn!("밝은 영역 롤오프"), 20, 0, 255, 0, ""), 0, 100),
                    ]
                }
            }
            ColorEmboss => {
                const {
                    &[
                        soft(number(tn!("방향"), 450, -360_000, 360_000, 1, "°"), -3600, 3600),
                        number(tn!("부조"), 100, 0, 1000, 2, ""),
                        number(tn!("대비"), 1000, 0, 5000, 1, ""),
                        number(tn!("원본과 혼합"), 0, 0, 1000, 1, PERCENT),
                    ]
                }
            }
            LeaveColor => {
                const {
                    &[
                        number(tn!("색상 제거 양"), 0, 0, 1000, 1, PERCENT),
                        color(tn!("유지할 색상"), 0xFF_0000),
                        number(tn!("허용치"), 150, 0, 1000, 1, PERCENT),
                        number(tn!("가장자리 부드러움"), 0, 0, 1000, 1, PERCENT),
                    ]
                }
            }
            ChangeToColor => {
                const {
                    &[
                        color(tn!("시작"), 0xFF_0000),
                        color(tn!("끝"), 0x00_00FF),
                        number(tn!("색조 허용치"), 50, 0, 1000, 1, PERCENT),
                        number(tn!("부드러움"), 500, 0, 1000, 1, PERCENT),
                    ]
                }
            }
            ColorBalance => {
                const {
                    &[
                        number(tn!("그림자 빨강 균형"), 0, -1000, 1000, 1, ""),
                        number(tn!("그림자 초록 균형"), 0, -1000, 1000, 1, ""),
                        number(tn!("그림자 파랑 균형"), 0, -1000, 1000, 1, ""),
                        number(tn!("중간 톤 빨강 균형"), 0, -1000, 1000, 1, ""),
                        number(tn!("중간 톤 녹색 균형"), 0, -1000, 1000, 1, ""),
                        number(tn!("중간 톤 파랑 균형"), 0, -1000, 1000, 1, ""),
                        number(tn!("밝은 영역 빨강 균형"), 0, -1000, 1000, 1, ""),
                        number(tn!("밝은 영역 녹색 균형"), 0, -1000, 1000, 1, ""),
                        number(tn!("밝은 영역 파랑 균형"), 0, -1000, 1000, 1, ""),
                        check(tn!("광도 유지"), false),
                    ]
                }
            }
            ThreeWayColorCorrector => {
                const {
                    &[
                        number(tn!("어두운 영역 색조"), 0, 0, 360, 0, "°"),
                        number(tn!("어두운 영역 균형"), 0, 0, 1000, 1, ""),
                        number(tn!("어두운 영역 레벨"), 0, -1000, 1000, 1, ""),
                        number(tn!("중간 톤 색조"), 0, 0, 360, 0, "°"),
                        number(tn!("중간 톤 균형"), 0, 0, 1000, 1, ""),
                        number(tn!("중간 톤 레벨"), 0, -1000, 1000, 1, ""),
                        number(tn!("밝은 영역 색조"), 0, 0, 360, 0, "°"),
                        number(tn!("밝은 영역 균형"), 0, 0, 1000, 1, ""),
                        number(tn!("밝은 영역 레벨"), 0, -1000, 1000, 1, ""),
                        number(tn!("어두운 영역 임계값"), 330, 0, 1000, 1, ""),
                        number(tn!("어두운 영역 부드러움"), 300, 0, 1000, 1, ""),
                        number(tn!("밝은 영역 임계값"), 660, 0, 1000, 1, ""),
                        number(tn!("밝은 영역 부드러움"), 300, 0, 1000, 1, ""),
                        number(tn!("채도"), 1000, 0, 2000, 1, ""),
                    ]
                }
            }
            Median => const { &[soft(number(tn!("반경"), 0, 0, 100, 0, ""), 0, 20)] },
            Emboss => {
                const {
                    &[
                        soft(number(tn!("방향"), 450, -360_000, 360_000, 1, "°"), -3600, 3600),
                        number(tn!("부조"), 18, 0, 100, 1, ""),
                        number(tn!("대비"), 1000, 0, 5000, 1, ""),
                        number(tn!("원본과 혼합"), 0, 0, 1000, 1, PERCENT),
                    ]
                }
            }
            // 레거시 효과는 같은 이름의 효과와 같고, FilmCraft처럼 몇 매개변수가 없다(가장자리 픽셀 반복, 부드러움,
            // 그레인 크기).
            GaussianBlurLegacy => {
                const {
                    &[
                        soft(number(tn!("흐림 정도"), 0, 0, 30_000, 1, ""), 0, 1000),
                        choice(tn!("흐림 방향"), 0, &[tn!("가로 및 세로"), tn!("가로"), tn!("세로")]),
                    ]
                }
            }
            MosaicLegacy => {
                const {
                    &[
                        soft(number(tn!("가로 블록"), 10, 1, 4000, 0, ""), 1, 200),
                        soft(number(tn!("세로 블록"), 10, 1, 4000, 0, ""), 1, 200),
                        check(tn!("선명한 색상"), false),
                    ]
                }
            }
            NoiseLegacy => {
                const {
                    &[
                        number(tn!("노이즈 양"), 0, 0, 1000, 1, PERCENT),
                        check(tn!("색상 노이즈 사용"), true),
                        check(tn!("클리핑"), true),
                    ]
                }
            }
            // 점은 원본의 %(X, Y 두 숫자)이고, 기본값은 FilmCraft의 자동 위치다.
            CornerPin => {
                const {
                    &[
                        point(tn!("왼쪽 위 X"), 0),
                        point(tn!("왼쪽 위 Y"), 0),
                        point(tn!("오른쪽 위 X"), 10_000),
                        point(tn!("오른쪽 위 Y"), 0),
                        point(tn!("왼쪽 아래 X"), 0),
                        point(tn!("왼쪽 아래 Y"), 10_000),
                        point(tn!("오른쪽 아래 X"), 10_000),
                        point(tn!("오른쪽 아래 Y"), 10_000),
                    ]
                }
            }
            Offset => {
                const {
                    &[
                        point(tn!("중심 이동 위치 X"), 5000),
                        point(tn!("중심 이동 위치 Y"), 5000),
                        number(tn!("원본과 혼합"), 0, 0, 1000, 1, PERCENT),
                    ]
                }
            }
            Magnify | MagnifyLegacy => {
                const {
                    &[
                        choice(tn!("모양"), 0, &[tn!("원"), tn!("정사각형")]),
                        point(tn!("중앙 X"), 5000),
                        point(tn!("중앙 Y"), 5000),
                        number(tn!("확대/축소 비율"), 2000, 1000, 6000, 1, ""),
                        soft(number(tn!("크기"), 1000, 0, 40_000, 1, ""), 0, 6000),
                        soft(number(tn!("페더"), 0, 0, 10_000, 1, ""), 0, 2000),
                        number(tn!("불투명도"), 1000, 0, 1000, 1, PERCENT),
                        choice(
                            tn!("혼합 모드"),
                            0,
                            &[tn!("표준"), tn!("추가"), tn!("스크린"), tn!("곱하기"), tn!("오버레이")],
                        ),
                    ]
                }
            }
            // 소용돌이 반경은 짧은 변의 %다.
            Twirl | TwirlLegacy => {
                const {
                    &[
                        soft(number(tn!("각도"), 500, -360_000, 360_000, 1, "°"), -3600, 3600),
                        number(tn!("소용돌이 반경"), 300, 0, 1000, 1, ""),
                        point(tn!("소용돌이 중심 X"), 5000),
                        point(tn!("소용돌이 중심 Y"), 5000),
                    ]
                }
            }
            Spherize => {
                const {
                    &[
                        soft(number(tn!("반경"), 0, 0, 25_000, 1, ""), 0, 6000),
                        point(tn!("구의 중심 X"), 5000),
                        point(tn!("구의 중심 Y"), 5000),
                    ]
                }
            }
            Basic3d => {
                const {
                    &[
                        angle(tn!("회전축")),
                        angle(tn!("기울이기")),
                        soft(number(tn!("이미지까지 거리"), 0, -100_000, 100_000, 1, ""), -1000, 1000),
                    ]
                }
            }
            Rotate3d => {
                const {
                    &[
                        angle(tn!("X 회전")),
                        angle(tn!("Y 회전")),
                        angle(tn!("Z 회전")),
                        number(tn!("원근"), 50, 0, 100, 0, ""),
                        soft(number(tn!("Z 위치"), 0, -10_000, 10_000, 0, ""), -2000, 2000),
                        check(tn!("뒷면 숨기기"), false),
                    ]
                }
            }
            Gradient => {
                const {
                    &[
                        point(tn!("그레이디언트 시작 X"), 5000),
                        point(tn!("그레이디언트 시작 Y"), 0),
                        color(tn!("시작 색상"), 0x00_0000),
                        point(tn!("그레이디언트 끝 X"), 5000),
                        point(tn!("그레이디언트 끝 Y"), 10_000),
                        color(tn!("끝 색상"), 0xFF_FFFF),
                        choice(
                            tn!("그레이디언트 모양"),
                            0,
                            &[tn!("선형"), tn!("방사형"), tn!("반사"), tn!("다이아몬드")],
                        ),
                        number(tn!("그레이디언트 분산"), 0, 0, 1000, 1, PERCENT),
                        number(tn!("중간점"), 500, 0, 1000, 1, PERCENT),
                        number(tn!("원본과 혼합"), 0, 0, 1000, 1, PERCENT),
                    ]
                }
            }
            FourColorGradient => {
                const {
                    &[
                        point(tn!("점 1 X"), 2500),
                        point(tn!("점 1 Y"), 2500),
                        color(tn!("색상 1"), 0xFF_FF00),
                        point(tn!("점 2 X"), 7500),
                        point(tn!("점 2 Y"), 2500),
                        color(tn!("색상 2"), 0x00_FF00),
                        point(tn!("점 3 X"), 2500),
                        point(tn!("점 3 Y"), 7500),
                        color(tn!("색상 3"), 0xFF_00FF),
                        point(tn!("점 4 X"), 7500),
                        point(tn!("점 4 Y"), 7500),
                        color(tn!("색상 4"), 0x00_00FF),
                        number(tn!("혼합"), 1000, 10, 10_000, 1, ""),
                        number(tn!("불투명도"), 1000, 0, 1000, 1, PERCENT),
                    ]
                }
            }
            // 램프 끝의 기본값은 화면 가운데다(FilmCraft와 같다).
            Ramp => {
                const {
                    &[
                        point(tn!("램프 시작 X"), 5000),
                        point(tn!("램프 시작 Y"), 0),
                        color(tn!("시작 색상"), 0x00_0000),
                        point(tn!("램프 끝 X"), 5000),
                        point(tn!("램프 끝 Y"), 5000),
                        color(tn!("끝 색상"), 0xFF_FFFF),
                        choice(tn!("램프 모양"), 0, &[tn!("선형 램프"), tn!("방사형 램프")]),
                        number(tn!("원본과 혼합"), 0, 0, 1000, 1, PERCENT),
                    ]
                }
            }
            FocusBlur => {
                const {
                    &[
                        choice(tn!("초점 모양"), 0, &[tn!("방사형"), tn!("선형")]),
                        point(tn!("초점 X"), 5000),
                        point(tn!("초점 Y"), 5000),
                        angle(tn!("각도")),
                        soft(number(tn!("초점 크기"), 2000, 0, 40_000, 1, ""), 0, 10_000),
                        soft(number(tn!("페더"), 2000, 0, 40_000, 1, ""), 0, 10_000),
                        soft(number(tn!("흐림 양"), 200, 0, 5000, 1, ""), 0, 1000),
                        check(tn!("초점 영역 표시"), false),
                    ]
                }
            }
            // 균일 간격이면 네 변 모두 왼쪽 값이다(FilmCraft와 같다).
            Spacer => {
                const {
                    &[
                        soft(number(tn!("왼쪽"), 400, 0, 40_000, 1, ""), 0, 4000),
                        soft(number(tn!("위쪽"), 400, 0, 40_000, 1, ""), 0, 4000),
                        soft(number(tn!("오른쪽"), 400, 0, 40_000, 1, ""), 0, 4000),
                        soft(number(tn!("아래쪽"), 400, 0, 40_000, 1, ""), 0, 4000),
                        check(tn!("균일 간격"), true),
                        soft(number(tn!("모서리 반경"), 0, 0, 20_000, 1, ""), 0, 2000),
                        check(tn!("배경 채우기"), false),
                        color(tn!("배경 색상"), 0x00_0000),
                    ]
                }
            }
            Clone => {
                const {
                    &[
                        number(tn!("열"), 2, 1, 16, 0, ""),
                        number(tn!("행"), 1, 1, 16, 0, ""),
                        soft(number(tn!("간격"), 0, 0, 10_000, 1, ""), 0, 1000),
                        check(tn!("교대 미러"), false),
                    ]
                }
            }
            Stroke => {
                const {
                    &[
                        color(tn!("색상"), 0xFF_FFFF),
                        soft(number(tn!("너비"), 40, 0, 5000, 1, ""), 0, 1000),
                        choice(tn!("위치"), 0, &[tn!("외부"), tn!("중앙"), tn!("내부")]),
                        number(tn!("불투명도"), 1000, 0, 1000, 1, PERCENT),
                        check(tn!("선만"), false),
                    ]
                }
            }
            CameraShake => {
                const {
                    &[
                        soft(number(tn!("위치 양"), 200, 0, 10_000, 1, ""), 0, 2000),
                        soft(number(tn!("회전량"), 100, 0, 4500, 2, "°"), 0, 1000),
                        number(tn!("확대/축소 양"), 50, 0, 1000, 1, PERCENT),
                        soft(number(tn!("주파수"), 400, 10, 6000, 2, HZ), 10, 2000),
                        number(tn!("복잡도"), 3, 1, 6, 0, ""),
                        number(tn!("모션 흐림"), 0, 0, 1000, 1, PERCENT),
                        soft(number(tn!("무작위 시드"), 0, 0, 10_000, 0, ""), 0, 1000),
                    ]
                }
            }
            // FilmCraft는 크기(Dimensions)라 부른다.
            Wiggle => {
                const {
                    &[
                        soft(number(tn!("주파수"), 200, 0, 6000, 2, HZ), 0, 1000),
                        soft(number(tn!("위치 양"), 200, 0, 20_000, 1, ""), 0, 2000),
                        soft(number(tn!("회전량"), 0, 0, 1800, 1, "°"), 0, 450),
                        number(tn!("비율 양"), 0, 0, 1000, 1, PERCENT),
                        choice(tn!("크기"), 0, &[tn!("가로 및 세로"), tn!("가로"), tn!("세로")]),
                        soft(number(tn!("무작위 시드"), 0, 0, 10_000, 0, ""), 0, 1000),
                    ]
                }
            }
            Grow => {
                const {
                    &[
                        soft(number(tn!("비율 시작"), 1000, 10, 10_000, 1, PERCENT), 500, 2000),
                        soft(number(tn!("비율 끝"), 1200, 10, 10_000, 1, PERCENT), 500, 2000),
                        point(tn!("중앙 X"), 5000),
                        point(tn!("중앙 Y"), 5000),
                        choice(tn!("이징"), 0, EASINGS),
                    ]
                }
            }
            Shrink => {
                const {
                    &[
                        soft(number(tn!("비율 시작"), 1200, 10, 10_000, 1, PERCENT), 500, 2000),
                        soft(number(tn!("비율 끝"), 1000, 10, 10_000, 1, PERCENT), 500, 2000),
                        point(tn!("중앙 X"), 5000),
                        point(tn!("중앙 Y"), 5000),
                        choice(tn!("이징"), 0, EASINGS),
                    ]
                }
            }
            // 오프셋은 원본 픽셀의 거리다.
            Move => {
                const {
                    &[
                        soft(
                            number(tn!("오프셋 시작 X"), -1000, -400_000, 400_000, 1, ""),
                            -20_000,
                            20_000,
                        ),
                        soft(
                            number(tn!("오프셋 시작 Y"), 0, -400_000, 400_000, 1, ""),
                            -20_000,
                            20_000,
                        ),
                        soft(number(tn!("오프셋 끝 X"), 0, -400_000, 400_000, 1, ""), -20_000, 20_000),
                        soft(number(tn!("오프셋 끝 Y"), 0, -400_000, 400_000, 1, ""), -20_000, 20_000),
                        choice(tn!("이징"), 3, EASINGS),
                        number(tn!("모션 흐림"), 0, 0, 1000, 1, PERCENT),
                    ]
                }
            }
            Spin => {
                const {
                    &[
                        soft(number(tn!("회전량"), 3600, -360_000, 360_000, 1, "°"), -7200, 7200),
                        point(tn!("중앙 X"), 5000),
                        point(tn!("중앙 Y"), 5000),
                        choice(tn!("이징"), 3, EASINGS),
                        soft(number(tn!("배율"), 1000, 10, 10_000, 1, PERCENT), 500, 2000),
                    ]
                }
            }
            // 방향은 0°가 위, 시계 방향이다.
            WaveWarp => {
                const {
                    &[
                        soft(number(tn!("파동 높이"), 10, -4000, 4000, 0, ""), -100, 100),
                        soft(number(tn!("파동 너비"), 40, 1, 4000, 0, ""), 1, 400),
                        soft(number(tn!("방향"), 900, -360_000, 360_000, 1, "°"), -3600, 3600),
                        soft(number(tn!("파동 속도"), 10, -1000, 1000, 1, ""), -100, 100),
                    ]
                }
            }
            StrobeLight => {
                const {
                    &[
                        color(tn!("스트로브 색상"), 0xFF_FFFF),
                        number(tn!("원본과 혼합"), 0, 0, 1000, 1, PERCENT),
                        soft(number(tn!("스트로브 지속 시간(초)"), 5, 0, 3000, 2, ""), 0, 100),
                        soft(number(tn!("스트로브 주기(초)"), 50, 0, 3000, 2, ""), 0, 200),
                    ]
                }
            }
            PosterizeTime => const { &[soft(number(tn!("프레임 속도"), 1200, 10, 9900, 2, ""), 100, 6000)] },
            // 조명 및 글로우(FilmCraft `crates/project/src/effect/vfx.rs`): 빛은 선형 빛으로 더한다.
            EchoGlow => {
                const {
                    &[
                        number(tn!("임계값"), 600, 0, 1000, 1, PERCENT),
                        number(tn!("에코"), 4, 1, 12, 0, ""),
                        soft(number(tn!("반경"), 120, 0, 5000, 1, ""), 0, 1000),
                        number(tn!("확산"), 180, 100, 400, 2, ""),
                        soft(number(tn!("강도"), 100, 0, 1000, 0, PERCENT), 0, 400),
                        number(tn!("감쇠"), 500, 0, 1000, 1, PERCENT),
                        color(tn!("광선 색상"), 0xFF_D999),
                    ]
                }
            }
            EdgeGlow => {
                const {
                    &[
                        number(tn!("가장자리 임계값"), 200, 0, 1000, 1, PERCENT),
                        soft(number(tn!("가장자리 너비"), 20, 0, 500, 1, ""), 0, 100),
                        soft(number(tn!("광선 반경"), 100, 0, 5000, 1, ""), 0, 1000),
                        soft(number(tn!("강도"), 150, 0, 1000, 0, PERCENT), 0, 400),
                        color(tn!("광선 색상"), 0x4D_CCFF),
                        check(tn!("광선만"), false),
                    ]
                }
            }
            Glint => {
                const {
                    &[
                        number(tn!("임계값"), 750, 0, 1000, 1, PERCENT),
                        choice(tn!("광선"), 1, &["2", "4", "6", "8"]),
                        soft(number(tn!("길이"), 600, 0, 20_000, 1, ""), 0, 4000),
                        soft(number(tn!("회전"), 450, -360_000, 360_000, 1, "°"), -3600, 3600),
                        soft(number(tn!("강도"), 100, 0, 1000, 0, PERCENT), 0, 400),
                        color(tn!("색상"), 0xFF_FFFF),
                        number(tn!("색상화"), 0, 0, 1000, 1, PERCENT),
                    ]
                }
            }
            LensFlare => {
                const {
                    &[
                        point(tn!("플레어 중심 X"), 5000),
                        point(tn!("플레어 중심 Y"), 5000),
                        number(tn!("플레어 밝기"), 1000, 0, 3000, 1, PERCENT),
                        number(tn!("원본과 혼합"), 0, 0, 1000, 1, PERCENT),
                        choice(
                            tn!("렌즈 유형"),
                            0,
                            &[
                                tn!("50-300mm 줌"),
                                tn!("35mm 단초점"),
                                tn!("105mm 단초점"),
                                tn!("아나모픽"),
                            ],
                        ),
                        color(tn!("플레어 색상"), 0xFF_E6BF),
                        soft(number(tn!("크기"), 100, 10, 400, 0, PERCENT), 10, 300),
                        number(tn!("고스트"), 3, 0, 8, 0, ""),
                    ]
                }
            }
            LightLeaks => {
                const {
                    &[
                        color(tn!("색상 1"), 0xFF_731A),
                        color(tn!("색상 2"), 0xFF_2659),
                        number(tn!("강도"), 700, 0, 1000, 1, PERCENT),
                        soft(number(tn!("배율"), 100, 10, 1000, 0, PERCENT), 20, 400),
                        soft(number(tn!("방향"), 300, -360_000, 360_000, 1, "°"), -3600, 3600),
                        soft(number(tn!("속도"), 100, 0, 2000, 2, ""), 0, 500),
                        soft(number(tn!("무작위 시드"), 0, 0, 10_000, 0, ""), 0, 1000),
                        choice(tn!("혼합 모드"), 0, &[tn!("스크린"), tn!("추가"), tn!("오버레이")]),
                    ]
                }
            }
            VolumetricRays => {
                const {
                    &[
                        point(tn!("소스 지점 X"), 5000),
                        point(tn!("소스 지점 Y"), 2500),
                        number(tn!("임계값"), 600, 0, 1000, 1, PERCENT),
                        number(tn!("광선 길이"), 50, 0, 100, 0, PERCENT),
                        soft(number(tn!("강도"), 100, 0, 1000, 0, PERCENT), 0, 400),
                        color(tn!("광선 색상"), 0xFF_F2CC),
                        check(tn!("광선만"), false),
                    ]
                }
            }
            WonderGlow => {
                const {
                    &[
                        number(tn!("임계값"), 600, 0, 1000, 1, PERCENT),
                        soft(number(tn!("반경"), 250, 0, 10_000, 1, ""), 0, 2000),
                        soft(number(tn!("강도"), 100, 0, 1000, 0, PERCENT), 0, 400),
                        soft(number(tn!("채도"), 100, 0, 400, 0, PERCENT), 0, 200),
                        check(tn!("광선 색상 사용"), false),
                        color(tn!("광선 색상"), 0xFF_CC80),
                        choice(tn!("혼합 모드"), 0, &[tn!("추가"), tn!("스크린")]),
                    ]
                }
            }
            BokehBlur => {
                const {
                    &[
                        soft(number(tn!("흐림 양"), 100, 0, 5000, 1, ""), 0, 600),
                        choice(
                            tn!("아이리스 모양"),
                            4,
                            &[
                                tn!("원"),
                                tn!("삼각형"),
                                tn!("정사각형"),
                                tn!("오각형"),
                                tn!("육각형"),
                                tn!("팔각형"),
                            ],
                        ),
                        angle(tn!("아이리스 회전")),
                        number(tn!("밝은 영역 명도"), 500, 0, 1000, 1, PERCENT),
                        number(tn!("밝은 영역 임계값"), 800, 0, 1000, 1, PERCENT),
                    ]
                }
            }
            LongShadow => {
                const {
                    &[
                        soft(number(tn!("각도"), 1350, -360_000, 360_000, 1, "°"), -3600, 3600),
                        soft(number(tn!("길이"), 1000, 0, 40_000, 1, ""), 0, 6000),
                        color(tn!("그림자 색상"), 0x00_0000),
                        number(tn!("불투명도"), 500, 0, 1000, 1, PERCENT),
                        check(tn!("페이드"), true),
                        check(tn!("그림자만"), false),
                    ]
                }
            }
            AlphaGlow => {
                const {
                    &[
                        number(tn!("광선"), 30, 0, 100, 0, ""),
                        number(tn!("밝기"), 252, 0, 255, 0, ""),
                        color(tn!("시작 색상"), 0xFF_FFFF),
                        color(tn!("끝 색상"), 0xFF_FFFF),
                        check(tn!("끝 색상 사용"), false),
                        check(tn!("페이드 아웃"), true),
                    ]
                }
            }
            LightingEffects => const { &LIGHTING },
            SimpleText => {
                const {
                    &[
                        text(tn!("텍스트"), "Simple Text"),
                        point(tn!("위치 X"), 5000),
                        point(tn!("위치 Y"), 5000),
                        soft(number(tn!("크기"), 64, 1, 1000, 0, ""), 4, 300),
                        choice(tn!("글꼴"), 0, &["Inter", "JetBrains Mono"]),
                        choice(tn!("정렬"), 1, &[tn!("왼쪽"), tn!("가운데"), tn!("오른쪽")]),
                        color(tn!("색상"), 0xFF_FFFF),
                        number(tn!("배경 불투명도"), 0, 0, 1000, 1, PERCENT),
                    ]
                }
            }
            MetadataBurnIn => {
                const {
                    &[
                        choice(
                            tn!("소스"),
                            0,
                            &[
                                tn!("시퀀스 타임코드"),
                                tn!("미디어 타임코드"),
                                tn!("클립 이름"),
                                tn!("파일 이름"),
                                tn!("프레임 수"),
                                tn!("시퀀스 이름"),
                            ],
                        ),
                        choice(
                            tn!("시간 형식"),
                            0,
                            &[
                                tn!("타임코드"),
                                tn!("피트 + 프레임 35mm"),
                                tn!("피트 + 프레임 16mm"),
                                tn!("프레임"),
                            ],
                        ),
                        point(tn!("위치 X"), 5000),
                        point(tn!("위치 Y"), 5000),
                        choice(
                            tn!("정렬"),
                            0,
                            &[
                                tn!("아래 가운데"),
                                tn!("아래 왼쪽"),
                                tn!("아래 오른쪽"),
                                tn!("위 가운데"),
                                tn!("위 왼쪽"),
                                tn!("위 오른쪽"),
                                tn!("사용자 정의"),
                            ],
                        ),
                        soft(number(tn!("크기"), 60, 10, 1000, 1, PERCENT), 10, 300),
                        color(tn!("텍스트 색상"), 0xFF_FFFF),
                        number(tn!("배경 불투명도"), 600, 0, 1000, 1, PERCENT),
                        text(tn!("접두사"), ""),
                    ]
                }
            }
            ClipName => {
                const {
                    &[
                        point(tn!("위치 X"), 5000),
                        point(tn!("위치 Y"), 5000),
                        soft(number(tn!("크기"), 150, 10, 1000, 1, PERCENT), 10, 500),
                    ]
                }
            }
            Timecode => {
                const {
                    &[
                        point(tn!("위치 X"), 5000),
                        point(tn!("위치 Y"), 5000),
                        soft(number(tn!("크기"), 150, 10, 1000, 1, PERCENT), 10, 500),
                        number(tn!("불투명도"), 1000, 0, 1000, 1, PERCENT),
                    ]
                }
            }
            TrackMatteKey => {
                const {
                    &[
                        choice(tn!("매트"), 0, TRACKS),
                        choice(tn!("합성 기준"), 0, &[tn!("매트 알파"), tn!("매트 루마")]),
                        check(tn!("반전"), false),
                    ]
                }
            }
            CompoundBlur => {
                const {
                    &[
                        choice(tn!("흐림 레이어"), 0, TRACKS),
                        soft(number(tn!("최대 흐림"), 200, 0, 5000, 1, ""), 0, 1000),
                        check(tn!("맵을 맞게 늘이기"), true),
                        check(tn!("흐림 반전"), false),
                    ]
                }
            }
            WarpStabilizer => {
                const {
                    &[
                        choice(tn!("결과"), 0, &[tn!("부드러운 동작"), tn!("모션 없음")]),
                        soft(number(tn!("부드러움"), 50, 0, 1000, 0, PERCENT), 0, 200),
                        choice(
                            tn!("방법"),
                            1,
                            &[tn!("위치"), tn!("위치, 비율, 회전"), tn!("원근"), tn!("하위 공간 왜곡")],
                        ),
                        check(tn!("비율 유지"), false),
                        choice(
                            tn!("프레이밍"),
                            2,
                            &[
                                tn!("안정화만"),
                                tn!("안정화, 자르기"),
                                tn!("안정화, 자르기, 자동 비율"),
                                tn!("안정화, 가장자리 합성"),
                            ],
                        ),
                        soft(number(tn!("최대 비율"), 150, 100, 1000, 0, PERCENT), 100, 300),
                        number(tn!("액션 세이프 여백"), 0, 0, 1000, 1, PERCENT),
                        soft(number(tn!("추가 비율"), 100, 50, 400, 0, PERCENT), 50, 200),
                        check(tn!("상세 분석"), false),
                        number(tn!("덜 자르기 <-> 더 부드럽게"), 500, 0, 1000, 1, PERCENT),
                    ]
                }
            }
            AutoReframe => {
                const {
                    &[
                        choice(
                            tn!("모션 사전 설정"),
                            1,
                            &[tn!("더 느린 동작"), tn!("기본값"), tn!("빠른 모션")],
                        ),
                        soft(
                            number(tn!("리프레임 오프셋 X"), 0, -400_000, 400_000, 1, ""),
                            -20_000,
                            20_000,
                        ),
                        soft(
                            number(tn!("리프레임 오프셋 Y"), 0, -400_000, 400_000, 1, ""),
                            -20_000,
                            20_000,
                        ),
                        soft(
                            number(tn!("리프레임 확대/축소"), 1000, 1000, 4000, 1, PERCENT),
                            1000,
                            2000,
                        ),
                        choice(
                            tn!("대상 종횡비"),
                            0,
                            &[
                                tn!("시퀀스"),
                                tn!("세로 9:16"),
                                tn!("정사각형 1:1"),
                                tn!("세로 4:5"),
                                tn!("가로 16:9"),
                            ],
                        ),
                    ]
                }
            }
            AutoAlign => {
                const {
                    &[
                        choice(
                            tn!("가로 정렬"),
                            2,
                            &[tn!("없음"), tn!("왼쪽"), tn!("중앙"), tn!("오른쪽")],
                        ),
                        choice(
                            tn!("세로 정렬"),
                            2,
                            &[tn!("없음"), tn!("위쪽"), tn!("중앙"), tn!("아래쪽")],
                        ),
                        soft(number(tn!("가로 여백"), 0, 0, 40_000, 1, ""), 0, 4000),
                        soft(number(tn!("세로 여백"), 0, 0, 40_000, 1, ""), 0, 4000),
                    ]
                }
            }
            Echo => {
                const {
                    &[
                        soft(number(tn!("에코 시간(초)"), -33, -10_000, 10_000, 3, ""), -2000, 2000),
                        number(tn!("에코 수"), 1, 0, 30, 0, ""),
                        number(tn!("시작 강도"), 100, 0, 100, 2, ""),
                        number(tn!("감쇠"), 100, 0, 200, 2, ""),
                        choice(
                            tn!("에코 연산자"),
                            0,
                            &[
                                tn!("추가"),
                                tn!("최대"),
                                tn!("최소"),
                                tn!("스크린"),
                                tn!("뒤에 합성"),
                                tn!("앞에 합성"),
                                tn!("혼합"),
                            ],
                        ),
                    ]
                }
            }
            GradientWipeLegacy => {
                const {
                    &[
                        number(tn!("전환 완료"), 0, 0, 1000, 1, PERCENT),
                        number(tn!("전환 부드러움"), 0, 0, 1000, 1, PERCENT),
                        choice(tn!("그레이디언트 레이어"), 0, TRACKS),
                        choice(
                            tn!("그레이디언트 배치"),
                            2,
                            &[
                                tn!("그레이디언트 타일"),
                                tn!("중앙 그레이디언트"),
                                tn!("그레이디언트를 맞게 늘이기"),
                            ],
                        ),
                        check(tn!("그레이디언트 반전"), false),
                    ]
                }
            }
            RgbSplit => {
                const {
                    &[
                        choice(tn!("모드"), 0, &[tn!("선형"), tn!("방사형")]),
                        soft(number(tn!("수량"), 100, 0, 10_000, 1, ""), 0, 1000),
                        angle(tn!("각도")),
                        point(tn!("중앙 X"), 5000),
                        point(tn!("중앙 Y"), 5000),
                        number(tn!("원본과 혼합"), 0, 0, 1000, 1, PERCENT),
                    ]
                }
            }
            NotchFilter => {
                // 노치마다 켬, 주파수(60 × 번호 Hz), 게인.
                macro_rules! notches {
                    ($(($on:expr, $freq_name:expr, $gain:expr, $freq:expr)),*) => {
                        const {
                            &[
                                $(
                                    check($on, false),
                                    number($freq_name, $freq, 20, 20_000, 0, HZ),
                                    number($gain, -300, -900, 0, 1, DB),
                                )*
                                choice(tn!("노치 폭"), 0, &[tn!("좁게"), tn!("아주 좁음"), tn!("매우 좁음")]),
                            ]
                        }
                    };
                }
                notches!(
                    (tn!("노치 1 켬"), tn!("노치 1 주파수"), tn!("노치 1 게인"), 60),
                    (tn!("노치 2 켬"), tn!("노치 2 주파수"), tn!("노치 2 게인"), 120),
                    (tn!("노치 3 켬"), tn!("노치 3 주파수"), tn!("노치 3 게인"), 180),
                    (tn!("노치 4 켬"), tn!("노치 4 주파수"), tn!("노치 4 게인"), 240),
                    (tn!("노치 5 켬"), tn!("노치 5 주파수"), tn!("노치 5 게인"), 300),
                    (tn!("노치 6 켬"), tn!("노치 6 주파수"), tn!("노치 6 게인"), 360)
                )
            }
            Distortion => {
                const {
                    &[
                        number(tn!("드라이브"), 120, 0, 480, 1, DB),
                        choice(
                            tn!("곡선"),
                            0,
                            &[tn!("소프트 클립"), tn!("하드 클립"), tn!("진공관"), tn!("폴드백")],
                        ),
                        number(tn!("비대칭"), 0, -100, 100, 0, PERCENT),
                        number(tn!("톤"), 20_000, 500, 20_000, 0, HZ),
                        number(tn!("출력 게인"), 0, -480, 120, 1, DB),
                        number(tn!("믹스"), 100, 0, 100, 0, PERCENT),
                    ]
                }
            }
            VocalEnhancer => const { &[choice(tn!("모드"), 0, &[tn!("남성"), tn!("여성"), tn!("음악")])] },
            ClickRemover => {
                const {
                    &[
                        number(tn!("임계값"), 30, 1, 100, 0, ""),
                        number(tn!("복잡도"), 16, 1, 100, 0, ""),
                    ]
                }
            }
            TubeCompressor => {
                const {
                    &[
                        number(tn!("임계값"), -200, -600, 0, 1, DB),
                        number(tn!("비율"), 40, 10, 300, 1, ":1"),
                        number(tn!("어택"), 100, 1, 5000, 1, MS),
                        number(tn!("릴리스"), 1000, 10, 50_000, 1, MS),
                        number(tn!("출력 게인"), 0, -300, 300, 1, DB),
                    ]
                }
            }
            GraphicEq20 => {
                macro_rules! bands {
                    ($($name:literal),*) => {
                        const { &[$(number($name, 0, -240, 240, 1, DB),)* number(tn!("마스터 게인"), 0, -240, 240, 1, DB)] }
                    };
                }
                bands!(
                    "31.5 Hz", "44 Hz", "63 Hz", "88 Hz", "125 Hz", "177 Hz", "250 Hz", "355 Hz", "500 Hz", "710 Hz",
                    "1 kHz", "1.4 kHz", "2 kHz", "2.8 kHz", "4 kHz", "5.6 kHz", "8 kHz", "11.2 kHz", "16 kHz",
                    "22.4 kHz"
                )
            }
            GraphicEq30 => {
                macro_rules! bands {
                    ($($name:literal),*) => {
                        const { &[$(number($name, 0, -240, 240, 1, DB),)* number(tn!("마스터 게인"), 0, -240, 240, 1, DB)] }
                    };
                }
                bands!(
                    "25 Hz", "31.5 Hz", "40 Hz", "50 Hz", "63 Hz", "80 Hz", "100 Hz", "125 Hz", "160 Hz", "200 Hz",
                    "250 Hz", "315 Hz", "400 Hz", "500 Hz", "630 Hz", "800 Hz", "1 kHz", "1.25 kHz", "1.6 kHz",
                    "2 kHz", "2.5 kHz", "3.15 kHz", "4 kHz", "5 kHz", "6.3 kHz", "8 kHz", "10 kHz", "12.5 kHz",
                    "16 kHz", "20 kHz"
                )
            }
            FftFilter => {
                // 점마다 주파수와 게인.
                macro_rules! points {
                    ($(($freq_name:expr, $gain:expr, $freq:expr)),*) => {
                        const {
                            &[
                                $(
                                    number($freq_name, $freq, 20, 20_000, 0, HZ),
                                    number($gain, 0, -600, 200, 1, DB),
                                )*
                                choice(tn!("보간"), 1, &[tn!("선형"), tn!("부드럽게")]),
                            ]
                        }
                    };
                }
                points!(
                    (tn!("점 1 주파수"), tn!("점 1 게인"), 40),
                    (tn!("점 2 주파수"), tn!("점 2 게인"), 100),
                    (tn!("점 3 주파수"), tn!("점 3 게인"), 250),
                    (tn!("점 4 주파수"), tn!("점 4 게인"), 600),
                    (tn!("점 5 주파수"), tn!("점 5 게인"), 1500),
                    (tn!("점 6 주파수"), tn!("점 6 게인"), 4000),
                    (tn!("점 7 주파수"), tn!("점 7 게인"), 9000),
                    (tn!("점 8 주파수"), tn!("점 8 게인"), 16_000)
                )
            }
            Volume => {
                const {
                    &[
                        check(tn!("바이패스"), false),
                        soft(number(tn!("레벨"), 0, -960, 150, 1, DB), -600, 150),
                    ]
                }
            }
            ChorusFlanger => {
                const {
                    &[
                        choice(tn!("모드"), 0, &[tn!("코러스"), tn!("플랜저")]),
                        number(tn!("속도"), 80, 5, 1000, 2, HZ),
                        number(tn!("너비"), 50, 0, 100, 0, PERCENT),
                        number(tn!("강도"), 30, 0, 100, 0, PERCENT),
                        number(tn!("트랜지언스"), 0, 0, 100, 0, PERCENT),
                        number(tn!("믹스"), 50, 0, 100, 0, PERCENT),
                    ]
                }
            }
            // FilmCraft는 묶음(자동 게이트, 컴프레서, 익스팬더, 리미터)으로 접어 보인다. 묶음이 없어 이름 앞에 붙인다.
            Dynamics => {
                const {
                    &[
                        check(tn!("자동 게이트"), false),
                        number(tn!("자동 게이트 임계값"), -500, -800, 0, 1, DB),
                        number(tn!("자동 게이트 어택"), 20, 1, 1000, 1, MS),
                        number(tn!("자동 게이트 릴리스"), 1000, 10, 30_000, 1, MS),
                        number(tn!("자동 게이트 홀드"), 500, 0, 10_000, 1, MS),
                        check(tn!("컴프레서"), true),
                        number(tn!("컴프레서 임계값"), -200, -600, 0, 1, DB),
                        number(tn!("컴프레서 비율"), 20, 10, 300, 1, ":1"),
                        number(tn!("컴프레서 어택"), 100, 1, 3000, 1, MS),
                        number(tn!("컴프레서 릴리스"), 1000, 10, 30_000, 1, MS),
                        check(tn!("자동 메이크업"), false),
                        number(tn!("메이크업"), 0, 0, 300, 1, DB),
                        check(tn!("익스팬더"), false),
                        number(tn!("익스팬더 임계값"), -600, -800, 0, 1, DB),
                        number(tn!("익스팬더 비율"), 20, 10, 300, 1, ":1"),
                        check(tn!("리미터"), false),
                        number(tn!("리미터 임계값"), -10, -300, 0, 1, DB),
                        number(tn!("리미터 릴리스"), 500, 10, 10_000, 1, MS),
                        check(tn!("소프트 클립"), false),
                        number(tn!("출력 게인"), 0, -300, 300, 1, DB),
                    ]
                }
            }
            MultibandCompressor => {
                // 밴드마다 임계값, 비율, 어택, 릴리스, 게인, 솔로, 바이패스.
                macro_rules! bands {
                    ($(($t:expr, $r:expr, $a:expr, $rel:expr, $g:expr, $s:expr, $b:expr)),*) => {
                        const {
                            &[
                                number(tn!("크로스오버 낮음"), 120, 20, 1000, 0, HZ),
                                number(tn!("크로스오버 중간"), 2000, 100, 8000, 0, HZ),
                                number(tn!("크로스오버 높음"), 10_000, 1000, 20_000, 0, HZ),
                                $(
                                    number($t, -180, -600, 0, 1, DB),
                                    number($r, 30, 10, 300, 1, ":1"),
                                    number($a, 100, 1, 5000, 1, MS),
                                    number($rel, 1000, 10, 50_000, 1, MS),
                                    number($g, 0, -180, 180, 1, DB),
                                    check($s, false),
                                    check($b, false),
                                )*
                                number(tn!("출력 게인"), 0, -180, 180, 1, DB),
                                check(tn!("리미터"), false),
                                number(tn!("리미터 임계값"), -1, -300, 0, 1, DB),
                                number(tn!("리미터 릴리스"), 500, 10, 10_000, 1, MS),
                                check(tn!("채널 연결"), true),
                            ]
                        }
                    };
                }
                bands!(
                    (
                        tn!("밴드 1 임계값"),
                        tn!("밴드 1 비율"),
                        tn!("밴드 1 어택"),
                        tn!("밴드 1 릴리스"),
                        tn!("밴드 1 게인"),
                        tn!("밴드 1 솔로"),
                        tn!("밴드 1 바이패스")
                    ),
                    (
                        tn!("밴드 2 임계값"),
                        tn!("밴드 2 비율"),
                        tn!("밴드 2 어택"),
                        tn!("밴드 2 릴리스"),
                        tn!("밴드 2 게인"),
                        tn!("밴드 2 솔로"),
                        tn!("밴드 2 바이패스")
                    ),
                    (
                        tn!("밴드 3 임계값"),
                        tn!("밴드 3 비율"),
                        tn!("밴드 3 어택"),
                        tn!("밴드 3 릴리스"),
                        tn!("밴드 3 게인"),
                        tn!("밴드 3 솔로"),
                        tn!("밴드 3 바이패스")
                    ),
                    (
                        tn!("밴드 4 임계값"),
                        tn!("밴드 4 비율"),
                        tn!("밴드 4 어택"),
                        tn!("밴드 4 릴리스"),
                        tn!("밴드 4 게인"),
                        tn!("밴드 4 솔로"),
                        tn!("밴드 4 바이패스")
                    )
                )
            }
            SurroundReverb => {
                const {
                    &[
                        number(tn!("센터 입력"), 100, 0, 100, 0, PERCENT),
                        number(tn!("공간 크기"), 50, 0, 100, 0, PERCENT),
                        // FilmCraft는 감쇠(Decay)와 고주파 감쇠(Damping)가 둘 다 "감쇠"다.
                        number(tn!("감쇠 시간"), 150, 10, 2000, 2, tn!(" 초")),
                        number(tn!("프리딜레이"), 200, 0, 2000, 1, MS),
                        number(tn!("감쇠"), 40, 0, 100, 0, PERCENT),
                        number(tn!("초기 반사"), 40, 0, 100, 0, PERCENT),
                        number(tn!("저주파 차단"), 20, 20, 1000, 0, HZ),
                        number(tn!("고주파 차단"), 12_000, 1000, 20_000, 0, HZ),
                        number(tn!("너비"), 100, 0, 100, 0, PERCENT),
                        number(tn!("드라이"), 80, 0, 100, 0, PERCENT),
                        number(tn!("웻"), 30, 0, 100, 0, PERCENT),
                    ]
                }
            }
            EnhanceSpeech => {
                const {
                    &[
                        number(tn!("믹스"), 1000, 0, 1000, 1, PERCENT),
                        choice(tn!("음성"), 0, &[tn!("저음"), tn!("고음")]),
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
    /// 매개변수의 키프레임: 매개변수 자리마다 원본 시각 순서, 값은 (저장 단위의 값, 0)(색은 0xRRGGBB). 키프레임이
    /// 있는 매개변수는 고정 값 대신 이것을 따른다.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub keys: BTreeMap<usize, Vec<Keyframe>>,
    /// 기본 사운드 패널이 관리하는 효과([`crate::essential`]). 효과 컨트롤에 그대로 보이고 고칠 수 있다.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub essential: bool,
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
            keys: BTreeMap::new(),
            essential: false,
        }
    }

    /// `index`번째 매개변수에 키프레임이 있는지(시계가 켜져 있는지).
    pub fn is_animated(&self, index: usize) -> bool {
        self.keys.get(&index).is_some_and(|k| !k.is_empty())
    }

    /// 키프레임이 있는 매개변수가 하나라도 있는지.
    pub fn has_keys(&self) -> bool {
        self.keys.values().any(|k| !k.is_empty())
    }

    /// 원본 시각 `at`의 `index`번째 값: 키프레임이 없으면 고정 값. 앞뒤 키프레임 사이를 그 구간의 보간으로(홀드와
    /// 확인란·선택은 앞 값, 색은 채널마다) 잇고 반올림해 범위 안으로 맞춘다.
    pub fn value_at(&self, index: usize, at: Tick) -> i32 {
        let param = &self.kind.params()[index];
        let Some(keys) = self.keys.get(&index).filter(|k| !k.is_empty()) else {
            return self.value(index);
        };
        let (first, last) = (keys[0], keys[keys.len() - 1]);
        if at <= first.at {
            return param.clamp(first.value.0);
        }
        if at >= last.at {
            return param.clamp(last.value.0);
        }
        let next = keys.iter().position(|k| k.at > at).unwrap_or(keys.len() - 1);
        let (a, b) = (keys[next - 1], keys[next]);
        if a.at == at || a.interp == Interp::Hold || matches!(param.form, Form::Check | Form::Choice(_)) {
            return param.clamp(a.value.0);
        }
        let u = (at.0 - a.at.0) as f64 / (b.at.0 - a.at.0) as f64;
        let e = crate::keyframe::ease((a.interp, a.out_influence), (b.interp, b.in_influence), u);
        let mix = |x: i32, y: i32| (f64::from(x) + (f64::from(y) - f64::from(x)) * e).round() as i32;
        let value = match param.form {
            Form::Color => [16, 8, 0]
                .iter()
                .map(|s| mix((a.value.0 >> s) & 0xFF, (b.value.0 >> s) & 0xFF).clamp(0, 255) << s)
                .sum(),
            _ => mix(a.value.0, b.value.0),
        };
        param.clamp(value)
    }

    /// 원본 시각 `at`의 값들로 고정한 효과(키프레임이 없다): 그 시각을 그리는 렌더와 효과 컨트롤의 표시.
    pub fn at(&self, at: Tick) -> Fx {
        let mut fx = self.clone();
        fx.values = (0..self.kind.params().len()).map(|i| self.value_at(i, at)).collect();
        fx.keys.clear();
        fx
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

    /// `index`번째 글자 매개변수(값이 없으면 기본 글자).
    pub fn text(&self, index: usize) -> &str {
        match (self.extras.get(&index), self.kind.params().get(index).map(|p| p.form)) {
            (Some(Extra::Text(text)), _) => text,
            (_, Some(Form::Text { default })) => default,
            _ => "",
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

    /// 이 효과가 그림을 바꾸며 읽는 비디오 트랙(0부터 센 번호, 비디오 1이 0). 트랙을 고르지 않았거나 아무것도
    /// 하지 않는 값이면 `None`(FilmCraft `env.track`).
    pub fn track(&self) -> Option<usize> {
        let active = match self.kind {
            // 최대 흐림의 표준 편차(절반)가 0.3픽셀 이하면 흐리지 않는다.
            FxKind::CompoundBlur => self.real(1) * 0.5 > 0.3,
            FxKind::GradientWipeLegacy => self.value(0) > 0,
            _ => true,
        };
        let choice = self.value(track_param(self.kind)?);
        (active && choice > 0).then(|| choice as usize - 1)
    }

    /// 시퀀스에 없는 트랙을 고른 효과는 트랙을 고르지 않은 것과 같다(FilmCraft: 트랙 매트 키는 그대로 두고, 복합
    /// 흐림과 그레이디언트 와이프는 자기 그림의 밝기를 읽는다).
    pub(crate) fn forget_missing_track(&mut self, video_tracks: usize) {
        if self.track().is_some_and(|n| n >= video_tracks)
            && let Some(i) = track_param(self.kind)
        {
            self.values[i] = 0;
        }
    }

    /// 화면을 다 가리던 그림이 이 효과 뒤에도 다 가리는지(투명한 곳을 만들지 않는지). 키프레임이 있으면 모든
    /// 키프레임 자리의 값에서도(키프레임 사이의 값은 그 사이에 있다).
    pub fn keeps_cover(&self) -> bool {
        self.covers() && self.keys.values().flatten().all(|k| self.at(k.at).covers())
    }

    /// 지금 고정 값에서 화면을 다 가리는지.
    fn covers(&self) -> bool {
        match self.kind {
            // 확대/축소면 남은 부분이 화면을 채운다.
            FxKind::Crop => (0..4).all(|i| self.value(i) == 0) || self.value(4) == 1,
            FxKind::LumaKey => false,
            // 다른 트랙을 읽는 효과는 그 트랙과 함께 겹쳐 그린다(트랙이 없으면 아무것도 하지 않는다).
            FxKind::TrackMatteKey | FxKind::CompoundBlur | FxKind::GradientWipeLegacy if self.track().is_some() => {
                false
            }
            FxKind::GradientWipeLegacy => self.value(0) == 0,
            // 에코가 없으면 그대로다. 혼합은 무게가 하나라도 있으면 가리고, 최소는 감쇠가 1보다 작으면 뒤의 장이 옅어
            // 투명해진다. 나머지는 지금 장이 온전히 남을 때(시작 강도 1).
            FxKind::Echo if self.value(0) == 0 || self.value(1) == 0 => true,
            // 안정기는 가장자리를 합성할 때만 늘 가린다(자동 비율은 분석한 흔들림이 최대 비율 안이어야 한다).
            FxKind::WarpStabilizer => self.value(4) == 3,
            // 시퀀스에 맞추면 클립이 화면을 채우게 키운 뒤 보이는 곳 안에서만 옮긴다. 다른 종횡비는 그림을 옮겨 가장자리가
            // 빈다.
            FxKind::AutoReframe => self.value(4) == 0,
            // 가운데 맞춤이나 여백 0은 화면을 다 가리는 그림을 옮기지 않는다.
            FxKind::AutoAlign => {
                (matches!(self.value(0), 0 | 2) || self.value(2) == 0)
                    && (matches!(self.value(1), 0 | 2) || self.value(3) == 0)
            }
            FxKind::Echo => match self.value(4) {
                6 => self.value(2) > 0,
                2 => self.value(2) == 100 && self.value(3) >= 100,
                _ => self.value(2) == 100,
            },
            FxKind::DropShadow => self.value(5) == 0,
            // 렌즈 왜곡은 그림 밖을 읽는 곳이 투명해진다.
            FxKind::LensDistortion => (0..3).all(|i| self.value(i) == 0),
            FxKind::EdgeFeather => self.value(0) == 0,
            FxKind::LinearWipe => self.value(0) == 0,
            FxKind::Invert => self.value(0) != 4,
            // 가장자리 픽셀을 반복하지 않으면 가장자리가 투명하게 번진다(레거시는 늘 반복하지 않는다).
            FxKind::GaussianBlur => self.value(0) == 0 || self.value(2) == 1,
            FxKind::GaussianBlurLegacy => self.value(0) == 0,
            // 알파를 흐리면서 가장자리를 반복하지 않을 때만 가장자리가 투명해진다.
            FxKind::ChannelBlur => self.value(4) == 1 || self.value(3) <= 6,
            // 마스크만 보이면 불투명하고, 아니면 알파를 뒤집거나 줄이지 않을 때만.
            FxKind::AlphaAdjust => self.value(3) == 1 || (self.value(2) == 0 && self.value(0) == 1000),
            FxKind::LogoCutout => false,
            // 빛만 남기면 빛이 없는 곳이 투명하다.
            FxKind::EdgeGlow => self.value(5) == 0,
            FxKind::VolumetricRays => self.value(6) == 0,
            FxKind::LongShadow => self.value(5) == 0,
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
            // 네 점(왼쪽 위, 오른쪽 위, 오른쪽 아래, 왼쪽 아래 차례, %)이 볼록하고 화면의 네 모서리를 다 품을 때만.
            FxKind::CornerPin => {
                let q = [(0, 1), (2, 3), (6, 7), (4, 5)].map(|(x, y)| (self.real(x), self.real(y)));
                let cross =
                    |o: (f64, f64), a: (f64, f64), b: (f64, f64)| (a.0 - o.0) * (b.1 - o.1) - (a.1 - o.1) * (b.0 - o.0);
                let sign = cross(q[0], q[1], q[2]).signum();
                (0..4).all(|i| cross(q[i], q[(i + 1) % 4], q[(i + 2) % 4]) * sign > 0.0)
                    && [(0.0, 0.0), (100.0, 0.0), (100.0, 100.0), (0.0, 100.0)]
                        .iter()
                        .all(|p| (0..4).all(|i| cross(q[i], q[(i + 1) % 4], *p) * sign >= 0.0))
            }
            FxKind::Magnify | FxKind::MagnifyLegacy => self.value(6) == 0,
            // 원이 화면 안이면 원 안의 표본도 원 안이다(반경은 짧은 변의 %라 어느 변의 %로 재도 그보다 작다).
            FxKind::Twirl | FxKind::TwirlLegacy => {
                let (r, x, y) = (self.real(1), self.real(2), self.real(3));
                self.value(0) == 0 || self.value(1) == 0 || (r <= x && x <= 100.0 - r && r <= y && y <= 100.0 - r)
            }
            // 중심이 화면 안이면 읽는 곳이 중심과 픽셀 사이라 화면 안이다.
            FxKind::Spherize => {
                self.value(0) < 5 || ((0.0..=100.0).contains(&self.real(1)) && (0.0..=100.0).contains(&self.real(2)))
            }
            FxKind::Basic3d => (0..3).all(|i| self.value(i) == 0),
            FxKind::Rotate3d => [0, 1, 2, 4].iter().all(|i| self.value(*i) == 0),
            // 배경을 채우거나, 여백·둥근 모서리가 없을 때만.
            FxKind::Spacer => {
                let margins = if self.value(4) == 1 { 1 } else { 4 };
                self.value(6) == 1 || ((0..margins).all(|i| self.value(i) == 0) && self.value(5) == 0)
            }
            // 간격 없이 정사각형으로 나눌 때만 칸이 화면을 채운다.
            FxKind::Clone => self.value(0) == self.value(1) && (self.value(2) == 0 || self.value(0) == 1),
            FxKind::Stroke => self.value(4) == 0 || self.value(1) == 0,
            // 흔들면 가장자리가 드러난다(아무것도 흔들지 않을 때만 덮는다).
            FxKind::CameraShake => (0..3).all(|i| self.value(i) == 0),
            FxKind::Wiggle => (1..4).all(|i| self.value(i) == 0),
            // 화면 안의 점을 중심으로 키우기만 하면 덮는다.
            FxKind::Grow | FxKind::Shrink => {
                self.value(0).min(self.value(1)) >= 1000
                    && (0.0..=100.0).contains(&self.real(2))
                    && (0.0..=100.0).contains(&self.real(3))
            }
            FxKind::Move => (0..4).all(|i| self.value(i) == 0),
            FxKind::Spin => {
                self.value(0) == 0
                    && self.value(4) >= 1000
                    && (0.0..=100.0).contains(&self.real(1))
                    && (0.0..=100.0).contains(&self.real(2))
            }
            FxKind::WaveWarp => self.value(0) == 0,
            _ => true,
        }
    }

    /// 모든 매개변수가 기본값이고 키프레임이 없는지.
    pub fn is_default(&self) -> bool {
        let params = self.kind.params();
        (0..params.len()).all(|i| self.value(i) == params[i].default) && self.extras.is_empty() && !self.has_keys()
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
    pub(crate) fn fx_mut(&mut self, clip: ClipId, index: usize) -> Result<&mut Fx, EditError> {
        self.fx_target(clip)?.fx.get_mut(index).ok_or(EditError::NoEffect)
    }

    /// 클립의 `index`번째 효과와, 재생 헤드 `at`(클립 안으로 맞춘다)의 원본 시각.
    fn fx_at(&mut self, clip: ClipId, index: usize, at: SeqFrame) -> Result<(&mut Fx, Tick), EditError> {
        let rate = self.frame_rate();
        let target = self.fx_target(clip)?;
        let tick = target.key_time(at, rate);
        Ok((target.fx.get_mut(index).ok_or(EditError::NoEffect)?, tick))
    }

    /// 효과의 매개변수 값을 재생 헤드 `at`의 값으로 바꾼다(범위 안으로 맞춘다). 시계가 켜진 매개변수는 `at`의
    /// 키프레임을 만들거나 고치고(새 키프레임은 앞 키프레임의 보간), 나머지는 고정 값을 바꾼다. 재설정(기본값들)도
    /// 키프레임은 지우지 않는다. 울트라 키의 설정을 바꾸면 그 설정의 값들을 쓴다(FilmCraft와 같다).
    pub fn set_fx(&mut self, clip: ClipId, index: usize, values: &[i32], at: SeqFrame) -> Result<(), EditError> {
        let (fx, tick) = self.fx_at(clip, index, at)?;
        let params = fx.kind.params();
        let mut fitted: Vec<i32> = (0..params.len())
            .map(|i| params[i].clamp(values.get(i).copied().unwrap_or(params[i].default)))
            .collect();
        let now: Vec<i32> = (0..params.len()).map(|i| fx.value_at(i, tick)).collect();
        if fx.kind == FxKind::UltraKey
            && fitted[ultra_key::SETTING] != now[ultra_key::SETTING]
            && let Some(row) = ultra_key::preset(fitted[ultra_key::SETTING])
        {
            fitted[ultra_key::PRESET_FIRST..ultra_key::PRESET_FIRST + row.len()].copy_from_slice(&row);
        }
        if fitted == now {
            return Err(EditError::Unchanged);
        }
        fx.values = (0..params.len()).map(|i| fx.value(i)).collect();
        for (i, v) in fitted.into_iter().enumerate() {
            match fx.keys.get_mut(&i).filter(|k| !k.is_empty()) {
                Some(keys) if v != now[i] => put_key(keys, tick, v, None),
                Some(_) => {}
                None => fx.values[i] = v,
            }
        }
        Ok(())
    }

    /// 매개변수의 시계를 켜거나 끈다. 켜면 재생 헤드 자리에 지금 값으로 첫 키프레임(선형)을 찍고, 끄면 재생 헤드
    /// 자리의 값을 남기고 키프레임을 모두 지운다(FilmCraft와 같다). 움직일 수 없는 매개변수는 거부한다.
    pub fn toggle_fx_animation(
        &mut self,
        clip: ClipId,
        index: usize,
        param: usize,
        at: SeqFrame,
    ) -> Result<(), EditError> {
        let (fx, tick) = self.fx_at(clip, index, at)?;
        if !fx.kind.animates(param) {
            return Err(EditError::NoEffect);
        }
        let now = fx.value_at(param, tick);
        if fx.is_animated(param) {
            fx.values = (0..fx.kind.params().len()).map(|i| fx.value(i)).collect();
            fx.values[param] = now;
            fx.keys.remove(&param);
        } else {
            fx.keys.insert(param, vec![Keyframe::new(tick, (now, 0))]);
        }
        Ok(())
    }

    /// 재생 헤드 자리에 키프레임이 있으면 지우고, 없으면 지금 값으로 찍는다(선형). 시계가 켜진 매개변수만 된다.
    /// 마지막 키프레임을 지우면 그 값이 남고 시계가 꺼진다.
    pub fn toggle_fx_keyframe(
        &mut self,
        clip: ClipId,
        index: usize,
        param: usize,
        at: SeqFrame,
    ) -> Result<(), EditError> {
        let (fx, tick) = self.fx_at(clip, index, at)?;
        if !fx.is_animated(param) {
            return Err(EditError::NotAnimated);
        }
        let now = fx.value_at(param, tick);
        let keys = fx.keys.get_mut(&param).expect("animated");
        match keys.iter().position(|k| k.at == tick) {
            Some(i) => {
                keys.remove(i);
                if keys.is_empty() {
                    fx.keys.remove(&param);
                    fx.values = (0..fx.kind.params().len()).map(|i| fx.value(i)).collect();
                    fx.values[param] = now;
                }
            }
            None => put_key(keys, tick, now, Some(Interp::Linear)),
        }
        Ok(())
    }

    /// 효과의 곡선·휠·LUT·글자 매개변수 하나를 바꾼다(`None`이면 기본값으로). 맞지 않는 값은 거부한다.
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
            (Form::Text { .. }, Some(Extra::Text(text))) if text.len() <= TEXT_MAX_BYTES => Some(Extra::Text(text)),
            _ => return Err(EditError::NoEffect),
        };
        // 기본값과 같으면 지운다(곡선은 대각선·빈 곡선, 휠은 가운데, 글자는 처음 글자).
        let default = |e: &Extra| match e {
            Extra::Point(0, 0) => true,
            Extra::Text(text) => matches!(form, Form::Text { default } if text == default),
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

/// `at`의 키프레임을 `value`로 만들거나 고친다(시각 순서를 지킨다). 새 키프레임의 보간은 `interp`, 없으면 앞
/// 키프레임의 것(맨 앞이면 선형, FilmCraft와 같다).
fn put_key(keys: &mut Vec<Keyframe>, at: Tick, value: i32, interp: Option<Interp>) {
    match keys.binary_search_by_key(&at, |k| k.at) {
        Ok(i) => keys[i].value = (value, 0),
        Err(i) => {
            let inherited = i.checked_sub(1).map_or(Interp::Linear, |prev| keys[prev].interp);
            keys.insert(
                i,
                Keyframe {
                    interp: interp.unwrap_or(inherited),
                    ..Keyframe::new(at, (value, 0))
                },
            );
        }
    }
}
