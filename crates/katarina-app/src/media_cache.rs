//! 미디어 캐시(설정 ▸ 미디어 캐시, FilmCraft `crates/engine/src/settings/media_cache.rs`): 다시 만들 수 있는 파일을
//! 두는 폴더. 지금은 저장하지 않은 프로젝트의 렌더 파일(`Previews/untitled-…`)이 여기에 있다.
//!
//! 위치를 고르면 그 안에 전용 폴더(`Katarina Media Cache`)를 만들어 쓴다. 정책과 "삭제…"는 이 폴더의 파일을 모두
//! 지우므로, 사용자가 고른 폴더(홈, 촬영본 폴더)를 그대로 쓰면 상관없는 파일까지 잃는다. 연결(심볼릭 링크)인 폴더는
//! 지우지 않는다.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use crate::prefs::MediaCachePrefs;

/// 고른 위치 안에 만드는 폴더 이름.
pub const CUSTOM_FOLDER: &str = "Katarina Media Cache";

/// 미디어 캐시 폴더: 고른 위치의 [`CUSTOM_FOLDER`], 없으면 앱 데이터 폴더의 `Media Cache`. 앱 데이터 폴더를 모르면
/// (설정 파일이 없는 테스트) `None`이고, 그때는 렌더 파일을 원래 임시 폴더에 둔다.
pub fn dir(prefs: &MediaCachePrefs, data_dir: Option<&Path>) -> Option<PathBuf> {
    let location = prefs.location.trim();
    if !location.is_empty() {
        return Some(PathBuf::from(location).join(CUSTOM_FOLDER));
    }
    data_dir.map(|d| d.join("Media Cache"))
}

/// 저장하지 않은 프로젝트의 렌더 파일을 두는 곳.
pub fn previews_root(cache: &Path) -> PathBuf {
    cache.join("Previews")
}

/// `dir` 아래의 파일(하위 폴더까지): (경로, 크기, 고친 때).
fn files(dir: &Path) -> Vec<(PathBuf, u64, SystemTime)> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&d) else { continue };
        for e in entries.flatten() {
            let Ok(md) = e.metadata() else { continue };
            if md.is_dir() {
                stack.push(e.path());
            } else {
                out.push((e.path(), md.len(), md.modified().unwrap_or(SystemTime::UNIX_EPOCH)));
            }
        }
    }
    out
}

/// 미디어 캐시의 (파일 수, 크기).
pub fn usage(dir: &Path) -> (usize, u64) {
    let f = files(dir);
    (f.len(), f.iter().map(|x| x.1).sum())
}

/// `keep` 안의 것을 빼고 지운다: (지운 파일 수, 크기).
fn remove(list: &[(PathBuf, u64, SystemTime)], keep: Option<&Path>) -> (usize, u64) {
    let mut n = (0, 0);
    for (p, len, _) in list {
        if keep.is_some_and(|k| p.starts_with(k)) {
            continue;
        }
        if std::fs::remove_file(p).is_ok() {
            n.0 += 1;
            n.1 += len;
        }
    }
    n
}

/// 빈 폴더를 지울 때 내려가는 가장 깊은 단계.
const MAX_PRUNE_DEPTH: usize = 64;

/// `dir` 아래의 빈 폴더를 지운다(`keep`과 그 위 폴더는 남긴다). 연결은 따라가지 않는다.
fn prune(dir: &Path, keep: Option<&Path>, depth: usize) {
    if depth >= MAX_PRUNE_DEPTH {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        if !e.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        let p = e.path();
        prune(&p, keep, depth + 1);
        if keep.is_none_or(|k| !k.starts_with(&p)) {
            let _ = std::fs::remove_dir(&p);
        }
    }
}

/// 지워도 되는 폴더인지: 연결이 아닌 진짜 폴더.
fn cleanable(dir: &Path) -> bool {
    std::fs::symlink_metadata(dir).is_ok_and(|m| m.file_type().is_dir())
}

/// 미디어 캐시 관리 ▸ 정책을 `now`에 적용한다(`keep`, 열린 프로젝트의 파일은 건드리지 않는다): (지운 파일 수, 크기).
/// 오래된 파일은 고친 때가 `older_than_days`일보다 오래된 것, 크기는 `max_size_gb`×10⁹ 바이트 아래가 될 때까지
/// 오래된 것부터 지운다.
pub fn enforce(dir: &Path, prefs: &MediaCachePrefs, keep: Option<&Path>, now: SystemTime) -> (usize, u64) {
    if !cleanable(dir) {
        return (0, 0);
    }
    let mut all = files(dir);
    let removed = match prefs.management.as_str() {
        "olderThan" => {
            let max_age = Duration::from_secs(u64::from(prefs.older_than_days) * 86_400);
            let old: Vec<_> = all
                .into_iter()
                .filter(|f| now.duration_since(f.2).is_ok_and(|age| age > max_age))
                .collect();
            remove(&old, keep)
        }
        "exceedsSize" => {
            let limit = u64::from(prefs.max_size_gb) * 1_000_000_000;
            let mut total: u64 = all.iter().map(|f| f.1).sum();
            all.sort_by_key(|f| f.2);
            let mut doomed = Vec::new();
            for f in all {
                if total <= limit {
                    break;
                }
                if keep.is_some_and(|k| f.0.starts_with(k)) {
                    continue;
                }
                total -= f.1;
                doomed.push(f);
            }
            remove(&doomed, keep)
        }
        _ => (0, 0),
    };
    prune(dir, keep, 0);
    removed
}

/// "삭제…": `keep`을 빼고 미디어 캐시의 파일을 모두 지운다: (지운 파일 수, 크기).
pub fn clean(dir: &Path, keep: Option<&Path>) -> (usize, u64) {
    if !cleanable(dir) {
        return (0, 0);
    }
    let r = remove(&files(dir), keep);
    prune(dir, keep, 0);
    r
}

/// 파일 크기(MB, 1 GB부터는 GB).
pub fn size_text(bytes: u64) -> String {
    if bytes >= 1 << 30 {
        format!("{:.1} GB", bytes as f64 / f64::from(1u32 << 30))
    } else {
        format!("{:.1} MB", bytes as f64 / f64::from(1u32 << 20))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: &Path, bytes: usize, age_days: u64) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, vec![0u8; bytes]).unwrap();
        let when = SystemTime::now() - Duration::from_secs(age_days * 86_400);
        std::fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(when)
            .unwrap();
    }

    #[test]
    fn a_chosen_location_gets_its_own_folder() {
        let prefs = MediaCachePrefs::default();
        assert_eq!(
            dir(&prefs, Some(Path::new("/data"))).unwrap(),
            Path::new("/data/Media Cache")
        );
        assert_eq!(dir(&prefs, None), None);
        let chosen = MediaCachePrefs {
            location: " /Volumes/빠른 디스크 ".into(),
            ..prefs
        };
        assert_eq!(
            dir(&chosen, None).unwrap(),
            Path::new("/Volumes/빠른 디스크").join(CUSTOM_FOLDER)
        );
    }

    #[test]
    fn the_policy_and_delete_keep_the_open_project_previews() {
        let root = tempfile::tempdir().unwrap();
        let cache = root.path().join("cache");
        let keep = previews_root(&cache).join("untitled-1");
        write(&previews_root(&cache).join("untitled-0/old.mov"), 10, 200);
        write(&previews_root(&cache).join("untitled-0/new.mov"), 10, 1);
        write(&keep.join("mine.mov"), 10, 300);
        assert_eq!(usage(&cache), (3, 30));

        // 정책 없음: 지우지 않는다.
        let never = MediaCachePrefs::default();
        assert_eq!(enforce(&cache, &never, Some(&keep), SystemTime::now()), (0, 0));
        // 90일보다 오래된 것만(열린 프로젝트의 것은 남긴다).
        let older = MediaCachePrefs {
            management: "olderThan".into(),
            ..never.clone()
        };
        assert_eq!(enforce(&cache, &older, Some(&keep), SystemTime::now()), (1, 10));
        assert!(keep.join("mine.mov").exists());
        // 삭제…: 나머지를 모두 지우고 빈 폴더도 지운다.
        assert_eq!(clean(&cache, Some(&keep)), (1, 10));
        assert!(!previews_root(&cache).join("untitled-0").exists());
        assert!(keep.join("mine.mov").exists());
        assert_eq!(clean(&cache, None), (1, 10));
        assert_eq!(usage(&cache), (0, 0));
    }
}
