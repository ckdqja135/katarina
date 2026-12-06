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
//!   변환한 뒤 출력 샘플 수에 정확히 맞춘다.
//! - **간격**: 영상은 검은 화면, 소리는 무음을 정확한 길이만큼 만든다.
//! - **트랙**: 들리는 오디오 트랙들을 정규화 없이 더한다(프리미어와 같다).
//!
//! # 페이드
//!
//! 페이드가 걸친 조각은 자른 뒤(타임스탬프를 0으로 되돌리기 전) 영상은 `fade`, 소리는
//! `afade`(`curve=qsin`, 일정 파워)를 거친다. 두 필터 모두 원본 쪽 타임스탬프로 계산하므로
//! 조각이 페이드 중간부터 시작해도(재생 위치에서 자른 조각) 같은 값이 나온다. 페이드 인은
//! `k/n`, 페이드 아웃은 `1 − k/n`(`k`는 페이드 안의 프레임·샘플 번호)이다.
//!
//! # 섞기(교차 디졸브·크로스페이드)
//!
//! 섞는 구간은 입력 둘로 따로 만든다. 영상은 두 원본을 전환 시작부터 전환 길이만큼 읽어
//! `xfade=transition=fade`로 섞고 구간에 해당하는 장만 남긴다. 소리는 두 원본을 구간만큼 읽어
//! 전환 시작 기준의 타임스탬프로 나가는 쪽은 `afade=t=out`, 들어오는 쪽은 `afade=t=in`(둘 다
//! `qsin`)을 건 뒤 더한다. 원본 앞은 첫 프레임·무음, 원본 끝 뒤는 마지막 프레임·무음이다.

use std::ffi::OsString;
use std::path::Path;

use katarina_core::{
    AssetId, AudioSpan, Fade, FrameRate, MediaAsset, MediaKind, Mix, RenderPlan, Segment, SeqFrame, SrcFrame,
    VideoStreamInfo,
};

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
}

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
    let fades: Vec<String> = segments.iter().map(|s| video_fade(s.fade, rate)).collect();
    cut(head, prefix, "v", "split", "trim", "setpts", &ranges, &fades, &[])
}

/// 영상 조각의 페이드 필터(앞에 쉼표). 원본 쪽 시각으로 시작과 길이를 준다.
fn video_fade(fade: Option<Fade>, rate: FrameRate) -> String {
    let Some(fade) = fade else { return String::new() };
    let micros = |frames: i64| rate.frame_to_units(frames, 1_000_000);
    format!(
        ",fade=t={}:st={}us:d={}us",
        if fade.out { "out" } else { "in" },
        micros(fade.start.0),
        micros(fade.frames),
    )
}

/// 소리 조각의 페이드 필터(앞에 쉼표). 원본 쪽 샘플 번호로 시작과 길이를 준다.
fn audio_fade(fade: Option<Fade>, rate: FrameRate, source_rate: u32) -> String {
    let Some(fade) = fade else { return String::new() };
    let start = rate.sample_at_frame(fade.start.0, source_rate);
    let end = rate.sample_at_frame(fade.start.0 + fade.frames, source_rate);
    format!(
        ",afade=t={}:ss={start}:ns={}:curve=qsin",
        if fade.out { "out" } else { "in" },
        end - start,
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
pub fn fit(video: &VideoStreamInfo, size: (u32, u32), flags: &str) -> String {
    let (w, h) = size;
    let mut before = String::new();
    if has_alpha(&video.pix_fmt) {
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
    let scale = format!("scale={w}:{h}:force_original_aspect_ratio=decrease:force_divisible_by=2:flags={flags}");
    let pad = format!("pad={w}:{h}:(ow-iw)/2:(oh-ih)/2:black,setsar=1");
    if let Some(hdr) = video.hdr {
        return format!(
            "{before}{scale}:in_color_matrix=bt2020:out_range=pc,format=gbrp16le,\
             lut3d=file={}:interp=tetrahedral,\
             scale=out_color_matrix=bt709:out_range=tv:flags={flags},format=yuv420p10le,\
             setparams=range=tv:color_primaries=bt709:color_trc=bt709:colorspace=bt709,{pad}",
            crate::hdr::lut_name(hdr)
        );
    }
    let matrix = match video.color_space {
        Some(_) => "",
        None if video.height.min(video.width) >= 720 => ":in_color_matrix=bt709",
        None => ":in_color_matrix=bt601",
    };
    format!("{before}{scale}{matrix},{pad}")
}

/// 투명도가 있는 픽셀 형식인지(팔레트는 투명색이 있을 수 있어 포함한다).
fn has_alpha(pix_fmt: &str) -> bool {
    ["yuva", "gbrap", "rgba", "bgra", "argb", "abgr", "ya8", "ya16"]
        .iter()
        .any(|prefix| pix_fmt.starts_with(prefix))
        || pix_fmt == "pal8"
}

/// 영상 구간을 읽을 원본과 그 영상 스트림. 간격이거나 영상이 없는 원본(소리 파일)이면 `None`.
pub fn video_source<'a>(plan: &'a RenderPlan, segment: &Segment) -> Option<(&'a MediaAsset, &'a VideoStreamInfo)> {
    let asset = plan.asset(segment.asset?)?;
    Some((asset, asset.info.video.as_ref()?))
}

/// 원본의 `first` 프레임부터 읽기 위한 탐색. 사진은 한 장뿐이라 언제나 처음부터 읽고
/// 프레임 격자가 그 한 장을 되풀이한다.
pub fn video_seek(asset: &MediaAsset, first: i64, rate: FrameRate) -> InputSeek {
    match asset.info.kind {
        MediaKind::Still => InputSeek::before(0, rate),
        _ => InputSeek::before(first, rate),
    }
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
        let rate = plan.output.frame_rate;
        let mut labels = Vec::new();
        for (g, group) in group_segments(segments, max_gap, max_inputs).iter().enumerate() {
            let prefix = format!("{out}{g}");
            // 섞는 구간은 언제나 혼자 한 묶음이다.
            if let Some(mix) = group[0].mix {
                labels.push(self.video_mix(plan, &group[0], mix, size, flags, &prefix));
                continue;
            }
            let Some((asset, video)) = video_source(plan, &group[0]) else {
                let label = format!("{prefix}k");
                self.statements
                    .push(black(&label, group.iter().map(Segment::frames).sum(), size, rate));
                labels.push(label);
                continue;
            };
            let seek = video_seek(asset, group[0].src_in.0, rate);
            let input = self.add_input(seek.input_args(&asset.info.path));
            let part = video_part(
                &format!("{input}:{}", video.index),
                &prefix,
                group,
                seek,
                rate,
                &fit(video, size, flags),
            );
            self.statements.extend(part.statements);
            labels.extend(part.outputs);
        }
        self.statements.push(join(&labels, false, tail, out));
    }

    /// 들리는 트랙들(트랙마다 간격 포함 구간)을 `plan.sample_rate`Hz 스테레오로 만들어 더하고
    /// `tail`을 거쳐 `[out]`으로 낸다. 트랙이 없으면 아무것도 하지 않고 `false`.
    pub fn audio(
        &mut self,
        plan: &RenderPlan,
        lanes: &[Vec<Segment>],
        max_gap: i64,
        max_inputs: usize,
        tail: &str,
        out: &str,
    ) -> bool {
        let rate = plan.output.frame_rate;
        let output_rate = plan.sample_rate;
        let mut tracks = Vec::new();
        for (t, lane) in lanes.iter().enumerate() {
            let mut labels = Vec::new();
            for (g, group) in group_segments(lane, max_gap, max_inputs).iter().enumerate() {
                let prefix = format!("{out}{t}x{g}");
                if let Some(mix) = group[0].mix {
                    labels.push(self.audio_mix(plan, &group[0], mix, &prefix));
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
                let seek = InputSeek::with_audio_preroll(group[0].src_in.0, rate);
                let input = self.add_input(seek.input_args(&asset.info.path));
                let spans: Vec<AudioSpan> = group
                    .iter()
                    .map(|s| s.audio_span(rate, stream.sample_rate, output_rate))
                    .collect();
                let fades: Vec<String> = group
                    .iter()
                    .map(|s| audio_fade(s.fade, rate, stream.sample_rate))
                    .collect();
                let part = audio_part(
                    &format!("{input}:{}", stream.index),
                    &prefix,
                    &spans,
                    &fades,
                    stream.sample_rate,
                    output_rate,
                );
                self.statements.extend(part.statements);
                labels.extend(part.outputs);
            }
            let track = format!("{out}{t}");
            self.statements.push(join(&labels, true, "anull", &track));
            tracks.push(track);
        }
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
            segment.asset,
            mix.from.0,
            mix.frames,
            size,
            flags,
            &format!("{prefix}a"),
        );
        let b = self.clip_frames(
            plan,
            Some(mix.asset),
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
        asset: Option<AssetId>,
        start: i64,
        frames: i64,
        size: (u32, u32),
        flags: &str,
        prefix: &str,
    ) -> String {
        let rate = plan.output.frame_rate;
        let first = start.max(0);
        let last = (start + frames).max(first + 1);
        let piece = Segment {
            asset,
            src_in: SrcFrame(first),
            src_out: SrcFrame(last),
            seq_start: SeqFrame(0),
            fade: None,
            mix: None,
        };
        let Some((source, video)) = video_source(plan, &piece) else {
            let label = format!("{prefix}k");
            self.statements.push(black(&label, frames, size, rate));
            return label;
        };
        let seek = video_seek(source, first, rate);
        let input = self.add_input(seek.input_args(&source.info.path));
        let part = video_part(
            &format!("{input}:{}", video.index),
            prefix,
            &[piece],
            seek,
            rate,
            &fit(video, size, flags),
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
    /// 들어오는 쪽은 키운 뒤(일정 파워) 더한다. 출력 라벨을 돌려준다.
    fn audio_mix(&mut self, plan: &RenderPlan, segment: &Segment, mix: Mix, prefix: &str) -> String {
        let rate = plan.output.frame_rate;
        let output_rate = plan.sample_rate;
        let skip = mix.offset(segment);
        let begin = segment.seq_start.0 - skip;
        let sample = |frame: i64| rate.sample_at_frame(frame, output_rate);
        let shift = sample(segment.seq_start.0) - sample(begin);
        let total = sample(begin + mix.frames) - sample(begin);
        let mut sides = Vec::new();
        for (asset, start, kind, name) in [
            (segment.asset, mix.from.0, "out", "a"),
            (Some(mix.asset), mix.to.0, "in", "b"),
        ] {
            let label = format!("{prefix}{name}");
            let read = self.audio_frames(plan, asset, start + skip, segment, &label);
            let faded = format!("{label}f");
            self.statements.push(format!(
                "[{read}]asetpts=(N+{shift})/SR/TB,afade=t={kind}:ss=0:ns={total}:curve=qsin,\
                 asetpts=PTS-STARTPTS[{faded}]"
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
        asset: Option<AssetId>,
        start: i64,
        segment: &Segment,
        prefix: &str,
    ) -> String {
        let rate = plan.output.frame_rate;
        let output_rate = plan.sample_rate;
        let len = segment.frames();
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
        };
        let seek = InputSeek::with_audio_preroll(piece.src_in.0, rate);
        let input = self.add_input(seek.input_args(&source.info.path));
        let part = audio_part(
            &format!("{input}:{}", stream.index),
            prefix,
            &[piece.audio_span(rate, stream.sample_rate, output_rate)],
            &[],
            stream.sample_rate,
            output_rate,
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

/// 한 입력에서 `spans`의 샘플을 정확히 골라내는 오디오 필터. 조각마다 `output_rate`Hz
/// 스테레오로 바꾸고, 레이트가 다르면 변환한 뒤 출력 샘플 수에 정확히 맞춘다. `fades`는 조각마다
/// 자른 뒤 붙일 페이드 필터다(없으면 빈 문자열).
pub fn audio_part(
    input: &str,
    prefix: &str,
    spans: &[AudioSpan],
    fades: &[String],
    source_rate: u32,
    output_rate: u32,
) -> Part {
    // first_pts: 첫 샘플보다 앞선 프리롤은 버리고, 오디오가 늦게 시작하면 무음으로 채운다.
    let first = spans.first().map_or(0, |s| s.src_start);
    let head = format!("[{input}]aresample=async=1:first_pts={first},apad");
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

/// 섞기 전에 모든 소리 조각을 맞추는 형식.
const STEREO: &str = "aformat=sample_fmts=fltp:channel_layouts=stereo";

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
    // 섞는 구간은 입력이 둘이라 어느 쪽과도 합치지 않는다.
    let gap = |i: usize| {
        let (prev, next) = (&segments[i - 1], &segments[i]);
        (prev.asset.is_some()
            && prev.asset == next.asset
            && next.src_in >= prev.src_out
            && prev.mix.is_none()
            && next.mix.is_none())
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
        let part = audio_part("0:1", "g0", &spans, &[], 48_000, 48_000);
        assert_eq!(
            part.statements,
            [
                "[0:1]aresample=async=1:first_pts=160160,apad,asplit=2[g0a0][g0a1]",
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
        let part = audio_part("0:1", "g0", &spans, &[], 44_100, 48_000);
        assert_eq!(
            part.statements,
            [
                "[0:1]aresample=async=1:first_pts=147000,apad,atrim=start_pts=147000:end_pts=177870,asetpts=PTS-STARTPTS,\
              aresample=48000,apad,atrim=end_sample=33600,aformat=sample_fmts=fltp:channel_layouts=stereo[g0at0]"
            ]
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
