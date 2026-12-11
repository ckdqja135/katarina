//! 색 보정 패널(FilmCraft `crates/ui-egui/src/panels/lumetri.rs`와 같다): 고른 영상 클립의 색 보정 효과를 섹션별로
//! 바꾼다.
//!
//! ```text
//! 마스터 · 클립 이름                          fx
//! ▾ 기본 보정                               (●)  ← 스위치: 섹션을 켜고 끈다
//!   입력 LUT   [없음 ▾]
//!   색상   색온도  ────o────  0.0
//! ▸ 크리에이티브  ▸ 곡선  ▸ 색상 휠 및 일치  ▸ HSL 보조  ▸ 비네트
//! ```
//!
//! - 슬라이더: 트랙을 끌거나 누르면 바뀌고, 두 번 누르면 기본값이다. 오른쪽 숫자는 끌거나 입력한다.
//! - 곡선: 끌어 점을 놓거나 옮기고, 곡선 위를 누르면 점을 더하고, 점을 두 번 누르면 뺀다(RGB 곡선의 양 끝은
//!   남는다). 빈 곳을 두 번 누르면 RGB 곡선이 대각선으로 돌아간다.
//! - 휠: 점을 끌어 색을 밀고, 두 번 누르면 가운데로 간다. 왼쪽 막대는 밝기다. 고리의 색은 그쪽으로 밀었을 때
//!   더해지는 색이다.
//!
//! 끄는 동안의 변경은 작업 내역의 한 단계다.

use eframe::egui::{self, Align2, Color32, DragValue, Pos2, Rect, RichText, Sense, Shape, Stroke, Ui, pos2, vec2};
use katarina_core::{CURVE_ONE, ClipId, EditCommand, Extra, Form, Fx, FxKind, WHEEL_ONE, grade, grading as g};
use katarina_i18n::{t, t_dyn, tc, tf, tn};

use super::{Action, KatarinaApp};
use crate::theme;

/// 이름 칸의 너비.
const LABEL_W: f32 = 110.0;
/// 오른쪽 숫자 칸의 너비.
const VALUE_W: f32 = 52.0;
const CURVE_BG: Color32 = Color32::from_rgb(0x16, 0x16, 0x16);
const GRID: Color32 = Color32::from_rgb(0x2a, 0x2a, 0x2a);
/// 루마·빨강·녹색·파랑 곡선의 색.
const CHANNELS: [Color32; 4] = [
    Color32::WHITE,
    Color32::from_rgb(230, 70, 70),
    Color32::from_rgb(80, 200, 90),
    Color32::from_rgb(80, 130, 250),
];
const CHANNEL_NAMES: [&str; 4] = [tn!("루마"), tn!("빨강"), tn!("녹색"), tn!("파랑")];

pub(super) fn show(app: &KatarinaApp, ui: &mut Ui, actions: &mut Vec<Action>) {
    let Some((clip, locked)) = super::effect_controls::chosen(app).0 else {
        super::panels::empty(ui, t!("(선택된 클립 없음)"));
        return;
    };
    let name = app.project.asset(clip.asset).map(|a| a.name()).unwrap_or_default();
    let title = tf!("마스터 · {name}", name);
    let rect = ui.max_rect().shrink2(vec2(12.0, 6.0));
    let mut ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    let Some(index) = clip.fx.iter().position(|f| f.kind == FxKind::ColorGrading) else {
        ui.add_space(8.0);
        ui.label(RichText::new(title).color(theme::text_dim()));
        ui.add_space(8.0);
        if ui
            .add_enabled(!locked, egui::Button::new(t!("클립에 색 보정 추가")))
            .clicked()
        {
            actions.push(Action::Edit(Box::new(EditCommand::ApplyFx {
                clips: vec![clip.id],
                kind: FxKind::ColorGrading,
            })));
        }
        return;
    };
    let fx = &clip.fx[index];
    ui.add_enabled_ui(!locked, |ui| {
        ui.horizontal(|ui| {
            // fx 단추를 먼저 놓아 긴 이름이 패널을 넓히지 않고 잘리게 한다.
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let label = RichText::new("fx").font(theme::semibold(11.0)).color(if fx.enabled {
                    theme::text()
                } else {
                    theme::text_faint()
                });
                let toggle = ui
                    .add(egui::Button::new(label).frame(false))
                    .on_hover_text(t!("효과 켜기/끄기"));
                let enabled = ui.is_enabled();
                toggle.widget_info(|| {
                    egui::WidgetInfo::selected(egui::Role::Button, enabled, fx.enabled, t!("색 보정 켜기/끄기"))
                });
                if !fx.enabled {
                    let r = toggle.rect.shrink2(vec2(3.0, 3.0));
                    ui.painter()
                        .line_segment([r.left_bottom(), r.right_top()], Stroke::new(1.0, theme::text_faint()));
                }
                if toggle.clicked() {
                    actions.push(Action::Edit(Box::new(EditCommand::ToggleFx { clip: clip.id, index })));
                }
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.add(egui::Label::new(RichText::new(title).color(theme::text_dim())).truncate());
                });
            });
        });
        let mut grading = Grading {
            clip: clip.id,
            index,
            fx,
            actions,
            section: "",
        };
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| grading.sections(ui));
    });
}

/// 슬라이더 트랙의 색.
#[derive(Clone, Copy)]
enum Gradient {
    Temperature,
    Tint,
    Hue,
}

impl Gradient {
    fn at(self, f: f32) -> Color32 {
        let lerp = |a: [f32; 3], b: [f32; 3]| {
            let c = [0, 1, 2].map(|k| (a[k] + (b[k] - a[k]) * f) as u8);
            Color32::from_rgb(c[0], c[1], c[2])
        };
        match self {
            Gradient::Temperature => lerp([70.0, 120.0, 230.0], [240.0, 150.0, 50.0]),
            Gradient::Tint => lerp([60.0, 190.0, 80.0], [220.0, 70.0, 200.0]),
            Gradient::Hue => hue_color(f, 0.8),
        }
    }
}

/// 색조 `h`(0–1), 채도 `s`, 밝기 0.5의 색.
fn hue_color(h: f32, s: f32) -> Color32 {
    let c = grade::hsl_to_rgb(h, s, 0.5).map(|v| (v.clamp(0.0, 1.0) * 255.0) as u8);
    Color32::from_rgb(c[0], c[1], c[2])
}

/// 그리는 동안 바꾼 것을 모은다.
struct Grading<'a> {
    clip: ClipId,
    index: usize,
    fx: &'a Fx,
    actions: &'a mut Vec<Action>,
    /// 그리는 중인 섹션(접근성 이름의 앞).
    section: &'static str,
}

impl Grading<'_> {
    fn sections(&mut self, ui: &mut Ui) {
        if self.section(ui, t!("기본 보정"), g::BASIC_ON) {
            self.lut(ui, g::INPUT_LUT, t!("입력 LUT"));
            sub(ui, t!("색상"));
            self.slider(ui, g::TEMPERATURE, t!("색온도"), Some(Gradient::Temperature));
            self.slider(ui, g::TINT, tc!("tint", "색조"), Some(Gradient::Tint));
            self.slider(ui, g::SATURATION, t!("채도"), None);
            sub(ui, t!("밝게"));
            for (param, name) in [
                (g::EXPOSURE, t!("노출")),
                (g::CONTRAST, t!("대비")),
                (g::HIGHLIGHTS, t!("밝은 영역")),
                (g::SHADOWS, t!("어두운 영역")),
                (g::WHITES, tc!("grading", "흰색")),
                (g::BLACKS, tc!("grading", "검정")),
            ] {
                self.slider(ui, param, name, None);
            }
        }
        if self.section(ui, t!("크리에이티브"), g::CREATIVE_ON) {
            self.choice(ui, g::LOOK, t!("룩"));
            self.lut(ui, g::LOOK_LUT, t!("룩 LUT"));
            self.slider(ui, g::LOOK_INTENSITY, t!("강도"), None);
            sub(ui, tc!("grading", "조정"));
            for (param, name) in [
                (g::FADED_FILM, t!("바랜 필름")),
                (g::SHARPEN, t!("선명하게")),
                (g::VIBRANCE, t!("활기")),
                (g::CREATIVE_SATURATION, t!("채도")),
            ] {
                self.slider(ui, param, name, None);
            }
        }
        if self.section(ui, t!("곡선"), g::CURVES_ON) {
            sub(ui, t!("RGB 곡선"));
            let key = egui::Id::unique("grading-curve-channel");
            let mut channel: usize = ui.data(|d| d.get_temp(key)).unwrap_or(0);
            ui.horizontal(|ui| {
                for (i, color) in CHANNELS.iter().enumerate() {
                    let (r, response) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::click());
                    let enabled = ui.is_enabled();
                    response.widget_info(|| {
                        egui::WidgetInfo::selected(
                            egui::Role::RadioButton,
                            enabled,
                            channel == i,
                            tf!("{channel} 곡선", channel = t_dyn(CHANNEL_NAMES[i])),
                        )
                    });
                    ui.painter().circle_filled(r.center(), 6.0, *color);
                    if channel == i {
                        ui.painter()
                            .circle_stroke(r.center(), 8.5, Stroke::new(1.5, theme::text()));
                    }
                    if response.clicked() {
                        channel = i;
                    }
                }
            });
            ui.data_mut(|d| d.insert_temp(key, channel));
            let name = tf!("{channel} 곡선", channel = t_dyn(CHANNEL_NAMES[channel]));
            self.curve(ui, g::CURVE_LUMA + channel, &name, CHANNELS[channel]);
            sub(ui, t!("색조 채도 곡선"));
            for (param, name) in [
                (g::HUE_VS_SAT, t!("색조 대 채도")),
                (g::HUE_VS_HUE, t!("색조 대 색조")),
                (g::HUE_VS_LUMA, t!("색조 대 휘도")),
                (g::LUMA_VS_SAT, t!("휘도 대 채도")),
                (g::SAT_VS_SAT, t!("채도 대 채도")),
            ] {
                ui.label(RichText::new(name).color(theme::text_dim()));
                self.curve(ui, param, name, Color32::WHITE);
            }
        }
        if self.section(ui, t!("색상 휠 및 일치"), g::WHEELS_ON) {
            let size = ((ui.available_width() - 24.0) / 3.0).min(120.0);
            ui.horizontal(|ui| {
                for (wheel, light, name) in [
                    (g::WHEEL_SHADOWS, g::WHEEL_SHADOWS_LIGHT, t!("어두운 영역")),
                    (g::WHEEL_MIDTONES, g::WHEEL_MIDTONES_LIGHT, t!("중간 톤")),
                    (g::WHEEL_HIGHLIGHTS, g::WHEEL_HIGHLIGHTS_LIGHT, t!("밝은 영역")),
                ] {
                    ui.vertical(|ui| {
                        ui.label(RichText::new(name).color(theme::text_dim()));
                        self.wheel(ui, wheel, light, name, size);
                    });
                }
            });
        }
        if self.section(ui, t!("HSL 보조"), g::HSL_ON) {
            sub(ui, t!("키"));
            self.slider(ui, g::HSL_HUE, tc!("hue", "색조"), Some(Gradient::Hue));
            for (param, name) in [
                (g::HSL_HUE_RANGE, t!("색조 범위")),
                (g::HSL_SAT_MIN, t!("채도 최소")),
                (g::HSL_LUMA_MIN, t!("휘도 최소")),
                (g::HSL_LUMA_MAX, t!("휘도 최대")),
                (g::HSL_SOFT, tc!("grading", "부드럽게")),
            ] {
                self.slider(ui, param, name, None);
            }
            self.choice(ui, g::HSL_SHOW_MASK, t!("마스크 표시"));
            sub(ui, t!("다듬기"));
            self.slider(ui, g::HSL_DENOISE, t!("노이즈 제거"), None);
            self.slider(ui, g::HSL_BLUR, t!("흐림"), None);
            sub(ui, t!("보정"));
            self.slider(ui, g::HSL_TEMPERATURE, t!("색온도"), Some(Gradient::Temperature));
            self.slider(ui, g::HSL_TINT, tc!("tint", "색조"), Some(Gradient::Tint));
            self.slider(ui, g::HSL_SATURATION, t!("채도"), None);
            self.slider(ui, g::HSL_HUE_SHIFT, t!("색조 이동"), Some(Gradient::Hue));
        }
        if self.section(ui, t!("비네트"), g::VIGNETTE_ON) {
            for (param, name) in [
                (g::VIGNETTE_AMOUNT, t!("양")),
                (g::VIGNETTE_MIDPOINT, t!("중간점")),
                (g::VIGNETTE_ROUNDNESS, t!("둥글기")),
                (g::VIGNETTE_FEATHER, t!("페더")),
            ] {
                self.slider(ui, param, name, None);
            }
        }
        ui.add_space(20.0);
    }

    /// 매개변수 하나를 바꾼다.
    fn set(&mut self, param: usize, value: i32, dragging: bool) {
        let mut values: Vec<i32> = (0..self.fx.kind.params().len()).map(|i| self.fx.value(i)).collect();
        values[param] = value;
        self.actions.push(Action::SetFx {
            clip: self.clip,
            index: self.index,
            values,
            reset: false,
            dragging,
        });
    }

    /// 곡선·휠·LUT 값을 바꾼다(`None`이면 기본값).
    fn extra(&mut self, param: usize, extra: Option<Extra>, dragging: bool) {
        self.actions.push(Action::SetFxExtra {
            clip: self.clip,
            index: self.index,
            param,
            extra,
            dragging,
        });
    }

    fn label(&self, name: &str) -> String {
        format!("{} {name}", self.section)
    }

    /// 섹션 머리: 누르면 펼치거나 접고, 오른쪽 스위치는 섹션을 켜고 끈다. 펼쳐져 있으면 `true`.
    fn section(&mut self, ui: &mut Ui, name: &'static str, switch: usize) -> bool {
        self.section = name;
        let key = egui::Id::unique(("grading-open", switch));
        let mut open = ui.data(|d| d.get_temp::<bool>(key)).unwrap_or(switch == g::BASIC_ON);
        ui.add_space(2.0);
        let (r, response) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::click());
        let enabled = ui.is_enabled();
        response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, enabled, open, name));
        let painter = ui.painter();
        painter.hline(r.x_range(), r.top(), Stroke::new(1.0, theme::separator()));
        // ▸ / ▾
        let c = pos2(r.left() + 6.0, r.center().y);
        let points = if open {
            vec![c + vec2(-4.0, -2.0), c + vec2(4.0, -2.0), c + vec2(0.0, 3.0)]
        } else {
            vec![c + vec2(-2.0, -4.0), c + vec2(3.0, 0.0), c + vec2(-2.0, 4.0)]
        };
        painter.add(Shape::convex_polygon(points, theme::text_dim(), Stroke::NONE));
        painter.text(
            pos2(r.left() + 20.0, r.center().y),
            Align2::LEFT_CENTER,
            name,
            theme::semibold(13.0),
            theme::text(),
        );
        let on = self.fx.value(switch) == 1;
        let sw = Rect::from_center_size(pos2(r.right() - 18.0, r.center().y), vec2(26.0, 14.0));
        let toggle = ui.interact(
            sw.expand(3.0),
            egui::Id::unique(("grading-switch", name)),
            Sense::click(),
        );
        toggle.widget_info(|| {
            egui::WidgetInfo::selected(egui::Role::CheckBox, enabled, on, tf!("{name} 켜기/끄기", name))
        });
        let painter = ui.painter();
        painter.rect_filled(sw, 7.0, if on { theme::accent() } else { Color32::from_gray(0x55) });
        painter.circle_filled(
            pos2(if on { sw.right() - 7.0 } else { sw.left() + 7.0 }, sw.center().y),
            5.0,
            Color32::WHITE,
        );
        if toggle.clicked() {
            self.set(switch, i32::from(!on), false);
        } else if response.clicked() {
            open = !open;
            ui.data_mut(|d| d.insert_temp(key, open));
        }
        open
    }

    /// 트랙(색이 있을 수 있다), 고리 손잡이, 오른쪽의 숫자.
    fn slider(&mut self, ui: &mut Ui, param: usize, name: &str, gradient: Option<Gradient>) {
        let spec = &self.fx.kind.params()[param];
        let Form::Number {
            min,
            max,
            soft,
            decimals,
            unit,
        } = spec.form
        else {
            return;
        };
        let scale = 10f64.powi(i32::from(decimals));
        let value = self.fx.value(param);
        let label = self.label(name);
        let enabled = ui.is_enabled();
        let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
        ui.painter().text(
            pos2(row.left() + 4.0, row.center().y),
            Align2::LEFT_CENTER,
            name,
            theme::ui(12.0),
            theme::text_dim(),
        );
        let track = Rect::from_min_max(
            pos2(row.left() + LABEL_W + 2.0, row.center().y - 1.0),
            pos2(row.right() - VALUE_W - 6.0, row.center().y + 1.0),
        );
        if track.width() < 8.0 {
            return;
        }
        match gradient {
            Some(gradient) => {
                let n = 24;
                for i in 0..n {
                    let f = i as f32 / n as f32;
                    let x = track.left() + track.width() * f;
                    ui.painter().rect_filled(
                        Rect::from_min_max(
                            pos2(x, track.top() - 1.0),
                            pos2(x + track.width() / n as f32 + 0.5, track.bottom() + 1.0),
                        ),
                        0.0,
                        gradient.at(f),
                    );
                }
            }
            None => {
                ui.painter().rect_filled(track, 0.0, theme::text_faint());
            }
        }
        let hit = Rect::from_min_max(
            pos2(track.left() - 6.0, row.top()),
            pos2(track.right() + 6.0, row.bottom()),
        );
        let response = ui.interact(
            hit,
            egui::Id::unique(("grading-slider", param)),
            Sense::click_and_drag(),
        );
        response.widget_info(|| egui::WidgetInfo::slider(enabled, f64::from(value) / scale, &label));
        let f = ((value - soft.0) as f32 / (soft.1 - soft.0).max(1) as f32).clamp(0.0, 1.0);
        let knob = pos2(track.left() + f * track.width(), track.center().y);
        ui.painter().circle_filled(knob, 5.0, theme::panel_bg());
        let ring = if response.dragged() {
            theme::text()
        } else {
            theme::text_dim()
        };
        ui.painter().circle_stroke(knob, 5.0, Stroke::new(1.5, ring));
        let mut new = None;
        let mut dragging = false;
        if response.drag_started() {
            self.actions.push(Action::EffectsDragStarted);
        }
        if response.double_clicked() {
            new = Some(spec.default);
        } else if (response.dragged() || response.clicked())
            && let Some(p) = response.interact_pointer_pos()
        {
            let t = f64::from(((p.x - track.left()) / track.width()).clamp(0.0, 1.0));
            new = Some(soft.0 + (t * f64::from(soft.1 - soft.0)).round() as i32);
            dragging = response.dragged();
        }
        let mut real = f64::from(value) / scale;
        let span = f64::from(soft.1 - soft.0) / scale;
        let number = ui.put(
            Rect::from_min_max(
                pos2(row.right() - VALUE_W, row.top() + 3.0),
                pos2(row.right(), row.bottom() - 3.0),
            ),
            DragValue::new(&mut real)
                .range(f64::from(min) / scale..=f64::from(max) / scale)
                .speed((span / 300.0).max(1.0 / scale))
                .fixed_decimals(usize::from(decimals))
                .suffix(unit),
        );
        number.widget_info(|| egui::WidgetInfo::labeled(egui::Role::SpinButton, enabled, tf!("{label} 값", label)));
        if number.drag_started() {
            self.actions.push(Action::EffectsDragStarted);
        }
        if number.changed() {
            new = Some((real * scale).round() as i32);
            dragging = number.dragged();
        }
        if let Some(v) = new.map(|v| v.clamp(min, max))
            && v != value
        {
            self.set(param, v, dragging);
        }
    }

    /// 고르기(룩, 마스크 표시).
    fn choice(&mut self, ui: &mut Ui, param: usize, name: &str) {
        let Form::Choice(names) = self.fx.kind.params()[param].form else {
            return;
        };
        let label = self.label(name);
        let mut chosen = self.fx.value(param) as usize;
        let changed = ui
            .horizontal(|ui| {
                super::panels::cell(ui, LABEL_W, RichText::new(name).color(theme::text_dim()));
                let response = egui::ComboBox::from_id_salt(("grading-choice", param))
                    .width((ui.available_width() - 8.0).max(60.0))
                    .selected_text(names.get(chosen).copied().map(t_dyn).unwrap_or_default())
                    .show_index(ui, &mut chosen, names.len(), |i| t_dyn(names[i]));
                let enabled = ui.is_enabled();
                response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, enabled, &label));
                response.changed()
            })
            .inner;
        if changed {
            self.set(param, chosen as i32, false);
        }
    }

    /// LUT 고르기: 없음, 지금 LUT, 찾아보기…(.cube 파일).
    fn lut(&mut self, ui: &mut Ui, param: usize, name: &str) {
        let current = self.fx.lut(param).map(|(n, _)| n.to_string());
        let label = self.label(name);
        let (mut clear, mut browse) = (false, false);
        ui.horizontal(|ui| {
            super::panels::cell(ui, LABEL_W, RichText::new(name).color(theme::text_dim()));
            let response = egui::ComboBox::from_id_salt(("grading-lut", param))
                .width((ui.available_width() - 8.0).max(60.0))
                .selected_text(current.as_deref().unwrap_or(t!("없음")))
                .show_ui(ui, |ui| {
                    theme::menu_style(ui.style_mut());
                    if ui.selectable_label(current.is_none(), t!("없음")).clicked() {
                        clear = current.is_some();
                    }
                    if let Some(name) = &current {
                        let _ = ui.selectable_label(true, name.as_str());
                    }
                    ui.separator();
                    browse = ui.selectable_label(false, t!("찾아보기…")).clicked();
                });
            let enabled = ui.is_enabled();
            response
                .response
                .widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, enabled, &label));
        });
        if clear {
            self.extra(param, None, false);
        }
        if browse {
            self.actions.push(Action::BrowseLut {
                clip: self.clip,
                index: self.index,
                param,
            });
        }
    }

    /// 곡선 편집기.
    fn curve(&mut self, ui: &mut Ui, param: usize, name: &str, color: Color32) {
        let hue = matches!(self.fx.kind.params()[param].form, Form::Curve { hue: true });
        let wraps = matches!(param, g::HUE_VS_SAT | g::HUE_VS_HUE | g::HUE_VS_LUMA);
        let one = CURVE_ONE as f32;
        let points: Vec<[f32; 2]> = self
            .fx
            .curve(param)
            .iter()
            .map(|&(x, y)| [x as f32 / one, y as f32 / one])
            .collect();
        let w = ui.available_width().max(1.0);
        let h = if hue { w * 0.45 } else { w }.min(420.0);
        let (area, response) = ui.allocate_exact_size(vec2(w, h), Sense::click_and_drag());
        let label = self.label(name);
        let enabled = ui.is_enabled();
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Canvas, enabled, &label));
        let painter = ui.painter().with_clip_rect(area.expand(5.0));
        painter.rect_filled(area, 2.0, CURVE_BG);
        for i in 1..4 {
            let f = i as f32 / 4.0;
            painter.vline(area.left() + area.width() * f, area.y_range(), Stroke::new(1.0, GRID));
            painter.hline(area.x_range(), area.top() + area.height() * f, Stroke::new(1.0, GRID));
        }
        if hue {
            let n = 36;
            for i in 0..n {
                let f = i as f32 / n as f32;
                painter.rect_filled(
                    Rect::from_min_max(
                        pos2(area.left() + area.width() * f, area.bottom() - 6.0),
                        pos2(area.left() + area.width() * (f + 1.0 / n as f32) + 0.5, area.bottom()),
                    ),
                    0.0,
                    hue_color(f, 0.8),
                );
            }
        }
        let to_screen = |q: [f32; 2]| pos2(area.left() + q[0] * area.width(), area.bottom() - q[1] * area.height());
        let from_screen = |s: Pos2| {
            [
                ((s.x - area.left()) / area.width()).clamp(0.0, 1.0),
                ((area.bottom() - s.y) / area.height()).clamp(0.0, 1.0),
            ]
        };
        // 렌더와 같은 표로 그린다(색조 곡선은 빨강을 돌아 이어진다).
        let table = match (hue, wraps) {
            (true, true) => grade::hue_table(&points, 128),
            (true, false) => (!points.is_empty()).then(|| grade::curve_table(&points, 128)),
            _ => None,
        }
        .unwrap_or_else(|| {
            let flat = [[0.0, 0.5], [1.0, 0.5]];
            grade::curve_table(if hue { &flat } else { &points }, 128)
        });
        let line: Vec<Pos2> = table
            .iter()
            .enumerate()
            .map(|(i, y)| to_screen([i as f32 / 127.0, y.clamp(0.0, 1.0)]))
            .collect();
        painter.add(Shape::line(line.clone(), Stroke::new(1.5, color)));
        let nearest = |pos: Pos2| {
            points
                .iter()
                .enumerate()
                .map(|(i, q)| (i, to_screen(*q).distance(pos)))
                .filter(|(_, d)| *d < 9.0)
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|x| x.0)
        };
        let key = egui::Id::unique(("grading-curve-point", param));
        let mut held: Option<usize> = ui.data(|d| d.get_temp(key));
        for (i, q) in points.iter().enumerate() {
            painter.circle_filled(to_screen(*q), 4.0, if held == Some(i) { theme::text() } else { color });
        }
        let mut new = points.clone();
        let mut changed = false;
        if response.drag_started() {
            self.actions.push(Action::EffectsDragStarted);
            let origin = ui
                .input(|i| i.pointer.press_origin())
                .or(response.interact_pointer_pos());
            if let Some(pos) = origin {
                held = nearest(pos).or_else(|| {
                    new.push(from_screen(pos));
                    changed = true;
                    Some(new.len() - 1)
                });
            }
        }
        if response.dragged()
            && let (Some(i), Some(pos)) = (held, response.interact_pointer_pos())
            && i < new.len()
        {
            new[i] = from_screen(pos);
            changed = true;
        }
        if response.drag_stopped() {
            held = None;
        }
        // 점을 누르면 고르고, 곡선 위를 누르면 그 자리에 점을 더한다.
        if response.clicked()
            && let Some(pos) = response.interact_pointer_pos()
        {
            match nearest(pos) {
                Some(i) => held = Some(i),
                None if line.iter().any(|p| p.distance(pos) < 9.0) => {
                    held = None;
                    new.push(from_screen(pos));
                    changed = true;
                }
                None => held = None,
            }
        }
        if response.double_clicked()
            && let Some(pos) = response.interact_pointer_pos()
        {
            match nearest(pos) {
                Some(i) => {
                    if let Some(rest) = without_point(&points, i, hue) {
                        new = rest;
                        changed = true;
                    }
                }
                None if !hue => {
                    new = vec![[0.0, 0.0], [1.0, 1.0]];
                    changed = true;
                }
                None => {}
            }
        }
        ui.data_mut(|d| match held {
            Some(i) => {
                d.insert_temp(key, i);
            }
            None => d.remove::<usize>(key),
        });
        if changed {
            let stored = new
                .iter()
                .map(|q| ((q[0] * one).round() as i32, (q[1] * one).round() as i32))
                .collect();
            self.extra(param, Some(Extra::Curve(stored)), response.dragged());
        }
        ui.add_space(6.0);
    }

    /// 색상 휠: 색 고리, 끄는 점(색을 미는 방향과 양), 왼쪽의 밝기 막대.
    fn wheel(&mut self, ui: &mut Ui, param: usize, light: usize, name: &str, size: f32) {
        let (x, y) = self.fx.point(param);
        let one = WHEEL_ONE as f32;
        let v = vec2(x as f32 / one, y as f32 / one);
        let (area, response) = ui.allocate_exact_size(vec2(size, size), Sense::click_and_drag());
        let enabled = ui.is_enabled();
        let label = tf!("{name} 휠", name);
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Canvas, enabled, &label));
        let c = area.center() + vec2(6.0, 0.0);
        let r_out = size / 2.0 - 4.0;
        let r_in = r_out - 10.0;
        let painter = ui.painter();
        // 고리: 각 a(위가 +)에 그쪽으로 밀 때 더해지는 색(0°가 빨강, 120°가 녹색, 240°가 파랑).
        let n = 72;
        let mut mesh = egui::Mesh::default();
        for i in 0..n {
            let a0 = i as f32 / n as f32 * std::f32::consts::TAU;
            let a1 = (i + 1) as f32 / n as f32 * std::f32::consts::TAU;
            let color = hue_color((i as f32 + 0.5) / n as f32, 0.75);
            let base = mesh.vertices.len() as u32;
            for (a, r) in [(a0, r_in), (a0, r_out), (a1, r_out), (a1, r_in)] {
                mesh.colored_vertex(c + vec2(a.cos(), -a.sin()) * r, color);
            }
            mesh.add_triangle(base, base + 1, base + 2);
            mesh.add_triangle(base, base + 2, base + 3);
        }
        painter.add(mesh);
        painter.circle_filled(c, r_in - 1.0, CURVE_BG);
        painter.line_segment(
            [c - vec2(6.0, 0.0), c + vec2(6.0, 0.0)],
            Stroke::new(1.0, theme::text_faint()),
        );
        painter.line_segment(
            [c - vec2(0.0, 6.0), c + vec2(0.0, 6.0)],
            Stroke::new(1.0, theme::text_faint()),
        );
        let puck = c + vec2(v.x, -v.y) * (r_in - 4.0);
        painter.circle_stroke(puck, 5.0, Stroke::new(1.5, Color32::WHITE));
        if response.drag_started() {
            self.actions.push(Action::EffectsDragStarted);
        }
        if response.double_clicked() {
            self.extra(param, None, false);
        } else if (response.dragged() || response.clicked())
            && let Some(pos) = response.interact_pointer_pos()
        {
            let d = (pos - c) / (r_in - 4.0);
            let len = d.length().min(1.0);
            let dir = if d.length() > 1e-6 { d / d.length() } else { d };
            let point = ((dir.x * len * one).round() as i32, (-dir.y * len * one).round() as i32);
            if point != (x, y) {
                self.extra(param, Some(Extra::Point(point.0, point.1)), response.dragged());
            }
        }
        // 밝기(세로, 위가 +).
        let value = self.fx.value(light);
        let track = Rect::from_min_max(
            pos2(area.left(), area.top() + 8.0),
            pos2(area.left() + 4.0, area.bottom() - 8.0),
        );
        let painter = ui.painter();
        painter.rect_filled(track, 2.0, theme::pressed());
        let ky = track.center().y - value as f32 / 1000.0 * track.height() / 2.0;
        painter.circle_stroke(pos2(track.center().x, ky), 4.0, Stroke::new(1.5, theme::text_dim()));
        let bar = ui.interact(
            track.expand2(vec2(6.0, 0.0)),
            egui::Id::unique(("grading-wheel-light", light)),
            Sense::click_and_drag(),
        );
        let light_label = tf!("{name} 밝기", name);
        bar.widget_info(|| egui::WidgetInfo::slider(enabled, f64::from(value) / 10.0, &light_label));
        if bar.drag_started() {
            self.actions.push(Action::EffectsDragStarted);
        }
        let new = if bar.double_clicked() {
            Some(0)
        } else if (bar.dragged() || bar.clicked())
            && let Some(pos) = bar.interact_pointer_pos()
        {
            Some((((track.center().y - pos.y) / (track.height() / 2.0)).clamp(-1.0, 1.0) * 1000.0).round() as i32)
        } else {
            None
        };
        if let Some(new) = new
            && new != value
        {
            self.set(light, new, bar.dragged());
        }
    }
}

/// 섹션 안의 작은 제목.
fn sub(ui: &mut Ui, name: &str) {
    ui.add_space(4.0);
    ui.label(RichText::new(name).color(theme::text()).strong().size(12.0));
}

/// 점 `i`를 뺀 곡선. RGB 곡선의 가장 왼쪽·오른쪽 점은 남는다(`None`). 점은 더한 순서로 있어 목록의 자리로는 끝을
/// 알 수 없다.
fn without_point(points: &[[f32; 2]], i: usize, hue: bool) -> Option<Vec<[f32; 2]>> {
    let q = points.get(i)?;
    let (lo, hi) = points.iter().fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), p| {
        (lo.min(p[0]), hi.max(p[0]))
    });
    if !hue && (q[0] <= lo || q[0] >= hi) {
        return None;
    }
    let mut rest = points.to_vec();
    rest.remove(i);
    Some(rest)
}

#[cfg(test)]
mod tests {
    use super::without_point;

    #[test]
    fn a_curve_point_is_removed_by_position_not_by_list_order() {
        let points = [[0.0, 0.0], [1.0, 1.0], [0.5, 0.7]];
        assert_eq!(without_point(&points, 2, false), Some(vec![[0.0, 0.0], [1.0, 1.0]]));
        assert_eq!(without_point(&points, 1, false), None, "the right end stays");
        assert_eq!(without_point(&points, 0, false), None, "the left end stays");
        assert_eq!(without_point(&points, 0, true), Some(vec![[1.0, 1.0], [0.5, 0.7]]));
        assert_eq!(without_point(&points, 7, false), None);
    }
}
