//! 파일 ▸ 내보내기 ▸ EDL…, Avid Log Exchange…, 자막…: 메뉴로 골라 저장할 곳에 쓴다. 이미 있는 파일은 덮어쓰지
//! 않는다.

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
use katarina_testkit::{self as kit, ClipSpec};

struct Editor {
    harness: Harness<'static, KatarinaApp>,
    /// 저장 대화상자가 받은 (종류, 확장자, 제안한 이름).
    asked: Rc<RefCell<Vec<(String, String, String)>>>,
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

    fn says(&self, kind: MessageKind, part: &str) {
        let message = self.app().message().expect("a message");
        assert!(message.kind == kind && message.text.contains(part), "{message:?}");
    }
}

#[test]
fn edl_ale_and_captions_are_written_from_the_file_menu() {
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
    let imports: Rc<RefCell<VecDeque<PathBuf>>> = Rc::new(RefCell::new(VecDeque::from([source.clone()])));
    let asked = Rc::new(RefCell::new(Vec::new()));
    let folder = dir.path().to_path_buf();
    let services = Services {
        pick_import: Box::new(move || imports.borrow_mut().pop_front()),
        pick_save_file: Box::new({
            let asked = asked.clone();
            move |kind: &str, ext: &str, name: &str| {
                asked.borrow_mut().push((kind.into(), ext.into(), name.into()));
                Some(folder.join(name))
            }
        }),
        ..common::services()
    };
    let mut harness = common::harness(services);
    harness.step();
    harness.key_press_modifiers(Modifiers::COMMAND, Key::I);
    let started = Instant::now();
    while harness.state().project().duration() != 30 {
        harness.step();
        assert!(started.elapsed() < Duration::from_secs(20));
        std::thread::sleep(Duration::from_millis(5));
    }
    let mut e = Editor { harness, asked };

    // EDL: 시퀀스 이름, 영상과 소리가 한 이벤트(B).
    e.menu(&["파일", "내보내기", "EDL…"]);
    let edl_path = dir.path().join("시퀀스 01.edl");
    e.says(MessageKind::Success, "시퀀스 01.edl 내보냄");
    let edl = std::fs::read_to_string(&edl_path).unwrap();
    assert!(
        edl.starts_with("TITLE: 시퀀스 01\nFCM: NON-DROP FRAME\n\n001  __       B     C  "),
        "{edl}"
    );
    assert!(
        edl.contains("* SOURCE FILE: 원본.mp4\n"),
        "relative to the EDL folder: {edl}"
    );
    // 같은 이름이 있으면 덮어쓰지 않는다.
    e.menu(&["파일", "내보내기", "EDL…"]);
    e.says(MessageKind::Error, "덮어쓰지 않았습니다");
    assert_eq!(std::fs::read_to_string(&edl_path).unwrap(), edl);

    // ALE: 프로젝트 이름(저장하지 않았으면 제목 없음).
    e.menu(&["파일", "내보내기", "Avid Log Exchange…"]);
    let ale = std::fs::read_to_string(dir.path().join("제목 없음.ale")).unwrap();
    assert!(ale.contains("원본.mp4\tVA1A2\t00:00:00:00\t00:00:01:00\t"), "{ale}");

    // 자막…: 자막 트랙이 생기면 쓸 수 있다. WebVTT를 고른다.
    e.harness
        .key_press_modifiers(Modifiers::COMMAND | Modifiers::ALT, Key::C);
    e.steps(2);
    e.menu(&["파일", "내보내기", "자막…"]);
    common::check_names(&e.harness);
    e.harness.get_by_role_and_label(Role::ComboBox, "파일 형식").click();
    e.steps(2);
    e.harness.get_by_label("WebVTT(.vtt)").click();
    e.steps(2);
    e.harness.get_by_role_and_label(Role::Button, "확인").click();
    e.steps(3);
    let vtt = std::fs::read_to_string(dir.path().join("시퀀스 01.vtt")).unwrap();
    assert_eq!(vtt, "WEBVTT\n\n1\n00:00:00.000 --> 00:00:03.000\n새 자막\n\n");
    assert_eq!(
        e.asked
            .borrow()
            .iter()
            .map(|(k, x, _)| format!("{k} {x}"))
            .collect::<Vec<_>>(),
        ["EDL edl", "EDL edl", "Avid Log Exchange ale", "자막 vtt"]
    );
}
