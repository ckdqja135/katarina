//! 세그먼트 목록을 FFmpeg 입력 인자와 필터 그래프로 바꾼다.
//!
//! 미리보기와 내보내기가 모두 이 모듈을 쓴다. 그래서 "소스의 몇 번째
//! 프레임·샘플을 쓰는가"에 대한 규칙이 한 곳에만 있다.
//!
//! # 프레임과 샘플을 고르는 방법
//!
//! 입력은 `-copyts -start_at_zero`로 열어, 탐색 위치와 상관없이 타임스탬프가
//! 컨테이너 시작 기준의 절대 시각이 되게 한다.
//!
//! - 영상: `fps` 필터로 고정 격자에 올리면 출력 PTS가 곧 소스 프레임 번호가
//!   된다. `trim=start_pts=in:end_pts=out`이 `[in, out)`을 정확히 고른다.
//!   `tpad`가 마지막 프레임을 이어 붙이므로 파일이 검사 결과보다 조금 짧아도
//!   프레임 수는 계획과 같다.
//! - 오디오: `aresample`의 출력 PTS는 샘플 번호다. `atrim`이 샘플 단위로
//!   자르고, `apad`가 끝을 무음으로 채워 샘플 수를 계획과 같게 만든다.
//!
//! 탐색(`-ss`)은 속도를 위한 것일 뿐 어떤 프레임이 선택되는지에는 영향을
//! 주지 않는다. FFmpeg 9.1에서 30fps와 30000/1001fps의 모든 프레임에 대해
//! 확인했다(`tests/decode.rs`).
//!
//! # 서로 다른 원본 섞기
//!
//! - **프레임 레이트**: `fps` 필터가 언제나 시퀀스의 프레임 레이트로 격자를 만든다. 원본의
//!   프레임 레이트가 다르면 가장 가까운 프레임을 고르거나 되풀이한다(변환).
//! - **크기**: 묶음마다 출력 크기 안에 비율을 지켜 맞추고 남는 곳은 검게 채운다.
//! - **샘플 레이트·채널**: 조각마다 시퀀스의 샘플 레이트, 스테레오로 바꾼다. 레이트가 다르면
//!   변환한 뒤 출력 샘플 수에 정확히 맞춘다. 채널은 FilmCraft처럼 고른다: 모노는 두 쪽에 그대로,
//!   5.1은 BS.775로 접고, 그 밖은 0·1번 채널만([`channel_map`]).
//! - **간격**: 영상은 검은 화면, 소리는 무음을 정확한 길이만큼 만든다.
//! - **트랙**: 들리는 오디오 트랙들을 정규화 없이 더한다(프리미어와 같다).
//!
//! # 페이드
//!
//! 페이드가 걸친 조각은 자른 뒤(타임스탬프를 0으로 되돌리기 전) 영상은 `fade`, 소리는 전환 종류의
//! 곡선(일정 파워 `afade curve=qsin`, 일정 게인 `tri`, 지수 페이드 `cub`·`aeval`)을 거친다. 두 필터
//! 모두 원본 쪽 타임스탬프로 계산하므로 조각이 페이드 중간부터 시작해도(재생 위치에서 자른 조각) 같은
//! 값이 나온다. 페이드 인은
//! `k/n`, 페이드 아웃은 `1 − k/n`(`k`는 페이드 안의 프레임·샘플 번호)이다.
//!
//! # 섞기(교차 디졸브·크로스페이드)
//!
//! 섞는 구간은 입력 둘로 따로 만든다. 영상은 두 원본을 전환 시작부터 전환 길이만큼 읽어
//! `xfade=transition=fade`로 섞고 구간에 해당하는 장만 남긴다. 소리는 두 원본을 구간만큼 읽어
//! 전환 시작 기준의 타임스탬프로 나가는 쪽은 줄이고 들어오는 쪽은 키운 뒤(전환 종류의 곡선)
//! 더한다. 원본 앞은 첫 프레임·무음, 원본 끝 뒤는 마지막 프레임·무음이다.

use std::ffi::OsString;
use std::path::Path;

use crate::animate;
use crate::fx::Clock;
use katarina_core::{
    AssetId, AudioCurve, AudioLane, AudioSpan, AudioStreamInfo, Effects, Fade, FrameRate, Fx, Hdr, Layer, MediaAsset,
    MediaKind, Mix, Remix, RenderPlan, Segment, SeqFrame, SrcFrame, Stack, Synthetic, TICKS_PER_SECOND, Tick,
    TimeInterpolation, Timing, TrackStrip, VideoStreamInfo, sample_tick, tick_samples,
};

/// 필터 그래프가 이보다 길면 파일로 넘긴다. Windows는 명령줄 전체가 32,767자까지라 입력 경로들이 들어갈 자리를
/// 넉넉히 남긴다.
const INLINE_GRAPH_MAX: usize = 8 * 1024;

/// 필터 그래프 `statements`를 FFmpeg에 넘기는 인자 두 개. 짧으면 `-filter_complex <그래프>`, 길면(키프레임이 많을
/// 때) LUT 폴더에 쓴 파일을 `-/filter_complex <경로>`로 가리킨다. 파일을 쓰지 못하면 그대로 넘긴다.
pub fn filter_complex(statements: &[String]) -> [OsString; 2] {
    let text = statements.join(";");
    if text.len() > INLINE_GRAPH_MAX {
        let name = format!("{}graph-{:016x}.txt", crate::hdr::FX_PREFIX, {
            use std::hash::{Hash, Hasher};
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            text.hash(&mut hasher);
            hasher.finish()
        });
        match crate::hdr::write_lut(&name, || text.as_bytes()) {
            Ok(()) => return ["-/filter_complex".into(), crate::hdr::lut_dir().join(name).into()],
            Err(e) => log::warn!("could not write the filter graph file: {e}"),
        }
    }
    ["-filter_complex".into(), text.into()]
}

/// 모든 FFmpeg 실행에 공통으로 붙는 전역 인자.
pub const GLOBAL_ARGS: [&str; 6] = [
    "-hide_banner",
    "-loglevel",
    "error",
    "-nostdin",
    "-copyts",
    "-start_at_zero",
];

/// 오디오를 쓰는 입력은 첫 샘플보다 이만큼 앞에서 디코딩을 시작한다.
/// AAC는 앞 프레임과 겹쳐 더해야 올바른 파형이 나오므로 여유가 필요하다.
const AUDIO_PREROLL_MS: u64 = 100;

/// 입력 하나를 어디서부터 디코딩할지.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InputSeek {
    /// `-ss`에 넘길 시각(마이크로초). 파일 처음부터 읽으면 `None`.
    micros: Option<i64>,
    /// 탐색 뒤 처음 나오는 프레임. 프레임 격자를 여기서부터 센다.
    first_frame: i64,
}

impl InputSeek {
    /// `frame`이 처음 나오도록 그 직전(1/4 프레임 앞)으로 탐색한다.
    /// 프레임 타임스탬프가 ±1/4 프레임 안에서 흔들려도 같은 프레임이 선택된다.
    pub fn before(frame: i64, rate: FrameRate) -> Self {
        if frame <= 0 {
            return Self {
                micros: None,
                first_frame: 0,
            };
        }
        let n = i128::from(4 * frame - 1) * i128::from(rate.den()) * 1_000_000;
        let d = 4 * i128::from(rate.num());
        Self {
            micros: Some(n.div_euclid(d) as i64),
            first_frame: frame,
        }
    }

    /// 오디오 디코더가 안정되도록 `frame`보다 조금 앞에서 시작한다.
    pub fn with_audio_preroll(frame: i64, rate: FrameRate) -> Self {
        let preroll = rate.units_to_frame(AUDIO_PREROLL_MS as i64, 1000) + 1;
        Self::before(frame - preroll, rate)
    }

    /// 이 입력을 여는 인자: `[-ss 시각] -protocol_whitelist file -i 경로`.
    /// 로컬 파일 프로토콜만 허용하므로 URL이나 외부 참조는 열리지 않는다.
    pub fn input_args(&self, path: &Path) -> Vec<OsString> {
        let mut args: Vec<OsString> = Vec::new();
        if let Some(us) = self.micros {
            args.push("-ss".into());
            args.push(format!("{}.{:06}", us / 1_000_000, us % 1_000_000).into());
        }
        args.extend(["-protocol_whitelist", "file", "-i"].map(OsString::from));
        args.push(path.into());
        args
    }

    /// 원본 파일을 여는 인자. 이미지 시퀀스면 장들의 concat 목록을 연다([`crate::image_sequence`]).
    pub fn source_args(&self, info: &katarina_core::MediaInfo) -> Vec<OsString> {
        if info.image_sequence.is_some() {
            match crate::image_sequence::list(info) {
                Ok(list) => {
                    let mut args = self.input_args(&list);
                    let at = args.len() - 2;
                    args.splice(at..at, ["-f", "concat", "-safe", "0"].map(OsString::from));
                    return args;
                }
                Err(e) => log::warn!("could not write the image sequence list: {e}"),
            }
        }
        self.input_args(&info.path)
    }
}

/// 그림에 거는 효과들과, 그 그림을 읽는 클립 시계(클립 시간으로 움직이는 효과가 있을 때).
pub(crate) type Look<'a> = (&'a [Fx], Option<&'a Clock>);

/// 읽는 조각의 클립 시계로 프레임 격자 앞의 필터(`prepare`)를 짓는 것.
type Prepare<'a> = dyn Fn(Option<&Clock>) -> String + 'a;

/// 필터 그래프 조각: 문장들과, 순서대로 이어 붙일 출력 라벨.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Part {
    pub statements: Vec<String>,
    pub outputs: Vec<String>,
}

/// 한 입력에서 `segments`의 프레임을 정확히 골라내는 영상 필터.
/// `segments`는 같은 소스에서 소스 순서대로 놓여 있어야 한다. `prepare`는 디코딩한 프레임에
/// 프레임 격자를 만들기 전에 붙일 필터다(디인터레이스, 크기 맞춤). 비어 있으면 붙이지 않는다.
pub fn video_part(
    input: &str,
    prefix: &str,
    segments: &[Segment],
    seek: InputSeek,
    rate: FrameRate,
    prepare: &str,
) -> Part {
    layer_part(input, prefix, segments, seek, rate, prepare, false, "")
}

/// [`video_part`]와 같고, `layer`면 투명해지는 페이드가 검정 대신 투명도를 줄인다(겹쳐 그리는 층).
/// `tail`(앞에 쉼표)은 조각마다 자르고 시각을 0부터 다시 매긴 뒤에 붙인다.
#[allow(clippy::too_many_arguments)]
fn layer_part(
    input: &str,
    prefix: &str,
    segments: &[Segment],
    seek: InputSeek,
    rate: FrameRate,
    prepare: &str,
    layer: bool,
    tail: &str,
) -> Part {
    let nanos = rate.frame_to_units(seek.first_frame, 1_000_000_000);
    // 디인터레이스는 원래 프레임 순서에서 앞뒤 프레임을 봐야 하므로 fps보다 앞에 둔다.
    let prepare = if prepare.is_empty() {
        String::new()
    } else {
        format!("{prepare},")
    };
    let head = format!(
        "[{input}]{prepare}fps=fps={}/{}:start_time={}.{:09}:round=near,tpad=stop=-1:stop_mode=clone",
        rate.num(),
        rate.den(),
        nanos / 1_000_000_000,
        nanos % 1_000_000_000,
    );
    let ranges: Vec<(i64, i64)> = segments.iter().map(|s| (s.src_in.0, s.src_out.0)).collect();
    let fades: Vec<String> = segments.iter().map(|s| video_fade(s.fade, rate, layer)).collect();
    let tails = vec![tail.to_string(); segments.len()];
    cut(head, prefix, "v", "split", "trim", "setpts", &ranges, &fades, &tails)
}

/// 영상 조각의 페이드 필터(앞에 쉼표). 원본 쪽 시각으로 시작과 길이를 준다. 겹쳐 그리는 층(`layer`)의
/// 투명해지는 페이드는 투명도를 줄인다.
fn video_fade(fade: Option<Fade>, rate: FrameRate, layer: bool) -> String {
    let Some(fade) = fade else { return String::new() };
    let micros = |frames: i64| rate.frame_to_units(frames, 1_000_000);
    format!(
        ",fade=t={}:st={}us:d={}us{}",
        if fade.out { "out" } else { "in" },
        micros(fade.start.0),
        micros(fade.frames),
        if layer && !fade.black { ":alpha=1" } else { "" },
    )
}

/// 소리 조각의 페이드 필터(앞에 쉼표). 원본 쪽 샘플 번호로 시작과 길이를 준다.
fn audio_fade(fade: Option<Fade>, rate: FrameRate, source_rate: u32) -> String {
    let Some(fade) = fade else { return String::new() };
    let start = rate.sample_at_frame(fade.start.0, source_rate);
    let end = rate.sample_at_frame(fade.start.0 + fade.frames, source_rate);
    fade_filter(fade.out, fade.curve, start, end - start, source_rate)
}

/// 소리 페이드 필터(앞에 쉼표): 표본 번호 `start`(`sample_rate`Hz)부터 `n`표본 동안 `curve`대로 커지거나
/// (`out`이면) 줄어든다. 진행은 `p = (k − start)/n`이다(FilmCraft `audio_gains`). 일정 파워·일정 게인·지수
/// 페이드 아웃은 `afade`의 `qsin`·`tri`·`cub`과 같고, 지수 페이드 인(1 − (1 − p)³)은 `afade`에 없어
/// `aeval`로 표본마다 계산한다(스테레오).
fn fade_filter(out: bool, curve: AudioCurve, start: i64, n: i64, sample_rate: u32) -> String {
    let shape = match curve {
        AudioCurve::ConstantPower => "qsin",
        AudioCurve::ConstantGain => "tri",
        AudioCurve::Exponential if out => "cub",
        AudioCurve::Exponential => {
            let g = format!("(1-pow(1-clip((t*{sample_rate}-({start}))/{},0,1),3))", n.max(1));
            return format!(",aeval='val(0)*{g}|val(1)*{g}':c=same");
        }
    };
    format!(
        ",afade=t={}:ss={start}:ns={n}:curve={shape}",
        if out { "out" } else { "in" }
    )
}

/// 원본을 `size` 안에 비율을 지켜 맞추고 남는 곳을 검게 채우는 필터.
/// 색 행렬이 기록되지 않은 파일은 관례대로 HD는 BT.709, 그보다 작으면 BT.601로 본다.
///
/// 투명한 부분은 검정 위에 얹고(`premultiply`), 인터레이스 원본은 디인터레이스하고(`bwdif`,
/// 프레임마다 한 장), 정사각형이 아닌 픽셀은 보이는 크기로 늘린다.
///
/// HDR 원본은 줄인 뒤 RGB로 바꿔 SDR 변환 LUT([`crate::hdr`])를 적용하고 BT.709 SDR로 되돌린다.
/// 이 필터를 쓰는 FFmpeg는 [`crate::hdr::prepare`]가 돌려준 폴더에서 실행해야 한다.
///
/// `look`은 클립에 켜져 있는 효과들(없으면 비어 있다)과 그 그림을 읽는 클립 시계다.
pub(crate) fn fit(video: &VideoStreamInfo, size: (u32, u32), flags: &str, look: Look) -> String {
    let (w, h) = size;
    convert(
        video,
        true,
        look,
        "",
        &format!("scale={w}:{h}:force_original_aspect_ratio=decrease:force_divisible_by=2:flags={flags}"),
        flags,
        &format!("pad={w}:{h}:(ow-iw)/2:(oh-ih)/2:black,setsar=1"),
    )
}

/// FFmpeg `setparams`가 아는 색 행렬 이름이면 그대로, 아니면 `bt709`. 이 값은 프로젝트 파일에서 오므로(믿지
/// 않는다) 필터 문자열에 넣기 전에 늘 거친다.
fn known_color_space(space: &str) -> &str {
    const KNOWN: [&str; 13] = [
        "rgb",
        "bt709",
        "fcc",
        "bt470bg",
        "smpte170m",
        "smpte240m",
        "ycgco",
        "bt2020nc",
        "bt2020c",
        "smpte2085",
        "chroma-derived-nc",
        "chroma-derived-c",
        "ictcp",
    ];
    if KNOWN.contains(&space) { space } else { "bt709" }
}

/// LUT로 SDR로 바꾸는 원본([`VideoStreamInfo::hdr`])의 Y'CbCr 행렬(`scale`의 `in_color_matrix`): HLG·PQ는
/// BT.2020, 푸티지 해석으로 고른 색 공간은 파일의 것(기록이 없으면 크기로 고른다).
fn lut_matrix(video: &VideoStreamInfo) -> &'static str {
    match (video.hdr, video.color_space.as_deref()) {
        (
            Some(
                Hdr::Hlg
                | Hdr::Pq { .. }
                | Hdr::HlgBt2446
                | Hdr::Unmapped(katarina_core::ColorSpace::Rec2100Hlg | katarina_core::ColorSpace::Rec2100Pq),
            ),
            _,
        ) => "bt2020",
        (_, Some(space)) => match known_color_space(space) {
            "smpte170m" => "smpte170m",
            "bt470bg" => "bt470",
            "smpte240m" => "smpte240m",
            "fcc" => "fcc",
            "bt2020nc" | "bt2020c" => "bt2020",
            _ => "bt709",
        },
        (_, None) if video.height.min(video.width) >= 720 => "bt709",
        (_, None) => "bt601",
    }
}

/// 원본을 보이는 크기로 바꾸고(`flatten`이면 투명한 부분을 검정 위에 얹고, 디인터레이스, 정사각형이
/// 아닌 픽셀 늘리기), `crop`(끝에 쉼표)을 거쳐 `scale` 필터로 크기를 바꾸며 색을 BT.709 SDR로 맞춘 뒤
/// `end`를 붙인다.
///
/// 효과(`look`의 효과들과 클립 시계)가 있으면 자르고 줄이기 전에 원본 전체에 원본 크기로 적용한다(뒤집기나
/// 흐림이 화면 밖의 부분까지 다뤄야 한다). 그 전에 그림을 BT.709 SDR의 투명도 있는 4:4:4로 맞춰, 원본의 색
/// 행렬·HDR·픽셀 형식과 상관없이 효과가 같은 결과를 내게 한다.
fn convert(
    video: &VideoStreamInfo,
    flatten: bool,
    (fx, clock): Look,
    crop: &str,
    scale: &str,
    flags: &str,
    end: &str,
) -> String {
    let mut before = String::new();
    if flatten && video.has_alpha() {
        before.push_str("premultiply=inplace=1,");
    }
    if video.interlaced {
        before.push_str("bwdif=mode=send_frame:parity=auto:deint=interlaced,");
    }
    if video.pixel_aspect.is_some() {
        before.push_str(&format!(
            "scale={}:{}:flags={flags},setsar=1,",
            video.width, video.height
        ));
    }
    let matrix = match video.color_space {
        Some(_) => "",
        None if video.height.min(video.width) >= 720 => ":in_color_matrix=bt709",
        None => ":in_color_matrix=bt601",
    };
    let chain = crate::fx::video_chain(fx, (video.width, video.height), flags, clock);
    if !chain.is_empty() {
        // 효과는 RGB로 계산하고, 끝나면 효과가 없을 때와 같은 색 행렬·표시로 되돌린다(구간마다 색이 같다).
        let working = crate::fx::WORKING;
        let (rgb, back) = match (video.hdr, video.color_space.as_deref()) {
            (Some(hdr), _) => (
                format!(
                    "scale=iw:ih:in_color_matrix={}:out_range=pc:flags={flags},format=gbrp16le,\
                     lut3d=file={}:interp=tetrahedral,{working}",
                    lut_matrix(video),
                    crate::hdr::lut_name(hdr)
                ),
                "out_color_matrix=bt709:out_range=tv,\
                 setparams=range=tv:color_primaries=bt709:color_trc=bt709:colorspace=bt709"
                    .to_string(),
            ),
            (None, None) => (
                format!("scale=iw:ih{matrix}:flags={flags},{working}"),
                "out_color_matrix=bt601,setparams=range=unknown:colorspace=unknown".to_string(),
            ),
            (None, Some(space)) => {
                let space = known_color_space(space);
                let out = match space {
                    "smpte170m" => "smpte170m",
                    "bt470bg" => "bt470",
                    "smpte240m" => "smpte240m",
                    "fcc" => "fcc",
                    "bt2020nc" | "bt2020c" => "bt2020",
                    _ => "bt709",
                };
                (
                    format!("scale=iw:ih:flags={flags},{working}"),
                    format!("out_color_matrix={out}:out_range=tv,setparams=range=tv:colorspace={space}"),
                )
            }
        };
        return format!("{before}{rgb},{chain},{crop}{scale}:{back},{end}");
    }
    if let Some(hdr) = video.hdr {
        return format!(
            "{before}{crop}{scale}:in_color_matrix={}:out_range=pc,format=gbrp16le,\
             lut3d=file={}:interp=tetrahedral,\
             scale=out_color_matrix=bt709:out_range=tv:flags={flags},format=yuv420p10le,\
             setparams=range=tv:color_primaries=bt709:color_trc=bt709:colorspace=bt709,{end}",
            lut_matrix(video),
            crate::hdr::lut_name(hdr)
        );
    }
    format!("{before}{crop}{scale}{matrix},{end}")
}

/// 겹쳐 그리는 층의 그림: 원본에서 화면에 보일 부분만 잘라 키우는 필터(`prepare`, fps 앞), 자르고 시각을 다시
/// 매긴 뒤 돌리고 투명하게 하는 필터(`finish`, 앞에 쉼표), 그 그림의 가운데가 놓일 화면 자리(`size` 픽셀).
/// 불투명도의 마스크는 `prepare`와 `finish` 사이에 곱한다(마스크는 모션 전 원본 픽셀에 있다).
#[derive(Clone, Debug, PartialEq)]
pub struct Placement {
    pub prepare: String,
    pub finish: String,
    pub center: (f64, f64),
    /// `prepare`가 낸 그림(돌리기 전)과, 원본 픽셀을 그 그림 픽셀로 옮기는 식: 마스크를 그릴 자리.
    pub raster: crate::mask::Raster,
}

/// 고정 효과를 적용한 층의 그림. `output`은 시퀀스 크기(위치의 단위), `size`는 그릴 크기다. 화면에
/// 맞춘 크기에 (가로, 세로) 비율을 곱하고, 기준점을 위치에 놓고 그 둘레로 키우고 돌린다(FilmCraft의
/// `T(위치)·R(회전)·S(가로, 세로)·T(−기준점)`). 화면 밖으로 나가는 부분은 원본에서 미리 잘라 큰 비율에서도 화면
/// 크기만큼만 다룬다. 보이지 않으면(비율·불투명도 0, 화면 밖) `None`.
pub(crate) fn placement(
    video: &VideoStreamInfo,
    effects: Effects,
    look: Look,
    output: (u32, u32),
    size: (u32, u32),
    flags: &str,
) -> Option<Placement> {
    let (w, h) = (f64::from(size.0), f64::from(size.1));
    let (iw, ih) = (f64::from(video.width), f64::from(video.height));
    // 자동 리프레임(시퀀스)은 클립이 화면을 채우게 키운다.
    let effects = crate::fx::reframe_fill(look.0, effects, (video.width, video.height), output);
    let (sx, sy) = effects.scale_xy();
    if effects.opacity <= 0 || sx <= 0.0 || sy <= 0.0 || iw < 1.0 || ih < 1.0 {
        return None;
    }
    // 원본 픽셀 하나가 화면에서 차지하는 가로·세로 크기.
    let fit = effects.base_fit((video.width, video.height), size, output);
    let (kx, ky) = (fit * sx, fit * sy);
    let (px, py) = effects.center(output.0, output.1);
    let c = (px * w / f64::from(output.0), py * h / f64::from(output.1));
    let a = effects.anchor_px((video.width, video.height));
    let theta = (f64::from(effects.rotation) / 10.0).to_radians();
    let (sin, cos) = theta.sin_cos();
    // 화면의 네 모서리를 원본 좌표로 되돌려 보이는 부분을 찾는다.
    let to_source = |x: f64, y: f64| {
        let (dx, dy) = (x - c.0, y - c.1);
        (a.0 + (dx * cos + dy * sin) / kx, a.1 + (-dx * sin + dy * cos) / ky)
    };
    let corners = [
        to_source(0.0, 0.0),
        to_source(w, 0.0),
        to_source(0.0, h),
        to_source(w, h),
    ];
    let margin = 1.0 + 2.0 / kx.min(ky);
    let range = |pick: fn(&(f64, f64)) -> f64, limit: f64| {
        let lo = corners.iter().map(pick).fold(f64::INFINITY, f64::min);
        let hi = corners.iter().map(pick).fold(f64::NEG_INFINITY, f64::max);
        ((lo - margin).floor().max(0.0), (hi + margin).ceil().min(limit))
    };
    let (x0, x1) = range(|p| p.0, iw);
    let (y0, y1) = range(|p| p.1, ih);
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    let (cw, ch) = (x1 - x0, y1 - y0);
    let crop = if (x0, y0, cw, ch) == (0.0, 0.0, iw, ih) {
        String::new()
    } else {
        format!("crop={cw}:{ch}:{x0}:{y0}:exact=1,")
    };
    let (tw, th) = ((cw * kx).round().max(1.0), (ch * ky).round().max(1.0));
    // 자른 부분의 가운데가 기준점에서 벗어난 만큼 키우고 돌려 화면에서 옮긴다.
    let (dx, dy) = ((x0 + cw / 2.0 - a.0) * kx, (y0 + ch / 2.0 - a.1) * ky);
    let center = (c.0 + dx * cos - dy * sin, c.1 + dx * sin + dy * cos);
    let mut finish = String::new();
    if effects.rotation % 3600 != 0 {
        finish.push_str(&format!(
            ",rotate=a={theta}:ow=rotw({theta}):oh=roth({theta}):c=black@0"
        ));
    }
    if effects.opacity < 1000 {
        finish.push_str(&format!(",lutyuv=a=val*{}", f64::from(effects.opacity) / 1000.0));
    }
    let (scale_x, scale_y) = (tw / cw, th / ch);
    Some(Placement {
        prepare: convert(
            video,
            false,
            look,
            &crop,
            &format!("scale={tw}:{th}:flags={flags}"),
            flags,
            "setsar=1,format=yuva444p",
        ),
        finish,
        center,
        raster: crate::mask::Raster {
            size: (tw as u32, th as u32),
            scale: (scale_x, scale_y),
            offset: (-x0 * scale_x, -y0 * scale_y),
        },
    })
}

/// 영상 구간을 읽을 원본과 그 영상 스트림. 간격이거나 영상이 없는 원본(소리 파일)이면 `None`.
pub fn video_source<'a>(plan: &'a RenderPlan, segment: &Segment) -> Option<(&'a MediaAsset, &'a VideoStreamInfo)> {
    let asset = plan.asset(segment.asset?)?;
    Some((asset, asset.info.video.as_ref()?))
}

/// 원본의 `first` 프레임부터 읽기 위한 탐색. 사진은 한 장뿐이라 언제나 처음부터 읽고
/// 프레임 격자가 그 한 장을 되풀이한다.
pub fn video_seek(asset: &MediaAsset, first: i64, rate: FrameRate) -> InputSeek {
    // 오프라인 원본은 오프라인 화면 한 장을 되풀이한다.
    if crate::offline::status(asset).is_some() {
        return InputSeek::before(0, rate);
    }
    match asset.info.kind {
        // 리더는 프레임마다 그림이 달라 그 프레임부터 그려 읽는다.
        MediaKind::Synthetic if asset.info.synthetic == Some(Synthetic::CountingLeader) => {
            InputSeek::before(first, rate)
        }
        MediaKind::Still | MediaKind::Graphic | MediaKind::Synthetic => InputSeek::before(0, rate),
        _ => InputSeek::before(first, rate),
    }
}

/// 합성 항목의 그림 한 장을 내는 필터 소스(끝에 라벨을 붙여 쓴다): 한 색이고, 조정 레이어는 투명하다. 사진처럼 한
/// 장뿐이라 프레임 격자가 되풀이한다.
fn synthetic_picture(kind: Synthetic, video: &VideoStreamInfo) -> String {
    let [r, g, b, a] = kind.color().unwrap_or([0, 0, 0, 0]);
    format!(
        "color=c=0x{r:02x}{g:02x}{b:02x}{a:02x}:s={}x{}:r=25,format={},trim=end_frame=1",
        video.width.max(1),
        video.height.max(1),
        if a == 255 { "rgb24" } else { "rgba" }
    )
}

/// 합성 항목의 영상을 읽는 법(끝에 라벨을 붙여 쓴다): 입력 인자(없으면 입력 없는 필터 소스)와 그 입력 뒤의 필터.
/// 한 색은 [`synthetic_picture`], 컬러 바는 그림 한 장, 리더는 `seek`부터 `until` 앞까지(`rate`로 센 원본 프레임)
/// 그린 프레임들(원본 시각을 매긴다). 그림 파일은 작업 폴더([`crate::hdr::lut_dir`])에 쓴다.
pub(crate) fn synthetic_video(
    kind: Synthetic,
    video: &VideoStreamInfo,
    rate: FrameRate,
    seek: &InputSeek,
    until: i64,
) -> (Option<Vec<OsString>>, String) {
    let size = (video.width.max(1), video.height.max(1));
    let file = |name: String| {
        ["-protocol_whitelist", "file", "-i"]
            .map(OsString::from)
            .into_iter()
            .chain([OsString::from(name)])
            .collect::<Vec<_>>()
    };
    match kind {
        Synthetic::BarsAndTone => {
            if let Err(e) = crate::synthetic::write_bars(size) {
                log::warn!("could not draw the colour bars: {e}");
            }
            (Some(file(crate::synthetic::bars_name(size))), "format=rgb24".into())
        }
        Synthetic::CountingLeader => {
            let first = seek.first_frame.max(0);
            if let Err(e) = crate::synthetic::write_leader(size, rate, first..until.max(first + 1)) {
                log::warn!("could not draw the counting leader: {e}");
            }
            let mut args: Vec<OsString> = [
                "-framerate".to_string(),
                format!("{}/{}", rate.num(), rate.den()),
                "-start_number".to_string(),
                first.to_string(),
            ]
            .map(OsString::from)
            .to_vec();
            args.extend(file(crate::synthetic::leader_pattern(size, rate)));
            (Some(args), format!("format=rgb24,setpts=(N+{first})/FRAME_RATE/TB"))
        }
        _ => (None, synthetic_picture(kind, video)),
    }
}

/// 합성 항목의 소리(스테레오, [`katarina_core::SYNTHETIC_SAMPLE_RATE`]): 원본 프레임 `first`부터 `until`까지의
/// 1 kHz −20 dBFS 사인파(FilmCraft와 같다). 리더는 매초 첫 프레임 동안만 소리가 난다. 원본 시각을 매긴다.
fn synthetic_audio(kind: Synthetic, rate: FrameRate, first: i64, until: i64) -> String {
    let sr = i64::from(katarina_core::SYNTHETIC_SAMPLE_RATE);
    let start = rate.sample_at_frame(first.max(0), katarina_core::SYNTHETIC_SAMPLE_RATE);
    let end = rate.sample_at_frame(until.max(first.max(0)) + 1, katarina_core::SYNTHETIC_SAMPLE_RATE);
    // 위상은 정수로 접어 늦은 자리에서도 정확하다.
    let gate = if kind == Synthetic::CountingLeader {
        format!("*lt(mod(n+{start},{sr})*{},{sr}*{})", rate.num(), rate.den())
    } else {
        String::new()
    };
    format!(
        "aevalsrc=exprs='0.1*sin(2*PI*mod((n+{start})*1000,{sr})/{sr}){gate}':s={sr}:c=stereo,\
         atrim=end_sample={},asetpts=(N+{start})/SR/TB",
        (end - start).max(1)
    )
}

/// 오프라인 원본의 소리: 원본 프레임 `first`부터 `until`까지의 무음(그 원본의 샘플 레이트와 채널 수라서 파일을
/// 읽을 때와 같이 다룬다). 원본 시각을 매긴다.
fn offline_audio(rate: FrameRate, sample_rate: u32, channels: u16, first: i64, until: i64) -> String {
    let start = rate.sample_at_frame(first.max(0), sample_rate);
    let end = rate.sample_at_frame(until.max(first.max(0)) + 1, sample_rate);
    let exprs = vec!["0"; usize::from(channels.max(1))].join("|");
    format!(
        "aevalsrc=exprs='{exprs}':s={sample_rate},atrim=end_sample={},asetpts=(N+{start})/SR/TB",
        (end - start).max(1)
    )
}

/// 오프라인 원본의 그림을 읽는 입력 인자(그 항목의 영상 크기로 그린 오프라인 화면 한 장)와 그 뒤의 필터.
pub(crate) fn offline_video(
    asset: &MediaAsset,
    video: &VideoStreamInfo,
    reason: crate::offline::Reason,
) -> (Vec<OsString>, &'static str) {
    let path = crate::offline::write_slate(asset, (video.width, video.height), reason);
    (
        ["-protocol_whitelist", "file", "-i"]
            .map(OsString::from)
            .into_iter()
            .chain([path.into_os_string()])
            .collect(),
        "format=rgb24",
    )
}

/// 효과가 읽는 트랙을 그리는 데 쓰는, 겹쳐 그리는 구간 하나의 것들.
struct Read<'a> {
    plan: &'a RenderPlan,
    segment: &'a Segment,
    stack: &'a Stack,
    size: (u32, u32),
    flags: &'a str,
    prefix: &'a str,
}

/// 구간에서 효과가 읽은 트랙들의 그림: (트랙, 그린 그림, 나눠 줄 라벨들).
#[derive(Default)]
struct Reads(Vec<(usize, String, Vec<String>)>);

/// 층의 픽셀 하나가 출력 크기 `size`에서 차지하는 (가로, 세로) 크기(고정 모션). 돌린 층은 두 값의 기하 평균이다.
/// 조정 레이어는 시퀀스 크기의 그림이 층이다.
fn layer_scale(plan: &RenderPlan, asset: AssetId, effects: Effects, size: (u32, u32)) -> (f64, f64) {
    let source = match plan.asset(asset).and_then(|a| a.info.video.as_ref()) {
        Some(v) if !is_adjustment(plan, asset) => (v.width, v.height),
        _ => (plan.output.width, plan.output.height),
    };
    let fit = effects.base_fit(source, size, (plan.output.width, plan.output.height));
    let (sx, sy) = effects.scale_xy();
    let (kx, ky) = (fit * sx, fit * sy);
    if effects.rotation % 3600 == 0 {
        (kx, ky)
    } else {
        let k = (kx * ky).sqrt();
        (k, k)
    }
}

/// 원본 `id`가 조정 레이어인지.
fn is_adjustment(plan: &RenderPlan, id: AssetId) -> bool {
    plan.asset(id).and_then(|a| a.info.synthetic) == Some(Synthetic::Adjustment)
}

/// 검은 화면 `frames`장(`size`, 시퀀스 프레임 레이트).
pub fn black(out: &str, frames: i64, size: (u32, u32), rate: FrameRate) -> String {
    format!(
        "color=c=black:s={}x{}:r={}/{},trim=end_frame={frames},setpts=PTS-STARTPTS,setsar=1[{out}]",
        size.0,
        size.1,
        rate.num(),
        rate.den()
    )
}

/// 역방향 클립을 한 번에 뒤집어 읽는 최대 프레임 수: 뒤집기는 조각 전체를 메모리에 모으므로 긴 클립은
/// 이만큼씩 나눠 읽는다.
const REVERSE_CHUNK: i64 = 60;

/// 틱을 초(소수 아홉 자리 문자열)로.
fn seconds(t: Tick) -> String {
    let nanos = i128::from(t.0) * 1_000_000_000 / i128::from(TICKS_PER_SECOND);
    let sign = if nanos < 0 { "-" } else { "" };
    let nanos = nanos.abs();
    format!("{sign}{}.{:09}", nanos / 1_000_000_000, nanos % 1_000_000_000)
}

/// 두 수의 최대공약수.
fn gcd(mut a: u64, mut b: u64) -> u64 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a.max(1)
}

/// 속도가 바뀐 클립 시간 `[t0, t0 + n)`을 원본에서 뽑는 격자: 원본 쪽 프레임 레이트(분수)와 첫 장의 원본 시각.
/// 정방향은 "시퀀스 프레임 레이트 ÷ 속도"로 클립 시간 `t0`부터, 역방향은 같은 격자로 `t0 + n − 1`부터 뽑는다. 프레임
/// 고정은 시퀀스 프레임 레이트로 고정한 시각부터다.
fn paced_grid(timing: &Timing, t0: i64, n: i64, rate: FrameRate) -> ((u64, u64), Tick) {
    if let Some(hold) = timing.pace.hold {
        return ((u64::from(rate.num()), u64::from(rate.den())), hold);
    }
    let low = if timing.pace.reverse {
        timing.source_at(t0 + n - 1, rate)
    } else {
        timing.source_at(t0, rate)
    };
    let (num, den) = (
        u64::from(rate.num()) * u64::from(katarina_core::FULL_SPEED),
        u64::from(rate.den()) * u64::from(timing.pace.speed),
    );
    let g = gcd(num, den);
    ((num / g, den / g), low)
}

/// 원본을 1:1로 읽는 조각(원본 프레임 `first`부터 `frames`장, 시퀀스 프레임 격자)의 효과 시계. `fx`번 효과 목록에
/// 클립 시간으로 움직이는 효과가 없으면 `None`.
fn plain_clock(plan: &RenderPlan, fx: Option<usize>, first: i64, frames: i64) -> Option<Clock> {
    let timing = fx.and_then(|i| plan.clocks.get(i).copied().flatten())?;
    let rate = plan.output.frame_rate;
    let nanos = rate.frame_to_units(first, 1_000_000_000);
    Some(Clock {
        fps: (u64::from(rate.num()), u64::from(rate.den())),
        start: format!("{}.{:09}", nanos / 1_000_000_000, nanos % 1_000_000_000),
        first: first - rate.tick_to_frame(timing.source_in),
        reverse: false,
        hold: false,
        frames,
        length: timing.frames,
        rate,
        stamp: fx.and_then(|i| plan.stamps.get(i).cloned().flatten()),
        clip: fx.and_then(|i| crate::analysis::source(plan, i)).map(|s| s.key),
        frame: (plan.output.width, plan.output.height),
    })
}

/// 속도가 바뀐 조각(클립 시간 `t0`부터 `n`장, [`paced_grid`])의 효과 시계.
fn paced_clock(plan: &RenderPlan, fx: Option<usize>, timing: &Timing, t0: i64, n: i64) -> Option<Clock> {
    let clip = fx.and_then(|i| plan.clocks.get(i).copied().flatten())?;
    let rate = plan.output.frame_rate;
    let (fps, low) = paced_grid(timing, t0, n, rate);
    let reverse = timing.pace.reverse && timing.pace.hold.is_none();
    Some(Clock {
        fps,
        start: seconds(low),
        first: if reverse { t0 + n - 1 } else { t0 },
        reverse,
        hold: timing.pace.hold.is_some(),
        frames: n,
        length: clip.frames,
        rate,
        stamp: fx.and_then(|i| plan.stamps.get(i).cloned().flatten()),
        clip: fx.and_then(|i| crate::analysis::source(plan, i)).map(|s| s.key),
        frame: (plan.output.width, plan.output.height),
    })
}

/// `timing`으로 클립 시간 `[t0, t0 + n)`을 원본에서 골라 시퀀스 프레임 격자의 `n`장으로 만드는 필터(입력
/// 라벨 뒤, `prepare`와 `tail`은 앞뒤에 붙인다). 정방향은 원본을 "시퀀스 프레임 레이트 ÷ 속도"로 뽑고(빠르면
/// 건너뛰고 느리면 되풀이한다), 역방향은 같은 장들을 거꾸로 세운다. 프레임 고정은 한 장을 되풀이한다(`frozen`이면
/// `prepare`가 이미 그 장을 되풀이하며 효과를 움직인다). 시각은 클립 시간으로 매겨 `fade`(클립 시간)를 붙인 뒤 0부터
/// 다시 매긴다. `(early, late)`는 효과(에코)를 위해 앞뒤로 더 읽는 장 수다: 효과를 지난 뒤 `[t0, t0 + n)`만 남긴다.
///
/// 시간 보간이 프레임 혼합이나 광학 흐름이면(프레임 고정이 아닐 때) 격자의 장을 고르지 않고 `minterpolate`로 정확한
/// 원본 시각의 장을 만든다(FilmCraft `crates/render/src/lib.rs`의 `interpolation_blend`): 첫 장의 원본 시각을 0으로
/// 옮기면 만든 장들이 그 시각부터 격자에 놓인다. 클립의 원본 끝부터는 잘려 나간 원본이므로 섞지 않는다(마지막 장을
/// 되풀이한다). 장면 바뀜을 찾지 않고 늘 섞는다.
#[allow(clippy::too_many_arguments)]
fn paced_filter(
    timing: &Timing,
    (t0, n): (i64, i64),
    (early, late): (i64, i64),
    rate: FrameRate,
    (prepare, frozen): (&str, bool),
    fade: Option<Fade>,
    layer: bool,
    tail: &str,
) -> String {
    let prepare = if prepare.is_empty() {
        String::new()
    } else {
        format!("{prepare},")
    };
    let keep = if early > 0 || late > 0 {
        format!(",trim=start_frame={early}:end_frame={}", early + n)
    } else {
        String::new()
    };
    let (t0, n) = (t0 - early, n + early + late);
    let ((num, den), low) = paced_grid(timing, t0, n, rate);
    let grid = format!("fps=fps={num}/{den}:start_time={}:round=near", seconds(low));
    let pick = if timing.pace.hold.is_some() && !frozen {
        format!("{grid},trim=end_frame=1,tpad=stop={}:stop_mode=clone", (n - 1).max(0))
    } else {
        let mode = match timing.interpolation {
            _ if timing.pace.hold.is_some() => None,
            TimeInterpolation::FrameSampling => None,
            TimeInterpolation::FrameBlending => Some("mi_mode=blend"),
            TimeInterpolation::OpticalFlow => Some("mi_mode=mci:mc_mode=aobmc:me_mode=bidir:vsbmc=1"),
        };
        let read = match mode {
            Some(mode) => {
                let end = Tick(timing.source_in.0 + timing.pace.scale(rate.frame_to_tick(timing.frames)).0);
                format!(
                    "setpts=PTS-({})/TB,trim=end={},minterpolate=fps={num}/{den}:{mode}:scd=none,trim=start=0",
                    seconds(low),
                    seconds(Tick((end.0 - low.0).max(1)))
                )
            }
            None => grid,
        };
        format!(
            "{read},tpad=stop=-1:stop_mode=clone,trim=end_frame={n}{}",
            if timing.pace.reverse && timing.pace.hold.is_none() {
                ",reverse"
            } else {
                ""
            }
        )
    };
    // 뽑은 장은 "프레임 레이트 ÷ 속도"의 시간 단위와 길이를 지닌다. 시간 단위를 시퀀스 한 프레임으로 바꿔
    // 장 번호(클립 시간)를 그대로 매기고(분수 시각이 잘려 겹치지 않게), 시퀀스 프레임 레이트로 한 번 더 맞춰
    // 장마다 한 프레임 길이가 되게 한다(내보낼 때 인코더가 길이를 보고 장을 되풀이하지 않게).
    format!(
        "{prepare}{pick},settb=expr={den}/{num},setpts=N+({t0}){keep},fps=fps={num}/{den}{},setpts=PTS-STARTPTS{tail}",
        video_fade(fade, rate, layer),
        num = rate.num(),
        den = rate.den(),
    )
}

/// 오디오 속도 바꾸기(앞에 쉼표): 피치를 지키면 `atempo`(0.5–100배씩 이어 붙인다), 아니면 재생 속도 자체를
/// 바꿔 높이도 함께 바뀐다.
fn tempo(speed: f64, keep_pitch: bool, source_rate: u32, output_rate: u32) -> String {
    if (speed - 1.0).abs() < 1e-9 {
        return format!(",aresample={output_rate}");
    }
    if !keep_pitch {
        let shifted = (f64::from(source_rate) * speed).round().max(1.0) as u32;
        return format!(",asetrate={shifted},aresample={output_rate}");
    }
    let mut left = speed;
    let mut out = String::new();
    while left < 0.5 {
        out.push_str(",atempo=0.5");
        left /= 0.5;
    }
    while left > 100.0 {
        out.push_str(",atempo=100");
        left /= 100.0;
    }
    out.push_str(&format!(",atempo={left:.6},aresample={output_rate}"));
    out
}

/// 클립이 없는 곳의 바탕 `frames`장: 검은 화면, 투명하게 그리는 계획이면 투명한 화면.
fn backdrop(plan: &RenderPlan, out: &str, frames: i64, size: (u32, u32), rate: FrameRate) -> String {
    if plan.transparent {
        transparent(out, frames, size, rate)
    } else {
        black(out, frames, size, rate)
    }
}

/// 투명한 화면 `frames`장(`size`, 시퀀스 프레임 레이트).
fn transparent(out: &str, frames: i64, size: (u32, u32), rate: FrameRate) -> String {
    format!(
        "color=c=black@0:s={}x{}:r={}/{},format=yuva444p,trim=end_frame={frames},setpts=PTS-STARTPTS,setsar=1[{out}]",
        size.0,
        size.1,
        rate.num(),
        rate.den()
    )
}

/// 무음 `samples`개(`sample_rate`Hz 스테레오).
pub fn silence(out: &str, samples: i64, sample_rate: u32) -> String {
    format!("anullsrc=r={sample_rate}:cl=stereo,atrim=end_sample={samples},{STEREO}[{out}]")
}

/// FFmpeg 입력 인자와 필터 문장을 모은다.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Graph {
    /// 모든 입력의 인자(`-ss … -i …`를 입력마다).
    pub inputs: Vec<OsString>,
    pub statements: Vec<String>,
    count: usize,
    /// 지금까지 그린 중첩 시퀀스의 수(라벨을 겹치지 않게 짓는다).
    nests: usize,
    /// 맨 바깥에서 받은 크기 변환 방식과 입력 묶기 한도(중첩된 시퀀스를 그릴 때 그대로 쓴다).
    scaler: String,
    limits: Option<(i64, usize)>,
}

impl Graph {
    /// 지금까지 더한 입력 수(다음 입력의 번호).
    pub fn input_count(&self) -> usize {
        self.count
    }

    fn add_input(&mut self, args: Vec<OsString>) -> usize {
        self.inputs.extend(args);
        self.count += 1;
        self.count - 1
    }

    /// 계획의 `fx`번 효과 목록을 그림에 적용하는 필터들(없으면 비어 있다).
    fn look(plan: &RenderPlan, fx: Option<usize>) -> &[Fx] {
        fx.and_then(|i| plan.looks.get(i)).map_or(&[], Vec::as_slice)
    }

    /// `fx`번 효과 목록이 구간 앞뒤로 더 읽어야 하는 클립 시간의 (앞, 뒤) 장 수(에코). 원본을 1:1로 읽으면 앞은
    /// 원본 첫 장까지만 읽는다(`first`는 구간 첫 원본 프레임, 그 앞의 에코는 첫 장을 되풀이한다).
    fn reach(plan: &RenderPlan, fx: Option<usize>, first: Option<i64>) -> (i64, i64) {
        let (early, late) = crate::fx::echo_reach(Self::look(plan, fx), plan.output.frame_rate);
        (first.map_or(early, |f| early.min(f.max(0))), late)
    }

    /// 계획의 `fx`번 효과 목록을 소리에 적용하는 필터들(앞에 쉼표, 없으면 비어 있다). 효과에 들어가는 소리는
    /// 시각 `from`(표본 단위)에서 시작하고, 효과 뒤에는 `keep`(`[start, end)`)만 남긴다: 효과를 위해 앞당겨 읽은
    /// 부분과 효과가 늘린 꼬리(지연의 메아리)를 버리고, 모자라면(피치 시프터) 무음으로 채운다. 효과가 시각을
    /// 바꾸더라도 들어간 표본 순서대로 다시 매긴다.
    fn sound(plan: &RenderPlan, fx: Option<usize>, sample_rate: u32, from: i64, keep: (i64, i64)) -> String {
        let chain = fx
            .and_then(|i| plan.looks.get(i))
            .map_or_else(String::new, |fx| crate::fx::audio_chain(fx, sample_rate));
        if chain.is_empty() {
            return chain;
        }
        format!(
            "{chain},asetpts=(N+({from}))/SR/TB,apad,atrim=start_pts={}:end_pts={}",
            keep.0, keep.1
        )
    }

    /// 구간의 소리 효과가 앞당겨 들어야 하는 프레임 수: 효과가 바라는 길이와, 같은 클립에서 구간 앞에 있는 길이
    /// 가운데 짧은 것(클립 앞은 읽지 않는다).
    fn preroll(plan: &RenderPlan, fx: Option<usize>, lead: i64) -> i64 {
        let seconds = fx
            .and_then(|i| plan.looks.get(i))
            .map_or(0.0, |fx| crate::fx::preroll(fx));
        let frames = (seconds * plan.output.frame_rate.as_f64()).ceil() as i64;
        frames.min(lead).max(0)
    }

    /// 원본의 스트림 `index`를 `seek`부터 읽는 입력을 열고 그 라벨(대괄호 없이)을 돌려준다. `until`은 읽을
    /// 마지막 자리(원본 쪽 프레임, 이 시퀀스의 프레임 격자)의 다음이다.
    ///
    /// 파일은 FFmpeg 입력 하나다. 중첩된 시퀀스는 그 시퀀스의 계획에서 필요한 구간을 그 시퀀스의 크기로
    /// 그리고(소리는 트랙들을 섞고) 시퀀스 안의 시각을 그대로 매긴 것이다. 그래서 파일을 탐색해 읽은 것과
    /// 똑같이 다룬다(크기·프레임 레이트·샘플 레이트가 달라도 파일처럼 맞춘다). 시퀀스의 끝을 지나면 검은
    /// 화면과 무음이다.
    fn open(
        &mut self,
        plan: &RenderPlan,
        asset: &MediaAsset,
        index: u32,
        seek: InputSeek,
        until: i64,
        audio: bool,
    ) -> String {
        // 움직이는 그래픽: 필요한 프레임을 그림으로 그려 이미지 순서로 읽고, 그 클립 시각을 매긴다.
        if let Some(graphic) = plan.graphic(asset.id).filter(|g| g.animated()) {
            let rate = asset.info.frame_rate;
            let first = seek.first_frame.max(0);
            let end = until.max(first + 1);
            if let Err(e) = crate::graphic::write_frames(graphic, rate, first..end) {
                log::warn!("could not draw the graphic frames: {e}");
            }
            let input = self.add_input(
                [
                    "-framerate".to_string(),
                    format!("{}/{}", rate.num(), rate.den()),
                    "-start_number".to_string(),
                    first.to_string(),
                    "-protocol_whitelist".to_string(),
                    "file".to_string(),
                    "-i".to_string(),
                    graphic.frame_pattern(),
                ]
                .map(OsString::from)
                .to_vec(),
            );
            let out = format!("gfx{}_", self.nests);
            self.nests += 1;
            self.statements
                .push(format!("[{input}:0]setpts=(N+{first})/FRAME_RATE/TB[{out}]"));
            return out;
        }
        if let Some(reason) = crate::offline::status(asset) {
            let out = format!("off{}_", self.nests);
            self.nests += 1;
            if audio {
                let (rate, stream) = (plan.output.frame_rate, asset.info.audio.as_ref());
                let (sample_rate, channels) = stream.map_or((plan.sample_rate, 2), |a| (a.sample_rate, a.channels));
                self.statements.push(format!(
                    "{}[{out}]",
                    offline_audio(rate, sample_rate, channels, seek.first_frame, until)
                ));
                return out;
            }
            if let Some(video) = asset.info.video.as_ref() {
                let (args, filter) = offline_video(asset, video, reason);
                let input = self.add_input(args);
                self.statements.push(format!("[{input}:0]{filter}[{out}]"));
                return out;
            }
        }
        if let Some(kind) = asset.info.synthetic {
            let out = format!("syn{}_", self.nests);
            self.nests += 1;
            // 탐색 자리는 시퀀스 프레임으로 센다.
            let rate = plan.output.frame_rate;
            if audio {
                self.statements.push(format!(
                    "{}[{out}]",
                    synthetic_audio(kind, rate, seek.first_frame, until)
                ));
                return out;
            }
            if let Some(video) = asset.info.video.as_ref() {
                match synthetic_video(kind, video, rate, &seek, until) {
                    (Some(args), filter) => {
                        let input = self.add_input(args);
                        self.statements.push(format!("[{input}:0]{filter}[{out}]"));
                    }
                    (None, filter) => self.statements.push(format!("{filter}[{out}]")),
                }
                return out;
            }
        }
        let Some(inner) = plan.nest(asset.id) else {
            let input = self.add_input(seek.source_args(&asset.info));
            return format!("{input}:{index}");
        };
        let out = format!("nest{}_", self.nests);
        self.nests += 1;
        let (outer, rate) = (plan.output.frame_rate, inner.output.frame_rate);
        // 바깥 시퀀스의 프레임 자리를 안 시퀀스의 프레임으로. 프레임 레이트가 다르면 앞뒤로 한 프레임씩 넉넉히
        // 그린다(읽는 쪽이 가까운 프레임을 고른다).
        let inside = |frame: i64| rate.tick_to_frame(outer.frame_to_tick(frame));
        let slack = i64::from(outer != rate);
        let start = (inside(seek.first_frame) - slack).clamp(0, inner.total_frames);
        let end = (inside(until) + 1 + slack).clamp(start, inner.total_frames);
        let part = inner.slice(SeqFrame(start), SeqFrame(end));
        let (max_gap, max_inputs) = self.limits.unwrap_or((0, usize::MAX));
        if audio {
            let stamp = format!("asetpts=(N+{})/SR/TB", rate.sample_at_frame(start, inner.sample_rate));
            if !self.audio(&part, &part.audio, &part.mix, max_gap, max_inputs, &stamp, &out) {
                // 소리가 없는 구간: 무음 한 샘플(그 뒤는 읽는 쪽이 무음으로 채운다).
                self.statements.push(format!(
                    "anullsrc=r={}:cl=stereo,atrim=end_sample=1,{stamp}[{out}]",
                    inner.sample_rate
                ));
            }
            return out;
        }
        let size = (inner.output.width, inner.output.height);
        let stamp = format!("settb=expr={}/{},setpts=N+{start}", rate.den(), rate.num());
        if part.total_frames <= 0 {
            self.statements.push(backdrop(inner, &format!("{out}k"), 1, size, rate));
            self.statements.push(format!("[{out}k]{stamp}[{out}]"));
            return out;
        }
        // 끝에 빈(검거나 투명한) 프레임 하나를 붙여, 시퀀스의 끝 뒤를 읽으면 마지막 프레임 대신 그것이
        // 되풀이되게 한다.
        let empty = if inner.transparent { "black@0" } else { "black" };
        let (flags, tail) = (self.scaler.clone(), format!("{stamp},tpad=stop=1:color={empty}"));
        self.video(&part, &part.segments, size, &flags, max_gap, max_inputs, &tail, &out);
        out
    }

    /// 영상 구간들(간격 포함)을 `size`로 맞춰 이어 붙이고 `tail`을 거쳐 `[out]`으로 낸다.
    /// 간격이 `max_gap` 프레임 이하로 건너뛰는 같은 원본의 구간은 입력 하나로 디코딩하고,
    /// 원본 입력은 `max_inputs`개까지 연다.
    #[allow(clippy::too_many_arguments)]
    pub fn video(
        &mut self,
        plan: &RenderPlan,
        segments: &[Segment],
        size: (u32, u32),
        flags: &str,
        max_gap: i64,
        max_inputs: usize,
        tail: &str,
        out: &str,
    ) {
        if self.scaler.is_empty() {
            self.scaler = flags.to_string();
        }
        self.limits.get_or_insert((max_gap, max_inputs));
        let mut labels = Vec::new();
        for (g, group) in group_segments(segments, max_gap, max_inputs).iter().enumerate() {
            labels.extend(self.video_group(plan, group, size, flags, &format!("{out}{g}")));
        }
        // 투명하게 그리는 계획은 조각마다 투명도가 있는 같은 형식으로 맞춰 잇는다.
        if plan.transparent {
            for label in &mut labels {
                let clear = format!("{label}_a");
                self.statements.push(format!("[{label}]format=yuva420p[{clear}]"));
                *label = clear;
            }
        }
        self.statements.push(join(&labels, false, tail, out));
    }

    /// 한 묶음의 구간들을 `size`로 그린 조각 라벨들.
    fn video_group(
        &mut self,
        plan: &RenderPlan,
        group: &[Segment],
        size: (u32, u32),
        flags: &str,
        prefix: &str,
    ) -> Vec<String> {
        let rate = plan.output.frame_rate;
        // 겹쳐 그리는 구간과 섞는 구간은 언제나 혼자 한 묶음이다.
        if let Some(stack) = group[0].stack.and_then(|i| plan.stacks.get(i)) {
            return vec![self.video_stack(plan, &group[0], stack, size, flags, prefix, false)];
        }
        if let Some(mix) = group[0].mix {
            return vec![self.video_mix(plan, &group[0], mix, size, flags, prefix)];
        }
        let fx = Self::look(plan, group[0].fx);
        if let (Some(timing), Some(source)) = (group[0].timing, video_source(plan, &group[0])) {
            let segment = &group[0];
            let prepare = |clock: Option<&Clock>| fit(source.1, size, flags, (fx, clock));
            return vec![self.paced_video(
                plan,
                source,
                &timing,
                (segment.src_in.0, segment.frames(), segment.fx),
                segment.fade,
                (&prepare, false, ""),
                prefix,
            )];
        }
        let Some((asset, video)) = video_source(plan, &group[0]) else {
            let label = format!("{prefix}k");
            let frames = group.iter().map(Segment::frames).sum();
            self.statements.push(backdrop(plan, &label, frames, size, rate));
            return vec![label];
        };
        // 효과가 있는 구간은 혼자 한 묶음이다. 에코가 읽는 앞뒤 장도 읽어 효과 뒤에 자른다.
        let (early, late) = Self::reach(plan, group[0].fx, Some(group[0].src_in.0));
        let first = group[0].src_in.0 - early;
        let seek = video_seek(asset, first, rate);
        let until = group[group.len() - 1].src_out.0 + late;
        let input = self.open(plan, asset, video.index, seek, until, false);
        let clock = plain_clock(plan, group[0].fx, first, group[0].frames() + early + late);
        let part = video_part(
            &input,
            prefix,
            group,
            seek,
            rate,
            &fit(video, size, flags, (fx, clock.as_ref())),
        );
        self.statements.extend(part.statements);
        part.outputs
    }

    /// 들리는 트랙들(트랙마다 간격 포함 구간)을 `plan.sample_rate`Hz 스테레오로 만들고 트랙마다 그 믹서(볼륨·팬·
    /// 음소거)를 거쳐 더한 뒤, 믹스 페이더(`mix`)와 `tail`을 거쳐 `[out]`으로 낸다. 트랙이 없으면 아무것도 하지 않고
    /// `false`. 믹서의 키프레임 시각은 `lanes`가 시작하는 자리부터 잰다.
    #[allow(clippy::too_many_arguments)]
    pub fn audio(
        &mut self,
        plan: &RenderPlan,
        lanes: &[AudioLane],
        mix: &TrackStrip,
        max_gap: i64,
        max_inputs: usize,
        tail: &str,
        out: &str,
    ) -> bool {
        let rate = plan.output.frame_rate;
        let output_rate = plan.sample_rate;
        self.limits.get_or_insert((max_gap, max_inputs));
        let mut tracks = Vec::new();
        for (t, lane) in lanes.iter().enumerate() {
            let mut labels = Vec::new();
            for (g, group) in group_segments(&lane.segments, max_gap, max_inputs).iter().enumerate() {
                let prefix = format!("{out}{t}x{g}");
                if let Some(mix) = group[0].mix {
                    labels.push(self.audio_mix(plan, &group[0], mix, &prefix));
                    continue;
                }
                if let Some(remix) = group[0].remix.and_then(|i| plan.remixes.get(i)) {
                    labels.push(self.remix_audio(plan, &group[0], remix, &prefix));
                    continue;
                }
                let paced = group[0].timing.and_then(|t| {
                    let asset = plan.asset(group[0].asset?)?;
                    Some((t, asset, asset.info.audio.as_ref()?))
                });
                if let Some((timing, asset, stream)) = paced {
                    let s = &group[0];
                    let out_len = s.audio_span(rate, output_rate, output_rate).out_len;
                    labels.push(self.paced_audio(
                        plan,
                        (asset, stream),
                        &timing,
                        (s.src_in.0, s.frames(), Self::preroll(plan, s.fx, s.lead)),
                        out_len,
                        (s.fade, &s.effects, s.animation, s.fx),
                        &prefix,
                    ));
                    continue;
                }
                let stream = group[0]
                    .asset
                    .and_then(|id| plan.asset(id))
                    .and_then(|a| Some((a, a.info.audio.as_ref()?)));
                let Some((asset, stream)) = stream else {
                    let label = format!("{prefix}q");
                    let samples = group
                        .iter()
                        .map(|s| s.audio_span(rate, output_rate, output_rate).out_len)
                        .sum();
                    self.statements.push(silence(&label, samples, output_rate));
                    labels.push(label);
                    continue;
                };
                // 효과가 있는 구간은 같은 클립의 앞부분을 앞당겨 읽어 효과에 먼저 들려준다(효과가 있는 구간은
                // 혼자 한 묶음이다).
                let pre: Vec<i64> = group.iter().map(|s| Self::preroll(plan, s.fx, s.lead)).collect();
                let seek = InputSeek::with_audio_preroll(group[0].src_in.0 - pre[0], rate);
                let until = group[group.len() - 1].src_out.0;
                let input = self.open(plan, asset, stream.index, seek, until, true);
                let kept: Vec<AudioSpan> = group
                    .iter()
                    .map(|s| s.audio_span(rate, stream.sample_rate, output_rate))
                    .collect();
                let spans: Vec<AudioSpan> = group
                    .iter()
                    .zip(&kept)
                    .zip(&pre)
                    .map(|((s, span), pre)| {
                        let start = rate.sample_at_frame(s.src_in.0 - pre, stream.sample_rate);
                        AudioSpan {
                            src_start: start,
                            src_len: span.src_len + (span.src_start - start),
                            ..*span
                        }
                    })
                    .collect();
                let fades: Vec<String> = group
                    .iter()
                    .zip(kept.iter().zip(&spans))
                    .map(|(s, (span, early))| {
                        let animation = s.animation.and_then(|i| plan.animations.get(i));
                        // 효과 뒤에 페이드와 볼륨이 듣는다.
                        let keep = (span.src_start, span.src_start + span.src_len);
                        Self::sound(plan, s.fx, stream.sample_rate, early.src_start, keep)
                            + &audio_fade(s.fade, rate, stream.sample_rate)
                            + &animate::sound(&s.effects, animation, rate, 0)
                    })
                    .collect();
                let part = audio_part(
                    &input,
                    &prefix,
                    &spans,
                    &fades,
                    stream.sample_rate,
                    output_rate,
                    &channel_map(stream.channels, picked(asset)),
                );
                self.statements.extend(part.statements);
                labels.extend(part.outputs);
            }
            let track = format!("{out}{t}");
            // 트랙의 줄, 그다음 지나는 서브믹스 줄들.
            let strips: Vec<String> = std::iter::once(&lane.strip)
                .chain(&lane.route)
                .filter_map(animate::strip)
                .collect();
            let strip = if strips.is_empty() {
                "anull".to_string()
            } else {
                strips.join(",")
            };
            self.statements.push(join(&labels, true, &strip, &track));
            tracks.push(track);
        }
        // 믹스 페이더는 더한 뒤에 곱한다.
        let tail = match animate::strip(mix) {
            Some(fader) => format!("{fader},{tail}"),
            None => tail.to_string(),
        };
        match tracks.as_slice() {
            [] => false,
            [only] => {
                self.statements.push(format!("[{only}]{tail}[{out}]"));
                true
            }
            many => {
                let inputs: String = many.iter().map(|t| format!("[{t}]")).collect();
                self.statements.push(format!(
                    "{inputs}amix=inputs={}:duration=longest:normalize=0,{tail}[{out}]",
                    many.len()
                ));
                true
            }
        }
    }
}

impl Graph {
    /// 속도가 바뀐 클립 시간 `[t0, t0 + n)`을 원본에서 읽는다(`paced_filter`). 긴 역방향은 나눠 읽어 잇는다.
    /// `look`의 첫째는 읽는 조각의 클립 시계(`fx`번 효과 목록이 클립 시간으로 움직일 때)를 받아 `prepare`를 짓는다.
    /// 출력 라벨을 돌려준다.
    #[allow(clippy::too_many_arguments)]
    fn paced_video(
        &mut self,
        plan: &RenderPlan,
        source: (&MediaAsset, &VideoStreamInfo),
        timing: &Timing,
        (t0, n, fx): (i64, i64, Option<usize>),
        fade: Option<Fade>,
        look: (&Prepare, bool, &str),
        prefix: &str,
    ) -> String {
        let rate = plan.output.frame_rate;
        let (_, layer, tail) = look;
        if timing.pace.reverse && timing.pace.hold.is_none() && n > REVERSE_CHUNK {
            let mut labels = Vec::new();
            let mut at = t0;
            while at < t0 + n {
                let len = REVERSE_CHUNK.min(t0 + n - at);
                // 조각마다 `prepare`를 새로 지어 효과의 라벨과 시계가 조각마다 다르다.
                labels.push(self.paced_video(
                    plan,
                    source,
                    timing,
                    (at, len, fx),
                    fade,
                    look,
                    &format!("{prefix}r{at}"),
                ));
                at += len;
            }
            let out = format!("{prefix}j");
            self.statements.push(join(&labels, false, "null", &out));
            return out;
        }
        let (asset, video) = source;
        // 에코가 읽는 앞뒤 장(클립 시간)도 읽어 효과 뒤에 자른다. 원본 앞은 격자가 첫 장을 되풀이한다.
        let (early, late) = Self::reach(plan, fx, None);
        let (t0x, nx) = (t0 - early, n + early + late);
        let low = match timing.pace.hold {
            Some(hold) => hold,
            None if timing.pace.reverse => timing.source_at(t0x + nx - 1, rate),
            None => timing.source_at(t0x, rate),
        };
        let seek = video_seek(asset, rate.tick_to_frame(low).max(0), rate);
        let high = timing.source_at(t0x, rate).max(timing.source_at(t0x + nx - 1, rate));
        let until = rate.tick_to_frame(high).max(0) + 2;
        let input = self.open(plan, asset, video.index, seek, until, false);
        let out = format!("{prefix}p");
        let clock = paced_clock(plan, fx, timing, t0x, nx);
        let prepare = (look.0)(clock.as_ref());
        // 프레임 고정 클립에 클립 시간으로 움직이는 효과가 있으면 효과 앞의 격자가 그 장을 되풀이한다(효과가 모두
        // 아무것도 하지 않으면 격자도 없다).
        let frozen = clock.is_some_and(|c| c.hold && prepare.contains(&c.grid()));
        // 스틸 이미지는 한 장뿐이라 사이 장이 없다.
        let timing = &Timing {
            interpolation: match asset.info.kind {
                MediaKind::Still => TimeInterpolation::FrameSampling,
                _ => timing.interpolation,
            },
            ..*timing
        };
        self.statements.push(format!(
            "[{input}]{}[{out}]",
            paced_filter(
                timing,
                (t0, n),
                (early, late),
                rate,
                (&prepare, frozen),
                fade,
                layer,
                tail
            )
        ));
        out
    }

    /// 리믹스한 소리 클립의 구간(FilmCraft `crates/render/src/remix.rs`의 `read`·`render`)을 출력 샘플 레이트
    /// 스테레오로 읽는다. 구간이 보는 리믹스 출력 `[o0, o1)`에 걸친 조각마다 원본을 따로 읽어 제자리에 놓고
    /// 더한다. 이음매 `J`는 `[J − x/2, J + x/2)` 동안 나가는 조각이 cos, 들어오는 조각이 sin으로 바뀐다(등전력,
    /// `afade`의 `qsin`). 구간이 페이드 가운데서 시작하면 그 조각을 페이드 처음부터 읽고 끝에 잘라 낸다. 시각은
    /// 1:1로 읽는 클립처럼 원본 시각으로 매겨 효과·페이드·볼륨을 붙인다. 출력 라벨을 돌려준다.
    ///
    /// ```text
    ///  조각₀ ████████████▓▒░            ░▒▓ = 이음매의 크로스페이드(x)
    ///  조각₁            ░▒▓██████████▓▒░
    ///  조각₂                       ░▒▓██████
    ///  구간          [o0 ─────────── o1)
    /// ```
    fn remix_audio(&mut self, plan: &RenderPlan, segment: &Segment, remix: &Remix, prefix: &str) -> String {
        let rate = plan.output.frame_rate;
        let r = plan.sample_rate;
        let out = format!("{prefix}r");
        let out_len = segment.audio_span(rate, r, r).out_len;
        let source = segment
            .asset
            .and_then(|id| plan.asset(id))
            .and_then(|a| Some((a, a.info.audio.as_ref()?)));
        let Some((asset, stream)) = source else {
            self.statements.push(silence(&out, out_len, r));
            return out;
        };
        let start = rate.sample_at_frame(segment.src_in.0, r);
        let (o0, o1) = (
            start - tick_samples(remix.anchor, r),
            start - tick_samples(remix.anchor, r) + out_len,
        );
        let (pieces, x) = remix.samples(r);
        let (h0, h1) = (x / 2, x - x / 2);
        let last = pieces.len().saturating_sub(1);
        // 조각마다 (출력 자리 [a, z), 원본 표본, 페이드 인 시작, 페이드 아웃 시작) — 자리는 리믹스 출력의 표본.
        let mut reads = Vec::new();
        let mut d = 0i64;
        for (i, &(src, len)) in pieces.iter().enumerate() {
            let (ds, de) = (d, d + len);
            d = de;
            let fade_in = i > 0 && x > 0;
            let fade_out = i < last && x > 0;
            let s = if fade_in { ds - h0 } else { ds };
            let e = if fade_out { de + h1 } else { de };
            let (mut a, z) = (s.max(o0), e.min(o1));
            if z <= a {
                continue;
            }
            if fade_in && a < ds + h1 {
                a = s;
            } else if fade_out && a > de - h0 {
                a = de - h0;
            }
            // 원본 앞(첫 조각의 페이드 인 앞)은 읽지 않는다.
            let a = a.max(ds - src);
            reads.push((
                a,
                z,
                src + (a - ds),
                (fade_in && a <= s).then_some(s - a),
                fade_out.then_some(de - h0 - a),
            ));
        }
        // 리믹스의 원본 시작이 프레임 경계에 있지 않으면 첫 구간은 리믹스 출력보다 조금 앞에서 시작한다: 그만큼
        // 무음을 앞에 둔다.
        let Some(base) = reads.iter().map(|read| read.0).min().map(|b| b.min(o0)) else {
            self.statements.push(silence(&out, out_len, r));
            return out;
        };
        let sr = i128::from(stream.sample_rate);
        let mut labels = Vec::new();
        for (k, (a, z, src, fade_in, fade_out)) in reads.into_iter().enumerate() {
            let n = z - a;
            let first = (i128::from(src) * sr / i128::from(r)) as i64;
            let count = (i128::from(n) * sr / i128::from(r)) as i64 + 3;
            let (from, to) = (sample_tick(src, r), sample_tick(src + n, r));
            let seek = InputSeek::with_audio_preroll(rate.tick_to_frame(from), rate);
            let input = self.open(plan, asset, stream.index, seek, rate.tick_to_frame(to) + 2, true);
            let fades: String = fade_in
                .map(|at| format!(",afade=t=in:ss={at}:ns={x}:curve=qsin"))
                .into_iter()
                .chain(fade_out.map(|at| format!(",afade=t=out:ss={at}:ns={x}:curve=qsin")))
                .collect();
            let label = format!("{prefix}p{k}");
            self.statements.push(format!(
                "[{input}]{},apad,atrim=end_sample={count},asetpts=PTS-STARTPTS,\
                 aresample={r},apad,atrim=end_sample={n},asetpts=PTS-STARTPTS{fades},adelay=delays={}S:all=1,{STEREO}[{label}]",
                source_audio(stream.sample_rate, first, &channel_map(stream.channels, picked(asset))),
                a - base,
            ));
            labels.push(label);
        }
        let mixed = format!("{prefix}m");
        let inputs: String = labels.iter().map(|l| format!("[{l}]")).collect();
        self.statements.push(if labels.len() == 1 {
            format!("{inputs}anull[{mixed}]")
        } else {
            format!(
                "{inputs}amix=inputs={}:duration=longest:dropout_transition=0:normalize=0[{mixed}]",
                labels.len()
            )
        });
        let animation = segment.animation.and_then(|i| plan.animations.get(i));
        self.statements.push(format!(
            "[{mixed}]apad,atrim=start_sample={}:end_sample={},asetpts=(N+({start}))/SR/TB{}{}{},\
             asetpts=PTS-STARTPTS,{STEREO}[{out}]",
            o0 - base,
            o1 - base,
            Self::sound(plan, segment.fx, r, start, (start, start + out_len)),
            audio_fade(segment.fade, rate, r),
            animate::sound(&segment.effects, animation, rate, 0),
        ));
        out
    }

    /// 속도가 바뀐 소리 클립의 클립 시간 `[t0, t0 + n)`을 출력 샘플 레이트 스테레오 `out_len`개로 읽는다. 시각을
    /// 클립 시간으로 매겨 페이드와 볼륨(키프레임 포함)을 붙인다. 출력 라벨을 돌려준다.
    #[allow(clippy::too_many_arguments)]
    fn paced_audio(
        &mut self,
        plan: &RenderPlan,
        source: (&MediaAsset, &AudioStreamInfo),
        timing: &Timing,
        range: (i64, i64, i64),
        out_len: i64,
        sound: (Option<Fade>, &Effects, Option<usize>, Option<usize>),
        prefix: &str,
    ) -> String {
        let rate = plan.output.frame_rate;
        let output_rate = plan.sample_rate;
        let (asset, stream) = source;
        let out = format!("{prefix}s");
        if timing.pace.hold.is_some() {
            self.statements.push(silence(&out, out_len, output_rate));
            return out;
        }
        // 효과를 위해 `pre`프레임 앞당겨 읽고, 효과 뒤에 `[t0, t0 + n)`만 남긴다.
        let (t0, n, pre) = range;
        let start = rate.sample_at_frame(t0, output_rate);
        let keep = (start, start + out_len);
        let (t0, n, out_len) = (
            t0 - pre,
            n + pre,
            out_len + start - rate.sample_at_frame(t0 - pre, output_rate),
        );
        let step = rate.frame_to_tick(1);
        let (low, high) = if timing.pace.reverse {
            (
                timing.source_at(t0 + n - 1, rate),
                Tick(timing.source_at(t0, rate).0 + timing.pace.scale(step).0),
            )
        } else {
            (timing.source_at(t0, rate), timing.source_at(t0 + n, rate))
        };
        let sample = |t: Tick| (i128::from(t.0) * i128::from(stream.sample_rate) / i128::from(TICKS_PER_SECOND)) as i64;
        let (first, last) = (sample(low).max(0), sample(high).max(sample(low).max(0) + 1));
        let seek = InputSeek::with_audio_preroll(rate.tick_to_frame(low).max(0), rate);
        let until = rate.tick_to_frame(high).max(0) + 2;
        let input = self.open(plan, asset, stream.index, seek, until, true);
        let (fade, effects, animation, fx) = sound;
        let animation = animation.and_then(|i| plan.animations.get(i));
        self.statements.push(format!(
            "[{input}]{},apad,atrim=end_sample={},asetpts=PTS-STARTPTS{}{},\
             apad,atrim=end_sample={out_len},asetpts=(N+({}))/SR/TB{}{}{},asetpts=PTS-STARTPTS,{STEREO}[{out}]",
            source_audio(stream.sample_rate, first, &channel_map(stream.channels, picked(asset))),
            last - first,
            if timing.pace.reverse { ",areverse" } else { "" },
            tempo(
                timing.speed(),
                timing.pace.maintain_pitch,
                stream.sample_rate,
                output_rate
            ),
            rate.sample_at_frame(t0, output_rate),
            Self::sound(plan, fx, output_rate, rate.sample_at_frame(t0, output_rate), keep),
            audio_fade(fade, rate, output_rate),
            animate::sound(effects, animation, rate, 0),
        ));
        out
    }

    /// 겹쳐 그리는 구간: 맨 아래 층이 화면을 다 가리면 그 층을, 아니면 검은 바탕을 깔고 위 층들을
    /// 아래부터 자기 자리에 얹는다. 층은 불투명도의 마스크로 오려 내고(모션 전, 원본 픽셀에서) 자기 혼합 모드로
    /// 얹는다. 화면을 다 가리지 않는 구간에 혼합 모드가 있으면 투명한 바탕에 얹고(아무것도 없는 곳에서는 보통과
    /// 같다, FilmCraft와 같다) 끝에 검정 위에 놓는다. 두 클립을 섞는 층은 보통으로 얹는다. 출력 라벨을 돌려준다.
    /// `alone`이면 효과가 읽는 트랙만 그린 층이라 투명한 바탕에 그리고 검정 위에 놓지 않는다.
    #[allow(clippy::too_many_arguments)]
    fn video_stack(
        &mut self,
        plan: &RenderPlan,
        segment: &Segment,
        stack: &Stack,
        size: (u32, u32),
        flags: &str,
        prefix: &str,
        alone: bool,
    ) -> String {
        let rate = plan.output.frame_rate;
        let frames = segment.frames();
        let output = (plan.output.width, plan.output.height);
        let piece = |layer: &Layer, fade| Segment {
            asset: Some(layer.asset),
            src_in: layer.src_in(segment),
            src_out: SrcFrame(layer.src_in(segment).0 + frames),
            seq_start: SeqFrame(0),
            fade,
            mix: layer.mix,
            effects: Effects::default(),
            stack: None,
            animation: None,
            timing: layer.timing,
            fx: layer.fx,
            lead: 0,
            remix: None,
        };
        let masks_of = |i: Option<usize>| i.and_then(|i| stack.masks.get(i)).map(Vec::as_slice);
        let blends = stack
            .layers
            .iter()
            .any(|l| l.mix.is_none() && !l.effects.blend.is_normal());
        // 전환 중인 조정 레이어(나가는 쪽이나 들어오는 쪽)도 같다.
        let adjusts = stack
            .layers
            .iter()
            .any(|l| is_adjustment(plan, l.asset) || l.mix.as_ref().is_some_and(|m| is_adjustment(plan, m.asset)));
        // 조정 레이어는 아래가 비어 있는 곳을 투명한 채로 다룬다(효과가 빈 곳을 칠하지 않는다, FilmCraft와 같다).
        // 효과가 읽는 트랙(`alone`)은 투명한 바탕에 그린다.
        let clear = alone || plan.transparent || ((blends || adjusts) && !stack.covered);
        let mut reads = Reads::default();
        let reading = Read {
            plan,
            segment,
            stack,
            size,
            flags,
            prefix,
        };
        let mut layers = stack.layers.iter();
        let mut below = format!("{prefix}base");
        match layers.next() {
            Some(bottom) if stack.covered => {
                let labels = self.video_group(plan, &[piece(bottom, bottom.fade)], size, flags, &format!("{prefix}l0"));
                self.statements.push(join(&labels, false, "null", &below));
            }
            first => {
                self.statements.push(if clear {
                    transparent(&below, frames, size, rate)
                } else {
                    black(&below, frames, size, rate)
                });
                if first.is_some() {
                    layers = stack.layers.iter();
                }
            }
        }
        // 투명한 바탕에 얹을 때는 바탕의 투명도를 지킨다.
        let keep = if clear { ":format=auto" } else { "" };
        for (k, layer) in layers.enumerate() {
            let name = format!("{prefix}l{}", k + 1);
            let out = format!("{name}o");
            if let Some(mix) = layer.mix {
                // 두 클립을 각자 자리에 놓은 투명한 화면으로 만들어 섞는다(곱한 투명도로 섞어야
                // 가운데에서 어두워지지 않는다). 섞은 뒤 곱하기를 되돌려 보통 투명도로 얹는다(x86의
                // overlay는 곱한 투명도 옵션을 빠른 경로에서 따르지 않아 어두워진다). 조정 레이어는 아래 그림에 효과를 건
                // 것이 그 그림이라 전환이 효과를 서서히 넣고 뺀다(FilmCraft와 같다).
                let skip = layer.src_in(segment).0 - mix.from.0;
                let adjusts = [is_adjustment(plan, layer.asset), is_adjustment(plan, mix.asset)];
                let copies = adjusts.iter().filter(|a| **a).count();
                let mut copy = Vec::new();
                if copies > 0 {
                    let labels: Vec<String> = (0..=copies).map(|i| format!("{name}d{i}")).collect();
                    let outs: String = labels.iter().map(|l| format!("[{l}]")).collect();
                    self.statements.push(format!("[{below}]split={}{outs}", copies + 1));
                    below = labels[0].clone();
                    copy = labels[1..].to_vec();
                }
                let mut copies = copy.iter();
                let mut below_of = |adjust: bool| adjust.then(|| copies.next().cloned()).flatten();
                let (below_a, below_b) = (below_of(adjusts[0]), below_of(adjusts[1]));
                let a = self.mix_side(
                    plan,
                    below_a.as_deref(),
                    (layer.asset, mix.from.0, mix.frames),
                    (skip, frames),
                    (layer.effects, layer.animation, layer.timing, layer.fx),
                    masks_of(layer.masks),
                    size,
                    flags,
                    &format!("{name}a"),
                );
                let b = self.mix_side(
                    plan,
                    below_b.as_deref(),
                    (mix.asset, mix.to.0, mix.frames),
                    (skip, frames),
                    (
                        mix.incoming,
                        mix.incoming_animation,
                        mix.incoming_timing,
                        mix.incoming_fx,
                    ),
                    masks_of(layer.incoming_masks),
                    size,
                    flags,
                    &format!("{name}b"),
                );
                // 다른 트랙을 읽는 효과는 한쪽마다 건다. 한쪽 그림은 전환 처음부터(조정 레이어는 구간 끝까지) 이어진다.
                let after = |adjust: bool| if adjust { 0 } else { mix.frames - skip - frames };
                let a = self.read_on_side(
                    &reading,
                    &mut reads,
                    (layer.fx, layer.asset, layer.effects),
                    a,
                    (skip, after(adjusts[0])),
                    &format!("{name}aT"),
                );
                let b = self.read_on_side(
                    &reading,
                    &mut reads,
                    (mix.incoming_fx, mix.asset, mix.incoming),
                    b,
                    (skip, after(adjusts[1])),
                    &format!("{name}bT"),
                );
                self.statements.push(format!(
                    "[{a}][{b}]xfade=transition=fade:duration={}us:offset=0,unpremultiply=inplace=1,\
                     trim=start_frame={skip}:end_frame={},setpts=PTS-STARTPTS[{name}x]",
                    rate.frame_to_units(mix.frames, 1_000_000),
                    skip + frames,
                ));
                self.statements
                    .push(format!("[{below}][{name}x]overlay=x=0:y=0{keep}[{out}]"));
                below = out;
                continue;
            }
            if is_adjustment(plan, layer.asset) {
                let (kept, effect) = (format!("{name}k"), format!("{name}e"));
                self.statements.push(format!("[{below}]split[{kept}][{effect}]"));
                let picture = self.adjusted(
                    plan,
                    &effect,
                    layer.asset,
                    (layer.src_in(segment).0, frames),
                    (layer.effects, layer.animation, layer.timing, layer.fx),
                    layer.fade,
                    masks_of(layer.masks),
                    size,
                    flags,
                    &name,
                );
                let scale = layer_scale(plan, layer.asset, layer.effects, size);
                let picture = self.read_effects(
                    &reading,
                    &mut reads,
                    layer.fx,
                    picture,
                    scale,
                    (0, 0),
                    &format!("{name}T"),
                );
                below = self.place_layer(
                    &kept,
                    &picture,
                    None,
                    (layer.effects.blend, stack.covered, keep),
                    (frames, size, rate),
                    &name,
                );
                continue;
            }
            let Some((source, video)) = plan.asset(layer.asset).and_then(|a| Some((a, a.info.video.as_ref()?))) else {
                continue;
            };
            // 효과는 층의 그림을 만들 때 적용한다(읽는 조각에는 싣지 않는다).
            let read = Segment {
                fx: None,
                ..piece(layer, layer.fade)
            };
            let fx = Self::look(plan, layer.fx);
            // 에코가 읽는 앞뒤 장도 읽어 효과 뒤에 자른다.
            let (early, late) = Self::reach(plan, layer.fx, Some(read.src_in.0));
            let seek = video_seek(source, read.src_in.0 - early, rate);
            let masks = masks_of(layer.masks);
            // 원본을 1:1로 읽는 층의 클립 시계(속도가 바뀐 층은 읽는 조각마다 짓는다).
            let clock = layer
                .timing
                .is_none()
                .then(|| plain_clock(plan, layer.fx, read.src_in.0 - early, frames + early + late))
                .flatten();
            // 키프레임으로 모양이나 불투명도가 바뀌는 층은 출력 크기의 투명한 화면으로 그려 (0, 0)에 얹는다.
            if let Some(animation) = layer
                .animation
                .and_then(|i| plan.animations.get(i))
                .filter(|a| a.changes_picture())
            {
                let picture_of = |clock: Option<&Clock>| {
                    animate::animated_layer(
                        video,
                        &layer.effects,
                        animation,
                        read.src_in.0,
                        output,
                        size,
                        |scale, end| {
                            convert(
                                video,
                                false,
                                (fx, clock),
                                "",
                                &format!("{scale}:flags={flags}"),
                                flags,
                                end,
                            )
                        },
                    )
                };
                let animated = picture_of(clock.as_ref());
                // 마스크는 모서리를 옮기기 전에 곱한다.
                let tail = if masks.is_some() { "" } else { animated.tail.as_str() };
                let mut picture = match layer.timing {
                    Some(timing) => self.paced_video(
                        plan,
                        (source, video),
                        &timing,
                        (read.src_in.0, frames, layer.fx),
                        read.fade,
                        (&|clock: Option<&Clock>| picture_of(clock).prepare, true, tail),
                        &name,
                    ),
                    None => {
                        let input = self.open(plan, source, video.index, seek, read.src_out.0 + late, false);
                        let part = layer_part(&input, &name, &[read], seek, rate, &animated.prepare, true, tail);
                        self.statements.extend(part.statements);
                        part.outputs[0].clone()
                    }
                };
                if let Some(masks) = masks {
                    let cut = (read.src_in.0, frames);
                    picture = self.mask_layer(plan, &picture, masks, &animated.raster, layer.timing, cut, &name);
                    picture = self.then(&picture, &animated.tail, &format!("{name}t"));
                }
                if let Some(opacity) = &animated.opacity {
                    picture = animate::fade_alpha(
                        &mut self.statements,
                        &picture,
                        opacity,
                        frames,
                        size,
                        rate,
                        &format!("{name}f"),
                    );
                }
                let scale = layer_scale(plan, layer.asset, layer.effects, size);
                picture = self.read_effects(
                    &reading,
                    &mut reads,
                    layer.fx,
                    picture,
                    scale,
                    (0, 0),
                    &format!("{name}T"),
                );
                below = self.place_layer(
                    &below,
                    &picture,
                    None,
                    (layer.effects.blend, stack.covered, keep),
                    (frames, size, rate),
                    &name,
                );
                continue;
            }
            let Some(place) = placement(video, layer.effects, (fx, clock.as_ref()), output, size, flags) else {
                continue;
            };
            let tail = if masks.is_some() { "" } else { place.finish.as_str() };
            let prepare = |clock: Option<&Clock>| {
                placement(video, layer.effects, (fx, clock), output, size, flags)
                    .map_or_else(String::new, |p| p.prepare)
            };
            let mut picture = match layer.timing {
                Some(timing) => self.paced_video(
                    plan,
                    (source, video),
                    &timing,
                    (read.src_in.0, frames, layer.fx),
                    read.fade,
                    (&prepare, true, tail),
                    &name,
                ),
                None => {
                    let input = self.open(plan, source, video.index, seek, read.src_out.0 + late, false);
                    let part = layer_part(&input, &name, &[read], seek, rate, &place.prepare, true, tail);
                    self.statements.extend(part.statements);
                    part.outputs[0].clone()
                }
            };
            if let Some(masks) = masks {
                let cut = (read.src_in.0, frames);
                picture = self.mask_layer(plan, &picture, masks, &place.raster, layer.timing, cut, &name);
                picture = self.then(&picture, &place.finish, &format!("{name}t"));
            }
            // 다른 트랙을 읽는 효과는 출력 크기의 그림에 건다.
            let mut center = Some(place.center);
            if Self::look(plan, layer.fx).iter().any(|f| f.track().is_some()) {
                let (canvas, placed) = (format!("{name}Tc"), format!("{name}Tp"));
                self.statements.push(transparent(&canvas, frames, size, rate));
                self.statements.push(format!(
                    "[{canvas}][{picture}]overlay=x={}-overlay_w/2:y={}-overlay_h/2:format=yuv444,format=yuva444p[{placed}]",
                    place.center.0, place.center.1
                ));
                let scale = layer_scale(plan, layer.asset, layer.effects, size);
                picture = self.read_effects(
                    &reading,
                    &mut reads,
                    layer.fx,
                    placed,
                    scale,
                    (0, 0),
                    &format!("{name}T"),
                );
                center = None;
            }
            below = self.place_layer(
                &below,
                &picture,
                center,
                (layer.effects.blend, stack.covered, keep),
                (frames, size, rate),
                &name,
            );
        }
        self.share_reads(reads);
        if clear && !plan.transparent && !alone {
            // 혼합 모드 때문에 투명한 바탕에 그린 것을 검정 위에 놓는다.
            let (bg, flat) = (format!("{prefix}bg"), format!("{prefix}flat"));
            self.statements.push(black(&bg, frames, size, rate));
            self.statements.push(format!("[{bg}][{below}]overlay=x=0:y=0[{flat}]"));
            below = flat;
        }
        below
    }

    /// 조정 레이어의 그림(FilmCraft `adjustment_tests`): 아래 층들을 합성한 그림 `below`(`frames`장, 첫 장이 원본
    /// 프레임 `first`)에 클립의 효과를 걸고 페이드·동작·불투명도·마스크를 더한 출력 크기의 투명한 화면(보통 투명도).
    /// 효과는 시퀀스 크기에서 계산한다(미리 보기 크기와 상관없이 같은 결과). 동작은 효과를 건 그림을 옮기고 키운다.
    /// `look`은 (모션·불투명도, 키프레임, 속도, 효과 목록) 번호다.
    #[allow(clippy::too_many_arguments)]
    fn adjusted(
        &mut self,
        plan: &RenderPlan,
        below: &str,
        asset: AssetId,
        (first, frames): (i64, i64),
        look: (Effects, Option<usize>, Option<Timing>, Option<usize>),
        fade: Option<Fade>,
        masks: Option<&[katarina_core::mask::Mask]>,
        size: (u32, u32),
        flags: &str,
        prefix: &str,
    ) -> String {
        let rate = plan.output.frame_rate;
        let output = (plan.output.width, plan.output.height);
        let (effects, animation, timing, index) = look;
        let name = format!("{prefix}j");
        let clock = timing
            .is_none()
            .then(|| plain_clock(plan, index, first, frames))
            .flatten();
        // 에코와 분석하는 효과는 클립의 장들을 읽는데 조정 레이어에는 그 장이 없다(FilmCraft도 그대로 둔다).
        let look: Vec<Fx> = Self::look(plan, index)
            .iter()
            .filter(|f| {
                use katarina_core::FxKind::*;
                !matches!(f.kind, Echo | WarpStabilizer | AutoReframe | AutoAlign)
            })
            .cloned()
            .collect();
        let chain = crate::fx::video_chain(&look, output, flags, clock.as_ref());
        let mut filters: Vec<String> = Vec::new();
        if !chain.is_empty() {
            if size != output {
                filters.push(format!("scale={}:{}:flags={flags}", output.0, output.1));
            }
            // 합성한 그림을 같은 색 행렬로 RGB로 바꿨다 되돌린다(효과가 바꾸지 않은 곳은 그대로다).
            filters.push(format!(
                "scale=iw:ih:in_color_matrix=bt601:in_range=tv:flags={flags},{}",
                crate::fx::WORKING
            ));
            // 아래 그림의 시각은 0부터다. 효과의 키프레임과 클립 시간으로 움직이는 효과의 격자는 조정 레이어의 원본
            // 시각을 보므로 그 시각을 매겼다가 0부터로 되돌린다. 초로 적은 시각은 시간 단위로 나누면 조금 모자랄 수
            // 있어(0.333333333초 × 30 = 9.99…) 반올림한다(그냥 두면 FFmpeg가 버려 한 장 늦어진다).
            let nanos = rate.frame_to_units(first, 1_000_000_000);
            filters.push(format!(
                "setpts=round(PTS+{}.{:09}/TB)",
                nanos / 1_000_000_000,
                nanos % 1_000_000_000
            ));
            filters.push(chain);
            filters.push(format!("trim=end_frame={frames},setpts=PTS-STARTPTS"));
            filters.push(format!(
                "scale={}:{}:out_color_matrix=bt601:out_range=tv:flags={flags}",
                size.0, size.1
            ));
        }
        filters.push("format=yuva444p".into());
        // 페이드는 원본 시각으로 주므로(구간이 페이드 가운데서 시작할 수 있다) 그 시각을 매겼다가 되돌린다.
        if let Some(fade) = fade {
            let nanos = rate.frame_to_units(first, 1_000_000_000);
            filters.push(format!(
                "setpts=round(PTS+{}.{:09}/TB){},setpts=PTS-STARTPTS",
                nanos / 1_000_000_000,
                nanos % 1_000_000_000,
                video_fade(Some(fade), rate, true)
            ));
        }
        let mut picture = format!("{name}p");
        self.statements
            .push(format!("[{below}]{}[{picture}]", filters.join(",")));
        let Some(item) = plan.asset(asset).and_then(|a| a.info.video.clone()) else {
            return picture;
        };
        let cut = (first, frames);
        // 키프레임으로 모양이나 불투명도가 바뀌면 보통 층처럼 모서리를 옮긴다(마스크는 그 전에 곱한다).
        if let Some(animation) = animation
            .and_then(|i| plan.animations.get(i))
            .filter(|a| a.changes_picture())
        {
            let animated = animate::animated_layer(&item, &effects, animation, first, output, size, |scale, end| {
                format!("{scale}:flags={flags},{end}")
            });
            self.statements
                .push(format!("[{picture}]{}[{name}a]", animated.prepare));
            picture = format!("{name}a");
            if let Some(masks) = masks {
                picture = self.mask_layer(plan, &picture, masks, &animated.raster, timing, cut, &name);
            }
            picture = self.then(&picture, &animated.tail, &format!("{name}t"));
            if let Some(opacity) = &animated.opacity {
                picture = animate::fade_alpha(
                    &mut self.statements,
                    &picture,
                    opacity,
                    frames,
                    size,
                    rate,
                    &format!("{name}f"),
                );
            }
            return picture;
        }
        let base = Effects::default();
        let moved = !Effects {
            opacity: base.opacity,
            blend: base.blend,
            ..effects
        }
        .is_plain_picture();
        if moved {
            // 고정된 동작: 항목 크기의 그림으로 보고 보통 층처럼 잘라 키우고 돌려 제자리에 놓는다.
            let Some(place) = placement(&item, effects, (&[], None), output, size, flags) else {
                self.statements.push(format!("[{picture}]nullsink"));
                let clear = format!("{name}c");
                self.statements.push(transparent(&clear, frames, size, rate));
                return clear;
            };
            let resize = if (item.width, item.height) == size {
                String::new()
            } else {
                format!("scale={}:{}:flags={flags},", item.width, item.height)
            };
            self.statements
                .push(format!("[{picture}]{resize}{}[{name}a]", place.prepare));
            picture = format!("{name}a");
            if let Some(masks) = masks {
                picture = self.mask_layer(plan, &picture, masks, &place.raster, timing, cut, &name);
            }
            picture = self.then(&picture, &place.finish, &format!("{name}t"));
            let (canvas, out) = (format!("{name}c"), format!("{name}s"));
            self.statements.push(transparent(&canvas, frames, size, rate));
            self.statements.push(format!(
                "[{canvas}][{picture}]overlay=x={}-overlay_w/2:y={}-overlay_h/2:format=yuv444[{out}]",
                place.center.0, place.center.1
            ));
            return out;
        }
        if effects.opacity < 1000 {
            let opacity = format!(",lutyuv=a=val*{}", f64::from(effects.opacity.max(0)) / 1000.0);
            picture = self.then(&picture, &opacity, &format!("{name}q"));
        }
        if let Some(masks) = masks {
            let raster = crate::mask::Raster {
                size,
                scale: (
                    f64::from(size.0) / f64::from(item.width.max(1)),
                    f64::from(size.1) / f64::from(item.height.max(1)),
                ),
                offset: (0.0, 0.0),
            };
            picture = self.mask_layer(plan, &picture, masks, &raster, timing, cut, &name);
        }
        picture
    }

    /// 섞는 층 한쪽의 그림(곱한 투명도, 전환 시작부터 `mix_frames`장 자리): 보통 클립은 [`Self::layer_frames`],
    /// 조정 레이어(`below`가 있다)는 이 구간(`cut`: 전환 시작부터 건너뛸 장 수와 장 수)의 아래 그림에 효과를 건 것을
    /// 전환 시작까지 앞을 채워서. `start`는 전환 시작의 원본 프레임이다.
    #[allow(clippy::too_many_arguments)]
    fn mix_side(
        &mut self,
        plan: &RenderPlan,
        below: Option<&str>,
        (asset, start, mix_frames): (AssetId, i64, i64),
        (skip, frames): (i64, i64),
        look: (Effects, Option<usize>, Option<Timing>, Option<usize>),
        masks: Option<&[katarina_core::mask::Mask]>,
        size: (u32, u32),
        flags: &str,
        prefix: &str,
    ) -> String {
        let Some(below) = below else {
            return self.layer_frames(plan, asset, start, mix_frames, look, masks, size, flags, prefix);
        };
        let picture = self.adjusted(
            plan,
            below,
            asset,
            (start + skip, frames),
            look,
            None,
            masks,
            size,
            flags,
            prefix,
        );
        let out = format!("{prefix}m");
        self.statements.push(format!(
            "[{picture}]tpad=start={skip}:start_mode=clone,premultiply=inplace=1[{out}]"
        ));
        out
    }

    /// 효과가 읽는 트랙 `track`의 그림 하나(구간 길이, 출력 크기, 그 트랙만 투명한 바탕에): 처음 읽을 때 그리고, 읽을
    /// 때마다 나눠 줄 라벨을 하나씩 더한다. 구간이 그 트랙을 모르면 `None`.
    fn track_picture(&mut self, read: &Read<'_>, reads: &mut Reads, track: usize) -> Option<String> {
        let k = match reads.0.iter().position(|(t, ..)| *t == track) {
            Some(k) => k,
            None => {
                let &(_, alone) = read.stack.tracks.iter().find(|(t, _)| *t == track)?;
                let name = format!("{}r{track}", read.prefix);
                let picture = match alone.and_then(|i| read.plan.stacks.get(i)) {
                    Some(stack) => self.video_stack(
                        read.plan,
                        read.segment,
                        stack,
                        read.size,
                        read.flags,
                        &format!("{name}_"),
                        true,
                    ),
                    None => {
                        let (frames, rate) = (read.segment.frames(), read.plan.output.frame_rate);
                        self.statements.push(transparent(&name, frames, read.size, rate));
                        name
                    }
                };
                reads.0.push((track, picture, Vec::new()));
                reads.0.len() - 1
            }
        };
        let uses = &mut reads.0[k].2;
        let out = format!("{}r{track}u{}", read.prefix, uses.len());
        uses.push(out.clone());
        Some(out)
    }

    /// 읽은 트랙의 그림을 읽는 곳마다 나눈다(구간의 층을 다 그린 뒤).
    fn share_reads(&mut self, reads: Reads) {
        for (_, picture, uses) in reads.0 {
            let outs: String = uses.iter().map(|u| format!("[{u}]")).collect();
            self.statements.push(format!("[{picture}]split={}{outs}", uses.len()));
        }
    }

    /// 효과 목록 `index`에서 다른 트랙을 읽는 효과들을 출력 크기의 층 그림 `picture`(곧은 투명도)에 차례로 건다. `pad`는
    /// 그림이 구간보다 (앞, 뒤로) 긴 장 수(섞는 층), `scale`은 층의 픽셀 하나가 출력에서 차지하는 크기다.
    #[allow(clippy::too_many_arguments)]
    fn read_effects(
        &mut self,
        read: &Read<'_>,
        reads: &mut Reads,
        index: Option<usize>,
        picture: String,
        scale: (f64, f64),
        pad: (i64, i64),
        name: &str,
    ) -> String {
        let mut picture = picture;
        for (k, fx) in Self::look(read.plan, index).iter().enumerate() {
            let Some(track) = fx.track() else { continue };
            let Some(mut matte) = self.track_picture(read, reads, track) else {
                continue;
            };
            if pad != (0, 0) {
                let padded = format!("{name}q{k}");
                self.statements.push(format!(
                    "[{matte}]tpad=start={}:stop={}:start_mode=clone:stop_mode=clone[{padded}]",
                    pad.0, pad.1
                ));
                matte = padded;
            }
            let out = format!("{name}x{k}");
            self.statements
                .push(crate::fx::on_track(fx, &picture, &matte, &out, scale));
            picture = out;
        }
        picture
    }

    /// 섞는 층 한쪽의 그림(곱한 투명도, 출력 크기)에 그쪽 클립(효과 목록, 원본, 고정 효과)의 다른 트랙을 읽는 효과를
    /// 건다.
    fn read_on_side(
        &mut self,
        read: &Read<'_>,
        reads: &mut Reads,
        (index, asset, effects): (Option<usize>, AssetId, Effects),
        picture: String,
        pad: (i64, i64),
        name: &str,
    ) -> String {
        if !Self::look(read.plan, index).iter().any(|f| f.track().is_some()) {
            return picture;
        }
        let straight = format!("{name}s");
        self.statements.push(format!(
            "[{picture}]setparams=alpha_mode=premultiplied,unpremultiply=inplace=1[{straight}]"
        ));
        let scale = layer_scale(read.plan, asset, effects, read.size);
        let done = self.read_effects(read, reads, index, straight, scale, pad, name);
        let out = format!("{name}P");
        self.statements.push(format!("[{done}]premultiply=inplace=1[{out}]"));
        out
    }

    /// 층 그림 `picture`를 `below` 위에 얹고 결과 라벨을 돌려준다. `center`가 있으면 그림의 가운데가 그 자리에
    /// 놓이고(고정 효과), 없으면 그림이 출력 크기의 화면이다(키프레임). `look`은 (혼합 모드, 아래가 어디서나
    /// 불투명한지, 보통 `overlay`에 붙일 옵션), `canvas`는 (장 수, 출력 크기, 프레임 레이트)다. 보통이 아닌 모드는
    /// 층을 출력 크기의 투명한 화면에 놓고 [`crate::blend::composite`]로 섞는다.
    fn place_layer(
        &mut self,
        below: &str,
        picture: &str,
        center: Option<(f64, f64)>,
        look: (katarina_core::Blend, bool, &str),
        canvas: (i64, (u32, u32), FrameRate),
        name: &str,
    ) -> String {
        let (mode, opaque, keep) = look;
        let (frames, size, rate) = canvas;
        let out = format!("{name}o");
        let at = center.map_or_else(
            || "x=0:y=0".to_string(),
            |(x, y)| format!("x={x}-overlay_w/2:y={y}-overlay_h/2"),
        );
        if mode.is_normal() {
            self.statements
                .push(format!("[{below}][{picture}]overlay={at}{keep}[{out}]"));
            return out;
        }
        let layer = if center.is_some() {
            let (clear, placed) = (format!("{name}c"), format!("{name}L"));
            self.statements.push(transparent(&clear, frames, size, rate));
            self.statements
                .push(format!("[{clear}][{picture}]overlay={at}:format=yuv444[{placed}]"));
            placed
        } else {
            picture.to_string()
        };
        if let Err(e) = crate::blend::prepare(mode, size) {
            log::warn!("could not write the blend mode tables: {e}");
        }
        self.statements.push(crate::blend::composite(
            mode,
            below,
            &layer,
            &out,
            &format!("{name}B"),
            opaque,
            size,
        ));
        out
    }

    /// 그림 `picture`(yuva444p)의 투명도에 불투명도의 마스크들을 곱한 라벨. 마스크 그림은 `raster`대로 그려 LUT
    /// 폴더에 둔다(키프레임이 없으면 한 장, 있으면 `cut`(첫 자리, 장 수)의 장마다). 자리는 구간이 세는 단위다:
    /// 원본을 1:1로 읽으면 원본 프레임, 아니면 클립 시간(`timing`).
    #[allow(clippy::too_many_arguments)]
    fn mask_layer(
        &mut self,
        plan: &RenderPlan,
        picture: &str,
        masks: &[katarina_core::mask::Mask],
        raster: &crate::mask::Raster,
        timing: Option<Timing>,
        cut: (i64, i64),
        name: &str,
    ) -> String {
        let rate = plan.output.frame_rate;
        let (first, frames) = cut;
        let (mask, out) = (format!("{name}kk"), format!("{name}kq"));
        let (source, shortest) = if masks.iter().any(katarina_core::mask::Mask::is_animated) {
            if let Err(e) = crate::mask::write_frames(masks, raster, rate, timing, first..first + frames.max(1)) {
                log::warn!("could not draw the mask frames: {e}");
            }
            (
                format!(
                    "movie=filename={}:f=image2:format_opts='start_number={first}\\:framerate={}/{}',\
                     format=yuva444p,setpts=N/FRAME_RATE/TB",
                    crate::mask::frame_pattern(masks, raster, rate, timing),
                    rate.num(),
                    rate.den()
                ),
                ":shortest=1",
            )
        } else {
            if let Err(e) = crate::hdr::prepare_masks([(masks, *raster)]) {
                log::warn!("could not draw the mask: {e}");
            }
            (
                format!(
                    "movie=filename={},format=yuva444p",
                    crate::mask::file_name(masks, raster)
                ),
                "",
            )
        };
        self.statements.push(format!("{source}[{mask}]"));
        self.statements
            .push(format!("[{picture}][{mask}]blend=c3_mode=multiply{shortest}[{out}]"));
        out
    }

    /// `picture`에 필터 `tail`(앞에 쉼표)을 붙인 라벨(비어 있으면 그대로).
    fn then(&mut self, picture: &str, tail: &str, out: &str) -> String {
        if tail.is_empty() {
            return picture.to_string();
        }
        self.statements.push(format!("[{picture}]null{tail}[{out}]"));
        out.to_string()
    }

    /// 겹쳐 그리는 층 하나를 원본의 `[start, start + frames)`(시퀀스 프레임 격자)만큼 읽어 자기 자리에
    /// 놓은 `size` 크기의 투명한 화면(곱한 투명도)으로 만든다. `look`은 고정 효과와 키프레임, `masks`는 불투명도의
    /// 마스크다. 0보다 앞은 첫 프레임을, 원본 끝 뒤는 마지막 프레임을 되풀이한다.
    #[allow(clippy::too_many_arguments)]
    fn layer_frames(
        &mut self,
        plan: &RenderPlan,
        asset: AssetId,
        start: i64,
        frames: i64,
        look: (Effects, Option<usize>, Option<Timing>, Option<usize>),
        masks: Option<&[katarina_core::mask::Mask]>,
        size: (u32, u32),
        flags: &str,
        prefix: &str,
    ) -> String {
        let rate = plan.output.frame_rate;
        let output = (plan.output.width, plan.output.height);
        let (effects, animation, timing, index) = look;
        let fx = Self::look(plan, index);
        let animation = animation
            .and_then(|i| plan.animations.get(i))
            .filter(|a| a.changes_picture());
        let canvas = format!("{prefix}c");
        let out = format!("{prefix}m");
        let first = start.max(0);
        let last = (start + frames).max(first + 1);
        // 원본을 1:1로 읽는 층의 클립 시계(속도가 바뀐 층은 읽는 조각마다 짓는다). 에코가 읽는 앞뒤 장도 읽는다.
        let (early, late) = Self::reach(plan, index, Some(first));
        let clock = timing
            .is_none()
            .then(|| plain_clock(plan, index, first - early, last - first + early + late))
            .flatten();
        let video = plan.asset(asset).and_then(|a| Some((a, a.info.video.as_ref()?)));
        let place = video.and_then(|(_, v)| placement(v, effects, (fx, clock.as_ref()), output, size, flags));
        let Some((source, video)) = video.filter(|_| animation.is_some() || place.is_some()) else {
            self.statements.push(transparent(&canvas, frames, size, rate));
            self.statements.push(format!("[{canvas}]null[{out}]"));
            return out;
        };
        let read = Segment {
            asset: Some(asset),
            src_in: SrcFrame(first),
            src_out: SrcFrame(last),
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
        let animated_with = |clock: Option<&Clock>| {
            animation.map(|a| {
                animate::animated_layer(video, &effects, a, first, output, size, |scale, end| {
                    convert(
                        video,
                        false,
                        (fx, clock),
                        "",
                        &format!("{scale}:flags={flags}"),
                        flags,
                        end,
                    )
                })
            })
        };
        let animated = animated_with(clock.as_ref());
        let prepare_with = |clock: Option<&Clock>| match animated_with(clock) {
            Some(a) => a.prepare,
            None => placement(video, effects, (fx, clock), output, size, flags).map_or_else(String::new, |p| p.prepare),
        };
        let (prepare, tail, raster) = match (&animated, &place) {
            (Some(a), _) => (a.prepare.as_str(), a.tail.as_str(), a.raster),
            (None, Some(p)) => (p.prepare.as_str(), p.finish.as_str(), p.raster),
            (None, None) => unreachable!("checked above"),
        };
        // 마스크는 돌리거나 모서리를 옮기기 전에 곱한다.
        let read_tail = if masks.is_some() { "" } else { tail };
        // 속도가 바뀐 클립은 클립 시간을 그대로 읽는다(원본 앞뒤도 같은 식으로 잇는다).
        let (mut picture, before) = match timing {
            Some(timing) => (
                self.paced_video(
                    plan,
                    (source, video),
                    &timing,
                    (start, frames, index),
                    None,
                    (&prepare_with, true, read_tail),
                    prefix,
                ),
                0,
            ),
            None => {
                let seek = video_seek(source, first - early, rate);
                let input = self.open(plan, source, video.index, seek, read.src_out.0 + late, false);
                let part = layer_part(&input, prefix, &[read], seek, rate, prepare, true, read_tail);
                self.statements.extend(part.statements);
                (part.outputs[0].clone(), frames - (last - first))
            }
        };
        if let Some(masks) = masks {
            let cut = if timing.is_some() {
                (start, frames)
            } else {
                (first, last - first)
            };
            picture = self.mask_layer(plan, &picture, masks, &raster, timing, cut, prefix);
            picture = self.then(&picture, tail, &format!("{prefix}t"));
        }
        if before > 0 {
            let padded = format!("{prefix}p");
            self.statements
                .push(format!("[{picture}]tpad=start={before}:start_mode=clone[{padded}]"));
            picture = padded;
        }
        match (animated, place) {
            // 키프레임이 있으면 이미 출력 크기의 화면이다.
            (Some(a), _) => {
                if let Some(opacity) = a.opacity {
                    let at_start = opacity.replace(&format!("(N+{first})"), &format!("(N+{start})"));
                    picture = animate::fade_alpha(
                        &mut self.statements,
                        &picture,
                        &at_start,
                        frames,
                        size,
                        rate,
                        &format!("{prefix}f"),
                    );
                }
                self.statements.push(format!("[{picture}]premultiply=inplace=1[{out}]"));
            }
            (None, Some(place)) => {
                self.statements.push(transparent(&canvas, frames, size, rate));
                self.statements.push(format!(
                    "[{canvas}][{picture}]overlay=x={}-overlay_w/2:y={}-overlay_h/2:format=yuv444,premultiply=inplace=1[{out}]",
                    place.center.0, place.center.1
                ));
            }
            (None, None) => unreachable!("checked above"),
        }
        out
    }

    /// 교차 디졸브 구간: 두 원본을 전환 시작부터 전환 길이만큼 읽어 `xfade`로 섞고 이 구간에
    /// 해당하는 장만 남긴다(구간이 전환 중간부터 시작할 수 있다). 출력 라벨을 돌려준다.
    fn video_mix(
        &mut self,
        plan: &RenderPlan,
        segment: &Segment,
        mix: Mix,
        size: (u32, u32),
        flags: &str,
        prefix: &str,
    ) -> String {
        let rate = plan.output.frame_rate;
        let a = self.clip_frames(
            plan,
            (segment.asset, segment.timing, segment.fx),
            mix.from.0,
            mix.frames,
            size,
            flags,
            &format!("{prefix}a"),
        );
        let b = self.clip_frames(
            plan,
            (Some(mix.asset), mix.incoming_timing, mix.incoming_fx),
            mix.to.0,
            mix.frames,
            size,
            flags,
            &format!("{prefix}b"),
        );
        let skip = mix.offset(segment);
        let out = format!("{prefix}x");
        self.statements.push(format!(
            "[{a}][{b}]xfade=transition=fade:duration={}us:offset=0,\
             trim=start_frame={skip}:end_frame={},setpts=PTS-STARTPTS[{out}]",
            rate.frame_to_units(mix.frames, 1_000_000),
            skip + segment.frames(),
        ));
        out
    }

    /// 원본의 `[start, start + frames)`(시퀀스 프레임 격자)를 `size`로 읽는다. 0보다 앞은 첫
    /// 프레임을, 원본 끝 뒤는 마지막 프레임을 되풀이한다. 영상이 없으면 검은 화면이다.
    #[allow(clippy::too_many_arguments)]
    fn clip_frames(
        &mut self,
        plan: &RenderPlan,
        clip: (Option<AssetId>, Option<Timing>, Option<usize>),
        start: i64,
        frames: i64,
        size: (u32, u32),
        flags: &str,
        prefix: &str,
    ) -> String {
        let rate = plan.output.frame_rate;
        let (asset, timing, index) = clip;
        let fx = Self::look(plan, index);
        // 속도가 바뀐 클립은 클립 시간을 그대로 읽는다(앞뒤 여분도 같은 식으로 잇는다).
        if let Some(timing) = timing
            && let Some(source) = asset
                .and_then(|id| plan.asset(id))
                .and_then(|a| Some((a, a.info.video.as_ref()?)))
        {
            let prepare = |clock: Option<&Clock>| fit(source.1, size, flags, (fx, clock));
            return self.paced_video(
                plan,
                source,
                &timing,
                (start, frames, index),
                None,
                (&prepare, false, ""),
                prefix,
            );
        }
        let first = start.max(0);
        let last = (start + frames).max(first + 1);
        let piece = Segment {
            asset,
            src_in: SrcFrame(first),
            src_out: SrcFrame(last),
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
        let Some((source, video)) = video_source(plan, &piece) else {
            let label = format!("{prefix}k");
            self.statements.push(black(&label, frames, size, rate));
            return label;
        };
        // 에코가 읽는 앞뒤 장도 읽어 효과 뒤에 자른다.
        let (early, late) = Self::reach(plan, index, Some(first));
        let seek = video_seek(source, first - early, rate);
        let input = self.open(plan, source, video.index, seek, piece.src_out.0 + late, false);
        let clock = plain_clock(plan, index, first - early, last - first + early + late);
        let part = video_part(
            &input,
            prefix,
            &[piece],
            seek,
            rate,
            &fit(video, size, flags, (fx, clock.as_ref())),
        );
        self.statements.extend(part.statements);
        let label = part.outputs.last().expect("one piece").clone();
        let before = frames - (last - first);
        if before <= 0 {
            return label;
        }
        let padded = format!("{prefix}p");
        self.statements
            .push(format!("[{label}]tpad=start={before}:start_mode=clone[{padded}]"));
        padded
    }

    /// 크로스페이드 구간: 두 원본을 이 구간만큼 읽어 전환 시작 기준으로 나가는 쪽은 줄이고
    /// 들어오는 쪽은 키운 뒤(전환 종류의 곡선) 더한다. 출력 라벨을 돌려준다.
    fn audio_mix(&mut self, plan: &RenderPlan, segment: &Segment, mix: Mix, prefix: &str) -> String {
        let rate = plan.output.frame_rate;
        let output_rate = plan.sample_rate;
        let skip = mix.offset(segment);
        let begin = segment.seq_start.0 - skip;
        let sample = |frame: i64| rate.sample_at_frame(frame, output_rate);
        let shift = sample(segment.seq_start.0) - sample(begin);
        let total = sample(begin + mix.frames) - sample(begin);
        let mut sides = Vec::new();
        for (asset, start, kind, name, effects, animation, fx) in [
            (
                segment.asset,
                mix.from.0,
                "out",
                "a",
                segment.effects,
                segment.animation,
                segment.fx,
            ),
            (
                Some(mix.asset),
                mix.to.0,
                "in",
                "b",
                mix.incoming,
                mix.incoming_animation,
                mix.incoming_fx,
            ),
        ] {
            let label = format!("{prefix}{name}");
            let timing = if name == "a" {
                segment.timing
            } else {
                mix.incoming_timing
            };
            // 효과를 위해 앞당겨 읽는다: 나가는 클립은 같은 클립의 앞부분까지, 들어오는 클립은 전환의 처음까지(전환
            // 처음부터 들은 것과 같아야 한다).
            let lead = if name == "a" { segment.lead } else { skip };
            let pre = Self::preroll(plan, fx, lead);
            let early = Segment {
                src_in: SrcFrame(segment.src_in.0 - pre),
                seq_start: SeqFrame(segment.seq_start.0 - pre),
                ..*segment
            };
            let read = self.audio_frames(plan, (asset, timing), start + skip - pre, &early, &label);
            let faded = format!("{label}f");
            let ahead = shift - (sample(segment.seq_start.0) - sample(segment.seq_start.0 - pre));
            let keep = (
                shift,
                shift + segment.audio_span(rate, output_rate, output_rate).out_len,
            );
            self.statements.push(format!(
                "[{read}]asetpts=(N+{ahead})/SR/TB{}{}{},asetpts=PTS-STARTPTS[{faded}]",
                Self::sound(plan, fx, output_rate, ahead, keep),
                fade_filter(kind == "out", mix.curve, 0, total, output_rate),
                // 전환 시작부터의 시각(초)에 원본 프레임을 맞춘다.
                animate::sound(&effects, animation.and_then(|i| plan.animations.get(i)), rate, start)
            ));
            sides.push(faded);
        }
        let out = format!("{prefix}m");
        self.statements.push(format!(
            "[{}][{}]amix=inputs=2:duration=longest:normalize=0[{out}]",
            sides[0], sides[1]
        ));
        out
    }

    /// 원본의 `start`(시퀀스 프레임 격자)부터 `segment` 길이만큼의 소리를 출력 샘플 레이트
    /// 스테레오로 읽는다. 0보다 앞과 원본 끝 뒤는 무음이다. 소리가 없으면 무음이다.
    fn audio_frames(
        &mut self,
        plan: &RenderPlan,
        clip: (Option<AssetId>, Option<Timing>),
        start: i64,
        segment: &Segment,
        prefix: &str,
    ) -> String {
        let rate = plan.output.frame_rate;
        let output_rate = plan.sample_rate;
        let len = segment.frames();
        let (asset, timing) = clip;
        // 속도가 바뀐 클립은 클립 시간을 그대로 읽는다(페이드·볼륨은 섞을 때 붙인다).
        if let Some(timing) = timing
            && let Some(source) = asset
                .and_then(|id| plan.asset(id))
                .and_then(|a| Some((a, a.info.audio.as_ref()?)))
        {
            let out_len = segment.audio_span(rate, output_rate, output_rate).out_len;
            return self.paced_audio(
                plan,
                source,
                &timing,
                (start, len, 0),
                out_len,
                (None, &Effects::default(), None, None),
                prefix,
            );
        }
        let samples = |from: i64, frames: i64| {
            rate.sample_at_frame(from + frames, output_rate) - rate.sample_at_frame(from, output_rate)
        };
        let stream = asset
            .and_then(|id| plan.asset(id))
            .and_then(|a| Some((a, a.info.audio.as_ref()?)));
        let silent = (-start).clamp(0, len);
        let Some((source, stream)) = stream.filter(|_| silent < len) else {
            let label = format!("{prefix}q");
            self.statements
                .push(silence(&label, samples(segment.seq_start.0, len), output_rate));
            return label;
        };
        let piece = Segment {
            asset,
            src_in: SrcFrame(start + silent),
            src_out: SrcFrame(start + len),
            seq_start: SeqFrame(segment.seq_start.0 + silent),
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
        let seek = InputSeek::with_audio_preroll(piece.src_in.0, rate);
        let input = self.open(plan, source, stream.index, seek, piece.src_out.0, true);
        let part = audio_part(
            &input,
            prefix,
            &[piece.audio_span(rate, stream.sample_rate, output_rate)],
            &[],
            stream.sample_rate,
            output_rate,
            &channel_map(stream.channels, picked(source)),
        );
        self.statements.extend(part.statements);
        let label = part.outputs.last().expect("one piece").clone();
        if silent == 0 {
            return label;
        }
        let quiet = format!("{prefix}q");
        self.statements
            .push(silence(&quiet, samples(segment.seq_start.0, silent), output_rate));
        let joined = format!("{prefix}j");
        self.statements.push(join(&[quiet, label], true, "anull", &joined));
        joined
    }
}

/// 한 입력에서 `spans`의 샘플을 정확히 골라내는 오디오 필터. 원본의 채널을 먼저 스테레오로 고르고(`channels`,
/// [`channel_map`]의 필터), 조각마다 `output_rate`Hz로 바꾸고, 레이트가 다르면 변환한 뒤 출력 샘플 수에
/// 정확히 맞춘다. `fades`는 조각마다 자른 뒤 붙일 페이드 필터다(없으면 빈 문자열).
pub fn audio_part(
    input: &str,
    prefix: &str,
    spans: &[AudioSpan],
    fades: &[String],
    source_rate: u32,
    output_rate: u32,
    channels: &str,
) -> Part {
    let first = spans.iter().map(|s| s.src_start).min().unwrap_or(0);
    let head = format!("[{input}]{},apad", source_audio(source_rate, first, channels));
    let ranges: Vec<(i64, i64)> = spans.iter().map(|s| (s.src_start, s.src_start + s.src_len)).collect();
    let tails: Vec<String> = spans
        .iter()
        .map(|s| {
            let convert = if source_rate == output_rate {
                String::new()
            } else {
                format!(",aresample={output_rate},apad,atrim=end_sample={}", s.out_len)
            };
            format!("{convert},{STEREO}")
        })
        .collect();
    cut(head, prefix, "a", "asplit", "atrim", "asetpts", &ranges, fades, &tails)
}

/// 원본의 소리를 `first`번 샘플부터 그대로 내는 필터(뒤에 `channels`). 첫 샘플보다 앞선 프리롤은 버리고, 소리가 늦게
/// 시작하면 무음으로 채운다. 뒤에서 샘플 번호로 자르므로 원본의 레이트를 적어 둔다: 비워 두면 FFmpeg가 출력
/// 레이트로의 변환을 여기로 당겨 와, 44.1 kHz 원본을 48 kHz로 내보낼 때 끝이 잘린다.
fn source_audio(rate: u32, first: i64, channels: &str) -> String {
    format!("aresample={rate}:async=1:first_pts={first}{channels}")
}

/// 섞기 전에 모든 소리 조각을 맞추는 형식.
const STEREO: &str = "aformat=sample_fmts=fltp:channel_layouts=stereo";

/// 원본의 채널을 스테레오 트랙의 왼쪽·오른쪽으로 고르는 필터(앞에 쉼표, FilmCraft
/// `crates/render/src/audio.rs`의 `raw_channels`). 효과·페이드·볼륨보다 앞에 둔다(FilmCraft와 같은 순서).
///
/// - 모노: 두 쪽에 그대로 낸다(듀얼 모노, 크기 그대로). `aformat`에 맡기면 양쪽이 −3dB가 된다.
/// - 6채널(5.1): BS.775로 접는다. `Lo = L + 0.7071·C + 0.7071·Ls`, LFE는 버리고 정규화하지 않는다.
/// - 그 밖(3–5채널, 7채널 이상): 0·1번 채널만 쓴다(나머지를 섞지 않는다).
/// - 스테레오: 그대로(필터 없음).
///
/// 클립이 원본 채널을 골랐으면(`pick`, FilmCraft `source_pair`·`source_51_fold`): 하나면 그 채널을 양쪽에, 둘–다섯이면
/// 앞의 둘을 왼쪽·오른쪽에, 여섯 이상이면 앞의 여섯(L, R, C, LFE, Ls, Rs)을 위와 같이 접는다. 원본에 없는 채널은
/// 0번이다.
fn channel_map(channels: u16, pick: &[u16]) -> String {
    let ok = |c: u16| if c < channels { c } else { 0 };
    let fold = |c: [u16; 6]| {
        format!(
            ",pan=stereo|c0=c{}+0.70711*c{}+0.70711*c{}|c1=c{}+0.70711*c{}+0.70711*c{}",
            c[0], c[2], c[4], c[1], c[2], c[5]
        )
    };
    match pick {
        [] => match channels {
            0 | 2 => String::new(),
            1 => ",pan=stereo|c0=c0|c1=c0".into(),
            6 => fold([0, 1, 2, 3, 4, 5]),
            _ => ",pan=stereo|c0=c0|c1=c1".into(),
        },
        [m] => format!(",pan=stereo|c0=c{0}|c1=c{0}", ok(*m)),
        [l, r] | [l, r, _] | [l, r, _, _] | [l, r, _, _, _] => {
            format!(",pan=stereo|c0=c{}|c1=c{}", ok(*l), ok(*r))
        }
        six => fold([ok(six[0]), ok(six[1]), ok(six[2]), ok(six[3]), ok(six[4]), ok(six[5])]),
    }
}

/// 계획의 원본이 고른 채널(없으면 비어 있다, [`katarina_core::PICKED_SOURCE`]).
fn picked(asset: &MediaAsset) -> &[u16] {
    asset
        .channel_map
        .as_ref()
        .and_then(|m| m.clips.first())
        .map_or(&[], Vec::as_slice)
}

#[allow(clippy::too_many_arguments)]
fn cut(
    head: String,
    prefix: &str,
    kind: &str,
    split: &str,
    trim: &str,
    setpts: &str,
    ranges: &[(i64, i64)],
    fades: &[String],
    tails: &[String],
) -> Part {
    let mut part = Part::default();
    let piece = |i: usize, (start, end): (i64, i64)| {
        let fade = fades.get(i).map_or("", String::as_str);
        let tail = tails.get(i).map_or("", String::as_str);
        (
            format!("{trim}=start_pts={start}:end_pts={end}{fade},{setpts}=PTS-STARTPTS{tail}"),
            format!("{prefix}{kind}t{i}"),
        )
    };
    if let [only] = ranges {
        let (filter, out) = piece(0, *only);
        part.statements.push(format!("{head},{filter}[{out}]"));
        part.outputs.push(out);
        return part;
    }
    let branches: Vec<String> = (0..ranges.len()).map(|i| format!("{prefix}{kind}{i}")).collect();
    let labels: String = branches.iter().map(|b| format!("[{b}]")).collect();
    part.statements.push(format!("{head},{split}={}{labels}", ranges.len()));
    for (i, range) in ranges.iter().enumerate() {
        let (filter, out) = piece(i, *range);
        part.statements.push(format!("[{}]{filter}[{out}]", branches[i]));
        part.outputs.push(out);
    }
    part
}

/// 라벨들을 순서대로 이어 붙이고 `tail` 필터를 거쳐 `[out]`으로 내보내는 문장.
pub fn join(labels: &[String], audio: bool, tail: &str, out: &str) -> String {
    let inputs: String = labels.iter().map(|l| format!("[{l}]")).collect();
    if labels.len() == 1 {
        return format!("{inputs}{tail}[{out}]");
    }
    let (v, a) = if audio { (0, 1) } else { (1, 0) };
    format!("{inputs}concat=n={}:v={v}:a={a},{tail}[{out}]", labels.len())
}

/// 연속으로 디코딩할 세그먼트끼리 묶는다. 묶음 하나가 FFmpeg 입력 하나다.
///
/// 같은 소스에서 앞으로만 진행하고 건너뛰는 간격이 `max_gap` 프레임 이하면
/// 같은 묶음에 넣는다(그 간격은 디코딩만 하고 버린다). 간격이 더 크면 새
/// 입력으로 탐색한다. 묶음이 `max_groups`보다 많으면 작은 간격부터 합친다.
pub fn group_segments(segments: &[Segment], max_gap: i64, max_groups: usize) -> Vec<Vec<Segment>> {
    // 경계 i는 segments[i - 1]과 segments[i] 사이. 합칠 수 없으면 None.
    // 간격 구간은 어느 쪽과도 합치지 않는다.
    // 섞는 구간과 겹쳐 그리는 구간은 입력이 여럿이라 어느 쪽과도 합치지 않는다.
    let gap = |i: usize| {
        let (prev, next) = (&segments[i - 1], &segments[i]);
        (prev.asset.is_some()
            && prev.asset == next.asset
            && next.src_in >= prev.src_out
            && prev.mix.is_none()
            && next.mix.is_none()
            && prev.stack.is_none()
            && next.stack.is_none()
            && prev.timing.is_none()
            && next.timing.is_none()
            && prev.remix.is_none()
            && next.remix.is_none()
            // 효과가 있는 구간은 디코딩한 그림 전체에 그 효과를 걸므로 혼자 읽는다.
            && prev.fx.is_none()
            && next.fx.is_none())
        .then(|| next.src_in.0 - prev.src_out.0)
    };
    let mut breaks: Vec<usize> = (1..segments.len())
        .filter(|&i| gap(i).is_none_or(|g| g > max_gap))
        .collect();
    while breaks.len() + 1 > max_groups.max(1) {
        let smallest = breaks
            .iter()
            .copied()
            .filter(|&i| gap(i).is_some())
            .min_by_key(|&i| gap(i));
        match smallest {
            Some(i) => breaks.retain(|&b| b != i),
            None => break,
        }
    }
    let mut groups = Vec::new();
    let mut start = 0;
    for end in breaks.into_iter().chain([segments.len()]) {
        if end > start {
            groups.push(segments[start..end].to_vec());
        }
        start = end;
    }
    groups
}

#[cfg(test)]
mod tests {
    use super::*;
    use katarina_core::{AssetId, SeqFrame, SrcFrame};

    #[test]
    fn only_known_colour_spaces_reach_the_filter_text() {
        assert_eq!(known_color_space("smpte170m"), "smpte170m");
        assert_eq!(known_color_space("bt2020nc"), "bt2020nc");
        for hostile in ["bt709,movie=/etc/passwd", "bt709[x];[x]null", "", "BT709"] {
            assert_eq!(known_color_space(hostile), "bt709", "{hostile}");
        }
    }

    #[test]
    fn long_graphs_go_to_ffmpeg_in_a_file() {
        let short = ["color=c=red[out]".to_string()];
        assert_eq!(
            filter_complex(&short),
            ["-filter_complex", "color=c=red[out]"].map(OsString::from)
        );
        // 키프레임이 많은 식: Windows 명령줄(32,767자)에 들어가지 않는다.
        let long = vec![format!("[0]rotate='{}'[out]", "if(lt(t,1),0,".repeat(3000))];
        let [flag, path] = filter_complex(&long);
        assert_eq!(flag, "-/filter_complex");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), long[0]);
        std::fs::remove_file(path).unwrap();
    }

    fn fps30() -> FrameRate {
        FrameRate::new(30, 1).unwrap()
    }

    fn ntsc() -> FrameRate {
        FrameRate::new(30000, 1001).unwrap()
    }

    /// 소스 범위들을 시퀀스에 빈틈 없이 놓은 세그먼트.
    fn segments(ranges: &[(i64, i64)]) -> Vec<Segment> {
        let mut at = 0;
        ranges
            .iter()
            .map(|&(a, b)| {
                let s = Segment {
                    asset: Some(AssetId(1)),
                    src_in: SrcFrame(a),
                    src_out: SrcFrame(b),
                    seq_start: SeqFrame(at),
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
                at += b - a;
                s
            })
            .collect()
    }

    fn args(seek: InputSeek) -> Vec<String> {
        seek.input_args(Path::new("/v/a b.mp4"))
            .into_iter()
            .map(|a| a.into_string().unwrap())
            .collect()
    }

    #[test]
    fn no_seek_at_the_start() {
        assert_eq!(
            args(InputSeek::before(0, fps30())),
            ["-protocol_whitelist", "file", "-i", "/v/a b.mp4"]
        );
        // 프리롤이 파일 앞을 넘어가면 처음부터 읽는다.
        assert_eq!(InputSeek::with_audio_preroll(3, fps30()), InputSeek::before(0, fps30()));
    }

    #[test]
    fn seek_lands_a_quarter_frame_early() {
        // 프레임 247은 8.233333초. 1/4 프레임 앞은 8.225초.
        assert_eq!(args(InputSeek::before(247, fps30()))[..2], ["-ss", "8.225000"]);
        // 30000/1001: (4×241−1)×1001/(4×30000) = 8.033025초.
        assert_eq!(args(InputSeek::before(241, ntsc()))[..2], ["-ss", "8.033025"]);
        // 1초 미만도 자릿수를 채운다.
        assert_eq!(args(InputSeek::before(1, fps30()))[..2], ["-ss", "0.025000"]);
    }

    #[test]
    fn audio_preroll_is_about_100ms() {
        assert_eq!(
            InputSeek::with_audio_preroll(247, fps30()),
            InputSeek::before(243, fps30())
        );
        assert_eq!(
            InputSeek::with_audio_preroll(247, FrameRate::new(60, 1).unwrap()),
            InputSeek::before(240, FrameRate::new(60, 1).unwrap())
        );
    }

    #[test]
    fn single_segment_video() {
        let part = video_part(
            "0:0",
            "g0",
            &segments(&[(247, 250)]),
            InputSeek::before(247, fps30()),
            fps30(),
            "",
        );
        assert_eq!(
            part.statements,
            [
                "[0:0]fps=fps=30/1:start_time=8.233333333:round=near,tpad=stop=-1:stop_mode=clone,\
              trim=start_pts=247:end_pts=250,setpts=PTS-STARTPTS[g0vt0]"
            ]
        );
        assert_eq!(part.outputs, ["g0vt0"]);
    }

    #[test]
    fn several_segments_share_one_decode() {
        let part = video_part(
            "0:0",
            "g0",
            &segments(&[(0, 120), (240, 360)]),
            InputSeek::before(0, ntsc()),
            ntsc(),
            "",
        );
        assert_eq!(
            part.statements,
            [
                "[0:0]fps=fps=30000/1001:start_time=0.000000000:round=near,tpad=stop=-1:stop_mode=clone,split=2[g0v0][g0v1]",
                "[g0v0]trim=start_pts=0:end_pts=120,setpts=PTS-STARTPTS[g0vt0]",
                "[g0v1]trim=start_pts=240:end_pts=360,setpts=PTS-STARTPTS[g0vt1]",
            ]
        );
        assert_eq!(part.outputs, ["g0vt0", "g0vt1"]);
    }

    #[test]
    fn audio_uses_sample_positions() {
        let segs = segments(&[(100, 121), (241, 300)]);
        let spans: Vec<AudioSpan> = segs.iter().map(|s| s.audio_span(ntsc(), 48_000, 48_000)).collect();
        let part = audio_part("0:1", "g0", &spans, &[], 48_000, 48_000, "");
        assert_eq!(
            part.statements,
            [
                "[0:1]aresample=48000:async=1:first_pts=160160,apad,asplit=2[g0a0][g0a1]",
                // 출력 경계 0 → 33634(21프레임) → 128128(80프레임). 소스 시작은 각각 반올림.
                "[g0a0]atrim=start_pts=160160:end_pts=193794,asetpts=PTS-STARTPTS,aformat=sample_fmts=fltp:channel_layouts=stereo[g0at0]",
                "[g0a1]atrim=start_pts=385986:end_pts=480480,asetpts=PTS-STARTPTS,aformat=sample_fmts=fltp:channel_layouts=stereo[g0at1]",
            ]
        );
        // 다른 레이트는 변환한 뒤 출력 샘플 수로 자른다.
        let spans: Vec<AudioSpan> = segs[..1]
            .iter()
            .map(|s| s.audio_span(fps30(), 44_100, 48_000))
            .collect();
        let part = audio_part("0:1", "g0", &spans, &[], 44_100, 48_000, "");
        assert_eq!(
            part.statements,
            [
                "[0:1]aresample=44100:async=1:first_pts=147000,apad,atrim=start_pts=147000:end_pts=177870,asetpts=PTS-STARTPTS,\
              aresample=48000,apad,atrim=end_sample=33600,aformat=sample_fmts=fltp:channel_layouts=stereo[g0at0]"
            ]
        );
    }

    #[test]
    fn source_channels_are_picked_before_anything_else() {
        let spans: Vec<AudioSpan> = segments(&[(0, 30)])
            .iter()
            .map(|s| s.audio_span(fps30(), 48_000, 48_000))
            .collect();
        let head = |channels| {
            audio_part("0:1", "g0", &spans, &[], 48_000, 48_000, &channel_map(channels, &[])).statements[0].clone()
        };
        // 모노는 두 쪽에 그대로(FilmCraft와 같이 −3dB로 나누지 않는다).
        assert!(head(1).starts_with("[0:1]aresample=48000:async=1:first_pts=0,pan=stereo|c0=c0|c1=c0,apad,"));
        // 5.1은 BS.775로 접는다(LFE는 버린다).
        assert!(head(6).contains(",pan=stereo|c0=c0+0.70711*c2+0.70711*c4|c1=c1+0.70711*c2+0.70711*c5,apad,"));
        // 4채널은 앞 두 채널만.
        assert!(head(4).contains(",pan=stereo|c0=c0|c1=c1,apad,"));
        assert!(!head(2).contains("pan="));
    }

    #[test]
    fn clips_play_the_source_channels_they_picked() {
        // 한 채널은 양쪽에, 없는 채널은 0번(FilmCraft `source_pair`).
        assert_eq!(channel_map(2, &[1]), ",pan=stereo|c0=c1|c1=c1");
        assert_eq!(channel_map(2, &[5]), ",pan=stereo|c0=c0|c1=c0");
        // 둘–다섯은 앞의 둘을 왼쪽·오른쪽에.
        assert_eq!(channel_map(4, &[3, 2, 1]), ",pan=stereo|c0=c3|c1=c2");
        assert_eq!(channel_map(2, &[1, 0]), ",pan=stereo|c0=c1|c1=c0");
        // 여섯 이상은 앞의 여섯을 5.1로 접는다.
        assert_eq!(
            channel_map(8, &[2, 3, 4, 5, 6, 7, 0]),
            ",pan=stereo|c0=c2+0.70711*c4+0.70711*c6|c1=c3+0.70711*c4+0.70711*c7"
        );
    }

    #[test]
    fn join_skips_concat_for_one_input() {
        assert_eq!(join(&["a".into()], false, "null", "v"), "[a]null[v]");
        assert_eq!(
            join(&["a".into(), "b".into()], false, "setpts=N", "v"),
            "[a][b]concat=n=2:v=1:a=0,setpts=N[v]"
        );
        assert_eq!(
            join(&["a".into(), "b".into()], true, "anull", "a"),
            "[a][b]concat=n=2:v=0:a=1,anull[a]"
        );
    }

    fn sizes(groups: &[Vec<Segment>]) -> Vec<usize> {
        groups.iter().map(Vec::len).collect()
    }

    #[test]
    fn grouping_follows_the_gap_limit() {
        // 간격: 10, 500, 20 프레임.
        let segs = segments(&[(0, 100), (110, 200), (700, 800), (820, 900)]);
        assert_eq!(sizes(&group_segments(&segs, 60, 8)), [2, 2]);
        assert_eq!(sizes(&group_segments(&segs, 5, 8)), [1, 1, 1, 1]);
        assert_eq!(sizes(&group_segments(&segs, 1000, 8)), [4]);
        assert!(group_segments(&[], 60, 8).is_empty());
        // 묶어도 순서와 내용은 그대로다.
        let flat: Vec<Segment> = group_segments(&segs, 60, 8).into_iter().flatten().collect();
        assert_eq!(flat, segs);
    }

    #[test]
    fn group_limit_merges_the_smallest_gaps_first() {
        let segs = segments(&[(0, 100), (110, 200), (700, 800), (820, 900)]);
        // 한도가 없으면 4묶음. 3묶음으로 줄이려면 가장 작은 간격(10)을 합친다.
        assert_eq!(sizes(&group_segments(&segs, 5, 3)), [2, 1, 1]);
        assert_eq!(sizes(&group_segments(&segs, 5, 2)), [2, 2]);
        assert_eq!(sizes(&group_segments(&segs, 5, 1)), [4]);
    }

    #[test]
    fn other_sources_gaps_and_backward_jumps_are_never_merged() {
        let mut segs = segments(&[(0, 100), (100, 200), (50, 80)]);
        segs[1].asset = Some(AssetId(2));
        assert_eq!(sizes(&group_segments(&segs, 1000, 1)), [1, 1, 1]);
        let mut gaps = segments(&[(0, 100), (0, 10), (110, 200)]);
        gaps[1].asset = None;
        assert_eq!(sizes(&group_segments(&gaps, 1000, 1)), [1, 1, 1]);
    }

    #[test]
    fn gaps_are_black_and_silent_for_exactly_their_length() {
        assert_eq!(
            black("k", 45, (1280, 720), ntsc()),
            "color=c=black:s=1280x720:r=30000/1001,trim=end_frame=45,setpts=PTS-STARTPTS,setsar=1[k]"
        );
        assert_eq!(
            silence("q", 72_072, 48_000),
            "anullsrc=r=48000:cl=stereo,atrim=end_sample=72072,aformat=sample_fmts=fltp:channel_layouts=stereo[q]"
        );
    }
}
