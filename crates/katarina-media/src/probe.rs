//! ffprobe로 파일을 검사해 다룰 수 있는 입력인지 판정한다.
//!
//! 판정은 **메타데이터만** 본다. 프레임을 하나씩 확인하지 않으므로, 평균
//! 프레임레이트가 명목값과 같은데 일부 프레임 간격만 불규칙한 파일처럼
//! 메타데이터에 드러나지 않는 문제는 걸러내지 못한다. 그런 입력에서도
//! 미리보기와 내보내기는 같은 시간 격자를 쓰므로 서로 어긋나지는 않는다.

use std::collections::HashMap;
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use katarina_core::{AudioStreamInfo, FrameRate, Hdr, MediaInfo, MediaKind, MediaNotice, VideoStreamInfo};
use serde::Deserialize;

use crate::process::{Limits, RunError, command, run_limited};
use crate::tools::{FfmpegTools, ToolError};

/// 명목 프레임레이트와 평균 프레임레이트가 이 비율보다 더 다르면 가변 프레임레이트로 알린다.
const VFR_TOLERANCE: f64 = 0.005;
/// 오디오가 이보다 늦게 시작하면 알린다(마이크로초).
const AUDIO_LATE_NOTICE_US: i64 = 10_000;
/// 소리가 영상보다 이만큼 넘게 길면 원본의 길이를 소리 끝까지로 본다(마이크로초). 그 안쪽은 소리 코덱이 마지막
/// 패킷을 채운 것이라 영상 길이를 그대로 쓴다.
const AUDIO_TAIL_US: i64 = 50_000;
/// ffprobe가 이 시간 안에 끝나지 않으면 포기한다. 로컬 MP4는 보통 0.1초 안에 끝난다.
const PROBE_TIMEOUT: Duration = Duration::from_secs(20);
/// ffprobe 출력 상한. 필요한 항목만 요청하므로 정상 파일은 수 KB다.
const MAX_PROBE_OUTPUT: usize = 1024 * 1024;
/// 원본 해상도 상한. 미리보기는 줄여서 보여 주지만 디코딩은 원본 크기로 하므로
/// 메모리와 CPU 부하는 원본 해상도를 따른다. 8K(7680×4320, 8192×4320, 세로 포함)까지 받는다.
const MAX_SIDE: u32 = 8192;
const MAX_PIXELS: u64 = 8192 * 4320;
/// 사진의 한 변 상한. 사진은 한 장만 디코딩하므로 영상보다 크게 받는다.
const MAX_STILL_SIDE: u32 = 16_384;
/// 받는 컨테이너(ffprobe의 이름). FilmCraft가 가져오는 것과 같다.
const CONTAINERS: &[&str] = &[
    "mov", "mp4", "matroska", "webm", "avi", "mxf", "mpegts", "mpeg", "ogg", "gif", "wav", "mp3", "flac", "aiff",
];
/// 사진 한 장을 읽는 컨테이너.
const STILL_CONTAINERS: &[&str] = &["png_pipe", "jpeg_pipe", "tiff_pipe", "bmp_pipe", "webp_pipe", "image2"];
/// 받는 사진 코덱(PNG, JPEG, TIFF, BMP, WebP, GIF). FilmCraft가 읽는 것과 같다.
const STILL_CODECS: &[&str] = &["png", "mjpeg", "tiff", "bmp", "webp", "gif"];
/// 사진과 이미지 시퀀스의 프레임 레이트(설정 ▸ 미디어 ▸ 불확정 미디어 타임베이스, [`set_still_rate`]). 기본값은
/// FilmCraft와 같은 29.97이다.
static STILL_RATE: Mutex<(u32, u32)> = Mutex::new((30_000, 1001));

/// 앞으로 검사하는 사진과 이미지 시퀀스의 프레임 레이트(`num/den`)를 정한다(이미 가져온 것은 그대로다).
pub fn set_still_rate(num: u32, den: u32) {
    if num > 0 && den > 0 {
        *STILL_RATE.lock().unwrap() = (num, den);
    }
}
/// 받는 영상 코덱. FilmCraft가 디코딩하는 것과 같다(움직이는 GIF 포함).
const VIDEO_CODECS: &[&str] = &[
    "gif",
    "h264",
    "hevc",
    "prores",
    "dnxhd",
    "vp8",
    "vp9",
    "av1",
    "mjpeg",
    "mpeg2video",
    "mpeg1video",
    "rawvideo",
];
/// 받는 오디오 코덱(`pcm_`으로 시작하는 것도 받는다). FilmCraft가 디코딩하는 것과 같다.
const AUDIO_CODECS: &[&str] = &["aac", "mp3", "opus", "flac", "alac", "vorbis", "ac3", "eac3", "mp2"];
/// 이보다 더 납작하거나 길쭉한 픽셀 비율은 잘못 기록된 것으로 보고 정사각형으로 둔다(FilmCraft와 같다).
const MAX_PIXEL_ASPECT: f64 = 8.0;
/// ffprobe에 요청하는 항목. 판정에 쓰는 것만 읽는다.
const PROBE_ENTRIES: &str = "stream=index,codec_type,codec_name,width,height,pix_fmt,r_frame_rate,avg_frame_rate,\
time_base,start_pts,duration_ts,nb_frames,sample_rate,channels,field_order,color_transfer,color_space,\
sample_aspect_ratio:stream_disposition=attached_pic:stream_tags=rotate,timecode:\
stream_side_data=rotation,max_content,max_luminance:\
format=format_name,start_time,duration:format_tags=timecode";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Unsupported {
    /// 받지 않는 컨테이너다.
    Container(String),
    /// 영상도 소리도 없다.
    NoStreams,
    /// 받지 않는 영상 코덱이다.
    VideoCodec(String),
    /// 픽셀 형식을 알 수 없다.
    PixelFormat,
    /// 프레임레이트를 알 수 없거나 범위(1~240fps) 밖이다.
    FrameRate(String),
    /// 직각이 아닌 회전 메타데이터가 있다(도 단위).
    Rotated(i32),
    /// 해상도가 상한(영상 8K, 사진 한 변 16384)을 넘는다.
    TooLarge { width: u32, height: u32 },
    /// 가로나 세로를 알 수 없다.
    Dimensions { width: u32, height: u32 },
    /// 길이를 알 수 없거나 0이다.
    Duration,
    /// 받지 않는 오디오 코덱이다.
    AudioCodec(String),
    /// 오디오 스트림의 샘플레이트나 채널 수를 알 수 없다.
    AudioFormat,
    /// 이미지 시퀀스로 가져오려는 파일이 번호가 붙은 사진이 아니다.
    NotNumbered,
}

impl fmt::Display for Unsupported {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Container(name) => write!(f, "container {name:?} is not supported"),
            Self::NoStreams => write!(f, "no video or audio stream"),
            Self::VideoCodec(name) => write!(f, "video codec {name:?} is not supported"),
            Self::PixelFormat => write!(f, "unknown pixel format"),
            Self::FrameRate(rate) => write!(f, "frame rate {rate:?} is unknown or out of range"),
            Self::Rotated(degrees) => write!(f, "rotation metadata of {degrees} degrees is not a right angle"),
            Self::TooLarge { width, height } => write!(f, "{width}x{height} is too large"),
            Self::Dimensions { width, height } => write!(f, "unsupported dimensions {width}x{height}"),
            Self::Duration => write!(f, "unknown or zero duration"),
            Self::AudioCodec(name) => write!(f, "audio codec {name:?} is not supported"),
            Self::AudioFormat => write!(f, "unknown audio sample rate or channel count"),
            Self::NotNumbered => write!(f, "not a numbered still image"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProbeError {
    NotFound(PathBuf),
    NotAFile(PathBuf),
    /// ffprobe를 실행할 수 없다.
    Tool(ToolError),
    /// ffprobe가 파일을 읽지 못했다(미디어가 아니거나 손상됨).
    Unreadable {
        detail: String,
    },
    /// 검사가 제한 시간 안에 끝나지 않았다.
    TimedOut,
    /// 사용자가 검사를 취소했다.
    Cancelled,
    /// 읽을 수는 있지만 다루지 않는 입력이다. 발견한 이유를 모두 담는다.
    Unsupported(Vec<Unsupported>),
}

impl fmt::Display for ProbeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound(path) => write!(f, "file not found: {}", path.display()),
            Self::NotAFile(path) => write!(f, "not a regular file: {}", path.display()),
            Self::Tool(err) => write!(f, "{err}"),
            Self::Unreadable { detail } => write!(f, "ffprobe could not read the file: {detail}"),
            Self::TimedOut => write!(f, "ffprobe did not finish in {} seconds", PROBE_TIMEOUT.as_secs()),
            Self::Cancelled => write!(f, "cancelled"),
            Self::Unsupported(reasons) => {
                write!(f, "unsupported input: ")?;
                for (i, reason) in reasons.iter().enumerate() {
                    if i > 0 {
                        write!(f, "; ")?;
                    }
                    write!(f, "{reason}")?;
                }
                Ok(())
            }
        }
    }
}

impl std::error::Error for ProbeError {}

/// 로컬 파일을 검사한다. ffprobe를 한 번 실행하며 끝날 때까지 기다리므로 UI 스레드에서 부르지 않는다.
pub fn probe(tools: &FfmpegTools, path: &Path) -> Result<MediaInfo, ProbeError> {
    probe_cancellable(tools, path, &AtomicBool::new(false))
}

/// [`probe`]와 같지만 `cancel`이 켜지면 ffprobe를 종료시키고 [`ProbeError::Cancelled`]로 돌아온다.
/// 제한 시간과 출력 크기 상한은 항상 적용된다.
pub fn probe_cancellable(tools: &FfmpegTools, path: &Path, cancel: &AtomicBool) -> Result<MediaInfo, ProbeError> {
    probe_with_timeout(tools, path, cancel, PROBE_TIMEOUT)
}

fn probe_with_timeout(
    tools: &FfmpegTools,
    path: &Path,
    cancel: &AtomicBool,
    timeout: Duration,
) -> Result<MediaInfo, ProbeError> {
    // 절대 경로로 바꿔 두면 FFmpeg가 경로를 프로토콜이나 옵션으로 해석할 여지가 없다.
    let path = std::path::absolute(path).map_err(|_| ProbeError::NotFound(path.to_path_buf()))?;
    match fs::metadata(&path) {
        Ok(meta) if meta.is_file() => {}
        Ok(_) => return Err(ProbeError::NotAFile(path)),
        Err(_) => return Err(ProbeError::NotFound(path)),
    }

    let mut ffprobe = command(&tools.ffprobe);
    ffprobe
        .args(["-v", "error", "-protocol_whitelist", "file", "-print_format", "json"])
        .args(["-show_entries", PROBE_ENTRIES])
        .arg(&path);
    let limits = Limits {
        timeout,
        max_stdout: MAX_PROBE_OUTPUT,
        cancel,
    };
    let output = run_limited(&mut ffprobe, limits).map_err(|error| match error {
        RunError::Spawn(e) if e.kind() == io::ErrorKind::NotFound => {
            ProbeError::Tool(ToolError::NotFound { tool: "ffprobe" })
        }
        RunError::Spawn(e) => ProbeError::Tool(ToolError::Unusable {
            tool: "ffprobe",
            detail: e.to_string(),
        }),
        RunError::TimedOut => ProbeError::TimedOut,
        RunError::Cancelled => ProbeError::Cancelled,
        RunError::OutputTooLarge => ProbeError::Unreadable {
            detail: format!("ffprobe reported more than {MAX_PROBE_OUTPUT} bytes of metadata"),
        },
    })?;
    if !output.status.success() {
        let detail = output
            .stderr
            .lines()
            .rev()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("unknown error");
        return Err(ProbeError::Unreadable {
            detail: detail.trim().to_string(),
        });
    }
    let mut info = interpret(&String::from_utf8_lossy(&output.stdout), path)?;
    if info.kind == MediaKind::AudioOnly && info.audio.as_ref().is_some_and(|a| a.codec == "mp3") {
        // 머리말(Xing)이 없는 가변 비트 전송률 MP3는 길이가 첫 비트 전송률로 어림한 값이다.
        match mp3_samples(tools, &info.path, info.frame_rate.num(), cancel, timeout) {
            Ok(Some(samples)) => info.frame_count = real_mp3_length(info.frame_count, samples),
            Ok(None) => {}
            Err(RunError::Cancelled) => return Err(ProbeError::Cancelled),
            Err(_) => log::warn!("could not count the mp3 packets; the estimated length is used"),
        }
    }
    // 다시 연결할 때 같은 파일인지 보려고 크기와 내용 지문을 적어 둔다(읽지 못하면 그 검사만 건너뛴다).
    info.identity = katarina_core::relink::identity_of(&info.path).ok();
    Ok(info)
}

/// MP3의 패킷을 끝까지 세어 샘플 수를 구한다(디코딩하지 않아 한 시간짜리도 금방 끝난다).
fn mp3_samples(
    tools: &FfmpegTools,
    path: &Path,
    sample_rate: u32,
    cancel: &AtomicBool,
    timeout: Duration,
) -> Result<Option<i64>, RunError> {
    let mut ffprobe = command(&tools.ffprobe);
    ffprobe
        .args(["-v", "error", "-protocol_whitelist", "file", "-select_streams", "a:0"])
        .args([
            "-count_packets",
            "-show_entries",
            "stream=nb_read_packets",
            "-of",
            "csv=p=0",
        ])
        .arg(path);
    let limits = Limits {
        timeout,
        max_stdout: MAX_PROBE_OUTPUT,
        cancel,
    };
    let output = run_limited(&mut ffprobe, limits)?;
    let packets: Option<i64> = String::from_utf8_lossy(&output.stdout).trim().parse().ok();
    // 한 패킷은 MPEG-1(32 kHz 이상)이면 1152샘플, MPEG-2·2.5면 576샘플이다.
    Ok(packets.map(|n| n * if sample_rate >= 32_000 { 1152 } else { 576 }))
}

/// 머리말의 길이 `listed`가 실제로 센 `counted`와 인코더 지연·채움(몇 패킷)보다 더 다르면 센 것을 쓴다.
fn real_mp3_length(listed: i64, counted: i64) -> i64 {
    const PADDING: i64 = 4 * 1152;
    if counted > 0 && (counted - listed).abs() > PADDING {
        counted
    } else {
        listed
    }
}

/// 번호 붙은 사진 `path`부터의 이미지 시퀀스를 검사한다(파일 ▸ 이미지 시퀀스 가져오기…, FilmCraft와 같다): 같은 폴더에서
/// 가장 큰 번호까지가 장이고, 빠진 번호는 앞 장을 보여 준다. 크기와 형식은 첫 장의 것이고, 프레임 레이트는 사진과 같은
/// 불확정 미디어 타임베이스다([`set_still_rate`], 기본 29.97).
pub fn probe_image_sequence(tools: &FfmpegTools, path: &Path, cancel: &AtomicBool) -> Result<MediaInfo, ProbeError> {
    use katarina_core::image_sequence::{self, ImageSequence, Numbered};
    let not_numbered = || ProbeError::Unsupported(vec![Unsupported::NotNumbered]);
    let first = Numbered::parse(path).ok_or_else(not_numbered)?;
    let mut info = probe_cancellable(tools, path, cancel)?;
    if info.kind != MediaKind::Still {
        return Err(not_numbered());
    }
    let folder = info.path.parent().unwrap_or(Path::new(""));
    let names: Vec<String> = fs::read_dir(folder)
        .map_err(|e| ProbeError::Unreadable { detail: e.to_string() })?
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .collect();
    let (count, missing) = image_sequence::frames(&first, &names);
    info.kind = MediaKind::Movie;
    info.frame_count = count;
    info.image_sequence = Some(ImageSequence { missing });
    Ok(info)
}

#[derive(Deserialize)]
struct ProbeOutput {
    #[serde(default)]
    streams: Vec<ProbeStream>,
    format: Option<ProbeFormat>,
}

#[derive(Deserialize)]
struct ProbeFormat {
    format_name: Option<String>,
    start_time: Option<String>,
    duration: Option<String>,
    #[serde(default)]
    tags: HashMap<String, String>,
}

#[derive(Deserialize)]
struct ProbeStream {
    index: u32,
    codec_type: Option<String>,
    codec_name: Option<String>,
    width: Option<u32>,
    height: Option<u32>,
    pix_fmt: Option<String>,
    r_frame_rate: Option<String>,
    avg_frame_rate: Option<String>,
    time_base: Option<String>,
    start_pts: Option<i64>,
    duration_ts: Option<i64>,
    nb_frames: Option<String>,
    sample_rate: Option<String>,
    channels: Option<u16>,
    field_order: Option<String>,
    color_transfer: Option<String>,
    color_space: Option<String>,
    sample_aspect_ratio: Option<String>,
    disposition: Option<Disposition>,
    #[serde(default)]
    side_data_list: Vec<SideData>,
    #[serde(default)]
    tags: HashMap<String, String>,
}

#[derive(Deserialize)]
struct Disposition {
    attached_pic: Option<u8>,
}

#[derive(Deserialize)]
struct SideData {
    rotation: Option<f64>,
    /// MaxCLL(cd/m²).
    max_content: Option<u32>,
    /// 마스터링 디스플레이의 최대 밝기(cd/m², `"1000/1"` 꼴).
    max_luminance: Option<String>,
}

/// ffprobe의 JSON 출력을 해석한다. 프로세스를 실행하지 않는다.
pub fn interpret(json: &str, path: PathBuf) -> Result<MediaInfo, ProbeError> {
    let probe: ProbeOutput = serde_json::from_str(json).map_err(|e| ProbeError::Unreadable {
        detail: format!("unexpected ffprobe output: {e}"),
    })?;
    let mut problems: Vec<Unsupported> = Vec::new();
    let mut notices: Vec<MediaNotice> = Vec::new();

    let format = probe.format.as_ref();
    let container = format.and_then(|f| f.format_name.clone()).unwrap_or_default();
    if !container
        .split(',')
        .any(|name| CONTAINERS.contains(&name) || STILL_CONTAINERS.contains(&name))
    {
        problems.push(Unsupported::Container(container.clone()));
    }
    let format_start_us = format
        .and_then(|f| f.start_time.as_deref())
        .and_then(parse_micros)
        .unwrap_or(0);

    let is = |s: &&ProbeStream, kind: &str| s.codec_type.as_deref() == Some(kind);
    // 표지 그림은 영상 스트림처럼 보이지만 영상이 아니다.
    let video_stream = probe
        .streams
        .iter()
        .find(|s| is(s, "video") && s.disposition.as_ref().and_then(|d| d.attached_pic) != Some(1));
    let audio_streams: Vec<&ProbeStream> = probe.streams.iter().filter(|s| is(s, "audio")).collect();
    let kind = match video_stream {
        None if audio_streams.is_empty() => {
            problems.push(Unsupported::NoStreams);
            return Err(ProbeError::Unsupported(problems));
        }
        None => MediaKind::AudioOnly,
        Some(stream) if is_still(&container, stream) => MediaKind::Still,
        Some(_) => MediaKind::Movie,
    };

    let mut frame_rate = None;
    let mut frame_count = 0;
    let video = video_stream.map(|stream| {
        let (info, rate, count) = read_video(stream, kind, format, format_start_us, &mut problems, &mut notices);
        frame_rate = rate;
        frame_count = count;
        info
    });

    let mut audio = None;
    if let Some(first) = audio_streams.first() {
        let codec = first.codec_name.clone().unwrap_or_default();
        if !codec.starts_with("pcm_") && !AUDIO_CODECS.contains(&codec.as_str()) {
            problems.push(Unsupported::AudioCodec(codec.clone()));
        }
        let sample_rate = first
            .sample_rate
            .as_deref()
            .and_then(|r| r.parse::<u32>().ok())
            .unwrap_or(0);
        let channels = first.channels.unwrap_or(0);
        if sample_rate == 0 || channels == 0 {
            problems.push(Unsupported::AudioFormat);
        }
        if audio_streams.len() > 1 {
            notices.push(MediaNotice::ExtraAudioStreamsIgnored {
                ignored: audio_streams.len() as u32 - 1,
            });
        }
        let audio_base = first
            .time_base
            .as_deref()
            .and_then(parse_ratio)
            .filter(|(n, d)| *n > 0 && *d > 0);
        if let Some(late) = late_start_us(first, audio_base, format_start_us).filter(|us| *us >= AUDIO_LATE_NOTICE_US) {
            notices.push(MediaNotice::AudioStartsLate {
                millis: (late / 1000) as u32,
            });
        }
        // 소리 파일은 샘플 레이트를 격자로 삼는다(한 칸이 한 샘플).
        if kind == MediaKind::AudioOnly
            && let Some(rate) = FrameRate::new(sample_rate, 1)
        {
            frame_rate = Some(rate);
            frame_count = end_on_grid(first, audio_base, format, format_start_us, rate, false).unwrap_or(0);
            if frame_count <= 0 {
                problems.push(Unsupported::Duration);
            }
        }
        // 화면이 먼저 끝나는 영상(화면 녹화 등)은 소리 끝까지가 길이다. 남은 동안 마지막 그림이 이어진다.
        if kind == MediaKind::Movie
            && frame_count > 0
            && let Some(rate) = frame_rate
            && first.duration_ts.is_some()
            && let Some(end) = end_on_grid(first, audio_base, format, format_start_us, rate, false)
            && end - frame_count > rate.units_to_frame(AUDIO_TAIL_US, 1_000_000)
        {
            frame_count = end;
        }
        audio = Some(AudioStreamInfo {
            index: first.index,
            codec,
            sample_rate,
            channels,
        });
    }

    if !problems.is_empty() {
        return Err(ProbeError::Unsupported(problems));
    }
    // 시작 타임코드: 영상 스트림, 다른 스트림(MOV의 tmcd), 컨테이너 순서로 찾는다.
    let timecode = video_stream
        .into_iter()
        .chain(probe.streams.iter())
        .find_map(|s| s.tags.get("timecode"))
        .or_else(|| format.and_then(|f| f.tags.get("timecode")))
        .map(|tc| tc.trim().to_string())
        .filter(|tc| katarina_core::parse_timecode(tc).is_some());
    Ok(MediaInfo {
        path,
        kind,
        frame_rate: frame_rate.expect("a missing frame rate is reported as a problem"),
        frame_count,
        video,
        audio,
        notices,
        timecode,
        synthetic: None,
        identity: None,
        image_sequence: None,
    })
}

/// 사진 한 장인지: 사진 컨테이너이거나 프레임이 하나뿐인 GIF.
fn is_still(container: &str, video: &ProbeStream) -> bool {
    container.split(',').any(|name| STILL_CONTAINERS.contains(&name))
        || (container == "gif" && video.nb_frames.as_deref() == Some("1"))
}

/// 영상 스트림을 읽는다. 사진은 길이가 없고 프레임 레이트는 29.97로 둔다.
/// (영상 정보, 프레임 레이트, 격자 위의 길이)를 돌려준다.
fn read_video(
    video: &ProbeStream,
    kind: MediaKind,
    format: Option<&ProbeFormat>,
    format_start_us: i64,
    problems: &mut Vec<Unsupported>,
    notices: &mut Vec<MediaNotice>,
) -> (VideoStreamInfo, Option<FrameRate>, i64) {
    let still = kind == MediaKind::Still;
    let codec = video.codec_name.clone().unwrap_or_default();
    let codecs = if still { STILL_CODECS } else { VIDEO_CODECS };
    if !codecs.contains(&codec.as_str()) {
        problems.push(Unsupported::VideoCodec(codec.clone()));
    }
    // 크로마 방식(4:2:0·4:2:2·4:4:4)과 비트 깊이는 가리지 않는다. 디코딩한 뒤 시퀀스 형식으로 바꾼다.
    let pix_fmt = video.pix_fmt.clone().unwrap_or_default();
    if pix_fmt.is_empty() || pix_fmt == "unknown" {
        problems.push(Unsupported::PixelFormat);
    }
    // HDR은 SDR 시퀀스에 넣을 때 SDR로 바꾼다(`crate::hdr`).
    let hdr = match video.color_transfer.as_deref() {
        Some("arib-std-b67") => Some(Hdr::Hlg),
        Some("smpte2084") => Some(Hdr::Pq {
            peak_nits: pq_peak_nits(video),
        }),
        _ => None,
    };
    if let Some(hdr) = hdr {
        notices.push(MediaNotice::ToneMapped { hdr });
    }
    // 홀수 크기도 받는다. 시퀀스를 만들 때는 짝수로 내린다.
    let (mut width, mut height) = (video.width.unwrap_or(0), video.height.unwrap_or(0));
    let too_large = if still {
        width > MAX_STILL_SIDE || height > MAX_STILL_SIDE
    } else {
        width > MAX_SIDE || height > MAX_SIDE || u64::from(width) * u64::from(height) > MAX_PIXELS
    };
    if width == 0 || height == 0 {
        problems.push(Unsupported::Dimensions { width, height });
    } else if too_large {
        problems.push(Unsupported::TooLarge { width, height });
    }
    // 인터레이스는 디코딩할 때 디인터레이스한다(`crate::graph::fit`).
    let interlaced = matches!(video.field_order.as_deref(), Some("tt" | "bb" | "tb" | "bt"));
    // 정사각형이 아닌 픽셀은 보이는 크기로 늘려 쓴다(1440×1080, 4:3 픽셀 → 1920×1080).
    let pixel_aspect = video
        .sample_aspect_ratio
        .as_deref()
        .and_then(|s| s.split_once(':'))
        .and_then(|(n, d)| Some((n.parse::<u32>().ok()?, d.parse::<u32>().ok()?)))
        .filter(|&(n, d)| n > 0 && d > 0 && n != d)
        .filter(|&(n, d)| (1.0 / MAX_PIXEL_ASPECT..=MAX_PIXEL_ASPECT).contains(&(f64::from(n) / f64::from(d))));
    if let Some((n, d)) = pixel_aspect {
        width = ((f64::from(width) * f64::from(n) / f64::from(d) / 2.0).round() as u32) * 2;
    }
    let rotation = video
        .side_data_list
        .iter()
        .filter_map(|d| d.rotation)
        .chain(video.tags.get("rotate").and_then(|r| r.parse::<f64>().ok()))
        .map(|degrees| degrees.round() as i32)
        .find(|degrees| degrees % 360 != 0);
    // FFmpeg는 디코딩할 때 회전 정보대로 프레임을 돌린다(autorotate). 크기는 돌린 뒤의 것으로 둔다.
    match rotation.map(|degrees| degrees.rem_euclid(360)) {
        None => {}
        Some(degrees @ (90 | 270)) => {
            std::mem::swap(&mut width, &mut height);
            notices.push(MediaNotice::Rotated {
                degrees: degrees as u32,
            });
        }
        Some(180) => notices.push(MediaNotice::Rotated { degrees: 180 }),
        Some(_) => problems.push(Unsupported::Rotated(rotation.unwrap_or_default())),
    }

    let info = VideoStreamInfo {
        index: video.index,
        codec,
        width,
        height,
        pix_fmt,
        color_space: video.color_space.clone().filter(|c| c != "unknown"),
        hdr,
        interlaced,
        pixel_aspect,
    };
    if still {
        let (num, den) = *STILL_RATE.lock().unwrap();
        return (info, FrameRate::new(num, den), 0);
    }

    let frame_rate = frame_rate(video, interlaced, problems, notices);
    let time_base = video
        .time_base
        .as_deref()
        .and_then(parse_ratio)
        .filter(|(n, d)| *n > 0 && *d > 0);
    let mut frame_count = 0;
    if let Some(rate) = frame_rate {
        frame_count = end_on_grid(video, time_base, format, format_start_us, rate, true).unwrap_or(0);
        if frame_count <= 0 {
            problems.push(Unsupported::Duration);
        }
        if let Some(late) = late_start_us(video, time_base, format_start_us)
            && rate.units_to_frame(late, 1_000_000) >= 1
        {
            notices.push(MediaNotice::VideoStartsLate {
                millis: (late / 1000) as u32,
            });
        }
    }
    (info, frame_rate, frame_count)
}

/// PQ 영상을 SDR로 바꿀 때 기준으로 삼는 최대 밝기: MaxCLL, 없으면 마스터링 디스플레이의
/// 최대 밝기, 둘 다 없으면 1000cd/m². 203~10000으로 제한한다(FilmCraft와 같다).
fn pq_peak_nits(video: &ProbeStream) -> u32 {
    let content = video
        .side_data_list
        .iter()
        .filter_map(|d| d.max_content)
        .find(|n| *n > 0);
    let mastering = || {
        video
            .side_data_list
            .iter()
            .filter_map(|d| parse_ratio(d.max_luminance.as_deref()?))
            .filter(|(n, d)| *n > 0 && *d > 0)
            .map(|(n, d)| (n as f64 / d as f64).round() as u32)
            .next()
    };
    content
        .or_else(mastering)
        .unwrap_or(crate::hdr::DEFAULT_PQ_PEAK_NITS)
        .clamp(203, 10_000)
}

/// 명목 프레임레이트를 읽는다. 평균과 다르면(가변 프레임레이트) 알리고 명목 격자에 맞춰 쓴다.
/// 휴대폰의 가변 프레임레이트는 대개 어두울 때 프레임을 덜 찍는 것이라, 명목 격자에서는
/// 빠진 자리를 앞 프레임으로 채우게 되고 재생 시각은 그대로다.
///
/// 인터레이스 영상은 명목값이 필드 레이트(프레임 레이트의 두 배)로 기록된 경우가 많다
/// (1080i H.264의 59.94와 29.97). 그때는 평균인 프레임 레이트를 쓴다.
fn frame_rate(
    video: &ProbeStream,
    interlaced: bool,
    problems: &mut Vec<Unsupported>,
    notices: &mut Vec<MediaNotice>,
) -> Option<FrameRate> {
    let nominal_text = video.r_frame_rate.clone().unwrap_or_default();
    let nominal = parse_ratio(&nominal_text).filter(|(n, d)| *n > 0 && *d > 0);
    let rate = nominal.and_then(|(n, d)| FrameRate::new(u32::try_from(n).ok()?, u32::try_from(d).ok()?));
    let Some(rate) = rate.filter(|r| (1.0..=240.0).contains(&r.as_f64())) else {
        problems.push(Unsupported::FrameRate(nominal_text));
        return None;
    };
    let average_text = video.avg_frame_rate.clone().unwrap_or_default();
    let average =
        parse_ratio(&average_text).and_then(|(n, d)| FrameRate::new(u32::try_from(n).ok()?, u32::try_from(d).ok()?));
    if let Some(average) = average
        && interlaced
        && (rate.as_f64() - 2.0 * average.as_f64()).abs() <= rate.as_f64() * VFR_TOLERANCE
    {
        return Some(average);
    }
    if let Some(average) = average
        && (rate.as_f64() - average.as_f64()).abs() > rate.as_f64() * VFR_TOLERANCE
    {
        notices.push(MediaNotice::VariableFrameRate { average });
    }
    Some(rate)
}

/// 컨테이너 시작을 0으로 둔 `rate` 격자에서 스트림이 끝나는 칸 번호. `count_frames`이면
/// 길이 정보가 없을 때 프레임 수(`nb_frames`)를 쓴다(소리 스트림의 `nb_frames`는 패킷 수라 쓰지 않는다).
fn end_on_grid(
    video: &ProbeStream,
    time_base: Option<(i64, i64)>,
    format: Option<&ProbeFormat>,
    format_start_us: i64,
    rate: FrameRate,
    count_frames: bool,
) -> Option<i64> {
    let (num, den) = (i128::from(rate.num()), i128::from(rate.den()));
    if let (Some((tb_num, tb_den)), Some(duration_ts)) = (time_base, video.duration_ts) {
        // 끝 시각 = (start_pts + duration_ts) × time_base − 컨테이너 시작. 정수로만 계산한다.
        let end_ticks = i128::from(video.start_pts.unwrap_or(0)) + i128::from(duration_ts);
        let n = (end_ticks * i128::from(tb_num) * 1_000_000 - i128::from(format_start_us) * i128::from(tb_den)) * num;
        let d = i128::from(tb_den) * 1_000_000 * den;
        return Some(round_div(n, d));
    }
    if let Some(frames) = video
        .nb_frames
        .as_deref()
        .filter(|_| count_frames)
        .and_then(|n| n.parse::<i64>().ok())
    {
        let lead = late_start_us(video, time_base, format_start_us)
            .map_or(0, |us| round_div(i128::from(us) * num, 1_000_000 * den));
        return Some(frames + lead);
    }
    let duration_us = format.and_then(|f| f.duration.as_deref()).and_then(parse_micros)?;
    Some(round_div(i128::from(duration_us) * num, 1_000_000 * den))
}

/// 스트림이 컨테이너 시작보다 얼마나 늦게 시작하는지(마이크로초). 늦지 않으면 `None`.
fn late_start_us(stream: &ProbeStream, time_base: Option<(i64, i64)>, format_start_us: i64) -> Option<i64> {
    let (tb_num, tb_den) = time_base?;
    let start_us = round_div(
        i128::from(stream.start_pts?) * i128::from(tb_num) * 1_000_000,
        i128::from(tb_den),
    );
    Some(start_us - format_start_us).filter(|late| *late > 0)
}

fn round_div(n: i128, d: i128) -> i64 {
    (2 * n + d).div_euclid(2 * d) as i64
}

fn parse_ratio(text: &str) -> Option<(i64, i64)> {
    let (n, d) = text.split_once('/')?;
    Some((n.trim().parse().ok()?, d.trim().parse().ok()?))
}

/// `"12.345678"` 같은 십진 초를 마이크로초로 바꾼다. 부동소수점을 거치지 않는다.
fn parse_micros(text: &str) -> Option<i64> {
    let text = text.trim();
    let (negative, digits) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text),
    };
    let (whole, fraction) = digits.split_once('.').unwrap_or((digits, ""));
    if whole.is_empty() || !whole.bytes().chain(fraction.bytes()).all(|b| b.is_ascii_digit()) {
        return None;
    }
    let mut micros: i64 = whole.parse::<i64>().ok()?.checked_mul(1_000_000)?;
    let padded: String = fraction.chars().chain(std::iter::repeat('0')).take(6).collect();
    micros += padded.parse::<i64>().ok()?;
    Some(if negative { -micros } else { micros })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    /// ffmpeg가 만든 30fps·12초 H.264/AAC MP4의 ffprobe 출력(필요한 필드만).
    fn base() -> Value {
        json!({
            "streams": [
                {
                    "index": 0, "codec_name": "h264", "codec_type": "video",
                    "width": 320, "height": 180, "pix_fmt": "yuv420p", "field_order": "progressive",
                    "r_frame_rate": "30/1", "avg_frame_rate": "30/1", "time_base": "1/15360",
                    "start_pts": 0, "duration_ts": 184320, "nb_frames": "360",
                    "disposition": { "attached_pic": 0 }
                },
                {
                    "index": 1, "codec_name": "aac", "codec_type": "audio",
                    "sample_rate": "48000", "channels": 2, "time_base": "1/48000",
                    "start_pts": 0, "duration_ts": 576000
                }
            ],
            "format": { "format_name": "mov,mp4,m4a,3gp,3g2,mj2", "start_time": "0.000000", "duration": "12.000000" }
        })
    }

    fn run(value: &Value) -> Result<MediaInfo, ProbeError> {
        interpret(&value.to_string(), PathBuf::from("/videos/테스트 영상.mp4"))
    }

    fn reasons(value: &Value) -> Vec<Unsupported> {
        match run(value) {
            Err(ProbeError::Unsupported(reasons)) => reasons,
            other => panic!("expected an unsupported input, got {other:?}"),
        }
    }

    #[test]
    fn sound_that_outlasts_the_picture_sets_the_length() {
        let frames = |audio_ts: i64| {
            let mut v = base();
            v["streams"][1]["duration_ts"] = json!(audio_ts);
            run(&v).unwrap().frame_count
        };
        // 그림은 12초, 소리는 14초.
        assert_eq!(frames(14 * 48_000), 420);
        // 마지막 AAC 패킷이 채운 만큼(21ms)과 더 짧은 소리는 길이를 바꾸지 않는다.
        assert_eq!(frames(12 * 48_000 + 1024), 360);
        assert_eq!(frames(10 * 48_000), 360);
        // 길이를 모르는 소리는 보지 않는다.
        let mut v = base();
        v["streams"][1].as_object_mut().unwrap().remove("duration_ts");
        assert_eq!(run(&v).unwrap().frame_count, 360);
    }

    #[test]
    fn a_counted_mp3_length_replaces_only_a_wrong_estimate() {
        assert_eq!(real_mp3_length(2_400_000, 2_646_144), 2_646_144);
        assert_eq!(real_mp3_length(2_646_000, 2_648_448), 2_646_000);
        assert_eq!(real_mp3_length(2_646_000, 0), 2_646_000);
    }

    #[test]
    fn accepts_plain_h264_aac_mp4() {
        let info = run(&base()).unwrap();
        assert_eq!(info.path, PathBuf::from("/videos/테스트 영상.mp4"));
        assert_eq!(info.frame_rate, FrameRate::new(30, 1).unwrap());
        assert_eq!(info.frame_count, 360);
        assert_eq!(
            (
                info.video.as_ref().unwrap().index,
                info.video.as_ref().unwrap().width,
                info.video.as_ref().unwrap().height
            ),
            (0, 320, 180)
        );
        assert_eq!(info.video.as_ref().unwrap().color_space, None);
        let audio = info.audio.unwrap();
        assert_eq!((audio.index, audio.sample_rate, audio.channels), (1, 48_000, 2));
        assert!(info.notices.is_empty());
    }

    #[test]
    fn keeps_ntsc_rate_exact() {
        let mut v = base();
        v["streams"][0]["r_frame_rate"] = json!("30000/1001");
        v["streams"][0]["avg_frame_rate"] = json!("30000/1001");
        v["streams"][0]["time_base"] = json!("1/30000");
        v["streams"][0]["duration_ts"] = json!(360_360);
        let info = run(&v).unwrap();
        assert_eq!((info.frame_rate.num(), info.frame_rate.den()), (30000, 1001));
        assert_eq!(info.frame_count, 360);
    }

    #[test]
    fn video_without_audio_is_fine() {
        let mut v = base();
        v["streams"].as_array_mut().unwrap().pop();
        let info = run(&v).unwrap();
        assert!(info.audio.is_none());
    }

    #[test]
    fn cover_art_is_not_the_video_stream() {
        let mut v = base();
        let cover =
            json!({ "index": 2, "codec_name": "mjpeg", "codec_type": "video", "disposition": { "attached_pic": 1 } });
        v["streams"].as_array_mut().unwrap().insert(0, cover);
        let info = run(&v).unwrap();
        assert_eq!(info.video.as_ref().unwrap().index, 0);
        assert_eq!(info.video.as_ref().unwrap().codec, "h264");
    }

    #[test]
    fn rejects_each_unsupported_property() {
        let cases: Vec<(&str, usize, &str, Value, Unsupported)> = vec![
            (
                "codec",
                0,
                "codec_name",
                json!("wmv3"),
                Unsupported::VideoCodec("wmv3".into()),
            ),
            ("pixel format", 0, "pix_fmt", json!("unknown"), Unsupported::PixelFormat),
            (
                "no size",
                0,
                "width",
                json!(0),
                Unsupported::Dimensions { width: 0, height: 180 },
            ),
            (
                "no rate",
                0,
                "r_frame_rate",
                json!("0/0"),
                Unsupported::FrameRate("0/0".into()),
            ),
            (
                "too fast",
                0,
                "r_frame_rate",
                json!("1000/1"),
                Unsupported::FrameRate("1000/1".into()),
            ),
            (
                "audio codec",
                1,
                "codec_name",
                json!("wmav2"),
                Unsupported::AudioCodec("wmav2".into()),
            ),
            ("audio rate", 1, "sample_rate", json!("0"), Unsupported::AudioFormat),
        ];
        for (name, stream, key, value, expected) in cases {
            let mut v = base();
            v["streams"][stream][key] = value;
            let got = reasons(&v);
            assert!(got.contains(&expected), "{name}: {got:?}");
        }
    }

    #[test]
    fn accepts_what_filmcraft_reads() {
        for container in [
            "mov,mp4,m4a,3gp,3g2,mj2",
            "matroska,webm",
            "avi",
            "mxf",
            "mpegts",
            "mpeg",
            "ogg",
        ] {
            let mut v = base();
            v["format"]["format_name"] = json!(container);
            assert!(run(&v).is_ok(), "{container}");
        }
        for codec in VIDEO_CODECS {
            let mut v = base();
            v["streams"][0]["codec_name"] = json!(codec);
            assert!(run(&v).is_ok(), "{codec}");
        }
        for codec in AUDIO_CODECS.iter().chain(&["pcm_s16le", "pcm_s24be", "pcm_f32le"]) {
            let mut v = base();
            v["streams"][1]["codec_name"] = json!(codec);
            assert!(run(&v).is_ok(), "{codec}");
        }
        // 크로마 방식과 비트 깊이는 가리지 않는다(카메라의 4:2:2 10비트, ProRes 4444 12비트 등).
        for pix_fmt in ["yuv422p10le", "yuv444p12le", "yuva444p12le", "yuvj422p", "gbrp10le"] {
            let mut v = base();
            v["streams"][0]["pix_fmt"] = json!(pix_fmt);
            assert!(run(&v).is_ok(), "{pix_fmt}");
        }
    }

    #[test]
    fn interlacing_and_pixel_aspect_are_recorded_for_decoding() {
        let mut v = base();
        v["streams"][0]["field_order"] = json!("tt");
        let info = run(&v).unwrap();
        assert!(info.video.as_ref().unwrap().interlaced);
        assert!(info.notices.is_empty());
        let mut v = base();
        v["streams"][0]["field_order"] = json!("progressive");
        assert!(!run(&v).unwrap().video.unwrap().interlaced);
        // 1080i H.264: 명목값이 필드 레이트면 프레임 레이트를 쓴다.
        let mut v = base();
        v["streams"][0]["field_order"] = json!("tt");
        v["streams"][0]["r_frame_rate"] = json!("60000/1001");
        v["streams"][0]["avg_frame_rate"] = json!("30000/1001");
        v["streams"][0]["time_base"] = json!("1/30000");
        v["streams"][0]["duration_ts"] = json!(360_360);
        let info = run(&v).unwrap();
        assert_eq!(info.frame_rate, FrameRate::new(30000, 1001).unwrap());
        assert_eq!(info.frame_count, 360);
        assert!(info.notices.is_empty(), "{:?}", info.notices);

        // 4:3 픽셀의 1440×1080(HDV)은 1920×1080으로 보인다.
        let mut v = base();
        v["streams"][0]["width"] = json!(1440);
        v["streams"][0]["height"] = json!(1080);
        v["streams"][0]["sample_aspect_ratio"] = json!("4:3");
        let info = run(&v).unwrap();
        assert_eq!(
            (info.video.as_ref().unwrap().width, info.video.as_ref().unwrap().height),
            (1920, 1080)
        );
        assert_eq!(info.video.as_ref().unwrap().pixel_aspect, Some((4, 3)));
        // DV NTSC 와이드(720×480, 32:27)는 짝수로 맞춰 854×480.
        let mut v = base();
        v["streams"][0]["width"] = json!(720);
        v["streams"][0]["height"] = json!(480);
        v["streams"][0]["sample_aspect_ratio"] = json!("32:27");
        assert_eq!(run(&v).unwrap().video.unwrap().width, 854);
        // 1:1, 알 수 없음(0:1), 터무니없는 비율은 정사각형으로 둔다.
        for sar in ["1:1", "0:1", "100:1"] {
            let mut v = base();
            v["streams"][0]["sample_aspect_ratio"] = json!(sar);
            let info = run(&v).unwrap();
            assert_eq!(
                (
                    info.video.as_ref().unwrap().width,
                    info.video.as_ref().unwrap().pixel_aspect
                ),
                (320, None),
                "{sar}"
            );
        }
    }

    #[test]
    fn accepts_phone_video() {
        // 휴대폰에서 흔한 HEVC 10비트 SDR.
        let mut v = base();
        v["streams"][0]["codec_name"] = json!("hevc");
        v["streams"][0]["pix_fmt"] = json!("yuv420p10le");
        v["streams"][0]["color_transfer"] = json!("bt709");
        let info = run(&v).unwrap();
        assert_eq!(
            (
                info.video.as_ref().unwrap().codec.as_str(),
                info.video.as_ref().unwrap().pix_fmt.as_str()
            ),
            ("hevc", "yuv420p10le")
        );
        assert!(info.notices.is_empty());
    }

    #[test]
    fn hdr_is_accepted_and_tone_mapped() {
        let mut v = base();
        v["streams"][0]["codec_name"] = json!("hevc");
        v["streams"][0]["pix_fmt"] = json!("yuv420p10le");
        v["streams"][0]["color_transfer"] = json!("arib-std-b67");
        let info = run(&v).unwrap();
        assert_eq!(info.video.as_ref().unwrap().hdr, Some(Hdr::Hlg));
        assert_eq!(info.notices, [MediaNotice::ToneMapped { hdr: Hdr::Hlg }]);

        let pq = |side_data: Value| {
            let mut v = base();
            v["streams"][0]["color_transfer"] = json!("smpte2084");
            v["streams"][0]["side_data_list"] = side_data;
            run(&v).unwrap().video.unwrap().hdr
        };
        let peak = |nits| Some(Hdr::Pq { peak_nits: nits });
        // 메타데이터가 없으면 1000cd/m².
        assert_eq!(pq(json!([])), peak(1000));
        // MaxCLL이 마스터링 디스플레이보다 먼저다.
        let mastering = json!({ "side_data_type": "Mastering display metadata", "max_luminance": "40000000/10000" });
        let content = json!({ "side_data_type": "Content light level metadata", "max_content": 1500 });
        assert_eq!(pq(json!([mastering.clone()])), peak(4000));
        assert_eq!(pq(json!([mastering, content])), peak(1500));
        // 기준 흰색보다 어두운 값은 믿지 않는다.
        assert_eq!(
            pq(json!([{ "side_data_type": "Content light level metadata", "max_content": 100 }])),
            peak(203)
        );
        // SDR 전송 특성은 HDR이 아니다.
        let mut v = base();
        v["streams"][0]["color_transfer"] = json!("bt709");
        assert_eq!(run(&v).unwrap().video.unwrap().hdr, None);
    }

    #[test]
    fn variable_frame_rate_is_conformed_to_the_nominal_rate() {
        // 실제 VFR 파일에서 얻은 값.
        let mut v = base();
        v["streams"][0]["avg_frame_rate"] = json!("1290/173");
        let info = run(&v).unwrap();
        assert_eq!(info.frame_rate, FrameRate::new(30, 1).unwrap());
        assert_eq!(info.frame_count, 360);
        assert_eq!(
            info.notices,
            [MediaNotice::VariableFrameRate {
                average: FrameRate::new(1290, 173).unwrap()
            }]
        );
        // 평균이 명목값과 0.5% 안에서 다르면 알리지 않는다.
        let mut v = base();
        v["streams"][0]["avg_frame_rate"] = json!("2997/100");
        assert!(run(&v).unwrap().notices.is_empty());
    }

    #[test]
    fn the_start_timecode_is_read_from_the_video_stream_or_the_container() {
        assert_eq!(run(&base()).unwrap().timecode, None);
        let mut v = base();
        v["streams"][0]["tags"] = json!({ "timecode": "01:00:10;02" });
        assert_eq!(run(&v).unwrap().timecode.as_deref(), Some("01:00:10;02"));
        let mut v = base();
        v["format"]["tags"] = json!({ "timecode": "10:00:00:00" });
        assert_eq!(run(&v).unwrap().timecode.as_deref(), Some("10:00:00:00"));
        // 읽을 수 없는 값은 없는 것으로 본다.
        let mut v = base();
        v["format"]["tags"] = json!({ "timecode": "soon" });
        assert_eq!(run(&v).unwrap().timecode, None);
    }

    #[test]
    fn right_angle_rotation_turns_the_picture() {
        let mut v = base();
        v["streams"][0]["side_data_list"] = json!([{ "side_data_type": "Display Matrix", "rotation": -90 }]);
        let info = run(&v).unwrap();
        assert_eq!(
            (info.video.as_ref().unwrap().width, info.video.as_ref().unwrap().height),
            (180, 320),
            "shown upright"
        );
        assert_eq!(info.notices, [MediaNotice::Rotated { degrees: 270 }]);
        let mut v = base();
        v["streams"][0]["tags"] = json!({ "rotate": "180" });
        let info = run(&v).unwrap();
        assert_eq!(
            (info.video.as_ref().unwrap().width, info.video.as_ref().unwrap().height),
            (320, 180)
        );
        assert_eq!(info.notices, [MediaNotice::Rotated { degrees: 180 }]);
        // 직각이 아닌 회전은 받지 않는다.
        let mut v = base();
        v["streams"][0]["side_data_list"] = json!([{ "side_data_type": "Display Matrix", "rotation": 45 }]);
        assert_eq!(reasons(&v), [Unsupported::Rotated(45)]);
        // 회전값 0은 회전이 아니다.
        let mut v = base();
        v["streams"][0]["side_data_list"] = json!([{ "side_data_type": "Display Matrix", "rotation": -0.0 }]);
        assert!(run(&v).unwrap().notices.is_empty());
    }

    #[test]
    fn rejects_other_containers_and_files_without_streams() {
        let mut v = base();
        v["format"]["format_name"] = json!("flv");
        assert_eq!(reasons(&v), [Unsupported::Container("flv".into())]);
        let mut v = base();
        v["streams"] = json!([]);
        assert_eq!(reasons(&v), [Unsupported::NoStreams]);
    }

    /// 소리 파일(WAV, 44.1kHz, 2.5초)의 ffprobe 출력.
    fn wav() -> Value {
        json!({
            "streams": [{
                "index": 0, "codec_name": "pcm_s16le", "codec_type": "audio",
                "sample_rate": "44100", "channels": 2, "time_base": "1/44100",
                "start_pts": 0, "duration_ts": 110250
            }],
            "format": { "format_name": "wav", "start_time": "0.000000", "duration": "2.500000" }
        })
    }

    #[test]
    fn sound_files_count_samples() {
        let info = run(&wav()).unwrap();
        assert_eq!(info.kind, MediaKind::AudioOnly);
        assert!(info.video.is_none());
        assert_eq!(
            (info.frame_rate, info.frame_count),
            (FrameRate::new(44_100, 1).unwrap(), 110_250)
        );
        assert!(info.notices.is_empty());
        // MP3는 시간 단위가 샘플이 아니어도 샘플 수로 센다. 표지 그림은 영상이 아니다.
        let mut v = wav();
        v["format"]["format_name"] = json!("mp3");
        v["streams"][0]["codec_name"] = json!("mp3");
        v["streams"][0]["time_base"] = json!("1/14112000");
        v["streams"][0]["duration_ts"] = json!(35_280_000);
        let cover =
            json!({ "index": 1, "codec_name": "mjpeg", "codec_type": "video", "disposition": { "attached_pic": 1 } });
        v["streams"].as_array_mut().unwrap().push(cover);
        let info = run(&v).unwrap();
        assert_eq!((info.kind, info.frame_count), (MediaKind::AudioOnly, 110_250));
        // M4A의 nb_frames는 패킷 수라 길이로 쓰지 않는다.
        let mut v = wav();
        v["format"]["format_name"] = json!("mov,mp4,m4a,3gp,3g2,mj2");
        v["streams"][0]["codec_name"] = json!("aac");
        v["streams"][0].as_object_mut().unwrap().remove("duration_ts");
        v["streams"][0]["nb_frames"] = json!("109");
        assert_eq!(run(&v).unwrap().frame_count, 110_250);
        for container in ["flac", "aiff", "ogg"] {
            let mut v = wav();
            v["format"]["format_name"] = json!(container);
            assert!(run(&v).is_ok(), "{container}");
        }
    }

    /// 사진(PNG, 홀수 크기)의 ffprobe 출력.
    fn png() -> Value {
        json!({
            "streams": [{
                "index": 0, "codec_name": "png", "codec_type": "video", "width": 1001, "height": 667,
                "pix_fmt": "rgba", "r_frame_rate": "25/1", "avg_frame_rate": "25/1", "time_base": "1/25"
            }],
            "format": { "format_name": "png_pipe" }
        })
    }

    #[test]
    fn stills_have_no_length_and_any_size() {
        let info = run(&png()).unwrap();
        assert_eq!(info.kind, MediaKind::Still);
        assert_eq!(
            (info.frame_rate, info.frame_count),
            (FrameRate::new(30_000, 1001).unwrap(), 0)
        );
        let video = info.video.unwrap();
        assert_eq!((video.width, video.height, video.pix_fmt.as_str()), (1001, 667, "rgba"));
        for (container, codec) in [
            ("image2", "mjpeg"),
            ("jpeg_pipe", "mjpeg"),
            ("tiff_pipe", "tiff"),
            ("bmp_pipe", "bmp"),
            ("webp_pipe", "webp"),
        ] {
            let mut v = png();
            v["format"]["format_name"] = json!(container);
            v["streams"][0]["codec_name"] = json!(codec);
            assert_eq!(run(&v).unwrap().kind, MediaKind::Still, "{container}");
        }
        // 한 장짜리 GIF는 사진, 여러 장이면 영상.
        let gif = |frames: &str| {
            let mut v = png();
            v["format"]["format_name"] = json!("gif");
            v["streams"][0]["codec_name"] = json!("gif");
            v["streams"][0]["nb_frames"] = json!(frames);
            v["streams"][0]["r_frame_rate"] = json!("10/1");
            v["streams"][0]["avg_frame_rate"] = json!("10/1");
            v["streams"][0]["time_base"] = json!("1/100");
            v["streams"][0]["duration_ts"] = json!(200);
            run(&v).unwrap()
        };
        assert_eq!(gif("1").kind, MediaKind::Still);
        let animated = gif("20");
        assert_eq!((animated.kind, animated.frame_count), (MediaKind::Movie, 20));
        // 아주 큰 사진은 받지 않는다. 영상 코덱의 사진도 받지 않는다.
        let mut v = png();
        v["streams"][0]["width"] = json!(20_000);
        assert!(matches!(reasons(&v)[..], [Unsupported::TooLarge { .. }]));
        let mut v = png();
        v["streams"][0]["codec_name"] = json!("exr");
        assert_eq!(reasons(&v), [Unsupported::VideoCodec("exr".into())]);
    }

    #[test]
    fn reports_every_problem_at_once() {
        let mut v = base();
        v["streams"][0]["codec_name"] = json!("wmv3");
        v["streams"][0]["pix_fmt"] = json!("unknown");
        v["streams"][1]["codec_name"] = json!("wmav2");
        assert_eq!(reasons(&v).len(), 3);
    }

    #[test]
    fn zero_length_video_is_rejected() {
        let mut v = base();
        v["streams"][0]["duration_ts"] = json!(0);
        assert_eq!(reasons(&v), [Unsupported::Duration]);
    }

    #[test]
    fn falls_back_when_stream_duration_is_missing() {
        let mut v = base();
        v["streams"][0].as_object_mut().unwrap().remove("duration_ts");
        assert_eq!(run(&v).unwrap().frame_count, 360);
        v["streams"][0].as_object_mut().unwrap().remove("nb_frames");
        v["format"]["duration"] = json!("11.5");
        v["streams"][1]["duration_ts"] = json!(552_000);
        assert_eq!(run(&v).unwrap().frame_count, 345);
        v["format"].as_object_mut().unwrap().remove("duration");
        assert_eq!(reasons(&v), [Unsupported::Duration]);
    }

    #[test]
    fn late_streams_extend_the_grid_and_are_noticed() {
        // 영상이 0.5초 늦게 시작: 격자는 컨테이너 시작부터 세므로 15프레임이 앞에 붙는다.
        let mut v = base();
        v["streams"][0]["start_pts"] = json!(7680);
        let info = run(&v).unwrap();
        assert_eq!(info.frame_count, 375);
        assert_eq!(info.notices, [MediaNotice::VideoStartsLate { millis: 500 }]);

        // 오디오가 0.25초 늦게 시작: 소리가 끝나는 12.25초까지가 길이다.
        let mut v = base();
        v["streams"][1]["start_pts"] = json!(12_000);
        let info = run(&v).unwrap();
        assert_eq!(info.frame_count, 368);
        assert_eq!(info.notices, [MediaNotice::AudioStartsLate { millis: 250 }]);

        // 컨테이너 자체가 0이 아닌 시각에서 시작해도 상대 시각으로 센다.
        let mut v = base();
        v["format"]["start_time"] = json!("1.000000");
        v["streams"][0]["start_pts"] = json!(15_360);
        v["streams"][1]["start_pts"] = json!(48_000);
        let info = run(&v).unwrap();
        assert_eq!(info.frame_count, 360);
        assert!(info.notices.is_empty());
    }

    #[test]
    fn extra_audio_streams_are_noticed() {
        let mut v = base();
        let second = v["streams"][1].clone();
        v["streams"].as_array_mut().unwrap().push(second);
        assert_eq!(
            run(&v).unwrap().notices,
            [MediaNotice::ExtraAudioStreamsIgnored { ignored: 1 }]
        );
    }

    #[test]
    fn garbage_output_is_unreadable() {
        assert!(matches!(
            interpret("not json", PathBuf::new()),
            Err(ProbeError::Unreadable { .. })
        ));
        assert_eq!(
            reasons(&json!({})),
            [Unsupported::Container(String::new()), Unsupported::NoStreams]
        );
    }

    #[test]
    fn decimal_seconds_parse_without_floats() {
        assert_eq!(parse_micros("0.000000"), Some(0));
        assert_eq!(parse_micros("12.345678"), Some(12_345_678));
        assert_eq!(parse_micros("12.3456789"), Some(12_345_678));
        assert_eq!(parse_micros("1.5"), Some(1_500_000));
        assert_eq!(parse_micros("7"), Some(7_000_000));
        assert_eq!(parse_micros("-0.021333"), Some(-21_333));
        assert_eq!(parse_micros("N/A"), None);
        assert_eq!(parse_micros(""), None);
    }

    #[test]
    fn sources_larger_than_8k_are_rejected() {
        let with_size = |width: u32, height: u32| {
            let mut v = base();
            v["streams"][0]["width"] = json!(width);
            v["streams"][0]["height"] = json!(height);
            run(&v)
        };
        for (width, height) in [
            (3840, 2160),
            (5120, 2880),
            (7680, 4320),
            (8192, 4320),
            (4320, 7680),
            (1920, 1080),
        ] {
            assert!(with_size(width, height).is_ok(), "{width}x{height} should be accepted");
        }
        for (width, height) in [(10240, 4320), (8192, 8192), (8194, 2), (2, 16384)] {
            assert_eq!(
                with_size(width, height),
                Err(ProbeError::Unsupported(vec![Unsupported::TooLarge { width, height }])),
                "{width}x{height}"
            );
        }
    }

    /// ffprobe 자리에 놓을 가짜 프로그램. 주어진 셸 스크립트를 실행한다.
    #[cfg(unix)]
    fn fake_ffprobe(dir: &Path, script: &str) -> FfmpegTools {
        use std::os::unix::fs::PermissionsExt;
        let ffprobe = dir.join("ffprobe");
        fs::write(&ffprobe, format!("#!/bin/sh\n{script}\n")).unwrap();
        fs::set_permissions(&ffprobe, fs::Permissions::from_mode(0o755)).unwrap();
        FfmpegTools {
            ffmpeg: dir.join("ffmpeg"),
            ffprobe,
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_probe_that_hangs_times_out_and_leaves_no_process() {
        let dir = tempfile::tempdir().unwrap();
        // 끝나지 않는 검사: 자기 PID를 남기고 멈춰 있는다.
        let pid_file = dir.path().join("pid");
        let script = format!("echo $$ > '{}'; exec sleep 30", pid_file.display());
        let tools = fake_ffprobe(dir.path(), &script);
        // 운영체제가 새 실행 파일을 처음 띄울 때 검사하느라 늦게 시작할 수 있어 여유를 둔다.
        let timeout = Duration::from_secs(2);
        let started = std::time::Instant::now();
        let result = probe_with_timeout(&tools, &tools.ffprobe, &AtomicBool::new(false), timeout);
        assert_eq!(result, Err(ProbeError::TimedOut));
        assert!(started.elapsed() < Duration::from_secs(10));
        let pid = fs::read_to_string(&pid_file).expect("the fake ffprobe started");
        let alive = std::process::Command::new("kill")
            .args(["-0", pid.trim()])
            .output()
            .unwrap();
        assert!(
            !alive.status.success(),
            "the hung ffprobe (pid {}) is still running",
            pid.trim()
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_probe_can_be_cancelled() {
        use std::sync::Arc;
        use std::sync::atomic::Ordering;

        let dir = tempfile::tempdir().unwrap();
        let tools = fake_ffprobe(dir.path(), "exec sleep 30");
        let cancel = Arc::new(AtomicBool::new(false));
        let canceller = {
            let cancel = cancel.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(100));
                cancel.store(true, Ordering::Release);
            })
        };
        let started = std::time::Instant::now();
        let result = probe_cancellable(&tools, &tools.ffprobe, &cancel);
        canceller.join().unwrap();
        assert_eq!(result, Err(ProbeError::Cancelled));
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[cfg(unix)]
    #[test]
    fn runaway_probe_output_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let tools = fake_ffprobe(dir.path(), "exec yes '{\"streams\": []}'");
        let result = probe(&tools, &tools.ffprobe);
        assert!(
            matches!(&result, Err(ProbeError::Unreadable { detail }) if detail.contains("bytes of metadata")),
            "{result:?}"
        );
    }
}
