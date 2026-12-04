//! 타임라인에 보이는 원본 요약: 클립 머리의 썸네일과 소리 파형.
//!
//! 파형은 FilmCraft(`crates/ui-egui/src/panels/timeline/waveforms.rs`)와 같이 첫 채널을
//! 48kHz로 바꿔 256샘플마다 (최솟값, 최댓값)으로 줄여 둔다.

use std::io::Read;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};

use katarina_core::{MediaAsset, MediaKind};

use crate::decode::{read_frame, source_frame_command};
use crate::graph::GLOBAL_ARGS;
use crate::process::{ProcessSlot, command, drain_stderr};
use crate::tools::FfmpegTools;

/// 파형 요약의 샘플레이트와 한 칸의 샘플 수.
pub const PEAK_RATE: u32 = 48_000;
pub const SAMPLES_PER_PEAK: usize = 256;

/// 썸네일 한 장(RGBA, 행 순서대로).
#[derive(Clone, PartialEq, Eq)]
pub struct Thumbnail {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl std::fmt::Debug for Thumbnail {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Thumbnail({}x{})", self.width, self.height)
    }
}

/// 원본의 `frame`(원본 프레임 격자)을 높이 `height`, 원본 화면 비율로 디코딩한다.
/// `cancel`이 켜지면 FFmpeg를 멈추고 돌아온다.
pub fn thumbnail(
    tools: &FfmpegTools,
    asset: &MediaAsset,
    frame: i64,
    height: u32,
    cancel: &AtomicBool,
) -> Result<Thumbnail, String> {
    let video = asset.info.video.as_ref().ok_or("no video")?;
    let h = height.max(2) & !1;
    let w = ((u64::from(video.width) * u64::from(h) + u64::from(video.height) / 2) / u64::from(video.height.max(1)))
        .max(2) as u32
        & !1;
    let frame = match asset.info.kind {
        MediaKind::Still => 0,
        _ => frame.clamp(0, (asset.info.frame_count - 1).max(0)),
    };
    let mut cmd = source_frame_command(tools, asset, frame, (w, h))?;
    let mut child = cmd.spawn().map_err(|e| format!("could not start ffmpeg: {e}"))?;
    let mut stdout = child.stdout.take().expect("stdout is piped");
    let stderr = drain_stderr(child.stderr.take().expect("stderr is piped"));
    let slot = ProcessSlot::default();
    slot.put(child);
    let mut rgba = vec![0u8; w as usize * h as usize * 4];
    let read = if cancel.load(Ordering::Acquire) {
        Ok(false)
    } else {
        read_frame(&mut stdout, &mut rgba)
    };
    drop(stdout);
    slot.kill();
    slot.reap();
    let log = stderr.join().unwrap_or_default();
    match read {
        Ok(true) => Ok(Thumbnail {
            width: w,
            height: h,
            rgba,
        }),
        _ if cancel.load(Ordering::Acquire) => Err("cancelled".to_string()),
        _ if log.is_empty() => Err("ffmpeg produced no frame".to_string()),
        _ => Err(log),
    }
}

/// 소리의 첫 채널을 48kHz로 바꿔 256샘플마다 (최솟값, 최댓값)으로 줄인다.
/// 소리가 없으면 빈 목록이다. `cancel`이 켜지면 FFmpeg를 멈추고 돌아온다.
pub fn peaks(tools: &FfmpegTools, asset: &MediaAsset, cancel: &AtomicBool) -> Result<Vec<(f32, f32)>, String> {
    let Some(audio) = asset.info.audio.as_ref() else {
        return Ok(Vec::new());
    };
    let mut cmd = command(&tools.ffmpeg);
    cmd.args(GLOBAL_ARGS)
        .arg("-i")
        .arg(&asset.info.path)
        .args([
            "-map",
            &format!("0:{}", audio.index),
            "-af",
            &format!("pan=mono|c0=c0,aresample={PEAK_RATE}"),
            "-f",
            "f32le",
            "pipe:1",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(|e| format!("could not start ffmpeg: {e}"))?;
    let mut stdout = child.stdout.take().expect("stdout is piped");
    let stderr = drain_stderr(child.stderr.take().expect("stderr is piped"));
    let slot = ProcessSlot::default();
    slot.put(child);

    let mut out = Vec::new();
    let mut chunk = vec![0u8; SAMPLES_PER_PEAK * 4 * 64];
    let mut filled = 0;
    let (mut low, mut high, mut count) = (0f32, 0f32, 0usize);
    let mut cancelled = false;
    loop {
        if cancel.load(Ordering::Acquire) {
            cancelled = true;
            break;
        }
        let n = match stdout.read(&mut chunk[filled..]) {
            Ok(0) | Err(_) => break,
            Ok(n) => n,
        };
        filled += n;
        let whole = filled / 4 * 4;
        for bytes in chunk[..whole].as_chunks::<4>().0 {
            let v = f32::from_le_bytes(*bytes);
            low = low.min(v);
            high = high.max(v);
            count += 1;
            if count == SAMPLES_PER_PEAK {
                out.push((low, high));
                (low, high, count) = (0.0, 0.0, 0);
            }
        }
        chunk.copy_within(whole..filled, 0);
        filled -= whole;
    }
    if count > 0 {
        out.push((low, high));
    }
    drop(stdout);
    if cancelled {
        slot.kill();
    }
    let status = slot.reap();
    let log = stderr.join().unwrap_or_default();
    if cancelled {
        return Err("cancelled".to_string());
    }
    match status {
        Some(s) if s.success() => Ok(out),
        _ if log.is_empty() => Err("ffmpeg failed".to_string()),
        _ => Err(log),
    }
}
