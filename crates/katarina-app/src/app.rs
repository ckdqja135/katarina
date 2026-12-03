//! 앱 상태와 화면 구성.
//!
//! 편집 규칙은 `katarina_core::Project`가, 재생은 `katarina_media::Player`가,
//! 내보내기는 `katarina_export::ExportJob`이 맡는다. 여기서는 입력을 그들에게
//! 전달하고 결과를 그린다.
//!
//! **재생 중 편집 정책**: 편집(분할·삭제)과 재생 헤드 이동, 가져오기·내보내기
//! 대화상자는 모두 재생을 먼저 멈춘 뒤 실행한다.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::thread::{self, JoinHandle};

use eframe::egui::{
    self, Align, Color32, Key, Layout, Modifiers, Rect, RichText, Sense, TextureHandle, TextureOptions, Ui, pos2, vec2,
};
use katarina_core::{ClipId, EditCommand, MediaInfo, Project, SeqFrame};
use katarina_export::{ExportJob, ExportSettings, ExportStatus};
use katarina_media::{
    AudioBackend, AudioStatus, FfmpegTools, Player, ProbeError, Snapshot, ToolError, VideoFrame, probe_cancellable,
};

use crate::text;
use crate::theme;
use crate::timeline::{self, TimelineEvent, TimelineView};
use crate::update;

/// 가져올 파일을 사용자가 고른다.
pub type PickImport = Box<dyn FnMut() -> Option<PathBuf>>;
/// 저장할 위치를 사용자가 고른다. 인자는 제안하는 폴더와 파일 이름.
pub type PickExport = Box<dyn FnMut(&Path, &str) -> Option<PathBuf>>;
/// 새 버전이 있으면 그 태그를 돌려준다. 시작할 때 작업 스레드에서 한 번 부른다.
/// 인자가 켜지면 하던 일을 멈추고 돌아와야 한다.
pub type CheckUpdate = fn(&AtomicBool) -> Option<String>;

/// 앱이 바깥 세계에 의존하는 부분. 테스트에서는 대화상자, 오디오 장치, 업데이트 확인을 대체한다.
pub struct Services {
    pub pick_import: PickImport,
    pub pick_export: PickExport,
    pub audio: AudioBackend,
    pub export: ExportSettings,
    pub check_update: CheckUpdate,
}

impl Services {
    /// 운영체제의 파일 대화상자와 기본 오디오 장치.
    pub fn native() -> Self {
        Self {
            pick_import: Box::new(|| {
                rfd::FileDialog::new()
                    .set_title("영상 가져오기")
                    .add_filter("MP4 영상", &["mp4", "m4v", "mov"])
                    .pick_file()
            }),
            pick_export: Box::new(|folder, name| {
                rfd::FileDialog::new()
                    .set_title("MP4 내보내기")
                    .add_filter("MP4 영상", &["mp4"])
                    .set_directory(folder)
                    .set_file_name(name)
                    .save_file()
            }),
            audio: AudioBackend::Device,
            export: ExportSettings::default(),
            check_update: update::check,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MessageKind {
    Info,
    Success,
    Error,
}

/// 화면 위쪽에 띄우는 알림.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Message {
    pub kind: MessageKind,
    pub text: String,
}

/// 화면에서 일어난 일. 그리는 동안 모아 두었다가 그린 뒤에 처리한다.
enum Action {
    Import,
    Export,
    CancelImport,
    CancelExport,
    TogglePlay,
    Seek(SeqFrame),
    Step(i64),
    Select(Option<ClipId>),
    Split,
    Delete,
    DismissMessage,
    RetryTools,
    Replace(bool),
}

/// 진행 중인 영상 확인(ffprobe) 작업.
struct Import {
    result: Receiver<Result<MediaInfo, ProbeError>>,
    /// 켜면 작업 스레드가 ffprobe를 종료시키고 끝난다.
    cancel: Arc<AtomicBool>,
    thread: JoinHandle<()>,
}

/// 진행 중인 새 버전 확인.
struct UpdateCheck {
    result: Receiver<Option<String>>,
    cancel: Arc<AtomicBool>,
    thread: JoinHandle<()>,
}

pub struct KatarinaApp {
    services: Services,
    ctx: egui::Context,
    project: Project,
    tools: Result<FfmpegTools, ToolError>,
    /// 인코더 확인 결과. 아직 확인 중이면 `None`.
    encoders: Option<Result<(), ToolError>>,
    encoder_check: Option<Receiver<Result<(), ToolError>>>,
    player: Option<Player>,
    snapshot: Option<Snapshot>,
    texture: Option<TextureHandle>,
    /// 지금 텍스처에 올라가 있는 프레임.
    shown: Option<Arc<VideoFrame>>,
    importing: Option<Import>,
    /// 검사는 통과했고, 현재 편집을 대체해도 되는지 확인을 기다리는 영상.
    pending_replace: Option<MediaInfo>,
    export: Option<ExportJob>,
    message: Option<Message>,
    timeline: TimelineView,
    update_check: Option<UpdateCheck>,
    /// 받을 수 있는 새 버전의 태그.
    new_version: Option<String>,
}

impl KatarinaApp {
    pub fn new(cc: &eframe::CreationContext<'_>, services: Services) -> Self {
        theme::apply(&cc.egui_ctx);
        let update_check = {
            let (tx, rx) = mpsc::channel();
            let cancel = Arc::new(AtomicBool::new(false));
            let (check, worker_cancel, ctx) = (services.check_update, cancel.clone(), cc.egui_ctx.clone());
            let thread = thread::spawn(move || {
                let _ = tx.send(check(&worker_cancel));
                ctx.request_repaint();
            });
            UpdateCheck {
                result: rx,
                cancel,
                thread,
            }
        };
        let mut app = Self {
            services,
            ctx: cc.egui_ctx.clone(),
            project: Project::new(),
            tools: Err(ToolError::NotFound { tool: "ffmpeg" }),
            encoders: None,
            encoder_check: None,
            player: None,
            snapshot: None,
            texture: None,
            shown: None,
            importing: None,
            pending_replace: None,
            export: None,
            message: None,
            timeline: TimelineView::default(),
            update_check: Some(update_check),
            new_version: None,
        };
        app.find_tools();
        app
    }

    pub fn project(&self) -> &Project {
        &self.project
    }

    /// 이번 프레임에 읽은 플레이어 상태.
    pub fn player_snapshot(&self) -> Option<&Snapshot> {
        self.snapshot.as_ref()
    }

    pub fn message(&self) -> Option<&Message> {
        self.message.as_ref()
    }

    pub fn is_exporting(&self) -> bool {
        self.export.is_some()
    }

    pub fn is_importing(&self) -> bool {
        self.importing.is_some()
    }

    pub fn timeline(&self) -> &TimelineView {
        &self.timeline
    }

    /// FFmpeg를 찾고, 찾았으면 플레이어를 띄우고 인코더를 확인한다.
    fn find_tools(&mut self) {
        self.tools = FfmpegTools::locate();
        self.encoders = None;
        self.encoder_check = None;
        self.player = None;
        let Ok(tools) = self.tools.clone() else { return };

        let ctx = self.ctx.clone();
        let player = Player::new(tools.clone(), self.services.audio.clone(), move || {
            ctx.request_repaint()
        });
        player.set_plan(self.project.render_plan().map(Arc::new), self.project.playhead());
        self.player = Some(player);

        // ffmpeg를 한 번 실행하므로 UI 스레드 밖에서 한다.
        let (tx, rx) = mpsc::channel();
        let ctx = self.ctx.clone();
        thread::spawn(move || {
            let _ = tx.send(tools.check_encoders());
            ctx.request_repaint();
        });
        self.encoder_check = Some(rx);
    }

    fn can_export(&self) -> bool {
        self.project.can_export()
            && self.export.is_none()
            && self.tools.is_ok()
            && matches!(self.encoders, Some(Ok(())))
    }

    fn playing(&self) -> bool {
        self.snapshot.as_ref().is_some_and(|s| s.playing)
    }

    fn say(&mut self, kind: MessageKind, text: impl Into<String>) {
        self.message = Some(Message {
            kind,
            text: text.into(),
        });
        // 알림 줄이 생기면 패널 배치가 바뀐다. 다음 프레임에 바로 다시 그린다.
        self.ctx.request_repaint();
    }

    /// 백그라운드 작업의 결과를 받고, 플레이어 상태를 읽어 화면에 반영한다. 기다리지 않는다.
    fn pump(&mut self) {
        if let Some(result) = self.encoder_check.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.encoder_check = None;
            self.encoders = Some(result);
        }

        if let Some(result) = self
            .update_check
            .as_ref()
            .and_then(|check| check.result.try_recv().ok())
        {
            self.update_check = None;
            self.new_version = result;
        }

        if let Some(result) = self.importing.as_ref().and_then(|import| import.result.try_recv().ok()) {
            self.importing = None;
            match result {
                Err(ProbeError::Cancelled) => {}
                // 실패하면 기존 시퀀스는 그대로 둔다.
                Err(error) => self.say(MessageKind::Error, text::probe_error(&error)),
                Ok(info) if self.project.sequence().is_some() => self.pending_replace = Some(info),
                Ok(info) => self.load(info),
            }
        }

        if let Some(status) = self
            .export
            .as_ref()
            .map(ExportJob::status)
            .filter(|s| !matches!(s, ExportStatus::Running { .. }))
        {
            self.export = None;
            match status {
                ExportStatus::Succeeded(path) => {
                    self.say(MessageKind::Success, format!("내보내기 완료: {}", path.display()))
                }
                ExportStatus::Failed(error) => self.say(MessageKind::Error, text::export_error(&error)),
                ExportStatus::Cancelled => self.say(
                    MessageKind::Info,
                    "내보내기를 취소했습니다. 파일은 만들어지지 않았습니다.",
                ),
                ExportStatus::Running { .. } => unreachable!("filtered above"),
            }
        }

        self.snapshot = self.player.as_ref().map(Player::poll);
        if let Some(snapshot) = &self.snapshot {
            self.project.set_playhead(snapshot.position);
            match &snapshot.frame {
                None => {
                    self.texture = None;
                    self.shown = None;
                }
                Some(frame) if self.shown.as_ref().is_some_and(|shown| Arc::ptr_eq(shown, frame)) => {}
                Some(frame) => {
                    // 알파가 항상 255라 미리 곱한 값과 같다. 변환 없이 그대로 올린다.
                    let image = egui::ColorImage::from_rgba_premultiplied(
                        [frame.width as usize, frame.height as usize],
                        &frame.rgba,
                    );
                    match &mut self.texture {
                        Some(texture) => texture.set(image, TextureOptions::LINEAR),
                        None => self.texture = Some(self.ctx.load_texture("preview", image, TextureOptions::LINEAR)),
                    }
                    self.shown = Some(frame.clone());
                }
            }
            if snapshot.playing {
                self.ctx.request_repaint();
            }
        }
    }

    /// 검사에 통과한 영상으로 프로젝트를 새로 시작한다.
    fn load(&mut self, info: MediaInfo) {
        self.project.load_media(info);
        self.timeline.fit();
        self.message = None;
        self.sync_player();
    }

    /// 편집 결과를 플레이어에 알린다.
    fn sync_player(&mut self) {
        if let Some(player) = &self.player {
            player.set_plan(self.project.render_plan().map(Arc::new), self.project.playhead());
        }
    }

    fn pause(&mut self) {
        if self.playing()
            && let Some(player) = &self.player
        {
            player.pause();
            self.project.set_playhead(player.poll().position);
        }
    }

    /// 재생을 멈추고 재생 헤드를 옮긴다.
    fn seek(&mut self, to: SeqFrame) {
        self.pause();
        let before = self.project.playhead();
        self.project.set_playhead(to);
        if self.project.playhead() != before
            && let Some(player) = &self.player
        {
            player.seek(self.project.playhead());
        }
    }

    /// 재생을 멈추고 편집 명령을 실행한다.
    fn edit(&mut self, command: EditCommand) {
        self.pause();
        if self.project.apply(command).is_ok() {
            self.sync_player();
        }
    }

    fn start_import(&mut self) {
        let Ok(tools) = self.tools.clone() else { return };
        if self.importing.is_some() {
            return;
        }
        self.pause();
        let Some(path) = (self.services.pick_import)() else {
            return;
        };
        let (tx, result) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let (ctx, worker_cancel) = (self.ctx.clone(), cancel.clone());
        let thread = thread::spawn(move || {
            let _ = tx.send(probe_cancellable(&tools, &path, &worker_cancel));
            ctx.request_repaint();
        });
        self.importing = Some(Import { result, cancel, thread });
    }

    /// 영상 확인을 그만둔다. 작업 스레드가 ffprobe를 종료시키며, 기다리지 않고 바로 다음 가져오기를 받을 수 있다.
    fn cancel_import(&mut self) {
        if let Some(import) = self.importing.take() {
            import.cancel.store(true, Ordering::Release);
        }
    }

    fn start_export(&mut self) {
        if !self.can_export() {
            return;
        }
        let (Ok(tools), Some(plan)) = (self.tools.clone(), self.project.render_plan()) else {
            return;
        };
        self.pause();
        let source = &plan.assets[0].info.path;
        let folder = source.parent().unwrap_or(Path::new(".")).to_path_buf();
        let stem = source.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let Some(mut destination) = (self.services.pick_export)(&folder, &suggested_name(&folder, &stem)) else {
            return;
        };
        if destination.extension().is_none_or(|e| !e.eq_ignore_ascii_case("mp4")) {
            destination.as_mut_os_string().push(".mp4");
        }
        let ctx = self.ctx.clone();
        match ExportJob::start(&tools, plan, &destination, &self.services.export, move || {
            ctx.request_repaint()
        }) {
            Ok(job) => {
                self.export = Some(job);
                self.message = None;
            }
            Err(error) => self.say(MessageKind::Error, text::export_error(&error)),
        }
    }

    fn apply(&mut self, action: Action) {
        match action {
            Action::Import => self.start_import(),
            Action::Export => self.start_export(),
            Action::CancelImport => self.cancel_import(),
            Action::CancelExport => {
                if let Some(job) = &self.export {
                    job.cancel();
                }
            }
            Action::TogglePlay => {
                if let Some(player) = &self.player {
                    if self.playing() { player.pause() } else { player.play() }
                }
            }
            Action::Seek(to) => self.seek(to),
            Action::Step(delta) => self.seek(SeqFrame(self.project.playhead().0 + delta)),
            Action::Select(clip) => self.project.select(clip),
            Action::Split => self.edit(EditCommand::Split {
                at: self.project.playhead(),
            }),
            Action::Delete => {
                if let Some(clip) = self.project.selection() {
                    self.edit(EditCommand::RippleDelete { clip });
                }
            }
            Action::DismissMessage => self.message = None,
            Action::RetryTools => self.find_tools(),
            Action::Replace(accepted) => {
                if let Some(info) = self.pending_replace.take().filter(|_| accepted) {
                    self.load(info);
                }
            }
        }
    }

    fn shortcuts(&self, ui: &Ui, actions: &mut Vec<Action>) {
        if self.pending_replace.is_some() {
            return;
        }
        let second = self
            .project
            .sequence()
            .map_or(30, |s| s.output().frame_rate.as_f64().round() as i64);
        ui.input_mut(|input| {
            let mut pressed = |modifiers: Modifiers, key: Key| input.consume_key(modifiers, key);
            if pressed(Modifiers::COMMAND, Key::O) {
                actions.push(Action::Import);
            }
            if pressed(Modifiers::COMMAND, Key::E) {
                actions.push(Action::Export);
            }
            if pressed(Modifiers::NONE, Key::Space) {
                actions.push(Action::TogglePlay);
            }
            if pressed(Modifiers::NONE, Key::S) {
                actions.push(Action::Split);
            }
            if pressed(Modifiers::NONE, Key::Delete) || pressed(Modifiers::NONE, Key::Backspace) {
                actions.push(Action::Delete);
            }
            if pressed(Modifiers::NONE, Key::Escape) {
                actions.push(Action::Select(None));
            }
            for (modifiers, key, delta) in [
                (Modifiers::NONE, Key::ArrowLeft, -1),
                (Modifiers::NONE, Key::ArrowRight, 1),
                (Modifiers::SHIFT, Key::ArrowLeft, -second),
                (Modifiers::SHIFT, Key::ArrowRight, second),
            ] {
                if pressed(modifiers, key) {
                    actions.push(Action::Step(delta));
                }
            }
            if pressed(Modifiers::NONE, Key::Home) {
                actions.push(Action::Seek(SeqFrame(0)));
            }
            if pressed(Modifiers::NONE, Key::End) {
                actions.push(Action::Seek(SeqFrame(i64::MAX)));
            }
        });
    }

    fn top_bar(&self, ui: &mut Ui, actions: &mut Vec<Action>) {
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new("Katarina").strong().color(theme::ROSE));
            ui.add_space(6.0);
            let can_import = self.tools.is_ok() && self.importing.is_none();
            if ui
                .add_enabled(can_import, egui::Button::new("가져오기"))
                .on_hover_text("영상 가져오기 (Ctrl/⌘+O)")
                .clicked()
            {
                actions.push(Action::Import);
            }
            let export = ui.add_enabled(self.can_export(), egui::Button::new("MP4 내보내기"));
            if export
                .on_hover_text("편집 결과를 H.264 MP4로 저장 (Ctrl/⌘+E)")
                .clicked()
            {
                actions.push(Action::Export);
            }
            if self.importing.is_some() {
                ui.spinner();
                ui.label("영상 확인 중…");
                if ui.button("가져오기 취소").clicked() {
                    actions.push(Action::CancelImport);
                }
            }
            if let Some(ExportStatus::Running { progress }) = self.export.as_ref().map(ExportJob::status) {
                ui.add_space(8.0);
                ui.label("내보내는 중");
                ui.add(egui::ProgressBar::new(progress).desired_width(220.0).show_percentage());
                if ui.button("취소").clicked() {
                    actions.push(Action::CancelExport);
                }
            }
            if let Some(tag) = &self.new_version {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.hyperlink_to("받기", update::DOWNLOAD_PAGE);
                    ui.label(format!("새 버전({tag})이 나왔습니다."));
                });
            }
        });

        match (&self.tools, &self.encoders) {
            (Err(error), _) => {
                ui.horizontal_wrapped(|ui| {
                    ui.colored_label(
                        theme::WARNING,
                        format!("{} 영상을 가져오거나 내보낼 수 없습니다.", text::tool_error(error)),
                    );
                    ui.label(text::ffmpeg_install_hint());
                    if ui.button("다시 확인").clicked() {
                        actions.push(Action::RetryTools);
                    }
                });
            }
            (Ok(_), Some(Err(error))) => {
                ui.colored_label(theme::WARNING, text::tool_error(error));
            }
            _ => {}
        }

        if let Some(message) = &self.message {
            let color = match message.kind {
                MessageKind::Info => theme::TEXT_DIM,
                MessageKind::Success => theme::SUCCESS,
                MessageKind::Error => theme::ERROR,
            };
            // 경로처럼 줄바꿈할 수 없는 긴 문구는 잘라서 보여 주고, 전체는 마우스를 올리면 보인다.
            egui::Sides::new().shrink_left().truncate().show(
                ui,
                |ui| {
                    ui.colored_label(color, &message.text).on_hover_text(&message.text);
                },
                |ui| {
                    if ui.small_button("닫기").clicked() {
                        actions.push(Action::DismissMessage);
                    }
                },
            );
        }
        ui.add_space(4.0);
    }

    fn source_panel(&self, ui: &mut Ui, actions: &mut Vec<Action>) {
        ui.add_space(8.0);
        ui.label(RichText::new("소스").strong());
        ui.separator();
        let Some(asset) = self.project.assets().first() else {
            ui.add_space(12.0);
            ui.label(RichText::new("영상 가져오기").size(17.0).strong());
            ui.add_space(4.0);
            ui.label(RichText::new("MP4(H.264 · AAC) 영상 한 개를 불러와 편집을 시작하세요.").color(theme::TEXT_DIM));
            ui.add_space(8.0);
            if ui
                .add_enabled(
                    self.tools.is_ok() && self.importing.is_none(),
                    egui::Button::new("영상 가져오기…"),
                )
                .clicked()
            {
                actions.push(Action::Import);
            }
            return;
        };

        let info = &asset.info;
        let rate = info.frame_rate;
        ui.label(RichText::new(info.path.file_name().unwrap_or_default().to_string_lossy()).strong());
        if let Some(folder) = info.path.parent() {
            ui.label(
                RichText::new(folder.display().to_string())
                    .small()
                    .color(theme::TEXT_DIM),
            );
        }
        ui.add_space(6.0);
        let row = |ui: &mut Ui, name: &str, value: String| {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(name).color(theme::TEXT_DIM));
                ui.label(value);
            });
        };
        row(ui, "해상도", format!("{}×{}", info.video.width, info.video.height));
        row(ui, "프레임레이트", text::frame_rate(rate));
        row(
            ui,
            "길이",
            format!(
                "{} ({}프레임)",
                text::timecode(info.frame_count, rate),
                info.frame_count
            ),
        );
        row(
            ui,
            "영상",
            format!("{} · {}", info.video.codec.to_uppercase(), info.video.pix_fmt),
        );
        match &info.audio {
            Some(audio) => row(
                ui,
                "오디오",
                format!(
                    "{} · {}Hz · {}채널",
                    audio.codec.to_uppercase(),
                    audio.sample_rate,
                    audio.channels
                ),
            ),
            None => row(ui, "오디오", "없음".to_string()),
        }
        for notice in &info.notices {
            ui.add_space(4.0);
            ui.colored_label(theme::WARNING, text::notice(notice));
        }

        if let Some(sequence) = self.project.sequence() {
            ui.add_space(14.0);
            ui.label(RichText::new("시퀀스").strong());
            ui.separator();
            row(
                ui,
                "길이",
                format!(
                    "{} ({}프레임)",
                    text::timecode(sequence.duration(), rate),
                    sequence.duration()
                ),
            );
            row(ui, "클립", format!("{}개", sequence.clips().len()));
            if sequence.is_empty() {
                ui.add_space(4.0);
                ui.label(RichText::new("시퀀스가 비어 있습니다. 영상을 다시 가져오세요.").color(theme::TEXT_DIM));
            }
        }
    }

    fn preview(&self, ui: &mut Ui, actions: &mut Vec<Action>) {
        const TRANSPORT_HEIGHT: f32 = 44.0;
        let size = vec2(
            ui.available_width(),
            (ui.available_height() - TRANSPORT_HEIGHT).max(40.0),
        );
        let (area, _) = ui.allocate_exact_size(size, Sense::hover());
        ui.painter().rect_filled(area, 6.0, theme::PREVIEW_BACKDROP);
        match &self.texture {
            Some(texture) => {
                // 비율을 유지한 채 영역에 맞춘다.
                let image = texture.resolution_vec2();
                let scale = (area.width() / image.x).min(area.height() / image.y);
                let target = Rect::from_center_size(area.center(), image * scale);
                ui.painter().image(
                    texture.id(),
                    target,
                    Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                    Color32::WHITE,
                );
            }
            None => {
                let hint = if self.project.assets().is_empty() {
                    "영상을 가져오면 여기에 미리보기가 표시됩니다"
                } else {
                    "표시할 프레임이 없습니다"
                };
                ui.painter().text(
                    area.center(),
                    egui::Align2::CENTER_CENTER,
                    hint,
                    egui::FontId::proportional(15.0),
                    theme::TEXT_DIM,
                );
            }
        }
        if let Some(error) = self.snapshot.as_ref().and_then(|s| s.error.as_ref()) {
            let first_line = error.lines().next().unwrap_or_default();
            ui.painter().text(
                area.center_bottom() - vec2(0.0, 12.0),
                egui::Align2::CENTER_BOTTOM,
                format!("미리보기를 표시하지 못했습니다: {first_line}"),
                egui::FontId::proportional(13.0),
                theme::ERROR,
            );
        }

        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let has_content = self.project.duration() > 0 && self.player.is_some();
            let rate = self.project.sequence().map(|s| s.output().frame_rate);
            ui.add_enabled_ui(has_content, |ui| {
                if ui.button("|◀").on_hover_text("처음으로 (Home)").clicked() {
                    actions.push(Action::Seek(SeqFrame(0)));
                }
                if ui
                    .button("◀")
                    .on_hover_text("한 프레임 뒤로 (←, Shift+←는 1초)")
                    .clicked()
                {
                    actions.push(Action::Step(-1));
                }
                let label = if self.playing() { "‖ 정지" } else { "▶ 재생" };
                if ui
                    .add(egui::Button::new(label).min_size(vec2(84.0, 0.0)))
                    .on_hover_text("재생/정지 (Space)")
                    .clicked()
                {
                    actions.push(Action::TogglePlay);
                }
                if ui
                    .button("▶")
                    .on_hover_text("한 프레임 앞으로 (→, Shift+→는 1초)")
                    .clicked()
                {
                    actions.push(Action::Step(1));
                }
                if ui.button("▶|").on_hover_text("끝으로 (End)").clicked() {
                    actions.push(Action::Seek(SeqFrame(i64::MAX)));
                }
            });
            if let Some(rate) = rate {
                ui.add_space(8.0);
                let (at, total) = (self.project.playhead().0, self.project.duration());
                ui.label(
                    RichText::new(format!(
                        "{} / {}",
                        text::timecode(at, rate),
                        text::timecode(total, rate)
                    ))
                    .monospace()
                    .size(15.0),
                );
                ui.label(RichText::new(format!("프레임 {at} / {total}")).color(theme::TEXT_DIM));
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                match self.snapshot.as_ref().map(|s| &s.audio) {
                    Some(AudioStatus::Muted(_)) if has_content => {
                        ui.colored_label(theme::WARNING, "🔇 오디오 장치를 사용할 수 없어 소리 없이 재생합니다");
                    }
                    Some(AudioStatus::NoAudioTrack) if has_content => {
                        ui.label(RichText::new("오디오 없는 영상").color(theme::TEXT_DIM));
                    }
                    _ => {}
                }
            });
        });
    }

    fn timeline_panel(&mut self, ui: &mut Ui, actions: &mut Vec<Action>) {
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if ui
                .add_enabled(self.project.can_split(), egui::Button::new("분할"))
                .on_hover_text("재생 헤드 위치에서 클립 나누기 (S)")
                .clicked()
            {
                actions.push(Action::Split);
            }
            let delete = ui.add_enabled(self.project.can_delete(), egui::Button::new("삭제"));
            if delete
                .on_hover_text("선택한 클립을 지우고 뒤 클립을 당기기 (Delete)")
                .clicked()
            {
                actions.push(Action::Delete);
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .add_enabled(!self.timeline.is_fit(), egui::Button::new("전체 보기"))
                    .clicked()
                {
                    self.timeline.fit();
                }
                if ui.button("확대").on_hover_text("Ctrl/⌘+스크롤로도 확대·축소").clicked() {
                    self.timeline.zoom_in();
                }
                if ui
                    .add_enabled(!self.timeline.is_fit(), egui::Button::new("축소"))
                    .clicked()
                {
                    self.timeline.zoom_out();
                }
            });
        });
        ui.add_space(2.0);
        let playing = self.playing();
        let events = self.timeline.show(
            ui,
            self.project.sequence(),
            self.project.playhead(),
            self.project.selection(),
            playing,
        );
        actions.extend(events.into_iter().map(|event| match event {
            TimelineEvent::Seek(to) => Action::Seek(to),
            TimelineEvent::Select(clip) => Action::Select(clip),
        }));
    }

    fn replace_dialog(&self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        let Some(info) = &self.pending_replace else { return };
        let frame = egui::Frame::popup(&ctx.global_style()).inner_margin(egui::Margin::same(18));
        egui::Modal::new(egui::Id::unique("replace-project"))
            .frame(frame)
            .show(ctx, |ui| {
                ui.set_width(380.0);
                ui.label(RichText::new("새 영상으로 바꿀까요?").size(16.0).strong());
                ui.add_space(6.0);
                ui.label(format!(
                    "‘{}’을(를) 가져오면 지금 편집 중인 내용이 사라집니다. 이 버전은 영상 한 개만 편집할 수 있습니다.",
                    info.path.file_name().unwrap_or_default().to_string_lossy()
                ));
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if ui.button("바꾸기").clicked() {
                        actions.push(Action::Replace(true));
                    }
                    if ui.button("취소").clicked() {
                        actions.push(Action::Replace(false));
                    }
                });
            });
    }
}

impl eframe::App for KatarinaApp {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        self.pump();
        let mut actions = Vec::new();
        self.shortcuts(ui, &mut actions);
        // 패널 높이가 바뀌는 프레임에 패널 사이가 잠깐 비어도 배경색이 보이게 한다.
        ui.painter().rect_filled(ui.max_rect(), 0.0, theme::PANEL);

        let frame = |fill: Color32| {
            egui::Frame::new()
                .fill(fill)
                .inner_margin(egui::Margin::symmetric(12, 4))
        };
        egui::Panel::top("top-bar")
            .frame(frame(theme::PANEL))
            .show(ui, |ui| self.top_bar(ui, &mut actions));
        egui::Panel::bottom("timeline")
            .frame(frame(theme::PANEL))
            .exact_size(timeline::HEIGHT + 64.0)
            .show(ui, |ui| self.timeline_panel(ui, &mut actions));
        egui::Panel::left("source")
            .frame(frame(theme::PANEL))
            .exact_size(270.0)
            .show(ui, |ui| self.source_panel(ui, &mut actions));
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(theme::WINDOW)
                    .inner_margin(egui::Margin::same(12)),
            )
            .show(ui, |ui| self.preview(ui, &mut actions));
        self.replace_dialog(ui.ctx(), &mut actions);

        for action in actions {
            self.apply(action);
        }
    }

    /// 창을 닫을 때 진행 중인 작업을 취소하고 이 앱이 띄운 프로세스를 정리한다.
    fn on_exit(&mut self) {
        if let Some(import) = self.importing.take() {
            // ffprobe가 종료·회수될 때까지 기다린다(수 밀리초).
            import.cancel.store(true, Ordering::Release);
            let _ = import.thread.join();
        }
        if let Some(check) = self.update_check.take() {
            // 응답을 기다리는 curl이 있으면 종료·회수된다.
            check.cancel.store(true, Ordering::Release);
            let _ = check.thread.join();
        }
        self.export = None;
        self.player = None;
    }
}

/// 폴더에 아직 없는 내보내기 파일 이름을 제안한다.
fn suggested_name(folder: &Path, stem: &str) -> String {
    let first = format!("{stem} 편집.mp4");
    if !folder.join(&first).exists() {
        return first;
    }
    (2..)
        .map(|n| format!("{stem} 편집 {n}.mp4"))
        .find(|name| !folder.join(name).exists())
        .expect("some name is free")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suggested_export_name_avoids_existing_files() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        assert_eq!(suggested_name(dir, "여행 영상"), "여행 영상 편집.mp4");
        std::fs::write(dir.join("여행 영상 편집.mp4"), b"").unwrap();
        assert_eq!(suggested_name(dir, "여행 영상"), "여행 영상 편집 2.mp4");
        std::fs::write(dir.join("여행 영상 편집 2.mp4"), b"").unwrap();
        assert_eq!(suggested_name(dir, "여행 영상"), "여행 영상 편집 3.mp4");
    }
}
