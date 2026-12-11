//! 클립 ▸ 비디오 옵션 ▸ 프레임 고정 옵션… 창(FilmCraft `crates/ui-egui/src/panels/clip_dialogs.rs`의 "Frame Hold
//! Options", MIT/Apache-2.0). "고정 위치"를 켜면 시작 표시(In)·끝 표시(Out)·재생 헤드·소스 타임코드·시퀀스 시간
//! 가운데 하나의 프레임으로 고른 영상 클립을 고정하고, 끄면 고정을 푼다. 타임코드 칸은 소스 타임코드와 시퀀스
//! 시간에만 보인다. Katarina는 고정한 클립의 효과도 늘 그 프레임에 멈춰 있다(FilmCraft의 "필터 고정"을 켠 것과 같다).

use eframe::egui::{self, Key, RichText};
use katarina_core::{EditCommand, HoldOn, SeqFrame, TrackKind, timecode_time};
use katarina_i18n::t;

use super::{KatarinaApp, MessageKind};
use crate::theme;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    In,
    Out,
    Playhead,
    SourceTimecode,
    SequenceTime,
}

/// 창의 입력.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct FrameHoldDraft {
    enabled: bool,
    mode: Mode,
    timecode: String,
}

impl KatarinaApp {
    /// 고른 영상 클립(그래픽이 아닌 것).
    fn hold_targets(&self) -> Vec<katarina_core::Clip> {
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

    pub(super) fn can_frame_hold_options(&self) -> bool {
        !self.hold_targets().is_empty()
    }

    /// 첫 클립이 고정돼 있는지와 그 프레임(없으면 원본 시작)의 소스 타임코드로 채워 연다.
    pub(super) fn open_frame_hold_options(&mut self) {
        let Some(first) = self.hold_targets().into_iter().next() else {
            return;
        };
        let timecode = match self.project.asset(first.asset) {
            Some(asset) => {
                let rate = asset.info.frame_rate;
                let start = asset
                    .start_timecode()
                    .and_then(|tc| timecode_time(tc, rate, false))
                    .map_or(0, |t| rate.tick_to_frame(t));
                crate::text::smpte(
                    start + rate.tick_to_frame(first.pace.hold.unwrap_or(first.source_in)),
                    rate,
                )
            }
            None => "00:00:00:00".into(),
        };
        self.frame_hold = Some(FrameHoldDraft {
            enabled: first.pace.hold.is_some(),
            mode: Mode::In,
            timecode,
        });
    }

    /// 확인한 입력의 고정할 프레임. 타임코드를 읽지 못하면 그 까닭.
    fn hold_on(&self, draft: &FrameHoldDraft) -> Result<HoldOn, &'static str> {
        let invalid = t!("타임코드를 읽을 수 없습니다.");
        Ok(match draft.mode {
            Mode::In => HoldOn::In,
            Mode::Out => HoldOn::Out,
            Mode::Playhead => HoldOn::Playhead(self.project.playhead()),
            Mode::SequenceTime => {
                let rate = self.project.sequence().map(|s| s.frame_rate()).ok_or(invalid)?;
                HoldOn::Playhead(SeqFrame(
                    crate::text::parse_smpte(draft.timecode.trim(), rate).ok_or(invalid)?,
                ))
            }
            Mode::SourceTimecode => {
                let first = self.hold_targets().into_iter().next().ok_or(invalid)?;
                let asset = self.project.asset(first.asset).ok_or(invalid)?;
                let rate = asset.info.frame_rate;
                let at = timecode_time(draft.timecode.trim(), rate, false).ok_or(invalid)?;
                let start = asset.start_timecode().and_then(|tc| timecode_time(tc, rate, false));
                HoldOn::Source(katarina_core::Tick(at.0 - start.map_or(0, |s| s.0)))
            }
        })
    }

    pub(super) fn frame_hold_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.frame_hold.clone() else {
            return;
        };
        let mut done = None;
        let modal = egui::Modal::new(egui::Id::unique("frame hold options"))
            .frame(egui::Frame::popup(&ctx.global_style()).inner_margin(egui::Margin::same(18)))
            .show(ctx, |ui| {
                ui.set_width(260.0);
                ui.label(
                    RichText::new(t!("프레임 고정 옵션"))
                        .font(theme::semibold(14.0))
                        .color(theme::text()),
                );
                ui.add_space(8.0);
                ui.checkbox(&mut draft.enabled, t!("고정 위치"));
                ui.add_enabled_ui(draft.enabled, |ui| {
                    ui.radio_value(&mut draft.mode, Mode::In, t!("시작 표시(In)"));
                    ui.radio_value(&mut draft.mode, Mode::Out, t!("끝 표시(Out)"));
                    ui.radio_value(&mut draft.mode, Mode::Playhead, t!("재생 헤드"));
                    ui.radio_value(&mut draft.mode, Mode::SourceTimecode, t!("소스 타임코드"));
                    ui.radio_value(&mut draft.mode, Mode::SequenceTime, t!("시퀀스 시간"));
                    if matches!(draft.mode, Mode::SourceTimecode | Mode::SequenceTime) {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(t!("타임코드:")).color(theme::text_dim()));
                            let r = ui.add(egui::TextEdit::singleline(&mut draft.timecode).desired_width(120.0));
                            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, t!("타임코드")));
                        });
                    }
                });
                if let Some(pressed) = super::tracks_dialog::buttons(ui, true) {
                    done = Some(pressed);
                }
            });
        if ctx.input(|i| i.key_pressed(Key::Enter)) && !ctx.egui_wants_keyboard_input() {
            done = Some(true);
        }
        if modal.should_close() {
            done = Some(false);
        }
        match done {
            Some(true) => {
                let hold = if draft.enabled {
                    match self.hold_on(&draft) {
                        Ok(on) => Some(on),
                        Err(why) => {
                            self.say(MessageKind::Error, why);
                            self.frame_hold = Some(draft);
                            return;
                        }
                    }
                } else {
                    None
                };
                self.frame_hold = None;
                let clips = self.hold_targets().iter().map(|c| c.id).collect();
                self.edit(EditCommand::FrameHoldOptions { clips, hold });
            }
            Some(false) => self.frame_hold = None,
            None => self.frame_hold = Some(draft),
        }
    }
}
