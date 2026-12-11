//! 텍스트 패널: 대본 탭([`super::transcript_tab`])과 자막 목록(FilmCraft의 텍스트 패널 자막 탭,
//! `crates/ui-egui/src/panels/text.rs`).
//!
//! 자막마다 트랙과 시작·끝 시각, 글을 보여 주고 글을 바로 고친다. 입력란에서 나오면 한 번의 편집
//! (자막 텍스트 편집)으로 남는다. 시각을 누르면 재생 헤드가 그 자막으로 가고 자막이 골라진다. 위의
//! 단추로 재생 헤드 위치에 자막을 더한다. 타임라인에서 자막을 두 번 누르면 그 자막의 입력란으로 온다.
//!
//! 아래의 스타일 줄은 자막 트랙 하나의 모양을 바꾼다(FilmCraft와 같다): 스타일 메뉴(트랙 스타일 복사·붙여넣기),
//! 글꼴, 글꼴 스타일, 크기, 글자 색, 상자, 정렬(왼쪽·가운데·오른쪽), 위치(위·가운데·아래). 트랙이 여럿이면
//! 고를 수 있다.

use eframe::egui::{self, Id, RichText, Ui, vec2};
use katarina_core::{CaptionAlign, CaptionAnchor, CaptionId, CaptionStyle, EditCommand, Sequence, TrackId};
use katarina_i18n::{t, tc, tf};

use super::{Action, KatarinaApp};
use crate::menu::Command;
use crate::text::smpte;
use crate::theme;

pub(super) fn show(app: &mut KatarinaApp, ui: &mut Ui, actions: &mut Vec<Action>) {
    let rect = ui.max_rect().shrink2(vec2(8.0, 6.0));
    // 맨 위: 대본·자막 탭(FilmCraft와 같다).
    let bar = egui::Rect::from_min_size(rect.min, vec2(rect.width(), 22.0));
    let mut tabs = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(bar)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    super::transcript_tab::tabs(app, &mut tabs);
    let rect = egui::Rect::from_min_max(egui::pos2(rect.left(), bar.bottom() + 6.0), rect.max);
    if app.ai.tab.showing_transcript() {
        let mut inner = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(rect)
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        super::transcript_tab::show(app, &mut inner, actions);
        return;
    }
    // 아래: 자막 트랙의 스타일 줄(목록은 그 위까지).
    let styled = app.project.sequence().is_some_and(|s| !s.caption_tracks().is_empty());
    let list = if styled {
        let strip = egui::Rect::from_min_max(egui::pos2(rect.left(), rect.bottom() - 62.0), rect.max);
        let mut bottom = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(strip)
                .layout(egui::Layout::left_to_right(egui::Align::Min).with_main_wrap(true)),
        );
        if let Some(sequence) = app.project.sequence() {
            style_strip(&mut bottom, sequence, actions);
        }
        egui::Rect::from_min_max(rect.min, egui::pos2(rect.right(), strip.top() - 4.0))
    } else {
        rect
    };
    let mut inner = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(list)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    let ui = &mut inner;
    let Some(sequence) = app.project.sequence() else {
        ui.label(RichText::new(t!("시퀀스가 없습니다")).color(theme::text_faint()));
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
        let add = Command::AddCaption;
        let enabled = app.enabled(add);
        if ui
            .add_enabled(enabled, egui::Button::new(t!("+ 자막 추가")))
            .on_hover_text(format!("{} (⌘⌥C)", add.label()))
            .clicked()
        {
            actions.push(Action::Command(add));
        }
    });
    ui.add_space(6.0);
    if rows.is_empty() {
        ui.label(RichText::new(t!("재생 헤드 위치에 자막을 추가하세요(⌘⌥C)")).color(theme::text_faint()));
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
                    .color(if on { theme::accent() } else { theme::text_dim() });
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
                .widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, tf!("자막 글 {id}", id = id.0)));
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

/// 스타일을 고치는 자막 트랙(트랙이 여럿이면 고른 것, 처음은 C1).
fn chosen_track(ui: &Ui, sequence: &Sequence) -> Option<(TrackId, String, CaptionStyle)> {
    let key = Id::unique("caption-style-track");
    let picked: Option<TrackId> = ui.data(|d| d.get_temp(key));
    let tracks = sequence.caption_tracks();
    let t = picked
        .and_then(|id| tracks.iter().find(|t| t.id == id))
        .or(tracks.first())?;
    Some((t.id, t.name.clone(), t.style.clone()))
}

/// 자막 트랙 스타일 줄.
fn style_strip(ui: &mut Ui, sequence: &Sequence, actions: &mut Vec<Action>) {
    let Some((track, name, style)) = chosen_track(ui, sequence) else {
        return;
    };
    ui.spacing_mut().item_spacing = vec2(6.0, 4.0);
    let mut next = style.clone();
    let copied = Id::unique("caption-style-copied");
    // 스타일 메뉴.
    let menu = ui.menu_button(t!("스타일"), |ui| {
        theme::menu_style(ui.style_mut());
        if ui.button(t!("트랙 스타일 복사")).clicked() {
            ui.ctx().data_mut(|d| d.insert_temp(copied, style.clone()));
            ui.close();
        }
        let saved: Option<CaptionStyle> = ui.ctx().data(|d| d.get_temp(copied));
        if ui
            .add_enabled(saved.is_some(), egui::Button::new(t!("트랙 스타일 붙여넣기")))
            .clicked()
        {
            if let Some(s) = saved {
                next = s;
            }
            ui.close();
        }
    });
    menu.response
        .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, t!("자막 스타일 메뉴")));
    // 트랙이 여럿이면 고른다.
    if sequence.caption_tracks().len() > 1 {
        let key = Id::unique("caption-style-track");
        egui::ComboBox::from_id_salt("caption-style-track")
            .selected_text(&name)
            .width(60.0)
            .show_ui(ui, |ui| {
                for t in sequence.caption_tracks() {
                    if ui.selectable_label(t.id == track, &t.name).clicked() {
                        ui.ctx().data_mut(|d| d.insert_temp(key, t.id));
                    }
                }
            });
    }
    let font = egui::ComboBox::from_id_salt("caption-font")
        .width(130.0)
        .height(400.0)
        .selected_text(&next.font)
        .show_ui(ui, |ui| {
            theme::menu_style(ui.style_mut());
            for (family, _) in katarina_text::fonts::families()
                .into_iter()
                .filter(|(f, _)| !f.starts_with('.'))
            {
                if ui
                    .selectable_label(family.eq_ignore_ascii_case(&next.font), &family)
                    .clicked()
                {
                    next.font = family;
                }
            }
        });
    font.response
        .widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, t!("자막 글꼴")));
    let font_style = egui::ComboBox::from_id_salt("caption-font-style")
        .width(100.0)
        .height(300.0)
        .selected_text(&next.font_style)
        .show_ui(ui, |ui| {
            theme::menu_style(ui.style_mut());
            for s in katarina_text::fonts::style_choices(&next.font) {
                if ui.selectable_label(s == next.font_style, &s).clicked() {
                    next.font_style = s;
                }
            }
        });
    font_style
        .response
        .widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, t!("자막 글꼴 스타일")));
    // 크기: 끄는 동안은 고쳐 두었다가 놓을 때 바꾼다.
    let draft_key = Id::unique(("caption-size-draft", track.0));
    let draft: Option<f64> = ui.data(|d| d.get_temp(draft_key));
    let mut size = draft.unwrap_or(f64::from(style.size) / 10.0);
    let size_field = ui.add(
        egui::DragValue::new(&mut size)
            .range(8.0..=200.0)
            .speed(0.5)
            .suffix(" px"),
    );
    size_field.widget_info(|| egui::WidgetInfo::labeled(egui::Role::SpinButton, true, t!("자막 크기")));
    if size_field.changed() {
        ui.data_mut(|d| d.insert_temp(draft_key, size));
    }
    if (size_field.changed() && !size_field.dragged()) || size_field.drag_stopped() {
        next.size = (size * 10.0).round() as i32;
        ui.data_mut(|d| d.remove::<f64>(draft_key));
    }
    let mut rgb = [next.color[0], next.color[1], next.color[2]];
    let swatch = egui::color_picker::color_edit_button_srgb(ui, &mut rgb);
    swatch.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ColorWell, true, t!("자막 글자 색")));
    next.color[..3].copy_from_slice(&rgb);
    ui.checkbox(&mut next.background, t!("상자"));
    ui.label(RichText::new(tc!("align", "정렬")).color(theme::text_dim()));
    for (align, letter, tip) in [
        (CaptionAlign::Left, "L", t!("왼쪽 정렬")),
        (CaptionAlign::Center, "C", t!("가운데 정렬")),
        (CaptionAlign::Right, "R", t!("오른쪽 정렬")),
    ] {
        let r = ui.selectable_label(next.align == align, letter).on_hover_text(tip);
        r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, next.align == align, tip));
        if r.clicked() {
            next.align = align;
        }
    }
    ui.label(RichText::new(tc!("position", "위치")).color(theme::text_dim()));
    for (anchor, letter, tip) in [
        (CaptionAnchor::Top, "T", t!("위치: 위")),
        (CaptionAnchor::Middle, "M", t!("위치: 가운데")),
        (CaptionAnchor::Bottom, "B", t!("위치: 아래")),
    ] {
        let r = ui.selectable_label(next.anchor == anchor, letter).on_hover_text(tip);
        r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, next.anchor == anchor, tip));
        if r.clicked() {
            next.anchor = anchor;
        }
    }
    if next != style {
        actions.push(Action::Edit(Box::new(EditCommand::SetCaptionStyle {
            track,
            style: Box::new(next),
        })));
    }
}
