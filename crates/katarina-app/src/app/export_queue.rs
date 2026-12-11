//! 내보내기 대기열과 남은 시간(FilmCraft `crates/ui-egui/src/panels/export_mode/queue.rs`,
//! `crates/engine/src/export_tools.rs`, `crates/export/src/pace.rs`).
//!
//! - "대기열로 보내기"는 지금 입력으로 준비한 내보내기(범위로 자른 계획, 설정, 목적지, 자막)를 그대로 담는다.
//!   담은 뒤의 편집은 영향을 주지 않는다. 대기열은 프로젝트에 저장하지 않는다.
//! - "대기열 시작"은 준비된 항목을 위에서부터 하나씩 내보낸다. "중지"하면 지금 것만 마저 끝낸다.
//! - 항목마다 위로·아래로, 취소(준비됨은 바로 취소됨, 인코딩 중이면 작업 취소), 다시 시도(끝난 것을 준비됨으로
//!   돌리고 시작), 제거(인코딩 중이 아닐 때)가 있다. "완료 항목 지우기"는 끝난 것(완료·실패·취소됨)을 뺀다.
//! - 항목마다 시작할 때 목적지를 다시 확인한다(있는 파일은 덮어쓰지 않는다).
//! - 남은 시간은 최근 15초 동안의 속도로 어림하고, 1초 넘게 나아가기 전에는 보이지 않는다.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use eframe::egui::{self, Align2, Rect, RichText, Ui, pos2};
use katarina_export::{ExportJob, ExportStatus};
use katarina_i18n::{t, t_dyn, tf};

use super::export_page::Prepared;
use super::{KatarinaApp, MessageKind};
use crate::text;
use crate::theme;

/// 대기열 항목의 상태.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum QueueStatus {
    Ready,
    Encoding,
    Done,
    Failed(String),
    Cancelled,
}

impl QueueStatus {
    fn finished(&self) -> bool {
        matches!(
            self,
            QueueStatus::Done | QueueStatus::Failed(_) | QueueStatus::Cancelled
        )
    }
}

pub(super) struct QueueItem {
    id: u64,
    job: Prepared,
    status: QueueStatus,
}

/// 대기열.
#[derive(Default)]
pub(super) struct ExportQueue {
    items: Vec<QueueItem>,
    /// 대기열을 시작했다. 중지하면 꺼지고 지금 인코딩 중인 것만 마저 끝난다.
    running: bool,
    /// 인코딩 중인 항목과 그 작업.
    current: Option<(u64, ExportJob)>,
    /// 이번에 시작한 뒤 실패한 수.
    failed: usize,
    next_id: u64,
}

impl ExportQueue {
    /// 대기열이 일하는 중이다(시작했거나 인코딩 중).
    pub(super) fn busy(&self) -> bool {
        self.running || self.current.is_some()
    }

    /// 인코딩 중인 항목의 진행률.
    pub(super) fn progress(&self) -> Option<f32> {
        match self.current.as_ref()?.1.status() {
            ExportStatus::Running { progress } => Some(progress),
            _ => None,
        }
    }

    /// 인코딩 중인 작업을 취소한다.
    pub(super) fn cancel_current(&self) {
        if let Some((_, job)) = &self.current {
            job.cancel();
        }
    }
}

/// 대기열에서 누른 것.
enum QueueAction {
    Start,
    Stop,
    ClearFinished,
    Move(u64, isize),
    Cancel(u64),
    Retry(u64),
    Remove(u64),
}

/// 작업이 나아간 정도(0~1)의 기록. 최근 15초 동안의 속도로 남은 시간을 어림한다.
#[derive(Debug, Default)]
pub(super) struct Pace {
    readings: VecDeque<(Instant, f32)>,
}

/// 속도를 재는 구간.
const WINDOW: Duration = Duration::from_secs(15);
/// 어림하려면 이만큼 넘게 지켜봐야 한다.
const MIN_SPAN: Duration = Duration::from_secs(1);

impl Pace {
    /// `now`에 `done`(0~1)만큼 나아갔다. 줄었으면(새 작업) 처음부터 다시 잰다.
    pub(super) fn observe(&mut self, now: Instant, done: f32) {
        if self.readings.back().is_some_and(|(_, d)| done < *d) {
            self.readings.clear();
        }
        self.readings.push_back((now, done));
        // 구간보다 오래된 것은 하나만 남긴다(구간 처음의 기준).
        while self.readings.len() > 2
            && self
                .readings
                .get(1)
                .is_some_and(|(t, _)| now.saturating_duration_since(*t) >= WINDOW)
        {
            self.readings.pop_front();
        }
    }

    /// 남은 시간. 1초 넘게 지켜보며 나아간 것이 보여야 어림한다.
    pub(super) fn eta(&self) -> Option<Duration> {
        let (t0, d0) = *self.readings.front()?;
        let (t1, d1) = *self.readings.back()?;
        let span = t1.saturating_duration_since(t0);
        if span < MIN_SPAN || d1 <= d0 || d1 >= 1.0 {
            return None;
        }
        let per_second = f64::from(d1 - d0) / span.as_secs_f64();
        Duration::try_from_secs_f64(f64::from(1.0 - d1) / per_second).ok()
    }
}

/// 남은 시간을 초 단위로 올려 쓴다: `45초`, `2:05`, `1:02:05`.
pub(super) fn format_eta(left: Duration) -> String {
    let s = left.as_secs() + u64::from(left.subsec_nanos() > 0);
    match s {
        0..=59 => tf!("{s}초", s),
        60..=3599 => format!("{}:{:02}", s / 60, s % 60),
        _ => format!("{}:{:02}:{:02}", s / 3600, s % 3600 / 60, s % 60),
    }
}

/// 진행률과 남은 시간: "NN%" 뒤에 " · 2:05 남음".
pub(super) fn progress_text(progress: f32, eta: Option<Duration>) -> String {
    let mut text = format!("{:.0}%", progress * 100.0);
    if let Some(left) = eta {
        text.push_str(&tf!(" · {eta} 남음", eta = format_eta(left)));
    }
    text
}

impl KatarinaApp {
    /// 대기열로 보내기: 지금 입력으로 준비한 내보내기를 대기열 끝에 더한다.
    pub(super) fn send_to_queue(&mut self) {
        if !self.can_queue() {
            return;
        }
        match self.prepare_export() {
            Ok(job) => {
                self.queue.next_id += 1;
                let id = self.queue.next_id;
                self.queue.items.push(QueueItem {
                    id,
                    job,
                    status: QueueStatus::Ready,
                });
                self.say(MessageKind::Info, t!("내보내기 대기열에 추가됨"));
            }
            Err(error) => self.say(MessageKind::Error, error),
        }
    }

    /// 대기열로 보낼 수 있다: 시퀀스가 있고 내보낼 도구가 있다(내보내는 중이어도 된다).
    pub(super) fn can_queue(&self) -> bool {
        self.project.can_export() && self.tools.is_ok() && matches!(self.encoders, Some(Ok(_)))
    }

    /// 대기열의 항목들(위에서부터): "파일 이름: 상태". 테스트가 읽는다.
    pub fn export_queue(&self) -> Vec<String> {
        self.queue
            .items
            .iter()
            .map(|item| {
                let file = item.job.destination.file_name().unwrap_or_default().to_string_lossy();
                format!("{file}: {}", status_text(&item.status, None))
            })
            .collect()
    }

    /// 대기열이 일하는 중인지(시작했거나 인코딩 중).
    pub fn is_queue_running(&self) -> bool {
        self.queue.busy()
    }

    /// 끝난 작업을 거두고, 대기열이 돌고 있으면 다음 준비된 항목을 시작한다. 다 끝나면 알린다.
    pub(super) fn pump_queue(&mut self) {
        if let Some(status) = self
            .queue
            .current
            .as_ref()
            .map(|(_, job)| job.status())
            .filter(|s| !matches!(s, ExportStatus::Running { .. }))
        {
            let (id, _) = self.queue.current.take().expect("checked above");
            if let Some(item) = self.queue.items.iter_mut().find(|i| i.id == id) {
                item.status = match status {
                    ExportStatus::Succeeded(_) => match item.job.captions.write_sidecars() {
                        Ok(_) => QueueStatus::Done,
                        Err(problem) => QueueStatus::Failed(problem),
                    },
                    ExportStatus::Failed(error) => QueueStatus::Failed(text::export_error(&error)),
                    _ => QueueStatus::Cancelled,
                };
                if matches!(item.status, QueueStatus::Failed(_)) {
                    self.queue.failed += 1;
                }
            }
            if !self.queue.running {
                self.queue_finished();
            }
        }
        // 한 번에 하나씩, 바로 내보내는 작업이 없을 때만.
        while self.queue.running && self.queue.current.is_none() && self.export.is_none() {
            let Some(item) = self.queue.items.iter_mut().find(|i| i.status == QueueStatus::Ready) else {
                self.queue.running = false;
                self.queue_finished();
                break;
            };
            let Ok(tools) = self.tools.clone() else {
                item.status = QueueStatus::Failed(t!("FFmpeg를 찾지 못했습니다.").into());
                self.queue.failed += 1;
                continue;
            };
            let ctx = self.ctx.clone();
            let job = &item.job;
            // 목적지는 시작할 때 다시 확인한다(있으면 덮어쓰지 않고 실패한다).
            match ExportJob::start(&tools, job.plan.clone(), &job.destination, &job.settings, move || {
                ctx.request_repaint()
            }) {
                Ok(started) => {
                    item.status = QueueStatus::Encoding;
                    self.queue.current = Some((item.id, started));
                }
                Err(error) => {
                    item.status = QueueStatus::Failed(text::export_error(&error));
                    self.queue.failed += 1;
                }
            }
        }
    }

    /// 대기열이 멈췄다: 결과를 알린다.
    fn queue_finished(&mut self) {
        let failed = std::mem::take(&mut self.queue.failed);
        if failed == 0 {
            self.say(MessageKind::Success, t!("내보내기 대기열 완료"));
        } else {
            self.say(
                MessageKind::Error,
                tf!("내보내기 대기열 완료 ({failed}개 실패)", failed),
            );
        }
    }

    fn queue_action(&mut self, action: QueueAction) {
        let q = &mut self.queue;
        let index = |q: &ExportQueue, id: u64| q.items.iter().position(|i| i.id == id);
        match action {
            QueueAction::Start => {
                self.pause();
                self.queue.running = true;
            }
            QueueAction::Stop => q.running = false,
            QueueAction::ClearFinished => q.items.retain(|i| !i.status.finished()),
            QueueAction::Move(id, by) => {
                if let Some(i) = index(q, id) {
                    let to = i.saturating_add_signed(by).min(q.items.len() - 1);
                    q.items.swap(i, to);
                }
            }
            QueueAction::Cancel(id) => match index(q, id).map(|i| &mut q.items[i]) {
                Some(item) if item.status == QueueStatus::Ready => item.status = QueueStatus::Cancelled,
                Some(_) if q.current.as_ref().is_some_and(|(c, _)| *c == id) => q.cancel_current(),
                _ => {}
            },
            QueueAction::Retry(id) => {
                if let Some(i) = index(q, id) {
                    q.items[i].status = QueueStatus::Ready;
                    self.pause();
                    self.queue.running = true;
                }
            }
            QueueAction::Remove(id) => {
                if let Some(i) = index(q, id).filter(|i| q.items[*i].status != QueueStatus::Encoding) {
                    q.items.remove(i);
                }
            }
        }
        self.pump_queue();
    }

    /// 왼쪽 아래: "대기열(n)", 항목 목록, 대기열 시작·중지·완료 항목 지우기.
    pub(super) fn queue_column(&mut self, ui: &mut Ui, rect: Rect) {
        let painter = ui.painter().clone();
        let n = self.queue.items.len();
        painter.text(
            pos2(rect.left() + 16.0, rect.top() + 18.0),
            Align2::LEFT_CENTER,
            tf!("대기열({n})", n),
            theme::semibold(13.0),
            theme::text(),
        );
        let body = Rect::from_min_max(
            pos2(rect.left() + 8.0, rect.top() + 32.0),
            pos2(rect.right() - 8.0, rect.bottom() - 40.0),
        );
        let eta = self.export_pace.eta();
        let mut action = None;
        let mut list = ui.new_child(egui::UiBuilder::new().max_rect(body).id_salt("export-queue"));
        egui::ScrollArea::vertical()
            .id_salt("export-queue-scroll")
            .auto_shrink([false, false])
            .show(&mut list, |ui| {
                if n == 0 {
                    ui.add(
                        egui::Label::new(
                            RichText::new(t!("대기열로 보내기로 내보내기를 추가한 뒤 대기열을 시작하세요."))
                                .size(11.5)
                                .color(theme::text_dim()),
                        )
                        .wrap(),
                    );
                }
                for (i, item) in self.queue.items.iter().enumerate() {
                    let encoding = item.status == QueueStatus::Encoding;
                    let progress = if encoding { self.queue.progress() } else { None };
                    egui::Frame::new()
                        .fill(if i % 2 == 0 {
                            theme::field_bg()
                        } else {
                            egui::Color32::TRANSPARENT
                        })
                        .inner_margin(egui::Margin::same(6))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            let file = item
                                .job
                                .destination
                                .file_name()
                                .map(|f| f.to_string_lossy().into_owned())
                                .unwrap_or_default();
                            ui.add(
                                egui::Label::new(
                                    RichText::new(format!("{} → {file}", item.job.sequence))
                                        .size(12.0)
                                        .color(theme::text()),
                                )
                                .truncate(),
                            );
                            let preset = item.job.preset.as_deref().map_or(t!("사용자 정의"), t_dyn);
                            let status = status_text(&item.status, progress.map(|p| (p, eta)));
                            let color = match item.status {
                                QueueStatus::Ready => theme::text_dim(),
                                QueueStatus::Encoding => theme::accent(),
                                QueueStatus::Done => theme::SUCCESS,
                                QueueStatus::Failed(_) => theme::DANGER,
                                QueueStatus::Cancelled => theme::text_faint(),
                            };
                            if encoding {
                                // 진행률과 남은 시간은 따로 한 줄(좁은 칸에서 줄이 꺾이지 않게).
                                ui.label(RichText::new(preset).size(11.0).color(theme::text_dim()));
                                ui.label(RichText::new(status).size(11.0).color(color));
                                ui.add(egui::ProgressBar::new(progress.unwrap_or(0.0)).desired_height(6.0));
                            } else {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(format!("{preset} · {status}")).size(11.0).color(color),
                                    )
                                    .wrap(),
                                );
                            }
                            ui.horizontal(|ui| {
                                let mut button = |ui: &mut Ui, label: &str, enabled: bool, then: QueueAction| {
                                    let small = egui::Button::new(RichText::new(label).size(11.0)).small();
                                    if ui.add_enabled(enabled, small).clicked() {
                                        action = Some(then);
                                    }
                                };
                                button(ui, t!("위로"), i > 0 && !encoding, QueueAction::Move(item.id, -1));
                                button(ui, t!("아래로"), i + 1 < n, QueueAction::Move(item.id, 1));
                                if matches!(item.status, QueueStatus::Ready | QueueStatus::Encoding) {
                                    button(ui, t!("취소"), true, QueueAction::Cancel(item.id));
                                } else {
                                    button(ui, t!("다시 시도"), true, QueueAction::Retry(item.id));
                                }
                                button(ui, t!("제거"), !encoding, QueueAction::Remove(item.id));
                            });
                        });
                }
            });
        let foot = Rect::from_min_max(
            pos2(rect.left() + 8.0, rect.bottom() - 34.0),
            pos2(rect.right() - 8.0, rect.bottom() - 6.0),
        );
        let mut row = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(foot)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        let ready = self.queue.items.iter().any(|i| i.status == QueueStatus::Ready);
        let finished = self.queue.items.iter().any(|i| i.status.finished());
        let idle = !self.queue.running && self.export.is_none();
        if row
            .add_enabled(idle && ready, egui::Button::new(t!("대기열 시작")))
            .clicked()
        {
            action = Some(QueueAction::Start);
        }
        if row
            .add_enabled(self.queue.running, egui::Button::new(t!("중지")))
            .clicked()
        {
            action = Some(QueueAction::Stop);
        }
        if row
            .add_enabled(finished, egui::Button::new(t!("완료 항목 지우기")))
            .clicked()
        {
            action = Some(QueueAction::ClearFinished);
        }
        if let Some(action) = action {
            self.queue_action(action);
        }
    }
}

/// 항목 상태의 말. 인코딩 중이면 진행률과 남은 시간.
fn status_text(status: &QueueStatus, progress: Option<(f32, Option<Duration>)>) -> String {
    match status {
        QueueStatus::Ready => t!("준비됨").into(),
        QueueStatus::Encoding => {
            let (p, eta) = progress.unwrap_or((0.0, None));
            tf!("인코딩 {progress}", progress = progress_text(p, eta))
        }
        QueueStatus::Done => t!("완료").into(),
        QueueStatus::Failed(error) => tf!("실패: {error}", error),
        QueueStatus::Cancelled => t!("취소됨").into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn time_left_is_rounded_up_like_filmcraft() {
        let s = Duration::from_secs;
        assert_eq!(format_eta(s(45)), "45초");
        assert_eq!(format_eta(Duration::from_millis(44_100)), "45초");
        assert_eq!(format_eta(s(125)), "2:05");
        assert_eq!(format_eta(s(3725)), "1:02:05");
        assert_eq!(progress_text(0.5, Some(s(30))), "50% · 30초 남음");
        assert_eq!(progress_text(0.5, None), "50%");
    }

    #[test]
    fn pace_needs_a_second_and_uses_the_last_fifteen() {
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        let mut pace = Pace::default();
        pace.observe(at(0), 0.0);
        pace.observe(at(500), 0.05);
        assert_eq!(pace.eta(), None, "less than a second");
        pace.observe(at(1000), 0.1);
        // 1초에 10%: 90% 남았으니 9초.
        let eta = pace.eta().unwrap().as_secs_f64();
        assert!((eta - 9.0).abs() < 0.01, "{eta}");
        // 느려지면 최근 15초의 속도로 어림한다.
        let mut pace = Pace::default();
        for k in 0..=10 {
            pace.observe(at(k * 1000), k as f32 * 0.05);
        }
        for k in 11..=40 {
            pace.observe(at(k * 1000), 0.5 + (k - 10) as f32 * 0.01);
        }
        // 마지막 15초 동안 1초에 1%: 20% 남았으니 20초.
        let eta = pace.eta().unwrap().as_secs_f64();
        assert!((eta - 20.0).abs() < 0.5, "{eta}");
        // 새 작업(줄어든 진행률)은 처음부터.
        pace.observe(at(41_000), 0.0);
        assert_eq!(pace.eta(), None);
    }
}
