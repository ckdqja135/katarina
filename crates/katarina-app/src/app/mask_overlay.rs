//! 프로그램 모니터 위의 마스크 편집과 펜(FilmCraft `crates/ui-egui/src/panels/masks.rs`).
//!
//! - **보일 때**: 마스크를 골랐고, 그 클립이 타임라인에서 골라져 있고, 재생 헤드가 클립 안에 있을 때. 다른 클립을
//!   고르면 숨고 마스크는 골라진 채로 남는다. 좌표는 원본(클립) 픽셀 → 모션 → 모니터 화면이다.
//! - **모양**: 파란 선(1.5)의 윤곽, 확장 윤곽(점선), 페더 윤곽(확장 + 페더/2). 윤곽은 편 다각형의 꼭짓점 법선 평균으로
//!   옮긴 것이라 모서리에서는 렌더의 거리 윤곽과 조금 다르다(FilmCraft와 같다).
//! - **누르기**(선택 도구, 한 번 누른 것은 작업 내역 한 단계):
//!   - 꼭짓점(7×7): 끌면 옮긴다(고르지 않은 것은 먼저 고른다, ⇧는 더한다). ⌥ 누르기는 모서리 ↔ 부드럽게, ⌘ 누르기는
//!     지우기(셋은 남는다), 그냥 누르면 고른다(⇧는 넣고 뺀다).
//!   - 베지어 손잡이(부드러운 꼭짓점): 끌면 하나를 옮기고 맞은편은 마주 본다(⌥면 따로).
//!   - 페더 손잡이(맨 위 점, 법선 방향): `페더 = max(0, 페더 + 2·(d·n))`. 확장 손잡이(맨 아래 점, ◆): `확장 += d·n`.
//!   - 모양 안을 끌면 마스크를 옮긴다(⇧는 45° 단위). 변 가까이(8점) ⌘ 누르기는 그 자리에 꼭짓점을 넣는다.
//!   - 빈 곳을 끌면 사각형으로 꼭짓점을 고르고(⇧는 더한다), 누르기만 하면 마스크를 놓는다.
//!   - Esc는 마스크를 놓는다. 효과 컨트롤에 포커스가 있으면 Delete·Backspace가 고른 마스크를 지운다.
//! - **펜**(효과 컨트롤의 도구 줄): 누르면 모서리 점, 끌면(2 원본 픽셀 넘게) 마주 보는 손잡이를 당긴다(⇧는 앞 점에서
//!   45° 단위). 첫 점 가까이(8점)를 누르거나(점 셋 이상) Return으로 닫아 마스크를 만든다. Esc는 버리고, Delete·
//!   Backspace·⌘Z는 마지막 점을 뺀다(그리는 중인 점은 작업 내역에 남지 않는다).
//! - 모서리 둥글게 손잡이는 아직 없다.

use eframe::egui::{self, Color32, CursorIcon, Event, Id, Key, Pos2, Rect, Sense, Shape, Stroke, Ui, vec2};
use katarina_core::mask::{Mask, MaskChange, MaskEdit, MaskOwner, MaskParam, MaskPath, MaskVertex};
use katarina_core::{ClipId, EditCommand, TrackKind};
use katarina_i18n::t;

use super::{Action, KatarinaApp, MessageKind};
use crate::dock::Panel;
use crate::timeline::Tool;
use crate::transform_box::{self, MotionTarget};

/// 마스크 윤곽과 손잡이의 색.
const BLUE: Color32 = Color32::from_rgb(0x5a, 0xb4, 0xff);
/// 첫 점으로 닫거나 변에 꼭짓점을 넣는 거리(점).
const NEAR: f32 = 8.0;
/// 꼭짓점 사각형의 크기와 잡는 여유.
const VERTEX: f32 = 7.0;
const VERTEX_SLACK: f32 = 3.0;
/// 펜에서 손잡이를 당기기 시작하는 거리(원본 픽셀).
const PEN_DRAG: f64 = 2.0;
/// 페더·확장 손잡이 대의 길이(점).
const STEM: f32 = 14.0;

/// 화면 상태(작업 내역에 남지 않는다).
#[derive(Clone, Debug, Default)]
pub(super) struct MaskUi {
    /// 고른 마스크(클립, 번호). 효과를 고르면(모션) 놓는다.
    pub selected: Option<(ClipId, u64)>,
    /// 고른 꼭짓점과 그때의 꼭짓점 수(수가 바뀌면 푼다).
    vertices: (usize, Vec<usize>),
    /// 켜진 펜과 찍은 점들.
    pen: Option<Pen>,
    drag: Option<Drag>,
}

impl MaskUi {
    /// 펜이 켜진 클립.
    pub fn pen_clip(&self) -> Option<ClipId> {
        self.pen.as_ref().map(|p| p.clip)
    }

    /// 펜으로 찍은 점 수.
    pub fn pen_points(&self) -> usize {
        self.pen.as_ref().map_or(0, |p| p.points.len())
    }
}

#[derive(Clone, Debug)]
struct Pen {
    clip: ClipId,
    /// 원본 픽셀의 점과 나가는 손잡이(들어오는 손잡이는 마주 본다).
    points: Vec<((f64, f64), (f64, f64))>,
}

/// 끄는 것.
#[derive(Clone, Debug)]
enum Drag {
    /// 마스크 전체나 고른 꼭짓점을 옮긴다: 누른 자리(원본 픽셀)와 지금까지 보낸 이동(1/100 픽셀).
    Body {
        start: (f64, f64),
        sent: (i32, i32),
    },
    Vertices {
        start: (f64, f64),
        sent: (i32, i32),
    },
    Handle {
        vertex: usize,
        out: bool,
    },
    /// 페더·확장: 누른 자리, 바깥 법선(원본 픽셀), 누를 때의 값(0.1 단위).
    Value {
        param: MaskParam,
        start: (f64, f64),
        normal: (f64, f64),
        from: i32,
    },
    Marquee {
        from: Pos2,
        add: bool,
        base: Vec<usize>,
    },
    /// 펜으로 찍은 점에서 손잡이를 당긴다.
    Pen {
        at: (f64, f64),
    },
}

/// 마스크에 관한 일(효과 컨트롤과 모니터가 낸다).
#[derive(Clone, Debug, PartialEq)]
pub(super) enum MaskAction {
    /// 마스크를 고르거나(`None`이면) 놓는다.
    Select(Option<(ClipId, u64)>),
    /// 그 클립의 펜을 켜거나 끈다.
    Pen(ClipId),
    /// 펜의 마지막 점을 뺀다(마지막 하나를 빼면 펜을 끈다).
    PenBack,
    /// 마스크를 만들고 고른다.
    Create { clip: ClipId, path: MaskPath },
    /// 마스크를 고친다(재생 헤드 자리). `dragging`이면 같은 끌기의 앞 변경에 합친다.
    Edit {
        clip: ClipId,
        edit: MaskEdit,
        dragging: bool,
    },
}

/// 마스크에 관한 일을 한다.
pub(super) fn apply(app: &mut KatarinaApp, action: MaskAction) {
    match action {
        MaskAction::Select(pick) => {
            app.masks.selected = pick;
            app.masks.vertices = (0, Vec::new());
            if pick.is_some() {
                // 마스크와 효과(모션)는 하나만 골라진다.
                app.motion_box = None;
            }
        }
        MaskAction::Pen(clip) => {
            if app.masks.pen_clip() == Some(clip) {
                app.masks.pen = None;
            } else {
                app.masks.pen = Some(Pen {
                    clip,
                    points: Vec::new(),
                });
                app.say(
                    MessageKind::Info,
                    t!("프로그램 모니터를 클릭해 마스크 점 배치(드래그 시 곡선), 첫 점 클릭 또는 Enter로 닫기"),
                );
            }
        }
        MaskAction::PenBack => {
            if let Some(pen) = app.masks.pen.as_mut() {
                pen.points.pop();
                if pen.points.is_empty() {
                    app.masks.pen = None;
                }
            }
        }
        MaskAction::Create { clip, path } => {
            let before = masks_of(app, clip).iter().map(|m| m.uid).max();
            app.edit(EditCommand::Mask {
                clip,
                owner: MaskOwner::Opacity,
                edit: MaskEdit::Create { path },
                at: app.project.playhead(),
            });
            let after = masks_of(app, clip).iter().map(|m| m.uid).max();
            if after != before {
                apply(app, MaskAction::Select(after.map(|uid| (clip, uid))));
            }
            app.masks.pen = None;
        }
        MaskAction::Edit { clip, edit, dragging } => {
            let continuing = dragging && !std::mem::take(&mut app.effects_drag_started);
            let at = app.project.playhead();
            app.edit_with(
                EditCommand::Mask {
                    clip,
                    owner: MaskOwner::Opacity,
                    edit,
                    at,
                },
                continuing,
            );
            settle(app);
        }
    }
}

fn masks_of(app: &KatarinaApp, clip: ClipId) -> Vec<Mask> {
    app.project
        .sequence()
        .and_then(|s| s.clip(clip))
        .map(|(_, c)| c.masks.clone())
        .unwrap_or_default()
}

/// 사라진 마스크(되돌리기, 지우기)와 펜의 클립을 놓는다.
pub(super) fn settle(app: &mut KatarinaApp) {
    if let Some((clip, uid)) = app.masks.selected
        && !masks_of(app, clip).iter().any(|m| m.uid == uid)
    {
        app.masks.selected = None;
        app.masks.vertices = (0, Vec::new());
    }
    if let Some(clip) = app.masks.pen_clip()
        && app.project.sequence().and_then(|s| s.clip(clip)).is_none()
    {
        app.masks.pen = None;
    }
}

/// 마스크 편집의 키를 먼저 받는다(단축키보다 앞, 입력란에 글자를 치는 중이 아닐 때): 펜의 Esc·Return·Delete·
/// Backspace·⌘Z, 고른 마스크의 Esc와(효과 컨트롤에 포커스가 있으면) Delete·Backspace.
pub(super) fn take_keys(app: &KatarinaApp, input: &mut egui::InputState, actions: &mut Vec<Action>) {
    let mut take = |key: Key, command: bool| {
        let at = input.events.iter().position(|e| {
            matches!(e, Event::Key { key: k, pressed: true, modifiers, .. }
                if *k == key && modifiers.command == command && !modifiers.alt)
        });
        at.map(|i| input.events.remove(i)).is_some()
    };
    if let Some(pen) = &app.masks.pen {
        if !visible(app, pen.clip) {
            return;
        }
        if take(Key::Escape, false) {
            actions.push(Action::Mask(MaskAction::Pen(pen.clip)));
        } else if take(Key::Enter, false) {
            if let Some(path) = pen_path(pen) {
                actions.push(Action::Mask(MaskAction::Create { clip: pen.clip, path }));
            }
        } else if !pen.points.is_empty()
            && (take(Key::Delete, false) || take(Key::Backspace, false) || take(Key::Z, true))
        {
            actions.push(Action::Mask(MaskAction::PenBack));
        }
        return;
    }
    let Some((clip, uid)) = app.masks.selected else {
        return;
    };
    if app.masks.drag.is_none() && take(Key::Escape, false) {
        actions.push(Action::Mask(MaskAction::Select(None)));
    } else if app.focused_panel() == Some(Panel::EffectControls)
        && app.project.selection().contains(&clip)
        && (take(Key::Delete, false) || take(Key::Backspace, false))
    {
        actions.push(Action::Mask(MaskAction::Edit {
            clip,
            edit: MaskEdit::Delete { mask: uid },
            dragging: false,
        }));
    }
}

/// 클립이 모니터에 그 마스크를 보일 수 있는지: 타임라인에서 골라져 있고, 켜진 비디오 트랙에 있고, 재생 헤드가 클립
/// 안에 있다.
fn visible(app: &KatarinaApp, clip: ClipId) -> bool {
    if !app.project.selection().contains(&clip) {
        return false;
    }
    let Some((track, c)) = app.project.sequence().and_then(|s| s.clip(clip)) else {
        return false;
    };
    track.kind == TrackKind::Video && track.enabled && !c.disabled && c.contains(app.project.playhead())
}

/// 펜의 점들로 만든 닫힌 경로(점 셋 이상).
fn pen_path(pen: &Pen) -> Option<MaskPath> {
    (pen.points.len() >= 3).then(|| MaskPath {
        vertices: pen
            .points
            .iter()
            .map(|(p, t)| {
                if t.0.abs() < 1e-9 && t.1.abs() < 1e-9 {
                    MaskVertex::corner(*p)
                } else {
                    MaskVertex::smooth(*p, *t)
                }
            })
            .collect(),
    })
}

fn px(v: (i32, i32)) -> (f64, f64) {
    (f64::from(v.0) / 100.0, f64::from(v.1) / 100.0)
}

/// 모니터에 보이는 마스크와 그 자리.
struct Shown {
    clip: ClipId,
    mask: Mask,
    path: MaskPath,
    target: MotionTarget,
    picture: Rect,
    /// 재생 헤드의 원본 시각에서 페더·확장(원본 픽셀).
    feather: f64,
    expansion: f64,
}

impl Shown {
    fn screen(&self, p: (f64, f64)) -> Pos2 {
        transform_box::to_screen(&self.target, self.picture, p)
    }

    fn clip_px(&self, p: Pos2) -> Option<(f64, f64)> {
        transform_box::from_screen(&self.target, self.picture, p)
    }

    /// 편 다각형(원본 픽셀).
    fn outline(&self) -> Vec<(f64, f64)> {
        self.path.flatten(0.5)
    }

    fn vertex_points(&self) -> Vec<Pos2> {
        self.path.vertices.iter().map(|v| self.screen(px(v.p))).collect()
    }

    /// 부드러운 꼭짓점의 손잡이(꼭짓점, 나가는 쪽인지, 화면 자리).
    fn handles(&self) -> Vec<(usize, bool, Pos2)> {
        let mut out = Vec::new();
        for (i, v) in self.path.vertices.iter().enumerate() {
            if v.is_corner() {
                continue;
            }
            for (out_side, t) in [(true, v.t_out), (false, v.t_in)] {
                out.push((i, out_side, self.screen(px((v.p.0 + t.0, v.p.1 + t.1)))));
            }
        }
        out
    }
}

/// 다각형(원본 픽셀)의 꼭짓점마다 바깥쪽 법선(이웃 변의 법선 평균, 단위 길이).
fn normals(pts: &[(f64, f64)]) -> Vec<(f64, f64)> {
    let n = pts.len();
    if n < 3 {
        return vec![(0.0, -1.0); n];
    }
    let area: f64 = (0..n)
        .map(|i| {
            let (a, b) = (pts[i], pts[(i + 1) % n]);
            a.0 * b.1 - b.0 * a.1
        })
        .sum();
    let sign = if area >= 0.0 { 1.0 } else { -1.0 };
    let edge = |i: usize| {
        let (a, b) = (pts[i], pts[(i + 1) % n]);
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let l = dx.hypot(dy).max(1e-9);
        (sign * dy / l, -sign * dx / l)
    };
    (0..n)
        .map(|i| {
            let (p, q) = (edge((i + n - 1) % n), edge(i));
            let (x, y) = (p.0 + q.0, p.1 + q.1);
            let l = x.hypot(y);
            if l < 1e-9 { q } else { (x / l, y / l) }
        })
        .collect()
}

/// 점 `p`가 다각형(화면) 안에 있는지(감김 수가 0이 아니면).
fn inside(poly: &[Pos2], p: Pos2) -> bool {
    let n = poly.len();
    let mut wind = 0;
    for i in 0..n {
        let (a, b) = (poly[i], poly[(i + 1) % n]);
        if (a.y <= p.y) != (b.y <= p.y) {
            let t = (p.y - a.y) / (b.y - a.y);
            if a.x + (b.x - a.x) * t < p.x {
                wind += if b.y > a.y { 1 } else { -1 };
            }
        }
    }
    n >= 3 && wind != 0
}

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

/// 3차 베지어 `c`의 `t` 자리.
fn cubic(c: [(f64, f64); 4], t: f64) -> (f64, f64) {
    let u = 1.0 - t;
    let w = [u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t];
    ((0..4).map(|i| c[i].0 * w[i]).sum(), (0..4).map(|i| c[i].1 * w[i]).sum())
}

/// 꼭짓점 `i`에서 다음 꼭짓점으로 가는 조각의 점 `n + 1`개(원본 픽셀).
fn segment(path: &MaskPath, i: usize, n: usize) -> Vec<(f64, f64)> {
    let len = path.len();
    let (a, b) = (path.vertices[i], path.vertices[(i + 1) % len]);
    let c = [
        px(a.p),
        px((a.p.0 + a.t_out.0, a.p.1 + a.t_out.1)),
        px((b.p.0 + b.t_in.0, b.p.1 + b.t_in.1)),
        px(b.p),
    ];
    (0..=n).map(|k| cubic(c, k as f64 / n as f64)).collect()
}

/// 이동 `d`를 45° 단위로(⇧).
fn constrain(d: (f64, f64)) -> (f64, f64) {
    let len = d.0.hypot(d.1);
    if len < 1e-9 {
        return d;
    }
    let step = std::f64::consts::FRAC_PI_4;
    let a = (d.1.atan2(d.0) / step).round() * step;
    let along = d.0 * a.cos() + d.1 * a.sin();
    (along * a.cos(), along * a.sin())
}

fn hundredths(v: (f64, f64)) -> (i32, i32) {
    ((v.0 * 100.0).round() as i32, (v.1 * 100.0).round() as i32)
}

/// 고른 마스크를 모니터에 보일 수 있으면 그 상태.
fn shown(app: &KatarinaApp, picture: Rect) -> Option<Shown> {
    let (clip, uid) = app.masks.selected?;
    if !visible(app, clip) {
        return None;
    }
    let sequence = app.project.sequence()?;
    let (_, c) = sequence.clip(clip)?;
    let mask = c.masks.iter().find(|m| m.uid == uid)?.clone();
    let target = app.picture_of(c)?;
    let tick = c.key_time(app.project.playhead(), sequence.frame_rate());
    Some(Shown {
        clip,
        path: mask.path_at(tick),
        feather: mask.value_at(MaskParam::Feather, tick).max(0.0) / 10.0,
        expansion: mask.value_at(MaskParam::Expansion, tick) / 10.0,
        mask,
        target,
        picture,
    })
}

/// 페더(맨 위 점)·확장(맨 아래 점) 손잡이: (값, 화면 자리, 붙은 점, 바깥 법선(원본 픽셀)).
fn value_handles(s: &Shown) -> Vec<(MaskParam, Pos2, Pos2, (f64, f64))> {
    let pts = s.outline();
    if pts.len() < 3 {
        return Vec::new();
    }
    let ns = normals(&pts);
    let screen: Vec<Pos2> = pts.iter().map(|p| s.screen(*p)).collect();
    let pick = |top: bool| {
        (0..pts.len())
            .min_by(|&a, &b| {
                let (ya, yb) = (screen[a].y, screen[b].y);
                if top { ya.total_cmp(&yb) } else { yb.total_cmp(&ya) }
            })
            .unwrap_or(0)
    };
    [
        (MaskParam::Feather, pick(true), s.expansion + s.feather / 2.0),
        (MaskParam::Expansion, pick(false), s.expansion),
    ]
    .into_iter()
    .map(|(param, i, distance)| {
        let (p, n) = (pts[i], ns[i]);
        let base = s.screen((p.0 + n.0 * distance, p.1 + n.1 * distance));
        let dir = (s.screen((p.0 + n.0 * (distance + 1.0), p.1 + n.1 * (distance + 1.0))) - base).normalized();
        let dir = if dir.is_finite() { dir } else { vec2(0.0, -1.0) };
        (param, base + dir * STEM, base, n)
    })
    .collect()
}

/// 모니터 위 마스크 편집과 펜. 프로그램 모니터를 그린 뒤, 그래픽 편집보다 먼저 부른다. 포인터를 받았으면 참.
pub(super) fn show(app: &mut KatarinaApp, ui: &mut Ui, picture: Rect, area: Rect, actions: &mut Vec<Action>) -> bool {
    settle(app);
    let painter = ui.painter().with_clip_rect(area);
    let hover = ui
        .input(|i| i.pointer.hover_pos())
        .filter(|p| area.contains(*p) && ui.rect_contains_pointer(area));
    // 펜.
    if let Some(clip) = app.masks.pen_clip().filter(|c| visible(app, *c)) {
        return pen(app, ui, clip, picture, area, hover, actions);
    }
    if app.tool != Tool::Selection {
        return false;
    }
    let Some(s) = shown(app, picture) else {
        app.masks.drag = None;
        return false;
    };
    // 꼭짓점 수가 바뀌면 고른 꼭짓점을 푼다.
    if app.masks.vertices.0 != s.path.len() {
        app.masks.vertices = (s.path.len(), Vec::new());
    }
    draw(app, &painter, &s);
    let response = ui.interact(area, Id::unique("mask-overlay"), Sense::click_and_drag());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Canvas, true, t!("마스크 편집")));
    let modifiers = ui.input(|i| i.modifiers);
    let outline: Vec<Pos2> = s.outline().iter().map(|p| s.screen(*p)).collect();
    let vertices = s.vertex_points();
    let hit_vertex = |p: Pos2| {
        vertices.iter().position(|v| {
            (v.x - p.x).abs() <= VERTEX / 2.0 + VERTEX_SLACK && (v.y - p.y).abs() <= VERTEX / 2.0 + VERTEX_SLACK
        })
    };
    let hit_handle = |p: Pos2| {
        s.handles()
            .into_iter()
            .find(|(_, _, h)| (h.x - p.x).abs() <= 6.0 && (h.y - p.y).abs() <= 6.0)
    };
    let hit_value = |p: Pos2| {
        value_handles(&s)
            .into_iter()
            .find(|(_, h, _, _)| (h.x - p.x).abs() <= 7.5 && (h.y - p.y).abs() <= 7.5)
    };
    // 포인터 모양.
    if let Some(p) = hover {
        let icon = if hit_vertex(p).is_some() || hit_handle(p).is_some() || hit_value(p).is_some() {
            CursorIcon::Crosshair
        } else if inside(&outline, p) {
            CursorIcon::Move
        } else {
            CursorIcon::Default
        };
        ui.ctx().set_cursor_icon(icon);
        if hit_vertex(p).is_some() {
            let tip = if cfg!(target_os = "macos") {
                t!("드래그: 이동 · Alt-클릭: 부드럽게/모서리 · Cmd-클릭: 삭제")
            } else {
                t!("드래그: 이동 · Alt-클릭: 부드럽게/모서리 · Ctrl-클릭: 삭제")
            };
            response.clone().on_hover_text_at_pointer(tip);
        }
    }
    let edit = |edit: MaskEdit, dragging: bool| {
        Action::Mask(MaskAction::Edit {
            clip: s.clip,
            edit,
            dragging,
        })
    };
    let uid = s.mask.uid;

    // 끌기 시작.
    if response.drag_started_by(egui::PointerButton::Primary)
        && let Some(start) = ui.input(|i| i.pointer.press_origin())
        && let Some(at) = s.clip_px(start)
    {
        app.masks.drag = if let Some((param, _, _, normal)) = hit_value(start) {
            let from = s.mask.value_at(param, tick_of(app, s.clip)).round() as i32;
            Some(Drag::Value {
                param,
                start: at,
                normal,
                from,
            })
        } else if let Some((vertex, out, _)) = hit_handle(start) {
            Some(Drag::Handle { vertex, out })
        } else if let Some(v) = hit_vertex(start) {
            let chosen = &mut app.masks.vertices.1;
            if !chosen.contains(&v) {
                if !modifiers.shift {
                    chosen.clear();
                }
                chosen.push(v);
            }
            Some(Drag::Vertices {
                start: at,
                sent: (0, 0),
            })
        } else if inside(&outline, start) {
            Some(Drag::Body {
                start: at,
                sent: (0, 0),
            })
        } else {
            Some(Drag::Marquee {
                from: start,
                add: modifiers.shift,
                base: if modifiers.shift {
                    app.masks.vertices.1.clone()
                } else {
                    Vec::new()
                },
            })
        };
        if !matches!(app.masks.drag, Some(Drag::Marquee { .. })) {
            actions.push(Action::EffectsDragStarted);
        }
    }
    // 끄는 중.
    if let (Some(drag), Some(p)) = (app.masks.drag.clone(), response.interact_pointer_pos()) {
        if response.dragged() {
            let at = s.clip_px(p);
            match (drag, at) {
                (Drag::Body { start, sent }, Some(at)) | (Drag::Vertices { start, sent }, Some(at)) => {
                    let mut d = (at.0 - start.0, at.1 - start.1);
                    if modifiers.shift {
                        d = constrain(d);
                    }
                    let total = hundredths(d);
                    let step = (total.0 - sent.0, total.1 - sent.1);
                    if step != (0, 0) {
                        let body = matches!(app.masks.drag, Some(Drag::Body { .. }));
                        actions.push(edit(
                            if body {
                                MaskEdit::Translate { mask: uid, delta: step }
                            } else {
                                MaskEdit::MoveVertices {
                                    mask: uid,
                                    vertices: app.masks.vertices.1.clone(),
                                    delta: step,
                                }
                            },
                            true,
                        ));
                        if let Some(Drag::Body { sent, .. } | Drag::Vertices { sent, .. }) = &mut app.masks.drag {
                            *sent = total;
                        }
                    }
                }
                (Drag::Handle { vertex, out }, Some(at)) => {
                    actions.push(edit(
                        MaskEdit::MoveHandle {
                            mask: uid,
                            vertex,
                            out,
                            to: hundredths(at),
                            broken: modifiers.alt,
                        },
                        true,
                    ));
                }
                (
                    Drag::Value {
                        param,
                        start,
                        normal,
                        from,
                    },
                    Some(at),
                ) => {
                    let along = (at.0 - start.0) * normal.0 + (at.1 - start.1) * normal.1;
                    let value = match param {
                        MaskParam::Feather => (f64::from(from) + 20.0 * along).max(0.0),
                        _ => f64::from(from) + 10.0 * along,
                    }
                    .round() as i32;
                    let now = s.mask.value_at(param, tick_of(app, s.clip)).round() as i32;
                    if value != now {
                        actions.push(edit(
                            MaskEdit::Change {
                                mask: uid,
                                change: MaskChange::Value(param, value),
                            },
                            true,
                        ));
                    }
                    painter.text(
                        p + vec2(10.0, -10.0),
                        egui::Align2::LEFT_BOTTOM,
                        format!("{:.1}", f64::from(value) / 10.0),
                        crate::theme::ui(10.5),
                        Color32::WHITE,
                    );
                }
                (Drag::Marquee { from, add, base }, _) => {
                    let rect = Rect::from_two_pos(from, p);
                    painter.rect_filled(rect, 0.0, BLUE.gamma_multiply(0.15));
                    painter.rect_stroke(rect, 0.0, Stroke::new(1.0, BLUE), egui::StrokeKind::Inside);
                    let mut chosen = if add { base } else { Vec::new() };
                    for (i, v) in vertices.iter().enumerate() {
                        if rect.contains(*v) && !chosen.contains(&i) {
                            chosen.push(i);
                        }
                    }
                    app.masks.vertices.1 = chosen;
                }
                _ => {}
            }
        }
        if response.drag_stopped() {
            app.masks.drag = None;
        }
    }
    // 누르기(끌지 않은 것).
    if response.clicked()
        && let Some(p) = response.interact_pointer_pos()
    {
        if let Some(v) = hit_vertex(p) {
            if modifiers.command {
                actions.push(edit(MaskEdit::DeleteVertex { mask: uid, vertex: v }, false));
            } else if modifiers.alt {
                actions.push(edit(MaskEdit::ConvertVertex { mask: uid, vertex: v }, false));
            } else {
                let chosen = &mut app.masks.vertices.1;
                match chosen.iter().position(|x| *x == v) {
                    Some(i) if modifiers.shift => {
                        chosen.remove(i);
                    }
                    None if modifiers.shift => chosen.push(v),
                    _ => *chosen = vec![v],
                }
            }
        } else if modifiers.command
            && let Some((after, _)) = nearest_segment(&s, p).filter(|(_, d)| *d <= NEAR)
            && let Some(at) = s.clip_px(p)
        {
            actions.push(edit(
                MaskEdit::AddVertex {
                    mask: uid,
                    after,
                    at: hundredths(at),
                },
                false,
            ));
        } else if !inside(&outline, p) && hit_value(p).is_none() && hit_handle(p).is_none() {
            // 빈 곳을 누르면 마스크를(그래픽 레이어도) 놓는다.
            actions.push(Action::Mask(MaskAction::Select(None)));
            app.graphics.layers.clear();
        }
    }
    true
}

/// 재생 헤드의 원본 시각(클립 안으로 맞춘다).
fn tick_of(app: &KatarinaApp, clip: ClipId) -> katarina_core::Tick {
    app.project
        .sequence()
        .and_then(|s| Some(s.clip(clip)?.1.key_time(app.project.playhead(), s.frame_rate())))
        .unwrap_or_default()
}

/// 화면 점 `p`에서 가장 가까운 조각(꼭짓점 `i`에서 시작하는 것)과 그 거리(점).
fn nearest_segment(s: &Shown, p: Pos2) -> Option<(usize, f32)> {
    (0..s.path.len())
        .map(|i| {
            let pts: Vec<Pos2> = segment(&s.path, i, 32).into_iter().map(|q| s.screen(q)).collect();
            let d = pts
                .windows(2)
                .map(|w| seg_dist(p, w[0], w[1]))
                .fold(f32::INFINITY, f32::min);
            (i, d)
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
}

/// 고른 마스크의 윤곽, 확장·페더 윤곽, 꼭짓점, 손잡이.
fn draw(app: &KatarinaApp, painter: &egui::Painter, s: &Shown) {
    let pts = s.outline();
    let outline: Vec<Pos2> = pts.iter().map(|p| s.screen(*p)).collect();
    painter.add(Shape::closed_line(outline.clone(), Stroke::new(1.5, BLUE)));
    let ns = normals(&pts);
    let contour = |d: f64| -> Vec<Pos2> {
        pts.iter()
            .zip(&ns)
            .map(|(p, n)| s.screen((p.0 + n.0 * d, p.1 + n.1 * d)))
            .collect()
    };
    if s.expansion.abs() > 1e-6 {
        let mut ring = contour(s.expansion);
        ring.push(ring[0]);
        painter.extend(Shape::dashed_line(
            &ring,
            Stroke::new(1.0, BLUE.gamma_multiply(0.8)),
            4.0,
            3.0,
        ));
    }
    if s.feather > 1e-6 {
        painter.add(Shape::closed_line(
            contour(s.expansion + s.feather / 2.0),
            Stroke::new(1.0, BLUE.gamma_multiply(0.6)),
        ));
    }
    // 베지어 손잡이.
    let vertices = s.vertex_points();
    for (i, _, h) in s.handles() {
        painter.line_segment([vertices[i], h], Stroke::new(1.0, BLUE.gamma_multiply(0.8)));
        painter.circle_filled(h, 3.5, Color32::WHITE);
        painter.circle_stroke(h, 3.5, Stroke::new(1.0, BLUE));
    }
    for (i, v) in vertices.iter().enumerate() {
        let r = Rect::from_center_size(*v, vec2(VERTEX, VERTEX));
        let fill = if app.masks.vertices.1.contains(&i) {
            BLUE
        } else {
            Color32::WHITE
        };
        painter.rect_filled(r, 0.0, fill);
        painter.rect_stroke(r, 0.0, Stroke::new(1.0, BLUE), egui::StrokeKind::Inside);
    }
    // 페더(●)와 확장(◆) 손잡이.
    for (param, h, base, _) in value_handles(s) {
        painter.line_segment([base, h], Stroke::new(1.0, BLUE.gamma_multiply(0.8)));
        if param == MaskParam::Feather {
            painter.circle_filled(h, 4.0, BLUE);
        } else {
            let d = 4.5;
            painter.add(Shape::convex_polygon(
                vec![h + vec2(0.0, -d), h + vec2(d, 0.0), h + vec2(0.0, d), h + vec2(-d, 0.0)],
                BLUE,
                Stroke::NONE,
            ));
        }
    }
}

/// 펜: 점을 찍고 손잡이를 당기고 닫는다. 포인터를 받으면 참.
fn pen(
    app: &mut KatarinaApp,
    ui: &mut Ui,
    clip: ClipId,
    picture: Rect,
    area: Rect,
    hover: Option<Pos2>,
    actions: &mut Vec<Action>,
) -> bool {
    let Some(target) = app
        .project
        .sequence()
        .and_then(|s| s.clip(clip))
        .and_then(|(_, c)| app.picture_of(c))
    else {
        return false;
    };
    let screen = |p: (f64, f64)| transform_box::to_screen(&target, picture, p);
    let to_clip = |p: Pos2| transform_box::from_screen(&target, picture, p);
    let response = ui.interact(area, Id::unique("mask-pen"), Sense::click_and_drag());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Canvas, true, t!("마스크 펜")));
    if hover.is_some() {
        ui.ctx().set_cursor_icon(CursorIcon::Crosshair);
    }
    let shift = ui.input(|i| i.modifiers.shift);
    let pressed = ui.input(|i| i.pointer.primary_pressed()) && hover.is_some();
    let points = app.masks.pen.as_ref().map(|p| p.points.clone()).unwrap_or_default();
    // 앞 점에서 45° 단위로(⇧).
    let snap = |at: (f64, f64)| match (shift, points.last()) {
        (true, Some((prev, _))) => {
            let d = constrain((at.0 - prev.0, at.1 - prev.1));
            (prev.0 + d.0, prev.1 + d.1)
        }
        _ => at,
    };
    if pressed
        && let Some(p) = hover
        && let Some(at) = to_clip(p)
    {
        let first = points.first().map(|(q, _)| screen(*q));
        if points.len() >= 3 && first.is_some_and(|f| f.distance(p) <= NEAR) {
            if let Some(path) = app.masks.pen.as_ref().and_then(pen_path) {
                actions.push(Action::Mask(MaskAction::Create { clip, path }));
            }
            app.masks.drag = None;
            return true;
        }
        let at = snap(at);
        if let Some(pen) = app.masks.pen.as_mut() {
            pen.points.push((at, (0.0, 0.0)));
        }
        app.masks.drag = Some(Drag::Pen { at });
    }
    if let Some(Drag::Pen { at }) = app.masks.drag.clone() {
        if ui.input(|i| i.pointer.primary_down()) {
            if let Some(cur) = hover.and_then(to_clip) {
                let mut d = (cur.0 - at.0, cur.1 - at.1);
                if shift {
                    d = constrain(d);
                }
                if d.0.hypot(d.1) > PEN_DRAG
                    && let Some(last) = app.masks.pen.as_mut().and_then(|p| p.points.last_mut())
                {
                    last.1 = d;
                }
            }
        } else {
            app.masks.drag = None;
        }
    }
    // 그리기: 조각마다 16점, 포인터까지의 고무줄, 첫 점은 채운다.
    let painter = ui.painter().with_clip_rect(area);
    let points = app.masks.pen.as_ref().map(|p| p.points.clone()).unwrap_or_default();
    for w in points.windows(2) {
        let ((a, ta), (b, tb)) = (w[0], w[1]);
        let c = [a, (a.0 + ta.0, a.1 + ta.1), (b.0 - tb.0, b.1 - tb.1), b];
        let line: Vec<Pos2> = (0..=16).map(|k| screen(cubic(c, f64::from(k) / 16.0))).collect();
        painter.add(Shape::line(line, Stroke::new(1.5, BLUE)));
    }
    if let (Some((last, _)), Some(p)) = (points.last(), hover)
        && app.masks.drag.is_none()
    {
        painter.line_segment([screen(*last), p], Stroke::new(1.0, BLUE.gamma_multiply(0.5)));
    }
    for (i, (p, t)) in points.iter().enumerate() {
        let c = screen(*p);
        if t.0 != 0.0 || t.1 != 0.0 {
            for h in [(p.0 + t.0, p.1 + t.1), (p.0 - t.0, p.1 - t.1)] {
                let h = screen(h);
                painter.line_segment([c, h], Stroke::new(1.0, BLUE.gamma_multiply(0.8)));
                painter.circle_filled(h, 3.0, Color32::WHITE);
            }
        }
        let r = Rect::from_center_size(c, vec2(VERTEX, VERTEX));
        painter.rect_filled(r, 0.0, if i == 0 { BLUE } else { Color32::WHITE });
        painter.rect_stroke(r, 0.0, Stroke::new(1.0, BLUE), egui::StrokeKind::Inside);
    }
    true
}
