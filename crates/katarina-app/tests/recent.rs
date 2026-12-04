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
