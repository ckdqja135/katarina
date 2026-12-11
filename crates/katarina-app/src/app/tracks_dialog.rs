//! 시퀀스 ▸ 트랙 추가… / 트랙 삭제… 대화상자.
//!
//! 구성과 기본값은 FilmCraft(`crates/ui-egui/src/panels/dialogs.rs`, `crates/ui-egui/src/menus.rs`)와
//! 같다. 트랙 추가는 비디오·오디오마다 수량(기본 1)과 배치(기본: 마지막 트랙 뒤)를, 트랙 삭제는
//! 종류마다 지울지와 지울 트랙(모든 빈 트랙이나 한 트랙)을 고른다. 오디오 트랙은 트랙 유형(표준·적응형·
//! 모노)도 고른다. Katarina에 아직 없는 5.1 트랙과 서브믹스 트랙은 넣지 않는다.

use eframe::egui::{self, Color32, ComboBox, DragValue, Key, RichText, Ui};
use katarina_core::{EditCommand, Sequence, Track, TrackChannels, TrackId, TrackKind};
use katarina_i18n::{t, t_dyn, tf};

use super::{Action, KatarinaApp};
use crate::theme;

/// 떠 있는 대화상자와 그 입력.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum TrackDialog {
    Add {
        video: u32,
        /// 새 비디오 트랙 앞에 있을 트랙 수(0이면 첫 트랙 앞).
        video_after: usize,
        audio: u32,
        audio_after: usize,
        /// 새 오디오 트랙의 유형.
        audio_type: TrackChannels,
    },
    Delete {
        video: bool,
        /// 지울 비디오 트랙. `None`이면 모든 빈 트랙.
        video_target: Option<TrackId>,
        audio: bool,
        audio_target: Option<TrackId>,
    },
}

/// 한 번에 더할 수 있는 트랙 수(FilmCraft와 같다).
const MAX_ADDED: u32 = 99;

impl KatarinaApp {
    /// 트랙 추가…: 비디오·오디오 한 트랙씩, 마지막 트랙 뒤에.
    pub(super) fn open_add_tracks(&mut self) {
        let Some(seq) = self.project.sequence() else { return };
        self.track_dialog = Some(TrackDialog::Add {
            video: 1,
            video_after: seq.video_tracks().len(),
            audio: 1,
            audio_after: seq.audio_tracks().len(),
            audio_type: TrackChannels::Stereo,
        });
    }

    pub(super) fn open_delete_tracks(&mut self) {
        self.track_dialog = Some(TrackDialog::Delete {
            video: false,
            video_target: None,
            audio: false,
            audio_target: None,
        });
    }

    pub(super) fn tracks_dialog(&mut self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        let (Some(mut dialog), Some(seq)) = (self.track_dialog, self.project.sequence()) else {
            self.track_dialog = None;
            return;
        };
        let mut done = None;
        let frame = egui::Frame::popup(&ctx.global_style()).inner_margin(egui::Margin::same(18));
        let modal = egui::Modal::new(egui::Id::unique("tracks-dialog"))
            .frame(frame)
            .show(ctx, |ui| {
                ui.set_width(320.0);
                done = match &mut dialog {
                    TrackDialog::Add {
                        video,
                        video_after,
                        audio,
                        audio_after,
                        audio_type,
                    } => add_form(ui, seq, [(video, video_after), (audio, audio_after)], audio_type),
                    TrackDialog::Delete {
                        video,
                        video_target,
                        audio,
                        audio_target,
                    } => delete_form(ui, seq, [(video, video_target), (audio, audio_target)]),
                };
            });
        // Enter는 트랙 추가를 확인한다(입력란에 커서가 없을 때).
        if matches!(dialog, TrackDialog::Add { .. })
            && ctx.input(|i| i.key_pressed(Key::Enter))
            && !ctx.egui_wants_keyboard_input()
        {
            done = Some(true);
        }
        if modal.should_close() {
            done = Some(false);
        }
        match done {
            Some(true) => {
                if let Some(command) = command(seq, dialog) {
                    actions.push(Action::Edit(Box::new(command)));
                }
                self.track_dialog = None;
            }
            Some(false) => self.track_dialog = None,
            None => self.track_dialog = Some(dialog),
        }
    }
}

/// 확인을 눌렀을 때 실행할 편집. 더할 트랙이 없으면 아무것도 하지 않는다(FilmCraft와 같다).
fn command(seq: &Sequence, dialog: TrackDialog) -> Option<EditCommand> {
    match dialog {
        TrackDialog::Add {
            video,
            video_after,
            audio,
            audio_after,
            audio_type,
        } => (video + audio > 0).then_some(EditCommand::AddTracks {
            video: video as usize,
            video_after,
            audio: audio as usize,
            audio_after,
            audio_channels: audio_type,
        }),
        TrackDialog::Delete {
            video,
            video_target,
            audio,
            audio_target,
        } => {
            let pick = |on: bool, tracks: &[Track], target: Option<TrackId>| -> Vec<TrackId> {
                match (on, target) {
                    (false, _) => Vec::new(),
                    (true, Some(id)) => vec![id],
                    (true, None) => tracks.iter().filter(|t| t.clips().is_empty()).map(|t| t.id).collect(),
                }
            };
            let mut tracks = pick(video, seq.video_tracks(), video_target);
            tracks.extend(pick(audio, seq.audio_tracks(), audio_target));
            Some(EditCommand::DeleteTracks { tracks })
        }
    }
}

/// 확인(파란 단추)과 취소. 누른 단추: 확인이면 `Some(true)`.
pub(super) fn buttons(ui: &mut Ui, ok_enabled: bool) -> Option<bool> {
    let mut done = None;
    ui.add_space(10.0);
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        let ok = egui::Button::new(RichText::new(t!("확인")).color(Color32::WHITE)).fill(theme::accent());
        if ui.add_enabled(ok_enabled, ok).clicked() {
            done = Some(true);
        }
        if ui.button(t!("취소")).clicked() {
            done = Some(false);
        }
    });
    done
}

/// 트랙 추가: 비디오와 오디오의 수량과 배치.
fn add_form(
    ui: &mut Ui,
    seq: &Sequence,
    groups: [(&mut u32, &mut usize); 2],
    audio_type: &mut TrackChannels,
) -> Option<bool> {
    ui.label(RichText::new(t!("트랙 추가")).font(theme::semibold(15.0)));
    for ((amount, after), (kind, title)) in groups.into_iter().zip([
        (TrackKind::Video, t!("비디오 트랙 추가")),
        (TrackKind::Audio, t!("오디오 트랙 추가")),
    ]) {
        let tracks = match kind {
            TrackKind::Video => seq.video_tracks(),
            TrackKind::Audio => seq.audio_tracks(),
        };
        ui.add_space(8.0);
        ui.label(RichText::new(title).strong());
        ui.group(|ui| {
            ui.set_width(ui.available_width());
            egui::Grid::new(("add-tracks", title))
                .num_columns(2)
                .spacing([10.0, 6.0])
                .show(ui, |ui| {
                    ui.label(t!("수량"));
                    ui.add(DragValue::new(amount).range(0..=MAX_ADDED).speed(0.1));
                    ui.end_row();
                    ui.label(t!("배치"));
                    *after = (*after).min(tracks.len());
                    let place = |n: usize| match n.checked_sub(1).and_then(|i| tracks.get(i)) {
                        Some(t) => tf!("{name} 뒤", name = t.name),
                        None => t!("첫 트랙 앞").to_string(),
                    };
                    let name = tf!("{title} 배치", title);
                    let response = ComboBox::from_id_salt(("add-tracks-placement", title))
                        .selected_text(place(*after))
                        .width(180.0)
                        .show_ui(ui, |ui| {
                            for n in 0..=tracks.len() {
                                ui.selectable_value(after, n, place(n));
                            }
                        })
                        .response;
                    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, &name));
                    ui.end_row();
                    if kind == TrackKind::Audio {
                        ui.label(t!("트랙 유형"));
                        let response = ComboBox::from_id_salt("add-tracks-type")
                            .selected_text(t_dyn(audio_type.name()))
                            .width(180.0)
                            .show_ui(ui, |ui| {
                                for t in TrackChannels::ALL {
                                    ui.selectable_value(audio_type, t, t_dyn(t.name()));
                                }
                            })
                            .response;
                        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, t!("트랙 유형")));
                        ui.end_row();
                    }
                });
        });
    }
    buttons(ui, true)
}

/// 트랙 삭제: 종류마다 지울지와 지울 트랙(모든 빈 트랙이나 한 트랙).
fn delete_form(ui: &mut Ui, seq: &Sequence, groups: [(&mut bool, &mut Option<TrackId>); 2]) -> Option<bool> {
    ui.label(RichText::new(t!("트랙 삭제")).font(theme::semibold(15.0)));
    let mut any = false;
    for ((on, target), (tracks, title, check)) in groups.into_iter().zip([
        (seq.video_tracks(), t!("비디오 트랙"), t!("비디오 트랙 삭제")),
        (seq.audio_tracks(), t!("오디오 트랙"), t!("오디오 트랙 삭제")),
    ]) {
        ui.add_space(8.0);
        ui.label(RichText::new(title).strong());
        ui.checkbox(on, check);
        any |= *on;
        if target.is_some_and(|id| !tracks.iter().any(|t| t.id == id)) {
            *target = None;
        }
        let shown = |target: Option<TrackId>| match target.and_then(|id| tracks.iter().find(|t| t.id == id)) {
            Some(t) => t.name.clone(),
            None => t!("모든 빈 트랙").to_string(),
        };
        ui.horizontal(|ui| {
            ui.add_space(22.0);
            ui.add_enabled_ui(*on, |ui| {
                let name = tf!("{check} 대상", check);
                let response = ComboBox::from_id_salt(("delete-tracks", title))
                    .selected_text(shown(*target))
                    .width(170.0)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(target, None, t!("모든 빈 트랙"));
                        for t in tracks {
                            ui.selectable_value(target, Some(t.id), &t.name);
                        }
                    })
                    .response;
                response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, *on, &name));
            });
        });
    }
    buttons(ui, any)
}
