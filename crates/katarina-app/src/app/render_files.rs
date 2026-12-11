//! 시퀀스 ▸ 시작~끝 효과 렌더(Enter)·시작~끝 렌더·선택 영역 렌더·렌더 파일 삭제·시작~끝 렌더 파일 삭제와 타임라인의
//! 렌더 막대(FilmCraft `crates/engine/src/previews.rs`, `crates/ui-egui/src/panels/timeline/ruler.rs`).
//!
//! 구간과 해시는 [`katarina_core::previews`]가 정한다. 렌더 파일은 시퀀스 크기·프레임 레이트의 ProRes 422(소리
//! 없음)이고, 프로젝트 폴더의 `Katarina Previews/<프로젝트 이름>/`에 둔다. 저장하지 않은 프로젝트는 미디어 캐시(설정 ▸
//! 미디어 캐시의 `Previews/`, 미디어 캐시가 없으면 임시 폴더)에 두고, 처음 저장할 때 프로젝트 폴더로 옮긴다. 렌더는
//! 작업 스레드에서 파일 하나씩(내보내기와 같은 길) 하고, 상태 표시줄에서 취소할 수 있다. 다 쓴 파일은 바로 재생에
//! 쓰인다(프로그램 모니터만, 내보내기는 언제나 다시 그린다). 다 렌더하면 시작 표시부터 재생한다(설정 ▸ 타임라인 ▸
//! 미리 보기 렌더 후 재생).
//!
//! ```text
//!  시작~끝 효과 렌더   빨강 구간만          ┐
//!  시작~끝 렌더        클립이 있는 구간 모두  ├ 시작~끝(표시가 없으면 시퀀스 전체) 안쪽, 렌더 파일이 없는 프레임만
//!  선택 영역 렌더      고른 클립이 걸친 구간  ┘ (선택 영역은 그 구간 전체)
//! ```

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use katarina_core::previews::{self, Need, Part, Span};
use katarina_core::{RenderPlan, SeqFrame};
use katarina_export::{ExportJob, ExportSettings, ExportStatus, Format, ProResProfile};
use katarina_i18n::{t, tf};

use super::{KatarinaApp, MessageKind};
use crate::timeline::{BarSpan, BarState};

/// 렌더 파일을 두는 폴더 이름.
const FOLDER: &str = "Katarina Previews";

/// 어디를 렌더하는지.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RenderMode {
    /// 시작~끝 효과 렌더: 빨강 구간만.
    EffectsInToOut,
    /// 시작~끝 렌더: 클립이 있는 구간 모두.
    InToOut,
    /// 선택 영역 렌더: 고른 클립이 걸친 구간.
    Selection,
}

pub(super) struct RenderFiles {
    /// 렌더 파일 폴더(렌더할 때 만든다).
    dir: PathBuf,
    /// 저장하지 않은 프로젝트의 폴더를 두는 곳(미디어 캐시의 `Previews`, 미디어 캐시가 없으면 임시 폴더).
    temp_root: PathBuf,
    /// 저장하지 않은 프로젝트의 임시 폴더다.
    temp: bool,
    /// 폴더의 렌더 파일(해시별).
    parts: HashMap<String, Vec<Part>>,
    /// 보는 시퀀스의 구간들(마지막으로 계획을 만든 때).
    spans: Vec<Span>,
    pub(super) bar: Vec<BarSpan>,
    job: Option<Job>,
}

impl Default for RenderFiles {
    fn default() -> Self {
        let temp_root = std::env::temp_dir().join(FOLDER);
        Self {
            dir: temp_dir(&temp_root),
            temp_root,
            temp: true,
            parts: HashMap::new(),
            spans: Vec::new(),
            bar: Vec::new(),
            job: None,
        }
    }
}

/// 렌더할 파일 하나: 구간의 `off`부터 `len`프레임.
struct Todo {
    span: Span,
    off: i64,
    len: i64,
}

/// 차례로 렌더하는 작업.
struct Job {
    plan: RenderPlan,
    /// 쓰는 폴더(렌더하는 동안 프로젝트를 처음 저장하면 다 쓴 파일을 새 폴더로 옮긴다).
    dir: PathBuf,
    waiting: VecDeque<Todo>,
    current: Option<(String, ExportJob)>,
    done: usize,
    total: usize,
    failed: Option<String>,
    cancelled: bool,
}

/// 저장하지 않은 프로젝트의 폴더(이 앱 실행마다 새로).
fn temp_dir(root: &Path) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    root.join(format!("untitled-{}-{nanos:x}", std::process::id()))
}

/// `/경로/영화.katarina` → `/경로/Katarina Previews/영화/`.
fn dir_for(project: &Path) -> PathBuf {
    let stem = project
        .file_stem()
        .map_or_else(|| "제목 없음".into(), |s| s.to_string_lossy().into_owned());
    project.parent().unwrap_or(Path::new(".")).join(FOLDER).join(stem)
}

/// 파일을 옮긴다(다른 디스크면 복사하고 지운다). 정지 화면을 읽는 FFmpeg가 막 렌더한 파일을 잠깐 쥐고 있을 수 있다.
fn move_file(from: &Path, to: &Path) {
    if super::in_use::retry(|| std::fs::rename(from, to)).is_err() && std::fs::copy(from, to).is_ok() {
        let _ = super::in_use::retry(|| std::fs::remove_file(from));
    }
}

impl RenderFiles {
    /// 폴더의 렌더 파일을 다시 읽는다.
    fn scan(&mut self) {
        self.parts.clear();
        let Ok(entries) = std::fs::read_dir(&self.dir) else {
            return;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if let Some((hash, off, len)) = previews::parse_name(&name) {
                self.parts.entry(hash.to_string()).or_default().push(Part {
                    off,
                    len,
                    path: entry.path(),
                });
            }
        }
    }

    fn parts(&self, hash: &str) -> Vec<Part> {
        self.parts.get(hash).cloned().unwrap_or_default()
    }

    fn count(&self) -> usize {
        self.parts.values().map(Vec::len).sum()
    }

    /// 구간의 렌더된 프레임(구간 시작부터, 정렬하고 합친 것).
    fn coverage(&self, span: &Span) -> Vec<(i64, i64)> {
        previews::coverage(&self.parts(&span.hash), span.frames)
    }

    /// 구간들로 막대를 다시 만든다: 렌더된 프레임은 초록, 나머지는 구간의 색.
    fn rebuild_bar(&mut self) {
        let mut bar = Vec::new();
        for span in &self.spans {
            let covered = self.coverage(span);
            let at = |f: i64| SeqFrame(span.start.0 + f);
            let need = match span.need {
                Need::None => None,
                Need::Realtime => Some(BarState::Yellow),
                Need::Render => Some(BarState::Red),
            };
            let mut pieces: Vec<(i64, i64, BarState)> = covered.iter().map(|&(a, b)| (a, b, BarState::Green)).collect();
            if let Some(state) = need {
                pieces.extend(
                    previews::gaps(&covered, 0, span.frames)
                        .into_iter()
                        .map(|(a, b)| (a, b, state)),
                );
            }
            pieces.sort_unstable_by_key(|p| p.0);
            bar.extend(pieces.into_iter().map(|(a, b, state)| BarSpan {
                start: at(a),
                end: at(b),
                state,
            }));
        }
        self.bar = bar;
    }
}

impl KatarinaApp {
    /// 렌더 막대(테스트가 쓴다).
    pub fn render_bar(&self) -> &[BarSpan] {
        &self.render_files.bar
    }

    /// 렌더 파일 폴더(테스트가 쓴다).
    pub fn render_files_dir(&self) -> &Path {
        &self.render_files.dir
    }

    /// 렌더하는 중인지(테스트가 쓴다).
    pub fn is_rendering(&self) -> bool {
        self.render_files.job.is_some()
    }

    /// 프로그램 모니터가 재생할 계획: 렌더 막대를 새로 하고, 렌더된 프레임은 렌더 파일에서 읽는다.
    pub(super) fn program_plan(&mut self) -> Option<Arc<RenderPlan>> {
        let plan = self.project.render_plan().ok();
        self.render_files.spans = plan.as_ref().map(RenderPlan::preview_spans).unwrap_or_default();
        self.render_files.rebuild_bar();
        let plan = plan?;
        let files = &self.render_files;
        let swapped = plan.with_previews(&files.spans, &|hash| files.parts(hash));
        Some(Arc::new(swapped.unwrap_or(plan)))
    }

    /// 저장한 프로젝트의 렌더 파일 폴더: 프로젝트 설정 ▸ 스크래치 디스크 ▸ 비디오 미리 보기(쓸 수 있으면)의
    /// `<프로젝트 이름>`, 아니면 프로젝트 옆 `Katarina Previews/<프로젝트 이름>`.
    fn previews_dir(&self, path: &Path) -> PathBuf {
        let chosen = self.project.settings().scratch.video_previews.as_deref();
        match super::project_settings::trusted_scratch(chosen, Some(path), &self.prefs.scratch_folders) {
            Some(dir) => dir.join(dir_for(path).file_name().unwrap_or_default()),
            None => dir_for(path),
        }
    }

    /// 프로젝트 설정을 바꿨을 때: 저장한 프로젝트면 새 비디오 미리 보기 폴더를 본다(예전 폴더의 파일은 그대로다).
    /// 렌더하는 중이면 그대로 둔다.
    pub(super) fn render_files_follow(&mut self) {
        let Some(path) = self.project_path.clone() else {
            return;
        };
        let dir = self.previews_dir(&path);
        if dir == self.render_files.dir || self.render_files.job.is_some() {
            return;
        }
        self.render_files.dir = dir;
        self.render_files.temp = false;
        self.render_files.scan();
        self.sync_player();
    }

    /// 프로젝트를 바꿔 넣었을 때: 그 프로젝트의 폴더(저장하지 않았으면 새 임시 폴더)를 쓴다. 하던 렌더는 멈춘다.
    pub(super) fn render_files_for(&mut self, path: Option<&Path>) {
        self.render_files.job = None;
        self.render_files.dir = match path {
            Some(path) => self.previews_dir(path),
            None => temp_dir(&self.render_files.temp_root),
        };
        self.render_files.temp = path.is_none();
        self.render_files.scan();
    }

    /// 저장하지 않은 프로젝트의 렌더 파일을 둘 곳을 바꾼다(설정 ▸ 미디어 캐시). 지금 저장하지 않은 프로젝트에 렌더
    /// 파일이 아직 없으면 바로 새 곳을 쓰고, 있으면 그 프로젝트는 원래 폴더를 그대로 쓴다.
    pub(super) fn set_previews_root(&mut self, root: PathBuf) {
        let files = &mut self.render_files;
        if files.temp_root == root {
            return;
        }
        files.temp_root = root;
        if files.temp && files.count() == 0 && files.job.is_none() {
            files.dir = temp_dir(&files.temp_root);
            files.scan();
        }
    }

    /// 프로젝트를 저장했을 때: 처음 저장이면 임시 폴더의 렌더 파일을 프로젝트 폴더로 옮긴다. 다른 곳에 저장하면 그
    /// 곳의 폴더를 쓴다(예전 폴더의 파일은 그대로 둔다).
    pub(super) fn render_files_saved(&mut self, path: &Path) {
        let dir = self.previews_dir(path);
        if dir == self.render_files.dir {
            return;
        }
        if self.render_files.temp && self.render_files.count() > 0 && std::fs::create_dir_all(&dir).is_ok() {
            for part in self.render_files.parts.values().flatten() {
                if let Some(name) = part.path.file_name() {
                    let to = dir.join(name);
                    if std::fs::symlink_metadata(&to).is_err() {
                        move_file(&part.path, &to);
                    }
                }
            }
        }
        self.render_files.dir = dir;
        self.render_files.temp = false;
        self.render_files.scan();
        self.sync_player();
    }

    fn render_range(&self) -> (SeqFrame, SeqFrame) {
        self.project
            .sequence()
            .map_or((SeqFrame(0), SeqFrame(0)), |s| s.marked_range())
    }

    pub(super) fn can_render(&self, mode: RenderMode) -> bool {
        self.render_files.job.is_none()
            && self.tools.is_ok()
            && !self.render_files.spans.is_empty()
            && (mode != RenderMode::Selection || !self.project.selection().is_empty())
    }

    pub(super) fn can_delete_render_files(&self, in_to_out: bool) -> bool {
        self.render_files.job.is_none()
            && self.render_files.count() > 0
            && (!in_to_out || self.project.sequence().is_some_and(|s| !s.marks().is_empty()))
    }

    /// 렌더할 파일들을 정해 작업을 시작한다.
    pub(super) fn render_previews(&mut self, mode: RenderMode) {
        if !self.can_render(mode) {
            return;
        }
        let Ok(plan) = self.project.render_plan() else {
            return;
        };
        let (from, to) = self.render_range();
        // 선택 영역: 고른 비디오 클립이 걸친 시퀀스 구간들.
        let chosen: Vec<(SeqFrame, SeqFrame)> = self
            .selected_clips()
            .iter()
            .filter(|c| {
                self.project
                    .sequence()
                    .is_some_and(|s| s.video_tracks().iter().any(|t| t.clips().iter().any(|x| x.id == c.id)))
            })
            .map(|c| (c.start, c.end()))
            .collect();
        let files = &self.render_files;
        let mut todo = VecDeque::new();
        for span in &files.spans {
            let (a, b) = match mode {
                RenderMode::EffectsInToOut if span.need != Need::Render => continue,
                RenderMode::EffectsInToOut | RenderMode::InToOut => span.within(from, to),
                RenderMode::Selection if chosen.iter().any(|&(a, b)| a < span.end() && span.start < b) => {
                    (0, span.frames)
                }
                RenderMode::Selection => continue,
            };
            for (off, end) in previews::gaps(&files.coverage(span), a, b) {
                todo.push_back(Todo {
                    span: span.clone(),
                    off,
                    len: end - off,
                });
            }
        }
        if todo.is_empty() {
            let text = if mode == RenderMode::EffectsInToOut {
                t!("렌더할 것이 없습니다: 시작~끝 안에 렌더 파일이 없는 빨간 구간이 없습니다.")
            } else {
                t!("렌더할 것이 없습니다: 렌더 파일이 모두 있습니다.")
            };
            self.say(MessageKind::Info, text);
            return;
        }
        let dir = self.render_files.dir.clone();
        if let Err(e) = std::fs::create_dir_all(&dir) {
            self.say(
                MessageKind::Error,
                tf!(
                    "렌더 파일 폴더를 만들 수 없습니다: {path} ({error})",
                    path = dir.display(),
                    error = e
                ),
            );
            return;
        }
        self.pause();
        let total = todo.len();
        self.render_files.job = Some(Job {
            plan,
            dir,
            waiting: todo,
            current: None,
            done: 0,
            total,
            failed: None,
            cancelled: false,
        });
        self.pump_render_files();
    }

    /// 상태 표시줄의 말.
    pub(super) fn render_status(&self) -> Option<String> {
        let job = self.render_files.job.as_ref()?;
        let progress = match &job.current {
            Some((_, export)) => match export.status() {
                ExportStatus::Running { progress } => progress,
                _ => 1.0,
            },
            None => 0.0,
        };
        Some(tf!(
            "렌더링: 구간 {done}/{total} ({percent}%)",
            done = (job.done + 1).min(job.total),
            total = job.total,
            percent = format!("{:.0}", progress * 100.0)
        ))
    }

    /// 다 쓴 파일을 받아 재생에 쓰고 다음 파일을 시작한다.
    pub(super) fn pump_render_files(&mut self) {
        let Some(job) = self.render_files.job.as_mut() else {
            return;
        };
        let mut finished = None;
        if let Some((_, export)) = &job.current {
            match export.status() {
                ExportStatus::Running { .. } => return,
                ExportStatus::Succeeded(path) => {
                    job.current = None;
                    job.done += 1;
                    finished = Some(path);
                }
                ExportStatus::Failed(error) => {
                    job.current = None;
                    job.failed = Some(crate::text::export_error(&error));
                    job.waiting.clear();
                }
                ExportStatus::Cancelled => {
                    job.current = None;
                    job.cancelled = true;
                    job.waiting.clear();
                }
            }
        }
        if job.current.is_none()
            && let Some(todo) = job.waiting.pop_front()
            && let Ok(tools) = self.tools.as_ref()
        {
            let name = previews::part_name(&todo.span.hash, todo.off, todo.len, todo.span.frames);
            let first = todo.span.start.0 + todo.off;
            let plan = job.plan.slice(SeqFrame(first), SeqFrame(first + todo.len));
            let settings = ExportSettings {
                prores: ProResProfile::Standard,
                export_audio: false,
                ..ExportSettings::for_format(Format::ProRes)
            };
            let ctx = self.ctx.clone();
            match ExportJob::start(tools, plan, &job.dir.join(&name), &settings, move || {
                ctx.request_repaint()
            }) {
                Ok(export) => job.current = Some((name, export)),
                Err(error) => {
                    job.failed = Some(crate::text::export_error(&error));
                    job.waiting.clear();
                }
            }
        }
        let over = job.current.is_none() && job.waiting.is_empty();
        let job_dir = job.dir.clone();
        if let Some(path) = finished {
            // 렌더하는 동안 프로젝트를 처음 저장했으면 새 폴더로 옮긴다.
            if job_dir != self.render_files.dir
                && let Some(name) = path.file_name()
                && std::fs::create_dir_all(&self.render_files.dir).is_ok()
            {
                move_file(&path, &self.render_files.dir.join(name));
            }
            self.render_files.scan();
            self.sync_player();
        }
        if !over {
            return;
        }
        let job = self.render_files.job.take().expect("checked above");
        match (job.failed, job.cancelled) {
            (Some(error), _) => self.say(MessageKind::Error, tf!("렌더하지 못했습니다. {error}", error)),
            (None, true) => self.say(
                MessageKind::Info,
                tf!("렌더를 멈췄습니다. 구간 {n}개를 렌더했습니다.", n = job.done),
            ),
            (None, false) => {
                self.say(MessageKind::Success, tf!("구간 {n}개를 렌더했습니다.", n = job.done));
                // 설정 ▸ 타임라인 ▸ 미리 보기 렌더 후 재생: 시작 표시(없으면 처음)부터 재생한다(FilmCraft와 같다).
                if self.prefs.settings.timeline.play_after_rendering && !self.playing() {
                    let (from, _) = self.render_range();
                    self.seek(from);
                    self.pause_source();
                    if let Some(player) = &self.player {
                        player.play();
                    }
                }
            }
        }
    }

    /// 상태 표시줄의 취소.
    pub(super) fn cancel_render_files(&mut self) {
        if let Some(job) = self.render_files.job.as_mut() {
            job.waiting.clear();
            job.cancelled = true;
            if let Some((_, export)) = &job.current {
                export.cancel();
            }
        }
        self.pump_render_files();
    }

    /// 창을 닫을 때: 쓰던 파일을 멈추고 지운다.
    pub(super) fn stop_render_files(&mut self) {
        self.render_files.job = None;
    }

    /// 렌더 파일 삭제(`in_to_out`이면 시작~끝 안쪽 프레임을 담은 파일만).
    pub(super) fn delete_render_files(&mut self, in_to_out: bool) {
        if !self.can_delete_render_files(in_to_out) {
            return;
        }
        let files = &self.render_files;
        let doomed: Vec<PathBuf> = if in_to_out {
            let (from, to) = self.render_range();
            files
                .spans
                .iter()
                .flat_map(|span| {
                    let (a, b) = span.within(from, to);
                    files
                        .parts(&span.hash)
                        .into_iter()
                        .filter(move |p| a < b && p.off < b && a < p.off.saturating_add(p.len))
                        .map(|p| p.path)
                })
                .collect()
        } else {
            files.parts.values().flatten().map(|p| p.path.clone()).collect()
        };
        let deleted = doomed.iter().filter(|p| std::fs::remove_file(p).is_ok()).count();
        self.render_files.scan();
        self.sync_player();
        self.say(MessageKind::Info, tf!("렌더 파일 {deleted}개를 지웠습니다.", deleted));
    }
}
