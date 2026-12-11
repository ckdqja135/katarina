//! 레이블 색(FilmCraft `crates/project/src/label.rs`, `marker_color.rs`): 16가지 기본 색과 `#RRGGBB` 사용자 지정 색.
//!
//! 마커가 쓰고, 프로젝트 패널의 항목·클립 레이블도 같은 색을 쓴다(FilmCraft와 같다).

use katarina_i18n::tn;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// 프리미어의 레이블 색 16가지. 파일에는 영어 이름(`"Green"`)으로 쓴다.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Label {
    Violet,
    Iris,
    Caribbean,
    Lavender,
    Cerulean,
    Forest,
    Rose,
    Mango,
    Purple,
    Blue,
    Teal,
    Magenta,
    Tan,
    Green,
    Brown,
    Yellow,
}

impl Label {
    /// 메뉴와 견본의 순서.
    pub const ALL: [Label; 16] = [
        Label::Violet,
        Label::Iris,
        Label::Caribbean,
        Label::Lavender,
        Label::Cerulean,
        Label::Forest,
        Label::Rose,
        Label::Mango,
        Label::Purple,
        Label::Blue,
        Label::Teal,
        Label::Magenta,
        Label::Tan,
        Label::Green,
        Label::Brown,
        Label::Yellow,
    ];

    /// FilmCraft의 영어 이름(마커 CSV의 색 칸).
    pub fn name(self) -> &'static str {
        match self {
            Label::Violet => "Violet",
            Label::Iris => "Iris",
            Label::Caribbean => "Caribbean",
            Label::Lavender => "Lavender",
            Label::Cerulean => "Cerulean",
            Label::Forest => "Forest",
            Label::Rose => "Rose",
            Label::Mango => "Mango",
            Label::Purple => "Purple",
            Label::Blue => "Blue",
            Label::Teal => "Teal",
            Label::Magenta => "Magenta",
            Label::Tan => "Tan",
            Label::Green => "Green",
            Label::Brown => "Brown",
            Label::Yellow => "Yellow",
        }
    }

    /// 원래 이름(FilmCraft 한국어 번역). 설정 ▸ 레이블의 기본 이름으로 설정 파일에 남으므로 한국어 그대로 돌려주고, 화면에는
    /// `katarina_i18n::t_dyn`으로 옮겨 보인다.
    pub fn title(self) -> &'static str {
        match self {
            Label::Violet => tn!("바이올렛"),
            Label::Iris => tn!("아이리스"),
            Label::Caribbean => tn!("캐리비안"),
            Label::Lavender => tn!("라벤더"),
            Label::Cerulean => tn!("세룰리안"),
            Label::Forest => tn!("포레스트"),
            Label::Rose => tn!("로즈"),
            Label::Mango => tn!("망고"),
            Label::Purple => tn!("보라"),
            Label::Blue => tn!("파랑"),
            Label::Teal => tn!("청록"),
            Label::Magenta => tn!("마젠타"),
            Label::Tan => tn!("황갈색"),
            Label::Green => tn!("초록"),
            Label::Brown => tn!("갈색"),
            Label::Yellow => tn!("노랑"),
        }
    }

    /// 색 값(FilmCraft와 같다).
    pub fn rgb(self) -> [u8; 3] {
        match self {
            Label::Violet => [0x38, 0x0e, 0xa7],
            Label::Iris => [0x1d, 0x4a, 0x64],
            Label::Caribbean => [0x35, 0x54, 0x18],
            Label::Lavender => [0x6b, 0x1c, 0x82],
            Label::Cerulean => [0x23, 0x53, 0x5a],
            Label::Forest => [0x40, 0x4a, 0x11],
            Label::Rose => [0x80, 0x18, 0x36],
            Label::Mango => [0x80, 0x3f, 0x17],
            Label::Purple => [0x59, 0x0d, 0xb0],
            Label::Blue => [0x19, 0x2d, 0x94],
            Label::Teal => [0x1f, 0x4d, 0x45],
            Label::Magenta => [0x79, 0x1c, 0x56],
            Label::Tan => [0x6c, 0x5b, 0x47],
            Label::Green => [0x29, 0x5c, 0x2d],
            Label::Brown => [0x58, 0x3d, 0x14],
            Label::Yellow => [0x6e, 0x66, 0x28],
        }
    }
}

/// 정확한 sRGB 사용자 지정 색. 파일에는 `"#RRGGBB"`로 쓴다.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct HexColor(pub [u8; 3]);

impl HexColor {
    /// `#RRGGBB`나 `RRGGBB`(대소문자 무시). 그 밖은 `None`.
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.strip_prefix('#').unwrap_or(text);
        if text.len() != 6 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let byte = |at: usize| u8::from_str_radix(&text[at..at + 2], 16).ok();
        Some(Self([byte(0)?, byte(2)?, byte(4)?]))
    }

    /// `#RRGGBB`(대문자).
    pub fn hex(self) -> String {
        let [r, g, b] = self.0;
        format!("#{r:02X}{g:02X}{b:02X}")
    }
}

impl Serialize for HexColor {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.hex())
    }
}

impl<'de> Deserialize<'de> for HexColor {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        Self::parse(&text).ok_or_else(|| serde::de::Error::custom("expected a six-digit sRGB hex color (#RRGGBB)"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_round_trip_and_hostile_input() {
        let color: HexColor = serde_json::from_str("\"#aBcD09\"").unwrap();
        assert_eq!(color.0, [171, 205, 9]);
        assert_eq!(serde_json::to_string(&color).unwrap(), "\"#ABCD09\"");
        for s in ["", "#FFF", "#12345678", "#GG0000", "€abc", "000000 "] {
            assert!(HexColor::parse(s).is_none(), "{s}");
        }
    }

    #[test]
    fn labels_have_sixteen_distinct_colours_and_names() {
        let mut names: Vec<&str> = Label::ALL.iter().map(|l| l.name()).collect();
        names.dedup();
        assert_eq!(names.len(), 16);
        assert_eq!(Label::Green.rgb(), [0x29, 0x5c, 0x2d]);
        assert_eq!(serde_json::to_string(&Label::Mango).unwrap(), "\"Mango\"");
    }
}
