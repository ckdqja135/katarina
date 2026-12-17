//! AI 메뉴가 쓰는 바깥 서비스: 받아쓰기(OpenAI·OpenRouter)와 추임새 판단(OpenAI·OpenRouter·Claude).
//!
//! - API 키는 운영체제 키체인에만 둔다([`Keychain`]). 설정 파일에는 쓰지 않고, 기록하거나 화면에 다 보이지 않는다
//!   (끝 네 글자만).
//! - 요청은 시스템의 `curl`로 보낸다([`curl::Curl`]). 키와 머리글은 명령줄 인자가 아니라 표준 입력의 설정으로
//!   넘긴다(명령줄은 다른 사용자도 볼 수 있다).
//! - 테스트는 키 보관소와 전송을 바꿔 끼운다([`MemoryKeys`], [`Http`]): 실제 키체인과 네트워크는 쓰지 않는다.

use std::collections::BTreeMap;
use std::fmt;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use katarina_i18n::{t, tc, tf};
use serde::{Deserialize, Serialize};

pub mod curl;
pub mod judge;
pub mod shorts_score;
pub mod transcribe;

/// 키를 넣는 서비스.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    OpenAi,
    OpenRouter,
    Claude,
}

impl Provider {
    pub const ALL: [Provider; 3] = [Provider::OpenAi, Provider::OpenRouter, Provider::Claude];

    pub fn name(self) -> &'static str {
        match self {
            Provider::OpenAi => "OpenAI",
            Provider::OpenRouter => "OpenRouter",
            Provider::Claude => "Claude",
        }
    }

    /// 키체인 항목의 계정 이름.
    fn account(self) -> &'static str {
        match self {
            Provider::OpenAi => "openai",
            Provider::OpenRouter => "openrouter",
            Provider::Claude => "anthropic",
        }
    }

    /// 받아쓰기를 할 수 있는지(Claude는 소리를 받아쓰지 않는다).
    pub fn can_transcribe(self) -> bool {
        self != Provider::Claude
    }
}

/// 받아쓰기 언어(ISO 639-1, 빈 값은 자동 감지).
pub const LANGUAGES: &[&str] = &["ko", "en", "ja", "zh", "es", "fr", "de", ""];

/// 받아쓰기 언어 `code`([`LANGUAGES`])의 화면 이름. "한국어"는 인터페이스 언어 이름(그 언어로 쓴 이름, 옮기지
/// 않는다)과 같은 글자라 문맥을 붙인다.
pub fn language_name(code: &str) -> Option<&'static str> {
    Some(match code {
        "ko" => tc!("transcribe_language", "한국어"),
        "en" => t!("영어"),
        "ja" => t!("일본어"),
        "zh" => t!("중국어"),
        "es" => t!("스페인어"),
        "fr" => t!("프랑스어"),
        "de" => t!("독일어"),
        "" => t!("자동 감지"),
        _ => return None,
    })
}

/// AI 설정(키를 뺀 것, 설정 파일에 남는다).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AiPrefs {
    /// 받아쓰기에 쓸 곳. 그곳의 키가 없으면 키가 있는 다른 곳을 쓴다.
    pub transcribe: Option<Provider>,
    /// 추임새 판단에 쓸 곳. 없으면 정해진 목록만 지운다.
    pub judge: Option<Provider>,
    /// 받아쓰기 언어(ISO 639-1). 비면 서비스가 알아낸다.
    pub language: String,
    /// 화자 구분: 말하는 사람마다 낱말에 화자를 붙인다. OpenAI는 [`AiPrefs::openai_diarize_model`]로 받아쓴다.
    pub diarize: bool,
    /// 가져올 때 자동 받아쓰기: 소리가 있는 항목을 가져오면 받아쓰기에 쓸 곳으로 차례로 받아쓴다.
    pub auto_transcribe: bool,
    pub openai_transcribe_model: String,
    /// 화자 구분을 켰을 때의 OpenAI 받아쓰기 모델(문장 덩어리의 시각과 화자만 준다).
    pub openai_diarize_model: String,
    pub openai_chat_model: String,
    pub openrouter_transcribe_model: String,
    pub openrouter_chat_model: String,
    pub claude_model: String,
}

impl Default for AiPrefs {
    fn default() -> Self {
        Self {
            transcribe: None,
            judge: None,
            language: "ko".into(),
            diarize: false,
            auto_transcribe: false,
            openai_transcribe_model: "whisper-1".into(),
            openai_diarize_model: "gpt-4o-transcribe-diarize".into(),
            openai_chat_model: "gpt-6.2-sol".into(),
            openrouter_transcribe_model: "openai/whisper-large-v3".into(),
            openrouter_chat_model: "anthropic/claude-opus-5.5".into(),
            claude_model: "claude-opus-5-5".into(),
        }
    }
}

impl AiPrefs {
    /// 받아쓰기 모델(화자 구분을 켜면 OpenAI는 화자 구분 모델). Claude는 받아쓰지 않는다.
    pub fn transcribe_model(&self, provider: Provider) -> Option<&str> {
        match provider {
            Provider::OpenAi if self.diarize => Some(&self.openai_diarize_model),
            Provider::OpenAi => Some(&self.openai_transcribe_model),
            Provider::OpenRouter => Some(&self.openrouter_transcribe_model),
            Provider::Claude => None,
        }
    }

    /// 추임새 판단 모델.
    pub fn chat_model(&self, provider: Provider) -> &str {
        match provider {
            Provider::OpenAi => &self.openai_chat_model,
            Provider::OpenRouter => &self.openrouter_chat_model,
            Provider::Claude => &self.claude_model,
        }
    }

    /// 지금 받아쓰기에 쓸 곳: 고른 곳에 키가 있으면 그곳, 아니면 키가 있는 첫 곳.
    pub fn transcriber(&self, keys: &KeyTails) -> Option<Provider> {
        let usable = |p: Provider| p.can_transcribe() && keys.contains_key(&p);
        self.transcribe
            .filter(|p| usable(*p))
            .or_else(|| Provider::ALL.into_iter().find(|p| usable(*p)))
    }

    /// 지금 추임새 판단에 쓸 곳(고른 곳에 키가 있을 때만).
    pub fn judge(&self, keys: &KeyTails) -> Option<Provider> {
        self.judge.filter(|p| keys.contains_key(p))
    }
}

/// 키체인에 키가 있는 곳과 그 키의 끝 네 글자.
pub type KeyTails = BTreeMap<Provider, String>;

/// 키의 끝 네 글자.
pub fn tail(key: &str) -> String {
    let n = key.chars().count();
    key.chars().skip(n.saturating_sub(4)).collect()
}

/// 키가 받을 만한지: 공백·제어 문자·따옴표 없는 ASCII이고 너무 짧지 않다.
pub fn check_key(key: &str) -> Result<(), String> {
    if key.chars().count() < 8 {
        return Err(t!("키가 너무 짧습니다.").into());
    }
    if !key.chars().all(|c| c.is_ascii_graphic() && c != '"' && c != '\\') {
        return Err(t!("키에 쓸 수 없는 글자가 있습니다.").into());
    }
    Ok(())
}

/// API 키를 두는 곳.
pub trait KeyStore: Send + Sync {
    fn get(&self, provider: Provider) -> Result<Option<String>, String>;
    fn set(&self, provider: Provider, key: &str) -> Result<(), String>;
    fn delete(&self, provider: Provider) -> Result<(), String>;
}

/// 운영체제 키체인(macOS 키체인, Windows 자격 증명 관리자). 다른 운영체제에서는 키를 두지 않는다(메모리에만
/// 두는 가짜 보관소로 몰래 넘어가지 않는다).
pub struct Keychain;

/// 키체인 항목의 서비스 이름.
#[cfg(any(target_os = "macos", target_os = "windows"))]
const KEYCHAIN_SERVICE: &str = "Katarina AI";

#[cfg(any(target_os = "macos", target_os = "windows"))]
impl KeyStore for Keychain {
    fn get(&self, provider: Provider) -> Result<Option<String>, String> {
        let entry = keyring::Entry::new(KEYCHAIN_SERVICE, provider.account()).map_err(keychain_error)?;
        match entry.get_password() {
            Ok(key) => Ok(Some(key)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(keychain_error(e)),
        }
    }

    fn set(&self, provider: Provider, key: &str) -> Result<(), String> {
        let entry = keyring::Entry::new(KEYCHAIN_SERVICE, provider.account()).map_err(keychain_error)?;
        entry.set_password(key).map_err(keychain_error)
    }

    fn delete(&self, provider: Provider) -> Result<(), String> {
        let entry = keyring::Entry::new(KEYCHAIN_SERVICE, provider.account()).map_err(keychain_error)?;
        match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(keychain_error(e)),
        }
    }
}

/// 키체인 오류. 자세한 내용(키는 들어 있지 않다)은 기록에만 남긴다.
#[cfg(any(target_os = "macos", target_os = "windows"))]
pub(crate) fn keychain_error(error: keyring::Error) -> String {
    log::warn!("keychain: {error}");
    t!("키체인을 쓰지 못했습니다.").into()
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
impl KeyStore for Keychain {
    fn get(&self, _: Provider) -> Result<Option<String>, String> {
        Ok(None)
    }

    fn set(&self, _: Provider, _: &str) -> Result<(), String> {
        Err(t!("이 운영체제에서는 키를 키체인에 저장할 수 없습니다.").into())
    }

    fn delete(&self, _: Provider) -> Result<(), String> {
        Ok(())
    }
}

/// 메모리에만 두는 키 보관소(테스트).
#[derive(Default)]
pub struct MemoryKeys(Mutex<BTreeMap<Provider, String>>);

impl KeyStore for MemoryKeys {
    fn get(&self, provider: Provider) -> Result<Option<String>, String> {
        Ok(self.0.lock().unwrap().get(&provider).cloned())
    }

    fn set(&self, provider: Provider, key: &str) -> Result<(), String> {
        self.0.lock().unwrap().insert(provider, key.to_string());
        Ok(())
    }

    fn delete(&self, provider: Provider) -> Result<(), String> {
        self.0.lock().unwrap().remove(&provider);
        Ok(())
    }
}

/// HTTPS 요청.
pub struct Request {
    pub url: String,
    /// 머리글(이름, 값). API 키가 들어 있으므로 기록하거나 보이지 않는다.
    pub headers: Vec<(String, String)>,
    pub body: Body,
    /// 응답을 기다리는 가장 긴 시간.
    pub timeout: Duration,
}

impl fmt::Debug for Request {
    /// 머리글(키)은 이름만 보인다.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let names: Vec<&str> = self.headers.iter().map(|(n, _)| n.as_str()).collect();
        f.debug_struct("Request")
            .field("url", &self.url)
            .field("headers", &names)
            .field("body", &self.body)
            .finish()
    }
}

impl Request {
    /// 머리글 `name`의 값(테스트에서 요청을 살펴볼 때).
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

/// 요청 본문.
#[derive(Clone, Debug, PartialEq)]
pub enum Body {
    /// JSON(`Content-Type: application/json`).
    Json(String),
    /// multipart/form-data.
    Form(Vec<Part>),
}

/// multipart의 칸 하나.
#[derive(Clone, Debug, PartialEq)]
pub enum Part {
    Text {
        name: String,
        value: String,
    },
    /// 이 앱이 이름을 지은 임시 파일.
    File {
        name: String,
        path: PathBuf,
        mime: String,
    },
}

/// HTTP 응답.
#[derive(Clone, Debug, PartialEq)]
pub struct Response {
    pub status: u16,
    pub body: Vec<u8>,
}

/// 응답을 받지 못한 까닭.
#[derive(Clone, Debug, PartialEq)]
pub enum HttpError {
    /// 서버에 닿지 못했다(인터넷 연결, 이름 찾기, TLS).
    Offline,
    TimedOut,
    Cancelled,
    /// 그 밖의 실패(curl이 없다 등). 기록용 문장이다.
    Failed(String),
}

/// 요청을 보내는 것. 실제로는 [`curl::Curl`], 테스트에서는 정해 둔 응답.
pub trait Http: Send + Sync {
    fn send(&self, request: &Request, cancel: &AtomicBool) -> Result<Response, HttpError>;

    /// 응답 머리글이 필요하거나 파일을 이어 올리는 요청([`Exchange`], 유튜브 업로드와 로그인). `progress`에는 이
    /// 요청으로 보낸 파일 바이트 수를 알린다. 이것을 하지 못하는 전송은 실패로 답한다.
    fn exchange(&self, request: &Exchange, progress: &dyn Fn(u64), cancel: &AtomicBool) -> Result<Reply, HttpError> {
        let _ = (request, progress, cancel);
        Err(HttpError::Failed("this transport cannot send exchanges".into()))
    }
}

/// [`Exchange`]의 HTTP 메서드.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    Post,
    Put,
}

/// [`Exchange`]의 본문.
#[derive(Clone, PartialEq)]
pub enum Payload {
    Empty,
    /// 글 그대로(`Content-Type`은 머리글로 준다). 토큰이 들어 있을 수 있어 보이지 않는다.
    Text(String),
    /// 파일의 `offset`부터 끝까지(`Content-Range`를 붙인다).
    File {
        path: PathBuf,
        offset: u64,
    },
}

impl fmt::Debug for Payload {
    /// 글(토큰)은 길이만 보인다.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Payload::Empty => f.write_str("Empty"),
            Payload::Text(text) => write!(f, "Text({} bytes)", text.len()),
            Payload::File { path, offset } => f
                .debug_struct("File")
                .field("path", path)
                .field("offset", offset)
                .finish(),
        }
    }
}

/// 응답 머리글을 받는 HTTPS 요청.
pub struct Exchange {
    pub method: Method,
    pub url: String,
    /// 머리글(이름, 값). 토큰이 들어 있으므로 기록하거나 보이지 않는다.
    pub headers: Vec<(String, String)>,
    pub payload: Payload,
    /// 응답을 기다리는 가장 긴 시간. `None`이면 끝없이 기다리되, 오래 아무것도 오가지 않으면 멈춘다(큰 파일).
    pub timeout: Option<Duration>,
}

impl fmt::Debug for Exchange {
    /// 주소(업로드 세션)와 머리글 값(토큰)은 보이지 않는다.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let names: Vec<&str> = self.headers.iter().map(|(n, _)| n.as_str()).collect();
        let host = self.url.split('?').next().unwrap_or_default();
        f.debug_struct("Exchange")
            .field("method", &self.method)
            .field("url", &host)
            .field("headers", &names)
            .field("payload", &self.payload)
            .finish()
    }
}

impl Exchange {
    /// 머리글 `name`의 값(테스트에서 요청을 살펴볼 때).
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

/// [`Exchange`]의 응답: 상태, 머리글, 본문.
#[derive(Clone, PartialEq)]
pub struct Reply {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl fmt::Debug for Reply {
    /// 머리글 값(업로드 세션 주소)과 본문(토큰)은 보이지 않는다.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let names: Vec<&str> = self.headers.iter().map(|(n, _)| n.as_str()).collect();
        f.debug_struct("Reply")
            .field("status", &self.status)
            .field("headers", &names)
            .field("body", &format_args!("{} bytes", self.body.len()))
            .finish()
    }
}

impl Reply {
    /// 머리글 `name`의 값(대소문자를 따지지 않는다).
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

/// 받아쓰기·추임새 판단이 실패한 까닭(화면에 보일 문장, 키는 들어 있지 않다).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AiError {
    Cancelled,
    Message(String),
}

/// 응답을 받지 못했을 때의 문장.
pub fn http_error(provider: Provider, error: HttpError) -> AiError {
    let name = provider.name();
    match error {
        HttpError::Cancelled => AiError::Cancelled,
        HttpError::Offline => AiError::Message(tf!("{name}에 연결하지 못했습니다. 인터넷 연결을 확인하세요.", name)),
        HttpError::TimedOut => AiError::Message(tf!(
            "{name}의 응답이 너무 늦어 멈췄습니다. 인터넷 연결을 확인하고 다시 하세요.",
            name
        )),
        HttpError::Failed(detail) => {
            log::warn!("AI request failed: {detail}");
            AiError::Message(tf!(
                "{name}에 요청을 보내지 못했습니다(curl을 실행하지 못했습니다).",
                name
            ))
        }
    }
}

/// 성공이 아닌 HTTP 응답의 문장. 서비스가 보낸 설명은 요청이 잘못됐을 때만 덧붙인다(키처럼 보이는 낱말은 뺀다).
pub fn status_error(provider: Provider, response: &Response) -> AiError {
    let name = provider.name();
    let status = response.status;
    AiError::Message(match status {
        401 | 403 => tf!(
            "{name}이(가) 키를 받지 않았습니다. AI 설정에서 {name} 키를 확인하세요.",
            name
        ),
        429 => tf!(
            "{name} 사용 한도에 걸렸습니다. 잠시 뒤에 다시 하거나 그 계정의 한도와 요금을 확인하세요.",
            name
        ),
        402 => tf!("{name} 계정의 크레딧이 부족합니다.", name),
        413 => tf!("보낸 소리 파일이 {name}의 크기 한도를 넘었습니다.", name),
        400 | 404 | 422 => match service_message(&response.body) {
            Some(why) => tf!(
                "{name}이(가) 요청을 받지 않았습니다(HTTP {status}): {why}",
                name,
                status,
                why
            ),
            None => tf!(
                "{name}이(가) 요청을 받지 않았습니다(HTTP {status}). AI 설정의 모델 이름을 확인하세요.",
                name,
                status
            ),
        },
        500..=599 => tf!(
            "{name} 서버에 문제가 있습니다(HTTP {status}). 잠시 뒤에 다시 하세요.",
            name,
            status
        ),
        _ => tf!("{name}에서 오류가 났습니다(HTTP {status}).", name, status),
    })
}

/// 오류 응답의 `error.message`(OpenAI·OpenRouter·Anthropic 모두 이 모양). 200자까지, 키처럼 보이는 낱말은 뺀다.
fn service_message(body: &[u8]) -> Option<String> {
    let value: serde_json::Value = serde_json::from_slice(body).ok()?;
    let message = value.get("error")?.get("message")?.as_str()?;
    let clean: Vec<&str> = message
        .split_whitespace()
        .map(|w| if w.contains("sk-") || w.len() > 40 { "…" } else { w })
        .collect();
    let clean = clean.join(" ");
    let short: String = clean.chars().take(200).collect();
    (!short.is_empty()).then_some(short)
}

/// 서비스에 요청을 보내고 성공한 응답만 돌려준다.
pub fn send(http: &dyn Http, provider: Provider, request: &Request, cancel: &AtomicBool) -> Result<Vec<u8>, AiError> {
    let response = http.send(request, cancel).map_err(|e| http_error(provider, e))?;
    if (200..300).contains(&response.status) {
        Ok(response.body)
    } else {
        log::warn!("{} answered HTTP {}", provider.name(), response.status);
        Err(status_error(provider, &response))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_show_only_their_tail_and_odd_keys_are_refused() {
        assert_eq!(tail("sk-test-0000"), "0000");
        assert_eq!(tail("ab"), "ab");
        assert!(check_key("sk-test-0000").is_ok());
        assert!(check_key("short").is_err());
        assert!(check_key("sk-test 0000").is_err());
        assert!(check_key("sk-test-00\n00").is_err());
        assert!(check_key("sk-\"test-0000").is_err());
    }

    #[test]
    fn a_request_never_prints_its_headers() {
        let request = Request {
            url: "https://api.openai.com/v1/audio/transcriptions".into(),
            headers: vec![("Authorization".into(), "Bearer sk-test-0000".into())],
            body: Body::Json("{}".into()),
            timeout: Duration::from_secs(1),
        };
        let shown = format!("{request:?}");
        assert!(!shown.contains("sk-test"), "{shown}");
        assert!(shown.contains("Authorization"));
        assert_eq!(request.header("authorization"), Some("Bearer sk-test-0000"));
    }

    #[test]
    fn errors_read_as_korean_sentences_without_the_key() {
        let response = |status: u16, body: &str| Response {
            status,
            body: body.as_bytes().to_vec(),
        };
        let text = |e: AiError| match e {
            AiError::Message(m) => m,
            AiError::Cancelled => String::new(),
        };
        let unauthorized = r#"{"error":{"message":"Incorrect API key provided: sk-test-0000."}}"#;
        let m = text(status_error(Provider::OpenAi, &response(401, unauthorized)));
        assert!(m.contains("키를 확인하세요") && !m.contains("sk-"), "{m}");
        let m = text(status_error(Provider::OpenRouter, &response(429, "")));
        assert!(m.contains("한도"), "{m}");
        let m = text(status_error(Provider::OpenAi, &response(400, unauthorized)));
        assert!(!m.contains("sk-"), "{m}");
        let m = text(http_error(Provider::OpenAi, HttpError::Offline));
        assert!(m.contains("연결을 확인하세요"), "{m}");
        assert_eq!(http_error(Provider::Claude, HttpError::Cancelled), AiError::Cancelled);
    }

    #[test]
    fn the_transcriber_falls_back_to_a_provider_with_a_key() {
        let prefs = AiPrefs {
            transcribe: Some(Provider::OpenAi),
            judge: Some(Provider::Claude),
            ..AiPrefs::default()
        };
        let mut keys = KeyTails::new();
        assert_eq!(prefs.transcriber(&keys), None);
        keys.insert(Provider::Claude, "0000".into());
        assert_eq!(prefs.transcriber(&keys), None);
        assert_eq!(prefs.judge(&keys), Some(Provider::Claude));
        keys.insert(Provider::OpenRouter, "1111".into());
        assert_eq!(prefs.transcriber(&keys), Some(Provider::OpenRouter));
        keys.insert(Provider::OpenAi, "2222".into());
        assert_eq!(prefs.transcriber(&keys), Some(Provider::OpenAi));
        // 옛 설정 파일(AI 설정 없음)도 읽힌다.
        let old: AiPrefs = serde_json::from_str("{}").unwrap();
        assert_eq!(old, AiPrefs::default());
    }
}
