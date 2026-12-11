//! 클립 ▸ 비디오 옵션 ▸ 필드 옵션… 창(FilmCraft `crates/ui-egui/src/panels/clip_dialogs.rs`의 "Field Options"와
//! `crates/engine/src/clip_ops/video_options.rs`의 `field_options`, MIT/Apache-2.0): 고른 영상 클립들의 필드
//! 우선순위 반전과 처리 옵션(없음·항상 디인터레이스·깜박임 제거)을 정한다. 처음 값은 고른 첫 클립의 것이다.

use eframe::egui::{self, Key, RichText};
use katarina_core::{EditCommand, FieldProcessing};
use katarina_i18n::t;

use super::KatarinaApp;
use crate::theme;

impl KatarinaApp {
    pub(super) fn open_field_options(&mut self) {
        if let Some(clip) = self.selected_video_clips().first() {
            self.field_options = Some(clip.effects.field);
        }
    }

    pub(super) fn field_options_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut options) = self.field_options else {
            return;
        };
        let mut done = None;
        let modal = egui::Modal::new(egui::Id::unique("field options"))
            .frame(egui::Frame::popup(&ctx.global_style()).inner_margin(egui::Margin::same(18)))
            .show(ctx, |ui| {
                ui.set_width(240.0);
                ui.label(
                    RichText::new(t!("필드 옵션"))
                        .font(theme::semibold(14.0))
                        .color(theme::text()),
                );
                ui.add_space(8.0);
                ui.checkbox(&mut options.reverse_dominance, t!("필드 우선순위 반전"));
                ui.add_space(4.0);
                ui.label(
                    RichText::new(t!("처리 옵션"))
                        .font(theme::semibold(12.0))
                        .color(theme::text()),
                );
                ui.radio_value(&mut options.processing, FieldProcessing::None, t!("없음"));
                ui.radio_value(
                    &mut options.processing,
                    FieldProcessing::AlwaysDeinterlace,
                    t!("항상 디인터레이스"),
                );
                ui.radio_value(
                    &mut options.processing,
                    FieldProcessing::FlickerRemoval,
                    t!("깜박임 제거"),
                );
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
                self.field_options = None;
                let clips = self.selected_video_clips().iter().map(|c| c.id).collect();
                self.edit(EditCommand::FieldOptions { clips, options });
            }
            Some(false) => self.field_options = None,
            None => self.field_options = Some(options),
        }
    }
}
