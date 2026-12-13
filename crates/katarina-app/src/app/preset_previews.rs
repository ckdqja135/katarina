//! 프리셋 패널의 미리보기: 고른 영상 클립(없으면 기본 예시 영상)에 프리셋을 적용한 그림을 뒤에서 그려 둔다.
//!
//! - 화면에 보이는 칸마다 사전 설정이 움직이는 구간의 가운데 한 장을 먼저 그리고, 움직이는 사전 설정은 그 구간을
//!   [`FRAMES`]장으로도 그려 둔다. 포인터를 올리면 그 장들을 되풀이해 효과가 나타나는 모습을 보인다.
//! - 고른 클립이나 프로젝트가 바뀌면 [`SETTLE`]만큼 기다렸다가 다시 그린다. 그동안은 전의 그림이 보인다.
//! - 기본 예시 영상은 처음 쓸 때 임시 폴더에 만들고 앱이 끝나면 지운다. 칸을 눌러 프로그램 모니터에서 재생하는
//!   미리보기([`super::preset_play`])도 같은 대상을 쓴다.
//! - 한 스레드가 차례로 그린다(한 장들 먼저, 포인터를 올린 것은 맨 먼저). 앱이 끝나면 진행 중인 FFmpeg를 멈춘다.

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use eframe::egui::{self, TextureHandle, TextureOptions};
use katarina_core::{ClipId, EffectPreset, MediaInfo, PresetPreview, Project, SeqFrame, TrackKind};
use katarina_media::FfmpegTools;
use katarina_media::decode::preview_size;
use katarina_media::overview::{self, Thumbnail};

/// 포인터를 올렸을 때 되풀이하는 장 수.
const FRAMES: usize = 12;
/// 그리는 그림의 가장 큰 크기(픽셀).
const MAX_SIZE: (u32, u32) = (288, 162);
/// 대상이 바뀐 뒤 다시 그리기 전에 기다리는 시간(편집하는 동안 계속 그리지 않게).
const SETTLE: Duration = Duration::from_millis(300);
/// 되풀이할 때 마지막 장에서 쉬는 시간(초).
const HOLD: f64 = 0.6;

/// 그릴 장들.
struct Job {
    generation: u64,
    key: String,
    /// 한 장(가운데)인지, 움직이는 구간 전체인지.
    still: bool,
    preview: Arc<PresetPreview>,
    frames: Vec<SeqFrame>,
    size: (u32, u32),
}

enum Work {
    Draw(Job),
    /// 기본 예시 영상을 이 경로에 만들고 읽는다.
    Sample(PathBuf),
}

enum Done {
    Drawn {
        generation: u64,
        key: String,
        still: bool,
        frames: Result<Vec<Thumbnail>, String>,
    },
    Sample(Result<Box<MediaInfo>, String>),
}

#[derive(Default)]
struct Queue {
    work: Mutex<VecDeque<(FfmpegTools, Work)>>,
    ready: Condvar,
}

/// 기본 예시 영상(고른 영상 클립이 없을 때 쓰는 프로젝트와 그 클립).
enum Sample {
    Missing,
    Making(PathBuf),
    Ready(Box<Project>, ClipId, PathBuf),
    Failed(PathBuf),
}

/// 사전 설정 하나의 그림.
#[derive(Default)]
struct Entry {
    /// 지금 그림을 그리는 대상의 세대.
    generation: u64,
    /// 그린 사전 설정(사용자 사전 설정은 같은 이름으로 다시 저장할 수 있다).
    preset: Option<EffectPreset>,
    preview: Option<Arc<PresetPreview>>,
    still: Option<TextureHandle>,
    frames: Vec<TextureHandle>,
    asked_still: bool,
    asked_frames: bool,
}

/// 패널의 칸에 보일 것.
pub(super) enum Shown {
    Picture(TextureHandle),
    /// 아직 그리는 중이다.
    Waiting,
    /// 영상 클립에 줄 것이 없는 사전 설정(소리 효과만 있다).
    Nothing,
}

pub(super) struct PresetPreviews {
    ctx: egui::Context,
    /// 그리는 대상: 고른 영상 클립과 프로젝트 번호. `None`이면 기본 예시 영상.
    target: Option<(ClipId, u64)>,
    /// 대상이 바뀐 때.
    changed: Instant,
    generation: Arc<AtomicU64>,
    sample: Sample,
    entries: HashMap<String, Entry>,
    queue: Arc<Queue>,
    tx: Sender<Done>,
    done: Receiver<Done>,
    cancel: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

/// 사전 설정을 가리키는 열쇠(내장과 사용자 사전 설정은 같은 경로여도 다르다). 즐겨찾기에도 쓴다.
pub(in crate::app) fn preset_key(preset: &EffectPreset) -> String {
    let kind = if preset.builtin { "builtin" } else { "user" };
    format!("{kind}:{}", preset.path())
}

/// 보는 시퀀스에서 고른 첫 영상 클립.
pub(in crate::app) fn selected_video_clip(project: &Project) -> Option<ClipId> {
    let sequence = project.sequence()?;
    project
        .selection()
        .iter()
        .copied()
        .find(|id| sequence.clip(*id).is_some_and(|(t, _)| t.kind == TrackKind::Video))
}

impl PresetPreviews {
    pub(super) fn new(ctx: egui::Context) -> Self {
        let (tx, done) = mpsc::channel();
        Self {
            ctx,
            target: None,
            changed: Instant::now(),
            generation: Arc::new(AtomicU64::new(0)),
            sample: Sample::Missing,
            entries: HashMap::new(),
            queue: Arc::default(),
            tx,
            done,
            cancel: Arc::new(AtomicBool::new(false)),
            worker: None,
        }
    }

    /// 패널을 그릴 때마다 먼저 부른다: 다 그린 것을 받고 그릴 대상(고른 영상 클립, 없으면 기본 예시 영상)을 정한다.
    pub(super) fn update(&mut self, project: &Project) {
        while let Ok(done) = self.done.try_recv() {
            self.received(done);
        }
        let target = selected_video_clip(project).map(|clip| (clip, project.revision()));
        if target != self.target {
            self.target = target;
            self.retarget();
        }
    }

    /// 대상이 바뀌었다: 새 세대로 다시 그린다.
    fn retarget(&mut self) {
        self.changed = Instant::now();
        self.generation.fetch_add(1, Ordering::AcqRel);
    }

    fn received(&mut self, done: Done) {
        match done {
            Done::Drawn {
                generation,
                key,
                still,
                frames,
            } => {
                let Some(entry) = self.entries.get_mut(&key).filter(|e| e.generation == generation) else {
                    return;
                };
                let frames = match frames {
                    Ok(frames) => frames,
                    Err(error) => {
                        log::warn!("preset preview failed: {error}");
                        return;
                    }
                };
                let textures: Vec<TextureHandle> = frames
                    .into_iter()
                    .enumerate()
                    .map(|(i, f)| {
                        let image =
                            egui::ColorImage::from_rgba_premultiplied([f.width as usize, f.height as usize], &f.rgba);
                        let name = format!("preset preview {key} {generation} {still} {i}");
                        self.ctx.load_texture(name, image, TextureOptions::LINEAR)
                    })
                    .collect();
                if still {
                    entry.still = textures.into_iter().next();
                } else {
                    entry.frames = textures;
                }
            }
            Done::Sample(result) => {
                let path = match std::mem::replace(&mut self.sample, Sample::Missing) {
                    Sample::Making(path) => path,
                    other => {
                        self.sample = other;
                        return;
                    }
                };
                let made = result.and_then(|info| {
                    let mut project = Project::new();
                    project.load_media(*info);
                    let clip = project
                        .sequence()
                        .and_then(|s| s.video_tracks().first()?.clips().first().map(|c| c.id))
                        .ok_or_else(|| "the sample picture made no clip".to_string())?;
                    Ok((project, clip))
                });
                self.sample = match made {
                    Ok((project, clip)) => Sample::Ready(Box::new(project), clip, path),
                    Err(error) => {
                        log::warn!("preset preview picture failed: {error}");
                        Sample::Failed(path)
                    }
                };
                if self.target.is_none() {
                    self.retarget();
                }
            }
        }
    }

    /// 일을 맡긴다(`first`면 맨 앞에). 처음 맡길 때 그리는 스레드를 띄운다.
    fn send(&mut self, tools: &FfmpegTools, work: Work, first: bool) {
        if self.worker.is_none() {
            let (queue, tx, cancel, generation, ctx) = (
                self.queue.clone(),
                self.tx.clone(),
                self.cancel.clone(),
                self.generation.clone(),
                self.ctx.clone(),
            );
            self.worker = Some(thread::spawn(move || run(&queue, &tx, &cancel, &generation, &ctx)));
        }
        let mut queue = self.queue.work.lock().unwrap();
        if first {
            queue.push_front((tools.clone(), work));
        } else {
            queue.push_back((tools.clone(), work));
        }
        self.queue.ready.notify_one();
    }

    /// 기다리는 `key`의 움직이는 장들을 맨 앞으로 옮긴다(포인터를 올렸다).
    fn hurry(&self, key: &str) {
        let mut queue = self.queue.work.lock().unwrap();
        let waiting = queue
            .iter()
            .position(|(_, w)| matches!(w, Work::Draw(job) if !job.still && job.key == key));
        if let Some(work) = waiting.and_then(|i| queue.remove(i)) {
            queue.push_front(work);
        }
    }

    /// `preset`의 칸에 보일 그림: `playing`(포인터를 올린 뒤 지난 초)이면 움직이는 장, 아니면 한 장. 칸이 화면에
    /// 보이면(`visible`) 아직 그리지 않은 것을 맡긴다.
    pub(super) fn shown(
        &mut self,
        project: &Project,
        tools: Option<&FfmpegTools>,
        preset: &EffectPreset,
        visible: bool,
        playing: Option<f64>,
    ) -> Shown {
        if !preset.applies_to(TrackKind::Video) {
            return Shown::Nothing;
        }
        let Some(tools) = tools else { return Shown::Waiting };
        let key = preset_key(preset);
        let generation = self.generation.load(Ordering::Acquire);
        let stale = self
            .entries
            .get(&key)
            .is_none_or(|e| e.generation != generation || e.preset.as_ref() != Some(preset));
        if stale && visible {
            let wait = SETTLE.saturating_sub(self.changed.elapsed());
            if !wait.is_zero() {
                self.ctx.request_repaint_after(wait);
            } else if let Ok(preview) = self.preview(project, tools, preset) {
                let entry = self.entries.entry(key.clone()).or_default();
                entry.generation = generation;
                entry.preset = Some(preset.clone());
                entry.preview = preview.map(Arc::new);
                entry.frames.clear();
                entry.asked_still = false;
                entry.asked_frames = false;
            }
        }
        let Some(entry) = self.entries.get_mut(&key) else {
            return Shown::Waiting;
        };
        let current = entry.generation == generation;
        let Some(preview) = entry.preview.clone() else {
            return if current { Shown::Nothing } else { Shown::Waiting };
        };
        let mut work = Vec::new();
        if current && visible {
            let size = preview_size(preview.plan.output.width, preview.plan.output.height, MAX_SIZE);
            let (a, b) = preview.span;
            let job = |still: bool, frames: Vec<SeqFrame>| Job {
                generation,
                key: key.clone(),
                still,
                preview: preview.clone(),
                frames,
                size,
            };
            if !entry.asked_still {
                entry.asked_still = true;
                work.push(job(true, vec![SeqFrame(a.0 + (b.0 - a.0) / 2)]));
            }
            if b > a && !entry.asked_frames {
                entry.asked_frames = true;
                let frames = (0..FRAMES)
                    .map(|i| SeqFrame(a.0 + ((b.0 - a.0) as f64 * i as f64 / (FRAMES - 1) as f64).round() as i64))
                    .collect();
                work.push(job(false, frames));
            }
        }
        let hurry = playing.is_some() && entry.asked_frames && entry.frames.is_empty();
        let picture = match playing {
            Some(seconds) if entry.frames.len() == FRAMES => {
                let (a, b) = preview.span;
                let length = ((b.0 - a.0) as f64 / preview.plan.output.frame_rate.as_f64()).max(0.3);
                let t = seconds % (length + HOLD);
                let i = ((t / length) * (FRAMES - 1) as f64).floor() as usize;
                self.ctx.request_repaint();
                Some(entry.frames[i.min(FRAMES - 1)].clone())
            }
            _ => entry.still.clone(),
        };
        for job in work {
            self.send(tools, Work::Draw(job), false);
        }
        // 포인터를 올린 것은 기다리는 사람이 있으니 먼저 그린다.
        if hurry {
            self.hurry(&key);
        }
        match picture {
            Some(texture) => Shown::Picture(texture),
            None => Shown::Waiting,
        }
    }

    /// 지금 대상에서 `preset`의 미리보기. 그릴 수 없거나 기본 예시 영상을 아직 만드는 중이면 `None`.
    pub(in crate::app) fn preview_now(
        &mut self,
        project: &Project,
        tools: &FfmpegTools,
        preset: &EffectPreset,
    ) -> Option<PresetPreview> {
        self.update(project);
        self.preview(project, tools, preset).ok().flatten()
    }

    /// 지금 대상에서 `preset`의 미리보기(그릴 수 없으면 `None`). 기본 예시 영상이 아직 없으면 만들기를 맡기고
    /// `Err`(다음에 다시 본다).
    fn preview(
        &mut self,
        project: &Project,
        tools: &FfmpegTools,
        preset: &EffectPreset,
    ) -> Result<Option<PresetPreview>, ()> {
        if let Some((clip, _)) = self.target {
            return Ok(project.preset_preview(clip, preset));
        }
        match &self.sample {
            Sample::Ready(sample, clip, _) => Ok(sample.preset_preview(*clip, preset)),
            Sample::Failed(_) => Ok(None),
            Sample::Making(_) => Err(()),
            Sample::Missing => {
                let path = std::env::temp_dir().join(format!("katarina-preset-sample-{}.mp4", std::process::id()));
                self.sample = Sample::Making(path.clone());
                self.send(tools, Work::Sample(path), true);
                Err(())
            }
        }
    }
}

/// 그리는 스레드: 맡긴 일을 차례로 한다. 지난 세대의 일은 건너뛴다.
fn run(queue: &Queue, tx: &Sender<Done>, cancel: &AtomicBool, generation: &AtomicU64, ctx: &egui::Context) {
    loop {
        let (tools, work) = {
            let mut work = queue.work.lock().unwrap();
            loop {
                if cancel.load(Ordering::Acquire) {
                    return;
                }
                if let Some(next) = work.pop_front() {
                    break next;
                }
                work = queue.ready.wait(work).unwrap();
            }
        };
        let done = match work {
            Work::Sample(path) => Done::Sample(
                overview::sample_movie(&tools, &path)
                    .and_then(|()| katarina_media::probe(&tools, &path).map_err(|e| e.to_string()))
                    .map(Box::new),
            ),
            Work::Draw(job) => {
                if job.generation != generation.load(Ordering::Acquire) {
                    continue;
                }
                let frames = job
                    .frames
                    .iter()
                    .map(|at| overview::plan_frame(&tools, &job.preview.plan, *at, job.size, cancel))
                    .collect();
                Done::Drawn {
                    generation: job.generation,
                    key: job.key,
                    still: job.still,
                    frames,
                }
            }
        };
        if tx.send(done).is_err() {
            return;
        }
        ctx.request_repaint();
    }
}

impl Drop for PresetPreviews {
    /// 진행 중인 FFmpeg를 멈추고 그리는 스레드가 끝나기를 기다린 뒤 기본 예시 영상을 지운다.
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
        self.queue.ready.notify_all();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
        if let Sample::Making(path) | Sample::Ready(_, _, path) | Sample::Failed(path) = &self.sample {
            let _ = std::fs::remove_file(path);
        }
    }
}
