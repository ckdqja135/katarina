//! 코드로 그리는 아이콘. 이미지 파일 없이 붓질만으로 그린다.

use eframe::egui::{Color32, Painter, Pos2, Rect, Shape, Stroke, vec2};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Home,
    Workspaces,
    Fullscreen,
    Play,
    Pause,
    StepBack,
    StepForward,
    GoToStart,
    GoToEnd,
    Selection,
    Razor,
    Folder,
}

/// `rect` 안에 아이콘을 그린다. 아이콘은 정사각형 24 단위 격자에서 그린 뒤 맞춘다.
pub fn paint(painter: &Painter, rect: Rect, icon: Icon, color: Color32) {
    let side = rect.width().min(rect.height());
    let origin = rect.center() - vec2(side, side) / 2.0;
    let k = side / 24.0;
    let p = |x: f32, y: f32| -> Pos2 { origin + vec2(x * k, y * k) };
    let stroke = Stroke::new((1.6 * k).max(1.0), color);
    let line = |points: &[(f32, f32)]| {
        let points: Vec<Pos2> = points.iter().map(|&(x, y)| p(x, y)).collect();
        painter.add(Shape::line(points, stroke));
    };
    let fill = |points: &[(f32, f32)]| {
        let points: Vec<Pos2> = points.iter().map(|&(x, y)| p(x, y)).collect();
        painter.add(Shape::convex_polygon(points, color, Stroke::NONE));
    };
    match icon {
        Icon::Home => {
            line(&[(4.0, 11.0), (12.0, 4.0), (20.0, 11.0)]);
            line(&[(6.0, 9.5), (6.0, 20.0), (18.0, 20.0), (18.0, 9.5)]);
            line(&[(10.0, 20.0), (10.0, 14.0), (14.0, 14.0), (14.0, 20.0)]);
        }
        Icon::Workspaces => {
            for (x, y) in [(4.0, 4.0), (13.0, 4.0), (4.0, 13.0), (13.0, 13.0)] {
                painter.rect_stroke(
                    Rect::from_min_max(p(x, y), p(x + 7.0, y + 7.0)),
                    1.0 * k,
                    stroke,
                    eframe::egui::StrokeKind::Middle,
                );
            }
        }
        Icon::Fullscreen => {
            line(&[(4.0, 9.0), (4.0, 4.0), (9.0, 4.0)]);
            line(&[(15.0, 4.0), (20.0, 4.0), (20.0, 9.0)]);
            line(&[(20.0, 15.0), (20.0, 20.0), (15.0, 20.0)]);
            line(&[(9.0, 20.0), (4.0, 20.0), (4.0, 15.0)]);
        }
        Icon::Play => fill(&[(7.0, 5.0), (19.0, 12.0), (7.0, 19.0)]),
        Icon::Pause => {
            painter.rect_filled(Rect::from_min_max(p(7.0, 5.0), p(10.5, 19.0)), 0.5 * k, color);
            painter.rect_filled(Rect::from_min_max(p(13.5, 5.0), p(17.0, 19.0)), 0.5 * k, color);
        }
        Icon::StepBack => {
            fill(&[(17.0, 6.0), (17.0, 18.0), (9.0, 12.0)]);
            painter.rect_filled(Rect::from_min_max(p(6.0, 6.0), p(8.0, 18.0)), 0.0, color);
        }
        Icon::StepForward => {
            fill(&[(7.0, 6.0), (7.0, 18.0), (15.0, 12.0)]);
            painter.rect_filled(Rect::from_min_max(p(16.0, 6.0), p(18.0, 18.0)), 0.0, color);
        }
        Icon::GoToStart => {
            painter.rect_filled(Rect::from_min_max(p(4.0, 6.0), p(6.0, 18.0)), 0.0, color);
            fill(&[(13.0, 6.0), (13.0, 18.0), (7.0, 12.0)]);
            fill(&[(20.0, 6.0), (20.0, 18.0), (14.0, 12.0)]);
        }
        Icon::GoToEnd => {
            fill(&[(4.0, 6.0), (4.0, 18.0), (10.0, 12.0)]);
            fill(&[(11.0, 6.0), (11.0, 18.0), (17.0, 12.0)]);
            painter.rect_filled(Rect::from_min_max(p(18.0, 6.0), p(20.0, 18.0)), 0.0, color);
        }
        Icon::Selection => fill(&[(7.0, 3.0), (7.0, 19.0), (11.0, 15.0), (18.0, 15.0)]),
        Icon::Razor => {
            // 칼날과 손잡이.
            fill(&[(14.0, 3.0), (21.0, 10.0), (17.0, 12.0), (12.0, 7.0)]);
            line(&[(13.0, 9.5), (4.0, 18.5)]);
            line(&[(15.0, 11.0), (6.0, 20.0)]);
            line(&[(4.0, 18.5), (6.0, 20.0)]);
        }
        Icon::Folder => {
            line(&[
                (3.0, 18.5),
                (3.0, 6.0),
                (9.0, 6.0),
                (11.0, 8.5),
                (21.0, 8.5),
                (21.0, 18.5),
                (3.0, 18.5),
            ]);
            line(&[(3.0, 11.0), (21.0, 11.0)]);
        }
    }
}

/// 가운데를 기준으로 한 변이 `size`인 정사각형.
pub fn square(center: Pos2, size: f32) -> Rect {
    Rect::from_center_size(center, vec2(size, size))
}
