//! 시퀀스 여러 개와 중첩을 실제 앱으로: 새 시퀀스(⌘N)가 탭으로 열리고, 프로젝트 패널의 시퀀스를 끌어
//! 놓으면 중첩 클립이 되며, 중첩…(⌥G)은 고른 클립을 새 시퀀스로 옮긴다. 프로그램 모니터에는 안에 놓인
//! 시퀀스의 편집 결과가 보인다.

mod common;

use std::time::{Duration, Instant};

use eframe::egui::{Key, Modifiers, Pos2, Role};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use katarina_app::{KatarinaApp, Services};
use katarina_core::{AssetId, SeqFrame};
use katarina_testkit::{self as kit, ClipSpec};

struct Editor {
    harness: Harness<'static, KatarinaApp>,
    _dir: tempfile::TempDir,
}

/// 12초 영상을 가져와 V1·A1에 놓고 V1 클립을 고른 편집 화면.
fn editor() -> Editor {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("원본.mp4");
    kit::make_clip(&kit::tools(), &source, &ClipSpec::standard());
    let mut queue = Some(source);
    let services = Services {
        pick_import: Box::new(move || queue.take()),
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
    let mut e = Editor { harness, _dir: dir };
    e.steps(2);
    let clip = e.lane("V1", 200);
    e.click(clip);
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

    fn lane(&self, track: &str, frame: i64) -> Pos2 {
        let seq = self.app().project().sequence().unwrap();
        self.app().timeline().lane_point(seq, track, frame).unwrap()
    }

    fn click(&mut self, p: Pos2) {
        self.harness.hover_at(p);
        self.steps(1);
        self.harness.drag_at(p);
        self.steps(1);
        self.harness.drop_at(p);
        self.steps(2);
    }

    fn seek(&mut self, frame: i64) {
        let p = self.app().timeline().ruler_point(frame).unwrap();
        self.click(p);
        assert_eq!(self.app().project().playhead(), SeqFrame(frame));
    }

    fn labels(&self) -> Vec<&'static str> {
        self.app().project().history().iter().map(|h| h.label).collect()
    }

    /// 트랙(이름)의 클립들: (시작, 끝, 원본 번호).
    fn clips(&self, track: &str) -> Vec<(i64, i64, AssetId)> {
        let seq = self.app().project().sequence().unwrap();
        let track = seq.tracks().find(|t| t.name == track).unwrap();
        track.clips().iter().map(|c| (c.start.0, c.end().0, c.asset)).collect()
    }

    fn press(&mut self, modifiers: Modifiers, key: Key) {
        self.harness.key_press_modifiers(modifiers, key);
        self.steps(3);
    }

    /// 타임라인 위 시퀀스 탭을 누른다.
    fn tab(&mut self, name: &str) {
        self.harness.get_by_role_and_label(Role::Tab, name).click();
        self.steps(3);
    }

    /// 열린 탭의 이름들과 보는 탭.
    fn tabs(&self) -> (Vec<String>, Option<String>) {
        let project = self.app().project();
        let name = |id: &AssetId| project.sequence_by_id(*id).unwrap().name.clone();
        (
            project.open_sequences().iter().map(name).collect(),
            project.active_sequence().as_ref().map(name),
        )
    }

    /// 숫자 칸을 눌러 값을 새로 쓰고 칸에서 나온다.
    fn type_number(&mut self, label: &str, text: &str) {
        self.harness.get_by_role_and_label(Role::SpinButton, label).click();
        self.steps(2);
        self.harness.key_press_modifiers(Modifiers::COMMAND, Key::A);
        self.steps(1);
        self.harness
            .get_by_role_and_label(Role::SpinButton, label)
            .type_text(text);
        self.steps(1);
        self.harness.key_press(Key::Tab);
        self.steps(2);
    }

    fn confirm(&mut self) {
        self.harness.get_by_role_and_label(Role::Button, "확인").click();
        self.steps(3);
    }

    /// 프로그램 모니터에 `frame`이 보일 때까지 그리고, 그 장에 찍힌 원본 프레임 번호를 읽는다.
    fn source_shown_at(&mut self, frame: i64) -> u32 {
        self.seek(frame);
        let started = Instant::now();
        loop {
            if let Some(f) = self
                .app()
                .player_snapshot()
                .and_then(|s| s.frame.as_ref())
                .filter(|f| f.seq_frame.0 == frame)
            {
                return kit::frame_number(&f.rgba, f.width, f.height, 4);
            }
            self.harness.step();
            assert!(
                started.elapsed() < Duration::from_secs(20),
                "frame {frame} never showed"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

#[test]
fn a_new_sequence_opens_in_a_tab_and_holds_another_sequence_as_a_clip() {
    let mut e = editor();
    let first = e.app().project().active_sequence().unwrap();
    assert_eq!(e.tabs(), (vec!["시퀀스 01".to_string()], Some("시퀀스 01".to_string())));

    // ⌘N: 새 시퀀스. 320×180, 30프레임/초로 만들면 탭 끝에 열려 앞에 나온다.
    e.press(Modifiers::COMMAND, Key::N);
    common::check_names(&e.harness);
    e.type_number("프레임 크기 가로", "320");
    e.type_number("프레임 크기 세로", "180");
    e.harness.get_by_role_and_label(Role::ComboBox, "시간 기준").click();
    e.steps(2);
    e.harness.get_by_label("30프레임/초").click();
    e.steps(2);
    e.confirm();
    assert_eq!(e.labels().last(), Some(&"새 시퀀스"));
    assert_eq!(
        e.tabs(),
        (
            vec!["시퀀스 01".to_string(), "시퀀스 02".to_string()],
            Some("시퀀스 02".to_string())
        )
    );
    let seq = e.app().project().sequence().unwrap();
    let output = seq.output();
    assert_eq!((output.width, output.height, seq.duration()), (320, 180, 0));
    assert_eq!((output.frame_rate.num(), output.frame_rate.den()), (30, 1));
    common::check_names(&e.harness);

    // 프로젝트 패널의 "시퀀스 01"을 V1의 처음에 끌어 놓으면 영상·소리 중첩 클립이 된다.
    let item = e
        .harness
        .get_by_role_and_label(Role::ListItem, "시퀀스 01")
        .rect()
        .center();
    let to = e.lane("V1", 0);
    e.harness.hover_at(item);
    e.steps(1);
    e.harness.drag_at(item);
    e.steps(1);
    e.harness.hover_at(item + (to - item) * 0.5);
    e.steps(1);
    e.harness.hover_at(to);
    e.steps(1);
    e.harness.drop_at(to);
    e.steps(3);
    assert_eq!(e.labels().last(), Some(&"클립 놓기"));
    assert_eq!(e.clips("V1"), [(0, 360, first)]);
    assert_eq!(e.clips("A1"), [(0, 360, first)]);
    assert_eq!(e.source_shown_at(60), 60);

    // 첫 시퀀스로 가서 앞 100프레임을 리플 삭제하면, 돌아왔을 때 중첩 클립에 그 결과가 보인다.
    e.tab("시퀀스 01");
    assert_eq!(e.tabs().1.as_deref(), Some("시퀀스 01"));
    e.seek(100);
    e.press(Modifiers::COMMAND, Key::K);
    let head = e.lane("V1", 50);
    e.click(head);
    e.press(Modifiers::SHIFT, Key::Delete);
    assert_eq!(e.clips("V1").len(), 1);
    assert_eq!(e.app().project().duration(), 260);
    e.tab("시퀀스 02");
    assert_eq!(e.clips("V1"), [(0, 360, first)]);
    assert_eq!(e.source_shown_at(60), 160);

    // 보는 탭의 ×로 닫으면 남은 탭으로 가고, 프로젝트 패널에서 두 번 누르면 다시 열린다.
    e.harness.get_by_role_and_label(Role::Button, "시퀀스 닫기").click();
    e.steps(3);
    assert_eq!(e.tabs(), (vec!["시퀀스 01".to_string()], Some("시퀀스 01".to_string())));
    common::double_click_item(&mut e.harness, "시퀀스 02");
    e.steps(2);
    assert_eq!(e.tabs().1.as_deref(), Some("시퀀스 02"));
}

#[test]
fn nesting_moves_clips_into_a_sequence_that_opens_on_a_double_click() {
    let mut e = editor();
    let first = e.app().project().active_sequence().unwrap();
    let file = e.clips("V1")[0].2;
    // 120에서 나누고 뒤 조각을 고른다.
    e.seek(120);
    e.press(Modifiers::COMMAND, Key::K);
    let tail = e.lane("V1", 200);
    e.click(tail);

    // ⌥G: 중첩. 이름 칸에는 다음 이름이 들어 있다.
    e.press(Modifiers::ALT, Key::G);
    common::check_names(&e.harness);
    e.harness.get_by_role_and_label(Role::TextInput, "중첩 시퀀스 이름");
    e.confirm();
    assert_eq!(e.labels().last(), Some(&"중첩"));
    let nested = e.app().project().sequences().last().unwrap().id();
    assert_eq!(e.app().project().sequences().last().unwrap().name, "중첩 시퀀스 01");
    assert_eq!(e.clips("V1"), [(0, 120, file), (120, 360, nested)]);
    assert_eq!(e.clips("A1"), [(0, 120, file), (120, 360, nested)]);
    assert_eq!(e.tabs().1.as_deref(), Some("시퀀스 01"), "the parent stays in front");
    // 프로젝트 패널에 새 시퀀스가 생기고, 화면은 그대로다(원본 200).
    e.harness.get_by_role_and_label(Role::ListItem, "중첩 시퀀스 01");
    assert_eq!(e.source_shown_at(200), 200);
    // 프레임 일치(F)는 그 시퀀스를 소스 모니터에 같은 자리(200 → 80)로 연다.
    e.press(Modifiers::NONE, Key::F);
    assert_eq!(e.app().source_monitor(), Some((nested, 80)));

    // 중첩 클립을 두 번 누르면 그 시퀀스가 탭으로 열리고 재생 헤드는 보던 자리(200 → 80)로 간다.
    let clip = e.lane("V1", 200);
    common::double_click(&mut e.harness, clip);
    e.steps(2);
    let project = e.app().project();
    assert_eq!(project.open_sequences(), [first, nested]);
    assert_eq!(project.active_sequence(), Some(nested));
    assert_eq!(project.playhead(), SeqFrame(80));
    assert_eq!(e.clips("V1"), [(0, 240, file)]);
    assert_eq!(e.source_shown_at(80), 200);
    common::check_names(&e.harness);
}

impl Editor {
    /// 프로젝트 패널 항목을 오른쪽 단추로 눌러 메뉴를 열고 `item`을 누른다.
    fn item_menu(&mut self, name: &str, item: &str) {
        use eframe::egui::{Event, PointerButton};
        let rect = self.harness.get_by_role_and_label(Role::ListItem, name).rect();
        let p = Pos2::new(rect.left() + 40.0, rect.center().y);
        let button = |pressed| Event::PointerButton {
            pos: p,
            button: PointerButton::Secondary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        self.harness.hover_at(p);
        self.steps(1);
        self.harness.event(button(true));
        self.steps(1);
        self.harness.event(button(false));
        self.steps(3);
        common::check_names(&self.harness);
        self.screenshot("item-menu");
        self.harness.get_by_role_and_label(Role::Button, item).click();
        self.steps(3);
    }

    /// `KATARINA_UI_SCREENSHOTS`가 있으면 창을 그려 `ui-screenshots/sequences-{name}.png`로 남긴다.
    fn screenshot(&mut self, name: &str) {
        if std::env::var_os("KATARINA_UI_SCREENSHOTS").is_some() {
            let shots = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("ui-screenshots");
            std::fs::create_dir_all(&shots).unwrap();
            self.harness
                .render()
                .unwrap()
                .save(shots.join(format!("sequences-{name}.png")))
                .unwrap();
        }
    }

    fn sequence_names(&self) -> Vec<String> {
        self.app().project().sequences().map(|s| s.name.clone()).collect()
    }

    /// 프로젝트 패널 항목(이름)을 끌어 `to`에 놓는다.
    fn drag_item(&mut self, name: &str, to: Pos2) {
        let rect = self.harness.get_by_role_and_label(Role::ListItem, name).rect();
        let from = Pos2::new(rect.left() + 40.0, rect.center().y);
        self.harness.hover_at(from);
        self.steps(1);
        self.harness.drag_at(from);
        self.steps(1);
        self.harness.hover_at(from + eframe::egui::vec2(12.0, 12.0));
        self.steps(1);
        self.harness.hover_at(to);
        self.steps(1);
        self.screenshot("bin-drop");
        self.harness.drop_at(to);
        self.steps(3);
    }

    /// 창 안 메뉴 막대에서 메뉴를 열고 항목을 고른다(항목 이름 뒤에는 단축키가 붙을 수 있다).
    fn menu(&mut self, path: &[&str]) {
        for name in path {
            let with_shortcut = format!("{name} ");
            let label = |node: &egui_kittest::Node<'_>| node.accesskit_node().label().unwrap_or_default();
            let exact = self.harness.get_all_by_role(Role::Button).find(|n| label(n) == *name);
            exact
                .or_else(|| {
                    self.harness
                        .get_all_by_role(Role::Button)
                        .find(|n| label(n).starts_with(&with_shortcut))
                })
                .unwrap_or_else(|| panic!("no menu item {name:?}"))
                .click();
            self.steps(2);
        }
    }

    /// 프로젝트 패널 항목(이름)의 가운데.
    fn item_center(&self, name: &str) -> Pos2 {
        self.harness.get_by_role_and_label(Role::ListItem, name).rect().center()
    }

    fn shows_item(&self, name: &str) -> bool {
        self.harness.query_by_role_and_label(Role::ListItem, name).is_some()
    }

    /// 이름 바꾸기 창에 새 이름을 쓰고 Enter.
    fn rename_to(&mut self, name: &str) {
        self.harness.key_press_modifiers(Modifiers::COMMAND, Key::A);
        self.steps(1);
        self.harness
            .get_by_role_and_label(Role::TextInput, "이름")
            .type_text(name);
        self.steps(1);
        self.harness.key_press(Key::Enter);
        self.steps(3);
    }
}

#[test]
fn project_items_are_renamed_duplicated_and_cleared_and_a_subsequence_opens_in_the_source_monitor() {
    let mut e = editor();
    let first = e.app().project().active_sequence().unwrap();
    // ⇧U: 고른 클립(연결된 소리와 함께)의 하위 시퀀스. 소스 모니터에 열리고 타임라인은 그대로다.
    e.press(Modifiers::SHIFT, Key::U);
    assert_eq!(e.labels().last(), Some(&"하위 시퀀스 만들기"));
    assert_eq!(e.sequence_names(), ["시퀀스 01", "시퀀스 01_Sub_01"]);
    let sub = e.app().project().sequences().last().unwrap().clone();
    assert_eq!(sub.duration(), 360);
    assert_eq!(sub.clips().count(), 2);
    assert_eq!(e.app().project().active_sequence(), Some(first));
    assert_eq!(e.app().source_monitor().map(|s| s.0), Some(sub.id()));

    // 이름 바꾸기…: 이름 칸에 지금 이름이 있다.
    e.item_menu("시퀀스 01_Sub_01", "이름 바꾸기…");
    let field = e.harness.get_by_role_and_label(Role::TextInput, "이름");
    assert_eq!(field.value().as_deref(), Some("시퀀스 01_Sub_01"));
    e.harness.key_press_modifiers(Modifiers::COMMAND, Key::A);
    e.steps(1);
    e.harness
        .get_by_role_and_label(Role::TextInput, "이름")
        .type_text("하이라이트");
    e.steps(1);
    e.harness.key_press(Key::Enter);
    e.steps(3);
    assert_eq!(e.labels().last(), Some(&"이름 바꾸기"));
    assert_eq!(e.sequence_names(), ["시퀀스 01", "하이라이트"]);

    // 복제: 사본이 생기고 그것을 고른다.
    e.item_menu("하이라이트", "복제");
    assert_eq!(e.labels().last(), Some(&"복제"));
    assert_eq!(e.sequence_names(), ["시퀀스 01", "하이라이트", "하이라이트 복사본"]);

    // 쓰이지 않는 항목은 Delete로 바로 지운다(프로젝트 패널에 포커스가 있을 때). 사본이 골라져 있다.
    e.press(Modifiers::NONE, Key::Delete);
    assert_eq!(e.labels().last(), Some(&"지우기"));
    assert_eq!(e.sequence_names(), ["시퀀스 01", "하이라이트"]);
    // 타임라인의 클립은 그대로다.
    assert_eq!(e.clips("V1").len(), 1);

    // 시퀀스가 쓰는 원본은 먼저 묻는다. 취소하면 그대로다.
    let steps = e.labels().len();
    e.item_menu("원본.mp4", "지우기");
    common::check_names(&e.harness);
    assert!(e.harness.query_by_label("시퀀스에서 사용 중인 항목입니다").is_some());
    e.screenshot("clear-used");
    e.harness.get_by_role_and_label(Role::Button, "취소").click();
    e.steps(3);
    assert_eq!(e.labels().len(), steps);
    // 지우면 모든 시퀀스에서 그 클립이 빠지고, 비게 된 하위 시퀀스는 소스 모니터에서 닫힌다.
    e.item_menu("원본.mp4", "지우기");
    e.harness.get_by_role_and_label(Role::Button, "지우기").click();
    e.steps(3);
    assert!(e.app().project().assets().is_empty());
    assert!(e.app().project().sequences().all(|s| s.clips().next().is_none()));
    assert_eq!(e.app().source_monitor(), None);
    // ⌘Z로 돌아온다.
    e.press(Modifiers::COMMAND, Key::Z);
    assert_eq!(e.app().project().assets().len(), 1);
    assert_eq!(e.clips("V1").len(), 1);
}

#[test]
fn bins_hold_project_items_open_in_place_and_clear_with_their_contents() {
    let mut e = editor();
    let file = e.app().project().assets()[0].id;
    // ⌘B: 새 빈을 만들고 바로 이름 바꾸기 창이 열린다.
    e.press(Modifiers::COMMAND, Key::B);
    assert_eq!(e.labels().last(), Some(&"새 빈"));
    let field = e.harness.get_by_role_and_label(Role::TextInput, "이름");
    assert_eq!(field.value().as_deref(), Some("새 빈"));
    e.rename_to("촬영본");
    let shoot = e.app().project().bins()[0].id;
    assert_eq!(e.app().project().bins()[0].name, "촬영본");

    // 원본을 빈에 끌어 놓으면 빈으로 옮겨지고 맨 위에서는 보이지 않는다.
    let to = e.item_center("촬영본");
    e.drag_item("원본.mp4", to);
    assert_eq!(e.labels().last(), Some(&"빈으로 이동"));
    assert_eq!(e.app().project().bin_of(file), Some(shoot));
    assert!(!e.shows_item("원본.mp4"));
    // 끌면서 고른 원본은 이제 보이지 않으니 프로젝트 패널의 Delete가 지우지 않는다(묻지도 않고, 타임라인의 선택도
    // 지우지 않는다).
    e.press(Modifiers::SHIFT, Key::Num1);
    e.press(Modifiers::NONE, Key::Delete);
    assert!(e.app().project().asset(file).is_some());
    assert!(e.harness.query_by_label("시퀀스에서 사용 중인 항목입니다").is_none());
    assert_eq!(e.labels().last(), Some(&"빈으로 이동"));

    // 두 번 누르면 그 자리에서 빈 안을 본다. 위에 경로가 보인다.
    common::double_click_item(&mut e.harness, "촬영본");
    assert_eq!(e.app().project().shown_bin(), Some(shoot));
    assert!(e.shows_item("원본.mp4"));
    assert!(e.harness.query_by_label("제목 없음 / 촬영본").is_some());

    // 아래 도구줄의 새 빈: 보는 빈 안에 생긴다. 이름은 그대로 둔다.
    e.harness.get_by_role_and_label(Role::Button, "새 빈").click();
    e.steps(3);
    e.harness.key_press(Key::Enter);
    e.steps(3);
    let inner = e.app().project().bins()[1].id;
    assert_eq!(e.app().project().bin_of(inner), Some(shoot));
    let to = e.item_center("새 빈");
    e.drag_item("원본.mp4", to);
    assert_eq!(e.app().project().bin_of(file), Some(inner));
    assert!(!e.shows_item("원본.mp4"));

    // 검색은 그 아래 빈들까지 찾는다.
    e.harness.get_by_role_and_label(Role::TextInput, "검색").focus();
    e.steps(1);
    e.harness
        .get_by_role_and_label(Role::TextInput, "검색")
        .type_text("원본");
    e.steps(3);
    assert!(e.shows_item("원본.mp4"));
    e.screenshot("bin-search");
    e.harness.key_press_modifiers(Modifiers::COMMAND, Key::A);
    e.harness.key_press(Key::Backspace);
    e.steps(3);
    assert!(!e.shows_item("원본.mp4"));

    // 한 단계 위로 단추에 놓으면 한 단계 위(촬영본)로 옮긴다.
    common::double_click_item(&mut e.harness, "새 빈");
    assert!(e.harness.query_by_label("제목 없음 / 촬영본 / 새 빈").is_some());
    let up = e
        .harness
        .get_by_role_and_label(Role::Button, "한 단계 위로")
        .rect()
        .center();
    e.drag_item("원본.mp4", up);
    assert_eq!(e.app().project().bin_of(file), Some(shoot));
    e.screenshot("bin-inner");
    for _ in 0..2 {
        e.harness.get_by_role_and_label(Role::Button, "한 단계 위로").click();
        e.steps(3);
    }
    assert_eq!(e.app().project().shown_bin(), None);
    assert!(e.shows_item("촬영본") && !e.shows_item("새 빈"));

    // 빈을 지우면 안의 것도 지워진다. 시퀀스가 안의 원본을 쓰므로 먼저 묻는다.
    e.item_menu("촬영본", "지우기");
    assert!(e.harness.query_by_label("시퀀스에서 사용 중인 항목입니다").is_some());
    e.harness.get_by_role_and_label(Role::Button, "지우기").click();
    e.steps(3);
    assert!(e.app().project().bins().is_empty());
    assert!(e.app().project().assets().is_empty());
    assert_eq!(e.clips("V1").len(), 0);
    e.press(Modifiers::COMMAND, Key::Z);
    assert_eq!(e.app().project().bins().len(), 2);
    assert_eq!(e.app().project().bin_of(file), Some(shoot));
    assert_eq!(e.clips("V1").len(), 1);
}

#[test]
fn new_synthetic_items_are_placed_like_footage_and_a_matte_asks_for_its_colour() {
    let mut e = editor();

    // 파일 ▸ 새로 만들기 ▸ 조정 레이어…: 바로 생겨 골라지고, V2에 놓으면 V1의 클립 위에 층으로 그린다.
    e.menu(&["파일", "새로 만들기", "조정 레이어…"]);
    assert_eq!(e.labels().last(), Some(&"새 조정 레이어"));
    let adjustment = e.app().project().synthetic_items()[0].clone();
    assert_eq!((adjustment.width, adjustment.height), (320, 180));
    assert!(e.shows_item("조정 레이어"));
    let to = e.lane("V2", 30);
    e.drag_item("조정 레이어", to);
    assert_eq!(e.labels().last(), Some(&"클립 놓기"));
    let placed = e.clips("V2");
    assert_eq!((placed.len(), placed[0].2), (1, adjustment.id));
    assert_eq!(placed[0].1 - placed[0].0, 150, "five seconds at 30 fps");
    let plan = e.app().project().render_plan().unwrap();
    let at = plan.frame_at(SeqFrame(placed[0].0 + 10)).unwrap();
    assert_eq!(plan.stacks[at.stack.unwrap()].layers.len(), 2);

    // 색상 매트…: 색·이름·크기·길이를 묻는다.
    e.menu(&["파일", "새로 만들기", "색상 매트…"]);
    e.steps(2);
    assert!(e.harness.query_by_label("새 색상 매트").is_some());
    e.harness.get_by_role_and_label(Role::TextInput, "이름").focus();
    e.steps(1);
    e.harness.key_press_modifiers(Modifiers::COMMAND, Key::A);
    e.harness
        .get_by_role_and_label(Role::TextInput, "이름")
        .type_text("배경");
    e.steps(1);
    e.type_number("가로", "640");
    e.type_number("길이", "2");
    e.screenshot("color-matte");
    e.confirm();
    e.steps(3);
    assert_eq!(e.labels().last(), Some(&"새 색상 매트"));
    let matte = e.app().project().synthetic_items().last().unwrap().clone();
    assert_eq!(matte.name, "배경");
    assert_eq!((matte.width, matte.height, matte.frames), (640, 180, 60));
    assert_eq!(matte.kind, katarina_core::Synthetic::ColorMatte { color: [0, 0, 0] });
    assert!(e.shows_item("배경"));

    // 두 번 누르면 색상 매트 색상 창이 열린다(바꾸지 않고 확인하면 편집이 없다).
    common::double_click_item(&mut e.harness, "배경");
    e.steps(3);
    assert!(e.harness.query_by_label("색상 매트 색상").is_some());
    let edits = e.labels().len();
    e.confirm();
    e.steps(3);
    assert!(e.harness.query_by_label("색상 매트 색상").is_none());
    assert_eq!(e.labels().len(), edits);

    // 블랙 비디오·투명 비디오도 바로 생긴다.
    e.menu(&["파일", "새로 만들기", "블랙 비디오…"]);
    e.menu(&["파일", "새로 만들기", "투명 비디오…"]);
    assert!(e.shows_item("블랙 비디오") && e.shows_item("투명 비디오"));

    // 컬러 바 및 톤·범용 카운트다운 리더는 소리도 있어 놓으면 오디오 트랙에도 놓인다.
    e.menu(&["파일", "새로 만들기", "컬러 바 및 톤…"]);
    let bars = e.app().project().synthetic_items().last().unwrap().clone();
    assert_eq!(bars.kind, katarina_core::Synthetic::BarsAndTone);
    // 이름 순으로 아래에 있어 검색으로 걸러 끌어 놓는다.
    e.harness.get_by_role_and_label(Role::TextInput, "검색").focus();
    e.steps(1);
    e.harness
        .get_by_role_and_label(Role::TextInput, "검색")
        .type_text("컬러");
    e.steps(3);
    let to = e.lane("V2", 200);
    e.drag_item("컬러 바 및 톤", to);
    assert_eq!(e.labels().last(), Some(&"클립 놓기"));
    assert!(e.clips("V2").iter().any(|c| c.2 == bars.id));
    let seq = e.app().project().sequence().unwrap();
    assert!(
        seq.audio_tracks()
            .iter()
            .flat_map(|t| t.clips())
            .any(|c| c.asset == bars.id),
        "the tone goes to an audio track"
    );
    e.harness.get_by_role_and_label(Role::TextInput, "검색").focus();
    e.steps(1);
    e.harness.key_press_modifiers(Modifiers::COMMAND, Key::A);
    e.harness.key_press(Key::Backspace);
    e.steps(3);
    e.menu(&["파일", "새로 만들기", "범용 카운트다운 리더…"]);
    assert_eq!(e.labels().last(), Some(&"새 범용 카운트다운 리더"));
    assert!(e.shows_item("범용 카운트다운 리더"));
    e.screenshot("synthetic-items");
}
