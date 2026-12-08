//! 클립이 쓰는 원본 구간의 샘플 피크: 클립 ▸ 오디오 옵션 ▸ 오디오 게인의 "피크 진폭"과 정규화가 쓴다
//! (FilmCraft `crates/engine/src/mixer.rs`의 `clip_peaks`).
//!
//! 원본 구간을 시퀀스 샘플 레이트로 바꿔 모든 채널에서 가장 큰 크기를 FFmpeg `astats`로 잰다. 채널
//! 고르기·5.1 접기·효과·볼륨·패너는 보지 않는다(FilmCraft와 같다). 소리가 전혀 없으면 −180dB(1e-9)다.
//! 레이트를 바꾸면 급한 계단에서 리샘플러가 조금 넘칠 수 있다(44.1→48kHz에서 +0.43dB까지, FilmCraft도
//! 시퀀스 레이트로 읽는다).

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use katarina_core::{TICKS_PER_SECOND, Tick};

use crate::process::{Limits, command, run_limited};
use crate::tools::FfmpegTools;

/// 아무 소리도 없을 때의 피크(dB).
pub const SILENT_PEAK_DB: f64 = -180.0;

/// 잴 원본 구간. 같은 구간은 같은 값이라 캐시의 열쇠로 쓴다.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct PeakRange {
    pub path: PathBuf,
    /// 컨테이너 안의 오디오 스트림 번호.
    pub stream: u32,
    pub start: Tick,
    pub length: Tick,
    /// 시퀀스 샘플 레이트.
    pub sample_rate: u32,
}

/// 틱을 초(소수 아홉 자리 문자열)로.
fn seconds(t: Tick) -> String {
    let nanos = i128::from(t.0.max(0)) * 1_000_000_000 / i128::from(TICKS_PER_SECOND);
    format!("{}.{:09}", nanos / 1_000_000_000, nanos % 1_000_000_000)
}

/// 구간의 샘플 피크(dBFS). 재지 못하면(파일이 없거나 FFmpeg가 실패) `None`.
pub fn source_peak(tools: &FfmpegTools, range: &PeakRange, cancel: &AtomicBool) -> Option<f64> {
    let mut cmd = command(&tools.ffmpeg);
    cmd.args(["-hide_banner", "-nostats", "-loglevel", "info", "-ss"])
        .arg(seconds(range.start))
        .arg("-t")
        .arg(seconds(Tick(range.length.0.max(1))))
        .args(["-protocol_whitelist", "file", "-i"])
        .arg(&range.path)
        .args(["-map", &format!("0:{}", range.stream), "-af"])
        .arg(format!(
            "aresample={},astats=measure_perchannel=none:measure_overall=Peak_level",
            range.sample_rate
        ))
        .args(["-f", "null", "-"]);
    let limits = Limits {
        timeout: Duration::from_secs(600),
        max_stdout: 1 << 16,
        cancel,
    };
    let captured = run_limited(&mut cmd, limits).ok()?;
    if !captured.status.success() {
        log::warn!(
            "could not measure the peak of {}: {}",
            range.path.display(),
            captured.stderr
        );
        return None;
    }
    parse_peak(&captured.stderr)
}

/// `astats`가 남긴 마지막 "Peak level dB: X"를 읽는다(`-inf`는 무음).
fn parse_peak(log: &str) -> Option<f64> {
    let value = log.lines().rev().find_map(|l| l.split_once("Peak level dB:"))?.1.trim();
    if value.contains("inf") {
        return Some(SILENT_PEAK_DB);
    }
    value.parse::<f64>().ok().map(|v| v.max(SILENT_PEAK_DB))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_last_overall_peak_is_read() {
        let log = "[Parsed_astats_1 @ 0x1] Overall\n[Parsed_astats_1 @ 0x1] Peak level dB: -18.061800\n";
        assert_eq!(parse_peak(log), Some(-18.0618));
        assert_eq!(parse_peak("[x] Peak level dB: -inf\n"), Some(SILENT_PEAK_DB));
        assert_eq!(parse_peak("nothing"), None);
        assert_eq!(seconds(Tick(TICKS_PER_SECOND as i64 / 4)), "0.250000000");
    }
}
