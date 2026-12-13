//! 타임라인 썸네일과 파형 요약을 실제 파일로 확인한다.

use std::sync::atomic::AtomicBool;

use katarina_core::{AssetId, MediaAsset};
use katarina_media::overview::{self, PEAK_RATE, SAMPLES_PER_PEAK};
use katarina_media::probe;
use katarina_testkit::{self as kit, BURST_AMPLITUDE, BURST_EVERY, BURST_MS, ClipSpec};

fn asset(path: &std::path::Path) -> MediaAsset {
    let tools = kit::tools();
    MediaAsset {
        id: AssetId(1),
        info: probe(&tools, path).expect("probe"),
        name: None,
        channel_map: None,
        timecode: None,
        tape_name: None,
        color_space: None,
        subclip: None,
        offline: false,
        proxy: None,
    }
}

#[test]
fn thumbnails_show_the_asked_frame_at_the_source_aspect() {
    let dir = tempfile::tempdir().unwrap();
    let tools = kit::tools();
    let path = dir.path().join("원본.mp4");
    kit::make_clip(&tools, &path, &ClipSpec::standard());
    let movie = asset(&path);
    let never = AtomicBool::new(false);
    for frame in [0, 77, 359] {
        let thumb = overview::thumbnail(&tools, &movie, frame, 160, &never).unwrap();
        assert_eq!((thumb.width, thumb.height), (284, 160));
        assert_eq!(
            kit::frame_number(&thumb.rgba, thumb.width, thumb.height, 4),
            frame as u32
        );
    }

    // 사진은 늘 같은 그림이다.
    let photo = dir.path().join("사진.png");
    kit::make_still(&tools, &photo, 42, (400, 300), &[]);
    let still = asset(&photo);
    let thumb = overview::thumbnail(&tools, &still, 1000, 160, &never).unwrap();
    assert_eq!((thumb.width, thumb.height), (212, 160));
    assert_eq!(kit::frame_number(&thumb.rgba, thumb.width, thumb.height, 4), 42);

    // 취소하면 바로 돌아온다.
    let cancel = AtomicBool::new(true);
    assert!(overview::thumbnail(&tools, &movie, 10, 160, &cancel).is_err());
}

#[test]
fn peaks_follow_the_sound_of_the_first_channel() {
    let dir = tempfile::tempdir().unwrap();
    let tools = kit::tools();
    let path = dir.path().join("원본.mp4");
    let spec = ClipSpec {
        audio: Some(44_100),
        ..ClipSpec::standard()
    };
    kit::make_clip(&tools, &path, &spec);
    let movie = asset(&path);
    let peaks = overview::peaks(&tools, &movie, &AtomicBool::new(false)).unwrap();
    // 12초 = 48kHz로 576000샘플 = 2250칸.
    let per_second = f64::from(PEAK_RATE) / SAMPLES_PER_PEAK as f64;
    assert!((peaks.len() as f64 - 12.0 * per_second).abs() <= 2.0, "{}", peaks.len());
    let loudest = |from: f64, to: f64| {
        let (a, b) = ((from * per_second) as usize, (to * per_second) as usize);
        peaks[a..b]
            .iter()
            .fold(0f32, |m, (lo, hi)| m.max(lo.abs()).max(hi.abs()))
    };
    // 신호음은 0.5초(15프레임)마다 60ms 동안 울린다.
    let every = BURST_EVERY as f64 / 30.0;
    let burst = f64::from(BURST_MS) / 1000.0;
    for k in 0..24 {
        let start = k as f64 * every;
        let heard = loudest(start + 0.01, start + burst - 0.01);
        assert!((heard - BURST_AMPLITUDE).abs() < 0.05, "burst {k}: {heard}");
        let quiet = loudest(start + burst + 0.02, start + every - 0.02);
        assert!(quiet < 0.01, "between bursts {k}: {quiet}");
    }

    // 소리가 없는 영상은 빈 목록이다.
    let mute = dir.path().join("무음.mp4");
    kit::make_clip(
        &tools,
        &mute,
        &ClipSpec {
            audio: None,
            ..ClipSpec::standard()
        },
    );
    assert!(
        overview::peaks(&tools, &asset(&mute), &AtomicBool::new(false))
            .unwrap()
            .is_empty()
    );
}

/// 프리셋 미리보기: 움직이는 기본 예시 영상(5초)에 프리셋을 적용한 장면을 그린다. 페이드 인은 처음에 검고 끝에
/// 그림이 보이며, 흐림 인은 처음에 흐리고 끝에 또렷하다. 클립을 넘는 자리는 검은 장이다.
#[test]
fn preset_previews_draw_the_effect_on_the_sample_movie() {
    let dir = tempfile::tempdir().unwrap();
    let tools = kit::tools();
    let path = dir.path().join("sample.mp4");
    overview::sample_movie(&tools, &path).unwrap();
    let info = probe(&tools, &path).unwrap();
    assert_eq!(info.video.as_ref().map(|v| (v.width, v.height)), Some((480, 270)));
    assert_eq!(info.frame_count, 150);
    let mut project = katarina_core::Project::new();
    project.load_media(info);
    let clip = project.sequence().unwrap().video_tracks()[0].clips()[0].id;
    let never = AtomicBool::new(false);
    // 프리셋 없이 본 장면: 풍경이 옆으로 움직인다.
    let plain = project.render_plan().unwrap();
    let plain_frame = |at: i64| {
        overview::plan_frame(&tools, &plain, katarina_core::SeqFrame(at), (160, 90), &never)
            .unwrap()
            .rgba
    };
    assert_ne!(plain_frame(0), plain_frame(120));
    let fade = katarina_core::effect_preset::builtin_presets()
        .into_iter()
        .find(|p| p.name == "페이드 인")
        .unwrap();
    let preview = project.preset_preview(clip, &fade).unwrap();
    let brightness = |at: i64| {
        let frame =
            overview::plan_frame(&tools, &preview.plan, katarina_core::SeqFrame(at), (160, 90), &never).unwrap();
        assert_eq!((frame.width, frame.height), (160, 90));
        let sum: u64 = frame
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .map(|p| u64::from(p[0]) + u64::from(p[1]) + u64::from(p[2]))
            .sum();
        sum / (160 * 90)
    };
    let (start, end) = preview.span;
    let (dark, half, bright) = (
        brightness(start.0),
        brightness((start.0 + end.0) / 2),
        brightness(end.0),
    );
    assert!(
        dark < 10 && dark < half && half < bright && bright > 150,
        "{dark} {half} {bright}"
    );
    assert_eq!(brightness(preview.plan.total_frames + 5), 0);

    // 흐림 인: 프리셋 없이 본 같은 장과의 차이가 점점 줄어든다.
    let blur = katarina_core::effect_preset::builtin_presets()
        .into_iter()
        .find(|p| p.name == "흐림 인")
        .unwrap();
    let preview = project.preset_preview(clip, &blur).unwrap();
    let frame = |at: i64| {
        overview::plan_frame(&tools, &preview.plan, katarina_core::SeqFrame(at), (160, 90), &never)
            .unwrap()
            .rgba
    };
    let (start, end) = preview.span;
    let off = |at: i64| -> u64 {
        frame(at)
            .iter()
            .zip(&plain_frame(at))
            .map(|(a, b)| u64::from(a.abs_diff(*b)))
            .sum()
    };
    let (soft, half, sharp) = (off(start.0), off((start.0 + end.0) / 2), off(end.0));
    assert!(soft > half && half > sharp, "{soft} {half} {sharp}");
}
