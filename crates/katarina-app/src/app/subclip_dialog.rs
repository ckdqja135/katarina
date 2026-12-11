//! 클립 ▸ 하위 클립 만들기…·하위 클립 편집… 창(FilmCraft `crates/ui-egui/src/panels/clip_dialogs.rs`와
//! `crates/engine/src/clip_ops/subclip.rs`, MIT/Apache-2.0). 만들 구간은 소스 모니터에 연 항목(없으면 프로젝트
//! 패널에서 고른 항목)의 표시, 그것도 없으면 타임라인에서 고른 클립의 원본 구간이다. 시작과 끝은 파일의 프레임이다.

use eframe::egui::{self, Key, RichText};
use katarina_core::{AssetId, EditCommand, FrameRate, MediaAsset, MediaKind, Subclip, Tick};
use katarina_i18n::{t, tf};

use super::KatarinaApp;
use crate::theme;

/// 창의 입력. `edit`이면 하위 클립 편집이다.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct SubclipDraft {
    item: AssetId,
    edit: bool,
    name: String,
    /// 시작(포함)과 끝(제외), `rate` 격자의 파일 프레임.
    start: i64,
    end: i64,
    restrict: bool,
    master: bool,
    rate: FrameRate,
    /// 파일의 프레임 수.
    total: i64,
}

/// 하위 클립으로 만들 수 있는 항목: 동영상·소리 파일.
fn subclippable(asset: &MediaAsset) -> bool {
    matches!(asset.info.kind, MediaKind::Movie | MediaKind::AudioOnly) && asset.info.synthetic.is_none()
}

impl KatarinaApp {
    /// 파일 프레임을 세는 격자와 파일의 프레임 수(소스 모니터와 같다).
    fn subclip_grid(&self, asset: &MediaAsset) -> (FrameRate, i64) {
        let fallback = self
            .project
            .sequence()
            .map_or(FrameRate::new(30, 1).expect("valid"), |s| s.frame_rate());
        let rate = asset.info.monitor_rate(fallback);
        (rate, asset.info.placement_frames(rate).max(1))
    }

    /// 하위 클립을 만들 항목과 그 구간(파일 시각), 이름의 바탕: `item`(항목의 메뉴), 소스 모니터에 연 항목, 프로젝트
    /// 패널에서 고른 항목, 타임라인에서 고른 클립 순이다(FilmCraft `subclip_plan`).
    pub(super) fn subclip_source(&self, item: Option<AssetId>) -> Option<(AssetId, Tick, Tick, String)> {
        let item = item
            .into_iter()
            .chain(self.source.as_ref().map(|s| s.asset))
            .chain(self.chosen_item())
            .find_map(|id| self.project.asset(id).filter(|a| subclippable(a)));
        if let Some(asset) = item {
            let (rate, total) = self.subclip_grid(asset);
            // 하위 클립의 하위 클립은 그 구간 전체다(FilmCraft와 같다).
            if let Some(sub) = asset.subclip {
                return Some((asset.id, sub.start, sub.end, asset.name()));
            }
            let marks = self.project.source_marks(asset.id);
            let start = marks.mark_in.unwrap_or(Tick(0));
            let end = marks.mark_out.map_or(rate.frame_to_tick(total), |o| {
                rate.frame_to_tick(rate.tick_to_frame(o) + 1)
            });
            return Some((asset.id, start, end, asset.name()));
        }
        let sequence = self.project.sequence()?;
        let clip = self
            .selected_clips()
            .into_iter()
            .find(|c| c.graphic.is_none() && self.project.asset(c.asset).is_some_and(subclippable))?;
        let asset = self.project.asset(clip.asset)?;
        let rate = sequence.frame_rate();
        let name = clip.name.clone().unwrap_or_else(|| asset.name());
        Some((asset.id, clip.source_in, clip.source_out(rate), name))
    }

    /// 편집할 하위 클립: 프로젝트 패널에서 고른 것 가운데 첫 하위 클립.
    pub(super) fn subclip_target(&self) -> Option<AssetId> {
        let chosen = if self.chosen_assets.is_empty() {
            self.chosen_item().into_iter().collect()
        } else {
            self.chosen_assets.clone()
        };
        chosen
            .into_iter()
            .find(|id| self.project.asset(*id).is_some_and(|a| a.subclip.is_some()))
    }

    pub(super) fn open_make_subclip(&mut self, item: Option<AssetId>) {
        let Some((item, start, end, name)) = self.subclip_source(item) else {
            return;
        };
        let asset = self.project.asset(item).expect("found above");
        let (rate, total) = self.subclip_grid(asset);
        self.subclip_draft = Some(SubclipDraft {
            item,
            edit: false,
            name: format!("{name}.Subclip"),
            start: rate.tick_to_frame(start).clamp(0, total - 1),
            end: rate.tick_to_frame(end).clamp(1, total),
            restrict: true,
            master: false,
            rate,
            total,
        });
    }

    pub(super) fn open_edit_subclip(&mut self, item: Option<AssetId>) {
        let Some(asset) = item
            .or_else(|| self.subclip_target())
            .and_then(|id| self.project.asset(id))
        else {
            return;
        };
        let Some(sub) = asset.subclip else { return };
        let (rate, total) = self.subclip_grid(asset);
        self.subclip_draft = Some(SubclipDraft {
            item: asset.id,
            edit: true,
            name: asset.name(),
            start: rate.tick_to_frame(sub.start),
            end: rate.tick_to_frame(sub.end),
            restrict: sub.restrict_trims,
            master: false,
            rate,
            total,
        });
    }

    pub(super) fn subclip_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.subclip_draft.clone() else {
            return;
        };
        let ok = draft.master || draft.end > draft.start;
        let mut done = None;
        let modal = egui::Modal::new(egui::Id::unique("subclip"))
            .frame(egui::Frame::popup(&ctx.global_style()).inner_margin(egui::Margin::same(18)))
            .show(ctx, |ui| {
                ui.set_width(320.0);
                let title = if draft.edit {
                    t!("하위 클립 편집")
                } else {
                    t!("하위 클립 만들기")
                };
                ui.label(RichText::new(title).font(theme::semibold(14.0)).color(theme::text()));
                ui.add_space(8.0);
                if draft.edit {
                    ui.label(tf!("하위 클립: {name}", name = draft.name));
                } else {
                    ui.horizontal(|ui| {
                        ui.label(t!("이름:"));
                        let r = ui.add(egui::TextEdit::singleline(&mut draft.name).desired_width(240.0));
                        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, t!("이름")));
                    });
                }
                ui.add_enabled_ui(!draft.master, |ui| {
                    let (rate, total) = (draft.rate, draft.total);
                    frames(ui, t!("시작:"), &mut draft.start, rate, total - 1);
                    frames(ui, t!("끝:"), &mut draft.end, rate, total);
                    ui.checkbox(&mut draft.restrict, t!("트림을 하위 클립 경계로 제한"));
                });
                if draft.edit {
                    ui.checkbox(&mut draft.master, t!("마스터 클립으로 변환"));
                }
                if let Some(pressed) = super::tracks_dialog::buttons(ui, ok) {
                    done = Some(pressed);
                }
            });
        if ok && ctx.input(|i| i.key_pressed(Key::Enter)) && !ctx.egui_wants_keyboard_input() {
            done = Some(true);
        }
        if modal.should_close() {
            done = Some(false);
        }
        match done {
            Some(true) => {
                self.subclip_draft = None;
                let subclip = Subclip {
                    start: draft.rate.frame_to_tick(draft.start),
                    end: draft.rate.frame_to_tick(draft.end),
                    restrict_trims: draft.restrict,
                };
                if draft.edit {
                    self.edit(EditCommand::EditSubclip {
                        item: draft.item,
                        subclip: (!draft.master).then_some(subclip),
                    });
                } else {
                    // 만든 하위 클립을 고른다(FilmCraft와 같다).
                    let before = self.project_item_ids();
                    self.edit(EditCommand::MakeSubclip {
                        item: draft.item,
                        name: draft.name,
                        subclip,
                    });
                    let made: Vec<AssetId> = self
                        .project_item_ids()
                        .into_iter()
                        .filter(|id| !before.contains(id))
                        .collect();
                    if !made.is_empty() {
                        self.chosen_anchor = made.first().copied();
                        self.chosen_assets = made;
                    }
                }
            }
            Some(false) => self.subclip_draft = None,
            None => self.subclip_draft = Some(draft),
        }
    }
}

/// 프레임 칸: 끌거나 적는 프레임 번호와 그 타임코드.
fn frames(ui: &mut egui::Ui, label: &str, value: &mut i64, rate: FrameRate, max: i64) {
    ui.horizontal(|ui| {
        ui.label(label);
        let r = ui.add(egui::DragValue::new(value).range(0..=max.max(0)).suffix(" fr"));
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::SpinButton, true, label.trim_end_matches(':')));
        ui.label(
            RichText::new(crate::interchange::timecode(*value, rate, false))
                .monospace()
                .color(theme::text_dim()),
        );
    });
}
