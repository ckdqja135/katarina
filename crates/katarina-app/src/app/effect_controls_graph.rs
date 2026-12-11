//! 효과 컨트롤의 "그래프 표시"(FilmCraft `effect_controls.rs`의 `graph_rows`, `draw_graph_keyframes`): 키프레임이
//! 있는 숫자·위치 줄 아래에 값 그래프(110점)와 속력 그래프(64점)를 키프레임 영역 너비로 그린다.
//!
//! ```text
//!  값    100 ┤      ●━━━━━━━━━●            ● 키프레임(위아래로 끌면 값), ─○ 영향 손잡이(옆으로)
//!          0 ┤━━━━━●─○                    두 번 누르면 그 자리에 키프레임
//!  속력 3.2/s┤    ╱╲      ╱╲               읽기만 한다
//! ```
//!
//! 끄는 동안은 보이기만 하고 놓을 때 한 번 바꾼다. Esc는 그만둔다. 점을 오른쪽 클릭하면 키프레임 메뉴.

use eframe::egui::{self, Color32, Pos2, Rect, Sense, Shape, Stroke, Ui, pos2, vec2};
use katarina_core::keyframe::Interp;
use katarina_core::keyframe_edit::{KeyChange, KeyRef, KeyTarget};
use katarina_core::{Clip, EditCommand, EffectEdit, Form, FrameRate, Property, SeqFrame, Tick};
use katarina_i18n::{t, t_dyn, tf};

use super::Action;
use crate::theme;

const VALUE_H: f32 = 110.0;
const SPEED_H: f32 = 64.0;
const PLOT_BG: Color32 = Color32::from_gray(25);
const GRID: Color32 = Color32::from_gray(42);
const AXIS: Color32 = Color32::from_gray(51);
const X_CURVE: Color32 = Color32::from_rgb(0x2f, 0x6b, 0xdf);
const Y_CURVE: Color32 = Color32::from_rgb(0x60, 0xc0, 0x80);
const SPEED_CURVE: Color32 = Color32::from_rgb(0xd0, 0xa0, 0x40);
const POINT: Color32 = Color32::from_rgb(0xe0, 0xe0, 0xe0);
const POINT_DRAGGED: Color32 = Color32::from_rgb(0x40, 0x96, 0xf3);

/// 그래프에 놓인 키프레임 하나.
#[derive(Clone, Debug)]
struct GraphKey {
    key: KeyRef,
    frame: i64,
    /// 보이는 단위(px, %, °, dB).
    value: (f64, f64),
    interp: Interp,
    out_influence: i32,
    in_influence: i32,
}

/// 줄 하나의 그래프(줄이 그릴 때 알리고, 영역이 마지막에 그린다).
#[derive(Clone, Debug)]
struct Graph {
    clip: katarina_core::ClipId,
    /// 고정 효과의 속성이나 클립 효과의 매개변수.
    target: KeyTarget,
    /// 줄 이름(접근성 이름 "{이름} 값 그래프").
    name: String,
    /// 저장한 값이 보이는 단위의 몇 배인지(고정 효과는 10, 효과 매개변수는 10^소수 자릿수).
    unit: f64,
    /// 보이는 소수 자릿수.
    decimals: usize,
    value_rows: (f32, f32),
    speed_rows: (f32, f32),
    point: bool,
    /// (시퀀스 프레임, 값).
    samples: Vec<(f64, (f64, f64))>,
    /// 표본 사이의 원본 초.
    seconds: Vec<f64>,
    keys: Vec<GraphKey>,
    range: (f64, f64),
    hard: (f64, f64),
}

/// 끄는 중인 것.
#[derive(Clone, Copy, Debug)]
enum Drag {
    /// 점의 값(좌표 0은 X 또는 숫자, 1은 Y).
    Point {
        key: KeyRef,
        coord: usize,
        from: f64,
        press: f32,
    },
    /// 영향 손잡이: 나가는(참) 쪽인지, 처음 영향(0–1), 이웃까지의 점 수.
    Handle {
        key: KeyRef,
        out: bool,
        influence: f64,
        seg: f32,
        press: f32,
    },
}

#[derive(Clone, Debug, Default)]
struct State {
    open: Vec<(katarina_core::ClipId, KeyTarget)>,
    graphs: Vec<Graph>,
    drag: Option<Drag>,
    /// 오른쪽 클릭한 점(그 그래프에 메뉴를 연다).
    menu: Option<KeyRef>,
}

fn with_state<R>(ctx: &egui::Context, f: impl FnOnce(&mut State) -> R) -> R {
    ctx.data_mut(|d| f(d.get_temp_mut_or_default::<State>(egui::Id::unique("effect-controls-graph"))))
}

/// 보이는 단위로(0.1 단위 값).
fn shown(v: i32) -> f64 {
    f64::from(v) / 10.0
}

/// 속성의 범위(보이는 단위).
fn hard(property: Property) -> (f64, f64) {
    use katarina_core::{
        ANTI_FLICKER_RANGE, BALANCE_RANGE, CHANNEL_RANGE, OPACITY_RANGE, POSITION_RANGE, ROTATION_RANGE, SCALE_RANGE,
        VOLUME_RANGE,
    };
    let r = match property {
        Property::Position | Property::Anchor => POSITION_RANGE,
        Property::Scale | Property::ScaleWidth => SCALE_RANGE,
        Property::AntiFlicker => ANTI_FLICKER_RANGE,
        Property::Rotation => ROTATION_RANGE,
        Property::Opacity => OPACITY_RANGE,
        Property::Volume => VOLUME_RANGE,
        Property::ChannelLeft | Property::ChannelRight => CHANNEL_RANGE,
        Property::Balance => BALANCE_RANGE,
    };
    (shown(r.0), shown(r.1))
}

/// 그래프가 열려 있는지.
pub(super) fn is_open(ctx: &egui::Context, clip: katarina_core::ClipId, target: KeyTarget) -> bool {
    with_state(ctx, |s| s.open.contains(&(clip, target)))
}

/// 그래프를 열거나 닫는다.
pub(super) fn toggle(ctx: &egui::Context, clip: katarina_core::ClipId, target: KeyTarget) {
    with_state(ctx, |s| match s.open.iter().position(|o| *o == (clip, target)) {
        Some(i) => {
            s.open.remove(i);
        }
        None => s.open.push((clip, target)),
    });
}

/// 그리기를 시작한다(지난 그래프를 지운다).
pub(super) fn begin(ctx: &egui::Context) {
    with_state(ctx, |s| s.graphs.clear());
}

/// 속성 줄 아래에 그래프 두 줄의 자리를 잡고(이름과 범위는 왼쪽 칸에) 영역에 알린다. `lane`은 키프레임 영역의
/// (왼쪽, 오른쪽, 시작 프레임, 끝 프레임).
pub(super) fn rows(ui: &mut Ui, clip: &Clip, rate: FrameRate, property: Property, lane: (f32, f32, i64, i64)) {
    let point = matches!(property, Property::Position | Property::Anchor);
    let center = (0, 0);
    let value_at = |at: Tick| {
        clip.keyframes.value_at(property, at).unwrap_or_else(|| {
            let (x, y) = property.read(&clip.effects, center);
            (f64::from(x), f64::from(y))
        })
    };
    let keys = clip.keyframes.of(property).iter().map(|k| (k.at, k.value, *k));
    let line = Line {
        target: KeyTarget::Intrinsic(property),
        name: t_dyn(property.name()).to_string(),
        unit: 10.0,
        decimals: 1,
        point,
        hard: hard(property),
    };
    lay_out(ui, clip, rate, line, &value_at, keys, lane);
}

/// 클립의 `index`번째 효과의 숫자 매개변수 `param` 줄 아래에 그래프 두 줄(`name`은 줄 이름).
pub(super) fn fx_rows(
    ui: &mut Ui,
    clip: &Clip,
    rate: FrameRate,
    (index, param): (usize, usize),
    name: &str,
    lane: (f32, f32, i64, i64),
) {
    let Some(fx) = clip.fx.get(index) else {
        return;
    };
    let Some(Form::Number { min, max, decimals, .. }) = fx.kind.params().get(param).map(|p| p.form) else {
        return;
    };
    let unit = 10f64.powi(i32::from(decimals));
    let value_at = |at: Tick| (f64::from(fx.value_at(param, at)), 0.0);
    let keys = fx.keys.get(&param).into_iter().flatten().map(|k| (k.at, k.value, *k));
    let line = Line {
        target: KeyTarget::Fx { index, param },
        name: name.to_string(),
        unit,
        decimals: usize::from(decimals),
        point: false,
        hard: (f64::from(min) / unit, f64::from(max) / unit),
    };
    lay_out(ui, clip, rate, line, &value_at, keys, lane);
}

/// 그래프 줄의 성질.
struct Line {
    target: KeyTarget,
    name: String,
    unit: f64,
    decimals: usize,
    point: bool,
    hard: (f64, f64),
}

/// 그래프 두 줄을 재고(원본 시각 → 저장 단위 값 `value_at`, 키프레임 `keys`), 자리를 잡아 그리고 영역에 알린다.
fn lay_out(
    ui: &mut Ui,
    clip: &Clip,
    rate: FrameRate,
    line: Line,
    value_at: &dyn Fn(Tick) -> (f64, f64),
    keys: impl Iterator<Item = (Tick, (i32, i32), katarina_core::Keyframe)>,
    lane: (f32, f32, i64, i64),
) {
    let Line {
        target,
        name,
        unit,
        decimals,
        point,
        hard: limits,
    } = line;
    let (left, right, start, end) = lane;
    let n = (((right - left) / 2.0) as usize).max(8);
    let shown_at = |frame: f64| {
        let v = value_at(clip.key_time(SeqFrame(frame.round() as i64), rate));
        (v.0 / unit, v.1 / unit)
    };
    let samples: Vec<(f64, (f64, f64))> = (0..=n)
        .map(|i| {
            let f = start as f64 + (end - start) as f64 * i as f64 / n as f64;
            (f, shown_at(f.min((end - 1) as f64)))
        })
        .collect();
    let seconds: Vec<f64> = samples
        .windows(2)
        .map(|w| {
            let (a, b) = (
                clip.key_time(SeqFrame(w[0].0 as i64), rate),
                clip.key_time(SeqFrame(w[1].0 as i64), rate),
            );
            (b.0 - a.0).abs() as f64 / katarina_core::TICKS_PER_SECOND as f64
        })
        .collect();
    let keys: Vec<GraphKey> = keys
        .map(|(at, value, k)| GraphKey {
            key: KeyRef {
                clip: clip.id,
                target,
                at,
            },
            frame: clip.key_frame(at, rate).0,
            value: (f64::from(value.0) / unit, f64::from(value.1) / unit),
            interp: k.interp,
            out_influence: k.out_influence,
            in_influence: k.in_influence,
        })
        .collect();
    // 범위: 표본과 키프레임 값, 12 % 여유, 속성 범위 안.
    let mut lo = f64::INFINITY;
    let mut hi = f64::NEG_INFINITY;
    for v in samples.iter().map(|s| s.1).chain(keys.iter().map(|k| k.value)) {
        for c in if point { vec![v.0, v.1] } else { vec![v.0] } {
            lo = lo.min(c);
            hi = hi.max(c);
        }
    }
    if hi - lo < 1e-6 {
        lo -= 1.0;
        hi += 1.0;
    }
    let pad = (hi - lo) * 0.12;
    let range = ((lo - pad).max(limits.0), (hi + pad).min(limits.1));
    let (value_row, _) = ui.allocate_exact_size(vec2(ui.available_width(), VALUE_H), Sense::hover());
    let (speed_row, _) = ui.allocate_exact_size(vec2(ui.available_width(), SPEED_H), Sense::hover());
    let p = ui.painter();
    let text = |pos: Pos2, align: egui::Align2, s: String, c: Color32| {
        p.text(pos, align, s, theme::ui(10.0), c);
    };
    text(
        pos2(value_row.left() + 44.0, value_row.top() + 10.0),
        egui::Align2::LEFT_CENTER,
        t!("값").into(),
        theme::text_dim(),
    );
    if point {
        text(
            pos2(value_row.left() + 44.0, value_row.top() + 24.0),
            egui::Align2::LEFT_CENTER,
            "X".into(),
            X_CURVE,
        );
        text(
            pos2(value_row.left() + 58.0, value_row.top() + 24.0),
            egui::Align2::LEFT_CENTER,
            "Y".into(),
            Y_CURVE,
        );
    }
    text(
        pos2(value_row.right() - 30.0, value_row.top() + 8.0),
        egui::Align2::RIGHT_CENTER,
        format!("{:.*}", decimals, range.1),
        theme::text_dim(),
    );
    text(
        pos2(value_row.right() - 30.0, value_row.bottom() - 8.0),
        egui::Align2::RIGHT_CENTER,
        format!("{:.*}", decimals, range.0),
        theme::text_dim(),
    );
    text(
        pos2(speed_row.left() + 44.0, speed_row.top() + 10.0),
        egui::Align2::LEFT_CENTER,
        t!("속력").into(),
        theme::text_dim(),
    );
    let graph = Graph {
        clip: clip.id,
        target,
        name,
        unit,
        decimals,
        value_rows: (value_row.top(), value_row.bottom()),
        speed_rows: (speed_row.top(), speed_row.bottom()),
        point,
        samples,
        seconds,
        keys,
        range,
        hard: limits,
    };
    with_state(ui.ctx(), |s| s.graphs.push(graph));
}

/// 속성의 효과 편집 이름(작업 내역).
fn edit_of(property: Property) -> EffectEdit {
    match property {
        Property::Position
        | Property::Scale
        | Property::ScaleWidth
        | Property::Rotation
        | Property::Anchor
        | Property::AntiFlicker => EffectEdit::Motion,
        Property::Opacity => EffectEdit::Opacity,
        Property::Volume => EffectEdit::Volume,
        Property::ChannelLeft | Property::ChannelRight => EffectEdit::ChannelVolume,
        Property::Balance => EffectEdit::Panner,
    }
}

/// 그래프들을 그리고 끌기·두 번 누르기를 받는다(키프레임 영역 다음에). `lane`은 (왼쪽, 오른쪽, 시작, 끝,
/// 프레임 레이트).
pub(super) fn finish(ui: &mut Ui, clips: &[&Clip], lane: (f32, f32, i64, i64, FrameRate), actions: &mut Vec<Action>) {
    let graphs = with_state(ui.ctx(), |s| std::mem::take(&mut s.graphs));
    let (left, right, start, end, rate) = lane;
    if right - left < 24.0 {
        return;
    }
    let span = (end - start).max(1) as f64;
    let x_of = |frame: f64| left + ((frame - start as f64) / span) as f32 * (right - left);
    let frame_at = |x: f32| start as f64 + f64::from((x - left) / (right - left).max(1.0)) * span;
    let drag = with_state(ui.ctx(), |s| s.drag);
    let pointer = ui.input(|i| i.pointer.interact_pos());
    let escape = ui.input(|i| i.key_pressed(egui::Key::Escape));
    for (gi, g) in graphs.iter().enumerate() {
        let plot = Rect::from_min_max(pos2(left, g.value_rows.0 + 4.0), pos2(right, g.value_rows.1 - 4.0));
        let y_of =
            |v: f64| plot.bottom() - ((v - g.range.0) / (g.range.1 - g.range.0).max(1e-9)) as f32 * plot.height();
        let v_at =
            |y: f32| g.range.0 + f64::from((plot.bottom() - y) / plot.height().max(1.0)) * (g.range.1 - g.range.0);
        let painter = ui.painter().with_clip_rect(plot.expand(6.0));
        painter.rect_filled(plot, 0.0, PLOT_BG);
        for q in [0.25, 0.5, 0.75] {
            painter.hline(plot.x_range(), plot.top() + plot.height() * q, Stroke::new(1.0, GRID));
        }
        // 곡선.
        let comps: Vec<(usize, Color32)> = if g.point {
            vec![(0, X_CURVE), (1, Y_CURVE)]
        } else {
            vec![(0, X_CURVE)]
        };
        for (c, colour) in &comps {
            let points: Vec<Pos2> = g
                .samples
                .iter()
                .map(|(f, v)| pos2(x_of(*f), y_of(if *c == 0 { v.0 } else { v.1 })))
                .collect();
            painter.add(Shape::line(points, Stroke::new(1.5, *colour)));
        }
        // 누르기.
        let response = ui.interact(plot, egui::Id::unique(("graph-plot", gi)), Sense::click_and_drag());
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::Canvas, true, tf!("{name} 값 그래프", name = g.name))
        });
        let seg_to = |i: usize, next: bool| -> f32 {
            let j = if next { i + 1 } else { i.wrapping_sub(1) };
            g.keys
                .get(j)
                .map_or(0.0, |k| (x_of(k.frame as f64) - x_of(g.keys[i].frame as f64)).abs())
        };
        // 손잡이와 점의 자리(끄는 중이면 옮겨 보이는 자리).
        let preview = |k: &GraphKey, c: usize| -> f64 {
            let v = if c == 0 { k.value.0 } else { k.value.1 };
            match (drag, pointer) {
                (
                    Some(Drag::Point {
                        key,
                        coord,
                        from,
                        press,
                    }),
                    Some(p),
                ) if key == k.key && coord == c => (from + (v_at(p.y) - v_at(press))).clamp(g.hard.0, g.hard.1),
                _ => v,
            }
        };
        let mut handles: Vec<(KeyRef, bool, Pos2, f64, f32)> = Vec::new();
        for (i, k) in g.keys.iter().enumerate() {
            let c = pos2(x_of(k.frame as f64), y_of(k.value.0));
            let outs = !matches!(k.interp, Interp::Linear | Interp::Hold | Interp::EaseIn);
            let ins = !matches!(k.interp, Interp::Linear | Interp::Hold | Interp::EaseOut) && i > 0;
            for (out, show, infl, seg) in [
                (true, outs && i + 1 < g.keys.len(), k.out_influence, seg_to(i, true)),
                (false, ins, k.in_influence, seg_to(i, false)),
            ] {
                if !show || seg <= 0.0 {
                    continue;
                }
                let mut f = f64::from(infl) / 1000.0;
                if let (
                    Some(Drag::Handle {
                        key,
                        out: o,
                        influence,
                        seg: s,
                        press,
                    }),
                    Some(p),
                ) = (drag, pointer)
                    && key == k.key
                    && o == out
                {
                    let d = if out { p.x - press } else { press - p.x };
                    f = ((influence * f64::from(s) + f64::from(d)) / f64::from(s.max(1.0))).clamp(0.01, 1.0);
                }
                let h = pos2(
                    c.x + if out { 1.0 } else { -1.0 } * (f as f32 * seg).clamp(0.01 * seg, seg),
                    c.y,
                );
                handles.push((k.key, out, h, f, seg));
            }
        }
        for (key, _, h, _, _) in &handles {
            if let Some(k) = g.keys.iter().find(|k| k.key == *key) {
                let c = pos2(x_of(k.frame as f64), y_of(k.value.0));
                painter.line_segment([c, *h], Stroke::new(1.0, Color32::from_gray(0x90)));
                painter.circle_filled(*h, 3.5, Color32::from_gray(208));
            }
        }
        for k in &g.keys {
            for (c, _) in &comps {
                let v = preview(k, *c);
                let pos = pos2(x_of(k.frame as f64), y_of(v));
                let dragged = matches!(drag, Some(Drag::Point { key, coord, .. }) if key == k.key && coord == *c);
                painter.circle_filled(pos, 4.5, if dragged { POINT_DRAGGED } else { POINT });
                if dragged {
                    painter.text(
                        pos + vec2(8.0, -10.0),
                        egui::Align2::LEFT_BOTTOM,
                        format!("{v:.*}", g.decimals),
                        theme::ui(10.5),
                        POINT_DRAGGED,
                    );
                }
            }
        }
        // 끌기 시작: 손잡이 먼저, 그다음 점.
        if response.drag_started()
            && let Some(p) = ui.input(|i| i.pointer.press_origin())
        {
            let hit = |c: Pos2| Rect::from_center_size(c, vec2(12.0, 12.0)).contains(p);
            let new = if let Some((key, out, _, f, seg)) = handles.iter().find(|h| hit(h.2)) {
                Some(Drag::Handle {
                    key: *key,
                    out: *out,
                    influence: *f,
                    seg: *seg,
                    press: p.x,
                })
            } else {
                g.keys.iter().find_map(|k| {
                    comps.iter().find_map(|(c, _)| {
                        let v = if *c == 0 { k.value.0 } else { k.value.1 };
                        hit(pos2(x_of(k.frame as f64), y_of(v))).then_some(Drag::Point {
                            key: k.key,
                            coord: *c,
                            from: v,
                            press: p.y,
                        })
                    })
                })
            };
            with_state(ui.ctx(), |s| s.drag = new);
        }
        // 놓기: 한 번 바꾼다.
        if response.drag_stopped()
            && let (Some(d), Some(p)) = (drag, pointer)
            && !escape
        {
            match d {
                Drag::Point {
                    key,
                    coord,
                    from,
                    press,
                } if g.keys.iter().any(|k| k.key == key) => {
                    let k = g.keys.iter().find(|k| k.key == key).expect("found");
                    let v = (from + (v_at(p.y) - v_at(press))).clamp(g.hard.0, g.hard.1);
                    let stored = |x: f64| (x * g.unit).round() as i32;
                    let value = if coord == 0 {
                        (stored(v), stored(k.value.1))
                    } else {
                        (stored(k.value.0), stored(v))
                    };
                    actions.push(Action::Edit(Box::new(EditCommand::SetKeyframe {
                        key,
                        change: KeyChange {
                            value: Some(value),
                            ..KeyChange::default()
                        },
                    })));
                }
                Drag::Handle {
                    key,
                    out,
                    influence,
                    seg,
                    press,
                } if g.keys.iter().any(|k| k.key == key) => {
                    let d = if out { p.x - press } else { press - p.x };
                    let f = ((influence * f64::from(seg) + f64::from(d)) / f64::from(seg.max(1.0))).clamp(0.01, 1.0);
                    let v = Some((f * 1000.0).round() as i32);
                    let change = if out {
                        KeyChange {
                            out_influence: v,
                            ..KeyChange::default()
                        }
                    } else {
                        KeyChange {
                            in_influence: v,
                            ..KeyChange::default()
                        }
                    };
                    actions.push(Action::Edit(Box::new(EditCommand::SetKeyframe { key, change })));
                }
                _ => {}
            }
        }
        // 두 번 누르기: 그 프레임에 키프레임(있으면 값을 바꾼다).
        if response.double_clicked()
            && let Some(p) = pointer
            && let Some(clip) = clips.iter().find(|c| c.id == g.clip)
        {
            let frame = (frame_at(p.x).round() as i64).clamp(clip.start.0, clip.end().0 - 1);
            let v = (v_at(p.y).clamp(g.hard.0, g.hard.1) * g.unit).round() as i32;
            match g.target {
                KeyTarget::Intrinsic(property) => {
                    let mut effects = clip.effects_at(SeqFrame(frame), rate);
                    let center = (0, 0);
                    let now = property.read(&effects, center);
                    let value = if g.point {
                        // 포인터에 가까운 곡선의 값만 바꾼다.
                        let sx = (y_of(shown(now.0)) - p.y).abs();
                        let sy = (y_of(shown(now.1)) - p.y).abs();
                        if sx <= sy { (v, now.1) } else { (now.0, v) }
                    } else {
                        (v, 0)
                    };
                    property.write(&mut effects, value);
                    actions.push(Action::Edit(Box::new(EditCommand::SetEffects {
                        clip: g.clip,
                        effects,
                        edit: edit_of(property),
                        at: SeqFrame(frame),
                    })));
                }
                KeyTarget::Fx { index, param } => {
                    if let Some(fx) = clip.fx.get(index) {
                        let mut values = fx.at(clip.key_time(SeqFrame(frame), rate)).values;
                        values[param] = v;
                        actions.push(Action::Edit(Box::new(EditCommand::SetFx {
                            clip: g.clip,
                            index,
                            values,
                            reset: false,
                            at: SeqFrame(frame),
                        })));
                    }
                }
                _ => {}
            }
        }
        // 오른쪽 클릭한 점의 키프레임 메뉴.
        if response.secondary_clicked()
            && let Some(p) = pointer
        {
            let hit = g
                .keys
                .iter()
                .find(|k| {
                    Rect::from_center_size(pos2(x_of(k.frame as f64), y_of(k.value.0)), vec2(12.0, 12.0)).contains(p)
                })
                .map(|k| k.key);
            with_state(ui.ctx(), |s| s.menu = hit);
        }
        if let Some(key) = with_state(ui.ctx(), |s| s.menu).filter(|k| g.keys.iter().any(|x| x.key == *k)) {
            let current = g.keys.iter().find(|k| k.key == key).map(|k| k.interp);
            response.context_menu(|ui| super::effect_controls_keys::menu_body(ui, key, current, actions));
        }

        // 속력(읽기만).
        let srect = Rect::from_min_max(pos2(left, g.speed_rows.0 + 2.0), pos2(right, g.speed_rows.1 - 4.0));
        let sp = ui.painter().with_clip_rect(srect);
        sp.rect_filled(srect, 0.0, PLOT_BG);
        sp.hline(srect.x_range(), srect.center().y, Stroke::new(1.0, AXIS));
        let speeds: Vec<(f64, f64)> = g
            .samples
            .windows(2)
            .zip(&g.seconds)
            .map(|(w, dt)| {
                let (a, b) = (w[0].1, w[1].1);
                let d = if g.point {
                    ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt()
                } else {
                    b.0 - a.0
                };
                ((w[0].0 + w[1].0) / 2.0, if *dt > 0.0 { d / dt } else { 0.0 })
            })
            .collect();
        let vmax = (speeds.iter().map(|s| s.1.abs()).fold(0.0, f64::max) * 1.15).max(1e-6);
        let points: Vec<Pos2> = speeds
            .iter()
            .map(|(f, v)| pos2(x_of(*f), srect.center().y - (v / vmax) as f32 * srect.height() / 2.0))
            .collect();
        sp.add(Shape::line(points, Stroke::new(1.2, SPEED_CURVE)));
        ui.painter().text(
            pos2(left - 34.0, srect.top() + 8.0),
            egui::Align2::RIGHT_CENTER,
            format!("{vmax:.1}/s"),
            theme::ui(10.0),
            theme::text_dim(),
        );
    }
    if escape || !ui.input(|i| i.pointer.primary_down()) {
        with_state(ui.ctx(), |s| s.drag = None);
    }
}
