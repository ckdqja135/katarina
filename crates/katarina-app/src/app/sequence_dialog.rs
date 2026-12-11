//! 시퀀스 ▸ 시퀀스 설정…과 파일 ▸ 새로 만들기 ▸ 시퀀스… 대화상자(FilmCraft
//! `crates/ui-egui/src/panels/sequence_settings.rs`의 일반 탭, 프리미어와 같은 배치).
//!
//! 새 시퀀스는 같은 화면에 시간 기준(프레임 레이트)을 고를 수 있고, 처음 값은 FilmCraft의 기본 시퀀스
//! (1920×1080, 23.976프레임/초, 48kHz)다. 확인하면 빈 시퀀스가 타임라인에 열린다(한 번의 편집, 새 시퀀스).
//!
//! 바꿀 수 있는 것: 시퀀스 이름, 프레임 크기(가로·세로, 짝수), 오디오 샘플 레이트, "프레임 크기 변경 시
//! 모션 효과 비율 맞춤"(기본 켬). 확인하면 한 번의 편집(시퀀스 설정)이다. Katarina가 아직 바꾸지 못하는
//! 편집 모드·시간 기준·픽셀 종횡비·필드는 FilmCraft처럼 지금 값을 흐리게 보이고 "아직 지원되지 않음"을
//! 알린다.
//!
//! 색상 관리(FilmCraft 시퀀스 설정의 색상 관리 탭): 미디어 자동 톤 매핑(HDR·로그를 SDR로)과 HLG를 SDR로 바꾸는
//! 방법. 작업 색 공간은 Rec. 709뿐이라 흐리게 보인다.

use eframe::egui::{self, ComboBox, DragValue, Key, RichText, Ui};
use katarina_core::{EditCommand, FRAME_SIZE_RANGE, FrameRate, HlgSdr, SdrConversion, Sequence};
use katarina_i18n::{t, t_dyn, tf, tn};

use super::{Action, KatarinaApp};
use crate::theme;

/// 샘플 레이트 목록(FilmCraft와 같다).
const SAMPLE_RATES: [u32; 5] = [32_000, 44_100, 48_000, 88_200, 96_000];
/// 새 시퀀스의 시간 기준 목록(FilmCraft와 같다).
const TIMEBASES: [(u32, u32); 15] = [
    (10, 1),
    (12, 1),
    (25, 2),
    (15, 1),
    (24_000, 1001),
    (24, 1),
    (25, 1),
    (30_000, 1001),
    (30, 1),
    (48, 1),
    (50, 1),
    (60_000, 1001),
    (60, 1),
    (120_000, 1001),
    (120, 1),
];
/// 바꿀 수 없는 항목의 안내.
const NOT_YET: &str = tn!("Katarina에서 아직 지원되지 않음");
/// 이름 칸 너비.
const LABEL_W: f32 = 130.0;

/// 대화상자의 입력.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct SequenceDraft {
    /// 새 시퀀스를 만드는 중이다(아니면 보는 시퀀스의 설정을 바꾼다).
    new: bool,
    name: String,
    frame_rate: FrameRate,
    width: u32,
    height: u32,
    sample_rate: u32,
    scale_motion: bool,
    sdr: SdrConversion,
}

impl SequenceDraft {
    fn of(seq: &Sequence) -> Self {
        let output = seq.output();
        Self {
            new: false,
            name: seq.name.clone(),
            frame_rate: output.frame_rate,
            width: output.width,
            height: output.height,
            sample_rate: seq.sample_rate(),
            scale_motion: true,
            sdr: seq.sdr(),
        }
    }

    /// 새 시퀀스의 처음 값(FilmCraft의 기본 시퀀스).
    fn fresh(name: String) -> Self {
        Self {
            new: true,
            name,
            frame_rate: FrameRate::new(24_000, 1001).expect("valid"),
            width: 1920,
            height: 1080,
            sample_rate: 48_000,
            scale_motion: true,
            sdr: SdrConversion::default(),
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

    pub(super) fn open_new_sequence(&mut self) {
        self.sequence_dialog = Some(SequenceDraft::fresh(self.project.next_sequence_name()));
    }

    pub(super) fn sequence_dialog(&mut self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        let Some(mut draft) = self.sequence_dialog.clone() else {
            return;
        };
        if !draft.new && self.project.sequence().is_none() {
            self.sequence_dialog = None;
            return;
        }
        let mut done = None;
        let frame = egui::Frame::popup(&ctx.global_style()).inner_margin(egui::Margin::same(18));
        let modal = egui::Modal::new(egui::Id::unique("sequence-settings"))
            .frame(frame)
            .show(ctx, |ui| {
                ui.set_width(440.0);
                ui.label(
                    RichText::new(if draft.new {
                        t!("새 시퀀스")
                    } else {
                        t!("시퀀스 설정")
                    })
                    .font(theme::semibold(14.0))
                    .color(theme::text()),
                );
                ui.add_space(8.0);
                form(ui, &mut draft);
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
                actions.push(Action::Edit(Box::new(if draft.new {
                    EditCommand::NewSequence {
                        name: draft.name,
                        width: draft.width,
                        height: draft.height,
                        frame_rate: draft.frame_rate,
                        sample_rate: draft.sample_rate,
                    }
                } else {
                    EditCommand::SequenceSettings {
                        name: draft.name,
                        width: draft.width,
                        height: draft.height,
                        sample_rate: draft.sample_rate,
                        scale_motion: draft.scale_motion,
                        sdr: draft.sdr,
                    }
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
        super::panels::cell(ui, LABEL_W, RichText::new(name).color(theme::text_dim()));
        let inner = ui.add_enabled_ui(enabled, add).response;
        if !enabled {
            inner.on_disabled_hover_text(t_dyn(NOT_YET));
        }
    });
}

fn section(ui: &mut Ui, title: &str) {
    ui.add_space(8.0);
    ui.label(RichText::new(title).font(theme::semibold(12.0)).color(theme::text()));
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

/// 시간 기준 표기: 정수면 그대로, 아니면 소수 둘째 자리까지(23.98프레임/초).
fn timebase(rate: FrameRate) -> String {
    if rate.den() == 1 {
        tf!("{rate}프레임/초", rate = rate.num())
    } else {
        tf!("{rate}프레임/초", rate = format!("{:.2}", rate.as_f64()))
    }
}

fn form(ui: &mut Ui, d: &mut SequenceDraft) {
    row(ui, t!("시퀀스 이름:"), true, |ui| {
        let r = ui.add(egui::TextEdit::singleline(&mut d.name).desired_width(f32::INFINITY));
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, t!("시퀀스 이름")));
    });
    row(ui, t!("편집 모드:"), false, |ui| {
        ui.label(t!("사용자 정의"));
    });
    // 시간 기준은 만들 때만 고른다(만든 뒤에는 아직 바꾸지 못한다).
    row(ui, t!("시간 기준:"), d.new, |ui| {
        if !d.new {
            ui.label(timebase(d.frame_rate));
            return;
        }
        // 목록 전체를 스크롤 없이 보인다(FilmCraft와 같다).
        let r = ComboBox::from_id_salt("sequence-timebase")
            .height(f32::INFINITY)
            .selected_text(timebase(d.frame_rate))
            .show_ui(ui, |ui| {
                for (num, den) in TIMEBASES {
                    let rate = FrameRate::new(num, den).expect("valid");
                    ui.selectable_value(&mut d.frame_rate, rate, timebase(rate));
                }
            })
            .response;
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, t!("시간 기준")));
    });

    section(ui, t!("비디오"));
    row(ui, t!("프레임 크기:"), true, |ui| {
        for (value, name, what) in [
            (&mut d.width, t!("가로"), t!("프레임 크기 가로")),
            (&mut d.height, t!("세로"), t!("프레임 크기 세로")),
        ] {
            let r = ui.add(
                DragValue::new(value)
                    .range(FRAME_SIZE_RANGE.0..=FRAME_SIZE_RANGE.1)
                    .speed(2.0),
            );
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::SpinButton, true, what));
            ui.label(RichText::new(name).color(theme::text_dim()));
        }
        ui.label(RichText::new(aspect(d.width, d.height)).color(theme::text_dim()));
    });
    if !d.valid() {
        ui.label(
            RichText::new(t!("프레임 크기는 16–8192의 짝수여야 합니다."))
                .size(11.5)
                .color(theme::DANGER),
        );
    }
    row(ui, t!("픽셀 종횡비:"), false, |ui| {
        ui.label(t!("정사각형 픽셀 (1.0)"));
    });
    row(ui, t!("필드:"), false, |ui| {
        ui.label(t!("필드 없음 (프로그레시브 스캔)"));
    });

    section(ui, t!("오디오"));
    row(ui, t!("샘플 레이트:"), true, |ui| {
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
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, t!("샘플 레이트")));
    });
    if !d.new {
        ui.add_space(8.0);
        ui.checkbox(&mut d.scale_motion, t!("프레임 크기 변경 시 모션 효과 비율 맞춤"));

        section(ui, t!("색상 관리"));
        row(ui, t!("작업 색 공간:"), false, |ui| {
            ui.label("Rec. 709");
        });
        ui.checkbox(&mut d.sdr.tone_map, t!("미디어 자동 톤 매핑 (HDR 및 로그를 SDR로)"));
        row(ui, t!("HLG를 SDR로:"), true, |ui| {
            let r = ComboBox::from_id_salt("sequence-hlg-sdr")
                .width(200.0)
                .selected_text(t_dyn(d.sdr.hlg.label()))
                .show_ui(ui, |ui| {
                    for hlg in HlgSdr::ALL {
                        ui.selectable_value(&mut d.sdr.hlg, hlg, t_dyn(hlg.label()));
                    }
                })
                .response;
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, t!("HLG를 SDR로")));
        });
    }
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
