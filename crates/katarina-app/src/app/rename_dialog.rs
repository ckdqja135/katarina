//! 클립 ▸ 이름 바꾸기… 대화상자(FilmCraft `crates/ui-egui/src/panels/clip_dialogs.rs`의 "Rename").
//!
//! 타임라인에서 클립 하나(또는 연결된 영상과 소리 한 묶음)를 고르면 쓸 수 있다. 프로젝트 패널 항목의 오른쪽 클릭
//! 메뉴 ▸ 이름 바꾸기…도 이 대화상자다. 이름 칸에는 지금 이름이 들어 있고 바로 고쳐 쓸 수 있다(Enter는 확인,
//! Esc는 취소). 확인하면 이름이 한 번의 편집(이름 바꾸기)으로 바뀐다. 빈 이름은 받지 않고, 이름이 그대로면
//! 작업 내역에 남지 않는다.

use eframe::egui::{self, Key, RichText};
use katarina_core::{AssetId, ClipId, EditCommand};

use super::{Action, KatarinaApp};
use crate::theme;

/// 이름을 바꿀 것.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Target {
    /// 타임라인의 클립들(연결된 한 묶음).
    Clips(Vec<ClipId>),
    /// 프로젝트 패널의 항목(원본, 시퀀스, 소스 그래픽).
    Item(AssetId),
}

/// 대화상자의 입력.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct RenameDraft {
    target: Target,
    /// 열 때의 이름(그대로면 바꾸지 않는다).
    before: String,
    name: String,
    /// 이름 칸에 포커스를 줬는지.
    focused: bool,
}

impl KatarinaApp {
    /// 이름을 바꿀 클립들과 지금 이름: 고른 클립이 하나이거나, 모두 한 묶음의 연결 클립일 때(FilmCraft와 같다).
    pub(super) fn rename_target(&self) -> Option<(Vec<ClipId>, String)> {
        let seq = self.project.sequence()?;
        let chosen = self.project.selection();
        let (_, first) = seq.clip(*chosen.first()?)?;
        let one = chosen.len() == 1
            || (first.link.is_some()
                && chosen
                    .iter()
                    .all(|c| seq.clip(*c).is_some_and(|(_, o)| o.link == first.link)));
        one.then(|| (chosen.to_vec(), first.label(self.project.asset(first.asset))))
    }

    pub(super) fn open_rename_dialog(&mut self) {
        if let Some((clips, name)) = self.rename_target() {
            self.rename_dialog = Some(RenameDraft {
                target: Target::Clips(clips),
                before: name.clone(),
                name,
                focused: false,
            });
        }
    }

    /// 프로젝트 패널 항목의 이름 바꾸기.
    pub(super) fn open_item_rename(&mut self, item: AssetId) {
        if let Some(asset) = self.project.asset(item) {
            let name = asset.name();
            self.rename_dialog = Some(RenameDraft {
                target: Target::Item(item),
                before: name.clone(),
                name,
                focused: false,
            });
        }
    }

    pub(super) fn rename_dialog(&mut self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        let Some(mut draft) = self.rename_dialog.clone() else {
            return;
        };
        let mut done = None;
        let frame = egui::Frame::popup(&ctx.global_style()).inner_margin(egui::Margin::same(18));
        let modal = egui::Modal::new(egui::Id::unique("rename-clip"))
            .frame(frame)
            .show(ctx, |ui| {
                ui.set_width(320.0);
                ui.label(
                    RichText::new("이름 바꾸기")
                        .font(theme::semibold(14.0))
                        .color(theme::TEXT),
                );
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("이름:").color(theme::TEXT_DIM));
                    let r = ui.add(egui::TextEdit::singleline(&mut draft.name).desired_width(f32::INFINITY));
                    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "이름"));
                    // 열리면 바로 이름을 고쳐 쓸 수 있다.
                    if !draft.focused {
                        r.request_focus();
                        draft.focused = true;
                    }
                    if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                        done = Some(true);
                    }
                });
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
                if draft.name.trim() != draft.before {
                    let command = match draft.target {
                        Target::Clips(clips) => EditCommand::RenameClips {
                            clips,
                            name: draft.name,
                        },
                        Target::Item(item) => EditCommand::RenameItem { item, name: draft.name },
                    };
                    actions.push(Action::Edit(Box::new(command)));
                }
                self.rename_dialog = None;
            }
            Some(false) => self.rename_dialog = None,
            None => self.rename_dialog = Some(draft),
        }
    }
}
