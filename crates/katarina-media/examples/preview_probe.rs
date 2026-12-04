//! 미리보기 엔진을 실제 파일로 돌려 보고 수치를 출력하는 개발용 도구.
//!
//! 스크러빙 지연, 재생 중 표시된 프레임 수, 재생 시계의 속도, 메모리 사용량을 잰다.
//!
//! ```text
//! cargo run --release -p katarina-media --example preview_probe -- <영상.mp4> [--no-audio] [--seconds N] [--cuts N]
//! ```
//!
//! `--no-audio`가 없으면 시스템 기본 출력 장치로 **실제 소리가 난다**.
//! `--cuts N`은 영상을 같은 길이로 N+1조각 내고 조각마다 뒤쪽 절반을 지운 시퀀스로 잰다.

use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;
use std::thread::sleep;
use std::time::{Duration, Instant};

use katarina_core::{ClipId, EditCommand, Project, SeqFrame};
use katarina_media::{AudioBackend, FfmpegTools, Player, probe};

fn main() {
    let mut args = std::env::args().skip(1);
    let mut path = None;
    let mut audio = AudioBackend::Device;
    let mut seconds = 5.0;
    let mut cuts = 0;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--no-audio" => audio = AudioBackend::Disabled,
            "--seconds" => {
                seconds = args
                    .next()
                    .and_then(|s| s.parse().ok())
                    .expect("--seconds needs a number")
            }
            "--cuts" => cuts = args.next().and_then(|s| s.parse().ok()).expect("--cuts needs a number"),
            _ => path = Some(PathBuf::from(arg)),
        }
    }
    let path = path.expect("usage: preview_probe <video.mp4> [--no-audio] [--seconds N]");

    let tools = FfmpegTools::locate().expect("ffmpeg and ffprobe are required");
    let info = probe(&tools, &path).expect("the file must be a supported video");
    let rate = info.frame_rate;
    println!(
        "source: {}x{} {:.3} fps, {} frames, audio: {}",
        info.video.as_ref().unwrap().width,
        info.video.as_ref().unwrap().height,
        rate.as_f64(),
        info.frame_count,
        info.audio
            .as_ref()
            .map_or("none".to_string(), |a| format!("{} Hz x{}", a.sample_rate, a.channels)),
    );
    let mut project = Project::new();
    project.load_media(info);
    if cuts > 0 {
        // 조각마다 가운데에서 나누고 뒤쪽 절반을 지운다.
        let piece = project.duration() / (cuts + 1);
        for at in (1..2 * (cuts + 1)).map(|i| i * piece / 2) {
            project.apply(EditCommand::AddEdit { at: SeqFrame(at) }).expect("split");
        }
        let doomed: Vec<ClipId> = project.sequence().unwrap().video_tracks()[0]
            .clips()
            .iter()
            .skip(1)
            .step_by(2)
            .map(|c| c.id)
            .collect();
        for clip in doomed {
            project
                .apply(EditCommand::RippleDelete { clips: vec![clip] })
                .expect("delete");
        }
        println!(
            "edited: {} clips, {} frames",
            project.sequence().unwrap().video_tracks()[0].clips().len(),
            project.duration()
        );
    }
    let plan = Arc::new(project.render_plan().unwrap());
    let total = plan.total_frames;

    let player = Player::new(tools, audio, || {});
    player.set_plan(Some(plan), SeqFrame(0));
    let wait_for = |target: i64| {
        let started = Instant::now();
        loop {
            let snapshot = player.poll();
            if snapshot.frame.as_ref().is_some_and(|f| f.seq_frame.0 == target) {
                return started.elapsed();
            }
            if let Some(error) = snapshot.error {
                panic!("decode error: {error}");
            }
            assert!(
                started.elapsed() < Duration::from_secs(30),
                "frame {target} never arrived"
            );
            sleep(Duration::from_millis(1));
        }
    };
    println!("first frame: {:.0} ms", wait_for(0).as_secs_f64() * 1000.0);
    let first = player.poll().frame.unwrap();
    println!(
        "preview size: {}x{} ({:.2} MB per frame)",
        first.width,
        first.height,
        first.rgba.len() as f64 / 1e6
    );
    println!("audio status: {:?}", player.poll().audio);
    drop(first);

    // 스크러빙: 흩어진 위치로 한 번씩 이동하며, 요청부터 그 프레임이 표시될 때까지를 잰다.
    let mut latencies: Vec<f64> = (1..=24)
        .map(|i| {
            let target = (i * 7919) % (total - 1);
            player.seek(SeqFrame(target));
            wait_for(target).as_secs_f64() * 1000.0
        })
        .collect();
    latencies.sort_by(f64::total_cmp);
    println!(
        "scrub latency over {} seeks: min {:.0} ms, median {:.0} ms, max {:.0} ms",
        latencies.len(),
        latencies[0],
        latencies[latencies.len() / 2],
        latencies[latencies.len() - 1]
    );

    // 몰아치는 스크러빙: 1초 동안 5ms마다 요청을 보낸 뒤, 마지막 위치가 표시될 때까지를 잰다.
    let mut shown = Vec::new();
    let mut last = 0;
    for i in 0..200 {
        last = (i * 104_729) % (total - 1);
        player.seek(SeqFrame(last));
        if let Some(seq) = player
            .poll()
            .frame
            .map(|f| f.seq_frame.0)
            .filter(|seq| shown.last() != Some(seq))
        {
            shown.push(seq);
        }
        sleep(Duration::from_millis(5));
    }
    let settle = wait_for(last);
    println!(
        "rapid scrub: 200 requests in 1 s -> {} frames shown while dragging, final frame {:.0} ms after the last request",
        shown.len(),
        settle.as_secs_f64() * 1000.0
    );

    // 재생: UI처럼 4ms마다 상태를 읽으며 표시된 프레임과 시계 속도, 메모리를 잰다.
    let start_frame = (total / 3).min(total - 1);
    player.seek(SeqFrame(start_frame));
    wait_for(start_frame);
    let idle_rss = rss_mb();
    player.play();
    while !player.poll().playing || player.poll().position.0 == start_frame {
        sleep(Duration::from_millis(1));
    }
    let (started, from) = (Instant::now(), player.poll().position.0);
    let (mut frames, mut previous, mut peak_rss, mut peak_children, mut next_sample) =
        (0, -1, 0.0f64, 0.0f64, Instant::now());
    while started.elapsed().as_secs_f64() < seconds && player.poll().playing {
        let snapshot = player.poll();
        if let Some(seq) = snapshot.frame.map(|f| f.seq_frame.0).filter(|seq| *seq != previous) {
            previous = seq;
            frames += 1;
        }
        if Instant::now() >= next_sample {
            peak_rss = peak_rss.max(rss_mb());
            peak_children = peak_children.max(children_rss_mb());
            next_sample = Instant::now() + Duration::from_millis(250);
        }
        sleep(Duration::from_millis(4));
    }
    let elapsed = started.elapsed().as_secs_f64();
    let advanced = player.poll().position.0 - from;
    player.pause();
    println!(
        "playback for {elapsed:.2} s: position advanced {advanced} frames ({:.3}x real time), {frames} distinct frames shown ({:.1}%)",
        advanced as f64 / rate.as_f64() / elapsed,
        100.0 * frames as f64 / advanced.max(1) as f64
    );
    println!(
        "memory: {idle_rss:.0} MB paused, {peak_rss:.0} MB peak while playing, plus {peak_children:.0} MB peak in ffmpeg processes"
    );
}

/// 이 프로세스의 상주 메모리(MB). 지원하지 않는 플랫폼에서는 0.
fn rss_mb() -> f64 {
    rss_of(&["-o", "rss=", "-p", &std::process::id().to_string()])
}

/// 이 프로세스가 띄운 자식 프로세스들의 상주 메모리 합(MB).
fn children_rss_mb() -> f64 {
    if !cfg!(unix) {
        return 0.0;
    }
    let Ok(output) = Command::new("pgrep")
        .args(["-P", &std::process::id().to_string()])
        .output()
    else {
        return 0.0;
    };
    String::from_utf8_lossy(&output.stdout)
        .split_whitespace()
        .map(|pid| rss_of(&["-o", "rss=", "-p", pid]))
        .sum()
}

fn rss_of(args: &[&str]) -> f64 {
    if !cfg!(unix) {
        return 0.0;
    }
    let Ok(output) = Command::new("ps").args(args).output() else {
        return 0.0;
    };
    String::from_utf8_lossy(&output.stdout)
        .trim()
        .parse::<f64>()
        .unwrap_or(0.0)
        / 1024.0
}
