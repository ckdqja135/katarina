//! 타임라인의 배치: 시간 ↔ 가로 좌표, 트랙 줄의 위치.
//!
//! FilmCraft(`crates/ui-egui/src/panels/timeline/layout.rs`)와 같이 비디오 트랙은 위쪽 칸의
//! 아래에 V1부터 위로 쌓고(맨 위 트랙 위에 빈 줄 하나), 오디오 트랙은 아래쪽 칸의 위에 A1부터
//! 쌓는다. 두 칸은 따로 세로로 스크롤한다.

use eframe::egui::{Pos2, Rect, pos2, vec2};
use katarina_core::{FrameRate, Marker, SeqFrame, Sequence, TrackId, TrackKind};

/// 트랙 한 줄.
#[derive(Clone, Copy, Debug)]
pub(super) struct Row {
    pub track: TrackId,
    pub kind: TrackKind,
    /// 같은 종류 안의 순번(V1·A1이 0).
    pub index: usize,
    /// 내용 칸 안의 줄(가로는 내용 칸 전체).
    pub rect: Rect,
}

#[derive(Clone, Debug)]
pub(super) struct Layout {
    /// 패널 전체.
    pub panel: Rect,
    /// 클립이 그려지는 칸(눈금자 아래, 스크롤 막대 안쪽).
    pub content: Rect,
    pub ruler: Rect,
    /// 비디오 칸과 오디오 칸(헤더 열 포함).
    pub video_area: Rect,
    pub audio_area: Rect,
    pub rows: Vec<Row>,
    /// 자막 트랙 줄(C1부터, 내용 칸 너비). 눈금자 바로 아래의 자기 칸에 있다.
    pub caption_rows: Vec<Rect>,
    pub rate: FrameRate,
    /// 초당 점.
    pub pps: f64,
    /// 내용 칸 왼쪽 끝의 시간(초).
    pub scroll: f64,
}

impl Layout {
    pub fn fps(&self) -> f64 {
        self.rate.as_f64()
    }

    /// 프레임(소수 가능)의 가로 좌표.
    pub fn x_of(&self, frame: f64) -> f32 {
        self.content.left() + ((frame / self.fps() - self.scroll) * self.pps) as f32
    }

    /// 가로 좌표의 시간(프레임, 소수).
    pub fn frame_f(&self, x: f32) -> f64 {
        (f64::from(x - self.content.left()) / self.pps + self.scroll) * self.fps()
    }

    /// 가로 좌표가 가리키는 프레임(그 프레임 칸 안).
    pub fn frame_at(&self, x: f32) -> SeqFrame {
        SeqFrame(self.frame_f(x).floor().max(0.0) as i64)
    }

    /// 가로 좌표에 가장 가까운 프레임 경계.
    pub fn edge_at(&self, x: f32) -> SeqFrame {
        SeqFrame(self.frame_f(x).round().max(0.0) as i64)
    }

    pub fn row_at(&self, p: Pos2) -> Option<&Row> {
        if !self.content.contains(p) {
            return None;
        }
        let area = |kind| match kind {
            TrackKind::Video => self.video_area,
            TrackKind::Audio => self.audio_area,
        };
        self.rows
            .iter()
            .find(|r| r.rect.y_range().contains(p.y) && area(r.kind).y_range().contains(p.y))
    }

    /// 맨 위 비디오 트랙 위나 맨 아래 오디오 트랙 아래의 빈 곳: 끌어 놓으면 새 트랙이 생기는 자리의
    /// 종류와 그 줄(FilmCraft와 같다).
    pub fn new_track_at(&self, p: Pos2, video_h: f32, audio_h: f32) -> Option<(TrackKind, Rect)> {
        if !self.content.contains(p) || self.row_at(p).is_some() {
            return None;
        }
        let band = |y0: f32, y1: f32| Rect::from_min_max(pos2(self.content.left(), y0), pos2(self.content.right(), y1));
        let rows = |kind| self.rows.iter().filter(move |r| r.kind == kind);
        if self.video_area.y_range().contains(p.y) {
            let top = rows(TrackKind::Video)
                .map(|r| r.rect.top())
                .fold(self.video_area.bottom(), f32::min);
            (p.y < top).then(|| (TrackKind::Video, band((top - video_h).max(self.video_area.top()), top)))
        } else if self.audio_area.y_range().contains(p.y) {
            let bottom = rows(TrackKind::Audio)
                .map(|r| r.rect.bottom())
                .fold(self.audio_area.top(), f32::max);
            (p.y >= bottom).then(|| {
                (
                    TrackKind::Audio,
                    band(bottom, (bottom + audio_h).min(self.audio_area.bottom())),
                )
            })
        } else {
            None
        }
    }

    /// 눈금자에서 프레임 경계 `at`에 있는 마커 깃발을 누르는 칸(10×13점, FilmCraft `timeline_hit.rs`와 같다).
    pub fn marker_rect(&self, at: i64) -> Rect {
        Rect::from_center_size(pos2(self.x_of(at as f64), self.ruler.top() + 8.0), vec2(10.0, 13.0))
    }

    /// 범위 마커의 띠: 시작부터 끝까지, 눈금자 위쪽 2–10점(눈금자 안으로 자른다).
    pub fn marker_band(&self, marker: &Marker) -> Option<Rect> {
        (marker.len > 0).then(|| {
            let y = self.ruler.top() + 2.0;
            Rect::from_min_max(
                pos2(self.x_of(marker.at.0 as f64), y),
                pos2(self.x_of((marker.at.0 + marker.len) as f64), y + 8.0),
            )
            .intersect(self.ruler)
        })
    }

    /// 포인터 아래의 마커: 시작 깃발, 범위 마커의 끝 깃발과 띠. 겹치면 나중에 그린(위에 있는) 것.
    pub fn marker_at<'a>(&self, sequence: &'a Sequence, p: Pos2) -> Option<&'a Marker> {
        if !self.ruler.contains(p) {
            return None;
        }
        sequence.markers().iter().rev().find(|m| {
            self.marker_rect(m.at.0).contains(p)
                || (m.len > 0 && self.marker_rect(m.at.0 + m.len).contains(p))
                || self.marker_band(m).is_some_and(|r| r.contains(p))
        })
    }

    /// 줄 안에서 전환을 그리고 누르는 칸의 위쪽(줄이 50점 이상이면 이름 띠 아래, FilmCraft와 같다).
    pub fn transition_top(row: Rect) -> f32 {
        if row.height() < 50.0 {
            row.top() + 1.0
        } else {
            row.top() + 17.0
        }
    }

    /// 트랙의 전환이 차지하는 사각형.
    pub fn transition_rect(&self, row: &Row, start: SeqFrame, end: SeqFrame) -> Rect {
        Rect::from_min_max(
            pos2(self.x_of(start.0 as f64), Self::transition_top(row.rect)),
            pos2(self.x_of(end.0 as f64), row.rect.bottom() - 1.0),
        )
    }

    pub fn row(&self, track: TrackId) -> Option<&Row> {
        self.rows.iter().find(|r| r.track == track)
    }

    /// 줄이 보이는 부분(자기 칸으로 잘라 낸 것).
    pub fn visible(&self, row: &Row) -> Rect {
        let area = match row.kind {
            TrackKind::Video => self.video_area,
            TrackKind::Audio => self.audio_area,
        };
        row.rect
            .intersect(Rect::from_x_y_ranges(self.panel.x_range(), area.y_range()))
    }

    /// 트랙 줄의 가운데 높이에서 `frame`의 한가운데.
    pub fn point(&self, track: TrackId, frame: i64) -> Option<Pos2> {
        let row = self.row(track)?;
        Some(pos2(self.x_of(frame as f64 + 0.5), row.rect.center().y))
    }
}

/// 비디오 줄들의 위쪽 좌표(V1부터)와 스크롤 한도. 맨 위 트랙 위에 빈 줄 하나를 둔다.
/// `scroll`은 아래쪽(V1)에서부터 올라간 양이다.
pub(super) fn video_tops(area: Rect, n: usize, height: f32, scroll: &mut f32) -> Vec<f32> {
    let total = (n + 1) as f32 * height;
    let offset = (area.height() - total).max(0.0);
    let max = (total - area.height()).max(0.0);
    *scroll = scroll.clamp(0.0, max);
    (0..n)
        .map(|i| area.top() + offset + (n - i) as f32 * height - (max - *scroll))
        .collect()
}

/// 오디오 줄들의 위쪽 좌표(A1부터)와 스크롤 한도.
pub(super) fn audio_tops(area: Rect, n: usize, height: f32, scroll: &mut f32) -> Vec<f32> {
    let max = (n as f32 * height - area.height()).max(0.0);
    *scroll = scroll.clamp(0.0, max);
    (0..n).map(|i| area.top() + i as f32 * height - *scroll).collect()
}

/// 세로 스크롤 한도.
pub(super) fn video_scroll_max(area: Rect, n: usize, height: f32) -> f32 {
    ((n + 1) as f32 * height - area.height()).max(0.0)
}

pub(super) fn audio_scroll_max(area: Rect, n: usize, height: f32) -> f32 {
    (n as f32 * height - area.height()).max(0.0)
}

/// 타임라인이 닿는 범위(초): 시퀀스 끝에서 10분 더(FilmCraft·프리미어와 같다).
pub(super) fn extent(sequence_seconds: f64) -> f64 {
    sequence_seconds.max(0.0) + 600.0
}

/// 확대 한도: 범위 전체가 보일 때부터 초당 24000점까지.
pub(super) fn zoom_range(width: f32, sequence_seconds: f64) -> (f64, f64) {
    let min = f64::from(width.max(1.0)) / extent(sequence_seconds);
    (min, super::MAX_PPS.max(min))
}
