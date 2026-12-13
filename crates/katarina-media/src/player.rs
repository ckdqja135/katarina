//! 미리보기 플레이어.
//!
//! UI 스레드는 [`Player`]의 메서드로 "원하는 상태"만 기록하고 바로 돌아간다.
//! 프로세스를 띄우고, 죽이고, 종료를 기다리는 일은 전부 엔진 스레드와 작업
//! 스레드가 한다.
//!
//! # 요청 번호
//!
//! 탐색·재생·정지·계획 교체마다 `epoch`가 1씩 오른다. 엔진은 명령 큐를
//! 차례로 처리하지 않고 항상 가장 최신 `epoch`의 상태만 본다. 그래서
//! 스크러빙 요청이 몰려도 중간 요청은 건너뛴다. 화면에 올리는 프레임에는
//! 그것을 만든 `epoch`가 붙고, 이미 표시 중인 것보다 오래된 프레임은 버린다.
//!
//! # 재생 시계
//!
//! - 오디오가 있으면: 오디오 장치가 실제로 가져간 샘플 수가 기준이다
//!   ([`SessionClock::heard`]). 영상은 그 위치의 프레임을 표시한다.
//! - 오디오가 없거나 장치를 쓸 수 없으면: 단조 증가하는 벽시계(`Instant`)가 기준이다.
//! - 오디오가 시퀀스 끝까지 다 나가면 마지막 프레임 구간은 벽시계로 이어 간다.

use std::io::Read;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, SyncSender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use katarina_core::{FrameRate, RenderPlan, Segment, SeqFrame};

use crate::audio_out::{AudioOutput, Session, SessionClock, SimulatedAudio};
use crate::decode::{VideoFrame, audio_command, preview_command, preview_size, read_frame, video_command};
use crate::graph::group_segments;
use crate::process::{ProcessSlot, drain_stderr};
use crate::tools::FfmpegTools;

/// 미리보기 해상도 상한. 원본이 더 크면 비율을 유지해 이 안으로 줄인다.
pub const MAX_PREVIEW_SIZE: (u32, u32) = (1280, 720);
/// 재생 중 미리 디코딩해 둘 영상 분량(밀리초)과 프레임 수 한도.
/// 1280×720 RGBA 한 장이 3.7MB이므로 큐는 최대 약 89MB다.
const FRAME_QUEUE_MS: i64 = 400;
const FRAME_QUEUE_RANGE: (i64, i64) = (8, 24);
/// 오디오 링 버퍼 길이와, 재생을 시작하기 전에 채워 둘 분량(밀리초).
const AUDIO_BUFFER_MS: u32 = 500;
const AUDIO_PREBUFFER_MS: u32 = 100;
/// 컷 사이 간격이 이보다 짧으면 새 프로세스를 띄우지 않고 디코딩해서 건너뛴다(밀리초).
const PREVIEW_MAX_GAP_MS: i64 = 2000;
/// 재생 중 엔진이 상태를 점검하는 주기.
const TICK: Duration = Duration::from_millis(20);

/// 오디오를 어디로 낼지.
#[derive(Clone)]
pub enum AudioBackend {
    /// 시스템 기본 출력 장치.
    Device,
    /// 장치를 열지 않는다. 재생은 벽시계를 따른다.
    Disabled,
    #[doc(hidden)]
    Simulated(SimulatedAudio),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AudioStatus {
    /// 소스의 오디오가 장치로 나간다.
    Ready,
    /// 현재 소스에 오디오가 없다.
    NoAudioTrack,
    /// 오디오 장치를 쓸 수 없어 무음으로 재생한다.
    Muted(String),
}

/// UI가 한 프레임을 그릴 때 필요한 플레이어 상태.
#[derive(Clone, Debug)]
pub struct Snapshot {
    /// 현재 시퀀스 위치. 범위는 `[0, 시퀀스 길이]`.
    pub position: SeqFrame,
    pub playing: bool,
    /// 재생 시계가 돈다. 재생을 요청한 뒤 첫 프레임과 소리가 준비되기를 기다리는 동안(`playing`은 참)은 거짓이다.
    pub started: bool,
    /// 재생 속도(1.0은 보통, 음수는 거꾸로). 멈춰 있으면 마지막으로 요청한 속도.
    pub speed: f64,
    /// 표시할 프레임. 아직 디코딩되지 않았으면 직전 프레임이 남아 있다.
    pub frame: Option<Arc<VideoFrame>>,
    pub audio: AudioStatus,
    /// 마지막 디코딩 오류(개발용 원문).
    pub error: Option<String>,
}

pub struct Player {
    shared: Arc<Shared>,
    events: Sender<Event>,
    engine: Option<JoinHandle<()>>,
}

struct Shared {
    state: Mutex<State>,
    /// 새 프레임이나 상태 변화가 생겼을 때 UI를 깨운다.
    wake: Box<dyn Fn() + Send + Sync>,
    /// 재생 중에 디코딩하는 크기의 나눗수(1 = 전체, 2 = 1/2 …).
    playback_divisor: AtomicU32,
    /// 멈춘 화면을 디코딩하는 크기의 나눗수(보기 ▸ 일시 정지 해상도).
    paused_divisor: AtomicU32,
    /// 그림을 프록시에서 읽는다(보기 ▸ 프록시 전환). 소리는 언제나 원본에서 읽는다.
    proxies: AtomicBool,
    /// 끝에서 앞으로 재생하면 처음부터 재생한다(끄면 재생하지 않는다).
    return_to_start: AtomicBool,
    /// 장치로 나간 소리(오디오 미터용)와 그 샘플 레이트.
    meter: Mutex<Option<(rtrb::Consumer<f32>, u32)>>,
}

struct State {
    plan: Option<Arc<RenderPlan>>,
    /// 계획이 바뀔 때마다 오른다.
    plan_serial: u64,
    /// 요청 번호.
    epoch: u64,
    transport: Transport,
    frame: Option<Arc<VideoFrame>>,
    /// 표시 중인 프레임을 만든 요청 번호와 계획. 빨리·거꾸로 재생은 한 요청에서 정지 화면을
    /// 여러 장 만들므로 그 순번도 둔다.
    frame_epoch: u64,
    frame_serial: u64,
    frame_ticket: u64,
    /// 재생 속도(1.0은 보통, 음수는 거꾸로).
    speed: f64,
    queue: Option<FrameQueue>,
    device_error: Option<String>,
    error: Option<String>,
}

/// 재생 세션이 디코딩해 둔 프레임.
struct FrameQueue {
    epoch: u64,
    frames: Receiver<Arc<VideoFrame>>,
    /// 큐에서 꺼냈지만 아직 표시할 때가 안 된 프레임.
    next: Option<Arc<VideoFrame>>,
}

enum Transport {
    Paused {
        at: SeqFrame,
    },
    /// 재생을 요청했고, 첫 프레임과 오디오가 준비되기를 기다린다.
    Starting {
        from: SeqFrame,
    },
    Playing {
        from: SeqFrame,
        clock: Clock,
        last: SeqFrame,
    },
}

enum Clock {
    Wall {
        started: Instant,
        /// 1.0은 보통 속도, 음수는 거꾸로.
        speed: f64,
    },
    Audio {
        session: Arc<SessionClock>,
        sample_rate: u32,
    },
}

impl Clock {
    /// 재생을 시작한 뒤 지나간 프레임 수.
    fn elapsed_frames(&self, now: Instant, rate: FrameRate) -> i64 {
        match self {
            Self::Wall { started, speed } => {
                let nanos = now.saturating_duration_since(*started).as_nanos() as i64;
                if *speed == 1.0 {
                    rate.units_to_frame(nanos, 1_000_000_000)
                } else {
                    (nanos as f64 / 1e9 * rate.as_f64() * speed).floor() as i64
                }
            }
            Self::Audio { session, sample_rate } => {
                rate.units_to_frame(session.heard(now, *sample_rate) as i64, u64::from(*sample_rate))
            }
        }
    }
}

impl State {
    fn total(&self) -> i64 {
        self.plan.as_ref().map_or(0, |p| p.total_frames)
    }

    fn position(&mut self, now: Instant) -> SeqFrame {
        let total = self.total();
        let rate = self.plan.as_ref().map(|p| p.output.frame_rate);
        match &mut self.transport {
            Transport::Paused { at } => *at,
            Transport::Starting { from } => *from,
            Transport::Playing { from, clock, last } => {
                let elapsed = rate.map_or(0, |r| clock.elapsed_frames(now, r));
                // 시계가 잠깐 흔들려도 위치는 재생 방향을 거스르지 않는다.
                let at = from.0 + elapsed;
                let at = if self.speed < 0.0 {
                    at.min(last.0)
                } else {
                    at.max(last.0)
                };
                *last = SeqFrame(at.clamp(0, total));
                *last
            }
        }
    }

    fn rolling(&self) -> bool {
        !matches!(self.transport, Transport::Paused { .. })
    }

    /// 빨리 감기나 거꾸로 재생: 차례로 디코딩하지 않고 시계 위치의 정지 화면을 보여 준다.
    fn scanning(&self) -> bool {
        self.rolling() && scan_speed(self.speed)
    }
}

/// 이 속도는 정지 화면으로 보여 주는지(1배보다 빠르거나 거꾸로).
fn scan_speed(speed: f64) -> bool {
    speed > 1.0 || speed < 0.0
}

enum Event {
    /// 원하는 상태가 바뀌었다.
    Wake,
    Shutdown,
    Still {
        epoch: u64,
        result: Result<Arc<VideoFrame>, String>,
    },
    VideoReady {
        epoch: u64,
    },
    AudioReady {
        epoch: u64,
    },
    Failed {
        epoch: u64,
        message: String,
    },
    /// 오디오 장치를 닫는다(다음에 소리를 낼 때 새 출력 설정으로 연다).
    ReopenAudio,
}

impl Player {
    /// 엔진 스레드를 띄운다. `wake`는 새 프레임이나 상태 변화가 생기면 엔진 스레드에서 불린다.
    pub fn new(tools: FfmpegTools, audio: AudioBackend, wake: impl Fn() + Send + Sync + 'static) -> Self {
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                plan: None,
                plan_serial: 0,
                epoch: 0,
                transport: Transport::Paused { at: SeqFrame(0) },
                frame: None,
                frame_epoch: 0,
                frame_ticket: 0,
                speed: 1.0,
                frame_serial: 0,
                queue: None,
                device_error: None,
                error: None,
            }),
            wake: Box::new(wake),
            playback_divisor: AtomicU32::new(1),
            paused_divisor: AtomicU32::new(1),
            proxies: AtomicBool::new(false),
            return_to_start: AtomicBool::new(true),
            meter: Mutex::new(None),
        });
        let (events, inbox) = mpsc::channel();
        let engine = Engine {
            shared: shared.clone(),
            tools,
            backend: audio,
            events: events.clone(),
            inbox,
            audio: None,
            applied: 0,
            tickets: 0,
            still: None,
            playback: None,
            retired: Vec::new(),
        };
        let engine = thread::Builder::new()
            .name("katarina-player".into())
            .spawn(move || engine.run())
            .expect("spawn player thread");
        Self {
            shared,
            events,
            engine: Some(engine),
        }
    }

    /// 미리볼 시퀀스를 바꾼다. 재생 중이었으면 멈추고 `position`의 프레임을 보여 준다.
    pub fn set_plan(&self, plan: Option<Arc<RenderPlan>>, position: SeqFrame) {
        {
            let mut s = self.shared.state.lock().unwrap();
            let source =
                |p: &Option<Arc<RenderPlan>>| p.as_ref().and_then(|p| p.assets.first().map(|a| a.info.path.clone()));
            if plan.is_none() || source(&plan) != source(&s.plan) {
                s.frame = None;
            }
            s.plan = plan;
            s.plan_serial += 1;
            s.epoch += 1;
            s.transport = Transport::Paused {
                at: SeqFrame(position.0.clamp(0, s.total())),
            };
            s.queue = None;
            s.error = None;
        }
        self.notify();
    }

    /// 미리볼 시퀀스를 바꾸되, 재생 중이면 멈추지 않고 지금 자리부터 새 계획으로 이어 재생한다(오디오 트랙 믹서처럼
    /// 소리만 바꾸는 편집). 소리는 다시 채우는 동안(약 100 ms) 잠깐 끊긴다. 멈춰 있으면 [`Self::set_plan`]과 같다.
    pub fn replace_plan(&self, plan: Option<Arc<RenderPlan>>, position: SeqFrame) {
        let rolling = {
            let mut s = self.shared.state.lock().unwrap();
            let rolling = s.rolling() && plan.is_some();
            if rolling {
                let at = s.position(Instant::now());
                s.plan = plan.clone();
                s.plan_serial += 1;
                s.epoch += 1;
                s.transport = if at.0 < s.total() {
                    Transport::Starting { from: at }
                } else {
                    Transport::Paused { at }
                };
                s.queue = None;
                s.error = None;
            }
            rolling
        };
        if rolling {
            self.notify();
        } else {
            self.set_plan(plan, position);
        }
    }

    /// 지난번 이후 장치로 나간 소리(스테레오 인터리브)를 `out`에 덧붙이고 그 샘플 레이트를
    /// 돌려준다. 장치가 없으면 `None`.
    pub fn drain_meter(&self, out: &mut Vec<f32>) -> Option<u32> {
        let mut meter = self.shared.meter.lock().unwrap();
        let (consumer, rate) = meter.as_mut()?;
        let n = consumer.slots() & !1;
        if let Ok(chunk) = consumer.read_chunk(n) {
            let (a, b) = chunk.as_slices();
            out.extend_from_slice(a);
            out.extend_from_slice(b);
            chunk.commit_all();
        }
        Some(*rate)
    }

    /// 재생 중 화면의 해상도를 정한다(1 = 전체, 2 = 1/2, 4 = 1/4 …). 다음 재생부터 적용된다.
    pub fn set_playback_resolution(&self, divisor: u32) {
        self.shared.playback_divisor.store(divisor.max(1), Ordering::Release);
    }

    /// 멈춘 화면의 해상도를 정한다(나눗수, FilmCraft의 일시 정지 해상도). 멈춰 있으면 지금 장을 다시 그린다.
    pub fn set_paused_resolution(&self, divisor: u32) {
        if self.shared.paused_divisor.swap(divisor.max(1), Ordering::AcqRel) != divisor.max(1) {
            self.shared.state.lock().unwrap().epoch += 1;
            self.notify();
        }
    }

    /// 그림을 붙어 있는 프록시에서 읽을지 정한다([`RenderPlan::with_proxies`]). 바뀌면 지금 장을 다시 그리고, 재생
    /// 중이면 그 자리에서 다시 읽는다.
    pub fn set_proxies(&self, on: bool) {
        if self.shared.proxies.swap(on, Ordering::AcqRel) != on {
            let mut s = self.shared.state.lock().unwrap();
            s.plan_serial += 1;
            s.epoch += 1;
            drop(s);
            self.notify();
        }
    }

    /// 끝에서 앞으로 재생할 때 처음으로 돌아갈지 정한다(기본은 돌아간다). 끄면 끝에서는 재생하지 않는다.
    pub fn set_return_to_start(&self, on: bool) {
        self.shared.return_to_start.store(on, Ordering::Release);
    }

    /// 현재 위치에서 재생한다. 시퀀스 끝에 있으면 처음부터 재생한다([`Player::set_return_to_start`]).
    pub fn play(&self) {
        self.play_at(1.0);
    }

    /// `speed`배로 재생한다(음수는 거꾸로). 재생 중이면 지금 위치에서 속도만 바꾼다.
    /// 소리는 1배로 앞으로 재생할 때만 난다. 끝(거꾸로면 처음)에 있으면 앞으로는 처음부터
    /// 재생하고, 거꾸로는 하지 않는다.
    pub fn play_at(&self, speed: f64) {
        {
            let mut s = self.shared.state.lock().unwrap();
            let total = s.total();
            if total == 0 || speed == 0.0 {
                return;
            }
            let at = s.position(Instant::now());
            if s.rolling() && s.speed == speed {
                return;
            }
            let from = if speed > 0.0 && at.0 >= total {
                if !self.shared.return_to_start.load(Ordering::Acquire) {
                    return;
                }
                SeqFrame(0)
            } else if speed < 0.0 && at.0 <= 0 {
                return;
            } else {
                SeqFrame(at.0.min(total - 1))
            };
            s.speed = speed;
            s.transport = Transport::Starting { from };
            s.epoch += 1;
            s.queue = None;
        }
        self.notify();
    }

    /// 오디오 장치를 닫고 지금의 출력 설정([`crate::set_output_config`])으로 다시 연다. 재생 중이면 그 자리에서 새
    /// 장치로 이어 재생한다.
    pub fn reopen_audio(&self) {
        {
            let mut s = self.shared.state.lock().unwrap();
            let total = s.total();
            if s.rolling() && total > 0 {
                let at = s.position(Instant::now());
                s.transport = Transport::Starting {
                    from: SeqFrame(at.0.min(total - 1)),
                };
                s.epoch += 1;
                s.queue = None;
            }
        }
        let _ = self.events.send(Event::ReopenAudio);
    }

    pub fn pause(&self) {
        {
            let mut s = self.shared.state.lock().unwrap();
            if !s.rolling() {
                return;
            }
            let at = s.position(Instant::now());
            s.transport = Transport::Paused { at };
            s.epoch += 1;
            s.queue = None;
        }
        self.notify();
    }

    /// 위치를 옮긴다. 정지 중이면 그 프레임을 보여 주고, 재생 중이면 거기서부터 이어 재생한다.
    pub fn seek(&self, to: SeqFrame) {
        {
            let mut s = self.shared.state.lock().unwrap();
            let total = s.total();
            let to = SeqFrame(to.0.clamp(0, total));
            s.transport = if s.rolling() && to.0 < total {
                Transport::Starting { from: to }
            } else {
                Transport::Paused { at: to }
            };
            s.epoch += 1;
            s.queue = None;
        }
        self.notify();
    }

    /// 현재 상태를 읽고, 재생 중이면 시계에 맞는 프레임으로 화면을 넘긴다. 기다리지 않는다.
    pub fn poll(&self) -> Snapshot {
        let now = Instant::now();
        let mut ended = false;
        let snapshot = {
            let mut guard = self.shared.state.lock().unwrap();
            let position = guard.position(now);
            let s = &mut *guard;
            if let Some(queue) = s.queue.as_mut().filter(|q| q.epoch == s.epoch) {
                loop {
                    if queue.next.is_none() {
                        queue.next = queue.frames.try_recv().ok();
                    }
                    match queue.next.take() {
                        Some(frame) if frame.seq_frame <= position => {
                            s.frame = Some(frame);
                            s.frame_epoch = s.epoch;
                            s.frame_serial = s.plan_serial;
                            s.frame_ticket = 0;
                        }
                        later => {
                            queue.next = later;
                            break;
                        }
                    }
                }
            }
            let at_end = if s.speed < 0.0 {
                position.0 <= 0
            } else {
                position.0 >= s.total()
            };
            if matches!(s.transport, Transport::Playing { .. }) && at_end {
                s.transport = Transport::Paused { at: position };
                s.epoch += 1;
                s.queue = None;
                ended = true;
            }
            let has_audio = s.plan.as_ref().is_none_or(|p| p.has_audio());
            Snapshot {
                position,
                playing: s.rolling(),
                started: matches!(s.transport, Transport::Playing { .. }),
                speed: s.speed,
                frame: s.frame.clone(),
                audio: match (&s.device_error, has_audio) {
                    (_, false) => AudioStatus::NoAudioTrack,
                    (Some(reason), true) => AudioStatus::Muted(reason.clone()),
                    (None, true) => AudioStatus::Ready,
                },
                error: s.error.clone(),
            }
        };
        if ended {
            self.notify();
        }
        snapshot
    }

    fn notify(&self) {
        let _ = self.events.send(Event::Wake);
    }
}

impl Drop for Player {
    /// 엔진을 멈추고, 이 플레이어가 띄운 FFmpeg 프로세스를 모두 종료·회수한다.
    fn drop(&mut self) {
        let _ = self.events.send(Event::Shutdown);
        if let Some(engine) = self.engine.take() {
            let _ = engine.join();
        }
    }
}

struct Engine {
    shared: Arc<Shared>,
    tools: FfmpegTools,
    backend: AudioBackend,
    events: Sender<Event>,
    inbox: Receiver<Event>,
    audio: Option<AudioOutput>,
    /// 이미 처리한 요청 번호.
    applied: u64,
    still: Option<Still>,
    /// 지금까지 시작한 정지 화면 수.
    tickets: u64,
    playback: Option<Playback>,
    /// 취소한 작업 스레드. 스스로 프로세스를 회수하고 끝난다.
    retired: Vec<JoinHandle<()>>,
}

/// 정지 화면 한 장을 디코딩하는 작업.
struct Still {
    epoch: u64,
    serial: u64,
    /// 요청 안에서의 순번(빨리·거꾸로 재생은 한 요청에서 여러 장을 만든다).
    ticket: u64,
    slot: ProcessSlot,
    thread: JoinHandle<()>,
}

struct Worker {
    slot: ProcessSlot,
    cancel: Arc<AtomicBool>,
    thread: JoinHandle<()>,
}

impl Worker {
    fn cancel(&self) {
        self.cancel.store(true, Ordering::Release);
        self.slot.kill();
    }
}

struct Playback {
    epoch: u64,
    /// 차례로 디코딩하는 작업. 빨리·거꾸로 재생은 정지 화면을 쓰므로 없다.
    video: Option<Worker>,
    audio: Option<(Worker, Arc<SessionClock>, u32)>,
    video_ready: bool,
    audio_ready: bool,
    /// 시계가 돌기 시작했다.
    rolling: bool,
    /// 벽시계로 재생 중이다(오디오가 없거나 끝났다).
    on_wall_clock: bool,
}

enum Target {
    Still(SeqFrame),
    Play(SeqFrame),
    Keep,
}

impl Engine {
    fn run(mut self) {
        self.open_audio();
        loop {
            let first = if self.playback.is_some() {
                match self.inbox.recv_timeout(TICK) {
                    Ok(event) => Some(event),
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(RecvTimeoutError::Disconnected) => break,
                }
            } else {
                match self.inbox.recv() {
                    Ok(event) => Some(event),
                    Err(_) => break,
                }
            };
            let mut shutdown = false;
            for event in first
                .into_iter()
                .chain(std::iter::from_fn(|| self.inbox.try_recv().ok()).collect::<Vec<_>>())
            {
                shutdown |= self.handle(event);
            }
            if shutdown {
                break;
            }
            self.reconcile();
            self.tick();
        }
        self.shutdown();
    }

    fn open_audio(&mut self) {
        if self.audio.is_some() {
            return;
        }
        let opened = match &self.backend {
            AudioBackend::Device => AudioOutput::open_device(),
            AudioBackend::Disabled => Err("audio output is disabled".to_string()),
            AudioBackend::Simulated(config) => Ok(AudioOutput::simulated(config.clone())),
        };
        let error = match opened {
            Ok(mut output) => {
                if let Some(meter) = output.take_meter() {
                    *self.shared.meter.lock().unwrap() = Some((meter, output.sample_rate));
                }
                self.audio = Some(output);
                None
            }
            Err(reason) => {
                // 일부러 장치를 열지 않는 재생기(소리 없는 미리보기)는 재생할 때마다 알릴 것이 없다.
                if !matches!(self.backend, AudioBackend::Disabled) {
                    log::warn!("audio output unavailable: {reason}");
                }
                Some(reason)
            }
        };
        self.shared.state.lock().unwrap().device_error = error;
    }

    /// 이벤트를 처리한다. 종료 요청이면 `true`.
    fn handle(&mut self, event: Event) -> bool {
        match event {
            Event::Wake => {}
            Event::Shutdown => return true,
            Event::Still { epoch, result } => {
                // 취소한 작업의 결과는 `self.still`에 없으므로 무시된다.
                if let Some(still) = self.still.take_if(|s| s.epoch == epoch) {
                    self.retired.push(still.thread);
                    self.publish_still(epoch, still.serial, still.ticket, result);
                }
            }
            Event::VideoReady { epoch } => {
                if let Some(playback) = self.playback.as_mut().filter(|p| p.epoch == epoch) {
                    playback.video_ready = true;
                }
            }
            Event::AudioReady { epoch } => {
                if let Some(playback) = self.playback.as_mut().filter(|p| p.epoch == epoch) {
                    playback.audio_ready = true;
                }
            }
            Event::ReopenAudio => {
                self.stop_playback();
                self.audio = None;
            }
            Event::Failed { epoch, message } => {
                if self.playback.as_ref().is_some_and(|p| p.epoch == epoch) {
                    log::warn!("preview playback failed: {message}");
                    self.stop_playback();
                    {
                        let mut s = self.shared.state.lock().unwrap();
                        if s.epoch == epoch {
                            let at = s.position(Instant::now());
                            s.transport = Transport::Paused { at };
                            s.queue = None;
                            s.error = Some(message);
                        }
                    }
                    (self.shared.wake)();
                }
            }
        }
        false
    }

    fn publish_still(&mut self, epoch: u64, serial: u64, ticket: u64, result: Result<Arc<VideoFrame>, String>) {
        {
            let mut s = self.shared.state.lock().unwrap();
            // 계획이 바뀌었거나, 이미 더 새 프레임이 표시 중이거나, 보통 재생 중이면 버린다.
            let older = epoch < s.frame_epoch || (epoch == s.frame_epoch && ticket <= s.frame_ticket);
            if s.plan_serial != serial || older || (s.rolling() && !s.scanning()) {
                return;
            }
            match result {
                Ok(frame) => {
                    s.frame = Some(frame);
                    s.frame_epoch = epoch;
                    s.frame_serial = serial;
                    s.frame_ticket = ticket;
                    s.error = None;
                }
                Err(message) => {
                    log::warn!("preview frame failed: {message}");
                    s.error = Some(message);
                }
            }
        }
        (self.shared.wake)();
    }

    /// 가장 최신 요청에 맞게 작업을 시작하거나 취소한다.
    fn reconcile(&mut self) {
        let (epoch, serial, plan, target, shown) = {
            let s = self.shared.state.lock().unwrap();
            let target = match s.transport {
                Transport::Paused { at } => Target::Still(SeqFrame(at.0.min(s.total() - 1).max(0))),
                Transport::Starting { from } => Target::Play(from),
                Transport::Playing { .. } => Target::Keep,
            };
            // 멈춘 장은 일시 정지 해상도의 크기여야 한다(재생하다 멈춘 장은 그 크기로 다시 그린다).
            let divisor = self.shared.paused_divisor.load(Ordering::Acquire);
            let shown = match (&target, &s.frame, &s.plan) {
                (Target::Still(at), Some(frame), Some(plan)) => {
                    s.frame_serial == s.plan_serial && frame.seq_frame == *at && frame.width == divided(plan, divisor).0
                }
                _ => false,
            };
            (s.epoch, s.plan_serial, s.plan.clone(), target, shown)
        };
        if epoch == self.applied {
            return;
        }
        // 계획이 바뀌었거나 재생을 시작하면, 진행 중인 정지 화면은 쓸 데가 없다.
        if self
            .still
            .as_ref()
            .is_some_and(|s| s.serial != serial || matches!(target, Target::Play(_)))
        {
            let still = self.still.take().expect("checked above");
            still.slot.kill();
            self.retired.push(still.thread);
        }
        match target {
            Target::Keep => {}
            Target::Play(from) => {
                self.stop_playback();
                if let Some(plan) = plan {
                    self.start_playback(epoch, plan, from);
                }
            }
            Target::Still(at) => {
                self.stop_playback();
                if let Some(plan) = plan.filter(|p| p.total_frames > 0 && !shown) {
                    if self.still.is_some() {
                        // 진행 중인 디코딩이 끝나면 다시 온다. 그때 가장 최신 위치만 처리한다.
                        return;
                    }
                    self.start_still(epoch, serial, plan, at);
                }
            }
        }
        self.applied = epoch;
    }

    fn start_still(&mut self, epoch: u64, serial: u64, plan: Arc<RenderPlan>, at: SeqFrame) {
        self.tickets += 1;
        let ticket = self.tickets;
        let slot = ProcessSlot::default();
        let (tools, events, worker_slot) = (self.tools.clone(), self.events.clone(), slot.clone());
        let divisor = self.shared.paused_divisor.load(Ordering::Acquire);
        let proxies = self.shared.proxies.load(Ordering::Acquire);
        let thread = thread::spawn(move || {
            let plan = picture_plan(&plan, proxies);
            let result = decode_still(&tools, &plan, at, divisor, &worker_slot);
            let _ = events.send(Event::Still { epoch, result });
        });
        self.still = Some(Still {
            epoch,
            serial,
            ticket,
            slot,
            thread,
        });
    }

    fn start_playback(&mut self, epoch: u64, plan: Arc<RenderPlan>, from: SeqFrame) {
        let rate = plan.output.frame_rate;
        let capacity = rate
            .units_to_frame(FRAME_QUEUE_MS, 1000)
            .clamp(FRAME_QUEUE_RANGE.0, FRAME_QUEUE_RANGE.1) as usize;
        let (frames_tx, frames_rx) = mpsc::sync_channel(capacity);
        let speed = {
            let mut s = self.shared.state.lock().unwrap();
            if s.epoch != epoch {
                return;
            }
            if !scan_speed(s.speed) {
                s.queue = Some(FrameQueue {
                    epoch,
                    frames: frames_rx,
                    next: None,
                });
            }
            s.speed
        };
        // 빨리·거꾸로 재생은 작업 없이 바로 시계를 돌리고, 정지 화면은 `tick`이 만든다.
        if scan_speed(speed) {
            self.playback = Some(Playback {
                epoch,
                video: None,
                audio: None,
                video_ready: true,
                audio_ready: true,
                on_wall_clock: true,
                rolling: false,
            });
            return;
        }

        let video = self.spawn_worker({
            let (tools, plan, events) = (self.tools.clone(), plan.clone(), self.events.clone());
            let divisor = self.shared.playback_divisor.load(Ordering::Acquire);
            let proxies = self.shared.proxies.load(Ordering::Acquire);
            move |slot, cancel| {
                let plan = picture_plan(&plan, proxies);
                video_worker(&tools, &plan, from, divisor, frames_tx, &slot, &cancel, &events, epoch)
            }
        });

        // 소리는 1배로 앞으로 재생할 때만 낸다.
        let mut audio = None;
        if plan.has_audio() && speed == 1.0 {
            self.open_audio();
            if let Some(output) = self.audio.as_mut() {
                let sample_rate = output.sample_rate;
                let (producer, consumer) = rtrb::RingBuffer::new((sample_rate * AUDIO_BUFFER_MS / 1000) as usize * 2);
                let clock = Arc::new(SessionClock::default());
                match output.start(Session {
                    samples: consumer,
                    clock: clock.clone(),
                }) {
                    Ok(()) => {
                        let (tools, plan, events, worker_clock) =
                            (self.tools.clone(), plan.clone(), self.events.clone(), clock.clone());
                        let worker = self.spawn_worker(move |slot, cancel| {
                            audio_worker(
                                &tools,
                                &plan,
                                from,
                                sample_rate,
                                producer,
                                &worker_clock,
                                &slot,
                                &cancel,
                                &events,
                                epoch,
                            )
                        });
                        audio = Some((worker, clock, sample_rate));
                    }
                    Err(reason) => {
                        log::warn!("audio output failed to start: {reason}");
                        self.audio = None;
                        self.shared.state.lock().unwrap().device_error = Some(reason);
                    }
                }
            }
        }

        self.playback = Some(Playback {
            epoch,
            video: Some(video),
            audio_ready: audio.is_none(),
            on_wall_clock: audio.is_none(),
            audio,
            video_ready: false,
            rolling: false,
        });
    }

    fn spawn_worker(&self, work: impl FnOnce(ProcessSlot, Arc<AtomicBool>) + Send + 'static) -> Worker {
        let slot = ProcessSlot::default();
        let cancel = Arc::new(AtomicBool::new(false));
        let (worker_slot, worker_cancel) = (slot.clone(), cancel.clone());
        let thread = thread::spawn(move || work(worker_slot, worker_cancel));
        Worker { slot, cancel, thread }
    }

    fn stop_playback(&mut self) {
        let Some(playback) = self.playback.take() else { return };
        if let Some(video) = playback.video {
            video.cancel();
            self.retired.push(video.thread);
        }
        if let Some((worker, _, _)) = playback.audio {
            worker.cancel();
            self.retired.push(worker.thread);
            if let Some(output) = self.audio.as_mut() {
                output.stop();
            }
        }
    }

    /// 재생 시작 조건과 오디오 종료를 점검한다.
    fn tick(&mut self) {
        let (finished, running): (Vec<_>, Vec<_>) = self.retired.drain(..).partition(JoinHandle::is_finished);
        self.retired = running;
        for thread in finished {
            let _ = thread.join();
        }
        if let Some(output) = self.audio.as_mut() {
            output.collect_trash();
        }

        let device_failed = self.audio.as_ref().is_some_and(AudioOutput::failed);
        let Some(playback) = self.playback.as_mut() else { return };
        let now = Instant::now();
        if !playback.rolling {
            if !(playback.video_ready && playback.audio_ready) {
                return;
            }
            // 영상 첫 프레임과 오디오가 모두 준비됐다. 시계를 돌린다.
            {
                let mut s = self.shared.state.lock().unwrap();
                let Transport::Starting { from } = s.transport else {
                    return;
                };
                if s.epoch != playback.epoch {
                    return;
                }
                let clock = match &playback.audio {
                    Some((_, session, sample_rate)) => {
                        session.started.store(true, Ordering::Release);
                        Clock::Audio {
                            session: session.clone(),
                            sample_rate: *sample_rate,
                        }
                    }
                    None => Clock::Wall {
                        started: now,
                        speed: s.speed,
                    },
                };
                s.transport = Transport::Playing {
                    from,
                    clock,
                    last: from,
                };
            }
            playback.rolling = true;
            (self.shared.wake)();
            return;
        }

        // 빨리·거꾸로 재생: 시계 위치의 정지 화면을 하나씩 만든다.
        let playback_epoch = playback.epoch;
        let (epoch, serial, plan, target) = {
            let mut s = self.shared.state.lock().unwrap();
            let at = s.position(now);
            let shown = s.frame.as_ref().is_some_and(|f| f.seq_frame == at) && s.frame_serial == s.plan_serial;
            let target = (s.scanning() && !shown).then(|| SeqFrame(at.0.clamp(0, s.total() - 1)));
            (s.epoch, s.plan_serial, s.plan.clone(), target)
        };
        if let (Some(at), Some(plan), None) = (target, plan, &self.still)
            && epoch == playback_epoch
        {
            self.start_still(epoch, serial, plan, at);
            return;
        }
        let Some(playback) = self.playback.as_mut() else { return };
        if playback.on_wall_clock {
            return;
        }
        let drained = playback.audio.as_ref().is_some_and(|(_, clock, _)| clock.drained());
        if drained || device_failed {
            // 오디오가 끝까지 나갔거나 장치가 사라졌다. 지금 위치에서 벽시계로 이어 간다.
            let mut s = self.shared.state.lock().unwrap();
            if s.epoch == playback.epoch && matches!(s.transport, Transport::Playing { .. }) {
                let at = s.position(now);
                s.transport = Transport::Playing {
                    from: at,
                    clock: Clock::Wall {
                        started: now,
                        speed: 1.0,
                    },
                    last: at,
                };
            }
            if device_failed {
                s.device_error = Some("audio device stopped".to_string());
            }
            playback.on_wall_clock = true;
        }
        if device_failed {
            self.audio = None;
        }
    }

    fn shutdown(&mut self) {
        self.shared.state.lock().unwrap().queue = None;
        self.stop_playback();
        if let Some(still) = self.still.take() {
            still.slot.kill();
            self.retired.push(still.thread);
        }
        for thread in self.retired.drain(..) {
            let _ = thread.join();
        }
        self.audio = None;
    }
}

/// 그림을 읽을 계획: `proxies`면 붙어 있는 프록시에서 읽는 계획([`RenderPlan::with_proxies`]), 아니면 그대로.
fn picture_plan(plan: &Arc<RenderPlan>, proxies: bool) -> Arc<RenderPlan> {
    match proxies.then(|| plan.with_proxies(&|path| path.is_file())).flatten() {
        Some(proxied) => Arc::new(proxied),
        None => plan.clone(),
    }
}

/// 미리보기 크기를 `divisor`로 나눈 크기(짝수, 2 이상).
fn divided(plan: &RenderPlan, divisor: u32) -> (u32, u32) {
    let full = preview_size(plan.output.width, plan.output.height, MAX_PREVIEW_SIZE);
    (
        (full.0 / divisor.max(1)).max(2) & !1,
        (full.1 / divisor.max(1)).max(2) & !1,
    )
}

/// 시퀀스 위치 `at`의 프레임 한 장을 `divisor`로 나눈 크기로 디코딩한다.
fn decode_still(
    tools: &FfmpegTools,
    plan: &RenderPlan,
    at: SeqFrame,
    divisor: u32,
    slot: &ProcessSlot,
) -> Result<Arc<VideoFrame>, String> {
    if at.0 < 0 || at.0 >= plan.total_frames {
        return Err("position is outside the sequence".to_string());
    }
    let size = divided(plan, divisor);
    // 간격은 검은 화면이다. 페이드가 걸친 프레임은 페이드를 반영한다.
    let Some(segment) = plan.frame_at(at) else {
        return Ok(Arc::new(black_frame(at, size)));
    };
    let mut command = video_command(tools, plan, &[segment], size)?;
    let mut child = command.spawn().map_err(|e| format!("could not start ffmpeg: {e}"))?;
    let mut stdout = child.stdout.take().expect("stdout is piped");
    let stderr = drain_stderr(child.stderr.take().expect("stderr is piped"));
    slot.put(child);

    let mut rgba = vec![0u8; size.0 as usize * size.1 as usize * 4];
    let read = read_frame(&mut stdout, &mut rgba);
    drop(stdout);
    // 필요한 한 장을 받았으니 정상 종료를 기다릴 이유가 없다.
    slot.kill();
    slot.reap();
    let log = stderr.join().unwrap_or_default();
    match read {
        Ok(true) => Ok(Arc::new(VideoFrame {
            seq_frame: at,
            width: size.0,
            height: size.1,
            rgba,
        })),
        _ if log.is_empty() => Err("ffmpeg produced no frame".to_string()),
        _ => Err(log),
    }
}

/// 간격 자리의 검은 프레임.
fn black_frame(at: SeqFrame, size: (u32, u32)) -> VideoFrame {
    let mut rgba = vec![0u8; size.0 as usize * size.1 as usize * 4];
    for pixel in rgba.as_chunks_mut::<4>().0 {
        pixel[3] = 255;
    }
    VideoFrame {
        seq_frame: at,
        width: size.0,
        height: size.1,
        rgba,
    }
}

/// `from`부터 시퀀스 끝까지 프레임을 순서대로 디코딩해 큐에 넣는다.
/// 큐가 차면 `send`에서 기다리고, 그러면 FFmpeg도 파이프에서 멈춘다.
#[allow(clippy::too_many_arguments)]
fn video_worker(
    tools: &FfmpegTools,
    plan: &RenderPlan,
    from: SeqFrame,
    divisor: u32,
    frames: SyncSender<Arc<VideoFrame>>,
    slot: &ProcessSlot,
    cancel: &AtomicBool,
    events: &Sender<Event>,
    epoch: u64,
) {
    let rate = plan.output.frame_rate;
    let size = divided(plan, divisor);
    let frame_bytes = size.0 as usize * size.1 as usize * 4;
    let fail = |message: String| {
        if !cancel.load(Ordering::Acquire) {
            let _ = events.send(Event::Failed { epoch, message });
        }
    };
    let mut announced = false;

    for group in group_segments(
        &plan.tail_from(from),
        rate.units_to_frame(PREVIEW_MAX_GAP_MS, 1000),
        usize::MAX,
    ) {
        if cancel.load(Ordering::Acquire) {
            return;
        }
        // 간격: FFmpeg 없이 검은 프레임을 만든다. 큐가 차면 여기서도 기다린다.
        if group[0].is_gap() {
            for segment in &group {
                for n in 0..segment.frames() {
                    let frame = black_frame(SeqFrame(segment.seq_start.0 + n), size);
                    if frames.send(Arc::new(frame)).is_err() {
                        return;
                    }
                    if !announced {
                        announced = true;
                        let _ = events.send(Event::VideoReady { epoch });
                    }
                }
            }
            continue;
        }
        // 장마다 그려 두는 그림(글자 효과의 시간, 라이트 릭…)은 받아 가는 장 앞의 것만 그리며 따라간다.
        let (mut command, mut drawn) = match preview_command(tools, plan, &group, size) {
            Ok(command) => command,
            Err(error) => return fail(error),
        };
        let mut child = match command.spawn() {
            Ok(child) => child,
            Err(e) => return fail(format!("could not start ffmpeg: {e}")),
        };
        let mut stdout = child.stdout.take().expect("stdout is piped");
        let stderr = drain_stderr(child.stderr.take().expect("stderr is piped"));
        slot.put(child);
        if cancel.load(Ordering::Acquire) {
            slot.kill();
        }

        let expected: i64 = group.iter().map(Segment::frames).sum();
        let mut delivered = 0;
        while delivered < expected {
            if let Err(e) = drawn.before(delivered) {
                slot.kill();
                return fail(format!("could not draw the pictures of an effect: {e}"));
            }
            let mut rgba = vec![0u8; frame_bytes];
            if !matches!(read_frame(&mut stdout, &mut rgba), Ok(true)) {
                break;
            }
            let frame = VideoFrame {
                seq_frame: SeqFrame(group[0].seq_start.0 + delivered),
                width: size.0,
                height: size.1,
                rgba,
            };
            if frames.send(Arc::new(frame)).is_err() {
                // 받는 쪽이 사라졌다: 탐색·정지·종료로 이 세션이 버려졌다.
                slot.kill();
                break;
            }
            delivered += 1;
            if !announced {
                announced = true;
                let _ = events.send(Event::VideoReady { epoch });
            }
        }
        drop(stdout);
        slot.reap();
        let log = stderr.join().unwrap_or_default();
        if cancel.load(Ordering::Acquire) {
            return;
        }
        if delivered < expected {
            return fail(if log.is_empty() {
                format!("ffmpeg stopped after {delivered} of {expected} frames")
            } else {
                log
            });
        }
    }
    if !announced {
        let _ = events.send(Event::VideoReady { epoch });
    }
}

/// `from`부터 시퀀스 끝까지 오디오를 디코딩해 링 버퍼에 넣는다.
/// 버퍼가 차면 자리가 날 때까지 기다린다.
#[allow(clippy::too_many_arguments)]
fn audio_worker(
    tools: &FfmpegTools,
    plan: &RenderPlan,
    from: SeqFrame,
    sample_rate: u32,
    mut producer: rtrb::Producer<f32>,
    clock: &SessionClock,
    slot: &ProcessSlot,
    cancel: &AtomicBool,
    events: &Sender<Event>,
    epoch: u64,
) {
    let prebuffer = u64::from(sample_rate * AUDIO_PREBUFFER_MS / 1000);
    let mut announced = false;
    let mut pushed: u64 = 0;

    // 들리는 트랙들을 FFmpeg 하나에서 섞어 받는다.
    'feed: {
        if cancel.load(Ordering::Acquire) {
            break 'feed;
        }
        let Some(mut command) = audio_command(tools, plan, from, sample_rate) else {
            break 'feed;
        };
        let mut child = match command.spawn() {
            Ok(child) => child,
            Err(e) => {
                log::warn!("could not start ffmpeg for preview audio: {e}");
                break 'feed;
            }
        };
        let mut stdout = child.stdout.take().expect("stdout is piped");
        let stderr = drain_stderr(child.stderr.take().expect("stderr is piped"));
        slot.put(child);
        if cancel.load(Ordering::Acquire) {
            slot.kill();
        }

        // 스테레오 f32 한 프레임은 8바이트다. 읽기 경계가 프레임 중간이면 남은 바이트를 다음으로 넘긴다.
        let mut bytes = [0u8; 16 * 1024];
        let mut held = 0;
        loop {
            let read = match stdout.read(&mut bytes[held..]) {
                Ok(0) | Err(_) => break,
                Ok(n) => n,
            };
            let whole = (held + read) / 8 * 8;
            while producer.slots() < whole / 4 {
                if cancel.load(Ordering::Acquire) {
                    slot.kill();
                    slot.reap();
                    break 'feed;
                }
                thread::sleep(Duration::from_millis(4));
            }
            let samples = bytes[..whole]
                .as_chunks::<4>()
                .0
                .iter()
                .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]));
            if let Ok(chunk) = producer.write_chunk_uninit(whole / 4) {
                chunk.fill_from_iter(samples);
            }
            pushed += (whole / 8) as u64;
            clock.pushed.store(pushed, Ordering::Release);
            bytes.copy_within(whole..held + read, 0);
            held = held + read - whole;
            if !announced && pushed >= prebuffer {
                announced = true;
                let _ = events.send(Event::AudioReady { epoch });
            }
        }
        drop(stdout);
        slot.reap();
        let log = stderr.join().unwrap_or_default();
        if !log.is_empty() && !cancel.load(Ordering::Acquire) {
            log::warn!("ffmpeg reported a problem with preview audio: {log}");
        }
    }
    // 끝까지 넣었든 중간에 실패했든, 더 넣을 것이 없다. 남은 구간은 벽시계로 이어 간다.
    clock.finished.store(true, Ordering::Release);
    if !announced {
        let _ = events.send(Event::AudioReady { epoch });
    }
}
