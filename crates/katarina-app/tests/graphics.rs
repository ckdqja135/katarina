//! 그래픽(타이틀)을 실제 앱으로: 그래픽 메뉴로 새 글자를 만들고, 문자 도구로 모니터를 눌러 글자를 치고, 선택
//! 도구로 옮기고, 사각형 도구로 도형을 그리고, 기본 그래픽 패널에서 값을 바꾼다.

mod common;

use std::time::{Duration, Instant};

use eframe::egui::{Key, Modifiers, Pos2, Role, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use katarina_app::{KatarinaApp, Services};
use katarina_core::graphic::Content;
use katarina_core::{Graphic, SeqFrame};
use katarina_testkit::{self as kit, ClipSpec};

struct Editor {
    harness: Harness<'static, KatarinaApp>,
    _dir: tempfile::TempDir,
}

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
    e.steps(3);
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

    fn click(&mut self, p: Pos2) {
        self.harness.hover_at(p);
        self.steps(1);
        self.harness.drag_at(p);
        self.steps(1);
        self.harness.drop_at(p);
        self.steps(2);
    }

    fn drag(&mut self, from: Pos2, to: Pos2) {
        self.harness.hover_at(from);
        self.steps(1);
        self.harness.drag_at(from);
        self.steps(1);
        for k in 1..=4 {
            self.harness.hover_at(from + (to - from) * (k as f32 / 4.0));
            self.steps(1);
        }
        self.harness.drop_at(to);
        self.steps(2);
    }

    fn right_click(&mut self, p: Pos2) {
        use eframe::egui::{Event, PointerButton};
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
    }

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

    fn tab(&mut self, name: &str) {
        let open = format!("{name}≡");
        self.harness
            .get_all_by_role(Role::Tab)
            .find(|n| n.accesskit_node().label().is_some_and(|l| l == name || l == open))
            .unwrap_or_else(|| panic!("no tab {name:?}"))
            .click();
        self.steps(2);
    }

    /// V2의 그래픽 클립.
    fn graphic(&self) -> Graphic {
        let seq = self.app().project().sequence().unwrap();
        let clip = seq.clips().find(|c| c.graphic.is_some()).expect("a graphic clip");
        (**clip.graphic.as_ref().unwrap()).clone()
    }

    fn labels(&self) -> Vec<&'static str> {
        self.app().project().history().iter().map(|h| h.label).collect()
    }

    /// 시퀀스 픽셀(1920×1080 기준 비율) 자리의 화면 점.
    fn at(&self, fx: f32, fy: f32) -> Pos2 {
        let r = self.app().program_picture().expect("program picture");
        r.min + vec2(r.width() * fx, r.height() * fy)
    }

    fn type_text(&mut self, text: &str) {
        self.harness.event(eframe::egui::Event::Text(text.into()));
        self.steps(2);
    }

    /// 눈금자를 눌러 재생 헤드를 `frame`으로 옮긴다.
    fn seek(&mut self, frame: i64) {
        let p = self.app().timeline().ruler_point(frame).unwrap();
        self.click(p);
        assert_eq!(self.app().project().playhead(), SeqFrame(frame));
    }

    /// 숫자 칸을 눌러 값을 새로 쓴다.
    fn type_number(&mut self, label: &str, text: &str) {
        self.harness.get_by_role_and_label(Role::SpinButton, label).click();
        self.steps(2);
        self.harness.key_press_modifiers(Modifiers::COMMAND, Key::A);
        self.steps(1);
        self.harness
            .get_by_role_and_label(Role::SpinButton, label)
            .type_text(text);
        self.steps(2);
    }

    /// `at`에서 휠을 굴린다(음수면 아래쪽이 보인다).
    fn wheel(&mut self, at: Pos2, dy: f32) {
        use eframe::egui::{Event, MouseWheelSource, MouseWheelUnit, TouchPhase};
        self.harness.hover_at(at);
        self.steps(1);
        self.harness.event(Event::MouseWheel {
            unit: MouseWheelUnit::Point,
            delta: vec2(0.0, dy),
            phase: TouchPhase::Move,
            source: MouseWheelSource::Unknown,
            modifiers: Modifiers::NONE,
        });
        self.steps(3);
    }

    fn press(&mut self, role: Role, label: &str) {
        self.harness.get_by_role_and_label(role, label).click();
        self.steps(2);
    }
}

fn text_of(g: &Graphic, index: usize) -> String {
    match &g.layers[index].content {
        Content::Text(t) => t.text.clone(),
        Content::Shape(_) => panic!("not text"),
    }
}

#[test]
fn titles_are_made_typed_moved_and_styled() {
    let mut e = editor();
    // 그래픽 ▸ 새 레이어 ▸ 텍스트: V2에 5초짜리 그래픽 클립.
    e.menu(&["그래픽", "새 레이어", "텍스트"]);
    let g = e.graphic();
    assert_eq!(text_of(&g, 0), "새 텍스트");
    assert_eq!(e.labels().last(), Some(&"새 그래픽"));
    let seq = e.app().project().sequence().unwrap();
    assert_eq!(seq.video_tracks()[1].clips().len(), 1);
    assert_eq!(seq.video_tracks()[1].clips()[0].frames, 150);

    // 문자 도구(T)로 모니터 왼쪽 위를 누르면 같은 클립에 빈 글자가 생기고 바로 고친다.
    e.harness.key_press(Key::T);
    e.steps(2);
    let p = e.at(0.2, 0.25);
    e.click(p);
    assert!(e.app().editing_graphic_text(), "editing");
    let g = e.graphic();
    assert_eq!(g.layers.len(), 2, "added to the selected graphic");
    let before = e.labels().len();
    e.type_text("안녕");
    e.type_text(" Hi");
    assert_eq!(text_of(&e.graphic(), 1), "안녕 Hi");
    assert_eq!(e.labels().len(), before + 1, "one step for the typing session");
    assert_eq!(e.labels().last(), Some(&"텍스트 편집"));
    e.harness.key_press(Key::Backspace);
    e.steps(2);
    assert_eq!(text_of(&e.graphic(), 1), "안녕 H");
    // 단축키는 글자로 들어간다(V는 선택 도구가 아니다).
    e.type_text("v");
    assert_eq!(text_of(&e.graphic(), 1), "안녕 Hv");
    e.harness.key_press(Key::Escape);
    e.steps(2);
    assert!(!e.app().editing_graphic_text());

    // 선택 도구로 첫 글자 레이어(가운데)를 끌어 옮긴다.
    e.harness.key_press(Key::V);
    e.steps(2);
    let from = e.at(0.53, 0.47);
    let before = e.graphic().layers[0].transform.position;
    e.drag(from, from + vec2(60.0, 30.0));
    let after = e.graphic().layers[0].transform.position;
    assert_ne!(before, after, "moved");
    assert_eq!(e.labels().last(), Some(&"그래픽 레이어 이동"));
    assert_eq!(e.app().selected_graphic_layers(), [0]);

    // 기본 그래픽 패널에서 글꼴 크기와 배경을 바꾼다.
    e.tab("기본 그래픽");
    common::check_names(&e.harness);
    // 위 섹션을 접어 모양(칠·선·배경·그림자)이 보이게 한다.
    for section in ["레이어", "반응형 디자인 - 위치", "정렬 및 변형", "텍스트"] {
        e.harness.get_by_role_and_label(Role::Button, section).click();
        e.steps(2);
    }
    e.harness.get_by_role_and_label(Role::CheckBox, "배경").click();
    e.steps(2);
    assert!(e.graphic().layers[0].look.background);

    // 사각형 도구로 끌어 그린다(같은 클립에 더한다).
    // 도구 패널의 펜 도구 묶음을 오른쪽 클릭해 사각형 도구를 고른다.
    let pen = e
        .harness
        .get_by_role_and_label(Role::Button, "펜 도구 (P)")
        .rect()
        .center();
    e.right_click(pen);
    e.harness
        .get_all_by_role(Role::Button)
        .find(|n| n.accesskit_node().label().is_some_and(|l| l.ends_with("사각형 도구")))
        .expect("the rectangle tool in the flyout")
        .click();
    e.steps(2);
    let a = e.at(0.6, 0.6);
    e.drag(a, a + vec2(80.0, 40.0));
    let g = e.graphic();
    assert_eq!(g.layers.len(), 3);
    assert!(g.layers[2].as_shape().is_some());

    // 미리보기에 그려진다(흰 글자, 빨간 사각형).
    let started = Instant::now();
    let shows_red = |e: &Editor| {
        let snapshot = e.app().player_snapshot().and_then(|s| s.frame.clone());
        snapshot.is_some_and(|f| {
            f.rgba
                .as_chunks::<4>()
                .0
                .iter()
                .filter(|p| p[0] > 180 && p[1] < 90 && p[2] < 110)
                .count()
                > 50
        })
    };
    while !shows_red(&e) {
        e.harness.step();
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "the rectangle never showed"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    e.steps(3);
    if std::env::var_os("KATARINA_UI_SCREENSHOTS").is_some() {
        let shots = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("ui-screenshots");
        std::fs::create_dir_all(&shots).unwrap();
        e.harness.render().unwrap().save(shots.join("graphics.png")).unwrap();
    }
    // 되돌리기.
    let _ = SeqFrame(0);
}

#[test]
fn caption_tracks_get_a_style_from_the_text_panel() {
    use katarina_core::{CaptionAnchor, CaptionStyle};
    let mut e = editor();
    e.harness
        .key_press_modifiers(Modifiers::COMMAND | Modifiers::ALT, Key::C);
    e.steps(3);
    let style =
        |e: &Editor| -> CaptionStyle { e.app().project().sequence().unwrap().caption_tracks()[0].style.clone() };
    assert_eq!(style(&e), CaptionStyle::default());
    e.tab("텍스트");
    e.harness.get_by_role_and_label(Role::Button, "위치: 위").click();
    e.steps(2);
    assert_eq!(style(&e).anchor, CaptionAnchor::Top);
    assert_eq!(e.labels().last(), Some(&"자막 스타일"));
    e.harness.get_by_label("상자").click();
    e.steps(2);
    assert!(!style(&e).background);
    common::check_names(&e.harness);
    // 미리보기 위쪽에 흰 글자가 보인다(상자 없이).
    e.steps(5);
    let image = e.harness.render().expect("render");
    let r = e.app().program_picture().unwrap();
    let ppp = image.width() as f32 / 1280.0;
    let white = (r.top() as u32..(r.top() + r.height() * 0.25) as u32)
        .flat_map(|y| (r.left() as u32..r.right() as u32).map(move |x| (x, y)))
        .filter(|&(x, y)| {
            let p = image.get_pixel((x as f32 * ppp) as u32, (y as f32 * ppp) as u32);
            p[0] > 240 && p[1] > 240 && p[2] > 240
        })
        .count();
    // 테스트 영상은 작아서 자막도 작다.
    assert!(white > 8, "caption at the top: {white}");
}

#[test]
fn titles_get_keyframes_character_styles_pins_and_a_roll() {
    use katarina_core::graphic_design::{Param, PinTo, RollMode, Value};
    let mut e = editor();
    e.menu(&["그래픽", "새 레이어", "텍스트"]);
    e.tab("기본 그래픽");
    assert_eq!(e.app().selected_graphic_layers(), [0]);
    e.press(Role::Button, "레이어");

    // 불투명도 시계를 켜고 1초 뒤에서 값을 바꾸면 그 자리에 키프레임이 생긴다(고정 값은 그대로).
    e.press(Role::Button, "불투명도 애니메이션 전환");
    assert_eq!(e.labels().last(), Some(&"애니메이션 전환"));
    assert_eq!(e.graphic().layers[0].keys[&Param::Opacity].len(), 1);
    e.seek(30);
    e.type_number("불투명도", "40");
    let layer = e.graphic().layers[0].clone();
    let values: Vec<Value> = layer.keys[&Param::Opacity].iter().map(|k| k.value.clone()).collect();
    assert_eq!(values, [Value::Num(1000), Value::Num(400)]);
    assert_eq!(layer.transform.opacity, 1000);
    common::check_names(&e.harness);

    // 반응형 디자인 - 위치: 비디오 프레임에 고정하고 오른쪽 가장자리를 끈다.
    e.press(Role::ComboBox, "고정 대상");
    e.harness.get_by_label("비디오 프레임").click();
    e.steps(2);
    assert_eq!(e.labels().last(), Some(&"반응형 디자인 - 위치"));
    let pin = e.graphic().layers[0].pin.expect("pinned");
    assert_eq!((pin.to, pin.edges), (PinTo::Frame, [true; 4]));
    // 왼쪽 정렬 점 텍스트는 캔버스 가운데에서 시작한다: 왼쪽 간격 = 캔버스 너비의 절반.
    assert_eq!(pin.offsets[0], (e.graphic().width * 5) as i32, "{:?}", pin.offsets);
    e.press(Role::Button, "오른쪽 고정");
    assert_eq!(e.graphic().layers[0].pin.unwrap().edges, [true, true, false, true]);

    // 문자 도구로 글자를 고치며 첫 글자를 고르면 스타일 단추는 그 글자에만 간다(글꼴 크기 시계는 숨는다).
    e.harness.key_press(Key::T);
    e.steps(2);
    let p = e.at(0.5, 0.5);
    e.click(p);
    assert!(e.app().editing_graphic_text(), "editing");
    e.harness.key_press(Key::Home);
    e.steps(1);
    e.harness.key_press_modifiers(Modifiers::SHIFT, Key::ArrowRight);
    e.steps(2);
    for section in ["반응형 디자인 - 위치", "정렬 및 변형"] {
        e.press(Role::Button, section);
    }
    assert!(e.harness.query_by_label("글꼴 크기 애니메이션 전환").is_none());
    // 작은 창이라 패널을 내려 스타일 단추가 보이게 한다.
    let panel = e
        .harness
        .get_by_role_and_label(Role::SpinButton, "글꼴 크기")
        .rect()
        .center();
    e.wheel(panel, -300.0);
    e.press(Role::Button, "가짜 굵게");
    assert_eq!(e.labels().last(), Some(&"문자 스타일"));
    let text = e.graphic().layers[0].as_text().unwrap().clone();
    assert_eq!(text.runs.len(), 1);
    assert_eq!((text.runs[0].start, text.runs[0].end), (0, 1));
    assert_eq!(text.runs[0].style.faux_bold, Some(true));
    assert!(!text.faux_bold, "the layer stays");
    assert!(e.app().editing_graphic_text(), "still editing");
    // 패널 칸에 친 숫자는 칸으로 간다(글자로 들어가지 않는다).
    e.type_number("기준선 이동", "12");
    let text = e.graphic().layers[0].as_text().unwrap().clone();
    assert_eq!(text.text, "새 텍스트");
    assert_eq!(text.runs[0].style.baseline_shift, Some(120));
    assert_eq!(text.baseline_shift, 0);
    e.harness.key_press(Key::Escape);
    e.steps(2);

    // 레이어 선택을 놓으면 반응형 디자인 - 시간: 인트로 길이, 롤.
    e.harness.key_press(Key::V);
    e.steps(2);
    let empty = e.at(0.03, 0.97);
    e.click(empty);
    assert!(e.app().selected_graphic_layers().is_empty());
    e.type_number("인트로 길이", "15");
    let rate = e.app().project().sequence().unwrap().frame_rate();
    assert_eq!(e.graphic().time.intro, rate.frame_to_tick(15).0);
    assert_eq!(e.labels().last(), Some(&"반응형 디자인 - 시간"));
    e.press(Role::ComboBox, "롤");
    e.harness.get_by_label("왼쪽으로 크롤").click();
    e.steps(2);
    assert_eq!(e.graphic().roll.mode, RollMode::CrawlLeft);
    assert_eq!(e.labels().last(), Some(&"롤/크롤 옵션"));
    e.press(Role::CheckBox, "화면 밖에서 시작");
    assert!(e.graphic().roll.start_off);
    common::check_names(&e.harness);
}
