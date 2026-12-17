//! 쇼츠 ▸ 쇼츠 후보 찾기…: 고른 영상에서 짧게 잘라 낼 만한 구간을 AI 없이 찾아 창에 보인다
//! ([`katarina_media::shorts`]). "소스에서 보기"는 소스 모니터에 그 구간을 시작·끝 표시로 열고, "세로 쇼츠 만들기"는
//! 그 구간으로 9:16 시퀀스를 만든다([`EditCommand::ShortsDraft`]). "AI로 다시 고르기"는 채팅 AI에게 후보들을
//! 보여 다시 줄 세운다([`rescore`]). 만든 세로 쇼츠는 "유튜브에 올리기"로 AI의 제목 제안을 채운 유튜브 올리기 창을
//! 연다.
//!
//! 도킹 패널이 아니라 떠 있는 창이다: 작업 영역 파일에 남지 않아, 쇼츠가 없는 빌드와 설정 파일을 함께 써도 된다.
//!
//! ```text
//! ┌ 쇼츠 후보 ────────────────────────────────────┐
//! │ 원본 [강연.mp4 ▾]                  [후보 찾기] │
//! │ ██████░░░░ 장면과 소리를 읽는 중… 42%   [취소] │
//! │ 1   1:12 – 1:41 (29초)                점수 100 │
//! │     장면 전환 5번 · 소리가 갑자기 커짐(+9dB)   │
//! │     [소스에서 보기] [세로 쇼츠 만들기] [유튜브에 올리기] │
//! └───────────────────────────────────────────────┘
//! ```

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, mpsc};

use eframe::egui::{self, Align2, RichText, vec2};
use katarina_core::{AssetId, EditCommand, Marks, MediaKind, TICKS_PER_SECOND, Tick};
use katarina_i18n::{t, tf};
use katarina_media::shorts::{self, Candidate, PickOptions, Reason, SignalError, Signals};

use super::KatarinaApp;
use crate::theme;
use crate::youtube::{TITLE_MAX, Video};

mod rescore;

/// 쇼츠 창의 상태.
#[derive(Default)]
pub(super) struct Shorts {
    open: bool,
    asset: Option<AssetId>,
    job: Option<Job>,
    /// 원본 파일마다 찾은 후보(이 실행 동안만).
    found: HashMap<PathBuf, Vec<Candidate>>,
    error: Option<String>,
    /// "자막 넣기"를 끈 것(기본은 켜져 있다, 이 실행 동안만).
    no_captions: bool,
    /// AI로 다시 고르기(후보마다 AI의 점수, 까닭, 제목 제안).
    ai: rescore::Rescore,
    /// 후보(원본 파일, 시작·끝 틱)마다 만든 세로 쇼츠 시퀀스(이 실행 동안만).
    made: HashMap<(PathBuf, i64, i64), AssetId>,
}

/// 신호를 읽는 중인 작업.
struct Job {
    path: PathBuf,
    cancel: Arc<AtomicBool>,
    /// 0…1000.
    progress: Arc<AtomicU32>,
    done: mpsc::Receiver<Result<Signals, SignalError>>,
}

/// 창에서 누른 것.
enum Todo {
    Find,
    Cancel,
    Show(f64, f64),
    Make(f64, f64),
    /// 만든 세로 쇼츠와 AI의 제목 제안.
    Upload(AssetId, Option<String>),
}

/// 쇼츠 후보가 될 수 있는 항목: 영상이 있는 동영상 파일(하위 클립은 빼고).
fn usable(asset: &katarina_core::MediaAsset) -> bool {
    asset.info.kind == MediaKind::Movie && asset.info.video.is_some() && asset.subclip.is_none()
}

fn tick(seconds: f64) -> Tick {
    Tick((seconds.max(0.0) * TICKS_PER_SECOND as f64).round() as i64)
}

/// `1:12`, `1:02:03`.
fn clock(seconds: f64) -> String {
    let s = seconds.max(0.0).round() as u64;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

fn reason_text(reason: Reason) -> String {
    match reason {
        Reason::Cuts(n) => tf!("장면 전환 {n}번", n),
        Reason::Motion => t!("움직임이 많음").into(),
        Reason::LoudnessJump(db) => tf!("소리가 갑자기 커짐(+{db}dB)", db),
        Reason::Loud => t!("소리가 큼").into(),
        Reason::Active => t!("화면 변화가 많음").into(),
    }
}

impl KatarinaApp {
    /// 쇼츠 ▸ 쇼츠 후보 찾기…: 창을 열고, 프로젝트 패널에서 고른 영상(없으면 전에 본 것이나 첫 영상)의 후보가 아직
    /// 없으면 찾기 시작한다.
    pub(super) fn open_shorts(&mut self) {
        self.shorts.open = true;
        let chosen = self
            .chosen_items()
            .into_iter()
            .rev()
            .find(|id| self.project.asset(*id).is_some_and(usable));
        let kept = self
            .shorts
            .asset
            .filter(|id| self.project.asset(*id).is_some_and(usable));
        let first = self.project.assets().iter().find(|a| usable(a)).map(|a| a.id);
        self.shorts.asset = chosen.or(kept).or(first);
        let path = self
            .shorts
            .asset
            .and_then(|id| self.project.asset(id))
            .map(|a| a.info.path.clone());
        if path.is_some_and(|p| !self.shorts.found.contains_key(&p)) && self.shorts.job.is_none() {
            self.find_shorts();
        }
    }

    /// 고른 원본의 신호를 읽기 시작한다(읽던 것은 그만둔다).
    fn find_shorts(&mut self) {
        if let Some(job) = self.shorts.job.take() {
            job.cancel.store(true, Ordering::Relaxed);
        }
        self.shorts.error = None;
        let Some(asset) = self.shorts.asset.and_then(|id| self.project.asset(id)).cloned() else {
            return;
        };
        let tools = match &self.tools {
            Ok(tools) => tools.clone(),
            Err(error) => {
                self.shorts.error = Some(crate::text::tool_error(error));
                return;
            }
        };
        let path = asset.info.path.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        let progress = Arc::new(AtomicU32::new(0));
        let (tx, done) = mpsc::channel();
        let ctx = self.ctx.clone();
        let (stop, shown) = (cancel.clone(), progress.clone());
        std::thread::spawn(move || {
            let result = shorts::signals(&tools, &asset.info, &stop, &|p| {
                shown.store((p * 1000.0) as u32, Ordering::Relaxed);
                ctx.request_repaint();
            });
            let _ = tx.send(result);
            ctx.request_repaint();
        });
        self.shorts.job = Some(Job {
            path,
            cancel,
            progress,
            done,
        });
    }

    /// 끝난 작업을 거둔다.
    fn poll_shorts(&mut self) {
        let Some(job) = &self.shorts.job else { return };
        let Ok(result) = job.done.try_recv() else { return };
        let path = job.path.clone();
        self.shorts.job = None;
        match result {
            Ok(signals) => {
                self.shorts
                    .found
                    .insert(path, shorts::pick(&signals, &PickOptions::default()));
            }
            Err(SignalError::Cancelled) => {}
            Err(SignalError::NoVideo) => self.shorts.error = Some(t!("영상이 없는 항목입니다.").into()),
            Err(SignalError::Failed(why)) => {
                let last = why.lines().last().unwrap_or_default().to_string();
                self.shorts.error = Some(tf!("영상을 읽지 못했습니다: {error}", error = last));
            }
        }
    }

    /// 지금 보는 원본의 후보(찾은 적이 있으면).
    pub fn shorts_candidates(&self) -> Option<&[Candidate]> {
        let asset = self.project.asset(self.shorts.asset?)?;
        self.shorts.found.get(&asset.info.path).map(Vec::as_slice)
    }

    /// 후보를 찾는 중인지.
    pub fn shorts_busy(&self) -> bool {
        self.shorts.job.is_some()
    }

    pub(super) fn shorts_window(&mut self, ctx: &egui::Context) {
        self.poll_shorts();
        self.poll_rescore();
        if !self.shorts.open {
            return;
        }
        let ai_bar = self.rescore_bar();
        let shown = self.shorts_ranked().unwrap_or_default();
        let mut ai_act = None;
        let assets: Vec<(AssetId, String)> = self
            .project
            .assets()
            .iter()
            .filter(|a| usable(a))
            .map(|a| (a.id, a.name()))
            .collect();
        let current = self
            .shorts
            .asset
            .and_then(|id| self.project.asset(id))
            .map(|a| a.info.path.clone());
        let found = current.as_ref().and_then(|p| self.shorts.found.get(p)).cloned();
        // 줄마다 만든 세로 쇼츠(지운 시퀀스는 빼고).
        let made: Vec<Option<AssetId>> = shown
            .iter()
            .map(|row| {
                let path = current.clone()?;
                let key = (path, tick(row.candidate.start).0, tick(row.candidate.end).0);
                self.shorts
                    .made
                    .get(&key)
                    .copied()
                    .filter(|id| self.project.sequence_by_id(*id).is_some())
            })
            .collect();
        let running = self
            .shorts
            .job
            .as_ref()
            .map(|j| j.progress.load(Ordering::Relaxed).min(1000) as f32 / 1000.0);
        let mut open = true;
        let mut chosen = self.shorts.asset;
        let mut todo = None;
        let transcribed = self
            .shorts
            .asset
            .is_some_and(|id| self.project.transcript(id).is_some());
        let mut captions = !self.shorts.no_captions;
        egui::Window::new(t!("쇼츠 후보"))
            .id(egui::Id::unique("shorts-window"))
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_size(vec2(440.0, 520.0))
            .pivot(Align2::CENTER_CENTER)
            .default_pos(ctx.content_rect().center())
            .show(ctx, |ui| {
                if assets.is_empty() {
                    ui.label(t!("프로젝트에 영상이 없습니다. 영상을 먼저 가져오세요."));
                    return;
                }
                ui.horizontal(|ui| {
                    ui.label(t!("원본"));
                    let name = assets
                        .iter()
                        .find(|(id, _)| Some(*id) == chosen)
                        .map_or_else(String::new, |(_, n)| n.clone());
                    let combo = egui::ComboBox::from_id_salt("shorts-source")
                        .selected_text(name)
                        .width(220.0)
                        .show_ui(ui, |ui| {
                            for (id, name) in &assets {
                                ui.selectable_value(&mut chosen, Some(*id), name);
                            }
                        });
                    combo
                        .response
                        .widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, t!("원본")));
                    let label = if found.is_some() {
                        t!("다시 찾기")
                    } else {
                        t!("후보 찾기")
                    };
                    if ui.add_enabled(running.is_none(), egui::Button::new(label)).clicked() {
                        todo = Some(Todo::Find);
                    }
                });
                if let Some(p) = running {
                    ui.horizontal(|ui| {
                        let percent = (p * 100.0).round() as u32;
                        ui.add(
                            egui::ProgressBar::new(p)
                                .desired_width(300.0)
                                .text(tf!("장면과 소리를 읽는 중… {percent}%", percent)),
                        );
                        if ui.button(t!("취소")).clicked() {
                            todo = Some(Todo::Cancel);
                        }
                    });
                }
                if let Some(error) = &self.shorts.error {
                    ui.colored_label(ui.visuals().error_fg_color, error);
                }
                ui.separator();
                let Some(found) = &found else {
                    if running.is_none() {
                        ui.label(
                            RichText::new(t!(
                                "후보 찾기를 누르면 장면 전환, 움직임, 소리로 쇼츠가 될 만한 구간을 찾습니다."
                            ))
                            .color(theme::text_dim()),
                        );
                    }
                    return;
                };
                if found.is_empty() {
                    ui.label(t!(
                        "쓸 만한 구간을 찾지 못했습니다. 검은 화면, 멈춘 화면, 조용한 곳은 후보에서 뺍니다."
                    ));
                    return;
                }
                if let Some(bar) = &ai_bar {
                    rescore::bar(ui, bar, &mut ai_act);
                    ui.add_space(4.0);
                }
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                    for (i, row) in shown.iter().enumerate() {
                        let c = &row.candidate;
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(format!("{}", i + 1)).strong().size(15.0));
                            ui.label(
                                RichText::new(tf!(
                                    "{start} – {end} ({length}초)",
                                    start = clock(c.start),
                                    end = clock(c.end),
                                    length = c.len().round() as u32
                                ))
                                .font(theme::mono(12.5)),
                            );
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                let score = ui.label(
                                    RichText::new(tf!("점수 {score}", score = row.score)).color(theme::accent()),
                                );
                                if let Some(ai) = &row.ai {
                                    score.on_hover_text(tf!(
                                        "AI {ai} · 신호 {signal}",
                                        ai = ai.score,
                                        signal = c.score
                                    ));
                                }
                            });
                        });
                        let reasons: Vec<String> = c.reasons.iter().map(|r| reason_text(*r)).collect();
                        ui.label(RichText::new(reasons.join(" · ")).color(theme::text_dim()));
                        if let Some(ai) = &row.ai {
                            rescore::show_pick(ui, ai);
                        }
                        ui.horizontal_wrapped(|ui| {
                            if ui.button(t!("소스에서 보기")).clicked() {
                                todo = Some(Todo::Show(c.start, c.end));
                            }
                            if ui.button(t!("세로 쇼츠 만들기")).clicked() {
                                todo = Some(Todo::Make(c.start, c.end));
                            }
                            // 모든 후보가 같은 설정을 쓴다. 대본이 없으면 끈 채로 보인다.
                            let mut on = captions && transcribed;
                            let toggle = ui
                                .add_enabled(transcribed, egui::Checkbox::new(&mut on, t!("자막 넣기")))
                                .on_disabled_hover_text(t!("자막을 넣으려면 먼저 AI ▸ 받아쓰기로 대본을 만드세요."));
                            if toggle.changed() {
                                captions = on;
                            }
                            if let Some(id) = made[i]
                                && ui
                                    .button(t!("유튜브에 올리기"))
                                    .on_hover_text(t!("만든 세로 쇼츠를 타임라인에 열고 유튜브에 올립니다."))
                                    .clicked()
                            {
                                todo = Some(Todo::Upload(id, row.ai.as_ref().map(|a| a.title.clone())));
                            }
                        });
                        ui.add_space(6.0);
                    }
                });
            });
        self.shorts.open = open;
        self.shorts.no_captions = !captions;
        if chosen != self.shorts.asset {
            self.shorts.asset = chosen;
            self.shorts.error = None;
        }
        if let Some(act) = ai_act {
            self.rescore_act(act);
        }
        self.rescore_confirm(ctx);
        let Some(asset) = self.shorts.asset else { return };
        match todo {
            None => {}
            Some(Todo::Find) => self.find_shorts(),
            Some(Todo::Cancel) => {
                if let Some(job) = self.shorts.job.take() {
                    job.cancel.store(true, Ordering::Relaxed);
                }
            }
            Some(Todo::Show(start, end)) => {
                let Some(rate) = self.project.asset(asset).map(|a| a.info.frame_rate) else {
                    return;
                };
                let (first, last) = (rate.tick_to_frame(tick(start)), rate.tick_to_frame(tick(end)));
                self.open_shorts_source(asset, first, last);
            }
            Some(Todo::Make(start, end)) => {
                let before = self.project.active_sequence();
                self.edit(EditCommand::ShortsDraft {
                    asset,
                    start: tick(start),
                    end: tick(end),
                    captions: captions && transcribed,
                });
                // 만들었으면 새 시퀀스가 열려 있다.
                let made = self.project.active_sequence().filter(|id| Some(*id) != before);
                if let (Some(id), Some(path)) = (made, current) {
                    self.shorts.made.insert((path, tick(start).0, tick(end).0), id);
                }
            }
            Some(Todo::Upload(id, title)) => self.upload_short(id, title),
        }
    }

    /// 만든 세로 쇼츠 `id`를 타임라인에 열고, 유튜브 올리기 창을 AI의 제목 제안(없으면 시퀀스 이름)과 `#Shorts`로
    /// 채워 연다. 시청자층과 공개 범위는 사용자가 창에서 고른다.
    fn upload_short(&mut self, id: AssetId, title: Option<String>) {
        self.pause();
        if !self.project.open_sequence(id) {
            return;
        }
        self.shown_sequence_changed();
        let title = title
            .filter(|t| !t.trim().is_empty())
            .or_else(|| self.project.sequence().map(|s| s.name.clone()))
            .unwrap_or_default();
        self.upload_sequence_to_youtube(Video {
            title: title.chars().take(TITLE_MAX).collect(),
            description: "#Shorts".into(),
            ..Video::default()
        });
    }

    /// 소스 모니터에 `asset`을 열어 `[first, last)`(원본 프레임)를 시작·끝 표시로 두고 시작에 선다.
    fn open_shorts_source(&mut self, asset: AssetId, first: i64, last: i64) {
        self.open_source(asset, first);
        if self.source.as_ref().is_some_and(|s| s.asset == asset) {
            self.set_source_marks(Marks {
                mark_in: Some(first),
                mark_out: Some((last - 1).max(first)),
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_read_as_minutes_and_seconds() {
        assert_eq!(clock(0.0), "0:00");
        assert_eq!(clock(72.4), "1:12");
        assert_eq!(clock(3723.0), "1:02:03");
        assert_eq!(tick(1.5), Tick(TICKS_PER_SECOND as i64 * 3 / 2));
    }
}
