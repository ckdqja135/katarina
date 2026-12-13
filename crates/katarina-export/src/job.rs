//! 내보내기 작업의 실행, 진행률, 취소, 파일 처리.
//!
//! 사용자의 파일을 지키는 규칙:
//!
//! - 이미 있는 파일은 덮어쓰지 않는다. 목적지가 있으면 시작하지 않고, 렌더링
//!   도중에 생겨도 마지막 단계에서 다시 확인해 건드리지 않는다.
//! - 결과는 목적지와 같은 폴더의 임시 파일에 쓴다. FFmpeg가 성공으로 끝났을
//!   때만 목적지 이름을 붙인다. 실패·취소하면 임시 파일을 지우고 목적지에는
//!   아무것도 남기지 않는다.
//! - 목적지 이름을 붙일 때 이름 바꾸기(rename)를 쓰지 않는다. rename은 그
//!   순간 목적지에 있는 파일을 덮어쓰기 때문이다. 대신 "없을 때만 만들기"가
//!   한 동작으로 보장되는 방법만 쓴다([`place`]).
//! - 그림 시퀀스는 파일이 여럿이다. 첫 그림이나 마지막 그림의 이름이 이미 있으면 시작하지 않고, 같은 폴더의
//!   숨김 임시 폴더에 그린 뒤 그림마다 같은 방법으로 이름을 붙인다. 하나라도 붙이지 못하면 이 작업이 붙인
//!   이름을 모두 거둔다.
//! - 종료시키는 프로세스는 이 작업이 시작한 FFmpeg 하나뿐이다.

use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, SystemTime};

use katarina_core::RenderPlan;
use katarina_media::process::{ProcessSlot, command, drain_stderr};
use katarina_media::{FfmpegTools, hdr};

use crate::args::{ExportSettings, Pass, build_pass_args};
use crate::format::Format;

const TEMP_PREFIX: &str = ".katarina-export-";
const TEMP_SUFFIX: &str = ".partial";
/// 두 번 인코딩할 때 분석 기록 파일 이름에 붙는 말(FFmpeg가 뒤에 "-0.log"를 붙인다).
const PASS_LOG: &str = "-pass";
/// 이 시간 동안 바뀌지 않은 임시 파일은 강제 종료된 작업이 남긴 것으로 본다.
const STALE_AFTER: Duration = Duration::from_secs(60 * 60);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExportError {
    /// 시퀀스가 비어 있다.
    NothingToExport,
    /// 목적지가 원본 영상과 같은 파일이다.
    DestinationIsSource(PathBuf),
    /// 목적지에 이미 파일이 있다.
    DestinationExists(PathBuf),
    /// 목적지 폴더가 없다.
    FolderMissing(PathBuf),
    /// 목적지 폴더에 쓸 수 없다.
    FolderNotWritable { folder: PathBuf, detail: String },
    /// 원본 영상이 사라졌다.
    SourceMissing(PathBuf),
    /// FFmpeg를 실행할 수 없다.
    FfmpegUnavailable(String),
    /// FFmpeg가 오류로 끝났다.
    EncodingFailed(String),
    /// 완성된 파일을 목적지로 옮기지 못했다.
    FinalizeFailed(String),
    /// 쓰는 도중에 취소했다(프레임 내보내기).
    Cancelled,
}

impl fmt::Display for ExportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NothingToExport => write!(f, "the sequence is empty"),
            Self::DestinationIsSource(path) => write!(f, "{} is the source file", path.display()),
            Self::DestinationExists(path) => write!(f, "{} already exists", path.display()),
            Self::FolderMissing(path) => write!(f, "folder {} does not exist", path.display()),
            Self::FolderNotWritable { folder, detail } => write!(f, "cannot write to {}: {detail}", folder.display()),
            Self::SourceMissing(path) => write!(f, "source {} is missing", path.display()),
            Self::FfmpegUnavailable(detail) => write!(f, "could not start ffmpeg: {detail}"),
            Self::EncodingFailed(detail) => write!(f, "ffmpeg failed: {detail}"),
            Self::FinalizeFailed(detail) => write!(f, "could not move the result into place: {detail}"),
            Self::Cancelled => write!(f, "cancelled"),
        }
    }
}

impl std::error::Error for ExportError {}

#[derive(Clone, Debug, PartialEq)]
pub enum ExportStatus {
    /// 렌더링 중. `progress`는 0.0~1.0.
    Running {
        progress: f32,
    },
    /// 목적지에 완성된 파일이 있다.
    Succeeded(PathBuf),
    Failed(ExportError),
    Cancelled,
}

/// 진행 중이거나 끝난 내보내기 작업. 버리면(drop) 취소하고 정리한다.
pub struct ExportJob {
    shared: Arc<Shared>,
    slot: ProcessSlot,
    worker: Option<JoinHandle<()>>,
}

struct Shared {
    outcome: Mutex<Option<ExportStatus>>,
    frames_done: AtomicU64,
    total_frames: u64,
    cancelled: AtomicBool,
}

impl ExportJob {
    /// 내보내기를 시작한다. 목적지와 원본을 검사하고 바로 돌아온다. 오래 걸릴 수 있는 준비(클립 분석, 장마다 그려
    /// 두는 그림)와 FFmpeg는 작업 스레드가 맡는다: FFmpeg를 띄우지 못한 것도 [`ExportStatus::Failed`]로 알린다.
    /// `plan`은 이 시점의 스냅샷이라 이후의 편집과 무관하다. `wake`는 진행률이
    /// 바뀌거나 작업이 끝났을 때 작업 스레드에서 불린다.
    ///
    /// 그림 시퀀스의 `destination`은 이름의 본보기다(`그림.png` → `그림000.png`, `그림001.png`…).
    /// 끝나면 첫 그림의 경로를 알린다.
    pub fn start(
        tools: &FfmpegTools,
        plan: RenderPlan,
        destination: &Path,
        settings: &ExportSettings,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> Result<Self, ExportError> {
        if plan.segments.is_empty() || plan.total_frames <= 0 {
            return Err(ExportError::NothingToExport);
        }
        let destination = std::path::absolute(destination).map_err(|e| ExportError::FinalizeFailed(e.to_string()))?;
        let folder = destination
            .parent()
            .filter(|p| p.is_dir())
            .map(Path::to_path_buf)
            .ok_or_else(|| ExportError::FolderMissing(destination.clone()))?;
        let mut settings = settings.clone();
        // AAC 오디오는 이름이 .aac로 끝나면 ADTS로 쓴다(FilmCraft와 같다).
        settings.adts =
            settings.format == Format::Aac && destination.extension().is_some_and(|e| e.eq_ignore_ascii_case("aac"));
        let frames_per_pass = settings.output_frames(&plan);
        let stills = settings
            .format
            .is_image_sequence()
            .then(|| Stills::new(&destination, frames_per_pass));
        // 이 작업이 만들 이름들(그림 시퀀스는 처음과 끝).
        let names = match &stills {
            Some(stills) => vec![stills.path(0), stills.path(frames_per_pass - 1)],
            None => vec![destination.clone()],
        };
        // 중첩된 시퀀스 안에서 읽는 파일까지 본다.
        for asset in plan.media() {
            if !asset.info.path.is_file() {
                return Err(ExportError::SourceMissing(asset.info.path.clone()));
            }
            if let Some(name) = names.iter().find(|name| same_file(&asset.info.path, name)) {
                return Err(ExportError::DestinationIsSource(name.clone()));
            }
        }
        if let Some(name) = names.iter().find(|name| exists(name)) {
            return Err(ExportError::DestinationExists(name.clone()));
        }
        // 작업이 끝날 때까지 LUT 폴더의 그림(움직이는 마스크·그래픽)이 지워지지 않게 한다.
        let hold = hdr::hold_files();

        remove_stale_temps(&folder);
        // 임시 파일(그림 시퀀스는 폴더)을 직접 새로 만들어 폴더에 쓸 수 있는지 확인한다. 없을 때만 만들므로
        // 기존 파일을 건드릴 수 없다.
        let temp = temp_path(&folder);
        let created = if stills.is_some() {
            fs::create_dir(&temp)
        } else {
            OpenOptions::new().write(true).create_new(true).open(&temp).map(drop)
        };
        created.map_err(|e| ExportError::FolderNotWritable {
            folder: folder.clone(),
            detail: e.to_string(),
        })?;
        // FFmpeg가 쓰는 곳: 임시 파일, 그림 시퀀스는 임시 폴더 안의 번호 이름들.
        let target = match &stills {
            Some(stills) => temp.join(stills.pattern()),
            None => temp.clone(),
        };

        // 두 번 인코딩하면 첫 번째는 분석만 하고 기록 파일(임시 파일 이름 뒤에 "-pass")을 남긴다.
        let passes: &[Pass] = if settings.two_pass() {
            &[Pass::First, Pass::Second]
        } else {
            &[Pass::Only]
        };
        let pass_log = settings
            .two_pass()
            .then(|| PathBuf::from(format!("{}{PASS_LOG}", temp.display())));
        // 소리만 내보내면 FFmpeg가 알리는 프레임이 없다. 알리는 시각(out_time)도 `-copyts`에서는 첫 알림
        // 때까지 쓴 만큼 어긋나므로, 쓴 크기를 예상 크기와 견준다(PCM·AAC는 크기가 시간에 비례한다).
        let expected_bytes = settings
            .format
            .is_audio_only()
            .then(|| settings.estimated_bytes(&plan).unwrap_or(0).max(1));
        let slot = ProcessSlot::default();
        let shared = Arc::new(Shared {
            outcome: Mutex::new(None),
            frames_done: AtomicU64::new(0),
            total_frames: frames_per_pass * passes.len() as u64,
            cancelled: AtomicBool::new(false),
        });
        let (worker_shared, worker_slot) = (shared.clone(), slot.clone());
        let tools = tools.clone();
        let worker = thread::spawn(move || {
            let _hold = hold;
            // 클립의 장들을 분석하는 효과의 결과(미리 보기에서 이미 했으면 바로 끝난다).
            let stop = worker_shared.clone();
            katarina_media::analysis::prepare_until(&tools, &plan, &move || stop.cancelled.load(Ordering::Acquire));
            // HDR 원본의 SDR 변환 LUT과 색 보정 LUT. FFmpeg를 그 폴더에서 실행해 파일 이름으로 가리킨다.
            let lut_dir = hdr::prepare_plan(&plan);
            let mut result = match &lut_dir {
                Ok(_) => Ok(()),
                Err(e) => Err(ExportError::EncodingFailed(format!(
                    "could not write the HDR conversion table: {e}"
                ))),
            };
            // 인자를 지으며 장마다 그려 두는 그림(글자 효과의 시간, 라이트 릭…)을 다 그린다. 그동안 취소하면 그리기를
            // 그만두고 FFmpeg를 띄우지 않는다.
            let run = |settings: &ExportSettings, pass: Pass| {
                let stop = worker_shared.clone();
                let args = katarina_media::drawn::until(
                    move || stop.cancelled.load(Ordering::Acquire),
                    || build_pass_args(&plan, settings, &target, pass, pass_log.as_deref()),
                );
                if worker_shared.cancelled.load(Ordering::Acquire) {
                    return Err(std::io::Error::other("cancelled"));
                }
                let mut cmd = command(&tools.ffmpeg);
                cmd.args(args).stdout(Stdio::piped()).stderr(Stdio::piped());
                if let Ok(Some(dir)) = &lut_dir {
                    cmd.current_dir(dir);
                }
                cmd.spawn()
            };
            let mut settings = settings;
            let mut index = 0;
            while let Some(pass) = passes.get(index) {
                if result.is_err() || worker_shared.cancelled.load(Ordering::Acquire) {
                    break;
                }
                let (stdout, stderr) = match run(&settings, *pass) {
                    Ok(mut child) => {
                        let streams = (
                            child.stdout.take().expect("stdout is piped"),
                            drain_stderr(child.stderr.take().expect("stderr is piped")),
                        );
                        worker_slot.put(child);
                        // 준비하는 동안 취소했으면 막 띄운 것을 끝낸다.
                        if worker_shared.cancelled.load(Ordering::Acquire) {
                            worker_slot.kill();
                        }
                        streams
                    }
                    Err(e) if index == 0 => {
                        result = Err(ExportError::FfmpegUnavailable(e.to_string()));
                        break;
                    }
                    Err(e) => {
                        result = Err(ExportError::EncodingFailed(format!("could not start ffmpeg: {e}")));
                        break;
                    }
                };
                // FFmpeg는 `-progress`로 "frame=123", "total_size=4096" 같은 줄을 주기적으로 쓴다. 출력이
                // 닫히면 끝난 것이다.
                let before = frames_per_pass * index as u64;
                for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                    let done = match expected_bytes {
                        Some(expected) => line
                            .strip_prefix("total_size=")
                            .and_then(|v| v.trim().parse::<u64>().ok())
                            .map(|bytes| {
                                (u128::from(bytes) * u128::from(frames_per_pass) / u128::from(expected))
                                    .min(u128::from(frames_per_pass)) as u64
                            }),
                        None => line.strip_prefix("frame=").and_then(|v| v.trim().parse::<u64>().ok()),
                    };
                    if let Some(frames) = done {
                        worker_shared.frames_done.store(before + frames, Ordering::Release);
                        wake();
                    }
                }
                let status = worker_slot.reap();
                let log = stderr.join().unwrap_or_default();
                if !status.is_some_and(|s| s.success()) {
                    // 하드웨어 인코더가 프레임을 하나도 쓰기 전에 끝났으면(하드웨어가 없거나, 바쁘거나, 크기를
                    // 받지 않으면 시작하지 못한다) 같은 것을 x264로 다시 한다.
                    if settings.uses_hardware()
                        && worker_shared.frames_done.load(Ordering::Acquire) <= before
                        && !worker_shared.cancelled.load(Ordering::Acquire)
                    {
                        log::warn!("the hardware encoder did not start, encoding in software: {log}");
                        settings.hardware = false;
                        continue;
                    }
                    result = Err(ExportError::EncodingFailed(if log.is_empty() {
                        "ffmpeg exited with an error".into()
                    } else {
                        log
                    }));
                    break;
                }
                index += 1;
            }
            if let Some(prefix) = &pass_log {
                remove_pass_logs(prefix);
            }
            let cancelled = &worker_shared.cancelled;
            let outcome = if cancelled.load(Ordering::Acquire) {
                ExportStatus::Cancelled
            } else {
                let placed = match (result, &stills) {
                    (Err(error), _) => Err(error),
                    (Ok(()), Some(stills)) => place_stills(&temp, stills, cancelled, hard_link),
                    (Ok(()), None) if fs::metadata(&temp).is_ok_and(|m| m.len() > 0) => {
                        place(&temp, &destination, cancelled, hard_link).map(|placed| (placed, destination))
                    }
                    (Ok(()), None) => Err(ExportError::EncodingFailed("ffmpeg wrote an empty file".into())),
                };
                match placed {
                    Ok((Placed::Done, path)) => ExportStatus::Succeeded(path),
                    Ok((Placed::Cancelled, _)) => ExportStatus::Cancelled,
                    Err(error) => {
                        if let ExportError::EncodingFailed(log) = &error {
                            log::warn!("export failed: {log}");
                        }
                        ExportStatus::Failed(error)
                    }
                }
            };
            remove_temp(&temp);
            *worker_shared.outcome.lock().unwrap() = Some(outcome);
            wake();
        });
        Ok(Self {
            shared,
            slot,
            worker: Some(worker),
        })
    }

    /// 현재 상태. 기다리지 않는다.
    pub fn status(&self) -> ExportStatus {
        if let Some(outcome) = self.shared.outcome.lock().unwrap().clone() {
            return outcome;
        }
        let done = self.shared.frames_done.load(Ordering::Acquire) as f32;
        ExportStatus::Running {
            progress: (done / self.shared.total_frames as f32).clamp(0.0, 1.0),
        }
    }

    /// 취소를 요청하고 바로 돌아온다. FFmpeg를 종료시키고 임시 파일을 지우는 것은 작업 스레드가 한다.
    pub fn cancel(&self) {
        self.shared.cancelled.store(true, Ordering::Release);
        self.slot.kill();
    }

    /// 작업이 끝날 때까지 기다려 결과를 돌려준다. UI 스레드에서 부르지 않는다.
    pub fn wait(mut self) -> ExportStatus {
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
        self.status()
    }
}

impl Drop for ExportJob {
    /// 아직 진행 중이면 취소하고, FFmpeg가 종료되고 임시 파일이 지워질 때까지 기다린다.
    fn drop(&mut self) {
        if let Some(worker) = self.worker.take() {
            if !worker.is_finished() {
                self.cancel();
            }
            let _ = worker.join();
        }
    }
}

/// 심볼릭 링크 자체도 "있는 것"으로 본다.
pub(crate) fn exists(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

/// 두 경로가 같은 파일을 가리키는지(대소문자만 다른 이름, 링크 포함).
pub(crate) fn same_file(a: &Path, b: &Path) -> bool {
    match (fs::canonicalize(a), fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

/// 두 번 인코딩의 분석 기록 파일(`<앞부분>-0.log`, `.mbtree`, 쓰다 남은 `.temp`)을 지운다.
fn remove_pass_logs(prefix: &Path) {
    let (Some(folder), Some(stem)) = (prefix.parent(), prefix.file_name().and_then(|n| n.to_str())) else {
        return;
    };
    let Ok(entries) = fs::read_dir(folder) else { return };
    for entry in entries.flatten() {
        if entry.file_name().to_str().is_some_and(|n| n.starts_with(stem)) {
            let _ = fs::remove_file(entry.path());
        }
    }
}

/// 임시 파일이나 임시 폴더(그림 시퀀스)를 지운다.
fn remove_temp(temp: &Path) {
    if temp.is_dir() {
        let _ = fs::remove_dir_all(temp);
    } else {
        let _ = fs::remove_file(temp);
    }
}

/// 그림 시퀀스의 이름들: 고른 이름의 줄기 뒤에 0부터 센 번호(구분자 없이, 그림 수에 맞춰 최소 세 자리)와
/// 확장자. FilmCraft `pcm.rs`와 같다(`그림.png` → `그림000.png`, `그림001.png`…).
#[derive(Clone, Debug, PartialEq, Eq)]
struct Stills {
    folder: PathBuf,
    stem: std::ffi::OsString,
    extension: std::ffi::OsString,
    digits: usize,
}

impl Stills {
    /// `count`장을 `destination`을 본보기로 이름 짓는다.
    fn new(destination: &Path, count: u64) -> Self {
        Self {
            folder: destination.parent().map(Path::to_path_buf).unwrap_or_default(),
            stem: destination.file_stem().unwrap_or_default().to_os_string(),
            extension: destination.extension().unwrap_or_default().to_os_string(),
            digits: count.saturating_sub(1).to_string().len().max(3),
        }
    }

    /// `n`번째 그림의 경로.
    fn path(&self, n: u64) -> PathBuf {
        let mut name = self.stem.clone();
        name.push(format!("{n:0width$}.", width = self.digits));
        name.push(&self.extension);
        self.folder.join(name)
    }

    /// 임시 폴더 안에서 FFmpeg가 쓸 번호 이름(번호만, 고른 이름의 `%` 같은 글자가 끼지 않게).
    fn pattern(&self) -> std::ffi::OsString {
        let mut name = std::ffi::OsString::from(format!("%0{}d.", self.digits));
        name.push(&self.extension);
        name
    }
}

/// 임시 폴더에 그린 그림들을 번호 순으로 [`place`]해 이름을 붙이고 첫 그림의 경로를 돌려준다. 하나라도 붙이지
/// 못하면(이미 있는 이름 포함) 이 작업이 붙인 이름을 모두 거둔다. 임시 폴더는 지우지 않는다.
fn place_stills(
    temp: &Path,
    stills: &Stills,
    cancelled: &AtomicBool,
    link: fn(&Path, &Path) -> io::Result<()>,
) -> Result<(Placed, PathBuf), ExportError> {
    let mut drawn: Vec<(u64, PathBuf)> = fs::read_dir(temp)
        .map_err(|e| ExportError::FinalizeFailed(e.to_string()))?
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            let n = path.file_stem()?.to_str()?.parse::<u64>().ok()?;
            Some((n, path))
        })
        .collect();
    drawn.sort();
    let Some((first, _)) = drawn.first() else {
        return Err(ExportError::EncodingFailed("ffmpeg wrote no pictures".into()));
    };
    let first = stills.path(*first);
    let mut placed: Vec<PathBuf> = Vec::new();
    for (n, file) in &drawn {
        let name = stills.path(*n);
        match place(file, &name, cancelled, link) {
            Ok(Placed::Done) => placed.push(name),
            other => {
                for name in &placed {
                    let _ = fs::remove_file(name);
                }
                return other.map(|placed| (placed, first));
            }
        }
    }
    Ok((Placed::Done, first))
}

pub(crate) fn temp_path(folder: &Path) -> PathBuf {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    folder.join(format!("{TEMP_PREFIX}{}-{n}{TEMP_SUFFIX}", std::process::id()))
}

/// 앱이 강제 종료되어 남은 임시 파일(그림 시퀀스는 임시 폴더)을 지운다.
///
/// 이름이 이 앱의 임시 파일 형식이고 한 시간 넘게 바뀌지 않은 것만 지운다.
/// 쓰는 중인 파일은 계속 갱신되므로 걸리지 않고, 이 프로세스가 만든 것은 건너뛴다.
fn remove_stale_temps(folder: &Path) {
    let own = format!("{TEMP_PREFIX}{}-", std::process::id());
    let Ok(entries) = fs::read_dir(folder) else { return };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        let ours = name.ends_with(TEMP_SUFFIX) || name.contains(&format!("{TEMP_SUFFIX}{PASS_LOG}"));
        if !name.starts_with(TEMP_PREFIX) || !ours || name.starts_with(&own) {
            continue;
        }
        // 링크는 따라가지 않는다(`DirEntry::metadata`는 링크 자체를 본다).
        let Ok(meta) = entry.metadata() else { continue };
        let idle = meta
            .modified()
            .ok()
            .and_then(|modified| SystemTime::now().duration_since(modified).ok());
        if idle.is_some_and(|idle| idle >= STALE_AFTER) {
            let removed = if meta.is_dir() {
                fs::remove_dir_all(entry.path())
            } else if meta.is_file() {
                fs::remove_file(entry.path())
            } else {
                continue;
            };
            match removed {
                Ok(()) => log::info!("removed a stale export file left by an earlier run"),
                Err(e) => log::warn!("could not remove a stale export file: {e}"),
            }
        }
    }
}

pub(crate) fn hard_link(from: &Path, to: &Path) -> io::Result<()> {
    fs::hard_link(from, to)
}

/// [`place`]의 결과.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Placed {
    Done,
    /// 복사 도중 취소됐다. 목적지에는 아무것도 남지 않았다.
    Cancelled,
}

/// 완성된 임시 파일의 내용을 목적지 이름으로 확정한다. 임시 파일은 지우지 않는다.
///
/// 어떤 경우에도 이미 있는 파일을 덮어쓰지 않는다. 목적지가 있으면(방금 생겼더라도)
/// [`ExportError::DestinationExists`]로 실패하고 그 파일은 건드리지 않는다.
///
/// 1. 하드 링크(`link`). 목적지가 있으면 실패한다. 확인과 생성이 한 동작이다.
/// 2. 하드 링크를 쓸 수 없는 곳(exFAT·FAT, 일부 네트워크 드라이브)에서는
///    목적지를 "없을 때만 만들기"로 새로 만들고 거기에 내용을 복사한다.
///    이것도 확인과 생성이 한 동작이고, 그 뒤로는 이 작업이 만든 파일에만 쓴다.
pub(crate) fn place(
    temp: &Path,
    destination: &Path,
    cancelled: &AtomicBool,
    link: impl FnOnce(&Path, &Path) -> io::Result<()>,
) -> Result<Placed, ExportError> {
    let exists = || ExportError::DestinationExists(destination.to_path_buf());
    let link_error = match link(temp, destination) {
        Ok(()) => return Ok(Placed::Done),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => return Err(exists()),
        Err(e) => e,
    };
    log::info!("hard links are not available here ({link_error}); copying into a newly created file");

    let mut output = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(destination)
        .map_err(|e| match e.kind() {
            io::ErrorKind::AlreadyExists => exists(),
            _ => ExportError::FinalizeFailed(e.to_string()),
        })?;
    // 여기부터 목적지는 이 작업이 방금 만든 파일이다. 끝까지 쓰지 못하면 지운다.
    let copied = (|| -> io::Result<Placed> {
        let mut input = File::open(temp)?;
        let mut buffer = vec![0u8; 1024 * 1024];
        loop {
            if cancelled.load(Ordering::Acquire) {
                return Ok(Placed::Cancelled);
            }
            let read = input.read(&mut buffer)?;
            if read == 0 {
                break;
            }
            output.write_all(&buffer[..read])?;
        }
        output.sync_all()?;
        Ok(Placed::Done)
    })();
    drop(output);
    if !matches!(copied, Ok(Placed::Done)) {
        let _ = fs::remove_file(destination);
    }
    copied.map_err(|e| ExportError::FinalizeFailed(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn idle() -> AtomicBool {
        AtomicBool::new(false)
    }

    /// 하드 링크를 지원하지 않는 파일 시스템처럼 동작한다.
    fn no_links(_: &Path, _: &Path) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }

    #[test]
    fn finished_file_takes_the_destination_name() {
        let dir = tempfile::tempdir().unwrap();
        let (temp, dest) = (dir.path().join("t.partial"), dir.path().join("결과 영상.mp4"));
        fs::write(&temp, b"video").unwrap();
        assert_eq!(place(&temp, &dest, &idle(), hard_link), Ok(Placed::Done));
        assert_eq!(fs::read(&dest).unwrap(), b"video");
    }

    #[test]
    fn an_existing_destination_is_never_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let (temp, dest) = (dir.path().join("t.partial"), dir.path().join("out.mp4"));
        fs::write(&temp, b"new").unwrap();
        fs::write(&dest, b"user file").unwrap();
        for attempt in [
            place(&temp, &dest, &idle(), hard_link),
            place(&temp, &dest, &idle(), no_links),
        ] {
            assert_eq!(attempt, Err(ExportError::DestinationExists(dest.clone())));
            assert_eq!(fs::read(&dest).unwrap(), b"user file");
        }
        assert_eq!(
            fs::read(&temp).unwrap(),
            b"new",
            "the rendered file is left for the caller"
        );
    }

    #[test]
    fn without_hard_links_the_result_is_copied_into_a_new_file() {
        let dir = tempfile::tempdir().unwrap();
        let (temp, dest) = (dir.path().join("t.partial"), dir.path().join("결과 영상.mp4"));
        // 버퍼(1MiB)보다 커서 여러 번에 나눠 복사된다.
        let content: Vec<u8> = (0..2_500_000u32).map(|i| (i % 251) as u8).collect();
        fs::write(&temp, &content).unwrap();
        assert_eq!(place(&temp, &dest, &idle(), no_links), Ok(Placed::Done));
        assert_eq!(fs::read(&dest).unwrap(), content);
    }

    #[test]
    fn a_file_that_appears_at_the_last_moment_is_not_overwritten() {
        // 하드 링크가 안 되는 곳에서, 확정 직전에 다른 프로그램이 같은 이름의 파일을 만든 경우.
        // 예전의 "있는지 확인 → rename" 방식은 이 틈에 생긴 파일을 덮어썼다.
        let dir = tempfile::tempdir().unwrap();
        let (temp, dest) = (dir.path().join("t.partial"), dir.path().join("out.mp4"));
        fs::write(&temp, b"new").unwrap();
        let racing_link = |_: &Path, destination: &Path| {
            fs::write(destination, b"written by someone else")?;
            Err(io::ErrorKind::Unsupported.into())
        };
        assert_eq!(
            place(&temp, &dest, &idle(), racing_link),
            Err(ExportError::DestinationExists(dest.clone()))
        );
        assert_eq!(fs::read(&dest).unwrap(), b"written by someone else");
    }

    #[test]
    fn cancelling_during_the_copy_leaves_no_destination() {
        let dir = tempfile::tempdir().unwrap();
        let (temp, dest) = (dir.path().join("t.partial"), dir.path().join("out.mp4"));
        fs::write(&temp, vec![7u8; 100_000]).unwrap();
        assert_eq!(
            place(&temp, &dest, &AtomicBool::new(true), no_links),
            Ok(Placed::Cancelled)
        );
        assert!(!dest.exists());
    }

    #[test]
    fn a_failed_copy_removes_what_it_created() {
        let dir = tempfile::tempdir().unwrap();
        let (missing_temp, dest) = (dir.path().join("gone.partial"), dir.path().join("out.mp4"));
        let result = place(&missing_temp, &dest, &idle(), no_links);
        assert!(matches!(result, Err(ExportError::FinalizeFailed(_))), "{result:?}");
        assert!(!dest.exists());
    }

    #[test]
    fn only_old_temp_files_of_other_runs_are_cleaned_up() {
        let dir = tempfile::tempdir().unwrap();
        let old = SystemTime::now() - Duration::from_secs(2 * 60 * 60);
        let make = |name: &str, modified: Option<SystemTime>| {
            let path = dir.path().join(name);
            let file = File::create(&path).unwrap();
            if let Some(time) = modified {
                file.set_modified(time).unwrap();
            }
            path
        };
        let stale = make(".katarina-export-1-0.partial", Some(old));
        let fresh = make(".katarina-export-1-1.partial", None);
        let own = make(&format!(".katarina-export-{}-9.partial", std::process::id()), Some(old));
        let user_file = make("여행 영상.mp4", Some(old));
        let lookalike = make(".katarina-export-notes.txt", Some(old));

        remove_stale_temps(dir.path());
        assert!(!stale.exists(), "an old leftover is removed");
        assert!(fresh.exists(), "a file that is still being written is kept");
        assert!(own.exists(), "this process's own files are kept");
        assert!(
            user_file.exists() && lookalike.exists(),
            "other files are never touched"
        );
    }

    #[test]
    fn still_names_follow_filmcraft() {
        let stills = Stills::new(Path::new("/폴더/Sequence 01.png"), 30);
        assert_eq!(stills.path(0), Path::new("/폴더/Sequence 01000.png"));
        assert_eq!(stills.path(29), Path::new("/폴더/Sequence 01029.png"));
        assert_eq!(stills.pattern(), "%03d.png");
        // 2000장이면 네 자리, 이름의 %는 FFmpeg에 넘기지 않는다.
        let stills = Stills::new(Path::new("/f/100%.tif"), 2000);
        assert_eq!(stills.path(1234), Path::new("/f/100%1234.tif"));
        assert_eq!(stills.pattern(), "%04d.tif");
        assert_eq!(Stills::new(Path::new("/f/x.tif"), 1000).digits, 3);
    }

    #[test]
    fn stills_are_placed_in_order_and_withdrawn_if_one_name_is_taken() {
        let dir = tempfile::tempdir().unwrap();
        let temp = dir.path().join(".katarina-export-1-0.partial");
        fs::create_dir(&temp).unwrap();
        for n in 0..3 {
            fs::write(temp.join(format!("{n:03}.png")), [n as u8]).unwrap();
        }
        let stills = Stills::new(&dir.path().join("그림.png"), 3);
        // 가운데 이름이 이미 있다: 아무것도 남기지 않고 그 파일도 건드리지 않는다.
        fs::write(stills.path(1), b"user").unwrap();
        for link in [hard_link, no_links] {
            assert_eq!(
                place_stills(&temp, &stills, &idle(), link),
                Err(ExportError::DestinationExists(stills.path(1)))
            );
            assert!(!stills.path(0).exists() && !stills.path(2).exists());
            assert_eq!(fs::read(stills.path(1)).unwrap(), b"user");
        }
        fs::remove_file(stills.path(1)).unwrap();
        assert_eq!(
            place_stills(&temp, &stills, &idle(), hard_link),
            Ok((Placed::Done, stills.path(0)))
        );
        for n in 0..3 {
            assert_eq!(fs::read(stills.path(n)).unwrap(), [n as u8]);
        }
        // 그림이 하나도 없으면 실패다.
        let empty = dir.path().join("empty");
        fs::create_dir(&empty).unwrap();
        assert!(matches!(
            place_stills(&empty, &stills, &idle(), hard_link),
            Err(ExportError::EncodingFailed(_))
        ));
    }

    // Windows에서는 폴더를 파일처럼 열어 시각을 바꿀 수 없다.
    #[cfg(unix)]
    #[test]
    fn stale_temp_folders_are_cleaned_up_too() {
        let dir = tempfile::tempdir().unwrap();
        let old = SystemTime::now() - Duration::from_secs(2 * 60 * 60);
        let stale = dir.path().join(".katarina-export-1-0.partial");
        fs::create_dir(&stale).unwrap();
        File::create(stale.join("000.png")).unwrap().set_modified(old).unwrap();
        File::open(&stale).unwrap().set_modified(old).unwrap();
        let user = dir.path().join("내 그림");
        fs::create_dir(&user).unwrap();
        File::open(&user).unwrap().set_modified(old).unwrap();
        remove_stale_temps(dir.path());
        assert!(!stale.exists());
        assert!(user.exists());
    }

    #[test]
    fn temp_names_are_unique_and_hidden() {
        let folder = Path::new("/some/folder");
        let (a, b) = (temp_path(folder), temp_path(folder));
        assert_ne!(a, b);
        assert!(
            a.file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with(".katarina-export-")
        );
        assert_eq!(a.parent(), Some(folder));
    }

    #[test]
    fn same_file_sees_through_links() {
        let dir = tempfile::tempdir().unwrap();
        let original = dir.path().join("a.mp4");
        fs::write(&original, b"x").unwrap();
        assert!(same_file(&original, &dir.path().join(".").join("a.mp4")));
        assert!(!same_file(&original, &dir.path().join("missing.mp4")));
        #[cfg(unix)]
        {
            let link = dir.path().join("link.mp4");
            std::os::unix::fs::symlink(&original, &link).unwrap();
            assert!(same_file(&original, &link));
            assert!(exists(&link));
        }
    }
}
