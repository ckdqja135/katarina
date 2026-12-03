//! 플레이어를 닫으면 그것이 띄운 FFmpeg 프로세스가 남지 않는지 확인한다.
//!
//! 자식 프로세스 목록을 보는 테스트라, 다른 테스트의 FFmpeg와 섞이지 않도록
//! 이 파일에는 테스트를 하나만 둔다.

#![cfg(unix)]

use std::process::Command;
use std::sync::Arc;
use std::thread::sleep;
use std::time::{Duration, Instant};

use katarina_core::SeqFrame;
use katarina_media::{AudioBackend, Player, SimulatedAudio, probe};
use katarina_testkit::{self as kit, ClipSpec};

/// 이 테스트 프로세스가 직접 띄운 자식 프로세스의 PID.
fn children() -> Vec<String> {
    let output = Command::new("pgrep")
        .args(["-P", &std::process::id().to_string()])
        .output()
        .unwrap();
    String::from_utf8_lossy(&output.stdout)
        .split_whitespace()
        .map(str::to_string)
        .collect()
}

#[test]
fn dropping_the_player_kills_and_reaps_its_processes() {
    let dir = tempfile::tempdir().unwrap();
    let tools = kit::tools();
    let path = dir.path().join("clip.mp4");
    kit::make_clip(&tools, &path, &ClipSpec::standard());
    let plan = Arc::new(
        kit::project_keeping(probe(&tools, &path).unwrap(), &[(0, 120), (240, 360)])
            .render_plan()
            .unwrap(),
    );
    assert!(children().is_empty(), "no processes before the player starts");

    let captured = Default::default();
    let player = Player::new(
        tools,
        AudioBackend::Simulated(SimulatedAudio {
            sample_rate: 48_000,
            captured,
        }),
        || {},
    );
    player.set_plan(Some(plan), SeqFrame(0));
    player.play();
    // 재생 중에는 영상·오디오 디코더가 떠 있다(큐가 차서 파이프에서 멈춘 상태).
    let started = Instant::now();
    while !(player.poll().position.0 >= 10 && children().len() >= 2) {
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "playback did not start: {:?}",
            children()
        );
        sleep(Duration::from_millis(5));
    }
    // 재생 도중 탐색을 몰아서 해도 버려진 프로세스가 쌓이지 않는다.
    for at in [200, 30, 150, 90, 60] {
        player.seek(SeqFrame(at));
        sleep(Duration::from_millis(30));
    }
    sleep(Duration::from_millis(300));
    assert!(
        children().len() <= 2,
        "abandoned decoders are still running: {:?}",
        children()
    );

    let closing = Instant::now();
    drop(player);
    assert!(
        closing.elapsed() < Duration::from_secs(2),
        "closing took {:?}",
        closing.elapsed()
    );
    assert!(children().is_empty(), "processes left behind: {:?}", children());
}
