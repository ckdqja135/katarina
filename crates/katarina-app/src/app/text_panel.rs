//! 텍스트 패널: 자막 목록(FilmCraft의 텍스트 패널 자막 탭, `crates/ui-egui/src/panels/text.rs`).
//!
//! 자막마다 트랙과 시작·끝 시각, 글을 보여 주고 글을 바로 고친다. 입력란에서 나오면 한 번의 편집
//! (자막 텍스트 편집)으로 남는다. 시각을 누르면 재생 헤드가 그 자막으로 가고 자막이 골라진다. 위의
//! 단추로 재생 헤드 위치에 자막을 더한다. 타임라인에서 자막을 두 번 누르면 그 자막의 입력란으로 온다.

use eframe::egui::{self, Id, RichText, Ui, vec2};
use katarina_core::{CaptionId, EditCommand};

use super::{Action, KatarinaApp};
use crate::menu::Command;
use crate::text::smpte;
use crate::theme;

pub(super) fn show(app: &mut KatarinaApp, ui: &mut Ui, actions: &mut Vec<Action>) {
    let rect = ui.max_rect().shrink2(vec2(8.0, 6.0));
    let mut inner = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    let ui = &mut inner;
    let Some(sequence) = app.project.sequence() else {
        ui.label(RichText::new("시퀀스가 없습니다").color(theme::TEXT_FAINT));
        return;
    };
    let rate = sequence.frame_rate();
    // (자막, 트랙 이름, 시작, 끝, 글)을 시작 순으로.
    let mut rows: Vec<(CaptionId, String, i64, i64, String)> = sequence
        .caption_tracks()
        .iter()
        .flat_map(|t| {
            t.captions()
                .iter()
                .map(|c| (c.id, t.name.clone(), c.start.0, c.end().0, c.text.clone()))
        })
        .collect();
    rows.sort_by_key(|r| (r.2, r.1.clone()));
    let playhead = app.project.playhead();
    ui.horizontal(|ui| {
        ui.label(RichText::new("자막").font(theme::semibold(12.0)));
        let add = Command::AddCaption;
        let enabled = app.enabled(add);
        if ui
            .add_enabled(enabled, egui::Button::new("+ 자막 추가"))
            .on_hover_text(format!("{} (⌘⌥C)", add.label()))
            .clicked()
        {
            actions.push(Action::Command(add));
        }
    });
    ui.add_space(6.0);
    if rows.is_empty() {
        ui.label(RichText::new("재생 헤드 위치에 자막을 추가하세요(⌘⌥C)").color(theme::TEXT_FAINT));
        return;
    }
    let selected = app.project.selected_captions().to_vec();
    let focus = app.focus_caption.take();
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        for (id, track, start, end, text) in rows {
            let on = selected.contains(&id) || (start <= playhead.0 && playhead.0 < end);
            ui.horizontal(|ui| {
                let stamp = format!("{track}  {} – {}", smpte(start, rate), smpte(end, rate));
                let label = RichText::new(stamp)
                    .size(11.0)
                    .color(if on { theme::ACCENT } else { theme::TEXT_DIM });
                if ui.add(egui::Button::new(label).frame(false)).clicked() {
                    actions.push(Action::Seek(katarina_core::SeqFrame(start)));
                    actions.push(Action::SelectCaption(id, false));
                }
            });
            // 고치는 중이면 입력 중인 글을, 아니면 자막 글을 보인다.
            let mut draft = match &app.caption_edit {
                Some((editing, draft)) if *editing == id => draft.clone(),
                _ => text.clone(),
            };
            let field = egui::TextEdit::multiline(&mut draft)
                .id(Id::unique(("caption-text", id.0)))
                .desired_rows(1)
                .desired_width(ui.available_width());
            let response = ui.add(field);
            response
                .widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, format!("자막 글 {}", id.0)));
            if focus == Some(id) {
                response.request_focus();
                response.scroll_to_me(Some(egui::Align::Center));
            }
            if response.changed() || response.has_focus() {
                app.caption_edit = Some((id, draft.clone()));
            }
            if response.lost_focus() {
                app.caption_edit = None;
                if draft != text {
                    actions.push(Action::Edit(Box::new(EditCommand::SetCaptionText {
                        caption: id,
                        text: draft,
                    })));
                }
            }
            ui.add_space(6.0);
        }
    });
}
