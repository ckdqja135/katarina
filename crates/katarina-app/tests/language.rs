//! 화면 언어(FilmCraft와 같다): 편집 ▸ 언어와 설정 ▸ 일반 ▸ 인터페이스 언어가 메뉴·패널·창의 글자를 바로 바꾸고 설정
//! 파일에 남는다. 시스템 언어는 운영체제의 언어 목록을 따른다.
//!
//! 화면 언어는 프로세스에 하나라 이 파일의 테스트는 차례로 돌고, 끝나면 한국어로 되돌린다(다른 테스트 파일은 따로
//! 돌므로 늘 한국어다). `KATARINA_UI_SCREENSHOTS`가 있으면 영어 화면을 `target/tmp/language-screenshots/`에 저장한다.

mod common;

use std::path::Path;
use std::sync::Mutex;

use eframe::egui::{Key, Modifiers, Role};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use katarina_app::{KatarinaApp, Services};
use katarina_i18n::Language;

/// 언어를 바꾸는 테스트를 하나씩 돌린다.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

/// 앱 데이터 폴더가 `data`이고 운영체제 언어가 `system`인 앱.
fn launch(data: &Path, system: fn() -> Vec<String>) -> Harness<'static, KatarinaApp> {
    let services = Services {
        preferences: Some(data.join("preferences.json")),
        system_languages: system,
        ..common::services()
    };
    let mut harness = common::harness(services);
    steps(&mut harness, 2);
    harness
}

fn steps(harness: &mut Harness<'static, KatarinaApp>, n: usize) {
    for _ in 0..n {
        harness.step();
    }
}

/// 창 안 메뉴 막대에서 메뉴를 열고 항목을 고른다(항목 이름 뒤에는 단축키가, ✓ 항목 앞에는 ✓가 붙을 수 있다).
fn menu(harness: &mut Harness<'static, KatarinaApp>, path: &[&str]) {
    for name in path {
        let with_shortcut = format!("{name} ");
        let checked = format!("✓ {name}");
        harness
            .get_all_by_role(Role::Button)
            .find(|node| {
                node.accesskit_node()
                    .label()
                    .is_some_and(|label| label == *name || label == checked || label.starts_with(&with_shortcut))
            })
            .unwrap_or_else(|| panic!("no menu item {name:?}"))
            .click();
        steps(harness, 3);
    }
}

/// 창 안 메뉴 막대의 메뉴 제목들(차례대로).
fn menu_titles(harness: &Harness<'static, KatarinaApp>) -> Vec<String> {
    let titles = [
        "파일",
        "편집",
        "클립",
        "시퀀스",
        "마커",
        "그래픽",
        "보기",
        "창",
        "도움말",
        "File",
        "Edit",
        "Clip",
        "Sequence",
        "Markers",
        "Graphics",
        "View",
        "Window",
        "Help",
    ];
    harness
        .get_all_by_role(Role::Button)
        .filter_map(|node| node.accesskit_node().label())
        .filter(|label| titles.contains(&label.as_str()))
        .collect()
}

fn saved_language(data: &Path) -> String {
    let text = std::fs::read_to_string(data.join("preferences.json")).unwrap_or_default();
    let file: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
    file["general"]["interface_language"]
        .as_str()
        .unwrap_or_default()
        .to_string()
}

fn korean() -> Vec<String> {
    vec!["ko-KR".into(), "en-US".into()]
}

fn english() -> Vec<String> {
    vec!["en-US".into(), "ko-KR".into()]
}

const KOREAN_MENUS: [&str; 9] = [
    "파일",
    "편집",
    "클립",
    "시퀀스",
    "마커",
    "그래픽",
    "보기",
    "창",
    "도움말",
];
const ENGLISH_MENUS: [&str; 9] = [
    "File", "Edit", "Clip", "Sequence", "Markers", "Graphics", "View", "Window", "Help",
];

#[test]
fn edit_language_switches_menus_panels_and_dialogs_and_is_remembered() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path();
    let mut harness = launch(data, korean);
    assert_eq!(katarina_i18n::current(), Language::Ko);
    assert_eq!(menu_titles(&harness), KOREAN_MENUS);

    // 편집 ▸ 언어 ▸ English: 다음 프레임부터 메뉴, 패널 탭, 상단 바, 설정 창이 영어다.
    menu(&mut harness, &["편집", "언어", "English"]);
    assert_eq!(katarina_i18n::current(), Language::En);
    assert_eq!(saved_language(data), "en");
    assert_eq!(menu_titles(&harness), ENGLISH_MENUS);
    harness.get_by_role_and_label(Role::Tab, "Edit");
    harness.get_by_label("Quick Export");
    assert!(harness.query_by_label("빠른 내보내기").is_none());
    common::check_names(&harness);
    // 지금 언어에 ✓가 붙고, 언어 이름은 그 언어로 쓴다.
    menu(&mut harness, &["Edit", "Language"]);
    harness.get_by_label("✓ English");
    harness.get_by_label("한국어");
    let shots = std::env::var_os("KATARINA_UI_SCREENSHOTS").map(|_| {
        let shots = Path::new(env!("CARGO_TARGET_TMPDIR")).join("language-screenshots");
        let _ = std::fs::remove_dir_all(&shots);
        std::fs::create_dir_all(&shots).unwrap();
        shots
    });
    if let Some(shots) = &shots {
        let image = harness.render().expect("render");
        image.save(shots.join("1-edit-screen-en.png")).expect("save screenshot");
    }
    harness.key_press(Key::Escape);
    steps(&mut harness, 3);

    // 설정 창의 쪽, 항목, 단추도 영어다.
    harness.key_press_modifiers(Modifiers::COMMAND, Key::Comma);
    steps(&mut harness, 3);
    harness.get_by_role_and_label(Role::ListItem, "General");
    harness.get_by_role_and_label(Role::ListItem, "Auto Save");
    harness.get_by_role_and_label(Role::ComboBox, "Interface Language");
    harness.get_by_label("Show Tool Tips");
    harness.get_by_role_and_label(Role::Button, "OK");
    assert!(harness.query_by_label("인터페이스 언어").is_none());
    common::check_names(&harness);
    if let Some(shots) = &shots {
        let image = harness.render().expect("render");
        image.save(shots.join("2-preferences-en.png")).expect("save screenshot");
    }
    harness.get_by_role_and_label(Role::Button, "Cancel").click();
    steps(&mut harness, 3);
    drop(harness);

    // 다시 켜도 영어다(운영체제가 한국어여도).
    katarina_i18n::set_current(Language::Ko);
    let mut harness = launch(data, korean);
    assert_eq!(katarina_i18n::current(), Language::En);
    assert_eq!(menu_titles(&harness), ENGLISH_MENUS);

    // 편집 ▸ Language ▸ 한국어로 돌아간다.
    menu(&mut harness, &["Edit", "Language", "한국어"]);
    assert_eq!(katarina_i18n::current(), Language::Ko);
    assert_eq!(saved_language(data), "ko");
    assert_eq!(menu_titles(&harness), KOREAN_MENUS);
    katarina_i18n::set_current(Language::Ko);
}

#[test]
fn interface_language_setting_changes_the_language_and_system_follows_the_os() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path();
    let mut harness = launch(data, korean);
    assert_eq!(katarina_i18n::current(), Language::Ko);

    // 설정 ▸ 일반 ▸ 인터페이스 언어 ▸ English, 확인.
    harness.key_press_modifiers(Modifiers::COMMAND, Key::Comma);
    steps(&mut harness, 3);
    harness.get_by_role_and_label(Role::ComboBox, "인터페이스 언어").click();
    steps(&mut harness, 2);
    harness.get_by_label("English").click();
    steps(&mut harness, 2);
    harness.get_by_role_and_label(Role::Button, "확인").click();
    steps(&mut harness, 3);
    assert_eq!(katarina_i18n::current(), Language::En);
    assert_eq!(saved_language(data), "en");
    assert_eq!(menu_titles(&harness), ENGLISH_MENUS);

    // 시스템 언어로 돌리면 운영체제의 첫 언어(여기서는 한국어)를 따른다.
    harness.key_press_modifiers(Modifiers::COMMAND, Key::Comma);
    steps(&mut harness, 3);
    harness
        .get_by_role_and_label(Role::ComboBox, "Interface Language")
        .click();
    steps(&mut harness, 2);
    harness.get_by_label("System Language").click();
    steps(&mut harness, 2);
    harness.get_by_role_and_label(Role::Button, "OK").click();
    steps(&mut harness, 3);
    assert_eq!(katarina_i18n::current(), Language::Ko);
    assert_eq!(saved_language(data), "system");
    assert_eq!(menu_titles(&harness), KOREAN_MENUS);
    drop(harness);

    // 설정이 시스템 언어(기본값)면 운영체제가 영어일 때 영어로 켜진다.
    let other = tempfile::tempdir().unwrap();
    let harness = launch(other.path(), english);
    assert_eq!(katarina_i18n::current(), Language::En);
    assert_eq!(menu_titles(&harness), ENGLISH_MENUS);
    drop(harness);
    let harness = launch(other.path(), korean);
    assert_eq!(katarina_i18n::current(), Language::Ko);
    assert_eq!(menu_titles(&harness), KOREAN_MENUS);
    katarina_i18n::set_current(Language::Ko);
}

/// 영어로 바꾸면 메뉴 막대 전체(macOS 메뉴 막대도 같은 이름을 쓴다)와 키보드 단축키 창의 이름에 한글이 없다(언어 이름
/// "한국어"만 그 언어로 쓴다).
#[test]
fn every_menu_label_has_english() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let hangul = |s: &str| s.chars().any(|c| ('\u{ac00}'..='\u{d7a3}').contains(&c));
    katarina_i18n::set_current(Language::En);
    let korean: Vec<String> = katarina_app::menu::MENUS
        .iter()
        .map(|m| katarina_i18n::t_dyn(m.title).to_string())
        .chain(
            katarina_app::menu::shortcut_groups()
                .into_iter()
                .flat_map(|(group, commands)| {
                    std::iter::once(group.to_string()).chain(commands.into_iter().map(|(_, name)| name))
                }),
        )
        .filter(|s| hangul(s) && !s.ends_with(Language::Ko.name()))
        .collect();
    katarina_i18n::set_current(Language::Ko);
    assert!(korean.is_empty(), "{korean:#?}");
}
