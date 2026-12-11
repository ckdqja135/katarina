//! 파일 ▸ 프로젝트 관리자…(FilmCraft `crates/engine/src/project_manager.rs`, `crates/ui-egui/src/panels/media_dialogs.rs`의
//! `project_manager`): 고른 시퀀스들로 따로 쓸 수 있는 프로젝트를 한 폴더에 만든다.
//!
//! - 시퀀스, 결과 프로젝트(파일 수집 후 새 위치로 복사 / 통합 및 트랜스코딩과 그 형식), 옵션(사용하지 않는 클립 제외,
//!   핸들 포함, 프록시 포함), 대상 경로, 디스크 공간(계산), 취소·확인.
//! - 확인하면 작업 스레드가 파일을 하나씩 복사하거나 쓰는 구간만 새 파일로 쓰고(통합), 마지막에 그 파일들을 가리키는
//!   새 프로젝트 `<대상>/<이름>.katarina`를 쓴다. 지금 프로젝트는 그대로이고 새 프로젝트를 열지는 않는다.
//! - 취소하거나 실패하면 이번에 쓴 파일을 지운다. 없는 파일은 옮기지 않고 원래 자리를 가리킨다.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

use eframe::egui::{self, RichText};
use katarina_core::{AssetId, ManagedFile, ManagerPlan, MediaAsset, Moved, Project, RenderPlan, SeqFrame};
use katarina_export::{ExportJob, ExportSettings, ExportStatus, Format, ProResProfile};
use katarina_i18n::{t, t_dyn, tf, tn};
use katarina_media::FfmpegTools;

use super::{KatarinaApp, MessageKind};
use crate::theme;

/// 통합 형식(FilmCraft의 원래 크기 프리셋).
struct Preset {
    label: &'static str,
    format: Format,
    prores: ProResProfile,
}

const PRESETS: [Preset; 3] = [
    Preset {
        label: tn!("ProRes 422 LT(원래 크기)"),
        format: Format::ProRes,
        prores: ProResProfile::Lt,
    },
    Preset {
        label: tn!("ProRes 422 HQ(원래 크기)"),
        format: Format::ProRes,
        prores: ProResProfile::Hq,
    },
    Preset {
        label: tn!("H.264(원래 크기)"),
        format: Format::H264,
        prores: ProResProfile::Lt,
    },
];

/// 열려 있는 창.
#[derive(Clone)]
pub(super) struct Draft {
    sequences: Vec<AssetId>,
    consolidate: bool,
    preset: usize,
    exclude_unused: bool,
    handles: i64,
    include_proxies: bool,
    destination: String,
    /// 계산한 디스크 공간: (원본 바이트, 결과 바이트, 파일 수).
    estimate: Option<(u64, u64, usize)>,
    message: String,
}

#[derive(Default)]
pub(super) struct ProjectManager {
    draft: Option<Draft>,
    job: Option<Job>,
}

/// 진행 중인 작업.
struct Job {
    cancel: Arc<AtomicBool>,
    done: Arc<AtomicUsize>,
    total: usize,
    result: Receiver<Result<PathBuf, String>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

/// 파일 하나의 일.
struct Task {
    from: PathBuf,
    to: PathBuf,
    /// 통합: 쓸 계획과 설정, 원래 파일에서 새 파일이 시작하는 원본 시각.
    transcode: Option<(RenderPlan, ExportSettings, katarina_core::Tick)>,
    proxy: Option<(PathBuf, PathBuf)>,
}

fn file_size(path: &Path) -> u64 {
    std::fs::metadata(path).map_or(0, |m| m.len())
}

/// `dir` 안의 쓰지 않은 이름 `<stem>.<ext>`(있으면 `<stem> 2.<ext>`…).
fn unique_path(dir: &Path, stem: &str, ext: &str, taken: &[PathBuf]) -> PathBuf {
    let mut n = 1;
    loop {
        let name = match (n, ext.is_empty()) {
            (1, true) => stem.to_string(),
            (1, false) => format!("{stem}.{ext}"),
            (n, true) => format!("{stem} {n}"),
            (n, false) => format!("{stem} {n}.{ext}"),
        };
        let path = dir.join(name);
        // 끊어진 바로 가기도 있는 것으로 본다(따라가 쓰지 않게).
        if std::fs::symlink_metadata(&path).is_err() && !taken.contains(&path) {
            return path;
        }
        n += 1;
    }
}

fn megabytes(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / 1_048_576.0)
}

/// 통합할 파일을 쓰는 계획과 설정: 원본 전체의 계획에서 구간만, 원래 크기, 소리가 있으면 소리도(소리만 있으면 WAV).
fn transcode(
    file: &ManagedFile,
    range: (katarina_core::Tick, katarina_core::Tick),
    preset: &Preset,
) -> (RenderPlan, ExportSettings, katarina_core::Tick, &'static str) {
    let whole = MediaAsset {
        id: AssetId(1),
        info: file.info.clone(),
        name: None,
        channel_map: None,
        timecode: None,
        tape_name: None,
        color_space: None,
        subclip: None,
        offline: false,
        proxy: None,
    };
    let plan = RenderPlan::source(&whole, file.info.frame_rate);
    let rate = plan.output.frame_rate;
    let (first, last) = (rate.tick_to_frame(range.0), rate.tick_to_frame(range.1));
    let mut plan = plan.slice(SeqFrame(first), SeqFrame(last.max(first + 1)));
    let start = rate.frame_to_tick(first);
    let Some(video) = file.info.video.as_ref() else {
        return (plan, ExportSettings::for_format(Format::Wav), start, "wav");
    };
    let alpha = video.has_alpha();
    let mut settings = ExportSettings::for_format(if alpha { Format::ProRes } else { preset.format });
    settings.prores = if alpha { ProResProfile::P4444 } else { preset.prores };
    settings.alpha = alpha;
    settings.export_audio = file.info.audio.is_some();
    plan.transparent = alpha;
    let ext = if settings.format == Format::H264 { "mp4" } else { "mov" };
    (plan, settings, start, ext)
}

impl KatarinaApp {
    /// 프로젝트 관리자가 일하는 중인지(테스트가 쓴다).
    pub fn is_managing_project(&self) -> bool {
        self.project_manager.job.is_some()
    }

    pub(super) fn can_manage_project(&self) -> bool {
        self.project_manager.job.is_none() && self.tools.is_ok() && self.project.sequences().next().is_some()
    }

    pub(super) fn open_project_manager(&mut self) {
        if !self.can_manage_project() {
            return;
        }
        let sequences = self
            .project
            .active_sequence()
            .or_else(|| self.project.sequences().next().map(|s| s.id()))
            .into_iter()
            .collect();
        let destination = self
            .project_path
            .as_deref()
            .and_then(|p| Some((p.parent()?, p.file_stem()?)))
            .map(|(dir, stem)| {
                dir.join(tf!("{name}(사본)", name = stem.to_string_lossy()))
                    .to_string_lossy()
                    .into_owned()
            })
            .unwrap_or_default();
        self.project_manager.draft = Some(Draft {
            sequences,
            consolidate: false,
            preset: 0,
            exclude_unused: true,
            handles: 30,
            include_proxies: true,
            destination,
            estimate: None,
            message: String::new(),
        });
    }

    fn manager_plan(&self, draft: &Draft) -> ManagerPlan {
        self.project.manager_plan(
            &draft.sequences,
            draft.exclude_unused,
            draft.consolidate.then_some(draft.handles),
        )
    }

    /// 옮길 파일(없는 파일은 뺀다): 원래 경로마다.
    fn present_files<'a>(&self, plan: &'a ManagerPlan) -> impl Iterator<Item = &'a ManagedFile> {
        let missing: Vec<&Path> = self
            .project
            .assets()
            .iter()
            .filter(|a| self.project.is_missing(a.id))
            .map(|a| a.info.path.as_path())
            .collect();
        plan.files
            .iter()
            .filter(move |f| !missing.contains(&f.path.as_path()) && f.path.is_file())
    }

    /// 계산: 원본과 결과의 디스크 공간, 파일 수.
    fn estimate(&self, draft: &Draft) -> (u64, u64, usize) {
        let plan = self.manager_plan(draft);
        let preset = &PRESETS[draft.preset.min(PRESETS.len() - 1)];
        let (mut original, mut result, mut count) = (0, 0, 0);
        for file in self.present_files(&plan) {
            let size = file_size(&file.path);
            original += size;
            count += 1;
            match file.range {
                Some(range) => {
                    let (plan, settings, ..) = transcode(file, range, preset);
                    result += settings.estimated_bytes(&plan).unwrap_or(size);
                }
                None => result += size,
            }
            if let Some(proxy) = file
                .proxy
                .as_deref()
                .filter(|_| draft.include_proxies && !draft.consolidate)
            {
                let size = file_size(proxy);
                original += size;
                result += size;
            }
        }
        (original, result, count)
    }

    pub(super) fn project_manager_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.project_manager.draft.take() else {
            return;
        };
        let before = draft.clone();
        let (mut done, mut browse, mut calculate) = (None, false, false);
        let sequences: Vec<(AssetId, String)> = self.project.sequences().map(|s| (s.id(), s.name.clone())).collect();
        let frame = egui::Frame::popup(&ctx.global_style()).inner_margin(egui::Margin::same(18));
        let modal = egui::Modal::new(egui::Id::unique("project-manager"))
            .frame(frame)
            .show(ctx, |ui| {
                ui.set_width(460.0);
                ui.label(
                    RichText::new(t!("프로젝트 관리자"))
                        .font(theme::semibold(14.0))
                        .color(theme::text()),
                );
                ui.add_space(6.0);
                ui.label(RichText::new(t!("시퀀스")).strong());
                egui::ScrollArea::vertical().max_height(120.0).show(ui, |ui| {
                    for (id, name) in &sequences {
                        let mut on = draft.sequences.contains(id);
                        if ui.checkbox(&mut on, name).changed() {
                            if on {
                                draft.sequences.push(*id);
                            } else {
                                draft.sequences.retain(|s| s != id);
                            }
                        }
                    }
                });
                ui.separator();
                ui.label(RichText::new(t!("결과 프로젝트")).strong());
                ui.radio_value(&mut draft.consolidate, false, t!("파일 수집 후 새 위치로 복사"));
                ui.radio_value(&mut draft.consolidate, true, t!("통합 및 트랜스코딩"));
                if draft.consolidate {
                    ui.indent("project-manager-presets", |ui| {
                        for (i, preset) in PRESETS.iter().enumerate() {
                            ui.radio_value(&mut draft.preset, i, t_dyn(preset.label));
                        }
                    });
                }
                ui.separator();
                ui.label(RichText::new(t!("옵션")).strong());
                ui.checkbox(&mut draft.exclude_unused, t!("사용하지 않는 클립 제외"));
                ui.add_enabled_ui(draft.consolidate, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(t!("핸들 포함:"));
                        let field = ui.add(
                            egui::DragValue::new(&mut draft.handles)
                                .range(0..=600)
                                .suffix(t!(" 프레임")),
                        );
                        field.widget_info(|| egui::WidgetInfo::labeled(egui::Role::SpinButton, true, t!("핸들 포함")));
                    });
                });
                ui.add_enabled_ui(!draft.consolidate, |ui| {
                    ui.checkbox(&mut draft.include_proxies, t!("프록시 포함"));
                });
                ui.separator();
                ui.label(RichText::new(t!("대상 경로")).strong());
                ui.horizontal(|ui| {
                    let field = ui.add(egui::TextEdit::singleline(&mut draft.destination).desired_width(340.0));
                    field.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, t!("대상 경로")));
                    browse = ui.button(t!("찾아보기…")).clicked();
                });
                ui.horizontal(|ui| {
                    let text = match draft.estimate {
                        Some((a, b, n)) => {
                            tf!(
                                "디스크 공간: 원본 {original} · 결과 {result}(파일 {n}개)",
                                original = megabytes(a),
                                result = megabytes(b),
                                n
                            )
                        }
                        None => t!("디스크 공간: —").into(),
                    };
                    ui.label(text);
                    calculate = ui.button(t!("계산")).clicked();
                });
                if !draft.message.is_empty() {
                    ui.colored_label(theme::RENDER_RED, &draft.message);
                }
                let ready = !draft.destination.trim().is_empty() && !draft.sequences.is_empty();
                done = super::tracks_dialog::buttons(ui, ready);
            });
        if modal.should_close() {
            done = Some(false);
        }
        // 설정이 바뀌면 계산은 지난 것이다.
        if (
            draft.consolidate,
            draft.preset,
            draft.exclude_unused,
            draft.handles,
            draft.include_proxies,
        ) != (
            before.consolidate,
            before.preset,
            before.exclude_unused,
            before.handles,
            before.include_proxies,
        ) || draft.sequences != before.sequences
        {
            draft.estimate = None;
        }
        if calculate {
            draft.estimate = Some(self.estimate(&draft));
        }
        if browse {
            let start = PathBuf::from(&draft.destination);
            if let Some(folder) = (self.services.pick_export_folder)(&start) {
                draft.destination = folder.to_string_lossy().into_owned();
            }
        }
        match done {
            Some(true) => {
                if let Err(message) = self.start_project_manager(&draft) {
                    draft.message = message;
                    self.project_manager.draft = Some(draft);
                }
            }
            Some(false) => {}
            None => self.project_manager.draft = Some(draft),
        }
    }

    /// 작업을 짜서 작업 스레드에서 시작한다. 시작하지 못하면 창에 보일 말.
    fn start_project_manager(&mut self, draft: &Draft) -> Result<(), String> {
        let tools = self
            .tools
            .clone()
            .map_err(|_| t!("FFmpeg를 찾을 수 없습니다.").to_string())?;
        let dest = PathBuf::from(draft.destination.trim());
        let name = self
            .project_path
            .as_deref()
            .and_then(Path::file_stem)
            .map_or_else(|| t!("제목 없음").to_string(), |s| s.to_string_lossy().into_owned());
        let project_file = dest.join(format!("{name}.{}", crate::project_file::EXTENSION));
        if std::fs::symlink_metadata(&project_file).is_ok() {
            return Err(tf!("{path}이(가) 이미 있습니다.", path = project_file.display()));
        }
        let plan = self.manager_plan(draft);
        let preset = &PRESETS[draft.preset.min(PRESETS.len() - 1)];
        let mut taken: Vec<PathBuf> = Vec::new();
        let mut tasks = Vec::new();
        for file in self.present_files(&plan) {
            let stem = file.path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
            let (to, transcode) = match file.range {
                Some(range) => {
                    let (plan, settings, start, ext) = transcode(file, range, preset);
                    (unique_path(&dest, &stem, ext, &taken), Some((plan, settings, start)))
                }
                None => {
                    let ext = file.path.extension().unwrap_or_default().to_string_lossy().into_owned();
                    (unique_path(&dest, &stem, &ext, &taken), None)
                }
            };
            taken.push(to.clone());
            let proxy = file
                .proxy
                .as_ref()
                .filter(|p| draft.include_proxies && transcode.is_none() && p.is_file())
                .map(|from| {
                    let stem = from.file_stem().unwrap_or_default().to_string_lossy().into_owned();
                    let ext = from.extension().unwrap_or_default().to_string_lossy().into_owned();
                    let to = unique_path(&dest.join("Proxies"), &stem, &ext, &taken);
                    taken.push(to.clone());
                    (from.clone(), to)
                });
            tasks.push(Task {
                from: file.path.clone(),
                to,
                transcode,
                proxy,
            });
        }
        std::fs::create_dir_all(&dest).map_err(|e| format!("{}: {e}", dest.display()))?;
        let (tx, result) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let done = Arc::new(AtomicUsize::new(0));
        let total = tasks.len() + 1;
        let project = self.project.clone();
        let ctx = self.ctx.clone();
        let (worker_cancel, worker_done) = (cancel.clone(), done.clone());
        let thread = std::thread::Builder::new()
            .name("katarina-project-manager".into())
            .spawn(move || {
                let mut written = Vec::new();
                let outcome = run(
                    &tools,
                    &project,
                    &plan,
                    tasks,
                    &project_file,
                    &worker_cancel,
                    &worker_done,
                    &mut written,
                );
                if outcome.is_err() {
                    for path in written.iter().rev() {
                        let _ = std::fs::remove_file(path);
                    }
                    let _ = std::fs::remove_dir(project_file.with_file_name("Proxies"));
                }
                let _ = tx.send(outcome.map(|()| project_file));
                ctx.request_repaint();
            })
            .map_err(|e| e.to_string())?;
        self.project_manager.job = Some(Job {
            cancel,
            done,
            total,
            result,
            thread: Some(thread),
        });
        Ok(())
    }

    /// 상태 표시줄의 말.
    pub(super) fn project_manager_status(&self) -> Option<String> {
        let job = self.project_manager.job.as_ref()?;
        let at = (job.done.load(Ordering::Relaxed) + 1).min(job.total);
        Some(tf!("프로젝트 관리자: {at}/{total}", at, total = job.total))
    }

    pub(super) fn pump_project_manager(&mut self) {
        let Some(outcome) = self
            .project_manager
            .job
            .as_ref()
            .and_then(|job| job.result.try_recv().ok())
        else {
            return;
        };
        self.project_manager.job = None;
        match outcome {
            Ok(path) => self.say(
                MessageKind::Success,
                tf!(
                    "프로젝트 관리자: 새 프로젝트를 만들었습니다({path}).",
                    path = path.display()
                ),
            ),
            Err(error) if error.is_empty() => self.say(MessageKind::Info, t!("프로젝트 관리자를 취소했습니다.")),
            Err(error) => self.say(MessageKind::Error, tf!("프로젝트 관리자: {error}", error)),
        }
    }

    /// 상태 표시줄의 취소: 지금 파일을 멈추고 이번에 쓴 파일을 지운다.
    pub(super) fn cancel_project_manager(&mut self) {
        if let Some(job) = &self.project_manager.job {
            job.cancel.store(true, Ordering::Relaxed);
        }
    }

    /// 창을 닫을 때: 멈추고 이번에 쓴 파일을 지울 때까지 기다린다(복사 중인 파일은 끝까지 쓴 뒤 지운다).
    pub(super) fn stop_project_manager(&mut self) {
        if let Some(mut job) = self.project_manager.job.take() {
            job.cancel.store(true, Ordering::Relaxed);
            if let Some(thread) = job.thread.take() {
                let _ = thread.join();
            }
        }
    }
}

/// 작업 스레드: 파일을 복사하거나 통합하고 새 프로젝트를 쓴다. 취소되면 빈 말로 실패한다. 쓴 파일은 `written`에
/// 남긴다(실패하면 지운다).
#[allow(clippy::too_many_arguments)]
fn run(
    tools: &FfmpegTools,
    project: &Project,
    plan: &ManagerPlan,
    tasks: Vec<Task>,
    project_file: &Path,
    cancel: &AtomicBool,
    done: &AtomicUsize,
    written: &mut Vec<PathBuf>,
) -> Result<(), String> {
    let cancelled = || cancel.load(Ordering::Relaxed);
    let mut moved: HashMap<PathBuf, Moved> = HashMap::new();
    for task in tasks {
        if cancelled() {
            return Err(String::new());
        }
        let name = task.from.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let consolidated = match task.transcode {
            None => {
                written.push(task.to.clone());
                std::fs::copy(&task.from, &task.to)
                    .map_err(|e| tf!("{name}을(를) 복사하지 못했습니다: {e}", name, e))?;
                None
            }
            Some((plan, settings, start)) => {
                let export = ExportJob::start(tools, plan, &task.to, &settings, || {})
                    .map_err(|e| format!("{name}: {}", crate::text::export_error(&e)))?;
                written.push(task.to.clone());
                let status = loop {
                    match export.status() {
                        ExportStatus::Running { .. } if cancelled() => export.cancel(),
                        ExportStatus::Running { .. } => std::thread::sleep(Duration::from_millis(50)),
                        status => break status,
                    }
                };
                match status {
                    ExportStatus::Succeeded(_) => {}
                    ExportStatus::Cancelled => return Err(String::new()),
                    ExportStatus::Failed(e) => return Err(format!("{name}: {}", crate::text::export_error(&e))),
                    ExportStatus::Running { .. } => unreachable!("waited above"),
                }
                let info = katarina_media::probe(tools, &task.to)
                    .map_err(|e| format!("{name}: {}", crate::text::probe_error(&e)))?;
                Some((info, start))
            }
        };
        let proxy = match &task.proxy {
            Some((from, to)) => {
                if let Some(dir) = to.parent() {
                    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
                }
                written.push(to.clone());
                std::fs::copy(from, to).map_err(|e| format!("{}: {e}", from.display()))?;
                Some(to.clone())
            }
            None => None,
        };
        moved.insert(
            task.from,
            Moved {
                path: task.to,
                consolidated,
                proxy,
            },
        );
        done.fetch_add(1, Ordering::Relaxed);
    }
    if cancelled() {
        return Err(String::new());
    }
    let copy = project.managed_copy(plan, &moved);
    crate::project_file::create_new(project_file, copy.to_json().as_bytes())
        .map_err(|e| format!("{}: {e}", project_file.display()))?;
    done.fetch_add(1, Ordering::Relaxed);
    Ok(())
}
