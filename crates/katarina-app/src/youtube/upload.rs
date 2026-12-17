//! 이어 올릴 수 있는 업로드(YouTube Data API의 resumable upload).
//!
//! 1. 영상 정보를 `POST …/upload/youtube/v3/videos?uploadType=resumable&part=snippet,status`로 보내면 `Location`에
//!    업로드 세션 주소가 온다.
//! 2. 세션 주소에 파일을 `PUT`한다. 다 받으면 서버가 201(또는 200)과 영상 리소스로 답한다.
//! 3. 연결이 끊기거나 서버가 5xx로 답하면 잠시 기다렸다가 받은 곳을 묻고(`Content-Range: bytes */전체`, 308과
//!    `Range: bytes=0-마지막`) 그다음 바이트부터 보낸다. 404면 세션이 끝난 것이라 처음부터 다시 연다.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use katarina_i18n::t;

use super::{Auth, Video, YoutubeError, http_error, status_error};
use crate::ai::{Exchange, Http, HttpError, Method, Payload, Reply};

/// 업로드 세션을 여는 곳.
pub const UPLOAD_URL: &str =
    "https://www.googleapis.com/upload/youtube/v3/videos?uploadType=resumable&part=snippet,status";
/// YouTube가 받는 가장 큰 파일(256 GiB).
pub const MAX_BYTES: u64 = 256 << 30;
/// 연달아 실패해도 다시 해 보는 횟수. 사이는 1초부터 두 배씩 1분까지 늘린다.
const RETRIES: u32 = 8;
const BACKOFF: Duration = Duration::from_secs(1);
const BACKOFF_MAX: Duration = Duration::from_secs(60);
/// 세션이 끝나 처음부터 다시 여는 횟수.
const RESTARTS: u32 = 2;
/// 짧은 요청(세션 열기, 받은 곳 묻기)의 응답을 기다리는 시간.
const SHORT: Duration = Duration::from_secs(60);

/// 올린 영상.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Uploaded {
    pub id: String,
}

impl Uploaded {
    /// 영상 주소.
    pub fn link(&self) -> String {
        format!("https://youtu.be/{}", self.id)
    }
}

/// 이미 만든 영상 파일 `file`을 `video` 정보로 올린다(작업 스레드에서 부른다). `progress`에 (보낸 바이트, 전체)를
/// 알린다. 접근 토큰이 없거나 만료되면 `auth`가 갱신하고, 갱신한 토큰은 `auth`에 남는다.
pub fn upload(
    http: &dyn Http,
    auth: &mut Auth,
    file: &Path,
    video: &Video,
    progress: &dyn Fn(u64, u64),
    cancel: &AtomicBool,
) -> Result<Uploaded, YoutubeError> {
    upload_with(http, auth, file, video, progress, cancel, BACKOFF)
}

/// 올릴 수 있는 파일 크기인지.
fn check_size(total: u64) -> Result<(), YoutubeError> {
    if total == 0 {
        return Err(YoutubeError::Message(t!("올릴 파일이 비어 있습니다.").into()));
    }
    if total > MAX_BYTES {
        return Err(YoutubeError::Message(super::too_large()));
    }
    Ok(())
}

/// 파일의 MIME 형식(`video/*`나 `application/octet-stream`).
fn mime(path: &Path) -> &'static str {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or_default();
    match ext.to_ascii_lowercase().as_str() {
        "mp4" | "m4v" => "video/mp4",
        "mov" => "video/quicktime",
        "webm" => "video/webm",
        _ => "application/octet-stream",
    }
}

#[allow(clippy::too_many_arguments)]
fn upload_with(
    http: &dyn Http,
    auth: &mut Auth,
    file: &Path,
    video: &Video,
    progress: &dyn Fn(u64, u64),
    cancel: &AtomicBool,
    backoff: Duration,
) -> Result<Uploaded, YoutubeError> {
    video.check().map_err(YoutubeError::Message)?;
    let total = std::fs::metadata(file).map(|m| m.len()).map_err(|e| {
        log::warn!("could not read {}: {e}", file.display());
        YoutubeError::Message(t!("올릴 파일을 읽지 못했습니다.").into())
    })?;
    check_size(total)?;
    if !crate::ai::curl::can_upload(file) {
        return Err(YoutubeError::Message(
            t!("이 파일 이름으로는 올릴 수 없습니다. 영문 이름으로 바꿔 다시 하세요.").into(),
        ));
    }
    let mime = mime(file);
    let mut restarts = 0;
    'session: loop {
        let session = start(http, auth, video, total, mime, cancel)?;
        progress(0, total);
        // 서버가 받은 곳, 그곳을 먼저 물어야 하는지, 연달아 실패한 횟수, 접근 토큰을 막 새로 받았는지.
        let (mut offset, mut ask, mut failures, mut refreshed) = (0u64, false, 0u32, false);
        loop {
            if cancel.load(Ordering::Acquire) {
                return Err(YoutubeError::Cancelled);
            }
            let token = auth.token(http, cancel)?;
            let request = if ask {
                status_query(&session, &token, total)
            } else {
                put(&session, &token, mime, file, offset)
            };
            let from = offset;
            let reply = match http.exchange(&request, &|sent| progress((from + sent).min(total), total), cancel) {
                Ok(reply) => reply,
                Err(HttpError::Cancelled) => return Err(YoutubeError::Cancelled),
                // 연결이 끊겼다: 기다렸다가 받은 곳을 묻는다.
                Err(error @ (HttpError::Offline | HttpError::TimedOut)) => {
                    failures += 1;
                    if failures > RETRIES {
                        return Err(http_error(error));
                    }
                    log::info!("the upload was interrupted ({error:?}), asking where to resume");
                    wait(backoff, failures, cancel)?;
                    ask = true;
                    continue;
                }
                Err(error) => return Err(http_error(error)),
            };
            match reply.status {
                200 | 201 => {
                    progress(total, total);
                    return finished(&reply);
                }
                308 => {
                    refreshed = false;
                    let received = received(&reply).min(total);
                    let moved = received > offset;
                    offset = received;
                    if moved {
                        failures = 0;
                    }
                    progress(offset, total);
                    // 다 받았다면서 끝내지 않았거나, 보냈는데 받은 곳이 그대로면 잠시 뒤 다시 한다.
                    if offset >= total || (!ask && !moved) {
                        failures += 1;
                        if failures > RETRIES {
                            return Err(YoutubeError::Message(
                                t!("YouTube가 파일을 다 받지 못했습니다. 다시 하세요.").into(),
                            ));
                        }
                        wait(backoff, failures, cancel)?;
                    }
                    ask = offset >= total;
                }
                // 접근 토큰이 만료됐다: 한 번 새로 받아 받은 곳부터 다시 한다.
                401 if !refreshed => {
                    refreshed = true;
                    auth.expire();
                    ask = true;
                }
                // 세션이 끝났다: 처음부터.
                404 | 410 => {
                    restarts += 1;
                    if restarts > RESTARTS {
                        return Err(YoutubeError::Message(
                            t!("YouTube의 업로드 세션이 끝났습니다. 다시 하세요.").into(),
                        ));
                    }
                    log::info!("the upload session expired, starting again");
                    continue 'session;
                }
                500 | 502 | 503 | 504 => {
                    failures += 1;
                    if failures > RETRIES {
                        return Err(status_error(&reply));
                    }
                    wait(backoff, failures, cancel)?;
                    ask = true;
                }
                _ => return Err(status_error(&reply)),
            }
        }
    }
}

/// 업로드 세션을 연다. 세션 주소를 돌려준다.
fn start(
    http: &dyn Http,
    auth: &mut Auth,
    video: &Video,
    total: u64,
    mime: &str,
    cancel: &AtomicBool,
) -> Result<String, YoutubeError> {
    let body = video.resource();
    let mut refreshed = false;
    loop {
        let token = auth.token(http, cancel)?;
        let request = Exchange {
            method: Method::Post,
            url: UPLOAD_URL.to_string(),
            headers: vec![
                bearer(&token),
                ("Content-Type".into(), "application/json; charset=UTF-8".into()),
                ("X-Upload-Content-Length".into(), total.to_string()),
                ("X-Upload-Content-Type".into(), mime.to_string()),
            ],
            payload: Payload::Text(body.clone()),
            timeout: Some(SHORT),
        };
        let reply = http.exchange(&request, &|_| {}, cancel).map_err(http_error)?;
        match reply.status {
            200 | 201 => return session_uri(&reply),
            401 if !refreshed => {
                refreshed = true;
                auth.expire();
            }
            _ => return Err(status_error(&reply)),
        }
    }
}

fn bearer(token: &str) -> (String, String) {
    ("Authorization".into(), format!("Bearer {token}"))
}

/// 응답의 세션 주소. Google의 HTTPS 주소만 받는다(토큰을 다른 곳에 보내지 않는다).
fn session_uri(reply: &Reply) -> Result<String, YoutubeError> {
    let location = reply.header("Location").unwrap_or_default().trim();
    let host = location
        .strip_prefix("https://")
        .map(|rest| rest.split(['/', '?', '#']).next().unwrap_or_default())
        .unwrap_or_default();
    let google = (host == "googleapis.com" || host.ends_with(".googleapis.com"))
        && host.chars().all(|c| c.is_ascii_alphanumeric() || "-.".contains(c))
        && !location.chars().any(|c| c.is_whitespace() || c.is_control());
    if !google {
        log::warn!("YouTube gave no usable upload session (host {host:?})");
        return Err(YoutubeError::Message(
            t!("YouTube가 업로드 주소를 주지 않았습니다.").into(),
        ));
    }
    Ok(location.to_string())
}

/// `offset`부터 끝까지 보낸다.
fn put(session: &str, token: &str, mime: &str, file: &Path, offset: u64) -> Exchange {
    Exchange {
        method: Method::Put,
        url: session.to_string(),
        headers: vec![bearer(token), ("Content-Type".into(), mime.to_string())],
        payload: Payload::File {
            path: file.to_path_buf(),
            offset,
        },
        timeout: None,
    }
}

/// 서버가 받은 곳을 묻는 빈 `PUT`.
fn status_query(session: &str, token: &str, total: u64) -> Exchange {
    Exchange {
        method: Method::Put,
        url: session.to_string(),
        headers: vec![bearer(token), ("Content-Range".into(), format!("bytes */{total}"))],
        payload: Payload::Empty,
        timeout: Some(SHORT),
    }
}

/// 308 응답의 `Range: bytes=0-N`에서 받은 바이트 수(N+1). 없으면 아무것도 받지 않았다.
fn received(reply: &Reply) -> u64 {
    reply
        .header("Range")
        .and_then(|range| range.trim().strip_prefix("bytes="))
        .and_then(|range| range.rsplit('-').next())
        .and_then(|last| last.trim().parse::<u64>().ok())
        .map_or(0, |last| last + 1)
}

/// 다 올린 뒤의 응답(영상 리소스)에서 영상 번호를 읽는다.
fn finished(reply: &Reply) -> Result<Uploaded, YoutubeError> {
    let value: serde_json::Value = serde_json::from_slice(&reply.body).unwrap_or_default();
    match value["id"].as_str() {
        Some(id) if !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || "-_".contains(c)) => {
            Ok(Uploaded { id: id.to_string() })
        }
        _ => Err(YoutubeError::Message(
            t!("YouTube가 올린 영상의 번호를 주지 않았습니다. YouTube Studio에서 확인하세요.").into(),
        )),
    }
}

/// `failures`번째 실패 뒤에 기다린다. 취소하면 바로 돌아온다.
fn wait(backoff: Duration, failures: u32, cancel: &AtomicBool) -> Result<(), YoutubeError> {
    let pause = backoff
        .saturating_mul(1 << failures.saturating_sub(1).min(16))
        .min(BACKOFF_MAX);
    let until = Instant::now() + pause;
    while Instant::now() < until {
        if cancel.load(Ordering::Acquire) {
            return Err(YoutubeError::Cancelled);
        }
        std::thread::sleep(Duration::from_millis(20).min(pause));
    }
    if cancel.load(Ordering::Acquire) {
        return Err(YoutubeError::Cancelled);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::super::fake::{Fake, after, fail, json, reply};
    use super::super::{Access, Client, Privacy};
    use super::*;

    const SESSION: &str =
        "https://www.googleapis.com/upload/youtube/v3/videos?uploadType=resumable&part=snippet,status&upload_id=up-1";

    fn auth() -> Auth {
        Auth {
            client: Client {
                id: "1234-test.apps.googleusercontent.com".into(),
                secret: None,
            },
            refresh: "1//refresh-test".into(),
            access: Some(Access::new("ya29.test".into(), Duration::from_secs(3600))),
        }
    }

    fn video() -> Video {
        Video {
            title: "제주 여행".into(),
            description: "바다".into(),
            tags: vec!["여행".into()],
            privacy: Privacy::Unlisted,
            made_for_kids: Some(false),
            ..Video::default()
        }
    }

    /// `bytes`바이트 파일(임시 폴더).
    fn file(bytes: usize) -> (tempfile::TempDir, std::path::PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("upload.mp4");
        std::fs::write(&path, vec![7u8; bytes]).unwrap();
        (dir, path)
    }

    fn opened() -> super::super::fake::Answer {
        reply(200, &[("Location", SESSION)], "")
    }

    fn done(id: &str) -> super::super::fake::Answer {
        json(
            201,
            &format!(r#"{{"kind":"youtube#video","id":"{id}","status":{{"uploadStatus":"uploaded"}}}}"#),
        )
    }

    /// 기다리지 않고 올린다. 알린 진행도 돌려준다.
    fn run(fake: &Fake, auth: &mut Auth, path: &Path, video: &Video) -> (Result<Uploaded, YoutubeError>, Vec<u64>) {
        let seen = Mutex::new(Vec::new());
        let cancel = AtomicBool::new(false);
        let result = upload_with(
            fake,
            auth,
            path,
            video,
            &|sent, _| seen.lock().unwrap().push(sent),
            &cancel,
            Duration::ZERO,
        );
        (result, seen.into_inner().unwrap())
    }

    #[test]
    fn a_file_goes_up_in_one_put_after_the_session_opens() {
        let (_dir, path) = file(3000);
        let fake = Fake::answering(vec![opened(), after(3000, done("vid_-1"))]);
        let mut auth = auth();
        let (result, progress) = run(&fake, &mut auth, &path, &video());
        let uploaded = result.unwrap();
        assert_eq!(uploaded.link(), "https://youtu.be/vid_-1");
        assert_eq!(progress.first(), Some(&0));
        assert_eq!(progress.last(), Some(&3000));
        assert!(progress.windows(2).all(|w| w[0] <= w[1]), "{progress:?}");

        let seen = fake.seen();
        assert_eq!(seen.len(), 2);
        let start = &seen[0];
        assert_eq!((start.method, start.url.as_str()), (Method::Post, UPLOAD_URL));
        assert_eq!(start.header("Authorization"), Some("Bearer ya29.test"));
        assert_eq!(start.header("X-Upload-Content-Length"), Some("3000"));
        assert_eq!(start.header("X-Upload-Content-Type"), Some("video/mp4"));
        let body: serde_json::Value = serde_json::from_str(&start.text()).unwrap();
        assert_eq!(body["snippet"]["title"], "제주 여행");
        assert_eq!(body["status"]["privacyStatus"], "unlisted");
        assert_eq!(body["status"]["selfDeclaredMadeForKids"], false);
        let send = &seen[1];
        assert_eq!((send.method, send.url.as_str()), (Method::Put, SESSION));
        assert_eq!(send.header("Content-Type"), Some("video/mp4"));
        assert_eq!(
            send.payload,
            Payload::File {
                path: path.clone(),
                offset: 0
            }
        );
        assert!(send.file_there);
    }

    #[test]
    fn a_dropped_connection_resumes_where_the_server_stopped() {
        let (_dir, path) = file(3000);
        let fake = Fake::answering(vec![
            opened(),
            // 1200바이트를 보낸 뒤 끊겼다. 서버는 1000바이트까지 받았다.
            after(1200, fail(HttpError::Offline)),
            reply(308, &[("Range", "bytes=0-999")], ""),
            after(2000, done("abc")),
        ]);
        let (result, progress) = run(&fake, &mut auth(), &path, &video());
        assert_eq!(result.unwrap().id, "abc");
        let seen = fake.seen();
        assert_eq!(seen.len(), 4);
        let ask = &seen[2];
        assert_eq!(ask.method, Method::Put);
        assert_eq!(ask.header("Content-Range"), Some("bytes */3000"));
        assert_eq!(ask.payload, Payload::Empty);
        assert_eq!(
            seen[3].payload,
            Payload::File {
                path: path.clone(),
                offset: 1000
            }
        );
        // 끊기기 전의 1200, 서버가 받은 1000, 이어서 3000.
        assert!(progress.contains(&1200) && progress.contains(&1000), "{progress:?}");
        assert_eq!(progress.last(), Some(&3000));
    }

    #[test]
    fn server_errors_are_retried_and_an_expired_session_starts_over() {
        let (_dir, path) = file(10);
        let fake = Fake::answering(vec![
            opened(),
            json(503, ""),
            // 아무것도 받지 않았다(Range 없음): 처음부터.
            reply(308, &[], ""),
            json(404, ""),
            // 세션을 다시 연다.
            opened(),
            done("again"),
        ]);
        let (result, _) = run(&fake, &mut auth(), &path, &video());
        assert_eq!(result.unwrap().id, "again");
        let seen = fake.seen();
        let kinds: Vec<(Method, bool)> = seen
            .iter()
            .map(|s| (s.method, matches!(s.payload, Payload::File { .. })))
            .collect();
        assert_eq!(
            kinds,
            [
                (Method::Post, false),
                (Method::Put, true),
                (Method::Put, false),
                (Method::Put, true),
                (Method::Post, false),
                (Method::Put, true),
            ]
        );
    }

    #[test]
    fn an_expired_access_token_is_refreshed_once() {
        let (_dir, path) = file(10);
        let fake = Fake::answering(vec![
            json(401, r#"{"error":{"code":401,"errors":[{"reason":"authError"}]}}"#),
            json(200, r#"{"access_token":"ya29.new","expires_in":3599}"#),
            opened(),
            done("fresh"),
        ]);
        let mut auth = auth();
        let (result, _) = run(&fake, &mut auth, &path, &video());
        assert_eq!(result.unwrap().id, "fresh");
        let seen = fake.seen();
        assert_eq!(seen[1].url, super::super::oauth::TOKEN_URL);
        assert_eq!(seen[2].header("Authorization"), Some("Bearer ya29.new"));
        assert_eq!(seen[3].header("Authorization"), Some("Bearer ya29.new"));
        assert!(auth.access.unwrap().fresh());
    }

    #[test]
    fn errors_stop_the_upload_with_a_clear_sentence() {
        let (_dir, path) = file(10);
        let quota = json(
            403,
            r#"{"error":{"code":403,"message":"quota","errors":[{"domain":"youtube.quota","reason":"quotaExceeded"}]}}"#,
        );
        let fake = Fake::answering(vec![quota]);
        let (result, _) = run(&fake, &mut auth(), &path, &video());
        assert!(result.unwrap_err().text().contains("할당량"));

        // 세션 주소가 Google이 아니면 파일을 보내지 않는다.
        let fake = Fake::answering(vec![reply(200, &[("Location", "https://evil.example/upload")], "")]);
        let (result, _) = run(&fake, &mut auth(), &path, &video());
        assert!(result.unwrap_err().text().contains("업로드 주소"));
        assert_eq!(fake.seen().len(), 1);
        for odd in [
            "http://www.googleapis.com/upload",
            "https://www.googleapis.com.evil.example/upload",
            "https://www.googleapis.com@evil.example/upload",
            "",
        ] {
            let r = Reply {
                status: 200,
                headers: vec![("Location".into(), odd.into())],
                body: Vec::new(),
            };
            assert!(session_uri(&r).is_err(), "{odd}");
        }

        // 끊긴 채로 계속되면 몇 번 뒤 멈춘다.
        let mut answers = vec![opened()];
        answers.extend((0..=RETRIES).map(|_| fail(HttpError::Offline)));
        let fake = Fake::answering(answers);
        let (result, _) = run(&fake, &mut auth(), &path, &video());
        assert!(result.unwrap_err().text().contains("인터넷 연결"));

        // 다시 로그인해야 한다.
        let fake = Fake::answering(vec![json(400, r#"{"error":"invalid_grant"}"#)]);
        let mut expired = auth();
        expired.access = None;
        let (result, _) = run(&fake, &mut expired, &path, &video());
        assert_eq!(result, Err(YoutubeError::SignInAgain));
    }

    #[test]
    fn nothing_is_sent_for_a_bad_file_or_bad_metadata() {
        let fake = Fake::answering(Vec::new());
        let (_dir, empty) = file(0);
        let (result, _) = run(&fake, &mut auth(), &empty, &video());
        assert_eq!(result.unwrap_err().text(), "올릴 파일이 비어 있습니다.");
        let (result, _) = run(&fake, &mut auth(), &empty.with_extension("none"), &video());
        assert_eq!(result.unwrap_err().text(), "올릴 파일을 읽지 못했습니다.");
        let (_dir, path) = file(10);
        let untitled = Video {
            title: String::new(),
            ..video()
        };
        assert_eq!(
            run(&fake, &mut auth(), &path, &untitled).0.unwrap_err().text(),
            "제목을 넣으세요."
        );
        assert!(fake.seen().is_empty());
        assert!(check_size(MAX_BYTES).is_ok());
        assert!(check_size(MAX_BYTES + 1).unwrap_err().text().contains("256 GB"));
        assert_eq!(mime(Path::new("a.MOV")), "video/quicktime");
        assert_eq!(mime(Path::new("a.mkv")), "application/octet-stream");
    }

    #[test]
    fn cancelling_stops_at_once() {
        let (_dir, path) = file(10);
        let fake = Fake::answering(vec![opened(), fail(HttpError::Cancelled)]);
        let (result, _) = run(&fake, &mut auth(), &path, &video());
        assert_eq!(result, Err(YoutubeError::Cancelled));
        let cancel = AtomicBool::new(true);
        let started = Instant::now();
        assert_eq!(wait(Duration::from_secs(30), 1, &cancel), Err(YoutubeError::Cancelled));
        assert!(started.elapsed() < Duration::from_secs(1));
    }
}
