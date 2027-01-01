//! 편집 화면의 패널 본문.
//!
//! 모양은 FilmCraft의 패널(`crates/ui-egui/src/panels/`)을 따른다. 1B에서 아직 채우지 않은
//! 패널(소스 모니터, 작업 내역, 오디오 미터)은 내용이 없을 때의 모습으로 그린다.

use eframe::egui::{self, Align2, Color32, Rect, RichText, Sense, Stroke, Ui, pos2, vec2};
use katarina_core::{EditCommand, Marks, MediaAsset, MediaKind};
use katarina_i18n::{t, t_dyn, tc, tf};

use super::{Action, KatarinaApp};
use crate::dock::{Panel, PanelBody};
use crate::icons;
use crate::menu::Command;
use crate::monitor::{MonitorInput, MonitorKind, MonitorView};
use crate::text::{self, smpte};
use crate::theme;
use crate::timeline::{TimelineEvent, TimelineInput, Tool};

/// 도구 이름과 단축키("선택 도구 (V)", 키보드 단축키에서 바꾼 것).
fn shortcut_tip(ctx: &egui::Context, tool: Tool, keymap: &crate::keymap::Keymap) -> String {
    match keymap.first(tool.command()) {
        Some(s) => format!("{} ({})", tool.name(), shortcut_text(ctx, s)),
        None => tool.name().to_string(),
    }
}

fn shortcut_text(ctx: &egui::Context, s: egui::KeyboardShortcut) -> String {
    if s.modifiers.command || s.modifiers.ctrl || s.modifiers.alt {
        return ctx.format_shortcut(&s);
    }
    let shift = if s.modifiers.shift { "⇧" } else { "" };
    format!("{shift}{}", s.logical_key.name())
}

pub(super) struct Body<'a> {
    pub app: &'a mut KatarinaApp,
    pub actions: &'a mut Vec<Action>,
}

impl PanelBody for Body<'_> {
    fn panel(&mut self, ui: &mut Ui, panel: Panel) {
        match panel {
            Panel::Project => super::project_panel::show(self.app, ui, self.actions),
            Panel::Info => self.info(ui),
            Panel::Effects => super::effects_panel::show(self.app, ui, self.actions),
            Panel::History => self.history(ui),
            Panel::Tools => self.tools(ui),
            Panel::Timeline => self.timeline(ui),
            Panel::AudioMeters => {
                if let Some(prefs) = self.app.meters.show(ui) {
                    self.app.prefs.meters = prefs;
                    self.app.save_prefs();
                }
            }
            Panel::Source => self.source(ui),
            Panel::EffectControls => self.effect_controls(ui),
            Panel::Program => self.program(ui),
            Panel::Properties => self.properties(ui),
            Panel::Text => super::text_panel::show(self.app, ui, self.actions),
            Panel::ColorGrading => super::color_panel::show(self.app, ui, self.actions),
            Panel::VideoScopes => super::scopes_panel::show(self.app, ui),
            Panel::EssentialGraphics => super::graphics_panel::essential(self.app, ui, self.actions),
            Panel::AudioTrackMixer => super::mixer::show(self.app, ui, self.actions),
            Panel::EssentialSound => super::essential_sound::show(self.app, ui, self.actions),
            Panel::Markers => super::markers_panel::show(self.app, ui, self.actions),
            Panel::MediaBrowser => super::media_browser::show(self.app, ui),
            Panel::EffectPresets => super::presets_panel::show(self.app, ui, self.actions),
        }
    }

    fn window_keys(&mut self, ui: &mut Ui) {
        self.app.shortcuts(ui, self.actions);
    }
}

/// 타임라인 위 시퀀스 탭 줄의 높이.
const SEQUENCE_TABS_H: f32 = 24.0;

/// 열린 시퀀스의 탭 줄(FilmCraft `crates/ui-egui/src/dock.rs`의 시퀀스 탭): 누르면 그 시퀀스로 가고, 보는
/// 탭에는 이름 왼쪽에 닫는 ×가 있다. 가운데 단추로 눌러도 닫힌다.
fn sequence_tabs(
    ui: &mut Ui,
    strip: Rect,
    tabs: &[(katarina_core::AssetId, String)],
    active: Option<katarina_core::AssetId>,
    actions: &mut Vec<Action>,
) {
    if tabs.is_empty() {
        return;
    }
    let painter = ui.painter().with_clip_rect(strip.intersect(ui.clip_rect()));
    let mut x = strip.left() + 6.0;
    for (id, name) in tabs {
        let shown = active == Some(*id);
        let color = if shown { theme::text() } else { theme::text_dim() };
        let galley = painter.layout_no_wrap(name.clone(), theme::ui(11.5), color);
        let close_w = if shown { 16.0 } else { 0.0 };
        let tab = Rect::from_min_size(
            pos2(x, strip.top()),
            vec2(close_w + galley.size().x + 18.0, strip.height()),
        );
        let response = ui.interact(tab, egui::Id::unique(("sequence-tab", *id)), Sense::click());
        response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, shown, name));
        if shown {
            painter.rect_filled(tab, 3.0, theme::row_selected());
            painter.hline(tab.x_range(), tab.bottom() - 1.0, Stroke::new(2.0, theme::accent()));
            let cross = Rect::from_center_size(pos2(tab.left() + 12.0, tab.center().y), vec2(14.0, 14.0));
            let close = ui
                .interact(cross, egui::Id::unique(("sequence-tab-close", *id)), Sense::click())
                .on_hover_text(t!("시퀀스 닫기"));
            close.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, t!("시퀀스 닫기")));
            let stroke = Stroke::new(
                1.2,
                if close.hovered() {
                    theme::text()
                } else {
                    theme::text_dim()
                },
            );
            let (c, d) = (cross.center(), 3.5);
            painter.line_segment([c + vec2(-d, -d), c + vec2(d, d)], stroke);
            painter.line_segment([c + vec2(-d, d), c + vec2(d, -d)], stroke);
            if close.clicked() {
                actions.push(Action::CloseSequence(*id));
            }
        } else if response.hovered() {
            painter.rect_filled(tab, 3.0, theme::hover());
        }
        let at = pos2(tab.left() + close_w + 9.0, tab.center().y - galley.size().y / 2.0);
        painter.galley(at, galley, color);
        if response.clicked() && !shown {
            actions.push(Action::OpenSequence(*id));
        }
        if response.middle_clicked() {
            actions.push(Action::CloseSequence(*id));
        }
        x = tab.right() + 2.0;
    }
    painter.hline(
        strip.x_range(),
        strip.bottom() - 0.5,
        Stroke::new(1.0, theme::separator()),
    );
}

/// 패널 가운데의 흐린 안내 문구.
pub(super) fn empty(ui: &mut Ui, message: &str) {
    let rect = ui.max_rect();
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        message,
        theme::ui(12.0),
        theme::text_faint(),
    );
}

/// 고정 너비 칸에 왼쪽 정렬로 쓴다. 넘치면 잘린다.
pub(super) fn cell(ui: &mut Ui, width: f32, text: RichText) {
    ui.allocate_ui_with_layout(
        vec2(width, 18.0),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.set_min_width(width);
            ui.add(egui::Label::new(text).truncate());
        },
    );
}

/// 이름과 값 한 줄. 값은 파란 글자.
fn row(ui: &mut Ui, name: &str, value: impl Into<String>) {
    ui.horizontal(|ui| {
        cell(ui, 110.0, RichText::new(name).color(theme::text_dim()));
        ui.label(RichText::new(value.into()).color(theme::timecode_color()));
    });
}

fn section(ui: &mut Ui, title: &str) {
    ui.add_space(6.0);
    ui.label(RichText::new(title).font(theme::semibold(12.0)).color(theme::text()));
}

/// 패널 안쪽 여백을 둔 세로 배치.
fn padded(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    let rect = ui.max_rect().shrink2(vec2(12.0, 10.0));
    let mut inner = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(&mut inner, add);
}

impl Body<'_> {
    /// 속성 패널에 보일 원본: 고른 클립의 원본, 없으면 프로젝트 패널에서 고른 원본.
    fn asset(&self) -> Option<&MediaAsset> {
        let project = &self.app.project;
        let from_clip = project
            .selection()
            .first()
            .and_then(|id| project.sequence()?.clip(*id))
            .and_then(|(_, clip)| project.asset(clip.asset));
        from_clip.or_else(|| self.app.chosen_asset())
    }

    /// 고른 클립(영상 쪽을 먼저)과 그 원본 이름.
    fn selected_clip(&self) -> Option<(katarina_core::Clip, String)> {
        let project = &self.app.project;
        let sequence = project.sequence()?;
        let clip = project
            .selection()
            .iter()
            .filter_map(|id| sequence.clip(*id))
            .min_by_key(|(track, _)| track.kind == katarina_core::TrackKind::Audio)
            .map(|(_, clip)| clip.clone())?;
        let name = project.asset(clip.asset).map(MediaAsset::name).unwrap_or_default();
        Some((clip, name))
    }

    /// 프로그램 모니터: 시퀀스를 보여 준다.
    fn program(&mut self, ui: &mut Ui) {
        // 편집점을 고르면 트림 모니터가 된다.
        if !self.app.edit_points.is_empty() {
            self.app.trim_monitor(ui);
            return;
        }
        let mut view = std::mem::replace(&mut self.app.program_view, MonitorView::new(MonitorKind::Program));
        // 재생 중에는 모션 상자를 감춘다.
        let motion = self
            .app
            .motion_target()
            .filter(|_| !self.app.playing() && self.app.preset_play_picture().is_none());
        let beyond = motion
            .filter(crate::transform_box::overflows)
            .and_then(|_| self.app.motion_still());
        let app = &*self.app;
        let sequence = app.project.sequence();
        let marks = app.project.sequence_marks();
        let error = app.snapshot.as_ref().and_then(|s| s.error.clone());
        // 프리셋 미리보기 중에는 그 화면을 보이고, 시퀀스의 자막과 모션 상자는 그리지 않는다.
        let preset_play = app.preset_play_picture();
        let captions = if preset_play.is_some() {
            Vec::new()
        } else {
            app.shown_captions()
        };
        let input = MonitorInput {
            texture: preset_play.map_or(app.texture.as_ref(), |(texture, _)| texture),
            picture: preset_play
                .map(|(_, size)| size)
                .or(sequence.map(|s| (s.output().width, s.output().height))),
            rate: sequence.map(|s| s.frame_rate()),
            position: app.project.playhead().0,
            total: app.project.duration(),
            marks: Marks {
                mark_in: marks.mark_in.map(|f| f.0),
                mark_out: marks.mark_out.map(|f| f.0),
            },
            playing: app.playing(),
            error: error.as_deref(),
            empty: t!("(시퀀스 없음)"),
            // 프로그램 모니터의 마커 추가 단추는 포커스와 상관없이 시퀀스 마커를 더한다.
            enabled: &|command| match command {
                Command::AddMarker => app.project.duration() > 0,
                _ => app.enabled(command),
            },
            drag: None,
            captions,
            motion,
            beyond,
            markers: app
                .project
                .active_sequence()
                .map(|id| app.ruler_markers(katarina_core::MarkerOwner::Sequence(id)))
                .unwrap_or_default(),
            cameras: app.camera_grid_input(),
            reference: app.comparison_input(),
        };
        let mut events = view.show(ui, &input);
        let picture = view.picture_rect();
        self.app.program_view = view;
        // 프리셋 미리보기 위에는 시퀀스의 모션 상자·마스크·그래픽 편집 대신 미리보는 프리셋을 알린다.
        if let (Some(picture), Some(name)) = (picture, self.app.preset_preview_name()) {
            super::preset_play::label(ui, picture, name);
        } else if let Some(picture) = picture {
            // 그래픽 레이어 편집(모니터 화면 위). 글자 레이어를 두 번 눌렀으면 모션 상자 대신 글자를 고친다.
            super::motion_path::draw(self.app, &ui.painter().with_clip_rect(picture), picture);
            let area = ui.max_rect().intersect(picture.expand(40.0));
            // 마스크 편집(고른 마스크, 펜)이 포인터를 받으면 그래픽 편집은 쉰다.
            if super::mask_overlay::show(self.app, ui, picture, area, self.actions) {
                events.retain(|e| !matches!(e, crate::monitor::MonitorEvent::PictureDoubleClicked(_)));
            } else if super::graphics_overlay::show(self.app, ui, picture, area, self.actions) {
                events.retain(|e| !matches!(e, crate::monitor::MonitorEvent::PictureDoubleClicked(_)));
            }
        }
        self.actions
            .extend(events.into_iter().map(|e| Action::Monitor(MonitorKind::Program, e)));
    }

    /// 소스 모니터: 프로젝트 패널이나 타임라인에서 두 번 누른 원본을 보여 준다.
    fn source(&mut self, ui: &mut Ui) {
        let mut view = std::mem::replace(&mut self.app.source_view, MonitorView::new(MonitorKind::Source));
        let app = &*self.app;
        let marks = app.source_frame_marks();
        let source = app.source.as_ref();
        let error = source.and_then(|s| s.snapshot.as_ref()).and_then(|s| s.error.clone());
        let input = MonitorInput {
            texture: source.and_then(|s| s.texture.as_ref()),
            picture: source.and_then(|s| s.picture).or(source.map(|_| (16, 9))),
            rate: source.map(|s| s.rate),
            position: source.map_or(0, |s| s.position()),
            total: source.map_or(0, |s| s.total),
            marks,
            playing: source.is_some_and(|s| s.playing()),
            error: error.as_deref(),
            empty: t!("(클립 없음)"),
            enabled: &|command| match command {
                Command::Insert | Command::Overwrite => app.project.sequence().is_some(),
                // 그림이 없는 원본(소리만)은 내보낼 프레임이 없다.
                Command::ExportFrame => source.is_some_and(|s| s.picture.is_some()),
                // 그래픽처럼 소스 마커가 없는 항목에는 더할 수 없다(FilmCraft와 같다).
                Command::AddMarker => source.is_some_and(|s| {
                    app.project
                        .markers_of(katarina_core::MarkerOwner::Source(s.asset))
                        .is_some()
                }),
                _ => true,
            },
            drag: source
                .filter(|_| app.project.sequence().is_some())
                .and_then(|s| app.project.asset(s.asset))
                .map(|a| (a.info.video.is_some(), a.info.audio.is_some())),
            captions: Vec::new(),
            motion: None,
            beyond: None,
            markers: source
                .map(|s| app.ruler_markers(katarina_core::MarkerOwner::Source(s.asset)))
                .unwrap_or_default(),
            cameras: None,
            reference: None,
        };
        let events = view.show(ui, &input);
        self.app.source_view = view;
        self.actions
            .extend(events.into_iter().map(|e| Action::Monitor(MonitorKind::Source, e)));
    }

    fn timeline(&mut self, ui: &mut Ui) {
        // 보는 시퀀스가 바뀌었으면 보던 시퀀스의 확대·스크롤을 기억하고 새 시퀀스의 것을 되살린다.
        let active = self.app.project.active_sequence();
        if self.app.timeline_sequence != active {
            if let Some(old) = self.app.timeline_sequence {
                self.app.timeline_views.insert(old, self.app.timeline.saved_view());
            }
            let saved = active.and_then(|id| self.app.timeline_views.get(&id).copied());
            self.app.timeline.show_sequence(saved);
            self.app.timeline_sequence = active;
        }
        // 열린 시퀀스마다 탭 하나. 그 아래가 타임라인이다.
        let full = ui.max_rect();
        let tabs: Vec<(katarina_core::AssetId, String)> = self
            .app
            .project
            .open_sequences()
            .iter()
            .filter_map(|id| Some((*id, self.app.project.sequence_by_id(*id)?.name.clone())))
            .collect();
        let strip = Rect::from_min_size(
            full.min,
            vec2(full.width(), if tabs.is_empty() { 0.0 } else { SEQUENCE_TABS_H }),
        );
        sequence_tabs(ui, strip, &tabs, active, self.actions);
        let body = Rect::from_min_max(pos2(full.left(), strip.bottom()), full.max);
        let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(body).id_salt("timeline-body"));
        inner.set_clip_rect(body.intersect(ui.clip_rect()));
        let ui = &mut inner;

        let playing = self.app.playing();
        let recording = self.app.voice_over_track();
        let behaviour = self.app.timeline_behaviour();
        let dropping = self.app.asset_drag.and_then(|drag| self.app.dropping(drag));
        // 고른 것 가운데 하나를 끌어 놓으면 고른 것 모두를 이어서 놓는다.
        let dragged = self
            .app
            .asset_drag
            .map_or_else(Vec::new, |drag| self.app.dragged_items(drag));
        let files = self.app.files_over().then(|| !self.app.dropped_files().is_empty());
        let owner = active.map(katarina_core::MarkerOwner::Sequence);
        let events = self.app.timeline.show(
            ui,
            TimelineInput {
                project: &self.app.project,
                overview: &mut self.app.overview,
                playing,
                tool: self.app.tool.in_timeline(),
                dropping,
                files,
                transition: self.app.transition_drag,
                effect: self.app.fx_drag,
                preset: self.app.preset_drag.as_deref(),
                template: self.app.templates.drag.is_some(),
                copied: !self.app.clipboard.is_empty(),
                source_open: self.app.source.is_some(),
                edit_points: &self.app.edit_points,
                render_bar: &self.app.render_files.bar,
                recording,
                behaviour,
            },
        );
        self.actions.extend(events.into_iter().filter_map(|event| {
            Some(match event {
                TimelineEvent::EditMarker(id) => Action::EditMarker(owner?, id),
                TimelineEvent::Seek(to) => Action::Seek(to),
                TimelineEvent::Select(clips) => Action::Select(clips),
                TimelineEvent::SelectEditPoint(point, add) => Action::SelectEditPoint(point, add),
                TimelineEvent::SelectGap(track, at) => Action::SelectGap(track, at),
                TimelineEvent::SelectTransition(id, add) => Action::SelectTransition(id, add),
                TimelineEvent::Command(command) => Action::Command(command),
                TimelineEvent::TransitionDuration(id) => Action::TransitionDuration(id),
                TimelineEvent::SelectCaption(id, add) => Action::SelectCaption(id, add),
                TimelineEvent::EditCaption(id) => Action::EditCaption(id),
                TimelineEvent::Edit(command) if dragged.len() > 1 && matches!(*command, EditCommand::Place { .. }) => {
                    Action::PlaceItems(command, dragged.clone())
                }
                TimelineEvent::Edit(command) => Action::Edit(command),
                TimelineEvent::EditDrag(command, first) => Action::EditDrag(command, first),
                TimelineEvent::Open(clip) => Action::OpenClipInSource(clip),
                TimelineEvent::DropFiles { at, video, audio } => Action::DropFiles(Some(super::file_drop::Place {
                    sequence: active?,
                    at,
                    video,
                    audio,
                })),
                TimelineEvent::DropTemplate(at, track) => Action::DropTemplate(at, track),
                TimelineEvent::RecordVoiceOver(track) => Action::RecordVoiceOver(Some(track)),
                TimelineEvent::Remix(clip, frames) => Action::RemixTo(clip, frames),
            })
        }));
    }

    /// 작업 내역: 처음 상태와 편집 단계들. 누르면 그 단계까지 반영한 상태로 간다.
    /// 되돌린 단계는 흐리게 보인다.
    fn history(&mut self, ui: &mut Ui) {
        let entries = self.app.project.history();
        let applied = entries.iter().filter(|e| e.applied).count();
        let rect = ui.max_rect().shrink2(vec2(6.0, 6.0));
        let mut inner = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(rect)
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .stick_to_bottom(true)
            .show(&mut inner, |ui| {
                let rows =
                    std::iter::once((t!("처음 상태"), true)).chain(entries.iter().map(|e| (t_dyn(e.label), e.applied)));
                for (index, (label, done)) in rows.enumerate() {
                    let (row, response) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::click());
                    let current = index == applied;
                    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::ListItem, true, current, label));
                    if current {
                        ui.painter().rect_filled(row, 0.0, theme::accent().gamma_multiply(0.45));
                    } else if response.hovered() {
                        ui.painter().rect_filled(row, 0.0, theme::row_selected());
                    }
                    ui.painter().text(
                        pos2(row.left() + 8.0, row.center().y),
                        Align2::LEFT_CENTER,
                        label,
                        theme::ui(12.0),
                        if done { theme::text() } else { theme::text_faint() },
                    );
                    if response.clicked() {
                        self.actions.push(Action::HistoryTo(index));
                    }
                }
            });
    }

    /// 도구 패널: 세로로 늘어선 도구 묶음 단추(32점, 4점 간격). 둘 이상인 묶음은 오른쪽 아래에
    /// 작은 삼각형이 있고, 오른쪽 단추로 누르거나 길게 누르면 펼쳐서 고른다(FilmCraft와 같다).
    fn tools(&mut self, ui: &mut Ui) {
        let full = ui.max_rect();
        let current = self.app.tool;
        for (i, group) in Tool::GROUPS.iter().enumerate() {
            // 묶음에서 보이는 도구: 고른 도구가 이 묶음에 있으면 그것, 아니면 마지막으로 쓴 것.
            let memory = eframe::egui::Id::unique(("tool-group", i));
            let remembered = ui.ctx().memory(|m| m.data.get_temp::<usize>(memory)).unwrap_or(0);
            let shown = group
                .iter()
                .position(|t| *t == current)
                .unwrap_or(remembered.min(group.len() - 1));
            if group.contains(&current) {
                ui.ctx().memory_mut(|m| m.data.insert_temp(memory, shown));
            }
            let tool = group[shown];
            let r = icons::square(pos2(full.center().x, full.min.y + 22.0 + 36.0 * i as f32), 32.0);
            let tip = shortcut_tip(ui.ctx(), tool, &self.app.keymap);
            let response = ui
                .interact(r, egui::Id::unique(("tool", i)), Sense::click())
                .on_hover_text(&tip);
            let active = current == tool;
            response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, active, &tip));
            if active {
                ui.painter().rect_filled(
                    Rect::from_center_size(r.center(), vec2(26.0, 26.0)),
                    4.0,
                    theme::accent(),
                );
            } else if response.hovered() {
                ui.painter().rect_filled(
                    Rect::from_center_size(r.center(), vec2(26.0, 26.0)),
                    4.0,
                    theme::hover(),
                );
            }
            icons::paint(
                ui.painter(),
                Rect::from_center_size(r.center(), vec2(17.0, 17.0)),
                tool.icon(),
                if active { Color32::WHITE } else { theme::text_dim() },
            );
            if group.len() > 1 {
                let corner = pos2(r.right() - 4.0, r.bottom() - 4.0);
                ui.painter().add(egui::Shape::convex_polygon(
                    vec![corner, pos2(corner.x - 5.0, corner.y), pos2(corner.x, corner.y - 5.0)],
                    theme::text_dim(),
                    Stroke::NONE,
                ));
                let long_press = response.is_pointer_button_down_on()
                    && ui.input(|i| i.pointer.press_start_time().is_some_and(|t| i.time - t > 0.35));
                if long_press || response.secondary_clicked() {
                    egui::Popup::open_id(ui.ctx(), memory.with("flyout"));
                }
                egui::Popup::menu(&response)
                    .id(memory.with("flyout"))
                    .open_memory(None)
                    .show(|ui| {
                        crate::theme::menu_style(ui.style_mut());
                        for (k, t) in group.iter().enumerate() {
                            let label = format!(
                                "{}  {}",
                                if *t == current { "✓" } else { "  " },
                                shortcut_tip(ui.ctx(), *t, &self.app.keymap)
                            );
                            if ui.button(label).clicked() {
                                ui.ctx().memory_mut(|m| m.data.insert_temp(memory, k));
                                self.actions.push(Action::Command(Command::Tool(*t)));
                            }
                        }
                    });
            }
            if response.clicked() {
                self.actions.push(Action::Command(Command::Tool(tool)));
            }
        }
    }

    /// 속성: 선택한 클립(없으면 프로젝트의 영상)의 원본 정보.
    fn properties(&mut self, ui: &mut Ui) {
        // 그래픽 클립을 고르면 기본 그래픽과 같은 편집(FilmCraft와 같다).
        if super::graphics::selected_graphic(self.app).is_some() {
            super::graphics_panel::show(self.app, ui, self.actions);
            return;
        }
        let Some(asset) = self.asset() else {
            empty(ui, t!("선택한 항목이 없습니다."));
            return;
        };
        let info = asset.info.clone();
        let (start, tape) = (asset.start_timecode().map(str::to_string), asset.tape_name.clone());
        // 합성 항목은 파일이 없어 그 이름만 보인다.
        let title = match info.synthetic {
            Some(_) => asset.name(),
            None => info.path.file_name().unwrap_or_default().to_string_lossy().into_owned(),
        };
        padded(ui, |ui| {
            ui.label(RichText::new(title).font(theme::semibold(13.0)).color(theme::text()));
            if let Some(folder) = info.path.parent().filter(|_| info.synthetic.is_none()) {
                ui.add(
                    egui::Label::new(
                        RichText::new(folder.display().to_string())
                            .size(11.0)
                            .color(theme::text_faint()),
                    )
                    .truncate(),
                );
            }
            let sequence_rate = self.app.project.sequence().map(|s| s.frame_rate());
            let (rate, frames) = super::project_panel::media_length(&info, sequence_rate);
            section(ui, t!("비디오"));
            match &info.video {
                Some(video) => {
                    row(ui, t!("해상도"), format!("{} × {}", video.width, video.height));
                    if info.kind == MediaKind::Still {
                        row(ui, t!("종류"), t!("사진").to_string());
                    } else if info.image_sequence.is_some() {
                        row(ui, t!("종류"), t!("이미지 시퀀스").to_string());
                        row(ui, t!("프레임 속도"), text::frame_rate(info.frame_rate));
                    } else {
                        row(ui, t!("프레임 속도"), text::frame_rate(info.frame_rate));
                    }
                    match info.synthetic {
                        Some(kind) => row(ui, t!("종류"), t_dyn(kind.default_name()).to_string()),
                        None => row(
                            ui,
                            t!("코덱"),
                            format!("{} · {}", video.codec.to_uppercase(), video.pix_fmt),
                        ),
                    }
                }
                None => {
                    ui.label(RichText::new(t!("비디오 없음")).color(theme::text_dim()));
                }
            }
            row(ui, t!("미디어 지속 시간"), smpte(frames, rate));
            // 클립 수정 ▸ 타임코드로 정한 값(없으면 파일의 것)과 테이프 이름.
            if let Some(start) = start {
                row(ui, t!("시작 타임코드"), start);
            }
            if let Some(tape) = tape {
                row(ui, t!("테이프 이름"), tape);
            }
            section(ui, t!("오디오"));
            match &info.audio {
                Some(audio) => {
                    row(ui, t!("샘플 속도"), format!("{} Hz", audio.sample_rate));
                    row(ui, t!("채널"), tf!("{channels}채널", channels = audio.channels));
                    // 합성 항목의 소리는 파일이 아니라 코덱이 없다.
                    if info.synthetic.is_none() {
                        row(ui, t!("코덱"), audio.codec.to_uppercase());
                    }
                }
                None => {
                    ui.label(RichText::new(t!("오디오 없음")).color(theme::text_dim()));
                }
            }
            for notice in &info.notices {
                ui.add_space(4.0);
                ui.colored_label(theme::WARNING, text::notice(notice));
            }
        });
    }

    /// 효과 컨트롤: 선택한 클립의 소스·시퀀스 이름과 시간 정보.
    fn effect_controls(&mut self, ui: &mut Ui) {
        let (Some(sequence), Some((clip, name))) = (self.app.project.sequence(), self.selected_clip()) else {
            empty(ui, t!("선택한 클립이 없습니다."));
            return;
        };
        let rate = sequence.frame_rate();
        // 소리 파일은 시퀀스의 프레임으로 센다(원본의 격자가 샘플이다).
        let source_rate = self
            .app
            .project
            .asset(clip.asset)
            .filter(|a| a.info.kind != MediaKind::AudioOnly)
            .map_or(rate, |a| a.info.frame_rate);
        let (start, source_in, source_out) = (
            clip.start,
            source_rate.tick_to_frame(clip.source_in),
            source_rate.tick_to_frame(clip.source_out(rate)),
        );
        // 효과 패널에서 끌어 온 효과를 놓으면 보이는 클립(비디오 효과는 영상 클립, 오디오 효과는 그 소리 클립)에
        // 적용한다. 놓을 수 있으면 패널에 파란 테두리를 그린다(FilmCraft와 같다).
        if let Some(kind) = self.app.fx_drag {
            let area = ui.max_rect();
            let hovering = ui.input(|i| i.pointer.hover_pos()).is_some_and(|p| area.contains(p));
            let target = self
                .app
                .project
                .selection()
                .iter()
                .copied()
                .find(|id| sequence.clip(*id).is_some_and(|(t, _)| t.kind == kind.track()));
            if let (true, Some(target)) = (hovering, target) {
                ui.painter().rect_stroke(
                    area.shrink(1.0),
                    2.0,
                    Stroke::new(2.0, theme::accent()),
                    egui::StrokeKind::Inside,
                );
                if ui.input(|i| i.pointer.any_released()) {
                    self.actions
                        .push(Action::Edit(Box::new(katarina_core::EditCommand::ApplyFx {
                            clips: vec![target],
                            kind,
                        })));
                }
            }
        }
        // 끌어 온 효과 사전 설정도 그렇다(연결된 영상과 소리 클립에 저마다 맞는 부분이 간다).
        if let Some(preset) = &self.app.preset_drag {
            let area = ui.max_rect();
            let hovering = ui.input(|i| i.pointer.hover_pos()).is_some_and(|p| area.contains(p));
            let target = self
                .app
                .project
                .selection()
                .iter()
                .copied()
                .find(|id| sequence.clip(*id).is_some_and(|(t, _)| preset.applies_to(t.kind)));
            if let (true, Some(target)) = (hovering, target) {
                ui.painter().rect_stroke(
                    area.shrink(1.0),
                    2.0,
                    Stroke::new(2.0, theme::accent()),
                    egui::StrokeKind::Inside,
                );
                if ui.input(|i| i.pointer.any_released()) {
                    self.actions
                        .push(Action::Edit(Box::new(katarina_core::EditCommand::ApplyPreset {
                            clips: vec![target],
                            preset: preset.clone(),
                        })));
                }
            }
        }
        let (app, actions) = (&*self.app, &mut *self.actions);
        padded(ui, |ui| {
            ui.horizontal(|ui| {
                for label in [tf!("소스 · {name}", name), tf!("시퀀스 · {name}", name)] {
                    let galley = ui.painter().layout_no_wrap(label, theme::ui(11.0), theme::text());
                    let (rect, _) = ui.allocate_exact_size(galley.size() + vec2(16.0, 8.0), Sense::hover());
                    ui.painter()
                        .rect_filled(rect, 10.0, Color32::from_rgb(0x3a, 0x3a, 0x3a));
                    ui.painter()
                        .galley(rect.center() - galley.size() / 2.0, galley, theme::text());
                }
            });
            super::effect_controls::show(ui, app, actions);
            section(ui, t!("클립"));
            row(ui, t!("시퀀스 시작"), smpte(start.0, rate));
            row(ui, t!("시퀀스 끝"), smpte(clip.end().0, rate));
            row(ui, t!("지속 시간"), smpte(clip.frames, rate));
            row(ui, t!("소스 시작"), smpte(source_in, source_rate));
            row(ui, t!("소스 끝"), smpte(source_out, source_rate));
        });
    }

    /// 정보: 시퀀스와 선택한 클립의 요약.
    fn info(&mut self, ui: &mut Ui) {
        let Some(sequence) = self.app.project.sequence() else {
            empty(ui, t!("시퀀스가 없습니다."));
            return;
        };
        let rate = sequence.frame_rate();
        let (name, duration, clips, playhead) = (
            sequence.name.clone(),
            sequence.duration(),
            sequence.clips().count(),
            self.app.project.playhead().0,
        );
        let selected = self.selected_clip();
        padded(ui, |ui| {
            section(ui, &name);
            row(ui, t!("재생 헤드"), smpte(playhead, rate));
            row(ui, t!("지속 시간"), smpte(duration, rate));
            row(ui, tc!("count", "클립"), tf!("{clips}개", clips));
            if let Some((clip, name)) = selected {
                section(ui, &name);
                row(ui, t!("시작"), smpte(clip.start.0, rate));
                row(ui, t!("끝"), smpte(clip.end().0, rate));
                row(ui, t!("지속 시간"), smpte(clip.frames, rate));
            }
        });
    }
}
