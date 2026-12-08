//! 클립 ▸ 오디오 옵션 ▸ 오디오 추출(FilmCraft `crates/engine/src/clip_ops/audio_options.rs`의 `extract_audio`).
//!
//! 고른 원본마다 소리(모든 채널)를 16비트 WAV로 쓰고 프로젝트 패널에 더한다(한 번의 편집, 오디오 추출). 고른
//! 원본은 프로젝트 패널에 포커스가 있으면 거기서 고른 항목, 아니면 타임라인에서 고른 클립들의 원본(없으면
//! 프로젝트 패널에서 고른 항목)이다. 소리가 없는 원본과 중첩 시퀀스·그래픽은 뺀다. 파일 이름은
//! "<원본 이름> 오디오 추출.wav"(있으면 " 2", " 3"…)이고, 프로젝트 파일 옆(저장하지 않았으면 원본 옆)에 쓴다.
//! 쓰기와 검사는 작업 스레드에서 하고, 끝나면 새 항목을 고른다. 상태 표시줄에서 취소할 수 있고, 실패하거나
//! 취소하면 이번에 쓴 파일을 모두 지운다.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::thread::{self, JoinHandle};

use katarina_core::{AssetId, EditCommand, MediaInfo, MediaKind};

use super::{KatarinaApp, MessageKind};
use crate::dock::Panel;

/// 진행 중인 오디오 추출.
pub(super) struct Extraction {
    result: Receiver<Result<Vec<MediaInfo>, String>>,
    cancel: Arc<AtomicBool>,
    thread: JoinHandle<()>,
}

/// `dir`에 아직 없는 "<stem> 오디오 추출[ N].wav".
fn free_path(dir: &Path, stem: &str) -> PathBuf {
    (1..)
        .map(|n| match n {
            1 => dir.join(format!("{stem} 오디오 추출.wav")),
            n => dir.join(format!("{stem} 오디오 추출 {n}.wav")),
        })
        .find(|p| !p.exists())
        .expect("some name is free")
}

impl KatarinaApp {
    /// 소리를 추출할 원본들(순서대로, 겹치지 않게).
    /// 편집 ▸ 원본 편집이 열 파일들: 프로젝트 패널에 포커스가 있으면 고른 항목, 아니면 타임라인에서 고른 클립의
    /// 원본(없으면 고른 항목). 시퀀스와 그래픽처럼 파일이 없는 것, 디스크에 없거나 가져올 수 없는 형식의 파일은
    /// 뺀다([`super::openable`]). 같은 파일은 한 번만.
    pub(super) fn original_files(&self) -> Vec<std::path::PathBuf> {
        let chosen = || self.chosen_item().into_iter().collect::<Vec<_>>();
        let ids: Vec<AssetId> = if self.focused_panel() == Some(Panel::Project) {
            chosen()
        } else {
            let from_timeline: Vec<AssetId> = self
                .project
                .sequence()
                .map(|s| {
                    self.project
                        .selection()
                        .iter()
                        .filter_map(|id| s.clip(*id).map(|(_, c)| c.asset))
                        .collect()
                })
                .unwrap_or_default();
            if from_timeline.is_empty() {
                chosen()
            } else {
                from_timeline
            }
        };
        let mut paths: Vec<std::path::PathBuf> = Vec::new();
        for id in ids {
            if let Some(asset) = self.project.assets().iter().find(|a| a.id == id)
                && !matches!(asset.info.kind, MediaKind::Sequence | MediaKind::Graphic)
                && !paths.contains(&asset.info.path)
                && super::openable(&asset.info.path)
            {
                paths.push(asset.info.path.clone());
            }
        }
        paths
    }

    pub(super) fn extract_targets(&self) -> Vec<AssetId> {
        let chosen = || self.chosen_item().into_iter().collect::<Vec<_>>();
        let mut ids: Vec<AssetId> = if self.focused_panel() == Some(Panel::Project) {
            chosen()
        } else {
            let from_timeline: Vec<AssetId> = self
                .project
                .sequence()
                .map(|s| {
                    self.project
                        .selection()
                        .iter()
                        .filter_map(|id| s.clip(*id).map(|(_, c)| c.asset))
                        .collect()
                })
                .unwrap_or_default();
            if from_timeline.is_empty() {
                chosen()
            } else {
                from_timeline
            }
        };
        let mut seen = Vec::new();
        ids.retain(|id| {
            let usable = self.project.assets().iter().any(|a| {
                a.id == *id
                    && a.info.audio.is_some()
                    && !matches!(a.info.kind, MediaKind::Sequence | MediaKind::Graphic)
            });
            let fresh = !seen.contains(id);
            seen.push(*id);
            usable && fresh
        });
        ids
    }

    /// 고른 원본들의 소리를 작업 스레드에서 추출한다.
    pub(super) fn extract_audio(&mut self) {
        let Ok(tools) = self.tools.clone() else { return };
        let jobs: Vec<(PathBuf, u32, PathBuf, String)> = self
            .extract_targets()
            .into_iter()
            .filter_map(|id| {
                let asset = self.project.assets().iter().find(|a| a.id == id)?;
                let source = asset.info.path.clone();
                let dir = self
                    .project_path
                    .as_deref()
                    .and_then(Path::parent)
                    .or(source.parent())?
                    .to_path_buf();
                let stem = source.file_stem()?.to_string_lossy().into_owned();
                Some((source, asset.info.audio.as_ref()?.index, dir, stem))
            })
            .collect();
        if jobs.is_empty() || self.extracting.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let ctx = self.ctx.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = cancel.clone();
        let thread = thread::spawn(move || {
            let mut made: Vec<PathBuf> = Vec::new();
            let mut infos = Vec::new();
            let result = jobs.into_iter().try_for_each(|(source, stream, dir, stem)| {
                let out = free_path(&dir, &stem);
                tools.extract_audio(&source, stream, &out, &worker_cancel)?;
                made.push(out.clone());
                let info = katarina_media::probe(&tools, &out).map_err(|e| crate::text::probe_error(&e))?;
                infos.push(info);
                Ok::<(), String>(())
            });
            if result.is_err() {
                // 프로젝트에 더하지 못할 파일은 남기지 않는다(모두 이번에 새로 만든 파일이다).
                for path in &made {
                    let _ = std::fs::remove_file(path);
                }
            }
            let _ = tx.send(result.map(|()| infos));
            ctx.request_repaint();
        });
        self.extracting = Some(Extraction {
            result: rx,
            cancel,
            thread,
        });
    }

    /// 진행 중인 오디오 추출을 멈춘다(결과는 [`Self::pump_extraction`]이 받는다).
    pub(super) fn cancel_extraction(&mut self) {
        if let Some(extraction) = &self.extracting {
            extraction.cancel.store(true, Ordering::Release);
        }
    }

    /// 창을 닫을 때: 추출을 멈추고 FFmpeg가 끝나고 쓰던 파일이 지워질 때까지 기다린다.
    pub(super) fn stop_extraction(&mut self) {
        if let Some(extraction) = self.extracting.take() {
            extraction.cancel.store(true, Ordering::Release);
            let _ = extraction.thread.join();
        }
    }

    /// 끝난 추출을 프로젝트에 더한다.
    pub(super) fn pump_extraction(&mut self) {
        let Some(result) = self.extracting.as_ref().and_then(|e| e.result.try_recv().ok()) else {
            return;
        };
        let cancelled = self.extracting.take().is_some_and(|e| e.cancel.load(Ordering::Acquire));
        match result {
            Ok(infos) => {
                let names: Vec<String> = infos
                    .iter()
                    .filter_map(|i| i.path.file_name().map(|n| n.to_string_lossy().into_owned()))
                    .collect();
                let steps = self.project.history().len();
                self.edit(EditCommand::ExtractAudio(infos));
                if self.project.history().len() != steps {
                    self.chosen_asset = self.project.assets().last().map(|a| a.id);
                    self.say(
                        MessageKind::Success,
                        format!("오디오를 추출했습니다: {}", names.join(", ")),
                    );
                }
            }
            Err(_) if cancelled => self.say(MessageKind::Info, "오디오 추출을 취소했습니다."),
            Err(error) => {
                log::warn!("could not extract the audio: {error}");
                self.say(MessageKind::Error, "오디오를 추출하지 못했습니다.");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracted_files_never_overwrite() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(free_path(dir.path(), "a"), dir.path().join("a 오디오 추출.wav"));
        std::fs::write(dir.path().join("a 오디오 추출.wav"), b"").unwrap();
        assert_eq!(free_path(dir.path(), "a"), dir.path().join("a 오디오 추출 2.wav"));
    }
}
