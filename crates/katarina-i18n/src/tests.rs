use std::collections::HashMap;

use super::*;
use crate::table::{parse, placeholders};

fn has_hangul(s: &str) -> bool {
    s.chars()
        .any(|c| matches!(c, '\u{1100}'..='\u{11ff}' | '\u{3130}'..='\u{318f}' | '\u{ac00}'..='\u{d7a3}'))
}

/// 모든 조각이 읽히고, 항목마다 자리 이름이 같고, 번역에 한글이 없고, 끝의 "…"가 같다.
#[test]
fn fragments_are_well_formed() {
    for language in Language::ALL.into_iter().filter(|l| *l != Language::Ko) {
        let code = language.code();
        assert!(!language.fragments().is_empty(), "{code}: no fragments");
        for (name, text) in language.fragments() {
            let (entries, errors) = parse(text);
            assert!(errors.is_empty(), "{code}/{name}: {errors:?}");
            for (_, source, translation) in &entries {
                let (mut a, mut b) = (placeholders(source), placeholders(translation));
                a.sort_unstable();
                b.sort_unstable();
                assert_eq!(
                    a, b,
                    "{code}/{name}: placeholders differ in {source:?} → {translation:?}"
                );
                assert!(
                    !has_hangul(translation),
                    "{code}/{name}: Hangul in {source:?} → {translation:?}"
                );
                assert_eq!(
                    source.ends_with('…'),
                    translation.ends_with('…'),
                    "{code}/{name}: ellipsis differs in {source:?} → {translation:?}"
                );
            }
        }
    }
}

/// 같은 열쇠(문맥과 한국어)를 여러 조각이나 한 조각에 여러 번 두어도 번역은 하나다.
#[test]
fn no_key_has_two_translations() {
    for language in Language::ALL.into_iter().filter(|l| *l != Language::Ko) {
        let mut seen: HashMap<(String, String), (String, &str)> = HashMap::new();
        let mut conflicts = Vec::new();
        for (name, text) in language.fragments() {
            for (context, source, translation) in parse(text).0 {
                if let Some((first, first_name)) = seen.get(&(context.clone(), source.clone())) {
                    if *first != translation {
                        conflicts.push(format!(
                            "{context:?} {source:?}: {first_name} → {first:?}, {name} → {translation:?}"
                        ));
                    }
                } else {
                    seen.insert((context, source), (translation, name));
                }
            }
        }
        assert!(conflicts.is_empty(), "{}:\n{}", language.code(), conflicts.join("\n"));
    }
}

#[test]
fn escapes_comments_and_contexts_are_read() {
    let text =
        "# 주석\n\n줄\\n바꿈\tLine\\nbreak\n탭\\t글자\tTab\\tchar\n역\\\\빗금\tBack\\\\slash\nmenu\t편집\tEdit\n";
    let (entries, errors) = parse(text);
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(
        entries,
        [
            ("".into(), "줄\n바꿈".into(), "Line\nbreak".into()),
            ("".into(), "탭\t글자".into(), "Tab\tchar".into()),
            ("".into(), "역\\빗금".into(), "Back\\slash".into()),
            ("menu".into(), "편집".into(), "Edit".into()),
        ]
    );
    let table = Table::new(&[("a", text)]);
    assert_eq!(table.plain("줄\n바꿈"), Some("Line\nbreak"));
    assert_eq!(table.contextual("menu", "편집"), Some("Edit"));
    assert_eq!(table.plain("편집"), None);
    // 칸이 모자라거나 남거나 빈 줄은 틀린 줄이다.
    let (entries, errors) = parse("하나\n\t빈 문맥\tx\n가\t\n가\t나\t다\t라\n");
    assert!(entries.is_empty());
    assert_eq!(errors.len(), 4, "{errors:?}");
}

#[test]
fn placeholders_fill_in_any_order() {
    assert_eq!(placeholders("{a} 그리고 {b}"), ["a", "b"]);
    assert_eq!(fmt("{b} then {a}", &[("a", "1"), ("b", "2")]), "2 then 1");
    assert_eq!(fmt("{unknown} {a", &[("a", "1")]), "{unknown} {a");
    assert_eq!(fmt("없음", &[]), "없음");
}

#[test]
fn unknown_text_passes_through_and_codes_round_trip() {
    for language in Language::ALL {
        assert_eq!(language.tr("표에 없는 글자"), "표에 없는 글자");
        assert_eq!(language.tr("clip.mp4"), "clip.mp4");
        assert_eq!(Language::parse(language.code()), Some(language));
    }
    assert_eq!(Language::Ko.tr("파일"), "파일");
    assert_eq!(Language::En.tr("파일"), "File");
    assert_eq!(Language::parse("system"), None);
    assert_eq!(Language::parse("ja"), None);
    // 문맥 항목이 없으면 문맥 없는 항목을 쓴다.
    assert_eq!(Language::En.tr_ctx("no such context", "파일"), "File");
}

fn locales(tags: &[&str]) -> Language {
    Language::from_locales(&tags.iter().map(|t| t.to_string()).collect::<Vec<_>>())
}

/// 시스템 언어: 화면이 가진 첫 언어, 없으면 영어(FilmCraft와 같다).
#[test]
fn system_language_is_the_first_known_preferred_language() {
    for tag in ["ko", "KO", "ko-KR", "ko_KR.UTF-8", "ko-Kore-KR"] {
        assert_eq!(locales(&[tag]), Language::Ko, "{tag}");
    }
    for tag in ["en", "en-US", "en_GB.UTF-8", "EN-us"] {
        assert_eq!(locales(&[tag]), Language::En, "{tag}");
    }
    assert_eq!(locales(&["en-US", "ko-KR"]), Language::En);
    assert_eq!(locales(&["ja-JP", "ko-KR"]), Language::Ko, "Japanese has no table");
    for none in [&[][..], &["ja-JP"], &["C"], &["POSIX"], &[""], &["kor"], &["-ko"]] {
        assert_eq!(locales(none), Language::En, "{none:?}");
    }
}

/// 이 테스트만 지금 언어를 바꾼다(다른 테스트는 언어를 정해 부른다).
#[test]
fn macros_follow_the_current_language() {
    assert_eq!(current(), Language::Ko);
    let n = 3;
    assert_eq!(t!("파일"), "파일");
    assert_eq!(tf!("최근 항목 {n}", n), "최근 항목 3");
    assert_eq!(tn!("파일"), "파일");
    set_current(Language::En);
    assert_eq!(t!("파일"), "File");
    assert_eq!(t!("표에 없는 글자"), "표에 없는 글자");
    assert_eq!(tf!("최근 항목 {n}", n = n + 1), "Recent Item 4");
    assert_eq!(tc!("workspace", "편집"), "Editing");
    assert_eq!(tc!("workspace", "파일"), "File");
    assert_eq!(tn!("파일"), "파일");
    assert_eq!(t_dyn(tn!("파일")), "File");
    set_current(Language::Ko);
    assert_eq!(tc!("workspace", "편집"), "편집");
}
