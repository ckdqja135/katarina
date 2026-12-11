//! 클립 ▸ 중첩… 대화상자(FilmCraft `crates/ui-egui/src/panels/clip_dialogs.rs`의 "Nested Sequence Name").
//!
//! 이름 칸에는 쓰지 않은 다음 이름("중첩 시퀀스 01")이 들어 있다. 확인하면 고른 클립들이 그 이름의 새
//! 시퀀스로 옮겨지고 그 자리에 새 시퀀스가 클립으로 놓인다(한 번의 편집, 중첩).

use eframe::egui::{self, Key, RichText};
use katarina_core::EditCommand;
use katarina_i18n::t;

use super::{Action, KatarinaApp};
use crate::theme;

impl KatarinaApp {
    pub(super) fn nest_dialog(&mut self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        let Some(mut name) = self.nest_dialog.clone() else {
            return;
        };
        let mut done = None;
        let frame = egui::Frame::popup(&ctx.global_style()).inner_margin(egui::Margin::same(18));
        let modal = egui::Modal::new(egui::Id::unique("nest-name"))
            .frame(frame)
            .show(ctx, |ui| {
                ui.set_width(320.0);
                ui.label(
                    RichText::new(t!("중첩 시퀀스 이름"))
                        .font(theme::semibold(14.0))
                        .color(theme::text()),
                );
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new(t!("이름:")).color(theme::text_dim()));
                    let r = ui.add(egui::TextEdit::singleline(&mut name).desired_width(f32::INFINITY));
                    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, t!("중첩 시퀀스 이름")));
                    // 열리면 바로 이름을 고칠 수 있다(Enter는 확인).
                    if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                        done = Some(true);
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
                let clips = self.project.selection().to_vec();
                actions.push(Action::Edit(Box::new(EditCommand::Nest { clips, name })));
                self.nest_dialog = None;
            }
            Some(false) => self.nest_dialog = None,
            None => self.nest_dialog = Some(name),
        }
    }
}
