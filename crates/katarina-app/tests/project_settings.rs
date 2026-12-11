//! 파일 ▸ 프로젝트 설정(FilmCraft와 같다): 일반·스크래치 디스크·수집 설정을 바꾸면 되돌릴 수 있는 편집 하나이고,
//! 창에서 고른 폴더는 이 컴퓨터가 고른 것으로 남는다. 수집을 켜면 가져온 미디어를 복사하거나(같은 파일인지 확인한
//! 뒤 복사본을 쓴다) 원래 크기로 트랜스코딩하거나 프록시를 만든다.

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
use katarina_core::{IngestAction, TimeDisplay};
use katarina_testkit::{self as kit, ClipSpec};

struct App {
    harness: Harness<'static, KatarinaApp>,
    imports: Rc<RefCell<VecDeque<PathBuf>>>,
    dir: tempfile::TempDir,
}

impl App {
    /// `찾아보기…`가 고르는 폴더는 `picked`다.
    fn new(picked: PathBuf) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let imports: Rc<RefCell<VecDeque<PathBuf>>> = Rc::default();
        let i = imports.clone();
        let services = Services {
            pick_import: Box::new(move || i.borrow_mut().pop_front()),
            pick_export_folder: Box::new(move |_: &Path| Some(picked.clone())),
            preferences: Some(dir.path().join("설정").join("preferences.json")),
            ..common::services()
        };
        let mut harness = common::harness(services);
        harness.step();
        Self { harness, imports, dir }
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
        self.harness.get_by_role_and_label(Role::Button, label).click();
        self.steps(2);
    }

    /// 목록(이름)에서 항목을 고른다. 목록이 열리면 그 항목이 마지막에 그려진다.
    fn choose(&mut self, combo: &str, option: &str) {
        self.harness.get_by_role_and_label(Role::ComboBox, combo).click();
        self.steps(2);
        self.harness.get_all_by_label(option).last().unwrap().click();
        self.steps(2);
    }

    fn until(&mut self, what: &str, done: impl Fn(&KatarinaApp) -> bool) {
        let started = Instant::now();
        while !done(self.app()) {
            self.harness.step();
            assert!(
                started.elapsed() < Duration::from_secs(60),
                "timed out waiting for {what}"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        self.steps(2);
    }

    fn screenshot(&mut self, name: &str) {
        if std::env::var_os("KATARINA_UI_SCREENSHOTS").is_some() {
            let shots = Path::new(env!("CARGO_TARGET_TMPDIR")).join("ui-screenshots");
            std::fs::create_dir_all(&shots).unwrap();
            self.harness
                .render()
                .unwrap()
                .save(shots.join(format!("project-settings-{name}.png")))
                .unwrap();
        }
    }

    fn last_edit(&self) -> &'static str {
        self.app().project().history().last().unwrap().label
    }

    fn saved_prefs(&self) -> serde_json::Value {
        let file = self.dir.path().join("설정").join("preferences.json");
        serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap()
    }

    /// 수집 설정 탭에서 수집을 켜고 동작을 고르고, 대상 위치를 찾아보기로 고른다.
    fn ingest(&mut self, action: &str) {
        self.menu(&["파일", "프로젝트 설정", "일반…"]);
        self.harness.get_by_label("수집 설정").click();
        self.steps(2);
        if !self.app().project().settings().ingest.enabled {
            self.harness.get_by_label("수집").click();
            self.steps(2);
        }
        self.choose("수집 동작", action);
        self.harness.get_all_by_label("찾아보기…").last().unwrap().click();
        self.steps(2);
        self.click("확인");
    }

    fn import(&mut self, file: PathBuf) {
        self.imports.borrow_mut().push_back(file);
        self.menu(&["파일", "가져오기…"]);
        self.until("the import", |a| !a.is_importing() && !a.project().assets().is_empty());
    }
}

fn clip(dir: &Path, name: &str) -> PathBuf {
    let path = dir.join(name);
    kit::make_clip(
        &kit::tools(),
        &path,
        &ClipSpec {
            frames: 30,
            ..ClipSpec::standard()
        },
    );
    path
}

#[test]
fn general_settings_and_scratch_disks_change_as_one_undoable_step() {
    let folders = tempfile::tempdir().unwrap();
    let picked = folders.path().join("녹음과 프록시");
    let mut app = App::new(picked.clone());
    app.menu(&["파일", "프로젝트 설정", "일반…"]);
    app.harness.get_by_label("프로젝트: 제목 없음");
    app.screenshot("general");
    app.choose("비디오 표시 형식", "프레임");
    // 취소하면 바뀌지 않는다.
    app.click("취소");
    assert_eq!(app.app().project().settings().video_display, TimeDisplay::Timecode);
    app.menu(&["파일", "프로젝트 설정", "일반…"]);
    app.choose("비디오 표시 형식", "프레임");
    app.click("확인");
    assert_eq!(app.app().project().settings().video_display, TimeDisplay::Frames);
    assert_eq!(app.last_edit(), "프로젝트 설정");

    // 스크래치 디스크: 찾아보기로 고른 폴더가 들어가고, 이 컴퓨터가 고른 폴더로 남는다.
    app.menu(&["파일", "프로젝트 설정", "스크래치 디스크…"]);
    app.harness.get_all_by_label("찾아보기…").next().unwrap().click();
    app.steps(2);
    app.screenshot("scratch");
    app.click("확인");
    let picked_s = picked.to_string_lossy().into_owned();
    assert_eq!(
        app.app().project().settings().scratch.captured.as_deref(),
        Some(picked_s.as_str())
    );
    assert_eq!(app.saved_prefs()["scratch_folders"], serde_json::json!([picked_s]));
    common::check_names(&app.harness);
}

#[test]
fn ingest_copies_imported_media_checks_it_and_uses_the_copy() {
    let media = tempfile::tempdir().unwrap();
    let dest = media.path().join("수집");
    let source = clip(media.path(), "바다.mp4");
    let mut app = App::new(dest.clone());
    app.ingest("복사");
    let settings = app.app().project().settings().ingest.clone();
    assert!(settings.enabled);
    assert_eq!(settings.action, IngestAction::Copy);
    app.import(source.clone());
    app.until("the copy", |a| !a.is_ingesting());
    let copy = dest.join("바다.mp4");
    assert_eq!(app.app().project().assets()[0].info.path, copy);
    assert_eq!(std::fs::read(&copy).unwrap(), std::fs::read(&source).unwrap());
    assert_eq!(app.last_edit(), "미디어 연결");

    // 같은 이름이 이미 있으면 번호를 붙인다(있는 파일은 건드리지 않는다).
    app.import(source.clone());
    app.until("the second copy", |a| {
        !a.is_ingesting() && a.project().assets().len() == 2
    });
    app.until("the second link", |a| a.project().assets()[1].info.path != source);
    assert_eq!(app.app().project().assets()[1].info.path, dest.join("바다 2.mp4"));
}

#[test]
fn ingest_transcodes_to_the_preset_and_creates_proxies_after_copying() {
    let media = tempfile::tempdir().unwrap();
    let dest = media.path().join("변환");
    let source = clip(media.path(), "숲.mp4");
    let mut app = App::new(dest.clone());
    app.ingest("트랜스코딩");
    app.import(source.clone());
    app.until("the transcode", |a| {
        !a.is_making_proxies() && a.project().assets()[0].info.path != source
    });
    let asset = &app.app().project().assets()[0];
    assert_eq!(asset.info.path, dest.join("숲.mov"));
    assert_eq!(asset.info.video.as_ref().unwrap().codec, "prores");
    assert!(asset.info.audio.is_some(), "a transcode keeps the sound");
    assert_eq!(app.last_edit(), "미디어 연결");

    // 복사 후 프록시 만들기: 복사본을 쓰고 그 프록시를 붙인다.
    let source = clip(media.path(), "강.mp4");
    app.ingest("복사 후 프록시 만들기");
    app.import(source);
    app.until("the copy and the proxy", |a| {
        !a.is_ingesting()
            && !a.is_making_proxies()
            && a.project().assets().len() == 2
            && a.project().assets()[1].proxy.is_some()
    });
    let asset = &app.app().project().assets()[1];
    assert_eq!(asset.info.path, dest.join("강.mp4"));
    assert_eq!(asset.proxy.as_deref(), Some(dest.join("강_Proxy.mov").as_path()));
}

#[test]
fn a_project_saved_as_a_template_starts_new_untitled_projects() {
    use eframe::egui::{Key, Modifiers};
    let media = tempfile::tempdir().unwrap();
    let source = clip(media.path(), "바다.mp4");
    let mut app = App::new(media.path().to_path_buf());
    app.menu(&["파일", "프로젝트 설정", "일반…"]);
    app.choose("비디오 표시 형식", "프레임");
    app.click("확인");
    app.import(source.clone());

    // 파일 ▸ 템플릿으로 저장…: 이름은 프로젝트 이름으로 시작한다.
    app.menu(&["파일", "템플릿으로 저장…"]);
    let field = app.harness.get_by_role_and_label(Role::TextInput, "템플릿 이름");
    assert_eq!(field.value().as_deref(), Some("제목 없음"));
    app.harness.key_press_modifiers(Modifiers::COMMAND, Key::A);
    app.steps(1);
    app.harness
        .get_by_role_and_label(Role::TextInput, "템플릿 이름")
        .type_text("주간/영상");
    app.steps(1);
    app.click("저장");
    let template = app
        .dir
        .path()
        .join("설정")
        .join("Project Templates")
        .join("주간_영상.katarina");
    assert!(template.is_file());
    assert_eq!(
        app.app().message().unwrap().text,
        "프로젝트 템플릿 ‘주간_영상’을(를) 저장했습니다."
    );

    // 새로 만들기 ▸ 템플릿에서 프로젝트…: 고르고 만들면(저장하지 않은 변경은 묻는다) 저장한 적 없는 새 프로젝트다.
    app.menu(&["파일", "새로 만들기", "템플릿에서 프로젝트…"]);
    app.harness.get_by_label("주간_영상");
    app.screenshot("templates");
    app.click("만들기");
    assert!(app.app().project().is_dirty());
    app.steps(2);
    app.click("저장 안 함");
    let a = app.app();
    assert_eq!(a.project_path(), None);
    assert!(!a.project().is_dirty());
    assert!(a.project().history().is_empty());
    assert_eq!(a.project().assets().len(), 1);
    assert_eq!(a.project().assets()[0].info.path, source);
    assert_eq!(a.project().settings().video_display, TimeDisplay::Frames);
    common::check_names(&app.harness);
}
