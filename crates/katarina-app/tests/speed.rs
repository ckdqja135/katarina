//! 속도/지속 시간(⌘R)과 비디오 옵션(프레임 고정, 프레임에 맞춤·채우기)을 실제 앱으로: 대화상자로 바꾸면
//! 클립 길이와 프로그램 모니터에 보이는 원본 장이 바뀐다.

mod common;

use std::time::{Duration, Instant};

use eframe::egui::{Key, Modifiers, Pos2, Role};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use katarina_app::{KatarinaApp, Services};
use katarina_core::SeqFrame;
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

    /// `from`에서 눌러 `to`까지 끌고 놓는다.
    fn drag(&mut self, from: Pos2, to: Pos2) {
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

    fn edge(&self, track: &str, frame: i64) -> Pos2 {
        let seq = self.app().project().sequence().unwrap();
        self.app().timeline().edge_point(seq, track, frame).unwrap()
    }

    fn seek(&mut self, frame: i64) {
        let p = self.app().timeline().ruler_point(frame).unwrap();
        self.click(p);
        assert_eq!(self.app().project().playhead(), SeqFrame(frame));
    }

    fn labels(&self) -> Vec<&'static str> {
        self.app().project().history().iter().map(|h| h.label).collect()
    }

    /// V1의 클립들: (시작, 끝).
    fn video(&self) -> Vec<(i64, i64)> {
        let seq = self.app().project().sequence().unwrap();
        seq.video_tracks()[0]
            .clips()
            .iter()
            .map(|c| (c.start.0, c.end().0))
            .collect()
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
fn speed_duration_changes_the_clip_and_what_the_monitor_shows() {
    let mut e = editor();
    // ⌘R: 속도/지속 시간. 200%로 하면 12초가 6초가 되고 60에는 원본 120이 보인다.
    e.harness.key_press_modifiers(Modifiers::COMMAND, Key::R);
    e.steps(3);
    common::check_names(&e.harness);
    e.type_number("속도", "200");
    e.confirm();
    assert_eq!(e.labels().last(), Some(&"속도/지속 시간"));
    assert_eq!(e.video(), [(0, 180)]);
    assert_eq!(e.source_shown_at(60), 120);

    // 길이를 4초로 입력하면 300%(120장)가 된다.
    e.harness.key_press_modifiers(Modifiers::COMMAND, Key::R);
    e.steps(3);
    e.type_number("길이", "00:00:04:00");
    e.confirm();
    assert_eq!(e.video(), [(0, 120)]);
    let speed = e.app().project().sequence().unwrap().video_tracks()[0].clips()[0]
        .pace
        .speed;
    assert_eq!(speed, 30_000);

    // 역방향 속도(100%로): 처음에 원본의 끝이 보인다.
    e.harness.key_press_modifiers(Modifiers::COMMAND, Key::R);
    e.steps(3);
    e.type_number("속도", "100");
    e.harness.get_by_label("역방향 속도").click();
    e.steps(2);
    e.confirm();
    assert_eq!(e.video(), [(0, 360)]);
    assert_eq!(e.source_shown_at(10), 349);
}

#[test]
fn video_options_hold_a_frame_and_fill_the_picture() {
    let mut e = editor();
    // 클립 ▸ 비디오 옵션 ▸ 프레임 고정 추가: 100에서 나뉘고 뒤쪽은 원본 100에 멈춘다.
    e.seek(100);
    e.menu(&["클립", "비디오 옵션", "프레임 고정 추가"]);
    assert_eq!(e.labels().last(), Some(&"프레임 고정 추가"));
    assert_eq!(e.video(), [(0, 100), (100, 360)]);
    assert_eq!(e.source_shown_at(250), 100);
    e.harness.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    e.steps(2);

    // 프레임 고정 세그먼트 삽입: 100에 2초를 끼우고 뒤를 민다.
    e.seek(100);
    let clip = e.lane("V1", 200);
    e.click(clip);
    e.menu(&["클립", "비디오 옵션", "프레임 고정 세그먼트 삽입"]);
    assert_eq!(e.video(), [(0, 100), (100, 160), (160, 420)]);
    assert_eq!(e.source_shown_at(130), 100);

    // 프레임 채우기: 세로 화면(180×320)으로 바꾼 뒤 채우면 가로 영상이 화면을 다 덮는 비율(316.1%)이 된다.
    e.menu(&["시퀀스", "시퀀스 설정…"]);
    e.steps(2);
    e.type_number("프레임 크기 가로", "180");
    e.type_number("프레임 크기 세로", "320");
    e.confirm();
    let clip = e.lane("V1", 300);
    e.click(clip);
    e.menu(&["클립", "비디오 옵션", "프레임 채우기"]);
    assert_eq!(e.labels().last(), Some(&"프레임 채우기"));
    let effects = e.app().project().sequence().unwrap().video_tracks()[0].clips()[2].effects;
    assert_eq!((effects.scale, effects.position), (3161, None));
    // 프레임에 맞춤은 다시 100%.
    e.menu(&["클립", "비디오 옵션", "프레임에 맞춤"]);
    let effects = e.app().project().sequence().unwrap().video_tracks()[0].clips()[2].effects;
    assert_eq!(effects.scale, 1000);
    // 프레임 크기로 비율 조정(켜져 있다)을 끄면 원본 크기가 기준이 된다.
    e.menu(&["클립", "비디오 옵션", "✓ 프레임 크기로 비율 조정"]);
    assert_eq!(e.labels().last(), Some(&"프레임 크기로 비율 조정"));
    let effects = e.app().project().sequence().unwrap().video_tracks()[0].clips()[2].effects;
    assert!(!effects.scale_to_frame);
    e.menu(&["클립", "비디오 옵션", "프레임 크기로 비율 조정"]);
    let effects = e.app().project().sequence().unwrap().video_tracks()[0].clips()[2].effects;
    assert!(effects.scale_to_frame);
    // 필드 옵션…: 필드 우선순위 반전과 깜박임 제거를 저장하고, 다시 열면 그 값이 보인다.
    e.menu(&["클립", "비디오 옵션", "필드 옵션…"]);
    e.steps(2);
    e.harness.get_by_label("필드 우선순위 반전").click();
    e.harness.get_by_label("깜박임 제거").click();
    e.steps(2);
    e.confirm();
    assert_eq!(e.labels().last(), Some(&"필드 옵션"));
    let field = e.app().project().sequence().unwrap().video_tracks()[0].clips()[2]
        .effects
        .field;
    assert_eq!(
        field,
        katarina_core::FieldOptions {
            reverse_dominance: true,
            processing: katarina_core::FieldProcessing::FlickerRemoval,
        }
    );
    // 시간 보간: 처음에는 프레임 샘플링에 표시가 있고, 프레임 혼합을 고르면 표시가 옮겨 간다.
    e.menu(&["클립", "비디오 옵션", "시간 보간", "프레임 혼합"]);
    assert_eq!(e.labels().last(), Some(&"시간 보간: 프레임 혼합"));
    let effects = e.app().project().sequence().unwrap().video_tracks()[0].clips()[2].effects;
    assert_eq!(effects.interpolation, katarina_core::TimeInterpolation::FrameBlending);
    e.menu(&["클립", "비디오 옵션", "시간 보간", "✓ 프레임 혼합"]);
    assert_eq!(e.labels().last(), Some(&"시간 보간: 프레임 혼합"));
    e.menu(&["클립", "비디오 옵션", "시간 보간", "광학 흐름"]);
    let effects = e.app().project().sequence().unwrap().video_tracks()[0].clips()[2].effects;
    assert_eq!(effects.interpolation, katarina_core::TimeInterpolation::OpticalFlow);
}

/// 속도 조정 도구(R, FilmCraft·프리미어와 같다): 클립 끝을 끌면 같은 원본을 새 길이에 보이도록 속도가 바뀌고, 연결된
/// 소리도 함께 바뀐다.
#[test]
fn the_rate_stretch_tool_changes_speed_by_dragging_an_edge() {
    let mut e = editor();
    e.harness.key_press(Key::R);
    e.steps(2);
    assert_eq!(e.app().tool(), katarina_app::timeline::Tool::RateStretch);
    let (from, to) = (e.edge("V1", 360), e.edge("V1", 180));
    e.drag(from, to);
    assert_eq!(e.video(), [(0, 180)]);
    let seq = e.app().project().sequence().unwrap();
    let audio = &seq.audio_tracks()[0].clips()[0];
    assert_eq!((audio.start.0, audio.end().0, audio.pace.speed), (0, 180, 20_000));
    assert_eq!(e.labels().last(), Some(&"속도 조정"));
    // 200%: 시퀀스 90에는 원본 180이 보인다.
    assert_eq!(e.source_shown_at(90), 180);
}
