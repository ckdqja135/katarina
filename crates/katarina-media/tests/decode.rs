//! 실제 FFmpeg로 파일 검사와 디코딩을 검증한다.
//!
//! 합성 영상의 각 프레임에는 번호가, 오디오에는 위치마다 다른 신호음이
//! 들어 있어서 "어느 소스 프레임·샘플이 나왔는가"를 직접 확인할 수 있다.

use std::path::{Path, PathBuf};
use std::process::Command;

use katarina_core::{MediaInfo, MediaNotice, RenderPlan, Segment, SeqFrame, SrcFrame};
use katarina_media::decode::{audio_command, preview_size, video_command};
use katarina_media::{FfmpegTools, ProbeError, ToolError, Unsupported, probe};
use katarina_testkit::{self as kit, ClipSpec};

struct Fixture {
    dir: tempfile::TempDir,
    tools: FfmpegTools,
}

impl Fixture {
    fn new() -> Self {
        Self {
            dir: tempfile::tempdir().unwrap(),
            tools: kit::tools(),
        }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    fn clip(&self, name: &str, spec: &ClipSpec) -> MediaInfo {
        let path = self.path(name);
        kit::make_clip(&self.tools, &path, spec);
        probe(&self.tools, &path).expect("generated clip is supported")
    }

    /// 기존 파일을 FFmpeg로 가공해 새 파일을 만든다.
    fn derive(&self, name: &str, args: &[&str]) -> PathBuf {
        let out = self.path(name);
        kit::run(
            Command::new(&self.tools.ffmpeg)
                .args(["-hide_banner", "-loglevel", "error", "-y"])
                .args(args)
                .arg(&out),
        );
        out
    }

    /// 계획의 세그먼트 묶음을 미리보기 크기로 디코딩해 프레임 번호를 읽는다.
    fn frame_numbers(&self, plan: &RenderPlan, group: &[Segment]) -> Vec<u32> {
        let (w, h) = preview_size(plan.output.width, plan.output.height, (1280, 720));
        let raw = kit::run(&mut video_command(&self.tools, plan, group, (w, h)).unwrap());
        raw.chunks_exact((w * h * 4) as usize)
            .map(|f| kit::frame_number(f, w, h, 4))
            .collect()
    }

    /// 계획의 세그먼트 묶음의 오디오를 소스 샘플레이트로 디코딩한다(스테레오 인터리브).
    fn audio(&self, plan: &RenderPlan, group: &[Segment], sample_rate: u32) -> Vec<f32> {
        kit::f32_samples(&kit::run(
            &mut audio_command(&self.tools, plan, group, sample_rate).unwrap(),
        ))
    }

    /// 파일의 오디오를 처음부터 끝까지 그대로 디코딩한 기준 파형(스테레오 인터리브).
    fn reference_audio(&self, path: &Path) -> Vec<f32> {
        kit::f32_samples(&kit::run(
            Command::new(&self.tools.ffmpeg)
                .args(["-hide_banner", "-loglevel", "error", "-i"])
                .arg(path)
                .args(["-map", "0:a:0", "-f", "f32le", "pipe:1"]),
        ))
    }
}

fn plan_keeping(info: &MediaInfo, keep: &[(i64, i64)]) -> RenderPlan {
    kit::project_keeping(info.clone(), keep).render_plan().unwrap()
}

fn path_str(path: &Path) -> &str {
    path.to_str().unwrap()
}

#[test]
fn probe_reads_generated_files() {
    let fx = Fixture::new();

    // 한글과 공백이 들어간 경로.
    let info = fx.clip("테스트 영상 (원본) 01.mp4", &ClipSpec::standard());
    assert!(info.path.is_absolute());
    assert!(info.path.ends_with("테스트 영상 (원본) 01.mp4"));
    assert_eq!((info.frame_rate.num(), info.frame_rate.den()), (30, 1));
    assert_eq!(info.frame_count, 360);
    assert_eq!(
        (info.video.codec.as_str(), info.video.width, info.video.height),
        ("h264", 320, 180)
    );
    assert_eq!(info.video.pix_fmt, "yuv420p");
    let audio = info.audio.as_ref().unwrap();
    assert_eq!(
        (audio.codec.as_str(), audio.sample_rate, audio.channels),
        ("aac", 48_000, 2)
    );
    assert!(info.notices.is_empty());

    let ntsc = fx.clip("ntsc.mp4", &ClipSpec::ntsc());
    assert_eq!((ntsc.frame_rate.num(), ntsc.frame_rate.den()), (30_000, 1001));
    assert_eq!(ntsc.frame_count, 360);

    let silent = fx.clip(
        "오디오 없음.mp4",
        &ClipSpec {
            frames: 90,
            ..ClipSpec::standard()
        }
        .without_audio(),
    );
    assert!(silent.audio.is_none());
    assert_eq!(silent.frame_count, 90);
}

#[test]
fn probe_reports_missing_and_unreadable_inputs() {
    let fx = Fixture::new();

    let missing = fx.path("없는 파일.mp4");
    assert_eq!(probe(&fx.tools, &missing), Err(ProbeError::NotFound(missing.clone())));
    assert_eq!(
        probe(&fx.tools, fx.dir.path()),
        Err(ProbeError::NotAFile(fx.dir.path().to_path_buf()))
    );

    let junk = fx.path("junk.mp4");
    std::fs::write(&junk, b"this is not a video").unwrap();
    assert!(matches!(probe(&fx.tools, &junk), Err(ProbeError::Unreadable { .. })));

    // ffprobe가 없는 환경.
    let no_tools = FfmpegTools {
        ffmpeg: fx.path("ffmpeg"),
        ffprobe: fx.path("ffprobe"),
    };
    let real = fx.clip(
        "real.mp4",
        &ClipSpec {
            frames: 30,
            ..ClipSpec::standard()
        },
    );
    assert_eq!(
        probe(&no_tools, &real.path),
        Err(ProbeError::Tool(ToolError::NotFound { tool: "ffprobe" }))
    );
}

#[test]
fn probe_rejects_real_unsupported_files() {
    let fx = Fixture::new();
    let base = fx.clip(
        "base.mp4",
        &ClipSpec {
            frames: 90,
            ..ClipSpec::standard()
        },
    );
    let src = path_str(&base.path);
    let reasons = |path: &Path| match probe(&fx.tools, path) {
        Err(ProbeError::Unsupported(reasons)) => reasons,
        other => panic!("expected unsupported input for {}: {other:?}", path.display()),
    };

    let rotated = fx.derive("rotated.mp4", &["-display_rotation", "90", "-i", src, "-c", "copy"]);
    assert_eq!(reasons(&rotated), [Unsupported::Rotated(90)]);

    // 프레임을 불규칙하게 솎아 낸 가변 프레임레이트.
    let vfr = fx.derive(
        "vfr.mp4",
        &[
            "-i",
            src,
            "-vf",
            "select='not(mod(n,7))+lt(n,40)'",
            "-fps_mode",
            "vfr",
            "-an",
            "-c:v",
            "libx264",
            "-preset",
            "veryfast",
        ],
    );
    assert!(
        matches!(reasons(&vfr)[..], [Unsupported::VariableFrameRate { .. }]),
        "{:?}",
        reasons(&vfr)
    );

    let mpeg4 = fx.derive("mpeg4.mp4", &["-i", src, "-c:v", "mpeg4", "-c:a", "copy"]);
    assert_eq!(reasons(&mpeg4), [Unsupported::VideoCodec("mpeg4".into())]);

    let mkv = fx.derive("container.mkv", &["-i", src, "-c", "copy"]);
    assert!(
        matches!(reasons(&mkv)[..], [Unsupported::Container(_)]),
        "{:?}",
        reasons(&mkv)
    );

    // 외부 라이브러리가 필요 없는 FFmpeg 내장 인코더를 쓴다(앱에 넣는 FFmpeg로도 돌도록).
    let ac3 = fx.derive("ac3-audio.mp4", &["-i", src, "-c:v", "copy", "-c:a", "ac3"]);
    assert_eq!(reasons(&ac3), [Unsupported::AudioCodec("ac3".into())]);

    let ten_bit = fx.derive(
        "10bit.mp4",
        &[
            "-i",
            src,
            "-an",
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p10le",
            "-preset",
            "veryfast",
        ],
    );
    assert_eq!(reasons(&ten_bit), [Unsupported::PixelFormat("yuv420p10le".into())]);
}

#[test]
fn seek_returns_exactly_the_requested_frame() {
    let fx = Fixture::new();
    for (name, spec) in [("cfr30.mp4", ClipSpec::standard()), ("ntsc.mp4", ClipSpec::ntsc())] {
        let info = fx.clip(name, &spec);
        let plan = plan_keeping(&info, &[(0, 360)]);
        // 키프레임(60의 배수) 주변과 그 사이를 고르게 확인한다.
        let targets = (0..360).filter(|n| n % 60 <= 1 || n % 60 == 59 || n % 13 == 0);
        for n in targets {
            let segment = Segment {
                asset: plan.segments[0].asset,
                src_in: SrcFrame(n),
                src_out: SrcFrame(n + 1),
                seq_start: SeqFrame(n),
            };
            assert_eq!(fx.frame_numbers(&plan, &[segment]), [n as u32], "{name}: frame {n}");
        }
    }
}

#[test]
fn grouped_segments_decode_in_sequence_order() {
    let fx = Fixture::new();
    let info = fx.clip("clip.mp4", &ClipSpec::ntsc());
    let numbers = |ranges: &[(u32, u32)]| -> Vec<u32> { ranges.iter().flat_map(|&(a, b)| a..b).collect() };

    // 명세의 예: 4초~8초 삭제. 한 번의 디코딩으로 두 구간이 순서대로 나온다.
    let plan = plan_keeping(&info, &[(0, 120), (240, 360)]);
    assert_eq!(
        fx.frame_numbers(&plan, &plan.segments),
        numbers(&[(0, 120), (240, 360)])
    );

    // 탐색으로 시작하는 묶음, 프레임 한 장짜리 구간 포함.
    let plan = plan_keeping(&info, &[(247, 250), (300, 301), (355, 360)]);
    assert_eq!(
        fx.frame_numbers(&plan, &plan.segments),
        numbers(&[(247, 250), (300, 301), (355, 360)])
    );

    // 재생 도중부터: 시퀀스 위치 130은 소스 250.
    let plan = plan_keeping(&info, &[(0, 120), (240, 360)]);
    let tail = plan.tail_from(SeqFrame(130));
    assert_eq!(tail[0].src_in, SrcFrame(250));
    assert_eq!(fx.frame_numbers(&plan, &tail), numbers(&[(250, 360)]));
}

#[test]
fn frame_count_matches_the_plan_even_past_the_end_of_the_file() {
    let fx = Fixture::new();
    let mut info = fx.clip(
        "clip.mp4",
        &ClipSpec {
            frames: 60,
            ..ClipSpec::standard()
        },
    );
    // 검사 결과가 실제보다 5프레임 길다고 가정한다. 마지막 프레임이 이어지고 오디오는 무음으로 채워진다.
    info.frame_count = 65;
    let plan = plan_keeping(&info, &[(50, 65)]);
    let mut expected: Vec<u32> = (50..60).collect();
    expected.extend([59; 5]);
    assert_eq!(fx.frame_numbers(&plan, &plan.segments), expected);
    let audio = fx.audio(&plan, &plan.segments, 48_000);
    assert_eq!(audio.len(), 15 * 1600 * 2);
    assert!(audio[10 * 1600 * 2..].iter().all(|s| *s == 0.0));
}

#[test]
fn audio_is_cut_at_exact_samples() {
    let fx = Fixture::new();
    for (name, spec) in [("cfr30.mp4", ClipSpec::standard()), ("ntsc.mp4", ClipSpec::ntsc())] {
        let info = fx.clip(name, &spec);
        let rate = info.frame_rate;
        let reference = fx.reference_audio(&info.path);
        assert_eq!(reference.len() as i64, rate.sample_at_frame(360, 48_000) * 2);

        let cases: [&[(i64, i64)]; 6] = [
            &[(0, 120), (240, 360)],
            &[(100, 121), (241, 300)],
            &[(247, 250), (300, 303)],
            &[(1, 2)],
            &[(359, 360)],
            &[(7, 8), (9, 10), (11, 13), (200, 201)],
        ];
        for keep in cases {
            let plan = plan_keeping(&info, keep);
            let got = fx.audio(&plan, &plan.segments, 48_000);
            // 기대값: 기준 파형에서 코어가 계산한 샘플 범위를 그대로 이어 붙인 것.
            let mut expected: Vec<f32> = Vec::new();
            for segment in &plan.segments {
                let span = segment.audio_span(rate, 48_000);
                expected.extend_from_slice(
                    &reference[(span.src_start * 2) as usize..((span.src_start + span.len) * 2) as usize],
                );
            }
            assert_eq!(
                expected.len() as i64,
                rate.sample_at_frame(plan.total_frames, 48_000) * 2
            );
            assert_eq!(got.len(), expected.len(), "{name} {keep:?}: sample count");
            // 디코더의 블록 정렬에 따라 생기는 부동소수점 오차만 허용한다. 한 샘플이라도 밀리면 훨씬 크게 어긋난다.
            let worst = got
                .iter()
                .zip(&expected)
                .map(|(a, b)| (a - b).abs())
                .fold(0.0f32, f32::max);
            assert!(worst < 1e-4, "{name} {keep:?}: worst sample difference {worst}");
        }
    }
}

#[test]
fn streams_that_start_late_keep_their_place_on_the_timeline() {
    let fx = Fixture::new();
    let base = fx.clip(
        "base.mp4",
        &ClipSpec {
            frames: 90,
            ..ClipSpec::standard()
        },
    );
    let src = path_str(&base.path);

    // 오디오가 0.5초 늦게 시작하는 파일: 첫 신호음은 0.5초(24000번째 샘플)에 들려야 한다.
    let late_audio = fx.derive(
        "late-audio.mp4",
        &[
            "-i",
            src,
            "-itsoffset",
            "0.5",
            "-i",
            src,
            "-map",
            "0:v",
            "-map",
            "1:a",
            "-c",
            "copy",
        ],
    );
    let info = probe(&fx.tools, &late_audio).unwrap();
    // 스트림 복사로 밀면 AAC 프라이밍 패킷(1024샘플, 21ms)이 0.5초 앞에 붙어 스트림은 0.479초에 시작한다.
    assert!(
        matches!(info.notices[..], [MediaNotice::AudioStartsLate { millis: 470..=500 }]),
        "{:?}",
        info.notices
    );
    let plan = plan_keeping(&info, &[(0, info.frame_count)]);
    let audio = kit::to_mono(&fx.audio(&plan, &plan.tail_from(SeqFrame(0)), 48_000));
    let bursts = kit::find_bursts(&audio, 48_000);
    assert_eq!(bursts[0].index(), 0);
    assert!((bursts[0].onset as i64 - 24_000).abs() <= 8, "{:?}", bursts[0]);
    // 탐색으로 시작해도 같은 자리다: 프레임 12(0.4초)부터 읽으면 0.1초 뒤에 첫 신호음.
    let audio = kit::to_mono(&fx.audio(&plan, &plan.tail_from(SeqFrame(12)), 48_000));
    let bursts = kit::find_bursts(&audio, 48_000);
    assert_eq!(bursts[0].index(), 0);
    assert!((bursts[0].onset as i64 - 4_800).abs() <= 8, "{:?}", bursts[0]);

    // 영상이 0.5초 늦게 시작하는 파일: 앞 15프레임은 첫 프레임으로 채워진다.
    let late_video = fx.derive(
        "late-video.mp4",
        &[
            "-itsoffset",
            "0.5",
            "-i",
            src,
            "-i",
            src,
            "-map",
            "0:v",
            "-map",
            "1:a",
            "-c",
            "copy",
        ],
    );
    let info = probe(&fx.tools, &late_video).unwrap();
    assert_eq!(info.notices, [MediaNotice::VideoStartsLate { millis: 500 }]);
    assert_eq!(info.frame_count, 105);
    let plan = plan_keeping(&info, &[(0, 105)]);
    let numbers = fx.frame_numbers(&plan, &plan.segments);
    let mut expected = vec![0u32; 15];
    expected.extend(0..90);
    assert_eq!(numbers, expected);
    // 격자 위의 한 프레임만 골라도 같은 프레임이 나온다.
    let one = plan
        .tail_from(SeqFrame(40))
        .into_iter()
        .map(|s| Segment {
            src_out: SrcFrame(41),
            ..s
        })
        .collect::<Vec<_>>();
    assert_eq!(fx.frame_numbers(&plan, &one), [25]);
}
