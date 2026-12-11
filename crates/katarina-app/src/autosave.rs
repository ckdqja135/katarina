//! 자동 저장과 충돌 복구. 동작은 FilmCraft(`crates/engine/src/autosave.rs`)와 같다.
//!
//! **자동 저장**(설정 ▸ 자동 저장): 자동 저장 간격마다, 지난 자동 저장 뒤에 프로젝트가 바뀌었으면
//! 프로젝트 옆 `Auto-Save` 폴더에 사본을 쓰고 최대 버전 수만 남긴다([`names`]). 저장한 적 없는
//! 프로젝트는 앱 데이터 폴더의 `Auto-Save`에 "제목 없음"으로 쓴다. "자동 저장 시 현재 프로젝트도
//! 저장"이 켜져 있으면 프로젝트 파일도 쓴다.
//!
//! **복구 사본**: 저장하지 않은 변경이 있으면 편집이 멈추고 잠시 뒤(편집이 이어져도 최소 업데이트 간격마다)
//! `<앱 데이터>/Recovery/<세션>/snapshot.katarina`에 쓴다. 실행 중인 앱은 세션 폴더의 `lock` 파일을
//! 운영체제 잠금으로 잡고 있다. 앱이 비정상 종료되면 잠금이 풀리므로, 다음 실행에서 잠금을 잡을 수 있고
//! 사본이 든 세션 폴더가 복구 후보다("{시각}의 저장 안 된 변경 사항을 복구할까요?"). 저장하면 사본을
//! 지우고, 정상 종료하면 세션 폴더를 지운다. 세션 폴더는 이름이 `<시작 유닉스 초>-<pid>[-<번호>]`인 것만
//! 보고, 지울 때는 이 앱이 만든 파일만 지운다(모르는 파일이 있으면 폴더가 남는다).
//!
//! **스레드**: 화면 스레드는 프로젝트가 바뀔 때 [`ProjectSnapshot`](파일에 쓸 문서의 사본)을 채널로
//! 넘기기만 한다. JSON으로 만들고 파일에 쓰는 일은 모두 작업 스레드가 한다. 화면 스레드의 저장과 "현재
//! 프로젝트도 저장"이 겹치면 화면 스레드의 저장이 이긴다([`Persistence::write_project`]).

pub mod names;

use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use katarina_core::{Project, ProjectSnapshot};
use katarina_i18n::{t, t_dyn, tf, tn};
use serde::{Deserialize, Serialize};

use crate::prefs::AutoSavePrefs;
use crate::project_file;

const SNAPSHOT: &str = "snapshot.katarina";
const META: &str = "session.json";
const LOCK: &str = "lock";
const RECOVERY_DIR: &str = "Recovery";
/// 작업 스레드가 멈췄을 때 알리는 말.
const WORKER_STOPPED: &str =
    tn!("자동 저장이 멈춰 자동 저장과 복구 사본을 쓸 수 없습니다. 파일 ▸ 저장으로 변경 사항을 저장하세요.");

pub fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// 앱 데이터 폴더 안의 복구 사본 폴더.
pub fn recovery_root(data_dir: &Path) -> PathBuf {
    data_dir.join(RECOVERY_DIR)
}

// ------------------------------------------------------------------ 복구 후보

/// 복구 사본 옆에 쓰는 세션 정보(`session.json`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct JournalMeta {
    pub pid: u32,
    pub started_unix: i64,
    /// 복구 사본을 쓴 시각.
    pub saved_unix: i64,
    pub project_name: String,
    /// 저장한 적 있는 프로젝트면 그 파일.
    pub project_path: Option<PathBuf>,
    /// 저장하지 않은 변경이 있는 채로 앱을 정상 종료했다(비정상 종료가 아니다).
    pub clean_exit: bool,
}

/// 끝난 세션이 남긴 저장하지 않은 변경.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecoveryCandidate {
    /// 세션 폴더 이름.
    pub id: String,
    pub dir: PathBuf,
    pub meta: JournalMeta,
}

/// 세션 폴더 이름 `<시작 유닉스 초>-<pid>`나 `<시작 유닉스 초>-<pid>-<번호>`인지.
fn is_session_name(name: &str) -> bool {
    let parts: Vec<&str> = name.split('-').collect();
    (2..=3).contains(&parts.len())
        && parts
            .iter()
            .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
}

/// 이 앱이 세션 폴더에 만드는 파일: 잠금, 세션 정보, 복구 사본과 그 둘을 쓰다 남은 임시 파일.
fn is_session_file(name: &str) -> bool {
    [LOCK, META, SNAPSHOT].contains(&name) || [META, SNAPSHOT].iter().any(|f| project_file::is_temp_for(name, f))
}

/// 세션 폴더를 지운다. 복구 사본을 먼저 지우고(못 지우면 오류이고 세션은 그대로 후보다), 이 앱이 만든
/// 나머지 파일을 지운 뒤 빈 폴더를 지운다. 모르는 파일은 건드리지 않으므로 그런 파일이 있으면 폴더가 남는다.
fn remove_session(dir: &Path) -> io::Result<()> {
    match fs::remove_file(dir.join(SNAPSHOT)) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    for entry in fs::read_dir(dir)?.filter_map(Result::ok) {
        let ours = entry.file_name().to_str().is_some_and(is_session_file);
        if ours && entry.file_type().is_ok_and(|t| t.is_file()) {
            let _ = fs::remove_file(entry.path());
        }
    }
    let _ = fs::remove_dir(dir);
    Ok(())
}

/// 세션 폴더의 잠금이 풀려 있는지(그 앱이 끝났는지).
fn lock_is_free(dir: &Path) -> bool {
    let Ok(file) = File::options().read(true).write(true).open(dir.join(LOCK)) else {
        return true;
    };
    match file.try_lock() {
        Ok(()) => true,
        Err(fs::TryLockError::WouldBlock) => false,
        // 잠금을 지원하지 않는 파일 시스템: 끝났다고 본다(사본은 물어볼 뿐 몰래 지우지 않는다).
        Err(fs::TryLockError::Error(_)) => true,
    }
}

/// 끝난 세션들이 남긴 복구 사본, 새것부터. 사본이 없는 끝난 세션 폴더는 지운다. `skip`은 이 세션의 폴더다.
/// 이름이 세션 폴더의 꼴이 아닌 것은 보지도 지우지도 않는다.
pub fn scan_candidates(data_dir: &Path, skip: Option<&Path>) -> Vec<RecoveryCandidate> {
    let Ok(entries) = fs::read_dir(recovery_root(data_dir)) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for entry in entries.filter_map(Result::ok) {
        let dir = entry.path();
        let Some(id) = entry
            .file_name()
            .to_str()
            .filter(|n| is_session_name(n))
            .map(str::to_string)
        else {
            continue;
        };
        if !dir.is_dir() || Some(dir.as_path()) == skip || !lock_is_free(&dir) {
            continue;
        }
        if !dir.join(SNAPSHOT).is_file() {
            // 저장하지 않은 변경 없이 끝났거나, 첫 사본을 쓰기 전에 꺼졌다.
            let _ = remove_session(&dir);
            continue;
        }
        // 세션 정보가 없거나 망가져도 사본은 복구할 수 있다(정보는 기본값).
        let meta = fs::read(dir.join(META))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        found.push(RecoveryCandidate { id, dir, meta });
    }
    found.sort_by(|a, b| b.meta.saved_unix.cmp(&a.meta.saved_unix).then(b.id.cmp(&a.id)));
    found
}

/// 후보의 복구 사본을 읽는다.
pub fn load_candidate(candidate: &RecoveryCandidate) -> Result<Project, project_file::ReadError> {
    project_file::read(&candidate.dir.join(SNAPSHOT))
}

/// 후보를 버린다(이 앱이 만든 파일만 지운다).
pub fn discard_candidate(candidate: &RecoveryCandidate) -> io::Result<()> {
    remove_session(&candidate.dir)
}

// ------------------------------------------------------------------ 작업 스레드

/// [`Persistence::start`]의 설정.
#[derive(Clone)]
pub struct AutosaveConfig {
    pub data_dir: PathBuf,
    /// 그 유닉스 시각의 현지 시간대(초). 자동 저장 파일 이름과 화면의 시각에 쓴다.
    pub local_offset: fn(i64) -> i32,
    /// 편집이 멈춘 뒤 복구 사본을 쓰기까지 기다리는 시간.
    pub journal_debounce: Duration,
    /// 자동 저장 간격의 1분(테스트에서 줄인다).
    pub minute: Duration,
}

impl AutosaveConfig {
    pub fn new(data_dir: impl Into<PathBuf>) -> Self {
        Self {
            data_dir: data_dir.into(),
            local_offset: names::local_offset,
            journal_debounce: Duration::from_secs(1),
            minute: Duration::from_secs(60),
        }
    }
}

/// 문서 하나의 한 상태: (문서 번호, 상태 번호). 다른 프로젝트를 열면 문서 번호가 바뀐다.
pub type Version = (u64, u64);

/// 작업 스레드가 알려 오는 일.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WorkerEvent {
    Journaled {
        unix: i64,
    },
    AutoSaved {
        path: PathBuf,
        unix: i64,
    },
    /// "자동 저장 시 현재 프로젝트도 저장"으로 프로젝트 파일을 이 상태로 썼다.
    SavedProject {
        path: PathBuf,
        version: Version,
    },
    Error(String),
}

/// 마지막 활동(설정 ▸ 자동 저장에 보인다).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Status {
    pub last_auto_save_unix: Option<i64>,
    pub last_journal_unix: Option<i64>,
}

struct Snapshot {
    project: ProjectSnapshot,
    version: Version,
    path: Option<PathBuf>,
    /// 프로젝트 설정 ▸ 스크래치 디스크 ▸ 프로젝트 자동 저장(쓸 수 있는 폴더일 때만). 없으면 프로젝트 옆.
    auto_save_dir: Option<PathBuf>,
    /// 사본을 뜰 때까지 화면 스레드가 프로젝트 파일을 쓴 횟수([`Persistence::write_project`]).
    project_writes: u64,
}

impl Snapshot {
    /// 자동 저장 파일과 복구 목록에 쓰는 이름: 프로젝트 파일 이름, 저장한 적 없으면 "제목 없음".
    fn name(&self) -> String {
        self.path
            .as_deref()
            .and_then(Path::file_stem)
            .map_or_else(|| names::UNTITLED.to_string(), |s| s.to_string_lossy().into_owned())
    }
}

enum Msg {
    /// 이 상태에 저장하지 않은 변경이 있다.
    Dirty(Box<Snapshot>),
    /// 저장하지 않은 변경이 없다(방금 저장했거나 열었다): 복구 사본을 지운다.
    Clean,
    Prefs(AutoSavePrefs),
    /// 기다리는 복구 사본을 지금 쓰고 답한다. 참이면 사본이 마지막 상태를 담고 있다.
    Flush(Sender<Result<bool, String>>),
    Stop,
}

/// 화면 스레드가 마지막으로 알린 상태.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Sent {
    revision: u64,
    unsaved: bool,
    path: Option<PathBuf>,
    auto_save_dir: Option<PathBuf>,
}

/// 한 세션의 자동 저장과 복구 사본.
pub struct Persistence {
    pub data_dir: PathBuf,
    /// 이 세션의 복구 사본 폴더(잠금을 잡고 있다).
    pub session_dir: PathBuf,
    local_offset: fn(i64) -> i32,
    /// 끝난 세션들이 남긴 복구 사본(새것부터).
    pub candidates: Vec<RecoveryCandidate>,
    pub status: Status,
    /// 지금 문서의 번호([`Self::resync`]마다 바뀐다).
    document: u64,
    last_sent: Option<Sent>,
    /// [`Self::set_auto_save_dir`].
    auto_save_dir: Option<PathBuf>,
    /// 화면 스레드가 프로젝트 파일을 쓴 횟수. 작업 스레드는 이것을 잡은 채로 프로젝트 파일을 바꾼다.
    project_writes: Arc<Mutex<u64>>,
    lock: Option<File>,
    tx: Sender<Msg>,
    events: Receiver<WorkerEvent>,
    thread: Option<JoinHandle<()>>,
}

impl Persistence {
    /// 이 세션의 복구 사본 폴더를 만들어 잠그고, 끝난 세션들의 복구 사본을 찾고, 작업 스레드를 띄운다.
    /// `notify`는 작업 스레드가 알릴 일이 생길 때마다 부른다(화면을 다시 그리게).
    pub fn start(
        cfg: &AutosaveConfig,
        prefs: AutoSavePrefs,
        notify: impl Fn() + Send + Sync + 'static,
    ) -> io::Result<Self> {
        let root = recovery_root(&cfg.data_dir);
        fs::create_dir_all(&root)?;
        let started = unix_now();
        let pid = std::process::id();
        // 한 프로세스에서 1초 안에 여러 세션을 띄워도(테스트) 겹치지 않게.
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let session_dir = root.join(if n == 0 {
            format!("{started}-{pid}")
        } else {
            format!("{started}-{pid}-{n}")
        });
        fs::create_dir_all(&session_dir)?;
        let lock = File::options()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(session_dir.join(LOCK))?;
        // 잠금을 지원하지 않으면 끝난 세션을 가려내기 어려울 뿐, 앱은 그대로 쓴다.
        let _ = lock.try_lock();
        let candidates = scan_candidates(&cfg.data_dir, Some(&session_dir));
        let (tx, rx) = channel();
        let (events_tx, events) = channel();
        let now = Instant::now();
        let notify: Arc<dyn Fn() + Send + Sync> = Arc::new(notify);
        let project_writes = Arc::new(Mutex::new(0));
        let worker = Worker {
            data_dir: cfg.data_dir.clone(),
            session_dir: session_dir.clone(),
            local_offset: cfg.local_offset,
            debounce: cfg.journal_debounce,
            minute: cfg.minute,
            next_auto_save: now + cfg.minute * prefs.interval_minutes,
            prefs,
            events: events_tx.clone(),
            notify: notify.clone(),
            project_writes: project_writes.clone(),
            latest: None,
            journaled: None,
            auto_saved: None,
            first_pending: None,
            last_change: now,
            meta: JournalMeta {
                pid,
                started_unix: started,
                ..Default::default()
            },
        };
        let thread = std::thread::Builder::new()
            .name("katarina-autosave".into())
            .spawn(move || {
                // 작업 스레드의 버그가 앱을 끝내지 않게 하고, 멈췄다고 한 번 알린다.
                if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| worker.run(rx))).is_err() {
                    let _ = events_tx.send(WorkerEvent::Error(t_dyn(WORKER_STOPPED).into()));
                    notify();
                }
            })?;
        Ok(Self {
            data_dir: cfg.data_dir.clone(),
            session_dir,
            local_offset: cfg.local_offset,
            candidates,
            status: Status::default(),
            document: 0,
            last_sent: None,
            auto_save_dir: None,
            project_writes,
            lock: Some(lock),
            tx,
            events,
            thread: Some(thread),
        })
    }

    /// 프로젝트의 지금 상태를 작업 스레드에 알린다(바뀌었을 때만, 문서 사본과 채널 전송만 한다).
    /// `unsaved`가 아니면 복구 사본을 지운다.
    pub fn sync(&mut self, project: &Project, path: Option<&Path>, unsaved: bool) {
        let revision = project.revision();
        if self.last_sent.as_ref().is_some_and(|s| {
            s.revision == revision
                && s.unsaved == unsaved
                && s.path.as_deref() == path
                && s.auto_save_dir == self.auto_save_dir
        }) {
            return;
        }
        let path = path.map(Path::to_path_buf);
        let _ = self.tx.send(if unsaved {
            Msg::Dirty(Box::new(Snapshot {
                project: project.snapshot(),
                version: (self.document, revision),
                path: path.clone(),
                auto_save_dir: self.auto_save_dir.clone(),
                project_writes: *lock(&self.project_writes),
            }))
        } else {
            Msg::Clean
        });
        self.last_sent = Some(Sent {
            revision,
            unsaved,
            path,
            auto_save_dir: self.auto_save_dir.clone(),
        });
    }

    /// 자동 저장본을 둘 폴더(프로젝트 설정 ▸ 스크래치 디스크 ▸ 프로젝트 자동 저장). `None`이면 프로젝트 옆
    /// `Auto-Save`(저장하지 않았으면 데이터 폴더). 다음 [`Self::sync`]부터 쓴다.
    pub fn set_auto_save_dir(&mut self, dir: Option<PathBuf>) {
        self.auto_save_dir = dir;
    }

    /// 다른 프로젝트로 바꿨다: 다음 [`Self::sync`]는 상태 번호가 같아도 새 문서로 알린다.
    pub fn resync(&mut self) {
        self.document += 1;
        self.last_sent = None;
    }

    /// 작업 스레드가 쓴 상태가 지금 프로젝트(같은 문서, 같은 상태)인지.
    pub fn is_current(&self, version: Version, project: &Project) -> bool {
        version == (self.document, project.revision())
    }

    /// 화면 스레드가 프로젝트 파일을 쓴다(저장, 다른 이름으로 저장). 그 전에 뜬 사본으로 "현재 프로젝트도
    /// 저장"이 이 파일을 덮지 못한다: 작업 스레드는 쓴 횟수를 잡은 채로 바꿔 넣고, 그 사이에 이 저장이
    /// 있었으면 바꿔 넣지 않는다.
    pub fn write_project(&self, path: &Path, project: &Project) -> io::Result<()> {
        let mut writes = lock(&self.project_writes);
        *writes += 1;
        project_file::write(path, project)
    }

    pub fn set_prefs(&self, prefs: AutoSavePrefs) {
        let _ = self.tx.send(Msg::Prefs(prefs));
    }

    /// 기다리는 복구 사본을 지금 쓴다. 참이면 사본이 마지막으로 알린 상태를 담고 있고, 거짓이면 저장하지
    /// 않은 변경이 없다. 복구 사본 유지가 꺼져 있거나 쓰지 못하면 오류다.
    pub fn flush(&self) -> Result<bool, String> {
        let (tx, rx) = channel();
        self.tx
            .send(Msg::Flush(tx))
            .map_err(|_| t_dyn(WORKER_STOPPED).to_string())?;
        rx.recv_timeout(Duration::from_secs(30)).map_err(|e| match e {
            RecvTimeoutError::Timeout => t!("복구 사본을 쓰는 데 시간이 너무 오래 걸립니다.").to_string(),
            RecvTimeoutError::Disconnected => t_dyn(WORKER_STOPPED).to_string(),
        })?
    }

    /// 작업 스레드가 알려 온 일들. 상태([`Self::status`])도 고친다.
    pub fn drain_events(&mut self) -> Vec<WorkerEvent> {
        let events: Vec<WorkerEvent> = self.events.try_iter().collect();
        for event in &events {
            match event {
                WorkerEvent::Journaled { unix } => self.status.last_journal_unix = Some(*unix),
                WorkerEvent::AutoSaved { unix, .. } => self.status.last_auto_save_unix = Some(*unix),
                WorkerEvent::SavedProject { .. } | WorkerEvent::Error(_) => {}
            }
        }
        events
    }

    /// 현지 시각으로 쓴 유닉스 시각.
    pub fn local_time(&self, unix: i64) -> String {
        names::display_time(unix, (self.local_offset)(unix))
    }

    /// 앱을 정상 종료할 때: 기다리는 복구 사본을 쓰고 작업 스레드를 멈춘다. 저장하지 않은 변경이 남아
    /// 있으면 세션 폴더를 남겨(정상 종료로 표시) 다음 실행에서 묻고, 없으면 세션 폴더를 지운다.
    pub fn close(mut self) {
        if let Err(e) = self.flush() {
            log::warn!("recovery copy at shutdown: {e}");
        }
        self.stop_worker();
        self.lock.take();
        let meta_path = self.session_dir.join(META);
        if self.session_dir.join(SNAPSHOT).is_file() {
            if let Some(mut meta) = fs::read(&meta_path)
                .ok()
                .and_then(|bytes| serde_json::from_slice::<JournalMeta>(&bytes).ok())
            {
                meta.clean_exit = true;
                let _ = project_file::replace(&meta_path, &meta_json(&meta));
            }
        } else {
            let _ = remove_session(&self.session_dir);
        }
    }

    fn stop_worker(&mut self) {
        let _ = self.tx.send(Msg::Stop);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// 정상 종료하지 않고 사라지면(비정상 종료와 같다) 작업 스레드만 멈춘다. 잠금이 풀리고 세션 폴더는 남는다.
impl Drop for Persistence {
    fn drop(&mut self) {
        self.stop_worker();
    }
}

/// 독이 든 잠금도 연다(값은 쓴 횟수뿐이라 그대로 써도 된다).
fn lock(writes: &Mutex<u64>) -> MutexGuard<'_, u64> {
    writes.lock().unwrap_or_else(PoisonError::into_inner)
}

fn meta_json(meta: &JournalMeta) -> Vec<u8> {
    serde_json::to_vec_pretty(meta).expect("session info always serializes")
}

/// 복구 사본을 쓸 때: 편집이 멈추고 `debounce`가 지났을 때, 편집이 이어져도 처음 바뀐 뒤 `longest`가
/// 지났을 때 중 이른 쪽.
fn journal_due_at(last_change: Instant, first_pending: Instant, debounce: Duration, longest: Duration) -> Instant {
    (last_change + debounce).min(first_pending + longest)
}

struct Worker {
    data_dir: PathBuf,
    session_dir: PathBuf,
    local_offset: fn(i64) -> i32,
    debounce: Duration,
    minute: Duration,
    prefs: AutoSavePrefs,
    events: Sender<WorkerEvent>,
    notify: Arc<dyn Fn() + Send + Sync>,
    project_writes: Arc<Mutex<u64>>,
    /// 저장하지 않은 가장 새 상태(없으면 저장하지 않은 변경이 없다).
    latest: Option<Box<Snapshot>>,
    /// 복구 사본에 든 상태와 마지막으로 자동 저장한 상태.
    journaled: Option<Version>,
    auto_saved: Option<Version>,
    /// 복구 사본에 아직 없는 첫 변경과 마지막 변경의 시각.
    first_pending: Option<Instant>,
    last_change: Instant,
    next_auto_save: Instant,
    meta: JournalMeta,
}

impl Worker {
    fn interval(&self) -> Duration {
        self.minute * self.prefs.interval_minutes
    }

    fn journal_due(&self) -> Option<Instant> {
        let latest = self.latest.as_ref()?;
        if !self.prefs.recovery_journal || self.journaled == Some(latest.version) {
            return None;
        }
        let longest = Duration::from_secs(u64::from(self.prefs.recovery_interval_seconds));
        Some(journal_due_at(
            self.last_change,
            self.first_pending.unwrap_or(self.last_change),
            self.debounce,
            longest,
        ))
    }

    fn run(mut self, rx: Receiver<Msg>) {
        loop {
            let wake = [self.journal_due(), self.prefs.enabled.then_some(self.next_auto_save)]
                .into_iter()
                .flatten()
                .min();
            let msg = match wake {
                Some(at) => match rx.recv_timeout(at.saturating_duration_since(Instant::now())) {
                    Ok(msg) => Some(msg),
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(RecvTimeoutError::Disconnected) => return,
                },
                None => match rx.recv() {
                    Ok(msg) => Some(msg),
                    Err(_) => return,
                },
            };
            match msg {
                Some(Msg::Dirty(snapshot)) => {
                    let now = Instant::now();
                    self.first_pending.get_or_insert(now);
                    self.last_change = now;
                    self.latest = Some(snapshot);
                }
                Some(Msg::Clean) => {
                    self.latest = None;
                    self.first_pending = None;
                    self.clear_journal();
                }
                Some(Msg::Prefs(prefs)) => {
                    let (interval, journal) = (self.interval(), self.prefs.recovery_journal);
                    self.prefs = prefs;
                    if self.interval() != interval {
                        self.next_auto_save = Instant::now() + self.interval();
                    }
                    if journal && !self.prefs.recovery_journal {
                        self.clear_journal();
                    }
                }
                Some(Msg::Flush(reply)) => {
                    let result = match &self.latest {
                        None => Ok(false),
                        Some(_) if !self.prefs.recovery_journal => {
                            Err(t!("저장 안 된 변경 사항의 복구본 유지가 꺼져 있습니다.").to_string())
                        }
                        Some(latest) if self.journaled == Some(latest.version) => Ok(true),
                        Some(_) => self.write_journal().map(|()| true),
                    };
                    let _ = reply.send(result);
                }
                Some(Msg::Stop) => return,
                None => {}
            }
            let now = Instant::now();
            if self.journal_due().is_some_and(|at| at <= now) {
                // 실패는 알림으로 보냈다.
                let _ = self.write_journal();
            }
            if self.prefs.enabled && self.next_auto_save <= now {
                if self
                    .latest
                    .as_ref()
                    .is_some_and(|latest| self.auto_saved != Some(latest.version))
                {
                    self.auto_save();
                }
                self.next_auto_save = now + self.interval();
            }
        }
    }

    fn send(&self, event: WorkerEvent) {
        let _ = self.events.send(event);
        (self.notify)();
    }

    fn error(&self, message: String) {
        log::warn!("{message}");
        self.send(WorkerEvent::Error(message));
    }

    fn write_journal(&mut self) -> Result<(), String> {
        let Some(latest) = &self.latest else {
            return Ok(());
        };
        let json = latest.project.to_json();
        let unix = unix_now();
        let meta = JournalMeta {
            saved_unix: unix,
            project_name: latest.name(),
            project_path: latest.path.clone(),
            ..self.meta.clone()
        };
        // 사본을 먼저, 그다음에 그것을 복구 후보로 만드는 세션 정보를 쓴다.
        let written = project_file::replace(&self.session_dir.join(SNAPSHOT), json.as_bytes())
            .and_then(|()| project_file::replace(&self.session_dir.join(META), &meta_json(&meta)));
        match written {
            Ok(()) => {
                self.journaled = Some(latest.version);
                self.first_pending = None;
                self.send(WorkerEvent::Journaled { unix });
                Ok(())
            }
            Err(e) => {
                // 곧바로 다시 하지 않고 다음 간격에 다시 쓴다.
                let now = Instant::now();
                self.first_pending = Some(now);
                self.last_change = now;
                let message = tf!("복구 사본을 쓰지 못했습니다: {error}", error = e);
                self.error(message.clone());
                Err(message)
            }
        }
    }

    fn clear_journal(&mut self) {
        let _ = fs::remove_file(self.session_dir.join(META));
        let _ = fs::remove_file(self.session_dir.join(SNAPSHOT));
        self.journaled = None;
    }

    fn auto_save(&mut self) {
        let Some(latest) = &self.latest else { return };
        let name = latest.name();
        let dir = match (&latest.auto_save_dir, &latest.path) {
            (Some(dir), _) => dir.clone(),
            (None, Some(path)) => names::auto_save_dir(path),
            (None, None) => self.data_dir.join(names::AUTO_SAVE_DIR),
        };
        let json = latest.project.to_json();
        let unix = unix_now();
        let max = self.prefs.max_versions as usize;
        match names::write_auto_save(&dir, &name, unix, (self.local_offset)(unix), json.as_bytes(), max) {
            Ok(path) => {
                self.auto_saved = Some(latest.version);
                self.send(WorkerEvent::AutoSaved { path, unix });
                if self.prefs.save_current_project
                    && let Some(project) = &latest.path
                {
                    match self.save_project(project, json.as_bytes(), latest.project_writes) {
                        Ok(true) => self.send(WorkerEvent::SavedProject {
                            path: project.clone(),
                            version: latest.version,
                        }),
                        // 사본을 뜬 뒤에 화면 스레드가 저장했다: 그쪽이 더 새 상태다.
                        Ok(false) => {}
                        Err(e) => self.error(tf!(
                            "저장하지 못했습니다: {path}: {error}",
                            path = project.display(),
                            error = e
                        )),
                    }
                }
            }
            Err(e) => self.error(tf!(
                "자동 저장하지 못했습니다: {path}: {error}",
                path = dir.display(),
                error = e
            )),
        }
    }

    /// "자동 저장 시 현재 프로젝트도 저장": 다 쓴 임시 파일을 프로젝트 파일 자리에 넣는다. 사본을 뜬 뒤(`seen`
    /// 이후)에 화면 스레드가 프로젝트 파일을 썼으면 넣지 않고 거짓이다.
    fn save_project(&self, path: &Path, bytes: &[u8], seen: u64) -> io::Result<bool> {
        let temp = project_file::stage(path, bytes)?;
        let writes = lock(&self.project_writes);
        let result = if *writes == seen {
            fs::rename(&temp, path).map(|()| true)
        } else {
            Ok(false)
        };
        drop(writes);
        if !matches!(result, Ok(true)) {
            let _ = fs::remove_file(&temp);
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use katarina_core::{EditCommand, FrameRate};

    use super::*;

    fn wait_for(what: &str, mut done: impl FnMut() -> bool) {
        let started = Instant::now();
        while !done() {
            assert!(
                started.elapsed() < Duration::from_secs(10),
                "timed out waiting for {what}"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// 짧은 시간으로 띄운 세션.
    fn start(data: &Path, prefs: AutoSavePrefs) -> Persistence {
        let mut cfg = AutosaveConfig::new(data);
        cfg.local_offset = |_| 0;
        cfg.journal_debounce = Duration::from_millis(20);
        Persistence::start(&cfg, prefs, || {}).unwrap()
    }

    /// 프로젝트를 고친다(빈 시퀀스를 하나 더한다).
    fn edited(project: &mut Project) {
        project
            .apply(EditCommand::NewSequence {
                name: String::new(),
                width: 1920,
                height: 1080,
                frame_rate: FrameRate::new(25, 1).unwrap(),
                sample_rate: 48_000,
            })
            .unwrap();
    }

    fn journaled(p: &mut Persistence) -> bool {
        p.drain_events()
            .iter()
            .any(|e| matches!(e, WorkerEvent::Journaled { .. }))
    }

    #[test]
    fn the_journal_waits_for_a_pause_but_not_longer_than_the_recovery_interval() {
        let t0 = Instant::now();
        let ms = Duration::from_millis;
        // 한 번 바뀌면 debounce 뒤에 쓴다.
        assert_eq!(journal_due_at(t0, t0, ms(1000), ms(5000)), t0 + ms(1000));
        // 편집이 이어지면 계속 미루지만, 처음 바뀐 뒤 최소 업데이트 간격을 넘기지 않는다.
        assert_eq!(journal_due_at(t0 + ms(3000), t0, ms(1000), ms(5000)), t0 + ms(4000));
        assert_eq!(journal_due_at(t0 + ms(4500), t0, ms(1000), ms(5000)), t0 + ms(5000));
    }

    #[test]
    fn continuous_edits_are_journaled_by_the_recovery_interval_and_a_pause_by_the_debounce() {
        let dir = tempfile::tempdir().unwrap();
        let prefs = AutoSavePrefs {
            enabled: false,
            recovery_interval_seconds: 1,
            ..Default::default()
        };
        let mut cfg = AutosaveConfig::new(dir.path());
        cfg.journal_debounce = Duration::from_secs(30);
        let mut p = Persistence::start(&cfg, prefs, || {}).unwrap();
        let mut project = Project::new();
        // 30초 debounce는 오지 않는다: 편집이 이어지는 동안 1초 간격으로 쓴다.
        let started = Instant::now();
        let mut written = false;
        while !written {
            assert!(
                started.elapsed() < Duration::from_secs(10),
                "never journaled while editing"
            );
            edited(&mut project);
            p.sync(&project, None, true);
            std::thread::sleep(Duration::from_millis(50));
            written = journaled(&mut p);
        }
        assert!(
            started.elapsed() >= Duration::from_millis(900),
            "{:?}",
            started.elapsed()
        );
        assert!(p.session_dir.join(SNAPSHOT).is_file());
        drop(p);

        // 짧은 debounce: 한 번 바뀌고 멈추면 곧 쓰지만, 그보다 먼저 쓰지는 않는다.
        let mut cfg = AutosaveConfig::new(dir.path());
        cfg.journal_debounce = Duration::from_millis(300);
        let prefs = AutoSavePrefs {
            enabled: false,
            recovery_interval_seconds: 600,
            ..Default::default()
        };
        let mut p = Persistence::start(&cfg, prefs, || {}).unwrap();
        edited(&mut project);
        let sent = Instant::now();
        p.sync(&project, None, true);
        wait_for("journal after a pause", || journaled(&mut p));
        assert!(sent.elapsed() >= Duration::from_millis(300), "{:?}", sent.elapsed());
    }

    #[test]
    fn a_live_session_is_never_a_candidate_and_a_dead_one_is_offered_until_discarded() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path();
        let saved = data.join("영화.katarina");
        // 세션 A: 저장한 프로젝트에 저장하지 않은 변경, 그다음 비정상 종료.
        let mut a = start(data, AutoSavePrefs::default());
        let mut project = Project::new();
        edited(&mut project);
        a.sync(&project, Some(&saved), true);
        assert!(a.flush().unwrap());
        // 살아 있는 A의 사본은 다른 세션에 보이지 않는다.
        let b = start(data, AutoSavePrefs::default());
        assert!(b.candidates.is_empty(), "a live session's journal is never offered");
        b.close();
        let a_dir = a.session_dir.clone();
        drop(a); // 잠금이 풀린다(앱이 죽은 것과 같다).

        // 다음 실행.
        let c = start(data, AutoSavePrefs::default());
        assert_eq!(c.candidates.len(), 1);
        let candidate = &c.candidates[0];
        assert_eq!(candidate.dir, a_dir);
        assert_eq!(
            candidate.meta.project_name, "영화",
            "named after the file it was saved as"
        );
        assert_eq!(candidate.meta.project_path.as_deref(), Some(saved.as_path()));
        assert!(!candidate.meta.clean_exit);
        assert_eq!(c.local_time(candidate.meta.saved_unix).len(), 19);
        assert_eq!(load_candidate(candidate).unwrap().to_json(), project.to_json());
        discard_candidate(candidate).unwrap();
        c.close();
        let d = start(data, AutoSavePrefs::default());
        assert!(d.candidates.is_empty(), "discarded for good");
        d.close();
        // 정상 종료한 세션은 폴더를 남기지 않는다.
        let left: Vec<_> = fs::read_dir(recovery_root(data)).unwrap().collect();
        assert!(left.is_empty(), "{left:?}");
    }

    #[test]
    fn saving_clears_the_journal_and_quitting_with_unsaved_changes_keeps_it_as_a_clean_exit() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path();
        let mut a = start(data, AutoSavePrefs::default());
        let mut project = Project::new();
        edited(&mut project);
        a.sync(&project, None, true);
        assert!(a.flush().unwrap());
        assert!(a.session_dir.join(SNAPSHOT).is_file());
        // 저장하면 사본을 지운다.
        project.mark_saved();
        a.sync(&project, None, false);
        assert!(!a.flush().unwrap());
        assert!(!a.session_dir.join(SNAPSHOT).exists());
        // 다시 고치고 저장하지 않은 채 정상 종료: 다음 실행에서 "닫혔습니다"로 묻는다.
        edited(&mut project);
        a.sync(&project, None, true);
        a.close();
        let b = start(data, AutoSavePrefs::default());
        assert_eq!(b.candidates.len(), 1);
        assert!(b.candidates[0].meta.clean_exit);
        assert_eq!(b.candidates[0].meta.project_name, "제목 없음");
        assert_eq!(b.candidates[0].meta.project_path, None);
        b.close();
    }

    #[test]
    fn the_scan_keeps_a_snapshot_without_session_info_and_removes_empty_dead_sessions() {
        let dir = tempfile::tempdir().unwrap();
        let root = recovery_root(dir.path());
        let with_snapshot = root.join("123-1");
        let empty = root.join("124-1");
        fs::create_dir_all(&with_snapshot).unwrap();
        fs::create_dir_all(&empty).unwrap();
        fs::write(with_snapshot.join(SNAPSHOT), Project::new().to_json()).unwrap();
        fs::write(with_snapshot.join(META), b"not json {").unwrap();
        let found = scan_candidates(dir.path(), None);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].id, "123-1");
        assert_eq!(found[0].meta, JournalMeta::default());
        assert!(
            with_snapshot.join(SNAPSHOT).is_file(),
            "the snapshot must survive the scan"
        );
        assert!(!empty.exists(), "a dead session without unsaved changes is removed");
        fs::remove_file(with_snapshot.join(META)).unwrap();
        assert_eq!(scan_candidates(dir.path(), None).len(), 1);
    }

    #[test]
    fn only_session_folders_are_scanned_and_only_our_files_are_removed() {
        let dir = tempfile::tempdir().unwrap();
        let root = recovery_root(dir.path());
        // 세션 폴더의 꼴이 아닌 폴더는 사본이 있어도 묻지 않고, 비어 있어도 지우지 않는다.
        let foreign = root.join("내 폴더");
        let foreign_empty = root.join("12-ab");
        fs::create_dir_all(&foreign).unwrap();
        fs::create_dir_all(&foreign_empty).unwrap();
        fs::write(foreign.join(SNAPSHOT), Project::new().to_json()).unwrap();
        // 사본 없는 끝난 세션: 이 앱의 파일(쓰다 남은 임시 파일 포함)은 지우고 모르는 파일은 남긴다.
        let leftover = root.join("100-7");
        fs::create_dir_all(&leftover).unwrap();
        for name in [LOCK, META, ".snapshot.katarina.저장 중 7-3", "메모.txt"] {
            fs::write(leftover.join(name), b"x").unwrap();
        }
        // 버리는 후보: 같은 규칙.
        let offered = root.join("200-8-1");
        fs::create_dir_all(&offered).unwrap();
        fs::write(offered.join(SNAPSHOT), Project::new().to_json()).unwrap();
        fs::write(offered.join(META), b"{}").unwrap();
        fs::write(offered.join("snapshot.katarina.bak"), b"keep").unwrap();

        let found = scan_candidates(dir.path(), None);
        assert_eq!(found.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), ["200-8-1"]);
        assert!(foreign.join(SNAPSHOT).exists() && foreign_empty.exists());
        let left: Vec<_> = fs::read_dir(&leftover)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(left, ["메모.txt"]);
        discard_candidate(&found[0]).unwrap();
        let left: Vec<_> = fs::read_dir(&offered)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(left, ["snapshot.katarina.bak"]);
        assert!(scan_candidates(dir.path(), None).is_empty());
        // 모르는 파일이 없으면 폴더째 사라진다.
        fs::remove_file(leftover.join("메모.txt")).unwrap();
        scan_candidates(dir.path(), None);
        assert!(!leftover.exists());
    }

    #[test]
    fn a_snapshot_that_cannot_be_removed_keeps_the_candidate() {
        let dir = tempfile::tempdir().unwrap();
        let session = recovery_root(dir.path()).join("300-9");
        // 파일이 있어야 할 자리의 폴더는 파일로 지울 수 없다(Windows와 Unix 모두).
        fs::create_dir_all(session.join(SNAPSHOT).join("안")).unwrap();
        let candidate = RecoveryCandidate {
            id: "300-9".into(),
            dir: session.clone(),
            meta: JournalMeta::default(),
        };
        assert!(discard_candidate(&candidate).is_err());
        assert!(session.join(SNAPSHOT).exists());
    }

    #[test]
    fn a_save_from_the_screen_after_the_snapshot_wins_over_auto_save_saving_the_project() {
        let dir = tempfile::tempdir().unwrap();
        let project_path = dir.path().join("겹침.katarina");
        let mut cfg = AutosaveConfig::new(dir.path().join("앱"));
        cfg.local_offset = |_| 0;
        cfg.minute = Duration::from_millis(100);
        let prefs = AutoSavePrefs {
            enabled: false,
            interval_minutes: 1,
            save_current_project: true,
            recovery_journal: false,
            ..Default::default()
        };
        let mut p = Persistence::start(&cfg, prefs.clone(), || {}).unwrap();
        let mut project = Project::new();
        edited(&mut project);
        let older = project.to_json();
        p.sync(&project, Some(&project_path), true);
        // 작업 스레드가 사본을 받은 뒤 화면 스레드가 더 새 상태를 저장한다.
        edited(&mut project);
        p.write_project(&project_path, &project).unwrap();
        let newer = project.to_json();
        assert_ne!(older, newer);
        // 그다음 자동 저장(간격이 이미 지났으니 켜자마자 쓴다).
        std::thread::sleep(Duration::from_millis(150));
        p.set_prefs(AutoSavePrefs { enabled: true, ..prefs });
        let mut events = Vec::new();
        wait_for("auto-save", || {
            events.extend(p.drain_events());
            events.iter().any(|e| matches!(e, WorkerEvent::AutoSaved { .. }))
        });
        let Some(WorkerEvent::AutoSaved { path, .. }) =
            events.iter().find(|e| matches!(e, WorkerEvent::AutoSaved { .. }))
        else {
            unreachable!()
        };
        assert_eq!(fs::read_to_string(path).unwrap(), older, "the copy is still written");
        assert_eq!(
            fs::read_to_string(&project_path).unwrap(),
            newer,
            "the newer save is kept"
        );
        assert!(!events.iter().any(|e| matches!(e, WorkerEvent::SavedProject { .. })));
        p.close();
        let names: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names.len(), 3, "no temporary file is left: {names:?}");
    }

    #[test]
    fn auto_save_rotates_and_can_save_the_project() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("앱");
        let project_path = dir.path().join("ring.katarina");
        let mut cfg = AutosaveConfig::new(&data);
        cfg.local_offset = |_| 0;
        cfg.minute = Duration::from_millis(200);
        let prefs = AutoSavePrefs {
            interval_minutes: 1,
            max_versions: 2,
            recovery_journal: false,
            ..Default::default()
        };
        let mut p = Persistence::start(&cfg, prefs.clone(), || {}).unwrap();
        let mut project = Project::new();
        project_file::write(&project_path, &project).unwrap();
        let auto_dir = dir.path().join("Auto-Save");
        let mut written = Vec::new();
        for _ in 0..3 {
            edited(&mut project);
            p.sync(&project, Some(&project_path), true);
            wait_for("auto-save", || {
                p.drain_events().into_iter().any(|e| match e {
                    WorkerEvent::AutoSaved { path, .. } => {
                        written.push(path);
                        true
                    }
                    _ => false,
                })
            });
            // 이름은 초 단위다.
            std::thread::sleep(Duration::from_millis(1100));
        }
        let names: Vec<String> = written
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert!(
            written.iter().all(|p| p.parent() == Some(auto_dir.as_path())),
            "{written:?}"
        );
        assert!(
            names.iter().all(|n| n.starts_with("ring-") && n.ends_with(".katarina")),
            "{names:?}"
        );
        assert_eq!(names::list_auto_saves(&auto_dir, "ring"), written[1..], "oldest pruned");
        assert_eq!(fs::read_to_string(&written[2]).unwrap(), project.to_json());
        // 바뀐 것이 없으면 쓰지 않는다.
        std::thread::sleep(Duration::from_millis(500));
        assert!(
            !p.drain_events()
                .iter()
                .any(|e| matches!(e, WorkerEvent::AutoSaved { .. }))
        );
        assert_ne!(
            fs::read_to_string(&project_path).unwrap(),
            project.to_json(),
            "auto-save does not save the project itself by default"
        );
        // "자동 저장 시 현재 프로젝트도 저장".
        p.set_prefs(AutoSavePrefs {
            save_current_project: true,
            ..prefs
        });
        edited(&mut project);
        p.sync(&project, Some(&project_path), true);
        let mut saved = None;
        wait_for("project saved", || {
            saved = p.drain_events().into_iter().find_map(|e| match e {
                WorkerEvent::SavedProject { path, version } => Some((path, version)),
                _ => None,
            });
            saved.is_some()
        });
        let (path, version) = saved.unwrap();
        assert_eq!(path, project_path);
        assert!(p.is_current(version, &project));
        assert_eq!(fs::read_to_string(&project_path).unwrap(), project.to_json());
        // 다른 프로젝트로 바꾸면 같은 상태 번호라도 지금 것이 아니다.
        p.resync();
        assert!(!p.is_current(version, &project));
        p.close();
        let names: Vec<_> = fs::read_dir(&auto_dir)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names.len(), 2, "only matching files, no temporary files: {names:?}");
    }

    #[test]
    fn an_untitled_project_is_auto_saved_into_the_data_folder() {
        let dir = tempfile::tempdir().unwrap();
        let mut cfg = AutosaveConfig::new(dir.path());
        cfg.minute = Duration::from_millis(100);
        let prefs = AutoSavePrefs {
            interval_minutes: 1,
            ..Default::default()
        };
        let mut p = Persistence::start(&cfg, prefs, || {}).unwrap();
        let mut project = Project::new();
        edited(&mut project);
        p.sync(&project, None, true);
        let mut path = None;
        wait_for("auto-save", || {
            path = p.drain_events().into_iter().find_map(|e| match e {
                WorkerEvent::AutoSaved { path, .. } => Some(path),
                _ => None,
            });
            path.is_some()
        });
        let path = path.unwrap();
        assert_eq!(path.parent(), Some(dir.path().join("Auto-Save").as_path()));
        assert!(path.file_name().unwrap().to_string_lossy().starts_with("제목 없음-"));
        p.close();
    }

    #[test]
    fn a_failed_journal_write_is_reported_and_flush_says_so() {
        let dir = tempfile::tempdir().unwrap();
        let mut p = start(dir.path(), AutoSavePrefs::default());
        // 파일이 있어야 할 자리에 폴더가 있으면 쓰기가 실패한다(Windows와 Unix 모두).
        fs::create_dir(p.session_dir.join(SNAPSHOT)).unwrap();
        let mut project = Project::new();
        edited(&mut project);
        p.sync(&project, None, true);
        assert!(p.flush().unwrap_err().contains("복구 사본을 쓰지 못했습니다"));
        wait_for("error event", || {
            p.drain_events()
                .iter()
                .any(|e| matches!(e, WorkerEvent::Error(m) if m.contains("복구 사본")))
        });
        fs::remove_dir(p.session_dir.join(SNAPSHOT)).unwrap();
        assert!(p.flush().unwrap());
        // 복구 사본 유지를 끄면 사본을 지우고, flush는 오류다.
        p.set_prefs(AutoSavePrefs {
            recovery_journal: false,
            ..Default::default()
        });
        assert!(p.flush().is_err());
        assert!(!p.session_dir.join(SNAPSHOT).exists());
        p.close();
    }
}
