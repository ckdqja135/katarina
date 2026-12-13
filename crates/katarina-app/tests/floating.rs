//! 도킹을 해제해 자기 창에 띄운 패널을 실제 앱 코드로 써 본다. 동작은 FilmCraft와 같다.
//!
//! ≡ 메뉴의 "패널 도킹 해제"와 "패널 도킹", ⌘(Ctrl)를 누른 채 탭 끌기, 앱 창 밖으로 탭 끌기, 떠 있는 창 안의
//! 단추, 창 메뉴로 창 앞으로 가져오기, 창을 닫으면 패널이 닫히고 다시 열면 그 자리에 뜨는 것, 작업 영역마다 따로인
//! 떠 있는 패널과 "저장된 레이아웃으로 재설정"을 본다.
//!
//! 하네스는 운영체제 창을 띄울 수 없어서 떠 있는 창을 앱 창 안의 egui 창으로 그린다. 운영체제 창(즉시
//! 뷰포트)으로 그리는 길은 가짜 창으로 대신해, 그 창에 들어온 키(Space)와 ≡ 메뉴, 창 닫기를 본다.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui::{self, Key, Modifiers, PointerButton, Pos2, Rect, Role, ViewportCommand, ViewportId, pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use katarina_app::dock::Panel;
use katarina_app::{KatarinaApp, Services};
use katarina_testkit::{self as kit, ClipSpec};

mod common;

fn app() -> Harness<'static, KatarinaApp> {
    let mut harness = common::harness(common::services());
    steps(&mut harness, 4);
    harness
}

fn steps(harness: &mut Harness<'static, KatarinaApp>, n: usize) {
    for _ in 0..n {
        harness.step();
    }
}

fn rect(harness: &Harness<'static, KatarinaApp>, panel: Panel) -> Rect {
    harness
        .state()
        .panel_rect(panel)
        .unwrap_or_else(|| panic!("{panel:?} is not laid out"))
}

fn near(a: Rect, b: Rect) -> bool {
    (a.min - b.min).length() <= 1.0 && (a.max - b.max).length() <= 1.0
}

/// 이름이 `name`이거나 `name `으로 시작하는(뒤에 단축키가 붙은) 단추.
fn button<'h>(harness: &'h Harness<'static, KatarinaApp>, name: &str) -> egui_kittest::Node<'h> {
    let with_shortcut = format!("{name} ");
    harness
        .get_all_by_role(Role::Button)
        .find(|node| {
            node.accesskit_node()
                .label()
                .is_some_and(|label| label == name || label.starts_with(&with_shortcut))
        })
        .unwrap_or_else(|| panic!("no button {name:?}"))
}

/// 이름이 `name`이거나 `name `으로 시작하는 단추를 누른다.
fn click_button(harness: &mut Harness<'static, KatarinaApp>, name: &str) {
    button(harness, name).click();
    steps(harness, 3);
}

/// 한 점을 마우스로 누른다.
fn click_at(harness: &mut Harness<'static, KatarinaApp>, p: Pos2) {
    harness.hover_at(p);
    harness.drag_at(p);
    harness.drop_at(p);
    steps(harness, 3);
}

/// 앞에 나온 탭(이름 뒤에 ≡)의 ≡를 눌러 패널 메뉴를 연다.
fn open_panel_menu(harness: &mut Harness<'static, KatarinaApp>, title: &str) {
    let label = format!("{title}≡");
    let tab = harness
        .get_all_by_role(Role::Tab)
        .find(|node| node.accesskit_node().label().is_some_and(|l| l == label))
        .unwrap_or_else(|| panic!("no tab {label:?}"))
        .rect();
    click_at(harness, pos2(tab.right() - 6.0, tab.center().y));
}

const PROJECT_GROUP: [Panel; 6] = [
    Panel::Project,
    Panel::MediaBrowser,
    Panel::Info,
    Panel::Effects,
    Panel::Markers,
    Panel::History,
];

#[test]
fn an_undocked_panel_floats_in_its_own_window_and_docks_back_where_it_was() {
    let mut harness = app();
    let program = rect(&harness, Panel::Program);
    let source = rect(&harness, Panel::Source);

    open_panel_menu(&mut harness, "프로그램");
    click_button(&mut harness, "패널 도킹 해제");
    assert_eq!(harness.state().floating_panels(), [Panel::Program]);
    assert!(
        harness.state().panels().contains(&Panel::Program),
        "a floating panel is open"
    );
    assert_eq!(harness.state().panel_group(Panel::Program), [Panel::Program]);
    assert_eq!(harness.state().focused_panel(), Some(Panel::Program));
    // 소스 묶음이 비운 자리를 차지하고, 프로그램 모니터는 이름이 같은 창에 그려진다.
    assert!(rect(&harness, Panel::Source).width() > source.width() + 100.0);
    let window = harness.get_by_role_and_label(Role::Window, "프로그램").rect();
    let floating = rect(&harness, Panel::Program);
    assert!(window.contains_rect(floating), "{floating:?} in {window:?}");
    // 창은 패널이 있던 자리 가까이에 패널만 한 크기로 뜬다.
    assert!((window.left_top() - program.left_top()).length() < 50.0, "{window:?}");
    assert!((window.size() - program.size()).length() < 20.0, "{window:?}");
    common::check_names(&harness);

    // 떠 있는 창의 ≡ 메뉴에는 "패널 도킹"이 있고(최대화는 없다), 누르면 떼어 내기 전 자리로 돌아간다.
    open_panel_menu(&mut harness, "프로그램");
    assert!(harness.query_by_label("패널 도킹 해제").is_none());
    assert!(harness.query_by_label("프레임 최대화").is_none());
    click_button(&mut harness, "패널 도킹");
    assert!(harness.state().floating_panels().is_empty());
    assert!(
        harness.query_by_role_and_label(Role::Window, "프로그램").is_none(),
        "the window is gone"
    );
    assert!(near(rect(&harness, Panel::Program), program), "{program:?}");
    assert!(near(rect(&harness, Panel::Source), source), "{source:?}");
    assert_eq!(harness.state().focused_panel(), Some(Panel::Program));
}

#[test]
fn a_floating_panel_works_comes_forward_from_the_window_menu_and_closes_with_its_window() {
    let mut harness = app();
    open_panel_menu(&mut harness, "프로젝트");
    click_button(&mut harness, "패널 도킹 해제");
    assert_eq!(harness.state().floating_panels(), [Panel::Project]);
    assert_eq!(harness.state().panel_group(Panel::Info), PROJECT_GROUP[1..]);

    // 떠 있는 창 안의 단추도 그대로 쓴다: 아래 도구줄의 새 빈.
    let bins = harness.state().project().bins().len();
    let button = harness.get_by_role_and_label(Role::Button, "새 빈").rect();
    assert!(rect(&harness, Panel::Project).contains_rect(button), "{button:?}");
    click_at(&mut harness, button.center());
    harness.key_press(Key::Enter);
    steps(&mut harness, 3);
    assert_eq!(harness.state().project().bins().len(), bins + 1);

    // 앱 창의 패널을 누르면 그 패널로 포커스가 가고, 창 메뉴로 고르면 떠 있는 창이 다시 포커스를 받는다.
    let timeline = rect(&harness, Panel::Timeline).center();
    click_at(&mut harness, timeline);
    assert_eq!(harness.state().focused_panel(), Some(Panel::Timeline));
    click_button(&mut harness, "창");
    click_button(&mut harness, "프로젝트");
    assert_eq!(harness.state().focused_panel(), Some(Panel::Project));
    assert_eq!(harness.state().floating_panels(), [Panel::Project]);

    // 창을 닫으면 패널이 닫히고, 창 메뉴로 다시 열면 그 자리에 다시 뜬다.
    let window = harness.get_by_role_and_label(Role::Window, "프로젝트").rect();
    click_button(&mut harness, "Close window");
    assert!(harness.state().floating_panels().is_empty());
    assert!(!harness.state().panels().contains(&Panel::Project));
    click_button(&mut harness, "창");
    click_button(&mut harness, "프로젝트");
    assert_eq!(harness.state().floating_panels(), [Panel::Project]);
    let reopened = harness.get_by_role_and_label(Role::Window, "프로젝트").rect();
    assert!(
        (reopened.left_top() - window.left_top()).length() <= 1.0,
        "{reopened:?}"
    );

    // 도킹하면 프로젝트 묶음으로 돌아간다.
    open_panel_menu(&mut harness, "프로젝트");
    click_button(&mut harness, "패널 도킹");
    assert!(harness.state().floating_panels().is_empty());
    assert!(harness.state().panel_group(Panel::Info).contains(&Panel::Project));
    common::check_names(&harness);
}

#[test]
fn dragging_a_tab_with_command_held_undocks_it_where_it_is_dropped() {
    let mut harness = app();
    harness.get_by_role_and_label(Role::Tab, "정보").click();
    steps(&mut harness, 3);
    let info = harness.get_by_role_and_label(Role::Tab, "정보≡").rect().center();
    let to = rect(&harness, Panel::Source).center();
    harness.event(egui::Event::ModifiersChanged(Modifiers::COMMAND));
    harness.hover_at(info);
    steps(&mut harness, 1);
    harness.drag_at(info);
    steps(&mut harness, 1);
    for i in 1..=8 {
        harness.hover_at(info + (to - info) * (i as f32 / 8.0));
        steps(&mut harness, 1);
    }
    harness.drop_at(to);
    harness.event(egui::Event::ModifiersChanged(Modifiers::NONE));
    steps(&mut harness, 3);
    assert_eq!(harness.state().floating_panels(), [Panel::Info]);
    let window = harness.get_by_role_and_label(Role::Window, "정보").rect();
    assert!((window.left_top() - to).length() <= 2.0, "{window:?} at {to:?}");
    // 끈 탭은 다른 묶음으로 옮겨지지 않았다.
    assert_eq!(
        harness.state().panel_group(Panel::Project),
        [
            Panel::Project,
            Panel::MediaBrowser,
            Panel::Effects,
            Panel::Markers,
            Panel::History
        ]
    );
}

#[test]
fn floating_panels_belong_to_their_workspace_and_reset_docks_them_all() {
    let mut harness = app();
    let program = rect(&harness, Panel::Program);
    open_panel_menu(&mut harness, "프로그램");
    click_button(&mut harness, "패널 도킹 해제");
    open_panel_menu(&mut harness, "프로젝트");
    click_button(&mut harness, "패널 도킹 해제");
    assert_eq!(harness.state().floating_panels(), [Panel::Program, Panel::Project]);

    // 다른 작업 영역(⌥⇧3 색상)에는 떠 있는 패널이 없고, 돌아오면(⌥⇧1 편집) 다시 뜬다.
    harness.key_press_modifiers(Modifiers::ALT | Modifiers::SHIFT, Key::Num3);
    steps(&mut harness, 3);
    assert!(harness.state().floating_panels().is_empty());
    assert!(harness.query_by_role_and_label(Role::Window, "프로그램").is_none());
    harness.key_press_modifiers(Modifiers::ALT | Modifiers::SHIFT, Key::Num1);
    steps(&mut harness, 3);
    assert_eq!(harness.state().floating_panels(), [Panel::Program, Panel::Project]);
    assert!(harness.query_by_role_and_label(Role::Window, "프로그램").is_some());

    // 저장된 레이아웃으로 재설정하면 모두 처음 배치로 돌아온다.
    click_button(&mut harness, "작업 영역");
    click_button(&mut harness, "저장된 레이아웃으로 재설정");
    assert!(harness.state().floating_panels().is_empty());
    assert_eq!(harness.state().panel_group(Panel::Project), PROJECT_GROUP);
    assert!(near(rect(&harness, Panel::Program), program));
}

/// 운영체제 창 대신 쓰는 가짜 창: 떠 있는 패널의 즉시 뷰포트를 600×400 창으로 그린다. 넣어 둔 입력은 다음
/// 프레임에 그 창에 들어가고, 그 창이 마지막으로 그린 접근성 노드(역할, 이름, 자리)를 남긴다.
#[derive(Default)]
struct OsWindows {
    shown: Vec<(ViewportId, String)>,
    /// 프레임마다 받은 창 설정.
    builders: Vec<egui::ViewportBuilder>,
    events: Vec<egui::Event>,
    close: bool,
    nodes: Vec<(egui::accesskit::Role, String, Rect)>,
}

fn os_windows(harness: &Harness<'static, KatarinaApp>) -> Rc<RefCell<OsWindows>> {
    let windows = Rc::new(RefCell::new(OsWindows::default()));
    let shared = windows.clone();
    harness.ctx.set_embed_viewports(false);
    egui::Context::set_immediate_viewport_renderer(move |ctx, viewport| {
        let id = viewport.ids.this;
        let (events, close) = {
            let mut w = shared.borrow_mut();
            (std::mem::take(&mut w.events), std::mem::take(&mut w.close))
        };
        let mut info = egui::ViewportInfo {
            native_pixels_per_point: Some(1.0),
            focused: Some(true),
            ..Default::default()
        };
        if close {
            info.events.push(egui::ViewportEvent::Close);
        }
        let mut input = egui::RawInput {
            viewport_id: id,
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(600.0, 400.0))),
            events,
            ..Default::default()
        };
        input.viewports.insert(id, info);
        let mut ui = viewport.viewport_ui_cb;
        let mut output = ctx.run_ui(input, |root| ui(root));
        // 그림은 그리지 않는다.
        output.textures_delta.clear();
        let nodes = output.platform_output.accesskit_update.map_or_else(Vec::new, |update| {
            update
                .nodes
                .into_iter()
                .filter_map(|(_, node)| {
                    let b = node.bounds()?;
                    let rect = Rect::from_min_max(pos2(b.x0 as f32, b.y0 as f32), pos2(b.x1 as f32, b.y1 as f32));
                    Some((node.role(), node.label()?.to_string(), rect))
                })
                .collect()
        });
        let mut w = shared.borrow_mut();
        w.shown.push((id, viewport.builder.title.clone().unwrap_or_default()));
        w.builders.push(viewport.builder.clone());
        w.nodes = nodes;
    });
    windows
}

/// 가짜 창 안의 위젯 자리.
fn node(windows: &RefCell<OsWindows>, role: egui::accesskit::Role, label: &str) -> Rect {
    let windows = windows.borrow();
    let found = windows.nodes.iter().find(|(r, l, _)| *r == role && l == label);
    found.unwrap_or_else(|| panic!("no {role:?} {label:?} in the window")).2
}

/// 가짜 창 안의 한 점을 누른다(누르고 다음 프레임에 뗀다).
fn click_in_window(harness: &mut Harness<'static, KatarinaApp>, windows: &RefCell<OsWindows>, p: Pos2) {
    let button = |pressed| egui::Event::PointerButton {
        pos: p,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    windows.borrow_mut().events = vec![egui::Event::PointerMoved(p), button(true)];
    harness.step();
    windows.borrow_mut().events = vec![button(false)];
    steps(harness, 3);
}

fn key_in_window(harness: &mut Harness<'static, KatarinaApp>, windows: &RefCell<OsWindows>, key: Key) {
    let event = |pressed| egui::Event::Key {
        key,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers: Modifiers::NONE,
    };
    windows.borrow_mut().events = vec![event(true)];
    harness.step();
    windows.borrow_mut().events = vec![event(false)];
    steps(harness, 2);
}

/// 12초 영상으로 시퀀스를 만든 편집 화면. 가짜 창은 그리지 않으므로 그림을 그리지 않는 하네스다.
fn editor(dir: &tempfile::TempDir) -> Harness<'static, KatarinaApp> {
    let tools = kit::tools();
    let source = dir.path().join("원본.mp4");
    kit::make_clip(&tools, &source, &ClipSpec::standard());
    let imports: Rc<RefCell<VecDeque<PathBuf>>> = Rc::new(RefCell::new(VecDeque::from([source])));
    let services = Services {
        pick_import: Box::new(move || imports.borrow_mut().pop_front()),
        ..common::services()
    };
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1280.0, 820.0))
        .with_context_setup(|ctx| ctx.add_font_provider(Arc::new(egui_system_font_provider::SystemFontProvider::new())))
        .with_accessibility_check(false)
        .build_eframe(|cc| KatarinaApp::new(cc, services));
    harness.step();
    harness.key_press_modifiers(Modifiers::COMMAND, Key::I);
    let started = Instant::now();
    while harness.state().project().sequence().is_none() {
        harness.step();
        assert!(started.elapsed() < Duration::from_secs(20), "import");
        std::thread::sleep(Duration::from_millis(5));
    }
    steps(&mut harness, 2);
    harness
}

/// ≡를 끌어 앱 창(1280×820) 밖, 오른쪽 모니터에 놓으면 그 자리에 패널만 든 창이 최대화되어 뜬다.
#[test]
fn dragging_a_tab_out_of_the_app_window_opens_it_maximized_where_it_is_dropped() {
    let dir = tempfile::tempdir().unwrap();
    let mut harness = editor(&dir);
    let windows = os_windows(&harness);
    let tab = harness.get_by_role_and_label(Role::Tab, "프로그램≡").rect();
    let from = pos2(tab.right() - 6.0, tab.center().y);
    let to = pos2(1280.0 + 600.0, 400.0);
    harness.hover_at(from);
    steps(&mut harness, 1);
    harness.drag_at(from);
    steps(&mut harness, 1);
    for i in 1..=8 {
        harness.hover_at(from + (to - from) * (i as f32 / 8.0));
        steps(&mut harness, 1);
    }
    harness.drop_at(to);
    steps(&mut harness, 3);
    assert_eq!(harness.state().floating_panels(), [Panel::Program]);
    let windows = windows.borrow();
    assert_eq!(windows.shown.first().map(|(_, t)| t.as_str()), Some("프로그램"));
    let first = &windows.builders[0];
    assert_eq!(first.maximized, Some(true), "the window fills that screen");
    let center = first.position.unwrap() + first.inner_size.unwrap() / 2.0;
    assert!((center - to).length() <= 1.0, "{center:?} at {to:?}");
    // 최대화는 창을 만들 때 한 번만 한다.
    assert!(windows.builders[1..].iter().all(|b| b.maximized.is_none()));
    drop(windows);
    assert!(
        harness.query_by_label("프로그램≡").is_none(),
        "gone from the app window"
    );

    // 앱 창 안에 놓으면 지금처럼 배치 안에서 옮긴다(떼어 내지 않는다).
    let tab = harness.get_by_role_and_label(Role::Tab, "정보").rect().center();
    let to = rect(&harness, Panel::Source).center();
    harness.hover_at(tab);
    steps(&mut harness, 1);
    harness.drag_at(tab);
    steps(&mut harness, 1);
    for i in 1..=8 {
        harness.hover_at(tab + (to - tab) * (i as f32 / 8.0));
        steps(&mut harness, 1);
    }
    harness.drop_at(to);
    steps(&mut harness, 3);
    assert_eq!(harness.state().floating_panels(), [Panel::Program]);
    assert!(harness.state().panel_group(Panel::Source).contains(&Panel::Info));
}

#[test]
fn a_floating_os_window_takes_the_app_shortcuts_its_menu_and_its_close_button() {
    let dir = tempfile::tempdir().unwrap();
    let mut harness = editor(&dir);
    let windows = os_windows(&harness);
    open_panel_menu(&mut harness, "프로그램");
    click_button(&mut harness, "패널 도킹 해제");
    assert_eq!(harness.state().floating_panels(), [Panel::Program]);
    let (viewport, title) = windows.borrow().shown.last().cloned().expect("the window was drawn");
    assert_eq!(title, "프로그램");
    assert!(
        harness.query_by_label("프로그램≡").is_none(),
        "nothing is drawn in the app window"
    );

    // 떠 있는 창에 누른 Space는 앱 창의 단축키처럼 재생하고 멈춘다.
    let playing = |h: &Harness<'static, KatarinaApp>| h.state().player_snapshot().is_some_and(|s| s.playing);
    key_in_window(&mut harness, &windows, Key::Space);
    assert!(playing(&harness), "Space in the floating window plays");
    let started = Instant::now();
    while harness.state().project().playhead().0 < 10 {
        harness.step();
        assert!(started.elapsed() < Duration::from_secs(20), "the sequence did not play");
        std::thread::sleep(Duration::from_millis(5));
    }
    key_in_window(&mut harness, &windows, Key::Space);
    assert!(!playing(&harness), "Space again stops");

    // 창 메뉴로 고르면 그 창을 앞으로 가져온다.
    click_button(&mut harness, "창");
    button(&harness, "프로그램").click();
    let mut focused = false;
    for _ in 0..3 {
        harness.step();
        focused |= harness
            .output()
            .viewport_output
            .get(&viewport)
            .is_some_and(|v| v.commands.contains(&ViewportCommand::Focus));
    }
    assert!(focused, "the window is brought to the front");

    // 창의 ≡ 메뉴는 그 창에 열린다. 창을 닫으면 패널이 닫히고, 다시 열면 다시 뜬다.
    let tab = node(&windows, egui::accesskit::Role::Tab, "프로그램≡");
    click_in_window(&mut harness, &windows, pos2(tab.right() - 6.0, tab.center().y));
    assert!(
        harness.query_by_label("패널 도킹").is_none(),
        "the menu is not in the app window"
    );
    node(&windows, egui::accesskit::Role::Button, "패널 도킹");
    windows.borrow_mut().close = true;
    steps(&mut harness, 3);
    assert!(harness.state().floating_panels().is_empty());
    assert!(!harness.state().panels().contains(&Panel::Program));
    click_button(&mut harness, "창");
    click_button(&mut harness, "프로그램");
    assert_eq!(harness.state().floating_panels(), [Panel::Program]);

    // ≡ 메뉴의 "패널 도킹"으로 돌아온다.
    let tab = node(&windows, egui::accesskit::Role::Tab, "프로그램≡");
    click_in_window(&mut harness, &windows, pos2(tab.right() - 6.0, tab.center().y));
    let dock = node(&windows, egui::accesskit::Role::Button, "패널 도킹");
    click_in_window(&mut harness, &windows, dock.center());
    assert!(harness.state().floating_panels().is_empty());
    assert!(
        harness
            .get_by_role_and_label(Role::Tab, "프로그램≡")
            .rect()
            .is_positive()
    );
}
