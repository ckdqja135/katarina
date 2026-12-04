//! 가져오기·내보내기 모드 화면. 배치는 FilmCraft의 같은 화면
//! (`crates/ui-egui/src/panels/import_mode.rs`, `export_mode.rs`)을 따른다.

use std::path::Path;

use eframe::egui::{self, Align2, Color32, Rect, RichText, Sense, Stroke, Ui, pos2, vec2};
use katarina_export::{ExportJob, ExportStatus};

use super::{Action, KatarinaApp, suggested_name};
use crate::icons::{self, Icon};
use crate::menu::Command;
use crate::text::{self, smpte};
use crate::theme;

impl KatarinaApp {
    /// 가져오기 화면: 제목, 안내, 큰 카드.
    pub(super) fn import_page(&self, ui: &mut Ui, rect: Rect, actions: &mut Vec<Action>) {
        let painter = ui.painter().clone();
        painter.rect_filled(rect, 0.0, theme::PANEL_BG);
        painter.text(
            rect.min + vec2(24.0, 30.0),
            Align2::LEFT_CENTER,
            "가져오기",
            theme::semibold(22.0),
            theme::TEXT,
        );
        painter.text(
            rect.min + vec2(24.0, 58.0),
            Align2::LEFT_CENTER,
            "프로젝트에 미디어를 추가합니다. 아래에서 소스를 선택하세요.",
            theme::ui(13.0),
            theme::TEXT_DIM,
        );
        let card = Rect::from_min_size(rect.min + vec2(24.0, 90.0), vec2(260.0, 150.0));
        let response = ui.interact(card, egui::Id::unique("import-browse"), Sense::click());
        let enabled = self.can_import();
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, "파일 찾아보기…"));
        painter.rect_filled(
            card,
            8.0,
            if response.hovered() && enabled {
                theme::HOVER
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
            "파일 찾아보기…",
            theme::semibold(14.0),
            theme::TEXT,
        );
        painter.text(
            card.min + vec2(16.0, 132.0),
            Align2::LEFT_CENTER,
            "디스크의 동영상(MP4)",
            theme::ui(11.5),
            theme::TEXT_DIM,
        );
        if response.clicked() && enabled {
            actions.push(Action::Command(Command::Import));
        }
    }

    /// 내보내기 화면: 왼쪽 대상, 가운데 미디어 파일 설정, 오른쪽 미리보기와 요약, 내보내기 단추.
    pub(super) fn export_page(&self, ui: &mut Ui, rect: Rect, actions: &mut Vec<Action>) {
        let painter = ui.painter().clone();
        painter.rect_filled(rect, 0.0, theme::APP_BG);
        let left = Rect::from_min_max(rect.min, pos2(rect.min.x + 220.0, rect.max.y));
        let right_width = (rect.width() * 0.38).clamp(320.0, 560.0);
        let right = Rect::from_min_max(pos2(rect.max.x - right_width, rect.min.y), rect.max);
        let middle = Rect::from_min_max(pos2(left.max.x + 2.0, rect.min.y), pos2(right.min.x - 2.0, rect.max.y));
        for r in [left, middle, right] {
            painter.rect_filled(r, 0.0, theme::PANEL_BG);
        }

        // 왼쪽: 대상.
        painter.text(
            left.min + vec2(16.0, 24.0),
            Align2::LEFT_CENTER,
            "대상",
            theme::semibold(13.0),
            theme::TEXT,
        );
        let item = Rect::from_min_size(left.min + vec2(8.0, 42.0), vec2(left.width() - 16.0, 30.0));
        painter.rect_filled(item, 4.0, theme::ROW_SELECTED);
        painter.rect_filled(
            Rect::from_min_size(item.min, vec2(3.0, item.height())),
            0.0,
            theme::ACCENT,
        );
        painter.text(
            item.min + vec2(14.0, 15.0),
            Align2::LEFT_CENTER,
            "미디어 파일",
            theme::ui(12.5),
            theme::TEXT,
        );

        // 가운데: 미디어 파일 설정.
        let plan = self.project.render_plan();
        let asset = self.project.assets().first();
        let mut column = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(middle.shrink2(vec2(20.0, 16.0)))
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        column.label(
            RichText::new("미디어 파일")
                .font(theme::semibold(15.0))
                .color(theme::TEXT),
        );
        column.add_space(10.0);
        let row = |ui: &mut Ui, name: &str, value: String| {
            ui.horizontal(|ui| {
                super::panels::cell(ui, 110.0, RichText::new(name).color(theme::TEXT_DIM));
                ui.add(egui::Label::new(RichText::new(value).color(theme::TEXT)).truncate());
            });
        };
        match asset {
            Some(asset) => {
                let source = &asset.info.path;
                let folder = source.parent().unwrap_or(Path::new("."));
                let stem = source.file_stem().unwrap_or_default().to_string_lossy();
                row(&mut column, "파일 이름", suggested_name(folder, &stem));
                row(&mut column, "위치", folder.display().to_string());
            }
            None => {
                row(&mut column, "파일 이름", "—".into());
                row(&mut column, "위치", "—".into());
            }
        }
        row(&mut column, "형식", "H.264 (MP4)".into());
        column.add_space(8.0);
        column.label(RichText::new("비디오").font(theme::semibold(12.0)).color(theme::TEXT));
        if let Some(plan) = &plan {
            row(
                &mut column,
                "프레임 크기",
                format!("{} × {}", plan.output.width, plan.output.height),
            );
            row(&mut column, "프레임 속도", text::frame_rate(plan.output.frame_rate));
        }
        row(
            &mut column,
            "인코딩",
            format!(
                "H.264 · 품질 CRF {} · {}",
                self.services.export.crf, self.services.export.preset
            ),
        );
        column.add_space(8.0);
        column.label(RichText::new("오디오").font(theme::semibold(12.0)).color(theme::TEXT));
        row(
            &mut column,
            "코덱",
            format!("AAC · {} kbps", self.services.export.audio_bitrate_kbps),
        );

        // 오른쪽: 미리보기, 범위, 요약, 내보내기.
        let preview = Rect::from_min_size(
            right.min + vec2(16.0, 16.0),
            vec2(right.width() - 32.0, (right.width() - 32.0) * 9.0 / 16.0),
        );
        painter.rect_filled(preview, 0.0, theme::MONITOR_BG);
        if let Some(texture) = &self.texture {
            let image = texture.resolution_vec2();
            let scale = (preview.width() / image.x).min(preview.height() / image.y);
            painter.image(
                texture.id(),
                Rect::from_center_size(preview.center(), image * scale),
                Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                Color32::WHITE,
            );
        }
        let mut side = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(Rect::from_min_max(
                    pos2(right.min.x + 16.0, preview.max.y + 12.0),
                    right.max - vec2(16.0, 16.0),
                ))
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        row(&mut side, "범위", "전체 시퀀스".into());
        side.add_space(6.0);
        side.label(RichText::new("요약").font(theme::semibold(12.0)).color(theme::TEXT));
        match &plan {
            Some(plan) => {
                let rate = plan.output.frame_rate;
                row(&mut side, "지속 시간", smpte(plan.total_frames, rate));
                row(
                    &mut side,
                    "출력",
                    format!(
                        "{}×{}, {}, H.264 + AAC",
                        plan.output.width,
                        plan.output.height,
                        text::frame_rate(rate)
                    ),
                );
            }
            None => {
                side.label(RichText::new("내보낼 시퀀스가 없습니다.").color(theme::TEXT_DIM));
            }
        }
        side.add_space(12.0);
        match self.export.as_ref().map(ExportJob::status) {
            Some(ExportStatus::Running { progress }) => {
                side.add(egui::ProgressBar::new(progress).show_percentage().fill(theme::ACCENT));
                if side.button("취소").clicked() {
                    actions.push(Action::CancelExport);
                }
            }
            _ => {
                let button = egui::Button::new(RichText::new("내보내기").color(Color32::WHITE))
                    .fill(theme::ACCENT)
                    .stroke(Stroke::NONE)
                    .min_size(vec2(120.0, 30.0));
                if side.add_enabled(self.can_export(), button).clicked() {
                    actions.push(Action::StartExport);
                }
            }
        }
    }
}
