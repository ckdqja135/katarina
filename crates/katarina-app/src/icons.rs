//! 코드로 그리는 아이콘. 이미지 파일 없이 붓질만으로 그린다.

use eframe::egui::{Color32, Painter, Pos2, Rect, Shape, Stroke, vec2};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Home,
    Workspaces,
    Fullscreen,
    /// 전체 화면 끝내기: 네 모서리가 안쪽을 향한다.
    ExitFullscreen,
    Play,
    Pause,
    StepBack,
    StepForward,
    GoToStart,
    GoToEnd,
    Selection,
    Razor,
    Folder,
    TrackSelectForward,
    TrackSelectBackward,
    Ripple,
    Rolling,
    RateStretch,
    Remix,
    Slip,
    Slide,
    Hand,
    Zoom,
    Lock,
    Unlock,
    SyncLock,
    Eye,
    EyeOff,
    Magnet,
    Link,
    MarkIn,
    MarkOut,
    GoToIn,
    GoToOut,
    Insert,
    Overwrite,
    Lift,
    Extract,
    ListView,
    Grid,
    Sort,
    Sequence,
    /// 마커 추가: 아래가 뾰족한 깃발.
    Marker,
    /// 소스 모니터의 끌기 단추: 필름(비디오)과 막대 파형(오디오).
    Film,
    Audio,
    Pen,
    Rectangle,
    Ellipse,
    Type,
    /// 텍스트 속성: 렌치.
    Wrench,
    /// 세로 문자 도구: T와 아래 화살표.
    VerticalType,
    /// 프레임 내보내기: 사진기.
    Camera,
    /// 빠른 내보내기: 위로 나가는 화살표와 상자.
    Export,
    /// 키프레임: 마름모.
    Keyframe,
    /// 펼침 단추: 오른쪽·아래 화살촉.
    ChevronRight,
    ChevronDown,
    /// 패널 메뉴: 가로줄 셋.
    Hamburger,
    /// 링크 열기: 상자에서 오른쪽 위로 나가는 화살표.
    ExternalLink,
    /// 한 단계 위로(프로젝트 패널의 빈): 위쪽 화살표.
    ArrowUp,
    /// 보이스오버 녹음: 마이크.
    Mic,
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
        Icon::ExitFullscreen => {
            line(&[(4.0, 9.0), (9.0, 9.0), (9.0, 4.0)]);
            line(&[(15.0, 4.0), (15.0, 9.0), (20.0, 9.0)]);
            line(&[(20.0, 15.0), (15.0, 15.0), (15.0, 20.0)]);
            line(&[(9.0, 20.0), (9.0, 15.0), (4.0, 15.0)]);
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
        Icon::Pen => {
            // 펜촉.
            line(&[
                (12.0, 3.0),
                (18.0, 13.0),
                (14.0, 20.0),
                (10.0, 20.0),
                (6.0, 13.0),
                (12.0, 3.0),
            ]);
            line(&[(12.0, 3.0), (12.0, 12.0)]);
            painter.circle_filled(p(12.0, 13.0), 1.4 * k, color);
        }
        Icon::Rectangle => {
            painter.rect_stroke(
                Rect::from_min_max(p(4.0, 6.0), p(20.0, 18.0)),
                0.0,
                stroke,
                eframe::egui::StrokeKind::Middle,
            );
        }
        Icon::Ellipse => {
            painter.add(Shape::ellipse_stroke(p(12.0, 12.0), vec2(8.0 * k, 6.0 * k), stroke));
        }
        Icon::Wrench => {
            // 손잡이와 입이 벌어진 머리(오른쪽 위가 트인 고리).
            line(&[(4.5, 19.5), (12.5, 11.5)]);
            let ring: Vec<(f32, f32)> = (0..=12)
                .map(|i| {
                    let a = (110.0 + 220.0 * i as f32 / 12.0).to_radians();
                    (15.5 + 4.8 * a.cos(), 8.5 + 4.8 * a.sin())
                })
                .collect();
            line(&ring);
        }
        Icon::VerticalType => {
            line(&[(4.0, 6.0), (4.0, 4.0), (14.0, 4.0), (14.0, 6.0)]);
            line(&[(9.0, 4.0), (9.0, 17.0)]);
            line(&[(7.0, 17.0), (11.0, 17.0)]);
            line(&[(18.5, 6.0), (18.5, 20.0)]);
            line(&[(16.0, 17.5), (18.5, 20.0), (21.0, 17.5)]);
        }
        Icon::Export => {
            line(&[
                (8.0, 10.0),
                (4.0, 10.0),
                (4.0, 20.0),
                (20.0, 20.0),
                (20.0, 10.0),
                (16.0, 10.0),
            ]);
            line(&[(12.0, 15.0), (12.0, 3.5)]);
            line(&[(8.0, 7.5), (12.0, 3.5), (16.0, 7.5)]);
        }
        Icon::ExternalLink => {
            line(&[(11.0, 5.0), (5.0, 5.0), (5.0, 19.0), (19.0, 19.0), (19.0, 13.0)]);
            line(&[(11.0, 13.0), (19.0, 5.0)]);
            line(&[(13.5, 5.0), (19.0, 5.0), (19.0, 10.5)]);
        }
        Icon::Camera => {
            // 몸통, 위의 튀어나온 곳, 렌즈.
            line(&[
                (3.0, 8.0),
                (8.0, 8.0),
                (9.5, 5.5),
                (14.5, 5.5),
                (16.0, 8.0),
                (21.0, 8.0),
                (21.0, 19.0),
                (3.0, 19.0),
                (3.0, 8.0),
            ]);
            painter.circle_stroke(p(12.0, 13.5), 3.5 * k, stroke);
        }
        Icon::Type => {
            line(&[(5.0, 7.0), (5.0, 4.0), (19.0, 4.0), (19.0, 7.0)]);
            line(&[(12.0, 4.0), (12.0, 20.0)]);
            line(&[(9.0, 20.0), (15.0, 20.0)]);
        }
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
        Icon::TrackSelectForward | Icon::TrackSelectBackward => {
            // 화살표와 그 앞(뒤)으로 늘어선 클립 줄.
            let flip = icon == Icon::TrackSelectBackward;
            let x = |v: f32| if flip { 24.0 - v } else { v };
            fill(&[(x(4.0), 7.0), (x(4.0), 17.0), (x(9.0), 12.0)]);
            for y in [6.0, 11.0, 16.0] {
                let (a, b) = (x(11.0), x(21.0));
                painter.rect_filled(Rect::from_two_pos(p(a, y), p(b, y + 3.0)), 0.5 * k, color);
            }
        }
        Icon::Ripple | Icon::Rolling => {
            // 편집점 괄호: 리플은 한쪽, 롤링은 양쪽.
            line(&[(10.0, 4.0), (6.0, 4.0), (6.0, 20.0), (10.0, 20.0)]);
            line(&[(10.0, 12.0), (19.0, 12.0)]);
            fill(&[(19.0, 8.5), (23.0, 12.0), (19.0, 15.5)]);
            if icon == Icon::Rolling {
                line(&[(14.0, 4.0), (18.0, 4.0), (18.0, 8.0)]);
                line(&[(18.0, 16.0), (18.0, 20.0), (14.0, 20.0)]);
                fill(&[(5.0, 8.5), (1.0, 12.0), (5.0, 15.5)]);
            }
        }
        Icon::RateStretch => {
            // 양쪽 끝과 안쪽을 향한 화살표(FilmCraft와 같은 그림).
            line(&[(3.75, 4.5), (3.75, 19.5)]);
            line(&[(20.25, 4.5), (20.25, 19.5)]);
            line(&[(6.75, 12.0), (17.25, 12.0)]);
            fill(&[(6.0, 12.0), (9.75, 9.0), (9.75, 15.0)]);
            fill(&[(18.0, 12.0), (14.25, 9.0), (14.25, 15.0)]);
            painter.circle_stroke(p(12.0, 6.0), 2.1 * k, stroke);
            painter.circle_stroke(p(12.0, 18.0), 2.1 * k, stroke);
        }
        Icon::Remix => {
            // 세 조각으로 자른 파형의 자리가 바뀐다(FilmCraft와 같은 그림).
            line(&[(3.0, 12.0), (4.5, 8.25), (6.0, 15.75), (7.5, 10.5)]);
            line(&[(16.5, 10.5), (18.0, 15.75), (19.5, 8.25), (21.0, 12.0)]);
            line(&[(10.5, 4.5), (10.5, 19.5)]);
            line(&[(13.5, 4.5), (13.5, 19.5)]);
            line(&[(6.0, 3.75), (18.0, 3.75)]);
            fill(&[(18.75, 3.75), (15.75, 1.5), (15.75, 6.0)]);
            line(&[(18.0, 20.25), (6.0, 20.25)]);
            fill(&[(5.25, 20.25), (8.25, 18.0), (8.25, 22.5)]);
        }
        Icon::Slip | Icon::Slide => {
            // 클립과 양쪽 화살표: 밀어넣기는 클립 안, 슬라이드는 클립째.
            let inner = icon == Icon::Slip;
            painter.rect_stroke(
                Rect::from_min_max(p(6.0, 7.0), p(18.0, 17.0)),
                1.0 * k,
                stroke,
                eframe::egui::StrokeKind::Middle,
            );
            let (l, r) = if inner { (8.5, 15.5) } else { (1.0, 23.0) };
            let y = if inner { 12.0 } else { 20.5 };
            line(&[(l + 2.0, y), (r - 2.0, y)]);
            fill(&[(l + 2.5, y - 2.5), (l, y), (l + 2.5, y + 2.5)]);
            fill(&[(r - 2.5, y - 2.5), (r, y), (r - 2.5, y + 2.5)]);
        }
        Icon::Hand => {
            for (x, top) in [(7.0, 8.0), (10.5, 5.0), (14.0, 5.5), (17.5, 8.5)] {
                line(&[(x, 14.0), (x, top)]);
            }
            line(&[
                (7.0, 14.0),
                (7.0, 17.0),
                (10.0, 21.0),
                (16.0, 21.0),
                (17.5, 17.0),
                (17.5, 8.5),
            ]);
            line(&[(7.0, 14.0), (4.5, 11.5)]);
        }
        Icon::Zoom => {
            painter.circle_stroke(p(10.0, 10.0), 6.0 * k, stroke);
            line(&[(14.5, 14.5), (20.0, 20.0)]);
            line(&[(7.0, 10.0), (13.0, 10.0)]);
            line(&[(10.0, 7.0), (10.0, 13.0)]);
        }
        Icon::Lock | Icon::Unlock => {
            painter.rect_filled(Rect::from_min_max(p(5.0, 11.0), p(19.0, 20.0)), 1.5 * k, color);
            if icon == Icon::Lock {
                line(&[
                    (8.0, 11.0),
                    (8.0, 8.0),
                    (10.0, 5.0),
                    (14.0, 5.0),
                    (16.0, 8.0),
                    (16.0, 11.0),
                ]);
            } else {
                line(&[(8.0, 11.0), (8.0, 8.0), (10.0, 5.0), (14.0, 5.0), (16.0, 8.0)]);
            }
        }
        Icon::SyncLock => {
            // 서로 맞물린 두 고리.
            painter.rect_stroke(
                Rect::from_min_max(p(3.0, 9.0), p(13.0, 15.0)),
                3.0 * k,
                stroke,
                eframe::egui::StrokeKind::Middle,
            );
            painter.rect_stroke(
                Rect::from_min_max(p(11.0, 9.0), p(21.0, 15.0)),
                3.0 * k,
                stroke,
                eframe::egui::StrokeKind::Middle,
            );
        }
        Icon::Eye | Icon::EyeOff => {
            line(&[(2.5, 12.0), (7.0, 7.5), (12.0, 6.0), (17.0, 7.5), (21.5, 12.0)]);
            line(&[(2.5, 12.0), (7.0, 16.5), (12.0, 18.0), (17.0, 16.5), (21.5, 12.0)]);
            painter.circle_filled(p(12.0, 12.0), 2.8 * k, color);
            if icon == Icon::EyeOff {
                line(&[(4.0, 20.0), (20.0, 4.0)]);
            }
        }
        Icon::Magnet => {
            line(&[
                (6.0, 4.0),
                (6.0, 13.0),
                (8.0, 17.5),
                (12.0, 19.5),
                (16.0, 17.5),
                (18.0, 13.0),
                (18.0, 4.0),
            ]);
            line(&[(10.0, 4.0), (10.0, 13.0), (12.0, 15.0), (14.0, 13.0), (14.0, 4.0)]);
            line(&[(6.0, 7.5), (10.0, 7.5)]);
            line(&[(14.0, 7.5), (18.0, 7.5)]);
        }
        Icon::MarkIn | Icon::MarkOut => {
            // 중괄호 모양의 표시.
            let x = |v: f32| if icon == Icon::MarkOut { 24.0 - v } else { v };
            line(&[
                (x(15.0), 4.0),
                (x(11.0), 4.0),
                (x(11.0), 10.0),
                (x(8.0), 12.0),
                (x(11.0), 14.0),
                (x(11.0), 20.0),
                (x(15.0), 20.0),
            ]);
        }
        Icon::GoToIn | Icon::GoToOut => {
            // 표시 쪽으로 가는 화살표.
            let x = |v: f32| if icon == Icon::GoToOut { 24.0 - v } else { v };
            line(&[(x(7.0), 4.0), (x(4.0), 4.0), (x(4.0), 20.0), (x(7.0), 20.0)]);
            fill(&[(x(8.0), 12.0), (x(13.0), 7.5), (x(13.0), 16.5)]);
            painter.rect_filled(Rect::from_two_pos(p(x(13.0), 10.5), p(x(20.0), 13.5)), 0.0, color);
        }
        Icon::Insert | Icon::Overwrite => {
            // 클립 줄 위로 들어가는 화살표: 삽입은 줄을 가르고, 덮어쓰기는 줄 위에 얹는다.
            fill(&[(12.0, 13.0), (7.5, 8.0), (16.5, 8.0)]);
            painter.rect_filled(Rect::from_two_pos(p(10.5, 3.0), p(13.5, 8.0)), 0.0, color);
            if icon == Icon::Insert {
                painter.rect_filled(Rect::from_two_pos(p(3.0, 15.0), p(10.0, 20.0)), 0.5 * k, color);
                painter.rect_filled(Rect::from_two_pos(p(14.0, 15.0), p(21.0, 20.0)), 0.5 * k, color);
            } else {
                painter.rect_filled(Rect::from_two_pos(p(3.0, 15.0), p(21.0, 20.0)), 0.5 * k, color);
            }
        }
        Icon::Lift | Icon::Extract => {
            // 클립 줄에서 빠져나가는 화살표: 간격 유지는 빈자리가 남고, 간격 닫기는 줄이 붙는다.
            fill(&[(12.0, 3.0), (7.5, 8.0), (16.5, 8.0)]);
            painter.rect_filled(Rect::from_two_pos(p(10.5, 8.0), p(13.5, 13.0)), 0.0, color);
            if icon == Icon::Lift {
                painter.rect_filled(Rect::from_two_pos(p(3.0, 15.0), p(8.0, 20.0)), 0.5 * k, color);
                painter.rect_filled(Rect::from_two_pos(p(16.0, 15.0), p(21.0, 20.0)), 0.5 * k, color);
            } else {
                painter.rect_filled(Rect::from_two_pos(p(6.0, 15.0), p(18.0, 20.0)), 0.5 * k, color);
            }
        }
        Icon::Marker => fill(&[(6.0, 3.75), (18.0, 3.75), (18.0, 14.25), (12.0, 20.25), (6.0, 14.25)]),
        Icon::Film => {
            // 필름: 테두리, 양쪽 구멍 줄, 그 안쪽 세로선(FilmCraft와 같다).
            painter.rect_stroke(
                Rect::from_min_max(p(3.0, 4.5), p(21.0, 19.5)),
                0.0,
                stroke,
                eframe::egui::StrokeKind::Middle,
            );
            for y in [7.5, 12.0, 16.5] {
                painter.circle_filled(p(5.7, y), 0.9 * k, color);
                painter.circle_filled(p(18.3, y), 0.9 * k, color);
            }
            line(&[(8.25, 4.5), (8.25, 19.5)]);
            line(&[(15.75, 4.5), (15.75, 19.5)]);
        }
        Icon::Audio => {
            // 높이가 다른 세로 막대 여섯 개.
            for (i, h) in [4.5, 9.0, 13.5, 7.5, 10.5, 4.5].iter().enumerate() {
                let x = 3.75 + i as f32 * 3.3;
                line(&[(x, 12.0 - h / 2.0), (x, 12.0 + h / 2.0)]);
            }
        }
        Icon::Sequence => {
            // 시퀀스: 겹친 클립 막대 두 줄.
            painter.rect_stroke(
                Rect::from_min_max(p(3.0, 5.0), p(21.0, 19.0)),
                1.5 * k,
                stroke,
                eframe::egui::StrokeKind::Middle,
            );
            painter.rect_filled(Rect::from_min_max(p(6.0, 8.5), p(14.0, 11.0)), 0.5 * k, color);
            painter.rect_filled(Rect::from_min_max(p(10.0, 13.0), p(18.0, 15.5)), 0.5 * k, color);
        }
        Icon::ListView => {
            for y in [6.0, 12.0, 18.0] {
                painter.circle_filled(p(5.0, y), 1.3 * k, color);
                line(&[(9.0, y), (20.0, y)]);
            }
        }
        Icon::Grid => {
            for (x, y) in [(4.0, 5.0), (13.0, 5.0), (4.0, 13.5), (13.0, 13.5)] {
                painter.rect_filled(Rect::from_min_max(p(x, y), p(x + 7.0, y + 5.5)), 1.0 * k, color);
            }
        }
        Icon::Sort => {
            line(&[(7.0, 4.0), (7.0, 20.0)]);
            fill(&[(3.5, 16.0), (10.5, 16.0), (7.0, 20.5)]);
            line(&[(17.0, 20.0), (17.0, 4.0)]);
            fill(&[(13.5, 8.0), (20.5, 8.0), (17.0, 3.5)]);
        }
        Icon::Link => {
            painter.rect_stroke(
                Rect::from_min_max(p(2.5, 9.0), p(12.5, 15.0)),
                3.0 * k,
                stroke,
                eframe::egui::StrokeKind::Middle,
            );
            painter.rect_stroke(
                Rect::from_min_max(p(11.5, 9.0), p(21.5, 15.0)),
                3.0 * k,
                stroke,
                eframe::egui::StrokeKind::Middle,
            );
            line(&[(8.0, 12.0), (16.0, 12.0)]);
        }
        Icon::Keyframe => fill(&[(12.0, 3.0), (21.0, 12.0), (12.0, 21.0), (3.0, 12.0)]),
        Icon::ChevronRight => line(&[(9.0, 5.0), (16.0, 12.0), (9.0, 19.0)]),
        Icon::ChevronDown => line(&[(5.0, 9.0), (12.0, 16.0), (19.0, 9.0)]),
        Icon::Hamburger => {
            for y in [6.0, 12.0, 18.0] {
                line(&[(4.0, y), (20.0, y)]);
            }
        }
        Icon::ArrowUp => {
            line(&[(12.0, 19.0), (12.0, 5.0)]);
            line(&[(6.0, 11.0), (12.0, 5.0), (18.0, 11.0)]);
        }
        Icon::Mic => {
            // 머리, 그 아래를 받치는 반원, 받침대(FilmCraft의 마이크).
            painter.rect_stroke(
                Rect::from_min_max(p(9.0, 3.0), p(15.0, 15.0)),
                3.0 * k,
                stroke,
                eframe::egui::StrokeKind::Middle,
            );
            let arc: Vec<(f32, f32)> = (0..=16)
                .map(|i| {
                    let a = std::f32::consts::PI * i as f32 / 16.0;
                    (12.0 + 6.75 * a.cos(), 12.0 + 6.75 * a.sin())
                })
                .collect();
            line(&arc);
            line(&[(12.0, 18.75), (12.0, 21.75)]);
        }
    }
}

/// 가운데를 기준으로 한 변이 `size`인 정사각형.
pub fn square(center: Pos2, size: f32) -> Rect {
    Rect::from_center_size(center, vec2(size, size))
}
