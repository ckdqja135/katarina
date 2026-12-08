//! 화면 테스트가 함께 쓰는 하네스.

use std::path::Path;
use std::sync::Arc;

use eframe::egui;
use egui_kittest::Harness;
use katarina_app::{KatarinaApp, Services};
use katarina_export::ExportSettings;
use katarina_media::AudioBackend;

/// 대화상자는 모두 취소하고, 소리는 내지 않고, 업데이트는 확인하지 않는 기본값.
/// 테스트마다 필요한 것만 바꿔 쓴다.
pub fn services() -> Services {
    Services {
        pick_import: Box::new(|| None),
        pick_export_folder: Box::new(|_: &Path| None),
        pick_open_project: Box::new(|| None),
        pick_save_project: Box::new(|_: &str| None),
        pick_lut: Box::new(|| None),
        pick_template: Box::new(|| None),
        pick_preset_import: Box::new(|| None),
        pick_preset_export: Box::new(|_: &str| None),
        pick_save_file: Box::new(|_: &str, _: &str, _: &str| None),
        templates: None,
        audio: AudioBackend::Disabled,
        export: ExportSettings::default(),
        // 내보내는 테스트는 임시 폴더를 준다. 없으면 현재 폴더에 쓴다.
        export_folder: None,
        check_update: |_| None,
        native_menu: false,
        preferences: None,
        open_path: Box::new(|_: &Path| {}),
    }
}

/// 실제 앱을 화면 없이 띄운다(1280×820).
///
/// 하네스의 접근성 검사는 끄고 [`check_names`]로 대신한다. egui_dock의 패널 경계선
/// (Splitter)은 이름을 붙일 방법이 없어서 그것만 빼고 검사한다.
pub fn harness(services: Services) -> Harness<'static, KatarinaApp> {
    Harness::builder()
        .with_size(egui::vec2(1280.0, 820.0))
        // 실제 앱에서는 eframe이 시스템 글꼴(한글)을 붙여 준다. 하네스에서는 직접 붙인다.
        .with_context_setup(|ctx| ctx.add_font_provider(Arc::new(egui_system_font_provider::SystemFontProvider::new())))
        .with_accessibility_check(false)
        .wgpu()
        .build_eframe(|cc| KatarinaApp::new(cc, services))
}

/// 누를 수 있는 위젯에 모두 이름이 있는지 확인한다(패널 경계선 제외).
#[track_caller]
pub fn check_names(harness: &Harness<'static, KatarinaApp>) {
    let unnamed: Vec<String> = harness
        .unnamed_widgets()
        .into_iter()
        .filter(|widget| !widget.starts_with("Splitter "))
        .collect();
    assert!(unnamed.is_empty(), "widgets without a name:\n{}", unnamed.join("\n"));
}

#[allow(dead_code)] // 이 파일을 쓰는 테스트마다 다 쓰지는 않는다.
/// 목록 항목을 두 번 누른다. 항목이 패널보다 넓을 수 있으므로 왼쪽 끝 가까이를 누른다.
pub fn double_click_item(harness: &mut Harness<'static, KatarinaApp>, name: &str) {
    use egui_kittest::kittest::Queryable;
    let rect = harness.get_by_role_and_label(egui::Role::ListItem, name).rect();
    double_click(harness, egui::pos2(rect.left() + 40.0, rect.center().y));
}

#[allow(dead_code)]
/// 한 점을 두 번 누른다. 하네스는 사건 하나마다 0.25초씩 시간을 보내므로, 누르고 떼기를 한
/// 프레임에 넣어 두 번의 누름이 두 번 누름 간격(0.3초) 안에 들어가게 한다.
pub fn double_click(harness: &mut Harness<'static, KatarinaApp>, p: egui::Pos2) {
    let button = |pressed| egui::Event::PointerButton {
        pos: p,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    harness.input_mut().events.push(egui::Event::PointerMoved(p));
    harness.step();
    for _ in 0..2 {
        harness.input_mut().events.extend([button(true), button(false)]);
        harness.step();
    }
    harness.step();
    harness.step();
}
