//! 실제 FFmpeg로 클립 ▸ 리믹스의 재생을 표본 단위로 잰다: 조각은 원본 그대로, 이음매는 등전력 크로스페이드,
//! 어디서 재생을 시작해도 같은 소리(FilmCraft `crates/render/src/remix.rs`의 `render`와 같은 식).

use std::process::Command;
use std::sync::atomic::AtomicBool;

use katarina_core::{ClipId, EditCommand, Project, RenderPlan, SeqFrame, TICKS_PER_SECOND, Tick};
use katarina_media::decode::audio_command;
use katarina_media::remix::{Params, analyze_source, remix_to, test_music};
use katarina_media::{FfmpegTools, probe};
use katarina_testkit as kit;

const SR: u32 = 48_000;

/// 계획의 소리를 `from`부터 끝까지 48kHz(왼쪽).
fn left(tools: &FfmpegTools, plan: &RenderPlan, from: SeqFrame) -> Vec<f32> {
    let raw = kit::f32_samples(&kit::run(&mut audio_command(tools, plan, from, SR).unwrap()));
    raw.as_chunks::<2>().0.iter().map(|p| p[0]).collect()
}

fn audio_clip(project: &Project) -> ClipId {
    project.sequence().unwrap().audio_tracks()[0].clips()[0].id
}

#[test]
fn remixed_clips_play_their_pieces_with_equal_power_crossfades_from_any_start() {
    let tools = kit::tools();
    let dir = tempfile::tempdir().unwrap();
    // 120 BPM 32초 음악. 앞의 10ms 무음이 이음매를 프레임 경계 가까이로 옮겨, 그 자리에서 시작하는 재생이
    // 크로스페이드 가운데서 시작한다.
    let (music, _) = test_music(SR, 120.0, 16, 7);
    let mut source = vec![0f32; 480];
    source.extend(&music[0]);
    let raw = dir.path().join("music.f32");
    let bytes: Vec<u8> = source
        .iter()
        .flat_map(|v| [v.to_le_bytes(), v.to_le_bytes()])
        .flatten()
        .collect();
    std::fs::write(&raw, bytes).unwrap();
    let wav = dir.path().join("music.wav");
    kit::run(
        Command::new(&tools.ffmpeg)
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-y",
                "-f",
                "f32le",
                "-ar",
                "48000",
                "-ac",
                "2",
                "-i",
            ])
            .arg(&raw)
            .args(["-c:a", "pcm_f32le"])
            .arg(&wav),
    );
    let mut project = Project::new();
    project.load_media(probe(&tools, &wav).unwrap());
    let rate = project.sequence().unwrap().frame_rate();
    let id = audio_clip(&project);
    let clip = project.sequence().unwrap().clip(id).unwrap().1.clone();
    let asset = project.asset(clip.asset).unwrap().clone();
    let span = rate.frame_to_tick(clip.frames);
    let analysis = analyze_source(&tools, &asset, (clip.source_in, span), rate, &AtomicBool::new(false)).unwrap();
    assert!((analysis.bpm - 120.0).abs() < 1.0, "{}", analysis.bpm);
    let target = Tick(20 * TICKS_PER_SECOND as i64);
    let remix = remix_to(&analysis, target, Params::default(), clip.source_in, clip.frames).unwrap();
    assert!(remix.pieces.len() >= 3, "{remix:?}");
    project
        .apply(EditCommand::Remix {
            clip: id,
            remix: Some(remix.clone()),
        })
        .unwrap();
    let remixed = project.sequence().unwrap().clip(id).unwrap().1.clone();
    assert_eq!(remixed.frames, remix.frames(rate));
    assert!(
        (remixed.frames as f64 / rate.as_f64() - 20.0).abs() < 0.6,
        "{}",
        remixed.frames
    );

    let plan = project.render_plan().unwrap();
    let whole = left(&tools, &plan, SeqFrame(0));
    let (pieces, x) = remix.samples(SR);
    assert_eq!(x, 960);
    let (h0, h1) = (x / 2, x - x / 2);
    let at = |src: i64| source.get(src as usize).copied().unwrap_or(0.0);
    let mut d = 0i64;
    let mut joints = Vec::new();
    for (i, &(src, len)) in pieces.iter().enumerate() {
        // 조각 안(크로스페이드 밖)은 원본 그대로.
        let (lo, hi) = (
            if i > 0 { h1 } else { 0 },
            len - if i + 1 < pieces.len() { h0 } else { 0 },
        );
        for k in (lo..hi.min(whole.len() as i64 - d)).step_by(37) {
            let (got, want) = (whole[(d + k) as usize], at(src + k));
            assert!((got - want).abs() < 1e-4, "piece {i} at {k}: {got} vs {want}");
        }
        if i > 0 {
            joints.push(d);
            // 이음매: 나가는 조각 × cos + 들어오는 조각 × sin.
            let (prev_src, prev_len) = pieces[i - 1];
            for k in -h0..h1 {
                let u = (k + h0) as f64 / x as f64 * std::f64::consts::FRAC_PI_2;
                let want = at(prev_src + prev_len + k) * u.cos() as f32 + at(src + k) * u.sin() as f32;
                let got = whole[(d + k) as usize];
                assert!((got - want).abs() < 0.01, "joint {i} at {k}: {got} vs {want}");
            }
        }
        d += len;
    }
    // 끝 뒤(마지막 프레임의 나머지)는 무음.
    assert!(whole[d as usize..].iter().all(|v| v.abs() < 1e-6));

    // 이음매 둘레의 프레임에서 시작해도 같은 소리다(구간이 크로스페이드 가운데서 시작하는 경우 포함).
    let one = rate.sample_at_frame(1, SR);
    let mut mid_fade = false;
    for &joint in &joints {
        for f in joint / one - 1..=joint / one + 1 {
            let start = rate.sample_at_frame(f, SR);
            mid_fade |= (joint - h0..joint + h1).contains(&start);
            let tail = left(&tools, &plan, SeqFrame(f));
            let worst = tail
                .iter()
                .zip(&whole[start as usize..])
                .map(|(a, b)| (a - b).abs())
                .fold(0f32, f32::max);
            assert!(worst < 1e-4, "from frame {f}: {worst}");
        }
    }
    assert!(mid_fade, "no start inside a crossfade: joints {joints:?}");

    // 되돌리면 원래 길이로 원본을 그대로 읽는다.
    project.apply(EditCommand::Remix { clip: id, remix: None }).unwrap();
    let back = project.sequence().unwrap().clip(id).unwrap().1.clone();
    assert_eq!(
        (back.frames, back.source_in, back.remix.is_none()),
        (clip.frames, clip.source_in, true)
    );
    let plain = left(&tools, &project.render_plan().unwrap(), SeqFrame(0));
    for k in (0..plain.len().min(source.len())).step_by(101) {
        assert!((plain[k] - source[k]).abs() < 1e-4);
    }
}
