//! 편집 화면의 패널 배치와 상단 바·메뉴의 동작을 실제 앱 코드로 확인한다.
//!
//! 기본 배치가 FilmCraft의 편집 작업 영역과 같은 비율인지, 창 크기가 바뀌어도 도구와
//! 오디오 미터의 너비가 그대로인지, 탭·경계를 끌고 ≡ 메뉴로 패널을 닫았다 다시 여는
//! 동작, 그리고 전체 화면·도움말·종료 명령을 본다.

use eframe::egui::{self, Key, Modifiers, OutputCommand, Rect, Role, ViewportCommand, ViewportId};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use katarina_app::dock::Panel;
use katarina_app::{KatarinaApp, Mode};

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

/// 이름이 `name`이거나 `name `으로 시작하는(뒤에 단축키가 붙은) 단추를 누른다.
fn click_button(harness: &mut Harness<'static, KatarinaApp>, name: &str) {
    let with_shortcut = format!("{name} ");
    harness
        .get_all_by_role(Role::Button)
        .find(|node| {
            node.accesskit_node()
                .label()
                .is_some_and(|label| label == name || label.starts_with(&with_shortcut))
        })
        .unwrap_or_else(|| panic!("no button {name:?}"))
        .click();
    steps(harness, 3);
}

/// 패널 탭(앞에 나온 탭은 이름 뒤에 ≡가 붙는다).
fn tab_rect(harness: &Harness<'static, KatarinaApp>, title: &str) -> Rect {
    let active = format!("{title}≡");
    harness
        .get_all_by_role(Role::Tab)
        .find(|node| {
            node.accesskit_node()
                .label()
                .is_some_and(|label| label == title || label == active)
        })
        .unwrap_or_else(|| panic!("no tab {title:?}"))
        .rect()
}

fn drag(harness: &mut Harness<'static, KatarinaApp>, from: egui::Pos2, to: egui::Pos2) {
    harness.hover_at(from);
    steps(harness, 1);
    harness.drag_at(from);
    steps(harness, 1);
    for i in 1..=8 {
        harness.hover_at(from + (to - from) * (i as f32 / 8.0));
        steps(harness, 1);
    }
    harness.drop_at(to);
    steps(harness, 3);
}

fn opened_urls(harness: &Harness<'static, KatarinaApp>) -> Vec<String> {
    harness
        .output()
        .platform_output
        .commands
        .iter()
        .filter_map(|command| match command {
            OutputCommand::OpenUrl(open) => Some(open.url.clone()),
            _ => None,
        })
        .collect()
}

fn viewport_commands(harness: &Harness<'static, KatarinaApp>) -> Vec<ViewportCommand> {
    harness
        .output()
        .viewport_output
        .get(&ViewportId::ROOT)
        .map_or_else(Vec::new, |viewport| viewport.commands.clone())
}

#[test]
fn the_default_layout_has_filmcrafts_proportions_and_keeps_narrow_panels_fixed() {
    let mut harness = app();
    common::check_names(&harness);
    // 상단 바 38과 상태 표시줄 20을 뺀 본문.
    let body_width = 1278.0;
    let body_height = 820.0 - 38.0 - 1.0 - 20.0 - 2.0;
    let near = |value: f32, expected: f32, tolerance: f32| (value - expected).abs() <= tolerance;

    let source = rect(&harness, Panel::Source);
    let program = rect(&harness, Panel::Program);
    let properties = rect(&harness, Panel::Properties);
    let project = rect(&harness, Panel::Project);
    let timeline = rect(&harness, Panel::Timeline);
    assert!(near(source.height(), body_height * 0.57, 4.0), "top row {source:?}");
    assert!(
        near(project.height(), body_height * 0.43, 4.0),
        "bottom row {project:?}"
    );
    assert!(
        near(properties.width(), body_width * 0.28, 4.0),
        "properties {properties:?}"
    );
    assert!(
        near(source.width(), program.width(), 2.0),
        "source {source:?} / program {program:?}"
    );
    assert!(near(project.width(), body_width * 0.29, 4.0), "project {project:?}");
    assert!(near(rect(&harness, Panel::Tools).width(), 64.0, 1.0));
    assert!(near(rect(&harness, Panel::AudioMeters).width(), 116.0, 1.0));
    assert_eq!(
        harness.state().panel_group(Panel::Source),
        [Panel::Source, Panel::EffectControls]
    );
    assert_eq!(
        harness.state().panel_group(Panel::Project),
        [
            Panel::Project,
            Panel::MediaBrowser,
            Panel::Info,
            Panel::Effects,
            Panel::Markers,
            Panel::History
        ]
    );
    assert!(timeline.left() > rect(&harness, Panel::Tools).right());

    // 창을 키우면 비율로 나눈 패널은 함께 커지고, 도구와 오디오 미터는 그대로다.
    harness.set_size(egui::vec2(1600.0, 1000.0));
    steps(&mut harness, 4);
    assert!(near(rect(&harness, Panel::Tools).width(), 64.0, 1.0));
    assert!(near(rect(&harness, Panel::AudioMeters).width(), 116.0, 1.0));
    assert!(near(rect(&harness, Panel::Properties).width(), 1598.0 * 0.28, 4.0));
    assert!(rect(&harness, Panel::Timeline).width() > timeline.width() + 200.0);
}

#[test]
fn dividers_and_tabs_can_be_dragged_and_the_workspace_reset() {
    let mut harness = app();

    // 위아래 경계를 60 내리면 위 패널이 그만큼 커진다. 도구 너비는 그대로다.
    let top = rect(&harness, Panel::Program);
    let divider = egui::pos2(top.center().x, top.bottom() + 2.0);
    drag(&mut harness, divider, divider + egui::vec2(0.0, 60.0));
    let moved = rect(&harness, Panel::Program);
    assert!(
        (moved.height() - top.height() - 60.0).abs() <= 3.0,
        "{top:?} -> {moved:?}"
    );
    assert!((rect(&harness, Panel::Tools).width() - 64.0).abs() <= 1.0);

    // 도구 옆 경계를 끌면 도구가 넓어지고, 그 너비가 유지된다.
    let tools = rect(&harness, Panel::Tools);
    let edge = egui::pos2(tools.right() + 2.0, tools.center().y);
    drag(&mut harness, edge, edge + egui::vec2(30.0, 0.0));
    // egui는 조금 움직인 뒤에야 끌기로 보므로 처음 몇 점은 반영되지 않는다.
    let wider = rect(&harness, Panel::Tools).width();
    assert!((84.0..=95.0).contains(&wider), "tools are {wider} wide");
    harness.set_size(egui::vec2(1500.0, 900.0));
    steps(&mut harness, 4);
    assert!((rect(&harness, Panel::Tools).width() - wider).abs() <= 1.0);

    // 정보 탭을 프로그램 모니터 가운데에 놓으면 그 묶음의 탭이 된다.
    let info = tab_rect(&harness, "정보").center();
    let target = rect(&harness, Panel::Program).center();
    drag(&mut harness, info, target);
    let group = harness.state().panel_group(Panel::Info);
    assert!(group.contains(&Panel::Program), "info is now with {group:?}");

    // 상단 바의 작업 영역 메뉴로 처음 배치로 돌아간다.
    click_button(&mut harness, "작업 영역");
    click_button(&mut harness, "저장된 레이아웃으로 재설정");
    assert_eq!(
        harness.state().panel_group(Panel::Info),
        [
            Panel::Project,
            Panel::MediaBrowser,
            Panel::Info,
            Panel::Effects,
            Panel::Markers,
            Panel::History
        ]
    );
    assert!((rect(&harness, Panel::Tools).width() - 64.0).abs() <= 1.0);
    common::check_names(&harness);
}

#[test]
fn a_closed_panel_comes_back_from_the_window_menu() {
    let mut harness = app();

    // 정보 탭을 앞으로 가져오고 ≡를 눌러 패널을 닫는다.
    harness.get_by_role_and_label(Role::Tab, "정보").click();
    steps(&mut harness, 3);
    let menu = {
        let info = tab_rect(&harness, "정보");
        egui::pos2(info.right() - 6.0, info.center().y)
    };
    harness.hover_at(menu);
    harness.drag_at(menu);
    harness.drop_at(menu);
    steps(&mut harness, 3);
    click_button(&mut harness, "패널 닫기");
    assert!(!harness.state().panels().contains(&Panel::Info));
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

    // 창 ▸ 정보로 다시 열면 원래 묶음으로 돌아가 앞에 나온다.
    click_button(&mut harness, "창");
    click_button(&mut harness, "정보");
    assert_eq!(
        harness.state().panel_group(Panel::Info),
        [
            Panel::Project,
            Panel::MediaBrowser,
            Panel::Effects,
            Panel::Markers,
            Panel::History,
            Panel::Info
        ]
    );
    assert_eq!(harness.state().focused_panel(), Some(Panel::Info));
}

#[test]
fn a_panel_can_be_maximised_and_restored() {
    let mut harness = app();
    let timeline = rect(&harness, Panel::Timeline);
    let whole = rect(&harness, Panel::Timeline).union(rect(&harness, Panel::Program));

    // `는 포인터 아래 패널(타임라인)을 최대화한다: 배치 영역을 혼자 차지한다.
    harness.hover_at(timeline.center());
    steps(&mut harness, 1);
    harness.key_press(Key::Backtick);
    steps(&mut harness, 3);
    let big = rect(&harness, Panel::Timeline);
    assert!(big.contains_rect(whole), "{big:?} covers the layout {whole:?}");
    assert!(
        harness.state().panel_rect(Panel::Program).is_none(),
        "other panels are hidden"
    );
    assert_eq!(harness.state().focused_panel(), Some(Panel::Timeline));

    // 다시 누르면 배치가 그대로 돌아온다.
    harness.key_press(Key::Backtick);
    steps(&mut harness, 3);
    assert_eq!(rect(&harness, Panel::Timeline), timeline);

    // ≡ 메뉴: 프레임 최대화와 프레임 복원.
    harness.get_by_role_and_label(Role::Tab, "정보").click();
    steps(&mut harness, 3);
    let menu = |harness: &Harness<'static, KatarinaApp>| {
        let info = tab_rect(harness, "정보");
        egui::pos2(info.right() - 6.0, info.center().y)
    };
    let at = menu(&harness);
    harness.hover_at(at);
    harness.drag_at(at);
    harness.drop_at(at);
    steps(&mut harness, 3);
    click_button(&mut harness, "프레임 최대화");
    assert!(rect(&harness, Panel::Info).contains_rect(whole));
    // Shift+`는 포커스를 가진 패널(정보)을 되돌리고 다시 최대화한다.
    harness.key_press_modifiers(Modifiers::SHIFT, Key::Backtick);
    steps(&mut harness, 3);
    assert!(harness.state().panel_rect(Panel::Program).is_some());
    harness.key_press_modifiers(Modifiers::SHIFT, Key::Backtick);
    steps(&mut harness, 3);
    assert!(harness.state().panel_rect(Panel::Program).is_none());
    // 다른 패널을 열면(창 메뉴) 배치가 돌아온다.
    click_button(&mut harness, "창");
    click_button(&mut harness, "타임라인");
    assert!(harness.state().panel_rect(Panel::Program).is_some());
    assert_eq!(harness.state().focused_panel(), Some(Panel::Timeline));
}

#[test]
fn header_and_help_commands_reach_the_window_and_the_browser() {
    let mut harness = app();

    // 명령은 누른 다음 프레임의 출력에 실린다.
    harness.get_by_role_and_label(Role::Button, "전체 화면").click();
    harness.step();
    assert!(
        viewport_commands(&harness).contains(&ViewportCommand::Fullscreen(true)),
        "{:?}",
        viewport_commands(&harness)
    );

    for (item, url) in [
        ("문제 신고…", "https://github.com/ckdqja135/katarina/issues"),
        (
            "업데이트 확인…",
            "https://github.com/ckdqja135/katarina/releases/latest",
        ),
    ] {
        click_button(&mut harness, "도움말");
        harness
            .get_all_by_role(Role::Button)
            .find(|node| node.accesskit_node().label().is_some_and(|l| l == item))
            .unwrap_or_else(|| panic!("no {item}"))
            .click();
        harness.step();
        assert_eq!(opened_urls(&harness), [url]);
        steps(&mut harness, 2);
    }

    // 모드 탭.
    for (tab, mode) in [
        ("가져오기", Mode::Import),
        ("내보내기", Mode::Export),
        ("편집", Mode::Edit),
    ] {
        harness.get_by_role_and_label(Role::Tab, tab).click();
        steps(&mut harness, 2);
        assert_eq!(harness.state().mode(), mode);
    }

    // ⌘Q(다른 운영체제는 Ctrl+Q)는 창을 닫는다. 닫을 때 진행 중인 작업을 정리한다.
    // 하네스는 입력 하나마다 한 프레임을 돌리므로, 누르는 입력 하나만 보내고 그 프레임을 본다.
    let quit = |pressed| egui::Event::Key {
        key: Key::Q,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers: Modifiers::COMMAND,
    };
    harness.event(quit(true));
    harness.step();
    assert!(viewport_commands(&harness).contains(&ViewportCommand::Close));
    harness.event(quit(false));
    harness.step();
}
