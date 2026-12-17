//! 유튜브에 올리기(YouTube Data API v3): 로그인, 영상 정보, 올리기.
//!
//! - 로그인은 설치형 앱의 OAuth 2.0이다([`oauth`]). 기본 브라우저로 Google 동의 화면을 열고, 이 컴퓨터(127.0.0.1)의
//!   빈 포트로 돌아오는 주소를 받는다(PKCE S256, 무작위 `state`). 권한은 영상 올리기(`youtube.upload`)뿐이다.
//! - 갱신 토큰과 사용자가 넣은 클라이언트 보안 비밀번호는 운영체제 키체인에만 둔다([`Keychain`], AI 키와 다른 항목).
//!   접근 토큰은 메모리에만 두고 만료되면 갱신한다. 로그아웃하면 토큰을 취소하고 지운다.
//! - OAuth 클라이언트는 사용자가 Google Cloud에서 만든 "데스크톱 앱" 클라이언트, 없으면 빌드에 넣은 클라이언트
//!   (`KATARINA_YOUTUBE_CLIENT_ID`·`KATARINA_YOUTUBE_CLIENT_SECRET`)다([`Client`]).
//! - 올리기는 이어 올릴 수 있는 업로드다([`upload()`]). 연결이 끊기면 서버가 받은 곳을 묻고 그다음부터 보낸다.
//! - 요청은 AI와 같은 전송([`crate::ai::Http`])으로 보낸다. 테스트는 키 보관소와 전송을 바꿔 끼운다
//!   ([`MemorySecrets`]): 실제 키체인과 네트워크는 쓰지 않는다.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use katarina_i18n::{t, tf, tn};
use serde::{Deserialize, Serialize};

use crate::ai::{Http, HttpError, Reply};

#[cfg(test)]
mod fake;
pub mod oauth;
pub mod pkce;
mod upload;

pub use upload::{MAX_BYTES, Uploaded, upload};

/// 빌드에 넣은 OAuth 클라이언트(넣은 빌드만).
const BUILT_IN_ID: Option<&str> = option_env!("KATARINA_YOUTUBE_CLIENT_ID");
const BUILT_IN_SECRET: Option<&str> = option_env!("KATARINA_YOUTUBE_CLIENT_SECRET");

/// 유튜브 설정(설정 파일에 남는다). 보안 비밀번호와 토큰은 여기 두지 않고 키체인에 둔다.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct YoutubePrefs {
    /// 사용자가 넣은 OAuth 클라이언트 ID. 비면 빌드에 넣은 클라이언트를 쓴다.
    pub client_id: String,
}

/// Google OAuth 클라이언트.
#[derive(Clone, PartialEq, Eq)]
pub struct Client {
    pub id: String,
    /// 보안 비밀번호. 데스크톱 앱 클라이언트는 없어도 된다고 Google이 적는다.
    pub secret: Option<String>,
}

impl fmt::Debug for Client {
    /// 보안 비밀번호는 있는지만 보인다.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Client")
            .field("id", &self.id)
            .field("secret", &self.secret.as_ref().map(|_| "…"))
            .finish()
    }
}

impl Client {
    /// 빌드에 넣은 클라이언트.
    pub fn built_in() -> Option<Client> {
        let id = BUILT_IN_ID.filter(|id| !id.is_empty())?;
        Some(Client {
            id: id.to_string(),
            secret: BUILT_IN_SECRET.filter(|s| !s.is_empty()).map(str::to_string),
        })
    }
}

/// 클라이언트 ID가 Google OAuth 클라이언트 ID 꼴인지(`….apps.googleusercontent.com`).
pub fn check_client_id(id: &str) -> Result<(), String> {
    let plain = id.chars().all(|c| c.is_ascii_alphanumeric() || "-._".contains(c));
    if !plain || !id.ends_with(".apps.googleusercontent.com") || id.len() <= ".apps.googleusercontent.com".len() {
        return Err(t!("클라이언트 ID는 ….apps.googleusercontent.com 꼴입니다.").into());
    }
    Ok(())
}

/// 클라이언트 보안 비밀번호가 받을 만한지: 공백·따옴표 없는 ASCII이고 너무 짧지 않다.
pub fn check_client_secret(secret: &str) -> Result<(), String> {
    if secret.chars().count() < 8 {
        return Err(t!("보안 비밀번호가 너무 짧습니다.").into());
    }
    if !secret.chars().all(|c| c.is_ascii_graphic() && c != '"' && c != '\\') {
        return Err(t!("보안 비밀번호에 쓸 수 없는 글자가 있습니다.").into());
    }
    Ok(())
}

/// 키체인에 두는 것.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Secret {
    /// Google이 준 갱신 토큰(로그인한 상태).
    RefreshToken,
    /// 사용자가 넣은 OAuth 클라이언트의 보안 비밀번호.
    ClientSecret,
}

impl Secret {
    /// 키체인 항목의 계정 이름.
    #[cfg_attr(not(any(target_os = "macos", target_os = "windows")), allow(dead_code))]
    fn account(self) -> &'static str {
        match self {
            Secret::RefreshToken => "refresh-token",
            Secret::ClientSecret => "client-secret",
        }
    }
}

/// 토큰과 보안 비밀번호를 두는 곳.
pub trait SecretStore: Send + Sync {
    fn get(&self, secret: Secret) -> Result<Option<String>, String>;
    fn set(&self, secret: Secret, value: &str) -> Result<(), String>;
    fn delete(&self, secret: Secret) -> Result<(), String>;
}

/// 운영체제 키체인(macOS 키체인, Windows 자격 증명 관리자). AI 키와 다른 서비스 이름을 쓴다. 다른 운영체제에서는
/// 두지 않는다.
pub struct Keychain;

/// 키체인 항목의 서비스 이름.
#[cfg(any(target_os = "macos", target_os = "windows"))]
const KEYCHAIN_SERVICE: &str = "Katarina YouTube";

#[cfg(any(target_os = "macos", target_os = "windows"))]
impl SecretStore for Keychain {
    fn get(&self, secret: Secret) -> Result<Option<String>, String> {
        let entry = keyring::Entry::new(KEYCHAIN_SERVICE, secret.account()).map_err(crate::ai::keychain_error)?;
        match entry.get_password() {
            Ok(value) => Ok(Some(value)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(crate::ai::keychain_error(e)),
        }
    }

    fn set(&self, secret: Secret, value: &str) -> Result<(), String> {
        let entry = keyring::Entry::new(KEYCHAIN_SERVICE, secret.account()).map_err(crate::ai::keychain_error)?;
        entry.set_password(value).map_err(crate::ai::keychain_error)
    }

    fn delete(&self, secret: Secret) -> Result<(), String> {
        let entry = keyring::Entry::new(KEYCHAIN_SERVICE, secret.account()).map_err(crate::ai::keychain_error)?;
        match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(crate::ai::keychain_error(e)),
        }
    }
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
impl SecretStore for Keychain {
    fn get(&self, _: Secret) -> Result<Option<String>, String> {
        Ok(None)
    }

    fn set(&self, _: Secret, _: &str) -> Result<(), String> {
        Err(t!("이 운영체제에서는 키를 키체인에 저장할 수 없습니다.").into())
    }

    fn delete(&self, _: Secret) -> Result<(), String> {
        Ok(())
    }
}

/// 메모리에만 두는 보관소(테스트).
#[derive(Default)]
pub struct MemorySecrets(Mutex<BTreeMap<Secret, String>>);

impl SecretStore for MemorySecrets {
    fn get(&self, secret: Secret) -> Result<Option<String>, String> {
        Ok(self.0.lock().unwrap().get(&secret).cloned())
    }

    fn set(&self, secret: Secret, value: &str) -> Result<(), String> {
        self.0.lock().unwrap().insert(secret, value.to_string());
        Ok(())
    }

    fn delete(&self, secret: Secret) -> Result<(), String> {
        self.0.lock().unwrap().remove(&secret);
        Ok(())
    }
}

/// 메모리에만 두는 접근 토큰.
#[derive(Clone)]
pub struct Access {
    token: String,
    expires: Instant,
}

impl fmt::Debug for Access {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Access")
            .field("expires", &self.expires)
            .finish_non_exhaustive()
    }
}

impl Access {
    /// `lifetime` 뒤에 만료되는 토큰.
    pub fn new(token: String, lifetime: Duration) -> Access {
        Access {
            token,
            expires: Instant::now() + lifetime,
        }
    }

    /// 아직 1분 넘게 쓸 수 있다.
    pub fn fresh(&self) -> bool {
        Instant::now() + Duration::from_secs(60) < self.expires
    }
}

/// 로그인한 계정: 클라이언트, 갱신 토큰, 접근 토큰.
#[derive(Clone)]
pub struct Auth {
    pub client: Client,
    pub refresh: String,
    pub access: Option<Access>,
}

impl fmt::Debug for Auth {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Auth")
            .field("client", &self.client)
            .field("access", &self.access)
            .finish_non_exhaustive()
    }
}

impl Auth {
    /// 쓸 수 있는 접근 토큰. 없거나 곧 만료되면 갱신 토큰으로 새로 받는다.
    pub fn token(&mut self, http: &dyn Http, cancel: &AtomicBool) -> Result<String, YoutubeError> {
        if let Some(access) = self.access.as_ref().filter(|a| a.fresh()) {
            return Ok(access.token.clone());
        }
        let granted = oauth::refresh(http, &self.client, &self.refresh, cancel)?;
        if let Some(refresh) = granted.refresh {
            self.refresh = refresh;
        }
        let token = granted.access.token.clone();
        self.access = Some(granted.access);
        Ok(token)
    }

    /// 서버가 접근 토큰을 받지 않았다: 다음에 새로 받는다.
    pub fn expire(&mut self) {
        self.access = None;
    }
}

/// 로그인·올리기가 실패한 까닭(화면에 보일 문장, 토큰은 들어 있지 않다).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum YoutubeError {
    Cancelled,
    /// 다시 로그인해야 한다(갱신 토큰이 취소됐거나 만료됐다, 권한이 모자란다).
    SignInAgain,
    Message(String),
}

impl YoutubeError {
    /// 화면에 보일 문장.
    pub fn text(&self) -> String {
        match self {
            YoutubeError::Cancelled => t!("취소했습니다.").into(),
            YoutubeError::SignInAgain => t!("Google 로그인이 만료됐거나 취소됐습니다. 다시 로그인하세요.").into(),
            YoutubeError::Message(m) => m.clone(),
        }
    }
}

/// 응답을 받지 못했을 때의 문장.
pub fn http_error(error: HttpError) -> YoutubeError {
    match error {
        HttpError::Cancelled => YoutubeError::Cancelled,
        HttpError::Offline => {
            YoutubeError::Message(t!("Google에 연결하지 못했습니다. 인터넷 연결을 확인하세요.").into())
        }
        HttpError::TimedOut => YoutubeError::Message(
            t!("Google의 응답이 너무 늦어 멈췄습니다. 인터넷 연결을 확인하고 다시 하세요.").into(),
        ),
        HttpError::Failed(detail) => {
            log::warn!("YouTube request failed: {detail}");
            YoutubeError::Message(t!("Google에 요청을 보내지 못했습니다(curl을 실행하지 못했습니다).").into())
        }
    }
}

/// Google API 오류 응답의 까닭(`error.errors[0].reason`, 없으면 `error.details[].reason`)과 설명.
fn google_error(body: &[u8]) -> (Option<String>, Option<String>) {
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(body) else {
        return (None, None);
    };
    let error = &value["error"];
    let reason = error["errors"][0]["reason"]
        .as_str()
        .or_else(|| error["details"].as_array()?.iter().find_map(|d| d["reason"].as_str()))
        .map(str::to_string);
    let message = error["message"].as_str().and_then(|m| {
        // 200자까지, 토큰처럼 보이는 긴 낱말은 뺀다.
        let words: Vec<&str> = m
            .split_whitespace()
            .map(|w| if w.len() > 40 { "…" } else { w })
            .collect();
        let short: String = words.join(" ").chars().take(200).collect();
        (!short.is_empty()).then_some(short)
    });
    (reason, message)
}

/// 성공이 아닌 YouTube API 응답의 문장.
pub fn status_error(reply: &Reply) -> YoutubeError {
    let (reason, message) = google_error(&reply.body);
    let status = reply.status;
    log::warn!("YouTube answered HTTP {status} ({})", reason.as_deref().unwrap_or("-"));
    let text: String = match (status, reason.as_deref()) {
        (_, Some("quotaExceeded")) => t!(
            "이 Google Cloud 프로젝트의 오늘 YouTube API 할당량을 다 썼습니다(기본은 하루 영상 100개). 태평양 시간 자정이 지나면 다시 올릴 수 있습니다."
        )
        .into(),
        (_, Some("uploadLimitExceeded")) => {
            t!("이 채널이 하루에 올릴 수 있는 영상 수를 넘었습니다. 나중에 다시 하세요.").into()
        }
        (_, Some("rateLimitExceeded" | "userRateLimitExceeded")) => {
            t!("요청이 너무 잦습니다. 잠시 뒤에 다시 하세요.").into()
        }
        (413, _) | (_, Some("uploadTooLarge")) => too_large(),
        (_, Some("youtubeSignupRequired")) => t!(
            "이 Google 계정에는 YouTube 채널이 없습니다. YouTube에서 채널을 만든 뒤 다시 하세요."
        )
        .into(),
        (_, Some("authenticatedUserAccountSuspended")) => t!("이 YouTube 계정은 정지됐습니다.").into(),
        (_, Some("authenticatedUserAccountClosed")) => t!("이 YouTube 계정은 해지됐습니다.").into(),
        (_, Some("accessNotConfigured" | "SERVICE_DISABLED")) => t!(
            "이 Google Cloud 프로젝트에서 YouTube Data API v3를 켜지 않았습니다. Google Cloud 콘솔에서 켠 뒤 다시 하세요."
        )
        .into(),
        (401, _) | (_, Some("insufficientPermissions" | "authError" | "expired")) => {
            return YoutubeError::SignInAgain;
        }
        (_, Some("invalidTitle")) => t!("YouTube가 제목을 받지 않았습니다. 제목을 고치세요.").into(),
        (_, Some("invalidDescription")) => t!("YouTube가 설명을 받지 않았습니다. 설명을 고치세요.").into(),
        (_, Some("invalidTags")) => t!("YouTube가 태그를 받지 않았습니다. 태그를 고치세요.").into(),
        (_, Some("invalidCategoryId")) => t!("YouTube가 카테고리를 받지 않았습니다. 다른 카테고리를 고르세요.").into(),
        (_, Some("forbiddenPrivacySetting")) => {
            t!("이 공개 범위로는 올릴 수 없습니다. 다른 공개 범위를 고르세요.").into()
        }
        (403, _) => t!(
            "YouTube가 이 계정의 업로드를 받지 않았습니다. 채널 상태를 확인하거나 잠시 뒤에 다시 하세요."
        )
        .into(),
        (500..=599, _) => tf!("YouTube 서버에 문제가 있습니다(HTTP {status}). 잠시 뒤에 다시 하세요.", status),
        (_, _) => match message {
            Some(why) => tf!("YouTube가 요청을 받지 않았습니다(HTTP {status}): {why}", status, why),
            None => tf!("YouTube에서 오류가 났습니다(HTTP {status}).", status),
        },
    };
    YoutubeError::Message(text)
}

/// 파일이 YouTube의 크기 한도를 넘었다.
fn too_large() -> String {
    t!("파일이 YouTube의 크기 한도(256 GB)를 넘었습니다.").into()
}

/// 공개 범위(`status.privacyStatus`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Privacy {
    #[default]
    Private,
    Unlisted,
    Public,
}

impl Privacy {
    pub const ALL: [Privacy; 3] = [Privacy::Private, Privacy::Unlisted, Privacy::Public];

    /// API에 보내는 값.
    pub fn api(self) -> &'static str {
        match self {
            Privacy::Private => "private",
            Privacy::Unlisted => "unlisted",
            Privacy::Public => "public",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Privacy::Private => t!("비공개"),
            Privacy::Unlisted => t!("일부 공개"),
            Privacy::Public => t!("공개"),
        }
    }
}

/// 고를 수 있는 카테고리(`snippet.categoryId`와 이름). YouTube가 영상에 붙일 수 있게 하는 흔한 것들이다.
pub const CATEGORIES: [(&str, &str); 15] = [
    ("1", tn!("영화/애니메이션")),
    ("2", tn!("자동차/교통")),
    ("10", tn!("음악")),
    ("15", tn!("애완동물/동물")),
    ("17", tn!("스포츠")),
    ("19", tn!("여행/이벤트")),
    ("20", tn!("게임")),
    ("22", tn!("인물/블로그")),
    ("23", tn!("코미디")),
    ("24", tn!("엔터테인먼트")),
    ("25", tn!("뉴스/정치")),
    ("26", tn!("노하우/스타일")),
    ("27", tn!("교육")),
    ("28", tn!("과학기술")),
    ("29", tn!("비영리/사회운동")),
];

/// 처음 카테고리(인물/블로그).
pub const DEFAULT_CATEGORY: &str = "22";
/// 제목의 가장 긴 길이(글자).
pub const TITLE_MAX: usize = 100;
/// 설명의 가장 긴 길이(글자).
pub const DESCRIPTION_MAX: usize = 5000;
/// 태그를 모두 합친 가장 긴 길이(글자, [`tags_length`]).
pub const TAGS_MAX: usize = 500;

/// 올릴 영상의 정보.
#[derive(Clone, Debug, PartialEq)]
pub struct Video {
    pub title: String,
    pub description: String,
    pub tags: Vec<String>,
    /// [`CATEGORIES`]의 번호.
    pub category: String,
    pub privacy: Privacy,
    /// 아동용인지(`status.selfDeclaredMadeForKids`). 사용자가 꼭 골라야 하므로 처음에는 비어 있다.
    pub made_for_kids: Option<bool>,
}

impl Default for Video {
    fn default() -> Self {
        Self {
            title: String::new(),
            description: String::new(),
            tags: Vec::new(),
            category: DEFAULT_CATEGORY.to_string(),
            privacy: Privacy::Private,
            made_for_kids: None,
        }
    }
}

/// 쉼표로 나눈 태그들(앞뒤 공백 없이, 빈 것과 같은 것은 뺀다).
pub fn tags_from(text: &str) -> Vec<String> {
    let mut tags: Vec<String> = Vec::new();
    for tag in text.split(',').map(str::trim).filter(|t| !t.is_empty()) {
        if !tags.iter().any(|t| t == tag) {
            tags.push(tag.to_string());
        }
    }
    tags
}

/// YouTube가 세는 태그 길이: 글자 수에 태그 사이 구분 한 글자씩, 빈칸이 든 태그는 따옴표 두 개를 더한다.
pub fn tags_length(tags: &[String]) -> usize {
    let quoted: usize = tags
        .iter()
        .map(|t| t.chars().count() + if t.contains(' ') { 2 } else { 0 })
        .sum();
    quoted + tags.len().saturating_sub(1)
}

impl Video {
    /// 보낼 수 있는지. 아니면 고칠 것을 알리는 문장.
    pub fn check(&self) -> Result<(), String> {
        let title = self.title.trim();
        if title.is_empty() {
            return Err(t!("제목을 넣으세요.").into());
        }
        if title.chars().count() > TITLE_MAX {
            return Err(tf!("제목은 {n}자까지 쓸 수 있습니다.", n = TITLE_MAX));
        }
        let angle = |s: &str| s.contains(['<', '>']);
        if angle(title) {
            return Err(t!("제목에는 < 와 > 를 쓸 수 없습니다.").into());
        }
        if self.description.chars().count() > DESCRIPTION_MAX {
            return Err(tf!("설명은 {n}자까지 쓸 수 있습니다.", n = DESCRIPTION_MAX));
        }
        if angle(&self.description) {
            return Err(t!("설명에는 < 와 > 를 쓸 수 없습니다.").into());
        }
        if tags_length(&self.tags) > TAGS_MAX {
            return Err(tf!("태그는 모두 합쳐 {n}자까지 쓸 수 있습니다.", n = TAGS_MAX));
        }
        if angle(&self.tags.concat()) {
            return Err(t!("태그에는 < 와 > 를 쓸 수 없습니다.").into());
        }
        if !CATEGORIES.iter().any(|(id, _)| *id == self.category) {
            return Err(t!("카테고리를 고르세요.").into());
        }
        if self.made_for_kids.is_none() {
            return Err(t!("아동용 영상인지 고르세요.").into());
        }
        Ok(())
    }

    /// `videos.insert`에 보내는 영상 리소스(JSON). 공개 범위는 늘 보낸다(빠지면 공개로 올라간다).
    fn resource(&self) -> String {
        serde_json::json!({
            "snippet": {
                "title": self.title.trim(),
                "description": self.description,
                "tags": self.tags,
                "categoryId": self.category,
            },
            "status": {
                "privacyStatus": self.privacy.api(),
                "selfDeclaredMadeForKids": self.made_for_kids,
            },
        })
        .to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn video() -> Video {
        Video {
            title: "여행 브이로그".into(),
            made_for_kids: Some(false),
            ..Video::default()
        }
    }

    #[test]
    fn metadata_is_checked_before_sending() {
        assert_eq!(video().check(), Ok(()));
        let with = |f: &dyn Fn(&mut Video)| {
            let mut v = video();
            f(&mut v);
            v.check()
        };
        assert_eq!(with(&|v| v.title = "  ".into()), Err("제목을 넣으세요.".into()));
        assert!(with(&|v| v.title = "가".repeat(100)).is_ok());
        assert_eq!(
            with(&|v| v.title = "가".repeat(101)),
            Err("제목은 100자까지 쓸 수 있습니다.".into())
        );
        assert!(with(&|v| v.title = "a <b>".into()).is_err());
        assert!(with(&|v| v.description = "가".repeat(5000)).is_ok());
        assert!(with(&|v| v.description = "가".repeat(5001)).is_err());
        assert!(with(&|v| v.description = "1 > 0".into()).is_err());
        assert!(with(&|v| v.category = "99".into()).is_err());
        assert_eq!(
            with(&|v| v.made_for_kids = None),
            Err("아동용 영상인지 고르세요.".into())
        );
        // 태그: 사이마다 한 글자, 빈칸이 든 태그는 따옴표 두 개를 더 센다.
        let tags = tags_from(" 여행, 브이로그 ,,여행, 제주 바다");
        assert_eq!(tags, ["여행", "브이로그", "제주 바다"]);
        assert_eq!(tags_length(&tags), 2 + 4 + (5 + 2) + 2);
        assert!(with(&|v| v.tags = vec!["a".repeat(250), "b".repeat(249)]).is_ok());
        assert!(with(&|v| v.tags = vec!["a".repeat(250), "b".repeat(250)]).is_err());
    }

    #[test]
    fn the_resource_always_carries_privacy_and_audience() {
        let mut v = video();
        v.tags = vec!["여행".into()];
        v.privacy = Privacy::Unlisted;
        let json: serde_json::Value = serde_json::from_str(&v.resource()).unwrap();
        assert_eq!(json["snippet"]["title"], "여행 브이로그");
        assert_eq!(json["snippet"]["categoryId"], "22");
        assert_eq!(json["snippet"]["tags"][0], "여행");
        assert_eq!(json["status"]["privacyStatus"], "unlisted");
        assert_eq!(json["status"]["selfDeclaredMadeForKids"], false);
        assert_eq!(Video::default().privacy, Privacy::Private);
    }

    #[test]
    fn client_ids_and_secrets_are_checked() {
        assert!(check_client_id("1234-abc.apps.googleusercontent.com").is_ok());
        assert!(check_client_id(".apps.googleusercontent.com").is_err());
        assert!(check_client_id("1234 abc.apps.googleusercontent.com").is_err());
        assert!(check_client_id("1234-abc").is_err());
        assert!(check_client_secret("GOCSPX-test0000").is_ok());
        assert!(check_client_secret("short").is_err());
        assert!(check_client_secret("GOCSPX test0000").is_err());
    }

    #[test]
    fn secrets_and_tokens_are_never_printed() {
        let auth = Auth {
            client: Client {
                id: "1234-abc.apps.googleusercontent.com".into(),
                secret: Some("GOCSPX-test0000".into()),
            },
            refresh: "1//refresh-test".into(),
            access: Some(Access::new("ya29.access-test".into(), Duration::from_secs(3600))),
        };
        let shown = format!("{auth:?}");
        for secret in ["GOCSPX", "refresh-test", "access-test"] {
            assert!(!shown.contains(secret), "{shown}");
        }
        assert!(shown.contains("1234-abc"));
    }

    fn reply(status: u16, body: &str) -> Reply {
        Reply {
            status,
            headers: Vec::new(),
            body: body.as_bytes().to_vec(),
        }
    }

    fn google(status: u16, reason: &str) -> Reply {
        reply(
            status,
            &format!(
                r#"{{"error":{{"code":{status},"message":"m","errors":[{{"domain":"youtube","reason":"{reason}"}}]}}}}"#
            ),
        )
    }

    #[test]
    fn api_errors_read_as_clear_sentences() {
        let text = |r: Reply| status_error(&r).text();
        assert!(text(google(403, "quotaExceeded")).contains("할당량"));
        assert!(text(google(400, "uploadLimitExceeded")).contains("하루에 올릴 수 있는 영상 수"));
        assert!(text(google(413, "uploadTooLarge")).contains("256 GB"));
        assert!(text(reply(413, "")).contains("256 GB"));
        assert!(text(google(401, "youtubeSignupRequired")).contains("채널이 없습니다"));
        assert!(text(google(400, "invalidTitle")).contains("제목"));
        assert!(text(google(403, "forbidden")).contains("업로드를 받지 않았습니다"));
        assert!(text(reply(503, "")).contains("HTTP 503"));
        assert_eq!(status_error(&google(401, "authError")), YoutubeError::SignInAgain);
        assert_eq!(
            status_error(&google(403, "insufficientPermissions")),
            YoutubeError::SignInAgain
        );
        // API를 켜지 않은 프로젝트(새 형식의 details).
        let disabled = reply(
            403,
            r#"{"error":{"code":403,"message":"YouTube Data API v3 has not been used","status":"PERMISSION_DENIED","details":[{"@type":"type.googleapis.com/google.rpc.ErrorInfo","reason":"SERVICE_DISABLED"}]}}"#,
        );
        assert!(text(disabled).contains("YouTube Data API v3를 켜지"));
        // 모르는 까닭은 서비스의 설명을 붙이되 긴 낱말(토큰)은 뺀다.
        let odd = reply(
            400,
            r#"{"error":{"code":400,"message":"Bad thing ya29.aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","errors":[{"reason":"odd"}]}}"#,
        );
        let m = text(odd);
        assert!(m.contains("Bad thing") && !m.contains("ya29"), "{m}");
        assert_eq!(http_error(HttpError::Cancelled), YoutubeError::Cancelled);
        assert!(http_error(HttpError::Offline).text().contains("인터넷 연결"));
    }
}
