//! 오디오 장치 출력.
//!
//! 재생 세션마다 링 버퍼를 새로 만들고 번호를 붙인다. 콜백은 "지금 재생할
//! 세션 번호"와 일치하는 세션에서만 샘플을 꺼낸다. 탐색하거나 정지하면 그
//! 번호가 바뀌므로, 이전 세션의 버퍼에 남은 소리는 한 샘플도 나가지 않는다.
//!
//! 오디오 콜백([`Renderer::render`])은 링 버퍼에서 샘플을 꺼내고 원자 변수를
//! 갱신할 뿐이다. 파일 I/O, 디코딩, 메모리 할당, 잠금 대기를 하지 않는다.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample, SupportedBufferSize, SupportedStreamConfig};

/// 설정 ▸ 오디오 하드웨어: 소리를 낼 장치와 여는 방법(FilmCraft `apps/filmcraft/src/audio.rs`). 장치를 새로 열 때
/// 읽는다([`set_output_config`], [`crate::Player::reopen_audio`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutputConfig {
    /// 오디오 호스트 이름(`CoreAudio`, `WASAPI`, `ALSA`…). 비었거나 없으면 시스템 기본 호스트.
    pub host: String,
    /// 출력 장치 이름. 비었거나 없으면 그 호스트의 기본 장치.
    pub device: String,
    /// 버퍼 크기(샘플). 0이거나 장치가 받지 않으면 장치의 기본값.
    pub buffer_size: u32,
    /// 샘플 레이트(Hz). 0이거나 장치가 받지 않으면 장치의 기본값.
    pub sample_rate: u32,
    /// 프로그램의 왼쪽과 오른쪽을 보낼 장치 채널(0부터). 장치에 없는 채널이면 첫째·둘째 채널로 보낸다.
    pub map: [u16; 2],
}

impl Default for OutputConfig {
    fn default() -> Self {
        Self {
            host: String::new(),
            device: String::new(),
            buffer_size: 0,
            sample_rate: 0,
            map: [0, 1],
        }
    }
}

static OUTPUT_CONFIG: Mutex<Option<OutputConfig>> = Mutex::new(None);

/// 앞으로 여는 출력 장치의 설정을 바꾼다(이미 연 장치는 그대로다).
pub fn set_output_config(config: OutputConfig) {
    *OUTPUT_CONFIG.lock().unwrap() = Some(config);
}

fn output_config() -> OutputConfig {
    OUTPUT_CONFIG.lock().unwrap().clone().unwrap_or_default()
}

/// 고를 수 있는 오디오 장치(설정 ▸ 오디오 하드웨어의 목록).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AudioDevices {
    /// 이 운영체제의 오디오 호스트.
    pub hosts: Vec<String>,
    /// 호스트 `host`의 입력과 출력 장치.
    pub inputs: Vec<String>,
    pub outputs: Vec<String>,
    /// 출력 장치 `output`의 채널 수(모르면 0).
    pub output_channels: u16,
}

/// 오디오 호스트 `host`(비면 기본 호스트)의 장치들과 출력 장치 `output`(비면 기본 장치)의 채널 수.
pub fn audio_devices(host: &str, output: &str) -> AudioDevices {
    fn names<E>(devices: Result<impl Iterator<Item = cpal::Device>, E>) -> Vec<String> {
        let mut names: Vec<String> = devices.map(|d| d.map(|d| d.to_string()).collect()).unwrap_or_default();
        names.dedup();
        names
    }
    let host = pick_host(host);
    let output_channels = pick_device(&host, output)
        .and_then(|d| d.default_output_config().ok())
        .map_or(0, |c| c.channels());
    AudioDevices {
        hosts: cpal::available_hosts().iter().map(|h| h.name().to_string()).collect(),
        inputs: names(host.input_devices()),
        outputs: names(host.output_devices()),
        output_channels,
    }
}

/// 이름이 `name`인 오디오 호스트. 없거나 열 수 없으면 시스템 기본 호스트.
fn pick_host(name: &str) -> cpal::Host {
    cpal::available_hosts()
        .into_iter()
        .find(|id| !name.is_empty() && id.name() == name)
        .and_then(|id| cpal::host_from_id(id).ok())
        .unwrap_or_else(cpal::default_host)
}

/// 이름이 `name`인 출력 장치. 비었거나 없으면 그 호스트의 기본 출력 장치.
fn pick_device(host: &cpal::Host, name: &str) -> Option<cpal::Device> {
    let named = (!name.is_empty())
        .then(|| host.output_devices().ok()?.find(|d| d.to_string() == name))
        .flatten();
    named.or_else(|| host.default_output_device())
}

/// 샘플 레이트 `want`로 열 설정. 장치의 기본값이거나 받지 않는 값이면 기본 설정이다. 받는 설정 가운데 기본 채널 수,
/// F32, 기본 샘플 형식을 먼저 고른다.
fn stream_config(device: &cpal::Device, default: SupportedStreamConfig, want: u32) -> SupportedStreamConfig {
    if want == 0 || want == default.sample_rate() {
        return default;
    }
    let Ok(ranges) = device.supported_output_configs() else {
        return default;
    };
    ranges
        .filter(|r| r.channels() > 0 && (r.min_sample_rate()..=r.max_sample_rate()).contains(&want))
        .max_by_key(|r| {
            (
                r.channels() == default.channels(),
                r.sample_format() == SampleFormat::F32,
                r.sample_format() == default.sample_format(),
            )
        })
        .and_then(|r| r.try_with_sample_rate(want))
        .unwrap_or(default)
}

/// 재생 세션 하나의 오디오 시계. 디코딩 스레드, 오디오 콜백, 플레이어가 공유한다.
#[derive(Default)]
pub(crate) struct SessionClock {
    /// 영상과 오디오가 모두 준비되면 켠다. 그 전까지 콜백은 무음을 낸다.
    pub started: AtomicBool,
    /// 디코더가 링 버퍼에 넣은 프레임(스테레오 한 쌍) 수.
    pub pushed: AtomicU64,
    /// 콜백이 장치로 넘긴 프레임 수.
    pub played: AtomicU64,
    /// 디코더가 시퀀스 끝까지 다 넣었다.
    pub finished: AtomicBool,
    anchor: Mutex<Option<Anchor>>,
}

/// 가장 최근 콜백의 기록. 콜백 사이의 시각을 보간하는 데 쓴다.
#[derive(Clone, Copy)]
struct Anchor {
    /// 콜백이 불린 시각.
    at: Instant,
    /// 그 콜백의 버퍼가 실제로 소리 나기까지의 지연.
    delay: Duration,
    /// 그 콜백이 끝났을 때의 `played`.
    played_end: u64,
    /// 그 콜백에서 넘긴 프레임 수.
    frames: u64,
}

impl SessionClock {
    /// 지금 스피커에서 나오고 있는 위치(세션 시작부터의 프레임 수).
    ///
    /// 버퍼가 비어 무음이 나간 구간은 세지 않는다. 그래서 오디오가 밀리면
    /// 시계도 멈추고 영상이 기다린다.
    pub fn heard(&self, now: Instant, sample_rate: u32) -> u64 {
        let Some(anchor) = *self.anchor.lock().unwrap() else {
            return 0;
        };
        let buffer_start = anchor.played_end - anchor.frames;
        let audible_at = anchor.at + anchor.delay;
        let frames = |d: Duration| (d.as_nanos() * u128::from(sample_rate) / 1_000_000_000) as u64;
        if now >= audible_at {
            (buffer_start + frames(now - audible_at)).min(anchor.played_end)
        } else {
            buffer_start.saturating_sub(frames(audible_at - now))
        }
    }

    /// 넣은 샘플을 장치가 모두 가져갔다.
    pub fn drained(&self) -> bool {
        self.finished.load(Ordering::Acquire)
            && self.played.load(Ordering::Acquire) >= self.pushed.load(Ordering::Acquire)
    }
}

/// 콜백으로 넘기는 재생 세션.
pub(crate) struct Session {
    /// 스테레오 인터리브 샘플.
    pub samples: rtrb::Consumer<f32>,
    pub clock: Arc<SessionClock>,
}

/// 콜백으로 넘어가는 중인 세션과 그 번호.
struct Queued {
    id: u64,
    session: Session,
}

/// 오디오 콜백의 상태.
struct Renderer {
    mailbox: rtrb::Consumer<Queued>,
    /// 끝난 세션은 콜백 밖에서 해제하도록 돌려보낸다.
    trash: rtrb::Producer<Session>,
    current: Option<Queued>,
    /// 지금 재생할 세션 번호. 정지 중이면 0. 제어 스레드가 바꾼다.
    active: Arc<AtomicU64>,
    /// 지금까지 받은 세션 수.
    sessions: u64,
    /// 장치로 넘긴 소리를 오디오 미터에 보내는 통로. 가득 차면 버린다.
    tap: rtrb::Producer<f32>,
}

impl Renderer {
    /// 스테레오 인터리브 버퍼 `out`을 채우고, 세션에서 꺼낸 프레임 수를 돌려준다.
    fn render(&mut self, out: &mut [f32], at: Instant, delay: Duration) -> usize {
        while let Ok(next) = self.mailbox.pop() {
            self.sessions += 1;
            if let Some(old) = self.current.replace(next) {
                // 꽉 찼으면 여기서 해제된다. 드문 경우이고 버퍼가 작아 짧게 끝난다.
                let _ = self.trash.push(old.session);
            }
        }

        let active = self.active.load(Ordering::Acquire);
        let playing = self
            .current
            .as_mut()
            .filter(|queued| queued.id == active && queued.session.clock.started.load(Ordering::Acquire));
        let mut taken = 0;
        if let Some(Queued { session, .. }) = playing {
            let available = session.samples.slots().min(out.len()) & !1;
            if let Ok(chunk) = session.samples.read_chunk(available) {
                let (a, b) = chunk.as_slices();
                out[..a.len()].copy_from_slice(a);
                out[a.len()..a.len() + b.len()].copy_from_slice(b);
                chunk.commit_all();
                taken = available;
            }
            // 미터로 보낸다. 콜백 안이므로 기다리거나 할당하지 않는다.
            let room = self.tap.slots().min(taken);
            if let Ok(chunk) = self.tap.write_chunk_uninit(room) {
                chunk.fill_from_iter(out[..room].iter().copied());
            }
            let frames = (taken / 2) as u64;
            let played_end = session.clock.played.fetch_add(frames, Ordering::AcqRel) + frames;
            // 플레이어가 읽는 중이면 이번 갱신은 건너뛴다. 기다리지 않는다.
            if let Ok(mut anchor) = session.clock.anchor.try_lock() {
                *anchor = Some(Anchor {
                    at,
                    delay,
                    played_end,
                    frames,
                });
            }
        }
        out[taken..].fill(0.0);
        taken / 2
    }
}

/// 테스트용 가상 장치의 설정. 실제 소리는 내지 않고, 장치로 넘어갔을 샘플을 기록한다.
#[doc(hidden)]
#[derive(Clone)]
pub struct SimulatedAudio {
    pub sample_rate: u32,
    /// 재생 세션별로 장치가 가져간 스테레오 인터리브 샘플.
    pub captured: Arc<Mutex<Vec<Vec<f32>>>>,
}

enum Backend {
    Device(cpal::Stream),
    Simulated {
        running: Arc<AtomicBool>,
        quit: Arc<AtomicBool>,
        thread: Option<JoinHandle<()>>,
    },
}

/// 열려 있는 출력 장치. 재생 중일 때만 스트림을 돌린다.
pub(crate) struct AudioOutput {
    backend: Backend,
    control: Control,
    pub sample_rate: u32,
    failed: Arc<AtomicBool>,
    /// 장치로 넘긴 스테레오 인터리브 샘플(오디오 미터용). 한 번만 꺼내 간다.
    meter: Option<rtrb::Consumer<f32>>,
}

/// 제어 스레드가 콜백에 세션을 넘기고 재생 대상을 지정하는 쪽.
struct Control {
    mailbox: rtrb::Producer<Queued>,
    trash: rtrb::Consumer<Session>,
    active: Arc<AtomicU64>,
    last_id: u64,
}

impl Control {
    /// 세션을 콜백에 넘기고 재생 대상으로 지정한다.
    fn start(&mut self, session: Session) -> Result<(), String> {
        self.collect_trash();
        self.last_id += 1;
        // 넘긴 뒤에 번호를 바꾼다. 순서가 반대면 콜백이 아직 받지 못한 세션을 기다리게 된다.
        self.mailbox
            .push(Queued {
                id: self.last_id,
                session,
            })
            .map_err(|_| "the audio callback is not running".to_string())?;
        self.active.store(self.last_id, Ordering::Release);
        Ok(())
    }

    /// 재생 대상을 없앤다. 다음 콜백부터 무음이다.
    fn stop(&mut self) {
        self.active.store(0, Ordering::Release);
        self.collect_trash();
    }

    fn collect_trash(&mut self) {
        while self.trash.pop().is_ok() {}
    }
}

impl AudioOutput {
    /// 출력 설정([`set_output_config`], 기본은 시스템 기본 장치)대로 장치를 연다.
    pub fn open_device() -> Result<Self, String> {
        let wanted = output_config();
        let device = pick_device(&pick_host(&wanted.host), &wanted.device).ok_or("no default output device")?;
        let default = device.default_output_config().map_err(|e| e.to_string())?;
        let supported = stream_config(&device, default, wanted.sample_rate);
        let mut config = supported.config();
        if let SupportedBufferSize::Range { min, max } = *supported.buffer_size()
            && (min..=max).contains(&wanted.buffer_size)
        {
            config.buffer_size = cpal::BufferSize::Fixed(wanted.buffer_size);
        }
        let map = wanted.map.map(usize::from);
        let (control, renderer, meter) = channels();
        let failed = Arc::new(AtomicBool::new(false));
        let stream = match supported.sample_format() {
            SampleFormat::F32 => build::<f32>(&device, config, map, renderer, failed.clone()),
            SampleFormat::I16 => build::<i16>(&device, config, map, renderer, failed.clone()),
            SampleFormat::U16 => build::<u16>(&device, config, map, renderer, failed.clone()),
            SampleFormat::I32 => build::<i32>(&device, config, map, renderer, failed.clone()),
            SampleFormat::I8 => build::<i8>(&device, config, map, renderer, failed.clone()),
            SampleFormat::U8 => build::<u8>(&device, config, map, renderer, failed.clone()),
            SampleFormat::F64 => build::<f64>(&device, config, map, renderer, failed.clone()),
            other => return Err(format!("unsupported sample format {other}")),
        }
        .map_err(|e| e.to_string())?;
        // 백엔드에 따라 만들자마자 돌기 시작할 수 있다. 재생 전에는 세워 둔다.
        let _ = stream.pause();
        Ok(Self {
            backend: Backend::Device(stream),
            control,
            sample_rate: config.sample_rate,
            failed,
            meter: Some(meter),
        })
    }

    /// 실제 장치 대신 10ms마다 콜백을 부르는 스레드를 쓴다.
    pub fn simulated(config: SimulatedAudio) -> Self {
        let (control, mut renderer, meter) = channels();
        let running = Arc::new(AtomicBool::new(false));
        let quit = Arc::new(AtomicBool::new(false));
        let (running_flag, quit_flag) = (running.clone(), quit.clone());
        let frames = (config.sample_rate / 100) as usize;
        let captured = config.captured;
        let thread = thread::spawn(move || {
            let mut buf = vec![0.0f32; frames * 2];
            let mut next = Instant::now();
            while !quit_flag.load(Ordering::Acquire) {
                next += Duration::from_millis(10);
                thread::sleep(next.saturating_duration_since(Instant::now()));
                if !running_flag.load(Ordering::Acquire) {
                    next = Instant::now();
                    continue;
                }
                let before = renderer.sessions;
                let taken = renderer.render(&mut buf, Instant::now(), Duration::ZERO);
                let mut captured = captured.lock().unwrap();
                if renderer.sessions != before {
                    captured.push(Vec::new());
                }
                if let Some(session) = captured.last_mut() {
                    session.extend_from_slice(&buf[..taken * 2]);
                }
            }
        });
        Self {
            backend: Backend::Simulated {
                running,
                quit,
                thread: Some(thread),
            },
            control,
            sample_rate: config.sample_rate,
            failed: Arc::new(AtomicBool::new(false)),
            meter: Some(meter),
        }
    }

    /// 오디오 미터가 읽을 샘플 통로를 꺼낸다.
    pub fn take_meter(&mut self) -> Option<rtrb::Consumer<f32>> {
        self.meter.take()
    }

    /// 새 세션으로 바꾸고 장치를 돌린다. 세션의 `started`가 켜질 때까지는 무음이다.
    pub fn start(&mut self, session: Session) -> Result<(), String> {
        self.control.start(session)?;
        match &self.backend {
            Backend::Device(stream) => stream.play().map_err(|e| e.to_string()),
            Backend::Simulated { running, .. } => {
                running.store(true, Ordering::Release);
                Ok(())
            }
        }
    }

    /// 현재 세션을 버리고 장치를 세운다.
    pub fn stop(&mut self) {
        self.control.stop();
        match &self.backend {
            Backend::Device(stream) => {
                let _ = stream.pause();
            }
            Backend::Simulated { running, .. } => running.store(false, Ordering::Release),
        }
    }

    /// 콜백이 돌려보낸 지난 세션을 해제한다.
    pub fn collect_trash(&mut self) {
        self.control.collect_trash();
    }

    /// 장치가 사라졌거나 스트림이 무효가 됐다.
    pub fn failed(&self) -> bool {
        self.failed.load(Ordering::Acquire)
    }
}

impl Drop for AudioOutput {
    fn drop(&mut self) {
        if let Backend::Simulated { quit, thread, .. } = &mut self.backend {
            quit.store(true, Ordering::Release);
            if let Some(thread) = thread.take() {
                let _ = thread.join();
            }
        }
    }
}

/// 미터 통로의 크기(샘플). 192kHz 스테레오로도 1초가 넘는다.
const METER_CAPACITY: usize = 1 << 19;

fn channels() -> (Control, Renderer, rtrb::Consumer<f32>) {
    let (mailbox_tx, mailbox_rx) = rtrb::RingBuffer::new(16);
    let (trash_tx, trash_rx) = rtrb::RingBuffer::new(16);
    let (tap, meter) = rtrb::RingBuffer::new(METER_CAPACITY);
    let active = Arc::new(AtomicU64::new(0));
    (
        Control {
            mailbox: mailbox_tx,
            trash: trash_rx,
            active: active.clone(),
            last_id: 0,
        },
        Renderer {
            mailbox: mailbox_rx,
            trash: trash_tx,
            current: None,
            active,
            sessions: 0,
            tap,
        },
        meter,
    )
}

/// 장치 출력 스트림. 스테레오를 `map`(왼쪽, 오른쪽을 보낼 장치 채널)대로 놓고 나머지 채널은 무음이다. 장치에
/// 없는 채널이면 첫째·둘째 채널로, 두 쪽이 한 채널이면 더해서, 모노 장치면 평균으로 보낸다.
fn build<T>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    map: [usize; 2],
    mut renderer: Renderer,
    failed: Arc<AtomicBool>,
) -> Result<cpal::Stream, cpal::Error>
where
    T: SizedSample + FromSample<f32>,
{
    let channels = usize::from(config.channels.max(1));
    let pick = |m: usize, fallback: usize| if m < channels { m } else { fallback };
    let (left, right) = (pick(map[0], 0), pick(map[1], 1));
    // 콜백 안에서 할당하지 않도록 미리 잡아 둔다. 요청이 더 크면 나눠서 처리한다.
    let mut scratch = vec![0.0f32; 2 * 8192];
    device.build_output_stream(
        config,
        move |data: &mut [T], info: &cpal::OutputCallbackInfo| {
            let timestamp = info.timestamp();
            let delay = timestamp.playback.saturating_duration_since(timestamp.callback);
            let at = Instant::now();
            for block in data.chunks_mut(channels * (scratch.len() / 2)) {
                let stereo = &mut scratch[..block.len() / channels * 2];
                renderer.render(stereo, at, delay);
                for (frame, lr) in block.chunks_mut(channels).zip(stereo.chunks(2)) {
                    if channels == 1 {
                        frame[0] = T::from_sample((lr[0] + lr[1]) * 0.5);
                    } else if left == right {
                        frame.fill(T::EQUILIBRIUM);
                        frame[left] = T::from_sample((lr[0] + lr[1]).clamp(-1.0, 1.0));
                    } else {
                        frame.fill(T::EQUILIBRIUM);
                        frame[left] = T::from_sample(lr[0]);
                        frame[right] = T::from_sample(lr[1]);
                    }
                }
            }
        },
        move |error: cpal::Error| match error.kind() {
            // 기본 장치가 바뀌면 cpal이 스스로 따라간다. 버퍼 밀림은 치명적이지 않다.
            cpal::ErrorKind::DeviceChanged | cpal::ErrorKind::Xrun | cpal::ErrorKind::RealtimeDenied => {
                log::debug!("audio stream notice: {error}");
            }
            _ => {
                log::warn!("audio stream failed: {error}");
                failed.store(true, Ordering::Release);
            }
        },
        None,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(samples: &[f32]) -> (Session, Arc<SessionClock>) {
        let (mut tx, rx) = rtrb::RingBuffer::new(samples.len().max(2));
        for s in samples {
            tx.push(*s).unwrap();
        }
        let clock = Arc::new(SessionClock::default());
        clock.pushed.store((samples.len() / 2) as u64, Ordering::Release);
        (
            Session {
                samples: rx,
                clock: clock.clone(),
            },
            clock,
        )
    }

    fn render(renderer: &mut Renderer, frames: usize) -> (Vec<f32>, usize) {
        let mut out = vec![9.0; frames * 2];
        let taken = renderer.render(&mut out, Instant::now(), Duration::ZERO);
        (out, taken)
    }

    #[test]
    fn silent_until_started_then_plays_in_order() {
        let (mut control, mut renderer, _meter) = channels();
        assert_eq!(render(&mut renderer, 2), (vec![0.0; 4], 0));

        let (s, clock) = session(&[1.0, 2.0, 3.0, 4.0, 5.0, 6.0]);
        control.start(s).unwrap();
        // 아직 시작 신호가 없으면 꺼내지 않는다.
        assert_eq!(render(&mut renderer, 2), (vec![0.0; 4], 0));
        assert_eq!(clock.played.load(Ordering::Acquire), 0);

        clock.started.store(true, Ordering::Release);
        assert_eq!(render(&mut renderer, 2), (vec![1.0, 2.0, 3.0, 4.0], 2));
        // 버퍼가 모자라면 남는 자리는 무음이고, 시계는 실제로 나간 만큼만 간다.
        assert_eq!(render(&mut renderer, 2), (vec![5.0, 6.0, 0.0, 0.0], 1));
        assert_eq!(clock.played.load(Ordering::Acquire), 3);
        assert!(!clock.drained());
        clock.finished.store(true, Ordering::Release);
        assert!(clock.drained());
    }

    #[test]
    fn a_new_session_discards_what_was_left_of_the_old_one() {
        let (mut control, mut renderer, _meter) = channels();
        let (old, old_clock) = session(&[1.0; 8]);
        old_clock.started.store(true, Ordering::Release);
        control.start(old).unwrap();
        assert_eq!(render(&mut renderer, 1).0, [1.0, 1.0]);

        // 탐색: 이전 세션에 샘플이 남아 있어도 다음 콜백부터는 새 세션만 나온다.
        let (new, new_clock) = session(&[7.0; 4]);
        new_clock.started.store(true, Ordering::Release);
        control.start(new).unwrap();
        assert_eq!(render(&mut renderer, 3).0, [7.0, 7.0, 7.0, 7.0, 0.0, 0.0]);
        assert_eq!(old_clock.played.load(Ordering::Acquire), 1);
        assert!(control.trash.pop().is_ok(), "old session is handed back for cleanup");
    }

    #[test]
    fn stopping_silences_the_very_next_callback() {
        let (mut control, mut renderer, _meter) = channels();
        let (s, clock) = session(&[3.0; 8]);
        clock.started.store(true, Ordering::Release);
        control.start(s).unwrap();
        assert_eq!(render(&mut renderer, 1).0, [3.0, 3.0]);
        control.stop();
        assert_eq!(render(&mut renderer, 2), (vec![0.0; 4], 0));
        assert_eq!(clock.played.load(Ordering::Acquire), 1);
    }

    #[test]
    fn rapid_start_stop_without_callbacks_never_plays_a_stale_session() {
        // 장치가 한 번도 콜백을 부르지 못한 사이에 재생/정지가 여러 번 오간 경우.
        let (mut control, mut renderer, _meter) = channels();
        let mut clocks = Vec::new();
        for value in 1..=5 {
            let (s, clock) = session(&[value as f32; 4]);
            clock.started.store(true, Ordering::Release);
            control.start(s).unwrap();
            control.stop();
            clocks.push(clock);
        }
        // 마지막 상태는 정지다. 밀려 있던 세션 중 어느 것도 소리를 내지 않는다.
        assert_eq!(render(&mut renderer, 2), (vec![0.0; 4], 0));
        assert!(clocks.iter().all(|c| c.played.load(Ordering::Acquire) == 0));

        // 다시 재생하면 새 세션만 나온다.
        let (s, clock) = session(&[9.0; 4]);
        clock.started.store(true, Ordering::Release);
        control.start(s).unwrap();
        assert_eq!(render(&mut renderer, 2).0, [9.0; 4]);
    }

    #[test]
    fn a_dead_callback_is_reported_instead_of_queueing_forever() {
        let (mut control, _renderer, _meter) = channels();
        let results: Vec<bool> = (0..20).map(|_| control.start(session(&[0.0; 2]).0).is_ok()).collect();
        assert!(results[..16].iter().all(|ok| *ok));
        assert!(results[16..].iter().all(|ok| !*ok));
    }

    #[test]
    fn heard_position_interpolates_between_callbacks() {
        let clock = SessionClock::default();
        let t0 = Instant::now();
        assert_eq!(clock.heard(t0, 48_000), 0);
        // 480프레임 버퍼를 넘겼고 20ms 뒤에 소리 나기 시작한다. 그 전까지 1000프레임이 나갔다.
        *clock.anchor.lock().unwrap() = Some(Anchor {
            at: t0,
            delay: Duration::from_millis(20),
            played_end: 1480,
            frames: 480,
        });
        assert_eq!(clock.heard(t0, 48_000), 1000 - 960);
        assert_eq!(clock.heard(t0 + Duration::from_millis(20), 48_000), 1000);
        assert_eq!(clock.heard(t0 + Duration::from_millis(25), 48_000), 1240);
        // 다음 콜백이 늦어도 넘긴 것보다 앞서 가지 않는다.
        assert_eq!(clock.heard(t0 + Duration::from_secs(1), 48_000), 1480);
    }
}
