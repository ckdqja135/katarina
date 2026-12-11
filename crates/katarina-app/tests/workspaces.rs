//! 창 ▸ 작업 영역(FilmCraft와 같다): 바꾼 배치를 새 작업 영역으로 저장하면 메뉴에 이름 순으로 보이고, 다음에 켤 때도
//! 그 작업 영역과 배치로 열린다. 기본 작업 영역은 바꾼 것을 저장할 수 있고(원래대로 복원으로 지운다), 사용자 작업
//! 영역은 이름을 바꾸고 지울 수 있다.

mod common;

use std::path::{Path, PathBuf};

use eframe::egui::{Key, Modifiers, Role};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use katarina_app::dock::{Panel, Workspace, WorkspaceId};
use katarina_app::{KatarinaApp, Services};

fn launch(settings: &Path) -> Harness<'static, KatarinaApp> {
    let services = Services {
        preferences: Some(settings.join("preferences.json")),
        ..common::services()
    };
    let mut harness = common::harness(services);
    harness.step();
    harness
}

fn steps(h: &mut Harness<'static, KatarinaApp>, n: usize) {
    for _ in 0..n {
        h.step();
    }
}

/// 창 안 메뉴 막대의 항목을 차례로 누른다(이름 뒤에 단축키가 붙을 수 있다, ✓가 앞에 붙을 수 있다).
fn menu(h: &mut Harness<'static, KatarinaApp>, path: &[&str]) {
    for (i, name) in path.iter().enumerate() {
        let with_shortcut = format!("{name} ");
        let checked = format!("✓ {name}");
        {
            let mut found = h.get_all_by_role(Role::Button).filter(|node| {
                node.accesskit_node()
                    .label()
                    .is_some_and(|l| l == *name || l.starts_with(&with_shortcut) || l.starts_with(&checked))
            });
            // 마지막 항목은 같은 이름이 메뉴 막대에도 있으면(편집) 마지막에 그린 열린 메뉴의 것이다.
            let node = if i + 1 == path.len() {
                found.next_back()
            } else {
                found.next()
            };
            node.unwrap_or_else(|| panic!("no menu item {name:?}")).click();
        }
        steps(h, 2);
    }
    steps(h, 2);
}

fn click(h: &mut Harness<'static, KatarinaApp>, label: &str) {
    h.get_by_role_and_label(Role::Button, label).click();
    steps(h, 2);
}

/// 이름 칸을 비우고 `name`을 쓴다.
fn type_name(h: &mut Harness<'static, KatarinaApp>, name: &str) {
    h.get_by_role_and_label(Role::TextInput, "작업 영역 이름").focus();
    steps(h, 1);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    steps(h, 1);
    h.get_by_role_and_label(Role::TextInput, "작업 영역 이름")
        .type_text(name);
    steps(h, 1);
}

fn screenshot(h: &mut Harness<'static, KatarinaApp>, name: &str) {
    if std::env::var_os("KATARINA_UI_SCREENSHOTS").is_some() {
        let shots = Path::new(env!("CARGO_TARGET_TMPDIR")).join("ui-screenshots");
        std::fs::create_dir_all(&shots).unwrap();
        h.render()
            .unwrap()
            .save(shots.join(format!("workspaces-{name}.png")))
            .unwrap();
    }
}

fn has(h: &Harness<'static, KatarinaApp>, panel: Panel) -> bool {
    h.state().panels().contains(&panel)
}

fn user(name: &str) -> WorkspaceId {
    WorkspaceId::User(name.into())
}

#[test]
fn a_new_workspace_keeps_its_layout_and_opens_again_at_the_next_launch() {
    let dir = tempfile::tempdir().unwrap();
    let settings: PathBuf = dir.path().join("설정");
    let mut h = launch(&settings);
    assert!(!has(&h, Panel::AudioTrackMixer));
    menu(&mut h, &["창", "오디오 트랙 믹서"]);
    assert!(has(&h, Panel::AudioTrackMixer));

    // 새 작업 영역으로 저장…: 이름은 "제목 없는 작업 영역"으로 시작한다. 같은 이름은 쓸 수 없다.
    menu(&mut h, &["창", "작업 영역", "새 작업 영역으로 저장…"]);
    let field = h.get_by_role_and_label(Role::TextInput, "작업 영역 이름");
    assert_eq!(field.value().as_deref(), Some("제목 없는 작업 영역"));
    type_name(&mut h, "편집");
    click(&mut h, "확인");
    assert_eq!(h.state().message().unwrap().text, "‘편집’ 작업 영역이 이미 있습니다.");
    type_name(&mut h, "내 편집");
    click(&mut h, "확인");
    assert_eq!(h.state().workspace(), user("내 편집"));

    // 편집은 저장한 배치(바꾼 적 없으니 기본)로 돌아가 있고, 메뉴로 다시 오면 바꾼 배치다.
    menu(&mut h, &["창", "작업 영역", "편집"]);
    assert_eq!(h.state().workspace(), WorkspaceId::BuiltIn(Workspace::Editing));
    assert!(!has(&h, Panel::AudioTrackMixer));
    menu(&mut h, &["창", "작업 영역", "내 편집"]);
    assert_eq!(h.state().workspace(), user("내 편집"));
    assert!(has(&h, Panel::AudioTrackMixer));
    drop(h);

    // 다시 켜면 지난번 작업 영역과 그 배치로 열린다.
    let mut h = launch(&settings);
    assert_eq!(h.state().workspace(), user("내 편집"));
    assert!(has(&h, Panel::AudioTrackMixer));

    // 작업 영역 편집…: 사용자 작업 영역은 이름을 바꾸고 지운다. 지금 작업 영역을 지우면 편집으로 간다.
    menu(&mut h, &["창", "작업 영역", "작업 영역 편집…"]);
    h.get_by_label("내 편집").click();
    steps(&mut h, 2);
    screenshot(&mut h, "edit");
    type_name(&mut h, "소리 편집");
    click(&mut h, "이름 바꾸기");
    assert_eq!(h.state().workspace(), user("소리 편집"));
    click(&mut h, "삭제");
    click(&mut h, "닫기");
    assert_eq!(h.state().workspace(), WorkspaceId::BuiltIn(Workspace::Editing));
    assert!(!has(&h, Panel::AudioTrackMixer));
    let file: serde_json::Value =
        serde_json::from_slice(&std::fs::read(settings.join("workspaces.json")).unwrap()).unwrap();
    assert_eq!(file["saved"], serde_json::json!([]));
    common::check_names(&h);
}

#[test]
fn a_built_in_workspace_keeps_saved_changes_until_restored() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = launch(&dir.path().join("설정"));
    menu(&mut h, &["창", "오디오 트랙 믹서"]);
    menu(&mut h, &["창", "작업 영역", "이 작업 영역에 변경 사항 저장"]);
    assert_eq!(
        h.state().message().unwrap().text,
        "작업 영역 ‘편집’에 변경 사항을 저장했습니다."
    );
    // 저장된 레이아웃으로 재설정은 저장한 배치로 되돌린다.
    menu(&mut h, &["창", "효과 컨트롤"]);
    menu(&mut h, &["창", "작업 영역", "저장된 레이아웃으로 재설정"]);
    assert!(has(&h, Panel::AudioTrackMixer));

    // 기본 작업 영역은 지울 수 없다: 원래대로 복원은 저장한 변경을 지운다.
    menu(&mut h, &["창", "작업 영역", "작업 영역 편집…"]);
    h.get_by_label("색상").click();
    steps(&mut h, 2);
    assert!(
        h.get_by_role_and_label(Role::Button, "삭제")
            .accesskit_node()
            .is_disabled()
    );
    h.get_all_by_label("편집").last().unwrap().click();
    steps(&mut h, 2);
    click(&mut h, "원래대로 복원");
    click(&mut h, "닫기");
    assert!(!has(&h, Panel::AudioTrackMixer));
}
