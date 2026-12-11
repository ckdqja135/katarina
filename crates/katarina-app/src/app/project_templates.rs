//! 파일 ▸ 템플릿으로 저장…과 파일 ▸ 새로 만들기 ▸ 템플릿에서 프로젝트…(FilmCraft `crates/engine/src/project_tools.rs`의
//! `file.saveAsTemplate`·`file.templates`·`file.newProjectFromTemplate`, 창은 `crates/ui-egui/src/panels/menu_dialogs.rs`,
//! MIT/Apache-2.0).
//!
//! 템플릿은 지금 프로젝트(빈, 시퀀스, 그래픽, 설정…)를 설정 폴더의 `Project Templates/<이름>.katarina`로 쓴 것이다.
//! 같은 이름이 있으면 바꾼다(FilmCraft와 같다). 템플릿에서 만든 프로젝트는 저장한 적 없는 새 프로젝트로 열린다.
//! FilmCraft는 템플릿에서 만들기를 화면에 두지 않아 Katarina가 메뉴와 고르는 창을 더했다.
//!
//! ```text
//!  지금 프로젝트 ──템플릿으로 저장…──▶ Project Templates/주간 영상.katarina
//!                                              │
//!  새로 만들기 ▸ 템플릿에서 프로젝트… ◀──────────┘ 고르면 "제목 없음" 새 프로젝트
//! ```

use std::path::PathBuf;

use eframe::egui::{self, Color32, Key, RichText};
use katarina_i18n::{t, tf};

use super::{KatarinaApp, MessageKind, Then};
use crate::{project_file, theme};

/// 템플릿 폴더의 이름(설정 폴더 안).
const FOLDER: &str = "Project Templates";

/// 열린 창.
pub(super) enum Dialog {
    /// 템플릿으로 저장: 템플릿 이름.
    Save { name: String, focused: bool },
    /// 템플릿에서 프로젝트: 템플릿들(이름, 파일)과 고른 것.
    Pick {
        templates: Vec<(String, PathBuf)>,
        chosen: Option<usize>,
    },
}

/// 파일 이름에 쓸 수 있는 글자만 남긴다(FilmCraft `sanitize`).
fn sanitize(name: &str) -> String {
    name.chars()
        .map(|c| {
            if c.is_alphanumeric() || " -_().".contains(c) {
                c
            } else {
                '_'
            }
        })
        .collect::<String>()
        .trim()
        .trim_matches('.')
        .to_string()
}

impl KatarinaApp {
    /// 프로젝트 템플릿 폴더(설정 파일이 없으면 `None`: 템플릿을 쓸 수 없다).
    fn templates_folder(&self) -> Option<PathBuf> {
        self.services.preferences.as_deref()?.parent().map(|d| d.join(FOLDER))
    }

    pub(super) fn can_use_project_templates(&self) -> bool {
        self.templates_folder().is_some()
    }

    /// 파일 ▸ 템플릿으로 저장…: 이름은 프로젝트 이름으로 시작한다.
    pub(super) fn open_save_template(&mut self) {
        let name = self
            .project_path
            .as_deref()
            .and_then(|p| p.file_stem())
            .map_or_else(|| t!("제목 없음").to_string(), |s| s.to_string_lossy().into_owned());
        self.project_template = Some(Dialog::Save { name, focused: false });
    }

    /// 파일 ▸ 새로 만들기 ▸ 템플릿에서 프로젝트…: 템플릿 폴더의 프로젝트 파일들(이름 순).
    pub(super) fn open_pick_template(&mut self) {
        let mut templates: Vec<(String, PathBuf)> = self
            .templates_folder()
            .and_then(|dir| std::fs::read_dir(dir).ok())
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_file() && p.extension().is_some_and(|x| x == project_file::EXTENSION))
            .map(|p| (p.file_stem().unwrap_or_default().to_string_lossy().into_owned(), p))
            .collect();
        templates.sort_by_key(|(name, _)| name.to_lowercase());
        let chosen = (!templates.is_empty()).then_some(0);
        self.project_template = Some(Dialog::Pick { templates, chosen });
    }

    /// 지금 프로젝트를 템플릿으로 쓴다.
    fn save_template(&mut self, name: &str) {
        let Some(dir) = self.templates_folder() else {
            return;
        };
        let file = sanitize(name);
        if file.is_empty() {
            self.say(MessageKind::Error, t!("이름을 입력하세요."));
            return;
        }
        let path = dir.join(format!("{file}.{}", project_file::EXTENSION));
        let written = std::fs::create_dir_all(&dir).and_then(|()| project_file::write(&path, &self.project));
        match written {
            Ok(()) => self.say(
                MessageKind::Success,
                tf!("프로젝트 템플릿 ‘{name}’을(를) 저장했습니다.", name = file),
            ),
            Err(error) => self.say(MessageKind::Error, tf!("템플릿을 저장하지 못했습니다: {error}", error)),
        }
    }

    /// 템플릿 파일로 저장한 적 없는 새 프로젝트를 연다(저장하지 않은 변경이 있으면 먼저 묻는다).
    pub(super) fn new_from_template(&mut self, path: PathBuf) {
        self.pause();
        match project_file::read(&path) {
            Ok(project) => {
                self.replace_project(project, None);
                // 원본 파일이 없으면 미디어 연결 창으로 묻는다.
                self.open_link_media(true);
                let name = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
                self.say(
                    MessageKind::Info,
                    tf!("템플릿 ‘{name}’에서 새 프로젝트를 만들었습니다.", name),
                );
            }
            Err(error) => self.say(MessageKind::Error, crate::text::project_read_error(&error)),
        }
    }

    pub(super) fn project_template_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut dialog) = self.project_template.take() else {
            return;
        };
        let folder = self.templates_folder();
        // (닫기, 할 일)
        let mut close = false;
        let mut save: Option<String> = None;
        let mut create: Option<PathBuf> = None;
        let mut reveal = false;
        let modal = egui::Modal::new(egui::Id::unique("project-template"))
            .frame(egui::Frame::popup(&ctx.global_style()).inner_margin(egui::Margin::same(18)))
            .show(ctx, |ui| {
                ui.set_width(400.0);
                match &mut dialog {
                    Dialog::Save { name, focused } => {
                        ui.label(
                            RichText::new(t!("템플릿으로 저장"))
                                .font(theme::semibold(14.0))
                                .color(theme::text()),
                        );
                        ui.add_space(8.0);
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(t!("템플릿 이름:")).color(theme::text_dim()));
                            let field = ui.add(egui::TextEdit::singleline(name).desired_width(240.0));
                            field.widget_info(|| {
                                egui::WidgetInfo::labeled(egui::Role::TextInput, true, t!("템플릿 이름"))
                            });
                            if !*focused {
                                field.request_focus();
                                *focused = true;
                            }
                            if field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                                save = Some(name.clone());
                            }
                        });
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new(t!("빈, 시퀀스, 그래픽과 프로젝트 설정이 템플릿에 들어갑니다."))
                                .size(11.0)
                                .color(theme::text_dim()),
                        );
                        ui.add_space(10.0);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let ok = egui::Button::new(RichText::new(t!("저장")).color(Color32::WHITE))
                                .fill(theme::accent());
                            if ui.add_enabled(!sanitize(name).is_empty(), ok).clicked() {
                                save = Some(name.clone());
                            }
                            close |= ui.button(t!("취소")).clicked();
                        });
                    }
                    Dialog::Pick { templates, chosen } => {
                        ui.label(
                            RichText::new(t!("템플릿에서 새 프로젝트"))
                                .font(theme::semibold(14.0))
                                .color(theme::text()),
                        );
                        ui.add_space(8.0);
                        if templates.is_empty() {
                            ui.label(
                                RichText::new(t!(
                                    "저장한 프로젝트 템플릿이 없습니다. 파일 ▸ 템플릿으로 저장…으로 만드세요."
                                ))
                                .color(theme::text_dim()),
                            );
                        }
                        egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                            for (i, (name, path)) in templates.iter().enumerate() {
                                let row = ui.selectable_label(*chosen == Some(i), name.as_str());
                                if row.clicked() {
                                    *chosen = Some(i);
                                }
                                if row.double_clicked() {
                                    create = Some(path.clone());
                                }
                            }
                        });
                        ui.add_space(10.0);
                        ui.horizontal(|ui| {
                            reveal = ui
                                .add_enabled(folder.is_some(), egui::Button::new(t!("템플릿 폴더 보기")))
                                .clicked();
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                let ok = egui::Button::new(RichText::new(t!("만들기")).color(Color32::WHITE))
                                    .fill(theme::accent());
                                if ui.add_enabled(chosen.is_some(), ok).clicked() {
                                    create = chosen.and_then(|i| templates.get(i)).map(|(_, p)| p.clone());
                                }
                                close |= ui.button(t!("취소")).clicked();
                            });
                        });
                    }
                }
            });
        if reveal && let Some(dir) = &folder {
            let _ = std::fs::create_dir_all(dir);
            super::project_panel::reveal(dir);
        }
        if let Some(name) = save {
            self.save_template(name.trim());
            return;
        }
        if let Some(path) = create {
            self.after_saving(Then::FromTemplate(path));
            return;
        }
        if !close && !modal.should_close() {
            self.project_template = Some(dialog);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::sanitize;

    #[test]
    fn template_names_become_safe_file_names() {
        assert_eq!(sanitize(" 주간 영상 (1080p) "), "주간 영상 (1080p)");
        assert_eq!(sanitize("a/b:c*d"), "a_b_c_d");
        assert_eq!(sanitize("..."), "");
        assert_eq!(sanitize(" "), "");
    }
}
