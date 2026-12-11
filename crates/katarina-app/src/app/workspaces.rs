//! 창 ▸ 작업 영역의 이 작업 영역에 변경 사항 저장·새 작업 영역으로 저장…·작업 영역 편집…(FilmCraft
//! `crates/ui-egui/src/panels/workspaces.rs`, `crates/ui-egui/src/dock.rs`의 `WorkspacePrefs`, MIT/Apache-2.0).
//!
//! 저장한 배치는 설정 파일 옆 `workspaces.json`에 남고, 지금 작업 영역은 다음에 켤 때 다시 열린다. 기본 작업 영역은
//! 바꾼 배치를 저장할 수 있지만 이름을 바꾸거나 지울 수 없다: 저장한 변경을 지우면 원래 배치로 돌아간다. 사용자
//! 작업 영역은 이름을 바꾸고 지울 수 있다.
//!
//! ```text
//!  창 ▸ 작업 영역 ▸ ✓ 편집 … 모든 패널 / 내 편집(사용자) / 저장된 레이아웃으로 재설정 / 이 작업 영역에 변경 사항 저장 /
//!                   새 작업 영역으로 저장… / 작업 영역 편집…
//! ```

use std::path::PathBuf;

use eframe::egui::{self, Color32, Key, RichText};
use katarina_i18n::{t, tf};
use serde::{Deserialize, Serialize};

use super::{KatarinaApp, MessageKind};
use crate::dock::{SavedWorkspace, WorkspaceId};
use crate::menu::WORKSPACES;
use crate::theme;

/// 작업 영역 파일의 이름(설정 파일과 같은 폴더).
const FILE: &str = "workspaces.json";

/// `workspaces.json`.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct WorkspacesFile {
    version: u32,
    /// 지금 작업 영역(다음에 켤 때 연다).
    current: Option<WorkspaceId>,
    saved: Vec<SavedWorkspace>,
}

/// 열린 창.
pub(super) enum Dialog {
    /// 새 작업 영역으로 저장: 이름.
    SaveAs { name: String, focused: bool },
    /// 작업 영역 편집: 고른 작업 영역과 이름 칸.
    Edit {
        selected: Option<WorkspaceId>,
        name: String,
    },
}

impl KatarinaApp {
    fn workspaces_file(&self) -> Option<PathBuf> {
        self.services.preferences.as_deref()?.parent().map(|d| d.join(FILE))
    }

    /// 작업 영역의 보이는 이름(기본 작업 영역은 지금 언어로).
    pub(super) fn workspace_name(&self, id: &WorkspaceId) -> String {
        match id {
            WorkspaceId::BuiltIn(w) => WORKSPACES
                .iter()
                .find(|(_, b)| b == w)
                .map(|(c, _)| c.label())
                .unwrap_or_default(),
            WorkspaceId::User(name) => name.clone(),
        }
    }

    /// 모든 작업 영역: 기본 작업 영역(메뉴 순서) 다음 사용자 작업 영역(이름 순).
    fn all_workspaces(&self) -> Vec<WorkspaceId> {
        WORKSPACES
            .iter()
            .map(|(_, w)| WorkspaceId::BuiltIn(*w))
            .chain(self.layout.user_workspaces().into_iter().map(WorkspaceId::User))
            .collect()
    }

    /// 켤 때: 저장한 작업 영역을 읽고 지난번 작업 영역을 연다. 읽지 못한 파일은 옆에 남기고(`.unreadable`) 새로
    /// 시작한다.
    pub(super) fn load_workspaces(&mut self) {
        let Some(path) = self.workspaces_file() else {
            return;
        };
        let Ok(bytes) = std::fs::read(&path) else {
            return;
        };
        match serde_json::from_slice::<WorkspacesFile>(&bytes) {
            Ok(file) => {
                self.layout.set_saved(file.saved);
                if let Some(current) = file.current {
                    let known = match &current {
                        WorkspaceId::BuiltIn(_) => true,
                        WorkspaceId::User(_) => self.layout.has_saved(&current),
                    };
                    if known {
                        self.layout.switch(current);
                    }
                }
            }
            Err(error) => {
                log::warn!("could not read {}: {error}", path.display());
                let _ = std::fs::rename(&path, path.with_extension("json.unreadable"));
            }
        }
    }

    /// 저장한 작업 영역과 지금 작업 영역을 파일에 쓴다(설정 파일이 없으면 쓰지 않는다).
    pub(super) fn store_workspaces(&mut self) {
        let Some(path) = self.workspaces_file() else {
            return;
        };
        let file = WorkspacesFile {
            version: 1,
            current: Some(self.layout.workspace().clone()),
            saved: self.layout.saved().to_vec(),
        };
        let written = (|| -> std::io::Result<()> {
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir)?;
            }
            let temp = path.with_extension("json.tmp");
            std::fs::write(&temp, serde_json::to_vec_pretty(&file).map_err(std::io::Error::other)?)?;
            std::fs::rename(&temp, &path)
        })();
        if let Err(error) = written {
            self.say(
                MessageKind::Error,
                tf!("작업 영역을 저장하지 못했습니다: {error}", error),
            );
        }
    }

    /// 다른 작업 영역으로 바꾸고 기억한다.
    pub(super) fn switch_workspace(&mut self, id: WorkspaceId) {
        self.layout.switch(id);
        self.store_workspaces();
    }

    /// 창 ▸ 작업 영역 ▸ 이 작업 영역에 변경 사항 저장.
    pub(super) fn save_workspace_changes(&mut self) {
        self.layout.save_changes();
        self.store_workspaces();
        let name = self.workspace_name(&self.layout.workspace().clone());
        self.say(
            MessageKind::Success,
            tf!("작업 영역 ‘{name}’에 변경 사항을 저장했습니다.", name),
        );
    }

    pub(super) fn open_save_workspace_as(&mut self) {
        self.workspace_dialog = Some(Dialog::SaveAs {
            name: t!("제목 없는 작업 영역").to_string(),
            focused: false,
        });
    }

    pub(super) fn open_edit_workspaces(&mut self) {
        self.workspace_dialog = Some(Dialog::Edit {
            selected: None,
            name: String::new(),
        });
    }

    /// 새 작업 영역의 이름(앞뒤 빈칸을 뗀 것), 쓸 수 없으면 그 까닭. 다른 작업 영역과 같은 이름(대소문자는 가리지
    /// 않는다)은 쓸 수 없다.
    fn new_workspace_name(&self, name: &str) -> Result<String, String> {
        let name = name.trim();
        if name.is_empty() {
            return Err(t!("작업 영역 이름을 입력하세요.").into());
        }
        let taken = self
            .all_workspaces()
            .iter()
            .any(|w| self.workspace_name(w).to_lowercase() == name.to_lowercase());
        if taken {
            return Err(tf!("‘{name}’ 작업 영역이 이미 있습니다.", name));
        }
        Ok(name.to_string())
    }

    pub(super) fn workspace_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut dialog) = self.workspace_dialog.take() else {
            return;
        };
        let workspaces: Vec<(WorkspaceId, String)> = self
            .all_workspaces()
            .into_iter()
            .map(|w| {
                let name = self.workspace_name(&w);
                (w, name)
            })
            .collect();
        let saved: Vec<WorkspaceId> = self.layout.saved().iter().map(|s| s.id.clone()).collect();
        let mut close = false;
        let mut save_as: Option<String> = None;
        let mut rename: Option<(String, String)> = None;
        let mut delete: Option<WorkspaceId> = None;
        let modal = egui::Modal::new(egui::Id::unique("workspaces"))
            .frame(egui::Frame::popup(&ctx.global_style()).inner_margin(egui::Margin::same(18)))
            .show(ctx, |ui| {
                ui.set_width(360.0);
                match &mut dialog {
                    Dialog::SaveAs { name, focused } => {
                        ui.label(
                            RichText::new(t!("새 작업 영역"))
                                .font(theme::semibold(14.0))
                                .color(theme::text()),
                        );
                        ui.add_space(8.0);
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(t!("이름:")).color(theme::text_dim()));
                            let field = ui.add(egui::TextEdit::singleline(name).desired_width(240.0));
                            field.widget_info(|| {
                                egui::WidgetInfo::labeled(egui::Role::TextInput, true, t!("작업 영역 이름"))
                            });
                            if !*focused {
                                field.request_focus();
                                *focused = true;
                            }
                            if field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                                save_as = Some(name.clone());
                            }
                        });
                        if let Some(pressed) = super::tracks_dialog::buttons(ui, !name.trim().is_empty()) {
                            if pressed {
                                save_as = Some(name.clone());
                            } else {
                                close = true;
                            }
                        }
                    }
                    Dialog::Edit { selected, name } => {
                        ui.label(
                            RichText::new(t!("작업 영역 편집"))
                                .font(theme::semibold(14.0))
                                .color(theme::text()),
                        );
                        ui.add_space(8.0);
                        egui::ScrollArea::vertical().max_height(280.0).show(ui, |ui| {
                            for (id, shown) in &workspaces {
                                if ui
                                    .selectable_label(selected.as_ref() == Some(id), shown.as_str())
                                    .clicked()
                                {
                                    *selected = Some(id.clone());
                                    *name = shown.clone();
                                }
                            }
                        });
                        ui.separator();
                        let own = matches!(selected, Some(WorkspaceId::User(_)));
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(t!("이름:")).color(theme::text_dim()));
                            let field = ui.add_enabled(own, egui::TextEdit::singleline(name).desired_width(180.0));
                            field.widget_info(|| {
                                egui::WidgetInfo::labeled(egui::Role::TextInput, own, t!("작업 영역 이름"))
                            });
                            let changed = match selected {
                                Some(WorkspaceId::User(from)) => from.as_str() != name.trim(),
                                _ => false,
                            };
                            if ui
                                .add_enabled(own && changed, egui::Button::new(t!("이름 바꾸기")))
                                .clicked()
                                && let Some(WorkspaceId::User(from)) = selected
                            {
                                rename = Some((from.clone(), name.clone()));
                            }
                        });
                        ui.horizontal(|ui| {
                            // 기본 작업 영역은 지울 수 없다: 저장한 변경만 지운다(원래대로 복원).
                            let restore = matches!(selected, Some(id @ WorkspaceId::BuiltIn(_)) if saved.contains(id));
                            let label = if restore {
                                t!("원래대로 복원")
                            } else {
                                t!("삭제")
                            };
                            if ui.add_enabled(own || restore, egui::Button::new(label)).clicked() {
                                delete = selected.clone();
                            }
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                let done = egui::Button::new(RichText::new(t!("닫기")).color(Color32::WHITE))
                                    .fill(theme::accent());
                                close |= ui.add(done).clicked();
                            });
                        });
                    }
                }
            });
        if let Some(name) = save_as {
            match self.new_workspace_name(&name) {
                Ok(name) => {
                    self.layout.save_as(&name);
                    self.store_workspaces();
                    self.say(
                        MessageKind::Success,
                        tf!("새 작업 영역 ‘{name}’을(를) 저장했습니다.", name),
                    );
                    return;
                }
                Err(error) => self.say(MessageKind::Error, error),
            }
        }
        if let Some((from, to)) = rename {
            match self.new_workspace_name(&to) {
                Ok(to) => {
                    self.layout.rename(&from, &to);
                    self.store_workspaces();
                    if let Dialog::Edit { selected, name } = &mut dialog {
                        *selected = Some(WorkspaceId::User(to.clone()));
                        *name = to;
                    }
                }
                Err(error) => self.say(MessageKind::Error, error),
            }
        }
        if let Some(id) = delete {
            self.layout.delete(&id);
            self.store_workspaces();
            if let Dialog::Edit { selected, name } = &mut dialog
                && matches!(id, WorkspaceId::User(_))
            {
                *selected = None;
                name.clear();
            }
        }
        if !close && !modal.should_close() {
            self.workspace_dialog = Some(dialog);
        }
    }
}
