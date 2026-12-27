//! H.264 말고 다른 형식으로 실제로 내보내 결과를 판독한다. 1초짜리 작은 영상만 쓴다.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread::sleep;
use std::time::{Duration, Instant};

use katarina_core::{EditCommand, MediaInfo, Project, RenderPlan, SeqFrame};
use katarina_export::{
    AudioCodec, DnxhrProfile, ExportError, ExportJob, ExportSettings, ExportStatus, Format, HARDWARE_H264, Metadata,
    Mux, PixelAspect, ProResProfile, Profile, SampleSize, build_args, transparent_plan,
};
use katarina_media::{FfmpegTools, probe};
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

    /// 1초(30프레임) 320×180, 0.5초마다 신호음이 있는 영상.
    fn clip(&self) -> MediaInfo {
        let path = self.path("원본.mp4");
        if !path.exists() {
            kit::make_clip(
                &self.tools,
                &path,
                &ClipSpec {
                    frames: 30,
                    ..ClipSpec::standard()
                },
            );
        }
        probe(&self.tools, &path).unwrap()
    }

    fn plan(&self) -> RenderPlan {
        kit::project_keeping(self.clip(), &[(0, 30)]).render_plan().unwrap()
    }

    /// 10–20프레임이 빈 시퀀스와, 그곳을 투명하게 그리는 계획.
    fn plan_with_gap(&self) -> RenderPlan {
        let mut project = Project::new();
        project.load_media(self.clip());
        for at in [10, 20] {
            project.apply(EditCommand::AddEdit { at: SeqFrame(at) }).unwrap();
        }
        let middle = project.sequence().unwrap().video_tracks()[0].clips()[1].id;
        project.apply(EditCommand::Clear { clips: vec![middle] }).unwrap();
        transparent_plan(project.sequence().unwrap(), &project.render_plan().unwrap()).unwrap()
    }

    fn export(&self, plan: RenderPlan, destination: &Path, settings: &ExportSettings) -> ExportStatus {
        ExportJob::start(&self.tools, plan, destination, settings, || {})
            .expect("export starts")
            .wait()
    }

    /// 폴더에 남아 있는 파일 이름(정렬).
    fn files(&self) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(self.dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    /// ffprobe의 스트림 항목들(스트림마다 `key=value` 묶음)과 파일 항목(형식 이름, 길이, 태그).
    fn probe(&self, path: &Path) -> (Vec<HashMap<String, String>>, HashMap<String, String>) {
        let entries = |what: &str| -> Vec<(String, String)> {
            let out = kit::run(
                Command::new(&self.tools.ffprobe)
                    .args(["-v", "error", "-show_entries", what, "-of", "default=nw=1"])
                    .arg(path),
            );
            String::from_utf8(out)
                .unwrap()
                .lines()
                .map(|line| {
                    let (key, value) = line.split_once('=').unwrap();
                    (key.trim_start_matches("TAG:").to_string(), value.to_string())
                })
                .collect()
        };
        let mut streams: Vec<HashMap<String, String>> = Vec::new();
        for (key, value) in entries(
            "stream=codec_type,codec_name,codec_tag_string,profile,pix_fmt,width,height,sample_aspect_ratio,\
             color_primaries,color_transfer,color_space,nb_frames,sample_fmt,bits_per_raw_sample,channels,\
             channel_layout,sample_rate",
        ) {
            // 스트림마다 같은 순서로 나오므로 이미 있는 항목이 다시 나오면 다음 스트림이다.
            if streams.last().is_none_or(|s| s.contains_key(&key)) {
                streams.push(HashMap::new());
            }
            streams.last_mut().unwrap().insert(key, value);
        }
        let format = entries("format=format_name,duration:format_tags").into_iter().collect();
        (streams, format)
    }

    /// 첫 영상 스트림의 프레임마다 투명도(왼쪽 위 화소).
    fn alpha(&self, path: &Path, start_number: bool) -> Vec<u8> {
        let mut cmd = Command::new(&self.tools.ffmpeg);
        cmd.args(["-hide_banner", "-loglevel", "error"]);
        if start_number {
            cmd.args(["-start_number", "0"]);
        }
        let raw = kit::run(cmd.arg("-i").arg(path).args([
            "-vf",
            "alphaextract",
            "-pix_fmt",
            "gray",
            "-f",
            "rawvideo",
            "-fps_mode",
            "passthrough",
            "pipe:1",
        ]));
        raw.as_chunks::<{ 320 * 180 }>()
            .0
            .iter()
            .map(|frame| frame[0])
            .collect()
    }
}

fn stream<'a>(streams: &'a [HashMap<String, String>], kind: &str) -> &'a HashMap<String, String> {
    streams
        .iter()
        .find(|s| s["codec_type"] == kind)
        .unwrap_or_else(|| panic!("no {kind} stream in {streams:?}"))
}

/// 형식을 바꾼 빠른 설정.
fn settings(format: Format) -> ExportSettings {
    let mut s = ExportSettings {
        preset: "veryfast".into(),
        ..ExportSettings::default()
    };
    s.switch_format(format);
    s
}

#[test]
fn h264_high_10_intra_in_quicktime_with_pcm_and_pixel_aspect() {
    let fx = Fixture::new();
    let out = fx.path("마스터.mov");
    let s = ExportSettings {
        profile: Profile::High10,
        all_intra: true,
        mux: Mux::QuickTime,
        audio_codec: AudioCodec::Pcm,
        sample_size: SampleSize::Int24,
        frame_size: Some((240, 180)),
        pixel_aspect: PixelAspect::HdAnamorphic,
        metadata: Metadata {
            title: "제목".into(),
            creator: "작성자".into(),
            description: "설명".into(),
            ..Metadata::default()
        },
        ..settings(Format::H264)
    };
    assert_eq!(fx.export(fx.plan(), &out, &s), ExportStatus::Succeeded(out.clone()));
    let (streams, format) = fx.probe(&out);
    let video = stream(&streams, "video");
    assert_eq!(
        [
            "profile",
            "pix_fmt",
            "width",
            "sample_aspect_ratio",
            "color_primaries",
            "color_transfer",
            "color_space"
        ]
        .map(|k| video[k].as_str()),
        ["High 10 Intra", "yuv420p10le", "240", "4:3", "bt709", "bt709", "bt709"]
    );
    let audio = stream(&streams, "audio");
    assert_eq!(
        (audio["codec_name"].as_str(), audio["sample_rate"].as_str()),
        ("pcm_s24le", "48000")
    );
    assert!(format["format_name"].starts_with("mov"), "{format:?}");
    assert_eq!(
        (
            format["title"].as_str(),
            format["artist"].as_str(),
            format["description"].as_str()
        ),
        ("제목", "작성자", "설명")
    );
    // 모든 프레임이 그대로 들어 있다(4:3 픽셀로 좁혀 담아 번호는 읽지 않는다).
    assert_eq!(video["nb_frames"], "30");
}

/// 이 FFmpeg로 이 기계에서 하드웨어 H.264 인코더가 돈다(가상 머신 실행기에는 하드웨어가 없을 수 있다).
fn hardware_encoder_runs(tools: &FfmpegTools) -> bool {
    HARDWARE_H264.is_some_and(|encoder| {
        Command::new(&tools.ffmpeg)
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                "color=s=64x64:d=0.1",
            ])
            .args(["-c:v", encoder, "-f", "null", "-"])
            .status()
            .is_ok_and(|s| s.success())
    })
}

/// x264로 인코딩한 H.264다(x264는 스트림에 자기 이름과 설정을 적는다).
fn written_by_x264(path: &Path) -> bool {
    fs::read(path).unwrap().windows(11).any(|w| w == b"x264 - core")
}

#[test]
fn hardware_h264_falls_back_to_x264_when_the_encoder_does_not_start() {
    let fx = Fixture::new();
    let hardware = ExportSettings {
        hardware: true,
        ..settings(Format::H264)
    };
    let out = fx.path("하드웨어.mp4");
    assert_eq!(
        fx.export(fx.plan(), &out, &hardware),
        ExportStatus::Succeeded(out.clone())
    );
    let (streams, _) = fx.probe(&out);
    let video = stream(&streams, "video");
    assert_eq!(
        ["codec_name", "profile", "width", "nb_frames"].map(|k| video[k].as_str()),
        ["h264", "High", "320", "30"]
    );
    assert_eq!(written_by_x264(&out), !hardware_encoder_runs(&fx.tools));
    // VideoToolbox는 8K H.264를 시작하지 못한다: 같은 것을 x264로 다시 해서 내보낸다.
    let big = fx.path("8K.mp4");
    let plan = kit::project_keeping(fx.clip(), &[(0, 5)]).render_plan().unwrap();
    let s = ExportSettings {
        frame_size: Some((8192, 4320)),
        ..hardware
    };
    assert_eq!(fx.export(plan, &big, &s), ExportStatus::Succeeded(big.clone()));
    let (streams, _) = fx.probe(&big);
    let video = stream(&streams, "video");
    assert_eq!(
        ["width", "height", "nb_frames"].map(|k| video[k].as_str()),
        ["8192", "4320", "5"]
    );
    assert!(written_by_x264(&big));
}

#[test]
fn prores_and_dnxhr_movies() {
    let fx = Fixture::new();
    for (profile, tag) in [(ProResProfile::Proxy, "apco"), (ProResProfile::Hq, "apch")] {
        let out = fx.path(&format!("{tag}.mov"));
        let s = ExportSettings {
            prores: profile,
            ..settings(Format::ProRes)
        };
        assert_eq!(fx.export(fx.plan(), &out, &s), ExportStatus::Succeeded(out.clone()));
        let (streams, _) = fx.probe(&out);
        let video = stream(&streams, "video");
        assert_eq!(
            (
                video["codec_tag_string"].as_str(),
                video["pix_fmt"].as_str(),
                video["color_primaries"].as_str()
            ),
            (tag, "yuv422p10le", "bt709")
        );
        assert_eq!(stream(&streams, "audio")["codec_name"], "pcm_s16le");
        assert_eq!(
            kit::decode_frame_numbers(&fx.tools, &out),
            (0..30).collect::<Vec<u32>>()
        );
    }

    // DNxHR HQX(10비트) + 5.1.
    let out = fx.path("dnxhr.mov");
    let s = ExportSettings {
        dnxhr: DnxhrProfile::Hqx,
        channels: 6,
        sample_size: SampleSize::Int24,
        ..settings(Format::DnxHr)
    };
    // DNxHR은 작은 크기를 받지 않으므로 1280×720으로 내보낸다.
    let s = ExportSettings {
        frame_size: Some((1280, 720)),
        ..s
    };
    assert_eq!(fx.export(fx.plan(), &out, &s), ExportStatus::Succeeded(out.clone()));
    let (streams, _) = fx.probe(&out);
    let video = stream(&streams, "video");
    assert_eq!(
        (
            video["codec_tag_string"].as_str(),
            video["profile"].as_str(),
            video["pix_fmt"].as_str()
        ),
        ("AVdh", "DNXHR HQX", "yuv422p10le")
    );
    let audio = stream(&streams, "audio");
    assert_eq!(
        (
            audio["channels"].as_str(),
            audio["channel_layout"].as_str(),
            audio["codec_name"].as_str()
        ),
        ("6", "5.1", "pcm_s24le")
    );
}

#[test]
fn prores_4444_keeps_the_alpha_of_empty_places() {
    let fx = Fixture::new();
    let out = fx.path("알파.mov");
    let s = ExportSettings {
        prores: ProResProfile::P4444,
        alpha: true,
        ..settings(Format::ProRes)
    };
    assert_eq!(
        fx.export(fx.plan_with_gap(), &out, &s),
        ExportStatus::Succeeded(out.clone())
    );
    let (streams, _) = fx.probe(&out);
    let video = stream(&streams, "video");
    assert_eq!(video["codec_tag_string"], "ap4h");
    assert!(video["pix_fmt"].starts_with("yuva444p"), "{video:?}");
    // 클립이 있는 곳은 불투명하고 빈 곳(10–20)은 투명하다.
    let alpha = fx.alpha(&out, false);
    assert_eq!(alpha.len(), 30);
    for (n, a) in alpha.iter().enumerate() {
        if (10..20).contains(&n) {
            assert!(*a < 8, "frame {n}: {a}");
        } else {
            assert!(*a > 247, "frame {n}: {a}");
        }
    }
}

#[test]
fn motion_jpeg_movie() {
    let fx = Fixture::new();
    let out = fx.path("mjpeg.mov");
    assert_eq!(
        fx.export(fx.plan(), &out, &settings(Format::Mjpeg)),
        ExportStatus::Succeeded(out.clone())
    );
    let (streams, _) = fx.probe(&out);
    assert_eq!(stream(&streams, "video")["codec_name"], "mjpeg");
    assert_eq!(stream(&streams, "audio")["codec_name"], "pcm_s16le");
    assert_eq!(
        kit::decode_frame_numbers(&fx.tools, &out),
        (0..30).collect::<Vec<u32>>()
    );
}

#[test]
fn image_sequences_are_numbered_stills() {
    let fx = Fixture::new();
    let plan = fx.plan();
    for (format, codec, pix_fmt) in [
        (Format::Png, "png", "rgb24"),
        (Format::Tiff, "tiff", "rgb24"),
        (Format::Bmp, "bmp", "bgr24"),
        (Format::Jpeg, "mjpeg", "yuvj444p"),
        (Format::Targa, "targa", "bgr24"),
        (Format::Dpx, "dpx", "gbrp10le"),
        (Format::OpenExr, "exr", "gbrpf16le"),
    ] {
        let s = settings(format);
        let ext = s.extension();
        let destination = fx.path(&format!("그림 {ext}.{ext}"));
        let first = fx.path(&format!("그림 {ext}000.{ext}"));
        assert_eq!(
            fx.export(plan.clone(), &destination, &s),
            ExportStatus::Succeeded(first.clone()),
            "{format:?}"
        );
        assert!(!destination.exists());
        let (streams, _) = fx.probe(&first);
        assert_eq!(
            (streams[0]["codec_name"].as_str(), streams[0]["pix_fmt"].as_str()),
            (codec, pix_fmt),
            "{format:?}"
        );
        // 0번부터 29번까지 30장, 저마다 그 프레임이다.
        let pattern = fx.path(&format!("그림 {ext}%03d.{ext}"));
        let numbers = kit::run(
            Command::new(&fx.tools.ffmpeg)
                .args(["-hide_banner", "-loglevel", "error", "-start_number", "0", "-i"])
                .arg(&pattern)
                .args(["-f", "rawvideo", "-pix_fmt", "gray", "pipe:1"]),
        );
        let numbers: Vec<u32> = numbers
            .as_chunks::<{ 320 * 180 }>()
            .0
            .iter()
            .map(|frame| kit::frame_number(frame, 320, 180, 1))
            .collect();
        if format == Format::OpenExr {
            // 선형 값이라 밝기가 다르지만 순서는 같다(번호 무늬는 흑백이라 그대로 읽힌다).
            assert_eq!(numbers.len(), 30);
        } else {
            assert_eq!(numbers, (0..30).collect::<Vec<u32>>(), "{format:?}");
        }
        assert!(fx.path(&format!("그림 {ext}029.{ext}")).exists());
        assert!(!fx.path(&format!("그림 {ext}030.{ext}")).exists());
    }
    // 임시 폴더는 남지 않는다.
    assert!(fx.files().iter().all(|f| !f.starts_with('.')), "{:?}", fx.files());
}

#[test]
fn open_exr_stores_linear_light() {
    let fx = Fixture::new();
    let plan = fx.plan();
    // 저장된 값 그대로 읽는다(회색으로 바꾸면 FFmpeg가 선형 값을 다시 굽힌다). 첫 면이 G다.
    let gray = |path: &Path| -> f64 {
        let raw = kit::run(
            Command::new(&fx.tools.ffmpeg)
                .args(["-hide_banner", "-loglevel", "error", "-i"])
                .arg(path)
                .args(["-f", "rawvideo", "-pix_fmt", "gbrpf32le", "pipe:1"]),
        );
        // 번호 무늬 아래의 고른 바탕(밝기 96).
        let row = 150 * 320;
        f64::from(kit::f32_samples(&raw)[row + 160])
    };
    let png = fx.path("p.png");
    assert!(matches!(
        fx.export(plan.clone(), &png, &settings(Format::Png)),
        ExportStatus::Succeeded(_)
    ));
    let exr = fx.path("e.exr");
    assert!(matches!(
        fx.export(plan, &exr, &settings(Format::OpenExr)),
        ExportStatus::Succeeded(_)
    ));
    let (srgb, linear) = (gray(&fx.path("p000.png")), gray(&fx.path("e000.exr")));
    let expected = ((srgb + 0.055) / 1.055).powf(2.4);
    assert!(
        srgb > 0.2 && (linear - expected).abs() < 0.02,
        "sRGB {srgb}, linear {linear}"
    );
}

#[test]
fn image_sequences_keep_alpha_and_never_overwrite() {
    let fx = Fixture::new();
    // PNG 알파: 빈 곳이 투명하다.
    let s = ExportSettings {
        alpha: true,
        ..settings(Format::Png)
    };
    let destination = fx.path("알파.png");
    assert!(matches!(
        fx.export(fx.plan_with_gap(), &destination, &s),
        ExportStatus::Succeeded(_)
    ));
    let alpha = fx.alpha(&fx.path("알파%03d.png"), true);
    assert_eq!(alpha.len(), 30);
    assert!(alpha[..10].iter().chain(&alpha[20..]).all(|a| *a == 255), "{alpha:?}");
    assert!(alpha[10..20].iter().all(|a| *a == 0), "{alpha:?}");

    // 첫 그림이나 마지막 그림의 이름이 있으면 시작하지 않는다.
    for name in ["겹침000.png", "겹침029.png"] {
        let taken = fx.path(name);
        fs::write(&taken, b"user file").unwrap();
        let before = fx.files();
        assert_eq!(
            ExportJob::start(&fx.tools, fx.plan(), &fx.path("겹침.png"), &s, || {}).err(),
            Some(ExportError::DestinationExists(taken.clone()))
        );
        assert_eq!(fx.files(), before);
        assert_eq!(fs::read(&taken).unwrap(), b"user file");
        fs::remove_file(taken).unwrap();
    }

    // 가운데 이름만 있으면 렌더링은 하되 붙이지 않고, 붙인 이름을 모두 거둔다.
    let fresh = fx.path("새 그림.png");
    fs::write(fx.path("새 그림015.png"), b"user file").unwrap();
    let before = fx.files();
    assert_eq!(
        fx.export(fx.plan(), &fresh, &settings(Format::Png)),
        ExportStatus::Failed(ExportError::DestinationExists(fx.path("새 그림015.png")))
    );
    assert_eq!(fx.files(), before);
    assert_eq!(fs::read(fx.path("새 그림015.png")).unwrap(), b"user file");
}

#[test]
fn cancelling_an_image_sequence_leaves_nothing() {
    let fx = Fixture::new();
    let info = fx.clip();
    // 12초짜리를 1920×1080 PNG로: 끝나기 전에 취소할 수 있게 느리다.
    let long = fx.path("긴 원본.mp4");
    kit::make_clip(&fx.tools, &long, &ClipSpec::standard());
    let plan = kit::project_keeping(probe(&fx.tools, &long).unwrap(), &[(0, 360)])
        .render_plan()
        .unwrap();
    let s = ExportSettings {
        frame_size: Some((1920, 1080)),
        ..settings(Format::Png)
    };
    let job = ExportJob::start(&fx.tools, plan, &fx.path("취소.png"), &s, || {}).unwrap();
    let started = Instant::now();
    while !matches!(job.status(), ExportStatus::Running { progress } if progress > 0.0) {
        assert!(
            matches!(job.status(), ExportStatus::Running { .. }),
            "{:?}",
            job.status()
        );
        assert!(started.elapsed() < Duration::from_secs(30), "no progress was reported");
        sleep(Duration::from_millis(5));
    }
    job.cancel();
    assert_eq!(job.wait(), ExportStatus::Cancelled);
    let mut want = vec![
        "긴 원본.mp4".to_string(),
        info.path.file_name().unwrap().to_str().unwrap().to_string(),
    ];
    want.sort();
    assert_eq!(fx.files(), want);
}

#[test]
fn animated_gif_loops_at_its_own_rate() {
    let fx = Fixture::new();
    let out = fx.path("움짤.gif");
    let s = ExportSettings {
        frame_rate: katarina_core::FrameRate::new(15, 1),
        ..settings(Format::Gif)
    };
    assert_eq!(fx.export(fx.plan(), &out, &s), ExportStatus::Succeeded(out.clone()));
    let (streams, format) = fx.probe(&out);
    assert_eq!(streams.len(), 1, "no audio in a GIF");
    assert_eq!(streams[0]["codec_name"], "gif");
    assert_eq!(format["format_name"], "gif");
    assert!(
        (format["duration"].parse::<f64>().unwrap() - 1.0).abs() < 0.011,
        "{format:?}"
    );
    // 15fps는 30fps 원본의 짝수 프레임이다.
    assert_eq!(
        kit::decode_frame_numbers(&fx.tools, &out),
        (0..30).step_by(2).collect::<Vec<u32>>()
    );
}

#[test]
fn audio_only_formats() {
    let fx = Fixture::new();
    let plan = fx.plan();
    for (format, name, codec, format_name, extra) in [
        (Format::Wav, "소리.wav", "pcm_s24le", "wav", SampleSize::Int24),
        (Format::Aiff, "소리.aif", "pcm_f32be", "aiff", SampleSize::Float32),
        (Format::Flac, "소리.flac", "flac", "flac", SampleSize::Int24),
        (Format::Aac, "소리.m4a", "aac", "mov", SampleSize::Int16),
        (Format::Aac, "소리.aac", "aac", "aac", SampleSize::Int16),
        (Format::Mp3, "소리.mp3", "mp3", "mp3", SampleSize::Int16),
    ] {
        let out = fx.path(name);
        let s = ExportSettings {
            sample_size: extra,
            ..settings(format)
        };
        assert_eq!(
            fx.export(plan.clone(), &out, &s),
            ExportStatus::Succeeded(out.clone()),
            "{name}"
        );
        let (streams, format) = fx.probe(&out);
        assert_eq!(streams.len(), 1, "{name}: {streams:?}");
        assert_eq!(streams[0]["codec_name"], codec, "{name}");
        assert!(format["format_name"].starts_with(format_name), "{name}: {format:?}");
        // 신호음 0번과 1번이 0초와 0.5초에 들린다.
        let audio = kit::decode_audio_by_time(&fx.tools, &out, 48_000);
        let onsets: Vec<usize> = kit::find_bursts(&audio, 48_000).iter().map(|b| b.onset).collect();
        if name.ends_with(".aac") {
            // ADTS에는 인코더 지연을 알릴 곳이 없어 1024샘플 늦게 들린다.
            assert_eq!(onsets.len(), 2, "{name}");
        } else {
            assert_eq!(audio.len(), 48_000, "{name}");
            assert!(
                onsets.len() == 2 && onsets[0] <= 96 && onsets[1].abs_diff(24_000) <= 96,
                "{name}: {onsets:?}"
            );
        }
    }
    let (streams, _) = fx.probe(&fx.path("소리.flac"));
    assert_eq!(streams[0]["bits_per_raw_sample"], "24");
}

/// 시퀀스와 다른 샘플 레이트로 담아도 끝까지 담는다: 원본 레이트마다, 형식마다 길이와 마지막 신호음을 본다.
#[test]
fn a_different_output_sample_rate_keeps_the_ending() {
    let fx = Fixture::new();
    for source_rate in [44_100, 48_000] {
        let clip = fx.path(&format!("원본{source_rate}.mp4"));
        let spec = ClipSpec {
            frames: 150,
            audio: Some(source_rate),
            ..ClipSpec::standard()
        };
        kit::make_clip(&fx.tools, &clip, &spec);
        let info = probe(&fx.tools, &clip).unwrap();
        // 통째로 놓은 것과, 자르고 이어 붙인 것.
        for (cut, keep, frames) in [("전체", vec![(0, 150)], 150), ("컷", vec![(0, 60), (90, 150)], 120)] {
            let plan = kit::project_keeping(info.clone(), &keep).render_plan().unwrap();
            assert_eq!(plan.sample_rate, source_rate);
            for (format, ext) in [
                (Format::Mp3, "mp3"),
                (Format::Aac, "m4a"),
                (Format::Wav, "wav"),
                (Format::Flac, "flac"),
                (Format::H264, "mp4"),
            ] {
                for rate in [44_100, 48_000] {
                    let out = fx.path(&format!("{source_rate}-{cut}-{rate}.{ext}"));
                    let s = ExportSettings {
                        sample_rate: Some(rate),
                        ..settings(format)
                    };
                    let what = format!("{source_rate} {cut} -> {ext} {rate}");
                    assert_eq!(
                        fx.export(plan.clone(), &out, &s),
                        ExportStatus::Succeeded(out.clone()),
                        "{what}"
                    );
                    let audio = kit::decode_audio_by_time(&fx.tools, &out, 48_000);
                    // 30fps라 한 프레임이 1600샘플이다. MP3·AAC는 끝을 한 패킷쯤 채운다.
                    assert!(audio.len().abs_diff(frames * 1600) <= 2400, "{what}: {}", audio.len());
                    let last = kit::find_bursts(&audio, 48_000).last().unwrap().onset;
                    assert!(last.abs_diff((frames - 15) * 1600) <= 96, "{what}: {last}");
                }
            }
        }
    }
}

/// 소리만 내보낼 때의 진행률은 `total_size=` 줄을 예상 크기와 견준다. 실제 FFmpeg가 그 줄을 쓰고 마지막
/// 값이 예상 크기(PCM은 정확하다)와 맞는지 본다.
#[test]
fn audio_only_progress_is_reported_as_size() {
    let fx = Fixture::new();
    let (plan, s) = (fx.plan(), settings(Format::Wav));
    let output = Command::new(&fx.tools.ffmpeg)
        .args(build_args(&plan, &s, &fx.path("x.wav")))
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let stdout = String::from_utf8_lossy(&output.stdout);
    let last: u64 = stdout
        .lines()
        .filter_map(|l| l.strip_prefix("total_size="))
        .filter_map(|v| v.trim().parse().ok())
        .next_back()
        .unwrap_or_else(|| panic!("{stdout}"));
    let expected = s.estimated_bytes(&plan).unwrap();
    assert_eq!(expected, 48_000 * 2 * 2);
    assert!(last >= expected && last - expected < 200, "{last} {expected}");
}

#[test]
fn exports_do_not_copy_the_source_files_chapters_or_tags() {
    let fx = Fixture::new();
    // 제목·설명 태그와 챕터 둘이 있는 원본.
    let plain = fx.clip();
    let source = fx.path("챕터.mp4");
    let chapters = fx.path("chapters.txt");
    fs::write(
        &chapters,
        ";FFMETADATA1\ntitle=원본 제목\ncomment=원본 설명\n\
         [CHAPTER]\nTIMEBASE=1/1000\nSTART=0\nEND=500\ntitle=하나\n\
         [CHAPTER]\nTIMEBASE=1/1000\nSTART=500\nEND=1000\ntitle=둘\n",
    )
    .unwrap();
    kit::run(
        Command::new(&fx.tools.ffmpeg)
            .args(["-hide_banner", "-loglevel", "error", "-y", "-i"])
            .arg(&plain.path)
            .arg("-i")
            .arg(&chapters)
            .args(["-map_metadata", "1", "-map_chapters", "1", "-c", "copy"])
            .arg(&source),
    );
    let info = probe(&fx.tools, &source).unwrap();
    let plan = kit::project_keeping(info, &[(0, 30)]).render_plan().unwrap();
    for (mux, name) in [(Mux::Mp4, "결과.mp4"), (Mux::QuickTime, "결과.mov")] {
        let out = fx.path(name);
        let status = fx.export(
            plan.clone(),
            &out,
            &ExportSettings {
                mux,
                ..settings(Format::H264)
            },
        );
        assert!(matches!(status, ExportStatus::Succeeded(_)), "{status:?}");
        let listed = kit::run(
            Command::new(&fx.tools.ffprobe)
                .args([
                    "-v",
                    "error",
                    "-show_chapters",
                    "-show_entries",
                    "format_tags",
                    "-of",
                    "default=nw=1",
                ])
                .arg(&out),
        );
        let listed = String::from_utf8(listed).unwrap();
        assert!(
            !listed.contains("원본"),
            "{name}: the source tags were copied:\n{listed}"
        );
        assert!(
            !listed.contains("[CHAPTER]"),
            "{name}: the source chapters were copied:\n{listed}"
        );
    }
    // 사용자가 채운 메타데이터는 그대로 쓴다.
    let mut filled = settings(Format::H264);
    filled.metadata = Metadata {
        title: "새 제목".into(),
        ..Metadata::default()
    };
    let out = fx.path("채움.mp4");
    assert!(matches!(fx.export(plan, &out, &filled), ExportStatus::Succeeded(_)));
    assert_eq!(fx.probe(&out).1.get("title").map(String::as_str), Some("새 제목"));
}
