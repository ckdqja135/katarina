//! 끝나지 않는 영상 확인을 취소하고 곧바로 다시 가져올 수 있는지 확인한다.
//!
//! `KATARINA_FFMPEG_DIR`로 가짜 ffprobe를 끼워 넣는다. 환경 변수는 프로세스
//! 전체에 적용되므로 이 파일에는 테스트를 하나만 둔다.

#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::thread::sleep;
use std::time::{Duration, Instant};

use eframe::egui;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use katarina_app::{KatarinaApp, Services};
use katarina_export::ExportSettings;
use katarina_media::AudioBackend;
use katarina_testkit::{self as kit, ClipSpec};

const TIMEOUT: Duration = Duration::from_secs(30);

fn until(harness: &mut Harness<'static, KatarinaApp>, what: &str, done: impl Fn(&KatarinaApp) -> bool) {
    let started = Instant::now();
    loop {
        harness.step();
        if done(harness.state()) {
            return;
        }
        assert!(started.elapsed() < TIMEOUT, "timed out waiting for {what}");
        sleep(Duration::from_millis(4));
    }
}

fn is_running(pid: &str) -> bool {
    Command::new("kill")
        .args(["-0", pid])
        .output()
        .unwrap()
        .status
        .success()
}

#[test]
fn a_stuck_import_can_be_cancelled_and_retried() {
    let dir = tempfile::tempdir().unwrap();
    let real = kit::tools();
    let clip = dir.path().join("영상.mp4");
    kit::make_clip(&real, &clip, &ClipSpec::standard());

    // 가짜 ffprobe: `fast` 파일이 없으면 PID만 남기고 멈춰 있고, 있으면 진짜 ffprobe를 실행한다.
    let tools_dir = dir.path().join("tools");
    std::fs::create_dir(&tools_dir).unwrap();
    std::os::unix::fs::symlink(&real.ffmpeg, tools_dir.join("ffmpeg")).unwrap();
    let (fast, pid_file) = (dir.path().join("fast"), dir.path().join("pid"));
    let script = format!(
        "#!/bin/sh\nif [ -e '{}' ]; then exec '{}' \"$@\"; fi\necho $$ > '{}'\nexec sleep 30\n",
        fast.display(),
        real.ffprobe.display(),
        pid_file.display()
    );
    std::fs::write(tools_dir.join("ffprobe"), script).unwrap();
    std::fs::set_permissions(tools_dir.join("ffprobe"), std::fs::Permissions::from_mode(0o755)).unwrap();
    // 이 테스트 프로세스에는 다른 테스트가 없고, 아직 다른 스레드를 만들기 전이다.
    unsafe { std::env::set_var("KATARINA_FFMPEG_DIR", &tools_dir) };

    let services = Services {
        pick_import: Box::new({
            let clip = clip.clone();
            move || Some(clip.clone())
        }),
        pick_export: Box::new(|_: &Path, _: &str| None),
        audio: AudioBackend::Disabled,
        export: ExportSettings::default(),
        check_update: |_| None,
    };
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1280.0, 820.0))
        .with_context_setup(|ctx| ctx.add_font_provider(Arc::new(egui_system_font_provider::SystemFontProvider::new())))
        .wgpu()
        .build_eframe(|cc| KatarinaApp::new(cc, services));
    for _ in 0..3 {
        harness.step();
    }

    // 가져오기를 누르면 확인이 시작되고, 끝나지 않는다.
    harness.get_by_label("가져오기").click();
    until(&mut harness, "the probe to start", |app| {
        app.is_importing() && pid_file.exists()
    });
    let pid = std::fs::read_to_string(&pid_file).unwrap().trim().to_string();
    assert!(is_running(&pid));
    sleep(Duration::from_millis(300));
    harness.step();
    assert!(harness.state().is_importing(), "still waiting");
    assert!(harness.state().project().sequence().is_none());

    // 취소하면 바로 풀리고, 멈춰 있던 ffprobe는 종료된다.
    harness.get_by_label("가져오기 취소").click();
    until(&mut harness, "the cancel to take effect", |app| !app.is_importing());
    let started = Instant::now();
    while is_running(&pid) {
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "the stuck ffprobe (pid {pid}) is still running"
        );
        sleep(Duration::from_millis(10));
    }
    for _ in 0..5 {
        harness.step();
    }
    assert!(
        harness.state().message().is_none(),
        "cancelling is not reported as an error"
    );
    assert!(harness.state().project().sequence().is_none());

    // 곧바로 다시 가져올 수 있다.
    std::fs::write(&fast, b"").unwrap();
    harness.get_by_label("가져오기").click();
    until(&mut harness, "the second import", |app| app.project().duration() == 360);
    assert!(!harness.state().is_importing());
}
