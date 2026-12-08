//! 내보내기 사전 설정: 사전 설정 목록(분류, 즐겨찾기, 사용자 정의)과 사전 설정 관리자(검색, 즐겨찾기, 저장, 삭제,
//! 가져오기·내보내기, 적용). 사용자 사전 설정과 즐겨찾기는 설정 파일 옆에 남아 다시 켜도 그대로다.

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
}

/// 1초 영상을 가져와 내보내기 화면을 연다. 설정 파일은 `dir`에 둔다.
fn editor(dir: &Path) -> Editor {
    let source = dir.join("원본.mp4");
    if !source.exists() {
        kit::make_clip(
            &kit::tools(),
            &source,
            &ClipSpec {
                frames: 30,
                ..ClipSpec::standard()
            },
        );
    }
    let imports: Rc<RefCell<VecDeque<PathBuf>>> = Rc::new(RefCell::new(VecDeque::from([source])));
    let exported = dir.join("내보낸 사전 설정.json");
    let services = Services {
        pick_import: Box::new(move || imports.borrow_mut().pop_front()),
        pick_preset_export: Box::new({
            let exported = exported.clone();
            move |name: &str| {
                assert_eq!(name, "내 PNG.json", "the selected preset's name is suggested");
                Some(exported.clone())
            }
        }),
        pick_preset_import: Box::new(move || Some(exported.clone())),
        export_folder: Some(dir.to_path_buf()),
        preferences: Some(dir.join("설정").join("preferences.json")),
        ..common::services()
    };
    let mut harness = common::harness(services);
    harness.step();
    harness.key_press_modifiers(Modifiers::COMMAND, Key::I);
    let mut e = Editor { harness };
    e.until("the clip to load", |app| app.project().duration() == 30);
    e.harness.key_press_modifiers(Modifiers::COMMAND, Key::M);
    e.steps(2);
    e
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
                "timed out waiting for {what}"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn click(&mut self, role: Role, label: &str) {
        self.harness.get_by_role_and_label(role, label).click();
        self.steps(3);
    }

    /// 지금 사전 설정 목록에 보이는 이름.
    fn preset(&self) -> String {
        self.harness
            .get_by_role_and_label(Role::ComboBox, "사전 설정")
            .value()
            .unwrap_or_default()
    }

    /// 목록 `combo`를 열어 `item`을 고르고 목록을 닫는다(긴 목록은 보이지 않는 곳에 있을 수 있다).
    fn choose(&mut self, combo: &str, item: &str) {
        self.click(Role::ComboBox, combo);
        self.harness.get_by_label(item).click_accesskit();
        self.steps(2);
        eframe::egui::Popup::close_all(&self.harness.ctx);
        self.steps(2);
    }

    fn type_into(&mut self, role: Role, label: &str, text: &str) {
        self.harness.get_by_role_and_label(role, label).click();
        self.steps(2);
        self.harness.get_by_role_and_label(role, label).type_text(text);
        self.steps(2);
    }

    fn says(&self, kind: MessageKind, part: &str) {
        let message = self.app().message().expect("a message");
        assert!(message.kind == kind && message.text.contains(part), "{message:?}");
    }
}

#[test]
fn presets_are_chosen_saved_and_shared() {
    let dir = tempfile::tempdir().unwrap();
    let mut e = editor(dir.path());
    assert_eq!(e.preset(), "소스와 일치 – 적응형 높은 비트 전송률");
    // 웹 및 소셜 사전 설정. 설정을 바꾸면 "사용자 정의"다.
    e.choose("사전 설정", "Vimeo 1080p Full HD");
    assert_eq!(e.preset(), "Vimeo 1080p Full HD");
    e.choose("형식", "PNG");
    assert_eq!(e.preset(), "사용자 정의");

    // 사전 설정 관리자: 지금 설정을 저장한다.
    e.click(Role::Link, "사전 설정 더 보기…");
    assert!(e.app().is_managing_presets());
    common::check_names(&e.harness);
    e.type_into(Role::TextInput, "사전 설정 이름", "내 PNG");
    e.click(Role::Button, "저장");
    e.says(MessageKind::Success, "내 PNG");
    // 사용자 분류와 사용자 표시.
    assert_eq!(e.harness.query_all_by_label("사용자").count(), 2);
    // 내장 이름으로는 저장하지 않는다.
    e.type_into(Role::TextInput, "사전 설정 이름", "apple prores 422 hq");
    e.click(Role::Button, "저장");
    e.says(MessageKind::Error, "내장 사전 설정");

    // 즐겨찾기(별)와 검색.
    e.click(Role::CheckBox, "YouTube 1080p Full HD 즐겨찾기");
    e.type_into(Role::SearchInput, "사전 설정 검색", "vimeo");
    assert!(e.harness.query_by_label("고품질 1080p HD").is_none());
    e.harness.get_by_label("Vimeo 2160p 4K Ultra HD");
    e.click(Role::CheckBox, "즐겨찾기만");
    assert!(e.harness.query_by_label("Vimeo 2160p 4K Ultra HD").is_none());
    e.click(Role::CheckBox, "즐겨찾기만");
    e.harness
        .get_by_role_and_label(Role::SearchInput, "사전 설정 검색")
        .click();
    e.steps(1);
    e.harness.key_press_modifiers(Modifiers::COMMAND, Key::A);
    e.harness.key_press(Key::Backspace);
    e.steps(2);

    // 내 PNG를 파일로 내보내고, 지운 뒤 다시 가져온다. 내장 사전 설정은 지울 수 없다.
    e.harness.get_by_label("내 PNG").click_accesskit();
    e.steps(2);
    e.click(Role::Button, "내보내기…");
    e.says(MessageKind::Success, "내보낸 사전 설정.json");
    assert!(dir.path().join("내보낸 사전 설정.json").is_file());
    e.click(Role::Button, "삭제");
    assert!(e.harness.query_by_label("내 PNG").is_none());
    e.click(Role::Button, "가져오기…");
    e.says(MessageKind::Success, "1개를 가져왔습니다");
    e.harness.get_by_label("YouTube 1080p Full HD").click_accesskit();
    e.steps(2);
    assert!(
        e.harness
            .get_by_role_and_label(Role::Button, "삭제")
            .accesskit_node()
            .is_disabled()
    );

    // 확인은 고른 사전 설정을 적용하고 닫는다.
    e.click(Role::Button, "확인");
    assert!(!e.app().is_managing_presets());
    assert_eq!(e.preset(), "YouTube 1080p Full HD");
    // 목록 맨 위에 즐겨찾기.
    e.click(Role::ComboBox, "사전 설정");
    e.harness.get_by_label("즐겨찾기");
    assert_eq!(
        e.harness.query_all_by_label("YouTube 1080p Full HD").count(),
        2,
        "the favourite and its place in Web & Social"
    );
    eframe::egui::Popup::close_all(&e.harness.ctx);
    e.steps(2);
    drop(e);

    // 다시 켜도 사용자 사전 설정과 즐겨찾기가 그대로다.
    let mut e = editor(dir.path());
    e.choose("사전 설정", "내 PNG");
    assert_eq!(e.preset(), "내 PNG");
    assert_eq!(
        e.harness
            .get_by_role_and_label(Role::ComboBox, "형식")
            .value()
            .as_deref(),
        Some("PNG")
    );
    e.click(Role::ComboBox, "사전 설정");
    e.harness.get_by_label("즐겨찾기");
    eframe::egui::Popup::close_all(&e.harness.ctx);
    e.steps(2);
    assert!(dir.path().join("설정").join("export-presets.json").is_file());
}
