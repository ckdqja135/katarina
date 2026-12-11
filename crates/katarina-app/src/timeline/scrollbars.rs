//! 휠과 스크롤 막대.
//!
//! FilmCraft(`crates/ui-egui/src/panels/timeline/interact.rs`, `timeline/scrollbars.rs`)와 같이
//! 그냥 휠은 포인터 아래 칸(비디오·오디오)을 세로로, ⌘·⇧ 휠은 가로로 옮기고(설정 ▸ 타임라인 ▸ 타임라인 마우스
//! 스크롤이 가로면 그냥 휠과 ⌘ 휠이 서로 바뀐다), ⌥ 휠과 두 손가락 모으기는 포인터 자리를 중심으로 확대한다.
//! 아래쪽 가로 막대는 끌면 옮기고, 양 끝 손잡이를 끌면 반대쪽 끝을 고정한 채 확대한다.

use eframe::egui::{CursorIcon, Event, MouseWheelUnit, Rect, Sense, Stroke, Ui, pos2, vec2};

use super::layout::{self, Layout};
use super::{AUDIO_H, SCROLLBAR, TimelineView, VIDEO_H, WHEEL_LINE};
use crate::theme;

/// 이번 프레임의 휠을 반영한다. 무엇이든 바뀌었으면 `true`.
pub(super) fn wheel(view: &mut TimelineView, ui: &Ui, layout: &Layout) -> bool {
    let Some(p) = ui.input(|i| i.pointer.hover_pos()) else {
        return false;
    };
    let area = Rect::from_min_max(pos2(layout.panel.left(), layout.ruler.top()), layout.content.max);
    if !area.contains(p) || !ui.rect_contains_pointer(area) {
        return false;
    }
    let (events, zoom) = ui.input(|i| (i.events.clone(), i.zoom_delta()));
    let mut changed = false;
    for event in events {
        let Event::MouseWheel {
            unit, delta, modifiers, ..
        } = event
        else {
            continue;
        };
        let delta = match unit {
            MouseWheelUnit::Point => delta,
            MouseWheelUnit::Line => delta * WHEEL_LINE,
            MouseWheelUnit::Page => delta * layout.content.height(),
        };
        if modifiers.alt {
            // ⌥ 휠: 포인터 자리를 중심으로 확대.
            let factor = f64::from((1.0 + delta.y * 0.01).clamp(0.5, 2.0));
            view.zoom_about(
                layout,
                p.x.clamp(layout.content.left(), layout.content.right()),
                view.pps * factor,
            );
        } else if (view.behaviour.wheel_sideways != modifiers.command)
            || modifiers.shift
            || delta.x.abs() > delta.y.abs()
        {
            let dx = if delta.x.abs() > delta.y.abs() {
                delta.x
            } else {
                delta.y
            };
            view.scroll -= f64::from(dx) / view.pps;
            view.fitted = false;
            view.clamp_scroll(layout.content.width());
        } else if p.y < layout.audio_area.top() {
            // 비디오 칸은 아래(V1)에서부터 센다: 휠을 올리면 위 트랙이 보인다.
            view.v_scroll += delta.y;
        } else {
            view.a_scroll -= delta.y;
        }
        changed = true;
    }
    // 두 손가락 모으기.
    if zoom != 1.0 && !ui.input(|i| i.modifiers.command) {
        view.zoom_about(
            layout,
            p.x.clamp(layout.content.left(), layout.content.right()),
            view.pps * f64::from(zoom),
        );
        changed = true;
    }
    changed
}

/// 가로 확대 막대와 비디오·오디오 칸의 세로 막대.
pub(super) fn show(ui: &mut Ui, view: &mut TimelineView, layout: &Layout) {
    horizontal(ui, view, layout);
    let video_n = layout
        .rows
        .iter()
        .filter(|r| r.kind == katarina_core::TrackKind::Video)
        .count();
    let audio_n = layout.rows.len() - video_n;
    let x = layout.content.right()..=layout.panel.right();
    let video_max = layout::video_scroll_max(layout.video_area, video_n, VIDEO_H);
    if video_max > 0.0 {
        let bar = Rect::from_x_y_ranges(x.clone(), layout.video_area.y_range());
        // 비디오 칸은 아래에서부터 센 값이라 위쪽 기준으로 바꿔 그린다.
        let mut from_top = video_max - view.v_scroll;
        if vertical(ui, bar, &mut from_top, video_max, layout.video_area.height(), "video") {
            view.v_scroll = video_max - from_top;
        }
    }
    let audio_max = layout::audio_scroll_max(layout.audio_area, audio_n, AUDIO_H);
    if audio_max > 0.0 {
        let bar = Rect::from_x_y_ranges(x, layout.audio_area.y_range());
        vertical(
            ui,
            bar,
            &mut view.a_scroll,
            audio_max,
            layout.audio_area.height(),
            "audio",
        );
    }
}

/// 가로 막대: 타임라인 범위(시퀀스 + 10분) 안에서 보이는 구간.
fn horizontal(ui: &mut Ui, view: &mut TimelineView, layout: &Layout) {
    let area = Rect::from_min_max(
        pos2(layout.content.left(), layout.panel.bottom() - SCROLLBAR + 2.0),
        pos2(layout.content.right(), layout.panel.bottom() - 2.0),
    );
    let track = Rect::from_center_size(area.center(), vec2(area.width(), 13.0));
    let painter = ui.painter().clone();
    painter.rect_filled(track, 6.5, theme::separator());
    let extent = layout::extent(view.duration_seconds);
    let width = f64::from(track.width());
    let view_seconds = f64::from(layout.content.width()) / view.pps;
    let to_x = |seconds: f64| track.left() + (seconds / extent * width) as f32;
    let (mut left, mut right) = (to_x(view.scroll), to_x(view.scroll + view_seconds));
    if right - left < 34.0 {
        let mid = (left + right) / 2.0;
        (left, right) = (mid - 17.0, mid + 17.0);
    }
    let thumb = Rect::from_min_max(pos2(left, track.top()), pos2(right, track.bottom()));
    let handles = [thumb.left() + 4.5, thumb.right() - 4.5];

    let id = eframe::egui::Id::unique("timeline-hscroll");
    let response = ui.interact(track, id, Sense::click_and_drag());
    let dragging_handle = ui.ctx().memory(|m| m.data.get_temp::<Option<usize>>(id)).flatten();
    if response.drag_started()
        && let Some(p) = response.interact_pointer_pos()
    {
        let handle = handles.iter().position(|h| (p.x - h).abs() <= 6.0);
        ui.ctx().memory_mut(|m| m.data.insert_temp(id, handle));
    }
    if response.dragged() {
        let dx = f64::from(response.drag_delta().x) / width * extent;
        match dragging_handle {
            // 손잡이: 반대쪽 끝을 고정하고 확대.
            Some(0) => {
                let end = view.scroll + view_seconds;
                let start = (view.scroll + dx).min(end - 0.001);
                view.pps = f64::from(layout.content.width()) / (end - start);
                view.scroll = start;
            }
            Some(_) => {
                let end = (view.scroll + view_seconds + dx).max(view.scroll + 0.001);
                view.pps = f64::from(layout.content.width()) / (end - view.scroll);
            }
            None => view.scroll += dx,
        }
        let (min, max) = layout::zoom_range(layout.content.width(), view.duration_seconds);
        view.pps = view.pps.clamp(min, max);
        view.fitted = false;
        view.clamp_scroll(layout.content.width());
    } else if response.clicked()
        && let Some(p) = response.interact_pointer_pos()
        && !thumb.contains(p)
    {
        // 막대 옆을 누르면 그 자리가 가운데로 온다.
        let seconds = f64::from(p.x - track.left()) / width * extent;
        view.scroll = seconds - view_seconds / 2.0;
        view.fitted = false;
        view.clamp_scroll(layout.content.width());
    }
    if response.drag_stopped() {
        ui.ctx().memory_mut(|m| m.data.remove::<Option<usize>>(id));
    }
    let hovered = response.hovered() || response.dragged();
    painter.rect_filled(
        thumb,
        6.5,
        if hovered {
            theme::scroll_thumb_hover()
        } else {
            theme::scroll_thumb()
        },
    );
    for x in handles {
        painter.circle(
            pos2(x, thumb.center().y),
            4.5,
            theme::panel_bg(),
            Stroke::new(1.5, theme::text()),
        );
    }
    if let Some(p) = response.hover_pos()
        && handles.iter().any(|h| (p.x - h).abs() <= 6.0)
    {
        ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
    }
}

/// 세로 막대. 바뀌었으면 `true`.
fn vertical(ui: &mut Ui, bar: Rect, scroll: &mut f32, max: f32, view: f32, name: &str) -> bool {
    let track = bar.shrink2(vec2(4.0, 2.0));
    let total = max + view;
    let height = (track.height() * view / total).max(18.0);
    let top = track.top() + (track.height() - height) * (*scroll / max);
    let thumb = Rect::from_min_size(pos2(track.left(), top), vec2(track.width(), height));
    let response = ui.interact(
        track,
        eframe::egui::Id::unique(("timeline-vscroll", name)),
        Sense::drag(),
    );
    ui.painter().rect_filled(
        thumb,
        track.width() / 2.0,
        if response.hovered() || response.dragged() {
            theme::scroll_thumb_hover()
        } else {
            theme::scroll_thumb()
        },
    );
    if response.dragged() {
        let room = (track.height() - height).max(1.0);
        *scroll = (*scroll + response.drag_delta().y / room * max).clamp(0.0, max);
        return true;
    }
    false
}
