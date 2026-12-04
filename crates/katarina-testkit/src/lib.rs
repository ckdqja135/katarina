//! 통합 테스트 전용 도구.
//!
//! 식별 가능한 합성 영상을 만든다.
//!
//! - **영상**: 각 프레임 위쪽에 프레임 번호를 16비트 흑백 블록으로 그린다.
//!   H.264 압축과 축소를 거쳐도 어느 소스 프레임인지 정확히 읽을 수 있다.
//! - **오디오**: 15프레임마다 60ms짜리 사인파를 넣고 순번마다 주파수를
//!   바꾼다(`k`번째는 `400 + 100k`Hz, 프레임 `15k`의 시작 샘플에서 시작).
//!   소리가 시작하는 샘플 위치로 타이밍을, 주파수로 소스 위치를 알 수 있다.

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

use katarina_core::{AssetId, ClipId, EditCommand, FrameRate, MediaInfo, Project, SeqFrame, TrackChange};
use katarina_media::FfmpegTools;

pub const WIDTH: u32 = 320;
pub const HEIGHT: u32 = 180;
/// 신호음 간격(프레임)과 길이(밀리초), 진폭.
pub const BURST_EVERY: i64 = 15;
pub const BURST_MS: u32 = 60;
pub const BURST_AMPLITUDE: f32 = 0.5;

const BIT_WIDTH: usize = 20;
const BIT_ROWS: usize = 60;

/// 합성 영상의 사양.
#[derive(Clone, Copy, Debug)]
pub struct ClipSpec {
    pub frames: u32,
    pub rate: (u32, u32),
    /// 오디오 샘플레이트. `None`이면 오디오 없는 파일을 만든다.
    pub audio: Option<u32>,
    /// 키프레임 간격. 탐색이 실제로 프레임을 건너뛰어 디코딩하게 하려고 넉넉히 둔다.
    pub gop: u32,
    /// 영상 크기. 무늬는 기본 크기(320×180)로 그린 뒤 이 크기로 늘린다.
    pub size: (u32, u32),
}

impl ClipSpec {
    /// 30fps, 12초, 48kHz 스테레오 AAC.
    pub fn standard() -> Self {
        Self {
            frames: 360,
            rate: (30, 1),
            audio: Some(48_000),
            gop: 60,
            size: (WIDTH, HEIGHT),
        }
    }

    pub fn ntsc() -> Self {
        Self {
            rate: (30_000, 1001),
            ..Self::standard()
        }
    }

    pub fn without_audio(self) -> Self {
        Self { audio: None, ..self }
    }

    pub fn frame_rate(&self) -> FrameRate {
        FrameRate::new(self.rate.0, self.rate.1).unwrap()
    }
}

/// 테스트에 쓸 FFmpeg. 없으면 테스트를 진행할 수 없다.
pub fn tools() -> FfmpegTools {
    FfmpegTools::locate().expect("ffmpeg and ffprobe must be installed to run the integration tests")
}

/// 소스의 `keep` 구간들만 남기도록 편집한 프로젝트.
/// 사용자가 하듯이 경계마다 분할한 뒤 나머지 클립을 리플 삭제한다.
pub fn project_keeping(info: MediaInfo, keep: &[(i64, i64)]) -> Project {
    let mut project = Project::new();
    project.load_media(info);
    let total = project.duration();
    let mut cuts: Vec<i64> = keep
        .iter()
        .flat_map(|&(a, b)| [a, b])
        .filter(|&c| c > 0 && c < total)
        .collect();
    cuts.sort_unstable();
    cuts.dedup();
    for cut in cuts {
        project
            .apply(EditCommand::AddEdit { at: SeqFrame(cut) })
            .expect("split");
    }
    // 아직 아무것도 지우지 않았으므로 시퀀스 위치가 곧 소스 위치다. 영상 클립을 지우면
    // 연결된 소리 클립도 함께 지워진다.
    let kept = |a: i64, b: i64| keep.iter().any(|&(start, end)| start <= a && b <= end);
    let doomed: Vec<ClipId> = project.sequence().unwrap().video_tracks()[0]
        .clips()
        .iter()
        .filter(|c| !kept(c.start.0, c.end().0))
        .map(|c| c.id)
        .collect();
    for clip in doomed {
        project
            .apply(EditCommand::RippleDelete { clips: vec![clip] })
            .expect("delete");
    }
    project
}

/// 이름이 `names`에 있는 트랙만 대상으로 둔다.
pub fn target_only(project: &mut Project, names: &[&str]) {
    let tracks: Vec<_> = project
        .sequence()
        .expect("a sequence")
        .tracks()
        .map(|t| (t.id, names.contains(&t.name.as_str())))
        .collect();
    for (track, on) in tracks {
        project
            .apply(EditCommand::Track {
                track,
                change: TrackChange::Target(on),
            })
            .expect("target");
    }
}

/// `asset`의 소리만 `[source, source + frames)`(시퀀스 프레임 격자) 구간을 `track`의 `at`에 덮어쓴다.
/// 대상 트랙은 V1·A1로 되돌린다.
pub fn overwrite_sound(project: &mut Project, asset: AssetId, track: &str, source: i64, frames: i64, at: i64) {
    // 덮어쓰기는 영상 트랙이 있어야 하므로 비어 있는 V3에 함께 놓았다가 지운다.
    target_only(project, &["V3", track]);
    let rate = project.sequence().expect("a sequence").frame_rate();
    project
        .apply(EditCommand::Overwrite {
            asset,
            source_in: rate.frame_to_tick(source),
            frames,
            at: SeqFrame(at),
        })
        .expect("overwrite");
    let v3: Vec<ClipId> = project
        .sequence()
        .unwrap()
        .tracks()
        .find(|t| t.name == "V3")
        .unwrap()
        .clips()
        .iter()
        .map(|c| c.id)
        .collect();
    project
        .apply(EditCommand::Unlink { clips: v3.clone() })
        .expect("unlink");
    project.apply(EditCommand::Clear { clips: v3 }).expect("clear");
    target_only(project, &["V1", "A1"]);
}

/// 프레임 번호가 그려진 그레이스케일 프레임.
pub fn frame_pattern(number: u32) -> Vec<u8> {
    let (w, h) = (WIDTH as usize, HEIGHT as usize);
    let mut pixels = vec![96u8; w * h];
    for bit in 0..16 {
        let value = if (number >> (15 - bit)) & 1 == 1 { 235 } else { 16 };
        for row in 0..BIT_ROWS {
            let start = row * w + bit * BIT_WIDTH;
            pixels[start..start + BIT_WIDTH].fill(value);
        }
    }
    pixels
}

/// 프레임에 그려진 번호를 읽는다. `bytes_per_pixel`은 그레이 1, RGBA 4.
/// 크기가 원본과 달라도(미리보기 축소) 비율로 위치를 찾는다.
pub fn frame_number(pixels: &[u8], width: u32, height: u32, bytes_per_pixel: usize) -> u32 {
    assert_eq!(
        pixels.len(),
        width as usize * height as usize * bytes_per_pixel,
        "frame size"
    );
    let row = (BIT_ROWS / 2) * height as usize / HEIGHT as usize;
    (0..16).fold(0, |number, bit| {
        let column = (bit * BIT_WIDTH + BIT_WIDTH / 2) * width as usize / WIDTH as usize;
        let value = pixels[(row * width as usize + column) * bytes_per_pixel];
        (number << 1) | u32::from(value > 128)
    })
}

/// 신호음이 들어간 모노 파형(−1.0~1.0).
pub fn tone_track(spec: &ClipSpec, sample_rate: u32) -> Vec<f32> {
    let rate = spec.frame_rate();
    let total = rate.sample_at_frame(i64::from(spec.frames), sample_rate) as usize;
    let mut samples = vec![0.0f32; total];
    let burst_len = (sample_rate * BURST_MS / 1000) as usize;
    for k in 0.. {
        let frame = k * BURST_EVERY;
        if frame >= i64::from(spec.frames) {
            break;
        }
        let start = rate.sample_at_frame(frame, sample_rate) as usize;
        let frequency = burst_frequency(k);
        for i in 0..burst_len.min(total - start) {
            let phase = 2.0 * std::f64::consts::PI * f64::from(frequency) * i as f64 / f64::from(sample_rate);
            samples[start + i] = BURST_AMPLITUDE * phase.sin() as f32;
        }
    }
    samples
}

/// `k`번째 신호음의 주파수.
pub fn burst_frequency(k: i64) -> f32 {
    400.0 + 100.0 * k as f32
}

/// 합성 영상을 H.264(+AAC) MP4로 만든다.
pub fn make_clip(tools: &FfmpegTools, path: &Path, spec: &ClipSpec) {
    let wav = path.with_extension("wav");
    let mut command = Command::new(&tools.ffmpeg);
    command.args([
        "-hide_banner",
        "-loglevel",
        "error",
        "-y",
        "-f",
        "rawvideo",
        "-pix_fmt",
        "gray",
    ]);
    command.args([
        "-s",
        &format!("{WIDTH}x{HEIGHT}"),
        "-r",
        &format!("{}/{}", spec.rate.0, spec.rate.1),
        "-i",
        "pipe:0",
    ]);
    if let Some(sample_rate) = spec.audio {
        write_wav(&wav, &tone_track(spec, sample_rate), sample_rate);
        command.arg("-i").arg(&wav);
    }
    if spec.size != (WIDTH, HEIGHT) {
        command.args(["-vf", &format!("scale={}:{}:flags=neighbor", spec.size.0, spec.size.1)]);
    }
    command.args([
        "-c:v",
        "libx264",
        "-pix_fmt",
        "yuv420p",
        "-preset",
        "veryfast",
        "-bf",
        "2",
        "-g",
        &spec.gop.to_string(),
    ]);
    if spec.audio.is_some() {
        command.args(["-c:a", "aac", "-b:a", "192k"]);
    }
    let mut child = command.arg(path).stdin(Stdio::piped()).spawn().expect("start ffmpeg");
    let mut stdin = child.stdin.take().unwrap();
    for number in 0..spec.frames {
        stdin.write_all(&frame_pattern(number)).expect("write frame");
    }
    drop(stdin);
    assert!(
        child.wait().expect("wait for ffmpeg").success(),
        "ffmpeg failed to create {}",
        path.display()
    );
    let _ = std::fs::remove_file(wav);
}

fn write_wav(path: &Path, mono: &[f32], sample_rate: u32) {
    let data_len = (mono.len() * 4) as u32;
    let mut bytes = Vec::with_capacity(44 + data_len as usize);
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&(36 + data_len).to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    bytes.extend_from_slice(&16u32.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes()); // PCM
    bytes.extend_from_slice(&2u16.to_le_bytes()); // 스테레오
    bytes.extend_from_slice(&sample_rate.to_le_bytes());
    bytes.extend_from_slice(&(sample_rate * 4).to_le_bytes());
    bytes.extend_from_slice(&4u16.to_le_bytes());
    bytes.extend_from_slice(&16u16.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&data_len.to_le_bytes());
    for sample in mono {
        let value = (sample * 32767.0).round() as i16;
        bytes.extend_from_slice(&value.to_le_bytes());
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    std::fs::write(path, bytes).expect("write wav");
}

/// 명령을 실행하고 표준 출력을 모두 읽는다. 실패하면 stderr와 함께 중단한다.
pub fn run(command: &mut Command) -> Vec<u8> {
    let output = command
        .stdin(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .expect("start process");
    assert!(
        output.status.success(),
        "process failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    output.stdout
}

/// 파일의 영상을 재생 시각 순서대로 디코딩해 프레임 번호 목록을 만든다.
/// 중복·누락 없이 컨테이너에 든 프레임 그대로다.
pub fn decode_frame_numbers(tools: &FfmpegTools, path: &Path) -> Vec<u32> {
    let raw = run(Command::new(&tools.ffmpeg)
        .args(["-hide_banner", "-loglevel", "error", "-i"])
        .arg(path)
        .args([
            "-map",
            "0:v:0",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "gray",
            "-fps_mode",
            "passthrough",
            "pipe:1",
        ]));
    raw.as_chunks::<{ (WIDTH * HEIGHT) as usize }>()
        .0
        .iter()
        .map(|frame| frame_number(frame, WIDTH, HEIGHT, 1))
        .collect()
}

/// 가로로 고르게 나눈 띠마다 회색 신호 `signals`(0~1, HDR 전송 특성의 값)를 칠한 10비트 HDR
/// 영상(320×180, 30fps). `transfer`는 FFmpeg의 전송 특성 이름(`arib-std-b67`, `smpte2084`)이다.
pub fn make_hdr_clip(tools: &FfmpegTools, path: &Path, transfer: &str, signals: &[f64], frames: u32) {
    let (w, h) = (WIDTH as usize, HEIGHT as usize);
    let band = w / signals.len();
    let mut frame = Vec::with_capacity(w * h * 3);
    for _ in 0..h {
        for x in 0..w {
            let signal = signals[(x / band).min(signals.len() - 1)];
            let code = (64.0 + signal * 876.0).round() as u16;
            frame.extend_from_slice(&code.to_le_bytes());
        }
    }
    // 색차는 가운데(무채색).
    for _ in 0..w * h / 2 {
        frame.extend_from_slice(&512u16.to_le_bytes());
    }
    let mut child = Command::new(&tools.ffmpeg)
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "yuv420p10le",
        ])
        .args(["-s", &format!("{WIDTH}x{HEIGHT}"), "-r", "30", "-i", "pipe:0"])
        // 출력 옵션 -color_trc는 FFmpeg 9.1에서 기록되지 않아 프레임에 붙인다.
        .args([
            "-vf",
            &format!("setparams=color_trc={transfer}:color_primaries=bt2020:colorspace=bt2020nc:range=tv"),
        ])
        .args([
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p10le",
            "-preset",
            "veryfast",
            "-crf",
            "4",
        ])
        .arg(path)
        .stdin(Stdio::piped())
        .spawn()
        .expect("start ffmpeg");
    let mut stdin = child.stdin.take().unwrap();
    for _ in 0..frames {
        stdin.write_all(&frame).expect("write frame");
    }
    drop(stdin);
    assert!(
        child.wait().expect("wait for ffmpeg").success(),
        "ffmpeg failed to create {}",
        path.display()
    );
}

/// 프레임 번호 `number`의 무늬를 그린 사진 한 장. `size`로 늘리고(이웃 화소), `args`는 출력 옵션이다.
pub fn make_still(tools: &FfmpegTools, path: &Path, number: u32, size: (u32, u32), args: &[&str]) {
    let mut child = Command::new(&tools.ffmpeg)
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "gray",
        ])
        .args(["-s", &format!("{WIDTH}x{HEIGHT}"), "-i", "pipe:0", "-frames:v", "1"])
        .args(["-vf", &format!("scale={}:{}:flags=neighbor", size.0, size.1)])
        .args(args)
        .arg(path)
        .stdin(Stdio::piped())
        .spawn()
        .expect("start ffmpeg");
    child
        .stdin
        .take()
        .unwrap()
        .write_all(&frame_pattern(number))
        .expect("write frame");
    assert!(
        child.wait().expect("wait for ffmpeg").success(),
        "ffmpeg failed to create {}",
        path.display()
    );
}

/// 신호음만 있는 소리 파일. 신호음은 `spec`의 프레임 레이트로 15프레임마다 들어가고(`spec.audio`의
/// 샘플 레이트), `args`는 출력 옵션이다(코덱 등).
pub fn make_sound(tools: &FfmpegTools, path: &Path, spec: &ClipSpec, args: &[&str]) {
    let sample_rate = spec.audio.expect("a sample rate");
    let wav = path.with_extension("source.wav");
    write_wav(&wav, &tone_track(spec, sample_rate), sample_rate);
    run(Command::new(&tools.ffmpeg)
        .args(["-hide_banner", "-loglevel", "error", "-y", "-i"])
        .arg(&wav)
        .args(args)
        .arg(path));
    let _ = std::fs::remove_file(wav);
}

/// 파일의 영상을 `size` 크기 그레이스케일 프레임으로 디코딩한다(행 순서대로).
pub fn decode_gray(tools: &FfmpegTools, path: &Path, size: (u32, u32)) -> Vec<Vec<u8>> {
    let raw = run(Command::new(&tools.ffmpeg)
        .args(["-hide_banner", "-loglevel", "error", "-i"])
        .arg(path)
        .args([
            "-map",
            "0:v:0",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "gray",
            "-fps_mode",
            "passthrough",
            "pipe:1",
        ]));
    raw.chunks_exact((size.0 * size.1) as usize)
        .map(<[u8]>::to_vec)
        .collect()
}

/// 프레임에서 검지 않은 영역(무늬가 그려진 자리)의 가로 범위 `[left, right)`를 찾는다.
/// 무늬의 아래쪽 바탕(밝기 96) 줄을 본다.
pub fn content_columns(gray: &[u8], width: u32, height: u32) -> (u32, u32) {
    let row = (height * 5 / 6) as usize * width as usize;
    let lit = |x: u32| gray[row + x as usize] > 48;
    let left = (0..width).find(|&x| lit(x)).unwrap_or(width);
    let right = (0..width).rev().find(|&x| lit(x)).map_or(left, |x| x + 1);
    (left, right)
}

/// 프레임의 `[left, right)` 열 안에 그려진 번호를 읽는다(크기를 맞춰 넣은 영상).
pub fn frame_number_in(gray: &[u8], width: u32, height: u32, (left, right): (u32, u32)) -> u32 {
    let w = right - left;
    let mut crop = Vec::with_capacity((w * height) as usize);
    for y in 0..height as usize {
        let start = y * width as usize + left as usize;
        crop.extend_from_slice(&gray[start..start + w as usize]);
    }
    frame_number(&crop, w, height, 1)
}

/// 파일의 오디오를 **재생 시각 기준**으로 디코딩한다(모노 합성).
/// 인덱스 `i`의 샘플은 시각 `i / sample_rate`초에 재생되는 소리다. 스트림이
/// 0초보다 늦게 시작하면 앞이 무음으로 채워지므로, 컨테이너 타임스탬프가
/// 어긋난 파일은 이 결과에서도 어긋나 보인다.
pub fn decode_audio_by_time(tools: &FfmpegTools, path: &Path, sample_rate: u32) -> Vec<f32> {
    let raw = run(Command::new(&tools.ffmpeg)
        .args(["-hide_banner", "-loglevel", "error", "-i"])
        .arg(path)
        .args(["-map", "0:a:0", "-af", "aresample=async=1:first_pts=0"])
        .args(["-ar", &sample_rate.to_string(), "-ac", "1", "-f", "f32le", "pipe:1"]));
    f32_samples(&raw)
}

pub fn f32_samples(bytes: &[u8]) -> Vec<f32> {
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        .collect()
}

/// 스테레오 인터리브를 모노로 합친다.
pub fn to_mono(stereo: &[f32]) -> Vec<f32> {
    stereo
        .as_chunks::<2>()
        .0
        .iter()
        .map(|lr| (lr[0] + lr[1]) * 0.5)
        .collect()
}

/// 파형에서 찾은 신호음 하나.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Burst {
    /// 소리가 시작하는 샘플.
    pub onset: usize,
    /// 길이(샘플).
    pub len: usize,
    /// 영점 교차로 잰 주파수.
    pub frequency: f32,
}

impl Burst {
    /// 주파수로 알아낸 신호음 순번.
    pub fn index(&self) -> i64 {
        ((self.frequency - 400.0) / 100.0).round() as i64
    }
}

/// 모노 파형에서 신호음을 찾는다.
///
/// 시작점은 진폭이 최대치의 30%를 처음 넘는 샘플이다. 사인파가 0에서
/// 시작하므로 실제 시작보다 몇 샘플 늦게 잡히고(400Hz에서 약 6샘플), AAC를
/// 거치면 여기에 프리에코가 더해진다. 허용 오차는 이를 감안해 정한다.
pub fn find_bursts(mono: &[f32], sample_rate: u32) -> Vec<Burst> {
    let threshold = BURST_AMPLITUDE * 0.3;
    // 가장 낮은 주파수(400Hz)의 반 주기보다 긴 침묵이 이어지면 신호음이 끝난 것이다.
    let quiet = (sample_rate / 500) as usize;
    let mut bursts = Vec::new();
    let mut i = 0;
    while i < mono.len() {
        if mono[i].abs() <= threshold {
            i += 1;
            continue;
        }
        let onset = i;
        let mut last = i;
        while i < mono.len() && i - last < quiet {
            if mono[i].abs() > threshold {
                last = i;
            }
            i += 1;
        }
        let body = &mono[onset..=last];
        let crossings = body.windows(2).filter(|w| (w[0] < 0.0) != (w[1] < 0.0)).count();
        let seconds = (last - onset) as f32 / sample_rate as f32;
        bursts.push(Burst {
            onset,
            len: last - onset,
            frequency: if seconds > 0.0 {
                crossings as f32 / 2.0 / seconds
            } else {
                0.0
            },
        });
    }
    bursts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_numbers_round_trip() {
        for number in [0, 1, 2, 119, 120, 240, 359, 0x5555, 0xffff] {
            assert_eq!(frame_number(&frame_pattern(number), WIDTH, HEIGHT, 1), number);
        }
    }

    #[test]
    fn bursts_are_found_where_they_were_placed() {
        let spec = ClipSpec::ntsc();
        let track = tone_track(&spec, 48_000);
        let bursts = find_bursts(&track, 48_000);
        assert_eq!(bursts.len(), 24);
        for (k, burst) in bursts.iter().enumerate() {
            let expected = spec.frame_rate().sample_at_frame(k as i64 * BURST_EVERY, 48_000) as usize;
            assert!(
                burst.onset >= expected && burst.onset - expected <= 8,
                "burst {k}: {burst:?} vs {expected}"
            );
            assert_eq!(burst.index(), k as i64, "burst {k}: {burst:?}");
            assert!((burst.len as i64 - 2880).abs() <= 16, "burst {k}: {burst:?}");
        }
    }
}
