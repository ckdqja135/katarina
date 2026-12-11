//! 텍스트 속성 대화상자(FilmCraft `crates/ui-egui/src/panels/graphics/properties.rs`의 "Text Properties"). 기본
//! 그래픽 패널의 텍스트 섹션 머리의 렌치로 연다.
//!
//! ```text
//! 텍스트 속성
//! 텍스트 레이어 유형  [포인트 텍스트 ▾]   (세로 텍스트는 단락 텍스트를 고를 수 없다)
//! 텍스트 스타일       [✓] 합자
//!                          [취소] [확인]
//! ```
//!
//! 확인하면 레이어 유형을 바꾸고(같으면 그대로), 합자가 바뀌었으면 그것도 바꾼 뒤 글자 고치기를 끝낸다. 둘은
//! 작업 내역의 따로인 단계다.

use eframe::egui::{self, RichText};
use katarina_i18n::t;

use super::graphics::{self, GraphicAction};
use super::{KatarinaApp, MessageKind};
use crate::theme;
use katarina_core::graphic::{Content, GraphicEdit};

impl KatarinaApp {
    pub(super) fn text_properties_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut dialog) = self.graphics.text_properties.clone() else {
            return;
        };
        let mut done = None;
        let frame = egui::Frame::popup(&ctx.global_style()).inner_margin(egui::Margin::same(18));
        let modal = egui::Modal::new(egui::Id::unique("text-properties"))
            .frame(frame)
            .show(ctx, |ui| {
                ui.set_width(260.0);
                ui.label(
                    RichText::new(t!("텍스트 속성"))
                        .font(theme::semibold(14.0))
                        .color(theme::text()),
                );
                ui.add_space(8.0);
                ui.label(RichText::new(t!("텍스트 레이어 유형")).color(theme::text_dim()));
                let shown = if dialog.paragraph {
                    t!("단락 텍스트")
                } else {
                    t!("포인트 텍스트")
                };
                let response = egui::ComboBox::from_id_salt("text-layer-type")
                    .width(190.0)
                    .selected_text(shown)
                    .show_ui(ui, |ui| {
                        theme::menu_style(ui.style_mut());
                        ui.selectable_value(&mut dialog.paragraph, false, t!("포인트 텍스트"));
                        ui.add_enabled_ui(!dialog.vertical, |ui| {
                            ui.selectable_value(&mut dialog.paragraph, true, t!("단락 텍스트"));
                        });
                    });
                response
                    .response
                    .widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, t!("텍스트 레이어 유형")));
                ui.add_space(6.0);
                ui.label(RichText::new(t!("텍스트 스타일")).color(theme::text_dim()));
                ui.checkbox(&mut dialog.ligatures, t!("합자"));
                ui.add_space(6.0);
                if let Some(pressed) = super::tracks_dialog::buttons(ui, true) {
                    done = Some(pressed);
                }
            });
        if modal.should_close() {
            done = Some(false);
        }
        match done {
            Some(true) => {
                self.graphics.text_properties = None;
                self.finish_text_properties(&dialog);
            }
            Some(false) => self.graphics.text_properties = None,
            None => self.graphics.text_properties = Some(dialog),
        }
    }

    /// 확인: 레이어 유형, 그다음 합자(유형을 바꾼 레이어 위에). 잘못은 상태 표시줄에 알리고 다음 것은 그대로 한다.
    fn finish_text_properties(&mut self, dialog: &graphics::TextProperties) {
        match graphics::set_text_type(self, dialog.clip, dialog.index, dialog.paragraph) {
            Ok(Some(action)) => self.graphic_action(action),
            Ok(None) => {}
            Err(message) => self.say(MessageKind::Error, message),
        }
        let stored = self
            .project
            .sequence()
            .and_then(|s| s.clip(dialog.clip))
            .and_then(|(_, c)| c.graphic.as_ref()?.layers.get(dialog.index).cloned());
        if let Some(mut layer) = stored
            && let Content::Text(t) = &mut layer.content
            && t.ligatures != dialog.ligatures
        {
            t.ligatures = dialog.ligatures;
            self.graphic_action(GraphicAction::Set {
                clip: dialog.clip,
                layers: vec![(dialog.index, layer)],
                edit: GraphicEdit::Property,
                dragging: false,
                at: None,
            });
        }
        // 글이 다시 쓰였을 수 있다.
        self.graphics.edit = None;
    }
}
