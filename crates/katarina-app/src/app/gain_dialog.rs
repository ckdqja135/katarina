//! 클립 ▸ 오디오 옵션 ▸ 오디오 게인… 대화상자(G, FilmCraft `crates/ui-egui/src/panels/dialogs.rs`의
//! `audio_gain`).
//!
//! 네 줄(게인 설정, 게인 조정, 최대 피크 정규화, 모든 피크 정규화) 가운데 하나를 고르고 그 줄의 값(dB, −96–96,
//! `1.5*2` 같은 계산도 받는다)을 넣는다. 아래에 고른 클립들의 피크 진폭(원본 피크 + 지금 게인 가운데 가장 큰
//! 것)이 보인다. 피크는 작업 스레드에서 FFmpeg로 재고(재는 동안 "—"), 같은 원본 구간은 다시 재지 않는다.
//! 정규화는 피크를 잰 뒤에 확인할 수 있다. 확인하면 고른 클립 가운데 오디오 클립들이 한 번의 편집(오디오
//! 게인)으로 바뀐다. 네 값과 고른 줄은 앱을 끌 때까지 기억한다. Esc는 닫고, Enter는 아무것도 하지 않는다
//! (FilmCraft와 같다).

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::thread;

use eframe::egui::{self, DragValue, RichText};
use katarina_core::{ClipId, EditCommand, GainMode, MediaKind, TrackKind};
use katarina_i18n::{t, tf};
use katarina_media::peak::{PeakRange, source_peak};

use super::{Action, KatarinaApp};
use crate::theme;

/// 고른 줄.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Row {
    Set,
    /// 처음에는 게인 조정이 골라져 있다(FilmCraft와 같다).
    #[default]
    Adjust,
    NormalizeMax,
    NormalizeAll,
}

/// 대화상자의 입력과 잰 피크. 앱을 끌 때까지 남는다.
#[derive(Default)]
pub(super) struct GainState {
    open: bool,
    row: Row,
    /// 줄마다의 값(dB).
    values: [f64; 4],
    /// 잰 피크(dB, 게인 전). 재지 못한 구간은 `None`.
    peaks: HashMap<PeakRange, Option<f64>>,
    /// 재는 중이면 결과를 받는 곳.
    measuring: Option<Receiver<(PeakRange, Option<f64>)>>,
    /// 켜면 재는 FFmpeg를 끝낸다(앱을 닫을 때).
    cancel: Arc<AtomicBool>,
}

impl GainState {
    pub(super) fn is_open(&self) -> bool {
        self.open
    }
}

impl Drop for GainState {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}

/// 클립의 피크를 잴 원본 구간: 파일 원본의 오디오 트랙 클립이 쓰는 구간(속도를 따른다). 중첩 시퀀스·그래픽과
/// 프레임 고정 클립(소리가 없다)은 재지 않는다.
fn peak_ranges(app: &KatarinaApp) -> Vec<(ClipId, i32, PeakRange)> {
    let Some(seq) = app.project.sequence() else {
        return Vec::new();
    };
    let (rate, sample_rate) = (seq.frame_rate(), seq.sample_rate());
    app.project
        .selection()
        .iter()
        .filter_map(|id| {
            let (track, clip) = seq.clip(*id)?;
            if track.kind != TrackKind::Audio || clip.pace.hold.is_some() {
                return None;
            }
            let asset = app.project.asset(clip.asset)?;
            // 최고점은 파일에서 잰다(파일이 아닌 시퀀스·그래픽·합성 항목은 빼고).
            if matches!(
                asset.info.kind,
                MediaKind::Sequence | MediaKind::Graphic | MediaKind::Synthetic
            ) {
                return None;
            }
            let stream = asset.info.audio.as_ref()?.index;
            let range = PeakRange {
                path: asset.info.path.clone(),
                stream,
                start: clip.source_in,
                length: clip.source_span(rate),
                sample_rate,
            };
            Some((*id, clip.effects.gain, range))
        })
        .collect()
}

impl KatarinaApp {
    /// 고른 클립이 있으면 오디오 게인을 연다.
    pub(super) fn open_gain_dialog(&mut self) {
        if !self.project.selection().is_empty() {
            self.gain.open = true;
        }
    }

    /// 아직 재지 않은 구간을 작업 스레드에서 잰다(한 번에 한 묶음). 받은 결과를 담는다.
    fn measure_peaks(&mut self, ranges: &[(ClipId, i32, PeakRange)]) {
        if let Some(rx) = &self.gain.measuring {
            loop {
                match rx.try_recv() {
                    Ok((range, peak)) => {
                        self.gain.peaks.insert(range, peak);
                    }
                    Err(mpsc::TryRecvError::Empty) => return,
                    Err(mpsc::TryRecvError::Disconnected) => break,
                }
            }
            self.gain.measuring = None;
        }
        let mut todo: Vec<PeakRange> = ranges
            .iter()
            .map(|(_, _, r)| r.clone())
            .filter(|r| !self.gain.peaks.contains_key(r))
            .collect();
        todo.dedup();
        let Ok(tools) = self.tools.clone() else { return };
        if todo.is_empty() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let (ctx, cancel) = (self.ctx.clone(), self.gain.cancel.clone());
        thread::spawn(move || {
            for range in todo {
                let peak = source_peak(&tools, &range, &cancel);
                if tx.send((range, peak)).is_err() {
                    return;
                }
                ctx.request_repaint();
            }
        });
        self.gain.measuring = Some(rx);
    }

    pub(super) fn gain_dialog(&mut self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        if !self.gain.open {
            return;
        }
        let ranges = peak_ranges(self);
        self.measure_peaks(&ranges);
        // 원본 피크(0.01dB)와 그 클립. 하나라도 재는 중이면 `None`.
        let known: Option<Vec<(ClipId, i32, f64)>> = ranges
            .iter()
            .filter_map(|(id, gain, r)| match self.gain.peaks.get(r) {
                Some(Some(p)) => Some(Some((*id, *gain, *p))),
                Some(None) => None,
                None => Some(None),
            })
            .collect();
        let readout = known.as_ref().and_then(|k| {
            k.iter()
                .map(|(_, gain, p)| p + f64::from(*gain) / 10.0)
                .reduce(f64::max)
        });
        let row = self.gain.row;
        let normalize = matches!(row, Row::NormalizeMax | Row::NormalizeAll);
        let mut done = None;
        let frame = egui::Frame::popup(&ctx.global_style()).inner_margin(egui::Margin::same(18));
        let modal = egui::Modal::new(egui::Id::unique("audio-gain"))
            .frame(frame)
            .show(ctx, |ui| {
                ui.label(
                    RichText::new(t!("오디오 게인"))
                        .font(theme::semibold(14.0))
                        .color(theme::text()),
                );
                ui.add_space(6.0);
                egui::Grid::new("audio-gain")
                    .num_columns(2)
                    .spacing([12.0, 10.0])
                    .show(ui, |ui| {
                        for (i, (choice, label)) in [
                            (Row::Set, t!("게인 설정:")),
                            (Row::Adjust, t!("게인 조정:")),
                            (Row::NormalizeMax, t!("최대 피크 정규화:")),
                            (Row::NormalizeAll, t!("모든 피크 정규화:")),
                        ]
                        .into_iter()
                        .enumerate()
                        {
                            let radio = ui.radio(self.gain.row == choice, label);
                            radio.widget_info(|| {
                                egui::WidgetInfo::selected(
                                    egui::Role::RadioButton,
                                    true,
                                    self.gain.row == choice,
                                    label,
                                )
                            });
                            if radio.clicked() {
                                self.gain.row = choice;
                            }
                            let enabled = self.gain.row == choice;
                            let field = ui.add_enabled(
                                enabled,
                                DragValue::new(&mut self.gain.values[i])
                                    .speed(0.1)
                                    .range(-96.0..=96.0)
                                    .max_decimals(2)
                                    .suffix(" dB")
                                    .custom_parser(crate::text::calc),
                            );
                            field.widget_info(|| egui::WidgetInfo::labeled(egui::Role::SpinButton, enabled, label));
                            ui.end_row();
                        }
                    });
                ui.add_space(8.0);
                let peak = readout.map_or("—".to_string(), |p| format!("{p:.1} dB"));
                ui.label(RichText::new(tf!("피크 진폭: {peak}", peak)).color(theme::text_dim()));
                ui.add_space(8.0);
                // 정규화는 피크를 잰 뒤에 한다.
                let ready = !normalize || known.as_ref().is_some_and(|k| !k.is_empty());
                done = super::tracks_dialog::buttons(ui, ready);
            });
        if modal.should_close() {
            done = Some(false);
        }
        match done {
            Some(true) => {
                let value = |i: usize| (self.gain.values[i] * 10.0).round() as i32;
                let peaks = || {
                    known
                        .iter()
                        .flatten()
                        .map(|(id, _, p)| (*id, (p * 100.0).round() as i32))
                        .collect()
                };
                let mode = match row {
                    Row::Set => GainMode::Set(value(0)),
                    Row::Adjust => GainMode::Adjust(value(1)),
                    Row::NormalizeMax => GainMode::NormalizeMax {
                        target: value(2),
                        peaks: peaks(),
                    },
                    Row::NormalizeAll => GainMode::NormalizeAll {
                        target: value(3),
                        peaks: peaks(),
                    },
                };
                let clips = self.project.selection().to_vec();
                actions.push(Action::Edit(Box::new(EditCommand::AudioGain { clips, mode })));
                self.gain.open = false;
            }
            Some(false) => self.gain.open = false,
            None => {}
        }
    }
}
