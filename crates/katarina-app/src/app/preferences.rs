//! 설정 창(FilmCraft `crates/ui-egui/src/panels/settings.rs`의 "Preferences" 창과 같은 배치). macOS는
//! Katarina ▸ 설정, 그 밖에서는 편집 ▸ 설정에서 연다(⌘,). 위에 제목 줄, 왼쪽에 쪽 목록, 오른쪽에 그 쪽의
//! 항목, 아래에 재설정… · 취소 · 확인이 있다. 고친 값은 사본에 두었다가 확인을 누르면 설정 파일에 남기고
//! 자동 저장 작업 스레드에 알린다. 취소와 Esc는 버린다.
//!
//! 지금은 자동 저장 쪽만 있다. 쪽을 더하려면 [`PrefsPage`]와 [`crate::menu::SETTINGS`]에 넣고,
//! `auto_save_page`처럼 그 쪽을 그리는 함수를 더한다.

use eframe::egui::{self, Align, Align2, CornerRadius, Layout, Rect, RichText, Sense, Stroke, Ui, vec2};

use super::KatarinaApp;
use super::recovery::{modal_frame, pill};
use crate::menu::PrefsPage;
use crate::prefs::AutoSavePrefs;
use crate::theme;

/// 창 너비, 쪽 목록 너비와 줄 높이, 항목 이름 칸 너비(FilmCraft와 같다).
const W: f32 = 900.0;
const BODY_H: f32 = 600.0;
const LIST_W: f32 = 216.0;
const ROW_H: f32 = 24.6;
const LABEL_W: f32 = 250.0;

/// 열려 있는 설정 창: 보는 쪽과 고치는 중인 값.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct PrefsDraft {
    page: PrefsPage,
    auto_save: AutoSavePrefs,
}

/// 아래 단추.
enum Done {
    Ok,
    Cancel,
}

impl KatarinaApp {
    pub(super) fn open_preferences(&mut self, page: PrefsPage) {
        self.preferences = Some(PrefsDraft {
            page,
            auto_save: self.prefs.auto_save.clone(),
        });
    }

    pub(super) fn preferences_window(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.preferences.clone() else {
            return;
        };
        let status = self.auto_save_status();
        // 작은 창에서도 아래 단추가 보이게 쪽 높이를 줄인다.
        let body_h = (ctx.content_rect().height() - 140.0).clamp(240.0, BODY_H);
        let mut done = None;
        let modal = egui::Modal::new(egui::Id::unique("preferences-modal"))
            .frame(modal_frame())
            .show(ctx, |ui| {
                ui.set_width(W);
                // 제목 줄(프리미어처럼 창 이름은 "설정").
                let (bar, _) = ui.allocate_exact_size(vec2(W, 30.0), Sense::hover());
                ui.painter().rect_filled(
                    bar,
                    CornerRadius {
                        nw: 10,
                        ne: 10,
                        sw: 0,
                        se: 0,
                    },
                    theme::HEADER_BG,
                );
                ui.painter().text(
                    bar.center(),
                    Align2::CENTER_CENTER,
                    "설정",
                    theme::semibold(13.0),
                    theme::TEXT_DIM,
                );
                ui.add_space(14.0);
                ui.horizontal_top(|ui| {
                    ui.add_space(20.0);
                    page_list(ui, &mut draft.page, body_h);
                    ui.add_space(20.0);
                    ui.vertical(|ui| {
                        ui.set_width(W - LIST_W - 60.0);
                        ui.set_height(body_h);
                        egui::ScrollArea::vertical()
                            .id_salt(("preferences-page", draft.page))
                            .auto_shrink([false, false])
                            .max_height(body_h)
                            .show(ui, |ui| {
                                ui.spacing_mut().item_spacing.y = 6.0;
                                match draft.page {
                                    PrefsPage::AutoSave => auto_save_page(ui, &mut draft.auto_save, &status),
                                }
                            });
                    });
                });
                ui.add_space(14.0);
                ui.horizontal(|ui| {
                    ui.add_space(20.0);
                    // 이 쪽을 기본값으로(확인을 눌러야 남는다).
                    if pill(ui, "재설정…", false) {
                        match draft.page {
                            PrefsPage::AutoSave => draft.auto_save = AutoSavePrefs::default(),
                        }
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.add_space(20.0);
                        if pill(ui, "확인", true) {
                            done = Some(Done::Ok);
                        }
                        if pill(ui, "취소", false) {
                            done = Some(Done::Cancel);
                        }
                    });
                });
                ui.add_space(14.0);
            });
        // 창 밖을 누르거나 Esc를 누르면 닫는다(끄는 중이 아니면).
        if done.is_none() && modal.should_close() && !ctx.input(|i| i.pointer.any_down()) {
            done = Some(Done::Cancel);
        }
        match done {
            Some(Done::Ok) => {
                self.preferences = None;
                self.apply_preferences(draft);
            }
            Some(Done::Cancel) => self.preferences = None,
            None => self.preferences = Some(draft),
        }
    }

    /// 확인: 설정 파일에 남기고 작업 스레드에 알린다.
    fn apply_preferences(&mut self, draft: PrefsDraft) {
        let mut auto_save = draft.auto_save;
        auto_save.clamp();
        if auto_save == self.prefs.auto_save {
            return;
        }
        self.prefs.auto_save = auto_save;
        self.save_prefs();
        if let Some(p) = &self.persistence {
            p.set_prefs(self.prefs.auto_save.clone());
        }
    }
}

/// 왼쪽의 쪽 목록.
fn page_list(ui: &mut Ui, page: &mut PrefsPage, height: f32) {
    let (list, _) = ui.allocate_exact_size(vec2(LIST_W, height), Sense::hover());
    ui.painter().rect(
        list,
        2.0,
        theme::FIELD_BG,
        Stroke::new(1.0, theme::SEPARATOR),
        egui::StrokeKind::Inside,
    );
    for (i, p) in PrefsPage::ALL.into_iter().enumerate() {
        let row = Rect::from_min_size(list.min + vec2(1.0, 1.0 + i as f32 * ROW_H), vec2(LIST_W - 2.0, ROW_H));
        let r = ui.interact(row, egui::Id::unique(("preferences-page-row", p)), Sense::click());
        let chosen = *page == p;
        r.widget_info(|| egui::WidgetInfo::selected(egui::Role::ListItem, true, chosen, p.title()));
        if chosen {
            ui.painter().rect_filled(row, 0.0, theme::ROW_ALT);
        } else if r.hovered() {
            ui.painter().rect_filled(row, 0.0, theme::HOVER.gamma_multiply(0.6));
        }
        ui.painter().text(
            row.left_center() + vec2(8.0, 0.0),
            Align2::LEFT_CENTER,
            p.title(),
            theme::ui(12.5),
            if chosen { theme::TEXT } else { theme::TEXT_DIM },
        );
        if r.clicked() {
            *page = p;
        }
    }
}

/// 설정 ▸ 자동 저장(FilmCraft 설정 스키마의 `autoSave` 범주와 같은 항목과 순서).
fn auto_save_page(ui: &mut Ui, a: &mut AutoSavePrefs, status: &[String]) {
    group(ui, "로컬 프로젝트", |ui| {
        check(ui, &mut a.enabled, "프로젝트 자동 저장", false, true);
        let on = a.enabled;
        number(
            ui,
            &mut a.interval_minutes,
            AutoSavePrefs::INTERVAL,
            "자동 저장 간격",
            "분",
            on,
        );
        number(
            ui,
            &mut a.max_versions,
            AutoSavePrefs::VERSIONS,
            "최대 프로젝트 버전 수",
            "",
            on,
        );
        check(
            ui,
            &mut a.save_current_project,
            "자동 저장 시 현재 프로젝트도 저장",
            true,
            on,
        );
    });
    group(ui, "충돌 복구", |ui| {
        check(
            ui,
            &mut a.recovery_journal,
            "저장 안 된 변경 사항의 복구본 유지",
            false,
            true,
        );
        number(
            ui,
            &mut a.recovery_interval_seconds,
            AutoSavePrefs::RECOVERY_INTERVAL,
            "최소 업데이트 간격",
            "초",
            a.recovery_journal,
        );
        note(
            ui,
            "변경 사항은 편집 직후 백그라운드에서 복사됩니다. Katarina가 비정상 종료되면 다음 실행 시 복구할 수 \
             있습니다.",
        );
        for line in status {
            note(ui, line);
        }
    });
}

/// 프리미어의 묶음 상자: 1px 둥근 테두리, 제목은 위 테두리에 걸친다.
fn group(ui: &mut Ui, title: &str, add: impl FnOnce(&mut Ui)) {
    ui.add_space(10.0);
    let r = egui::Frame::new()
        .stroke(Stroke::new(1.0, theme::FIELD_BORDER))
        .corner_radius(CornerRadius::same(4))
        .inner_margin(egui::Margin {
            left: 14,
            right: 14,
            top: 16,
            bottom: 10,
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 8.0;
            add(ui);
        });
    let rect = r.response.rect;
    let galley = ui
        .painter()
        .layout_no_wrap(title.to_string(), theme::ui(12.0), theme::TEXT_DIM);
    let at = rect.left_top() + vec2(12.0, -galley.size().y / 2.0);
    ui.painter().rect_filled(
        Rect::from_min_size(at - vec2(4.0, 0.0), galley.size() + vec2(8.0, 0.0)),
        0.0,
        theme::PANEL_BG,
    );
    ui.painter().galley(at, galley, theme::TEXT_DIM);
    ui.add_space(4.0);
}

/// 켜고 끄는 항목. `indent`면 앞 항목 아래에 들여 쓴다.
fn check(ui: &mut Ui, value: &mut bool, label: &str, indent: bool, enabled: bool) {
    ui.add_enabled_ui(enabled, |ui| {
        ui.horizontal(|ui| {
            if indent {
                ui.add_space(22.0);
            }
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
            ui.checkbox(value, RichText::new(label).size(12.5));
        });
    });
}

/// 정수 항목: 오른쪽 맞춤 이름 칸, 값, 단위. 앞 항목 아래에 들여 쓴다.
fn number(ui: &mut Ui, value: &mut u32, range: std::ops::RangeInclusive<u32>, label: &str, unit: &str, enabled: bool) {
    ui.add_enabled_ui(enabled, |ui| {
        ui.horizontal(|ui| {
            ui.add_space(22.0);
            let w = LABEL_W.min(ui.available_width() * 0.45);
            ui.allocate_ui_with_layout(vec2(w, 24.0), Layout::right_to_left(Align::Center), |ui| {
                ui.add(egui::Label::new(RichText::new(format!("{label}:")).size(12.5)).wrap());
            });
            let r = ui.add_sized(vec2(84.0, 24.0), egui::DragValue::new(value).range(range).speed(0.2));
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::SpinButton, enabled, label));
            if !unit.is_empty() {
                ui.label(RichText::new(unit).size(12.5));
            }
        });
    });
}

fn note(ui: &mut Ui, text: &str) {
    ui.add(egui::Label::new(RichText::new(text).size(11.5).color(theme::TEXT_DIM)).wrap());
}
