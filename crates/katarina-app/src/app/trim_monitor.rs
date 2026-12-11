//! 트림 편집(FilmCraft `crates/ui-egui/src/panels/trim_monitor.rs`와 `crates/engine/src/trim.rs`, MIT/Apache-2.0):
//! 타임라인에서 고른 편집점과 그것을 키보드·트림 모니터로 다듬기.
//!
//! 편집점을 고르면(끝을 누르기, ⇧T) 프로그램 모니터가 트림 모니터가 된다: 나가는 클립의 마지막 프레임과 들어오는
//! 클립의 첫 프레임을 나란히 보이고, 그 타임코드와 편집점이 고른 뒤로 움직인 프레임 수, 트림 단추(−5, −1, 기본
//! 전환 적용, +1, +5)를 둔다. 동적 트리밍(J·K·L)과 편집 주변 재생은 아직 없다.

use std::sync::Arc;

use eframe::egui::{self, Align2, Color32, Rect, Stroke, StrokeKind, TextureHandle, pos2, vec2};
use katarina_core::{Edge, EditCommand, EditPoint, MediaAsset, MediaKind, RenderPlan, SeqFrame, TrimBy, TrimKind};
use katarina_i18n::{t, tf};
use katarina_media::{AudioBackend, Player, VideoFrame};

use super::KatarinaApp;
use crate::monitor::DisplayMode;
use crate::theme;

/// 트림 모니터의 한쪽 그림: 그 클립의 원본을 읽는 재생기.
struct Side {
    player: Player,
    asset: MediaAsset,
    frame: i64,
    texture: Option<TextureHandle>,
    shown: Option<Arc<VideoFrame>>,
}

/// 트림 모니터의 두 그림(나가는 쪽, 들어오는 쪽).
#[derive(Default)]
pub(super) struct TrimView {
    sides: [Option<Side>; 2],
}

impl TrimView {
    /// 보기 ▸ 프록시 전환.
    pub(super) fn set_proxies(&self, on: bool) {
        for side in self.sides.iter().flatten() {
            side.player.set_proxies(on);
        }
    }
}

/// 그릴 한쪽: 클립 이름, 트랙 이름, 시퀀스 자리, 읽을 원본과 그 프레임(그림이 없으면 `None`).
struct Shown {
    name: String,
    track: String,
    at: SeqFrame,
    picture: Option<(MediaAsset, i64)>,
}

impl KatarinaApp {
    /// 편집점을 고른다(타임라인에서 끝을 누름): 연결된 선택이면 연결 클립의 같은 끝도. `add`면 더하거나 뺀다. 고른
    /// 클립은 놓는다.
    pub(super) fn select_edit_point(&mut self, point: EditPoint, add: bool) {
        let Some(seq) = self.project.sequence() else { return };
        let points = seq.linked_edit_points(point, self.timeline.linked_selection());
        if add {
            let remove = self.edit_points.iter().any(|e| seq.same_edit(e, &point));
            self.edit_points.retain(|e| !points.iter().any(|p| seq.same_edit(e, p)));
            if !remove {
                self.edit_points.extend(points);
            }
        } else {
            self.edit_points = points;
        }
        self.project.set_selection(Vec::new());
        self.trim_shift = (0, 0);
    }

    /// 시퀀스 ▸ 트림 편집(⇧T): 대상 트랙마다 재생 헤드에 가장 가까운 롤 편집점(없으면 다듬기 편집점)을 고른다.
    pub(super) fn trim_edit(&mut self) {
        let Some(seq) = self.project.sequence() else { return };
        let (at, linked) = (self.project.playhead(), self.timeline.linked_selection());
        let mut points = seq.nearest_edit_points(at, TrimKind::Roll, linked);
        if points.is_empty() {
            points = seq.nearest_edit_points(at, TrimKind::Trim, linked);
        }
        if points.is_empty() {
            return;
        }
        self.edit_points = points;
        self.project.set_selection(Vec::new());
        self.trim_shift = (0, 0);
    }

    /// 트림 유형 전환(⌃T): 리플 → 롤 → 트림. 롤은 붙은 두 클립 사이에만 된다(아니면 건너뛴다).
    pub(super) fn toggle_trim_type(&mut self) {
        let Some(seq) = self.project.sequence() else { return };
        for point in &mut self.edit_points {
            let mut kind = point.kind.next();
            let roll_ok = |kind| {
                let p = EditPoint { kind, ..*point };
                matches!(seq.trim_sides(&p), (Some(_), Some(_)))
            };
            if kind == TrimKind::Roll && !roll_ok(kind) {
                kind = kind.next();
            }
            point.kind = kind;
        }
    }

    /// 여러 프레임 트림의 프레임 수(설정 ▸ 트림 ▸ 큰 트림 오프셋).
    pub(super) fn large_trim_offset(&self) -> i64 {
        i64::from(self.prefs.settings.trim.large_trim_offset)
    }

    /// 고른 편집점들을 옮기고 트림 모니터의 움직인 프레임 수를 더한다.
    pub(super) fn trim_edit_points(&mut self, by: TrimBy) {
        let Some(first) = self.edit_points.first().copied() else {
            return;
        };
        let frames = |app: &Self| {
            app.project
                .sequence()
                .and_then(|s| s.clip(first.clip))
                .map(|(_, c)| c.frames)
        };
        let before = frames(self);
        self.edit(EditCommand::TrimEditPoints {
            points: self.edit_points.clone(),
            by,
            linked: self.timeline.linked_selection(),
        });
        if let (Some(before), Some(after)) = (before, frames(self)) {
            let moved = if first.edge == Edge::Out {
                after - before
            } else {
                before - after
            };
            match (first.kind, first.edge) {
                (TrimKind::Roll, _) => {
                    self.trim_shift.0 += moved;
                    self.trim_shift.1 += moved;
                }
                (_, Edge::Out) => self.trim_shift.0 += moved,
                (_, Edge::In) => self.trim_shift.1 += moved,
            }
        }
    }

    /// 트림 모니터의 기본 전환 적용: 고른 편집점마다.
    fn apply_transitions_at_edits(&mut self) {
        let edits = self.edit_points.iter().map(|p| (p.clip, p.edge)).collect();
        self.edit(EditCommand::ApplyTransitionsAtEdits { edits });
    }

    /// 편집점을 정리한다(매 프레임): 시퀀스가 없거나 클립을 골랐으면 놓고, 없어진 클립의 편집점은 뺀다.
    pub(super) fn settle_edit_points(&mut self) {
        if self.edit_points.is_empty() {
            return;
        }
        match self.project.sequence() {
            Some(seq) if self.project.selection().is_empty() => {
                self.edit_points.retain(|p| seq.clip(p.clip).is_some());
            }
            _ => self.edit_points.clear(),
        }
        if self.edit_points.is_empty() {
            self.trim_view = TrimView::default();
        }
    }

    /// 첫 편집점의 나가는 쪽과 들어오는 쪽(롤이 아니면 그 편집점의 쪽만).
    fn trim_shown(&self) -> Option<(EditPoint, [Option<Shown>; 2])> {
        let seq = self.project.sequence()?;
        let first = *self.edit_points.first()?;
        let rate = seq.frame_rate();
        let (out_clip, in_clip) = match (first.kind, first.edge) {
            (TrimKind::Roll, _) => seq.trim_sides(&first),
            (_, Edge::Out) => (Some(first.clip), None),
            (_, Edge::In) => (None, Some(first.clip)),
        };
        let side = |clip: Option<katarina_core::ClipId>, outgoing: bool| {
            let (track, clip) = seq.clip(clip?)?;
            let at = if outgoing {
                SeqFrame(clip.end().0 - 1)
            } else {
                clip.start
            };
            let asset = self.project.asset(clip.asset);
            let name = clip
                .name
                .clone()
                .or_else(|| asset.map(MediaAsset::name))
                .unwrap_or_default();
            let picture = asset
                .filter(|a| {
                    clip.graphic.is_none()
                        && a.info.video.is_some()
                        && track.kind == katarina_core::TrackKind::Video
                        && a.info.kind != MediaKind::Graphic
                })
                .map(|a| {
                    let source = clip.source_at(at, rate);
                    let grid = a.info.monitor_rate(rate);
                    (
                        a.clone(),
                        grid.tick_to_frame(katarina_core::Tick(source.0 - a.source_offset().0)),
                    )
                });
            Some(Shown {
                name,
                track: track.name.clone(),
                at,
                picture,
            })
        };
        Some((first, [side(out_clip, true), side(in_clip, false)]))
    }

    /// 두 그림의 재생기를 맞춘다: 같은 원본이면 그 프레임으로 가고, 아니면 새로 읽는다.
    fn sync_trim_sides(&mut self, shown: &[Option<Shown>; 2]) {
        let Ok(tools) = self.tools.as_ref() else { return };
        let rate = self
            .project
            .sequence()
            .map_or(katarina_core::FrameRate::new(30, 1).expect("valid"), |s| s.frame_rate());
        for (slot, shown) in self.trim_view.sides.iter_mut().zip(shown) {
            let Some((asset, frame)) = shown.as_ref().and_then(|s| s.picture.clone()) else {
                *slot = None;
                continue;
            };
            let plan = || match asset.info.kind {
                MediaKind::Sequence => self.project.sequence_plan(asset.id).ok(),
                _ => Some(RenderPlan::source(&asset, rate)),
            };
            match slot {
                Some(side) if side.asset == asset => {
                    if side.frame != frame {
                        side.player.seek(SeqFrame(frame.max(0)));
                        side.frame = frame;
                    }
                }
                _ => {
                    let Some(plan) = plan() else {
                        *slot = None;
                        continue;
                    };
                    let ctx = self.ctx.clone();
                    // 재생하지 않고 프레임만 보인다: 오디오 장치를 열지 않는다(멀티 카메라 격자와 같다).
                    let player = Player::new(tools.clone(), AudioBackend::Disabled, move || ctx.request_repaint());
                    player.set_proxies(self.prefs.proxies);
                    let last = plan.total_frames - 1;
                    player.set_plan(Some(Arc::new(plan)), SeqFrame(frame.clamp(0, last.max(0))));
                    *slot = Some(Side {
                        player,
                        asset,
                        frame,
                        texture: None,
                        shown: None,
                    });
                }
            }
        }
        for (i, side) in self.trim_view.sides.iter_mut().enumerate() {
            if let Some(side) = side {
                let snapshot = side.player.poll();
                let name = if i == 0 { "trim-outgoing" } else { "trim-incoming" };
                super::source::show_frame(
                    &self.ctx,
                    name,
                    snapshot.frame.as_ref(),
                    DisplayMode::Composite,
                    &mut side.texture,
                    &mut side.shown,
                );
            }
        }
    }

    /// 프로그램 모니터 자리의 트림 모니터.
    pub(super) fn trim_monitor(&mut self, ui: &mut egui::Ui) {
        let Some((first, shown)) = self.trim_shown() else {
            return;
        };
        self.sync_trim_sides(&shown);
        let Some(seq) = self.project.sequence() else { return };
        let rate = seq.frame_rate();
        let output = seq.output();
        let rect = ui.max_rect();
        let painter = ui.painter().clone();
        painter.rect_filled(rect, 0.0, theme::panel_bg());
        let (header_h, controls_h, gap) = (22.0, 66.0, 14.0);
        let area = Rect::from_min_max(
            rect.min + vec2(6.0, 4.0 + header_h),
            pos2(rect.max.x - 6.0, rect.max.y - controls_h),
        );
        let half = ((area.width() - gap) / 2.0).max(1.0);
        let halves = [
            Rect::from_min_size(area.min, vec2(half, area.height())),
            Rect::from_min_size(pos2(area.min.x + half + gap, area.min.y), vec2(half, area.height())),
        ];
        // 움직이는 쪽: 롤은 둘 다, 아니면 그 편집점의 쪽. 리플은 빨강, 나머지는 노랑.
        let hot = match (first.kind, first.edge) {
            (TrimKind::Roll, _) => [true, true],
            (_, Edge::Out) => [true, false],
            (_, Edge::In) => [false, true],
        };
        let color = if first.kind == TrimKind::Ripple {
            theme::TRIM_RIPPLE
        } else {
            theme::TRIM_ROLL
        };
        let mut pictures = halves;
        for (i, (half, side)) in halves.iter().zip(&shown).enumerate() {
            let header = match side {
                Some(s) if i == 0 => tf!("끝: {name} ({track})", name = s.name, track = s.track),
                Some(s) => tf!("시작: {name} ({track})", name = s.name, track = s.track),
                None => t!("(간격)").to_string(),
            };
            painter.text(
                pos2(half.min.x + 2.0, rect.min.y + 4.0 + header_h / 2.0),
                Align2::LEFT_CENTER,
                &header,
                theme::ui(11.5),
                theme::text_dim(),
            );
            let picture = fit(*half, output.width.max(1) as f32, output.height.max(1) as f32);
            painter.rect_filled(picture, 0.0, Color32::BLACK);
            match self.trim_view.sides[i].as_ref().and_then(|s| s.texture.as_ref()) {
                Some(texture) if side.as_ref().is_some_and(|s| s.picture.is_some()) => {
                    let size = texture.resolution_vec2();
                    let image = fit(picture, size.x.max(1.0), size.y.max(1.0));
                    painter.image(
                        texture.id(),
                        image,
                        Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                        Color32::WHITE,
                    );
                }
                _ => {
                    let text = side.as_ref().map_or(t!("(간격)"), |s| s.name.as_str());
                    painter.text(
                        picture.center(),
                        Align2::CENTER_CENTER,
                        text,
                        theme::ui(12.0),
                        theme::text_faint(),
                    );
                }
            }
            if hot[i] {
                painter.rect_stroke(picture, 0.0, Stroke::new(2.0, color), StrokeKind::Outside);
            }
            pictures[i] = picture;
        }

        // 타임코드와 움직인 프레임 수.
        let row_y = area.max.y + 14.0;
        let timecode = |s: &Option<Shown>| {
            s.as_ref().map_or("--:--:--:--".to_string(), |s| {
                crate::interchange::timecode(s.at.0, rate, false)
            })
        };
        let shift = |n: i64| if n > 0 { format!("+{n}") } else { n.to_string() };
        let [left, right] = pictures;
        let dim = |on: bool| if on { color } else { theme::text_dim() };
        let font = theme::semibold(14.0);
        painter.text(
            pos2(left.min.x, row_y),
            Align2::LEFT_CENTER,
            timecode(&shown[0]),
            font.clone(),
            theme::text(),
        );
        painter.text(
            pos2(left.max.x, row_y),
            Align2::RIGHT_CENTER,
            shift(self.trim_shift.0),
            font.clone(),
            dim(hot[0]),
        );
        painter.text(
            pos2(right.min.x, row_y),
            Align2::LEFT_CENTER,
            shift(self.trim_shift.1),
            font.clone(),
            dim(hot[1]),
        );
        painter.text(
            pos2(right.max.x, row_y),
            Align2::RIGHT_CENTER,
            timecode(&shown[1]),
            font,
            theme::text(),
        );

        // 트림 단추.
        let n = self.large_trim_offset();
        let buttons: [(String, f32, &str); 5] = [
            (format!("−{n}"), 40.0, t!("여러 프레임 뒤로 트림")),
            ("−1".to_string(), 40.0, t!("뒤로 트림")),
            (
                t!("기본 전환 적용").to_string(),
                120.0,
                t!("선택 항목에 기본 전환 적용"),
            ),
            ("+1".to_string(), 40.0, t!("앞으로 트림")),
            (format!("+{n}"), 40.0, t!("여러 프레임 앞으로 트림")),
        ];
        let total: f32 = buttons.iter().map(|b| b.1 + 4.0).sum();
        let bar_y = row_y + 14.0;
        let mut x = rect.center().x - total / 2.0;
        let mut clicked = None;
        for (i, (label, width, tip)) in buttons.iter().enumerate() {
            let r = Rect::from_min_size(pos2(x, bar_y), vec2(*width, 26.0));
            if ui
                .put(r, egui::Button::new(label.as_str()))
                .on_hover_text(*tip)
                .clicked()
            {
                clicked = Some(i);
            }
            x += width + 4.0;
        }
        let exit = Rect::from_min_size(pos2(rect.max.x - 32.0, bar_y + 2.0), vec2(22.0, 22.0));
        let response = ui
            .put(exit, egui::Button::new("×").frame(false))
            .on_hover_text(t!("트림 모드 종료"));
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, t!("트림 모드 종료")));
        if response.clicked() {
            self.edit_points.clear();
            self.trim_view = TrimView::default();
            return;
        }
        match clicked {
            Some(0) => self.trim_edit_points(TrimBy::Frames(-n)),
            Some(1) => self.trim_edit_points(TrimBy::Frames(-1)),
            Some(2) => self.apply_transitions_at_edits(),
            Some(3) => self.trim_edit_points(TrimBy::Frames(1)),
            Some(4) => self.trim_edit_points(TrimBy::Frames(n)),
            _ => {}
        }
    }
}

/// `rect` 안에 `w`×`h` 비율로 가운데 맞춘 칸.
fn fit(rect: Rect, w: f32, h: f32) -> Rect {
    let scale = (rect.width() / w).min(rect.height() / h);
    Rect::from_center_size(rect.center(), vec2(w * scale, h * scale))
}
