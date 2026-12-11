//! 클립 ▸ 수정 ▸ 푸티지 해석… 창(FilmCraft `crates/ui-egui/src/panels/color_dialogs.rs`의 Interpret Footage,
//! MIT/Apache-2.0): 파일 항목들의 원본 색 공간을 파일 메타데이터 대신 고른다(색상 관리). 대상은 프로젝트 패널에
//! 포커스가 있으면 고른 항목들, 아니면 타임라인에서 고른 클립들의 원본(없으면 고른 항목들)이다.

use eframe::egui::{self, Key, RichText};
use katarina_core::{AssetId, ColorSpace, EditCommand, MediaKind};
use katarina_i18n::{t, t_dyn, tf};

use super::KatarinaApp;
use crate::dock::Panel;
use crate::theme;

/// 창의 입력: 대상 항목들과 고른 색 공간(`None`이면 파일 메타데이터 사용).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct InterpretDraft {
    items: Vec<AssetId>,
    choice: Option<ColorSpace>,
}

impl KatarinaApp {
    /// 해석을 바꿀 항목들(영상이 있는 파일 항목만).
    pub(super) fn interpret_targets(&self) -> Vec<AssetId> {
        let chosen = || {
            if self.chosen_assets.is_empty() {
                self.chosen_item().into_iter().collect()
            } else {
                self.chosen_assets.clone()
            }
        };
        let mut ids: Vec<AssetId> = match self.focused_panel() {
            Some(Panel::Project) => chosen(),
            _ => {
                let clips: Vec<AssetId> = self.selected_clips().iter().map(|c| c.asset).collect();
                if clips.is_empty() { chosen() } else { clips }
            }
        };
        let mut seen = Vec::new();
        ids.retain(|id| {
            let fresh = !seen.contains(id);
            seen.push(*id);
            fresh
        });
        ids.retain(|id| {
            self.project.asset(*id).is_some_and(|a| {
                a.info.synthetic.is_none()
                    && a.info.video.is_some()
                    && !matches!(a.info.kind, MediaKind::Sequence | MediaKind::Graphic)
            })
        });
        ids
    }

    pub(super) fn open_interpret_dialog(&mut self) {
        let items = self.interpret_targets();
        let Some(first) = items.first().and_then(|id| self.project.asset(*id)) else {
            return;
        };
        self.interpret_draft = Some(InterpretDraft {
            choice: first.color_space,
            items,
        });
    }

    pub(super) fn interpret_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.interpret_draft.clone() else {
            return;
        };
        let detected = draft
            .items
            .first()
            .and_then(|id| self.project.asset(*id))
            .and_then(|a| a.info.video.as_ref())
            .map_or("—", |v| t_dyn(ColorSpace::of_file(v).label()));
        let mut done = None;
        let modal = egui::Modal::new(egui::Id::unique("interpret footage"))
            .frame(egui::Frame::popup(&ctx.global_style()).inner_margin(egui::Margin::same(18)))
            .show(ctx, |ui| {
                ui.set_width(340.0);
                ui.label(
                    RichText::new(t!("푸티지 해석"))
                        .font(theme::semibold(14.0))
                        .color(theme::text()),
                );
                ui.add_space(8.0);
                let heading = match draft.items.len() {
                    1 => t!("색상 관리 · 1개 항목").to_string(),
                    n => tf!("색상 관리 · {n}개 항목", n),
                };
                ui.label(RichText::new(heading).font(theme::semibold(12.5)).color(theme::text()));
                let dim = |text: String| RichText::new(text).color(theme::text_dim());
                ui.label(dim(tf!("미디어 색 공간(파일 메타데이터): {detected}", detected)));
                ui.add_space(4.0);
                ui.label(dim(t!("미디어 색 공간 재정의:").to_string()));
                ui.radio_value(&mut draft.choice, None, t!("파일 메타데이터 사용"));
                egui::ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
                    for space in ColorSpace::ALL {
                        ui.radio_value(&mut draft.choice, Some(space), t_dyn(space.label()));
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
                self.interpret_draft = None;
                self.edit(EditCommand::InterpretFootage {
                    items: draft.items,
                    color_space: draft.choice,
                });
            }
            Some(false) => self.interpret_draft = None,
            None => self.interpret_draft = Some(draft),
        }
    }
}
