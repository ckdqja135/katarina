//! 클립 ▸ 속도/지속 시간… 대화상자(FilmCraft `crates/ui-egui/src/panels/clip_dialogs.rs`, 프리미어와 같은
//! 배치).
//!
//! 속도(%)와 길이(타임코드)는 이어져 있어 하나를 바꾸면 다른 하나가 따라 바뀐다. 역방향 속도, 오디오 피치
//! 유지, 리플 편집(뒤 클립 이동)을 고른다. 처음 값은 고른 첫 클립의 것이다. 확인하면 고른 클립 모두(연결
//! 클립도)가 한 번의 편집(속도/지속 시간)으로 바뀐다. 길이를 직접 입력했으면 그 길이로 맞춘다.

use eframe::egui::{self, DragValue, Key, RichText, Ui};
use katarina_core::{Clip, ClipId, EditCommand, FULL_SPEED, FrameRate, SPEED_RANGE};
use katarina_i18n::t;

use super::{Action, KatarinaApp};
use crate::text::{parse_smpte, smpte};
use crate::theme;

/// 이름 칸 너비.
const LABEL_W: f32 = 70.0;

/// 대화상자의 입력.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct SpeedDraft {
    clips: Vec<ClipId>,
    /// 속도(%).
    speed: f64,
    /// 길이(프레임).
    frames: i64,
    /// 길이를 직접 입력했는지(그러면 그 길이로 맞춘다).
    duration_set: bool,
    reverse: bool,
    maintain_pitch: bool,
    ripple: bool,
    /// 첫 클립이 원본에서 쓰는 길이(시퀀스 프레임): 속도와 길이를 잇는 값.
    span: f64,
    rate: FrameRate,
}

impl SpeedDraft {
    fn of(clips: Vec<ClipId>, first: &Clip, rate: FrameRate) -> Self {
        let span = first.source_span(rate).0 as f64 / rate.frame_to_tick(1).0 as f64;
        Self {
            clips,
            speed: f64::from(first.pace.speed) / 100.0,
            frames: first.frames,
            duration_set: false,
            reverse: first.pace.reverse,
            maintain_pitch: first.pace.maintain_pitch,
            ripple: false,
            span,
            rate,
        }
    }

    fn command(&self) -> EditCommand {
        EditCommand::SetSpeed {
            clips: self.clips.clone(),
            speed: ((self.speed * 100.0).round() as u32).clamp(SPEED_RANGE.0, SPEED_RANGE.1),
            reverse: self.reverse,
            maintain_pitch: self.maintain_pitch,
            ripple: self.ripple,
            duration: self.duration_set.then_some(self.frames),
        }
    }
}

impl KatarinaApp {
    /// 고른 클립(프레임 고정이 아닌 것)이 있으면 속도/지속 시간을 연다.
    pub(super) fn open_speed_dialog(&mut self) {
        let Some(sequence) = self.project.sequence() else {
            return;
        };
        let clips: Vec<ClipId> = self
            .project
            .selection()
            .iter()
            .copied()
            .filter(|id| sequence.clip(*id).is_some_and(|(_, c)| c.pace.hold.is_none()))
            .collect();
        let Some(first) = clips.first().and_then(|id| sequence.clip(*id)).map(|(_, c)| c.clone()) else {
            return;
        };
        self.speed_dialog = Some(SpeedDraft::of(clips, &first, sequence.frame_rate()));
    }

    pub(super) fn speed_dialog(&mut self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        let Some(mut draft) = self.speed_dialog.clone() else {
            return;
        };
        let mut done = None;
        let frame = egui::Frame::popup(&ctx.global_style()).inner_margin(egui::Margin::same(18));
        let modal = egui::Modal::new(egui::Id::unique("speed-duration"))
            .frame(frame)
            .show(ctx, |ui| {
                ui.set_width(320.0);
                ui.label(
                    RichText::new(t!("속도/지속 시간"))
                        .font(theme::semibold(14.0))
                        .color(theme::text()),
                );
                ui.add_space(8.0);
                form(ui, &mut draft);
                done = super::tracks_dialog::buttons(ui, true);
            });
        if ctx.input(|i| i.key_pressed(Key::Enter)) && !ctx.egui_wants_keyboard_input() {
            done = Some(true);
        }
        if modal.should_close() {
            done = Some(false);
        }
        match done {
            Some(true) => {
                actions.push(Action::Edit(Box::new(draft.command())));
                self.speed_dialog = None;
            }
            Some(false) => self.speed_dialog = None,
            None => self.speed_dialog = Some(draft),
        }
    }
}

fn label(ui: &mut Ui, text: &str) {
    super::panels::cell(ui, LABEL_W, RichText::new(text).color(theme::text_dim()));
}

fn form(ui: &mut Ui, d: &mut SpeedDraft) {
    let (lo, hi) = (f64::from(SPEED_RANGE.0) / 100.0, f64::from(SPEED_RANGE.1) / 100.0);
    ui.horizontal(|ui| {
        label(ui, t!("속도:"));
        let r = ui.add(
            DragValue::new(&mut d.speed)
                .range(lo..=hi)
                .speed(0.5)
                .max_decimals(2)
                .suffix(" %"),
        );
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::SpinButton, true, t!("속도")));
        if r.changed() {
            // 속도를 바꾸면 길이가 따라 바뀐다.
            d.frames = ((d.span * f64::from(FULL_SPEED) / (d.speed * 100.0)).round() as i64).max(1);
            d.duration_set = false;
        }
    });
    ui.horizontal(|ui| {
        label(ui, t!("길이:"));
        let rate = d.rate;
        let r = ui.add(
            DragValue::new(&mut d.frames)
                .range(1..=i64::MAX / 2)
                .speed(1.0)
                .custom_formatter(move |v, _| smpte(v as i64, rate))
                .custom_parser(move |s| parse_smpte(s, rate).map(|f| f as f64)),
        );
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::SpinButton, true, t!("길이")));
        if r.changed() {
            // 길이를 바꾸면 속도가 따라 바뀐다(원본 길이 ÷ 새 길이).
            d.speed = (d.span / d.frames.max(1) as f64 * 100.0 * 100.0).round() / 100.0;
            d.duration_set = true;
        }
    });
    ui.add_space(6.0);
    ui.checkbox(&mut d.reverse, t!("역방향 속도"));
    ui.checkbox(&mut d.maintain_pitch, t!("오디오 피치 유지"));
    ui.checkbox(&mut d.ripple, t!("리플 편집, 뒤 클립 이동"));
}
