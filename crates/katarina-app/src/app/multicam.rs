//! 멀티 카메라(FilmCraft `crates/ui-egui/src/panels/multicam.rs`와 같다): 클립 ▸ 멀티 카메라 소스 시퀀스 만들기… 창,
//! 클립 ▸ 클립 병합… 창, 클립 ▸ 동기화… 창, 클립 ▸ 멀티 카메라 ▸ 펼치기·카메라 편집…, 보기 ▸ 멀티 카메라 보기(프로그램 모니터 왼쪽의 카메라
//! 격자), 카메라 고르기(1–9)·전환(⌘1–9), 녹화(0).
//!
//! - 격자는 두 번째 플레이어(소리 없음)가 보는 시퀀스와 같은 시간으로 그린다([`katarina_core::Project::camera_grid`]).
//!   프로그램 플레이어를 따라 재생·멈춤·위치를 맞춘다.
//! - 격자의 칸과 1–9는 보이는 카메라(카메라 편집에서 켠 것)의 순서다. 클립 ▸ 멀티 카메라의 카메라 목록은 모든 카메라다.
//! - 녹화를 켜고 재생하면 고른 카메라(칸 누르기, 1–9)를 모아 두었다가 멈출 때 한 번의 편집으로 적용한다. 그동안
//!   오른쪽 화면은 고른 칸을 보인다.
//! - 프로젝트 패널은 한 항목만 고르므로 카메라로 쓸 클립은 만들기 창에서 고른다(처음에는 고른 항목).
//! - 소리로 맞추기는 작업 스레드에서 소리를 읽고 맞댄다([`katarina_media::sync`]). 상태 표시줄에서 취소할 수 있고,
//!   맞는 곳을 찾으면 그 기준점으로 만들기·동기화를 한 번의 편집으로 한다.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use eframe::egui::{self, Key, RichText, TextureHandle};
use katarina_core::{
    AssetId, CameraPage, ClipId, EditCommand, MediaKind, MulticamAudio, SeqFrame, SyncPoint, Tick, TrackId,
};
use katarina_i18n::{t, tc, tf};
use katarina_media::{AudioBackend, Player, VideoFrame};

use super::{Action, KatarinaApp, MessageKind, source};
use crate::menu::Command;
use crate::monitor::CameraGrid;
use crate::theme;

/// 재생 중 격자가 프로그램과 이만큼(프레임) 넘게 어긋나면 다시 맞춘다. 다시 맞추면 화면을 다시 채우므로 자주 하지 않는다.
const DRIFT_FRAMES: i64 = 8;
const RESYNC_AFTER: Duration = Duration::from_secs(2);

/// 멀티 카메라 보기(켜져 있을 때).
pub(super) struct CameraView {
    player: Option<Player>,
    texture: Option<TextureHandle>,
    shown: Option<Arc<VideoFrame>>,
    /// 보이는 격자의 쪽(카메라가 16대를 넘으면 16대씩 넘겨 본다)과 격자 계획의 길이(프레임).
    layout: CameraPage,
    total: i64,
    /// 녹화 켜짐(0).
    record: bool,
    /// 녹화하며 재생 중이면 그 원본과 고른 카메라들(시퀀스 위치, 카메라).
    take: Option<Take>,
    /// 재생 중 마지막으로 위치를 맞춘 때.
    synced: Option<Instant>,
}

impl CameraView {
    /// 격자를 그리는 재생기(보기 ▸ 프록시 전환).
    pub(super) fn player(&self) -> Option<&Player> {
        self.player.as_ref()
    }
}

struct Take {
    source: AssetId,
    cuts: Vec<(SeqFrame, u16)>,
}

/// 클립 ▸ 멀티 카메라 소스 시퀀스 만들기… 창의 내용.
#[derive(Clone)]
pub(super) struct CreateDialog {
    name: String,
    /// 원본마다(프로젝트 순서) 이름과 카메라로 쓸지.
    items: Vec<(AssetId, String, bool)>,
    sync: SyncPoint,
    /// 첫 카메라가 아닌 것들을 더 뒤에 놓을 프레임 수.
    offset: i64,
    audio: MulticamAudio,
}

/// 클립 ▸ 클립 병합… 창의 내용.
#[derive(Clone)]
pub(super) struct MergeDialog {
    name: String,
    /// 원본마다(프로젝트 순서) 이름과 병합할지.
    items: Vec<(AssetId, String, bool)>,
    sync: SyncPoint,
    /// 영상 클립이 아닌 것들을 더 뒤에 놓을 프레임 수.
    offset: i64,
    /// AV 클립에서 오디오 제거: 영상 클립의 소리는 넣지 않는다.
    remove_video_audio: bool,
}

/// 클립 ▸ 동기화… 창의 내용.
#[derive(Clone)]
pub(super) struct SyncDialog {
    clips: Vec<ClipId>,
    point: SyncPoint,
    /// 기준이 아닌 묶음들을 더 뒤에 놓을 프레임 수.
    offset: i64,
    /// 기준 트랙. 없으면 가장 아래 비디오 트랙의 묶음이 기준이다.
    reference: Option<TrackId>,
}

/// 클립 ▸ 멀티 카메라 ▸ 카메라 편집… 창의 내용.
#[derive(Clone)]
pub(super) struct CamerasDialog {
    sequence: AssetId,
    /// 카메라마다 이름과 보이기.
    cameras: Vec<(String, bool)>,
    audio: MulticamAudio,
}

/// 진행 중인 소리로 맞추기: 끝나면 기준점을 채워 보낼 명령과 구간마다의 열쇠(원본·대표 클립 번호).
pub(super) struct AudioSync {
    result: Receiver<Result<Option<Vec<Tick>>, String>>,
    cancel: Arc<AtomicBool>,
    thread: JoinHandle<()>,
    then: EditCommand,
    keys: Vec<u64>,
}

/// 오프셋으로 줄 수 있는 가장 큰 프레임 수(FilmCraft와 같다).
const MAX_OFFSET: i64 = 100_000;

/// 동기화 지점 고르기(FilmCraft와 같은 다섯 가지)와 오프셋. 타임코드는 시를 무시할 수 있고, 클립 마커는 이름으로 고를
/// 수 있다.
fn sync_choice(ui: &mut egui::Ui, point: &mut SyncPoint, offset: &mut i64) {
    ui.label(RichText::new(t!("동기화 지점:")).color(theme::text_dim()));
    ui.horizontal_wrapped(|ui| {
        ui.radio_value(point, SyncPoint::InPoints, tc!("sync_point", "시작 표시"));
        ui.radio_value(point, SyncPoint::OutPoints, tc!("sync_point", "끝 표시"));
        let timecode = matches!(point, SyncPoint::Timecode { .. });
        if ui.radio(timecode, t!("타임코드")).clicked() && !timecode {
            *point = SyncPoint::Timecode { ignore_hours: false };
        }
        let markers = matches!(point, SyncPoint::ClipMarkers { .. });
        if ui.radio(markers, t!("클립 마커")).clicked() && !markers {
            *point = SyncPoint::ClipMarkers { name: String::new() };
        }
        let audio = matches!(point, SyncPoint::Audio(_));
        if ui.radio(audio, t!("오디오")).clicked() && !audio {
            *point = SyncPoint::Audio(Vec::new());
        }
    });
    match point {
        SyncPoint::Timecode { ignore_hours } => {
            ui.checkbox(ignore_hours, t!("시 무시"));
        }
        SyncPoint::ClipMarkers { name } => {
            ui.horizontal(|ui| {
                ui.label(RichText::new(t!("마커 이름:")).color(theme::text_dim()));
                let r = ui.add(
                    egui::TextEdit::singleline(name)
                        .hint_text(t!("첫 마커"))
                        .desired_width(160.0),
                );
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, t!("마커 이름")));
            });
        }
        _ => {}
    }
    ui.horizontal(|ui| {
        ui.label(RichText::new(t!("오프셋:")).color(theme::text_dim()));
        let r = ui.add(
            egui::DragValue::new(offset)
                .range(-MAX_OFFSET..=MAX_OFFSET)
                .speed(0.2)
                .suffix(t!(" 프레임")),
        );
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::SpinButton, true, t!("오프셋")));
        r.on_hover_text(t!("기준이 아닌 클립을 그만큼 뒤에 놓습니다(음수면 앞에)."));
    });
}

/// 대화상자 제목.
fn title(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text).font(theme::semibold(14.0)).color(theme::text()));
    ui.add_space(8.0);
}

impl KatarinaApp {
    /// 클립 ▸ 멀티 카메라 소스 시퀀스 만들기…: 프로젝트 패널에서 고른 원본을 골라 둔 채로 연다.
    pub(super) fn open_create_multicam(&mut self) {
        let chosen = self.chosen_items();
        let items = self
            .project
            .assets()
            .iter()
            .filter(|a| !matches!(a.info.kind, MediaKind::Sequence | MediaKind::Graphic))
            .map(|a| (a.id, a.name(), chosen.contains(&a.id)))
            .collect();
        self.create_multicam = Some(CreateDialog {
            name: String::new(),
            items,
            sync: SyncPoint::InPoints,
            offset: 0,
            audio: MulticamAudio::Camera1,
        });
    }

    pub(super) fn create_multicam_dialog(&mut self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        let Some(mut dialog) = self.create_multicam.clone() else {
            return;
        };
        let has_video = |id: AssetId| self.project.asset(id).is_some_and(|a| a.info.video.is_some());
        let first = dialog.items.iter().find(|(id, _, on)| *on && has_video(*id));
        let fallback = first.map_or(String::new(), |(_, name, _)| tf!("{name} 멀티캠", name));
        let ready = first.is_some();
        let mut done = None;
        let frame = egui::Frame::popup(&ctx.global_style()).inner_margin(egui::Margin::same(18));
        let modal = egui::Modal::new(egui::Id::unique("create-multicam"))
            .frame(frame)
            .show(ctx, |ui| {
                ui.set_width(380.0);
                title(ui, t!("멀티 카메라 소스 시퀀스 만들기"));
                ui.horizontal(|ui| {
                    ui.label(RichText::new(t!("시퀀스 이름:")).color(theme::text_dim()));
                    let edit = egui::TextEdit::singleline(&mut dialog.name)
                        .hint_text(&fallback)
                        .desired_width(f32::INFINITY);
                    let r = ui.add(edit);
                    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, t!("시퀀스 이름")));
                });
                ui.add_space(8.0);
                ui.label(
                    RichText::new(t!("카메라로 쓸 클립(영상이 있는 클립이 카메라 1부터)")).color(theme::text_dim()),
                );
                egui::ScrollArea::vertical().max_height(160.0).show(ui, |ui| {
                    if dialog.items.is_empty() {
                        ui.label(RichText::new(t!("(가져온 클립 없음)")).color(theme::text_faint()));
                    }
                    for (_, name, on) in &mut dialog.items {
                        ui.checkbox(on, name.as_str());
                    }
                });
                ui.add_space(8.0);
                sync_choice(ui, &mut dialog.sync, &mut dialog.offset);
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new(t!("오디오:")).color(theme::text_dim()));
                    ui.radio_value(&mut dialog.audio, MulticamAudio::Camera1, t!("카메라 1"));
                    ui.radio_value(&mut dialog.audio, MulticamAudio::AllCameras, t!("모든 카메라"));
                    ui.radio_value(&mut dialog.audio, MulticamAudio::SwitchAudio, t!("오디오 전환"));
                });
                if let Some(pressed) = super::tracks_dialog::buttons(ui, ready) {
                    done = Some(pressed);
                }
            });
        if ready && ctx.input(|i| i.key_pressed(Key::Enter)) && !ctx.egui_wants_keyboard_input() {
            done = Some(true);
        }
        if modal.should_close() {
            done = Some(false);
        }
        match done {
            Some(true) => {
                let items: Vec<AssetId> = dialog
                    .items
                    .iter()
                    .filter(|(_, _, on)| *on)
                    .map(|(id, _, _)| *id)
                    .collect();
                let audio_sync = matches!(dialog.sync, SyncPoint::Audio(_));
                // 소리는 원본 전체를, 만들 때와 같은 순서(영상이 있는 것 먼저)로 맞댄다.
                let mut sources: Vec<(AssetId, Tick, Tick)> = items
                    .iter()
                    .filter_map(|id| self.project.asset(*id))
                    .map(|a| (a.id, Tick(0), a.info.duration()))
                    .collect();
                sources.sort_by_key(|(id, _, _)| !has_video(*id));
                let command = EditCommand::CreateMulticam {
                    items,
                    name: dialog.name.trim().to_string(),
                    sync: dialog.sync,
                    offset: dialog.offset,
                    audio: dialog.audio,
                };
                if audio_sync {
                    self.start_audio_sync(command, sources);
                } else {
                    actions.push(Action::Edit(Box::new(command)));
                }
                self.create_multicam = None;
            }
            Some(false) => self.create_multicam = None,
            None => self.create_multicam = Some(dialog),
        }
    }

    /// 클립 ▸ 클립 병합…: 프로젝트 패널에서 고른 원본과 타임라인에서 고른 클립들의 원본을 골라 둔 채로 연다.
    pub(super) fn open_merge_clips(&mut self) {
        let mut chosen: Vec<AssetId> = self.chosen_items();
        if let Some(sequence) = self.project.sequence() {
            let picked = self.project.selection().iter().filter_map(|id| sequence.clip(*id));
            chosen.extend(picked.map(|(_, c)| c.asset));
        }
        let items = self
            .project
            .assets()
            .iter()
            .filter(|a| !matches!(a.info.kind, MediaKind::Sequence | MediaKind::Graphic))
            .map(|a| (a.id, a.name(), chosen.contains(&a.id)))
            .collect();
        self.merge_clips = Some(MergeDialog {
            name: String::new(),
            items,
            sync: SyncPoint::InPoints,
            offset: 0,
            remove_video_audio: false,
        });
    }

    fn merge_clips_dialog(&mut self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        let Some(mut dialog) = self.merge_clips.clone() else {
            return;
        };
        let has_video = |id: AssetId| self.project.asset(id).is_some_and(|a| a.info.video.is_some());
        let picked: Vec<&(AssetId, String, bool)> = dialog.items.iter().filter(|(_, _, on)| *on).collect();
        let count = picked.len();
        let videos = picked.iter().filter(|(id, _, _)| has_video(*id)).count();
        let sounds = count - videos;
        // 영상 클립(없으면 첫 소리 클립)이 기준이다.
        let first = picked.iter().find(|(id, _, _)| has_video(*id)).or(picked.first());
        let fallback = first.map_or(String::new(), |(_, name, _)| tf!("{name} - 병합됨", name));
        let ready = videos <= 1 && (1..=katarina_core::MAX_MERGED_AUDIO).contains(&sounds) && count >= 2;
        let mut done = None;
        let frame = egui::Frame::popup(&ctx.global_style()).inner_margin(egui::Margin::same(18));
        let modal = egui::Modal::new(egui::Id::unique("merge-clips"))
            .frame(frame)
            .show(ctx, |ui| {
                ui.set_width(380.0);
                title(ui, t!("클립 병합"));
                ui.horizontal(|ui| {
                    ui.label(RichText::new(t!("이름:")).color(theme::text_dim()));
                    let edit = egui::TextEdit::singleline(&mut dialog.name)
                        .hint_text(&fallback)
                        .desired_width(f32::INFINITY);
                    let r = ui.add(edit);
                    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, t!("병합된 클립 이름")));
                });
                ui.add_space(8.0);
                let hint = tf!(
                    "병합할 클립(영상 클립 하나와 소리만 있는 클립 1–{max}개)",
                    max = katarina_core::MAX_MERGED_AUDIO
                );
                ui.label(RichText::new(hint).color(if ready || count < 2 {
                    theme::text_dim()
                } else {
                    theme::WARNING
                }));
                egui::ScrollArea::vertical().max_height(160.0).show(ui, |ui| {
                    if dialog.items.is_empty() {
                        ui.label(RichText::new(t!("(가져온 클립 없음)")).color(theme::text_faint()));
                    }
                    for (_, name, on) in &mut dialog.items {
                        ui.checkbox(on, name.as_str());
                    }
                });
                ui.add_space(8.0);
                sync_choice(ui, &mut dialog.sync, &mut dialog.offset);
                ui.add_space(4.0);
                ui.checkbox(&mut dialog.remove_video_audio, t!("AV 클립에서 오디오 제거"));
                if let Some(pressed) = super::tracks_dialog::buttons(ui, ready) {
                    done = Some(pressed);
                }
            });
        if ready && ctx.input(|i| i.key_pressed(Key::Enter)) && !ctx.egui_wants_keyboard_input() {
            done = Some(true);
        }
        if modal.should_close() {
            done = Some(false);
        }
        match done {
            Some(true) => {
                let items: Vec<AssetId> = dialog
                    .items
                    .iter()
                    .filter(|(_, _, on)| *on)
                    .map(|(id, _, _)| *id)
                    .collect();
                let audio_sync = matches!(dialog.sync, SyncPoint::Audio(_));
                // 소리는 원본 전체를, 병합할 때와 같은 순서(영상 클립 먼저)로 맞댄다.
                let mut sources: Vec<(AssetId, Tick, Tick)> = items
                    .iter()
                    .filter_map(|id| self.project.asset(*id))
                    .map(|a| (a.id, Tick(0), a.info.duration()))
                    .collect();
                sources.sort_by_key(|(id, _, _)| !has_video(*id));
                let command = EditCommand::MergeClips {
                    items,
                    name: dialog.name.trim().to_string(),
                    sync: dialog.sync,
                    offset: dialog.offset,
                    remove_video_audio: dialog.remove_video_audio,
                };
                if audio_sync {
                    self.start_audio_sync(command, sources);
                } else {
                    actions.push(Action::Edit(Box::new(command)));
                }
                self.merge_clips = None;
            }
            Some(false) => self.merge_clips = None,
            None => self.merge_clips = Some(dialog),
        }
    }

    /// 열린 멀티 카메라 대화상자들(만들기, 클립 병합, 동기화, 카메라 편집).
    pub(super) fn multicam_dialogs(&mut self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        self.create_multicam_dialog(ctx, actions);
        self.merge_clips_dialog(ctx, actions);
        self.sync_dialog(ctx, actions);
        self.cameras_dialog(ctx, actions);
    }

    /// 클립 ▸ 동기화…: 고른 클립들로 연다.
    fn open_sync_dialog(&mut self) {
        self.sync_dialog = Some(SyncDialog {
            clips: self.project.selection().to_vec(),
            point: SyncPoint::InPoints,
            offset: 0,
            reference: None,
        });
    }

    fn sync_dialog(&mut self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        let Some(mut dialog) = self.sync_dialog.clone() else {
            return;
        };
        let sequence = self.project.sequence();
        let found = sequence.and_then(|s| s.sync_units(&dialog.clips, false).ok());
        let units = found.as_ref().map_or(0, |(units, _)| units.len());
        // 기준으로 고를 수 있는 트랙: 맞출 클립이 놓인 것(비디오 먼저, 아래 트랙부터).
        let tracks: Vec<(TrackId, String)> = sequence
            .zip(found.as_ref())
            .map(|(s, (units, _))| {
                let members = || units.iter().flat_map(|u| &u.members);
                s.tracks()
                    .filter(|t| members().any(|m| t.clip(*m).is_some()))
                    .map(|t| (t.id, t.name.clone()))
                    .collect()
            })
            .unwrap_or_default();
        if dialog.reference.is_some_and(|r| !tracks.iter().any(|(id, _)| *id == r)) {
            dialog.reference = None;
        }
        let mut done = None;
        let frame = egui::Frame::popup(&ctx.global_style()).inner_margin(egui::Margin::same(18));
        let modal = egui::Modal::new(egui::Id::unique("synchronize"))
            .frame(frame)
            .show(ctx, |ui| {
                ui.set_width(360.0);
                title(ui, t!("클립 동기화"));
                ui.label(
                    RichText::new(tf!(
                        "클립 묶음 {units}개를 맞춥니다. 기준 트랙의 묶음은 그대로 있습니다.",
                        units
                    ))
                    .color(theme::text_dim()),
                );
                ui.add_space(8.0);
                sync_choice(ui, &mut dialog.point, &mut dialog.offset);
                ui.horizontal(|ui| {
                    ui.label(RichText::new(t!("기준 트랙:")).color(theme::text_dim()));
                    let lowest = t!("가장 아래 비디오 트랙");
                    let shown = tracks
                        .iter()
                        .find(|(id, _)| Some(*id) == dialog.reference)
                        .map_or(lowest, |(_, name)| name.as_str());
                    let r = egui::ComboBox::from_id_salt("sync-reference")
                        .selected_text(shown)
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut dialog.reference, None, lowest);
                            for (id, name) in &tracks {
                                ui.selectable_value(&mut dialog.reference, Some(*id), name);
                            }
                        });
                    r.response
                        .widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, t!("기준 트랙")));
                });
                if let Some(pressed) = super::tracks_dialog::buttons(ui, units >= 2) {
                    done = Some(pressed);
                }
            });
        if units >= 2 && ctx.input(|i| i.key_pressed(Key::Enter)) && !ctx.egui_wants_keyboard_input() {
            done = Some(true);
        }
        if modal.should_close() {
            done = Some(false);
        }
        match done {
            Some(true) => {
                self.sync_dialog = None;
                let command = EditCommand::Synchronize {
                    clips: dialog.clips.clone(),
                    point: dialog.point.clone(),
                    offset: dialog.offset,
                    reference: dialog.reference,
                };
                if !matches!(dialog.point, SyncPoint::Audio(_)) {
                    actions.push(Action::Edit(Box::new(command)));
                    return;
                }
                // 묶음마다 대표 클립이 쓰는 원본 구간을 맞댄다.
                let Some(sequence) = self.project.sequence() else {
                    return;
                };
                let rate = sequence.frame_rate();
                let Ok((units, _)) = sequence.sync_units(&dialog.clips, true) else {
                    return;
                };
                let sources: Vec<(u64, AssetId, Tick, Tick)> = units
                    .iter()
                    .filter_map(|u| sequence.clip(u.representative).map(|(_, c)| c))
                    .map(|c| (c.id.0, c.asset, c.source_in, rate.frame_to_tick(c.frames)))
                    .collect();
                if sources.len() != units.len() || sources.iter().any(|s| self.project.asset(s.1).is_none()) {
                    let error = crate::text::edit_error(&katarina_core::EditError::NoSyncPoint);
                    self.say(MessageKind::Error, error.unwrap_or_default());
                    return;
                }
                let keys = sources.iter().map(|s| s.0).collect();
                let ranges = sources.iter().map(|s| (s.1, s.2, s.3)).collect();
                self.start_audio_sync_with(command, keys, ranges);
            }
            Some(false) => self.sync_dialog = None,
            None => self.sync_dialog = Some(dialog),
        }
    }

    /// 카메라 편집할 멀티 카메라 소스 시퀀스: 고른 멀티 카메라 클립, 재생 헤드의 멀티 카메라 클립, 프로젝트 패널에서
    /// 고른 멀티 카메라 소스 시퀀스 순서로 찾는다.
    fn cameras_target(&self) -> Option<AssetId> {
        let chosen = self
            .chosen_multicam_clips()
            .first()
            .and_then(|id| Some(self.project.sequence()?.clip(*id)?.1.asset));
        let at_playhead = || self.project.multicam_at(self.project.playhead()).map(|(c, _)| c.asset);
        let item = || self.chosen_item().filter(|id| self.project.camera_count(*id).is_some());
        chosen.or_else(at_playhead).or_else(item)
    }

    fn open_cameras_dialog(&mut self) {
        let Some(sequence) = self.cameras_target() else { return };
        let Some(source) = self.project.sequence_by_id(sequence).and_then(|s| s.multicam()) else {
            return;
        };
        self.cameras_dialog = Some(CamerasDialog {
            sequence,
            cameras: source.cameras.iter().map(|c| (c.name.clone(), c.enabled)).collect(),
            audio: source.audio,
        });
    }

    fn cameras_dialog(&mut self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        let Some(mut dialog) = self.cameras_dialog.clone() else {
            return;
        };
        let ready = dialog.cameras.iter().any(|(_, on)| *on);
        let mut done = None;
        let frame = egui::Frame::popup(&ctx.global_style()).inner_margin(egui::Margin::same(18));
        let modal = egui::Modal::new(egui::Id::unique("edit-cameras"))
            .frame(frame)
            .show(ctx, |ui| {
                ui.set_width(360.0);
                title(ui, t!("카메라 편집"));
                ui.label(RichText::new(t!("멀티 카메라 보기에 보일 카메라(끄면 숨깁니다)")).color(theme::text_dim()));
                ui.add_space(4.0);
                egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                    for (k, (name, on)) in dialog.cameras.iter_mut().enumerate() {
                        ui.horizontal(|ui| {
                            let r = ui.checkbox(on, "");
                            r.widget_info(|| {
                                egui::WidgetInfo::selected(
                                    egui::Role::CheckBox,
                                    true,
                                    *on,
                                    tf!("카메라 {n} 보이기", n = k + 1),
                                )
                            });
                            ui.label(format!("{}", k + 1));
                            let r = ui.add(egui::TextEdit::singleline(name).desired_width(f32::INFINITY));
                            r.widget_info(|| {
                                egui::WidgetInfo::labeled(
                                    egui::Role::TextInput,
                                    true,
                                    tf!("카메라 {n} 이름", n = k + 1),
                                )
                            });
                        });
                    }
                });
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new(t!("오디오:")).color(theme::text_dim()));
                    ui.radio_value(&mut dialog.audio, MulticamAudio::Camera1, t!("카메라 1"));
                    ui.radio_value(&mut dialog.audio, MulticamAudio::AllCameras, t!("모든 카메라"));
                    ui.radio_value(&mut dialog.audio, MulticamAudio::SwitchAudio, t!("오디오 전환"));
                });
                if let Some(pressed) = super::tracks_dialog::buttons(ui, ready) {
                    done = Some(pressed);
                }
            });
        if ready && ctx.input(|i| i.key_pressed(Key::Enter)) && !ctx.egui_wants_keyboard_input() {
            done = Some(true);
        }
        if modal.should_close() {
            done = Some(false);
        }
        match done {
            Some(true) => {
                actions.push(Action::Edit(Box::new(EditCommand::EditCameras {
                    sequence: dialog.sequence,
                    cameras: dialog.cameras,
                    audio: dialog.audio,
                })));
                self.cameras_dialog = None;
            }
            Some(false) => self.cameras_dialog = None,
            None => self.cameras_dialog = Some(dialog),
        }
    }

    /// 원본 전체를 맞대는 소리로 맞추기(만들기 창): 열쇠는 원본 번호다.
    fn start_audio_sync(&mut self, then: EditCommand, sources: Vec<(AssetId, Tick, Tick)>) {
        let keys = sources.iter().map(|(id, _, _)| id.0).collect();
        self.start_audio_sync_with(then, keys, sources);
    }

    /// 작업 스레드에서 구간들(원본, 시작, 길이)의 소리를 맞댄다. 끝나면 [`Self::pump_audio_sync`]가 `then`을 보낸다.
    fn start_audio_sync_with(&mut self, then: EditCommand, keys: Vec<u64>, sources: Vec<(AssetId, Tick, Tick)>) {
        let Ok(tools) = self.tools.clone() else { return };
        if self.audio_sync.is_some() {
            self.say(MessageKind::Info, t!("소리로 맞추는 중입니다. 끝난 뒤에 다시 하세요."));
            return;
        }
        let ranges: Vec<_> = sources
            .iter()
            .filter_map(|(id, from, length)| Some((self.project.asset(*id)?.clone(), *from, *length)))
            .collect();
        let (tx, rx) = mpsc::channel();
        let ctx = self.ctx.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = cancel.clone();
        let thread = thread::spawn(move || {
            let borrowed: Vec<_> = ranges.iter().map(|(a, from, length)| (a, *from, *length)).collect();
            let _ = tx.send(katarina_media::sync::audio_anchors(&tools, &borrowed, &worker_cancel));
            ctx.request_repaint();
        });
        self.audio_sync = Some(AudioSync {
            result: rx,
            cancel,
            thread,
            then,
            keys,
        });
    }

    /// 진행 중인 소리로 맞추기를 멈춘다(결과는 [`Self::pump_audio_sync`]가 받는다).
    pub(super) fn cancel_audio_sync(&mut self) {
        if let Some(job) = &self.audio_sync {
            job.cancel.store(true, Ordering::Release);
        }
    }

    /// 창을 닫을 때: 소리로 맞추기를 멈추고 FFmpeg가 끝날 때까지 기다린다.
    pub(super) fn stop_audio_sync(&mut self) {
        if let Some(job) = self.audio_sync.take() {
            job.cancel.store(true, Ordering::Release);
            let _ = job.thread.join();
        }
    }

    /// 끝난 소리로 맞추기: 찾은 기준점으로 만들기·동기화를 한다.
    pub(super) fn pump_audio_sync(&mut self) {
        let Some(result) = self.audio_sync.as_ref().and_then(|j| j.result.try_recv().ok()) else {
            return;
        };
        let Some(job) = self.audio_sync.take() else { return };
        let cancelled = job.cancel.load(Ordering::Acquire);
        match result {
            Ok(Some(anchors)) => {
                let found = SyncPoint::Audio(job.keys.into_iter().zip(anchors).collect());
                let mut command = job.then;
                match &mut command {
                    EditCommand::CreateMulticam { sync, .. } | EditCommand::MergeClips { sync, .. } => *sync = found,
                    EditCommand::Synchronize { point, .. } => *point = found,
                    _ => {}
                }
                let created = matches!(
                    command,
                    EditCommand::CreateMulticam { .. } | EditCommand::MergeClips { .. }
                );
                let steps = self.project.history().len();
                self.edit(command);
                if created && self.project.history().len() != steps {
                    self.choose(self.project.sequences().last().map(|s| s.id()));
                }
            }
            Ok(None) => self.say(
                MessageKind::Error,
                t!("소리로 맞출 곳을 찾지 못했습니다. 모든 클립에 같은 소리가 녹음되어 있어야 합니다."),
            ),
            Err(_) if cancelled => self.say(MessageKind::Info, t!("소리로 맞추기를 취소했습니다.")),
            Err(error) => {
                log::warn!("could not read the audio to synchronize: {error}");
                self.say(MessageKind::Error, t!("소리를 읽지 못해 맞추지 못했습니다."));
            }
        }
    }

    /// 상태 표시줄에 보일 진행 중인 소리로 맞추기.
    pub(super) fn audio_syncing(&self) -> bool {
        self.audio_sync.is_some()
    }

    /// 보기 ▸ 멀티 카메라 보기를 켜거나 끈다. 녹화하던 것은 끄기 전에 적용한다.
    pub(super) fn toggle_camera_view(&mut self) {
        if self.cameras.is_some() {
            self.finish_take();
            self.cameras = None;
            return;
        }
        // 비교 보기와 함께 보이지 않는다.
        if self.program_view.display() == crate::monitor::DisplayMode::Comparison {
            self.program_view.set_display(crate::monitor::DisplayMode::Composite);
        }
        let player = self.tools.as_ref().ok().map(|tools| {
            let ctx = self.ctx.clone();
            let player = Player::new(tools.clone(), AudioBackend::Disabled, move || ctx.request_repaint());
            super::set_resolutions(&player, &self.program_view);
            player.set_proxies(self.prefs.proxies);
            player
        });
        self.cameras = Some(CameraView {
            player,
            texture: None,
            shown: None,
            layout: CameraPage::of(1, 0),
            total: 0,
            record: false,
            take: None,
            synced: None,
        });
        self.sync_camera_grid();
    }

    /// 격자를 편집과 보는 시퀀스에 맞춰 다시 그린다.
    pub(super) fn sync_camera_grid(&mut self) {
        let Some(view) = self.cameras.as_mut() else { return };
        let at = self.project.playhead();
        let built = self.project.camera_grid(at, view.layout.page);
        // 격자가 없는 동안에는 보던 쪽을 기억한다.
        if let Some((_, layout)) = &built {
            view.layout = *layout;
        }
        view.total = built.as_ref().map_or(0, |(plan, _)| plan.total_frames);
        if let Some(player) = &view.player {
            player.set_plan(built.map(|(plan, _)| Arc::new(plan)), at);
        }
    }

    /// 프레임마다: 녹화를 시작·끝내고, 격자를 프로그램 플레이어에 맞춰 재생하고, 다 된 격자 화면을 받아 둔다.
    pub(super) fn pump_cameras(&mut self) {
        let Some((playing, at, speed)) = self.snapshot.as_ref().map(|s| (s.playing, s.position, s.speed)) else {
            return;
        };
        let Some(view) = self.cameras.as_mut() else { return };
        if playing && view.record && view.take.is_none() {
            let source = self.project.multicam_at(at).map(|(clip, _)| clip.asset);
            view.take = source.map(|source| Take {
                source,
                cuts: Vec::new(),
            });
        }
        if !playing && view.take.is_some() {
            self.finish_take();
        }
        let Some(view) = self.cameras.as_mut() else { return };
        let Some(player) = &view.player else { return };
        let grid = player.poll();
        let to = SeqFrame(at.0.min(view.total));
        let settled = view.synced.is_none_or(|t| t.elapsed() > RESYNC_AFTER);
        match (playing, grid.playing) {
            (true, false) if at.0 < view.total => {
                player.seek(to);
                player.play_at(speed);
                view.synced = Some(Instant::now());
            }
            (false, true) => {
                player.pause();
                player.seek(to);
            }
            (false, false) if grid.position != to => player.seek(to),
            (true, true) if grid.speed != speed || ((grid.position.0 - at.0).abs() > DRIFT_FRAMES && settled) => {
                player.seek(to);
                player.play_at(speed);
                view.synced = Some(Instant::now());
            }
            _ => {}
        }
        source::show_frame(
            &self.ctx,
            "cameras",
            grid.frame.as_ref(),
            crate::monitor::DisplayMode::Composite,
            &mut view.texture,
            &mut view.shown,
        );
    }

    /// 녹화를 끝낸다: 고른 카메라들을 한 번의 편집으로 적용한다.
    fn finish_take(&mut self) {
        let Some(take) = self.cameras.as_mut().and_then(|v| v.take.take()) else {
            return;
        };
        if take.cuts.is_empty() {
            return;
        }
        let end = self.project.playhead();
        self.edit(EditCommand::RecordCameras {
            source: take.source,
            cuts: take.cuts,
            end,
        });
    }

    /// 멀티 카메라 녹화 켜기/끄기(0). 녹화하던 것은 끌 때 적용한다.
    pub(super) fn toggle_camera_record(&mut self) {
        let Some(view) = self.cameras.as_mut() else { return };
        view.record = !view.record;
        if !view.record {
            self.finish_take();
        }
    }

    /// 멀티 카메라 소스 시퀀스 `source`의 보이는 카메라 가운데 격자의 `n`번째 칸의 것(1–9, 칸 누르기). 멀티 카메라
    /// 보기가 넘겨 본 쪽의 칸이다(FilmCraft와 같다). 보기가 꺼져 있으면 첫 쪽.
    fn shown_camera(&self, source: AssetId, n: usize) -> Option<u16> {
        let shown = self.project.sequence_by_id(source)?.multicam()?.shown();
        let first = self.cameras.as_ref().map_or(0, |v| v.layout.first);
        shown.get(first + n).map(|angle| *angle as u16)
    }

    /// 멀티 카메라 보기의 격자를 `by`쪽 넘긴다.
    pub(super) fn turn_camera_page(&mut self, by: i64) {
        let Some(view) = self.cameras.as_mut() else { return };
        let page = (view.layout.page as i64 + by).clamp(0, view.layout.pages as i64 - 1) as usize;
        if page != view.layout.page {
            view.layout.page = page;
            self.sync_camera_grid();
        }
    }

    /// 카메라 고르기(1–9, 격자 칸 누르기, `n`은 보이는 카메라 가운데 0부터): 녹화하며 재생 중이면 그 자리부터, 아니면
    /// 재생 헤드의 멀티 카메라 클립이 그 카메라를 보인다.
    pub(super) fn select_camera(&mut self, n: usize) {
        let at = self.project.playhead();
        if let Some(source) = self.cameras.as_ref().and_then(|v| v.take.as_ref()).map(|t| t.source) {
            let angle = self.shown_camera(source, n);
            if let (Some(angle), Some(take)) = (angle, self.cameras.as_mut().and_then(|v| v.take.as_mut())) {
                take.cuts.push((at, angle));
            }
            return;
        }
        match self.project.multicam_at(at) {
            Some((clip, _)) => {
                let clips = vec![clip.id];
                let Some(angle) = self.shown_camera(clip.asset, n) else {
                    return;
                };
                self.edit(EditCommand::SwitchCamera { clips, angle });
            }
            None => self.say(MessageKind::Info, t!("재생 헤드에 멀티 카메라 클립 없음")),
        }
    }

    /// 재생 헤드의 멀티 카메라 클립과 그 `n`번째 보이는 카메라.
    fn camera_at_playhead(&self, n: usize) -> Option<u16> {
        let (clip, _) = self.project.multicam_at(self.project.playhead())?;
        self.shown_camera(clip.asset, n)
    }

    /// 고른 클립 가운데 멀티 카메라 클립(사용을 끈 것도).
    fn chosen_multicam_clips(&self) -> Vec<ClipId> {
        let Some(sequence) = self.project.sequence() else {
            return Vec::new();
        };
        self.project
            .selection()
            .iter()
            .copied()
            .filter(|id| {
                sequence
                    .clip(*id)
                    .is_some_and(|(_, c)| self.project.camera_count(c.asset).is_some())
            })
            .collect()
    }

    /// 멀티 카메라 명령을 실행한다. 다른 명령이면 거짓.
    pub(super) fn run_multicam(&mut self, command: Command) -> bool {
        match command {
            Command::CreateMulticam => self.open_create_multicam(),
            Command::MergeClips => self.open_merge_clips(),
            Command::EnableMulticam => {
                let clips = self.chosen_multicam_clips();
                self.edit(EditCommand::ToggleMulticam { clips });
            }
            Command::FlattenMulticam => {
                let clips = self.chosen_multicam_clips();
                self.edit(EditCommand::FlattenMulticam { clips });
            }
            Command::EditCameras => self.open_cameras_dialog(),
            Command::Synchronize => self.open_sync_dialog(),
            Command::Camera(n) => {
                let clips = self.chosen_multicam_clips();
                self.edit(EditCommand::SwitchCamera { clips, angle: n.into() });
            }
            Command::SelectCamera(n) => self.select_camera(n.into()),
            Command::CutToCamera(n) => {
                let at = self.project.playhead();
                if let Some(angle) = self.camera_at_playhead(n.into()) {
                    self.edit(EditCommand::CutToCamera { at, angle });
                }
            }
            Command::MulticamView => self.toggle_camera_view(),
            Command::MulticamRecord => self.toggle_camera_record(),
            _ => return false,
        }
        true
    }

    /// 멀티 카메라 명령을 지금 쓸 수 있는지. 다른 명령이면 `None`.
    pub(super) fn multicam_enabled(&self, command: Command) -> Option<bool> {
        let at_playhead = |n: u8| self.camera_at_playhead(n.into()).is_some();
        let first_chosen = || {
            let id = *self.chosen_multicam_clips().first()?;
            let clip = self.project.sequence()?.clip(id)?.1.clone();
            Some((clip.camera(), self.project.camera_count(clip.asset)?))
        };
        Some(match command {
            // 소리가 있는 것을 포함해 파일 원본이 둘 이상 있어야 한다.
            Command::MergeClips => {
                let files = || {
                    let all = self.project.assets().iter();
                    all.filter(|a| !matches!(a.info.kind, MediaKind::Sequence | MediaKind::Graphic))
                };
                files().count() >= 2 && files().any(|a| a.info.video.is_none() && a.info.audio.is_some())
            }
            Command::CreateMulticam => self
                .project
                .assets()
                .iter()
                .any(|a| a.info.video.is_some() && !matches!(a.info.kind, MediaKind::Sequence | MediaKind::Graphic)),
            Command::EnableMulticam => !self.chosen_multicam_clips().is_empty(),
            Command::FlattenMulticam => self.chosen_multicam_clips().iter().any(|id| {
                self.project
                    .sequence()
                    .and_then(|s| s.clip(*id))
                    .is_some_and(|(_, c)| c.camera().enabled)
            }),
            Command::EditCameras => self.cameras_target().is_some(),
            Command::Synchronize => self
                .project
                .sequence()
                .is_some_and(|s| s.sync_units(self.project.selection(), false).is_ok()),
            Command::Camera(n) => first_chosen().is_some_and(|(pick, count)| pick.enabled && usize::from(n) < count),
            Command::SelectCamera(n) => at_playhead(n) || self.cameras.as_ref().is_some_and(|v| v.take.is_some()),
            Command::CutToCamera(n) => at_playhead(n),
            Command::MulticamView => true,
            Command::MulticamRecord => self.cameras.is_some(),
            _ => return None,
        })
    }

    /// 멀티 카메라 메뉴 항목이 켜져 있는지. 다른 명령이면 `None`.
    pub(super) fn multicam_checked(&self, command: Command) -> Option<bool> {
        let first = || {
            let id = *self.chosen_multicam_clips().first()?;
            Some(self.project.sequence()?.clip(id)?.1.camera())
        };
        Some(match command {
            Command::EnableMulticam => {
                let sequence = self.project.sequence();
                let clips = self.chosen_multicam_clips();
                !clips.is_empty()
                    && clips.iter().all(|id| {
                        sequence
                            .and_then(|s| s.clip(*id))
                            .is_some_and(|(_, c)| c.camera().enabled)
                    })
            }
            Command::Camera(n) => first().is_some_and(|pick| pick.enabled && pick.angle == u16::from(n)),
            Command::MulticamView => self.cameras.is_some(),
            _ => return None,
        })
    }

    /// 프로그램 모니터에 그릴 카메라 격자(멀티 카메라 보기가 켜져 있을 때).
    pub(super) fn camera_grid_input(&self) -> Option<CameraGrid<'_>> {
        let view = self.cameras.as_ref()?;
        let found = self.project.multicam_at(self.project.playhead());
        // 칸 k는 이 쪽의 k번째 보이는 카메라다.
        let shown: Vec<usize> = found.map(|(_, source)| source.shown()).unwrap_or_default();
        let layout = view.layout;
        let per = layout.columns * layout.columns;
        let tile = |angle: u16| {
            let at = shown.iter().position(|a| *a == usize::from(angle))?;
            at.checked_sub(layout.first).filter(|k| *k < per)
        };
        let names: Vec<String> = found
            .map(|(_, source)| {
                let on_page = shown.iter().skip(layout.first).take(per);
                on_page.map(|a| source.cameras[*a].name.clone()).collect()
            })
            .unwrap_or_default();
        let live = view
            .take
            .as_ref()
            .and_then(|t| t.cuts.last())
            .and_then(|(_, angle)| tile(*angle));
        Some(CameraGrid {
            texture: view.texture.as_ref(),
            columns: layout.columns,
            first: layout.first,
            page: (layout.page, layout.pages),
            names,
            shown: live.or(found.and_then(|(clip, _)| tile(clip.camera().angle))),
            armed: view.record,
            recording: view.take.is_some(),
            live,
        })
    }
}
