//! 클립 ▸ 시퀀스로 자동화… 창(FilmCraft `crates/ui-egui/src/panels/menu_dialogs.rs`의 "Automate To Sequence",
//! MIT/Apache-2.0): 정렬(정렬 순서·선택 순서), 배치(순차적으로·번호 없는 마커에), 방법(삽입·덮어쓰기), 클립 겹침,
//! 스틸당 프레임, 기본 전환, 무시 옵션을 고르고 프로젝트 패널에서 고른 항목들을 보는 시퀀스에 놓는다.

use eframe::egui::{self, Key, RichText};
use katarina_core::{Automate, EditCommand};
use katarina_i18n::{t, tc, tf};

use super::KatarinaApp;
use crate::theme;

/// 창의 입력.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct AutomateDraft {
    /// 정렬 순서(프로젝트 패널에 보이는 순서). 아니면 고른 순서.
    sort_order: bool,
    options: Automate,
    still_frames: i64,
}

impl KatarinaApp {
    /// 놓을 항목들(그래픽과 보는 시퀀스는 빼고): 고른 순서.
    fn automate_items(&self) -> Vec<katarina_core::AssetId> {
        let active = self.project.active_sequence();
        self.chosen_project_items()
            .into_iter()
            .filter(|id| Some(*id) != active && self.is_clip_item(*id))
            .collect()
    }

    pub(super) fn can_automate(&self) -> bool {
        self.project.sequence().is_some() && !self.automate_items().is_empty()
    }

    pub(super) fn open_automate(&mut self) {
        self.automate = Some(AutomateDraft {
            sort_order: true,
            options: Automate::default(),
            still_frames: 150,
        });
    }

    pub(super) fn automate_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.automate.clone() else {
            return;
        };
        let name = self.project.sequence().map(|s| s.name.clone()).unwrap_or_default();
        let mut done = None;
        let modal = egui::Modal::new(egui::Id::unique("automate to sequence"))
            .frame(egui::Frame::popup(&ctx.global_style()).inner_margin(egui::Margin::same(18)))
            .show(ctx, |ui| {
                ui.set_width(300.0);
                let o = &mut draft.options;
                let heading = |ui: &mut egui::Ui, text: &str| {
                    ui.label(RichText::new(text).font(theme::semibold(12.0)).color(theme::text()));
                };
                ui.label(
                    RichText::new(t!("시퀀스로 자동화"))
                        .font(theme::semibold(14.0))
                        .color(theme::text()),
                );
                ui.label(RichText::new(tf!("{name}(으)로", name)).color(theme::text_dim()));
                ui.add_space(8.0);
                heading(ui, t!("정렬:"));
                ui.radio_value(&mut draft.sort_order, true, t!("정렬 순서"));
                ui.radio_value(&mut draft.sort_order, false, t!("선택 순서"));
                heading(ui, t!("배치:"));
                ui.radio_value(&mut o.at_markers, false, t!("순차적으로"));
                ui.radio_value(&mut o.at_markers, true, t!("번호 없는 마커에"));
                heading(ui, t!("방법:"));
                ui.radio_value(&mut o.insert, true, t!("삽입 편집"));
                ui.radio_value(&mut o.insert, false, t!("덮어쓰기 편집"));
                for (label, value, range) in [
                    (t!("클립 겹침:"), &mut o.overlap, 0..=600),
                    (t!("스틸당 프레임:"), &mut draft.still_frames, 1..=100_000),
                ] {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(label).color(theme::text_dim()));
                        let r = ui.add(egui::DragValue::new(value).range(range).suffix(t!(" 프레임")));
                        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::SpinButton, true, label));
                    });
                }
                heading(ui, tc!("automate", "전환"));
                ui.checkbox(&mut o.audio_transition, t!("기본 오디오 전환 적용"));
                ui.checkbox(&mut o.video_transition, t!("기본 비디오 전환 적용"));
                heading(ui, t!("무시 옵션"));
                ui.checkbox(&mut o.ignore_audio, t!("오디오 무시"));
                ui.checkbox(&mut o.ignore_video, t!("비디오 무시"));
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
                self.automate = None;
                let mut items = self.automate_items();
                if draft.sort_order {
                    let listed = self.shown_order();
                    items.sort_by_key(|id| listed.iter().position(|x| x == id).unwrap_or(usize::MAX));
                }
                self.edit(EditCommand::AutomateToSequence {
                    items,
                    at: self.project.playhead(),
                    still_frames: Some(draft.still_frames),
                    options: draft.options,
                });
            }
            Some(false) => self.automate = None,
            None => self.automate = Some(draft),
        }
    }
}
