//! 채널 맵과 트랙 믹서를 실제 앱으로: 클립 수정 ▸ 오디오 채널 대화상자(Shift+G), 모노로 분리.

mod common;

use std::time::{Duration, Instant};

use eframe::egui::{Key, Modifiers, Pos2, Role};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use katarina_app::{KatarinaApp, Services};
use katarina_core::{AudioChannels, Clip, TrackKind};
use katarina_testkit::{self as kit, ClipSpec};

struct Editor {
    harness: Harness<'static, KatarinaApp>,
    _dir: tempfile::TempDir,
}

/// 12초 영상을 가져와 V1·A1에 놓고 A1 클립을 고른 편집 화면.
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
    let clip = e.lane("A1", 200);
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

    fn labels(&self) -> Vec<&'static str> {
        self.app().project().history().iter().map(|h| h.label).collect()
    }

    /// 트랙 종류의 첫 클립.
    fn first(&self, kind: TrackKind) -> Clip {
        let seq = self.app().project().sequence().unwrap();
        seq.tracks().find(|t| t.kind == kind).unwrap().clips()[0].clone()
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

    fn press(&mut self, role: Role, label: &str) {
        self.harness.get_by_role_and_label(role, label).click();
        self.steps(3);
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

    fn center(&self, role: Role, label: &str) -> Pos2 {
        self.harness.get_by_role_and_label(role, label).rect().center()
    }

    /// `from`에서 `to`까지 끈다.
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

    /// 수식 키를 누른 채 누른다.
    fn click_with(&mut self, p: Pos2, modifiers: Modifiers) {
        use eframe::egui::{Event, PointerButton};
        self.harness.event(Event::ModifiersChanged(modifiers));
        self.harness.hover_at(p);
        self.steps(2);
        for pressed in [true, false] {
            self.harness.event(Event::PointerButton {
                pos: p,
                button: PointerButton::Primary,
                pressed,
                modifiers,
            });
            self.steps(1);
        }
        self.harness.event(Event::ModifiersChanged(Modifiers::NONE));
        self.steps(2);
    }

    fn track(&self, n: usize) -> katarina_core::Track {
        self.app().project().sequence().unwrap().audio_tracks()[n].clone()
    }

    fn has(&self, role: Role, label: &str) -> bool {
        self.harness.query_by_role_and_label(role, label).is_some()
    }

    fn checked(&self, label: &str) -> bool {
        self.harness
            .get_by_role_and_label(Role::CheckBox, label)
            .accesskit_node()
            .toggled()
            .is_some_and(|t| t == eframe::egui::accesskit::Toggled::True)
    }
}

#[test]
fn audio_channels_on_timeline_clips_picks_the_channels_they_play() {
    let mut e = editor();
    // Shift+G: 고른 오디오 클립이 재생할 채널(채널 1·2, 둘 다 골라진 채로 연다).
    e.harness.key_press_modifiers(Modifiers::SHIFT, Key::G);
    e.steps(3);
    assert!(e.has(Role::CheckBox, "채널 1") && e.has(Role::CheckBox, "채널 2"));
    assert!(e.checked("채널 1") && e.checked("채널 2"));
    common::check_names(&e.harness);
    e.press(Role::CheckBox, "채널 1");
    assert!(!e.checked("채널 1"));
    e.press(Role::Button, "확인");
    assert!(!e.has(Role::CheckBox, "채널 1"), "the dialog closes");
    assert_eq!(e.first(TrackKind::Audio).channels, [1]);
    // 고른 영상 클립은 그대로다.
    assert!(e.first(TrackKind::Video).channels.is_empty());
    assert_eq!(e.labels().last(), Some(&"오디오 채널 수정"));
    // Esc는 아무것도 바꾸지 않고 닫는다.
    let steps = e.labels().len();
    e.harness.key_press_modifiers(Modifiers::SHIFT, Key::G);
    e.steps(3);
    e.press(Role::CheckBox, "채널 2");
    e.harness.key_press(Key::Escape);
    e.steps(3);
    assert!(!e.has(Role::CheckBox, "채널 1"));
    assert_eq!(e.labels().len(), steps);
    // Enter는 확인이다: 둘 다 끄면 기본(빈 목록)이다.
    e.harness.key_press_modifiers(Modifiers::SHIFT, Key::G);
    e.steps(3);
    e.press(Role::CheckBox, "채널 1");
    e.press(Role::CheckBox, "채널 2");
    e.harness.key_press(Key::Enter);
    e.steps(3);
    assert!(e.first(TrackKind::Audio).channels.is_empty());
}

#[test]
fn audio_channels_on_a_project_item_sets_its_map_and_breakout_makes_mono_items() {
    let mut e = editor();
    e.menu(&["창", "프로젝트"]);
    assert_eq!(e.app().focused_panel(), Some(katarina_app::dock::Panel::Project));
    e.menu(&["클립", "수정", "오디오 채널…"]);
    // 대화상자는 처음 그리는 프레임에 크기만 잰다.
    e.steps(1);
    // 프로젝트 항목: 형식, 클립 수, 소스 채널 표(기본 스테레오: 클립 1이 채널 1·2).
    assert!(e.has(Role::RadioButton, "모노") && e.has(Role::SpinButton, "오디오 클립 수"));
    assert!(e.checked("클립 1 채널 1") && e.checked("클립 1 채널 2"));
    common::check_names(&e.harness);
    e.press(Role::RadioButton, "모노");
    assert!(e.checked("클립 1 채널 1") && !e.checked("클립 1 채널 2"));
    assert!(e.checked("클립 2 채널 2"));
    // 채널이 없는 클립이 있으면 확인할 수 없다.
    e.press(Role::CheckBox, "클립 2 채널 2");
    assert!(
        e.harness
            .get_by_role_and_label(Role::Button, "확인")
            .accesskit_node()
            .is_disabled()
    );
    e.press(Role::CheckBox, "클립 2 채널 2");
    e.press(Role::Button, "확인");
    let asset = e.app().project().assets()[0].clone();
    let map = asset.channel_map.expect("a channel map");
    assert_eq!(map.format, AudioChannels::Mono);
    assert_eq!(map.clips, [vec![0], vec![1]]);
    assert_eq!(e.labels().last(), Some(&"오디오 채널 수정"));
    // 이미 놓인 클립은 그대로다.
    assert!(e.first(TrackKind::Audio).channels.is_empty());

    // 모노로 분리: 채널마다 항목 하나(왼쪽, 오른쪽)를 만들고 마지막 것을 고른다.
    e.menu(&["클립", "오디오 옵션", "모노로 분리"]);
    let names: Vec<String> = e.app().project().assets().iter().map(|a| a.name()).collect();
    assert_eq!(names, ["원본.mp4", "원본.mp4 왼쪽", "원본.mp4 오른쪽"]);
    assert_eq!(e.labels().last(), Some(&"모노로 분리"));
}

#[test]
fn the_audio_track_mixer_sets_volume_pan_mute_solo_record_and_mode() {
    let mut e = editor();
    // Shift+6: 오디오 트랙 믹서(오디오 트랙마다 스트립, 맨 끝에 믹스).
    e.harness.key_press_modifiers(Modifiers::SHIFT, Key::Num6);
    e.steps(3);
    assert_eq!(
        e.app().focused_panel(),
        Some(katarina_app::dock::Panel::AudioTrackMixer)
    );
    for strip in ["A1", "A2", "A3", "믹스"] {
        assert!(e.has(Role::Slider, &format!("{strip} 볼륨 페이더")), "{strip}");
    }
    assert!(!e.has(Role::Slider, "믹스 팬 노브"), "the Mix has no pan");
    assert!(e.has(Role::Button, "시작 표시(In)로 이동") && e.has(Role::Button, "끝 표시(Out)로 이동"));
    common::check_names(&e.harness);

    // 페이더를 아래로 끌면 놓을 때 한 번 바뀐다(작업 내역 한 단계).
    let steps = e.labels().len();
    let cap = e.center(Role::Slider, "A1 볼륨 페이더");
    e.drag(cap, cap + eframe::egui::vec2(0.0, 40.0));
    assert!(e.track(0).volume < -30, "{}", e.track(0).volume);
    assert_eq!(e.labels().len(), steps + 1);
    assert_eq!(e.labels().last(), Some(&"트랙 믹서 조정"));
    // 두 번 누르면 0 dB.
    let cap = e.center(Role::Slider, "A1 볼륨 페이더");
    common::double_click(&mut e.harness, cap);
    assert_eq!(e.track(0).volume, 0);
    // 값 칸: 볼륨과 팬을 입력한다(계산도 받는다). 입력은 한 단계다.
    let steps = e.labels().len();
    e.type_number("A1 볼륨", "-3*2");
    assert_eq!(e.track(0).volume, -60);
    assert_eq!(e.labels().len(), steps + 1);
    e.type_number("A1 팬", "50");
    assert_eq!(e.track(0).pan, 500);
    // 팬 노브를 오른쪽으로 끌면 오른쪽으로(1점에 1).
    let knob = e.center(Role::Slider, "A2 팬 노브");
    e.drag(knob, knob + eframe::egui::vec2(30.0, 0.0));
    assert_eq!(e.track(1).pan, 300);
    // M·S·R.
    e.press(Role::Button, "A1 트랙 음소거");
    e.press(Role::Button, "A2 트랙 솔로");
    e.press(Role::Button, "A3 녹음 활성화");
    assert!(e.track(0).muted && e.track(1).solo && e.track(2).record_arm);
    assert_eq!(e.labels().last(), Some(&"트랙 믹서 설정"));
    // 자동화 모드(저장만 한다).
    e.press(Role::ComboBox, "A1 자동화 모드");
    e.harness.get_by_label("끔").click();
    e.steps(3);
    assert_eq!(e.track(0).automation, katarina_core::AutomationMode::Off);
    // 믹스 볼륨.
    e.type_number("믹스 볼륨", "-6");
    assert_eq!(e.app().project().sequence().unwrap().mix().volume, -60);

    // ☰ ▸ 트랙 표시/숨기기…: A2를 숨기고, 모두 표시로 되돌린다. 믹스는 목록에 없다.
    e.press(Role::Button, "오디오 트랙 믹서 메뉴");
    e.harness.get_by_label("트랙 표시/숨기기…").click();
    e.steps(3);
    assert!(!e.has(Role::CheckBox, "믹스"));
    e.press(Role::CheckBox, "A2");
    assert!(!e.has(Role::Slider, "A2 볼륨 페이더"));
    assert!(e.has(Role::Slider, "A3 볼륨 페이더"));
    e.harness.get_by_label("모두 표시").click();
    e.steps(3);
    assert!(e.has(Role::Slider, "A2 볼륨 페이더"));
    e.harness.get_by_label("확인").click();
    e.steps(3);
    assert!(!e.has(Role::CheckBox, "A2"));
}

#[test]
fn track_keyframe_lanes_are_shown_added_moved_and_deleted_on_the_timeline() {
    let mut e = editor();
    let a1 = e.track(0).id;
    // 헤더의 ◆ ▸ 트랙 키프레임 ▸ 볼륨.
    e.press(Role::Button, "A1 키프레임 표시");
    e.harness.get_by_label("볼륨").click();
    e.steps(3);
    assert_eq!(e.app().timeline().shown_lane(a1), Some(katarina_core::Lane::Volume));
    common::check_names(&e.harness);
    // ⌘-클릭으로 키프레임을 넣는다(띠의 높이가 값, 볼륨은 페이더 눈금).
    let point = |e: &Editor, frame: f64, n: f32| {
        let seq = e.app().project().sequence().unwrap();
        e.app().timeline().lane_band_point(seq, "A1", frame, n).unwrap()
    };
    let p = point(&e, 60.0, 0.76);
    e.click_with(p, Modifiers::COMMAND);
    let p = point(&e, 200.0, 0.38);
    e.click_with(p, Modifiers::COMMAND);
    let keys = e.track(0).lanes.volume.clone();
    assert_eq!(keys.len(), 2, "{keys:?}");
    assert!(keys[0].value.abs() <= 2 && (keys[1].value + 200).abs() <= 3, "{keys:?}");
    assert_eq!(e.labels().last(), Some(&"트랙 키프레임 추가"));
    // 마름모를 끌면 시간과 값이 함께 옮겨진다(작업 내역 한 단계).
    let steps = e.labels().len();
    let diamond = e.center(Role::Button, "A1 볼륨 키프레임 2");
    e.drag(diamond, diamond + eframe::egui::vec2(-20.0, -6.0));
    let moved = e.track(0).lanes.volume[1];
    assert!(moved.at < keys[1].at && moved.value > keys[1].value, "{moved:?}");
    assert_eq!(e.labels().len(), steps + 1);
    assert_eq!(e.labels().last(), Some(&"트랙 키프레임 이동"));
    // 오른쪽 클릭 ▸ 삭제.
    let diamond = e.center(Role::Button, "A1 볼륨 키프레임 1");
    e.harness.hover_at(diamond);
    e.steps(1);
    for pressed in [true, false] {
        e.harness.event(eframe::egui::Event::PointerButton {
            pos: diamond,
            button: eframe::egui::PointerButton::Secondary,
            pressed,
            modifiers: Modifiers::NONE,
        });
    }
    e.steps(3);
    e.harness.get_by_label("삭제").click();
    e.steps(3);
    assert_eq!(e.track(0).lanes.volume.len(), 1);
    assert_eq!(e.labels().last(), Some(&"트랙 키프레임 삭제"));
    // 클립 키프레임으로 돌아가면 줄이 사라진다.
    e.press(Role::Button, "A1 키프레임 표시");
    e.harness.get_by_label("클립 키프레임").click();
    e.steps(3);
    assert_eq!(e.app().timeline().shown_lane(a1), None);
    assert!(!e.has(Role::Button, "A1 볼륨 키프레임 1"));

    // 오디오 칸 아래의 믹스 줄: 값을 입력하면 믹스 볼륨이 바뀐다.
    e.type_number("타임라인 믹스 볼륨", "-4.5");
    assert_eq!(e.app().project().sequence().unwrap().mix().volume, -45);
    assert_eq!(e.labels().last(), Some(&"트랙 믹서 조정"));
}

#[test]
fn submix_strips_take_tracks_and_normalize_mix_track_meets_its_target() {
    let mut e = editor();
    // 시퀀스 ▸ 오디오 서브믹스 트랙 추가(두 번): 믹스 앞에 스트립이 생기고, 서브믹스에는 녹음 단추가 없다.
    for _ in 0..2 {
        e.menu(&["시퀀스", "오디오 서브믹스 트랙 추가"]);
    }
    assert_eq!(e.labels().last(), Some(&"오디오 서브믹스 트랙 추가"));
    e.harness.key_press_modifiers(Modifiers::SHIFT, Key::Num6);
    e.steps(3);
    for strip in ["서브믹스 1", "서브믹스 2"] {
        assert!(e.has(Role::Slider, &format!("{strip} 볼륨 페이더")), "{strip}");
        assert!(e.has(Role::Button, &format!("{strip} 트랙 음소거")));
        assert!(!e.has(Role::Button, &format!("{strip} 녹음 활성화")));
    }
    assert!(!e.has(Role::ComboBox, "믹스 출력 지정"));
    common::check_names(&e.harness);
    let submix = |e: &Editor, n: usize| e.app().project().sequence().unwrap().submix_tracks()[n].id;

    // 출력 지정: A1 → 서브믹스 1. 서브믹스 2는 그 앞의 서브믹스로 보낼 수 없다.
    e.press(Role::ComboBox, "A1 출력 지정");
    e.harness.get_by_label("서브믹스 1").click();
    e.steps(3);
    assert_eq!(e.track(0).output, Some(submix(&e, 0)));
    assert_eq!(e.labels().last(), Some(&"트랙 믹서 설정"));
    e.press(Role::ComboBox, "서브믹스 2 출력 지정");
    assert!(e.harness.query_by_label("서브믹스 1").is_none());
    e.harness.key_press(Key::Escape);
    e.steps(2);

    // 서브믹스 이름을 오른쪽 단추로 눌러 지우면 A1은 믹스로 간다.
    let name = e.center(Role::Button, "서브믹스 1 서브믹스");
    let button = |pressed| eframe::egui::Event::PointerButton {
        pos: name,
        button: eframe::egui::PointerButton::Secondary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    e.harness.hover_at(name);
    e.steps(1);
    e.harness.event(button(true));
    e.steps(1);
    e.harness.event(button(false));
    e.steps(3);
    e.press(Role::Button, "서브믹스 트랙 삭제");
    assert_eq!(e.labels().last(), Some(&"서브믹스 트랙 삭제"));
    assert_eq!(e.track(0).output, None);
    assert_eq!(e.app().project().sequence().unwrap().submix_tracks().len(), 1);

    // 시퀀스 ▸ 믹스 트랙 정규화…: 믹스 피크를 재고 믹스 페이더를 옮긴다. 다시 하면 이미 맞아서 그대로다.
    let normalize = |e: &mut Editor| {
        let steps = e.labels().len();
        e.menu(&["시퀀스", "믹스 트랙 정규화…"]);
        e.steps(2);
        e.type_number("믹스 트랙 노멀라이즈 기준:", "-6");
        e.harness.get_by_role_and_label(Role::Button, "확인").click();
        e.steps(2);
        let started = Instant::now();
        while e.app().is_normalizing_mix() {
            e.steps(1);
            assert!(started.elapsed() < Duration::from_secs(30), "the mix was not measured");
            std::thread::sleep(Duration::from_millis(5));
        }
        e.steps(2);
        e.labels().len() - steps
    };
    assert_eq!(normalize(&mut e), 1);
    assert_eq!(e.labels().last(), Some(&"믹스 트랙 노멀라이즈"));
    let volume = e.app().project().sequence().unwrap().mix().volume;
    assert_ne!(volume, 0);
    assert_eq!(normalize(&mut e), 0, "already at the target");
    assert_eq!(e.app().project().sequence().unwrap().mix().volume, volume);
}
