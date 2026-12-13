// Windows 릴리스 빌드에서 콘솔 창을 띄우지 않는다.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use eframe::egui;
use katarina_app::{KatarinaApp, Services};

fn main() -> eframe::Result {
    // 개발용 로그. 기본은 경고 이상만, `RUST_LOG=debug`로 더 볼 수 있다.
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();
    // 지난 업데이트가 남긴 파일(Windows에서 실행 중이라 비켜 놓은 옛 exe)을 지운다.
    katarina_app::remove_update_leftovers();

    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Katarina")
        .with_inner_size([1440.0, 900.0])
        .with_min_inner_size([960.0, 620.0]);
    if cfg!(target_os = "macos") {
        // 상단 바가 제목 표시줄 자리까지 올라간다(창 단추는 그대로 남는다).
        viewport = viewport
            .with_fullsize_content_view(true)
            .with_titlebar_shown(false)
            .with_title_shown(false);
    }
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    eframe::run_native(
        "Katarina",
        options,
        Box::new(|cc| Ok(Box::new(KatarinaApp::new(cc, Services::native())))),
    )
}
