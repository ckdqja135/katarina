//! 설치형 앱의 Google OAuth 2.0 로그인: 기본 브라우저와 이 컴퓨터로 돌아오는 주소, PKCE S256.
//!
//! 1. [`SignIn::start`]: 127.0.0.1의 빈 포트에서 기다릴 준비를 하고 동의 화면 주소를 만든다. 앱은 그 주소를 기본
//!    브라우저로 연다.
//! 2. [`SignIn::finish`]: 브라우저가 돌아오면(`/?state=…&code=…`) `state`를 견주고 "창을 닫아도 됩니다" 쪽을 답한
//!    뒤, 받은 코드를 토큰으로 바꾼다. 기다리는 동안 취소할 수 있고 정한 시간이 지나면 멈춘다.
//! 3. [`refresh`]: 접근 토큰이 만료되면 갱신 토큰으로 새로 받는다. `invalid_grant`면 다시 로그인해야 한다.
//! 4. [`revoke`]: 로그아웃할 때 토큰을 취소한다.
//!
//! 코드·검증값·토큰은 기록하지 않는다.

use std::fmt;
use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use katarina_i18n::{t, tf};

use super::{Access, Client, YoutubeError, http_error, pkce};
use crate::ai::{Exchange, Http, Method, Payload};

pub const AUTH_URL: &str = "https://accounts.google.com/o/oauth2/v2/auth";
pub const TOKEN_URL: &str = "https://oauth2.googleapis.com/token";
pub const REVOKE_URL: &str = "https://oauth2.googleapis.com/revoke";
/// 영상 올리기 권한만 받는다.
pub const SCOPE: &str = "https://www.googleapis.com/auth/youtube.upload";
/// 브라우저에서 로그인을 기다리는 가장 긴 시간.
pub const SIGN_IN_TIMEOUT: Duration = Duration::from_secs(5 * 60);
/// 토큰 요청의 응답을 기다리는 가장 긴 시간.
const TOKEN_TIMEOUT: Duration = Duration::from_secs(30);
/// 브라우저 요청 머리의 가장 큰 크기.
const MAX_REQUEST: usize = 16 << 10;

/// 토큰 엔드포인트가 준 것.
pub struct Granted {
    pub access: Access,
    /// 갱신 토큰. 로그인할 때는 늘 오고, 갱신할 때는 바뀔 때만 온다.
    pub refresh: Option<String>,
}

impl fmt::Debug for Granted {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Granted")
            .field("access", &self.access)
            .field("refresh", &self.refresh.as_ref().map(|_| "…"))
            .finish()
    }
}

/// 로그인 한 번: 브라우저에 열 주소와 돌아올 곳.
pub struct SignIn {
    url: String,
    listener: TcpListener,
    redirect: String,
    verifier: String,
    state: String,
}

impl fmt::Debug for SignIn {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SignIn")
            .field("redirect", &self.redirect)
            .finish_non_exhaustive()
    }
}

impl SignIn {
    /// 127.0.0.1의 빈 포트를 열고 동의 화면 주소를 만든다.
    pub fn start(client_id: &str) -> Result<SignIn, YoutubeError> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).map_err(port_error)?;
        let port = listener.local_addr().map_err(port_error)?.port();
        let redirect = format!("http://127.0.0.1:{port}");
        let random = |e: io::Error| {
            log::warn!("no random bytes for the sign-in: {e}");
            YoutubeError::Message(t!("로그인에 쓸 무작위 값을 만들지 못했습니다.").into())
        };
        let verifier = pkce::verifier().map_err(random)?;
        let state = pkce::state().map_err(random)?;
        let url = auth_url(client_id, &redirect, &pkce::challenge(&verifier), &state);
        Ok(SignIn {
            url,
            listener,
            redirect,
            verifier,
            state,
        })
    }

    /// 기본 브라우저로 열 동의 화면 주소.
    pub fn url(&self) -> &str {
        &self.url
    }

    /// 브라우저가 돌아오기를 기다려 받은 코드를 토큰으로 바꾼다.
    pub fn finish(
        self,
        http: &dyn Http,
        client: &Client,
        timeout: Duration,
        cancel: &AtomicBool,
    ) -> Result<Granted, YoutubeError> {
        let code = wait_for_code(&self.listener, &self.state, timeout, cancel)?;
        exchange_code(http, client, &code, &self.verifier, &self.redirect, cancel)
    }
}

fn port_error(error: io::Error) -> YoutubeError {
    log::warn!("could not open the sign-in port: {error}");
    YoutubeError::Message(t!("로그인을 기다릴 포트를 열지 못했습니다.").into())
}

/// 동의 화면 주소.
pub fn auth_url(client_id: &str, redirect: &str, challenge: &str, state: &str) -> String {
    let query = form(&[
        ("client_id", client_id),
        ("redirect_uri", redirect),
        ("response_type", "code"),
        ("scope", SCOPE),
        ("code_challenge", challenge),
        ("code_challenge_method", "S256"),
        ("state", state),
    ]);
    format!("{AUTH_URL}?{query}")
}

/// `이름=값&…`(`application/x-www-form-urlencoded`, 주소의 쿼리에도 쓴다).
fn form(pairs: &[(&str, &str)]) -> String {
    pairs
        .iter()
        .map(|(name, value)| format!("{}={}", percent_encode(name), percent_encode(value)))
        .collect::<Vec<_>>()
        .join("&")
}

/// 예약되지 않은 글자(RFC 3986) 말고는 `%XX`로.
fn percent_encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// 쿼리 값의 `%XX`와 `+`를 푼다. UTF-8이 아니면 `None`.
fn percent_decode(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => out.push(b' '),
            b'%' => {
                let hex = std::str::from_utf8(bytes.get(i + 1..i + 3)?).ok()?;
                out.push(u8::from_str_radix(hex, 16).ok()?);
                i += 2;
            }
            b => out.push(b),
        }
        i += 1;
    }
    String::from_utf8(out).ok()
}

/// 쿼리에서 `name`의 값.
fn query_value(query: &str, name: &str) -> Option<String> {
    query
        .split('&')
        .map(|pair| pair.split_once('=').unwrap_or((pair, "")))
        .find(|(n, _)| percent_decode(n).as_deref() == Some(name))
        .and_then(|(_, v)| percent_decode(v))
}

/// 오류 이름 같은 짧은 글자만 남긴다(기록과 화면에 보일 때).
fn plain(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
        .take(40)
        .collect()
}

/// 브라우저가 돌아오기를 기다려 코드를 받는다. 다른 주소(파비콘 등) 요청은 답하고 계속 기다린다.
pub fn wait_for_code(
    listener: &TcpListener,
    state: &str,
    timeout: Duration,
    cancel: &AtomicBool,
) -> Result<String, YoutubeError> {
    listener.set_nonblocking(true).map_err(port_error)?;
    let started = Instant::now();
    loop {
        if cancel.load(Ordering::Acquire) {
            return Err(YoutubeError::Cancelled);
        }
        if started.elapsed() >= timeout {
            return Err(YoutubeError::Message(
                t!("브라우저에서 로그인을 마치지 않아 멈췄습니다. 다시 로그인하세요.").into(),
            ));
        }
        match listener.accept() {
            Ok((stream, _)) => {
                if let Some(outcome) = serve(stream, state) {
                    return outcome;
                }
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => std::thread::sleep(Duration::from_millis(20)),
            Err(e) => {
                log::debug!("sign-in listener: {e}");
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    }
}

/// 연결 하나를 읽고 답한다. 로그인이 끝났으면 그 결과.
fn serve(mut stream: TcpStream, state: &str) -> Option<Result<String, YoutubeError>> {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    let Some(target) = read_target(&mut stream) else {
        respond(&mut stream, "400 Bad Request", "");
        return None;
    };
    match redirect_outcome(&target, state) {
        None => {
            respond(&mut stream, "404 Not Found", "");
            None
        }
        Some(outcome) => {
            respond(&mut stream, "200 OK", &page(outcome.is_ok()));
            Some(outcome)
        }
    }
}

/// `GET` 요청의 대상(`/?…`). 읽지 못하거나 `GET`이 아니면 `None`.
fn read_target(stream: &mut TcpStream) -> Option<String> {
    let mut head = Vec::new();
    let mut chunk = [0u8; 1024];
    while !head.windows(4).any(|w| w == b"\r\n\r\n") && head.len() < MAX_REQUEST {
        let n = stream.read(&mut chunk).ok().filter(|n| *n > 0)?;
        head.extend_from_slice(&chunk[..n]);
    }
    let line = head.split(|b| *b == b'\n').next()?;
    let line = std::str::from_utf8(line).ok()?.trim_end();
    let mut parts = line.split(' ');
    let (method, target) = (parts.next()?, parts.next()?);
    (method == "GET").then(|| target.to_string())
}

/// 돌아온 요청의 결과. 로그인 요청이 아니면 `None`.
fn redirect_outcome(target: &str, state: &str) -> Option<Result<String, YoutubeError>> {
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    if path != "/" {
        return None;
    }
    let (got, code, error) = (
        query_value(query, "state"),
        query_value(query, "code"),
        query_value(query, "error"),
    );
    if got.is_none() && code.is_none() && error.is_none() {
        return None;
    }
    let fail = |text: String| Some(Err(YoutubeError::Message(text)));
    if got.as_deref() != Some(state) {
        log::warn!("the sign-in redirect carried another state");
        return fail(t!("로그인 응답이 이 앱이 보낸 요청과 맞지 않아 멈췄습니다. 다시 로그인하세요.").into());
    }
    if let Some(error) = error {
        if error == "access_denied" {
            return fail(t!("Google 로그인에서 권한을 허용하지 않았습니다.").into());
        }
        let error = plain(&error);
        log::warn!("Google sign-in failed: {error}");
        return fail(tf!("Google 로그인이 실패했습니다({error}).", error));
    }
    match code.filter(|c| !c.is_empty()) {
        Some(code) => Some(Ok(code)),
        None => fail(t!("Google이 로그인 코드를 주지 않았습니다.").into()),
    }
}

/// 브라우저에 답한다. 다 보내지 못해도 상관없다.
fn respond(stream: &mut TcpStream, status: &str, html: &str) {
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\n\
         Cache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nConnection: close\r\n\r\n",
        html.len()
    );
    let _ = stream
        .write_all(head.as_bytes())
        .and_then(|()| stream.write_all(html.as_bytes()));
    let _ = stream.flush();
}

/// 로그인을 마친 브라우저 창에 보일 쪽.
fn page(ok: bool) -> String {
    let text = if ok {
        t!("로그인했습니다. 이 창을 닫고 Katarina로 돌아가세요.")
    } else {
        t!("로그인하지 못했습니다. 이 창을 닫고 Katarina로 돌아가세요.")
    };
    let escaped = text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    format!(
        "<!DOCTYPE html><html><head><meta charset=\"utf-8\"><title>Katarina</title></head>\
         <body style=\"font-family:sans-serif;margin:3em\"><h1>Katarina</h1><p>{escaped}</p></body></html>"
    )
}

/// 받은 코드를 토큰으로 바꾼다.
pub fn exchange_code(
    http: &dyn Http,
    client: &Client,
    code: &str,
    verifier: &str,
    redirect: &str,
    cancel: &AtomicBool,
) -> Result<Granted, YoutubeError> {
    let mut pairs = vec![
        ("client_id", client.id.as_str()),
        ("code", code),
        ("code_verifier", verifier),
        ("grant_type", "authorization_code"),
        ("redirect_uri", redirect),
    ];
    if let Some(secret) = &client.secret {
        pairs.push(("client_secret", secret));
    }
    let granted = token_request(http, &pairs, cancel)?;
    if granted.refresh.is_none() {
        return Err(YoutubeError::Message(
            t!("Google이 갱신 토큰을 주지 않았습니다. 다시 로그인하세요.").into(),
        ));
    }
    Ok(granted)
}

/// 갱신 토큰으로 새 접근 토큰을 받는다.
pub fn refresh(http: &dyn Http, client: &Client, refresh: &str, cancel: &AtomicBool) -> Result<Granted, YoutubeError> {
    let mut pairs = vec![
        ("client_id", client.id.as_str()),
        ("grant_type", "refresh_token"),
        ("refresh_token", refresh),
    ];
    if let Some(secret) = &client.secret {
        pairs.push(("client_secret", secret));
    }
    token_request(http, &pairs, cancel)
}

/// 폼 본문을 보내는 POST.
fn post_form(url: &str, pairs: &[(&str, &str)]) -> Exchange {
    Exchange {
        method: Method::Post,
        url: url.to_string(),
        headers: vec![
            ("Content-Type".into(), "application/x-www-form-urlencoded".into()),
            ("Accept".into(), "application/json".into()),
        ],
        payload: Payload::Text(form(pairs)),
        timeout: Some(TOKEN_TIMEOUT),
    }
}

fn token_request(http: &dyn Http, pairs: &[(&str, &str)], cancel: &AtomicBool) -> Result<Granted, YoutubeError> {
    let reply = http
        .exchange(&post_form(TOKEN_URL, pairs), &|_| {}, cancel)
        .map_err(http_error)?;
    let value: serde_json::Value = serde_json::from_slice(&reply.body).unwrap_or_default();
    let status = reply.status;
    if status == 200 {
        let Some(token) = value["access_token"].as_str().filter(|t| !t.is_empty()) else {
            return Err(YoutubeError::Message(
                t!("Google이 접근 토큰을 주지 않았습니다.").into(),
            ));
        };
        let lifetime = value["expires_in"].as_u64().unwrap_or(3600);
        return Ok(Granted {
            access: Access::new(token.to_string(), Duration::from_secs(lifetime)),
            refresh: value["refresh_token"]
                .as_str()
                .filter(|r| !r.is_empty())
                .map(str::to_string),
        });
    }
    let error = plain(value["error"].as_str().unwrap_or_default());
    log::warn!("Google token endpoint answered HTTP {status} ({error})");
    Err(match error.as_str() {
        "invalid_grant" => YoutubeError::SignInAgain,
        "invalid_client" | "unauthorized_client" => YoutubeError::Message(
            t!("Google이 OAuth 클라이언트를 받지 않았습니다. 클라이언트 ID와 보안 비밀번호를 확인하세요.").into(),
        ),
        _ if status >= 500 => YoutubeError::Message(tf!(
            "Google 로그인 서버에 문제가 있습니다(HTTP {status}). 잠시 뒤에 다시 하세요.",
            status
        )),
        "" => YoutubeError::Message(tf!(
            "Google 로그인이 실패했습니다({error}).",
            error = format!("HTTP {status}")
        )),
        _ => YoutubeError::Message(tf!("Google 로그인이 실패했습니다({error}).", error)),
    })
}

/// 토큰을 취소한다(갱신 토큰을 취소하면 그 접근 토큰도 쓸 수 없다). 이미 쓸 수 없는 토큰이면 된 것으로 본다.
pub fn revoke(http: &dyn Http, token: &str, cancel: &AtomicBool) -> Result<(), YoutubeError> {
    let reply = http
        .exchange(&post_form(REVOKE_URL, &[("token", token)]), &|_| {}, cancel)
        .map_err(http_error)?;
    let value: serde_json::Value = serde_json::from_slice(&reply.body).unwrap_or_default();
    match reply.status {
        200 => Ok(()),
        400 if value["error"] == "invalid_token" => Ok(()),
        status => Err(YoutubeError::Message(tf!(
            "Google에서 로그인을 취소하지 못했습니다(HTTP {status}).",
            status
        ))),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::thread;

    use super::*;
    use crate::youtube::fake::{Fake, json};

    fn client() -> Client {
        Client {
            id: "1234-test.apps.googleusercontent.com".into(),
            secret: Some("GOCSPX-test0000".into()),
        }
    }

    #[test]
    fn the_consent_url_asks_only_for_uploads_with_pkce() {
        let url = auth_url(
            "1234-test.apps.googleusercontent.com",
            "http://127.0.0.1:5000",
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM",
            "st-1",
        );
        let (base, query) = url.split_once('?').unwrap();
        assert_eq!(base, "https://accounts.google.com/o/oauth2/v2/auth");
        let value = |name| query_value(query, name);
        assert_eq!(
            value("client_id").as_deref(),
            Some("1234-test.apps.googleusercontent.com")
        );
        assert_eq!(value("redirect_uri").as_deref(), Some("http://127.0.0.1:5000"));
        assert_eq!(value("response_type").as_deref(), Some("code"));
        assert_eq!(
            value("scope").as_deref(),
            Some("https://www.googleapis.com/auth/youtube.upload")
        );
        assert_eq!(
            value("code_challenge").as_deref(),
            Some("E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM")
        );
        assert_eq!(value("code_challenge_method").as_deref(), Some("S256"));
        assert_eq!(value("state").as_deref(), Some("st-1"));
        // 주소의 쿼리에는 날 글자가 없다.
        assert!(query.contains("redirect_uri=http%3A%2F%2F127.0.0.1%3A5000"), "{query}");
        assert_eq!(percent_decode("a+b%20%EC%98%81"), Some("a b 영".into()));
        assert_eq!(percent_decode("%E"), None);
        assert_eq!(percent_decode("%FF"), None);
    }

    /// 듣는 포트에 브라우저처럼 `target`을 요청하고 받은 답을 돌려준다.
    fn browse(port: u16, target: &str) -> String {
        let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
        write!(
            stream,
            "GET {target} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAccept: text/html\r\n\r\n"
        )
        .unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).unwrap();
        answer
    }

    /// 듣는 포트를 열고, 다른 스레드에서 `targets`를 차례로 요청하며 코드를 기다린다.
    fn redirect(targets: &[&str], timeout: Duration) -> (Result<String, YoutubeError>, Vec<String>) {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let targets: Vec<String> = targets.iter().map(|t| t.to_string()).collect();
        let browser = thread::spawn(move || targets.iter().map(|t| browse(port, t)).collect::<Vec<_>>());
        let cancel = AtomicBool::new(false);
        let result = wait_for_code(&listener, "st-1", timeout, &cancel);
        (result, browser.join().unwrap())
    }

    #[test]
    fn the_loopback_redirect_gives_the_code_and_a_closing_page() {
        let (result, answers) = redirect(
            &[
                "/favicon.ico",
                "/?state=st-1&code=4%2F0Abc-def&scope=https%3A%2F%2Fwww.googleapis.com%2Fauth%2Fyoutube.upload",
            ],
            Duration::from_secs(10),
        );
        assert_eq!(result, Ok("4/0Abc-def".into()));
        assert!(answers[0].starts_with("HTTP/1.1 404"), "{}", answers[0]);
        assert!(answers[1].starts_with("HTTP/1.1 200 OK"), "{}", answers[1]);
        assert!(answers[1].contains("로그인했습니다. 이 창을 닫고 Katarina로 돌아가세요."));
    }

    #[test]
    fn a_foreign_state_or_a_refusal_stops_the_sign_in() {
        let (result, answers) = redirect(&["/?state=other&code=4%2F0Abc"], Duration::from_secs(10));
        assert_eq!(
            result,
            Err(YoutubeError::Message(
                "로그인 응답이 이 앱이 보낸 요청과 맞지 않아 멈췄습니다. 다시 로그인하세요.".into()
            ))
        );
        assert!(answers[0].contains("로그인하지 못했습니다."));
        let (result, _) = redirect(&["/?error=access_denied&state=st-1"], Duration::from_secs(10));
        assert_eq!(
            result,
            Err(YoutubeError::Message(
                "Google 로그인에서 권한을 허용하지 않았습니다.".into()
            ))
        );
        let (result, _) = redirect(&["/?error=server_error&state=st-1"], Duration::from_secs(10));
        assert_eq!(
            result,
            Err(YoutubeError::Message(
                "Google 로그인이 실패했습니다(server_error).".into()
            ))
        );
    }

    #[test]
    fn waiting_stops_at_the_timeout_and_on_cancel() {
        let (result, _) = redirect(&[], Duration::from_millis(100));
        assert_eq!(
            result,
            Err(YoutubeError::Message(
                "브라우저에서 로그인을 마치지 않아 멈췄습니다. 다시 로그인하세요.".into()
            ))
        );
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = cancel.clone();
        let started = Instant::now();
        let canceller = thread::spawn(move || {
            thread::sleep(Duration::from_millis(50));
            stop.store(true, Ordering::Release);
        });
        let result = wait_for_code(&listener, "st-1", Duration::from_secs(60), &cancel);
        canceller.join().unwrap();
        assert_eq!(result, Err(YoutubeError::Cancelled));
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn a_sign_in_opens_a_loopback_port_and_trades_the_code_for_tokens() {
        let fake = Fake::answering(vec![json(
            200,
            r#"{"access_token":"ya29.test","expires_in":3599,"refresh_token":"1//refresh-test","scope":"https://www.googleapis.com/auth/youtube.upload","token_type":"Bearer"}"#,
        )]);
        let sign_in = SignIn::start(&client().id).unwrap();
        let query = sign_in.url().split_once('?').unwrap().1.to_string();
        let redirect = query_value(&query, "redirect_uri").unwrap();
        let state = query_value(&query, "state").unwrap();
        let challenge = query_value(&query, "code_challenge").unwrap();
        let port: u16 = redirect.rsplit(':').next().unwrap().parse().unwrap();
        assert_eq!(redirect, format!("http://127.0.0.1:{port}"));
        let browser = thread::spawn(move || browse(port, &format!("/?state={state}&code=4%2Fcode-test")));
        let cancel = AtomicBool::new(false);
        let granted = sign_in
            .finish(&*fake, &client(), Duration::from_secs(10), &cancel)
            .unwrap();
        assert!(browser.join().unwrap().contains("로그인했습니다."));
        assert_eq!(granted.refresh.as_deref(), Some("1//refresh-test"));
        assert!(granted.access.fresh());

        let seen = fake.seen();
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0].url, TOKEN_URL);
        assert_eq!(seen[0].method, Method::Post);
        let body = seen[0].text();
        let field = |name| query_value(&body, name);
        assert_eq!(field("grant_type").as_deref(), Some("authorization_code"));
        assert_eq!(field("code").as_deref(), Some("4/code-test"));
        assert_eq!(field("redirect_uri"), Some(redirect));
        assert_eq!(field("client_secret").as_deref(), Some("GOCSPX-test0000"));
        // 보낸 검증값의 챌린지가 동의 화면 주소의 것과 같다.
        assert_eq!(pkce::challenge(&field("code_verifier").unwrap()), challenge);
        assert_eq!(
            seen[0].header("Content-Type"),
            Some("application/x-www-form-urlencoded")
        );
    }

    #[test]
    fn tokens_are_refreshed_and_invalid_grant_asks_to_sign_in_again() {
        let fake = Fake::answering(vec![
            json(
                200,
                r#"{"access_token":"ya29.new","expires_in":3599,"token_type":"Bearer"}"#,
            ),
            json(
                400,
                r#"{"error":"invalid_grant","error_description":"Token has been expired or revoked."}"#,
            ),
            json(
                401,
                r#"{"error":"invalid_client","error_description":"The OAuth client was not found."}"#,
            ),
            json(503, ""),
        ]);
        let cancel = AtomicBool::new(false);
        let mut auth = super::super::Auth {
            client: Client {
                secret: None,
                ..client()
            },
            refresh: "1//refresh-test".into(),
            access: None,
        };
        assert_eq!(auth.token(&*fake, &cancel).unwrap(), "ya29.new");
        // 아직 쓸 수 있으면 다시 묻지 않는다.
        assert_eq!(auth.token(&*fake, &cancel).unwrap(), "ya29.new");
        assert_eq!(fake.seen().len(), 1);
        let body = fake.seen()[0].text();
        assert_eq!(query_value(&body, "grant_type").as_deref(), Some("refresh_token"));
        assert_eq!(query_value(&body, "refresh_token").as_deref(), Some("1//refresh-test"));
        assert_eq!(query_value(&body, "client_secret"), None);
        auth.expire();
        assert_eq!(auth.token(&*fake, &cancel), Err(YoutubeError::SignInAgain));
        assert!(
            auth.token(&*fake, &cancel)
                .unwrap_err()
                .text()
                .contains("클라이언트 ID와 보안 비밀번호를 확인하세요")
        );
        assert!(auth.token(&*fake, &cancel).unwrap_err().text().contains("HTTP 503"));
    }

    #[test]
    fn signing_out_revokes_the_token() {
        let fake = Fake::answering(vec![
            json(200, ""),
            json(400, r#"{"error":"invalid_token"}"#),
            json(500, ""),
        ]);
        let cancel = AtomicBool::new(false);
        assert_eq!(revoke(&*fake, "1//refresh-test", &cancel), Ok(()));
        assert_eq!(revoke(&*fake, "1//refresh-test", &cancel), Ok(()));
        assert!(revoke(&*fake, "1//refresh-test", &cancel).is_err());
        let seen = fake.seen();
        assert_eq!(seen[0].url, REVOKE_URL);
        assert_eq!(seen[0].text(), "token=1%2F%2Frefresh-test");
    }
}
