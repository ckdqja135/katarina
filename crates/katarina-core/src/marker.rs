//! 마커(FilmCraft `crates/project/src/track.rs`의 `Marker`, `crates/engine/src/marker_edit.rs`,
//! `crates/project/src/marker_url.rs`).
//!
//! - **시퀀스 마커**는 시퀀스 프레임(`Marker<SeqFrame>`), **소스 마커**는 원본 시각(`Marker<Tick>`)에 둔다. 소스
//!   모니터에 연 시퀀스의 소스 마커는 그 시퀀스의 시퀀스 마커다(FilmCraft와 같다).
//! - `len`이 0이면 점 마커, 0보다 크면 범위 마커다(단위는 `at`과 같다).
//! - 목록은 언제나 `at` 순이다(같은 자리의 마커는 넣은 순서대로, 여러 개일 수 있다).
//! - 끌어서 옮길 수 없다. 시간과 길이는 마커 편집에서만 바뀐다(FilmCraft와 같다).

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::edit::EditError;
use crate::label::{HexColor, Label};
use crate::model::{AssetId, MarkerId};
use crate::time::{SeqFrame, Tick};

/// 이름과 메모의 최대 바이트 수.
pub const MARKER_TEXT_MAX: usize = 65_536;
/// 작성자의 최대 바이트 수.
pub const MARKER_AUTHOR_MAX: usize = 1024;
/// URL의 최대 바이트 수.
pub const MARKER_URL_MAX: usize = 8192;
/// 시퀀스 마커 길이의 최대 프레임 수.
pub const MARKER_FRAMES_MAX: i64 = 10_000_000;
/// 한 번에 고칠 수 있는 마커 수.
pub const MARKER_BULK_MAX: usize = 100_000;

/// 마커 종류. 플래시 큐는 마커 ▸ 플래시 큐 마커 추가…로만 만든다(편집 대화상자에는 없다).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum MarkerKind {
    #[default]
    Comment,
    Chapter,
    Segmentation,
    WebLink,
    FlashCue,
}

impl MarkerKind {
    /// FilmCraft의 이름(마커 CSV의 종류 칸).
    pub fn name(self) -> &'static str {
        match self {
            MarkerKind::Comment => "Comment",
            MarkerKind::Chapter => "Chapter",
            MarkerKind::Segmentation => "Segmentation",
            MarkerKind::WebLink => "WebLink",
            MarkerKind::FlashCue => "FlashCue",
        }
    }
}

fn green() -> Label {
    Label::Green
}

fn is_green(label: &Label) -> bool {
    *label == Label::Green
}

fn is_zero(n: &i64) -> bool {
    *n == 0
}

fn is_default<T: Default + PartialEq>(v: &T) -> bool {
    *v == T::default()
}

/// 마커 하나. `T`는 시퀀스 마커면 [`SeqFrame`], 소스 마커면 [`Tick`]이다.
///
/// 옛 파일의 `{"at":30,"name":""}`은 초록 점 주석 마커로 읽고, 번호(0)는 읽은 뒤 새로 준다.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Marker<T = SeqFrame> {
    #[serde(default)]
    pub id: MarkerId,
    pub at: T,
    /// 길이(`at`과 같은 단위). 0이면 점 마커.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub len: i64,
    #[serde(default)]
    pub name: String,
    /// 메모.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub comment: String,
    /// 작성자. 운영체제 사용자로 채우지 않는다.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub author: String,
    #[serde(default, skip_serializing_if = "is_default")]
    pub kind: MarkerKind,
    #[serde(default = "green", skip_serializing_if = "is_green")]
    pub color: Label,
    /// 사용자 지정 색. 있으면 `color` 대신 보인다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_color: Option<HexColor>,
    /// 웹 링크 주소. 종류를 바꿔도 남는다.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub url: String,
}

impl<T> Marker<T> {
    /// 새 초록 점 주석 마커(번호는 넣을 때 준다).
    pub fn new(at: T) -> Self {
        Self {
            id: MarkerId(0),
            at,
            len: 0,
            name: String::new(),
            comment: String::new(),
            author: String::new(),
            kind: MarkerKind::Comment,
            color: Label::Green,
            custom_color: None,
            url: String::new(),
        }
    }

    /// 보이는 색.
    pub fn rgb(&self) -> [u8; 3] {
        self.custom_color.map_or_else(|| self.color.rgb(), |c| c.0)
    }

    /// 색의 이름: 기본 색이면 영어 이름, 사용자 지정 색이면 `#RRGGBB`(FilmCraft의 마커 CSV와 같다).
    pub fn color_name(&self) -> String {
        self.custom_color
            .map_or_else(|| self.color.name().to_string(), HexColor::hex)
    }

    /// 같은 마커를 다른 시간 단위로 본 것.
    pub fn retimed<U>(&self, at: U, len: i64) -> Marker<U> {
        Marker {
            id: self.id,
            at,
            len,
            name: self.name.clone(),
            comment: self.comment.clone(),
            author: self.author.clone(),
            kind: self.kind,
            color: self.color,
            custom_color: self.custom_color,
            url: self.url.clone(),
        }
    }
}

/// 마커 시간의 단위(시퀀스 프레임이나 틱).
pub trait MarkerTime: Copy + Ord {
    fn of(value: i64) -> Self;
    fn value(self) -> i64;
}

impl MarkerTime for SeqFrame {
    fn of(value: i64) -> Self {
        SeqFrame(value)
    }

    fn value(self) -> i64 {
        self.0
    }
}

impl MarkerTime for Tick {
    fn of(value: i64) -> Self {
        Tick(value)
    }

    fn value(self) -> i64 {
        self.0
    }
}

/// 마커 목록의 주인. 대화상자와 마커 패널은 주인을 늘 밝혀, 다른 시퀀스로 가도 열어 둔 목록을 고친다.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MarkerOwner {
    /// 시퀀스의 시퀀스 마커(프레임).
    Sequence(AssetId),
    /// 원본(소스 모니터)의 소스 마커(틱). 시퀀스면 그 시퀀스의 마커를 틱으로 본 것이다.
    Source(AssetId),
}

/// 마커 색: 기본 색이나 사용자 지정 색.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MarkerColor {
    Preset(Label),
    Custom(HexColor),
}

/// 마커 편집에서 바꿀 값(`None`은 그대로). 시간과 길이는 마커 하나만 고칠 때 쓰고, 단위는 주인의 것이다
/// (시퀀스는 프레임, 소스는 틱).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MarkerChange {
    pub name: Option<String>,
    pub comment: Option<String>,
    pub author: Option<String>,
    pub url: Option<String>,
    pub kind: Option<MarkerKind>,
    pub color: Option<MarkerColor>,
    pub at: Option<i64>,
    pub len: Option<i64>,
}

impl MarkerChange {
    /// 글 값의 한도(FilmCraft와 같다). 맞지 않으면 [`EditError::BadMarker`].
    pub(crate) fn check_text(&self) -> Result<(), EditError> {
        let text_ok = |v: &Option<String>| v.as_ref().is_none_or(|s| s.len() <= MARKER_TEXT_MAX);
        let author_ok = self
            .author
            .as_ref()
            .is_none_or(|a| a.len() <= MARKER_AUTHOR_MAX && !a.chars().any(char::is_control));
        let url_ok = self.url.as_ref().is_none_or(|u| {
            u.len() <= MARKER_URL_MAX
                && !u.chars().any(char::is_control)
                && (u.trim().is_empty() || web_url(u).is_some())
        });
        if text_ok(&self.name) && text_ok(&self.comment) && author_ok && url_ok {
            Ok(())
        } else {
            Err(EditError::BadMarker)
        }
    }
}

/// 주소가 인증 정보 없는 절대 HTTP·HTTPS 주소이면 브라우저에 넘길 주소(앞뒤 공백을 빼고 구성표와 호스트를
/// 소문자로). 비었거나 아니면 `None`(FilmCraft `marker_web_url`과 같은 규칙). 프로젝트의 글은 믿지 않으므로
/// 열기 전에 늘 이것을 거친다.
pub fn web_url(value: &str) -> Option<String> {
    if value.len() > MARKER_URL_MAX || value.chars().any(char::is_control) {
        return None;
    }
    let value = value.trim();
    let (scheme, rest) = value.split_once(':')?;
    let scheme = scheme.to_ascii_lowercase();
    if !matches!(scheme.as_str(), "http" | "https") || value.contains('\\') {
        return None;
    }
    let rest = rest.strip_prefix("//")?;
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(end);
    // 사용자 이름이나 암호가 있으면 받지 않는다.
    if authority.contains('@') {
        return None;
    }
    let (host, port) = match authority.strip_prefix('[') {
        // IPv6 주소.
        Some(inside) => {
            let (address, after) = inside.split_once(']')?;
            if address.is_empty() || !address.chars().all(|c| c.is_ascii_hexdigit() || c == ':' || c == '.') {
                return None;
            }
            (&authority[..address.len() + 2], after.strip_prefix(':'))
        }
        None => match authority.split_once(':') {
            Some((host, port)) => (host, Some(port)),
            None => (authority, None),
        },
    };
    let forbidden = |c: char| c.is_whitespace() || "#%/:<>?@[\\]^|".contains(c);
    if host.is_empty() || (!host.starts_with('[') && host.chars().any(forbidden)) {
        return None;
    }
    if let Some(port) = port
        && !port.is_empty()
        && !(port.bytes().all(|b| b.is_ascii_digit()) && port.parse::<u32>().is_ok_and(|p| p <= 65_535))
    {
        return None;
    }
    let host = host.to_ascii_lowercase();
    let port = port
        .filter(|p| !p.is_empty())
        .map_or(String::new(), |p| format!(":{p}"));
    let tail = if tail.is_empty() { "/" } else { tail };
    Some(format!("{scheme}://{host}{port}{tail}"))
}

/// 목록에서 `ids`(1–100000개, 모두 목록에 있어야 한다)를 고친다. `upper`가 있으면 시간과 끝이 `[0, upper)`
/// 안에 있어야 하고(소스 마커), 없으면 길이가 0–1000만 프레임이어야 한다(시퀀스 마커). 실패하면 목록은 그대로다.
pub(crate) fn edit<T: MarkerTime>(
    list: &mut [Marker<T>],
    ids: &[MarkerId],
    change: &MarkerChange,
    upper: Option<i64>,
) -> Result<(), EditError> {
    let chosen = chosen(list, ids)?;
    change.check_text()?;
    if chosen.len() > 1 && (change.at.is_some() || change.len.is_some()) {
        return Err(EditError::BadMarker);
    }
    for m in list.iter().filter(|m| chosen.contains(&m.id)) {
        if change.at.is_none() && change.len.is_none() {
            continue;
        }
        let at = change.at.unwrap_or(m.at.value());
        let len = change.len.unwrap_or(m.len);
        let end = at.checked_add(len).ok_or(EditError::BadMarker)?;
        let fits = match upper {
            Some(upper) => at >= 0 && at < upper && len >= 0 && end <= upper,
            None => at >= 0 && (0..=MARKER_FRAMES_MAX).contains(&len),
        };
        if !fits {
            return Err(EditError::BadMarker);
        }
    }
    for m in list.iter_mut().filter(|m| chosen.contains(&m.id)) {
        if let Some(v) = &change.name {
            m.name.clone_from(v);
        }
        if let Some(v) = &change.comment {
            m.comment.clone_from(v);
        }
        if let Some(v) = &change.author {
            m.author.clone_from(v);
        }
        if let Some(v) = &change.url {
            m.url = v.trim().to_string();
        }
        if let Some(kind) = change.kind {
            m.kind = kind;
        }
        match change.color {
            Some(MarkerColor::Preset(label)) => {
                m.color = label;
                m.custom_color = None;
            }
            Some(MarkerColor::Custom(hex)) => m.custom_color = Some(hex),
            None => {}
        }
        if let Some(at) = change.at {
            m.at = T::of(at);
        }
        if let Some(len) = change.len {
            m.len = len;
        }
    }
    list.sort_by_key(|m| m.at);
    Ok(())
}

/// 읽어 들인 목록을 맞춘다: 번호가 없는(옛 파일, 0) 마커와 앞의 마커와 번호가 같은 마커에 `fresh`로 새 번호를
/// 주고 시간순으로 놓는다. 시간이나 길이가 음수거나 끝이 넘치면 `false`(망가진 파일).
pub(crate) fn settle_loaded<T: MarkerTime>(list: &mut [Marker<T>], mut fresh: impl FnMut() -> u64) -> bool {
    let mut seen = BTreeSet::new();
    for m in list.iter_mut() {
        if m.id == MarkerId(0) || !seen.insert(m.id) {
            m.id = MarkerId(fresh());
            seen.insert(m.id);
        }
    }
    list.sort_by_key(|m| m.at);
    list.iter()
        .all(|m| m.at.value() >= 0 && m.len >= 0 && m.at.value().checked_add(m.len).is_some())
}

/// 목록에서 `ids`(1–100000개, 모두 목록에 있어야 한다)를 지운다.
pub(crate) fn delete<T>(list: &mut Vec<Marker<T>>, ids: &[MarkerId]) -> Result<(), EditError> {
    let chosen = chosen(list, ids)?;
    list.retain(|m| !chosen.contains(&m.id));
    Ok(())
}

fn chosen<T>(list: &[Marker<T>], ids: &[MarkerId]) -> Result<BTreeSet<MarkerId>, EditError> {
    if ids.is_empty() || ids.len() > MARKER_BULK_MAX {
        return Err(EditError::BadMarker);
    }
    let chosen: BTreeSet<MarkerId> = ids.iter().copied().collect();
    if chosen.iter().all(|id| list.iter().any(|m| m.id == *id)) {
        Ok(chosen)
    } else {
        Err(EditError::NoMarker)
    }
}

/// 리플 편집이 `from`에서 시퀀스를 `shift`프레임 밀거나 당길 때 시퀀스 마커를 따라 옮긴다(마커 ▸ 시퀀스 마커
/// 리플이 켜져 있을 때, FilmCraft `ripple_markers`와 같다). 당길 때(`shift < 0`)는 지워진 구간
/// `[from + shift, from)`의 마커를 지운다. 시작만 보고, 범위 마커의 길이는 그대로다.
pub fn ripple_markers(markers: &mut Vec<Marker>, from: i64, shift: i64) {
    if shift == 0 {
        return;
    }
    if shift < 0 {
        markers.retain(|m| !(m.at.0 >= from + shift && m.at.0 < from));
    }
    for m in markers.iter_mut().filter(|m| m.at.0 >= from) {
        m.at.0 += shift;
    }
    markers.sort_by_key(|m| m.at);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn web_addresses_are_parsed_and_other_handlers_are_rejected() {
        assert_eq!(
            web_url(" HTTPS://Example.com/review?q=a%20b#shot ").as_deref(),
            Some("https://example.com/review?q=a%20b#shot")
        );
        assert_eq!(
            web_url("http://localhost:8080/review").as_deref(),
            Some("http://localhost:8080/review")
        );
        assert!(web_url("https://例え.テスト/場面").is_some());
        for bad in [
            "",
            "example.com",
            "//example.com",
            "https:",
            "https:example.com",
            "https://",
            "https://a:99999",
            "https://a\\b",
            "https://user:pass@example.com",
            "file:///tmp/a",
            "javascript:alert(1)",
            "data:text/html,test",
            "mailto:a@example.com",
            "custom://app",
            "https://exa\nmple.com",
            "https://a\0",
            "https://a\t",
        ] {
            assert_eq!(web_url(bad), None, "{bad:?}");
        }
        assert!(web_url(&format!("https://example.com/{}", "a".repeat(8192))).is_none());
    }

    #[test]
    fn a_legacy_marker_loads_as_a_green_point_comment_without_an_author() {
        let marker: Marker = serde_json::from_str(r#"{"at":30,"name":""}"#).unwrap();
        assert_eq!(marker, Marker::new(SeqFrame(30)));
        assert_eq!(marker.color, Label::Green);
        assert!(marker.author.is_empty() && marker.url.is_empty() && marker.custom_color.is_none());
        // 기본값은 쓰지 않는다(옛 판이 그대로 읽는다).
        let mut marker = Marker::new(SeqFrame(30));
        marker.id = MarkerId(7);
        assert_eq!(serde_json::to_string(&marker).unwrap(), r#"{"id":7,"at":30,"name":""}"#);
        marker.color = Label::Magenta;
        marker.custom_color = HexColor::parse("#ffffff");
        let back: Marker = serde_json::from_str(&serde_json::to_string(&marker).unwrap()).unwrap();
        assert_eq!(back, marker);
        assert_eq!(back.rgb(), [255, 255, 255]);
        assert_eq!(back.color_name(), "#FFFFFF");
    }

    #[test]
    fn ripple_deletes_markers_in_a_closed_span_and_moves_later_ones() {
        let mut markers: Vec<Marker> = [30, 200].map(|f| Marker::new(SeqFrame(f))).to_vec();
        // 24–47을 지우면(끝 48에서 24프레임 당김) 30은 지워지고 200은 176으로.
        ripple_markers(&mut markers, 48, -24);
        assert_eq!(markers.iter().map(|m| m.at.0).collect::<Vec<_>>(), [176]);
        // 100에 12프레임을 넣으면 뒤만 민다.
        let mut markers: Vec<Marker> = [30, 200].map(|f| Marker::new(SeqFrame(f))).to_vec();
        ripple_markers(&mut markers, 100, 12);
        assert_eq!(markers.iter().map(|m| m.at.0).collect::<Vec<_>>(), [30, 212]);
    }
}
