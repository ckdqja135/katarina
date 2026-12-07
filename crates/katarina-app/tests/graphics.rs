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

    /// 기본 그래픽 ▸ 찾아보기의 검색 칸을 이 글로 바꾼다(작은 창이라 카드를 찾아 누른다).
    fn search_templates(&mut self, text: &str) {
        self.press(Role::SearchInput, "템플릿 검색");
        self.harness.key_press_modifiers(Modifiers::COMMAND, Key::A);
        self.harness.key_press(Key::Backspace);
        self.steps(1);
        self.harness
            .get_by_role_and_label(Role::SearchInput, "템플릿 검색")
            .type_text(text);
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

/// 그래픽을 그린 그림의 알파가 많이 다른 픽셀 수와 보이는 픽셀 수.
fn picture_change(a: &Graphic, b: &Graphic) -> (usize, usize) {
    let (x, y) = (katarina_media::graphic::render(a), katarina_media::graphic::render(b));
    let shown = x.chunks(4).filter(|p| p[3] > 40).count();
    let changed = x
        .chunks(4)
        .zip(y.chunks(4))
        .filter(|(p, q)| p[3].abs_diff(q[3]) > 60)
        .count();
    (changed, shown)
}

#[test]
fn text_properties_switch_text_types_in_place_and_groups_align() {
    let mut e = editor();
    e.menu(&["그래픽", "새 레이어", "텍스트"]);
    e.tab("기본 그래픽");
    for section in ["레이어", "반응형 디자인 - 위치", "정렬 및 변형", "텍스트"] {
        e.press(Role::Button, section);
    }
    let start = e.graphic();

    // 렌치 ▸ 단락 텍스트, 합자 끄기 ▸ 확인: 상자가 생기고 글자는 제자리.
    e.press(Role::Button, "텍스트 속성");
    e.press(Role::ComboBox, "텍스트 레이어 유형");
    e.harness.get_by_label("단락 텍스트").click();
    e.steps(2);
    e.press(Role::CheckBox, "합자");
    e.press(Role::Button, "확인");
    let boxed = e.graphic();
    let t = boxed.layers[0].as_text().unwrap().clone();
    assert!(
        t.box_width > 0 && t.box_height > 0,
        "{} × {}",
        t.box_width,
        t.box_height
    );
    assert!(!t.ligatures);
    let labels = e.labels();
    assert_eq!(labels[labels.len() - 2..], ["텍스트 레이어 유형", "그래픽 속성 변경"]);
    let (changed, shown) = picture_change(&start, &boxed);
    assert!(shown > 100 && changed * 50 < shown, "moved: {changed} of {shown}");

    // 다시 포인트 텍스트로.
    e.press(Role::Button, "텍스트 속성");
    e.press(Role::ComboBox, "텍스트 레이어 유형");
    e.harness.get_by_label("포인트 텍스트").click();
    e.steps(2);
    e.press(Role::Button, "확인");
    let point = e.graphic();
    let t = point.layers[0].as_text().unwrap();
    assert_eq!((t.box_width, t.box_height, t.text.as_str()), (0, 0, "새 텍스트"));
    let (changed, shown) = picture_change(&start, &point);
    assert!(changed * 50 < shown, "moved: {changed} of {shown}");

    // 문자 도구로 둘째 레이어를 더하고, 둘을 골라 그룹으로 왼쪽 정렬: 둘이 함께 옮겨진다.
    e.harness.key_press(Key::T);
    e.steps(2);
    let p = e.at(0.15, 0.2);
    e.click(p);
    e.type_text("AB");
    e.harness.key_press(Key::Escape);
    e.steps(2);
    e.harness.key_press(Key::V);
    e.steps(2);
    let first = e.at(0.6, 0.47);
    e.click(first);
    let second = e.at(0.17, 0.17);
    // Shift를 누른 채 누르면 더해 고른다.
    e.harness.event(eframe::egui::Event::ModifiersChanged(Modifiers::SHIFT));
    e.harness.hover_at(second);
    e.steps(1);
    e.harness.event(eframe::egui::Event::PointerButton {
        pos: second,
        button: eframe::egui::PointerButton::Primary,
        pressed: true,
        modifiers: Modifiers::SHIFT,
    });
    e.steps(1);
    e.harness.event(eframe::egui::Event::PointerButton {
        pos: second,
        button: eframe::egui::PointerButton::Primary,
        pressed: false,
        modifiers: Modifiers::SHIFT,
    });
    e.steps(2);
    e.harness.event(eframe::egui::Event::ModifiersChanged(Modifiers::NONE));
    e.steps(1);
    assert_eq!(e.app().selected_graphic_layers().len(), 2);
    let before = e.graphic();
    let canvas = (before.width, before.height);
    let bounds = |g: &Graphic, i: usize| katarina_media::graphic::canvas_bounds(&g.layers[i], canvas);
    e.menu(&["그래픽", "그룹으로 비디오 프레임에 정렬", "왼쪽"]);
    let after = e.graphic();
    let left = bounds(&after, 0)[0].min(bounds(&after, 1)[0]);
    assert!(left.abs() < 0.2, "the group touches the left edge: {left}");
    let gap = |g: &Graphic| bounds(g, 0)[0] - bounds(g, 1)[0];
    assert!((gap(&before) - gap(&after)).abs() < 0.2, "kept apart");
    assert_eq!(e.labels().last(), Some(&"레이어 정렬"));
}

/// 레이어 내용의 배치 상자 (너비, 높이).
fn content_size(layer: &katarina_core::GraphicLayer) -> (f32, f32) {
    let b = katarina_text::draw::bounds(&katarina_media::graphic::content(layer));
    (b[2] - b[0], b[3] - b[1])
}

#[test]
fn vertical_text_from_the_menu_the_tool_and_the_panel() {
    let mut e = editor();
    // 그래픽 ▸ 새 레이어 ▸ 세로 텍스트: 글자가 위에서 아래로 쌓인다.
    e.menu(&["그래픽", "새 레이어", "세로 텍스트"]);
    let g = e.graphic();
    let t = g.layers[0].as_text().unwrap();
    assert!(t.vertical);
    let (w, h) = content_size(&g.layers[0]);
    assert!(h > 3.0 * w, "tall: {w} × {h}");

    // 세로 문자 도구(문자 도구 묶음)로 모니터를 누르면 세로 글자를 바로 쓴다.
    let type_tool = e
        .harness
        .get_by_role_and_label(Role::Button, "문자 도구 (T)")
        .rect()
        .center();
    e.right_click(type_tool);
    e.harness
        .get_all_by_role(Role::Button)
        .find(|n| {
            n.accesskit_node()
                .label()
                .is_some_and(|l| l.ends_with("세로 문자 도구"))
        })
        .expect("the vertical type tool in the flyout")
        .click();
    e.steps(2);
    let p = e.at(0.15, 0.15);
    e.click(p);
    assert!(e.app().editing_graphic_text());
    e.type_text("AB");
    let g = e.graphic();
    let t = g.layers[1].as_text().unwrap();
    assert!(t.vertical && t.text == "AB", "{t:?}");
    e.harness.key_press(Key::Escape);
    e.steps(2);

    // 기본 그래픽 ▸ 방향 ▸ 세로 텍스트를 끄면 가로로 눕는다.
    e.tab("기본 그래픽");
    for section in ["레이어", "반응형 디자인 - 위치", "정렬 및 변형"] {
        e.press(Role::Button, section);
    }
    let panel = e
        .harness
        .get_by_role_and_label(Role::SpinButton, "글꼴 크기")
        .rect()
        .center();
    e.wheel(panel, -200.0);
    e.press(Role::CheckBox, "세로 텍스트");
    let g = e.graphic();
    let index = e.app().selected_graphic_layers()[0];
    assert!(!g.layers[index].as_text().unwrap().vertical);
    assert_eq!(e.labels().last(), Some(&"그래픽 속성 변경"));
    common::check_names(&e.harness);
}

#[test]
fn captions_upgrade_to_graphics_and_fonts_are_replaced_from_the_menu() {
    let mut e = editor();
    // 자막을 더하고(재생 헤드의 자막), 그래픽 ▸ 자막을 그래픽으로 변환.
    e.harness
        .key_press_modifiers(Modifiers::COMMAND | Modifiers::ALT, Key::C);
    e.steps(3);
    e.menu(&["그래픽", "자막을 그래픽으로 변환"]);
    assert_eq!(e.labels().last(), Some(&"자막을 그래픽으로 변환"));
    let seq = e.app().project().sequence().unwrap();
    assert!(seq.caption_tracks()[0].captions().is_empty());
    let g = e.graphic();
    assert_eq!(text_of(&g, 0), "새 자막");
    assert!(g.layers[0].look.background, "the caption box");
    assert_eq!(e.app().selected_graphic_layers(), [0]);

    // 그래픽 ▸ 프로젝트 글꼴 바꾸기…: 쓴 글꼴이 보이고, 확인하면 한 단계로 바꾼다.
    e.menu(&["그래픽", "프로젝트 글꼴 바꾸기…"]);
    e.steps(2);
    assert!(e.harness.query_by_label("프로젝트에 사용된 글꼴:").is_some());
    assert!(e.harness.query_by_label("SemiBold").is_some());
    common::check_names(&e.harness);
    e.press(Role::Button, "확인");
    assert_eq!(e.labels().last(), Some(&"글꼴 바꾸기"));
    assert!(e.harness.query_by_label("프로젝트에 사용된 글꼴:").is_none(), "closed");
}

/// 사용자 템플릿 폴더와 설치할 파일을 주는 편집기.
fn editor_with_templates(install: std::path::PathBuf) -> (Editor, tempfile::TempDir) {
    let folder = tempfile::tempdir().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("원본.mp4");
    kit::make_clip(&kit::tools(), &source, &ClipSpec::standard());
    let mut queue = Some(source);
    let mut install = Some(install);
    let services = Services {
        pick_import: Box::new(move || queue.take()),
        pick_template: Box::new(move || install.take()),
        templates: Some(folder.path().to_path_buf()),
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
    (e, folder)
}

#[test]
fn templates_are_browsed_placed_edited_exported_installed_and_removed() {
    use katarina_core::template::{GraphicTemplate, builtins};
    let scratch = tempfile::tempdir().unwrap();
    let to_install = scratch.path().join("받은 템플릿.kgt");
    let mut gift = builtins().remove(3);
    gift.name = "받은 템플릿".into();
    std::fs::write(&to_install, gift.to_bytes()).unwrap();
    let (mut e, folder) = editor_with_templates(to_install);

    // 그래픽을 고르지 않았으면 기본 그래픽은 찾아보기 탭: 내장 템플릿 카드.
    e.tab("기본 그래픽");
    assert!(e.harness.query_by_label("하단 자막 – 판").is_some());
    common::check_names(&e.harness);
    e.search_templates("크롤");
    assert!(e.harness.query_by_label("티커 – 크롤").is_some());
    assert!(e.harness.query_by_label("제목 – 가운데").is_none());
    e.search_templates("가운데");

    // 두 번 누르면 재생 헤드에 놓고 편집 탭의 템플릿 속성으로.
    let card = e.harness.get_by_label("제목 – 가운데").rect().center();
    common::double_click(&mut e.harness, card);
    e.steps(3);
    assert_eq!(e.labels().last(), Some(&"그래픽 템플릿 적용"));
    let g = e.graphic();
    assert_eq!(g.template.as_ref().unwrap().name, "제목 – 가운데");
    assert!(e.app().selected_graphic_layers().is_empty());
    assert!(e.harness.query_by_label("템플릿 속성").is_some(), "the edit tab");
    e.harness.get_by_role_and_label(Role::TextInput, "제목").click();
    e.steps(1);
    e.harness.key_press_modifiers(Modifiers::COMMAND, Key::A);
    e.harness
        .get_by_role_and_label(Role::TextInput, "제목")
        .type_text("새 제목");
    e.steps(3);
    assert_eq!(text_of(&e.graphic(), 0), "새 제목");
    assert_eq!(e.labels().last(), Some(&"템플릿 속성 변경"));
    common::check_names(&e.harness);

    // 내보내기: 사용자 폴더에 이름표 이름으로.
    e.harness.key_press(Key::Escape);
    e.steps(1);
    e.menu(&["그래픽", "모션 그래픽 템플릿으로 내보내기…"]);
    e.steps(2);
    e.harness.get_by_role_and_label(Role::TextInput, "이름:").click();
    e.steps(1);
    e.harness.key_press_modifiers(Modifiers::COMMAND, Key::A);
    e.harness
        .get_by_role_and_label(Role::TextInput, "이름:")
        .type_text("내 제목");
    e.steps(2);
    e.press(Role::Button, "내보내기");
    let file = folder.path().join("내-제목.kgt");
    let saved = GraphicTemplate::from_bytes(&std::fs::read(&file).expect("exported")).unwrap();
    assert_eq!(
        (saved.id.as_str(), saved.controls.len()),
        ("user:내-제목", 2),
        "the two texts"
    );
    assert_eq!(saved.layers.len(), 3);

    // 설치: 고른 파일을 사용자 폴더에.
    e.menu(&["그래픽", "모션 그래픽 템플릿 설치…"]);
    let installed = folder.path().join("받은-템플릿.kgt");
    let read = GraphicTemplate::from_bytes(&std::fs::read(&installed).expect("installed")).unwrap();
    assert_eq!(read.id, "user:받은-템플릿");

    // 찾아보기에 사용자 템플릿이 보이고, 고르면 지울 수 있다.
    e.press(Role::Tab, "찾아보기");
    e.steps(2);
    e.search_templates("내 제목");
    e.press(Role::Button, "내 제목");
    e.press(Role::Button, "제거");
    assert!(!file.exists(), "removed");
    assert!(installed.exists());

    // 카드를 끌어 타임라인에 놓는다(빈 줄이면 트랙은 자동).
    e.search_templates("티커");
    let card = e.harness.get_by_label("티커 – 크롤").rect().center();
    let target = e.app().timeline().ruler_point(200).unwrap() + vec2(0.0, 30.0);
    let before = e
        .app()
        .project()
        .sequence()
        .unwrap()
        .clips()
        .filter(|c| c.graphic.is_some())
        .count();
    e.drag(card, target);
    e.steps(2);
    let seq = e.app().project().sequence().unwrap();
    let graphics: Vec<_> = seq.clips().filter(|c| c.graphic.is_some()).collect();
    assert_eq!(graphics.len(), before + 1, "dropped");
    let dropped = graphics
        .iter()
        .find(|c| c.graphic.as_ref().unwrap().template.as_ref().unwrap().name == "티커 – 크롤")
        .expect("the ticker");
    assert!((dropped.start.0 - 200).abs() <= 2, "at the drop: {:?}", dropped.start);
}

#[test]
fn a_file_is_placed_above_the_clips_from_the_new_layer_menu() {
    let dir = tempfile::tempdir().unwrap();
    let first = dir.path().join("원본.mp4");
    let second = dir.path().join("로고.mp4");
    kit::make_clip(&kit::tools(), &first, &ClipSpec::standard());
    kit::make_clip(&kit::tools(), &second, &ClipSpec::standard());
    let mut queue = vec![second, first];
    let services = Services {
        pick_import: Box::new(move || queue.pop()),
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
    e.menu(&["그래픽", "새 레이어", "파일에서…"]);
    let started = Instant::now();
    while e.app().project().sequence().unwrap().video_tracks().len() < 2
        || e.app().project().sequence().unwrap().video_tracks()[1]
            .clips()
            .is_empty()
    {
        e.harness.step();
        assert!(started.elapsed() < Duration::from_secs(20), "the file was not placed");
        std::thread::sleep(Duration::from_millis(5));
    }
    let seq = e.app().project().sequence().unwrap();
    let clip = &seq.video_tracks()[1].clips()[0];
    assert_eq!(clip.start, SeqFrame(0));
    assert_eq!(clip.asset, e.app().project().assets().last().unwrap().id);
    assert!(clip.link.is_none(), "the picture only");
    assert!(seq.audio_tracks().iter().all(|t| t.clips().len() <= 1));
}

#[test]
fn a_graphic_becomes_a_source_graphic_in_the_project_panel() {
    let mut e = editor();
    e.menu(&["그래픽", "새 레이어", "텍스트"]);
    e.tab("프로젝트");
    let rows = |e: &Editor| {
        e.harness
            .get_all_by_role(Role::ListItem)
            .filter(|n| n.accesskit_node().label().as_deref() == Some("새 텍스트"))
            .count()
    };
    let before = rows(&e);
    e.menu(&["그래픽", "소스 그래픽으로 변환"]);
    e.steps(2);
    assert_eq!(e.labels().last(), Some(&"소스 그래픽으로 변환"));
    let items = e.app().project().source_graphics();
    assert_eq!(items.len(), 1);
    let seq = e.app().project().sequence().unwrap();
    assert!(seq.clips().any(|c| c.asset == items[0].id && c.graphic.is_some()));
    // 프로젝트 패널에 항목이 하나 생긴다.
    assert_eq!(rows(&e), before + 1, "listed in the project panel");
    common::check_names(&e.harness);
    // 다시 바꾸면 거부한다(항목은 그대로 하나).
    e.menu(&["그래픽", "소스 그래픽으로 변환"]);
    assert_eq!(e.app().project().source_graphics().len(), 1);
}
