//! 프로그램 모니터의 모션 경로(FilmCraft `crates/ui-egui/src/panels/motion_path.rs`): 고른 클립의 위치에
//! 키프레임이 둘 이상이면 그 길을 보여 준다(보기만 한다, 고치기는 효과 컨트롤에서).
//!
//! ```text
//!   ▫ · · · ▸ · · · ▫          ▫ 키프레임(흰 네모), ▸ 가는 쪽
//!                   ·
//!            ●      ·          ● 지금 자리
//!                   ▫
//! ```
//!
//! 구간은 곧은 점선이고(공간 보간이 없다) 24점 이상이면 가운데에 화살표가 있다. 홀드 구간은 흐리게 화살표 없이.

use eframe::egui::{Color32, Painter, Pos2, Rect, Shape, Stroke, pos2, vec2};
use katarina_core::keyframe::Interp;
use katarina_core::{Property, TrackKind};

use super::KatarinaApp;
use crate::theme;

/// 한 클립에서 쓰는 키프레임의 최대 수.
const MAX_KEYS: usize = 512;

/// 고른 영상 클립 가운데 재생 헤드 아래에 있고 위치 키프레임이 둘 이상인 것의 경로를 그린다.
pub(super) fn draw(app: &KatarinaApp, painter: &Painter, picture: Rect) {
    let Some(sequence) = app.project.sequence() else { return };
    let (w, h) = (sequence.output().width as f32, sequence.output().height as f32);
    let rate = sequence.frame_rate();
    let playhead = app.project.playhead();
    let to_screen = |(x, y): (i32, i32)| {
        pos2(
            picture.left() + x as f32 / 10.0 * picture.width() / w,
            picture.top() + y as f32 / 10.0 * picture.height() / h,
        )
    };
    let accent = theme::accent();
    for id in app.project.selection() {
        let Some((track, clip)) = sequence.clip(*id) else {
            continue;
        };
        let keys = &clip.keyframes.position;
        if track.kind != TrackKind::Video || !clip.contains(playhead) || keys.len() < 2 {
            continue;
        }
        let keys = &keys[..keys.len().min(MAX_KEYS)];
        for pair in keys.windows(2) {
            let (a, b) = (to_screen(pair[0].value), to_screen(pair[1].value));
            let hold = pair[0].interp == Interp::Hold;
            let len = (b - a).length();
            if hold {
                painter.line_segment([a, b], Stroke::new(0.8, accent.gamma_multiply(0.35)));
                continue;
            }
            if len > 20_000.0 {
                painter.line_segment([a, b], Stroke::new(1.2, accent));
            } else {
                // 5점마다 점.
                let n = (len / 5.0).floor() as usize;
                for k in 0..=n {
                    let p = a + (b - a) * (k as f32 * 5.0 / len.max(1e-3));
                    painter.circle_filled(p, 0.8, accent);
                }
            }
            if len >= 24.0 {
                // 거꾸로 재생이면 키프레임 순서와 반대로 간다.
                let dir = (b - a).normalized() * if clip.pace.reverse { -1.0 } else { 1.0 };
                let m = a + (b - a) * 0.5;
                let side = vec2(-dir.y, dir.x);
                painter.add(Shape::convex_polygon(
                    vec![m + dir * 5.0, m - dir * 3.0 + side * 4.0, m - dir * 3.0 - side * 4.0],
                    accent,
                    Stroke::NONE,
                ));
            }
        }
        for k in keys {
            let c = to_screen(k.value);
            let r = Rect::from_center_size(c, vec2(6.0, 6.0));
            painter.rect_filled(r, 0.0, Color32::WHITE);
            painter.rect_stroke(r, 0.0, Stroke::new(1.0, accent), eframe::egui::StrokeKind::Outside);
        }
        // 지금 자리.
        let centre = ((w * 5.0) as i32, (h * 5.0) as i32);
        let now = Property::Position.read(&clip.effects_at(playhead, rate), centre);
        let c: Pos2 = to_screen(now);
        painter.circle_filled(c, 3.5, accent);
        painter.circle_stroke(c, 4.5, Stroke::new(1.0, Color32::WHITE));
    }
}
