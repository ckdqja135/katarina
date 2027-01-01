//! 프로그램 모니터의 모션 상자(FilmCraft `crates/ui-egui/src/panels/transform_handles.rs`, 프리미어와
//! 같다).
//!
//! 영상 클립을 고르면(효과 컨트롤의 모션이나 프로그램 모니터에서 두 번 누르기로도) 그 클립의 화면 둘레에
//! 상자와 손잡이 여덟 개, 기준점(⊕)을 그린다. 상자 안을 끌면 위치가, 손잡이를 끌면 기준점을 중심으로 비율이,
//! 상자 바로 바깥을 끌면 회전이 바뀐다. 균일 비율을 끄면 위·아래 손잡이는 비율(세로)만, 왼쪽·오른쪽 손잡이는
//! 비율 너비만, 모서리는 둘 다 바꾼다. 기준점을 끌면 기준점과 위치가 함께 옮겨져 그림은 그대로 있다. 한 번 끈
//! 것은 작업 내역 한 단계다. 상자 옆(손잡이·회전 자리가 아닌 곳)을 누르면 상자를 놓는다. 화면 밖으로 나간
//! 손잡이는 모니터 가장자리에 붙여 잡을 수 있게 둔다. 화면 밖으로 잘리는 부분은 흐리게 보이고, 손잡이를 끄는
//! 동안에는 포인터 옆에 비율과 크기를 쓴다. 재생 중에는 감춘다.

use eframe::egui::{self, Color32, CursorIcon, Id, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, Vec2, pos2, vec2};
use katarina_core::Effects;
use katarina_i18n::t;

use crate::theme;

/// 손잡이를 잡는 거리(점): 그린 사각형보다 넉넉하다.
const GRAB: f32 = 8.0;
/// 모서리·가장자리 손잡이의 크기.
const CORNER: f32 = 5.0;
const EDGE: f32 = 4.0;
/// 상자 바깥으로 이만큼 안에서 끌면 돌린다.
const ROTATE_REACH: f32 = 24.0;
/// 기준점 표시(원의 반지름과 팔 길이)와 잡는 거리. 손잡이보다 먼저 잡는다.
const ANCHOR: f32 = 7.0;
const ANCHOR_GRAB: f32 = 11.0;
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
    /// 기준점(⊕).
    Anchor,
    /// 손잡이 `n`(0–3 모서리 TL·TR·BR·BL, 4–7 위·오른쪽·아래·왼쪽 가장자리 가운데).
    Handle(usize),
    Rotate,
}

/// 끄는 중인 상자.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MotionDrag {
    grab: Grab,
    /// 누른 자리와 그때의 상자·기준점·클립. 끄는 동안 언제나 여기서부터의 이동으로 값을 정한다.
    start: Pos2,
    from: Effects,
    quad: [Pos2; 4],
    anchor_at: Pos2,
    target: MotionTarget,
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

/// 원본 픽셀 `p`가 놓이는 시퀀스 픽셀: 렌더와 같은 식으로 기준점을 위치에 놓고 그 둘레로 (가로, 세로) 비율만큼
/// 키우고 돌린다(화면에 맞춘 크기 × 비율).
pub fn to_sequence(target: &MotionTarget, p: (f64, f64)) -> (f64, f64) {
    let e = target.effects;
    let fit = fit(target);
    let (sx, sy) = e.scale_xy();
    let a = e.anchor_px(target.source);
    let c = e.center(target.sequence.0, target.sequence.1);
    let (sin, cos) = (f64::from(e.rotation) / 10.0).to_radians().sin_cos();
    let (dx, dy) = ((p.0 - a.0) * fit * sx, (p.1 - a.1) * fit * sy);
    (c.0 + dx * cos - dy * sin, c.1 + dx * sin + dy * cos)
}

/// [`to_sequence`]를 거꾸로: 시퀀스 픽셀 `q`에 보이는 원본 픽셀. 비율이 0이면 `None`.
pub fn from_sequence(target: &MotionTarget, q: (f64, f64)) -> Option<(f64, f64)> {
    let e = target.effects;
    let fit = fit(target);
    let (sx, sy) = e.scale_xy();
    let (kx, ky) = (fit * sx, fit * sy);
    if kx.abs() < 1e-9 || ky.abs() < 1e-9 {
        return None;
    }
    let a = e.anchor_px(target.source);
    let c = e.center(target.sequence.0, target.sequence.1);
    let (sin, cos) = (f64::from(e.rotation) / 10.0).to_radians().sin_cos();
    let (dx, dy) = (q.0 - c.0, q.1 - c.1);
    Some((a.0 + (dx * cos + dy * sin) / kx, a.1 + (-dx * sin + dy * cos) / ky))
}

/// 원본 픽셀 하나가 시퀀스에서 차지하는 크기(비율 100%일 때, 화면에 맞춘 크기나 원본 크기).
fn fit(target: &MotionTarget) -> f64 {
    target.effects.base_fit(target.source, target.sequence, target.sequence)
}

/// 원본 픽셀 `p`의 화면 좌표. `picture`는 시퀀스 화면이 그려진 사각형이다.
pub fn to_screen(target: &MotionTarget, picture: Rect, p: (f64, f64)) -> Pos2 {
    let (w, h) = (f64::from(target.sequence.0.max(1)), f64::from(target.sequence.1.max(1)));
    let (x, y) = to_sequence(target, p);
    pos2(
        picture.min.x + (x / w) as f32 * picture.width(),
        picture.min.y + (y / h) as f32 * picture.height(),
    )
}

/// 화면 좌표 `p`에 보이는 원본 픽셀.
pub fn from_screen(target: &MotionTarget, picture: Rect, p: Pos2) -> Option<(f64, f64)> {
    let (w, h) = (f64::from(target.sequence.0.max(1)), f64::from(target.sequence.1.max(1)));
    let q = (
        f64::from((p.x - picture.min.x) / picture.width().max(1e-3)) * w,
        f64::from((p.y - picture.min.y) / picture.height().max(1e-3)) * h,
    );
    from_sequence(target, q)
}

/// 클립 화면의 네 모서리(TL, TR, BR, BL)의 화면 좌표. `picture`는 시퀀스 화면이 그려진 사각형이다.
pub fn quad(target: &MotionTarget, picture: Rect) -> [Pos2; 4] {
    let (iw, ih) = (f64::from(target.source.0.max(1)), f64::from(target.source.1.max(1)));
    [(0.0, 0.0), (iw, 0.0), (iw, ih), (0.0, ih)].map(|p| to_screen(target, picture, p))
}

/// 시퀀스 픽셀 `at`이 클립 화면 안에 있는지.
pub fn covers(target: &MotionTarget, at: Pos2) -> bool {
    let (w, h) = target.sequence;
    inside(
        &quad(target, Rect::from_min_size(Pos2::ZERO, vec2(w as f32, h as f32))),
        at,
    )
}

/// 클립 화면이 시퀀스 화면 밖으로 나가 잘리는지.
pub fn overflows(target: &MotionTarget) -> bool {
    let (w, h) = (target.sequence.0 as f32, target.sequence.1 as f32);
    let frame = Rect::from_min_size(Pos2::ZERO, vec2(w, h));
    quad(target, frame).iter().any(|p| !frame.expand(0.5).contains(*p))
}

/// 잘리는 부분까지 클립 화면 전체를 흐리게 그린다. 시퀀스 화면을 그리기 전에 부르면 화면 밖만 보인다. 아직 읽은 장이
/// 없으면 자리만 칠한다.
pub fn draw_beyond(painter: &egui::Painter, picture: Rect, target: &MotionTarget, still: Option<&egui::TextureHandle>) {
    let quad = quad(target, picture);
    if !overflows(target) || quad.iter().any(|p| !p.is_finite()) {
        return;
    }
    let (texture, tint) = match still {
        Some(still) => (still.id(), Color32::from_white_alpha(100)),
        None => (egui::TextureId::default(), Color32::from_white_alpha(20)),
    };
    let mut mesh = egui::Mesh::with_texture(texture);
    let corners = [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)];
    for (pos, (u, v)) in quad.into_iter().zip(corners) {
        // 글꼴 그림의 왼쪽 위 점은 흰색이라 자리만 칠할 때 쓴다.
        let uv = if still.is_some() {
            pos2(u, v)
        } else {
            egui::epaint::WHITE_UV
        };
        mesh.vertices.push(egui::epaint::Vertex { pos, uv, color: tint });
    }
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    painter.add(mesh);
}

/// 크기를 바꾸는 동안 보이는 말: 비율과 클립 화면의 크기(시퀀스 픽셀). 예: `178% · 1920×1080`.
pub fn size_label(target: &MotionTarget) -> String {
    let fit = fit(target);
    let (sx, sy) = target.effects.scale_xy();
    let size = |source: u32, scale: f64| (f64::from(source) * fit * scale).round() as i64;
    let (w, h) = (size(target.source.0, sx), size(target.source.1, sy));
    let percent = |scale: f64| {
        let tenths = (scale * 1000.0).round() / 10.0;
        format!("{tenths}%")
    };
    let scale = if target.effects.uniform_scale {
        percent(sy)
    } else {
        format!("{} × {}", percent(sx), percent(sy))
    };
    format!("{scale} · {w}×{h}")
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

/// 기준점의 화면 자리.
pub fn anchor_point(target: &MotionTarget, picture: Rect) -> Pos2 {
    to_screen(target, picture, target.effects.anchor_px(target.source))
}

/// `p`를 누르면 잡는 것: 기준점, 손잡이, 상자 안(옮기기), 상자 바로 바깥(돌리기).
pub fn grab_at(quad: &[Pos2; 4], handles: &[Pos2; 8], anchor: Pos2, p: Pos2) -> Option<Grab> {
    if (anchor - p).length() <= ANCHOR_GRAB {
        return Some(Grab::Anchor);
    }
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
    /// `target`의 상자를 `picture`에서 `start`에 눌러 `grab`을 잡는다.
    pub fn new(grab: Grab, start: Pos2, target: &MotionTarget, picture: Rect) -> Self {
        let anchor_at = anchor_point(target, picture);
        Self {
            grab,
            start,
            from: target.effects,
            quad: quad(target, picture),
            anchor_at,
            target: *target,
            angle: angle_deg(start - anchor_at),
            turned: 0.0,
        }
    }

    /// 손잡이 `n`을 `cur`로 끌었을 때 (가로, 세로) 배율: 기준점에서 포인터까지의 거리를 상자의 변 방향으로 재어
    /// 누른 때와 견준다(FilmCraft와 같다). 균일 비율이면 둘이 같다.
    fn scale_factors(&self, n: usize, cur: Pos2) -> (f64, f64) {
        let [tl, tr, _, bl] = self.quad;
        let (ux, uy) = ((tr - tl).normalized(), (bl - tl).normalized());
        let (from, to) = (self.start - self.anchor_at, cur - self.anchor_at);
        let along = |dir: Vec2| {
            let a = from.dot(dir);
            if a.abs() < 1.0 || !a.is_finite() {
                1.0
            } else {
                f64::from((to.dot(dir) / a).max(0.0))
            }
        };
        match (n, self.from.uniform_scale) {
            (0..=3, true) => {
                let f = along(from.normalized());
                (f, f)
            }
            (0..=3, false) => (along(ux), along(uy)),
            (4 | 6, true) => (along(uy), along(uy)),
            (4 | 6, false) => (1.0, along(uy)),
            (_, true) => (along(ux), along(ux)),
            (_, false) => (along(ux), 1.0),
        }
    }

    /// 포인터가 `cur`에 있을 때의 효과. `picture`와 `sequence`로 화면의 이동을 시퀀스 픽셀로 바꾼다.
    pub fn effects_at(&mut self, cur: Pos2, picture: Rect, sequence: (u32, u32)) -> Effects {
        let from = self.from;
        let per_point = f64::from(sequence.0) / f64::from(picture.width().max(1.0));
        let moved = cur - self.start;
        let shifted = |from: &Effects| {
            let (cx, cy) = from.center(sequence.0, sequence.1);
            let x = cx + f64::from(moved.x) * per_point;
            let y = cy + f64::from(moved.y) * per_point;
            Some(((x * 10.0).round() as i32, (y * 10.0).round() as i32))
        };
        match self.grab {
            Grab::Move => Effects {
                position: shifted(&from),
                ..from
            },
            Grab::Anchor => {
                // 같은 화면 이동을 원본 픽셀(기준점)과 시퀀스 픽셀(위치)로 옮겨 그림은 그대로 둔다.
                let (cx, cy) = from.center(sequence.0, sequence.1);
                let (dx, dy) = (f64::from(moved.x) * per_point, f64::from(moved.y) * per_point);
                let delta = from_sequence(&self.target, (cx + dx, cy + dy))
                    .zip(from_sequence(&self.target, (cx, cy)))
                    .map_or((0.0, 0.0), |(b, a)| (b.0 - a.0, b.1 - a.1));
                Effects {
                    anchor: (
                        from.anchor.0 + (delta.0 * 10.0).round() as i32,
                        from.anchor.1 + (delta.1 * 10.0).round() as i32,
                    ),
                    position: shifted(&from),
                    ..from
                }
            }
            Grab::Handle(n) => {
                let (fx, fy) = self.scale_factors(n, cur);
                let scaled = |v: i32, f: f64| (f64::from(v) * f).round() as i32;
                match (n, from.uniform_scale) {
                    (_, true) | (4 | 6, false) => Effects {
                        scale: scaled(from.scale, fy),
                        ..from
                    },
                    (5 | 7, false) => Effects {
                        scale_width: scaled(from.scale_width, fx),
                        ..from
                    },
                    _ => Effects {
                        scale: scaled(from.scale, fy),
                        scale_width: scaled(from.scale_width, fx),
                        ..from
                    },
                }
            }
            Grab::Rotate => {
                // 그림은 기준점을 중심으로 돈다.
                let off = cur - self.anchor_at;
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

/// 기준점 표시: 원과 십자.
fn draw_anchor(painter: &egui::Painter, c: Pos2, r: f32, arm: f32, stroke: Stroke) {
    painter.circle_stroke(c, r, stroke);
    painter.line_segment([c - vec2(arm, 0.0), c + vec2(arm, 0.0)], stroke);
    painter.line_segment([c - vec2(0.0, arm), c + vec2(0.0, arm)], stroke);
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
        Grab::Anchor => CursorIcon::Default,
        Grab::Handle(n) => resize_cursor(handle_points(quad)[n] - centre(quad)),
        Grab::Rotate => CursorIcon::Alias,
    }
}

/// 포인터 옆의 크기 표시(모니터 칸 `area` 안에 둔다).
fn draw_size(painter: &egui::Painter, area: Rect, pointer: Pos2, label: &str) {
    let galley = painter.layout_no_wrap(label.to_string(), theme::ui(12.0), Color32::WHITE);
    let size = galley.size() + vec2(16.0, 8.0);
    let room = area.shrink(4.0);
    let at = pointer + vec2(16.0, 16.0);
    let min = pos2(
        at.x.min(room.max.x - size.x).max(room.min.x),
        at.y.min(room.max.y - size.y).max(room.min.y),
    );
    let rect = Rect::from_min_size(min, size);
    painter.rect_filled(rect, 4.0, Color32::from_black_alpha(210));
    painter.galley(rect.center() - galley.size() / 2.0, galley, Color32::WHITE);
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
    let accent = theme::accent();
    painter.add(egui::Shape::closed_line(quad.to_vec(), Stroke::new(1.0, accent)));
    for (n, h) in handles.iter().enumerate() {
        let side = if n < 4 { CORNER } else { EDGE };
        let r = Rect::from_center_size(*h, vec2(side, side));
        painter.rect_filled(r, 0.0, Color32::WHITE);
        painter.rect_stroke(r, 0.0, Stroke::new(1.0, accent), StrokeKind::Middle);
    }
    let anchor = anchor_point(target, picture);
    if anchor.is_finite() {
        draw_anchor(&painter, anchor, ANCHOR, ANCHOR, Stroke::new(1.0, accent));
    }

    let bounds = Rect::from_points(&quad)
        .union(Rect::from_points(&handles))
        .union(Rect::from_center_size(anchor, vec2(2.0, 2.0) * ANCHOR_GRAB));
    let response = ui.interact(
        bounds.expand(ROTATE_REACH * 2.0).intersect(area),
        Id::unique("program-motion-box"),
        Sense::click_and_drag(),
    );
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Group, true, t!("모션 상자")));
    let left = egui::PointerButton::Primary;
    if response.drag_started_by(left) {
        let p = ui
            .input(|i| i.pointer.press_origin())
            .or(response.interact_pointer_pos())
            .unwrap_or(centre(&quad));
        *drag = grab_at(&quad, &handles, anchor, p).map(|grab| MotionDrag::new(grab, p, target, picture));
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
        if matches!(d.grab, Grab::Handle(_)) {
            draw_size(&painter, area, cur, &size_label(target));
        }
    } else if let Some(p) = response.hover_pos()
        && let Some(grab) = grab_at(&quad, &handles, anchor, p)
    {
        ui.ctx().set_cursor_icon(cursor_for(grab, &quad));
        // 기준점 위에서는 포인터 옆에 작은 ⊕.
        if grab == Grab::Anchor {
            draw_anchor(
                &painter,
                p + vec2(12.0, 12.0),
                3.0,
                5.0,
                Stroke::new(1.0, Color32::WHITE),
            );
        }
    }
    if response.drag_stopped() {
        *drag = None;
    }
    let double = ui.input(|i| i.pointer.button_double_clicked(left));
    if response.clicked()
        && !double
        && response
            .interact_pointer_pos()
            .is_some_and(|p| grab_at(&quad, &handles, anchor, p).is_none())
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

    #[test]
    fn the_size_label_gives_the_scale_and_the_picture_size_in_the_sequence() {
        // 1280×720 원본은 1920×1080 시퀀스에 꽉 차게 맞춰진다.
        let mut t = target(Effects::default());
        assert_eq!(size_label(&t), "100% · 1920×1080");
        assert!(!overflows(&t));
        t.effects.scale = 1555;
        assert_eq!(size_label(&t), "155.5% · 2986×1679");
        assert!(overflows(&t));
        // 작게 줄여도 옆으로 옮기면 잘린다.
        t.effects.scale = 500;
        assert!(!overflows(&t));
        t.effects.position = Some((0, 5400));
        assert!(overflows(&t));
        t.effects.uniform_scale = false;
        t.effects.scale_width = 1000;
        assert_eq!(size_label(&t), "100% × 50% · 1920×540");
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
        let a = anchor_point(&target(Effects::default()), picture());
        assert_eq!(grab_at(&q, &h, a, pos2(103.0, 52.0)), Some(Grab::Handle(0)));
        assert_eq!(grab_at(&q, &h, a, pos2(1060.0, 320.0)), Some(Grab::Handle(5)));
        assert_eq!(grab_at(&q, &h, a, pos2(500.0, 300.0)), Some(Grab::Move));
        assert_eq!(grab_at(&q, &h, a, pos2(500.0, 30.0)), Some(Grab::Rotate));
        assert_eq!(grab_at(&q, &h, a, pos2(500.0, 10.0)), None);
    }

    #[test]
    fn dragging_moves_scales_and_turns_the_picture() {
        let from = Effects::default();
        let q = quad(&target(from), picture());
        // 옮기기: 화면에서 (100, -50)점은 시퀀스에서 (200, -100)픽셀이다.
        let mut d = MotionDrag::new(Grab::Move, pos2(500.0, 300.0), &target(from), picture());
        let moved = d.effects_at(pos2(600.0, 250.0), picture(), (1920, 1080));
        assert_eq!(moved.position, Some((11600, 4400)));
        // 오른쪽 아래 모서리를 가운데 쪽으로 반만큼 끌면 반 크기가 된다.
        let corner = q[2];
        let mid = centre(&q);
        let mut d = MotionDrag::new(Grab::Handle(2), corner, &target(from), picture());
        let halved = d.effects_at(mid + (corner - mid) * 0.5, picture(), (1920, 1080));
        assert_eq!(halved.scale, 500);
        // 오른쪽 가장자리를 바깥으로 끌면 커진다(균일 비율).
        let mut d = MotionDrag::new(Grab::Handle(5), handle_points(&q)[5], &target(from), picture());
        let wider = d.effects_at(handle_points(&q)[5] + vec2(240.0, 0.0), picture(), (1920, 1080));
        assert_eq!(wider.scale, 1500);
        // 돌리기: 가운데 오른쪽 바깥에서 아래로 돌면 시계 방향(+)이다. 한 바퀴를 넘어도 이어진다.
        let start = mid + vec2(600.0, 0.0);
        let mut d = MotionDrag::new(Grab::Rotate, start, &target(from), picture());
        let quarter = d.effects_at(mid + vec2(0.0, 600.0), picture(), (1920, 1080));
        assert_eq!(quarter.rotation, 900);
        for p in [vec2(-600.0, 0.0), vec2(0.0, -600.0), vec2(600.0, 0.0), vec2(0.0, 600.0)] {
            d.effects_at(mid + p, picture(), (1920, 1080));
        }
        let turned = d.effects_at(mid + vec2(0.0, 600.0), picture(), (1920, 1080));
        assert_eq!(turned.rotation, 4500);
    }

    #[test]
    fn the_anchor_moves_without_moving_the_picture_and_handles_scale_about_it() {
        let from = Effects::default();
        let q = quad(&target(from), picture());
        let a = anchor_point(&target(from), picture());
        assert!(near(a, pos2(580.0, 320.0)), "{a:?}");
        // 기준점은 손잡이보다 먼저 잡는다.
        assert_eq!(
            grab_at(&q, &handle_points(&q), a, a + vec2(5.0, 5.0)),
            Some(Grab::Anchor)
        );
        // 화면에서 (100, 50)점: 시퀀스 (200, 100)픽셀, 원본(1.5배로 보인다) (133.3, 66.7)픽셀.
        let mut d = MotionDrag::new(Grab::Anchor, a, &target(from), picture());
        let moved = d.effects_at(a + vec2(100.0, 50.0), picture(), (1920, 1080));
        assert_eq!((moved.anchor, moved.position), ((1333, 667), Some((11600, 6400))));
        let after = quad(&target(moved), picture());
        assert!((0..4).all(|i| near(after[i], q[i])), "the picture stays put: {after:?}");
        assert!(near(anchor_point(&target(moved), picture()), a + vec2(100.0, 50.0)));

        // 기준점을 왼쪽 위 모서리로 두면 오른쪽 아래 모서리를 그쪽으로 반만큼 끌어 반 크기가 된다.
        let corner = Effects {
            anchor: (-6400, -3600),
            position: Some((9600, 5400)),
            ..from
        };
        let q = quad(&target(corner), picture());
        let a = anchor_point(&target(corner), picture());
        assert!(near(a, q[0]) && near(a, pos2(580.0, 320.0)));
        let mut d = MotionDrag::new(Grab::Handle(2), q[2], &target(corner), picture());
        let half = d.effects_at(a + (q[2] - a) * 0.5, picture(), (1920, 1080));
        assert_eq!((half.scale, half.scale_width), (500, 1000));
    }

    #[test]
    fn without_uniform_scale_side_handles_change_one_axis() {
        let from = Effects {
            uniform_scale: false,
            ..Effects::default()
        };
        let q = quad(&target(from), picture());
        let h = handle_points(&q);
        let drag = |n: usize, by: Vec2| {
            let mut d = MotionDrag::new(Grab::Handle(n), h[n], &target(from), picture());
            let e = d.effects_at(h[n] + by, picture(), (1920, 1080));
            (e.scale, e.scale_width)
        };
        // 오른쪽 가장자리: 비율 너비만. 아래 가장자리: 비율(세로)만. 모서리: 둘 다.
        assert_eq!(drag(5, vec2(240.0, 0.0)), (1000, 1500));
        assert_eq!(drag(6, vec2(0.0, 135.0)), (1500, 1000));
        assert_eq!(drag(2, vec2(-240.0, -135.0)), (500, 500));
        // 비율 너비가 화면에 보인다: 가로만 반.
        let narrow = quad(
            &target(Effects {
                scale_width: 500,
                ..from
            }),
            picture(),
        );
        assert!(
            near(narrow[0], pos2(340.0, 50.0)) && near(narrow[2], pos2(820.0, 590.0)),
            "{narrow:?}"
        );
    }
}
