//! AI ▸ 받아쓰기에 보낼 소리: 원본의 오디오 스트림을 16 kHz 모노로 풀어 FLAC 조각들로 나눈다.
//!
//! 받아쓰기 서비스는 올리는 파일 하나의 크기를 제한한다(OpenRouter 문서는 25 MB, OpenAI도 같다고 알려져 있다).
//! 16 kHz 16비트 모노는 10분에 19.2 MB라, FLAC이 전혀 줄이지 못하는 소리라도 [`CHUNK_SECONDS`] 조각은 그보다
//! 작다. 조각은 정해진 끝 앞 [`SEARCH_SECONDS`] 안에서 가장 조용한 곳에서 잘라 낱말이 둘로 갈리지 않게 하고,
//! 조각마다 원본에서 시작하는 시각을 함께 돌려준다(받아쓴 낱말 시각에 더한다).
//!
//! 화자 구분을 할 때는 다음 조각을 앞 조각을 자른 곳보다 [`OVERLAP_SECONDS`] 앞에서 시작한다. 서비스가 붙이는
//! 화자 이름표는 조각마다 따로라서, 두 조각이 함께 들은 구간으로 새 조각의 화자를 앞 조각의 화자에 맞춘다.
//!
//! 시각은 편집기가 소리를 읽을 때와 같이 맞춘다(`aresample=async=1:first_pts=0`: 첫 샘플이 0초).

use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use crate::process::{Limits, RunError, command, run_limited, run_limited_input};
use crate::tools::FfmpegTools;

/// 보내는 소리의 샘플 레이트.
pub const SAMPLE_RATE: u32 = 16_000;
/// 조각 하나의 가장 긴 길이(초).
pub const CHUNK_SECONDS: u32 = 600;
/// 조각 끝 앞에서 자를 곳을 찾는 범위(초).
pub const SEARCH_SECONDS: u32 = 30;
/// 화자 구분을 할 때 이어지는 두 조각이 겹치는 길이(초).
pub const OVERLAP_SECONDS: u32 = 30;
/// 조용한 곳을 재는 창(100 ms).
const WINDOW: u64 = SAMPLE_RATE as u64 / 10;

/// 소리 조각 하나.
#[derive(Clone, Debug, PartialEq)]
pub struct SpeechChunk {
    /// FLAC 파일(`dir` 안, 이 모듈이 지은 이름).
    pub path: PathBuf,
    /// 원본에서 이 조각이 시작하는 시각(초).
    pub offset: f64,
    /// 조각의 샘플 수.
    pub samples: u64,
    /// 이 조각의 앞부분 가운데 앞 조각과 겹치는 길이(초). 겹치지 않으면 0이다.
    pub overlap: f64,
}

impl FfmpegTools {
    /// 원본 `source`의 오디오 스트림 `stream`(컨테이너 안의 번호)을 16 kHz 모노 FLAC 조각들로 `dir`에 쓴다. 조각은
    /// 길어야 `chunk_seconds`초이고, 다음 조각은 앞 조각을 자른 곳보다 `overlap_seconds`초 앞에서 시작한다(자를 곳을
    /// 찾는 범위를 뺀 조각 길이의 반까지). `cancel`이 켜지면 FFmpeg를 끝내고 "cancelled"를 돌려준다. 만든 파일은
    /// 부르는 쪽이 `dir`째 지운다.
    pub fn speech_chunks(
        &self,
        source: &Path,
        stream: u32,
        dir: &Path,
        chunk_seconds: u32,
        overlap_seconds: u32,
        cancel: &AtomicBool,
    ) -> Result<Vec<SpeechChunk>, String> {
        let pcm = dir.join("speech.pcm");
        let mut decode = command(&self.ffmpeg);
        decode
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-y",
                "-protocol_whitelist",
                "file",
                "-i",
            ])
            .arg(source)
            .args([
                "-map",
                &format!("0:{stream}"),
                "-vn",
                "-af",
                "aresample=async=1:first_pts=0",
            ])
            .args([
                "-ac",
                "1",
                "-ar",
                &SAMPLE_RATE.to_string(),
                "-f",
                "s16le",
                "-c:a",
                "pcm_s16le",
            ])
            .arg(&pcm);
        run(&mut decode, None, cancel)?;
        let result = self.encode_chunks(&pcm, dir, chunk_seconds, overlap_seconds, cancel);
        let _ = fs::remove_file(&pcm);
        result
    }

    fn encode_chunks(
        &self,
        pcm: &Path,
        dir: &Path,
        chunk_seconds: u32,
        overlap_seconds: u32,
        cancel: &AtomicBool,
    ) -> Result<Vec<SpeechChunk>, String> {
        let mut file = fs::File::open(pcm).map_err(|e| e.to_string())?;
        let total = file.metadata().map_err(|e| e.to_string())?.len() / 2;
        if total == 0 {
            return Err("the audio stream is empty".into());
        }
        let chunk = u64::from(chunk_seconds.max(1)) * u64::from(SAMPLE_RATE);
        let search = (u64::from(SEARCH_SECONDS) * u64::from(SAMPLE_RATE)).min(chunk / 2);
        // 조각은 적어도 `chunk - search`만큼 나아가므로, 겹침이 그 반을 넘지 않으면 늘 앞으로 간다.
        let overlap = (u64::from(overlap_seconds) * u64::from(SAMPLE_RATE)).min((chunk - search) / 2);
        let mut out = Vec::new();
        let mut start = 0u64;
        // 앞 조각을 자른 곳(이 조각이 새로 듣는 곳의 시작).
        let mut cut = 0u64;
        while start < total {
            if cancel.load(Ordering::Acquire) {
                return Err("cancelled".into());
            }
            let end = if total - start <= chunk {
                total
            } else {
                let from = start + chunk - search;
                let samples = read_samples(&mut file, from, search)?;
                from + quietest(&samples)
            };
            let bytes = read_bytes(&mut file, start, end - start)?;
            let path = dir.join(format!("chunk-{:03}.flac", out.len() + 1));
            let mut encode = command(&self.ffmpeg);
            encode
                .args([
                    "-hide_banner",
                    "-loglevel",
                    "error",
                    "-y",
                    "-protocol_whitelist",
                    "pipe",
                ])
                .args([
                    "-f",
                    "s16le",
                    "-ar",
                    &SAMPLE_RATE.to_string(),
                    "-ac",
                    "1",
                    "-i",
                    "pipe:0",
                ])
                .args(["-c:a", "flac"])
                .arg(&path);
            run(&mut encode, Some(bytes), cancel)?;
            out.push(SpeechChunk {
                path,
                offset: start as f64 / f64::from(SAMPLE_RATE),
                samples: end - start,
                overlap: (cut - start) as f64 / f64::from(SAMPLE_RATE),
            });
            cut = end;
            start = if end < total { end - overlap } else { total };
        }
        Ok(out)
    }
}

/// `samples` 안에서 가장 조용한 [`WINDOW`]의 가운데(번호). 반 창씩 옮겨 가며 잰다.
fn quietest(samples: &[i16]) -> u64 {
    let window = (WINDOW as usize).min(samples.len().max(1));
    let step = (window / 2).max(1);
    let energy = |a: usize| -> u64 {
        samples[a..(a + window).min(samples.len())]
            .iter()
            .map(|s| u64::from(s.unsigned_abs()) * u64::from(s.unsigned_abs()))
            .sum()
    };
    let mut best = (u64::MAX, 0usize);
    let mut a = 0;
    while a + window <= samples.len() {
        let e = energy(a);
        // 같으면 뒤쪽(조각이 길수록 덜 나눈다).
        if e <= best.0 {
            best = (e, a);
        }
        a += step;
    }
    (best.1 + window / 2) as u64
}

fn read_bytes(file: &mut fs::File, from: u64, samples: u64) -> Result<Vec<u8>, String> {
    let mut bytes = vec![0u8; (samples * 2) as usize];
    file.seek(SeekFrom::Start(from * 2)).map_err(|e| e.to_string())?;
    file.read_exact(&mut bytes).map_err(|e| e.to_string())?;
    Ok(bytes)
}

fn read_samples(file: &mut fs::File, from: u64, samples: u64) -> Result<Vec<i16>, String> {
    let bytes = read_bytes(file, from, samples)?;
    Ok(bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| i16::from_le_bytes(*b))
        .collect())
}

/// FFmpeg를 끝까지 돌린다. 긴 원본은 오래 걸리므로 시간 제한 없이 취소로 멈춘다.
fn run(cmd: &mut std::process::Command, input: Option<Vec<u8>>, cancel: &AtomicBool) -> Result<(), String> {
    let limits = Limits {
        timeout: Duration::MAX,
        max_stdout: 64 * 1024,
        cancel,
    };
    let result = match input {
        Some(input) => run_limited_input(cmd, input, limits),
        None => run_limited(cmd, limits),
    };
    match result {
        Ok(done) if done.status.success() => Ok(()),
        Ok(done) => Err(done.stderr.trim().to_string()),
        Err(RunError::Cancelled) => Err("cancelled".into()),
        Err(RunError::Spawn(e)) => Err(e.to_string()),
        Err(RunError::TimedOut) => Err("timed out".into()),
        Err(RunError::OutputTooLarge) => Err("ffmpeg wrote too much output".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cut_falls_in_the_quietest_window() {
        let mut samples = vec![8000i16; 48_000];
        // 1.2–1.5초가 조용하다.
        for s in &mut samples[19_200..24_000] {
            *s = 3;
        }
        let at = quietest(&samples);
        assert!((19_200..24_000).contains(&at), "{at}");
    }
}
