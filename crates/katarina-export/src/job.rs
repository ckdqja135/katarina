//! 내보내기 작업의 실행, 진행률, 취소, 파일 처리.
//!
//! 사용자의 파일을 지키는 규칙:
//!
//! - 이미 있는 파일은 덮어쓰지 않는다. 목적지가 있으면 시작하지 않고, 렌더링
//!   도중에 생겨도 마지막 단계에서 다시 확인해 건드리지 않는다.
//! - 결과는 목적지와 같은 폴더의 임시 파일에 쓴다. FFmpeg가 성공으로 끝났을
//!   때만 목적지 이름을 붙인다. 실패·취소하면 임시 파일을 지우고 목적지에는
//!   아무것도 남기지 않는다.
//! - 종료시키는 프로세스는 이 작업이 시작한 FFmpeg 하나뿐이다.

use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::{self, BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

use katarina_core::RenderPlan;
use katarina_media::FfmpegTools;
use katarina_media::process::{ProcessSlot, command, drain_stderr};

use crate::args::{ExportSettings, build_args};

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
    /// 내보내기를 시작한다. 목적지와 원본을 검사하고 FFmpeg를 띄운 뒤 바로 돌아온다.
    /// `plan`은 이 시점의 스냅샷이라 이후의 편집과 무관하다. `wake`는 진행률이
    /// 바뀌거나 작업이 끝났을 때 작업 스레드에서 불린다.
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
        for asset in &plan.assets {
            if !asset.info.path.is_file() {
                return Err(ExportError::SourceMissing(asset.info.path.clone()));
            }
            if same_file(&asset.info.path, &destination) {
                return Err(ExportError::DestinationIsSource(destination));
            }
        }
        if exists(&destination) {
            return Err(ExportError::DestinationExists(destination));
        }

        // 임시 파일을 직접 새로 만들어 폴더에 쓸 수 있는지 확인한다. `create_new`라 기존 파일을 건드릴 수 없다.
        let temp = temp_path(&folder);
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)
            .map_err(|e| ExportError::FolderNotWritable {
                folder: folder.clone(),
                detail: e.to_string(),
            })?;

        let spawned = command(&tools.ffmpeg)
            .args(build_args(&plan, settings, &temp))
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn();
        let mut child = match spawned {
            Ok(child) => child,
            Err(e) => {
                let _ = fs::remove_file(&temp);
                return Err(ExportError::FfmpegUnavailable(e.to_string()));
            }
        };
        let stdout = child.stdout.take().expect("stdout is piped");
        let stderr = drain_stderr(child.stderr.take().expect("stderr is piped"));
        let slot = ProcessSlot::default();
        slot.put(child);

        let shared = Arc::new(Shared {
            outcome: Mutex::new(None),
            frames_done: AtomicU64::new(0),
            total_frames: plan.total_frames as u64,
            cancelled: AtomicBool::new(false),
        });
        let (worker_shared, worker_slot) = (shared.clone(), slot.clone());
        let worker = thread::spawn(move || {
            // FFmpeg는 `-progress`로 "frame=123" 같은 줄을 주기적으로 쓴다. 출력이 닫히면 끝난 것이다.
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if let Some(frames) = line.strip_prefix("frame=").and_then(|v| v.trim().parse::<u64>().ok()) {
                    worker_shared.frames_done.store(frames, Ordering::Release);
                    wake();
                }
            }
            let status = worker_slot.reap();
            let log = stderr.join().unwrap_or_default();
            let outcome = if worker_shared.cancelled.load(Ordering::Acquire) {
                let _ = fs::remove_file(&temp);
                ExportStatus::Cancelled
            } else if status.is_some_and(|s| s.success()) && fs::metadata(&temp).is_ok_and(|m| m.len() > 0) {
                match move_into_place(&temp, &destination) {
                    Ok(()) => ExportStatus::Succeeded(destination),
                    Err(error) => {
                        let _ = fs::remove_file(&temp);
                        ExportStatus::Failed(error)
                    }
                }
            } else {
                let _ = fs::remove_file(&temp);
                log::warn!("export failed: {log}");
                ExportStatus::Failed(ExportError::EncodingFailed(if log.is_empty() {
                    "ffmpeg exited with an error".into()
                } else {
                    log
                }))
            };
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
fn exists(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

/// 두 경로가 같은 파일을 가리키는지(대소문자만 다른 이름, 링크 포함).
fn same_file(a: &Path, b: &Path) -> bool {
    match (fs::canonicalize(a), fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

fn temp_path(folder: &Path) -> PathBuf {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    folder.join(format!(".katarina-export-{}-{n}.partial", std::process::id()))
}

/// 완성된 임시 파일에 목적지 이름을 붙인다. 목적지가 그사이 생겼으면 실패하고 그 파일은 건드리지 않는다.
fn move_into_place(temp: &Path, destination: &Path) -> Result<(), ExportError> {
    // 하드 링크는 목적지가 이미 있으면 실패한다. 확인과 생성이 한 번에 일어나므로 경쟁이 없다.
    match fs::hard_link(temp, destination) {
        Ok(()) => {
            let _ = fs::remove_file(temp);
            Ok(())
        }
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
            Err(ExportError::DestinationExists(destination.to_path_buf()))
        }
        Err(_) => {
            // 하드 링크를 지원하지 않는 파일 시스템(exFAT 등). 확인 후 이름을 바꾼다.
            if exists(destination) {
                return Err(ExportError::DestinationExists(destination.to_path_buf()));
            }
            fs::rename(temp, destination).map_err(|e| ExportError::FinalizeFailed(e.to_string()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finished_file_takes_the_destination_name() {
        let dir = tempfile::tempdir().unwrap();
        let (temp, dest) = (dir.path().join("t.partial"), dir.path().join("결과 영상.mp4"));
        fs::write(&temp, b"video").unwrap();
        move_into_place(&temp, &dest).unwrap();
        assert_eq!(fs::read(&dest).unwrap(), b"video");
        assert!(!temp.exists());
    }

    #[test]
    fn an_existing_destination_is_never_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let (temp, dest) = (dir.path().join("t.partial"), dir.path().join("out.mp4"));
        fs::write(&temp, b"new").unwrap();
        fs::write(&dest, b"user file").unwrap();
        assert_eq!(
            move_into_place(&temp, &dest),
            Err(ExportError::DestinationExists(dest.clone()))
        );
        assert_eq!(fs::read(&dest).unwrap(), b"user file");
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
