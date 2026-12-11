//! 마커를 그리고 고르는 공통 부분: 눈금자의 마커 모양, 마커 메뉴(레이블 ▸, 마커 편집…, 마커 삭제).
//!
//! 타임라인, 두 모니터, 마커 패널이 함께 쓴다(FilmCraft `crates/ui-egui/src/widgets.rs`의 `marker_glyph`,
//! `panels/misc.rs`의 `marker_owned_menu`).

use eframe::egui::{self, Color32, Painter, Rect, Stroke, Ui, pos2};
use katarina_core::{Label, MarkerId};
use katarina_i18n::t;

/// 마커 모양의 어느 쪽을 그릴지: 점 마커는 전체, 범위 마커는 시작에 왼쪽 반, 끝에 오른쪽 반.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Whole,
    Left,
    Right,
}

/// 마커 모양: `rect` 위에서 아래로 뾰족한 오각형. `tip`은 뾰족한 부분의 높이.
pub fn glyph(painter: &Painter, rect: Rect, tip: f32, part: Part, color: Color32) {
    let (x, y, shoulder) = (rect.center().x, rect.top(), rect.bottom() - tip);
    let points = match part {
        Part::Whole => vec![
            pos2(rect.left(), y),
            pos2(rect.right(), y),
            pos2(rect.right(), shoulder),
            pos2(x, rect.bottom()),
            pos2(rect.left(), shoulder),
        ],
        Part::Left => vec![
            pos2(rect.left(), y),
            pos2(x, y),
            pos2(x, rect.bottom()),
            pos2(rect.left(), shoulder),
        ],
        Part::Right => vec![
            pos2(x, y),
            pos2(rect.right(), y),
            pos2(rect.right(), shoulder),
            pos2(x, rect.bottom()),
        ],
    };
    painter.add(egui::Shape::convex_polygon(points, color, Stroke::NONE));
}

pub fn color32([r, g, b]: [u8; 3]) -> Color32 {
    Color32::from_rgb(r, g, b)
}

/// 눈금자에 그릴 마커 하나(화면 프레임).
#[derive(Clone, Debug, PartialEq)]
pub struct RulerMarker {
    pub id: MarkerId,
    pub at: i64,
    /// 길이(프레임). 0이면 점 마커.
    pub len: i64,
    pub name: String,
    pub color: Color32,
    /// 기본 색이면 그 색(레이블 메뉴의 ✓). 사용자 지정 색이면 `None`.
    pub label: Option<Label>,
}

/// 마커 메뉴에서 고른 것.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarkerAction {
    /// 마커 편집… 대화상자를 연다.
    Edit,
    /// 레이블 색을 바꾼다.
    Color(Label),
    Delete,
}

/// 레이블 ▸ 16가지 색(지금 색에 ✓). 고른 색을 돌려준다.
pub fn label_menu(ui: &mut Ui, current: Option<Label>) -> Option<Label> {
    let mut chosen = None;
    ui.menu_button(t!("레이블"), |ui| {
        crate::theme::menu_style(ui.style_mut());
        for label in Label::ALL {
            if ui
                .selectable_label(current == Some(label), crate::theme::label_name(label))
                .clicked()
            {
                chosen = Some(label);
                ui.close();
            }
        }
    });
    chosen
}

/// 마커 한 개의 메뉴(모니터 눈금자, 마커 패널): 레이블 ▸, 마커 편집…, 마커 삭제.
pub fn owned_menu(ui: &mut Ui, current: Option<Label>) -> Option<MarkerAction> {
    crate::theme::menu_style(ui.style_mut());
    let mut action = label_menu(ui, current).map(MarkerAction::Color);
    if action.is_some() {
        ui.close();
    }
    if ui.button(t!("마커 편집…")).clicked() {
        action = Some(MarkerAction::Edit);
        ui.close();
    }
    if ui.button(t!("마커 삭제")).clicked() {
        action = Some(MarkerAction::Delete);
        ui.close();
    }
    action
}
