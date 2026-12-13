//! 다른 편집 프로그램과 주고받는 타임라인 문서: Final Cut Pro 7 XML(`xmeml`, 프리미어 프로가 읽고 쓰는 것),
//! FCPXML, OpenTimelineIO(`.otio`). 형식과 대응은 FilmCraft(`crates/interchange/src/fcp7.rs`, `fcpxml.rs`,
//! `otio.rs`, `common.rs`)를 따른다.
//!
//! 시퀀스는 먼저 [`Timeline`](트랙마다 클립과 전환, 시퀀스 마커, 쓰인 파일)으로 바꾸고, 형식마다 그것을 쓰고 읽는다.
//! 담는 것은 파일 클립의 자리·원본 시작·속도(역방향, 프레임 고정)·켜짐·연결·오디오 채널, 트랙의 켜짐과 잠금,
//! 전환(교차 디졸브, 검정으로 물들이기, 오디오 전환 세 가지), 시퀀스 마커다. 효과·키프레임·그래픽·합성 항목·중첩
//! 시퀀스·자막은 담지 않고 알린다. 파일은 읽고 쓰지 않는다(앱이 한다).

pub mod aaf;
mod cfb;
pub mod comp;
pub mod fcp7;
pub mod fcpxml;
pub mod omf;
pub mod otio;
pub mod pcm;
pub(crate) mod xml;

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use katarina_i18n::{t, tf};

use crate::label::Label;
use crate::marker::Marker;
use crate::model::{
    AssetId, AudioStreamInfo, ClipId, LinkId, MarkerId, MediaAsset, MediaInfo, MediaKind, TransitionId, VideoStreamInfo,
};
use crate::speed::{FULL_SPEED, Pace, SPEED_RANGE};
use crate::time::{FrameRate, SeqFrame, TICKS_PER_SECOND, Tick};
use crate::timeline::{Clip, Ids, OutputSettings, Sequence, TrackKind, Transition, TransitionKind};

/// 문서 형식.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Format {
    Fcp7Xml,
    Fcpxml,
    Otio,
}

impl Format {
    pub const ALL: [Format; 3] = [Format::Fcp7Xml, Format::Fcpxml, Format::Otio];

    pub fn extension(self) -> &'static str {
        match self {
            Format::Fcp7Xml => "xml",
            Format::Fcpxml => "fcpxml",
            Format::Otio => "otio",
        }
    }

    /// 파일 대화상자와 메뉴에 보이는 이름.
    pub fn name(self) -> &'static str {
        match self {
            Format::Fcp7Xml => "Final Cut Pro XML",
            Format::Fcpxml => "FCPXML",
            Format::Otio => "OpenTimelineIO",
        }
    }

    /// 확장자로 고른 형식.
    pub fn of(path: &Path) -> Option<Format> {
        let ext = path.extension()?.to_str()?;
        Format::ALL
            .into_iter()
            .find(|f| f.extension().eq_ignore_ascii_case(ext))
    }

    pub fn write(self, timeline: &Timeline) -> String {
        match self {
            Format::Fcp7Xml => fcp7::write(timeline),
            Format::Fcpxml => fcpxml::write(timeline),
            Format::Otio => otio::write(timeline),
        }
    }

    /// 이 형식이 담지 못해 내보낼 때 빠지는 것.
    pub fn losses(self, timeline: &Timeline) -> Vec<String> {
        let mut out = Vec::new();
        if timeline.audio.iter().flat_map(|l| &l.clips).any(|c| c.gain.is_some()) {
            out.push(tf!("{format}에는 클립 볼륨을 쓰지 않습니다.", format = self.name()));
        }
        if self != Format::Fcpxml {
            return out;
        }
        let lanes = || timeline.video.iter().chain(&timeline.audio);
        if timeline
            .video
            .iter()
            .skip(1)
            .chain(&timeline.audio)
            .any(|l| !l.fades.is_empty())
        {
            out.push(t!("FCPXML에는 V1의 전환만 씁니다. 다른 트랙의 전환은 빠졌습니다.").into());
        }
        if timeline
            .audio
            .iter()
            .flat_map(|l| &l.clips)
            .any(|c| c.channel.is_some())
        {
            out.push(t!("FCPXML에는 클립의 오디오 채널 선택을 쓰지 않습니다.").into());
        }
        if lanes().any(|l| !l.enabled || l.locked) {
            out.push(t!("FCPXML에는 트랙이 없어 트랙 끄기·잠금이 빠졌습니다.").into());
        }
        out
    }

    /// 문서를 읽는다. 상대 경로의 파일은 문서 폴더 `base`에서 찾는다. 읽지 못한 것과 바꾼 것은 경고로 돌려준다.
    pub fn read(self, text: &str, base: &Path) -> Result<(Timeline, Vec<String>), String> {
        let mut warnings = Vec::new();
        let mut timeline = match self {
            Format::Fcp7Xml => fcp7::read(text, base, &mut warnings)?,
            Format::Fcpxml => fcpxml::read(text, base, &mut warnings)?,
            Format::Otio => otio::read(text, base, &mut warnings)?,
        };
        timeline.tidy(&mut warnings);
        warnings.dedup();
        Ok((timeline, warnings))
    }
}

/// 한 시퀀스.
#[derive(Clone, Debug, PartialEq)]
pub struct Timeline {
    pub name: String,
    pub rate: FrameRate,
    pub width: u32,
    pub height: u32,
    pub sample_rate: u32,
    pub media: Vec<Media>,
    /// V1부터.
    pub video: Vec<Lane>,
    /// A1부터.
    pub audio: Vec<Lane>,
    pub markers: Vec<Mark>,
}

// 편집 명령에 들어간다. 속도는 읽을 때 유한한 값으로 고친다([`Timeline::tidy`]).
impl Eq for Timeline {}

/// 클립이 쓰는 파일.
#[derive(Clone, Debug, PartialEq)]
pub struct Media {
    pub path: PathBuf,
    pub name: String,
    pub kind: MediaKind,
    /// 파일의 프레임 레이트(소리만 있거나 사진이면 시퀀스 레이트).
    pub rate: FrameRate,
    pub length: Tick,
    /// 그림의 (가로, 세로).
    pub picture: Option<(u32, u32)>,
    /// 소리의 (샘플 레이트, 채널 수).
    pub sound: Option<(u32, u16)>,
}

impl Media {
    /// 파일이 없을 때 문서가 말한 대로의 정보(미디어 누락으로 보이고 미디어 연결로 찾을 수 있다).
    pub fn placeholder_info(&self) -> MediaInfo {
        let frames = self.rate.tick_to_frame(self.length).max(1);
        MediaInfo {
            path: self.path.clone(),
            kind: self.kind,
            frame_rate: self.rate,
            frame_count: frames,
            video: self.picture.map(|(width, height)| VideoStreamInfo {
                index: 0,
                codec: String::new(),
                width,
                height,
                pix_fmt: "yuv420p".into(),
                color_space: None,
                hdr: None,
                interlaced: false,
                pixel_aspect: None,
            }),
            audio: self.sound.map(|(sample_rate, channels)| AudioStreamInfo {
                index: u32::from(self.picture.is_some()),
                codec: String::new(),
                sample_rate,
                channels,
            }),
            notices: Vec::new(),
            timecode: None,
            synthetic: None,
            identity: None,
            image_sequence: None,
        }
    }
}

/// 트랙 하나.
#[derive(Clone, Debug, PartialEq)]
pub struct Lane {
    pub enabled: bool,
    pub locked: bool,
    pub clips: Vec<Item>,
    pub fades: Vec<Fade>,
}

impl Default for Lane {
    fn default() -> Self {
        Self {
            enabled: true,
            locked: false,
            clips: Vec::new(),
            fades: Vec::new(),
        }
    }
}

/// 트랙에 놓인 클립.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    /// [`Timeline::media`]의 번호.
    pub media: usize,
    pub name: String,
    /// 시퀀스 프레임.
    pub start: i64,
    pub frames: i64,
    /// 원본에서 쓰는 구간의 시작(역방향도 구간의 앞).
    pub source_in: Tick,
    /// 속도(1이 보통, 음수는 역방향). 0이면 `source_in`의 한 장을 내내 보인다(프레임 고정).
    pub speed: f64,
    pub enabled: bool,
    /// 같은 번호끼리 연결된다.
    pub link: Option<u32>,
    /// 소리 클립이 재생하는 원본 채널(0부터). 없으면 모두.
    pub channel: Option<u16>,
    /// 소리 클립의 볼륨(AAF·OMF만 읽고 쓴다). 없으면 0dB.
    pub gain: Option<Gain>,
}

/// 소리 클립의 볼륨: 선형 배율(1이 0dB). 클립 게인과 볼륨 레벨을 합친 것이다.
#[derive(Clone, Debug, PartialEq)]
pub enum Gain {
    Constant(f64),
    /// 클립 머리(타임라인)에서 잰 틱마다의 배율. `linear`가 아니면 계단(홀드)으로 잇는다.
    Varying {
        linear: bool,
        points: Vec<(i64, f64)>,
    },
}

/// 0.1dB 단위 값의 선형 배율.
fn factor(tenths: i32) -> f64 {
    10f64.powf(f64::from(tenths) / 200.0)
}

/// 선형 배율의 0.1dB 단위 값(볼륨 범위 안으로).
fn tenths(gain: f64) -> i32 {
    let (lo, hi) = crate::effects::VOLUME_RANGE;
    if !gain.is_finite() || gain <= 0.0 {
        return lo;
    }
    ((200.0 * gain.log10()).round() as i64).clamp(i64::from(lo), i64::from(hi)) as i32
}

/// 클립의 볼륨: 게인 + 볼륨 레벨(바이패스면 빼고), 볼륨 키프레임이 있으면 그 곡선. 0dB면 `None`.
fn gain_of(clip: &Clip) -> Option<Gain> {
    let effects = &clip.effects;
    let keys = &clip.keyframes.volume;
    if !effects.volume_bypass && !keys.is_empty() {
        let speed = (f64::from(clip.pace.speed) / f64::from(FULL_SPEED)).max(1e-6);
        let points = keys
            .iter()
            .map(|k| {
                let offset = ((k.at.0 - clip.source_in.0) as f64 / speed).round() as i64;
                (offset, factor(effects.gain + k.value.0))
            })
            .collect();
        let linear = !keys.iter().all(|k| k.interp == crate::keyframe::Interp::Hold);
        return Some(Gain::Varying { linear, points });
    }
    let level = if effects.volume_bypass { 0 } else { effects.volume };
    (effects.gain + level != 0).then(|| Gain::Constant(factor(effects.gain + level)))
}

/// 읽은 볼륨을 클립에(빠르기 1로 놓인 클립: 원본 시각 = 원본 시작 + 머리에서 잰 시간).
fn apply_gain(clip: &mut Clip, gain: &Gain) {
    match gain {
        Gain::Constant(g) => clip.effects.volume = tenths(*g),
        Gain::Varying { linear, points } => {
            clip.keyframes.volume = points
                .iter()
                .map(|&(offset, g)| {
                    let mut k = crate::effects::Keyframe::new(Tick(clip.source_in.0 + offset), (tenths(g), 0));
                    if !linear {
                        k.interp = crate::keyframe::Interp::Hold;
                    }
                    k
                })
                .collect();
            clip.keyframes.volume.sort_by_key(|k| k.at);
            clip.keyframes.volume.dedup_by_key(|k| k.at);
            if let Some(first) = clip.keyframes.volume.first() {
                clip.effects.volume = first.value.0;
            }
        }
    }
}

impl Item {
    pub fn end(&self) -> i64 {
        self.start + self.frames
    }

    /// 원본에서 쓰는 길이.
    pub fn source_length(&self, rate: FrameRate) -> Tick {
        if self.speed == 0.0 {
            return Tick(0);
        }
        let ticks = rate.frame_to_tick(self.frames).0 as f64 * self.speed.abs();
        Tick(ticks.round() as i64)
    }
}

/// 전환.
#[derive(Clone, Debug, PartialEq)]
pub struct Fade {
    pub kind: TransitionKind,
    /// 나가는 클립(그 트랙의 [`Lane::clips`] 번호).
    pub from: Option<usize>,
    /// 들어오는 클립.
    pub to: Option<usize>,
    pub frames: i64,
    /// 컷 앞에 걸친 프레임 수.
    pub before: i64,
}

/// 시퀀스 마커.
#[derive(Clone, Debug, PartialEq)]
pub struct Mark {
    pub at: i64,
    pub len: i64,
    pub name: String,
    pub comment: String,
    pub color: Label,
}

/// 전환의 이름(FilmCraft가 쓰는 프리미어 이름).
pub(crate) fn transition_name(kind: TransitionKind) -> &'static str {
    match kind {
        TransitionKind::CrossDissolve => "Cross Dissolve",
        TransitionKind::DipToBlack => "Dip to Black",
        TransitionKind::ConstantPower => "Constant Power",
        TransitionKind::ConstantGain => "Constant Gain",
        TransitionKind::ExponentialFade => "Exponential Fade",
    }
}

/// 문서의 전환 이름에서 종류(FilmCraft `transition_effect`의 별칭과 같다). 모르는 것은 기본 전환과 경고.
pub(crate) fn transition_kind(name: &str, audio: bool, warnings: &mut Vec<String>) -> TransitionKind {
    let n = name.trim().to_ascii_lowercase();
    let found = match n.as_str() {
        "cross dissolve" | "dissolve" | "smpte_dissolve" | "crossdissolve" if audio => {
            Some(TransitionKind::ConstantPower)
        }
        "cross dissolve" | "dissolve" | "smpte_dissolve" | "crossdissolve" => Some(TransitionKind::CrossDissolve),
        "dip to black" | "dip to color dissolve" | "fade to color" | "fade in fade out dissolve" if !audio => {
            Some(TransitionKind::DipToBlack)
        }
        "constant power" | "cross fade (+3db)" | "cross fade +3db" | "crossfade (+3db)" | "cross fade" if audio => {
            Some(TransitionKind::ConstantPower)
        }
        "constant gain" | "cross fade (0db)" | "cross fade 0db" | "crossfade (0db)" if audio => {
            Some(TransitionKind::ConstantGain)
        }
        "exponential fade" if audio => Some(TransitionKind::ExponentialFade),
        _ => None,
    };
    found.unwrap_or_else(|| {
        let fallback = if audio {
            TransitionKind::ConstantPower
        } else {
            TransitionKind::CrossDissolve
        };
        warnings.push(tf!(
            "전환 “{name}”은(는) 없어 {fallback}(으)로 가져왔습니다.",
            name = name.trim(),
            fallback = transition_name(fallback)
        ));
        fallback
    })
}

/// 문서 레이트(초당 프레임)에서 프레임 레이트: 정수와 NTSC(×1000/1001)는 정확히, 나머지는 1/1000 단위로.
pub(crate) fn rate_from_f64(fps: f64) -> Option<FrameRate> {
    if !fps.is_finite() || !(1.0..=1000.0).contains(&fps) {
        return None;
    }
    let whole = fps.round();
    if (fps - whole).abs() < 1e-6 {
        return FrameRate::new(whole as u32, 1);
    }
    let ntsc = (fps * 1001.0 / 1000.0).round();
    if (fps - ntsc * 1000.0 / 1001.0).abs() < 1e-3 {
        return FrameRate::new(ntsc as u32 * 1000, 1001);
    }
    FrameRate::new((fps * 1000.0).round() as u32, 1000)
}

/// 틱을 `N/Ds`(FCPXML) 꼴로: 줄인 분수, 정수 초면 `Ns`.
pub(crate) fn rational(t: Tick) -> String {
    let (mut n, mut d) = (i128::from(t.0), i128::from(TICKS_PER_SECOND));
    let g = gcd(n.unsigned_abs(), d.unsigned_abs()) as i128;
    if g > 1 {
        (n, d) = (n / g, d / g);
    }
    if d == 1 { format!("{n}s") } else { format!("{n}/{d}s") }
}

/// `N/Ds`, `Ns`, `1.5s`를 틱으로(가까운 틱으로 반올림).
pub(crate) fn parse_rational(text: &str) -> Option<Tick> {
    let body = text.trim().strip_suffix('s')?;
    let ticks = match body.split_once('/') {
        Some((n, d)) => {
            let (n, d) = (n.trim().parse::<i128>().ok()?, d.trim().parse::<i128>().ok()?);
            if d <= 0 {
                return None;
            }
            let num = n.checked_mul(i128::from(TICKS_PER_SECOND))?;
            (2 * num + d).div_euclid(2 * d)
        }
        None => match body.trim().parse::<i128>() {
            Ok(n) => n.checked_mul(i128::from(TICKS_PER_SECOND))?,
            Err(_) => {
                let seconds = body.trim().parse::<f64>().ok().filter(|s| s.is_finite())?;
                (seconds * TICKS_PER_SECOND as f64).round() as i128
            }
        },
    };
    Some(clamp_ticks(ticks))
}

fn gcd(a: u128, b: u128) -> u128 {
    if b == 0 { a.max(1) } else { gcd(b, a % b) }
}

/// 경로를 `file://` 주소로(`localhost`면 `file://localhost/…`, 프리미어가 쓰는 꼴). 윈도의 `C:\a`는
/// `file:///C:/a`다.
pub(crate) fn path_to_url(path: &Path, localhost: bool) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    let mut out = String::from(if localhost { "file://localhost" } else { "file://" });
    if !text.starts_with('/') {
        out.push('/');
    }
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || b"/-._~:".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// `file://` 주소나 (퍼센트 인코딩된) 상대 주소를 파일 경로로. 상대 경로는 `base`에서 찾는다.
pub(crate) fn url_to_path(reference: &str, base: &Path) -> PathBuf {
    let text = reference.trim();
    let lower = text.to_ascii_lowercase();
    let path = if lower.starts_with("file:") {
        let rest = &text[5..];
        let rest = rest.strip_prefix("//").unwrap_or(rest);
        let rest = if rest.to_ascii_lowercase().starts_with("localhost/") {
            &rest[9..]
        } else {
            rest
        };
        let decoded = percent_decode(rest);
        // `/C:/a` → `C:/a`.
        let bytes = decoded.as_bytes();
        if bytes.len() >= 3 && bytes[0] == b'/' && bytes[1].is_ascii_alphabetic() && bytes[2] == b':' {
            decoded[1..].to_string()
        } else {
            decoded
        }
    } else {
        percent_decode(text)
    };
    // 다른 운영 체제에서 만든 문서의 절대 경로(`/a`, `C:/a`)는 여기서도 절대 경로다.
    let b = path.as_bytes();
    let drive = b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && matches!(b[2], b'/' | b'\\');
    let path = PathBuf::from(&path);
    if path.is_absolute() || b.first().is_some_and(|c| matches!(c, b'/' | b'\\')) || drive {
        path
    } else {
        base.join(path)
    }
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && let (Some(hi), Some(lo)) = (hex(bytes.get(i + 1)), hex(bytes.get(i + 2)))
        {
            out.push(hi << 4 | lo);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex(b: Option<&u8>) -> Option<u8> {
    char::from(*b?).to_digit(16).map(|d| d as u8)
}

/// 문서가 말하는 파일 종류: 그림과 소리가 있는지와 확장자로.
pub(crate) fn kind_of(path: &Path, picture: bool, sound: bool) -> MediaKind {
    let still = path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
        [
            "png", "jpg", "jpeg", "tif", "tiff", "bmp", "webp", "psd", "exr", "dpx", "tga",
        ]
        .iter()
        .any(|x| x.eq_ignore_ascii_case(e))
    });
    if still {
        MediaKind::Still
    } else if !picture && sound {
        MediaKind::AudioOnly
    } else {
        MediaKind::Movie
    }
}

/// 문서에 둘 수 있는 트랙 수(FilmCraft `MAX_IMPORTED_TRACKS`와 같은 뜻).
pub(crate) const MAX_LANES: usize = 99;

/// 문서에서 읽는 시간의 한계(2^60틱, 약 52일): 더 큰 값은 이 값으로 자른다. 몇 번 더하고 빼도 넘치지 않는다.
pub(crate) const MAX_TICKS: i64 = 1 << 60;

/// 시퀀스에 들이는 클립과 마커는 24시간 안이다.
const MAX_SECONDS: i64 = 24 * 60 * 60;

/// [`MAX_TICKS`] 안으로 자른 틱.
pub(crate) fn clamp_ticks(t: i128) -> Tick {
    Tick(t.clamp(-i128::from(MAX_TICKS), i128::from(MAX_TICKS)) as i64)
}

/// 프레임 수의 틱([`MAX_TICKS`] 안으로).
pub(crate) fn ticks_of_frames(rate: FrameRate, frames: i64) -> Tick {
    let limit = MAX_TICKS / rate.frame_to_tick(1).0.max(1);
    rate.frame_to_tick(frames.clamp(-limit, limit))
}

impl Timeline {
    /// 시퀀스의 문서 모델과 담지 못한 것의 경고. `assets`는 프로젝트의 파일 항목들이다.
    pub fn from_sequence(seq: &Sequence, assets: &[MediaAsset]) -> (Timeline, Vec<String>) {
        let rate = seq.frame_rate();
        let output = seq.output();
        let mut timeline = Timeline {
            name: seq.name.clone(),
            rate,
            width: output.width,
            height: output.height,
            sample_rate: seq.sample_rate(),
            media: Vec::new(),
            video: Vec::new(),
            audio: Vec::new(),
            markers: Vec::new(),
        };
        let mut warnings = Vec::new();
        let (mut skipped, mut effects, mut remapped, mut sequence_files) = (0, false, false, false);
        let mut links: HashMap<LinkId, u32> = HashMap::new();
        for (tracks, lanes) in [
            (seq.video_tracks(), &mut timeline.video),
            (seq.audio_tracks(), &mut timeline.audio),
        ] {
            for track in tracks {
                let mut lane = Lane {
                    enabled: track.enabled,
                    locked: track.locked,
                    ..Lane::default()
                };
                let mut index: HashMap<ClipId, usize> = HashMap::new();
                for clip in track.clips() {
                    let asset = assets.iter().find(|a| a.id == clip.asset).filter(|a| {
                        clip.graphic.is_none()
                            && matches!(a.info.kind, MediaKind::Movie | MediaKind::AudioOnly | MediaKind::Still)
                    });
                    let Some(asset) = asset else {
                        skipped += 1;
                        continue;
                    };
                    // 오디오 클립의 볼륨은 효과가 아니라 볼륨으로 쓴다(AAF·OMF, 다른 형식은 `Format::losses`).
                    let (mut rest, mut keys) = (clip.effects, clip.keyframes.clone());
                    if track.kind == TrackKind::Audio {
                        (rest.volume, rest.gain, rest.volume_bypass) = (0, 0, false);
                        keys.volume.clear();
                    }
                    effects |= !rest.is_default() || !clip.fx.is_empty() || !keys.is_empty() || !clip.masks.is_empty();
                    sequence_files |= asset.info.image_sequence.is_some();
                    let media = match timeline.media.iter().position(|m| m.path == asset.info.path) {
                        Some(i) => i,
                        None => {
                            timeline.media.push(media_of(asset, rate));
                            timeline.media.len() - 1
                        }
                    };
                    let speed = if clip.pace.hold.is_some() {
                        0.0
                    } else if clip.remap.is_some() {
                        remapped = true;
                        clip.source_span(rate).0 as f64 / rate.frame_to_tick(clip.frames).0.max(1) as f64
                    } else {
                        let s = f64::from(clip.pace.speed) / f64::from(FULL_SPEED);
                        if clip.pace.reverse { -s } else { s }
                    };
                    let next = links.len() as u32 + 1;
                    index.insert(clip.id, lane.clips.len());
                    lane.clips.push(Item {
                        media,
                        name: clip.name.clone().unwrap_or_else(|| asset.name()),
                        start: clip.start.0,
                        frames: clip.frames,
                        source_in: clip.pace.hold.unwrap_or(clip.source_in),
                        speed,
                        enabled: !clip.disabled,
                        link: clip.link.map(|l| *links.entry(l).or_insert(next)),
                        channel: (clip.channels.len() == 1).then(|| clip.channels[0]),
                        gain: (track.kind == TrackKind::Audio).then(|| gain_of(clip)).flatten(),
                    });
                }
                for t in track.transitions() {
                    let from = t.from.and_then(|c| index.get(&c).copied());
                    let to = t.to.and_then(|c| index.get(&c).copied());
                    if (t.from.is_some() && from.is_none()) || (t.to.is_some() && to.is_none()) {
                        continue;
                    }
                    lane.fades.push(Fade {
                        kind: t.kind,
                        from,
                        to,
                        frames: t.frames,
                        before: t.before,
                    });
                }
                lanes.push(lane);
            }
        }
        // 짝 없이 남은 연결은 뺀다(연결된 그래픽 클립을 뺀 경우).
        let mut count: HashMap<u32, usize> = HashMap::new();
        for item in timeline.video.iter().chain(&timeline.audio).flat_map(|l| &l.clips) {
            if let Some(l) = item.link {
                *count.entry(l).or_default() += 1;
            }
        }
        for item in timeline
            .video
            .iter_mut()
            .chain(&mut timeline.audio)
            .flat_map(|l| &mut l.clips)
        {
            item.link = item.link.filter(|l| count[l] > 1);
        }
        timeline.markers = seq
            .markers()
            .iter()
            .map(|m| Mark {
                at: m.at.0,
                len: m.len,
                name: m.name.clone(),
                comment: m.comment.clone(),
                color: m.color,
            })
            .collect();
        if skipped > 0 {
            warnings.push(tf!(
                "그래픽·합성 항목·중첩 시퀀스 클립 {skipped}개는 파일이 아니라 쓰지 않았습니다.",
                skipped
            ));
        }
        if effects {
            warnings.push(t!("효과와 키프레임은 쓰지 않았습니다.").into());
        }
        if remapped {
            warnings.push(t!("시간 다시 매기기는 고른 속도로 썼습니다.").into());
        }
        if sequence_files {
            warnings.push(t!("이미지 시퀀스는 첫 장의 파일로 썼습니다.").into());
        }
        if !seq.caption_tracks().is_empty() {
            warnings.push(t!("자막 트랙은 쓰지 않았습니다.").into());
        }
        (timeline, warnings)
    }

    /// 읽은 문서를 시퀀스로 놓을 수 있게 고친다: 잘못된 값과 겹치는 클립을 빼고, 전환은 이어 붙은 클립 사이의 것만
    /// 남긴다. 뺀 것은 경고로 남긴다.
    pub(crate) fn tidy(&mut self, warnings: &mut Vec<String>) {
        let fps = self.rate.as_f64();
        if !(1.0..=240.0).contains(&fps) {
            warnings.push(tf!(
                "프레임 레이트 {fps}은(는) 쓸 수 없어 29.97로 가져왔습니다.",
                fps = format!("{fps:.3}")
            ));
            self.rate = FrameRate::new(30_000, 1001).expect("valid");
        }
        let even = |n: u32| (n.clamp(16, 8192) / 2) * 2;
        (self.width, self.height) = (even(self.width), even(self.height));
        if !(8_000..=192_000).contains(&self.sample_rate) {
            self.sample_rate = 48_000;
        }
        if self.name.trim().is_empty() {
            self.name = t!("가져온 시퀀스").into();
        }
        for (lanes, video) in [(&mut self.video, true), (&mut self.audio, false)] {
            if lanes.len() > MAX_LANES {
                warnings.push(if video {
                    tf!("비디오 트랙은 {n}개까지만 가져왔습니다.", n = MAX_LANES)
                } else {
                    tf!("오디오 트랙은 {n}개까지만 가져왔습니다.", n = MAX_LANES)
                });
                lanes.truncate(MAX_LANES);
            }
        }
        let media = self.media.len();
        let last = self.rate.tick_to_frame(Tick(MAX_SECONDS * TICKS_PER_SECOND as i64));
        let (mut dropped, mut overlapped, mut speeds) = (0, 0, false);
        for (audio, lane) in self
            .video
            .iter_mut()
            .map(|l| (false, l))
            .chain(self.audio.iter_mut().map(|l| (true, l)))
        {
            let mut order: Vec<usize> = (0..lane.clips.len())
                .filter(|&i| {
                    let c = &lane.clips[i];
                    let ok = c.media < media
                        && c.frames > 0
                        && c.start >= 0
                        && c.end() <= last
                        && c.speed.is_finite()
                        && (0..MAX_TICKS).contains(&c.source_in.0);
                    dropped += usize::from(!ok);
                    ok
                })
                .collect();
            order.sort_by_key(|&i| lane.clips[i].start);
            let mut kept: Vec<usize> = Vec::new();
            for i in order {
                if kept.last().is_some_and(|&k| lane.clips[k].end() > lane.clips[i].start) {
                    overlapped += 1;
                    continue;
                }
                kept.push(i);
            }
            let new_index = |old: usize| kept.iter().position(|&k| k == old);
            let mut clips: Vec<Item> = kept.iter().map(|&k| lane.clips[k].clone()).collect();
            for c in &mut clips {
                if c.speed != 0.0 {
                    let (lo, hi) = (
                        f64::from(SPEED_RANGE.0) / f64::from(FULL_SPEED),
                        f64::from(SPEED_RANGE.1) / f64::from(FULL_SPEED),
                    );
                    let s = c.speed.abs();
                    if !(lo..=hi).contains(&s) {
                        speeds = true;
                        c.speed = s.clamp(lo, hi).copysign(c.speed);
                    }
                }
            }
            let fades = std::mem::take(&mut lane.fades)
                .into_iter()
                .filter_map(|mut f| {
                    f.from = match f.from {
                        Some(i) => Some(new_index(i)?),
                        None => None,
                    };
                    f.to = match f.to {
                        Some(i) => Some(new_index(i)?),
                        None => None,
                    };
                    let adjacent = match (f.from, f.to) {
                        (Some(a), Some(b)) => clips[a].end() == clips[b].start,
                        (None, None) => false,
                        _ => true,
                    };
                    let fits = match f.kind {
                        TransitionKind::CrossDissolve | TransitionKind::DipToBlack => !audio,
                        _ => audio,
                    };
                    (adjacent && fits && f.frames > 0).then(|| {
                        f.before = f.before.clamp(0, f.frames);
                        f
                    })
                })
                .collect();
            lane.clips = clips;
            lane.fades = fades;
        }
        if dropped > 0 {
            warnings.push(tf!("읽을 수 없는 클립 {dropped}개는 가져오지 않았습니다.", dropped));
        }
        if overlapped > 0 {
            warnings.push(tf!(
                "같은 트랙에서 겹친 클립 {overlapped}개는 가져오지 않았습니다.",
                overlapped
            ));
        }
        if speeds {
            warnings.push(t!("속도는 0.01%–10000% 안으로 맞췄습니다.").into());
        }
        self.markers.retain(|m| (0..last).contains(&m.at));
        self.markers.sort_by_key(|m| m.at);
        for m in &mut self.markers {
            m.len = m.len.clamp(0, last - m.at);
        }
    }

    /// 시퀀스로 만든다. `assets[i]`가 [`Timeline::media`]`[i]`의 프로젝트 항목이다. [`Timeline::tidy`]를 거친
    /// 것이어야 한다.
    pub(crate) fn build(&self, assets: &[Source], ids: &mut Ids) -> Sequence {
        let output = OutputSettings {
            width: self.width,
            height: self.height,
            frame_rate: self.rate,
        };
        let mut seq = Sequence::new(self.name.clone(), output, self.sample_rate, ids);
        let mut links: HashMap<u32, LinkId> = HashMap::new();
        for (kind, lanes) in [(TrackKind::Video, &self.video), (TrackKind::Audio, &self.audio)] {
            let count = lanes.len().max(1);
            seq.tracks_of_mut(kind).truncate(count);
            while seq.tracks_of(kind).len() < count {
                seq.add_track(kind, ids);
            }
            for (n, lane) in lanes.iter().enumerate() {
                let mut made: Vec<Option<ClipId>> = Vec::new();
                for item in &lane.clips {
                    // 파일에 없는 것(소리 없는 파일의 오디오 클립 같은)은 놓지 않는다.
                    let source = assets[item.media];
                    if !(if kind == TrackKind::Video {
                        source.picture
                    } else {
                        source.sound
                    }) {
                        made.push(None);
                        continue;
                    }
                    let id = ClipId(ids.fresh());
                    let hold = item.speed == 0.0;
                    let speed = (item.speed.abs() * f64::from(FULL_SPEED)).round() as u32;
                    let name = (item.name != self.media[item.media].name).then(|| item.name.clone());
                    let clip = Clip {
                        id,
                        asset: source.asset,
                        start: SeqFrame(item.start),
                        frames: item.frames,
                        source_in: item.source_in,
                        link: item
                            .link
                            .map(|l| *links.entry(l).or_insert_with(|| LinkId(ids.fresh()))),
                        disabled: !item.enabled,
                        effects: Default::default(),
                        keyframes: Default::default(),
                        pace: Pace {
                            speed: if hold {
                                FULL_SPEED
                            } else {
                                speed.clamp(SPEED_RANGE.0, SPEED_RANGE.1)
                            },
                            reverse: item.speed < 0.0,
                            maintain_pitch: false,
                            hold: hold.then_some(item.source_in),
                        },
                        remap: None,
                        fx: Vec::new(),
                        graphic: None,
                        masks: Vec::new(),
                        name,
                        channels: item.channel.into_iter().collect(),
                        essential: None,
                        multicam: None,
                        group: None,
                        label: None,
                        remix: None,
                    };
                    let mut clip = clip;
                    if let Some(gain) = item.gain.as_ref().filter(|_| kind == TrackKind::Audio) {
                        apply_gain(&mut clip, gain);
                    }
                    let track = &mut seq.tracks_of_mut(kind)[n];
                    if track.is_free(clip.start, clip.end(), &[]) {
                        track.place(clip);
                        made.push(Some(id));
                    } else {
                        made.push(None);
                    }
                }
                let track = &mut seq.tracks_of_mut(kind)[n];
                track.enabled = lane.enabled;
                track.locked = lane.locked;
                for f in &lane.fades {
                    let clip = |i: Option<usize>| i.and_then(|i| made.get(i).copied().flatten());
                    // 한쪽 클립이 빠지면 전환도 뺀다(남은 쪽의 페이드가 되지 않게).
                    if clip(f.from).is_some() != f.from.is_some() || clip(f.to).is_some() != f.to.is_some() {
                        continue;
                    }
                    track.transitions.push(Transition {
                        id: TransitionId(ids.fresh()),
                        kind: f.kind,
                        from: clip(f.from),
                        to: clip(f.to),
                        frames: f.frames,
                        before: f.before,
                    });
                }
            }
        }
        seq.settle_transitions();
        seq.markers = self
            .markers
            .iter()
            .map(|m| {
                let mut marker = Marker::new(SeqFrame(m.at));
                marker.id = MarkerId(ids.fresh());
                marker.len = m.len;
                marker.name = m.name.clone();
                marker.comment = m.comment.clone();
                marker.color = m.color;
                marker
            })
            .collect();
        seq.id = AssetId(ids.fresh());
        seq
    }
}

/// [`Timeline::build`]에 주는 파일 하나: 프로젝트 항목과 그 파일에 그림·소리가 있는지.
#[derive(Clone, Copy)]
pub(crate) struct Source {
    pub asset: AssetId,
    pub picture: bool,
    pub sound: bool,
}

fn media_of(asset: &MediaAsset, rate: FrameRate) -> Media {
    let info = &asset.info;
    Media {
        path: info.path.clone(),
        name: asset.name(),
        kind: info.kind,
        rate: if info.kind == MediaKind::Movie {
            info.frame_rate
        } else {
            rate
        },
        length: info.duration(),
        picture: info.video.as_ref().map(|v| (v.width, v.height)),
        sound: info.audio.as_ref().map(|a| (a.sample_rate, a.channels)),
    }
}

/// OTIO·EDL 마커 색 이름.
pub(crate) fn color_word(label: Label) -> &'static str {
    match label {
        Label::Rose => "RED",
        Label::Green | Label::Forest => "GREEN",
        Label::Blue | Label::Iris | Label::Cerulean => "BLUE",
        Label::Teal | Label::Caribbean => "CYAN",
        Label::Magenta | Label::Purple | Label::Violet => "MAGENTA",
        Label::Lavender => "WHITE",
        Label::Brown => "BLACK",
        Label::Yellow | Label::Tan => "YELLOW",
        Label::Mango => "ORANGE",
    }
}

/// 색 이름에서 라벨(모르면 초록).
pub(crate) fn label_of(word: &str) -> Label {
    match word.trim().to_ascii_uppercase().as_str() {
        "RED" | "PINK" => Label::Rose,
        "BLUE" => Label::Blue,
        "CYAN" => Label::Teal,
        "MAGENTA" | "PURPLE" => Label::Magenta,
        "WHITE" => Label::Lavender,
        "BLACK" => Label::Brown,
        "YELLOW" => Label::Yellow,
        "ORANGE" => Label::Mango,
        _ => Label::Green,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rational_times_and_rates_are_exact() {
        let ntsc = FrameRate::new(30_000, 1001).unwrap();
        assert_eq!(rational(ntsc.frame_to_tick(1)), "1001/30000s");
        assert_eq!(rational(Tick(TICKS_PER_SECOND as i64 * 5)), "5s");
        assert_eq!(parse_rational("1001/30000s"), Some(ntsc.frame_to_tick(1)));
        assert_eq!(parse_rational("2.5s"), Some(Tick(TICKS_PER_SECOND as i64 * 5 / 2)));
        assert_eq!(parse_rational("abc"), None);
        assert_eq!(rate_from_f64(29.97002997), Some(ntsc));
        assert_eq!(rate_from_f64(25.0), FrameRate::new(25, 1));
        assert_eq!(rate_from_f64(23.976), FrameRate::new(24_000, 1001));
    }

    #[test]
    fn file_urls_round_trip() {
        let base = Path::new("/docs");
        let path = Path::new("/Users/me/영상 1#.mov");
        let url = path_to_url(path, true);
        assert!(url.starts_with("file://localhost/Users/me/"));
        assert!(!url.contains(' '));
        assert_eq!(url_to_path(&url, base), path);
        assert_eq!(url_to_path(&path_to_url(path, false), base), path);
        assert_eq!(url_to_path("clips/a.mov", base), Path::new("/docs/clips/a.mov"));
        assert_eq!(url_to_path("file:///C:/a%20b.mov", base), Path::new("C:/a b.mov"));
        assert_eq!(url_to_path("%가%2", base), Path::new("/docs/%가%2"));
    }
}
