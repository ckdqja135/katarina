//! 시스템의 `curl`로 보내는 HTTPS 요청(업데이트 확인과 같은 길).
//!
//! 주소·머리글(API 키)·본문은 모두 `--config -`로 표준 입력에 넘기고, 명령줄 인자는 `--config -`뿐이다. 다른
//! 사용자도 프로세스 목록에서 명령줄을 볼 수 있기 때문이다. HTTPS만 쓰고 다른 곳으로 옮겨 가지 않는다. 올리는
//! 파일은 그 폴더에서 curl을 실행해 이 앱이 지은 파일 이름으로만 가리킨다.

use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use katarina_media::process::{Limits, RunError, command, run_limited_input};

use super::{Body, Http, HttpError, Part, Request, Response};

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

    #[test]
    fn the_status_follows_the_body() {
        let r = parse(b"{\"text\":\"a\nb\"}\n201").unwrap();
        assert_eq!((r.status, r.body.as_slice()), (201, b"{\"text\":\"a\nb\"}".as_slice()));
        assert_eq!(parse(b"\n000"), Err(HttpError::Offline));
        assert!(parse(b"").is_err());
    }
}
