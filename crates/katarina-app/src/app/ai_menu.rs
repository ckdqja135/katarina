//! AI 메뉴: 받아쓰기, 대본으로 자막 만들기, 추임새 제거, 일시 정지 구간 제거, AI 설정…(FilmCraft
//! `crates/engine/src/transcript.rs`의 받아쓰기·자막 만들기·추임새·일시 정지 구간 제거를 따르되, 받아쓰기는 이
//! 컴퓨터의 모델 대신 OpenAI·OpenRouter에 맡긴다).
//!
//! - 받아쓰기: 프로젝트 패널에서 고른 항목, 없으면 보는 시퀀스의 쓰는 오디오 클립의 원본(하위 클립은 그 원본,
//!   같은 파일은 한 번). 작업 스레드에서 소리를 조각내 보내고, 끝나면 대본들을 한 번의 편집으로 넣는다. 그동안
//!   상태 표시줄에 진행과 취소 단추가 보인다. AI 설정에서 화자 구분을 켜면 낱말마다 화자가 붙는다.
//! - 가져올 때 자동 받아쓰기(AI 설정, 처음은 꺼져 있다. FilmCraft의 "가져온 모든 클립 자동 전사"): 가져온 항목
//!   가운데 소리가 있고 대본이 없는 것을 차례에 넣고 하나씩 받아쓴다(항목마다 한 번의 편집). 받아쓰기 키가 없으면
//!   아무것도 하지 않는다. 한 항목이 실패하면 알리고 다음 항목으로 간다. 취소하면 남은 차례도 버린다.
//! - 추임새 제거: 정해진 목록의 추임새를 지운다. AI 설정에서 추임새 판단에 쓸 곳을 고르면 뜻이 있는 말로도 쓰이는
//!   낱말(그, 저, 이제…)도 AI가 추임새라고 판단한 것만 함께 지운다.
//! - 대본으로 자막 만들기·일시 정지 구간 제거는 FilmCraft의 기본값으로 바로 한다(창이 없다).

use std::collections::{BTreeMap, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};

use eframe::egui::{self, RichText};
use katarina_core::transcript::{
    CaptionRules, FILLERS, MAYBE_FILLERS, SeqWord, Transcript, caption_blocks, filler_ranges, find_fillers, find_pauses,
};
use katarina_core::{AssetId, Cue, EditCommand, MediaKind, TICKS_PER_SECOND, Tick};
use katarina_i18n::{t, tc, tf};
use katarina_media::FfmpegTools;

use super::{KatarinaApp, MessageKind};
use crate::ai::judge::{self, Verdict};
use crate::ai::{self, AiError, Http, KeyTails, LANGUAGES, Provider};
use crate::menu::Command;
use crate::theme;

/// 일시 정지 구간 제거(FilmCraft 기본값): 1초 이상 쉬는 곳을, 양쪽에 0.15초를 남기고 지운다.
const PAUSE_SECONDS: (i64, i64) = (100, 15);

/// AI 메뉴의 상태.
/// 받아쓴 대본(미디어 항목마다).
type Heard = Vec<(AssetId, Arc<Transcript>)>;

/// 보는 시퀀스의 대본과, 그것을 만든 문서 상태 번호와 시퀀스.
type WordCache = Option<(u64, Option<AssetId>, Arc<Vec<SeqWord>>)>;

#[derive(Default)]
pub(super) struct AiState {
    /// 키체인에 키가 있는 곳과 끝 네 글자. 처음 필요할 때 한 번 읽는다(매 프레임 키체인을 읽지 않는다).
    keys: Option<KeyTails>,
    /// 열린 AI 설정 창.
    settings: Option<SettingsDraft>,
    /// 키가 없어 할 수 없을 때 띄운 안내.
    no_key: Option<String>,
    transcribing: Option<Job<Heard>>,
    /// 가져올 때 자동 받아쓰기를 기다리는 항목(가져온 차례).
    auto_queue: VecDeque<AssetId>,
    /// 지금 받아쓰는 것이 자동 받아쓰기면 그 항목의 이름.
    auto_running: Option<String>,
    judging: Option<JudgeJob>,
    /// 보는 시퀀스의 대본(문서 상태 번호, 시퀀스)마다 한 번 만든다.
    words: std::cell::RefCell<WordCache>,
    /// 텍스트 패널의 대본 탭.
    pub(super) tab: super::transcript_tab::TranscriptTab,
}

/// AI 설정 창의 입력.
#[derive(Default)]
struct SettingsDraft {
    /// 키 입력란(저장하면 비운다).
    entries: BTreeMap<Provider, String>,
    /// 키체인을 쓰다 난 오류.
    error: Option<String>,
}

/// 작업 스레드가 보내는 것.
enum Note<T> {
    Progress(String),
    Done(Result<T, AiError>, bool),
}

/// 작업 스레드에서 하는 AI 작업.
struct Job<T> {
    notes: Receiver<Note<T>>,
    cancel: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    status: String,
}

impl<T> Job<T> {
    fn stop(mut self) {
        self.cancel.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// 추임새 판단 작업: 시작할 때의 시퀀스 대본과 정해진 목록의 추임새.
struct JudgeJob {
    job: Job<(Vec<usize>, Option<&'static str>)>,
    revision: u64,
    sequence: Option<AssetId>,
    words: Arc<Vec<SeqWord>>,
    fixed: Vec<std::ops::Range<usize>>,
}

/// 받아쓸 원본.
#[derive(Clone, Debug)]
struct Target {
    asset: AssetId,
    path: PathBuf,
    stream: u32,
    name: String,
}

/// 받아쓰기 조각을 둘 임시 폴더. 지울 때 안의 파일까지 지운다.
struct SpeechDir(PathBuf);

impl SpeechDir {
    /// 이 사용자만 읽을 수 있는 새 폴더(있던 폴더는 쓰지 않는다).
    fn new() -> std::io::Result<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("katarina-speech-{}-{n}", std::process::id()));
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(std::fs::DirBuilder::new().recursive(false), 0o700).create(&dir)?;
        #[cfg(not(unix))]
        std::fs::DirBuilder::new().create(&dir)?;
        Ok(Self(dir))
    }
}

impl Drop for SpeechDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl KatarinaApp {
    /// AI 메뉴 명령을 지금 쓸 수 있는지. 다른 명령이면 `None`.
    pub(super) fn ai_enabled(&self, command: Command) -> Option<bool> {
        let words = || !self.transcript_words().is_empty();
        Some(match command {
            Command::Transcribe => self.ai.transcribing.is_none() && !self.transcribe_targets().is_empty(),
            Command::CaptionsFromTranscript | Command::RemovePauses => words(),
            Command::RemoveFillers => self.ai.judging.is_none() && words(),
            Command::AiSettings => true,
            _ => return None,
        })
    }

    /// AI 메뉴 명령을 실행한다. 다른 명령이면 거짓.
    pub(super) fn run_ai(&mut self, command: Command) -> bool {
        match command {
            Command::Transcribe => self.start_transcription(),
            Command::CaptionsFromTranscript => self.captions_from_transcript(),
            Command::RemoveFillers => self.remove_fillers(),
            Command::RemovePauses => self.remove_pauses(),
            Command::AiSettings => self.open_ai_settings(),
            _ => return false,
        }
        true
    }

    /// 보는 시퀀스의 대본(편집하거나 다른 시퀀스를 볼 때만 다시 만든다).
    pub(super) fn transcript_words(&self) -> Arc<Vec<SeqWord>> {
        let key = (self.project.revision(), self.project.sequence().map(|s| s.id()));
        let mut cache = self.ai.words.borrow_mut();
        if let Some((revision, sequence, words)) = cache.as_ref()
            && (*revision, *sequence) == key
        {
            return words.clone();
        }
        let words = Arc::new(self.project.sequence_words());
        *cache = Some((key.0, key.1, words.clone()));
        words
    }

    /// 키체인에 있는 키들의 끝 네 글자(처음 부를 때 키체인을 읽는다).
    pub(super) fn ai_keys(&mut self) -> KeyTails {
        if let Some(keys) = &self.ai.keys {
            return keys.clone();
        }
        let mut keys = KeyTails::new();
        for p in Provider::ALL {
            match self.services.keys.get(p) {
                Ok(Some(key)) => {
                    keys.insert(p, ai::tail(&key));
                }
                Ok(None) => {}
                Err(error) => log::warn!("could not read the {} key: {error}", p.name()),
            }
        }
        self.ai.keys = Some(keys.clone());
        keys
    }

    /// `provider`의 키(쓸 때만 키체인에서 읽는다).
    pub(super) fn ai_key(&mut self, provider: Provider) -> Option<String> {
        match self.services.keys.get(provider) {
            Ok(key) => key,
            Err(error) => {
                self.say(MessageKind::Error, error);
                None
            }
        }
    }

    /// 항목들 가운데 받아쓸 원본: 하위 클립은 같은 파일의 원본 항목으로, 같은 파일은 한 번만, 소리가 없는 항목은
    /// 뺀다.
    fn targets_of(&self, raw: &[AssetId]) -> Vec<Target> {
        let mut out: Vec<Target> = Vec::new();
        for id in raw {
            let Some(asset) = self.project.asset(*id) else { continue };
            let Some(audio) = &asset.info.audio else { continue };
            if !asset.has_file() || matches!(asset.info.kind, MediaKind::Still) {
                continue;
            }
            let media = self
                .project
                .assets()
                .iter()
                .find(|m| m.info.path == asset.info.path && m.subclip.is_none())
                .unwrap_or(asset);
            if out.iter().any(|t| t.path == media.info.path) {
                continue;
            }
            out.push(Target {
                asset: media.id,
                path: media.info.path.clone(),
                stream: audio.index,
                name: media.name(),
            });
        }
        out
    }

    /// 받아쓸 원본: 프로젝트 패널에서 고른 항목, 그 가운데 받아쓸 것이 없으면 보는 시퀀스의 쓰는 오디오 클립의
    /// 원본([`Self::targets_of`]).
    fn transcribe_targets(&self) -> Vec<Target> {
        let chosen = self.targets_of(&self.chosen_assets);
        if !chosen.is_empty() {
            return chosen;
        }
        let Some(seq) = self.project.sequence() else {
            return Vec::new();
        };
        let clips: Vec<AssetId> = seq
            .audio_tracks()
            .iter()
            .flat_map(|t| t.clips())
            .filter(|c| !c.disabled)
            .map(|c| c.asset)
            .collect();
        self.targets_of(&clips)
    }

    fn open_ai_settings(&mut self) {
        self.ai_keys();
        self.ai.settings = Some(SettingsDraft::default());
    }

    /// 키가 없어 할 수 없을 때: AI 설정을 열 수 있는 안내를 띄운다.
    fn need_key(&mut self, text: &str) {
        self.ai.no_key = Some(text.to_string());
    }

    fn start_transcription(&mut self) {
        let targets = self.transcribe_targets();
        self.transcribe(targets);
    }

    /// 항목 `items`를 받아쓰기 시작한다(AI ▸ 받아쓰기와 같은 작업).
    pub(super) fn transcribe_items(&mut self, items: &[AssetId]) {
        let targets = self.targets_of(items);
        self.transcribe(targets);
    }

    fn transcribe(&mut self, targets: Vec<Target>) {
        if self.ai.transcribing.is_some() {
            self.say(MessageKind::Info, t!("받아쓰기가 이미 진행 중입니다."));
            return;
        }
        let Ok(tools) = self.tools.clone() else {
            self.say(MessageKind::Error, t!("FFmpeg를 찾지 못해 받아쓰기를 할 수 없습니다."));
            return;
        };
        if targets.is_empty() {
            self.say(MessageKind::Info, t!("받아쓸 소리가 있는 항목이 없습니다."));
            return;
        }
        let Some(order) = self.transcription_order(tc!("job", "받아쓰기")) else {
            self.need_key(t!(
                "받아쓰기를 하려면 AI 설정에서 OpenAI나 OpenRouter의 API 키를 넣으세요."
            ));
            return;
        };
        self.spawn_transcription(tools, order, targets);
    }

    /// 받아쓰기에 쓸 곳과 그 키, 모델, 언어, 화자 구분. 받아쓰기 키가 없으면 `None`.
    fn transcription_order(&mut self, title: &'static str) -> Option<Order> {
        let keys = self.ai_keys();
        let provider = self.prefs.ai.transcriber(&keys)?;
        let Some(key) = self.ai_key(provider) else {
            // 키체인에서 지워졌다.
            self.ai.keys = None;
            return None;
        };
        Some(Order {
            provider,
            key,
            model: self.prefs.ai.transcribe_model(provider).unwrap_or_default().to_string(),
            language: self.prefs.ai.language.clone(),
            diarize: self.prefs.ai.diarize,
            title,
        })
    }

    /// 작업 스레드에서 `targets`를 받아쓰기 시작한다.
    fn spawn_transcription(&mut self, tools: FfmpegTools, order: Order, targets: Vec<Target>) {
        let http = self.services.http.clone();
        let (tx, rx) = mpsc::channel();
        let ctx = self.ctx.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = cancel.clone();
        let status = tf!("{title} 준비 중…", title = order.title);
        let thread = thread::spawn(move || {
            let mut spread = false;
            let result = transcribe_all(&tools, &*http, &order, &targets, &stop, &tx, &ctx, &mut spread);
            let _ = tx.send(Note::Done(result, spread));
            ctx.request_repaint();
        });
        self.ai.transcribing = Some(Job {
            notes: rx,
            cancel,
            thread: Some(thread),
            status,
        });
    }

    /// 가져온 항목들 가운데 소리가 있고 대본이 없는 것을 자동 받아쓰기 차례에 넣는다(AI 설정 ▸ 가져올 때 자동
    /// 받아쓰기). 받아쓰기 키가 없으면 아무것도 하지 않는다(가져올 때마다 묻지 않는다).
    pub(super) fn queue_auto_transcription(&mut self, items: &[AssetId]) {
        if !self.prefs.ai.auto_transcribe || items.is_empty() {
            return;
        }
        let keys = self.ai_keys();
        if self.prefs.ai.transcriber(&keys).is_none() {
            return;
        }
        for target in self.targets_of(items) {
            if self.project.transcript(target.asset).is_none() && !self.ai.auto_queue.contains(&target.asset) {
                self.ai.auto_queue.push_back(target.asset);
            }
        }
    }

    /// 받아쓰는 것이 없으면 자동 받아쓰기 차례의 다음 항목을 받아쓰기 시작한다. 그사이 지웠거나 받아쓴 항목은
    /// 건너뛰고, 키가 없어졌으면 남은 차례를 버린다.
    fn next_auto_transcription(&mut self) {
        if self.ai.transcribing.is_some() {
            return;
        }
        while let Some(id) = self.ai.auto_queue.pop_front() {
            let Some(target) = self.targets_of(&[id]).pop() else {
                continue;
            };
            if self.project.transcript(target.asset).is_some() {
                continue;
            }
            let (Ok(tools), Some(order)) = (self.tools.clone(), self.transcription_order(t!("자동 받아쓰기")))
            else {
                self.ai.auto_queue.clear();
                return;
            };
            self.ai.auto_running = Some(target.name.clone());
            self.spawn_transcription(tools, order, vec![target]);
            return;
        }
    }

    fn captions_from_transcript(&mut self) {
        let words = self.transcript_words();
        let Some(rate) = self.project.sequence().map(|s| s.frame_rate()) else {
            return;
        };
        let cues: Vec<Cue> = caption_blocks(&words, &CaptionRules::default(), rate)
            .into_iter()
            .map(|b| Cue {
                start: b.start.0,
                end: b.end.0,
                text: b.text,
            })
            .collect();
        let n = cues.len();
        let before = self.project.revision();
        self.edit(EditCommand::CaptionsFromTranscript { cues });
        if self.project.revision() != before {
            self.say(MessageKind::Success, tf!("대본으로 자막 {n}개를 만들었습니다.", n));
        }
    }

    fn remove_pauses(&mut self) {
        let words = self.transcript_words();
        let Some(rate) = self.project.sequence().map(|s| s.frame_rate()) else {
            return;
        };
        let hundredth = TICKS_PER_SECOND as i64 / 100;
        let (min, keep) = (Tick(PAUSE_SECONDS.0 * hundredth), Tick(PAUSE_SECONDS.1 * hundredth));
        let ranges = find_pauses(&words, min, keep, rate);
        if ranges.is_empty() {
            self.say(
                MessageKind::Info,
                t!("지울 일시 정지 구간이 없습니다(1초 이상 쉬는 곳이 없습니다)."),
            );
            return;
        }
        let frames: i64 = ranges.iter().map(|(a, b)| b.0 - a.0).sum();
        let n = ranges.len();
        let before = self.project.revision();
        self.edit(EditCommand::RemovePauses { ranges });
        if self.project.revision() != before {
            let seconds = frames as f64 / rate.as_f64();
            self.say(
                MessageKind::Success,
                tf!(
                    "일시 정지 구간 {n}개({seconds}초)를 지웠습니다.",
                    n,
                    seconds = format!("{seconds:.1}")
                ),
            );
        }
    }

    fn remove_fillers(&mut self) {
        let words = self.transcript_words();
        if words.is_empty() || self.ai.judging.is_some() {
            return;
        }
        let fixed = find_fillers(&words, FILLERS);
        let keys = self.ai_keys();
        let judge = self.prefs.ai.judge(&keys);
        let candidates: Vec<usize> = find_fillers(&words, MAYBE_FILLERS)
            .into_iter()
            .map(|r| r.start)
            .filter(|i| !fixed.iter().any(|f| f.contains(i)))
            .collect();
        let (Some(provider), false) = (judge, candidates.is_empty()) else {
            self.apply_fillers(&words, fixed, None);
            return;
        };
        let Some(key) = self.ai_key(provider) else {
            self.ai.keys = None;
            self.need_key(t!(
                "추임새 판단에 쓸 곳의 키가 없습니다. AI 설정에서 키를 넣거나 추임새 판단을 끄세요."
            ));
            return;
        };
        let model = self.prefs.ai.chat_model(provider).to_string();
        let texts: Vec<String> = words.iter().map(|w| w.text.clone()).collect();
        let http = self.services.http.clone();
        let (tx, rx) = mpsc::channel();
        let ctx = self.ctx.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = cancel.clone();
        let thread = thread::spawn(move || {
            let result = judge_all(&*http, provider, &key, &model, &texts, &candidates, &stop, &tx);
            let _ = tx.send(Note::Done(result, false));
            ctx.request_repaint();
        });
        self.ai.judging = Some(JudgeJob {
            job: Job {
                notes: rx,
                cancel,
                thread: Some(thread),
                status: t!("추임새 판단 중…").into(),
            },
            revision: self.project.revision(),
            sequence: self.project.sequence().map(|s| s.id()),
            words,
            fixed,
        });
    }

    /// 추임새 `hits`(낱말 번호 구간)를 한 번의 편집으로 지운다. `fallback`은 AI 판단을 쓰지 못한 까닭.
    fn apply_fillers(&mut self, words: &[SeqWord], mut hits: Vec<std::ops::Range<usize>>, fallback: Option<&str>) {
        let Some(rate) = self.project.sequence().map(|s| s.frame_rate()) else {
            return;
        };
        hits.sort_by_key(|r| r.start);
        let ranges = filler_ranges(words, &hits, rate);
        let note = fallback
            .map(|why| {
                tf!(
                    " {why}: 뜻이 갈리는 낱말은 남기고 정해진 목록의 추임새만 지웠습니다.",
                    why
                )
            })
            .unwrap_or_default();
        if ranges.is_empty() {
            self.say(MessageKind::Info, tf!("지울 추임새를 찾지 못했습니다.{note}", note));
            return;
        }
        let n = ranges.len();
        let before = self.project.revision();
        self.edit(EditCommand::RemoveFillers { ranges });
        if self.project.revision() != before {
            let kind = if fallback.is_some() {
                MessageKind::Info
            } else {
                MessageKind::Success
            };
            self.say(kind, tf!("추임새 {n}개를 지웠습니다.{note}", n, note));
        }
    }

    /// 받아쓰기·추임새 판단의 진행과 결과를 받는다.
    pub(super) fn pump_ai(&mut self) {
        if let Some(job) = &mut self.ai.transcribing {
            let mut done = None;
            while let Ok(note) = job.notes.try_recv() {
                match note {
                    Note::Progress(status) => job.status = status,
                    Note::Done(result, spread) => done = Some((result, spread)),
                }
            }
            if let Some((result, spread)) = done {
                if let Some(job) = self.ai.transcribing.take() {
                    job.stop();
                }
                self.finish_transcription(result, spread);
            }
        }
        self.next_auto_transcription();
        if let Some(judging) = &mut self.ai.judging {
            let mut done = None;
            while let Ok(note) = judging.job.notes.try_recv() {
                match note {
                    Note::Progress(status) => judging.job.status = status,
                    Note::Done(result, _) => done = Some(result),
                }
            }
            if let Some(result) = done
                && let Some(judging) = self.ai.judging.take()
            {
                let JudgeJob {
                    job,
                    revision,
                    sequence,
                    words,
                    mut fixed,
                } = judging;
                job.stop();
                match result {
                    Err(AiError::Cancelled) => self.say(
                        MessageKind::Info,
                        t!("추임새 제거를 취소했습니다. 아무것도 바뀌지 않았습니다."),
                    ),
                    Err(AiError::Message(m)) => self.say(MessageKind::Error, tf!("{m} 추임새를 지우지 않았습니다.", m)),
                    Ok(_)
                        if (self.project.revision(), self.project.sequence().map(|s| s.id()))
                            != (revision, sequence) =>
                    {
                        self.say(
                            MessageKind::Error,
                            t!("판단하는 동안 시퀀스가 바뀌어 추임새를 지우지 않았습니다. 다시 하세요."),
                        );
                    }
                    Ok((approved, fallback)) => {
                        fixed.extend(approved.into_iter().map(|i| i..i + 1));
                        self.apply_fillers(&words, fixed, fallback);
                    }
                }
            }
        }
    }

    fn finish_transcription(&mut self, result: Result<Heard, AiError>, spread: bool) {
        let auto = self.ai.auto_running.take();
        match result {
            Err(AiError::Cancelled) => {
                // 취소하면 자동 받아쓰기의 남은 차례도 버린다.
                let left = !std::mem::take(&mut self.ai.auto_queue).is_empty();
                let text = if auto.is_some() || left {
                    t!("받아쓰기를 취소했습니다. 남은 자동 받아쓰기도 하지 않습니다.")
                } else {
                    t!("받아쓰기를 취소했습니다. 아무것도 바뀌지 않았습니다.")
                };
                self.say(MessageKind::Info, text);
            }
            Err(AiError::Message(m)) => match auto {
                Some(name) => self.say(
                    MessageKind::Error,
                    tf!("‘{name}’을(를) 자동으로 받아쓰지 못했습니다. {m}", name, m),
                ),
                None => self.say(MessageKind::Error, m),
            },
            Ok(made) => {
                // 받아쓰는 동안 지운 항목은 뺀다.
                let made: Vec<_> = made
                    .into_iter()
                    .filter(|(id, _)| self.project.assets().iter().any(|a| a.id == *id))
                    .collect();
                if made.is_empty() {
                    return;
                }
                let n: usize = made.iter().map(|(_, t)| t.words.len()).sum();
                let before = self.project.revision();
                self.edit(EditCommand::SetTranscripts { transcripts: made });
                if self.project.revision() == before {
                    return;
                }
                let note = if spread {
                    t!(" 서비스가 낱말마다의 시각을 주지 않아 문장 시각을 낱말에 나눠 맞췄습니다.")
                } else {
                    ""
                };
                let kind = if n == 0 {
                    MessageKind::Info
                } else {
                    MessageKind::Success
                };
                let text = match (&auto, n) {
                    (None, 0) => t!("받아쓰기를 마쳤지만 알아들은 말이 없습니다.").to_string(),
                    (None, _) => tf!("받아쓰기를 마쳤습니다: 낱말 {n}개.{note}", n, note),
                    (Some(name), 0) => tf!("‘{name}’을(를) 자동으로 받아썼지만 알아들은 말이 없습니다.", name),
                    (Some(name), _) => tf!("‘{name}’을(를) 자동으로 받아썼습니다: 낱말 {n}개.{note}", name, n, note),
                };
                self.say(kind, text);
                // 직접 받아쓰면 텍스트 패널의 대본 탭에서 본다(자동 받아쓰기는 하던 일을 가리지 않는다).
                if auto.is_none() {
                    self.ai.tab.show_transcript();
                    self.run(Command::ShowPanel(crate::dock::Panel::Text));
                }
            }
        }
    }

    /// 상태 표시줄의 취소 단추.
    pub(super) fn cancel_ai(&mut self) {
        if let Some(job) = &self.ai.transcribing {
            job.cancel.store(true, Ordering::Release);
        }
        if let Some(judging) = &self.ai.judging {
            judging.job.cancel.store(true, Ordering::Release);
        }
    }

    /// 창을 닫거나 프로젝트를 바꿔 넣을 때: 작업을 멈추고 끝날 때까지 기다린다. 자동 받아쓰기 차례도 버린다.
    pub(super) fn stop_ai(&mut self) {
        self.ai.auto_queue.clear();
        self.ai.auto_running = None;
        if let Some(job) = self.ai.transcribing.take() {
            job.stop();
        }
        if let Some(judging) = self.ai.judging.take() {
            judging.job.stop();
        }
    }

    /// 상태 표시줄에 보일 AI 작업: (취소 단추 이름, 진행).
    pub(super) fn ai_status(&self) -> Option<(&'static str, &str)> {
        if let Some(job) = &self.ai.transcribing {
            return Some((t!("받아쓰기 취소"), &job.status));
        }
        self.ai
            .judging
            .as_ref()
            .map(|j| (t!("추임새 제거 취소"), j.job.status.as_str()))
    }

    /// 받아쓰기가 진행 중이거나 자동 받아쓰기 차례가 남았는지.
    pub fn is_transcribing(&self) -> bool {
        self.ai.transcribing.is_some() || !self.ai.auto_queue.is_empty()
    }

    /// 추임새 판단이 진행 중인지.
    pub fn is_judging_fillers(&self) -> bool {
        self.ai.judging.is_some()
    }

    /// AI 설정 창, 키 안내 창, 대본 탭의 화자 이름 바꾸기 창.
    pub(super) fn ai_dialogs(&mut self, ctx: &egui::Context) {
        self.ai_settings_dialog(ctx);
        self.no_key_dialog(ctx);
        super::transcript_tab::rename_dialog(self, ctx);
    }

    fn no_key_dialog(&mut self, ctx: &egui::Context) {
        let Some(text) = self.ai.no_key.clone() else { return };
        let mut open_settings = false;
        let mut close = false;
        let frame = egui::Frame::popup(&ctx.global_style()).inner_margin(egui::Margin::same(18));
        let modal = egui::Modal::new(egui::Id::unique("ai-no-key"))
            .frame(frame)
            .show(ctx, |ui| {
                ui.set_width(380.0);
                ui.label(
                    RichText::new(t!("API 키가 필요합니다"))
                        .font(theme::semibold(14.0))
                        .color(theme::text()),
                );
                ui.add_space(8.0);
                ui.label(&text);
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    open_settings = ui.button(t!("AI 설정 열기")).clicked();
                    close = ui.button(t!("닫기")).clicked();
                });
            });
        if open_settings {
            self.ai.no_key = None;
            self.open_ai_settings();
        } else if close || modal.should_close() {
            self.ai.no_key = None;
        }
    }

    fn ai_settings_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.ai.settings.take() else {
            return;
        };
        let keys = self.ai.keys.clone().unwrap_or_default();
        let before = self.prefs.ai.clone();
        let mut prefs = before.clone();
        let (mut save, mut clear, mut close) = (None, None, false);
        let frame = egui::Frame::popup(&ctx.global_style()).inner_margin(egui::Margin::same(18));
        let modal = egui::Modal::new(egui::Id::unique("ai-settings"))
            .frame(frame)
            .show(ctx, |ui| {
                ui.set_width(480.0);
                ui.label(
                    RichText::new(t!("AI 설정"))
                        .font(theme::semibold(14.0))
                        .color(theme::text()),
                );
                ui.add_space(8.0);
                egui::Grid::new("ai-keys")
                    .num_columns(3)
                    .spacing([8.0, 6.0])
                    .show(ui, |ui| {
                        for p in Provider::ALL {
                            ui.label(p.name());
                            match keys.get(&p) {
                                Some(tail) => {
                                    let shown = ui.label(format!("••••{tail}"));
                                    shown.widget_info(|| {
                                        egui::WidgetInfo::labeled(
                                            egui::Role::Label,
                                            true,
                                            tf!("{name} 키 ••••{tail}", name = p.name(), tail),
                                        )
                                    });
                                    let r = ui.button(t!("지우기"));
                                    r.widget_info(|| {
                                        egui::WidgetInfo::labeled(
                                            egui::Role::Button,
                                            true,
                                            tf!("{name} 키 지우기", name = p.name()),
                                        )
                                    });
                                    if r.clicked() {
                                        clear = Some(p);
                                    }
                                }
                                None => {
                                    let entry = draft.entries.entry(p).or_default();
                                    let field = ui.add(
                                        egui::TextEdit::singleline(entry)
                                            .password(true)
                                            .hint_text(t!("API 키"))
                                            .desired_width(240.0),
                                    );
                                    field.widget_info(|| {
                                        egui::WidgetInfo::labeled(
                                            egui::Role::PasswordInput,
                                            true,
                                            tf!("{name} 키", name = p.name()),
                                        )
                                    });
                                    let ready = !entry.trim().is_empty();
                                    let r = ui.add_enabled(ready, egui::Button::new(t!("저장")));
                                    r.widget_info(|| {
                                        egui::WidgetInfo::labeled(
                                            egui::Role::Button,
                                            ready,
                                            tf!("{name} 키 저장", name = p.name()),
                                        )
                                    });
                                    if r.clicked()
                                        || (ready
                                            && field.lost_focus()
                                            && ui.input(|i| i.key_pressed(egui::Key::Enter)))
                                    {
                                        save = Some(p);
                                    }
                                }
                            }
                            ui.end_row();
                        }
                    });
                if let Some(error) = &draft.error {
                    ui.label(RichText::new(error).color(theme::RENDER_RED));
                }
                ui.add_space(8.0);
                egui::Grid::new("ai-uses")
                    .num_columns(2)
                    .spacing([8.0, 6.0])
                    .show(ui, |ui| {
                        ui.label(t!("받아쓰기에 쓸 곳"));
                        let current = prefs.transcriber(&keys);
                        let shown = current.map_or(t!("키를 먼저 넣으세요"), Provider::name);
                        let combo = egui::ComboBox::from_id_salt("ai-transcriber")
                            .selected_text(shown)
                            .width(200.0)
                            .show_ui(ui, |ui| {
                                theme::menu_style(ui.style_mut());
                                for p in Provider::ALL
                                    .into_iter()
                                    .filter(|p| p.can_transcribe() && keys.contains_key(p))
                                {
                                    if ui.selectable_label(current == Some(p), p.name()).clicked() {
                                        prefs.transcribe = Some(p);
                                    }
                                }
                            });
                        combo
                            .response
                            .widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, t!("받아쓰기에 쓸 곳")));
                        ui.end_row();
                        ui.label(t!("추임새 판단에 쓸 곳"));
                        let current = prefs.judge(&keys);
                        let combo = egui::ComboBox::from_id_salt("ai-judge")
                            .selected_text(current.map_or(t!("없음"), Provider::name))
                            .width(200.0)
                            .show_ui(ui, |ui| {
                                theme::menu_style(ui.style_mut());
                                if ui.selectable_label(current.is_none(), t!("없음")).clicked() {
                                    prefs.judge = None;
                                }
                                for p in Provider::ALL.into_iter().filter(|p| keys.contains_key(p)) {
                                    if ui.selectable_label(current == Some(p), p.name()).clicked() {
                                        prefs.judge = Some(p);
                                    }
                                }
                            });
                        combo.response.widget_info(|| {
                            egui::WidgetInfo::labeled(egui::Role::ComboBox, true, t!("추임새 판단에 쓸 곳"))
                        });
                        ui.end_row();
                        ui.label(t!("받아쓰기 언어"));
                        let shown = ai::language_name(&prefs.language).unwrap_or(prefs.language.as_str());
                        let combo = egui::ComboBox::from_id_salt("ai-language")
                            .selected_text(shown)
                            .width(200.0)
                            .show_ui(ui, |ui| {
                                theme::menu_style(ui.style_mut());
                                for code in LANGUAGES {
                                    let name = ai::language_name(code).unwrap_or(code);
                                    if ui.selectable_label(prefs.language == *code, name).clicked() {
                                        prefs.language = code.to_string();
                                    }
                                }
                            });
                        combo
                            .response
                            .widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, t!("받아쓰기 언어")));
                        ui.end_row();
                    });
                let note = |ui: &mut egui::Ui, text: &str| {
                    ui.label(RichText::new(text).size(11.0).color(theme::text_dim()));
                };
                ui.add_space(8.0);
                ui.checkbox(&mut prefs.diarize, t!("화자 구분"));
                note(
                    ui,
                    t!(
                        "OpenAI는 화자 구분 모델로 받아써 낱말 시각을 문장에서 나눠 맞춥니다. OpenRouter는 화자 구분을 지원하는 받아쓰기 모델이어야 합니다. 요금이 더 들 수 있습니다."
                    ),
                );
                ui.add_space(4.0);
                ui.checkbox(&mut prefs.auto_transcribe, t!("가져올 때 자동 받아쓰기"));
                note(
                    ui,
                    t!(
                        "켜면 소리가 있는 항목을 가져올 때마다 그 소리를 받아쓰기에 쓸 곳으로 보내며, 그 요금은 그 서비스가 매깁니다."
                    ),
                );
                ui.add_space(8.0);
                ui.label(RichText::new(t!("모델")).font(theme::semibold(12.0)));
                egui::Grid::new("ai-models")
                    .num_columns(2)
                    .spacing([8.0, 4.0])
                    .show(ui, |ui| {
                        for (name, model) in [
                            (t!("OpenAI 받아쓰기 모델"), &mut prefs.openai_transcribe_model),
                            (t!("OpenAI 화자 구분 모델"), &mut prefs.openai_diarize_model),
                            (t!("OpenAI 추임새 판단 모델"), &mut prefs.openai_chat_model),
                            (t!("OpenRouter 받아쓰기 모델"), &mut prefs.openrouter_transcribe_model),
                            (t!("OpenRouter 추임새 판단 모델"), &mut prefs.openrouter_chat_model),
                            (t!("Claude 추임새 판단 모델"), &mut prefs.claude_model),
                        ] {
                            ui.label(RichText::new(name).color(theme::text_dim()));
                            let field = ui.add(egui::TextEdit::singleline(model).desired_width(240.0));
                            field.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, name));
                            ui.end_row();
                        }
                    });
                ui.add_space(8.0);
                note(
                    ui,
                    t!("받아쓰기는 클립의 소리를 고른 서비스로 보내며, 그 요금은 그 서비스가 매깁니다."),
                );
                note(ui, t!("추임새 판단은 대본의 낱말만 고른 서비스로 보냅니다."));
                note(ui, t!("키는 이 컴퓨터의 키체인에만 저장됩니다."));
                ui.add_space(10.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                    close = ui.button(t!("닫기")).clicked();
                });
            });
        // 모델 이름은 앞뒤 공백 없이, 비면 기본값.
        let defaults = ai::AiPrefs::default();
        for (model, default) in [
            (&mut prefs.openai_transcribe_model, defaults.openai_transcribe_model),
            (&mut prefs.openai_diarize_model, defaults.openai_diarize_model),
            (&mut prefs.openai_chat_model, defaults.openai_chat_model),
            (
                &mut prefs.openrouter_transcribe_model,
                defaults.openrouter_transcribe_model,
            ),
            (&mut prefs.openrouter_chat_model, defaults.openrouter_chat_model),
            (&mut prefs.claude_model, defaults.claude_model),
        ] {
            if model.trim().is_empty() && close {
                *model = default;
            }
        }
        if let Some(p) = save {
            let key = draft.entries.remove(&p).unwrap_or_default();
            let key = key.trim();
            match ai::check_key(key).and_then(|()| self.services.keys.set(p, key)) {
                Ok(()) => {
                    draft.error = None;
                    self.ai.keys.get_or_insert_default().insert(p, ai::tail(key));
                    if prefs.transcribe.is_none() && p.can_transcribe() {
                        prefs.transcribe = Some(p);
                    }
                }
                Err(error) => draft.error = Some(error),
            }
        }
        if let Some(p) = clear {
            match self.services.keys.delete(p) {
                Ok(()) => {
                    draft.error = None;
                    if let Some(keys) = &mut self.ai.keys {
                        keys.remove(&p);
                    }
                }
                Err(error) => draft.error = Some(error),
            }
        }
        if prefs != before {
            self.prefs.ai = prefs;
            self.save_prefs();
        }
        if !(close || modal.should_close()) {
            self.ai.settings = Some(draft);
        }
    }
}

/// 받아쓰기 요청에 쓰는 것(작업 스레드로 넘긴다).
struct Order {
    provider: Provider,
    key: String,
    model: String,
    language: String,
    /// 화자 구분: 조각을 겹쳐 보내고 화자를 읽는다.
    diarize: bool,
    /// 상태 표시줄에 보일 작업 이름("받아쓰기", "자동 받아쓰기").
    title: &'static str,
}

/// 원본들을 차례로 받아쓴다(작업 스레드).
#[allow(clippy::too_many_arguments)]
fn transcribe_all(
    tools: &FfmpegTools,
    http: &dyn Http,
    order: &Order,
    targets: &[Target],
    cancel: &AtomicBool,
    progress: &Sender<Note<Heard>>,
    ctx: &egui::Context,
    spread: &mut bool,
) -> Result<Heard, AiError> {
    let Order {
        provider,
        ref key,
        ref model,
        ref language,
        diarize,
        title,
    } = *order;
    let say = |text: String| {
        let _ = progress.send(Note::Progress(text));
        ctx.request_repaint();
    };
    let overlap = if diarize {
        katarina_media::speech::OVERLAP_SECONDS
    } else {
        0
    };
    let mut made = Vec::new();
    for (n, target) in targets.iter().enumerate() {
        let of = if targets.len() > 1 {
            format!(" ({}/{})", n + 1, targets.len())
        } else {
            String::new()
        };
        say(tf!("{title}: 소리를 읽는 중…{of}", title, of));
        let dir = SpeechDir::new().map_err(|e| {
            log::warn!("could not make a folder for speech: {e}");
            AiError::Message(t!("받아쓸 소리를 둘 임시 폴더를 만들지 못했습니다.").into())
        })?;
        let chunks = tools
            .speech_chunks(
                &target.path,
                target.stream,
                &dir.0,
                katarina_media::speech::CHUNK_SECONDS,
                overlap,
                cancel,
            )
            .map_err(|e| {
                if e == "cancelled" {
                    AiError::Cancelled
                } else {
                    log::warn!("could not read the sound of {}: {e}", target.path.display());
                    AiError::Message(tf!(
                        "‘{name}’의 소리를 읽지 못해 받아쓰지 못했습니다.",
                        name = target.name
                    ))
                }
            })?;
        let mut words = ai::transcribe::Joined::default();
        let mut heard_language = None;
        for (k, chunk) in chunks.iter().enumerate() {
            say(tf!(
                "{title} 중… {done}/{total}{of}",
                title,
                done = k + 1,
                total = chunks.len(),
                of
            ));
            let request = ai::transcribe::request(provider, key, model, language, &chunk.path, diarize);
            let body = ai::send(http, provider, &request, cancel)?;
            let heard = ai::transcribe::parse(&body, chunk.offset, diarize).map_err(|e| {
                log::warn!("{} sent an unreadable transcription: {e}", provider.name());
                AiError::Message(tf!("{name}의 받아쓰기 응답을 읽지 못했습니다.", name = provider.name()))
            })?;
            *spread |= heard.spread;
            heard_language = heard_language.or(heard.language);
            // 겹친 구간은 앞 조각이 끝난 곳에서 나눈다.
            let (from, cut) = (chunk.offset, chunk.offset + chunk.overlap);
            words.add(heard.words, ai::transcribe::ticks(from), ai::transcribe::ticks(cut));
        }
        let mut transcript = Transcript {
            language: if language.is_empty() {
                heard_language.unwrap_or_default()
            } else {
                language.to_string()
            },
            source: format!("{}:{model}", provider.name()),
            speakers: Vec::new(),
            words: words.words,
        };
        transcript.normalize();
        made.push((target.asset, Arc::new(transcript)));
    }
    Ok(made)
}

/// 뜻이 갈리는 낱말을 AI에게 묻는다(작업 스레드). 답을 쓸 수 없는 묶음은 건너뛰고 그 까닭을 돌려준다.
#[allow(clippy::too_many_arguments)]
fn judge_all(
    http: &dyn Http,
    provider: Provider,
    key: &str,
    model: &str,
    words: &[String],
    candidates: &[usize],
    cancel: &AtomicBool,
    progress: &Sender<Note<(Vec<usize>, Option<&'static str>)>>,
) -> Result<(Vec<usize>, Option<&'static str>), AiError> {
    let batches = judge::batches(words, candidates);
    let mut approved = Vec::new();
    let mut fallback = None;
    for (k, batch) in batches.iter().enumerate() {
        if batches.len() > 1 {
            let _ = progress.send(Note::Progress(tf!(
                "추임새 판단 중… {done}/{total}",
                done = k + 1,
                total = batches.len()
            )));
        }
        let request = judge::request(provider, key, model, batch);
        let body = ai::send(http, provider, &request, cancel)?;
        match judge::parse(provider, &body, batch) {
            Verdict::Fillers(found) => approved.extend(found),
            Verdict::Unusable(why) => {
                log::warn!("{} gave no usable filler verdict: {why}", provider.name());
                fallback = Some(why);
            }
        }
    }
    Ok((approved, fallback))
}
