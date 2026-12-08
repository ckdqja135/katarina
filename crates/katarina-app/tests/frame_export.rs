//! 프레임 내보내기: 모니터의 사진기 단추로 대화상자를 열어 지금 프레임을 그림 파일로 쓴다. 프로그램 모니터의
//! 프레임에는 자막이 새겨지고, 같은 이름의 파일은 "바꾸기"를 골랐을 때만 바뀐다. 소스 모니터의 프레임은 원본
//! 크기로 쓰고 프로젝트로 가져올 수 있다.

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
use katarina_testkit::{self as kit, ClipSpec};

struct Editor {
    harness: Harness<'static, KatarinaApp>,
    dir: tempfile::TempDir,
}

impl Editor {
    /// 1초 영상을 가져온 편집 화면. 폴더 고르기는 임시 폴더를 고른다.
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("원본.mp4");
        kit::make_clip(
            &kit::tools(),
            &source,
            &ClipSpec {
                frames: 30,
                ..ClipSpec::standard()
            },
        );
        let imports: Rc<RefCell<VecDeque<PathBuf>>> = Rc::new(RefCell::new(VecDeque::from([source])));
        let folder = dir.path().to_path_buf();
        let services = Services {
            pick_import: Box::new(move || imports.borrow_mut().pop_front()),
            pick_export_folder: Box::new(move |_: &Path| Some(folder.clone())),
            ..common::services()
        };
        let mut harness = common::harness(services);
        harness.step();
        harness.key_press_modifiers(Modifiers::COMMAND, Key::I);
        let mut editor = Self { harness, dir };
        editor.until("the clip to load", |app| app.project().duration() == 30);
        editor.steps(2);
        editor
    }

    fn app(&self) -> &KatarinaApp {
        self.harness.state()
    }

    fn steps(&mut self, n: usize) {
        for _ in 0..n {
            self.harness.step();
        }
    }

    fn until(&mut self, what: &str, done: impl Fn(&KatarinaApp) -> bool) {
        let started = Instant::now();
        while !done(self.app()) {
            self.harness.step();
            assert!(
                started.elapsed() < Duration::from_secs(60),
                "timed out waiting for {what}: {:?}",
                self.app().message()
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// 단추를 누른다. 대화상자는 크기가 바뀌면 한 번 더 그려야 자리를 잡는다.
    fn click(&mut self, label: &str) {
        self.harness.get_by_role_and_label(Role::Button, label).click();
        self.steps(3);
    }

    /// 모니터의 사진기 단추: 소스(왼쪽)나 프로그램(오른쪽).
    fn camera(&mut self, program: bool) {
        let mut buttons: Vec<_> = self
            .harness
            .get_all_by_role_and_label(Role::Button, "프레임 내보내기")
            .collect();
        buttons.sort_by(|a, b| a.rect().center().x.total_cmp(&b.rect().center().x));
        let button = if program {
            buttons.pop()
        } else {
            buttons.into_iter().next()
        };
        let button = button.unwrap();
        assert!(!button.accesskit_node().is_disabled());
        button.click();
        // 단추는 그린 뒤에 처리되므로 대화상자는 그다음 프레임에 그려지고, 처음 한 번은 크기만 잰다.
        self.steps(4);
        assert!(self.app().is_exporting_frame());
    }

    /// 확인을 누르고 다 쓸 때까지 기다린다.
    fn confirm(&mut self, what: &str) {
        self.click("확인");
        self.until(what, |app| !app.is_exporting_frame());
        let message = self.app().message().unwrap();
        assert_eq!(message.kind, MessageKind::Success, "{what}: {message:?}");
    }

    fn file(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    /// 그림의 프레임 번호와, 아래쪽 1/3에서 밝은 화소(자막 글자) 수.
    fn picture(&self, name: &str) -> (u32, usize) {
        let gray = kit::decode_gray(&kit::tools(), &self.file(name), (kit::WIDTH, kit::HEIGHT));
        assert_eq!(gray.len(), 1, "{name} is one picture");
        let lower = &gray[0][(kit::WIDTH * kit::HEIGHT * 2 / 3) as usize..];
        (
            kit::frame_number(&gray[0], kit::WIDTH, kit::HEIGHT, 1),
            lower.iter().filter(|&&v| v > 200).count(),
        )
    }
}

#[test]
fn frames_are_exported_from_both_monitors() {
    let mut e = Editor::new();
    // 10프레임에 3초짜리 자막.
    for _ in 0..10 {
        e.harness.key_press(Key::ArrowRight);
        e.steps(1);
    }
    e.until("the playhead", |app| app.project().playhead().0 == 10);
    e.harness
        .key_press_modifiers(Modifiers::COMMAND | Modifiers::ALT, Key::C);
    e.steps(2);

    // 프로그램 모니터: 이름은 시퀀스 이름, 형식 PNG. 위치는 찾아보기…로 고른다.
    e.camera(true);
    common::check_names(&e.harness);
    e.click("찾아보기…");
    e.confirm("the program frame");
    let png = "시퀀스 01.png";
    assert!(e.app().message().unwrap().text.contains(png), "{:?}", e.app().message());
    let (number, caption) = e.picture(png);
    assert_eq!(number, 10);
    assert!(caption > 20, "the caption is burned in ({caption} bright pixels)");

    // 같은 이름: 묻고, "기존 파일 유지"면 그대로 둔다. 20프레임에서 다시 열어 "바꾸기"를 고르면 바뀐다.
    for _ in 0..10 {
        e.harness.key_press(Key::ArrowRight);
        e.steps(1);
    }
    e.until("the playhead", |app| app.project().playhead().0 == 20);
    e.camera(true);
    e.click("확인");
    e.harness.get_by_label_contains("이미 있는 파일입니다");
    e.click("기존 파일 유지");
    assert!(e.app().is_exporting_frame(), "back to the dialog");
    assert_eq!(e.picture(png).0, 10);
    e.click("확인");
    e.click("바꾸기");
    e.until("the replaced frame", |app| !app.is_exporting_frame());
    assert_eq!(e.picture(png).0, 20);

    // JPEG에는 16비트가 없다. Esc는 취소다.
    e.camera(true);
    e.harness.get_by_role_and_label(Role::ComboBox, "형식").click();
    e.steps(2);
    e.harness.get_by_label("JPEG").click();
    e.steps(2);
    e.harness.get_by_role_and_label(Role::ComboBox, "비트 심도").click();
    e.steps(2);
    assert!(e.harness.get_by_label("16비트").accesskit_node().is_disabled());
    e.harness.key_press(Key::Escape);
    e.steps(2);
    e.harness.key_press(Key::Escape);
    e.steps(2);
    assert!(!e.app().is_exporting_frame());
    assert!(!e.file("시퀀스 01.jpg").exists());

    // 소스 모니터: 원본 이름, 자막 없이 원본 크기. 프로젝트로 가져온다.
    common::double_click_item(&mut e.harness, "원본.mp4");
    e.until("the source monitor", |app| app.source_monitor().is_some());
    e.camera(false);
    e.harness.get_by_label("프로젝트로 가져오기").click();
    e.steps(1);
    e.confirm("the source frame");
    assert_eq!(e.picture("원본.png"), (0, 0));
    e.until("the frame to be imported", |app| app.project().assets().len() == 2);
    assert!(
        e.app().message().unwrap().text.contains("프로젝트로 가져왔습니다"),
        "{:?}",
        e.app().message()
    );
}
