//! 오디오 클립의 볼륨 선(FilmCraft `crates/ui-egui/src/panels/timeline_volume.rs`): 클립 위에 흰 선으로 볼륨을
//! 그리고, 선을 위아래로 끌어 볼륨을 바꾼다.
//!
//! ```text
//!  ┌──────────────────────────────────┐
//!  │ 소리.wav  ─────◆╲                │ ← 선(키프레임 ◆). 위가 크다(페이더와 같은 눈금)
//!  │ ▁▃▅▃▁▂▄▆▄▂      ╲◆──────────────│
//!  └──────────────────────────────────┘
//! ```
//!
//! - 선에서 4점 안을 끌면: 키프레임이 없으면 볼륨이, 있으면 누른 자리 앞뒤 키프레임 둘이 함께 오르내린다.
//! - ⌘를 누르고 선을 누르면 그 프레임에 키프레임을 넣는다(키프레임 자리면 뺀다).
//! - 키프레임을 끌면 시간과 볼륨이 함께 바뀐다(프레임 단위, 이웃 키프레임과 한 프레임 이상 떨어진다).
//! - 끄는 동안의 변경은 작업 내역 한 단계이고, 끄는 동안 dB 값이 포인터 옆에 보인다.

use eframe::egui::{Color32, CursorIcon, Painter, Pos2, Rect, Response, Shape, Stroke, Ui, pos2, vec2};
use katarina_core::keyframe_edit::{KeyChange, KeyRef, KeyTarget, moved_key_time};
use katarina_core::{Clip, ClipId, EditCommand, EffectEdit, Effects, Property, SeqFrame, Sequence, Tick, TrackKind};

use super::layout::Layout;
use super::{TimelineEvent, TimelineView};
use crate::theme;

/// 선을 잡는 거리(점).
const GRAB: f32 = 4.0;
/// 끌 때의 범위(dB).
const RANGE: (f64, f64) = (-96.0, 15.0);
/// 페이더 눈금: (dB, 0–1 자리).
const TAPER: [(f64, f64); 10] = [
    (-96.0, 0.0),
    (-60.0, 0.05),
    (-40.0, 0.14),
    (-30.0, 0.24),
    (-20.0, 0.38),
    (-12.0, 0.52),
    (-6.0, 0.64),
    (0.0, 0.76),
    (6.0, 0.88),
    (15.0, 1.0),
];

fn db_to_pos(db: f64) -> f64 {
    let db = db.clamp(RANGE.0, RANGE.1);
    for w in TAPER.windows(2) {
        let ((d0, p0), (d1, p1)) = (w[0], w[1]);
        if db <= d1 {
            return p0 + (db - d0) / (d1 - d0) * (p1 - p0);
        }
    }
    1.0
}

fn pos_to_db(pos: f64) -> f64 {
    let pos = pos.clamp(0.0, 1.0);
    for w in TAPER.windows(2) {
        let ((d0, p0), (d1, p1)) = (w[0], w[1]);
        if pos <= p1 {
            return d0 + (pos - p0) / (p1 - p0) * (d1 - d0);
        }
    }
    RANGE.1
}

/// 끄는 중인 것.
#[derive(Clone, Debug)]
pub(super) enum VolumeDrag {
    /// 선을 누르고 아직 끌지 않았다(그냥 누르기면 클립을 고른다).
    Armed { clip: ClipId, from: Pos2 },
    /// 선을 끈다: 누를 때의 dB와 y, 움직일 키프레임들(없으면 고정 볼륨)과 그 처음 값, 첫 변경을 보냈는지.
    Line {
        clip: ClipId,
        from_db: f64,
        press_y: f32,
        band_h: f32,
        keys: Vec<(Tick, i32)>,
        sent: bool,
    },
    /// 키프레임을 끈다: 그 키프레임의 지금 시각.
    Key { clip: ClipId, at: Tick, sent: bool },
}

/// 클립 몸통 안의 선이 그려지는 띠(아래가 −96 dB, 위가 +15 dB). 너무 낮으면 `None`.
fn band(body: Rect) -> Option<Rect> {
    let band = Rect::from_min_max(
        pos2(body.left(), body.top() + 17.0),
        pos2(body.right(), body.bottom() - 3.0),
    );
    (band.height() >= 6.0).then_some(band)
}

fn y_of(band: Rect, db: f64) -> f32 {
    band.bottom() - db_to_pos(db) as f32 * band.height()
}

fn db_at(clip: &Clip, frame: i64, rate: katarina_core::FrameRate) -> f64 {
    f64::from(clip.effects_at(SeqFrame(frame), rate).volume) / 10.0
}

/// 오디오 클립들의 볼륨 선과 키프레임.
pub(super) fn draw(painter: &Painter, layout: &Layout, sequence: &Sequence, view: &TimelineView) {
    let rate = sequence.frame_rate();
    for row in layout.rows.iter().filter(|r| r.kind == TrackKind::Audio) {
        let lane = layout.visible(row).intersect(layout.content);
        let Some(track) = sequence.track(row.track).filter(|_| lane.is_positive()) else {
            continue;
        };
        let p = painter.with_clip_rect(lane);
        for clip in track.clips() {
            let (left, right) = (layout.x_of(clip.start.0 as f64), layout.x_of(clip.end().0 as f64));
            if right < lane.left() || left > lane.right() {
                continue;
            }
            let body = Rect::from_min_max(pos2(left, row.rect.top() + 1.0), pos2(right, row.rect.bottom() - 1.0));
            let Some(band) = band(body) else { continue };
            let keys = &clip.keyframes.volume;
            let points: Vec<Pos2> = if keys.is_empty() {
                let y = y_of(band, f64::from(clip.effects.volume) / 10.0);
                vec![pos2(left, y), pos2(right, y)]
            } else {
                let (from, to) = (left.max(lane.left()), right.min(lane.right()));
                let mut x = from;
                let mut out = Vec::new();
                while x <= to && out.len() < 4096 {
                    let frame = layout.frame_at(x).0.clamp(clip.start.0, clip.end().0 - 1);
                    out.push(pos2(x, y_of(band, db_at(clip, frame, rate))));
                    x += 2.0;
                }
                out
            };
            let shadow: Vec<Pos2> = points.iter().map(|q| *q + vec2(0.0, 1.0)).collect();
            p.add(Shape::line(shadow, Stroke::new(1.0, Color32::BLACK)));
            p.add(Shape::line(points, Stroke::new(1.0, Color32::WHITE)));
            let dragging = |at: Tick| matches!(&view.volume_drag, Some(VolumeDrag::Key { clip: c, at: a, .. }) if *c == clip.id && *a == at);
            for k in keys {
                let frame = clip.key_frame(k.at, rate).0;
                let c = pos2(layout.x_of(frame as f64), y_of(band, f64::from(k.value.0) / 10.0));
                let colour = if dragging(k.at) {
                    Color32::WHITE
                } else {
                    Color32::from_rgb(0xc8, 0xc8, 0xc8)
                };
                let r = 4.5;
                p.add(Shape::convex_polygon(
                    vec![c + vec2(0.0, -r), c + vec2(r, 0.0), c + vec2(0.0, r), c + vec2(-r, 0.0)],
                    colour,
                    Stroke::NONE,
                ));
            }
        }
    }
}

/// 트랙 `track`의 `frame`에 있는 클립의 볼륨 선 위 점.
pub(super) fn point(layout: &Layout, sequence: &Sequence, track: katarina_core::TrackId, frame: i64) -> Option<Pos2> {
    let row = layout.row(track)?;
    let clip = sequence
        .track(track)?
        .clips()
        .iter()
        .find(|c| c.start.0 <= frame && frame < c.end().0)?;
    let body = Rect::from_min_max(
        pos2(layout.x_of(clip.start.0 as f64), row.rect.top() + 1.0),
        pos2(layout.x_of(clip.end().0 as f64), row.rect.bottom() - 1.0),
    );
    let band = band(body)?;
    Some(pos2(
        layout.x_of(frame as f64 + 0.5),
        y_of(band, db_at(clip, frame, sequence.frame_rate())),
    ))
}

/// 포인터 아래의 볼륨: (클립, 그 클립의 몸통과 띠, 누른 자리의 키프레임).
struct Under<'a> {
    clip: &'a Clip,
    band: Rect,
    key: Option<Tick>,
}

fn under<'a>(layout: &Layout, sequence: &'a Sequence, p: Pos2) -> Option<Under<'a>> {
    let rate = sequence.frame_rate();
    let row = layout.row_at(p).filter(|r| r.kind == TrackKind::Audio)?;
    let track = sequence.track(row.track).filter(|t| !t.locked)?;
    let frame = layout.frame_at(p.x).0;
    let clip = track.clips().iter().find(|c| c.start.0 <= frame && frame < c.end().0)?;
    let body = Rect::from_min_max(
        pos2(layout.x_of(clip.start.0 as f64), row.rect.top() + 1.0),
        pos2(layout.x_of(clip.end().0 as f64), row.rect.bottom() - 1.0),
    );
    let band = band(body)?;
    // 키프레임 먼저(11×11).
    let key = clip.keyframes.volume.iter().find(|k| {
        let c = pos2(
            layout.x_of(clip.key_frame(k.at, rate).0 as f64),
            y_of(band, f64::from(k.value.0) / 10.0),
        );
        Rect::from_center_size(c, vec2(11.0, 11.0)).contains(p)
    });
    if let Some(k) = key {
        return Some(Under {
            clip,
            band,
            key: Some(k.at),
        });
    }
    let y = y_of(band, db_at(clip, frame, rate));
    ((p.y - y).abs() <= GRAB).then_some(Under { clip, band, key: None })
}

fn edit(command: EditCommand, sent: &mut bool, events: &mut Vec<TimelineEvent>) {
    events.push(TimelineEvent::EditDrag(Box::new(command), !*sent));
    *sent = true;
}

/// 볼륨 선의 누르기·끌기. 이 조작이 받았으면 참(타임라인의 다른 조작은 하지 않는다). 그냥 누르기는 클립을
/// 고르도록 넘긴다.
pub(super) fn handle(
    view: &mut TimelineView,
    ui: &Ui,
    response: &Response,
    layout: &Layout,
    sequence: &Sequence,
    playhead: SeqFrame,
    events: &mut Vec<TimelineEvent>,
) -> bool {
    let rate = sequence.frame_rate();
    let command = ui.input(|i| i.modifiers.command);
    let pointer = ui.input(|i| i.pointer.latest_pos());
    // 포인터 모양.
    if view.volume_drag.is_none()
        && let Some(p) = response.hover_pos()
        && under(layout, sequence, p).is_some()
    {
        ui.ctx().set_cursor_icon(if command {
            CursorIcon::Crosshair
        } else {
            CursorIcon::ResizeVertical
        });
    }
    // 누르기.
    if response.is_pointer_button_down_on()
        && ui.input(|i| i.pointer.primary_pressed())
        && let Some(p) = ui.input(|i| i.pointer.press_origin())
        && let Some(u) = under(layout, sequence, p)
    {
        let clip = u.clip;
        if command {
            // ⌘: 그 프레임에 키프레임 넣기·빼기(키프레임이 없으면 시계를 켠다).
            let at = SeqFrame(layout.edge_at(p.x).0.clamp(clip.start.0, clip.end().0 - 1));
            let command = if clip.keyframes.volume.is_empty() {
                EditCommand::ToggleAnimation {
                    clip: clip.id,
                    property: Property::Volume,
                    at,
                }
            } else {
                EditCommand::ToggleKeyframe {
                    clip: clip.id,
                    property: Property::Volume,
                    at,
                }
            };
            events.push(TimelineEvent::Edit(Box::new(command)));
            view.volume_drag = None;
            return true;
        }
        view.volume_drag = Some(match u.key {
            Some(at) => VolumeDrag::Key {
                clip: clip.id,
                at,
                sent: false,
            },
            None => VolumeDrag::Armed { clip: clip.id, from: p },
        });
        // 키프레임을 누르면 다른 조작은 하지 않는다. 선은 그냥 누르기면 클립을 고른다.
        return u.key.is_some();
    }
    let Some(drag) = view.volume_drag.clone() else {
        return false;
    };
    if !ui.input(|i| i.pointer.primary_down()) || ui.input(|i| i.key_pressed(eframe::egui::Key::Escape)) {
        view.volume_drag = None;
        return !matches!(drag, VolumeDrag::Armed { .. });
    }
    let Some(p) = pointer else { return true };
    let clip_of = |id| sequence.clip(id).map(|(_, c)| c.clone());
    match drag {
        VolumeDrag::Armed { clip, from } => {
            if !response.drag_started() {
                return false;
            }
            let Some(c) = clip_of(clip) else { return false };
            let Some(u) = under(layout, sequence, from) else {
                return false;
            };
            let m = c.key_time(layout.frame_at(from.x), rate);
            // 누른 자리 앞(≤)과 뒤(>)의 키프레임.
            let keys: Vec<(Tick, i32)> = {
                let ks = &c.keyframes.volume;
                let before = ks.iter().rev().find(|k| k.at <= m);
                let after = ks.iter().find(|k| k.at > m);
                before.into_iter().chain(after).map(|k| (k.at, k.value.0)).collect()
            };
            view.volume_drag = Some(VolumeDrag::Line {
                clip,
                from_db: db_at(&c, layout.frame_at(from.x).0, rate),
                press_y: from.y,
                band_h: u.band.height(),
                keys,
                sent: false,
            });
            true
        }
        VolumeDrag::Line {
            clip,
            from_db,
            press_y,
            band_h,
            keys,
            mut sent,
        } => {
            let new = pos_to_db(db_to_pos(from_db) + f64::from((press_y - p.y) / band_h.max(1.0)));
            let tenths = |db: f64| (db.clamp(RANGE.0, RANGE.1) * 10.0).round() as i32;
            if keys.is_empty() {
                let Some(c) = clip_of(clip) else { return true };
                if tenths(new) != c.effects.volume {
                    edit(
                        EditCommand::SetEffects {
                            clip,
                            effects: Effects {
                                volume: tenths(new),
                                ..c.effects
                            },
                            edit: EffectEdit::Volume,
                            at: playhead,
                        },
                        &mut sent,
                        events,
                    );
                }
            } else {
                for (at, from) in &keys {
                    let value = tenths(f64::from(*from) / 10.0 + new - from_db);
                    edit(
                        EditCommand::SetKeyframe {
                            key: KeyRef {
                                clip,
                                target: KeyTarget::Intrinsic(Property::Volume),
                                at: *at,
                            },
                            change: KeyChange {
                                value: Some((value, 0)),
                                ..KeyChange::default()
                            },
                        },
                        &mut sent,
                        events,
                    );
                }
            }
            tooltip(ui, p, new);
            view.volume_drag = Some(VolumeDrag::Line {
                clip,
                from_db,
                press_y,
                band_h,
                keys,
                sent,
            });
            true
        }
        VolumeDrag::Key { clip, at, mut sent } => {
            let Some(c) = clip_of(clip) else { return true };
            let Some(row) = layout.rows.iter().find(|r| {
                sequence
                    .track(r.track)
                    .is_some_and(|t| t.clips().iter().any(|x| x.id == clip))
            }) else {
                return true;
            };
            let body = Rect::from_min_max(
                pos2(layout.x_of(c.start.0 as f64), row.rect.top() + 1.0),
                pos2(layout.x_of(c.end().0 as f64), row.rect.bottom() - 1.0),
            );
            let Some(band) = band(body) else { return true };
            // 시간: 프레임 단위, 클립 안, 이웃 키프레임과 한 프레임 이상.
            let frames: Vec<i64> = c.keyframes.volume.iter().map(|k| c.key_frame(k.at, rate).0).collect();
            let here = c.key_frame(at, rate).0;
            let (lo, hi) = (
                frames.iter().filter(|f| **f < here).max().map_or(c.start.0, |f| f + 1),
                frames
                    .iter()
                    .filter(|f| **f > here)
                    .min()
                    .map_or(c.end().0 - 1, |f| f - 1),
            );
            let target = layout.edge_at(p.x).0.clamp(lo, hi.max(lo));
            let db = pos_to_db(f64::from((band.bottom() - p.y) / band.height().max(1.0)));
            // 시간과 값을 한 명령으로(끄는 동안 작업 내역 한 단계).
            let now = if target != here {
                moved_key_time(&c, rate, at, target - here)
            } else {
                at
            };
            let value = (db * 10.0).round() as i32;
            let same = c
                .keyframes
                .volume
                .iter()
                .find(|k| k.at == at)
                .is_some_and(|k| k.value.0 == value);
            if now != at || !same {
                edit(
                    EditCommand::SetKeyframe {
                        key: KeyRef {
                            clip,
                            target: KeyTarget::Intrinsic(Property::Volume),
                            at,
                        },
                        change: KeyChange {
                            value: Some((value, 0)),
                            at: Some(now),
                            ..KeyChange::default()
                        },
                    },
                    &mut sent,
                    events,
                );
            }
            tooltip(ui, p, db);
            view.volume_drag = Some(VolumeDrag::Key { clip, at: now, sent });
            true
        }
    }
}

/// 끄는 동안 포인터 옆의 dB 값.
fn tooltip(ui: &Ui, p: Pos2, db: f64) {
    let text = if db <= RANGE.0 {
        "    -∞ dB".to_string()
    } else {
        format!("{db:>+7.2} dB")
    };
    let painter = ui.ctx().layer_painter(eframe::egui::LayerId::new(
        eframe::egui::Order::Tooltip,
        eframe::egui::Id::unique("volume-tooltip"),
    ));
    let galley = painter.layout_no_wrap(text, eframe::egui::FontId::monospace(12.0), theme::TEXT);
    let rect = Rect::from_min_size(p + vec2(12.0, -24.0), galley.size() + vec2(10.0, 6.0));
    painter.rect_filled(rect, 3.0, theme::PANEL_BG);
    painter.galley(rect.min + vec2(5.0, 3.0), galley, theme::TEXT);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fader_taper_round_trips() {
        for db in [-96.0, -50.0, -12.0, -3.0, 0.0, 4.5, 15.0] {
            assert!((pos_to_db(db_to_pos(db)) - db).abs() < 1e-9, "{db}");
        }
        assert_eq!(db_to_pos(0.0), 0.76);
        assert_eq!(db_to_pos(-200.0), 0.0);
    }
}
