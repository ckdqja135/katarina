//! 효과 컨트롤의 고정 효과: 고른 클립의 모션(위치·비율·회전), 불투명도, 볼륨(FilmCraft
//! `crates/ui-egui/src/panels/effect_controls.rs`, 프리미어와 같다).
//!
//! 값은 좌우로 끌거나 눌러서 입력한다. 끄는 동안의 변경은 작업 내역의 한 단계로 합쳐진다. ↺는 그
//! 효과를 기본값으로 되돌린다. 영상 클립에는 모션과 불투명도가, 소리 클립에는 볼륨이 있고, 연결된
//! 영상과 소리를 고르면 모두 보인다. 잠긴 트랙의 클립은 바꿀 수 없다.

use eframe::egui::{self, DragValue, RichText, Ui};
use katarina_core::{
    Clip, ClipId, EffectEdit, Effects, OPACITY_RANGE, POSITION_RANGE, ROTATION_RANGE, SCALE_RANGE, TrackKind,
    VOLUME_RANGE,
};

use super::{Action, KatarinaApp};
use crate::theme;

/// 이름 칸 너비.
const NAME_W: f32 = 96.0;
/// 패널 오른쪽 끝에 떠 있는 스크롤 막대의 자리.
const SCROLL_BAR_SPACE: f32 = 14.0;

/// 고른 클립과 그 트랙이 잠겼는지.
type Picked = Option<(Clip, bool)>;

/// 고른 영상 클립과 소리 클립(연결된 짝 포함).
fn chosen(app: &KatarinaApp) -> (Picked, Picked) {
    let Some(sequence) = app.project.sequence() else {
        return (None, None);
    };
    let picked: Vec<_> = app
        .project
        .selection()
        .iter()
        .filter_map(|id| sequence.clip(*id))
        .collect();
    let first = |kind: TrackKind| {
        picked
            .iter()
            .find(|(t, _)| t.kind == kind)
            .map(|(t, c)| ((*c).clone(), t.locked))
    };
    (first(TrackKind::Video), first(TrackKind::Audio))
}

/// 고른 클립의 고정 효과 칸들. 고른 클립이 없으면 아무것도 그리지 않고 `false`.
pub(super) fn show(ui: &mut Ui, app: &KatarinaApp, actions: &mut Vec<Action>) -> bool {
    let (video, audio) = chosen(app);
    if video.is_none() && audio.is_none() {
        return false;
    }
    let size = app
        .project
        .sequence()
        .map_or((1920, 1080), |s| (s.output().width, s.output().height));
    if let Some((clip, locked)) = video {
        let e = clip.effects;
        let (cx, cy) = e.center(size.0, size.1);
        heading(ui, "모션", !locked && moved(&e) != e, clip.id, moved(&e), actions);
        ui.add_enabled_ui(!locked, |ui| {
            ui.horizontal(|ui| {
                name(ui, "위치");
                let (mut x, mut y) = (cx, cy);
                let rx = number(ui, &mut x, 1.0, POSITION_RANGE, "", "위치 X");
                let ry = number(ui, &mut y, 1.0, POSITION_RANGE, "", "위치 Y");
                let moved = Effects {
                    position: Some((tenths(x), tenths(y))),
                    ..e
                };
                report(clip.id, moved, EffectEdit::Motion, &rx, actions);
                report(clip.id, moved, EffectEdit::Motion, &ry, actions);
            });
            ui.horizontal(|ui| {
                name(ui, "비율");
                let mut scale = f64::from(e.scale) / 10.0;
                let r = number(ui, &mut scale, 0.5, SCALE_RANGE, "", "비율");
                let scaled = Effects {
                    scale: tenths(scale),
                    ..e
                };
                report(clip.id, scaled, EffectEdit::Motion, &r, actions);
            });
            ui.horizontal(|ui| {
                name(ui, "회전");
                let mut rotation = f64::from(e.rotation) / 10.0;
                let r = number(ui, &mut rotation, 0.5, ROTATION_RANGE, "°", "회전");
                let turned = Effects {
                    rotation: tenths(rotation),
                    ..e
                };
                report(clip.id, turned, EffectEdit::Motion, &r, actions);
            });
        });
        let reset = Effects {
            opacity: Effects::default().opacity,
            ..e
        };
        heading(ui, "불투명도", !locked && reset != e, clip.id, reset, actions);
        ui.add_enabled_ui(!locked, |ui| {
            ui.horizontal(|ui| {
                name(ui, "불투명도");
                let mut opacity = f64::from(e.opacity) / 10.0;
                let r = number(ui, &mut opacity, 0.5, OPACITY_RANGE, " %", "불투명도");
                report(
                    clip.id,
                    Effects {
                        opacity: tenths(opacity),
                        ..e
                    },
                    EffectEdit::Opacity,
                    &r,
                    actions,
                );
            });
        });
    }
    if let Some((clip, locked)) = audio {
        let e = clip.effects;
        let reset = Effects { volume: 0, ..e };
        heading(ui, "볼륨", !locked && reset != e, clip.id, reset, actions);
        ui.add_enabled_ui(!locked, |ui| {
            ui.horizontal(|ui| {
                name(ui, "레벨");
                let mut level = f64::from(e.volume) / 10.0;
                let r = number(ui, &mut level, 0.1, VOLUME_RANGE, " dB", "레벨");
                report(
                    clip.id,
                    Effects {
                        volume: tenths(level),
                        ..e
                    },
                    EffectEdit::Volume,
                    &r,
                    actions,
                );
            });
        });
    }
    true
}

/// 모션만 기본값으로 되돌린 효과.
fn moved(e: &Effects) -> Effects {
    let base = Effects::default();
    Effects {
        position: base.position,
        scale: base.scale,
        rotation: base.rotation,
        ..*e
    }
}

/// 0.1 단위 정수로.
fn tenths(value: f64) -> i32 {
    (value * 10.0).round() as i32
}

/// 효과 이름 줄과 ↺(기본값으로, `reset`이 지금과 다를 때만 누를 수 있다).
fn heading(ui: &mut Ui, title: &str, can_reset: bool, clip: ClipId, reset: Effects, actions: &mut Vec<Action>) {
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.label(RichText::new(title).font(theme::semibold(12.0)).color(theme::TEXT));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            // 오른쪽 끝은 스크롤 막대가 떠 있는 자리라 비워 둔다.
            ui.add_space(SCROLL_BAR_SPACE);
            let button = ui
                .add_enabled(can_reset, egui::Button::new("↺").frame(false))
                .on_hover_text("효과 재설정");
            button.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, can_reset, format!("{title} 재설정")));
            if button.clicked() {
                actions.push(Action::SetEffects {
                    clip,
                    effects: reset,
                    edit: EffectEdit::Reset,
                    dragging: false,
                });
            }
        });
    });
}

fn name(ui: &mut Ui, text: &str) {
    super::panels::cell(ui, NAME_W, RichText::new(text).color(theme::TEXT_DIM));
}

/// 끌거나 눌러 입력하는 숫자(소수 한 자리). `range`는 0.1 단위다.
fn number(ui: &mut Ui, value: &mut f64, speed: f64, range: (i32, i32), suffix: &str, label: &str) -> egui::Response {
    let response = ui.add(
        DragValue::new(value)
            .speed(speed)
            .range(f64::from(range.0) / 10.0..=f64::from(range.1) / 10.0)
            .fixed_decimals(1)
            .suffix(suffix),
    );
    let enabled = ui.is_enabled();
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::SpinButton, enabled, label));
    response
}

/// 값이 바뀌었으면 효과를 바꾸는 동작을 넣는다. 끌기를 시작하면 다음 변경이 새 단계가 된다.
fn report(clip: ClipId, effects: Effects, edit: EffectEdit, response: &egui::Response, actions: &mut Vec<Action>) {
    if response.drag_started() {
        actions.push(Action::EffectsDragStarted);
    }
    if response.changed() {
        actions.push(Action::SetEffects {
            clip,
            effects,
            edit,
            dragging: response.dragged(),
        });
    }
}
