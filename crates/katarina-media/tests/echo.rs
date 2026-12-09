//! 에코를 실제 FFmpeg로 그려 FilmCraft의 식(`crates/render/src/vfx/temporal.rs`)과 픽셀을 견준다. 원본은 장마다
//! 밝기가 다른 회색이라, 겹친 값으로 어느 장들을 읽었는지 알 수 있다.

use std::process::Command;

use katarina_core::grade::{linear_to_srgb, srgb_to_linear};
use katarina_core::{EditCommand, Fx, FxKind, MediaInfo, Project, RenderPlan, SeqFrame};
use katarina_media::decode::video_command;
use katarina_media::{FfmpegTools, probe};
use katarina_testkit as kit;

struct Fixture {
    _dir: tempfile::TempDir,
    tools: FfmpegTools,
    info: MediaInfo,
}

impl Fixture {
    /// 장 N의 밝기가 40 + 7·N인 회색 2초 클립(30fps, 무손실).
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let tools = kit::tools();
        let path = dir.path().join("ramp.mov");
        kit::run(
            Command::new(&tools.ffmpeg)
                .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i"])
                .arg("color=c=black:s=64x36:r=30:d=2,format=rgb24,geq=r='40+7*N':g='40+7*N':b='40+7*N'")
                .args(["-c:v", "libx264", "-qp", "0", "-pix_fmt", "yuv444p"])
                .arg(&path),
        );
        let info = probe(&tools, &path).unwrap();
        Self { _dir: dir, tools, info }
    }

    /// 클립에 효과 `kind`(`changes`만 바꾼 것)를 건 계획. `speed`는 1만분율 속도다.
    fn plan(&self, kind: Option<(FxKind, &[(usize, i32)])>, speed: u32) -> RenderPlan {
        self.project(kind, speed, None).render_plan().unwrap()
    }

    /// [`Self::plan`]의 프로젝트에서 클립의 비율(`scale`, 0.1%)도 바꾼 것: 화면을 다 가리지 않으면 겹쳐 그리는 층으로
    /// 그린다.
    fn project(&self, kind: Option<(FxKind, &[(usize, i32)])>, speed: u32, scale: Option<i32>) -> Project {
        let mut project = Project::new();
        project.load_media(self.info.clone());
        let clip = project.sequence().unwrap().video_tracks()[0].clips()[0].id;
        if let Some(scale) = scale {
            let effects = katarina_core::Effects {
                scale,
                ..project.sequence().unwrap().clip(clip).unwrap().1.effects
            };
            project
                .apply(EditCommand::SetEffects {
                    clip,
                    effects,
                    edit: katarina_core::EffectEdit::Motion,
                    at: SeqFrame(0),
                })
                .unwrap();
        }
        if speed != 10_000 {
            project
                .apply(EditCommand::SetSpeed {
                    clips: vec![clip],
                    speed,
                    reverse: false,
                    maintain_pitch: false,
                    ripple: true,
                    duration: None,
                })
                .unwrap();
        }
        if let Some((kind, changes)) = kind {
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
        }
        project
    }

    /// 계획의 `at` 한 장(그 자리부터 읽는다)의 가운데 픽셀 빨강(0–255).
    fn at(&self, plan: &RenderPlan, at: i64) -> f64 {
        let segment = plan.frame_at(SeqFrame(at)).unwrap();
        let raw = kit::run(&mut video_command(&self.tools, plan, &[segment], (64, 36)).unwrap());
        f64::from(raw[(18 * 64 + 32) * 4])
    }
}

fn dec(v: f64) -> f64 {
    f64::from(srgb_to_linear((v / 255.0) as f32))
}

fn enc(l: f64) -> f64 {
    255.0 * f64::from(linear_to_srgb(l.clamp(0.0, 1.0) as f32))
}

/// 에코 매개변수: 시간(1/1000초), 수, 시작 강도와 감쇠(1/100), 연산자.
fn echo(time: i32, count: i32, start: i32, decay: i32, operator: i32) -> [(usize, i32); 5] {
    [(0, time), (1, count), (2, start), (3, decay), (4, operator)]
}

#[test]
fn past_echoes_add_blend_and_take_the_maximum_in_linear_light() {
    // −0.033초는 30fps에서 한 장 앞(⌊−0.99⌋), 두 번째 에코는 두 장 앞이다. 10번째 장부터 읽어도 앞 장을 미리 읽는다.
    let fx = Fixture::new();
    let plain = fx.plan(None, 10_000);
    let v: Vec<f64> = (8..=10).map(|f| dec(fx.at(&plain, f))).collect();
    let (now, one, two) = (v[2], v[1], v[0]);
    let cases = [
        (0, enc(now + 0.5 * one + 0.25 * two)),
        (6, enc((now + 0.5 * one + 0.25 * two) / 1.75)),
        (1, enc(now.max(0.5 * one).max(0.25 * two))),
        // 최소(감쇠 1): 가장 어두운 두 장 앞.
        (2, enc(two)),
        // 앞에 합성: 지금 장 위에 반쯤 투명한 에코들을 차례로 얹는다(곱한 투명도의 OVER).
        (5, {
            let first = 0.5 * one + now * 0.5;
            enc(0.25 * two + first * 0.75)
        }),
    ];
    for (operator, want) in cases {
        let decay = if operator == 2 { 100 } else { 50 };
        let plan = fx.plan(Some((FxKind::Echo, &echo(-33, 2, 100, decay, operator))), 10_000);
        let got = fx.at(&plan, 10);
        assert!((got - want).abs() <= 2.0, "operator {operator}: {got} vs {want}");
    }
}

#[test]
fn future_echoes_read_ahead_of_the_segment() {
    // +0.067초는 두 장 뒤(⌊2.01⌋). 최대(감쇠 1): 더 밝은 두 장 뒤가 그대로 보인다. 그 장은 구간(10번째 장 하나) 뒤에 있다.
    // (투명해지는 결과는 FilmCraft가 선형 빛으로, Katarina가 감마 값으로 겹쳐 검정 위에서 다르다: 이 효과만의 일은 아니다.)
    let fx = Fixture::new();
    let plain = fx.plan(None, 10_000);
    let (now, ahead) = (dec(fx.at(&plain, 10)), dec(fx.at(&plain, 12)));
    let plan = fx.plan(Some((FxKind::Echo, &echo(67, 1, 100, 100, 1))), 10_000);
    let want = enc(ahead);
    let got = fx.at(&plan, 10);
    assert!((got - want).abs() <= 2.0, "{got} vs {want}");
    // 스크린: 1 − (1 − 지금)(1 − 반쯤 줄인 두 장 뒤).
    let plan = fx.plan(Some((FxKind::Echo, &echo(67, 1, 100, 50, 3))), 10_000);
    let want = enc(1.0 - (1.0 - now) * (1.0 - 0.5 * ahead));
    let got = fx.at(&plan, 10);
    assert!((got - want).abs() <= 2.0, "{got} vs {want}");
}

#[test]
fn echoes_count_timeline_frames_on_a_slowed_clip() {
    // 50% 속도에서 타임라인 t의 장은 원본 ⌊t/2⌋다. 한 장 앞의 에코는 타임라인 t − 1의 장을 읽는다: 10에서는 원본 4,
    // 11에서는 원본 5(지금과 같다).
    let fx = Fixture::new();
    let plain = fx.plan(None, 10_000);
    let source = |f: i64| dec(fx.at(&plain, f));
    let plan = fx.plan(Some((FxKind::Echo, &echo(-33, 1, 100, 100, 6))), 5_000);
    let at_10 = fx.at(&plan, 10);
    let want = enc((source(5) + source(4)) / 2.0);
    assert!((at_10 - want).abs() <= 2.0, "{at_10} vs {want}");
    let at_11 = fx.at(&plan, 11);
    let want = enc(source(5));
    assert!((at_11 - want).abs() <= 2.0, "{at_11} vs {want}");
}

#[test]
fn a_layer_drawn_in_a_stack_reads_ahead_too() {
    // 비율 80%면 화면을 다 가리지 않아 겹쳐 그리는 층의 길로 읽는다. 가운데는 같은 값이다(뒤에 합성: 지금 장이 위).
    let fx = Fixture::new();
    let plain = fx.plan(None, 10_000);
    let (now, one) = (dec(fx.at(&plain, 10)), dec(fx.at(&plain, 9)));
    let plan = fx
        .project(Some((FxKind::Echo, &echo(-33, 1, 100, 50, 4))), 10_000, Some(800))
        .render_plan()
        .unwrap();
    assert!(plan.segments.iter().all(|s| s.stack.is_some()));
    // 지금 장(불투명)이 위라 에코는 가려진다. 더하기로 바꾸면 한 장 앞이 반만큼 더해진다.
    let got = fx.at(&plan, 10);
    assert!((got - enc(now)).abs() <= 2.0, "{got} vs {}", enc(now));
    let plan = fx
        .project(Some((FxKind::Echo, &echo(-33, 1, 100, 50, 0))), 10_000, Some(800))
        .render_plan()
        .unwrap();
    let got = fx.at(&plan, 10);
    let want = enc(now + 0.5 * one);
    assert!((got - want).abs() <= 2.0, "{got} vs {want}");
}

#[test]
fn echoes_before_the_source_repeat_its_first_frame() {
    // 원본 첫 장의 한 장 앞 에코는 첫 장이다(더하기 0.5): 1:1과 50% 속도 모두.
    let fx = Fixture::new();
    let plain = fx.plan(None, 10_000);
    let first = dec(fx.at(&plain, 0));
    let want = enc(1.5 * first);
    for speed in [10_000, 5_000] {
        let plan = fx.plan(Some((FxKind::Echo, &echo(-33, 1, 100, 50, 0))), speed);
        let got = fx.at(&plan, 0);
        assert!((got - want).abs() <= 2.0, "speed {speed}: {got} vs {want}");
    }
}

#[test]
fn a_dissolving_clip_reads_its_echoes_too() {
    // 검정에서 들어오는 디졸브 안에서도 반 초(15장) 뒤의 장을 읽는다: 최대(감쇠 1)면 그 장이 보이고, 디졸브가 같은
    // 비율로 곱하므로 에코가 없을 때와의 비는 원본 밝기의 비다. 화면을 가리는 클립과 겹쳐 그리는 클립 모두.
    let fx = Fixture::new();
    let plain = fx.plan(None, 10_000);
    let ratio = fx.at(&plain, 25) / fx.at(&plain, 10);
    for scale in [None, Some(800)] {
        let dissolved = |kind: Option<(FxKind, &[(usize, i32)])>| {
            let mut project = fx.project(kind, 10_000, scale);
            let clip = project.sequence().unwrap().video_tracks()[0].clips()[0].id;
            project
                .apply(EditCommand::ApplyTransition {
                    kind: katarina_core::TransitionKind::CrossDissolve,
                    at: SeqFrame(0),
                    clips: vec![clip],
                })
                .unwrap();
            project.render_plan().unwrap()
        };
        let without = fx.at(&dissolved(None), 10);
        let with = fx.at(&dissolved(Some((FxKind::Echo, &echo(500, 1, 100, 100, 1)))), 10);
        assert!(without > 10.0 && without < 100.0, "{scale:?}: {without}");
        assert!(
            (with / without - ratio).abs() < 0.1,
            "{scale:?}: {with} / {without} vs {ratio}"
        );
    }
}
