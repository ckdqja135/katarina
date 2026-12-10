//! 실제로 MP4를 내보내 결과 파일을 판독한다.
//!
//! # 싱크 측정 방법
//!
//! 합성 소스에서 `k`번 신호음은 소스 프레임 `15k`가 화면에 나타나는 순간
//! 시작한다. 내보낸 파일에서
//!
//! - 영상은 프레임마다 그려진 번호를 읽어 소스 프레임 `15k`가 **몇 번째
//!   출력 프레임**인지 찾고(재생 시각 = 번호 ÷ fps),
//! - 오디오는 컨테이너 타임스탬프대로 디코딩한 파형에서 `k`번 신호음이
//!   **몇 번째 샘플**에서 시작하는지 찾는다(재생 시각 = 샘플 ÷ 48000).
//!
//! 두 시각의 차이가 그 지점의 A/V 오차다. 영상과 오디오를 각각 출력 파일에서
//! 직접 판독하므로 편집 모델의 계산에 기대지 않는다.
//!
//! # 허용 오차: 2ms(96샘플)
//!
//! - 샘플 경계 반올림: 컷마다 최대 0.5샘플(0.01ms), 누적 없음.
//! - 시작점 검출: 사인파가 진폭의 30%에 닿는 데 걸리는 시간. 400Hz에서 약 6샘플(0.12ms).
//! - AAC 인코딩: 짧은 블록(128샘플)의 프리에코가 시작점을 조금 앞당길 수 있다.
//!
//! AAC 프라이밍 지연(1024샘플, 21.3ms)을 잘못 처리하거나 한 프레임(33ms)이
//! 밀리면 이 범위를 크게 벗어나므로 검출된다.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread::sleep;
use std::time::{Duration, Instant};

use katarina_core::{EditCommand, FrameRate, Hdr, MediaInfo, Project, RenderPlan, SeqFrame, Tick};
use katarina_export::{ExportError, ExportJob, ExportSettings, ExportStatus, build_args};
use katarina_media::{FfmpegTools, probe};
use katarina_testkit::{self as kit, Burst, ClipSpec};

const SYNC_TOLERANCE_SAMPLES: f64 = 96.0;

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
        probe(&self.tools, &path).unwrap()
    }

    fn plan(&self, info: &MediaInfo, keep: &[(i64, i64)]) -> RenderPlan {
        kit::project_keeping(info.clone(), keep).render_plan().unwrap()
    }

    fn start(&self, plan: RenderPlan, destination: &Path, settings: &ExportSettings) -> Result<ExportJob, ExportError> {
        ExportJob::start(&self.tools, plan, destination, settings, || {})
    }

    /// 빠른 설정으로 내보내고 끝날 때까지 기다린다.
    fn export(&self, plan: RenderPlan, destination: &Path) -> ExportStatus {
        self.start(plan, destination, &fast()).expect("export starts").wait()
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

    /// ffprobe로 스트림 항목을 읽는다. 스트림마다 `key=value` 묶음 하나.
    fn streams(&self, path: &Path) -> Vec<std::collections::HashMap<String, String>> {
        let out = kit::run(
            Command::new(&self.tools.ffprobe)
                .args([
                    "-v",
                    "error",
                    "-show_entries",
                    "stream=codec_type,codec_name,start_time,nb_frames,pix_fmt,time_base,color_transfer,width,height,r_frame_rate,channels,sample_rate,profile",
                ])
                .args(["-of", "default=nw=1"])
                .arg(path),
        );
        let mut streams: Vec<std::collections::HashMap<String, String>> = Vec::new();
        for line in String::from_utf8(out).unwrap().lines() {
            let (key, value) = line.split_once('=').unwrap();
            if streams.last().is_none_or(|s| s.contains_key(key)) {
                streams.push(Default::default());
            }
            streams.last_mut().unwrap().insert(key.to_string(), value.to_string());
        }
        streams
    }

    /// 영상 프레임의 타임스탬프가 정확히 `n / fps`초인지 확인한다.
    fn assert_video_on_grid(&self, path: &Path, rate: FrameRate, frames: usize) {
        let out = kit::run(
            Command::new(&self.tools.ffprobe)
                .args([
                    "-v",
                    "error",
                    "-select_streams",
                    "v:0",
                    "-show_entries",
                    "stream=time_base:frame=pts",
                    "-of",
                    "csv=p=0",
                ])
                .arg(path),
        );
        let text = String::from_utf8(out).unwrap();
        let mut pts: Vec<i128> = Vec::new();
        let mut time_base = (0, 0);
        for field in text.lines().map(|l| l.trim_matches(',')) {
            match field.split_once('/') {
                Some((n, d)) => time_base = (n.parse().unwrap(), d.parse().unwrap()),
                None => pts.push(field.parse().unwrap()),
            }
        }
        assert_eq!(pts.len(), frames, "frame count");
        let (tb_num, tb_den): (i128, i128) = time_base;
        for (n, pts) in pts.iter().enumerate() {
            // pts × tb == n × den / num 을 정수로 비교한다.
            assert_eq!(
                pts * tb_num * i128::from(rate.num()),
                n as i128 * i128::from(rate.den()) * tb_den,
                "frame {n} is off the grid"
            );
        }
    }
}

fn fast() -> ExportSettings {
    ExportSettings {
        preset: "veryfast".into(),
        ..ExportSettings::default()
    }
}

fn frame_ranges(ranges: &[(u32, u32)]) -> Vec<u32> {
    ranges.iter().flat_map(|&(a, b)| a..b).collect()
}

/// 출력 파일에서 잰 A/V 오차(샘플 단위, 오디오가 늦으면 양수). 신호음 순번과 함께 돌려준다.
fn av_offsets(frames: &[u32], bursts: &[Burst], rate: FrameRate) -> Vec<(i64, f64)> {
    bursts
        .iter()
        .filter_map(|burst| {
            let source_frame = (burst.index() * kit::BURST_EVERY) as u32;
            let output_frame = frames.iter().position(|n| *n == source_frame)?;
            let video_sample = output_frame as f64 * 48_000.0 * f64::from(rate.den()) / f64::from(rate.num());
            Some((burst.index(), burst.onset as f64 - video_sample))
        })
        .collect()
}

fn assert_in_sync(label: &str, offsets: &[(i64, f64)]) {
    let worst = offsets.iter().map(|(_, o)| o.abs()).fold(0.0, f64::max);
    println!(
        "{label}: {} sync points, worst |A-V| = {worst:.1} samples ({:.3} ms)",
        offsets.len(),
        worst / 48.0
    );
    assert!(
        worst <= SYNC_TOLERANCE_SAMPLES,
        "{label}: A/V offset {worst} samples: {offsets:?}"
    );
}

#[test]
fn spec_example_drops_the_middle_from_video_and_audio() {
    let fx = Fixture::new();
    let info = fx.clip("원본 영상.mp4", &ClipSpec::standard());
    let source_bytes = fs::read(&info.path).unwrap();
    let rate = info.frame_rate;

    // 0~12초를 4초·8초에서 나누고 가운데를 지운다.
    let out = fx.path("결과 영상.mp4");
    assert_eq!(
        fx.export(fx.plan(&info, &[(0, 120), (240, 360)]), &out),
        ExportStatus::Succeeded(out.clone())
    );

    // 컨테이너: H.264 + AAC, 둘 다 0초에서 시작, 영상 240프레임.
    let streams = fx.streams(&out);
    assert_eq!(streams.len(), 2);
    assert_eq!(
        (
            streams[0]["codec_name"].as_str(),
            streams[0]["pix_fmt"].as_str(),
            streams[0]["nb_frames"].as_str()
        ),
        ("h264", "yuv420p", "240")
    );
    assert_eq!(streams[1]["codec_name"], "aac");
    assert_eq!(
        (streams[0]["start_time"].as_str(), streams[1]["start_time"].as_str()),
        ("0.000000", "0.000000")
    );

    // 영상: 소스 0~119 뒤에 바로 240~359. 타임스탬프는 정확히 격자 위.
    let frames = kit::decode_frame_numbers(&fx.tools, &out);
    assert_eq!(frames, frame_ranges(&[(0, 120), (240, 360)]));
    fx.assert_video_on_grid(&out, rate, 240);

    // 오디오: 정확히 8초. 지운 구간의 신호음(8~15번)은 없고 나머지는 순서대로 있다.
    let audio = kit::decode_audio_by_time(&fx.tools, &out, 48_000);
    assert_eq!(audio.len(), 8 * 48_000);
    let bursts = kit::find_bursts(&audio, 48_000);
    let indices: Vec<i64> = bursts.iter().map(Burst::index).collect();
    assert_eq!(indices, (0..8).chain(16..24).collect::<Vec<_>>());
    for burst in &bursts {
        assert!(
            (burst.len as i64 - 2880).abs() <= 96,
            "burst was cut short or stretched: {burst:?}"
        );
    }

    // 싱크: 모든 신호음이 자기 프레임과 같은 시각에 나온다. 컷 직후(16번, 정확히 4초)도 포함.
    let offsets = av_offsets(&frames, &bursts, rate);
    assert_eq!(offsets.len(), 16);
    assert_in_sync("30fps, middle removed", &offsets);
    let after_cut = bursts[8];
    assert!(
        (after_cut.onset as f64 - 4.0 * 48_000.0).abs() <= SYNC_TOLERANCE_SAMPLES,
        "{after_cut:?}"
    );

    // 원본은 그대로다.
    assert_eq!(fs::read(&info.path).unwrap(), source_bytes);
    assert_eq!(fx.files(), ["결과 영상.mp4", "원본 영상.mp4"]);
}

#[test]
fn ntsc_cuts_off_the_sample_grid_stay_in_sync() {
    let fx = Fixture::new();
    let info = fx.clip("ntsc.mp4", &ClipSpec::ntsc());
    let rate = info.frame_rate;

    // 신호음 한가운데를 자른다: 8번(소스 120에서 시작)은 한 프레임만 남고,
    // 16번(소스 240에서 시작)은 첫 프레임이 잘려 꼬리만 남는다. 둘이 출력에서 맞붙는다.
    let out = fx.path("out.mp4");
    assert_eq!(
        fx.export(fx.plan(&info, &[(100, 121), (241, 300)]), &out),
        ExportStatus::Succeeded(out.clone())
    );

    let frames = kit::decode_frame_numbers(&fx.tools, &out);
    assert_eq!(frames, frame_ranges(&[(100, 121), (241, 300)]));
    fx.assert_video_on_grid(&out, rate, 80);

    // 80프레임 = 128128샘플(프레임당 1601.6샘플이지만 경계 기준이라 정확하다).
    let audio = kit::decode_audio_by_time(&fx.tools, &out, 48_000);
    assert_eq!(audio.len() as i64, rate.sample_at_frame(80, 48_000));
    assert_eq!(audio.len(), 128_128);

    let bursts = kit::find_bursts(&audio, 48_000);
    assert_eq!(bursts.len(), 5, "{bursts:?}");
    // 맞붙은 신호음: 출력 프레임 20의 시작(32032번째 샘플)에서 시작하고,
    // 8번의 머리 1602샘플 + 16번의 꼬리 1278샘플 = 2880샘플 동안 이어진다.
    let joined = bursts[1];
    assert!(
        (joined.onset as f64 - 32_032.0).abs() <= SYNC_TOLERANCE_SAMPLES,
        "{joined:?}"
    );
    assert!(
        (joined.len as f64 - 2880.0).abs() <= SYNC_TOLERANCE_SAMPLES,
        "{joined:?}"
    );
    // 나머지는 온전한 신호음이고 자기 프레임과 같은 시각이다.
    let whole: Vec<Burst> = [0, 2, 3, 4].map(|i| bursts[i]).to_vec();
    assert_eq!(whole.iter().map(Burst::index).collect::<Vec<_>>(), [7, 17, 18, 19]);
    assert_in_sync("29.97fps, cuts inside bursts", &av_offsets(&frames, &whole, rate));
}

#[test]
fn many_cuts_do_not_accumulate_drift() {
    let fx = Fixture::new();
    let info = fx.clip("ntsc.mp4", &ClipSpec::ntsc());
    let rate = info.frame_rate;

    // 10프레임마다 7프레임만 남긴다: 컷 35번. 구간 길이를 따로 반올림했다면
    // 컷마다 최대 0.6샘플씩 쌓여 끝에서 20샘플쯤 어긋난다.
    let keep: Vec<(i64, i64)> = (0..36).map(|k| (k * 10, k * 10 + 7)).collect();
    let out = fx.path("out.mp4");
    assert_eq!(
        fx.export(fx.plan(&info, &keep), &out),
        ExportStatus::Succeeded(out.clone())
    );

    let frames = kit::decode_frame_numbers(&fx.tools, &out);
    let expected: Vec<u32> = keep.iter().flat_map(|&(a, b)| a as u32..b as u32).collect();
    assert_eq!(frames, expected);
    fx.assert_video_on_grid(&out, rate, 252);

    let audio = kit::decode_audio_by_time(&fx.tools, &out, 48_000);
    assert_eq!(audio.len() as i64, rate.sample_at_frame(252, 48_000));

    // 남은 구간 안에 온전히 들어 있는 신호음만 본다(소스 프레임 15k가 구간의 앞 5프레임 안).
    let bursts: Vec<Burst> = kit::find_bursts(&audio, 48_000)
        .into_iter()
        .filter(|b| (b.len as i64 - 2880).abs() <= 96 && (b.index() * kit::BURST_EVERY) % 10 <= 5)
        .collect();
    let offsets = av_offsets(&frames, &bursts, rate);
    assert!(offsets.len() >= 10, "{offsets:?}");
    assert_in_sync("29.97fps, 35 cuts", &offsets);
    // 마지막 싱크 지점이 첫 지점보다 더 어긋나지 않았다(검출 오차 범위 안).
    let (first, last) = (offsets.first().unwrap().1, offsets.last().unwrap().1);
    assert!((last - first).abs() <= 12.0, "drift from {first} to {last} samples");
}

#[test]
fn distant_segments_use_separate_inputs_and_still_line_up() {
    let fx = Fixture::new();
    let info = fx.clip("clip.mp4", &ClipSpec::standard());
    // 앞 0.5초와 뒤 1초만 남긴다. 간격이 10.5초라 뒤 구간은 별도 입력으로 탐색해 읽는다.
    let plan = fx.plan(&info, &[(0, 15), (330, 360)]);
    let out = fx.path("out.mp4");
    assert_eq!(fx.export(plan, &out), ExportStatus::Succeeded(out.clone()));

    let frames = kit::decode_frame_numbers(&fx.tools, &out);
    assert_eq!(frames, frame_ranges(&[(0, 15), (330, 360)]));
    let audio = kit::decode_audio_by_time(&fx.tools, &out, 48_000);
    assert_eq!(audio.len(), 45 * 1600);
    let bursts = kit::find_bursts(&audio, 48_000);
    assert_eq!(bursts.iter().map(Burst::index).collect::<Vec<_>>(), [0, 22, 23]);
    assert_in_sync("two inputs", &av_offsets(&frames, &bursts, info.frame_rate));
}

#[test]
fn video_without_audio_exports_video_only() {
    let fx = Fixture::new();
    let info = fx.clip(
        "오디오 없는 영상.mp4",
        &ClipSpec {
            frames: 90,
            ..ClipSpec::standard()
        }
        .without_audio(),
    );
    let out = fx.path("소리 없음 결과.mp4");
    assert_eq!(
        fx.export(fx.plan(&info, &[(10, 30), (60, 90)]), &out),
        ExportStatus::Succeeded(out.clone())
    );
    let streams = fx.streams(&out);
    assert_eq!(streams.len(), 1);
    assert_eq!(streams[0]["codec_type"], "video");
    assert_eq!(
        kit::decode_frame_numbers(&fx.tools, &out),
        frame_ranges(&[(10, 30), (60, 90)])
    );
    fx.assert_video_on_grid(&out, info.frame_rate, 50);
}

#[test]
fn a_late_audio_stream_keeps_its_offset() {
    let fx = Fixture::new();
    let base = fx.clip(
        "base.mp4",
        &ClipSpec {
            frames: 90,
            ..ClipSpec::standard()
        },
    );
    // 오디오가 0.5초 늦게 시작하는 소스: 0번 신호음은 소스 프레임 15와 함께 나온다.
    let late = fx.path("late.mp4");
    let src = base.path.to_str().unwrap();
    kit::run(
        Command::new(&fx.tools.ffmpeg)
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-i",
                src,
                "-itsoffset",
                "0.5",
                "-i",
                src,
            ])
            .args(["-map", "0:v", "-map", "1:a", "-c", "copy"])
            .arg(&late),
    );
    let info = probe(&fx.tools, &late).unwrap();

    let out = fx.path("out.mp4");
    assert_eq!(
        fx.export(fx.plan(&info, &[(6, 90)]), &out),
        ExportStatus::Succeeded(out.clone())
    );
    let frames = kit::decode_frame_numbers(&fx.tools, &out);
    assert_eq!(frames, frame_ranges(&[(6, 90)]));
    let bursts = kit::find_bursts(&kit::decode_audio_by_time(&fx.tools, &out, 48_000), 48_000);
    // 소스에서 0번 신호음은 0.5초(프레임 15)에 들린다. 6프레임을 잘라냈으니 출력에서는 프레임 9의 시각이다.
    assert_eq!(bursts[0].index(), 0);
    assert!(
        (bursts[0].onset as f64 - 9.0 * 1600.0).abs() <= SYNC_TOLERANCE_SAMPLES,
        "{:?}",
        bursts[0]
    );
}

#[test]
fn existing_files_and_the_source_are_never_overwritten() {
    let fx = Fixture::new();
    let info = fx.clip(
        "source.mp4",
        &ClipSpec {
            frames: 60,
            ..ClipSpec::standard()
        },
    );
    let source_bytes = fs::read(&info.path).unwrap();
    let plan = fx.plan(&info, &[(0, 30)]);

    // 목적지가 원본과 같은 파일(다른 표기 포함).
    let alias = fx.dir.path().join(".").join("source.mp4");
    for destination in [&info.path, &alias] {
        let error = fx.start(plan.clone(), destination, &fast()).err().unwrap();
        assert!(matches!(error, ExportError::DestinationIsSource(_)), "{error:?}");
    }

    // 목적지에 이미 사용자 파일이 있다.
    let existing = fx.path("이미 있는 파일.mp4");
    fs::write(&existing, b"precious user data").unwrap();
    assert_eq!(
        fx.start(plan.clone(), &existing, &fast()).err(),
        Some(ExportError::DestinationExists(existing.clone()))
    );

    // 없는 폴더.
    let nowhere = fx.path("없는 폴더").join("out.mp4");
    assert!(matches!(
        fx.start(plan.clone(), &nowhere, &fast()).err(),
        Some(ExportError::FolderMissing(_))
    ));

    assert_eq!(fs::read(&existing).unwrap(), b"precious user data");
    assert_eq!(fs::read(&info.path).unwrap(), source_bytes);
    assert_eq!(
        fx.files(),
        ["source.mp4", "이미 있는 파일.mp4"],
        "no temporary files left behind"
    );
}

#[test]
fn a_file_that_appears_during_rendering_is_left_alone() {
    let fx = Fixture::new();
    let info = fx.clip("source.mp4", &ClipSpec::standard());
    let out = fx.path("out.mp4");
    // 느린 설정으로 렌더링하는 동안 같은 이름의 파일이 생긴다.
    let slow = ExportSettings {
        preset: "veryslow".into(),
        ..ExportSettings::default()
    };
    let job = fx.start(fx.plan(&info, &[(0, 360)]), &out, &slow).unwrap();
    assert!(matches!(job.status(), ExportStatus::Running { .. }));
    fs::write(&out, b"written by someone else").unwrap();
    assert_eq!(
        job.wait(),
        ExportStatus::Failed(ExportError::DestinationExists(out.clone()))
    );
    assert_eq!(fs::read(&out).unwrap(), b"written by someone else");
    assert_eq!(fx.files(), ["out.mp4", "source.mp4"]);
}

#[test]
fn cancelling_removes_the_partial_file_and_touches_nothing_else() {
    let fx = Fixture::new();
    let info = fx.clip("source.mp4", &ClipSpec::standard());
    let source_bytes = fs::read(&info.path).unwrap();
    let out = fx.path("out.mp4");
    let slow = ExportSettings {
        preset: "placebo".into(),
        ..ExportSettings::default()
    };

    let job = fx.start(fx.plan(&info, &[(0, 360)]), &out, &slow).unwrap();
    // 렌더링 중에는 숨김 임시 파일만 있고 목적지에는 아무것도 없다.
    let started = Instant::now();
    while !matches!(job.status(), ExportStatus::Running { progress } if progress > 0.0) {
        assert!(
            matches!(job.status(), ExportStatus::Running { .. }),
            "finished before it could be cancelled: {:?}",
            job.status()
        );
        assert!(started.elapsed() < Duration::from_secs(30), "no progress was reported");
        sleep(Duration::from_millis(5));
    }
    assert!(!out.exists());
    assert_eq!(fx.files().len(), 2, "{:?}", fx.files());
    assert!(fx.files()[0].starts_with(".katarina-export-"), "{:?}", fx.files());

    let cancelled = Instant::now();
    job.cancel();
    assert_eq!(job.wait(), ExportStatus::Cancelled);
    assert!(
        cancelled.elapsed() < Duration::from_secs(2),
        "cancel took {:?}",
        cancelled.elapsed()
    );
    assert_eq!(fx.files(), ["source.mp4"]);
    assert_eq!(fs::read(&info.path).unwrap(), source_bytes);

    // 작업을 그냥 버려도(앱 종료) 같은 정리가 일어난다.
    let job = fx.start(fx.plan(&info, &[(0, 360)]), &out, &slow).unwrap();
    sleep(Duration::from_millis(100));
    drop(job);
    assert_eq!(fx.files(), ["source.mp4"]);

    // 취소한 뒤 같은 이름으로 다시 내보낼 수 있다.
    assert_eq!(
        fx.export(fx.plan(&info, &[(0, 30)]), &out),
        ExportStatus::Succeeded(out.clone())
    );
    assert_eq!(kit::decode_frame_numbers(&fx.tools, &out).len(), 30);
}

#[test]
fn failures_leave_no_output() {
    let fx = Fixture::new();
    let info = fx.clip(
        "source.mp4",
        &ClipSpec {
            frames: 60,
            ..ClipSpec::standard()
        },
    );
    let plan = fx.plan(&info, &[(0, 60)]);
    let out = fx.path("out.mp4");

    // FFmpeg가 없다.
    let no_tools = FfmpegTools {
        ffmpeg: fx.path("ffmpeg"),
        ffprobe: fx.path("ffprobe"),
    };
    let status = ExportJob::start(&no_tools, plan.clone(), &out, &fast(), || {})
        .unwrap()
        .wait();
    assert!(
        matches!(status, ExportStatus::Failed(ExportError::FfmpegUnavailable(_))),
        "{status:?}"
    );
    assert_eq!(fx.files(), ["source.mp4"]);

    // 가져온 뒤 원본이 손상됐다: FFmpeg가 오류로 끝난다.
    fs::write(&info.path, b"no longer a video").unwrap();
    let status = fx.export(plan.clone(), &out);
    assert!(
        matches!(status, ExportStatus::Failed(ExportError::EncodingFailed(_))),
        "{status:?}"
    );
    assert_eq!(fx.files(), ["source.mp4"]);

    // 원본이 사라졌다.
    fs::remove_file(&info.path).unwrap();
    assert_eq!(
        fx.start(plan, &out, &fast()).err(),
        Some(ExportError::SourceMissing(info.path.clone()))
    );
    assert!(fx.files().is_empty());
}

#[cfg(unix)]
#[test]
fn an_unwritable_folder_is_reported_before_rendering() {
    use std::os::unix::fs::PermissionsExt;

    let fx = Fixture::new();
    let info = fx.clip(
        "source.mp4",
        &ClipSpec {
            frames: 30,
            ..ClipSpec::standard()
        },
    );
    let locked = fx.path("읽기 전용");
    fs::create_dir(&locked).unwrap();
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o555)).unwrap();
    let error = fx
        .start(fx.plan(&info, &[(0, 30)]), &locked.join("out.mp4"), &fast())
        .err()
        .unwrap();
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(matches!(error, ExportError::FolderNotWritable { .. }), "{error:?}");
    assert_eq!(fs::read_dir(&locked).unwrap().count(), 0);
}

#[test]
fn progress_never_goes_backwards_and_empty_plans_are_refused() {
    let fx = Fixture::new();
    let info = fx.clip("source.mp4", &ClipSpec::standard());
    let out = fx.path("out.mp4");
    let job = fx.start(fx.plan(&info, &[(0, 360)]), &out, &fast()).unwrap();
    // FFmpeg는 진행률을 0.5초마다 알리므로, 빨리 끝나면 중간 값을 하나도 못 볼 수 있다.
    // 중간 값이 보이는지는 시간에 기대지 않는 아래 두 테스트가 확인한다.
    let mut last = 0.0;
    loop {
        match job.status() {
            ExportStatus::Running { progress } => {
                assert!((0.0..=1.0).contains(&progress));
                assert!(progress >= last, "progress went backwards");
                last = progress;
            }
            done => {
                assert_eq!(done, ExportStatus::Succeeded(out.clone()));
                break;
            }
        }
        sleep(Duration::from_millis(2));
    }

    let mut empty = fx.plan(&info, &[(0, 360)]);
    empty.segments.clear();
    empty.total_frames = 0;
    assert_eq!(
        fx.start(empty, &fx.path("empty.mp4"), &fast()).err(),
        Some(ExportError::NothingToExport)
    );
}

/// 진행률은 FFmpeg가 표준 출력에 쓰는 `frame=` 줄에서 읽는다. 실제 FFmpeg가 내보내기 인자를
/// 받으면 그 줄을 쓰고, 마지막 값이 출력 프레임 수인지 확인한다.
#[test]
fn ffmpeg_reports_progress_up_to_the_last_frame() {
    let fx = Fixture::new();
    let info = fx.clip("source.mp4", &ClipSpec::standard());
    let plan = fx.plan(&info, &[(0, 120), (240, 360)]);
    let output = Command::new(&fx.tools.ffmpeg)
        .args(build_args(&plan, &fast(), &fx.path("out.mp4")))
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let stdout = String::from_utf8_lossy(&output.stdout);
    let frames: Vec<i64> = stdout
        .lines()
        .filter_map(|line| line.strip_prefix("frame="))
        .map(|value| value.trim().parse().unwrap())
        .collect();
    assert_eq!(frames.last(), Some(&plan.total_frames), "{stdout}");
    assert_eq!(stdout.lines().last(), Some("progress=end"), "{stdout}");
}

/// 렌더링 도중 FFmpeg가 알린 프레임 수가 상태에 반영되는지, 끝나는 시점을 테스트가 정하는
/// 가짜 ffmpeg로 확인한다.
#[cfg(unix)]
#[test]
fn running_status_follows_the_reported_frames() {
    use std::os::unix::fs::PermissionsExt;

    let fx = Fixture::new();
    let info = fx.clip("source.mp4", &ClipSpec::standard());
    let gate = fx.path("finish");
    // 절반을 알린 뒤 gate 파일이 생길 때까지 기다렸다가, 출력 파일(마지막 인자)을 쓰고 끝낸다.
    let script = format!(
        "#!/bin/sh\nfor last; do :; done\necho frame=180\nwhile [ ! -e '{}' ]; do sleep 0.01; done\n\
         printf data > \"$last\"\necho frame=360\necho progress=end\n",
        gate.display()
    );
    let fake = fx.path("ffmpeg");
    fs::write(&fake, script).unwrap();
    fs::set_permissions(&fake, fs::Permissions::from_mode(0o755)).unwrap();
    let tools = FfmpegTools {
        ffmpeg: fake,
        ffprobe: fx.tools.ffprobe.clone(),
    };

    let out = fx.path("out.mp4");
    let job = ExportJob::start(&tools, fx.plan(&info, &[(0, 360)]), &out, &fast(), || {}).unwrap();
    let started = Instant::now();
    while job.status() != (ExportStatus::Running { progress: 0.5 }) {
        assert!(started.elapsed() < Duration::from_secs(10), "{:?}", job.status());
        sleep(Duration::from_millis(2));
    }
    fs::write(&gate, b"").unwrap();
    assert_eq!(job.wait(), ExportStatus::Succeeded(out.clone()));
    assert_eq!(fs::read(&out).unwrap(), b"data");
}

#[test]
fn other_rates_sizes_and_gaps_export_on_the_sequence_grid() {
    let fx = Fixture::new();
    let landscape = fx.clip(
        "가로 30fps.mp4",
        &ClipSpec {
            frames: 90,
            ..ClipSpec::standard()
        },
    );
    let portrait = fx.clip(
        "세로 24fps.mp4",
        &ClipSpec {
            frames: 72,
            rate: (24, 1),
            audio: Some(44_100),
            size: (180, 320),
            ..ClipSpec::standard()
        },
    );
    let mut project = Project::new();
    project.load_media(landscape);
    project.apply(EditCommand::Import(portrait)).unwrap();
    let portrait = project.assets()[1].id;
    // [30, 45)를 비우고, 끝(90)에 세로 영상 2초(시퀀스 60프레임)를 덮어쓴다.
    for at in [30, 45] {
        project.apply(EditCommand::AddEdit { at: SeqFrame(at) }).unwrap();
    }
    let middle = project.sequence().unwrap().video_tracks()[0].clips()[1].id;
    project.apply(EditCommand::Clear { clips: vec![middle] }).unwrap();
    project
        .apply(EditCommand::Overwrite {
            asset: portrait,
            source_in: Tick(0),
            frames: 60,
            at: SeqFrame(90),
        })
        .unwrap();
    let plan = project.render_plan().unwrap();
    assert_eq!(plan.total_frames, 150);

    let out = fx.path("섞은 결과.mp4");
    assert_eq!(fx.export(plan, &out), ExportStatus::Succeeded(out.clone()));
    let rate = FrameRate::new(30, 1).unwrap();
    fx.assert_video_on_grid(&out, rate, 150);

    let frames = kit::decode_gray(&fx.tools, &out, (320, 180));
    assert_eq!(frames.len(), 150);
    for (k, frame) in frames.iter().enumerate().take(90) {
        if (30..45).contains(&k) {
            assert!(frame.iter().all(|&p| p < 40), "frame {k} in the gap is not black");
        } else {
            assert_eq!(kit::content_columns(frame, 320, 180), (0, 320), "frame {k}");
            assert_eq!(kit::frame_number(frame, 320, 180, 1), k as u32);
        }
    }
    // 세로 영상은 가운데에 비율대로(폭 약 101) 놓이고 양옆은 검다.
    let portrait_numbers: Vec<u32> = frames[90..]
        .iter()
        .map(|frame| {
            let (left, right) = kit::content_columns(frame, 320, 180);
            assert!((98..=104).contains(&(right - left)), "{left}..{right}");
            assert!((left + right).abs_diff(320) <= 2, "not centred: {left}..{right}");
            kit::frame_number_in(frame, 320, 180, (left, right))
        })
        .collect();
    // 24fps 원본을 30fps 격자에 놓는다. 출력 n번은 시각이 n/30초를 넘지 않는 가장 늦은 원본
    // 프레임이다(원본 j의 시각을 출력 격자로 반올림하면 (5j + 2) / 4).
    let expected: Vec<u32> = (0..60u32)
        .map(|n| (0..72u32).rev().find(|j| (5 * j + 2) / 4 <= n).unwrap())
        .collect();
    assert_eq!(portrait_numbers, expected);

    // 소리: 간격은 무음, 44.1kHz 원본은 48kHz 시퀀스의 제자리에서 들린다.
    let mono = kit::decode_audio_by_time(&fx.tools, &out, 48_000);
    assert!(mono.len().abs_diff(150 * 1600) < 1024, "{} samples", mono.len());
    let worst = mono[31 * 1600..44 * 1600].iter().fold(0.0f32, |m, s| m.max(s.abs()));
    assert!(worst < 1e-3, "the gap is not silent ({worst})");
    let heard: Vec<(i64, i64)> = kit::find_bursts(&mono, 48_000)
        .iter()
        .map(|b| (b.index(), b.onset as i64))
        .collect();
    let expected = [
        (0, 0),
        (1, 24_000),
        (3, 72_000),
        (4, 96_000),
        (5, 120_000),
        (0, 144_000),
        (1, 174_000),
        (2, 204_000),
        (3, 234_000),
    ];
    assert_eq!(heard.len(), expected.len(), "{heard:?}");
    for ((index, onset), (want_index, want_onset)) in heard.iter().zip(expected) {
        assert_eq!(*index, want_index, "{heard:?}");
        assert!(
            ((onset - want_onset) as f64).abs() <= SYNC_TOLERANCE_SAMPLES,
            "burst {index} at {onset} instead of {want_onset}"
        );
    }
}

#[test]
fn hdr_clips_are_converted_to_sdr_next_to_sdr_clips() {
    let fx = Fixture::new();
    let sdr = fx.clip(
        "SDR.mp4",
        &ClipSpec {
            frames: 30,
            ..ClipSpec::standard()
        },
    );
    let signals = [0.25, 0.5, 0.75, 1.0];
    let hlg = fx.path("HLG.mp4");
    kit::make_hdr_clip(&fx.tools, &hlg, "arib-std-b67", &signals, 30);
    let hlg = probe(&fx.tools, &hlg).unwrap();
    assert_eq!(hlg.video.as_ref().unwrap().hdr, Some(Hdr::Hlg));

    let mut project = Project::new();
    project.load_media(sdr);
    project.apply(EditCommand::Import(hlg)).unwrap();
    let hlg = project.assets()[1].id;
    project
        .apply(EditCommand::Overwrite {
            asset: hlg,
            source_in: Tick(0),
            frames: 30,
            at: SeqFrame(30),
        })
        .unwrap();
    let out = fx.path("HDR 섞은 결과.mp4");
    assert_eq!(
        fx.export(project.render_plan().unwrap(), &out),
        ExportStatus::Succeeded(out.clone())
    );

    let frames = kit::decode_gray(&fx.tools, &out, (320, 180));
    assert_eq!(frames.len(), 60);
    // 앞의 SDR 영상은 그대로다.
    for (k, frame) in frames[..30].iter().enumerate() {
        assert_eq!(kit::frame_number(frame, 320, 180, 1), k as u32);
    }
    // HLG 띠는 SDR로 바뀐 값이다.
    for frame in &frames[30..] {
        for (i, signal) in signals.iter().enumerate() {
            let expected = 255.0 * katarina_media::hdr::to_sdr(Hdr::Hlg, [*signal; 3])[0];
            let value = frame[90 * 320 + 80 * i + 40];
            assert!(
                (f64::from(value) - expected).abs() <= 3.0,
                "band {i}: {value} instead of {expected:.1}"
            );
        }
    }
    // 결과는 HDR로 표시되지 않는다.
    let streams = fx.streams(&out);
    assert_eq!(streams[0]["codec_type"], "video");
    assert!(
        !matches!(streams[0]["color_transfer"].as_str(), "arib-std-b67" | "smpte2084"),
        "{streams:?}"
    );
}

#[test]
fn stills_and_sound_files_export_with_video() {
    let fx = Fixture::new();
    let movie = fx.clip(
        "영상.mp4",
        &ClipSpec {
            frames: 30,
            ..ClipSpec::standard()
        },
    );
    let photo = fx.path("사진.png");
    kit::make_still(&fx.tools, &photo, 77, (320, 180), &[]);
    let music = fx.path("배경음.wav");
    kit::make_sound(
        &fx.tools,
        &music,
        &ClipSpec {
            frames: 90,
            audio: Some(44_100),
            ..ClipSpec::standard()
        },
        &[],
    );

    let mut project = Project::new();
    project.load_media(movie);
    for path in [&photo, &music] {
        project
            .apply(EditCommand::Import(probe(&fx.tools, path).unwrap()))
            .unwrap();
    }
    let (photo, music) = (project.assets()[1].id, project.assets()[2].id);
    // 영상 1초 뒤에 사진 1초(V1), 1.5초부터 배경음 3초(A2).
    project
        .apply(EditCommand::Overwrite {
            asset: photo,
            source_in: Tick(0),
            frames: 30,
            at: SeqFrame(30),
        })
        .unwrap();
    kit::patch_only(&mut project, &["A2"]);
    project
        .apply(EditCommand::Overwrite {
            asset: music,
            source_in: Tick(0),
            frames: 90,
            at: SeqFrame(45),
        })
        .unwrap();
    let plan = project.render_plan().unwrap();
    assert_eq!(plan.total_frames, 135);

    let out = fx.path("섞은 결과.mp4");
    assert_eq!(fx.export(plan, &out), ExportStatus::Succeeded(out.clone()));
    let frames = kit::decode_gray(&fx.tools, &out, (320, 180));
    assert_eq!(frames.len(), 135);
    for (k, frame) in frames.iter().enumerate() {
        match k {
            0..30 => assert_eq!(kit::frame_number(frame, 320, 180, 1), k as u32),
            30..60 => assert_eq!(kit::frame_number(frame, 320, 180, 1), 77, "frame {k} shows the still"),
            _ => assert!(frame.iter().all(|&p| p < 40), "frame {k} after the pictures is black"),
        }
    }
    // 영상의 소리(0, 0.5초)와 배경음(1.5초부터 0.5초마다)이 섞여 들린다.
    let heard: Vec<(i64, i64)> = kit::find_bursts(&kit::decode_audio_by_time(&fx.tools, &out, 48_000), 48_000)
        .iter()
        .map(|b| (b.index(), b.onset as i64))
        .collect();
    let expected = [
        (0, 0),
        (1, 24_000),
        (0, 72_000),
        (1, 96_000),
        (2, 120_000),
        (3, 144_000),
        (4, 168_000),
        (5, 192_000),
    ];
    assert_eq!(heard.len(), expected.len(), "{heard:?}");
    for ((index, onset), (want_index, want_onset)) in heard.iter().zip(expected) {
        assert_eq!(*index, want_index, "{heard:?}");
        assert!(
            ((onset - want_onset) as f64).abs() <= SYNC_TOLERANCE_SAMPLES,
            "burst {index} at {onset} instead of {want_onset}"
        );
    }
}

#[test]
fn a_range_exports_at_another_size_rate_and_layout_in_two_passes() {
    let fx = Fixture::new();
    let info = fx.clip("source.mp4", &ClipSpec::standard());
    let out = fx.path("out.mp4");
    // 2초~4초만, 640×480에 맞춰(위아래 검은 띠), 15fps, 모노, VBR 2패스, Main 프로파일.
    let plan = fx.plan(&info, &[(0, 360)]).slice(SeqFrame(60), SeqFrame(120));
    let settings = ExportSettings {
        frame_size: Some((640, 480)),
        frame_rate: Some(FrameRate::new(15, 1).unwrap()),
        bitrate: katarina_export::BitrateMode::Vbr2,
        target_mbps: Some(2.0),
        profile: katarina_export::Profile::Main,
        channels: 1,
        audio_bitrate_kbps: 128,
        ..fast()
    };
    let job = fx.start(plan, &out, &settings).unwrap();
    assert_eq!(job.wait(), ExportStatus::Succeeded(out.clone()));
    // 분석 기록 파일은 남지 않는다.
    assert_eq!(fx.files(), ["out.mp4", "source.mp4"]);

    let streams = fx.streams(&out);
    let video = streams.iter().find(|s| s["codec_type"] == "video").unwrap();
    assert_eq!(
        (
            video["width"].as_str(),
            video["height"].as_str(),
            video["r_frame_rate"].as_str(),
            video["profile"].as_str()
        ),
        ("640", "480", "15/1", "Main")
    );
    let audio = streams.iter().find(|s| s["codec_type"] == "audio").unwrap();
    assert_eq!(
        (audio["channels"].as_str(), audio["sample_rate"].as_str()),
        ("1", "48000")
    );
    // 2초 × 15fps = 30프레임. 15fps는 30fps 원본의 짝수 프레임(60, 62, …)을 보여 준다.
    // 16:9 원본은 640×360으로 줄고 위아래에 60줄씩 검은 띠가 생긴다.
    let numbers: Vec<u32> = kit::decode_gray(&fx.tools, &out, (640, 480))
        .iter()
        .map(|frame| {
            assert!(frame[..640 * 50].iter().all(|p| *p < 24), "black band on top");
            kit::frame_number(&frame[640 * 60..640 * 420], 640, 360, 1)
        })
        .collect();
    assert_eq!(numbers, (60..120).step_by(2).collect::<Vec<u32>>());
}

#[test]
fn a_cross_dissolve_and_crossfade_are_in_the_exported_file() {
    let fx = Fixture::new();
    // 고른 회색 화면과 일정한 소리의 4초 클립 두 개: 밝은 것(0.5), 어두운 것(0.25).
    let flat = |name: &str, gray: u8, level: f32| -> MediaInfo {
        let path = fx.path(name);
        kit::run(
            Command::new(&fx.tools.ffmpeg)
                .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i"])
                .arg(format!("color=c=0x{gray:02X}{gray:02X}{gray:02X}:s=320x180:r=30:d=4"))
                .args(["-f", "lavfi", "-i"])
                .arg(format!("aevalsrc={level}|{level}:s=48000:d=4"))
                .args([
                    "-c:v",
                    "libx264",
                    "-qp",
                    "0",
                    "-pix_fmt",
                    "yuv420p",
                    "-c:a",
                    "pcm_s16le",
                ])
                .arg(&path),
        );
        probe(&fx.tools, &path).unwrap()
    };
    let mut project = Project::new();
    project.load_media(flat("light.mov", 200, 0.5));
    project.apply(EditCommand::Import(flat("dark.mov", 50, 0.25))).unwrap();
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
            source_in: Tick(katarina_core::TICKS_PER_SECOND as i64),
            frames: 90,
            at: SeqFrame(90),
            video: Some(katarina_core::PlaceTrack::Track(v1)),
            audio: Some(katarina_core::PlaceTrack::Track(a1)),
            insert: false,
        })
        .unwrap();
    for kind in [
        katarina_core::TransitionKind::CrossDissolve,
        katarina_core::TransitionKind::ConstantPower,
    ] {
        project
            .apply(EditCommand::ApplyTransition {
                kind,
                at: SeqFrame(90),
                clips: Vec::new(),
            })
            .unwrap();
    }
    let out = fx.path("crossfade.mp4");
    assert_eq!(
        fx.export(project.render_plan().unwrap(), &out),
        ExportStatus::Succeeded(out.clone())
    );

    let frames: Vec<f64> = kit::decode_gray(&fx.tools, &out, (320, 180))
        .iter()
        .map(|f| f.iter().map(|&p| f64::from(p)).sum::<f64>() / f.len() as f64)
        .collect();
    assert_eq!(frames.len(), 180);
    let (light, dark) = (frames[40], frames[150]);
    assert!(light > 170.0 && dark < 70.0, "{light} {dark}");
    for k in [0usize, 10, 15, 20, 29] {
        let want = light + (dark - light) * k as f64 / 30.0;
        assert!(
            (frames[75 + k] - want).abs() < 4.0,
            "frame {}: {} vs {want}",
            75 + k,
            frames[75 + k]
        );
    }

    // 소리(AAC): 1초 동안 일정 파워 곡선을 따라 바뀐다. 20ms 구간의 크기로 본다. 모노로 내려 읽으므로
    // 두 채널이 합쳐진 크기다. 섞이지 않은 곳에서 두 크기를 잰다.
    let audio = kit::decode_audio_by_time(&fx.tools, &out, 48_000);
    let level = |at: usize| -> f64 {
        let w = &audio[at..at + 960];
        w.iter().map(|s| f64::from(*s)).sum::<f64>() / w.len() as f64
    };
    let (a, b) = (level(60_000), level(250_000));
    assert!((a / b - 2.0).abs() < 0.05, "{a} {b}");
    for i in [6_000usize, 24_000, 40_000] {
        let p = std::f64::consts::FRAC_PI_2 * i as f64 / 48_000.0;
        let want = a * p.cos() + b * p.sin();
        let at = 75 * 1600 + i - 480;
        assert!(
            (level(at) - want).abs() < 0.02,
            "crossfade {i}: {} vs {want}",
            level(at)
        );
    }
}

#[test]
fn overlays_are_burned_in_at_their_place_for_their_frames() {
    let fx = Fixture::new();
    // 30fps와 29.97fps에서 모두 그림이 정확히 그 프레임들에만 보여야 한다.
    for (rate, name) in [("30", "30"), ("30000/1001", "ntsc")] {
        // 4초 어두운 회색 화면과 소리(소리 입력이 그림 흐름 입력의 번호를 밀어도 맞아야 한다).
        let path = fx.path(&format!("dark-{name}.mov"));
        kit::run(
            Command::new(&fx.tools.ffmpeg)
                .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i"])
                .arg(format!("color=c=0x202020:s=320x180:r={rate}:d=4"))
                .args(["-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000:duration=4"])
                .args(["-c:v", "libx264", "-qp", "0", "-pix_fmt", "yuv420p", "-c:a", "aac"])
                .arg(&path),
        );
        let mut project = Project::new();
        project.load_media(probe(&fx.tools, &path).unwrap());
        let plan = project.render_plan().unwrap();
        // 그림 칸은 (10, 10)에서 140×150. 30–60프레임에는 (100, 140)에 흰 40×20 상자,
        // 90–120프레임에는 (10, 10)에 반투명 흰 20×20 상자.
        let (w, h) = (140usize, 150usize);
        let picture = |x0: usize, y0: usize, bw: usize, bh: usize, alpha: u8| {
            let mut rgba = vec![0u8; w * h * 4];
            for y in y0..y0 + bh {
                for x in x0..x0 + bw {
                    rgba[(y * w + x) * 4..][..4].copy_from_slice(&[255, 255, 255, alpha]);
                }
            }
            rgba
        };
        let dir = tempfile::tempdir().unwrap();
        let overlay = katarina_export::write_overlay(
            dir.path(),
            plan.output.frame_rate,
            (10, 10, w as u32, h as u32),
            [
                katarina_export::Picture {
                    start: 30,
                    end: 60,
                    rgba: picture(90, 130, 40, 20, 255),
                },
                katarina_export::Picture {
                    start: 90,
                    end: 120,
                    rgba: picture(0, 0, 20, 20, 128),
                },
            ],
        )
        .unwrap();
        let settings = ExportSettings {
            overlay: Some(overlay),
            ..fast()
        };
        let out = fx.path(&format!("burned-{name}.mp4"));
        let status = fx.start(plan, &out, &settings).expect("export starts").wait();
        assert_eq!(status, ExportStatus::Succeeded(out.clone()));
        let frames = kit::decode_gray(&fx.tools, &out, (320, 180));
        assert_eq!(frames.len(), 120, "{name}");
        let at = |f: &[u8], x: usize, y: usize| f[y * 320 + x];
        for (n, f) in frames.iter().enumerate() {
            let inside = at(f, 120, 150);
            let corner = at(f, 20, 20);
            if (30..60).contains(&n) {
                assert!(inside > 230, "{name} frame {n}: box missing ({inside})");
            } else {
                assert!(inside < 60, "{name} frame {n}: box shown outside its frames ({inside})");
            }
            if (90..120).contains(&n) {
                assert!((100..180).contains(&corner), "{name} frame {n}: half box {corner}");
            } else {
                assert!(corner < 60, "{name} frame {n}: half box shown ({corner})");
            }
            // 상자 바로 바깥(왼쪽·오른쪽·아래)과 그림 칸 밖은 늘 그대로다.
            for (x, y) in [(96, 150), (144, 150), (120, 164), (300, 170), (40, 40)] {
                let v = at(f, x, y);
                assert!(v < 60, "{name} frame {n}: ({x}, {y}) changed to {v}");
            }
        }
    }
}

#[test]
fn many_overlay_pictures_go_through_one_input_frame_by_frame() {
    let fx = Fixture::new();
    // 10초 29.97fps. 짝수 프레임마다 흰 그림, 홀수 프레임은 비어 있다(그림 150개, 바뀜 300번).
    let path = fx.path("dark.mov");
    kit::run(
        Command::new(&fx.tools.ffmpeg)
            .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i"])
            .arg("color=c=0x202020:s=320x180:r=30000/1001:d=10.01")
            .args(["-c:v", "libx264", "-qp", "0", "-pix_fmt", "yuv420p"])
            .arg(&path),
    );
    let mut project = Project::new();
    project.load_media(probe(&fx.tools, &path).unwrap());
    let plan = project.render_plan().unwrap();
    let total = plan.total_frames;
    assert_eq!(total, 300);
    let dir = tempfile::tempdir().unwrap();
    let pictures: Vec<katarina_export::Picture> = (0..total)
        .step_by(2)
        .map(|k| katarina_export::Picture {
            start: k,
            end: k + 1,
            rgba: [255u8; 16 * 16 * 4].to_vec(),
        })
        .collect();
    let overlay =
        katarina_export::write_overlay(dir.path(), plan.output.frame_rate, (150, 80, 16, 16), pictures).unwrap();
    let args = katarina_export::build_args(
        &plan,
        &ExportSettings {
            overlay: Some(overlay.clone()),
            ..fast()
        },
        &fx.path("x.mp4"),
    );
    // 입력은 원본 하나와 그림 흐름 하나뿐이다.
    assert_eq!(args.iter().filter(|a| *a == "-i").count(), 2);
    let settings = ExportSettings {
        overlay: Some(overlay),
        ..fast()
    };
    let out = fx.path("blink.mp4");
    let status = fx.start(plan, &out, &settings).expect("export starts").wait();
    assert_eq!(status, ExportStatus::Succeeded(out.clone()));
    let frames = kit::decode_gray(&fx.tools, &out, (320, 180));
    assert_eq!(frames.len(), 300);
    for (n, f) in frames.iter().enumerate() {
        let v = f[88 * 320 + 158];
        if n % 2 == 0 {
            assert!(v > 200, "frame {n}: picture missing ({v})");
        } else {
            assert!(v < 80, "frame {n}: picture shown ({v})");
        }
    }
}

#[test]
fn an_exported_file_stacks_a_small_upper_clip_over_the_lower_one() {
    let fx = Fixture::new();
    let flat = |name: &str, gray: &str| {
        let path = fx.path(name);
        kit::run(
            Command::new(&fx.tools.ffmpeg)
                .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i"])
                .arg(format!("color=c={gray}:s=320x180:r=30:d=4"))
                .args(["-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000:duration=4"])
                .args(["-c:v", "libx264", "-qp", "0", "-pix_fmt", "yuv420p", "-c:a", "aac"])
                .arg(&path),
        );
        probe(&fx.tools, &path).unwrap()
    };
    let mut project = Project::new();
    project.load_media(flat("light.mov", "0xC8C8C8"));
    project
        .apply(EditCommand::Import(flat("dark.mov", "0x323232")))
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
    // 반 크기로 오른쪽 위(가운데 240, 60).
    project
        .apply(EditCommand::SetEffects {
            clip,
            effects: katarina_core::Effects {
                scale: 500,
                position: Some((2400, 600)),
                ..Default::default()
            },
            edit: katarina_core::EffectEdit::Motion,
            at: SeqFrame(0),
        })
        .unwrap();
    let out = fx.path("stacked.mp4");
    let status = fx
        .start(project.render_plan().unwrap(), &out, &fast())
        .expect("export starts")
        .wait();
    assert_eq!(status, ExportStatus::Succeeded(out.clone()));
    let frames = kit::decode_gray(&fx.tools, &out, (320, 180));
    assert_eq!(frames.len(), 120);
    for (n, f) in frames.iter().enumerate() {
        let (inside, outside) = (f[60 * 320 + 240], f[140 * 320 + 80]);
        assert!(outside > 180, "frame {n}: V1 is covered ({outside})");
        if (30..90).contains(&n) {
            assert!(inside < 70, "frame {n}: V2 is missing ({inside})");
        } else {
            assert!(inside > 180, "frame {n}: V2 outside its time ({inside})");
        }
    }
}

#[test]
fn speed_changes_reverse_holds_and_their_dissolves_are_exported() {
    let fx = Fixture::new();
    let info = fx.clip("clip.mp4", &ClipSpec::standard());
    let mut project = Project::new();
    project.load_media(info);
    // 0–120을 나눠 앞은 200%(60장, 원본 0–118의 짝수), 뒤 240장은 역방향(359→120).
    project.apply(EditCommand::AddEdit { at: SeqFrame(120) }).unwrap();
    let clips: Vec<_> = project.sequence().unwrap().video_tracks()[0]
        .clips()
        .iter()
        .map(|c| c.id)
        .collect();
    let set = |project: &mut Project, clip, speed, reverse| {
        project
            .apply(EditCommand::SetSpeed {
                clips: vec![clip],
                speed,
                reverse,
                maintain_pitch: true,
                ripple: true,
                duration: None,
            })
            .unwrap();
    };
    set(&mut project, clips[0], 20_000, false);
    set(&mut project, clips[1], 10_000, true);
    let plan = project.render_plan().unwrap();
    assert_eq!(plan.total_frames, 300);
    let out = fx.path("speed.mp4");
    let status = fx.start(plan, &out, &fast()).expect("export starts").wait();
    assert_eq!(status, ExportStatus::Succeeded(out.clone()));
    let frames = kit::decode_frame_numbers(&fx.tools, &out);
    let want: Vec<u32> = (0..120).step_by(2).chain((120..360).rev()).collect();
    assert_eq!(frames, want);
    let audio = kit::decode_audio_by_time(&fx.tools, &out, 48_000);
    assert_eq!(audio.len(), 10 * 48_000, "the sound is as long as the picture");

    // 컷에 교차 디졸브를 놓아도(속도가 바뀐 두 클립의 여분을 읽어) 길이가 그대로다.
    project
        .apply(EditCommand::ApplyTransition {
            kind: katarina_core::TransitionKind::CrossDissolve,
            at: SeqFrame(60),
            clips: Vec::new(),
        })
        .unwrap();
    project
        .apply(EditCommand::ApplyTransition {
            kind: katarina_core::TransitionKind::ConstantPower,
            at: SeqFrame(60),
            clips: Vec::new(),
        })
        .unwrap();
    let out = fx.path("speed-dissolve.mp4");
    let status = fx
        .start(project.render_plan().unwrap(), &out, &fast())
        .expect("export starts")
        .wait();
    assert_eq!(status, ExportStatus::Succeeded(out.clone()));
    let frames = kit::decode_frame_numbers(&fx.tools, &out);
    assert_eq!(frames.len(), 300);
    // 전환 밖은 그대로다.
    assert_eq!(&frames[..30], &want[..30]);
    assert_eq!(&frames[100..], &want[100..]);
}

#[test]
fn a_nested_sequence_is_exported_as_its_own_edit() {
    let fx = Fixture::new();
    let spec = ClipSpec::standard();
    let rate = spec.frame_rate();
    let mut project = Project::new();
    project.load_media(fx.clip("clip.mp4", &spec));
    let first = project.active_sequence().unwrap();
    // 첫 시퀀스: 원본의 100–160을 덜어 낸다. 새 시퀀스에 그 50–250을 30부터 놓는다(앞 30프레임은 검정).
    for at in [100, 160] {
        project.apply(EditCommand::AddEdit { at: SeqFrame(at) }).unwrap();
    }
    let cut = project.sequence().unwrap().video_tracks()[0].clips()[1].id;
    project.apply(EditCommand::RippleDelete { clips: vec![cut] }).unwrap();
    project
        .apply(EditCommand::NewSequence {
            name: String::new(),
            width: 320,
            height: 180,
            frame_rate: rate,
            sample_rate: 48_000,
        })
        .unwrap();
    let seq = project.sequence().unwrap();
    let (video, audio) = (seq.video_tracks()[0].id, seq.audio_tracks()[0].id);
    project
        .apply(EditCommand::Place {
            asset: first,
            source_in: rate.frame_to_tick(50),
            frames: 200,
            at: SeqFrame(30),
            video: Some(katarina_core::PlaceTrack::Track(video)),
            audio: Some(katarina_core::PlaceTrack::Track(audio)),
            insert: false,
        })
        .unwrap();

    let plan = project.render_plan().unwrap();
    assert_eq!(plan.total_frames, 230);
    let out = fx.path("nested.mp4");
    let status = fx.start(plan, &out, &fast()).expect("export starts").wait();
    assert_eq!(status, ExportStatus::Succeeded(out.clone()));
    let frames = kit::decode_frame_numbers(&fx.tools, &out);
    assert_eq!(frames.len(), 230);
    let want: Vec<u32> = (50..100).chain(160..310).collect();
    assert_eq!(&frames[30..], &want[..]);
    // 소리: 길이가 영상과 같고, 신호음 4(원본 60)가 시퀀스의 40프레임 자리에서 난다.
    let audio = kit::decode_audio_by_time(&fx.tools, &out, 48_000);
    assert_eq!(audio.len(), 230 * 1600);
    let bursts = kit::find_bursts(&audio, 48_000);
    let heard: Vec<i64> = bursts.iter().map(|b| b.index()).collect();
    assert_eq!(heard, (4..7).chain(11..21).collect::<Vec<i64>>());
    assert!((bursts[0].onset as i64 - 40 * 1600).abs() <= 64, "{:?}", bursts[0]);
}

#[test]
fn a_multicam_clip_exports_the_camera_it_shows() {
    let fx = Fixture::new();
    let spec = ClipSpec::standard();
    let rate = spec.frame_rate();
    let mut project = Project::new();
    for name in ["가.mp4", "나.mp4"] {
        project.apply(EditCommand::Import(fx.clip(name, &spec))).unwrap();
    }
    let ids: Vec<_> = project.assets().iter().map(|a| a.id).collect();
    // 나의 시작 표시 100: 멀티 카메라 시퀀스에서 가는 100부터, 나는 0부터.
    project
        .apply(EditCommand::SourceMarks {
            asset: ids[1],
            marks: katarina_core::Marks {
                mark_in: Some(rate.frame_to_tick(100)),
                mark_out: None,
            },
        })
        .unwrap();
    project
        .apply(EditCommand::CreateMulticam {
            items: ids.clone(),
            name: String::new(),
            sync: katarina_core::SyncPoint::InPoints,
            offset: 0,
            audio: katarina_core::MulticamAudio::Camera1,
        })
        .unwrap();
    let source = project.sequences().last().unwrap().id();
    project
        .apply(EditCommand::NewSequence {
            name: String::new(),
            width: 320,
            height: 180,
            frame_rate: rate,
            sample_rate: 48_000,
        })
        .unwrap();
    let seq = project.sequence().unwrap();
    let (video, audio) = (seq.video_tracks()[0].id, seq.audio_tracks()[0].id);
    // 멀티 카메라 시퀀스의 100–300을 놓고 100에서 카메라 2로 자른다.
    project
        .apply(EditCommand::Place {
            asset: source,
            source_in: rate.frame_to_tick(100),
            frames: 200,
            at: SeqFrame(0),
            video: Some(katarina_core::PlaceTrack::Track(video)),
            audio: Some(katarina_core::PlaceTrack::Track(audio)),
            insert: false,
        })
        .unwrap();
    project
        .apply(EditCommand::CutToCamera {
            at: SeqFrame(100),
            angle: 1,
        })
        .unwrap();

    let out = fx.path("multicam.mp4");
    let status = fx
        .start(project.render_plan().unwrap(), &out, &fast())
        .expect("export starts")
        .wait();
    assert_eq!(status, ExportStatus::Succeeded(out.clone()));
    let frames = kit::decode_frame_numbers(&fx.tools, &out);
    // 앞 100은 카메라 1(가의 0–100), 뒤 100은 카메라 2(나의 200–300).
    let want: Vec<u32> = (0..100).chain(200..300).collect();
    assert_eq!(frames, want);
}

#[test]
fn clip_effects_are_exported_on_reversed_and_dissolved_clips() {
    use katarina_core::FxKind;
    let fx = Fixture::new();
    let mut project = Project::new();
    project.load_media(fx.clip("clip.mp4", &ClipSpec::standard()));
    project.apply(EditCommand::AddEdit { at: SeqFrame(120) }).unwrap();
    let seq = project.sequence().unwrap();
    let video: Vec<_> = seq.video_tracks()[0].clips().iter().map(|c| c.id).collect();
    let audio: Vec<_> = seq.audio_tracks()[0].clips().iter().map(|c| c.id).collect();
    let apply = |project: &mut Project, clip, kind, values: &[i32]| {
        project
            .apply(EditCommand::ApplyFx {
                clips: vec![clip],
                kind,
            })
            .unwrap();
        if !values.is_empty() {
            let index = project.sequence().unwrap().clip(clip).unwrap().1.fx.len() - 1;
            project
                .apply(EditCommand::SetFx {
                    clip,
                    index,
                    values: values.to_vec(),
                    reset: false,
                    at: katarina_core::SeqFrame(0),
                })
                .unwrap();
        }
    };
    // 뒤 조각(240장)은 역방향으로 나눠 읽는다: 반만 입힌 색조(라벨을 쓰는 필터)가 조각마다 따로 붙어야 한다.
    apply(&mut project, video[1], FxKind::Tint, &[0x0000FF, 0xFFFF00, 500]);
    apply(&mut project, video[0], FxKind::GaussianBlur, &[40, 0, 1]);
    apply(&mut project, audio[0], FxKind::Delay, &[200, 300, 500]);
    project
        .apply(EditCommand::SetSpeed {
            clips: vec![video[1]],
            speed: 10_000,
            reverse: true,
            maintain_pitch: false,
            ripple: false,
            duration: None,
        })
        .unwrap();
    // 컷에 교차 디졸브도 놓는다(두 쪽 모두 효과를 건 채로 섞는다).
    project
        .apply(EditCommand::ApplyTransition {
            kind: katarina_core::TransitionKind::CrossDissolve,
            at: SeqFrame(120),
            clips: Vec::new(),
        })
        .unwrap();
    let plan = project.render_plan().unwrap();
    assert_eq!(plan.total_frames, 360);
    let out = fx.path("effects.mp4");
    let status = fx.start(plan, &out, &fast()).expect("export starts").wait();
    assert_eq!(status, ExportStatus::Succeeded(out.clone()));
    fx.assert_video_on_grid(&out, ClipSpec::standard().frame_rate(), 360);
    let audio = kit::decode_audio_by_time(&fx.tools, &out, 48_000);
    assert_eq!(audio.len(), 12 * 48_000, "the sound keeps its length");
}

#[test]
fn time_remapping_and_its_ramp_are_exported() {
    let fx = Fixture::new();
    let info = fx.clip("clip.mp4", &ClipSpec::standard());
    let mut project = Project::new();
    project.load_media(info);
    let seq = project.sequence().unwrap();
    let video = seq.video_tracks()[0].clips()[0].id;
    // 60에 키프레임, 뒤 구간 200%, 키프레임에서 10프레임 동안 100%→200%.
    project
        .apply(EditCommand::ToggleRemap {
            clip: video,
            at: SeqFrame(60),
        })
        .unwrap();
    project
        .apply(EditCommand::SetRemapSpeed {
            clip: video,
            segment: 1,
            speed: 20_000,
        })
        .unwrap();
    project
        .apply(EditCommand::SetRemapRamp {
            clip: video,
            at: SeqFrame(60),
            ramp: 10,
        })
        .unwrap();
    let seq = project.sequence().unwrap();
    let rate = seq.frame_rate();
    let clip = seq.clip(video).unwrap().1.clone();
    let plan = project.render_plan().unwrap();
    // 소리는 시간 다시 매기기를 따르지 않아 원래 길이(12초)다.
    assert_eq!(plan.total_frames, 360);
    let out = fx.path("remap.mp4");
    let status = fx.start(plan, &out, &fast()).expect("export starts").wait();
    assert_eq!(status, ExportStatus::Succeeded(out.clone()));
    let frames = kit::decode_frame_numbers(&fx.tools, &out);
    assert_eq!(frames.len(), 360);
    let frames = &frames[..clip.frames as usize];
    // 장마다 클립이 보이는 원본 프레임(가장 가까운 것)이다.
    for (t, &n) in frames.iter().enumerate() {
        let want = clip.source_at(SeqFrame(t as i64), rate).0 as f64 / rate.frame_to_tick(1).0 as f64;
        assert!((f64::from(n) - want).abs() <= 1.0, "frame {t}: {n}, want {want:.2}");
    }
    assert_eq!(&frames[..60], &(0..60).collect::<Vec<u32>>()[..]);
    assert!(frames.windows(2).all(|w| w[1] > w[0]), "{frames:?}");
}

#[test]
fn a_reversed_section_and_a_held_frame_are_exported() {
    use katarina_core::RemapKeyChange;
    let fx = Fixture::new();
    let info = fx.clip("clip.mp4", &ClipSpec::standard());
    let mut project = Project::new();
    project.load_media(info);
    let video = project.sequence().unwrap().video_tracks()[0].clips()[0].id;
    // 원본 60에서 20프레임 되돌아갔다가 다시 오고, 원본 120에서 15프레임 멈춘다.
    project
        .apply(EditCommand::ToggleRemap {
            clip: video,
            at: SeqFrame(60),
        })
        .unwrap();
    project
        .apply(EditCommand::ToggleRemapKey {
            clip: video,
            at: SeqFrame(120),
        })
        .unwrap();
    for (key, change) in [(0, RemapKeyChange::Reverse(20)), (1, RemapKeyChange::Hold(15))] {
        project
            .apply(EditCommand::SetRemapKey {
                clip: video,
                key,
                change,
            })
            .unwrap();
    }
    let plan = project.render_plan().unwrap();
    assert_eq!(plan.total_frames, 360 + 40 + 15);
    let out = fx.path("pauses.mp4");
    let status = fx.start(plan, &out, &fast()).expect("export starts").wait();
    assert_eq!(status, ExportStatus::Succeeded(out.clone()));
    let frames = kit::decode_frame_numbers(&fx.tools, &out);
    let mut want: Vec<u32> = (0..60).collect();
    want.extend((41..=60).rev());
    want.extend(40..120);
    want.extend([120; 15]);
    want.extend(120..360);
    assert_eq!(frames, want);
}

#[test]
fn color_grading_is_exported_through_its_lookup_table() {
    use katarina_core::{FxKind, grading as g};
    let fx = Fixture::new();
    let mut project = Project::new();
    project.load_media(fx.clip("clip.mp4", &ClipSpec::standard()));
    let clip = project.sequence().unwrap().video_tracks()[0].clips()[0].id;
    let plain_out = fx.path("plain.mp4");
    let plan = project.render_plan().unwrap();
    assert_eq!(
        fx.start(plan, &plain_out, &fast()).expect("export starts").wait(),
        ExportStatus::Succeeded(plain_out.clone())
    );
    project
        .apply(EditCommand::ApplyFx {
            clips: vec![clip],
            kind: FxKind::ColorGrading,
        })
        .unwrap();
    let mut values = project.sequence().unwrap().clip(clip).unwrap().1.fx[0].values.clone();
    values[g::EXPOSURE] = 10;
    project
        .apply(EditCommand::SetFx {
            clip,
            index: 0,
            values,
            reset: false,
            at: katarina_core::SeqFrame(0),
        })
        .unwrap();
    let out = fx.path("graded.mp4");
    let plan = project.render_plan().unwrap();
    assert_eq!(
        fx.start(plan, &out, &fast()).expect("export starts").wait(),
        ExportStatus::Succeeded(out.clone())
    );
    // 노출 +1: 회색 바탕이 한 스톱 밝아진다.
    let mean = |frames: &[Vec<u8>]| frames[30].iter().map(|&v| f64::from(v)).sum::<f64>() / frames[30].len() as f64;
    let (plain, graded) = (
        mean(&kit::decode_gray(&fx.tools, &plain_out, (320, 180))),
        mean(&kit::decode_gray(&fx.tools, &out, (320, 180))),
    );
    assert!(graded > plain * 1.2, "plain {plain}, graded {graded}");
}

#[test]
fn graphic_clips_are_exported_from_their_drawn_picture() {
    use katarina_core::GraphicLayer;
    use katarina_core::graphic::ShapeLayer;
    let fx = Fixture::new();
    let mut project = Project::new();
    project.load_media(fx.clip("clip.mp4", &ClipSpec::standard()));
    let (w, h) = {
        let o = project.sequence().unwrap().output();
        (o.width as i32, o.height as i32)
    };
    // 캔버스를 다 덮는 흰 사각형.
    let mut layer = GraphicLayer::shape(ShapeLayer {
        size: (w * 10 + 100, h * 10 + 100),
        ..ShapeLayer::default()
    });
    layer.look.fill_color = [255, 255, 255, 255];
    project
        .apply(EditCommand::NewGraphic {
            layer: Box::new(layer),
            at: SeqFrame(0),
        })
        .unwrap();
    let out = fx.path("graphic.mp4");
    let plan = project.render_plan().unwrap();
    assert_eq!(
        fx.start(plan, &out, &fast()).expect("export starts").wait(),
        ExportStatus::Succeeded(out.clone())
    );
    let frames = kit::decode_gray(&fx.tools, &out, (320, 180));
    let mean = |f: &[u8]| f.iter().map(|&v| f64::from(v)).sum::<f64>() / f.len() as f64;
    assert!(mean(&frames[30]) > 240.0, "white graphic: {}", mean(&frames[30]));
    // 5초 뒤에는 원본이 보인다.
    assert!(mean(&frames[200]) < 200.0, "after the graphic: {}", mean(&frames[200]));
}
