//! 클립 시간으로 움직이는 효과와 RGB 분할을 실제 FFmpeg로 그려, FilmCraft의 식(이 파일에 옮겨 둔 것)과 픽셀을 견준다.
//!
//! 효과는 클립 시작부터의 시간(초)으로 움직인다. 같은 클립을 원본 그대로, 원본 중간에서 시작하게, 200 %로, 거꾸로
//! 놓고, 재생을 클립 중간에서 시작해(미리보기의 탐색) 그린 장마다 FilmCraft가 그 클립 시간에 그리는 그림과 견준다.
//! 기준 그림은 효과 없이 그린 같은 장에 FilmCraft의 식을 건 것이다(쌍선형 보간은 화면 값으로, `fx.rs`의 약속).

use std::path::PathBuf;
use std::process::Command;
use std::sync::Mutex;

use katarina_core::{ClipId, EditCommand, Fx, FxKind, MediaInfo, Project, RenderPlan, SeqFrame, SrcFrame};
use katarina_media::decode::video_command;
use katarina_media::{FfmpegTools, probe};
use katarina_testkit as kit;

const W: usize = 320;
const H: usize = 180;
const RATE: f64 = 30.0;
/// 옮기거나 휜 그림의 허용치(가장 큰 차이, 평균 차이): `perspective`의 좌표는 고정 소수점이고, 색 변환의 반올림이 있다.
const WARP: (f64, f64) = (2.5, 0.45);

/// 효과가 구운 파일을 지우는 동안 다른 시험이 같은 파일을 읽지 않게 그리기를 하나씩 한다.
static RENDER: Mutex<()> = Mutex::new(());

type Picture = Vec<[f64; 3]>;

struct Fixture {
    _dir: tempfile::TempDir,
    tools: FfmpegTools,
    info: MediaInfo,
}

impl Fixture {
    /// 부드러운 무늬가 프레임마다 흐르는 회색 2초 클립(30fps, 무손실): 장마다 그림이 달라 어느 원본 장인지 보인다.
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let tools = kit::tools();
        let out: PathBuf = dir.path().join("pattern.mov");
        kit::run(
            Command::new(&tools.ffmpeg)
                .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i"])
                .arg(
                    "color=c=black:s=320x180:r=30,format=gray,\
                     geq=lum='128+60*sin((X+3*N)/9)*cos(Y/7)+40*sin((X+2*Y-5*N)/13)',trim=duration=2",
                )
                .args(["-c:v", "libx264", "-qp", "0", "-pix_fmt", "yuv444p"])
                .arg(&out),
        );
        let info = probe(&tools, &out).unwrap();
        Self { _dir: dir, tools, info }
    }
}

/// 클립을 놓는 방법.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Variant {
    /// 원본 그대로(60장).
    Whole,
    /// 원본 20번째 장부터(40장).
    Trimmed,
    /// 200 %(30장).
    Fast,
    /// 거꾸로(60장).
    Reversed,
}

impl Variant {
    const ALL: [Variant; 4] = [Variant::Whole, Variant::Trimmed, Variant::Fast, Variant::Reversed];

    fn frames(self) -> i64 {
        match self {
            Variant::Whole | Variant::Reversed => 60,
            Variant::Trimmed => 40,
            Variant::Fast => 30,
        }
    }
}

/// V1의 클립을 `variant`대로 놓은 프로젝트와 그 클립.
fn project(fx: &Fixture, variant: Variant) -> (Project, ClipId) {
    let mut project = if variant == Variant::Trimmed {
        kit::project_keeping(fx.info.clone(), &[(20, 60)])
    } else {
        let mut p = Project::new();
        p.load_media(fx.info.clone());
        p
    };
    let clip = project.sequence().unwrap().video_tracks()[0].clips()[0].id;
    if matches!(variant, Variant::Fast | Variant::Reversed) {
        project
            .apply(EditCommand::SetSpeed {
                clips: vec![clip],
                speed: if variant == Variant::Fast { 20_000 } else { 10_000 },
                reverse: variant == Variant::Reversed,
                maintain_pitch: false,
                ripple: true,
                duration: None,
            })
            .unwrap();
    }
    assert_eq!(project.sequence().unwrap().duration(), variant.frames());
    (project, clip)
}

/// 클립에 효과들(`changes`만 기본값에서 바꾼 것)을 차례로 적용한 계획.
fn plan_with(fx: &Fixture, variant: Variant, effects: &[(FxKind, &[(usize, i32)])]) -> RenderPlan {
    let (mut project, clip) = project(fx, variant);
    for (index, (kind, changes)) in effects.iter().enumerate() {
        project
            .apply(EditCommand::ApplyFx {
                clips: vec![clip],
                kind: *kind,
            })
            .unwrap();
        let mut values = Fx::new(*kind).values;
        for (i, v) in *changes {
            values[*i] = *v;
        }
        if values != Fx::new(*kind).values {
            project
                .apply(EditCommand::SetFx {
                    clip,
                    index,
                    values,
                    reset: false,
                    at: SeqFrame(0),
                })
                .unwrap();
        }
    }
    project.render_plan().unwrap()
}

/// 계획을 시퀀스 `from`부터 `count`장 그린 RGB(검은 바탕에 얹은 것, 0–255): 미리보기가 그 자리에서 재생을 시작할
/// 때와 같다. 효과가 구운 파일은 그린 뒤 지운다.
fn render(fx: &Fixture, plan: &RenderPlan, from: i64, count: i64) -> Vec<Picture> {
    let _lock = RENDER.lock().unwrap_or_else(|e| e.into_inner());
    let mut segment = plan.tail_from(SeqFrame(from))[0];
    segment.src_out = SrcFrame(segment.src_in.0 + count.min(segment.frames()));
    let mut cmd = video_command(&fx.tools, plan, &[segment], (W as u32, H as u32)).unwrap();
    let files: Vec<PathBuf> = cmd
        .get_args()
        .flat_map(|a| {
            let text = a.to_string_lossy().into_owned();
            text.match_indices("=fx-")
                .map(|(at, _)| {
                    text[at + 1..]
                        .split([',', ':', '[', ';', '\''])
                        .next()
                        .unwrap()
                        .to_string()
                })
                .collect::<Vec<_>>()
        })
        .filter_map(|name| Some(cmd.get_current_dir()?.join(name)))
        .collect();
    let raw = kit::run(&mut cmd);
    for file in files {
        let _ = std::fs::remove_file(&file);
    }
    raw.chunks(W * H * 4)
        .map(|frame| {
            frame
                .as_chunks::<4>()
                .0
                .iter()
                .map(|p| [0, 1, 2].map(|i| f64::from(p[i])))
                .collect()
        })
        .collect()
}

// ------------------------------------------------------------------ FilmCraft의 식

/// FilmCraft `sample_bilinear`(좌표를 f32로, 픽셀 중심이 +0.5, 그림 밖은 투명): 검은 바탕에 얹은 값.
fn sample(src: &[[f64; 3]], x: f64, y: f64) -> [f64; 3] {
    let (fx, fy) = (x as f32 - 0.5, y as f32 - 0.5);
    let (x0, y0) = (fx.floor(), fy.floor());
    let (tx, ty) = (f64::from(fx - x0), f64::from(fy - y0));
    let get = |x: f32, y: f32| {
        if x < 0.0 || y < 0.0 || x >= W as f32 || y >= H as f32 {
            [0.0; 3]
        } else {
            src[y as usize * W + x as usize]
        }
    };
    let (a, b, c, d) = (
        get(x0, y0),
        get(x0 + 1.0, y0),
        get(x0, y0 + 1.0),
        get(x0 + 1.0, y0 + 1.0),
    );
    [0, 1, 2].map(|k| {
        let top = a[k] + (b[k] - a[k]) * tx;
        let bottom = c[k] + (d[k] - c[k]) * tx;
        top + (bottom - top) * ty
    })
}

/// 결과 픽셀 중심마다 `f`(결과 → 원본 좌표)가 가리키는 곳을 읽는다(FilmCraft `warp`).
fn warped(src: &[[f64; 3]], f: impl Fn(f64, f64) -> (f64, f64)) -> Picture {
    (0..W * H)
        .map(|i| {
            let (u, v) = f((i % W) as f64 + 0.5, (i / W) as f64 + 0.5);
            sample(src, u, v)
        })
        .collect()
}

/// FilmCraft `place`(`T(c + off)·R(rot)·S(scale)·T(−c)`)로 옮긴 그림: 결과 픽셀에서 원본으로 되돌려 읽는다.
fn placed(src: &[[f64; 3]], off: (f64, f64), scale: f64, rot: f64) -> Picture {
    placed_at(src, (W as f64 / 2.0, H as f64 / 2.0), off, scale, rot)
}

fn placed_at(src: &[[f64; 3]], c: (f64, f64), off: (f64, f64), scale: f64, rot: f64) -> Picture {
    let (s, co) = rot.to_radians().sin_cos();
    warped(src, |x, y| {
        let (dx, dy) = (x - c.0 - off.0, y - c.1 - off.1);
        (c.0 + (co * dx + s * dy) / scale, c.1 + (-s * dx + co * dy) / scale)
    })
}

/// 여러 그림의 평균(모션 흐림).
fn average(pictures: &[Picture]) -> Picture {
    (0..W * H)
        .map(|i| [0, 1, 2].map(|k| pictures.iter().map(|p| p[i][k]).sum::<f64>() / pictures.len() as f64))
        .collect()
}

fn hash_u(x: i64, y: i64, z: i64, seed: u64) -> u64 {
    let mut h = (x as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
        ^ (y as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F)
        ^ (z as u64).wrapping_mul(0x1656_67B1_9E37_79F9)
        ^ seed.wrapping_mul(0x27D4_EB2F_1656_67C5);
    h ^= h >> 31;
    h = h.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    h ^= h >> 29;
    h = h.wrapping_mul(0x94D0_49BB_1331_11EB);
    h ^ (h >> 32)
}

/// FilmCraft `noise3`.
fn noise3(x: f32, y: f32, z: f32, seed: u64) -> f32 {
    let fade = |t: f32| t * t * t * (t * (t * 6.0 - 15.0) + 10.0);
    let grad = |h: u64, x: f32, y: f32, z: f32| match h % 12 {
        0 => x + y,
        1 => -x + y,
        2 => x - y,
        3 => -x - y,
        4 => x + z,
        5 => -x + z,
        6 => x - z,
        7 => -x - z,
        8 => y + z,
        9 => -y + z,
        10 => y - z,
        _ => -y - z,
    };
    let (xi, yi, zi) = (x.floor(), y.floor(), z.floor());
    let (xf, yf, zf) = (x - xi, y - yi, z - zi);
    let (xi, yi, zi) = (xi as i64, yi as i64, zi as i64);
    let (u, v, w) = (fade(xf), fade(yf), fade(zf));
    let g = |dx: i64, dy: i64, dz: i64| {
        grad(
            hash_u(xi + dx, yi + dy, zi + dz, seed),
            xf - dx as f32,
            yf - dy as f32,
            zf - dz as f32,
        )
    };
    let l = |a: f32, b: f32, t: f32| a + (b - a) * t;
    let x00 = l(g(0, 0, 0), g(1, 0, 0), u);
    let x10 = l(g(0, 1, 0), g(1, 1, 0), u);
    let x01 = l(g(0, 0, 1), g(1, 0, 1), u);
    let x11 = l(g(0, 1, 1), g(1, 1, 1), u);
    l(l(x00, x10, v), l(x01, x11, v), w) * 0.9
}

/// FilmCraft `noise1`.
fn noise1(t: f64, channel: u64, seed: u64) -> f64 {
    f64::from(noise3(t as f32, channel as f32 * 7.31 + 0.5, 0.37, seed))
}

/// FilmCraft `ease`.
fn ease(kind: i32, t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    match kind {
        1 => t * t,
        2 => 1.0 - (1.0 - t) * (1.0 - t),
        3 => t * t * (3.0 - 2.0 * t),
        _ => t,
    }
}

fn dec(v: f64) -> f64 {
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

fn enc(v: f64) -> f64 {
    if v <= 0.003_130_8 {
        12.92 * v
    } else {
        1.055 * v.max(0.0).powf(1.0 / 2.4) - 0.055
    }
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

/// x86의 FFmpeg(같은 9.1)는 반올림이 조금 달라 Windows CI에서 차이가 더 벌어진다(평균 0.3 코드쯤). 한도는
/// macOS(ARM)에서 원래대로 보고, x86에서는 이만큼(가장 큰 차이, 평균) 더 둔다.
const X86_SLACK: (f64, f64) = if cfg!(target_arch = "x86_64") {
    (1.0, 0.4)
} else {
    (0.0, 0.0)
};

#[track_caller]
fn assert_close(what: &str, got: &[[f64; 3]], want: &[[f64; 3]], worst: f64, mean: f64) {
    let (worst, mean) = (worst + X86_SLACK.0, mean + X86_SLACK.1);
    let (w, m) = differ(got, want);
    println!("{what}: worst {w}, mean {m:.3}");
    assert!(
        w <= worst && m <= mean,
        "{what}: worst {w} (≤ {worst}), mean {m:.3} (≤ {mean})"
    );
}

/// 효과 없이 그린 장들(놓는 방법마다).
struct Plain {
    frames: Vec<(Variant, Vec<Picture>)>,
}

impl Plain {
    fn new(fx: &Fixture) -> Self {
        let frames = Variant::ALL
            .iter()
            .map(|v| (*v, render(fx, &plan_with(fx, *v, &[]), 0, v.frames())))
            .collect();
        Self { frames }
    }

    fn of(&self, variant: Variant) -> &[Picture] {
        &self.frames.iter().find(|(v, _)| *v == variant).unwrap().1
    }
}

/// 효과(`effects`)를 놓는 방법마다 그려, 장 `m`(클립 시간 m/30초)이 `want`(효과 없는 장들, 클립 길이(장), 장
/// 번호, 놓는 방법 → 기준 그림)와 같은지 견준다. 재생을 클립 중간(`seek`)에서 시작한 장들도 견준다.
#[allow(clippy::too_many_arguments)]
fn check(
    fx: &Fixture,
    plain: &Plain,
    what: &str,
    effects: &[(FxKind, &[(usize, i32)])],
    frames: &[i64],
    seek: i64,
    (worst, mean): (f64, f64),
    want: impl Fn(&[Picture], i64, i64, Variant) -> Picture,
) {
    for variant in Variant::ALL {
        let plan = plan_with(fx, variant, effects);
        let n = variant.frames();
        let got = render(fx, &plan, 0, n);
        assert_eq!(got.len() as i64, n, "{what} {variant:?}");
        let source = plain.of(variant);
        for &m in frames.iter().chain(&[n - 1]).filter(|m| **m < n) {
            let label = format!("{what} {variant:?} frame {m}");
            assert_close(&label, &got[m as usize], &want(source, n, m, variant), worst, mean);
        }
        // 미리보기가 클립 중간에서 재생을 시작한다(짧은 클립은 앞당겨서).
        let from = seek.min(n - 6);
        let tail = render(fx, &plan, from, 6);
        for (i, picture) in tail.iter().enumerate() {
            let m = from + i as i64;
            let label = format!("{what} {variant:?} from {from}, frame {m}");
            assert_close(&label, picture, &want(source, n, m, variant), worst, mean);
        }
    }
}

// ------------------------------------------------------------------ 시험

#[test]
fn camera_shake_and_wiggle_follow_filmcrafts_noise_on_the_clip_clock() {
    let fx = Fixture::new();
    let plain = Plain::new(&fx);

    // 카메라 흔들림(위치 30, 회전 3°, 확대/축소 8 %, 2.5 Hz, 복잡도 3, 시드 7).
    let shake = |t: f64, ch: u64| {
        let (mut s, mut a, mut f, mut norm) = (0.0, 1.0, 1.0, 0.0);
        for o in 0..3 {
            s += noise1(t * 2.5 * f, ch * 10 + o, 7) * a;
            norm += a;
            a *= 0.5;
            f *= 2.0;
        }
        s / norm * 1.6
    };
    let at = |src: &Picture, t: f64| {
        let s = 1.0 + 0.08 * (0.5 + 0.5 * shake(t, 3));
        placed(src, (shake(t, 0) * 30.0, shake(t, 1) * 30.0), s, shake(t, 2) * 3.0)
    };
    let changes: &[(usize, i32)] = &[(0, 300), (1, 300), (2, 80), (3, 250), (6, 7)];
    check(
        &fx,
        &plain,
        "camera shake",
        &[(FxKind::CameraShake, changes)],
        &[0, 7, 19],
        23,
        WARP,
        |src, _, m, _| at(&src[m as usize], m as f64 / RATE),
    );

    // 모션 흐림 60 %: 시퀀스 한 프레임의 ±30 % 사이 다섯 시각의 평균.
    let blurred: &[(usize, i32)] = &[(0, 300), (1, 300), (2, 80), (3, 250), (5, 600), (6, 7)];
    let plan = plan_with(&fx, Variant::Whole, &[(FxKind::CameraShake, blurred)]);
    let got = render(&fx, &plan, 11, 1);
    let want = average(
        &[-0.5, -0.25, 0.0, 0.25, 0.5].map(|k| at(&plain.of(Variant::Whole)[11], 11.0 / RATE + k * 0.6 / RATE)),
    );
    assert_close("camera shake blurred", &got[0], &want, WARP.0, WARP.1);

    // 흔들기(4 Hz, 위치 25, 회전 5°, 비율 10 %, 시드 3).
    let wiggle: &[(usize, i32)] = &[(0, 400), (1, 250), (2, 50), (3, 100), (5, 3)];
    check(
        &fx,
        &plain,
        "wiggle",
        &[(FxKind::Wiggle, wiggle)],
        &[3, 16, 28],
        31,
        WARP,
        |src, _, m, _| {
            let t = m as f64 / RATE * 4.0;
            let off = (noise1(t, 0, 3) * 25.0 * 1.6, noise1(t, 1, 3) * 25.0 * 1.6);
            let scale = 1.0 + noise1(t, 3, 3) * 10.0 / 100.0 * 1.6;
            placed(&src[m as usize], off, scale, noise1(t, 2, 3) * 5.0 * 1.6)
        },
    );
}

#[test]
fn grow_shrink_spin_and_move_ease_across_the_clip() {
    let fx = Fixture::new();
    let plain = Plain::new(&fx);
    // 진행: 클립 시간 / 클립 길이(마지막 장은 1에 못 미친다).
    let progress = |m: i64, n: i64| m as f64 / n as f64;

    // 확대: 100 → 150 %, 중앙 (40 %, 60 %), 천천히 시작 및 끝.
    check(
        &fx,
        &plain,
        "grow",
        &[(FxKind::Grow, &[(1, 1500), (2, 4000), (3, 6000), (4, 3)])],
        &[0, 9, 25],
        40,
        WARP,
        |src, n, m, _| {
            let s = (100.0 + 50.0 * ease(3, progress(m, n))) / 100.0;
            placed_at(&src[m as usize], (128.0, 108.0), (0.0, 0.0), s, 0.0)
        },
    );
    // 축소(기본값: 120 → 100 %, 선형).
    check(
        &fx,
        &plain,
        "shrink",
        &[(FxKind::Shrink, &[])],
        &[0, 12],
        17,
        WARP,
        |src, n, m, _| {
            placed(
                &src[m as usize],
                (0.0, 0.0),
                (120.0 - 20.0 * progress(m, n)) / 100.0,
                0.0,
            )
        },
    );
    // 회전: 90°, 중앙 (30 %, 50 %), 천천히 들어가기, 배율 80 %.
    check(
        &fx,
        &plain,
        "spin",
        &[(FxKind::Spin, &[(0, 900), (1, 3000), (3, 1), (4, 800)])],
        &[5, 20],
        44,
        WARP,
        |src, n, m, _| {
            placed_at(
                &src[m as usize],
                (96.0, 90.0),
                (0.0, 0.0),
                0.8,
                90.0 * ease(1, progress(m, n)),
            )
        },
    );
    // 이동: (−40, 10)에서 (30, −20)으로, 천천히 나오기.
    check(
        &fx,
        &plain,
        "move",
        &[(FxKind::Move, &[(0, -400), (1, 100), (2, 300), (3, -200), (4, 2)])],
        &[0, 14, 27],
        9,
        WARP,
        |src, n, m, _| {
            let q = ease(2, progress(m, n));
            placed(&src[m as usize], (-40.0 + 70.0 * q, 10.0 - 30.0 * q), 1.0, 0.0)
        },
    );
    // 이동의 모션 흐림 80 %: 한 장의 진행 ±40 % 사이 다섯 표본.
    let plan = plan_with(
        &fx,
        Variant::Whole,
        &[(
            FxKind::Move,
            &[(0, -400), (1, 100), (2, 300), (3, -200), (4, 0), (5, 800)],
        )],
    );
    let got = render(&fx, &plan, 30, 1);
    let want = average(&[-0.5, -0.25, 0.0, 0.25, 0.5].map(|k| {
        let q = 30.0 / 60.0 + k * 0.8 / 60.0;
        placed(
            &plain.of(Variant::Whole)[30],
            (-40.0 + 70.0 * q, 10.0 - 30.0 * q),
            1.0,
            0.0,
        )
    }));
    assert_close("move blurred", &got[0], &want, WARP.0, WARP.1);
    // 25 %로 줄이면(모든 장이 두 배 넘게 줄어든다) FilmCraft처럼 반씩 두 번 줄인 그림에서 읽는다.
    let plan = plan_with(&fx, Variant::Whole, &[(FxKind::Spin, &[(0, 0), (4, 250)])]);
    let got = render(&fx, &plan, 4, 1);
    let src = &plain.of(Variant::Whole)[4];
    let quarter: Picture = (0..(W / 4) * (H / 4))
        .map(|i| {
            let (x, y) = (i % (W / 4) * 4, i / (W / 4) * 4);
            [0, 1, 2].map(|k| (0..16).map(|j| src[(y + j / 4) * W + x + j % 4][k]).sum::<f64>() / 16.0)
        })
        .collect();
    let want: Picture = (0..W * H)
        .map(|i| {
            let (x, y) = ((i % W) as f64 + 0.5, (i / W) as f64 + 0.5);
            let (u, v) = ((x - 160.0) / 0.25 + 160.0, (y - 90.0) / 0.25 + 90.0);
            let (u, v) = (u / 4.0, v / 4.0);
            let (fx, fy) = (u as f32 - 0.5, v as f32 - 0.5);
            let (x0, y0) = (fx.floor(), fy.floor());
            let (tx, ty) = (f64::from(fx - x0), f64::from(fy - y0));
            let get = |x: f32, y: f32| {
                if x < 0.0 || y < 0.0 || x >= (W / 4) as f32 || y >= (H / 4) as f32 {
                    [0.0; 3]
                } else {
                    quarter[y as usize * (W / 4) + x as usize]
                }
            };
            let (a, b, c, d) = (
                get(x0, y0),
                get(x0 + 1.0, y0),
                get(x0, y0 + 1.0),
                get(x0 + 1.0, y0 + 1.0),
            );
            [0, 1, 2].map(|k| {
                let top = a[k] + (b[k] - a[k]) * tx;
                top + (c[k] + (d[k] - c[k]) * tx - top) * ty
            })
        })
        .collect();
    assert_close("spin at 25 %", &got[0], &want, WARP.0, WARP.1);
}

#[test]
fn wave_warp_flows_with_the_clip_clock() {
    let fx = Fixture::new();
    let plain = Plain::new(&fx);
    // 높이 6, 너비 50, 방향 60°, 속도 1.5.
    let wave = |src: &Picture, seconds: f64, speed: f64| {
        let dir = 60f64.to_radians();
        let (ux, uy) = (dir.sin(), -dir.cos());
        let phase = seconds * speed * std::f64::consts::TAU;
        warped(src, |x, y| {
            let off = 6.0 * ((x * ux + y * uy) / 50.0 * std::f64::consts::TAU - phase).sin();
            (x - uy * off, y + ux * off)
        })
    };
    check(
        &fx,
        &plain,
        "wave warp",
        &[(FxKind::WaveWarp, &[(0, 6), (1, 50), (2, 600), (3, 15)])],
        &[0, 8, 21],
        13,
        WARP,
        |src, _, m, _| wave(&src[m as usize], m as f64 / RATE, 1.5),
    );
    // 속도 0은 프레임마다 같은 지도로 굽는다.
    let plan = plan_with(
        &fx,
        Variant::Whole,
        &[(FxKind::WaveWarp, &[(0, 6), (1, 50), (2, 600), (3, 0)])],
    );
    let got = render(&fx, &plan, 17, 1);
    assert_close(
        "still wave",
        &got[0],
        &wave(&plain.of(Variant::Whole)[17], 0.0, 0.0),
        WARP.0,
        WARP.1,
    );
}

#[test]
fn strobe_flashes_on_the_clip_clock() {
    let fx = Fixture::new();
    let plain = Plain::new(&fx);
    // 주황색, 원본과 30 % 혼합, 0.1초 동안, 0.3초마다. FilmCraft는 f32 값을 넓혀 견주어 0.1초인 장 3도 번쩍인다.
    let lc = [255.0, 128.0, 0.0].map(|c: f64| dec(c / 255.0));
    let flash = |m: i64| (m as f64 / RATE) % f64::from(0.3f32) < f64::from(0.1f32);
    check(
        &fx,
        &plain,
        "strobe",
        &[(FxKind::StrobeLight, &[(0, 0xFF_8000), (1, 300), (2, 10), (3, 30)])],
        &[0, 2, 3, 9, 13, 18, 29],
        8,
        (1.0, 0.05),
        |src, _, m, _| {
            let picture = &src[m as usize];
            if !flash(m) {
                return picture.clone();
            }
            picture
                .iter()
                .map(|p| [0, 1, 2].map(|k| (255.0 * enc(lc[k] + (dec(p[k] / 255.0) - lc[k]) * 0.3)).round()))
                .collect()
        },
    );
}

#[test]
fn posterize_time_holds_the_frame_at_the_start_of_each_step() {
    let fx = Fixture::new();
    let plain = Plain::new(&fx);
    // 10fps: 세 장마다 새 장(클립 시간 0, 0.1, 0.2초…의 장). 거꾸로 놓은 클립은 원본 순서로 읽어 칸의 첫 장(클립 시간이
    // 가장 늦은 장)을 보인다. 재생은 칸이 시작하는 장(9)에서 시작한다.
    check(
        &fx,
        &plain,
        "posterize time",
        &[(FxKind::PosterizeTime, &[(0, 1000)])],
        &[0, 1, 2, 4, 8, 22],
        9,
        (0.0, 0.0),
        |src, n, m, variant| {
            let held = if variant == Variant::Reversed {
                (m / 3 * 3 + 2).min(n - 1)
            } else {
                m / 3 * 3
            };
            src[held as usize].clone()
        },
    );
    // 앞 효과(이동)는 칸마다 한 번 움직이고, 뒤 효과(스트로브)는 장마다 움직인다(FilmCraft와 같다).
    let plan = plan_with(
        &fx,
        Variant::Whole,
        &[
            (FxKind::Move, &[(0, -300), (4, 0)]),
            (FxKind::PosterizeTime, &[(0, 1000)]),
            (FxKind::StrobeLight, &[(2, 4), (3, 10)]),
        ],
    );
    let got = render(&fx, &plan, 0, 8);
    for m in 0..8 {
        let held = m / 3 * 3;
        let offset = (-30.0 + 30.0 * held as f64 / 60.0, 0.0);
        // 0.1초마다 0.04초: 그림이 있는 곳만 흰색(투명한 곳은 그대로).
        let flash = (m as f64 / RATE) % f64::from(0.1f32) < f64::from(0.04f32);
        let shown = if flash {
            vec![[255.0; 3]; W * H]
        } else {
            plain.of(Variant::Whole)[held as usize].clone()
        };
        let want = placed(&shown, offset, 1.0, 0.0);
        assert_close(
            &format!("posterize between effects, frame {m}"),
            &got[m as usize],
            &want,
            WARP.0,
            WARP.1,
        );
    }
}

#[test]
fn rgb_split_reads_red_and_blue_from_opposite_offsets() {
    let fx = Fixture::new();
    let plain = Plain::new(&fx);
    let src = &plain.of(Variant::Whole)[5];
    let split = |red: &dyn Fn(f64, f64) -> (f64, f64), blue: &dyn Fn(f64, f64) -> (f64, f64), blend: f64| {
        let (r, b) = (warped(src, red), warped(src, blue));
        (0..W * H)
            .map(|i| {
                let out = [r[i][0], src[i][1], b[i][2]];
                [0, 1, 2].map(|k| out[k] + (src[i][k] - out[k]) * blend)
            })
            .collect::<Picture>()
    };
    // 선형: 수량 6.5, 각도 30°(빨강은 그 쪽으로, 파랑은 반대로), 원본과 20 % 혼합.
    let plan = plan_with(
        &fx,
        Variant::Whole,
        &[(FxKind::RgbSplit, &[(1, 65), (2, 300), (5, 200)])],
    );
    let got = render(&fx, &plan, 5, 1);
    let angle = 30f32.to_radians();
    let (ox, oy) = (f64::from(angle.cos() * 6.5), f64::from(angle.sin() * 6.5));
    let want = split(&|x, y| (x - ox, y - oy), &|x, y| (x + ox, y + oy), 0.2);
    assert_close("linear rgb split", &got[0], &want, WARP.0, WARP.1);
    // 방사형: 중앙 (60 %, 40 %)에서 멀수록, 수량 20(화면 대각선의 반에서).
    let plan = plan_with(
        &fx,
        Variant::Whole,
        &[(FxKind::RgbSplit, &[(0, 1), (1, 200), (3, 6000), (4, 4000)])],
    );
    let got = render(&fx, &plan, 5, 1);
    let (cx, cy) = (192.0, 72.0);
    let k = f64::from(20f32 / ((W as f64).hypot(H as f64) / 2.0) as f32);
    let want = split(
        &|x, y| (x - (x - cx) * k, y - (y - cy) * k),
        &|x, y| (x + (x - cx) * k, y + (y - cy) * k),
        0.0,
    );
    assert_close("radial rgb split", &got[0], &want, WARP.0, WARP.1);
}

#[test]
fn neighbouring_clips_with_clip_time_effects_each_start_their_own_clock() {
    let fx = Fixture::new();
    // 같은 원본에서 이어지는 두 클립(장 0–29, 30–59): 효과가 없거나 시간과 상관없으면 한 구간으로 합치고, 확대는
    // 클립마다 처음부터 다시 키운다.
    let two = |kind: Option<FxKind>| {
        let mut project = kit::project_keeping(fx.info.clone(), &[(0, 30), (30, 60)]);
        let clips: Vec<ClipId> = project.sequence().unwrap().video_tracks()[0]
            .clips()
            .iter()
            .map(|c| c.id)
            .collect();
        assert_eq!(clips.len(), 2);
        if let Some(kind) = kind {
            project.apply(EditCommand::ApplyFx { clips, kind }).unwrap();
        }
        project.render_plan().unwrap()
    };
    assert_eq!(two(None).segments.len(), 1);
    assert_eq!(two(Some(FxKind::Invert)).segments.len(), 1);
    let plan = two(Some(FxKind::Grow));
    assert_eq!(plan.segments.len(), 2);
    let whole = render(&fx, &plan_with(&fx, Variant::Whole, &[]), 0, 60);
    let got = render(&fx, &plan, 30, 2);
    for (i, picture) in got.iter().enumerate() {
        let m = i as f64;
        let want = placed(&whole[30 + i], (0.0, 0.0), (100.0 + 20.0 * m / 30.0) / 100.0, 0.0);
        assert_close(&format!("second clip frame {i}"), picture, &want, WARP.0, WARP.1);
    }
}

#[test]
fn a_frame_hold_keeps_its_effects_moving() {
    let fx = Fixture::new();
    // 클립 전체를 첫 장으로 멈추고 확대(100 → 120 %)를 건다: FilmCraft처럼 멈춘 장 위에서 클립 시간대로 키운다.
    let (mut project, clip) = project(&fx, Variant::Whole);
    project
        .apply(EditCommand::AddFrameHold {
            clips: vec![clip],
            at: SeqFrame(0),
        })
        .unwrap();
    let clip = project.sequence().unwrap().video_tracks()[0].clips()[0].id;
    project
        .apply(EditCommand::ApplyFx {
            clips: vec![clip],
            kind: FxKind::Grow,
        })
        .unwrap();
    let plan = project.render_plan().unwrap();
    let first = render(&fx, &plan_with(&fx, Variant::Whole, &[]), 0, 1).remove(0);
    let want = |m: i64| placed(&first, (0.0, 0.0), (100.0 + 20.0 * m as f64 / 60.0) / 100.0, 0.0);
    let got = render(&fx, &plan, 0, 40);
    for m in [0, 13, 39] {
        assert_close(&format!("held frame {m}"), &got[m as usize], &want(m), WARP.0, WARP.1);
    }
    // 재생을 중간에서 시작해도 같은 시간이다.
    let got = render(&fx, &plan, 45, 3);
    for (i, picture) in got.iter().enumerate() {
        let m = 45 + i as i64;
        assert_close(&format!("held frame {m} from 45"), picture, &want(m), WARP.0, WARP.1);
    }
    // 확대가 아무것도 하지 않으면(100 → 100 %) 멈춘 장 그대로다.
    project
        .apply(EditCommand::SetFx {
            clip,
            index: 0,
            values: vec![1000, 1000, 5000, 5000, 0],
            reset: false,
            at: SeqFrame(0),
        })
        .unwrap();
    let got = render(&fx, &project.render_plan().unwrap(), 20, 3);
    for (i, picture) in got.iter().enumerate() {
        assert_close(&format!("still held frame {}", 20 + i), picture, &first, 1.0, 0.01);
    }
}
