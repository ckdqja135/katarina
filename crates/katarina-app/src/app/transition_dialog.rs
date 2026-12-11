//! 전환 지속 시간 설정(타임라인에서 전환을 두 번 누름).
//!
//! FilmCraft(`crates/ui-egui/src/panels/transition_controls.rs`)·프리미어와 같이 길이를 입력하면
//! 정렬대로 늘거나 준다: 컷 중앙이면 양쪽이 같이, 컷 시작이면 끝이, 컷 끝이면 시작이 움직인다. 한쪽에만
//! 클립이 있으면 그 클립 쪽으로만 걸친다.

use eframe::egui::{self, Color32, DragValue, Key, RichText};
use katarina_core::{EditCommand, Transition, TransitionId};
use katarina_i18n::{t, tf};

use super::{Action, KatarinaApp};
use crate::theme;

/// 떠 있는 대화상자: 어느 전환과 입력 중인 길이(프레임).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct DurationDialog {
    id: TransitionId,
    frames: i64,
}

impl KatarinaApp {
    pub(super) fn open_transition_duration(&mut self, id: TransitionId) {
        if let Some((_, t)) = self.project.sequence().and_then(|s| s.transition(id)) {
            self.duration_dialog = Some(DurationDialog { id, frames: t.frames });
        }
    }

    pub(super) fn transition_duration_dialog(&mut self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        let Some(mut dialog) = self.duration_dialog else { return };
        let Some((_, transition)) = self.project.sequence().and_then(|s| s.transition(dialog.id)) else {
            self.duration_dialog = None;
            return;
        };
        let rate = self.project.sequence().map(|s| s.frame_rate().as_f64()).unwrap_or(30.0);
        let mut done = None;
        let frame = egui::Frame::popup(&ctx.global_style()).inner_margin(egui::Margin::same(18));
        let modal = egui::Modal::new(egui::Id::unique("transition-duration"))
            .frame(frame)
            .show(ctx, |ui| {
                ui.set_width(280.0);
                ui.label(RichText::new(t!("전환 지속 시간 설정")).font(theme::semibold(15.0)));
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    ui.label(t!("길이"));
                    ui.add(DragValue::new(&mut dialog.frames).range(1..=9999).suffix(t!(" 프레임")))
                        .widget_info(|| egui::WidgetInfo::labeled(egui::Role::SpinButton, true, t!("길이")));
                    let secs = format!("{:.2}", dialog.frames as f64 / rate);
                    ui.label(RichText::new(tf!("{secs}초", secs)).color(theme::text_dim()));
                });
                ui.add_space(12.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let ok = egui::Button::new(RichText::new(t!("확인")).color(Color32::WHITE)).fill(theme::accent());
                    if ui.add(ok).clicked() {
                        done = Some(true);
                    }
                    if ui.button(t!("취소")).clicked() {
                        done = Some(false);
                    }
                });
            });
        if ctx.input(|i| i.key_pressed(Key::Enter)) && !ctx.egui_wants_keyboard_input() {
            done = Some(true);
        }
        if modal.should_close() {
            done = Some(false);
        }
        match done {
            Some(true) => {
                let (before, after) = span_for(transition, dialog.frames);
                if (before, before + after) != (transition.before, transition.frames) {
                    actions.push(Action::Edit(Box::new(EditCommand::SetTransitionSpan {
                        transition: dialog.id,
                        before,
                        after,
                    })));
                }
                self.duration_dialog = None;
            }
            Some(false) => self.duration_dialog = None,
            None => self.duration_dialog = Some(dialog),
        }
    }
}

/// 길이를 `frames`로 바꿀 때 컷 앞·뒤로 걸칠 프레임 수.
fn span_for(t: &Transition, frames: i64) -> (i64, i64) {
    let before = match (t.from, t.to) {
        (None, _) => 0,
        (_, None) => frames,
        _ if t.before == 0 => 0,
        _ if t.before == t.frames => frames,
        _ => (t.before + (frames - t.frames).div_euclid(2)).clamp(0, frames),
    };
    (before, frames - before)
}

#[cfg(test)]
mod tests {
    use super::*;
    use katarina_core::{ClipId, TransitionKind};

    fn transition(from: bool, to: bool, before: i64, frames: i64) -> Transition {
        Transition {
            id: TransitionId(1),
            kind: TransitionKind::CrossDissolve,
            from: from.then_some(ClipId(1)),
            to: to.then_some(ClipId(2)),
            frames,
            before,
        }
    }

    #[test]
    fn the_length_grows_the_way_the_transition_is_aligned() {
        // 컷 중앙은 양쪽이, 컷 시작은 끝이, 컷 끝은 시작이 움직인다.
        assert_eq!(span_for(&transition(true, true, 15, 30), 40), (20, 20));
        assert_eq!(span_for(&transition(true, true, 15, 30), 20), (10, 10));
        assert_eq!(span_for(&transition(true, true, 0, 30), 40), (0, 40));
        assert_eq!(span_for(&transition(true, true, 30, 30), 40), (40, 0));
        // 한쪽뿐이면 그 클립 쪽으로만.
        assert_eq!(span_for(&transition(false, true, 0, 30), 12), (0, 12));
        assert_eq!(span_for(&transition(true, false, 30, 30), 12), (12, 0));
    }
}
