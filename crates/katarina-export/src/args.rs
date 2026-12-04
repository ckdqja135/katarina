//! [`RenderPlan`]을 FFmpeg 인자로 바꾼다. 프로세스를 실행하지 않는 순수 함수다.

use std::ffi::OsString;
use std::path::Path;

use katarina_core::RenderPlan;
use katarina_media::graph::{GLOBAL_ARGS, Graph};

/// 컷 사이 간격이 이보다 짧으면 같은 입력에서 디코딩으로 건너뛴다(밀리초).
/// 더 길면 입력을 하나 더 열어 그 위치로 탐색한다.
const MAX_GAP_MS: i64 = 10_000;
/// 한 번에 여는 입력 수 상한. 입력마다 디코더가 뜨므로 제한한다.
const MAX_INPUTS: usize = 8;

/// 인코딩 설정.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExportSettings {
    /// libx264 품질(낮을수록 고화질). 18은 눈으로 구분하기 어려운 수준이다.
    pub crf: u8,
    pub preset: String,
    pub audio_bitrate_kbps: u32,
}

impl Default for ExportSettings {
    fn default() -> Self {
        Self {
            crf: 18,
            preset: "medium".to_string(),
            audio_bitrate_kbps: 192,
        }
    }
}

/// `plan`을 `output`에 H.264/AAC MP4로 쓰는 FFmpeg 인자.
///
/// 컷은 프레임·샘플 단위로 정확히 자르고 전체를 다시 인코딩한다. 키프레임에
/// 맞춰 컷 위치를 옮기지 않는다. 크기·프레임 레이트·샘플 레이트가 다른 원본은
/// 시퀀스 설정으로 맞추고, 간격은 검은 화면과 무음으로 채우고, 들리는 오디오 트랙은
/// 더해 섞는다. 진행률은 표준 출력으로 나온다.
pub fn build_args(plan: &RenderPlan, settings: &ExportSettings, output: &Path) -> Vec<OsString> {
    let rate = plan.output.frame_rate;
    let max_gap = rate.units_to_frame(MAX_GAP_MS, 1000);
    let size = (plan.output.width, plan.output.height);

    // 이어 붙인 뒤 타임스탬프를 프레임 번호·샘플 번호로 다시 매긴다.
    // 영상은 n번째 프레임이 정확히 n/fps초, 오디오는 n번째 샘플이 정확히 n/샘플레이트초가 된다.
    let mut graph = Graph::default();
    graph.video(
        plan,
        &plan.segments,
        size,
        "bicubic",
        max_gap,
        MAX_INPUTS,
        &format!("settb=expr={}/{},setpts=N", rate.den(), rate.num()),
        "v",
    );
    let audio = graph.audio(
        plan,
        &plan.audio,
        max_gap,
        MAX_INPUTS,
        &format!("asettb=expr=1/{},asetpts=N", plan.sample_rate),
        "a",
    );

    let mut args: Vec<OsString> = GLOBAL_ARGS.iter().map(OsString::from).collect();
    // 출력 경로는 방금 이 작업이 새로 만든 임시 파일이므로 덮어써도 된다.
    args.push("-y".into());
    args.extend(graph.inputs);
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
        "-crf".into(),
        text(settings.crf.to_string()),
        "-pix_fmt".into(),
        "yuv420p".into(),
    ]);
    args.extend([
        "-r".into(),
        text(format!("{}/{}", rate.num(), rate.den())),
        "-fps_mode".into(),
        "cfr".into(),
    ]);
    if audio {
        args.extend([
            "-c:a".into(),
            "aac".into(),
            "-b:a".into(),
            text(format!("{}k", settings.audio_bitrate_kbps)),
            "-ar".into(),
            text(plan.sample_rate.to_string()),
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
                "-crf",
                "18",
                "-pix_fmt",
                "yuv420p",
                "-r",
                "30/1",
                "-fps_mode",
                "cfr",
                "-c:a",
                "aac",
                "-b:a",
                "192k",
                "-ar",
                "48000",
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
        let settings = ExportSettings {
            crf: 23,
            preset: "veryfast".into(),
            audio_bitrate_kbps: 128,
        };
        let args = strings(&build_args(&plan, &settings, Path::new("/out.mp4")));
        assert_eq!(
            (
                value_after(&args, "-crf"),
                value_after(&args, "-preset"),
                value_after(&args, "-b:a")
            ),
            ("23", "veryfast", "128k")
        );
    }
}
