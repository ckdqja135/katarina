// Windows 릴리스 빌드에서 콘솔 창을 띄우지 않는다.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use eframe::egui;
use katarina_app::{KatarinaApp, Services};

fn main() -> eframe::Result {
    // 개발용 로그. 기본은 경고 이상만, `RUST_LOG=debug`로 더 볼 수 있다.
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Katarina")
            .with_inner_size([1280.0, 820.0])
            .with_min_inner_size([960.0, 620.0]),
        ..Default::default()
    };
    eframe::run_native(
        "Katarina",
        options,
        Box::new(|cc| Ok(Box::new(KatarinaApp::new(cc, Services::native())))),
    )
}
