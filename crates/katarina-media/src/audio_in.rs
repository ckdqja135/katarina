//! 오디오 입력: 보이스오버 녹음의 마이크(FilmCraft `apps/filmcraft/src/audio_in.rs`, MIT/Apache-2.0).
//!
//! 앱은 [`AudioInput`]으로만 입력을 다룬다. 실제 장치는 [`DeviceInput`](cpal)이고, 테스트는 정해진 샘플을 내는
//! 가짜 입력을 쓴다. cpal 스트림은 모든 백엔드에서 `Send`가 아니므로 자기 스레드에 두고, 콜백은 받은 샘플을
//! 채널별로 나눠 공유 버퍼에 쌓는다. 앱이 [`AudioInput::read`]로 꺼내 간다.

use std::sync::mpsc;
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, Sample, SampleFormat, SizedSample};

/// 입력이 받기 시작한 형식.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InputFormat {
    pub sample_rate: u32,
    pub channels: u16,
}

/// 녹음할 수 있는 오디오 입력.
pub trait AudioInput {
    /// 소스로 고를 수 있는 입력 장치의 이름.
    fn devices(&self) -> Vec<String>;
    /// `device`(빈 이름이면 시스템 기본 입력)의 입력 채널 수. 장치가 없으면 0.
    fn channels(&self, device: &str) -> u16;
    /// `device`(빈 이름이면 시스템 기본 입력)에서 받기 시작한다. 되도록 `sample_rate`로 받는다.
    fn start(&mut self, device: &str, sample_rate: u32) -> Result<InputFormat, String>;
    /// 지난번에 꺼낸 뒤(또는 시작하거나 버린 뒤) 받은 샘플을 채널별로, 오래된 것부터 꺼낸다.
    fn read(&mut self) -> Vec<Vec<f32>>;
    /// 지금까지 받은 것을 버린다. 다음에 받는 샘플이 "지금"이다.
    fn discard(&mut self);
    /// 장치 오류. 오류가 난 녹음을 무음 파일로 저장하지 않도록 알린다.
    fn error(&self) -> Option<String>;
    fn stop(&mut self);
}

/// 쌓아 두는 샘플 수의 상한(모든 채널 합). 앱이 프레임마다 꺼내 가므로 보통은 닿지 않는다.
const BUFFER_LIMIT: usize = 1 << 28;

/// 시스템의 입력 장치(cpal 기본 호스트).
#[derive(Default)]
pub struct DeviceInput {
    buf: Arc<Mutex<Vec<Vec<f32>>>>,
    error: Arc<Mutex<Option<String>>>,
    stop: Option<mpsc::Sender<()>>,
    worker: Option<JoinHandle<()>>,
}

impl DeviceInput {
    pub fn new() -> Self {
        Self::default()
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn device_name(device: &cpal::Device) -> Option<String> {
    device.description().ok().map(|d| d.name().to_string())
}

/// 이름이 `name`인 입력 장치. 빈 이름이거나 찾지 못하면 기본 입력 장치.
fn device(host: &cpal::Host, name: &str) -> Option<cpal::Device> {
    if !name.is_empty()
        && let Ok(mut devices) = host.input_devices()
        && let Some(found) = devices.find(|d| device_name(d).is_some_and(|n| n == name))
    {
        return Some(found);
    }
    host.default_input_device()
}

/// 처음 난 오류만 남긴다.
fn report(error: &Mutex<Option<String>>, message: String) {
    let mut error = lock(error);
    if error.is_none() {
        log::warn!("audio input failed: {message}");
        *error = Some(message);
    }
}

/// 섞여 들어온(인터리브) 샘플을 채널별로 나눠 `buf`에 더한다. -1…1 밖은 자르고, 숫자가 아니면 무음으로 둔다.
fn append<T>(data: &[T], channels: usize, buf: &Mutex<Vec<Vec<f32>>>, error: &Mutex<Option<String>>)
where
    T: Sample,
    f32: FromSample<T>,
{
    if lock(error).is_some() {
        return;
    }
    if channels == 0 || channels > 256 {
        report(error, "the input device returned an invalid buffer".into());
        return;
    }
    let mut b = lock(buf);
    if b.len() != channels {
        *b = vec![Vec::new(); channels];
    }
    let held = b.first().map_or(0, Vec::len).saturating_mul(channels);
    if held.saturating_add(data.len()) > BUFFER_LIMIT {
        report(error, "the input buffer is full".into());
        return;
    }
    for frame in data.chunks_exact(channels) {
        for (channel, sample) in b.iter_mut().zip(frame) {
            let s = sample.to_sample::<f32>();
            channel.push(if s.is_finite() { s.clamp(-1.0, 1.0) } else { 0.0 });
        }
    }
}

fn build<T>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    buf: Arc<Mutex<Vec<Vec<f32>>>>,
    error: Arc<Mutex<Option<String>>>,
) -> Result<cpal::Stream, cpal::Error>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let channels = usize::from(config.channels);
    let failed = error.clone();
    device.build_input_stream(
        config,
        move |data: &[T], _: &cpal::InputCallbackInfo| append(data, channels, &buf, &error),
        move |e: cpal::Error| match e.kind() {
            // 기본 장치가 바뀌면 cpal이 따라간다. 버퍼 밀림은 치명적이지 않다.
            cpal::ErrorKind::DeviceChanged | cpal::ErrorKind::Xrun | cpal::ErrorKind::RealtimeDenied => {
                log::debug!("audio input notice: {e}");
            }
            _ => report(&failed, e.to_string()),
        },
        None,
    )
}

/// 장치를 열고 스트림을 돌린다. `sample_rate`를 받는 설정이 있으면(채널 수가 기본과 같고 f32인 것을 먼저) 그것을,
/// 없으면 장치의 기본 설정을 쓴다.
fn open(
    name: &str,
    sample_rate: u32,
    buf: Arc<Mutex<Vec<Vec<f32>>>>,
    error: Arc<Mutex<Option<String>>>,
) -> Result<(cpal::Stream, InputFormat), String> {
    let host = cpal::default_host();
    let device = device(&host, name).ok_or("no input device")?;
    let default = device.default_input_config().map_err(|e| e.to_string())?;
    let supported = device
        .supported_input_configs()
        .ok()
        .and_then(|configs| {
            configs
                .filter(|c| c.channels() > 0 && (c.min_sample_rate()..=c.max_sample_rate()).contains(&sample_rate))
                .max_by_key(|c| {
                    (
                        c.channels() == default.channels(),
                        c.sample_format() == SampleFormat::F32,
                    )
                })
                .and_then(|c| c.try_with_sample_rate(sample_rate))
        })
        .unwrap_or(default);
    if supported.channels() == 0 || supported.channels() > 256 || supported.sample_rate() == 0 {
        return Err("the input device returned an invalid format".into());
    }
    let format = InputFormat {
        sample_rate: supported.sample_rate(),
        channels: supported.channels(),
    };
    let config = supported.config();
    let stream = match supported.sample_format() {
        SampleFormat::F32 => build::<f32>(&device, config, buf, error),
        SampleFormat::I16 => build::<i16>(&device, config, buf, error),
        SampleFormat::U16 => build::<u16>(&device, config, buf, error),
        SampleFormat::I32 => build::<i32>(&device, config, buf, error),
        SampleFormat::I8 => build::<i8>(&device, config, buf, error),
        SampleFormat::U8 => build::<u8>(&device, config, buf, error),
        SampleFormat::F64 => build::<f64>(&device, config, buf, error),
        other => return Err(format!("unsupported input sample format {other}")),
    }
    .map_err(|e| e.to_string())?;
    stream.play().map_err(|e| e.to_string())?;
    Ok((stream, format))
}

impl AudioInput for DeviceInput {
    fn devices(&self) -> Vec<String> {
        cpal::default_host()
            .input_devices()
            .map(|devices| devices.filter_map(|d| device_name(&d)).collect())
            .unwrap_or_default()
    }

    fn channels(&self, name: &str) -> u16 {
        device(&cpal::default_host(), name)
            .and_then(|d| d.default_input_config().ok())
            .map_or(0, |c| c.channels())
    }

    fn start(&mut self, name: &str, sample_rate: u32) -> Result<InputFormat, String> {
        self.stop();
        lock(&self.buf).clear();
        *lock(&self.error) = None;
        let (name, buf, error) = (name.to_string(), self.buf.clone(), self.error.clone());
        let (format_tx, format_rx) = mpsc::channel();
        let (stop_tx, stop_rx) = mpsc::channel::<()>();
        let worker = std::thread::Builder::new()
            .name("voice-over input".into())
            .spawn(move || {
                let opened =
                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| open(&name, sample_rate, buf, error)))
                        .unwrap_or_else(|_| Err("the audio input thread panicked".into()));
                match opened {
                    Ok((stream, format)) => {
                        let _ = format_tx.send(Ok(format));
                        // 멈추라고 하거나 보내는 쪽이 사라질 때까지 스트림을 살려 둔다.
                        let _ = stop_rx.recv();
                        drop(stream);
                    }
                    Err(e) => {
                        let _ = format_tx.send(Err(e));
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        self.worker = Some(worker);
        self.stop = Some(stop_tx);
        let result = format_rx.recv().map_err(|e| e.to_string()).and_then(|f| f);
        if result.is_err() {
            self.stop();
        }
        result
    }

    fn read(&mut self) -> Vec<Vec<f32>> {
        lock(&self.buf).iter_mut().map(std::mem::take).collect()
    }

    fn discard(&mut self) {
        lock(&self.buf).iter_mut().for_each(Vec::clear);
    }

    fn error(&self) -> Option<String> {
        lock(&self.error).clone()
    }

    fn stop(&mut self) {
        if let Some(tx) = self.stop.take() {
            let _ = tx.send(());
        }
        if let Some(worker) = self.worker.take()
            && worker.join().is_err()
        {
            report(&self.error, "the audio input thread panicked".into());
        }
    }
}

impl Drop for DeviceInput {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn integer_input_is_split_into_float_channels() {
        let (buf, error) = (Mutex::new(Vec::new()), Mutex::new(None));
        append(&[i16::MIN, i16::MAX, 0, 16384], 2, &buf, &error);
        let data = lock(&buf);
        assert_eq!(data[0], [-1.0, 0.0]);
        assert!((data[1][0] - 1.0).abs() < 1e-4);
        assert_eq!(data[1][1], 0.5);
        drop(data);
        lock(&buf).clear();
        append(&[0_u16, 32768, 65535, 32768], 2, &buf, &error);
        let data = lock(&buf);
        assert_eq!(data[0][0], -1.0);
        assert_eq!(data[1], [0.0, 0.0]);
        assert!(lock(&error).is_none());
    }

    #[test]
    fn out_of_range_and_invalid_samples_are_clamped_or_silenced() {
        let (buf, error) = (Mutex::new(Vec::new()), Mutex::new(None));
        append(&[2.0_f32, f32::NAN, -3.0], 1, &buf, &error);
        assert_eq!(lock(&buf)[0], [1.0, 0.0, -1.0]);
    }

    #[test]
    fn a_broken_buffer_is_reported_and_nothing_more_is_kept() {
        let (buf, error) = (Mutex::new(Vec::new()), Mutex::new(None));
        append(&[0.0_f32], 0, &buf, &error);
        assert!(lock(&error).is_some());
        append(&[1.0_f32], 1, &buf, &error);
        assert!(lock(&buf).is_empty());
    }
}
