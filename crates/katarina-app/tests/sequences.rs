//! 시퀀스 여러 개와 중첩을 실제 앱으로: 새 시퀀스(⌘N)가 탭으로 열리고, 프로젝트 패널의 시퀀스를 끌어
//! 놓으면 중첩 클립이 되며, 중첩…(⌥G)은 고른 클립을 새 시퀀스로 옮긴다. 프로그램 모니터에는 안에 놓인
//! 시퀀스의 편집 결과가 보인다.

mod common;

use std::time::{Duration, Instant};

use eframe::egui::{Key, Modifiers, Pos2, Role};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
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
