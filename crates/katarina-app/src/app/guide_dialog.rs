//! 보기 ▸ 안내선 추가…와 안내선 템플릿 창들(FilmCraft `crates/ui-egui/src/panels/monitor_view.rs`의
//! `GuideDialog`, MIT/Apache-2.0): 방향과 위치를 골라 안내선 더하기, 보는 모니터의 안내선을 이름 붙여 템플릿으로
//! 저장하기(같은 이름은 바꾼다), 저장한 템플릿을 적용하거나 삭제하기. 템플릿은 설정 파일에 남아 모든
//! 프로젝트에서 쓴다.

use eframe::egui::{self, Key, RichText};

use katarina_i18n::t;

use super::KatarinaApp;
use crate::guides::{Guide, GuideTemplate};
use crate::monitor::{MonitorKind, MonitorView};
use crate::theme;

/// 열린 안내선 창과 그 입력(어느 모니터에 쓰는지).
#[derive(Clone, Debug, PartialEq)]
pub(super) enum GuideDialog {
    Add { kind: MonitorKind, guide: Guide },
    Save { kind: MonitorKind, name: String },
    Manage { kind: MonitorKind, selected: Option<usize> },
}

/// 창에서 누른 것.
enum Act {
    Add(MonitorKind, Guide),
    Save(MonitorKind, String),
    Apply(MonitorKind, usize),
    Delete(usize),
}

impl KatarinaApp {
    /// 보는 모니터의 화면 크기(픽셀): 프로그램은 시퀀스, 소스는 연 원본.
    fn monitor_picture(&self, kind: MonitorKind) -> Option<(u32, u32)> {
        match kind {
            MonitorKind::Program => self.project.sequence().map(|s| (s.output().width, s.output().height)),
            MonitorKind::Source => self.source.as_ref().and_then(|s| s.picture),
        }
    }

    fn monitor_view_mut(&mut self, kind: MonitorKind) -> &mut MonitorView {
        match kind {
            MonitorKind::Program => &mut self.program_view,
            MonitorKind::Source => &mut self.source_view,
        }
    }

    /// 안내선 추가…: 처음 값은 화면 가운데 세로선.
    pub(super) fn open_add_guide(&mut self) {
        let kind = self.viewed_monitor().0;
        let middle = self.monitor_picture(kind).map_or(960, |(w, _)| w / 2);
        self.guide_dialog = Some(GuideDialog::Add {
            kind,
            guide: Guide {
                vertical: true,
                position: middle as i32,
            },
        });
    }

    /// 안내선을 템플릿으로 저장…: 처음 이름은 "안내선".
    pub(super) fn open_save_guides(&mut self) {
        let kind = self.viewed_monitor().0;
        self.guide_dialog = Some(GuideDialog::Save {
            kind,
            name: t!("안내선").into(),
        });
    }

    pub(super) fn open_manage_guides(&mut self) {
        let kind = self.viewed_monitor().0;
        self.guide_dialog = Some(GuideDialog::Manage { kind, selected: None });
    }

    pub(super) fn guide_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut dialog) = self.guide_dialog.clone() else {
            return;
        };
        let names: Vec<String> = self.prefs.guide_templates.iter().map(|t| t.name.clone()).collect();
        let (mut act, mut close) = (None, false);
        let title = match dialog {
            GuideDialog::Add { .. } => t!("안내선 추가"),
            GuideDialog::Save { .. } => t!("안내선을 템플릿으로 저장"),
            GuideDialog::Manage { .. } => t!("안내선 관리"),
        };
        let modal = egui::Modal::new(egui::Id::unique("guide dialog"))
            .frame(egui::Frame::popup(&ctx.global_style()).inner_margin(egui::Margin::same(18)))
            .show(ctx, |ui| {
                ui.set_width(260.0);
                ui.label(RichText::new(title).font(theme::semibold(14.0)).color(theme::text()));
                ui.add_space(8.0);
                let dim = |text: &str| RichText::new(text).color(theme::text_dim());
                match &mut dialog {
                    GuideDialog::Add { kind, guide } => {
                        ui.horizontal(|ui| {
                            ui.label(dim(t!("방향:")));
                            ui.radio_value(&mut guide.vertical, true, t!("세로"));
                            ui.radio_value(&mut guide.vertical, false, t!("가로"));
                        });
                        ui.horizontal(|ui| {
                            ui.label(dim(t!("위치:")));
                            let r = ui.add(egui::DragValue::new(&mut guide.position).speed(1.0).suffix(" px"));
                            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::SpinButton, true, t!("위치:")));
                        });
                        match super::tracks_dialog::buttons(ui, true) {
                            Some(true) => act = Some(Act::Add(*kind, *guide)),
                            Some(false) => close = true,
                            None => {}
                        }
                    }
                    GuideDialog::Save { kind, name } => {
                        ui.horizontal(|ui| {
                            ui.label(dim(t!("이름:")));
                            let r = ui.text_edit_singleline(name);
                            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, t!("이름:")));
                        });
                        let ok = !name.trim().is_empty();
                        match super::tracks_dialog::buttons(ui, ok) {
                            Some(true) => act = Some(Act::Save(*kind, name.trim().to_string())),
                            Some(false) => close = true,
                            None => {}
                        }
                    }
                    GuideDialog::Manage { kind, selected } => {
                        if names.is_empty() {
                            ui.label(dim(t!("저장된 안내선 템플릿 없음.")));
                        }
                        for (i, name) in names.iter().enumerate() {
                            if ui.selectable_label(*selected == Some(i), name).clicked() {
                                *selected = Some(i);
                            }
                        }
                        ui.separator();
                        ui.horizontal(|ui| {
                            let chosen = selected.filter(|i| *i < names.len());
                            if ui
                                .add_enabled(chosen.is_some(), egui::Button::new(t!("적용")))
                                .clicked()
                                && let Some(i) = chosen
                            {
                                act = Some(Act::Apply(*kind, i));
                            }
                            if ui
                                .add_enabled(chosen.is_some(), egui::Button::new(t!("삭제")))
                                .clicked()
                                && let Some(i) = chosen
                            {
                                act = Some(Act::Delete(i));
                                *selected = None;
                            }
                            close |= ui.button(t!("닫기")).clicked();
                        });
                    }
                }
            });
        let manage = matches!(dialog, GuideDialog::Manage { .. });
        if !manage && ctx.input(|i| i.key_pressed(Key::Enter)) && !ctx.egui_wants_keyboard_input() {
            match &dialog {
                GuideDialog::Add { kind, guide } => act = Some(Act::Add(*kind, *guide)),
                GuideDialog::Save { kind, name } if !name.trim().is_empty() => {
                    act = Some(Act::Save(*kind, name.trim().to_string()))
                }
                _ => {}
            }
        }
        close |= modal.should_close();
        self.guide_dialog = Some(dialog);
        match act {
            Some(Act::Add(kind, guide)) => {
                self.monitor_view_mut(kind).guides_mut().add(guide);
                close = true;
            }
            Some(Act::Save(kind, name)) => {
                let guides = self.monitor_view_mut(kind).guides().list.clone();
                let templates = &mut self.prefs.guide_templates;
                templates.retain(|t| t.name != name);
                templates.push(GuideTemplate { name, guides });
                self.save_prefs();
                close = true;
            }
            Some(Act::Apply(kind, i)) => {
                let guides = self.prefs.guide_templates[i].guides.clone();
                self.monitor_view_mut(kind).guides_mut().apply(&guides);
                close = true;
            }
            Some(Act::Delete(i)) => {
                self.prefs.guide_templates.remove(i);
                self.save_prefs();
            }
            None => {}
        }
        if close {
            self.guide_dialog = None;
        }
    }
}
