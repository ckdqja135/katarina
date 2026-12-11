//! 불투명도의 혼합 모드(FilmCraft `crates/project/src/effect.rs`의 `blend`, 프리미어와 같은 27개). 키프레임이 없는
//! 고르기 값이다. 그리는 방법은 `katarina_media::blend`에 있다.

use katarina_i18n::{t, tc};
use serde::{Deserialize, Serialize};

/// 혼합 모드(메뉴 순서).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Blend {
    #[default]
    Normal,
    Dissolve,
    Darken,
    Multiply,
    ColorBurn,
    LinearBurn,
    DarkerColor,
    Lighten,
    Screen,
    ColorDodge,
    LinearDodge,
    LighterColor,
    Overlay,
    SoftLight,
    HardLight,
    VividLight,
    LinearLight,
    PinLight,
    HardMix,
    Difference,
    Exclusion,
    Subtract,
    Divide,
    Hue,
    Saturation,
    Color,
    Luminosity,
}

impl Blend {
    /// 메뉴 순서.
    pub const ALL: [Blend; 27] = [
        Blend::Normal,
        Blend::Dissolve,
        Blend::Darken,
        Blend::Multiply,
        Blend::ColorBurn,
        Blend::LinearBurn,
        Blend::DarkerColor,
        Blend::Lighten,
        Blend::Screen,
        Blend::ColorDodge,
        Blend::LinearDodge,
        Blend::LighterColor,
        Blend::Overlay,
        Blend::SoftLight,
        Blend::HardLight,
        Blend::VividLight,
        Blend::LinearLight,
        Blend::PinLight,
        Blend::HardMix,
        Blend::Difference,
        Blend::Exclusion,
        Blend::Subtract,
        Blend::Divide,
        Blend::Hue,
        Blend::Saturation,
        Blend::Color,
        Blend::Luminosity,
    ];

    /// 효과 컨트롤의 이름(FilmCraft 한국어 용어).
    pub fn name(self) -> &'static str {
        match self {
            Blend::Normal => tc!("blend", "표준"),
            Blend::Dissolve => t!("디졸브"),
            Blend::Darken => t!("어둡게 하기"),
            Blend::Multiply => t!("곱하기"),
            Blend::ColorBurn => t!("색상 번"),
            Blend::LinearBurn => t!("선형 번"),
            Blend::DarkerColor => t!("더 어두운 색상"),
            Blend::Lighten => t!("밝게 하기"),
            Blend::Screen => t!("스크린"),
            Blend::ColorDodge => t!("색상 닷지"),
            Blend::LinearDodge => t!("선형 닷지(추가)"),
            Blend::LighterColor => t!("밝은 색상"),
            Blend::Overlay => t!("오버레이"),
            Blend::SoftLight => t!("소프트 라이트"),
            Blend::HardLight => t!("하드 라이트"),
            Blend::VividLight => t!("선명한 라이트"),
            Blend::LinearLight => t!("선형 라이트"),
            Blend::PinLight => t!("핀 라이트"),
            Blend::HardMix => t!("하드 혼합"),
            Blend::Difference => t!("차이"),
            Blend::Exclusion => tc!("blend", "제외"),
            Blend::Subtract => t!("빼기"),
            Blend::Divide => t!("나누기"),
            Blend::Hue => t!("색조"),
            Blend::Saturation => t!("채도"),
            Blend::Color => t!("색상"),
            Blend::Luminosity => t!("광도"),
        }
    }

    pub fn is_normal(&self) -> bool {
        *self == Blend::Normal
    }
}
