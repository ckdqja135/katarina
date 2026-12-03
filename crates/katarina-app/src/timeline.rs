//! 타임라인 위젯: 시간 눈금, 클립 블록, 재생 헤드, 선택 표시.
//!
//! 그리기와 입력 해석만 한다. 무엇이 바뀌어야 하는지는 [`TimelineEvent`]로
//! 돌려주고, 편집 규칙은 코어가 적용한다.

use eframe::egui::{self, Align2, FontId, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, Ui, pos2, vec2};
use katarina_core::{ClipId, SeqFrame, Sequence};

use crate::text::timecode;
use crate::theme;

const PADDING: f32 = 12.0;
const RULER_HEIGHT: f32 = 24.0;
const TRACK_HEIGHT: f32 = 56.0;
const TRACK_GAP: f32 = 4.0;
/// 타임라인 영역 전체 높이.
pub const HEIGHT: f32 = RULER_HEIGHT + TRACK_GAP + TRACK_HEIGHT + 6.0;
/// 확대 한도(프레임당 픽셀).
const MAX_ZOOM: f32 = 24.0;
/// 눈금 사이 최소 간격(픽셀)과 눈금 간격 후보(초).
const MIN_TICK_SPACING: f32 = 76.0;
const TICK_STEPS: [f64; 15] = [
    0.1, 0.2, 0.5, 1.0, 2.0, 5.0, 10.0, 15.0, 30.0, 60.0, 120.0, 300.0, 600.0, 1800.0, 3600.0,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimelineEvent {
    /// 재생 헤드를 이 위치로 옮긴다.
    Seek(SeqFrame),
    /// 클립을 선택한다. 빈 곳을 누르면 `None`.
    Select(Option<ClipId>),
}

/// 타임라인의 보기 상태.
#[derive(Default)]
pub struct TimelineView {
    /// 프레임당 픽셀. `None`이면 시퀀스 전체가 보이게 맞춘다.
    zoom: Option<f32>,
    /// 마지막으로 그린 배치.
    layout: Option<Layout>,
}

#[derive(Clone, Copy)]
struct Layout {
    origin_x: f32,
    px_per_frame: f32,
    ruler: Rect,
    track: Rect,
}

impl Layout {
    fn x(&self, frame: f64) -> f32 {
        self.origin_x + (frame * f64::from(self.px_per_frame)) as f32
    }

    fn frame_at(&self, x: f32, duration: i64) -> SeqFrame {
        SeqFrame((((x - self.origin_x) / self.px_per_frame).floor() as i64).clamp(0, duration))
    }
}

impl TimelineView {
    pub fn zoom_in(&mut self) {
        let current = self.zoom.or(self.layout.map(|l| l.px_per_frame)).unwrap_or(1.0);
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

    /// 트랙 위에서 `frame`의 한가운데에 해당하는 화면 좌표(마지막으로 그린 배치 기준).
    pub fn track_point(&self, frame: i64) -> Option<Pos2> {
        self.layout.map(|l| pos2(l.x(frame as f64 + 0.5), l.track.center().y))
    }

    /// 눈금 위에서 `frame`의 한가운데에 해당하는 화면 좌표.
    pub fn ruler_point(&self, frame: i64) -> Option<Pos2> {
        self.layout.map(|l| pos2(l.x(frame as f64 + 0.5), l.ruler.center().y))
    }

    /// 타임라인을 그리고 입력을 해석한다.
    pub fn show(
        &mut self,
        ui: &mut Ui,
        sequence: Option<&Sequence>,
        playhead: SeqFrame,
        selection: Option<ClipId>,
        follow_playhead: bool,
    ) -> Vec<TimelineEvent> {
        let mut events = Vec::new();
        let duration = sequence.map_or(0, Sequence::duration);
        let viewport_width = ui.available_width();
        let fit = if duration > 0 {
            ((viewport_width - 2.0 * PADDING) / duration as f32).max(0.001)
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
        let content_width = (duration as f32 * px_per_frame + 2.0 * PADDING).max(viewport_width);

        egui::ScrollArea::horizontal()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let (response, painter) = ui.allocate_painter(vec2(content_width, HEIGHT), Sense::click_and_drag());
                let rect = response.rect;
                let ruler = Rect::from_min_size(rect.min, vec2(rect.width(), RULER_HEIGHT));
                let track = Rect::from_min_size(
                    pos2(rect.left(), ruler.bottom() + TRACK_GAP),
                    vec2(rect.width(), TRACK_HEIGHT),
                );
                let layout = Layout {
                    origin_x: rect.left() + PADDING,
                    px_per_frame,
                    ruler,
                    track,
                };
                self.layout = Some(layout);
                painter.rect_filled(track, 4.0, theme::TRACK);

                let Some(sequence) = sequence else { return };
                let rate = sequence.output().frame_rate;

                // 입력: 누르거나 끌면 재생 헤드가 따라온다. 트랙을 클릭하면 그 자리의 클립을 선택한다.
                if let Some(pointer) = response
                    .interact_pointer_pos()
                    .filter(|_| response.clicked() || response.dragged())
                {
                    let at = layout.frame_at(pointer.x, duration);
                    events.push(TimelineEvent::Seek(at));
                    if response.clicked() && track.contains(pointer) {
                        events.push(TimelineEvent::Select(sequence.clip_at(at).map(|(_, clip)| clip.id)));
                    }
                }
                if response.hovered() {
                    let zoom = ui.input(|i| i.zoom_delta());
                    if zoom != 1.0 {
                        self.zoom = Some((px_per_frame * zoom).min(MAX_ZOOM));
                    }
                }

                // 시간 눈금: 보이는 범위만 그린다.
                let visible = ui.clip_rect();
                let fps = rate.as_f64();
                let px_per_second = f64::from(px_per_frame) * fps;
                let step = TICK_STEPS
                    .into_iter()
                    .find(|s| s * px_per_second >= f64::from(MIN_TICK_SPACING))
                    .unwrap_or(3600.0);
                let first = (f64::from(visible.left() - layout.origin_x) / px_per_second / step)
                    .floor()
                    .max(0.0) as i64;
                let end_seconds = duration as f64 / fps;
                for n in first.. {
                    let seconds = n as f64 * step;
                    let x = layout.x(seconds * fps);
                    if seconds > end_seconds || x > visible.right() {
                        break;
                    }
                    painter.line_segment(
                        [pos2(x, ruler.bottom() - 7.0), pos2(x, ruler.bottom())],
                        Stroke::new(1.0, theme::RULER_TICK),
                    );
                    let label = if step < 1.0 {
                        format!("{:02}:{:04.1}", (seconds / 60.0) as i64, seconds % 60.0)
                    } else {
                        format!("{:02}:{:02}", (seconds / 60.0) as i64, (seconds % 60.0) as i64)
                    };
                    // 시퀀스 끝에 붙은 눈금은 라벨이 잘리므로 선만 그린다.
                    if x + 44.0 <= layout.x(duration as f64) + PADDING {
                        painter.text(
                            pos2(x + 4.0, ruler.top() + 3.0),
                            Align2::LEFT_TOP,
                            label,
                            FontId::proportional(11.0),
                            theme::TEXT_DIM,
                        );
                    }
                }

                // 클립 블록.
                for (start, clip) in sequence.spans() {
                    let left = layout.x(start.0 as f64);
                    let right = layout.x((start.0 + clip.frames()) as f64);
                    if right < visible.left() || left > visible.right() {
                        continue;
                    }
                    let block = Rect::from_min_max(
                        pos2(left + 0.5, track.top() + 2.0),
                        pos2((right - 0.5).max(left + 1.5), track.bottom() - 2.0),
                    );
                    let selected = selection == Some(clip.id);
                    let (fill, border, width) = if selected {
                        (theme::CLIP_SELECTED, theme::CLIP_SELECTED_BORDER, 2.0)
                    } else {
                        (theme::CLIP, theme::CLIP_BORDER, 1.0)
                    };
                    painter.rect(block, 4.0, fill, Stroke::new(width, border), StrokeKind::Inside);
                    if block.width() > 64.0 {
                        let label = format!(
                            "{} – {}",
                            timecode(clip.source_in.0, rate),
                            timecode(clip.source_out.0, rate)
                        );
                        painter.with_clip_rect(block.shrink(5.0).intersect(visible)).text(
                            pos2(block.left() + 8.0, block.center().y),
                            Align2::LEFT_CENTER,
                            label,
                            FontId::proportional(12.0),
                            theme::TEXT,
                        );
                    }
                }

                // 재생 헤드.
                let x = layout.x(playhead.0 as f64);
                painter.line_segment(
                    [pos2(x, ruler.top() + 6.0), pos2(x, track.bottom())],
                    Stroke::new(2.0, theme::ROSE),
                );
                painter.add(Shape::convex_polygon(
                    vec![
                        pos2(x - 6.0, ruler.top()),
                        pos2(x + 6.0, ruler.top()),
                        pos2(x + 6.0, ruler.top() + 7.0),
                        pos2(x, ruler.top() + 13.0),
                        pos2(x - 6.0, ruler.top() + 7.0),
                    ],
                    theme::ROSE,
                    Stroke::NONE,
                ));
                if follow_playhead && content_width > viewport_width {
                    ui.scroll_to_rect(
                        Rect::from_min_max(pos2(x - 60.0, rect.top()), pos2(x + 60.0, rect.bottom())),
                        None,
                    );
                }
            });
        events
    }
}
