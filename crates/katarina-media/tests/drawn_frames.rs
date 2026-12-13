//! 장마다 그려 두는 그림(글자 효과의 시간, 라이트 릭, 카운트다운 리더)을 미리 보기처럼 받아 가는 장 앞의 것만
//! 그려도(`preview_command`) 읽기 전에 다 그려 둔 것(`video_command`)과 같은 그림이 나오는지 실제 FFmpeg로 본다.

use std::collections::HashSet;
use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::process::{Command, Stdio};

use katarina_core::{
    EditCommand, FrameRate, Fx, FxKind, MediaInfo, PlaceTrack, Project, RenderPlan, SeqFrame, Synthetic, Tick,
};
use katarina_media::decode::{preview_command, read_frame, video_command};
use katarina_media::{FfmpegTools, probe};
use katarina_testkit as kit;

struct Fixture {
    dir: tempfile::TempDir,
    tools: FfmpegTools,
}

/// 그린 그림 파일들이 있는 폴더의 파일 이름들.
fn drawn_files() -> HashSet<String> {
    std::fs::read_dir(std::env::temp_dir().join("katarina-luts"))
        .map(|d| {
            d.flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default()
}

impl Fixture {
    fn new() -> Self {
        Self {
            dir: tempfile::tempdir().unwrap(),
            tools: kit::tools(),
        }
    }

    /// 회색 64×36, 30fps, 20초(600장).
    fn clip(&self) -> MediaInfo {
        let path = self.dir.path().join("grey.mov");
        let mut cmd = Command::new(&self.tools.ffmpeg);
        cmd.args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i"])
            .arg("color=c=gray:s=64x36:r=30:d=20")
            .args(["-c:v", "libx264", "-qp", "0", "-pix_fmt", "yuv444p"]);
        kit::run(cmd.arg(&path));
        probe(&self.tools, &path).unwrap()
    }

    /// 계획의 `from`부터 끝까지를 미리 보기처럼 읽은 장들과, 명령을 지을 때 새로 그린 그림 수.
    fn previewed(&self, plan: &RenderPlan, from: i64, size: (u32, u32)) -> (Vec<Vec<u8>>, usize) {
        let group = plan.tail_from(SeqFrame(from));
        assert_eq!(group.len(), 1);
        let before = drawn_files();
        let (mut command, mut drawn) = preview_command(&self.tools, plan, &group, size).unwrap();
        let first = drawn_files().difference(&before).count();
        let mut child = command.stderr(Stdio::null()).spawn().unwrap();
        let mut out = child.stdout.take().unwrap();
        let mut frames = Vec::new();
        for n in 0..group[0].frames() {
            drawn.before(n).unwrap();
            let mut rgba = vec![0; (size.0 * size.1 * 4) as usize];
            if !read_frame(&mut out, &mut rgba).unwrap() {
                break;
            }
            frames.push(rgba);
        }
        drop(out);
        child.wait().unwrap();
        (frames, first)
    }

    /// 조금씩 그리며 읽은 장들이 다 그려 두고 읽은 장들과 같은지. 명령을 지을 때 새로 그린 그림 수를 돌려준다.
    fn same(&self, plan: &RenderPlan, from: i64, size: (u32, u32)) -> usize {
        let (frames, first) = self.previewed(plan, from, size);
        let group = plan.tail_from(SeqFrame(from));
        let whole = kit::run(&mut video_command(&self.tools, plan, &group, size).unwrap());
        let bytes = (size.0 * size.1 * 4) as usize;
        assert_eq!(
            (frames.len() as i64, whole.len()),
            (group[0].frames(), frames.len() * bytes)
        );
        for (n, frame) in frames.iter().enumerate() {
            assert!(frame[..] == whole[n * bytes..(n + 1) * bytes], "frame {n} from {from}");
        }
        first
    }
}

/// 클립 하나에 효과 `kind`(`changes`만 바꾼 것)를 건 계획.
fn with_effect(info: &MediaInfo, kind: FxKind, changes: &[(usize, i32)]) -> RenderPlan {
    let mut project = Project::new();
    project.load_media(info.clone());
    let clip = project.sequence().unwrap().video_tracks()[0].clips()[0].id;
    project
        .apply(EditCommand::ApplyFx {
            clips: vec![clip],
            kind,
        })
        .unwrap();
    let mut values = Fx::new(kind).values;
    for (i, v) in changes {
        values[*i] = *v;
    }
    project
        .apply(EditCommand::SetFx {
            clip,
            index: 0,
            values,
            reset: false,
            at: SeqFrame(0),
        })
        .unwrap();
    project.render_plan().unwrap()
}

/// `size` 크기의 시퀀스에 20초짜리 카운트다운 리더를 놓은 계획.
fn leader(size: (u32, u32)) -> RenderPlan {
    let rate = FrameRate::new(30, 1).unwrap();
    let mut project = Project::new();
    project
        .apply(EditCommand::NewSequence {
            name: "리더".into(),
            width: size.0,
            height: size.1,
            frame_rate: rate,
            sample_rate: 48_000,
        })
        .unwrap();
    project
        .apply(EditCommand::NewSynthetic {
            kind: Synthetic::CountingLeader,
            name: String::new(),
            size: None,
            duration: Some(rate.frame_to_tick(600)),
        })
        .unwrap();
    let item = project.synthetic_items().last().unwrap().id;
    let video = project.sequence().unwrap().video_tracks()[0].id;
    project
        .apply(EditCommand::Place {
            asset: item,
            source_in: Tick(0),
            frames: 600,
            at: SeqFrame(0),
            video: Some(PlaceTrack::Track(video)),
            audio: None,
            insert: false,
        })
        .unwrap();
    project.render_plan().unwrap()
}

#[test]
fn pictures_drawn_while_playing_match_the_ones_drawn_ahead() {
    let fx = Fixture::new();
    let clip = fx.clip();
    // 돌릴 때마다 다른 그림이어야 이미 그려 둔 파일을 읽지 않는다. 바꾸는 값은 기본값(크기 150, 시드 0)을 피한다:
    // 기본값과 같으면 바뀐 것이 없어 효과 설정이 거절된다.
    let seed = (RandomState::new().build_hasher().finish() >> 33) as i32;
    // 장이 작으면 받는 쪽 파이프에 여러 장이 쌓여 그만큼 더 그려 둔다. 미리 보기처럼 한두 장만 쌓이는 크기로 본다.
    let size = (256, 144);
    // 타임코드(필터가 읽는 그림): 처음에는 앞의 것만 그리고, 다 읽으면 같은 그림이다. 중간부터 읽어도 같다.
    let plan = with_effect(&clip, FxKind::Timecode, &[(2, 151 + seed % 200)]);
    let first = fx.same(&plan, 0, size);
    assert!((1..300).contains(&first), "{first}");
    fx.same(&plan, 250, size);
    // 라이트 릭(파일 번호가 클립 시간이라 중간부터 읽으면 그 번호부터다).
    let plan = with_effect(&clip, FxKind::LightLeaks, &[(6, 1 + seed % 10_000)]);
    let first = fx.same(&plan, 250, size);
    assert!((1..300).contains(&first), "{first}");
    fx.same(&plan, 0, size);
    // 카운트다운 리더(입력으로 읽는 그림).
    let size = (256 + 2 * (seed as u32 % 32), 144 + 2 * (seed as u32 / 32 % 16));
    fx.same(&leader(size), 0, size);
}
