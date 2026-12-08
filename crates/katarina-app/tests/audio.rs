//! 소리 편집을 실제 앱으로: 클립 ▸ 오디오 옵션(오디오 게인 대화상자, 오디오 추출), 효과 컨트롤의 볼륨
//! 바이패스·채널 볼륨·패너, 클립 이름 바꾸기.

mod common;

use std::time::{Duration, Instant};

use eframe::egui::{Key, Modifiers, Pos2, Role};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use katarina_app::{KatarinaApp, Services};
use katarina_core::{Clip, TrackKind};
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

    /// ⌥를 누른 채 누른다(연결 클립을 함께 고르지 않는다).
    fn alt_click(&mut self, p: Pos2) {
        use eframe::egui::{Event, PointerButton};
        self.harness.event(Event::ModifiersChanged(Modifiers::ALT));
        self.harness.hover_at(p);
        self.steps(1);
        for pressed in [true, false] {
            self.harness.event(Event::PointerButton {
                pos: p,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::ALT,
            });
            self.steps(1);
        }
        self.harness.event(Event::ModifiersChanged(Modifiers::NONE));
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

    fn press(&mut self, role: Role, label: &str) {
        self.harness.get_by_role_and_label(role, label).click();
        self.steps(3);
    }

    /// "피크 진폭: …" 줄의 글. 피크를 다 잴 때까지(—가 아닐 때까지) 기다린다.
    fn peak_readout(&mut self) -> f64 {
        let started = Instant::now();
        loop {
            let text = self
                .harness
                .query_all_by(|n| n.label().or(n.value()).is_some_and(|t| t.starts_with("피크 진폭:")))
                .find_map(|n| n.accesskit_node().label().or(n.accesskit_node().value()))
                .expect("the peak readout");
            if let Some(v) = text.strip_prefix("피크 진폭: ").and_then(|t| t.strip_suffix(" dB")) {
                return v.parse().unwrap();
            }
            self.harness.step();
            assert!(
                started.elapsed() < Duration::from_secs(20),
                "the peak was never measured"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn dialog_open(&self) -> bool {
        self.harness
            .query_by_role_and_label(Role::RadioButton, "게인 설정:")
            .is_some()
    }

    /// 패널 탭을 누른다(앞에 나온 탭은 이름 뒤에 패널 메뉴 표시 ≡가 붙는다).
    fn tab(&mut self, name: &str) {
        let open = format!("{name}≡");
        self.harness
            .get_all_by_role(Role::Tab)
            .find(|n| n.accesskit_node().label().is_some_and(|l| l == name || l == open))
            .unwrap_or_else(|| panic!("no tab {name:?}"))
            .click();
        self.steps(2);
    }

    /// 효과 패널의 검색 칸에 이름을 넣어 그 항목만 보이게 한다.
    fn find_effect(&mut self, name: &str) {
        self.tab("효과");
        self.harness.get_by_role_and_label(Role::TextInput, "효과 검색").click();
        self.steps(2);
        self.harness.key_press_modifiers(Modifiers::COMMAND, Key::A);
        self.steps(1);
        self.harness
            .get_by_role_and_label(Role::TextInput, "효과 검색")
            .type_text(name);
        self.steps(3);
    }
}

#[test]
fn effect_controls_show_bypass_channel_volume_and_panner_rows() {
    let mut e = editor();
    // ⌥를 누르고 소리 클립만 고른다(영상 클립의 모션·불투명도 줄이 패널을 채우지 않게).
    let p = e.lane("A1", 200);
    e.alt_click(p);
    assert_eq!(e.app().project().selection().len(), 1);
    e.tab("효과 컨트롤");
    common::check_names(&e.harness);
    let audio = |e: &Editor| e.first(TrackKind::Audio);
    // 볼륨 ▸ 바이패스(체크 상자, 시계가 없다).
    e.press(Role::CheckBox, "볼륨 바이패스");
    assert!(audio(&e).effects.volume_bypass);
    assert_eq!(e.labels().last(), Some(&"볼륨 변경"));
    assert!(e.harness.query_by_label("바이패스 애니메이션 전환").is_none());
    // 채널 볼륨 ▸ 왼쪽, 패너 ▸ 밸런스.
    e.type_number("왼쪽", "-6");
    assert_eq!(audio(&e).effects.channel, (-60, 0));
    assert_eq!(e.labels().last(), Some(&"채널 볼륨 변경"));
    e.type_number("밸런스", "50");
    assert_eq!(audio(&e).effects.balance, 500);
    assert_eq!(e.labels().last(), Some(&"패너 변경"));
    // 밸런스의 시계를 켜면 키프레임 영역에 그 줄의 키프레임이 보인다.
    e.press(Role::Button, "밸런스 애니메이션 전환");
    assert_eq!(audio(&e).keyframes.balance.len(), 1);
    assert!(e.harness.query_by_label("밸런스 키프레임 1").is_some());
    // ↺는 그 효과만 기본값으로(바이패스도 끈다).
    e.press(Role::CheckBox, "채널 볼륨 바이패스");
    assert!(audio(&e).effects.channel_bypass);
    e.press(Role::Button, "채널 볼륨 재설정");
    assert_eq!(e.labels().last(), Some(&"효과 재설정"));
    let effects = audio(&e).effects;
    assert_eq!(
        (effects.channel, effects.channel_bypass, effects.volume_bypass),
        ((0, 0), false, true)
    );
    common::check_names(&e.harness);
}

#[test]
fn constant_gain_and_exponential_fade_are_applied_from_the_effects_panel() {
    use katarina_core::TransitionKind;
    let mut e = editor();
    for (name, kind) in [
        ("일정 게인", TransitionKind::ConstantGain),
        ("지수 페이드", TransitionKind::ExponentialFade),
    ] {
        // 오디오 전환 ▸ 크로스페이드의 항목을 두 번 누르면 고른 소리 클립의 양 끝에 놓인다.
        e.find_effect(name);
        common::double_click_item(&mut e.harness, name);
        e.steps(2);
        assert_eq!(e.labels().last(), Some(&"오디오 전환 적용"));
        let seq = e.app().project().sequence().unwrap();
        let kinds: Vec<TransitionKind> = seq.audio_tracks()[0].transitions().iter().map(|t| t.kind).collect();
        assert_eq!(kinds, [kind, kind], "{name}");
        e.harness.key_press_modifiers(Modifiers::COMMAND, Key::Z);
        e.steps(2);
    }
}

#[test]
fn audio_gain_dialog_adjusts_with_a_calculation_and_normalizes_the_peak() {
    let mut e = editor();
    // G: 오디오 게인. 네 줄이 보이고 처음에는 게인 조정이 골라져 있다.
    e.harness.key_press(Key::G);
    e.steps(3);
    common::check_names(&e.harness);
    for row in ["게인 설정:", "게인 조정:", "최대 피크 정규화:", "모든 피크 정규화:"] {
        assert!(
            e.harness.query_by_role_and_label(Role::SpinButton, row).is_some(),
            "{row}"
        );
    }
    let before = e.peak_readout();
    // 계산을 받는다: 1.5*2 = +3dB.
    e.type_number("게인 조정:", "1.5*2");
    e.press(Role::Button, "확인");
    assert!(!e.dialog_open());
    assert_eq!(e.labels().last(), Some(&"오디오 게인"));
    // 연결된 영상 클립도 골라져 있지만 소리 클립에만 쓴다.
    assert_eq!(e.first(TrackKind::Audio).effects.gain, 30);
    assert_eq!(e.first(TrackKind::Video).effects.gain, 0);

    // 메뉴로 다시 열면 값과 고른 줄이 남아 있고, 피크 진폭에 게인이 더해져 보인다.
    e.menu(&["클립", "오디오 옵션", "오디오 게인…"]);
    assert!(e.dialog_open());
    let shown = e.peak_readout();
    assert!((shown - (before + 3.0)).abs() < 0.05, "{before} -> {shown}");
    // 최대 피크 정규화(0dB): 피크가 0dB가 되게 게인을 정한다.
    e.press(Role::RadioButton, "최대 피크 정규화:");
    e.type_number("최대 피크 정규화:", "0");
    e.press(Role::Button, "확인");
    let gain = f64::from(e.first(TrackKind::Audio).effects.gain) / 10.0;
    assert!((gain - (3.0 - shown)).abs() < 0.06, "gain {gain}, peak {shown}");
    e.harness.key_press(Key::G);
    e.steps(3);
    assert!(e.peak_readout().abs() < 0.06);
    // Esc는 바꾸지 않고 닫는다.
    let steps = e.labels().len();
    e.harness.key_press(Key::Escape);
    e.steps(3);
    assert!(!e.dialog_open());
    assert_eq!(e.labels().len(), steps);
}

#[test]
fn clips_are_renamed_from_the_clip_menu() {
    let mut e = editor();
    // 연결된 영상과 소리가 골라져 있다: 둘 다 이름이 바뀐다(Enter는 확인).
    e.menu(&["클립", "이름 바꾸기…"]);
    e.steps(2);
    common::check_names(&e.harness);
    let field = e.harness.get_by_role_and_label(Role::TextInput, "이름");
    assert_eq!(field.value().as_deref(), Some("원본.mp4"));
    e.harness.key_press_modifiers(Modifiers::COMMAND, Key::A);
    e.steps(1);
    e.harness
        .get_by_role_and_label(Role::TextInput, "이름")
        .type_text("인터뷰");
    e.steps(1);
    e.harness.key_press(Key::Enter);
    e.steps(3);
    assert_eq!(e.labels().last(), Some(&"이름 바꾸기"));
    for kind in [TrackKind::Video, TrackKind::Audio] {
        assert_eq!(e.first(kind).name.as_deref(), Some("인터뷰"));
    }
    // 이름을 그대로 두고 확인하면 작업 내역에 남지 않는다.
    let steps = e.labels().len();
    e.menu(&["클립", "이름 바꾸기…"]);
    e.steps(2);
    e.press(Role::Button, "확인");
    assert_eq!(e.labels().len(), steps);
    assert!(e.harness.query_by_role_and_label(Role::TextInput, "이름").is_none());
}

#[test]
fn extract_audio_writes_a_wav_next_to_the_source_and_imports_it() {
    let mut e = editor();
    e.menu(&["클립", "오디오 옵션", "오디오 추출"]);
    let started = Instant::now();
    while e.app().project().assets().len() < 2 {
        e.harness.step();
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "the audio was never extracted"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    e.steps(2);
    assert_eq!(e.labels().last(), Some(&"오디오 추출"));
    let wav = e.app().project().assets()[1].info.clone();
    // 프로젝트를 저장하지 않았으므로 원본 옆에 쓴다. 모든 채널, 16비트.
    assert_eq!(wav.path, e._dir.path().join("원본 오디오 추출.wav"));
    assert_eq!(wav.kind, katarina_core::MediaKind::AudioOnly);
    let audio = wav.audio.as_ref().unwrap();
    assert_eq!(
        (audio.codec.as_str(), audio.channels, audio.sample_rate),
        ("pcm_s16le", 2, 48_000)
    );
    // 한 번 더 하면 이름에 번호가 붙는다(덮어쓰지 않는다).
    e.menu(&["클립", "오디오 옵션", "오디오 추출"]);
    while e.app().project().assets().len() < 3 {
        e.harness.step();
        assert!(
            started.elapsed() < Duration::from_secs(40),
            "the audio was never extracted"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(
        e.app().project().assets()[2].info.path,
        e._dir.path().join("원본 오디오 추출 2.wav")
    );
}
