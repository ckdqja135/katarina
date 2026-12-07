//! 프로그램 모니터의 모션 상자(FilmCraft `crates/ui-egui/src/panels/transform_handles.rs`, 프리미어와
//! 같다).
//!
//! 효과 컨트롤에서 모션을 고르거나 프로그램 모니터에서 클립의 화면을 두 번 누르면 그 클립의 화면 둘레에
//! 상자와 손잡이 여덟 개를 그린다. 상자 안을 끌면 위치가, 손잡이를 끌면 가운데를 기준으로 비율이, 상자
//! 바로 바깥을 끌면 회전이 바뀐다. 한 번 끈 것은 작업 내역 한 단계다. 상자 옆(손잡이·회전 자리가 아닌
//! 곳)을 누르면 상자를 놓는다. 화면 밖으로 나간 손잡이는 모니터 가장자리에 붙여 잡을 수 있게 둔다.

use eframe::egui::{self, Color32, CursorIcon, Id, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, Vec2, pos2, vec2};
use katarina_core::Effects;

use crate::theme;

/// 손잡이를 잡는 거리(점): 그린 사각형보다 넉넉하다.
const GRAB: f32 = 8.0;
/// 모서리·가장자리 손잡이의 크기.
const CORNER: f32 = 5.0;
const EDGE: f32 = 4.0;
/// 상자 바깥으로 이만큼 안에서 끌면 돌린다.
const ROTATE_REACH: f32 = 24.0;
/// 손잡이를 붙여 두는 모니터 가장자리 안쪽 여백.
const REACH_INSET: f32 = 6.0;

/// 상자를 그릴 클립: 고정 효과, 원본의 보이는 크기, 시퀀스 크기.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MotionTarget {
    pub effects: Effects,
    pub source: (u32, u32),
    pub sequence: (u32, u32),
}

/// 누른 자리가 잡은 것.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Grab {
    Move,
    /// 손잡이 `n`(0–3 모서리 TL·TR·BR·BL, 4–7 위·오른쪽·아래·왼쪽 가장자리 가운데).
    Handle(usize),
    Rotate,
}

/// 끄는 중인 상자.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MotionDrag {
    grab: Grab,
    /// 누른 자리와 그때의 상자·효과. 끄는 동안 언제나 여기서부터의 이동으로 값을 정한다.
    start: Pos2,
    from: Effects,
    quad: [Pos2; 4],
    /// 돌리기: 지난번 포인터의 각도와 지금까지 돈 각도(도, 한 바퀴를 넘을 수 있다).
    angle: f64,
    turned: f64,
}

/// 상자가 낸 일.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MotionEvent {
    /// 효과를 바꾼다. `started`면 새로 끌기 시작한 것이다(새 작업 내역 단계).
    Changed { effects: Effects, started: bool },
    /// 상자 옆을 눌러 상자를 놓는다.
    LetGo,
}

/// 클립 화면의 네 모서리(TL, TR, BR, BL)의 화면 좌표. `picture`는 시퀀스 화면이 그려진 사각형이다.
pub fn quad(target: &MotionTarget, picture: Rect) -> [Pos2; 4] {
    let (w, h) = (f64::from(target.sequence.0.max(1)), f64::from(target.sequence.1.max(1)));
    let (iw, ih) = (f64::from(target.source.0.max(1)), f64::from(target.source.1.max(1)));
    let e = target.effects;
    // 원본 픽셀 하나가 시퀀스에서 차지하는 크기(화면에 맞춘 크기 × 비율). 렌더와 같다.
    let k = (w / iw).min(h / ih) * f64::from(e.scale) / 1000.0;
    let (cx, cy) = e.center(target.sequence.0, target.sequence.1);
    let (sin, cos) = (f64::from(e.rotation) / 10.0).to_radians().sin_cos();
    let to_screen = |x: f64, y: f64| {
        let (dx, dy) = (x * k, y * k);
        let (sx, sy) = (cx + dx * cos - dy * sin, cy + dx * sin + dy * cos);
        pos2(
            picture.min.x + (sx / w) as f32 * picture.width(),
            picture.min.y + (sy / h) as f32 * picture.height(),
        )
    };
    let (hx, hy) = (iw / 2.0, ih / 2.0);
    [
        to_screen(-hx, -hy),
        to_screen(hx, -hy),
        to_screen(hx, hy),
        to_screen(-hx, hy),
    ]
}

/// 시퀀스 픽셀 `at`이 클립 화면 안에 있는지.
pub fn covers(target: &MotionTarget, at: Pos2) -> bool {
    let (w, h) = target.sequence;
    inside(
        &quad(target, Rect::from_min_size(Pos2::ZERO, vec2(w as f32, h as f32))),
        at,
    )
}

/// 손잡이 여덟 개의 자리: 모서리 넷, 위·오른쪽·아래·왼쪽 가장자리 가운데.
pub fn handle_points(quad: &[Pos2; 4]) -> [Pos2; 8] {
    let [tl, tr, br, bl] = *quad;
    let mid = |a: Pos2, b: Pos2| a + (b - a) * 0.5;
    [tl, tr, br, bl, mid(tl, tr), mid(tr, br), mid(br, bl), mid(bl, tl)]
}

fn centre(quad: &[Pos2; 4]) -> Pos2 {
    quad[0] + (quad[2] - quad[0]) * 0.5
}

fn inside(quad: &[Pos2; 4], p: Pos2) -> bool {
    let sides = (0..4).map(|i| {
        let (a, b) = (quad[i], quad[(i + 1) % 4]);
        (b - a).x * (p - a).y - (b - a).y * (p - a).x
    });
    let (mut pos, mut neg) = (false, false);
    for s in sides {
        pos |= s > 0.0;
        neg |= s < 0.0;
    }
    pos != neg
}

/// 점 `p`에서 선분 `a`–`b`까지의 거리.
fn seg_dist(p: Pos2, a: Pos2, b: Pos2) -> f32 {
    let ab = b - a;
    let l2 = ab.length_sq();
    let t = if l2 > 0.0 {
        ((p - a).dot(ab) / l2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (p - (a + ab * t)).length()
}

/// 손잡이를 모니터의 보이는 곳 `view` 안으로 붙인다(화면은 그대로, 사각형만 가장자리에 선다).
fn within(points: [Pos2; 8], view: Rect) -> [Pos2; 8] {
    if !(view.is_finite() && view.is_positive()) {
        return points;
    }
    points.map(|p| pos2(p.x.clamp(view.min.x, view.max.x), p.y.clamp(view.min.y, view.max.y)))
}

/// `p`를 누르면 잡는 것: 손잡이, 상자 안(옮기기), 상자 바로 바깥(돌리기).
pub fn grab_at(quad: &[Pos2; 4], handles: &[Pos2; 8], p: Pos2) -> Option<Grab> {
    if let Some(n) = handles.iter().position(|h| (*h - p).length() <= GRAB) {
        return Some(Grab::Handle(n));
    }
    if inside(quad, p) {
        return Some(Grab::Move);
    }
    let near = (0..4).any(|i| seg_dist(p, quad[i], quad[(i + 1) % 4]) <= ROTATE_REACH);
    near.then_some(Grab::Rotate)
}

fn angle_deg(v: Vec2) -> f64 {
    f64::from(v.y.atan2(v.x).to_degrees())
}

impl MotionDrag {
    pub fn new(grab: Grab, start: Pos2, from: Effects, quad: [Pos2; 4]) -> Self {
        Self {
            grab,
            start,
            from,
            quad,
            angle: angle_deg(start - centre(&quad)),
            turned: 0.0,
        }
    }

    /// 포인터가 `cur`에 있을 때의 효과. `picture`와 `sequence`로 화면의 이동을 시퀀스 픽셀로 바꾼다.
    pub fn effects_at(&mut self, cur: Pos2, picture: Rect, sequence: (u32, u32)) -> Effects {
        let from = self.from;
        let middle = centre(&self.quad);
        match self.grab {
            Grab::Move => {
                let moved = cur - self.start;
                let (cx, cy) = from.center(sequence.0, sequence.1);
                let per_point = f64::from(sequence.0) / f64::from(picture.width().max(1.0));
                let x = cx + f64::from(moved.x) * per_point;
                let y = cy + f64::from(moved.y) * per_point;
                Effects {
                    position: Some(((x * 10.0).round() as i32, (y * 10.0).round() as i32)),
                    ..from
                }
            }
            Grab::Handle(n) => {
                // 가운데에서 포인터까지의 거리를 상자 방향으로 재어, 누른 때와의 비로 키운다.
                let [tl, tr, _, bl] = self.quad;
                let (from_v, to_v) = (self.start - middle, cur - middle);
                let dir = match n {
                    0..=3 => from_v.normalized(),
                    4 | 6 => (bl - tl).normalized(),
                    _ => (tr - tl).normalized(),
                };
                let a = from_v.dot(dir);
                let factor = if a.abs() < 1.0 {
                    1.0
                } else {
                    f64::from((to_v.dot(dir) / a).max(0.0))
                };
                Effects {
                    scale: (f64::from(from.scale) * factor).round() as i32,
                    ..from
                }
            }
            Grab::Rotate => {
                let off = cur - middle;
                if off.length() >= 1.0 {
                    let a = angle_deg(off);
                    self.turned += (a - self.angle + 180.0).rem_euclid(360.0) - 180.0;
                    self.angle = a;
                }
                Effects {
                    rotation: from.rotation + (self.turned * 10.0).round() as i32,
                    ..from
                }
            }
        }
    }
}

/// 손잡이 방향에 맞는 크기 조절 포인터.
fn resize_cursor(v: Vec2) -> CursorIcon {
    let deg = v.y.atan2(v.x).to_degrees().rem_euclid(180.0);
    if !(22.5..157.5).contains(&deg) {
        CursorIcon::ResizeHorizontal
    } else if deg < 67.5 {
        CursorIcon::ResizeNwSe
    } else if deg < 112.5 {
        CursorIcon::ResizeVertical
    } else {
        CursorIcon::ResizeNeSw
    }
}

fn cursor_for(grab: Grab, quad: &[Pos2; 4]) -> CursorIcon {
    match grab {
        Grab::Move => CursorIcon::Move,
        Grab::Handle(n) => resize_cursor(handle_points(quad)[n] - centre(quad)),
        Grab::Rotate => CursorIcon::Alias,
    }
}

/// 상자를 그리고 누르기·끌기를 받는다. `area`는 모니터에서 화면이 놓이는 칸(손잡이를 붙이는 곳)이다.
pub fn show(
    ui: &mut Ui,
    picture: Rect,
    area: Rect,
    target: &MotionTarget,
    drag: &mut Option<MotionDrag>,
    events: &mut Vec<MotionEvent>,
) {
    let quad = quad(target, picture);
    if quad.iter().any(|p| !p.x.is_finite() || !p.y.is_finite()) {
        return;
    }
    let handles = within(handle_points(&quad), area.shrink(REACH_INSET));
    let painter = ui.painter().with_clip_rect(area);
    let accent = theme::ACCENT;
    painter.add(egui::Shape::closed_line(quad.to_vec(), Stroke::new(1.0, accent)));
    for (n, h) in handles.iter().enumerate() {
        let side = if n < 4 { CORNER } else { EDGE };
        let r = Rect::from_center_size(*h, vec2(side, side));
        painter.rect_filled(r, 0.0, Color32::WHITE);
        painter.rect_stroke(r, 0.0, Stroke::new(1.0, accent), StrokeKind::Middle);
    }

    let bounds = Rect::from_points(&quad).union(Rect::from_points(&handles));
    let response = ui.interact(
        bounds.expand(ROTATE_REACH * 2.0).intersect(area),
        Id::unique("program-motion-box"),
        Sense::click_and_drag(),
    );
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Group, true, "모션 상자"));
    let left = egui::PointerButton::Primary;
    if response.drag_started_by(left) {
        let p = ui
            .input(|i| i.pointer.press_origin())
            .or(response.interact_pointer_pos())
            .unwrap_or(centre(&quad));
        *drag = grab_at(&quad, &handles, p).map(|grab| MotionDrag::new(grab, p, target.effects, quad));
    }
    if let Some(d) = drag.as_mut()
        && response.dragged_by(left)
    {
        let cur = response.interact_pointer_pos().unwrap_or(d.start);
        if response.drag_started_by(left) || response.drag_delta() != Vec2::ZERO {
            events.push(MotionEvent::Changed {
                effects: d.effects_at(cur, picture, target.sequence),
                started: response.drag_started_by(left),
            });
        }
        ui.ctx().set_cursor_icon(cursor_for(d.grab, &d.quad));
    } else if let Some(p) = response.hover_pos()
        && let Some(grab) = grab_at(&quad, &handles, p)
    {
        ui.ctx().set_cursor_icon(cursor_for(grab, &quad));
    }
    if response.drag_stopped() {
        *drag = None;
    }
    let double = ui.input(|i| i.pointer.button_double_clicked(left));
    if response.clicked()
        && !double
        && response
            .interact_pointer_pos()
            .is_some_and(|p| grab_at(&quad, &handles, p).is_none())
    {
        events.push(MotionEvent::LetGo);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(effects: Effects) -> MotionTarget {
        MotionTarget {
            effects,
            source: (1280, 720),
            sequence: (1920, 1080),
        }
    }

    /// 1920×1080 시퀀스를 반 크기(960×540)로 보이는 화면.
    fn picture() -> Rect {
        Rect::from_min_size(pos2(100.0, 50.0), vec2(960.0, 540.0))
    }

    fn near(a: Pos2, b: Pos2) -> bool {
        (a - b).length() < 0.6
    }

    #[test]
    fn the_box_follows_position_scale_and_rotation() {
        // 기본: 화면에 맞춘 그대로라 화면 사각형과 같다.
        let q = quad(&target(Effects::default()), picture());
        assert!(
            near(q[0], pos2(100.0, 50.0)) && near(q[2], pos2(1060.0, 590.0)),
            "{q:?}"
        );
        // 반 크기로 (1440, 270)에: 화면에서 가운데 (820, 185), 크기 480×270.
        let half = Effects {
            scale: 500,
            position: Some((14400, 2700)),
            ..Effects::default()
        };
        let q = quad(&target(half), picture());
        assert!(
            near(q[0], pos2(580.0, 50.0)) && near(q[2], pos2(1060.0, 320.0)),
            "{q:?}"
        );
        // 90도 돌리면 세로로 선다(오른쪽 위 모서리가 오른쪽 아래로).
        let turned = Effects { rotation: 900, ..half };
        let q = quad(&target(turned), picture());
        assert!(
            near(q[0], pos2(955.0, -55.0)) && near(q[1], pos2(955.0, 425.0)),
            "{q:?}"
        );
    }

    #[test]
    fn presses_grab_handles_the_inside_and_just_outside() {
        let q = quad(&target(Effects::default()), picture());
        let h = handle_points(&q);
        assert_eq!(grab_at(&q, &h, pos2(103.0, 52.0)), Some(Grab::Handle(0)));
        assert_eq!(grab_at(&q, &h, pos2(1060.0, 320.0)), Some(Grab::Handle(5)));
        assert_eq!(grab_at(&q, &h, pos2(500.0, 300.0)), Some(Grab::Move));
        assert_eq!(grab_at(&q, &h, pos2(500.0, 30.0)), Some(Grab::Rotate));
        assert_eq!(grab_at(&q, &h, pos2(500.0, 10.0)), None);
    }

    #[test]
    fn dragging_moves_scales_and_turns_the_picture() {
        let from = Effects::default();
        let q = quad(&target(from), picture());
        // 옮기기: 화면에서 (100, -50)점은 시퀀스에서 (200, -100)픽셀이다.
        let mut d = MotionDrag::new(Grab::Move, pos2(500.0, 300.0), from, q);
        let moved = d.effects_at(pos2(600.0, 250.0), picture(), (1920, 1080));
        assert_eq!(moved.position, Some((11600, 4400)));
        // 오른쪽 아래 모서리를 가운데 쪽으로 반만큼 끌면 반 크기가 된다.
        let corner = q[2];
        let mid = centre(&q);
        let mut d = MotionDrag::new(Grab::Handle(2), corner, from, q);
        let halved = d.effects_at(mid + (corner - mid) * 0.5, picture(), (1920, 1080));
        assert_eq!(halved.scale, 500);
        // 오른쪽 가장자리를 바깥으로 끌면 커진다(균일 비율).
        let mut d = MotionDrag::new(Grab::Handle(5), handle_points(&q)[5], from, q);
        let wider = d.effects_at(handle_points(&q)[5] + vec2(240.0, 0.0), picture(), (1920, 1080));
        assert_eq!(wider.scale, 1500);
        // 돌리기: 가운데 오른쪽 바깥에서 아래로 돌면 시계 방향(+)이다. 한 바퀴를 넘어도 이어진다.
        let start = mid + vec2(600.0, 0.0);
        let mut d = MotionDrag::new(Grab::Rotate, start, from, q);
        let quarter = d.effects_at(mid + vec2(0.0, 600.0), picture(), (1920, 1080));
        assert_eq!(quarter.rotation, 900);
        for p in [vec2(-600.0, 0.0), vec2(0.0, -600.0), vec2(600.0, 0.0), vec2(0.0, 600.0)] {
            d.effects_at(mid + p, picture(), (1920, 1080));
        }
        let turned = d.effects_at(mid + vec2(0.0, 600.0), picture(), (1920, 1080));
        assert_eq!(turned.rotation, 4500);
    }
}
