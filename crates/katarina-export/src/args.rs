//! [`RenderPlan`]을 FFmpeg 인자로 바꾼다. 프로세스를 실행하지 않는 순수 함수다.

use std::ffi::OsString;
use std::path::Path;

use katarina_core::{FrameRate, RenderPlan};
use katarina_media::graph::{GLOBAL_ARGS, Graph};

use crate::overlay::Overlay;

/// 컷 사이 간격이 이보다 짧으면 같은 입력에서 디코딩으로 건너뛴다(밀리초).
/// 더 길면 입력을 하나 더 열어 그 위치로 탐색한다.
const MAX_GAP_MS: i64 = 10_000;
/// 한 번에 여는 입력 수 상한. 입력마다 디코더가 뜨므로 제한한다.
const MAX_INPUTS: usize = 8;

/// H.264 프로파일.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Profile {
    Baseline,
    Main,
    High,
}

/// 비트 전송률 방식.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BitrateMode {
    /// 고정 비트 전송률.
    Cbr,
    /// 가변 비트 전송률, 한 번 인코딩.
    Vbr1,
    /// 가변 비트 전송률, 두 번 인코딩(첫 번째는 분석).
    Vbr2,
    /// 일정한 품질(CRF).
    Crf,
}

/// 프레임 크기가 시퀀스와 비율이 다를 때 맞추는 방법.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scaling {
    /// 전체가 보이게 줄이고 남는 곳은 검게.
    Fit,
    /// 빈 곳 없이 채우고 넘치는 곳은 자른다.
    Fill,
    /// 비율을 무시하고 늘린다.
    Stretch,
}

/// 인코딩 설정. 기본값은 FilmCraft의 기본 사전 설정 "소스와 일치 – 적응형 높은 비트 전송률"과
/// 같다: H.264 High, VBR 1패스, 픽셀당 0.2비트, AAC 320kbps 48kHz 스테레오.
#[derive(Clone, Debug, PartialEq)]
pub struct ExportSettings {
    /// 출력 크기. `None`이면 시퀀스(소스)와 같다. 짝수여야 한다.
    pub frame_size: Option<(u32, u32)>,
    /// 출력 프레임 레이트. `None`이면 시퀀스와 같다.
    pub frame_rate: Option<FrameRate>,
    pub scaling: Scaling,
    pub profile: Profile,
    /// H.264 레벨(예: "4.1"). `None`이면 자동.
    pub level: Option<String>,
    pub bitrate: BitrateMode,
    /// 목표 비트 전송률(Mbps). `None`이면 적응형(픽셀당 0.2비트).
    pub target_mbps: Option<f64>,
    /// 최대 비트 전송률(Mbps, VBR에서 목표를 정했을 때). `None`이면 목표의 1.5배.
    pub max_mbps: Option<f64>,
    /// CRF 방식의 품질(0~51, 낮을수록 고화질).
    pub crf: u8,
    /// 키프레임 간격(프레임). `None`이면 인코더가 정한다.
    pub keyframe_distance: Option<u32>,
    /// libx264 속도 사전 설정.
    pub preset: String,
    pub export_audio: bool,
    /// 출력 샘플 레이트. `None`이면 시퀀스와 같다.
    pub sample_rate: Option<u32>,
    /// 1(모노) 또는 2(스테레오).
    pub channels: u32,
    pub audio_bitrate_kbps: u32,
    /// 영상 위에 얹을 그림 흐름(번인할 자막). 시퀀스 크기에서 얹고, 출력 크기가 다르면 함께 바뀐다.
    pub overlay: Option<Overlay>,
}

impl Default for ExportSettings {
    fn default() -> Self {
        Self {
            frame_size: None,
            frame_rate: None,
            scaling: Scaling::Fit,
            profile: Profile::High,
            level: None,
            bitrate: BitrateMode::Vbr1,
            target_mbps: None,
            max_mbps: None,
            crf: 23,
            keyframe_distance: None,
            preset: "medium".to_string(),
            export_audio: true,
            sample_rate: Some(48_000),
            channels: 2,
            audio_bitrate_kbps: 320,
            overlay: None,
        }
    }
}

/// 적응형 비트 전송률의 픽셀당 비트.
const ADAPTIVE_BITS_PER_PIXEL: f64 = 0.2;

impl ExportSettings {
    /// 출력 크기와 프레임 레이트.
    pub fn output(&self, plan: &RenderPlan) -> ((u32, u32), FrameRate) {
        (
            self.frame_size.unwrap_or((plan.output.width, plan.output.height)),
            self.frame_rate.unwrap_or(plan.output.frame_rate),
        )
    }

    /// 영상 목표 비트 전송률(bps). CRF이면 `None`.
    pub fn video_bps(&self, plan: &RenderPlan) -> Option<f64> {
        if self.bitrate == BitrateMode::Crf {
            return None;
        }
        let ((w, h), rate) = self.output(plan);
        Some(self.target_mbps.map_or(
            ADAPTIVE_BITS_PER_PIXEL * f64::from(w) * f64::from(h) * rate.as_f64(),
            |m| m * 1e6,
        ))
    }

    /// 출력 샘플 레이트.
    pub fn audio_rate(&self, plan: &RenderPlan) -> u32 {
        self.sample_rate.unwrap_or(plan.sample_rate)
    }

    /// 예상 파일 크기(바이트). CRF이면 알 수 없다.
    pub fn estimated_bytes(&self, plan: &RenderPlan) -> Option<u64> {
        let video = self.video_bps(plan)?;
        let audio = if self.export_audio && plan.has_audio() {
            f64::from(self.audio_bitrate_kbps) * 1000.0
        } else {
            0.0
        };
        let seconds = plan.total_frames as f64 / plan.output.frame_rate.as_f64();
        Some(((video + audio) * seconds / 8.0) as u64)
    }

    /// 두 번 인코딩하는지.
    pub fn two_pass(&self) -> bool {
        self.bitrate == BitrateMode::Vbr2
    }

    /// 출력 프레임 수(진행률 계산용).
    pub fn output_frames(&self, plan: &RenderPlan) -> u64 {
        let (_, rate) = self.output(plan);
        let seconds = plan.total_frames as f64 / plan.output.frame_rate.as_f64();
        (seconds * rate.as_f64()).round().max(1.0) as u64
    }
}

/// 두 번 인코딩할 때의 몇 번째 인코딩인지.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pass {
    /// 한 번에 끝낸다.
    Only,
    /// 첫 번째: 분석만 하고 파일은 버린다.
    First,
    Second,
}

/// `plan`을 `output`에 H.264/AAC MP4로 쓰는 FFmpeg 인자.
///
/// 컷은 프레임·샘플 단위로 정확히 자르고 전체를 다시 인코딩한다. 키프레임에
/// 맞춰 컷 위치를 옮기지 않는다. 크기·프레임 레이트·샘플 레이트가 다른 원본은
/// 시퀀스 설정으로 맞추고, 간격은 검은 화면과 무음으로 채우고, 들리는 오디오 트랙은
/// 더해 섞는다. 진행률은 표준 출력으로 나온다.
pub fn build_args(plan: &RenderPlan, settings: &ExportSettings, output: &Path) -> Vec<OsString> {
    build_pass_args(plan, settings, output, Pass::Only, None)
}

/// 두 번 인코딩할 때 각 번째의 FFmpeg 인자. `pass_log`는 분석 기록 파일의 앞부분 경로다.
pub fn build_pass_args(
    plan: &RenderPlan,
    settings: &ExportSettings,
    output: &Path,
    pass: Pass,
    pass_log: Option<&Path>,
) -> Vec<OsString> {
    let rate = plan.output.frame_rate;
    let max_gap = rate.units_to_frame(MAX_GAP_MS, 1000);
    let size = (plan.output.width, plan.output.height);
    let ((out_w, out_h), out_rate) = settings.output(plan);
    // 시퀀스 크기·프레임으로 만들고(번인할 자막은 여기서 얹는다), 다르면 출력 크기와 프레임 레이트로
    // 바꾼다.
    let base = format!("settb=expr={}/{},setpts=N", rate.den(), rate.num());
    let mut finish = String::new();
    if (out_w, out_h) != size {
        finish.push(',');
        finish.push_str(&match settings.scaling {
            Scaling::Fit => format!(
                "scale={out_w}:{out_h}:force_original_aspect_ratio=decrease:force_divisible_by=2:flags=bicubic,pad={out_w}:{out_h}:(ow-iw)/2:(oh-ih)/2:black"
            ),
            Scaling::Fill => format!(
                "scale={out_w}:{out_h}:force_original_aspect_ratio=increase:flags=bicubic,crop={out_w}:{out_h}"
            ),
            Scaling::Stretch => format!("scale={out_w}:{out_h}:flags=bicubic"),
        });
        finish.push_str(",setsar=1");
    }
    if out_rate != rate {
        finish.push_str(&format!(",fps=fps={}/{}", out_rate.num(), out_rate.den()));
    }

    // 이어 붙인 뒤 타임스탬프를 프레임 번호·샘플 번호로 다시 매긴다.
    // 영상은 n번째 프레임이 정확히 n/fps초, 오디오는 n번째 샘플이 정확히 n/샘플레이트초가 된다.
    let mut graph = Graph::default();
    let overlay = settings.overlay.as_ref();
    let video_out = if overlay.is_none() { "v" } else { "vb" };
    let video_finish = if overlay.is_none() {
        format!("{base}{finish}")
    } else {
        base.clone()
    };
    graph.video(
        plan,
        &plan.segments,
        size,
        "bicubic",
        max_gap,
        MAX_INPUTS,
        &video_finish,
        video_out,
    );
    let audio = settings.export_audio
        && pass != Pass::First
        && graph.audio(
            plan,
            &plan.audio,
            max_gap,
            MAX_INPUTS,
            &format!("asettb=expr=1/{},asetpts=N", plan.sample_rate),
            "a",
        );
    if let Some(o) = overlay {
        // 그림 흐름은 영상·소리 입력이 모두 붙은 뒤의 입력이다. 끝나면 마지막(투명한) 그림이 남는다.
        // overlay는 영상이 끝난 뒤의 그림에도 프레임을 하나 더 내므로 영상 길이로 자르고, 두 입력의
        // 공통 시간 단위로 내보내므로 프레임 번호로 다시 매긴다.
        graph.statements.push(format!(
            "[vb][{}:v]overlay=x={}:y={}:eof_action=repeat,trim=end_frame={},{base}{finish}[v]",
            graph.input_count(),
            o.x,
            o.y,
            plan.total_frames,
        ));
    }

    let mut args: Vec<OsString> = GLOBAL_ARGS.iter().map(OsString::from).collect();
    // 출력 경로는 방금 이 작업이 새로 만든 임시 파일이므로 덮어써도 된다.
    args.push("-y".into());
    args.extend(graph.inputs);
    if let Some(o) = overlay {
        args.extend(["-f", "concat", "-safe", "0", "-i"].map(OsString::from));
        args.push(o.list.clone().into());
    }
    let text = |s: String| OsString::from(s);
    args.extend([
        "-filter_complex".into(),
        text(graph.statements.join(";")),
        "-map".into(),
        "[v]".into(),
    ]);
    if audio {
        args.extend(["-map", "[a]"].map(OsString::from));
    }
    args.extend(["-c:v", "libx264", "-preset"].map(OsString::from));
    args.push(text(settings.preset.clone()));
    args.extend([
        "-profile:v".into(),
        match settings.profile {
            Profile::Baseline => "baseline",
            Profile::Main => "main",
            Profile::High => "high",
        }
        .into(),
        "-pix_fmt".into(),
        "yuv420p".into(),
    ]);
    if let Some(level) = &settings.level {
        args.extend(["-level:v".into(), text(level.clone())]);
    }
    if let Some(distance) = settings.keyframe_distance {
        args.extend(["-g".into(), text(distance.max(1).to_string())]);
    }
    match (settings.bitrate, settings.video_bps(plan)) {
        (BitrateMode::Crf, _) | (_, None) => args.extend(["-crf".into(), text(settings.crf.to_string())]),
        (BitrateMode::Cbr, Some(bps)) => {
            let bps = format!("{}", bps.round() as u64);
            args.extend([
                "-b:v".into(),
                text(bps.clone()),
                "-minrate".into(),
                text(bps.clone()),
                "-maxrate".into(),
                text(bps.clone()),
                "-bufsize".into(),
                text(bps),
                "-x264-params".into(),
                "nal-hrd=cbr".into(),
            ]);
        }
        (BitrateMode::Vbr1 | BitrateMode::Vbr2, Some(bps)) => {
            args.extend(["-b:v".into(), text(format!("{}", bps.round() as u64))]);
            // 목표를 정했을 때만 최대를 둔다(적응형이면 인코더에 맡긴다).
            if settings.target_mbps.is_some() {
                let max = settings.max_mbps.map_or(bps * 1.5, |m| m * 1e6).max(bps);
                args.extend([
                    "-maxrate".into(),
                    text(format!("{}", max.round() as u64)),
                    "-bufsize".into(),
                    text(format!("{}", (2.0 * max).round() as u64)),
                ]);
            }
        }
    }
    if let (BitrateMode::Vbr2, Some(log)) = (settings.bitrate, pass_log) {
        let n = if pass == Pass::First { "1" } else { "2" };
        args.extend([
            "-pass".into(),
            n.into(),
            "-passlogfile".into(),
            log.as_os_str().to_owned(),
        ]);
    }
    args.extend([
        "-r".into(),
        text(format!("{}/{}", out_rate.num(), out_rate.den())),
        "-fps_mode".into(),
        "cfr".into(),
    ]);
    if pass == Pass::First {
        // 첫 번째 인코딩은 분석만 한다: 소리 없이, 파일 없이.
        args.extend(["-an", "-f", "null", "-progress", "pipe:1", "-nostats"].map(OsString::from));
        args.push(if cfg!(windows) { "NUL" } else { "/dev/null" }.into());
        return args;
    }
    if audio {
        args.extend([
            "-c:a".into(),
            "aac".into(),
            "-b:a".into(),
            text(format!("{}k", settings.audio_bitrate_kbps)),
            "-ar".into(),
            text(settings.audio_rate(plan).to_string()),
            "-ac".into(),
            text(settings.channels.clamp(1, 2).to_string()),
        ]);
    }
    args.extend(
        [
            "-movflags",
            "+faststart",
            "-progress",
            "pipe:1",
            "-nostats",
            "-f",
            "mp4",
        ]
        .map(OsString::from),
    );
    args.push(output.into());
    args
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use katarina_core::{
        AudioStreamInfo, ClipId, EditCommand, FrameRate, MediaInfo, Project, SeqFrame, VideoStreamInfo,
    };

    fn info(frames: i64, audio: bool) -> MediaInfo {
        MediaInfo {
            path: PathBuf::from("/영상 모음/내 영상 01.mp4"),
            frame_rate: FrameRate::new(30, 1).unwrap(),
            frame_count: frames,
            kind: katarina_core::MediaKind::Movie,
            video: Some(VideoStreamInfo {
                hdr: None,
                interlaced: false,
                pixel_aspect: None,
                index: 0,
                codec: "h264".into(),
                width: 1920,
                height: 1080,
                pix_fmt: "yuv420p".into(),
                color_space: None,
            }),
            audio: audio.then(|| AudioStreamInfo {
                index: 1,
                codec: "aac".into(),
                sample_rate: 48_000,
                channels: 2,
            }),
            notices: Vec::new(),
        }
    }

    /// `cuts`에서 나눈 뒤 `delete`번째 클립들을 지운 계획.
    fn plan(info: MediaInfo, cuts: &[i64], delete: &[usize]) -> RenderPlan {
        let mut project = Project::new();
        project.load_media(info);
        for cut in cuts {
            project.apply(EditCommand::AddEdit { at: SeqFrame(*cut) }).unwrap();
        }
        let ids: Vec<ClipId> = project.sequence().unwrap().video_tracks()[0]
            .clips()
            .iter()
            .map(|c| c.id)
            .collect();
        for index in delete {
            project
                .apply(EditCommand::RippleDelete {
                    clips: vec![ids[*index]],
                })
                .unwrap();
        }
        project.render_plan().unwrap()
    }

    fn strings(args: &[OsString]) -> Vec<String> {
        args.iter().map(|a| a.to_str().unwrap().to_string()).collect()
    }

    fn value_after<'a>(args: &'a [String], flag: &str) -> &'a str {
        &args[args
            .iter()
            .position(|a| a == flag)
            .unwrap_or_else(|| panic!("{flag} is present"))
            + 1]
    }

    #[test]
    fn spec_example_becomes_one_input_with_two_cuts() {
        // 12초 영상을 4초·8초에서 나누고 가운데를 지운다.
        let plan = plan(info(360, true), &[120, 240], &[1]);
        let args = strings(&build_args(
            &plan,
            &ExportSettings::default(),
            Path::new("/출력 폴더/결과 영상.mp4"),
        ));

        assert_eq!(
            args[..7],
            [
                "-hide_banner",
                "-loglevel",
                "error",
                "-nostdin",
                "-copyts",
                "-start_at_zero",
                "-y"
            ]
        );
        // 간격이 4초라 영상과 소리가 입력을 하나씩 연다. 경로는 공백·한글이 있어도 인자 하나로 그대로 간다.
        assert_eq!(args.iter().filter(|a| *a == "-i").count(), 2);
        assert_eq!(
            args[7..15],
            [
                "-protocol_whitelist",
                "file",
                "-i",
                "/영상 모음/내 영상 01.mp4",
                "-protocol_whitelist",
                "file",
                "-i",
                "/영상 모음/내 영상 01.mp4"
            ]
        );
        assert_eq!(
            value_after(&args, "-filter_complex").split(';').collect::<Vec<_>>(),
            [
                "[0:0]scale=1920:1080:force_original_aspect_ratio=decrease:force_divisible_by=2:flags=bicubic:in_color_matrix=bt709,pad=1920:1080:(ow-iw)/2:(oh-ih)/2:black,setsar=1,\
                 fps=fps=30/1:start_time=0.000000000:round=near,tpad=stop=-1:stop_mode=clone,split=2[v0v0][v0v1]",
                "[v0v0]trim=start_pts=0:end_pts=120,setpts=PTS-STARTPTS[v0vt0]",
                "[v0v1]trim=start_pts=240:end_pts=360,setpts=PTS-STARTPTS[v0vt1]",
                "[v0vt0][v0vt1]concat=n=2:v=1:a=0,settb=expr=1/30,setpts=N[v]",
                "[1:1]aresample=async=1:first_pts=0,apad,asplit=2[a0x0a0][a0x0a1]",
                "[a0x0a0]atrim=start_pts=0:end_pts=192000,asetpts=PTS-STARTPTS,aformat=sample_fmts=fltp:channel_layouts=stereo[a0x0at0]",
                "[a0x0a1]atrim=start_pts=384000:end_pts=576000,asetpts=PTS-STARTPTS,aformat=sample_fmts=fltp:channel_layouts=stereo[a0x0at1]",
                "[a0x0at0][a0x0at1]concat=n=2:v=0:a=1,anull[a0]",
                "[a0]asettb=expr=1/48000,asetpts=N[a]",
            ]
        );
        let tail = &args[args.iter().position(|a| a == "-map").unwrap()..];
        assert_eq!(
            tail,
            [
                "-map",
                "[v]",
                "-map",
                "[a]",
                "-c:v",
                "libx264",
                "-preset",
                "medium",
                "-profile:v",
                "high",
                "-pix_fmt",
                "yuv420p",
                "-b:v",
                "12441600",
                "-r",
                "30/1",
                "-fps_mode",
                "cfr",
                "-c:a",
                "aac",
                "-b:a",
                "320k",
                "-ar",
                "48000",
                "-ac",
                "2",
                "-movflags",
                "+faststart",
                "-progress",
                "pipe:1",
                "-nostats",
                "-f",
                "mp4",
                "/출력 폴더/결과 영상.mp4",
            ]
        );
    }

    #[test]
    fn video_only_source_has_no_audio_options() {
        let plan = plan(info(90, false), &[], &[]);
        let args = strings(&build_args(&plan, &ExportSettings::default(), Path::new("/out.mp4")));
        assert_eq!(
            value_after(&args, "-filter_complex"),
            "[0:0]scale=1920:1080:force_original_aspect_ratio=decrease:force_divisible_by=2:flags=bicubic:in_color_matrix=bt709,pad=1920:1080:(ow-iw)/2:(oh-ih)/2:black,setsar=1,\
             fps=fps=30/1:start_time=0.000000000:round=near,tpad=stop=-1:stop_mode=clone,\
             trim=start_pts=0:end_pts=90,setpts=PTS-STARTPTS[v0vt0];[v0vt0]settb=expr=1/30,setpts=N[v]"
        );
        assert_eq!(args.iter().filter(|a| *a == "-i").count(), 1);
        assert!(!args.iter().any(|a| a == "[a]" || a == "-c:a" || a == "-b:a"));
    }

    #[test]
    fn distant_cuts_open_another_input_and_seek() {
        // 20초 길이에서 0.5~18초를 지운다. 간격 17.5초 > 10초라 두 번째 구간은 새 입력으로 탐색한다.
        let plan = plan(info(600, true), &[15, 540], &[1]);
        let args = strings(&build_args(&plan, &ExportSettings::default(), Path::new("/out.mp4")));
        // 영상 입력 둘, 소리 입력 둘.
        assert_eq!(args.iter().filter(|a| *a == "-i").count(), 4);
        // 둘째 영상 입력은 프레임 540의 1/4프레임 앞에서, 둘째 소리 입력은 오디오
        // 프리롤(4프레임)만큼 더 앞에서 시작한다.
        let seeks: Vec<&str> = args
            .iter()
            .enumerate()
            .filter(|(_, a)| *a == "-ss")
            .map(|(i, _)| args[i + 1].as_str())
            .collect();
        assert_eq!(seeks, ["17.991666", "17.858333"]);
        let graph = value_after(&args, "-filter_complex");
        assert!(
            graph.contains("setsar=1,fps=fps=30/1:start_time=18.000000000:round=near"),
            "{graph}"
        );
        assert!(graph.contains("trim=start_pts=540:end_pts=600"), "{graph}");
        assert!(
            graph.contains("[3:1]aresample=async=1:first_pts=864000,apad,atrim=start_pts=864000:end_pts=960000"),
            "{graph}"
        );
        assert!(graph.contains("[v0vt0][v1vt0]concat=n=2:v=1:a=0"), "{graph}");
        assert!(graph.contains("[a0x0at0][a0x1at0]concat=n=2:v=0:a=1"), "{graph}");
    }

    #[test]
    fn inputs_are_capped() {
        // 20개 구간이 각각 12초씩 떨어져 있어도 입력은 영상·소리 각각 8개를 넘지 않는다.
        let frames = 20 * 390;
        let cuts: Vec<i64> = (0..20)
            .flat_map(|k| [k * 390 + 30, (k + 1) * 390])
            .filter(|c| *c < frames)
            .collect();
        let delete: Vec<usize> = (0..20).map(|k| 2 * k + 1).collect();
        let plan = plan(info(frames, true), &cuts, &delete);
        assert_eq!(plan.segments.len(), 20);
        let args = strings(&build_args(&plan, &ExportSettings::default(), Path::new("/out.mp4")));
        assert_eq!(args.iter().filter(|a| *a == "-i").count(), 16);
        // 그래도 모든 구간이 순서대로 들어간다.
        let graph = value_after(&args, "-filter_complex");
        assert_eq!(graph.matches("trim=start_pts=").count(), 40);
        assert!(graph.contains("concat=n=20:v=1:a=0"), "{graph}");
    }

    #[test]
    fn settings_are_applied() {
        let plan = plan(info(90, true), &[], &[]);
        // FilmCraft 기본값: High, VBR 1패스, 픽셀당 0.2비트(1920×1080×30 → 12.4Mbps), AAC 320k 48kHz 스테레오.
        let args = strings(&build_args(&plan, &ExportSettings::default(), Path::new("/out.mp4")));
        assert_eq!(value_after(&args, "-profile:v"), "high");
        assert_eq!(value_after(&args, "-b:v"), "12441600");
        assert!(!args.iter().any(|a| a == "-maxrate" || a == "-crf"));
        assert_eq!(
            (
                value_after(&args, "-b:a"),
                value_after(&args, "-ar"),
                value_after(&args, "-ac")
            ),
            ("320k", "48000", "2")
        );

        // CRF, 정한 크기·프레임 레이트, 모노, 키프레임 간격, 레벨.
        let settings = ExportSettings {
            bitrate: BitrateMode::Crf,
            crf: 20,
            preset: "veryfast".into(),
            frame_size: Some((640, 480)),
            frame_rate: Some(FrameRate::new(25, 1).unwrap()),
            scaling: Scaling::Fill,
            keyframe_distance: Some(48),
            level: Some("4.1".into()),
            profile: Profile::Main,
            channels: 1,
            audio_bitrate_kbps: 128,
            ..ExportSettings::default()
        };
        let args = strings(&build_args(&plan, &settings, Path::new("/out.mp4")));
        assert_eq!(
            (
                value_after(&args, "-crf"),
                value_after(&args, "-preset"),
                value_after(&args, "-b:a"),
                value_after(&args, "-ac"),
                value_after(&args, "-g"),
                value_after(&args, "-level:v"),
                value_after(&args, "-profile:v"),
                value_after(&args, "-r"),
            ),
            ("20", "veryfast", "128k", "1", "48", "4.1", "main", "25/1")
        );
        let graph = value_after(&args, "-filter_complex");
        assert!(
            graph.contains("crop=640:480") && graph.contains("fps=fps=25/1"),
            "{graph}"
        );
        assert_eq!(settings.estimated_bytes(&plan), None, "CRF has no target size");

        // CBR은 목표로 최소·최대를 고정하고, 목표를 정한 VBR은 최대를 1.5배로 둔다.
        let cbr = ExportSettings {
            bitrate: BitrateMode::Cbr,
            target_mbps: Some(8.0),
            ..ExportSettings::default()
        };
        let args = strings(&build_args(&plan, &cbr, Path::new("/out.mp4")));
        assert_eq!(
            (value_after(&args, "-minrate"), value_after(&args, "-maxrate")),
            ("8000000", "8000000")
        );
        let vbr = ExportSettings {
            target_mbps: Some(8.0),
            ..ExportSettings::default()
        };
        let args = strings(&build_args(&plan, &vbr, Path::new("/out.mp4")));
        assert_eq!(value_after(&args, "-maxrate"), "12000000");
        // 3초, 8Mbps + 320kbps → 약 3.1MB.
        assert_eq!(vbr.estimated_bytes(&plan), Some(3_120_000));

        // 소리를 내보내지 않으면 소리 입력도 열지 않는다.
        let silent = ExportSettings {
            export_audio: false,
            ..ExportSettings::default()
        };
        let args = strings(&build_args(&plan, &silent, Path::new("/out.mp4")));
        assert!(!args.iter().any(|a| a == "-c:a"));
        assert_eq!(args.iter().filter(|a| *a == "-i").count(), 1);

        // 두 번 인코딩: 첫 번째는 분석 기록만 남기고 소리 없이 버린다.
        let two = ExportSettings {
            bitrate: BitrateMode::Vbr2,
            ..ExportSettings::default()
        };
        let log = Path::new("/tmp/x.partial-pass");
        let first = strings(&build_pass_args(
            &plan,
            &two,
            Path::new("/out.mp4"),
            Pass::First,
            Some(log),
        ));
        assert_eq!(value_after(&first, "-pass"), "1");
        assert_eq!(value_after(&first, "-f"), "null");
        assert!(!first.iter().any(|a| a == "-c:a"));
        let second = strings(&build_pass_args(
            &plan,
            &two,
            Path::new("/out.mp4"),
            Pass::Second,
            Some(log),
        ));
        assert_eq!(value_after(&second, "-pass"), "2");
        assert_eq!(value_after(&second, "-passlogfile"), "/tmp/x.partial-pass");
        assert_eq!(value_after(&second, "-c:a"), "aac");
    }
}
