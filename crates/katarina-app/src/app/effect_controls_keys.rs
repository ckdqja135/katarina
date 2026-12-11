//! 효과 컨트롤의 키프레임 영역(FilmCraft `crates/ui-egui/src/panels/effect_controls.rs`와
//! `effect_controls_selection.rs`): 오른쪽 칸에 눈금자, 클립 막대, 재생 헤드, 줄마다의 키프레임.
//!
//! ```text
//!  위치   [960] [540]  ◀◆▶ │ 00:00 ─────── 00:02 ───────│ ← 눈금자(누르거나 끌면 재생 헤드)
//!                         │▕ 클립 이름                 ▏│ ← 클립 막대
//!  비율   [100]       ◀◆▶ │   ◆──────────●──────■      │ ◆ 선형, ● 베지어 종류, ■ 홀드
//! ```
//!
//! - 키프레임을 누르면 그것만 고르고 재생 헤드가 그리로 간다(Shift는 더하거나 빼기). 빈 곳을 누르면 선택을
//!   푼다. 빈 곳에서 끌면 사각형으로 고른다.
//! - 키프레임을 끌면 고른 키프레임이 함께 프레임 단위로 옮겨진다(놓을 때 한 번 바꾼다). 클립 밖으로는 나가지
//!   않고, Shift를 누르면 8점 안의 재생 헤드나 다른 키프레임에 붙는다. Esc는 끌기를 그만둔다.
//! - 시간 다시 매기기의 키프레임은 하나씩 끌어 옮긴다(고르거나 복사하지는 못한다). 누르면 재생 헤드가 그리로 간다.
//! - 오른쪽 클릭 메뉴: 잘라내기, 복사, 붙여넣기, 지우기, 보간 7가지. 누른 키프레임이 골라져 있지 않으면 그것만
//!   고르고, 메뉴는 고른 키프레임 모두에 한다. 편집 ▸ 잘라내기·복사·붙여넣기·지우기도 패널에 포커스가 있으면 고른
//!   키프레임에 한다(프리미어와 같다).
//!
//! 줄은 그리면서 키프레임을 알리고([`register`]), 영역은 마지막에 한 번에 그리고 누르기를 받는다
//! ([`finish`]). 선택은 화면 상태라 작업 내역에 남지 않는다.

use eframe::egui::{self, Color32, Pos2, Rect, Sense, Shape, Stroke, Ui, pos2, vec2};
use katarina_core::keyframe::Interp;
use katarina_core::keyframe_edit::{KeyRef, KeyTarget};
use katarina_core::{Clip, EditCommand, FrameRate, Project, SeqFrame, Tick};
use katarina_i18n::{t, t_dyn, tf};

use super::Action;
use crate::theme;

const RULER_H: f32 = 24.0;
const CLIP_BAR_H: f32 = 18.0;
/// 눈금자와 클립 막대를 합한 머리 높이.
pub(super) const HEAD_H: f32 = RULER_H + 4.0 + CLIP_BAR_H + 4.0;
const LANE_BG: Color32 = Color32::from_rgb(0x1d, 0x1d, 0x1d);
const CLIP_BAR_BG: Color32 = Color32::from_rgb(58, 58, 70);
const KEY: Color32 = Color32::from_rgb(0xb0, 0xb0, 0xb0);
const KEY_SELECTED: Color32 = Color32::from_rgb(0x40, 0x96, 0xf3);
const PLAYHEAD: Color32 = Color32::from_rgb(0x58, 0x95, 0xec);
/// 왼쪽 칸(이름, 값, ◀ ◆ ▶)의 최소 너비.
const LIST_MIN: f32 = 330.0;
/// Shift로 붙는 거리(점).
const SNAP: f32 = 8.0;

/// 이번 프레임의 키프레임 영역: 가로 자리와 그것이 뜻하는 클립 구간.
#[derive(Clone, Copy, Debug)]
pub(super) struct Lane {
    pub left: f32,
    pub right: f32,
    /// 머리(눈금자와 클립 막대)의 위아래.
    pub head: (f32, f32),
    pub start: i64,
    pub end: i64,
    pub rate: FrameRate,
    pub playhead: SeqFrame,
}

impl Lane {
    fn x_of(&self, frame: f64) -> f32 {
        let span = (self.end - self.start).max(1) as f64;
        self.left + ((frame - self.start as f64) / span) as f32 * (self.right - self.left)
    }

    fn frame_at(&self, x: f32) -> f64 {
        let span = (self.end - self.start).max(1) as f64;
        self.start as f64 + f64::from((x - self.left) / (self.right - self.left).max(1.0)) * span
    }

    fn px_per_frame(&self) -> f32 {
        (self.right - self.left) / (self.end - self.start).max(1) as f32
    }
}

/// 줄이 알린 키프레임 하나.
#[derive(Clone, Debug)]
struct Shown {
    key: KeyRef,
    /// 줄 이름(접근성 이름 "{이름} 키프레임 {n}").
    name: String,
    /// 줄 안의 순번(1부터).
    nth: usize,
    /// 시퀀스 프레임.
    frame: i64,
    interp: Interp,
    y: f32,
}

/// 끄는 중인 것.
#[derive(Clone, Copy, Debug)]
enum Gesture {
    /// 고른 키프레임들을 끈다: 잡은 키프레임의 프레임.
    Move { anchor: i64 },
    /// 시간 다시 매기기의 키프레임 하나를 끈다: [`State::marks`]의 번호와 그 프레임.
    MoveMark { mark: usize, anchor: i64 },
    /// 사각형 선택: 시작 자리, Shift로 시작했는지(그때의 선택에 더한다).
    Marquee { from: Pos2, add: bool },
    /// 눈금자·클립 막대를 끌어 재생 헤드를 옮긴다.
    Scrub,
}

/// 화면 상태(작업 내역에 남지 않는다).
#[derive(Clone, Debug, Default)]
struct State {
    selected: Vec<KeyRef>,
    /// 사각형을 시작할 때의 선택.
    base: Vec<KeyRef>,
    gesture: Option<Gesture>,
    /// 오른쪽 클릭한 키프레임.
    menu: Option<KeyRef>,
    shown: Vec<Shown>,
    lane: Option<Lane>,
    /// 복사한 키프레임이 있어 붙여 넣을 수 있는지(메뉴의 붙여넣기).
    can_paste: bool,
    /// 시간 다시 매기기의 키프레임(고를 수는 없고 하나씩 옮긴다): 클립, 번호, 시퀀스 프레임, 줄의 가운데.
    marks: Vec<(katarina_core::ClipId, usize, i64, f32)>,
}

fn state_id() -> egui::Id {
    egui::Id::unique("effect-controls-keys")
}

fn with_state<R>(ctx: &egui::Context, f: impl FnOnce(&mut State) -> R) -> R {
    ctx.data_mut(|d| f(d.get_temp_mut_or_default::<State>(state_id())))
}

/// 영역을 시작한다: 패널 너비로 나눌 자리를 정하고 머리(눈금자, 클립 막대) 자리를 잡는다. `clip`은 보이는
/// 첫 클립(영역은 그 클립 구간이다). `can_paste`는 복사한 키프레임이 있는지.
pub(super) fn begin(ui: &mut Ui, clip: &Clip, rate: FrameRate, playhead: SeqFrame, can_paste: bool) -> Lane {
    let full = ui.max_rect();
    let w = full.width();
    let split = (w * 0.58).max(LIST_MIN).min((w - 70.0).max(0.0));
    let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), HEAD_H), Sense::hover());
    let lane = Lane {
        left: full.left() + split + 4.0,
        right: full.right() - 6.0,
        head: (head.top(), head.bottom()),
        start: clip.start.0,
        end: clip.end().0.max(clip.start.0 + 1),
        rate,
        playhead,
    };
    with_state(ui.ctx(), |s| {
        s.shown.clear();
        s.marks.clear();
        s.lane = Some(lane);
        s.can_paste = can_paste;
    });
    lane
}

/// 줄의 키프레임을 알린다(`frame`은 그 키프레임이 놓인 시퀀스 프레임, `y`는 줄의 가운데).
fn register(ui: &Ui, name: &str, nth: usize, key: KeyRef, frame: i64, interp: Interp, y: f32) {
    with_state(ui.ctx(), |s| {
        if s.lane.is_some() {
            s.shown.push(Shown {
                key,
                name: name.to_string(),
                nth,
                frame,
                interp,
                y,
            });
        }
    });
}

/// 클립의 시간 다시 매기기 키프레임들을 알린다(`frames`는 키프레임 순서대로의 시퀀스 프레임, `y`는 줄의 가운데).
pub(super) fn register_marks(ui: &Ui, clip: katarina_core::ClipId, frames: &[i64], y: f32) {
    with_state(ui.ctx(), |s| {
        if s.lane.is_some() {
            s.marks.extend(frames.iter().enumerate().map(|(i, &f)| (clip, i, f, y)));
        }
    });
}

/// 영역을 그리고 누르기를 받는다(줄을 다 그린 뒤). `bottom`은 마지막 줄의 아래.
pub(super) fn finish(ui: &mut Ui, project: &Project, clips: &[&Clip], bottom: f32, actions: &mut Vec<Action>) {
    let Some(lane) = with_state(ui.ctx(), |s| s.lane.take()) else {
        return;
    };
    if lane.right - lane.left < 24.0 {
        return;
    }
    let (shown, marks) = with_state(ui.ctx(), |s| {
        (std::mem::take(&mut s.shown), std::mem::take(&mut s.marks))
    });
    let area = Rect::from_min_max(pos2(lane.left, lane.head.0), pos2(lane.right, bottom.max(lane.head.1)));
    let head = Rect::from_min_max(pos2(lane.left, lane.head.0), pos2(lane.right, lane.head.1));
    let keys_area = Rect::from_min_max(pos2(lane.left, lane.head.1), area.max);
    let painter = ui.painter().with_clip_rect(area.expand(2.0));
    painter.rect_filled(area, 0.0, LANE_BG);
    ruler(&painter, &lane, head);
    let bar = Rect::from_min_size(
        pos2(lane.x_of(lane.start as f64), head.top() + RULER_H + 4.0),
        vec2(lane.x_of(lane.end as f64) - lane.x_of(lane.start as f64), CLIP_BAR_H),
    );
    painter.rect_filled(bar, 2.0, CLIP_BAR_BG);
    if let Some(clip) = clips.first()
        && let Some(asset) = project.asset(clip.asset)
    {
        let name = clip.label(Some(asset));
        painter.text(
            bar.left_center() + vec2(4.0, 0.0),
            egui::Align2::LEFT_CENTER,
            name,
            theme::ui(10.0),
            theme::text(),
        );
    }

    // 고른 것 중 사라진 것은 뺀다.
    let alive: Vec<KeyRef> = shown.iter().map(|s| s.key).collect();
    with_state(ui.ctx(), |s| s.selected.retain(|k| alive.contains(k)));

    let response = ui.interact(area, egui::Id::unique("effect-controls-lane"), Sense::click_and_drag());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Canvas, true, t!("키프레임 영역")));
    let pointer = ui.input(|i| i.pointer.interact_pos());
    let shift = ui.input(|i| i.modifiers.shift);
    let hit = |p: Pos2| {
        shown
            .iter()
            .filter(|s| Rect::from_center_size(pos2(lane.x_of(s.frame as f64), s.y), vec2(19.0, 19.0)).contains(p))
            .min_by(|a, b| {
                let d = |s: &Shown| (pos2(lane.x_of(s.frame as f64), s.y) - p).length();
                d(a).total_cmp(&d(b))
            })
            .cloned()
    };
    let hit_mark = |p: Pos2| {
        let at = |m: &(katarina_core::ClipId, usize, i64, f32)| pos2(lane.x_of(m.2 as f64), m.3);
        marks
            .iter()
            .position(|m| Rect::from_center_size(at(m), vec2(19.0, 19.0)).contains(p))
    };
    let clip_of = |id| clips.iter().find(|c| c.id == id).copied();
    // 키프레임 프레임을 끈 만큼(프레임 단위, 클립 밖으로는 나가지 않는다, Shift면 붙는다).
    let selected_now = with_state(ui.ctx(), |s| s.selected.clone());
    let drag_delta = |anchor: i64, to: Pos2| -> i64 {
        let ppf = lane.px_per_frame().max(1e-3);
        let mut delta = lane.frame_at(to.x).round() as i64 - anchor;
        let moving: Vec<&Shown> = shown.iter().filter(|s| selected_now.contains(&s.key)).collect();
        if shift {
            let targets: Vec<i64> = shown
                .iter()
                .filter(|s| !selected_now.contains(&s.key))
                .map(|s| s.frame)
                .chain([lane.playhead.0])
                .collect();
            let mut best: Option<(f32, i64)> = None;
            for m in &moving {
                for t in &targets {
                    let d = ((m.frame + delta - t) as f32 * ppf).abs();
                    if d <= SNAP && best.is_none_or(|b| d < b.0) {
                        best = Some((d, t - m.frame));
                    }
                }
            }
            if let Some((_, d)) = best {
                delta = d;
            }
        }
        // 모든 키프레임이 자기 클립 안에 남게 함께 멈춘다.
        for m in &moving {
            if let Some(c) = clip_of(m.key.clip) {
                let (lo, hi) = (c.start.0, c.end().0 - 1);
                delta = delta.clamp(lo - m.frame, hi - m.frame);
            }
        }
        delta
    };

    // 누르기.
    if (response.drag_started_by(egui::PointerButton::Primary) || response.clicked())
        && let Some(p) = ui.input(|i| i.pointer.press_origin()).or(pointer)
    {
        if head.contains(p) {
            with_state(ui.ctx(), |s| s.gesture = Some(Gesture::Scrub));
        } else if let Some(k) = hit(p) {
            with_state(ui.ctx(), |s| {
                if shift {
                    if let Some(i) = s.selected.iter().position(|x| *x == k.key) {
                        if !response.drag_started() {
                            s.selected.remove(i);
                        }
                    } else {
                        s.selected.push(k.key);
                    }
                } else if !(response.drag_started() && s.selected.contains(&k.key)) {
                    s.selected = vec![k.key];
                }
                if response.drag_started() {
                    s.gesture = Some(Gesture::Move { anchor: k.frame });
                }
            });
            actions.push(Action::Seek(SeqFrame(k.frame)));
        } else if let Some(mark) = hit_mark(p) {
            let anchor = marks[mark].2;
            if response.drag_started() {
                with_state(ui.ctx(), |s| s.gesture = Some(Gesture::MoveMark { mark, anchor }));
            }
            actions.push(Action::Seek(SeqFrame(anchor)));
        } else if keys_area.contains(p) {
            with_state(ui.ctx(), |s| {
                if response.drag_started() {
                    s.base = if shift { s.selected.clone() } else { Vec::new() };
                    s.gesture = Some(Gesture::Marquee { from: p, add: shift });
                } else if !shift {
                    s.selected.clear();
                }
            });
        }
    }
    let gesture = with_state(ui.ctx(), |s| s.gesture);
    let escape = ui.input(|i| i.key_pressed(egui::Key::Escape));
    let mut preview = 0i64;
    // 끄는 시간 다시 매기기 키프레임과 옮겨 보일 프레임 수.
    let mut mark_preview: Option<(usize, i64)> = None;
    match gesture {
        Some(Gesture::MoveMark { mark, anchor }) => {
            if let Some((p, &(clip, key, _, _))) = pointer.zip(marks.get(mark)) {
                let to = (lane.frame_at(p.x).round() as i64).clamp(lane.start, lane.end - 1);
                if response.drag_stopped() && to != anchor && !escape {
                    let to = SeqFrame(to);
                    actions.push(Action::Edit(Box::new(EditCommand::MoveRemapKey { clip, key, to })));
                } else if !escape {
                    mark_preview = Some((mark, to - anchor));
                }
            }
        }
        Some(Gesture::Scrub) => {
            if let Some(p) = pointer.filter(|_| response.is_pointer_button_down_on() || response.clicked()) {
                let f = lane.frame_at(p.x).clamp(lane.start as f64, (lane.end - 1) as f64);
                let mut frame = f.round() as i64;
                if shift
                    && let Some(s) = shown
                        .iter()
                        .filter(|s| (lane.x_of(s.frame as f64) - p.x).abs() <= SNAP)
                        .min_by_key(|s| (s.frame - frame).abs())
                {
                    frame = s.frame;
                }
                actions.push(Action::Seek(SeqFrame(frame)));
            }
        }
        Some(Gesture::Move { anchor }) => {
            if let Some(p) = pointer {
                preview = drag_delta(anchor, p);
            }
            if escape {
                preview = 0;
            } else if response.drag_stopped() && preview != 0 {
                let keys = selected_now.clone();
                actions.push(Action::Edit(Box::new(EditCommand::MoveKeyframes {
                    keys: keys.clone(),
                    delta: preview,
                })));
                let moved: Vec<KeyRef> = keys
                    .iter()
                    .map(|k| match clip_of(k.clip) {
                        Some(c) => KeyRef {
                            at: katarina_core::keyframe_edit::moved_key_time(c, lane.rate, k.at, preview),
                            ..*k
                        },
                        None => *k,
                    })
                    .collect();
                with_state(ui.ctx(), |s| s.selected = moved);
                preview = 0;
            }
        }
        Some(Gesture::Marquee { from, add }) => {
            if let Some(p) = pointer {
                let rect = Rect::from_two_pos(from, p).intersect(keys_area);
                painter.rect_filled(rect, 0.0, theme::accent().gamma_multiply(0.15));
                painter.rect_stroke(rect, 0.0, Stroke::new(1.0, theme::accent()), egui::StrokeKind::Inside);
                let inside: Vec<KeyRef> = shown
                    .iter()
                    .filter(|s| rect.contains(pos2(lane.x_of(s.frame as f64), s.y)))
                    .map(|s| s.key)
                    .collect();
                with_state(ui.ctx(), |s| {
                    let mut chosen = if add { s.base.clone() } else { Vec::new() };
                    chosen.extend(inside.into_iter().filter(|k| !s.base.contains(k) || !add));
                    chosen.dedup();
                    s.selected = chosen;
                });
            }
            if escape {
                with_state(ui.ctx(), |s| s.selected = s.base.clone());
            }
        }
        None => {}
    }
    if escape || !ui.input(|i| i.pointer.primary_down()) {
        with_state(ui.ctx(), |s| s.gesture = None);
    }

    // 오른쪽 클릭: 누른 키프레임의 메뉴.
    if response.secondary_clicked()
        && let Some(p) = pointer
    {
        let key = hit(p).map(|s| s.key);
        with_state(ui.ctx(), |s| {
            s.menu = key;
            if let Some(k) = key.filter(|k| !s.selected.contains(k)) {
                s.selected = vec![k];
            }
        });
    }
    let menu_key = with_state(ui.ctx(), |s| s.menu);
    if let Some(key) = menu_key {
        let current = shown.iter().find(|s| s.key == key).map(|s| s.interp);
        response.context_menu(|ui| menu_body(ui, key, current, actions));
    }

    // 그래프(키프레임 영역 위에, 누르기를 먼저 받는다).
    super::effect_controls_graph::finish(
        ui,
        clips,
        (lane.left, lane.right, lane.start, lane.end, lane.rate),
        actions,
    );

    // 키프레임(끄는 중이면 옮겨 보이는 자리에).
    let selected = with_state(ui.ctx(), |s| s.selected.clone());
    for s in &shown {
        let on = selected.contains(&s.key);
        let frame = s.frame + if on { preview } else { 0 };
        let c = pos2(lane.x_of(frame as f64), s.y);
        if !keys_area.expand(8.0).contains(c) {
            continue;
        }
        // 접근성 이름만 단다(누르기는 영역이 받는다).
        let label = tf!("{name} 키프레임 {n}", name = s.name, n = s.nth);
        ui.interact(
            Rect::from_center_size(c, vec2(15.0, 15.0)),
            egui::Id::unique(("lane-key", s.key.clip, s.key.target, s.key.at)),
            Sense::hover(),
        )
        .widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, &label));
        glyph(&painter, c, s.interp, if on { KEY_SELECTED } else { KEY });
    }
    for (i, (clip, key, frame, y)) in marks.into_iter().enumerate() {
        let frame = frame
            + mark_preview
                .filter(|(mark, _)| *mark == i)
                .map_or(0, |(_, delta)| delta);
        let c = pos2(lane.x_of(frame as f64), y);
        if keys_area.expand(8.0).contains(c) {
            // 접근성 이름만 단다(누르기는 영역이 받는다).
            let label = tf!("시간 다시 매기기 속도 키프레임 {n}", n = key + 1);
            ui.interact(
                Rect::from_center_size(c, vec2(15.0, 15.0)),
                egui::Id::unique(("lane-mark", clip, key)),
                Sense::hover(),
            )
            .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &label));
            glyph(&painter, c, Interp::Linear, KEY);
        }
    }
    // 재생 헤드.
    if (lane.start..=lane.end).contains(&lane.playhead.0) {
        let x = lane.x_of(lane.playhead.0 as f64);
        let tip = head.top() + RULER_H;
        painter.add(Shape::convex_polygon(
            vec![
                pos2(x - 5.0, tip - 13.0),
                pos2(x + 5.0, tip - 13.0),
                pos2(x + 5.0, tip - 5.0),
                pos2(x, tip),
                pos2(x - 5.0, tip - 5.0),
            ],
            PLAYHEAD,
            Stroke::NONE,
        ));
        painter.vline(x, tip..=area.bottom(), Stroke::new(1.0, PLAYHEAD));
    }
}

/// 보간마다의 모양: 선형 ◆, 홀드 ■(9×9), 베지어 종류 ●(반지름 5.5).
fn glyph(painter: &egui::Painter, c: Pos2, interp: Interp, colour: Color32) {
    match interp {
        Interp::Linear => {
            let r = 5.0;
            painter.add(Shape::convex_polygon(
                vec![c + vec2(0.0, -r), c + vec2(r, 0.0), c + vec2(0.0, r), c + vec2(-r, 0.0)],
                colour,
                Stroke::NONE,
            ));
        }
        Interp::Hold => {
            painter.rect_filled(Rect::from_center_size(c, vec2(9.0, 9.0)), 0.0, colour);
        }
        _ => {
            painter.circle_filled(c, 5.5, colour);
        }
    }
}

/// 눈금자: 시퀀스 타임코드, 이름은 80점 이상 띄워서, 작은 눈금은 8점 이상.
fn ruler(painter: &egui::Painter, lane: &Lane, head: Rect) {
    let base = (lane.rate.as_f64().round() as i64).max(1);
    let ppf = lane.px_per_frame();
    let mut steps = vec![1, 2, 5, 10, (base / 2).max(1), base];
    steps.extend([2, 5, 10, 15, 30, 60, 120, 300, 600, 1800, 3600].map(|k| base * k));
    let label = steps
        .iter()
        .copied()
        .find(|s| *s as f32 * ppf >= 80.0)
        .unwrap_or(base * 3600);
    let minor = steps
        .iter()
        .copied()
        .find(|s| *s as f32 * ppf >= 8.0 && label % s == 0)
        .unwrap_or(label);
    let bottom = head.top() + RULER_H - 1.0;
    let first = lane.start - lane.start.rem_euclid(minor);
    let mut f = first;
    let mut guard = 0;
    while f <= lane.end && guard < 4096 {
        guard += 1;
        if f >= lane.start {
            let x = lane.x_of(f as f64);
            let big = f % label == 0;
            let len = if big { 7.0 } else { 3.0 };
            painter.vline(
                x,
                (bottom - len)..=bottom,
                Stroke::new(1.0, Color32::from_rgb(0x8d, 0x8d, 0x8d)),
            );
            if big {
                painter.text(
                    pos2(x, head.top() + 7.0),
                    egui::Align2::CENTER_CENTER,
                    crate::text::smpte(f, lane.rate),
                    theme::ui(10.0),
                    Color32::from_rgb(0xb0, 0xb0, 0xb0),
                );
            }
        }
        f += minor;
    }
}

/// 줄(그래픽 레이어 매개변수 포함)의 키프레임을 알린다: 시퀀스 프레임은 그 클립에서.
pub(super) fn register_keys(
    ui: &Ui,
    name: &str,
    clip: &Clip,
    rate: FrameRate,
    target: KeyTarget,
    keys: impl Iterator<Item = (Tick, Interp)>,
    y: f32,
) {
    for (n, (at, interp)) in keys.enumerate() {
        let frame = clip.key_frame(at, rate).0;
        register(
            ui,
            name,
            n + 1,
            KeyRef {
                clip: clip.id,
                target,
                at,
            },
            frame,
            interp,
            y,
        );
    }
}

/// 키프레임 메뉴: 잘라내기, 복사, 붙여넣기, 지우기, 보간 7가지. 누른 키프레임이 골라져 있으면 고른 것 모두에,
/// 아니면 누른 것에만 한다.
pub(super) fn menu_body(ui: &mut Ui, key: KeyRef, current: Option<Interp>, actions: &mut Vec<Action>) {
    theme::menu_style(ui.style_mut());
    let (selected, can_paste) = with_state(ui.ctx(), |s| (s.selected.clone(), s.can_paste));
    let keys = if selected.contains(&key) { selected } else { vec![key] };
    for (label, cut) in [(t!("잘라내기"), true), (t!("복사"), false)] {
        if ui.button(label).clicked() {
            actions.push(Action::CopyKeys {
                keys: keys.clone(),
                cut,
            });
            ui.close();
        }
    }
    if ui.add_enabled(can_paste, egui::Button::new(t!("붙여넣기"))).clicked() {
        actions.push(Action::PasteKeys);
        ui.close();
    }
    if ui.button(t!("지우기")).clicked() {
        actions.push(Action::Edit(Box::new(EditCommand::DeleteKeyframes {
            keys: keys.clone(),
        })));
        ui.close();
    }
    ui.separator();
    for (n, interp) in Interp::MENU.into_iter().enumerate() {
        if n == 5 {
            ui.separator();
        }
        if ui
            .selectable_label(current == Some(interp), t_dyn(interp.name()))
            .clicked()
        {
            actions.push(Action::Edit(Box::new(EditCommand::SetInterpolation {
                keys: keys.clone(),
                interp,
            })));
            ui.close();
        }
    }
}

/// 고른 키프레임.
pub(super) fn selected(ctx: &egui::Context) -> Vec<KeyRef> {
    with_state(ctx, |s| s.selected.clone())
}

/// 이번 프레임 키프레임 영역의 (왼쪽, 오른쪽, 시작 프레임, 끝 프레임).
pub(super) fn bounds(ctx: &egui::Context) -> Option<(f32, f32, i64, i64)> {
    with_state(ctx, |s| s.lane.map(|l| (l.left, l.right, l.start, l.end)))
}
