//! 운영체제에서 사용자가 고른 화면 언어들(설정 ▸ 일반 ▸ 인터페이스 언어 ▸ 시스템 언어, FilmCraft는 `sys-locale`로
//! 읽는다). 새 의존성 없이 읽는다: macOS는 `defaults read -g AppleLanguages`, Windows는
//! `GetUserPreferredUILanguages`, 그 밖은 `LANGUAGE`·`LC_ALL`·`LC_MESSAGES`·`LANG` 환경 변수. 읽지 못하면 빈 목록이다
//! (화면은 영어, FilmCraft와 같다).

/// 사용자가 고른 언어들(`ko-KR`, `en_US.UTF-8` 꼴, 앞의 것이 먼저).
pub fn system_languages() -> Vec<String> {
    #[cfg(target_os = "macos")]
    let languages = apple_languages();
    #[cfg(windows)]
    let languages = windows_languages();
    #[cfg(not(any(target_os = "macos", windows)))]
    let languages = environment_languages(|name| std::env::var(name).ok());
    languages
}

/// `defaults read -g AppleLanguages`(시스템 설정 ▸ 일반 ▸ 언어 및 지역의 선호 언어 목록). 2초 안에 끝나지 않으면 없다.
#[cfg(target_os = "macos")]
fn apple_languages() -> Vec<String> {
    use std::sync::atomic::AtomicBool;

    let mut command = katarina_media::process::command(std::path::Path::new("/usr/bin/defaults"));
    command.args(["read", "-g", "AppleLanguages"]);
    let limits = katarina_media::process::Limits {
        timeout: std::time::Duration::from_secs(2),
        max_stdout: 64 * 1024,
        cancel: &AtomicBool::new(false),
    };
    match katarina_media::process::run_limited(&mut command, limits) {
        Ok(out) if out.status.success() => parse_apple_languages(&String::from_utf8_lossy(&out.stdout)),
        Ok(out) => {
            log::warn!("defaults read AppleLanguages failed: {}", out.stderr);
            Vec::new()
        }
        Err(error) => {
            log::warn!("could not run defaults: {error:?}");
            Vec::new()
        }
    }
}

/// `defaults`가 쓰는 목록(`(\n    "ko-KR",\n    en\n)`)의 항목들.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn parse_apple_languages(text: &str) -> Vec<String> {
    text.lines()
        .map(|line| line.trim().trim_end_matches(',').trim_matches('"').trim())
        .filter(|item| !item.is_empty() && *item != "(" && *item != ")")
        .map(str::to_string)
        .collect()
}

/// Windows의 화면 언어 목록(`ko-KR` 꼴).
///
/// 표준 라이브러리로는 알 길이 없고, 새 의존성 없이 읽으려면 `kernel32`의 `GetUserPreferredUILanguages`뿐이다. 그래서
/// `unsafe`는 이 함수에만 둔다. 처음 부를 때는 버퍼 없이 필요한 길이(UTF-16 글자 수)만 받고, 둘째는 그 길이의 버퍼를
/// 넘긴다. 함수는 넘긴 세 포인터만 읽고 쓰며, 모두 이 함수가 끝날 때까지 살아 있다. 받은 글자는 NUL로 나뉘고 NUL 둘로
/// 끝난다.
#[cfg(windows)]
fn windows_languages() -> Vec<String> {
    const MUI_LANGUAGE_NAME: u32 = 0x8;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetUserPreferredUILanguages(flags: u32, count: *mut u32, buffer: *mut u16, size: *mut u32) -> i32;
    }
    let (mut count, mut size) = (0u32, 0u32);
    // SAFETY: 위 설명과 같다(버퍼 없이 길이만 묻는다).
    let asked = unsafe { GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &mut count, std::ptr::null_mut(), &mut size) };
    if asked == 0 || size == 0 {
        return Vec::new();
    }
    let mut buffer = vec![0u16; size as usize];
    // SAFETY: 위 설명과 같다(`size`는 `buffer`의 길이다).
    let read = unsafe { GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &mut count, buffer.as_mut_ptr(), &mut size) };
    if read == 0 {
        return Vec::new();
    }
    buffer.truncate(size as usize);
    String::from_utf16_lossy(&buffer)
        .split('\0')
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

/// POSIX 환경 변수의 언어들: `LANGUAGE`(`ko:en`처럼 여럿), 없으면 `LC_ALL`, `LC_MESSAGES`, `LANG`의 첫 값.
#[cfg_attr(any(target_os = "macos", windows), allow(dead_code))]
fn environment_languages(var: impl Fn(&str) -> Option<String>) -> Vec<String> {
    let set = |name: &str| var(name).filter(|v| !v.is_empty());
    if let Some(list) = set("LANGUAGE") {
        return list.split(':').filter(|s| !s.is_empty()).map(str::to_string).collect();
    }
    ["LC_ALL", "LC_MESSAGES", "LANG"]
        .into_iter()
        .find_map(set)
        .into_iter()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apple_language_lists_and_environment_variables_read_back() {
        let text = "(\n    \"ko-KR\",\n    \"en-US\",\n    ja\n)\n";
        assert_eq!(parse_apple_languages(text), ["ko-KR", "en-US", "ja"]);
        assert!(parse_apple_languages("").is_empty());
        let env = |pairs: &'static [(&'static str, &'static str)]| {
            move |name: &str| pairs.iter().find(|(k, _)| *k == name).map(|(_, v)| v.to_string())
        };
        assert_eq!(
            environment_languages(env(&[("LANGUAGE", "ko:en"), ("LANG", "C")])),
            ["ko", "en"]
        );
        assert_eq!(
            environment_languages(env(&[("LANGUAGE", ""), ("LANG", "en_US.UTF-8")])),
            ["en_US.UTF-8"]
        );
        assert_eq!(
            environment_languages(env(&[("LC_ALL", "ko_KR.UTF-8"), ("LANG", "en_US.UTF-8")])),
            ["ko_KR.UTF-8"]
        );
        assert!(environment_languages(env(&[])).is_empty());
    }
}
