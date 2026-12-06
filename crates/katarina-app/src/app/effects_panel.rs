//! 효과 패널: 검색 칸과 전환 폴더(오디오 전환 ▸ 크로스페이드, 비디오 전환 ▸ 디졸브).
//!
//! 구성과 이름은 FilmCraft(`crates/ui-egui/src/panels/effects.rs`)·프리미어와 같고, Katarina에 있는
//! 전환만 넣는다. 항목을 타임라인의 클립 끝이나 컷으로 끌어 놓거나, 두 번 눌러 고른 클립(없으면 재생
//! 헤드의 편집점)에 적용한다. 폴더는 처음에 닫혀 있고, 검색하면 맞는 항목이 든 폴더가 열린다.

use eframe::egui::{self, Color32, Id, Rect, Sense, Ui, pos2, vec2};
use katarina_core::{EditCommand, TransitionKind};

use super::{Action, KatarinaApp};
use crate::theme;

/// (위 폴더, 아래 폴더, 항목). 프리미어의 순서(오디오 전환이 비디오 전환보다 앞).
const TREE: &[(&str, &str, &[TransitionKind])] = &[
    ("오디오 전환", "크로스페이드", &[TransitionKind::ConstantPower]),
    (
        "비디오 전환",
        "디졸브",
        &[TransitionKind::CrossDissolve, TransitionKind::DipToBlack],
    ),
];

pub(super) fn show(app: &mut KatarinaApp, ui: &mut Ui, actions: &mut Vec<Action>) {
    let rect = ui.max_rect().shrink2(vec2(8.0, 6.0));
    let mut inner = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    inner.add(
        egui::TextEdit::singleline(&mut app.effects_search)
            .hint_text("효과 검색")
            .desired_width(rect.width()),
    );
    inner.add_space(6.0);
    let query = app.effects_search.trim().to_lowercase();
    let matches = |kind: TransitionKind| query.is_empty() || kind.name().to_lowercase().contains(&query);
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(&mut inner, |ui| {
            for &(top, folder, kinds) in TREE {
                if !kinds.iter().any(|k| matches(*k)) {
                    continue;
                }
                let open = (!query.is_empty()).then_some(true);
                egui::CollapsingHeader::new(top)
                    .id_salt(("effects", top))
                    .open(open)
                    .show(ui, |ui| {
                        egui::CollapsingHeader::new(folder)
                            .id_salt(("effects", top, folder))
                            .open(open)
                            .show(ui, |ui| {
                                for &kind in kinds.iter().filter(|k| matches(**k)) {
                                    item(app, ui, kind, actions);
                                }
                            });
                    });
            }
        });
}

/// 전환 한 줄. 끌면 타임라인으로 가져가고, 두 번 누르면 고른 클립(없으면 재생 헤드의 편집점)에 놓는다.
fn item(app: &KatarinaApp, ui: &mut Ui, kind: TransitionKind, actions: &mut Vec<Action>) {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::click_and_drag());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ListItem, true, kind.name()));
    if response.hovered() {
        ui.painter().rect_filled(rect, 2.0, theme::HOVER);
    }
    // 전환 아이콘: 두 칸이 비스듬히 겹친 모양.
    let icon = Rect::from_center_size(pos2(rect.left() + 10.0, rect.center().y), vec2(12.0, 10.0));
    ui.painter().rect_stroke(
        icon,
        1.0,
        egui::Stroke::new(1.0, theme::TEXT_DIM),
        egui::StrokeKind::Inside,
    );
    ui.painter().line_segment(
        [icon.left_bottom(), icon.right_top()],
        egui::Stroke::new(1.0, theme::TEXT_DIM),
    );
    ui.painter().text(
        pos2(rect.left() + 22.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        kind.name(),
        theme::ui(12.0),
        theme::TEXT,
    );
    if response.drag_started_by(egui::PointerButton::Primary) {
        actions.push(Action::DragTransition(kind));
    }
    if response.double_clicked() {
        actions.push(Action::Edit(Box::new(EditCommand::ApplyTransition {
            kind,
            at: app.project.playhead(),
            clips: app.project.selection().to_vec(),
        })));
    }
}

/// 끄는 전환의 이름을 포인터 옆에 띄운다. 버튼을 놓거나 Esc를 누르면 끝난다(놓을 자리는 타임라인이
/// 받는다).
pub(super) fn drag_ghost(app: &mut KatarinaApp, ctx: &egui::Context) {
    let Some(kind) = app.transition_drag else {
        return;
    };
    if ctx.input(|i| i.key_pressed(egui::Key::Escape) || !i.pointer.any_down()) {
        app.transition_drag = None;
        return;
    }
    let Some(p) = ctx.pointer_hover_pos() else {
        return;
    };
    let painter = ctx.layer_painter(egui::LayerId::new(
        egui::Order::Tooltip,
        Id::unique("transition-drag-ghost"),
    ));
    let galley = painter.layout_no_wrap(kind.name().to_string(), theme::ui(11.5), Color32::WHITE);
    let rect = Rect::from_min_size(p + vec2(12.0, 8.0), vec2(galley.size().x + 16.0, 20.0));
    painter.rect_filled(rect, 4.0, Color32::from_black_alpha(200));
    painter.galley(rect.center() - galley.size() / 2.0, galley, Color32::WHITE);
}
