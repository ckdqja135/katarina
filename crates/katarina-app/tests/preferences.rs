//! 설정(⌘,, FilmCraft와 같다): 쪽 목록과 컨트롤, 확인은 남기고 취소는 버리며 다시 띄워도 남는 값, 그리고 설정이
//! 바꾸는 동작(큰 트림 오프셋, 여러 프레임 이동, 기본 전환 길이, 레이블 이름·색·기본값, 테마).

mod common;

use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use eframe::egui::{Key, Modifiers, Pos2, Role};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use katarina_app::dock::Panel;
use katarina_app::{KatarinaApp, Services};
use katarina_core::{Label, SeqFrame};
use katarina_testkit::{self as kit, ClipSpec};
use serde_json::json;

/// 설정 창의 쪽(FilmCraft와 같은 순서. 미디어 분석 및 전사는 따로 둘 AI 메뉴로 가서 없다)과 그 쪽에 있는 항목 하나.
const PAGES: [(&str, &str); 15] = [
    ("일반", "시작 시"),
    ("모양", "모양 모드"),
    ("오디오", "자동 일치 시간"),
    ("오디오 하드웨어", "장치 클래스"),
    ("자동 저장", "프로젝트 자동 저장"),
    ("색상", "디스플레이 색상 관리"),
    ("그래픽", "합자"),
    ("레이블", "바이올렛 이름"),
    ("미디어", "불확정 미디어 타임베이스"),
    ("미디어 캐시", "위치"),
    ("메모리", "다른 응용 프로그램용 예약 RAM"),
    ("재생", "프리롤"),
    ("플러그인", "개발자 모드 사용"),
    ("타임라인", "비디오 전환 기본 길이"),
    ("트림", "큰 트림 오프셋"),
];

/// 앱 데이터 폴더가 `data`인 앱. 가져오기 대화상자는 `imports`를 차례로 고른다.
fn launch(data: &Path, imports: Vec<PathBuf>) -> Harness<'static, KatarinaApp> {
    let imports = Rc::new(RefCell::new(VecDeque::from(imports)));
    let services = Services {
        preferences: Some(data.join("preferences.json")),
        pick_import: Box::new(move || imports.borrow_mut().pop_front()),
        ..common::services()
    };
    let mut harness = common::harness(services);
    steps(&mut harness, 2);
    harness
}

/// 설정 파일이 `settings`이고 12초(360프레임) 영상 하나를 가져온 편집 화면.
fn editor(settings: serde_json::Value) -> (Harness<'static, KatarinaApp>, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("preferences.json"), settings.to_string()).unwrap();
    let source = dir.path().join("원본.mp4");
    kit::make_clip(&kit::tools(), &source, &ClipSpec::standard());
    let mut harness = launch(dir.path(), vec![source]);
    harness.key_press_modifiers(Modifiers::COMMAND, Key::I);
    let started = Instant::now();
    while harness.state().project().duration() != 360 {
        harness.step();
        assert!(started.elapsed() < Duration::from_secs(20), "the clip did not load");
        std::thread::sleep(Duration::from_millis(5));
    }
    steps(&mut harness, 2);
    (harness, dir)
}

fn steps(harness: &mut Harness<'static, KatarinaApp>, n: usize) {
    for _ in 0..n {
        harness.step();
    }
}

fn chord(harness: &mut Harness<'static, KatarinaApp>, modifiers: Modifiers, key: Key) {
    harness.key_press_modifiers(modifiers, key);
    steps(harness, 2);
}

fn click(harness: &mut Harness<'static, KatarinaApp>, p: Pos2) {
    harness.hover_at(p);
    steps(harness, 1);
    harness.drag_at(p);
    steps(harness, 1);
    harness.drop_at(p);
    steps(harness, 2);
}

fn ruler(harness: &Harness<'static, KatarinaApp>, frame: i64) -> Pos2 {
    harness.state().timeline().ruler_point(frame).unwrap()
}

/// 창 안 메뉴 막대에서 메뉴를 열고 항목을 고른다(항목 이름 뒤에는 단축키가 붙을 수 있다).
fn menu(harness: &mut Harness<'static, KatarinaApp>, path: &[&str]) {
    for name in path {
        let with_shortcut = format!("{name} ");
        harness
            .get_all_by_role(Role::Button)
            .find(|node| {
                node.accesskit_node()
                    .label()
                    .is_some_and(|label| label == *name || label.starts_with(&with_shortcut))
            })
            .unwrap_or_else(|| panic!("no menu item {name:?}"))
            .click();
        steps(harness, 3);
    }
}

/// ⌘,로 설정 창을 열고 왼쪽 목록에서 `page` 쪽으로 간다.
fn open_page(harness: &mut Harness<'static, KatarinaApp>, page: &str) {
    harness.key_press_modifiers(Modifiers::COMMAND, Key::Comma);
    steps(harness, 3);
    go_to(harness, page);
}

fn go_to(harness: &mut Harness<'static, KatarinaApp>, page: &str) {
    harness.get_by_role_and_label(Role::ListItem, page).click();
    steps(harness, 2);
}

fn number(harness: &Harness<'static, KatarinaApp>, label: &str) -> Option<f64> {
    harness.get_by_label(label).accesskit_node().numeric_value()
}

fn saved(data: &Path) -> serde_json::Value {
    std::fs::read_to_string(data.join("preferences.json"))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

/// 트랙의 클립: (시작, 끝).
fn lane(harness: &Harness<'static, KatarinaApp>, track: &str) -> Vec<(i64, i64)> {
    let seq = harness.state().project().sequence().unwrap();
    let track = seq.tracks().find(|t| t.name == track).unwrap();
    track.clips().iter().map(|c| (c.start.0, c.end().0)).collect()
}

/// 트랙의 전환: (시작, 끝).
fn transitions(harness: &Harness<'static, KatarinaApp>, track: &str) -> Vec<(i64, i64)> {
    let seq = harness.state().project().sequence().unwrap();
    let t = seq.tracks().find(|t| t.name == track).unwrap();
    t.transitions()
        .iter()
        .map(|x| {
            let (s, e, _) = t.transition_span(x).unwrap();
            (s.0, e.0)
        })
        .collect()
}

fn pixel(harness: &mut Harness<'static, KatarinaApp>, p: Pos2) -> [u8; 3] {
    let image = harness.render().expect("render");
    let c = image.get_pixel(p.x as u32, p.y as u32).0;
    [c[0], c[1], c[2]]
}

#[test]
fn the_pages_follow_filmcraft_and_ok_keeps_what_cancel_drops() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path();
    let mut harness = launch(data, Vec::new());

    // ⌘,는 일반 쪽을 연다. 쪽은 FilmCraft와 같은 순서다.
    harness.key_press_modifiers(Modifiers::COMMAND, Key::Comma);
    steps(&mut harness, 3);
    let names: Vec<&str> = PAGES.iter().map(|(page, _)| *page).collect();
    let listed: Vec<String> = harness
        .query_all_by_role(Role::ListItem)
        .filter_map(|node| node.accesskit_node().label())
        .filter(|label| names.contains(&label.as_str()))
        .collect();
    assert_eq!(listed, names);
    assert!(harness.query_by_label("미디어 분석 및 전사").is_none());
    assert_eq!(
        harness
            .get_by_role_and_label(Role::ListItem, "일반")
            .accesskit_node()
            .toggled(),
        Some(eframe::egui::accesskit::Toggled::True)
    );
    for (page, field) in PAGES {
        go_to(&mut harness, page);
        assert!(harness.query_all_by_label(field).next().is_some(), "{page}: {field}");
        common::check_names(&harness);
    }

    // 트림 쪽에서 바꾸고 취소하면 남지 않는다.
    assert_eq!(number(&harness, "큰 트림 오프셋"), Some(5.0));
    harness.get_by_label("큰 트림 오프셋").set_value_accesskit(12.0);
    steps(&mut harness, 2);
    harness.get_by_role_and_label(Role::Button, "취소").click();
    steps(&mut harness, 2);
    assert!(harness.query_by_label("큰 트림 오프셋").is_none());
    assert!(saved(data).get("trim").is_none());

    // 여러 쪽에서 바꾸고 확인하면 설정 파일에 남는다. 범위를 벗어난 값은 범위 안으로.
    open_page(&mut harness, "트림");
    harness.get_by_label("큰 트림 오프셋").set_value_accesskit(5000.0);
    go_to(&mut harness, "타임라인");
    harness.get_by_label("비디오 전환 기본 길이").set_value_accesskit(10.0);
    harness.get_by_label("미리 보기 렌더 후 재생").click();
    go_to(&mut harness, "레이블");
    harness.get_by_role_and_label(Role::TextInput, "초록 이름").click();
    steps(&mut harness, 2);
    harness.key_press_modifiers(Modifiers::COMMAND, Key::A);
    steps(&mut harness, 1);
    harness
        .get_by_role_and_label(Role::TextInput, "초록 이름")
        .type_text("숲");
    steps(&mut harness, 2);
    harness.get_by_role_and_label(Role::Button, "확인").click();
    steps(&mut harness, 2);
    let file = saved(data);
    assert_eq!(file["trim"]["large_trim_offset"], 1000);
    assert_eq!(file["timeline"]["video_transition_duration"], 10.0);
    assert_eq!(file["timeline"]["video_transition_unit"], "frames");
    assert_eq!(file["timeline"]["play_after_rendering"], false);
    assert_eq!(file["labels"]["colors"]["green"]["name"], "숲");
    // 레이블 이름은 메뉴에 바로 보인다.
    menu(&mut harness, &["편집", "레이블"]);
    assert!(harness.query_by_label("숲").is_some());
    harness.key_press(Key::Escape);
    steps(&mut harness, 2);
    drop(harness);

    // 다시 띄워도 남아 있고, 재설정…은 그 쪽만 기본값으로 되돌린다(확인해야 남는다).
    let mut harness = launch(data, Vec::new());
    open_page(&mut harness, "트림");
    assert_eq!(number(&harness, "큰 트림 오프셋"), Some(1000.0));
    go_to(&mut harness, "타임라인");
    assert_eq!(number(&harness, "비디오 전환 기본 길이"), Some(10.0));
    harness.get_by_role_and_label(Role::Button, "재설정…").click();
    steps(&mut harness, 2);
    assert_eq!(number(&harness, "비디오 전환 기본 길이"), Some(30.0));
    harness.get_by_role_and_label(Role::Button, "확인").click();
    steps(&mut harness, 2);
    let file = saved(data);
    assert_eq!(file["timeline"]["video_transition_duration"], 30.0);
    assert_eq!(file["timeline"]["play_after_rendering"], true);
    assert_eq!(file["trim"]["large_trim_offset"], 1000);
    assert_eq!(file["labels"]["colors"]["green"]["name"], "숲");
}

#[test]
fn trims_steps_transitions_and_labels_follow_the_settings() {
    let (mut harness, _dir) = editor(json!({
        "trim": {"large_trim_offset": 12},
        "playback": {"step_many_frames": 3},
        "timeline": {"video_transition_duration": 10, "video_transition_unit": "frames"},
        "labels": {
            "colors": {"green": {"name": "숲", "color": "#ff00ff"}},
            "defaults": {"movie": Label::Mango}
        }
    }));
    let label_of = |harness: &Harness<'static, KatarinaApp>, n: usize| {
        let project = harness.state().project();
        let seq = project.sequence().unwrap();
        project.clip_label(&seq.tracks().find(|t| t.name == "V1").unwrap().clips()[n])
    };
    // 레이블 기본값: 가져온 동영상은 망고.
    assert_eq!(label_of(&harness, 0), Label::Mango);

    // 여러 프레임 앞으로(⇧→)는 설정 ▸ 재생의 3프레임.
    let p = ruler(&harness, 100);
    click(&mut harness, p);
    chord(&mut harness, Modifiers::SHIFT, Key::ArrowRight);
    assert_eq!(harness.state().project().playhead(), SeqFrame(103));

    // 큰 트림 오프셋: ⌥⇧→와 트림 모니터의 단추가 12프레임이다.
    let p = ruler(&harness, 120);
    click(&mut harness, p);
    chord(&mut harness, Modifiers::COMMAND, Key::K);
    let p = ruler(&harness, 110);
    click(&mut harness, p);
    chord(&mut harness, Modifiers::SHIFT, Key::T);
    assert!(harness.query_by_label("+12").is_some());
    chord(&mut harness, Modifiers::ALT | Modifiers::SHIFT, Key::ArrowRight);
    assert_eq!(lane(&harness, "V1"), [(0, 132), (132, 360)]);
    harness.get_by_label("+12").click();
    steps(&mut harness, 2);
    assert_eq!(lane(&harness, "V1"), [(0, 144), (144, 360)]);
    harness.get_by_label("트림 모드 종료").click();
    steps(&mut harness, 2);

    // 기본 전환 길이: 비디오 전환은 10프레임.
    let p = ruler(&harness, 144);
    click(&mut harness, p);
    chord(&mut harness, Modifiers::COMMAND, Key::D);
    assert_eq!(transitions(&harness, "V1"), [(139, 149)]);

    // 레이블 이름과 색: 초록은 "숲"이고, 초록 마커의 깃발은 고른 색이다.
    let p = ruler(&harness, 250);
    click(&mut harness, p);
    harness.key_press(Key::M);
    steps(&mut harness, 2);
    let flag = harness.state().timeline().marker_point(250).unwrap();
    assert_eq!(pixel(&mut harness, flag), [255, 0, 255]);
    let first = {
        let seq = harness.state().project().sequence().unwrap();
        harness.state().timeline().lane_point(seq, "V1", 50).unwrap()
    };
    click(&mut harness, first);
    menu(&mut harness, &["편집", "레이블", "숲"]);
    assert_eq!(label_of(&harness, 0), Label::Green);
    common::check_names(&harness);
}

#[test]
fn the_theme_changes_as_soon_as_ok_is_pressed() {
    let dir = tempfile::tempdir().unwrap();
    let mut harness = launch(dir.path(), Vec::new());
    let area = harness.state().panel_rect(Panel::Timeline).unwrap();
    let spot = area.right_bottom() - eframe::egui::vec2(20.0, 20.0);
    let brightness = |c: [u8; 3]| c.iter().map(|v| u32::from(*v)).sum::<u32>();
    let darkest = brightness(pixel(&mut harness, spot));

    // 어두운 테마를 "어두움"으로: 패널이 조금 밝아진다.
    open_page(&mut harness, "모양");
    harness.get_by_role_and_label(Role::RadioButton, "어두움").click();
    steps(&mut harness, 2);
    harness.get_by_role_and_label(Role::Button, "확인").click();
    steps(&mut harness, 3);
    let dark = brightness(pixel(&mut harness, spot));
    assert!(dark > darkest, "{dark} > {darkest}");
    assert_eq!(saved(dir.path())["appearance"]["dark_theme"], "dark");
    common::check_names(&harness);
}
