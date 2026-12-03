//! 미리보기용 FFmpeg 디코딩 명령과 출력 읽기.

use std::io::{self, Read};
use std::process::{Command, Stdio};

use katarina_core::{AudioSpan, RenderPlan, Segment, SeqFrame};

use crate::graph::{self, GLOBAL_ARGS, InputSeek};
use crate::process::command;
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

/// `group`의 프레임을 `size` 크기의 RGBA로 표준 출력에 쓰는 명령.
/// `group`은 한 소스에서 순서대로 놓인 세그먼트다.
pub fn video_command(tools: &FfmpegTools, plan: &RenderPlan, group: &[Segment], size: (u32, u32)) -> Option<Command> {
    let asset = plan.asset(group.first()?.asset)?;
    let rate = plan.output.frame_rate;
    let seek = InputSeek::before(group[0].src_in.0, rate);
    let part = graph::video_part(&format!("0:{}", asset.info.video.index), "g", group, seek, rate);
    // 색 행렬이 기록되지 않은 파일은 관례대로 HD는 BT.709, 그보다 작으면 BT.601로 본다.
    let matrix = match asset.info.video.color_space {
        Some(_) => "",
        None if asset.info.video.height >= 720 => ":in_color_matrix=bt709",
        None => ":in_color_matrix=bt601",
    };
    let tail = format!("scale={}:{}:flags=bilinear{matrix}", size.0, size.1);
    let mut statements = part.statements;
    statements.push(graph::join(&part.outputs, false, &tail, "out"));

    let mut cmd = command(&tools.ffmpeg);
    cmd.args(GLOBAL_ARGS)
        .args(seek.input_args(&asset.info.path))
        .args(["-filter_complex", &statements.join(";"), "-map", "[out]"])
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
    Some(cmd)
}

/// `group`의 오디오를 `sample_rate`Hz 스테레오 32비트 실수(리틀 엔디언)로 표준 출력에 쓰는 명령.
/// 소스에 오디오가 없으면 `None`.
pub fn audio_command(tools: &FfmpegTools, plan: &RenderPlan, group: &[Segment], sample_rate: u32) -> Option<Command> {
    let asset = plan.asset(group.first()?.asset)?;
    let audio = asset.info.audio.as_ref()?;
    let rate = plan.output.frame_rate;
    let seek = InputSeek::with_audio_preroll(group[0].src_in.0, rate);
    let spans: Vec<AudioSpan> = group.iter().map(|s| s.audio_span(rate, audio.sample_rate)).collect();
    let part = graph::audio_part(&format!("0:{}", audio.index), "g", &spans);
    let mut statements = part.statements;
    statements.push(graph::join(&part.outputs, true, "anull", "out"));

    let mut cmd = command(&tools.ffmpeg);
    cmd.args(GLOBAL_ARGS)
        .args(seek.input_args(&asset.info.path))
        .args(["-filter_complex", &statements.join(";"), "-map", "[out]"])
        .args(["-ar", &sample_rate.to_string(), "-ac", "2", "-f", "f32le", "pipe:1"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    Some(cmd)
}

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
