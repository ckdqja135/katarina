//! 타임라인 그리기: 트랙 줄, 클립, 위쪽 칸(타임코드·도구 단추·눈금자), 재생 헤드, 끌기 표시.
//!
//! 색과 치수는 FilmCraft(`crates/ui-egui/src/panels/timeline.rs`, `timeline/clips.rs`,
//! `timeline/ruler.rs`)와 같다.

use eframe::egui::{
    self, Align2, Color32, CursorIcon, Painter, Rect, Sense, Shape, Stroke, StrokeKind, Ui, pos2, vec2,
};
use katarina_core::{
    Clip, ClipId, Edge, EditCommand, FrameRate, MediaAsset, MediaKind, Project, SeqFrame, Sequence, TrackKind,
};
use katarina_i18n::{t, t_dyn};
use katarina_media::overview::{PEAK_RATE, SAMPLES_PER_PEAK};

use super::interact::Outcome;
use super::layout::{Layout, Row};
use super::{DIVIDER, TimelineEvent, TimelineView};
use crate::icons::{self, Icon};
use crate::markers::{self, Part};
use crate::overview::OverviewCache;
use crate::text::smpte;
use crate::theme;

/// 트랙 줄의 바탕과 구분선.
pub(super) fn lanes(painter: &Painter, layout: &Layout, sequence: &Sequence) {
    painter.rect_filled(layout.content, 0.0, theme::panel_bg());
    // 시작·끝 표시 구간은 트랙 전체에 음영을 깐다.
    if let Some((a, b)) = marked_x(layout, sequence) {
        painter.with_clip_rect(layout.content).rect_filled(
            Rect::from_min_max(pos2(a, layout.content.top()), pos2(b, layout.content.bottom())),
            0.0,
            theme::in_out_shade(),
        );
    }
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
            Stroke::new(1.0, theme::separator()),
        );
        if row.kind == TrackKind::Video && row.index + 1 == top_video {
            p.line_segment(
                [
                    pos2(lane.left(), row.rect.top() + 0.5),
                    pos2(lane.right(), row.rect.top() + 0.5),
                ],
                Stroke::new(1.0, theme::separator()),
            );
        }
    }
}

/// 클립의 레이블 색: 편집 ▸ 레이블로 붙인 색, 없으면 원본 항목의 레이블([`Project::clip_label`]).
fn label_color(project: &Project, clip: &katarina_core::Clip) -> Color32 {
    crate::markers::color32(theme::label_rgb(project.clip_label(clip)))
}

pub(super) fn clips(
    painter: &Painter,
    layout: &Layout,
    sequence: &Sequence,
    project: &Project,
    overview: &mut OverviewCache,
    through_edits: bool,
) {
    let selection = project.selection();
    let through = if through_edits {
        sequence.through_edits()
    } else {
        Vec::new()
    };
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
        // 고른 빈 구간은 밝은 회색 칸으로 칠한다(FilmCraft와 같다).
        if let Some(gap) = project.gap().filter(|g| g.track == track.id) {
            let (left, right) = (layout.x_of(gap.start.0 as f64), layout.x_of(gap.end.0 as f64));
            let block = Rect::from_min_max(pos2(left, row.rect.top() + 1.0), pos2(right, row.rect.bottom() - 1.0));
            p.rect_filled(block, 0.0, theme::GAP_SELECTED);
        }
        for clip in track.clips() {
            let (left, right) = (layout.x_of(clip.start.0 as f64), layout.x_of(clip.end().0 as f64));
            if right < lane.left() || left > lane.right() {
                continue;
            }
            let body = Rect::from_min_max(pos2(left, row.rect.top() + 1.0), pos2(right, row.rect.bottom() - 1.0));
            let selected = selection.contains(&clip.id);
            let base = label_color(project, clip);
            // 시작·끝 표시 구간에 걸친 클립은 12% 밝게, 고른 클립은 6% 더 밝게.
            let marked = !sequence.marks().is_empty() && {
                let (a, b) = sequence.marked_range();
                clip.start < b && clip.end() > a
            };
            let base = if marked { lighten(base, 0.12) } else { base };
            // 쓰지 않는 클립은 같은 색을 절반 밝기로 칠하고 썸네일을 빼고 이름을 흐리게 쓴다(FilmCraft와 같다).
            let fill = if clip.disabled {
                Color32::from_rgb(base.r() / 2, base.g() / 2, base.b() / 2)
            } else if selected {
                lighten(base, 0.06)
            } else {
                base
            };
            p.rect_filled(body, 0.0, fill);
            // 위쪽 밝은 선과 왼쪽 검은 선.
            p.line_segment(
                [
                    pos2(body.left(), body.top() + 0.5),
                    pos2(body.right(), body.top() + 0.5),
                ],
                Stroke::new(1.0, lighten(fill, 0.15)),
            );
            // 중첩 클립(원본이 시퀀스), 그래픽 클립, 합성 항목은 읽을 파일이 없어 썸네일과 파형을 그리지 않는다.
            if let Some(asset) = project.asset(clip.asset).filter(|a| {
                !matches!(
                    a.info.kind,
                    MediaKind::Sequence | MediaKind::Graphic | MediaKind::Synthetic
                )
            }) {
                match row.kind {
                    TrackKind::Video if clip.disabled => {}
                    TrackKind::Video => thumbnail(&p, body, clip, asset, rate, overview),
                    TrackKind::Audio => waveform(&p, body, clip, asset, rate, darken_half(fill), overview),
                }
            }
            p.line_segment(
                [
                    pos2(body.left() + 0.5, body.top()),
                    pos2(body.left() + 0.5, body.bottom()),
                ],
                Stroke::new(1.0, Color32::BLACK),
            );
            if body.width() > 24.0 {
                // 원본을 1:1이 아니게 읽으면 이름 뒤에 속도를 붙인다(예: `[200%]`, FilmCraft와 같다).
                let mut name = clip.label(project.asset(clip.asset));
                // 멀티 카메라 클립은 보이는 카메라를 앞에 붙인다(예: `[MC2]`, 프리미어와 같다).
                if project.camera_count(clip.asset).is_some() && clip.camera().enabled {
                    name = format!("[MC{}] {name}", clip.camera().angle + 1);
                }
                if let Some(speed) = clip.speed_label() {
                    name = format!("{name} {speed}");
                }
                p.with_clip_rect(body.shrink2(vec2(2.0, 0.0)).intersect(lane)).text(
                    pos2(body.left() + 6.0, body.top() + 8.5),
                    Align2::LEFT_CENTER,
                    name,
                    theme::ui(11.5),
                    if clip.disabled {
                        theme::text_faint()
                    } else {
                        theme::CLIP_NAME
                    },
                );
            }
            // fx 표시(FilmCraft와 같다): 적용한 효과가 있으면 노랑(꺼 둔 것도), 고정 효과만 바꿨으면 회청색.
            let fx_color = if !clip.fx.is_empty() {
                Some(Color32::from_rgb(0xE8, 0xC5, 0x4A))
            } else if !clip.effects.is_default() || !clip.keyframes.is_empty() {
                Some(Color32::from_rgb(0x91, 0xA2, 0xAC))
            } else {
                None
            };
            if let Some(color) = fx_color.filter(|_| body.width() > 40.0) {
                p.with_clip_rect(body.intersect(lane)).text(
                    pos2(body.right() - 5.0, body.top() + 8.5),
                    Align2::RIGHT_CENTER,
                    "fx",
                    theme::semibold(11.0),
                    color,
                );
            }
            // 원본의 처음·끝에 닿은 쪽에 작은 삼각형(더 늘릴 수 없다는 표시).
            if let Some(asset) = project.asset(clip.asset)
                && asset.info.kind != MediaKind::Still
            {
                let mark = Color32::from_rgba_unmultiplied(255, 255, 255, 220);
                // 역방향이면 클립의 앞이 원본의 끝이다.
                let (lo, hi) = asset.trim_bounds();
                let (at_first, at_last) = (clip.source_in <= lo, clip.source_out(rate) >= hi);
                let (left_end, right_end) = if clip.pace.reverse {
                    (at_last, at_first)
                } else {
                    (at_first, at_last)
                };
                if left_end && clip.pace.hold.is_none() {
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
                if right_end && clip.pace.hold.is_none() {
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
        // 시퀀스 ▸ 연속 편집점 표시: 한 원본의 이어지는 조각 사이에 작은 나비 모양(FilmCraft와 같다).
        for edit in through.iter().filter(|e| e.track == track.id) {
            through_edit(&p, layout.x_of(edit.at.0 as f64), row.rect);
        }
        transitions(&p, layout, row, track, project);
    }
}

/// 통과 편집점 표시: 점선과 가운데의 나비 모양.
fn through_edit(p: &Painter, x: f32, row: Rect) {
    let cy = row.center().y.max(row.top() + 10.0);
    let (w, h) = (4.0, 4.0);
    let mut y = row.top() + 2.0;
    while y < row.bottom() - 2.0 {
        p.line_segment(
            [pos2(x, y), pos2(x, (y + 3.0).min(row.bottom() - 2.0))],
            Stroke::new(1.0, Color32::from_white_alpha(140)),
        );
        y += 6.0;
    }
    let fill = Color32::from_white_alpha(230);
    let edge = Stroke::new(0.5, Color32::BLACK);
    p.add(Shape::convex_polygon(
        vec![pos2(x - w, cy - h), pos2(x, cy), pos2(x - w, cy + h)],
        fill,
        edge,
    ));
    p.add(Shape::convex_polygon(
        vec![pos2(x + w, cy - h), pos2(x + w, cy + h), pos2(x, cy)],
        fill,
        edge,
    ));
}

/// 트랙의 전환: 클립 이름 띠 아래에 반투명한 빗금 칸을 그리고, 영상은 이름을, 소리는 엇갈린
/// 페이드 곡선을 그린다. 고른 전환은 파란 테두리다(FilmCraft와 같다).
fn transitions(p: &Painter, layout: &Layout, row: &Row, track: &katarina_core::Track, project: &Project) {
    for t in track.transitions() {
        let Some((start, end, _)) = track.transition_span(t) else {
            continue;
        };
        let r = layout.transition_rect(row, start, end);
        if r.right() < p.clip_rect().left() || r.left() > p.clip_rect().right() {
            continue;
        }
        let cp = p.with_clip_rect(r.intersect(p.clip_rect()));
        cp.rect_filled(r, 0.0, Color32::from_black_alpha(90));
        let hatch = Color32::from_rgba_unmultiplied(0xd9, 0xd9, 0xd9, 110);
        let mut x = r.left() - r.height();
        while x < r.right() {
            cp.line_segment(
                [pos2(x, r.bottom()), pos2(x + r.height(), r.top())],
                Stroke::new(1.0, hatch),
            );
            x += 4.0;
        }
        let audio = track.kind == TrackKind::Audio;
        if audio {
            let curve = |rise: bool| -> Vec<eframe::egui::Pos2> {
                (0..=16)
                    .map(|i| {
                        let f = i as f32 / 16.0;
                        let g = (f * std::f32::consts::FRAC_PI_2).sin();
                        let g = if rise {
                            g
                        } else {
                            (f * std::f32::consts::FRAC_PI_2).cos()
                        };
                        pos2(r.left() + r.width() * f, r.top() + r.height() * (1.0 - g))
                    })
                    .collect()
            };
            for rise in [true, false] {
                cp.add(Shape::line(curve(rise), Stroke::new(1.0, Color32::WHITE)));
            }
        }
        cp.rect_stroke(
            r,
            0.0,
            Stroke::new(1.0, Color32::from_rgb(0xeb, 0xeb, 0xeb)),
            StrokeKind::Inside,
        );
        if project.selected_transitions().contains(&t.id) {
            cp.rect_stroke(r, 0.0, Stroke::new(2.0, theme::accent()), StrokeKind::Inside);
        }
        if r.width() > 34.0 && !audio {
            let tag = Rect::from_min_size(r.min + vec2(2.0, 2.0), vec2((r.width() - 4.0).min(80.0), 13.0));
            cp.rect_filled(tag, 0.0, Color32::from_black_alpha(170));
            cp.text(
                pos2(tag.left() + 3.0, tag.center().y),
                Align2::LEFT_CENTER,
                t_dyn(t.kind.name()),
                theme::ui(10.5),
                Color32::from_rgb(0xd9, 0xd9, 0xd9),
            );
        }
    }
}

/// 클립 머리 프레임의 썸네일. 이름 줄(16) 아래에 원본 비율로 그린다.
fn thumbnail(p: &Painter, body: Rect, clip: &Clip, asset: &MediaAsset, rate: FrameRate, overview: &mut OverviewCache) {
    let Some(video) = asset.info.video.as_ref() else {
        return;
    };
    if body.height() <= 28.0 || body.width() <= 20.0 {
        return;
    }
    let area = Rect::from_min_max(
        pos2(body.left() + 1.0, body.top() + 16.0),
        pos2(body.right() - 1.0, body.bottom() - 1.0),
    );
    let visible = area.intersect(p.clip_rect());
    if !visible.is_positive() {
        return;
    }
    let aspect = video.width as f32 / video.height.max(1) as f32;
    let tile = Rect::from_min_size(area.min, vec2(area.height() * aspect, area.height()));
    if !tile.intersects(visible) {
        return;
    }
    // 클립 처음에 보이는 장(역방향·프레임 고정도).
    let frame = asset.info.frame_rate.tick_to_frame(clip.source_at(clip.start, rate));
    if let Some(texture) = overview.thumbnail(asset, frame) {
        p.with_clip_rect(visible).image(
            texture.id(),
            tile,
            Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
            Color32::WHITE,
        );
    }
}

/// 소리 파형: 클립 아래쪽(키가 50점 이상이면 42%)에 바닥에서 올라오는 1점 막대로 그린다.
/// 높이는 −48dB가 0, 0dB가 가득이고, 조용한 원본은 최대 +12dB까지 키워 보인다.
fn waveform(
    p: &Painter,
    body: Rect,
    clip: &Clip,
    asset: &MediaAsset,
    rate: FrameRate,
    color: Color32,
    overview: &mut OverviewCache,
) {
    if asset.info.audio.is_none() || body.width() <= 3.0 {
        return;
    }
    let zone = if body.height() < 50.0 {
        (body.height() - 2.0).max(8.0)
    } else {
        (body.height() * 0.42).max(8.0)
    };
    let area = Rect::from_min_max(
        pos2(body.left() + 1.0, body.bottom() - zone - 1.0),
        pos2(body.right() - 1.0, body.bottom() - 1.0),
    );
    let visible = area.intersect(p.clip_rect());
    if !visible.is_positive() {
        return;
    }
    let Some(peaks) = overview.peaks(asset) else {
        return;
    };
    const MAX_BOOST: f32 = 3.981_072; // +12dB
    let boost = (1.0 / peaks.loudest.max(1e-9)).min(MAX_BOOST);
    let per_second = f64::from(PEAK_RATE) / SAMPLES_PER_PEAK as f64;
    let width = f64::from(body.width().max(1.0));
    // 속도·역방향을 따라 원본 쪽 시각을 구한다.
    let offset_at = |x: f32| f64::from(x - body.left()) / width * clip.frames as f64;
    let index_at = |x: f32| (clip.source_seconds_at(offset_at(x), rate) * per_second).max(0.0) as usize;
    // 클립 게인과 그 자리의 볼륨 레벨만큼 키우거나 줄여 그린다(FilmCraft와 같다). 각각 −96dB 이하는 무음.
    let level_at = |x: f32| {
        let e = clip.effects_at(SeqFrame(clip.start.0 + offset_at(x).floor() as i64), rate);
        let level = if e.volume_bypass { 0 } else { e.volume };
        if e.gain <= -960 || level <= -960 {
            0.0
        } else {
            10f32.powf((e.gain + level) as f32 / 200.0)
        }
    };
    let steady = clip.keyframes.volume.is_empty().then(|| level_at(body.left()));
    let mut mesh = eframe::egui::Mesh::default();
    for x in (visible.left().floor() as i32)..(visible.right().ceil() as i32) {
        let x = x as f32;
        let (a, b) = (index_at(x), index_at(x + 1.0));
        let (from, to) = (a.min(b), a.max(b));
        let loudest = peaks
            .values
            .iter()
            .skip(from)
            .take(to.max(from + 1) - from)
            .fold(0f32, |m, (lo, hi)| m.max(lo.abs()).max(hi.abs()));
        let gain = boost * steady.unwrap_or_else(|| level_at(x));
        let db = 20.0 * (loudest * gain).max(1e-5).log10();
        let h = ((db + 48.0) / 48.0).clamp(0.0, 1.0) * area.height();
        if h > 0.3 {
            mesh.add_colored_rect(
                Rect::from_min_max(pos2(x, area.bottom() - h), pos2(x + 1.0, area.bottom())),
                color,
            );
        }
    }
    p.with_clip_rect(visible).add(mesh);
    if body.width() > 30.0 {
        let label = Rect::from_min_size(pos2(body.left() + 3.0, body.bottom() - 11.0), vec2(8.0, 9.0));
        p.rect_filled(label, 1.0, Color32::from_black_alpha(160));
        p.text(
            label.center(),
            Align2::CENTER_CENTER,
            "1",
            theme::ui(7.5),
            theme::CLIP_NAME,
        );
    }
}

/// 파형 색: 클립 색을 반으로 어둡게.
fn darken_half(color: Color32) -> Color32 {
    Color32::from_rgb(color.r() / 2, color.g() / 2, color.b() / 2)
}

/// 비디오 칸과 오디오 칸 사이 구분선(끌어서 비율을 바꾼다).
pub(super) fn divider(ui: &mut Ui, view: &mut TimelineView, layout: &Layout) {
    let rect = Rect::from_min_max(
        pos2(layout.panel.left(), layout.video_area.bottom()),
        pos2(layout.content.right(), layout.audio_area.top()),
    );
    ui.painter().rect_filled(rect, 0.0, theme::app_bg());
    let response = ui.interact(rect, eframe::egui::Id::unique("timeline-divider"), Sense::drag());
    if response.hovered() || response.dragged() {
        ui.ctx().set_cursor_icon(CursorIcon::ResizeVertical);
    }
    if response.dragged() {
        // 자막 칸 아래의 트랙 칸 높이에 대한 비율.
        let height = (layout.content.bottom() - layout.video_area.top() - DIVIDER).max(1.0);
        view.split = (view.split + response.drag_delta().y / height).clamp(0.1, 0.9);
    }
}

/// 위쪽 칸: 왼쪽에 파란 타임코드와 도구 단추(스냅, 연결 선택), 오른쪽에 눈금자.
pub(super) fn top(
    ui: &mut Ui,
    view: &mut TimelineView,
    layout: &Layout,
    project: &Project,
    rate: FrameRate,
    events: &mut Vec<TimelineEvent>,
) {
    let painter = ui.painter().clone();
    let panel = layout.panel;
    painter.rect_filled(
        Rect::from_min_max(panel.min, pos2(panel.right(), layout.ruler.bottom())),
        0.0,
        theme::panel_bg(),
    );
    painter.text(
        pos2(panel.left() + 14.0, panel.top() + 14.0),
        Align2::LEFT_CENTER,
        smpte(project.playhead().0, rate),
        theme::timecode(),
        theme::timecode_color(),
    );
    let toggles = [
        (Icon::Magnet, t!("타임라인에서 스냅 (S)"), view.snapping),
        (Icon::Link, t!("연결된 선택"), view.linked_selection),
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
            painter.rect_filled(r, 4.0, theme::pressed());
        } else if response.hovered() {
            painter.rect_filled(r, 4.0, theme::hover());
        }
        icons::paint(
            &painter,
            r.shrink(7.0),
            icon,
            if on { theme::text() } else { theme::text_dim() },
        );
        if response.clicked() {
            match i {
                0 => view.toggle_snapping(),
                _ => view.toggle_linked_selection(),
            }
        }
    }
    // 마커 추가 단추(켜고 끄는 단추가 아니다).
    let r = Rect::from_min_size(pos2(panel.left() + 12.0 + 60.0, panel.top() + 26.0), vec2(28.0, 28.0));
    let tip = t!("마커 추가 (M)");
    let enabled = project.sequence().is_some();
    let response = ui
        .interact(r, eframe::egui::Id::unique("timeline-add-marker"), Sense::click())
        .on_hover_text(tip);
    response.widget_info(|| eframe::egui::WidgetInfo::labeled(eframe::egui::Role::Button, enabled, tip));
    if response.hovered() && enabled {
        painter.rect_filled(r, 4.0, theme::hover());
    }
    icons::paint(&painter, r.shrink(7.0), Icon::Marker, theme::text_dim());
    if response.clicked() && enabled {
        events.push(TimelineEvent::Edit(Box::new(EditCommand::AddMarker {
            at: project.playhead(),
        })));
    }
    if let Some(sequence) = project.sequence()
        && let Some((a, b)) = marked_x(layout, sequence)
    {
        // 눈금자의 시작·끝 띠(라벨 아래부터 눈금 바닥까지).
        let ruler = layout.ruler;
        painter.with_clip_rect(ruler).rect_filled(
            Rect::from_min_max(pos2(a, ruler.top() + 31.0), pos2(b, ruler.bottom() - 3.0)),
            0.0,
            theme::IN_OUT_RULER,
        );
    }
    ruler(&painter, layout, rate);
    if let Some(sequence) = project.sequence() {
        split_marks(&painter, layout, sequence);
        markers(ui, &painter, layout, sequence);
    }
}

/// 시퀀스의 분할 표시: 눈금자의 짧은 꺾쇠와 V(위)·A(아래) 글자(FilmCraft `ruler.rs`와 같다).
fn split_marks(painter: &Painter, layout: &Layout, sequence: &Sequence) {
    let ruler = layout.ruler;
    let p = painter.with_clip_rect(ruler);
    let split = sequence.split_marks();
    let color = Color32::from_rgb(0xd0, 0xd0, 0xd0);
    for (at, is_in, tag, low) in [
        (split.video_in, true, "V", false),
        (split.video_out, false, "V", false),
        (split.audio_in, true, "A", true),
        (split.audio_out, false, "A", true),
    ] {
        let Some(at) = at else { continue };
        let x = layout.x_of((if is_in { at.0 } else { at.0 + 1 }) as f64);
        let y = if low { ruler.bottom() - 10.0 } else { ruler.top() + 31.0 };
        let dx = if is_in { 4.0 } else { -4.0 };
        p.line_segment([pos2(x, y), pos2(x, y + 7.0)], Stroke::new(1.5, color));
        p.line_segment([pos2(x, y), pos2(x + dx, y)], Stroke::new(1.5, color));
        p.text(
            pos2(x + 2.0 * dx, y + 3.5),
            Align2::CENTER_CENTER,
            tag,
            theme::ui(8.5),
            color,
        );
    }
}

/// 눈금자 맨 위 줄의 마커: 마커 색의 8×12점 오각형. 범위 마커는 시작부터 끝까지 띠(색 × 0.6)를 깔고 오각형을
/// 반씩 양 끝에 둔다. 이름이 있으면 깃발 위에서 이름을 보인다(FilmCraft `ruler.rs`와 같다).
fn markers(ui: &Ui, painter: &Painter, layout: &Layout, sequence: &Sequence) {
    let ruler = layout.ruler;
    let p = painter.with_clip_rect(ruler);
    let glyph = |x: f32| Rect::from_min_size(pos2(x - 4.0, ruler.top() + 2.0), vec2(8.0, 12.0));
    for m in sequence.markers() {
        let color = markers::color32(theme::marker_rgb(m));
        if let Some(band) = layout.marker_band(m).filter(|r| r.width() > 0.0) {
            p.rect_filled(band, 0.0, color.gamma_multiply(0.6));
        }
        let x = layout.x_of(m.at.0 as f64);
        let end = (m.len > 0).then(|| m.at.0 + m.len);
        match end {
            Some(end) => {
                markers::glyph(&p, glyph(x), 4.0, Part::Left, color);
                markers::glyph(&p, glyph(layout.x_of(end as f64)), 4.0, Part::Right, color);
            }
            None => markers::glyph(&p, glyph(x), 4.0, Part::Whole, color),
        }
        let over = |at: i64| ui.rect_contains_pointer(layout.marker_rect(at).intersect(ruler));
        if !m.name.is_empty() && (over(m.at.0) || end.is_some_and(over)) {
            eframe::egui::Tooltip::always_open(
                ui.ctx().clone(),
                ui.layer_id(),
                eframe::egui::Id::unique(("marker-name", m.id.0)),
                eframe::egui::PopupAnchor::Pointer,
            )
            .show(|ui| ui.label(&m.name));
        }
    }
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

/// 시작·끝 표시 구간의 가로 범위. 표시가 없으면 `None`.
fn marked_x(layout: &Layout, sequence: &Sequence) -> Option<(f32, f32)> {
    if sequence.marks().is_empty() {
        return None;
    }
    let (a, b) = sequence.marked_range();
    Some((layout.x_of(a.0 as f64), layout.x_of(b.0 as f64)))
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
            Stroke::new(1.0, theme::ruler_tick()),
        );
        if major {
            p.text(
                pos2(x + 1.0, label_y),
                Align2::CENTER_CENTER,
                smpte(frame, rate),
                theme::ui(11.0),
                theme::ruler_text(),
            );
        }
        frame += minor;
    }
}

/// 렌더 막대: 눈금자 맨 아래 3픽셀(FilmCraft `ruler.rs`와 같다). 가리키면 그 뜻을 보인다.
pub(super) fn render_bar(ui: &Ui, layout: &Layout, bar: &[super::BarSpan]) {
    let ruler = layout.ruler;
    let strip = Rect::from_min_max(pos2(ruler.left(), ruler.bottom() - 3.0), ruler.max);
    let painter = ui.painter().with_clip_rect(ruler);
    for (i, span) in bar.iter().enumerate() {
        let (color, what) = match span.state {
            super::BarState::Yellow => (theme::RENDER_YELLOW, t!("렌더 안 됨: 실시간 재생 가능")),
            super::BarState::Red => (theme::RENDER_RED, t!("렌더 안 됨: 실시간 재생하려면 렌더 필요")),
            super::BarState::Green => (theme::RENDER_GREEN, t!("렌더된 미리 보기")),
        };
        let r = Rect::from_min_max(
            pos2(layout.x_of(span.start.0 as f64), strip.top()),
            pos2(layout.x_of(span.end.0 as f64), strip.bottom()),
        )
        .intersect(ruler);
        if r.width() <= 0.0 {
            continue;
        }
        painter.rect_filled(r, 0.0, color);
        let hit = r.expand2(vec2(0.0, 2.0));
        if ui.rect_contains_pointer(hit) {
            egui::Tooltip::always_open(
                ui.ctx().clone(),
                ui.layer_id(),
                egui::Id::unique(("render-bar", i)),
                egui::PopupAnchor::Pointer,
            )
            .show(|ui| ui.label(what));
        }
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
        theme::playhead(),
        Stroke::NONE,
    ));
    painter.add(Shape::line(
        vec![pos2(x, tip), pos2(x, layout.content.bottom())],
        Stroke::new(1.0, theme::playhead()),
    ));
}

/// 끌기 표시: 사각형 선택, 편집점 괄호, 자르기 자리, 끌어 온 원본이 놓일 자리, 스냅 선.
/// 고른 편집점의 괄호(리플은 빨강, 롤·다듬기는 노랑): 롤은 컷의 양쪽에.
pub(super) fn edit_points(
    painter: &Painter,
    layout: &Layout,
    sequence: &Sequence,
    points: &[katarina_core::EditPoint],
) {
    for point in points {
        let color = if point.kind == katarina_core::TrimKind::Ripple {
            theme::TRIM_RIPPLE
        } else {
            theme::TRIM_ROLL
        };
        let edges: Vec<(ClipId, Edge)> = match (point.kind, sequence.trim_sides(point)) {
            (katarina_core::TrimKind::Roll, (Some(left), Some(right))) => vec![(left, Edge::Out), (right, Edge::In)],
            _ => vec![(point.clip, point.edge)],
        };
        for (clip, edge) in edges {
            let Some((track, c)) = sequence.clip(clip) else {
                continue;
            };
            let Some(row) = layout.row(track.id) else { continue };
            let x = layout.x_of(if edge == Edge::In { c.start.0 } else { c.end().0 } as f64);
            bracket(painter, x, layout.visible(row), color, edge == Edge::In);
        }
    }
}

/// 편집점 괄호 하나.
fn bracket(painter: &Painter, x: f32, lane: Rect, color: Color32, opens_right: bool) {
    let serif = if opens_right { 6.0 } else { -6.0 };
    let (top, bottom) = (lane.top() + 2.0, lane.bottom() - 2.0);
    painter.add(Shape::line(
        vec![
            pos2(x + serif, top),
            pos2(x, top),
            pos2(x, bottom),
            pos2(x + serif, bottom),
        ],
        Stroke::new(3.0, color),
    ));
}

pub(super) fn overlays(painter: &Painter, layout: &Layout, outcome: &Outcome) {
    let p = painter.with_clip_rect(Rect::from_min_max(layout.ruler.min, layout.content.max));
    // 끌어 온 전환이 놓일 자리: 파란 칸과 빗금, 컷의 굵은 선, 정렬 이름(FilmCraft와 같다).
    if let Some((rect, cut, label, at)) = outcome.transition_drop {
        let accent = theme::accent();
        p.rect_filled(rect, 2.0, accent.gamma_multiply(0.35));
        let hatch = Color32::from_rgba_unmultiplied(0xd9, 0xd9, 0xd9, 110);
        let cp = p.with_clip_rect(rect.intersect(p.clip_rect()));
        let mut x = rect.left() - rect.height();
        while x < rect.right() {
            cp.line_segment(
                [pos2(x, rect.bottom()), pos2(x + rect.height(), rect.top())],
                Stroke::new(1.0, hatch),
            );
            x += 4.0;
        }
        p.rect_stroke(rect, 2.0, Stroke::new(2.0, accent), StrokeKind::Inside);
        p.line_segment(
            [pos2(cut, rect.top()), pos2(cut, rect.bottom())],
            Stroke::new(3.0, accent),
        );
        let galley = p.layout_no_wrap(label.to_string(), theme::ui(11.0), accent);
        let tag = Rect::from_center_size(at, vec2(galley.size().x + 8.0, 15.0));
        p.rect_filled(tag, 2.0, theme::panel_bg());
        p.galley(tag.center() - galley.size() / 2.0, galley, accent);
    }
    if let Some(rect) = outcome.fx_drop {
        p.rect_stroke(rect, 2.0, Stroke::new(2.0, theme::accent()), StrokeKind::Inside);
    }
    if let Some(rect) = outcome.template_drop {
        p.rect_stroke(rect, 3.0, Stroke::new(1.5, Color32::WHITE), StrokeKind::Inside);
    }
    // FilmCraft와 같이 반투명한 흰 칸에 흰 테두리, 삽입이면 첫 칸 위에 "삽입".
    for (k, band) in outcome.drop.iter().enumerate() {
        p.rect_filled(*band, 3.0, Color32::from_white_alpha(40));
        p.rect_stroke(*band, 3.0, Stroke::new(1.5, Color32::WHITE), StrokeKind::Inside);
        if outcome.drop_insert && k == 0 {
            p.text(
                band.left_top() + vec2(4.0, -2.0),
                Align2::LEFT_BOTTOM,
                t!("삽입"),
                theme::ui(10.0),
                Color32::WHITE,
            );
        }
    }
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
        bracket(&p, x, lane, color, opens_right);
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
