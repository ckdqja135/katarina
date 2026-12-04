//! 타임라인 그리기: 트랙 줄, 클립, 위쪽 칸(타임코드·도구 단추·눈금자), 재생 헤드, 끌기 표시.
//!
//! 색과 치수는 FilmCraft(`crates/ui-egui/src/panels/timeline.rs`, `timeline/clips.rs`,
//! `timeline/ruler.rs`)와 같다.

use eframe::egui::{Align2, Color32, CursorIcon, Painter, Rect, Sense, Shape, Stroke, StrokeKind, Ui, pos2, vec2};
use katarina_core::{FrameRate, MediaKind, Project, SeqFrame, Sequence, TrackKind};

use super::interact::Outcome;
use super::layout::Layout;
use super::{DIVIDER, TimelineView};
use crate::icons::{self, Icon};
use crate::text::smpte;
use crate::theme;

/// 트랙 줄의 바탕과 구분선.
pub(super) fn lanes(painter: &Painter, layout: &Layout, sequence: &Sequence) {
    painter.rect_filled(layout.content, 0.0, theme::PANEL_BG);
    let top_video = sequence.video_tracks().len();
    for row in &layout.rows {
        let lane = layout.visible(row).intersect(layout.content);
        if !lane.is_positive() {
            continue;
        }
        let p = painter.with_clip_rect(lane);
        p.line_segment(
            [
                pos2(lane.left(), row.rect.bottom() - 0.5),
                pos2(lane.right(), row.rect.bottom() - 0.5),
            ],
            Stroke::new(1.0, theme::SEPARATOR),
        );
        if row.kind == TrackKind::Video && row.index + 1 == top_video {
            p.line_segment(
                [
                    pos2(lane.left(), row.rect.top() + 0.5),
                    pos2(lane.right(), row.rect.top() + 0.5),
                ],
                Stroke::new(1.0, theme::SEPARATOR),
            );
        }
    }
}

/// 클립의 라벨 색: 영상과 소리가 다 있는 원본은 Iris, 영상만 Violet, 소리만 Caribbean, 사진 Lavender.
fn label_color(project: &Project, asset: katarina_core::AssetId) -> Color32 {
    match project.asset(asset).map(|a| &a.info) {
        Some(info) if info.kind == MediaKind::Still => theme::LABEL_STILL,
        Some(info) if info.video.is_some() && info.audio.is_some() => theme::LABEL_MOVIE,
        Some(info) if info.video.is_some() => theme::LABEL_VIDEO,
        _ => theme::LABEL_AUDIO,
    }
}

pub(super) fn clips(painter: &Painter, layout: &Layout, sequence: &Sequence, project: &Project, _outcome: &Outcome) {
    let selection = project.selection();
    let rate = sequence.frame_rate();
    for row in &layout.rows {
        let lane = layout.visible(row).intersect(layout.content);
        if !lane.is_positive() {
            continue;
        }
        let Some(track) = sequence.track(row.track) else {
            continue;
        };
        let p = painter.with_clip_rect(lane);
        for clip in track.clips() {
            let (left, right) = (layout.x_of(clip.start.0 as f64), layout.x_of(clip.end().0 as f64));
            if right < lane.left() || left > lane.right() {
                continue;
            }
            let body = Rect::from_min_max(pos2(left, row.rect.top() + 1.0), pos2(right, row.rect.bottom() - 1.0));
            let selected = selection.contains(&clip.id);
            let base = label_color(project, clip.asset);
            let fill = if selected { lighten(base, 0.06) } else { base };
            p.rect_filled(body, 0.0, fill);
            // 위쪽 밝은 선과 왼쪽 검은 선.
            p.line_segment(
                [
                    pos2(body.left(), body.top() + 0.5),
                    pos2(body.right(), body.top() + 0.5),
                ],
                Stroke::new(1.0, lighten(fill, 0.15)),
            );
            p.line_segment(
                [
                    pos2(body.left() + 0.5, body.top()),
                    pos2(body.left() + 0.5, body.bottom()),
                ],
                Stroke::new(1.0, Color32::BLACK),
            );
            if body.width() > 24.0 {
                let name = project.asset(clip.asset).map(|a| a.name()).unwrap_or_default();
                p.with_clip_rect(body.shrink2(vec2(2.0, 0.0)).intersect(lane)).text(
                    pos2(body.left() + 6.0, body.top() + 8.5),
                    Align2::LEFT_CENTER,
                    name,
                    theme::ui(11.5),
                    theme::CLIP_NAME,
                );
            }
            // 원본의 처음·끝에 닿은 쪽에 작은 삼각형(더 늘릴 수 없다는 표시).
            if let Some(asset) = project.asset(clip.asset)
                && asset.info.kind != MediaKind::Still
            {
                let mark = Color32::from_rgba_unmultiplied(255, 255, 255, 220);
                if clip.source_in.0 <= 0 {
                    p.add(Shape::convex_polygon(
                        vec![
                            body.left_top(),
                            pos2(body.left() + 5.0, body.top()),
                            pos2(body.left(), body.top() + 5.0),
                        ],
                        mark,
                        Stroke::NONE,
                    ));
                }
                if clip.source_out(rate) >= asset.info.duration() {
                    p.add(Shape::convex_polygon(
                        vec![
                            pos2(body.right() - 5.0, body.top()),
                            body.right_top(),
                            pos2(body.right(), body.top() + 5.0),
                        ],
                        mark,
                        Stroke::NONE,
                    ));
                }
            }
            if selected {
                p.rect_stroke(body, 0.0, Stroke::new(1.0, Color32::BLACK), StrokeKind::Inside);
                p.rect_stroke(
                    body.shrink(1.0),
                    0.0,
                    Stroke::new(2.0, theme::CLIP_SELECTED_BORDER),
                    StrokeKind::Inside,
                );
            }
        }
    }
}

/// 비디오 칸과 오디오 칸 사이 구분선(끌어서 비율을 바꾼다).
pub(super) fn divider(ui: &mut Ui, view: &mut TimelineView, layout: &Layout) {
    let rect = Rect::from_min_max(
        pos2(layout.panel.left(), layout.video_area.bottom()),
        pos2(layout.content.right(), layout.audio_area.top()),
    );
    ui.painter().rect_filled(rect, 0.0, theme::APP_BG);
    let response = ui.interact(rect, eframe::egui::Id::unique("timeline-divider"), Sense::drag());
    if response.hovered() || response.dragged() {
        ui.ctx().set_cursor_icon(CursorIcon::ResizeVertical);
    }
    if response.dragged() {
        let height = (layout.content.height() - DIVIDER).max(1.0);
        view.split = (view.split + response.drag_delta().y / height).clamp(0.1, 0.9);
    }
}

/// 위쪽 칸: 왼쪽에 파란 타임코드와 도구 단추(스냅, 연결 선택), 오른쪽에 눈금자.
pub(super) fn top(ui: &mut Ui, view: &mut TimelineView, layout: &Layout, project: &Project, rate: FrameRate) {
    let painter = ui.painter().clone();
    let panel = layout.panel;
    painter.rect_filled(
        Rect::from_min_max(panel.min, pos2(panel.right(), layout.ruler.bottom())),
        0.0,
        theme::PANEL_BG,
    );
    painter.text(
        pos2(panel.left() + 14.0, panel.top() + 14.0),
        Align2::LEFT_CENTER,
        smpte(project.playhead().0, rate),
        theme::timecode(),
        theme::TIMECODE,
    );
    let toggles = [
        (Icon::Magnet, "타임라인에서 스냅 (S)", view.snapping),
        (Icon::Link, "연결된 선택", view.linked_selection),
    ];
    for (i, (icon, tip, on)) in toggles.into_iter().enumerate() {
        let r = Rect::from_min_size(
            pos2(panel.left() + 12.0 + 30.0 * i as f32, panel.top() + 26.0),
            vec2(28.0, 28.0),
        );
        let response = ui
            .interact(r, eframe::egui::Id::unique(("timeline-toggle", i)), Sense::click())
            .on_hover_text(tip);
        response.widget_info(|| eframe::egui::WidgetInfo::selected(eframe::egui::Role::Button, true, on, tip));
        if on {
            painter.rect_filled(r, 4.0, theme::PRESSED);
        } else if response.hovered() {
            painter.rect_filled(r, 4.0, theme::HOVER);
        }
        icons::paint(
            &painter,
            r.shrink(7.0),
            icon,
            if on { theme::TEXT } else { theme::TEXT_DIM },
        );
        if response.clicked() {
            match i {
                0 => view.toggle_snapping(),
                _ => view.toggle_linked_selection(),
            }
        }
    }
    ruler(&painter, layout, rate);
}

/// 눈금 간격(프레임): (작은 눈금, 라벨). 라벨은 110점 이상, 작은 눈금은 12점 이상 떨어진다.
fn ruler_steps(frame_px: f64, base: i64) -> (i64, i64) {
    let big = |k: i64| base.saturating_mul(k);
    let steps = [
        1,
        2,
        5,
        10,
        base / 2,
        base,
        big(2),
        big(5),
        big(10),
        big(15),
        big(30),
        big(60),
        big(120),
        big(300),
        big(600),
        big(1800),
        big(3600),
    ];
    let label = steps
        .iter()
        .copied()
        .find(|s| *s as f64 * frame_px >= 110.0)
        .unwrap_or(big(3600))
        .max(1);
    let minor = (1..=9)
        .rev()
        .filter(|k| label % k == 0)
        .map(|k| label / k)
        .find(|m| *m as f64 * frame_px >= 12.0)
        .unwrap_or(label)
        .max(1);
    (minor, label)
}

fn ruler(painter: &Painter, layout: &Layout, rate: FrameRate) {
    let ruler = layout.ruler;
    let p = painter.with_clip_rect(ruler);
    let label_y = ruler.top() + 24.0;
    let tick_base = ruler.bottom() - 3.0;
    let base = rate.as_f64().round().max(1.0) as i64;
    let (minor, label) = ruler_steps(layout.pps / rate.as_f64(), base);
    let first = layout.frame_at(ruler.left()).0;
    let last = layout.frame_f(ruler.right()).ceil() as i64 + 1;
    let mut frame = (first / minor) * minor;
    while frame <= last {
        let x = layout.x_of(frame as f64);
        let major = frame % label == 0;
        let h = if major { 10.0 } else { 4.0 };
        p.line_segment(
            [pos2(x, tick_base - h), pos2(x, tick_base)],
            Stroke::new(1.0, theme::RULER_TICK),
        );
        if major {
            p.text(
                pos2(x + 1.0, label_y),
                Align2::CENTER_CENTER,
                smpte(frame, rate),
                theme::ui(11.0),
                theme::RULER_TEXT,
            );
        }
        frame += minor;
    }
}

/// 재생 헤드: 눈금자 아래쪽의 짧은 머리와 트랙을 지나는 선.
pub(super) fn playhead(painter: &Painter, layout: &Layout, at: SeqFrame) {
    let x = layout.x_of(at.0 as f64);
    if x < layout.content.left() - 1.0 || x > layout.content.right() + 1.0 {
        return;
    }
    let (top, tip) = (layout.ruler.bottom() - 13.0, layout.ruler.bottom());
    painter.add(Shape::convex_polygon(
        vec![
            pos2(x - 5.0, top),
            pos2(x + 5.0, top),
            pos2(x + 5.0, tip - 5.0),
            pos2(x, tip),
            pos2(x - 5.0, tip - 5.0),
        ],
        theme::PLAYHEAD,
        Stroke::NONE,
    ));
    painter.add(Shape::line(
        vec![pos2(x, tip), pos2(x, layout.content.bottom())],
        Stroke::new(1.0, theme::PLAYHEAD),
    ));
}

/// 끌기 표시: 사각형 선택, 편집점 괄호, 자르기 자리, 스냅 선.
pub(super) fn overlays(painter: &Painter, layout: &Layout, outcome: &Outcome) {
    let p = painter.with_clip_rect(Rect::from_min_max(layout.ruler.min, layout.content.max));
    if let Some(rect) = outcome.marquee {
        p.rect_filled(rect, 0.0, Color32::from_rgba_unmultiplied(255, 255, 255, 18));
        p.rect_stroke(
            rect,
            0.0,
            Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 140)),
            StrokeKind::Inside,
        );
    }
    if let Some((x, lane, color, opens_right)) = outcome.bracket {
        let serif = if opens_right { 6.0 } else { -6.0 };
        let (top, bottom) = (lane.top() + 2.0, lane.bottom() - 2.0);
        p.add(Shape::line(
            vec![
                pos2(x + serif, top),
                pos2(x, top),
                pos2(x, bottom),
                pos2(x + serif, bottom),
            ],
            Stroke::new(3.0, color),
        ));
    }
    if let Some((x, lane)) = outcome.razor {
        p.line_segment(
            [pos2(x, lane.top()), pos2(x, lane.bottom())],
            Stroke::new(1.0, Color32::WHITE),
        );
    }
    if let Some(x) = outcome.snap_x {
        let (top, bottom) = (layout.ruler.bottom(), layout.content.bottom());
        p.line_segment([pos2(x, top), pos2(x, bottom)], Stroke::new(1.0, theme::SNAP_LINE));
        p.add(Shape::convex_polygon(
            vec![pos2(x - 4.0, top), pos2(x + 4.0, top), pos2(x, top + 5.0)],
            Color32::WHITE,
            Stroke::NONE,
        ));
        p.add(Shape::convex_polygon(
            vec![pos2(x - 4.0, bottom), pos2(x, bottom - 5.0), pos2(x + 4.0, bottom)],
            Color32::WHITE,
            Stroke::NONE,
        ));
    }
}

fn lighten(color: Color32, amount: f32) -> Color32 {
    color.lerp_to_gamma(Color32::WHITE, amount)
}
