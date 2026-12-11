//! 파일 ▸ 미디어 연결…과 오프라인으로 만들기…(FilmCraft `crates/ui-egui/src/panels/media_dialogs.rs`와
//! `crates/engine/src/relink.rs`, MIT/Apache-2.0).
//!
//! - **미디어 연결**: 파일이 없거나 오프라인으로 만든 항목을 보여 주고, 파일을 골라(찾기…) 또는 폴더에서 검색해
//!   다시 연결한다. 후보는 작업 스레드에서 원래 파일과 견준다([`katarina_core::relink::check`]). 하나를 연결하면 그
//!   폴더 바꿈으로 나머지 없는 파일도 찾아 함께 연결한다(한 번의 편집). 오프라인·모두 오프라인은 연결하지 않고
//!   오프라인으로 둔다(저장된다). 프로젝트를 열 때 파일이 없으면 이 창이 뜬다(오프라인으로 만든 항목은 묻지 않는다).
//!   취소하면 이번에만 그대로 두고 다음에 열 때 다시 묻는다.
//! - **오프라인으로 만들기**: 프로젝트 패널에서 고른 파일 항목을 오프라인으로 만든다. 미디어 파일을 지우게 할 수도
//!   있다(가져올 때 적은 지문과 같은 파일만 지운다).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::thread::{self, JoinHandle};

use eframe::egui::{self, Color32, Key, RichText};
use katarina_core::relink::{self, Candidate, MatchOptions};
use katarina_core::{AssetId, EditCommand, MediaInfo, Tick};
use katarina_i18n::{t, tc, tf};

use super::{KatarinaApp, MessageKind};
use crate::{text, theme};

/// 폴더 검색이 살펴보는 파일 수의 상한(FilmCraft와 같다).
const SEARCH_LIMIT: usize = 20_000;
const WARN: Color32 = Color32::from_rgb(0xe0, 0x8a, 0x6a);
const MISSING: Color32 = Color32::from_rgb(0xe0, 0x5a, 0x5a);

/// 미디어 연결 창의 입력.
pub(super) struct LinkDraft {
    /// 고른 줄.
    row: usize,
    options: MatchOptions,
    folder: String,
    exact_name: bool,
    /// 고른 줄 항목의 후보(점수 순).
    candidates: Vec<Candidate>,
    candidate: Option<usize>,
    message: String,
    /// 이 창에서 오프라인으로 둔 항목(목록에서 뺀다). 열 때 물으면 오프라인으로 만든 항목도 여기에 있다.
    skipped: Vec<AssetId>,
}

impl LinkDraft {
    fn new(skipped: Vec<AssetId>) -> Self {
        Self {
            row: 0,
            options: MatchOptions::default(),
            folder: String::new(),
            exact_name: true,
            candidates: Vec::new(),
            candidate: None,
            message: String::new(),
            skipped,
        }
    }
}

/// 작업 스레드에서 후보를 견주는 일.
pub(super) struct LinkJob {
    result: Receiver<LinkResult>,
    cancel: Arc<AtomicBool>,
    thread: JoinHandle<()>,
}

enum LinkResult {
    /// 폴더 검색: 항목의 후보들.
    Searched { asset: AssetId, candidates: Vec<Candidate> },
    /// 연결: 고른 파일과, 그 폴더 바꿈으로 찾은 다른 없는 항목의 파일들(통과한 것만).
    Linked {
        asset: AssetId,
        found: Box<Candidate>,
        others: Vec<(AssetId, Candidate)>,
    },
}

/// 견줄 원래 파일: 정보와 시퀀스가 쓰는 구간의 끝.
type Original = (MediaInfo, Option<Tick>);

/// 오프라인으로 만들기 창의 입력.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct OfflineDraft {
    items: Vec<AssetId>,
    delete: bool,
}

impl KatarinaApp {
    /// 미디어 연결 창을 연다. `on_open`이면 프로젝트를 열 때 묻는 것이라 파일이 없는 항목만 보이고, 없으면 열지
    /// 않는다.
    pub(super) fn open_link_media(&mut self, on_open: bool) {
        let missing = self.project.refresh_missing(|p| p.is_file());
        self.sync_player();
        let offline = self.project.offline_media();
        if missing.is_empty() && (on_open || offline.is_empty()) {
            if !on_open {
                self.say(MessageKind::Info, t!("연결이 끊긴 미디어가 없습니다."));
            }
            return;
        }
        self.link_draft = Some(LinkDraft::new(if on_open { offline } else { Vec::new() }));
    }

    /// 미디어 연결 창이 떠 있는지.
    pub fn is_linking_media(&self) -> bool {
        self.link_draft.is_some()
    }

    /// 미디어 연결 창이 파일을 확인하고 있지 않은지.
    pub fn is_linking_idle(&self) -> bool {
        self.link_job.is_none()
    }

    /// 목록의 항목: 파일이 없는 것과 오프라인으로 만든 것(프로젝트 순서).
    fn link_rows(&self, draft: &LinkDraft) -> Vec<AssetId> {
        let mut rows: Vec<AssetId> = self.project.missing_media();
        rows.extend(self.project.offline_media());
        rows.retain(|id| !draft.skipped.contains(id));
        let order = |id: &AssetId| self.project.assets().iter().position(|a| a.id == *id);
        rows.sort_by_key(order);
        rows
    }

    fn original(&self, asset: AssetId) -> Option<Original> {
        let info = self.project.asset(asset)?.info.clone();
        Some((info, self.project.media_used_until(asset)))
    }

    pub(super) fn link_media_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut d) = self.link_draft.take() else { return };
        let rows = self.link_rows(&d);
        if rows.is_empty() {
            self.cancel_link_job();
            return;
        }
        d.row = d.row.min(rows.len() - 1);
        let busy = self.link_job.is_some();
        let mut action: Option<&str> = None;
        let width = (ctx.content_rect().width() - 60.0).clamp(320.0, 760.0);
        let frame = egui::Frame::popup(&ctx.global_style()).inner_margin(egui::Margin::same(18));
        let modal = egui::Modal::new(egui::Id::unique("link-media"))
            .frame(frame)
            .show(ctx, |ui| {
                ui.set_width(width);
                ui.label(
                    RichText::new(t!("미디어 연결"))
                        .font(theme::semibold(14.0))
                        .color(theme::text()),
                );
                ui.add_space(6.0);
                ui.label(tf!(
                    "클립 {n}개의 미디어를 찾을 수 없습니다. 찾기, 폴더 검색 또는 오프라인 유지를 선택하세요.",
                    n = rows.len()
                ));
                ui.add_space(6.0);
                egui::ScrollArea::both()
                    .id_salt("link-media-rows")
                    .max_height((ctx.content_rect().height() * 0.3).clamp(90.0, 320.0))
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        egui::Grid::new("link-media-grid")
                            .num_columns(4)
                            .striped(true)
                            .spacing([14.0, 4.0])
                            .show(ui, |ui| {
                                for h in [t!("클립 이름"), t!("파일 이름"), t!("파일 경로"), t!("상태")] {
                                    ui.label(RichText::new(h).strong());
                                }
                                ui.end_row();
                                for (k, id) in rows.iter().enumerate() {
                                    let Some(asset) = self.project.asset(*id) else { continue };
                                    if ui.selectable_label(d.row == k, asset.name()).clicked() && d.row != k {
                                        d.row = k;
                                        d.candidates.clear();
                                        d.candidate = None;
                                        d.message.clear();
                                    }
                                    ui.label(relink::file_name(&asset.info.path));
                                    ui.label(RichText::new(asset.info.path.display().to_string()).small());
                                    let status = if asset.offline {
                                        t!("오프라인")
                                    } else {
                                        tc!("media", "없음")
                                    };
                                    ui.label(RichText::new(status).color(MISSING));
                                    ui.end_row();
                                }
                            });
                    });
                ui.separator();
                ui.horizontal_wrapped(|ui| {
                    ui.label(t!("일치시킬 파일 속성:"));
                    let o = &mut d.options;
                    ui.checkbox(&mut o.file_name, t!("파일 이름"));
                    ui.checkbox(&mut o.extension, t!("파일 확장자"));
                    ui.checkbox(&mut o.clip_id, t!("클립 ID(지문)"));
                    ui.checkbox(&mut o.duration, t!("길이"));
                    ui.checkbox(&mut o.media_start, t!("미디어 시작"));
                    ui.checkbox(&mut o.metadata, t!("프레임 크기/속도"));
                });
                ui.checkbox(&mut d.options.relink_others, t!("나머지 자동 재연결"));
                ui.separator();
                ui.horizontal_wrapped(|ui| {
                    ui.label(t!("검색 위치:"));
                    let edit = egui::TextEdit::singleline(&mut d.folder)
                        .desired_width((ui.available_width() * 0.5).min(360.0))
                        .hint_text(t!("폴더"));
                    ui.add(edit)
                        .widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, t!("폴더")));
                    if ui.button(t!("찾아보기…")).clicked() {
                        action = Some("browse");
                    }
                    ui.checkbox(&mut d.exact_name, t!("정확한 이름만 일치"));
                    if ui
                        .add_enabled(!busy && !d.folder.trim().is_empty(), egui::Button::new(t!("검색")))
                        .clicked()
                    {
                        action = Some("search");
                    }
                });
                if d.candidates.is_empty() && !busy {
                    ui.label(RichText::new(t!("후보 없음 — 폴더를 검색하거나 파일을 찾으세요.")).weak());
                }
                egui::ScrollArea::vertical()
                    .id_salt("link-media-candidates")
                    .max_height(108.0)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        for (k, c) in d.candidates.iter().enumerate() {
                            let mark = match (c.ok, c.same_file) {
                                (true, Some(true)) => t!("✔ 같은 파일"),
                                (true, _) => t!("✔ 일치"),
                                (false, Some(false)) => t!("✖ 다른 파일"),
                                _ => "✖",
                            };
                            let line = format!("{mark}  {}", c.path.display());
                            let color = if c.ok { Color32::LIGHT_GREEN } else { WARN };
                            let r = ui.selectable_label(d.candidate == Some(k), RichText::new(line).color(color));
                            let r = if c.problems.is_empty() {
                                r
                            } else {
                                r.on_hover_text(c.problems.join("\n"))
                            };
                            if r.clicked() {
                                d.candidate = Some(k);
                            }
                        }
                    });
                if busy {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(t!("파일을 확인하는 중…"));
                    });
                }
                if !d.message.is_empty() {
                    ui.colored_label(WARN, &d.message);
                }
                ui.add_space(8.0);
                ui.horizontal_wrapped(|ui| {
                    for (id, label) in [
                        ("offlineAll", t!("모두 오프라인")),
                        ("offline", t!("오프라인")),
                        ("cancel", t!("취소")),
                        ("locate", tc!("link_media", "찾기…")),
                    ] {
                        let enabled = id == "cancel" || !busy;
                        if ui.add_enabled(enabled, egui::Button::new(label)).clicked() {
                            action = Some(id);
                        }
                    }
                    let link = egui::Button::new(RichText::new(t!("연결")).color(Color32::WHITE)).fill(theme::accent());
                    if ui.add_enabled(!busy && d.candidate.is_some(), link).clicked() {
                        action = Some("link");
                    }
                });
            });
        if modal.should_close() || ctx.input(|i| i.key_pressed(Key::Escape)) {
            action = Some("cancel");
        }
        let asset = rows[d.row];
        let mut keep = true;
        match action {
            Some("browse") => {
                let start = PathBuf::from(d.folder.trim());
                if let Some(folder) = (self.services.pick_export_folder)(&start) {
                    d.folder = folder.display().to_string();
                }
            }
            Some("search") => {
                let folder = PathBuf::from(d.folder.trim());
                d.message.clear();
                self.start_link_search(asset, folder, &d);
            }
            Some("locate") => {
                self.pause();
                if let Some(path) = (self.services.pick_import)() {
                    d.message.clear();
                    self.start_link(asset, path, &d);
                }
            }
            Some("link") => {
                if let Some(path) = d.candidate.and_then(|k| d.candidates.get(k)).map(|c| c.path.clone()) {
                    d.message.clear();
                    self.start_link(asset, path, &d);
                }
            }
            Some("offline") => {
                if !self.project.asset(asset).is_some_and(|a| a.offline) {
                    self.edit(EditCommand::MakeOffline { items: vec![asset] });
                }
                d.skipped.push(asset);
                d.candidates.clear();
                d.candidate = None;
                d.message.clear();
            }
            Some("offlineAll") => {
                let items = self.project.missing_media();
                if !items.is_empty() {
                    self.edit(EditCommand::MakeOffline { items });
                }
                keep = false;
            }
            // 취소: 이번에만 그대로 둔다(다음에 열 때 다시 묻는다).
            Some("cancel") => keep = false,
            _ => {}
        }
        if keep {
            self.link_draft = Some(d);
        } else {
            self.cancel_link_job();
        }
    }

    /// 작업 스레드에서 `folder` 아래의 `asset` 후보를 찾아 견준다.
    fn start_link_search(&mut self, asset: AssetId, folder: PathBuf, d: &LinkDraft) {
        let Some(original) = self.original(asset) else { return };
        let (options, exact) = (d.options, d.exact_name);
        self.spawn_link_job(move |probe| {
            let index = relink::index_folder(&folder, SEARCH_LIMIT);
            let sequence = original.0.image_sequence.is_some();
            let mut candidates: Vec<Candidate> = relink::search(&index, &original.0.path, exact)
                .iter()
                .map(|path| relink::check(&original.0, original.1, path, &options, |p| probe(p, sequence)))
                .collect();
            candidates.sort_by(|a, b| b.score.cmp(&a.score).then(a.path.cmp(&b.path)));
            LinkResult::Searched { asset, candidates }
        });
    }

    /// 작업 스레드에서 `path`를 `asset`의 새 파일로 견주고, 나머지 자동 재연결이면 그 폴더 바꿈으로 다른 없는 항목의
    /// 파일도 찾는다. 끝나면 [`Self::pump_link_media`]가 한 번의 편집으로 연결한다.
    fn start_link(&mut self, asset: AssetId, path: PathBuf, d: &LinkDraft) {
        let Some(original) = self.original(asset) else { return };
        let options = d.options;
        // 다른 없는 항목(오프라인으로 만든 것 제외)과 찾아볼 자리들. 있는지는 여기서 본다(싸다).
        let others: Vec<(AssetId, Original, Vec<PathBuf>)> = if options.relink_others {
            self.project
                .missing_media()
                .into_iter()
                .filter(|id| *id != asset)
                .filter_map(|id| {
                    let other = self.original(id)?;
                    let tries = relink::guesses(&other.0.path, &original.0.path, &path, Path::is_file);
                    (!tries.is_empty()).then_some((id, other, tries))
                })
                .collect()
        } else {
            Vec::new()
        };
        self.spawn_link_job(move |probe| {
            let sequence = original.0.image_sequence.is_some();
            let found = relink::check(&original.0, original.1, &path, &options, |p| probe(p, sequence));
            let mut linked = Vec::new();
            if found.ok {
                for (id, (info, used), tries) in others {
                    let pass = tries
                        .iter()
                        .map(|p| relink::check(&info, used, p, &options, |p| probe(p, info.image_sequence.is_some())))
                        .find(|c| c.ok);
                    if let Some(c) = pass {
                        linked.push((id, c));
                    }
                }
            }
            LinkResult::Linked {
                asset,
                found: Box::new(found),
                others: linked,
            }
        });
    }

    fn spawn_link_job(
        &mut self,
        work: impl FnOnce(&dyn Fn(&Path, bool) -> Result<MediaInfo, String>) -> LinkResult + Send + 'static,
    ) {
        if self.link_job.is_some() {
            return;
        }
        let Ok(tools) = self.tools.clone() else {
            self.say(MessageKind::Error, t!("FFmpeg를 찾지 못해 파일을 확인할 수 없습니다."));
            return;
        };
        let (tx, result) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let (ctx, worker_cancel) = (self.ctx.clone(), cancel.clone());
        let thread = thread::spawn(move || {
            // 이미지 시퀀스는 고른 파일부터의 장들로 검사한다.
            let probe = |p: &Path, sequence: bool| {
                let probe = match sequence {
                    true => katarina_media::probe::probe_image_sequence,
                    false => katarina_media::probe::probe_cancellable,
                };
                probe(&tools, p, &worker_cancel).map_err(|e| text::probe_error(&e))
            };
            let _ = tx.send(work(&probe));
            ctx.request_repaint();
        });
        self.link_job = Some(LinkJob { result, cancel, thread });
    }

    /// 끝난 후보 견주기를 창에 반영하고, 연결이면 한 번의 편집으로 연결한다.
    pub(super) fn pump_link_media(&mut self) {
        let Some(result) = self.link_job.as_ref().and_then(|j| j.result.try_recv().ok()) else {
            return;
        };
        if let Some(job) = self.link_job.take() {
            let _ = job.thread.join();
        }
        // 창을 닫았으면 버린다.
        let Some(mut d) = self.link_draft.take() else { return };
        let rows = self.link_rows(&d);
        match result {
            LinkResult::Searched { asset, candidates } => {
                if rows.get(d.row) == Some(&asset) {
                    d.candidate = candidates.iter().position(|c| c.ok);
                    d.message = if candidates.is_empty() {
                        t!("해당 이름을 찾을 수 없습니다.").to_string()
                    } else {
                        String::new()
                    };
                    d.candidates = candidates;
                }
            }
            LinkResult::Linked { asset, found, others } => {
                let found = *found;
                let Some(info) = found.info.filter(|_| found.ok) else {
                    let old = self
                        .project
                        .asset(asset)
                        .map(|a| relink::file_name(&a.info.path))
                        .unwrap_or_default();
                    d.message = tf!(
                        "{new}이(가) {old}와(과) 맞지 않습니다: {problems}",
                        new = relink::file_name(&found.path),
                        old,
                        problems = found.problems.join("; ")
                    );
                    self.link_draft = Some(d);
                    return;
                };
                let mut links = vec![(asset, info)];
                links.extend(others.into_iter().filter_map(|(id, c)| Some((id, c.info?))));
                let n = links.len();
                if self.applied(EditCommand::LinkMedia { links }, false) {
                    self.say(
                        MessageKind::Success,
                        match n {
                            1 => t!("미디어를 다시 연결했습니다.").to_string(),
                            n => tf!("미디어 {n}개를 다시 연결했습니다.", n),
                        },
                    );
                }
                d.candidates.clear();
                d.candidate = None;
                d.message.clear();
            }
        }
        self.link_draft = Some(d);
    }

    /// 진행 중인 후보 견주기를 멈추고 버린다.
    fn cancel_link_job(&mut self) {
        if let Some(job) = self.link_job.take() {
            job.cancel.store(true, Ordering::Release);
            let _ = job.thread.join();
        }
    }

    /// 창을 닫을 때.
    pub(super) fn stop_link_media(&mut self) {
        self.link_draft = None;
        self.cancel_link_job();
    }

    /// 오프라인으로 만들 항목: 프로젝트 패널에서 고른 파일 항목 가운데 오프라인이 아닌 것.
    pub(super) fn make_offline_targets(&self) -> Vec<AssetId> {
        let chosen: Vec<AssetId> = if self.chosen_assets.is_empty() {
            self.chosen_item().into_iter().collect()
        } else {
            self.chosen_assets.clone()
        };
        chosen
            .into_iter()
            .filter(|id| self.project.asset(*id).is_some_and(|a| a.has_file() && !a.offline))
            .collect()
    }

    pub(super) fn open_make_offline(&mut self) {
        let items = self.make_offline_targets();
        if !items.is_empty() {
            self.offline_draft = Some(OfflineDraft { items, delete: false });
        }
    }

    pub(super) fn make_offline_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut d) = self.offline_draft.clone() else {
            return;
        };
        let mut done = None;
        let frame = egui::Frame::popup(&ctx.global_style()).inner_margin(egui::Margin::same(18));
        let modal = egui::Modal::new(egui::Id::unique("make-offline"))
            .frame(frame)
            .show(ctx, |ui| {
                ui.set_width(400.0);
                ui.label(
                    RichText::new(t!("오프라인으로 만들기"))
                        .font(theme::semibold(14.0))
                        .color(theme::text()),
                );
                ui.add_space(8.0);
                ui.label(tf!(
                    "선택한 클립 {n}개를 오프라인으로 만듭니다. 다시 연결할 때까지 오프라인 슬레이트가 표시됩니다.",
                    n = d.items.len()
                ));
                ui.add_space(6.0);
                ui.radio_value(&mut d.delete, false, t!("미디어 파일을 디스크에 유지"));
                ui.radio_value(&mut d.delete, true, t!("미디어 파일 삭제"));
                done = super::tracks_dialog::buttons(ui, true);
            });
        if ctx.input(|i| i.key_pressed(Key::Enter)) {
            done = Some(true);
        }
        if modal.should_close() {
            done = Some(false);
        }
        match done {
            Some(true) => {
                self.offline_draft = None;
                self.make_offline(d);
            }
            Some(false) => self.offline_draft = None,
            None => self.offline_draft = Some(d),
        }
    }

    /// 항목들을 오프라인으로 만들고, 고르면 그 미디어 파일을 지운다(가져올 때 적은 지문과 같은 파일만).
    fn make_offline(&mut self, d: OfflineDraft) {
        // 이미지 시퀀스는 지우지 않는다(FilmCraft는 첫 장만 지워 시퀀스가 깨진다).
        let files: Vec<(PathBuf, Option<relink::MediaIdentity>)> = d
            .items
            .iter()
            .filter_map(|id| self.project.asset(*id))
            .map(|a| {
                (
                    a.info.path.clone(),
                    a.info.identity.filter(|_| a.info.image_sequence.is_none()),
                )
            })
            .collect();
        if !self.applied(EditCommand::MakeOffline { items: d.items.clone() }, false) {
            return;
        }
        let mut text = tf!("항목 {n}개를 오프라인으로 만들었습니다.", n = d.items.len());
        if d.delete {
            let (mut deleted, mut kept, mut busy) = (0, 0, 0);
            let mut seen: Vec<&Path> = Vec::new();
            for (path, identity) in &files {
                if seen.contains(&path.as_path()) {
                    continue;
                }
                seen.push(path);
                if !deletable(path, *identity) {
                    kept += 1;
                    continue;
                }
                // 미리보기나 썸네일을 읽던 FFmpeg가 아직 쥐고 있을 수 있다(Windows).
                match super::in_use::retry(|| std::fs::remove_file(path)) {
                    Ok(()) => deleted += 1,
                    Err(e) if super::in_use::is_in_use(&e) => busy += 1,
                    Err(_) => kept += 1,
                }
            }
            if deleted > 0 {
                text.push_str(&tf!(" 미디어 파일 {deleted}개를 지웠습니다.", deleted));
            }
            if kept > 0 {
                text.push_str(&tf!(
                    " {kept}개는 가져온 파일과 같은지 확인할 수 없거나 이미지 시퀀스라 지우지 않았습니다.",
                    kept
                ));
            }
            if busy > 0 {
                text.push_str(&tf!(" {busy}개는 다른 프로그램이 쓰고 있어 지우지 못했습니다.", busy));
            }
        }
        self.say(MessageKind::Success, text);
    }
}

/// 오프라인으로 만들며 지워도 되는 파일: 가져올 수 있는 형식의 보통 파일(링크가 아닌 것)이고, 가져올 때 적은
/// 지문과 같은 것(FilmCraft `deletable_media`와 같다).
fn deletable(path: &Path, identity: Option<relink::MediaIdentity>) -> bool {
    super::openable(path)
        && std::fs::symlink_metadata(path).is_ok_and(|m| m.is_file())
        && identity.is_some_and(|want| relink::identity_of(path).is_ok_and(|have| have == want))
}
