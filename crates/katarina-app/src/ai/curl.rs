//! 시스템의 `curl`로 보내는 HTTPS 요청(업데이트 확인과 같은 길).
//!
//! 주소·머리글(API 키)·본문은 모두 `--config -`로 표준 입력에 넘기고, 명령줄 인자는 `--config -`뿐이다. 다른
//! 사용자도 프로세스 목록에서 명령줄을 볼 수 있기 때문이다. HTTPS만 쓰고 다른 곳으로 옮겨 가지 않는다. 올리는
//! 파일은 그 폴더에서 curl을 실행해 파일 이름으로만 가리킨다.
//!
//! 응답 머리글이 필요한 요청([`Exchange`])은 머리글을 표준 출력에 함께 받는다(`dump-header`). 큰 파일을 올릴 때는
//! curl의 진행 막대(표준 오류의 백분율)로 보낸 양을 알리고, 이어 올릴 때는 `continue-at`으로 그 바이트부터
//! 보낸다(curl이 `Content-Range`를 붙인다).

use std::io::{Read, Write};
use std::path::Path;
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use katarina_media::process::{Limits, RunError, command, run_limited_input};

use super::{Body, Exchange, Http, HttpError, Method, Part, Payload, Reply, Request, Response};

/// 응답 본문의 가장 큰 크기.
const MAX_RESPONSE: usize = 32 << 20;

/// `curl`로 보내는 전송.
pub struct Curl;

impl Http for Curl {
    fn send(&self, request: &Request, cancel: &AtomicBool) -> Result<Response, HttpError> {
        let (config, dir) = config(request)?;
        let mut cmd = command(Path::new("curl"));
        cmd.args(["--config", "-"]);
        if let Some(dir) = dir {
            cmd.current_dir(dir);
        }
        let limits = Limits {
            // curl이 스스로 멈추지 못할 때만 여기서 멈춘다.
            timeout: request.timeout + Duration::from_secs(30),
            max_stdout: MAX_RESPONSE,
            cancel,
        };
        let done = match run_limited_input(&mut cmd, config.into_bytes(), limits) {
            Ok(done) => done,
            Err(RunError::Cancelled) => return Err(HttpError::Cancelled),
            Err(RunError::TimedOut) => return Err(HttpError::TimedOut),
            Err(RunError::OutputTooLarge) => return Err(HttpError::Failed("the response is too large".into())),
            Err(RunError::Spawn(e)) => return Err(HttpError::Failed(format!("could not run curl: {e}"))),
        };
        match done.status.code() {
            Some(0) => parse(&done.stdout),
            // 이름 찾기, 연결, TLS, 받는 중 끊김.
            Some(5 | 6 | 7 | 35 | 52 | 55 | 56 | 60) => {
                log::warn!("curl could not reach the service: {}", done.stderr);
                Err(HttpError::Offline)
            }
            Some(28) => Err(HttpError::TimedOut),
            code => Err(HttpError::Failed(format!("curl exited with {code:?}: {}", done.stderr))),
        }
    }

    fn exchange(&self, request: &Exchange, progress: &dyn Fn(u64), cancel: &AtomicBool) -> Result<Reply, HttpError> {
        let (config, dir) = exchange_config(request)?;
        let mut cmd = command(Path::new("curl"));
        cmd.args(["--config", "-"]);
        if let Some(dir) = dir {
            cmd.current_dir(dir);
        }
        // 진행 막대의 백분율은 이번에 보낼 바이트 수에 대한 것이다.
        let sending = match &request.payload {
            Payload::File { path, offset } => std::fs::metadata(path)
                .map(|m| m.len().saturating_sub(*offset))
                .unwrap_or(0),
            _ => 0,
        };
        // curl이 스스로 멈추지 못할 때만 여기서 멈춘다.
        let limit = request.timeout.map(|t| t + Duration::from_secs(30));
        let done = watch(&mut cmd, config.into_bytes(), limit, cancel, sending, progress)?;
        match done.code {
            Some(0) => parse_reply(&done.stdout),
            // 이름 찾기, 연결, TLS, 보내거나 받는 중 끊김(HTTP/2 포함).
            Some(5 | 6 | 7 | 16 | 18 | 35 | 52 | 55 | 56 | 60 | 92) => {
                log::warn!("curl lost the connection: {}", done.stderr);
                Err(HttpError::Offline)
            }
            // 시간 초과나 오래 아무것도 오가지 않음.
            Some(28) => Err(HttpError::TimedOut),
            code => Err(HttpError::Failed(format!("curl exited with {code:?}: {}", done.stderr))),
        }
    }
}

/// 파일 이름을 그대로 curl에 넘길 수 있는지: 제어 문자가 없고(Windows에서는 ASCII만), 표준 입력을 뜻하는 `-`가
/// 아니다.
pub fn can_upload(path: &Path) -> bool {
    upload_name(path).is_some()
}

fn upload_name(path: &Path) -> Option<&str> {
    let name = path.file_name()?.to_str()?;
    let ok = name != "-" && !name.chars().any(char::is_control) && (!cfg!(windows) || name.is_ascii());
    ok.then_some(name)
}

/// 끝난 curl: 종료 코드, 표준 출력, 표준 오류의 끝.
struct Finished {
    code: Option<i32>,
    stdout: Vec<u8>,
    stderr: String,
}

/// curl을 실행하고 끝나기를 기다리며, 표준 오류의 진행 막대를 읽어 보낸 바이트를 `progress`에 알린다(이 스레드에서).
/// 취소하거나 `limit`이 지나거나 응답이 너무 크면 종료시키고 회수한다.
fn watch(
    cmd: &mut std::process::Command,
    input: Vec<u8>,
    limit: Option<Duration>,
    cancel: &AtomicBool,
    sending: u64,
    progress: &dyn Fn(u64),
) -> Result<Finished, HttpError> {
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| HttpError::Failed(format!("could not run curl: {e}")))?;
    let mut stdin = child.stdin.take().expect("stdin is piped");
    let writer = thread::spawn(move || {
        let _ = stdin.write_all(&input);
    });
    let overflowed = Arc::new(AtomicBool::new(false));
    let mut stdout = child.stdout.take().expect("stdout is piped");
    let reader = {
        let overflowed = overflowed.clone();
        thread::spawn(move || {
            let mut out = Vec::new();
            let mut chunk = [0u8; 8192];
            while let Ok(n) = stdout.read(&mut chunk) {
                if n == 0 {
                    break;
                }
                if out.len() + n > MAX_RESPONSE {
                    overflowed.store(true, Ordering::Release);
                    break;
                }
                out.extend_from_slice(&chunk[..n]);
            }
            out
        })
    };
    // 진행 막대의 마지막 백분율(천분율).
    let permille = Arc::new(AtomicU64::new(0));
    let mut stderr = child.stderr.take().expect("stderr is piped");
    let errors = {
        let permille = permille.clone();
        thread::spawn(move || {
            let (mut tail, mut line) = (Vec::new(), Vec::new());
            let mut chunk = [0u8; 1024];
            while let Ok(n) = stderr.read(&mut chunk) {
                if n == 0 {
                    break;
                }
                for &b in &chunk[..n] {
                    if b == b'\r' || b == b'\n' {
                        if let Some(p) = bar_permille(&line) {
                            permille.store(p, Ordering::Release);
                        }
                        line.clear();
                    } else {
                        line.push(b);
                    }
                }
                tail.extend_from_slice(&chunk[..n]);
                if tail.len() > 8192 {
                    tail.drain(..tail.len() - 4096);
                }
            }
            // 진행 막대는 빼고 오류 문장만 남긴다.
            let text = String::from_utf8_lossy(&tail).into_owned();
            text.split(['\r', '\n'])
                .filter(|l| !l.trim().is_empty() && bar_permille(l.as_bytes()).is_none())
                .collect::<Vec<_>>()
                .join(" ")
        })
    };

    let started = Instant::now();
    let mut shown = 0;
    let outcome = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Ok(status),
            Ok(None) => {}
            Err(e) => break Err(HttpError::Failed(format!("could not wait for curl: {e}"))),
        }
        if cancel.load(Ordering::Acquire) {
            break Err(HttpError::Cancelled);
        }
        if overflowed.load(Ordering::Acquire) {
            break Err(HttpError::Failed("the response is too large".into()));
        }
        if limit.is_some_and(|limit| started.elapsed() >= limit) {
            break Err(HttpError::TimedOut);
        }
        let p = permille.load(Ordering::Acquire);
        if p != shown {
            shown = p;
            progress(sending * p / 1000);
        }
        thread::sleep(Duration::from_millis(20));
    };
    if outcome.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    let _ = writer.join();
    let stdout = reader.join().unwrap_or_default();
    let stderr = errors.join().unwrap_or_default();
    if overflowed.load(Ordering::Acquire) {
        return Err(HttpError::Failed("the response is too large".into()));
    }
    let p = permille.load(Ordering::Acquire);
    if p != shown {
        progress(sending * p / 1000);
    }
    outcome.map(|status| Finished {
        code: status.code(),
        stdout,
        stderr,
    })
}

/// curl 진행 막대 한 줄(`######   45.6%`)의 천분율.
fn bar_permille(line: &[u8]) -> Option<u64> {
    let text = std::str::from_utf8(line).ok()?;
    let percent: f64 = text.split_whitespace().last()?.strip_suffix('%')?.parse().ok()?;
    (0.0..=100.0)
        .contains(&percent)
        .then(|| (percent * 10.0).round() as u64)
}

/// 표준 출력: 본문 뒤에 줄을 바꾸고 상태 번호(`--write-out`).
fn parse(stdout: &[u8]) -> Result<Response, HttpError> {
    let split = stdout.iter().rposition(|b| *b == b'\n');
    let (body, code) = match split {
        Some(i) => (&stdout[..i], &stdout[i + 1..]),
        None => return Err(HttpError::Failed("curl wrote no status".into())),
    };
    let status: u16 = std::str::from_utf8(code)
        .ok()
        .and_then(|s| s.trim().parse().ok())
        .ok_or_else(|| HttpError::Failed("curl wrote no status".into()))?;
    if status == 0 {
        return Err(HttpError::Offline);
    }
    Ok(Response {
        status,
        body: body.to_vec(),
    })
}

/// curl 설정 파일 내용과 curl을 실행할 폴더(올리는 파일이 있는 곳).
fn config(request: &Request) -> Result<(String, Option<&Path>), HttpError> {
    if !request.url.starts_with("https://") {
        return Err(HttpError::Failed("only https is allowed".into()));
    }
    let mut out = String::from("silent\nshow-error\n");
    let mut line = |option: &str, value: &str| {
        out.push_str(option);
        out.push_str(" = ");
        out.push_str(&quoted(value));
        out.push('\n');
    };
    line("url", &request.url);
    line("proto", "=https");
    line("max-time", &request.timeout.as_secs().max(1).to_string());
    line("connect-timeout", "20");
    line("write-out", "\n%{http_code}");
    for (name, value) in &request.headers {
        if [name, value].iter().any(|s| s.contains(['\r', '\n'])) {
            return Err(HttpError::Failed("a header has a line break".into()));
        }
        line("header", &format!("{name}: {value}"));
    }
    let mut dir = None;
    match &request.body {
        Body::Json(json) => {
            // `@`로 시작하면 curl이 파일을 읽는다. JSON은 `{`로 시작한다.
            if json.starts_with('@') {
                return Err(HttpError::Failed("a JSON body cannot start with @".into()));
            }
            line("header", "Content-Type: application/json");
            line("data-binary", json);
        }
        Body::Form(parts) => {
            for part in parts {
                match part {
                    Part::Text { name, value } => line("form-string", &format!("{name}={value}")),
                    Part::File { name, path, mime } => {
                        let file = path
                            .file_name()
                            .and_then(|f| f.to_str())
                            .filter(|f| f.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)))
                            .ok_or_else(|| HttpError::Failed("an upload needs a plain file name".into()))?;
                        let parent = path.parent().filter(|p| !p.as_os_str().is_empty());
                        if dir.is_some_and(|d| Some(d) != parent) {
                            return Err(HttpError::Failed("uploads must share one folder".into()));
                        }
                        dir = parent;
                        line("form", &format!("{name}=@{file};type={mime}"));
                    }
                }
            }
        }
    }
    Ok((out, dir))
}

/// [`Exchange`]의 curl 설정 파일 내용과 curl을 실행할 폴더(올리는 파일이 있는 곳).
fn exchange_config(request: &Exchange) -> Result<(String, Option<&Path>), HttpError> {
    if !request.url.starts_with("https://") {
        return Err(HttpError::Failed("only https is allowed".into()));
    }
    let file = matches!(request.payload, Payload::File { .. });
    // 파일을 올릴 때만 진행 막대를 쓴다.
    let mut out = String::from(if file {
        "show-error\nprogress-bar\ngloboff\n"
    } else {
        "silent\nshow-error\ngloboff\n"
    });
    let mut line = |option: &str, value: &str| {
        out.push_str(option);
        out.push_str(" = ");
        out.push_str(&quoted(value));
        out.push('\n');
    };
    line("url", &request.url);
    line("proto", "=https");
    // 본문으로 정해지지 않는 메서드만 적는다(curl이 쓸데없다고 알리지 않게).
    match (request.method, &request.payload) {
        (Method::Post, Payload::Text(_)) | (Method::Put, Payload::File { .. }) => {}
        (Method::Post, _) => line("request", "POST"),
        (Method::Put, _) => line("request", "PUT"),
    }
    line("connect-timeout", "20");
    match request.timeout {
        Some(timeout) => line("max-time", &timeout.as_secs().max(1).to_string()),
        // 끝없이 기다리되 2분 동안 아무것도 보내지 못하면 멈춘다.
        None => {
            line("speed-limit", "1");
            line("speed-time", "120");
        }
    }
    line("dump-header", "-");
    line("write-out", "\n%{http_code}");
    // `Expect: 100-continue`로 기다리지 않는다.
    line("header", "Expect:");
    for (name, value) in &request.headers {
        if [name, value].iter().any(|s| s.contains(['\r', '\n'])) {
            return Err(HttpError::Failed("a header has a line break".into()));
        }
        line("header", &format!("{name}: {value}"));
    }
    let mut dir = None;
    match &request.payload {
        Payload::Empty => line("header", "Content-Length: 0"),
        Payload::Text(text) => {
            // `@`로 시작하면 curl이 파일을 읽는다.
            if text.starts_with('@') {
                return Err(HttpError::Failed("a body cannot start with @".into()));
            }
            line("data-binary", text);
        }
        Payload::File { path, offset } => {
            let name =
                upload_name(path).ok_or_else(|| HttpError::Failed("an upload needs a plain file name".into()))?;
            dir = path.parent().filter(|p| !p.as_os_str().is_empty());
            line("upload-file", name);
            if *offset > 0 {
                line("continue-at", &offset.to_string());
            }
        }
    }
    Ok((out, dir))
}

/// [`Exchange`]의 표준 출력: 머리글 묶음들(`dump-header`, 100 Continue나 프록시의 것이 앞에 올 수 있다), 본문, 줄을
/// 바꾸고 상태 번호. 머리글은 마지막 묶음의 것이다.
fn parse_reply(stdout: &[u8]) -> Result<Reply, HttpError> {
    let Response { status, body } = parse(stdout)?;
    let mut rest: &[u8] = &body;
    let mut headers = Vec::new();
    while rest.starts_with(b"HTTP/") {
        let Some(end) = rest.windows(4).position(|w| w == b"\r\n\r\n") else {
            break;
        };
        let block = String::from_utf8_lossy(&rest[..end]);
        headers = block
            .split("\r\n")
            .skip(1)
            .filter_map(|l| l.split_once(':'))
            .map(|(n, v)| (n.trim().to_string(), v.trim().to_string()))
            .collect();
        rest = &rest[end + 4..];
    }
    Ok(Reply {
        status,
        headers,
        body: rest.to_vec(),
    })
}

/// curl 설정의 따옴표 문자열.
fn quoted(value: &str) -> String {
    let mut out = String::from("\"");
    for c in value.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn request(body: Body) -> Request {
        Request {
            url: "https://api.openai.com/v1/audio/transcriptions".into(),
            headers: vec![("Authorization".into(), "Bearer sk-test-0000".into())],
            body,
            timeout: Duration::from_secs(300),
        }
    }

    #[test]
    fn the_key_and_the_upload_go_into_the_config_on_stdin() {
        let dir = PathBuf::from("/tmp/katarina-speech-1");
        let form = request(Body::Form(vec![
            Part::File {
                name: "file".into(),
                path: dir.join("chunk-001.flac"),
                mime: "audio/flac".into(),
            },
            Part::Text {
                name: "model".into(),
                value: "whisper-1".into(),
            },
            Part::Text {
                name: "timestamp_granularities[]".into(),
                value: "word".into(),
            },
        ]));
        let (text, at) = config(&form).unwrap();
        assert_eq!(at, Some(dir.as_path()));
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(
            lines,
            [
                "silent",
                "show-error",
                r#"url = "https://api.openai.com/v1/audio/transcriptions""#,
                r#"proto = "=https""#,
                r#"max-time = "300""#,
                r#"connect-timeout = "20""#,
                r#"write-out = "\n%{http_code}""#,
                r#"header = "Authorization: Bearer sk-test-0000""#,
                r#"form = "file=@chunk-001.flac;type=audio/flac""#,
                r#"form-string = "model=whisper-1""#,
                r#"form-string = "timestamp_granularities[]=word""#,
            ]
        );
    }

    #[test]
    fn json_is_quoted_and_odd_requests_are_refused() {
        let json = request(Body::Json(r#"{"a":"b\"c\\n"}"#.into()));
        let (text, at) = config(&json).unwrap();
        assert_eq!(at, None);
        assert!(text.contains(r#"data-binary = "{\"a\":\"b\\\"c\\\\n\"}""#), "{text}");
        assert!(text.contains(r#"header = "Content-Type: application/json""#));
        assert!(config(&request(Body::Json("@/etc/passwd".into()))).is_err());
        let mut plain = request(Body::Json("{}".into()));
        plain.url = "http://example.com".into();
        assert!(config(&plain).is_err());
        let mut broken = request(Body::Json("{}".into()));
        broken.headers.push(("X".into(), "a\nb".into()));
        assert!(config(&broken).is_err());
        let odd = request(Body::Form(vec![Part::File {
            name: "file".into(),
            path: PathBuf::from("/tmp/내 파일;type=x.flac"),
            mime: "audio/flac".into(),
        }]));
        assert!(config(&odd).is_err());
    }

    fn exchange(method: Method, payload: Payload, timeout: Option<Duration>) -> Exchange {
        Exchange {
            method,
            url: "https://www.googleapis.com/upload/youtube/v3/videos?uploadType=resumable&upload_id=u1".into(),
            headers: vec![("Authorization".into(), "Bearer ya29.test".into())],
            payload,
            timeout,
        }
    }

    #[test]
    fn an_upload_resumes_from_its_offset_with_headers_on_stdout() {
        let dir = PathBuf::from("/tmp/katarina-upload-1");
        let file = Payload::File {
            // 띄어쓰기와 따옴표는 살려 넘긴다(Windows에서도 받는 영문 이름. 한글 이름은 아래 `can_upload` 시험).
            path: dir.join("my video \"1\".mp4"),
            offset: 1000,
        };
        let upload = exchange(Method::Put, file, None);
        let (text, at) = exchange_config(&upload).unwrap();
        assert_eq!(at, Some(dir.as_path()));
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(
            lines,
            [
                "show-error",
                "progress-bar",
                "globoff",
                r#"url = "https://www.googleapis.com/upload/youtube/v3/videos?uploadType=resumable&upload_id=u1""#,
                r#"proto = "=https""#,
                r#"connect-timeout = "20""#,
                r#"speed-limit = "1""#,
                r#"speed-time = "120""#,
                r#"dump-header = "-""#,
                r#"write-out = "\n%{http_code}""#,
                r#"header = "Expect:""#,
                r#"header = "Authorization: Bearer ya29.test""#,
                r#"upload-file = "my video \"1\".mp4""#,
                r#"continue-at = "1000""#,
            ]
        );
        // 받은 곳을 묻는 빈 PUT, 폼 본문 POST.
        let ask = exchange(Method::Put, Payload::Empty, Some(Duration::from_secs(60)));
        let (text, at) = exchange_config(&ask).unwrap();
        assert_eq!(at, None);
        assert!(text.starts_with("silent\nshow-error\ngloboff\n"));
        assert!(text.contains("request = \"PUT\"\n") && text.contains("max-time = \"60\"\n"));
        assert!(text.contains("header = \"Content-Length: 0\"\n"));
        let form = Payload::Text("grant_type=refresh_token&refresh_token=1%2F%2Fx".into());
        let (text, _) = exchange_config(&exchange(Method::Post, form, Some(Duration::from_secs(30)))).unwrap();
        assert!(!text.contains("request ="), "{text}");
        assert!(text.contains(r#"data-binary = "grant_type=refresh_token&refresh_token=1%2F%2Fx""#));
        // 이상한 요청은 보내지 않는다.
        assert!(exchange_config(&exchange(Method::Post, Payload::Text("@/etc/passwd".into()), None)).is_err());
        let stdin = Payload::File {
            path: PathBuf::from("/tmp/-"),
            offset: 0,
        };
        assert!(exchange_config(&exchange(Method::Put, stdin, None)).is_err());
        let mut plain = exchange(Method::Put, Payload::Empty, None);
        plain.url = "http://www.googleapis.com/upload".into();
        assert!(exchange_config(&plain).is_err());
        // 보이는 모습에는 토큰과 세션 주소가 없다.
        let shown = format!("{:?}", exchange(Method::Post, Payload::Text("token=1//x".into()), None));
        assert!(
            !shown.contains("ya29") && !shown.contains("upload_id") && !shown.contains("1//x"),
            "{shown}"
        );
    }

    #[test]
    fn replies_keep_the_last_header_block() {
        let out =
            b"HTTP/1.1 100 Continue\r\n\r\nHTTP/2 308\r\nrange: bytes=0-999\r\nx-guploader-uploadid: u1\r\n\r\n\n308";
        let reply = parse_reply(out).unwrap();
        assert_eq!(reply.status, 308);
        assert_eq!(reply.header("Range"), Some("bytes=0-999"));
        assert!(reply.body.is_empty());
        let out = b"HTTP/2 200\r\nlocation: https://www.googleapis.com/upload/x?upload_id=u1\r\n\r\n{\"a\":1}\n200";
        let reply = parse_reply(out).unwrap();
        assert_eq!(
            reply.header("location"),
            Some("https://www.googleapis.com/upload/x?upload_id=u1")
        );
        assert_eq!(reply.body, b"{\"a\":1}");
        assert_eq!(parse_reply(b"\n000"), Err(HttpError::Offline));
    }

    #[test]
    fn the_progress_bar_is_read_as_permille() {
        assert_eq!(bar_permille(b"######                    12.3%"), Some(123));
        assert_eq!(bar_permille(b"################ 100.0%"), Some(1000));
        assert_eq!(bar_permille(b"curl: (7) Failed to connect"), None);
        assert_eq!(bar_permille(b"-=O=-  #   #"), None);
        assert!(can_upload(Path::new("/tmp/upload.mp4")));
        assert!(!can_upload(Path::new("/tmp/a\nb.mp4")));
        assert_eq!(can_upload(Path::new("/tmp/영상.mp4")), !cfg!(windows));
    }

    #[test]
    fn the_status_follows_the_body() {
        let r = parse(b"{\"text\":\"a\nb\"}\n201").unwrap();
        assert_eq!((r.status, r.body.as_slice()), (201, b"{\"text\":\"a\nb\"}".as_slice()));
        assert_eq!(parse(b"\n000"), Err(HttpError::Offline));
        assert!(parse(b"").is_err());
    }
}
