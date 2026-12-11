//! 클립 ▸ 수정 ▸ 타임코드… 창(FilmCraft `crates/ui-egui/src/panels/clip_dialogs.rs`의 "Modify Clip:
//! Timecode"와 `crates/engine/src/clip_ops/subclip.rs`의 `modify_timecode`, MIT/Apache-2.0): 파일에서 온 항목의
//! 시작 타임코드와 테이프 이름을 정한다. "파일 타임코드 사용"을 켜면 파일에 적힌 타임코드로 되돌린다. 대상은
//! 프로젝트 패널에 포커스가 있으면 고른 항목, 아니면 타임라인에서 고른 클립의 원본(없으면 고른 항목)이다.

use eframe::egui::{self, Key, RichText};
use katarina_core::{AssetId, EditCommand, MediaKind};
use katarina_i18n::t;

use super::KatarinaApp;
use crate::dock::Panel;
use crate::theme;

/// 창의 입력.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct TimecodeDraft {
    asset: AssetId,
    timecode: String,
    tape_name: String,
    /// 파일 타임코드 사용.
    file: bool,
}

impl KatarinaApp {
    /// 타임코드를 바꿀 항목(파일에서 온 것만).
    pub(super) fn timecode_target(&self) -> Option<AssetId> {
        let clip = || self.selected_clips().first().map(|c| c.asset);
        let id = match self.focused_panel() {
            Some(Panel::Project) => self.chosen_item(),
            _ => clip().or_else(|| self.chosen_item()),
        }?;
        let asset = self.project.asset(id)?;
        let file = asset.info.synthetic.is_none()
            && !matches!(
                asset.info.kind,
                MediaKind::Sequence | MediaKind::Graphic | MediaKind::Synthetic
            );
        file.then_some(id)
    }

    pub(super) fn open_timecode_dialog(&mut self) {
        let Some(asset) = self.timecode_target().and_then(|id| self.project.asset(id)) else {
            return;
        };
        self.timecode_draft = Some(TimecodeDraft {
            asset: asset.id,
            timecode: asset.start_timecode().unwrap_or("00:00:00:00").to_string(),
            tape_name: asset.tape_name.clone().unwrap_or_default(),
            file: asset.timecode.is_none(),
        });
    }

    pub(super) fn timecode_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.timecode_draft.clone() else {
            return;
        };
        let valid = draft.file || katarina_core::parse_timecode(&draft.timecode).is_some();
        let mut done = None;
        let modal = egui::Modal::new(egui::Id::unique("modify timecode"))
            .frame(egui::Frame::popup(&ctx.global_style()).inner_margin(egui::Margin::same(18)))
            .show(ctx, |ui| {
                ui.set_width(300.0);
                ui.label(
                    RichText::new(t!("클립 수정: 타임코드"))
                        .font(theme::semibold(14.0))
                        .color(theme::text()),
                );
                ui.add_space(8.0);
                let dim = |text: &str| RichText::new(text).color(theme::text_dim());
                ui.add_enabled_ui(!draft.file, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(dim(t!("타임코드 설정:")));
                        let r = ui.add(egui::TextEdit::singleline(&mut draft.timecode).desired_width(120.0));
                        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, t!("타임코드 설정:")));
                    });
                });
                ui.horizontal(|ui| {
                    ui.label(dim(t!("테이프 이름:")));
                    let r = ui.add(egui::TextEdit::singleline(&mut draft.tape_name).desired_width(200.0));
                    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, t!("테이프 이름:")));
                });
                ui.checkbox(&mut draft.file, t!("파일 타임코드 사용"));
                if let Some(pressed) = super::tracks_dialog::buttons(ui, valid) {
                    done = Some(pressed);
                }
            });
        if valid && ctx.input(|i| i.key_pressed(Key::Enter)) && !ctx.egui_wants_keyboard_input() {
            done = Some(true);
        }
        if modal.should_close() {
            done = Some(false);
        }
        match done {
            Some(true) => {
                self.timecode_draft = None;
                self.edit(EditCommand::ModifyTimecode {
                    asset: draft.asset,
                    timecode: (!draft.file).then(|| draft.timecode.trim().to_string()),
                    tape_name: draft.tape_name,
                });
            }
            Some(false) => self.timecode_draft = None,
            None => self.timecode_draft = Some(draft),
        }
    }
}
