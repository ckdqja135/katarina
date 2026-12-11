//! 프로그램 모니터 위의 그래픽 편집(FilmCraft `crates/ui-egui/src/panels/graphics/overlay.rs`·`handles.rs`·
//! `text_edit.rs`와 같다).
//!
//! - **선택 도구**: 레이어를 누르면 고르고(⇧는 더하거나 빼고, ⌘는 뺀다) 끌면 옮긴다(고른 레이어를 누르면 고른
//!   것이 모두 함께). 손잡이: 점 텍스트는 기준점을 중심으로 비율, 단락 텍스트는 상자 크기(글자를 다시 줄바꿈),
//!   도형은 크기(⇧로 모서리를 끌면 비율 유지). 기준점을 끌면 그림은 그대로 기준점만 옮긴다. 사각형은 모서리 안쪽
//!   작은 원으로 네 모서리를 함께 둥글린다. 글자 레이어를 두 번 누르면 모두 고른 채로 고친다. 빈 곳을 누르면
//!   레이어 선택을 푼다.
//! - **문자 도구**: 누르면 포인트 텍스트, 4px 넘게 끌면 단락 텍스트를 만들고 바로 고친다. 글자 레이어를 누르면 그
//!   자리에 커서를 둔다.
//! - **사각형·타원 도구**: 끌어서 그린다. **펜 도구**: 눌러 점을 찍고, 첫 점을 다시 누르거나 Return으로 닫는다.
//! - **글자 고치기**: 입력, Return(줄바꿈), Backspace·Delete(⌥·⌘는 낱말), ⌘A, ←→(⌘ 줄 끝, ⌥ 낱말, ⇧ 고르기),
//!   ↑↓, Home·End, ⌘C·⌘X·⌘V, 입력기(조합 중인 글자는 커서 자리에 보이고 끝낼 때 넣는다). Esc로 끝낸다. 한 번
//!   고치는 동안의 입력은 작업 내역 한 단계다.

use eframe::egui::{self, Color32, CursorIcon, Event, Id, Key, Pos2, Rect, Sense, Shape, Stroke, Ui, pos2, vec2};
use katarina_core::graphic::{Content, GraphicEdit, ShapeKind};
use katarina_core::{ClipId, GraphicLayer};
use katarina_i18n::t;
use katarina_text::raster::Affine;

use super::graphics::{self, GraphicAction, LayerView, TextEdit};
use super::{Action, KatarinaApp};
use crate::theme;
use crate::timeline::Tool;

const DANGER: Color32 = Color32::from_rgb(0xdc, 0x51, 0x3d);
const SNAP: Color32 = Color32::from_rgb(0xff, 0x4f, 0xd8);
/// 손잡이·기준점을 잡는 거리.
const GRAB: f32 = 7.0;
/// 모서리 둥글기 원의 안쪽 거리.
const CORNER_INSET: f32 = 12.0;
/// 기준점 가까운 손잡이의 비율 기준.
const NEAR_ANCHOR: f32 = 60.0;

/// 모니터에서 끄는 것.
#[derive(Clone, Debug)]
pub(super) enum Drag {
    Move {
        clip: ClipId,
        start: Pos2,
        /// (레이어 자리, 처음 레이어).
        from: Vec<(usize, GraphicLayer)>,
        canvas: (u32, u32),
        clip_to_screen: Affine,
        /// 레이어들을 본 원본 시각.
        time: i64,
    },
    Handle {
        view: Box<LayerView>,
        handle: usize,
        start: Pos2,
    },
    Anchor {
        view: Box<LayerView>,
        start: Pos2,
    },
    Corner {
        view: Box<LayerView>,
        corner: usize,
        start: Pos2,
    },
    NewTextBox {
        start: Pos2,
    },
    NewShape {
        start: Pos2,
        kind: ShapeKind,
    },
    TextSelect,
}

/// 손잡이 여덟 개(모서리 TL·TR·BR·BL, 가장자리 위·오른쪽·아래·왼쪽).
fn handles(q: &[Pos2; 4]) -> [Pos2; 8] {
    let mid = |a: Pos2, b: Pos2| pos2((a.x + b.x) / 2.0, (a.y + b.y) / 2.0);
    [
        q[0],
        q[1],
        q[2],
        q[3],
        mid(q[0], q[1]),
        mid(q[1], q[2]),
        mid(q[2], q[3]),
        mid(q[3], q[0]),
    ]
}

fn screen(m: &Affine, p: (f32, f32)) -> Pos2 {
    let (x, y) = m.apply(p);
    pos2(x, y)
}

fn anchor_local(layer: &GraphicLayer) -> (f32, f32) {
    let (x, y) = layer.transform.anchor;
    (x as f32 / 10.0, y as f32 / 10.0)
}

/// 사각형 도형의 모서리 둥글기 원 자리(화면). 상자가 48점보다 작으면 없다.
fn corner_points(view: &LayerView) -> Option<[Pos2; 4]> {
    let shape = view.layer.as_shape().filter(|s| s.shape == ShapeKind::Rectangle)?;
    let q = view.quad();
    if q[0].distance(q[1]) < 4.0 * CORNER_INSET || q[1].distance(q[2]) < 4.0 * CORNER_INSET {
        return None;
    }
    let s = view.to_screen.scale_factor().max(1e-6);
    let (w, h) = (shape.size.0 as f32 / 10.0, shape.size.1 as f32 / 10.0);
    let r = (shape.corner_radius as f32 / 10.0).min(w / 2.0).min(h / 2.0);
    let d = r.max(CORNER_INSET / s).min(w / 2.0).min(h / 2.0);
    let b = view.bounds;
    Some(
        [
            (b[0] + d, b[1] + d),
            (b[2] - d, b[1] + d),
            (b[2] - d, b[3] - d),
            (b[0] + d, b[3] - d),
        ]
        .map(|p| screen(&view.to_screen, p)),
    )
}

/// 단락 텍스트의 상자가 글자를 다 담지 못하는지.
fn overflow(view: &LayerView) -> bool {
    let spec = katarina_media::graphic::content(&view.layer);
    katarina_text::draw::text_layout(&spec).is_some_and(|l| l.overflow)
}

/// 모니터 위 그래픽 편집. 프로그램 모니터를 그린 뒤 부른다. 모니터의 화면 두 번 누르기를 대신 받았으면 참.
pub(super) fn show(app: &mut KatarinaApp, ui: &mut Ui, picture: Rect, area: Rect, actions: &mut Vec<Action>) -> bool {
    graphics::settle(app);
    let tool = app.tool;
    let views = graphics::visible_layers(app, picture);
    let selected_clip = graphics::selected_graphic(app).map(|(c, _)| c.id);
    let chosen: Vec<&LayerView> = views
        .iter()
        .filter(|v| Some(v.clip) == selected_clip && app.graphics.layers.contains(&v.index))
        .collect();
    let editing_view = app
        .graphics
        .edit
        .as_ref()
        .and_then(|e| views.iter().find(|v| v.clip == e.clip && v.layer.uid == e.uid).cloned());
    // 위에 다른 것(메뉴, 팝업)이 떠 있으면 모니터를 가리키지 않는다.
    let hover = ui
        .input(|i| i.pointer.hover_pos())
        .filter(|p| area.contains(*p) && ui.rect_contains_pointer(area));
    let over_layer = hover.is_some_and(|p| views.iter().any(|v| v.hit(p)));
    let over_handle = hover.is_some_and(|p| {
        chosen
            .iter()
            .any(|v| handles(&v.quad()).iter().any(|h| h.distance(p) <= GRAB) || anchor_point(v).distance(p) <= GRAB)
    });
    let graphics_tool = tool.is_graphics();
    let claim = graphics_tool
        || app.graphics.drag.is_some()
        || (tool == Tool::Selection && (over_layer || over_handle || editing_view.is_some()));
    let painter = ui.painter().with_clip_rect(area);
    let mut double = false;

    // 그리기: 고른 레이어의 상자·손잡이·기준점, 고치는 글자의 빨간 상자.
    if graphics_tool || tool == Tool::Selection {
        for v in &chosen {
            let editing = editing_view
                .as_ref()
                .is_some_and(|e| e.clip == v.clip && e.index == v.index);
            let q = v.quad();
            let colour = if editing { DANGER } else { theme::accent() };
            painter.add(Shape::closed_line(q.to_vec(), Stroke::new(1.0, colour)));
            if editing {
                continue;
            }
            for (n, &h) in handles(&q).iter().enumerate() {
                if n == 2 && overflow(v) {
                    let r = Rect::from_center_size(h, vec2(9.0, 9.0));
                    painter.rect_filled(r, 0.0, DANGER);
                    painter.line_segment(
                        [h - vec2(3.0, 0.0), h + vec2(3.0, 0.0)],
                        Stroke::new(1.0, Color32::WHITE),
                    );
                    painter.line_segment(
                        [h - vec2(0.0, 3.0), h + vec2(0.0, 3.0)],
                        Stroke::new(1.0, Color32::WHITE),
                    );
                    continue;
                }
                let size = if n < 4 { 7.0 } else { 5.0 };
                let r = Rect::from_center_size(h, vec2(size, size));
                painter.rect_filled(r, 0.0, Color32::WHITE);
                if n < 4 {
                    painter.rect_stroke(r, 0.0, Stroke::new(1.0, theme::accent()), egui::StrokeKind::Inside);
                }
            }
            if let Some(corners) = corner_points(v) {
                for c in corners {
                    painter.circle_filled(c, 3.0, Color32::WHITE);
                    painter.circle_stroke(c, 3.0, Stroke::new(1.0, theme::accent()));
                }
            }
            let a = anchor_point(v);
            painter.circle_stroke(a, 4.0, Stroke::new(1.0, theme::accent()));
            painter.line_segment(
                [a - vec2(6.0, 0.0), a + vec2(6.0, 0.0)],
                Stroke::new(1.0, theme::accent()),
            );
            painter.line_segment(
                [a - vec2(0.0, 6.0), a + vec2(0.0, 6.0)],
                Stroke::new(1.0, theme::accent()),
            );
        }
        if let Some(v) = &editing_view {
            painter.add(Shape::closed_line(v.quad().to_vec(), Stroke::new(1.0, DANGER)));
            draw_caret(app, &painter, v);
        }
    }
    // 펜 도구의 점들.
    if tool == Tool::Pen && !app.graphics.pen.is_empty() {
        draw_pen(app, &painter, picture, hover);
    }

    // 글자 고치기의 키.
    if let Some(v) = &editing_view {
        keys(app, ui, v, actions);
        let caret = caret_rect(app, v);
        ui.ctx().output_mut(|o| {
            o.ime = Some(egui::output::IMEOutput {
                purpose: Default::default(),
                should_interrupt_composition: false,
                rect: picture,
                cursor_rect: caret.unwrap_or(Rect::from_center_size(picture.center(), vec2(1.0, 10.0))),
            })
        });
    } else if app.graphics.edit.is_some() {
        app.graphics.edit = None;
    }
    if tool == Tool::Pen {
        pen_keys(app, ui, picture, actions);
    }

    if !claim {
        // 선택 도구로 빈 화면을 누르면 레이어 선택과 글자 고치기를 놓는다.
        if tool == Tool::Selection
            && ui.input(|i| i.pointer.primary_clicked())
            && hover.is_some_and(|p| picture.contains(p))
        {
            app.graphics.layers.clear();
            app.graphics.edit = None;
        }
        return false;
    }
    let response = ui.interact(area, Id::unique("graphics-overlay"), Sense::click_and_drag());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Canvas, true, t!("그래픽 편집")));
    // 포인터 모양.
    if let Some(p) = hover {
        let icon = match tool {
            Tool::Type | Tool::VerticalType => CursorIcon::Text,
            Tool::Rectangle | Tool::Ellipse | Tool::Pen => CursorIcon::Crosshair,
            _ if editing_view.as_ref().is_some_and(|v| v.hit(p)) => CursorIcon::Text,
            _ if chosen
                .iter()
                .any(|v| handles(&v.quad()).iter().any(|h| h.distance(p) <= GRAB)) =>
            {
                CursorIcon::ResizeNwSe
            }
            _ if over_layer => CursorIcon::Move,
            _ => CursorIcon::Default,
        };
        ui.ctx().set_cursor_icon(icon);
    }
    let modifiers = ui.input(|i| i.modifiers);
    let origin = ui.input(|i| i.pointer.press_origin());

    // 누르기 시작.
    if response.drag_started_by(egui::PointerButton::Primary)
        && let Some(start) = origin
    {
        app.graphics.drag = press(app, &views, &chosen, editing_view.as_ref(), start, tool, modifiers);
        if !matches!(
            app.graphics.drag,
            None | Some(Drag::TextSelect) | Some(Drag::NewTextBox { .. }) | Some(Drag::NewShape { .. })
        ) {
            actions.push(Action::EffectsDragStarted);
        }
    }
    // 끄는 중.
    if let (Some(drag), Some(p)) = (app.graphics.drag.clone(), response.interact_pointer_pos()) {
        let dragging = response.dragged();
        if dragging {
            drag_to(app, &drag, p, picture, modifiers, &painter, actions);
        }
        if response.drag_stopped() {
            finish(app, &drag, p, picture, &views, actions);
            app.graphics.drag = None;
        }
    }
    // 누르기.
    if response.double_clicked() {
        if let Some(p) = response.interact_pointer_pos()
            && tool == Tool::Selection
            && let Some(v) = views.iter().find(|v| v.hit(p) && v.is_text())
        {
            app.project.select(Some(v.clip));
            app.graphics.clip = Some(v.clip);
            app.graphics.layers = vec![v.index];
            let len = v.layer.as_text().map_or(0, |t| t.text.len());
            app.graphics.edit = Some(TextEdit {
                clip: v.clip,
                uid: v.layer.uid,
                caret: len,
                anchor: 0,
                started: false,
            });
            double = true;
        }
    } else if response.clicked()
        && let Some(p) = response.interact_pointer_pos()
    {
        click(app, &views, editing_view.as_ref(), p, picture, tool, modifiers, actions);
    }
    double
}

/// 레이어의 기준점(화면).
fn anchor_point(v: &LayerView) -> Pos2 {
    screen(&v.to_screen, anchor_local(&v.layer))
}

/// 누른 자리에 따라 시작할 끌기.
fn press(
    app: &mut KatarinaApp,
    views: &[LayerView],
    chosen: &[&LayerView],
    editing: Option<&LayerView>,
    start: Pos2,
    tool: Tool,
    modifiers: egui::Modifiers,
) -> Option<Drag> {
    // 1. 고치는 글자 안: 커서를 두고 끌어 고른다.
    if let Some(v) = editing
        && v.hit(start)
    {
        place_caret(app, v, start, modifiers.shift);
        return Some(Drag::TextSelect);
    }
    // 2. 고른 레이어의 기준점·손잡이·둥글기 원.
    if matches!(tool, Tool::Selection | Tool::Type | Tool::VerticalType) {
        for v in chosen {
            if tool == Tool::Selection && anchor_point(v).distance(start) <= GRAB {
                return Some(Drag::Anchor {
                    view: Box::new((*v).clone()),
                    start,
                });
            }
            if let Some(n) = handles(&v.quad()).iter().position(|h| h.distance(start) <= GRAB) {
                return Some(Drag::Handle {
                    view: Box::new((*v).clone()),
                    handle: n,
                    start,
                });
            }
            if let Some(c) = corner_points(v).and_then(|c| c.iter().position(|p| p.distance(start) <= 6.0)) {
                return Some(Drag::Corner {
                    view: Box::new((*v).clone()),
                    corner: c,
                    start,
                });
            }
        }
    }
    match tool {
        Tool::Type if !views.iter().any(|v| v.hit(start) && v.is_text()) => Some(Drag::NewTextBox { start }),
        Tool::Rectangle => Some(Drag::NewShape {
            start,
            kind: ShapeKind::Rectangle,
        }),
        Tool::Ellipse => Some(Drag::NewShape {
            start,
            kind: ShapeKind::Ellipse,
        }),
        Tool::Selection => {
            let v = views.iter().find(|v| v.hit(start))?;
            app.graphics.edit = None;
            let already = app.graphics.clip == Some(v.clip) && app.graphics.layers.contains(&v.index);
            if !already {
                if !app.project.selection().contains(&v.clip) {
                    app.project.select(Some(v.clip));
                }
                if modifiers.shift && app.graphics.clip == Some(v.clip) {
                    app.graphics.layers.push(v.index);
                } else {
                    app.graphics.layers = vec![v.index];
                }
                app.graphics.clip = Some(v.clip);
            }
            let clip = app.project.sequence()?.clip(v.clip)?.1.clone();
            let g = clip.graphic.as_ref()?;
            let layers = if already {
                app.graphics.layers.clone()
            } else {
                vec![v.index]
            };
            Some(Drag::Move {
                clip: v.clip,
                start,
                from: layers
                    .iter()
                    .filter_map(|&i| Some((i, g.layers.get(i)?.evaluated(v.time))))
                    .collect(),
                canvas: (g.width, g.height),
                clip_to_screen: v.clip_to_screen,
                time: v.time,
            })
        }
        _ => None,
    }
}

/// 화면의 이동을 레이어 공간(또는 캔버스)의 이동으로: 변환의 선형 부분을 거꾸로.
fn back(m: &Affine, d: Pos2) -> (f32, f32) {
    let linear = Affine([m.0[0], m.0[1], m.0[2], m.0[3], 0.0, 0.0]);
    linear.inverse().map_or((0.0, 0.0), |inv| inv.apply((d.x, d.y)))
}

fn drag_to(
    app: &mut KatarinaApp,
    drag: &Drag,
    p: Pos2,
    picture: Rect,
    modifiers: egui::Modifiers,
    painter: &egui::Painter,
    actions: &mut Vec<Action>,
) {
    match drag {
        Drag::Move {
            clip,
            start,
            from,
            canvas,
            clip_to_screen,
            time,
        } => {
            let mut d = p - *start;
            // 프로그램 모니터의 가장자리·가운데에 붙는다(⌘는 끈다).
            if !modifiers.command {
                let boxes: Vec<[f32; 4]> = from
                    .iter()
                    .map(|(_, l)| screen_box(clip_to_screen, &graphics::canvas_box(l, *canvas)))
                    .collect();
                if let Some(u) = boxes
                    .iter()
                    .copied()
                    .reduce(|a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])])
                {
                    d = snap(u, d, picture, painter);
                }
            }
            let delta = back(clip_to_screen, pos2(d.x, d.y));
            let mut layers: Vec<(usize, GraphicLayer)> = from
                .iter()
                .map(|(i, l)| (*i, graphics::moved(l, *canvas, delta)))
                .collect();
            // 여럿을 함께 옮기면 고정 간격도 따라간다(하나만 끌면 고정된 축으로 돌아간다, FilmCraft와 같다).
            if from.len() > 1 {
                graphics::follow_pins(from, &mut layers, *canvas);
            }
            actions.push(Action::Graphic(GraphicAction::Set {
                clip: *clip,
                layers,
                edit: GraphicEdit::Move,
                dragging: true,
                at: Some(*time),
            }));
        }
        Drag::Handle { view, handle, start } => {
            if let Some(layer) = resize(view, *handle, *start, p, modifiers.shift) {
                actions.push(Action::Graphic(GraphicAction::Set {
                    clip: view.clip,
                    layers: vec![(view.index, layer)],
                    edit: GraphicEdit::Resize,
                    dragging: true,
                    at: Some(view.time),
                }));
            }
        }
        Drag::Anchor { view, start } => {
            let d = p - *start;
            let canvas_d = back(&view.clip_to_screen, pos2(d.x, d.y));
            let local_d = back(&view.to_screen, pos2(d.x, d.y));
            let mut layer = graphics::moved(&view.layer, view.canvas, canvas_d);
            let (ax, ay) = anchor_local(&view.layer);
            layer.transform.anchor = graphics::tenths2((ax + local_d.0, ay + local_d.1));
            actions.push(Action::Graphic(GraphicAction::Set {
                clip: view.clip,
                layers: vec![(view.index, layer)],
                edit: GraphicEdit::Move,
                dragging: true,
                at: Some(view.time),
            }));
        }
        Drag::Corner { view, corner, start } => {
            let Some(shape) = view.layer.as_shape() else { return };
            let (dx, dy) = back(&view.to_screen, pos2((p - *start).x, (p - *start).y));
            let (sx, sy) = [(1.0, 1.0), (-1.0, 1.0), (-1.0, -1.0), (1.0, -1.0)][*corner];
            let inward = (dx * sx + dy * sy) / 2.0;
            let (w, h) = (shape.size.0 as f32 / 10.0, shape.size.1 as f32 / 10.0);
            let r = (shape.corner_radius as f32 / 10.0 + inward).clamp(0.0, w.min(h) / 2.0);
            let mut layer = view.layer.clone();
            if let Content::Shape(s) = &mut layer.content {
                s.corner_radius = (r * 10.0).round() as i32;
            }
            actions.push(Action::Graphic(GraphicAction::Set {
                clip: view.clip,
                layers: vec![(view.index, layer)],
                edit: GraphicEdit::Resize,
                dragging: true,
                at: Some(view.time),
            }));
        }
        Drag::NewTextBox { start } => {
            painter.rect_stroke(
                Rect::from_two_pos(*start, p),
                0.0,
                Stroke::new(1.0, DANGER),
                egui::StrokeKind::Middle,
            );
        }
        Drag::NewShape { start, kind } => {
            let r = Rect::from_two_pos(*start, p);
            if *kind == ShapeKind::Ellipse {
                painter.add(Shape::ellipse_stroke(
                    r.center(),
                    r.size() / 2.0,
                    Stroke::new(1.0, Color32::WHITE),
                ));
            } else {
                painter.rect_stroke(r, 0.0, Stroke::new(1.0, Color32::WHITE), egui::StrokeKind::Middle);
            }
        }
        Drag::TextSelect => {
            if let Some(edit) = app.graphics.edit.clone()
                && let Some(v) = graphics::visible_layers(app, picture)
                    .into_iter()
                    .find(|v| v.clip == edit.clip && v.layer.uid == edit.uid)
            {
                place_caret(app, &v, p, true);
            }
        }
    }
}

/// 사각형 `[x0, y0, x1, y1]`의 화면 축 정렬 경계(캔버스 → 화면).
fn screen_box(m: &Affine, r: &[f32; 4]) -> [f32; 4] {
    let pts = [(r[0], r[1]), (r[2], r[1]), (r[2], r[3]), (r[0], r[3])].map(|p| m.apply(p));
    let mut b = [f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY];
    for (x, y) in pts {
        b[0] = b[0].min(x);
        b[1] = b[1].min(y);
        b[2] = b[2].max(x);
        b[3] = b[3].max(y);
    }
    b
}

/// 옮기는 상자의 왼쪽·가운데·오른쪽(위·가운데·아래)이 화면의 가장자리·가운데에 6점 안이면 붙인다.
fn snap(u: [f32; 4], d: egui::Vec2, picture: Rect, painter: &egui::Painter) -> egui::Vec2 {
    let mut d = d;
    let xs = [picture.left(), picture.center().x, picture.right()];
    let ys = [picture.top(), picture.center().y, picture.bottom()];
    let best = |own: [f32; 3], targets: [f32; 3], shift: f32| {
        let mut out: Option<(f32, f32)> = None;
        for o in own {
            for t in targets {
                let gap = t - (o + shift);
                if gap.abs() <= 6.0 && out.is_none_or(|(g, _)| gap.abs() < g.abs()) {
                    out = Some((gap, t));
                }
            }
        }
        out
    };
    if let Some((gap, x)) = best([u[0], (u[0] + u[2]) / 2.0, u[2]], xs, d.x) {
        d.x += gap;
        painter.vline(x, picture.y_range(), Stroke::new(1.0, SNAP));
    }
    if let Some((gap, y)) = best([u[1], (u[1] + u[3]) / 2.0, u[3]], ys, d.y) {
        d.y += gap;
        painter.hline(picture.x_range(), y, Stroke::new(1.0, SNAP));
    }
    d
}

/// 손잡이 `n`을 `start`에서 `p`까지 끈 레이어.
fn resize(view: &LayerView, n: usize, start: Pos2, p: Pos2, shift: bool) -> Option<GraphicLayer> {
    let inv = view.to_screen.inverse()?;
    let (sx, sy) = inv.apply((start.x, start.y));
    let (cx, cy) = inv.apply((p.x, p.y));
    let (dx, dy) = (cx - sx, cy - sy);
    let mut layer = view.layer.clone();
    let b = view.bounds;
    let corners = [(b[0], b[1]), (b[2], b[1]), (b[2], b[3]), (b[0], b[3])];
    let mid = |a: (f32, f32), c: (f32, f32)| ((a.0 + c.0) / 2.0, (a.1 + c.1) / 2.0);
    let handle = [
        corners[0],
        corners[1],
        corners[2],
        corners[3],
        mid(corners[0], corners[1]),
        mid(corners[1], corners[2]),
        mid(corners[2], corners[3]),
        mid(corners[3], corners[0]),
    ][n];
    // 이 손잡이가 움직이는 변: (x0, x1, y0, y1).
    let moves = (
        matches!(n, 0 | 3 | 7),
        matches!(n, 1 | 2 | 5),
        matches!(n, 0 | 1 | 4),
        matches!(n, 2 | 3 | 6),
    );
    let side_rect = |r: [f32; 4], min: f32| {
        let mut r = r;
        if moves.0 {
            r[0] = (r[0] + dx).min(r[2] - min);
        }
        if moves.1 {
            r[2] = (r[2] + dx).max(r[0] + min);
        }
        if moves.2 {
            r[1] = (r[1] + dy).min(r[3] - min);
        }
        if moves.3 {
            r[3] = (r[3] + dy).max(r[1] + min);
        }
        r
    };
    match &mut layer.content {
        Content::Text(t) if t.box_width > 0 && !t.vertical => {
            // 단락 텍스트: 상자 크기를 바꾸고 글자는 그 자리에 둔다.
            let size = t.size as f32 / 10.0;
            let auto_height = t.box_height <= 0;
            let from = if auto_height {
                [0.0, b[1], t.box_width as f32 / 10.0, b[3]]
            } else {
                [0.0, 0.0, t.box_width as f32 / 10.0, t.box_height as f32 / 10.0]
            };
            let r = side_rect(from, (0.5 * size).max(1.0));
            t.box_width = ((r[2] - r[0]) * 10.0).round() as i32;
            if !(auto_height && matches!(n, 5 | 7)) {
                t.box_height = ((r[3] - r[1]) * 10.0).round() as i32;
            }
            let (ax, ay) = anchor_local(&view.layer);
            let dy0 = if auto_height && matches!(n, 5 | 7) {
                0.0
            } else {
                r[1] - from[1]
            };
            layer.transform.anchor = graphics::tenths2((ax - (r[0] - from[0]), ay - dy0));
            Some(layer)
        }
        Content::Text(_) => {
            // 점 텍스트: 기준점을 중심으로 비율.
            let axis = if matches!(n, 5 | 7) { (1.0, 0.0) } else { (0.0, 1.0) };
            let (ax, ay) = anchor_local(&view.layer);
            let from = (handle.0 - ax) * axis.0 + (handle.1 - ay) * axis.1;
            let centre = ((b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0);
            let away = if from.abs() <= 0.5 {
                if (centre.0 - handle.0) * axis.0 + (centre.1 - handle.1) * axis.1 < 0.0 {
                    -1.0
                } else {
                    1.0
                }
            } else {
                from.signum()
            };
            let near = NEAR_ANCHOR / view.to_screen.scale_factor().max(1e-6);
            let reach = if from.abs() < near {
                from.abs() + near
            } else {
                from.abs()
            };
            let travel = dx * axis.0 + dy * axis.1;
            let f = (1.0 + travel * away / reach).max(0.01);
            layer.transform.scale = (view.layer.transform.scale as f32 * f).round() as i32;
            layer.transform.scale_width = (view.layer.transform.scale_width as f32 * f).round() as i32;
            Some(layer)
        }
        Content::Shape(s) => {
            let (w, h) = (s.size.0 as f32 / 10.0, s.size.1 as f32 / 10.0);
            let from = [-w / 2.0, -h / 2.0, w / 2.0, h / 2.0];
            let mut r = side_rect(from, 1.0);
            let (mut fx, mut fy) = ((r[2] - r[0]) / w.max(1e-3), (r[3] - r[1]) / h.max(1e-3));
            if shift && n < 4 {
                // 더 많이 바뀐 축으로 둘 다(맞은편 모서리는 그대로).
                let f = if (fx - 1.0).abs() > (fy - 1.0).abs() { fx } else { fy };
                let f = f.max(1.0 / w.max(1.0)).max(1.0 / h.max(1.0));
                (fx, fy) = (f, f);
                let (nw, nh) = (w * f, h * f);
                r = [
                    if moves.0 { from[2] - nw } else { from[0] },
                    if moves.2 { from[3] - nh } else { from[1] },
                    if moves.0 { from[2] } else { from[0] + nw },
                    if moves.2 { from[3] } else { from[1] + nh },
                ];
            }
            let centre = ((r[0] + r[2]) / 2.0, (r[1] + r[3]) / 2.0);
            if s.shape == ShapeKind::Path {
                for pt in &mut s.points {
                    *pt = graphics::tenths2((pt.0 as f32 / 10.0 * fx, pt.1 as f32 / 10.0 * fy));
                }
            }
            s.size = graphics::tenths2((w * fx, h * fy));
            let (ax, ay) = anchor_local(&view.layer);
            layer.transform.anchor = graphics::tenths2((ax - centre.0, ay - centre.1));
            Some(layer)
        }
    }
}

/// 끌기를 놓았을 때: 새 글자 상자·도형을 만든다.
fn finish(app: &mut KatarinaApp, drag: &Drag, p: Pos2, picture: Rect, views: &[LayerView], actions: &mut Vec<Action>) {
    let _ = views;
    match drag {
        Drag::NewTextBox { start } => {
            if start.distance(p) <= 2.0 {
                return;
            }
            let (into, to_canvas) = target(app, picture);
            let (a, b) = (to_canvas(*start), to_canvas(p));
            let (w, h) = ((a.0 - b.0).abs(), (a.1 - b.1).abs());
            let size = graphics::type_tool_size(app);
            let layer = if w >= 4.0 && h >= 4.0 {
                let mut l = graphics::new_text("", size, (a.0.min(b.0), a.1.min(b.1)));
                if let Content::Text(t) = &mut l.content {
                    t.box_width = (w * 10.0).round() as i32;
                    t.box_height = (h * 10.0).round() as i32;
                }
                l
            } else {
                graphics::new_text("", size, a)
            };
            actions.push(Action::Graphic(GraphicAction::Add {
                layer: Box::new(layer),
                into,
                edit: true,
            }));
        }
        Drag::NewShape { start, kind } => {
            if start.distance(p) <= 2.0 {
                return;
            }
            let (into, to_canvas) = target(app, picture);
            let (a, b) = (to_canvas(*start), to_canvas(p));
            let centre = ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
            let size = ((a.0 - b.0).abs().max(1.0), (a.1 - b.1).abs().max(1.0));
            actions.push(Action::Graphic(GraphicAction::Add {
                layer: Box::new(graphics::new_shape(*kind, size, centre)),
                into,
                edit: false,
            }));
        }
        _ => {}
    }
}

/// 새 레이어를 넣을 클립과 화면 → 그 캔버스 변환.
/// 화면 점 → 캔버스 px.
type ToCanvas = Box<dyn Fn(Pos2) -> (f32, f32)>;

fn target(app: &KatarinaApp, picture: Rect) -> (Option<ClipId>, ToCanvas) {
    if let Some(clip) = graphics::layer_target(app)
        && let Some(inv) = graphics::clip_matrix(app, &clip, picture).and_then(|m| m.inverse())
    {
        return (Some(clip.id), Box::new(move |p: Pos2| inv.apply((p.x, p.y))));
    }
    let (w, h) = app
        .project
        .sequence()
        .map_or((1920, 1080), |s| (s.output().width, s.output().height));
    let (kx, ky) = (
        w as f32 / picture.width().max(1.0),
        h as f32 / picture.height().max(1.0),
    );
    let min = picture.min;
    (None, Box::new(move |p: Pos2| ((p.x - min.x) * kx, (p.y - min.y) * ky)))
}

#[allow(clippy::too_many_arguments)]
fn click(
    app: &mut KatarinaApp,
    views: &[LayerView],
    editing: Option<&LayerView>,
    p: Pos2,
    picture: Rect,
    tool: Tool,
    modifiers: egui::Modifiers,
    actions: &mut Vec<Action>,
) {
    if let Some(v) = editing
        && v.hit(p)
    {
        place_caret(app, v, p, modifiers.shift);
        return;
    }
    match tool {
        Tool::Type | Tool::VerticalType => {
            if let Some(v) = views.iter().find(|v| v.hit(p) && v.is_text()) {
                app.project.select(Some(v.clip));
                app.graphics.clip = Some(v.clip);
                app.graphics.layers = vec![v.index];
                app.graphics.edit = Some(TextEdit {
                    clip: v.clip,
                    uid: v.layer.uid,
                    caret: 0,
                    anchor: 0,
                    started: false,
                });
                place_caret(app, v, p, false);
                return;
            }
            app.graphics.edit = None;
            let (into, to_canvas) = target(app, picture);
            // 세로 문자 도구는 세로 텍스트(끌어도 상자를 만들지 않는다).
            let layer = if tool == Tool::VerticalType {
                graphics::new_vertical_text("", graphics::type_tool_size(app), to_canvas(p))
            } else {
                graphics::new_text("", graphics::type_tool_size(app), to_canvas(p))
            };
            actions.push(Action::Graphic(GraphicAction::Add {
                layer: Box::new(layer),
                into,
                edit: true,
            }));
        }
        Tool::Selection => match views.iter().find(|v| v.hit(p)) {
            Some(v) => {
                app.graphics.edit = None;
                if !app.project.selection().contains(&v.clip) {
                    app.project.select(Some(v.clip));
                }
                let same = app.graphics.clip == Some(v.clip);
                app.graphics.clip = Some(v.clip);
                if modifiers.command {
                    app.graphics.layers.retain(|&i| i != v.index);
                } else if modifiers.shift && same {
                    if let Some(k) = app.graphics.layers.iter().position(|&i| i == v.index) {
                        app.graphics.layers.remove(k);
                    } else {
                        app.graphics.layers.push(v.index);
                    }
                } else {
                    app.graphics.layers = vec![v.index];
                }
            }
            None => {
                app.graphics.edit = None;
                app.graphics.layers.clear();
            }
        },
        Tool::Pen => {
            let (_, to_canvas) = target(app, picture);
            let point = to_canvas(p);
            let close = app.graphics.pen.len() >= 3 && {
                let first = app.graphics.pen[0];
                let (_, back) = target(app, picture);
                let _ = back;
                pen_screen(app, picture, first).distance(p) <= 8.0
            };
            if close {
                close_pen(app, picture, actions);
            } else {
                app.graphics.pen.push(point);
            }
        }
        _ => {}
    }
}

/// 펜 점(캔버스)의 화면 자리.
fn pen_screen(app: &KatarinaApp, picture: Rect, p: (f32, f32)) -> Pos2 {
    if let Some(clip) = graphics::layer_target(app)
        && let Some(m) = graphics::clip_matrix(app, &clip, picture)
    {
        return screen(&m, p);
    }
    let (w, h) = app
        .project
        .sequence()
        .map_or((1920, 1080), |s| (s.output().width, s.output().height));
    pos2(
        picture.min.x + p.0 / w as f32 * picture.width(),
        picture.min.y + p.1 / h as f32 * picture.height(),
    )
}

/// 펜으로 찍은 점을 닫아 패스 도형을 만든다(가운데 = 점들의 무게 중심).
fn close_pen(app: &mut KatarinaApp, picture: Rect, actions: &mut Vec<Action>) {
    let points = std::mem::take(&mut app.graphics.pen);
    if points.len() < 3 {
        return;
    }
    let n = points.len() as f32;
    let centre = (
        points.iter().map(|p| p.0).sum::<f32>() / n,
        points.iter().map(|p| p.1).sum::<f32>() / n,
    );
    let (into, _) = target(app, picture);
    let mut layer = graphics::new_shape(ShapeKind::Path, (1.0, 1.0), centre);
    if let Content::Shape(s) = &mut layer.content {
        s.points = points
            .iter()
            .map(|p| graphics::tenths2((p.0 - centre.0, p.1 - centre.1)))
            .collect();
        let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for p in &points {
            x0 = x0.min(p.0);
            y0 = y0.min(p.1);
            x1 = x1.max(p.0);
            y1 = y1.max(p.1);
        }
        s.size = graphics::tenths2((x1 - x0, y1 - y0));
    }
    actions.push(Action::Graphic(GraphicAction::Add {
        layer: Box::new(layer),
        into,
        edit: false,
    }));
}

fn draw_pen(app: &KatarinaApp, painter: &egui::Painter, picture: Rect, hover: Option<Pos2>) {
    let pts: Vec<Pos2> = app.graphics.pen.iter().map(|p| pen_screen(app, picture, *p)).collect();
    painter.add(Shape::line(pts.clone(), Stroke::new(1.0, theme::accent())));
    if let (Some(last), Some(h)) = (pts.last(), hover) {
        painter.line_segment([*last, h], Stroke::new(1.0, theme::accent().gamma_multiply(0.5)));
    }
    for (i, p) in pts.iter().enumerate() {
        painter.rect_filled(
            Rect::from_center_size(*p, vec2(6.0, 6.0)),
            0.0,
            if i == 0 { theme::accent() } else { Color32::WHITE },
        );
    }
}

fn pen_keys(app: &mut KatarinaApp, ui: &Ui, picture: Rect, actions: &mut Vec<Action>) {
    if app.graphics.pen.is_empty() {
        return;
    }
    if ui.input(|i| i.key_pressed(Key::Escape)) {
        app.graphics.pen.clear();
    } else if ui.input(|i| i.key_pressed(Key::Enter)) {
        close_pen(app, picture, actions);
    }
}

// ---------------------------------------------------------------------------------------- 글자 고치기

/// 고치는 레이어의 배치(레이어 공간).
fn text_layout(v: &LayerView) -> Option<std::sync::Arc<katarina_text::layout::Layout>> {
    katarina_text::draw::text_layout(&katarina_media::graphic::content(&v.layer))
}

fn text_of(v: &LayerView) -> String {
    v.layer.as_text().map(|t| t.text.clone()).unwrap_or_default()
}

/// 화면 점에 커서를 둔다(`extend`면 고른 범위를 넓힌다).
fn place_caret(app: &mut KatarinaApp, v: &LayerView, p: Pos2, extend: bool) {
    let (Some(layout), Some(local), Some(edit)) = (text_layout(v), v.local(p), app.graphics.edit.as_mut()) else {
        return;
    };
    let pos = layout.hit(local.0, local.1);
    edit.caret = pos;
    if !extend {
        edit.anchor = pos;
    }
}

fn caret_rect(app: &KatarinaApp, v: &LayerView) -> Option<Rect> {
    let edit = app.graphics.edit.as_ref()?;
    let layout = text_layout(v)?;
    let (x, line) = layout.caret(edit.caret.min(text_of(v).len()));
    let l = &layout.lines[line];
    let (a, b) = (
        screen(&v.to_screen, (x, l.baseline - l.ascent)),
        screen(&v.to_screen, (x, l.baseline + l.descent)),
    );
    Some(Rect::from_two_pos(a, b).expand2(vec2(0.5, 0.0)))
}

fn draw_caret(app: &KatarinaApp, painter: &egui::Painter, v: &LayerView) {
    let (Some(edit), Some(layout)) = (app.graphics.edit.as_ref(), text_layout(v)) else {
        return;
    };
    let len = text_of(v).len();
    let (a, b) = (edit.anchor.min(len), edit.caret.min(len));
    if a != b {
        for r in layout.selection(a.min(b)..a.max(b)) {
            let q = [(r[0], r[1]), (r[2], r[1]), (r[2], r[3]), (r[0], r[3])].map(|p| screen(&v.to_screen, p));
            painter.add(Shape::convex_polygon(
                q.to_vec(),
                Color32::from_rgba_unmultiplied(80, 140, 255, 90),
                Stroke::NONE,
            ));
        }
    }
    let (x, line) = layout.caret(b);
    let l = &layout.lines[line];
    let top = screen(&v.to_screen, (x, l.baseline - l.ascent));
    let bottom = screen(&v.to_screen, (x, l.baseline + l.descent));
    painter.line_segment([top, bottom], Stroke::new(1.5, Color32::WHITE));
    painter.line_segment(
        [top + vec2(1.0, 0.0), bottom + vec2(1.0, 0.0)],
        Stroke::new(0.5, Color32::BLACK),
    );
    // 입력기로 조합 중인 글자: 커서 자리의 어두운 판 위에 흰 글자와 밑줄.
    let pending = &app.graphics.preedit;
    if !pending.is_empty() {
        let height = (top.distance(bottom) * 0.8).clamp(8.0, 256.0);
        let galley = painter.layout_no_wrap(pending.clone(), egui::FontId::proportional(height), Color32::WHITE);
        let at = pos2(top.x, (top.y + bottom.y) / 2.0 - galley.size().y / 2.0);
        let plate = Rect::from_min_size(at, galley.size()).expand(2.0);
        painter.rect_filled(plate, 2.0, Color32::from_black_alpha(160));
        painter.galley(at, galley.clone(), Color32::WHITE);
        painter.hline(
            at.x..=at.x + galley.size().x,
            at.y + galley.size().y,
            Stroke::new(1.0, Color32::WHITE),
        );
    }
}

/// 앞 글자 경계.
fn prev_char(s: &str, i: usize) -> usize {
    s[..i].char_indices().next_back().map_or(0, |(k, _)| k)
}

fn next_char(s: &str, i: usize) -> usize {
    s[i..].chars().next().map_or(i, |c| i + c.len_utf8())
}

/// 앞 낱말의 시작(빈칸을 건너뛰고, 빈칸이 아닌 것을 건너뛴다).
fn prev_word(s: &str, i: usize) -> usize {
    let chars: Vec<(usize, char)> = s[..i].char_indices().collect();
    let mut k = chars.len();
    while k > 0 && chars[k - 1].1.is_whitespace() {
        k -= 1;
    }
    while k > 0 && !chars[k - 1].1.is_whitespace() {
        k -= 1;
    }
    chars.get(k).map_or(i.min(if k == 0 { 0 } else { i }), |c| c.0)
}

fn next_word(s: &str, i: usize) -> usize {
    let mut k = i;
    let rest: Vec<(usize, char)> = s[i..].char_indices().map(|(o, c)| (i + o, c)).collect();
    let mut j = 0;
    while j < rest.len() && rest[j].1.is_whitespace() {
        j += 1;
    }
    while j < rest.len() && !rest[j].1.is_whitespace() {
        j += 1;
    }
    if let Some(c) = rest.get(j) {
        k = c.0;
    } else {
        k = k.max(s.len());
    }
    k
}

/// 글자 고치기의 키를 받아 글을 바꾼다.
fn keys(app: &mut KatarinaApp, ui: &mut Ui, v: &LayerView, actions: &mut Vec<Action>) {
    let Some(mut edit) = app.graphics.edit.clone() else {
        return;
    };
    // 패널의 입력 칸(글자를 골라 둔 채 글꼴 크기를 치는 등)에 포커스가 있으면 키는 그 칸의 것이다.
    if ui.ctx().memory(|m| m.focused().is_some()) {
        return;
    }
    let original = text_of(v);
    let mut text = original.clone();
    let clamp = |s: &str, i: usize| {
        let mut i = i.min(s.len());
        while !s.is_char_boundary(i) {
            i -= 1;
        }
        i
    };
    edit.caret = clamp(&text, edit.caret);
    edit.anchor = clamp(&text, edit.anchor);
    let layout = text_layout(v);
    let mut end = false;
    let events = ui.input_mut(|i| {
        let taken: Vec<Event> = i
            .events
            .iter()
            .filter(|e| {
                matches!(
                    e,
                    Event::Text(_) | Event::Ime(_) | Event::Copy | Event::Cut | Event::Paste(_)
                ) || matches!(e, Event::Key { pressed: true, key, .. } if matches!(key,
                    Key::Backspace | Key::Delete | Key::Enter | Key::ArrowLeft | Key::ArrowRight | Key::ArrowUp
                    | Key::ArrowDown | Key::Home | Key::End | Key::Escape | Key::A))
            })
            .cloned()
            .collect();
        i.events.retain(|e| !taken.contains(e));
        taken
    });
    let replace = |text: &mut String, edit: &mut TextEdit, with: &str| {
        let (a, b) = (edit.anchor.min(edit.caret), edit.anchor.max(edit.caret));
        let clean: String = with.chars().filter(|c| *c == '\n' || !c.is_control()).collect();
        text.replace_range(a..b, &clean);
        edit.caret = a + clean.len();
        edit.anchor = edit.caret;
    };
    for event in events {
        match event {
            Event::Text(t) => replace(&mut text, &mut edit, &t),
            Event::Paste(t) => replace(&mut text, &mut edit, &t),
            Event::Ime(egui::ImeEvent::Commit(t)) => {
                replace(&mut text, &mut edit, &t);
                app.graphics.preedit.clear();
            }
            Event::Ime(egui::ImeEvent::Preedit { text: t, .. }) => app.graphics.preedit = t,
            Event::Copy | Event::Cut => {
                let (a, b) = (edit.anchor.min(edit.caret), edit.anchor.max(edit.caret));
                if a < b {
                    ui.ctx().copy_text(text[a..b].to_string());
                    if matches!(event, Event::Cut) {
                        replace(&mut text, &mut edit, "");
                    }
                }
            }
            Event::Key { key, modifiers, .. } => {
                let has_range = edit.anchor != edit.caret;
                let line_bounds = |pos: usize| {
                    layout
                        .as_ref()
                        .map(|l| {
                            let line = &l.lines[l.line_of(pos)];
                            (line.range.start, line.range.end)
                        })
                        .unwrap_or((0, text.len()))
                };
                match key {
                    Key::Escape => end = true,
                    Key::Enter => replace(&mut text, &mut edit, "\n"),
                    Key::A if modifiers.command => {
                        edit.anchor = 0;
                        edit.caret = text.len();
                    }
                    Key::A => {}
                    Key::Backspace => {
                        if !has_range {
                            edit.anchor = if modifiers.alt || modifiers.command {
                                prev_word(&text, edit.caret)
                            } else {
                                prev_char(&text, edit.caret)
                            };
                        }
                        replace(&mut text, &mut edit, "");
                    }
                    Key::Delete => {
                        if !has_range {
                            edit.anchor = next_char(&text, edit.caret);
                        }
                        replace(&mut text, &mut edit, "");
                    }
                    Key::ArrowLeft | Key::ArrowRight | Key::Home | Key::End => {
                        let left = matches!(key, Key::ArrowLeft | Key::Home);
                        let to = if has_range && !modifiers.shift && matches!(key, Key::ArrowLeft | Key::ArrowRight) {
                            if left {
                                edit.anchor.min(edit.caret)
                            } else {
                                edit.anchor.max(edit.caret)
                            }
                        } else if modifiers.command || matches!(key, Key::Home | Key::End) {
                            let (s, e) = line_bounds(edit.caret);
                            if left { s } else { e }
                        } else if modifiers.alt {
                            if left {
                                prev_word(&text, edit.caret)
                            } else {
                                next_word(&text, edit.caret)
                            }
                        } else if left {
                            prev_char(&text, edit.caret)
                        } else {
                            next_char(&text, edit.caret)
                        };
                        edit.caret = to;
                        if !modifiers.shift {
                            edit.anchor = to;
                        }
                    }
                    Key::ArrowUp | Key::ArrowDown => {
                        let up = key == Key::ArrowUp;
                        let to = layout.as_ref().map_or(edit.caret, |l| {
                            let (x, line) = l.caret(edit.caret);
                            match if up {
                                line.checked_sub(1)
                            } else {
                                Some(line + 1).filter(|n| *n < l.lines.len())
                            } {
                                Some(n) => l.hit(x, l.lines[n].baseline),
                                None if up => 0,
                                None => text.len(),
                            }
                        });
                        edit.caret = to;
                        if !modifiers.shift {
                            edit.anchor = to;
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
    if end {
        // 조합 중인 글자는 넣고 끝낸다.
        let pending = std::mem::take(&mut app.graphics.preedit);
        if !pending.is_empty() {
            replace(&mut text, &mut edit, &pending);
        }
    }
    if text != original
        && let Some(stored) = app
            .project
            .sequence()
            .and_then(|s| s.clip(v.clip))
            .and_then(|(_, c)| c.graphic.as_ref()?.layers.get(v.index).cloned())
    {
        // 글자별 스타일이 따라오고, 글에 키프레임이 있으면 재생 헤드 자리의 키프레임이 바뀐다.
        actions.push(Action::Graphic(GraphicAction::Set {
            clip: v.clip,
            layers: vec![(v.index, stored.with_text(&text, v.time))],
            edit: GraphicEdit::Text,
            dragging: edit.started,
            at: None,
        }));
        edit.started = true;
    }
    app.graphics.edit = if end { None } else { Some(edit) };
}
