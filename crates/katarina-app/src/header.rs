//! 상단 바(높이 38). FilmCraft(`crates/ui-egui/src/header.rs`)와 같은 배치다.
//!
//! 왼쪽에 홈과 가져오기·편집·내보내기 모드 탭, 가운데에 프로젝트 이름, 오른쪽에 작업 영역
//! 이름과 빠른 단추. macOS에서는 메뉴가 시스템 메뉴 막대에 있고, 다른 운영체제에서는 모드
//! 탭 뒤에 창 안 메뉴 막대를 둔다. macOS에서는 상단 바가 제목 표시줄 자리까지 올라간다.

use eframe::egui::{self, Color32, Rect, Sense, Stroke, Ui, pos2, vec2};

use crate::icons::{self, Icon};
use crate::menu::{self, Command};
use crate::theme;

pub const HEIGHT: f32 = 38.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Import,
    Edit,
    Export,
}

pub enum Event {
    Mode(Mode),
    Command(Command),
    /// 빠른 내보내기 단추를 눌렀다(창을 띄울 자리: 단추 아래).
    QuickExport(egui::Pos2),
}

pub struct Header<'a> {
    pub mode: Mode,
    pub title: &'a str,
    /// macOS: 창 단추(신호등) 자리를 비우고, 메뉴는 시스템 메뉴 막대에 있다.
    pub integrated_titlebar: bool,
    pub menu: menu::MenuState<'a>,
}

impl Header<'_> {
    pub fn show(&self, ui: &mut Ui, rect: Rect) -> Vec<Event> {
        let mut events = Vec::new();
        let p = ui.painter().clone();
        p.rect_filled(rect, 0.0, theme::HEADER_BG);
        p.line_segment(
            [rect.left_bottom(), rect.right_bottom()],
            Stroke::new(1.0, Color32::BLACK),
        );

        // 빈 곳을 끌면 창이 움직이고, 두 번 누르면 최대화한다.
        let drag = ui.interact(rect, egui::Id::unique("header-drag"), Sense::click_and_drag());
        if drag.drag_started_by(egui::PointerButton::Primary) {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }
        if drag.double_clicked() {
            let maximized = ui.ctx().input(|i| i.viewport().maximized.unwrap_or(false));
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
        }

        // 홈: 가져오기 화면으로 간다.
        let mut x = rect.min.x + if self.integrated_titlebar { 104.0 } else { 14.0 };
        let home = icons::square(pos2(x + 10.0, rect.center().y), 26.0);
        let response = ui
            .interact(home, egui::Id::unique("header-home"), Sense::click())
            .on_hover_text("홈");
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "홈"));
        if response.hovered() {
            p.rect_filled(home, 4.0, theme::HOVER);
        }
        icons::paint(
            &p,
            home.shrink(5.0),
            Icon::Home,
            if response.hovered() {
                theme::TEXT
            } else {
                theme::TEXT_DIM
            },
        );
        if response.clicked() {
            events.push(Event::Mode(Mode::Import));
        }
        x = home.max.x + 16.0;

        // 모드 탭(14). 지금 모드는 밝은 글자 아래에 2 굵기의 밑줄.
        for (mode, label) in [
            (Mode::Import, "가져오기"),
            (Mode::Edit, "편집"),
            (Mode::Export, "내보내기"),
        ] {
            let active = self.mode == mode;
            let galley = p.layout_no_wrap(label.to_string(), theme::ui(14.0), theme::TAB_TEXT);
            let width = galley.size().x;
            let hit = Rect::from_min_size(
                pos2(x - 6.0, rect.min.y + 6.0),
                vec2(width + 12.0, rect.height() - 12.0),
            );
            let response = ui
                .interact(hit, egui::Id::unique(("header-mode", label)), Sense::click())
                .on_hover_text(label);
            response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, active, label));
            let color = if active || response.hovered() {
                theme::TAB_TEXT_ACTIVE
            } else {
                theme::TAB_TEXT
            };
            p.galley_with_override_text_color(pos2(x, rect.center().y - galley.size().y / 2.0), galley, color);
            if active {
                p.line_segment(
                    [pos2(x, rect.min.y + 29.0), pos2(x + width, rect.min.y + 29.0)],
                    Stroke::new(2.0, theme::TAB_TEXT_ACTIVE),
                );
            }
            if response.clicked() {
                events.push(Event::Mode(mode));
            }
            x += width + 24.0;
        }

        // 창 안 메뉴 막대(macOS가 아닌 운영체제).
        let mut left_end = x;
        if !self.integrated_titlebar {
            let menu_rect = Rect::from_min_max(pos2(x + 6.0, rect.min.y + 7.0), pos2(x + 520.0, rect.max.y - 7.0));
            let mut row = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(menu_rect)
                    .layout(egui::Layout::left_to_right(egui::Align::Center)),
            );
            row.style_mut().visuals.widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
            row.style_mut().visuals.widgets.inactive.bg_stroke = Stroke::NONE;
            row.style_mut().visuals.override_text_color = Some(theme::TEXT_DIM);
            if let Some(command) = menu::menu_bar(&mut row, &self.menu) {
                events.push(Event::Command(command));
            }
            left_end = row.min_rect().max.x;
        }

        // 오른쪽: 전체 화면, 작업 영역 단추, 작업 영역 이름.
        let mut rx = rect.max.x - 14.0;
        let mut button = |ui: &mut Ui, icon: Icon, id: &str, tip: &str| -> egui::Response {
            let r = icons::square(pos2(rx - 14.0, rect.center().y), 28.0);
            rx -= 38.0;
            let response = ui
                .interact(r, egui::Id::unique(("header", id)), Sense::click())
                .on_hover_text(tip);
            response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tip));
            if response.hovered() {
                ui.painter().rect_filled(r, 4.0, theme::HOVER);
            }
            icons::paint(
                ui.painter(),
                r.shrink(6.0),
                icon,
                if response.hovered() {
                    theme::TEXT
                } else {
                    theme::TEXT_DIM
                },
            );
            response
        };
        if button(ui, Icon::Fullscreen, "fullscreen", "전체 화면").clicked() {
            let fullscreen = ui.ctx().input(|i| i.viewport().fullscreen.unwrap_or(false));
            ui.ctx()
                .send_viewport_cmd(egui::ViewportCommand::Fullscreen(!fullscreen));
        }
        let workspaces = button(ui, Icon::Workspaces, "workspaces", "작업 영역");
        // 빠른 내보내기(FilmCraft와 같이 작업 영역 단추 왼쪽).
        let quick = button(ui, Icon::Export, "quick-export", "빠른 내보내기");
        if quick.clicked() {
            events.push(Event::QuickExport(pos2(
                (quick.rect.right() - 340.0).max(rect.left() + 8.0),
                rect.max.y + 4.0,
            )));
        }
        let current = [Command::WorkspaceColor, Command::WorkspaceCaptions]
            .into_iter()
            .find(|c| (self.menu.checked)(*c))
            .unwrap_or(Command::WorkspaceEditing);
        let name = p.layout_no_wrap(current.label(), theme::ui(11.0), theme::TEXT_DIM);
        let name_rect = Rect::from_min_size(
            pos2(rx - name.size().x + 10.0, rect.center().y - 10.0),
            vec2(name.size().x + 8.0, 20.0),
        );
        let name_response = ui.interact(name_rect, egui::Id::unique("header-workspace-name"), Sense::click());
        p.galley_with_override_text_color(
            pos2(name_rect.min.x + 4.0, rect.center().y - name.size().y / 2.0),
            name,
            if name_response.hovered() {
                theme::TEXT
            } else {
                theme::TEXT_DIM
            },
        );

        // 가운데: 프로젝트 이름. 메뉴와 오른쪽 단추 사이에 들어갈 만큼만 쓴다.
        let (left, right) = (left_end + 12.0, name_rect.min.x - 12.0);
        if right > left + 40.0 {
            let mut job = egui::text::LayoutJob::simple_singleline(
                self.title.to_string(),
                theme::ui(14.0),
                theme::TAB_TEXT_ACTIVE,
            );
            job.wrap.max_width = right - left;
            job.wrap.max_rows = 1;
            let galley = p.layout_job(job);
            let half = galley.size().x / 2.0;
            let center = if rect.center().x - half >= left && rect.center().x + half <= right {
                rect.center().x
            } else {
                (left + right) / 2.0
            };
            p.with_clip_rect(Rect::from_min_max(pos2(left, rect.min.y), pos2(right, rect.max.y)))
                .galley(
                    pos2(center - half, rect.center().y - galley.size().y / 2.0),
                    galley,
                    theme::TAB_TEXT_ACTIVE,
                );
        }

        // 작업 영역 메뉴.
        let popup = egui::Id::unique("workspaces-popup");
        if workspaces.clicked() || name_response.clicked() {
            ui.ctx().data_mut(|d| d.insert_temp(popup, true));
        }
        if ui.ctx().data(|d| d.get_temp::<bool>(popup).unwrap_or(false)) {
            let area = egui::Area::new(popup.with("area"))
                .order(egui::Order::Foreground)
                .fixed_pos(pos2(name_rect.min.x, rect.max.y + 4.0))
                .show(ui.ctx(), |ui| {
                    egui::Frame::popup(ui.style()).show(ui, |ui| {
                        ui.with_layout(egui::Layout::top_down_justified(egui::Align::Min), |ui| {
                            ui.set_min_width(220.0);
                            for workspace in [
                                Command::WorkspaceEditing,
                                Command::WorkspaceColor,
                                Command::WorkspaceCaptions,
                            ] {
                                if ui.selectable_label(workspace == current, workspace.label()).clicked() {
                                    events.push(Event::Command(workspace));
                                    ui.ctx().data_mut(|d| d.insert_temp(popup, false));
                                }
                            }
                            ui.separator();
                            if ui.button(Command::ResetWorkspace.label()).clicked() {
                                events.push(Event::Command(Command::ResetWorkspace));
                                ui.ctx().data_mut(|d| d.insert_temp(popup, false));
                            }
                        });
                    });
                });
            if area.response.clicked_elsewhere() && !(workspaces.clicked() || name_response.clicked()) {
                ui.ctx().data_mut(|d| d.insert_temp(popup, false));
            }
        }
        events
    }
}
