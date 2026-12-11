//! 파일 ▸ 새로 만들기의 합성 항목(FilmCraft `crates/ui-egui/src/panels/menu_dialogs.rs`의 `file.newColorMatte`·
//! `project.matteColor`): 조정 레이어·블랙 비디오·투명 비디오는 바로 만들고, 색상 매트는 색·이름·크기·길이를 묻는다.
//! 프로젝트 패널에서 색상 매트를 두 번 누르면 그 색을 바꾸는 창이 열린다.

use eframe::egui::{self, DragValue, Key, RichText};
use katarina_core::{
    AssetId, EditCommand, MAX_SYNTHETIC_SIZE, SYNTHETIC_DEFAULT_SECONDS, SYNTHETIC_MAX_SECONDS, Synthetic,
    TICKS_PER_SECOND, Tick,
};
use katarina_i18n::t;

use super::KatarinaApp;
use crate::theme;

/// 새 색상 매트 창의 입력(처음 값은 FilmCraft와 같다: 검정, 보는 시퀀스의 크기, 5초).
#[derive(Clone, Debug, PartialEq)]
pub(super) struct MatteDraft {
    color: [u8; 3],
    name: String,
    width: u32,
    height: u32,
    seconds: f64,
}

/// 색상 매트 색상 창: 고칠 매트와 고르는 색.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct MatteColor {
    item: AssetId,
    color: [u8; 3],
}

/// 이름 칸 너비.
const LABEL_W: f32 = 70.0;

impl KatarinaApp {
    /// 합성 항목을 바로 만들어 고른다(보는 빈에 생긴다).
    pub(super) fn new_synthetic(&mut self, kind: Synthetic) {
        self.make_synthetic(EditCommand::NewSynthetic {
            kind,
            name: String::new(),
            size: None,
            duration: None,
        });
    }

    fn make_synthetic(&mut self, command: EditCommand) {
        let before = self.project.synthetic_items().len();
        self.edit(command);
        if self.project.synthetic_items().len() > before {
            self.choose(self.project.synthetic_items().last().map(|s| s.id));
        }
    }

    pub(super) fn open_matte_dialog(&mut self) {
        let (width, height) = self
            .project
            .sequence()
            .map_or((1920, 1080), |s| (s.output().width, s.output().height));
        self.matte_dialog = Some(MatteDraft {
            color: [0, 0, 0],
            name: Synthetic::ColorMatte { color: [0, 0, 0] }.default_name().into(),
            width,
            height,
            seconds: SYNTHETIC_DEFAULT_SECONDS as f64,
        });
    }

    /// 색상 매트 `item`의 색을 바꾸는 창을 연다(색상 매트가 아니면 아무것도 하지 않는다).
    pub(super) fn open_matte_color(&mut self, item: AssetId) {
        if let Some(Synthetic::ColorMatte { color }) = self.project.synthetic_item(item).map(|s| s.kind) {
            self.matte_color = Some(MatteColor { item, color });
        }
    }

    pub(super) fn synthetic_dialogs(&mut self, ctx: &egui::Context) {
        self.matte_dialog(ctx);
        self.matte_color_dialog(ctx);
    }

    fn matte_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.matte_dialog.clone() else {
            return;
        };
        let mut done = None;
        let modal = modal(ctx, "new-color-matte", |ui| {
            title(ui, t!("새 색상 매트"));
            row(ui, t!("색상:"), |ui| color_button(ui, &mut draft.color, t!("색상")));
            row(ui, t!("이름:"), |ui| {
                let r = ui.add(egui::TextEdit::singleline(&mut draft.name).desired_width(220.0));
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, t!("이름")));
            });
            for (name, value) in [(t!("가로:"), &mut draft.width), (t!("세로:"), &mut draft.height)] {
                row(ui, name, |ui| {
                    let r = ui.add(DragValue::new(value).range(1..=MAX_SYNTHETIC_SIZE).suffix(" px"));
                    r.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::Role::SpinButton, true, name.trim_end_matches(':'))
                    });
                });
            }
            row(ui, t!("길이:"), |ui| {
                let r = ui.add(
                    DragValue::new(&mut draft.seconds)
                        .range(0.04..=SYNTHETIC_MAX_SECONDS as f64)
                        .speed(0.1)
                        .max_decimals(2)
                        .suffix(t!(" 초")),
                );
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::SpinButton, true, t!("길이")));
            });
            done = super::tracks_dialog::buttons(ui, true);
        });
        if ctx.input(|i| i.key_pressed(Key::Enter)) && !ctx.egui_wants_keyboard_input() {
            done = Some(true);
        }
        if modal.should_close() {
            done = Some(false);
        }
        match done {
            Some(true) => {
                self.matte_dialog = None;
                let ticks = (draft.seconds * TICKS_PER_SECOND as f64).round() as i64;
                self.make_synthetic(EditCommand::NewSynthetic {
                    kind: Synthetic::ColorMatte { color: draft.color },
                    name: draft.name,
                    size: Some((draft.width, draft.height)),
                    duration: Some(Tick(ticks)),
                });
            }
            Some(false) => self.matte_dialog = None,
            None => self.matte_dialog = Some(draft),
        }
    }

    fn matte_color_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut matte) = self.matte_color else {
            return;
        };
        if self.project.synthetic_item(matte.item).is_none() {
            self.matte_color = None;
            return;
        }
        let mut done = None;
        let modal = modal(ctx, "matte-color", |ui| {
            title(ui, t!("색상 매트 색상"));
            row(ui, t!("색상:"), |ui| color_button(ui, &mut matte.color, t!("색상")));
            done = super::tracks_dialog::buttons(ui, true);
        });
        if ctx.input(|i| i.key_pressed(Key::Enter)) && !ctx.egui_wants_keyboard_input() {
            done = Some(true);
        }
        if modal.should_close() {
            done = Some(false);
        }
        match done {
            Some(true) => {
                self.matte_color = None;
                let same = self.project.synthetic_item(matte.item).map(|s| s.kind)
                    == Some(Synthetic::ColorMatte { color: matte.color });
                if !same {
                    self.edit(EditCommand::SetMatteColor {
                        item: matte.item,
                        color: matte.color,
                    });
                }
            }
            Some(false) => self.matte_color = None,
            None => self.matte_color = Some(matte),
        }
    }
}

fn modal(ctx: &egui::Context, id: &str, add: impl FnOnce(&mut egui::Ui)) -> egui::ModalResponse<()> {
    let frame = egui::Frame::popup(&ctx.global_style()).inner_margin(egui::Margin::same(18));
    egui::Modal::new(egui::Id::unique(id)).frame(frame).show(ctx, |ui| {
        ui.set_width(320.0);
        add(ui);
    })
}

fn title(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text).font(theme::semibold(14.0)).color(theme::text()));
    ui.add_space(8.0);
}

fn row(ui: &mut egui::Ui, name: &str, add: impl FnOnce(&mut egui::Ui)) {
    ui.horizontal(|ui| {
        super::panels::cell(ui, LABEL_W, RichText::new(name).color(theme::text_dim()));
        add(ui);
    });
}

fn color_button(ui: &mut egui::Ui, color: &mut [u8; 3], name: &str) {
    let r = egui::color_picker::color_edit_button_srgb(ui, color);
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
    ui.label(
        RichText::new(format!("#{:02X}{:02X}{:02X}", color[0], color[1], color[2]))
            .monospace()
            .color(theme::text_dim()),
    );
}
