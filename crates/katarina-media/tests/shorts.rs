//! 쇼츠 후보 찾기를 실제 파일로 확인한다: 조용히 멈춘 앞뒤 사이의 바쁘고 시끄러운 30초가 첫 후보가 된다.

use std::path::Path;
use std::process::Command;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use katarina_media::probe;
use katarina_media::shorts::{self, PickOptions, Reason, SignalError};
use katarina_testkit as kit;

/// 0~40초: 회색 화면에 작은 소리. 40~70초: 3초마다 바뀌는 움직이는 그림에 큰 소리. 70~90초: 다시 회색에 작은 소리.
fn make_movie(path: &Path) {
    let tools = kit::tools();
    let busy: String = (0..10)
        .map(|i| {
            let source = [
                "testsrc2=s=320x180:r=30",
                "mandelbrot=s=320x180:r=30",
                "life=s=320x180:r=30:mold=10:seed=1",
            ][i % 3];
            format!("{source},trim=duration=3,setpts=PTS-STARTPTS,format=yuv420p[b{i}];")
        })
        .collect();
    let joined: String = (0..10).map(|i| format!("[b{i}]")).collect();
    let graph = format!(
        "color=c=gray:s=320x180:r=30:d=40,format=yuv420p[a];{busy}\
         color=c=gray:s=320x180:r=30:d=20,format=yuv420p[c];\
         [a]{joined}[c]concat=n=12:v=1:a=0[v];\
         sine=f=220:d=40,volume=0.02[qa];sine=f=880:d=30[la];sine=f=220:d=20,volume=0.02[qc];\
         [qa][la][qc]concat=n=3:v=0:a=1[s]"
    );
    kit::run(
        Command::new(&tools.ffmpeg)
            .args(["-hide_banner", "-loglevel", "error", "-filter_complex", &graph])
            .args(["-map", "[v]", "-map", "[s]", "-c:v", "libx264", "-preset", "ultrafast"])
            .args(["-c:a", "aac", "-y"])
            .arg(path),
    );
}

#[test]
fn the_busy_loud_part_of_a_real_movie_is_the_first_candidate() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("긴 영상.mp4");
    make_movie(&path);
    let tools = kit::tools();
    let info = probe(&tools, &path).expect("probe");

    let seen = Mutex::new(Vec::new());
    let signals = shorts::signals(&tools, &info, &AtomicBool::new(false), &|p| {
        seen.lock().unwrap().push(p)
    })
    .expect("signals");
    assert!((signals.duration - 90.0).abs() < 0.5, "{}", signals.duration);
    assert!(
        signals.video.len() >= 175,
        "two pictures a second: {}",
        signals.video.len()
    );
    assert!(signals.audio.as_ref().is_some_and(|a| a.len() >= 175));
    let seen = seen.into_inner().unwrap();
    assert!(seen.windows(2).all(|w| w[0] <= w[1]), "progress only grows");
    assert_eq!(seen.last(), Some(&1.0));

    // 바쁜 곳은 3초마다 장면이 바뀐다(회색과의 경계 둘을 더해 11번). 앞뒤의 회색은 멈춰 있다.
    let cuts: Vec<f64> = signals.video.iter().filter(|s| s.change >= 0.3).map(|s| s.t).collect();
    assert!(
        cuts.len() >= 11 && cuts.iter().all(|t| (39.5..=70.5).contains(t)),
        "{cuts:?}"
    );

    let picked = shorts::pick(&signals, &PickOptions::default());
    let first = &picked[0];
    // 바쁜 30초를 거의 다 담는다(기본 길이 30초에 가깝게).
    assert!(
        first.start >= 38.0 && first.end <= 72.0 && first.len() >= 25.0,
        "{first:?}"
    );
    assert!(
        first
            .reasons
            .iter()
            .any(|r| matches!(r, Reason::Cuts(n) if (5..=11).contains(n))),
        "{first:?}"
    );
    assert!(
        first.reasons.iter().any(|r| matches!(r, Reason::LoudnessJump(_))),
        "{first:?}"
    );
    // 멈춘 회색 화면만 있는 곳은 후보가 아니다.
    for c in &picked {
        assert!(c.end > 40.0 && c.start < 70.0, "{c:?}");
    }
}

#[test]
fn finding_signals_can_be_cancelled_and_needs_a_picture() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("긴 영상.mp4");
    make_movie(&path);
    let tools = kit::tools();
    let info = probe(&tools, &path).expect("probe");

    let cancel = AtomicBool::new(false);
    let result = shorts::signals(&tools, &info, &cancel, &|p| {
        if p > 0.2 {
            cancel.store(true, Ordering::Relaxed);
        }
    });
    assert_eq!(result, Err(SignalError::Cancelled));

    let mut sound_only = info.clone();
    sound_only.video = None;
    assert_eq!(
        shorts::signals(&tools, &sound_only, &AtomicBool::new(false), &|_| {}),
        Err(SignalError::NoVideo)
    );
}

#[test]
fn a_small_jpeg_is_taken_at_a_time() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("넓은 영상.mp4");
    let tools = kit::tools();
    kit::run(
        Command::new(&tools.ffmpeg)
            .args(["-hide_banner", "-loglevel", "error", "-f", "lavfi"])
            .args(["-i", "testsrc2=s=1280x720:r=30:d=4"])
            .args(["-c:v", "libx264", "-preset", "ultrafast", "-y"])
            .arg(&path),
    );
    let info = probe(&tools, &path).expect("probe");
    let cancel = AtomicBool::new(false);
    let size = |jpeg: &[u8]| {
        assert!(jpeg.starts_with(&[0xFF, 0xD8]), "a JPEG");
        let shot = dir.path().join("shot.jpg");
        std::fs::write(&shot, jpeg).unwrap();
        let video = probe(&tools, &shot)
            .expect("probe the picture")
            .video
            .expect("a picture");
        (video.width, video.height)
    };

    // 긴 변이 512가 되게 줄인다. 작은 원본은 키우지 않는다.
    let jpeg = shorts::still_jpeg(&tools, &info, 2.5, 512, &cancel).expect("a picture");
    assert_eq!(size(&jpeg), (512, 288));
    let jpeg = shorts::still_jpeg(&tools, &info, 1.0, 4096, &cancel).expect("a picture");
    assert_eq!(size(&jpeg), (1280, 720));

    // 원본 끝을 지난 시각에는 그림이 없다. 영상이 없는 항목도 그렇다.
    assert!(matches!(
        shorts::still_jpeg(&tools, &info, 30.0, 512, &cancel),
        Err(SignalError::Failed(_))
    ));
    let mut sound_only = info.clone();
    sound_only.video = None;
    assert_eq!(
        shorts::still_jpeg(&tools, &sound_only, 1.0, 512, &cancel),
        Err(SignalError::NoVideo)
    );
}
