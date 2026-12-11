//! 자동 저장과 충돌 복구를 실제 앱으로: 끝난 세션이 남긴 복구 사본은 시작하자마자 묻고(복구·버리기·나중에),
//! 복구한 프로젝트는 저장하지 않은 것으로 열리며, 저장하면 이 세션의 복구 사본이 지워진다. 설정 ▸ 자동
//! 저장에서 고친 값은 확인을 눌러야 설정 파일에 남는다.

mod common;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use eframe::egui::{Key, Modifiers, Role};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use katarina_app::{KatarinaApp, Services};
use katarina_core::{EditCommand, FrameRate, Project};

/// 앱 데이터 폴더(설정 파일과 복구 사본)가 임시 폴더인 앱. 저장 대화상자는 `save_to`를 고른다.
fn app(data: &Path, save_to: Option<PathBuf>) -> Harness<'static, KatarinaApp> {
    let services = Services {
        preferences: Some(data.join("preferences.json")),
        pick_save_project: Box::new(move |_: &str| save_to.clone()),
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

fn wait(harness: &mut Harness<'static, KatarinaApp>, what: &str, mut done: impl FnMut(&KatarinaApp) -> bool) {
    let started = Instant::now();
    while !done(harness.state()) {
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "timed out waiting for {what}"
        );
        harness.step();
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// 시퀀스가 `n`개인 프로젝트.
fn project(n: usize) -> Project {
    let mut project = Project::new();
    for _ in 0..n {
        project
            .apply(EditCommand::NewSequence {
                name: String::new(),
                width: 1280,
                height: 720,
                frame_rate: FrameRate::new(30, 1).unwrap(),
                sample_rate: 48_000,
            })
            .unwrap();
    }
    project
}

/// 앱이 죽은 세션처럼 복구 사본을 남긴다(잠금 파일 없이). 세션 폴더를 돌려준다.
fn dead_session(data: &Path, id: &str, project: &Project, meta: serde_json::Value) -> PathBuf {
    let dir = data.join("Recovery").join(id);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("snapshot.katarina"), project.to_json()).unwrap();
    std::fs::write(dir.join("session.json"), meta.to_string()).unwrap();
    dir
}

/// 메뉴 단추를 차례로 누른다(이름 뒤에 단축키가 붙을 수 있다).
fn menu(harness: &mut Harness<'static, KatarinaApp>, path: &[&str]) {
    for name in path {
        let with_shortcut = format!("{name} ");
        harness
            .get_all_by_role(Role::Button)
            .find(|node| {
                node.accesskit_node()
                    .label()
                    .is_some_and(|label| label == *name || label.starts_with(&with_shortcut))
            })
            .unwrap_or_else(|| panic!("no menu item {name:?}"))
            .click();
        // 새로 뜬 창은 첫 프레임에 크기만 재고 보이지 않는다.
        steps(harness, 3);
    }
}

fn has_label(harness: &Harness<'static, KatarinaApp>, label: &str) -> bool {
    harness.query_by_label(label).is_some()
}

/// 상태 표시줄의 알림에 이 말이 있는지.
fn says(harness: &Harness<'static, KatarinaApp>, part: &str) -> bool {
    harness.state().message().is_some_and(|m| m.text.contains(part))
}

/// 이 세션의 복구 사본 폴더(끝난 세션들 말고, 하나뿐인 다른 폴더).
fn own_session(data: &Path, others: &[&Path]) -> PathBuf {
    let dirs: Vec<PathBuf> = std::fs::read_dir(data.join("Recovery"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| !others.contains(&p.as_path()))
        .collect();
    assert_eq!(dirs.len(), 1, "{dirs:?}");
    dirs[0].clone()
}

#[test]
fn a_crashed_session_is_offered_at_launch_and_recovered_as_an_unsaved_project() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("설정");
    let saved_as = dir.path().join("여행.katarina");
    let recovered = project(2);
    let old = dead_session(
        &data,
        "1790775907-111",
        &recovered,
        serde_json::json!({
            "pid": 111,
            "saved_unix": 1_790_775_907,
            "project_name": "여행",
            "project_path": saved_as,
        }),
    );

    let mut harness = app(&data, Some(saved_as.clone()));
    // 시작하자마자 묻는다(FilmCraft의 문구).
    assert!(has_label(&harness, "저장 안 된 변경 사항 복구"));
    assert!(has_label(
        &harness,
        "“여행”의 변경 사항을 저장하지 않은 채 Katarina가 비정상 종료되었습니다."
    ));
    let question = harness
        .get_all_by_role(Role::Label)
        .filter_map(|n| n.accesskit_node().value())
        .find(|l| l.ends_with("의 저장 안 된 변경 사항을 복구할까요?"))
        .expect("the question names the time of the copy");
    assert!(question.starts_with("2026-09-"), "{question}");
    assert!(has_label(&harness, &saved_as.display().to_string()));
    common::check_names(&harness);
    // 열려 있는 동안 단축키는 아래 화면에 닿지 않는다.
    harness.key_press_modifiers(Modifiers::COMMAND, Key::S);
    steps(&mut harness, 2);
    assert!(!saved_as.exists());

    harness.get_by_role_and_label(Role::Button, "복구").click();
    steps(&mut harness, 2);
    assert!(!has_label(&harness, "저장 안 된 변경 사항 복구"), "the dialog closes");
    let app = harness.state();
    assert_eq!(app.project_path(), Some(saved_as.as_path()));
    assert_eq!(app.project().to_json(), recovered.to_json());
    assert!(app.project().is_dirty(), "recovered changes are unsaved");
    assert_eq!(app.title(), "여행 - 편집됨");
    assert!(
        !old.exists(),
        "the old copy is gone once ours holds the recovered state"
    );
    // 지금 이 세션의 복구 사본이 복구한 상태를 담고 있다(지금 꺼져도 잃지 않는다).
    let own = own_session(&data, &[]);
    assert_eq!(
        std::fs::read_to_string(own.join("snapshot.katarina")).unwrap(),
        recovered.to_json()
    );
    // 파일 ▸ 저장 안 된 변경 사항 복구…는 남은 것이 없으니 쓸 수 없다.
    menu(&mut harness, &["파일"]);
    assert!(
        harness
            .get_by_role_and_label(Role::Button, "저장 안 된 변경 사항 복구…")
            .accesskit_node()
            .is_disabled()
    );
    harness.key_press(Key::Escape);
    steps(&mut harness, 2);

    // 저장하면 복구 사본을 지운다.
    harness.key_press_modifiers(Modifiers::COMMAND, Key::S);
    steps(&mut harness, 2);
    assert!(saved_as.is_file());
    assert!(!harness.state().project().is_dirty());
    wait(&mut harness, "the journal to be cleared", |_| {
        !own.join("snapshot.katarina").exists()
    });
    assert!(own.join("lock").exists(), "the running session keeps its lock");
}

#[test]
fn copies_can_be_discarded_or_left_for_later_and_reopened_from_the_file_menu() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().to_path_buf();
    let newer = dead_session(
        &data,
        "200-2",
        &project(1),
        serde_json::json!({"saved_unix": 1_790_000_200, "project_name": "새것", "clean_exit": true}),
    );
    let older = dead_session(
        &data,
        "100-1",
        &project(1),
        serde_json::json!({"saved_unix": 1_790_000_100, "project_name": "옛것"}),
    );
    // 사본이 없는 끝난 세션은 묻지 않고 지운다.
    let empty = data.join("Recovery").join("50-5");
    std::fs::create_dir_all(&empty).unwrap();

    let mut harness = app(&data, None);
    assert!(!empty.exists());
    // 새것부터, 정상 종료한 세션은 "닫혔습니다".
    assert!(has_label(&harness, "세션 2개에 저장 안 된 변경 사항이 있습니다:"));
    assert!(has_label(
        &harness,
        "“새것”의 변경 사항을 저장하지 않은 채 Katarina가 닫혔습니다."
    ));
    assert!(has_label(&harness, "프로젝트가 아직 저장되지 않았습니다."));
    common::check_names(&harness);
    // 다른 세션을 고르면 그 세션을 말한다.
    let older_item = harness
        .get_all_by_role(Role::RadioButton)
        .find(|n| n.accesskit_node().label().is_some_and(|l| l.starts_with("옛것 — ")))
        .expect("each session is listed");
    older_item.click();
    steps(&mut harness, 2);
    assert!(has_label(
        &harness,
        "“옛것”의 변경 사항을 저장하지 않은 채 Katarina가 비정상 종료되었습니다."
    ));
    harness.get_by_role_and_label(Role::Button, "버리기").click();
    // 줄어든 대화상자가 가운데로 다시 자리 잡을 때까지.
    steps(&mut harness, 4);
    assert!(!older.exists() && newer.exists());
    // 하나 남으면 목록 없이 그 세션을 묻는다.
    assert!(!has_label(&harness, "세션 2개에 저장 안 된 변경 사항이 있습니다:"));
    assert!(has_label(
        &harness,
        "“새것”의 변경 사항을 저장하지 않은 채 Katarina가 닫혔습니다."
    ));

    // 나중에: 닫고 남겨 둔다. 파일 메뉴에서 다시 연다.
    harness.get_by_role_and_label(Role::Button, "나중에").click();
    steps(&mut harness, 2);
    assert!(!has_label(&harness, "저장 안 된 변경 사항 복구"));
    assert!(newer.exists());
    assert!(!harness.state().project().is_dirty(), "nothing was loaded");
    menu(&mut harness, &["파일", "저장 안 된 변경 사항 복구…"]);
    assert!(has_label(&harness, "저장 안 된 변경 사항 복구"));
    harness.get_by_role_and_label(Role::Button, "버리기").click();
    steps(&mut harness, 2);
    assert!(!newer.exists());
    assert!(
        !has_label(&harness, "저장 안 된 변경 사항 복구"),
        "nothing left to offer"
    );
    drop(harness);
    // 다음 실행에서도 묻지 않는다.
    let harness = app(&data, None);
    assert!(!has_label(&harness, "저장 안 된 변경 사항 복구"));
}

#[test]
fn the_auto_save_page_edits_a_draft_that_ok_keeps_and_cancel_drops() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().to_path_buf();
    let prefs = data.join("preferences.json");
    std::fs::write(&prefs, r#"{"recent_projects": ["/p/여행.katarina"]}"#).unwrap();
    let mut harness = app(&data, None);
    assert!(!has_label(&harness, "저장 안 된 변경 사항 복구"), "nothing to recover");

    // 편집 ▸ 설정 ▸ 자동 저장…(macOS가 아닌 운영체제의 창 안 메뉴).
    menu(&mut harness, &["편집", "설정", "자동 저장…"]);
    for label in [
        "프로젝트 자동 저장",
        "자동 저장 간격",
        "최대 프로젝트 버전 수",
        "자동 저장 시 현재 프로젝트도 저장",
        "저장 안 된 변경 사항의 복구본 유지",
        "최소 업데이트 간격",
        "변경 사항은 편집 직후 백그라운드에서 복사됩니다. Katarina가 비정상 종료되면 다음 실행 시 복구할 수 \
         있습니다.",
        "분",
        "초",
    ] {
        assert!(has_label(&harness, label), "{label}");
    }
    harness.get_by_role_and_label(Role::ListItem, "자동 저장");
    // 저장한 적 없는 프로젝트는 앱 데이터 폴더의 Auto-Save에 쓴다.
    let place = format!("자동 저장 위치: {}", data.join("Auto-Save").display());
    assert!(has_label(&harness, &place), "{place}");
    common::check_names(&harness);

    // 끄면 그 아래 항목은 쓸 수 없다.
    harness.get_by_label("프로젝트 자동 저장").click();
    steps(&mut harness, 2);
    assert!(harness.get_by_label("자동 저장 간격").accesskit_node().is_disabled());
    assert!(
        harness
            .get_by_label("자동 저장 시 현재 프로젝트도 저장")
            .accesskit_node()
            .is_disabled()
    );
    assert!(
        !harness
            .get_by_label("최소 업데이트 간격")
            .accesskit_node()
            .is_disabled()
    );
    harness.get_by_label("최소 업데이트 간격").set_value_accesskit(30.0);
    steps(&mut harness, 2);
    // 취소하면 남지 않는다.
    harness.get_by_role_and_label(Role::Button, "취소").click();
    steps(&mut harness, 2);
    assert!(!has_label(&harness, "프로젝트 자동 저장"));
    assert!(!std::fs::read_to_string(&prefs).unwrap().contains("auto_save"));

    // ⌘,(일반 쪽)로 다시 열어 자동 저장 쪽으로 가서 확인: 설정 파일에 남고, 최근 목록은 그대로다.
    preferences_page(&mut harness, "자동 저장");
    assert!(has_label(&harness, "프로젝트 자동 저장"));
    harness.get_by_label("프로젝트 자동 저장").click();
    harness
        .get_by_label("최대 프로젝트 버전 수")
        .set_value_accesskit(5000.0);
    harness.get_by_label("최소 업데이트 간격").set_value_accesskit(30.0);
    steps(&mut harness, 2);
    harness.get_by_role_and_label(Role::Button, "확인").click();
    steps(&mut harness, 2);
    assert!(!has_label(&harness, "프로젝트 자동 저장"));
    let saved: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&prefs).unwrap()).unwrap();
    assert_eq!(saved["recent_projects"][0], "/p/여행.katarina");
    assert_eq!(saved["auto_save"]["enabled"], false);
    assert_eq!(saved["auto_save"]["max_versions"], 1000, "kept in range");
    assert_eq!(saved["auto_save"]["recovery_interval_seconds"], 30);
    assert_eq!(saved["auto_save"]["interval_minutes"], 5);

    // 재설정…은 이 쪽을 기본값으로 되돌린다(확인해야 남는다).
    preferences_page(&mut harness, "자동 저장");
    harness.get_by_role_and_label(Role::Button, "재설정…").click();
    steps(&mut harness, 2);
    assert!(!harness.get_by_label("자동 저장 간격").accesskit_node().is_disabled());
    harness.get_by_role_and_label(Role::Button, "확인").click();
    steps(&mut harness, 2);
    let saved: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&prefs).unwrap()).unwrap();
    assert_eq!(saved["auto_save"]["enabled"], true);
    assert_eq!(saved["auto_save"]["max_versions"], 20);
    assert_eq!(saved["auto_save"]["recovery_interval_seconds"], 5);
    drop(harness);

    // 다시 띄워도 남아 있다.
    let mut harness = app(&data, None);
    preferences_page(&mut harness, "자동 저장");
    assert!(!harness.get_by_label("자동 저장 간격").accesskit_node().is_disabled());
}

/// ⌘,로 설정 창을 열고(일반 쪽) 왼쪽 목록에서 `page` 쪽으로 간다.
fn preferences_page(harness: &mut Harness<'static, KatarinaApp>, page: &str) {
    harness.key_press_modifiers(Modifiers::COMMAND, Key::Comma);
    steps(harness, 3);
    harness.get_by_role_and_label(Role::ListItem, page).click();
    steps(harness, 2);
}

#[test]
fn a_failed_recovery_keeps_the_original_and_unsaved_work_is_asked_about_first() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().to_path_buf();
    let recovered = project(2);
    let old = dead_session(
        &data,
        "100-1",
        &recovered,
        serde_json::json!({"saved_unix": 1_790_000_100, "project_name": "옛것"}),
    );
    let mut harness = app(&data, None);
    // 이 세션의 복구 사본을 쓸 수 없으면(파일 자리에 폴더) 원래 사본을 지우지 않는다.
    let own = own_session(&data, &[&old]);
    let blocked = own.join("snapshot.katarina");
    std::fs::create_dir(&blocked).unwrap();
    harness.get_by_role_and_label(Role::Button, "복구").click();
    steps(&mut harness, 2);
    assert!(says(&harness, "원래 복구 사본은 남겨 두었습니다"));
    assert_eq!(
        std::fs::read_to_string(old.join("snapshot.katarina")).unwrap(),
        recovered.to_json()
    );
    assert_eq!(harness.state().project().to_json(), recovered.to_json());
    assert!(
        harness.state().project().is_dirty(),
        "the recovered project stays open, unsaved"
    );
    assert!(
        has_label(&harness, "저장 안 된 변경 사항 복구"),
        "the copy is still offered"
    );

    // 다시 복구: 지금 프로젝트에 저장하지 않은 변경이 있으니 먼저 묻는다. 취소하면 아무것도 바뀌지 않는다.
    std::fs::remove_dir(&blocked).unwrap();
    harness.get_by_role_and_label(Role::Button, "복구").click();
    steps(&mut harness, 3);
    assert!(has_label(&harness, "변경 내용을 저장할까요?"));
    assert!(!has_label(&harness, "저장 안 된 변경 사항 복구"));
    harness.get_by_role_and_label(Role::Button, "취소").click();
    steps(&mut harness, 2);
    assert!(old.join("snapshot.katarina").is_file());

    // 저장 안 함: 복구하고, 이 세션의 복구 사본이 그 상태를 담은 뒤에야 원래 사본을 지운다.
    menu(&mut harness, &["파일", "저장 안 된 변경 사항 복구…"]);
    harness.get_by_role_and_label(Role::Button, "복구").click();
    steps(&mut harness, 3);
    harness.get_by_role_and_label(Role::Button, "저장 안 함").click();
    steps(&mut harness, 2);
    assert!(!old.exists());
    assert!(!has_label(&harness, "저장 안 된 변경 사항 복구"));
    assert!(says(&harness, "“옛것” 저장 안 된 변경 사항을 복구했습니다."));
    assert_eq!(std::fs::read_to_string(&blocked).unwrap(), recovered.to_json());
}

#[test]
fn the_user_is_told_when_auto_save_cannot_start() {
    let dir = tempfile::tempdir().unwrap();
    // 앱 데이터 폴더 자리에 파일이 있어 복구 사본 폴더를 만들 수 없다.
    let data = dir.path().join("데이터");
    std::fs::write(&data, b"not a folder").unwrap();
    let harness = app(&data, None);
    assert!(says(&harness, "자동 저장과 충돌 복구를 쓸 수 없습니다"));
}
