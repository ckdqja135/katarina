//! 편집 화면의 패널 본문.
//!
//! 모양은 FilmCraft의 패널(`crates/ui-egui/src/panels/`)을 따른다. 1B에서 아직 채우지 않은
//! 패널(소스 모니터, 작업 내역, 오디오 미터)은 내용이 없을 때의 모습으로 그린다.

use eframe::egui::{self, Align2, Color32, Rect, RichText, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use katarina_core::{FrameRate, MediaAsset, MediaInfo, MediaKind, SeqFrame};

use super::{Action, KatarinaApp};
use crate::dock::{Panel, PanelBody};
use crate::icons::{self, Icon};
use crate::menu::Command;
use crate::text::{self, smpte};
use crate::theme;
use crate::timeline::{TimelineEvent, TimelineInput, Tool};

/// 도구 이름과 단축키("선택 도구 (V)").
fn shortcut_tip(tool: Tool) -> String {
    match tool.command().shortcut() {
        Some(s) => format!("{} ({})", tool.name(), shortcut_text(s)),
        None => tool.name().to_string(),
    }
}

fn shortcut_text(s: egui::KeyboardShortcut) -> String {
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
            Panel::Project => self.project(ui),
            Panel::Info => self.info(ui),
            Panel::History => self.history(ui),
            Panel::Tools => self.tools(ui),
            Panel::Timeline => self.timeline(ui),
            Panel::AudioMeters => meters(ui),
            Panel::Source => self.source(ui),
            Panel::EffectControls => self.effect_controls(ui),
            Panel::Program => self.program(ui),
            Panel::Properties => self.properties(ui),
        }
    }
}

/// 패널 가운데의 흐린 안내 문구.
fn empty(ui: &mut Ui, message: &str) {
    let rect = ui.max_rect();
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        message,
        theme::ui(12.0),
        theme::TEXT_FAINT,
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
        cell(ui, 110.0, RichText::new(name).color(theme::TEXT_DIM));
        ui.label(RichText::new(value.into()).color(theme::TIMECODE));
    });
}

fn section(ui: &mut Ui, title: &str) {
    ui.add_space(6.0);
    ui.label(RichText::new(title).font(theme::semibold(12.0)).color(theme::TEXT));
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

    /// 프로젝트 패널: 프로젝트 이름과 항목 수, 검색, 목록(열 머리글과 영상 행).
    fn project(&mut self, ui: &mut Ui) {
        let rect = ui.max_rect().shrink2(vec2(10.0, 6.0));
        let mut ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(rect)
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        let count = self.app.project.assets().len();
        let project_name = self
            .app
            .project_path
            .as_ref()
            .and_then(|p| p.file_name())
            .map_or_else(|| "제목 없음".to_string(), |n| n.to_string_lossy().into_owned());
        ui.horizontal(|ui| {
            ui.label(RichText::new(project_name).size(11.0).color(theme::TEXT_DIM));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    RichText::new(format!("{count}개 항목"))
                        .size(11.0)
                        .color(theme::TEXT_DIM),
                );
            });
        });
        ui.add(
            egui::TextEdit::singleline(&mut self.app.project_search)
                .hint_text("검색")
                .desired_width(f32::INFINITY),
        );
        ui.add_space(4.0);

        let columns = [
            "이름",
            "프레임 속도",
            "미디어 시작",
            "미디어 끝",
            "미디어 지속 시간",
            "비디오 정보",
            "오디오 정보",
        ];
        let widths = [180.0, 80.0, 90.0, 90.0, 110.0, 150.0, 150.0];
        let search = self.app.project_search.trim().to_lowercase();
        let chosen = self.app.chosen_asset().map(|a| a.id);
        let sequence_rate = self.app.project.sequence().map(|s| s.frame_rate());
        let rows: Vec<(katarina_core::AssetId, [String; 7])> = self
            .app
            .project
            .assets()
            .iter()
            .filter_map(|asset| {
                let info = &asset.info;
                let name = info.path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                if !search.is_empty() && !name.to_lowercase().contains(&search) {
                    return None;
                }
                let (rate, frames) = media_length(info, sequence_rate);
                let audio = info.audio.as_ref().map_or_else(
                    || "없음".to_string(),
                    |a| format!("{} Hz · {}채널", a.sample_rate, a.channels),
                );
                let video = info.video.as_ref().map_or_else(
                    || "없음".to_string(),
                    |v| format!("{}×{} · {}", v.width, v.height, v.codec.to_uppercase()),
                );
                let frame_rate = match info.kind {
                    MediaKind::AudioOnly => format!("{} Hz", info.frame_rate.num()),
                    _ => text::frame_rate(info.frame_rate),
                };
                Some((
                    asset.id,
                    [
                        name,
                        frame_rate,
                        smpte(0, rate),
                        smpte(frames - 1, rate),
                        smpte(frames, rate),
                        video,
                        audio,
                    ],
                ))
            })
            .collect();
        egui::ScrollArea::both()
            .auto_shrink([false, false])
            .show(&mut ui, |ui| {
                // 열 머리글.
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    ui.add_space(4.0);
                    for (title, width) in columns.iter().zip(widths) {
                        cell(ui, width, RichText::new(*title).size(11.0).color(theme::TEXT_DIM));
                    }
                });
                let line = ui.cursor().top();
                ui.painter()
                    .hline(ui.max_rect().x_range(), line, Stroke::new(1.0, theme::SEPARATOR));
                for (asset, cells) in &rows {
                    // 누르면 그 원본을 고른다(삽입·덮어쓰기에 쓴다).
                    let (row_rect, response) =
                        ui.allocate_exact_size(vec2(widths.iter().sum::<f32>() + 42.0, 22.0), Sense::click());
                    let selected = chosen == Some(*asset);
                    response
                        .widget_info(|| egui::WidgetInfo::selected(egui::Role::ListItem, true, selected, &cells[0]));
                    if selected {
                        ui.painter()
                            .rect_filled(row_rect, 0.0, theme::ACCENT.gamma_multiply(0.45));
                    } else if response.hovered() {
                        ui.painter().rect_filled(row_rect, 0.0, theme::ROW_SELECTED);
                    }
                    if response.clicked() {
                        self.actions.push(Action::ChooseAsset(*asset));
                    }
                    let mut x = row_rect.left() + 4.0;
                    for (i, (cell, width)) in cells.iter().zip(widths).enumerate() {
                        let cell_rect =
                            Rect::from_min_size(pos2(x, row_rect.top()), vec2(width - 6.0, row_rect.height()));
                        let painter = ui.painter().with_clip_rect(cell_rect.intersect(ui.clip_rect()));
                        let mut text_x = x;
                        if i == 0 {
                            let chip = Rect::from_center_size(pos2(x + 5.0, row_rect.center().y), vec2(9.0, 9.0));
                            painter.rect_filled(chip, 2.0, theme::LABEL_MOVIE);
                            text_x += 16.0;
                        }
                        painter.text(
                            pos2(text_x, row_rect.center().y),
                            Align2::LEFT_CENTER,
                            cell,
                            theme::ui(11.5),
                            if i == 0 { theme::TEXT } else { theme::TEXT_DIM },
                        );
                        x += width + 6.0;
                    }
                }
                // 빈 곳을 두 번 누르면 가져오기(프리미어·FilmCraft와 같다).
                let rest = ui.available_rect_before_wrap();
                let response = ui.allocate_rect(rest, Sense::click());
                if rows.is_empty() && count == 0 {
                    ui.painter().text(
                        rest.center_top() + vec2(0.0, 40.0),
                        Align2::CENTER_CENTER,
                        "미디어를 가져오려면 여기를 두 번 누르세요",
                        theme::ui(12.0),
                        theme::TEXT_FAINT,
                    );
                }
                if response.double_clicked() {
                    self.actions.push(Action::Command(Command::Import));
                }
            });
    }

    /// 프로그램 모니터: 화면, 타임코드 줄, 작은 스크럽 막대, 재생 단추 줄.
    fn program(&mut self, ui: &mut Ui) {
        let full = ui.max_rect();
        let controls_height = 30.0 + 14.0 + 34.0;
        let picture = Rect::from_min_max(
            full.min,
            pos2(full.max.x, (full.max.y - controls_height).max(full.min.y + 40.0)),
        );
        let painter = ui.painter().clone();
        painter.rect_filled(picture, 0.0, theme::PANEL_BG);
        let inner = picture.shrink(8.0);
        match &self.app.texture {
            Some(texture) => {
                // 비율을 유지한 채 영역에 맞춘다(맞춤).
                let image = texture.resolution_vec2();
                let scale = (inner.width() / image.x).min(inner.height() / image.y);
                let target = Rect::from_center_size(inner.center(), image * scale);
                painter.rect_filled(target, 0.0, theme::MONITOR_BG);
                painter.image(
                    texture.id(),
                    target,
                    Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                    Color32::WHITE,
                );
            }
            None => {
                let size = self
                    .asset()
                    .and_then(|a| a.info.video.as_ref())
                    .map_or(vec2(16.0, 9.0), |v| vec2(v.width as f32, v.height as f32));
                let scale = (inner.width() / size.x).min(inner.height() / size.y);
                painter.rect_filled(
                    Rect::from_center_size(inner.center(), size * scale),
                    0.0,
                    theme::MONITOR_BG,
                );
            }
        }
        if let Some(error) = self.app.snapshot.as_ref().and_then(|s| s.error.as_ref()) {
            let first_line = error.lines().next().unwrap_or_default();
            painter.text(
                inner.center_bottom() - vec2(0.0, 12.0),
                Align2::CENTER_BOTTOM,
                format!("미리보기를 표시하지 못했습니다: {first_line}"),
                theme::ui(12.0),
                theme::DANGER,
            );
        }

        let rate = self.app.project.sequence().map(|s| s.output().frame_rate);
        let (at, total) = (self.app.project.playhead().0, self.app.project.duration());
        let line = Rect::from_min_size(pos2(full.min.x, picture.max.y), vec2(full.width(), 30.0));
        if let Some(rate) = rate {
            painter.text(
                pos2(line.min.x + 10.0, line.center().y),
                Align2::LEFT_CENTER,
                smpte(at, rate),
                theme::timecode(),
                theme::TIMECODE,
            );
            painter.text(
                pos2(line.max.x - 10.0, line.center().y),
                Align2::RIGHT_CENTER,
                smpte(total, rate),
                theme::timecode(),
                theme::TEXT,
            );
        }

        // 작은 스크럽 막대: 누르거나 끌어서 재생 헤드를 옮긴다.
        let scrub = Rect::from_min_size(pos2(full.min.x + 10.0, line.max.y), vec2(full.width() - 20.0, 14.0));
        painter.hline(scrub.x_range(), scrub.top() + 1.0, Stroke::new(1.0, theme::SEPARATOR));
        if total > 0 {
            let x = scrub.left() + scrub.width() * (at as f32 / total as f32);
            painter.add(egui::Shape::convex_polygon(
                vec![
                    pos2(x - 5.0, scrub.top() - 3.0),
                    pos2(x + 5.0, scrub.top() - 3.0),
                    pos2(x, scrub.top() + 6.0),
                ],
                theme::PLAYHEAD,
                Stroke::NONE,
            ));
            let response = ui.interact(scrub, egui::Id::unique("program-scrub"), Sense::click_and_drag());
            if let Some(p) = response
                .interact_pointer_pos()
                .filter(|_| response.clicked() || response.dragged())
            {
                let fraction = ((p.x - scrub.left()) / scrub.width()).clamp(0.0, 1.0);
                self.actions
                    .push(Action::Seek(SeqFrame((fraction * total as f32).floor() as i64)));
            }
        }

        // 재생 단추 줄.
        let transport = Rect::from_min_max(pos2(full.min.x, scrub.max.y), full.max);
        let has_content = total > 0 && self.app.player.is_some();
        let playing = self.app.playing();
        let buttons = [
            (Icon::GoToStart, Command::GoToStart, "시퀀스 시작으로 이동 (Home)"),
            (Icon::StepBack, Command::StepBack, "1프레임 뒤로 (←)"),
            (
                if playing { Icon::Pause } else { Icon::Play },
                Command::PlayStop,
                "재생/정지 (Space)",
            ),
            (Icon::StepForward, Command::StepForward, "1프레임 앞으로 (→)"),
            (Icon::GoToEnd, Command::GoToEnd, "시퀀스 끝으로 이동 (End)"),
        ];
        let pitch = 30.0;
        let start = transport.center().x - pitch * (buttons.len() as f32 - 1.0) / 2.0;
        for (i, (icon, command, tip)) in buttons.into_iter().enumerate() {
            let r = icons::square(pos2(start + pitch * i as f32, transport.min.y + 15.0), 24.0);
            let response = ui
                .interact(r, egui::Id::unique(("program-transport", i)), Sense::click())
                .on_hover_text(tip);
            response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, has_content, tip));
            if response.hovered() && has_content {
                painter.rect_filled(r, 4.0, theme::HOVER);
            }
            let color = if has_content { theme::TEXT } else { theme::TEXT_FAINT };
            icons::paint(&painter, r.shrink(4.0), icon, color);
            if response.clicked() && has_content {
                self.actions.push(Action::Command(command));
            }
        }
    }

    /// 소스 모니터. 1B 뒷부분에서 프로젝트의 영상을 두 번 누르면 여기에 연다.
    fn source(&mut self, ui: &mut Ui) {
        let full = ui.max_rect();
        let picture = Rect::from_min_max(full.min, pos2(full.max.x, (full.max.y - 78.0).max(full.min.y + 40.0)));
        ui.painter().rect_filled(picture.shrink(8.0), 0.0, theme::MONITOR_BG);
        ui.painter().text(
            picture.center(),
            Align2::CENTER_CENTER,
            "(클립 없음)",
            theme::ui(12.0),
            theme::TEXT_FAINT,
        );
    }

    fn timeline(&mut self, ui: &mut Ui) {
        let playing = self.app.playing();
        let events = self.app.timeline.show(
            ui,
            TimelineInput {
                project: &self.app.project,
                playing,
                tool: self.app.tool,
            },
        );
        self.actions.extend(events.into_iter().map(|event| match event {
            TimelineEvent::Seek(to) => Action::Seek(to),
            TimelineEvent::Select(clips) => Action::Select(clips),
            TimelineEvent::Edit(command) => Action::Edit(command),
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
                let rows = std::iter::once(("처음 상태", true)).chain(entries.iter().map(|e| (e.label, e.applied)));
                for (index, (label, done)) in rows.enumerate() {
                    let (row, response) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::click());
                    let current = index == applied;
                    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::ListItem, true, current, label));
                    if current {
                        ui.painter().rect_filled(row, 0.0, theme::ACCENT.gamma_multiply(0.45));
                    } else if response.hovered() {
                        ui.painter().rect_filled(row, 0.0, theme::ROW_SELECTED);
                    }
                    ui.painter().text(
                        pos2(row.left() + 8.0, row.center().y),
                        Align2::LEFT_CENTER,
                        label,
                        theme::ui(12.0),
                        if done { theme::TEXT } else { theme::TEXT_FAINT },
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
            let tip = shortcut_tip(tool);
            let response = ui
                .interact(r, egui::Id::unique(("tool", i)), Sense::click())
                .on_hover_text(&tip);
            let active = current == tool;
            response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, active, &tip));
            if active {
                ui.painter()
                    .rect_filled(Rect::from_center_size(r.center(), vec2(26.0, 26.0)), 4.0, theme::ACCENT);
            } else if response.hovered() {
                ui.painter()
                    .rect_filled(Rect::from_center_size(r.center(), vec2(26.0, 26.0)), 4.0, theme::HOVER);
            }
            icons::paint(
                ui.painter(),
                Rect::from_center_size(r.center(), vec2(17.0, 17.0)),
                tool.icon(),
                if active { Color32::WHITE } else { theme::TEXT_DIM },
            );
            if group.len() > 1 {
                let corner = pos2(r.right() - 4.0, r.bottom() - 4.0);
                ui.painter().add(egui::Shape::convex_polygon(
                    vec![corner, pos2(corner.x - 5.0, corner.y), pos2(corner.x, corner.y - 5.0)],
                    theme::TEXT_DIM,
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
                            let label = format!("{}  {}", if *t == current { "✓" } else { "  " }, shortcut_tip(*t));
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
        let Some(asset) = self.asset() else {
            empty(ui, "선택한 항목이 없습니다.");
            return;
        };
        let info = asset.info.clone();
        padded(ui, |ui| {
            ui.label(
                RichText::new(info.path.file_name().unwrap_or_default().to_string_lossy())
                    .font(theme::semibold(13.0))
                    .color(theme::TEXT),
            );
            if let Some(folder) = info.path.parent() {
                ui.add(
                    egui::Label::new(
                        RichText::new(folder.display().to_string())
                            .size(11.0)
                            .color(theme::TEXT_FAINT),
                    )
                    .truncate(),
                );
            }
            let sequence_rate = self.app.project.sequence().map(|s| s.frame_rate());
            let (rate, frames) = media_length(&info, sequence_rate);
            section(ui, "비디오");
            match &info.video {
                Some(video) => {
                    row(ui, "해상도", format!("{} × {}", video.width, video.height));
                    if info.kind == MediaKind::Still {
                        row(ui, "종류", "사진".to_string());
                    } else {
                        row(ui, "프레임 속도", text::frame_rate(info.frame_rate));
                    }
                    row(
                        ui,
                        "코덱",
                        format!("{} · {}", video.codec.to_uppercase(), video.pix_fmt),
                    );
                }
                None => {
                    ui.label(RichText::new("비디오 없음").color(theme::TEXT_DIM));
                }
            }
            row(ui, "미디어 지속 시간", smpte(frames, rate));
            section(ui, "오디오");
            match &info.audio {
                Some(audio) => {
                    row(ui, "샘플 속도", format!("{} Hz", audio.sample_rate));
                    row(ui, "채널", format!("{}채널", audio.channels));
                    row(ui, "코덱", audio.codec.to_uppercase());
                }
                None => {
                    ui.label(RichText::new("오디오 없음").color(theme::TEXT_DIM));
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
            empty(ui, "선택한 클립이 없습니다.");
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
        padded(ui, |ui| {
            ui.horizontal(|ui| {
                for label in [format!("소스 · {name}"), format!("시퀀스 · {name}")] {
                    let galley = ui.painter().layout_no_wrap(label, theme::ui(11.0), theme::TEXT);
                    let (rect, _) = ui.allocate_exact_size(galley.size() + vec2(16.0, 8.0), Sense::hover());
                    ui.painter()
                        .rect_filled(rect, 10.0, Color32::from_rgb(0x3a, 0x3a, 0x3a));
                    ui.painter()
                        .galley(rect.center() - galley.size() / 2.0, galley, theme::TEXT);
                }
            });
            section(ui, "클립");
            row(ui, "시퀀스 시작", smpte(start.0, rate));
            row(ui, "시퀀스 끝", smpte(clip.end().0, rate));
            row(ui, "지속 시간", smpte(clip.frames, rate));
            row(ui, "소스 시작", smpte(source_in, source_rate));
            row(ui, "소스 끝", smpte(source_out, source_rate));
        });
    }

    /// 정보: 시퀀스와 선택한 클립의 요약.
    fn info(&mut self, ui: &mut Ui) {
        let Some(sequence) = self.app.project.sequence() else {
            empty(ui, "시퀀스가 없습니다.");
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
            row(ui, "재생 헤드", smpte(playhead, rate));
            row(ui, "지속 시간", smpte(duration, rate));
            row(ui, "클립", format!("{clips}개"));
            if let Some((clip, name)) = selected {
                section(ui, &name);
                row(ui, "시작", smpte(clip.start.0, rate));
                row(ui, "끝", smpte(clip.end().0, rate));
                row(ui, "지속 시간", smpte(clip.frames, rate));
            }
        });
    }
}

/// 오디오 미터: 왼쪽에 dB 눈금, 오른쪽에 좌우 두 줄. 재생 레벨은 1B 뒷부분에서 연결한다.
fn meters(ui: &mut Ui) {
    let full = ui.max_rect().shrink2(vec2(8.0, 10.0));
    let painter = ui.painter();
    let scale = Rect::from_min_max(full.min, pos2(full.min.x + 26.0, full.max.y - 16.0));
    for db in (0..=60).step_by(6) {
        let y = scale.top() + scale.height() * db as f32 / 60.0;
        painter.text(
            pos2(scale.right() - 2.0, y),
            Align2::RIGHT_CENTER,
            if db == 0 { "0".to_string() } else { format!("-{db}") },
            theme::ui(9.0),
            theme::TEXT_FAINT,
        );
    }
    let bars = Rect::from_min_max(pos2(scale.right() + 6.0, scale.top()), pos2(full.max.x, scale.bottom()));
    let width = (bars.width() - 4.0) / 2.0;
    for i in 0..2 {
        let bar = Rect::from_min_size(
            pos2(bars.left() + i as f32 * (width + 4.0), bars.top()),
            vec2(width, bars.height()),
        );
        painter.rect_filled(bar, 0.0, theme::METER_BG);
        painter.rect_stroke(bar, 0.0, Stroke::new(1.0, theme::SEPARATOR), StrokeKind::Inside);
    }
}

/// 원본 길이를 보여 줄 격자와 프레임 수. 영상은 원본의 프레임 레이트, 사진은 기본 길이(5초),
/// 소리 파일은 시퀀스(없으면 30fps)의 프레임으로 센다.
fn media_length(info: &MediaInfo, sequence_rate: Option<FrameRate>) -> (FrameRate, i64) {
    match info.kind {
        MediaKind::Movie => (info.frame_rate, info.frame_count),
        MediaKind::Still => (info.frame_rate, info.placement_frames(info.frame_rate)),
        MediaKind::AudioOnly => {
            let rate = sequence_rate.unwrap_or(FrameRate::new(30, 1).expect("valid"));
            (rate, info.placement_frames(rate))
        }
    }
}
