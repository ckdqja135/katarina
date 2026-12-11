//! 빛 효과(조명 및 글로우, 긴 그림자, 알파 광선)를 실제 FFmpeg로 그려, FilmCraft의 식(이 파일에 옮겨 둔 것)과
//! 픽셀을 견준다. FilmCraft는 곱한 투명도의 선형 빛(부동소수)으로 계산하고, Katarina는 같은 계산을 16비트로 한다.

use std::path::PathBuf;
use std::process::Command;
use std::sync::Mutex;

use katarina_core::grade::{linear_to_srgb, srgb_to_linear};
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

    /// 어두운 바탕에 흰 빛 둘(하나는 주황), 세로 막대 하나가 있는 2초 클립(무손실).
    fn lights(&self) -> MediaInfo {
        let out: PathBuf = self.dir.path().join("lights.mov");
        let spot = |x: i32, y: i32, r: i32| format!("exp(-((X-{x})*(X-{x})+(Y-{y})*(Y-{y}))/{r})");
        let (a, b) = (spot(90, 60, 300), spot(230, 120, 500));
        let bar = "between(X,150,159)*between(Y,20,160)";
        kit::run(
            Command::new(&self.tools.ffmpeg)
                .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i"])
                .arg(format!(
                    "color=c=black:s=320x180:r=30,format=rgb24,\
                     geq=r='min(40+215*{a}+215*{b}+120*{bar},255)':g='min(40+215*{a}+140*{b}+160*{bar},255)':\
                     b='min(50+205*{a}+60*{b}+200*{bar},255)',\
                     trim=duration=2"
                ))
                .args(["-c:v", "libx264", "-qp", "0", "-pix_fmt", "yuv444p"])
                .arg(&out),
        );
        probe(&self.tools, &out).unwrap()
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
    raw.as_chunks::<4>()
        .0
        .iter()
        .map(|p| [0, 1, 2].map(|i| f64::from(p[i])))
        .collect()
}

fn with(fx: &Fixture, info: &MediaInfo, effects: &[(FxKind, &[(usize, i32)])]) -> Vec<[f64; 3]> {
    frame(fx, &plan_with_all(info, effects))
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

/// x86의 FFmpeg는 반올림이 조금 달라 Windows CI에서 차이가 더 벌어진다.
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
    let at = (0..got.len())
        .max_by(|&i, &j| {
            differ(&got[i..=i], &want[i..=i])
                .0
                .total_cmp(&differ(&got[j..=j], &want[j..=j]).0)
        })
        .unwrap_or(0);
    assert!(
        w <= worst && m <= mean,
        "{what}: worst {w} (≤ {worst}), mean {m:.3} (≤ {mean}); at {at} got {:?} want {:?}",
        got[at],
        want[at]
    );
}

/// 그림의 밝기(BT.601). 화면을 다 덮지 않는 층은 시퀀스에서 yuv420(제한 범위)으로 얹혀 색차가 2×2로 섞이고 모든
/// 픽셀이 한 번 더 반올림되므로(평균 0.45코드쯤), 투명한 곳이 생기는 효과는 밝기로 [`OVERLAID`] 안에서 견준다.
fn brightness(img: &[[f64; 3]]) -> Vec<[f64; 3]> {
    img.iter()
        .map(|p| [0.299 * p[0] + 0.587 * p[1] + 0.114 * p[2]; 3])
        .collect()
}

/// yuv420으로 얹힌 그림의 밝기 차이 한도(가장 큰 차이, 평균). x86의 FFmpeg(같은 9.1)는 얹을 때의 변환 반올림이 더
/// 달라 Windows CI에서 평균이 1.2쯤 된다(macOS ARM은 0.45쯤). 효과가 틀리면 수십 코드가 어긋나므로 그래도 잡힌다.
const OVERLAID: (f64, f64) = (2.5, if cfg!(target_arch = "x86_64") { 1.0 } else { 0.6 });

/// `got`과 `want`의 `[from, to)`열·모든 줄의 평균 색이 `tolerance` 코드 안에서 같은지(색차가 섞여도 평균은 같다).
#[track_caller]
fn assert_mean_color(what: &str, got: &[[f64; 3]], want: &[[f64; 3]], columns: std::ops::Range<usize>, tolerance: f64) {
    let mean = |img: &[[f64; 3]]| {
        let pick: Vec<[f64; 3]> = (0..W * H)
            .filter(|i| columns.contains(&(i % W)))
            .map(|i| img[i])
            .collect();
        [0, 1, 2].map(|k| pick.iter().map(|p| p[k]).sum::<f64>() / pick.len() as f64)
    };
    let (g, w) = (mean(got), mean(want));
    // x86의 FFmpeg(같은 9.1)는 얹은 층의 색을 1코드쯤 어둡게 반올림한다(Windows CI에서 1.2까지, macOS ARM은 0.5 안).
    let tolerance = tolerance + if cfg!(target_arch = "x86_64") { 1.0 } else { 0.0 };
    println!("{what}: mean colour {g:?} want {w:?}");
    assert!(
        (0..3).all(|k| (g[k] - w[k]).abs() <= tolerance),
        "{what}: {g:?} want {w:?}"
    );
}

// ------------------------------------------------------------------ FilmCraft의 그림과 식

/// 곱한 투명도의 선형 빛 그림(FilmCraft `Image`).
#[derive(Clone)]
struct Img {
    px: Vec<[f32; 4]>,
}

impl Img {
    /// 검은 바탕에 얹은 8비트 그림(불투명)을 선형 빛으로. `x < clear`인 열은 투명하다.
    fn from(src: &[[f64; 3]], clear: usize) -> Self {
        Self {
            px: src
                .iter()
                .enumerate()
                .map(|(i, p)| {
                    if i % W < clear {
                        [0.0; 4]
                    } else {
                        let c = p.map(|v| srgb_to_linear(v as f32 / 255.0));
                        [c[0], c[1], c[2], 1.0]
                    }
                })
                .collect(),
        }
    }

    fn new() -> Self {
        Self {
            px: vec![[0.0; 4]; W * H],
        }
    }

    /// 검은 바탕에 얹은 8비트(Katarina는 곧은 색을 인코딩해 투명도만큼 섞는다).
    fn codes(&self) -> Vec<[f64; 3]> {
        self.px
            .iter()
            .map(|p| {
                let a = p[3].clamp(0.0, 1.0);
                if a <= 0.0 {
                    return [0.0; 3];
                }
                [0, 1, 2].map(|k| f64::from(linear_to_srgb((p[k] / a).clamp(0.0, 1.0)) * a * 255.0))
            })
            .collect()
    }

    fn get_clamped(&self, x: isize, y: isize) -> [f32; 4] {
        self.px[y.clamp(0, H as isize - 1) as usize * W + x.clamp(0, W as isize - 1) as usize]
    }
}

fn luma(c: [f32; 3]) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0).max(1e-6)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn lin(color: u32) -> [f32; 3] {
    [16, 8, 0].map(|s| srgb_to_linear(((color >> s) & 0xFF) as f32 / 255.0))
}

fn boxes_for_gauss(sigma: f32, n: usize) -> Vec<usize> {
    let wideal = ((12.0 * sigma * sigma / n as f32) + 1.0).sqrt();
    let mut wl = wideal.floor() as i32;
    if wl % 2 == 0 {
        wl -= 1;
    }
    let wu = wl + 2;
    let mideal = (12.0 * sigma * sigma - (n as i32 * wl * wl) as f32 - 4.0 * n as f32 * wl as f32 - 3.0 * n as f32)
        / (-4.0 * wl as f32 - 4.0);
    let m = mideal.round() as i32;
    (0..n as i32)
        .map(|i| (((if i < m { wl } else { wu }) - 1) / 2).max(0) as usize)
        .collect()
}

/// FilmCraft `gaussian(img, s, s, false)`: 가로로 상자 셋, 세로로 상자 셋(그림 밖은 0).
fn gaussian(img: &mut Img, sigma: f32) {
    let radii = |n: usize| {
        let s = sigma.min(n.max(8) as f32 * 2.0);
        if s > 0.3 { boxes_for_gauss(s, 3) } else { Vec::new() }
    };
    for r in radii(W) {
        box_pass(img, r, true);
    }
    for r in radii(H) {
        box_pass(img, r, false);
    }
}

fn box_pass(img: &mut Img, r: usize, rows: bool) {
    if r == 0 {
        return;
    }
    let src = img.px.clone();
    let inv = 1.0 / (2 * r + 1) as f32;
    let (n, lines) = if rows { (W, H) } else { (H, W) };
    let at = |line: usize, i: usize| if rows { line * W + i } else { i * W + line };
    for line in 0..lines {
        for i in 0..n {
            let mut acc = [0f32; 4];
            for j in i as isize - r as isize..=i as isize + r as isize {
                if j >= 0 && (j as usize) < n {
                    let p = src[at(line, j as usize)];
                    for k in 0..4 {
                        acc[k] += p[k];
                    }
                }
            }
            img.px[at(line, i)] = acc.map(|v| v * inv);
        }
    }
}

fn blurred(img: &Img, sigma: f32) -> Img {
    let mut g = img.clone();
    gaussian(&mut g, sigma);
    g
}

fn blur_plane(plane: &[f32], sigma: f32) -> Vec<f32> {
    if sigma <= 0.3 {
        return plane.to_vec();
    }
    let mut im = Img {
        px: plane.iter().map(|&v| [v, 0.0, 0.0, 0.0]).collect(),
    };
    gaussian(&mut im, sigma);
    im.px.iter().map(|p| p[0]).collect()
}

fn highlights(img: &Img, threshold: f32, soft: f32) -> Img {
    let mut out = img.clone();
    for p in &mut out.px {
        let a = p[3];
        if a <= 1e-6 {
            *p = [0.0; 4];
            continue;
        }
        let l = luma([0, 1, 2].map(|k| linear_to_srgb(p[k] / a)));
        let k = smoothstep(threshold, threshold + soft.max(1e-3), l);
        *p = p.map(|v| v * k);
    }
    out
}

fn add_light(p: &mut [f32; 4], add: [f32; 3]) {
    let m = add[0].max(add[1]).max(add[2]).clamp(0.0, 1.0);
    for k in 0..3 {
        p[k] += add[k];
    }
    p[3] += (1.0 - p[3]) * m;
}

fn add_image(img: &mut Img, light: &Img, gain: [f32; 3], screen: bool) {
    for (p, l) in img.px.iter_mut().zip(&light.px) {
        let add = [l[0] * gain[0], l[1] * gain[1], l[2] * gain[2]];
        if screen {
            let a = add.map(|v| v.min(1.0));
            for k in 0..3 {
                p[k] = p[k] + a[k] - p[k].min(1.0) * a[k];
            }
            p[3] += (1.0 - p[3]) * a[0].max(a[1]).max(a[2]);
        } else {
            add_light(p, add);
        }
    }
}

fn tint(img: &mut Img, c: [f32; 3], k: f32) {
    if k <= 0.0 {
        return;
    }
    for p in &mut img.px {
        let l = luma([p[0], p[1], p[2]]);
        for i in 0..3 {
            p[i] += (l * c[i] * 1.5 - p[i]) * k;
        }
    }
}

fn over(dst: &mut [f32; 4], src: [f32; 4]) {
    let k = 1.0 - src[3];
    for c in 0..4 {
        dst[c] = src[c] + dst[c] * k;
    }
}

fn accumulate(acc: &mut Img, part: &Img, weight: f32) {
    for (a, b) in acc.px.iter_mut().zip(&part.px) {
        for k in 0..4 {
            a[k] += b[k] * weight;
        }
    }
}

// ------------------------------------------------------------------ 시험

#[test]
fn echo_glow_adds_tinted_echoes_of_the_highlights() {
    let fx = Fixture::new();
    let info = fx.lights();
    let src = with(&fx, &info, &[]);
    let echo = |th: f32, n: usize, r: f32, spread: f32, inten: f32, decay: f32, color: u32| {
        let mut img = Img::from(&src, 0);
        let hi = highlights(&img, th, 0.1);
        let decay = 1.0 - decay;
        let mut acc = Img::new();
        let mut sum = 0.0;
        for i in 0..n {
            let w = decay.powi(i as i32);
            accumulate(&mut acc, &blurred(&hi, r * 0.5 * spread.powi(i as i32)), w);
            sum += w;
        }
        tint(&mut acc, lin(color), 1.0);
        let norm = inten / f32::max(sum, 1e-6) * 2.0;
        add_image(&mut img, &acc, [norm; 3], false);
        img.codes()
    };
    let got = with(&fx, &info, &[(FxKind::EchoGlow, &[])]);
    assert_close(
        "echo glow",
        &got,
        &echo(0.6, 4, 12.0, 1.8, 1.0, 0.5, 0xFFD999),
        2.0,
        0.3,
    );
    // 메아리 하나, 감쇠 100 %, 강한 파랑.
    let got = with(
        &fx,
        &info,
        &[(
            FxKind::EchoGlow,
            &[(0, 400), (1, 2), (2, 300), (4, 250), (5, 1000), (6, 0x3366FF)],
        )],
    );
    assert_close(
        "strong echo",
        &got,
        &echo(0.4, 2, 30.0, 1.8, 2.5, 1.0, 0x3366FF),
        2.0,
        0.3,
    );
}

#[test]
fn wonder_glow_mixes_three_blurs_of_the_saturated_highlights() {
    let fx = Fixture::new();
    let info = fx.lights();
    let src = with(&fx, &info, &[]);
    let wonder = |r: f32, inten: f32, sat: f32, color: Option<u32>, screen: bool| {
        let mut img = Img::from(&src, 0);
        let mut hi = highlights(&img, 0.6, 0.15);
        if (sat - 1.0).abs() >= 1e-4 {
            for p in &mut hi.px {
                let l = luma([p[0], p[1], p[2]]);
                for v in &mut p[..3] {
                    *v = (l + (*v - l) * sat).max(0.0);
                }
            }
        }
        if let Some(c) = color {
            tint(&mut hi, lin(c), 1.0);
        }
        let mut acc = Img::new();
        for (k, w) in [(0.25, 0.45), (1.0, 0.35), (3.0, 0.2)] {
            accumulate(&mut acc, &blurred(&hi, r * 0.5 * k), w);
        }
        add_image(&mut img, &acc, [inten * 1.5; 3], screen);
        img.codes()
    };
    let got = with(&fx, &info, &[(FxKind::WonderGlow, &[])]);
    assert_close("wonder glow", &got, &wonder(25.0, 1.0, 1.0, None, false), 2.0, 0.3);
    let got = with(
        &fx,
        &info,
        &[(FxKind::WonderGlow, &[(1, 120), (2, 200), (3, 250), (6, 1)])],
    );
    assert_close("saturated screen", &got, &wonder(12.0, 2.0, 2.5, None, true), 2.0, 0.3);
    let got = with(&fx, &info, &[(FxKind::WonderGlow, &[(4, 1), (5, 0x20FF40)])]);
    assert_close(
        "glow colour",
        &got,
        &wonder(25.0, 1.0, 1.0, Some(0x20FF40), false),
        2.0,
        0.3,
    );
}

#[test]
fn edge_glow_lights_the_edges_and_can_keep_only_the_glow() {
    let fx = Fixture::new();
    let info = fx.lights();
    let src = with(&fx, &info, &[]);
    let edge = |th: f32, width: f32, r: f32, inten: f32, color: u32, only: bool| {
        let mut img = Img::from(&src, 0);
        let l = |x: isize, y: isize| {
            let p = img.get_clamped(x, y);
            linear_to_srgb(luma([p[0], p[1], p[2]]).clamp(0.0, 1.0)) * p[3].min(1.0)
        };
        let mut m: Vec<f32> = (0..W * H)
            .map(|i| {
                let (x, y) = ((i % W) as isize, (i / W) as isize);
                let gx = l(x + 1, y - 1) + 2.0 * l(x + 1, y) + l(x + 1, y + 1)
                    - l(x - 1, y - 1)
                    - 2.0 * l(x - 1, y)
                    - l(x - 1, y + 1);
                let gy = l(x - 1, y + 1) + 2.0 * l(x, y + 1) + l(x + 1, y + 1)
                    - l(x - 1, y - 1)
                    - 2.0 * l(x, y - 1)
                    - l(x + 1, y - 1);
                smoothstep(th, th + 0.1, (gx * gx + gy * gy).sqrt() / 4.0)
            })
            .collect();
        if width > 1.0 {
            m = blur_plane(&m, width * 0.5)
                .into_iter()
                .map(|v| (v * 3.0).min(1.0))
                .collect();
        }
        let halo = blur_plane(&m, r * 0.5);
        let c = lin(color);
        let mut light = Img::new();
        for (i, p) in light.px.iter_mut().enumerate() {
            let v = (m[i] * 0.6 + halo[i] * 1.6) * inten;
            *p = [c[0] * v, c[1] * v, c[2] * v, v.min(1.0)];
        }
        if only {
            img = Img::new();
        }
        add_image(&mut img, &light, [1.0; 3], false);
        img.codes()
    };
    // 그림 가장자리 한 줄은 소벨이 읽는 방식이 달라(FFmpeg는 거울, FilmCraft는 반복) 뺀다.
    let inner = |g: &[[f64; 3]]| -> Vec<[f64; 3]> {
        (0..W * H)
            .filter(|i| (1..W - 1).contains(&(i % W)) && (1..H - 1).contains(&(i / W)))
            .map(|i| g[i])
            .collect()
    };
    let got = with(&fx, &info, &[(FxKind::EdgeGlow, &[])]);
    let want = edge(0.2, 2.0, 10.0, 1.5, 0x4DCCFF, false);
    assert_close("edge glow", &inner(&got), &inner(&want), 3.0, 0.4);
    let got = with(&fx, &info, &[(FxKind::EdgeGlow, &[(0, 100), (1, 0), (2, 40), (5, 1)])]);
    let want = edge(0.1, 0.0, 4.0, 1.5, 0x4DCCFF, true);
    assert_close(
        "glow only",
        &brightness(&inner(&got)),
        &brightness(&inner(&want)),
        3.0,
        OVERLAID.1,
    );
    assert_mean_color("glow only", &got, &want, 0..W, 0.3);
}

/// FilmCraft의 `hash01`.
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

#[test]
fn lens_flare_draws_the_core_rings_and_ghosts() {
    let fx = Fixture::new();
    let info = fx.lights();
    let src = with(&fx, &info, &[]);
    let flare = |c: (f64, f64), br: f32, blend: f32, lens: usize, color: u32, size: f64, ghosts: usize| {
        let mut img = Img::from(&src, 0);
        let (w, h) = (W as f64, H as f64);
        let (mx, my) = (w / 2.0, h / 2.0);
        let scale = w.max(h) * size.max(0.05);
        let core_k = [18.0, 26.0, 14.0, 22.0][lens];
        let tintc = lin(color);
        let list: Vec<(f64, f64, [f32; 3])> = (0..ghosts)
            .map(|i| {
                let t = 0.35 + i as f64 * 0.42 + f64::from(hash01(i as i64, lens as i64, 0, 7)) * 0.2;
                let r = 0.02 + f64::from(hash01(i as i64, lens as i64, 1, 7)) * 0.07;
                let hue = [[0.4, 0.6, 1.0], [1.0, 0.5, 0.3], [0.4, 1.0, 0.5], [0.9, 0.4, 1.0]][i % 4];
                (t, r, hue)
            })
            .collect();
        for (i, p) in img.px.iter_mut().enumerate() {
            let (px, py) = ((i % W) as f64 + 0.5, (i / W) as f64 + 0.5);
            let d = (px - c.0).hypot(py - c.1) / scale;
            let core = 0.35 * (-d * core_k).exp() + 0.08 * (-d * 3.0).exp();
            let mut add = [core as f32; 3];
            if lens == 1 || lens == 2 {
                let ring = (1.0 - ((d - 0.12) / 0.012).abs()).max(0.0) * 0.08;
                for (k, v) in add.iter_mut().enumerate() {
                    *v += (ring * [0.6, 0.8, 1.0][k]) as f32;
                }
            }
            if lens == 3 {
                let s = (-((py - c.1).abs() / scale) * 160.0).exp() * (-((px - c.0).abs() / scale) * 2.0).exp() * 0.5;
                add[0] += s as f32 * 0.5;
                add[1] += s as f32 * 0.7;
                add[2] += s as f32;
            }
            for (t, rad, hue) in &list {
                let (gx, gy) = (c.0 + (mx - c.0) * 2.0 * t, c.1 + (my - c.1) * 2.0 * t);
                let dd = (px - gx).hypot(py - gy) / scale;
                let g = ((1.0 - ((dd - rad) / 0.01).abs()).max(0.0) * 0.12 + if dd < *rad { 0.05 } else { 0.0 }) as f32;
                for k in 0..3 {
                    add[k] += hue[k] * g;
                }
            }
            let k = br * (1.0 - blend);
            add_light(p, [0, 1, 2].map(|j| add[j] * tintc[j] * k));
        }
        img.codes()
    };
    let got = with(&fx, &info, &[(FxKind::LensFlare, &[])]);
    let want = flare((160.0, 90.0), 1.0, 0.0, 0, 0xFFE6BF, 1.0, 3);
    // 모든 픽셀이 바뀌어 8비트 반올림만으로 평균 0.25쯤 다르다.
    assert_close("zoom flare", &got, &want, 1.5, 0.35);
    // 35mm 단초점(고리), 왼쪽 위, 고스트 여덟, 반쯤 섞기.
    let got = with(
        &fx,
        &info,
        &[(
            FxKind::LensFlare,
            &[(0, 2500), (1, 3000), (2, 2000), (3, 500), (4, 1), (6, 60), (7, 8)],
        )],
    );
    let want = flare((80.0, 54.0), 2.0, 0.5, 1, 0xFFE6BF, 0.6, 8);
    assert_close("prime flare", &got, &want, 1.5, 0.35);
    let got = with(&fx, &info, &[(FxKind::LensFlare, &[(4, 3), (5, 0x80C0FF)])]);
    let want = flare((160.0, 90.0), 1.0, 0.0, 3, 0x80C0FF, 1.0, 3);
    assert_close("anamorphic flare", &got, &want, 1.5, 0.35);
}

#[test]
fn alpha_glow_lights_up_behind_the_alpha_edge() {
    let fx = Fixture::new();
    let info = fx.lights();
    let src = with(&fx, &info, &[]);
    // 왼쪽 25 %(80픽셀)를 잘라 투명하게 한 뒤.
    let crop = (FxKind::Crop, &[(0, 250)][..]);
    let glow = |r: f32, bright: f32, start: u32, end: u32, use_end: bool, fade: bool| {
        let mut img = Img::from(&src, 80);
        let a: Vec<f32> = img.px.iter().map(|p| p[3]).collect();
        let g = blur_plane(&a, r * 0.5);
        let (sc, ec) = (lin(start), lin(end));
        for (i, p) in img.px.iter_mut().enumerate() {
            let gv = (g[i] * 2.0).min(1.0);
            let k = if fade {
                gv * bright
            } else if gv > 0.02 {
                bright
            } else {
                0.0
            };
            if k <= 0.0 || p[3] >= 1.0 {
                continue;
            }
            let col = if use_end {
                [0, 1, 2].map(|j| ec[j] + (sc[j] - ec[j]) * gv)
            } else {
                sc
            };
            let mut o = [col[0] * k, col[1] * k, col[2] * k, k];
            over(&mut o, *p);
            *p = o;
        }
        img.codes()
    };
    let got = with(&fx, &info, &[crop, (FxKind::AlphaGlow, &[])]);
    let want = glow(30.0, 252.0 / 255.0, 0xFFFFFF, 0xFFFFFF, false, true);
    assert_close(
        "alpha glow",
        &brightness(&got),
        &brightness(&want),
        OVERLAID.0,
        OVERLAID.1,
    );
    let got = with(
        &fx,
        &info,
        &[
            crop,
            (
                FxKind::AlphaGlow,
                &[(0, 60), (1, 200), (2, 0xFF8000), (3, 0x0040FF), (4, 1)],
            ),
        ],
    );
    let want = glow(60.0, 200.0 / 255.0, 0xFF8000, 0x0040FF, true, true);
    assert_close(
        "two colours",
        &brightness(&got),
        &brightness(&want),
        OVERLAID.0,
        OVERLAID.1,
    );
    assert_mean_color("two colours", &got, &want, 0..80, 0.5);
    let got = with(&fx, &info, &[crop, (FxKind::AlphaGlow, &[(5, 0)])]);
    let want = glow(30.0, 252.0 / 255.0, 0xFFFFFF, 0xFFFFFF, false, false);
    assert_close("no fade", &brightness(&got), &brightness(&want), OVERLAID.0, OVERLAID.1);
}

#[test]
fn long_shadow_stretches_the_opaque_part_along_the_angle() {
    let fx = Fixture::new();
    let info = fx.lights();
    let src = with(&fx, &info, &[]);
    let crop = (FxKind::Crop, &[(0, 250)][..]);
    let shadow = |angle: f64, len: f32, color: u32, op: f32, fade: bool, only: bool| {
        let mut img = Img::from(&src, 80);
        let ang = angle.to_radians();
        let reach = len.min((W + H) as f32);
        let (dx, dy) = (ang.sin() as f32, -ang.cos() as f32);
        let mut d: Vec<f32> = img
            .px
            .iter()
            .map(|p| if p[3] > 0.5 { 0.0 } else { f32::INFINITY })
            .collect();
        let mut s = 1.0f32;
        while s <= reach * 2.0 {
            let prev = d.clone();
            for (i, v) in d.iter_mut().enumerate() {
                let (x, y) = ((i % W) as f32, (i / W) as f32);
                let (sx, sy) = ((x - dx * s).round(), (y - dy * s).round());
                if sx >= 0.0 && sy >= 0.0 && (sx as usize) < W && (sy as usize) < H {
                    let q = prev[sy as usize * W + sx as usize] + s;
                    if q < *v {
                        *v = q;
                    }
                }
            }
            s *= 2.0;
        }
        let sh: Vec<f32> = d
            .iter()
            .map(|&v| {
                if v <= reach {
                    (if fade { 1.0 - v / len } else { 1.0 }) * op
                } else {
                    0.0
                }
            })
            .collect();
        let sh = blur_plane(&sh, 0.6);
        let col = lin(color);
        for (p, &a) in img.px.iter_mut().zip(&sh) {
            let mut o = [col[0] * a, col[1] * a, col[2] * a, a];
            if !only {
                over(&mut o, *p);
            }
            *p = o;
        }
        img.codes()
    };
    // 왼쪽 아래로(250°) 늘인 회색 그림자.
    let got = with(&fx, &info, &[crop, (FxKind::LongShadow, &[(0, 2500), (2, 0x808080)])]);
    let want = shadow(250.0, 100.0, 0x808080, 0.5, true, false);
    assert_close(
        "long shadow",
        &brightness(&got),
        &brightness(&want),
        OVERLAID.0,
        OVERLAID.1,
    );
    // 곧장 왼쪽으로, 페이드 없이, 그림자만(옅은 주황).
    let got = with(
        &fx,
        &info,
        &[
            crop,
            (
                FxKind::LongShadow,
                &[(0, 2700), (1, 500), (2, 0xC08060), (3, 800), (4, 0), (5, 1)],
            ),
        ],
    );
    // 아주 진한 색은 색차가 섞일 때 RGB가 잘려 밝기가 바뀌므로 옅은 색으로.
    let want = shadow(270.0, 50.0, 0xC08060, 0.8, false, true);
    assert_close(
        "shadow only",
        &brightness(&got),
        &brightness(&want),
        OVERLAID.0,
        OVERLAID.1,
    );
    assert_mean_color("shadow only", &got, &want, 0..W, 0.5);
}

/// FilmCraft `sample_bilinear`(픽셀 중심이 +0.5, 그림 밖은 투명).
fn sample_bilinear(img: &Img, x: f32, y: f32) -> [f32; 4] {
    let (fx, fy) = (x - 0.5, y - 0.5);
    let (x0, y0) = (fx.floor(), fy.floor());
    let (tx, ty) = (fx - x0, fy - y0);
    let get = |x: isize, y: isize| {
        if x < 0 || y < 0 || x >= W as isize || y >= H as isize {
            [0.0; 4]
        } else {
            img.px[y as usize * W + x as usize]
        }
    };
    let (x0, y0) = (x0 as isize, y0 as isize);
    let (a, b, c, d) = (get(x0, y0), get(x0 + 1, y0), get(x0, y0 + 1), get(x0 + 1, y0 + 1));
    [0, 1, 2, 3].map(|k| {
        let top = a[k] + (b[k] - a[k]) * tx;
        let bot = c[k] + (d[k] - c[k]) * tx;
        top + (bot - top) * ty
    })
}

#[test]
fn glint_streaks_the_brightest_points() {
    let fx = Fixture::new();
    let info = fx.lights();
    let src = with(&fx, &info, &[]);
    let streak = |hi: &Img, dir: (f32, f32), len: f32, reach: f32| {
        let a = (-1.0 / len.max(1.0)).exp();
        let mut s = hi.clone();
        let mut n = 1.0f32;
        while n < reach * 3.0 {
            let prev = s.clone();
            let k = a.powf(n);
            for (i, p) in s.px.iter_mut().enumerate() {
                let (x, y) = ((i % W) as f32, (i / W) as f32);
                let q = sample_bilinear(&prev, x + 0.5 - dir.0 * n, y + 0.5 - dir.1 * n);
                for c in 0..4 {
                    p[c] += q[c] * k;
                }
            }
            n *= 2.0;
        }
        for p in &mut s.px {
            *p = p.map(|v| v * (1.0 - a));
        }
        s
    };
    let glint = |th: f32, rays: usize, len: f32, rot: f32, inten: f32, color: u32, colorize: f32| {
        let mut img = Img::from(&src, 0);
        let hi = highlights(&img, th, 0.08);
        let reach = len.clamp(0.0, (W + H) as f32);
        let mut acc = Img::new();
        for i in 0..rays {
            let a = rot.to_radians() + std::f32::consts::TAU * i as f32 / rays as f32;
            accumulate(
                &mut acc,
                &streak(&hi, (a.cos(), a.sin()), len * 0.35, reach * 0.35),
                1.0,
            );
        }
        let col = lin(color);
        tint(&mut acc, col, colorize);
        let inten = inten * 3.0;
        add_image(&mut img, &acc, col.map(|c| inten * c.max(0.2)), false);
        img.codes()
    };
    let got = with(&fx, &info, &[(FxKind::Glint, &[])]);
    assert_close("glint", &got, &glint(0.75, 4, 60.0, 45.0, 1.0, 0xFFFFFF, 0.0), 2.0, 0.3);
    // 광선 여섯, 짧게, 30° 돌려, 반쯤 물들인 주황.
    let got = with(
        &fx,
        &info,
        &[(
            FxKind::Glint,
            &[(0, 600), (1, 2), (2, 250), (3, 300), (4, 200), (5, 0xFF9020), (6, 500)],
        )],
    );
    assert_close(
        "orange glint",
        &got,
        &glint(0.6, 6, 25.0, 30.0, 2.0, 0xFF9020, 0.5),
        2.0,
        0.3,
    );
}

#[test]
fn volumetric_rays_pull_the_highlights_towards_the_source() {
    let fx = Fixture::new();
    let info = fx.lights();
    let src = with(&fx, &info, &[]);
    let rays = |c: (f32, f32), th: f32, len: f32, inten: f32, color: u32, only: bool| {
        let mut img = Img::from(&src, 0);
        let hi = highlights(&img, th, 0.1);
        const N: usize = 48;
        let mut out = Img::new();
        for (i, p) in out.px.iter_mut().enumerate() {
            let (px, py) = ((i % W) as f32 + 0.5, (i / W) as f32 + 0.5);
            let (mut acc, mut sum) = ([0.0f32; 4], 0.0);
            for j in 0..N {
                let t = j as f32 / N as f32 * len;
                let s = sample_bilinear(&hi, px + (c.0 - px) * t, py + (c.1 - py) * t);
                let w = 1.0 - j as f32 / N as f32 * 0.6;
                for k in 0..4 {
                    acc[k] += s[k] * w;
                }
                sum += w;
            }
            *p = acc.map(|v| v / sum);
        }
        if only {
            img = Img::new();
        }
        let col = lin(color);
        add_image(&mut img, &out, col.map(|v| v * inten * 2.5), false);
        img.codes()
    };
    // FilmCraft는 고른 간격 48곳을, Katarina는 확대 여섯 걸음으로 고른 비율 64곳을 읽는다. 걸음마다 다시 읽어
    // 날카로운 가장자리(막대)가 조금 번진다: 어두운 바탕에서 가장 크게 어긋나고 평균은 작다.
    let got = with(&fx, &info, &[(FxKind::VolumetricRays, &[])]);
    assert_close(
        "rays",
        &got,
        &rays((160.0, 45.0), 0.6, 0.5, 1.0, 0xFFF2CC, false),
        8.0,
        0.3,
    );
    let got = with(
        &fx,
        &info,
        &[(
            FxKind::VolumetricRays,
            &[(0, 2000), (1, 8000), (2, 400), (3, 80), (6, 1)],
        )],
    );
    let want = rays((64.0, 144.0), 0.4, 0.8, 1.0, 0xFFF2CC, true);
    // 긴 광선(80%)은 FilmCraft가 2–3픽셀 건너 읽어, 광선이 막대 모서리를 스치는 곳에서 서로 다른 픽셀을 읽는다.
    assert_close("rays only", &brightness(&got), &brightness(&want), 12.0, 1.2);
}

#[test]
fn bokeh_blur_gathers_iris_shaped_discs_and_boosts_highlights() {
    let fx = Fixture::new();
    let info = fx.lights();
    let src = with(&fx, &info, &[]);
    let poly_radius = |n: u32, theta: f32, rot: f32| {
        if n == 0 {
            return 1.0;
        }
        let seg = std::f32::consts::TAU / n as f32;
        let a = (theta - rot).rem_euclid(seg) - seg / 2.0;
        (std::f32::consts::PI / n as f32).cos() / a.cos()
    };
    let bokeh = |r: f32, shape: usize, rot: f32, highlight: f32, th: f32| {
        let img = Img::from(&src, 0);
        let sides = [0u32, 3, 4, 5, 6, 8][shape];
        let rings = (r.ceil() as usize).clamp(1, 12);
        let mut taps = vec![(0.0f32, 0.0f32)];
        for ring in 1..=rings {
            let rad = r * ring as f32 / rings as f32;
            let n = (ring * 8).max(6);
            for i in 0..n {
                let t = std::f32::consts::TAU * (i as f32 + 0.5 * (ring % 2) as f32) / n as f32;
                let pr = rad * poly_radius(sides, t, rot.to_radians());
                taps.push((t.cos() * pr, t.sin() * pr));
            }
        }
        let boost = highlight * 6.0;
        let mut work = img.clone();
        for p in &mut work.px {
            if p[3] <= 1e-6 {
                continue;
            }
            let l = luma([0, 1, 2].map(|k| linear_to_srgb(p[k] / p[3])));
            let k = 1.0 + boost * smoothstep(th, 1.0, l);
            for v in &mut p[..3] {
                *v *= k;
            }
        }
        let mut out = Img::new();
        for (i, o) in out.px.iter_mut().enumerate() {
            let (x, y) = ((i % W) as f32, (i / W) as f32);
            let mut acc = [0.0f32; 4];
            for (dx, dy) in &taps {
                // FilmCraft `sample_bilinear_clamped`.
                let (fx, fy) = ((x + dx).clamp(0.0, W as f32 - 1.0), (y + dy).clamp(0.0, H as f32 - 1.0));
                let (x0, y0) = (fx.floor(), fy.floor());
                let (tx, ty) = (fx - x0, fy - y0);
                let get = |x: f32, y: f32| work.get_clamped(x as isize, y as isize);
                let (a, b, c, d) = (
                    get(x0, y0),
                    get(x0 + 1.0, y0),
                    get(x0, y0 + 1.0),
                    get(x0 + 1.0, y0 + 1.0),
                );
                for k in 0..4 {
                    let top = a[k] + (b[k] - a[k]) * tx;
                    let bot = c[k] + (d[k] - c[k]) * tx;
                    acc[k] += (top + (bot - top) * ty) / taps.len() as f32;
                }
            }
            *o = acc;
        }
        out.codes()
    };
    let got = with(&fx, &info, &[(FxKind::BokehBlur, &[])]);
    assert_close("hexagon bokeh", &got, &bokeh(10.0, 4, 0.0, 0.5, 0.8), 2.0, 0.35);
    let got = with(
        &fx,
        &info,
        &[(FxKind::BokehBlur, &[(0, 60), (1, 1), (2, 200), (3, 1000), (4, 500)])],
    );
    assert_close("bright triangles", &got, &bokeh(6.0, 1, 20.0, 1.0, 0.5), 2.0, 0.35);
    let got = with(&fx, &info, &[(FxKind::BokehBlur, &[(0, 80), (3, 0)])]);
    assert_close("plain circle-ish", &got, &bokeh(8.0, 4, 0.0, 0.0, 0.8), 2.0, 0.35);
}

/// FilmCraft의 `noise3`·`fbm`.
fn noise3(x: f32, y: f32, z: f32, seed: u64) -> f32 {
    let hash_u = |x: i64, y: i64, z: i64| {
        let mut h = (x as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
            ^ (y as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F)
            ^ (z as u64).wrapping_mul(0x1656_67B1_9E37_79F9)
            ^ seed.wrapping_mul(0x27D4_EB2F_1656_67C5);
        h ^= h >> 31;
        h = h.wrapping_mul(0xBF58_476D_1CE4_E5B9);
        h ^= h >> 29;
        h = h.wrapping_mul(0x94D0_49BB_1331_11EB);
        h ^ (h >> 32)
    };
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
    let fade = |t: f32| t * t * t * (t * (t * 6.0 - 15.0) + 10.0);
    let (xi, yi, zi) = (x.floor(), y.floor(), z.floor());
    let (xf, yf, zf) = (x - xi, y - yi, z - zi);
    let (xi, yi, zi) = (xi as i64, yi as i64, zi as i64);
    let (u, v, w) = (fade(xf), fade(yf), fade(zf));
    let g = |dx: i64, dy: i64, dz: i64| {
        grad(
            hash_u(xi + dx, yi + dy, zi + dz),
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

fn fbm(x: f32, y: f32, z: f32, octaves: f32, seed: u64) -> f32 {
    let n = octaves.clamp(1.0, 10.0);
    let (mut sum, mut amp, mut freq, mut norm) = (0.0, 1.0, 1.0, 0.0);
    let mut i = 0;
    while (i as f32) < n {
        let k = (n - i as f32).min(1.0);
        sum += noise3(
            x * freq,
            y * freq,
            z * freq + i as f32 * 17.13,
            seed.wrapping_add(i as u64),
        ) * amp
            * k;
        norm += amp * k;
        amp *= 0.5;
        freq *= 2.0;
        i += 1;
    }
    sum / f32::max(norm, 1e-6)
}

#[test]
fn light_leaks_wash_drifting_coloured_light_over_the_picture() {
    let fx = Fixture::new();
    let info = fx.lights();
    let src = with(&fx, &info, &[]);
    // 10번째 프레임(30 fps)의 클립 시간.
    let seconds = 10.0f32 / 30.0;
    let leaks = |c1: u32, c2: u32, inten: f32, scale: f32, dir: f32, speed: f32, seed: u64, mode: usize| {
        let mut img = Img::from(&src, 0);
        let (c1, c2) = (lin(c1), lin(c2));
        let scale = scale.max(0.05) * W.max(H) as f32 * 0.6;
        let dir = dir.to_radians();
        let t = seconds * speed;
        let (dx, dy) = (dir.cos(), dir.sin());
        for (i, p) in img.px.iter_mut().enumerate() {
            let (x, y) = ((i % W) as f32 + 0.5, (i / W) as f32 + 0.5);
            let (u, v) = (x / scale, y / scale);
            let along = ((x / W as f32 - 0.5) * dx + (y / H as f32 - 0.5) * dy) * 2.0;
            let bias = smoothstep(-0.2, 1.0, -along);
            let n = fbm(u + dx * t * 0.3, v + dy * t * 0.3, t * 0.15, 3.0, seed) * 0.5 + 0.5;
            let m = fbm(u * 0.7 + 5.2, v * 0.7, t * 0.1 + 9.0, 2.0, seed) * 0.5 + 0.5;
            let k = smoothstep(0.35, 0.85, n) * bias * inten;
            let light = [0, 1, 2].map(|j| (c1[j] + (c2[j] - c1[j]) * m) * k);
            let base = [p[0], p[1], p[2]];
            let o: [f32; 3] = match mode {
                1 => [0, 1, 2].map(|j| base[j] + light[j]),
                2 => [0, 1, 2].map(|j| {
                    let s = base[j] + (light[j] + 0.5 - base[j]) * k.min(1.0);
                    if base[j] < 0.5 {
                        2.0 * base[j] * s
                    } else {
                        1.0 - 2.0 * (1.0 - base[j].min(1.0)) * (1.0 - s.min(1.0))
                    }
                }),
                _ => [0, 1, 2].map(|j| 1.0 - (1.0 - base[j].min(1.0)) * (1.0 - light[j].min(1.0))),
            };
            *p = [o[0], o[1], o[2], 1.0];
        }
        img.codes()
    };
    // 빛은 작게 그려 늘리므로 조금 다르다.
    let got = with(&fx, &info, &[(FxKind::LightLeaks, &[])]);
    assert_close(
        "light leaks",
        &got,
        &leaks(0xFF731A, 0xFF2659, 0.7, 1.0, 30.0, 1.0, 0, 0),
        4.0,
        0.6,
    );
    let got = with(
        &fx,
        &info,
        &[(
            FxKind::LightLeaks,
            &[(2, 1000), (3, 60), (4, 2000), (5, 300), (6, 7), (7, 1)],
        )],
    );
    assert_close(
        "added leaks",
        &got,
        &leaks(0xFF731A, 0xFF2659, 1.0, 0.6, 200.0, 3.0, 7, 1),
        4.0,
        0.6,
    );
    let got = with(&fx, &info, &[(FxKind::LightLeaks, &[(7, 2)])]);
    assert_close(
        "overlaid leaks",
        &got,
        &leaks(0xFF731A, 0xFF2659, 0.7, 1.0, 30.0, 1.0, 0, 2),
        4.0,
        0.6,
    );
    // 강도 100%: 오버레이의 목표가 1을 넘는다.
    let got = with(&fx, &info, &[(FxKind::LightLeaks, &[(2, 1000), (7, 2)])]);
    assert_close(
        "strong overlaid leaks",
        &got,
        &leaks(0xFF731A, 0xFF2659, 1.0, 1.0, 30.0, 1.0, 0, 2),
        4.0,
        0.6,
    );
}

#[test]
fn lighting_effects_light_the_picture_like_filmcraft() {
    let fx = Fixture::new();
    let info = fx.lights();
    let src = with(&fx, &info, &[]);
    struct Lamp {
        kind: u32,
        color: u32,
        c: (f64, f64),
        major: f64,
        minor: f64,
        angle: f64,
        intensity: f32,
        focus: f32,
    }
    let light =
        |lamps: &[Lamp], amb: (u32, f32), gloss: f32, material: f32, exposure: f32, bump: f32, white_high: bool| {
            let mut img = Img::from(&src, 0);
            let srcimg = img.clone();
            let diag = (W as f64).hypot(H as f64);
            let ambient = lin(amb.0).map(|v| v * amb.1 / 100.0);
            let gloss = gloss / 100.0;
            let material = (material / 100.0 + 1.0) / 2.0;
            let exposure = 2f32.powf(exposure / 100.0 * 2.0);
            let bump = bump / 100.0 * 4.0;
            let lum = |x: isize, y: isize| {
                let p = srcimg.get_clamped(x, y);
                let l = luma([p[0], p[1], p[2]]);
                if white_high { l } else { 1.0 - l }
            };
            for (i, p) in img.px.iter_mut().enumerate() {
                let (x, y) = ((i % W) as isize, (i / W) as isize);
                let (px, py) = (x as f64 + 0.5, y as f64 + 0.5);
                let (gx, gy) = if bump != 0.0 {
                    (
                        (lum(x + 1, y) - lum(x - 1, y)) * bump,
                        (lum(x, y + 1) - lum(x, y - 1)) * bump,
                    )
                } else {
                    (0.0, 0.0)
                };
                let mut l_ = ambient;
                let mut spec = [0.0f32; 3];
                for l in lamps {
                    let major = (l.major / 100.0 * diag).max(1.0);
                    let minor = (l.minor / 100.0 * diag).max(1.0);
                    let (s, c) = l.angle.to_radians().sin_cos();
                    let (dx, dy) = (px - l.c.0, py - l.c.1);
                    let (u, v) = (dx * c + dy * s, -dx * s + dy * c);
                    let fall = match l.kind {
                        1 => 1.0,
                        2 => (1.0 - ((dx * dx + dy * dy).sqrt() / major) as f32).max(0.0).powi(2),
                        _ => {
                            let d = ((u / major).powi(2) + (v / minor).powi(2)).sqrt() as f32;
                            1.0 - smoothstep(l.focus / 100.0 * 0.95, 1.0, d)
                        }
                    };
                    let (lx, ly) = if l.kind == 1 {
                        (c as f32, s as f32)
                    } else {
                        (-dx as f32, -dy as f32)
                    };
                    let ln = (lx * lx + ly * ly).sqrt().max(1e-6);
                    let shade = (1.0 - (gx * lx + gy * ly) / ln).max(0.0);
                    let col = lin(l.color);
                    let inten = l.intensity / 20.0;
                    for k in 0..3 {
                        l_[k] += col[k] * inten * fall * shade;
                        spec[k] += col[k] * gloss.max(0.0) * fall.powi(8) * inten.max(0.0);
                    }
                }
                for k in 0..3 {
                    let s = spec[k] * (1.0 - material) + spec[k] * p[k] * material;
                    p[k] = ((p[k] * l_[k] + s) * exposure).max(0.0);
                }
            }
            img.codes()
        };
    let spot = |c: (f64, f64)| Lamp {
        kind: 3,
        color: 0xFFFFFF,
        c,
        major: 20.0,
        minor: 20.0,
        angle: 0.0,
        intensity: 20.0,
        focus: 50.0,
    };
    let got = with(&fx, &info, &[(FxKind::LightingEffects, &[])]);
    assert_close(
        "spotlight",
        &got,
        &light(&[spot((160.0, 90.0))], (0xFFFFFF, 20.0), 0.0, 0.0, 0.0, 0.0, true),
        2.0,
        0.3,
    );
    // 주황 무지향 조명을 왼쪽에 더하고, 광택·재질·노출.
    let omni = Lamp {
        kind: 2,
        color: 0xFF8040,
        c: (64.0, 54.0),
        major: 40.0,
        minor: 20.0,
        angle: 0.0,
        intensity: 60.0,
        focus: 50.0,
    };
    let lamps = [spot((160.0, 90.0)), omni];
    let changes: &[(usize, i32)] = &[
        (9, 2),
        (10, 0xFF8040),
        (11, 2000),
        (12, 3000),
        (13, 400),
        (16, 600),
        (47, 500),
        (48, 300),
        (49, 200),
    ];
    let got = with(&fx, &info, &[(FxKind::LightingEffects, changes)]);
    assert_close(
        "omni and gloss",
        &got,
        &light(&lamps, (0xFFFFFF, 20.0), 50.0, 30.0, 20.0, 0.0, true),
        2.0,
        0.3,
    );
    // 돌출 높이(픽셀마다 계산하는 길): 방향성 조명, 흰색이 낮음.
    let directional = Lamp {
        kind: 1,
        color: 0xFFFFFF,
        c: (160.0, 90.0),
        major: 20.0,
        minor: 20.0,
        angle: 30.0,
        intensity: 20.0,
        focus: 50.0,
    };
    let changes: &[(usize, i32)] = &[(0, 1), (6, 300), (50, 500), (51, 0)];
    let got = with(&fx, &info, &[(FxKind::LightingEffects, changes)]);
    assert_close(
        "bumped",
        &got,
        &light(&[directional], (0xFFFFFF, 20.0), 0.0, 0.0, 0.0, 50.0, false),
        2.0,
        0.3,
    );
}
