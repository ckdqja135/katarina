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

use katarina_core::{FrameRate, MediaInfo, RenderPlan};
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
                    "stream=codec_type,codec_name,start_time,nb_frames,pix_fmt,time_base",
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
    let error = ExportJob::start(&no_tools, plan.clone(), &out, &fast(), || {})
        .err()
        .unwrap();
    assert!(matches!(error, ExportError::FfmpegUnavailable(_)), "{error:?}");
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
