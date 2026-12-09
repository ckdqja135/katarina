//! 글자 효과(단순 텍스트, 메타데이터 및 타임코드 번인, 클립 이름, 타임코드)를 실제 FFmpeg로 그려, FilmCraft의
//! 식(`draw_text`·`burn_text`의 자리와 상자, 이 파일에 옮겨 둔 것)으로 그린 그림과 픽셀을 견준다. 글자 모양은 두
//! 쪽 모두 글자 엔진으로 그린다. 상자의 덮임은 여기서 따로 센다.

use std::path::PathBuf;
use std::process::Command;
use std::sync::Mutex;

use katarina_core::grade::{linear_to_srgb, srgb_to_linear};
use katarina_core::{ClipId, Edge, EditCommand, Extra, FxKind, MediaInfo, Project, SeqFrame};
use katarina_media::decode::video_command;
use katarina_media::{FfmpegTools, probe};
use katarina_testkit as kit;
use katarina_text::draw::{self, Canvas, Content, LayerSpec};
use katarina_text::fonts;
use katarina_text::layout::{Align, ParagraphStyle, TextStyle};
use katarina_text::raster::Affine;

const W: usize = 320;
const H: usize = 180;

/// 효과가 그린 파일을 지우는 동안 다른 시험이 같은 파일을 읽지 않게 그리기를 하나씩 한다.
static RENDER: Mutex<()> = Mutex::new(());

struct Fixture {
    _dir: tempfile::TempDir,
    tools: FfmpegTools,
    info: MediaInfo,
}

impl Fixture {
    /// 색이 고르게 바뀌는 2초 클립(무손실).
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let tools = kit::tools();
        let out: PathBuf = dir.path().join("ramp.mov");
        kit::run(
            Command::new(&tools.ffmpeg)
                .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i"])
                .arg("color=c=black:s=320x180:r=30,format=rgb24,geq=r='40+X/2':g='60+Y':b='200-X/3',trim=duration=2")
                .args(["-c:v", "libx264", "-qp", "0", "-pix_fmt", "yuv444p"])
                .arg(&out),
        );
        let info = probe(&tools, &out).unwrap();
        Self { _dir: dir, tools, info }
    }

    /// 클립 하나를 놓은 프로젝트. `trim`이면 클립 앞을 그만큼 잘라 낸다(원본은 그만큼 뒤에서 읽는다).
    fn project(&self, trim: i64) -> (Project, ClipId) {
        let mut project = Project::new();
        project.load_media(self.info.clone());
        let clip = project.sequence().unwrap().video_tracks()[0].clips()[0].id;
        if trim > 0 {
            project
                .apply(EditCommand::Trim {
                    clip,
                    edge: Edge::In,
                    delta: trim,
                    ripple: true,
                    linked: true,
                })
                .unwrap();
        }
        (project, clip)
    }

    /// 프로젝트의 10번째 프레임 RGB(0–255).
    fn frame(&self, project: &Project) -> Vec<[f64; 3]> {
        self.frames(project, 1).remove(0)
    }

    /// 프로젝트의 10번째 프레임부터 `count`장을 한 번에 그린 RGB(0–255). 효과가 그린 파일은 그린 뒤 지운다.
    fn frames(&self, project: &Project, count: i64) -> Vec<Vec<[f64; 3]>> {
        let plan = project.render_plan().unwrap();
        let _lock = RENDER.lock().unwrap_or_else(|e| e.into_inner());
        let first = plan.frame_at(SeqFrame(10)).unwrap();
        let segment = katarina_core::Segment {
            src_out: katarina_core::SrcFrame(first.src_in.0 + count),
            ..first
        };
        let mut cmd = video_command(&self.tools, &plan, &[segment], (W as u32, H as u32)).unwrap();
        let files: Vec<PathBuf> = cmd
            .get_args()
            .flat_map(|a| {
                a.to_string_lossy()
                    .split("movie=filename=")
                    .skip(1)
                    .map(|s| s.split([',', ':', '[', ';']).next().unwrap().to_string())
                    .collect::<Vec<_>>()
            })
            .map(|name| cmd.get_current_dir().unwrap().join(name))
            .collect();
        let raw = kit::run(&mut cmd);
        for file in files {
            // 장마다 그린 그림(`이름%06d.qoi`)은 그 앞부분으로 시작하는 파일을 모두 지운다.
            let name = file.file_name().unwrap().to_string_lossy().into_owned();
            match name.split_once("%06d") {
                Some((prefix, _)) => {
                    for entry in std::fs::read_dir(file.parent().unwrap()).unwrap() {
                        let path = entry.unwrap().path();
                        if path.file_name().unwrap().to_string_lossy().starts_with(prefix) {
                            std::fs::remove_file(&path).unwrap();
                        }
                    }
                }
                None => std::fs::remove_file(&file).unwrap(),
            }
        }
        let pixels: Vec<[f64; 3]> = raw
            .as_chunks::<4>()
            .0
            .iter()
            .map(|p| [0, 1, 2].map(|i| f64::from(p[i])))
            .collect();
        assert_eq!(pixels.len(), W * H * count as usize);
        pixels.chunks(W * H).map(<[_]>::to_vec).collect()
    }
}

/// 클립에 효과 하나를 적용하고 매개변수(`changes`)와 글자(`texts`)를 바꾼다.
fn apply(project: &mut Project, clip: ClipId, kind: FxKind, changes: &[(usize, i32)], texts: &[(usize, &str)]) {
    project
        .apply(EditCommand::ApplyFx {
            clips: vec![clip],
            kind,
        })
        .unwrap();
    let mut values = katarina_core::Fx::new(kind).values;
    for (i, v) in changes {
        values[*i] = *v;
    }
    if values != katarina_core::Fx::new(kind).values {
        project
            .apply(EditCommand::SetFx {
                clip,
                index: 0,
                values,
                reset: false,
                at: SeqFrame(0),
            })
            .unwrap();
    }
    for (param, text) in texts {
        project
            .apply(EditCommand::SetFxExtra {
                clip,
                index: 0,
                param: *param,
                extra: Some(Extra::Text(text.to_string())),
            })
            .unwrap();
    }
}

/// FilmCraft가 글자를 놓는 방식(`TextLook`과 `burn_text`의 상자).
struct Look {
    text: String,
    family: &'static str,
    pos: (f32, f32),
    px: f32,
    align: Align,
    color: [f32; 3],
    backing: f32,
    burn: bool,
}

/// FilmCraft `draw_text`·`burn_text`: 바탕(곧은 sRGB 0–255)에 검은 상자를 칠하고 글자를 칠한다.
/// 선형 빛, 곱한 투명도로 계산한다.
fn expected(base: &[[f64; 3]], look: &Look) -> Vec<[f64; 3]> {
    let content = Content::Text {
        text: look.text.clone(),
        style: TextStyle {
            family: look.family.into(),
            style: "Regular".into(),
            size: look.px,
            ..Default::default()
        },
        para: ParagraphStyle {
            align: look.align,
            ..Default::default()
        },
        runs: Vec::new(),
    };
    let m = fonts::metrics(fonts::resolve(look.family, "Regular").face, look.px);
    let (bx, by) = (look.pos.0, look.pos.1 + m.cap_height / 2.0);
    let b = draw::bounds(&content);
    let pad = look.px * 0.25;
    let r = if look.burn {
        [
            bx + b[0] - pad,
            by - m.cap_height - pad,
            bx + b[2] + pad,
            by + m.descent * 0.6 + pad,
        ]
    } else {
        [bx + b[0] - pad, by + b[1] - pad, bx + b[2] + pad, by + b[3] + pad]
    };
    let mut text = Canvas::new(W, H);
    draw::draw(
        &mut text,
        &LayerSpec {
            content,
            look: draw::Look {
                fill: Some([look.color[0], look.color[1], look.color[2], 1.0]),
                ..Default::default()
            },
            transform: Affine::translate(bx, by.round()),
            opacity: 1.0,
        },
    );
    // FilmCraft의 채우기(`raster::fill`): 가로는 넓이, 세로는 한 픽셀에 다섯 줄의 표본.
    let across = |x: usize| ((x as f32 + 1.0).min(r[2]) - (x as f32).max(r[0])).max(0.0);
    let down = |y: usize| {
        (0..5)
            .filter(|k| (r[1]..r[3]).contains(&(y as f32 + (*k as f32 + 0.5) / 5.0)))
            .count() as f32
            / 5.0
    };
    base.iter()
        .enumerate()
        .map(|(i, px)| {
            let (x, y) = (i % W, i / W);
            let cover = look.backing * across(x) * down(y);
            let t = text.data[i];
            [0, 1, 2].map(|k| {
                let under = f64::from(srgb_to_linear((px[k] / 255.0) as f32)) * f64::from(1.0 - cover);
                let out = f64::from(t[k]) + under * f64::from(1.0 - t[3]);
                f64::from(linear_to_srgb(out.clamp(0.0, 1.0) as f32)) * 255.0
            })
        })
        .collect()
}

/// 두 그림의 가장 큰 차이와 평균 차이(코드).
fn differ(got: &[[f64; 3]], want: &[[f64; 3]]) -> (f64, f64) {
    let diffs: Vec<f64> = got
        .iter()
        .zip(want)
        .flat_map(|(g, w)| (0..3).map(move |k| (g[k] - w[k]).abs()))
        .collect();
    (
        diffs.iter().copied().fold(0.0, f64::max),
        diffs.iter().sum::<f64>() / diffs.len() as f64,
    )
}

fn assert_close(name: &str, got: &[[f64; 3]], want: &[[f64; 3]], worst: f64, mean: f64) {
    let (w, m) = differ(got, want);
    println!("{name}: worst {w:.2}, mean {m:.4}");
    assert!(
        w <= worst && m <= mean,
        "{name}: worst {w:.2} (≤ {worst}), mean {m:.4} (≤ {mean})"
    );
}

#[test]
fn simple_text_draws_text_over_a_box() {
    let fixture = Fixture::new();
    let (mut project, clip) = fixture.project(0);
    let base = fixture.frame(&project);
    // 왼쪽 정렬, (12 %, 40 %), 28px JetBrains Mono, 주황, 배경 50 %.
    apply(
        &mut project,
        clip,
        FxKind::SimpleText,
        &[(1, 1200), (2, 4000), (3, 28), (4, 1), (5, 0), (6, 0xFF_8020), (7, 500)],
        &[(0, "Katarina 글자")],
    );
    let got = fixture.frame(&project);
    let want = expected(
        &base,
        &Look {
            text: "Katarina 글자".into(),
            family: "JetBrains Mono",
            pos: (0.12 * W as f32, 0.40 * H as f32),
            px: 28.0,
            align: Align::Left,
            color: [1.0, 128.0 / 255.0, 32.0 / 255.0],
            backing: 0.5,
            burn: false,
        },
    );
    assert!(differ(&got, &base).0 > 100.0, "the text shows");
    // 글자 그림은 8비트 투명도로 담는다: 거의 불투명한 가장자리에서 바탕이 비치는 몫(0.2 % 아래)이 사라져, 어두운
    // 채널(주황의 파랑)이 sRGB의 가파른 곳에서 몇 코드 어긋난다.
    assert_close("simple text", &got, &want, 4.0, 0.1);
}

/// 번인 한 경우: 바꾼 매개변수, 글자 매개변수, 보일 글자, 자리, 정렬, 글꼴.
type Case<'a> = (
    &'a [(usize, i32)],
    &'a [(usize, &'a str)],
    &'a str,
    (f32, f32),
    Align,
    &'a str,
);

#[test]
fn burn_in_shows_the_sequence_and_media_time() {
    let fixture = Fixture::new();
    // 앞을 20프레임 잘라 낸 클립: 시퀀스 10번째 프레임에 원본 30번째 프레임이 보인다.
    let (project, clip) = fixture.project(20);
    let base = fixture.frame(&project);
    let px = 0.06 * H as f32;
    let m = px * 1.2;
    let cases: [Case<'_>; 4] = [
        // 기본: 시퀀스 타임코드, 아래 가운데.
        (
            &[],
            &[],
            "00:00:00:10",
            (W as f32 / 2.0, H as f32 - m),
            Align::Center,
            "JetBrains Mono",
        ),
        // 미디어 타임코드와 접두사, 위 왼쪽.
        (
            &[(0, 1), (4, 4)],
            &[(8, "SRC")],
            "SRC 00:00:01:00",
            (m, m),
            Align::Left,
            "JetBrains Mono",
        ),
        // 피트 + 프레임 35mm, 아래 오른쪽.
        (
            &[(1, 1), (4, 2)],
            &[],
            "0+10",
            (W as f32 - m, H as f32 - m),
            Align::Right,
            "JetBrains Mono",
        ),
        // 파일 이름, 사용자 정의 자리.
        (
            &[(0, 3), (4, 6), (2, 5000), (3, 3000)],
            &[],
            "ramp.mov",
            (W as f32 / 2.0, 0.3 * H as f32),
            Align::Center,
            "Inter",
        ),
    ];
    for (changes, texts, text, pos, align, family) in cases {
        let mut project = project.clone();
        apply(&mut project, clip, FxKind::MetadataBurnIn, changes, texts);
        let got = fixture.frame(&project);
        let want = expected(
            &base,
            &Look {
                text: text.into(),
                family,
                pos,
                px,
                align,
                color: [1.0; 3],
                backing: 0.6,
                burn: false,
            },
        );
        assert_close(text, &got, &want, 3.0, 0.05);
    }
}

#[test]
fn timecodes_change_every_frame() {
    let fixture = Fixture::new();
    let (mut project, clip) = fixture.project(0);
    let bases = fixture.frames(&project, 3);
    apply(&mut project, clip, FxKind::MetadataBurnIn, &[(0, 4)], &[]);
    let got = fixture.frames(&project, 3);
    let px = 0.06 * H as f32;
    for (k, (got, base)) in got.iter().zip(&bases).enumerate() {
        let count = (10 + k).to_string();
        let want = expected(
            base,
            &Look {
                text: count.clone(),
                family: "JetBrains Mono",
                pos: (W as f32 / 2.0, H as f32 - px * 1.2),
                px,
                align: Align::Center,
                color: [1.0; 3],
                backing: 0.6,
                burn: false,
            },
        );
        assert_close(&count, got, &want, 3.0, 0.05);
    }
}

#[test]
fn clip_name_and_timecode_burn_white_text_in_a_box() {
    let fixture = Fixture::new();
    let (project, clip) = fixture.project(0);
    let base = fixture.frame(&project);
    let px = 0.30 * H as f32 * 0.5;
    for (kind, changes, text, family, backing) in [
        (
            FxKind::ClipName,
            &[(0, 5000), (1, 3000), (2, 300)][..],
            "ramp.mov",
            "Inter",
            0.8,
        ),
        (
            FxKind::Timecode,
            &[(0, 5000), (1, 7000), (2, 300), (3, 500)][..],
            "00:00:00:10",
            "JetBrains Mono",
            0.4,
        ),
    ] {
        let mut project = project.clone();
        apply(&mut project, clip, kind, changes, &[]);
        let got = fixture.frame(&project);
        let pos = (
            0.5 * W as f32,
            if kind == FxKind::ClipName { 0.3 } else { 0.7 } * H as f32,
        );
        let want = expected(
            &base,
            &Look {
                text: text.into(),
                family,
                pos,
                px,
                align: Align::Center,
                color: [1.0; 3],
                backing,
                burn: true,
            },
        );
        assert_close(text, &got, &want, 3.0, 0.05);
    }
}
