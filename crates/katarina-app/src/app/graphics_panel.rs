//! 기본 그래픽 패널의 편집(FilmCraft `crates/ui-egui/src/panels/graphics/properties.rs`와 같다). 속성 패널도 그래픽
//! 클립을 고르면 이것을 보인다.
//!
//! ```text
//! ■ 그래픽 이름
//! ▾ 레이어      [T] [□] [○]   [↑] [↓] [휴지통]
//!    T 제목                          👁
//!    ◆ 모양 01                       👁
//! ▾ 정렬 및 변형  (정렬 단추 여섯, 분포 둘) 위치·기준점·배율·회전·불투명도
//! ▾ 텍스트       글·글꼴·스타일·크기·정렬·자간·행간·기준선 이동·상자·스타일 단추·OpenType
//! ▾ 모양         칠·선·선 2·배경·그림자
//! ```
//!
//! 값을 끄는 동안의 변경은 작업 내역 한 단계다. 레이어를 고르지 않으면 레이어 목록 아래에 안내만 보인다.

use eframe::egui::{self, Color32, DragValue, Rect, RichText, Sense, Stroke, Ui, pos2, vec2};
use katarina_core::graphic::{Caps, Content, FillKind, GraphicEdit, ShapeKind, StrokeKind, StrokeStyle, TextAlign};
use katarina_core::{ClipId, EditCommand, GraphicLayer};

use super::graphics::{self, GraphicAction};
use super::{Action, KatarinaApp};
use crate::menu::{Edge, NewLayer, Spread};
use crate::theme;

const LABEL_X: f32 = 18.0;
const CONTROL_X: f32 = 130.0;
const SELECTED_ROW: Color32 = Color32::from_rgb(0x2e, 0x3d, 0x55);
const ACTIVE: Color32 = Color32::from_rgb(0x4b, 0x4b, 0x4b);

/// 기본 그래픽 패널(속성 패널도 그래픽 클립이면 이것).
pub(super) fn show(app: &mut KatarinaApp, ui: &mut Ui, actions: &mut Vec<Action>) {
    graphics::settle(app);
    let Some((clip, locked)) = graphics::selected_graphic(app) else {
        let rect = ui.max_rect();
        ui.painter().text(
            rect.center() - vec2(0.0, 10.0),
            egui::Align2::CENTER_CENTER,
            "그래픽 클립을 선택하거나 프로그램 모니터에서 문자 도구(T) 사용",
            theme::ui(12.0),
            theme::TEXT_FAINT,
        );
        let button = Rect::from_center_size(rect.center() + vec2(0.0, 30.0), vec2(150.0, 26.0));
        let enabled = app.project.sequence().is_some();
        if ui.put(button, egui::Button::new("새 그래픽 만들기")).clicked()
            && enabled
            && let Some(action) = graphics::menu_new(app, NewLayer::Text)
        {
            actions.push(action);
        }
        return;
    };
    let Some(graphic) = clip.graphic.clone() else { return };
    let rect = ui.max_rect().shrink2(vec2(12.0, 6.0));
    let mut ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    // 머리: 라벨 색과 클립 이름.
    let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::hover());
    ui.painter().rect_filled(
        Rect::from_center_size(pos2(head.left() + 8.0, head.center().y), vec2(12.0, 12.0)),
        2.0,
        theme::LABEL_GRAPHIC,
    );
    ui.painter().text(
        pos2(head.left() + 22.0, head.center().y),
        egui::Align2::LEFT_CENTER,
        graphic.clip_name(),
        theme::semibold(12.5),
        theme::TEXT,
    );
    let selected = graphics::selected_layers(app, clip.id);
    ui.add_enabled_ui(!locked, |ui| {
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            layers(app, ui, &clip, &graphic, &selected, actions);
            let Some(&index) = selected.first() else {
                ui.add_space(6.0);
                ui.label(RichText::new("속성을 편집할 레이어를 선택하세요.").color(theme::TEXT_FAINT));
                return;
            };
            let Some(layer) = graphic.layers.get(index).cloned() else {
                return;
            };
            let mut editor = Editor {
                key: String::from("panel"),
                clip: clip.id,
                index,
                canvas: (graphic.width, graphic.height),
                before: layer.clone(),
                layer,
                dragging: false,
                actions,
            };
            editor.align_and_transform(app, ui);
            if editor.layer.as_text().is_some() {
                editor.text(ui);
            }
            if editor.layer.as_shape().is_some() {
                editor.shape(ui);
            }
            editor.appearance(ui);
            editor.finish();
            ui.add_space(20.0);
        });
    });
}

/// 섹션 머리(30점, 누르면 펼치거나 접는다). 펼쳐져 있으면 참.
fn section(ui: &mut Ui, key: &str, name: &str) -> bool {
    let key = egui::Id::unique(("gfx-section", key));
    let mut open = ui.data(|d| d.get_temp::<bool>(key)).unwrap_or(true);
    ui.add_space(4.0);
    let (r, response) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::click());
    let enabled = ui.is_enabled();
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, enabled, open, name));
    let painter = ui.painter();
    painter.hline(r.x_range(), r.top(), Stroke::new(1.0, theme::SEPARATOR));
    let c = pos2(r.left() + 6.0, r.center().y);
    let points = if open {
        vec![c + vec2(-4.0, -2.0), c + vec2(4.0, -2.0), c + vec2(0.0, 3.0)]
    } else {
        vec![c + vec2(-2.0, -4.0), c + vec2(3.0, 0.0), c + vec2(-2.0, 4.0)]
    };
    painter.add(egui::Shape::convex_polygon(points, theme::TEXT_DIM, Stroke::NONE));
    painter.text(
        pos2(r.left() + 18.0, r.center().y),
        egui::Align2::LEFT_CENTER,
        name,
        theme::semibold(13.0),
        theme::TEXT,
    );
    if response.clicked() {
        open = !open;
        ui.data_mut(|d| d.insert_temp(key, open));
    }
    open
}

/// 속성 한 줄: 왼쪽에 이름, 130점부터 입력.
fn row<R>(ui: &mut Ui, label: &str, add: impl FnOnce(&mut Ui) -> R) -> R {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::hover());
    ui.painter().text(
        pos2(r.left() + LABEL_X, r.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        theme::ui(12.0),
        theme::TEXT_DIM,
    );
    let controls = Rect::from_min_max(
        pos2(r.left() + CONTROL_X, r.top() + 3.0),
        pos2(r.right() - 6.0, r.bottom() - 3.0),
    );
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(controls)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    add(&mut child)
}

/// 단추에 그리는 것: 글자나 코드로 그린 그림.
#[derive(Clone, Copy)]
enum Glyph {
    Text(&'static str),
    Align(Edge),
    Spread(Spread),
    TextAlign(TextAlign),
    Rect,
    Ellipse,
    Up,
    Down,
    Trash,
    Italic,
    Strike,
}

fn paint_glyph(painter: &egui::Painter, r: Rect, glyph: Glyph) {
    let c = r.center();
    let stroke = Stroke::new(1.2, theme::TEXT);
    let bar = |x0: f32, y0: f32, x1: f32, y1: f32| {
        painter.rect_filled(
            Rect::from_min_max(pos2(c.x + x0, c.y + y0), pos2(c.x + x1, c.y + y1)),
            0.0,
            theme::TEXT,
        )
    };
    let line = |a: (f32, f32), b: (f32, f32)| painter.line_segment([c + vec2(a.0, a.1), c + vec2(b.0, b.1)], stroke);
    match glyph {
        Glyph::Text(t) => {
            painter.text(c, egui::Align2::CENTER_CENTER, t, theme::semibold(12.0), theme::TEXT);
        }
        // 가장자리 선과 그쪽에 붙은 막대 둘.
        Glyph::Align(edge) => match edge {
            Edge::Left => {
                line((-7.0, -7.0), (-7.0, 7.0));
                bar(-6.0, -5.0, 4.0, -1.5);
                bar(-6.0, 1.5, 0.0, 5.0);
            }
            Edge::HCenter => {
                line((0.0, -7.0), (0.0, 7.0));
                bar(-5.0, -5.0, 5.0, -1.5);
                bar(-3.0, 1.5, 3.0, 5.0);
            }
            Edge::Right => {
                line((7.0, -7.0), (7.0, 7.0));
                bar(-4.0, -5.0, 6.0, -1.5);
                bar(0.0, 1.5, 6.0, 5.0);
            }
            Edge::Top => {
                line((-7.0, -7.0), (7.0, -7.0));
                bar(-5.0, -6.0, -1.5, 4.0);
                bar(1.5, -6.0, 5.0, 0.0);
            }
            Edge::VCenter => {
                line((-7.0, 0.0), (7.0, 0.0));
                bar(-5.0, -5.0, -1.5, 5.0);
                bar(1.5, -3.0, 5.0, 3.0);
            }
            Edge::Bottom => {
                line((-7.0, 7.0), (7.0, 7.0));
                bar(-5.0, -4.0, -1.5, 6.0);
                bar(1.5, 0.0, 5.0, 6.0);
            }
        },
        Glyph::Spread(how) => {
            for k in [-5.0, 0.0, 5.0] {
                if matches!(how, Spread::Horizontal | Spread::HorizontalSpace) {
                    bar(k - 1.0, -5.0, k + 1.0, 5.0);
                } else {
                    bar(-5.0, k - 1.0, 5.0, k + 1.0);
                }
            }
        }
        // 줄 셋: 정렬에 따라 가운데 짧은 줄의 자리.
        Glyph::TextAlign(align) => {
            for (k, y) in [-4.0f32, 0.0, 4.0].into_iter().enumerate() {
                let short = k == 1;
                let (x0, x1) = match (align, short) {
                    (_, false) | (TextAlign::Justify, _) => (-6.0, 6.0),
                    (TextAlign::Left, true) => (-6.0, 2.0),
                    (TextAlign::Center, true) => (-4.0, 4.0),
                    (TextAlign::Right, true) => (-2.0, 6.0),
                };
                line((x0, y), (x1, y));
            }
        }
        Glyph::Rect => {
            painter.rect_stroke(
                Rect::from_center_size(c, vec2(12.0, 9.0)),
                0.0,
                stroke,
                egui::StrokeKind::Middle,
            );
        }
        Glyph::Ellipse => {
            painter.add(egui::Shape::ellipse_stroke(c, vec2(6.0, 5.0), stroke));
        }
        Glyph::Up | Glyph::Down => {
            let d = if matches!(glyph, Glyph::Up) { 1.0 } else { -1.0 };
            line((0.0, -5.0 * d), (0.0, 5.0 * d));
            line((-4.0, -d), (0.0, -5.0 * d));
            line((4.0, -d), (0.0, -5.0 * d));
        }
        Glyph::Trash => {
            line((-5.0, -4.0), (5.0, -4.0));
            line((-2.0, -6.0), (2.0, -6.0));
            painter.add(egui::Shape::closed_line(
                vec![
                    c + vec2(-4.0, -3.0),
                    c + vec2(4.0, -3.0),
                    c + vec2(3.0, 6.0),
                    c + vec2(-3.0, 6.0),
                ],
                stroke,
            ));
        }
        Glyph::Italic => {
            painter.text(c, egui::Align2::CENTER_CENTER, "T", theme::semibold(13.0), theme::TEXT);
            painter.line_segment(
                [c + vec2(-3.0, 6.0), c + vec2(3.0, -6.0)],
                Stroke::new(1.0, theme::TEXT_FAINT),
            );
        }
        Glyph::Strike => {
            painter.text(c, egui::Align2::CENTER_CENTER, "S", theme::semibold(12.0), theme::TEXT);
            line((-5.0, 0.5), (5.0, 0.5));
        }
    }
}

/// 작은 단추.
fn tool_button(ui: &mut Ui, glyph: Glyph, tip: &str, active: bool, size: egui::Vec2) -> egui::Response {
    let (r, response) = ui.allocate_exact_size(size, Sense::click());
    let enabled = ui.is_enabled();
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, enabled, active, tip));
    if active {
        ui.painter().rect_filled(r, 3.0, ACTIVE);
    } else if response.hovered() {
        ui.painter().rect_filled(r, 3.0, theme::HOVER);
    }
    paint_glyph(ui.painter(), r, glyph);
    response.on_hover_text(tip)
}

/// 레이어 목록과 도구 막대.
fn layers(
    app: &mut KatarinaApp,
    ui: &mut Ui,
    clip: &katarina_core::Clip,
    graphic: &katarina_core::Graphic,
    selected: &[usize],
    actions: &mut Vec<Action>,
) {
    if !section(ui, "레이어", "레이어") {
        return;
    }
    let centre = (graphic.width as f32 / 2.0, graphic.height as f32 / 2.0);
    ui.horizontal(|ui| {
        ui.add_space(14.0);
        let mut add = |layer: GraphicLayer| {
            actions.push(Action::Graphic(GraphicAction::Add {
                layer: Box::new(layer),
                into: Some(clip.id),
                edit: false,
            }))
        };
        if tool_button(ui, Glyph::Text("T"), "새 텍스트 레이어", false, vec2(26.0, 22.0)).clicked() {
            add(graphics::new_text("새 텍스트", 100.0, centre));
        }
        if tool_button(ui, Glyph::Rect, "새 사각형", false, vec2(26.0, 22.0)).clicked() {
            add(graphics::new_shape(ShapeKind::Rectangle, (400.0, 200.0), centre));
        }
        if tool_button(ui, Glyph::Ellipse, "새 타원", false, vec2(26.0, 22.0)).clicked() {
            add(graphics::new_shape(ShapeKind::Ellipse, (200.0, 200.0), centre));
        }
        if let Some(&i) = selected.first() {
            ui.add_space(8.0);
            let n = graphic.layers.len();
            if tool_button(ui, Glyph::Up, "앞으로 가져오기", false, vec2(26.0, 22.0)).clicked() && i + 1 < n {
                app.graphics.layers = vec![i + 1];
                actions.push(Action::Edit(Box::new(EditCommand::MoveGraphicLayer {
                    clip: clip.id,
                    from: i,
                    to: i + 1,
                })));
            }
            if tool_button(ui, Glyph::Down, "뒤로 보내기", false, vec2(26.0, 22.0)).clicked() && i > 0 {
                app.graphics.layers = vec![i - 1];
                actions.push(Action::Edit(Box::new(EditCommand::MoveGraphicLayer {
                    clip: clip.id,
                    from: i,
                    to: i - 1,
                })));
            }
            if tool_button(ui, Glyph::Trash, "레이어 삭제", false, vec2(24.0, 22.0)).clicked() {
                app.graphics.layers.clear();
                app.graphics.edit = None;
                actions.push(Action::Edit(Box::new(EditCommand::RemoveGraphicLayer {
                    clip: clip.id,
                    index: i,
                })));
            }
        }
    });
    // 앞 레이어부터.
    for (index, layer) in graphic.layers.iter().enumerate().rev() {
        let (r, response) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::click());
        let name = layer.display_name(index);
        let is_selected = selected.contains(&index);
        let enabled = ui.is_enabled();
        response.widget_info(|| egui::WidgetInfo::selected(egui::Role::ListItem, enabled, is_selected, &name));
        if is_selected {
            ui.painter().rect_filled(r, 2.0, SELECTED_ROW);
        } else if response.hovered() {
            ui.painter().rect_filled(r, 2.0, theme::HOVER);
        }
        let at = pos2(r.left() + 22.0, r.center().y);
        if layer.as_text().is_some() {
            ui.painter().text(
                at,
                egui::Align2::CENTER_CENTER,
                "T",
                theme::semibold(12.0),
                theme::TEXT_DIM,
            );
        } else {
            ui.painter().add(egui::Shape::convex_polygon(
                vec![
                    at + vec2(0.0, -5.0),
                    at + vec2(5.0, 0.0),
                    at + vec2(0.0, 5.0),
                    at + vec2(-5.0, 0.0),
                ],
                theme::TEXT_DIM,
                Stroke::NONE,
            ));
        }
        ui.painter().text(
            pos2(r.left() + 38.0, r.center().y),
            egui::Align2::LEFT_CENTER,
            &name,
            theme::ui(12.0),
            if layer.enabled { theme::TEXT } else { theme::TEXT_FAINT },
        );
        let eye_rect = Rect::from_center_size(pos2(r.right() - 14.0, r.center().y), vec2(16.0, 16.0));
        let eye = ui.interact(eye_rect, egui::Id::unique(("gfx-eye", clip.id, index)), Sense::click());
        eye.widget_info(|| {
            egui::WidgetInfo::selected(egui::Role::CheckBox, enabled, layer.enabled, format!("{name} 보이기"))
        });
        crate::icons::paint(
            ui.painter(),
            eye_rect,
            if layer.enabled {
                crate::icons::Icon::Eye
            } else {
                crate::icons::Icon::EyeOff
            },
            theme::TEXT_DIM,
        );
        if eye.clicked() {
            let mut l = layer.clone();
            l.enabled = !l.enabled;
            actions.push(Action::Graphic(GraphicAction::Set {
                clip: clip.id,
                layers: vec![(index, l)],
                edit: GraphicEdit::Property,
                dragging: false,
            }));
        } else if response.clicked() {
            app.graphics.clip = Some(clip.id);
            app.graphics.layers = vec![index];
            if app.graphics.edit.as_ref().is_some_and(|e| e.uid != layer.uid) {
                app.graphics.edit = None;
            }
        }
    }
}

/// 고른 레이어 하나의 속성 편집.
struct Editor<'a> {
    /// 섹션을 펼친 상태의 열쇠 앞(패널마다·레이어마다 따로).
    key: String,
    clip: ClipId,
    index: usize,
    canvas: (u32, u32),
    before: GraphicLayer,
    layer: GraphicLayer,
    /// 끄는 중인 값이 있다(앞 변경에 합친다).
    dragging: bool,
    actions: &'a mut Vec<Action>,
}

fn t(v: i32) -> f64 {
    f64::from(v) / 10.0
}

fn back(v: f64) -> i32 {
    (v * 10.0).round() as i32
}

impl Editor<'_> {
    /// 끌거나 입력하는 숫자(0.1 단위 값).
    #[allow(clippy::too_many_arguments)]
    fn number(
        &mut self,
        ui: &mut Ui,
        value: &mut i32,
        speed: f64,
        range: (f64, f64),
        decimals: usize,
        suffix: &str,
        label: &str,
    ) {
        let mut v = t(*value);
        let response = ui.add(
            DragValue::new(&mut v)
                .speed(speed)
                .range(range.0..=range.1)
                .fixed_decimals(decimals)
                .suffix(suffix),
        );
        let enabled = ui.is_enabled();
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::SpinButton, enabled, label));
        if response.drag_started() {
            self.actions.push(Action::EffectsDragStarted);
        }
        if response.changed() {
            *value = back(v);
            self.dragging |= response.dragged();
        }
    }

    fn colour(&mut self, ui: &mut Ui, value: &mut [u8; 4], alpha: bool, label: &str) {
        let response = if alpha {
            let mut c = Color32::from_rgba_unmultiplied(value[0], value[1], value[2], value[3]);
            let r = egui::color_picker::color_edit_button_srgba(ui, &mut c, egui::color_picker::Alpha::OnlyBlend);
            *value = c.to_srgba_unmultiplied();
            r
        } else {
            let mut rgb = [value[0], value[1], value[2]];
            let r = egui::color_picker::color_edit_button_srgb(ui, &mut rgb);
            value[..3].copy_from_slice(&rgb);
            r
        };
        let enabled = ui.is_enabled();
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ColorWell, enabled, label));
    }

    fn check(ui: &mut Ui, value: &mut bool, label: &str) {
        let response = ui.checkbox(value, "");
        let enabled = ui.is_enabled();
        let on = *value;
        response.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, enabled, on, label));
    }

    fn choice<T: Copy + PartialEq>(ui: &mut Ui, value: &mut T, options: &[(T, &str)], width: f32, label: &str) {
        let current = options.iter().find(|o| o.0 == *value).map_or("", |o| o.1);
        let response = egui::ComboBox::from_id_salt(("gfx-choice", label))
            .width(width)
            .selected_text(current)
            .show_ui(ui, |ui| {
                theme::menu_style(ui.style_mut());
                for (v, name) in options {
                    ui.selectable_value(value, *v, *name);
                }
            });
        let enabled = ui.is_enabled();
        response
            .response
            .widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, enabled, label));
    }

    fn align_and_transform(&mut self, app: &KatarinaApp, ui: &mut Ui) {
        if !section(ui, &format!("{}-transform", self.key), "정렬 및 변형") {
            return;
        }
        ui.horizontal(|ui| {
            ui.add_space(14.0);
            for (edge, tip) in [
                (Edge::Left, "왼쪽 정렬"),
                (Edge::HCenter, "가로 가운데 정렬"),
                (Edge::Right, "오른쪽 정렬"),
                (Edge::Top, "위쪽 정렬"),
                (Edge::VCenter, "세로 가운데 정렬"),
                (Edge::Bottom, "아래쪽 정렬"),
            ] {
                if tool_button(ui, Glyph::Align(edge), tip, false, vec2(24.0, 22.0)).clicked()
                    && let Some(action) = graphics::align(app, edge, false)
                {
                    self.actions.push(action);
                }
            }
            ui.add_space(6.0);
            for (how, tip) in [(Spread::Horizontal, "가로 분포"), (Spread::Vertical, "세로 분포")] {
                if tool_button(ui, Glyph::Spread(how), tip, false, vec2(24.0, 22.0)).clicked()
                    && let Some(action) = graphics::distribute(app, how, true)
                {
                    self.actions.push(action);
                }
            }
        });
        let canvas = self.canvas;
        let mut pos = self
            .layer
            .transform
            .position
            .unwrap_or(((canvas.0 * 5) as i32, (canvas.1 * 5) as i32));
        let before = pos;
        let mut anchor = self.layer.transform.anchor;
        let (mut scale, mut rotation, mut opacity) = (
            self.layer.transform.scale,
            self.layer.transform.rotation,
            self.layer.transform.opacity,
        );
        row(ui, "위치", |ui| {
            self.number(ui, &mut pos.0, 1.0, (-100_000.0, 100_000.0), 1, " X", "위치 X");
            ui.add_space(10.0);
            self.number(ui, &mut pos.1, 1.0, (-100_000.0, 100_000.0), 1, " Y", "위치 Y");
        });
        row(ui, "기준점", |ui| {
            self.number(ui, &mut anchor.0, 1.0, (-100_000.0, 100_000.0), 1, " X", "기준점 X");
            ui.add_space(10.0);
            self.number(ui, &mut anchor.1, 1.0, (-100_000.0, 100_000.0), 1, " Y", "기준점 Y");
        });
        row(ui, "배율", |ui| {
            self.number(ui, &mut scale, 0.5, (0.0, 100_000.0), 0, " %", "배율")
        });
        row(ui, "회전", |ui| {
            self.number(ui, &mut rotation, 0.5, (-36_000.0, 36_000.0), 1, " °", "회전")
        });
        row(ui, "불투명도", |ui| {
            self.number(ui, &mut opacity, 0.5, (0.0, 100.0), 0, " %", "불투명도")
        });
        if pos != before {
            self.layer.transform.position = Some(pos);
        }
        let tr = &mut self.layer.transform;
        if scale != tr.scale {
            // 균일 비율이면 너비 비율도 같이(FilmCraft는 균일 비율을 여기서 보이지 않는다).
            if tr.uniform_scale {
                tr.scale_width = scale;
            }
            tr.scale = scale;
        }
        tr.anchor = anchor;
        tr.rotation = rotation;
        tr.opacity = opacity;
    }

    fn text(&mut self, ui: &mut Ui) {
        if !section(ui, &format!("{}-text", self.key), "텍스트") {
            return;
        }
        let Content::Text(mut text) = self.layer.content.clone() else {
            return;
        };
        ui.horizontal(|ui| {
            ui.add_space(LABEL_X);
            let mut body = text.text.clone();
            let response = ui.add(
                egui::TextEdit::multiline(&mut body)
                    .desired_rows(2)
                    .desired_width(ui.available_width() - 6.0),
            );
            let enabled = ui.is_enabled();
            response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::MultilineTextInput, enabled, "소스 텍스트"));
            if response.changed() {
                text.text = body;
            }
        });
        row(ui, "글꼴", |ui| {
            let response = egui::ComboBox::from_id_salt("gfx-font")
                .width(170.0)
                .height(400.0)
                .selected_text(&text.font)
                .show_ui(ui, |ui| {
                    theme::menu_style(ui.style_mut());
                    for (family, _) in katarina_text::fonts::families() {
                        let chosen = family.eq_ignore_ascii_case(&text.font);
                        if ui.selectable_label(chosen, &family).clicked() {
                            text.font = family;
                        }
                    }
                });
            let enabled = ui.is_enabled();
            response
                .response
                .widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, enabled, "글꼴"));
        });
        row(ui, "글꼴 스타일", |ui| {
            let response = egui::ComboBox::from_id_salt("gfx-font-style")
                .width(170.0)
                .selected_text(&text.font_style)
                .show_ui(ui, |ui| {
                    theme::menu_style(ui.style_mut());
                    for style in katarina_text::fonts::style_choices(&text.font) {
                        let chosen = style == text.font_style;
                        if ui.selectable_label(chosen, &style).clicked() {
                            text.font_style = style;
                        }
                    }
                });
            let enabled = ui.is_enabled();
            response
                .response
                .widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, enabled, "글꼴 스타일"));
        });
        row(ui, "글꼴 크기", |ui| {
            self.number(ui, &mut text.size, 0.5, (1.0, 2000.0), 0, "", "글꼴 크기")
        });
        row(ui, "정렬", |ui| {
            for (align, tip) in [
                (TextAlign::Left, "텍스트 왼쪽 정렬"),
                (TextAlign::Center, "텍스트 가운데 정렬"),
                (TextAlign::Right, "텍스트 오른쪽 정렬"),
                (TextAlign::Justify, "양쪽 정렬"),
            ] {
                if tool_button(ui, Glyph::TextAlign(align), tip, text.align == align, vec2(24.0, 22.0)).clicked() {
                    text.align = align;
                }
            }
        });
        row(ui, "자간", |ui| {
            self.number(ui, &mut text.tracking, 1.0, (-1000.0, 10_000.0), 0, "", "자간")
        });
        row(ui, "행간", |ui| {
            self.number(ui, &mut text.leading, 0.5, (-5000.0, 5000.0), 0, "", "행간")
        });
        row(ui, "기준선 이동", |ui| {
            self.number(
                ui,
                &mut text.baseline_shift,
                0.5,
                (-5000.0, 5000.0),
                0,
                "",
                "기준선 이동",
            )
        });
        row(ui, "텍스트 상자 너비", |ui| {
            self.number(
                ui,
                &mut text.box_width,
                2.0,
                (0.0, 100_000.0),
                0,
                "",
                "텍스트 상자 너비",
            )
        });
        row(ui, "텍스트 상자 높이", |ui| {
            self.number(
                ui,
                &mut text.box_height,
                2.0,
                (0.0, 100_000.0),
                0,
                "",
                "텍스트 상자 높이",
            )
        });
        row(ui, "스타일", |ui| {
            if tool_button(ui, Glyph::Text("T"), "가짜 굵게", text.faux_bold, vec2(26.0, 22.0)).clicked() {
                text.faux_bold = !text.faux_bold;
            }
            if tool_button(ui, Glyph::Italic, "가짜 기울임꼴", text.faux_italic, vec2(26.0, 22.0)).clicked() {
                text.faux_italic = !text.faux_italic;
            }
            for (caps, glyph, tip) in [(Caps::All, "TT", "모두 대문자"), (Caps::Small, "Tt", "작은 대문자")] {
                if tool_button(ui, Glyph::Text(glyph), tip, text.caps == caps, vec2(26.0, 22.0)).clicked() {
                    text.caps = if text.caps == caps { Caps::Normal } else { caps };
                }
            }
            if tool_button(ui, Glyph::Text("U"), "밑줄", text.underline, vec2(26.0, 22.0)).clicked() {
                text.underline = !text.underline;
            }
            if tool_button(ui, Glyph::Strike, "취소선", text.strikethrough, vec2(26.0, 22.0)).clicked() {
                text.strikethrough = !text.strikethrough;
            }
        });
        row(ui, "OpenType", |ui| {
            ui.checkbox(&mut text.kerning, "커닝");
            ui.checkbox(&mut text.ligatures, "합자");
        });
        self.layer.content = Content::Text(text);
    }

    fn shape(&mut self, ui: &mut Ui) {
        if !section(ui, &format!("{}-shape", self.key), "모양") {
            return;
        }
        let Content::Shape(mut shape) = self.layer.content.clone() else {
            return;
        };
        row(ui, "모양", |ui| {
            Self::choice(
                ui,
                &mut shape.shape,
                &[
                    (ShapeKind::Rectangle, "사각형"),
                    (ShapeKind::Ellipse, "타원"),
                    (ShapeKind::Polygon, "다각형"),
                    (ShapeKind::Path, "패스"),
                ],
                120.0,
                "모양 종류",
            )
        });
        row(ui, "크기", |ui| {
            self.number(ui, &mut shape.size.0, 1.0, (0.0, 100_000.0), 1, " X", "크기 X");
            ui.add_space(10.0);
            self.number(ui, &mut shape.size.1, 1.0, (0.0, 100_000.0), 1, " Y", "크기 Y");
        });
        row(ui, "모서리 반경", |ui| {
            self.number(ui, &mut shape.corner_radius, 0.5, (0.0, 10_000.0), 1, "", "모서리 반경")
        });
        row(ui, "다각형 변 수", |ui| {
            self.number(ui, &mut shape.sides, 0.05, (3.0, 64.0), 0, "", "다각형 변 수")
        });
        self.layer.content = Content::Shape(shape);
    }

    fn stroke_row(&mut self, ui: &mut Ui, label: &str, stroke: &mut StrokeStyle) {
        row(ui, label, |ui| {
            Self::check(ui, &mut stroke.on, label);
            self.colour(ui, &mut stroke.color, false, &format!("{label} 색상"));
            self.number(
                ui,
                &mut stroke.width,
                0.2,
                (0.0, 1000.0),
                1,
                "",
                &format!("{label} 너비"),
            );
            Self::choice(
                ui,
                &mut stroke.kind,
                &[
                    (StrokeKind::Outer, "바깥쪽"),
                    (StrokeKind::Center, "중앙"),
                    (StrokeKind::Inner, "안쪽"),
                ],
                70.0,
                &format!("{label} 유형"),
            );
        });
    }

    fn appearance(&mut self, ui: &mut Ui) {
        if !section(ui, &format!("{}-look", self.key), "모양") {
            return;
        }
        let mut look = self.layer.look.clone();
        row(ui, "칠", |ui| {
            Self::check(ui, &mut look.fill, "칠");
            self.colour(ui, &mut look.fill_color, false, "채우기 색상");
            if look.fill {
                Self::choice(
                    ui,
                    &mut look.fill_kind,
                    &[
                        (FillKind::Solid, "단색"),
                        (FillKind::LinearGradient, "선형 그레이디언트"),
                    ],
                    130.0,
                    "채우기 유형",
                );
            }
        });
        if look.fill && look.fill_kind == FillKind::LinearGradient {
            row(ui, "그레이디언트", |ui| {
                self.colour(ui, &mut look.gradient_start, true, "그레이디언트 시작");
                self.colour(ui, &mut look.gradient_end, true, "그레이디언트 끝");
            });
            row(ui, "   각도", |ui| {
                self.number(
                    ui,
                    &mut look.gradient_angle,
                    0.5,
                    (-3600.0, 3600.0),
                    1,
                    " °",
                    "그레이디언트 각도",
                )
            });
        }
        let mut stroke = look.stroke;
        self.stroke_row(ui, "선", &mut stroke);
        look.stroke = stroke;
        let mut stroke2 = look.stroke2;
        self.stroke_row(ui, "선 2", &mut stroke2);
        look.stroke2 = stroke2;
        row(ui, "배경", |ui| {
            Self::check(ui, &mut look.background, "배경");
            self.colour(ui, &mut look.background_color, false, "배경 색상");
        });
        if look.background {
            row(ui, "   불투명도", |ui| {
                self.number(
                    ui,
                    &mut look.background_opacity,
                    0.5,
                    (0.0, 100.0),
                    0,
                    " %",
                    "배경 불투명도",
                )
            });
            row(ui, "   크기", |ui| {
                self.number(ui, &mut look.background_size, 0.5, (0.0, 1000.0), 1, "", "배경 크기")
            });
            row(ui, "   모서리 반경", |ui| {
                self.number(
                    ui,
                    &mut look.background_radius,
                    0.5,
                    (0.0, 1000.0),
                    1,
                    "",
                    "배경 모서리 반경",
                )
            });
        }
        row(ui, "그림자", |ui| {
            Self::check(ui, &mut look.shadow, "그림자");
            self.colour(ui, &mut look.shadow_color, false, "그림자 색상");
        });
        if look.shadow {
            row(ui, "   불투명도", |ui| {
                self.number(
                    ui,
                    &mut look.shadow_opacity,
                    0.5,
                    (0.0, 100.0),
                    0,
                    " %",
                    "그림자 불투명도",
                )
            });
            row(ui, "   각도", |ui| {
                self.number(
                    ui,
                    &mut look.shadow_angle,
                    0.5,
                    (-36_000.0, 36_000.0),
                    1,
                    " °",
                    "그림자 각도",
                )
            });
            row(ui, "   거리", |ui| {
                self.number(ui, &mut look.shadow_distance, 0.5, (0.0, 1000.0), 1, "", "그림자 거리")
            });
            row(ui, "   크기", |ui| {
                self.number(ui, &mut look.shadow_size, 0.5, (0.0, 1000.0), 1, "", "그림자 크기")
            });
            row(ui, "   흐림", |ui| {
                self.number(ui, &mut look.shadow_blur, 0.5, (0.0, 1000.0), 1, "", "그림자 흐림")
            });
        }
        self.layer.look = look;
    }

    /// 바뀐 것이 있으면 레이어를 바꾼다.
    fn finish(self) {
        if self.layer != self.before {
            self.actions.push(Action::Graphic(GraphicAction::Set {
                clip: self.clip,
                layers: vec![(self.index, self.layer)],
                edit: GraphicEdit::Property,
                dragging: self.dragging,
            }));
        }
    }
}

/// 효과 컨트롤의 그래픽 레이어들: 뒤 레이어부터 "텍스트"·"모양"마다 fx(보이기), 이름, ↺(정의의 기본값으로), 그리고
/// 기본 그래픽과 같은 속성(FilmCraft는 레이어를 효과처럼 보인다).
pub(super) fn effect_controls(
    ui: &mut Ui,
    app: &KatarinaApp,
    clip: &katarina_core::Clip,
    locked: bool,
    actions: &mut Vec<Action>,
) {
    let Some(graphic) = clip.graphic.clone() else { return };
    for (index, layer) in graphic.layers.iter().enumerate() {
        let name = if layer.as_text().is_some() {
            "텍스트"
        } else {
            "모양"
        };
        let title = format!("{name} {}", layer.display_name(index));
        ui.add_space(6.0);
        ui.add_enabled_ui(!locked, |ui| {
            ui.horizontal(|ui| {
                let label = RichText::new("fx").font(theme::semibold(11.0)).color(if layer.enabled {
                    theme::TEXT
                } else {
                    theme::TEXT_FAINT
                });
                let toggle = ui
                    .add(egui::Button::new(label).frame(false))
                    .on_hover_text("효과 켜기/끄기");
                let enabled = ui.is_enabled();
                toggle.widget_info(|| {
                    egui::WidgetInfo::selected(egui::Role::Button, enabled, layer.enabled, format!("{title} 켜기/끄기"))
                });
                if toggle.clicked() {
                    let mut l = layer.clone();
                    l.enabled = !l.enabled;
                    actions.push(Action::Graphic(GraphicAction::Set {
                        clip: clip.id,
                        layers: vec![(index, l)],
                        edit: GraphicEdit::Property,
                        dragging: false,
                    }));
                }
                ui.label(RichText::new(name).font(theme::semibold(12.0)).color(theme::TEXT));
                ui.label(RichText::new(layer.display_name(index)).color(theme::TEXT_DIM));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add_space(14.0);
                    let reset = ui.add(egui::Button::new("↺").frame(false)).on_hover_text("효과 재설정");
                    reset.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::Role::Button, enabled, format!("{title} 재설정"))
                    });
                    if reset.clicked() {
                        // 정의의 기본값으로(글도 비운다, FilmCraft와 같다).
                        let fresh = if layer.as_text().is_some() {
                            GraphicLayer::text(Default::default())
                        } else {
                            GraphicLayer {
                                look: Default::default(),
                                ..GraphicLayer::shape(Default::default())
                            }
                        };
                        actions.push(Action::Graphic(GraphicAction::Set {
                            clip: clip.id,
                            layers: vec![(
                                index,
                                GraphicLayer {
                                    uid: layer.uid,
                                    ..fresh
                                },
                            )],
                            edit: GraphicEdit::Reset,
                            dragging: false,
                        }));
                    }
                });
            });
            let mut editor = Editor {
                key: format!("ec-{}-{}", clip.id.0, layer.uid),
                clip: clip.id,
                index,
                canvas: (graphic.width, graphic.height),
                before: layer.clone(),
                layer: layer.clone(),
                dragging: false,
                actions: &mut *actions,
            };
            if editor.layer.as_text().is_some() {
                editor.text(ui);
            } else {
                editor.shape(ui);
            }
            editor.appearance(ui);
            editor.align_and_transform(app, ui);
            editor.finish();
        });
    }
}
