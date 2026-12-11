//! 클립 ▸ 장면 편집 감지…(FilmCraft `crates/ui-egui/src/panels/menu_dialogs.rs`와 `crates/engine/src/scene_detect.rs`).
//!
//! 고른 비디오 트랙 클립들의 장면이 바뀌는 곳을 작업 스레드에서 찾고([`katarina_media::scene`]), 끝나면 고른 일을
//! 한 번의 편집으로 한다: 감지된 각 컷 지점에서 자르기(기본), 하위 클립 빈 만들기, 클립 마커 만들기. 분석하는 동안
//! 상태 표시줄에 진행과 취소 단추가 보이고, 취소하면 아무것도 바뀌지 않는다.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::thread::{self, JoinHandle};

use eframe::egui::{self, Key, RichText};
use katarina_core::{AssetId, ClipId, EditCommand, SeqFrame, TrackKind};
use katarina_i18n::{t, tf};
use katarina_media::scene::{SceneError, SceneOptions};

use super::{KatarinaApp, MessageKind};
use crate::theme;

/// 대화상자의 입력(FilmCraft의 기본값).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct SceneDraft {
    cuts: bool,
    subclips: bool,
    markers: bool,
    sensitivity: f32,
}

impl Default for SceneDraft {
    fn default() -> Self {
        Self {
            cuts: true,
            subclips: false,
            markers: false,
            sensitivity: 50.0,
        }
    }
}

/// 클립마다 새 장면이 시작하는 시퀀스 프레임들.
type Scenes = Vec<(ClipId, Vec<SeqFrame>)>;

/// 분석 중인 장면 편집 감지.
pub(super) struct SceneJob {
    result: Receiver<Result<Scenes, SceneError>>,
    cancel: Arc<AtomicBool>,
    thread: JoinHandle<()>,
    sequence: AssetId,
    draft: SceneDraft,
}

impl KatarinaApp {
    /// 장면 편집 감지가 분석할 클립: 고른 클립 가운데 비디오 트랙의 그래픽이 아닌 것.
    pub(super) fn scene_clips(&self) -> Vec<katarina_core::Clip> {
        let Some(seq) = self.project.sequence() else {
            return Vec::new();
        };
        self.project
            .selection()
            .iter()
            .filter_map(|id| seq.clip(*id))
            .filter(|(t, c)| t.kind == TrackKind::Video && c.graphic.is_none())
            .map(|(_, c)| c.clone())
            .collect()
    }

    pub(super) fn open_scene_detection(&mut self) {
        if !self.scene_clips().is_empty() {
            self.scene_draft = Some(SceneDraft::default());
        }
    }

    pub(super) fn scene_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.scene_draft else { return };
        let mut done = None;
        let frame = egui::Frame::popup(&ctx.global_style()).inner_margin(egui::Margin::same(18));
        let modal = egui::Modal::new(egui::Id::unique("scene-edit-detection"))
            .frame(frame)
            .show(ctx, |ui| {
                ui.set_width(380.0);
                ui.label(
                    RichText::new(t!("장면 편집 감지"))
                        .font(theme::semibold(14.0))
                        .color(theme::text()),
                );
                ui.add_space(8.0);
                ui.checkbox(&mut draft.cuts, t!("감지된 각 컷 지점에서 자르기"));
                ui.checkbox(&mut draft.subclips, t!("감지된 각 컷 지점으로 하위 클립 빈 만들기"));
                ui.checkbox(&mut draft.markers, t!("감지된 각 컷 지점에 클립 마커 만들기"));
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.label(t!("감도:"));
                    let r = ui.add(egui::Slider::new(&mut draft.sensitivity, 0.0..=100.0));
                    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Slider, true, t!("감도")));
                });
                done = super::tracks_dialog::buttons(ui, draft.cuts || draft.subclips || draft.markers);
            });
        if ctx.input(|i| i.key_pressed(Key::Enter)) && (draft.cuts || draft.subclips || draft.markers) {
            done = Some(true);
        }
        if modal.should_close() {
            done = Some(false);
        }
        match done {
            Some(true) => {
                self.scene_draft = None;
                self.start_scene_detection(draft);
            }
            Some(false) => self.scene_draft = None,
            None => self.scene_draft = Some(draft),
        }
    }

    /// 작업 스레드에서 고른 클립들을 분석한다. 끝나면 [`Self::pump_scene_detection`]이 적용한다.
    fn start_scene_detection(&mut self, draft: SceneDraft) {
        let Ok(tools) = self.tools.clone() else {
            self.say(
                MessageKind::Error,
                t!("FFmpeg를 찾지 못해 장면 편집 감지를 할 수 없습니다."),
            );
            return;
        };
        if self.scene_job.is_some() {
            self.say(MessageKind::Info, t!("장면 편집 감지가 이미 진행 중입니다."));
            return;
        }
        let clips = self.scene_clips();
        let Some(sequence) = self.project.sequence().map(|s| s.id()) else {
            return;
        };
        let plan = match self.project.render_plan() {
            Ok(plan) => plan,
            Err(error) => {
                log::warn!("could not plan the sequence for scene edit detection: {error:?}");
                self.say(
                    MessageKind::Error,
                    t!("시퀀스를 읽지 못해 장면 편집 감지를 시작하지 못했습니다."),
                );
                return;
            }
        };
        let options = SceneOptions {
            sensitivity: draft.sensitivity,
            ..SceneOptions::default()
        };
        let (tx, rx) = mpsc::channel();
        let ctx = self.ctx.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = cancel.clone();
        let thread = thread::spawn(move || {
            let stop = || worker_cancel.load(Ordering::Acquire);
            let result = clips
                .iter()
                .map(|clip| {
                    let cuts = katarina_media::scene::detect(&tools, &plan, clip, options, &stop)?;
                    Ok((clip.id, cuts.into_iter().map(|i| SeqFrame(clip.start.0 + i)).collect()))
                })
                .collect();
            let _ = tx.send(result);
            ctx.request_repaint();
        });
        self.scene_job = Some(SceneJob {
            result: rx,
            cancel,
            thread,
            sequence,
            draft,
        });
    }

    /// 끝난 장면 편집 감지: 찾은 컷 지점으로 고른 일을 한다(한 번의 편집).
    pub(super) fn pump_scene_detection(&mut self) {
        let Some(result) = self.scene_job.as_ref().and_then(|j| j.result.try_recv().ok()) else {
            return;
        };
        let Some(job) = self.scene_job.take() else { return };
        let _ = job.thread.join();
        match result {
            Ok(scenes) => {
                let found: usize = scenes.iter().map(|(_, at)| at.len()).sum();
                if found == 0 {
                    self.say(MessageKind::Info, t!("장면 편집 감지에서 컷 지점을 찾지 못했습니다."));
                } else if self.project.sequence().map(|s| s.id()) != Some(job.sequence) {
                    self.say(
                        MessageKind::Error,
                        t!("분석한 시퀀스가 열려 있지 않아 장면 편집 감지를 적용하지 않았습니다."),
                    );
                } else {
                    let steps = self.project.history().len();
                    self.edit(EditCommand::SceneEditDetection {
                        scenes,
                        cuts: job.draft.cuts,
                        subclips: job.draft.subclips,
                        markers: job.draft.markers,
                    });
                    if self.project.history().len() != steps {
                        self.say(MessageKind::Success, tf!("장면 편집 감지: 컷 지점 {found}개", found));
                    }
                }
            }
            Err(SceneError::Stopped) => self.say(
                MessageKind::Info,
                t!("장면 편집 감지를 취소했습니다. 아무것도 바뀌지 않았습니다."),
            ),
            Err(SceneError::Read(error)) => {
                log::warn!("could not read a clip for scene edit detection: {error}");
                self.say(
                    MessageKind::Error,
                    t!("클립을 읽지 못해 장면 편집 감지를 끝내지 못했습니다."),
                );
            }
        }
    }

    /// 진행 중인 장면 편집 감지를 멈춘다(결과는 [`Self::pump_scene_detection`]이 받는다).
    pub(super) fn cancel_scene_detection(&mut self) {
        if let Some(job) = &self.scene_job {
            job.cancel.store(true, Ordering::Release);
        }
    }

    /// 창을 닫을 때: 장면 편집 감지를 멈추고 FFmpeg가 끝날 때까지 기다린다.
    pub(super) fn stop_scene_detection(&mut self) {
        if let Some(job) = self.scene_job.take() {
            job.cancel.store(true, Ordering::Release);
            let _ = job.thread.join();
        }
    }

    /// 상태 표시줄에 보일 진행 중인 장면 편집 감지.
    pub(super) fn scene_detecting(&self) -> bool {
        self.scene_job.is_some()
    }
}
