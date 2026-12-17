//! 쇼츠 후보: 긴 원본에서 짧게 잘라 낼 만한 구간을 AI 없이 내 컴퓨터에서 찾는다.
//!
//! 1. [`signals`]: FFmpeg를 두 번 돌려 신호를 읽는다. 그림은 0.5초마다 한 장을 작게 줄여 장면 변화량(앞 장과의
//!    차이, 0…1)과 밝기(YAVG)를, 소리는 0.5초마다 RMS 크기(dB)를 잰다.
//! 2. [`pick`]: 초마다 "볼거리" 점수를 매긴다. 장면 전환이 잦고, 움직임이 많고, 소리가 갑자기 커지거나 큰 곳이
//!    높다. 검은 화면, 멈춘 화면, 조용한 곳은 0점이다. 그 점수의 평균이 높은 15~60초 창을 겹치지 않게 고르고, 끝을
//!    가까운 장면 전환에 맞춘다.
//! 3. [`still_jpeg`]: AI로 다시 고를 때 AI에게 보일 작은 그림을 꺼낸다.
//!
//! 점수는 그 원본 안에서의 상대값이다(가장 좋은 후보가 100).

use std::ffi::OsString;
use std::io::{BufRead, BufReader};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use katarina_core::{MediaInfo, TICKS_PER_SECOND};

use crate::process::{Limits, RunError, command, drain_stderr, run_limited};
use crate::tools::FfmpegTools;

/// 신호를 읽는 간격(초).
const STEP: f64 = 0.5;
/// 이 이상 바뀌면 장면 전환이다.
const CUT: f32 = 0.3;
/// 장면 전환 뒤 이 시간(초) 안의 큰 변화는 같은 전환으로 본다(번쩍임, 빠르게 바뀌는 첫 순간).
const MIN_SCENE: f64 = 1.0;
/// 평균 밝기(8비트 YAVG, 검정 16)가 이보다 어두우면 검은 화면이다.
const DARK_LUMA: f32 = 28.0;
/// 이보다 덜 바뀌는 장이 [`STILL_RUN`]초 이어지면 멈춘 화면이다.
const STILL_CHANGE: f32 = 0.003;
const STILL_RUN: f64 = 3.0;
/// 이보다 조용한 소리가 [`QUIET_RUN`]초 이어지면 조용한 곳이다.
const QUIET_DB: f32 = -45.0;
const QUIET_RUN: f64 = 2.0;
/// 소리 크기를 0…1로 볼 때의 범위(dB).
const LOUD_RANGE: (f32, f32) = (-45.0, -12.0);
/// 이만큼(dB) 갑자기 커지면 가장 높게 친다.
const FULL_JUMP_DB: f32 = 10.0;
/// 한 후보 안에서 쓸 수 없는 초(검은·멈춘 화면, 조용한 곳)가 이 비율을 넘으면 버린다.
const MAX_DEAD: f64 = 0.2;
/// 고른 후보 사이의 최소 간격(초). 끝을 장면 전환에 맞춰 2초까지 옮겨도 겹치지 않게 한다.
const GAP: usize = 5;
/// 끝을 장면 전환에 맞출 때 옮길 수 있는 거리(초).
const SNAP: f64 = 2.0;

/// 그림 신호 한 장.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VideoSample {
    /// 원본 처음부터의 초.
    pub t: f64,
    /// 앞 장과의 차이(0…1). 첫 장은 0.
    pub change: f32,
    /// 평균 밝기(8비트).
    pub luma: f32,
}

/// 소리 신호 한 칸([`STEP`]초).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AudioSample {
    pub t: f64,
    /// RMS 크기(dBFS). 소리가 전혀 없으면 −90.
    pub db: f32,
}

/// 원본 하나의 신호.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Signals {
    /// 원본 길이(초).
    pub duration: f64,
    pub video: Vec<VideoSample>,
    /// 소리 스트림이 없으면 `None`.
    pub audio: Option<Vec<AudioSample>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SignalError {
    Cancelled,
    /// 영상 스트림이 없다.
    NoVideo,
    /// FFmpeg가 실패했거나 그림을 하나도 읽지 못했다(FFmpeg가 남긴 마지막 말).
    Failed(String),
}

/// 원본의 신호를 읽는다. `progress`는 0…1을 받는다(그림이 대부분이라 그림을 다 읽으면 0.9).
pub fn signals(
    tools: &FfmpegTools,
    info: &MediaInfo,
    cancel: &AtomicBool,
    progress: &dyn Fn(f64),
) -> Result<Signals, SignalError> {
    let video_stream = info.video.as_ref().ok_or(SignalError::NoVideo)?.index;
    let duration = info.duration().0 as f64 / TICKS_PER_SECOND as f64;
    let input = |args: &mut Vec<OsString>| {
        args.extend(["-hide_banner", "-nostats", "-protocol_whitelist", "file", "-i"].map(OsString::from));
        args.push(info.path.clone().into_os_string());
    };

    let mut args = Vec::new();
    input(&mut args);
    args.extend(
        [
            "-map",
            &format!("0:{video_stream}"),
            "-an",
            "-sn",
            "-dn",
            "-vf",
            "fps=2,scale=160:-2:flags=area,format=yuv420p,signalstats,select='gte(scene,0)',metadata=mode=print:file=-",
            "-f",
            "null",
            "-",
        ]
        .map(OsString::from),
    );
    let mut video = Vec::new();
    let mut sample: Option<VideoSample> = None;
    run_lines(tools, args, cancel, |line| {
        if let Some(t) = pts_time(line) {
            video.extend(sample.take());
            sample = Some(VideoSample {
                t,
                change: 0.0,
                luma: 0.0,
            });
            if duration > 0.0 {
                progress((t / duration).clamp(0.0, 1.0) * 0.9);
            }
        } else if let Some(s) = sample.as_mut() {
            if let Some(v) = value(line, "lavfi.scene_score=") {
                s.change = v;
            } else if let Some(v) = value(line, "lavfi.signalstats.YAVG=") {
                s.luma = v;
            }
        }
    })?;
    video.extend(sample);
    if video.is_empty() {
        return Err(SignalError::Failed("no frames were read".into()));
    }

    let audio = match &info.audio {
        None => None,
        Some(stream) => {
            let mut args = Vec::new();
            input(&mut args);
            args.extend(
                [
                    "-map",
                    &format!("0:{}", stream.index),
                    "-vn",
                    "-sn",
                    "-dn",
                    "-af",
                    "aresample=16000,asetnsamples=n=8000:p=0,\
                     astats=metadata=1:reset=1:measure_perchannel=none:measure_overall=RMS_level,\
                     ametadata=mode=print:file=-",
                    "-f",
                    "null",
                    "-",
                ]
                .map(OsString::from),
            );
            let mut audio = Vec::new();
            let mut at = None;
            run_lines(tools, args, cancel, |line| {
                if let Some(t) = pts_time(line) {
                    at = Some(t);
                } else if let (Some(t), Some(rest)) = (at, line.strip_prefix("lavfi.astats.Overall.RMS_level=")) {
                    let db = rest.trim().parse::<f32>().map_or(-90.0, |v| v.max(-90.0));
                    audio.push(AudioSample { t, db });
                    if duration > 0.0 {
                        progress(0.9 + (t / duration).clamp(0.0, 1.0) * 0.1);
                    }
                }
            })?;
            Some(audio)
        }
    };
    progress(1.0);
    Ok(Signals { duration, video, audio })
}

/// FFmpeg를 돌려 표준 출력을 한 줄씩 넘긴다. 취소되면 FFmpeg를 끝낸다.
fn run_lines(
    tools: &FfmpegTools,
    args: Vec<OsString>,
    cancel: &AtomicBool,
    mut each: impl FnMut(&str),
) -> Result<(), SignalError> {
    let mut cmd = command(&tools.ffmpeg);
    cmd.args(args).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(|e| SignalError::Failed(e.to_string()))?;
    let stderr = child.stderr.take().map(drain_stderr);
    let stdout = child.stdout.take().expect("stdout is piped");
    for line in BufReader::new(stdout).lines() {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        match line {
            Ok(line) => each(&line),
            Err(_) => break,
        }
    }
    if cancel.load(Ordering::Relaxed) {
        let _ = child.kill();
    }
    let status = child.wait().map_err(|e| SignalError::Failed(e.to_string()))?;
    let tail = stderr.and_then(|h| h.join().ok()).unwrap_or_default();
    if cancel.load(Ordering::Relaxed) {
        return Err(SignalError::Cancelled);
    }
    if !status.success() {
        return Err(SignalError::Failed(tail));
    }
    Ok(())
}

/// `frame:12   pts:6     pts_time:6`의 `pts_time`.
fn pts_time(line: &str) -> Option<f64> {
    let rest = line.strip_prefix("frame:")?;
    rest.split_once("pts_time:")?.1.trim().parse().ok()
}

fn value(line: &str, key: &str) -> Option<f32> {
    line.strip_prefix(key)?.trim().parse().ok()
}

/// 원본의 `at`초(원본 처음부터) 한 장을 긴 변이 `long_side` 이하인 JPEG로 꺼낸다(AI에게 보일 작은 그림).
/// 타임라인 썸네일([`crate::overview::thumbnail`])은 RGBA라 JPEG는 FFmpeg가 바로 만든다.
pub fn still_jpeg(
    tools: &FfmpegTools,
    info: &MediaInfo,
    at: f64,
    long_side: u32,
    cancel: &AtomicBool,
) -> Result<Vec<u8>, SignalError> {
    let video_stream = info.video.as_ref().ok_or(SignalError::NoVideo)?.index;
    let side = long_side.max(16);
    let mut cmd = command(&tools.ffmpeg);
    cmd.args(["-hide_banner", "-loglevel", "error", "-nostdin", "-ss"])
        .arg(format!("{:.3}", at.max(0.0)))
        .args(["-protocol_whitelist", "file", "-i"])
        .arg(&info.path)
        .args(["-map", &format!("0:{video_stream}"), "-an", "-sn", "-dn", "-frames:v", "1", "-vf"])
        .arg(format!(
            "scale='min({side},iw)':'min({side},ih)':force_original_aspect_ratio=decrease:force_divisible_by=2:flags=area,format=yuvj420p"
        ))
        .args(["-c:v", "mjpeg", "-q:v", "5", "-f", "image2pipe", "pipe:1"]);
    let limits = Limits {
        timeout: Duration::from_secs(60),
        max_stdout: 8 << 20,
        cancel,
    };
    let out = run_limited(&mut cmd, limits).map_err(|e| match e {
        RunError::Cancelled => SignalError::Cancelled,
        RunError::Spawn(e) => SignalError::Failed(e.to_string()),
        RunError::TimedOut => SignalError::Failed("ffmpeg timed out".into()),
        RunError::OutputTooLarge => SignalError::Failed("the picture is too large".into()),
    })?;
    if !out.status.success() {
        return Err(SignalError::Failed(out.stderr));
    }
    // JPEG는 FF D8로 시작한다. 원본 끝을 지나면 FFmpeg는 아무것도 쓰지 않고 성공한다.
    if !out.stdout.starts_with(&[0xFF, 0xD8]) {
        return Err(SignalError::Failed("no picture at that time".into()));
    }
    Ok(out.stdout)
}

/// 후보를 고르는 방법.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PickOptions {
    /// 후보 길이의 범위(초).
    pub min_len: u32,
    pub max_len: u32,
    /// 이 길이에 가까울수록 조금 더 친다.
    pub target_len: u32,
    /// 많아야 이만큼 고른다.
    pub count: usize,
}

impl Default for PickOptions {
    fn default() -> Self {
        Self {
            min_len: 15,
            max_len: 60,
            target_len: 30,
            count: 10,
        }
    }
}

/// 후보를 고른 까닭.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    /// 장면 전환이 이만큼 있다.
    Cuts(u32),
    /// 화면이 많이 움직인다.
    Motion,
    /// 소리가 갑자기 이만큼(dB) 커진다.
    LoudnessJump(u32),
    /// 소리가 크다.
    Loud,
    /// 다른 곳보다 화면 변화가 많다(위의 어느 것도 뚜렷하지 않을 때).
    Active,
}

/// 쇼츠 후보 하나.
#[derive(Clone, Debug, PartialEq)]
pub struct Candidate {
    /// 원본 처음부터의 초.
    pub start: f64,
    pub end: f64,
    /// 0…100, 이 원본에서 가장 좋은 후보가 100.
    pub score: u8,
    pub reasons: Vec<Reason>,
}

impl Candidate {
    pub fn len(&self) -> f64 {
        self.end - self.start
    }
}

/// 초마다 본 신호.
struct Seconds {
    cuts: Vec<u32>,
    /// 0…1.
    interest: Vec<f64>,
    /// 검은·멈춘 화면이거나 조용한 곳.
    dead: Vec<bool>,
    motion: Vec<f64>,
    loud: Option<Vec<f64>>,
    jump: Option<Vec<f32>>,
    /// 장면이 바뀌는 시각들(초).
    cut_times: Vec<f64>,
}

/// 신호에서 후보를 고른다. 점수가 높은 것부터.
pub fn pick(signals: &Signals, options: &PickOptions) -> Vec<Candidate> {
    let n = signals.duration.ceil().max(0.0) as usize;
    if n == 0 || signals.video.is_empty() || options.count == 0 {
        return Vec::new();
    }
    let sec = seconds(signals, n);
    let min_len = (options.min_len.max(1) as usize).min(n);
    let max_len = (options.max_len as usize).clamp(min_len, n);
    let target = options.target_len as f64;

    let prefix = |values: &mut dyn Iterator<Item = f64>| {
        let mut sums = vec![0.0];
        for v in values {
            sums.push(sums.last().unwrap() + v);
        }
        sums
    };
    let interest = prefix(&mut sec.interest.iter().copied());
    let dead = prefix(&mut sec.dead.iter().map(|d| f64::from(u8::from(*d))));

    // 길이는 5초 단위(가장 짧은 것과 가장 긴 것은 꼭 넣는다).
    let mut lengths: Vec<usize> = (min_len..=max_len).step_by(5).collect();
    if lengths.last() != Some(&max_len) {
        lengths.push(max_len);
    }
    let spread = (max_len - min_len).max(1) as f64;
    let mut windows = Vec::new();
    for &len in &lengths {
        let fit = 1.0 - 0.2 * (len as f64 - target).abs() / spread;
        for start in 0..=n - len {
            let end = start + len;
            if (dead[end] - dead[start]) / len as f64 > MAX_DEAD {
                continue;
            }
            let mean = (interest[end] - interest[start]) / len as f64;
            if mean > 0.0 {
                windows.push((mean * fit, start, end));
            }
        }
    }
    windows.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));

    let mut chosen: Vec<(f64, usize, usize)> = Vec::new();
    for w in windows {
        if chosen.len() == options.count {
            break;
        }
        if chosen.iter().all(|c| w.2 + GAP <= c.1 || c.2 + GAP <= w.1) {
            chosen.push(w);
        }
    }
    let best = chosen.first().map_or(1.0, |c| c.0);
    chosen
        .into_iter()
        .map(|(score, start, end)| {
            let (s, e) = snap(&sec.cut_times, start as f64, end as f64, signals.duration);
            Candidate {
                start: s,
                end: e,
                score: (100.0 * score / best).round().clamp(0.0, 100.0) as u8,
                reasons: reasons(&sec, start, end),
            }
        })
        .collect()
}

/// 신호를 초 단위로 모은다.
fn seconds(signals: &Signals, n: usize) -> Seconds {
    let at = |t: f64| (t.max(0.0) as usize).min(n - 1);

    // 그림.
    let mut cuts = vec![0u32; n];
    let mut motion_sum = vec![0.0; n];
    let mut moving = vec![0u32; n];
    let mut luma_sum = vec![0.0; n];
    let mut count = vec![0u32; n];
    let mut cut_times = Vec::new();
    for (i, s) in signals.video.iter().enumerate() {
        let k = at(s.t);
        if s.change >= CUT {
            if i > 0 && cut_times.last().is_none_or(|&last| s.t - last >= MIN_SCENE) {
                cuts[k] += 1;
                cut_times.push(s.t);
            }
        } else {
            // 움직임은 장면 안의 변화다. 장면 전환은 위에서 따로 센다.
            motion_sum[k] += f64::from(s.change);
            moving[k] += 1;
        }
        luma_sum[k] += f64::from(s.luma);
        count[k] += 1;
    }
    let still = runs(
        signals.video.iter().skip(1).map(|s| (s.t, s.change < STILL_CHANGE)),
        STILL_RUN,
        n,
    );
    let mut dead = vec![false; n];
    let mut motion = vec![0.0; n];
    for k in 0..n {
        if moving[k] > 0 {
            motion[k] = motion_sum[k] / f64::from(moving[k]);
        }
        if count[k] > 0 {
            dead[k] |= luma_sum[k] / f64::from(count[k]) < f64::from(DARK_LUMA);
        }
        dead[k] |= still[k];
    }

    // 소리.
    let (loud, jump) = match &signals.audio {
        None => (None, None),
        Some(audio) => {
            let mut sum = vec![0.0f64; n];
            let mut count = vec![0u32; n];
            for s in audio {
                let k = at(s.t);
                sum[k] += f64::from(s.db);
                count[k] += 1;
            }
            let db: Vec<f32> = (0..n)
                .map(|k| {
                    if count[k] > 0 {
                        (sum[k] / f64::from(count[k])) as f32
                    } else {
                        -90.0
                    }
                })
                .collect();
            let quiet = runs(audio.iter().map(|s| (s.t, s.db < QUIET_DB)), QUIET_RUN, n);
            for k in 0..n {
                dead[k] |= quiet[k];
            }
            let loud: Vec<f64> = db
                .iter()
                .map(|&d| f64::from(((d - LOUD_RANGE.0) / (LOUD_RANGE.1 - LOUD_RANGE.0)).clamp(0.0, 1.0)))
                .collect();
            // 앞 5초의 평균보다 얼마나 커졌나. 조용하던 곳에서 갑자기 커지는 순간을 본다: 커진 뒤 몇 초 동안은
            // 앞 평균에 조용하던 때가 남아 있으므로 가장 크게 커진 초 하나만 친다.
            let rise: Vec<f32> = (0..n)
                .map(|k| {
                    let before = &db[k.saturating_sub(5)..k];
                    if before.is_empty() || db[k] < QUIET_DB {
                        return 0.0;
                    }
                    (db[k] - before.iter().sum::<f32>() / before.len() as f32).max(0.0)
                })
                .collect();
            let jump: Vec<f32> = (0..n)
                .map(|k| {
                    let peak = (k == 0 || rise[k] > rise[k - 1]) && rise.get(k + 1).is_none_or(|&next| rise[k] >= next);
                    if peak { rise[k] } else { 0.0 }
                })
                .collect();
            (Some(loud), Some(jump))
        }
    };

    // 장면 전환은 둘레 5초에 퍼뜨린다(한 번의 전환이 그 앞뒤도 살린다).
    let density: Vec<f64> = (0..n)
        .map(|k| f64::from(cuts[k.saturating_sub(2)..(k + 3).min(n)].iter().sum::<u32>()))
        .collect();
    let norm_cut = normalizer(&density, &dead);
    let norm_motion = normalizer(&motion, &dead);
    let interest = (0..n)
        .map(|k| {
            if dead[k] {
                return 0.0;
            }
            let picture = (norm_cut(density[k]), norm_motion(motion[k]));
            match (&loud, &jump) {
                (Some(loud), Some(jump)) => {
                    let jump = f64::from((jump[k] / FULL_JUMP_DB).min(1.0));
                    0.3 * picture.0 + 0.3 * picture.1 + 0.25 * jump + 0.15 * loud[k]
                }
                _ => 0.45 * picture.0 + 0.55 * picture.1,
            }
        })
        .collect();
    Seconds {
        cuts,
        interest,
        dead,
        motion: motion.iter().map(|&m| norm_motion(m)).collect(),
        loud,
        jump,
        cut_times,
    }
}

/// `(시각, 조건)`이 `least`초 넘게 이어진 곳(조건이 처음 맞은 시각부터 처음 어긋난 시각까지)을 초마다 표시한다(그
/// 초의 절반 넘게 덮이면).
fn runs(samples: impl Iterator<Item = (f64, bool)>, least: f64, n: usize) -> Vec<bool> {
    let mut covered = vec![0.0f64; n];
    let mut mark = |from: f64, to: f64| {
        if to - from < least {
            return;
        }
        let first = (from.max(0.0) as usize).min(n);
        let last = (to.ceil().max(0.0) as usize).min(n);
        for (k, c) in covered.iter_mut().enumerate().take(last).skip(first) {
            *c += (to.min(k as f64 + 1.0) - from.max(k as f64)).max(0.0);
        }
    };
    let mut open: Option<f64> = None;
    let mut last = 0.0;
    for (t, on) in samples {
        match (on, open) {
            (true, None) => open = Some(t),
            (false, Some(from)) => {
                mark(from, t);
                open = None;
            }
            _ => {}
        }
        last = t;
    }
    if let Some(from) = open {
        mark(from, last + STEP);
    }
    covered.into_iter().map(|c| c > 0.5).collect()
}

/// 쓸 수 있는 초들의 90번째 백분위수를 1로 보는 0…1 척도.
fn normalizer(values: &[f64], dead: &[bool]) -> impl Fn(f64) -> f64 + use<> {
    let mut live: Vec<f64> = values.iter().zip(dead).filter(|(_, d)| !**d).map(|(v, _)| *v).collect();
    live.sort_by(f64::total_cmp);
    let top = live
        .get((live.len() * 9 / 10).min(live.len().saturating_sub(1)))
        .copied()
        .unwrap_or(0.0);
    move |v| if top <= 0.0 { 0.0 } else { (v / top).min(1.0) }
}

/// 시작은 조금 앞뒤의 마지막 장면 전환에, 끝은 조금 앞뒤의 첫 장면 전환(다음 장면이 시작하기 직전)에 맞춘다.
fn snap(cut_times: &[f64], start: f64, end: f64, duration: f64) -> (f64, f64) {
    let s = cut_times
        .iter()
        .rev()
        .find(|&&t| t >= start - SNAP && t <= start + SNAP / 2.0)
        .copied()
        .unwrap_or(start);
    let e = cut_times
        .iter()
        .find(|&&t| t >= end - SNAP / 2.0 && t <= end + SNAP)
        .copied()
        .unwrap_or(end);
    (s.max(0.0), e.min(duration).max(s))
}

fn reasons(sec: &Seconds, start: usize, end: usize) -> Vec<Reason> {
    let len = (end - start) as f64;
    let mut out = Vec::new();
    let cuts: u32 = sec.cuts[start..end].iter().sum();
    if cuts >= 3 {
        out.push(Reason::Cuts(cuts));
    }
    if sec.motion[start..end].iter().sum::<f64>() / len >= 0.5 {
        out.push(Reason::Motion);
    }
    if let Some(jump) = &sec.jump {
        let most = jump[start..end].iter().copied().fold(0.0f32, f32::max);
        if most >= 6.0 {
            out.push(Reason::LoudnessJump(most.round() as u32));
        }
    }
    if let Some(loud) = &sec.loud
        && loud[start..end].iter().sum::<f64>() / len >= 0.6
    {
        out.push(Reason::Loud);
    }
    if out.is_empty() {
        out.push(Reason::Active);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `duration`초짜리 신호: `busy` 구간은 2초마다 장면 전환에 움직임이 있고 소리가 크다. 나머지는 거의 그대로에
    /// 조용하다.
    fn synthetic(duration: f64, busy: &[(f64, f64)]) -> Signals {
        let inside = |t: f64| busy.iter().any(|&(a, b)| t >= a && t < b);
        let steps = (duration / STEP) as usize;
        let video = (0..steps)
            .map(|i| {
                let t = i as f64 * STEP;
                let change = match (inside(t), i % 4 == 0) {
                    (true, true) => 0.6,
                    (true, false) => 0.12,
                    (false, _) => 0.01,
                };
                VideoSample { t, change, luma: 110.0 }
            })
            .collect();
        let audio = (0..steps)
            .map(|i| {
                let t = i as f64 * STEP;
                AudioSample {
                    t,
                    db: if inside(t) { -16.0 } else { -38.0 },
                }
            })
            .collect();
        Signals {
            duration,
            video,
            audio: Some(audio),
        }
    }

    #[test]
    fn the_busy_part_is_picked_first_with_its_reasons() {
        let s = synthetic(300.0, &[(120.0, 150.0)]);
        let picked = pick(&s, &PickOptions::default());
        let first = &picked[0];
        assert_eq!(first.score, 100);
        assert!(
            first.start >= 116.0 && first.end <= 154.0,
            "the best candidate lies on the busy part: {first:?}"
        );
        assert!(first.len() >= 15.0 && first.len() <= 60.0);
        assert!(first.reasons.contains(&Reason::Motion), "{:?}", first.reasons);
        assert!(first.reasons.iter().any(|r| matches!(r, Reason::Cuts(n) if *n >= 10)));
        assert!(
            first
                .reasons
                .iter()
                .any(|r| matches!(r, Reason::LoudnessJump(db) if *db >= 15))
        );
        assert!(first.reasons.contains(&Reason::Loud));
        // 점수가 높은 것부터, 서로 겹치지 않는다.
        for pair in picked.windows(2) {
            assert!(pair[0].score >= pair[1].score);
        }
        for (i, a) in picked.iter().enumerate() {
            for b in &picked[i + 1..] {
                assert!(a.end <= b.start || b.end <= a.start, "{a:?} overlaps {b:?}");
            }
        }
        assert!(picked.len() <= 10);
    }

    #[test]
    fn two_busy_parts_make_the_two_best_candidates() {
        let s = synthetic(600.0, &[(60.0, 90.0), (400.0, 440.0)]);
        let picked = pick(&s, &PickOptions::default());
        let mut best: Vec<f64> = picked[..2].iter().map(|c| c.start).collect();
        best.sort_by(f64::total_cmp);
        assert!((50.0..=90.0).contains(&best[0]), "{picked:?}");
        assert!((390.0..=440.0).contains(&best[1]), "{picked:?}");
    }

    #[test]
    fn black_frozen_and_silent_parts_are_never_picked() {
        // 처음 40초는 바쁘지만 검다. 뒤의 바쁜 곳만 후보가 된다.
        let mut s = synthetic(200.0, &[(0.0, 40.0), (100.0, 130.0)]);
        for v in s.video.iter_mut().filter(|v| v.t < 40.0) {
            v.luma = 16.0;
        }
        let picked = pick(&s, &PickOptions::default());
        assert!(picked[0].start >= 90.0, "{picked:?}");
        for c in &picked {
            let dark = (c.end.min(40.0) - c.start).max(0.0);
            assert!(dark <= 0.2 * c.len() + SNAP, "{c:?}");
        }

        // 멈춘 화면(차이 0)도 빼고, 조용한 곳(−60dB)도 뺀다.
        let mut s = synthetic(120.0, &[(60.0, 90.0)]);
        for v in s.video.iter_mut() {
            if v.t < 60.0 {
                v.change = 0.0;
            }
        }
        let seconds = seconds(&s, 120);
        assert!(seconds.dead[10] && seconds.dead[50] && !seconds.dead[70]);
        let mut s = synthetic(120.0, &[]);
        for a in s.audio.as_mut().unwrap() {
            a.db = -60.0;
        }
        assert!(pick(&s, &PickOptions::default()).is_empty(), "nothing but silence");
    }

    #[test]
    fn a_video_without_sound_is_judged_by_the_picture() {
        let mut s = synthetic(200.0, &[(150.0, 180.0)]);
        s.audio = None;
        let picked = pick(&s, &PickOptions::default());
        assert!(picked[0].start >= 140.0, "{picked:?}");
        assert!(
            !picked[0]
                .reasons
                .iter()
                .any(|r| matches!(r, Reason::Loud | Reason::LoudnessJump(_)))
        );
    }

    #[test]
    fn short_videos_and_options_are_respected() {
        // 원본이 가장 짧은 길이보다 짧으면 원본 전체가 후보다.
        let s = synthetic(10.0, &[(0.0, 10.0)]);
        let picked = pick(&s, &PickOptions::default());
        assert_eq!(picked.len(), 1);
        assert!(picked[0].start <= 0.5 && picked[0].end >= 9.5, "{picked:?}");

        let s = synthetic(600.0, &[(100.0, 400.0)]);
        let options = PickOptions {
            min_len: 20,
            max_len: 30,
            target_len: 25,
            count: 3,
        };
        let picked = pick(&s, &options);
        assert_eq!(picked.len(), 3);
        for c in &picked {
            assert!(c.len() >= 20.0 - 2.0 * SNAP && c.len() <= 30.0 + 2.0 * SNAP, "{c:?}");
        }
        assert!(pick(&Signals::default(), &options).is_empty());
    }

    #[test]
    fn a_second_big_change_right_after_a_cut_is_the_same_cut() {
        let mut s = synthetic(60.0, &[]);
        for v in s.video.iter_mut() {
            if v.t == 20.0 || v.t == 20.5 || v.t == 22.0 {
                v.change = 0.8;
            }
        }
        let sec = seconds(&s, 60);
        assert_eq!(sec.cut_times, vec![20.0, 22.0]);
        assert_eq!(sec.cuts[20] + sec.cuts[21] + sec.cuts[22], 2);
    }

    #[test]
    fn ends_snap_to_nearby_scene_cuts() {
        assert_eq!(snap(&[9.0, 30.5, 41.0], 10.0, 30.0, 100.0), (9.0, 30.5));
        assert_eq!(snap(&[5.0, 50.0], 10.0, 30.0, 100.0), (10.0, 30.0), "too far to move");
        assert_eq!(snap(&[], 0.0, 12.0, 11.0), (0.0, 11.0), "never past the end");
    }

    #[test]
    fn ffmpeg_metadata_lines_are_read() {
        assert_eq!(pts_time("frame:12   pts:6       pts_time:6"), Some(6.0));
        assert_eq!(pts_time("frame:3    pts:24000   pts_time:1.5"), Some(1.5));
        assert_eq!(pts_time("lavfi.scene_score=0.1"), None);
        assert_eq!(value("lavfi.scene_score=0.412000", "lavfi.scene_score="), Some(0.412));
        assert_eq!(value("lavfi.signalstats.YAVG=16.5", "lavfi.scene_score="), None);
    }
}
