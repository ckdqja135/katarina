//! 시간 다시 매기기를 쓰는 영상 클립의 속도 선(프리미어의 클립 고무줄 ▸ 시간 다시 매기기 ▸ 속도, FilmCraft에는
//! 없다): 클립 위에 흰 선으로 속도를 그리고, 선을 위아래로 끌어 구간의 속도를 바꾼다. 키프레임은 그 위에 두 쪽으로
//! 보인다.
//!
//! ```text
//!  ┌───────────────────────────────────────────┐
//!  │ 달리기.mp4        ◆            ◀━━━━▶      │ ← 키프레임. 두 쪽이 벌어진 사이가 속도 전환
//!  │                   ┌───────────╲            │
//!  │ ──────────────────┘            ╲────────── │ ← 속도 선(가운데가 100%, 위가 빠르다)
//!  └───────────────────────────────────────────┘
//! ```
//!
//! - 선을 위아래로 끌면 누른 구간(키프레임 사이)의 속도가 바뀐다(1점에 1%씩, 1% 단위). 낮은 트랙에서도 값을
//!   맞출 수 있게 선의 높이와 따로 센다. 클립은 같은 원본 끝까지 보이게 길이가 바뀐다.
//! - ⌘를 누르고 선을 누르면 그 프레임에 키프레임을 넣고, 키프레임을 누르면 뺀다.
//! - 키프레임의 왼쪽(과 벌어진 사이)을 끌면 키프레임이 옮겨지고, 오른쪽을 끌면 속도 전환 길이가 바뀐다. ⌥를 누르면
//!   어느 쪽이든 옮긴다(프리미어와 같다).
//! - ⌘를 누르고 키프레임을 오른쪽으로 끌면 그만큼 거꾸로 재생했다가 다시 오고(‹‹‹), ⌥⌘로 끌면 그만큼 그 장에 멈춰
//!   있는다(❘❘❘). 프리미어와 같다.
//! - 속도 전환의 가운데 점을 좌우로 끌면 전환이 곡선이 된다(1점에 1%).
//! - 끄는 동안의 변경은 작업 내역 한 단계이고, 끄는 동안 값이 포인터 옆에 보인다.

use eframe::egui::{Color32, CursorIcon, Painter, Pos2, Rect, Response, Shape, Stroke, Ui, pos2, vec2};
use katarina_core::{
    Clip, ClipId, EditCommand, FULL_SPEED, FrameRate, MAX_PAUSE, MAX_RAMP, RemapKeyChange, SeqFrame, Sequence,
    TrackKind,
};
use katarina_i18n::tf;

use super::layout::Layout;
use super::{TimelineEvent, TimelineView};

/// 선을 잡는 거리(점).
const GRAB: f32 = 4.0;
/// 키프레임 줄의 높이와 한 쪽의 너비.
const KEYS_H: f32 = 10.0;
const HALF_W: f32 = 5.0;
/// 선을 끌어 줄 수 있는 속도(0.01% 단위): 10%–1000%. 그 밖은 효과 컨트롤에서 적는다.
const DRAGGED: (f64, f64) = (1_000.0, 100_000.0);
/// 선을 1점 끌 때 속도가 바뀌는 비율.
const PER_POINT: f64 = 1.01;

/// 끄는 중인 것.
#[derive(Clone, Debug)]
pub(super) enum SpeedDrag {
    /// 선을 누르고 아직 끌지 않았다(그냥 누르기면 클립을 고른다).
    Armed { clip: ClipId, from: Pos2 },
    /// 선을 끈다: 바꿀 구간, 누를 때의 속도와 y, 첫 변경을 보냈는지.
    Line {
        clip: ClipId,
        segment: usize,
        from_speed: f64,
        press_y: f32,
        sent: bool,
    },
    /// 키프레임을 옮긴다: 누른 자리에서 키프레임까지의 거리(끌기 시작할 때 튀지 않게).
    Key {
        clip: ClipId,
        key: usize,
        grab: f32,
        sent: bool,
    },
    /// 키프레임의 속도 전환 길이를 바꾼다: 누른 자리에서 전환 끝까지의 거리.
    Ramp {
        clip: ClipId,
        key: usize,
        grab: f32,
        sent: bool,
    },
    /// ⌘로 키프레임을 끈다: 누른 x에서 끈 만큼 거꾸로 재생(`hold`면 정지 구간)을 둔다. 끌지 않고 놓으면 키프레임을
    /// 뺀다.
    Pause {
        clip: ClipId,
        key: usize,
        hold: bool,
        press_x: f32,
        sent: bool,
    },
    /// 속도 전환의 곡선을 바꾼다: 누른 x와 그때의 곡선.
    Ease {
        clip: ClipId,
        key: usize,
        press_x: f32,
        from: u8,
        sent: bool,
    },
}

/// 클립 몸통 안에서 키프레임 줄과 그 아래 선이 그려지는 띠. 너무 낮으면 `None`.
fn bands(body: Rect) -> Option<(f32, Rect)> {
    let top = body.top() + 17.0;
    let line = Rect::from_min_max(pos2(body.left(), top + KEYS_H), pos2(body.right(), body.bottom() - 3.0));
    (line.height() >= 6.0).then_some((top + KEYS_H / 2.0, line))
}

/// 띠 안의 높이: 가운데가 100%, 위 끝이 400%, 아래 끝이 25%(로그 눈금, 그 밖은 끝에 붙는다).
fn y_of(band: Rect, speed: f64) -> f32 {
    let n = 0.5 + (speed.max(1.0) / f64::from(FULL_SPEED)).log2() / 4.0;
    band.bottom() - n.clamp(0.0, 1.0) as f32 * band.height()
}

fn body_of(layout: &Layout, row: Rect, clip: &Clip) -> Rect {
    Rect::from_min_max(
        pos2(layout.x_of(clip.start.0 as f64), row.top() + 1.0),
        pos2(layout.x_of(clip.end().0 as f64), row.bottom() - 1.0),
    )
}

/// 클립 안에 보이는 키프레임 하나: 번호, 키프레임의 x, 정지 구간이나 거꾸로 재생이 끝나는 x, 속도 전환이 끝나는 x.
#[derive(Clone, Copy)]
struct KeyAt {
    key: usize,
    at: f32,
    paused: f32,
    end: f32,
}

impl KeyAt {
    /// 속도 전환의 곡선을 잡는 점(전환이 그릴 만큼 길 때).
    fn ease_x(&self) -> Option<f32> {
        (self.end - self.paused >= 14.0).then_some((self.paused + self.end) / 2.0)
    }
}

/// 클립 안에 보이는 키프레임들.
fn keys(layout: &Layout, clip: &Clip, rate: FrameRate) -> Vec<KeyAt> {
    let Some(remap) = &clip.remap else { return Vec::new() };
    let x = |t: f64| layout.x_of(clip.start.0 as f64 + t.min(clip.frames as f64));
    let spans = remap.key_spans(clip.source_in, rate);
    let inside = spans
        .iter()
        .enumerate()
        .filter(|(_, (at, ..))| (0.0..clip.frames as f64).contains(at));
    inside
        .map(|(key, (at, paused, end))| KeyAt {
            key,
            at: x(*at),
            paused: x(*paused),
            end: x(*end),
        })
        .collect()
}

fn triangle(p: &Painter, edge: f32, tip: f32, y: f32, colour: Color32) {
    let points = vec![pos2(edge, y - HALF_W), pos2(tip, y), pos2(edge, y + HALF_W)];
    p.add(Shape::convex_polygon(points, colour, Stroke::new(1.0, Color32::BLACK)));
}

/// 시간 다시 매기기를 쓰는 영상 클립들의 속도 선과 키프레임.
pub(super) fn draw(painter: &Painter, layout: &Layout, sequence: &Sequence, view: &TimelineView) {
    let rate = sequence.frame_rate();
    for row in layout.rows.iter().filter(|r| r.kind == TrackKind::Video) {
        let lane = layout.visible(row).intersect(layout.content);
        let Some(track) = sequence.track(row.track).filter(|_| lane.is_positive()) else {
            continue;
        };
        let p = painter.with_clip_rect(lane);
        for clip in track.clips() {
            let Some(remap) = &clip.remap else { continue };
            let body = body_of(layout, row.rect, clip);
            if body.right() < lane.left() || body.left() > lane.right() {
                continue;
            }
            let Some((keys_y, band)) = bands(body) else { continue };
            let line = remap.speed_line(clip.source_in, clip.frames, rate);
            let points: Vec<Pos2> = line
                .iter()
                .map(|(t, speed)| pos2(layout.x_of(clip.start.0 as f64 + t), y_of(band, *speed)))
                .collect();
            let shadow: Vec<Pos2> = points.iter().map(|q| *q + vec2(0.0, 1.0)).collect();
            p.add(Shape::line(shadow, Stroke::new(1.0, Color32::BLACK)));
            p.add(Shape::line(points, Stroke::new(1.0, Color32::WHITE)));
            for k in keys(layout, clip, rate) {
                let (i, at, end) = (k.key, k.at, k.end);
                let held = matches!(&view.speed_drag,
                    Some(SpeedDrag::Key { clip: c, key, .. }
                        | SpeedDrag::Ramp { clip: c, key, .. }
                        | SpeedDrag::Pause { clip: c, key, .. }
                        | SpeedDrag::Ease { clip: c, key, .. })
                        if *c == clip.id && *key == i);
                let colour = if held {
                    Color32::WHITE
                } else {
                    Color32::from_rgb(0xc8, 0xc8, 0xc8)
                };
                // 정지 구간은 세로 금(❘❘❘), 거꾸로 재생은 왼쪽 화살표(‹‹‹)로 채운다.
                if k.paused > at {
                    let reverse = remap.keys[i].reverse > 0;
                    let mut x = at + 3.0;
                    while x < k.paused - 1.0 {
                        let mark = if reverse {
                            vec![
                                pos2(x + 3.0, keys_y - 3.0),
                                pos2(x, keys_y),
                                pos2(x + 3.0, keys_y + 3.0),
                            ]
                        } else {
                            vec![pos2(x, keys_y - 3.0), pos2(x, keys_y + 3.0)]
                        };
                        p.add(Shape::line(mark, Stroke::new(1.0, colour)));
                        x += 5.0;
                    }
                }
                if end > k.paused {
                    let strip = Rect::from_min_max(pos2(k.paused, keys_y - 1.5), pos2(end, keys_y + 1.5));
                    p.rect_filled(strip, 0.0, colour.gamma_multiply(0.6));
                }
                // 곡선을 잡는 점: 곡선이면 채운다.
                if let Some(x) = k.ease_x() {
                    let fill = if remap.keys[i].ease > 0 { colour } else { Color32::BLACK };
                    p.circle(pos2(x, keys_y), 3.0, fill, Stroke::new(1.0, colour));
                }
                triangle(&p, at, at - HALF_W, keys_y, colour);
                triangle(&p, end, end + HALF_W, keys_y, colour);
            }
        }
    }
}

/// 트랙 `track`의 `frame`에 있는 클립의 속도 선 위 점.
pub(super) fn point(layout: &Layout, sequence: &Sequence, track: katarina_core::TrackId, frame: i64) -> Option<Pos2> {
    let row = layout.row(track)?;
    let clip = sequence.track(track)?.clip_at(SeqFrame(frame))?;
    let (_, band) = bands(body_of(layout, row.rect, clip))?;
    let t = (frame - clip.start.0) as f64 + 0.5;
    let speed = clip.remap.as_ref()?.speed_at(clip.source_in, t, sequence.frame_rate());
    Some(pos2(layout.x_of(frame as f64 + 0.5), y_of(band, speed)))
}

/// 트랙 `track`의 `frame`에 있는 클립의 `key`번째 키프레임에서 잡을 점(`right`이면 오른쪽).
pub(super) fn key_point(
    layout: &Layout,
    sequence: &Sequence,
    track: katarina_core::TrackId,
    frame: i64,
    key: usize,
    right: bool,
) -> Option<Pos2> {
    let row = layout.row(track)?;
    let clip = sequence.track(track)?.clip_at(SeqFrame(frame))?;
    let (keys_y, _) = bands(body_of(layout, row.rect, clip))?;
    let k = keys(layout, clip, sequence.frame_rate())
        .into_iter()
        .find(|k| k.key == key)?;
    Some(if right {
        pos2(k.end + HALF_W / 2.0, keys_y)
    } else {
        pos2(k.at - HALF_W / 2.0, keys_y)
    })
}

/// 트랙 `track`의 `frame`에 있는 클립의 `key`번째 키프레임에서 속도 전환의 곡선을 잡는 점.
pub(super) fn ease_point(
    layout: &Layout,
    sequence: &Sequence,
    track: katarina_core::TrackId,
    frame: i64,
    key: usize,
) -> Option<Pos2> {
    let row = layout.row(track)?;
    let clip = sequence.track(track)?.clip_at(SeqFrame(frame))?;
    let (keys_y, _) = bands(body_of(layout, row.rect, clip))?;
    let k = keys(layout, clip, sequence.frame_rate())
        .into_iter()
        .find(|k| k.key == key)?;
    Some(pos2(k.ease_x()?, keys_y))
}

/// 포인터 아래의 것.
#[derive(Clone, Copy)]
enum Part {
    Line,
    /// 키프레임의 왼쪽이나 벌어진 사이(옮기기): 번호와 키프레임의 x.
    Key(usize, f32),
    /// 키프레임의 오른쪽(속도 전환): 번호, 키프레임의 x, 속도 전환이 끝나는 x.
    Ramp(usize, f32, f32),
    /// 속도 전환의 곡선을 잡는 점: 번호.
    Ease(usize),
}

struct Under<'a> {
    clip: &'a Clip,
    part: Part,
}

fn under<'a>(layout: &Layout, sequence: &'a Sequence, p: Pos2) -> Option<Under<'a>> {
    let rate = sequence.frame_rate();
    let row = layout.row_at(p).filter(|r| r.kind == TrackKind::Video)?;
    let track = sequence.track(row.track).filter(|t| !t.locked)?;
    let clip = track.clip_at(layout.frame_at(p.x))?;
    let remap = clip.remap.as_ref()?;
    let (keys_y, band) = bands(body_of(layout, row.rect, clip))?;
    let found = |part| Some(Under { clip, part });
    if (p.y - keys_y).abs() <= HALF_W + 1.0 {
        for k in keys(layout, clip, rate) {
            let (i, at, end) = (k.key, k.at, k.end);
            if k.ease_x().is_some_and(|x| (p.x - x).abs() <= 4.0) {
                return found(Part::Ease(i));
            }
            if (end..=end + HALF_W + 2.0).contains(&p.x) {
                return found(Part::Ramp(i, at, end));
            }
            if (at - HALF_W - 2.0..end).contains(&p.x) {
                return found(Part::Key(i, at));
            }
        }
    }
    // 클립의 양 끝은 트리밍이 받는다.
    let ends = layout.x_of(clip.start.0 as f64) + super::EDGE_PX..=layout.x_of(clip.end().0 as f64) - super::EDGE_PX;
    let t = layout.frame_f(p.x) - clip.start.0 as f64;
    let y = y_of(band, remap.speed_at(clip.source_in, t, rate));
    (ends.contains(&p.x) && (p.y - y).abs() <= GRAB)
        .then(|| found(Part::Line))
        .flatten()
}

fn edit(command: EditCommand, sent: &mut bool, events: &mut Vec<TimelineEvent>) {
    events.push(TimelineEvent::EditDrag(Box::new(command), !*sent));
    *sent = true;
}

/// 속도 선의 누르기·끌기. 이 조작이 받았으면 참(타임라인의 다른 조작은 하지 않는다). 선을 그냥 누르면 클립을
/// 고르도록 넘긴다.
pub(super) fn handle(
    view: &mut TimelineView,
    ui: &Ui,
    response: &Response,
    layout: &Layout,
    sequence: &Sequence,
    events: &mut Vec<TimelineEvent>,
) -> bool {
    let rate = sequence.frame_rate();
    let (command, alt) = ui.input(|i| (i.modifiers.command, i.modifiers.alt));
    let pointer = ui.input(|i| i.pointer.latest_pos());
    // 포인터 모양.
    if view.speed_drag.is_none()
        && let Some(p) = response.hover_pos()
        && let Some(u) = under(layout, sequence, p)
    {
        ui.ctx().set_cursor_icon(match u.part {
            _ if command => CursorIcon::Crosshair,
            Part::Line => CursorIcon::ResizeVertical,
            Part::Key(..) | Part::Ramp(..) | Part::Ease(..) => CursorIcon::ResizeHorizontal,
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
            // ⌘: 선을 누르면 그 프레임에 키프레임을 넣는다. 키프레임은 끌면 거꾸로 재생(⌥도 누르면 정지 구간)을
            // 두고, 끌지 않고 놓으면 뺀다.
            view.speed_drag = match u.part {
                Part::Line => {
                    let at = layout.frame_at(p.x);
                    let toggle = EditCommand::ToggleRemapKey { clip: clip.id, at };
                    events.push(TimelineEvent::Edit(Box::new(toggle)));
                    None
                }
                Part::Key(key, ..) | Part::Ramp(key, ..) | Part::Ease(key) => Some(SpeedDrag::Pause {
                    clip: clip.id,
                    key,
                    hold: alt,
                    press_x: p.x,
                    sent: false,
                }),
            };
            return true;
        }
        view.speed_drag = Some(match u.part {
            Part::Line => SpeedDrag::Armed { clip: clip.id, from: p },
            Part::Ease(key) => SpeedDrag::Ease {
                clip: clip.id,
                key,
                press_x: p.x,
                from: clip.remap.as_ref().and_then(|r| r.keys.get(key)).map_or(0, |k| k.ease),
                sent: false,
            },
            Part::Ramp(key, _, end) if !alt => SpeedDrag::Ramp {
                clip: clip.id,
                key,
                grab: p.x - end,
                sent: false,
            },
            Part::Key(key, at) | Part::Ramp(key, at, _) => SpeedDrag::Key {
                clip: clip.id,
                key,
                grab: p.x - at,
                sent: false,
            },
        });
        // 키프레임을 누르면 다른 조작은 하지 않는다. 선은 그냥 누르기면 클립을 고른다.
        return !matches!(u.part, Part::Line);
    }
    let Some(drag) = view.speed_drag.clone() else {
        return false;
    };
    let escaped = ui.input(|i| i.key_pressed(eframe::egui::Key::Escape));
    if !ui.input(|i| i.pointer.primary_down()) || escaped {
        // ⌘로 키프레임을 누르고 끌지 않았으면 그 키프레임을 뺀다.
        if let SpeedDrag::Pause {
            clip, key, sent: false, ..
        } = drag
            && !escaped
            && let Some(c) = sequence.clip(clip).map(|(_, c)| c)
            && let Some(k) = c.remap.as_ref().and_then(|r| r.keys.get(key))
        {
            let at = c.key_frame(k.at, rate);
            events.push(TimelineEvent::Edit(Box::new(EditCommand::ToggleRemapKey { clip, at })));
        }
        view.speed_drag = None;
        return !matches!(drag, SpeedDrag::Armed { .. });
    }
    let Some(p) = pointer else { return true };
    let clip_of = |id| sequence.clip(id).map(|(_, c)| c);
    match drag {
        SpeedDrag::Armed { clip, from } => {
            if !response.drag_started() {
                return false;
            }
            let Some((c, remap)) = clip_of(clip).and_then(|c| Some((c, c.remap.as_ref()?))) else {
                return false;
            };
            let segment = remap.segment_at(c.key_time(layout.frame_at(from.x), rate));
            view.speed_drag = Some(SpeedDrag::Line {
                clip,
                segment,
                from_speed: f64::from(remap.segment_speed(segment)),
                press_y: from.y,
                sent: false,
            });
            true
        }
        SpeedDrag::Line {
            clip,
            segment,
            from_speed,
            press_y,
            mut sent,
        } => {
            let speed = (from_speed * PER_POINT.powf(f64::from(press_y - p.y))).clamp(DRAGGED.0, DRAGGED.1);
            let speed = ((speed / 100.0).round() * 100.0) as u32;
            let now = clip_of(clip)
                .and_then(|c| c.remap.as_ref())
                .map(|r| r.segment_speed(segment));
            if now.is_some_and(|now| now != speed) {
                edit(EditCommand::SetRemapSpeed { clip, segment, speed }, &mut sent, events);
            }
            super::volume::tooltip_text(ui, p, &format!("{:>4}%", speed / 100));
            view.speed_drag = Some(SpeedDrag::Line {
                clip,
                segment,
                from_speed,
                press_y,
                sent,
            });
            true
        }
        SpeedDrag::Key {
            clip,
            key,
            grab,
            mut sent,
        } => {
            let Some((c, at)) = clip_of(clip).and_then(|c| Some((c, c.remap.as_ref()?.keys.get(key)?.at))) else {
                return true;
            };
            let to = SeqFrame(layout.edge_at(p.x - grab).0.clamp(c.start.0, c.end().0 - 1));
            if to != c.key_frame(at, rate) {
                edit(EditCommand::MoveRemapKey { clip, key, to }, &mut sent, events);
            }
            view.speed_drag = Some(SpeedDrag::Key { clip, key, grab, sent });
            true
        }
        SpeedDrag::Ramp {
            clip,
            key,
            grab,
            mut sent,
        } => {
            let Some((c, k)) = clip_of(clip).and_then(|c| Some((c, *c.remap.as_ref()?.keys.get(key)?))) else {
                return true;
            };
            let at = c.key_frame(k.at, rate);
            // 전환은 정지 구간이나 거꾸로 재생이 끝난 데서 시작한다.
            let spans = c.remap.as_ref().map(|r| r.key_spans(c.source_in, rate));
            let paused = spans
                .and_then(|s| s.get(key).copied())
                .map_or(0, |(shown, paused, _)| (paused - shown).round() as i64);
            let ramp = (layout.edge_at(p.x - grab).0 - at.0 - paused).clamp(0, MAX_RAMP);
            if ramp != k.ramp {
                edit(EditCommand::SetRemapRamp { clip, at, ramp }, &mut sent, events);
            }
            super::volume::tooltip_text(ui, p, &tf!("{ramp} 프레임", ramp));
            view.speed_drag = Some(SpeedDrag::Ramp { clip, key, grab, sent });
            true
        }
        SpeedDrag::Pause {
            clip,
            key,
            hold,
            press_x,
            mut sent,
        } => {
            let Some((remap, k)) = clip_of(clip)
                .and_then(|c| c.remap.as_ref())
                .and_then(|r| Some((r, *r.keys.get(key)?)))
            else {
                return true;
            };
            // 거꾸로 재생은 앞 키프레임과 원본의 처음을 넘지 않는다.
            let most = if hold {
                MAX_PAUSE
            } else {
                remap.reverse_limit(key, rate)
            };
            let frames = (layout.frame_f(p.x) - layout.frame_f(press_x)).round() as i64;
            let frames = frames.clamp(0, most);
            let (now, change) = if hold {
                (k.hold, RemapKeyChange::Hold(frames))
            } else {
                (k.reverse, RemapKeyChange::Reverse(frames))
            };
            // 조금 움직인 것은 누르기로 본다(놓으면 키프레임을 뺀다).
            if frames != now && (sent || (p.x - press_x).abs() >= 3.0) {
                edit(EditCommand::SetRemapKey { clip, key, change }, &mut sent, events);
            }
            if sent {
                let text = if hold {
                    tf!("정지 {frames} 프레임", frames)
                } else {
                    tf!("거꾸로 {frames} 프레임", frames)
                };
                super::volume::tooltip_text(ui, p, &text);
            }
            view.speed_drag = Some(SpeedDrag::Pause {
                clip,
                key,
                hold,
                press_x,
                sent,
            });
            true
        }
        SpeedDrag::Ease {
            clip,
            key,
            press_x,
            from,
            mut sent,
        } => {
            let Some(k) = clip_of(clip).and_then(|c| c.remap.as_ref()?.keys.get(key).copied()) else {
                return true;
            };
            let ease = (f32::from(from) + p.x - press_x).round().clamp(0.0, 100.0) as u8;
            if ease != k.ease {
                let change = RemapKeyChange::Ease(ease);
                edit(EditCommand::SetRemapKey { clip, key, change }, &mut sent, events);
            }
            super::volume::tooltip_text(ui, p, &tf!("곡선 {ease}%", ease));
            view.speed_drag = Some(SpeedDrag::Ease {
                clip,
                key,
                press_x,
                from,
                sent,
            });
            true
        }
    }
}
