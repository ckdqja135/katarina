//! 기본 그래픽 패널의 편집(FilmCraft `crates/ui-egui/src/panels/graphics/properties.rs`와 같다). 속성 패널도 그래픽
//! 클립을 고르면 이것을 보인다.
//!
//! ```text
//! ■ 그래픽 이름
//! ▾ 레이어      [T] [□] [○]   [↑] [↓] [휴지통]
//!    T 제목                          👁
//!    ◆ 모양 01                       👁
//! ▾ 반응형 디자인 - 위치  고정 대상, 고정된 가장자리 L T R B
//! ▾ 정렬 및 변형  (정렬 단추 여섯, 분포 둘) 위치·기준점·배율·회전·불투명도
//! ▾ 텍스트       글·글꼴·스타일·크기·정렬·자간·행간·기준선 이동·상자·스타일 단추·OpenType
//! ▾ 모양         칠·선·선 2·배경·그림자
//! ```
//!
//! 값은 재생 헤드 자리의 것이다. 키프레임을 둘 수 있는 숫자 줄에는 왼쪽에 시계(애니메이션 전환)가 있고, 시계를
//! 켠 값을 바꾸면 그 자리에 키프레임이 생긴다. 효과 컨트롤에서는 값 뒤에 ◀ ◆ ▶와 키프레임 줄도 있다. 문자 도구로
//! 글자를 골라 두면 글꼴·크기·자간·기준선·스타일 단추·칠·선은 고른 글자에만 간다(문자 모드).
//!
//! 값을 끄는 동안의 변경은 작업 내역 한 단계다. 레이어를 고르지 않으면 "반응형 디자인 - 시간"(인트로·아웃트로,
//! 롤·크롤)과 안내가 보인다.

use eframe::egui::{self, Color32, DragValue, Rect, RichText, Sense, Stroke, Ui, pos2, vec2};
use katarina_core::graphic::{Caps, Content, FillKind, GraphicEdit, ShapeKind, StrokeKind, StrokeStyle, TextAlign};
use katarina_core::graphic_design::{
    CharStyle, Param, PinTo, Roll, RollMode, adjust_runs, apply_char_style, range_styles,
};
use katarina_core::{Clip, ClipId, EditCommand, FrameRate, Graphic, GraphicLayer, SeqFrame, Tick};
use katarina_i18n::{t, tc, tf};

use super::graphics::{self, GraphicAction};
use super::{Action, KatarinaApp};
use crate::menu::{Edge, NewLayer, Spread};
use crate::theme;

const LABEL_X: f32 = 18.0;
const CONTROL_X: f32 = 130.0;
const SELECTED_ROW: Color32 = Color32::from_rgb(0x2e, 0x3d, 0x55);
const ACTIVE: Color32 = Color32::from_rgb(0x4b, 0x4b, 0x4b);

/// 기본 그래픽 패널: 위에 찾아보기·편집 탭(76×30), 아래에 템플릿 라이브러리나 편집.
pub(super) fn essential(app: &mut KatarinaApp, ui: &mut Ui, actions: &mut Vec<Action>) {
    use super::templates::Tab;
    let tab = app
        .graphics
        .tab
        .unwrap_or(if graphics::selected_graphic(app).is_some() {
            Tab::Edit
        } else {
            Tab::Browse
        });
    let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::hover());
    ui.painter().hline(
        head.x_range(),
        head.bottom() - 0.5,
        Stroke::new(1.0, theme::separator()),
    );
    for (i, (which, name)) in [(Tab::Browse, t!("찾아보기")), (Tab::Edit, t!("편집"))]
        .into_iter()
        .enumerate()
    {
        let r = Rect::from_min_size(pos2(head.left() + 8.0 + 80.0 * i as f32, head.top()), vec2(76.0, 30.0));
        let response = ui.interact(r, egui::Id::unique(("gfx-tab", name)), Sense::click());
        let active = tab == which;
        response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, active, name));
        ui.painter().text(
            r.center(),
            egui::Align2::CENTER_CENTER,
            name,
            theme::semibold(12.0),
            if active { theme::text() } else { theme::text_dim() },
        );
        if active {
            let y = r.bottom() - 1.5;
            ui.painter().hline(
                (r.left() + 6.0)..=(r.right() - 6.0),
                y,
                Stroke::new(2.0, theme::accent()),
            );
        }
        if response.clicked() {
            app.graphics.tab = Some(which);
        }
    }
    match tab {
        Tab::Browse => super::templates::browse(app, ui, actions),
        Tab::Edit => show(app, ui, actions),
    }
}

/// 기본 그래픽의 편집 탭(속성 패널도 그래픽 클립이면 이것).
pub(super) fn show(app: &mut KatarinaApp, ui: &mut Ui, actions: &mut Vec<Action>) {
    graphics::settle(app);
    let Some((clip, locked)) = graphics::selected_graphic(app) else {
        let rect = ui.max_rect();
        ui.painter().text(
            rect.center() - vec2(0.0, 10.0),
            egui::Align2::CENTER_CENTER,
            t!("그래픽 클립을 선택하거나 프로그램 모니터에서 문자 도구(T) 사용"),
            theme::ui(12.0),
            theme::text_faint(),
        );
        let button = Rect::from_center_size(rect.center() + vec2(0.0, 30.0), vec2(150.0, 26.0));
        let enabled = app.project.sequence().is_some();
        if ui.put(button, egui::Button::new(t!("새 그래픽 만들기"))).clicked()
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
        theme::text(),
    );
    let selected = graphics::selected_layers(app, clip.id);
    ui.add_enabled_ui(!locked, |ui| {
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            layers(app, ui, &clip, &graphic, &selected, actions);
            if let Some(link) = &graphic.template {
                super::templates::properties(app, ui, &clip, link, actions);
            }
            let Some(&index) = selected.first() else {
                time_section(app, ui, &clip, &graphic, actions);
                ui.add_space(6.0);
                ui.label(RichText::new(t!("속성을 편집할 레이어를 선택하세요.")).color(theme::text_faint()));
                return;
            };
            pin_section(app, ui, &clip, &graphic, index, actions);
            let Some(mut editor) = Editor::new(String::from("panel"), app, &clip, index, false, actions) else {
                return;
            };
            editor.align_and_transform(app, ui);
            if editor.layer.as_text().is_some() {
                editor.text(ui);
            }
            if editor.layer.as_shape().is_some() {
                editor.shape(ui);
            }
            editor.appearance(ui);
            let wants = editor.wants_text_properties.then(|| {
                let t = editor.before.as_text().cloned().unwrap_or_default();
                graphics::TextProperties {
                    clip: clip.id,
                    index,
                    paragraph: t.box_width > 0 && !t.vertical,
                    vertical: t.vertical,
                    ligatures: t.ligatures,
                }
            });
            editor.finish();
            if wants.is_some() {
                app.graphics.text_properties = wants;
            }
            ui.add_space(20.0);
        });
    });
}

/// 섹션 머리(30점, 누르면 펼치거나 접는다). 펼쳐져 있으면 참.
pub(super) fn section(ui: &mut Ui, key: &str, name: &str) -> bool {
    section_head(ui, key, name).0
}

/// 섹션 머리와 그 자리.
fn section_head(ui: &mut Ui, key: &str, name: &str) -> (bool, Rect) {
    let key = egui::Id::unique(("gfx-section", key));
    let mut open = ui.data(|d| d.get_temp::<bool>(key)).unwrap_or(true);
    ui.add_space(4.0);
    let (r, response) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::click());
    let enabled = ui.is_enabled();
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, enabled, open, name));
    let painter = ui.painter();
    painter.hline(r.x_range(), r.top(), Stroke::new(1.0, theme::separator()));
    let c = pos2(r.left() + 6.0, r.center().y);
    let points = if open {
        vec![c + vec2(-4.0, -2.0), c + vec2(4.0, -2.0), c + vec2(0.0, 3.0)]
    } else {
        vec![c + vec2(-2.0, -4.0), c + vec2(3.0, 0.0), c + vec2(-2.0, 4.0)]
    };
    painter.add(egui::Shape::convex_polygon(points, theme::text_dim(), Stroke::NONE));
    painter.text(
        pos2(r.left() + 18.0, r.center().y),
        egui::Align2::LEFT_CENTER,
        name,
        theme::semibold(13.0),
        theme::text(),
    );
    if response.clicked() {
        open = !open;
        ui.data_mut(|d| d.insert_temp(key, open));
    }
    (open, r)
}

/// 속성 한 줄: 왼쪽에 이름, 130점부터 입력.
pub(super) fn row<R>(ui: &mut Ui, label: &str, add: impl FnOnce(&mut Ui) -> R) -> R {
    let r = row_rect(ui, label);
    add(&mut controls(ui, r))
}

/// 줄 하나를 잡고 이름을 그린다.
fn row_rect(ui: &mut Ui, label: &str) -> Rect {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::hover());
    ui.painter().text(
        pos2(r.left() + LABEL_X, r.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        theme::ui(12.0),
        theme::text_dim(),
    );
    r
}

/// 줄의 입력 자리(130점부터).
fn controls(ui: &mut Ui, r: Rect) -> Ui {
    let controls = Rect::from_min_max(
        pos2(r.left() + CONTROL_X, r.top() + 3.0),
        pos2(r.right() - 6.0, r.bottom() - 3.0),
    );
    ui.new_child(
        egui::UiBuilder::new()
            .max_rect(controls)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    )
}

/// 프레임 수 입력(0.2/점, 0–100000, " fr"). 바뀌면 새 값.
fn frame_field(ui: &mut Ui, frames: i64, label: &str) -> Option<i64> {
    let mut v = frames as f64;
    let response = ui.add(
        DragValue::new(&mut v)
            .speed(0.2)
            .range(0.0..=100_000.0)
            .fixed_decimals(0)
            .suffix(" fr"),
    );
    let enabled = ui.is_enabled();
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::SpinButton, enabled, label));
    let f = v.round() as i64;
    (response.changed() && f != frames).then_some(f)
}

/// 반응형 디자인 - 위치: 고정 대상과 고정된 가장자리(고른 레이어 하나).
fn pin_section(
    app: &KatarinaApp,
    ui: &mut Ui,
    clip: &Clip,
    graphic: &Graphic,
    index: usize,
    actions: &mut Vec<Action>,
) {
    if !section(ui, "pin", t!("반응형 디자인 - 위치")) {
        return;
    }
    let Some(layer) = graphic.layers.get(index) else { return };
    let pin = layer.pin;
    let shown = match pin.map(|p| p.to) {
        None => String::from(t!("없음")),
        Some(PinTo::Frame) => String::from(t!("비디오 프레임")),
        Some(PinTo::Layer(uid)) => graphic
            .layers
            .iter()
            .enumerate()
            .find(|(_, l)| l.uid == uid)
            .map(|(i, l)| l.display_name(i))
            .unwrap_or_default(),
    };
    row(ui, t!("고정 대상"), |ui| {
        let mut chosen: Option<Option<PinTo>> = None;
        let response = egui::ComboBox::from_id_salt("gfx-pin-to")
            .width(150.0)
            .selected_text(&shown)
            .show_ui(ui, |ui| {
                theme::menu_style(ui.style_mut());
                if ui.selectable_label(pin.is_none(), t!("없음")).clicked() {
                    chosen = Some(None);
                }
                if ui
                    .selectable_label(pin.is_some_and(|p| p.to == PinTo::Frame), t!("비디오 프레임"))
                    .clicked()
                {
                    chosen = Some(Some(PinTo::Frame));
                }
                for (i, other) in graphic.layers.iter().enumerate().filter(|(i, _)| *i != index) {
                    let name = other.display_name(i);
                    if ui.selectable_label(name == shown, &name).clicked() {
                        chosen = Some(Some(PinTo::Layer(other.uid)));
                    }
                }
            });
        let enabled = ui.is_enabled();
        response
            .response
            .widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, enabled, t!("고정 대상")));
        if let Some(to) = chosen
            && let Some(action) = graphics::pin(app, clip, index, to, [true; 4])
        {
            actions.push(action);
        }
    });
    let Some(pin) = pin else { return };
    row(ui, t!("고정된 가장자리"), |ui| {
        for (k, (letter, tip)) in [
            ("L", t!("왼쪽 고정")),
            ("T", t!("위쪽 고정")),
            ("R", t!("오른쪽 고정")),
            ("B", t!("아래쪽 고정")),
        ]
        .into_iter()
        .enumerate()
        {
            if tool_button(ui, Glyph::Text(letter), tip, pin.edges[k], vec2(26.0, 22.0)).clicked() {
                let mut edges = pin.edges;
                edges[k] = !edges[k];
                if let Some(action) = graphics::pin(app, clip, index, Some(pin.to), edges) {
                    actions.push(action);
                }
            }
        }
    });
}

/// 롤 설정의 시간 칸 하나.
type RollField = fn(&mut Roll) -> &mut i64;

/// 반응형 디자인 - 시간: 인트로·아웃트로 길이와 롤·크롤(레이어를 고르지 않았을 때). 바꿀 때마다 한 단계.
fn time_section(app: &KatarinaApp, ui: &mut Ui, clip: &Clip, graphic: &Graphic, actions: &mut Vec<Action>) {
    if !section(ui, "time", t!("반응형 디자인 - 시간")) {
        return;
    }
    let Some(rate) = app.project.sequence().map(|s| s.frame_rate()) else {
        return;
    };
    // 가장 가까운 프레임 수로 보이고, 프레임 수를 틱으로 보낸다.
    let frames = |ticks: i64| rate.tick_to_frame(Tick(ticks + rate.frame_to_tick(1).0 / 2));
    let ticks = |f: i64| rate.frame_to_tick(f.max(0)).0;
    let edit = |command| Action::Edit(Box::new(command));
    let time = graphic.time;
    row(ui, t!("인트로 길이"), |ui| {
        if let Some(f) = frame_field(ui, frames(time.intro), t!("인트로 길이")) {
            actions.push(edit(EditCommand::SetResponsiveTime {
                clip: clip.id,
                intro: Some(ticks(f)),
                outro: None,
            }));
        }
    });
    row(ui, t!("아웃트로 길이"), |ui| {
        if let Some(f) = frame_field(ui, frames(time.outro), t!("아웃트로 길이")) {
            actions.push(edit(EditCommand::SetResponsiveTime {
                clip: clip.id,
                intro: None,
                outro: Some(ticks(f)),
            }));
        }
    });
    let roll = graphic.roll;
    let mut changed = roll;
    row(ui, t!("롤"), |ui| {
        Editor::choice(
            ui,
            &mut changed.mode,
            &[
                (RollMode::Off, t!("끔")),
                (RollMode::Roll, t!("롤")),
                (RollMode::CrawlLeft, t!("왼쪽으로 크롤")),
                (RollMode::CrawlRight, t!("오른쪽으로 크롤")),
            ],
            120.0,
            t!("롤"),
        )
    });
    if roll.mode != RollMode::Off {
        row(ui, "", |ui| {
            Editor::check(ui, &mut changed.start_off, t!("화면 밖에서 시작"));
            ui.label(RichText::new(t!("화면 밖에서 시작")).color(theme::text_dim()));
            ui.add_space(8.0);
            Editor::check(ui, &mut changed.end_off, t!("화면 밖에서 끝"));
            ui.label(RichText::new(t!("화면 밖에서 끝")).color(theme::text_dim()));
        });
        let fields: [(&str, RollField); 4] = [
            (t!("프리롤"), |r| &mut r.preroll),
            (t!("천천히 들어가기"), |r| &mut r.ease_in),
            (t!("천천히 나오기"), |r| &mut r.ease_out),
            (t!("포스트롤"), |r| &mut r.postroll),
        ];
        for (label, field) in fields {
            row(ui, label, |ui| {
                let value = *field(&mut changed);
                if let Some(f) = frame_field(ui, frames(value), label) {
                    *field(&mut changed) = ticks(f);
                }
            });
        }
    }
    if changed != roll {
        actions.push(edit(EditCommand::SetRoll {
            clip: clip.id,
            roll: changed,
        }));
    }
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
    let stroke = Stroke::new(1.2, theme::text());
    let bar = |x0: f32, y0: f32, x1: f32, y1: f32| {
        painter.rect_filled(
            Rect::from_min_max(pos2(c.x + x0, c.y + y0), pos2(c.x + x1, c.y + y1)),
            0.0,
            theme::text(),
        )
    };
    let line = |a: (f32, f32), b: (f32, f32)| painter.line_segment([c + vec2(a.0, a.1), c + vec2(b.0, b.1)], stroke);
    match glyph {
        Glyph::Text(t) => {
            painter.text(c, egui::Align2::CENTER_CENTER, t, theme::semibold(12.0), theme::text());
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
            painter.text(
                c,
                egui::Align2::CENTER_CENTER,
                "T",
                theme::semibold(13.0),
                theme::text(),
            );
            painter.line_segment(
                [c + vec2(-3.0, 6.0), c + vec2(3.0, -6.0)],
                Stroke::new(1.0, theme::text_faint()),
            );
        }
        Glyph::Strike => {
            painter.text(
                c,
                egui::Align2::CENTER_CENTER,
                "S",
                theme::semibold(12.0),
                theme::text(),
            );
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
        ui.painter().rect_filled(r, 3.0, theme::hover());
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
    if !section(ui, "layers", t!("레이어")) {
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
        if tool_button(ui, Glyph::Text("T"), t!("새 텍스트 레이어"), false, vec2(26.0, 22.0)).clicked() {
            add(graphics::new_text(t!("새 텍스트"), 100.0, centre));
        }
        if tool_button(ui, Glyph::Rect, t!("새 사각형"), false, vec2(26.0, 22.0)).clicked() {
            add(graphics::new_shape(ShapeKind::Rectangle, (400.0, 200.0), centre));
        }
        if tool_button(ui, Glyph::Ellipse, t!("새 타원"), false, vec2(26.0, 22.0)).clicked() {
            add(graphics::new_shape(ShapeKind::Ellipse, (200.0, 200.0), centre));
        }
        if let Some(&i) = selected.first() {
            ui.add_space(8.0);
            let n = graphic.layers.len();
            if tool_button(ui, Glyph::Up, t!("앞으로 가져오기"), false, vec2(26.0, 22.0)).clicked() && i + 1 < n
            {
                app.graphics.layers = vec![i + 1];
                actions.push(Action::Edit(Box::new(EditCommand::MoveGraphicLayer {
                    clip: clip.id,
                    from: i,
                    to: i + 1,
                })));
            }
            if tool_button(ui, Glyph::Down, t!("뒤로 보내기"), false, vec2(26.0, 22.0)).clicked() && i > 0 {
                app.graphics.layers = vec![i - 1];
                actions.push(Action::Edit(Box::new(EditCommand::MoveGraphicLayer {
                    clip: clip.id,
                    from: i,
                    to: i - 1,
                })));
            }
            if tool_button(ui, Glyph::Trash, t!("레이어 삭제"), false, vec2(24.0, 22.0)).clicked() {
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
            ui.painter().rect_filled(r, 2.0, theme::hover());
        }
        let at = pos2(r.left() + 22.0, r.center().y);
        if layer.as_text().is_some() {
            ui.painter().text(
                at,
                egui::Align2::CENTER_CENTER,
                "T",
                theme::semibold(12.0),
                theme::text_dim(),
            );
        } else {
            ui.painter().add(egui::Shape::convex_polygon(
                vec![
                    at + vec2(0.0, -5.0),
                    at + vec2(5.0, 0.0),
                    at + vec2(0.0, 5.0),
                    at + vec2(-5.0, 0.0),
                ],
                theme::text_dim(),
                Stroke::NONE,
            ));
        }
        ui.painter().text(
            pos2(r.left() + 38.0, r.center().y),
            egui::Align2::LEFT_CENTER,
            &name,
            theme::ui(12.0),
            if layer.enabled {
                theme::text()
            } else {
                theme::text_faint()
            },
        );
        let eye_rect = Rect::from_center_size(pos2(r.right() - 14.0, r.center().y), vec2(16.0, 16.0));
        let eye = ui.interact(eye_rect, egui::Id::unique(("gfx-eye", clip.id, index)), Sense::click());
        eye.widget_info(|| {
            egui::WidgetInfo::selected(egui::Role::CheckBox, enabled, layer.enabled, tf!("{name} 보이기", name))
        });
        crate::icons::paint(
            ui.painter(),
            eye_rect,
            if layer.enabled {
                crate::icons::Icon::Eye
            } else {
                crate::icons::Icon::EyeOff
            },
            theme::text_dim(),
        );
        if eye.clicked() {
            let mut l = layer.clone();
            l.enabled = !l.enabled;
            actions.push(Action::Graphic(GraphicAction::Set {
                clip: clip.id,
                layers: vec![(index, l)],
                edit: GraphicEdit::Property,
                dragging: false,
                at: None,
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

/// 효과 컨트롤에서 ◀ ◆ ▶와 키프레임 줄을 그릴 때 쓰는 것.
struct Nav {
    clip: Clip,
    rate: FrameRate,
}

/// 고른 레이어 하나의 속성 편집.
struct Editor<'a> {
    /// 섹션을 펼친 상태의 열쇠 앞(패널마다·레이어마다 따로).
    key: String,
    clip: ClipId,
    index: usize,
    canvas: (u32, u32),
    /// 키프레임이 있는 원래 레이어. `before`와 `layer`는 `time`에서 본 모습이다.
    stored: GraphicLayer,
    /// 값을 보이고 키프레임을 찍는 클립 원본 시각(틱).
    time: i64,
    before: GraphicLayer,
    layer: GraphicLayer,
    /// 효과 컨트롤이면 키프레임 이동 단추와 줄.
    nav: Option<Nav>,
    /// 문자 모드: 고른 글자 범위(글자 수, 재생 헤드 자리의 글에서).
    chars: Option<(usize, usize)>,
    /// 문자 모드에서 고른 글자에 줄 스타일.
    char_edit: CharStyle,
    /// 텍스트 섹션 머리의 렌치를 눌렀다(텍스트 속성).
    wants_text_properties: bool,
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

impl<'a> Editor<'a> {
    /// 클립 `clip`의 레이어 `index`를 재생 헤드 자리에서 본 편집. `nav`면 효과 컨트롤(◀ ◆ ▶와 키프레임 줄).
    fn new(
        key: String,
        app: &KatarinaApp,
        clip: &Clip,
        index: usize,
        nav: bool,
        actions: &'a mut Vec<Action>,
    ) -> Option<Editor<'a>> {
        let g = clip.graphic.as_ref()?;
        let rate = app.project.sequence()?.frame_rate();
        let stored = g.layers.get(index)?.clone();
        let time = graphics::time_of(app, clip);
        let layer = stored.evaluated(time);
        let chars = char_selection(app, clip.id, &layer);
        Some(Editor {
            key,
            clip: clip.id,
            index,
            canvas: (g.width, g.height),
            stored,
            time,
            before: layer.clone(),
            layer,
            nav: nav.then(|| Nav {
                clip: clip.clone(),
                rate,
            }),
            chars,
            char_edit: CharStyle::default(),
            wants_text_properties: false,
            dragging: false,
            actions,
        })
    }

    /// 원래 레이어를 바꾼 것을 보낸다(키프레임 켜기·끄기, 키프레임 추가·제거).
    fn push(&mut self, layer: GraphicLayer, edit: GraphicEdit) {
        self.actions.push(Action::Graphic(GraphicAction::Set {
            clip: self.clip,
            layers: vec![(self.index, layer)],
            edit,
            dragging: false,
            at: None,
        }));
    }

    /// 문자 모드에서 고른 글자들의 스타일(없으면 `None`).
    fn picked(&self) -> Option<Vec<CharStyle>> {
        let (a, b) = self.chars?;
        let t = self.layer.as_text()?;
        Some(range_styles(&t.runs, t.char_count(), a, b)).filter(|v| !v.is_empty())
    }

    /// 키프레임을 둘 수 있는 값의 줄: 왼쪽에 시계, 효과 컨트롤이면 값 뒤에 ◀ ◆ ▶와 키프레임 줄. `name`은 단추의
    /// 이름이다. 문자 모드에서는 글자 스타일 줄(글꼴 크기·자간·기준선 이동)의 시계를 숨긴다(글자에는 키프레임이
    /// 없다).
    fn keyed(&mut self, ui: &mut Ui, label: &str, name: &str, p: Param, add: impl FnOnce(&mut Self, &mut Ui)) {
        let r = row_rect(ui, label);
        let char_row = self.chars.is_some() && matches!(p, Param::FontSize | Param::Tracking | Param::BaselineShift);
        let animated = self.stored.is_animated(p);
        if !char_row {
            let side = if self.nav.is_some() { 14.0 } else { 12.0 };
            let rect = Rect::from_center_size(pos2(r.left() + 8.0, r.center().y), vec2(side, side));
            let response = ui.interact(
                rect.expand(2.0),
                egui::Id::unique(("gfx-watch", self.key.as_str(), name)),
                Sense::click(),
            );
            let enabled = ui.is_enabled();
            response.widget_info(|| {
                egui::WidgetInfo::selected(
                    egui::Role::Button,
                    enabled,
                    animated,
                    tf!("{name} 애니메이션 전환", name),
                )
            });
            super::effect_controls::stopwatch(ui, rect, animated, response.hovered());
            if response.on_hover_text(t!("애니메이션 전환")).clicked() {
                let mut l = self.stored.clone();
                l.toggle_animation(p, self.time, self.canvas);
                self.push(l, GraphicEdit::Keyframe);
            }
        }
        let mut child = controls(ui, r);
        add(self, &mut child);
        if animated
            && !char_row
            && let Some(nav) = self.nav.take()
        {
            let frame_of = |t: i64| nav.clip.key_frame(Tick(t), nav.rate).0;
            let stored_keys = self.stored.keys.get(&p).cloned().unwrap_or_default();
            let on_key = stored_keys.iter().any(|k| k.at == self.time);
            let previous = self.stored.neighbour_key(p, self.time, false).map(frame_of);
            let next = self.stored.neighbour_key(p, self.time, true).map(frame_of);
            child.add_space(6.0);
            match super::effect_controls::navigator(&mut child, name, previous, on_key, next) {
                Some(Some(frame)) => self.actions.push(Action::Seek(SeqFrame(frame))),
                Some(None) => {
                    let mut l = self.stored.clone();
                    l.toggle_key(p, self.time, self.canvas);
                    self.push(l, GraphicEdit::AddKeyframe);
                }
                None => {}
            }
            // 키프레임은 효과 컨트롤 오른쪽 영역에 그린다.
            super::effect_controls_keys::register_keys(
                ui,
                name,
                &nav.clip,
                nav.rate,
                katarina_core::keyframe_edit::KeyTarget::Graphic {
                    layer: self.stored.uid,
                    param: p,
                },
                stored_keys.iter().map(|k| (Tick(k.at), k.interp)),
                r.center().y,
            );
            self.nav = Some(nav);
        }
    }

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
        if !section(ui, &format!("{}-transform", self.key), t!("정렬 및 변형")) {
            return;
        }
        ui.horizontal(|ui| {
            ui.add_space(14.0);
            for (edge, tip) in [
                (Edge::Left, t!("왼쪽 정렬")),
                (Edge::HCenter, t!("가로 가운데 정렬")),
                (Edge::Right, t!("오른쪽 정렬")),
                (Edge::Top, t!("위쪽 정렬")),
                (Edge::VCenter, t!("세로 가운데 정렬")),
                (Edge::Bottom, t!("아래쪽 정렬")),
            ] {
                if tool_button(ui, Glyph::Align(edge), tip, false, vec2(24.0, 22.0)).clicked()
                    && let Some(action) = graphics::align(app, edge, graphics::AlignTo::Frame)
                {
                    self.actions.push(action);
                }
            }
            ui.add_space(6.0);
            for (how, tip) in [
                (Spread::Horizontal, t!("가로 분포")),
                (Spread::Vertical, t!("세로 분포")),
            ] {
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
        self.keyed(
            ui,
            tc!("position", "위치"),
            tc!("position", "위치"),
            Param::Position,
            |ed, ui| {
                ed.number(ui, &mut pos.0, 1.0, (-100_000.0, 100_000.0), 1, " X", t!("위치 X"));
                ui.add_space(10.0);
                ed.number(ui, &mut pos.1, 1.0, (-100_000.0, 100_000.0), 1, " Y", t!("위치 Y"));
            },
        );
        self.keyed(ui, t!("기준점"), t!("기준점"), Param::Anchor, |ed, ui| {
            ed.number(ui, &mut anchor.0, 1.0, (-100_000.0, 100_000.0), 1, " X", t!("기준점 X"));
            ui.add_space(10.0);
            ed.number(ui, &mut anchor.1, 1.0, (-100_000.0, 100_000.0), 1, " Y", t!("기준점 Y"));
        });
        self.keyed(ui, t!("배율"), t!("배율"), Param::Scale, |ed, ui| {
            ed.number(ui, &mut scale, 0.5, (0.0, 100_000.0), 0, " %", t!("배율"))
        });
        self.keyed(ui, t!("회전"), t!("회전"), Param::Rotation, |ed, ui| {
            ed.number(ui, &mut rotation, 0.5, (-36_000.0, 36_000.0), 1, " °", t!("회전"))
        });
        self.keyed(ui, t!("불투명도"), t!("불투명도"), Param::Opacity, |ed, ui| {
            ed.number(ui, &mut opacity, 0.5, (0.0, 100.0), 0, " %", t!("불투명도"))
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
        let (open, head) = section_head(ui, &format!("{}-text", self.key), t!("텍스트"));
        // 기본 그래픽(효과 컨트롤은 아니다): 머리 오른쪽의 렌치가 텍스트 속성을 연다.
        if self.nav.is_none() {
            let rect = Rect::from_center_size(pos2(head.right() - 16.0, head.center().y), vec2(22.0, 22.0));
            let response = ui.interact(
                rect,
                egui::Id::unique(("gfx-text-props", self.key.as_str())),
                Sense::click(),
            );
            let enabled = ui.is_enabled();
            response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, t!("텍스트 속성")));
            let colour = if response.hovered() {
                theme::text()
            } else {
                theme::text_dim()
            };
            crate::icons::paint(ui.painter(), rect.shrink(4.0), crate::icons::Icon::Wrench, colour);
            if response.on_hover_text(t!("텍스트 속성")).clicked() {
                self.wants_text_properties = true;
            }
        }
        if !open {
            return;
        }
        let Content::Text(mut text) = self.layer.content.clone() else {
            return;
        };
        // 문자 모드: 값은 고른 첫 글자의 것(없으면 레이어 값), 스타일 단추는 고른 글자가 모두 그럴 때만 켜진다.
        let layer_text = text.clone();
        let picked = self.picked();
        if let Some(styles) = &picked {
            let first = &styles[0];
            if let Some(v) = &first.font {
                text.font = v.clone();
            }
            if let Some(v) = &first.font_style {
                text.font_style = v.clone();
            }
            text.size = first.size.unwrap_or(text.size);
            text.tracking = first.tracking.unwrap_or(text.tracking);
            text.baseline_shift = first.baseline_shift.unwrap_or(text.baseline_shift);
            let all = |f: fn(&CharStyle) -> Option<bool>, base: bool| styles.iter().all(|s| f(s).unwrap_or(base));
            text.faux_bold = all(|s| s.faux_bold, layer_text.faux_bold);
            text.faux_italic = all(|s| s.faux_italic, layer_text.faux_italic);
            text.underline = all(|s| s.underline, layer_text.underline);
            text.strikethrough = all(|s| s.strikethrough, layer_text.strikethrough);
            let caps: Vec<Caps> = styles.iter().map(|s| s.caps.unwrap_or(layer_text.caps)).collect();
            text.caps = if caps.iter().all(|c| *c == caps[0]) {
                caps[0]
            } else {
                Caps::Normal
            };
        }
        let shown = text.clone();
        ui.horizontal(|ui| {
            ui.add_space(LABEL_X);
            let mut body = text.text.clone();
            let response = ui.add(
                egui::TextEdit::multiline(&mut body)
                    .desired_rows(2)
                    .desired_width(ui.available_width() - 6.0),
            );
            let enabled = ui.is_enabled();
            response
                .widget_info(|| egui::WidgetInfo::labeled(egui::Role::MultilineTextInput, enabled, t!("소스 텍스트")));
            if response.changed() {
                text.runs = adjust_runs(&text.text, &body, &text.runs);
                text.text = body;
            }
        });
        row(ui, t!("글꼴"), |ui| {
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
                .widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, enabled, t!("글꼴")));
        });
        row(ui, t!("글꼴 스타일"), |ui| {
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
                .widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, enabled, t!("글꼴 스타일")));
        });
        self.keyed(
            ui,
            t!("글꼴 크기"),
            t!("글꼴 크기"),
            Param::FontSize,
            |ed, ui| ed.number(ui, &mut text.size, 0.5, (1.0, 2000.0), 0, "", t!("글꼴 크기")),
        );
        row(ui, tc!("align", "정렬"), |ui| {
            for (align, tip) in [
                (TextAlign::Left, t!("텍스트 왼쪽 정렬")),
                (TextAlign::Center, t!("텍스트 가운데 정렬")),
                (TextAlign::Right, t!("텍스트 오른쪽 정렬")),
                (TextAlign::Justify, t!("양쪽 정렬")),
            ] {
                if tool_button(ui, Glyph::TextAlign(align), tip, text.align == align, vec2(24.0, 22.0)).clicked() {
                    text.align = align;
                }
            }
        });
        self.keyed(ui, t!("자간"), t!("자간"), Param::Tracking, |ed, ui| {
            ed.number(ui, &mut text.tracking, 1.0, (-1000.0, 10_000.0), 0, "", t!("자간"))
        });
        self.keyed(ui, t!("행간"), t!("행간"), Param::Leading, |ed, ui| {
            ed.number(ui, &mut text.leading, 0.5, (-5000.0, 5000.0), 0, "", t!("행간"))
        });
        self.keyed(
            ui,
            t!("기준선 이동"),
            t!("기준선 이동"),
            Param::BaselineShift,
            |ed, ui| {
                ed.number(
                    ui,
                    &mut text.baseline_shift,
                    0.5,
                    (-5000.0, 5000.0),
                    0,
                    "",
                    t!("기준선 이동"),
                )
            },
        );
        row(ui, tc!("graphics", "방향"), |ui| {
            ui.checkbox(&mut text.vertical, t!("세로 텍스트"));
        });
        self.keyed(
            ui,
            t!("텍스트 상자 너비"),
            t!("텍스트 상자 너비"),
            Param::BoxWidth,
            |ed, ui| {
                ed.number(
                    ui,
                    &mut text.box_width,
                    2.0,
                    (0.0, 100_000.0),
                    0,
                    "",
                    t!("텍스트 상자 너비"),
                )
            },
        );
        self.keyed(
            ui,
            t!("텍스트 상자 높이"),
            t!("텍스트 상자 높이"),
            Param::BoxHeight,
            |ed, ui| {
                ed.number(
                    ui,
                    &mut text.box_height,
                    2.0,
                    (0.0, 100_000.0),
                    0,
                    "",
                    t!("텍스트 상자 높이"),
                )
            },
        );
        row(ui, t!("스타일"), |ui| {
            if tool_button(ui, Glyph::Text("T"), t!("가짜 굵게"), text.faux_bold, vec2(26.0, 22.0)).clicked() {
                text.faux_bold = !text.faux_bold;
            }
            if tool_button(
                ui,
                Glyph::Italic,
                t!("가짜 기울임꼴"),
                text.faux_italic,
                vec2(26.0, 22.0),
            )
            .clicked()
            {
                text.faux_italic = !text.faux_italic;
            }
            for (caps, glyph, tip) in [
                (Caps::All, "TT", t!("모두 대문자")),
                (Caps::Small, "Tt", t!("작은 대문자")),
            ] {
                if tool_button(ui, Glyph::Text(glyph), tip, text.caps == caps, vec2(26.0, 22.0)).clicked() {
                    text.caps = if text.caps == caps { Caps::Normal } else { caps };
                }
            }
            if tool_button(ui, Glyph::Text("U"), t!("밑줄"), text.underline, vec2(26.0, 22.0)).clicked() {
                text.underline = !text.underline;
            }
            if tool_button(ui, Glyph::Strike, t!("취소선"), text.strikethrough, vec2(26.0, 22.0)).clicked() {
                text.strikethrough = !text.strikethrough;
            }
        });
        row(ui, "OpenType", |ui| {
            ui.checkbox(&mut text.kerning, t!("커닝"));
            ui.checkbox(&mut text.ligatures, t!("합자"));
        });
        if picked.is_some() {
            // 바꾼 글자 스타일은 고른 글자로 보내고, 레이어에는 레이어 값을 둔다.
            let c = &mut self.char_edit;
            if text.font != shown.font {
                c.font = Some(text.font.clone());
            }
            if text.font_style != shown.font_style {
                c.font_style = Some(text.font_style.clone());
            }
            if text.size != shown.size {
                c.size = Some(text.size);
            }
            if text.tracking != shown.tracking {
                c.tracking = Some(text.tracking);
            }
            if text.baseline_shift != shown.baseline_shift {
                c.baseline_shift = Some(text.baseline_shift);
            }
            if text.faux_bold != shown.faux_bold {
                c.faux_bold = Some(text.faux_bold);
            }
            if text.faux_italic != shown.faux_italic {
                c.faux_italic = Some(text.faux_italic);
            }
            if text.underline != shown.underline {
                c.underline = Some(text.underline);
            }
            if text.strikethrough != shown.strikethrough {
                c.strikethrough = Some(text.strikethrough);
            }
            if text.caps != shown.caps {
                c.caps = Some(text.caps);
            }
            text.font = layer_text.font;
            text.font_style = layer_text.font_style;
            text.size = layer_text.size;
            text.tracking = layer_text.tracking;
            text.baseline_shift = layer_text.baseline_shift;
            text.faux_bold = layer_text.faux_bold;
            text.faux_italic = layer_text.faux_italic;
            text.underline = layer_text.underline;
            text.strikethrough = layer_text.strikethrough;
            text.caps = layer_text.caps;
        }
        self.layer.content = Content::Text(text);
    }

    fn shape(&mut self, ui: &mut Ui) {
        if !section(ui, &format!("{}-shape", self.key), tc!("shape", "모양")) {
            return;
        }
        let Content::Shape(mut shape) = self.layer.content.clone() else {
            return;
        };
        row(ui, tc!("shape", "모양"), |ui| {
            Self::choice(
                ui,
                &mut shape.shape,
                &[
                    (ShapeKind::Rectangle, t!("사각형")),
                    (ShapeKind::Ellipse, t!("타원")),
                    (ShapeKind::Polygon, t!("다각형")),
                    (ShapeKind::Path, t!("패스")),
                ],
                120.0,
                t!("모양 종류"),
            )
        });
        self.keyed(ui, t!("크기"), t!("크기"), Param::ShapeSize, |ed, ui| {
            ed.number(ui, &mut shape.size.0, 1.0, (0.0, 100_000.0), 1, " X", t!("크기 X"));
            ui.add_space(10.0);
            ed.number(ui, &mut shape.size.1, 1.0, (0.0, 100_000.0), 1, " Y", t!("크기 Y"));
        });
        self.keyed(
            ui,
            t!("모서리 반경"),
            t!("모서리 반경"),
            Param::CornerRadius,
            |ed, ui| {
                ed.number(
                    ui,
                    &mut shape.corner_radius,
                    0.5,
                    (0.0, 10_000.0),
                    1,
                    "",
                    t!("모서리 반경"),
                )
            },
        );
        self.keyed(
            ui,
            t!("다각형 변 수"),
            t!("다각형 변 수"),
            Param::Sides,
            |ed, ui| ed.number(ui, &mut shape.sides, 0.05, (3.0, 64.0), 0, "", t!("다각형 변 수")),
        );
        self.layer.content = Content::Shape(shape);
    }

    fn stroke_row(&mut self, ui: &mut Ui, label: &str, stroke: &mut StrokeStyle) {
        row(ui, label, |ui| {
            Self::check(ui, &mut stroke.on, label);
            self.colour(ui, &mut stroke.color, false, &tf!("{label} 색상", label));
            self.number(
                ui,
                &mut stroke.width,
                0.2,
                (0.0, 1000.0),
                1,
                "",
                &tf!("{label} 너비", label),
            );
            Self::choice(
                ui,
                &mut stroke.kind,
                &[
                    (StrokeKind::Outer, t!("바깥쪽")),
                    (StrokeKind::Center, t!("중앙")),
                    (StrokeKind::Inner, t!("안쪽")),
                ],
                70.0,
                &tf!("{label} 유형", label),
            );
        });
    }

    fn appearance(&mut self, ui: &mut Ui) {
        if !section(ui, &format!("{}-look", self.key), t!("모양")) {
            return;
        }
        let mut look = self.layer.look.clone();
        // 문자 모드: 칠 색과 선은 고른 첫 글자의 것(없으면 레이어 값).
        let layer_look = look.clone();
        let picked = self.picked();
        if let Some(styles) = &picked {
            let f = &styles[0];
            look.fill_color = f.fill.unwrap_or(look.fill_color);
            look.stroke.on = f.stroke.unwrap_or(look.stroke.on);
            look.stroke.color = f.stroke_color.unwrap_or(look.stroke.color);
            look.stroke.width = f.stroke_width.unwrap_or(look.stroke.width);
            look.stroke.kind = f.stroke_kind.unwrap_or(look.stroke.kind);
            look.stroke2.on = f.stroke2.unwrap_or(look.stroke2.on);
            look.stroke2.color = f.stroke2_color.unwrap_or(look.stroke2.color);
            look.stroke2.width = f.stroke2_width.unwrap_or(look.stroke2.width);
            look.stroke2.kind = f.stroke2_kind.unwrap_or(look.stroke2.kind);
        }
        let shown = look.clone();
        row(ui, t!("칠"), |ui| {
            Self::check(ui, &mut look.fill, t!("칠"));
            self.colour(ui, &mut look.fill_color, false, t!("채우기 색상"));
            if look.fill {
                Self::choice(
                    ui,
                    &mut look.fill_kind,
                    &[
                        (FillKind::Solid, tc!("fill", "단색")),
                        (FillKind::LinearGradient, t!("선형 그레이디언트")),
                    ],
                    130.0,
                    t!("채우기 유형"),
                );
            }
        });
        if look.fill && look.fill_kind == FillKind::LinearGradient {
            row(ui, t!("그레이디언트"), |ui| {
                self.colour(ui, &mut look.gradient_start, true, t!("그레이디언트 시작"));
                self.colour(ui, &mut look.gradient_end, true, t!("그레이디언트 끝"));
            });
            self.keyed(
                ui,
                t!("   각도"),
                t!("그레이디언트 각도"),
                Param::GradientAngle,
                |ed, ui| {
                    ed.number(
                        ui,
                        &mut look.gradient_angle,
                        0.5,
                        (-3600.0, 3600.0),
                        1,
                        " °",
                        t!("그레이디언트 각도"),
                    )
                },
            );
        }
        let mut stroke = look.stroke;
        self.stroke_row(ui, t!("선"), &mut stroke);
        look.stroke = stroke;
        let mut stroke2 = look.stroke2;
        self.stroke_row(ui, t!("선 2"), &mut stroke2);
        look.stroke2 = stroke2;
        row(ui, t!("배경"), |ui| {
            Self::check(ui, &mut look.background, t!("배경"));
            self.colour(ui, &mut look.background_color, false, t!("배경 색상"));
        });
        if look.background {
            self.keyed(
                ui,
                t!("   불투명도"),
                t!("배경 불투명도"),
                Param::BackgroundOpacity,
                |ed, ui| {
                    ed.number(
                        ui,
                        &mut look.background_opacity,
                        0.5,
                        (0.0, 100.0),
                        0,
                        " %",
                        t!("배경 불투명도"),
                    )
                },
            );
            self.keyed(
                ui,
                t!("   크기"),
                t!("배경 크기"),
                Param::BackgroundSize,
                |ed, ui| {
                    ed.number(
                        ui,
                        &mut look.background_size,
                        0.5,
                        (0.0, 1000.0),
                        1,
                        "",
                        t!("배경 크기"),
                    )
                },
            );
            self.keyed(
                ui,
                t!("   모서리 반경"),
                t!("배경 모서리 반경"),
                Param::BackgroundRadius,
                |ed, ui| {
                    ed.number(
                        ui,
                        &mut look.background_radius,
                        0.5,
                        (0.0, 1000.0),
                        1,
                        "",
                        t!("배경 모서리 반경"),
                    )
                },
            );
        }
        row(ui, t!("그림자"), |ui| {
            Self::check(ui, &mut look.shadow, t!("그림자"));
            self.colour(ui, &mut look.shadow_color, false, t!("그림자 색상"));
        });
        if look.shadow {
            self.keyed(
                ui,
                t!("   불투명도"),
                t!("그림자 불투명도"),
                Param::ShadowOpacity,
                |ed, ui| {
                    ed.number(
                        ui,
                        &mut look.shadow_opacity,
                        0.5,
                        (0.0, 100.0),
                        0,
                        " %",
                        t!("그림자 불투명도"),
                    )
                },
            );
            self.keyed(
                ui,
                t!("   각도"),
                t!("그림자 각도"),
                Param::ShadowAngle,
                |ed, ui| {
                    ed.number(
                        ui,
                        &mut look.shadow_angle,
                        0.5,
                        (-36_000.0, 36_000.0),
                        1,
                        " °",
                        t!("그림자 각도"),
                    )
                },
            );
            self.keyed(
                ui,
                t!("   거리"),
                t!("그림자 거리"),
                Param::ShadowDistance,
                |ed, ui| {
                    ed.number(
                        ui,
                        &mut look.shadow_distance,
                        0.5,
                        (0.0, 1000.0),
                        1,
                        "",
                        t!("그림자 거리"),
                    )
                },
            );
            self.keyed(
                ui,
                t!("   크기"),
                t!("그림자 크기"),
                Param::ShadowSize,
                |ed, ui| ed.number(ui, &mut look.shadow_size, 0.5, (0.0, 1000.0), 1, "", t!("그림자 크기")),
            );
            self.keyed(
                ui,
                t!("   흐림"),
                t!("그림자 흐림"),
                Param::ShadowBlur,
                |ed, ui| ed.number(ui, &mut look.shadow_blur, 0.5, (0.0, 1000.0), 1, "", t!("그림자 흐림")),
            );
        }
        if picked.is_some() {
            // 칠 색과 선은 고른 글자로(색은 불투명하게), 레이어에는 레이어 값을 둔다.
            let opaque = |c: [u8; 4]| [c[0], c[1], c[2], 255];
            let c = &mut self.char_edit;
            if look.fill_color != shown.fill_color {
                c.fill = Some(opaque(look.fill_color));
            }
            for (now, was, on, color, width, kind) in [
                (
                    look.stroke,
                    shown.stroke,
                    &mut c.stroke,
                    &mut c.stroke_color,
                    &mut c.stroke_width,
                    &mut c.stroke_kind,
                ),
                (
                    look.stroke2,
                    shown.stroke2,
                    &mut c.stroke2,
                    &mut c.stroke2_color,
                    &mut c.stroke2_width,
                    &mut c.stroke2_kind,
                ),
            ] {
                if now.on != was.on {
                    *on = Some(now.on);
                }
                if now.color != was.color {
                    *color = Some(opaque(now.color));
                }
                if now.width != was.width {
                    *width = Some(now.width);
                }
                if now.kind != was.kind {
                    *kind = Some(now.kind);
                }
            }
            look.fill_color = layer_look.fill_color;
            look.stroke = layer_look.stroke;
            look.stroke2 = layer_look.stroke2;
        }
        self.layer.look = look;
    }

    /// 바뀐 것이 있으면 레이어를 바꾼다: 고른 글자의 스타일, 그리고 재생 헤드 자리에서 본 값(키프레임이 있는 값은
    /// 그 자리의 키프레임으로).
    fn finish(self) {
        if !self.char_edit.is_empty()
            && let Some((a, b)) = self.chars
        {
            let n = self.before.as_text().map_or(0, |t| t.char_count());
            let mut l = self.stored.clone();
            if let Content::Text(t) = &mut l.content {
                t.runs = apply_char_style(&t.runs, n, a, b, &self.char_edit);
            }
            self.actions.push(Action::Graphic(GraphicAction::Set {
                clip: self.clip,
                layers: vec![(self.index, l)],
                edit: GraphicEdit::CharStyle,
                dragging: self.dragging,
                at: None,
            }));
        }
        if self.layer != self.before {
            self.actions.push(Action::Graphic(GraphicAction::Set {
                clip: self.clip,
                layers: vec![(self.index, self.layer)],
                edit: GraphicEdit::Property,
                dragging: self.dragging,
                at: Some(self.time),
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
            t!("텍스트")
        } else {
            tc!("shape", "모양")
        };
        let title = format!("{name} {}", layer.display_name(index));
        ui.add_space(6.0);
        ui.add_enabled_ui(!locked, |ui| {
            ui.horizontal(|ui| {
                let label = RichText::new("fx").font(theme::semibold(11.0)).color(if layer.enabled {
                    theme::text()
                } else {
                    theme::text_faint()
                });
                let toggle = ui
                    .add(egui::Button::new(label).frame(false))
                    .on_hover_text(t!("효과 켜기/끄기"));
                let enabled = ui.is_enabled();
                toggle.widget_info(|| {
                    egui::WidgetInfo::selected(
                        egui::Role::Button,
                        enabled,
                        layer.enabled,
                        tf!("{title} 켜기/끄기", title),
                    )
                });
                if toggle.clicked() {
                    let mut l = layer.clone();
                    l.enabled = !l.enabled;
                    actions.push(Action::Graphic(GraphicAction::Set {
                        clip: clip.id,
                        layers: vec![(index, l)],
                        edit: GraphicEdit::Property,
                        dragging: false,
                        at: None,
                    }));
                }
                ui.label(RichText::new(name).font(theme::semibold(12.0)).color(theme::text()));
                ui.label(RichText::new(layer.display_name(index)).color(theme::text_dim()));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add_space(14.0);
                    let reset = ui
                        .add(egui::Button::new("↺").frame(false))
                        .on_hover_text(t!("효과 재설정"));
                    reset.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::Role::Button, enabled, tf!("{title} 재설정", title))
                    });
                    if reset.clicked() {
                        // 정의의 기본값으로(글도 비운다, FilmCraft와 같다). 키프레임이 있는 값은 키프레임을 두고
                        // 재생 헤드 자리에 기본값을 찍는다. 글자별 스타일·고정·보이기는 그대로.
                        let mut fresh = if layer.as_text().is_some() {
                            GraphicLayer::text(Default::default())
                        } else {
                            GraphicLayer {
                                look: Default::default(),
                                ..GraphicLayer::shape(Default::default())
                            }
                        };
                        if let (Content::Text(f), Some(t)) = (&mut fresh.content, layer.as_text()) {
                            f.runs = t.runs.clone();
                        }
                        actions.push(Action::Graphic(GraphicAction::Set {
                            clip: clip.id,
                            layers: vec![(
                                index,
                                GraphicLayer {
                                    uid: layer.uid,
                                    enabled: layer.enabled,
                                    pin: layer.pin,
                                    ..fresh
                                },
                            )],
                            edit: GraphicEdit::Reset,
                            dragging: false,
                            at: Some(graphics::time_of(app, clip)),
                        }));
                    }
                });
            });
            let key = format!("ec-{}-{}", clip.id.0, layer.uid);
            let Some(mut editor) = Editor::new(key, app, clip, index, true, &mut *actions) else {
                return;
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

/// 문자 모드의 글자 범위: 문자 도구로 이 클립·이 레이어의 글자를 골라 두었으면(커서만 있으면 아니다) 글자 수로.
fn char_selection(app: &KatarinaApp, clip: ClipId, layer: &GraphicLayer) -> Option<(usize, usize)> {
    let edit = app.graphics.edit.as_ref()?;
    let text = &layer.as_text()?.text;
    if edit.clip != clip || edit.uid != layer.uid || edit.caret == edit.anchor {
        return None;
    }
    let chars = |b: usize| text.get(..b.min(text.len())).map_or(0, |s| s.chars().count());
    let (a, b) = (chars(edit.caret.min(edit.anchor)), chars(edit.caret.max(edit.anchor)));
    (a < b).then_some((a, b))
}
