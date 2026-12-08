//! 내보내기 대기열: 대기열로 보내기, 위로·아래로, 취소, 대기열 시작(하나씩 차례로), 다시 시도, 완료 항목 지우기.
//! 항목마다 시작할 때 목적지를 다시 보아 있는 파일은 덮어쓰지 않는다.

mod common;

use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use eframe::egui::{Key, Modifiers, Role};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use katarina_app::{KatarinaApp, MessageKind, Services};
use katarina_export::ExportSettings;
use katarina_media::probe;
use katarina_testkit::{self as kit, ClipSpec};

struct Editor {
    harness: Harness<'static, KatarinaApp>,
    dir: tempfile::TempDir,
}

impl Editor {
    /// 1초 영상을 가져와 내보내기 화면을 연다.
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
        let services = Services {
            pick_import: Box::new(move || imports.borrow_mut().pop_front()),
            export: ExportSettings {
                preset: "veryfast".into(),
                ..ExportSettings::default()
            },
            export_folder: Some(dir.path().to_path_buf()),
            ..common::services()
        };
        let mut harness = common::harness(services);
        harness.step();
        harness.key_press_modifiers(Modifiers::COMMAND, Key::I);
        let mut e = Self { harness, dir };
        e.until("the clip to load", |app| app.project().duration() == 30);
        e.harness.key_press_modifiers(Modifiers::COMMAND, Key::M);
        e.steps(2);
        e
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

    fn click(&mut self, label: &str) {
        self.harness.get_by_role_and_label(Role::Button, label).click();
        self.steps(2);
    }

    /// `n`번째 항목의 `label` 단추.
    fn click_item(&mut self, label: &str, n: usize) {
        let buttons: Vec<_> = self.harness.get_all_by_role_and_label(Role::Button, label).collect();
        buttons[n].click();
        self.steps(2);
    }

    fn choose(&mut self, combo: &str, item: &str) {
        self.harness.get_by_role_and_label(Role::ComboBox, combo).click();
        self.steps(2);
        self.harness.get_by_label(item).click_accesskit();
        self.steps(2);
        eframe::egui::Popup::close_all(&self.harness.ctx);
        self.steps(2);
    }

    fn queue(&self) -> Vec<String> {
        self.app().export_queue()
    }
}

#[test]
fn queued_exports_run_one_after_another() {
    let mut e = Editor::new();
    e.harness
        .get_by_label("대기열로 보내기로 내보내기를 추가한 뒤 대기열을 시작하세요.");
    // H.264, 파형 오디오 두 번(같은 이름).
    e.click("대기열로 보내기");
    assert_eq!(e.app().message().unwrap().text, "내보내기 대기열에 추가됨");
    e.choose("형식", "파형 오디오");
    e.click("대기열로 보내기");
    e.click("대기열로 보내기");
    assert_eq!(
        e.queue(),
        [
            "시퀀스 01.mp4: 준비됨",
            "시퀀스 01.wav: 준비됨",
            "시퀀스 01.wav: 준비됨"
        ]
    );
    common::check_names(&e.harness);

    // 첫 항목을 아래로, 마지막 항목은 취소.
    e.click_item("아래로", 0);
    e.click_item("취소", 2);
    assert_eq!(
        e.queue(),
        [
            "시퀀스 01.wav: 준비됨",
            "시퀀스 01.mp4: 준비됨",
            "시퀀스 01.wav: 취소됨"
        ]
    );

    // 시작: 위에서부터 하나씩. 도는 동안 내보내기 단추는 "내보내는 중"이다.
    e.click("대기열 시작");
    assert!(e.app().is_queue_running());
    let busy = e.harness.get_by_role_and_label(Role::Button, "내보내는 중");
    assert!(busy.accesskit_node().is_disabled());
    e.until("the queue", |app| !app.is_queue_running());
    assert_eq!(
        e.queue(),
        ["시퀀스 01.wav: 완료", "시퀀스 01.mp4: 완료", "시퀀스 01.wav: 취소됨"]
    );
    let message = e.app().message().unwrap();
    assert_eq!(
        (message.kind, message.text.as_str()),
        (MessageKind::Success, "내보내기 대기열 완료")
    );
    let movie = probe(&kit::tools(), &e.dir.path().join("시퀀스 01.mp4")).unwrap();
    assert_eq!(movie.video.unwrap().codec, "h264");
    let sound = probe(&kit::tools(), &e.dir.path().join("시퀀스 01.wav")).unwrap();
    assert!(sound.video.is_none());

    // 취소한 것을 다시 시도: 같은 이름의 파일이 이미 있어 덮어쓰지 않고 실패한다.
    let before = std::fs::metadata(e.dir.path().join("시퀀스 01.wav"))
        .unwrap()
        .modified()
        .unwrap();
    e.click_item("다시 시도", 2);
    e.until("the retry", |app| !app.is_queue_running());
    assert!(e.queue()[2].starts_with("시퀀스 01.wav: 실패: 같은 이름의 파일이 이미 있어"));
    let message = e.app().message().unwrap();
    assert_eq!(
        (message.kind, message.text.as_str()),
        (MessageKind::Error, "내보내기 대기열 완료 (1개 실패)")
    );
    let after = std::fs::metadata(e.dir.path().join("시퀀스 01.wav"))
        .unwrap()
        .modified()
        .unwrap();
    assert_eq!(before, after, "the earlier file is untouched");

    // 끝난 것을 지우면 비고, 바로 내보내기를 다시 쓸 수 있다.
    e.click("완료 항목 지우기");
    assert!(e.queue().is_empty());
    assert!(
        !e.harness
            .get_by_role_and_label(Role::Button, "내보내기")
            .accesskit_node()
            .is_disabled()
    );
}
