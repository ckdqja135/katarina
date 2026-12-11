//! 트랙 키프레임 줄(FilmCraft `crates/ui-egui/src/panels/timeline_automation.rs`)과 믹스 줄(FilmCraft
//! `crates/ui-egui/src/panels/timeline.rs`의 `mix_volume`).
//!
//! ```text
//!  A1 ◆ ┌───────────────────────────────────────── 볼륨 ┐ ← 줄 이름(오른쪽 위)
//!       │ ──────◆╲                 ╱◆───────────────────│ ← 트랙 키프레임(노란 선, 시퀀스 시각)
//!       │          ╲◆────────────◆╱                     │
//!       └───────────────────────────────────────────────┘
//!  믹스                                          [ 0.0 ] ← 믹스 볼륨(끌기·입력)
//! ```
//!
//! - 트랙 헤더의 ◆ 메뉴에서 오디오 트랙이 보일 줄(볼륨·패너·음소거)을 고른다. 고른 것은 저장하지 않는다.
//! - 줄은 자동화 모드가 끔이어도 저장한 키프레임을 그린다. 볼륨은 페이더 눈금, 나머지는 선형(음소거는 0·1)이다.
//! - 펜 도구나 ⌘-클릭으로 키프레임을 넣고, 마름모를 끌어 시간과 값을 함께 옮기고(이웃 사이로), 오른쪽 클릭 ▸
//!   삭제로 지운다. 끄는 동안 Esc는 취소다.
//! - 믹스 줄의 값은 끄는 동안 잡고 있다가 놓을 때 한 번 바꾸고(작업 내역 한 단계), 입력하면 바로 바꾼다.

use std::collections::HashMap;

use eframe::egui::{
    self, Align2, Color32, CursorIcon, DragValue, Pos2, Rect, Sense, Shape, Stroke, Ui, Vec2, pos2, vec2,
};
use katarina_core::{
    EditCommand, Lane, SeqFrame, Sequence, Strip, TICKS_PER_SECOND, Tick, Track, TrackId, TrackKind, lane_value_at,
};
use katarina_i18n::{t, t_dyn, tf};

use super::layout::Layout;
use super::{HEADER_W, TimelineEvent, TimelineView, Tool};
use crate::fader::{RANGE, db_to_pos, pos_to_db};
use crate::theme;

/// 트랙 키프레임의 색(FilmCraft `LANE_COL`).
pub(super) const COLOR: Color32 = Color32::from_rgb(0xe8, 0xc5, 0x47);
/// 오디오 칸 아래의 믹스 줄 높이.
pub(super) const MIX_H: f32 = 34.0;

/// 끄는 트랙 키프레임: 트랙, 줄, 처음 시각, 누른 자리와 마름모 가운데의 차이.
#[derive(Clone, Copy, Debug)]
pub(super) struct KeyDrag {
    track: TrackId,
    lane: Lane,
    at: Tick,
    grab: Vec2,
}

/// 줄의 키프레임 띠(이름 띠 아래부터 아래 4점 위까지).
fn band(row: Rect) -> Rect {
    Rect::from_min_max(
        pos2(row.left(), row.top() + 17.0),
        pos2(row.right(), row.bottom() - 4.0),
    )
}

/// 값(0.1 단위)의 띠 안 높이(0 아래 – 1 위). 볼륨은 페이더 눈금이다.
fn norm(lane: Lane, value: f64) -> f32 {
    match lane {
        Lane::Volume => db_to_pos(value / 10.0) as f32,
        Lane::Pan => ((value + 1000.0) / 2000.0).clamp(0.0, 1.0) as f32,
        Lane::Mute => value.clamp(0.0, 1.0) as f32,
    }
}

fn denorm(lane: Lane, n: f32) -> i32 {
    let n = f64::from(n.clamp(0.0, 1.0));
    match lane {
        Lane::Volume => (pos_to_db(n) * 10.0).round() as i32,
        Lane::Pan => (-1000.0 + 2000.0 * n).round() as i32,
        Lane::Mute => n.round() as i32,
    }
}

/// 줄에 그리는 값: 자동화 모드와 상관없이 저장한 키프레임, 없으면 고정 값.
fn stored(track: &Track, lane: Lane, at: Tick) -> f64 {
    lane_value_at(track.lanes.of(lane), at, lane.hold()).unwrap_or_else(|| f64::from(track.lane_static(lane)))
}

/// 가로 좌표의 시퀀스 시각(0 이후).
fn tick_at(layout: &Layout, x: f32) -> Tick {
    let seconds = layout.frame_f(x) / layout.fps();
    Tick((seconds * TICKS_PER_SECOND as f64).round().max(0.0) as i64)
}

fn x_of_tick(layout: &Layout, at: Tick) -> f32 {
    layout.x_of(at.0 as f64 / TICKS_PER_SECOND as f64 * layout.fps())
}

/// 값의 글(볼륨은 dB, 나머지는 그대로).
fn value_text(lane: Lane, value: i32) -> String {
    match lane {
        Lane::Volume if f64::from(value) / 10.0 <= RANGE.0 => "-∞ dB".to_string(),
        Lane::Volume => format!("{:.2} dB", f64::from(value) / 10.0),
        Lane::Pan => format!("{:.2}", f64::from(value) / 10.0),
        Lane::Mute => format!("{value}"),
    }
}

/// 보이는 트랙 키프레임 줄을 그리고 고친다(클립과 볼륨 선 위). 넣기는 펜 도구나 ⌘-클릭, 마름모는 끌어 옮기고 오른쪽
/// 클릭으로 지운다.
pub(super) fn show(
    view: &mut TimelineView,
    ui: &mut Ui,
    layout: &Layout,
    sequence: &Sequence,
    tool: Tool,
    events: &mut Vec<TimelineEvent>,
) {
    if view.track_lanes.is_empty() {
        view.lane_drag = None;
        return;
    }
    let pointer = ui.input(|i| i.pointer.interact_pos());
    if view.lane_drag.is_some() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        view.lane_drag = None;
        view.cancelled = true;
    }
    let drag = view.lane_drag;
    let adding = tool == Tool::Pen || ui.input(|i| i.modifiers.command);
    let edit = |command: EditCommand, events: &mut Vec<TimelineEvent>| {
        events.push(TimelineEvent::Edit(Box::new(command)));
    };
    for row in layout.rows.iter().filter(|r| r.kind == TrackKind::Audio) {
        let Some(lane) = view.track_lanes.get(&row.track).copied() else {
            continue;
        };
        let Some(track) = sequence.track(row.track) else {
            continue;
        };
        let strip = Strip::Track(track.id);
        let b = band(row.rect);
        let vis = b.intersect(layout.visible(row)).intersect(layout.content);
        if vis.height() <= 2.0 {
            continue;
        }
        let p = ui
            .painter()
            .with_clip_rect(vis.expand2(vec2(0.0, 5.0)).intersect(layout.content));
        let y_of = |v: f64| b.bottom() - norm(lane, v) * b.height();
        // 선: 2점마다 값을 읽는다.
        let mut points = Vec::new();
        let mut x = vis.left();
        while x <= vis.right() + 2.0 {
            points.push(pos2(x, y_of(stored(track, lane, tick_at(layout, x)))));
            x += 2.0;
        }
        let shadow: Vec<Pos2> = points.iter().map(|q| *q + vec2(0.0, 1.0)).collect();
        p.add(Shape::line(shadow, Stroke::new(1.0, Color32::BLACK)));
        p.add(Shape::line(points, Stroke::new(1.5, COLOR)));
        p.text(
            pos2(vis.right() - 4.0, b.top() + 1.0),
            Align2::RIGHT_TOP,
            t_dyn(lane.name()),
            theme::ui(9.5),
            COLOR.gamma_multiply(0.85),
        );
        // 키프레임 넣기.
        if adding {
            let response = ui.interact(vis, egui::Id::unique(("lane-band", track.id)), Sense::click());
            response.widget_info(|| {
                egui::WidgetInfo::labeled(
                    egui::Role::Button,
                    true,
                    tf!(
                        "{track} {lane} 트랙 키프레임",
                        track = track.name,
                        lane = t_dyn(lane.name())
                    ),
                )
            });
            if response.hovered() {
                ui.ctx().set_cursor_icon(CursorIcon::Crosshair);
            }
            if response.clicked()
                && let Some(at) = pointer
            {
                let value = denorm(lane, (b.bottom() - at.y) / b.height());
                edit(
                    EditCommand::AddTrackKeyframe {
                        strip,
                        lane,
                        at: tick_at(layout, at.x),
                        value,
                    },
                    events,
                );
            }
        }
        // 마름모.
        for (i, key) in track.lanes.of(lane).iter().enumerate() {
            let mut c = pos2(x_of_tick(layout, key.at), y_of(f64::from(key.value)));
            let dragging = drag.filter(|d| d.track == track.id && d.lane == lane && d.at == key.at);
            if let (Some(d), Some(at)) = (dragging, pointer) {
                c = at - d.grab;
                c.y = c.y.clamp(b.top(), b.bottom());
            }
            if c.x < vis.left() - 6.0 || c.x > vis.right() + 6.0 {
                continue;
            }
            let hit = Rect::from_center_size(c, vec2(11.0, 11.0));
            let response = ui.interact(
                hit,
                egui::Id::unique(("lane-key", track.id, i)),
                Sense::click_and_drag(),
            );
            let name = tf!(
                "{track} {lane} 키프레임 {n}",
                track = track.name,
                lane = t_dyn(lane.name()),
                n = i + 1
            );
            response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &name));
            let hot = response.hovered() || dragging.is_some();
            let r = 4.5;
            p.add(Shape::convex_polygon(
                vec![c + vec2(0.0, -r), c + vec2(r, 0.0), c + vec2(0.0, r), c + vec2(-r, 0.0)],
                if hot { Color32::WHITE } else { COLOR },
                Stroke::NONE,
            ));
            if response.drag_started_by(egui::PointerButton::Primary)
                && let Some(at) = pointer
            {
                view.lane_drag = Some(KeyDrag {
                    track: track.id,
                    lane,
                    at: key.at,
                    grab: at - c,
                });
            }
            if let Some(d) = dragging {
                let value = denorm(lane, (b.bottom() - c.y) / b.height());
                if response.drag_stopped() {
                    edit(
                        EditCommand::MoveTrackKeyframe {
                            strip,
                            lane,
                            at: d.at,
                            to: tick_at(layout, c.x),
                            value,
                        },
                        events,
                    );
                    view.lane_drag = None;
                } else if let Some(at) = pointer {
                    super::volume::tooltip_text(ui, at, &value_text(lane, value));
                }
            }
            let at = key.at;
            response.context_menu(|ui| {
                theme::menu_style(ui.style_mut());
                if ui.button(t!("삭제")).clicked() {
                    edit(EditCommand::DeleteTrackKeyframe { strip, lane, at }, events);
                    ui.close();
                }
            });
        }
    }
    if view.lane_drag.is_some() && !ui.input(|i| i.pointer.any_down()) {
        view.lane_drag = None;
    }
}

/// 오디오 칸 아래의 믹스 줄: 이름과 믹스 볼륨(재생 헤드 자리의 값). 끄는 동안의 값은 놓을 때 한 번 바꾸고, 입력한
/// 값은 바로 바꾼다.
pub(super) fn mix_row(
    view: &mut TimelineView,
    ui: &mut Ui,
    layout: &Layout,
    sequence: &Sequence,
    playhead: SeqFrame,
    events: &mut Vec<TimelineEvent>,
) {
    let row = Rect::from_min_max(
        pos2(layout.panel.left(), layout.audio_area.bottom()),
        pos2(layout.content.right(), layout.audio_area.bottom() + MIX_H),
    );
    let painter = ui.painter().with_clip_rect(row);
    painter.rect_filled(row, 0.0, theme::panel_bg());
    painter.line_segment(
        [pos2(row.left(), row.top() + 0.5), pos2(row.right(), row.top() + 0.5)],
        Stroke::new(1.0, theme::separator()),
    );
    painter.text(
        pos2(row.left() + 44.0, row.center().y),
        Align2::LEFT_CENTER,
        t!("믹스"),
        theme::ui(11.5),
        theme::text(),
    );
    let at = sequence.frame_rate().frame_to_tick(playhead.0);
    let mut db = view
        .mix_held
        .unwrap_or_else(|| sequence.mix().value(at) / 10.0)
        .max(RANGE.0);
    let field = Rect::from_min_max(
        pos2(row.left() + HEADER_W - 72.0, row.top() + 6.0),
        pos2(row.left() + HEADER_W - 8.0, row.bottom() - 6.0),
    );
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(field)
            .layout(egui::Layout::right_to_left(egui::Align::Center))
            .id_salt("timeline-mix"),
    );
    let response = child.add(
        DragValue::new(&mut db)
            .speed(0.1)
            .range(RANGE.0..=RANGE.1)
            .fixed_decimals(1)
            .custom_parser(crate::text::calc)
            // 입력은 Enter나 칸을 나올 때 한 번 바꾼다(작업 내역 한 단계).
            .update_while_editing(false),
    );
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::SpinButton, true, t!("타임라인 믹스 볼륨")));
    let set = |db: f64| {
        TimelineEvent::Edit(Box::new(EditCommand::SetStripValue {
            strip: Strip::Mix,
            lane: Lane::Volume,
            value: (db * 10.0).round() as i32,
            at,
        }))
    };
    if response.dragged() {
        if response.changed() || view.mix_held.is_some() {
            view.mix_held = Some(db);
        }
    } else if response.changed() {
        // 입력한 값은 바로 바꾼다.
        events.push(set(db));
    }
    if response.drag_stopped()
        && let Some(held) = view.mix_held.take()
    {
        events.push(set(held));
    }
}

/// 헤더의 ◆ 메뉴가 고른 줄들(트랙마다, 저장하지 않는다).
pub(super) type ShownLanes = HashMap<TrackId, Lane>;
