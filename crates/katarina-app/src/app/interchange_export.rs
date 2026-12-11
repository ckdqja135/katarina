//! 파일 ▸ 내보내기 ▸ OMF…·AAF…(FilmCraft `crates/ui-egui/src/panels/interchange_export.rs`,
//! `crates/engine/src/aaf_omf.rs`): 오디오 후반 작업 프로그램에 넘길 지금 시퀀스.
//!
//! 설정 창(오디오: 문서에 넣기 · 따로 파일로 · 원래 파일에 연결(AAF), 파일 형식, 샘플 레이트, 샘플당 비트, 오디오
//! 파일 트림과 핸들, 모노로 분리)을 확인하면 저장할 곳을 묻고, 작업 스레드가 미디어마다 쓰는 구간의 소리를 FFmpeg로
//! 읽어 문서에 넣거나 문서 옆 폴더(AAF는 "<이름> Media", OMF는 "<이름> Audio Files")에 쓴 뒤 문서를 쓴다.
//!
//! ```text
//!  시퀀스 ──▶ 타임라인 ──소리 구간마다 FFmpeg──▶ 에센스(문서 안 / 따로 쓴 WAV·AIFF) ──▶ 구성 ──▶ .aaf / .omf
//! ```
//!
//! 상태 표시줄에서 취소할 수 있고, 취소하거나 실패하면 이번에 쓴 파일을 모두 지운다. 이미 있는 문서는 덮어쓰지 않는다.
//! 소리를 읽지 못한 미디어(디스크에 없는 파일 같은)는 원래 파일을 가리키고 경고로 알린다.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::thread::JoinHandle;

use eframe::egui::{self, RichText};
use katarina_core::TICKS_PER_SECOND;
use katarina_core::exchange::comp::{self, AudioNeed, Essence, EssenceData, ExportOptions};
use katarina_core::exchange::{Timeline, aaf, omf, pcm};
use katarina_i18n::{t, tc, tf};
use katarina_media::{FfmpegTools, PcmRequest};

use super::file_export::{stem, write_new};
use super::{KatarinaApp, MessageKind};
use crate::theme;

/// 소리를 담는 방법.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AudioMode {
    /// 문서 안에(OMF의 캡슐화).
    Embedded,
    /// 문서 옆 폴더의 파일로.
    Separate,
    /// 원래 파일을 가리킨다(AAF만).
    Linked,
}

const RATES: [u32; 4] = [32_000, 44_100, 48_000, 96_000];

/// 열려 있는 설정 창.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Draft {
    omf: bool,
    audio: AudioMode,
    aiff: bool,
    sample_rate: u32,
    bits: u16,
    trim: bool,
    handles: i64,
    breakout: bool,
    small_sectors: bool,
}

#[derive(Default)]
pub(super) struct InterchangeExport {
    draft: Option<Draft>,
    job: Option<Job>,
}

/// 진행 중인 내보내기.
struct Job {
    omf: bool,
    cancel: Arc<AtomicBool>,
    done: Arc<AtomicUsize>,
    total: usize,
    result: Receiver<Result<(PathBuf, Vec<String>), String>>,
    thread: Option<JoinHandle<()>>,
}

/// 작업 스레드가 할 일.
struct Work {
    timeline: Timeline,
    warnings: Vec<String>,
    draft: Draft,
    path: PathBuf,
    /// 읽을 소리 구간.
    needs: Vec<AudioNeed>,
    /// `timeline.media[i]`의 오디오 스트림(파일이 있고 소리가 있으면).
    streams: Vec<Option<u32>>,
}

fn name(omf: bool) -> &'static str {
    if omf { "OMF" } else { "AAF" }
}

/// 따로 쓰는 소리 파일 이름에 쓸 수 없는 글자를 `_`로(FilmCraft `safe_name`).
fn safe_name(name: &str) -> String {
    let n: String = name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || " -_.".contains(c) {
                c
            } else {
                '_'
            }
        })
        .collect();
    let n = n.trim().trim_matches('.').to_string();
    if n.is_empty() { "오디오".into() } else { n }
}

/// 채널이 번갈아 놓인 PCM에서 채널 `c` 하나.
fn channel_of(pcm: &[u8], channels: usize, c: usize, bytes: usize) -> Vec<u8> {
    pcm.chunks_exact(channels * bytes)
        .flat_map(|frame| &frame[c * bytes..(c + 1) * bytes])
        .copied()
        .collect()
}

impl KatarinaApp {
    /// AAF·OMF를 내보내는 중인지(테스트가 쓴다).
    pub fn is_exporting_interchange(&self) -> bool {
        self.interchange_export.job.is_some()
    }

    pub(super) fn can_export_interchange(&self) -> bool {
        self.interchange_export.job.is_none() && self.project.sequence().is_some()
    }

    /// 설정 창을 연다. 샘플 레이트는 시퀀스의 것(목록에 없으면 48kHz), OMF는 처음부터 트림과 핸들 30프레임.
    pub(super) fn open_interchange_export(&mut self, omf: bool) {
        if !self.can_export_interchange() {
            return;
        }
        let rate = self
            .project
            .sequence()
            .map(|s| s.sample_rate())
            .filter(|r| RATES.contains(r))
            .unwrap_or(48_000);
        self.interchange_export.draft = Some(Draft {
            omf,
            audio: AudioMode::Embedded,
            aiff: false,
            sample_rate: rate,
            bits: 16,
            trim: omf,
            handles: if omf { 30 } else { 0 },
            breakout: false,
            small_sectors: false,
        });
    }

    pub(super) fn interchange_export_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.interchange_export.draft.take() else {
            return;
        };
        let mut done = None;
        let frame = egui::Frame::popup(&ctx.global_style()).inner_margin(egui::Margin::same(18));
        let modal = egui::Modal::new(egui::Id::unique("interchange-export"))
            .frame(frame)
            .show(ctx, |ui| {
                ui.set_width(420.0);
                ui.label(
                    RichText::new(tf!("{kind} 내보내기 설정", kind = name(draft.omf)))
                        .font(theme::semibold(14.0))
                        .color(theme::text()),
                );
                ui.add_space(6.0);
                egui::Grid::new("interchange-export-grid")
                    .num_columns(2)
                    .spacing([12.0, 8.0])
                    .show(ui, |ui| {
                        ui.label(t!("오디오:"));
                        ui.horizontal(|ui| {
                            let modes: &[(AudioMode, &str)] = if draft.omf {
                                &[
                                    (AudioMode::Embedded, t!("캡슐화")),
                                    (AudioMode::Separate, t!("오디오 분리")),
                                ]
                            } else {
                                &[
                                    (AudioMode::Embedded, tc!("audio_mode", "포함")),
                                    (AudioMode::Separate, t!("파일 분리")),
                                    (AudioMode::Linked, t!("미디어에 연결")),
                                ]
                            };
                            for &(mode, label) in modes {
                                ui.radio_value(&mut draft.audio, mode, label);
                            }
                        });
                        ui.end_row();
                        ui.label(t!("오디오 파일 형식:"));
                        ui.add_enabled_ui(draft.audio == AudioMode::Separate, |ui| {
                            ui.horizontal(|ui| {
                                ui.radio_value(&mut draft.aiff, false, "WAV");
                                ui.radio_value(&mut draft.aiff, true, "AIFF");
                            });
                        });
                        ui.end_row();
                        let linked = draft.audio == AudioMode::Linked;
                        ui.label(t!("샘플 레이트:"));
                        ui.add_enabled_ui(!linked, |ui| {
                            ui.horizontal(|ui| {
                                for rate in RATES {
                                    ui.radio_value(&mut draft.sample_rate, rate, rate.to_string());
                                }
                            });
                        });
                        ui.end_row();
                        ui.label(t!("샘플당 비트:"));
                        ui.add_enabled_ui(!linked, |ui| {
                            ui.horizontal(|ui| {
                                for bits in [16u16, 24] {
                                    ui.radio_value(&mut draft.bits, bits, bits.to_string());
                                }
                            });
                        });
                        ui.end_row();
                        ui.label(t!("렌더링:"));
                        ui.add_enabled(!linked, egui::Checkbox::new(&mut draft.trim, t!("오디오 파일 트림")));
                        ui.end_row();
                        ui.label(t!("핸들 프레임:"));
                        let field = ui.add_enabled(
                            draft.trim && !linked,
                            egui::DragValue::new(&mut draft.handles).range(0..=10_000),
                        );
                        field
                            .widget_info(|| egui::WidgetInfo::labeled(egui::Role::SpinButton, true, t!("핸들 프레임")));
                        ui.end_row();
                        ui.label("");
                        ui.checkbox(&mut draft.breakout, t!("모노로 분리"));
                        ui.end_row();
                        if !draft.omf {
                            ui.label("");
                            ui.checkbox(&mut draft.small_sectors, t!("512바이트 섹터(오래된 프로그램용)"));
                            ui.end_row();
                        }
                    });
                ui.add_space(8.0);
                done = super::tracks_dialog::buttons(ui, true);
            });
        if modal.should_close() {
            done = Some(false);
        }
        match done {
            Some(true) => self.start_interchange_export(draft),
            Some(false) => {}
            None => self.interchange_export.draft = Some(draft),
        }
    }

    /// 저장할 곳을 묻고 작업 스레드에서 내보내기를 시작한다.
    fn start_interchange_export(&mut self, draft: Draft) {
        let Some(sequence) = self.project.sequence() else {
            return;
        };
        let kind = name(draft.omf);
        let ext = if draft.omf { "omf" } else { "aaf" };
        let file_name = format!("{}.{ext}", stem(&sequence.name));
        let (mut timeline, warnings) = Timeline::from_sequence(sequence, self.project.assets());
        self.pause();
        let Some(path) = (self.services.pick_save_file)(kind, ext, &file_name) else {
            return;
        };
        if std::fs::symlink_metadata(&path).is_ok() {
            self.say(
                MessageKind::Error,
                tf!(
                    "같은 이름의 파일이 이미 있어 덮어쓰지 않았습니다. 다른 이름을 선택하세요: {name}",
                    name = path.file_name().unwrap_or_default().to_string_lossy()
                ),
            );
            return;
        }
        let tools = self.tools.clone().ok();
        if draft.audio != AudioMode::Linked && tools.is_none() {
            self.say(MessageKind::Error, t!("FFmpeg를 찾을 수 없어 소리를 읽을 수 없습니다."));
            return;
        }
        // 문서의 오디오 레이트는 고른 레이트다(연결하면 원래 파일의 레이트로 가리킨다).
        if draft.audio != AudioMode::Linked {
            timeline.sample_rate = draft.sample_rate;
        }
        let streams = timeline
            .media
            .iter()
            .map(|m| {
                let asset = self
                    .project
                    .assets()
                    .iter()
                    .find(|a| a.info.path == m.path && a.info.audio.is_some())?;
                asset
                    .info
                    .path
                    .is_file()
                    .then(|| asset.info.audio.as_ref().map(|a| a.index))?
            })
            .collect();
        let handles = timeline.rate.frame_to_tick(draft.handles.max(0)).0;
        let needs = if draft.audio == AudioMode::Linked {
            Vec::new()
        } else {
            comp::audio_needs(&timeline, handles, !draft.trim)
        };
        let (tx, result) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let done = Arc::new(AtomicUsize::new(0));
        let total = needs.len() + 1;
        let omf = draft.omf;
        let work = Work {
            timeline,
            warnings,
            draft,
            path: path.clone(),
            needs,
            streams,
        };
        let ctx = self.ctx.clone();
        let (worker_cancel, worker_done) = (cancel.clone(), done.clone());
        let thread = std::thread::Builder::new()
            .name("katarina-interchange-export".into())
            .spawn(move || {
                let mut written = Vec::new();
                let mut folder = None;
                let outcome = run(
                    tools.as_ref(),
                    work,
                    &worker_cancel,
                    &worker_done,
                    &mut written,
                    &mut folder,
                );
                if outcome.is_err() {
                    for file in written.iter().rev() {
                        let _ = std::fs::remove_file(file);
                    }
                    // 이번에 만든 폴더만, 비어 있으면 지운다.
                    if let Some(folder) = folder {
                        let _ = std::fs::remove_dir(folder);
                    }
                }
                let _ = tx.send(outcome.map(|warnings| (path, warnings)));
                ctx.request_repaint();
            });
        match thread {
            Ok(thread) => {
                self.interchange_export.job = Some(Job {
                    omf,
                    cancel,
                    done,
                    total,
                    result,
                    thread: Some(thread),
                });
            }
            Err(error) => self.say(MessageKind::Error, tf!("{kind} 내보내기: {error}", kind, error)),
        }
    }

    /// 상태 표시줄의 말.
    pub(super) fn interchange_export_status(&self) -> Option<String> {
        let job = self.interchange_export.job.as_ref()?;
        let at = (job.done.load(Ordering::Relaxed) + 1).min(job.total);
        Some(tf!(
            "{kind} 내보내는 중 {at}/{total}",
            kind = name(job.omf),
            at,
            total = job.total
        ))
    }

    pub(super) fn pump_interchange_export(&mut self) {
        let Some(outcome) = self
            .interchange_export
            .job
            .as_ref()
            .and_then(|job| job.result.try_recv().ok())
        else {
            return;
        };
        let kind = self.interchange_export.job.take().map_or("AAF", |job| name(job.omf));
        match outcome {
            Ok((path, warnings)) => {
                let mut text = tf!("{path} 내보냄", path = path.display());
                if !warnings.is_empty() {
                    text.push_str(&tf!(
                        " · 경고 {n}개: {warnings}",
                        n = warnings.len(),
                        warnings = warnings.join(" ")
                    ));
                }
                self.say(MessageKind::Success, text);
            }
            Err(error) if error.is_empty() => self.say(MessageKind::Info, tf!("{kind} 내보내기를 취소했습니다.", kind)),
            Err(error) => self.say(MessageKind::Error, tf!("{kind} 내보내기: {error}", kind, error)),
        }
    }

    /// 상태 표시줄의 취소: 지금 읽는 소리를 멈추고 이번에 쓴 파일을 지운다.
    pub(super) fn cancel_interchange_export(&mut self) {
        if let Some(job) = &self.interchange_export.job {
            job.cancel.store(true, Ordering::Relaxed);
        }
    }

    /// 창을 닫을 때: 멈추고 이번에 쓴 파일을 지울 때까지 기다린다.
    pub(super) fn stop_interchange_export(&mut self) {
        if let Some(mut job) = self.interchange_export.job.take() {
            job.cancel.store(true, Ordering::Relaxed);
            if let Some(thread) = job.thread.take() {
                let _ = thread.join();
            }
        }
    }
}

/// 작업 스레드: 소리를 준비하고 문서를 쓴다. 취소되면 빈 말로 실패한다. 쓴 파일은 `written`에, 만든 폴더는
/// `folder`에 남긴다(실패하면 지운다). 성공하면 경고들.
fn run(
    tools: Option<&FfmpegTools>,
    work: Work,
    cancel: &AtomicBool,
    done: &AtomicUsize,
    written: &mut Vec<PathBuf>,
    folder: &mut Option<PathBuf>,
) -> Result<Vec<String>, String> {
    let Work {
        timeline,
        mut warnings,
        draft,
        path,
        needs,
        streams,
    } = work;
    let cancelled = || cancel.load(Ordering::Relaxed);
    let dir = path.parent().unwrap_or(Path::new("")).to_path_buf();
    let doc_stem = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let media_dir = dir.join(format!(
        "{doc_stem} {}",
        if draft.omf { "Audio Files" } else { "Media" }
    ));
    let rate = i128::from(draft.sample_rate);
    let tps = i128::from(TICKS_PER_SECOND);
    let bytes = usize::from(draft.bits.div_ceil(8));
    let mut taken: Vec<String> = Vec::new();
    let mut essence = Vec::new();
    for need in &needs {
        if cancelled() {
            return Err(String::new());
        }
        let media = &timeline.media[need.media];
        let Some(stream) = streams.get(need.media).copied().flatten() else {
            warnings.push(tf!(
                "{name}의 소리를 읽을 수 없어 원래 파일을 가리킵니다.",
                name = media.name
            ));
            done.fetch_add(1, Ordering::Relaxed);
            continue;
        };
        let tools = tools.ok_or(t!("FFmpeg를 찾을 수 없습니다."))?;
        let channels = media.sound.map_or(2, |s| s.1).max(1);
        // 표본 경계로: 처음은 내리고 끝은 올린다.
        let first = (i128::from(need.start.max(0)) * rate / tps) as u64;
        let last = ((i128::from(need.end.max(0)) * rate + tps - 1) / tps) as u64;
        let request = PcmRequest {
            sample_rate: draft.sample_rate,
            bits: draft.bits,
            channels,
            channel: None,
            start: first,
            frames: last.saturating_sub(first),
        };
        let data = match tools.read_pcm(&media.path, stream, &request, cancel) {
            Ok(data) => data,
            Err(_) if cancelled() => return Err(String::new()),
            Err(error) => {
                warnings.push(tf!(
                    "{name}의 소리를 읽지 못해 원래 파일을 가리킵니다: {error}",
                    name = media.name,
                    error
                ));
                done.fetch_add(1, Ordering::Relaxed);
                continue;
            }
        };
        let start = (i128::from(first) * tps / rate) as i64;
        let groups: Vec<(Option<u16>, Vec<u8>)> = if draft.breakout && channels > 1 {
            (0..channels)
                .map(|c| (Some(c), channel_of(&data, usize::from(channels), usize::from(c), bytes)))
                .collect()
        } else {
            vec![(None, data)]
        };
        let base = safe_name(&media.path.file_stem().unwrap_or_default().to_string_lossy());
        for (channel, pcm_data) in groups {
            let n = if channel.is_some() { 1 } else { channels };
            let data = match draft.audio {
                AudioMode::Embedded | AudioMode::Linked => EssenceData::Embedded(pcm_data),
                AudioMode::Separate => {
                    if u32::try_from(pcm_data.len().saturating_add(64)).is_err() {
                        return Err(tf!(
                            "{name}의 소리가 4GB를 넘어 한 파일에 쓸 수 없습니다.",
                            name = media.name
                        ));
                    }
                    if folder.is_none() && !media_dir.is_dir() {
                        std::fs::create_dir(&media_dir).map_err(|e| format!("{}: {e}", media_dir.display()))?;
                        *folder = Some(media_dir.clone());
                    }
                    let ext = if draft.aiff { "aif" } else { "wav" };
                    let stem = match channel {
                        Some(c) => format!("{base}_A{}", c + 1),
                        None => base.clone(),
                    };
                    let file = (1..)
                        .map(|k| match k {
                            1 => format!("{stem}.{ext}"),
                            k => format!("{stem} ({k}).{ext}"),
                        })
                        .find(|f| !taken.contains(&f.to_lowercase()) && !media_dir.join(f).exists())
                        .expect("some name is free");
                    taken.push(file.to_lowercase());
                    let file = media_dir.join(file);
                    let contents = if draft.aiff {
                        pcm::aiff_file(&pcm_data, n, draft.sample_rate, draft.bits)
                    } else {
                        pcm::wav_file(&pcm_data, n, draft.sample_rate, draft.bits)
                    };
                    write_new(&file, contents)?;
                    written.push(file.clone());
                    EssenceData::File(file)
                }
            };
            essence.push(Essence {
                media: need.media,
                channel,
                start,
                frames: request.frames,
                sample_rate: draft.sample_rate,
                bits: draft.bits,
                channels: n,
                data,
            });
        }
        done.fetch_add(1, Ordering::Relaxed);
    }
    if cancelled() {
        return Err(String::new());
    }
    let opts = ExportOptions {
        breakout: draft.breakout,
        audio_only: draft.omf,
        essence,
    };
    let doc = comp::document(&timeline, &opts, &mut warnings);
    let bytes = if draft.omf {
        omf::write(&doc, &mut warnings)?
    } else {
        aaf::write(&doc, draft.small_sectors, &mut warnings)?
    };
    if draft.omf && i32::try_from(bytes.len()).is_err() {
        return Err(t!("OMF 파일이 2GB를 넘습니다. 오디오를 분리하거나 오디오 파일 트림을 켜세요.").into());
    }
    if cancelled() {
        return Err(String::new());
    }
    write_new(&path, &bytes)?;
    written.push(path);
    done.fetch_add(1, Ordering::Relaxed);
    warnings.dedup();
    Ok(warnings)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_channel_is_taken_from_interleaved_samples() {
        // 16비트 세 채널, 두 프레임.
        let pcm = [1, 0, 2, 0, 3, 0, 4, 0, 5, 0, 6, 0];
        assert_eq!(channel_of(&pcm, 3, 1, 2), [2, 0, 5, 0]);
        assert_eq!(safe_name("a/b: c"), "a_b_ c");
        assert_eq!(safe_name("..."), "오디오");
    }
}
