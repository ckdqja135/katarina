//! 효과 사전 설정의 대화상자(사전 설정 저장, 이름 바꾸기, 가져오기 결과)와 효과 패널의 사전 설정 가져오기·
//! 내보내기.
//!
//! - **사전 설정 저장**(효과 컨트롤 ▸ 효과 이름의 오른쪽 클릭 메뉴): 이름, 유형(키프레임을 놓는 방법), 설명과,
//!   그 클립의 효과 가운데 담을 것. 오른쪽 클릭한 효과가 처음에 골라져 있고 이름도 그 효과의 이름이다. 영상
//!   클립은 모션·불투명도와 비디오 효과, 소리 클립은 볼륨·채널 볼륨·패너와 오디오 효과를 담을 수 있다.
//! - **가져오기**: 프리미어 `.prfpset`과 Katarina 사전 설정 파일(여러 개를 한 번에). 빼거나 건너뛴 것이 있으면
//!   결과 창에 한 줄씩 보인다.

use eframe::egui::{self, Key, RichText};
use katarina_core::effect_preset::{Fixed, capture};
use katarina_core::{ClipId, EffectPreset, KeyframeMode, TrackKind};
use katarina_i18n::{t, t_dyn, tf};

use super::{Action, KatarinaApp, MessageKind};
use crate::theme;

/// 사전 설정 저장을 연 효과.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Part {
    Motion,
    Opacity,
    Volume,
    ChannelVolume,
    Panner,
    /// 클립의 `n`번째 적용한 효과.
    Fx(usize),
}

/// 열린 대화상자들.
#[derive(Debug, Default)]
pub(super) struct PresetDialogs {
    save: Option<SaveDraft>,
    rename: Option<RenameDraft>,
    /// 가져오기에서 빼거나 건너뛴 것(한 줄씩).
    report: Option<Vec<String>>,
}

#[derive(Clone, Debug)]
struct SaveDraft {
    clip: ClipId,
    kind: TrackKind,
    name: String,
    description: String,
    mode: KeyframeMode,
    fixed: Fixed,
    /// 적용한 효과: 자리, 이름(한국어 원문), 담는지.
    fx: Vec<(usize, &'static str, bool)>,
    error: Option<String>,
    focused: bool,
}

#[derive(Clone, Debug)]
struct RenameDraft {
    path: String,
    name: String,
    focused: bool,
}

impl KatarinaApp {
    /// 효과 컨트롤 ▸ 사전 설정 저장…
    pub(super) fn open_save_preset(&mut self, clip: ClipId, part: Part) {
        let Some((track, found)) = self.project.sequence().and_then(|s| s.clip(clip)) else {
            return;
        };
        let fixed = Fixed {
            motion: part == Part::Motion,
            opacity: part == Part::Opacity,
            volume: part == Part::Volume,
            channel_volume: part == Part::ChannelVolume,
            panner: part == Part::Panner,
        };
        let fx: Vec<(usize, &'static str, bool)> = found
            .fx
            .iter()
            .enumerate()
            .filter(|(_, f)| !f.essential)
            .map(|(i, f)| (i, f.kind.name(), part == Part::Fx(i)))
            .collect();
        let name = match part {
            Part::Motion => t!("모션"),
            Part::Opacity => t!("불투명도"),
            Part::Volume => t!("볼륨"),
            Part::ChannelVolume => t!("채널 볼륨"),
            Part::Panner => t!("패너"),
            Part::Fx(i) => found.fx.get(i).map_or("", |f| t_dyn(f.kind.name())),
        };
        self.preset_dialogs.save = Some(SaveDraft {
            clip,
            kind: track.kind,
            name: name.to_string(),
            description: String::new(),
            mode: KeyframeMode::Scale,
            fixed,
            fx,
            error: None,
            focused: false,
        });
    }

    /// 사용자 사전 설정(폴더 ▸ 이름)의 이름 바꾸기.
    pub(super) fn open_preset_rename(&mut self, path: &str) {
        if let Some(preset) = self.effect_presets.find(path) {
            self.preset_dialogs.rename = Some(RenameDraft {
                path: path.to_string(),
                name: preset.name.clone(),
                focused: false,
            });
        }
    }

    /// 효과 패널 ▸ 사전 설정 가져오기…
    pub(super) fn import_effect_presets(&mut self) {
        let files = (self.services.pick_effect_presets)();
        if files.is_empty() {
            return;
        }
        let mut added = 0;
        let mut lines = Vec::new();
        for file in files {
            match self.effect_presets.import(&file) {
                Ok(read) => {
                    added += read.added;
                    for skipped in read.skipped {
                        lines.push(tf!(
                            "{name}: Katarina에 없는 효과만 있어 건너뛰었습니다: {effects}",
                            name = skipped.name,
                            effects = skipped.effects.join(", ")
                        ));
                    }
                    lines.extend(read.warnings);
                }
                Err(e) => lines.push(e),
            }
        }
        let kind = if added > 0 {
            MessageKind::Success
        } else {
            MessageKind::Error
        };
        self.say(kind, tf!("효과 사전 설정 {n}개를 가져왔습니다.", n = added));
        if !lines.is_empty() {
            self.preset_dialogs.report = Some(lines);
        }
    }

    /// 사전 설정 하나를 파일로 내보낸다.
    pub(super) fn export_effect_preset(&mut self, preset: &EffectPreset) {
        let name = if preset.builtin {
            t_dyn(&preset.name)
        } else {
            preset.name.as_str()
        };
        let suggested = format!("{name}.{}", crate::effect_presets::EXTENSION);
        let Some(to) = (self.services.pick_effect_preset_export)(&suggested) else {
            return;
        };
        match crate::effect_presets::export(std::slice::from_ref(preset), &to) {
            Ok(()) => self.say(
                MessageKind::Success,
                tf!("사전 설정 ‘{name}’을(를) 내보냈습니다.", name),
            ),
            Err(e) => self.say(MessageKind::Error, e),
        }
    }

    pub(super) fn preset_dialogs(&mut self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        self.save_preset_dialog(ctx);
        self.preset_rename_dialog(ctx, actions);
        self.preset_report_dialog(ctx);
    }

    fn save_preset_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.preset_dialogs.save.clone() else {
            return;
        };
        let mut done = None;
        let frame = egui::Frame::popup(&ctx.global_style()).inner_margin(egui::Margin::same(18));
        let modal = egui::Modal::new(egui::Id::unique("save-effect-preset"))
            .frame(frame)
            .show(ctx, |ui| {
                ui.set_width(360.0);
                ui.label(
                    RichText::new(t!("사전 설정 저장"))
                        .font(theme::semibold(14.0))
                        .color(theme::text()),
                );
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new(t!("이름:")).color(theme::text_dim()));
                    let r = ui.add(egui::TextEdit::singleline(&mut draft.name).desired_width(f32::INFINITY));
                    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, t!("이름")));
                    if !draft.focused {
                        r.request_focus();
                        draft.focused = true;
                    }
                });
                ui.add_space(6.0);
                ui.label(RichText::new(t!("유형")).color(theme::text_dim()));
                for mode in KeyframeMode::ALL {
                    ui.radio_value(&mut draft.mode, mode, t_dyn(mode.name()));
                }
                ui.add_space(6.0);
                ui.label(RichText::new(t!("설명")).color(theme::text_dim()));
                let r = ui.add(
                    egui::TextEdit::multiline(&mut draft.description)
                        .desired_rows(3)
                        .desired_width(f32::INFINITY),
                );
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, t!("설명")));
                ui.add_space(6.0);
                ui.label(RichText::new(t!("담을 효과")).color(theme::text_dim()));
                let fixed = &mut draft.fixed;
                let rows: Vec<(&mut bool, &str)> = match draft.kind {
                    TrackKind::Video => vec![(&mut fixed.motion, t!("모션")), (&mut fixed.opacity, t!("불투명도"))],
                    TrackKind::Audio => vec![
                        (&mut fixed.volume, t!("볼륨")),
                        (&mut fixed.channel_volume, t!("채널 볼륨")),
                        (&mut fixed.panner, t!("패너")),
                    ],
                };
                for (on, label) in rows {
                    ui.checkbox(on, label);
                }
                for (_, name, on) in &mut draft.fx {
                    ui.checkbox(on, t_dyn(name));
                }
                if let Some(error) = &draft.error {
                    ui.add_space(6.0);
                    ui.label(RichText::new(error).color(egui::Color32::from_rgb(0xff, 0x80, 0x80)));
                }
                if let Some(pressed) = super::tracks_dialog::buttons(ui, !draft.name.trim().is_empty()) {
                    done = Some(pressed);
                }
            });
        if modal.should_close() {
            done = Some(false);
        }
        match done {
            Some(true) => match self.save_preset(&draft) {
                Ok(()) => {
                    self.preset_dialogs.save = None;
                    let name = draft.name.trim();
                    self.say(
                        MessageKind::Success,
                        tf!("사전 설정 ‘{name}’을(를) 저장했습니다.", name),
                    );
                }
                Err(e) => {
                    draft.error = Some(e);
                    self.preset_dialogs.save = Some(draft);
                }
            },
            Some(false) => self.preset_dialogs.save = None,
            None => self.preset_dialogs.save = Some(draft),
        }
    }

    fn save_preset(&mut self, draft: &SaveDraft) -> Result<(), String> {
        let fx: Vec<usize> = draft.fx.iter().filter(|(.., on)| *on).map(|(i, ..)| *i).collect();
        if draft.fixed == Fixed::default() && fx.is_empty() {
            return Err(t!("담을 효과를 하나 이상 고르세요.").into());
        }
        let sequence = self.project.sequence().ok_or(t!("시퀀스가 없습니다."))?;
        let (_, clip) = sequence.clip(draft.clip).ok_or(t!("클립이 없습니다."))?;
        let output = sequence.output();
        let mut preset = capture(
            clip,
            draft.kind,
            draft.fixed,
            &fx,
            sequence.frame_rate(),
            (output.width, output.height),
        );
        preset.name = draft.name.trim().to_string();
        preset.description = draft.description.trim().to_string();
        preset.mode = draft.mode;
        self.effect_presets.save(preset)
    }

    fn preset_rename_dialog(&mut self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        let Some(mut draft) = self.preset_dialogs.rename.clone() else {
            return;
        };
        let mut done = None;
        let frame = egui::Frame::popup(&ctx.global_style()).inner_margin(egui::Margin::same(18));
        let modal = egui::Modal::new(egui::Id::unique("rename-effect-preset"))
            .frame(frame)
            .show(ctx, |ui| {
                ui.set_width(320.0);
                ui.label(
                    RichText::new(t!("사전 설정 이름 바꾸기"))
                        .font(theme::semibold(14.0))
                        .color(theme::text()),
                );
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new(t!("이름:")).color(theme::text_dim()));
                    let r = ui.add(egui::TextEdit::singleline(&mut draft.name).desired_width(f32::INFINITY));
                    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, t!("이름")));
                    if !draft.focused {
                        r.request_focus();
                        draft.focused = true;
                    }
                    if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                        done = Some(true);
                    }
                });
                if let Some(pressed) = super::tracks_dialog::buttons(ui, !draft.name.trim().is_empty()) {
                    done = Some(pressed);
                }
            });
        if modal.should_close() {
            done = Some(false);
        }
        match done {
            Some(true) => {
                actions.push(Action::SetEffectPresetName(draft.path, draft.name));
                self.preset_dialogs.rename = None;
            }
            Some(false) => self.preset_dialogs.rename = None,
            None => self.preset_dialogs.rename = Some(draft),
        }
    }

    fn preset_report_dialog(&mut self, ctx: &egui::Context) {
        let Some(lines) = &self.preset_dialogs.report else {
            return;
        };
        let mut close = false;
        let frame = egui::Frame::popup(&ctx.global_style()).inner_margin(egui::Margin::same(18));
        let modal = egui::Modal::new(egui::Id::unique("effect-preset-import-report"))
            .frame(frame)
            .show(ctx, |ui| {
                ui.set_width(460.0);
                ui.label(
                    RichText::new(t!("사전 설정 가져오기"))
                        .font(theme::semibold(14.0))
                        .color(theme::text()),
                );
                ui.add_space(6.0);
                ui.label(
                    RichText::new(t!("일부는 Katarina에 없는 효과나 매개변수라 빼거나 바꿨습니다."))
                        .color(theme::text_dim()),
                );
                ui.add_space(6.0);
                egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                    for line in lines {
                        ui.label(RichText::new(line).color(theme::text()));
                    }
                });
                ui.add_space(10.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    close = ui.button(t!("확인")).clicked();
                });
            });
        if close || modal.should_close() {
            self.preset_dialogs.report = None;
        }
    }
}
