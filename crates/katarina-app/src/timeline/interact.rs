//! 타임라인의 마우스 조작: 누르기, 끌기, 스냅.
//!
//! 규칙은 FilmCraft(`crates/ui-egui/src/panels/timeline/interact.rs`, `timeline_hit.rs`,
//! `timeline/snap.rs`)와 같다.
//!
//! - 선택 도구로 클립을 누르면 클립과 연결 클립을 고른다. ⌥는 한쪽만, ⇧는 더하거나 뺀다.
//!   클립 아래쪽(이름 띠 아래)의 전환을 누르면 전환을 고르고, 끝을 끌면 길이가 바뀌고, 두 번 누르면
//!   길이를 입력한다.
//! - 효과 패널에서 끌어 온 전환은 포인터 아래 클립의 가까운 끝에 놓이고, 포인터가 컷의 어느 쪽에
//!   있는지에 따라 컷 끝·컷 중앙·컷 시작으로 정렬된다.
//! - 클립을 끌면 옮긴다. 놓을 때 ⌘는 삽입, ⌥는 복사다.
//! - 편집점(클립 끝 안팎 7점)을 끌면 다듬는다. ⌘는 리플, ⌘⇧는 롤링, ⌥는 연결 클립 없이.
//! - 빈 곳을 끌면 사각형으로 고르고, 누르기만 하면 선택을 풀고 두 클립 사이의 빈 구간을 고른다
//!   (지우기·리플 삭제로 닫는다).
//! - 눈금자를 누르거나 끌면 재생 헤드가 따라온다. 마커를 누르면 스냅 없이 그 시작으로 가고, 두 번 누르면 마커
//!   편집, 오른쪽 단추는 마커 메뉴(마커가 아니면 눈금자 메뉴)다. 마커는 끌어 옮기지 않는다(FilmCraft와 같다).
//! - Esc는 진행 중인 끌기를 취소한다.
//! - 클립을 오른쪽으로 누르면(고르지 않았으면 먼저 고르고) 클립 메뉴가, 빈 구간이면 그 구간을 고르고
//!   리플 삭제 메뉴가 열린다. 메뉴의 연결 해제는 누른 클립만 고른 채로 둔다.
//! - 프로젝트 패널이나 소스 모니터에서 끌어 온 원본은 포인터 아래 트랙과 시점에 덮어쓰고, ⌘는
//!   삽입한다. 트랙 위아래의 빈 곳에 놓으면 새 트랙을 만든다.

use eframe::egui::{Button, Color32, CursorIcon, Key, Modifiers, PointerButton, Pos2, Rect, Response, Ui, pos2};
use katarina_core::{
    Align, ClipId, Edge, EditCommand, EditPoint, MarkerChange, MarkerColor, MarkerId, MarkerOwner, PlaceTrack, Project,
    SeqFrame, Sequence, Track, TrackId, TrackKind, TransitionId, TransitionKind, TrimKind,
};
use katarina_i18n::{t, t_dyn};

use super::layout::Layout;
use super::{AUDIO_H, Dropping, EDGE_PX, SNAP_PX, TimelineEvent, TimelineInput, TimelineView, Tool, VIDEO_H};
use crate::menu::Command;
use crate::theme;

/// 진행 중인 끌기.
#[derive(Clone, Debug)]
pub(crate) enum Drag {
    /// 눈금자를 눌렀다: 재생 헤드가 따라온다.
    Scrub,
    Move {
        clips: Vec<ClipId>,
        /// 잡은 클립의 트랙(줄 차이로 트랙 이동을 센다).
        from_track: TrackId,
        grab_frame: f64,
        delta: i64,
        tracks: isize,
        locked: bool,
    },
    Trim {
        clip: ClipId,
        edge: Edge,
        mode: TrimMode,
        linked: bool,
        /// 끌기 시작 때 편집점 위치.
        at: SeqFrame,
        grab_frame: f64,
        delta: i64,
    },
    /// 속도 조정 도구로 끝을 끈다.
    Stretch {
        clip: ClipId,
        edge: Edge,
        linked: bool,
        /// 끌기 시작 때 편집점 위치.
        at: SeqFrame,
        grab_frame: f64,
        delta: i64,
    },
    /// 리믹스 도구로 음악 클립의 끝을 끈다: 놓으면 새 길이로 리믹스한다.
    Remix {
        clip: ClipId,
        at: SeqFrame,
        grab_frame: f64,
        delta: i64,
    },
    Slip {
        clip: ClipId,
        grab_frame: f64,
        delta: i64,
    },
    Slide {
        clip: ClipId,
        grab_frame: f64,
        delta: i64,
    },
    Marquee {
        origin: Pos2,
        /// 끌기 전 선택(⇧·⌘로 더할 때 유지).
        base: Vec<ClipId>,
    },
    Hand {
        origin_x: f32,
        scroll: f64,
    },
    /// 전환의 끝을 끈다(길이 바꾸기).
    TransitionEdge {
        id: TransitionId,
        edge: Edge,
        /// 끌기 시작 때 컷 앞·뒤로 걸친 프레임 수.
        before: i64,
        after: i64,
        grab_frame: f64,
        delta: i64,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TrimMode {
    Regular,
    Ripple,
    Roll,
}

/// 오른쪽 클릭 메뉴의 대상.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MenuTarget {
    /// 오른쪽으로 누른 클립.
    Clip(ClipId),
    Gap,
    Transition(TransitionId),
    /// 눈금자의 마커(누르면 재생 헤드가 그 시작으로 간다).
    Marker(MarkerId),
    /// 마커가 아닌 눈금자.
    Ruler,
}

/// 포인터 아래에 있는 것.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Hit {
    Ruler,
    Edge {
        clip: ClipId,
        edge: Edge,
    },
    Body {
        clip: ClipId,
    },
    /// 전환. `edge`는 잡은 끝(가운데면 `None`).
    Transition {
        id: TransitionId,
        edge: Option<Edge>,
    },
    Empty {
        track: TrackId,
    },
    Nothing,
}

/// 이번 프레임에 그릴 조작 결과.
#[derive(Default)]
pub(super) struct Outcome {
    /// 끌기 중인 편집을 반영한 시퀀스.
    pub preview: Option<Sequence>,
    pub snap_x: Option<f32>,
    pub marquee: Option<Rect>,
    /// 편집점 괄호: (x, 줄, 색, 괄호가 여는 쪽이 오른쪽인지).
    pub bracket: Option<(f32, Rect, Color32, bool)>,
    /// 자르기 도구가 자를 자리.
    pub razor: Option<(f32, Rect)>,
    /// 끌어 온 원본이 놓일 자리(트랙마다 하나)와 삽입인지.
    pub drop: Vec<Rect>,
    pub drop_insert: bool,
    /// 끌어 온 전환이 놓일 자리: (칸, 컷의 x, 정렬 이름, 이름을 쓸 자리).
    pub transition_drop: Option<(Rect, f32, &'static str, Pos2)>,
    /// 끌어 온 효과가 놓일 클립.
    pub fx_drop: Option<Rect>,
    /// 끌어 온 템플릿이 놓일 자리.
    pub template_drop: Option<Rect>,
}

/// 누르기·끌기·놓기를 해석해 사건을 만들고, 그릴 것을 돌려준다.
pub(super) fn handle(
    view: &mut TimelineView,
    ui: &Ui,
    response: &Response,
    layout: &Layout,
    input: &TimelineInput<'_>,
    events: &mut Vec<TimelineEvent>,
) -> Outcome {
    let project = input.project;
    let Some(sequence) = project.sequence() else {
        return Outcome::default();
    };
    let tool = input.tool;
    let mut out = Outcome::default();
    let modifiers = ui.input(|i| i.modifiers);
    let pointer = response.hover_pos().or_else(|| ui.input(|i| i.pointer.latest_pos()));

    // Esc는 끌기를 취소한다. 버튼을 놓을 때까지 아무것도 하지 않는다.
    if view.drag.is_some() && ui.input(|i| i.key_pressed(Key::Escape)) {
        view.drag = None;
        view.cancelled = true;
    }
    if view.cancelled {
        if !ui.input(|i| i.pointer.any_down()) {
            view.cancelled = false;
        }
        return out;
    }

    // 누른 순간: 선택과 눈금자.
    if response.is_pointer_button_down_on()
        && ui.input(|i| i.pointer.primary_pressed())
        && let Some(p) = ui.input(|i| i.pointer.press_origin())
    {
        press(view, layout, sequence, project, tool, modifiers, p, events);
    }

    // 끌기 시작.
    if response.drag_started_by(PointerButton::Primary)
        && let Some(origin) = ui.input(|i| i.pointer.press_origin())
    {
        view.drag = start_drag(view, layout, sequence, project, tool, modifiers, origin, events);
    }

    // 끄는 중.
    if let (Some(drag), Some(p)) = (view.drag.clone(), pointer) {
        let updated = update_drag(view, layout, sequence, project, drag, p, modifiers, &mut out, events);
        view.drag = Some(updated);
        auto_scroll(view, layout, p);
    }

    // 끌기 중 미리 보기.
    if let Some(drag) = &view.drag {
        if let Some(command) = command_of(drag, sequence, modifiers) {
            match project.preview(command) {
                Ok(seq) => out.preview = Some(seq),
                Err(_) => ui.ctx().set_cursor_icon(CursorIcon::NotAllowed),
            }
        }
        if let Drag::Move { locked: true, .. } = drag {
            ui.ctx().set_cursor_icon(CursorIcon::NotAllowed);
        }
        // 리믹스는 놓은 뒤 음악을 분석해 짜므로 새 길이만 보인다.
        if let Drag::Remix { clip, at, delta, .. } = drag
            && let Some((track, c)) = sequence.clip(*clip)
            && let Some(row) = layout.row(track.id)
        {
            let lane = layout.visible(row);
            let (left, right) = (layout.x_of(c.start.0 as f64), layout.x_of((at.0 + delta) as f64));
            out.drop = vec![Rect::from_x_y_ranges(left..=right, lane.y_range())];
            out.bracket = Some((right, lane, theme::TRIM_ROLL, false));
            ui.ctx().set_cursor_icon(CursorIcon::ResizeColumn);
        }
        if let Drag::Marquee { origin, .. } = drag
            && let Some(p) = pointer
        {
            out.marquee = Some(Rect::from_two_pos(*origin, p).intersect(layout.content));
        }
    }

    // 놓음.
    if response.drag_stopped() {
        match view.drag.take() {
            Some(Drag::Remix { clip, at, delta, .. }) if delta != 0 => {
                let frames = sequence.clip(clip).map_or(1, |(_, c)| at.0 + delta - c.start.0);
                events.push(TimelineEvent::Remix(clip, frames));
            }
            Some(drag) => {
                if let Some(command) = command_of(&drag, sequence, modifiers) {
                    events.push(TimelineEvent::Edit(Box::new(command)));
                }
            }
            None => {}
        }
    } else if response.clicked()
        && view.drag.is_none()
        && let Some(p) = response.interact_pointer_pos()
    {
        click(view, layout, sequence, tool, modifiers, p, events);
    }

    // 눈금자의 마커를 두 번 누르면 마커 편집을 연다(어느 도구든, FilmCraft와 같다).
    let mut marker_double_clicked = false;
    if response.double_clicked()
        && let Some(p) = response.interact_pointer_pos()
        && let Some(m) = layout.marker_at(sequence, p)
    {
        events.push(TimelineEvent::EditMarker(m.id));
        marker_double_clicked = true;
    }
    // 선택 도구로 클립을 두 번 누르면 소스 모니터에 연다(끝 말고 몸통). 전환을 두 번 누르면 길이를
    // 입력한다(전환 지속 시간 설정).
    if response.double_clicked()
        && !marker_double_clicked
        && tool == Tool::Selection
        && let Some(p) = response.interact_pointer_pos()
    {
        match hit(layout, sequence, p, tool) {
            Hit::Body { clip } => events.push(TimelineEvent::Open(clip)),
            Hit::Transition { id, .. } => events.push(TimelineEvent::TransitionDuration(id)),
            _ => {}
        }
    }

    // 오른쪽 클릭: 고르지 않은 클립은 먼저 고르고(연결 클립과 함께) 클립 메뉴를, 두 클립 사이는
    // 그 빈 구간을 고르고 리플 삭제 메뉴를 연다(FilmCraft와 같다).
    if response.secondary_clicked()
        && let Some(p) = response.interact_pointer_pos()
    {
        // 눈금자: 마커 위면 재생 헤드를 그 시작으로 옮기고 마커 메뉴를, 아니면 눈금자 메뉴를 연다.
        let marker = layout.marker_at(sequence, p);
        if let Some(m) = marker {
            events.push(TimelineEvent::Seek(m.at));
        }
        view.menu = match hit(layout, sequence, p, Tool::Selection) {
            Hit::Ruler => Some(marker.map_or(MenuTarget::Ruler, |m| MenuTarget::Marker(m.id))),
            Hit::Transition { id, .. } => {
                if !project.selected_transitions().contains(&id) {
                    events.push(TimelineEvent::SelectTransition(id, false));
                }
                Some(MenuTarget::Transition(id))
            }
            Hit::Body { clip } | Hit::Edge { clip, .. } => {
                if !project.selection().contains(&clip) {
                    events.push(TimelineEvent::Select(group_of(view, sequence, clip, false)));
                }
                Some(MenuTarget::Clip(clip))
            }
            Hit::Empty { track } => {
                let at = layout.frame_at(p.x);
                let gap = sequence
                    .track(track)
                    .filter(|t| !t.locked)
                    .is_some_and(|t| t.gaps().iter().any(|&(s, e)| s <= at && at < e));
                events.push(TimelineEvent::Select(Vec::new()));
                events.push(TimelineEvent::SelectGap(track, at));
                gap.then_some(MenuTarget::Gap)
            }
            _ => None,
        };
    }
    if let Some(target) = view.menu {
        let (copied, source_open) = (input.copied, input.source_open);
        response.context_menu(|ui| context_menu(ui, project, sequence, target, (copied, source_open), events));
    }

    // 끌기가 없을 때: 커서와 편집점 괄호, 자르기 자리.
    if view.drag.is_none()
        && let Some(p) = response.hover_pos()
    {
        hover(view, layout, sequence, tool, modifiers, p, ui, &mut out);
    }
    if let Some(Drag::Trim { clip, edge, mode, .. }) = &view.drag {
        let shown = out.preview.as_ref().unwrap_or(sequence);
        out.bracket = bracket(layout, shown, *clip, *edge, *mode);
        ui.ctx().set_cursor_icon(CursorIcon::ResizeColumn);
    }
    if let Some(Drag::Stretch { clip, edge, .. }) = &view.drag {
        let shown = out.preview.as_ref().unwrap_or(sequence);
        out.bracket = bracket(layout, shown, *clip, *edge, TrimMode::Regular);
        ui.ctx().set_cursor_icon(CursorIcon::ResizeColumn);
    }
    out
}

/// 효과 패널에서 끌어 온 전환: 포인터 아래 클립의 가까운 끝 편집점에 놓일 자리와 정렬을 보이고,
/// 버튼을 놓으면 놓는다. 포인터가 컷에서 전환 길이의 반보다 왼쪽이면 컷 끝, 오른쪽이면 컷 시작,
/// 그 사이면 컷 중앙이다(FilmCraft와 같다). 놓은 뒤에는 그 클립을 고른다.
pub(super) fn transition_drop(
    ui: &Ui,
    layout: &Layout,
    project: &Project,
    sequence: &Sequence,
    kind: TransitionKind,
    out: &mut Outcome,
    events: &mut Vec<TimelineEvent>,
) {
    let Some(p) = ui.input(|i| i.pointer.hover_pos()) else {
        return;
    };
    let Some(row) = layout.row_at(p) else {
        return;
    };
    let Some(track) = sequence.track(row.track).filter(|t| t.kind == kind.track()) else {
        return;
    };
    let at = layout.frame_f(p.x);
    let Some(clip) = track
        .clips()
        .iter()
        .find(|c| (c.start.0 as f64) <= at && at < c.end().0 as f64)
    else {
        return;
    };
    let (left, right) = (layout.x_of(clip.start.0 as f64), layout.x_of(clip.end().0 as f64));
    let edge = if p.x - left < right - p.x { Edge::In } else { Edge::Out };
    let cut = if edge == Edge::In { clip.start } else { clip.end() };
    let half = sequence.default_transition_frames(track.kind) as f64 / 2.0;
    let align = if at < cut.0 as f64 - half {
        Align::End
    } else if at > cut.0 as f64 + half {
        Align::Start
    } else {
        Align::Center
    };
    let command = EditCommand::PlaceTransition {
        kind,
        clip: clip.id,
        edge,
        align,
    };
    let Ok(preview) = project.preview(command.clone()) else {
        ui.ctx().set_cursor_icon(CursorIcon::NotAllowed);
        return;
    };
    let placed = preview.track(track.id).and_then(|t| {
        t.transitions()
            .iter()
            .filter_map(|x| t.transition_span(x).map(|s| (x, s)))
            .find(|(_, (_, _, c))| *c == cut)
    });
    let Some((placed, (start, end, _))) = placed else {
        return;
    };
    let label = match (placed.from, placed.to) {
        (Some(_), None) => t_dyn(Align::End.name()),
        (None, Some(_)) => t_dyn(Align::Start.name()),
        _ => t_dyn(align.name()),
    };
    let rect = Rect::from_min_max(
        pos2(layout.x_of(start.0 as f64), row.rect.top() + 1.0),
        pos2(layout.x_of(end.0 as f64), row.rect.bottom() - 1.0),
    );
    out.transition_drop = Some((rect, layout.x_of(cut.0 as f64), label, pos2(p.x, row.rect.top() + 10.0)));
    if ui.input(|i| i.pointer.any_released()) {
        events.push(TimelineEvent::Edit(Box::new(command)));
        events.push(TimelineEvent::Select(vec![clip.id]));
    }
}

/// 효과 패널에서 끌어 온 효과나 효과 사전 설정.
#[derive(Clone, Copy)]
pub(super) enum Applied<'a> {
    Effect(katarina_core::FxKind),
    Preset(&'a katarina_core::EffectPreset),
}

impl Applied<'_> {
    /// `kind` 트랙의 클립이 받는지.
    fn accepts(self, kind: TrackKind) -> bool {
        match self {
            Applied::Effect(fx) => fx.track() == kind,
            Applied::Preset(preset) => preset.applies_to(kind),
        }
    }

    fn command(self, clips: Vec<ClipId>) -> EditCommand {
        match self {
            Applied::Effect(kind) => EditCommand::ApplyFx { clips, kind },
            Applied::Preset(preset) => EditCommand::ApplyPreset {
                clips,
                preset: Box::new(preset.clone()),
            },
        }
    }
}

/// 끌어 온 효과나 사전 설정: 포인터 아래가 그것을 받는 클립(비디오 효과는 영상 클립, 오디오 효과는 소리 클립,
/// 잠기지 않은 트랙)이면 그 클립에 파란 테두리를 그리고, 버튼을 놓으면 그 클립에만(사전 설정은 연결 클립도)
/// 적용하고 그 클립을 고른다(효과 컨트롤에 보인다). 사전 설정을 비디오 트랙의 빈 곳이나 맨 위 비디오 트랙 위에
/// 놓으면 그 자리에 조정 레이어를 만든다([`layer_drop`]).
pub(super) fn fx_drop(
    ui: &Ui,
    layout: &Layout,
    project: &Project,
    sequence: &Sequence,
    applied: Applied<'_>,
    out: &mut Outcome,
    events: &mut Vec<TimelineEvent>,
) {
    let Some(p) = ui.input(|i| i.pointer.hover_pos()) else {
        return;
    };
    let Some(row) = layout.row_at(p) else {
        if let Applied::Preset(preset) = applied
            && let Some((TrackKind::Video, lane)) = layout.new_track_at(p, VIDEO_H, AUDIO_H)
        {
            layer_drop(ui, layout, preset, None, lane, out, events);
        }
        return;
    };
    let Some(track) = sequence.track(row.track).filter(|t| applied.accepts(t.kind)) else {
        return;
    };
    let at = layout.frame_f(p.x);
    let Some(clip) = track
        .clips()
        .iter()
        .find(|c| (c.start.0 as f64) <= at && at < c.end().0 as f64)
    else {
        if let Applied::Preset(preset) = applied
            && track.kind == TrackKind::Video
        {
            layer_drop(
                ui,
                layout,
                preset,
                Some(track),
                row.rect.intersect(layout.visible(row)),
                out,
                events,
            );
        }
        return;
    };
    if track.locked {
        ui.ctx().set_cursor_icon(CursorIcon::NotAllowed);
        return;
    }
    out.fx_drop = Some(Rect::from_min_max(
        pos2(layout.x_of(clip.start.0 as f64), row.rect.top() + 1.0),
        pos2(layout.x_of(clip.end().0 as f64), row.rect.bottom() - 1.0),
    ));
    if ui.input(|i| i.pointer.any_released()) {
        events.push(TimelineEvent::Edit(Box::new(applied.command(vec![clip.id]))));
        if !project.selection().contains(&clip.id) {
            events.push(TimelineEvent::Select(sequence.linked(clip.id)));
        }
    }
}

/// 사전 설정을 비디오 트랙 `track`의 빈 곳(없으면 맨 위 비디오 트랙 위의 새 트랙 자리)에 끌어 왔다: 포인터 자리의
/// 프레임부터 사진 기본 길이(다음 클립이 먼저 오면 그 앞까지)의 조정 레이어 자리(`lane` 줄)를 보여 주고, 놓으면 그
/// 자리에 조정 레이어를 만들어 사전 설정을 적용한다. 레이어의 끝을 다듬어 효과를 줄 구간을 정한다.
fn layer_drop(
    ui: &Ui,
    layout: &Layout,
    preset: &katarina_core::EffectPreset,
    track: Option<&Track>,
    lane: Rect,
    out: &mut Outcome,
    events: &mut Vec<TimelineEvent>,
) {
    let Some(p) = ui.input(|i| i.pointer.hover_pos()) else {
        return;
    };
    if track.is_some_and(|t| t.locked) {
        ui.ctx().set_cursor_icon(CursorIcon::NotAllowed);
        return;
    }
    let at = layout.frame_at(p.x);
    let length = katarina_core::defaults::get().still.frames(layout.rate);
    let next = track.and_then(|t| t.clips().iter().map(|c| c.start.0).filter(|s| *s > at.0).min());
    let end = next.map_or(at.0 + length, |n| n.min(at.0 + length));
    if end <= at.0 {
        return;
    }
    out.drop = vec![Rect::from_min_max(
        pos2(layout.x_of(at.0 as f64), lane.top() + 1.0),
        pos2(layout.x_of(end as f64), lane.bottom() - 1.0),
    )];
    out.drop_insert = false;
    if ui.input(|i| i.pointer.any_released()) {
        events.push(TimelineEvent::Edit(Box::new(EditCommand::PresetLayer {
            preset: Box::new(preset.clone()),
            at,
            frames: end - at.0,
            track: track.map_or(PlaceTrack::New, |t| PlaceTrack::Track(t.id)),
        })));
    }
}

/// 끌어 온 그래픽 템플릿: 포인터 자리의 프레임(스냅)에, 비디오 트랙 줄 위면 그 트랙에(흰 칸 60점을 그린다),
/// 아니면 트랙을 자동으로 골라 놓는다.
pub(super) fn template_drop(
    view: &TimelineView,
    ui: &Ui,
    layout: &Layout,
    sequence: &Sequence,
    out: &mut Outcome,
    events: &mut Vec<TimelineEvent>,
) {
    let Some(p) = ui.input(|i| i.pointer.hover_pos()) else {
        return;
    };
    if !layout.content.contains(p) {
        return;
    }
    let at = SeqFrame(snapped_frame(view, layout, sequence, p.x).0.max(0));
    let row = layout.row_at(p).filter(|r| r.kind == TrackKind::Video);
    if let Some(row) = row {
        let x = layout.x_of(at.0 as f64);
        out.template_drop = Some(Rect::from_min_max(
            pos2(x, row.rect.top() + 1.0),
            pos2(x + 60.0, row.rect.bottom() - 1.0),
        ));
    }
    if ui.input(|i| i.pointer.any_released()) {
        events.push(TimelineEvent::DropTemplate(at, row.map(|r| r.track)));
    }
}

/// 끌어 온 원본: 포인터가 트랙 위에 있으면 놓일 자리를 보여 주고, 버튼을 놓으면 놓는다.
/// FilmCraft와 같이 영상은 포인터 아래 비디오 트랙(소리 줄이면 같은 번호의 비디오 트랙, 없으면
/// V1)에, 소리는 같은 번호의 오디오 트랙(없으면 A1)에 간다. 맨 위 비디오 트랙 위나 맨 아래 오디오
/// 트랙 아래의 빈 곳이면 새 트랙을 만들고, 다른 종류는 같은 번호의 트랙(없으면 그것도 새로)에
/// 간다. 시작은 포인터 자리의 프레임 경계이고 스냅이 켜져 있으면 클립 끝과 재생 헤드에 붙는다.
/// ⌘는 삽입, 아니면 덮어쓰기다.
pub(super) fn drop_target(
    view: &TimelineView,
    ui: &Ui,
    layout: &Layout,
    sequence: &Sequence,
    dropping: Dropping,
    out: &mut Outcome,
    events: &mut Vec<TimelineEvent>,
) {
    let drop = Drop {
        video: dropping.video,
        audio: dropping.audio,
        strict: dropping.strict,
        frames: Some(dropping.frames),
    };
    let Some((at, video, audio)) = drop_place(view, ui, layout, sequence, drop, out) else {
        return;
    };
    let insert = ui.input(|i| i.modifiers.command);
    out.drop_insert = insert;
    if ui.input(|i| i.pointer.any_released()) {
        events.push(TimelineEvent::Edit(Box::new(EditCommand::Place {
            asset: dropping.asset,
            source_in: dropping.source_in,
            frames: dropping.frames,
            at,
            video,
            audio,
            insert,
        })));
    }
}

/// 파일 탐색기에서 끌어 온 파일: 놓일 자리를 보이고, `released`면 놓는다. 길이는 가져와야 알 수 있어 칸의 너비는
/// 정해져 있다.
pub(super) fn file_drop(
    view: &mut TimelineView,
    ui: &Ui,
    layout: &Layout,
    sequence: &Sequence,
    released: bool,
    out: &mut Outcome,
    events: &mut Vec<TimelineEvent>,
) {
    let drop = Drop {
        video: true,
        audio: true,
        strict: false,
        frames: None,
    };
    let Some((at, video, audio)) = drop_place(view, ui, layout, sequence, drop, out) else {
        return;
    };
    view.file_target = true;
    if released {
        events.push(TimelineEvent::DropFiles { at, video, audio });
    }
}

/// 길이를 모르는 파일이 놓일 칸의 너비(점).
const FILE_DROP_W: f32 = 120.0;

/// 끌어 온 것: 놓을 종류, 그 종류의 트랙에만 놓는지, 길이(모르면 `None`).
#[derive(Clone, Copy)]
struct Drop {
    video: bool,
    audio: bool,
    strict: bool,
    frames: Option<i64>,
}

/// 포인터 자리에 놓을 때의 시작과 비디오·오디오 트랙. 놓일 칸과 스냅 선을 `out`에 남긴다.
fn drop_place(
    view: &TimelineView,
    ui: &Ui,
    layout: &Layout,
    sequence: &Sequence,
    drop: Drop,
    out: &mut Outcome,
) -> Option<(SeqFrame, Option<PlaceTrack>, Option<PlaceTrack>)> {
    let p = ui.input(|i| i.pointer.hover_pos())?;
    let carries = |kind| match kind {
        TrackKind::Video => drop.video,
        TrackKind::Audio => drop.audio,
    };
    let (videos, audios) = (sequence.video_tracks(), sequence.audio_tracks());
    let (video, audio, new_band) = if let Some(row) = layout.row_at(p) {
        if drop.strict && !carries(row.kind) {
            return None;
        }
        let same = |tracks: &[Track]| {
            tracks
                .get(row.index)
                .or(tracks.first())
                .map(|t| PlaceTrack::Track(t.id))
        };
        match row.kind {
            TrackKind::Video => (Some(PlaceTrack::Track(row.track)), same(audios), None),
            TrackKind::Audio => (same(videos), Some(PlaceTrack::Track(row.track)), None),
        }
    } else if let Some((kind, band)) = layout.new_track_at(p, VIDEO_H, AUDIO_H) {
        if !carries(kind) {
            return None;
        }
        let partner = |tracks: &[Track], n: usize| tracks.get(n).map_or(PlaceTrack::New, |t| PlaceTrack::Track(t.id));
        match kind {
            TrackKind::Video => (
                Some(PlaceTrack::New),
                Some(partner(audios, videos.len())),
                Some((kind, band)),
            ),
            TrackKind::Audio => (
                Some(partner(videos, audios.len())),
                Some(PlaceTrack::New),
                Some((kind, band)),
            ),
        }
    } else {
        return None;
    };
    let video = video.filter(|_| drop.video);
    let audio = audio.filter(|_| drop.audio);
    let mut at = layout.edge_at(p.x);
    if view.snapping
        && let Some((frame, x)) = snap(view, layout, sequence, at.0, &[], true)
    {
        at = SeqFrame(frame);
        out.snap_x = Some(x);
    }
    let left = layout.x_of(at.0 as f64);
    let right = match drop.frames {
        Some(frames) => layout.x_of((at.0 + frames) as f64),
        None => left + FILE_DROP_W,
    };
    let span = |lane: Rect| Rect::from_min_max(pos2(left, lane.top() + 1.0), pos2(right, lane.bottom() - 1.0));
    // 새 트랙은 빈 곳의 줄에만 그린다(같이 생기는 다른 종류의 새 트랙은 보이지 않는 자리다).
    out.drop = [(video, TrackKind::Video), (audio, TrackKind::Audio)]
        .into_iter()
        .filter_map(|(dest, kind)| match dest? {
            PlaceTrack::Track(track) => layout.row(track).map(|r| span(r.rect).intersect(layout.visible(r))),
            PlaceTrack::New => new_band.filter(|(k, _)| *k == kind).map(|(_, band)| span(band)),
        })
        .collect();
    Some((at, video, audio))
}

/// 누르는 순간의 일: 눈금자는 재생 헤드를 옮기고, 클립은 고른다.
#[allow(clippy::too_many_arguments)]
fn press(
    view: &mut TimelineView,
    layout: &Layout,
    sequence: &Sequence,
    project: &Project,
    tool: Tool,
    modifiers: Modifiers,
    p: Pos2,
    events: &mut Vec<TimelineEvent>,
) {
    match hit(layout, sequence, p, tool) {
        // 마커를 누르면 재생 헤드가 스냅 없이 그 시작으로 간다(선택한 마커 지우기의 대상, FilmCraft와 같다).
        Hit::Ruler => {
            let at = match layout.marker_at(sequence, p) {
                Some(m) => m.at,
                None => snapped_playhead(view, layout, sequence, p.x, modifiers),
            };
            events.push(TimelineEvent::Seek(at));
        }
        Hit::Transition { id, .. } => events.push(TimelineEvent::SelectTransition(id, modifiers.shift)),
        Hit::Body { clip } | Hit::Edge { clip, .. }
            if matches!(
                tool,
                Tool::Selection
                    | Tool::Ripple
                    | Tool::Rolling
                    | Tool::RateStretch
                    | Tool::Remix
                    | Tool::Slip
                    | Tool::Slide
            ) =>
        {
            let selection = project.selection();
            let group = group_of(view, sequence, clip, modifiers.alt);
            let next = if modifiers.shift {
                // ⇧: 더하거나 뺀다.
                if selection.contains(&clip) {
                    selection.iter().copied().filter(|c| !group.contains(c)).collect()
                } else {
                    selection.iter().copied().chain(group).collect()
                }
            } else if selection.contains(&clip) && !modifiers.alt {
                // 이미 고른 클립을 누르면 묶음을 그대로 둔다(끌어서 같이 옮긴다).
                selection.to_vec()
            } else {
                group
            };
            if next != selection {
                events.push(TimelineEvent::Select(next));
            }
        }
        _ => {}
    }
}

/// 클립 메뉴(FilmCraft의 클립 메뉴 중 Katarina에 있는 것)와 빈 구간 메뉴.
fn context_menu(
    ui: &mut Ui,
    project: &Project,
    sequence: &Sequence,
    target: MenuTarget,
    (copied, source_open): (bool, bool),
    events: &mut Vec<TimelineEvent>,
) {
    theme::menu_style(ui.style_mut());
    ui.set_min_width(180.0);
    let clip = match target {
        MenuTarget::Transition(id) => return transition_menu(ui, project, sequence, id, events),
        MenuTarget::Marker(id) => return marker_menu(ui, sequence, id, events),
        MenuTarget::Ruler => return ruler_menu(ui, project, events),
        MenuTarget::Gap => {
            let ripple = Command::RippleDelete;
            if ui
                .add_enabled(project.can_close_gap(), Button::new(ripple.label()))
                .clicked()
            {
                events.push(TimelineEvent::Command(ripple));
                ui.close();
            }
            return;
        }
        MenuTarget::Clip(clip) => clip,
    };
    let selection = project.selection();
    let picked: Vec<_> = selection
        .iter()
        .filter_map(|id| sequence.clip(*id).map(|(_, c)| c))
        .collect();
    let all_enabled = !picked.is_empty() && picked.iter().all(|c| !c.disabled);
    let linked = picked.iter().any(|c| c.link.is_some());
    let video = picked.iter().any(|c| {
        sequence
            .clip(c.id)
            .is_some_and(|(t, _)| t.kind == katarina_core::TrackKind::Video)
    });
    let at_playhead = picked.iter().any(|c| {
        c.contains(project.playhead())
            && sequence
                .clip(c.id)
                .is_some_and(|(t, _)| t.kind == katarina_core::TrackKind::Video)
    });
    // FilmCraft와 같은 묶음과 순서(속도/지속 시간, 비디오 옵션).
    let groups: [&[Command]; 7] = [
        &[
            Command::Cut,
            Command::Copy,
            Command::PasteAttributes,
            Command::RemoveAttributes,
            Command::Clear,
            Command::RippleDelete,
        ],
        &[Command::ReplaceFromSource],
        &[
            Command::Enable,
            Command::Link,
            Command::Group,
            Command::Ungroup,
            Command::Synchronize,
            Command::Nest,
            Command::RevealNested,
        ],
        &[Command::AddMarker],
        &[Command::SpeedDuration, Command::SceneEditDetection],
        &[
            Command::AddFrameHold,
            Command::InsertFrameHoldSegment,
            Command::FitToFrame,
            Command::FillFrame,
        ],
        &[Command::RevealInProject, Command::JoinThroughEdits],
    ];
    for (n, group) in groups.into_iter().enumerate() {
        if n > 0 {
            ui.separator();
        }
        // 레이블은 중첩 묶음 다음(FilmCraft와 같다).
        if n == 3 {
            if let Some(label) = crate::menu::label_menu(ui, !picked.is_empty()) {
                events.push(TimelineEvent::Command(Command::Label(label)));
                ui.close();
            }
            ui.separator();
        }
        for &command in group {
            let label = match command {
                Command::Enable if all_enabled => format!("✓ {}", command.label()),
                Command::Link if linked => t!("연결 해제").to_string(),
                Command::ReplaceFromSource => t!("소스 모니터의 클립으로 바꾸기").to_string(),
                _ => command.label(),
            };
            let enabled = match command {
                Command::AddMarker => true,
                Command::PasteAttributes => copied && !picked.is_empty(),
                Command::ReplaceFromSource => source_open && !picked.is_empty(),
                Command::JoinThroughEdits => sequence.through_edits().iter().any(|e| {
                    let unlocked = sequence.track(e.track).is_some_and(|t| !t.locked);
                    unlocked && (selection.contains(&e.left) || selection.contains(&e.right))
                }),
                Command::Link => linked || picked.len() >= 2,
                Command::Ungroup => picked.iter().any(|c| c.group.is_some()),
                Command::SpeedDuration => picked.iter().any(|c| c.pace.hold.is_none()),
                Command::RevealNested => project.nested_clip().is_some(),
                Command::Synchronize => sequence.sync_units(selection, false).is_ok(),
                Command::AddFrameHold | Command::InsertFrameHoldSegment => at_playhead,
                Command::FitToFrame | Command::FillFrame | Command::SceneEditDetection => video,
                _ => !picked.is_empty(),
            };
            if ui.add_enabled(enabled, Button::new(label)).clicked() {
                events.push(TimelineEvent::Command(command));
                // 연결 해제: 연결돼 있어 함께 골라졌던 클립 중 누른 클립만 남겨 따로 끌 수 있게 한다.
                if command == Command::Link && linked {
                    events.push(TimelineEvent::Select(vec![clip]));
                }
                ui.close();
            }
        }
    }
}

/// 전환 메뉴: 종류(영상은 교차 디졸브·검정으로 물들이기, 소리는 일정 파워)와 지우기. 고른 전환이
/// 여럿이면 같은 트랙 종류의 고른 전환을 함께 바꾼다.
fn transition_menu(
    ui: &mut Ui,
    project: &Project,
    sequence: &Sequence,
    id: TransitionId,
    events: &mut Vec<TimelineEvent>,
) {
    let Some((track, current)) = sequence.transition(id) else {
        ui.close();
        return;
    };
    let chosen: Vec<TransitionId> = if project.selected_transitions().contains(&id) {
        project
            .selected_transitions()
            .iter()
            .copied()
            .filter(|t| sequence.transition(*t).is_some_and(|(tr, _)| tr.kind == track.kind))
            .collect()
    } else {
        vec![id]
    };
    let kinds: &[TransitionKind] = match track.kind {
        TrackKind::Video => &[TransitionKind::CrossDissolve, TransitionKind::DipToBlack],
        TrackKind::Audio => &[
            TransitionKind::ConstantGain,
            TransitionKind::ConstantPower,
            TransitionKind::ExponentialFade,
        ],
    };
    for &kind in kinds {
        let label = if current.kind == kind {
            format!("✓ {}", t_dyn(kind.name()))
        } else {
            t_dyn(kind.name()).to_string()
        };
        if ui.button(label).clicked() {
            if current.kind != kind {
                events.push(TimelineEvent::Edit(Box::new(EditCommand::SetTransitionKind {
                    transitions: chosen.clone(),
                    kind,
                })));
            }
            ui.close();
        }
    }
    ui.separator();
    if ui.button(Command::Clear.label()).clicked() {
        events.push(TimelineEvent::Command(Command::Clear));
        ui.close();
    }
}

/// 눈금자 마커의 메뉴(FilmCraft `timeline/menus.rs`): 마커 편집…, 레이블 ▸, 마커 삭제, 선택한 마커 지우기, 마커
/// 지우기. 마커는 재생 헤드 아래에 있다.
fn marker_menu(ui: &mut Ui, sequence: &Sequence, id: MarkerId, events: &mut Vec<TimelineEvent>) {
    let Some(marker) = sequence.marker(id) else {
        ui.close();
        return;
    };
    let owner = MarkerOwner::Sequence(sequence.id());
    if ui.button(t!("마커 편집…")).clicked() {
        events.push(TimelineEvent::EditMarker(id));
        ui.close();
    }
    let current = marker.custom_color.is_none().then_some(marker.color);
    if let Some(label) = crate::markers::label_menu(ui, current) {
        events.push(TimelineEvent::Edit(Box::new(EditCommand::EditMarkers {
            owner,
            ids: vec![id],
            change: Box::new(MarkerChange {
                color: Some(MarkerColor::Preset(label)),
                ..Default::default()
            }),
        })));
        ui.close();
    }
    if ui.button(t!("마커 삭제")).clicked() {
        events.push(TimelineEvent::Edit(Box::new(EditCommand::DeleteMarkers {
            owner,
            ids: vec![id],
        })));
        ui.close();
    }
    ui.separator();
    for command in [Command::ClearMarker, Command::ClearMarkers] {
        if ui.button(command.label()).clicked() {
            events.push(TimelineEvent::Command(command));
            ui.close();
        }
    }
}

/// 마커가 아닌 눈금자의 메뉴(FilmCraft `RULER_MENU`): 재생 헤드에 시작·끝 표시와 마커.
fn ruler_menu(ui: &mut Ui, project: &Project, events: &mut Vec<TimelineEvent>) {
    let groups: [&[Command]; 4] = [
        &[
            Command::MarkIn,
            Command::MarkOut,
            Command::MarkClip,
            Command::MarkSelection,
        ],
        &[Command::GoToIn, Command::GoToOut],
        &[Command::ClearIn, Command::ClearOut, Command::ClearInOut],
        &[Command::AddMarker],
    ];
    for (n, group) in groups.into_iter().enumerate() {
        if n > 0 {
            ui.separator();
        }
        for &command in group {
            let enabled = command != Command::MarkSelection || !project.selection().is_empty();
            if ui.add_enabled(enabled, Button::new(command.label())).clicked() {
                events.push(TimelineEvent::Command(command));
                ui.close();
            }
        }
    }
}

/// 클립과(⌥가 아니면) 같은 그룹의 클립, 연결 선택이 켜져 있으면 그 연결 클립.
fn group_of(view: &TimelineView, sequence: &Sequence, clip: ClipId, alone: bool) -> Vec<ClipId> {
    if alone {
        vec![clip]
    } else {
        sequence.grouped(&[clip], view.linked_selection)
    }
}

/// 누르기만 하고 놓았을 때.
fn click(
    view: &mut TimelineView,
    layout: &Layout,
    sequence: &Sequence,
    tool: Tool,
    modifiers: Modifiers,
    p: Pos2,
    events: &mut Vec<TimelineEvent>,
) {
    let target = hit(layout, sequence, p, tool);
    match tool {
        Tool::Razor => {
            if let Hit::Body { clip } | Hit::Edge { clip, .. } = target {
                let at = razor_frame(view, layout, sequence, p.x);
                events.push(TimelineEvent::Edit(Box::new(if modifiers.shift {
                    EditCommand::AddEditAllTracks { at }
                } else {
                    EditCommand::Razor { clip, at }
                })));
            }
        }
        Tool::Zoom => {
            let factor = if modifiers.alt { 0.5 } else { 2.0 };
            view.zoom_about(layout, p.x, view.pps * factor);
        }
        Tool::TrackSelectForward | Tool::TrackSelectBackward => {
            if target == Hit::Ruler || target == Hit::Nothing {
                return;
            }
            let at = layout.frame_f(p.x);
            let only = if modifiers.shift {
                layout.row_at(p).map(|r| r.track)
            } else {
                None
            };
            let forward = tool == Tool::TrackSelectForward;
            let mut picked = Vec::new();
            for track in sequence
                .tracks()
                .filter(|t| !t.locked && only.is_none_or(|o| o == t.id))
            {
                for clip in track.clips() {
                    let hit = if forward {
                        clip.end().0 as f64 > at
                    } else {
                        (clip.start.0 as f64) < at
                    };
                    if hit {
                        for c in group_of(view, sequence, clip.id, modifiers.alt) {
                            if !picked.contains(&c) {
                                picked.push(c);
                            }
                        }
                    }
                }
            }
            events.push(TimelineEvent::Select(picked));
        }
        Tool::Hand => {}
        // 그래픽 도구는 타임라인에 오기 전에 선택 도구로 바뀐다([`Tool::in_timeline`]).
        Tool::Selection
        | Tool::Ripple
        | Tool::Rolling
        | Tool::RateStretch
        | Tool::Remix
        | Tool::Slip
        | Tool::Slide
        | Tool::Pen
        | Tool::Rectangle
        | Tool::Ellipse
        | Tool::Type
        | Tool::VerticalType => {
            if let Hit::Empty { track } = target
                && !modifiers.shift
                && !modifiers.command
            {
                events.push(TimelineEvent::Select(Vec::new()));
                events.push(TimelineEvent::SelectGap(track, layout.frame_at(p.x)));
            }
            // 끝을 누르면 그 편집점을 고른다(트림 편집, FilmCraft와 같다): 도구와 끌 때의 키로 유형이 정해지고, ⇧는
            // 더하거나 뺀다.
            if let Hit::Edge { clip, edge } = target
                && matches!(tool, Tool::Selection | Tool::Ripple | Tool::Rolling)
            {
                let kind = match edge_mode(view, layout, sequence, tool, modifiers, clip, edge, p.x) {
                    TrimMode::Ripple => TrimKind::Ripple,
                    TrimMode::Roll => TrimKind::Roll,
                    TrimMode::Regular => TrimKind::Trim,
                };
                let add = modifiers.shift && !modifiers.command;
                events.push(TimelineEvent::SelectEditPoint(EditPoint { clip, edge, kind }, add));
            }
        }
    }
}

/// 끌기를 시작한다.
#[allow(clippy::too_many_arguments)]
fn start_drag(
    view: &TimelineView,
    layout: &Layout,
    sequence: &Sequence,
    project: &Project,
    tool: Tool,
    modifiers: Modifiers,
    origin: Pos2,
    events: &mut Vec<TimelineEvent>,
) -> Option<Drag> {
    let grab_frame = layout.frame_f(origin.x);
    match hit(layout, sequence, origin, tool) {
        Hit::Ruler => Some(Drag::Scrub),
        Hit::Transition {
            id, edge: Some(edge), ..
        } => {
            let (_, t) = sequence.transition(id)?;
            Some(Drag::TransitionEdge {
                id,
                edge,
                before: t.before,
                after: t.frames - t.before,
                grab_frame,
                delta: 0,
            })
        }
        Hit::Transition { .. } => None,
        _ if tool == Tool::Hand => Some(Drag::Hand {
            origin_x: origin.x,
            scroll: view.scroll,
        }),
        Hit::Edge { clip, edge } if matches!(tool, Tool::Selection | Tool::Ripple | Tool::Rolling) => {
            let mode = edge_mode(view, layout, sequence, tool, modifiers, clip, edge, origin.x);
            let (_, c) = sequence.clip(clip)?;
            let at = if edge == Edge::In { c.start } else { c.end() };
            Some(Drag::Trim {
                clip,
                edge,
                mode,
                linked: !modifiers.alt,
                at,
                grab_frame,
                delta: 0,
            })
        }
        Hit::Edge { clip, edge } if tool == Tool::RateStretch => {
            let (_, c) = sequence.clip(clip)?;
            Some(Drag::Stretch {
                clip,
                edge,
                linked: !modifiers.alt,
                at: if edge == Edge::In { c.start } else { c.end() },
                grab_frame,
                delta: 0,
            })
        }
        Hit::Edge { clip, edge: Edge::Out } if tool == Tool::Remix => Some(Drag::Remix {
            clip,
            at: sequence.clip(clip)?.1.end(),
            grab_frame,
            delta: 0,
        }),
        Hit::Body { clip } | Hit::Edge { clip, .. } => match tool {
            Tool::Slip => Some(Drag::Slip {
                clip,
                grab_frame,
                delta: 0,
            }),
            Tool::Slide => Some(Drag::Slide {
                clip,
                grab_frame,
                delta: 0,
            }),
            Tool::Razor | Tool::Zoom | Tool::Hand => None,
            _ => {
                // 누를 때 고른 묶음을 옮긴다(이번 프레임의 선택은 아직 반영 전일 수 있다).
                let selection = project.selection();
                let track_select = matches!(tool, Tool::TrackSelectForward | Tool::TrackSelectBackward);
                let clips = if (selection.contains(&clip) && !modifiers.alt) || track_select {
                    selection.to_vec()
                } else {
                    group_of(view, sequence, clip, modifiers.alt)
                };
                let from_track = sequence.clip(clip)?.0.id;
                Some(Drag::Move {
                    clips,
                    from_track,
                    grab_frame,
                    delta: 0,
                    tracks: 0,
                    locked: false,
                })
            }
        },
        Hit::Empty { .. }
            if matches!(
                tool,
                Tool::Selection
                    | Tool::Ripple
                    | Tool::Rolling
                    | Tool::RateStretch
                    | Tool::Remix
                    | Tool::Slip
                    | Tool::Slide
            ) =>
        {
            let additive = modifiers.shift || modifiers.command;
            let base = if additive {
                project.selection().to_vec()
            } else {
                events.push(TimelineEvent::Select(Vec::new()));
                Vec::new()
            };
            Some(Drag::Marquee { origin, base })
        }
        _ => None,
    }
}

/// 포인터를 따라 끌기 상태를 바꾼다.
#[allow(clippy::too_many_arguments)]
fn update_drag(
    view: &mut TimelineView,
    layout: &Layout,
    sequence: &Sequence,
    project: &Project,
    drag: Drag,
    p: Pos2,
    modifiers: Modifiers,
    out: &mut Outcome,
    events: &mut Vec<TimelineEvent>,
) -> Drag {
    let here = layout.frame_f(p.x);
    match drag {
        Drag::Scrub => {
            let at = snapped_playhead(view, layout, sequence, p.x, modifiers);
            if at != project.playhead() {
                events.push(TimelineEvent::Seek(at));
            }
            if view.snapping
                && let Some(x) = snap_x_of(view, layout, sequence, at)
            {
                out.snap_x = Some(x);
            }
            Drag::Scrub
        }
        Drag::Move {
            clips,
            from_track,
            grab_frame,
            ..
        } => {
            let raw = (here - grab_frame).round() as i64;
            let (first, last) = span(sequence, &clips);
            let mut delta = raw;
            if view.snapping {
                if let Some((frame, x)) = snap(view, layout, sequence, first + raw, &clips, true) {
                    delta = frame - first;
                    out.snap_x = Some(x);
                } else if let Some((frame, x)) = snap(view, layout, sequence, last + raw, &clips, true) {
                    delta = frame - last;
                    out.snap_x = Some(x);
                }
            }
            let delta = delta.max(-first);
            let tracks = track_delta(layout, sequence, &clips, from_track, p);
            let locked = move_touches_lock(sequence, &clips, tracks, modifiers.alt);
            Drag::Move {
                clips,
                from_track,
                grab_frame,
                delta: if locked { 0 } else { delta },
                tracks: if locked { 0 } else { tracks },
                locked,
            }
        }
        Drag::Trim {
            clip,
            edge,
            mode,
            linked,
            at,
            grab_frame,
            ..
        } => {
            let raw = (here - grab_frame).round() as i64;
            let mut delta = raw;
            if view.snapping
                && let Some((frame, x)) = snap(view, layout, sequence, at.0 + raw, &[clip], true)
            {
                delta = frame - at.0;
                out.snap_x = Some(x);
            }
            Drag::Trim {
                clip,
                edge,
                mode,
                linked,
                at,
                grab_frame,
                delta,
            }
        }
        Drag::Stretch {
            clip,
            edge,
            linked,
            at,
            grab_frame,
            ..
        } => {
            let raw = (here - grab_frame).round() as i64;
            let mut delta = raw;
            if view.snapping
                && let Some((frame, x)) = snap(view, layout, sequence, at.0 + raw, &[clip], true)
            {
                delta = frame - at.0;
                out.snap_x = Some(x);
            }
            Drag::Stretch {
                clip,
                edge,
                linked,
                at,
                grab_frame,
                delta,
            }
        }
        // 리믹스는 한 프레임보다 짧아지지 않는다(스냅하지 않는다, FilmCraft와 같다).
        Drag::Remix {
            clip, at, grab_frame, ..
        } => {
            let start = sequence.clip(clip).map_or(0, |(_, c)| c.start.0);
            Drag::Remix {
                clip,
                at,
                grab_frame,
                delta: ((here - grab_frame).round() as i64).max(start + 1 - at.0),
            }
        }
        // 밀어넣기와 슬라이드는 스냅하지 않는다(FilmCraft와 같다).
        Drag::Slip { clip, grab_frame, .. } => Drag::Slip {
            clip,
            grab_frame,
            delta: (here - grab_frame).round() as i64,
        },
        Drag::Slide { clip, grab_frame, .. } => Drag::Slide {
            clip,
            grab_frame,
            delta: (here - grab_frame).round() as i64,
        },
        Drag::Marquee { origin, base } => {
            let rect = Rect::from_two_pos(origin, p);
            let mut picked = base.clone();
            for row in &layout.rows {
                let lane = layout.visible(row);
                if !lane.intersects(rect) {
                    continue;
                }
                let Some(track) = sequence.track(row.track) else {
                    continue;
                };
                for clip in track.clips() {
                    let body = Rect::from_x_y_ranges(
                        layout.x_of(clip.start.0 as f64)..=layout.x_of(clip.end().0 as f64),
                        lane.y_range(),
                    );
                    if body.intersects(rect) {
                        for c in group_of(view, sequence, clip.id, modifiers.alt) {
                            if !picked.contains(&c) {
                                picked.push(c);
                            }
                        }
                    }
                }
            }
            if picked != project.selection() {
                events.push(TimelineEvent::Select(picked));
            }
            Drag::Marquee { origin, base }
        }
        Drag::Hand { origin_x, scroll } => {
            view.scroll = scroll - f64::from(p.x - origin_x) / view.pps;
            view.fitted = false;
            view.clamp_scroll(layout.content.width());
            Drag::Hand { origin_x, scroll }
        }
        Drag::TransitionEdge {
            id,
            edge,
            before,
            after,
            grab_frame,
            ..
        } => Drag::TransitionEdge {
            id,
            edge,
            before,
            after,
            grab_frame,
            delta: (here - grab_frame).round() as i64,
        },
    }
}

/// 끌기가 만들 편집 명령. 바뀐 것이 없으면 `None`.
fn command_of(drag: &Drag, sequence: &Sequence, modifiers: Modifiers) -> Option<EditCommand> {
    match drag {
        Drag::Move {
            clips,
            delta,
            tracks,
            locked: false,
            ..
        } if *delta != 0 || *tracks != 0 => Some(EditCommand::Move {
            clips: clips.clone(),
            delta: *delta,
            video_tracks: *tracks,
            audio_tracks: *tracks,
            insert: modifiers.command,
            copy: modifiers.alt,
        }),
        Drag::Trim {
            clip,
            edge,
            mode,
            linked,
            delta,
            ..
        } if *delta != 0 => Some(match mode {
            TrimMode::Roll => match roll_pair(sequence, *clip, *edge) {
                Some(left) => EditCommand::Roll {
                    clip: left,
                    delta: *delta,
                },
                // 붙은 이웃이 없으면 그냥 다듬는다.
                None => trim(*clip, *edge, *delta, false, *linked),
            },
            TrimMode::Ripple => trim(*clip, *edge, *delta, true, *linked),
            TrimMode::Regular => trim(*clip, *edge, *delta, false, *linked),
        }),
        Drag::Stretch {
            clip,
            edge,
            linked,
            delta,
            ..
        } if *delta != 0 => Some(EditCommand::RateStretch {
            clip: *clip,
            edge: *edge,
            delta: *delta,
            linked: *linked,
        }),
        // 밀어넣기: 끈 방향으로 화면이 따라가도록 소스는 반대로 움직인다.
        Drag::Slip { clip, delta, .. } if *delta != 0 => Some(EditCommand::Slip {
            clip: *clip,
            delta: -*delta,
        }),
        Drag::Slide { clip, delta, .. } if *delta != 0 => Some(EditCommand::Slide {
            clip: *clip,
            delta: *delta,
        }),
        // 왼쪽 끝은 시작을, 오른쪽 끝은 끝을 옮긴다.
        Drag::TransitionEdge {
            id,
            edge,
            before,
            after,
            delta,
            ..
        } if *delta != 0 => Some(EditCommand::SetTransitionSpan {
            transition: *id,
            before: if *edge == Edge::In { before - delta } else { *before },
            after: if *edge == Edge::Out { after + delta } else { *after },
        }),
        _ => None,
    }
}

fn trim(clip: ClipId, edge: Edge, delta: i64, ripple: bool, linked: bool) -> EditCommand {
    EditCommand::Trim {
        clip,
        edge,
        delta,
        ripple,
        linked,
    }
}

/// 롤링할 편집점의 왼쪽 클립: 끝을 잡았으면 그 클립, 시작을 잡았으면 바로 앞에 붙은 클립.
/// 끝을 잡았을 때의 트림(FilmCraft `selection_trim_kind`): 리플·롤 도구는 그 트림, 선택 도구는 ⌘⇧ 롤, ⌘ 리플이다.
/// 설정 ▸ 트림 ▸ "수정 키 없이 선택 도구로 롤 및 리플 트림 선택 허용"이 켜져 있으면 키 없이도 반대쪽에 클립이 붙은
/// 편집점에서 2.5점 안이면 롤, 아니면 리플이고, 꺼져 있으면 보통 트림이다.
#[allow(clippy::too_many_arguments)]
fn edge_mode(
    view: &TimelineView,
    layout: &Layout,
    sequence: &Sequence,
    tool: Tool,
    modifiers: Modifiers,
    clip: ClipId,
    edge: Edge,
    x: f32,
) -> TrimMode {
    /// 롤로 잡는 편집점과의 거리(점, FilmCraft `ROLL_PX`).
    const ROLL_PX: f32 = 2.5;
    match tool {
        Tool::Ripple => TrimMode::Ripple,
        Tool::Rolling => TrimMode::Roll,
        _ if modifiers.command && modifiers.shift => TrimMode::Roll,
        _ if modifiers.command => TrimMode::Ripple,
        _ if view.behaviour.roll_ripple => {
            let cut = sequence
                .clip(clip)
                .map(|(_, c)| if edge == Edge::In { c.start } else { c.end() });
            let near = cut.is_some_and(|cut| (layout.x_of(cut.0 as f64) - x).abs() <= ROLL_PX);
            if near && roll_pair(sequence, clip, edge).is_some() {
                TrimMode::Roll
            } else {
                TrimMode::Ripple
            }
        }
        _ => TrimMode::Regular,
    }
}

fn roll_pair(sequence: &Sequence, clip: ClipId, edge: Edge) -> Option<ClipId> {
    let (track, c) = sequence.clip(clip)?;
    match edge {
        Edge::Out => track.clips().iter().any(|n| n.start == c.end()).then_some(clip),
        Edge::In => track.clips().iter().find(|n| n.end() == c.start).map(|n| n.id),
    }
}

/// 묶음의 첫 시작과 마지막 끝.
fn span(sequence: &Sequence, clips: &[ClipId]) -> (i64, i64) {
    let found = clips
        .iter()
        .filter_map(|c| sequence.clip(*c).map(|(_, c)| (c.start.0, c.end().0)));
    found.fold((i64::MAX, i64::MIN), |(a, b), (s, e)| (a.min(s), b.max(e)))
}

/// 잡은 클립의 줄에서 포인터가 있는 줄까지(같은 종류 안의 순번 차). 모든 클립이 트랙 범위 안에
/// 남도록 줄인다.
fn track_delta(layout: &Layout, sequence: &Sequence, clips: &[ClipId], from: TrackId, p: Pos2) -> isize {
    let (Some(start), Some(here)) = (layout.row(from), layout.row_at(p)) else {
        return 0;
    };
    if start.kind != here.kind {
        return 0;
    }
    let wanted = here.index as isize - start.index as isize;
    let mut range = (isize::MIN, isize::MAX);
    for clip in clips {
        let Some((track, _)) = sequence.clip(*clip) else {
            continue;
        };
        let Some(row) = layout.row(track.id) else { continue };
        let count = match row.kind {
            TrackKind::Video => sequence.video_tracks().len(),
            TrackKind::Audio => sequence.audio_tracks().len(),
        } as isize;
        range.0 = range.0.max(-(row.index as isize));
        range.1 = range.1.min(count - 1 - row.index as isize);
    }
    wanted.clamp(range.0.min(0), range.1.max(0))
}

/// 옮기는 클립이나 놓을 트랙이 잠겨 있는지. 복사는 원래 트랙이 잠겨 있어도 된다.
fn move_touches_lock(sequence: &Sequence, clips: &[ClipId], tracks: isize, copy: bool) -> bool {
    clips.iter().any(|c| {
        let Some((track, _)) = sequence.clip(*c) else {
            return false;
        };
        let lane = match track.kind {
            TrackKind::Video => sequence.video_tracks(),
            TrackKind::Audio => sequence.audio_tracks(),
        };
        let index = lane.iter().position(|t| t.id == track.id).unwrap_or(0) as isize;
        let dest = lane.get((index + tracks).max(0) as usize);
        (track.locked && !copy) || dest.is_some_and(|t| t.locked)
    })
}

/// 포인터 아래에 있는 것. 편집점은 클립 끝 안팎 `EDGE_PX`(클립 폭의 1/3까지)이고, 안쪽이
/// 바깥쪽보다, 같으면 뒤 클립의 시작이 이긴다.
fn hit(layout: &Layout, sequence: &Sequence, p: Pos2, tool: Tool) -> Hit {
    if layout.ruler.contains(p) {
        return Hit::Ruler;
    }
    let Some(row) = layout.row_at(p) else {
        return Hit::Nothing;
    };
    let Some(track) = sequence.track(row.track) else {
        return Hit::Nothing;
    };
    // 전환은 클립 끝보다 먼저 잡힌다(FilmCraft와 같다).
    if matches!(
        tool,
        Tool::Selection | Tool::Ripple | Tool::Rolling | Tool::Slip | Tool::Slide
    ) && let Some((t, r)) = track.transitions().iter().find_map(|t| {
        let (start, end, _) = track.transition_span(t)?;
        let r = layout.transition_rect(row, start, end);
        r.contains(p).then_some((t, r))
    }) {
        // 끝은 짧은 전환이면 좁아져 가운데도 잡을 수 있다(FilmCraft와 같다).
        let zone = EDGE_PX.min(r.width() / 3.0);
        let edge = if p.x - r.left() <= zone {
            Some(Edge::In)
        } else if r.right() - p.x <= zone {
            Some(Edge::Out)
        } else {
            None
        };
        return Hit::Transition { id: t.id, edge };
    }
    // 리믹스 도구는 오디오 트랙 클립의 끝만 잡는다(FilmCraft와 같다).
    let remix = tool == Tool::Remix && track.kind == TrackKind::Audio;
    let edges_matter = remix || matches!(tool, Tool::Selection | Tool::Ripple | Tool::Rolling | Tool::RateStretch);
    if edges_matter {
        // (거리, 안쪽인지, 뒤 클립의 시작인지)로 가장 나은 편집점을 고른다.
        let mut best: Option<((f32, bool, bool), ClipId, Edge)> = None;
        for clip in track.clips() {
            let (left, right) = (layout.x_of(clip.start.0 as f64), layout.x_of(clip.end().0 as f64));
            let reach = EDGE_PX.min((right - left) / 3.0);
            for (edge, x) in [(Edge::In, left), (Edge::Out, right)] {
                let d = (p.x - x).abs();
                if d > reach || (remix && edge == Edge::In) {
                    continue;
                }
                let inside = (left..=right).contains(&p.x);
                let key = (d, !inside, edge == Edge::Out);
                if best.as_ref().is_none_or(|(k, _, _)| key < *k) {
                    best = Some((key, clip.id, edge));
                }
            }
        }
        if let Some((_, clip, edge)) = best {
            return Hit::Edge { clip, edge };
        }
    }
    let at = layout.frame_f(p.x);
    match track
        .clips()
        .iter()
        .find(|c| (c.start.0 as f64) <= at && at < c.end().0 as f64)
    {
        Some(clip) => Hit::Body { clip: clip.id },
        None => Hit::Empty { track: track.id },
    }
}

/// 스냅할 자리: 모든 트랙의 클립 시작·끝(옮기는 클립 빼고), 마커와, 원하면 재생 헤드.
fn snap_targets(sequence: &Sequence, playhead: Option<SeqFrame>, except: &[ClipId]) -> Vec<i64> {
    let mut targets: Vec<i64> = sequence
        .clips()
        .filter(|c| !except.contains(&c.id))
        .flat_map(|c| [c.start.0, c.end().0])
        .chain(sequence.markers().iter().map(|m| m.at.0))
        .collect();
    targets.extend(playhead.map(|p| p.0));
    targets
}

/// `frame`에서 `SNAP_PX` 안에 있는 가장 가까운 스냅 자리와 그 x.
fn snap(
    view: &TimelineView,
    layout: &Layout,
    sequence: &Sequence,
    frame: i64,
    except: &[ClipId],
    with_playhead: bool,
) -> Option<(i64, f32)> {
    let x = layout.x_of(frame as f64);
    let playhead = with_playhead.then_some(view.last_playhead);
    snap_targets(sequence, playhead, except)
        .into_iter()
        .map(|t| (t, layout.x_of(t as f64)))
        .filter(|(_, tx)| (tx - x).abs() < SNAP_PX)
        .min_by(|a, b| (a.1 - x).abs().total_cmp(&(b.1 - x).abs()))
}

/// 눈금자를 누르거나 끈 자리의 재생 헤드 위치: 스냅이 켜져 있고 설정 ▸ 타임라인 ▸ "스냅 사용 시 타임라인에서 재생
/// 헤드 스냅"이 켜져 있거나 ⇧를 누르고 있으면 클립 끝에 붙는다(FilmCraft와 같다).
fn snapped_playhead(
    view: &TimelineView,
    layout: &Layout,
    sequence: &Sequence,
    x: f32,
    modifiers: Modifiers,
) -> SeqFrame {
    if view.behaviour.snap_playhead || modifiers.shift {
        snapped_frame(view, layout, sequence, x)
    } else {
        layout.frame_at(x)
    }
}

/// `x`의 프레임(스냅이 켜져 있으면 클립 끝에 붙는다).
fn snapped_frame(view: &TimelineView, layout: &Layout, sequence: &Sequence, x: f32) -> SeqFrame {
    let at = layout.frame_at(x);
    if view.snapping
        && let Some((frame, _)) = snap(view, layout, sequence, layout.edge_at(x).0, &[], false)
    {
        return SeqFrame(frame);
    }
    at
}

fn snap_x_of(view: &TimelineView, layout: &Layout, sequence: &Sequence, at: SeqFrame) -> Option<f32> {
    snap_targets(sequence, None, &[])
        .contains(&at.0)
        .then(|| layout.x_of(at.0 as f64))
        .filter(|_| view.snapping)
}

/// 자르기 도구가 자를 자리: 포인터 아래 프레임의 시작(스냅 포함).
fn razor_frame(view: &TimelineView, layout: &Layout, sequence: &Sequence, x: f32) -> SeqFrame {
    let at = layout.frame_at(x);
    if view.snapping
        && let Some((frame, _)) = snap(view, layout, sequence, at.0, &[], true)
    {
        return SeqFrame(frame);
    }
    at
}

/// 끌기 없이 포인터가 올라가 있을 때: 커서와 편집점 괄호, 자르기 자리.
#[allow(clippy::too_many_arguments)]
fn hover(
    view: &TimelineView,
    layout: &Layout,
    sequence: &Sequence,
    tool: Tool,
    modifiers: Modifiers,
    p: Pos2,
    ui: &Ui,
    out: &mut Outcome,
) {
    let target = hit(layout, sequence, p, tool);
    let cursor = match (tool, target) {
        (_, Hit::Ruler) => None,
        (Tool::Hand, _) => Some(CursorIcon::Grab),
        (Tool::Zoom, _) => Some(if modifiers.alt {
            CursorIcon::ZoomOut
        } else {
            CursorIcon::ZoomIn
        }),
        (Tool::Razor, Hit::Body { .. } | Hit::Edge { .. }) => {
            let at = razor_frame(view, layout, sequence, p.x);
            if let Some(row) = layout.row_at(p) {
                out.razor = Some((layout.x_of(at.0 as f64), layout.visible(row)));
            }
            Some(CursorIcon::Crosshair)
        }
        (Tool::Slip | Tool::Slide, Hit::Body { .. } | Hit::Edge { .. }) => Some(CursorIcon::ResizeHorizontal),
        (_, Hit::Transition { edge: Some(_), .. }) => Some(CursorIcon::ResizeColumn),
        (Tool::RateStretch | Tool::Remix, Hit::Edge { clip, edge }) => {
            out.bracket = bracket(layout, sequence, clip, edge, TrimMode::Regular)
                .map(|(x, r, c, right)| (x, r, c.gamma_multiply(0.5), right));
            Some(CursorIcon::ResizeColumn)
        }
        (_, Hit::Edge { clip, edge }) => {
            let mode = edge_mode(view, layout, sequence, tool, modifiers, clip, edge, p.x);
            out.bracket = bracket(layout, sequence, clip, edge, mode)
                .map(|(x, r, c, right)| (x, r, c.gamma_multiply(0.5), right));
            Some(CursorIcon::ResizeColumn)
        }
        _ => None,
    };
    if let Some(cursor) = cursor {
        ui.ctx().set_cursor_icon(cursor);
    }
}

/// 편집점 괄호의 자리와 색.
fn bracket(
    layout: &Layout,
    sequence: &Sequence,
    clip: ClipId,
    edge: Edge,
    mode: TrimMode,
) -> Option<(f32, Rect, Color32, bool)> {
    let (track, c) = sequence.clip(clip)?;
    let row = layout.row(track.id)?;
    let x = layout.x_of(if edge == Edge::In { c.start.0 } else { c.end().0 } as f64);
    let color = if mode == TrimMode::Ripple {
        theme::TRIM_RIPPLE
    } else {
        theme::TRIM_ROLL
    };
    Some((x, layout.visible(row), color, edge == Edge::In))
}

/// 끄는 중 포인터가 내용 칸 끝 가까이 있으면 그쪽으로 스크롤한다(오른쪽 20점, 왼쪽 10점 안).
fn auto_scroll(view: &mut TimelineView, layout: &Layout, p: Pos2) {
    if matches!(view.drag, Some(Drag::Hand { .. }) | None) {
        return;
    }
    let step = if p.x > layout.content.right() - 20.0 {
        6.0
    } else if p.x < layout.content.left() + 10.0 {
        -6.0
    } else {
        return;
    };
    view.scroll += step / view.pps;
    view.fitted = false;
    view.clamp_scroll(layout.content.width());
}
