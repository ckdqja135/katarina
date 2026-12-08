//! 마커를 실제 앱 코드로 다뤄 본다: 타임라인 눈금자, 마커 편집 대화상자, 마커 메뉴, 마커 패널, CSV 내보내기,
//! 소스 마커와 모니터 눈금자, 시퀀스 마커 리플과 복사/붙여넣기. 규칙은 FilmCraft와 같다.

mod common;

use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use eframe::egui::{Event, Key, Modifiers, OutputCommand, PointerButton, Pos2, Rect, Role, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use katarina_app::dock::Panel;
use katarina_app::{KatarinaApp, MessageKind, Services};
use katarina_core::{FrameRate, Label, MarkerKind, MarkerOwner, SeqFrame};
use katarina_testkit::{self as kit, ClipSpec};

struct Editor {
    harness: Harness<'static, KatarinaApp>,
    dir: tempfile::TempDir,
    /// 저장 대화상자가 받은 (종류, 확장자, 이름).
    asked: Rc<RefCell<Vec<(String, String, String)>>>,
}

/// 12초(360프레임) 영상으로 시퀀스를 만들고 3초짜리 "카페.mp4"를 프로젝트에 더한 편집 화면. 저장 대화상자는 임시
/// 폴더에 제안한 이름으로 쓴다.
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
    let asked = Rc::new(RefCell::new(Vec::new()));
    let folder = dir.path().to_path_buf();
    let services = Services {
        pick_import: Box::new(move || imports.borrow_mut().pop_front()),
        pick_save_file: Box::new({
            let asked = asked.clone();
            move |kind: &str, ext: &str, name: &str| {
                asked.borrow_mut().push((kind.into(), ext.into(), name.into()));
                Some(folder.join(name))
            }
        }),
        ..common::services()
    };
    let mut harness = common::harness(services);
    harness.step();
    for count in [1, 2] {
        harness.key_press_modifiers(Modifiers::COMMAND, Key::I);
        let started = Instant::now();
        while harness.state().project().assets().len() != count || harness.state().is_importing() {
            harness.step();
            assert!(started.elapsed() < Duration::from_secs(20), "import {count}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    harness.step();
    harness.step();
    assert_eq!(harness.state().project().duration(), 360);
    Editor { harness, dir, asked }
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

    fn click(&mut self, p: Pos2) {
        self.harness.hover_at(p);
        self.steps(1);
        self.harness.drag_at(p);
        self.steps(1);
        self.harness.drop_at(p);
        self.steps(2);
    }

    fn right_click(&mut self, p: Pos2) {
        self.harness.hover_at(p);
        self.steps(1);
        for pressed in [true, false] {
            self.harness.event(Event::PointerButton {
                pos: p,
                button: PointerButton::Secondary,
                pressed,
                modifiers: Modifiers::NONE,
            });
            self.steps(1);
        }
        self.steps(1);
    }

    /// 메뉴 항목을 누른다(항목 이름 뒤에는 단축키가 붙을 수 있다).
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
                .unwrap_or_else(|| {
                    let shown: Vec<String> = self
                        .harness
                        .get_all_by_role(Role::Button)
                        .filter_map(|n| n.accesskit_node().label())
                        .collect();
                    panic!("no menu item {name:?} in {shown:?}")
                })
                .click();
            self.steps(2);
        }
        // 대화상자는 첫 프레임에 크기만 재고 그 다음부터 보인다.
        self.steps(2);
    }

    fn button(&mut self, name: &str) {
        self.harness.get_by_role_and_label(Role::Button, name).click();
        self.steps(3);
    }

    /// 이름이 `name`(뒤에 단축키가 붙을 수 있다)인 것이 꺼져 있는지.
    fn disabled(&self, role: Role, name: &str) -> bool {
        let with_shortcut = format!("{name} ");
        self.harness
            .get_all_by_role(role)
            .find(|node| {
                node.accesskit_node()
                    .label()
                    .is_some_and(|label| label == name || label.starts_with(&with_shortcut))
            })
            .unwrap_or_else(|| panic!("no {name:?}"))
            .accesskit_node()
            .is_disabled()
    }

    /// 입력 칸을 비우고 새로 쓴다.
    fn retype(&mut self, name: &str, text: &str) {
        self.harness.get_by_role_and_label(Role::TextInput, name).click();
        self.steps(2);
        self.harness.key_press_modifiers(Modifiers::COMMAND, Key::A);
        self.steps(1);
        if text.is_empty() {
            self.harness.key_press(Key::Backspace);
        } else {
            self.harness
                .get_by_role_and_label(Role::TextInput, name)
                .type_text(text);
        }
        self.steps(2);
    }

    /// 눈금자를 눌러 재생 헤드를 옮긴다.
    fn seek(&mut self, frame: i64) {
        let p = self.app().timeline().ruler_point(frame).unwrap();
        self.click(p);
        assert_eq!(self.app().project().playhead(), SeqFrame(frame));
    }

    /// 눈금자에서 프레임 `frame`에 있는 마커 깃발의 가운데.
    fn flag(&self, frame: i64) -> Pos2 {
        self.app().timeline().marker_point(frame).unwrap()
    }

    /// 시퀀스 마커: (시작, 길이, 이름).
    fn markers(&self) -> Vec<(i64, i64, String)> {
        let seq = self.app().project().sequence().unwrap();
        seq.markers().iter().map(|m| (m.at.0, m.len, m.name.clone())).collect()
    }

    fn starts(&self) -> Vec<i64> {
        self.markers().into_iter().map(|(at, _, _)| at).collect()
    }

    fn labels(&self) -> Vec<&'static str> {
        self.app().project().history().iter().map(|h| h.label).collect()
    }

    fn last_label(&self) -> &'static str {
        self.labels().last().copied().unwrap_or_default()
    }

    fn pixel(&mut self, p: Pos2) -> [u8; 3] {
        let image = self.harness.render().expect("render");
        let c = image.get_pixel(p.x as u32, p.y as u32).0;
        [c[0], c[1], c[2]]
    }

    /// `KATARINA_UI_SCREENSHOTS`가 있으면 창을 그려 `ui-screenshots/markers-{name}.png`로 남긴다.
    fn screenshot(&mut self, name: &str) {
        if std::env::var_os("KATARINA_UI_SCREENSHOTS").is_some() {
            let shots = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("ui-screenshots");
            std::fs::create_dir_all(&shots).unwrap();
            let path = shots.join(format!("markers-{name}.png"));
            self.harness.render().unwrap().save(path).unwrap();
        }
    }

    /// `n`프레임을 그리며 앱이 연 주소들.
    fn step_urls(&mut self, n: usize) -> Vec<String> {
        let mut urls = Vec::new();
        for _ in 0..n {
            self.harness.step();
            urls.extend(
                self.harness
                    .output()
                    .platform_output
                    .commands
                    .iter()
                    .filter_map(|command| match command {
                        OutputCommand::OpenUrl(open) => Some(open.url.clone()),
                        _ => None,
                    }),
            );
        }
        urls
    }

    fn dialog_open(&self) -> bool {
        self.harness.query_by_role_and_label(Role::Button, "완료").is_some()
    }

    fn playing(&self) -> bool {
        self.app().player_snapshot().is_some_and(|s| s.playing)
    }

    fn source_position(&self) -> i64 {
        self.app().source_monitor().unwrap().1
    }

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

    /// 패널 안에서 이름이 `name`인 단추의 가운데.
    fn button_in(&self, panel: Panel, name: &str) -> Pos2 {
        let area = self.app().panel_rect(panel).unwrap();
        self.harness
            .get_all_by_role_and_label(Role::Button, name)
            .map(|node| node.rect())
            .find(|r| area.contains(r.center()))
            .unwrap_or_else(|| panic!("no {name:?} in {panel:?}"))
            .center()
    }

    /// 마커 패널의 줄 이름들.
    fn rows(&self) -> Vec<String> {
        let area = self.app().panel_rect(Panel::Markers).unwrap();
        self.harness
            .query_all_by_role(Role::ListItem)
            .filter(|node| area.contains(node.rect().center()))
            .filter_map(|node| node.accesskit_node().label())
            .collect()
    }
}

#[test]
fn ruler_markers_show_colour_and_range_answer_presses_and_open_their_menus() {
    let mut e = editor();
    // M은 재생 헤드에 바로 마커를 더한다(대화상자는 열리지 않는다).
    e.seek(100);
    e.press(Key::M);
    assert_eq!(e.markers(), [(100, 0, String::new())]);
    assert!(!e.dialog_open());
    // 범위 마커는 1초(30프레임)다.
    e.seek(200);
    e.menu(&["마커", "범위 마커 추가"]);
    assert_eq!(e.markers()[1], (200, 30, String::new()));
    assert_eq!(e.last_label(), "범위 마커 추가");
    // 점 마커는 초록 오각형, 범위 마커는 그 색을 흐리게 한 띠를 깐다.
    let flag = e.flag(100);
    assert_eq!(e.pixel(flag), Label::Green.rgb());
    let band = Pos2::new((e.flag(200).x + e.flag(230).x) / 2.0, flag.y - 4.0);
    let [r, g, b] = e.pixel(band);
    assert!(g > r + 20 && g > b + 20, "a green band: {:?}", [r, g, b]);
    e.screenshot("ruler");

    // 오른쪽 단추: 재생 헤드가 마커로 가고 마커 메뉴가 열린다. 레이블은 그 마커만 바꾼다.
    e.seek(150);
    let range = e.flag(200);
    e.right_click(range - vec2(2.0, 0.0));
    assert_eq!(e.app().project().playhead(), SeqFrame(200));
    e.screenshot("marker-menu");
    e.menu(&["레이블", "로즈"]);
    let seq = e.app().project().sequence().unwrap();
    assert_eq!(
        seq.markers().iter().map(|m| m.color).collect::<Vec<_>>(),
        [Label::Green, Label::Rose]
    );
    assert_eq!(e.last_label(), "마커 편집");
    let half = e.flag(200) - vec2(2.0, 0.0);
    assert_eq!(e.pixel(half), Label::Rose.rgb());
    // 범위 마커의 띠를 오른쪽 단추로 눌러도 그 마커의 메뉴다.
    e.right_click(band);
    e.menu(&["마커 삭제"]);
    assert_eq!(e.starts(), [100]);
    assert_eq!(e.last_label(), "마커 삭제");

    // 마커가 아닌 눈금자의 메뉴: 재생 헤드에 시작 표시.
    e.seek(120);
    let empty = e.app().timeline().ruler_point(300).unwrap();
    e.right_click(empty);
    assert_eq!(e.app().project().playhead(), SeqFrame(120));
    assert!(e.harness.query_by_label("선택 영역 표시").is_some());
    e.menu(&["시작 표시"]);
    assert_eq!(e.app().project().sequence_marks().mark_in, Some(SeqFrame(120)));

    // 마커를 누르면 스냅 없이 그 시작으로 간다(깃발이 이웃 프레임 위에 걸쳐 있어도).
    e.seek(100);
    e.press(Key::S);
    for _ in 0..6 {
        e.press(Key::Equals);
    }
    e.press(Key::ArrowRight);
    e.press(Key::ArrowRight);
    let beside = e.flag(100) - vec2(3.0, 0.0);
    let frame_width = e.flag(101).x - e.flag(100).x;
    assert!(frame_width > 6.0, "zoomed in: {frame_width}");
    e.click(beside);
    assert_eq!(e.app().project().playhead(), SeqFrame(100));
    e.press(Key::S);
    e.press(Key::Backslash);

    // 두 번 누르면 마커 편집이 열린다.
    let flag = e.flag(100);
    common::double_click(&mut e.harness, flag);
    assert!(e.dialog_open());
    assert!(e.harness.query_by_label("마커 편집 @ 00:00:03:10").is_some());
    e.press(Key::Escape);
    assert!(!e.dialog_open());

    // 재생 중에 M을 눌러도 재생은 이어진다.
    e.press(Key::Space);
    let started = Instant::now();
    while !e.playing() {
        e.harness.step();
        assert!(started.elapsed() < Duration::from_secs(20), "did not play");
        std::thread::sleep(Duration::from_millis(5));
    }
    e.press(Key::M);
    assert_eq!(e.starts().len(), 2);
    assert!(e.playing(), "adding a marker keeps playing");
    e.press(Key::Space);
    common::check_names(&e.harness);
}

#[test]
fn the_edit_marker_dialog_saves_once_navigates_and_deletes() {
    let mut e = editor();
    for frame in [30, 60, 60, 90] {
        e.seek(frame);
        e.press(Key::M);
    }
    let steps = e.labels().len();
    // 같은 자리의 두 마커 중 위(나중) 것.
    e.right_click(e.flag(60));
    e.menu(&["마커 편집…"]);
    assert!(e.harness.query_by_label("마커 편집 @ 00:00:02:00").is_some());
    assert!(e.harness.query_by_label("시퀀스: 시퀀스 01").is_some());
    common::check_names(&e.harness);
    // 바꾼 것이 없으면 작업 내역에 남지 않는다.
    e.button("완료");
    assert!(!e.dialog_open());
    assert_eq!(e.labels().len(), steps);
    // 이름과 작성자를 고치고 완료하면 한 단계다.
    e.right_click(e.flag(60));
    e.menu(&["마커 편집…"]);
    e.retype("이름", "인트로");
    e.retype("작성자", "편집자");
    e.button("완료");
    assert_eq!(e.labels().len(), steps + 1);
    assert_eq!(e.last_label(), "마커 편집");
    let seq = e.app().project().sequence().unwrap();
    let named = seq.markers().iter().find(|m| m.name == "인트로").unwrap();
    assert_eq!((named.at, named.author.as_str()), (SeqFrame(60), "편집자"));

    // 이전·다음은 시간(같으면 번호) 순으로 모든 마커를 오가고, 바꾸지 않았으면 단계가 없다.
    e.right_click(e.flag(60));
    e.menu(&["마커 편집…"]);
    e.button("이전");
    assert!(
        e.harness.query_by_label("마커 편집 @ 00:00:02:00").is_some(),
        "the other marker at 60"
    );
    e.button("이전");
    assert!(e.harness.query_by_label("마커 편집 @ 00:00:01:00").is_some());
    assert!(e.disabled(Role::Button, "이전"), "the first marker");
    e.button("다음");
    e.button("다음");
    e.button("다음");
    assert!(e.harness.query_by_label("마커 편집 @ 00:00:03:00").is_some());
    assert!(e.disabled(Role::Button, "다음"), "the last marker");
    assert_eq!(e.labels().len(), steps + 1);

    // 잘못된 타임코드면 완료할 수 없고 옮겨 가지도 않는다.
    e.retype("시간", "12:34");
    assert!(e.disabled(Role::Button, "완료"));
    e.button("이전");
    assert!(
        e.harness
            .query_by_label("올바른 HH:MM:SS:FF 타임코드를 입력하세요")
            .is_some()
    );
    assert!(e.harness.query_by_label("마커 편집 @ 12:34").is_some());
    // 시간과 길이를 고쳐 완료한다. 점 마커에 길이를 켜면 1프레임에서 시작한다.
    e.retype("시간", "00:00:05:00");
    e.harness.get_by_role_and_label(Role::CheckBox, "범위 마커").click();
    e.steps(2);
    assert_eq!(
        e.harness
            .get_by_role_and_label(Role::TextInput, "길이")
            .accesskit_node()
            .value()
            .as_deref(),
        Some("00:00:00:01")
    );
    e.button("완료");
    assert_eq!(e.markers().last().unwrap(), &(150, 1, String::new()));
    assert_eq!(e.labels().len(), steps + 2);

    // 웹 링크: 잘못된 주소는 알리고 링크 열기는 꺼진다.
    e.right_click(e.flag(30));
    e.menu(&["마커 편집…"]);
    e.harness.get_by_role_and_label(Role::RadioButton, "웹 링크").click();
    e.steps(2);
    e.retype("URL", "javascript:alert(1)");
    assert!(
        e.harness
            .query_by_label("인증 정보가 없는 올바른 HTTP 또는 HTTPS URL을 입력하세요")
            .is_some()
    );
    assert!(e.disabled(Role::Button, "링크 열기"));
    e.retype("URL", "https://example.com/review");
    assert!(!e.disabled(Role::Button, "링크 열기"));
    e.screenshot("dialog");
    // 색 견본(마젠타)을 고르고 완료.
    e.button("마젠타");
    e.button("완료");
    let seq = e.app().project().sequence().unwrap();
    let first = &seq.markers()[0];
    assert_eq!(
        (first.kind, first.url.as_str(), first.color),
        (MarkerKind::WebLink, "https://example.com/review", Label::Magenta)
    );
    // 웹 링크 마커는 저절로 열리지 않는다: 누르기, 두 번 누르기, 대화상자를 여는 것으로는 아무 주소도 열지 않고,
    // 링크 열기를 눌렀을 때만 그 주소를 연다.
    let flag = e.flag(30);
    let mut opened = Vec::new();
    e.harness.hover_at(flag);
    opened.extend(e.step_urls(1));
    e.harness.drag_at(flag);
    opened.extend(e.step_urls(1));
    e.harness.drop_at(flag);
    opened.extend(e.step_urls(2));
    // 두 번 누르기(common::double_click과 같되 프레임마다 연 주소를 모은다).
    let button = |pressed| Event::PointerButton {
        pos: flag,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    for _ in 0..2 {
        e.harness.input_mut().events.extend([button(true), button(false)]);
        opened.extend(e.step_urls(1));
    }
    opened.extend(e.step_urls(4));
    assert!(e.harness.query_by_label("마커 편집 @ 00:00:01:00").is_some());
    assert!(opened.is_empty(), "{opened:?}");
    e.harness.get_by_role_and_label(Role::Button, "링크 열기").click();
    assert_eq!(e.step_urls(2), ["https://example.com/review"]);
    e.press(Key::Escape);

    // 삭제는 그 마커만 지우고 닫는다.
    e.right_click(e.flag(30));
    e.menu(&["마커 편집…"]);
    e.button("삭제");
    assert!(!e.dialog_open());
    assert_eq!(e.starts(), [60, 60, 150]);
    assert_eq!(e.last_label(), "마커 삭제");
}

#[test]
fn the_markers_menu_adds_range_chapter_and_flash_cue_markers_and_marks_selections() {
    let mut e = editor();
    // 시작/끝에 범위 마커 추가는 두 표시가 다 있어야 한다.
    e.menu(&["마커"]);
    assert!(e.disabled(Role::Button, "시작/끝에 범위 마커 추가"));
    assert!(e.disabled(Role::Button, "모든 마커 색상 표시"));
    // Escape는 열린 메뉴를 닫는다(선택 해제 단축키가 가로채지 않는다).
    e.press(Key::Escape);
    assert_eq!(e.harness.query_all_by_label_contains("범위 마커 추가").count(), 0);
    e.seek(24);
    e.press(Key::I);
    e.seek(47);
    e.press(Key::O);
    e.menu(&["마커", "시작/끝에 범위 마커 추가"]);
    assert_eq!(e.markers(), [(24, 24, String::new())]);
    assert_eq!(e.last_label(), "범위 마커 추가");
    // 챕터 마커는 대화상자 없이 "챕터 n".
    e.seek(100);
    e.menu(&["마커", "챕터 마커 추가…"]);
    e.seek(120);
    e.menu(&["마커", "챕터 마커 추가…"]);
    assert!(!e.dialog_open());
    let seq = e.app().project().sequence().unwrap();
    let chapters: Vec<_> = seq
        .markers()
        .iter()
        .filter(|m| m.kind == MarkerKind::Chapter)
        .map(|m| (m.at.0, m.name.clone()))
        .collect();
    assert_eq!(chapters, [(100, "챕터 1".into()), (120, "챕터 2".into())]);
    // 플래시 큐 마커는 이름과 설명을 묻는다. 이름이 비면 "큐 포인트 n".
    e.seek(150);
    e.menu(&["마커", "플래시 큐 마커 추가…"]);
    assert!(e.harness.query_by_label("Flash 큐 마커").is_some());
    e.harness.get_by_role_and_label(Role::TextInput, "설명").click();
    e.steps(1);
    e.harness
        .get_by_role_and_label(Role::TextInput, "설명")
        .type_text("버튼");
    e.steps(1);
    e.button("확인");
    let seq = e.app().project().sequence().unwrap();
    let cue = seq.markers().iter().find(|m| m.kind == MarkerKind::FlashCue).unwrap();
    assert_eq!(
        (cue.at.0, cue.name.as_str(), cue.comment.as_str()),
        (150, "큐 포인트 1", "버튼")
    );
    assert_eq!(e.last_label(), "플래시 큐 마커 추가");

    // 선택 영역 표시(/): 고른 클립들의 처음과 끝.
    e.seek(200);
    e.chord(Modifiers::COMMAND, Key::K);
    let clip = {
        let seq = e.app().project().sequence().unwrap();
        e.app().timeline().lane_point(seq, "V1", 250).unwrap()
    };
    e.click(clip);
    e.press(Key::Slash);
    let marks = e.app().project().sequence_marks();
    assert_eq!(
        (marks.mark_in, marks.mark_out),
        (Some(SeqFrame(200)), Some(SeqFrame(359)))
    );
    // macOS에서는 ⌃M이 시작/끝에 범위 마커 추가, ⌃⇧M이 범위 마커 추가다.
    if cfg!(target_os = "macos") {
        e.chord(Modifiers::CTRL, Key::M);
        assert!(e.markers().contains(&(200, 160, String::new())));
        e.seek(300);
        e.chord(Modifiers::CTRL | Modifiers::SHIFT, Key::M);
        assert!(e.markers().contains(&(300, 30, String::new())));
    }
    common::check_names(&e.harness);
}

#[test]
fn the_markers_panel_searches_filters_selects_and_edits_in_bulk() {
    let mut e = editor();
    e.seek(30);
    e.press(Key::M);
    e.seek(60);
    e.menu(&["마커", "챕터 마커 추가…"]);
    e.seek(90);
    e.menu(&["마커", "플래시 큐 마커 추가…"]);
    e.button("확인");
    e.harness.get_by_role_and_label(Role::Tab, "마커").click();
    e.steps(3);
    assert!(e.harness.query_by_label("시퀀스: 시퀀스 01").is_some());
    assert_eq!(e.rows(), ["마커", "챕터 1", "큐 포인트 1"]);
    common::check_names(&e.harness);
    e.screenshot("panel");
    // 검색: 이름·메모·작성자.
    e.retype("마커 검색", "챕터");
    assert_eq!(e.rows(), ["챕터 1"]);
    e.retype("마커 검색", "없는 이름");
    assert!(e.harness.query_by_label("일치하는 마커 없음").is_some());
    e.retype("마커 검색", "");
    // 색 거르기는 패널의 줄만 숨긴다. 모든 마커 색상 표시가 다시 보인다.
    e.harness
        .get_by_role_and_label(Role::CheckBox, "초록 마커 표시/숨기기")
        .click();
    e.steps(2);
    assert!(e.rows().is_empty());
    assert_eq!(e.starts().len(), 3);
    e.menu(&["마커", "모든 마커 색상 표시"]);
    assert_eq!(e.rows().len(), 3);
    // 줄을 누르면 재생 헤드가 그 마커로 간다.
    e.seek(200);
    let area = e.app().panel_rect(Panel::Markers).unwrap();
    let row = e
        .harness
        .get_all_by_role_and_label(Role::ListItem, "챕터 1")
        .map(|n| n.rect())
        .find(|r| area.contains(r.center()))
        .unwrap();
    e.click(row.center());
    assert_eq!(e.app().project().playhead(), SeqFrame(60));
    assert!(e.harness.query_by_label("1개 선택됨").is_some());
    // 모두 선택 → 색상 ▾ → 로즈: 한 단계.
    e.button("모두 선택");
    assert!(e.harness.query_by_label("3개 선택됨").is_some());
    let steps = e.labels().len();
    let colour = e.button_in(Panel::Markers, "색상");
    e.click(colour);
    e.menu(&["로즈"]);
    let seq = e.app().project().sequence().unwrap();
    assert!(seq.markers().iter().all(|m| m.color == Label::Rose));
    assert_eq!(e.labels().len(), steps + 1);
    // 삭제도 한 단계.
    let delete = e.button_in(Panel::Markers, "삭제");
    e.click(delete);
    assert!(e.starts().is_empty());
    assert_eq!(e.labels().len(), steps + 2);
    assert!(e.harness.query_by_label("마커 없음").is_some());
    e.chord(Modifiers::COMMAND, Key::Z);
    assert_eq!(e.rows().len(), 3);
    // 두 번 누르면 마커 편집.
    let row = e
        .harness
        .get_all_by_role_and_label(Role::ListItem, "큐 포인트 1")
        .map(|n| n.rect())
        .find(|r| area.contains(r.center()))
        .unwrap();
    common::double_click(&mut e.harness, row.center());
    assert!(e.harness.query_by_label("마커 편집 @ 00:00:03:00").is_some());
    e.press(Key::Escape);
    // 소스 쪽: 연 소스 클립이 없다.
    let source = e.button_in(Panel::Markers, "소스");
    e.click(source);
    assert!(e.harness.query_by_label("열린 소스 클립 없음").is_some());
    // 새 프로젝트를 열어도 시퀀스·소스 단추는 그대로다(숨긴 색과 선택만 풀린다, FilmCraft와 같다).
    e.chord(Modifiers::COMMAND | Modifiers::ALT, Key::N);
    e.button("저장 안 함");
    assert!(e.app().project().assets().is_empty());
    assert!(e.harness.query_by_label("열린 소스 클립 없음").is_some());
}

#[test]
fn markers_export_as_csv_and_the_edl_uses_their_colours() {
    let mut e = editor();
    e.seek(48);
    e.menu(&["마커", "범위 마커 추가"]);
    e.right_click(e.flag(48));
    e.menu(&["레이블", "아이리스"]);
    e.seek(24);
    e.menu(&["마커", "챕터 마커 추가…"]);
    let steps = e.labels().len();
    e.menu(&["마커", "마커를 CSV로 내보내기…"]);
    assert_eq!(
        e.asked.borrow().last().unwrap(),
        &("마커 보고서 (CSV)".into(), "csv".into(), "시퀀스 01.csv".into())
    );
    let message = e.app().message().unwrap().clone();
    assert!(
        message.kind == MessageKind::Success && message.text.contains("내보냄"),
        "{message:?}"
    );
    let csv = std::fs::read_to_string(e.dir.path().join("시퀀스 01.csv")).unwrap();
    let lines: Vec<&str> = csv.split("\r\n").collect();
    assert_eq!(lines.len(), 4, "{csv}");
    assert!(lines[0].starts_with("Sequence,Marker ID,Name,Comment,Kind,Color,"));
    assert!(
        lines[1].contains("\"챕터 1\",\"\",\"Chapter\",\"Green\",\"00:00:00:24\""),
        "{csv}"
    );
    assert!(
        lines[2].ends_with(
            "\"Comment\",\"Iris\",\"00:00:01:18\",\"00:00:02:18\",\"30\",\"406425600000\",\"254016000000\",\"30/1\",\"\",\"\""
        ),
        "{csv}"
    );
    assert_eq!(e.labels().len(), steps, "exporting is not an edit");
    // EDL의 위치 표시는 마커 색의 이름이다.
    e.menu(&["파일", "내보내기", "EDL…"]);
    let edl = std::fs::read_to_string(e.dir.path().join("시퀀스 01.edl")).unwrap();
    assert!(edl.contains("* LOC: 00:00:00:24 GREEN   챕터 1\n"), "{edl}");
    assert!(edl.contains("* LOC: 00:00:01:18 BLUE    \n"), "{edl}");
}

#[test]
fn source_markers_follow_the_focused_source_monitor_and_both_monitor_rulers() {
    let mut e = editor();
    let cafe = e.app().project().assets()[1].id;
    let owner = MarkerOwner::Source(cafe);
    common::double_click_item(&mut e.harness, "카페.mp4");
    assert_eq!(e.app().focused_panel(), Some(Panel::Source));
    e.wait_source(0);
    for _ in 0..10 {
        e.press(Key::ArrowRight);
    }
    e.wait_source(10);
    // 소스에 포커스가 있으면 M은 소스 마커를 더한다(시퀀스 마커는 그대로).
    e.press(Key::M);
    assert_eq!(e.last_label(), "소스 마커 추가");
    let source_markers = |e: &Editor| -> Vec<i64> {
        let markers = e.app().project().markers_of(owner).unwrap();
        markers.iter().map(|m| fps30().tick_to_frame(m.at)).collect()
    };
    assert_eq!(source_markers(&e), [10]);
    assert!(e.starts().is_empty());
    // 소스 모니터의 마커 추가 단추.
    for _ in 0..20 {
        e.press(Key::ArrowRight);
    }
    e.wait_source(30);
    let add = e.button_in(Panel::Source, "마커 추가(M)");
    e.click(add);
    assert_eq!(source_markers(&e), [10, 30]);
    // ⌘⇧M·⇧M은 소스 마커 사이를 오간다.
    e.chord(Modifiers::COMMAND | Modifiers::SHIFT, Key::M);
    e.wait_source(10);
    e.chord(Modifiers::SHIFT, Key::M);
    e.wait_source(30);
    // 소스 눈금자의 깃발을 누르면 그 시작으로, 두 번 누르면 마커 편집(소스: 이름).
    let flags: Vec<Rect> = {
        let area = e.app().panel_rect(Panel::Source).unwrap();
        e.harness
            .get_all_by_role_and_label(Role::Button, "마커")
            .map(|n| n.rect())
            .filter(|r| area.contains(r.center()))
            .collect()
    };
    assert_eq!(flags.len(), 2, "{flags:?}");
    e.screenshot("source");
    let first = flags
        .iter()
        .min_by(|a, b| a.left().total_cmp(&b.left()))
        .unwrap()
        .center();
    e.click(first);
    e.wait_source(10);
    common::double_click(&mut e.harness, first);
    assert!(e.harness.query_by_label("소스: 카페.mp4").is_some());
    e.retype("이름", "컷");
    e.button("완료");
    assert_eq!(e.app().project().markers_of(owner).unwrap()[0].name, "컷");
    // ⌘⌥M은 소스 재생 헤드의 마커를, ⌘⌥⇧M은 모든 소스 마커를 지운다.
    assert_eq!(e.app().focused_panel(), Some(Panel::Source));
    e.wait_source(10);
    e.chord(Modifiers::COMMAND | Modifiers::ALT, Key::M);
    assert_eq!(source_markers(&e), [30]);
    assert_eq!(e.last_label(), "소스 마커 지우기");
    e.chord(Modifiers::COMMAND | Modifiers::ALT | Modifiers::SHIFT, Key::M);
    assert!(source_markers(&e).is_empty());

    // 프로그램 모니터의 마커 추가 단추는 시퀀스 마커를 더하고, 프로그램 눈금자에 깃발이 생긴다.
    e.seek(90);
    let add = e.button_in(Panel::Program, "마커 추가(M)");
    e.click(add);
    assert_eq!(e.starts(), [90]);
    e.seek(10);
    let flag = e.button_in(Panel::Program, "마커");
    e.click(flag);
    assert_eq!(e.app().project().playhead(), SeqFrame(90));
    // 시퀀스 끝(12초)을 넘은 점 마커는 확대하지 않은 프로그램 눈금자의 끝에 선다(FilmCraft와 같다).
    common::double_click(&mut e.harness, flag);
    e.retype("시간", "00:00:20:00");
    e.button("완료");
    assert_eq!(e.starts(), [600]);
    let past = e.button_in(Panel::Program, "마커");
    assert!(past.x > flag.x + 50.0, "{past:?} {flag:?}");
    // 마커 패널의 소스 목록.
    e.harness.get_by_role_and_label(Role::Tab, "마커").click();
    e.steps(2);
    let source = e.button_in(Panel::Markers, "소스");
    e.click(source);
    assert!(e.harness.query_by_label("소스: 카페.mp4").is_some());
    assert!(e.harness.query_by_label("마커 없음").is_some());
    common::check_names(&e.harness);
}

#[test]
fn ripple_and_copy_paste_toggles_carry_sequence_markers() {
    let mut e = editor();
    e.seek(24);
    e.press(Key::I);
    e.seek(47);
    e.press(Key::O);
    e.seek(30);
    e.press(Key::M);
    e.seek(200);
    e.press(Key::M);
    // 꺼져 있으면 구간 삭제(간격 닫기)가 마커를 옮기지 않는다.
    e.press(Key::Quote);
    assert_eq!(e.starts(), [30, 200]);
    e.chord(Modifiers::COMMAND, Key::Z);
    // 켜면 지운 구간의 마커는 지워지고 뒤는 당겨진다. 메뉴에 ✓가 붙는다.
    e.menu(&["마커", "시퀀스 마커 리플"]);
    assert!(e.app().project().ripple_markers());
    e.menu(&["마커"]);
    assert!(e.harness.query_by_label("✓ 시퀀스 마커 리플").is_some());
    // 메뉴를 다시 눌러 닫는다.
    e.menu(&["마커"]);
    e.press(Key::Quote);
    assert_eq!(e.starts(), [176]);
    e.chord(Modifiers::COMMAND, Key::Z);
    e.menu(&["마커", "✓ 시퀀스 마커 리플"]);
    assert!(!e.app().project().ripple_markers());

    // 복사/붙여넣기 시 시퀀스 마커 포함: 복사한 구간의 마커가 붙여 넣은 자리로 간다.
    e.seek(100);
    e.chord(Modifiers::COMMAND, Key::K);
    let clip = {
        let seq = e.app().project().sequence().unwrap();
        e.app().timeline().lane_point(seq, "V1", 50).unwrap()
    };
    e.click(clip);
    e.chord(Modifiers::COMMAND, Key::C);
    e.seek(300);
    e.chord(Modifiers::COMMAND, Key::V);
    assert_eq!(e.starts(), [30, 200], "off: markers stay behind");
    e.chord(Modifiers::COMMAND, Key::Z);
    e.menu(&["마커", "복사/붙여넣기 시 시퀀스 마커 포함"]);
    e.click(clip);
    e.chord(Modifiers::COMMAND, Key::C);
    e.seek(300);
    e.chord(Modifiers::COMMAND, Key::V);
    assert_eq!(e.starts(), [30, 200, 330]);
}
