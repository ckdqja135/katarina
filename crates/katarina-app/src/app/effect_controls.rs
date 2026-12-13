//! 효과 컨트롤의 고정 효과: 고른 클립의 모션(위치·비율·비율 너비·균일 비율·회전·기준점·깜박임 방지 필터),
//! 불투명도(불투명도·혼합 모드·마스크), 볼륨(바이패스·레벨), 채널
//! 볼륨(바이패스·왼쪽·오른쪽), 패너(밸런스)(FilmCraft `crates/ui-egui/src/panels/effect_controls.rs`, 프리미어와
//! 같다).
//!
//! 값은 좌우로 끌거나 눌러서 입력한다. 끄는 동안의 변경은 작업 내역의 한 단계로 합쳐진다. ↺는 그
//! 효과를 기본값으로 되돌린다. 영상 클립에는 모션과 불투명도가, 소리 클립에는 볼륨·채널 볼륨·패너가 있고,
//! 연결된 영상과 소리를 고르면 모두 보인다. 바이패스는 켜고 끄는 값이라 시계가 없다. 잠긴 트랙의 클립은 바꿀
//! 수 없다.
//!
//! 고정 효과 아래에는 효과 패널에서 적용한 효과가 적용 순서대로 보인다(영상은 불투명도 아래, 소리는 패너
//! 아래). 효과마다 fx 단추(켜기·끄기), 이름, ↺(기본값으로)가 있고, 이름 줄의 오른쪽 클릭 메뉴로 지운다. 매개변수는 숫자를 끌거나 입력하고, 색은 색 견본을 눌러 고르고, 켜고 끄기와 고르기가 있다.
//! 고정 효과와 적용한 효과의 이름 오른쪽 클릭 메뉴 ▸ 사전 설정 저장…은 그 효과(와 고른 다른 효과)를 효과 사전
//! 설정으로 저장한다.
//!
//! 줄마다 왼쪽의 시계를 누르면 그 값이 시간에 따라 바뀐다(키프레임). 보이는 값은 재생 헤드 자리의
//! 값이고, 시계가 켜진 값을 바꾸면 재생 헤드 자리의 키프레임이 된다. 시계가 켜지면 ◀ ◆ ▶(이전
//! 키프레임으로, 넣기·빼기, 다음 키프레임으로)와, 오른쪽 작은 타임라인에 클립 구간의 키프레임(◆)과
//! 재생 헤드가 보인다. ◆를 누르면 그 자리로 간다.
//!
//! 영상 클립(그래픽 제외)에는 불투명도 아래에 시간 다시 매기기가 있다(프리미어와 같다): 속도는 재생 헤드가 든
//! 구간의 속도이고, 시계를 켜면 재생 헤드에 키프레임이 생긴다. 속도 전환은 재생 헤드 자리 키프레임에서 앞 속도가
//! 그 속도로 바뀌는 프레임 수다. 속도/지속 시간을 바꾼 클립에서는 쓸 수 없다.

use eframe::egui::{self, Color32, DragValue, Rect, RichText, Sense, Shape, Stroke, Ui, vec2};
use katarina_core::keyframe_edit::KeyTarget;
use katarina_core::{
    BALANCE_RANGE, Blend, CHANNEL_RANGE, Clip, ClipId, EditCommand, EffectEdit, Effects, Extra, Form, FrameRate, Fx,
    OPACITY_RANGE, POSITION_RANGE, Property, ROTATION_RANGE, SCALE_RANGE, SeqFrame, TrackKind, VOLUME_RANGE,
};
use katarina_i18n::{t, t_dyn, tc, tf};

use super::preset_dialogs::Part;
use super::{Action, KatarinaApp};
use crate::theme;

/// 이름 칸 너비(시계 포함).
const NAME_W: f32 = 96.0;
/// 적용한 효과의 매개변수 이름 칸 너비("(RGB) 입력 검정 레벨"처럼 긴 이름이 많다).
const FX_NAME_W: f32 = 150.0;
/// 시계·◀ ◆ ▶ 단추 하나의 크기.
const ICON: f32 = 16.0;
/// 값 칸의 너비: 줄마다 ◀ ◆ ▶와 키프레임 타임라인이 같은 자리에서 시작한다.
const VALUES_W: f32 = 124.0;
/// 패널 오른쪽 끝에 떠 있는 스크롤 막대의 자리.
const SCROLL_BAR_SPACE: f32 = 14.0;

/// 고른 클립과 그 트랙이 잠겼는지.
type Picked = Option<(Clip, bool)>;

/// 고른 영상 클립과 소리 클립(연결된 짝 포함).
pub(super) fn chosen(app: &KatarinaApp) -> (Picked, Picked) {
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

/// 속성 한 줄을 그리는 데 필요한 것.
struct Line<'a> {
    clip: &'a Clip,
    locked: bool,
    rate: FrameRate,
    playhead: SeqFrame,
}

/// 고른 클립의 고정 효과 칸들. 고른 클립이 없으면 아무것도 그리지 않고 `false`.
pub(super) fn show(ui: &mut Ui, app: &KatarinaApp, actions: &mut Vec<Action>) -> bool {
    let (video, audio) = chosen(app);
    let Some(sequence) = app.project.sequence().filter(|_| video.is_some() || audio.is_some()) else {
        return false;
    };
    let size = (sequence.output().width, sequence.output().height);
    let (rate, playhead) = (sequence.frame_rate(), app.project.playhead());
    // 오른쪽 키프레임 영역은 보이는 첫 클립의 구간이다.
    let first = video.as_ref().or(audio.as_ref()).map(|(c, _)| c).expect("a clip");
    let lane = super::effect_controls_keys::begin(ui, first, rate, playhead, !app.key_clipboard.is_empty());
    super::effect_controls_graph::begin(ui.ctx());
    // 줄은 왼쪽 칸에만 그린다(오른쪽은 키프레임 영역).
    let list_rect = Rect::from_min_max(ui.cursor().min, egui::pos2(lane.left - 4.0, ui.max_rect().bottom()));
    let outer = ui;
    let mut list = outer.new_child(
        egui::UiBuilder::new()
            .max_rect(list_rect)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    let ui = &mut list;
    if let Some((clip, locked)) = &video {
        let line = Line {
            clip,
            locked: *locked,
            rate,
            playhead,
        };
        // 보이는 값은 재생 헤드 자리의 값(키프레임 반영)이다.
        let e = clip.effects_at(playhead, rate);
        let (cx, cy) = e.center(size.0, size.1);
        let selected = app.motion_box == Some(clip.id);
        heading(
            ui,
            (t!("모션"), Part::Motion),
            Some(selected),
            !locked && moved(&e) != e,
            clip.id,
            moved(&e),
            actions,
        );
        property_line(ui, &line, Property::Position, actions, |ui, actions| {
            let (mut x, mut y) = (cx, cy);
            let rx = number(ui, &mut x, 1.0, POSITION_RANGE, "", t!("위치 X"));
            let ry = number(ui, &mut y, 1.0, POSITION_RANGE, "", t!("위치 Y"));
            let moved = Effects {
                position: Some((tenths(x), tenths(y))),
                ..e
            };
            report(clip.id, moved, EffectEdit::Motion, &rx, actions);
            report(clip.id, moved, EffectEdit::Motion, &ry, actions);
        });
        property_line(ui, &line, Property::Scale, actions, |ui, actions| {
            let mut scale = f64::from(e.scale) / 10.0;
            let r = number(ui, &mut scale, 0.5, SCALE_RANGE, "", tc!("motion", "비율"));
            let scaled = Effects {
                scale: tenths(scale),
                ..e
            };
            report(clip.id, scaled, EffectEdit::Motion, &r, actions);
        });
        // 비율 너비: 균일 비율이 켜져 있으면 흐리게 두고 쓰지 않는다(값은 남는다).
        ui.add_enabled_ui(!e.uniform_scale, |ui| {
            property_line(ui, &line, Property::ScaleWidth, actions, |ui, actions| {
                let mut width = f64::from(e.scale_width) / 10.0;
                let r = number(ui, &mut width, 0.5, SCALE_RANGE, "", t!("비율 너비"));
                let widened = Effects {
                    scale_width: tenths(width),
                    ..e
                };
                report(clip.id, widened, EffectEdit::Motion, &r, actions);
            });
        });
        check_line(
            ui,
            *locked,
            t!("균일 비율"),
            t!("균일 비율"),
            e.uniform_scale,
            actions,
            |on| Action::SetEffects {
                clip: clip.id,
                effects: Effects { uniform_scale: on, ..e },
                edit: EffectEdit::Motion,
                dragging: false,
            },
        );
        property_line(ui, &line, Property::Rotation, actions, |ui, actions| {
            let mut rotation = f64::from(e.rotation) / 10.0;
            let r = number(ui, &mut rotation, 0.5, ROTATION_RANGE, "°", t!("회전"));
            let turned = Effects {
                rotation: tenths(rotation),
                ..e
            };
            report(clip.id, turned, EffectEdit::Motion, &r, actions);
        });
        // 기준점은 원본 픽셀의 자리로 보인다(저장은 원본 가운데에서 잰 것).
        let source = app.picture_of(clip).map_or((0, 0), |t| t.source);
        let half = ((source.0 * 5) as i32, (source.1 * 5) as i32);
        property_line(ui, &line, Property::Anchor, actions, |ui, actions| {
            let (mut x, mut y) = e.anchor_px(source);
            let rx = number(ui, &mut x, 1.0, POSITION_RANGE, "", t!("기준점 X"));
            let ry = number(ui, &mut y, 1.0, POSITION_RANGE, "", t!("기준점 Y"));
            let moved = Effects {
                anchor: (tenths(x) - half.0, tenths(y) - half.1),
                ..e
            };
            report(clip.id, moved, EffectEdit::Motion, &rx, actions);
            report(clip.id, moved, EffectEdit::Motion, &ry, actions);
        });
        property_line(ui, &line, Property::AntiFlicker, actions, |ui, actions| {
            // 0.01 단위(0–1).
            let mut value = f64::from(e.anti_flicker) / 100.0;
            let r = ui.add(
                DragValue::new(&mut value)
                    .speed(0.0025)
                    .range(0.0..=1.0)
                    .fixed_decimals(2),
            );
            let enabled = ui.is_enabled();
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::SpinButton, enabled, t!("깜박임 방지 필터")));
            let calmed = Effects {
                anti_flicker: (value * 100.0).round() as i32,
                ..e
            };
            report(clip.id, calmed, EffectEdit::Motion, &r, actions);
        });
        // 불투명도의 재설정은 불투명도와 혼합 모드만 되돌리고 마스크는 둔다(FilmCraft와 같다).
        let reset = Effects {
            opacity: Effects::default().opacity,
            blend: Blend::Normal,
            ..e
        };
        heading(
            ui,
            (t!("불투명도"), Part::Opacity),
            None,
            !locked && reset != e,
            clip.id,
            reset,
            actions,
        );
        property_line(ui, &line, Property::Opacity, actions, |ui, actions| {
            let mut opacity = f64::from(e.opacity) / 10.0;
            let r = number(ui, &mut opacity, 0.5, OPACITY_RANGE, " %", t!("불투명도"));
            let faded = Effects {
                opacity: tenths(opacity),
                ..e
            };
            report(clip.id, faded, EffectEdit::Opacity, &r, actions);
        });
        blend_line(ui, *locked, clip.id, e, actions);
        super::effect_controls_masks::show(ui, app, clip, *locked, actions);
        if clip.graphic.is_none() {
            remap_lines(ui, &line, actions);
        }
        applied(ui, &line, actions);
        // 그래픽 클립의 레이어들(텍스트·모양).
        super::graphics_panel::effect_controls(ui, app, clip, *locked, actions);
    }
    if let Some((clip, locked)) = &audio {
        let line = Line {
            clip,
            locked: *locked,
            rate,
            playhead,
        };
        let e = clip.effects_at(playhead, rate);
        // 볼륨: 바이패스, 레벨.
        let reset = Effects {
            volume: 0,
            volume_bypass: false,
            ..e
        };
        heading(
            ui,
            (t!("볼륨"), Part::Volume),
            None,
            !locked && reset != e,
            clip.id,
            reset,
            actions,
        );
        bypass_line(ui, *locked, t!("볼륨 바이패스"), e.volume_bypass, actions, |on| {
            Action::SetEffects {
                clip: clip.id,
                effects: Effects { volume_bypass: on, ..e },
                edit: EffectEdit::Volume,
                dragging: false,
            }
        });
        property_line(ui, &line, Property::Volume, actions, |ui, actions| {
            let mut level = f64::from(e.volume) / 10.0;
            let r = number(ui, &mut level, 0.1, VOLUME_RANGE, " dB", t!("레벨"));
            let louder = Effects {
                volume: tenths(level),
                ..e
            };
            report(clip.id, louder, EffectEdit::Volume, &r, actions);
        });
        // 채널 볼륨: 바이패스, 왼쪽, 오른쪽(FilmCraft와 같이 끌기 한 점에 0.165dB).
        let reset = Effects {
            channel: (0, 0),
            channel_bypass: false,
            ..e
        };
        heading(
            ui,
            (t!("채널 볼륨"), Part::ChannelVolume),
            None,
            !locked && reset != e,
            clip.id,
            reset,
            actions,
        );
        bypass_line(
            ui,
            *locked,
            t!("채널 볼륨 바이패스"),
            e.channel_bypass,
            actions,
            |on| Action::SetEffects {
                clip: clip.id,
                effects: Effects {
                    channel_bypass: on,
                    ..e
                },
                edit: EffectEdit::ChannelVolume,
                dragging: false,
            },
        );
        for (property, side) in [(Property::ChannelLeft, 0), (Property::ChannelRight, 1)] {
            property_line(ui, &line, property, actions, |ui, actions| {
                let mut db = f64::from(if side == 0 { e.channel.0 } else { e.channel.1 }) / 10.0;
                let r = number(ui, &mut db, 0.165, CHANNEL_RANGE, " dB", t_dyn(property.name()));
                let mut channel = e.channel;
                *(if side == 0 { &mut channel.0 } else { &mut channel.1 }) = tenths(db);
                report(
                    clip.id,
                    Effects { channel, ..e },
                    EffectEdit::ChannelVolume,
                    &r,
                    actions,
                );
            });
        }
        // 패너: 밸런스(바이패스가 없다).
        let reset = Effects { balance: 0, ..e };
        heading(
            ui,
            (t!("패너"), Part::Panner),
            None,
            !locked && reset != e,
            clip.id,
            reset,
            actions,
        );
        property_line(ui, &line, Property::Balance, actions, |ui, actions| {
            let mut balance = f64::from(e.balance) / 10.0;
            let r = number(ui, &mut balance, 0.5, BALANCE_RANGE, "", t!("밸런스"));
            let panned = Effects {
                balance: tenths(balance),
                ..e
            };
            report(clip.id, panned, EffectEdit::Panner, &r, actions);
        });
        applied(ui, &line, actions);
    }
    let shown: Vec<&Clip> = video.iter().chain(audio.iter()).map(|(c, _)| c).collect();
    let used = list.min_rect();
    outer.advance_cursor_after_rect(used);
    super::effect_controls_keys::finish(outer, &app.project, &shown, used.bottom(), actions);
    true
}

/// 클립에 적용한 효과들: 효과마다 이름 줄과 매개변수 줄. 값은 재생 헤드 자리의 값(키프레임 반영)이다.
fn applied(ui: &mut Ui, line: &Line<'_>, actions: &mut Vec<Action>) {
    let (clip, locked, rate, playhead) = (line.clip, line.locked, line.rate, line.playhead);
    let here = clip.key_time(playhead, rate);
    for (index, keyed) in clip.fx.iter().enumerate() {
        let fx = &keyed.at(here);
        let name = t_dyn(fx.kind.name());
        let edit = |command| Action::Edit(Box::new(command));
        ui.add_space(6.0);
        ui.add_enabled_ui(!locked, |ui| {
            ui.horizontal(|ui| {
                // fx 단추: 켜져 있으면 밝고, 끄면 흐리고 빗금이 그어진다(FilmCraft와 같다).
                let label = RichText::new("fx").font(theme::semibold(11.0)).color(if fx.enabled {
                    theme::text()
                } else {
                    theme::text_faint()
                });
                let toggle = ui
                    .add(egui::Button::new(label).frame(false).min_size(vec2(ICON + 4.0, ICON)))
                    .on_hover_text(t!("효과 켜기/끄기"));
                let enabled = ui.is_enabled();
                toggle.widget_info(|| {
                    egui::WidgetInfo::selected(egui::Role::Button, enabled, fx.enabled, tf!("{name} 켜기/끄기", name))
                });
                if !fx.enabled {
                    let r = toggle.rect.shrink2(vec2(3.0, 3.0));
                    ui.painter()
                        .line_segment([r.left_bottom(), r.right_top()], Stroke::new(1.0, theme::text_faint()));
                }
                if toggle.clicked() {
                    actions.push(edit(EditCommand::ToggleFx { clip: clip.id, index }));
                }
                let color = if fx.enabled { theme::text() } else { theme::text_faint() };
                // 이름의 오른쪽 클릭 메뉴: 지우기(FilmCraft와 같다).
                let title = ui.add(
                    egui::Label::new(RichText::new(name).font(theme::semibold(12.0)).color(color))
                        .sense(Sense::click()),
                );
                title.context_menu(|ui| {
                    theme::menu_style(ui.style_mut());
                    if ui.button(t!("지우기")).clicked() {
                        actions.push(edit(EditCommand::RemoveFx { clip: clip.id, index }));
                        ui.close();
                    }
                    save_preset_button(ui, clip.id, Part::Fx(index), actions);
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add_space(SCROLL_BAR_SPACE);
                    let can_reset = ui.is_enabled() && !keyed.is_default();
                    let reset = ui
                        .add_enabled(can_reset, egui::Button::new("↺").frame(false))
                        .on_hover_text(t!("효과 재설정"));
                    reset.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::Role::Button, can_reset, tf!("{name} 재설정", name))
                    });
                    if reset.clicked() {
                        let defaults = Fx::new(fx.kind).values;
                        actions.push(Action::SetFx {
                            clip: clip.id,
                            index,
                            values: defaults,
                            reset: true,
                            dragging: false,
                        });
                    }
                });
            });
            for (p, param) in fx.kind.params().iter().enumerate() {
                let label = format!("{name} {}", t_dyn(param.name));
                let animated = keyed.is_animated(p);
                // 숫자 매개변수에 키프레임이 있으면 그래프를 열 수 있다.
                let graphed = animated && matches!(param.form, Form::Number { .. });
                let target = KeyTarget::Fx { index, param: p };
                let row = ui.horizontal(|ui| {
                    graph_twirl(ui, graphed, clip.id, target, &label);
                    // 시계: 렌더가 프레임마다 따르는 매개변수만.
                    let (rect, watch) = ui.allocate_exact_size(vec2(ICON, ICON), Sense::click());
                    if fx.kind.animates(p) {
                        let enabled = ui.is_enabled();
                        watch.widget_info(|| {
                            egui::WidgetInfo::selected(
                                egui::Role::Button,
                                enabled,
                                animated,
                                tf!("{label} 애니메이션 전환", label),
                            )
                        });
                        stopwatch(ui, rect, animated, watch.hovered());
                        if watch.on_hover_text(t!("애니메이션 전환")).clicked() {
                            actions.push(edit(EditCommand::ToggleFxAnimation {
                                clip: clip.id,
                                index,
                                param: p,
                                at: playhead,
                            }));
                        }
                    }
                    super::panels::cell(
                        ui,
                        FX_NAME_W - TWIRL_W - ui.spacing().item_spacing.x,
                        RichText::new(t_dyn(param.name)).color(theme::text_dim()),
                    );
                    // 곡선·휠·LUT은 색 보정 패널에서 바꾸고, 여기서는 상태만 보인다(FilmCraft와 같다).
                    let summary = match param.form {
                        Form::Curve { hue } => {
                            let points = fx.curve(p);
                            let plain = if hue {
                                points.is_empty()
                            } else {
                                points == Fx::new(fx.kind).curve(p)
                            };
                            Some(if plain {
                                t!("기본값").to_string()
                            } else {
                                tf!("사용자 정의(점 {n}개)", n = points.len())
                            })
                        }
                        Form::Wheel => {
                            let (x, y) = fx.point(p);
                            Some(format!("{:.2}, {:.2}", f64::from(x) / 1000.0, f64::from(y) / 1000.0))
                        }
                        Form::Lut => Some(fx.lut(p).map_or(t!("없음").to_string(), |(name, _)| name.to_string())),
                        _ => None,
                    };
                    if let Some(text) = summary {
                        let r = ui.label(RichText::new(text).color(theme::text_dim()));
                        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &label));
                        return;
                    }
                    // 글자: 고치는 동안은 따로 두고 칸을 떠날 때 바꾼다(되돌리기 한 번, FilmCraft와 같다).
                    if let Form::Text { .. } = param.form {
                        let id = egui::Id::unique(("fx-text", clip.id, index, p));
                        let current = fx.text(p);
                        let mut draft = ui
                            .data_mut(|d| d.get_temp::<String>(id))
                            .unwrap_or_else(|| current.to_string());
                        let enabled = ui.is_enabled();
                        let field = ui.add(egui::TextEdit::singleline(&mut draft).desired_width(160.0));
                        field.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, enabled, &label));
                        if field.lost_focus() {
                            if draft != current {
                                actions.push(Action::SetFxExtra {
                                    clip: clip.id,
                                    index,
                                    param: p,
                                    extra: Some(Extra::Text(draft)),
                                    dragging: false,
                                });
                            }
                            ui.data_mut(|d| d.remove::<String>(id));
                        } else if field.has_focus() {
                            ui.data_mut(|d| d.insert_temp(id, draft));
                        } else {
                            ui.data_mut(|d| d.remove::<String>(id));
                        }
                        return;
                    }
                    let mut value = fx.value(p);
                    let (response, done) = parameter(ui, param.form, &mut value, &label);
                    if response.drag_started() {
                        actions.push(Action::EffectsDragStarted);
                    }
                    if done && value != fx.value(p) {
                        let mut values: Vec<i32> = (0..fx.kind.params().len()).map(|i| fx.value(i)).collect();
                        values[p] = value;
                        actions.push(Action::SetFx {
                            clip: clip.id,
                            index,
                            values,
                            reset: false,
                            dragging: response.dragged(),
                        });
                    }
                    if !animated {
                        return;
                    }
                    // ◀ ◆ ▶
                    let keys = &keyed.keys[&p];
                    let frames: Vec<i64> = keys.iter().map(|k| clip.key_frame(k.at, rate).0).collect();
                    let on_key = keys.iter().any(|k| k.at == here);
                    let previous = frames.iter().rev().find(|&&f| f < playhead.0).copied();
                    let next = frames.iter().find(|&&f| f > playhead.0).copied();
                    match navigator(ui, &label, previous, on_key, next) {
                        Some(Some(frame)) => actions.push(Action::Seek(SeqFrame(frame))),
                        Some(None) => actions.push(edit(EditCommand::ToggleFxKeyframe {
                            clip: clip.id,
                            index,
                            param: p,
                            at: playhead,
                        })),
                        None => {}
                    }
                });
                // 키프레임은 오른쪽 영역에 그린다.
                if animated {
                    super::effect_controls_keys::register_keys(
                        ui,
                        &label,
                        clip,
                        rate,
                        target,
                        keyed.keys[&p].iter().map(|k| (k.at, k.interp)),
                        row.response.rect.center().y,
                    );
                }
                // 그래프 두 줄(값, 속력).
                if graphed
                    && super::effect_controls_graph::is_open(ui.ctx(), clip.id, target)
                    && let Some(lane) = super::effect_controls_keys::bounds(ui.ctx())
                {
                    super::effect_controls_graph::fx_rows(ui, clip, rate, (index, p), &label, lane);
                }
            }
        });
    }
}

/// 매개변수 하나의 입력 칸. 바뀌었으면 `true`를 함께 돌려준다.
fn parameter(ui: &mut Ui, form: Form, value: &mut i32, label: &str) -> (egui::Response, bool) {
    let enabled = ui.is_enabled();
    match form {
        Form::Number {
            min,
            max,
            soft,
            decimals,
            unit,
        } => {
            let scale = 10f64.powi(i32::from(decimals));
            let mut real = f64::from(*value) / scale;
            // 끌기 한 점에 끌기 범위의 1/400(FilmCraft와 같다).
            let span = f64::from(soft.1 - soft.0) / scale;
            let response = ui.add(
                DragValue::new(&mut real)
                    .range(f64::from(min) / scale..=f64::from(max) / scale)
                    .speed((span / 400.0).max(1.0 / scale))
                    .fixed_decimals(usize::from(decimals))
                    .suffix(t_dyn(unit)),
            );
            response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::SpinButton, enabled, label));
            *value = (real * scale).round() as i32;
            let changed = response.changed();
            (response, changed)
        }
        Form::Check => {
            let mut on = *value != 0;
            let response = ui.checkbox(&mut on, "");
            response.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, enabled, on, label));
            *value = i32::from(on);
            let changed = response.changed();
            (response, changed)
        }
        Form::Color => {
            let mut rgb = [16, 8, 0].map(|shift| ((*value >> shift) & 0xFF) as u8);
            let response = egui::color_picker::color_edit_button_srgb(ui, &mut rgb);
            response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ColorWell, enabled, label));
            *value = (i32::from(rgb[0]) << 16) | (i32::from(rgb[1]) << 8) | i32::from(rgb[2]);
            let changed = response.changed();
            (response, changed)
        }
        Form::Choice(names) => {
            let mut chosen = *value as usize;
            let response = egui::ComboBox::from_id_salt(("fx-choice", label))
                .selected_text(names.get(chosen).copied().map(t_dyn).unwrap_or_default())
                .show_index(ui, &mut chosen, names.len(), |i| t_dyn(names[i]));
            response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, enabled, label));
            *value = chosen as i32;
            let changed = response.changed();
            (response, changed)
        }
        Form::Curve { .. } | Form::Wheel | Form::Lut | Form::Text { .. } => (ui.label(""), false),
    }
}

/// 바이패스 줄: 이름("바이패스")과 값 칸의 체크 상자. 시계가 없다(키프레임이 없다, FilmCraft와 같다).
/// 누르면 `make`가 만든 동작을 넣는다.
fn bypass_line(
    ui: &mut Ui,
    locked: bool,
    label: &str,
    on: bool,
    actions: &mut Vec<Action>,
    make: impl FnOnce(bool) -> Action,
) {
    check_line(ui, locked, t!("바이패스"), label, on, actions, make);
}

/// 혼합 모드 줄: 이름과 고르기(27개, 키프레임이 없다).
fn blend_line(ui: &mut Ui, locked: bool, clip: ClipId, e: Effects, actions: &mut Vec<Action>) {
    ui.add_enabled_ui(!locked, |ui| {
        ui.horizontal(|ui| {
            let gap = ui.spacing().item_spacing.x;
            ui.add_space(ICON + gap);
            super::panels::cell(
                ui,
                NAME_W - ICON - gap,
                RichText::new(t!("혼합 모드")).color(theme::text_dim()),
            );
            let mut chosen = e.blend;
            let enabled = ui.is_enabled();
            let response = egui::ComboBox::from_id_salt(("blend-mode", clip))
                .width(130.0)
                .selected_text(t_dyn(chosen.name()))
                .show_ui(ui, |ui| {
                    for b in Blend::ALL {
                        ui.selectable_value(&mut chosen, b, t_dyn(b.name()));
                    }
                })
                .response;
            response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, enabled, t!("혼합 모드")));
            if chosen != e.blend {
                actions.push(Action::SetEffects {
                    clip,
                    effects: Effects { blend: chosen, ..e },
                    edit: EffectEdit::Opacity,
                    dragging: false,
                });
            }
        });
    });
}

/// 켜고 끄는 줄: 이름(`text`)과 값 칸의 체크 상자(접근성 이름 `label`). 시계가 없다. 누르면 `make`가 만든 동작을
/// 넣는다.
fn check_line(
    ui: &mut Ui,
    locked: bool,
    text: &str,
    label: &str,
    on: bool,
    actions: &mut Vec<Action>,
    make: impl FnOnce(bool) -> Action,
) {
    ui.add_enabled_ui(!locked, |ui| {
        ui.horizontal(|ui| {
            let gap = ui.spacing().item_spacing.x;
            ui.add_space(ICON + gap);
            super::panels::cell(ui, NAME_W - ICON - gap, RichText::new(text).color(theme::text_dim()));
            let mut value = on;
            let response = ui.checkbox(&mut value, "");
            let enabled = ui.is_enabled();
            response.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, enabled, value, label));
            if response.changed() {
                actions.push(make(value));
            }
        });
    });
}

/// 속성 한 줄: 시계, 이름, 값(`values`), 시계가 켜졌으면 ◀ ◆ ▶, 오른쪽에 키프레임 타임라인.
fn property_line(
    ui: &mut Ui,
    line: &Line<'_>,
    property: Property,
    actions: &mut Vec<Action>,
    values: impl FnOnce(&mut Ui, &mut Vec<Action>),
) {
    let (clip, rate, playhead) = (line.clip, line.rate, line.playhead);
    let name = t_dyn(property.name());
    let keys: Vec<i64> = clip
        .keyframes
        .of(property)
        .iter()
        .map(|k| clip.key_frame(k.at, rate).0)
        .collect();
    let animated = !keys.is_empty();
    // 그래프는 0.1 단위 값만 그린다(깜박임 방지 필터는 0.01 단위라 없다).
    let graphed = animated && property != Property::AntiFlicker;
    let edit = |command| Action::Edit(Box::new(command));
    let row = ui.add_enabled_ui(!line.locked, |ui| {
        ui.horizontal(|ui| {
            graph_twirl(ui, graphed, clip.id, KeyTarget::Intrinsic(property), name);
            // 시계: 키프레임 켜기·끄기.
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
            stopwatch(ui, rect, animated, watch.hovered());
            if watch.on_hover_text(t!("애니메이션 전환")).clicked() {
                actions.push(edit(EditCommand::ToggleAnimation {
                    clip: clip.id,
                    property,
                    at: playhead,
                }));
            }
            super::panels::cell(
                ui,
                NAME_W - ICON - ui.spacing().item_spacing.x,
                RichText::new(name).color(theme::text_dim()),
            );
            ui.allocate_ui_with_layout(
                vec2(VALUES_W, ICON + 4.0),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    ui.set_min_width(VALUES_W);
                    values(ui, actions);
                },
            );
            if !animated {
                return;
            }
            // ◀ ◆ ▶
            let here = clip.key_time(playhead, rate);
            let on_key = clip.keyframes.of(property).iter().any(|k| k.at == here);
            let previous = keys.iter().rev().find(|&&f| f < playhead.0).copied();
            let next = keys.iter().find(|&&f| f > playhead.0).copied();
            match navigator(ui, name, previous, on_key, next) {
                Some(Some(frame)) => actions.push(Action::Seek(SeqFrame(frame))),
                Some(None) => actions.push(edit(EditCommand::ToggleKeyframe {
                    clip: clip.id,
                    property,
                    at: playhead,
                })),
                None => {}
            }
        });
    });
    // 키프레임은 오른쪽 영역에 그린다.
    super::effect_controls_keys::register_keys(
        ui,
        name,
        clip,
        rate,
        katarina_core::keyframe_edit::KeyTarget::Intrinsic(property),
        clip.keyframes.of(property).iter().map(|k| (k.at, k.interp)),
        row.response.rect.center().y,
    );
    // 그래프 두 줄(값, 속력).
    if graphed
        && super::effect_controls_graph::is_open(ui.ctx(), clip.id, KeyTarget::Intrinsic(property))
        && let Some(lane) = super::effect_controls_keys::bounds(ui.ctx())
    {
        super::effect_controls_graph::rows(ui, clip, rate, property, lane);
    }
}

/// 시간 다시 매기기의 이름과 속도·속도 전환 줄(접근성 이름은 "시간 다시 매기기 속도", "속도 전환").
fn remap_lines(ui: &mut Ui, line: &Line<'_>, actions: &mut Vec<Action>) {
    let name = t!("시간 다시 매기기 속도");
    let (clip, rate, playhead) = (line.clip, line.rate, line.playhead);
    // 이름은 다른 효과의 이름(고를 수 있는 글자)과 같은 자리에서 시작한다.
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.add_space(ui.spacing().button_padding.x);
        ui.label(
            RichText::new(t!("시간 다시 매기기"))
                .font(theme::semibold(12.0))
                .color(theme::text()),
        );
    });
    let remap = clip.remap.as_ref();
    let animated = remap.is_some();
    let here = clip.key_time(playhead, rate);
    let keys: Vec<i64> = remap.map_or_else(Vec::new, |r| {
        r.keys.iter().map(|k| clip.key_frame(k.at, rate).0).collect()
    });
    let on_key = remap.zip(clip.remap_key_at(playhead, rate)).map(|(r, i)| &r.keys[i]);
    let edit = |command| Action::Edit(Box::new(command));
    let usable = !line.locked && clip.pace.is_normal();
    let lead = TWIRL_W + ICON + ui.spacing().item_spacing.x;
    let row = ui.add_enabled_ui(usable, |ui| {
        ui.horizontal(|ui| {
            ui.allocate_exact_size(vec2(TWIRL_W, ICON), Sense::hover());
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
            stopwatch(ui, rect, animated, watch.hovered());
            let hint = if clip.pace.is_normal() {
                t!("애니메이션 전환")
            } else {
                t!("속도/지속 시간을 바꾼 클립에는 쓸 수 없습니다")
            };
            if watch.on_hover_text(hint).clicked() {
                actions.push(edit(EditCommand::ToggleRemap {
                    clip: clip.id,
                    at: playhead,
                }));
            }
            super::panels::cell(
                ui,
                NAME_W - ICON - ui.spacing().item_spacing.x,
                RichText::new(t!("속도")).color(theme::text_dim()),
            );
            ui.allocate_ui_with_layout(
                vec2(VALUES_W, ICON + 4.0),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    ui.set_min_width(VALUES_W);
                    let segment = remap.map_or(0, |r| r.segment_at(here));
                    let speed = remap.map_or(katarina_core::FULL_SPEED, |r| r.segment_speed(segment));
                    let mut percent = f64::from(speed) / 100.0;
                    let r = ui.add_enabled(
                        animated,
                        DragValue::new(&mut percent)
                            .speed(1.0)
                            .range(0.01..=10_000.0)
                            .fixed_decimals(2)
                            .suffix(" %"),
                    );
                    let enabled = ui.is_enabled() && animated;
                    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::SpinButton, enabled, name));
                    // 끄는 동안은 끌기를 시작한 구간을 바꾼다(길이가 바뀌어 재생 헤드가 다른 구간에 들어가도).
                    let id = egui::Id::unique(("remap-segment", clip.id));
                    if r.drag_started() {
                        actions.push(Action::EffectsDragStarted);
                        ui.data_mut(|d| d.insert_temp(id, segment));
                    }
                    let segment = if r.dragged() {
                        ui.data(|d| d.get_temp(id)).unwrap_or(segment)
                    } else {
                        segment
                    };
                    if r.changed() {
                        actions.push(Action::EditEffect(
                            Box::new(EditCommand::SetRemapSpeed {
                                clip: clip.id,
                                segment,
                                speed: (percent * 100.0).round() as u32,
                            }),
                            r.dragged(),
                        ));
                    }
                },
            );
            if !animated {
                return;
            }
            let previous = keys.iter().rev().find(|&&f| f < playhead.0).copied();
            let next = keys.iter().find(|&&f| f > playhead.0).copied();
            match navigator(ui, name, previous, on_key.is_some(), next) {
                Some(Some(frame)) => actions.push(Action::Seek(SeqFrame(frame))),
                Some(None) => actions.push(edit(EditCommand::ToggleRemapKey {
                    clip: clip.id,
                    at: playhead,
                })),
                None => {}
            }
        });
    });
    super::effect_controls_keys::register_marks(ui, clip.id, &keys, row.response.rect.center().y);
    if !animated {
        return;
    }
    // 속도 전환: 재생 헤드 자리의 키프레임에서만 바꿀 수 있다.
    ui.add_enabled_ui(usable && on_key.is_some(), |ui| {
        ui.horizontal(|ui| {
            ui.allocate_exact_size(vec2(lead, ICON), Sense::hover());
            super::panels::cell(
                ui,
                NAME_W - ICON - ui.spacing().item_spacing.x,
                RichText::new(t!("속도 전환")).color(theme::text_dim()),
            );
            let mut ramp = on_key.map_or(0, |k| k.ramp);
            let r = ui.add(
                DragValue::new(&mut ramp)
                    .speed(0.5)
                    .range(0..=katarina_core::MAX_RAMP)
                    .suffix(t!(" 프레임")),
            );
            let enabled = ui.is_enabled();
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::SpinButton, enabled, t!("속도 전환")));
            if r.drag_started() {
                actions.push(Action::EffectsDragStarted);
            }
            if r.changed() {
                actions.push(Action::EditEffect(
                    Box::new(EditCommand::SetRemapRamp {
                        clip: clip.id,
                        at: playhead,
                        ramp,
                    }),
                    r.dragged(),
                ));
            }
        });
    });
    // 그 키프레임의 속도 전환 곡선, 정지 구간, 거꾸로 재생(프리미어는 타임라인에서 키프레임을 끌어 만든다).
    use katarina_core::RemapKeyChange;
    let key = clip.remap_key_at(playhead, rate);
    let reverse_limit = remap.zip(key).map_or(0, |(r, key)| r.reverse_limit(key, rate));
    let rows = [
        (
            t!("전환 곡선"),
            on_key.map_or(0, |k| i64::from(k.ease)),
            100,
            " %",
            (|v| RemapKeyChange::Ease(v as u8)) as fn(i64) -> RemapKeyChange,
        ),
        (
            t!("정지 구간"),
            on_key.map_or(0, |k| k.hold),
            katarina_core::MAX_PAUSE,
            t!(" 프레임"),
            RemapKeyChange::Hold,
        ),
        // 거꾸로 재생은 앞 키프레임과 원본의 처음을 넘지 않는다.
        (
            t!("거꾸로 재생"),
            on_key.map_or(0, |k| k.reverse).min(reverse_limit),
            reverse_limit,
            t!(" 프레임"),
            RemapKeyChange::Reverse,
        ),
    ];
    for (k, (name, mut value, most, suffix, change)) in rows.into_iter().enumerate() {
        // 곡선(첫 줄)은 속도 전환이 있어야 쓴다.
        let on = usable && key.is_some() && (k > 0 || on_key.is_some_and(|k| k.ramp > 0));
        ui.add_enabled_ui(on, |ui| {
            ui.horizontal(|ui| {
                ui.allocate_exact_size(vec2(lead, ICON), Sense::hover());
                super::panels::cell(
                    ui,
                    NAME_W - ICON - ui.spacing().item_spacing.x,
                    RichText::new(name).color(theme::text_dim()),
                );
                let r = ui.add(DragValue::new(&mut value).speed(0.5).range(0..=most).suffix(suffix));
                let enabled = ui.is_enabled();
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::SpinButton, enabled, name));
                if r.drag_started() {
                    actions.push(Action::EffectsDragStarted);
                }
                if let (true, Some(key)) = (r.changed(), key) {
                    actions.push(Action::EditEffect(
                        Box::new(EditCommand::SetRemapKey {
                            clip: clip.id,
                            key,
                            change: change(value),
                        }),
                        r.dragged(),
                    ));
                }
            });
        });
    }
}

/// 그래프 표시 단추(▸·▾)의 너비.
const TWIRL_W: f32 = 12.0;

/// 그래프 표시 단추: `shown`이면(키프레임이 있는 숫자 줄) 그린다. 자리는 늘 잡는다.
fn graph_twirl(ui: &mut Ui, shown: bool, clip: ClipId, target: KeyTarget, name: &str) {
    let (twirl, response) = ui.allocate_exact_size(vec2(TWIRL_W, ICON), Sense::click());
    if !shown {
        return;
    }
    let open = super::effect_controls_graph::is_open(ui.ctx(), clip, target);
    let enabled = ui.is_enabled();
    response
        .widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, enabled, open, tf!("{name} 그래프 표시", name)));
    let c = twirl.center();
    let points = if open {
        vec![c + vec2(-4.0, -2.0), c + vec2(4.0, -2.0), c + vec2(0.0, 3.0)]
    } else {
        vec![c + vec2(-2.0, -4.0), c + vec2(3.0, 0.0), c + vec2(-2.0, 4.0)]
    };
    ui.painter().add(Shape::convex_polygon(
        points,
        tint(enabled, response.hovered()),
        Stroke::NONE,
    ));
    if response.on_hover_text(t!("그래프 표시")).clicked() {
        super::effect_controls_graph::toggle(ui.ctx(), clip, target);
    }
}

/// ◀ ◆ ▶: 이전 키프레임(시퀀스 프레임), 재생 헤드에 키프레임이 있는지, 다음 키프레임. 누른 것을 돌려준다:
/// `Some(Some(프레임))`은 그리로 가기, `Some(None)`은 ◆(키프레임 추가/제거).
pub(super) fn navigator(
    ui: &mut Ui,
    name: &str,
    previous: Option<i64>,
    on_key: bool,
    next: Option<i64>,
) -> Option<Option<i64>> {
    let mut clicked = None;
    for (what, target, shape) in [
        (t!("이전 키프레임"), previous, Glyph::Left),
        (t!("키프레임 추가/제거"), None, Glyph::Diamond(on_key)),
        (t!("다음 키프레임"), next, Glyph::Right),
    ] {
        let can = matches!(shape, Glyph::Diamond(_)) || target.is_some();
        let (rect, response) = ui.allocate_exact_size(vec2(ICON, ICON), Sense::click());
        let enabled = ui.is_enabled() && can;
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, format!("{name} {what}")));
        glyph(ui, rect, shape, enabled, response.hovered());
        if enabled && response.on_hover_text(what).clicked() {
            clicked = Some(target);
        }
    }
    clicked
}

#[derive(Clone, Copy)]
enum Glyph {
    Left,
    Right,
    /// 채운 ◆면 재생 헤드 자리에 키프레임이 있다.
    Diamond(bool),
}

fn tint(enabled: bool, hovered: bool) -> Color32 {
    match (enabled, hovered) {
        (false, _) => theme::text_faint(),
        (true, true) => theme::text(),
        (true, false) => theme::text_dim(),
    }
}

/// 시계: 원과 바늘. 켜지면 파랗다.
pub(super) fn stopwatch(ui: &Ui, rect: Rect, on: bool, hovered: bool) {
    let painter = ui.painter();
    let color = if on {
        theme::accent()
    } else {
        tint(ui.is_enabled(), hovered)
    };
    let c = rect.center() + vec2(0.0, 1.0);
    painter.circle_stroke(c, 5.0, Stroke::new(1.2, color));
    painter.line_segment([c, c + vec2(0.0, -3.5)], Stroke::new(1.2, color));
    painter.line_segment([c + vec2(-1.5, -7.5), c + vec2(1.5, -7.5)], Stroke::new(1.2, color));
}

fn glyph(ui: &Ui, rect: Rect, shape: Glyph, enabled: bool, hovered: bool) {
    let painter = ui.painter();
    let (c, color) = (rect.center(), tint(enabled, hovered));
    match shape {
        Glyph::Left | Glyph::Right => {
            let d = if matches!(shape, Glyph::Left) { -1.0 } else { 1.0 };
            let points = vec![
                c + vec2(3.5 * d, 0.0),
                c + vec2(-2.5 * d, -4.0),
                c + vec2(-2.5 * d, 4.0),
            ];
            painter.add(Shape::convex_polygon(points, color, Stroke::NONE));
        }
        Glyph::Diamond(filled) => {
            let points = vec![
                c + vec2(0.0, -4.5),
                c + vec2(4.5, 0.0),
                c + vec2(0.0, 4.5),
                c + vec2(-4.5, 0.0),
            ];
            if filled {
                painter.add(Shape::convex_polygon(points, color, Stroke::NONE));
            } else {
                painter.add(Shape::closed_line(points, Stroke::new(1.2, color)));
            }
        }
    }
}

/// 모션만 기본값으로 되돌린 효과.
fn moved(e: &Effects) -> Effects {
    let base = Effects::default();
    Effects {
        position: base.position,
        scale: base.scale,
        scale_width: base.scale_width,
        uniform_scale: base.uniform_scale,
        rotation: base.rotation,
        anchor: base.anchor,
        anti_flicker: base.anti_flicker,
        ..*e
    }
}

/// 0.1 단위 정수로.
fn tenths(value: f64) -> i32 {
    (value * 10.0).round() as i32
}

/// 효과 이름 줄과 ↺(기본값으로, `reset`이 지금과 다를 때만 누를 수 있다). 이름을 누르면 그 효과를
/// 고른다: 모션(`motion`이 고른 상태)을 고르면 프로그램 모니터에 모션 상자가 그려지고, 다시 누르거나
/// 다른 효과를 고르면 놓는다.
#[allow(clippy::too_many_arguments)]
fn heading(
    ui: &mut Ui,
    (title, part): (&str, Part),
    motion: Option<bool>,
    can_reset: bool,
    clip: ClipId,
    reset: Effects,
    actions: &mut Vec<Action>,
) {
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        let text = RichText::new(title).font(theme::semibold(12.0)).color(theme::text());
        let label = ui.selectable_label(motion == Some(true), text);
        if label.clicked() {
            actions.push(Action::SelectMotion((motion == Some(false)).then_some(clip)));
        }
        label.context_menu(|ui| {
            theme::menu_style(ui.style_mut());
            save_preset_button(ui, clip, part, actions);
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            // 오른쪽 끝은 스크롤 막대가 떠 있는 자리라 비워 둔다.
            ui.add_space(SCROLL_BAR_SPACE);
            let button = ui
                .add_enabled(can_reset, egui::Button::new("↺").frame(false))
                .on_hover_text(t!("효과 재설정"));
            button
                .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, can_reset, tf!("{title} 재설정", title)));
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

/// 효과 이름의 오른쪽 클릭 메뉴 ▸ 사전 설정 저장…
fn save_preset_button(ui: &mut Ui, clip: ClipId, part: Part, actions: &mut Vec<Action>) {
    if ui.button(t!("사전 설정 저장…")).clicked() {
        actions.push(Action::SavePreset(clip, part));
        ui.close();
    }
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
    // 모션의 값을 만지면 모션을 고른다(모니터에 상자가 보인다).
    if edit == EffectEdit::Motion && (response.drag_started() || response.changed() || response.gained_focus()) {
        actions.push(Action::SelectMotion(Some(clip)));
    }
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
