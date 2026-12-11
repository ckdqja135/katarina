//! 효과 컨트롤의 불투명도 마스크(FilmCraft `crates/ui-egui/src/panels/masks.rs`): 불투명도의 매개변수 줄 아래에
//! 도구 줄(타원·4점 다각형 마스크 만들기, 펜)과 마스크마다의 줄.
//!
//! ```text
//!  불투명도
//!    불투명도      [100.0 %]
//!    혼합 모드     [표준     ▾]
//!        ◯ ▭ ✒                         ← 도구 줄
//!    ▾ ◯ 마스크 (1)        [추가 ▾]     ← 누르면 고르기, 오른쪽 클릭: 마스크 삭제
//!      ⏱ 마스크 패스                ◀◆▶
//!      ⏱ 마스크 페더   [10.0 px]    ◀◆▶
//!      ⏱ 마스크 불투명도 [100.0 %]
//!      ⏱ 마스크 확장   [0.0 px]
//!        반전됨        [ ]
//! ```
//!
//! 마스크 줄에는 재설정이 없고 마스크 패스에는 값 칸이 없다(모니터에서 고친다). 키프레임은 다른 줄처럼 오른쪽
//! 영역에 보인다. 마스크 추적 단추는 아직 없다.

use eframe::egui::{self, DragValue, RichText, Sense, Stroke, Ui, vec2};
use katarina_core::keyframe_edit::KeyTarget;
use katarina_core::mask::{Mask, MaskChange, MaskEdit, MaskMode, MaskParam, MaskPath};
use katarina_core::{Clip, FrameRate, SeqFrame};
use katarina_i18n::{t, t_dyn, tf};

use super::mask_overlay::MaskAction;
use super::{Action, KatarinaApp};
use crate::icons::{self, Icon};
use crate::theme;

/// 시계·◀ ◆ ▶ 단추 하나의 크기(효과 컨트롤과 같다).
const ICON: f32 = 16.0;
/// 이름 칸 너비(시계 포함).
const NAME_W: f32 = 124.0;
/// 값 칸 너비.
const VALUES_W: f32 = 96.0;

/// 불투명도의 마스크 줄들. 불투명도의 매개변수 줄 다음에 부른다.
pub(super) fn show(ui: &mut Ui, app: &KatarinaApp, clip: &Clip, locked: bool, actions: &mut Vec<Action>) {
    let Some(sequence) = app.project.sequence() else {
        return;
    };
    let (rate, playhead) = (sequence.frame_rate(), app.project.playhead());
    tools(ui, app, clip, locked, actions);
    for mask in &clip.masks {
        mask_rows(ui, app, clip, mask, (rate, playhead), locked, actions);
    }
}

/// 새 마스크의 기본 크기와 자리(FilmCraft와 같다): 원본 가운데, 반지름 0.2 × 짧은 변.
pub(super) fn default_shape(source: (u32, u32), ellipse: bool) -> MaskPath {
    let (w, h) = (f64::from(source.0), f64::from(source.1));
    let r = 0.2 * w.min(h);
    let (cx, cy) = (w / 2.0, h / 2.0);
    if ellipse {
        MaskPath::ellipse((cx, cy), (r, r))
    } else {
        MaskPath::rect(cx - r, cy - r, cx + r, cy + r)
    }
}

/// 도구 줄: 타원, 4점 다각형, 펜(켜져 있으면 강조색).
fn tools(ui: &mut Ui, app: &KatarinaApp, clip: &Clip, locked: bool, actions: &mut Vec<Action>) {
    let source = app.picture_of(clip).map(|t| t.source);
    let pen_on = app.masks.pen_clip() == Some(clip.id);
    ui.add_enabled_ui(!locked && source.is_some(), |ui| {
        ui.horizontal(|ui| {
            ui.add_space(ICON + 4.0);
            for (icon, tip) in [
                (Icon::Ellipse, t!("타원 마스크 만들기")),
                (Icon::Rectangle, t!("4점 다각형 마스크 만들기")),
                (Icon::Pen, t!("자유 그리기 베지어")),
            ] {
                let (rect, response) = ui.allocate_exact_size(vec2(20.0, 18.0), Sense::click());
                let enabled = ui.is_enabled();
                let on = icon == Icon::Pen && pen_on;
                response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, enabled, on, tip));
                if response.hovered() && enabled {
                    ui.painter()
                        .rect_filled(rect, 3.0, theme::accent().gamma_multiply(0.18));
                }
                let colour = match (enabled, on) {
                    (false, _) => theme::text_faint(),
                    (true, true) => theme::accent(),
                    (true, false) => theme::text_dim(),
                };
                icons::paint(ui.painter(), rect.shrink(3.0), icon, colour);
                if response.on_hover_text(tip).clicked()
                    && let Some(source) = source
                {
                    actions.push(Action::Mask(match icon {
                        Icon::Pen => MaskAction::Pen(clip.id),
                        _ => MaskAction::Create {
                            clip: clip.id,
                            path: default_shape(source, icon == Icon::Ellipse),
                        },
                    }));
                }
            }
        });
    });
}

/// 마스크 모양의 그림: 모두 모서리면 사각형, 꼭짓점이 넷이면 타원, 아니면 펜(FilmCraft와 같다).
fn glyph(path: &MaskPath) -> Icon {
    if path.vertices.iter().all(|v| v.is_corner()) {
        Icon::Rectangle
    } else if path.len() == 4 {
        Icon::Ellipse
    } else {
        Icon::Pen
    }
}

fn open_id(clip: &Clip, mask: &Mask) -> egui::Id {
    egui::Id::unique(("mask-open", clip.id, mask.uid))
}

/// 마스크 하나의 머리 줄과(펼쳐져 있으면) 값 줄들.
fn mask_rows(
    ui: &mut Ui,
    app: &KatarinaApp,
    clip: &Clip,
    mask: &Mask,
    (rate, playhead): (FrameRate, SeqFrame),
    locked: bool,
    actions: &mut Vec<Action>,
) {
    let selected = app.masks.selected == Some((clip.id, mask.uid));
    let open = ui
        .ctx()
        .data(|d| d.get_temp::<bool>(open_id(clip, mask)).unwrap_or(true));
    let edit = |edit: MaskEdit| {
        Action::Mask(MaskAction::Edit {
            clip: clip.id,
            edit,
            dragging: false,
        })
    };
    ui.add_enabled_ui(!locked, |ui| {
        let row = ui.horizontal(|ui| {
            ui.add_space(ICON + 4.0);
            // 펼치기.
            let (twirl, toggle) = ui.allocate_exact_size(vec2(10.0, ICON), Sense::click());
            let enabled = ui.is_enabled();
            let label = tf!("{name} 펼치기", name = mask.name);
            toggle.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, enabled, open, &label));
            let c = twirl.center();
            let points = if open {
                vec![c + vec2(-4.0, -2.0), c + vec2(4.0, -2.0), c + vec2(0.0, 3.0)]
            } else {
                vec![c + vec2(-2.0, -4.0), c + vec2(3.0, 0.0), c + vec2(-2.0, 4.0)]
            };
            ui.painter()
                .add(egui::Shape::convex_polygon(points, theme::text_dim(), Stroke::NONE));
            if toggle.clicked() {
                ui.ctx().data_mut(|d| d.insert_temp(open_id(clip, mask), !open));
            }
            // 모양과 이름: 누르면 고르고, 고른 것을 누르면 놓는다.
            let (shape, _) = ui.allocate_exact_size(vec2(12.0, 12.0), Sense::hover());
            let tint = if selected { theme::accent() } else { theme::text_dim() };
            icons::paint(ui.painter(), shape, glyph(&mask.path), tint);
            let name = ui.add(
                egui::Label::new(RichText::new(&mask.name).color(if selected {
                    theme::text()
                } else {
                    theme::text_dim()
                }))
                .sense(Sense::click()),
            );
            name.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, enabled, selected, &mask.name));
            if name.clicked() {
                let pick = (!selected).then_some((clip.id, mask.uid));
                actions.push(Action::Mask(MaskAction::Select(pick)));
            }
            name.context_menu(|ui| {
                theme::menu_style(ui.style_mut());
                if ui.button(t!("마스크 삭제")).clicked() {
                    actions.push(edit(MaskEdit::Delete { mask: mask.uid }));
                    ui.close();
                }
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add_space(14.0);
                let mut mode = mask.mode;
                let label = tf!("{name} 마스크 모드", name = mask.name);
                let response = egui::ComboBox::from_id_salt(("mask-mode", clip.id, mask.uid))
                    .width(88.0)
                    .selected_text(t_dyn(mode.name()))
                    .show_ui(ui, |ui| {
                        for m in MaskMode::ALL {
                            ui.selectable_value(&mut mode, m, t_dyn(m.name()));
                        }
                    })
                    .response;
                response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, enabled, &label));
                if mode != mask.mode {
                    actions.push(edit(MaskEdit::Change {
                        mask: mask.uid,
                        change: MaskChange::Mode(mode),
                    }));
                }
            });
        });
        let _ = row;
        if !open {
            return;
        }
        for param in MaskParam::ALL {
            value_row(ui, clip, mask, param, (rate, playhead), actions);
        }
        // 반전됨(키프레임이 없다).
        ui.horizontal(|ui| {
            ui.add_space(ICON + 4.0 + 10.0 + ICON + 2.0 * ui.spacing().item_spacing.x);
            super::panels::cell(ui, NAME_W - ICON, RichText::new(t!("반전됨")).color(theme::text_dim()));
            let mut inverted = mask.inverted;
            let response = ui.checkbox(&mut inverted, "");
            let enabled = ui.is_enabled();
            let label = tf!("{name} 반전됨", name = mask.name);
            response.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, enabled, inverted, &label));
            if response.changed() {
                actions.push(edit(MaskEdit::Change {
                    mask: mask.uid,
                    change: MaskChange::Inverted(inverted),
                }));
            }
        });
    });
}

/// 마스크 값 한 줄: 시계, 이름, 값(패스는 없다), 시계가 켜졌으면 ◀ ◆ ▶. 키프레임은 오른쪽 영역에 알린다.
fn value_row(
    ui: &mut Ui,
    clip: &Clip,
    mask: &Mask,
    param: MaskParam,
    (rate, playhead): (FrameRate, SeqFrame),
    actions: &mut Vec<Action>,
) {
    let tick = clip.key_time(playhead, rate);
    let times: Vec<(katarina_core::Tick, katarina_core::keyframe::Interp)> = match param {
        MaskParam::Path => mask.path_keys.iter().map(|k| (k.at, k.interp)).collect(),
        MaskParam::Feather => mask.feather_keys.iter().map(|k| (k.at, k.interp)).collect(),
        MaskParam::Opacity => mask.opacity_keys.iter().map(|k| (k.at, k.interp)).collect(),
        MaskParam::Expansion => mask.expansion_keys.iter().map(|k| (k.at, k.interp)).collect(),
    };
    let animated = !times.is_empty();
    let name = format!("{} {}", mask.name, t_dyn(param.name()));
    let edit = |edit: MaskEdit, dragging: bool| {
        Action::Mask(MaskAction::Edit {
            clip: clip.id,
            edit,
            dragging,
        })
    };
    let row = ui.horizontal(|ui| {
        ui.add_space(ICON + 4.0 + 10.0 + ui.spacing().item_spacing.x);
        let (rect, watch) = ui.allocate_exact_size(vec2(ICON, ICON), Sense::click());
        let enabled = ui.is_enabled();
        watch.widget_info(|| {
            egui::WidgetInfo::selected(
                egui::Role::Button,
                enabled,
                animated,
                tf!("{name} 애니메이션 전환", name),
            )
        });
        super::effect_controls::stopwatch(ui, rect, animated, watch.hovered());
        if watch.on_hover_text(t!("애니메이션 전환")).clicked() {
            actions.push(edit(MaskEdit::ToggleAnimation { mask: mask.uid, param }, false));
        }
        super::panels::cell(
            ui,
            NAME_W - ICON,
            RichText::new(t_dyn(param.name())).color(theme::text_dim()),
        );
        ui.allocate_ui_with_layout(
            vec2(VALUES_W, ICON + 4.0),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.set_min_width(VALUES_W);
                if param == MaskParam::Path {
                    return;
                }
                // 끌기 한 점에 끌기 범위의 1/400(FilmCraft와 같다). 범위 확인은 위젯만 한다.
                let (speed, range, suffix) = match param {
                    MaskParam::Feather => (1.25, 0.0..=10_000.0, " px"),
                    MaskParam::Opacity => (0.25, 0.0..=100.0, " %"),
                    _ => (2.5, -10_000.0..=10_000.0, " px"),
                };
                let now = mask.value_at(param, tick);
                let mut value = now / 10.0;
                let response = ui.add(
                    DragValue::new(&mut value)
                        .speed(speed)
                        .range(range)
                        .fixed_decimals(1)
                        .suffix(suffix),
                );
                let enabled = ui.is_enabled();
                response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::SpinButton, enabled, &name));
                if response.drag_started() {
                    actions.push(Action::EffectsDragStarted);
                }
                let tenths = (value * 10.0).round() as i32;
                if response.changed() && f64::from(tenths) != now.round() {
                    actions.push(edit(
                        MaskEdit::SetValue {
                            mask: mask.uid,
                            param,
                            value: tenths,
                        },
                        response.dragged(),
                    ));
                }
            },
        );
        if !animated {
            return;
        }
        let frames: Vec<i64> = times.iter().map(|(at, _)| clip.key_frame(*at, rate).0).collect();
        let on_key = times.iter().any(|(at, _)| *at == tick);
        let previous = frames.iter().rev().find(|&&f| f < playhead.0).copied();
        let next = frames.iter().find(|&&f| f > playhead.0).copied();
        match super::effect_controls::navigator(ui, &name, previous, on_key, next) {
            Some(Some(frame)) => actions.push(Action::Seek(SeqFrame(frame))),
            Some(None) => actions.push(edit(MaskEdit::ToggleKeyframe { mask: mask.uid, param }, false)),
            None => {}
        }
    });
    super::effect_controls_keys::register_keys(
        ui,
        &name,
        clip,
        rate,
        KeyTarget::Mask { mask: mask.uid, param },
        times.into_iter(),
        row.response.rect.center().y,
    );
}
