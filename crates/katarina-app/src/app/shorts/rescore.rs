//! 쇼츠 후보 창 ▸ AI로 다시 고르기: 찾은 후보들을 채팅 AI(AI 설정의 "추임새 판단에 쓸 곳")에게 보여 다시 줄
//! 세우고, 후보마다 AI의 까닭과 제목 제안을 보인다([`crate::ai::shorts_score`]).
//!
//! - 요금이 드는 요청이라 보내기 전에 쓸 곳, 요청 수, 그림 수를 묻는다.
//! - 대본: 그 항목의 대본에서 후보 구간의 낱말만 보낸다. 대본이 없으면 창에서 알리고 AI 메뉴의 받아쓰기를 걸 수
//!   있다. 대본이 없어도 그림만 보고 고른다.
//! - 답은 (원본 파일, 후보 구간)마다 이 실행 동안 둔다. 이미 본 후보는 다시 묻지 않는다(그림만 보고 고른 뒤 대본이
//!   생기면 다시 묻는다). 제목 제안은 [`Rescore::pick`]으로 읽는다.
//!
//! ```text
//! │ [AI로 다시 고르기]  대본이 없어 그림만 보고 고릅니다. [받아쓰기] │
//! │ ██████░░░░ AI가 후보를 보는 중… 1/2                      [취소] │
//! │ 1   0:02 – 0:16 (14초)                              점수 82 │
//! │     장면 전환 4번                                              │
//! │     AI 평가: 고양이가 피아노를 쳐서 눈길을 끕니다.             │
//! │     제목 제안: 피아노 치는 고양이                              │
//! ```

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};

use eframe::egui::{self, RichText};
use katarina_core::MediaInfo;
use katarina_core::transcript::Transcript;
use katarina_i18n::{t, tf};
use katarina_media::shorts::Candidate;

use super::super::KatarinaApp;
use crate::ai::shorts_score::{self, Clip, FRAMES, Judged, Order, Ranked, Verdict};
use crate::ai::{AiError, Provider};
use crate::theme;

/// 후보를 가리키는 열쇠: 원본 파일과 구간(밀리초).
type Key = (PathBuf, i64, i64);

fn key(path: &Path, start: f64, end: f64) -> Key {
    let ms = |s: f64| (s * 1000.0).round() as i64;
    (path.to_path_buf(), ms(start), ms(end))
}

/// AI로 다시 고르기의 상태.
#[derive(Default)]
pub(super) struct Rescore {
    /// AI가 본 후보(이 실행 동안만).
    picks: HashMap<Key, Judged>,
    /// 보내기 전에 묻는 중인 일.
    asking: Option<Plan>,
    job: Option<Job>,
    /// 창에 보일 알림: 오류, 답을 쓰지 못한 후보.
    note: Option<String>,
}

impl Rescore {
    /// 원본 `path`의 후보 `c`를 AI가 본 것(까닭, 제목 제안).
    pub(super) fn pick(&self, path: &Path, c: &Candidate) -> Option<&Judged> {
        self.picks.get(&key(path, c.start, c.end))
    }

    /// 물어야 하는 후보인지: 본 적이 없거나, 그림만 보고 골랐는데 이제 대본이 있다.
    fn needs(&self, path: &Path, c: &Candidate, has_transcript: bool) -> bool {
        self.pick(path, c).is_none_or(|j| !j.heard && has_transcript)
    }
}

/// 보낼 일(확인을 받으면 보낸다).
struct Plan {
    path: PathBuf,
    info: MediaInfo,
    provider: Provider,
    model: String,
    dialogue_language: String,
    clips: Vec<Clip>,
}

/// 보내는 중인 일.
struct Job {
    path: PathBuf,
    clips: Vec<Clip>,
    cancel: Arc<AtomicBool>,
    /// 답을 받은 후보 수.
    done: usize,
    /// 답을 쓰지 못한 후보 수와 마지막 까닭.
    unusable: usize,
    why: Option<&'static str>,
    notes: mpsc::Receiver<Note>,
}

/// 작업 스레드가 보내는 것.
enum Note {
    Answer(usize, Verdict),
    Finished(Result<(), AiError>),
}

/// 창의 "AI로 다시 고르기" 줄에 보일 것.
pub(super) struct Bar {
    /// 누를 수 있으면 `Ok`, 아니면 그 까닭(도구 설명).
    ready: Result<(), &'static str>,
    /// 보내는 중: (답을 받은 후보 수, 모두).
    running: Option<(usize, usize)>,
    dialogue: Dialogue,
    note: Option<String>,
}

/// 고르는 항목의 대본.
enum Dialogue {
    Ready,
    /// 대본이 없다. 소리가 있으면 받아쓸 수 있다.
    Missing {
        can_transcribe: bool,
    },
    Transcribing,
}

/// 줄에서 누른 것.
pub(super) enum Act {
    Ask,
    Cancel,
    Transcribe,
}

/// 후보 구간의 대사.
fn excerpt(transcript: &Transcript, c: &Candidate) -> String {
    let words = &transcript.words[transcript.words_in(super::tick(c.start), super::tick(c.end))];
    words.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" ")
}

/// "AI로 다시 고르기" 줄. 누른 것을 `act`에 둔다.
pub(super) fn bar(ui: &mut egui::Ui, bar: &Bar, act: &mut Option<Act>) {
    if let Some((done, total)) = bar.running {
        ui.horizontal(|ui| {
            let p = done as f32 / total.max(1) as f32;
            ui.add(egui::ProgressBar::new(p).desired_width(300.0).text(tf!(
                "AI가 후보를 보는 중… {done}/{total}",
                done,
                total
            )));
            if ui.button(t!("취소")).clicked() {
                *act = Some(Act::Cancel);
            }
        });
    } else {
        ui.horizontal_wrapped(|ui| {
            let button = ui.add_enabled(bar.ready.is_ok(), egui::Button::new(t!("AI로 다시 고르기")));
            let button = match bar.ready {
                Ok(()) => button.on_hover_text(t!(
                    "후보마다 그림 몇 장과 그 구간의 대본을 AI에게 보여 쇼츠로 쓸 만한지 다시 매깁니다."
                )),
                Err(why) => button.on_disabled_hover_text(why),
            };
            if button.clicked() {
                *act = Some(Act::Ask);
            }
            let dim = |ui: &mut egui::Ui, text: &str| {
                ui.label(RichText::new(text).color(theme::text_dim()));
            };
            match bar.dialogue {
                Dialogue::Ready => {}
                Dialogue::Transcribing => dim(ui, t!("받아쓰는 중입니다. 끝나면 대본도 함께 보냅니다.")),
                Dialogue::Missing { can_transcribe: true } => {
                    dim(ui, t!("대본이 없어 그림만 보고 고릅니다."));
                    if ui.button(t!("받아쓰기")).clicked() {
                        *act = Some(Act::Transcribe);
                    }
                }
                Dialogue::Missing { can_transcribe: false } => dim(ui, t!("소리가 없어 그림만 보고 고릅니다.")),
            }
        });
    }
    if let Some(note) = &bar.note {
        ui.colored_label(ui.visuals().warn_fg_color, note);
    }
}

/// 후보 하나에 AI가 붙인 까닭과 제목 제안.
pub(super) fn show_pick(ui: &mut egui::Ui, judged: &Judged) {
    ui.label(RichText::new(tf!("AI 평가: {reason}", reason = judged.reason)).color(theme::text()));
    if !judged.title.is_empty() {
        ui.label(RichText::new(tf!("제목 제안: {title}", title = judged.title)).color(theme::accent()));
    }
}

impl KatarinaApp {
    /// 지금 보는 원본의 후보를 창에 보이는 차례로(AI가 본 후보는 섞은 점수로 선다, [`shorts_score::rank`]).
    /// 후보마다 AI의 까닭과 제목 제안이 붙는다.
    pub fn shorts_ranked(&self) -> Option<Vec<Ranked>> {
        let path = &self.project.asset(self.shorts.asset?)?.info.path;
        let found = self.shorts.found.get(path)?;
        Some(shorts_score::rank(found, |c| self.shorts.ai.pick(path, c)))
    }

    /// AI로 다시 고르는 중인지.
    pub fn shorts_rescoring(&self) -> bool {
        self.shorts.ai.job.is_some()
    }

    /// 창에 그릴 "AI로 다시 고르기" 줄. 후보가 없으면 `None`.
    pub(super) fn rescore_bar(&mut self) -> Option<Bar> {
        let asset = self.project.asset(self.shorts.asset?)?;
        let found = self.shorts.found.get(&asset.info.path).filter(|f| !f.is_empty())?;
        let has_transcript = self.project.transcript(asset.id).is_some();
        let fresh = found
            .iter()
            .any(|c| self.shorts.ai.needs(&asset.info.path, c, has_transcript));
        let has_audio = asset.info.audio.is_some();
        let keys = self.ai_keys();
        let ready = if self.shorts.job.is_some() {
            Err(t!("후보를 찾는 중입니다."))
        } else if self.prefs.ai.judge(&keys).is_none() {
            Err(t!(
                "AI ▸ AI 설정…에서 추임새 판단에 쓸 곳을 고르고 그곳의 키를 넣으면 그 AI로 다시 고릅니다."
            ))
        } else if !fresh {
            Err(t!("AI가 이 후보들을 모두 봤습니다."))
        } else {
            Ok(())
        };
        let dialogue = if has_transcript {
            Dialogue::Ready
        } else if self.is_transcribing() {
            Dialogue::Transcribing
        } else {
            Dialogue::Missing {
                can_transcribe: has_audio,
            }
        };
        let job = self.shorts.ai.job.as_ref();
        Some(Bar {
            ready,
            running: job.map(|j| (j.done, j.clips.len())),
            dialogue,
            note: self.shorts.ai.note.clone(),
        })
    }

    /// 줄에서 누른 것을 한다.
    pub(super) fn rescore_act(&mut self, act: Act) {
        match act {
            Act::Ask => self.ask_rescore(),
            Act::Cancel => {
                // 이미 받은 답(요금이 든 것)은 거둔 뒤 멈춘다.
                self.poll_rescore();
                if let Some(job) = self.shorts.ai.job.take() {
                    job.cancel.store(true, Ordering::Release);
                }
            }
            Act::Transcribe => {
                if let Some(asset) = self.shorts.asset {
                    self.transcribe_items(&[asset]);
                }
            }
        }
    }

    /// 물어야 하는 후보를 모아 보내기 전에 묻는다.
    fn ask_rescore(&mut self) {
        let Some(asset) = self.shorts.asset.and_then(|id| self.project.asset(id)).cloned() else {
            return;
        };
        let keys = self.ai_keys();
        let Some(provider) = self.prefs.ai.judge(&keys) else {
            return;
        };
        let transcript = self.project.transcript(asset.id);
        let path = asset.info.path.clone();
        let Some(found) = self.shorts.found.get(&path) else {
            return;
        };
        let clips: Vec<Clip> = found
            .iter()
            .filter(|c| self.shorts.ai.needs(&path, c, transcript.is_some()))
            .map(|c| Clip {
                start: c.start,
                end: c.end,
                dialogue: transcript.as_deref().map(|t| excerpt(t, c)),
            })
            .collect();
        if clips.is_empty() {
            return;
        }
        self.shorts.ai.note = None;
        self.shorts.ai.asking = Some(Plan {
            path,
            info: asset.info.clone(),
            provider,
            model: self.prefs.ai.chat_model(provider).to_string(),
            dialogue_language: transcript.map(|t| t.language.clone()).unwrap_or_default(),
            clips,
        });
    }

    /// 보내기 전에 쓸 곳과 요청 수, 그림 수를 보이고 묻는다.
    pub(super) fn rescore_confirm(&mut self, ctx: &egui::Context) {
        let Some(plan) = &self.shorts.ai.asking else { return };
        let (name, model) = (plan.provider.name(), plan.model.clone());
        let n = plan.clips.len();
        let images = n * FRAMES;
        let heard = plan.clips.iter().any(|c| c.dialogue.is_some());
        let (mut send, mut close) = (false, false);
        let frame = egui::Frame::popup(&ctx.global_style()).inner_margin(egui::Margin::same(18));
        let modal = egui::Modal::new(egui::Id::unique("shorts-ai-confirm"))
            .frame(frame)
            .show(ctx, |ui| {
                ui.set_width(420.0);
                ui.label(
                    RichText::new(t!("AI로 다시 고르기"))
                        .font(theme::semibold(14.0))
                        .color(theme::text()),
                );
                ui.add_space(8.0);
                ui.label(tf!(
                    "{name}({model})에 요청 {n}번, 그림 {images}장을 보냅니다. 요청마다 {name}이(가) 요금을 매깁니다.",
                    name,
                    model,
                    n,
                    images
                ));
                ui.add_space(4.0);
                let what = if heard {
                    tf!(
                        "후보마다 작은 그림 {frames}장과 그 구간의 대본만 보냅니다. 파일 이름과 경로는 보내지 않습니다.",
                        frames = FRAMES
                    )
                } else {
                    tf!(
                        "후보마다 작은 그림 {frames}장만 보냅니다(대본이 없습니다). 파일 이름과 경로는 보내지 않습니다.",
                        frames = FRAMES
                    )
                };
                ui.label(RichText::new(what).size(11.5).color(theme::text_dim()));
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    send = ui.button(t!("보내기")).clicked();
                    close = ui.button(t!("보내지 않기")).clicked();
                });
            });
        if send {
            if let Some(plan) = self.shorts.ai.asking.take() {
                self.start_rescore(plan);
            }
        } else if close || modal.should_close() {
            self.shorts.ai.asking = None;
        }
    }

    /// 작업 스레드에서 후보들을 묻기 시작한다.
    fn start_rescore(&mut self, plan: Plan) {
        let tools = match &self.tools {
            Ok(tools) => tools.clone(),
            Err(error) => {
                self.shorts.ai.note = Some(crate::text::tool_error(error));
                return;
            }
        };
        let Some(key) = self.ai_key(plan.provider) else {
            self.shorts.ai.note = Some(tf!(
                "키체인에서 {name} 키를 찾지 못했습니다. AI ▸ AI 설정…에서 키를 확인하세요.",
                name = plan.provider.name()
            ));
            return;
        };
        let order = Order {
            provider: plan.provider,
            key,
            model: plan.model,
            ui: katarina_i18n::current(),
            dialogue_language: plan.dialogue_language,
        };
        let http = self.services.http.clone();
        let (tx, notes) = mpsc::channel();
        let ctx = self.ctx.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = cancel.clone();
        let (info, clips) = (plan.info, plan.clips.clone());
        std::thread::spawn(move || {
            let result = shorts_score::judge_clips(&tools, &info, &*http, &order, &clips, &stop, &mut |i, verdict| {
                let _ = tx.send(Note::Answer(i, verdict));
                ctx.request_repaint();
            });
            let _ = tx.send(Note::Finished(result));
            ctx.request_repaint();
        });
        self.shorts.ai.job = Some(Job {
            path: plan.path,
            clips: plan.clips,
            cancel,
            done: 0,
            unusable: 0,
            why: None,
            notes,
        });
    }

    /// 받은 답을 거두고, 끝났으면 알림을 남긴다.
    pub(super) fn poll_rescore(&mut self) {
        let Rescore { picks, job, note, .. } = &mut self.shorts.ai;
        let Some(running) = job else { return };
        let mut finished = None;
        while let Ok(n) = running.notes.try_recv() {
            match n {
                Note::Answer(i, verdict) => {
                    running.done += 1;
                    let Some(clip) = running.clips.get(i) else { continue };
                    match verdict {
                        Verdict::Judged(judged) => {
                            picks.insert(key(&running.path, clip.start, clip.end), judged);
                        }
                        Verdict::Unusable(why) => {
                            running.unusable += 1;
                            running.why = Some(why);
                        }
                    }
                }
                Note::Finished(result) => finished = Some(result),
            }
        }
        let Some(result) = finished else { return };
        let (unusable, why) = (running.unusable, running.why.unwrap_or_default());
        *job = None;
        *note = match result {
            Err(AiError::Message(m)) => Some(m),
            Err(AiError::Cancelled) => None,
            Ok(()) if unusable > 0 => Some(tf!(
                "후보 {n}개는 AI의 답을 쓰지 못해 신호 점수로 두었습니다({why}).",
                n = unusable,
                why
            )),
            Ok(()) => None,
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use katarina_core::transcript::Word;

    #[test]
    fn the_excerpt_holds_only_the_words_of_the_candidate() {
        let s = super::super::tick;
        let transcript = Transcript {
            words: vec![
                Word::new("앞", s(1.0), s(1.5)),
                Word::new("고양이가", s(5.0), s(5.5)),
                Word::new("피아노를", s(6.0), s(6.5)),
                Word::new("뒤", s(20.0), s(20.5)),
            ],
            ..Transcript::default()
        };
        let c = Candidate {
            start: 2.0,
            end: 16.0,
            score: 50,
            reasons: Vec::new(),
        };
        assert_eq!(excerpt(&transcript, &c), "고양이가 피아노를");
        assert_eq!(
            key(Path::new("/a.mp4"), 2.0, 16.0004),
            (PathBuf::from("/a.mp4"), 2000, 16000)
        );
    }
}
