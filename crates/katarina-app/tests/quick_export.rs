//! 빠른 내보내기: 상단 바의 단추로 연 창에서 사전 설정을 골라 바로 내보낸다. 범위는 시작·끝 표시를 따르고,
//! 사전 설정은 이번 실행 동안 기억하며, 있는 파일은 덮어쓰지 않는다.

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
use katarina_testkit::{self as kit, ClipSpec};

struct Editor {
    harness: Harness<'static, KatarinaApp>,
}

impl Editor {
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
        self.steps(3);
    }

    fn press(&mut self, key: Key) {
        self.harness.key_press(key);
        self.steps(1);
    }
}

fn editor(dir: &std::path::Path, clip: bool) -> Editor {
    let mut queue = VecDeque::new();
    if clip {
        let source = dir.join("원본.mp4");
        kit::make_clip(
            &kit::tools(),
            &source,
            &ClipSpec {
                frames: 30,
                ..ClipSpec::standard()
            },
        );
        queue.push_back(source);
    }
    let imports: Rc<RefCell<VecDeque<PathBuf>>> = Rc::new(RefCell::new(queue));
    let services = Services {
        pick_import: Box::new(move || imports.borrow_mut().pop_front()),
        export: ExportSettings {
            preset: "veryfast".into(),
            ..ExportSettings::default()
        },
        export_folder: Some(dir.to_path_buf()),
        ..common::services()
    };
    let mut harness = common::harness(services);
    harness.step();
    let mut e = Editor { harness };
    if clip {
        e.harness.key_press_modifiers(Modifiers::COMMAND, Key::I);
        e.until("the clip to load", |app| app.project().duration() == 30);
        e.steps(2);
    }
    e
}

#[test]
fn quick_export_follows_the_marks_and_remembers_the_preset() {
    let dir = tempfile::tempdir().unwrap();
    let mut e = editor(dir.path(), true);
    // 0–14프레임을 표시한다.
    e.press(Key::I);
    for _ in 0..14 {
        e.press(Key::ArrowRight);
    }
    e.until("the playhead", |app| app.project().playhead().0 == 14);
    e.press(Key::O);

    e.click("빠른 내보내기");
    assert!(e.app().is_quick_export_open());
    common::check_names(&e.harness);
    // 웹 및 소셜 사전 설정은 있고, 방송 사전 설정은 없다.
    e.harness.get_by_label("YouTube 1080p Full HD");
    assert!(e.harness.query_by_label("Apple ProRes 422 HQ").is_none());
    e.click("소스와 일치 – 적응형 낮은 비트 전송률");
    assert_eq!(
        e.harness
            .get_by_role_and_label(Role::TextInput, "파일 이름")
            .value()
            .as_deref(),
        Some("시퀀스 01.mp4")
    );
    e.click("내보내기");
    assert!(!e.app().is_quick_export_open());
    assert!(e.app().message().unwrap().text.starts_with("빠른 내보내기: "));
    e.until("the quick export", |app| {
        !app.is_exporting() && app.message().is_some_and(|m| m.kind != MessageKind::Info)
    });
    assert_eq!(e.app().message().unwrap().kind, MessageKind::Success);
    let frames = kit::decode_frame_numbers(&kit::tools(), &dir.path().join("시퀀스 01.mp4"));
    assert_eq!(frames, (0..15).collect::<Vec<u32>>(), "the marked range");

    // 다시 열면 같은 사전 설정이 골라져 있다. 같은 이름의 파일은 덮어쓰지 않는다.
    e.click("빠른 내보내기");
    assert_eq!(
        e.harness
            .get_by_label("소스와 일치 – 적응형 낮은 비트 전송률")
            .accesskit_node()
            .toggled(),
        Some(eframe::egui::accesskit::Toggled::True)
    );
    e.click("내보내기");
    let message = e.app().message().unwrap();
    assert!(
        message.kind == MessageKind::Error && message.text.contains("덮어쓰지 않았습니다"),
        "{message:?}"
    );
    // 닫기.
    e.click("닫기");
    assert!(!e.app().is_quick_export_open());
}

#[test]
fn quick_export_needs_a_sequence() {
    let dir = tempfile::tempdir().unwrap();
    let mut e = editor(dir.path(), false);
    e.click("빠른 내보내기");
    assert!(!e.app().is_quick_export_open());
    assert_eq!(e.app().message().unwrap().text, "빠른 내보내기: 먼저 시퀀스를 여세요");
}
