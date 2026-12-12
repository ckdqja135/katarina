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
    /// 메뉴 단추를 차례로 누른다(이름 뒤에 단축키가 붙을 수 있다).
    fn menu(&mut self, path: &[&str]) {
        use egui_kittest::kittest::{NodeT, Queryable};
        for name in path {
            let with_shortcut = format!("{name} ");
            let label = |node: &egui_kittest::Node<'_>| node.accesskit_node().label().unwrap_or_default();
            self.harness
                .get_all_by_role(eframe::egui::Role::Button)
                .find(|n| label(n) == *name || label(n).starts_with(&with_shortcut))
                .unwrap_or_else(|| panic!("no menu item {name:?}"))
                .click();
            self.steps(2);
        }
    }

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
fn split_marks_make_j_and_l_cuts_from_the_source_and_are_found_again() {
    let mut e = editor();
    let cafe = e.app().project().assets()[1].id;
    common::double_click_item(&mut e.harness, "카페.mp4");
    e.wait_source(0);
    // 소스: 시작 10, 끝 30, 오디오 입력 5(소리가 영상보다 5프레임 먼저 시작하는 J 컷).
    for (frame, key) in [(10, Key::I), (30, Key::O)] {
        while e.source_position() < frame {
            e.press(Key::ArrowRight);
        }
        e.wait_source(frame);
        e.press(key);
    }
    e.chord(Modifiers::SHIFT, Key::I);
    e.wait_source(10);
    for _ in 0..5 {
        e.press(Key::ArrowLeft);
    }
    e.wait_source(5);
    e.menu(&["마커", "분할 표시", "오디오 입력"]);
    assert_eq!(
        e.app().project().source_split(cafe).audio_in,
        Some(fps30().frame_to_tick(5))
    );
    // ,(삽입): 영상 [10, 31)은 5에, 소리 [5, 31)은 0에 놓이고 재생 헤드는 그 끝(26)으로 간다.
    e.press(Key::Comma);
    assert_eq!(e.lane("V1")[0], (5, 26, 10));
    assert_eq!(e.lane("A1")[0], (0, 26, 5));
    assert_eq!(e.app().project().playhead(), SeqFrame(26));

    // 시퀀스: 비디오 출력 분할 표시를 찍고, 다른 곳에서 분할 지점으로 이동하면 그리로 간다.
    e.seek_sequence(100);
    e.menu(&["마커", "분할 표시", "비디오 출력"]);
    assert_eq!(
        e.app().project().sequence().unwrap().split_marks().video_out,
        Some(SeqFrame(100))
    );
    e.seek_sequence(40);
    e.menu(&["마커", "분할 지점으로 이동", "비디오 출력"]);
    assert_eq!(e.app().project().playhead(), SeqFrame(100));
    // 보통 끝 표시를 찍으면 끝 분할 표시는 지워진다.
    e.press(Key::O);
    assert!(e.app().project().sequence().unwrap().split_marks().is_empty());
    common::check_names(&e.harness);
}

#[test]
fn guides_come_off_the_rulers_move_and_go_back_onto_them() {
    use egui_kittest::kittest::Queryable;
    let mut e = editor();
    let guides = |e: &Editor| e.app().program_monitor().guides().list.clone();
    e.menu(&["보기", "눈금자 표시"]);
    let pic = e.app().program_monitor().picture_rect().unwrap();
    // 320×180 시퀀스: 화면 픽셀 하나의 크기.
    let k = pic.width() / 320.0;
    let top = e.harness.get_by_label("위 눈금자").rect();
    // 위 눈금자에서 화면으로 끌면 가로 안내선이 그 높이(픽셀)에 생긴다.
    let to = pic.center();
    e.drag(eframe::egui::pos2(to.x, top.center().y), to);
    let made = guides(&e);
    assert_eq!(made.len(), 1);
    assert!(!made[0].vertical);
    assert!((made[0].position - 90).abs() <= 1, "{made:?}");
    // 안내선 추가…: 처음 값은 화면 가운데 세로선(160).
    e.menu(&["보기", "안내선 추가…"]);
    e.steps(2);
    e.harness.get_by_label("확인").click();
    e.steps(2);
    let added = guides(&e)[1];
    assert_eq!((added.vertical, added.position), (true, 160));
    // 세로 안내선을 오른쪽으로 끌면 옮겨진다.
    let at = eframe::egui::pos2(pic.left() + 160.0 * k, pic.top() + 10.0);
    e.drag(at, at + eframe::egui::vec2(40.0 * k, 0.0));
    assert!((guides(&e)[1].position - 200).abs() <= 1, "{:?}", guides(&e));
    // 왼쪽 눈금자로 끌어 놓으면 지워진다.
    let left = e.harness.get_by_label("왼쪽 눈금자").rect();
    let at = eframe::egui::pos2(pic.left() + 200.0 * k, pic.top() + 10.0);
    e.drag(at, eframe::egui::pos2(left.center().x, at.y));
    assert_eq!(guides(&e).len(), 1);
    // 잠그면 끌 수 없고, 지우기는 모두 지운다.
    e.menu(&["보기", "안내선 잠금"]);
    assert!(e.harness.query_by_label("가로 안내선").is_none());
    let kept = guides(&e);
    e.menu(&["보기", "안내선 템플릿", "안내선을 템플릿으로 저장…"]);
    e.steps(2);
    e.harness.get_by_label("확인").click();
    e.steps(2);
    e.menu(&["보기", "안내선 지우기"]);
    assert!(guides(&e).is_empty());
    // 안내선 관리…: 저장한 템플릿("안내선")을 적용하면 그 안내선들로 돌아오고, 삭제하면 목록이 빈다.
    e.menu(&["보기", "안내선 템플릿", "안내선 관리…"]);
    e.steps(2);
    e.harness.get_by_label("안내선").click();
    e.steps(1);
    e.harness.get_by_label("적용").click();
    e.steps(2);
    assert_eq!(guides(&e), kept);
    e.menu(&["보기", "안내선 템플릿", "안내선 관리…"]);
    e.steps(2);
    e.harness.get_by_label("안내선").click();
    e.steps(1);
    e.harness.get_by_label("삭제").click();
    e.steps(2);
    e.harness.get_by_label("저장된 안내선 템플릿 없음.");
    e.harness.get_by_label("닫기").click();
    e.steps(2);
    assert!(e.harness.query_by_label("안내선 관리").is_none());
}

#[test]
fn modify_timecode_sets_the_start_timecode_and_tape_name_of_the_chosen_item() {
    use eframe::egui::Role;
    use egui_kittest::kittest::Queryable;
    let mut e = editor();
    let cafe = e.app().project().assets()[1].id;
    // 프로젝트 패널에서 카페.mp4를 고르고 클립 ▸ 수정 ▸ 타임코드….
    let rect = e.harness.get_by_role_and_label(Role::ListItem, "카페.mp4").rect();
    e.click(eframe::egui::pos2(rect.left() + 40.0, rect.center().y));
    e.menu(&["클립", "수정", "타임코드…"]);
    e.steps(2);
    // 처음에는 파일 타임코드를 쓴다: 끄고 타임코드와 테이프 이름을 넣는다.
    e.harness.get_by_label("파일 타임코드 사용").click();
    e.steps(2);
    for (label, text) in [("타임코드 설정:", "01:00:10:00"), ("테이프 이름:", "A001")] {
        let field = e.harness.get_by_role_and_label(Role::TextInput, label);
        field.click();
        e.steps(1);
        e.harness.key_press_modifiers(Modifiers::COMMAND, Key::A);
        e.harness.get_by_role_and_label(Role::TextInput, label).type_text(text);
        e.steps(1);
    }
    e.harness.get_by_label("확인").click();
    e.steps(2);
    let asset = e.app().project().asset(cafe).unwrap();
    assert_eq!(
        (asset.start_timecode(), asset.tape_name.as_deref()),
        (Some("01:00:10:00"), Some("A001"))
    );
    // 속성 패널에 보인다.
    e.harness.get_by_label("01:00:10:00");
    e.harness.get_by_label("A001");

    // 클립 ▸ 수정 ▸ 푸티지 해석…: 파일 메타데이터의 색 공간을 보여 주고, 고른 색 공간으로 읽게 한다. 다시 열면 고른
    // 것이 골라져 있고, 파일 메타데이터 사용으로 되돌린다.
    e.menu(&["클립", "수정", "푸티지 해석…"]);
    e.steps(2);
    e.harness.get_by_label("색상 관리 · 1개 항목");
    e.harness.get_by_label("미디어 색 공간(파일 메타데이터): Rec. 709");
    e.harness.get_by_label("Sony S-Log3 / S-Gamut3.Cine").click();
    e.steps(2);
    e.harness.get_by_label("확인").click();
    e.steps(2);
    assert_eq!(e.app().project().history().last().unwrap().label, "푸티지 해석");
    let space = |e: &Editor| e.app().project().asset(cafe).unwrap().color_space;
    assert_eq!(space(&e), Some(katarina_core::ColorSpace::SLog3SGamut3Cine));
    e.menu(&["클립", "수정", "푸티지 해석…"]);
    e.steps(2);
    use egui_kittest::kittest::NodeT;
    let chosen = e.harness.get_by_label("Sony S-Log3 / S-Gamut3.Cine");
    assert_eq!(
        chosen.accesskit_node().toggled(),
        Some(eframe::egui::accesskit::Toggled::True)
    );
    e.harness.get_by_label("파일 메타데이터 사용").click();
    e.steps(2);
    e.harness.get_by_label("확인").click();
    e.steps(2);
    assert_eq!(space(&e), None);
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

#[test]
fn make_subclip_turns_the_source_marks_into_an_item_that_shows_and_places_only_its_range() {
    use eframe::egui::Role;
    use egui_kittest::kittest::{NodeT, Queryable};
    let mut e = editor();
    let cafe = e.app().project().assets()[1].id;
    // 카페.mp4의 10~30에 표시를 두고 ⌘U(클립 ▸ 하위 클립 만들기…).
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
    e.chord(Modifiers::COMMAND, Key::U);
    e.harness.get_by_label("하위 클립 만들기");
    let name = e.harness.get_by_role_and_label(Role::TextInput, "이름");
    assert_eq!(name.value().as_deref(), Some("카페.mp4.Subclip"));
    for (label, frame) in [("시작", 10.0), ("끝", 31.0)] {
        let field = e.harness.get_by_role_and_label(Role::SpinButton, label);
        assert_eq!(field.accesskit_node().numeric_value(), Some(frame), "{label}");
    }
    e.harness.get_by_label("확인").click();
    e.steps(2);
    let made = e.app().project().assets().last().unwrap().clone();
    assert_eq!(e.app().project().history().last().unwrap().label, "하위 클립 만들기");
    assert_eq!(made.name(), "카페.mp4.Subclip");
    let sub = made.subclip.unwrap();
    assert_eq!(
        (sub.start, sub.end, sub.restrict_trims),
        (fps30().frame_to_tick(10), fps30().frame_to_tick(31), true)
    );
    assert_ne!(made.id, cafe);

    // 소스 모니터에는 그 구간(21프레임)만 보이고, 삽입하면 파일의 그 구간이 놓인다.
    common::double_click_item(&mut e.harness, "카페.mp4.Subclip");
    e.wait_source(0);
    assert_eq!(e.app().source_monitor().unwrap().0, made.id);
    e.press(Key::End);
    e.wait_source(20);
    e.press(Key::Home);
    e.wait_source(0);
    e.press(Key::Comma);
    assert_eq!(e.lane("V1")[0], (0, 21, 10));

    // 클립 ▸ 하위 클립 편집…에서 마스터 클립으로 바꾸면 파일 전체가 보이고 구간은 표시가 된다.
    e.menu(&["클립", "하위 클립 편집…"]);
    e.steps(2);
    e.harness.get_by_label("하위 클립: 카페.mp4.Subclip");
    e.harness.get_by_label("마스터 클립으로 변환").click();
    e.steps(2);
    e.harness.get_by_label("확인").click();
    e.steps(2);
    assert_eq!(e.app().project().asset(made.id).unwrap().subclip, None);
    assert_eq!(
        e.app().project().source_marks(made.id),
        Marks {
            mark_in: Some(fps30().frame_to_tick(10)),
            mark_out: Some(fps30().frame_to_tick(30)),
        }
    );
    e.press(Key::End);
    e.wait_source(89);
}

/// 보기 ▸ 표시 모드 ▸ 비교 보기(FilmCraft와 같다): 프로그램 모니터 왼쪽 반에 기준 프레임(켤 때의 재생 헤드), 오른쪽
/// 반에 지금 프레임. 기준 막대의 단추로 기준을 한 프레임씩 옮기거나 재생 헤드로 설정한다.
#[test]
fn comparison_view_shows_a_reference_frame_beside_the_program() {
    use egui_kittest::kittest::Queryable;
    let mut e = editor();
    e.seek_sequence(20);
    e.menu(&["보기", "표시 모드", "비교 보기"]);
    let wait_reference = |e: &mut Editor, frame: i64| {
        let started = Instant::now();
        while e.app().comparison_frame() != Some(frame) {
            e.harness.step();
            assert!(
                started.elapsed() < Duration::from_secs(20),
                "reference at {:?}",
                e.app().comparison_frame()
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        e.steps(1);
    };
    wait_reference(&mut e, 20);
    e.harness.get_by_label("기준 프레임");
    if std::env::var_os("KATARINA_UI_SCREENSHOTS").is_some() {
        let shots = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("ui-screenshots");
        std::fs::create_dir_all(&shots).unwrap();
        e.harness.render().unwrap().save(shots.join("comparison.png")).unwrap();
    }

    // 재생 헤드를 옮겨도 기준은 그대로다. 단추로 한 프레임씩 옮기고 재생 헤드로 설정한다.
    e.seek_sequence(75);
    assert_eq!(e.app().comparison_frame(), Some(20));
    e.harness.get_by_label("기준: 다음 프레임").click();
    e.steps(2);
    wait_reference(&mut e, 21);
    e.harness.get_by_label("기준: 이전 프레임").click();
    e.steps(1);
    e.harness.get_by_label("기준: 이전 프레임").click();
    e.steps(2);
    wait_reference(&mut e, 19);
    e.harness.get_by_label("기준을 재생 헤드로 설정").click();
    e.steps(2);
    wait_reference(&mut e, 75);
    common::check_names(&e.harness);

    // 다른 표시 모드로 바꾸면 기준 프레임을 읽지 않는다. 다시 켜면 그 기준이다.
    e.menu(&["보기", "표시 모드", "합성 비디오"]);
    e.steps(1);
    assert_eq!(e.app().comparison_frame(), None);
    assert!(e.harness.query_by_label("기준 프레임").is_none());
    e.menu(&["보기", "표시 모드", "비교 보기"]);
    wait_reference(&mut e, 75);
}

/// 프로그램 모니터의 전체 화면 단추: 시퀀스 그림만 보이고, 재생은 시퀀스로 가고, Esc나 끝내기 단추로 돌아온다.
#[test]
fn full_screen_program_shows_only_the_sequence_until_esc() {
    use egui_kittest::kittest::Queryable;
    let mut e = editor();
    // 소스 모니터에 다른 원본을 열어 포커스를 소스에 둔다.
    common::double_click_item(&mut e.harness, "카페.mp4");
    e.steps(2);
    assert_eq!(e.app().focused_panel(), Some(Panel::Source));
    assert!(!e.app().full_screen_program());

    e.harness.get_by_label("프로그램 모니터 전체 화면").click();
    e.steps(2);
    assert!(e.app().full_screen_program());
    // 머리말·패널이 없고 끝내기 단추만 있다.
    assert!(e.harness.query_by_label("프로그램 모니터 전체 화면").is_none());
    assert!(e.harness.query_by_label("파일").is_none());
    e.harness.get_by_label("전체 화면 끝내기 (Esc)");
    common::check_names(&e.harness);
    if std::env::var_os("KATARINA_UI_SCREENSHOTS").is_some() {
        let shots = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("ui-screenshots");
        std::fs::create_dir_all(&shots).unwrap();
        e.harness
            .render()
            .unwrap()
            .save(shots.join("full-screen-program.png"))
            .unwrap();
    }

    // 재생은 소스가 아니라 시퀀스로 간다.
    e.press(Key::Space);
    let started = Instant::now();
    while !e.app().player_snapshot().is_some_and(|s| s.playing) {
        e.harness.step();
        assert!(started.elapsed() < Duration::from_secs(20), "the sequence did not play");
        std::thread::sleep(Duration::from_millis(5));
    }
    e.press(Key::Space);
    e.steps(2);

    // Esc로 끝내면 화면과 포커스가 돌아온다(단추를 누를 때 프로그램 모니터에 포커스가 갔다).
    e.press(Key::Escape);
    e.steps(2);
    assert!(!e.app().full_screen_program());
    assert_eq!(e.app().focused_panel(), Some(Panel::Program));
    e.harness.get_by_label("프로그램 모니터 전체 화면");

    // 끝내기 단추로도 끝난다.
    e.harness.get_by_label("프로그램 모니터 전체 화면").click();
    e.steps(2);
    assert!(e.app().full_screen_program());
    e.harness.get_by_label("전체 화면 끝내기 (Esc)").click();
    e.steps(2);
    assert!(!e.app().full_screen_program());
}
