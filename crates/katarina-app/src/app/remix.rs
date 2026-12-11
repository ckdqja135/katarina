//! 클립 ▸ 리믹스(FilmCraft `crates/engine/src/remix.rs`, `crates/ui-egui/src/panels/remix.rs`): 고른 오디오 클립의
//! 음악을 박자 경계에서 잘라 이어 목표 길이로 바꾼다.
//!
//! - 리믹스 사용: 음악을 분석해(작업 스레드, 상태 표시줄에서 취소) 지금 길이 그대로 리믹스한다.
//! - 리믹스 속성…: 목표 길이·세그먼트·변형을 바꿔 다시 짠다. 분석은 최근 8개를 기억해 바로 짠다.
//! - 리믹스 되돌리기: 리믹스하기 전 길이와 원본 시작으로 돌려놓는다.
//!
//! 분석하는 구간은 리믹스하기 전 클립의 원본 구간이다(되풀이해 바꿔도 같은 구간을 다시 짠다).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};

use eframe::egui::{self, DragValue, Key, RichText, Slider};
use katarina_core::{AssetId, Clip, ClipId, EditCommand, MediaKind, TICKS_PER_SECOND, Tick, TrackKind};
use katarina_media::remix::{Analysis, Params, analyze_source, remix_to};

use katarina_i18n::{t, tc, tf};

use super::{KatarinaApp, MessageKind};
use crate::theme;

/// 기억하는 분석 수(FilmCraft와 같다).
const CACHED: usize = 8;

/// 분석한 구간: 원본, 원본 시작, 리믹스하기 전 길이(프레임).
type Key3 = (AssetId, Tick, i64);

#[derive(Default)]
pub(super) struct RemixState {
    draft: Option<Draft>,
    job: Option<Job>,
    cache: Vec<(Key3, Arc<Analysis>)>,
}

/// 리믹스 속성 창.
#[derive(Clone)]
pub(super) struct Draft {
    clip: ClipId,
    seconds: f64,
    segments: u8,
    variations: u8,
    info: String,
}

/// 분석이 끝나면 할 일.
#[derive(Clone, Copy)]
struct Request {
    clip: ClipId,
    key: Key3,
    target: Tick,
    params: Params,
}

struct Job {
    request: Request,
    cancel: Arc<AtomicBool>,
    result: Receiver<Result<Analysis, String>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

fn seconds(t: Tick) -> f64 {
    t.0 as f64 / TICKS_PER_SECOND as f64
}

impl KatarinaApp {
    /// 리믹스의 음악 분석이 진행 중인지.
    pub fn is_remixing(&self) -> bool {
        self.remix.job.is_some()
    }

    /// 리믹스할 수 있는 클립인지: 오디오 트랙에 있고 원본이 소리가 있는 파일이다.
    fn remixable(&self, track: TrackKind, clip: &Clip) -> bool {
        self.project.asset(clip.asset).is_some_and(|asset| {
            track == TrackKind::Audio
                && matches!(asset.info.kind, MediaKind::Movie | MediaKind::AudioOnly)
                && asset.info.audio.is_some()
                && !asset.offline
        })
    }

    /// 리믹스할 클립: 고른 클립 가운데 리믹스할 수 있는 첫 것.
    fn remix_target(&self) -> Option<Clip> {
        let sequence = self.project.sequence()?;
        self.project.selection().iter().find_map(|id| {
            let (track, clip) = sequence.clip(*id)?;
            self.remixable(track.kind, clip).then(|| clip.clone())
        })
    }

    /// 리믹스 도구(FilmCraft `clip.remix`): 끝을 끌어 놓은 길이(프레임)로 음악 클립을 리믹스한다. 리믹스한 클립은
    /// 같은 구간과 세그먼트·변형으로 다시 짠다.
    pub(super) fn remix_to_length(&mut self, clip: ClipId, frames: i64) {
        let Some(sequence) = self.project.sequence() else {
            return;
        };
        let Some((track, c)) = sequence.clip(clip) else { return };
        if !self.remixable(track.kind, c) {
            self.say(
                MessageKind::Error,
                t!("리믹스 도구는 오디오 트랙의 음악 클립에 씁니다."),
            );
            return;
        }
        if self.remix.job.is_some() || self.tools.is_err() {
            return;
        }
        let (key, params) = match &c.remix {
            Some(r) => (
                (c.asset, r.anchor, r.original),
                Params {
                    segments: r.segments,
                    variations: r.variations,
                },
            ),
            None => ((c.asset, c.source_in, c.frames), Params::default()),
        };
        let target = sequence.frame_rate().frame_to_tick(frames.max(1));
        self.remix_with(Request {
            clip,
            key,
            target,
            params,
        });
    }

    /// 리믹스 사용을 쓸 수 있는지: 리믹스하지 않은 클립을 골랐고 분석 중이 아니다.
    pub(super) fn can_enable_remix(&self) -> bool {
        self.remix.job.is_none() && self.tools.is_ok() && self.remix_target().is_some_and(|c| c.remix.is_none())
    }

    /// 리믹스 속성…·리믹스 되돌리기를 쓸 수 있는지: 리믹스한 클립을 골랐고 분석 중이 아니다.
    pub(super) fn can_edit_remix(&self) -> bool {
        self.remix.job.is_none() && self.remix_target().is_some_and(|c| c.remix.is_some())
    }

    pub(super) fn enable_remix(&mut self) {
        let (Some(clip), Some(sequence)) = (self.remix_target(), self.project.sequence()) else {
            return;
        };
        let target = sequence.frame_rate().frame_to_tick(clip.frames);
        self.remix_with(Request {
            clip: clip.id,
            key: (clip.asset, clip.source_in, clip.frames),
            target,
            params: Params::default(),
        });
    }

    pub(super) fn open_remix_properties(&mut self) {
        let Some(clip) = self.remix_target() else { return };
        let (Some(remix), Some(sequence)) = (&clip.remix, self.project.sequence()) else {
            return;
        };
        let now = seconds(sequence.frame_rate().frame_to_tick(clip.frames));
        self.remix.draft = Some(Draft {
            clip: clip.id,
            seconds: seconds(remix.target),
            segments: remix.segments,
            variations: remix.variations,
            info: tf!("현재 길이 {now}초", now = format!("{now:.2}")),
        });
    }

    pub(super) fn revert_remix(&mut self) {
        if let Some(clip) = self.remix_target() {
            self.edit(EditCommand::Remix {
                clip: clip.id,
                remix: None,
            });
        }
    }

    /// 분석이 있으면 바로 짜고, 없으면 분석을 시작한다.
    fn remix_with(&mut self, request: Request) {
        if let Some((_, analysis)) = self.remix.cache.iter().find(|(k, _)| *k == request.key) {
            let analysis = analysis.clone();
            self.finish_remix(request, &analysis);
            return;
        }
        let (Ok(tools), Some(asset), Some(sequence)) = (
            self.tools.clone(),
            self.project.asset(request.key.0).cloned(),
            self.project.sequence(),
        ) else {
            return;
        };
        let rate = sequence.frame_rate();
        let span = (request.key.1, rate.frame_to_tick(request.key.2));
        let (tx, result) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = cancel.clone();
        let ctx = self.ctx.clone();
        let thread = std::thread::Builder::new()
            .name("katarina-remix".into())
            .spawn(move || {
                let outcome = analyze_source(&tools, &asset, span, rate, &worker_cancel);
                let cancelled = worker_cancel.load(Ordering::Relaxed);
                let _ = tx.send(if cancelled { Err(String::new()) } else { outcome });
                ctx.request_repaint();
            });
        match thread {
            Ok(thread) => {
                self.remix.job = Some(Job {
                    request,
                    cancel,
                    result,
                    thread: Some(thread),
                })
            }
            Err(e) => self.say(MessageKind::Error, tf!("리믹스: {e}", e)),
        }
    }

    /// 분석으로 계획을 짜 클립에 담는다.
    fn finish_remix(&mut self, request: Request, analysis: &Analysis) {
        let (_, anchor, original) = request.key;
        match remix_to(analysis, request.target, request.params, anchor, original) {
            Ok(remix) => {
                let length = seconds(remix.len());
                if self.applied(
                    EditCommand::Remix {
                        clip: request.clip,
                        remix: Some(remix),
                    },
                    false,
                ) {
                    self.say(
                        MessageKind::Info,
                        tf!("{length}초로 리믹스했습니다.", length = format!("{length:.2}")),
                    );
                }
            }
            Err(e) => self.say(MessageKind::Error, tf!("리믹스할 수 없습니다: {error}", error = e)),
        }
    }

    /// 상태 표시줄의 말.
    pub(super) fn remix_status(&self) -> Option<&'static str> {
        self.remix.job.as_ref().map(|_| t!("리믹스: 음악 분석 중"))
    }

    pub(super) fn pump_remix(&mut self) {
        let Some(outcome) = self.remix.job.as_ref().and_then(|job| job.result.try_recv().ok()) else {
            return;
        };
        let request = self.remix.job.take().expect("checked").request;
        match outcome {
            Ok(analysis) => {
                let analysis = Arc::new(analysis);
                self.remix.cache.retain(|(k, _)| *k != request.key);
                self.remix.cache.push((request.key, analysis.clone()));
                if self.remix.cache.len() > CACHED {
                    self.remix.cache.remove(0);
                }
                self.finish_remix(request, &analysis);
            }
            Err(error) if error.is_empty() => self.say(MessageKind::Info, t!("리믹스를 취소했습니다.")),
            Err(error) => self.say(MessageKind::Error, tf!("리믹스할 수 없습니다: {error}", error)),
        }
    }

    pub(super) fn cancel_remix(&mut self) {
        if let Some(job) = &self.remix.job {
            job.cancel.store(true, Ordering::Relaxed);
        }
    }

    /// 창을 닫을 때: 분석을 멈추고 기다린다.
    pub(super) fn stop_remix(&mut self) {
        if let Some(mut job) = self.remix.job.take() {
            job.cancel.store(true, Ordering::Relaxed);
            if let Some(thread) = job.thread.take() {
                let _ = thread.join();
            }
        }
    }

    /// 리믹스 속성 창(FilmCraft와 같은 칸).
    pub(super) fn remix_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.remix.draft.take() else {
            return;
        };
        let mut done = None;
        let frame = egui::Frame::popup(&ctx.global_style()).inner_margin(egui::Margin::same(18));
        let modal = egui::Modal::new(egui::Id::unique("remix-properties"))
            .frame(frame)
            .show(ctx, |ui| {
                ui.set_width(340.0);
                ui.label(
                    RichText::new(t!("리믹스 속성"))
                        .font(theme::semibold(14.0))
                        .color(theme::text()),
                );
                ui.add_space(8.0);
                egui::Grid::new("remix-properties-grid")
                    .num_columns(2)
                    .spacing([12.0, 10.0])
                    .show(ui, |ui| {
                        ui.label(t!("목표 길이:"));
                        ui.add(
                            DragValue::new(&mut draft.seconds)
                                .range(1.0..=36_000.0)
                                .speed(0.1)
                                .max_decimals(2)
                                .suffix(t!(" 초")),
                        )
                        .widget_info(|| egui::WidgetInfo::labeled(egui::Role::SpinButton, true, t!("목표 길이")));
                        ui.end_row();
                        ui.label(t!("세그먼트:"));
                        ui.add(Slider::new(&mut draft.segments, 0..=100).text(t!("적게 · 많게")))
                            .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Slider, true, t!("세그먼트")));
                        ui.end_row();
                        ui.label(t!("변형:"));
                        ui.add(Slider::new(&mut draft.variations, 0..=100).text(t!("적게 · 많게")))
                            .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Slider, true, tc!("remix", "변형")));
                        ui.end_row();
                    });
                ui.add_space(6.0);
                ui.label(RichText::new(&draft.info).color(theme::text_dim()));
                ui.add_space(4.0);
                done = super::tracks_dialog::buttons(ui, true);
            });
        if ctx.input(|i| i.key_pressed(Key::Enter)) && !ctx.egui_wants_keyboard_input() {
            done = Some(true);
        }
        if modal.should_close() {
            done = Some(false);
        }
        match done {
            Some(true) => self.apply_remix_draft(&draft),
            Some(false) => {}
            None => self.remix.draft = Some(draft),
        }
    }

    fn apply_remix_draft(&mut self, draft: &Draft) {
        let Some(clip) = self
            .project
            .sequence()
            .and_then(|s| s.clip(draft.clip))
            .map(|(_, c)| c.clone())
        else {
            return;
        };
        let Some(remix) = &clip.remix else { return };
        self.remix_with(Request {
            clip: clip.id,
            key: (clip.asset, remix.anchor, remix.original),
            target: Tick((draft.seconds * TICKS_PER_SECOND as f64).round() as i64),
            params: Params {
                segments: draft.segments,
                variations: draft.variations,
            },
        });
    }
}
