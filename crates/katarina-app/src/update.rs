//! 새 버전 확인.
//!
//! 앱을 시작할 때 GitHub에 최신 릴리스를 한 번 묻고, 지금 버전보다 새로우면
//! 화면 위쪽에 받기 링크를 보여 준다. 설치는 사용자가 직접 한다.
//!
//! 요청은 운영체제에 들어 있는 `curl`로 보낸다(macOS 기본, Windows 10 1803 이후 기본).
//! 실패하면(오프라인, 요청 한도 초과, `curl` 없음) 아무것도 알리지 않는다.

use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use katarina_media::process::{Limits, command, run_limited};

/// 최신 릴리스 정보. 초안과 사전 릴리스는 GitHub가 빼고 알려 준다.
const LATEST_API: &str = "https://api.github.com/repos/ckdqja135/katarina/releases/latest";
/// 사용자가 새 버전을 받는 곳.
pub const DOWNLOAD_PAGE: &str = "https://github.com/ckdqja135/katarina/releases/latest";

const TIMEOUT: Duration = Duration::from_secs(20);
const MAX_RESPONSE: usize = 1 << 20;

/// 지금 버전보다 새 릴리스가 있으면 그 태그(`v0.2.0` 꼴)를 돌려준다.
pub fn check(cancel: &AtomicBool) -> Option<String> {
    let tag = latest_tag(cancel)?;
    is_newer(&tag, env!("CARGO_PKG_VERSION")).then_some(tag)
}

/// GitHub에 등록된 최신 릴리스의 태그.
fn latest_tag(cancel: &AtomicBool) -> Option<String> {
    let mut curl = command(Path::new("curl"));
    curl.args([
        "--silent",
        "--show-error",
        "--fail",
        "--location",
        "--max-time",
        "15",
        "--header",
        "Accept: application/vnd.github+json",
        LATEST_API,
    ]);
    let limits = Limits {
        timeout: TIMEOUT,
        max_stdout: MAX_RESPONSE,
        cancel,
    };
    match run_limited(&mut curl, limits) {
        Ok(out) if out.status.success() => tag_from_response(&out.stdout),
        Ok(out) => {
            log::debug!("update check failed: {} {}", out.status, out.stderr);
            None
        }
        Err(error) => {
            log::debug!("update check failed: {error:?}");
            None
        }
    }
}

fn tag_from_response(body: &[u8]) -> Option<String> {
    let value: serde_json::Value = serde_json::from_slice(body).ok()?;
    value.get("tag_name")?.as_str().map(str::to_string)
}

/// `v0.2.0` 꼴 태그가 `current`(`0.1.0` 꼴)보다 새 버전인지. 형식이 다르면 새 버전으로 보지 않는다.
fn is_newer(tag: &str, current: &str) -> bool {
    let parse = |text: &str| -> Option<[u64; 3]> {
        let mut parts = text.split('.').map(|part| part.parse::<u64>().ok());
        let version = [parts.next()??, parts.next()??, parts.next()??];
        parts.next().is_none().then_some(version)
    };
    match (tag.strip_prefix('v').and_then(parse), parse(current)) {
        (Some(latest), Some(current)) => latest > current,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_strictly_newer_versions_count() {
        assert!(is_newer("v0.2.0", "0.1.0"));
        assert!(is_newer("v0.1.1", "0.1.0"));
        assert!(is_newer("v1.0.0", "0.9.9"));
        // 문자열이 아니라 숫자로 비교한다.
        assert!(is_newer("v0.10.0", "0.9.0"));
        assert!(!is_newer("v0.1.0", "0.1.0"));
        assert!(!is_newer("v0.0.9", "0.1.0"));
    }

    #[test]
    fn unexpected_tags_are_ignored() {
        for tag in ["0.2.0", "v0.2", "v0.2.0.1", "v0.2.0-rc.1", "vX.2.0", "", "v"] {
            assert!(!is_newer(tag, "0.1.0"), "{tag}");
        }
    }

    #[test]
    fn reads_the_tag_from_the_github_response() {
        let body =
            br#"{"url":"https://api.github.com/...","tag_name":"v0.2.0","name":"Katarina v0.2.0","draft":false}"#;
        assert_eq!(tag_from_response(body).as_deref(), Some("v0.2.0"));
        assert_eq!(tag_from_response(br#"{"message":"Not Found"}"#), None);
        assert_eq!(tag_from_response(br#"{"tag_name":7}"#), None);
        assert_eq!(tag_from_response(b"<html>"), None);
    }

    /// 실제 GitHub에 묻는다. 네트워크가 필요해 기본으로는 돌지 않는다.
    /// `cargo test -p katarina-app update -- --ignored`
    #[test]
    #[ignore = "network"]
    fn asks_github_for_the_latest_release() {
        let tag = latest_tag(&AtomicBool::new(false)).expect("a published release");
        assert!(tag.starts_with('v'), "{tag}");
    }
}
