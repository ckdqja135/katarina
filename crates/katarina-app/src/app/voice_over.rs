//! 보이스오버 녹음(FilmCraft `crates/engine/src/voiceover.rs`·`crates/ui-egui/src/panels/voiceover.rs`,
//! MIT/Apache-2.0): 오디오 트랙 헤더의 마이크(또는 오디오 트랙 믹서의 녹음 단추)로 마이크 소리를 그 트랙에 녹음한다.
//!
//! 프리미어처럼 녹음 시작점 R은 재생 헤드다. 시작 표시(In)와 끝 표시(Out)가 둘 다 있으면 In에서 녹음해(펀치 인)
//! Out에서 끝낸다(펀치 아웃). 재생은 프리롤만큼 앞인 C = max(0, R − 프리롤)부터 하고, 입력은 재생 시계가 실제로
//! 돌기 시작한 자리부터 센다. 멈추면(마이크를 다시 누르거나 재생을 멈추거나, 펀치 아웃 뒤 포스트롤이 지나면) R부터의
//! 소리를 "<이름> <n>.wav"(모노 32비트 실수, 입력의 샘플 레이트)로 쓰고 가져와 그 트랙의 R에 덮어쓴다(작업 내역
//! 한 단계, 보이스오버 녹음). 프리롤 동안 받은 소리는 버린다.
//!
//! ```text
//!   C          R                          Out         Out + 포스트롤
//!   ├─ 프리롤 ─┼──── 파일에 남는 소리 ────┤
//!   │  3 2 1   │ ● 녹음 중                │ 포스트롤   │
//!   ▶ 재생 ────────────────────────────────────────────▶ 멈춤
//! ```
//!
//! - 화면 위 가운데에 카운트다운(R까지 남은 초), "● 녹음 중", "포스트롤"을 띄운다.
//! - 재생할 수 없는 자리(시퀀스 끝, 빈 시퀀스)에서는 재생하지 않고 녹음한다. 녹음 중에 재생이 시퀀스 끝에 닿아도
//!   멈추지 않고 이어 녹음한다(FilmCraft는 시퀀스 끝 뒤로도 재생한다). 이때 시각은 벽시계로 센다.
//! - 녹음 트랙: 누른 트랙. 믹서의 녹음 단추와 명령은 녹음 활성(R) 트랙, 없으면 첫 대상 오디오 트랙, 그것도 없으면
//!   첫 오디오 트랙(FilmCraft와 같다).
//! - 파일은 프로젝트 파일 옆에, 저장하지 않은 프로젝트면 앱 데이터 폴더(없으면 임시 폴더)의
//!   `Voice-over Recordings`에 쓴다. n은 프로젝트 항목 이름에도 디스크에도 없는 첫 번호다. 쓰기와 검사(ffprobe)는
//!   작업 스레드에서 한다.
//! - 녹음 설정(소스 장치, 입력 채널, 이름, 프리롤, 포스트롤)은 설정 파일에 남는다. 녹음 중에 설정 창을 열면 테이크를
//!   버릴 수 있다. 입력 장치에 오류가 나면 녹음을 버리고 알린다(무음 파일을 남기지 않는다).
//! - FilmCraft의 카운트다운 소리 신호와 믹서의 입력 미터는 아직 없다.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::Instant;

use eframe::egui::{self, Align2, Color32, DragValue, Key, RichText, Stroke, StrokeKind, pos2, vec2};
use katarina_core::{AssetId, EditCommand, FrameRate, MediaInfo, SeqFrame, Sequence, TrackId};
use katarina_i18n::{t, t_dyn, tf, tn};
use katarina_media::InputFormat;

use super::{KatarinaApp, MessageKind};
use crate::prefs::{AudioHardwarePrefs, VoiceOverPrefs};
use crate::theme;

/// 저장하지 않은 프로젝트의 녹음 파일을 두는 폴더(FilmCraft와 같다).
const FALLBACK_FOLDER: &str = "Voice-over Recordings";
/// 한 테이크의 샘플 수 상한(48kHz로 약 93분). 넘으면 거기서 테이크를 끝낸다.
const MAX_SAMPLES: usize = 1 << 28;
const NOTHING_RECORDED: &str = tn!("보이스오버 녹음 중지됨(녹음 내용 없음)");

/// 보이스오버 녹음의 상태: 설정 창, 녹음 중인 테이크, 저장 중인 테이크.
#[derive(Default)]
pub(super) struct VoiceOver {
    dialog: Option<Draft>,
    take: Option<Take>,
    saving: Option<Saving>,
}

/// 보이스오버 녹음 설정 창의 입력.
struct Draft {
    prefs: VoiceOverPrefs,
    /// 프리롤·포스트롤(초).
    preroll: f64,
    postroll: f64,
    /// 고를 수 있는 입력 장치와 지금 소스의 채널 수.
    devices: Vec<String>,
    channels: u16,
}

/// 녹음 중인 테이크.
struct Take {
    sequence: AssetId,
    track: TrackId,
    rate: FrameRate,
    /// 녹음 시작점 R(클립이 놓이는 자리).
    record_start: SeqFrame,
    /// 첫 샘플을 받은 자리 C(재생 시계가 돌기 시작한 자리, R보다 늦지 않다).
    capture_start: SeqFrame,
    /// 펀치 아웃(끝 표시 다음 프레임): 녹음은 여기서 끝난다.
    punch_out: Option<SeqFrame>,
    postroll_ms: u32,
    format: InputFormat,
    /// 녹음할 입력 채널.
    channel: usize,
    /// 재생하면서 녹음한다(재생이 시퀀스 끝에 닿으면 꺼진다).
    playback: bool,
    /// 입력을 세기 시작한 때. 재생하면서 녹음하면 재생 시계가 돌 때까지 비어 있다.
    synced: Option<Instant>,
    /// 받은 샘플(고른 채널, 첫 샘플이 C).
    captured: Vec<f32>,
}

impl Take {
    fn seconds(&self, at: SeqFrame) -> f64 {
        at.0 as f64 / self.rate.as_f64()
    }

    /// 지금 녹음하는 시각(초): C에서 입력을 센 시간만큼 지난 자리.
    fn now(&self) -> f64 {
        self.seconds(self.capture_start) + self.synced.map_or(0.0, |t| t.elapsed().as_secs_f64())
    }

    /// C부터 `at`까지의 샘플 수.
    fn samples_to(&self, at: SeqFrame) -> usize {
        let frames = (at.0 - self.capture_start.0).max(0);
        self.rate.sample_at_frame(frames, self.format.sample_rate) as usize
    }
}

/// 파일을 쓰고 검사하는 중인 테이크.
struct Saving {
    result: Receiver<Result<MediaInfo, String>>,
    sequence: AssetId,
    track: TrackId,
    at: SeqFrame,
    path: PathBuf,
}

/// 녹음 트랙: `track`, 없으면 녹음 활성 오디오 트랙, 첫 대상 오디오 트랙, 첫 오디오 트랙(FilmCraft `record_track`).
fn record_track(seq: &Sequence, track: Option<TrackId>) -> Option<TrackId> {
    let audio = seq.audio_tracks();
    match track {
        Some(id) => audio.iter().find(|t| t.id == id),
        None => audio
            .iter()
            .find(|t| t.record_arm)
            .or_else(|| audio.iter().find(|t| t.targeted))
            .or(audio.first()),
    }
    .map(|t| t.id)
}

/// `dir`에서 "<name> <n>.wav"로 쓸 수 있는 첫 경로: 그 이름의 프로젝트 항목도 파일도 없는 것.
fn free_path(dir: &Path, name: &str, taken: &[String]) -> PathBuf {
    (1..)
        .map(|n| format!("{name} {n}.wav"))
        .find(|file| !taken.contains(file) && !dir.join(file).exists())
        .map(|file| dir.join(file))
        .expect("some name is free")
}

/// 모노 32비트 실수 WAV(FilmCraft `write_wav_f32`).
fn wav_f32(samples: &[f32], sample_rate: u32) -> Vec<u8> {
    let data = (samples.len() * 4) as u32;
    let mut v = Vec::with_capacity(44 + samples.len() * 4);
    v.extend_from_slice(b"RIFF");
    v.extend_from_slice(&(36 + data).to_le_bytes());
    v.extend_from_slice(b"WAVEfmt ");
    v.extend_from_slice(&16u32.to_le_bytes());
    // 3: IEEE 실수.
    v.extend_from_slice(&3u16.to_le_bytes());
    v.extend_from_slice(&1u16.to_le_bytes());
    v.extend_from_slice(&sample_rate.to_le_bytes());
    v.extend_from_slice(&(sample_rate * 4).to_le_bytes());
    v.extend_from_slice(&4u16.to_le_bytes());
    v.extend_from_slice(&32u16.to_le_bytes());
    v.extend_from_slice(b"data");
    v.extend_from_slice(&data.to_le_bytes());
    for s in samples {
        v.extend_from_slice(&s.to_le_bytes());
    }
    v
}

/// 입력 장치가 녹음 중에 멈췄을 때 알릴 말.
fn input_failed(error: &str) -> String {
    tf!(
        "오디오 입력이 멈춰 보이스오버 녹음을 버렸습니다({error}). 보이스오버 녹음 설정에서 소스를 확인한 뒤 다시 녹음하세요.",
        error
    )
}

impl KatarinaApp {
    /// 보이스오버를 녹음하는 트랙(녹음 중이 아니면 `None`).
    pub fn voice_over_track(&self) -> Option<TrackId> {
        self.voice_over.take.as_ref().map(|t| t.track)
    }

    pub(super) fn can_record_voice_over(&self) -> bool {
        self.voice_over.take.is_some() || (self.project.sequence().is_some() && self.tools.is_ok())
    }

    /// 녹음 중이면 멈추고, 아니면 `track`(없으면 녹음 활성 트랙 등)에 녹음을 시작한다.
    pub(super) fn toggle_voice_over(&mut self, track: Option<TrackId>) {
        if self.voice_over.take.is_some() {
            self.finish_voice_over();
        } else {
            self.start_voice_over(track);
        }
    }

    fn start_voice_over(&mut self, track: Option<TrackId>) {
        if self.voice_over.saving.is_some() {
            self.say(MessageKind::Info, t!("앞의 보이스오버 녹음을 저장하는 중입니다."));
            return;
        }
        if self.tools.is_err() {
            self.say(
                MessageKind::Error,
                t!("FFmpeg를 찾지 못해 녹음한 파일을 가져올 수 없습니다."),
            );
            return;
        }
        let Some(seq) = self.project.sequence() else { return };
        let Some(track) = record_track(seq, track) else {
            self.say(MessageKind::Error, t!("시퀀스에 오디오 트랙이 없습니다."));
            return;
        };
        if seq.track(track).is_some_and(|t| t.locked) {
            self.say(MessageKind::Error, t!("녹음할 트랙이 잠겨 있습니다."));
            return;
        }
        let (sequence, rate, sample_rate, duration) = (seq.id(), seq.frame_rate(), seq.sample_rate(), seq.duration());
        let marks = seq.marks();
        let (record_start, punch_out) = match (marks.mark_in, marks.mark_out) {
            (Some(mark_in), Some(mark_out)) if mark_out >= mark_in => {
                let (start, end) = seq.marked_range();
                (start, Some(end))
            }
            _ => (self.project.playhead(), None),
        };
        let prefs = self.prefs.voice_over.clone();
        let preroll = rate.units_to_frame(i64::from(prefs.preroll_ms), 1000);
        let capture_start = SeqFrame((record_start.0 - preroll).max(0));
        self.pause();
        self.pause_source();
        let device = input_device(&prefs.source, &self.prefs.settings.audio_hardware).to_string();
        let input = &mut self.services.audio_input;
        let format = match input.start(&device, sample_rate) {
            Ok(format) if format.channels > 0 && format.sample_rate > 0 => format,
            Ok(_) => {
                input.stop();
                self.say(MessageKind::Error, t!("입력 장치가 알 수 없는 형식을 보냈습니다."));
                return;
            }
            Err(error) => {
                let text = if input.devices().is_empty() {
                    t!("녹음할 입력 장치(마이크)가 없습니다. 마이크를 연결한 뒤 다시 녹음하세요.").to_string()
                } else {
                    tf!(
                        "입력 장치를 열 수 없습니다({error}). 보이스오버 녹음 설정에서 소스를 확인하고, 시스템 설정에서 마이크 사용을 허용했는지 확인하세요.",
                        error
                    )
                };
                self.say(MessageKind::Error, text);
                return;
            }
        };
        let channel = (prefs.input_channel as usize).min(usize::from(format.channels) - 1);
        self.seek(capture_start);
        // 재생은 시퀀스 안에서만 할 수 있다. 그 밖에서는 재생 헤드를 둔 채 바로 센다.
        let playback = capture_start.0 < duration && self.player.is_some();
        if let Some(player) = self.player.as_ref().filter(|_| playback) {
            player.play();
        } else {
            self.services.audio_input.discard();
        }
        self.voice_over.take = Some(Take {
            sequence,
            track,
            rate,
            record_start,
            capture_start,
            punch_out,
            postroll_ms: prefs.postroll_ms,
            format,
            channel,
            playback,
            synced: (!playback).then(Instant::now),
            captured: Vec::new(),
        });
        self.say(MessageKind::Info, t!("보이스오버 녹음 중…"));
    }

    /// 녹음 중인 테이크를 끝내고(재생도 멈춘다), 녹음한 소리가 있으면 파일로 써서 트랙에 놓기 시작한다.
    fn finish_voice_over(&mut self) {
        let Some(mut take) = self.voice_over.take.take() else {
            return;
        };
        self.pause();
        let input = &mut self.services.audio_input;
        if take.synced.is_some() {
            drain(input.as_mut(), &mut take);
        }
        input.stop();
        if let Some(error) = input.error() {
            self.say(MessageKind::Error, input_failed(&error));
            return;
        }
        let len = take.captured.len();
        let skip = take.samples_to(take.record_start).min(len);
        let end = take.punch_out.map_or(len, |o| take.samples_to(o)).min(len).max(skip);
        // 한 프레임도 안 되면 트랙에 놓을 수 없다.
        let frames = take
            .rate
            .units_to_frame((end - skip) as i64, u64::from(take.format.sample_rate));
        if take.synced.is_none() || frames < 1 {
            self.say(MessageKind::Info, t_dyn(NOTHING_RECORDED));
            return;
        }
        let Ok(tools) = self.tools.clone() else { return };
        let dir = self.voice_over_folder();
        let taken: Vec<String> = self.project.assets().iter().map(|a| a.name().to_string()).collect();
        let path = free_path(&dir, t_dyn(&self.prefs.voice_over.name), &taken);
        let (tx, result) = mpsc::channel();
        let (ctx, out, rate) = (self.ctx.clone(), path.clone(), take.format.sample_rate);
        let samples = std::mem::take(&mut take.captured);
        thread::spawn(move || {
            let written = std::fs::create_dir_all(&dir)
                .and_then(|()| std::fs::write(&out, wav_f32(&samples[skip..end], rate)))
                .map_err(|e| format!("{}: {e}", out.display()));
            let probed = written.and_then(|()| {
                katarina_media::probe(&tools, &out).map_err(|e| {
                    // 가져올 수 없는 파일은 남기지 않는다.
                    let _ = std::fs::remove_file(&out);
                    crate::text::probe_error(&e)
                })
            });
            let _ = tx.send(probed);
            ctx.request_repaint();
        });
        self.voice_over.saving = Some(Saving {
            result,
            sequence: take.sequence,
            track: take.track,
            at: take.record_start,
            path,
        });
    }

    /// 녹음 파일을 쓸 폴더: 프로젝트 파일 옆, 저장하지 않았으면 앱 데이터 폴더(없으면 임시 폴더)의
    /// `Voice-over Recordings`.
    fn voice_over_folder(&self) -> PathBuf {
        // 프로젝트 설정 ▸ 스크래치 디스크 ▸ 캡처 및 생성(FilmCraft와 같다).
        if let Some(dir) = self.captured_folder() {
            return dir;
        }
        if let Some(dir) = self.project_path.as_deref().and_then(Path::parent) {
            return dir.to_path_buf();
        }
        let base = self
            .services
            .preferences
            .as_deref()
            .and_then(Path::parent)
            .map_or_else(std::env::temp_dir, Path::to_path_buf);
        base.join(FALLBACK_FOLDER)
    }

    /// 녹음 중인 테이크를 저장하지 않고 버린다(재생도 멈춘다). 버렸으면 참.
    fn discard_voice_over(&mut self) -> bool {
        let Some(_) = self.voice_over.take.take() else {
            return false;
        };
        self.services.audio_input.stop();
        self.pause();
        true
    }

    /// 프로젝트를 바꿔 넣을 때: 녹음 중이거나 저장 중인 테이크는 새 프로젝트에 놓지 않는다.
    pub(super) fn drop_voice_over(&mut self) {
        if self.voice_over.take.take().is_some() {
            self.services.audio_input.stop();
        }
        self.voice_over.saving = None;
    }

    /// 프레임마다: 재생 시계에 입력을 맞추고, 받은 소리를 모으고, 멈출 때를 보고, 저장이 끝난 테이크를 놓는다.
    pub(super) fn pump_voice_over(&mut self) {
        self.place_saved_voice_over();
        let duration = self.project.duration();
        let (playing, started, position) = self
            .snapshot
            .as_ref()
            .map_or((false, false, SeqFrame(0)), |s| (s.playing, s.started, s.position));
        let Some(take) = self.voice_over.take.as_mut() else {
            return;
        };
        let input = self.services.audio_input.as_mut();
        if take.synced.is_none() {
            if started {
                // 재생 시계가 돌기 시작했다: 지금 받는 소리가 이 자리다.
                take.capture_start = SeqFrame(position.0.min(take.record_start.0));
                input.discard();
                take.synced = Some(Instant::now());
            } else if !playing {
                // 재생이 시작되기 전에 멈췄다.
                return self.finish_voice_over();
            }
        }
        if take.synced.is_some() {
            drain(input, take);
        }
        if let Some(error) = input.error() {
            self.discard_voice_over();
            self.say(MessageKind::Error, input_failed(&error));
            return;
        }
        let mut finish = take.captured.len() >= MAX_SAMPLES;
        if take.playback && take.synced.is_some() && !playing {
            if position.0 >= duration && take.punch_out.is_none() {
                // 재생이 시퀀스 끝에 닿았다: 멈추지 않고 이어 녹음한다.
                take.playback = false;
            } else {
                finish = true;
            }
        }
        if let Some(out) = take.punch_out
            && take.now() >= take.seconds(out) + f64::from(take.postroll_ms) / 1000.0
        {
            finish = true;
        }
        if finish {
            self.finish_voice_over();
        } else {
            self.ctx.request_repaint();
        }
    }

    /// 파일을 다 쓰고 검사한 테이크를 그 트랙에 놓는다(한 단계).
    fn place_saved_voice_over(&mut self) {
        let Some(result) = self.voice_over.saving.as_ref().and_then(|s| s.result.try_recv().ok()) else {
            return;
        };
        let Some(saving) = self.voice_over.saving.take() else {
            return;
        };
        let info = match result {
            Ok(info) => info,
            Err(error) => {
                self.say(
                    MessageKind::Error,
                    tf!("보이스오버를 저장하지 못했습니다: {error}", error),
                );
                return;
            }
        };
        let path = saving.path.display().to_string();
        if self.project.sequence().map(Sequence::id) != Some(saving.sequence) {
            self.say(
                MessageKind::Error,
                tf!(
                    "녹음한 시퀀스가 보이지 않아 클립을 놓지 못했습니다. 녹음 파일: {path}",
                    path
                ),
            );
            return;
        }
        let placed = self.applied(
            EditCommand::RecordVoiceOver {
                info,
                track: saving.track,
                at: saving.at,
            },
            false,
        );
        if placed {
            self.say(MessageKind::Success, tf!("보이스오버 녹음됨: {path}", path));
        } else {
            self.say(
                MessageKind::Error,
                tf!(
                    "녹음한 트랙이 지워졌거나 잠겨 클립을 놓지 못했습니다. 녹음 파일: {path}",
                    path
                ),
            );
        }
    }

    /// 보이스오버 녹음 설정… 창을 연다.
    pub(super) fn open_voice_over_settings(&mut self) {
        let mut prefs = self.prefs.voice_over.clone();
        // 기본 이름(표의 열쇠)은 지금 언어로 보인다.
        prefs.name = t_dyn(&prefs.name).to_string();
        let input = &self.services.audio_input;
        self.voice_over.dialog = Some(Draft {
            preroll: f64::from(prefs.preroll_ms) / 1000.0,
            postroll: f64::from(prefs.postroll_ms) / 1000.0,
            devices: input.devices(),
            channels: input.channels(input_device(&prefs.source, &self.prefs.settings.audio_hardware)),
            prefs,
        });
    }

    pub(super) fn voice_over_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.voice_over.dialog.take() else {
            return;
        };
        let recording = self.voice_over.take.is_some();
        let before = draft.prefs.source.clone();
        let (mut done, mut discard) = (None, false);
        let modal = egui::Modal::new(egui::Id::unique("voice-over settings"))
            .frame(egui::Frame::popup(&ctx.global_style()).inner_margin(egui::Margin::same(18)))
            .show(ctx, |ui| {
                ui.set_width(380.0);
                ui.label(
                    RichText::new(t!("보이스오버 녹음 설정"))
                        .font(theme::semibold(14.0))
                        .color(theme::text()),
                );
                ui.add_space(8.0);
                egui::Grid::new("voice-over settings grid")
                    .num_columns(2)
                    .spacing([12.0, 8.0])
                    .show(ui, |ui| settings_rows(ui, &mut draft));
                ui.add_space(6.0);
                ui.label(
                    RichText::new(t!(
                        "재생 헤드(또는 시작 표시(In)) 앞 프리롤부터 재생합니다. 시작/끝이 지정되면 그 구간에서 펀치 인/아웃 녹음합니다."
                    ))
                    .small()
                    .color(theme::text_dim()),
                );
                if recording {
                    ui.add_space(6.0);
                    discard = ui.button(t!("테이크 삭제")).clicked();
                }
                if let Some(pressed) = super::tracks_dialog::buttons(ui, true) {
                    done = Some(pressed);
                }
            });
        if draft.prefs.source != before {
            let device = input_device(&draft.prefs.source, &self.prefs.settings.audio_hardware);
            draft.channels = self.services.audio_input.channels(device);
            draft.prefs.input_channel = draft
                .prefs
                .input_channel
                .min(u32::from(draft.channels.saturating_sub(1)));
        }
        if ctx.input(|i| i.key_pressed(Key::Enter)) && !ctx.egui_wants_keyboard_input() {
            done = Some(true);
        }
        if modal.should_close() {
            done = Some(false);
        }
        if discard {
            if self.discard_voice_over() {
                self.say(MessageKind::Info, t!("보이스오버 테이크 삭제됨"));
            }
            return;
        }
        match done {
            Some(true) => {
                let name = draft.prefs.name.trim().to_string();
                if name.is_empty() {
                    self.say(MessageKind::Error, t!("이름을 입력하세요."));
                    self.voice_over.dialog = Some(draft);
                    return;
                }
                let mut prefs = VoiceOverPrefs {
                    name,
                    preroll_ms: (draft.preroll * 1000.0).round() as u32,
                    postroll_ms: (draft.postroll * 1000.0).round() as u32,
                    ..draft.prefs
                };
                prefs.clamp();
                if prefs != self.prefs.voice_over {
                    self.prefs.voice_over = prefs;
                    self.save_prefs();
                }
            }
            Some(false) => {}
            None => self.voice_over.dialog = Some(draft),
        }
    }

    /// 녹음하는 동안 화면 위 가운데에 띄우는 카운트다운·녹음 중·포스트롤(FilmCraft와 같다).
    pub(super) fn voice_over_overlay(&self, ctx: &egui::Context) {
        let Some(take) = &self.voice_over.take else {
            return;
        };
        let now = take.now();
        let start = take.seconds(take.record_start);
        let text = if now < start {
            format!("{}", (start - now).ceil().max(1.0) as i64)
        } else if take.punch_out.is_some_and(|o| now >= take.seconds(o)) {
            t!("포스트롤").to_string()
        } else {
            t!("● 녹음 중").to_string()
        };
        let screen = ctx.content_rect();
        let rect = egui::Rect::from_center_size(pos2(screen.center().x, screen.top() + 90.0), vec2(220.0, 64.0));
        egui::Area::new(egui::Id::unique("voice-over countdown"))
            .order(egui::Order::Foreground)
            .fixed_pos(rect.min)
            .interactable(false)
            .show(ctx, |ui| {
                let p = ui.painter();
                p.rect_filled(rect, 8.0, Color32::from_black_alpha(180));
                p.rect_stroke(rect, 8.0, Stroke::new(2.0, theme::RECORD), StrokeKind::Inside);
                let size = if text.chars().count() <= 2 { 36.0 } else { 20.0 };
                p.text(
                    rect.center(),
                    Align2::CENTER_CENTER,
                    &text,
                    theme::semibold(size),
                    Color32::WHITE,
                );
                // 화면 읽기(와 테스트)가 읽을 수 있게 같은 글을 이름으로 단다.
                ui.allocate_rect(rect, egui::Sense::hover())
                    .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &text));
            });
    }
}

/// 입력이 받은 소리를 꺼내 테이크에 더한다(고른 채널만).
fn drain(input: &mut dyn katarina_media::AudioInput, take: &mut Take) {
    let got = input.read();
    if let Some(channel) = got.get(take.channel).or(got.first()) {
        take.captured.extend_from_slice(channel);
    }
}

/// 설정 창의 줄: 이름, 소스, 입력 채널, 프리롤, 포스트롤.
fn settings_rows(ui: &mut egui::Ui, draft: &mut Draft) {
    let named = |response: egui::Response, role: egui::Role, name: &str| {
        response.widget_info(|| egui::WidgetInfo::labeled(role, true, name));
    };
    ui.label(t!("이름:"));
    let name = ui.add(egui::TextEdit::singleline(&mut draft.prefs.name).desired_width(220.0));
    named(name, egui::Role::TextInput, t!("이름"));
    ui.end_row();

    ui.label(t!("소스:"));
    let shown = if draft.prefs.source.is_empty() {
        t!("기본 입력").to_string()
    } else {
        draft.prefs.source.clone()
    };
    let source = egui::ComboBox::from_id_salt("voice-over source")
        .selected_text(&shown)
        .width(220.0)
        .show_ui(ui, |ui| {
            theme::menu_style(ui.style_mut());
            ui.selectable_value(&mut draft.prefs.source, String::new(), t!("기본 입력"));
            for device in &draft.devices {
                ui.selectable_value(&mut draft.prefs.source, device.clone(), device);
            }
        });
    named(source.response, egui::Role::ComboBox, t!("소스"));
    ui.end_row();

    ui.label(t!("입력:"));
    let channels = u32::from(draft.channels.clamp(1, 64)).max(draft.prefs.input_channel + 1);
    let input = egui::ComboBox::from_id_salt("voice-over input")
        .selected_text(tf!("채널 {n}", n = draft.prefs.input_channel + 1))
        .width(220.0)
        .show_ui(ui, |ui| {
            theme::menu_style(ui.style_mut());
            for c in 0..channels {
                ui.selectable_value(&mut draft.prefs.input_channel, c, tf!("채널 {n}", n = c + 1));
            }
        });
    named(input.response, egui::Role::ComboBox, t!("입력"));
    ui.end_row();

    for (label, value) in [
        (t!("프리롤"), &mut draft.preroll),
        (t!("포스트롤"), &mut draft.postroll),
    ] {
        ui.label(format!("{label}:"));
        let field = ui.add(
            DragValue::new(value)
                .speed(0.1)
                .range(0.0..=60.0)
                .fixed_decimals(1)
                .suffix(t!(" 초")),
        );
        named(field, egui::Role::SpinButton, label);
        ui.end_row();
    }
}

/// 녹음할 입력 장치 이름. 소스가 "기본 입력"이면 설정 ▸ 오디오 하드웨어의 기본 입력(FilmCraft와 같다), 그것도
/// 비어 있으면 시스템 기본 입력(빈 이름).
fn input_device<'a>(source: &'a str, hardware: &'a AudioHardwarePrefs) -> &'a str {
    if source.is_empty() {
        &hardware.default_input
    } else {
        source
    }
}
