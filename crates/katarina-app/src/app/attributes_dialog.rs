//! 편집 ▸ 특성 붙여넣기…(⌥⌘V)·특성 제거… 대화상자(FilmCraft `crates/ui-egui/src/panels/clip_dialogs.rs`의
//! "Paste Attributes"·"Remove Attributes", MIT/Apache-2.0).
//!
//! 비디오 속성(모션, 불투명도, 시간 재매핑), 오디오 속성(볼륨, 채널 볼륨, 패너), 효과(복사한 클립이나 고른 클립에
//! 있는 효과 종류마다)를 확인란으로 고른다. 처음에는 있는 것이 모두 켜져 있고, 복사한(고른) 클립에 영상이 없으면
//! 비디오 속성을, 소리가 없으면 오디오 속성을 고를 수 없다. 붙여넣기는 "속성 시간 비율 조정"도 고른다.
//! 확인하면 고른 클립과 연결 클립이 한 번의 편집으로 바뀐다.

use eframe::egui::{self, Key, RichText};
use katarina_core::attributes::{Attributes, is_attribute_effect};
use katarina_core::{Clip, EditCommand, FxKind, TrackKind};
use katarina_i18n::{t, t_dyn};

use super::{Action, KatarinaApp};
use crate::theme;

/// 대화상자의 입력.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct AttributesDraft {
    /// 특성 제거인지(아니면 붙여넣기).
    remove: bool,
    /// 영상·소리 클립이 있는지(그 속성을 고를 수 있는지).
    video: bool,
    audio: bool,
    /// 고를 수 있는 효과 종류.
    offered: Vec<FxKind>,
    what: Attributes,
    scale_times: bool,
}

fn draft(remove: bool, clips: &[(TrackKind, &Clip)]) -> AttributesDraft {
    let video = clips.iter().any(|(k, _)| *k == TrackKind::Video);
    let audio = clips.iter().any(|(k, _)| *k == TrackKind::Audio);
    let mut offered: Vec<FxKind> = Vec::new();
    for fx in clips.iter().flat_map(|(_, c)| &c.fx).filter(|f| is_attribute_effect(f)) {
        if !offered.contains(&fx.kind) {
            offered.push(fx.kind);
        }
    }
    AttributesDraft {
        remove,
        video,
        audio,
        what: Attributes {
            motion: video,
            opacity: video,
            time_remap: video,
            volume: audio,
            channel_volume: audio,
            panner: audio,
            effects: offered.clone(),
        },
        offered,
        scale_times: true,
    }
}

impl KatarinaApp {
    pub(super) fn can_paste_attributes(&self) -> bool {
        !self.clipboard.is_empty() && !self.project.selection().is_empty()
    }

    pub(super) fn open_paste_attributes(&mut self) {
        if self.can_paste_attributes() {
            let clips: Vec<(TrackKind, &Clip)> = self.clipboard.clips.iter().map(|(k, _, c)| (*k, c)).collect();
            self.attributes_dialog = Some(draft(false, &clips));
        }
    }

    pub(super) fn open_remove_attributes(&mut self) {
        let Some(seq) = self.project.sequence() else {
            return;
        };
        let clips: Vec<(TrackKind, &Clip)> = self
            .project
            .selection()
            .iter()
            .filter_map(|id| seq.clip(*id).map(|(t, c)| (t.kind, c)))
            .collect();
        if !clips.is_empty() {
            self.attributes_dialog = Some(draft(true, &clips));
        }
    }

    pub(super) fn attributes_dialog(&mut self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        let Some(mut draft) = self.attributes_dialog.clone() else {
            return;
        };
        let mut done = None;
        let modal = egui::Modal::new(egui::Id::unique("attributes"))
            .frame(egui::Frame::popup(&ctx.global_style()).inner_margin(egui::Margin::same(18)))
            .show(ctx, |ui| {
                ui.set_width(300.0);
                let title = if draft.remove {
                    t!("속성 제거")
                } else {
                    t!("속성 붙여넣기")
                };
                ui.label(RichText::new(title).font(theme::semibold(14.0)).color(theme::text()));
                ui.add_space(8.0);
                // 확인란을 켜면 "남긴다"가 아니라 "지운다"는 뜻이다(FilmCraft와 같다).
                if draft.remove {
                    ui.label(RichText::new(t!("선택한 클립에서 체크한 속성이 제거됩니다.")).color(theme::text_dim()));
                }
                let heading = |ui: &mut egui::Ui, text: &str| {
                    ui.label(RichText::new(text).font(theme::semibold(12.0)).color(theme::text()));
                };
                let what = &mut draft.what;
                heading(ui, t!("비디오 속성"));
                ui.add_enabled_ui(draft.video, |ui| {
                    ui.checkbox(&mut what.motion, t!("모션"));
                    ui.checkbox(&mut what.opacity, t!("불투명도"));
                    ui.checkbox(&mut what.time_remap, t!("시간 재매핑"));
                });
                heading(ui, t!("오디오 속성"));
                ui.add_enabled_ui(draft.audio, |ui| {
                    ui.checkbox(&mut what.volume, t!("볼륨"));
                    ui.checkbox(&mut what.channel_volume, t!("채널 볼륨"));
                    ui.checkbox(&mut what.panner, t!("패너"));
                });
                heading(ui, t!("효과"));
                if draft.offered.is_empty() {
                    ui.label(RichText::new(t!("효과 없음")).color(theme::text_dim()));
                }
                for kind in &draft.offered {
                    let mut on = what.effects.contains(kind);
                    if ui.checkbox(&mut on, t_dyn(kind.name())).changed() {
                        what.effects.retain(|k| k != kind);
                        if on {
                            what.effects.push(*kind);
                        }
                    }
                }
                if !draft.remove {
                    ui.separator();
                    ui.checkbox(&mut draft.scale_times, t!("속성 시간 비율 조정"));
                }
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
                // 고를 수 없는 묶음의 확인란은 꺼서 보낸다.
                let mut what = draft.what;
                what.motion &= draft.video;
                what.opacity &= draft.video;
                what.time_remap &= draft.video;
                what.volume &= draft.audio;
                what.channel_volume &= draft.audio;
                what.panner &= draft.audio;
                let command = if draft.remove {
                    EditCommand::RemoveAttributes { clips, what }
                } else {
                    EditCommand::PasteAttributes {
                        clips,
                        clipboard: self.clipboard.clone(),
                        what,
                        scale_times: draft.scale_times,
                    }
                };
                actions.push(Action::Edit(Box::new(command)));
                self.attributes_dialog = None;
            }
            Some(false) => self.attributes_dialog = None,
            None => self.attributes_dialog = Some(draft),
        }
    }
}
