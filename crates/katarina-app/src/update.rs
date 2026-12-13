//! 새 버전 확인과 설치.
//!
//! 앱을 시작할 때와 그 뒤 [`INTERVAL`]마다 GitHub에 최신 릴리스를 묻고, 지금 것보다 새로우면
//! 알림을 보여 준다. 알림의 "업데이트"는 앱 안에서 받아 설치하고([`install`]), 그럴 수 없으면 받기 링크를 보인다.
//!
//! 버전 번호를 올리지 않고 같은 번호로 다시 낸 릴리스는 그 태그의 커밋과 이 빌드의 커밋을 견줘 알아본다.
//! 커밋은 릴리스 빌드(GitHub Actions)만 `KATARINA_BUILD_COMMIT`으로 넣는다. 직접 빌드한 앱은 번호만 견준다.
//!
//! 요청은 운영체제에 들어 있는 `curl`로 보낸다(macOS 기본, Windows 10 1803 이후 기본).
//! 실패하면(오프라인, 요청 한도 초과, `curl` 없음) 저절로 하는 확인은 아무것도 알리지 않고, 도움말 ▸ 업데이트
//! 확인…은 확인하지 못했다고 알린다.

use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use katarina_i18n::tf;
use katarina_media::process::{Limits, command, run_limited};

use crate::autosave::names;

mod install;

pub use install::{Relaunch, install, remove_leftovers};

/// 저장소의 GitHub API 주소.
const REPO_API: &str = "https://api.github.com/repos/ckdqja135/katarina";
/// 사용자가 새 버전을 받는 곳.
pub const DOWNLOAD_PAGE: &str = "https://github.com/ckdqja135/katarina/releases/latest";
/// 작업하는 동안 다시 묻는 간격.
pub const INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);
/// 이 빌드를 만든 커밋. 릴리스 빌드만 넣는다.
const BUILD_COMMIT: Option<&str> = option_env!("KATARINA_BUILD_COMMIT");

const TIMEOUT: Duration = Duration::from_secs(20);
const MAX_RESPONSE: usize = 1 << 20;

/// 이 빌드를 만든 커밋(릴리스 빌드만, 도움말 ▸ Katarina 정보).
pub fn build_commit() -> Option<&'static str> {
    BUILD_COMMIT.filter(|commit| !commit.is_empty())
}

/// 새 버전 확인의 결과.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateStatus {
    /// 지금 것보다 새 릴리스가 있다. 알림에 보일 이름이다: 새 번호면 태그(`v0.3.0`), 같은 번호로 다시 낸
    /// 릴리스면 태그와 낸 날(`v0.2.0, 12월 11일`).
    Newer(String),
    /// 지금 것이 최신이다.
    Latest,
    /// GitHub에 묻지 못했다.
    Failed,
}

/// GitHub의 최신 릴리스를 지금 것과 견준다.
pub fn check(cancel: &AtomicBool) -> UpdateStatus {
    let Some(release) = latest_release(cancel) else {
        return UpdateStatus::Failed;
    };
    let current = env!("CARGO_PKG_VERSION");
    if is_newer(&release.tag, current) {
        return UpdateStatus::Newer(release.tag);
    }
    let Some(build) = BUILD_COMMIT.filter(|commit| !commit.is_empty()) else {
        return UpdateStatus::Latest;
    };
    if release.tag != format!("v{current}") {
        return UpdateStatus::Latest;
    }
    match tag_commit(&release.tag, cancel) {
        None => UpdateStatus::Failed,
        Some(commit) if commit.eq_ignore_ascii_case(build) => UpdateStatus::Latest,
        Some(_) => {
            let offset = release.published.map_or(0, names::local_offset);
            UpdateStatus::Newer(rebuilt_name(&release, offset))
        }
    }
}

/// GitHub에 등록된 최신 릴리스. 초안과 사전 릴리스는 GitHub가 빼고 알려 준다.
#[derive(Debug, PartialEq)]
struct Release {
    tag: String,
    /// 낸 시각(유닉스 초).
    published: Option<i64>,
}

fn latest_release(cancel: &AtomicBool) -> Option<Release> {
    let body = get(
        &format!("{REPO_API}/releases/latest"),
        "application/vnd.github+json",
        cancel,
    )?;
    release_from_response(&body)
}

/// 태그가 가리키는 커밋. `tag`는 이 앱의 버전으로 만든 `v0.2.0` 꼴이라 주소에 그대로 넣는다.
fn tag_commit(tag: &str, cancel: &AtomicBool) -> Option<String> {
    let body = get(
        &format!("{REPO_API}/commits/{tag}"),
        "application/vnd.github.sha",
        cancel,
    )?;
    commit_from_response(&body)
}

fn get(url: &str, accept: &str, cancel: &AtomicBool) -> Option<Vec<u8>> {
    let mut curl = command(Path::new("curl"));
    curl.args([
        "--silent",
        "--show-error",
        "--fail",
        "--location",
        "--max-time",
        "15",
        "--header",
    ]);
    curl.arg(format!("Accept: {accept}")).arg(url);
    let limits = Limits {
        timeout: TIMEOUT,
        max_stdout: MAX_RESPONSE,
        cancel,
    };
    match run_limited(&mut curl, limits) {
        Ok(out) if out.status.success() => Some(out.stdout),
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

fn release_from_response(body: &[u8]) -> Option<Release> {
    let value: serde_json::Value = serde_json::from_slice(body).ok()?;
    let tag = value.get("tag_name")?.as_str()?.to_string();
    let published = value.get("published_at").and_then(|v| v.as_str()).and_then(unix_of);
    Some(Release { tag, published })
}

/// `Accept: application/vnd.github.sha`로 받은 커밋 해시(16진수 40자).
fn commit_from_response(body: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(body).ok()?.trim();
    (text.len() == 40 && text.bytes().all(|b| b.is_ascii_hexdigit())).then(|| text.to_string())
}

/// GitHub가 쓰는 UTC 시각 `2026-12-11T03:12:00Z` → 유닉스 초.
fn unix_of(text: &str) -> Option<i64> {
    let (date, time) = text.strip_suffix('Z')?.split_once('T')?;
    let mut date = date.split('-');
    let year = date.next()?.parse::<i64>().ok()?;
    let [month, day] = [date.next()?, date.next()?].map(|part| part.parse::<u32>().ok());
    let mut time = time.split(':').map(|part| part.parse::<u32>().ok());
    let [hour, minute, second] = [time.next()??, time.next()??, time.next()??];
    let (month, day) = (month?, day?);
    let valid = date.next().is_none()
        && time.next().is_none()
        && (1..=12).contains(&month)
        && (1..=31).contains(&day)
        && hour < 24
        && minute < 60
        && second <= 60;
    valid.then(|| {
        names::days_of(year, month, day) * 86_400 + i64::from(hour) * 3600 + i64::from(minute) * 60 + i64::from(second)
    })
}

/// 같은 번호로 다시 낸 릴리스의 이름. 낸 날을 현지 날짜로 붙인다.
fn rebuilt_name(release: &Release, offset_secs: i32) -> String {
    match release.published {
        Some(unix) => {
            let (_, month, day, ..) = names::civil(unix, offset_secs);
            tf!("{tag}, {month}월 {day}일", tag = release.tag, month, day)
        }
        None => release.tag.clone(),
    }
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
    fn reads_the_tag_and_date_from_the_github_response() {
        let body = br#"{"url":"https://api.github.com/...","tag_name":"v0.2.0","name":"Katarina v0.2.0","draft":false,"published_at":"2026-12-10T18:30:00Z"}"#;
        let release = release_from_response(body).unwrap();
        assert_eq!(release.tag, "v0.2.0");
        assert_eq!(release.published, Some(1_796_927_400));
        let undated = release_from_response(br#"{"tag_name":"v0.2.0","published_at":null}"#).unwrap();
        assert_eq!(undated.published, None);
        assert_eq!(release_from_response(br#"{"message":"Not Found"}"#), None);
        assert_eq!(release_from_response(br#"{"tag_name":7}"#), None);
        assert_eq!(release_from_response(b"<html>"), None);
    }

    #[test]
    fn reads_only_a_whole_commit_hash() {
        let sha = "1d8050f0123456789abcdef0123456789abcdef0";
        assert_eq!(
            commit_from_response(format!("{sha}\n").as_bytes()).as_deref(),
            Some(sha)
        );
        assert_eq!(commit_from_response(b"1d8050f"), None);
        assert_eq!(
            commit_from_response(br#"{"message":"No commit found for SHA: v9"}"#),
            None
        );
        assert_eq!(commit_from_response(&[0xff; 40]), None);
    }

    #[test]
    fn github_times_become_unix_seconds() {
        assert_eq!(unix_of("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(unix_of("2026-12-10T18:30:00Z"), Some(1_796_927_400));
        for bad in [
            "2026-12-10T18:30:00",
            "2026-13-10T18:30:00Z",
            "2026-12-10T24:00:00Z",
            "2026-12-10",
            "2026-12-10T-1:30:00Z",
            "",
        ] {
            assert_eq!(unix_of(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_rebuilt_release_is_named_by_its_local_date() {
        let release = Release {
            tag: "v0.2.0".into(),
            published: Some(1_796_927_400),
        };
        // 2026-12-10 18:30 UTC는 서울에서 12월 11일 새벽이다.
        assert_eq!(rebuilt_name(&release, 9 * 3600), "v0.2.0, 12월 11일");
        assert_eq!(rebuilt_name(&release, 0), "v0.2.0, 12월 10일");
        let undated = Release {
            tag: "v0.2.0".into(),
            published: None,
        };
        assert_eq!(rebuilt_name(&undated, 9 * 3600), "v0.2.0");
    }

    /// 실제 GitHub에 묻는다. 네트워크가 필요해 기본으로는 돌지 않는다.
    /// `cargo test -p katarina-app update -- --ignored`
    #[test]
    #[ignore = "network"]
    fn asks_github_for_the_latest_release() {
        let cancel = AtomicBool::new(false);
        let release = latest_release(&cancel).expect("a published release");
        assert!(release.tag.starts_with('v'), "{}", release.tag);
        assert!(release.published.is_some());
        assert!(tag_commit(&release.tag, &cancel).is_some());
    }
}
