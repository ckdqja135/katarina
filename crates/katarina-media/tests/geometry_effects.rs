//! 점을 쓰는 기하 효과와 생성 효과를 실제 FFmpeg로 그려, FilmCraft의 식(이 파일에 옮겨 둔 것)과 픽셀을 견준다.
//!
//! FilmCraft는 선형 빛으로 쌍선형 보간·섞기를 하고 Katarina는 화면 값(감마)으로 한다(`fx.rs`의 약속). 그래서 기준
//! 그림은 FilmCraft와 같은 자리를 같은 무게로 읽되 화면 값으로 섞은 것이다. 시험 그림은 회색이라(색차가 없다) 색
//! 변환의 반올림만 남는다.

use std::path::PathBuf;
use std::process::Command;
use std::sync::Mutex;

use katarina_core::{EditCommand, FxKind, MediaInfo, Project, RenderPlan, SeqFrame};
use katarina_media::decode::video_command;
use katarina_media::{FfmpegTools, probe};
use katarina_testkit as kit;

const W: usize = 320;
const H: usize = 180;

/// 효과가 구운 파일을 지우는 동안 다른 시험이 같은 파일을 읽지 않게 그리기를 하나씩 한다.
static RENDER: Mutex<()> = Mutex::new(());

struct Fixture {
    dir: tempfile::TempDir,
    tools: FfmpegTools,
}

impl Fixture {
    fn new() -> Self {
        Self {
            dir: tempfile::tempdir().unwrap(),
            tools: kit::tools(),
        }
    }

    /// 그림이 `source`(lavfi 영상 320×180)인 2초 클립(무손실).
    fn picture(&self, name: &str, source: &str) -> MediaInfo {
        let out: PathBuf = self.dir.path().join(name);
        kit::run(
            Command::new(&self.tools.ffmpeg)
                .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i"])
                .arg(format!("{source},trim=duration=2"))
                .args(["-c:v", "libx264", "-qp", "0", "-pix_fmt", "yuv444p"])
                .arg(&out),
        );
        probe(&self.tools, &out).unwrap()
    }

    /// 부드러운 무늬의 회색 그림.
    fn pattern(&self) -> MediaInfo {
        self.picture(
            "pattern.mov",
            "color=c=black:s=320x180:r=30,format=gray,\
             geq=lum='128+60*sin(X/9)*cos(Y/7)+40*sin((X+2*Y)/13)'",
        )
    }
}

/// V1의 첫 클립에 효과들(`changes`만 기본값에서 바꾼 것)을 차례로 적용한 계획.
fn plan_with_all(info: &MediaInfo, effects: &[(FxKind, &[(usize, i32)])]) -> RenderPlan {
    let mut project = Project::new();
    project.load_media(info.clone());
    let clip = project.sequence().unwrap().video_tracks()[0].clips()[0].id;
    for (index, (kind, changes)) in effects.iter().enumerate() {
        project
            .apply(EditCommand::ApplyFx {
                clips: vec![clip],
                kind: *kind,
            })
            .unwrap();
        let mut values = katarina_core::Fx::new(*kind).values;
        for (i, v) in *changes {
            values[*i] = *v;
        }
        if values != katarina_core::Fx::new(*kind).values {
            project
                .apply(EditCommand::SetFx {
                    clip,
                    index,
                    values,
                    reset: false,
                    at: katarina_core::SeqFrame(0),
                })
                .unwrap();
        }
    }
    project.render_plan().unwrap()
}

/// 계획의 10번째 프레임(검은 바탕에 얹은 것)의 RGB(0–255). 효과가 구운 파일은 그린 뒤 지운다.
fn frame(fx: &Fixture, plan: &RenderPlan) -> Vec<[f64; 3]> {
    let _lock = RENDER.lock().unwrap_or_else(|e| e.into_inner());
    let segment = plan.frame_at(SeqFrame(10)).unwrap();
    let mut cmd = video_command(&fx.tools, plan, &[segment], (W as u32, H as u32)).unwrap();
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
        std::fs::remove_file(&file).unwrap();
    }
    raw.as_chunks::<4>()
        .0
        .iter()
        .map(|p| [0, 1, 2].map(|i| f64::from(p[i])))
        .collect()
}

fn picture_with(fx: &Fixture, info: &MediaInfo, kind: FxKind, changes: &[(usize, i32)]) -> Vec<[f64; 3]> {
    frame(fx, &plan_with_all(info, &[(kind, changes)]))
}

/// 효과가 없는 그림.
fn plain(fx: &Fixture, info: &MediaInfo) -> Vec<[f64; 3]> {
    frame(fx, &plan_with_all(info, &[]))
}

/// FilmCraft `sample_bilinear`(좌표를 f32로, 픽셀 중심이 +0.5, 그림 밖은 투명): 검은 바탕에 얹은 값(곱한 색).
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

/// FilmCraft `warp_opt`: 결과 픽셀 중심마다 역사상 `f`가 가리키는 곳을 읽는다(`None`은 투명).
fn warped(src: &[[f64; 3]], f: impl Fn(f64, f64) -> Option<(f64, f64)>) -> Vec<[f64; 3]> {
    (0..W * H)
        .map(|i| match f((i % W) as f64 + 0.5, (i / W) as f64 + 0.5) {
            Some((u, v)) => sample(src, u, v),
            None => [0.0; 3],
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

/// x86의 FFmpeg(같은 9.1)는 반올림이 조금 달라 Windows CI에서 차이가 더 벌어진다(평균 0.3 코드쯤). 한도는
/// macOS(ARM)에서 원래대로 보고, x86에서는 이만큼(가장 큰 차이, 평균) 더 둔다.
const X86_SLACK: (f64, f64) = if cfg!(target_arch = "x86_64") {
    (1.0, 0.4)
} else {
    (0.0, 0.0)
};

/// `got`이 `want`와 가장 크게 `worst`, 평균 `mean` 코드 안에서 같은지.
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

#[test]
fn twirl_and_spherize_read_filmcrafts_inverse_maps() {
    let fx = Fixture::new();
    let info = fx.pattern();
    let src = plain(&fx, &info);
    let (w, h) = (W as f64, H as f64);

    // 소용돌이(기본값: 50°, 짧은 변의 30 %, 가운데).
    let twirl = |a0: f64, radius: f64, (cx, cy): (f64, f64)| {
        let rad = radius / 100.0 * w.min(h);
        let a0 = a0.to_radians();
        warped(&src, move |x, y| {
            let (dx, dy) = (x - cx, y - cy);
            let d = (dx * dx + dy * dy).sqrt();
            if d >= rad {
                return Some((x, y));
            }
            let k = 1.0 - d / rad;
            let (s, c) = (a0 * k * k).sin_cos();
            Some((cx + dx * c - dy * s, cy + dx * s + dy * c))
        })
    };
    let got = picture_with(&fx, &info, FxKind::Twirl, &[]);
    assert_close("twirl", &got, &twirl(50.0, 30.0, (160.0, 90.0)), 3.0, 0.3);
    // 화면 밖으로 넘치는 소용돌이(중심 (10 %, 20 %), 반경 80 %, −200°): 밖을 읽는 곳은 투명하다.
    let got = picture_with(&fx, &info, FxKind::Twirl, &[(0, -2000), (1, 800), (2, 1000), (3, 2000)]);
    assert_close("twirl outside", &got, &twirl(-200.0, 80.0, (32.0, 36.0)), 3.0, 0.3);

    // 구형화(반경 70, 중심 (40 %, 50 %)).
    let got = picture_with(&fx, &info, FxKind::Spherize, &[(0, 700), (1, 4000)]);
    let (cx, cy, r) = (128.0, 90.0, 70.0);
    let want = warped(&src, |x, y| {
        let (dx, dy) = (x - cx, y - cy);
        let d = dx.hypot(dy);
        if d >= r || d < 1e-9 {
            return Some((x, y));
        }
        let n = d / r;
        let k = 1.0 - 0.5 * (1.0 - n * n).sqrt();
        Some((cx + dx * k, cy + dy * k))
    });
    assert_close("spherize", &got, &want, 3.0, 0.3);
}

/// FilmCraft `square_to_quad`: 정사각형의 (0,0), (1,0), (1,1), (0,1)을 `q`로.
fn square_to_quad(q: [(f64, f64); 4]) -> [f64; 9] {
    let [p0, p1, p2, p3] = q;
    let (sx, sy) = (p0.0 - p1.0 + p2.0 - p3.0, p0.1 - p1.1 + p2.1 - p3.1);
    if sx.abs() < 1e-12 && sy.abs() < 1e-12 {
        return [
            p1.0 - p0.0,
            p2.0 - p1.0,
            p0.0,
            p1.1 - p0.1,
            p2.1 - p1.1,
            p0.1,
            0.0,
            0.0,
            1.0,
        ];
    }
    let (dx1, dx2, dy1, dy2) = (p1.0 - p2.0, p3.0 - p2.0, p1.1 - p2.1, p3.1 - p2.1);
    let det = dx1 * dy2 - dx2 * dy1;
    let g = (sx * dy2 - dx2 * sy) / det;
    let h = (dx1 * sy - sx * dy1) / det;
    [
        p1.0 - p0.0 + g * p1.0,
        p3.0 - p0.0 + h * p3.0,
        p0.0,
        p1.1 - p0.1 + g * p1.1,
        p3.1 - p0.1 + h * p3.1,
        p0.1,
        g,
        h,
        1.0,
    ]
}

/// FilmCraft `h_inverse`.
fn h_inverse(m: &[f64; 9]) -> [f64; 9] {
    let [a, b, c, d, e, f, g, h, i] = *m;
    let co = [
        e * i - f * h,
        -(d * i - f * g),
        d * h - e * g,
        -(b * i - c * h),
        a * i - c * g,
        -(a * h - b * g),
        b * f - c * e,
        -(a * f - c * d),
        a * e - b * d,
    ];
    let det = a * co[0] + b * co[1] + c * co[2];
    [co[0], co[3], co[6], co[1], co[4], co[7], co[2], co[5], co[8]].map(|v| v / det)
}

/// FilmCraft `corner_pin`의 역사상(네 점은 원본 픽셀: 왼쪽 위, 오른쪽 위, 왼쪽 아래, 오른쪽 아래).
fn corner_pin(src: &[[f64; 3]], [ul, ur, ll, lr]: [(f64, f64); 4]) -> Vec<[f64; 3]> {
    let inv = h_inverse(&square_to_quad([ul, ur, lr, ll]));
    warped(src, |x, y| {
        let w = inv[6] * x + inv[7] * y + inv[8];
        if w.abs() < 1e-12 {
            return None;
        }
        let (u, v) = (
            (inv[0] * x + inv[1] * y + inv[2]) / w,
            (inv[3] * x + inv[4] * y + inv[5]) / w,
        );
        (u >= -1e-3 && v >= -1e-3 && u <= 1.0 + 1e-3 && v <= 1.0 + 1e-3).then_some((u * W as f64, v * H as f64))
    })
}

/// 네 점(%의 100배)을 모서리 고정의 값으로.
fn corners(points: [(i32, i32); 4]) -> Vec<(usize, i32)> {
    points
        .iter()
        .enumerate()
        .flat_map(|(i, (x, y))| [(2 * i, *x), (2 * i + 1, *y)])
        .collect()
}

#[test]
fn corner_pin_moves_the_corners_like_filmcraft() {
    let fx = Fixture::new();
    let info = fx.pattern();
    let src = plain(&fx, &info);
    let px = |points: [(i32, i32); 4]| {
        points.map(|(x, y)| (f64::from(x) / 10_000.0 * W as f64, f64::from(y) / 10_000.0 * H as f64))
    };
    // 볼록한 사각형: perspective로 그린다(위치가 고정 소수점이라 조금 다르다).
    let convex = [(1000, 500), (9000, 0), (0, 10_000), (10_000, 8000)];
    let got = picture_with(&fx, &info, FxKind::CornerPin, &corners(convex));
    assert_close("corner pin", &got, &corner_pin(&src, px(convex)), 4.0, 0.6);
    // 엇갈린 사각형(오른쪽 위를 왼쪽 아래 너머로): 지평선이 화면에 들어와 지도로 그린다.
    let crossed = [(0, 0), (-3000, 12_000), (0, 10_000), (10_000, 10_000)];
    let got = picture_with(&fx, &info, FxKind::CornerPin, &corners(crossed));
    assert_close("crossed corner pin", &got, &corner_pin(&src, px(crossed)), 3.0, 0.5);
}

/// FilmCraft의 평면 투영(기본 3D·3D 회전): 결과 픽셀의 광선이 평면(c를 지나고 u, v로 펼친)과 만나는 곳.
fn plane(src: &[[f64; 3]], [u, v, n]: [[f64; 3]; 3], c: [f64; 3], f: f64) -> Vec<[f64; 3]> {
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let (w, h) = (W as f64, H as f64);
    warped(src, |x, y| {
        let d = [x - w / 2.0, y - h / 2.0, f];
        let den = dot(n, d);
        if den.abs() < 1e-12 {
            return None;
        }
        let t = dot(n, c) / den;
        if t <= 0.0 {
            return None;
        }
        let l = [d[0] * t - c[0], d[1] * t - c[1], d[2] * t - c[2]];
        Some((dot(l, u) + w / 2.0, dot(l, v) + h / 2.0))
    })
}

/// FilmCraft `rotate_3d`의 축(R = Rz·Ry·Rx의 열).
fn rotation(ax: f64, ay: f64, az: f64) -> [[f64; 3]; 3] {
    let [(sx, cx), (sy, cy), (sz, cz)] = [ax, ay, az].map(|a| a.to_radians().sin_cos());
    let rx = [[1.0, 0.0, 0.0], [0.0, cx, -sx], [0.0, sx, cx]];
    let ry = [[cy, 0.0, sy], [0.0, 1.0, 0.0], [-sy, 0.0, cy]];
    let rz = [[cz, -sz, 0.0], [sz, cz, 0.0], [0.0, 0.0, 1.0]];
    let mul = |a: [[f64; 3]; 3], b: [[f64; 3]; 3]| {
        [0, 1, 2].map(|i| [0, 1, 2].map(|j| (0..3).map(|k| a[i][k] * b[k][j]).sum::<f64>()))
    };
    let r = mul(rz, mul(ry, rx));
    [0, 1, 2].map(|j| [r[0][j], r[1][j], r[2][j]])
}

#[test]
fn basic_3d_and_3d_rotate_project_the_plane_like_filmcraft() {
    let fx = Fixture::new();
    let info = fx.pattern();
    let src = plain(&fx, &info);
    // 기본 3D: 회전축 30°, 기울이기 10°, 거리 20(× 10). 초점 거리는 긴 변 × 1.2.
    let got = picture_with(&fx, &info, FxKind::Basic3d, &[(0, 300), (1, 100), (2, 200)]);
    let (ss, cs) = 30f64.to_radians().sin_cos();
    let (st, ct) = 10f64.to_radians().sin_cos();
    let focal = 320.0 * 1.2;
    let axes = [[cs, 0.0, -ss], [ss * st, ct, cs * st], [ss * ct, -st, cs * ct]];
    let want = plane(&src, axes, [0.0, 0.0, focal + 200.0], focal);
    assert_close("basic 3d", &got, &want, 4.0, 0.6);

    // 3D 회전 X 20°, Y −30°, Z 10°, 원근 50(초점 거리 긴 변 × 2.6), Z 위치 100.
    let got = picture_with(&fx, &info, FxKind::Rotate3d, &[(0, 200), (1, -300), (2, 100), (4, 100)]);
    let f = 320.0 * 2.6;
    let want = plane(&src, rotation(20.0, -30.0, 10.0), [0.0, 0.0, f + 100.0], f);
    assert_close("3d rotate", &got, &want, 4.0, 0.6);
    // Y 70°, 원근 100: 지평선이 화면에 들어와 지도로 그린다. Y 150°는 뒷면이 거울상으로 보인다.
    for (y, persp) in [(70.0, 100.0), (150.0, 50.0)] {
        let got = picture_with(
            &fx,
            &info,
            FxKind::Rotate3d,
            &[(1, (y * 10.0) as i32), (3, persp as i32)],
        );
        let f = 320.0 * (0.6 + (100.0 - persp) / 100.0 * 4.0);
        let want = plane(&src, rotation(0.0, y, 0.0), [0.0, 0.0, f], f);
        assert_close(&format!("3d rotate y {y}"), &got, &want, 4.0, 0.6);
    }
    // 뒷면 숨기기면 뒷면은 투명하다(검은 바탕).
    let got = picture_with(&fx, &info, FxKind::Rotate3d, &[(1, 1500), (5, 1)]);
    assert!(got.iter().all(|p| p == &[0.0; 3]));
}

#[test]
fn offset_wraps_the_picture_around() {
    let fx = Fixture::new();
    let info = fx.pattern();
    let src = plain(&fx, &info);
    // FilmCraft `offset`: (x + 0.5 − dx) mod W를 가장자리에서 늘여 읽고 원본과 섞는다.
    let shifted = |dx: f64, dy: f64, blend: f64| -> Vec<[f64; 3]> {
        (0..W * H)
            .map(|i| {
                let (x, y) = ((i % W) as f64, (i / W) as f64);
                let u = ((x + 0.5 - dx).rem_euclid(W as f64) as f32 - 0.5).clamp(0.0, W as f32 - 1.0);
                let v = ((y + 0.5 - dy).rem_euclid(H as f64) as f32 - 0.5).clamp(0.0, H as f32 - 1.0);
                let (x0, y0) = (u.floor() as usize, v.floor() as usize);
                let (x1, y1) = ((x0 + 1).min(W - 1), (y0 + 1).min(H - 1));
                let (tx, ty) = (f64::from(u - x0 as f32), f64::from(v - y0 as f32));
                let at = |x: usize, y: usize| src[y * W + x];
                let p = [0, 1, 2].map(|k| {
                    let top = at(x0, y0)[k] + (at(x1, y0)[k] - at(x0, y0)[k]) * tx;
                    let bottom = at(x0, y1)[k] + (at(x1, y1)[k] - at(x0, y1)[k]) * tx;
                    top + (bottom - top) * ty
                });
                let o = src[i];
                [0, 1, 2].map(|k| p[k] + (o[k] - p[k]) * blend)
            })
            .collect()
    };
    // 중심을 (62.5 %, 75 %)로: 오른쪽으로 40, 아래로 45픽셀. 온 픽셀이라 FilmCraft와 같다.
    let got = picture_with(&fx, &info, FxKind::Offset, &[(0, 6250), (1, 7500)]);
    assert_close("offset", &got, &shifted(40.0, 45.0, 0.0), 2.0, 0.1);
    // 왼쪽 위로(25 %, 10 %), 원본과 30 % 혼합.
    let got = picture_with(&fx, &info, FxKind::Offset, &[(0, 2500), (1, 1000), (2, 300)]);
    assert_close("offset blend", &got, &shifted(-80.0, -72.0, 0.3), 1.0, 0.6);
    // 소수 픽셀(55.11 % → 16.35픽셀)은 온 픽셀로 반올림한다(FilmCraft는 그 사이를 읽는다).
    let got = picture_with(&fx, &info, FxKind::Offset, &[(0, 5511)]);
    assert_close("offset fraction", &got, &shifted(16.0, 0.0, 0.0), 2.0, 0.1);
    assert_close(
        "offset fraction vs filmcraft",
        &got,
        &shifted(16.352, 0.0, 0.0),
        30.0,
        3.0,
    );
}

#[test]
fn clone_tiles_the_picture_like_filmcraft() {
    let fx = Fixture::new();
    let info = fx.pattern();
    let src = plain(&fx, &info);
    let clone = |cols: usize, rows: usize, gap: f64, mirror: bool| {
        let (w, h) = (W as f64, H as f64);
        let tw = ((w - gap * (cols - 1) as f64) / cols as f64).max(1.0);
        let th = ((h - gap * (rows - 1) as f64) / rows as f64).max(1.0);
        let s = (tw / w).min(th / h);
        warped(&src, move |px, py| {
            let ci = ((px / (tw + gap)).floor() as usize).min(cols - 1);
            let ri = ((py / (th + gap)).floor() as usize).min(rows - 1);
            let ox = ci as f64 * (tw + gap) + (tw - w * s) / 2.0;
            let oy = ri as f64 * (th + gap) + (th - h * s) / 2.0;
            let mut u = (px - ox) / s;
            let v = (py - oy) / s;
            if mirror && (ci + ri) % 2 == 1 {
                u = w - u;
            }
            (u >= 0.0 && v >= 0.0 && u <= w && v <= h).then_some((u, v))
        })
    };
    // 기본값(2열 1행): 두 칸이 위아래로 띄워 놓인다.
    let got = picture_with(&fx, &info, FxKind::Clone, &[]);
    assert_close("clone", &got, &clone(2, 1, 0.0, false), 2.0, 0.3);
    // 3열 2행, 간격 10, 교대 미러.
    let got = picture_with(&fx, &info, FxKind::Clone, &[(0, 3), (1, 2), (2, 100), (3, 1)]);
    assert_close("clone mirrored", &got, &clone(3, 2, 10.0, true), 3.0, 0.3);
}

#[test]
fn magnify_blends_a_loupe_over_the_picture() {
    let fx = Fixture::new();
    let info = fx.pattern();
    let src = plain(&fx, &info);
    // FilmCraft `magnify`(화면 값으로): 원래 값 b, 키운 값 s를 모드로 섞고 가장자리 무게 k로 덮는다.
    let magnify = |(cx, cy): (f64, f64), m: f64, r: f64, fe: f64, square: bool, mode: u32| -> Vec<[f64; 3]> {
        (0..W * H)
            .map(|i| {
                let (dx, dy) = ((i % W) as f64 + 0.5 - cx, (i / W) as f64 + 0.5 - cy);
                let d = if square { dx.abs().max(dy.abs()) } else { dx.hypot(dy) };
                let k = if fe > 0.0 {
                    ((r - d) / fe).clamp(0.0, 1.0)
                } else {
                    (r - d + 0.5).clamp(0.0, 1.0)
                };
                let p = src[i];
                let s = sample(&src, cx + dx / m, cy + dy / m);
                [0, 1, 2].map(|c| {
                    let (b, s) = (p[c] / 255.0, s[c] / 255.0);
                    let mixed = match mode {
                        1 => (b + s).min(1.0),
                        2 => 1.0 - (1.0 - b) * (1.0 - s),
                        3 => b * s,
                        4 if b < 0.5 => 2.0 * b * s,
                        4 => 1.0 - 2.0 * (1.0 - b) * (1.0 - s),
                        _ => s,
                    };
                    p[c] + (255.0 * mixed - p[c]) * k
                })
            })
            .collect()
    };
    // 기본값(원, 가운데, 200 %, 반지름 100, 페더 0): 가장자리는 반 픽셀을 부드럽게 자른다.
    let got = picture_with(&fx, &info, FxKind::Magnify, &[]);
    assert_close(
        "magnify",
        &got,
        &magnify((160.0, 90.0), 2.0, 100.0, 0.0, false, 0),
        4.0,
        0.5,
    );
    // 정사각형, (40 %, 60 %), 300 %, 반 변 50, 페더 20, 불투명도 70 %.
    let changes = [(0, 1), (1, 4000), (2, 6000), (3, 3000), (4, 500), (5, 200), (6, 700)];
    let got = picture_with(&fx, &info, FxKind::Magnify, &changes);
    let want: Vec<[f64; 3]> = magnify((128.0, 108.0), 3.0, 50.0, 20.0, true, 0)
        .iter()
        .zip(&src)
        .map(|(m, o)| [0, 1, 2].map(|c| o[c] + (m[c] - o[c]) * 0.7))
        .collect();
    assert_close("magnify square", &got, &want, 4.0, 0.5);
    // 혼합 모드는 화면 값으로 섞는다(FilmCraft는 선형 빛이라 밝기가 다르다). 오버레이는 원래 그림이 어두운지로
    // 고른다(차이를 두 배로 키워 끝값이 조금 크다).
    for mode in 1..5 {
        let got = picture_with(&fx, &info, FxKind::Magnify, &[(7, mode)]);
        let want = magnify((160.0, 90.0), 2.0, 100.0, 0.0, false, mode as u32);
        assert_close(&format!("magnify mode {mode}"), &got, &want, 5.0, 0.6);
    }
    // 돋보기(레거시)는 같은 효과다.
    assert_eq!(
        picture_with(&fx, &info, FxKind::MagnifyLegacy, &changes),
        picture_with(&fx, &info, FxKind::Magnify, &changes)
    );
    // 소용돌이(레거시)도 같다.
    let twirl = [(0, 1200), (2, 4000)];
    assert_eq!(
        picture_with(&fx, &info, FxKind::TwirlLegacy, &twirl),
        picture_with(&fx, &info, FxKind::Twirl, &twirl)
    );
}

#[test]
fn spacer_insets_rounds_and_fills_like_filmcraft() {
    let fx = Fixture::new();
    let info = fx.pattern();
    let src = plain(&fx, &info);
    // FilmCraft `spacer`: 여백 안에 비율을 지켜 줄여 가운데 놓고(쌍선형), 둥근 모서리, 배경.
    let spacer = |[l, t, r, b]: [f64; 4], radius: f64, fill: Option<[f64; 3]>| -> Vec<[f64; 3]> {
        let (w, h) = (W as f64, H as f64);
        let (bw, bh) = ((w - l - r).max(1.0), (h - t - b).max(1.0));
        let s = (bw / w).min(bh / h);
        let (dw, dh) = (w * s, h * s);
        let (x0, y0) = (l + (bw - dw) / 2.0, t + (bh - dh) / 2.0);
        let place = |x: f64, y: f64| Some(((x - x0) / s, (y - y0) / s));
        // 검은 바탕의 값(곱한 색)과 덮임(같은 자리에 놓은 흰 그림).
        let (placed, cover) = (warped(&src, place), warped(&vec![[1.0; 3]; W * H], place));
        let rad = radius.min(dw.min(dh) / 2.0);
        (0..W * H)
            .map(|i| {
                let (px, py) = ((i % W) as f64 + 0.5, (i / W) as f64 + 0.5);
                let (qx, qy) = (
                    (px - x0 - dw / 2.0).abs() - (dw / 2.0 - rad),
                    (py - y0 - dh / 2.0).abs() - (dh / 2.0 - rad),
                );
                let sdf = qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - rad;
                let a = if rad > 0.0 { (0.5 - sdf).clamp(0.0, 1.0) } else { 1.0 };
                let p = placed[i].map(|v| v * a);
                match fill {
                    Some(c) => [0, 1, 2].map(|k| p[k] + c[k] * (1.0 - cover[i][0] * a)),
                    None => p,
                }
            })
            .collect()
    };
    // 기본값: 여백 40(균일), 줄인 비율 0.556, 가로 가운데.
    let got = picture_with(&fx, &info, FxKind::Spacer, &[]);
    assert_close("spacer", &got, &spacer([40.0; 4], 0.0, None), 4.0, 0.3);
    // 균일하지 않은 여백(왼쪽 10, 위 20, 오른쪽 30, 아래 5), 모서리 반경 25, 배경 채우기(주황).
    let changes = [
        (0, 100),
        (1, 200),
        (2, 300),
        (3, 50),
        (4, 0),
        (5, 250),
        (6, 1),
        (7, 0xC86432),
    ];
    let got = picture_with(&fx, &info, FxKind::Spacer, &changes);
    let want = spacer([10.0, 20.0, 30.0, 5.0], 25.0, Some([200.0, 100.0, 50.0]));
    assert_close("spacer filled", &got, &want, 6.0, 0.6);
}

/// FilmCraft `hash01`(64비트 섞기의 위 24비트).
fn hash01(x: i64, y: i64, z: i64, seed: u64) -> f32 {
    let mut h = (x as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
        ^ (y as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F)
        ^ (z as u64).wrapping_mul(0x1656_67B1_9E37_79F9)
        ^ seed.wrapping_mul(0x27D4_EB2F_1656_67C5);
    h ^= h >> 31;
    h = h.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    h ^= h >> 29;
    h = h.wrapping_mul(0x94D0_49BB_1331_11EB);
    h ^= h >> 32;
    (h >> 40) as f32 / (1u64 << 24) as f32
}

/// 픽셀 중심(f32)마다 `f`가 내는 인코딩한 색(0–1)을 원본(`src`)과 섞은 그림: 원본이 `keep`만큼 남는다.
fn generated(src: &[[f64; 3]], keep: f64, f: impl Fn(f32, f32) -> [f32; 3]) -> Vec<[f64; 3]> {
    (0..W * H)
        .map(|i| {
            let c = f((i % W) as f32 + 0.5, (i / W) as f32 + 0.5);
            [0, 1, 2].map(|k| f64::from(c[k]) * 255.0 * (1.0 - keep) + src[i][k] * keep)
        })
        .collect()
}

fn rgb(c: u32) -> [f32; 3] {
    [16, 8, 0].map(|s| ((c >> s) & 0xFF) as f32 / 255.0)
}

#[test]
fn generators_draw_filmcrafts_gradients() {
    let fx = Fixture::new();
    let info = fx.pattern();
    let src = plain(&fx, &info);
    // FilmCraft `gradient`(f32): 시작 s, 끝 e, 모양, 분산, 중간점.
    let gradient = |s: (f32, f32), e: (f32, f32), [sc, ec]: [[f32; 3]; 2], shape: u32, scatter: f32, mid: f32| {
        let gamma = 0.5f32.ln() / mid.clamp(0.01, 0.99).ln();
        let (vx, vy) = (e.0 - s.0, e.1 - s.1);
        let l2 = (vx * vx + vy * vy).max(1e-6);
        move |x: f32, y: f32| {
            let (dx, dy) = (x - s.0, y - s.1);
            let along = (dx * vx + dy * vy) / l2;
            let across = (-dx * vy + dy * vx) / l2;
            let mut t = match shape {
                1 => (dx * dx + dy * dy).sqrt() / l2.sqrt(),
                2 => along.abs(),
                3 => along.abs() + across.abs(),
                _ => along,
            };
            if scatter > 0.0 {
                t += (hash01(x as i64, y as i64, 0, 13) - 0.5) * scatter * 0.1;
            }
            let t = t.clamp(0.0, 1.0).powf(gamma);
            [0, 1, 2].map(|k| sc[k] + (ec[k] - sc[k]) * t)
        }
    };
    // 기본값: 위 가운데의 검정에서 아래 가운데의 흰색으로.
    let got = picture_with(&fx, &info, FxKind::Gradient, &[]);
    let want = generated(
        &src,
        0.0,
        gradient((160.0, 0.0), (160.0, 180.0), [[0.0; 3], [1.0; 3]], 0, 0.0, 0.5),
    );
    assert_close("gradient", &got, &want, 1.0, 0.3);
    // 방사형, 주황 → 파랑, 분산 60 %, 중간점 30 %, 원본과 40 % 혼합.
    let changes = [(2, 0xC86432), (5, 0x2040E0), (6, 1), (7, 600), (8, 300), (9, 400)];
    let got = picture_with(&fx, &info, FxKind::Gradient, &changes);
    let colours = [rgb(0xC86432), rgb(0x2040E0)];
    let want = generated(&src, 0.4, gradient((160.0, 0.0), (160.0, 180.0), colours, 1, 0.6, 0.3));
    assert_close("radial gradient", &got, &want, 2.0, 0.6);
    // 반사·다이아몬드(시작 (30 %, 40 %), 끝 (60 %, 70 %)).
    for shape in [2, 3] {
        let changes = [(0, 3000), (1, 4000), (3, 6000), (4, 7000), (6, shape)];
        let got = picture_with(&fx, &info, FxKind::Gradient, &changes);
        let f = gradient(
            (96.0, 72.0),
            (192.0, 126.0),
            [[0.0; 3], [1.0; 3]],
            shape as u32,
            0.0,
            0.5,
        );
        assert_close(
            &format!("gradient shape {shape}"),
            &got,
            &generated(&src, 0.0, f),
            1.0,
            0.3,
        );
    }

    // 4색 그라디언트(기본값): 네 점의 색을 거리^−2로 섞는다.
    let four = |points: [(f32, f32); 4], colours: [[f32; 3]; 4], e: f32| {
        move |x: f32, y: f32| {
            let (mut acc, mut total) = ([0.0f32; 3], 0.0f32);
            for (c, p) in colours.iter().zip(&points) {
                let d = ((x - p.0).powi(2) + (y - p.1).powi(2)).sqrt().max(1.0);
                let weight = 1.0 / d.powf(e);
                for k in 0..3 {
                    acc[k] += c[k] * weight;
                }
                total += weight;
            }
            acc.map(|v| v / total)
        }
    };
    let corners = [(80.0, 45.0), (240.0, 45.0), (80.0, 135.0), (240.0, 135.0)];
    let colours = [0xFFFF00, 0x00FF00, 0xFF00FF, 0x0000FF].map(rgb);
    let got = picture_with(&fx, &info, FxKind::FourColorGradient, &[]);
    assert_close(
        "4-color",
        &got,
        &generated(&src, 0.0, four(corners, colours, 2.0)),
        2.0,
        0.3,
    );
    // 혼합 400(지수 5), 불투명도 50 %.
    let got = picture_with(&fx, &info, FxKind::FourColorGradient, &[(12, 4000), (13, 500)]);
    assert_close(
        "4-color blend",
        &got,
        &generated(&src, 0.5, four(corners, colours, 5.0)),
        2.0,
        0.6,
    );

    // 램프(기본값: 위 가운데의 검정에서 가운데의 흰색으로, 선형).
    let ramp = |s: (f64, f64), e: (f64, f64), radial: bool| {
        let (vx, vy) = (e.0 - s.0, e.1 - s.1);
        let len2 = (vx * vx + vy * vy).max(1e-9);
        move |x: f32, y: f32| {
            let (dx, dy) = (f64::from(x) - s.0, f64::from(y) - s.1);
            let t = if radial {
                (dx.hypot(dy) / len2.sqrt()) as f32
            } else {
                ((dx * vx + dy * vy) / len2) as f32
            };
            [t.clamp(0.0, 1.0); 3]
        }
    };
    let got = picture_with(&fx, &info, FxKind::Ramp, &[]);
    assert_close(
        "ramp",
        &got,
        &generated(&src, 0.0, ramp((160.0, 0.0), (160.0, 90.0), false)),
        1.0,
        0.3,
    );
    // 방사형, 시작 (25 %, 50 %), 끝 (75 %, 50 %), 원본과 25 % 혼합.
    let changes = [(0, 2500), (1, 5000), (3, 7500), (4, 5000), (6, 1), (7, 250)];
    let got = picture_with(&fx, &info, FxKind::Ramp, &changes);
    let want = generated(&src, 0.25, ramp((80.0, 90.0), (240.0, 90.0), true));
    assert_close("radial ramp", &got, &want, 2.0, 0.6);
}

#[test]
fn focus_blur_keeps_the_focus_sharp_and_blurs_outside() {
    let fx = Fixture::new();
    let info = fx.pattern();
    let src = plain(&fx, &info);
    // 초점 크기 100(반지름 50), 페더 1, 흐림 양 20: 반지름 50 안은 그대로, 51 밖은 표준 편차 10으로 다 흐리다
    // (가장자리 픽셀을 반복하는 가우시안 흐림 20과 같다).
    let got = picture_with(&fx, &info, FxKind::FocusBlur, &[(4, 1000), (5, 10)]);
    let blurred = picture_with(&fx, &info, FxKind::GaussianBlur, &[(0, 200), (2, 1)]);
    let distance = |i: usize| ((i % W) as f64 + 0.5 - 160.0).hypot((i / W) as f64 + 0.5 - 90.0);
    let pick = |from: &[[f64; 3]], near: bool| -> Vec<[f64; 3]> {
        (0..W * H)
            .filter(|i| {
                if near {
                    distance(*i) <= 50.0
                } else {
                    distance(*i) >= 51.0
                }
            })
            .map(|i| from[i])
            .collect()
    };
    assert_close("focus inside", &pick(&got, true), &pick(&src, true), 1.0, 0.1);
    assert_close("focus outside", &pick(&got, false), &pick(&blurred, false), 1.0, 0.1);
    // 선형, 각도 90°: 세로 띠(|dx| ≤ 50) 안은 그대로다.
    let got = picture_with(&fx, &info, FxKind::FocusBlur, &[(0, 1), (3, 900), (4, 1000), (5, 10)]);
    let band = |from: &[[f64; 3]], inside: bool| -> Vec<[f64; 3]> {
        (0..W * H)
            .filter(|i| (((i % W) as f64 + 0.5 - 160.0).abs() <= 50.0) == inside)
            .filter(|i| inside || ((i % W) as f64 + 0.5 - 160.0).abs() >= 51.0)
            .map(|i| from[i])
            .collect()
    };
    assert_close("linear focus inside", &band(&got, true), &band(&src, true), 1.0, 0.1);
    assert_close(
        "linear focus outside",
        &band(&got, false),
        &band(&blurred, false),
        1.0,
        0.1,
    );
    // 초점 영역 표시: 초점 안(흐림 정도 0)은 빨강으로 0.35만큼 덮는다(화면 값으로; FilmCraft는 선형 빛).
    let got = picture_with(&fx, &info, FxKind::FocusBlur, &[(7, 1)]);
    let tinted: Vec<[f64; 3]> = pick(&src, true)
        .iter()
        .map(|o| [o[0] + (255.0 - o[0]) * 0.35, o[1] * 0.65, o[2] * 0.65])
        .collect();
    assert_close("focus area", &pick(&got, true), &tinted, 1.5, 0.6);
}

#[test]
fn stroke_draws_a_band_along_the_alpha_edge() {
    let fx = Fixture::new();
    let info = fx.pattern();
    let src = plain(&fx, &info);
    let at = |g: &[[f64; 3]], x: usize| g[90 * W + x];
    // 왼쪽 25 %(80픽셀)를 자른 뒤 바깥 선(흰색, 너비 4): 76–79는 흰색, 75부터는 투명(검정), 80부터는 그대로다.
    let crop = (FxKind::Crop, &[(0, 250)][..]);
    let stroked = |changes: &[(usize, i32)]| frame(&fx, &plan_with_all(&info, &[crop, (FxKind::Stroke, changes)]));
    let g = stroked(&[]);
    for x in 76..80 {
        assert_eq!(at(&g, x), [255.0; 3], "x {x}");
    }
    assert_eq!(at(&g, 75), [0.0; 3]);
    assert_close(
        "stroke keeps the picture",
        &g[90 * W + 80..91 * W],
        &src[90 * W + 80..91 * W],
        1.0,
        0.2,
    );
    // 너비 4.5: 거리 5인 75는 반(FilmCraft clamp(4.5 + 1 − 5)).
    let g = stroked(&[(1, 45)]);
    assert!((at(&g, 75)[1] - 127.5).abs() <= 1.0 + X86_SLACK.0, "{:?}", at(&g, 75));
    // 선만, 빨강, 불투명도 50 %: 띠만 반투명한 빨강이다.
    let g = stroked(&[(0, 0xFF0000), (3, 500), (4, 1)]);
    assert!(
        (at(&g, 78)[0] - 127.5).abs() <= 1.0 + X86_SLACK.0 && at(&g, 78)[1] == 0.0,
        "{:?}",
        at(&g, 78)
    );
    assert_eq!(at(&g, 120), [0.0; 3]);

    // 자르지 않은 그림의 내부 선: 화면 밖이 밖이라 가장자리 4픽셀(거리 1–4)이 흰색이다. 중앙(너비 4)은 안쪽 2픽셀.
    let inside = picture_with(&fx, &info, FxKind::Stroke, &[(2, 2)]);
    for x in [0, 3, 316, 319] {
        assert_eq!(at(&inside, x), [255.0; 3], "x {x}");
    }
    assert_close(
        "inside stroke",
        &inside[90 * W + 4..90 * W + 316],
        &src[90 * W + 4..90 * W + 316],
        1.0,
        0.2,
    );
    let centre = picture_with(&fx, &info, FxKind::Stroke, &[(2, 1)]);
    assert_eq!(at(&centre, 1), [255.0; 3]);
    assert_close(
        "centre stroke",
        &centre[90 * W + 2..90 * W + 318],
        &src[90 * W + 2..90 * W + 318],
        1.0,
        0.2,
    );
    // 바깥 선은 불투명한 그림에서 아무것도 그리지 않는다(화면 밖은 그리지 않는다).
    assert_close(
        "outside stroke",
        &picture_with(&fx, &info, FxKind::Stroke, &[]),
        &src,
        1.0,
        0.1,
    );
}
