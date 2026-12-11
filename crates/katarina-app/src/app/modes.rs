//! 가져오기(홈) 화면. 배치는 FilmCraft의 같은 화면(`crates/ui-egui/src/panels/import_mode.rs`)을 따른다.

use eframe::egui::{self, Align2, Color32, Rect, Sense, Ui, pos2, vec2};
use katarina_i18n::t;

use super::{Action, KatarinaApp};
use crate::icons::{self, Icon};
use crate::menu::Command;
use crate::theme;

impl KatarinaApp {
    /// 가져오기 화면: 제목, 안내, 큰 카드.
    pub(super) fn import_page(&self, ui: &mut Ui, rect: Rect, actions: &mut Vec<Action>) {
        let painter = ui.painter().clone();
        painter.rect_filled(rect, 0.0, theme::panel_bg());
        painter.text(
            rect.min + vec2(24.0, 30.0),
            Align2::LEFT_CENTER,
            t!("가져오기"),
            theme::semibold(22.0),
            theme::text(),
        );
        painter.text(
            rect.min + vec2(24.0, 58.0),
            Align2::LEFT_CENTER,
            t!("프로젝트에 미디어를 추가합니다. 아래에서 소스를 선택하세요."),
            theme::ui(13.0),
            theme::text_dim(),
        );
        let card = Rect::from_min_size(rect.min + vec2(24.0, 90.0), vec2(260.0, 150.0));
        let response = ui.interact(card, egui::Id::unique("import-browse"), Sense::click());
        let enabled = self.can_import();
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, t!("파일 찾아보기…")));
        painter.rect_filled(
            card,
            8.0,
            if response.hovered() && enabled {
                theme::hover()
            } else {
                Color32::from_rgb(0x26, 0x26, 0x26)
            },
        );
        icons::paint(
            &painter,
            Rect::from_min_size(card.min + vec2(16.0, 18.0), vec2(56.0, 56.0)),
            Icon::Folder,
            Color32::from_rgb(140, 150, 255),
        );
        painter.text(
            card.min + vec2(16.0, 110.0),
            Align2::LEFT_CENTER,
            t!("파일 찾아보기…"),
            theme::semibold(14.0),
            theme::text(),
        );
        painter.text(
            card.min + vec2(16.0, 132.0),
            Align2::LEFT_CENTER,
            t!("디스크의 동영상, 오디오, 스틸 이미지"),
            theme::ui(11.5),
            theme::text_dim(),
        );
        if response.clicked() && enabled {
            actions.push(Action::Command(Command::Import));
        }

        // 최근 항목: 최근에 열거나 저장한 프로젝트 6개. 누르면 연다(바꾼 내용이 있으면 먼저 묻는다).
        let recent = self.recent_projects();
        if recent.is_empty() {
            return;
        }
        let top = card.bottom() + 36.0;
        painter.text(
            pos2(rect.left() + 24.0, top),
            Align2::LEFT_CENTER,
            t!("최근 항목"),
            theme::semibold(15.0),
            theme::text(),
        );
        let width = (rect.width() - 32.0).min(560.0);
        for (n, path) in recent.iter().take(6).enumerate() {
            let row = Rect::from_min_size(
                pos2(rect.left() + 16.0, top + 16.0 + n as f32 * 28.0),
                vec2(width, 28.0),
            );
            let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            let response = ui
                .interact(row, egui::Id::unique(("recent-project", n)), Sense::click())
                .on_hover_text(path.display().to_string());
            response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Link, true, &name));
            if response.hovered() {
                painter.rect_filled(row, 4.0, theme::hover());
            }
            icons::paint(
                &painter,
                Rect::from_center_size(pos2(row.left() + 16.0, row.center().y), vec2(14.0, 14.0)),
                Icon::Sequence,
                theme::text_dim(),
            );
            let galley = painter.layout_no_wrap(name, theme::ui(13.0), theme::text());
            let name_width = galley.size().x;
            painter.galley(
                pos2(row.left() + 32.0, row.center().y - galley.size().y / 2.0),
                galley,
                theme::text(),
            );
            let folder = path.parent().map(|p| p.display().to_string()).unwrap_or_default();
            painter.with_clip_rect(row).text(
                pos2(row.left() + 32.0 + name_width + 12.0, row.center().y),
                Align2::LEFT_CENTER,
                folder,
                theme::ui(11.5),
                theme::text_dim(),
            );
            if response.clicked() {
                actions.push(Action::Command(Command::OpenRecent(n)));
            }
        }
    }
}
