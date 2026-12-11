//! 시퀀스 ▸ 믹스 트랙 정규화…(FilmCraft `crates/engine/src/sequence_extras.rs`의 `normalize_mix`와
//! `crates/ui-egui/src/panels/menu_dialogs.rs`의 대화상자).
//!
//! 목표(dB, −96–24, 처음 0, 앱을 끌 때까지 기억한다)를 넣고 확인하면 작업 스레드가 믹스 전체(믹스 페이더 뒤)의
//! 표본 피크를 잰다. 다 재면 목표와의 차이만큼 믹스 페이더(고정 값과 키프레임)를 한 번의 편집으로 옮긴다. 믹스
//! 페이더는 섞은 소리에 곱하는 게인이라 한 번에 맞는다(FilmCraft는 세 번까지 다시 잰다). 들리는 소리가 없으면
//! 알린다. 재는 동안 상태 표시줄에 보이고 취소할 수 있다.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::thread::{self, JoinHandle};

use eframe::egui::{self, DragValue, RichText};
use katarina_core::{AssetId, EditCommand};
use katarina_i18n::t;
use katarina_media::decode::mix_peak;

use super::{KatarinaApp, MessageKind};
use crate::theme;

#[derive(Default)]
pub(super) struct NormalizeMix {
    open: bool,
    /// 목표 피크(dB).
    target: f64,
    job: Option<Job>,
}

/// 믹스 피크를 재는 작업.
struct Job {
    sequence: AssetId,
    target: f64,
    result: Receiver<Result<f64, String>>,
    cancel: Arc<AtomicBool>,
    thread: JoinHandle<()>,
}

impl NormalizeMix {
    pub(super) fn is_open(&self) -> bool {
        self.open
    }

    pub(super) fn is_measuring(&self) -> bool {
        self.job.is_some()
    }
}

impl KatarinaApp {
    /// 믹스 트랙 정규화가 믹스를 재고 있는지(테스트가 쓴다).
    pub fn is_normalizing_mix(&self) -> bool {
        self.normalize_mix.is_measuring()
    }

    /// 시퀀스에 오디오 클립이 있고 재는 중이 아닐 때.
    pub(super) fn can_normalize_mix(&self) -> bool {
        !self.normalize_mix.is_measuring()
            && self
                .project
                .sequence()
                .is_some_and(|s| s.audio_tracks().iter().any(|t| !t.clips().is_empty()))
    }

    pub(super) fn open_normalize_mix(&mut self) {
        if self.can_normalize_mix() {
            self.normalize_mix.open = true;
        }
    }

    pub(super) fn normalize_mix_dialog(&mut self, ctx: &egui::Context) {
        if !self.normalize_mix.open {
            return;
        }
        let mut done = None;
        let frame = egui::Frame::popup(&ctx.global_style()).inner_margin(egui::Margin::same(18));
        let modal = egui::Modal::new(egui::Id::unique("normalize-mix"))
            .frame(frame)
            .show(ctx, |ui| {
                ui.label(
                    RichText::new(t!("믹스 트랙 노멀라이즈"))
                        .font(theme::semibold(14.0))
                        .color(theme::text()),
                );
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    let label = t!("믹스 트랙 노멀라이즈 기준:");
                    ui.label(label);
                    let field = ui.add(
                        DragValue::new(&mut self.normalize_mix.target)
                            .speed(0.1)
                            .range(-96.0..=24.0)
                            .max_decimals(1)
                            .suffix(" dB")
                            .custom_parser(crate::text::calc),
                    );
                    field.widget_info(|| egui::WidgetInfo::labeled(egui::Role::SpinButton, true, label));
                });
                done = super::tracks_dialog::buttons(ui, true);
            });
        if modal.should_close() {
            done = Some(false);
        }
        match done {
            Some(true) => {
                self.normalize_mix.open = false;
                self.start_normalize_mix();
            }
            Some(false) => self.normalize_mix.open = false,
            None => {}
        }
    }

    /// 지금 시퀀스의 믹스 피크를 작업 스레드에서 잰다.
    fn start_normalize_mix(&mut self) {
        let Ok(tools) = self.tools.clone() else {
            self.say(MessageKind::Error, t!("FFmpeg를 찾지 못해 믹스를 잴 수 없습니다."));
            return;
        };
        let (Some(sequence), Ok(plan)) = (self.project.sequence().map(|s| s.id()), self.project.render_plan()) else {
            return;
        };
        let (tx, rx) = mpsc::channel();
        let ctx = self.ctx.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = cancel.clone();
        let thread = thread::spawn(move || {
            let _ = tx.send(mix_peak(&tools, &plan, &worker_cancel));
            ctx.request_repaint();
        });
        self.normalize_mix.job = Some(Job {
            sequence,
            target: self.normalize_mix.target,
            result: rx,
            cancel,
            thread,
        });
    }

    /// 다 잰 피크로 믹스 페이더를 옮긴다.
    pub(super) fn pump_normalize_mix(&mut self) {
        let Some(result) = self.normalize_mix.job.as_ref().and_then(|j| j.result.try_recv().ok()) else {
            return;
        };
        let Some(job) = self.normalize_mix.job.take() else {
            return;
        };
        let _ = job.thread.join();
        match result {
            // 재는 동안 다른 시퀀스로 옮겼으면 그 시퀀스는 건드리지 않는다.
            Ok(_) if self.project.sequence().map(|s| s.id()) != Some(job.sequence) => {}
            Ok(peak) if peak.is_finite() => {
                let gain = ((job.target - peak) * 10.0).round() as i32;
                self.applied(EditCommand::NormalizeMix { gain }, false);
            }
            Ok(_) => self.say(
                MessageKind::Error,
                t!("믹스에 들리는 소리가 없어 노멀라이즈할 수 없습니다."),
            ),
            Err(_) if job.cancel.load(Ordering::Acquire) => {}
            Err(error) => {
                log::warn!("could not measure the mix peak: {error}");
                self.say(MessageKind::Error, t!("믹스의 피크를 재지 못했습니다."));
            }
        }
    }

    /// 재는 것을 멈춘다(결과는 [`Self::pump_normalize_mix`]가 받는다).
    pub(super) fn cancel_normalize_mix(&mut self) {
        if let Some(job) = &self.normalize_mix.job {
            job.cancel.store(true, Ordering::Release);
        }
    }

    /// 창을 닫을 때: 멈추고 FFmpeg가 끝날 때까지 기다린다.
    pub(super) fn stop_normalize_mix(&mut self) {
        if let Some(job) = self.normalize_mix.job.take() {
            job.cancel.store(true, Ordering::Release);
            let _ = job.thread.join();
        }
    }
}
