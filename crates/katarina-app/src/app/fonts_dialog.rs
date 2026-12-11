//! 그래픽 ▸ 프로젝트 글꼴 바꾸기… 대화상자(FilmCraft `crates/ui-egui/src/panels/graphics_templates.rs`의
//! "Replace Fonts in Projects").
//!
//! ```text
//! 프로젝트의 글꼴 바꾸기
//! 프로젝트에 사용된 글꼴:
//!   Inter        SemiBold   3
//!   없는글꼴(누락) Regular    1
//! ─────────────────────────────
//! 바꾸기: [Inter ▾]   사용: [Noto Serif ▾]
//!                      [취소] [확인]
//! ```
//!
//! 고른 글꼴은 스타일과 상관없이 모두 바꾸고 스타일은 그대로 둔다(글자 레이어, 글자별 스타일, 자막 트랙).

use eframe::egui::{self, Color32, RichText};
use katarina_core::EditCommand;
use katarina_i18n::{t, tf};

use super::{KatarinaApp, MessageKind};
use crate::theme;

/// 열린 글꼴 바꾸기 대화상자.
#[derive(Clone, Debug, Default)]
pub(super) struct FontsDialog {
    pub from: String,
    pub to: String,
    pub error: Option<String>,
}

const MISSING: Color32 = Color32::from_rgb(0xff, 0xa0, 0x60);
const ERROR: Color32 = Color32::from_rgb(0xff, 0x80, 0x80);

impl KatarinaApp {
    pub(super) fn open_fonts_dialog(&mut self) {
        let used = self.project.fonts_used();
        self.fonts_dialog = Some(FontsDialog {
            from: used.first().map(|u| u.family.clone()).unwrap_or_default(),
            to: katarina_text::fonts::DEFAULT_FAMILY.into(),
            error: None,
        });
    }

    pub(super) fn fonts_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut dialog) = self.fonts_dialog.clone() else {
            return;
        };
        let used = self.project.fonts_used();
        let mut done = None;
        let frame = egui::Frame::popup(&ctx.global_style()).inner_margin(egui::Margin::same(18));
        let modal = egui::Modal::new(egui::Id::unique("replace-fonts"))
            .frame(frame)
            .show(ctx, |ui| {
                ui.set_width(440.0);
                ui.label(
                    RichText::new(t!("프로젝트의 글꼴 바꾸기"))
                        .font(theme::semibold(14.0))
                        .color(theme::text()),
                );
                ui.add_space(8.0);
                ui.label(RichText::new(t!("프로젝트에 사용된 글꼴:")).color(theme::text_dim()));
                egui::Grid::new("fonts-used")
                    .striped(true)
                    .num_columns(3)
                    .show(ui, |ui| {
                        for u in &used {
                            if katarina_text::fonts::resolve(&u.family, &u.style).missing {
                                ui.label(RichText::new(tf!("{family}(누락)", family = u.family)).color(MISSING));
                            } else {
                                ui.label(&u.family);
                            }
                            ui.label(&u.style);
                            ui.label(u.uses.to_string());
                            ui.end_row();
                        }
                    });
                ui.separator();
                ui.horizontal(|ui| {
                    ui.label(t!("바꾸기:"));
                    let mut families: Vec<&str> = used.iter().map(|u| u.family.as_str()).collect();
                    families.dedup();
                    let r = egui::ComboBox::from_id_salt("replace-font-from")
                        .width(160.0)
                        .selected_text(&dialog.from)
                        .show_ui(ui, |ui| {
                            theme::menu_style(ui.style_mut());
                            for f in families {
                                ui.selectable_value(&mut dialog.from, f.to_string(), f);
                            }
                        });
                    r.response
                        .widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, t!("바꿀 글꼴")));
                    ui.label(t!("사용:"));
                    let r = egui::ComboBox::from_id_salt("replace-font-to")
                        .width(160.0)
                        .height(360.0)
                        .selected_text(&dialog.to)
                        .show_ui(ui, |ui| {
                            theme::menu_style(ui.style_mut());
                            for (family, _) in katarina_text::fonts::families() {
                                let label = family.clone();
                                ui.selectable_value(&mut dialog.to, family, label);
                            }
                        });
                    r.response
                        .widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, t!("새 글꼴")));
                });
                if let Some(error) = &dialog.error {
                    ui.label(RichText::new(error).color(ERROR));
                }
                if let Some(pressed) = super::tracks_dialog::buttons(ui, true) {
                    done = Some(pressed);
                }
            });
        if modal.should_close() {
            done = Some(false);
        }
        match done {
            Some(true) => {
                let n = self.project.font_replacements(&dialog.from, &dialog.to);
                self.pause();
                match self.project.apply(EditCommand::ReplaceFonts {
                    from: dialog.from.clone(),
                    to: dialog.to.clone(),
                }) {
                    Ok(()) => {
                        self.sync_player();
                        self.fonts_dialog = None;
                        self.say(MessageKind::Info, tf!("글꼴 사용 {n}곳 바꿈", n));
                    }
                    Err(e) => {
                        dialog.error = Some(crate::text::edit_error(&e).unwrap_or_else(|| format!("{e:?}")));
                        self.fonts_dialog = Some(dialog);
                    }
                }
            }
            Some(false) => self.fonts_dialog = None,
            None => self.fonts_dialog = Some(dialog),
        }
    }
}
