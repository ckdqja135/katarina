//! 새 버전 알림. 네트워크 대신 확인 결과를 정해 두고, 실제 앱 화면에서 알림과 받기 링크를 본다.
//!
//! `KATARINA_UI_SCREENSHOTS` 환경 변수가 있으면 알림이 뜬 화면을
//! `target/tmp/ui-screenshots/update-notice.png`로 저장한다.

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui::{self, OutputCommand};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use katarina_app::{CheckUpdate, KatarinaApp, Services};
use katarina_export::ExportSettings;
use katarina_media::AudioBackend;

fn app(check_update: CheckUpdate) -> Harness<'static, KatarinaApp> {
    let services = Services {
        pick_import: Box::new(|| None),
        pick_export: Box::new(|_: &Path, _: &str| None),
        audio: AudioBackend::Disabled,
        export: ExportSettings::default(),
        check_update,
    };
    Harness::builder()
        .with_size(egui::vec2(1280.0, 820.0))
        .with_context_setup(|ctx| ctx.add_font_provider(Arc::new(egui_system_font_provider::SystemFontProvider::new())))
        .wgpu()
        .build_eframe(|cc| KatarinaApp::new(cc, services))
}

#[test]
fn a_newer_release_shows_a_download_link() {
    let mut harness = app(|_| Some("v9.0.0".to_string()));
    let started = Instant::now();
    while harness.query_by_label("새 버전(v9.0.0)이 나왔습니다.").is_none() {
        assert!(started.elapsed() < Duration::from_secs(10), "no update notice");
        harness.step();
    }
    if std::env::var_os("KATARINA_UI_SCREENSHOTS").is_some() {
        let shots = Path::new(env!("CARGO_TARGET_TMPDIR")).join("ui-screenshots");
        std::fs::create_dir_all(&shots).unwrap();
        harness
            .render()
            .expect("render")
            .save(shots.join("update-notice.png"))
            .unwrap();
    }

    harness.get_by_label("받기").click();
    harness.step();
    let opened: Vec<&str> = harness
        .output()
        .platform_output
        .commands
        .iter()
        .filter_map(|command| match command {
            OutputCommand::OpenUrl(open) => Some(open.url.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(opened, ["https://github.com/ckdqja135/katarina/releases/latest"]);
}

#[test]
fn no_notice_without_a_newer_release() {
    let mut harness = app(|_| None);
    for _ in 0..10 {
        harness.step();
    }
    assert!(harness.query_by_label("받기").is_none());
}
