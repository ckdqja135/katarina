//! 시퀀스 ▸ 시퀀스 설정… 대화상자(FilmCraft `crates/ui-egui/src/panels/sequence_settings.rs`의 일반
//! 탭, 프리미어와 같은 배치).
//!
//! 바꿀 수 있는 것: 시퀀스 이름, 프레임 크기(가로·세로, 짝수), 오디오 샘플 레이트, "프레임 크기 변경 시
//! 모션 효과 비율 맞춤"(기본 켬). 확인하면 한 번의 편집(시퀀스 설정)이다. Katarina가 아직 바꾸지 못하는
//! 편집 모드·시간 기준·픽셀 종횡비·필드는 FilmCraft처럼 지금 값을 흐리게 보이고 "아직 지원되지 않음"을
//! 알린다.

use eframe::egui::{self, ComboBox, DragValue, Key, RichText, Ui};
use katarina_core::{EditCommand, FRAME_SIZE_RANGE, Sequence};

use super::{Action, KatarinaApp};
use crate::theme;

/// 샘플 레이트 목록(FilmCraft와 같다).
const SAMPLE_RATES: [u32; 5] = [32_000, 44_100, 48_000, 88_200, 96_000];
/// 바꿀 수 없는 항목의 안내.
const NOT_YET: &str = "Katarina에서 아직 지원되지 않음";
/// 이름 칸 너비.
const LABEL_W: f32 = 130.0;

/// 대화상자의 입력.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct SequenceDraft {
    name: String,
    width: u32,
    height: u32,
    sample_rate: u32,
    scale_motion: bool,
}

impl SequenceDraft {
    fn of(seq: &Sequence) -> Self {
        let output = seq.output();
        Self {
            name: seq.name.clone(),
            width: output.width,
            height: output.height,
            sample_rate: seq.sample_rate(),
            scale_motion: true,
        }
    }

    /// 프레임 크기가 받을 수 있는 값(16–8192의 짝수)인지.
    fn valid(&self) -> bool {
        let (lo, hi) = FRAME_SIZE_RANGE;
        [self.width, self.height]
            .iter()
            .all(|v| (lo..=hi).contains(v) && v % 2 == 0)
    }
}

impl KatarinaApp {
    pub(super) fn open_sequence_settings(&mut self) {
        self.sequence_dialog = self.project.sequence().map(SequenceDraft::of);
    }

    pub(super) fn sequence_dialog(&mut self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        let (Some(mut draft), Some(seq)) = (self.sequence_dialog.clone(), self.project.sequence()) else {
            self.sequence_dialog = None;
            return;
        };
        let mut done = None;
        let frame = egui::Frame::popup(&ctx.global_style()).inner_margin(egui::Margin::same(18));
        let modal = egui::Modal::new(egui::Id::unique("sequence-settings"))
            .frame(frame)
            .show(ctx, |ui| {
                ui.set_width(440.0);
                ui.label(
                    RichText::new("시퀀스 설정")
                        .font(theme::semibold(14.0))
                        .color(theme::TEXT),
                );
                ui.add_space(8.0);
                form(ui, seq, &mut draft);
                done = super::tracks_dialog::buttons(ui, draft.valid());
            });
        if ctx.input(|i| i.key_pressed(Key::Enter)) && !ctx.egui_wants_keyboard_input() && draft.valid() {
            done = Some(true);
        }
        if modal.should_close() {
            done = Some(false);
        }
        match done {
            Some(true) => {
                actions.push(Action::Edit(Box::new(EditCommand::SequenceSettings {
                    name: draft.name,
                    width: draft.width,
                    height: draft.height,
                    sample_rate: draft.sample_rate,
                    scale_motion: draft.scale_motion,
                })));
                self.sequence_dialog = None;
            }
            Some(false) => self.sequence_dialog = None,
            None => self.sequence_dialog = Some(draft),
        }
    }
}

/// 이름 칸과 값 한 줄. `enabled`가 아니면 흐리게 보이고 "아직 지원되지 않음"을 알린다.
fn row(ui: &mut Ui, name: &str, enabled: bool, add: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        super::panels::cell(ui, LABEL_W, RichText::new(name).color(theme::TEXT_DIM));
        let inner = ui.add_enabled_ui(enabled, add).response;
        if !enabled {
            inner.on_disabled_hover_text(NOT_YET);
        }
    });
}

fn section(ui: &mut Ui, title: &str) {
    ui.add_space(8.0);
    ui.label(RichText::new(title).font(theme::semibold(12.0)).color(theme::TEXT));
}

/// 두 수의 가로세로 비(예: 16:9).
fn aspect(width: u32, height: u32) -> String {
    let gcd = |mut a: u32, mut b: u32| {
        while b != 0 {
            (a, b) = (b, a % b);
        }
        a.max(1)
    };
    let g = gcd(width, height);
    format!("{}:{}", width / g, height / g)
}

fn form(ui: &mut Ui, seq: &Sequence, d: &mut SequenceDraft) {
    row(ui, "시퀀스 이름:", true, |ui| {
        let r = ui.add(egui::TextEdit::singleline(&mut d.name).desired_width(f32::INFINITY));
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "시퀀스 이름"));
    });
    row(ui, "편집 모드:", false, |ui| {
        ui.label("사용자 정의");
    });
    row(ui, "시간 기준:", false, |ui| {
        let rate = seq.frame_rate();
        let shown = if rate.den() == 1 {
            rate.num().to_string()
        } else {
            format!("{:.2}", rate.as_f64())
        };
        ui.label(format!("{shown}프레임/초"));
    });

    section(ui, "비디오");
    row(ui, "프레임 크기:", true, |ui| {
        for (value, name, what) in [
            (&mut d.width, "가로", "프레임 크기 가로"),
            (&mut d.height, "세로", "프레임 크기 세로"),
        ] {
            let r = ui.add(
                DragValue::new(value)
                    .range(FRAME_SIZE_RANGE.0..=FRAME_SIZE_RANGE.1)
                    .speed(2.0),
            );
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::SpinButton, true, what));
            ui.label(RichText::new(name).color(theme::TEXT_DIM));
        }
        ui.label(RichText::new(aspect(d.width, d.height)).color(theme::TEXT_DIM));
    });
    if !d.valid() {
        ui.label(
            RichText::new("프레임 크기는 16–8192의 짝수여야 합니다.")
                .size(11.5)
                .color(theme::DANGER),
        );
    }
    row(ui, "픽셀 종횡비:", false, |ui| {
        ui.label("정사각형 픽셀 (1.0)");
    });
    row(ui, "필드:", false, |ui| {
        ui.label("필드 없음 (프로그레시브 스캔)");
    });

    section(ui, "오디오");
    row(ui, "샘플 레이트:", true, |ui| {
        let r = ComboBox::from_id_salt("sequence-sample-rate")
            .selected_text(format!("{} Hz", d.sample_rate))
            .show_ui(ui, |ui| {
                let mut rates = SAMPLE_RATES.to_vec();
                if !rates.contains(&d.sample_rate) {
                    rates.push(d.sample_rate);
                    rates.sort_unstable();
                }
                for rate in rates {
                    ui.selectable_value(&mut d.sample_rate, rate, format!("{rate} Hz"));
                }
            })
            .response;
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, "샘플 레이트"));
    });
    ui.add_space(8.0);
    ui.checkbox(&mut d.scale_motion, "프레임 크기 변경 시 모션 효과 비율 맞춤");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aspect_ratios_are_reduced() {
        assert_eq!(aspect(1920, 1080), "16:9");
        assert_eq!(aspect(1080, 1920), "9:16");
        assert_eq!(aspect(1080, 1080), "1:1");
        assert_eq!(aspect(1440, 1080), "4:3");
    }
}
