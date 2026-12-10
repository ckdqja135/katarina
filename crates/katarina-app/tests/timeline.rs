//! 타임라인을 실제 앱 코드로 누르고 끌어 본다. 조작 규칙은 FilmCraft와 같다.
//!
//! 트랙 헤더 단추, 클립 끌기(⌘ 삽입, ⌥ 복사), 스냅, 편집점 다듬기(⌘ 리플, ⌘⇧ 롤링,
//! ⌥ 한쪽만), 사각형 선택, Esc 취소, 그리고 도구들(자르기, 트랙 선택, 리플, 롤링,
//! 밀어넣기, 밀기, 손, 확대/축소), 프로젝트 패널에서 끌어 놓기.

mod common;

use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use eframe::egui::{Event, Key, Modifiers, Pos2, Role, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use katarina_app::timeline::Tool;
use katarina_app::{KatarinaApp, Services};
use katarina_core::SeqFrame;
use katarina_testkit::{self as kit, ClipSpec};

struct Editor {
    harness: Harness<'static, KatarinaApp>,
    _dir: tempfile::TempDir,
}

/// 12초(360프레임) 영상 하나를 가져온 편집 화면.
fn editor() -> Editor {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("원본.mp4");
    kit::make_clip(&kit::tools(), &source, &ClipSpec::standard());
    let imports: Rc<RefCell<VecDeque<PathBuf>>> = Rc::new(RefCell::new(VecDeque::from([source])));
    let services = Services {
        pick_import: Box::new(move || imports.borrow_mut().pop_front()),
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
    harness.step();
    harness.step();
    Editor { harness, _dir: dir }
}

/// 고른 회색 화면과 일정한 소리로 된 4초짜리 30fps 클립 두 개(밝은 `light.mov`, 어두운
/// `dark.mov`)를 가져온 편집 화면. 시퀀스에는 밝은 클립만 놓인다.
fn flat_editor() -> Editor {
    let dir = tempfile::tempdir().unwrap();
    let tools = kit::tools();
    let make = |name: &str, gray: u8, level: f32| -> PathBuf {
        let path = dir.path().join(name);
        kit::run(
            std::process::Command::new(&tools.ffmpeg)
                .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i"])
                .arg(format!("color=c=0x{gray:02X}{gray:02X}{gray:02X}:s=320x180:r=30:d=4"))
                .args(["-f", "lavfi", "-i"])
                .arg(format!("aevalsrc={level}|{level}:s=48000:d=4"))
                .args([
                    "-c:v",
                    "libx264",
                    "-qp",
                    "0",
                    "-pix_fmt",
                    "yuv420p",
                    "-c:a",
                    "pcm_s16le",
                ])
                .arg(&path),
        );
        path
    };
    let files = VecDeque::from([make("light.mov", 200, 0.5), make("dark.mov", 50, 0.25)]);
    let imports: Rc<RefCell<VecDeque<PathBuf>>> = Rc::new(RefCell::new(files));
    let services = Services {
        pick_import: Box::new(move || imports.borrow_mut().pop_front()),
        ..common::services()
    };
    let mut harness = common::harness(services);
    harness.step();
    for count in [1, 2] {
        harness.key_press_modifiers(Modifiers::COMMAND, Key::I);
        let started = Instant::now();
        while harness.state().project().assets().len() != count || harness.state().is_importing() {
            harness.step();
            assert!(
                started.elapsed() < Duration::from_secs(20),
                "import {count} did not finish"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    harness.step();
    harness.step();
    assert_eq!(harness.state().project().duration(), 120);
    Editor { harness, _dir: dir }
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

    /// 트랙의 클립: (시작, 끝, 소스 시작 프레임).
    fn lane(&self, name: &str) -> Vec<(i64, i64, i64)> {
        let seq = self.app().project().sequence().unwrap();
        let rate = seq.frame_rate();
        let track = seq.tracks().find(|t| t.name == name).unwrap();
        track
            .clips()
            .iter()
            .map(|c| (c.start.0, c.end().0, rate.tick_to_frame(c.source_in)))
            .collect()
    }

    fn labels(&self) -> Vec<&'static str> {
        self.app().project().history().iter().map(|h| h.label).collect()
    }

    /// 트랙 줄에서 프레임 `frame`의 한가운데.
    fn at(&self, track: &str, frame: i64) -> Pos2 {
        let seq = self.app().project().sequence().unwrap();
        self.app().timeline().lane_point(seq, track, frame).unwrap()
    }

    /// 트랙 줄에서 프레임 경계 `frame`에서 `dx`점 떨어진 곳.
    fn edge(&self, track: &str, frame: i64, dx: f32) -> Pos2 {
        let seq = self.app().project().sequence().unwrap();
        let p = self.app().timeline().edge_point(seq, track, frame).unwrap();
        Pos2::new(p.x + dx, p.y)
    }

    fn ruler(&self, frame: i64) -> Pos2 {
        self.app().timeline().ruler_point(frame).unwrap()
    }

    fn modifiers(&mut self, modifiers: Modifiers) {
        self.harness.event(Event::ModifiersChanged(modifiers));
        self.steps(1);
    }

    fn click(&mut self, p: Pos2) {
        self.harness.hover_at(p);
        self.steps(1);
        self.harness.drag_at(p);
        self.steps(1);
        self.harness.drop_at(p);
        self.steps(2);
    }

    /// `from`에서 눌러 `to`까지 끌고 놓는다. `press`는 누르기 전부터, `drop`은 놓기 직전부터
    /// 누르고 있는 수식 키다.
    fn drag(&mut self, from: Pos2, to: Pos2, press: Modifiers, drop: Modifiers) {
        self.modifiers(press);
        self.harness.hover_at(from);
        self.steps(1);
        self.harness.drag_at(from);
        self.steps(1);
        let mid = from + (to - from) * 0.5;
        self.harness.hover_at(mid);
        self.steps(1);
        self.harness.hover_at(to);
        self.steps(1);
        self.modifiers(drop);
        self.harness.drop_at(to);
        self.steps(2);
        self.modifiers(Modifiers::NONE);
    }

    /// `at`에서 휠을 굴린다(양수면 내용이 아래로 내려가 위쪽이 보인다).
    fn wheel(&mut self, at: Pos2, dy: f32) {
        self.harness.hover_at(at);
        self.steps(1);
        self.harness.event(Event::MouseWheel {
            unit: eframe::egui::MouseWheelUnit::Point,
            delta: eframe::egui::vec2(0.0, dy),
            phase: eframe::egui::TouchPhase::Move,
            source: eframe::egui::MouseWheelSource::Unknown,
            modifiers: Modifiers::NONE,
        });
        self.steps(2);
    }

    fn press_shift_e(&mut self) {
        self.chord(Modifiers::SHIFT, Key::E);
    }

    fn press(&mut self, key: Key) {
        self.harness.key_press(key);
        self.steps(2);
    }

    fn chord(&mut self, modifiers: Modifiers, key: Key) {
        self.harness.key_press_modifiers(modifiers, key);
        self.steps(2);
    }

    /// 재생 헤드를 옮긴 뒤 편집점을 추가한다.
    fn cut_at(&mut self, frame: i64) {
        let p = self.ruler(frame);
        self.click(p);
        assert_eq!(self.app().project().playhead(), SeqFrame(frame));
        self.chord(Modifiers::COMMAND, Key::K);
    }

    fn click_button(&mut self, name: &str) {
        self.harness.get_by_label(name).click();
        self.steps(2);
    }

    /// 창 안 메뉴 막대에서 메뉴를 열고 항목을 고른다(항목 이름 뒤에는 단축키가 붙을 수 있다).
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
    }

    /// 메뉴에서 대화상자를 연다. 대화상자는 첫 프레임에 크기만 재고 그 다음부터 단추가 보인다.
    fn open_dialog(&mut self, path: &[&str]) {
        self.menu(path);
        self.steps(2);
    }

    /// 오른쪽 단추로 누른다.
    fn right_click(&mut self, p: Pos2) {
        self.harness.hover_at(p);
        self.steps(1);
        for pressed in [true, false] {
            self.harness.event(Event::PointerButton {
                pos: p,
                button: eframe::egui::PointerButton::Secondary,
                pressed,
                modifiers: Modifiers::NONE,
            });
            self.steps(1);
        }
        self.steps(1);
    }

    fn track_names(&self) -> Vec<String> {
        let seq = self.app().project().sequence().unwrap();
        seq.tracks().map(|t| t.name.clone()).collect()
    }

    fn track_flag(&self, name: &str, flag: impl Fn(&katarina_core::Track) -> bool) -> bool {
        let seq = self.app().project().sequence().unwrap();
        flag(seq.tracks().find(|t| t.name == name).unwrap())
    }
}

#[test]
fn track_header_buttons_toggle_the_track() {
    let mut e = editor();
    e.click_button("A1 음소거");
    assert!(e.track_flag("A1", |t| t.muted));
    e.click_button("A1 솔로");
    assert!(e.track_flag("A1", |t| t.solo));
    e.click_button("V1 트랙 출력");
    assert!(!e.track_flag("V1", |t| t.enabled));
    e.click_button("V1 동기화 잠금");
    assert!(!e.track_flag("V1", |t| t.sync_lock));
    e.click_button("V1 트랙 잠금");
    assert!(e.track_flag("V1", |t| t.locked));
    assert_eq!(
        e.labels(),
        ["가져오기", "음소거", "솔로", "트랙 출력", "동기화 잠금", "트랙 잠금"]
    );

    // 소스 패치와 트랙 대상은 작업 내역에 남지 않는다.
    e.click_button("V2 소스 패치");
    assert!(e.track_flag("V2", |t| t.patched));
    assert!(!e.track_flag("V1", |t| t.patched), "one video patch at a time");
    e.click_button("A2 트랙 대상");
    assert!(!e.track_flag("A2", |t| t.targeted));
    assert_eq!(e.labels().len(), 6);

    // 잠긴 트랙의 클립은 끌어도 움직이지 않는다.
    let (from, to) = (e.at("V1", 100), e.at("V1", 200));
    e.drag(from, to, Modifiers::NONE, Modifiers::NONE);
    assert_eq!(e.lane("V1"), [(0, 360, 0)]);
    common::check_names(&e.harness);
}

#[test]
fn clips_move_snap_insert_copy_and_cancel() {
    let mut e = editor();
    e.cut_at(120);
    assert_eq!(e.lane("V1"), [(0, 120, 0), (120, 360, 120)]);

    // 클립을 누르면 연결 클립까지 고르고, 재생 헤드는 그대로다.
    let p = e.at("V1", 200);
    e.click(p);
    assert_eq!(e.app().project().selection().len(), 2);
    assert_eq!(e.app().project().playhead(), SeqFrame(120));

    // 끌어서 옮기면 소리도 같이 간다.
    let (from, to) = (e.at("V1", 200), e.at("V1", 260));
    e.drag(from, to, Modifiers::NONE, Modifiers::NONE);
    assert_eq!(e.lane("V1"), [(0, 120, 0), (180, 420, 120)]);
    assert_eq!(e.lane("A1"), e.lane("V1"));
    assert_eq!(e.labels().last(), Some(&"클립 이동"));

    // 앞 클립 끝 3프레임 앞까지 끌면 끝에 붙는다(스냅).
    let (from, to) = (e.at("V1", 300), e.at("V1", 243));
    e.drag(from, to, Modifiers::NONE, Modifiers::NONE);
    assert_eq!(e.lane("V1"), [(0, 120, 0), (120, 360, 120)]);

    // S로 스냅을 끄면 놓은 자리 그대로다. 3프레임이 끌기로 보이도록(6점 넘게) 확대한다.
    e.press(Key::S);
    assert!(!e.app().timeline().snapping());
    e.press(Key::Equals);
    e.press(Key::Equals);
    let (from, to) = (e.at("V1", 150), e.at("V1", 153));
    e.drag(from, to, Modifiers::NONE, Modifiers::NONE);
    assert_eq!(e.lane("V1"), [(0, 120, 0), (123, 363, 120)]);
    e.chord(Modifiers::COMMAND, Key::Z);
    e.press(Key::S);
    assert!(e.app().timeline().snapping());
    e.press(Key::Backslash);

    // ⌘를 누르고 놓으면 삽입: 원래 자리는 비고 놓은 자리부터 뒤가 밀린다.
    let (from, to) = (e.at("V1", 60), e.at("V1", 300));
    e.drag(from, to, Modifiers::NONE, Modifiers::COMMAND);
    assert_eq!(e.lane("V1"), [(120, 240, 120), (240, 360, 0), (360, 480, 240)]);
    assert_eq!(e.lane("A1"), e.lane("V1"));
    e.chord(Modifiers::COMMAND, Key::Z);

    // ⌥를 누르고 놓으면 복사: 원래 클립은 그대로 있고 V2·A2에 복사본이 생긴다.
    let (from, to) = (e.at("V1", 60), e.at("V2", 300));
    e.drag(from, to, Modifiers::NONE, Modifiers::ALT);
    assert_eq!(e.lane("V1"), [(0, 120, 0), (120, 360, 120)]);
    assert_eq!(e.lane("V2"), [(240, 360, 0)]);
    assert_eq!(e.lane("A2"), [(240, 360, 0)]);
    assert_eq!(e.labels().last(), Some(&"클립 복사"));
    e.chord(Modifiers::COMMAND, Key::Z);

    // Esc는 끌기를 취소한다.
    let history = e.labels().len();
    let (from, to) = (e.at("V1", 60), e.at("V1", 200));
    e.harness.hover_at(from);
    e.steps(1);
    e.harness.drag_at(from);
    e.steps(1);
    e.harness.hover_at(to);
    e.steps(1);
    e.press(Key::Escape);
    e.harness.drop_at(to);
    e.steps(2);
    assert_eq!(e.lane("V1"), [(0, 120, 0), (120, 360, 120)]);
    assert_eq!(e.labels().len(), history);

    // 빈 곳(V2)에서 끌어 내리면 지나간 클립과 연결 클립을 고른다.
    let (from, to) = (e.at("V2", 100), e.at("V1", 140));
    e.drag(from, to, Modifiers::NONE, Modifiers::NONE);
    assert_eq!(e.app().project().selection().len(), 4);
    // 빈 곳을 누르면 선택이 풀린다.
    let p = e.at("V2", 30);
    e.click(p);
    assert!(e.app().project().selection().is_empty());
    common::check_names(&e.harness);
}

#[test]
fn edges_trim_ripple_and_roll() {
    let mut e = editor();
    e.cut_at(120);

    // 끝을 끌면 다듬는다: 간격이 생기고 소리도 따라간다.
    let (from, to) = (e.edge("V1", 120, -3.0), e.edge("V1", 90, -3.0));
    e.drag(from, to, Modifiers::NONE, Modifiers::NONE);
    assert_eq!(e.lane("V1"), [(0, 90, 0), (120, 360, 120)]);
    assert_eq!(e.lane("A1"), e.lane("V1"));
    assert_eq!(e.labels().last(), Some(&"다듬기"));
    e.chord(Modifiers::COMMAND, Key::Z);

    // ⌘는 리플: 뒤 클립이 당겨진다.
    let (from, to) = (e.edge("V1", 120, -3.0), e.edge("V1", 90, -3.0));
    e.drag(from, to, Modifiers::COMMAND, Modifiers::COMMAND);
    assert_eq!(e.lane("V1"), [(0, 90, 0), (90, 330, 120)]);
    assert_eq!(e.labels().last(), Some(&"리플 편집"));
    e.chord(Modifiers::COMMAND, Key::Z);

    // ⌘⇧는 롤링: 두 클립 사이 편집점이 옮겨지고 길이는 그대로다.
    let both = Modifiers::COMMAND | Modifiers::SHIFT;
    let (from, to) = (e.edge("V1", 120, 0.0), e.edge("V1", 150, 0.0));
    e.drag(from, to, both, both);
    assert_eq!(e.lane("V1"), [(0, 150, 0), (150, 360, 150)]);
    assert_eq!(e.labels().last(), Some(&"롤링 편집"));
    e.chord(Modifiers::COMMAND, Key::Z);

    // ⌥는 한쪽만: 소리는 그대로다.
    let (from, to) = (e.edge("V1", 120, -3.0), e.edge("V1", 100, -3.0));
    e.drag(from, to, Modifiers::ALT, Modifiers::ALT);
    assert_eq!(e.lane("V1"), [(0, 100, 0), (120, 360, 120)]);
    assert_eq!(e.lane("A1"), [(0, 120, 0), (120, 360, 120)]);
    e.chord(Modifiers::COMMAND, Key::Z);
    common::check_names(&e.harness);
}

#[test]
fn tools_cut_select_and_reshape() {
    let mut e = editor();
    e.cut_at(120);
    e.cut_at(240);

    // 자르기(C): 누른 프레임에서 자르고, ⇧는 모든 트랙을 자른다.
    e.press(Key::C);
    assert_eq!(e.app().tool(), Tool::Razor);
    let p = e.at("V1", 60);
    e.click(p);
    assert_eq!(e.lane("V1").len(), 4);
    assert_eq!(e.lane("A1").len(), 4, "the linked sound is cut too");
    e.chord(Modifiers::COMMAND, Key::Z);

    // 앞으로 트랙 선택(A): 누른 자리 뒤의 클립을 모두 고른다.
    e.press(Key::A);
    assert_eq!(e.app().tool(), Tool::TrackSelectForward);
    let p = e.at("V1", 200);
    e.click(p);
    assert_eq!(e.app().project().selection().len(), 4, "two clips and their sound");
    // 뒤로 트랙 선택(⇧A).
    e.chord(Modifiers::SHIFT, Key::A);
    assert_eq!(e.app().tool(), Tool::TrackSelectBackward);
    let p = e.at("V1", 100);
    e.click(p);
    assert_eq!(e.app().project().selection().len(), 2);

    // 잔물결 편집(B): 끝을 끌면 뒤가 따라온다.
    e.press(Key::B);
    let (from, to) = (e.edge("V1", 120, -3.0), e.edge("V1", 100, -3.0));
    e.drag(from, to, Modifiers::NONE, Modifiers::NONE);
    assert_eq!(e.lane("V1"), [(0, 100, 0), (100, 220, 120), (220, 340, 240)]);
    e.chord(Modifiers::COMMAND, Key::Z);

    // 롤링 편집(N).
    e.press(Key::N);
    let (from, to) = (e.edge("V1", 240, 0.0), e.edge("V1", 270, 0.0));
    e.drag(from, to, Modifiers::NONE, Modifiers::NONE);
    assert_eq!(e.lane("V1"), [(0, 120, 0), (120, 270, 120), (270, 360, 270)]);
    e.chord(Modifiers::COMMAND, Key::Z);

    // 밀어넣기(Y): 가운데 클립을 오른쪽으로 끌면 더 앞의 소스가 보인다.
    e.press(Key::Y);
    let (from, to) = (e.at("V1", 180), e.at("V1", 200));
    e.drag(from, to, Modifiers::NONE, Modifiers::NONE);
    assert_eq!(e.lane("V1"), [(0, 120, 0), (120, 240, 100), (240, 360, 240)]);
    e.chord(Modifiers::COMMAND, Key::Z);

    // 밀기(U): 가운데 클립을 옮기고 앞뒤 클립 길이를 맞춘다.
    e.press(Key::U);
    let (from, to) = (e.at("V1", 180), e.at("V1", 200));
    e.drag(from, to, Modifiers::NONE, Modifiers::NONE);
    assert_eq!(e.lane("V1"), [(0, 140, 0), (140, 260, 120), (260, 360, 260)]);
    e.chord(Modifiers::COMMAND, Key::Z);
    assert_eq!(e.lane("V1"), [(0, 120, 0), (120, 240, 120), (240, 360, 240)]);

    // 확대/축소(Z): 누르면 확대하고 ⌥를 누르고 누르면 되돌아간다.
    e.press(Key::Z);
    let before = e.ruler(240).x - e.ruler(120).x;
    let p = e.at("V1", 120);
    e.click(p);
    let zoomed = e.ruler(240).x - e.ruler(120).x;
    assert!((zoomed / before - 2.0).abs() < 0.01, "{before} → {zoomed}");
    e.modifiers(Modifiers::ALT);
    let p = e.at("V1", 120);
    e.click(p);
    e.modifiers(Modifiers::NONE);
    let back = e.ruler(240).x - e.ruler(120).x;
    assert!((back - before).abs() < 0.5, "{before} → {back}");

    // 손(H): 끌면 타임라인이 옆으로 간다.
    e.press(Key::Equals);
    e.press(Key::Equals);
    e.press(Key::H);
    // 재생 헤드(240) 둘레를 확대했으므로 그 근처를 잡는다.
    let x0 = e.ruler(240).x;
    let (from, to) = (e.at("V1", 240), e.at("V1", 240) + eframe::egui::vec2(-80.0, 0.0));
    e.drag(from, to, Modifiers::NONE, Modifiers::NONE);
    let moved = e.ruler(240).x - x0;
    assert!((moved + 80.0).abs() < 1.0, "moved {moved}");
    assert_eq!(e.lane("V1").len(), 3, "the hand does not edit");

    e.press(Key::V);
    assert_eq!(e.app().tool(), Tool::Selection);
    common::check_names(&e.harness);
}

#[test]
fn a_project_item_dragged_onto_the_timeline_lands_where_it_is_dropped() {
    let mut e = editor();
    let item = e
        .harness
        .get_by_role_and_label(eframe::egui::Role::ListItem, "원본.mp4")
        .rect()
        .center();
    let playhead = e.app().project().playhead();
    let lane_color = |e: &mut Editor, p: Pos2| {
        let image = e.harness.render().expect("render");
        image.get_pixel(p.x as u32, p.y as u32).0[0]
    };
    let inside = e.edge("V2", 60, 30.0);
    let empty = lane_color(&mut e, inside);

    // 끄는 동안에는 놓일 자리가 밝게 보이고 아직 아무것도 바뀌지 않는다.
    let to = e.edge("V2", 60, 0.0);
    e.harness.hover_at(item);
    e.steps(1);
    e.harness.drag_at(item);
    e.steps(1);
    e.harness.hover_at(item + (to - item) * 0.5);
    e.steps(1);
    e.harness.hover_at(to);
    e.steps(1);
    assert!(lane_color(&mut e, inside) > empty + 20, "no drop preview");
    assert!(e.lane("V2").is_empty());
    // 놓으면 영상은 V2, 소리는 A2의 그 자리에 덮어쓰고, 놓은 클립이 선택된다. 재생 헤드는 그대로다.
    e.harness.drop_at(to);
    e.steps(2);
    assert_eq!(e.lane("V2"), [(60, 420, 0)]);
    assert_eq!(e.lane("A2"), [(60, 420, 0)]);
    assert_eq!(e.lane("V1"), [(0, 360, 0)]);
    assert_eq!(e.app().project().selection().len(), 2);
    assert_eq!(e.app().project().playhead(), playhead);
    assert_eq!(e.labels().last(), Some(&"클립 놓기"));

    // ⌘를 누른 채 놓으면 삽입한다.
    let to = e.edge("A1", 120, 0.0);
    e.drag(item, to, Modifiers::NONE, Modifiers::COMMAND);
    assert_eq!(e.lane("V1"), [(0, 120, 0), (120, 480, 0), (480, 720, 120)]);
    assert_eq!(e.lane("A1"), [(0, 120, 0), (120, 480, 0), (480, 720, 120)]);

    // Esc는 끌기를 취소한다. 타임라인 밖에 놓아도 아무 일이 없다.
    let steps = e.labels().len();
    let to = e.edge("V3", 30, 0.0);
    e.harness.hover_at(item);
    e.steps(1);
    e.harness.drag_at(item);
    e.steps(1);
    e.harness.hover_at(to);
    e.steps(1);
    e.press(Key::Escape);
    e.harness.drop_at(to);
    e.steps(2);
    e.drag(
        item,
        item + eframe::egui::vec2(0.0, 40.0),
        Modifiers::NONE,
        Modifiers::NONE,
    );
    assert_eq!(e.labels().len(), steps);
    assert!(e.lane("V3").is_empty());

    // 맨 위 비디오 트랙 위의 빈 곳에 놓으면 V4를, 같은 번호의 오디오 트랙이 없으니 A4도 만든다.
    let v1 = e.edge("V1", 30, 0.0);
    e.wheel(v1, 400.0);
    let above = e.edge("V3", 30, 0.0) - eframe::egui::vec2(0.0, 50.0);
    e.drag(item, above, Modifiers::NONE, Modifiers::NONE);
    assert_eq!(e.lane("V4"), [(30, 390, 0)]);
    assert_eq!(e.lane("A4"), [(30, 390, 0)]);
}

#[test]
fn cut_copy_paste_and_select_all() {
    let mut e = editor();
    // 클립을 골라 복사하고, 재생 헤드 자리에 붙여 넣는다(같은 트랙, 덮어쓰기).
    let clip = e.at("V1", 100);
    e.click(clip);
    assert_eq!(e.app().project().selection().len(), 2);
    e.chord(Modifiers::COMMAND, Key::C);
    e.press(Key::End);
    assert_eq!(e.app().project().playhead(), SeqFrame(360));
    e.chord(Modifiers::COMMAND, Key::V);
    assert_eq!(e.lane("V1"), [(0, 360, 0), (360, 720, 0)]);
    assert_eq!(e.lane("A1"), [(0, 360, 0), (360, 720, 0)]);
    assert_eq!(e.app().project().selection().len(), 2);
    assert_eq!(e.app().project().playhead(), SeqFrame(720));
    assert_eq!(e.labels().last(), Some(&"붙여넣기"));

    // ⌘⇧V는 뒤를 밀고 끼워 넣는다.
    let at = e.ruler(100);
    e.click(at);
    e.chord(Modifiers::COMMAND | Modifiers::SHIFT, Key::V);
    assert_eq!(
        e.lane("V1"),
        [(0, 100, 0), (100, 460, 0), (460, 720, 100), (720, 1080, 0)]
    );
    assert_eq!(e.labels().last(), Some(&"삽입 붙여넣기"));

    // ⌘A는 모든 클립을, ⌘⇧A는 선택을 푼다.
    e.chord(Modifiers::COMMAND, Key::A);
    assert_eq!(e.app().project().selection().len(), 8);
    e.chord(Modifiers::COMMAND | Modifiers::SHIFT, Key::A);
    assert!(e.app().project().selection().is_empty());

    // ⌘X는 클립보드에 넣고 간격을 남긴다.
    let clip = e.at("V1", 50);
    e.click(clip);
    e.chord(Modifiers::COMMAND, Key::X);
    assert_eq!(e.lane("V1"), [(100, 460, 0), (460, 720, 100), (720, 1080, 0)]);
    assert_eq!(e.labels().last(), Some(&"잘라내기"));

    // Windows처럼 키 대신 붙여넣기 사건이 와도 붙여 넣는다(잘라 낸 0~100이 재생 헤드 자리에).
    let at = e.ruler(0);
    e.click(at);
    e.harness.event(Event::Paste("원본.mp4".into()));
    e.steps(2);
    assert_eq!(e.lane("V1")[0], (0, 100, 0));

    // 검색칸에 커서가 있으면 ⌘A·⌘V는 그 칸이 받고 타임라인은 그대로다.
    let steps = e.labels().len();
    let selected = e.app().project().selection().to_vec();
    let search = e.harness.get_by_role(eframe::egui::Role::TextInput).rect().center();
    e.click(search);
    e.chord(Modifiers::COMMAND, Key::A);
    e.chord(Modifiers::COMMAND, Key::V);
    e.harness.event(Event::Paste("글자".into()));
    e.steps(2);
    assert_eq!(e.labels().len(), steps);
    assert_eq!(e.app().project().selection(), selected);
}

#[test]
fn link_enable_and_match_frame() {
    let mut e = editor();
    // 연결된 클립을 골라 ⌘L을 누르면 연결이 풀려, 다시 누르면 하나만 골라진다.
    let v1 = e.at("V1", 100);
    e.click(v1);
    assert_eq!(e.app().project().selection().len(), 2);
    e.chord(Modifiers::COMMAND, Key::L);
    assert_eq!(e.labels().last(), Some(&"연결 해제"));
    // 선택이 풀려, 소리를 누르면 소리만 골라지고 끌면 소리만 움직인다.
    assert!(e.app().project().selection().is_empty());
    // 볼륨 선(가운데 근처)을 피해 클립 아래쪽을 잡는다.
    let a1 = e.at("A1", 100) + vec2(0.0, 14.0);
    e.click(a1);
    assert_eq!(e.app().project().selection().len(), 1);
    let to = e.at("A1", 160) + vec2(0.0, 14.0);
    e.drag(a1, to, Modifiers::NONE, Modifiers::NONE);
    assert_eq!(e.lane("V1"), [(0, 360, 0)]);
    assert_eq!(e.lane("A1"), [(60, 420, 0)]);
    e.chord(Modifiers::COMMAND, Key::Z);
    e.click(v1);
    assert_eq!(e.app().project().selection().len(), 1);
    // ⇧로 소리 클립을 더해 ⌘L을 누르면 다시 연결된다.
    let a1 = e.at("A1", 100);
    e.modifiers(Modifiers::SHIFT);
    e.click(a1);
    e.modifiers(Modifiers::NONE);
    assert_eq!(e.app().project().selection().len(), 2);
    e.chord(Modifiers::COMMAND, Key::L);
    assert_eq!(e.labels().last(), Some(&"연결"));
    e.chord(Modifiers::COMMAND | Modifiers::SHIFT, Key::A);
    e.click(v1);
    assert_eq!(e.app().project().selection().len(), 2);

    // ⇧E는 고른 클립을 쓰지 않게 하고, 다시 누르면 쓴다.
    e.press_shift_e();
    assert_eq!(e.labels().last(), Some(&"사용"));
    let seq = e.app().project().sequence().unwrap();
    assert!(seq.clips().all(|c| c.disabled));
    e.press_shift_e();
    let seq = e.app().project().sequence().unwrap();
    assert!(seq.clips().all(|c| !c.disabled));

    // F는 재생 헤드 아래 클립의 원본을 그 프레임으로 소스 모니터에 연다.
    let at = e.ruler(150);
    e.click(at);
    assert_eq!(e.app().project().playhead(), SeqFrame(150));
    e.press(Key::F);
    let asset = e.app().project().assets()[0].id;
    let started = Instant::now();
    while e.app().source_monitor() != Some((asset, 150)) {
        e.harness.step();
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "{:?}",
            e.app().source_monitor()
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn markers_from_keys_and_the_toolbar() {
    let mut e = editor();
    let markers = |e: &Editor| -> Vec<i64> {
        e.app()
            .project()
            .sequence()
            .unwrap()
            .markers()
            .iter()
            .map(|m| m.at.0)
            .collect()
    };
    // M은 재생 헤드 자리에, 툴바 단추도 같은 일을 한다.
    let at = e.ruler(100);
    e.click(at);
    e.press(Key::M);
    assert_eq!(markers(&e), [100]);
    assert_eq!(e.labels().last(), Some(&"마커 추가"));
    let at = e.ruler(250);
    e.click(at);
    let button = e.harness.get_by_label("마커 추가 (M)").rect().center();
    e.click(button);
    assert_eq!(markers(&e), [100, 250]);
    // 눈금자 맨 위 줄에 초록 오각형으로 그린다.
    let glyph = e.ruler(100) - eframe::egui::vec2(0.0, 24.0);
    let image = e.harness.render().expect("render");
    let c = image.get_pixel(glyph.x as u32, glyph.y as u32).0;
    assert_eq!([c[0], c[1], c[2]], [0x29, 0x5c, 0x2d]);

    // ⇧M은 다음, ⌘⇧M은 이전 마커로 간다.
    e.press(Key::Home);
    e.chord(Modifiers::SHIFT, Key::M);
    assert_eq!(e.app().project().playhead(), SeqFrame(100));
    e.chord(Modifiers::SHIFT, Key::M);
    assert_eq!(e.app().project().playhead(), SeqFrame(250));
    e.chord(Modifiers::COMMAND | Modifiers::SHIFT, Key::M);
    assert_eq!(e.app().project().playhead(), SeqFrame(100));
    // ⌘⌥M은 재생 헤드 자리의 마커를, ⌘⌥⇧M은 모두 지운다.
    e.chord(Modifiers::COMMAND | Modifiers::ALT, Key::M);
    assert_eq!(markers(&e), [250]);
    e.chord(Modifiers::COMMAND | Modifiers::ALT | Modifiers::SHIFT, Key::M);
    assert!(markers(&e).is_empty());
    assert_eq!(e.labels().last(), Some(&"마커 지우기"));
}

#[test]
fn a_clicked_gap_closes_and_gaps_can_be_found() {
    let mut e = editor();
    e.cut_at(120);
    e.cut_at(240);
    let middle = e.at("V1", 180);
    e.click(middle);
    e.press(Key::Delete);
    assert_eq!(e.lane("V1"), [(0, 120, 0), (240, 360, 240)]);

    // 두 클립 사이를 누르면 빈 구간이 골라져 밝은 회색으로 칠해진다.
    e.click(middle);
    let gap = e.app().project().gap().expect("a gap is selected");
    assert_eq!((gap.start, gap.end), (SeqFrame(120), SeqFrame(240)));
    assert!(e.app().project().selection().is_empty());
    let image = e.harness.render().expect("render");
    let c = image.get_pixel(middle.x as u32, middle.y as u32).0;
    assert_eq!([c[0], c[1], c[2]], [224, 224, 224]);
    // 클립을 누르면 빈 구간은 풀린다.
    let last = e.at("V1", 300);
    e.click(last);
    assert_eq!(e.app().project().gap(), None);
    assert_eq!(e.app().project().selection().len(), 2);

    // 고른 빈 구간은 Delete로 닫힌다(리플 삭제).
    e.click(middle);
    e.press(Key::Delete);
    assert_eq!(e.labels().last(), Some(&"리플 삭제"));
    assert_eq!(e.lane("V1"), [(0, 120, 0), (120, 240, 240)]);
    assert_eq!(e.lane("A1"), [(0, 120, 0), (120, 240, 240)]);
    assert_eq!(e.app().project().gap(), None);
    e.chord(Modifiers::COMMAND, Key::Z);
    assert_eq!(e.lane("V1"), [(0, 120, 0), (240, 360, 240)]);

    // ⇧;는 다음, ⌘⇧;는 이전 빈 구간으로 간다.
    e.press(Key::Home);
    e.chord(Modifiers::SHIFT, Key::Semicolon);
    assert_eq!(e.app().project().playhead(), SeqFrame(120));
    e.press(Key::End);
    e.chord(Modifiers::COMMAND | Modifiers::SHIFT, Key::Semicolon);
    assert_eq!(e.app().project().playhead(), SeqFrame(120));

    // 시퀀스 ▸ 빈 구간 제거는 고른 것이 없으면 시퀀스의 빈 구간을 모두 닫는다.
    e.menu(&["시퀀스", "빈 구간 제거"]);
    assert_eq!(e.labels().last(), Some(&"빈 구간 제거"));
    assert_eq!(e.lane("V1"), [(0, 120, 0), (120, 240, 240)]);
}

#[test]
fn tracks_are_added_and_deleted_from_the_menu_and_the_track_header() {
    let mut e = editor();
    // 시퀀스 ▸ 트랙 추가…는 비디오·오디오 한 트랙씩 마지막 트랙 뒤에 더한다.
    e.open_dialog(&["시퀀스", "트랙 추가…"]);
    e.click_button("확인");
    assert_eq!(e.labels().last(), Some(&"트랙 추가"));
    assert_eq!(e.track_names(), ["V1", "V2", "V3", "V4", "A1", "A2", "A3", "A4"]);
    // Esc는 아무것도 바꾸지 않고 닫는다.
    e.open_dialog(&["시퀀스", "트랙 추가…"]);
    e.press(Key::Escape);
    assert_eq!(e.track_names().len(), 8);
    e.chord(Modifiers::COMMAND, Key::Z);

    // 트랙 헤더를 오른쪽 단추로 누르면(단추 위라도) 메뉴가 열린다. 트랙 추가는 그 트랙 뒤에 하나를 더한다.
    let header = e.harness.get_by_label("V1 트랙 잠금").rect().center();
    e.right_click(header);
    e.menu(&["트랙 추가"]);
    assert_eq!(e.track_names(), ["V1", "V2", "V3", "V4", "A1", "A2", "A3"]);
    assert!(
        !e.track_flag("V1", |t| t.locked),
        "누른 자리의 잠금 단추는 바뀌지 않는다"
    );
    assert_eq!(e.lane("V1"), [(0, 360, 0)]);
    assert!(e.lane("V2").is_empty(), "새 트랙은 V1 바로 위다");
    let header = e.harness.get_by_label("V2 트랙 잠금").rect().center();
    e.right_click(header);
    e.menu(&["트랙 삭제"]);
    assert_eq!(e.labels().last(), Some(&"트랙 삭제"));
    assert_eq!(e.track_names(), ["V1", "V2", "V3", "A1", "A2", "A3"]);

    // 트랙 삭제…에서 비디오의 모든 빈 트랙을 지우면 클립이 있는 V1만 남는다.
    e.open_dialog(&["시퀀스", "트랙 삭제…"]);
    e.click_button("비디오 트랙 삭제");
    e.click_button("확인");
    assert_eq!(e.track_names(), ["V1", "A1", "A2", "A3"]);
    assert_eq!(e.lane("V1"), [(0, 360, 0)]);
}

#[test]
fn right_clicking_a_clip_or_a_gap_opens_its_menu() {
    let mut e = editor();
    // 고르지 않은 클립을 오른쪽으로 누르면 연결 클립과 함께 골라지고 메뉴가 열린다.
    let v1 = e.at("V1", 100);
    e.right_click(v1);
    assert_eq!(e.app().project().selection().len(), 2);
    // 연결 해제는 누른 클립만 고른 채로 둬서 그것만 끌 수 있다.
    e.menu(&["연결 해제"]);
    assert_eq!(e.labels().last(), Some(&"연결 해제"));
    let video = e.app().project().sequence().unwrap().video_tracks()[0].clips()[0].id;
    assert_eq!(e.app().project().selection(), [video]);
    let to = e.at("V1", 160);
    e.drag(v1, to, Modifiers::NONE, Modifiers::NONE);
    assert_eq!(e.lane("V1"), [(60, 420, 0)]);
    assert_eq!(e.lane("A1"), [(0, 360, 0)]);
    // 메뉴의 사용은 클립을 끈다.
    let moved = e.at("V1", 200);
    e.right_click(moved);
    e.menu(&["✓ 사용"]);
    assert!(e.app().project().sequence().unwrap().video_tracks()[0].clips()[0].disabled);
    // 사용, 클립 이동, 연결 해제를 되돌린다.
    for _ in 0..3 {
        e.chord(Modifiers::COMMAND, Key::Z);
    }
    assert_eq!(e.app().project().history().iter().filter(|h| h.applied).count(), 1);

    // 두 클립 사이를 오른쪽으로 누르면 그 빈 구간이 골라지고, 리플 삭제로 닫힌다.
    e.cut_at(120);
    e.cut_at(240);
    let middle = e.at("V1", 180);
    e.click(middle);
    e.press(Key::Delete);
    e.right_click(middle);
    assert!(e.app().project().gap().is_some());
    e.menu(&["리플 삭제"]);
    assert_eq!(e.lane("V1"), [(0, 120, 0), (120, 240, 240)]);
}

#[test]
fn transitions_are_applied_at_the_playhead_selected_and_cleared() {
    let mut e = editor();
    let spans = |e: &Editor, name: &str| -> Vec<(i64, i64)> {
        let seq = e.app().project().sequence().unwrap();
        let t = seq.tracks().find(|t| t.name == name).unwrap();
        t.transitions()
            .iter()
            .map(|x| {
                let (s, e, _) = t.transition_span(x).unwrap();
                (s.0, e.0)
            })
            .collect()
    };
    // 재생 헤드를 컷에 두고 ⌘D는 영상, ⌘⇧D는 소리에 전환을 놓는다.
    e.cut_at(120);
    e.chord(Modifiers::COMMAND, Key::D);
    assert_eq!(e.labels().last(), Some(&"비디오 전환 적용"));
    assert_eq!(spans(&e, "V1"), [(105, 135)]);
    e.chord(Modifiers::COMMAND | Modifiers::SHIFT, Key::D);
    assert_eq!(e.labels().last(), Some(&"오디오 전환 적용"));
    assert_eq!(spans(&e, "A1"), [(105, 135)]);
    // 타임라인에 어두운 칸으로 그린다.
    let inside = e.at("V1", 110);
    let image = e.harness.render().expect("render");
    let c = image.get_pixel(inside.x as u32, inside.y as u32 + 10).0;
    assert!(c[0] < 120 && c[2] < 140, "{c:?}");

    // 누르면 골라지고 Delete로 지운다.
    e.click(inside);
    assert_eq!(e.app().project().selected_transitions().len(), 1);
    assert!(e.app().project().selection().is_empty());
    e.press(Key::Delete);
    assert_eq!(e.labels().last(), Some(&"지우기"));
    assert!(spans(&e, "V1").is_empty());
    assert_eq!(e.lane("V1"), [(0, 120, 0), (120, 360, 120)], "클립은 그대로다");

    // 클립을 고르고 ⌘D는 그 클립의 양 끝에 놓는다.
    let second = e.at("V1", 200);
    e.click(second);
    e.chord(Modifiers::COMMAND, Key::D);
    assert_eq!(spans(&e, "V1"), [(105, 135), (330, 360)]);
    // 편집점에서 먼 곳이면 알려 준다.
    e.chord(Modifiers::COMMAND | Modifiers::SHIFT, Key::A);
    let far = e.ruler(60);
    e.click(far);
    e.chord(Modifiers::COMMAND, Key::D);
    assert_eq!(spans(&e, "V1").len(), 2);
}

#[test]
fn overlapping_clips_crossfade_and_transitions_can_be_changed_in_the_real_player() {
    let mut e = flat_editor();
    let spans = |e: &Editor, name: &str| -> Vec<(i64, i64)> {
        let seq = e.app().project().sequence().unwrap();
        let t = seq.tracks().find(|t| t.name == name).unwrap();
        t.transitions()
            .iter()
            .map(|x| {
                let (s, e, _) = t.transition_span(x).unwrap();
                (s.0, e.0)
            })
            .collect()
    };
    let kind = |e: &Editor| e.app().project().sequence().unwrap().video_tracks()[0].transitions()[0].kind;
    // 어두운 클립을 끌어 밝은 클립 끝 30프레임(90–120)에 겹쳐 놓으면, 밝은 클립은 잘리지 않고 겹친
    // 30프레임 동안 서서히 바뀐다. 경계는 겹친 구간 가운데(105)다.
    let item = e
        .harness
        .get_by_role_and_label(eframe::egui::Role::ListItem, "dark.mov")
        .rect()
        .center();
    let to = e.edge("V1", 90, 0.0);
    e.drag(item, to, Modifiers::NONE, Modifiers::NONE);
    assert_eq!(e.lane("V1"), [(0, 105, 0), (105, 210, 15)]);
    assert_eq!(spans(&e, "V1"), [(90, 120)]);
    assert_eq!(spans(&e, "A1"), [(90, 120)], "소리도 크로스페이드");
    assert_eq!(kind(&e), katarina_core::TransitionKind::CrossDissolve);
    e.press(Key::Backslash);

    let shown = |e: &Editor| e.app().player_snapshot().and_then(|s| s.frame.clone());
    let settle = |e: &mut Editor, at: i64, done: &dyn Fn(f64) -> bool| -> f64 {
        let started = Instant::now();
        loop {
            e.harness.step();
            if let Some(f) = shown(e)
                && f.seq_frame.0 == at
                && done(brightness(&f))
            {
                return brightness(&f);
            }
            let now = shown(e).map(|f| (f.seq_frame.0, brightness(&f)));
            assert!(started.elapsed() < Duration::from_secs(20), "frame {at}: shows {now:?}");
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    // 멈춘 화면: 겹치기 전은 밝고, 겹친 가운데는 중간 밝기, 지나면 어둡다.
    let at = e.ruler(40);
    e.click(at);
    let light = settle(&mut e, 40, &|b| b > 150.0);
    let at = e.ruler(160);
    e.click(at);
    let dark = settle(&mut e, 160, &|b| b < 80.0);
    let at = e.ruler(105);
    e.click(at);
    let middle = (light + dark) / 2.0;
    settle(&mut e, 105, &|b| (b - middle).abs() < 8.0);

    // 재생하면 90부터 120까지 밝은 화면에서 어두운 화면으로 고르게 바뀐다.
    let start = e.ruler(80);
    e.click(start);
    e.press(Key::Space);
    let mut seen: Vec<(i64, f64)> = Vec::new();
    let started = Instant::now();
    while seen.last().is_none_or(|(n, _)| *n < 130) {
        e.harness.step();
        if let Some(f) = shown(&e)
            && seen.last().is_none_or(|(n, _)| *n != f.seq_frame.0)
        {
            seen.push((f.seq_frame.0, brightness(&f)));
        }
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "playback stalled: {seen:?}"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    e.press(Key::Space);
    let during: Vec<&(i64, f64)> = seen.iter().filter(|(n, _)| (90..120).contains(n)).collect();
    assert!(
        during.len() >= 10,
        "too few frames of the crossfade were shown: {seen:?}"
    );
    for (n, b) in &during {
        let want = light + (dark - light) * (n - 90) as f64 / 30.0;
        assert!((b - want).abs() < 8.0, "frame {n}: {b} vs {want}; {seen:?}");
    }

    // 효과 패널(프로젝트 옆 "효과" 탭)의 비디오 전환 ▸ 디졸브 ▸ 검정으로 물들이기를 경계에 끌어 놓으면
    // 그 자리의 전환이 바뀐다.
    e.harness.get_by_role_and_label(Role::Tab, "효과").click();
    e.steps(2);
    e.harness.get_by_label("비디오 전환").click();
    e.steps(2);
    e.harness.get_by_label("디졸브").click();
    e.steps(2);
    let item = e
        .harness
        .get_by_role_and_label(eframe::egui::Role::ListItem, "검정으로 물들이기")
        .rect()
        .center();
    let cut = e.at("V1", 105);
    e.drag(item, cut, Modifiers::NONE, Modifiers::NONE);
    assert_eq!(e.labels().last(), Some(&"비디오 전환 적용"));
    assert_eq!(spans(&e, "V1"), [(90, 120)], "컷 중앙에 30프레임");
    assert_eq!(kind(&e), katarina_core::TransitionKind::DipToBlack);
    let at = e.ruler(105);
    e.click(at);
    settle(&mut e, 105, &|b| b < light * 0.05);

    // 전환의 오른쪽 끝을 끌면 그쪽 길이만 바뀐다.
    let edge = e.edge("V1", 120, -2.0);
    let to = e.edge("V1", 130, -2.0);
    e.drag(edge, to, Modifiers::NONE, Modifiers::NONE);
    assert_eq!(e.labels().last(), Some(&"전환 지속 시간 설정"));
    assert_eq!(spans(&e, "V1"), [(90, 130)]);

    // 두 번 누르면 길이를 입력한다. Enter는 입력을 끝내고 적용한다.
    let middle = e.at("V1", 110);
    common::double_click(&mut e.harness, middle);
    e.steps(2);
    e.harness.get_by_label("전환 지속 시간 설정");
    // 타임라인의 믹스 볼륨도 숫자 칸이라 이름으로 찾는다.
    e.harness
        .get_by_role_and_label(eframe::egui::Role::SpinButton, "길이")
        .click();
    e.steps(2);
    e.harness
        .get_by_role_and_label(eframe::egui::Role::SpinButton, "길이")
        .type_text("20");
    e.steps(1);
    e.harness.key_press(Key::Enter);
    e.steps(2);
    // 컷 앞 15·뒤 25(40)에서 20으로: 양쪽이 같이 10씩 준다.
    assert_eq!(spans(&e, "V1"), [(100, 120)]);

    // 오른쪽 클릭으로 교차 디졸브로 되돌린다.
    let box_at = e.at("V1", 110);
    e.right_click(box_at);
    e.menu(&["교차 디졸브"]);
    assert_eq!(e.labels().last(), Some(&"교차 디졸브 적용"));
    assert_eq!(kind(&e), katarina_core::TransitionKind::CrossDissolve);

    // 효과 패널의 항목을 두 번 누르면 고른 클립의 양 끝(전환이 없는 곳)에 놓는다.
    let first = e.at("V1", 40);
    e.click(first);
    common::double_click_item(&mut e.harness, "교차 디졸브");
    e.steps(2);
    assert_eq!(spans(&e, "V1"), [(0, 30), (100, 120)]);
}

#[test]
fn clips_show_a_thumbnail_and_a_waveform() {
    let mut e = editor();
    let started = Instant::now();
    loop {
        e.steps(1);
        if !e.app().is_drawing_overviews() {
            break;
        }
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "the overviews did not finish"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    e.steps(2);
    let image = e.harness.render().expect("render");
    let pixel = |p: Pos2| {
        let c = image.get_pixel(p.x as u32, p.y as u32).0;
        [c[0], c[1], c[2]]
    };
    let iris = [0x1d, 0x4a, 0x64];
    // 영상 클립: 이름 줄 아래 왼쪽에 머리 프레임(0번)이 보인다. 무늬의 아래 절반은 회색이다
    // (색 변환에 따라 채널끼리 몇 단계 다를 수 있다. Windows에서는 [95, 93, 96]).
    let head = e.edge("V1", 0, 20.0) + eframe::egui::vec2(0.0, 18.0);
    let shown = pixel(head);
    let spread = shown.iter().max().unwrap() - shown.iter().min().unwrap();
    assert!(shown != iris && spread <= 8 && shown[0] > 60, "{shown:?}");
    // 소리 클립: 신호음(0.5초마다)이 울리는 자리의 바닥에는 반쯤 어두운 파형이 있고,
    // 조용한 자리에는 없다.
    let bottom = |frame: f64| {
        let p = e.edge("A1", 0, 0.0);
        let x = p.x + (e.edge("A1", 30, 0.0).x - p.x) * (frame / 30.0) as f32;
        let seq = e.app().project().sequence().unwrap();
        let lane = e.app().timeline().lane_point(seq, "A1", 0).unwrap();
        Pos2::new(x, lane.y + 56.0 / 2.0 - 4.0)
    };
    assert_eq!(pixel(bottom(15.6)), [iris[0] / 2, iris[1] / 2, iris[2] / 2]);
    assert_eq!(pixel(bottom(22.0)), iris);
}

/// 화면에 보이는 프로그램 프레임의 평균 밝기(초록 채널).
fn brightness(frame: &katarina_media::VideoFrame) -> f64 {
    let sum: f64 = frame.rgba.as_chunks::<4>().0.iter().map(|p| f64::from(p[1])).sum();
    sum / f64::from(frame.width * frame.height)
}

#[test]
fn the_program_monitor_shows_the_fade_while_paused_and_playing() {
    let mut e = editor();
    let shown = |e: &Editor| e.app().player_snapshot().and_then(|s| s.frame.clone());
    // 화면이 `at`의 새 프레임으로 바뀔 때까지 그린다(편집 전 프레임이 잠시 남아 있을 수 있다).
    let settle = |e: &mut Editor, at: i64, done: &dyn Fn(f64) -> bool| -> f64 {
        let started = Instant::now();
        loop {
            e.harness.step();
            if let Some(f) = shown(e)
                && f.seq_frame.0 == at
                && done(brightness(&f))
            {
                return brightness(&f);
            }
            assert!(started.elapsed() < Duration::from_secs(20), "frame {at} never settled");
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    e.cut_at(120);
    let before = settle(&mut e, 120, &|b| b > 40.0);
    // 컷에 ⌘D는 교차 디졸브다. 같은 영상을 나눈 두 조각 사이라 화면은 그대로 이어진다.
    e.chord(Modifiers::COMMAND, Key::D);
    assert_eq!(e.labels().last(), Some(&"비디오 전환 적용"));
    settle(&mut e, 120, &|b| (b - before).abs() < 3.0);
    // 오른쪽 클릭으로 검정으로 물들이기로 바꾸면 들어오는 클립의 첫 프레임은 검은 화면이다.
    let box_at = e.at("V1", 120);
    e.right_click(box_at);
    e.menu(&["검정으로 물들이기"]);
    settle(&mut e, 120, &|b| b < 1.0);
    // 재생하면 컷 앞뒤로 어두워졌다가 밝아진다.
    let start = e.ruler(95);
    e.click(start);
    e.press(Key::Space);
    let mut seen: Vec<(i64, f64)> = Vec::new();
    let started = Instant::now();
    while seen.last().is_none_or(|(n, _)| *n < 140) {
        e.harness.step();
        if let Some(f) = shown(&e)
            && seen.last().is_none_or(|(n, _)| *n != f.seq_frame.0)
        {
            seen.push((f.seq_frame.0, brightness(&f)));
        }
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "playback stalled: {seen:?}"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    let at = |n: i64| seen.iter().find(|(f, _)| *f == n).map(|(_, b)| *b);
    for n in [115, 118, 120, 122, 125] {
        if let Some(b) = at(n) {
            assert!(
                b < before * 0.5,
                "frame {n} is not faded: {b} (unfaded {before}); {seen:?}"
            );
        }
    }
    assert!(
        seen.iter().any(|(n, _)| (114..=126).contains(n)),
        "no frame of the fade was shown: {seen:?}"
    );
}

#[test]
fn edit_points_are_picked_and_trimmed_from_the_keyboard_and_the_trim_monitor() {
    use egui_kittest::kittest::Queryable;
    use katarina_core::{Edge, TrimKind};
    let mut e = editor();
    e.cut_at(120);
    let p = e.ruler(110);
    e.click(p);
    // 트림 편집(⇧T): 재생 헤드에 가장 가까운 컷(120)의 롤 편집점을 V1·A1에서 고르고, 프로그램 모니터가 트림
    // 모니터가 된다.
    e.chord(Modifiers::SHIFT, Key::T);
    let points = e.app().edit_points().to_vec();
    assert_eq!(points.len(), 2);
    assert!(points.iter().all(|p| p.kind == TrimKind::Roll));
    e.harness.get_by_label("기본 전환 적용");
    // ⌥→는 한 프레임, ⌥⇧→는 다섯 프레임 굴린다. 트림 모니터의 +1도.
    e.chord(Modifiers::ALT, Key::ArrowRight);
    assert_eq!(e.lane("V1"), [(0, 121, 0), (121, 360, 121)]);
    assert_eq!(e.labels().last(), Some(&"앞으로 트림"));
    e.chord(Modifiers::ALT | Modifiers::SHIFT, Key::ArrowRight);
    assert_eq!(e.lane("A1"), [(0, 126, 0), (126, 360, 126)]);
    e.harness.get_by_label("+1").click();
    e.steps(2);
    assert_eq!(e.lane("V1"), [(0, 127, 0), (127, 360, 127)]);
    // E: 재생 헤드(110)까지.
    e.press(Key::E);
    assert_eq!(e.lane("V1"), [(0, 110, 0), (110, 360, 110)]);
    assert_eq!(e.labels().last(), Some(&"선택한 편집을 재생 헤드까지 확장"));
    // 트림 모드 종료.
    e.harness.get_by_label("트림 모드 종료").click();
    e.steps(2);
    assert!(e.app().edit_points().is_empty());

    // 선택 도구로 끝을 누르면 그 끝의 다듬기 편집점(연결된 소리도)을 고른다. ⌥←는 끝을 당겨 간격을 남긴다.
    let p = e.edge("V1", 110, -3.0);
    e.click(p);
    let points = e.app().edit_points().to_vec();
    assert_eq!(points.len(), 2);
    assert!(points.iter().all(|p| p.kind == TrimKind::Trim && p.edge == Edge::Out));
    assert!(e.app().project().selection().is_empty());
    e.chord(Modifiers::ALT, Key::ArrowLeft);
    assert_eq!(e.lane("V1"), [(0, 109, 0), (110, 360, 110)]);
    assert_eq!(e.lane("A1"), e.lane("V1"));
    e.chord(Modifiers::COMMAND, Key::Z);
    // 빈 곳을 누르면 편집점을 놓는다.
    let p = e.at("V2", 50);
    e.click(p);
    assert!(e.app().edit_points().is_empty());

    // Q: 재생 헤드(150)와 앞 편집점(110) 사이를 지우고 당긴다.
    let p = e.ruler(150);
    e.click(p);
    e.press(Key::Q);
    assert_eq!(e.lane("V1"), [(0, 110, 0), (110, 320, 150)]);
    assert_eq!(e.labels().last(), Some(&"이전 편집점을 재생 헤드까지 리플 트림"));
    assert_eq!(e.app().project().playhead(), katarina_core::SeqFrame(110));
    common::check_names(&e.harness);
}

#[test]
fn scene_edit_detection_finds_the_hard_cuts_in_the_background_and_cuts_there() {
    // 서로 다른 세 장면(움직이는 시험 무늬, 컬러 바, RGB 시험 무늬)을 1초씩 이은 3초짜리 영상.
    let dir = tempfile::tempdir().unwrap();
    let tools = kit::tools();
    let path = dir.path().join("장면.mp4");
    kit::run(
        std::process::Command::new(&tools.ffmpeg)
            .args(["-hide_banner", "-loglevel", "error", "-y"])
            .args(["-f", "lavfi", "-i", "testsrc2=s=320x180:r=30:d=1"])
            .args(["-f", "lavfi", "-i", "smptebars=s=320x180:r=30:d=1"])
            .args(["-f", "lavfi", "-i", "rgbtestsrc=s=320x180:r=30:d=1"])
            .args(["-filter_complex", "[0][1][2]concat=n=3:v=1:a=0"])
            .args(["-c:v", "libx264", "-pix_fmt", "yuv420p"])
            .arg(&path),
    );
    let imports: Rc<RefCell<VecDeque<PathBuf>>> = Rc::new(RefCell::new(VecDeque::from([path])));
    let services = Services {
        pick_import: Box::new(move || imports.borrow_mut().pop_front()),
        ..common::services()
    };
    let mut harness = common::harness(services);
    harness.step();
    harness.key_press_modifiers(Modifiers::COMMAND, Key::I);
    let started = Instant::now();
    while harness.state().project().duration() != 90 {
        harness.step();
        assert!(started.elapsed() < Duration::from_secs(20), "the clip did not load");
        std::thread::sleep(Duration::from_millis(5));
    }
    let mut e = Editor { harness, _dir: dir };
    e.steps(2);
    // 클립을 고르기 전에는 할 수 없다.
    e.menu(&["클립"]);
    assert!(e.harness.get_by_label("장면 편집 감지…").accesskit_node().is_disabled());
    e.harness.key_press(Key::Escape);
    e.steps(2);
    let p = e.at("V1", 10);
    e.click(p);
    e.open_dialog(&["클립", "장면 편집 감지…"]);
    common::check_names(&e.harness);
    // 기본은 자르기만. 마커도 만든다.
    e.harness.get_by_label("감지된 각 컷 지점에 클립 마커 만들기").click();
    e.steps(2);
    e.harness.get_by_role_and_label(Role::Button, "확인").click();
    e.steps(2);
    let started = Instant::now();
    while e.app().project().history().last().map(|h| h.label) != Some("장면 편집 감지") {
        e.steps(1);
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "scene edit detection did not finish"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(e.lane("V1"), [(0, 30, 0), (30, 60, 30), (60, 90, 60)]);
    let file = e.app().project().assets()[0].id;
    let markers = e
        .app()
        .project()
        .markers_of(katarina_core::MarkerOwner::Source(file))
        .unwrap();
    let rate = katarina_core::FrameRate::new(30, 1).unwrap();
    let at: Vec<_> = markers.iter().map(|m| m.at).collect();
    assert_eq!(at, [rate.frame_to_tick(30), rate.frame_to_tick(60)]);
}
