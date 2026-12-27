//! 실제 FFmpeg로 파일 검사와 디코딩을 검증한다.
//!
//! 합성 영상의 각 프레임에는 번호가, 오디오에는 위치마다 다른 신호음이
//! 들어 있어서 "어느 소스 프레임·샘플이 나왔는가"를 직접 확인할 수 있다.

use std::path::{Path, PathBuf};
use std::process::Command;

use katarina_core::{
    EditCommand, Effects, Hdr, HlgSdr, MediaInfo, MediaKind, MediaNotice, Project, RenderPlan, SdrConversion, Segment,
    SeqFrame, SrcFrame, TimeInterpolation, TrackChange, TransitionKind,
};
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

    /// 계획의 소리를 `from`부터 끝까지 `sample_rate`로 디코딩한다(스테레오 인터리브).
    fn audio(&self, plan: &RenderPlan, from: SeqFrame, sample_rate: u32) -> Vec<f32> {
        kit::f32_samples(&kit::run(
            &mut audio_command(&self.tools, plan, from, sample_rate).unwrap(),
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
        (
            info.video.as_ref().unwrap().codec.as_str(),
            info.video.as_ref().unwrap().width,
            info.video.as_ref().unwrap().height
        ),
        ("h264", 320, 180)
    );
    assert_eq!(info.video.as_ref().unwrap().pix_fmt, "yuv420p");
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

    // FilmCraft도 아직 읽지 않는 것들(DivX·Xvid, FLV, WMA). 외부 라이브러리가 필요 없는 FFmpeg
    // 내장 인코더를 쓴다(앱에 넣는 FFmpeg로도 돌도록).
    let mpeg4 = fx.derive("mpeg4.mp4", &["-i", src, "-c:v", "mpeg4", "-c:a", "copy"]);
    assert_eq!(reasons(&mpeg4), [Unsupported::VideoCodec("mpeg4".into())]);

    let flv = fx.derive("container.flv", &["-i", src, "-c", "copy"]);
    assert!(
        matches!(reasons(&flv)[..], [Unsupported::Container(_)]),
        "{:?}",
        reasons(&flv)
    );

    let wma = fx.derive("wma-audio.mkv", &["-i", src, "-c:v", "copy", "-c:a", "wmav2"]);
    assert_eq!(reasons(&wma), [Unsupported::AudioCodec("wmav2".into())]);
}

/// RGBA 프레임을 90° 돌린 그레이 프레임. 결과는 `h`×`w`다.
fn turned(rgba: &[u8], w: usize, h: usize, clockwise: bool) -> Vec<u8> {
    let mut out = vec![0; w * h];
    for y in 0..h {
        for x in 0..w {
            let (nx, ny) = if clockwise { (h - 1 - y, x) } else { (y, w - 1 - x) };
            out[ny * h + nx] = rgba[(y * w + x) * 4];
        }
    }
    out
}

#[test]
fn phone_video_is_accepted_and_decodes_upright_on_the_grid() {
    let fx = Fixture::new();
    let base = fx.clip(
        "base.mp4",
        &ClipSpec {
            frames: 90,
            ..ClipSpec::standard()
        },
    );
    let src = path_str(&base.path);
    let all: Vec<u32> = (0..90).collect();

    // 세로로 찍은 영상: 회전 정보대로 세워서 디코딩한다.
    let rotated = fx.derive("rotated.mp4", &["-display_rotation", "90", "-i", src, "-c", "copy"]);
    let info = probe(&fx.tools, &rotated).unwrap();
    assert_eq!(
        (info.video.as_ref().unwrap().width, info.video.as_ref().unwrap().height),
        (180, 320)
    );
    assert_eq!(info.notices, [MediaNotice::Rotated { degrees: 90 }]);
    let plan = plan_keeping(&info, &[(0, 90)]);
    assert_eq!((plan.output.width, plan.output.height), (180, 320));
    let raw = kit::run(&mut video_command(&fx.tools, &plan, &plan.segments, (180, 320)).unwrap());
    let read = |clockwise: bool| -> Vec<u32> {
        raw.as_chunks::<{ 180 * 320 * 4 }>()
            .0
            .iter()
            .map(|f| kit::frame_number(&turned(f, 180, 320, clockwise), 320, 180, 1))
            .collect()
    };
    // 시계 반대 방향으로 90° 돌려 보여 주는 영상이므로, 시계 방향으로 돌리면 원래 무늬다.
    assert_eq!(read(true), all);

    // 가변 프레임레이트: 빠진 자리는 앞 프레임으로 채워 명목 격자(30fps)에 놓는다.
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
    let info = probe(&fx.tools, &vfr).unwrap();
    assert_eq!((info.frame_rate.num(), info.frame_rate.den()), (30, 1));
    assert!(
        matches!(info.notices[..], [MediaNotice::VariableFrameRate { .. }]),
        "{:?}",
        info.notices
    );
    let kept: Vec<u32> = (0..90).filter(|n| n % 7 == 0 || *n < 40).collect();
    let plan = plan_keeping(&info, &[(0, info.frame_count)]);
    let expected: Vec<u32> = (0..info.frame_count as u32)
        .map(|k| *kept.iter().rev().find(|&&n| n <= k).unwrap())
        .collect();
    assert_eq!(fx.frame_numbers(&plan, &plan.segments), expected);

    // 10비트 SDR.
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
    let info = probe(&fx.tools, &ten_bit).unwrap();
    assert_eq!(info.video.as_ref().unwrap().pix_fmt, "yuv420p10le");
    let plan = plan_keeping(&info, &[(0, 90)]);
    assert_eq!(fx.frame_numbers(&plan, &plan.segments), all);

    // HEVC. 앱에 넣는 FFmpeg에는 HEVC 인코더가 없어 만들 수 있을 때만 확인한다(디코더는 있다).
    if has_encoder(&fx.tools, "libx265") {
        let hevc = fx.derive(
            "hevc.mp4",
            &[
                "-i",
                src,
                "-c:v",
                "libx265",
                "-preset",
                "ultrafast",
                "-x265-params",
                "log-level=error",
                "-tag:v",
                "hvc1",
                "-c:a",
                "copy",
            ],
        );
        let info = probe(&fx.tools, &hevc).unwrap();
        assert_eq!(info.video.as_ref().unwrap().codec, "hevc");
        let plan = plan_keeping(&info, &[(0, 90)]);
        assert_eq!(fx.frame_numbers(&plan, &plan.segments), all);
    } else {
        println!("no HEVC encoder in this FFmpeg; skipped making an HEVC file");
    }
}

fn has_encoder(tools: &FfmpegTools, name: &str) -> bool {
    let out = kit::run(Command::new(&tools.ffmpeg).args(["-hide_banner", "-encoders"]));
    String::from_utf8_lossy(&out)
        .lines()
        .any(|l| l.split_whitespace().nth(1) == Some(name))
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
                fade: None,
                mix: None,
                effects: Effects::default(),
                stack: None,
                animation: None,
                timing: None,
                fx: None,
                lead: 0,
                remix: None,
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
    let audio = fx.audio(&plan, SeqFrame(0), 48_000);
    assert_eq!(audio.len(), 15 * 1600 * 2);
    assert!(audio[10 * 1600 * 2..].iter().all(|s| *s == 0.0));
}

/// 화면이 먼저 끝나는 영상(화면 녹화)은 소리 끝까지 쓰고, 장치 레이트가 달라도 미리 듣기가 잘리지 않는다.
#[test]
fn a_clip_whose_sound_outlasts_the_picture_plays_to_the_end() {
    let fx = Fixture::new();
    let long = fx.clip(
        "long.mp4",
        &ClipSpec {
            audio: Some(44_100),
            ..ClipSpec::standard()
        },
    );
    let path = fx.dir.path().join("녹화.mp4");
    kit::run(
        std::process::Command::new(&fx.tools.ffmpeg)
            .args(["-v", "error", "-y", "-t", "10", "-i"])
            .arg(&long.path)
            .arg("-i")
            .arg(&long.path)
            .args(["-map", "0:v", "-map", "1:a", "-c:v", "libx264", "-c:a", "copy"])
            .arg(&path),
    );
    let info = probe(&fx.tools, &path).unwrap();
    assert_eq!(info.frame_count, 360);
    let plan = plan_keeping(&info, &[(0, 360)]);
    let numbers = fx.frame_numbers(&plan, &plan.segments);
    assert_eq!((numbers.len(), numbers[299], numbers[359]), (360, 299, 299));
    // 장치가 48 kHz여도 12초를 다 낸다.
    let audio = fx.audio(&plan, SeqFrame(0), 48_000);
    assert!((audio.len() as i64 - 12 * 48_000 * 2).abs() <= 200, "{}", audio.len());
    assert!(
        audio[(23 * 24_000 + 100) * 2..][..2000].iter().any(|s| s.abs() > 0.1),
        "the last tone"
    );
}

/// 머리말이 없는 가변 비트 전송률 MP3도 실제 길이로 가져온다.
#[test]
fn an_mp3_without_a_length_header_is_measured() {
    let fx = Fixture::new();
    let path = fx.dir.path().join("vbr.mp3");
    kit::run(
        std::process::Command::new(&fx.tools.ffmpeg)
            .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
            .arg("sine=f=440:r=44100:d=60,volume='if(lt(t,10),1,0)':eval=frame")
            .args(["-c:a", "libmp3lame", "-q:a", "4", "-write_xing", "0"])
            .arg(&path),
    );
    let info = probe(&fx.tools, &path).unwrap();
    let seconds = info.frame_count as f64 / info.frame_rate.as_f64();
    assert!((seconds - 60.0).abs() < 0.2, "{seconds}");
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
            let got = fx.audio(&plan, SeqFrame(0), 48_000);
            // 기대값: 기준 파형에서 코어가 계산한 샘플 범위를 그대로 이어 붙인 것.
            assert_eq!(plan.audio.len(), 1);
            let mut expected: Vec<f32> = Vec::new();
            for segment in &plan.audio[0].segments {
                let span = segment.audio_span(rate, 48_000, 48_000);
                expected.extend_from_slice(
                    &reference[(span.src_start * 2) as usize..((span.src_start + span.src_len) * 2) as usize],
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
    let audio = kit::to_mono(&fx.audio(&plan, SeqFrame(0), 48_000));
    let bursts = kit::find_bursts(&audio, 48_000);
    assert_eq!(bursts[0].index(), 0);
    assert!((bursts[0].onset as i64 - 24_000).abs() <= 8, "{:?}", bursts[0]);
    // 탐색으로 시작해도 같은 자리다: 프레임 12(0.4초)부터 읽으면 0.1초 뒤에 첫 신호음.
    let audio = kit::to_mono(&fx.audio(&plan, SeqFrame(12), 48_000));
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

#[test]
fn audio_tracks_add_up_and_other_sample_rates_are_converted() {
    let fx = Fixture::new();
    let short = |audio| ClipSpec {
        frames: 90,
        audio: Some(audio),
        ..ClipSpec::standard()
    };
    let main = fx.clip("main.mp4", &short(48_000));
    let other = fx.clip("44k.mp4", &short(44_100));
    let mut project = Project::new();
    project.load_media(main);
    project.apply(EditCommand::Import(other)).unwrap();
    let other = project.assets()[1].id;
    // A2: 44.1kHz 원본의 [0, 60)을 시퀀스 7에 놓는다.
    kit::overwrite_sound(&mut project, other, "A2", 0, 60, 7);
    // A1의 [30, 45)를 비운다.
    for at in [30, 45] {
        project.apply(EditCommand::AddEdit { at: SeqFrame(at) }).unwrap();
    }
    let middle = project.sequence().unwrap().video_tracks()[0].clips()[1].id;
    project.apply(EditCommand::Clear { clips: vec![middle] }).unwrap();

    let track = |p: &Project, name: &str| p.sequence().unwrap().tracks().find(|t| t.name == name).unwrap().id;
    let (a1, a2) = (track(&project, "A1"), track(&project, "A2"));
    let decode = |p: &Project| fx.audio(&p.render_plan().unwrap(), SeqFrame(0), 48_000);
    let with = |changes: &[(katarina_core::TrackId, TrackChange)]| {
        let mut p = project.clone();
        for (track, change) in changes {
            p.apply(EditCommand::Track {
                track: *track,
                change: *change,
            })
            .unwrap();
        }
        decode(&p)
    };
    let both = decode(&project);
    let only_a1 = with(&[(a2, TrackChange::Mute(true))]);
    let only_a2 = with(&[(a1, TrackChange::Mute(true))]);
    let solo_a2 = with(&[(a2, TrackChange::Solo(true))]);
    // 모두 시퀀스 길이(3초)와 정확히 같다.
    for samples in [&both, &only_a1, &only_a2, &solo_a2] {
        assert_eq!(samples.len(), 90 * 1600 * 2);
    }
    // 섞은 소리는 두 트랙의 합이다(정규화하지 않는다).
    let worst = both
        .iter()
        .zip(only_a1.iter().zip(&only_a2))
        .map(|(m, (x, y))| (m - (x + y)).abs())
        .fold(0.0f32, f32::max);
    assert!(worst < 1e-6, "mix differs from the sum by {worst}");
    assert_eq!(solo_a2, only_a2, "solo plays only that track");
    // A1의 간격은 정확히 무음이다.
    assert!(only_a1[30 * 3200..45 * 3200].iter().all(|s| *s == 0.0));
    // A2: 44.1kHz 원본의 신호음이 48kHz 시퀀스의 제자리(7 + 15k 프레임)에 있다.
    let bursts = kit::find_bursts(&kit::to_mono(&only_a2), 48_000);
    let heard: Vec<(i64, i64)> = bursts.iter().map(|b| (b.index(), b.onset as i64)).collect();
    assert_eq!(heard.iter().map(|h| h.0).collect::<Vec<_>>(), [0, 1, 2, 3], "{heard:?}");
    for (index, onset) in heard {
        let expected = (7 + 15 * index) * 1600;
        assert!(
            (onset - expected).abs() <= 8,
            "burst {index} at {onset} instead of {expected}"
        );
    }
    assert!(
        only_a2[..7 * 3200].iter().all(|s| *s == 0.0),
        "A2 is silent before its clip"
    );
}

#[test]
fn hdr_is_converted_to_sdr_for_preview() {
    let fx = Fixture::new();
    let pq = Hdr::Pq { peak_nits: 1000 };
    let cases = [
        ("hlg.mp4", "arib-std-b67", Hdr::Hlg, [0.25, 0.5, 0.75, 1.0]),
        (
            "pq.mp4",
            "smpte2084",
            pq,
            [10.0, 100.0, 203.0, 1000.0].map(katarina_media::hdr::pq_signal),
        ),
    ];
    for (name, transfer, hdr, signals) in cases {
        let path = fx.path(name);
        kit::make_hdr_clip(&fx.tools, &path, transfer, &signals, 30);
        let info = probe(&fx.tools, &path).unwrap();
        assert_eq!(info.video.as_ref().unwrap().hdr, Some(hdr));
        assert_eq!(info.notices, [MediaNotice::ToneMapped { hdr }]);
        // 시퀀스의 색상 관리: 기본값, 톤 매핑 끄기, HLG를 BT.2446-1 A로.
        let off = SdrConversion {
            tone_map: false,
            ..SdrConversion::default()
        };
        let bt2446 = SdrConversion {
            hlg: HlgSdr::Bt2446,
            ..SdrConversion::default()
        };
        for sdr in [SdrConversion::default(), off, bt2446] {
            let mut project = kit::project_keeping(info.clone(), &[(0, 30)]);
            if sdr != SdrConversion::default() {
                let output = project.sequence().unwrap().output();
                project
                    .apply(EditCommand::SequenceSettings {
                        name: String::new(),
                        width: output.width,
                        height: output.height,
                        sample_rate: 48_000,
                        scale_motion: true,
                        sdr,
                    })
                    .unwrap();
            }
            let plan = project.render_plan().unwrap();
            let raw = kit::run(&mut video_command(&fx.tools, &plan, &plan.segments[..1], (320, 180)).unwrap());
            let frame = &raw[..320 * 180 * 4];
            // 톤 매핑을 끄면 곡선이 가팔라(PQ 100nit 근처는 10비트 한 단계가 출력 약 1) 부호화 오차가 커진다.
            let tolerance = if sdr.tone_map { 3.0 } else { 4.0 };
            for (i, signal) in signals.iter().enumerate() {
                let expected = 255.0 * katarina_media::hdr::to_sdr(hdr.managed(sdr), [*signal; 3])[0];
                let at = (90 * 320 + 80 * i + 40) * 4;
                for (channel, value) in frame[at..at + 3].iter().enumerate() {
                    assert!(
                        (f64::from(*value) - expected).abs() <= tolerance,
                        "{name} {sdr:?} band {i} channel {channel}: {value} instead of {expected:.1}"
                    );
                }
            }
        }
    }
}

/// FilmCraft가 읽는 카메라·편집·녹화 형식. 파일마다 프레임 번호와 신호음 위치를 판독한다.
/// 이 FFmpeg에 인코더가 없는 형식은 건너뛴다(앱에 넣는 FFmpeg에는 VP8·VP9·AV1·MP3 인코더가 없다).
#[test]
fn camera_editing_and_recording_formats_decode_on_the_grid() {
    let fx = Fixture::new();
    let base = fx.clip(
        "base.mp4",
        &ClipSpec {
            frames: 90,
            ..ClipSpec::standard()
        },
    );
    let src = path_str(&base.path);
    // (파일, 인코더, 인자, 영상 코덱, 오디오 코덱)
    let cases: [(&str, &str, &[&str], &str, &str); 15] = [
        (
            "prores.mov",
            "prores_ks",
            &["-c:v", "prores_ks", "-profile:v", "3", "-c:a", "pcm_s24le"],
            "prores",
            "pcm_s24le",
        ),
        (
            "dnxhr.mxf",
            "dnxhd",
            &[
                "-c:v",
                "dnxhd",
                "-profile:v",
                "dnxhr_hq",
                "-pix_fmt",
                "yuv422p",
                "-c:a",
                "pcm_s16le",
            ],
            "dnxhd",
            "pcm_s16le",
        ),
        (
            "xavc.mp4",
            "libx264",
            &[
                "-c:v",
                "libx264",
                "-pix_fmt",
                "yuv422p10le",
                "-preset",
                "veryfast",
                "-c:a",
                "copy",
            ],
            "h264",
            "aac",
        ),
        ("obs.mkv", "flac", &["-c:v", "copy", "-c:a", "flac"], "h264", "flac"),
        (
            "broadcast.ts",
            "mpeg2video",
            &["-c:v", "mpeg2video", "-q:v", "2", "-c:a", "mp2"],
            "mpeg2video",
            "mp2",
        ),
        (
            "mjpeg.avi",
            "mjpeg",
            &["-c:v", "mjpeg", "-q:v", "2", "-c:a", "pcm_s16le"],
            "mjpeg",
            "pcm_s16le",
        ),
        ("ac3.mov", "ac3", &["-c:v", "copy", "-c:a", "ac3"], "h264", "ac3"),
        ("eac3.mp4", "eac3", &["-c:v", "copy", "-c:a", "eac3"], "h264", "eac3"),
        ("alac.mov", "alac", &["-c:v", "copy", "-c:a", "alac"], "h264", "alac"),
        (
            "mp3.mkv",
            "libmp3lame",
            &["-c:v", "copy", "-c:a", "libmp3lame"],
            "h264",
            "mp3",
        ),
        (
            "opus.mkv",
            "opus",
            &["-c:v", "copy", "-c:a", "opus", "-strict", "-2"],
            "h264",
            "opus",
        ),
        (
            "vorbis.mkv",
            "vorbis",
            &["-c:v", "copy", "-c:a", "vorbis", "-strict", "-2", "-ac", "2"],
            "h264",
            "vorbis",
        ),
        (
            "vp8.webm",
            "libvpx",
            &["-c:v", "libvpx", "-crf", "4", "-b:v", "2M", "-c:a", "libopus"],
            "vp8",
            "opus",
        ),
        (
            "vp9.webm",
            "libvpx-vp9",
            &["-c:v", "libvpx-vp9", "-crf", "15", "-b:v", "0", "-c:a", "libopus"],
            "vp9",
            "opus",
        ),
        (
            "av1.mkv",
            "libsvtav1",
            &[
                "-c:v",
                "libsvtav1",
                "-crf",
                "20",
                "-svtav1-params",
                "log-level=0",
                "-c:a",
                "copy",
            ],
            "av1",
            "aac",
        ),
    ];
    let all: Vec<u32> = (0..90).collect();
    let mut checked = Vec::new();
    for (name, encoder, args, video_codec, audio_codec) in cases {
        if encoder != "libx264" && !has_encoder(&fx.tools, encoder) {
            println!("{name}: no {encoder} encoder in this FFmpeg; skipped");
            continue;
        }
        let mut full = vec!["-i", src];
        full.extend_from_slice(args);
        let path = fx.derive(name, &full);
        let info = probe(&fx.tools, &path).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(info.video.as_ref().unwrap().codec, video_codec, "{name}");
        assert_eq!(
            info.audio.as_ref().map(|a| a.codec.as_str()),
            Some(audio_codec),
            "{name}"
        );
        let plan = plan_keeping(&info, &[(0, info.frame_count.min(90))]);
        assert_eq!(fx.frame_numbers(&plan, &plan.segments), all, "{name}: frames");
        // 신호음 0~5번이 FFmpeg로 파일을 그대로 디코딩했을 때와 같은 자리에 있다. 파일 자체의
        // 어긋남(인코더 지연, 컨테이너가 기록한 시작 시각)은 그대로 재현해야 한다.
        let onsets = |mono: &[f32]| -> Vec<(i64, i64)> {
            kit::find_bursts(mono, 48_000)
                .iter()
                .map(|b| (b.index(), b.onset as i64))
                .collect()
        };
        let ours = onsets(&kit::to_mono(&fx.audio(&plan, SeqFrame(0), 48_000)));
        let file = onsets(&kit::decode_audio_by_time(&fx.tools, &path, 48_000));
        assert_eq!(
            ours.iter().map(|h| h.0).collect::<Vec<_>>(),
            [0, 1, 2, 3, 4, 5],
            "{name}: {ours:?}"
        );
        assert_eq!(ours.len(), file.len(), "{name}: {ours:?} vs {file:?}");
        for (a, b) in ours.iter().zip(&file) {
            assert!(a.0 == b.0 && (a.1 - b.1).abs() <= 16, "{name}: {ours:?} vs {file:?}");
        }
        let late = file.iter().map(|(k, at)| at - k * 24_000).max().unwrap();
        println!("{name}: matches the file; the file's own audio is up to {late} samples from the video grid");
        checked.push(name);
    }
    println!("checked: {checked:?}");
}

#[test]
fn non_square_pixels_are_shown_at_their_display_width() {
    let fx = Fixture::new();
    let base = fx.clip(
        "base.mp4",
        &ClipSpec {
            frames: 30,
            ..ClipSpec::standard()
        },
    );
    // 240×180에 4:3 픽셀로 기록하면 320×180으로 보인다.
    let squeezed = fx.derive(
        "squeezed.mp4",
        &[
            "-i",
            path_str(&base.path),
            "-vf",
            "scale=240:180,setsar=4/3",
            "-c:v",
            "libx264",
            "-preset",
            "veryfast",
            "-c:a",
            "copy",
        ],
    );
    let info = probe(&fx.tools, &squeezed).unwrap();
    assert_eq!(
        (
            info.video.as_ref().unwrap().width,
            info.video.as_ref().unwrap().height,
            info.video.as_ref().unwrap().pixel_aspect
        ),
        (320, 180, Some((4, 3)))
    );
    let plan = plan_keeping(&info, &[(0, 30)]);
    assert_eq!((plan.output.width, plan.output.height), (320, 180));
    let raw = kit::run(&mut video_command(&fx.tools, &plan, &plan.segments, (320, 180)).unwrap());
    for (k, frame) in raw.as_chunks::<{ 320 * 180 * 4 }>().0.iter().enumerate() {
        let gray: Vec<u8> = frame.as_chunks::<4>().0.iter().map(|p| p[0]).collect();
        // 늘리지 않으면 가운데 240만 차고 양옆이 검다.
        assert_eq!(kit::content_columns(&gray, 320, 180), (0, 320), "frame {k}");
        assert_eq!(kit::frame_number(&gray, 320, 180, 1), k as u32);
    }
}

/// 위아래 필드가 서로 다른 순간인 진짜 인터레이스 영상(MPEG-2, 윗필드 먼저). 60p로 움직이는
/// 흰 막대를 30i로 엮는다.
fn make_interlaced(tools: &FfmpegTools, path: &Path) {
    use std::io::Write;
    let (w, h) = (320usize, 180usize);
    let mut child = Command::new(&tools.ffmpeg)
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "gray",
        ])
        .args(["-s", "320x180", "-r", "60", "-i", "pipe:0"])
        .args(["-vf", "tinterlace=mode=interleave_top,setfield=tff"])
        .args(["-c:v", "mpeg2video", "-q:v", "2", "-flags", "+ilme+ildct"])
        .arg(path)
        .stdin(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    for n in 0..120 {
        let x0 = (n * 6) % 280;
        let mut frame = vec![16u8; w * h];
        for row in frame.chunks_exact_mut(w) {
            row[x0..x0 + 24].fill(235);
        }
        stdin.write_all(&frame).unwrap();
    }
    drop(stdin);
    assert!(child.wait().unwrap().success());
}

/// 이웃한 두 줄이 크게 다른 픽셀 수(빗살 무늬).
fn combing(gray: &[u8], w: usize) -> usize {
    gray.chunks_exact(w)
        .collect::<Vec<_>>()
        .windows(2)
        .map(|rows| {
            rows[0]
                .iter()
                .zip(rows[1])
                .filter(|(a, b)| a.abs_diff(**b) > 128)
                .count()
        })
        .sum()
}

#[test]
fn interlaced_video_is_deinterlaced() {
    let fx = Fixture::new();
    let path = fx.path("interlaced.mpg");
    make_interlaced(&fx.tools, &path);
    let info = probe(&fx.tools, &path).unwrap();
    assert!(info.video.as_ref().unwrap().interlaced, "{info:?}");
    assert_eq!(info.frame_rate, katarina_core::FrameRate::new(30, 1).unwrap());

    // 그대로 엮어 보면 막대 가장자리에 빗살이 생긴다.
    let woven = kit::decode_gray(&fx.tools, &path, (320, 180));
    let woven_combing: usize = woven.iter().map(|f| combing(f, 320)).sum();
    // 디인터레이스하면 거의 없다.
    let plan = plan_keeping(&info, &[(0, info.frame_count)]);
    let raw = kit::run(&mut video_command(&fx.tools, &plan, &plan.segments, (320, 180)).unwrap());
    let ours: usize = raw
        .as_chunks::<{ 320 * 180 * 4 }>()
        .0
        .iter()
        .map(|f| combing(&f.as_chunks::<4>().0.iter().map(|p| p[0]).collect::<Vec<_>>(), 320))
        .sum();
    println!("combing: woven {woven_combing}, deinterlaced {ours}");
    assert!(
        woven_combing > 50_000,
        "the fixture is really interlaced: {woven_combing}"
    );
    assert!(ours * 50 < woven_combing, "still combed: {ours} vs {woven_combing}");
}

/// RGBA 프레임들의 빨강 채널.
fn red_frames(raw: &[u8], size: (u32, u32)) -> Vec<Vec<u8>> {
    raw.chunks_exact((size.0 * size.1 * 4) as usize)
        .map(|f| f.as_chunks::<4>().0.iter().map(|p| p[0]).collect())
        .collect()
}

#[test]
fn stills_repeat_one_picture_for_as_long_as_they_are_placed() {
    let fx = Fixture::new();
    // (파일, 인코더, 크기, 출력 옵션)
    type Case<'a> = (&'a str, &'a str, (u32, u32), &'a [&'a str]);
    let cases: [Case; 6] = [
        ("odd.png", "png", (321, 181), &[]),
        ("photo.jpg", "mjpeg", (320, 180), &["-q:v", "2"]),
        ("scan.tiff", "tiff", (320, 180), &[]),
        ("old.bmp", "bmp", (320, 180), &[]),
        ("one.gif", "gif", (320, 180), &[]),
        ("web.webp", "libwebp", (320, 180), &["-lossless", "1"]),
    ];
    for (name, encoder, size, args) in cases {
        if !has_encoder(&fx.tools, encoder) {
            println!("{name}: no {encoder} encoder in this FFmpeg; skipped");
            continue;
        }
        let path = fx.path(name);
        kit::make_still(&fx.tools, &path, 77, size, args);
        let info = probe(&fx.tools, &path).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(info.kind, MediaKind::Still, "{name}");
        let mut project = Project::new();
        project.load_media(info);
        let plan = project.render_plan().unwrap();
        // 시퀀스는 사진 크기(짝수로 내림)이고 기본 5초(29.97fps 150프레임)를 놓는다.
        let out = (plan.output.width, plan.output.height);
        assert_eq!(out, (size.0 & !1, size.1 & !1), "{name}");
        assert_eq!(plan.total_frames, 150, "{name}");
        let raw = kit::run(&mut video_command(&fx.tools, &plan, &plan.segments, out).unwrap());
        let frames = red_frames(&raw, out);
        assert_eq!(frames.len(), 150, "{name}");
        for (k, frame) in frames.iter().enumerate() {
            assert_eq!(kit::frame_number(frame, out.0, out.1, 1), 77, "{name} frame {k}");
        }
        // 사진 안의 어느 위치를 골라도 같은 그림이다(원본을 앞에서부터 읽지 않는다).
        let late = Segment {
            src_in: SrcFrame(140),
            src_out: SrcFrame(141),
            seq_start: SeqFrame(140),
            ..plan.segments[0]
        };
        let one = red_frames(
            &kit::run(&mut video_command(&fx.tools, &plan, &[late], out).unwrap()),
            out,
        );
        assert_eq!(one.len(), 1);
        assert_eq!(kit::frame_number(&one[0], out.0, out.1, 1), 77, "{name}");
    }
}

#[test]
fn offline_and_missing_media_show_the_offline_slate_and_play_silence() {
    let fx = Fixture::new();
    let spec = ClipSpec {
        frames: 60,
        ..ClipSpec::standard()
    };
    let info = fx.clip("beach.mp4", &spec);
    let mut project = Project::new();
    project.load_media(info.clone());
    let id = project.assets()[0].id;
    let slate = |plan: &RenderPlan, what: &str| {
        let out = (plan.output.width, plan.output.height);
        let size = (out.0 * out.1 * 4) as usize;
        // 처음부터와 클립 가운데부터(오프라인 화면은 한 장을 되풀이한다).
        let late = Segment {
            src_in: SrcFrame(40),
            src_out: SrcFrame(41),
            seq_start: SeqFrame(40),
            ..plan.segments[0]
        };
        for (group, frames) in [(&plan.segments[..], plan.total_frames as usize), (&[late][..], 1)] {
            let raw = kit::run(&mut video_command(&fx.tools, plan, group, out).unwrap());
            assert_eq!(raw.len(), frames * size, "{what}");
            for frame in raw.chunks_exact(size) {
                // 왼쪽 위는 빨간 바탕이고 가운데 판은 어둡다.
                let [r, g, b, _] = frame.as_chunks::<4>().0[0];
                assert!(
                    (95..=125).contains(&r) && g < 40 && b < 45,
                    "{what}: corner {r} {g} {b}"
                );
                let mid = ((out.1 / 2 + out.1 / 6) * out.0 + out.0 / 2 - out.0 / 3) as usize;
                let [r, g, b, _] = frame.as_chunks::<4>().0[mid];
                assert!(r < 45 && g < 30 && b < 30, "{what}: panel {r} {g} {b}");
            }
        }
        let sound = fx.audio(plan, SeqFrame(0), 48_000);
        assert!(sound.len() >= 48_000, "{what}: {}", sound.len());
        assert!(sound.iter().all(|s| s.abs() < 1e-6), "{what}: silent");
        let sound = fx.audio(plan, SeqFrame(30), 48_000);
        assert!(
            !sound.is_empty() && sound.iter().all(|s| s.abs() < 1e-6),
            "{what}: silent from the middle"
        );
    };
    // 파일이 있어도 오프라인으로 만들면 오프라인 화면이다.
    let plan = project.render_plan().unwrap();
    assert!(kit::find_bursts(&kit::to_mono(&fx.audio(&plan, SeqFrame(0), 48_000)), 48_000).len() > 1);
    project.apply(EditCommand::MakeOffline { items: vec![id] }).unwrap();
    slate(&project.render_plan().unwrap(), "made offline");
    // 파일을 옮기면 찾을 수 없다(다시 살펴본 뒤).
    project.undo();
    std::fs::rename(&info.path, fx.path("moved.mp4")).unwrap();
    assert_eq!(project.refresh_missing(|p| p.is_file()), [id]);
    slate(&project.render_plan().unwrap(), "missing");
}

#[test]
fn transparent_parts_of_a_still_are_black() {
    use std::io::Write;
    let fx = Fixture::new();
    // 왼쪽 반은 불투명한 무늬, 오른쪽 반은 투명한 흰색.
    let (w, h) = (kit::WIDTH as usize, kit::HEIGHT as usize);
    let pattern = kit::frame_pattern(5);
    let mut rgba = Vec::with_capacity(w * h * 4);
    for (i, value) in pattern.iter().enumerate() {
        let alpha = if i % w < w / 2 { 255 } else { 0 };
        let v = if alpha == 0 { 255 } else { *value };
        rgba.extend_from_slice(&[v, v, v, alpha]);
    }
    let path = fx.path("logo.png");
    let mut child = Command::new(&fx.tools.ffmpeg)
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "rgba",
        ])
        .args(["-s", "320x180", "-i", "pipe:0", "-frames:v", "1"])
        .arg(&path)
        .stdin(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(&rgba).unwrap();
    assert!(child.wait().unwrap().success());

    let info = probe(&fx.tools, &path).unwrap();
    assert_eq!(info.video.as_ref().unwrap().pix_fmt, "rgba");
    let mut project = Project::new();
    project.load_media(info);
    let plan = project.render_plan().unwrap();
    let raw = kit::run(&mut video_command(&fx.tools, &plan, &plan.segments[..1], (320, 180)).unwrap());
    let frame = &red_frames(&raw, (320, 180))[0];
    let right: Vec<u8> = frame
        .as_chunks::<320>()
        .0
        .iter()
        .flat_map(|row| row[200..].to_vec())
        .collect();
    assert!(right.iter().all(|v| *v < 24), "the transparent half is not black");
    // 왼쪽 반의 무늬(첫 여덟 비트)는 그대로다.
    let bits: Vec<bool> = (0..8).map(|bit| frame[30 * 320 + bit * 20 + 10] > 128).collect();
    assert_eq!(
        bits,
        (0..8).map(|bit| (5u32 >> (15 - bit)) & 1 == 1).collect::<Vec<_>>()
    );
}

#[test]
fn sound_files_play_on_the_sequence_grid() {
    let fx = Fixture::new();
    // 3초, 0.5초마다 신호음.
    let spec = ClipSpec {
        frames: 90,
        audio: Some(44_100),
        ..ClipSpec::standard()
    };
    let cases: [(&str, &str, &[&str], &str); 6] = [
        ("music.wav", "pcm_s16le", &[], "pcm_s16le"),
        ("music.mp3", "libmp3lame", &["-b:a", "192k"], "mp3"),
        ("music.flac", "flac", &[], "flac"),
        ("music.m4a", "aac", &["-b:a", "192k"], "aac"),
        ("music.aiff", "pcm_s16be", &[], "pcm_s16be"),
        (
            "music.ogg",
            "opus",
            &["-c:a", "opus", "-strict", "-2", "-ar", "48000"],
            "opus",
        ),
    ];
    for (name, encoder, args, codec) in cases {
        if !has_encoder(&fx.tools, encoder) {
            println!("{name}: no {encoder} encoder in this FFmpeg; skipped");
            continue;
        }
        let path = fx.path(name);
        kit::make_sound(&fx.tools, &path, &spec, args);
        let info = probe(&fx.tools, &path).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(info.kind, MediaKind::AudioOnly, "{name}");
        assert_eq!(info.audio.as_ref().unwrap().codec, codec, "{name}");
        let mut project = Project::new();
        project.load_media(info);
        let plan = project.render_plan().unwrap();
        assert!(plan.segments.iter().all(Segment::is_gap), "{name}: nothing to see");
        // 23.976fps 시퀀스에 들어가는 만큼(약 3초)을 놓는다.
        assert!((70..=72).contains(&plan.total_frames), "{name}: {}", plan.total_frames);
        let onsets = |mono: &[f32]| -> Vec<(i64, i64)> {
            kit::find_bursts(mono, 48_000)
                .iter()
                .map(|b| (b.index(), b.onset as i64))
                .collect()
        };
        let ours = onsets(&kit::to_mono(&fx.audio(&plan, SeqFrame(0), 48_000)));
        let file = onsets(&kit::decode_audio_by_time(&fx.tools, &path, 48_000));
        assert_eq!(
            ours.iter().map(|h| h.0).collect::<Vec<_>>(),
            [0, 1, 2, 3, 4, 5],
            "{name}: {ours:?}"
        );
        for (a, b) in ours.iter().zip(&file) {
            assert!(a.0 == b.0 && (a.1 - b.1).abs() <= 16, "{name}: {ours:?} vs {file:?}");
        }
        let worst = ours.iter().map(|(k, at)| (at - k * 24_000).abs()).max().unwrap();
        println!("{name}: matches the file; up to {worst} samples from the ideal positions");
    }
}

#[test]
fn transitions_fade_the_picture_to_black_and_the_sound_to_silence() {
    let fx = Fixture::new();
    // 4초짜리 고른 회색 화면과 크기가 일정한 소리(0.5).
    let path = fx.derive(
        "flat.mov",
        &[
            "-f",
            "lavfi",
            "-i",
            "color=c=0xC8C8C8:s=320x180:r=30:d=4",
            "-f",
            "lavfi",
            "-i",
            "aevalsrc=0.5|0.5:s=48000:d=4",
            "-c:v",
            "libx264",
            "-qp",
            "0",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "pcm_s16le",
        ],
    );
    let mut project = Project::new();
    project.load_media(probe(&fx.tools, &path).unwrap());
    // 처음에 영상·소리 페이드 인, 끝에 영상 페이드 아웃.
    for (kind, at) in [
        (TransitionKind::CrossDissolve, 0),
        (TransitionKind::ConstantPower, 0),
        (TransitionKind::CrossDissolve, 120),
    ] {
        project
            .apply(EditCommand::ApplyTransition {
                kind,
                at: SeqFrame(at),
                clips: Vec::new(),
            })
            .unwrap();
    }
    let plan = project.render_plan().unwrap();
    let size = (320, 180);
    let brightness = |segments: &[Segment]| -> Vec<f64> {
        let raw = kit::run(&mut video_command(&fx.tools, &plan, segments, size).unwrap());
        let pixels = (size.0 * size.1) as usize;
        raw.chunks_exact(pixels * 4)
            .map(|f| f.as_chunks::<4>().0.iter().map(|p| f64::from(p[1])).sum::<f64>() / pixels as f64)
            .collect()
    };
    let frames = brightness(&plan.segments);
    assert_eq!(frames.len(), 120);
    let full = frames[60];
    assert!(full > 150.0, "{full}");
    // 페이드 인은 k/30, 페이드 아웃은 1 − k/30(FFmpeg fade와 같다).
    for k in [0, 1, 10, 15, 29] {
        let want = full * k as f64 / 30.0;
        assert!((frames[k] - want).abs() < 3.0, "in {k}: {} vs {want}", frames[k]);
        let want = full * (1.0 - k as f64 / 30.0);
        assert!(
            (frames[90 + k] - want).abs() < 3.0,
            "out {k}: {} vs {want}",
            frames[90 + k]
        );
    }
    // 페이드 중간에서 시작해도(재생 위치에서 자른 구간) 같은 밝기다.
    let from_ten = brightness(&plan.tail_from(SeqFrame(10))[..1]);
    assert!(
        (from_ten[0] - frames[10]).abs() < 1.0,
        "{} vs {}",
        from_ten[0],
        frames[10]
    );

    // 소리는 1초(48000샘플) 동안 사인 곡선으로 커진다.
    let left: Vec<f32> = fx
        .audio(&plan, SeqFrame(0), 48_000)
        .iter()
        .step_by(2)
        .copied()
        .collect();
    assert_eq!(left.len(), 4 * 48_000);
    for i in [0usize, 4_800, 24_000, 47_999, 96_000] {
        let gain = (std::f64::consts::FRAC_PI_2 * (i as f64 / 48_000.0).min(1.0)).sin();
        let want = 0.5 * gain as f32;
        assert!((left[i] - want).abs() < 0.002, "sample {i}: {} vs {want}", left[i]);
    }
}

/// 고른 회색 화면(`gray`)과 크기가 일정한 소리(`level`)로 된 4초짜리 30fps 클립.
fn flat_clip(fx: &Fixture, name: &str, gray: u8, level: f32) -> MediaInfo {
    let path = fx.derive(
        name,
        &[
            "-f",
            "lavfi",
            "-i",
            &format!("color=c=0x{gray:02X}{gray:02X}{gray:02X}:s=320x180:r=30:d=4"),
            "-f",
            "lavfi",
            "-i",
            &format!("aevalsrc={level}|{level}:s=48000:d=4"),
            "-c:v",
            "libx264",
            "-qp",
            "0",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "pcm_s16le",
        ],
    );
    probe(&fx.tools, &path).unwrap()
}

#[test]
fn a_cross_dissolve_between_two_clips_mixes_them_using_their_handles() {
    let fx = Fixture::new();
    // 밝은 클립(0.5) 뒤 90프레임부터 어두운 클립(0.25)을 원본 1초 지점부터 덮어써 놓고, 컷에
    // 교차 디졸브·크로스페이드를 놓는다(프리미어처럼 컷 가운데 30프레임).
    let mut project = Project::new();
    project.load_media(flat_clip(&fx, "light.mov", 200, 0.5));
    project
        .apply(EditCommand::Import(flat_clip(&fx, "dark.mov", 50, 0.25)))
        .unwrap();
    let dark = project.assets()[1].id;
    let seq = project.sequence().unwrap();
    let (v1, a1) = (seq.video_tracks()[0].id, seq.audio_tracks()[0].id);
    // 밝은 클립 끝을 90으로 다듬고(그 뒤 30프레임은 원본의 여분), 어두운 클립을 맞붙여 놓는다.
    let light = seq.video_tracks()[0].clips()[0].id;
    project
        .apply(EditCommand::Trim {
            clip: light,
            edge: katarina_core::Edge::Out,
            delta: -30,
            ripple: false,
            linked: true,
        })
        .unwrap();
    project
        .apply(EditCommand::Place {
            asset: dark,
            source_in: katarina_core::Tick(katarina_core::TICKS_PER_SECOND as i64),
            frames: 90,
            at: SeqFrame(90),
            video: Some(katarina_core::PlaceTrack::Track(v1)),
            audio: Some(katarina_core::PlaceTrack::Track(a1)),
            insert: false,
        })
        .unwrap();
    for kind in [TransitionKind::CrossDissolve, TransitionKind::ConstantPower] {
        project
            .apply(EditCommand::ApplyTransition {
                kind,
                at: SeqFrame(90),
                clips: Vec::new(),
            })
            .unwrap();
    }
    let plan = project.render_plan().unwrap();
    assert_eq!(plan.total_frames, 180);
    let size = (320, 180);
    let brightness = |segments: &[Segment]| -> Vec<f64> {
        let mut frames = Vec::new();
        // 미리보기처럼 묶음마다 따로 디코딩한다(섞는 구간은 원본 둘을 함께 읽는다).
        for group in katarina_media::graph::group_segments(segments, 30, usize::MAX) {
            let raw = kit::run(&mut video_command(&fx.tools, &plan, &group, size).unwrap());
            let pixels = (size.0 * size.1) as usize;
            frames.extend(
                raw.chunks_exact(pixels * 4)
                    .map(|f| f.as_chunks::<4>().0.iter().map(|p| f64::from(p[1])).sum::<f64>() / pixels as f64),
            );
        }
        frames
    };
    let frames = brightness(&plan.segments);
    assert_eq!(frames.len(), 180);
    let (light, dark) = (frames[40], frames[150]);
    assert!(light > 180.0 && dark < 70.0, "{light} {dark}");
    // 75–105 동안 밝은 화면에서 어두운 화면으로 고르게 바뀐다. 컷 뒤의 밝은 클립과 컷 앞의 어두운
    // 클립은 원본의 여분(핸들)을 이어 읽는다.
    for k in [0usize, 5, 15, 25, 29] {
        let want = light + (dark - light) * k as f64 / 30.0;
        assert!(
            (frames[75 + k] - want).abs() < 3.0,
            "frame {}: {} vs {want}",
            75 + k,
            frames[75 + k]
        );
    }
    // 전환 중간에서 시작해도 같은 화면이다.
    let from_85 = brightness(&plan.tail_from(SeqFrame(85))[..1]);
    assert_eq!(from_85.len(), 20);
    assert!(
        (from_85[0] - frames[85]).abs() < 1.0,
        "{} vs {}",
        from_85[0],
        frames[85]
    );

    // 소리: 앞은 cos, 뒤는 sin으로 엇갈려 더한다(일정 파워).
    let left: Vec<f32> = fx
        .audio(&plan, SeqFrame(0), 48_000)
        .iter()
        .step_by(2)
        .copied()
        .collect();
    assert_eq!(left.len(), 180 * 1600);
    let begin = 75 * 1600;
    for i in [0usize, 4_800, 24_000, 47_000] {
        let p = std::f64::consts::FRAC_PI_2 * i as f64 / 48_000.0;
        let want = (0.5 * p.cos() + 0.25 * p.sin()) as f32;
        assert!(
            (left[begin + i] - want).abs() < 0.003,
            "sample {}: {} vs {want}",
            begin + i,
            left[begin + i]
        );
    }
    assert!((left[60_000] - 0.5).abs() < 0.003 && (left[250_000] - 0.25).abs() < 0.003);
    // 중간에서 시작한 재생도 같은 소리다.
    let late: Vec<f32> = fx
        .audio(&plan, SeqFrame(85), 48_000)
        .iter()
        .step_by(2)
        .copied()
        .collect();
    assert!((late[1000] - left[85 * 1600 + 1000]).abs() < 0.003);
}

/// 밝은 V1(200) 위 30–90프레임에 어두운 V2(50)를 놓은 계획과 V2 클립.
fn two_layers(fx: &Fixture) -> (Project, katarina_core::ClipId) {
    let mut project = Project::new();
    project.load_media(flat_clip(fx, "light.mov", 200, 0.5));
    project
        .apply(EditCommand::Import(flat_clip(fx, "dark.mov", 50, 0.25)))
        .unwrap();
    let dark = project.assets()[1].id;
    let v2 = project.sequence().unwrap().video_tracks()[1].id;
    project
        .apply(EditCommand::Place {
            asset: dark,
            source_in: katarina_core::Tick(0),
            frames: 60,
            at: SeqFrame(30),
            video: Some(katarina_core::PlaceTrack::Track(v2)),
            audio: None,
            insert: false,
        })
        .unwrap();
    let clip = project.sequence().unwrap().video_tracks()[1].clips()[0].id;
    (project, clip)
}

/// 계획의 `at` 한 장(320×180)의 초록 값.
fn green_at(fx: &Fixture, plan: &RenderPlan, at: i64) -> Vec<u8> {
    let segment = plan.frame_at(SeqFrame(at)).unwrap();
    let raw = kit::run(&mut video_command(&fx.tools, plan, &[segment], (320, 180)).unwrap());
    raw.as_chunks::<4>().0.iter().map(|p| p[1]).collect()
}

#[test]
fn upper_tracks_are_placed_scaled_rotated_and_blended_over_lower_tracks() {
    let fx = Fixture::new();
    let (mut project, clip) = two_layers(&fx);
    let mut look = |effects: katarina_core::Effects| {
        project
            .apply(EditCommand::SetEffects {
                clip,
                effects,
                edit: katarina_core::EffectEdit::Motion,
                at: SeqFrame(0),
            })
            .unwrap();
        project.render_plan().unwrap()
    };
    let px = |g: &[u8], x: usize, y: usize| g[y * 320 + x];
    let dark = |v: u8| v < 70;
    let light = |v: u8| v > 180;

    // 반 크기로 오른쪽 위(가운데 240, 60): 상자는 x 160–320, y 15–105.
    let small = katarina_core::Effects {
        scale: 500,
        position: Some((2400, 600)),
        ..Default::default()
    };
    let plan = look(small);
    let g = green_at(&fx, &plan, 60);
    for (x, y) in [(240, 60), (170, 25), (310, 95)] {
        assert!(dark(px(&g, x, y)), "({x}, {y}) should show V2: {}", px(&g, x, y));
    }
    for (x, y) in [(80, 140), (150, 60), (240, 115), (240, 8)] {
        assert!(light(px(&g, x, y)), "({x}, {y}) should show V1: {}", px(&g, x, y));
    }
    // V2가 없는 자리는 V1만 그린다.
    assert!(light(px(&green_at(&fx, &plan, 10), 240, 60)));

    // 불투명도 50%: 두 화면의 가운데.
    let plan = look(katarina_core::Effects { opacity: 500, ..small });
    let mid = px(&green_at(&fx, &plan, 60), 240, 60);
    assert!((115..=135).contains(&mid), "half opacity: {mid}");

    // 90도 돌리면 세로로 선다(x 195–285, y 0–140).
    let plan = look(katarina_core::Effects { rotation: 900, ..small });
    let g = green_at(&fx, &plan, 60);
    assert!(dark(px(&g, 240, 130)) && dark(px(&g, 205, 60)), "rotated box");
    assert!(
        light(px(&g, 175, 60)) && light(px(&g, 300, 60)),
        "outside the rotated box"
    );
    // 돌린 그림의 가장자리에 색이 묻지 않는다(검은 바탕 위, 두 원본 모두 회색이다).
    let mut alone = Project::new();
    alone.load_media(flat_clip(&fx, "light.mov", 200, 0.5));
    let v1 = alone.sequence().unwrap().video_tracks()[0].clips()[0].id;
    alone
        .apply(EditCommand::SetEffects {
            clip: v1,
            effects: katarina_core::Effects {
                scale: 400,
                rotation: 300,
                ..Default::default()
            },
            edit: katarina_core::EffectEdit::Motion,
            at: SeqFrame(0),
        })
        .unwrap();
    let plan_alone = alone.render_plan().unwrap();
    let segment = plan_alone.frame_at(SeqFrame(10)).unwrap();
    let raw = kit::run(&mut video_command(&fx.tools, &plan_alone, &[segment], (320, 180)).unwrap());
    let tinted = raw
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|p| p[1].abs_diff(p[0]) > 12 || p[1].abs_diff(p[2]) > 12)
        .count();
    assert_eq!(tinted, 0, "coloured fringe around the rotated picture");

    // 크게 키우면(1000%) 화면 밖은 잘라 내고 화면을 다 덮는다.
    let plan = look(katarina_core::Effects {
        scale: 10_000,
        ..Default::default()
    });
    let g = green_at(&fx, &plan, 60);
    assert!(g.iter().all(|&v| dark(v)), "zoomed V2 covers the frame");

    // 재생처럼 이어서 디코딩해도 경계 프레임이 맞다.
    let plan = look(small);
    let mut frames = Vec::new();
    for group in katarina_media::graph::group_segments(&plan.segments, 30, usize::MAX) {
        let raw = kit::run(&mut video_command(&fx.tools, &plan, &group, (320, 180)).unwrap());
        let frame = (320 * 180 * 4) as usize;
        frames.extend(raw.chunks_exact(frame).map(|f| f[(60 * 320 + 240) * 4 + 1]));
    }
    assert_eq!(frames.len(), 120);
    for (n, &v) in frames.iter().enumerate() {
        assert_eq!(dark(v), (30..90).contains(&n), "frame {n}: {v}");
    }
}

#[test]
fn a_cross_dissolve_at_the_end_of_an_upper_clip_reveals_the_track_below() {
    let fx = Fixture::new();
    let (mut project, clip) = two_layers(&fx);
    project
        .apply(EditCommand::ApplyTransition {
            kind: TransitionKind::CrossDissolve,
            at: SeqFrame(90),
            clips: vec![clip],
        })
        .unwrap();
    let plan = project.render_plan().unwrap();
    // 양 끝 30프레임씩: 30–60에 나타나고 60–90에 사라지며, 그동안 V1이 비친다(검정이 아니다).
    let centre = |at| green_at(&fx, &plan, at)[90 * 320 + 160];
    let (start, middle, end) = (centre(30), centre(60), centre(89));
    assert!(start > 180, "fading in from V1: {start}");
    assert!(middle < 70, "{middle}");
    assert!(end > 180, "fading out to V1: {end}");
    // 가운데(75)에서 두 화면이 반씩 보인다.
    let half = centre(75);
    assert!((110..=140).contains(&half), "halfway: {half}");
}

#[test]
fn the_transparent_parts_of_an_upper_picture_show_the_track_below() {
    let fx = Fixture::new();
    // 가운데 80×80만 불투명한 검정이고 나머지는 투명한 그림(로고 같은 것).
    let path = fx.path("badge.png");
    kit::run(
        Command::new(&fx.tools.ffmpeg)
            .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i"])
            .arg("color=c=black@0:s=320x180,format=rgba,drawbox=x=120:y=50:w=80:h=80:c=black@1:t=fill:replace=1")
            .args(["-frames:v", "1"])
            .arg(&path),
    );
    let mut project = Project::new();
    project.load_media(flat_clip(&fx, "light.mov", 200, 0.5));
    project
        .apply(EditCommand::Import(probe(&fx.tools, &path).unwrap()))
        .unwrap();
    let badge = project.assets()[1].id;
    let v2 = project.sequence().unwrap().video_tracks()[1].id;
    project
        .apply(EditCommand::Place {
            asset: badge,
            source_in: katarina_core::Tick(0),
            frames: 30,
            at: SeqFrame(0),
            video: Some(katarina_core::PlaceTrack::Track(v2)),
            audio: None,
            insert: false,
        })
        .unwrap();
    let g = green_at(&fx, &project.render_plan().unwrap(), 10);
    assert!(
        g[90 * 320 + 160] < 30,
        "the opaque badge is drawn: {}",
        g[90 * 320 + 160]
    );
    assert!(
        g[20 * 320 + 30] > 180,
        "V1 shows through the transparent part: {}",
        g[20 * 320 + 30]
    );
}

#[test]
fn small_upper_clips_cross_dissolve_in_their_own_places_and_volume_changes_the_sound() {
    let fx = Fixture::new();
    let mut project = Project::new();
    project.load_media(flat_clip(&fx, "light.mov", 200, 0.5));
    project
        .apply(EditCommand::Import(flat_clip(&fx, "dark.mov", 50, 0.25)))
        .unwrap();
    project
        .apply(EditCommand::Import(flat_clip(&fx, "grey.mov", 100, 0.25)))
        .unwrap();
    let (dark, grey) = (project.assets()[1].id, project.assets()[2].id);
    let v2 = project.sequence().unwrap().video_tracks()[1].id;
    // V2: 어두운 클립(30–90)은 왼쪽 반, 회색 클립(90–150, 원본 1초부터)은 오른쪽 반에 놓고 컷에 교차 디졸브.
    for (asset, at, source) in [(dark, 30, 0), (grey, 90, katarina_core::TICKS_PER_SECOND as i64)] {
        project
            .apply(EditCommand::Place {
                asset,
                source_in: katarina_core::Tick(source),
                frames: 60,
                at: SeqFrame(at),
                video: Some(katarina_core::PlaceTrack::Track(v2)),
                audio: None,
                insert: false,
            })
            .unwrap();
    }
    let clips: Vec<_> = project.sequence().unwrap().video_tracks()[1]
        .clips()
        .iter()
        .map(|c| c.id)
        .collect();
    for (clip, x) in [(clips[0], 800), (clips[1], 2400)] {
        project
            .apply(EditCommand::SetEffects {
                clip,
                effects: katarina_core::Effects {
                    scale: 500,
                    position: Some((x, 900)),
                    ..Default::default()
                },
                edit: katarina_core::EffectEdit::Motion,
                at: SeqFrame(0),
            })
            .unwrap();
    }
    project.set_playhead(SeqFrame(90));
    project
        .apply(EditCommand::ApplyTransition {
            kind: TransitionKind::CrossDissolve,
            at: SeqFrame(90),
            clips: Vec::new(),
        })
        .unwrap();
    let plan = project.render_plan().unwrap();
    // 전환 가운데(90): 두 상자가 각자 자리에서 반씩 보이고 V1이 나머지 반이다(어두워지지 않는다).
    let g = green_at(&fx, &plan, 90);
    let (left, right) = (g[90 * 320 + 80], g[90 * 320 + 240]);
    assert!((110..=140).contains(&left), "dark box halfway: {left}");
    assert!((135..=165).contains(&right), "grey box halfway: {right}");
    assert!(g[170 * 320 + 160] > 180, "V1 elsewhere: {}", g[170 * 320 + 160]);

    // 볼륨: A1 클립을 -6dB로 줄이면 0.5가 0.25가 된다.
    let a1 = project.sequence().unwrap().audio_tracks()[0].clips()[0].id;
    project
        .apply(EditCommand::SetEffects {
            clip: a1,
            effects: katarina_core::Effects {
                volume: -60,
                ..Default::default()
            },
            edit: katarina_core::EffectEdit::Volume,
            at: SeqFrame(0),
        })
        .unwrap();
    let sound = fx.audio(&project.render_plan().unwrap(), SeqFrame(0), 48_000);
    let level = sound[48_000];
    assert!((level - 0.2506).abs() < 0.003, "{level}");
}

/// `clip`의 `property` 시계를 켜고(0에서 지금 값) `at`에서 `effects`의 값으로 키프레임을 찍는다.
fn keyframe(
    project: &mut Project,
    clip: katarina_core::ClipId,
    property: katarina_core::Property,
    at: i64,
    effects: katarina_core::Effects,
) {
    project
        .apply(EditCommand::ToggleAnimation {
            clip,
            property,
            at: SeqFrame(0),
        })
        .unwrap();
    project
        .apply(EditCommand::SetEffects {
            clip,
            effects,
            edit: katarina_core::EffectEdit::Motion,
            at: SeqFrame(at),
        })
        .unwrap();
}

#[test]
fn keyframes_grow_turn_fade_and_quieten_clips_over_time() {
    let fx = Fixture::new();
    let (mut project, clip) = two_layers(&fx);
    // V2(30–90): 원본 0프레임에서 반 크기, 60프레임(시퀀스 90)에서 화면 가득.
    project
        .apply(EditCommand::SetEffects {
            clip,
            effects: katarina_core::Effects {
                scale: 500,
                ..Default::default()
            },
            edit: katarina_core::EffectEdit::Motion,
            at: SeqFrame(30),
        })
        .unwrap();
    project
        .apply(EditCommand::ToggleAnimation {
            clip,
            property: katarina_core::Property::Scale,
            at: SeqFrame(30),
        })
        .unwrap();
    project
        .apply(EditCommand::SetEffects {
            clip,
            effects: katarina_core::Effects::default(),
            edit: katarina_core::EffectEdit::Motion,
            at: SeqFrame(89),
        })
        .unwrap();
    let plan = project.render_plan().unwrap();
    // 가운데 줄에서 어두운 너비: 30에서 160, 60에서 (반쯤 지나) 약 240, 89에서 320.
    let width = |g: &[u8]| (0..320).filter(|x| g[90 * 320 + x] < 70).count();
    let (w30, w60, w89) = (
        width(&green_at(&fx, &plan, 30)),
        width(&green_at(&fx, &plan, 60)),
        width(&green_at(&fx, &plan, 89)),
    );
    assert!((156..=164).contains(&w30), "start {w30}");
    let mid = 160.0 + 160.0 * 30.0 / 59.0;
    assert!((f64::from(w60 as u32) - mid).abs() < 5.0, "middle {w60} vs {mid}");
    assert!(w89 >= 316, "end {w89}");
    // 재생처럼 이어서 디코딩해도 같다(프레임마다 커진다).
    let mut widths = Vec::new();
    for group in katarina_media::graph::group_segments(&plan.segments, 30, usize::MAX) {
        let raw = kit::run(&mut video_command(&fx.tools, &plan, &group, (320, 180)).unwrap());
        let frame = (320 * 180 * 4) as usize;
        widths.extend(
            raw.chunks_exact(frame)
                .map(|f| (0..320).filter(|x| f[(90 * 320 + x) * 4 + 1] < 70).count()),
        );
    }
    assert_eq!(widths.len(), 120);
    assert_eq!((widths[29], widths[90]), (0, 0), "V2 only shows from 30 to 90");
    assert!(
        widths[30..90].windows(2).all(|w| w[1] + 1 >= w[0]),
        "{:?}",
        &widths[30..90]
    );
    assert!((f64::from(widths[60] as u32) - mid).abs() < 5.0, "{}", widths[60]);

    // 불투명도: 화면 가득 크기로 두고 100%에서 0%로(원본 0→60).
    let (mut project, clip) = two_layers(&fx);
    keyframe(
        &mut project,
        clip,
        katarina_core::Property::Opacity,
        89,
        katarina_core::Effects {
            opacity: 0,
            ..Default::default()
        },
    );
    let plan = project.render_plan().unwrap();
    let centre = |at| green_at(&fx, &plan, at)[90 * 320 + 160];
    let (first, half, gone) = (centre(30), centre(60), centre(89));
    assert!(first < 70, "opaque at first: {first}");
    let want = 50.0 + 150.0 * 30.0 / 59.0;
    assert!((f64::from(half) - want).abs() < 8.0, "halfway {half} vs {want}");
    assert!(gone > 190, "transparent at last: {gone}");

    // 회전: 0°에서 90°로. 끝에서는 세로로 선다(가운데 아래는 어둡고 왼쪽 끝은 밝다).
    let (mut project, clip) = two_layers(&fx);
    keyframe(
        &mut project,
        clip,
        katarina_core::Property::Rotation,
        89,
        katarina_core::Effects {
            rotation: 900,
            ..Default::default()
        },
    );
    let g = green_at(&fx, &project.render_plan().unwrap(), 89);
    assert!(g[170 * 320 + 160] < 70 && g[90 * 320 + 20] > 180, "turned upright");

    // 볼륨: A1을 0dB에서 -6dB로(0→60). 가운데에서 약 -3dB.
    let mut project = Project::new();
    project.load_media(flat_clip(&fx, "light.mov", 200, 0.5));
    let a1 = project.sequence().unwrap().audio_tracks()[0].clips()[0].id;
    keyframe(
        &mut project,
        a1,
        katarina_core::Property::Volume,
        60,
        katarina_core::Effects {
            volume: -60,
            ..Default::default()
        },
    );
    let sound = fx.audio(&project.render_plan().unwrap(), SeqFrame(0), 48_000);
    let level = |frame: usize| sound[frame * 1600 * 2];
    assert!((level(0) - 0.5).abs() < 0.01, "{}", level(0));
    assert!((level(30) - 0.354).abs() < 0.01, "{}", level(30));
    assert!((level(90) - 0.2506).abs() < 0.01, "{}", level(90));
}

/// 계획의 모든 영상 구간을 묶음마다 디코딩한 프레임 번호.
fn all_frame_numbers(fx: &Fixture, plan: &RenderPlan) -> Vec<u32> {
    katarina_media::graph::group_segments(&plan.segments, 30, usize::MAX)
        .iter()
        .flat_map(|group| fx.frame_numbers(plan, group))
        .collect()
}

#[test]
fn speed_reverse_and_frame_holds_pick_the_right_frames_and_sounds() {
    let fx = Fixture::new();
    let info = fx.clip("clip.mp4", &ClipSpec::standard());
    let mut project = Project::new();
    project.load_media(info);
    let clip = project.sequence().unwrap().video_tracks()[0].clips()[0].id;
    let speed = |project: &mut Project, speed: u32, reverse: bool, keep_pitch: bool| {
        project
            .apply(EditCommand::SetSpeed {
                clips: vec![clip],
                speed,
                reverse,
                maintain_pitch: keep_pitch,
                ripple: false,
                duration: None,
            })
            .unwrap();
        project.render_plan().unwrap()
    };

    // 200%: 원본을 한 장 걸러 180장.
    let plan = speed(&mut project, 20_000, false, true);
    assert_eq!(all_frame_numbers(&fx, &plan), (0..360).step_by(2).collect::<Vec<u32>>());
    // 피치를 지키면 신호음의 높이는 그대로, 간격은 절반(0.25초).
    let bursts = kit::find_bursts(&kit::to_mono(&fx.audio(&plan, SeqFrame(0), 48_000)), 48_000);
    assert_eq!(
        bursts.iter().map(|b| b.index()).collect::<Vec<_>>(),
        (0..24).collect::<Vec<_>>()
    );
    // (atempo는 짧은 창을 겹쳐 잇기 때문에 시작이 몇 ms 흔들린다: 한 프레임 안.)
    assert!((bursts[4].onset as i64 - 48_000).abs() < 1_600, "{}", bursts[4].onset);
    // 지키지 않으면 높이가 두 배가 된다(400+100k Hz → 800+200k Hz).
    let plan = speed(&mut project, 20_000, false, false);
    let bursts = kit::find_bursts(&kit::to_mono(&fx.audio(&plan, SeqFrame(0), 48_000)), 48_000);
    assert_eq!(bursts[3].index(), 4 + 2 * 3, "{bursts:?}");

    // 50%: 한 장을 두 번씩, 720장.
    let plan = speed(&mut project, 5_000, false, true);
    let numbers = all_frame_numbers(&fx, &plan);
    assert_eq!(numbers.len(), 720);
    assert!(
        numbers
            .iter()
            .enumerate()
            .all(|(k, n)| (*n as i64 - k as i64 / 2).abs() <= 1),
        "{:?}",
        &numbers[..12]
    );
    assert_eq!(numbers[100], 50);

    // 역방향(나눠 읽는 경계 포함): 359부터 0까지.
    let plan = speed(&mut project, 10_000, true, false);
    assert_eq!(all_frame_numbers(&fx, &plan), (0..360).rev().collect::<Vec<u32>>());
    // 소리도 거꾸로: 마지막 신호음부터.
    let bursts = kit::find_bursts(&kit::to_mono(&fx.audio(&plan, SeqFrame(0), 48_000)), 48_000);
    assert_eq!(bursts.first().map(|b| b.index()), Some(23));
    assert_eq!(bursts.last().map(|b| b.index()), Some(0));
    // 멈춘 화면 한 장(정지 화면 디코딩)도 같은 자리를 읽는다.
    let still = plan.frame_at(SeqFrame(100)).unwrap();
    assert_eq!(fx.frame_numbers(&plan, &[still]), [259]);

    // 프레임 고정: 100에서 나누고 뒤쪽은 원본 100을 끝까지.
    let plan = speed(&mut project, 10_000, false, false);
    let _ = plan;
    project
        .apply(EditCommand::AddFrameHold {
            clips: vec![clip],
            at: SeqFrame(100),
        })
        .unwrap();
    let plan = project.render_plan().unwrap();
    let numbers = all_frame_numbers(&fx, &plan);
    assert_eq!(numbers.len(), 360);
    assert_eq!(&numbers[..100], (0..100).collect::<Vec<u32>>().as_slice());
    assert!(numbers[100..].iter().all(|n| *n == 100), "{:?}", &numbers[100..110]);
}

#[test]
fn a_nested_sequence_plays_its_own_edit_inside_another_sequence() {
    let fx = Fixture::new();
    let spec = ClipSpec::standard();
    let rate = spec.frame_rate();
    let mut project = Project::new();
    project.load_media(fx.clip("clip.mp4", &spec));
    let first = project.active_sequence().unwrap();
    // 첫 시퀀스: 원본의 100–160을 덜어 낸다(300프레임).
    for at in [100, 160] {
        project.apply(EditCommand::AddEdit { at: SeqFrame(at) }).unwrap();
    }
    let cut = project.sequence().unwrap().video_tracks()[0].clips()[1].id;
    project.apply(EditCommand::RippleDelete { clips: vec![cut] }).unwrap();

    let new_sequence = |project: &mut Project| {
        project
            .apply(EditCommand::NewSequence {
                name: String::new(),
                width: 320,
                height: 180,
                frame_rate: rate,
                sample_rate: 48_000,
            })
            .unwrap();
        project.active_sequence().unwrap()
    };
    // 원본(시퀀스)의 `[from, from + frames)`를 V1·A1의 처음에 놓는다.
    let place = |project: &mut Project, asset, from: i64, frames: i64| {
        let seq = project.sequence().unwrap();
        let (video, audio) = (seq.video_tracks()[0].id, seq.audio_tracks()[0].id);
        project
            .apply(EditCommand::Place {
                asset,
                source_in: rate.frame_to_tick(from),
                frames,
                at: SeqFrame(0),
                video: Some(katarina_core::PlaceTrack::Track(video)),
                audio: Some(katarina_core::PlaceTrack::Track(audio)),
                insert: false,
            })
            .unwrap();
    };

    // 새 시퀀스에 첫 시퀀스의 50–250을 놓으면 그 편집 결과가 보인다: 원본 50–100, 160–310.
    let second = new_sequence(&mut project);
    place(&mut project, first, 50, 200);
    let plan = project.render_plan().unwrap();
    let inside: Vec<u32> = (50..100).chain(160..310).collect();
    assert_eq!(all_frame_numbers(&fx, &plan), inside);
    // 가운데부터 읽거나 한 장만 읽어도 같은 자리다.
    let from_middle = fx.frame_numbers(&plan, &plan.tail_from(SeqFrame(120)));
    assert_eq!(from_middle, inside[120..]);
    let still = plan.frame_at(SeqFrame(60)).unwrap();
    assert_eq!(fx.frame_numbers(&plan, &[still]), [170]);
    // 소리도 편집 결과다: 신호음 4–6(원본 60, 75, 90)과 11–20(원본 165…300).
    let sound = fx.audio(&plan, SeqFrame(0), 48_000);
    assert_eq!(sound.len(), 200 * 1600 * 2);
    let bursts = kit::find_bursts(&kit::to_mono(&sound), 48_000);
    let heard: Vec<i64> = bursts.iter().map(|b| b.index()).collect();
    assert_eq!(heard, (4..7).chain(11..21).collect::<Vec<i64>>());
    assert!((bursts[0].onset as i64 - 10 * 1600).abs() <= 8, "{:?}", bursts[0]);
    assert!((bursts[3].onset as i64 - 55 * 1600).abs() <= 8, "{:?}", bursts[3]);

    // 중첩 클립의 속도를 바꾸면 그 결과를 한 장 걸러 읽는다.
    let nested = project.sequence().unwrap().video_tracks()[0].clips()[0].id;
    let speed = |project: &mut Project, speed| {
        project
            .apply(EditCommand::SetSpeed {
                clips: vec![nested],
                speed,
                reverse: false,
                maintain_pitch: false,
                ripple: false,
                duration: None,
            })
            .unwrap()
    };
    speed(&mut project, 20_000);
    let plan = project.render_plan().unwrap();
    let every_other: Vec<u32> = inside.iter().copied().step_by(2).collect();
    assert_eq!(all_frame_numbers(&fx, &plan), every_other);
    speed(&mut project, 10_000);

    // 시퀀스를 품은 시퀀스를 또 놓아도 같다(두 번째 시퀀스의 10–60).
    new_sequence(&mut project);
    place(&mut project, second, 10, 50);
    let plan = project.render_plan().unwrap();
    assert_eq!(all_frame_numbers(&fx, &plan), inside[10..60]);
    let sound = fx.audio(&plan, SeqFrame(0), 48_000);
    let bursts = kit::find_bursts(&kit::to_mono(&sound), 48_000);
    let heard: Vec<i64> = bursts.iter().map(|b| b.index()).collect();
    // 원본 60(신호음 4)이 바로 처음이다.
    assert_eq!(heard, [4, 5, 6, 11], "{bursts:?}");
    assert!((bursts[3].onset as i64 - 45 * 1600).abs() <= 8, "{:?}", bursts[3]);
}

#[test]
fn a_nested_sequence_is_scaled_and_placed_like_any_clip() {
    let fx = Fixture::new();
    // 밝은 영상(V1, 0–120) 위 V2의 30–90에 어두운 영상. 어두운 클립을 중첩한다.
    let (mut project, clip) = two_layers(&fx);
    project
        .apply(EditCommand::Nest {
            clips: vec![clip],
            name: String::new(),
        })
        .unwrap();
    let nested = project.sequence().unwrap().video_tracks()[1].clips()[0].clone();
    assert_eq!((nested.start, nested.frames), (SeqFrame(30), 60));
    assert!(project.render_plan().unwrap().nest(nested.asset).is_some());
    let px = |g: &[u8], x: usize, y: usize| g[y * 320 + x];

    // 그대로면 화면을 다 가린다.
    let g = green_at(&fx, &project.render_plan().unwrap(), 60);
    assert!(px(&g, 160, 90) < 70 && px(&g, 10, 10) < 70);
    // 반 크기로 줄이면 가운데 상자(x 80–240, y 45–135)만 어둡고 둘레는 아래 트랙이 보인다.
    project
        .apply(EditCommand::SetEffects {
            clip: nested.id,
            effects: katarina_core::Effects {
                scale: 500,
                ..Default::default()
            },
            edit: katarina_core::EffectEdit::Motion,
            at: SeqFrame(30),
        })
        .unwrap();
    let plan = project.render_plan().unwrap();
    let g = green_at(&fx, &plan, 60);
    assert!(px(&g, 160, 90) < 70 && px(&g, 90, 55) < 70, "inside the box");
    assert!(px(&g, 60, 90) > 180 && px(&g, 160, 30) > 180, "around the box");
    // 중첩 클립 밖은 아래 트랙만 보인다.
    let g = green_at(&fx, &plan, 10);
    assert!(px(&g, 160, 90) > 180);
}

#[test]
fn empty_parts_of_a_nested_sequence_show_the_track_below() {
    let fx = Fixture::new();
    // 밝은 영상(V1, 0–120) 위 V2의 30–90에 어두운 영상을 반 크기로 놓고, 그 클립을 중첩한다.
    let (mut project, clip) = two_layers(&fx);
    project
        .apply(EditCommand::SetEffects {
            clip,
            effects: katarina_core::Effects {
                scale: 500,
                ..Default::default()
            },
            edit: katarina_core::EffectEdit::Motion,
            at: SeqFrame(30),
        })
        .unwrap();
    project
        .apply(EditCommand::Nest {
            clips: vec![clip],
            name: String::new(),
        })
        .unwrap();
    let nested = project.sequence().unwrap().video_tracks()[1].clips()[0].clone();
    assert_eq!(nested.effects, katarina_core::Effects::default());
    let plan = project.render_plan().unwrap();
    assert!(plan.nest(nested.asset).unwrap().transparent);
    assert!(
        plan.asset(nested.asset)
            .unwrap()
            .info
            .video
            .as_ref()
            .unwrap()
            .has_alpha()
    );
    let px = |g: &[u8], x: usize, y: usize| g[y * 320 + x];

    // 안 시퀀스의 상자(x 80–240, y 45–135)만 어둡고, 그 둘레의 빈 곳으로 아래 트랙이 비친다.
    let g = green_at(&fx, &plan, 60);
    assert!(px(&g, 160, 90) < 70 && px(&g, 90, 55) < 70, "inside the box");
    assert!(px(&g, 40, 90) > 180 && px(&g, 160, 20) > 180, "around the box");

    // 중첩 클립을 반으로 줄이면 상자도 반이 된다(x 120–200, y 67–112).
    project
        .apply(EditCommand::SetEffects {
            clip: nested.id,
            effects: katarina_core::Effects {
                scale: 500,
                ..Default::default()
            },
            edit: katarina_core::EffectEdit::Motion,
            at: SeqFrame(30),
        })
        .unwrap();
    let g = green_at(&fx, &project.render_plan().unwrap(), 60);
    assert!(px(&g, 160, 90) < 70, "inside the small box");
    assert!(px(&g, 100, 90) > 180 && px(&g, 160, 55) > 180, "around the small box");

    // 그 시퀀스를 직접 보면 빈 곳은 검정이다.
    let alone = project.sequence_plan(nested.asset).unwrap();
    assert!(!alone.transparent);
    let g = green_at(&fx, &alone, 10);
    assert!((35..70).contains(&px(&g, 160, 90)), "the box: {}", px(&g, 160, 90));
    assert!(px(&g, 40, 90) < 30, "black around it: {}", px(&g, 40, 90));

    // 안 시퀀스의 클립 사이가 비어 있으면 그 동안에도 아래 트랙이 보인다: V2의 30–90과 100–110을 함께 중첩.
    let (mut project, clip) = two_layers(&fx);
    let (dark, v2) = (project.assets()[1].id, project.sequence().unwrap().video_tracks()[1].id);
    project
        .apply(EditCommand::Place {
            asset: dark,
            source_in: katarina_core::Tick(0),
            frames: 10,
            at: SeqFrame(100),
            video: Some(katarina_core::PlaceTrack::Track(v2)),
            audio: None,
            insert: false,
        })
        .unwrap();
    let second = project.sequence().unwrap().video_tracks()[1].clips()[1].id;
    project
        .apply(EditCommand::Nest {
            clips: vec![clip, second],
            name: String::new(),
        })
        .unwrap();
    let nested = project.sequence().unwrap().video_tracks()[1].clips()[0].clone();
    assert_eq!((nested.start, nested.frames), (SeqFrame(30), 80));
    let plan = project.render_plan().unwrap();
    let shown = |at| px(&green_at(&fx, &plan, at), 160, 90);
    assert!(shown(60) < 70 && shown(105) < 70, "the nested clips");
    assert!(shown(95) > 180, "the gap between them: {}", shown(95));
    // 처음부터 이어서 읽어도 장 수가 맞다.
    let whole = katarina_media::graph::group_segments(&plan.segments, 30, usize::MAX);
    let frames: usize = whole
        .iter()
        .map(|group| {
            let raw = kit::run(&mut video_command(&fx.tools, &plan, group, (320, 180)).unwrap());
            raw.len() / (320 * 180 * 4)
        })
        .sum();
    assert_eq!(frames, 120);
}

/// 왼쪽 반은 밝고(200) 오른쪽 반은 어두운(50) 4초 영상. 소리는 `level`의 직류.
fn split_clip(fx: &Fixture, name: &str) -> MediaInfo {
    let path = fx.derive(
        name,
        &[
            "-f",
            "lavfi",
            "-i",
            "color=c=0xC8C8C8:s=320x180:r=30:d=4,drawbox=x=160:y=0:w=160:h=180:color=0x323232:t=fill",
            "-f",
            "lavfi",
            "-i",
            "aevalsrc=0.5|0.5:s=48000:d=4",
            "-c:v",
            "libx264",
            "-qp",
            "0",
            "-pix_fmt",
            "yuv444p",
            "-c:a",
            "pcm_s16le",
        ],
    );
    probe(&fx.tools, &path).unwrap()
}

/// V1·A1의 첫 클립에 효과를 하나 적용하고 값을 정한 계획.
fn with_fx(project: &mut Project, kind: katarina_core::FxKind, values: &[i32]) -> RenderPlan {
    let seq = project.sequence().unwrap();
    let track = match kind.track() {
        katarina_core::TrackKind::Video => &seq.video_tracks()[0],
        katarina_core::TrackKind::Audio => &seq.audio_tracks()[0],
    };
    let clip = track.clips()[0].clone();
    project
        .apply(EditCommand::ApplyFx {
            clips: vec![clip.id],
            kind,
        })
        .unwrap();
    if !values.is_empty() {
        project
            .apply(EditCommand::SetFx {
                clip: clip.id,
                index: clip.fx.len(),
                values: values.to_vec(),
                reset: false,
                at: katarina_core::SeqFrame(0),
            })
            .unwrap();
    }
    project.render_plan().unwrap()
}

#[test]
fn video_effects_change_the_picture() {
    use katarina_core::FxKind;
    let fx = Fixture::new();
    let fresh = || {
        let mut project = Project::new();
        project.load_media(split_clip(&fx, "split.mov"));
        project
    };
    let px = |g: &[u8], x: usize, y: usize| g[y * 320 + x];
    let (light, dark) = (|v: u8| v > 180, |v: u8| v < 70);

    // 효과가 없으면 왼쪽이 밝고 오른쪽이 어둡다.
    let g = green_at(&fx, &fresh().render_plan().unwrap(), 10);
    assert!(light(px(&g, 40, 90)) && dark(px(&g, 280, 90)));

    // 가로로 뒤집기: 왼쪽이 어둡다.
    let mut p = fresh();
    let g = green_at(&fx, &with_fx(&mut p, FxKind::HorizontalFlip, &[]), 10);
    assert!(dark(px(&g, 40, 90)) && light(px(&g, 280, 90)), "flipped");
    // 같은 효과를 다시 적용하면 하나 더 쌓여 원래대로 돌아온다.
    let g = green_at(&fx, &with_fx(&mut p, FxKind::HorizontalFlip, &[]), 10);
    assert!(light(px(&g, 40, 90)) && dark(px(&g, 280, 90)), "flipped twice");
    // fx 단추로 하나를 끄면 다시 뒤집힌다.
    let clip = p.sequence().unwrap().video_tracks()[0].clips()[0].id;
    p.apply(EditCommand::ToggleFx { clip, index: 0 }).unwrap();
    let g = green_at(&fx, &p.render_plan().unwrap(), 10);
    assert!(dark(px(&g, 40, 90)), "one of the two is off");

    // 반전: 밝은 곳(200)이 어두워진다(55).
    let mut p = fresh();
    let g = green_at(&fx, &with_fx(&mut p, FxKind::Invert, &[]), 10);
    assert!((45..65).contains(&px(&g, 40, 90)), "inverted {}", px(&g, 40, 90));

    // 명도 +50: 200 → 약 250.
    let mut p = fresh();
    let g = green_at(&fx, &with_fx(&mut p, FxKind::BrightnessContrast, &[500, 0]), 10);
    assert!(px(&g, 40, 90) > 240, "brighter {}", px(&g, 40, 90));

    // 자르기 왼쪽 50%: 왼쪽 반이 투명해져 검은 바탕이 보인다.
    let mut p = fresh();
    let g = green_at(&fx, &with_fx(&mut p, FxKind::Crop, &[500, 0, 0, 0]), 10);
    assert!(
        px(&g, 40, 90) < 10 && dark(px(&g, 280, 90)),
        "cropped {}",
        px(&g, 40, 90)
    );

    // 가우시안 흐림: 경계(x 160) 근처가 중간 밝기가 된다.
    let mut p = fresh();
    let g = green_at(&fx, &with_fx(&mut p, FxKind::GaussianBlur, &[200, 0, 0]), 10);
    let edge = px(&g, 158, 90);
    assert!((80..170).contains(&edge), "blurred edge {edge}");
    assert!(light(px(&g, 40, 90)) && dark(px(&g, 280, 90)), "far from the edge");

    // 흑백 위에 색조(검정 → 파랑, 흰색 → 노랑): 밝은 곳의 초록이 남고, 어두운 곳은 거의 파랗다.
    let mut p = fresh();
    with_fx(&mut p, FxKind::BlackAndWhite, &[]);
    let plan = with_fx(&mut p, FxKind::Tint, &[0x0000FF, 0xFFFF00, 1000]);
    let g = green_at(&fx, &plan, 10);
    assert!(px(&g, 40, 90) > 150 && px(&g, 280, 90) < 80);

    // 비네트(기본값: 양 −50): 모서리가 어두워지고 가운데는 그대로다.
    let mut p = fresh();
    let g = green_at(&fx, &with_fx(&mut p, FxKind::Vignette, &[]), 10);
    assert!(
        px(&g, 1, 1) < 150 && light(px(&g, 120, 90)),
        "vignette {} {}",
        px(&g, 1, 1),
        px(&g, 120, 90)
    );

    // 모자이크 가로 1블록: 한 줄이 모두 같은 색이다(가운데 하나를 고른다).
    let mut p = fresh();
    let g = green_at(&fx, &with_fx(&mut p, FxKind::Mosaic, &[1, 10, 0, 0]), 10);
    assert_eq!(px(&g, 10, 90), px(&g, 310, 90), "one block across");

    // 레벨: 입력 흰색 200이면 밝은 곳(200)이 255가 된다. 감마 2.0: 200 → 약 157.
    let mut p = fresh();
    let g = green_at(&fx, &with_fx(&mut p, FxKind::Levels, &[0, 200, 0, 255, 100]), 10);
    assert!(px(&g, 40, 90) > 248, "levels {}", px(&g, 40, 90));
    let mut p = fresh();
    let g = green_at(&fx, &with_fx(&mut p, FxKind::GammaCorrection, &[20]), 10);
    assert!((150..165).contains(&px(&g, 40, 90)), "gamma {}", px(&g, 40, 90));

    // 포스터화 레벨 2: 밝은 곳은 255, 어두운 곳은 0.
    let mut p = fresh();
    let g = green_at(&fx, &with_fx(&mut p, FxKind::Posterize, &[2]), 10);
    assert!(px(&g, 40, 90) > 248 && px(&g, 280, 90) < 8, "posterized");

    // 루마 키(임계값 50%, 차단 40%): 어두운 곳(20%)이 투명해져 검은 바탕이 보이고 밝은 곳은 남는다.
    let mut p = fresh();
    let g = green_at(&fx, &with_fx(&mut p, FxKind::LumaKey, &[500, 400, 0]), 10);
    assert!(
        light(px(&g, 40, 90)) && px(&g, 280, 90) < 10,
        "luma key {}",
        px(&g, 280, 90)
    );

    // 반전을 원본과 50% 섞으면 가운데 회색이 된다.
    let mut p = fresh();
    let g = green_at(&fx, &with_fx(&mut p, FxKind::Invert, &[0, 500]), 10);
    assert!((115..140).contains(&px(&g, 40, 90)), "half inverted {}", px(&g, 40, 90));

    // 노이즈 100%: 고르던 밝은 곳이 들쭉날쭉해진다.
    let mut p = fresh();
    let g = green_at(&fx, &with_fx(&mut p, FxKind::Noise, &[1000, 1, 1, 1]), 10);
    let row: Vec<u8> = (20..140).map(|x| px(&g, x, 90)).collect();
    let (lo, hi) = (row.iter().min().unwrap(), row.iter().max().unwrap());
    assert!(hi - lo > 100, "noise spread {lo}–{hi}");

    // 선명하게: 경계 바로 옆의 밝은 쪽이 더 밝아진다.
    let mut p = fresh();
    let g = green_at(&fx, &with_fx(&mut p, FxKind::Sharpen, &[200]), 10);
    assert!(px(&g, 158, 90) > 215, "sharpened edge {}", px(&g, 158, 90));

    // 자르기 왼쪽 25%에 가장자리 페더 20픽셀: 잘린 곳 바로 안쪽이 반쯤 투명하다. 확대/축소면 남은 부분이 화면을 채운다.
    let mut p = fresh();
    let g = green_at(&fx, &with_fx(&mut p, FxKind::Crop, &[250, 0, 0, 0, 0, 20]), 10);
    assert!(px(&g, 70, 90) < 10, "cut off");
    assert!((60..150).contains(&px(&g, 90, 90)), "feathered {}", px(&g, 90, 90));
    assert!(light(px(&g, 140, 90)), "inside");
    let mut p = fresh();
    let g = green_at(&fx, &with_fx(&mut p, FxKind::Crop, &[500, 0, 0, 0, 1, 0]), 10);
    assert!(
        dark(px(&g, 40, 90)) && dark(px(&g, 280, 90)),
        "zoomed into the dark half"
    );

    // 그림자 효과: 왼쪽 반을 자르고 흰 그림자를 왼쪽으로 20픽셀: 잘린 가장자리 바로 왼쪽이 반쯤 밝다.
    let mut p = fresh();
    with_fx(&mut p, FxKind::Crop, &[500, 0, 0, 0, 0, 0]);
    let g = green_at(
        &fx,
        &with_fx(&mut p, FxKind::DropShadow, &[0xFFFFFF, 500, 2700, 200, 0, 0]),
        10,
    );
    assert!((100..160).contains(&px(&g, 150, 90)), "shadow {}", px(&g, 150, 90));
    assert!(px(&g, 120, 90) < 10 && dark(px(&g, 280, 90)), "beside the shadow");

    // 렌즈 왜곡(곡률 −50): 모서리가 그림 밖을 읽어 투명해진다(검은 바탕).
    let mut p = fresh();
    let g = green_at(&fx, &with_fx(&mut p, FxKind::LensDistortion, &[-500, 0, 0]), 10);
    assert!(px(&g, 1, 1) < 10 && light(px(&g, 100, 90)), "lens {}", px(&g, 1, 1));

    // 카메라 흐림: 경계가 번진다.
    let mut p = fresh();
    let g = green_at(&fx, &with_fx(&mut p, FxKind::CameraBlur, &[500]), 10);
    assert!((80..170).contains(&px(&g, 158, 90)), "camera blur {}", px(&g, 158, 90));

    // 가장자리 페더 50: 가장자리는 투명하고 가운데는 그대로다.
    let mut p = fresh();
    let g = green_at(&fx, &with_fx(&mut p, FxKind::EdgeFeather, &[50]), 10);
    assert!(
        px(&g, 0, 90) < 10 && light(px(&g, 100, 90)),
        "edge feather {}",
        px(&g, 0, 90)
    );

    // 선형 닦아내기 50%(90°): 왼쪽 반이 사라진다.
    let mut p = fresh();
    let g = green_at(&fx, &with_fx(&mut p, FxKind::LinearWipe, &[500, 900, 0]), 10);
    assert!(px(&g, 40, 90) < 10 && dark(px(&g, 280, 90)), "wiped {}", px(&g, 40, 90));

    // 효과는 겹쳐 그리는 층(반 크기)에도 듣는다: 반으로 줄인 그림의 왼쪽(x 80–160)이 어둡다.
    let mut p = fresh();
    with_fx(&mut p, FxKind::HorizontalFlip, &[]);
    p.apply(EditCommand::SetEffects {
        clip: p.sequence().unwrap().video_tracks()[0].clips()[0].id,
        effects: katarina_core::Effects {
            scale: 500,
            ..Default::default()
        },
        edit: katarina_core::EffectEdit::Motion,
        at: SeqFrame(0),
    })
    .unwrap();
    let g = green_at(&fx, &p.render_plan().unwrap(), 10);
    assert!(dark(px(&g, 100, 90)) && light(px(&g, 220, 90)), "flipped and scaled");
}

#[test]
fn audio_effects_change_the_sound() {
    use katarina_core::FxKind;
    let fx = Fixture::new();
    let level = |plan: &RenderPlan| {
        let sound = fx.audio(plan, SeqFrame(0), 48_000);
        // 1–3초의 평균(필터가 자리 잡은 뒤).
        let middle = &sound[48_000 * 2..48_000 * 6];
        middle.iter().map(|v| v.abs()).sum::<f32>() / middle.len() as f32
    };
    let fresh = || {
        let mut project = Project::new();
        project.load_media(split_clip(&fx, "split.mov"));
        project
    };
    assert!((level(&fresh().render_plan().unwrap()) - 0.5).abs() < 0.01);
    // 하이패스는 직류를 없앤다.
    let mut p = fresh();
    let quiet = level(&with_fx(&mut p, FxKind::Highpass, &[]));
    assert!(quiet < 0.01, "high-passed {quiet}");
    // 로우패스는 직류를 그대로 둔다.
    let mut p = fresh();
    let kept = level(&with_fx(&mut p, FxKind::Lowpass, &[]));
    assert!((kept - 0.5).abs() < 0.02, "low-passed {kept}");
    // 증폭 −6dB: 반.
    let mut p = fresh();
    let half = level(&with_fx(&mut p, FxKind::Amplify, &[-60]));
    assert!((half - 0.25).abs() < 0.01, "amplified {half}");
    // 음소거(처음에는 꺼져 있다).
    let mut p = fresh();
    assert!((level(&with_fx(&mut p, FxKind::Mute, &[])) - 0.5).abs() < 0.01);
    let mut p = fresh();
    assert!(level(&with_fx(&mut p, FxKind::Mute, &[1])) < 0.001);
    // 채널 볼륨 왼쪽 −96dB, 밸런스 +100: 왼쪽만 조용하다.
    let sides = |plan: &RenderPlan| {
        let sound = fx.audio(plan, SeqFrame(0), 48_000);
        let middle = &sound[48_000 * 2..48_000 * 6];
        let side =
            |c: usize| middle.iter().skip(c).step_by(2).map(|v| v.abs()).sum::<f32>() / (middle.len() / 2) as f32;
        (side(0), side(1))
    };
    for (kind, values) in [(FxKind::ChannelVolume, vec![-960, 0]), (FxKind::Balance, vec![1000])] {
        let mut p = fresh();
        let (left, right) = sides(&with_fx(&mut p, kind, &values));
        assert!(left < 0.01 && (right - 0.5).abs() < 0.01, "{kind:?}: {left} {right}");
    }
    // 다른 효과들도 소리를 낸다(필터가 받아들여지는지).
    for kind in [
        FxKind::DynamicsProcessing,
        FxKind::HardLimiter,
        FxKind::Delay,
        FxKind::Bandpass,
        FxKind::Bass,
        FxKind::Treble,
        FxKind::SimpleNotch,
        FxKind::SimpleEq,
        FxKind::FillLeft,
        FxKind::FillRight,
        FxKind::SwapChannels,
        FxKind::InvertAudio,
        FxKind::StereoWidth,
        FxKind::ChannelMixer,
        FxKind::StereoExpander,
        FxKind::MultitapDelay,
        FxKind::GraphicEq10,
        FxKind::Flanger,
        FxKind::DeHummer,
        FxKind::DeNoise,
        FxKind::PitchShifter,
    ] {
        let mut p = fresh();
        let plan = with_fx(&mut p, kind, &[]);
        let sound = fx.audio(&plan, SeqFrame(0), 48_000);
        assert_eq!(sound.len(), 4 * 48_000 * 2, "{kind:?}");
    }

    // 효과를 지우면 원래대로.
    let mut p = fresh();
    with_fx(&mut p, FxKind::Highpass, &[]);
    let clip = p.sequence().unwrap().audio_tracks()[0].clips()[0].id;
    p.apply(EditCommand::RemoveFx { clip, index: 0 }).unwrap();
    assert!((level(&p.render_plan().unwrap()) - 0.5).abs() < 0.01);
}

#[test]
fn sound_effects_hear_the_clip_before_where_playback_starts() {
    use katarina_core::FxKind;
    let fx = Fixture::new();
    let mut project = Project::new();
    project.load_media(fx.clip("clip.mp4", &ClipSpec::standard()));
    let clip = project.sequence().unwrap().audio_tracks()[0].clips()[0].id;
    project
        .apply(EditCommand::ApplyFx {
            clips: vec![clip],
            kind: FxKind::Delay,
        })
        .unwrap();
    // 지연 0.25초, 피드백 50%, 믹스 50%.
    project
        .apply(EditCommand::SetFx {
            clip,
            index: 0,
            values: vec![25, 500, 500],
            reset: false,
            at: katarina_core::SeqFrame(0),
        })
        .unwrap();
    let plan = project.render_plan().unwrap();
    // 100에서 재생을 시작해도 처음부터 들은 것과 같다(앞의 신호음이 메아리로 남는다).
    let whole = fx.audio(&plan, SeqFrame(0), 48_000);
    let late = fx.audio(&plan, SeqFrame(100), 48_000);
    let from = 100 * 1600 * 2;
    let worst = late
        .iter()
        .zip(&whole[from..])
        .take(48_000 * 2)
        .map(|(a, b)| (a - b).abs())
        .fold(0.0f32, f32::max);
    assert!(worst < 0.02, "late start differs by {worst}");

    // 컷의 크로스페이드 안에서 시작해도 같다(나가는 클립의 효과가 앞부분을 듣는다).
    project.apply(EditCommand::AddEdit { at: SeqFrame(180) }).unwrap();
    project
        .apply(EditCommand::ApplyTransition {
            kind: TransitionKind::ConstantPower,
            at: SeqFrame(180),
            clips: Vec::new(),
        })
        .unwrap();
    let plan = project.render_plan().unwrap();
    assert!(plan.audio[0].segments.iter().any(|s| s.mix.is_some()));
    let whole = fx.audio(&plan, SeqFrame(0), 48_000);
    let late = fx.audio(&plan, SeqFrame(185), 48_000);
    let from = 185 * 1600 * 2;
    let worst = late
        .iter()
        .zip(&whole[from..])
        .take(1600 * 2 * 20)
        .map(|(a, b)| (a - b).abs())
        .fold(0.0f32, f32::max);
    assert!(worst < 0.02, "start inside the crossfade differs by {worst}");

    // 피치 시프터 +12: 길이와 자리는 그대로 높이만 두 배다.
    let mut project = Project::new();
    project.load_media(fx.clip("clip2.mp4", &ClipSpec::standard()));
    let clip = project.sequence().unwrap().audio_tracks()[0].clips()[0].id;
    project
        .apply(EditCommand::ApplyFx {
            clips: vec![clip],
            kind: FxKind::PitchShifter,
        })
        .unwrap();
    project
        .apply(EditCommand::SetFx {
            clip,
            index: 0,
            values: vec![12, 0],
            reset: false,
            at: katarina_core::SeqFrame(0),
        })
        .unwrap();
    let sound = fx.audio(&project.render_plan().unwrap(), SeqFrame(0), 48_000);
    assert_eq!(sound.len(), 12 * 48_000 * 2);
    // (음높이를 바꾸며 신호음 앞뒤가 조금 흐트러지므로 온전한 신호음만 본다.)
    let bursts: Vec<_> = kit::find_bursts(&kit::to_mono(&sound), 48_000)
        .into_iter()
        .filter(|b| b.len > 2000)
        .collect();
    assert_eq!(bursts[3].index(), 4 + 2 * 3, "{bursts:?}");
    assert!((bursts[3].onset as i64 - 3 * 24_000).abs() < 2_400, "{:?}", bursts[3]);
}

#[test]
fn color_grading_is_baked_into_lookup_tables_and_filters() {
    use katarina_core::{Extra, FxKind, grading as g};
    let fx = Fixture::new();
    let mut project = Project::new();
    project.load_media(split_clip(&fx, "split.mov"));
    let clip = project.sequence().unwrap().video_tracks()[0].clips()[0].id;
    project
        .apply(EditCommand::ApplyFx {
            clips: vec![clip],
            kind: FxKind::ColorGrading,
        })
        .unwrap();
    let set = |project: &mut Project, param: usize, value: i32| {
        let mut values = project.sequence().unwrap().clip(clip).unwrap().1.fx[0].values.clone();
        values[param] = value;
        project
            .apply(EditCommand::SetFx {
                clip,
                index: 0,
                values,
                reset: false,
                at: katarina_core::SeqFrame(0),
            })
            .unwrap();
        project.render_plan().unwrap()
    };
    let extra = |project: &mut Project, param: usize, extra: Option<Extra>| {
        project
            .apply(EditCommand::SetFxExtra {
                clip,
                index: 0,
                param,
                extra,
            })
            .unwrap();
        project.render_plan().unwrap()
    };
    let px = |g: &[u8], x: usize, y: usize| g[y * 320 + x];

    // 아무것도 바꾸지 않으면 그대로다.
    let g0 = green_at(&fx, &project.render_plan().unwrap(), 10);
    assert!((px(&g0, 40, 90) as i32 - 200).abs() <= 2 && (px(&g0, 280, 90) as i32 - 50).abs() <= 2);

    // 노출 +1: 선형으로 두 배(밝은 곳 200은 넘쳐 255, 어두운 곳 50은 약 71).
    let plan = set(&mut project, g::EXPOSURE, 10);
    let g1 = green_at(&fx, &plan, 10);
    assert!(px(&g1, 40, 90) >= 252, "exposure light {}", px(&g1, 40, 90));
    assert!(
        (px(&g1, 280, 90) as i32 - 71).abs() <= 3,
        "exposure dark {}",
        px(&g1, 280, 90)
    );
    set(&mut project, g::EXPOSURE, 0);

    // 루마 곡선 0.2 → 0.6: 어두운 곳(약 0.196)이 밝아진다.
    let plan = extra(
        &mut project,
        g::CURVE_LUMA,
        Some(Extra::Curve(vec![(0, 0), (2000, 6000), (10_000, 10_000)])),
    );
    let g2 = green_at(&fx, &plan, 10);
    assert!(px(&g2, 280, 90) > 140, "curve {}", px(&g2, 280, 90));
    extra(&mut project, g::CURVE_LUMA, None);

    // 비네트 −5: 모서리가 어두워지고 가운데는 그대로다.
    let plan = set(&mut project, g::VIGNETTE_AMOUNT, -50);
    let g3 = green_at(&fx, &plan, 10);
    assert!(
        px(&g3, 1, 1) < 100 && (px(&g3, 120, 90) as i32 - 200).abs() <= 3,
        "vignette {}",
        px(&g3, 1, 1)
    );
    set(&mut project, g::VIGNETTE_AMOUNT, 0);

    // 룩 LUT 파일(반전): 밝은 곳 200 → 55.
    let mut text = String::from("LUT_3D_SIZE 2\n");
    for b in 0..2 {
        for gg in 0..2 {
            for r in 0..2 {
                text.push_str(&format!("{} {} {}\n", 1 - r, 1 - gg, 1 - b));
            }
        }
    }
    let plan = extra(
        &mut project,
        g::LOOK_LUT,
        Some(Extra::Lut {
            name: "invert.cube".into(),
            text,
        }),
    );
    let g4 = green_at(&fx, &plan, 10);
    assert!((px(&g4, 40, 90) as i32 - 55).abs() <= 3, "look lut {}", px(&g4, 40, 90));
    extra(&mut project, g::LOOK_LUT, None);

    // HSL 보조(회색은 채도가 없어 키 밖이다) + 흐림 + 선명하게: 필터가 받아들여지고 그림 크기가 그대로다.
    set(&mut project, g::HSL_ON, 1);
    set(&mut project, g::HSL_BLUR, 300);
    let plan = set(&mut project, g::SHARPEN, 500);
    let g5 = green_at(&fx, &plan, 10);
    assert!(
        (px(&g5, 40, 90) as i32 - 200).abs() <= 4,
        "untouched by the key {}",
        px(&g5, 40, 90)
    );
    assert!(px(&g5, 158, 90) > 205, "sharpened edge {}", px(&g5, 158, 90));
}

/// 왼쪽 반은 `left`, 오른쪽 반은 `right`(0xRRGGBB)인 4초 영상(320×180). 소리는 0.5의 직류.
fn two_colour_clip(fx: &Fixture, name: &str, left: u32, right: u32) -> MediaInfo {
    let path = fx.derive(
        name,
        &[
            "-f",
            "lavfi",
            "-i",
            &format!(
                "color=c=0x{left:06X}:s=320x180:r=30:d=4,drawbox=x=160:y=0:w=160:h=180:color=0x{right:06X}:t=fill"
            ),
            "-f",
            "lavfi",
            "-i",
            "aevalsrc=0.5|0.5:s=48000:d=4",
            "-c:v",
            "libx264",
            "-qp",
            "0",
            "-pix_fmt",
            "yuv444p",
            "-c:a",
            "pcm_s16le",
        ],
    );
    probe(&fx.tools, &path).unwrap()
}

/// 계획의 `at` 한 장(320×180, 검은 바탕에 얹은 것)의 RGBA.
fn rgba_at(fx: &Fixture, plan: &RenderPlan, at: i64) -> Vec<[u8; 4]> {
    let segment = plan.frame_at(SeqFrame(at)).unwrap();
    let raw = kit::run(&mut video_command(&fx.tools, plan, &[segment], (320, 180)).unwrap());
    raw.as_chunks::<4>().0.to_vec()
}

/// 효과 하나를 기본값으로 적용한 뒤 `values`를 정한다(비어 있으면 기본값 그대로).
fn fresh_with(info: &MediaInfo, kind: katarina_core::FxKind, values: &[i32]) -> RenderPlan {
    let mut project = Project::new();
    project.load_media(info.clone());
    with_fx(&mut project, kind, values)
}

#[test]
fn ultra_key_keys_out_the_screen_colour() {
    use katarina_core::FxKind;
    let fx = Fixture::new();
    // 왼쪽은 키 색(기본 0x00CC33), 오른쪽은 회색.
    let info = two_colour_clip(&fx, "green.mov", 0x00CC33, 0x808080);
    let at = |g: &[[u8; 4]], x: usize| g[90 * 320 + x];
    let defaults = katarina_core::Fx::new(FxKind::UltraKey).values;
    let with = |changes: &[(usize, i32)]| {
        let mut values = defaults.clone();
        for (i, v) in changes {
            values[*i] = *v;
        }
        values
    };

    // 합성: 키 색은 투명해져 검은 바탕이 보이고, 회색은 그대로다.
    let g = rgba_at(&fx, &fresh_with(&info, FxKind::UltraKey, &[]), 10);
    assert!(at(&g, 40).iter().take(3).all(|v| *v < 8), "keyed {:?}", at(&g, 40));
    let grey = at(&g, 280);
    assert!(
        grey.iter().take(3).all(|v| (*v as i32 - 128).abs() <= 3),
        "kept {grey:?}"
    );

    // 알파 채널: 매트를 회색으로 보인다(키 색은 검정, 회색은 흰색).
    let g = rgba_at(&fx, &fresh_with(&info, FxKind::UltraKey, &with(&[(1, 1)])), 10);
    assert!(
        at(&g, 40)[1] < 8 && at(&g, 280)[1] > 247,
        "matte {:?} {:?}",
        at(&g, 40),
        at(&g, 280)
    );

    // 색상 채널: 키 색의 초록 번짐을 던다(투명하지 않다). FilmCraft의 식으로 푼 값은 (52, 143, 90).
    let g = rgba_at(&fx, &fresh_with(&info, FxKind::UltraKey, &with(&[(1, 2)])), 10);
    let left = at(&g, 40);
    let close = |got: [u8; 4], want: [i32; 3], tol: i32| (0..3).all(|i| (got[i] as i32 - want[i]).abs() <= tol);
    assert!(close(left, [52, 143, 90], 3), "spill suppressed {left:?}");

    // 키 색에 가까운 초록(0x40A060)은 기본값에서 대부분 빠진다(FilmCraft: 매트 0.160, 초록 133 × 0.160 = 21).
    // 설정이 기본값이면 투명도·허용치를 바꿔도 기본값의 매트다(FilmCraft와 같다). 사용자 정의면 바뀐 값이 들어 덜
    // 빠진다(매트 0.735, 초록 98).
    let near = two_colour_clip(&fx, "near.mov", 0x40A060, 0x808080);
    let g = rgba_at(&fx, &fresh_with(&near, FxKind::UltraKey, &[]), 10);
    let keyed = at(&g, 40)[1];
    assert!((keyed as i32 - 21).abs() <= 4, "mostly keyed {:?}", at(&g, 40));
    let soft = with(&[(3, 0), (6, 0), (7, 0)]);
    let g = rgba_at(&fx, &fresh_with(&near, FxKind::UltraKey, &soft), 10);
    assert_eq!(at(&g, 40)[1], keyed, "the preset still wins");
    let mut custom = soft.clone();
    custom[katarina_core::ultra_key::SETTING] = 3;
    let g = rgba_at(&fx, &fresh_with(&near, FxKind::UltraKey, &custom), 10);
    assert!(
        (at(&g, 40)[1] as i32 - 98).abs() <= 5,
        "custom values apply {:?}",
        at(&g, 40)
    );

    // 강하게(초크·부드럽게·대비가 있다): 필터가 받아들여지고, 키 색은 빠지고 회색은 남는다.
    let g = rgba_at(&fx, &fresh_with(&info, FxKind::UltraKey, &with(&[(2, 2)])), 10);
    assert!(
        at(&g, 40)[1] < 8 && (at(&g, 280)[1] as i32 - 128).abs() <= 3,
        "aggressive"
    );
}

#[test]
fn color_key_cuts_out_colours_near_the_key() {
    use katarina_core::FxKind;
    let fx = Fixture::new();
    let at = |g: &[[u8; 4]], x: usize| g[90 * 320 + x];
    // 기본값(파랑, 허용치 0): 파랑만 투명해지고 회색은 그대로다.
    let info = two_colour_clip(&fx, "blue.mov", 0x0000FF, 0x808080);
    let g = rgba_at(&fx, &fresh_with(&info, FxKind::ColorKey, &[]), 10);
    assert!(at(&g, 40)[2] < 8, "keyed {:?}", at(&g, 40));
    assert!((at(&g, 280)[1] as i32 - 128).abs() <= 3, "kept {:?}", at(&g, 280));
    // 파랑에 가까운 색(0x1010E0, 읽으면 16·16·223), 허용치 30, 페더 10: FilmCraft의 거리 0.1019, 허용치 0.0806,
    // 부드러움 0.05로 투명도 0.426(파랑 223 × 0.426 = 95).
    let info = two_colour_clip(&fx, "bluish.mov", 0x1010E0, 0x808080);
    let g = rgba_at(&fx, &fresh_with(&info, FxKind::ColorKey, &[0x0000FF, 30, 0, 100]), 10);
    assert!((at(&g, 40)[2] as i32 - 95).abs() <= 3, "partly keyed {:?}", at(&g, 40));
}

#[test]
fn transform_and_mirror_move_the_picture() {
    use katarina_core::FxKind;
    let fx = Fixture::new();
    // 왼쪽 반은 밝고(200) 오른쪽 반은 어둡다(50).
    let info = split_clip(&fx, "split.mov");
    let px = |g: &[u8], x: usize, y: usize| g[y * 320 + x];
    let near = |v: u8, want: i32| (v as i32 - want).abs() <= 4;
    let transform = |changes: &[(usize, i32)]| {
        let mut values = katarina_core::Fx::new(FxKind::Transform).values;
        for (i, v) in changes {
            values[*i] = *v;
        }
        green_at(&fx, &fresh_with(&info, FxKind::Transform, &values), 10)
    };

    // 가운데를 기준으로 50 %: 그림이 x 80–240, y 45–135에 놓이고 밖은 투명하다(검은 바탕).
    let g = transform(&[(5, 500)]);
    // FilmCraft처럼 픽셀 79·240은 그림 밖(투명), 80·239는 안이다.
    assert!(px(&g, 79, 90) < 8 && near(px(&g, 80, 90), 200) && near(px(&g, 239, 90), 50) && px(&g, 240, 90) < 8);
    assert!(
        px(&g, 40, 90) < 8 && px(&g, 300, 90) < 8 && px(&g, 160, 20) < 8,
        "outside"
    );
    assert!(near(px(&g, 100, 90), 200) && near(px(&g, 200, 90), 50), "half size");
    // 회전 180°: 좌우가 바뀐다.
    let g = transform(&[(9, 1800)]);
    assert!(near(px(&g, 40, 90), 50) && near(px(&g, 280, 90), 200), "turned");
    // 위치 X 75 %: 80픽셀 오른쪽으로(왼쪽은 비고, x 230은 원본 150).
    let g = transform(&[(2, 7500)]);
    assert!(
        px(&g, 40, 90) < 8 && near(px(&g, 230, 90), 200) && near(px(&g, 250, 90), 50),
        "moved"
    );
    // 25 %(반씩 두 번 줄인 뒤 옮긴다): x 120–200.
    let g = transform(&[(5, 250)]);
    assert!(near(px(&g, 130, 90), 200) && near(px(&g, 190, 90), 50), "quarter size");
    assert!(px(&g, 110, 90) < 8 && px(&g, 210, 90) < 8, "around the quarter");
    // 균일 비율을 끄면 비율 너비가 가로를 정한다(세로는 그대로).
    let g = transform(&[(4, 0), (6, 500)]);
    assert!(px(&g, 40, 90) < 8 && near(px(&g, 100, 5), 200), "width only");
    // 불투명도 50 %.
    let g = transform(&[(10, 500)]);
    assert!(near(px(&g, 40, 90), 100), "half opacity {}", px(&g, 40, 90));

    // 미러(기본값: 가운데, 0°): 오른쪽 반이 왼쪽 반의 거울상이다.
    let mirror = |values: &[i32]| green_at(&fx, &fresh_with(&info, FxKind::Mirror, values), 10);
    let g = mirror(&[]);
    assert!(
        near(px(&g, 40, 90), 200) && near(px(&g, 280, 90), 200),
        "mirrored right"
    );
    // 180°: 왼쪽 반이 오른쪽의 거울상이다.
    let g = mirror(&[5000, 5000, 1800]);
    assert!(near(px(&g, 40, 90), 50) && near(px(&g, 280, 90), 50), "mirrored left");
    // 중심 X 25 %: x 80 오른쪽은 거울상이고, 그림 밖을 읽는 x 160 넘어는 투명하다.
    let g = mirror(&[2500, 5000, 0]);
    assert!(near(px(&g, 100, 90), 200) && px(&g, 200, 90) < 8, "beyond the picture");
    // 90°: 아래 반이 위 반의 거울상이다(위아래가 같은 그림이라 그대로).
    let g = mirror(&[5000, 5000, 900]);
    assert!(
        near(px(&g, 40, 170), 200) && near(px(&g, 280, 170), 50),
        "mirrored bottom"
    );
}

#[test]
fn directional_blur_smears_along_its_direction() {
    use katarina_core::FxKind;
    let fx = Fixture::new();
    let info = split_clip(&fx, "split.mov");
    let px = |g: &[u8], x: usize| g[90 * 320 + x] as i32;
    // 90°(가로), 길이 20: FilmCraft의 40개 표본 평균은 x 150, 160, 170에서 160, 123, 87.
    let g = green_at(&fx, &fresh_with(&info, FxKind::DirectionalBlur, &[900, 200]), 10);
    for (x, want) in [(150, 160), (160, 123), (170, 87), (130, 200), (190, 50)] {
        assert!((px(&g, x) - want).abs() <= 4, "x {x}: {} (want {want})", px(&g, x));
    }
    // 가장자리 픽셀을 반복한다(투명해지지 않는다).
    assert!((px(&g, 0) - 200).abs() <= 3 && (px(&g, 319) - 50).abs() <= 3);
    // 0°(세로): 세로로 같은 그림이라 경계도 그대로다.
    let g = green_at(&fx, &fresh_with(&info, FxKind::DirectionalBlur, &[0, 200]), 10);
    assert!(
        (px(&g, 158) - 200).abs() <= 3 && (px(&g, 161) - 50).abs() <= 3,
        "vertical"
    );
}

#[test]
fn unsharp_mask_sharpens_edges_above_its_threshold() {
    use katarina_core::FxKind;
    let fx = Fixture::new();
    let info = split_clip(&fx, "split.mov");
    let px = |g: &[u8], x: usize| g[90 * 320 + x] as i32;
    // 수량 100, 반경 2: 경계 양옆이 더 벌어지고, 먼 곳은 그대로다.
    let g = green_at(&fx, &fresh_with(&info, FxKind::UnsharpMask, &[100, 20, 0]), 10);
    assert!(px(&g, 158) > 222 && px(&g, 161) < 30, "{} {}", px(&g, 158), px(&g, 161));
    assert!(
        (px(&g, 100) - 200).abs() <= 2 && (px(&g, 250) - 50).abs() <= 2,
        "far from the edge"
    );
    // 임계값 255: 차가 그보다 작아 그대로다.
    let g = green_at(&fx, &fresh_with(&info, FxKind::UnsharpMask, &[100, 20, 255]), 10);
    assert!(
        (px(&g, 158) - 200).abs() <= 2 && (px(&g, 161) - 50).abs() <= 2,
        "below the threshold"
    );
}

#[test]
fn proc_amp_turns_hue_and_scales_saturation() {
    use katarina_core::FxKind;
    let fx = Fixture::new();
    // 왼쪽은 주황(200, 100, 50), 오른쪽은 회색(128).
    let info = two_colour_clip(&fx, "orange.mov", 0xC86432, 0x808080);
    let at = |g: &[[u8; 4]], x: usize| g[90 * 320 + x];
    let close = |got: [u8; 4], want: [i32; 3]| (0..3).all(|i| (got[i] as i32 - want[i]).abs() <= 3);
    // 채도 0: HSL의 밝기(125)만 남는다.
    let g = rgba_at(&fx, &fresh_with(&info, FxKind::ProcAmp, &[0, 1000, 0, 0]), 10);
    assert!(close(at(&g, 40), [125, 125, 125]), "grey {:?}", at(&g, 40));
    // 색조 +120°: 20°의 주황이 140°의 초록(50, 200, 100)이 된다. 회색은 그대로다.
    let g = rgba_at(&fx, &fresh_with(&info, FxKind::ProcAmp, &[0, 1000, 1200, 1000]), 10);
    assert!(close(at(&g, 40), [50, 200, 100]), "turned {:?}", at(&g, 40));
    assert!(close(at(&g, 280), [128, 128, 128]), "grey stays {:?}", at(&g, 280));
    // 밝기 +50(+0.2), 대비 200 %: 회색 128 → 129 + 51 = 180, 주황은 (255, 123, 23).
    let g = rgba_at(&fx, &fresh_with(&info, FxKind::ProcAmp, &[500, 2000, 0, 1000]), 10);
    assert!(close(at(&g, 280), [180, 180, 180]), "brighter {:?}", at(&g, 280));
    assert!(close(at(&g, 40), [255, 123, 23]), "contrast {:?}", at(&g, 40));
}

#[test]
fn rounded_crop_rounds_the_corners_and_draws_a_border() {
    use katarina_core::FxKind;
    let fx = Fixture::new();
    let info = split_clip(&fx, "split.mov");
    let px = |g: &[u8], x: usize, y: usize| g[y * 320 + x] as i32;
    // 기본값(둥글기 40): 자르지 않아도 모서리가 둥글게 투명해진다. 변의 가운데는 그대로다.
    let g = green_at(&fx, &fresh_with(&info, FxKind::RoundedCrop, &[]), 10);
    assert!(
        px(&g, 0, 0) < 8 && px(&g, 5, 5) < 8 && px(&g, 314, 174) < 8,
        "round corners"
    );
    assert!(
        (px(&g, 12, 12) - 200).abs() <= 3 && (px(&g, 0, 90) - 200).abs() <= 3,
        "inside"
    );
    // 왼쪽 25 %, 둥글기 0, 흰 테두리 10: x 80–90은 흰색, 그 왼쪽은 투명하다.
    let g = green_at(
        &fx,
        &fresh_with(&info, FxKind::RoundedCrop, &[250, 0, 0, 0, 0, 0, 100, 0xFFFFFF]),
        10,
    );
    assert!(
        px(&g, 70, 90) < 8 && px(&g, 85, 90) > 250 && (px(&g, 95, 90) - 200).abs() <= 3,
        "border"
    );
    // 왼쪽 25 %, 둥글기 0, 페더 20: 잘린 곳에서 10.5픽셀 안(x 90)은 투명도 0.525(200 × 0.525 = 105).
    let g = green_at(
        &fx,
        &fresh_with(&info, FxKind::RoundedCrop, &[250, 0, 0, 0, 0, 200, 0, 0]),
        10,
    );
    assert!(
        (px(&g, 90, 90) - 105).abs() <= 3 && px(&g, 79, 90) < 8,
        "feather {}",
        px(&g, 90, 90)
    );
}

/// 소리가 `expr`(`aevalsrc` 식, 두 채널 같은 것)이고 `sample_rate`인 4초 클립(영상은 회색).
fn sound_clip(fx: &Fixture, name: &str, expr: &str, sample_rate: u32) -> MediaInfo {
    let path = fx.derive(
        name,
        &[
            "-f",
            "lavfi",
            "-i",
            "color=c=gray:s=64x36:r=30:d=4",
            "-f",
            "lavfi",
            "-i",
            &format!("aevalsrc='{expr}|{expr}':s={sample_rate}:d=4"),
            "-c:v",
            "libx264",
            "-c:a",
            "pcm_f32le",
        ],
    );
    probe(&fx.tools, &path).unwrap()
}

/// 효과 하나(`changes`만 기본값에서 바꾼 것)를 건 소리(48kHz 스테레오 인터리브).
fn sound_with(fx: &Fixture, info: &MediaInfo, kind: katarina_core::FxKind, changes: &[(usize, i32)]) -> Vec<f32> {
    let mut values = katarina_core::Fx::new(kind).values;
    for (i, v) in changes {
        values[*i] = *v;
    }
    let values = if changes.is_empty() { Vec::new() } else { values };
    let plan = fresh_with(info, kind, &values);
    fx.audio(&plan, SeqFrame(0), 48_000)
}

/// 1–3초(효과가 자리 잡은 뒤)의 실효값(dB).
fn middle_db(sound: &[f32]) -> f32 {
    let middle = &sound[48_000 * 2..48_000 * 6];
    10.0 * (middle.iter().map(|v| v * v).sum::<f32>() / middle.len() as f32).log10()
}

#[test]
fn equalizer_compressor_and_de_esser_change_the_level() {
    use katarina_core::FxKind;
    let fx = Fixture::new();
    let tone = sound_clip(&fx, "tone.mov", "0.5*sin(2*PI*1000*t)", 48_000);
    let dry = middle_db(&sound_with(&fx, &tone, FxKind::Amplify, &[]));
    assert!((dry - -9.03).abs() < 0.05, "{dry}");
    let change = |kind, changes: &[(usize, i32)]| middle_db(&sound_with(&fx, &tone, kind, changes)) - dry;

    // 파라메트릭 이퀄라이저: 밴드 3(1 kHz, Q 1) −12 dB는 1 kHz를 정확히 12 dB 줄인다. 마스터 +6 dB.
    let eq = change(FxKind::ParametricEq, &[(18, -120)]);
    assert!((eq + 12.0).abs() < 0.2, "band 3 {eq}");
    let master = change(FxKind::ParametricEq, &[(0, 60)]);
    assert!((master - 6.0).abs() < 0.1, "master {master}");
    // 하이 패스 2 kHz, 48 dB/oct(8차 버터워스): 한 옥타브 아래는 48 dB 줄어든다.
    let cut = change(FxKind::ParametricEq, &[(1, 1), (2, 2000), (3, 3)]);
    assert!((cut + 48.2).abs() < 1.0, "high pass {cut}");
    // 하이 셸프를 꺼 두면 게인을 줘도 그대로다.
    let off = change(FxKind::ParametricEq, &[(4 + 4 * 6, 0), (6 + 4 * 6, 120)]);
    assert!(off.abs() < 0.05, "band off {off}");

    // 단일 대역 컴프레서(−20 dB, 4:1, 10·100 ms): 피크 −6 dB의 사인파를 FilmCraft의 식으로 돌리면 9.35 dB 준다.
    // 출력 게인 +6 dB.
    let squeezed = change(FxKind::SingleBandCompressor, &[]);
    assert!((squeezed + 9.35).abs() < 0.5, "compressed {squeezed}");
    let louder = change(FxKind::SingleBandCompressor, &[(4, 60)]);
    assert!((louder - squeezed - 6.0).abs() < 0.1, "output gain {louder}");

    // 디에서(6 kHz, 최대 8 dB): 9 kHz의 치찰음은 −8 dB 하이 셸프로 6.9 dB 줄고, 500 Hz는 그대로다.
    let hiss = sound_clip(&fx, "hiss.mov", "0.3*sin(2*PI*9000*t)", 48_000);
    let low = sound_clip(&fx, "low.mov", "0.3*sin(2*PI*500*t)", 48_000);
    let level = |info: &MediaInfo, kind| middle_db(&sound_with(&fx, info, kind, &[]));
    let de_essed = level(&hiss, FxKind::DeEsser) - level(&hiss, FxKind::Amplify);
    assert!((de_essed + 6.88).abs() < 0.5, "de-essed {de_essed}");
    let kept = level(&low, FxKind::DeEsser) - level(&low, FxKind::Amplify);
    assert!(kept.abs() < 0.1, "low tone {kept}");
}

/// 스테레오 인터리브 소리의 `[from, to)`초 실효값(dB, 왼쪽 채널).
fn window_db(sound: &[f32], from: f64, to: f64) -> f32 {
    let (a, b) = ((from * 48_000.0) as usize, (to * 48_000.0) as usize);
    let left: Vec<f32> = sound[2 * a..2 * b].iter().step_by(2).copied().collect();
    10.0 * (left.iter().map(|v| v * v).sum::<f32>() / left.len() as f32).log10()
}

/// 왼쪽 채널에서 가장 큰 표본의 자리.
fn peak_at(sound: &[f32]) -> usize {
    (0..sound.len() / 2)
        .max_by(|a, b| sound[2 * a].abs().total_cmp(&sound[2 * b].abs()))
        .unwrap()
}

#[test]
fn reverbs_add_a_tail_that_survives_a_late_start() {
    use katarina_core::FxKind;
    let fx = Fixture::new();
    // 1초에 0.8 크기의 딸깍 소리.
    let click = sound_clip(&fx, "click.mov", "if(eq(n,48000),0.8,0)", 48_000);
    assert!(window_db(&sound_with(&fx, &click, FxKind::Amplify, &[]), 1.1, 1.6) < -120.0);
    for (kind, changes, dry) in [
        // 스튜디오 리버브 기본값: 드라이 90, 웻 35 → 원래 소리 × 0.72.
        (FxKind::StudioReverb, vec![], 0.72),
        // 컨볼루션 리버브(대성당, 믹스 50 %).
        (FxKind::ConvolutionReverb, vec![(0, 3), (1, 50)], 0.5),
    ] {
        let sound = sound_with(&fx, &click, kind, &changes);
        assert_eq!(sound.len(), 4 * 48_000 * 2, "{kind:?}");
        // 딸깍 소리는 제자리에 드라이만큼 남고(젖은 소리는 프리딜레이·지연선 뒤에 온다), 앞은 조용하다.
        assert!(
            (sound[2 * 48_000] - 0.8 * dry).abs() < 0.01,
            "{kind:?}: {}",
            sound[2 * 48_000]
        );
        assert!(window_db(&sound, 0.0, 0.99) < -90.0, "{kind:?} before the click");
        // 뒤 0.1–0.6초에 잔향이 남는다(효과가 없으면 조용하다).
        let tail = window_db(&sound, 1.1, 1.6);
        assert!(tail > -80.0 && tail < -15.0, "{kind:?} tail {tail}");
        // 딸깍 소리 뒤(1.5초)부터 재생해도 앞 소리의 잔향이 같다(앞당겨 듣는다).
        let plan = {
            let mut project = Project::new();
            project.load_media(click.clone());
            let mut values = katarina_core::Fx::new(kind).values;
            for (i, v) in &changes {
                values[*i] = *v;
            }
            let values = if changes.is_empty() { Vec::new() } else { values };
            with_fx(&mut project, kind, &values)
        };
        let late = fx.audio(&plan, SeqFrame(45), 48_000);
        let from = 45 * 1600 * 2;
        let worst = late
            .iter()
            .zip(&sound[from..])
            .take(48_000)
            .map(|(a, b)| (a - b).abs())
            .fold(0.0f32, f32::max);
        assert!(worst < 1e-4, "{kind:?}: a late start differs by {worst}");
    }
}

#[test]
fn fixed_effects_match_filmcraft_timing_and_levels() {
    use katarina_core::FxKind;
    let fx = Fixture::new();
    // 하드 리미터는 예측 시간(5 ms)만큼 늦지 않는다. 노이즈 제거도 창의 반(25 ms)만큼 늦지 않는다.
    let click = sound_clip(&fx, "click.mov", "if(eq(n,48000),0.8,0)", 48_000);
    assert_eq!(peak_at(&sound_with(&fx, &click, FxKind::HardLimiter, &[])), 48_000);
    let denoised = peak_at(&sound_with(&fx, &click, FxKind::DeNoise, &[]));
    assert!((denoised as i64 - 48_000).abs() <= 2, "denoise peak at {denoised}");

    // 다이내믹 처리(−20 dB, 4:1, 어택 10 ms): FilmCraft는 소리가 시작하고 2–6 ms에 2.2 dB, 나중에 9.3 dB 줄인다
    // (이득을 어택 시간 상수로 다듬는다). 전에는 레벨을 4배 빠르게 다듬어 처음부터 6.2 dB 줄였다. 이제 시간 상수는
    // 같고, 레벨을 다듬는 FFmpeg는 처음에 조금 덜 줄인다(0.9 dB).
    let onset = sound_clip(&fx, "onset.mov", "if(gte(t,1),0.5*sin(2*PI*1000*(t-1)),0)", 48_000);
    let dry = sound_with(&fx, &onset, FxKind::Amplify, &[]);
    let wet = sound_with(&fx, &onset, FxKind::DynamicsProcessing, &[]);
    let early = window_db(&wet, 1.002, 1.006) - window_db(&dry, 1.002, 1.006);
    let steady = window_db(&wet, 1.5, 1.9) - window_db(&dry, 1.5, 1.9);
    assert!((-3.7..-0.5).contains(&early), "attack {early}");
    assert!((steady + 9.3).abs() < 1.0, "steady {steady}");

    // 그래픽 이퀄라이저(10밴드)의 16 kHz 밴드는 32 kHz에서도 0.49 × 32 kHz = 15.68 kHz로 듣는다.
    let high = sound_clip(&fx, "high.mov", "0.1*sin(2*PI*15680*t)", 32_000);
    let boost = middle_db(&sound_with(&fx, &high, FxKind::GraphicEq10, &[(9, 120)]))
        - middle_db(&sound_with(&fx, &high, FxKind::Amplify, &[]));
    assert!((boost - 12.0).abs() < 0.5, "16 kHz band {boost}");

    // 노이즈(색상 노이즈 끔): 세 채널에 같은 노이즈가 더해진다.
    let info = split_clip(&fx, "split.mov");
    let g = rgba_at(&fx, &fresh_with(&info, FxKind::Noise, &[1000, 0, 1, 1]), 10);
    let row: Vec<[u8; 4]> = (20..140).map(|x| g[90 * 320 + x]).collect();
    assert!(
        row.iter().all(|p| p[0] == p[1] && p[1] == p[2]),
        "grey noise {:?}",
        &row[..4]
    );
    let (lo, hi) = (
        row.iter().map(|p| p[1]).min().unwrap(),
        row.iter().map(|p| p[1]).max().unwrap(),
    );
    assert!(hi - lo > 100, "noise spread {lo}–{hi}");
}

#[test]
fn graphic_clips_are_drawn_over_the_picture() {
    use katarina_core::GraphicLayer;
    use katarina_core::graphic::{ShapeLayer, TextLayer};
    let fx = Fixture::new();
    let mut project = Project::new();
    project.load_media(split_clip(&fx, "split.mov"));
    // 100×60 빨간 사각형(가운데)과 흰 글자.
    project
        .apply(EditCommand::NewGraphic {
            layer: Box::new(GraphicLayer::shape(ShapeLayer {
                size: (1000, 600),
                ..ShapeLayer::default()
            })),
            at: SeqFrame(0),
        })
        .unwrap();
    let clip = project.selection()[0];
    let px = |g: &[u8], x: usize, y: usize| g[y * 320 + x];
    let g1 = green_at(&fx, &project.render_plan().unwrap(), 10);
    assert!(
        (px(&g1, 160, 90) as i32 - 51).abs() <= 3,
        "red box {}",
        px(&g1, 160, 90)
    );
    assert!((px(&g1, 40, 90) as i32 - 200).abs() <= 3 && (px(&g1, 280, 90) as i32 - 50).abs() <= 3);
    let mut text = GraphicLayer::text(TextLayer {
        text: "WWW".into(),
        size: 600,
        ..TextLayer::default()
    });
    text.transform.position = Some((2000, 1700));
    project
        .apply(EditCommand::AddGraphicLayer {
            clip,
            layer: Box::new(text),
        })
        .unwrap();
    let g2 = green_at(&fx, &project.render_plan().unwrap(), 10);
    let bright = (125..170)
        .flat_map(|y| (200..320).map(move |x| (x, y)))
        .filter(|&(x, y)| px(&g2, x, y) > 230)
        .count();
    assert!(bright > 300, "white text over the dark half: {bright}");
    // 클립의 불투명도는 그림 전체에 걸린다.
    let mut effects = project.sequence().unwrap().clip(clip).unwrap().1.effects;
    effects.opacity = 500;
    project
        .apply(EditCommand::SetEffects {
            clip,
            effects,
            edit: katarina_core::EffectEdit::Opacity,
            at: SeqFrame(0),
        })
        .unwrap();
    let g3 = green_at(&fx, &project.render_plan().unwrap(), 10);
    let half = px(&g3, 200, 90) as i32;
    assert!((half - (51 + 50) / 2).abs() <= 6, "half opacity {half}");
}

#[test]
fn animated_graphics_are_drawn_frame_by_frame() {
    use katarina_core::graphic::ShapeLayer;
    use katarina_core::graphic_design::{Param, Roll, RollMode, Value};
    use katarina_core::{GraphicLayer, TICKS_PER_SECOND};
    let fx = Fixture::new();
    let mut project = Project::new();
    project.load_media(split_clip(&fx, "split.mov"));
    // 캔버스를 다 덮는 흰 사각형: 불투명도 0(0초) → 100(1초).
    let mut layer = GraphicLayer::shape(ShapeLayer {
        size: (4000, 2000),
        ..ShapeLayer::default()
    });
    layer.look.fill_color = [255, 255, 255, 255];
    let second = TICKS_PER_SECOND as i64;
    layer.toggle_animation(Param::Opacity, 0, (320, 180));
    layer.set_at(Param::Opacity, 0, Value::Num(0));
    layer.set_at(Param::Opacity, second, Value::Num(1000));
    project
        .apply(EditCommand::NewGraphic {
            layer: Box::new(layer),
            at: SeqFrame(0),
        })
        .unwrap();
    let clip = project.selection()[0];
    let plan = project.render_plan().unwrap();
    assert!(plan.graphics[0].1.animated());
    let px = |g: &[u8], x: usize, y: usize| g[y * 320 + x];
    let g0 = green_at(&fx, &plan, 0);
    let g15 = green_at(&fx, &plan, 15);
    let g45 = green_at(&fx, &plan, 45);
    assert!(
        (px(&g0, 280, 90) as i32 - 50).abs() <= 3,
        "transparent at 0: {}",
        px(&g0, 280, 90)
    );
    let mid = px(&g15, 280, 90) as i32;
    assert!((mid - 152).abs() <= 8, "half way at 15: {mid}");
    assert!(px(&g45, 280, 90) >= 252, "white after 1 s: {}", px(&g45, 280, 90));
    // 롤(화면 밖에서 들어와 밖으로): 처음은 비고, 가운데쯤은 덮는다.
    let mut small = GraphicLayer::shape(ShapeLayer {
        size: (3200, 400),
        ..ShapeLayer::default()
    });
    small.look.fill_color = [255, 255, 255, 255];
    let mut plain = project.clone();
    plain.undo();
    plain
        .apply(EditCommand::NewGraphic {
            layer: Box::new(small),
            at: SeqFrame(0),
        })
        .unwrap();
    let rolled = plain.selection()[0];
    plain
        .apply(EditCommand::SetRoll {
            clip: rolled,
            roll: Roll {
                mode: RollMode::Roll,
                start_off: true,
                end_off: true,
                ..Roll::default()
            },
        })
        .unwrap();
    let plan = plain.render_plan().unwrap();
    let first = green_at(&fx, &plan, 0);
    assert!(
        px(&first, 160, 90) < 220,
        "starts below the frame: {}",
        px(&first, 160, 90)
    );
    // 5초(150장) 동안 위로: 반쯤 지나면 띠가 가운데를 지난다.
    let middle = green_at(&fx, &plan, 74);
    assert!(
        (60..120).any(|y| px(&middle, 160, y) >= 250),
        "the band passes the middle"
    );
    let _ = clip;
}

#[test]
fn eased_and_many_keyframes_are_drawn_by_ffmpeg() {
    use katarina_core::keyframe::Interp;
    use katarina_core::keyframe_edit::{KeyRef, KeyTarget};
    let fx = Fixture::new();
    let (mut project, clip) = two_layers(&fx);
    // V2(30–90): 반 크기에서 화면 가득으로, 베지어(처음과 끝이 느리다).
    project
        .apply(EditCommand::SetEffects {
            clip,
            effects: katarina_core::Effects {
                scale: 500,
                ..Default::default()
            },
            edit: katarina_core::EffectEdit::Motion,
            at: SeqFrame(30),
        })
        .unwrap();
    project
        .apply(EditCommand::ToggleAnimation {
            clip,
            property: katarina_core::Property::Scale,
            at: SeqFrame(30),
        })
        .unwrap();
    project
        .apply(EditCommand::SetEffects {
            clip,
            effects: katarina_core::Effects::default(),
            edit: katarina_core::EffectEdit::Motion,
            at: SeqFrame(89),
        })
        .unwrap();
    let keys: Vec<KeyRef> = project
        .sequence()
        .unwrap()
        .clip(clip)
        .unwrap()
        .1
        .keyframes
        .scale
        .iter()
        .map(|k| KeyRef {
            clip,
            target: KeyTarget::Intrinsic(katarina_core::Property::Scale),
            at: k.at,
        })
        .collect();
    project
        .apply(EditCommand::SetInterpolation {
            keys,
            interp: Interp::Bezier,
        })
        .unwrap();
    let plan = project.render_plan().unwrap();
    let width = |g: &[u8]| (0..320).filter(|x| g[90 * 320 + x] < 70).count();
    let (w30, w45, w60) = (
        width(&green_at(&fx, &plan, 30)),
        width(&green_at(&fx, &plan, 45)),
        width(&green_at(&fx, &plan, 60)),
    );
    // 선형이면 45에서 약 200. 베지어는 처음이 느려 더 작고, 가운데는 거의 반.
    assert!((156..=164).contains(&w30), "start {w30}");
    assert!(w45 < 195, "slow start {w45}");
    assert!((f64::from(w60 as u32) - 241.0).abs() < 8.0, "middle {w60}");

    // 키프레임 60개(선형)도 FFmpeg가 읽는다(식이 너무 깊지 않다).
    let (mut project, clip) = two_layers(&fx);
    project
        .apply(EditCommand::ToggleAnimation {
            clip,
            property: katarina_core::Property::Rotation,
            at: SeqFrame(30),
        })
        .unwrap();
    for (k, f) in (31..90).enumerate() {
        project
            .apply(EditCommand::SetEffects {
                clip,
                effects: katarina_core::Effects {
                    rotation: if k % 2 == 0 { 10 } else { -10 },
                    ..Default::default()
                },
                edit: katarina_core::EffectEdit::Motion,
                at: SeqFrame(f),
            })
            .unwrap();
    }
    let plan = project.render_plan().unwrap();
    assert!(plan.animations[0].of(katarina_core::Property::Rotation).len() >= 59);
    let g = green_at(&fx, &plan, 60);
    assert!(g.iter().any(|v| *v < 70), "drawn");
}

/// 장마다 밝기가 오르는(Y = 16 + 6 × 장 번호) 2초짜리 회색 영상(320×180, 소리 없음).
fn ramp_clip(fx: &Fixture, name: &str, fps: u32) -> MediaInfo {
    let path = fx.derive(
        name,
        &[
            "-f",
            "lavfi",
            "-i",
            &format!("nullsrc=s=320x180:r={fps}:d=2,geq=lum='16+N*6':cb=128:cr=128"),
            "-c:v",
            "libx264",
            "-qp",
            "0",
            "-pix_fmt",
            "yuv420p",
        ],
    );
    probe(&fx.tools, &path).unwrap()
}

#[test]
fn time_interpolation_blends_the_frames_between_source_frames() {
    // 30fps 시퀀스: 50%로 늦춘 30fps 클립(0–119)과 속도 100%인 15fps 클립(200–259). 둘 다 시퀀스 두 장에 원본
    // 한 장이 온다: 프레임 샘플링은 같은 장을 두 번, 프레임 혼합·광학 흐름은 사이 장을 앞뒤 장의 가운데로 그린다.
    let fx = Fixture::new();
    let mut project = Project::new();
    project.load_media(ramp_clip(&fx, "ramp30.mp4", 30));
    project
        .apply(EditCommand::Import(ramp_clip(&fx, "ramp15.mp4", 15)))
        .unwrap();
    let v1 = project.sequence().unwrap().video_tracks()[0].id;
    let slow = project.sequence().unwrap().video_tracks()[0].clips()[0].id;
    project
        .apply(EditCommand::SetSpeed {
            clips: vec![slow],
            speed: 5000,
            reverse: false,
            maintain_pitch: false,
            ripple: false,
            duration: None,
        })
        .unwrap();
    project
        .apply(EditCommand::Place {
            asset: project.assets()[1].id,
            source_in: katarina_core::Tick(0),
            frames: 60,
            at: SeqFrame(200),
            video: Some(katarina_core::PlaceTrack::Track(v1)),
            audio: None,
            insert: false,
        })
        .unwrap();
    let clips: Vec<_> = project.sequence().unwrap().video_tracks()[0]
        .clips()
        .iter()
        .map(|c| c.id)
        .collect();
    // 시퀀스 `at`부터 여섯 장의 가운데 밝기(빨강).
    let levels = |project: &Project, at: i64| -> Vec<i32> {
        let plan = project.render_plan().unwrap();
        let segment = plan.tail_from(SeqFrame(at))[0];
        let raw = kit::run(&mut video_command(&fx.tools, &plan, &[segment], (320, 180)).unwrap());
        raw.as_chunks::<{ 320 * 180 * 4 }>()
            .0
            .iter()
            .take(6)
            .map(|f| i32::from(f[(90 * 320 + 160) * 4]))
            .collect()
    };
    let paired = |v: &[i32]| v.chunks(2).all(|p| p[0].abs_diff(p[1]) <= 1);
    let halfway = |v: &[i32]| {
        v.windows(3)
            .step_by(2)
            .all(|w| (2 * w[1] - w[0] - w[2]).abs() <= 2 && w[2] - w[0] >= 6)
    };
    for at in [0, 200] {
        let sampled = levels(&project, at);
        assert!(paired(&sampled), "{at}: {sampled:?}");
    }
    for mode in [TimeInterpolation::FrameBlending, TimeInterpolation::OpticalFlow] {
        project
            .apply(EditCommand::TimeInterpolation {
                clips: clips.clone(),
                mode,
            })
            .unwrap();
        for at in [0, 200] {
            let blended = levels(&project, at);
            assert!(halfway(&blended), "{mode:?} {at}: {blended:?}");
        }
    }
}

#[test]
fn numbered_stills_play_as_an_image_sequence_with_gaps_holding_the_frame_before() {
    use katarina_media::probe::probe_image_sequence;
    use std::sync::atomic::AtomicBool;
    let fx = Fixture::new();
    // 장마다 다른 회색(번호 × 20). 4번은 없고, 다른 이름의 파일이 섞여 있다.
    let gray = |name: &str, v: u8| {
        let status = Command::new(&fx.tools.ffmpeg)
            .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i"])
            .arg(format!("color=c=0x{v:02x}{v:02x}{v:02x}:s=64x36"))
            .args(["-frames:v", "1"])
            .arg(fx.path(name))
            .status()
            .unwrap();
        assert!(status.success());
    };
    for n in [1u8, 2, 3, 5, 6] {
        gray(&format!("s_{n:04}.png"), n * 20);
    }
    gray("other_0001.png", 200);
    let cancel = AtomicBool::new(false);
    let info = probe_image_sequence(&fx.tools, &fx.path("s_0001.png"), &cancel).unwrap();
    assert_eq!(info.kind, MediaKind::Movie);
    assert_eq!(
        (info.frame_count, info.frame_rate.num(), info.frame_rate.den()),
        (6, 30_000, 1001)
    );
    assert_eq!(info.image_sequence.as_ref().unwrap().missing, [3]);
    assert_eq!(info.path, fx.path("s_0001.png"));

    let mut project = Project::new();
    project.load_media(info);
    let plan = project.render_plan().unwrap();
    let out = (plan.output.width, plan.output.height);
    assert_eq!(out, (64, 36));
    let grays = |group: &[Segment]| -> Vec<u8> {
        let raw = kit::run(&mut video_command(&fx.tools, &plan, group, out).unwrap());
        raw.chunks_exact((out.0 * out.1 * 4) as usize).map(|f| f[0]).collect()
    };
    let near = |got: Vec<u8>, want: &[u8]| {
        assert_eq!(got.len(), want.len(), "{got:?}");
        assert!(
            got.iter().zip(want).all(|(g, w)| g.abs_diff(*w) <= 3),
            "{got:?} vs {want:?}"
        );
    };
    near(grays(&plan.segments), &[20, 40, 60, 60, 100, 120]);
    // 가운데부터 읽어도 그 장이다.
    let late = Segment {
        src_in: SrcFrame(3),
        src_out: SrcFrame(5),
        seq_start: SeqFrame(3),
        ..plan.segments[0]
    };
    near(grays(&[late]), &[60, 100]);

    // 가운데 번호를 고르면 그 번호부터다. 번호가 없는 사진은 이미지 시퀀스가 아니다.
    let info = probe_image_sequence(&fx.tools, &fx.path("s_0003.png"), &cancel).unwrap();
    assert_eq!((info.frame_count, info.image_sequence.unwrap().missing), (4, vec![1]));
    gray("plain.png", 10);
    let error = probe_image_sequence(&fx.tools, &fx.path("plain.png"), &cancel).unwrap_err();
    assert!(
        matches!(error, ProbeError::Unsupported(ref r) if r == &[Unsupported::NotNumbered]),
        "{error:?}"
    );
}
