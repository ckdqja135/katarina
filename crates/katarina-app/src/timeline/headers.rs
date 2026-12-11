//! 트랙 헤더: 소스 패치, 잠금, 트랙 대상, 동기화 잠금, 눈(비디오), M·S·마이크(보이스오버 녹음)·키프레임 표시 ◆(오디오),
//! 이름, 그리고 오른쪽 클릭 메뉴(트랙 추가·삭제).
//!
//! 자리와 크기, 메뉴는 FilmCraft(`crates/ui-egui/src/panels/timeline/headers.rs`, `timeline/menus.rs`)와 같다. 헤더 왼쪽
//! 끝에서 소스 패치 13–37, 잠금은 49가 가운데, 트랙 대상 61–85이고, 윗줄(위에서 16)에 동기화
//! 잠금(102), 눈 또는 M(126)·S(146)·마이크(168)·◆(190)가 있다. 마이크를 누르면 그 트랙에 보이스오버를 녹음하거나
//! 녹음 중인 것을 멈추고(녹음 중인 트랙의 마이크는 빨갛다), 오른쪽 클릭하면 보이스오버 녹음 설정… 메뉴가 열린다.

use eframe::egui::{self, Align2, Color32, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use katarina_core::{EditCommand, Lane, Sequence, Track, TrackChange, TrackId, TrackKind};
use katarina_i18n::{t, t_dyn, tc};

use super::layout::{Layout, Row};
use super::{HEADER_W, TimelineEvent};
use crate::icons::{self, Icon};
use crate::menu::Command;
use crate::theme;

pub(super) fn show(
    ui: &mut Ui,
    layout: &Layout,
    sequence: &Sequence,
    recording: Option<TrackId>,
    events: &mut Vec<TimelineEvent>,
    lanes: &mut super::automation::ShownLanes,
) {
    let painter = ui.painter().clone();
    for row in &layout.rows {
        let Some(track) = sequence.track(row.track) else {
            continue;
        };
        let header = Rect::from_min_max(
            pos2(layout.panel.left(), row.rect.top()),
            pos2(layout.panel.left() + HEADER_W, row.rect.bottom()),
        );
        let area = match row.kind {
            TrackKind::Video => layout.video_area,
            TrackKind::Audio => layout.audio_area,
        };
        let visible = header.intersect(area);
        if !visible.is_positive() {
            continue;
        }
        let upper = header.top() + 16.0_f32.min(header.height() / 2.0);
        let small = |x: f32, y: f32| Rect::from_center_size(pos2(header.left() + x, y), vec2(18.0, 18.0));
        // 오디오 트랙의 마이크(오른쪽 클릭하면 자기 메뉴가 열린다).
        let mic = (track.kind == TrackKind::Audio).then(|| small(168.0, upper));
        // 오른쪽 클릭 메뉴. 단추보다 먼저 등록해 단추가 위에 오게 하고, 단추 위에서 눌러도 연다(마이크는 빼고).
        let menu_area = ui.interact(
            visible,
            eframe::egui::Id::unique(("track-header", track.id, "menu")),
            Sense::click(),
        );
        let mut menu = egui::Popup::context_menu(&menu_area);
        let on_mic = mic.is_some_and(|r| ui.rect_contains_pointer(r.intersect(visible)));
        if ui.input(|i| i.pointer.secondary_clicked()) && ui.rect_contains_pointer(visible) && !on_mic {
            menu = menu.open_memory(egui::SetOpenCommand::Bool(true));
        }
        menu.show(|ui| track_menu(ui, sequence, row, track, events));
        let p = painter.with_clip_rect(visible);
        p.rect_filled(header, 0.0, theme::panel_bg());
        p.line_segment(
            [
                pos2(header.left(), header.bottom() - 0.5),
                pos2(header.right(), header.bottom() - 0.5),
            ],
            Stroke::new(1.0, theme::separator()),
        );
        let top_video = row.kind == TrackKind::Video && row.index + 1 == sequence.video_tracks().len();
        if top_video {
            p.line_segment(
                [
                    pos2(header.left(), header.top() + 0.5),
                    pos2(header.right(), header.top() + 0.5),
                ],
                Stroke::new(1.0, theme::separator()),
            );
        }
        let mut change = |change: TrackChange| {
            events.push(TimelineEvent::Edit(Box::new(EditCommand::Track {
                track: track.id,
                change,
            })));
        };
        let id = |what: &str| eframe::egui::Id::unique(("track-header", track.id, what));
        // 화면 읽기와 테스트에 쓰는 이름("V1 트랙 잠금").
        let name = |what: &str| format!("{} {what}", track.name);
        let tall = |x0: f32| {
            Rect::from_min_max(
                pos2(header.left() + x0, header.top() + 1.0),
                pos2(header.left() + x0 + 24.0, header.bottom() - 2.0),
            )
        };

        // 1. 소스 패치: 켜져 있을 때만 보인다.
        if patch_button(
            ui,
            tall(13.0),
            visible,
            &track.name,
            &name(t!("소스 패치")),
            track.patched,
            false,
            id("patch"),
        )
        .on_hover_text(t!("소스 패치"))
        .clicked()
        {
            change(TrackChange::Patch(!track.patched));
        }
        // 2. 트랙 잠금.
        let lock = small(49.0, header.center().y);
        let icon = if track.locked { Icon::Lock } else { Icon::Unlock };
        let color = if track.locked { theme::text() } else { theme::text_dim() };
        if icon_toggle(
            ui,
            lock,
            visible,
            icon,
            color,
            &name(t!("트랙 잠금")),
            track.locked,
            id("lock"),
        )
        .on_hover_text(t!("트랙 잠금 전환"))
        .clicked()
        {
            change(TrackChange::Lock(!track.locked));
        }
        if track.locked {
            p.rect_filled(
                Rect::from_min_max(pos2(header.right() - 4.0, header.top()), header.max),
                0.0,
                theme::pressed(),
            );
        }
        // 3. 트랙 대상.
        if patch_button(
            ui,
            tall(61.0),
            visible,
            &track.name,
            &name(t!("트랙 대상")),
            track.targeted,
            true,
            id("target"),
        )
        .on_hover_text(t!("트랙 대상 전환"))
        .clicked()
        {
            change(TrackChange::Target(!track.targeted));
        }
        // 4. 윗줄: 동기화 잠금, 눈 또는 M·S·마이크.
        let color = if track.sync_lock {
            theme::text_dim()
        } else {
            theme::text_faint()
        };
        if icon_toggle(
            ui,
            small(102.0, upper),
            visible,
            Icon::SyncLock,
            color,
            &name(t!("동기화 잠금")),
            track.sync_lock,
            id("sync"),
        )
        .on_hover_text(t!("동기화 잠금 전환"))
        .clicked()
        {
            change(TrackChange::SyncLock(!track.sync_lock));
        }
        match track.kind {
            TrackKind::Video => {
                let icon = if track.enabled { Icon::Eye } else { Icon::EyeOff };
                if icon_toggle(
                    ui,
                    small(126.0, upper),
                    visible,
                    icon,
                    theme::text_dim(),
                    &name(t!("트랙 출력")),
                    track.enabled,
                    id("eye"),
                )
                .on_hover_text(t!("트랙 출력 전환"))
                .clicked()
                {
                    change(TrackChange::Enable(!track.enabled));
                }
            }
            TrackKind::Audio => {
                let m = Rect::from_center_size(pos2(header.left() + 126.0, upper), vec2(14.0, 14.0));
                if letter_toggle(
                    ui,
                    m,
                    visible,
                    "M",
                    &name(t!("음소거")),
                    track.muted,
                    theme::MUTE_ON,
                    id("mute"),
                )
                .on_hover_text(t!("트랙 음소거"))
                .clicked()
                {
                    change(TrackChange::Mute(!track.muted));
                }
                let s = Rect::from_center_size(pos2(header.left() + 146.0, upper), vec2(14.0, 14.0));
                if letter_toggle(
                    ui,
                    s,
                    visible,
                    "S",
                    &name(t!("솔로")),
                    track.solo,
                    theme::SOLO_ON,
                    id("solo"),
                )
                .on_hover_text(t!("트랙 솔로"))
                .clicked()
                {
                    change(TrackChange::Solo(!track.solo));
                }
                if let Some(rect) = mic {
                    let here = recording == Some(track.id);
                    let color = if here { theme::RECORD } else { theme::text_dim() };
                    let button = icon_toggle(
                        ui,
                        rect,
                        visible,
                        Icon::Mic,
                        color,
                        &name(t!("보이스오버 녹음")),
                        here,
                        id("voice-over"),
                    )
                    .on_hover_text(t!("보이스오버 녹음(오른쪽 클릭: 보이스오버 녹음 설정…)"));
                    if button.clicked() {
                        events.push(TimelineEvent::RecordVoiceOver(track.id));
                    }
                    egui::Popup::context_menu(&button).show(|ui| {
                        theme::menu_style(ui.style_mut());
                        if ui.button(Command::VoiceOverSettings.label()).clicked() {
                            events.push(TimelineEvent::Command(Command::VoiceOverSettings));
                        }
                    });
                }
                // 키프레임 표시: 클립 키프레임과 트랙 키프레임 줄 가운데 하나(FilmCraft와 같다).
                let shown = lanes.get(&track.id).copied();
                let color = if shown.is_some() {
                    super::automation::COLOR
                } else {
                    theme::text_dim()
                };
                let button = icon_toggle(
                    ui,
                    small(190.0, upper),
                    visible,
                    Icon::Keyframe,
                    color,
                    &name(t!("키프레임 표시")),
                    shown.is_some(),
                    id("keyframes"),
                )
                .on_hover_text(t!("키프레임 표시"));
                egui::Popup::menu(&button).show(|ui| {
                    theme::menu_style(ui.style_mut());
                    ui.set_min_width(170.0);
                    if ui.selectable_label(shown.is_none(), t!("클립 키프레임")).clicked() {
                        lanes.remove(&track.id);
                    }
                    ui.separator();
                    ui.label(
                        egui::RichText::new(t!("트랙 키프레임"))
                            .small()
                            .color(theme::text_dim()),
                    );
                    for lane in Lane::ALL {
                        if ui.selectable_label(shown == Some(lane), t_dyn(lane.name())).clicked() {
                            lanes.insert(track.id, lane);
                        }
                    }
                });
            }
        }
        // 5. 이름(아랫줄).
        if header.height() >= 40.0 {
            p.text(
                pos2(header.left() + 94.0, header.top() + 34.0),
                Align2::LEFT_CENTER,
                &track.name,
                theme::ui(11.0),
                theme::text_dim(),
            );
        }
        hatch_if_locked(&painter, layout, row, track);
    }
    // 헤더 열과 내용 칸 사이 세로선.
    painter.line_segment(
        [
            pos2(layout.panel.left() + HEADER_W, layout.content.top()),
            pos2(layout.panel.left() + HEADER_W, layout.content.bottom()),
        ],
        Stroke::new(1.0, theme::app_bg()),
    );
}

/// 트랙 헤더의 오른쪽 클릭 메뉴: 이 트랙 뒤에 한 트랙 추가, 트랙 추가…, 이 트랙 삭제, 트랙 삭제….
/// 그 종류의 트랙이 하나뿐이면 삭제는 꺼진다(한 트랙은 남는다).
fn track_menu(ui: &mut Ui, sequence: &Sequence, row: &Row, track: &Track, events: &mut Vec<TimelineEvent>) {
    theme::menu_style(ui.style_mut());
    let after = row.index + 1;
    let (video, audio, count) = match track.kind {
        TrackKind::Video => (1, 0, sequence.video_tracks().len()),
        TrackKind::Audio => (0, 1, sequence.audio_tracks().len()),
    };
    if ui.button(tc!("track_menu", "트랙 추가")).clicked() {
        events.push(TimelineEvent::Edit(Box::new(EditCommand::AddTracks {
            video,
            video_after: after,
            audio,
            audio_after: after,
            audio_channels: track.channels,
        })));
    }
    if ui.button(Command::AddTracks.label()).clicked() {
        events.push(TimelineEvent::Command(Command::AddTracks));
    }
    ui.separator();
    if ui
        .add_enabled(count > 1, egui::Button::new(tc!("track_menu", "트랙 삭제")))
        .clicked()
    {
        events.push(TimelineEvent::Edit(Box::new(EditCommand::DeleteTracks {
            tracks: vec![track.id],
        })));
    }
    if ui.button(Command::DeleteTracks.label()).clicked() {
        events.push(TimelineEvent::Command(Command::DeleteTracks));
    }
}

/// 잠긴 트랙의 줄에 45° 빗금을 친다(8점 간격).
fn hatch_if_locked(painter: &eframe::egui::Painter, layout: &Layout, row: &Row, track: &Track) {
    if !track.locked {
        return;
    }
    let lane = layout.visible(row).intersect(layout.content);
    if !lane.is_positive() {
        return;
    }
    let p = painter.with_clip_rect(lane);
    let color = Color32::from_rgba_unmultiplied(0xd1, 0xd1, 0xd1, 64);
    let h = row.rect.height();
    let mut x = lane.left() - h;
    while x < lane.right() {
        p.line_segment(
            [pos2(x, row.rect.bottom()), pos2(x + h, row.rect.top())],
            Stroke::new(1.0, color),
        );
        x += 8.0;
    }
}

/// 소스 패치·트랙 대상 단추. 켜지면 파랗게 채운다. `show_off`가 아니면 꺼졌을 때 글자도 없다.
#[allow(clippy::too_many_arguments)]
fn patch_button(
    ui: &mut Ui,
    rect: Rect,
    clip: Rect,
    label: &str,
    name: &str,
    on: bool,
    show_off: bool,
    id: eframe::egui::Id,
) -> eframe::egui::Response {
    let visible = rect.intersect(clip);
    let response = ui.interact(visible, id, Sense::click());
    response.widget_info(|| eframe::egui::WidgetInfo::selected(eframe::egui::Role::Button, true, on, name));
    let p = ui.painter().with_clip_rect(clip);
    if on {
        p.rect_filled(rect, 2.0, theme::track_target());
        p.text(
            rect.center(),
            Align2::CENTER_CENTER,
            label,
            theme::semibold(10.0),
            Color32::from_rgb(0xeb, 0xeb, 0xeb),
        );
    } else if show_off {
        if response.hovered() {
            p.rect_filled(rect, 2.0, theme::hover());
        }
        p.text(
            rect.center(),
            Align2::CENTER_CENTER,
            label,
            theme::semibold(10.0),
            theme::text_dim(),
        );
    } else if response.hovered() {
        p.rect_stroke(rect, 2.0, Stroke::new(1.0, theme::separator()), StrokeKind::Inside);
    }
    response
}

/// 아이콘 단추(18×18). 아이콘은 16% 안쪽에 그린다.
#[allow(clippy::too_many_arguments)]
fn icon_toggle(
    ui: &mut Ui,
    rect: Rect,
    clip: Rect,
    icon: Icon,
    color: Color32,
    name: &str,
    on: bool,
    id: eframe::egui::Id,
) -> eframe::egui::Response {
    let visible = rect.intersect(clip);
    let response = ui.interact(visible, id, Sense::click());
    response.widget_info(|| eframe::egui::WidgetInfo::selected(eframe::egui::Role::Button, true, on, name));
    let p = ui.painter().with_clip_rect(clip);
    if response.hovered() {
        p.rect_filled(rect, 2.0, theme::hover());
    }
    icons::paint(&p, rect.shrink(rect.width() * 0.16), icon, color);
    response
}

/// 글자 단추(M·S, 14×14). 켜지면 색으로 채우고 검은 글자.
#[allow(clippy::too_many_arguments)]
fn letter_toggle(
    ui: &mut Ui,
    rect: Rect,
    clip: Rect,
    letter: &str,
    name: &str,
    on: bool,
    on_color: Color32,
    id: eframe::egui::Id,
) -> eframe::egui::Response {
    let visible = rect.intersect(clip);
    let response = ui.interact(visible, id, Sense::click());
    response.widget_info(|| eframe::egui::WidgetInfo::selected(eframe::egui::Role::Button, true, on, name));
    let p = ui.painter().with_clip_rect(clip);
    let fill = if on {
        on_color
    } else if response.hovered() {
        theme::hover()
    } else {
        Color32::TRANSPARENT
    };
    p.rect_filled(rect, 2.0, fill);
    if !on {
        p.rect_stroke(rect, 2.0, Stroke::new(1.0, theme::separator()), StrokeKind::Inside);
    }
    p.text(
        rect.center(),
        Align2::CENTER_CENTER,
        letter,
        theme::semibold(10.5),
        if on { Color32::BLACK } else { theme::text_dim() },
    );
    response
}
