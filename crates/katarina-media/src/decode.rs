//! 미리보기용 FFmpeg 디코딩 명령과 출력 읽기. 기본 사운드의 분석(계획의 소리를 끝까지 읽어 음량과 포락선을 재는 것)도
//! 여기 있다.

use std::io::{self, Read};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};

use katarina_core::essential::{DuckProbe, Envelope};
use katarina_core::{Effects, FrameRate, MediaAsset, RenderPlan, Segment, SeqFrame, SrcFrame, VideoStreamInfo};

use crate::drawn::Drawn;
use crate::graph::{self, GLOBAL_ARGS};
use crate::hdr;
use crate::loudness::Loudness;
use crate::process::{command, drain_stderr};
use crate::tools::FfmpegTools;

/// 미리보기 프레임 한 장(RGBA, 행 순서대로).
#[derive(Clone, PartialEq, Eq)]
pub struct VideoFrame {
    /// 이 프레임이 놓이는 시퀀스 위치.
    pub seq_frame: SeqFrame,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl std::fmt::Debug for VideoFrame {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "VideoFrame(seq {}, {}x{})",
            self.seq_frame.0, self.width, self.height
        )
    }
}

/// 원본 비율을 유지하며 `max` 안에 들어가는 미리보기 크기. 확대하지 않고 짝수로 맞춘다.
pub fn preview_size(width: u32, height: u32, max: (u32, u32)) -> (u32, u32) {
    let (w, h) = (u64::from(width.max(2)), u64::from(height.max(2)));
    let (max_w, max_h) = (u64::from(max.0.max(2)), u64::from(max.1.max(2)));
    // 배율 = min(1, max_w / w, max_h / h)를 분수 num/den으로 고른다.
    let (num, den) = if w <= max_w && h <= max_h {
        (1, 1)
    } else if max_w * h <= max_h * w {
        (max_w, w)
    } else {
        (max_h, h)
    };
    let even = |v: u64| (((v * num + den / 2) / den).max(2) & !1) as u32;
    (even(w), even(h))
}

/// `group`의 프레임을 `size` 크기의 RGBA로 표준 출력에 쓰는 명령. 원본은 `size` 안에
/// 비율을 지켜 맞추고 남는 곳은 검게 채운다. `group`은 한 원본에서 순서대로 놓인 구간이다
/// (간격 구간의 검은 프레임은 부르는 쪽이 만든다).
pub fn video_command(
    tools: &FfmpegTools,
    plan: &RenderPlan,
    group: &[Segment],
    size: (u32, u32),
) -> Result<Command, String> {
    // 클립의 장들을 분석하는 효과가 있으면 먼저 분석해 둔다(처음 한 번).
    crate::analysis::prepare(tools, plan);
    frames_of(tools, plan, group, size)
}

/// [`video_command`]와 같은 명령. 다만 장마다 그려 두는 그림([`crate::drawn`]: 글자 효과의 시간, 라이트 릭, 움직이는
/// 그래픽·마스크)은 처음 읽는 것만 그려 둔다: 명령이 낸 장을 받기 전마다 [`Drawn::before`]를 불러야 한다.
pub fn preview_command(
    tools: &FfmpegTools,
    plan: &RenderPlan,
    group: &[Segment],
    size: (u32, u32),
) -> Result<(Command, Drawn), String> {
    crate::analysis::prepare(tools, plan);
    let lead = crate::drawn::lead(size.0 as usize * size.1 as usize * 4);
    let span = group.iter().map(Segment::frames).sum();
    let (command, drawn) = crate::drawn::collect(lead, span, || frames_of(tools, plan, group, size));
    Ok((command?, drawn))
}

/// [`video_command`]의 명령.
fn frames_of(tools: &FfmpegTools, plan: &RenderPlan, group: &[Segment], size: (u32, u32)) -> Result<Command, String> {
    // 섞는 구간(교차 디졸브)과 겹쳐 그리는 구간은 원본 여럿을 함께 읽고, 속도가 바뀐 구간은 클립 시간으로 읽는다.
    // 원본이 중첩된 시퀀스면 그 시퀀스를 그려 읽고, 효과가 있으면 그 필터를 건다.
    let nested = |s: &Segment| s.asset.is_some_and(|id| plan.nest(id).is_some());
    if group
        .first()
        .is_some_and(|s| s.mix.is_some() || s.stack.is_some() || s.timing.is_some() || s.fx.is_some() || nested(s))
    {
        let mut g = graph::Graph::default();
        g.video(plan, group, size, "bilinear", 0, usize::MAX, "null", "out");
        let dir = hdr::prepare_plan(plan).map_err(|e| format!("could not write a colour table: {e}"))?;
        return raw_frames(tools, &g.inputs, &g.statements, dir);
    }
    let (asset, video) = group
        .first()
        .and_then(|s| graph::video_source(plan, s))
        .ok_or("no video to decode")?;
    frames_command(tools, asset, video, group, plan.output.frame_rate, size)
}

/// 필터 그래프의 `[out]`을 RGBA 프레임으로 표준 출력에 쓰는 명령.
/// `dir`은 LUT 파일이 있어 FFmpeg를 실행할 폴더다.
fn raw_frames(
    tools: &FfmpegTools,
    inputs: &[std::ffi::OsString],
    statements: &[String],
    dir: Option<std::path::PathBuf>,
) -> Result<Command, String> {
    let mut cmd = command(&tools.ffmpeg);
    cmd.args(GLOBAL_ARGS)
        .args(inputs)
        .args(graph::filter_complex(statements))
        .args(["-map", "[out]"])
        .args([
            "-f",
            "rawvideo",
            "-pix_fmt",
            "rgba",
            "-fps_mode",
            "passthrough",
            "pipe:1",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(dir) = dir {
        cmd.current_dir(dir);
    }
    Ok(cmd)
}

/// 원본 하나의 `frame`(원본 자신의 프레임 격자)을 `size` 크기의 RGBA 한 장으로 쓰는 명령.
/// 타임라인 썸네일에 쓴다.
pub fn source_frame_command(
    tools: &FfmpegTools,
    asset: &MediaAsset,
    frame: i64,
    size: (u32, u32),
) -> Result<Command, String> {
    let asset = &asset.interpreted();
    let video = asset.info.video.as_ref().ok_or("no video to decode")?;
    let segment = Segment {
        asset: Some(asset.id),
        src_in: SrcFrame(frame),
        src_out: SrcFrame(frame + 1),
        seq_start: SeqFrame(0),
        fade: None,
        mix: None,
        effects: Effects::default(),
        stack: None,
        animation: None,
        timing: None,
        fx: None,
        lead: 0,
        remix: None,
    };
    frames_command(tools, asset, video, &[segment], asset.info.frame_rate, size)
}

fn frames_command(
    tools: &FfmpegTools,
    asset: &MediaAsset,
    video: &VideoStreamInfo,
    group: &[Segment],
    rate: FrameRate,
    size: (u32, u32),
) -> Result<Command, String> {
    // 오프라인 원본(오프라인으로 만든 항목)의 화면은 SDR 사진처럼 맞춘다(렌더 계획의 것과 같다).
    let clean = crate::offline::status(asset).map(|_| asset.as_offline());
    let asset = clean.as_ref().unwrap_or(asset);
    let video = clean.as_ref().and_then(|a| a.info.video.as_ref()).unwrap_or(video);
    let seek = graph::video_seek(asset, group[0].src_in.0, rate);
    // 합성 항목은 필터가 그리거나 작업 폴더에 그린 그림을 읽는다.
    let mut drawn = false;
    let (input, mut statements, inputs) = match (crate::offline::status(asset), asset.info.synthetic) {
        // 오프라인 원본은 오프라인 화면을 읽는다.
        (Some(reason), _) => {
            drawn = true;
            let (args, filter) = graph::offline_video(asset, video, reason);
            ("off".to_string(), vec![format!("[0:0]{filter}[off]")], args)
        }
        (None, Some(kind)) => {
            let until = group[group.len() - 1].src_out.0;
            match graph::synthetic_video(kind, video, rate, &seek, until) {
                (Some(args), filter) => {
                    drawn = true;
                    ("syn".to_string(), vec![format!("[0:0]{filter}[syn]")], args)
                }
                (None, filter) => ("syn".to_string(), vec![format!("{filter}[syn]")], Vec::new()),
            }
        }
        (None, None) => (format!("0:{}", video.index), Vec::new(), seek.source_args(&asset.info)),
    };
    let part = graph::video_part(
        &input,
        "g",
        group,
        seek,
        rate,
        &graph::fit(video, size, "bilinear", (&[], None)),
    );
    statements.extend(part.statements);
    statements.push(graph::join(&part.outputs, false, "null", "out"));
    let dir = match drawn {
        true => Some(hdr::lut_dir()),
        false => hdr::prepare([asset]).map_err(|e| format!("could not write the HDR conversion table: {e}"))?,
    };
    raw_frames(tools, &inputs, &statements, dir)
}

/// `from`부터 시퀀스 끝까지 들리는 트랙들을 섞은 소리를 `sample_rate`Hz 스테레오 32비트
/// 실수(리틀 엔디언)로 표준 출력에 쓰는 명령. 들리는 소리가 없으면 `None`.
pub fn audio_command(tools: &FfmpegTools, plan: &RenderPlan, from: SeqFrame, sample_rate: u32) -> Option<Command> {
    let lanes = plan.audio_tail_from(from);
    let mut graph = graph::Graph::default();
    let max_gap = plan.output.frame_rate.units_to_frame(AUDIO_MAX_GAP_MS, 1000);
    let mix = plan.mix_from(from);
    // 장치 레이트로의 변환은 샘플 번호로 자르고 섞은 뒤에만 한다.
    let tail = format!("aformat=sample_rates={}", plan.sample_rate);
    if !graph.audio(plan, &lanes, &mix, max_gap, AUDIO_MAX_INPUTS, &tail, "out") {
        return None;
    }
    let mut cmd = command(&tools.ffmpeg);
    cmd.args(GLOBAL_ARGS)
        .args(&graph.inputs)
        .args(graph::filter_complex(&graph.statements))
        .args(["-map", "[out]"])
        .args(["-ar", &sample_rate.to_string(), "-ac", "2", "-f", "f32le", "pipe:1"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // 리버브의 임펄스 응답 파일은 파일 이름으로 가리킨다(그 폴더에서 실행한다).
    match hdr::prepare_plan(plan) {
        Ok(Some(dir)) => {
            cmd.current_dir(dir);
        }
        Ok(None) => {}
        Err(e) => log::warn!("could not prepare the effect files: {e}"),
    }
    Some(cmd)
}

/// 계획의 소리 전체(처음부터 끝까지)를 `plan.sample_rate`Hz 스테레오 32비트 실수로 읽어 조각마다 `each`에 넘긴다
/// (인터리브, 조각은 늘 왼쪽·오른쪽 쌍으로 끝난다). 기본 사운드의 분석(라우드니스 자동 일치, 더킹)이 쓴다. 들리는
/// 소리가 없으면 아무것도 넘기지 않는다. `cancel`이 켜지면 FFmpeg를 끝내고 `Err`.
pub fn read_audio(
    tools: &FfmpegTools,
    plan: &RenderPlan,
    cancel: &AtomicBool,
    mut each: impl FnMut(&[f32]),
) -> Result<(), String> {
    let Some(mut cmd) = audio_command(tools, plan, SeqFrame(0), plan.sample_rate) else {
        return Ok(());
    };
    let mut child = cmd.spawn().map_err(|e| format!("could not start ffmpeg: {e}"))?;
    let mut stdout = child.stdout.take().expect("stdout is piped");
    let stderr = drain_stderr(child.stderr.take().expect("stderr is piped"));
    let mut buf = vec![0u8; 1 << 16];
    let mut carry: Vec<u8> = Vec::new();
    let mut samples: Vec<f32> = Vec::new();
    let failed = loop {
        if cancel.load(Ordering::Acquire) {
            break Some("cancelled".to_string());
        }
        let n = match stdout.read(&mut buf) {
            Ok(0) => break None,
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => break Some(e.to_string()),
        };
        carry.extend_from_slice(&buf[..n]);
        // 스테레오 한 쌍이 8바이트다.
        let whole = carry.len() / 8 * 8;
        samples.clear();
        samples.extend(carry[..whole].as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)));
        carry.drain(..whole);
        each(&samples);
    };
    if let Some(error) = failed {
        let _ = child.kill();
        let _ = child.wait();
        let _ = stderr.join();
        return Err(error);
    }
    let status = child.wait().map_err(|e| e.to_string())?;
    let log = stderr.join().unwrap_or_default();
    if status.success() { Ok(()) } else { Err(log) }
}

/// 계획 소리 전체의 표본 피크(dBFS, 믹스 페이더 뒤): 시퀀스 ▸ 믹스 트랙 정규화…가 쓴다(FilmCraft와 같다). 들리는
/// 소리가 없으면 −∞.
pub fn mix_peak(tools: &FfmpegTools, plan: &RenderPlan, cancel: &AtomicBool) -> Result<f64, String> {
    let mut peak = 0f32;
    read_audio(tools, plan, cancel, |s| {
        peak = s.iter().fold(peak, |m, x| m.max(x.abs()))
    })?;
    Ok(if peak > 0.0 {
        20.0 * f64::from(peak).log10()
    } else {
        f64::NEG_INFINITY
    })
}

/// 계획 소리의 통합 음량(LUFS, BS.1770). `mono`면 두 쪽의 평균 한 채널로 잰다(모노 원본은 양쪽이 같다). 들리는 소리가
/// 없으면 −∞.
pub fn integrated_loudness(
    tools: &FfmpegTools,
    plan: &RenderPlan,
    mono: bool,
    cancel: &AtomicBool,
) -> Result<f64, String> {
    let mut meter = Loudness::new(plan.sample_rate);
    let mut one: Vec<f32> = Vec::new();
    read_audio(tools, plan, cancel, |s| {
        if mono {
            one.clear();
            one.extend(s.as_chunks::<2>().0.iter().flat_map(|f| [0.5 * (f[0] + f[1]), 0.0]));
            meter.push(&one);
        } else {
            meter.push(s);
        }
    })?;
    Ok(meter.integrated())
}

/// 더킹할 클립의 트리거 소리 포락선(10 ms 칸의 dBFS, [`Envelope`]). 트리거가 없으면 모두 무음이다.
pub fn ducking_envelope(tools: &FfmpegTools, probe: &DuckProbe, cancel: &AtomicBool) -> Result<Vec<f32>, String> {
    let mut envelope = Envelope::new(probe.sample_rate);
    if let Some(plan) = &probe.plan {
        read_audio(tools, plan, cancel, |s| envelope.push(s))?;
    }
    Ok(envelope.finish(probe.samples))
}

/// 미리보기 소리에서 같은 입력으로 디코딩해 건너뛰는 최대 간격(밀리초)과 트랙마다의 입력 수.
const AUDIO_MAX_GAP_MS: i64 = 2000;
const AUDIO_MAX_INPUTS: usize = 16;

/// `buf`를 가득 채워 읽는다. 스트림이 정확히 프레임 경계에서 끝났으면 `Ok(false)`.
pub fn read_frame(reader: &mut impl Read, buf: &mut [u8]) -> io::Result<bool> {
    let mut filled = 0;
    while filled < buf.len() {
        match reader.read(&mut buf[filled..]) {
            Ok(0) if filled == 0 => return Ok(false),
            Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
            Ok(n) => filled += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_size_fits_without_upscaling() {
        let max = (1280, 720);
        assert_eq!(preview_size(1920, 1080, max), (1280, 720));
        assert_eq!(preview_size(3840, 2160, max), (1280, 720));
        assert_eq!(preview_size(1280, 720, max), (1280, 720));
        // 작은 영상은 그대로 둔다.
        assert_eq!(preview_size(320, 180, max), (320, 180));
        // 세로 영상은 높이에 맞춘다.
        assert_eq!(preview_size(1080, 1920, max), (404, 720));
        // 아주 넓은 영상은 너비에 맞춘다.
        assert_eq!(preview_size(2560, 1080, max), (1280, 540));
        // 결과는 항상 짝수이고 2 이상이다.
        assert_eq!(preview_size(1000, 3, max), (1000, 2));
        for (w, h) in [(1918, 1078), (854, 480), (720, 1280), (4096, 1716)] {
            let (pw, ph) = preview_size(w, h, max);
            assert!(
                pw % 2 == 0 && ph % 2 == 0 && pw <= 1280 && ph <= 720,
                "{w}x{h} -> {pw}x{ph}"
            );
        }
    }

    #[test]
    fn read_frame_distinguishes_clean_end_from_truncation() {
        let mut buf = [0u8; 4];
        let mut data: &[u8] = &[1, 2, 3, 4, 5, 6, 7, 8];
        assert!(read_frame(&mut data, &mut buf).unwrap());
        assert_eq!(buf, [1, 2, 3, 4]);
        assert!(read_frame(&mut data, &mut buf).unwrap());
        assert!(!read_frame(&mut data, &mut buf).unwrap());
        let mut short: &[u8] = &[1, 2];
        assert_eq!(
            read_frame(&mut short, &mut buf).unwrap_err().kind(),
            io::ErrorKind::UnexpectedEof
        );
    }
}
