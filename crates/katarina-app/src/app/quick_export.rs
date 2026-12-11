//! 빠른 내보내기(FilmCraft `crates/ui-egui/src/panels/export_mode/quick.rs`, `engine/export_tools.rs`).
//!
//! 상단 바의 단추로 여는 작은 창(340): 파일 이름과 위치, 사전 설정(즐겨찾기, 그다음 소스와 일치·웹 및 소셜),
//! 예상 파일 크기, 내보내기 단추. 사전 설정은 이번 실행에서 마지막으로 쓴 것(없으면 기본)으로 시작한다. 파일
//! 이름은 시퀀스 이름이고, 사전 설정을 바꾸면 확장자만 바뀐다. 위치는 저장한 프로젝트의 폴더, 없으면 동영상
//! 폴더(없으면 홈), 없으면 임시 폴더다. 범위는 시작·끝 표시를 따른다. 내보내기는 내보내기 화면과 같은 작업으로
//! 돌고(덮어쓰지 않는다) 상태 표시줄에 진행률이 보인다.

use std::path::{Path, PathBuf};

use eframe::egui::{self, Color32, Pos2, RichText, vec2};
use katarina_core::SeqFrame;
use katarina_export::{DEFAULT_PRESET, preset_key};
use katarina_i18n::{t, t_dyn, tf};

use super::export_page::{ExportForm, bytes_text, file_safe};
use super::{KatarinaApp, MessageKind};
use crate::export_presets::ExportPreset;
use crate::theme;

/// 빠른 내보내기 창의 입력.
pub(super) struct QuickExport {
    /// 창의 왼쪽 위(단추 아래).
    anchor: Pos2,
    preset: String,
    name: String,
    folder: String,
    /// 방금 열었다(연 누름은 창 바깥 누름이 아니다).
    fresh: bool,
}

/// 이름의 확장자를 `ext`로: 사전 설정의 확장자(`known`)면 바꾸고, 없으면 붙이고, 다른 것이면 뒤에 붙인다.
fn with_extension(name: &str, ext: &str, known: &[&str]) -> String {
    let current = Path::new(name).extension().and_then(|e| e.to_str()).unwrap_or("");
    if current.eq_ignore_ascii_case(ext) {
        name.to_string()
    } else if !current.is_empty() && known.iter().any(|k| k.eq_ignore_ascii_case(current)) {
        Path::new(name).with_extension(ext).to_string_lossy().into_owned()
    } else {
        format!("{name}.{ext}")
    }
}

impl KatarinaApp {
    /// 상단 바의 빠른 내보내기 단추: 창을 열거나 닫는다. 시퀀스가 없으면 알린다.
    pub(super) fn toggle_quick_export(&mut self, anchor: Pos2) {
        if self.quick.take().is_some() {
            return;
        }
        let Some(sequence) = self.project.sequence() else {
            self.say(MessageKind::Error, t!("빠른 내보내기: 먼저 시퀀스를 여세요"));
            return;
        };
        let preset = self
            .quick_preset
            .clone()
            .filter(|p| self.presets.find(p).is_some())
            .unwrap_or_else(|| DEFAULT_PRESET.to_string());
        let ext = self.presets.find(&preset).map_or("mp4", |p| p.settings.extension());
        let folder = self
            .project_path
            .as_ref()
            .and_then(|p| p.parent())
            .map(Path::to_path_buf)
            .or_else(|| self.services.export_folder.clone())
            .unwrap_or_else(std::env::temp_dir);
        self.quick = Some(QuickExport {
            anchor,
            name: format!("{}.{ext}", file_safe(&sequence.name)),
            preset,
            folder: folder.display().to_string(),
            fresh: true,
        });
    }

    /// 빠른 내보내기의 사전 설정: 즐겨찾기, 그다음 소스와 일치·웹 및 소셜의 내장 사전 설정.
    fn quick_presets(&self) -> Vec<ExportPreset> {
        let all = self.presets.all();
        let mut list: Vec<ExportPreset> = all
            .iter()
            .filter(|p| self.presets.is_favorite(&p.name))
            .cloned()
            .collect();
        for preset in all
            .into_iter()
            .filter(|p| p.builtin && matches!(p.category.as_str(), "소스와 일치" | "웹 및 소셜"))
        {
            if !list.iter().any(|p| preset_key(&p.name) == preset_key(&preset.name)) {
                list.push(preset);
            }
        }
        list
    }

    /// 빠른 내보내기 창이 열려 있는지.
    pub fn is_quick_export_open(&self) -> bool {
        self.quick.is_some()
    }

    pub(super) fn quick_export_popup(&mut self, ctx: &egui::Context) {
        let Some(mut q) = self.quick.take() else { return };
        let Some(sequence) = self.project.sequence() else {
            return;
        };
        let presets = self.quick_presets();
        let marked = !sequence.marks().is_empty();
        let chosen = self.presets.find(&q.preset);
        // 예상 크기: 시작·끝 표시가 있으면 그 구간.
        let estimate = chosen.as_ref().and_then(|p| {
            let mut plan = self.project.render_plan().ok()?;
            if marked {
                let (start, end) = sequence.marked_range();
                plan = plan.slice(start, SeqFrame(end.0.max(start.0 + 1)));
            }
            p.settings.estimated_bytes(&plan)
        });
        let busy = !self.can_export();
        let (mut go, mut close, mut browse) = (false, false, false);
        let mut picked: Option<ExportPreset> = None;
        let area = egui::Area::new(egui::Id::unique("quick-export"))
            .order(egui::Order::Foreground)
            .fixed_pos(q.anchor)
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.set_width(340.0);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(t!("빠른 내보내기")).strong().size(14.0));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            close |= ui.small_button(t!("닫기")).clicked();
                        });
                    });
                    ui.add_enabled_ui(!busy, |ui| {
                        ui.label(
                            RichText::new(t!("파일 이름 및 위치"))
                                .size(11.5)
                                .color(theme::text_dim()),
                        );
                        let r = ui.add(egui::TextEdit::singleline(&mut q.name).desired_width(f32::INFINITY));
                        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, t!("파일 이름")));
                        browse = ui
                            .link(RichText::new(&q.folder).size(11.5))
                            .on_hover_text(t!("위치"))
                            .clicked();
                        ui.add_space(4.0);
                        ui.label(RichText::new(t!("사전 설정")).size(11.5).color(theme::text_dim()));
                        egui::ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
                            for preset in &presets {
                                let selected = preset_key(&preset.name) == preset_key(&q.preset);
                                let r = ui
                                    .add(
                                        egui::Button::selectable(selected, t_dyn(&preset.name))
                                            .min_size(vec2(320.0, 0.0)),
                                    )
                                    .on_hover_text(t_dyn(&preset.description));
                                if r.clicked() {
                                    picked = Some(preset.clone());
                                }
                            }
                        });
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new(tf!(
                                "예상 파일 크기: {size}",
                                size = estimate.map_or_else(|| "–".to_string(), bytes_text)
                            ))
                            .size(11.5)
                            .color(theme::text_dim()),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let button = egui::Button::new(RichText::new(t!("내보내기")).color(Color32::WHITE))
                                .fill(theme::accent())
                                .corner_radius(12.0)
                                .min_size(vec2(90.0, 26.0));
                            go = ui.add_enabled(!q.name.trim().is_empty(), button).clicked();
                        });
                    });
                });
            });
        // 사전 설정을 바꾸면 이름의 확장자도 바뀐다(고친 이름은 그대로).
        if let Some(preset) = picked {
            let known: Vec<&str> = self.presets.all().iter().map(|p| p.settings.extension()).collect();
            q.name = with_extension(q.name.trim(), preset.settings.extension(), &known);
            q.preset = preset.name;
        }
        if browse && let Some(folder) = (self.services.pick_export_folder)(Path::new(&q.folder)) {
            q.folder = folder.display().to_string();
        }
        let elsewhere = area.response.clicked_elsewhere() && !std::mem::take(&mut q.fresh);
        if go && !busy && self.quick_export(&q) {
            return;
        }
        if !(close || elsewhere) {
            self.quick = Some(q);
        }
    }

    /// 빠른 내보내기를 시작한다. 시작했으면 `true`.
    fn quick_export(&mut self, q: &QuickExport) -> bool {
        let (Some(preset), Some(sequence)) = (self.presets.find(&q.preset), self.project.sequence()) else {
            return false;
        };
        let mut form = ExportForm::quick(
            &preset,
            q.name.trim().to_string(),
            q.folder.clone(),
            !sequence.marks().is_empty(),
        );
        // 숨은 x264 속도는 내보내기 화면의 것을 쓴다.
        form.settings.preset = self.export_form.settings.preset.clone();
        let saved = std::mem::replace(&mut self.export_form, form);
        let prepared = self.prepare_export();
        self.export_form = saved;
        let prepared = match prepared {
            Ok(prepared) => prepared,
            Err(error) => {
                self.say(MessageKind::Error, error);
                return false;
            }
        };
        let path: PathBuf = prepared.destination.clone();
        if !self.start_prepared(prepared) {
            return false;
        }
        self.quick_preset = Some(preset.name);
        self.say(MessageKind::Info, tf!("빠른 내보내기: {path}", path = path.display()));
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_preset_change_swaps_only_a_known_extension() {
        let known = ["mp4", "mov", "wav"];
        assert_eq!(with_extension("시퀀스 01.mp4", "mov", &known), "시퀀스 01.mov");
        assert_eq!(with_extension("시퀀스 01.MP4", "mp4", &known), "시퀀스 01.MP4");
        assert_eq!(with_extension("내 영상", "mp4", &known), "내 영상.mp4");
        assert_eq!(with_extension("v1.2", "mp4", &known), "v1.2.mp4");
    }
}
