//! 파일 ▸ 미디어 연결…과 오프라인으로 만들기…(FilmCraft와 같다): 원본 파일을 옮기면 프로젝트를 열 때 묻고, 하나를
//! 찾으면 같은 곳으로 옮긴 다른 파일도 함께 다시 연결한다(한 번의 편집). 폴더에서 검색해 연결하고, 오프라인으로
//! 만들거나 모두 오프라인으로 둘 수 있다. 오프라인으로 둔 항목은 다음에 열 때 묻지 않는다.

mod common;

use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use eframe::egui::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use katarina_app::{KatarinaApp, Services};
use katarina_core::{EditCommand, Project};
use katarina_media::probe::probe;
use katarina_testkit::{self as kit, ClipSpec};

type Queue = Rc<RefCell<VecDeque<PathBuf>>>;

struct App {
    harness: Harness<'static, KatarinaApp>,
    imports: Queue,
    folders: Queue,
    projects: Queue,
}

impl App {
    fn new() -> Self {
        let (imports, folders, projects): (Queue, Queue, Queue) = Default::default();
        let (i, f, p) = (imports.clone(), folders.clone(), projects.clone());
        let services = Services {
            pick_import: Box::new(move || i.borrow_mut().pop_front()),
            pick_export_folder: Box::new(move |_: &Path| f.borrow_mut().pop_front()),
            pick_open_project: Box::new(move || p.borrow_mut().pop_front()),
            ..common::services()
        };
        let mut harness = common::harness(services);
        harness.step();
        Self {
            harness,
            imports,
            folders,
            projects,
        }
    }

    fn app(&self) -> &KatarinaApp {
        self.harness.state()
    }

    fn steps(&mut self, n: usize) {
        for _ in 0..n {
            self.harness.step();
        }
    }

    /// 메뉴 단추를 차례로 누른다(이름 뒤에 단축키가 붙을 수 있다). 창은 첫 프레임에 크기만 재므로 두 프레임을 더 기다린다.
    fn menu(&mut self, path: &[&str]) {
        for name in path {
            let with_shortcut = format!("{name} ");
            self.harness
                .get_all_by_role(Role::Button)
                .find(|node| {
                    node.accesskit_node()
                        .label()
                        .is_some_and(|label| label == *name || label.starts_with(&with_shortcut))
                })
                .unwrap_or_else(|| panic!("no menu item {name:?}"))
                .click();
            self.steps(2);
        }
        self.steps(2);
    }

    fn click(&mut self, label: &str) {
        self.harness.get_by_role_and_label(Role::Button, label).click();
        self.steps(2);
    }

    fn open(&mut self, project: &Path) {
        self.projects.borrow_mut().push_back(project.to_path_buf());
        self.menu(&["파일", "프로젝트 열기…"]);
        self.steps(2);
    }

    fn until(&mut self, what: &str, done: impl Fn(&KatarinaApp) -> bool) {
        let started = Instant::now();
        while !done(self.app()) {
            self.harness.step();
            assert!(
                started.elapsed() < Duration::from_secs(30),
                "timed out waiting for {what}"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        self.steps(2);
    }

    fn path(&self, k: usize) -> PathBuf {
        self.app().project().assets()[k].info.path.clone()
    }
}

/// 두 파일(하나는 시퀀스에 놓인다)의 프로젝트 파일을 쓴다.
fn write_project(project: &Path, files: &[PathBuf]) {
    let tools = kit::tools();
    let mut p = Project::new();
    p.load_media(probe(&tools, &files[0]).unwrap());
    p.apply(EditCommand::Import(probe(&tools, &files[1]).unwrap())).unwrap();
    std::fs::write(project, p.to_json()).unwrap();
}

fn move_all(files: &[PathBuf], to: &Path) -> Vec<PathBuf> {
    std::fs::create_dir_all(to).unwrap();
    files
        .iter()
        .map(|f| {
            let moved = to.join(f.file_name().unwrap());
            std::fs::rename(f, &moved).unwrap();
            moved
        })
        .collect()
}

#[test]
fn moved_media_is_linked_again_together_searched_for_and_made_offline() {
    let dir = tempfile::tempdir().unwrap();
    let shoot = dir.path().join("촬영");
    std::fs::create_dir(&shoot).unwrap();
    let files: Vec<PathBuf> = ["하나.mp4", "둘.mp4"].iter().map(|n| shoot.join(n)).collect();
    for f in &files {
        kit::make_clip(
            &kit::tools(),
            f,
            &ClipSpec {
                frames: 60,
                ..ClipSpec::standard()
            },
        );
    }
    let project = dir.path().join("여행.katarina");
    write_project(&project, &files);
    let moved = move_all(&files, &dir.path().join("옮김").join("촬영"));

    // 열면 두 파일이 없다고 묻고, 그 클립은 오프라인 화면으로 그린다.
    let mut app = App::new();
    app.open(&project);
    assert!(app.app().is_linking_media(), "the missing files are asked for");
    assert_eq!(app.app().project().missing_media().len(), 2);
    let plan = app.app().project().render_plan().unwrap();
    assert!(plan.assets.iter().all(|a| a.offline), "drawn as offline");
    common::check_names(&app.harness);

    // 하나를 찾으면 같은 곳으로 옮긴 다른 파일도 함께 다시 연결한다(한 번의 편집).
    app.imports.borrow_mut().push_back(moved[0].clone());
    app.click("찾기…");
    app.until("the link", |a| !a.is_linking_media());
    assert_eq!([app.path(0), app.path(1)], [moved[0].clone(), moved[1].clone()]);
    let history = app.app().project().history();
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].label, "미디어 연결");
    assert!(app.app().project().missing_media().is_empty());
    assert!(
        !app.app()
            .project()
            .render_plan()
            .unwrap()
            .assets
            .iter()
            .any(|a| a.offline)
    );
    assert!(app.app().title().ends_with("- 편집됨"));

    // 프로젝트 패널에서 고른 항목을 오프라인으로 만든다(파일은 남는다).
    app.harness.get_by_role_and_label(Role::ListItem, "하나.mp4").click();
    app.steps(2);
    app.menu(&["파일", "오프라인으로 만들기…"]);
    app.click("확인");
    let first = app.app().project().assets()[0].id;
    assert!(app.app().project().asset(first).unwrap().offline);
    assert!(!app.app().project().assets()[1].offline);
    assert!(moved[0].is_file(), "the file stays on disk");

    // 미디어 연결…에서 폴더를 검색해 다시 연결한다.
    app.menu(&["파일", "미디어 연결…"]);
    assert!(app.app().is_linking_media());
    app.folders.borrow_mut().push_back(dir.path().to_path_buf());
    app.click("찾아보기…");
    app.click("검색");
    app.until("the search", |a| a.is_linking_media() && a.is_linking_idle());
    app.click("연결");
    app.until("the link", |a| !a.is_linking_media());
    assert!(!app.app().project().asset(first).unwrap().offline);
    assert_eq!(app.path(0), moved[0]);

    // 다시 옮기고 열면 묻는다. 모두 오프라인으로 두면 저장되고, 다음에 열 때 묻지 않는다.
    app.menu(&["파일", "저장"]);
    let away = move_all(&moved, &dir.path().join("다른 곳"));
    app.open(&project);
    assert!(app.app().is_linking_media());
    app.click("모두 오프라인");
    assert!(!app.app().is_linking_media());
    assert!(app.app().project().assets().iter().all(|a| a.offline));
    app.menu(&["파일", "저장"]);
    app.open(&project);
    assert!(!app.app().is_linking_media(), "media made offline is not asked for");
    assert!(app.app().project().assets().iter().all(|a| a.offline));
    assert!(away.iter().all(|f| f.is_file()));
}

#[test]
fn making_media_offline_deletes_only_the_file_that_was_imported() {
    let dir = tempfile::tempdir().unwrap();
    let files: Vec<PathBuf> = ["하나.mp4", "둘.mp4"].iter().map(|n| dir.path().join(n)).collect();
    for f in &files {
        kit::make_clip(
            &kit::tools(),
            f,
            &ClipSpec {
                frames: 60,
                ..ClipSpec::standard()
            },
        );
    }
    let project = dir.path().join("여행.katarina");
    write_project(&project, &files);
    let mut app = App::new();
    app.open(&project);
    assert!(!app.app().is_linking_media());

    // 가져온 파일 그대로면 지운다.
    app.harness.get_by_role_and_label(Role::ListItem, "하나.mp4").click();
    app.steps(2);
    app.menu(&["파일", "오프라인으로 만들기…"]);
    common::check_names(&app.harness);
    app.harness.get_by_label("미디어 파일 삭제").click();
    app.steps(2);
    app.click("확인");
    assert!(!files[0].exists(), "the imported file is deleted");
    assert!(app.app().project().assets()[0].offline);
    let text = &app.app().message().unwrap().text;
    assert!(text.contains("미디어 파일 1개를 지웠습니다"), "{text}");

    // 가져온 뒤 다른 파일로 바뀌었으면 지우지 않는다.
    kit::make_clip(
        &kit::tools(),
        &files[1],
        &ClipSpec {
            frames: 90,
            ..ClipSpec::standard()
        },
    );
    app.harness.get_by_role_and_label(Role::ListItem, "둘.mp4").click();
    app.steps(2);
    app.menu(&["파일", "오프라인으로 만들기…"]);
    app.harness.get_by_label("미디어 파일 삭제").click();
    app.steps(2);
    app.click("확인");
    assert!(files[1].is_file(), "a changed file is kept");
    assert!(app.app().project().assets()[1].offline);
    let text = &app.app().message().unwrap().text;
    assert!(text.contains("지우지 않았습니다"), "{text}");

    // 오프라인으로 만들기는 한 번에 되돌린다.
    app.harness
        .key_press_modifiers(eframe::egui::Modifiers::COMMAND, eframe::egui::Key::Z);
    app.steps(2);
    assert!(!app.app().project().assets()[1].offline);
}
