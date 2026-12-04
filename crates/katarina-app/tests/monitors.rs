//! 소스 모니터와 프로그램 모니터를 실제 앱 코드로 써 본다. 규칙은 FilmCraft와 같다.
//!
//! 두 번 눌러 소스 모니터에 열기, 포커스에 따라 나뉘는 재생·이동·표시, 원본 표시 구간의
//! 삽입·덮어쓰기(시퀀스 시작 표시가 있으면 거기에), 시퀀스 표시로 구간 삭제, 소스 모니터에서
//! 타임라인으로 끌어 놓기.

mod common;

use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use eframe::egui::{Key, Modifiers};
use egui_kittest::Harness;
use katarina_app::dock::Panel;
use katarina_app::{KatarinaApp, Services};
use katarina_core::{FrameRate, Marks, SeqFrame};
use katarina_testkit::{self as kit, ClipSpec};

struct Editor {
    harness: Harness<'static, KatarinaApp>,
    _dir: tempfile::TempDir,
}

/// 12초 영상으로 시퀀스를 만들고 3초짜리 "카페.mp4"를 프로젝트에 더한 편집 화면.
fn editor() -> Editor {
    let dir = tempfile::tempdir().unwrap();
    let tools = kit::tools();
    let source = dir.path().join("원본.mp4");
    kit::make_clip(&tools, &source, &ClipSpec::standard());
    let cafe = dir.path().join("카페.mp4");
    kit::make_clip(
        &tools,
        &cafe,
        &ClipSpec {
            frames: 90,
            ..ClipSpec::standard()
        },
    );
    let imports: Rc<RefCell<VecDeque<PathBuf>>> = Rc::new(RefCell::new(VecDeque::from([source, cafe])));
    let services = Services {
        pick_import: Box::new(move || imports.borrow_mut().pop_front()),
        ..common::services()
    };
    let mut harness = common::harness(services);
    harness.step();
    for count in [1, 2] {
        harness.key_press_modifiers(Modifiers::COMMAND, Key::I);
        let started = Instant::now();
        while harness.state().project().assets().len() != count {
            harness.step();
            assert!(started.elapsed() < Duration::from_secs(20), "import {count}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    harness.step();
    Editor { harness, _dir: dir }
}

fn fps30() -> FrameRate {
    FrameRate::new(30, 1).unwrap()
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

    fn press(&mut self, key: Key) {
        self.harness.key_press(key);
        self.steps(2);
    }

    fn chord(&mut self, modifiers: Modifiers, key: Key) {
        self.harness.key_press_modifiers(modifiers, key);
        self.steps(2);
    }

    fn source_position(&self) -> i64 {
        self.app().source_monitor().unwrap().1
    }

    /// 소스 모니터가 `frame`을 보여 줄 때까지 기다린다.
    fn wait_source(&mut self, frame: i64) {
        let started = Instant::now();
        while self.source_position() != frame {
            self.harness.step();
            assert!(
                started.elapsed() < Duration::from_secs(20),
                "source at {}",
                self.source_position()
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn lane(&self, name: &str) -> Vec<(i64, i64, i64)> {
        let seq = self.app().project().sequence().unwrap();
        let track = seq.tracks().find(|t| t.name == name).unwrap();
        track
            .clips()
            .iter()
            .map(|c| (c.start.0, c.end().0, fps30().tick_to_frame(c.source_in)))
            .collect()
    }

    fn click(&mut self, p: eframe::egui::Pos2) {
        self.harness.hover_at(p);
        self.steps(1);
        self.harness.drag_at(p);
        self.steps(1);
        self.harness.drop_at(p);
        self.steps(2);
    }

    /// `from`에서 눌러 `to`까지 끌고 놓는다.
    fn drag(&mut self, from: eframe::egui::Pos2, to: eframe::egui::Pos2) {
        self.harness.hover_at(from);
        self.steps(1);
        self.harness.drag_at(from);
        self.steps(1);
        self.harness.hover_at(from + (to - from) * 0.5);
        self.steps(1);
        self.harness.hover_at(to);
        self.steps(1);
        self.harness.drop_at(to);
        self.steps(2);
    }

    /// 타임라인 트랙 줄에서 프레임 경계 `frame`.
    fn lane_edge(&self, track: &str, frame: i64) -> eframe::egui::Pos2 {
        let seq = self.app().project().sequence().unwrap();
        self.app().timeline().edge_point(seq, track, frame).unwrap()
    }

    /// 눈금자를 눌러 시퀀스 재생 헤드를 옮긴다(타임라인에 포커스가 간다).
    fn seek_sequence(&mut self, frame: i64) {
        let p = self.app().timeline().ruler_point(frame).unwrap();
        self.click(p);
        assert_eq!(self.app().project().playhead(), SeqFrame(frame));
    }
}

#[test]
fn source_marks_go_into_the_sequence() {
    let mut e = editor();
    let cafe = e.app().project().assets()[1].id;
    assert!(e.app().source_monitor().is_none());
    assert_eq!(e.app().project().duration(), 360);

    // 두 번 누르면 소스 모니터에 열리고 포커스가 간다.
    common::double_click_item(&mut e.harness, "카페.mp4");
    assert_eq!(e.app().focused_panel(), Some(Panel::Source));
    e.wait_source(0);
    assert_eq!(e.app().source_monitor().unwrap().0, cafe);

    // 소스에 포커스가 있으면 → 와 I·O가 소스에 쓰인다. 시퀀스 재생 헤드는 그대로다.
    for _ in 0..10 {
        e.press(Key::ArrowRight);
    }
    e.wait_source(10);
    e.press(Key::I);
    e.chord(Modifiers::SHIFT, Key::ArrowRight);
    e.chord(Modifiers::SHIFT, Key::ArrowRight);
    e.chord(Modifiers::SHIFT, Key::ArrowRight);
    e.chord(Modifiers::SHIFT, Key::ArrowRight);
    e.wait_source(30);
    e.press(Key::O);
    assert_eq!(
        e.app().project().source_marks(cafe),
        Marks {
            mark_in: Some(fps30().frame_to_tick(10)),
            mark_out: Some(fps30().frame_to_tick(30)),
        }
    );
    assert_eq!(e.app().project().playhead(), SeqFrame(0));
    assert_eq!(e.app().project().history().last().unwrap().label, "표시");
    // ⇧I는 시작 표시로 간다.
    e.chord(Modifiers::SHIFT, Key::I);
    e.wait_source(10);

    // ,(삽입)는 표시 구간(21프레임)을 시퀀스 재생 헤드에 넣고, 재생 헤드는 그 끝으로 간다.
    e.press(Key::Comma);
    assert_eq!(e.lane("V1")[0], (0, 21, 10));
    assert_eq!(e.lane("A1")[0], (0, 21, 10));
    assert_eq!(e.app().project().duration(), 381);
    assert_eq!(e.app().project().playhead(), SeqFrame(21));
    assert_eq!(e.app().project().selection().len(), 2, "the new clips are selected");

    // 타임라인을 누르면 포커스가 타임라인으로 가고, I·O는 시퀀스에 쓰인다.
    e.seek_sequence(100);
    assert_ne!(e.app().focused_panel(), Some(Panel::Source));
    e.press(Key::I);
    e.seek_sequence(160);
    e.press(Key::O);
    assert_eq!(
        e.app().project().sequence_marks(),
        Marks {
            mark_in: Some(SeqFrame(100)),
            mark_out: Some(SeqFrame(160)),
        }
    );
    if std::env::var_os("KATARINA_UI_SCREENSHOTS").is_some() {
        let shots = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("ui-screenshots");
        std::fs::create_dir_all(&shots).unwrap();
        e.harness.render().unwrap().save(shots.join("monitors.png")).unwrap();
    }
    // .(덮어쓰기)는 시퀀스 시작 표시에 놓는다(3점 편집).
    e.press(Key::Period);
    let v1 = e.lane("V1");
    assert!(v1.contains(&(100, 121, 10)), "{v1:?}");
    assert_eq!(e.app().project().playhead(), SeqFrame(121));
    e.chord(Modifiers::COMMAND, Key::Z);

    // '(구간 삭제, 간격 닫기)는 [100, 161)을 지우고 표시를 지운 뒤 재생 헤드를 100에 둔다.
    let before = e.app().project().duration();
    e.press(Key::Quote);
    assert_eq!(e.app().project().duration(), before - 61);
    assert!(e.app().project().sequence_marks().is_empty());
    assert_eq!(e.app().project().playhead(), SeqFrame(100));
    e.chord(Modifiers::COMMAND, Key::Z);
    // ;(구간 삭제, 간격 유지)는 길이를 바꾸지 않는다.
    e.press(Key::Semicolon);
    assert_eq!(e.app().project().duration(), before);
    assert!(e.lane("V1").iter().all(|(s, end, _)| *end <= 100 || *s >= 161));
    // ⌘⇧X는 시퀀스 표시를 모두 지운다.
    e.chord(Modifiers::COMMAND | Modifiers::SHIFT, Key::X);
    assert!(e.app().project().sequence_marks().is_empty());
    // 표시가 없으면 구간 삭제는 알리기만 한다.
    e.press(Key::Quote);
    assert_eq!(e.app().project().duration(), before);
    assert!(e.app().message().unwrap().text.contains("표시"));
    common::check_names(&e.harness);
}

#[test]
fn space_plays_the_focused_monitor_and_timeline_clips_open_in_the_source() {
    let mut e = editor();
    // 타임라인 클립을 두 번 누르면 재생 헤드 아래 프레임으로 소스 모니터에 열린다.
    e.seek_sequence(75);
    let p = e.app().timeline().track_point(200).unwrap();
    common::double_click(&mut e.harness, p);
    assert_eq!(e.app().focused_panel(), Some(Panel::Source));
    let movie = e.app().project().assets()[0].id;
    assert_eq!(e.app().source_monitor().unwrap().0, movie);
    e.wait_source(75);

    // 소스에 포커스가 있으면 Space는 소스를 재생한다.
    e.press(Key::Space);
    let started = Instant::now();
    while e.source_position() < 85 {
        e.harness.step();
        assert!(started.elapsed() < Duration::from_secs(20), "the source did not play");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(e.app().project().playhead(), SeqFrame(75), "the sequence stays");
    e.press(Key::Space);

    // 타임라인을 누른 뒤 Space는 시퀀스를 재생하고, 소스는 멈춰 있다.
    e.seek_sequence(10);
    let stopped = e.source_position();
    e.press(Key::Space);
    let started = Instant::now();
    while e.app().project().playhead().0 < 20 {
        e.harness.step();
        assert!(started.elapsed() < Duration::from_secs(20), "the sequence did not play");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(e.source_position(), stopped);
    e.press(Key::Space);
    common::check_names(&e.harness);
}

#[test]
fn j_k_l_shuttle_the_focused_monitor() {
    let mut e = editor();
    e.seek_sequence(200);
    let speed = |e: &Editor| {
        let s = e.app().player_snapshot().unwrap();
        s.playing.then_some(s.speed)
    };
    // J는 거꾸로, 다시 누르면 2배. 위치가 줄어든다.
    e.press(Key::J);
    assert_eq!(speed(&e), Some(-1.0));
    e.press(Key::J);
    assert_eq!(speed(&e), Some(-2.0));
    let started = Instant::now();
    while e.app().project().playhead().0 > 150 {
        e.harness.step();
        assert!(started.elapsed() < Duration::from_secs(20), "reverse did not move");
        std::thread::sleep(Duration::from_millis(5));
    }
    // K는 멈춘다.
    e.press(Key::K);
    assert_eq!(speed(&e), None);
    // L은 앞으로, 두 번이면 2배, 여덟 배에서 더 빨라지지 않는다.
    for expected in [1.0, 2.0, 4.0, 8.0, 8.0] {
        e.press(Key::L);
        assert_eq!(speed(&e), Some(expected));
    }
    // ⇧L·⇧J는 0.25배.
    e.chord(Modifiers::SHIFT, Key::L);
    assert_eq!(speed(&e), Some(0.25));
    e.chord(Modifiers::SHIFT, Key::J);
    assert_eq!(speed(&e), Some(-0.25));
    e.press(Key::K);
    assert_eq!(speed(&e), None);
}

#[test]
fn the_source_monitor_drags_its_marked_range_onto_the_timeline() {
    use egui_kittest::kittest::Queryable;
    let mut e = editor();
    common::double_click_item(&mut e.harness, "카페.mp4");
    e.wait_source(0);
    for _ in 0..10 {
        e.press(Key::ArrowRight);
    }
    e.wait_source(10);
    e.press(Key::I);
    for _ in 0..4 {
        e.chord(Modifiers::SHIFT, Key::ArrowRight);
    }
    e.wait_source(30);
    e.press(Key::O);

    // 화면을 끌면 표시한 구간(10~30프레임)의 비디오와 오디오가 놓인 트랙과 시점에 들어간다.
    let picture = e.harness.get_by_label("화면을 끌어 타임라인에 놓기").rect().center();
    let to = e.lane_edge("V2", 60);
    e.drag(picture, to);
    assert_eq!(e.lane("V2"), [(60, 81, 10)]);
    assert_eq!(e.lane("A2"), [(60, 81, 10)]);

    // 오디오만 끌면 비디오 트랙 위에는 놓이지 않고, 오디오 트랙에는 오디오만 놓인다.
    let audio_only = e
        .harness
        .get_by_role_and_label(eframe::egui::Role::Button, "오디오만 끌기")
        .rect()
        .center();
    let steps = e.app().project().history().len();
    let to = e.lane_edge("V2", 200);
    e.drag(audio_only, to);
    assert_eq!(e.app().project().history().len(), steps);
    let to = e.lane_edge("A1", 200);
    e.drag(audio_only, to);
    assert_eq!(e.lane("A1"), [(0, 200, 0), (200, 221, 10), (221, 360, 221)]);
    assert_eq!(e.lane("V1"), [(0, 360, 0)]);
}
