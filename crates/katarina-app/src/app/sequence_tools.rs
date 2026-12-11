//! 시퀀스 메뉴의 도구(FilmCraft `crates/engine/src/sequence_tools.rs`, MIT/Apache-2.0): 역방향 프레임 일치(⇧R),
//! 재생 헤드 따라 선택, 클립 메뉴의 프로젝트에서 표시, 시퀀스 단순화… 창.

use eframe::egui::{self, Key, RichText};
use katarina_core::simplify::{Keep, Simplify};
use katarina_core::{ClipId, EditCommand, SeqFrame};
use katarina_i18n::{t, tc, tf};

use super::KatarinaApp;
use crate::dock::Panel;
use crate::theme;

impl KatarinaApp {
    /// 역방향 프레임 일치: 소스 모니터의 프레임을 쓰는 클립을 보는 시퀀스에서 찾아 재생 헤드를 그 자리로 옮긴다.
    /// 대상 트랙의 클립이 먼저이고, 그다음 트랙 순서(위 비디오 트랙부터, 그다음 오디오 트랙)다.
    pub(super) fn reverse_match_frame(&mut self) {
        let (Some(source), Some(seq)) = (&self.source, self.project.sequence()) else {
            return;
        };
        let source_rate = source.rate;
        let at = source_rate.frame_to_tick(source.position());
        let rate = seq.frame_rate();
        let mut tracks: Vec<_> = seq.video_tracks().iter().rev().chain(seq.audio_tracks()).collect();
        // 대상 트랙 먼저(같은 것끼리는 순서를 지킨다).
        tracks.sort_by_key(|t| !t.targeted);
        let hit = tracks.iter().find_map(|t| {
            t.clips()
                .iter()
                .filter(|c| c.asset == source.asset)
                .find_map(|c| c.frame_showing(at, source_rate, rate))
        });
        match hit {
            Some(frame) => self.seek(frame),
            None => self.say(
                super::MessageKind::Error,
                t!("소스 모니터의 프레임이 이 시퀀스에 쓰이지 않았습니다."),
            ),
        }
    }

    /// 재생 헤드 따라 선택이 켜져 있으면 재생 헤드가 옮겨질 때 대상 트랙에서 재생 헤드 아래의 클립(과 연결 클립)을
    /// 고른다.
    pub(super) fn follow_playhead(&mut self) {
        let at = self.project.playhead();
        if !self.prefs.selection_follows_playhead || self.followed_at == Some(at) {
            return;
        }
        self.followed_at = Some(at);
        self.select_under_playhead(at);
    }

    fn select_under_playhead(&mut self, at: SeqFrame) {
        let Some(seq) = self.project.sequence() else { return };
        let under: Vec<ClipId> = seq
            .tracks()
            .filter(|t| t.targeted)
            .filter_map(|t| t.clip_at(at).map(|c| c.id))
            .collect();
        let selection = if under.is_empty() {
            Vec::new()
        } else {
            seq.with_links(&under).unwrap_or_default()
        };
        if selection != self.project.selection() {
            self.project.set_selection(selection);
        }
    }

    pub(super) fn toggle_selection_follows_playhead(&mut self) {
        self.prefs.selection_follows_playhead = !self.prefs.selection_follows_playhead;
        self.save_prefs();
        self.followed_at = None;
        if self.prefs.selection_follows_playhead {
            self.select_under_playhead(self.project.playhead());
        }
    }

    /// 클립 메뉴 ▸ 프로젝트에서 표시: 고른 클립의 원본 항목을 프로젝트 패널에서 그 빈을 열어 고른다.
    pub(super) fn reveal_in_project(&mut self) {
        let Some(item) = self.selected_clips().first().map(|c| c.asset) else {
            return;
        };
        if !self.project_item_ids().contains(&item) {
            return;
        }
        self.project.show_bin(self.project.bin_of(item));
        self.project_view.search.clear();
        self.chosen_assets = vec![item];
        self.chosen_anchor = Some(item);
        self.layout.show_panel(Panel::Project);
    }
}

impl KatarinaApp {
    /// 시퀀스 ▸ 시퀀스 단순화…: 이름은 "<이름>(단순화)"로 채워 연다.
    pub(super) fn open_simplify(&mut self) {
        if let Some(seq) = self.project.sequence() {
            self.simplify = Some(Simplify {
                name: tf!("{name}(단순화)", name = seq.name),
                ..Simplify::default()
            });
        }
    }

    /// 시퀀스 단순화 창(FilmCraft `crates/ui-egui/src/panels/menu_dialogs.rs`의 "Simplify Sequence"). 단순화하면
    /// 사본을 프로젝트 패널에서 고르고 타임라인에 연다.
    pub(super) fn simplify_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.simplify.clone() else {
            return;
        };
        let mut done = None;
        let modal = egui::Modal::new(egui::Id::unique("simplify sequence"))
            .frame(egui::Frame::popup(&ctx.global_style()).inner_margin(egui::Margin::same(18)))
            .show(ctx, |ui| {
                ui.set_width(320.0);
                ui.label(
                    RichText::new(t!("시퀀스 단순화"))
                        .font(theme::semibold(14.0))
                        .color(theme::text()),
                );
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new(t!("시퀀스 이름:")).color(theme::text_dim()));
                    let r = ui.add(egui::TextEdit::singleline(&mut draft.name).desired_width(200.0));
                    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, t!("시퀀스 이름")));
                });
                let heading = |ui: &mut egui::Ui, text: &str| {
                    ui.label(RichText::new(text).font(theme::semibold(12.0)).color(theme::text()));
                };
                heading(ui, t!("제거"));
                ui.checkbox(&mut draft.remove_disabled, t!("비활성 클립"));
                ui.checkbox(&mut draft.remove_empty_tracks, t!("빈 트랙"));
                ui.checkbox(&mut draft.close_gaps, tc!("simplify", "간격"));
                ui.checkbox(&mut draft.remove_video_effects, t!("비디오 효과"));
                ui.checkbox(&mut draft.remove_audio_effects, t!("오디오 효과"));
                ui.checkbox(&mut draft.remove_text, t!("텍스트(그래픽 및 자막)"));
                heading(ui, tc!("simplify", "클립"));
                ui.checkbox(&mut draft.move_clips_down, t!("클립을 가능한 가장 낮은 트랙으로 이동"));
                ui.horizontal(|ui| {
                    ui.label(RichText::new(t!("유지:")).color(theme::text_dim()));
                    ui.radio_value(&mut draft.keep, Keep::Both, t!("비디오 및 오디오"));
                    ui.radio_value(&mut draft.keep, Keep::Video, t!("비디오만"));
                    ui.radio_value(&mut draft.keep, Keep::Audio, t!("오디오만"));
                });
                if let Some(pressed) = super::tracks_dialog::buttons(ui, true) {
                    done = Some(pressed);
                }
            });
        if ctx.input(|i| i.key_pressed(Key::Enter)) && !ctx.egui_wants_keyboard_input() {
            done = Some(true);
        }
        if modal.should_close() {
            done = Some(false);
        }
        match done {
            Some(true) => {
                self.simplify = None;
                let before = self.project.sequences().count();
                self.edit(EditCommand::SimplifySequence { options: draft });
                if self.project.sequences().count() > before
                    && let Some(id) = self.project.sequences().last().map(|s| s.id())
                {
                    self.choose(Some(id));
                    self.project.open_sequence(id);
                }
            }
            Some(false) => self.simplify = None,
            None => self.simplify = Some(draft),
        }
    }
}
