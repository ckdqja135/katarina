//! 자동 저장 파일의 이름과 회전. 규칙은 FilmCraft(`crates/format/src/autosave.rs`)와 같다.
//!
//! 자동 저장본은 프로젝트 옆 `Auto-Save` 폴더에 `<프로젝트 이름>-YYYY-MM-DD_HH-MM-SS-<유닉스 초>.katarina`로
//! 쓴다. 앞의 시각은 사람이 읽는 현지 시각이고, 뒤의 유닉스 초가 순서를 정한다(서머타임이 끝나 시계가
//! 되돌아가거나 같은 시각이 두 번 와도 순서가 맞다). 같은 이름이 이미 있으면 `-collision-N`을 붙인다.
//! 쓴 뒤에는 그 프로젝트의 자동 저장본이 최대 버전 수를 넘지 않게 오래된 것부터 지운다. 이름이 정확히
//! `<이름>-<시각>`, `<이름>-<시각>-<유닉스 초>`, `<이름>-<시각>-<유닉스 초>-collision-N`인 파일만 건드린다.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::project_file::{self, EXTENSION};

/// 프로젝트 옆에 만드는 자동 저장 폴더의 이름.
pub const AUTO_SAVE_DIR: &str = "Auto-Save";
/// 저장한 적 없는 프로젝트의 이름.
pub const UNTITLED: &str = "제목 없음";

/// 프로젝트 파일의 자동 저장 폴더.
pub fn auto_save_dir(project: &Path) -> PathBuf {
    project
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
        .join(AUTO_SAVE_DIR)
}

/// 파일 이름에 쓸 수 있게 고친 프로젝트 이름(경로 구분자, 금지 문자, 제어 문자는 `_`).
pub fn file_stem(name: &str) -> String {
    let safe: String = name
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                '_'
            } else {
                c
            }
        })
        .collect();
    let safe = safe.trim().trim_matches('.');
    if safe.is_empty() { UNTITLED.into() } else { safe.into() }
}

/// 1970-01-01부터 센 날 수 → (연, 월, 일), 그레고리력을 앞으로도 그대로 쓴다.
fn date_of(days: i64) -> (i64, u32, u32) {
    // 3월에 시작하는 해로 세면 윤일이 해의 끝에 온다. 400년(146097일)마다 달력이 되풀이된다.
    let shifted = days + 719_468;
    let era = shifted.div_euclid(146_097);
    let day_of_era = shifted.rem_euclid(146_097);
    let year_of_era = (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_from_march = (5 * day_of_year + 2) / 153;
    let day = (day_of_year - (153 * month_from_march + 2) / 5 + 1) as u32;
    let month = if month_from_march < 10 {
        month_from_march + 3
    } else {
        month_from_march - 9
    } as u32;
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

/// (연, 월, 일) → 1970-01-01부터 센 날 수. [`date_of`]의 반대.
pub(crate) fn days_of(year: i64, month: u32, day: u32) -> i64 {
    let year = year - i64::from(month <= 2);
    let era = year.div_euclid(400);
    let year_of_era = year.rem_euclid(400);
    let month = i64::from(month);
    let month_from_march = if month > 2 { month - 3 } else { month + 9 };
    let day_of_year = (153 * month_from_march + 2) / 5 + i64::from(day) - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// 유닉스 시각을 `offset_secs`만큼 옮긴 날짜와 시각 (연, 월, 일, 시, 분, 초). 옮기다 넘치면 1970년 1월 1일.
pub fn civil(unix: i64, offset_secs: i32) -> (i64, u32, u32, u32, u32, u32) {
    let Some(secs) = unix.checked_add(i64::from(offset_secs)) else {
        return (1970, 1, 1, 0, 0, 0);
    };
    let (year, month, day) = date_of(secs.div_euclid(86_400));
    let of_day = secs.rem_euclid(86_400) as u32;
    (year, month, day, of_day / 3600, of_day / 60 % 60, of_day % 60)
}

/// 파일 이름에 넣는 시각 `YYYY-MM-DD_HH-MM-SS`.
pub fn timestamp(unix: i64, offset_secs: i32) -> String {
    let (y, mo, d, h, mi, s) = civil(unix, offset_secs);
    format!("{y:04}-{mo:02}-{d:02}_{h:02}-{mi:02}-{s:02}")
}

/// 화면에 보이는 시각 `YYYY-MM-DD HH:MM:SS`.
pub fn display_time(unix: i64, offset_secs: i32) -> String {
    let (y, mo, d, h, mi, s) = civil(unix, offset_secs);
    format!("{y:04}-{mo:02}-{d:02} {h:02}:{mi:02}:{s:02}")
}

/// 자동 저장본의 이름 `<이름>-YYYY-MM-DD_HH-MM-SS-<유닉스 초>.katarina`.
pub fn auto_save_name(name: &str, unix: i64, offset_secs: i32) -> String {
    format!(
        "{}-{}-{unix}.{EXTENSION}",
        file_stem(name),
        timestamp(unix, offset_secs)
    )
}

/// `YYYY-MM-DD_HH-MM-SS`의 꼴인지.
fn is_stamp(s: &str) -> bool {
    s.len() == 19
        && s.bytes().enumerate().all(|(i, b)| match i {
            4 | 7 | 13 | 16 => b == b'-',
            10 => b'_' == b,
            _ => b.is_ascii_digit(),
        })
}

/// 앞에 0이 없는 정수(`to_string`과 똑같이 쓰인 것)만 읽는다.
fn canonical<T: std::str::FromStr + ToString>(digits: &str) -> Option<T> {
    let n: T = digits.parse().ok()?;
    (n.to_string() == digits).then_some(n)
}

/// 이름에서 `<이름>-`과 확장자를 뗀 나머지 → (시각, 유닉스 초, 충돌 번호). 자동 저장본의 꼴이 아니면 `None`.
fn parse_rest(rest: &str) -> Option<(&str, Option<i64>, Option<u64>)> {
    let stamp = rest.get(..19).filter(|s| is_stamp(s))?;
    let tail = &rest[19..];
    if tail.is_empty() {
        return Some((stamp, None, None));
    }
    let tail = tail.strip_prefix('-')?;
    let (unix, collision) = match tail.split_once("-collision-") {
        Some((unix, n)) => (unix, Some(canonical::<u64>(n)?)),
        None => (tail, None),
    };
    Some((stamp, Some(canonical::<i64>(unix)?), collision))
}

/// `dir`에 있는 `name` 프로젝트의 자동 저장본(파일만), 오래된 것부터. 순서는 이름의 유닉스 초로 정하고(현지
/// 시계가 아니다), 유닉스 초가 없는 옛 이름은 그보다 앞이다.
pub fn list_auto_saves(dir: &Path, name: &str) -> Vec<PathBuf> {
    let prefix = format!("{}-", file_stem(name));
    let suffix = format!(".{EXTENSION}");
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut found: Vec<(Option<i64>, String, Option<u64>, PathBuf)> = entries
        .filter_map(|entry| {
            let entry = entry.ok()?;
            if !entry.file_type().is_ok_and(|t| t.is_file()) {
                return None;
            }
            let file = entry.file_name();
            let rest = file.to_str()?.strip_prefix(&prefix)?.strip_suffix(&suffix)?;
            let (stamp, unix, collision) = parse_rest(rest)?;
            Some((unix, stamp.to_string(), collision, entry.path()))
        })
        .collect();
    found.sort();
    found.into_iter().map(|(_, _, _, path)| path).collect()
}

/// `name`의 자동 저장본이 `max`개(최소 1개)만 남게 오래된 것부터 지운다. 지운 파일을 돌려준다.
pub fn rotate(dir: &Path, name: &str, max: usize) -> io::Result<Vec<PathBuf>> {
    let all = list_auto_saves(dir, name);
    let extra = all.len().saturating_sub(max.max(1));
    let mut removed = Vec::new();
    for path in all.into_iter().take(extra) {
        fs::remove_file(&path)?;
        removed.push(path);
    }
    Ok(removed)
}

/// 자동 저장본 하나를 `dir`에 쓰고 회전한다. 쓴 파일을 돌려준다. 오래된 자동 저장본을 지우지 못해도 새 것은
/// 썼으므로 성공이다(기록만 남기고 다음 자동 저장 때 다시 지워 본다).
pub fn write_auto_save(
    dir: &Path,
    name: &str,
    unix: i64,
    offset_secs: i32,
    bytes: &[u8],
    max: usize,
) -> io::Result<PathBuf> {
    fs::create_dir_all(dir)?;
    let base = auto_save_name(name, unix, offset_secs);
    let base_stem = base.strip_suffix(&format!(".{EXTENSION}")).unwrap_or(&base).to_string();
    let collision_prefix = format!("{base_stem}-collision-");
    let collided = |n: u64| dir.join(format!("{base_stem}-collision-{n}.{EXTENSION}"));
    // 이미 있는 가장 큰 충돌 번호 다음부터 쓴다. 회전으로 비어 있는 작은 번호를 다시 쓰면 더 새 파일인데도
    // 앞으로 정렬돼 가장 오래된 것으로 지워진다.
    let highest = fs::read_dir(dir)?
        .filter_map(|entry| {
            let file = entry.ok()?.file_name();
            let digits = file
                .to_str()?
                .strip_prefix(&collision_prefix)?
                .strip_suffix(&format!(".{EXTENSION}"))?
                .to_string();
            canonical::<u64>(&digits)
        })
        .max();
    let exhausted = || io::Error::other("auto-save name exhausted");
    let mut next = match highest {
        Some(n) => n.checked_add(1).ok_or_else(exhausted)?,
        None => 1,
    };
    let mut path = if highest.is_some() {
        let path = collided(next);
        next = next.checked_add(1).ok_or_else(exhausted)?;
        path
    } else {
        dir.join(&base)
    };
    loop {
        match project_file::create_new(&path, bytes) {
            Ok(()) => break,
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                path = collided(next);
                next = next.checked_add(1).ok_or_else(exhausted)?;
            }
            Err(e) => return Err(e),
        }
    }
    if let Err(e) = rotate(dir, name, max) {
        log::warn!("could not remove old auto-saves in {}: {e}", dir.display());
    }
    Ok(path)
}

/// 그 유닉스 시각의 현지 시간대(UTC와의 차이, 초). 알 수 없으면 0.
pub fn local_offset(unix: i64) -> i32 {
    let Some([year, month, day, hour, minute, second]) = local_fields(unix) else {
        return 0;
    };
    let (Ok(month), Ok(day)) = (u32::try_from(month), u32::try_from(day)) else {
        return 0;
    };
    let local = days_of(year, month, day) * 86_400 + hour * 3600 + minute * 60 + second;
    // 시간대는 하루를 넘지 않는다. 넘으면 시각을 운영체제에 넘기다 잘린 것이다.
    i32::try_from(local - unix)
        .ok()
        .filter(|offset| offset.abs() < 86_400)
        .unwrap_or(0)
}

/// 운영체제가 계산한 현지 날짜와 시각 [연, 월, 일, 시, 분, 초].
///
/// 표준 라이브러리는 현지 시간대를 알려 주지 않고, 새 의존성 없이 알 길은 C 라이브러리의 `localtime_r`
/// (Windows는 `localtime_s`)뿐이다. 그래서 `unsafe`는 이 함수에만 둔다. 두 함수 모두 스레드에 안전하고
/// 넘긴 두 포인터만 읽고 쓰며, 둘 다 이 함수가 끝날 때까지 살아 있다. `tm`은 정수(Unix에서는 시간대 이름
/// 포인터도)만 담은 C 구조체라 0으로 채운 값도 올바른 값이다. `time_t`가 32비트인 곳에서 잘린 시각은
/// [`local_offset`]이 하루를 넘는 차이로 걸러 낸다.
#[cfg(any(unix, windows))]
fn local_fields(unix: i64) -> Option<[i64; 6]> {
    let time = unix as libc::time_t;
    // SAFETY: 위 설명과 같다.
    let tm = unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        #[cfg(unix)]
        let ok = !libc::localtime_r(&time, &mut tm).is_null();
        #[cfg(windows)]
        let ok = libc::localtime_s(&mut tm, &time) == 0;
        ok.then_some(tm)
    }?;
    Some([
        i64::from(tm.tm_year) + 1900,
        i64::from(tm.tm_mon) + 1,
        i64::from(tm.tm_mday),
        i64::from(tm.tm_hour),
        i64::from(tm.tm_min),
        i64::from(tm.tm_sec),
    ])
}

#[cfg(not(any(unix, windows)))]
fn local_fields(_unix: i64) -> Option<[i64; 6]> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn civil_dates() {
        assert_eq!(timestamp(0, 0), "1970-01-01_00-00-00");
        // 2026-09-30 13:45:07 UTC
        assert_eq!(timestamp(1_790_775_907, 0), "2026-09-30_13-45-07");
        assert_eq!(timestamp(1_790_775_907, 2 * 3600), "2026-09-30_15-45-07");
        assert_eq!(timestamp(1_790_775_907, -14 * 3600), "2026-09-29_23-45-07");
        assert_eq!(display_time(951_782_400, 0), "2000-02-29 00:00:00");
        assert_eq!(timestamp(-1, 0), "1969-12-31_23-59-59");
    }

    #[test]
    fn far_years_are_kept_and_only_an_overflowing_shift_falls_back_to_the_epoch() {
        assert_eq!(timestamp(10_000_000_000_000, 0), "318857-05-20_17-46-40");
        assert_eq!(timestamp(253_402_300_800, 0), "10000-01-01_00-00-00");
        assert_eq!(display_time(-10_000_000_000_000, 0), "-314918-08-13 06:13:20");
        assert_eq!(display_time(i64::MAX, 0), "292277026596-12-04 15:30:07");
        assert_eq!(display_time(i64::MIN, 0), "-292277022657-01-27 08:29:52");
        assert_eq!(civil(i64::MAX, 3600), (1970, 1, 1, 0, 0, 0));
        assert_eq!(civil(i64::MIN, -3600), (1970, 1, 1, 0, 0, 0));
    }

    #[test]
    fn days_and_dates_round_trip() {
        for days in [-1_000_000, -719_468, -1, 0, 1, 11_016, 20_000, 2_932_896] {
            let (y, m, d) = date_of(days);
            assert_eq!(days_of(y, m, d), days, "{y}-{m}-{d}");
        }
        assert_eq!(days_of(2000, 2, 29), 11_016);
    }

    #[test]
    fn the_local_offset_is_a_whole_time_zone() {
        // 시간대는 실행하는 컴퓨터마다 다르다: 하루 안이고, 분 단위이며, 현지 시각과 맞는지만 본다.
        let now = 1_790_775_907;
        let offset = local_offset(now);
        assert!(offset.abs() < 86_400 && offset % 60 == 0, "{offset}");
        let [y, mo, d, h, mi, s] = local_fields(now).unwrap();
        assert_eq!(
            display_time(now, offset),
            format!("{y:04}-{mo:02}-{d:02} {h:02}:{mi:02}:{s:02}")
        );
    }

    #[test]
    fn names_and_stems() {
        assert_eq!(
            auto_save_name("My Film", 0, 0),
            "My Film-1970-01-01_00-00-00-0.katarina"
        );
        assert_eq!(file_stem("a/b:c"), "a_b_c");
        assert_eq!(file_stem("  "), "제목 없음");
        assert_eq!(file_stem(".숨김."), "숨김");
        assert_eq!(auto_save_dir(Path::new("/x/y/p.katarina")), Path::new("/x/y/Auto-Save"));
        assert_eq!(auto_save_dir(Path::new("p.katarina")), Path::new("./Auto-Save"));
    }

    #[test]
    fn rotation_survives_the_clock_going_back_at_the_end_of_dst() {
        let dir = tempfile::tempdir().unwrap();
        let t0 = 1_792_900_000;
        // +02:00의 02:30, 40분 뒤 +01:00이 되어 시계는 02:10.
        let old = write_auto_save(dir.path(), "Cut", t0, 7200, b"old", 1).unwrap();
        let new = write_auto_save(dir.path(), "Cut", t0 + 2400, 3600, b"new", 1).unwrap();
        assert!(new.exists(), "the newest auto-save was deleted by rotation");
        assert!(!old.exists(), "the oldest auto-save should be rotated out");
    }

    #[test]
    fn a_repeated_wall_clock_hour_does_not_overwrite_earlier_saves() {
        let dir = tempfile::tempdir().unwrap();
        let t0 = 1_792_900_000;
        // 같은 현지 시각, 한 시간 차이(+02:00 다음 +01:00).
        let a = write_auto_save(dir.path(), "Cut", t0, 7200, b"first", 5).unwrap();
        let b = write_auto_save(dir.path(), "Cut", t0 + 3600, 3600, b"second", 5).unwrap();
        assert_ne!(a, b);
        assert_eq!(fs::read(&a).unwrap(), b"first");
        assert_eq!(fs::read(&b).unwrap(), b"second");
        assert_eq!(list_auto_saves(dir.path(), "Cut"), vec![a, b]);
    }

    #[test]
    fn the_same_second_keeps_both_saves() {
        let dir = tempfile::tempdir().unwrap();
        let unix = 1_790_000_000;
        let first = write_auto_save(dir.path(), "Cut", unix, 0, b"first", 5).unwrap();
        let second = write_auto_save(dir.path(), "Cut", unix, 0, b"second", 5).unwrap();
        assert_ne!(first, second);
        assert!(second.ends_with(format!("Cut-{}-{unix}-collision-1.katarina", timestamp(unix, 0))));
        assert_eq!(fs::read(&first).unwrap(), b"first");
        assert_eq!(fs::read(&second).unwrap(), b"second");
        let names: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names.len(), 2, "no temporary file is left: {names:?}");
    }

    #[test]
    fn a_save_after_rotation_freed_lower_collisions_is_kept_as_the_newest() {
        let dir = tempfile::tempdir().unwrap();
        let unix = 1_790_000_000;
        let base = write_auto_save(dir.path(), "Cut", unix, 0, b"base", 1).unwrap();
        let first = write_auto_save(dir.path(), "Cut", unix, 0, b"first collision", 1).unwrap();
        assert!(!base.exists() && first.exists());
        let second = write_auto_save(dir.path(), "Cut", unix, 0, b"second collision", 1).unwrap();
        assert!(second.ends_with(format!("Cut-{}-{unix}-collision-2.katarina", timestamp(unix, 0))));
        // 회전이 원래 이름과 1번을 지웠다. 다음 것은 1번을 다시 쓰지 않는다(2번보다 앞으로 정렬돼 지워진다).
        let third = write_auto_save(dir.path(), "Cut", unix, 0, b"third collision", 1).unwrap();
        assert!(third.ends_with(format!("Cut-{}-{unix}-collision-3.katarina", timestamp(unix, 0))));
        assert_eq!(fs::read(&third).unwrap(), b"third collision");
        assert_eq!(list_auto_saves(dir.path(), "Cut"), vec![third]);
    }

    #[test]
    fn rotation_keeps_the_newest_and_touches_only_matching_files() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        for i in 0..7 {
            write_auto_save(d, "Cut", 1_790_000_000 + i * 60, 0, b"{}", 5).unwrap();
        }
        // 이름이 같은 말로 시작하는 다른 프로젝트, 상관없는 파일, 꼴이 맞지 않는 이름.
        let keep = [
            "Cut-Two-2026-01-01_00-00-00.katarina",
            "notes.txt",
            "Cut-2026-09-18_22-13-20-1790000000-collision-01.katarina",
            "Cut-2026-09-18_22-13-20-01790000000.katarina",
            "Cut-2026-09-18_22-13-20.fcproj",
            "Cut-2026-9-18_22-13-20-1790000000.katarina",
            "Cut.katarina",
        ];
        for name in keep {
            fs::write(d.join(name), b"keep").unwrap();
        }
        let left = list_auto_saves(d, "Cut");
        assert_eq!(left.len(), 5);
        let name = |unix: i64| format!("Cut-{}-{unix}.katarina", timestamp(unix, 0));
        assert!(left[0].ends_with(name(1_790_000_120)));
        assert!(left[4].ends_with(name(1_790_000_360)));
        assert_eq!(list_auto_saves(d, "Cut-Two").len(), 1);
        rotate(d, "Cut", 2).unwrap();
        assert_eq!(list_auto_saves(d, "Cut").len(), 2);
        for name in keep {
            assert!(d.join(name).exists(), "{name} must not be touched");
        }
        // 유닉스 초가 없는 옛 이름은 가장 오래된 것으로 친다.
        let legacy = d.join("Cut-2030-01-01_00-00-00.katarina");
        fs::write(&legacy, b"old").unwrap();
        assert_eq!(list_auto_saves(d, "Cut")[0], legacy);
        rotate(d, "Cut", 2).unwrap();
        assert!(!legacy.exists());
    }

    #[test]
    fn a_folder_with_an_auto_save_name_is_left_alone_and_does_not_stop_saving() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        let folder = d.join(format!("Cut-{}-1700000000.katarina", timestamp(1_700_000_000, 0)));
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("inside"), b"x").unwrap();
        let saved = write_auto_save(d, "Cut", 1_790_000_000, 0, b"{}", 1).unwrap();
        assert!(saved.is_file());
        assert!(folder.join("inside").exists());
        assert_eq!(list_auto_saves(d, "Cut"), vec![saved]);
    }
}
