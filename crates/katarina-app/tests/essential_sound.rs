//! 기본 사운드 패널을 실제 앱으로: 창 메뉴로 열기, 유형 지정, 켜기·슬라이더(끌기는 한 단계), 구역 끄기, EQ 사전 설정,
//! 클립 볼륨·음소거, 자동 일치(실제 FFmpeg), 사전 설정 저장·적용·삭제, 찾아보기, 음악의 더킹과 키프레임 생성, 유형 지우기.
//! FilmCraft의 `crates/ui-egui/tests/it/essential_sound_ui.rs`를 옮겨 왔다.

mod common;

use std::time::{Duration, Instant};

use eframe::egui::{Key, Modifiers, Pos2, Role, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use katarina_app::dock::Panel;
use katarina_app::{KatarinaApp, Services};
use katarina_core::{AudioType, Clip, EssentialSound, FxKind, TrackKind};
use katarina_testkit::{self as kit, ClipSpec};

struct Editor {
    harness: Harness<'static, KatarinaApp>,
    _dir: tempfile::TempDir,
}

/// 12초 영상을 가져와 V1·A1에 놓고 A1 클립을 고른 뒤 창 ▸ 기본 사운드를 연 편집 화면.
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
    let seq = e.app().project().sequence().unwrap();
    let p = e.app().timeline().lane_point(seq, "A1", 200).unwrap();
    e.click_at(p);
    e.menu(&["창", "기본 사운드"]);
    assert_eq!(e.app().focused_panel(), Some(Panel::EssentialSound));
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

    fn click_at(&mut self, p: Pos2) {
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

    fn first(&self, kind: TrackKind) -> Clip {
        let seq = self.app().project().sequence().unwrap();
        seq.tracks().find(|t| t.kind == kind).unwrap().clips()[0].clone()
    }

    fn sound(&self) -> EssentialSound {
        self.first(TrackKind::Audio).essential.expect("an audio type")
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

    fn has(&self, role: Role, label: &str) -> bool {
        self.harness.query_by_role_and_label(role, label).is_some()
    }

    fn rect(&self, role: Role, label: &str) -> eframe::egui::Rect {
        self.harness.get_by_role_and_label(role, label).rect()
    }

    fn toggled(&self, role: Role, label: &str) -> bool {
        self.harness
            .get_by_role_and_label(role, label)
            .accesskit_node()
            .toggled()
            .is_some_and(|t| t == eframe::egui::accesskit::Toggled::True)
    }

    /// 패널의 스크롤 영역(편집 탭 아래부터 아래 클립 볼륨 줄 위까지)에 보이도록 휠을 굴린다.
    fn reveal(&mut self, role: Role, label: &str) {
        // 탭과 아래 줄은 스크롤하지 않는다.
        if role == Role::Tab || label == "클립 볼륨" || label == "음소거" {
            return;
        }
        for _ in 0..40 {
            let tab = self.rect(Role::Tab, "기본 사운드 편집");
            let top = tab.bottom() + 8.0;
            let bottom = if self.has(Role::Switch, "클립 볼륨") {
                self.rect(Role::Switch, "클립 볼륨").top() - 14.0
            } else {
                tab.bottom() + 300.0
            };
            let r = self.rect(role, label);
            let dy = if r.bottom() > bottom {
                -60.0
            } else if r.top() < top {
                60.0
            } else {
                return;
            };
            let at = Pos2::new(tab.left() + 60.0, top + 40.0);
            self.harness.hover_at(at);
            self.steps(1);
            self.harness.event(eframe::egui::Event::MouseWheel {
                unit: eframe::egui::MouseWheelUnit::Point,
                delta: vec2(0.0, dy),
                phase: eframe::egui::TouchPhase::Move,
                source: eframe::egui::MouseWheelSource::Unknown,
                modifiers: Modifiers::NONE,
            });
            self.steps(3);
        }
        panic!("{label} did not scroll into view");
    }

    fn press(&mut self, role: Role, label: &str) {
        self.reveal(role, label);
        self.harness.get_by_role_and_label(role, label).click();
        self.steps(3);
    }

    /// 슬라이더를 너비의 `from`에서 `to`(0–1)까지 여러 프레임에 걸쳐 끈다.
    fn drag_slider(&mut self, label: &str, from: f32, to: f32) {
        self.reveal(Role::Slider, label);
        let r = self.rect(Role::Slider, label);
        // 상호작용 칸은 줄보다 양쪽으로 6 넓다.
        let x = |f: f32| r.left() + 6.0 + (r.width() - 12.0) * f;
        let mut p = Pos2::new(x(from), r.center().y);
        self.harness.hover_at(p);
        self.steps(1);
        self.harness.drag_at(p);
        self.steps(1);
        for k in 1..=6 {
            p.x = x(from + (to - from) * k as f32 / 6.0);
            self.harness.hover_at(p);
            self.steps(1);
        }
        self.harness.drop_at(p);
        self.steps(2);
    }

    /// `KATARINA_UI_SCREENSHOTS`가 있으면 창을 그려 `ui-screenshots/essential-sound-{name}.png`로 남긴다.
    fn screenshot(&mut self, name: &str) {
        if std::env::var_os("KATARINA_UI_SCREENSHOTS").is_some() {
            let shots = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("ui-screenshots");
            std::fs::create_dir_all(&shots).unwrap();
            let path = shots.join(format!("essential-sound-{name}.png"));
            self.harness.render().unwrap().save(path).unwrap();
        }
    }

    /// 분석(자동 일치, 키프레임 생성)이 끝나 그 편집이 작업 내역에 남을 때까지 기다린다.
    fn wait_for(&mut self, label: &str, steps_before: usize) {
        let started = Instant::now();
        while self.labels().len() == steps_before || self.labels().last() != Some(&label) {
            self.harness.step();
            assert!(started.elapsed() < Duration::from_secs(60), "{label} did not finish");
            std::thread::sleep(Duration::from_millis(10));
        }
        self.steps(2);
    }
}

#[test]
fn the_essential_sound_panel_types_clips_and_drives_their_effects() {
    let mut e = editor();
    // 유형이 없으면 유형 단추 넷.
    for kind in AudioType::ALL {
        assert!(e.has(Role::Button, kind.name()), "{kind:?}");
    }
    assert!(e.has(Role::Tab, "기본 사운드 찾아보기") && e.toggled(Role::Tab, "기본 사운드 편집"));
    common::check_names(&e.harness);
    e.screenshot("untyped");
    e.press(Role::Button, "대화");
    assert_eq!(e.sound().kind, AudioType::Dialogue);
    assert_eq!(e.labels().last(), Some(&"오디오 유형을 대화로 지정"));
    // 대화의 구역(라우드니스는 접혀 있다)과 아래 줄.
    for (role, label) in [
        (Role::Button, "오디오 유형 지우기"),
        (Role::ComboBox, "사전 설정"),
        (Role::Button, "사전 설정 저장"),
        (Role::Button, "라우드니스"),
        (Role::Switch, "복구"),
        (Role::Switch, "노이즈 감소"),
        (Role::Slider, "노이즈 감소 수량"),
        (Role::RadioButton, "60 Hz"),
        (Role::Switch, "명료도"),
        (Role::ComboBox, "EQ 사전 설정"),
        (Role::Switch, "음성 향상"),
        (Role::ComboBox, "잔향 사전 설정"),
        (Role::Switch, "클립 볼륨"),
        (Role::Slider, "클립 볼륨"),
        (Role::Switch, "음소거"),
    ] {
        assert!(e.has(role, label), "{label} is missing");
    }
    assert!(
        !e.has(Role::Switch, "잔향 감소"),
        "Reduce Reverb has no effect, so no row"
    );
    assert!(!e.has(Role::Button, "자동 일치"), "Loudness starts folded");
    common::check_names(&e.harness);
    e.screenshot("dialogue");

    // 칸을 켜면 효과가 생긴다. 슬라이더 끌기는 작업 내역 한 단계다.
    e.press(Role::Switch, "노이즈 감소");
    let a1 = e.first(TrackKind::Audio);
    assert!(a1.fx.iter().any(|f| f.kind == FxKind::DeNoise && f.essential));
    assert!(e.sound().repair.noise.on);
    let steps = e.labels().len();
    e.drag_slider("노이즈 감소 수량", 0.5, 0.95);
    let amount = e.sound().repair.noise.amount;
    assert!(amount > 85, "slider dragged to {amount}");
    assert_eq!(e.labels().len(), steps + 1, "a drag is one undo step");
    assert_eq!(e.labels().last(), Some(&"기본 사운드"));
    let denoise = e.first(TrackKind::Audio).fx[0].clone();
    assert_eq!(denoise.value(0), amount * 10);
    // 구역을 끄면 그 효과들이 꺼진다.
    e.press(Role::Switch, "복구");
    assert!(!e.sound().repair.enabled);
    assert!(e.first(TrackKind::Audio).fx.iter().all(|f| !f.enabled));
    e.press(Role::Switch, "복구");
    // 험 제거의 50 Hz.
    e.press(Role::Switch, "험 제거");
    e.press(Role::RadioButton, "50 Hz");
    assert_eq!(e.sound().repair.hum_hz, 50);
    // EQ 사전 설정: 펼침 상자에서 고른다.
    e.press(Role::Switch, "EQ");
    e.press(Role::ComboBox, "EQ 사전 설정");
    e.harness.get_by_label("전화").click();
    e.steps(3);
    assert_eq!(e.sound().clarity.eq_preset, "전화");
    let eq = e.first(TrackKind::Audio);
    let eq = eq.fx.iter().find(|f| f.kind == FxKind::ParametricEq).unwrap();
    assert_eq!(eq.real(5), 400.0);

    // 아래 줄: 클립 볼륨을 켜고 끌면 볼륨 레벨이 바뀐다. 음소거.
    e.press(Role::Switch, "클립 볼륨");
    e.drag_slider("클립 볼륨", 0.615, 0.3);
    let level = e.sound().volume.level;
    assert!(level < -50, "{level}");
    assert_eq!(e.first(TrackKind::Audio).effects.volume, level);
    e.press(Role::Switch, "음소거");
    assert!(e.sound().mute);
    e.press(Role::Switch, "음소거");

    // 라우드니스를 펼쳐 자동 일치(실제 FFmpeg로 잰다).
    e.press(Role::Button, "라우드니스");
    assert!(e.has(Role::Button, "자동 일치"));
    let steps = e.labels().len();
    e.press(Role::Button, "자동 일치");
    e.wait_for("라우드니스 자동 일치", steps);
    let st = e.sound();
    assert_eq!(st.loudness.target, Some(-230));
    assert!(st.loudness.measured.is_some());
    assert_eq!(e.first(TrackKind::Audio).effects.gain, st.loudness.gain);
    e.screenshot("auto-match");

    // 유형 지우기: 기본 사운드 효과와 게인이 빠진다.
    e.press(Role::Button, "오디오 유형 지우기");
    let a1 = e.first(TrackKind::Audio);
    assert!(a1.essential.is_none() && a1.fx.is_empty());
    assert_eq!((a1.effects.gain, a1.effects.volume), (0, 0));
    assert_eq!(e.labels().last(), Some(&"오디오 유형 지우기"));
}

#[test]
fn presets_browse_and_music_ducking() {
    let mut e = editor();
    // 찾아보기: 유형마다 사전 설정. 누르면 그 유형이 되고 적용된다.
    e.press(Role::Tab, "기본 사운드 찾아보기");
    assert!(e.has(Role::Button, "음악: 대화 아래로 깊게 더킹"));
    common::check_names(&e.harness);
    e.screenshot("browse");
    e.harness
        .get_by_role_and_label(Role::Button, "대화: 팟캐스트 음성")
        .click();
    e.steps(3);
    assert_eq!(e.sound().preset, "팟캐스트 음성");
    assert_eq!(e.labels().last(), Some(&"사운드 사전 설정 적용"));
    let kinds: Vec<FxKind> = e.first(TrackKind::Audio).fx.iter().map(|f| f.kind).collect();
    assert_eq!(
        kinds,
        [
            FxKind::Highpass,
            FxKind::DeEsser,
            FxKind::DynamicsProcessing,
            FxKind::ParametricEq,
            FxKind::EnhanceSpeech
        ]
    );
    // 편집: 손으로 바꾸면 "(사용자 정의)", 이름을 붙여 저장하면 그 이름.
    e.press(Role::Tab, "기본 사운드 편집");
    e.press(Role::Switch, "잔향");
    assert!(e.sound().preset.is_empty());
    e.press(Role::Button, "사전 설정 저장");
    e.press(Role::TextInput, "사전 설정 이름");
    e.harness
        .get_by_role_and_label(Role::TextInput, "사전 설정 이름")
        .type_text("내 목소리");
    e.steps(1);
    e.harness.key_press(Key::Enter);
    e.steps(3);
    assert_eq!(e.sound().preset, "내 목소리");
    assert_eq!(e.labels().last(), Some(&"사운드 사전 설정 저장"));
    assert!(!e.has(Role::TextInput, "사전 설정 이름"));
    // 내장 이름은 쓸 수 없다.
    e.press(Role::Button, "사전 설정 저장");
    e.press(Role::TextInput, "사전 설정 이름");
    e.harness
        .get_by_role_and_label(Role::TextInput, "사전 설정 이름")
        .type_text("팟캐스트 음성");
    e.steps(1);
    e.harness.key_press(Key::Enter);
    e.steps(3);
    assert_eq!(e.sound().preset, "내 목소리");
    // 기본값으로 돌렸다가 저장한 사전 설정을 고르면 잔향이 돌아온다.
    e.press(Role::ComboBox, "사전 설정");
    e.harness.get_by_label("(기본값)").click();
    e.steps(3);
    assert!(e.first(TrackKind::Audio).fx.is_empty());
    e.press(Role::ComboBox, "사전 설정");
    e.harness.get_by_label("내 목소리(사용자)").click();
    e.steps(3);
    assert!(
        e.first(TrackKind::Audio)
            .fx
            .iter()
            .any(|f| f.kind == FxKind::StudioReverb)
    );
    // 지우기(작업 내역에 남지 않는다): 목록에서 빠진다.
    let steps = e.labels().len();
    e.press(Role::Button, "사전 설정 삭제");
    assert_eq!(e.labels().len(), steps);
    e.press(Role::ComboBox, "사전 설정");
    assert!(e.harness.query_by_label("내 목소리(사용자)").is_none());
    e.press(Role::ComboBox, "사전 설정");

    // 음악: 더킹 구역과 키프레임 생성(트리거가 없으면 평평하다).
    e.press(Role::Button, "오디오 유형 지우기");
    e.press(Role::Button, "음악");
    for (role, label) in [
        (Role::Switch, "더킹"),
        (Role::Button, "더킹 기준: 대화"),
        (Role::Slider, "감도"),
        (Role::Slider, "감소량"),
        (Role::Slider, "페이드"),
        (Role::Button, "키프레임 생성"),
        (Role::Button, "길이"),
    ] {
        assert!(e.has(role, label), "{label} is missing");
    }
    assert!(e.toggled(Role::Button, "더킹 기준: 대화"));
    common::check_names(&e.harness);
    e.screenshot("music");
    e.press(Role::Switch, "더킹");
    assert!(e.sound().ducking.enabled);
    e.press(Role::Button, "더킹 기준: 효과음");
    assert_eq!(e.sound().ducking.against, [AudioType::Dialogue, AudioType::Sfx]);
    let steps = e.labels().len();
    e.drag_slider("감소량", 0.625, 0.25);
    let reduce = e.sound().ducking.reduce;
    assert!(reduce < -250, "{reduce}");
    assert_eq!(e.labels().len(), steps + 1);
    let steps = e.labels().len();
    e.press(Role::Button, "키프레임 생성");
    e.wait_for("더킹 키프레임 생성", steps);
    assert!(
        e.first(TrackKind::Audio).keyframes.volume.is_empty(),
        "nothing to duck under"
    );
}
