//! 클립 ▸ 수정 ▸ 오디오 채널… 대화상자(Shift+G, FilmCraft `crates/ui-egui/src/panels/clip_dialogs.rs`의
//! "Modify Clip: Audio Channels")와 클립 ▸ 오디오 옵션 ▸ 모노로 분리.
//!
//! - **프로젝트 항목**(프로젝트 패널에 포커스가 있거나 타임라인에서 고른 오디오 클립이 없을 때, 고른 항목에 소리가
//!   있으면): 클립 채널 형식(모노·스테레오·5.1·적응형, 고르면 클립들이 그 형식의 기본 맵으로 바뀐다), 오디오 클립
//!   수(1–원본 채널 수), 클립마다 재생할 미디어 소스 채널의 표. 확인하면 그 원본의 맵이 바뀐다(이미 놓인 클립은
//!   그대로). 클립마다 채널이 하나 이상이어야 한다.
//! - **타임라인 클립**: 고른 오디오 클립들이 재생할 소스 채널(FilmCraft처럼 원본과 상관없이 채널 1·2를 보이고 둘 다
//!   골라진 채로 연다). 아무것도 고르지 않으면 기본(첫 두 채널)이다.
//!
//! Esc는 취소, Enter는 확인이다.

use eframe::egui::{self, Key, RichText};
use katarina_core::{AssetId, AudioChannels, ChannelMap, ClipId, EditCommand, MediaKind, TrackKind};
use katarina_i18n::{t, t_dyn, tf};

use super::{Action, KatarinaApp};
use crate::dock::Panel;
use crate::theme;

/// 바꿀 대상.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum ChannelsTarget {
    /// 프로젝트 항목과 그 원본의 채널 수.
    Item(AssetId, u16),
    /// 타임라인에서 고른 오디오 클립들.
    Clips(Vec<ClipId>),
}

/// 대화상자의 입력.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ChannelsDraft {
    target: ChannelsTarget,
    format: AudioChannels,
    /// 항목: 오디오 클립마다의 채널. 클립: 첫 줄만 쓴다.
    clips: Vec<Vec<u16>>,
}

impl KatarinaApp {
    /// 프로젝트 패널에서 고른 항목 가운데 소리가 있는 파일 원본과 그 채널 수.
    fn chosen_audio_item(&self) -> Option<(AssetId, u16)> {
        let asset = self.project.asset(self.chosen_item()?)?;
        if matches!(
            asset.info.kind,
            MediaKind::Sequence | MediaKind::Graphic | MediaKind::Synthetic
        ) {
            return None;
        }
        Some((asset.id, asset.info.audio.as_ref()?.channels))
    }

    /// 타임라인에서 고른 오디오 트랙의 클립들.
    fn selected_audio_clips(&self) -> Vec<ClipId> {
        let Some(seq) = self.project.sequence() else {
            return Vec::new();
        };
        self.project
            .selection()
            .iter()
            .copied()
            .filter(|id| seq.clip(*id).is_some_and(|(t, _)| t.kind == TrackKind::Audio))
            .collect()
    }

    /// 오디오 채널…이 바꿀 대상: 프로젝트 패널에 포커스가 있으면 고른 항목, 아니면 타임라인의 오디오 클립(없으면
    /// 고른 항목).
    pub(super) fn channels_target(&self) -> Option<ChannelsTarget> {
        let item = || self.chosen_audio_item().map(|(id, n)| ChannelsTarget::Item(id, n));
        if self.focused_panel() == Some(Panel::Project) {
            return item();
        }
        let clips = self.selected_audio_clips();
        if clips.is_empty() {
            item()
        } else {
            Some(ChannelsTarget::Clips(clips))
        }
    }

    /// 모노로 분리할 프로젝트 항목.
    pub(super) fn breakout_target(&self) -> Option<AssetId> {
        self.chosen_audio_item().map(|(id, _)| id)
    }

    pub(super) fn open_channels_dialog(&mut self) {
        let Some(target) = self.channels_target() else {
            return;
        };
        let (format, clips) = match &target {
            ChannelsTarget::Item(id, n) => {
                let map = self
                    .project
                    .asset(*id)
                    .and_then(|a| a.channel_map.clone())
                    .unwrap_or_else(|| ChannelMap::for_format(AudioChannels::Stereo, *n));
                (map.format, map.clips)
            }
            ChannelsTarget::Clips(_) => (AudioChannels::Stereo, vec![vec![0, 1]]),
        };
        self.channels_dialog = Some(ChannelsDraft { target, format, clips });
    }

    pub(super) fn audio_channels_dialog(&mut self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        let Some(mut draft) = self.channels_dialog.clone() else {
            return;
        };
        let mut done = None;
        // 항목의 맵이 맞지 않으면 빨간 글로 알리고 확인을 막는다.
        let error = match draft.target {
            ChannelsTarget::Item(_, n) => {
                let map = ChannelMap {
                    format: draft.format,
                    clips: draft.clips.clone(),
                };
                (!map.fits(n)).then(|| tf!("오디오 클립마다 채널 1–{n} 가운데 하나 이상을 고르세요.", n))
            }
            ChannelsTarget::Clips(_) => None,
        };
        let frame = egui::Frame::popup(&ctx.global_style()).inner_margin(egui::Margin::same(18));
        let modal = egui::Modal::new(egui::Id::unique("audio-channels"))
            .frame(frame)
            .show(ctx, |ui| {
                ui.set_width(360.0);
                ui.label(
                    RichText::new(t!("클립 수정: 오디오 채널"))
                        .font(theme::semibold(14.0))
                        .color(theme::text()),
                );
                ui.add_space(8.0);
                match draft.target {
                    ChannelsTarget::Item(_, n) => item_form(ui, &mut draft, n),
                    ChannelsTarget::Clips(_) => clips_form(ui, &mut draft),
                }
                if let Some(error) = &error {
                    ui.add_space(6.0);
                    ui.colored_label(egui::Color32::from_rgb(0xe0, 0x60, 0x60), error);
                }
                if let Some(pressed) = super::tracks_dialog::buttons(ui, error.is_none()) {
                    done = Some(pressed);
                }
            });
        if ctx.input(|i| i.key_pressed(Key::Enter) && !i.pointer.any_down()) && error.is_none() {
            done = Some(true);
        }
        if modal.should_close() {
            done = Some(false);
        }
        match done {
            Some(true) => {
                let command = match &draft.target {
                    ChannelsTarget::Item(asset, _) => EditCommand::SetChannelMap {
                        asset: *asset,
                        map: Some(ChannelMap {
                            format: draft.format,
                            clips: draft.clips.clone(),
                        }),
                    },
                    ChannelsTarget::Clips(clips) => EditCommand::SetClipChannels {
                        clips: clips.clone(),
                        channels: draft.clips.first().cloned().unwrap_or_default(),
                    },
                };
                actions.push(Action::Edit(Box::new(command)));
                self.channels_dialog = None;
            }
            Some(false) => self.channels_dialog = None,
            None => self.channels_dialog = Some(draft),
        }
    }
}

/// 체크 상자 하나: 켜면 그 채널을 넣고(차례대로), 끄면 뺀다.
fn channel_box(ui: &mut egui::Ui, channels: &mut Vec<u16>, c: u16, text: &str, name: &str) {
    let mut on = channels.contains(&c);
    let r = ui.checkbox(&mut on, text);
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, on, name));
    if r.changed() {
        if on {
            channels.push(c);
            channels.sort_unstable();
        } else {
            channels.retain(|x| *x != c);
        }
    }
}

/// 프로젝트 항목: 클립 채널 형식, 오디오 클립 수, 미디어 소스 채널 표.
fn item_form(ui: &mut egui::Ui, draft: &mut ChannelsDraft, n: u16) {
    ui.horizontal(|ui| {
        ui.label(t!("클립 채널 형식:"));
        for format in AudioChannels::ALL {
            let r = ui.radio(draft.format == format, t_dyn(format.name()));
            r.widget_info(|| {
                egui::WidgetInfo::selected(
                    egui::Role::RadioButton,
                    true,
                    draft.format == format,
                    t_dyn(format.name()),
                )
            });
            if r.clicked() {
                draft.format = format;
                draft.clips = ChannelMap::for_format(format, n).clips;
            }
        }
    });
    ui.horizontal(|ui| {
        ui.label(t!("오디오 클립 수:"));
        let mut count = draft.clips.len() as u32;
        let r = ui.add(egui::DragValue::new(&mut count).range(1..=u32::from(n.max(1))));
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::SpinButton, true, t!("오디오 클립 수")));
        if r.changed() {
            let count = count.max(1) as usize;
            // 새 클립은 다음 채널 하나(마지막 채널을 넘지 않는다).
            while draft.clips.len() < count {
                let c = (draft.clips.len() as u16).min(n.max(1) - 1);
                draft.clips.push(vec![c]);
            }
            draft.clips.truncate(count);
        }
    });
    ui.add_space(4.0);
    ui.label(RichText::new(t!("미디어 소스 채널")).strong());
    egui::Grid::new("audio-channel-matrix").striped(true).show(ui, |ui| {
        ui.label("");
        for c in 0..n {
            ui.label(tf!("채널 {n}", n = c + 1));
        }
        ui.end_row();
        for (ci, channels) in draft.clips.iter_mut().enumerate() {
            ui.label(tf!("클립 {n}", n = ci + 1));
            for c in 0..n {
                let name = tf!("클립 {clip} 채널 {channel}", clip = ci + 1, channel = c + 1);
                channel_box(ui, channels, c, "", &name);
            }
            ui.end_row();
        }
    });
}

/// 타임라인 클립: 재생할 소스 채널(채널 1·2).
fn clips_form(ui: &mut egui::Ui, draft: &mut ChannelsDraft) {
    ui.label(t!("선택한 오디오 클립이 재생할 소스 채널:"));
    if draft.clips.is_empty() {
        draft.clips.push(Vec::new());
    }
    ui.horizontal(|ui| {
        for c in 0..2 {
            let text = tf!("채널 {n}", n = c + 1);
            channel_box(ui, &mut draft.clips[0], c, &text, &text);
        }
    });
}
