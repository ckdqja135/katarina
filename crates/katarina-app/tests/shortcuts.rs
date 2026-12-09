//! 키보드 단축키: 편집 ▸ 키보드 단축키에서 바꾼 키가 바로 쓰이고, 설정 파일에 남아 다음 실행에도 그대로다.

mod common;

use std::path::Path;

use eframe::egui::{Key, Modifiers, Role};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use katarina_app::{KatarinaApp, Services};

fn app(data: &Path) -> Harness<'static, KatarinaApp> {
    let services = Services {
        preferences: Some(data.join("preferences.json")),
        ..common::services()
    };
    let mut harness = common::harness(services);
    steps(&mut harness, 4);
    harness
}

fn steps(harness: &mut Harness<'static, KatarinaApp>, n: usize) {
    for _ in 0..n {
        harness.step();
    }
}

/// 단추를 누른다. 같은 이름이 여럿이면(뒤의 다른 패널에도 "확인"이 있다) 맨 위 창의 것, 곧 마지막 것이다.
fn click(harness: &mut Harness<'static, KatarinaApp>, label: &str) {
    harness
        .get_all_by_role_and_label(Role::Button, label)
        .last()
        .unwrap_or_else(|| panic!("no button {label:?}"))
        .click();
    steps(harness, 3);
}

fn press(harness: &mut Harness<'static, KatarinaApp>, modifiers: Modifiers, key: Key) {
    harness.key_press_modifiers(modifiers, key);
    steps(harness, 3);
}

fn bins(harness: &Harness<'static, KatarinaApp>) -> usize {
    harness.state().project().bins().len()
}

#[test]
fn a_changed_shortcut_runs_its_command_and_is_remembered() {
    let data = tempfile::tempdir().unwrap();
    let mut harness = app(data.path());
    let cmd_shift = Modifiers::COMMAND | Modifiers::SHIFT;

    // ⌥⌘K로 창을 열고 "빈"을 찾는다.
    press(&mut harness, Modifiers::COMMAND | Modifiers::ALT, Key::K);
    harness
        .get_by_role_and_label(Role::TextInput, "명령이나 단축키 찾기")
        .click();
    steps(&mut harness, 2);
    harness
        .get_by_role_and_label(Role::TextInput, "명령이나 단축키 찾기")
        .type_text("빈");
    steps(&mut harness, 3);
    common::check_names(&harness);

    // 새로 만들기 ▸ 빈의 ⌘B를 눌러 ⌘⇧B로 바꾼다.
    let bin = "새로 만들기 ▸ 빈";
    click(&mut harness, &format!("{bin} 단축키 1"));
    press(&mut harness, cmd_shift, Key::B);
    // 하나 더: 저장이 쓰던 ⌘S를 가져오면 저장에서 빠지고 알린다.
    click(&mut harness, &format!("{bin} 단축키 더하기"));
    press(&mut harness, Modifiers::COMMAND, Key::S);
    assert!(
        harness.query_by_label_contains("'저장'에서").is_some(),
        "no notice that ⌘S left Save"
    );
    // ⌘S는 다시 뺀다. 더하다가 Esc를 누르면 창은 열린 채 그대로다.
    click(&mut harness, &format!("{bin} 단축키 2 빼기"));
    click(&mut harness, &format!("{bin} 단축키 더하기"));
    press(&mut harness, Modifiers::NONE, Key::Escape);
    assert!(harness.query_by_label(&format!("{bin} 단축키 2")).is_none());
    assert!(
        harness.query_by_label("명령이나 단축키 찾기").is_some(),
        "Esc closed the window"
    );
    click(&mut harness, "확인");
    assert!(harness.query_by_label("명령이나 단축키 찾기").is_none());

    // ⌘B는 이제 아무것도 하지 않고, ⌘⇧B가 빈을 만든다.
    press(&mut harness, Modifiers::COMMAND, Key::B);
    assert_eq!(bins(&harness), 0);
    press(&mut harness, cmd_shift, Key::B);
    assert_eq!(bins(&harness), 1);
    press(&mut harness, Modifiers::NONE, Key::Escape);

    // 다음 실행에도 그대로다.
    drop(harness);
    let saved = std::fs::read_to_string(data.path().join("preferences.json")).unwrap();
    // 저장에서 뺀 ⌘S는 돌아가지 않는다(저장은 키가 없다).
    assert!(saved.contains("Cmd+Shift+B") && saved.contains("\"Save\""), "{saved}");
    let mut harness = app(data.path());
    press(&mut harness, Modifiers::COMMAND, Key::B);
    assert_eq!(bins(&harness), 0);
    press(&mut harness, cmd_shift, Key::B);
    assert_eq!(bins(&harness), 1);
    press(&mut harness, Modifiers::NONE, Key::Escape);

    // 모두 기본값으로 되돌리면 ⌘B가 다시 빈을 만든다.
    press(&mut harness, Modifiers::COMMAND | Modifiers::ALT, Key::K);
    click(&mut harness, "모두 기본값으로");
    click(&mut harness, "확인");
    press(&mut harness, Modifiers::COMMAND, Key::B);
    assert_eq!(bins(&harness), 2);
}
