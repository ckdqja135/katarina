//! 프로그램 모니터 전체 화면: 창을 전체 화면으로 만들고 머리말·패널·상태 표시줄 없이 검은 바탕에
//! 시퀀스 그림(합성)과 자막만 그린다. 그동안 포커스는 프로그램 모니터에 있어 재생 같은 단축키가 시퀀스에 간다.
//!
//! Esc나 끝내기 단추를 누르거나 운영체제에서 전체 화면을 끝내면 원래대로 돌아온다. 들어가기 전에 이미 전체 화면이었으면
//! 전체 화면은 그대로 둔다. 포인터를 움직이면 2초 동안 포인터와 오른쪽 아래의 끝내기 단추가 보인다(유튜브처럼).
//!
//! ```text
//!  ┌────────────────────────────────────┐
//!  │███████████ 검은 바탕 ███████████████│
//!  │██  ┌──────────────────────────┐  ██│
//!  │██  │      시퀀스 그림 + 자막    │  ██│
//!  │██  └──────────────────────────┘  ██│
//!  │███████████████████████████████ [⤡] │ ← 포인터를 움직이면 2초 동안
//!  └────────────────────────────────────┘
//! ```

use eframe::egui::{self, Align2, Color32, CursorIcon, Id, Key, Modifiers, Rect, Sense, Ui, pos2, vec2};
use katarina_i18n::t;

use super::{Action, KatarinaApp};
use crate::dock::Panel;
use crate::icons::{self, Icon};
use crate::menu::Command;

/// 포인터를 멈춘 뒤 끝내기 단추와 포인터가 보이는 시간(초).
const CONTROLS_SECONDS: f64 = 2.0;

/// 프로그램 모니터 전체 화면의 상태(저장하지 않는다).
pub(super) struct Cinema {
    /// 들어가기 전에 창이 이미 전체 화면이었는지.
    was_fullscreen: bool,
    /// 창이 전체 화면인 것을 봤는지. 본 뒤에 전체 화면이 풀리면 운영체제에서 끝낸 것이다.
    seen: bool,
    /// 들어가기 전에 포커스를 가진 패널.
    focus: Option<Panel>,
    /// 포인터가 마지막으로 움직인 시각(초).
    moved: f64,
}

impl KatarinaApp {
    /// 프로그램 모니터 전체 화면인지.
    pub fn full_screen_program(&self) -> bool {
        self.cinema.is_some()
    }

    /// 프로그램 모니터 전체 화면을 켜거나 끈다.
    pub(super) fn toggle_full_screen_program(&mut self) {
        let ctx = self.ctx.clone();
        match self.cinema.take() {
            Some(cinema) => {
                ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(cinema.was_fullscreen));
                self.leave_cinema(cinema);
            }
            None => {
                let was_fullscreen = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
                self.cinema = Some(Cinema {
                    was_fullscreen,
                    seen: was_fullscreen,
                    focus: self.layout.focused(),
                    moved: ctx.input(|i| i.time),
                });
                self.layout.show_panel(Panel::Program);
                ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(true));
                // 표시 모드와 상관없이 합성으로 그리므로 멈춘 그림도 다시 올린다.
                self.shown = None;
            }
        }
    }

    fn leave_cinema(&mut self, cinema: Cinema) {
        if let Some(panel) = cinema.focus {
            self.layout.show_panel(panel);
        }
        self.shown = None;
    }

    /// 단축키보다 먼저: Esc는 (글 입력 중이어도) 전체 화면을 끝내고, 운영체제가 전체 화면을 끝냈으면 따라 끝낸다.
    pub(super) fn cinema_keys(&mut self, ctx: &egui::Context) {
        let Some(cinema) = &mut self.cinema else { return };
        match ctx.input(|i| i.viewport().fullscreen) {
            Some(true) => cinema.seen = true,
            Some(false) if cinema.seen => {
                if let Some(cinema) = self.cinema.take() {
                    self.leave_cinema(cinema);
                }
                return;
            }
            _ => {}
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            self.toggle_full_screen_program();
        }
    }

    /// 전체 화면: 검은 바탕에 시퀀스 그림과 자막, 포인터를 움직이면 끝내기 단추.
    pub(super) fn cinema_ui(&mut self, ui: &mut Ui, actions: &mut Vec<Action>) {
        let full = ui.max_rect();
        let painter = ui.painter().clone();
        painter.rect_filled(full, 0.0, Color32::BLACK);
        if let Some(sequence) = self.project.sequence() {
            let output = sequence.output();
            let size = vec2(output.width.max(1) as f32, output.height.max(1) as f32);
            let picture = Rect::from_center_size(
                full.center(),
                size * (full.width() / size.x).min(full.height() / size.y),
            );
            if let Some(texture) = &self.texture {
                painter.image(
                    texture.id(),
                    picture,
                    Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                    Color32::WHITE,
                );
            }
            crate::captions::paint(&painter.with_clip_rect(picture), picture, &self.shown_captions());
        }

        let now = ui.input(|i| i.time);
        let Some(cinema) = &mut self.cinema else { return };
        if ui.input(|i| i.pointer.delta() != egui::Vec2::ZERO) {
            cinema.moved = now;
        }
        let left = CONTROLS_SECONDS - (now - cinema.moved);
        if left <= 0.0 {
            ui.ctx().set_cursor_icon(CursorIcon::None);
            return;
        }
        ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(left));
        let exit = Rect::from_min_size(full.right_bottom() - vec2(24.0 + 40.0, 24.0 + 40.0), vec2(40.0, 40.0));
        let tip = t!("전체 화면 끝내기 (Esc)");
        let response = ui
            .interact(exit, Id::unique("cinema-exit"), Sense::click())
            .on_hover_text(tip);
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tip));
        let alpha = if response.hovered() { 200 } else { 140 };
        painter.rect_filled(exit, 6.0, Color32::from_black_alpha(alpha));
        icons::paint(
            &painter,
            Rect::from_center_size(exit.center(), vec2(22.0, 22.0)),
            Icon::ExitFullscreen,
            Color32::WHITE,
        );
        if response.clicked() {
            actions.push(Action::Command(Command::FullScreenProgram));
        }
        // 오른쪽 위에 끝내는 법을 잠깐 알린다(들어간 직후와 포인터를 움직일 때).
        painter.text(
            pos2(full.right() - 24.0, full.top() + 24.0),
            Align2::RIGHT_TOP,
            t!("Esc 키를 누르면 전체 화면을 끝냅니다"),
            crate::theme::ui(12.0),
            Color32::from_white_alpha(160),
        );
    }
}
