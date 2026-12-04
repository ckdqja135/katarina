//! 타임라인 패널: 타임코드, 눈금자, 트랙 헤더, 클립, 재생 헤드.
//!
//! 모양과 치수는 FilmCraft의 타임라인(`crates/ui-egui/src/panels/timeline.rs`)을 따른다.
//! 비디오 트랙은 V1이 맨 아래, 오디오 트랙은 A1이 맨 위에 오도록 가운데에서 위아래로 쌓는다.
//! 그리기와 입력 해석만 하고, 무엇이 바뀌어야 하는지는 [`TimelineEvent`]로 돌려준다.

use std::collections::HashMap;

use eframe::egui::{self, Align2, Color32, CursorIcon, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, Ui, pos2, vec2};
use katarina_core::{AssetId, ClipId, SeqFrame, Sequence, Track, TrackId, TrackKind};

use crate::text::smpte;
use crate::theme;

/// 타임코드 줄, 눈금자, 트랙 헤더의 치수.
const TOP_HEIGHT: f32 = 34.0;
const RULER_HEIGHT: f32 = 26.0;
const HEADER_WIDTH: f32 = 132.0;
const VIDEO_HEIGHT: f32 = 40.0;
const AUDIO_HEIGHT: f32 = 36.0;
/// 비디오와 오디오 사이 구분선.
const DIVIDER: f32 = 3.0;
/// 시퀀스 끝 뒤에 남기는 여백(점).
const TAIL: f32 = 40.0;
/// 확대 한도(프레임당 점).
const MAX_ZOOM: f32 = 24.0;
/// 눈금 라벨 사이 최소 간격(점)과 눈금 간격 후보(초).
const MIN_LABEL_SPACING: f32 = 110.0;
const TICK_STEPS: [f64; 13] = [
    1.0, 2.0, 5.0, 10.0, 15.0, 30.0, 60.0, 120.0, 300.0, 600.0, 1800.0, 3600.0, 7200.0,
];

/// 타임라인에서 쓰는 도구.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tool {
    #[default]
    Selection,
    Razor,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimelineEvent {
    /// 재생 헤드를 이 위치로 옮긴다.
    Seek(SeqFrame),
    /// 클립을 선택한다. 빈 곳을 누르면 `None`.
    Select(Option<ClipId>),
    /// 자르기 도구로 이 클립의 이 위치를 잘랐다.
    Razor { clip: ClipId, at: SeqFrame },
}

/// 타임라인에 그릴 내용.
pub struct TimelineInput<'a> {
    pub sequence: Option<&'a Sequence>,
    /// 원본별 파일 이름(클립 이름 띠).
    pub names: &'a HashMap<AssetId, String>,
    pub playhead: SeqFrame,
    pub selection: &'a [ClipId],
    /// 재생 중이면 재생 헤드가 보이도록 따라간다.
    pub follow_playhead: bool,
    pub tool: Tool,
}

/// 타임라인의 보기 상태.
#[derive(Default)]
pub struct TimelineView {
    /// 프레임당 점. `None`이면 시퀀스 전체가 보이게 맞춘다.
    zoom: Option<f32>,
    /// 마지막으로 그린 배치.
    layout: Option<Layout>,
}

#[derive(Clone)]
struct Layout {
    origin_x: f32,
    px_per_frame: f32,
    ruler: Rect,
    /// 트랙마다 그린 줄(가로는 내용 전체 폭).
    lanes: Vec<(TrackId, TrackKind, Rect)>,
}

impl Layout {
    fn x(&self, frame: f64) -> f32 {
        self.origin_x + (frame * f64::from(self.px_per_frame)) as f32
    }

    fn frame_at(&self, x: f32, duration: i64) -> SeqFrame {
        SeqFrame((((x - self.origin_x) / self.px_per_frame).floor() as i64).clamp(0, duration))
    }

    fn lane_at(&self, p: Pos2) -> Option<TrackId> {
        self.lanes
            .iter()
            .find(|(_, _, r)| r.y_range().contains(p.y))
            .map(|(id, _, _)| *id)
    }
}

/// 트랙 순서: 위에서부터 V3, V2, V1, A1, A2, A3.
fn rows(sequence: &Sequence) -> Vec<&Track> {
    sequence
        .video_tracks()
        .iter()
        .rev()
        .chain(sequence.audio_tracks())
        .collect()
}

fn lane_height(kind: TrackKind) -> f32 {
    match kind {
        TrackKind::Video => VIDEO_HEIGHT,
        TrackKind::Audio => AUDIO_HEIGHT,
    }
}

impl TimelineView {
    pub fn zoom_in(&mut self) {
        let current = self
            .zoom
            .or(self.layout.as_ref().map(|l| l.px_per_frame))
            .unwrap_or(1.0);
        self.zoom = Some((current * 1.5).min(MAX_ZOOM));
    }

    pub fn zoom_out(&mut self) {
        // 전체 보기보다 작아지면 그릴 때 전체 보기로 되돌린다.
        self.zoom = self.zoom.map(|z| z / 1.5);
    }

    pub fn fit(&mut self) {
        self.zoom = None;
    }

    pub fn is_fit(&self) -> bool {
        self.zoom.is_none()
    }

    /// 트랙(이름) 위에서 `frame`의 한가운데에 해당하는 화면 좌표(마지막으로 그린 배치 기준).
    pub fn lane_point(&self, sequence: &Sequence, track: &str, frame: i64) -> Option<Pos2> {
        let id = sequence.tracks().find(|t| t.name == track)?.id;
        let layout = self.layout.as_ref()?;
        let rect = layout.lanes.iter().find(|(t, _, _)| *t == id)?.2;
        Some(pos2(layout.x(frame as f64 + 0.5), rect.center().y))
    }

    /// V1 위에서 `frame`의 한가운데.
    pub fn track_point(&self, frame: i64) -> Option<Pos2> {
        let layout = self.layout.as_ref()?;
        // V1은 비디오 줄 가운데 맨 아래(마지막)에 있다.
        let video = layout.lanes.iter().rev().find(|(_, k, _)| *k == TrackKind::Video)?.2;
        Some(pos2(layout.x(frame as f64 + 0.5), video.center().y))
    }

    /// 눈금자 위에서 `frame`의 한가운데에 해당하는 화면 좌표.
    pub fn ruler_point(&self, frame: i64) -> Option<Pos2> {
        self.layout
            .as_ref()
            .map(|l| pos2(l.x(frame as f64 + 0.5), l.ruler.center().y))
    }

    /// 타임라인 패널을 그리고 입력을 해석한다.
    pub fn show(&mut self, ui: &mut Ui, input: TimelineInput<'_>) -> Vec<TimelineEvent> {
        let TimelineInput {
            sequence,
            names,
            playhead,
            selection,
            follow_playhead,
            tool,
        } = input;
        let mut events = Vec::new();
        let full = ui.max_rect();
        let painter = ui.painter().clone();
        painter.rect_filled(full, 0.0, theme::PANEL_BG);
        let Some(sequence) = sequence else {
            self.layout = None;
            painter.text(
                full.center(),
                Align2::CENTER_CENTER,
                "미디어를 가져오면 시퀀스가 만들어집니다",
                theme::ui(12.0),
                theme::TEXT_FAINT,
            );
            return events;
        };
        let duration = sequence.duration();
        let rate = sequence.frame_rate();

        // 위: 큰 파란 타임코드.
        painter.text(
            pos2(full.left() + 12.0, full.top() + TOP_HEIGHT / 2.0),
            Align2::LEFT_CENTER,
            smpte(playhead.0, rate),
            theme::timecode(),
            theme::TIMECODE,
        );

        // 트랙 줄의 세로 위치(위에서부터).
        let tracks = rows(sequence);
        let mut y = full.top() + TOP_HEIGHT + RULER_HEIGHT;
        let mut rows_y: Vec<(&Track, f32, f32)> = Vec::new();
        for (i, track) in tracks.iter().enumerate() {
            if i > 0 && track.kind == TrackKind::Audio && tracks[i - 1].kind == TrackKind::Video {
                y += DIVIDER;
            }
            let h = lane_height(track.kind);
            rows_y.push((track, y, y + h));
            y += h + 1.0;
        }

        // 트랙 헤더: 라벨(대상이면 파란색)과 이름.
        for &(track, top, bottom) in &rows_y {
            let header = Rect::from_min_max(pos2(full.left(), top), pos2(full.left() + HEADER_WIDTH, bottom));
            painter.rect_filled(header, 0.0, theme::PANEL_BG);
            painter.line_segment(
                [pos2(full.left(), bottom + 0.5), pos2(full.right(), bottom + 0.5)],
                Stroke::new(1.0, theme::APP_BG),
            );
            let label = Rect::from_min_size(pos2(header.left() + 8.0, header.center().y - 9.0), vec2(26.0, 18.0));
            let fill = if track.targeted {
                theme::TRACK_TARGET
            } else {
                Color32::from_rgb(0x2a, 0x2a, 0x2a)
            };
            painter.rect_filled(label, 2.0, fill);
            painter.text(
                label.center(),
                Align2::CENTER_CENTER,
                &track.name,
                theme::semibold(11.0),
                Color32::WHITE,
            );
            let state = [
                (track.locked, "잠김"),
                (
                    !track.enabled,
                    if track.kind == TrackKind::Video {
                        "숨김"
                    } else {
                        "꺼짐"
                    },
                ),
                (track.muted, "M"),
                (track.solo, "S"),
            ]
            .iter()
            .filter(|(on, _)| *on)
            .map(|(_, s)| *s)
            .collect::<Vec<_>>()
            .join(" ");
            if !state.is_empty() {
                painter.text(
                    pos2(label.right() + 8.0, header.center().y),
                    Align2::LEFT_CENTER,
                    state,
                    theme::ui(10.5),
                    theme::TEXT_DIM,
                );
            }
        }
        if let Some(&(_, _, bottom)) = rows_y.last() {
            painter.line_segment(
                [
                    pos2(full.left() + HEADER_WIDTH, full.top() + TOP_HEIGHT),
                    pos2(full.left() + HEADER_WIDTH, bottom),
                ],
                Stroke::new(1.0, theme::APP_BG),
            );
        }

        // 눈금자와 트랙(가로로 스크롤한다).
        let area = Rect::from_min_max(
            pos2(full.left() + HEADER_WIDTH + 1.0, full.top() + TOP_HEIGHT),
            full.max,
        );
        let viewport_width = area.width();
        let fit = if duration > 0 {
            ((viewport_width - TAIL - 8.0) / duration as f32).max(0.001)
        } else {
            1.0
        };
        let px_per_frame = match self.zoom {
            Some(zoom) if zoom > fit => zoom.min(MAX_ZOOM.max(fit)),
            _ => {
                self.zoom = None;
                fit
            }
        };
        let content_width = (duration as f32 * px_per_frame + TAIL + 8.0).max(viewport_width);
        let mut lanes_ui = ui.new_child(egui::UiBuilder::new().max_rect(area).id_salt("timeline-lanes"));
        lanes_ui.set_clip_rect(area.intersect(ui.clip_rect()));
        egui::ScrollArea::horizontal()
            .auto_shrink([false, false])
            .show(&mut lanes_ui, |ui| {
                let (response, painter) =
                    ui.allocate_painter(vec2(content_width, area.height() - 14.0), Sense::click_and_drag());
                let rect = response.rect;
                let ruler = Rect::from_min_size(rect.min, vec2(rect.width(), RULER_HEIGHT));
                let layout = Layout {
                    origin_x: rect.left() + 4.0,
                    px_per_frame,
                    ruler,
                    lanes: rows_y
                        .iter()
                        .map(|(t, top, bottom)| {
                            (
                                t.id,
                                t.kind,
                                Rect::from_min_max(pos2(rect.left(), *top), pos2(rect.right(), *bottom)),
                            )
                        })
                        .collect(),
                };

                // 입력: 누르거나 끌면 재생 헤드가 따라오고, 클립을 누르면 선택한다.
                // 자르기 도구로 클립을 누르면 그 자리를 자른다.
                let clip_under = |p: Pos2| {
                    let track = layout.lane_at(p)?;
                    let at = layout.frame_at(p.x, duration);
                    sequence.track(track)?.clip_at(at).map(|c| (c.id, at))
                };
                if tool == Tool::Razor && response.hovered() && response.hover_pos().and_then(clip_under).is_some() {
                    ui.ctx().set_cursor_icon(CursorIcon::Crosshair);
                }
                if let Some(pointer) = response
                    .interact_pointer_pos()
                    .filter(|_| response.clicked() || response.dragged())
                {
                    let at = layout.frame_at(pointer.x, duration);
                    let on_lanes = layout.lane_at(pointer).is_some();
                    match (tool, clip_under(pointer)) {
                        (Tool::Razor, Some((clip, at))) => {
                            if response.clicked() {
                                events.push(TimelineEvent::Razor { clip, at });
                            }
                        }
                        (_, under) => {
                            events.push(TimelineEvent::Seek(at));
                            if response.clicked() && on_lanes {
                                events.push(TimelineEvent::Select(under.map(|(clip, _)| clip)));
                            }
                        }
                    }
                }
                if response.hovered() {
                    let zoom = ui.input(|i| i.zoom_delta());
                    if zoom != 1.0 {
                        self.zoom = Some((px_per_frame * zoom).min(MAX_ZOOM));
                    }
                }

                // 눈금자: 보이는 범위만 그린다.
                let visible = ui.clip_rect();
                let fps = rate.as_f64();
                let px_per_second = f64::from(px_per_frame) * fps;
                let step = TICK_STEPS
                    .into_iter()
                    .find(|s| s * px_per_second >= f64::from(MIN_LABEL_SPACING))
                    .unwrap_or(7200.0);
                let first = (f64::from(visible.left() - layout.origin_x) / px_per_second / step)
                    .floor()
                    .max(0.0) as i64;
                let end_seconds = duration as f64 / fps;
                for n in first.. {
                    let seconds = n as f64 * step;
                    let x = layout.x(seconds * fps);
                    if seconds > end_seconds + step || x > visible.right() {
                        break;
                    }
                    painter.line_segment(
                        [pos2(x, ruler.bottom() - 10.0), pos2(x, ruler.bottom())],
                        Stroke::new(1.0, theme::RULER_TICK),
                    );
                    // 사이 눈금 넷.
                    for k in 1..5 {
                        let minor = layout.x((seconds + step * f64::from(k) / 5.0) * fps);
                        painter.line_segment(
                            [pos2(minor, ruler.bottom() - 4.0), pos2(minor, ruler.bottom())],
                            Stroke::new(1.0, theme::RULER_TICK.gamma_multiply(0.6)),
                        );
                    }
                    let frame = (seconds * fps).round() as i64;
                    painter.text(
                        pos2(x + 3.0, ruler.top() + 4.0),
                        Align2::LEFT_TOP,
                        smpte(frame, rate),
                        theme::ui(10.5),
                        theme::RULER_TEXT,
                    );
                }
                painter.line_segment(
                    [ruler.left_bottom(), ruler.right_bottom()],
                    Stroke::new(1.0, theme::APP_BG),
                );

                // 클립.
                for (track_id, kind, lane) in &layout.lanes {
                    let Some(track) = sequence.track(*track_id) else {
                        continue;
                    };
                    let color = match kind {
                        TrackKind::Video => theme::LABEL_VIDEO,
                        TrackKind::Audio => theme::LABEL_AUDIO,
                    };
                    for clip in track.clips() {
                        let left = layout.x(clip.start.0 as f64);
                        let right = layout.x(clip.end().0 as f64);
                        if right < visible.left() || left > visible.right() {
                            continue;
                        }
                        let block = Rect::from_min_max(
                            pos2(left, lane.top() + 1.0),
                            pos2((right - 1.0).max(left + 1.0), lane.bottom() - 1.0),
                        );
                        let selected = selection.contains(&clip.id);
                        let mut fill = if selected { lighten(color, 0.06) } else { color };
                        if !track.enabled || track.muted {
                            fill = fill.gamma_multiply(0.45);
                        }
                        painter.rect_filled(block, 2.0, fill);
                        // 이름 띠(16).
                        let band = Rect::from_min_size(block.min, vec2(block.width(), 16.0_f32.min(block.height())));
                        painter.rect_filled(band, 2.0, darken(fill, 0.18));
                        if block.width() > 24.0 {
                            let name = names.get(&clip.asset).map_or("", String::as_str);
                            painter
                                .with_clip_rect(band.shrink2(vec2(4.0, 0.0)).intersect(visible))
                                .text(
                                    pos2(band.left() + 5.0, band.center().y),
                                    Align2::LEFT_CENTER,
                                    name,
                                    theme::ui(11.0),
                                    Color32::WHITE,
                                );
                        }
                        if selected {
                            painter.rect_stroke(
                                block,
                                2.0,
                                Stroke::new(1.0, theme::CLIP_SELECTED_BORDER),
                                StrokeKind::Inside,
                            );
                        }
                    }
                }

                // 재생 헤드.
                let bottom = layout.lanes.last().map_or(ruler.bottom(), |(_, _, r)| r.bottom());
                let x = layout.x(playhead.0 as f64);
                painter.line_segment(
                    [pos2(x, ruler.top() + 8.0), pos2(x, bottom)],
                    Stroke::new(1.0, theme::PLAYHEAD),
                );
                painter.add(Shape::convex_polygon(
                    vec![
                        pos2(x - 6.0, ruler.top()),
                        pos2(x + 6.0, ruler.top()),
                        pos2(x + 6.0, ruler.top() + 7.0),
                        pos2(x, ruler.top() + 13.0),
                        pos2(x - 6.0, ruler.top() + 7.0),
                    ],
                    theme::PLAYHEAD,
                    Stroke::NONE,
                ));
                if follow_playhead && content_width > viewport_width {
                    ui.scroll_to_rect(
                        Rect::from_min_max(pos2(x - 60.0, rect.top()), pos2(x + 60.0, rect.bottom())),
                        None,
                    );
                }
                self.layout = Some(layout);
            });
        events
    }
}

fn lighten(color: Color32, amount: f32) -> Color32 {
    color.lerp_to_gamma(Color32::WHITE, amount)
}

fn darken(color: Color32, amount: f32) -> Color32 {
    color.lerp_to_gamma(Color32::BLACK, amount)
}
