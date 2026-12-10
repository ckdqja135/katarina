//! 최근 프로젝트: 저장하거나 열면 설정 파일에 남고, 가져오기(홈) 화면과 파일 ▸ 최근 항목 열기에서
//! 다시 연다. 앱을 다시 띄워도 남아 있다.

mod common;

use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use eframe::egui::{Key, Modifiers, Role};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use katarina_app::{KatarinaApp, Mode, Services};
use katarina_testkit::{self as kit, ClipSpec};

fn app(prefs: PathBuf, project: PathBuf, imports: Vec<PathBuf>) -> Harness<'static, KatarinaApp> {
    let imports: Rc<RefCell<VecDeque<PathBuf>>> = Rc::new(RefCell::new(VecDeque::from(imports)));
    let services = Services {
        pick_import: Box::new(move || imports.borrow_mut().pop_front()),
        pick_save_project: Box::new(move |_: &str| Some(project.clone())),
        preferences: Some(prefs),
        ..common::services()
    };
    let mut harness = common::harness(services);
    harness.step();
    harness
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
        steps(harness, 2);
    }
}

fn steps(harness: &mut Harness<'static, KatarinaApp>, n: usize) {
    for _ in 0..n {
        harness.step();
    }
}

#[test]
fn saved_projects_come_back_from_the_recent_list() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("원본.mp4");
    kit::make_clip(&kit::tools(), &source, &ClipSpec::standard());
    let prefs = dir.path().join("설정").join("preferences.json");
    let project = dir.path().join("여행.katarina");

    // 가져와서 저장하면 최근 목록과 설정 파일에 남는다.
    let mut harness = app(prefs.clone(), project.clone(), vec![source]);
    assert!(harness.state().recent_projects().is_empty());
    harness.key_press_modifiers(Modifiers::COMMAND, Key::I);
    let started = Instant::now();
    while harness.state().project().duration() != 360 {
        harness.step();
        assert!(started.elapsed() < Duration::from_secs(20), "the clip did not load");
        std::thread::sleep(Duration::from_millis(5));
    }
    harness.key_press_modifiers(Modifiers::COMMAND, Key::S);
    steps(&mut harness, 2);
    assert_eq!(harness.state().recent_projects(), std::slice::from_ref(&project));
    assert!(std::fs::read_to_string(&prefs).unwrap().contains("여행.katarina"));
    drop(harness);

    // 다시 띄우면 홈(가져오기) 화면에 최근 항목으로 보이고, 누르면 연다.
    let mut harness = app(prefs.clone(), project.clone(), Vec::new());
    assert_eq!(harness.state().recent_projects(), std::slice::from_ref(&project));
    harness.get_by_role_and_label(Role::Button, "홈").click();
    steps(&mut harness, 2);
    assert_eq!(harness.state().mode(), Mode::Import);
    harness.get_by_role_and_label(Role::Link, "여행.katarina").click();
    steps(&mut harness, 2);
    assert_eq!(harness.state().project_path(), Some(project.as_path()));
    assert_eq!(harness.state().project().duration(), 360);
    assert_eq!(harness.state().mode(), Mode::Edit);

    // 파일 ▸ 최근 항목 열기에도 있고, 목록을 지울 수 있다.
    menu(&mut harness, &["파일", "최근 항목 열기"]);
    harness.get_by_role_and_label(Role::Button, "여행.katarina");
    menu(&mut harness, &["최근 파일 목록 지우기"]);
    assert!(harness.state().recent_projects().is_empty());
    assert!(!std::fs::read_to_string(&prefs).unwrap().contains("여행.katarina"));
    common::check_names(&harness);
}

#[test]
fn a_copy_is_saved_beside_the_project_and_revert_goes_back_to_the_saved_file() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("원본.mp4");
    kit::make_clip(&kit::tools(), &source, &ClipSpec::standard());
    let folder = dir.path().to_path_buf();
    let imports = RefCell::new(VecDeque::from([source]));
    let services = Services {
        pick_import: Box::new(move || imports.borrow_mut().pop_front()),
        pick_save_project: Box::new(move |name: &str| Some(folder.join(name))),
        ..common::services()
    };
    let mut harness = common::harness(services);
    harness.step();
    harness.key_press_modifiers(Modifiers::COMMAND, Key::I);
    let started = Instant::now();
    while harness.state().project().duration() != 360 {
        harness.step();
        assert!(started.elapsed() < Duration::from_secs(20), "the clip did not load");
        std::thread::sleep(Duration::from_millis(5));
    }
    harness.key_press_modifiers(Modifiers::COMMAND, Key::S);
    steps(&mut harness, 2);
    let saved = dir.path().join("제목 없음.katarina");
    assert_eq!(harness.state().project_path(), Some(saved.as_path()));

    // 파일 ▸ 새로 만들기 ▸ 클립으로 시퀀스 만들기: 원본 이름의 시퀀스가 생겨 열린다.
    menu(&mut harness, &["파일", "새로 만들기", "클립으로 시퀀스 만들기"]);
    assert_eq!(harness.state().project().sequences().count(), 2);
    assert_eq!(harness.state().project().sequence().unwrap().name, "원본.mp4");

    // 사본 저장…: 옆에 사본을 쓰고, 열린 파일과 저장 안 된 상태는 그대로다.
    menu(&mut harness, &["파일", "사본 저장…"]);
    assert!(dir.path().join("제목 없음 사본.katarina").exists());
    assert_eq!(harness.state().project_path(), Some(saved.as_path()));
    assert!(harness.state().project().is_dirty());

    // 되돌리기: 묻고 나서 저장한 파일로 돌아간다.
    menu(&mut harness, &["파일", "되돌리기"]);
    steps(&mut harness, 2);
    common::check_names(&harness);
    harness.get_by_role_and_label(Role::Button, "예").click();
    steps(&mut harness, 3);
    assert_eq!(harness.state().project().sequences().count(), 1);
    assert!(!harness.state().project().is_dirty());

    // 파일 ▸ 닫기(⌘W): 보는 시퀀스의 탭을 닫는다.
    harness.key_press_modifiers(Modifiers::COMMAND, Key::W);
    steps(&mut harness, 2);
    assert!(harness.state().project().sequence().is_none());
    // 프로젝트는 하나만 열리므로 다른 프로젝트 모두 닫기는 늘 꺼져 있다.
    menu(&mut harness, &["파일"]);
    assert!(
        harness
            .get_by_label("다른 프로젝트 모두 닫기")
            .accesskit_node()
            .is_disabled()
    );
    harness.key_press(Key::Escape);
    steps(&mut harness, 2);

    // 프로젝트 닫기(⇧⌘W): 바뀐 것이 있으면 묻는다. 취소하면 그대로, 저장 안 함이면 빈 프로젝트.
    harness.key_press_modifiers(Modifiers::COMMAND, Key::B);
    steps(&mut harness, 2);
    assert!(harness.state().project().is_dirty());
    harness.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::W);
    steps(&mut harness, 2);
    harness.get_by_role_and_label(Role::Button, "취소").click();
    steps(&mut harness, 2);
    assert_eq!(harness.state().project_path(), Some(saved.as_path()));
    harness.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::W);
    steps(&mut harness, 2);
    harness.get_by_role_and_label(Role::Button, "저장 안 함").click();
    steps(&mut harness, 2);
    assert_eq!(harness.state().project_path(), None);
    assert!(harness.state().project().assets().is_empty());
    assert!(!harness.state().project().is_dirty());
}

#[test]
fn help_shows_the_system_report_and_writes_the_session_log_beside_the_settings() {
    let dir = tempfile::tempdir().unwrap();
    let prefs = dir.path().join("설정").join("preferences.json");
    let opened: Rc<RefCell<Vec<PathBuf>>> = Rc::default();
    let seen = opened.clone();
    let services = Services {
        preferences: Some(prefs),
        open_path: Box::new(move |p: &std::path::Path| seen.borrow_mut().push(p.to_path_buf())),
        ..common::services()
    };
    let mut h = common::harness(services);
    steps(&mut h, 2);

    menu(&mut h, &["도움말", "시스템 호환성 보고서…"]);
    steps(&mut h, 2);
    let version = format!("Katarina {}", env!("CARGO_PKG_VERSION"));
    h.get_by_label(&version);
    assert!(h.query_by_label_contains("✔ FFmpeg").is_some());
    h.get_by_label("닫기").click();
    steps(&mut h, 2);
    assert!(h.query_by_label(&version).is_none());

    menu(&mut h, &["도움말", "로그 파일 표시…"]);
    let logs = dir.path().join("설정").join("Logs");
    assert_eq!(*opened.borrow(), vec![logs.clone()]);
    let log = std::fs::read_to_string(logs.join(format!("session-{}.log", std::process::id()))).unwrap();
    assert!(log.starts_with(&version) && log.contains("작업 내역:"), "{log}");
}
