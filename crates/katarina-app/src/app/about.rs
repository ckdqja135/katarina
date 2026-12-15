//! 도움말 ▸ Katarina 정보(FilmCraft `crates/ui-egui/src/panels/dialogs.rs`의 `about`·`about_tab`, MIT/Apache-2.0).
//!
//! 탭 둘: 정보(이름, 버전과 릴리스 빌드의 커밋, 한 줄 설명, 소스 코드와 문제 신고 링크)와 오픈 소스(앱에 함께 들어간
//! FFmpeg와 그 라이브러리, 글꼴의 라이선스, 라이선스 폴더). FilmCraft의 기여자·모델 탭 대신 오픈 소스 탭을 둔다.

use std::path::PathBuf;

use eframe::egui::{self, RichText};
use katarina_i18n::{t, tf};

use super::{ISSUES_PAGE, KatarinaApp};
use crate::theme;

/// 소스 코드가 있는 곳.
const SOURCE_PAGE: &str = "https://github.com/ckdqja135/katarina";
/// 릴리스마다 FFmpeg와 x264의 소스가 함께 올라가는 곳.
const RELEASES_PAGE: &str = "https://github.com/ckdqja135/katarina/releases";

/// 정보 창의 탭.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Tab {
    Info,
    OpenSource,
}

/// 앱에 함께 들어간 것과 그 라이선스.
const COMPONENTS: [(&str, &str); 8] = [
    ("FFmpeg", "GNU GPL 2.0+"),
    ("x264", "GNU GPL 2.0+"),
    ("LAME", "GNU LGPL 2.0+"),
    ("dav1d", "BSD 2-Clause"),
    ("zlib", "zlib"),
    ("Inter", "SIL Open Font License 1.1"),
    ("JetBrains Mono", "SIL Open Font License 1.1"),
    ("Noto Serif", "SIL Open Font License 1.1"),
];

/// 앱에 함께 들어간 라이선스 전문 폴더: Windows는 실행 파일 옆 `licenses`, macOS 앱은 `Contents/Resources/licenses`.
/// 직접 빌드한 앱에는 없다.
fn licenses_folder() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    [dir.join("licenses"), dir.join("../Resources/licenses")]
        .into_iter()
        .find(|d| d.is_dir())
}

impl KatarinaApp {
    pub(super) fn open_about(&mut self) {
        self.about = Some(Tab::Info);
    }

    pub(super) fn about_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut tab) = self.about else {
            return;
        };
        let mut close = false;
        let mut reveal = None;
        let modal = egui::Modal::new(egui::Id::unique("about"))
            .frame(egui::Frame::popup(&ctx.global_style()).inner_margin(egui::Margin::same(18)))
            .show(ctx, |ui| {
                ui.set_width(400.0);
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut tab, Tab::Info, t!("정보"));
                    ui.selectable_value(&mut tab, Tab::OpenSource, t!("오픈 소스"));
                });
                ui.separator();
                match tab {
                    Tab::Info => {
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new("Katarina")
                                .font(theme::semibold(20.0))
                                .color(theme::text()),
                        );
                        let mut version = tf!("버전 {version}", version = env!("CARGO_PKG_VERSION"));
                        if let Some(commit) = crate::update::build_commit() {
                            version.push_str(&format!(" ({})", &commit[..commit.len().min(7)]));
                        }
                        ui.label(RichText::new(version).color(theme::text_dim()));
                        ui.add_space(4.0);
                        ui.label(t!("Rust로 만든 비선형 영상 편집기입니다."));
                        ui.add_space(10.0);
                        ui.hyperlink_to(t!("GitHub의 소스 코드"), SOURCE_PAGE);
                        ui.hyperlink_to(t!("문제 신고"), ISSUES_PAGE);
                    }
                    Tab::OpenSource => {
                        ui.label(t!("Katarina에는 다음 오픈 소스가 함께 들어 있습니다."));
                        ui.add_space(6.0);
                        egui::Grid::new("about-components")
                            .num_columns(2)
                            .spacing([16.0, 4.0])
                            .show(ui, |ui| {
                                for (name, license) in COMPONENTS {
                                    ui.label(RichText::new(name).color(theme::text()));
                                    ui.label(RichText::new(license).color(theme::text_dim()));
                                    ui.end_row();
                                }
                            });
                        ui.add_space(6.0);
                        ui.label(
                            RichText::new(t!("FFmpeg와 x264의 소스 코드는 릴리스마다 함께 올라가 있습니다."))
                                .size(11.5)
                                .color(theme::text_dim()),
                        );
                        ui.hyperlink_to(t!("릴리스 페이지"), RELEASES_PAGE);
                        ui.add_space(6.0);
                        let folder = licenses_folder();
                        if ui
                            .add_enabled(folder.is_some(), egui::Button::new(t!("라이선스 폴더 보기")))
                            .on_disabled_hover_text(t!("직접 빌드한 앱에는 라이선스 폴더가 없습니다."))
                            .clicked()
                        {
                            reveal = folder;
                        }
                    }
                }
                ui.add_space(10.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    close |= ui.button(t!("닫기")).clicked();
                });
            });
        if let Some(folder) = reveal {
            super::project_panel::reveal(&folder);
        }
        self.about = (!close && !modal.should_close()).then_some(tab);
    }
}
