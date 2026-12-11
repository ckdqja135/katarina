//! 마커 편집 대화상자(FilmCraft `crates/ui-egui/src/panels/marker_properties.rs`)와 마커 ▸ 플래시 큐 마커 추가…의
//! 작은 대화상자(`panels/menu_dialogs.rs`).
//!
//! - 눈금자·모니터·마커 패널에서 마커를 두 번 누르거나 마커 메뉴의 마커 편집…으로 연다. 한 번에 마커 하나.
//! - 이름, 작성자, 시간, 길이(범위 마커), 메모, 색, 종류(웹 링크면 URL)를 고친다. 완료하면 바뀐 것 모두를 한 단계
//!   (마커 편집)로 쓰고, 바뀐 것이 없으면 작업 내역에 남지 않는다.
//! - 이전·다음은 지금 마커를 저장하고 이웃 마커를 연다(시간, 같으면 번호 순). 잘못된 값이 있으면 옮기지 않는다.
//! - 손대지 않은 시간 칸은 원래 시각을 그대로 둔다.
//! - 열어 둔 동안 다른 곳에서 마커가 바뀌거나 지워지면 닫고 알린다.

use eframe::egui::{self, Color32, Key, RichText, Sense, Stroke, Ui, vec2};
use katarina_core::{
    EditCommand, EditError, FrameRate, Label, MARKER_URL_MAX, Marker, MarkerChange, MarkerColor, MarkerId, MarkerKind,
    MarkerOwner, MediaKind, Tick, web_url,
};
use katarina_i18n::{t, tf};

use super::{Action, KatarinaApp, MessageKind};
use crate::icons::{self, Icon};
use crate::text::smpte;
use crate::theme;

/// 대화상자의 입력.
#[derive(Clone, Debug)]
pub(super) struct MarkerDraft {
    owner: MarkerOwner,
    marker: MarkerId,
    /// 연 때의 마커(틱). 다른 곳에서 바뀌거나 지워지면 대화상자를 닫는다.
    original: Marker<Tick>,
    time: String,
    initial_time: String,
    duration: String,
    initial_duration: String,
    /// 길이(범위 마커)를 켰는지.
    range: bool,
    name: String,
    author: String,
    comment: String,
    url: String,
    kind: MarkerKind,
    color: MarkerColor,
    error: String,
    focus_name: bool,
}

/// 주인의 마커를 보이는 데 필요한 것: 제목("시퀀스: 이름"), 화면의 프레임 레이트, 마커(틱).
pub(super) struct OwnerMarkers {
    pub title: String,
    pub rate: FrameRate,
    pub markers: Vec<Marker<Tick>>,
}

impl OwnerMarkers {
    /// 마커의 시작과 길이를 화면 프레임으로.
    pub fn frames(&self, m: &Marker<Tick>) -> (i64, i64) {
        let at = self.rate.tick_to_frame(m.at);
        (at, self.rate.tick_to_frame(Tick(m.at.0 + m.len)) - at)
    }
}

/// 대화상자의 단추.
enum Choice {
    Done,
    Cancel,
    Delete,
    Navigate(Marker<Tick>),
}

/// 시간 칸에 보이는 타임코드: 드롭 프레임도 `:`로, 1초가 100프레임 이상이면 프레임은 세 자리(FilmCraft와 같다).
fn field_timecode(frame: i64, rate: FrameRate) -> String {
    let text = smpte(frame, rate).replace(';', ":");
    if nominal(rate) >= 100 {
        let (head, frames) = text.rsplit_once(':').expect("four fields");
        format!("{head}:{frames:0>3}")
    } else {
        text
    }
}

fn nominal(rate: FrameRate) -> i64 {
    (rate.as_f64().round() as i64).max(1)
}

/// `HH:MM:SS:FF`(프레임이 세 자리인 레이트는 `HH:MM:SS:FFF`)를 프레임으로. 모든 칸이 차 있어야 하고, 넘친 값과
/// 드롭 프레임이 건너뛰는 번호는 받지 않는다(FilmCraft `parse_marker_timecode`와 같다).
fn parse_timecode(value: &str, rate: FrameRate) -> Option<i64> {
    let length = if nominal(rate) >= 100 { 12 } else { 11 };
    let shaped = value.len() == length
        && value.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 2 | 5 | 8) {
                b == b':'
            } else {
                b.is_ascii_digit()
            }
        });
    if !shaped {
        return None;
    }
    let frame = crate::text::parse_smpte(value, rate)?;
    let fields = |text: &str| -> Vec<Option<u32>> { text.split([':', ';']).map(|s| s.parse().ok()).collect() };
    (fields(&smpte(frame, rate)) == fields(value)).then_some(frame)
}

impl MarkerDraft {
    fn of(owner: MarkerOwner, marker: &Marker<Tick>, rate: FrameRate) -> Self {
        let at = rate.tick_to_frame(marker.at);
        let len = rate.tick_to_frame(Tick(marker.at.0 + marker.len)) - at;
        let (time, duration) = (field_timecode(at, rate), field_timecode(len, rate));
        Self {
            owner,
            marker: marker.id,
            original: marker.clone(),
            initial_time: time.clone(),
            initial_duration: duration.clone(),
            time,
            duration,
            range: marker.len > 0,
            name: marker.name.clone(),
            author: marker.author.clone(),
            comment: marker.comment.clone(),
            url: marker.url.clone(),
            kind: marker.kind,
            color: marker
                .custom_color
                .map_or(MarkerColor::Preset(marker.color), MarkerColor::Custom),
            error: String::new(),
            focus_name: true,
        }
    }

    /// 시간 칸이 받을 수 있는 값인지(손대지 않은 칸은 원래 값을 쓴다).
    fn valid_times(&self, rate: FrameRate) -> bool {
        (self.time == self.initial_time || parse_timecode(&self.time, rate).is_some())
            && (!self.range
                || (self.duration == self.initial_duration && self.original.len > 0)
                || parse_timecode(&self.duration, rate).is_some_and(|f| f > 0))
    }

    /// 완료할 때 쓸 편집. 바뀐 것이 없으면 `None`. 잘못된 값이면 알릴 말.
    fn command(&self, rate: FrameRate) -> Result<Option<EditCommand>, String> {
        let invalid = || t!("올바른 HH:MM:SS:FF 타임코드를 입력하세요").to_string();
        let original = &self.original;
        let original_color = original
            .custom_color
            .map_or(MarkerColor::Preset(original.color), MarkerColor::Custom);
        let changed = self.name != original.name
            || self.author != original.author
            || self.comment != original.comment
            || self.kind != original.kind
            || self.url != original.url
            || self.time != self.initial_time
            || self.range != (original.len > 0)
            || (self.range && self.duration != self.initial_duration)
            || self.color != original_color;
        if !changed {
            return Ok(None);
        }
        // 주인의 단위: 시퀀스는 프레임, 소스는 틱.
        let unit = |frames: i64| match self.owner {
            MarkerOwner::Sequence(_) => frames,
            MarkerOwner::Source(_) => rate.frame_to_tick(frames).0,
        };
        let at = if self.time != self.initial_time {
            Some(unit(parse_timecode(&self.time, rate).ok_or_else(invalid)?))
        } else {
            None
        };
        let len = if !self.range && original.len != 0 {
            Some(0)
        } else if self.range && (self.duration != self.initial_duration || original.len == 0) {
            let frames = parse_timecode(&self.duration, rate).ok_or_else(invalid)?;
            if frames == 0 {
                return Err(t!("범위 마커에는 양수 길이가 필요합니다").into());
            }
            Some(unit(frames))
        } else {
            None
        };
        Ok(Some(EditCommand::EditMarkers {
            owner: self.owner,
            ids: vec![self.marker],
            change: Box::new(MarkerChange {
                name: Some(self.name.clone()),
                comment: Some(self.comment.clone()),
                author: Some(self.author.clone()),
                url: (self.url != original.url).then(|| self.url.clone()),
                kind: Some(self.kind),
                color: Some(self.color),
                at,
                len,
            }),
        }))
    }
}

impl KatarinaApp {
    /// 주인의 마커와 제목, 화면의 프레임 레이트. 시퀀스는 그 레이트, 소스는 소스 모니터의 프레임 격자다. 주인이
    /// 없어졌으면 `None`.
    pub(super) fn owner_markers(&self, owner: MarkerOwner) -> Option<OwnerMarkers> {
        let markers = self.project.markers_of(owner)?;
        let (title, rate) = match owner {
            MarkerOwner::Sequence(id) => {
                let seq = self.project.sequence_by_id(id)?;
                (tf!("시퀀스: {name}", name = seq.name), seq.frame_rate())
            }
            MarkerOwner::Source(id) => {
                let asset = self.project.asset(id)?;
                let fallback = self
                    .project
                    .sequence()
                    .map_or(FrameRate::new(30, 1).expect("valid"), |s| s.frame_rate());
                let rate = match (&self.source, asset.info.kind) {
                    (Some(source), _) if source.asset == id => source.rate,
                    (_, MediaKind::Sequence) => self.project.sequence_by_id(id)?.frame_rate(),
                    _ => asset.info.monitor_rate(fallback),
                };
                (tf!("소스: {name}", name = asset.name()), rate)
            }
        };
        Some(OwnerMarkers { title, rate, markers })
    }

    /// 모니터 눈금자에 그릴 주인의 마커(화면 프레임).
    pub(super) fn ruler_markers(&self, owner: MarkerOwner) -> Vec<crate::markers::RulerMarker> {
        let Some(shown) = self.owner_markers(owner) else {
            return Vec::new();
        };
        shown
            .markers
            .iter()
            .map(|m| {
                let (at, len) = shown.frames(m);
                crate::markers::RulerMarker {
                    id: m.id,
                    at,
                    len,
                    name: m.name.clone(),
                    color: crate::markers::color32(theme::marker_rgb(m)),
                    label: m.custom_color.is_none().then_some(m.color),
                }
            })
            .collect()
    }

    /// 모니터 눈금자의 마커 메뉴에서 고른 것(마커 편집, 레이블 색, 마커 삭제).
    pub(super) fn monitor_marker(&mut self, owner: MarkerOwner, id: MarkerId, action: crate::markers::MarkerAction) {
        use crate::markers::MarkerAction;
        match action {
            MarkerAction::Edit => self.open_marker_dialog(owner, id),
            MarkerAction::Color(label) => {
                self.edit(EditCommand::EditMarkers {
                    owner,
                    ids: vec![id],
                    change: Box::new(MarkerChange {
                        color: Some(MarkerColor::Preset(label)),
                        ..Default::default()
                    }),
                });
            }
            MarkerAction::Delete => self.edit(EditCommand::DeleteMarkers { owner, ids: vec![id] }),
        }
    }

    /// 마커 편집을 연다.
    pub(super) fn open_marker_dialog(&mut self, owner: MarkerOwner, id: MarkerId) {
        let Some(shown) = self.owner_markers(owner) else { return };
        if let Some(marker) = shown.markers.iter().find(|m| m.id == id) {
            self.marker_dialog = Some(MarkerDraft::of(owner, marker, shown.rate));
        }
    }

    /// 마커 편집을 실행한다(재생은 멈추지 않는다). 실패하면 그 까닭.
    fn apply_marker_edit(&mut self, command: EditCommand) -> Result<(), String> {
        self.project.apply(command).map_err(|error| match error {
            EditError::NoMarker => t!("마커가 변경되거나 제거되었습니다. 계속하려면 다시 여세요.").into(),
            _ => crate::text::edit_error(&error).unwrap_or_else(|| format!("{error:?}")),
        })
    }

    pub(super) fn marker_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.marker_dialog.take() else {
            return;
        };
        let Some(shown) = self.owner_markers(draft.owner) else {
            self.say(MessageKind::Error, t!("마커가 속한 항목을 사용할 수 없습니다"));
            return;
        };
        let rate = shown.rate;
        // 같은 시간의 마커도 모두 오갈 수 있게 번호로 순서를 정한다.
        let mut markers = shown.markers;
        markers.sort_by_key(|m| (m.at, m.id));
        let index = markers.iter().position(|m| m.id == draft.marker);
        if index.and_then(|i| markers.get(i)) != Some(&draft.original) {
            self.say(
                MessageKind::Info,
                t!("마커가 변경되거나 제거되었습니다. 계속하려면 다시 여세요."),
            );
            return;
        }
        let previous = index.and_then(|i| i.checked_sub(1)).and_then(|i| markers.get(i));
        let next = index.and_then(|i| markers.get(i + 1));
        let mut choice = None;
        let frame = egui::Frame::popup(&ctx.global_style()).inner_margin(egui::Margin::same(18));
        let modal = egui::Modal::new(egui::Id::unique("marker-properties"))
            .frame(frame)
            .show(ctx, |ui| {
                let width = (ctx.content_rect().width() - 40.0).clamp(240.0, 560.0);
                let max_height = (ctx.content_rect().height() - 110.0).max(100.0);
                ui.set_width(width);
                ui.label(
                    RichText::new(tf!("마커 편집 @ {time}", time = draft.time))
                        .font(theme::semibold(15.0))
                        .color(theme::text()),
                );
                ui.label(RichText::new(&shown.title).color(theme::text_dim()));
                ui.add_space(6.0);
                let valid = draft.valid_times(rate);
                if width >= 560.0 {
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = 16.0;
                        ui.vertical(|ui| {
                            ui.set_width(width - 112.0);
                            fields(ui, &mut draft, width - 112.0, max_height, rate);
                        });
                        ui.vertical(|ui| {
                            ui.set_width(96.0);
                            choice = buttons(ui, previous, next, true, valid);
                        });
                    });
                } else {
                    let height = (max_height - if width < 400.0 { 150.0 } else { 85.0 }).max(80.0);
                    fields(ui, &mut draft, width, height, rate);
                    ui.separator();
                    choice = buttons(ui, previous, next, false, valid);
                }
                if !draft.error.is_empty() {
                    ui.colored_label(theme::DANGER, &draft.error);
                }
            });
        if matches!(choice, Some(Choice::Cancel)) || modal.should_close() {
            return;
        }
        match choice {
            Some(Choice::Delete) => {
                let command = EditCommand::DeleteMarkers {
                    owner: draft.owner,
                    ids: vec![draft.marker],
                };
                match self.apply_marker_edit(command) {
                    Ok(()) => return,
                    Err(error) => draft.error = error,
                }
            }
            Some(choice @ (Choice::Done | Choice::Navigate(_))) => {
                let saved = match draft.command(rate) {
                    Ok(Some(command)) => self.apply_marker_edit(command),
                    Ok(None) => Ok(()),
                    Err(error) => Err(error),
                };
                match saved {
                    Ok(()) => {
                        if let Choice::Navigate(marker) = choice {
                            self.open_marker_dialog(draft.owner, marker.id);
                        }
                        return;
                    }
                    Err(error) => draft.error = error,
                }
            }
            _ => {}
        }
        self.marker_dialog = Some(draft);
    }

    /// 마커 ▸ 플래시 큐 마커 추가…: 이름과 설명을 묻고 재생 헤드에 플래시 큐 마커를 더한다.
    pub(super) fn flash_cue_dialog(&mut self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        let Some((mut name, mut comment)) = self.flash_cue_dialog.clone() else {
            return;
        };
        let mut done = None;
        let frame = egui::Frame::popup(&ctx.global_style()).inner_margin(egui::Margin::same(18));
        let modal = egui::Modal::new(egui::Id::unique("flash-cue-marker"))
            .frame(frame)
            .show(ctx, |ui| {
                ui.set_width(360.0);
                ui.label(
                    RichText::new(t!("Flash 큐 마커"))
                        .font(theme::semibold(14.0))
                        .color(theme::text()),
                );
                ui.add_space(8.0);
                for (label, value, name) in [
                    (t!("이름:"), &mut name, t!("이름")),
                    (t!("설명:"), &mut comment, t!("설명")),
                ] {
                    ui.horizontal(|ui| {
                        super::panels::cell(ui, 50.0, RichText::new(label).color(theme::text_dim()));
                        let r = ui.add(egui::TextEdit::singleline(value).desired_width(220.0));
                        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, name));
                    });
                }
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
                self.flash_cue_dialog = None;
                actions.push(Action::Edit(Box::new(EditCommand::AddFlashCueMarker {
                    at: self.project.playhead(),
                    name,
                    comment,
                })));
            }
            Some(false) => self.flash_cue_dialog = None,
            None => self.flash_cue_dialog = Some((name, comment)),
        }
    }
}

/// 이름 칸 76점(오른쪽 맞춤)과 내용.
fn row(ui: &mut Ui, label: &str, contents: impl FnOnce(&mut Ui)) {
    let height = ui.spacing().interact_size.y;
    ui.horizontal_top(|ui| {
        ui.allocate_ui_with_layout(
            vec2(76.0, height),
            egui::Layout::right_to_left(egui::Align::Center),
            |ui| ui.label(RichText::new(label).color(theme::text_dim())),
        );
        ui.vertical(contents);
    });
}

/// 숫자와 `:`만 받는 타임코드 칸.
fn timecode_field(ui: &mut Ui, value: &mut String, rate: FrameRate, name: &str) {
    let limit = if nominal(rate) >= 100 { 12 } else { 11 };
    let font = egui::TextStyle::Monospace.resolve(ui.style());
    let sample = if limit == 12 { "00:00:00:000" } else { "00:00:00:00" };
    // 칸 너비에는 테두리 안쪽 여백이 들어가므로 여백과 글자 커서 자리를 따로 둔다(FilmCraft와 같다).
    let margin = egui::Margin::symmetric(4, 3);
    let width = ui
        .painter()
        .layout_no_wrap(sample.into(), font.clone(), theme::text())
        .size()
        .x
        + margin.sum().x
        + 2.0;
    let response = ui.add(
        egui::TextEdit::singleline(value)
            .font(font)
            .margin(margin)
            .char_limit(limit)
            .desired_width(width),
    );
    if response.changed() {
        value.retain(|c| c.is_ascii_digit() || c == ':');
    }
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, ui.is_enabled(), name));
}

fn fields(ui: &mut Ui, draft: &mut MarkerDraft, width: f32, height: f32, rate: FrameRate) {
    egui::ScrollArea::vertical()
        .id_salt("marker-fields")
        .max_height(height)
        .show(ui, |ui| {
            ui.set_width(width - 12.0);
            row(ui, t!("이름"), |ui| {
                let r = ui.add(egui::TextEdit::singleline(&mut draft.name).desired_width(f32::INFINITY));
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, t!("이름")));
                if draft.focus_name {
                    r.request_focus();
                    draft.focus_name = false;
                }
            });
            ui.add_space(6.0);
            // 작성자는 마커의 것이다(운영체제 사용자로 채우지 않는다).
            row(ui, t!("작성자"), |ui| {
                let r = ui.add(egui::TextEdit::singleline(&mut draft.author).desired_width(f32::INFINITY));
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, t!("작성자")));
            });
            ui.add_space(10.0);
            row(ui, t!("시간"), |ui| {
                ui.horizontal_wrapped(|ui| {
                    timecode_field(ui, &mut draft.time, rate, t!("시간"));
                    ui.add_space(16.0);
                    let r = ui.checkbox(&mut draft.range, t!("길이")).on_hover_text(t!("범위 마커"));
                    let range = draft.range;
                    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, range, t!("범위 마커")));
                    // 점 마커에 길이를 켜면 1프레임에서 시작한다.
                    if r.changed() && draft.range && draft.original.len == 0 && draft.duration == draft.initial_duration
                    {
                        draft.duration = field_timecode(1, rate);
                    }
                    ui.add_enabled_ui(draft.range, |ui| {
                        timecode_field(ui, &mut draft.duration, rate, t!("길이"))
                    });
                });
            });
            ui.add_space(10.0);
            row(ui, t!("메모"), |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("marker-notes")
                    .max_height(120.0)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        let r = ui.add(
                            egui::TextEdit::multiline(&mut draft.comment)
                                .desired_width(f32::INFINITY)
                                .desired_rows(8),
                        );
                        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::MultilineTextInput, true, t!("메모")));
                    });
            });
            ui.add_space(14.0);
            ui.group(|ui| {
                ui.set_width(ui.available_width().max(100.0));
                ui.label(RichText::new(t!("옵션")).color(theme::text()));
                ui.label(RichText::new(t!("색상")).color(theme::text_dim()));
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 3.0;
                    for label in Label::ALL {
                        let selected = draft.color == MarkerColor::Preset(label);
                        if swatch(ui, theme::label_rgb(label), selected, &theme::label_name(label)).clicked() {
                            draft.color = MarkerColor::Preset(label);
                        }
                    }
                    // 사용자 지정 색 마커는 그 색의 견본도 보인다.
                    if let MarkerColor::Custom(hex) = draft.color {
                        swatch(ui, hex.0, true, &hex.hex());
                    }
                });
                ui.add_space(10.0);
                kinds(ui, draft);
            });
        });
}

/// 종류: 주석, 챕터, 세그먼트, 웹 링크(플래시 큐는 고를 수 없다). 웹 링크면 주소 칸과 링크 열기 단추.
fn kinds(ui: &mut Ui, draft: &mut MarkerDraft) {
    for (kind, label) in [
        (MarkerKind::Comment, t!("주석 마커")),
        (MarkerKind::Chapter, t!("챕터 마커")),
        (MarkerKind::Segmentation, t!("세그먼트 마커")),
        (MarkerKind::WebLink, t!("웹 링크")),
    ] {
        ui.horizontal_wrapped(|ui| {
            ui.radio_value(&mut draft.kind, kind, label);
            if kind != MarkerKind::WebLink || draft.kind != MarkerKind::WebLink {
                return;
            }
            let width = (ui.available_size_before_wrap().x - ui.spacing().item_spacing.x - 24.0).max(60.0);
            let r = ui.add(
                egui::TextEdit::singleline(&mut draft.url)
                    .desired_width(width)
                    .char_limit(MARKER_URL_MAX)
                    .hint_text("https://"),
            );
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "URL"));
            let address = web_url(&draft.url);
            let open = ui
                .add_enabled_ui(address.is_some(), |ui| {
                    let (rect, response) = ui.allocate_exact_size(vec2(24.0, 24.0), Sense::click());
                    let enabled = ui.is_enabled();
                    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, t!("링크 열기")));
                    let color = if !enabled {
                        theme::text_faint()
                    } else if response.hovered() {
                        theme::text()
                    } else {
                        theme::text_dim()
                    };
                    if response.hovered() && enabled {
                        ui.painter().rect_filled(rect, 4.0, theme::hover());
                    }
                    icons::paint(ui.painter(), rect.shrink(4.0), Icon::ExternalLink, color);
                    response
                })
                .inner
                .on_hover_text(t!("이 주소를 웹 브라우저에서 엽니다"));
            if open.clicked()
                && let Some(address) = address
            {
                ui.ctx().open_url(egui::OpenUrl::new_tab(address));
            }
        });
        if kind == MarkerKind::WebLink
            && draft.kind == MarkerKind::WebLink
            && !draft.url.trim().is_empty()
            && web_url(&draft.url).is_none()
        {
            ui.colored_label(
                theme::DANGER,
                t!("인증 정보가 없는 올바른 HTTP 또는 HTTPS URL을 입력하세요"),
            );
        }
    }
}

/// 색 견본: 22×22 칸에 16×16 색. 고른 것은 바깥에 2점 테두리.
fn swatch(ui: &mut Ui, rgb: [u8; 3], selected: bool, name: &str) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::click());
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, selected, name));
    let chip = rect.shrink(3.0);
    let painter = ui.painter();
    painter.rect_filled(chip, 3.0, crate::markers::color32(rgb));
    painter.rect_stroke(
        chip,
        3.0,
        Stroke::new(1.0, theme::text().gamma_multiply(0.5)),
        egui::StrokeKind::Outside,
    );
    if selected {
        painter.rect_stroke(
            chip.expand(3.0),
            5.0,
            Stroke::new(2.0, theme::text()),
            egui::StrokeKind::Outside,
        );
    }
    response.on_hover_text(name)
}

/// 완료(파란 단추), 취소, 이전, 다음, 삭제. 넓으면 세로로, 좁으면 한 줄로 늘어놓는다.
fn buttons(
    ui: &mut Ui,
    previous: Option<&Marker<Tick>>,
    next: Option<&Marker<Tick>>,
    vertical: bool,
    can_save: bool,
) -> Option<Choice> {
    let width = if vertical { 80.0 } else { 96.0 };
    let mut choice = None;
    let mut add = |ui: &mut Ui| {
        let button = |ui: &mut Ui, label: &str, enabled: bool, primary: bool| {
            let text = if primary {
                RichText::new(label).color(Color32::WHITE)
            } else {
                RichText::new(label)
            };
            let mut button = egui::Button::new(text).corner_radius(14.0);
            if primary {
                button = button.fill(theme::accent());
            }
            ui.add_enabled(enabled, |ui: &mut Ui| ui.add_sized(vec2(width, 28.0), button))
        };
        if button(ui, t!("완료"), can_save, true)
            .on_disabled_hover_text(t!("올바른 HH:MM:SS:FF 타임코드를 입력하세요"))
            .clicked()
        {
            choice = Some(Choice::Done);
        }
        if vertical {
            ui.add_space(4.0);
        }
        if button(ui, t!("취소"), true, false).clicked() {
            choice = Some(Choice::Cancel);
        }
        if vertical {
            ui.add_space(16.0);
        }
        for (label, marker) in [(t!("이전"), previous), (t!("다음"), next)] {
            if button(ui, label, marker.is_some(), false).clicked()
                && let Some(marker) = marker
            {
                choice = Some(Choice::Navigate(marker.clone()));
            }
            if vertical {
                ui.add_space(4.0);
            }
        }
        if button(ui, t!("삭제"), true, false).clicked() {
            choice = Some(Choice::Delete);
        }
    };
    if vertical {
        ui.with_layout(egui::Layout::top_down(egui::Align::Center), &mut add);
    } else {
        ui.horizontal_wrapped(&mut add);
    }
    choice
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marker_timecode_requires_complete_fields_and_valid_drop_frame_labels() {
        let ntsc = FrameRate::new(30_000, 1001).unwrap();
        assert_eq!(parse_timecode("00:01:00:02", ntsc), Some(1800));
        assert_eq!(parse_timecode("00:01:00:00", ntsc), None, "a skipped drop-frame label");
        assert_eq!(parse_timecode("00:10:00:00", ntsc), Some(17_982));
        // 1초가 100프레임 이상이면 프레임은 세 자리다.
        let fps120 = FrameRate::new(120, 1).unwrap();
        assert_eq!(parse_timecode("00:00:00:119", fps120), Some(119));
        assert_eq!(parse_timecode("00:00:00:120", fps120), None);
        assert_eq!(field_timecode(5, fps120), "00:00:00:005");
        for value in [
            "00:00:0:01",
            "00;00;00;01",
            "00:60:00:00",
            "00:00:60:00",
            "00:00:00:30",
            "00:00:00:０1",
        ] {
            assert_eq!(parse_timecode(value, ntsc), None, "{value}");
        }
        // 드롭 프레임도 칸에는 `:`로 보인다.
        assert_eq!(field_timecode(1800, ntsc), "00:01:00:02");
    }

    #[test]
    fn an_unchanged_draft_writes_nothing_and_a_point_gets_a_frame_long_range() {
        let rate = FrameRate::new(24, 1).unwrap();
        let mut marker = Marker::new(rate.frame_to_tick(48));
        marker.id = MarkerId(9);
        let owner = MarkerOwner::Sequence(katarina_core::AssetId(1));
        let mut draft = MarkerDraft::of(owner, &marker, rate);
        assert_eq!(draft.time, "00:00:02:00");
        assert_eq!(draft.command(rate), Ok(None));
        draft.range = true;
        draft.duration = field_timecode(1, rate);
        let Ok(Some(EditCommand::EditMarkers { change, .. })) = draft.command(rate) else {
            panic!("a change");
        };
        assert_eq!((change.at, change.len), (None, Some(1)));
        // 길이 0은 범위 마커가 아니다.
        draft.duration = "00:00:00:00".into();
        assert!(!draft.valid_times(rate));
        assert_eq!(draft.command(rate), Err("범위 마커에는 양수 길이가 필요합니다".into()));
    }
}
