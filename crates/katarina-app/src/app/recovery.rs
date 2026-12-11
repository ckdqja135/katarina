//! 자동 저장·복구 사본과 시작할 때의 복구 대화상자(FilmCraft `crates/ui-egui/src/panels/file_dialogs.rs`의
//! "Recover Unsaved Changes").
//!
//! 끝난 세션이 남긴 복구 사본이 있으면 시작하자마자 묻는다. 복구하면 사본을 저장하지 않은 프로젝트로 열고,
//! 이 세션의 복구 사본에 먼저 쓴 뒤 예전 것을 지운다. 버리기는 사본을 지우고, 나중에는 남겨 두었다가
//! 파일 ▸ 저장 안 된 변경 사항 복구…나 다음 실행에서 다시 묻는다. 지금 프로젝트에 저장하지 않은 변경이
//! 있으면 프로젝트 열기처럼 먼저 저장할지 묻는다(FilmCraft는 묻지 않고 바꾼다).

use eframe::egui::{self, Color32, CornerRadius, Frame, Margin, RichText, Stroke, Ui, vec2};

use katarina_i18n::{t, tf};

use super::{KatarinaApp, MessageKind, Prompt, Then};
use crate::autosave::{self, WorkerEvent, names};
use crate::{text, theme};

/// FilmCraft 대화상자의 둥근 단추(주 단추는 파란 바탕). 눌렀으면 참.
pub(super) fn pill(ui: &mut Ui, label: &str, primary: bool) -> bool {
    let text = RichText::new(label)
        .size(13.0)
        .color(if primary { Color32::WHITE } else { theme::text() });
    let button = egui::Button::new(text)
        .min_size(vec2(88.0, 30.0))
        .corner_radius(CornerRadius::same(15))
        .fill(if primary { theme::accent() } else { Color32::TRANSPARENT })
        .stroke(if primary {
            Stroke::NONE
        } else {
            Stroke::new(1.5, theme::text_faint())
        });
    ui.add(button).clicked()
}

/// FilmCraft 대화상자의 바깥 틀.
pub(super) fn modal_frame() -> Frame {
    Frame::new()
        .fill(theme::panel_bg())
        .stroke(Stroke::new(1.0, theme::separator()))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::same(0))
}

enum Choice {
    Recover(usize),
    Discard(usize),
    Later,
}

impl KatarinaApp {
    /// 프로젝트의 지금 상태를 자동 저장 작업 스레드에 알린다(바뀌었을 때만). 프레임마다 끝에 부른다.
    /// 종료하기로 했으면(저장 안 함) 남길 변경이 없다.
    pub(super) fn sync_persistence(&mut self) {
        let unsaved = self.project.is_dirty() && !self.closing;
        // 정하지 않았으면 폴더를 확인하지 않는다(프레임마다 부른다).
        let auto_save_dir = self
            .project
            .settings()
            .scratch
            .auto_save
            .is_some()
            .then(|| self.auto_save_folder())
            .flatten();
        if let Some(p) = &mut self.persistence {
            p.set_auto_save_dir(auto_save_dir);
            p.sync(&self.project, self.project_path.as_deref(), unsaved);
        }
    }

    /// 작업 스레드가 알려 온 일: 실패는 상태 표시줄에 알리고, "현재 프로젝트도 저장"으로 지금 상태를 썼으면
    /// 저장한 것으로 표시한다.
    pub(super) fn poll_persistence(&mut self) {
        let Some(p) = &mut self.persistence else { return };
        let mut errors = Vec::new();
        for event in p.drain_events() {
            match event {
                WorkerEvent::SavedProject { path, version } => {
                    if self.project_path.as_deref() == Some(path.as_path()) && p.is_current(version, &self.project) {
                        self.project.mark_saved();
                    }
                }
                WorkerEvent::Error(message) => errors.push(message),
                WorkerEvent::Journaled { .. } | WorkerEvent::AutoSaved { .. } => {}
            }
        }
        for message in errors {
            self.say(MessageKind::Error, message);
        }
    }

    /// 정상 종료: 기다리는 복구 사본을 쓰고 작업 스레드를 멈춘다.
    pub(super) fn close_persistence(&mut self) {
        self.sync_persistence();
        if let Some(p) = self.persistence.take() {
            p.close();
        }
    }

    /// 끝난 세션이 남긴 복구 사본이 있는지.
    pub(super) fn has_recovery(&self) -> bool {
        self.persistence.as_ref().is_some_and(|p| !p.candidates.is_empty())
    }

    /// 세션 `id`의 복구 사본을 저장하지 않은 프로젝트로 연다. 다 되면 복구 대화상자를 닫는다.
    pub(super) fn recover(&mut self, id: &str) {
        let Some(p) = &self.persistence else { return };
        let Some(candidate) = p.candidates.iter().find(|c| c.id == id).cloned() else {
            return;
        };
        let when = p.local_time(candidate.meta.saved_unix);
        let project = match autosave::load_candidate(&candidate) {
            Ok(project) => project,
            Err(e) => {
                self.say(
                    MessageKind::Error,
                    tf!(
                        "복구 사본을 읽지 못했습니다. {error}",
                        error = text::project_read_error(&e)
                    ),
                );
                return;
            }
        };
        self.replace_project(project, candidate.meta.project_path.clone());
        self.project.mark_unsaved();
        // 원본 파일이 없으면 미디어 연결 창으로 묻는다.
        self.open_link_media(true);
        // 예전 사본을 지우기 전에 이 세션의 복구 사본이 복구한 상태를 담아야 한다(그 사이에 꺼져도 잃지 않게).
        self.sync_persistence();
        let Some(p) = &mut self.persistence else { return };
        if let Err(reason) = p.flush().and_then(|written| {
            written
                .then_some(())
                .ok_or_else(|| t!("저장하지 않은 변경이 없습니다.").to_string())
        }) {
            // 작업 스레드도 같은 실패를 알려 온다. 이 알림이 할 일까지 말하므로 그것으로 덮지 않는다.
            p.drain_events();
            self.say(
                MessageKind::Error,
                tf!(
                    "복구한 프로젝트를 열었지만 새 복구 사본을 확인하지 못해 원래 복구 사본은 남겨 두었습니다({reason}). \
                     프로젝트를 저장하거나 다른 이름으로 저장하세요.",
                    reason = reason.trim_end_matches('.')
                ),
            );
            return;
        }
        if let Err(e) = autosave::discard_candidate(&candidate) {
            self.say(
                MessageKind::Error,
                tf!(
                    "복구한 프로젝트를 열었지만 이전 복구 폴더를 모두 지우지 못했습니다: {e}. 프로젝트를 저장하거나 \
                     다른 이름으로 저장하세요.",
                    e
                ),
            );
            return;
        }
        p.candidates.retain(|c| c.id != candidate.id);
        self.recovery = None;
        let name = candidate_name(&candidate.meta.project_name);
        self.say(
            MessageKind::Success,
            tf!("{when}의 “{name}” 저장 안 된 변경 사항을 복구했습니다.", when, name),
        );
    }

    fn discard_recovery(&mut self, index: usize) {
        let Some(p) = &mut self.persistence else { return };
        let Some(candidate) = p.candidates.get(index).cloned() else {
            return;
        };
        match autosave::discard_candidate(&candidate) {
            Ok(()) => {
                p.candidates.remove(index);
            }
            Err(e) => self.say(MessageKind::Error, tf!("복구 세션을 버리지 못했습니다: {e}", e)),
        }
    }

    /// 저장 안 된 변경 사항 복구 대화상자.
    pub(super) fn recovery_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut choice) = self.recovery else { return };
        let Some(p) = &self.persistence else {
            self.recovery = None;
            return;
        };
        if p.candidates.is_empty() {
            self.recovery = None;
            return;
        }
        // (세션, 이름, 시각, 비정상 종료가 아닌지, 프로젝트 파일)
        let items: Vec<(String, String, String, bool, Option<String>)> = p
            .candidates
            .iter()
            .map(|c| {
                (
                    c.id.clone(),
                    candidate_name(&c.meta.project_name).to_string(),
                    p.local_time(c.meta.saved_unix),
                    c.meta.clean_exit,
                    c.meta.project_path.as_ref().map(|p| p.display().to_string()),
                )
            })
            .collect();
        choice = choice.min(items.len() - 1);
        let mut answer = None;
        egui::Modal::new(egui::Id::unique("recovery-modal"))
            .frame(modal_frame())
            .show(ctx, |ui| {
                ui.set_width(520.0);
                Frame::new()
                    .inner_margin(Margin {
                        left: 28,
                        right: 28,
                        top: 24,
                        bottom: 20,
                    })
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new(t!("저장 안 된 변경 사항 복구"))
                                .font(theme::semibold(18.0))
                                .color(theme::text()),
                        );
                        ui.add_space(6.0);
                        ui.separator();
                        ui.add_space(6.0);
                        let (_, name, when, clean_exit, path) = &items[choice];
                        let why = if *clean_exit {
                            tf!("“{name}”의 변경 사항을 저장하지 않은 채 Katarina가 닫혔습니다.", name)
                        } else {
                            tf!(
                                "“{name}”의 변경 사항을 저장하지 않은 채 Katarina가 비정상 종료되었습니다.",
                                name
                            )
                        };
                        ui.label(RichText::new(why).size(13.5).color(theme::text()));
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new(tf!("{when}의 저장 안 된 변경 사항을 복구할까요?", when))
                                .size(13.5)
                                .color(theme::text()),
                        );
                        let place = path.as_deref().unwrap_or(t!("프로젝트가 아직 저장되지 않았습니다."));
                        ui.label(RichText::new(place).size(11.5).color(theme::text_dim()));
                        if items.len() > 1 {
                            ui.add_space(8.0);
                            ui.label(
                                RichText::new(tf!("세션 {n}개에 저장 안 된 변경 사항이 있습니다:", n = items.len()))
                                    .size(12.0)
                                    .color(theme::text_dim()),
                            );
                            for (i, (_, name, when, ..)) in items.iter().enumerate() {
                                let label = format!("{name} — {when}");
                                if ui.radio(choice == i, RichText::new(label).size(12.5)).clicked() {
                                    choice = i;
                                }
                            }
                        }
                        ui.add_space(18.0);
                        ui.horizontal(|ui| {
                            if pill(ui, t!("버리기"), false) {
                                answer = Some(Choice::Discard(choice));
                            }
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if pill(ui, t!("복구"), true) {
                                    answer = Some(Choice::Recover(choice));
                                }
                                if pill(ui, t!("나중에"), false) {
                                    answer = Some(Choice::Later);
                                }
                            });
                        });
                    });
            });
        self.recovery = Some(choice);
        match answer {
            Some(Choice::Recover(index)) => {
                let id = items[index].0.clone();
                if self.project.is_dirty() {
                    // 지금 프로젝트의 저장하지 않은 변경을 먼저 묻는다(프로젝트 열기와 같다).
                    self.recovery = None;
                    self.prompt = Some(Prompt::Unsaved(Then::Recover(id)));
                } else {
                    self.recover(&id);
                }
            }
            Some(Choice::Discard(index)) => {
                self.discard_recovery(index);
                self.recovery = self.has_recovery().then_some(0);
            }
            Some(Choice::Later) => self.recovery = None,
            None => {}
        }
    }

    /// 설정 ▸ 자동 저장 아래의 안내: 자동 저장본과 복구 사본을 두는 곳, 마지막으로 쓴 시각.
    pub(super) fn auto_save_status(&self) -> Vec<String> {
        let Some(p) = &self.persistence else {
            return Vec::new();
        };
        let auto_save_dir = match (self.auto_save_folder(), &self.project_path) {
            (Some(dir), _) => dir,
            (None, Some(path)) => names::auto_save_dir(path),
            (None, None) => p.data_dir.join(names::AUTO_SAVE_DIR),
        };
        let mut lines = vec![
            tf!("자동 저장 위치: {path}", path = auto_save_dir.display()),
            tf!("복구 사본: {path}", path = p.session_dir.display()),
        ];
        let saved = p.status.last_auto_save_unix.map(|u| p.local_time(u));
        let journaled = p.status.last_journal_unix.map(|u| p.local_time(u));
        match (saved, journaled) {
            (Some(a), Some(j)) => lines.push(tf!("마지막 자동 저장 {a} · 마지막 복구 사본 {j}", a, j)),
            (Some(a), None) => lines.push(tf!("마지막 자동 저장 {a}", a)),
            (None, Some(j)) => lines.push(tf!("마지막 복구 사본 {j}", j)),
            (None, None) => {}
        }
        lines
    }
}

/// 복구 목록에 보이는 프로젝트 이름(세션 정보가 없으면 "제목 없음").
fn candidate_name(name: &str) -> &str {
    if name.is_empty() { names::UNTITLED } else { name }
}
