//! 오디오 미터: 클릭하면 막대 모양이 바뀌고, 오른쪽 클릭 메뉴로 표시를 고른다. 고른 것은 설정 파일에 남아 다음
//! 실행에도 그대로다.

mod common;

use std::path::Path;

use eframe::egui::{Event, Modifiers, PointerButton, Pos2, Role};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use katarina_app::dock::Panel;
use katarina_app::{BarStyle, KatarinaApp, MeterPrefs, Services};

fn app(data: &Path) -> Harness<'static, KatarinaApp> {
    let services = Services {
        preferences: Some(data.join("preferences.json")),
        ..common::services()
    };
    let mut harness = common::harness(services);
    steps(&mut harness, 4);
    harness
}

fn steps(harness: &mut Harness<'static, KatarinaApp>, n: usize) {
    for _ in 0..n {
        harness.step();
    }
}

fn press(harness: &mut Harness<'static, KatarinaApp>, p: Pos2, button: PointerButton) {
    let button = |pressed| Event::PointerButton {
        pos: p,
        button,
        pressed,
        modifiers: Modifiers::NONE,
    };
    harness.hover_at(p);
    steps(harness, 1);
    harness.event(button(true));
    steps(harness, 1);
    harness.event(button(false));
    steps(harness, 3);
}

fn meters(harness: &Harness<'static, KatarinaApp>) -> Pos2 {
    harness
        .state()
        .panel_rect(Panel::AudioMeters)
        .expect("the meters are laid out")
        .center()
}

/// 미터를 오른쪽 클릭해 메뉴 항목 `name`을 고른다.
fn choose(harness: &mut Harness<'static, KatarinaApp>, name: &str) {
    let at = meters(harness);
    press(harness, at, PointerButton::Secondary);
    harness
        .get_all(egui_kittest::kittest::by().label(name))
        .find(|n| {
            matches!(
                n.accesskit_node().role(),
                Role::CheckBox | Role::RadioButton | Role::Button
            )
        })
        .unwrap_or_else(|| panic!("no menu item {name:?}"))
        .click();
    steps(harness, 3);
}

#[test]
fn the_meter_menu_changes_the_display_and_is_remembered() {
    let data = tempfile::tempdir().unwrap();
    let mut harness = app(data.path());
    assert_eq!(harness.state().meter_prefs(), MeterPrefs::default());
    common::check_names(&harness);

    // 클릭할 때마다 다음 막대 모양.
    for expected in [BarStyle::Led, BarStyle::Thin] {
        let at = meters(&harness);
        press(&mut harness, at, PointerButton::Primary);
        assert_eq!(harness.state().meter_prefs().style, expected);
    }
    // 메뉴에서도 고른다.
    choose(&mut harness, "둥근 막대");
    assert_eq!(harness.state().meter_prefs().style, BarStyle::Rounded);

    choose(&mut harness, "최고점 고정");
    // 고르면 메뉴가 닫힌다.
    assert!(harness.query_by_label("최고점 고정").is_none());
    choose(&mut harness, "96 dB 범위");
    choose(&mut harness, "색 그라디언트 표시");
    choose(&mut harness, "최저점 표시");
    let expected = MeterPrefs {
        style: BarStyle::Rounded,
        range_db: 96,
        gradient: false,
        static_peaks: true,
        valleys: true,
    };
    assert_eq!(harness.state().meter_prefs(), expected);
    // 표시 초기화는 설정을 바꾸지 않는다.
    choose(&mut harness, "표시 초기화");
    assert_eq!(harness.state().meter_prefs(), expected);
    drop(harness);

    // 다음 실행에도 그대로다.
    let harness = app(data.path());
    assert_eq!(harness.state().meter_prefs(), expected);
}
