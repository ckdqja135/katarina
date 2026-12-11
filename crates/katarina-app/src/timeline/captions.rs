//! 타임라인의 자막 트랙 줄: 눈금자 바로 아래의 자기 칸에 C1부터 그린다.
//!
//! FilmCraft(`crates/ui-egui/src/panels/timeline_captions.rs`)·프리미어와 같다. 줄마다 헤더(C1, 눈,
//! 잠금)와 보라색 자막 칸(글 표시)이 있다. 누르면 고르고(⇧·⌘는 더하거나 뺀다), 몸통을 끌면 고른
//! 자막을 옮기고, 끝을 끌면 다듬고, 두 번 누르면 텍스트 패널에서 고친다.

use eframe::egui::{Align2, Color32, CursorIcon, Id, PointerButton, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use katarina_core::{CaptionId, Edge, EditCommand, Project, Sequence, TrackChange};
use katarina_i18n::{t, tf};

use super::layout::Layout;
use super::{EDGE_PX, HEADER_W, TimelineEvent, TimelineView};
use crate::icons::Icon;
use crate::theme;

/// 자막 트랙 한 줄의 높이와 자막 칸 색(FilmCraft와 같다).
pub(super) const ROW_H: f32 = 28.0;
const FILL: Color32 = Color32::from_rgb(0x6b, 0x4f, 0x8f);
const FILL_SELECTED: Color32 = Color32::from_rgb(0x8c, 0x6c, 0xb4);

/// 자막 끌기.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct CaptionDrag {
    id: CaptionId,
    /// 몸통이면 `None`, 끝이면 그 끝.
    edge: Option<Edge>,
    grab: f64,
    delta: i64,
}

pub(super) fn show(
    ui: &mut Ui,
    view: &mut TimelineView,
    layout: &Layout,
    sequence: &Sequence,
    project: &Project,
    events: &mut Vec<TimelineEvent>,
) {
    let painter = ui.painter().clone();
    let selected = project.selected_captions();
    for (track, row) in sequence.caption_tracks().iter().zip(&layout.caption_rows) {
        let lane = Rect::from_min_max(
            pos2(layout.content.left(), row.top()),
            pos2(layout.content.right(), row.bottom()),
        );
        let p = painter.with_clip_rect(lane);
        p.rect_filled(lane, 0.0, theme::panel_bg());
        p.line_segment(
            [
                pos2(lane.left(), lane.bottom() - 0.5),
                pos2(lane.right(), lane.bottom() - 0.5),
            ],
            Stroke::new(1.0, theme::separator()),
        );
        header(ui, layout, track, *row, events);
        // 끄는 중이면 옮기거나 다듬은 자리에 그린다(옮기기는 고른 자막을 함께).
        let drag = view.caption_drag;
        let moving = |id: CaptionId| {
            drag.filter(|d| d.id == id || (d.edge.is_none() && selected.contains(&d.id) && selected.contains(&id)))
        };
        for c in track.captions() {
            let (mut start, mut end) = (c.start.0, c.end().0);
            if let Some(d) = moving(c.id) {
                match d.edge {
                    None => (start, end) = (start + d.delta, end + d.delta),
                    Some(Edge::In) => start = (start + d.delta).min(end - 1),
                    Some(Edge::Out) => end = (end + d.delta).max(start + 1),
                }
            }
            let block = Rect::from_min_max(
                pos2(layout.x_of(start as f64), row.top() + 2.0),
                pos2(layout.x_of(end as f64), row.bottom() - 2.0),
            );
            if block.right() < lane.left() || block.left() > lane.right() {
                continue;
            }
            let on = selected.contains(&c.id);
            p.rect_filled(block, 2.0, if on { FILL_SELECTED } else { FILL });
            if on {
                p.rect_stroke(block, 2.0, Stroke::new(1.0, Color32::WHITE), StrokeKind::Inside);
            }
            let first_line = c.text.lines().next().unwrap_or_default();
            p.with_clip_rect(block.shrink(3.0).intersect(lane)).text(
                pos2(block.left() + 5.0, block.center().y),
                Align2::LEFT_CENTER,
                first_line,
                theme::ui(11.0),
                Color32::WHITE,
            );
            interact(
                ui,
                view,
                layout,
                track.locked,
                c.id,
                block.intersect(lane),
                selected,
                events,
            );
        }
    }
    // 자막 칸과 비디오 칸 사이 선.
    if let Some(last) = layout.caption_rows.last() {
        painter.line_segment(
            [
                pos2(layout.panel.left(), last.bottom()),
                pos2(layout.content.right(), last.bottom()),
            ],
            Stroke::new(2.0, theme::app_bg()),
        );
    }
}

/// 자막 칸 하나의 누르기·끌기.
#[allow(clippy::too_many_arguments)]
fn interact(
    ui: &mut Ui,
    view: &mut TimelineView,
    layout: &Layout,
    locked: bool,
    id: CaptionId,
    block: Rect,
    selected: &[CaptionId],
    events: &mut Vec<TimelineEvent>,
) {
    if !block.is_positive() {
        return;
    }
    let response = ui
        .interact(block, Id::unique(("caption", id.0)), Sense::click_and_drag())
        .on_hover_cursor(CursorIcon::Default);
    response
        .widget_info(|| eframe::egui::WidgetInfo::labeled(eframe::egui::Role::Button, true, tf!("자막 {n}", n = id.0)));
    let zone = EDGE_PX.min(block.width() / 3.0);
    let edge_at = |x: f32| {
        if x - block.left() <= zone {
            Some(Edge::In)
        } else if block.right() - x <= zone {
            Some(Edge::Out)
        } else {
            None
        }
    };
    if !locked
        && let Some(p) = response.hover_pos()
        && edge_at(p.x).is_some()
    {
        ui.ctx().set_cursor_icon(CursorIcon::ResizeColumn);
    }
    let modifiers = ui.input(|i| i.modifiers);
    if response.clicked() {
        events.push(TimelineEvent::SelectCaption(id, modifiers.shift || modifiers.command));
    }
    if response.double_clicked() {
        events.push(TimelineEvent::EditCaption(id));
    }
    if locked {
        return;
    }
    if response.drag_started_by(PointerButton::Primary)
        && let Some(p) = ui.input(|i| i.pointer.press_origin())
    {
        if !selected.contains(&id) {
            events.push(TimelineEvent::SelectCaption(id, false));
        }
        view.caption_drag = Some(CaptionDrag {
            id,
            edge: edge_at(p.x),
            grab: layout.frame_f(p.x),
            delta: 0,
        });
    }
    let Some(drag) = view.caption_drag.filter(|d| d.id == id) else {
        return;
    };
    if let Some(p) = ui.input(|i| i.pointer.latest_pos()) {
        view.caption_drag = Some(CaptionDrag {
            delta: (layout.frame_f(p.x) - drag.grab).round() as i64,
            ..drag
        });
    }
    if response.drag_stopped() {
        let drag = view.caption_drag.take().expect("set above");
        if drag.delta != 0 {
            let command = match drag.edge {
                None => EditCommand::MoveCaptions {
                    captions: if selected.contains(&id) {
                        selected.to_vec()
                    } else {
                        vec![id]
                    },
                    delta: drag.delta,
                },
                Some(edge) => EditCommand::TrimCaption {
                    caption: id,
                    edge,
                    delta: drag.delta,
                },
            };
            events.push(TimelineEvent::Edit(Box::new(command)));
        }
    }
}

/// 자막 트랙 헤더: 이름(C1), 눈, 잠금.
fn header(
    ui: &mut Ui,
    layout: &Layout,
    track: &katarina_core::CaptionTrack,
    row: Rect,
    events: &mut Vec<TimelineEvent>,
) {
    let rect = Rect::from_min_max(
        pos2(layout.panel.left(), row.top()),
        pos2(layout.panel.left() + HEADER_W, row.bottom()),
    );
    let p = ui.painter().with_clip_rect(rect);
    p.rect_filled(rect, 0.0, theme::panel_bg());
    p.line_segment(
        [
            pos2(rect.left(), rect.bottom() - 0.5),
            pos2(rect.right(), rect.bottom() - 0.5),
        ],
        Stroke::new(1.0, theme::separator()),
    );
    p.text(
        pos2(rect.left() + 25.0, rect.center().y),
        Align2::CENTER_CENTER,
        &track.name,
        theme::semibold(10.0),
        theme::text_dim(),
    );
    let mut toggle = |x: f32, icon: Icon, on: bool, what: &str, change: TrackChange| {
        let r = Rect::from_center_size(pos2(rect.left() + x, rect.center().y), vec2(18.0, 18.0));
        let name = format!("{} {what}", track.name);
        let response = ui.interact(r, Id::unique(("caption-track", track.id, what)), Sense::click());
        response.widget_info(|| eframe::egui::WidgetInfo::selected(eframe::egui::Role::Button, true, on, &name));
        if response.hovered() {
            ui.painter().rect_filled(r, 2.0, theme::hover());
        }
        crate::icons::paint(ui.painter(), r.shrink(3.0), icon, theme::text_dim());
        if response.on_hover_text(&name).clicked() {
            events.push(TimelineEvent::Edit(Box::new(EditCommand::Track {
                track: track.id,
                change,
            })));
        }
    };
    let lock = if track.locked { Icon::Lock } else { Icon::Unlock };
    toggle(
        49.0,
        lock,
        track.locked,
        t!("트랙 잠금"),
        TrackChange::Lock(!track.locked),
    );
    let eye = if track.visible { Icon::Eye } else { Icon::EyeOff };
    toggle(
        126.0,
        eye,
        track.visible,
        t!("트랙 출력"),
        TrackChange::Enable(!track.visible),
    );
}
