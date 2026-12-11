//! 수집(프로젝트 설정 ▸ 수집 설정, FilmCraft `crates/engine/src/proxies.rs`의 `ingest`·`copy_for_ingest`,
//! MIT/Apache-2.0): 켜져 있으면 가져온 미디어에 그 동작을 한다.
//!
//! - 복사: 작업 스레드가 파일을 대상(없으면 원본 옆 `Ingested Media`)에 새 파일로 복사하고(같은 이름이 있으면
//!   번호를 붙인다) 원본과 같은 파일인지 확인한 뒤, 항목이 복사본을 쓰게 한다(미디어 연결, 한 번의 편집).
//! - 트랜스코딩: 사전 설정의 형식(원래 크기)으로 변환하고 다 쓰면 항목이 변환본을 쓰게 한다.
//! - 프록시 만들기: 프록시를 만들어 붙인다. 복사 후 프록시 만들기는 복사본의 프록시를 만든다.
//!
//! 대상 위치는 프로젝트 파일에 적힌 대로 쓰지 않는다: 이 컴퓨터에서 고른 폴더이거나 프로젝트 폴더 안이어야
//! 한다(아니면 수집하지 않고 알린다).
//!
//! ```text
//!  가져오기 ──▶ 원본.mp4 ──(복사·확인)──▶ Ingested Media/원본.mp4 ──미디어 연결──▶ 항목
//!                                                      └─(복사 후 프록시)──▶ Proxies/원본_Proxy.mov
//! ```

use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::thread::{self, JoinHandle};

use katarina_core::{AssetId, EditCommand, IngestAction, MediaAsset, MediaInfo, relink};
use katarina_i18n::{t, tf};

use super::{KatarinaApp, MessageKind};

/// 복사 작업이 보내는 것.
enum Event {
    /// 파일 하나를 다 복사하고 확인했다: (항목, 복사본).
    Copied(AssetId, PathBuf),
    /// 파일 하나를 복사하지 못했다: (항목 이름, 까닭).
    Failed(String, String),
    /// 끝났다(다 했거나 취소했다).
    Finished,
}

/// 진행 중인 복사.
pub(super) struct Copying {
    events: Receiver<Event>,
    cancel: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    total: usize,
    copied: Vec<(AssetId, PathBuf)>,
    failed: Vec<String>,
    /// 다 복사하면 복사본의 프록시를 만든다(복사 후 프록시 만들기): (사전 설정 이름표, 대상).
    then_proxies: Option<(String, Option<PathBuf>)>,
}

impl Drop for Copying {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// 수집할 수 있는 항목: 파일 하나에서 온 동영상·소리·사진(이미지 시퀀스와 합성 항목은 빼고), 오프라인이 아니다.
fn ingestible(asset: &MediaAsset) -> bool {
    asset.has_file() && !asset.offline && asset.info.image_sequence.is_none() && asset.subclip.is_none()
}

/// `dir`에 `source`와 같은 이름의 새 파일을 만든다(있으면 "이름 2.확장자"…). 있는 파일은 건드리지 않는다.
fn create_unique(dir: &Path, source: &Path) -> std::io::Result<(PathBuf, File)> {
    let name = source.file_name().unwrap_or_default();
    let stem = source.file_stem().unwrap_or(name).to_string_lossy().into_owned();
    let ext = source.extension().map(|e| e.to_string_lossy().into_owned());
    let mut n = 1u32;
    loop {
        let candidate = match (n, &ext) {
            (1, _) => dir.join(name),
            (n, Some(ext)) => dir.join(format!("{stem} {n}.{ext}")),
            (n, None) => dir.join(format!("{stem} {n}")),
        };
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(file) => return Ok((candidate, file)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && n < 10_000 => n += 1,
            Err(e) => return Err(e),
        }
    }
}

/// 파일 하나를 복사하고 원본과 같은지 확인한다. 실패하거나 취소하면 이 작업이 만든 파일을 지운다.
fn copy_one(source: &Path, dir: &Path, cancel: &AtomicBool) -> Result<PathBuf, String> {
    let mut input = File::open(source).map_err(|e| format!("{}: {e}", source.display()))?;
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let (out, mut output) = create_unique(dir, source).map_err(|e| format!("{}: {e}", dir.display()))?;
    let copied = (|| -> Result<(), String> {
        let mut buf = vec![0u8; 1 << 20];
        loop {
            if cancel.load(Ordering::Acquire) {
                return Err(String::new());
            }
            let n = input.read(&mut buf).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            output.write_all(&buf[..n]).map_err(|e| e.to_string())?;
        }
        output.flush().map_err(|e| e.to_string())?;
        drop(output);
        let same = relink::identity_of(source)
            .and_then(|a| relink::identity_of(&out).map(|b| a == b))
            .map_err(|e| e.to_string())?;
        if !same {
            return Err(t!("복사본이 원본과 다릅니다.").to_string());
        }
        Ok(())
    })();
    match copied {
        Ok(()) => Ok(out),
        Err(error) => {
            let _ = std::fs::remove_file(&out);
            Err(error)
        }
    }
}

impl KatarinaApp {
    /// 가져온 항목들을 수집 설정대로 수집한다(꺼져 있으면 아무것도 하지 않는다).
    pub(super) fn ingest(&mut self, items: &[AssetId]) {
        let ing = self.project.settings().ingest.clone();
        if !ing.enabled || items.is_empty() {
            return;
        }
        let destination = match ing.destination.as_deref() {
            Some(dir) => match self.trusted_folder(Some(dir)) {
                Some(dir) => Some(dir),
                None => {
                    self.say(
                        MessageKind::Info,
                        t!("수집: 이 컴퓨터에서 고르지 않은 대상 위치라 수집하지 않았습니다. 프로젝트 설정 ▸ 수집 설정에서 대상 위치를 다시 고르세요."),
                    );
                    return;
                }
            },
            None => None,
        };
        let items: Vec<AssetId> = items
            .iter()
            .copied()
            .filter(|id| self.project.asset(*id).is_some_and(ingestible))
            .collect();
        if items.is_empty() {
            return;
        }
        match ing.action {
            IngestAction::Copy => self.start_ingest_copy(&items, destination, None),
            IngestAction::CopyAndCreateProxies => {
                let then = Some((ing.preset.clone(), destination.clone()));
                self.start_ingest_copy(&items, destination, then);
            }
            IngestAction::CreateProxies => self.ingest_media(&items, &ing.preset, false, destination),
            IngestAction::Transcode => self.ingest_media(&items, &ing.preset, true, destination),
        }
    }

    /// 복사를 작업 스레드에서 시작한다. 이미 복사하는 중이면 그것이 끝난 뒤 다시 가져와야 한다(알린다).
    fn start_ingest_copy(
        &mut self,
        items: &[AssetId],
        destination: Option<PathBuf>,
        then: Option<(String, Option<PathBuf>)>,
    ) {
        if self.ingest_copy.is_some() {
            self.say(MessageKind::Info, t!("수집: 앞의 복사가 끝난 뒤 다시 가져오세요."));
            return;
        }
        let mut work: Vec<(AssetId, String, PathBuf, PathBuf)> = Vec::new();
        for id in items {
            let Some(asset) = self.project.asset(*id) else { continue };
            let source = asset.info.path.clone();
            let dir = destination
                .clone()
                .unwrap_or_else(|| source.parent().unwrap_or(Path::new(".")).join("Ingested Media"));
            // 이미 대상에 있는 파일은 복사하지 않는다.
            if source.file_name().is_some_and(|name| source == dir.join(name)) {
                continue;
            }
            if work.iter().any(|w| w.2 == source) {
                continue;
            }
            work.push((*id, asset.name(), source, dir));
        }
        if work.is_empty() {
            return;
        }
        let (tx, events) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let (stop, ctx, total) = (cancel.clone(), self.ctx.clone(), work.len());
        let thread = thread::spawn(move || {
            for (id, name, source, dir) in work {
                if stop.load(Ordering::Acquire) {
                    break;
                }
                let event = match copy_one(&source, &dir, &stop) {
                    Ok(out) => Event::Copied(id, out),
                    Err(error) if error.is_empty() => break,
                    Err(error) => Event::Failed(name, error),
                };
                let _ = tx.send(event);
                ctx.request_repaint();
            }
            let _ = tx.send(Event::Finished);
            ctx.request_repaint();
        });
        self.ingest_copy = Some(Copying {
            events,
            cancel,
            thread: Some(thread),
            total,
            copied: Vec::new(),
            failed: Vec::new(),
            then_proxies: then,
        });
    }

    /// 상태 표시줄의 말.
    pub(super) fn ingest_status(&self) -> Option<String> {
        let copying = self.ingest_copy.as_ref()?;
        let at = (copying.copied.len() + copying.failed.len() + 1).min(copying.total);
        Some(tf!("수집: 파일 복사 중… ({at}/{total})", at, total = copying.total))
    }

    /// 상태 표시줄의 취소: 지금 복사하는 파일을 멈추고 지운다(다 복사한 것은 쓴다).
    pub(super) fn cancel_ingest(&mut self) {
        if let Some(copying) = &self.ingest_copy {
            copying.cancel.store(true, Ordering::Release);
        }
    }

    /// 프로젝트를 바꾸거나 닫을 때: 복사를 멈춘다(다 복사한 파일은 남는다).
    pub(super) fn stop_ingest(&mut self) {
        self.ingest_copy = None;
    }

    /// 복사 작업이 알려 온 것을 받는다. 끝나면 항목이 복사본을 쓰게 하고(한 번의 편집), 필요하면 프록시를 만든다.
    pub(super) fn pump_ingest(&mut self) {
        let Some(copying) = self.ingest_copy.as_mut() else {
            return;
        };
        let mut finished = false;
        while let Ok(event) = copying.events.try_recv() {
            match event {
                Event::Copied(id, out) => copying.copied.push((id, out)),
                Event::Failed(name, error) => copying.failed.push(format!("{name}: {error}")),
                Event::Finished => finished = true,
            }
        }
        if !finished {
            return;
        }
        let mut copying = self.ingest_copy.take().expect("checked above");
        let cancelled = copying.cancel.load(Ordering::Acquire);
        let copied = std::mem::take(&mut copying.copied);
        let links: Vec<(AssetId, MediaInfo)> = copied
            .iter()
            .filter_map(|(id, out)| {
                let asset = self.project.asset(*id)?;
                let mut info = asset.info.clone();
                info.path = out.clone();
                Some((*id, info))
            })
            .collect();
        let linked = links.len();
        if linked > 0 {
            self.applied(EditCommand::LinkMedia { links }, false);
        }
        if let Some((preset, destination)) = copying.then_proxies.take() {
            let items: Vec<AssetId> = copied.iter().map(|(id, _)| *id).collect();
            if !items.is_empty() {
                self.ingest_media(&items, &preset, false, destination);
            }
        }
        if !copying.failed.is_empty() {
            self.say(
                MessageKind::Error,
                tf!(
                    "수집: 복사하지 못한 파일이 있습니다. {errors}",
                    errors = copying.failed.join(" ")
                ),
            );
        } else if cancelled {
            self.say(
                MessageKind::Info,
                tf!(
                    "수집: 복사를 취소했습니다. 다 복사한 {linked}개는 복사본을 씁니다.",
                    linked
                ),
            );
        } else if linked > 0 {
            self.say(
                MessageKind::Success,
                tf!("수집: 파일 {linked}개를 복사해 연결했습니다.", linked),
            );
        }
    }

    /// 수집 ▸ 트랜스코딩이 끝났을 때: 변환본을 검사해 항목이 그것을 쓰게 한다(한 번의 편집).
    pub(super) fn link_transcodes(&mut self, done: Vec<(AssetId, PathBuf)>) {
        let Ok(tools) = self.tools.clone() else {
            return;
        };
        let mut links = Vec::new();
        let mut failed = Vec::new();
        for (id, out) in done {
            match katarina_media::probe(&tools, &out) {
                Ok(info) => links.push((id, info)),
                Err(e) => failed.push(format!("{}: {}", out.display(), crate::text::probe_error(&e))),
            }
        }
        let linked = links.len();
        if linked > 0 {
            self.applied(EditCommand::LinkMedia { links }, false);
        }
        if failed.is_empty() {
            self.say(
                MessageKind::Success,
                tf!("수집: 파일 {linked}개를 트랜스코딩해 연결했습니다.", linked),
            );
        } else {
            self.say(
                MessageKind::Error,
                tf!(
                    "수집: 트랜스코딩한 파일을 쓰지 못했습니다. {errors}",
                    errors = failed.join(" ")
                ),
            );
        }
    }
}

impl KatarinaApp {
    /// 수집 ▸ 복사 중인지(테스트가 쓴다).
    pub fn is_ingesting(&self) -> bool {
        self.ingest_copy.is_some()
    }
}
