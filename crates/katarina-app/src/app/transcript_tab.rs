//! 텍스트 패널 ▸ 대본(FilmCraft `crates/ui-egui/src/panels/text.rs`의 대본 탭).
//!
//! 보는 시퀀스의 대본을 문단(화자가 바뀌거나 1.5초 이상 쉬는 곳에서 나눈다)으로 보인다. 문단 머리에 화자와 시작
//! 타임코드가 있고, 화자 이름을 누르면 그 이름을 바꾼다(그 원본에서 그 화자의 낱말 모두, 되돌리기 한 단계,
//! FilmCraft의 `transcript.renameSpeaker`). 재생 헤드가 있는 낱말은 강조된다. 낱말을 누르면 재생 헤드가 그
//! 낱말로 가고 낱말이 골라진다(Shift를 누른 채 누르면 고른 곳까지 넓힌다). 고른 낱말 구간은 지울 수 있다(간격 닫기·간격 유지). 위의 찾기는
//! 낱말을 찾아 강조하고 Enter로 다음 찾은 곳으로 간다. 대본이 없으면 받아쓰기 단추가 보인다.

use std::sync::Arc;

use eframe::egui::{self, RichText, Sense, Ui, vec2};
use katarina_core::transcript::{SeqWord, paragraphs, search, word_at, word_range};
use katarina_core::{AssetId, EditCommand, SeqFrame, TICKS_PER_SECOND, Tick};
use katarina_i18n::{t, tc, tf};

use super::{Action, KatarinaApp};
use crate::menu::Command;
use crate::text::smpte;
use crate::theme;

/// 문단을 나누는 쉼(1.5초).
const PARAGRAPH_GAP: i64 = TICKS_PER_SECOND as i64 * 3 / 2;

/// 대본 탭의 상태.
#[derive(Default)]
pub(super) struct TranscriptTab {
    /// 대본 탭을 보는지(처음은 자막 탭).
    transcript: bool,
    query: String,
    /// 찾은 곳 가운데 지금 것.
    hit: usize,
    /// 고른 낱말(처음 누른 것, 마지막으로 누른 것). [`Self::words`]의 번호다.
    selection: Option<(usize, usize)>,
    /// 고를 때의 대본. 대본이 바뀌면 고른 것을 지운다.
    words: Option<Arc<Vec<SeqWord>>>,
    /// 이름을 바꾸는 화자(열린 창).
    rename: Option<Rename>,
}

/// 화자 이름 바꾸기 창의 입력.
struct Rename {
    /// 그 화자의 낱말이 들리는 원본과 그 대본의 화자 번호.
    asset: AssetId,
    speaker: u32,
    name: String,
    /// 입력란에 커서를 두었는지(창을 연 첫 프레임에만 둔다).
    focused: bool,
}

impl TranscriptTab {
    pub(super) fn show_transcript(&mut self) {
        self.transcript = true;
    }

    pub(super) fn showing_transcript(&self) -> bool {
        self.transcript
    }
}

/// 위의 탭: 대본·자막.
pub(super) fn tabs(app: &mut KatarinaApp, ui: &mut Ui) {
    for (transcript, name) in [(true, t!("대본")), (false, t!("자막"))] {
        let on = app.ai.tab.transcript == transcript;
        let r = ui.selectable_label(on, RichText::new(name).font(theme::semibold(12.0)));
        r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, on, name));
        if r.clicked() {
            app.ai.tab.transcript = transcript;
        }
    }
}

pub(super) fn show(app: &mut KatarinaApp, ui: &mut Ui, actions: &mut Vec<Action>) {
    let Some(rate) = app.project.sequence().map(|s| s.frame_rate()) else {
        ui.label(RichText::new(t!("기록을 보려면 시퀀스를 여세요")).color(theme::text_faint()));
        return;
    };
    let words = app.transcript_words();
    let transcribe = app.enabled(Command::Transcribe);
    let transcribing = app.is_transcribing();
    let playhead = app.project.playhead();
    let project = &app.project;
    let tab = &mut app.ai.tab;
    if !tab.words.as_ref().is_some_and(|w| Arc::ptr_eq(w, &words)) {
        tab.selection = None;
        tab.words = Some(words.clone());
    }
    if words.is_empty() {
        let text = if transcribing {
            t!("받아쓰는 중…")
        } else {
            t!("이 시퀀스에는 대본이 없습니다.")
        };
        ui.label(RichText::new(text).color(theme::text_faint()));
        ui.add_space(6.0);
        if !transcribing
            && ui
                .add_enabled(transcribe, egui::Button::new(t!("시퀀스 받아쓰기")))
                .clicked()
        {
            actions.push(Action::Command(Command::Transcribe));
        }
        return;
    }
    let hits = search(&words, &tab.query);
    ui.horizontal(|ui| {
        let field = ui.add(
            egui::TextEdit::singleline(&mut tab.query)
                .hint_text(t!("검색"))
                .desired_width(160.0),
        );
        field.widget_info(|| egui::WidgetInfo::labeled(egui::Role::SearchInput, true, t!("대본 검색")));
        if field.changed() {
            tab.hit = 0;
        }
        let next = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        if !tab.query.trim().is_empty() {
            let shown = if hits.is_empty() {
                tc!("search", "없음").to_string()
            } else {
                format!("{}/{}", tab.hit.min(hits.len() - 1) + 1, hits.len())
            };
            ui.label(RichText::new(shown).size(11.0).color(theme::text_dim()));
        }
        if next && !hits.is_empty() {
            let hit = &hits[tab.hit % hits.len()];
            tab.selection = Some((hit.start, hit.end - 1));
            actions.push(Action::Seek(SeqFrame(rate.tick_to_frame(words[hit.start].start))));
            tab.hit = (tab.hit + 1) % hits.len();
            field.request_focus();
        }
    });
    ui.horizontal_wrapped(|ui| {
        let chosen = tab.selection.and_then(|(a, b)| word_range(&words, a, b, rate));
        for (short, name, lift) in [
            (t!("삭제(간격 닫기)"), t!("선택한 텍스트 구간 삭제 (간격 닫기)"), false),
            (t!("삭제(간격 유지)"), t!("선택한 텍스트 구간 삭제 (간격 유지)"), true),
        ] {
            let r = ui
                .add_enabled(chosen.is_some(), egui::Button::new(short))
                .on_hover_text(name);
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, chosen.is_some(), name));
            if r.clicked()
                && let Some((start, end)) = chosen
            {
                let edit = if lift {
                    EditCommand::Lift { start, end }
                } else {
                    EditCommand::Extract { start, end }
                };
                actions.push(Action::Edit(Box::new(edit)));
                tab.selection = None;
            }
        }
        for (label, name, command) in [
            (t!("추임새 제거"), t!("대본 탭: 추임새 제거"), Command::RemoveFillers),
            (
                t!("자막 만들기"),
                t!("대본 탭: 자막 만들기"),
                Command::CaptionsFromTranscript,
            ),
        ] {
            let r = ui.button(label);
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
            if r.clicked() {
                actions.push(Action::Command(command));
            }
        }
    });
    ui.add_space(6.0);
    let shown_at = Tick(rate.frame_to_tick(playhead.0 + 1).0 - 1);
    let current = word_at(&words, shown_at);
    let selected = tab.selection.map(|(a, b)| a.min(b)..=a.max(b));
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        for para in paragraphs(&words, Tick(PARAGRAPH_GAP)) {
            let first = &words[para.start];
            let at = smpte(rate.tick_to_frame(first.start), rate);
            // 화자 이름과 그 원본 대본의 화자 번호(이름은 늘 대본의 화자에서 나온다).
            let speaker = first.speaker.as_ref().and_then(|name| {
                let index = project.transcript(first.asset)?.words.get(first.index)?.speaker?;
                Some((name, index))
            });
            ui.horizontal(|ui| {
                if let Some((name, index)) = speaker {
                    let text = RichText::new(name).size(11.0).color(theme::text_dim()).strong();
                    let r = ui
                        .add(egui::Label::new(text).sense(Sense::click()))
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text(t!("화자 이름 바꾸기"));
                    r.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::Role::Button, true, tf!("화자 이름 바꾸기: {name}", name))
                    });
                    if r.clicked() {
                        tab.rename = Some(Rename {
                            asset: first.asset,
                            speaker: index,
                            name: name.clone(),
                            focused: false,
                        });
                    }
                }
                ui.label(RichText::new(at).size(11.0).color(theme::text_dim()));
            });
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(4.0, 2.0);
                for i in para {
                    let w = &words[i];
                    let mut text = RichText::new(&w.text).size(13.0);
                    text = text.color(if current == Some(i) {
                        theme::playhead()
                    } else {
                        theme::text()
                    });
                    if selected.as_ref().is_some_and(|s| s.contains(&i)) {
                        text = text.background_color(theme::accent());
                    } else if hits.iter().any(|h| h.contains(&i)) {
                        text = text.background_color(theme::pressed());
                    }
                    let r = ui.add(egui::Label::new(text).sense(Sense::click()));
                    if r.clicked() {
                        let extend = ui.input(|input| input.modifiers.shift);
                        tab.selection = match tab.selection {
                            Some((a, _)) if extend => Some((a, i)),
                            _ => Some((i, i)),
                        };
                        actions.push(Action::Seek(SeqFrame(rate.tick_to_frame(w.start))));
                    }
                }
            });
            ui.add_space(6.0);
        }
    });
}

/// 화자 이름 바꾸기 창: 바꾸면 그 원본 대본에서 그 화자의 이름을 바꾼다(되돌리기 한 단계).
pub(super) fn rename_dialog(app: &mut KatarinaApp, ctx: &egui::Context) {
    let Some(rename) = &mut app.ai.tab.rename else {
        return;
    };
    let (mut apply, mut cancel) = (false, false);
    let frame = egui::Frame::popup(&ctx.global_style()).inner_margin(egui::Margin::same(18));
    let modal = egui::Modal::new(egui::Id::unique("rename-speaker"))
        .frame(frame)
        .show(ctx, |ui| {
            ui.set_width(320.0);
            ui.label(
                RichText::new(t!("화자 이름 바꾸기"))
                    .font(theme::semibold(14.0))
                    .color(theme::text()),
            );
            ui.add_space(8.0);
            let field = ui.add(egui::TextEdit::singleline(&mut rename.name).desired_width(280.0));
            field.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, t!("화자 이름")));
            if !rename.focused {
                field.request_focus();
                rename.focused = true;
            }
            let ready = !rename.name.trim().is_empty();
            let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                apply = ui
                    .add_enabled(ready, egui::Button::new(tc!("rename", "바꾸기")))
                    .clicked()
                    || (ready && enter);
                cancel = ui.button(t!("취소")).clicked();
            });
        });
    if apply {
        if let Some(Rename {
            asset, speaker, name, ..
        }) = app.ai.tab.rename.take()
        {
            app.edit(EditCommand::RenameSpeaker { asset, speaker, name });
        }
    } else if cancel || modal.should_close() {
        app.ai.tab.rename = None;
    }
}
