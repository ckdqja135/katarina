//! 파일 ▸ 프로젝트 관리자…(FilmCraft와 같다): 시퀀스가 쓰는 파일만 새 폴더에 모은 프로젝트를 쓰고(쓰지 않는 클립 제외),
//! 통합하면 쓰는 구간과 핸들만 새 파일로 써서 클립의 원본 시각을 당긴다. 이미 있는 프로젝트 파일은 덮어쓰지 않는다.

mod common;

use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use eframe::egui::{Key, Modifiers, Role};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use katarina_app::{KatarinaApp, MessageKind, Services};
use katarina_core::{EditCommand, Project, Tick};
use katarina_media::probe::probe;
use katarina_testkit::{self as kit, ClipSpec};

struct App {
    harness: Harness<'static, KatarinaApp>,
    projects: Rc<RefCell<VecDeque<PathBuf>>>,
}

impl App {
    fn new() -> Self {
        let projects: Rc<RefCell<VecDeque<PathBuf>>> = Rc::default();
        let p = projects.clone();
        let services = Services {
            pick_open_project: Box::new(move || p.borrow_mut().pop_front()),
            ..common::services()
        };
        let mut harness = common::harness(services);
        harness.step();
        Self { harness, projects }
    }

    fn app(&self) -> &KatarinaApp {
        self.harness.state()
    }

    fn steps(&mut self, n: usize) {
        for _ in 0..n {
            self.harness.step();
        }
    }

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
        self.harness.get_by_label(label).click();
        self.steps(2);
    }

    fn until(&mut self, what: &str, done: impl Fn(&KatarinaApp) -> bool) {
        let started = Instant::now();
        while !done(self.app()) {
            self.harness.step();
            assert!(
                started.elapsed() < Duration::from_secs(120),
                "timed out waiting for {what}"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        self.steps(2);
    }

    fn set_destination(&mut self, dir: &Path) {
        self.harness.get_by_role_and_label(Role::TextInput, "대상 경로").click();
        self.steps(1);
        self.harness.key_press_modifiers(Modifiers::COMMAND, Key::A);
        self.steps(1);
        self.harness
            .get_by_role_and_label(Role::TextInput, "대상 경로")
            .type_text(&dir.to_string_lossy());
        self.steps(2);
    }

    fn message(&self) -> (MessageKind, String) {
        let m = self.app().message().expect("a message");
        (m.kind, m.text.clone())
    }
}

fn read(path: &Path) -> Project {
    Project::from_json(&std::fs::read_to_string(path).unwrap()).unwrap()
}

#[test]
fn collect_and_consolidate_write_a_self_contained_project() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let tools = kit::tools();
    std::fs::create_dir_all(root.join("media")).unwrap();
    let (main, spare) = (root.join("media/본편.mp4"), root.join("media/안씀.mp4"));
    kit::make_clip(
        &tools,
        &main,
        &ClipSpec {
            frames: 300,
            ..ClipSpec::standard()
        },
    );
    kit::make_clip(
        &tools,
        &spare,
        &ClipSpec {
            frames: 30,
            ..ClipSpec::standard()
        },
    );
    // 본편의 100~130프레임만 시퀀스에 있고, "안씀"은 프로젝트에만 있다.
    let mut p = kit::project_keeping(probe(&tools, &main).unwrap(), &[(100, 130)]);
    p.apply(EditCommand::Import(probe(&tools, &spare).unwrap())).unwrap();
    let file = root.join("작업.katarina");
    std::fs::write(&file, p.to_json()).unwrap();

    let mut e = App::new();
    e.projects.borrow_mut().push_back(file);
    e.menu(&["파일", "프로젝트 열기…"]);
    e.until("the project", |a| a.project().sequence().is_some());

    // 수집: 대상 경로는 프로젝트 옆 "작업(사본)", 쓰는 파일 하나만 복사한다.
    e.menu(&["파일", "프로젝트 관리자…"]);
    common::check_names(&e.harness);
    let copy = root.join("작업(사본)");
    assert_eq!(
        e.harness
            .get_by_role_and_label(Role::TextInput, "대상 경로")
            .value()
            .as_deref(),
        Some(copy.to_str().unwrap())
    );
    e.click("계산");
    let size = std::fs::metadata(&main).unwrap().len();
    let mb = format!("{:.1} MB", size as f64 / 1_048_576.0);
    e.harness
        .get_by_label(&format!("디스크 공간: 원본 {mb} · 결과 {mb}(파일 1개)"));
    e.click("확인");
    e.until("the collect", |a| !a.is_managing_project());
    assert_eq!(e.message().0, MessageKind::Success, "{}", e.message().1);
    let collected = read(&copy.join("작업.katarina"));
    assert_eq!(collected.assets().len(), 1);
    assert_eq!(collected.assets()[0].info.path, copy.join("본편.mp4"));
    assert_eq!(std::fs::metadata(copy.join("본편.mp4")).unwrap().len(), size);
    assert!(!copy.join("안씀.mp4").exists());

    // 같은 곳에 다시 쓰면 덮어쓰지 않는다.
    e.menu(&["파일", "프로젝트 관리자…"]);
    e.click("확인");
    e.harness.get_by_label(&format!(
        "{}이(가) 이미 있습니다.",
        copy.join("작업.katarina").display()
    ));

    // 통합: 쓰는 100~130프레임과 앞뒤 핸들 30프레임만 새 파일로 쓴다.
    // 아래에 알림 줄이 생겨 창이 다시 가운데로 옮겨 간 뒤에 누른다.
    e.steps(5);
    e.click("통합 및 트랜스코딩");
    assert!(e.harness.query_by_label("ProRes 422 LT(원래 크기)").is_some());
    let merged = root.join("통합");
    e.set_destination(&merged);
    e.click("확인");
    e.until("the consolidate", |a| !a.is_managing_project());
    assert_eq!(e.message().0, MessageKind::Success, "{}", e.message().1);
    let out = merged.join("본편.mov");
    let frames = kit::decode_frame_numbers(&tools, &out);
    assert_eq!(frames, (70..160).collect::<Vec<u32>>());
    let consolidated = read(&merged.join("작업.katarina"));
    let item = &consolidated.assets()[0];
    assert_eq!(item.info.path, out);
    assert_eq!(item.info.frame_count, 90);
    let rate = item.info.frame_rate;
    let clips: Vec<Tick> = consolidated.sequence().unwrap().clips().map(|c| c.source_in).collect();
    assert_eq!(clips, [rate.frame_to_tick(30), rate.frame_to_tick(30)]);
    // 지금 프로젝트는 그대로다.
    assert_eq!(e.app().project().assets()[0].info.path, main);
}
