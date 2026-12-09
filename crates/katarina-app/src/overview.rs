//! 타임라인 클립의 썸네일과 파형을 뒤에서 만들어 둔다.
//!
//! 처음 그릴 때 요청하고, 다 되면 화면을 다시 그린다. 원본 파일 경로로 기억하므로 같은
//! 파일은 프로젝트를 바꿔도 다시 만들지 않는다. 앱이 끝나면 진행 중인 FFmpeg를 멈춘다.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

use eframe::egui::{self, TextureHandle, TextureOptions};
use katarina_core::MediaAsset;
use katarina_media::FfmpegTools;
use katarina_media::overview::{self, Thumbnail};

/// 썸네일 높이(점). FilmCraft와 같다.
pub const THUMBNAIL_HEIGHT: u32 = 160;
/// 동시에 돌리는 FFmpeg 수.
const WORKERS: usize = 2;

/// 원본 하나의 파형 요약.
pub struct Peaks {
    /// 48kHz 256샘플마다 (최솟값, 최댓값).
    pub values: Vec<(f32, f32)>,
    /// 가장 큰 절댓값.
    pub loudest: f32,
}

enum Entry<T> {
    Pending,
    Ready(T),
    Failed,
}

enum Job {
    Thumbnail { asset: MediaAsset, frame: i64 },
    Peaks { asset: MediaAsset },
}

enum Done {
    Thumbnail {
        key: (PathBuf, i64),
        result: Result<Thumbnail, String>,
    },
    Peaks {
        path: PathBuf,
        result: Result<Vec<(f32, f32)>, String>,
    },
}

pub struct OverviewCache {
    ctx: egui::Context,
    tools: Option<FfmpegTools>,
    thumbnails: HashMap<(PathBuf, i64), Entry<TextureHandle>>,
    peaks: HashMap<PathBuf, Entry<Arc<Peaks>>>,
    jobs: Option<Sender<(FfmpegTools, Job)>>,
    done: Receiver<Done>,
    cancel: Arc<AtomicBool>,
    workers: Vec<JoinHandle<()>>,
}

impl OverviewCache {
    pub fn new(ctx: egui::Context) -> Self {
        let (jobs, queue) = mpsc::channel::<(FfmpegTools, Job)>();
        let queue = Arc::new(Mutex::new(queue));
        let (tx, done) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let workers = (0..WORKERS)
            .map(|_| {
                let (queue, tx, cancel, ctx) = (queue.clone(), tx.clone(), cancel.clone(), ctx.clone());
                thread::spawn(move || {
                    loop {
                        let next = queue.lock().unwrap().recv();
                        let Ok((tools, job)) = next else { break };
                        if cancel.load(Ordering::Acquire) {
                            break;
                        }
                        let done = match job {
                            Job::Thumbnail { asset, frame } => Done::Thumbnail {
                                key: (asset.info.path.clone(), frame),
                                result: overview::thumbnail(&tools, &asset, frame, THUMBNAIL_HEIGHT, &cancel),
                            },
                            Job::Peaks { asset } => Done::Peaks {
                                path: asset.info.path.clone(),
                                result: overview::peaks(&tools, &asset, &cancel),
                            },
                        };
                        if tx.send(done).is_err() {
                            break;
                        }
                        ctx.request_repaint();
                    }
                })
            })
            .collect();
        Self {
            ctx,
            tools: None,
            thumbnails: HashMap::new(),
            peaks: HashMap::new(),
            jobs: Some(jobs),
            done,
            cancel,
            workers,
        }
    }

    /// 쓸 FFmpeg를 정한다. 없으면 아무것도 만들지 않는다.
    pub fn set_tools(&mut self, tools: Option<FfmpegTools>) {
        self.tools = tools;
        // 실패한 것은 새 도구로 다시 해 본다.
        self.thumbnails.retain(|_, e| !matches!(e, Entry::Failed));
        self.peaks.retain(|_, e| !matches!(e, Entry::Failed));
    }

    /// 다 된 결과를 받아 둔다. 매 프레임 부른다.
    pub fn pump(&mut self) {
        while let Ok(done) = self.done.try_recv() {
            match done {
                Done::Thumbnail { key, result } => {
                    let entry = match result {
                        Ok(thumb) => {
                            let image = egui::ColorImage::from_rgba_premultiplied(
                                [thumb.width as usize, thumb.height as usize],
                                &thumb.rgba,
                            );
                            let name = format!("thumbnail {} {}", key.0.display(), key.1);
                            Entry::Ready(self.ctx.load_texture(name, image, TextureOptions::LINEAR))
                        }
                        Err(error) => {
                            log::warn!("thumbnail failed: {error}");
                            Entry::Failed
                        }
                    };
                    self.thumbnails.insert(key, entry);
                }
                Done::Peaks { path, result } => {
                    let entry = match result {
                        Ok(values) => {
                            let loudest = values.iter().fold(0f32, |m, (lo, hi)| m.max(lo.abs()).max(hi.abs()));
                            Entry::Ready(Arc::new(Peaks { values, loudest }))
                        }
                        Err(error) => {
                            log::warn!("waveform failed: {error}");
                            Entry::Failed
                        }
                    };
                    self.peaks.insert(path, entry);
                }
            }
        }
    }

    /// 원본의 `frame`(원본 프레임 격자) 썸네일. 아직 없으면 만들기를 시작하고 `None`. 합성 항목은 읽을 파일이
    /// 없어 `None`이다.
    pub fn thumbnail(&mut self, asset: &MediaAsset, frame: i64) -> Option<&TextureHandle> {
        if asset.info.synthetic.is_some() {
            return None;
        }
        let key = (asset.info.path.clone(), frame);
        if !self.thumbnails.contains_key(&key) {
            let (Some(tools), Some(jobs)) = (&self.tools, &self.jobs) else {
                return None;
            };
            let job = Job::Thumbnail {
                asset: asset.clone(),
                frame,
            };
            if jobs.send((tools.clone(), job)).is_err() {
                return None;
            }
            self.thumbnails.insert(key.clone(), Entry::Pending);
        }
        match self.thumbnails.get(&key) {
            Some(Entry::Ready(texture)) => Some(texture),
            _ => None,
        }
    }

    /// 원본의 파형 요약. 아직 없으면 만들기를 시작하고 `None`. 합성 항목은 읽을 파일이 없어 `None`이다.
    pub fn peaks(&mut self, asset: &MediaAsset) -> Option<Arc<Peaks>> {
        if asset.info.synthetic.is_some() {
            return None;
        }
        let path = &asset.info.path;
        if !self.peaks.contains_key(path) {
            let (Some(tools), Some(jobs)) = (&self.tools, &self.jobs) else {
                return None;
            };
            let job = Job::Peaks { asset: asset.clone() };
            if jobs.send((tools.clone(), job)).is_err() {
                return None;
            }
            self.peaks.insert(path.clone(), Entry::Pending);
        }
        match self.peaks.get(path) {
            Some(Entry::Ready(peaks)) => Some(peaks.clone()),
            _ => None,
        }
    }

    /// 만들고 있는 것이 있는지(테스트에서 기다릴 때 쓴다).
    pub fn is_busy(&self) -> bool {
        self.thumbnails.values().any(|e| matches!(e, Entry::Pending))
            || self.peaks.values().any(|e| matches!(e, Entry::Pending))
    }
}

impl Drop for OverviewCache {
    /// 진행 중인 FFmpeg를 멈추고 작업 스레드가 끝나기를 기다린다.
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
        self.jobs = None;
        for worker in self.workers.drain(..) {
            let _ = worker.join();
        }
    }
}
